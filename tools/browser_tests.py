#!/usr/bin/env python3
"""Start local servers for a built Dioxus web app and run browser tests.

Usage:
    python3 tools/browser_tests.py
    python3 tools/browser_tests.py --public-dir /path/to/public
    python3 tools/browser_tests.py --part 1 --parts 4
    python3 tools/browser_tests.py crates/jbotci-ui/tests/page-find.browser.test.mjs
"""
from __future__ import annotations

import argparse
from functools import partial
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import subprocess
import sys
import threading
from typing import Sequence
from urllib.parse import unquote, urlsplit

REPOSITORY_ROOT = Path(__file__).resolve().parent.parent
PAGE_FIND_TEST = "crates/jbotci-ui/tests/page-find.browser.test.mjs"
LIFECYCLE_TEST = "crates/jbotci-ui/tests/browser-lifecycle.browser.test.mjs"

# Files that cannot run against the static web app server stay in this one list.
EXCLUDED_BROWSER_TESTS: dict[str, str] = {
    "crates/jbotci-ui/tests/cukta-first-open.browser.test.mjs": (
        "Needs a native jbotci-server binary for server-rendered HTML titles and "
        "metadata, plus a web-cll-site-probe-tests build of jbotci-app."
    ),
}

_MAIN_CSS_WASM = re.compile(rb"main-dxh[0-9a-f]+\.css")
_ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*m")
_SPEC_COUNT = re.compile(r"^ℹ (tests|pass|fail|cancelled|skipped) (\d+)$")
_MIME_TYPES = {
    ".js": "text/javascript; charset=utf-8",
    ".mjs": "text/javascript; charset=utf-8",
    ".wasm": "application/wasm",
}


class BrowserTestError(Exception):
    """Configuration or execution error in the browser test runner."""


def select_browser_tests(
    repo_root: Path = REPOSITORY_ROOT,
    requested_files: Sequence[str] = (),
    *,
    excluded: dict[str, str] | None = None,
) -> tuple[list[str], list[tuple[str, str]]]:
    exclusion_map = EXCLUDED_BROWSER_TESTS if excluded is None else excluded
    for excluded_path in sorted(exclusion_map):
        if not (repo_root / excluded_path).is_file():
            raise BrowserTestError(f"Excluded browser test does not exist: {excluded_path}")

    if requested_files:
        selected: list[str] = []
        for raw in requested_files:
            path = Path(raw)
            resolved = path.resolve() if path.is_absolute() else (repo_root / path).resolve()
            if not resolved.is_file():
                raise BrowserTestError(f"Browser test file does not exist: {raw}")
            try:
                rel = resolved.relative_to(repo_root.resolve()).as_posix()
            except ValueError:
                rel = str(resolved)
            if rel not in selected:
                selected.append(rel)
        return selected, []

    crates_dir = repo_root / "crates"
    discovered = sorted(
        p.relative_to(repo_root).as_posix()
        for p in (crates_dir.rglob("*.browser.test.mjs") if crates_dir.is_dir() else ())
        if p.is_file() and not any(part in {"target", "node_modules"} for part in p.relative_to(repo_root).parts)
    )
    selected = [p for p in discovered if p not in exclusion_map]
    skipped = [(p, exclusion_map[p]) for p in discovered if p in exclusion_map]
    if not selected:
        raise BrowserTestError("No browser test files matched crates/**/*.browser.test.mjs.")
    return selected, skipped


def select_test_part(files: Sequence[str], part: int | None, parts: int | None) -> list[str]:
    if part is None and parts is None:
        return list(files)
    if part is None or parts is None or parts < 1 or not 1 <= part <= parts:
        raise BrowserTestError("Specify a part between 1 and the number of parts.")
    selected = sorted(files)[part - 1::parts]
    if not selected:
        raise BrowserTestError(f"Browser test part {part} of {parts} is empty.")
    return selected


def resolve_main_stylesheet(public_dir: Path) -> str:
    assets_dir = public_dir / "assets"
    candidates = sorted(p.name for p in assets_dir.glob("main*.css") if p.is_file())
    if not candidates:
        raise BrowserTestError(f"No main*.css stylesheet exists in {assets_dir}")
    if len(candidates) == 1:
        return candidates[0]
    wasm_dir = public_dir / "wasm"
    matches = {
        m.decode("ascii")
        for wasm in sorted(wasm_dir.glob("*.wasm"))
        for m in _MAIN_CSS_WASM.findall(wasm.read_bytes())
        if m.decode("ascii") in candidates
    }
    if len(matches) == 1:
        return next(iter(matches))
    raise BrowserTestError(f"Could not pick active stylesheet from {candidates} using {wasm_dir}.")


