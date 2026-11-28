"""Trace build input reads without retaining command secrets or environment values."""
from __future__ import annotations

from dataclasses import dataclass, replace
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import threading
import tomllib
from typing import Callable

from tools.cargo_unit_layout import (
    EXACT_TEST_MARKERS, UNIT_ID, fingerprint_from_out, fingerprint_profile, inside_unit_out,
    is_auxiliary_fingerprint_entry, profile_inside_target,
)
from tools.release_compiler import CompilerPinError, toolchain_channel


LINE = re.compile(r"\s*(\d+)(?:<([^>]*)>)?\s+(.*)")
EXIT = re.compile(r"\+\+\+ (?:exited with \d+|killed by SIG[A-Z0-9]+(?: \(core dumped\))?) \+\+\+")
TEARDOWN = re.compile(r"(?:\?\?\?\(\s*<unfinished \.\.\.>|<\.\.\. \?\?\? resumed>\)\s*=\s*\?|\?\?\?\(\)\s*=\s*\?)")


class TraceError(Exception):
    """A trace cannot establish the declared input contract."""


@dataclass
class Process:
    cwd: str
    unit: str | None = None
    unit_kind: str | None = None
    via_dx: bool = False
    from_pinned_dx: bool = False
    parent: int | None = None
    exe: str | None = None
    argument_count: int | None = None

    def identity(self) -> dict:
        return {"parent": self.parent, "exe": self.exe,
                "cmdline": {"arguments": "<redacted>", "argument_count": self.argument_count}}


def process_snapshot(pid: int) -> dict:
    """Capture diagnostic evidence while the tracee exists, without retaining arguments."""
    root = Path(f"/proc/{pid}")
    result: dict = {"source": "proc-snapshot"}
    try:
        status = dict(line.split(":", 1) for line in (root / "status").read_text().splitlines())
        result.update(parent=int(status["PPid"]), tgid=int(status["Tgid"]))
        result["exe"] = os.readlink(root / "exe")
        command = (root / "cmdline").read_bytes().rstrip(b"\0")
        result["cmdline"] = {"arguments": "<redacted>",
                             "argument_count": max(0, len(command.split(b"\0")) - 1) if command else None}
    except (OSError, KeyError, ValueError):
        pass
    return result


def operation_name(body: str) -> str:
    match = re.match(r"(?:<\.\.\. )?([a-zA-Z0-9_]+|\?\?\?)(?:\(| resumed>)", body)
    return match[1] if match else "unknown"


def string_at(text: str, start: int = 0) -> tuple[str, int]:
    start = text.index('"', start)
    index = start + 1
    value = bytearray()
    escapes = {"n": 10, "r": 13, "t": 9, "v": 11, "f": 12, "a": 7, "b": 8, "\\": 92, '"': 34}
    while index < len(text):
        character = text[index]
        index += 1
        if character == '"':
            return os.fsdecode(bytes(value)), index
        if character != "\\":
            value.extend(character.encode("utf-8", errors="surrogateescape"))
            continue
        character = text[index]
        index += 1
        if character in escapes:
            value.append(escapes[character])
        elif character in "01234567":
            digits = character
            while len(digits) < 3 and index < len(text) and text[index] in "01234567":
                digits += text[index]
                index += 1
            value.append(int(digits, 8))
        elif character == "x":
            value.append(int(text[index:index + 2], 16))
            index += 2
        else:
            raise TraceError("Unknown trace string escape")
    raise TraceError("Incomplete quoted trace string")


def array_at(text: str, start: int) -> tuple[list[str], int]:
    start = text.index("[", start)
    index = start + 1
    values: list[str] = []
    while index < len(text):
        if text[index] == '"':
            value, index = string_at(text, index)
            values.append(value)
        elif text.startswith("...", index):
            raise TraceError("An abbreviated argument cannot establish input coverage")
        elif text[index] == "]":
            return values, index + 1
        else:
            index += 1
    raise TraceError("Incomplete trace array")


def flag(arguments: list[str], name: str) -> str | None:
    for index, argument in enumerate(arguments):
        if argument == name:
            return arguments[index + 1]
        if argument.startswith(name + "="):
            return argument[len(name) + 1:]
    return None


def extra_filename(arguments: list[str]) -> str | None:
    for argument in arguments:
        if argument.startswith("extra-filename=-"):
            return argument.removeprefix("extra-filename=-")
        if argument.startswith("-Cextra-filename=-"):
            return argument.removeprefix("-Cextra-filename=-")
    return None


def cargo_rustc_metadata(arguments: list[str]) -> bool:
    """Return true when rustc arguments carry Cargo's unit metadata hash."""
    return any(re.fullmatch(r"(?:-C)?metadata=[0-9a-f]{16}", argument) for argument in arguments)


def metadata_free_probe(arguments: list[str]) -> bool:
    """Return true for a `-vV` or `--print` rustc probe with no Cargo metadata."""
    if cargo_rustc_metadata(arguments):
        return False
    return "-vV" in arguments or has_flag(arguments, "--print")


RUSTC_NAMES = ("rustc", "rustc.exe")
COMPILER_WRAPPER_ENV = ("RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER")
COMPILER_CONFIG_KEYS = {"rustc", "rustc-wrapper", "rustc-workspace-wrapper"}
UNSUPPORTED_COMPILER = "The compiler configuration is not supported."


def has_flag(arguments: list[str], name: str) -> bool:
    """Return true when `name` is present and has a value."""
    for index, argument in enumerate(arguments):
        if argument == name and index + 1 < len(arguments):
            return True
        if argument.startswith(name + "="):
            return True
    return False


def cargo_compiler_arguments(arguments: list[str]) -> bool:
    """Return true when arguments carry `--crate-name` and Cargo's metadata hash."""
    return has_flag(arguments, "--crate-name") and cargo_rustc_metadata(arguments)


def is_compiler_exec(executable: Path, real_executable: Path, arguments: list[str]) -> bool:
    """Return true when this exec runs a compiler.

    A `rustc` name, a real path named `rustc`, or Cargo compiler arguments is that exec.
    """
    if executable.name in RUSTC_NAMES or real_executable.name in RUSTC_NAMES:
        return True
    return cargo_compiler_arguments(arguments)


def real_path(value: str, cwd: str) -> Path:
    """Return the real path of one trace path."""
    return Path(os.path.realpath(normalized_path(value, cwd)))


def search_path(name: str, path_value: str, cwd: str) -> Path | None:
    """Return the first executable PATH entry for a bare command name."""
    for entry in path_value.split(os.pathsep):
        directory = Path(cwd if entry == "" else entry)
        if not directory.is_absolute():
            directory = normalized_path(str(directory), cwd)
        candidate = directory / name
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
    return None


def resolve_program(executable: str, cwd: str, env: dict[str, str]) -> Path:
    """Resolve a program path or a configured command name.

    Callers can search PATH before they call execve. The syscall itself uses
    a path. For a bare program name, this helper uses the supplied PATH.
    """
    if "/" not in executable:
        found = search_path(executable, env.get("PATH", ""), cwd)
        if found is None:
            return normalized_path(executable, cwd)
        return Path(os.path.realpath(found))
    return real_path(executable, cwd)


def rustup_binary() -> Path | None:
    """Return the real rustup binary, or None when rustup is absent."""
    found = shutil.which("rustup")
    if found is None:
        return None
    path = Path(os.path.realpath(found))
    return path if path.is_file() else None


