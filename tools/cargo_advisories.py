"""Scan tracked Cargo lockfiles and apply the reviewed OSV exceptions."""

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
from collections.abc import Iterator
from dataclasses import dataclass
from datetime import date, datetime, timezone
from pathlib import Path


SCANNER_VERSION = "2.7.1"
SCANNER_ASSETS = {
    "x86_64": ("amd64", "fb7dab19a8bd9bbe5c3189f09d4b7ee1820c9553a23bac202648a56efd2f6ee8"),
    "aarch64": ("arm64", "983d22fbad9724514e3fcc6acc83b5fa64c5ffa6b0d9f510028f22c1b223ff81"),
}
EXCEPTION_FILE = Path("osv-scanner.toml")
SCAN_PATHSPEC = (
    "Cargo.lock",
    ":(glob)**/Cargo.lock",
    str(EXCEPTION_FILE),
    "tools/cargo_advisories.py",
    ".github/workflows/cargo-advisories.yml",
)
ISSUE_MARKER = "<!-- jbotci-cargo-advisories -->"
ISSUE_TITLE = "Review Cargo advisories from the daily scan"


@dataclass(frozen=True)
class Finding:
    advisory_id: str
    aliases: frozenset[str]
    package: str
    version: str
    lockfile: Path

    def describe(self) -> str:
        url = f"https://osv.dev/vulnerability/{self.advisory_id}"
        return f"`{self.package} {self.version}` in `{self.lockfile}` ([{self.advisory_id}]({url}))"


def cargo_lockfiles() -> list[Path]:
    output = subprocess.check_output(["git", "ls-files", "-z", "--", *SCAN_PATHSPEC])
    tracked_files = (Path(os.fsdecode(path)) for path in output.split(b"\0") if path)
    lockfiles = [path for path in tracked_files if path.name == "Cargo.lock"]
    if not lockfiles:
        raise ValueError("There are no tracked Cargo lockfiles to scan.")
    return lockfiles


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


def read_findings(path: Path, lockfiles: list[Path]) -> list[Finding]:
    sources = json.loads(path.read_text(encoding="utf-8"))["results"]
    pending = {lockfile.absolute(): lockfile for lockfile in lockfiles}
    findings = set()
    for result in sources:
        source = result["source"]
        lockfile = pending.pop(Path(source["path"]).absolute(), None)
        if source["type"] != "lockfile" or lockfile is None:
            raise ValueError(f"The scanner reported an unexpected or repeated source {source['path']!r}.")
        if not result["packages"]:
            raise ValueError(f"The scanner did not report packages for {lockfile}.")
        findings.update(lockfile_findings(result["packages"], lockfile))
    if pending:
        missing = ", ".join(str(lockfile) for lockfile in pending.values())
        raise ValueError(f"The scanner did not report packages for {missing}.")
    return sorted(findings, key=lambda item: (item.advisory_id, item.lockfile, item.package, item.version))


def lockfile_findings(packages: list[dict], lockfile: Path) -> Iterator[Finding]:
    for entry in packages:
        package = entry["package"]
        ids = {item["id"] for item in entry.get("vulnerabilities", [])}
        grouped = set()
        for group in entry.get("groups", []):
            group_ids = set(group["ids"])
            if not group_ids or grouped & group_ids:
                raise ValueError("The scanner returned an empty or overlapping advisory group.")
            grouped.update(group_ids)
            aliases = frozenset(group_ids.union(group["aliases"]))
            canonical = min(aliases, key=lambda advisory_id: (not advisory_id.startswith("RUSTSEC-"), advisory_id))
            yield Finding(canonical, aliases, package["name"], package["version"], lockfile)
        if grouped != ids:
            raise ValueError("The scanner's advisory groups differ from its advisory records.")


