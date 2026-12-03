"""Scan the root Cargo lockfile and apply the reviewed OSV exceptions."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
import tomllib
import urllib.request
from dataclasses import dataclass
from datetime import date, datetime, timezone
from pathlib import Path


SCANNER_VERSION = "2.7.1"
SCANNER_ASSETS = {
    "x86_64": ("amd64", "fb7dab19a8bd9bbe5c3189f09d4b7ee1820c9553a23bac202648a56efd2f6ee8"),
    "aarch64": ("arm64", "983d22fbad9724514e3fcc6acc83b5fa64c5ffa6b0d9f510028f22c1b223ff81"),
}
LOCKFILE = Path("Cargo.lock")
EXCEPTION_FILE = Path("osv-scanner.toml")
ISSUE_MARKER = "<!-- jbotci-cargo-advisories -->"
ISSUE_TITLE = "Review Cargo advisories from the daily scan"


@dataclass(frozen=True)
class Finding:
    id: str
    aliases: frozenset[str]
    package: str
    version: str

    def describe(self) -> str:
        return f"`{self.package} {self.version}`: [{self.id}](https://osv.dev/vulnerability/{self.id})"


def install_scanner(directory: Path) -> Path:
    if platform.system() != "Linux" or platform.machine() not in SCANNER_ASSETS:
        raise ValueError("The pinned scanner assets support Linux amd64 and arm64.")
    arch, checksum = SCANNER_ASSETS[platform.machine()]
    url = (
        f"https://github.com/google/osv-scanner/releases/download/v{SCANNER_VERSION}/"
        f"osv-scanner_linux_{arch}"
    )
    with urllib.request.urlopen(url, timeout=30) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError("OSV-Scanner download checksum differs from the pin.")
    executable = directory / "osv-scanner"
    executable.write_bytes(data)
    executable.chmod(0o755)
    return executable.resolve()


def read_findings(path: Path, lockfile: Path) -> list[Finding]:
    sources = json.loads(path.read_text(encoding="utf-8"))["results"]
    if len(sources) != 1 or not sources[0]["packages"]:
        raise ValueError("The scanner did not report packages for one lockfile.")
    source = sources[0]["source"]
    if source["type"] != "lockfile" or Path(source["path"]).resolve() != lockfile.resolve():
        raise ValueError("The scanner reported a different input from the root lockfile.")

    findings = set()
    for entry in sources[0]["packages"]:
        package = entry["package"]
        ids = {item["id"] for item in entry.get("vulnerabilities", [])}
        grouped = set()
        for group in entry.get("groups", []):
            group_ids = set(group["ids"])
            if not group_ids or grouped & group_ids:
                raise ValueError("The scanner returned an empty or overlapping advisory group.")
            grouped.update(group_ids)
            # Prefer RustSec when the group contains a RustSec record.
            canonical = min(group_ids, key=lambda id: (not id.startswith("RUSTSEC-"), id))
            aliases = frozenset(group_ids.union(group["aliases"]))
            findings.add(Finding(canonical, aliases, package["name"], package["version"]))
        if grouped != ids:
            raise ValueError("The scanner's advisory groups differ from its advisory records.")
    return sorted(findings, key=lambda item: (item.id, item.package, item.version))


def scan(scanner: Path, directory: Path, lockfile: Path) -> None:
    logs = directory / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    raw = logs / "results.json"
    raw.unlink(missing_ok=True)
    exit_code = logs / "exit-code.txt"
    exit_code.unlink(missing_ok=True)
    (logs / "inputs.txt").write_text(
        f"Retrieved at {datetime.now(timezone.utc).isoformat()}\n"
        f"SHA-256 {hashlib.sha256(lockfile.read_bytes()).hexdigest()}  {lockfile}\n",
        encoding="utf-8",
    )
    with (logs / "version.txt").open("w", encoding="utf-8") as version:
        subprocess.run([scanner, "--version"], stdout=version, check=True, timeout=10)
    # Read all findings once so obsolete exceptions remain visible to the policy check.
    with (logs / "scanner.stderr").open("w", encoding="utf-8") as stderr:
        result = subprocess.run(
            [
                scanner, "scan", "source", "-L", lockfile, "--config", "/dev/null",
                "--all-packages", "--all-vulns", "--format", "json", "--verbosity", "error",
                "--output-file", raw,
            ],
            stderr=stderr,
            timeout=120,
        )
    exit_code.write_text(f"{result.returncode}\n", encoding="utf-8")
    completed_findings(logs, lockfile)


def completed_findings(logs: Path, lockfile: Path) -> list[Finding]:
    code = (logs / "exit-code.txt").read_text(encoding="utf-8").strip()
    errors = (logs / "scanner.stderr").read_text(encoding="utf-8").strip()
    # The scanner can return 1 for findings even if a plugin also logged an error.
    if code not in {"0", "1"} or errors:
        raise ValueError(f"OSV scan incomplete (exit {code}). {errors}")
    findings = read_findings(logs / "results.json", lockfile)
    if bool(findings) != (code == "1"):
        raise ValueError("The scanner exit code disagrees with its findings.")
    return findings


def read_exceptions(path: Path) -> dict[str, date]:
    with path.open("rb") as config:
        document = tomllib.load(config)
    entries = document.get("IgnoredVulns", [])
    if document.keys() - {"IgnoredVulns"} or not isinstance(entries, list):
        raise ValueError("Only IgnoredVulns entries are allowed in the exception file.")
    exceptions = {}
    for entry in entries:
        if not isinstance(entry, dict) or entry.keys() != {"id", "reason", "effectiveUntil"}:
            raise ValueError("Each exception requires exactly id, reason, and effectiveUntil.")
        id, reason, expires = entry["id"], entry["reason"], entry["effectiveUntil"]
        if not isinstance(id, str) or not id or id != id.strip() or id in exceptions:
            raise ValueError(f"Invalid or duplicate exception ID {id!r}.")
        if not isinstance(reason, str) or not reason.strip() or type(expires) is not date:
            raise ValueError(f"{id} requires a nonempty reason and an expiry date.")
        exceptions[id] = expires
    return exceptions


def apply_policy(
    findings: list[Finding], exceptions: dict[str, date], today: date,
) -> tuple[list[Finding], list[str], list[str]]:
    expired = {id for id, expiry in exceptions.items() if expiry <= today}
    errors = [f"Exception {id} expired on {exceptions[id]} (UTC)." for id in sorted(expired)]
    seen = set()
    unapproved = []
    for finding in findings:
        matches = finding.aliases & exceptions.keys()
        seen.update(matches)
        if len(matches) > 1:
            errors.append(f"Use one exception for {finding.id}: {', '.join(sorted(matches))}.")
        if not (matches - expired):
            unapproved.append(finding)
    obsolete = sorted(exceptions.keys() - seen)
    return unapproved, obsolete, errors


def gh_api(args: list[str], body: dict[str, str] | None = None):
    result = subprocess.run(
        ["gh", "api", *args],
        input=json.dumps(body) if body is not None else None,
        stdout=subprocess.PIPE,
        text=True,
        check=True,
        timeout=30,
    )
    return json.loads(result.stdout)


def update_issue(findings: list[Finding], repository: str, sha: str, run_id: str) -> None:
    if not findings:
        return
    issues_path = f"repos/{repository}/issues"
    pages = gh_api([
        "--paginate", "--slurp",
        f"{issues_path}?state=open&per_page=100",
    ])
    matches = [
        issue for page in pages for issue in page
        if "pull_request" not in issue
        and (issue.get("user") or {}).get("login") == "github-actions[bot]"
        and ISSUE_MARKER in (issue.get("body") or "").splitlines()
    ]
    if len(matches) > 1:
        raise ValueError("More than one open Cargo advisory tracking issue exists.")

    run_url = f"https://github.com/{repository}/actions/runs/{run_id}"
    lines = [
        ISSUE_MARKER, "",
        f"The [daily OSV scan]({run_url}) found advisories without a current exception.",
        f"Scanned main commit `{sha}`.", "",
        *(f"- {finding.describe()}" for finding in findings),
    ]
    payload = {"title": ISSUE_TITLE, "body": "\n".join(lines)}
    if matches:
        issue = gh_api(["--method", "PATCH", f"{issues_path}/{matches[0]['number']}", "--input", "-"], payload)
    else:
        issue = gh_api(["--method", "POST", issues_path, "--input", "-"], payload)
    print(f"Tracking issue: {issue['html_url']}")


def check(directory: Path, track: bool) -> int:
    findings = completed_findings(directory / "logs", LOCKFILE)
    exceptions = read_exceptions(EXCEPTION_FILE)
    unapproved, obsolete, errors = apply_policy(findings, exceptions, datetime.now(timezone.utc).date())

    print(f"OSV matched {len(findings)} advisory groups. {len(unapproved)} lack a current exception.")
    for finding in unapproved:
        print(finding.describe())
    for id in obsolete:
        print(f"Obsolete exception: {id}")
    for error in errors:
        print(error, file=sys.stderr)
    if track and unapproved:
        update_issue(unapproved, os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"], os.environ["GITHUB_RUN_ID"])
    return int(bool(errors or (unapproved and not track)))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("scan", "check"):
        command = commands.add_parser(name)
        command.add_argument("directory", type=Path)
    commands.choices["check"].add_argument("--track", action="store_true")
    args = parser.parse_args()
    try:
        if args.command == "scan":
            args.directory.mkdir(parents=True, exist_ok=True)
            scan(install_scanner(args.directory), args.directory, LOCKFILE)
            return 0
        return check(args.directory, args.track)
    except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as error:
        print(f"Cargo advisory run failed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