def rustup_environment(base: dict[str, str] | None = None) -> dict[str, str]:
    """Return a rustup environment that cannot download a toolchain.

    `RUSTUP_AUTO_INSTALL` is `0` in every returned environment.
    """
    env = os.environ.copy() if base is None else dict(base)
    env["RUSTUP_AUTO_INSTALL"] = "0"
    return env


def query_rustup_rustc(
    rustup: Path, cwd: str, toolchain: str | None, home: str | None,
) -> Path | None:
    """Return the real rustc that this rustup proxy selects from `cwd`.

    The query sets `RUSTUP_AUTO_INSTALL` to `0`.
    """
    if not Path(cwd).is_dir():
        return None
    clean = rustup_environment()
    if toolchain is None:
        clean.pop("RUSTUP_TOOLCHAIN", None)
    else:
        clean["RUSTUP_TOOLCHAIN"] = toolchain
    if home is None:
        clean.pop("RUSTUP_HOME", None)
    else:
        clean["RUSTUP_HOME"] = home
    result = subprocess.run(
        [str(rustup), "which", "rustc"],
        cwd=cwd,
        env=clean,
        check=False,
        capture_output=True,
        text=True,
    )
    raw = result.stdout.strip()
    if result.returncode != 0 or not raw:
        return None
    path = Path(os.path.realpath(raw))
    return path if path.is_file() else None


def pinned_channel(workspace: Path) -> str:
    """Return the toolchain channel from `rust-toolchain.toml` in `workspace`."""
    path = workspace / "rust-toolchain.toml"
    try:
        return toolchain_channel(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, CompilerPinError) as error:
        raise TraceError("The pinned compiler is unavailable.") from error


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
RENDER_IMAGE_WORKFLOW = REPOSITORY_ROOT / ".github/workflows/render-image.yml"
TEST_WORKFLOW = REPOSITORY_ROOT / ".github/workflows/test.yml"
DIOXUS_CLI_VERSION_VALUE = re.compile(r"[0-9]+(?:\.[0-9]+)+")
RUSTUP_HOME_VALUE = re.compile(r"/[^\s]+")


def workflow_pin(path: Path, key: str, pattern: re.Pattern[str], error_message: str) -> str:
    # Only a trace needs workflow declarations and their YAML reader.
    try:
        from tools.workflow_pins import PinError, exactly_one
    except ModuleNotFoundError as error:
        if error.name != "yaml":
            raise
        raise TraceError("The input trace requires PyYAML.") from error
    try:
        return exactly_one(path.read_text(encoding="utf-8"), key, pattern)
    except (OSError, UnicodeError, PinError) as error:
        raise TraceError(error_message) from error


def dioxus_cli_version(workflow: Path = RENDER_IMAGE_WORKFLOW) -> str:
    """Return the one Dioxus CLI version in the Render image workflow."""
    return workflow_pin(workflow, "DIOXUS_CLI_VERSION", DIOXUS_CLI_VERSION_VALUE,
                        "The Dioxus CLI version pin is unavailable.")


def shared_rustup_home() -> str:
    """Read the matching Rustup home declarations from the two workflows."""
    message = "The Rustup home pin is unavailable."
    test_home = workflow_pin(TEST_WORKFLOW, "RUSTUP_HOME", RUSTUP_HOME_VALUE, message)
    render_home = workflow_pin(RENDER_IMAGE_WORKFLOW, "RUSTUP_HOME", RUSTUP_HOME_VALUE, message)
    if test_home != render_home:
        raise TraceError(message)
    return test_home


def dx_version_line_matches(line: str, version: str) -> bool:
    """Return true for an exact pinned `dioxus` version line.

    The line is `dioxus <version>`.
    One hex hash can follow inside parentheses after one space.
    """
    prefix = re.escape(f"dioxus {version}")
    return re.fullmatch(rf"{prefix}(?: \([0-9A-Fa-f]+\))?", line) is not None