def scan(scanner: Path, directory: Path, lockfiles: list[Path], exception_file: Path) -> None:
    logs = directory / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    raw = logs / "results.json"
    raw.unlink(missing_ok=True)
    exit_code = logs / "exit-code.txt"
    exit_code.unlink(missing_ok=True)
    (logs / "policy.md").unlink(missing_ok=True)
    try:
        policy_digest = hashlib.sha256(exception_file.read_bytes()).hexdigest()
    except OSError as error:
        report_policy_error(logs, exception_file, error)
        raise
    (logs / "inputs.txt").write_text(
        f"Retrieved at {datetime.now(timezone.utc).isoformat()}\n"
        + "".join(
            f"SHA-256 {hashlib.sha256(path.read_bytes()).hexdigest()}  {path}\n"
            for path in lockfiles
        )
        + f"SHA-256 {policy_digest}  {exception_file}\n",
        encoding="utf-8",
    )
    with (logs / "version.txt").open("w", encoding="utf-8") as version:
        subprocess.run([scanner, "--version"], stdout=version, check=True, timeout=10)
    lockfile_args = [argument for lockfile in lockfiles for argument in ("-L", lockfile)]
    # Ask for unfiltered results so the policy can find obsolete exceptions.
    with (logs / "scanner.stderr").open("w", encoding="utf-8") as stderr:
        result = subprocess.run(
            [
                scanner, "scan", "source", *lockfile_args, "--config", "/dev/null",
                "--all-packages", "--all-vulns", "--format", "json", "--verbosity", "error",
                "--output-file", raw,
            ],
            stderr=stderr,
            timeout=120,
        )
    exit_code.write_text(f"{result.returncode}\n", encoding="utf-8")
    completed_findings(logs, lockfiles)


def completed_findings(logs: Path, lockfiles: list[Path]) -> list[Finding]:
    code = (logs / "exit-code.txt").read_text(encoding="utf-8").strip()
    errors = (logs / "scanner.stderr").read_text(encoding="utf-8").strip()
    # The scanner can return 1 for findings even if a plugin also logged an error.
    if code not in {"0", "1"} or errors:
        raise ValueError(f"OSV scan incomplete (exit {code}). {errors}")
    findings = read_findings(logs / "results.json", lockfiles)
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
        advisory_id, reason, expires = entry["id"], entry["reason"], entry["effectiveUntil"]
        if (
            not isinstance(advisory_id, str)
            or not advisory_id
            or advisory_id != advisory_id.strip()
            or advisory_id in exceptions
        ):
            raise ValueError(f"Invalid or duplicate exception ID {advisory_id!r}.")
        if not isinstance(reason, str) or not reason.strip() or type(expires) is not date:
            raise ValueError(f"{advisory_id} requires a nonempty reason and an expiry date.")
        exceptions[advisory_id] = expires
    return exceptions


@dataclass
class PolicyResult:
    unapproved: list[Finding]
    expired_findings: list[Finding]
    expired: dict[str, date]
    obsolete: list[str]
    errors: list[str]

    def report(self) -> str:
        sections = (
            ("Advisories without an exception", [finding.describe() for finding in self.unapproved]),
            ("Findings with expired exceptions", [finding.describe() for finding in self.expired_findings]),
            ("Expired exceptions", [f"`{key}` expired on {expiry} (UTC)." for key, expiry in self.expired.items()]),
            ("Obsolete exceptions", [f"`{key}`" for key in self.obsolete]),
            ("Exception policy errors", self.errors),
        )
        return "\n\n".join(
            f"### {heading}\n\n" + "\n".join(f"- {entry}" for entry in entries)
            for heading, entries in sections if entries
        )