class _TestStaticHandler(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, **_MIME_TYPES}

    def __init__(self, *args, public_dir, route_prefix, route_dir, host_html, **kw):
        self._public_dir = public_dir
        self._route_prefix = route_prefix
        self._route_dir = route_dir
        self._host_html = host_html
        self._request_path = "/"
        super().__init__(*args, directory=str(public_dir or route_dir), **kw)

    def log_message(self, format: str, *args) -> None:
        pass

    def end_headers(self) -> None:
        # Keep content-hashed assets immutable so reloads do not refetch fonts after layout settles.
        cache = (
            "public, max-age=31536000, immutable"
            if self._request_path.startswith("/assets/") and "-dxh" in self._request_path
            else "no-store"
        )
        self.send_header("Cache-Control", cache)
        super().end_headers()

    def _send(self, payload: bytes, content_type: str, head_only: bool) -> None:
        self.send_response(HTTPStatus.OK)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        if not head_only:
            self.wfile.write(payload)

    def _handle(self, head_only: bool) -> None:
        raw_path = urlsplit(self.path).path
        self._request_path = raw_path
        if self._public_dir and raw_path == "/host.html" and self._host_html is not None:
            self._send(self._host_html, "text/html; charset=utf-8", head_only)
            return
        if self._route_prefix and self._route_dir and raw_path.startswith(self._route_prefix):
            target = self._route_dir / unquote(raw_path[len(self._route_prefix) :]).lstrip("/")
            if not target.is_file():
                self.send_error(HTTPStatus.NOT_FOUND, "File not found")
                return
            self._send(target.read_bytes(), self.guess_type(str(target)), head_only)
            return
        if self._public_dir is None:
            self._send(self._host_html, "text/html; charset=utf-8", head_only)
            return
        rel = unquote(raw_path).lstrip("/")
        if rel and not (self._public_dir / rel).is_file():
            self.path = "/index.html"
            self._request_path = "/index.html"
        super().do_HEAD() if head_only else super().do_GET()

    def do_GET(self) -> None:
        self._handle(head_only=False)

    def do_HEAD(self) -> None:
        self._handle(head_only=True)


class _QuietServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True

    def handle_error(self, request, client_address) -> None:
        if isinstance(sys.exc_info()[1], (BrokenPipeError, ConnectionResetError, ConnectionAbortedError)):
            return
        super().handle_error(request, client_address)


def _start_server(handler) -> tuple[_QuietServer, int]:
    server = _QuietServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, int(server.server_address[1])


def _require_harness(directory: Path, name: str, test_file: str) -> None:
    missing = [str(p) for p in (directory / f"{name}.js", directory / f"{name}_bg.wasm") if not p.is_file()]
    if missing:
        raise BrowserTestError(f"{test_file} needs harness files: {', '.join(missing)}")


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="tools/browser_tests.py", description="Serve the debug web app and run *.browser.test.mjs files.")
    p.add_argument("--public-dir", type=Path, default=None, help="Built Dioxus web public directory.")
    p.add_argument("--page-find-harness-dir", type=Path, default=None, help="browser_page_find output directory.")
    p.add_argument("--lifecycle-harness-dir", type=Path, default=None, help="browser_lifecycle output directory.")
    p.add_argument("--browser", default=None, choices=("chromium", "firefox", "webkit"))
    p.add_argument("--playwright-module", default=None, help="Path to playwright-core.")
    p.add_argument("--concurrency", type=int, default=2, help="node --test concurrency. Default: 2.")
    p.add_argument("--part", type=int, default=None, help="One-based browser test part.")
    p.add_argument("--parts", type=int, default=None, help="Total number of browser test parts.")
    p.add_argument("files", nargs="*", help="Optional specific test files to run.")
    return p