def pinned_dx(env: dict[str, str], cwd: str, version: str) -> Path | None:
    """Return the real path of the pinned `dx` on `PATH`.

    When that file is absent, return None.
    When the version line does not match, return None.
    The Render image workflow names that version.
    The job puts that file on `PATH`.
    A different version is not the workspace-wrapper exception.
    """
    found = search_path("dx", env.get("PATH", ""), cwd)
    if found is None:
        return None
    path = Path(os.path.realpath(found))
    if not path.is_file():
        return None
    result = subprocess.run(
        [str(path), "--version"],
        check=False,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0 or not result.stdout:
        return None
    if not dx_version_line_matches(result.stdout.splitlines()[0], version):
        return None
    return path


def version_line_matches(line: str, channel: str) -> bool:
    """Return true when `line` is `rustc <channel>` with no longer version token.

    A parenthetical hash can follow the channel.
    A suffix on the channel does not match.
    """
    prefix = f"rustc {channel}"
    if line == prefix:
        return True
    return line.startswith(prefix) and line[len(prefix)].isspace()


def compiler_version_line(compiler: Path) -> str:
    """Return the first line of `compiler --version`."""
    result = subprocess.run(
        [str(compiler), "--version"],
        check=False,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0 or not result.stdout:
        raise TraceError("The pinned compiler is unavailable.")
    return result.stdout.splitlines()[0]


def accept_pinned_compiler(path: Path, workspace: Path) -> Path:
    """Return `path` when it is the workspace pin and not the rustup proxy."""
    proxy = rustup_binary()
    if proxy is not None:
        try:
            same = os.path.samefile(path, proxy)
        except OSError as error:
            raise TraceError("The pinned compiler is unavailable.") from error
        if same:
            raise TraceError("The pinned compiler is the rustup proxy.")
    if not version_line_matches(compiler_version_line(path), pinned_channel(workspace)):
        raise TraceError("The compiler version is not the pinned toolchain.")
    return path


def supported_compiler(workspace: Path) -> Path:
    """Return the real path of the rustc for this workspace.

    `rustup which rustc` selects the toolchain file in `workspace`.
    `RUSTUP_TOOLCHAIN` is cleared for that one call, so the workspace pin decides.
    That call sets `RUSTUP_AUTO_INSTALL` to `0`.
    `RUSTUP_HOME` stays the process value.
    The version line must equal `rustc` plus the channel in `rust-toolchain.toml`.
    The resolved file must not be the rustup proxy.
    When `rustup` is absent, `rustc` on `PATH` is that compiler.
    """
    rustup = shutil.which("rustup")
    if rustup is not None:
        # The workspace file selects the toolchain. An ambient override must not.
        env = rustup_environment()
        env.pop("RUSTUP_TOOLCHAIN", None)
        result = subprocess.run(
            [rustup, "which", "rustc"],
            cwd=workspace,
            env=env,
            check=False,
            capture_output=True,
            text=True,
        )
        raw = result.stdout.strip()
        if result.returncode != 0 or not raw:
            raise TraceError("The pinned compiler is unavailable.")
    else:
        found = shutil.which("rustc")
        if found is None:
            raise TraceError("The pinned compiler is unavailable.")
        raw = found
    path = Path(os.path.realpath(raw))
    if not path.is_file():
        raise TraceError("The pinned compiler is unavailable.")
    return accept_pinned_compiler(path, workspace)


def normalized_path(value: str, cwd: str) -> Path:
    """Join a trace path to the process directory without following a symlink."""
    path = Path(value)
    if not path.is_absolute():
        path = Path(cwd) / path
    return Path(os.path.normpath(path))


def under_profile_build(target: Path, executable: Path) -> bool:
    """Return true when `executable` is under a profile `build` directory."""
    if not executable.is_relative_to(target) or executable == target:
        return False
    current = executable.parent
    while current.is_relative_to(target) and current != target:
        if current.name == "build" and profile_inside_target(target, current.parent):
            return True
        parent = current.parent
        if parent == current:
            break
        current = parent
    return False


def profiles_match(host_profile: Path, out_profile: Path, requested_target: str | None) -> bool:
    """Return true when both directories are one Cargo build's profiles.

    Without `--target`, the build script and `OUT_DIR` share one profile.
    With `--target`, Cargo writes the host script under `<root>/<profile>`
    and `OUT_DIR` under `<root>/<TARGET>/<profile>`.
    `TARGET` is the build-script environment value.
    `<root>` is the traced target, or a nested target directory inside it.
    A split layout with no `TARGET`, or a different directory name, is not a match.
    """
    if out_profile == host_profile:
        return True
    if out_profile.name != host_profile.name:
        return False
    inserted = out_profile.parent
    if inserted.parent != host_profile.parent:
        return False
    return requested_target is not None and inserted.name == requested_target


def fingerprint_names(fingerprint: Path, prefix: str) -> bool:
    if not fingerprint.is_dir():
        return False
    return any(entry.name.startswith(prefix) for entry in fingerprint.iterdir())


def build_unit_executable_fingerprint(target: Path, executable: Path) -> Path | None:
    """Return `<id>/fingerprint` for one Cargo 1.100 unit executable.

    The place is `<profile>/build/<package>/<16 hex>/out/<name>`.
    Return None when `executable` is not in that place.
    """
    fingerprint = fingerprint_from_out(executable.parent)
    if fingerprint is None or not profile_inside_target(target, fingerprint_profile(fingerprint)):
        return None
    return fingerprint


def regular_file(entry: Path) -> bool:
    """Return true when `entry` is a regular file and not a link."""
    try:
        return stat.S_ISREG(entry.lstat().st_mode)
    except OSError:
        return False


def test_marker_kind(fingerprint: Path) -> str:
    """Return `test`, `unknown`, or `absent` for one compile fingerprint.

    Cargo 1.100 writes `test-lib-`, `test-bin-`, `test-integration-test-`,
    `test-example-`, and `test-bench-`.
    `test-bench-` is the bench marker. Cargo runs a bench as a test.
    An exact marker must be a regular file.
    A directory, a link, or another entry with a marker name is an unknown shape.
    Another `test-` or `bench-` name is an unknown shape.
    A `.json` sidecar is not a marker.
    """
    if not fingerprint.is_dir():
        return "absent"
    exact = False
    unknown = False
    for entry in fingerprint.iterdir():
        name = entry.name
        if name.endswith(".json"):
            continue
        if name.startswith(EXACT_TEST_MARKERS):
            if regular_file(entry):
                exact = True
            else:
                unknown = True
        elif name.startswith(("test-", "bench-")):
            unknown = True
    if unknown:
        return "unknown"
    if exact:
        return "test"
    return "absent"


def fingerprint_ready(path: Path, run: bool) -> None:
    """If `path` cannot be the claimed unit, raise TraceError.

    Cargo creates the fingerprint directory before it starts rustc or the script.
    Cargo writes the hash file and the `run-build-script` file after that process exits.
    A missing directory is an error.
    A directory that holds a marker of the other kind is an error.
    """
    reason = "Unknown build script unit layout" if run else "Unknown rustc unit layout"
    if not path.is_dir():
        raise TraceError(reason)
    for entry in path.iterdir():
        name = entry.name
        if is_auxiliary_fingerprint_entry(name):
            continue
        if run and not name.startswith("run-build-script-"):
            raise TraceError(reason)
        if not run and name.startswith("run-build-script-"):
            raise TraceError(reason)


def build_unit_build_script_fingerprint(target: Path, executable: Path, out_dir: Path,
                                         cargo_package: str, requested_target: str | None) -> Path | None:
    """Return the build-unit run fingerprint for one build-script executable.

    Cargo 1.100 runs `<profile>/build/<package>/<compile id>/out/build_script_<stem>`.
    That compile unit's fingerprint holds a `build-script-*` file.
    `OUT_DIR` is `<profile>/build/<package>/<run id>/out` for a different id.
    With `--target`, the script profile is `<root>/<profile>` and `OUT_DIR`
    is under `<root>/<TARGET>/<profile>`. The run fingerprint follows `OUT_DIR`.
    The package name in that path must equal CARGO_PKG_NAME.
    Return None when `executable` is not in that place.
    Once that place matches, a missing compile fingerprint is an error.
    """
    if not executable.name.startswith("build_script_") or executable.name == "build_script_":
        return None
    compile_fingerprint = fingerprint_from_out(executable.parent)
    if compile_fingerprint is None:
        return None
    compile_dir = compile_fingerprint.parent
    package_dir = compile_dir.parent
    profile = fingerprint_profile(compile_fingerprint)
    if not profile_inside_target(target, profile):
        raise TraceError("Unknown build script unit layout")
    if not fingerprint_names(compile_fingerprint, "build-script-"):
        raise TraceError("Unknown build script unit layout")
    run_fingerprint = fingerprint_from_out(out_dir)
    # The package name can end in 16 hex characters. The `out/<id>` shape is the layout.
    if (
        run_fingerprint is None
        or run_fingerprint.parent.name == compile_dir.name
        or not out_dir.is_relative_to(target)
    ):
        raise TraceError("Unknown build script unit layout")
    out_package = run_fingerprint.parents[1]
    out_profile = fingerprint_profile(run_fingerprint)
    if (
        out_package.name != package_dir.name
        or not profiles_match(profile, out_profile, requested_target)
        or not profile_inside_target(target, out_profile)
    ):
        raise TraceError("Unknown build script unit layout")
    if package_dir.name != cargo_package:
        raise TraceError(
            f"The target package {package_dir.name} does not match CARGO_PKG_NAME {cargo_package}")
    return run_fingerprint


class Parser:
    def __init__(self, workspace: Path, target: Path, output, *,
                 compiler: Path,
                 inspect_process: Callable[[int], dict] | None = None,
                 rustup: Path | None = None,
                 dx: Path | None = None):
        self.workspace = workspace
        self.target = target
        self.output = output
        self.processes: dict[int, Process] = {}
        self.pending: dict[int, str] = {}
        self.fork_states: dict[int, Process] = {}
        # The process state from the last unfinished clone. A killed parent can
        # exit before strace prints the child pid, so adoption still uses this copy.
        self.fork_snapshots: dict[int, Process] = {}
        self.waiting: dict[int, list[str]] = {}
        self.identities: dict[int, dict] = {}
        self.interrupted_forks: list[dict] = []
        # Unfinished text kept after an exit, so a later resume can still be joined.
        self.resumable: dict[int, str] = {}
        # The same text, kept with the process generation that started the call.
        # A reused pid must not drop a resume of that call.
        self.resumable_generation: dict[tuple[int, int], tuple[str, Process]] = {}
        # An exited owner does not adopt a new child until the trace ends and
        # that owner pid was not reused. A clone result can still adopt earlier.
        self._accept_exited_owner = False
        # Children already attached from a snapshot or a clone result. A later
        # clone result for the same child must not replay those events again.
        self.attached: set[int] = set()
        # One pid can name more than one process. An exit ends the current
        # generation. The next real event starts another and does not keep this state.
        self.generation_of: dict[int, int] = {}
        self.exited_generation: dict[int, int] = {}
        self.owner_generation: dict[int, dict[str, int]] = {}
        self.buffer_closed: set[int] = set()
        self.retired_waiting: dict[tuple[int, int], list[str]] = {}
        self.retired_fork_snapshots: dict[tuple[int, int], Process] = {}
        # The child generation a parent's in-flight clone already created.
        self.clone_birth: dict[int, tuple[int, int]] = {}
        # The first unseen pid that appeared while that clone was still unresolved.
        self.inflight_claim: dict[int, tuple[int, int]] = {}
        self.snapshot_unresolved: set[int] = set()
        self.ambiguous: set[tuple[int, int]] = set()
        self.inspect_process = inspect_process
        self.errors = 0
        self.root_pid: int | None = None
        self.root_generation: int | None = None
        self.cargo_home: Path | None = None
        self.compiler = Path(os.path.realpath(compiler))
        self.rustup = rustup
        self.dx = None if dx is None else Path(os.path.realpath(dx))
        self.proxy_cache: dict[tuple[str, str | None, str | None], Path | None] = {}

    def resolves_compiler(self, value: str, cwd: str, env: dict[str, str]) -> bool:
        """Return true when `value` loads the supported compiler."""
        return self.resolved_compiler(resolve_program(value, cwd, env), cwd, env) == self.compiler

    def resolved_compiler(self, loaded: Path, cwd: str, env: dict[str, str]) -> Path:
        """Return the compiler a loaded file will run.

        The rustup proxy is not the compiler file. `rustup which rustc` from the
        process directory selects the toolchain that the proxy will exec.
        """
        if self.rustup is None:
            return loaded
        try:
            proxy = os.path.samefile(loaded, self.rustup)
        except OSError:
            return loaded
        if not proxy:
            return loaded
        toolchain = env.get("RUSTUP_TOOLCHAIN")
        home = env.get("RUSTUP_HOME")
        key = (cwd, toolchain, home)
        if key not in self.proxy_cache:
            self.proxy_cache[key] = query_rustup_rustc(self.rustup, cwd, toolchain, home)
        selected = self.proxy_cache[key]
        return selected if selected is not None else loaded

    def emit(self, event: dict) -> None:
        encoded = json.dumps(event, ensure_ascii=True)
        self.output.write(encoded + "\n")
        if event["event"] in ("trace-error", "incomplete-processes"):
            print(f"Input trace error: {encoded}", file=sys.stderr)

    def note_trace_error(self, raw: bytes, error: Exception) -> None:
        """Record one parse failure without keeping arguments or environment values."""
        self.errors += 1
        match = re.match(rb"\s*(\d+)(?:<[^>]*>)?\s+(\w+)\(", raw)
        event = {"event": "trace-error", "pid": int(match[1]) if match else None,
                 "operation": match[2].decode("ascii") if match else "resumed",
                 "unit": self.processes.get(int(match[1]), Process(str(self.workspace))).unit if match else None,
                 "reason": str(error) if isinstance(error, TraceError) else type(error).__name__}
        relative = self.executable_in_target(raw)
        if relative is not None:
            event["path"] = relative
        self.emit(event)

    def current_generation(self, pid: int) -> int:
        return self.generation_of.setdefault(pid, 1)

    def generation_has_exited(self, pid: int) -> bool:
        return self.exited_generation.get(pid) == self.generation_of.get(pid)

    def bodies_of(self, lines: list[str]) -> list[str]:
        bodies: list[str] = []
        for line in lines:
            match = LINE.fullmatch(line)
            bodies.append(match[3] if match else line)
        return bodies

    def lines_have_no_cache_input(self, bodies: list[str]) -> bool:
        """Return true when every line is an exit, teardown, or an unfinished call.

        A killed `sh -c sleep` child is still the shell image. Its trace is an
        unfinished exec and a kill. Those lines do not open a file, change
        directory, or finish an exec, so the cache has nothing to record.
        A completed open, a directory change, or a completed exec is not in
        this group. An unfinished call with no exit is not in this group.
        """
        saw_exit = False
        for body in bodies:
            if EXIT.fullmatch(body):
                saw_exit = True
                continue
            if TEARDOWN.fullmatch(body) or "<unfinished ...>" in body:
                continue
            return False
        return saw_exit

    def emit_unattributed(self, pid: int, bodies: list[str], identity: dict) -> None:
        termination = next(body for body in bodies if EXIT.fullmatch(body))
        observed = [body for body in bodies if TEARDOWN.fullmatch(body)]
        event = {"event": "unattributed-exit", "pid": pid, **identity,
                 "teardown_events": len(observed),
                 "observed_teardown": observed,
                 "termination": termination}
        unfinished = [body for body in bodies if "<unfinished ...>" in body]
        if unfinished:
            event["unfinished_events"] = unfinished
        self.emit(event)

    def archive_resume(self, pid: int, prefix: str) -> None:
        """Keep unfinished text with the generation that started the call."""
        process = self.processes.get(pid)
        if not prefix or process is None:
            return
        self.resumable_generation[(pid, self.current_generation(pid))] = (prefix, replace(process))

    def archived_resume_matches(self, pid: int, body: str) -> bool:
        match = re.match(r"<\.\.\. (\w+) resumed>", body)
        if not match:
            return False
        syscall = match[1] + "("
        return any(key[0] == pid and prefix.startswith(syscall)
                   for key, (prefix, _process) in self.resumable_generation.items())

    def take_archived_resume(self, pid: int, syscall: str):
        """Return the one saved call for this resume, or `ambiguous`."""
        name = syscall + "("
        matches = [key for key, (prefix, _process) in self.resumable_generation.items()
                   if key[0] == pid and prefix.startswith(name)]
        if len(matches) > 1:
            return "ambiguous"
        if len(matches) == 1:
            return self.resumable_generation.pop(matches[0])
        return None

    @staticmethod
    def resume_is_completed_open(body: str) -> bool:
        return bool(re.match(r"<\.\.\. (?:open|openat2?) resumed>", body)
                    and re.search(r"= \d+<", body))

    def begin_new_generation(self, pid: int) -> None:
        """Drop every pid-keyed record so the next event cannot inherit it."""
        old = self.current_generation(pid)
        if pid == self.root_pid and self.root_generation is None:
            self.root_generation = old
        # The resume belongs to this generation. Keep it after the pid is reused.
        prefix = self.resumable.get(pid)
        if prefix:
            self.archive_resume(pid, prefix)
        waiting = self.waiting.pop(pid, [])
        if waiting:
            self.retired_waiting[(pid, old)] = waiting
        snapshot = self.fork_snapshots.pop(pid, None)
        if snapshot is not None:
            self.retired_fork_snapshots[(pid, old)] = snapshot
        self.fork_states.pop(pid, None)
        self.pending.pop(pid, None)
        self.resumable.pop(pid, None)
        self.processes.pop(pid, None)
        self.identities.pop(pid, None)
        self.owner_generation.pop(pid, None)
        self.attached.discard(pid)
        self.exited_generation.pop(pid, None)
        self.buffer_closed.discard(pid)
        self.snapshot_unresolved.discard(pid)
        self.clone_birth.pop(pid, None)
        self.inflight_claim.pop(pid, None)
        self.generation_of[pid] = old + 1

    def close_buffered_generation(self, pid: int) -> None:
        """A buffered exit ended this generation before it had a process record."""
        old = self.current_generation(pid)
        waiting = self.waiting.pop(pid, [])
        if waiting:
            self.retired_waiting[(pid, old)] = waiting
        self.identities.pop(pid, None)
        self.owner_generation.pop(pid, None)
        self.buffer_closed.discard(pid)
        self.generation_of[pid] = old + 1

    def generation_gate(self, pid: int, body: str) -> str:
        """Return `ignore`, or start a new generation when this line is not a resume.

        A `<... syscall resumed>` line keeps the exited generation when that
        syscall's text was saved. A resume with no saved text does not start a
        generation. Any other line after an exit starts one.
        """
        if self.generation_has_exited(pid):
            if body.startswith("<... ") and (
                pid in self.pending or pid in self.resumable
                or self.archived_resume_matches(pid, body)
            ):
                return "same"
            if body.startswith("<... "):
                # A completed read with no saved call is evidence. Do not drop it.
                if self.resume_is_completed_open(body):
                    raise TraceError("A resumed read has no saved call")
                return "ignore"
            self.begin_new_generation(pid)
            return "new"
        if pid in self.buffer_closed and pid not in self.processes:
            self.close_buffered_generation(pid)
            return "new"
        return "same"

    def unresolved_cloners(self) -> set[int]:
        return set(self.fork_states) | set(self.snapshot_unresolved)

    def note_generation_start(self, pid: int) -> None:
        """Remember which in-flight clone could have created this generation.

        Two unresolved clones can both name the same pid. A later result then
        does not choose between them. One unresolved clone claims only the first
        generation that appears while it is open.
        """
        cloners = self.unresolved_cloners()
        generation = self.current_generation(pid)
        if len(cloners) > 1:
            self.ambiguous.add((pid, generation))
            return
        if len(cloners) == 1:
            parent = next(iter(cloners))
            self.inflight_claim.setdefault(parent, (generation, pid))

    def earlier_clone_record(self, parent_pid: int, child_pid: int) -> tuple[int, int] | None:
        for record in (self.clone_birth.get(parent_pid), self.inflight_claim.get(parent_pid)):
            if record is not None and record[1] == child_pid:
                return record
        return None

    def remember_owner_generation(self, child_pid: int) -> None:
        identity = self.identities.get(child_pid) or {}
        record = self.owner_generation.setdefault(child_pid, {})
        tgid = identity.get("tgid")
        parent = identity.get("parent")
        if type(tgid) is int:
            record["tgid"] = self.current_generation(tgid)
        if type(parent) is int:
            record["parent"] = self.current_generation(parent)

    def owner_still_current(self, child_pid: int, role: str, owner: int) -> bool:
        record = self.owner_generation.get(child_pid) or {}
        generation = record.get(role)
        return generation is not None and generation == self.generation_of.get(owner)

    def named_owner(self, child_pid: int) -> int | None:
        """Return a traced process that this child's own events already name.

        A thread's proc parent is the parent of the thread group, not the thread
        that called clone. `tgid` names the leader, so a thread follows that leader.
        A process uses its parent. A later `clone` result is the other way to name it.
        The named pid must still be the generation recorded when the child was seen.
        """
        identity = self.identities.get(child_pid) or {}
        tgid = identity.get("tgid")
        if type(tgid) is int and tgid != child_pid:
            if tgid in self.processes and self.owner_still_current(child_pid, "tgid", tgid):
                return tgid
            if tgid in self.processes:
                return None
        parent = identity.get("parent")
        if type(parent) is int and parent in self.processes and self.owner_still_current(child_pid, "parent", parent):
            return parent
        return None

    def inherited_process(self, owner_pid: int) -> Process:
        """Return the owner state from before its unfinished clone, when that state exists."""
        return (self.fork_snapshots.get(owner_pid)
                or self.fork_states.get(owner_pid)
                or self.processes[owner_pid])

    def replay(self, lines: list[str]) -> None:
        """Parse buffered lines after the child has a process record."""
        for line in lines:
            try:
                self.consume(line)
            except (TraceError, ValueError, SyntaxError, IndexError, KeyError, OSError) as error:
                self.note_trace_error(line.encode("utf-8", errors="surrogateescape"), error)

    def adopt_child(self, owner_pid: int, child_pid: int) -> None:
        """Give child_pid the owner's state and parse the events already seen for it."""
        if child_pid in self.processes or owner_pid not in self.processes:
            return
        self.processes[child_pid] = replace(self.inherited_process(owner_pid), parent=owner_pid)
        self.generation_of.setdefault(child_pid, 1)
        self.attached.add(child_pid)
        self.buffer_closed.discard(child_pid)
        identity = self.identities.setdefault(child_pid, {})
        reported = self.processes[child_pid].identity()
        if not identity.get("exe"):
            identity.update(exe=reported["exe"], cmdline=reported["cmdline"])
        identity["parent"] = owner_pid
        identity.setdefault("source", "journal")
        self.remember_owner_generation(child_pid)
        if owner_pid in self.fork_states or owner_pid in self.fork_snapshots or owner_pid in self.snapshot_unresolved:
            self.clone_birth[owner_pid] = (self.current_generation(child_pid), child_pid)
        self.emit({"event": "process", "pid": child_pid, **identity})
        self.replay(self.waiting.pop(child_pid, []))

    def resolve_named_children(self) -> None:
        """Attribute every waiting child whose events name a traced owner.

        One adoption can expose the next child, so this repeats until none remain.
        A child with no such owner stays waiting.
        """
        while True:
            adopted = False
            for child_pid in list(self.waiting):
                if child_pid in self.processes:
                    self.replay(self.waiting.pop(child_pid, []))
                    adopted = True
                    break
                owner = self.named_owner(child_pid)
                if owner is None:
                    continue
                # A dead owner's pid can be reused before this trace sees the new
                # generation. Hold the child. Adopt at the end only when that
                # generation is still current. A clone result can adopt sooner.
                if self.generation_has_exited(owner) and not self._accept_exited_owner:
                    continue
                self.adopt_child(owner, child_pid)
                adopted = True
                break
            if not adopted:
                return

    def release_clone(self, parent_pid: int, *, keep_snapshot: bool) -> None:
        """The clone syscall has finished. A kept snapshot still has no child pid."""
        self.snapshot_unresolved.discard(parent_pid)
        self.inflight_claim.pop(parent_pid, None)
        self.clone_birth.pop(parent_pid, None)
        self.fork_states.pop(parent_pid, None)
        if not keep_snapshot:
            self.fork_snapshots.pop(parent_pid, None)

    def bind_clone_result(self, parent_pid: int, child_pid: int) -> None:
        """Attach `child_pid` only when this result belongs to its current generation.

        A result whose clone already created an earlier generation of this pid
        does not adopt the generation that is live now. Two unresolved clones
        do not choose an owner. A result after the current generation exited,
        from a parent that did not create it, starts the next generation.
        """
        record = self.earlier_clone_record(parent_pid, child_pid)
        generation = self.current_generation(child_pid)
        if record is not None and record[0] != generation:
            return
        if record is not None and self.generation_has_exited(child_pid):
            return
        if (child_pid, generation) in self.ambiguous and child_pid not in self.attached:
            return
        if self.generation_has_exited(child_pid) and child_pid in self.processes:
            self.begin_new_generation(child_pid)
            self.adopt_child(parent_pid, child_pid)
            return
        if child_pid in self.attached and not self.generation_has_exited(child_pid):
            self.replay(self.waiting.pop(child_pid, []))
            return
        if child_pid in self.buffer_closed and child_pid not in self.processes:
            record = self.earlier_clone_record(parent_pid, child_pid)
            generation = self.current_generation(child_pid)
            # Replay the closed buffer only when this result belongs to it.
            # Another parent's clone names the reused pid, not this generation.
            if record is not None and record[0] == generation:
                self.buffer_closed.discard(child_pid)
                self.adopt_child(parent_pid, child_pid)
                return
            self.close_buffered_generation(child_pid)
            self.adopt_child(parent_pid, child_pid)
            return
        if child_pid in self.processes and not self.generation_has_exited(child_pid):
            self.processes.pop(child_pid, None)
        self.adopt_child(parent_pid, child_pid)

    def consume(self, line: str) -> None:
        match = LINE.fullmatch(line)
        if not match:
            return
        pid, name, body = int(match[1]), match[2], match[3]
        self.generation_of.setdefault(pid, 1)
        if self.generation_gate(pid, body) == "ignore":
            return
        identity = self.identities.setdefault(pid, {"exe": None, "cmdline": None, "parent": None})
        if name:
            identity["comm"] = name
        # A resume can name an exited generation after this pid was reused.
        # Apply it before the new generation buffers the line.
        if (body.startswith("<... ") and pid not in self.pending and pid not in self.resumable
                and self.archived_resume_matches(pid, body)):
            self.consume_archived_resume(pid, body, identity)
            return
        if pid not in self.processes:
            if self.root_pid is None and not self.processes:
                self.processes[pid] = Process(str(self.workspace))
                self.root_pid = pid
                self.root_generation = self.generation_of[pid]
            else:
                if pid not in self.waiting:
                    self.note_generation_start(pid)
                    if self.inspect_process is not None:
                        identity.update(self.inspect_process(pid))
                        self.remember_owner_generation(pid)
                        self.emit({"event": "process", "pid": pid, **identity})
                if body.startswith("execve(") and body.endswith("= 0"):
                    executable, end = string_at(body)
                    arguments, _ = array_at(body, end)
                    identity.update(exe=executable, cmdline={"arguments": "<redacted>",
                                                           "argument_count": max(0, len(arguments) - 1)})
                    self.remember_owner_generation(pid)
                    self.emit({"event": "process", "pid": pid, **identity})
                buffered = self.waiting.get(pid, [])
                buffered_bodies = self.bodies_of(buffered)
                if (EXIT.fullmatch(body) and self.named_owner(pid) is None
                        and self.lines_have_no_cache_input(buffered_bodies + [body])):
                    # A dying thread can have no reported clone result. The same
                    # rule covers the killed child of `sh -c sleep`: the child is
                    # still the shell, and the trace is an unfinished exec plus
                    # the kill. Neither line records a file the cache needs.
                    # A completed open, a directory change, or a completed exec
                    # stays queued. A child that names a traced parent is not
                    # in this group. The next event for this pid is a new generation.
                    self.emit_unattributed(pid, buffered_bodies + [body], identity)
                    self.waiting.pop(pid, None)
                    self.identities.pop(pid, None)
                    self.owner_generation.pop(pid, None)
                    self.generation_of[pid] = self.current_generation(pid) + 1
                    return
                self.waiting.setdefault(pid, []).append(line)
                if EXIT.fullmatch(body):
                    self.buffer_closed.add(pid)
                self.resolve_named_children()
                return
        if EXIT.fullmatch(body):
            # strace can show an unfinished syscall when a thread exits.
            # An explicit exit proves that the operation cannot return or read.
            # Keep the prefix so a resume printed after the kill can still be joined.
            # The exit ends this generation. A later non-resume line starts another.
            pending_body = self.pending.pop(pid, None)
            if pending_body is not None:
                self.resumable[pid] = pending_body
                self.archive_resume(pid, pending_body)
            fork = self.fork_states.pop(pid, None)
            if fork is not None:
                event = {"event": "interrupted-fork", "pid": pid, **fork.identity(),
                         "comm": identity.get("comm")}
                self.interrupted_forks.append(event)
                self.emit(event)
            self.attached.discard(pid)
            self.exited_generation[pid] = self.current_generation(pid)
            self.resolve_named_children()
            return
        if "<unfinished ...>" in body:
            self.pending[pid] = body.split("<unfinished ...>", 1)[0]
            if re.match(r"(?:clone3?|fork|vfork)\(", body):
                if pid not in self.fork_states:
                    self.clone_birth.pop(pid, None)
                    self.inflight_claim.pop(pid, None)
                snapshot = replace(self.processes[pid])
                self.fork_states[pid] = snapshot
                self.fork_snapshots[pid] = snapshot
                self.snapshot_unresolved.add(pid)
            return
        stitched = False
        if body.startswith("<... "):
            resumed = re.match(r"<\.\.\. (\w+) resumed>(.*)", body)
            if not resumed:
                return
            syscall, tail = resumed[1], resumed[2]
            prefix = self.pending.pop(pid, None)
            from_current = prefix is not None
            if prefix is None and pid in self.resumable:
                prefix = self.resumable.pop(pid)
                from_current = True
            if from_current:
                self.resumable_generation.pop((pid, self.current_generation(pid)), None)
                stitched = True
                body = prefix + tail
            else:
                self.consume_archived_resume(pid, body, identity)
                return
        process = self.processes.setdefault(pid, Process(str(self.workspace)))
        if re.match(r"(?:clone3?|fork|vfork)\(", body):
            saved = self.fork_states.pop(pid, None)
            if saved is not None:
                self.fork_snapshots[pid] = saved
            elif not stitched:
                # This is a new clone, not the delayed result of an earlier one.
                self.clone_birth.pop(pid, None)
                self.inflight_claim.pop(pid, None)
                self.fork_snapshots[pid] = replace(process)
            child = re.search(r"= (\d+)(?:<[^>]*>)?\s*$", body)
            if child:
                self.bind_clone_result(pid, int(child[1]))
                self.resolve_named_children()
                self.release_clone(pid, keep_snapshot=False)
            else:
                # `= ?` names no child. Keep the snapshot for a child that names this parent.
                self.release_clone(pid, keep_snapshot=True)
                self.resolve_named_children()
            return
        self.apply_operation(pid, process, identity, body)

    def consume_archived_resume(self, pid: int, body: str, identity: dict) -> None:
        """Join a resume to the exited generation that saved the call."""
        resumed = re.match(r"<\.\.\. (\w+) resumed>(.*)", body)
        if not resumed:
            return
        syscall, tail = resumed[1], resumed[2]
        saved = self.take_archived_resume(pid, syscall)
        if saved == "ambiguous":
            raise TraceError("A resumed call matches more than one generation")
        if saved is None:
            if syscall in {"open", "openat", "openat2"} and re.search(r"= \d+<", tail):
                raise TraceError("A resumed read has no saved call")
            return
        saved_prefix, saved_process = saved
        if not saved_prefix.startswith(("open(", "openat(", "openat2(", "chdir(", "execve(")):
            return
        self.apply_operation(pid, saved_process, dict(identity), saved_prefix + tail)

    def apply_operation(self, pid: int, process: Process, identity: dict, body: str) -> None:
        """Record one finished call against `process`.

        A resumed call from an exited generation passes that generation's
        process, so the open stays on its unit.
        """
        if body.startswith("chdir(") and body.endswith("= 0"):
            directory, _ = string_at(body)
            process.cwd = str(Path(process.cwd) / directory)
            return
        if body.startswith("execve(") and body.endswith("= 0"):
            self.consume_exec(pid, process, identity, body)
            return
        if not body.startswith(("open(", "openat(", "openat2(")):
            return
        result = re.search(r"= (\d+)<(.*)>\s*$", body)
        if not result:
            return
        _, filename_end = string_at(body)
        flags = body[filename_end:result.start()]
        if re.search(r"\bO_DIRECTORY\b", flags):
            return
        access = re.search(r"\bO_(RDONLY|WRONLY|RDWR)\b", flags)
        if access is None:
            raise TraceError("Unknown file access mode in an input trace")
        opened = result[2]
        if opened.endswith(" (deleted)"):
            opened = opened[:-10]
        if not opened.startswith("/"):
            return
        self.reject_compiler_config(Path(os.path.normpath(opened)))
        if Path(opened).is_relative_to(self.target):
            return
        writing = access[1] in ("WRONLY", "RDWR")
        if process.unit is None and not writing:
            return
        self.emit({"event": "open", "unit": process.unit, "path": opened,
                   "write": writing, "read": access[1] != "WRONLY"})

    def release_irrelevant_generations(self) -> None:
        """Drop unknown generations that recorded nothing the cache needs.

        See `lines_have_no_cache_input`. The journal keeps an
        `unattributed-exit` event so the lines are not discarded quietly.
        """
        for pid, lines in list(self.waiting.items()):
            if pid in self.processes:
                continue
            bodies = self.bodies_of(lines)
            if self.lines_have_no_cache_input(bodies):
                self.emit_unattributed(pid, bodies, self.identities.get(pid, {}))
                self.waiting.pop(pid, None)
        for key, lines in list(self.retired_waiting.items()):
            bodies = self.bodies_of(lines)
            if self.lines_have_no_cache_input(bodies):
                pid, _generation = key
                self.emit_unattributed(pid, bodies, {})
                self.retired_waiting.pop(key, None)

    def consume_exec(self, pid: int, process: Process, identity: dict, body: str) -> None:
        executable, end = string_at(body)
        arguments, end = array_at(body, end)
        environment, _ = array_at(body, end)
        process.exe = executable
        process.argument_count = max(0, len(arguments) - 1)
        identity.update(process.identity(), source="journal")
        self.emit({"event": "process", "pid": pid, **identity})

        env = dict(item.split("=", 1) for item in environment if "=" in item)
        same_root = self.root_generation is None or self.generation_of.get(pid) == self.root_generation
        if pid == self.root_pid and same_root and env.get("CARGO_HOME"):
            self.cargo_home = normalized_path(env["CARGO_HOME"], process.cwd)
        wrapper = self.compiler_wrapper(process.cwd, env)
        path = normalized_path(executable, process.cwd)
        loaded = resolve_program(executable, process.cwd, env)
        if self.dx is not None and loaded == self.dx:
            process.from_pinned_dx = True
        if path.name == "dx" or process.from_pinned_dx:
            process.via_dx = True
        compiler = self.resolved_compiler(loaded, process.cwd, env)
        if wrapper is not None and loaded == wrapper:
            # The child rustc records the unit after dx runs the compiler.
            if len(arguments) < 2 or not self.resolves_compiler(arguments[1], process.cwd, env):
                raise TraceError(UNSUPPORTED_COMPILER)
            return
        if is_compiler_exec(Path(executable), loaded, arguments) and compiler != self.compiler:
            if not (process.from_pinned_dx and metadata_free_probe(arguments)):
                raise TraceError(UNSUPPORTED_COMPILER)

        # Cargo 1.100.0 runs `build_script_<stem>`. A `build-script-` name is not a script.
        if path.name.startswith("build_script_") and under_profile_build(self.target, path):
            self.record_build_script(process, path, env)
        if compiler == self.compiler and cargo_rustc_metadata(arguments):
            self.record_compile(process, arguments, env)

    def compiler_wrapper(self, cwd: str, env: dict[str, str]) -> Path | None:
        """Return the workspace wrapper after checking Cargo compiler settings."""
        rustc_wrapper_name, workspace_wrapper_name = COMPILER_WRAPPER_ENV
        if env.get(rustc_wrapper_name):
            raise TraceError(UNSUPPORTED_COMPILER)
        workspace_wrapper = env.get(workspace_wrapper_name)
        wrapper = None
        if workspace_wrapper:
            wrapper = resolve_program(workspace_wrapper, cwd, env)
            if wrapper != self.dx:
                raise TraceError(UNSUPPORTED_COMPILER)
        # Cargo sets RUSTC on a build script after it resolves the compiler.
        rustc = env.get("RUSTC")
        if rustc and not self.resolves_compiler(rustc, cwd, env):
            raise TraceError(UNSUPPORTED_COMPILER)
        return wrapper

    def record_build_script(self, process: Process, executable: Path, env: dict[str, str]) -> None:
        compile_fingerprint = build_unit_executable_fingerprint(self.target, executable)
        marker = "absent" if compile_fingerprint is None else test_marker_kind(compile_fingerprint)
        if marker == "test":
            return
        if marker == "unknown":
            raise TraceError("Unknown build script unit layout")

        package = env.get("CARGO_PKG_NAME")
        manifest = env.get("CARGO_MANIFEST_DIR")
        out = env.get("OUT_DIR")
        if not package or not manifest or not out:
            raise TraceError("Unknown build script unit layout")
        out_dir = normalized_path(out, process.cwd)
        # A nested build's OUT_DIR is inside the parent run's output.
        if self.nested_output(process, out_dir):
            return
        fingerprint = build_unit_build_script_fingerprint(
            self.target, executable, out_dir, package, env.get("TARGET") or None)
        if fingerprint is None:
            raise TraceError("Unknown build script unit layout")
        fingerprint_ready(fingerprint, run=True)
        self.record_unit(process, fingerprint.relative_to(self.target).as_posix(), "run", manifest)

    def record_compile(self, process: Process, arguments: list[str], env: dict[str, str]) -> None:
        package = env.get("CARGO_PKG_NAME")
        manifest = env.get("CARGO_MANIFEST_DIR")
        destination = flag(arguments, "--out-dir")
        crate = flag(arguments, "--crate-name")
        if not package or not manifest or not destination or not crate:
            raise TraceError("Unknown rustc unit layout")
        directory = normalized_path(destination, process.cwd)
        if self.nested_output(process, directory):
            return
        fingerprint = fingerprint_from_out(directory)
        if fingerprint is None or not profile_inside_target(self.target, fingerprint_profile(fingerprint)):
            raise TraceError("Unknown rustc unit layout")
        path_package = fingerprint.parents[1].name
        if path_package != package:
            raise TraceError(f"The target package {path_package} does not match CARGO_PKG_NAME {package}")
        key = fingerprint.relative_to(self.target).as_posix()
        # The proxy and the real compiler can exec in the same process.
        if process.unit == key and process.unit_kind == "compile":
            return
        suffix = extra_filename(arguments)
        if process.unit == key or (suffix is not None and not UNIT_ID.fullmatch(suffix)):
            raise TraceError("Unknown rustc unit layout")
        fingerprint_ready(fingerprint, run=False)
        dep_name = f"{crate}-{suffix}.d" if suffix is not None else f"{crate}.d"
        self.record_unit(process, key, "compile", manifest, str(directory / dep_name))

    def nested_output(self, process: Process, directory: Path) -> bool:
        if not inside_unit_out(self.target, directory):
            return False
        if process.unit is None:
            raise TraceError("A nested build has no outer unit")
        return True

    def record_unit(self, process: Process, key: str, kind: str, manifest: str, dep_info: str | None = None) -> None:
        process.unit = key
        process.unit_kind = kind
        self.emit({"event": "unit", "unit": key, "kind": kind,
                   "package": manifest, "cwd": process.cwd, "dep_info": dep_info,
                   "via_dx": process.via_dx})

    def is_cargo_config(self, path: Path) -> bool:
        """Return true for a Cargo config path the build can read.

        Cargo reads `.cargo/config.toml` and `.cargo/config` from the project parents.
        It also reads `config.toml` or `config` in `CARGO_HOME`.
        """
        if path.name not in ("config.toml", "config"):
            return False
        if path.parent.name == ".cargo":
            return True
        if self.cargo_home is None:
            return False
        if path.parent == self.cargo_home:
            return True
        try:
            return path.parent.resolve() == self.cargo_home.resolve()
        except OSError:
            return False

    def reject_compiler_config(self, path: Path) -> None:
        """Raise when a Cargo config selects another compiler or a wrapper."""
        if not self.is_cargo_config(path):
            return
        try:
            parsed = tomllib.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeError, tomllib.TOMLDecodeError) as error:
            raise TraceError("A Cargo config is unreadable.") from error
        build = parsed.get("build")
        if isinstance(build, dict) and (COMPILER_CONFIG_KEYS & set(build)):
            raise TraceError(UNSUPPORTED_COMPILER)

    def executable_in_target(self, raw: bytes) -> str | None:
        """Return the execve path relative to the target, or None.

        The raw line can hold credentials in its arguments and environment.
        Only an absolute executable inside the traced target is safe to keep.
        """
        if b"execve(" not in raw:
            return None
        try:
            executable, _ = string_at(raw.decode("utf-8", errors="surrogateescape"))
        except (TraceError, ValueError):
            return None
        path = Path(os.path.normpath(executable))
        if not path.is_absolute() or not path.is_relative_to(self.target):
            return None
        return path.relative_to(self.target).as_posix()

    def feed(self, stream) -> None:
        for raw in stream:
            try:
                self.consume(raw.decode("utf-8", errors="surrogateescape").rstrip("\n"))
            except (TraceError, ValueError, SyntaxError, IndexError, KeyError, OSError) as error:
                # A raw line can contain credentials. Record no argument and no environment value.
                self.note_trace_error(raw, error)
        try:
            # Exited owners adopt now, after every reuse in the trace has been seen.
            self._accept_exited_owner = True
            self.resolve_named_children()
            self.release_irrelevant_generations()
        except (TraceError, ValueError, SyntaxError, IndexError, KeyError, OSError) as error:
            self.note_trace_error(b"", error)
        finally:
            self._accept_exited_owner = False
        retired = list(self.retired_waiting)
        if self.pending or self.waiting or retired:
            self.errors += len(self.pending) + len(self.waiting) + len(retired)
            event = {"event": "incomplete-processes",
                     "pending": {pid: {"unit": self.processes[pid].unit,
                                       "operation": operation_name(body)} for pid, body in self.pending.items()},
                     "waiting": list(self.waiting),
                     "waiting_processes": {pid: self.identities[pid] for pid in self.waiting},
                     "interrupted_forks": self.interrupted_forks}
            if retired:
                event["retired"] = [pid for pid, _generation in retired]
            self.emit(event)
        self.emit({"event": "complete", "errors": self.errors})


def require_trace_environment(env: dict[str, str], workspace: Path, target: Path, rustup_home: str) -> None:
    """Stop when the trace environment does not match the pins.

    On GitHub Actions, `RUSTUP_HOME` must equal the pinned home.
    A local trace requires an existing `RUSTUP_HOME` directory.
    `CARGO_TARGET_DIR` must equal the session target.
    `RUSTUP_TOOLCHAIN` must be unset, or it must equal the channel in `rust-toolchain.toml`.
    The target comparison uses the real path.
    """
    home = env.get("RUSTUP_HOME")
    if env.get("GITHUB_ACTIONS") == "true":
        if home is None or Path(home).resolve() != Path(rustup_home).resolve():
            raise TraceError(UNSUPPORTED_COMPILER)
    elif not home or not Path(home).is_dir():
        raise TraceError(UNSUPPORTED_COMPILER)
    cargo_target = env.get("CARGO_TARGET_DIR")
    if cargo_target is None or Path(cargo_target).resolve() != Path(target).resolve():
        raise TraceError(UNSUPPORTED_COMPILER)
    toolchain = env.get("RUSTUP_TOOLCHAIN")
    if toolchain is not None and toolchain != pinned_channel(workspace):
        raise TraceError(UNSUPPORTED_COMPILER)


def trace(workspace: Path, target: Path, journal: Path, command: list[str]) -> int:
    # Reject a bad pin before the first compiler query. dx probes nightly before it builds.
    env = rustup_environment()
    require_trace_environment(env, workspace, target, shared_rustup_home())
    dx_version = dioxus_cli_version()
    compiler = supported_compiler(workspace)
    dx = pinned_dx(env, str(workspace), dx_version)
    read_fd, write_fd = os.pipe()
    journal.parent.mkdir(parents=True, exist_ok=True)
    with journal.open("w") as output, os.fdopen(read_fd, "rb") as stream:
        parser = Parser(
            workspace, target, output, inspect_process=process_snapshot,
            compiler=compiler,
            rustup=rustup_binary(),
            dx=dx,
        )
        reader = threading.Thread(target=parser.feed, args=(stream,))
        reader.start()
        try:
            process = subprocess.Popen([
                "strace", "-f", "--seccomp-bpf", "-q", "-v", "-s", "1048576", "-yy", "-Y",
                "-e", "trace=execve,clone,clone3,fork,vfork,chdir,open,openat,openat2",
                "-o", f"/dev/fd/{write_fd}", "--", *command,
            ], cwd=workspace, env=env, pass_fds=(write_fd,))
        finally:
            os.close(write_fd)
        status = process.wait()
        reader.join()
    if parser.errors:
        print(f"Input trace rejected {parser.errors} operations. Read the error events in {journal}.", file=sys.stderr)
    return status if status else (1 if parser.errors else 0)