def apply_policy(
    findings: list[Finding], exceptions: dict[str, date], today: date,
) -> PolicyResult:
    expired = {key: exceptions[key] for key in sorted(exceptions) if exceptions[key] <= today}
    errors = []
    seen = set()
    unapproved = []
    expired_findings = []
    for finding in findings:
        matches = finding.aliases & exceptions.keys()
        seen.update(matches)
        for alias in sorted(matches - {finding.advisory_id}):
            errors.append(
                f"{finding.describe()} uses alias `{alias}`. Use `{finding.advisory_id}` for the exception."
            )
        if finding.advisory_id in expired:
            expired_findings.append(finding)
        if not matches:
            unapproved.append(finding)
    obsolete = sorted(exceptions.keys() - seen)
    return PolicyResult(unapproved, expired_findings, expired, obsolete, errors)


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


def update_issue(report: str, repository: str, sha: str, run_id: str, *, label: str, reason: str) -> None:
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
    if not matches and not (report or reason):
        return

    run_url = f"https://github.com/{repository}/actions/runs/{run_id}"
    status = f"[{label}]({run_url}) for main commit `{sha}`."
    if reason:
        status += f" {reason}"
    elif not report:
        status += " The latest daily scan was clean."
    payload = {"title": ISSUE_TITLE, "body": "\n\n".join(part for part in (ISSUE_MARKER, status, report) if part)}
    if matches:
        issue = gh_api(["--method", "PATCH", f"{issues_path}/{matches[0]['number']}", "--input", "-"], payload)
    else:
        issue = gh_api(["--method", "POST", issues_path, "--input", "-"], payload)
    print(f"Tracking issue: {issue['html_url']}")


def report_policy_error(logs: Path, exception_file: Path, error: OSError | ValueError) -> None:
    message = f"Could not read exception policy in `{exception_file}`. {error}"
    print(message, file=sys.stderr)
    (logs / "policy.md").write_text(f"### Exception policy errors\n\n- {message}\n", encoding="utf-8")


def check(directory: Path, lockfiles: list[Path], exception_file: Path, today: date, *, daily: bool) -> int:
    logs = directory / "logs"
    findings = completed_findings(logs, lockfiles)
    try:
        exceptions = read_exceptions(exception_file)
    except (ValueError, OSError) as error:
        report_policy_error(logs, exception_file, error)
        return 2

    policy = apply_policy(findings, exceptions, today)
    report = policy.report()
    (logs / "policy.md").write_text(report, encoding="utf-8")
    print(f"OSV matched {len(findings)} advisory groups. {len(policy.unapproved)} have no exception.")
    if report:
        print(report)
    return int(bool(policy.expired or policy.errors or (policy.unapproved and not daily)))


def publish(directory: Path, *, incomplete: str | None = None, failed: str | None = None) -> None:
    policy = directory / "logs" / "policy.md"
    label = "Daily scan"
    if incomplete is not None:
        label = "Incomplete daily scan"
    elif failed is not None:
        label = "Failed daily scan"
    reason = incomplete or failed or ""
    report = "" if reason and not policy.exists() else policy.read_text(encoding="utf-8")
    update_issue(
        report, os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"], os.environ["GITHUB_RUN_ID"],
        label=label, reason=reason,
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("scan", "check", "publish"):
        command = commands.add_parser(name)
        command.add_argument("directory", type=Path)
    commands.choices["check"].add_argument("--daily", action="store_true")
    status = commands.choices["publish"].add_mutually_exclusive_group()
    status.add_argument("--incomplete", metavar="REASON")
    status.add_argument("--failed", metavar="REASON")
    args = parser.parse_args()
    try:
        if args.command == "publish":
            publish(args.directory, incomplete=args.incomplete, failed=args.failed)
            return 0
        lockfiles = cargo_lockfiles()
        if args.command == "scan":
            args.directory.mkdir(parents=True, exist_ok=True)
            scan(install_scanner(args.directory), args.directory, lockfiles, EXCEPTION_FILE)
            return 0
        return check(args.directory, lockfiles, EXCEPTION_FILE, datetime.now(timezone.utc).date(), daily=args.daily)
    except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as error:
        print(f"Cargo advisory run failed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