def run_browser_tests(
    args: argparse.Namespace,
    *,
    repo_root: Path = REPOSITORY_ROOT,
    excluded: dict[str, str] | None = None,
    node_command: Sequence[str] = ("node",),
) -> int:
    selected, skipped = select_browser_tests(repo_root, args.files, excluded=excluded)
    selected = select_test_part(selected, args.part, args.parts)
    print(f"Selected browser test files ({len(selected)}):", flush=True)
    for path in selected:
        print(f"  - {path}", flush=True)
    if skipped:
        print(f"Excluded browser test files ({len(skipped)}):", flush=True)
        for path, reason in skipped:
            print(f"  - {path}: {reason}", flush=True)

    target_root = Path(os.environ["CARGO_TARGET_DIR"]) if "CARGO_TARGET_DIR" in os.environ else (repo_root / "target")
    public_dir = (args.public_dir or (target_root / "dx/jbotci-app/debug/web/public")).resolve()
    if not (public_dir / "index.html").is_file() or (public_dir / "index.html").stat().st_size == 0:
        raise BrowserTestError(f"Built web app index.html is missing or empty: {public_dir / 'index.html'}")

    pf_dir = (args.page_find_harness_dir or (public_dir / "harness")).resolve()
    lc_dir = (args.lifecycle_harness_dir or (public_dir / "lifecycle")).resolve()
    if PAGE_FIND_TEST in selected:
        _require_harness(pf_dir, "browser_page_find", PAGE_FIND_TEST)
    if LIFECYCLE_TEST in selected:
        _require_harness(lc_dir, "browser_lifecycle", LIFECYCLE_TEST)
    has_pf = (pf_dir / "browser_page_find.js").is_file()
    has_lc = (lc_dir / "browser_lifecycle.js").is_file()

    host_html = None
    if has_pf:
        css = resolve_main_stylesheet(public_dir)
        host_html = (
            '<!doctype html><html><head><meta name="viewport" content="width=device-width, initial-scale=1">'
            f'<link rel="stylesheet" href="/assets/{css}"></head><body><div id="main"></div></body></html>'
        ).encode("utf-8")

    servers: list[_QuietServer] = []
    counts: dict[str, int] = {}
    try:
        app_server, app_port = _start_server(
            partial(_TestStaticHandler, public_dir=public_dir, route_prefix="/harness/",
                    route_dir=pf_dir if has_pf else None, host_html=host_html)
        )
        servers.append(app_server)

        env = {k: v for k, v in os.environ.items() if k not in {"NO_COLOR", "FORCE_COLOR"}}
        env["JBOTCI_TEST_URL"] = f"http://127.0.0.1:{app_port}/"
        env["JBOTCI_TEST_PUBLIC"] = str(public_dir)
        env["JBOTCI_TEST_BROWSER"] = args.browser or env.get("JBOTCI_TEST_BROWSER") or "chromium"
        if args.playwright_module is not None:
            env["JBOTCI_PLAYWRIGHT_MODULE"] = args.playwright_module
        if has_pf:
            env["JBOTCI_PAGE_FIND_HOST_URL"] = f"http://127.0.0.1:{app_port}/host.html"
        else:
            env.pop("JBOTCI_PAGE_FIND_HOST_URL", None)

        if has_lc:
            lc_server, lc_port = _start_server(
                partial(_TestStaticHandler, public_dir=None, route_prefix="/lifecycle/", route_dir=lc_dir,
                        host_html=b'<!doctype html><html><head><meta charset="utf-8"></head><body><div id="main"></div></body></html>')
            )
            servers.append(lc_server)
            env["JBOTCI_LIFECYCLE_URL"] = f"http://127.0.0.1:{lc_port}/lifecycle/browser_lifecycle.js"
        else:
            env.pop("JBOTCI_LIFECYCLE_URL", None)

        cmd = [*node_command, "--test", f"--test-concurrency={args.concurrency}", "--test-reporter=spec", *selected]
        proc = subprocess.Popen(cmd, cwd=repo_root, env=env, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        assert proc.stdout is not None
        with proc.stdout:
            for line in proc.stdout:
                sys.stdout.write(line)
                sys.stdout.flush()
                match = _SPEC_COUNT.match(_ANSI_ESCAPE.sub("", line).strip())
                if match:
                    counts[match.group(1)] = int(match.group(2))
        returncode = proc.wait()
    finally:
        for server in servers:
            server.shutdown()
            server.server_close()

    if (counts.get("pass", 0) + counts.get("fail", 0)) == 0:
        print(f"Error: no browser tests executed ({counts}).", file=sys.stderr)
        return returncode or 1
    return returncode


def main(argv: Sequence[str] | None = None) -> int:
    try:
        return run_browser_tests(build_parser().parse_args(argv))
    except BrowserTestError as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
