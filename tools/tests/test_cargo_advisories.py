"""Exercise the advisory policy and workflow without writing GitHub issues."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest.mock import patch

import yaml

from tools import cargo_advisories as gate


REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = REPOSITORY_ROOT / ".github/workflows/cargo-advisories.yml"
RUSTSEC = "RUSTSEC-2024-0429"
GHSA = "GHSA-wrw7-89jp-8q8g"
CVE = "CVE-2024-0000"


class AdvisoryPolicyTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.lockfile = self.root / "Cargo.lock"
        self.lockfiles = [self.lockfile]
        self.config = self.root / "osv-scanner.toml"
        self.logs = self.root / "logs"
        self.logs.mkdir()
        self.lockfile.write_text("root lock", encoding="utf-8")
        self.config.write_text("", encoding="utf-8")
        self.env = {
            "GITHUB_REPOSITORY": "example/jbotci",
            "GITHUB_SHA": "a" * 40,
            "GITHUB_RUN_ID": "953",
        }
        self.set_scan()

    def set_scan(self, ids=(), *, aliases=(), findings_in=None, code=None, stderr=""):
        findings_in = self.lockfiles if findings_in is None else findings_in
        results = []
        for lockfile in self.lockfiles:
            package = {"package": {"name": "glib", "version": "0.18.5"}}
            if ids and lockfile in findings_in:
                package.update(
                    vulnerabilities=[{"id": advisory_id} for advisory_id in ids],
                    groups=[{"ids": list(ids), "aliases": list(aliases)}],
                )
            results.append({
                "source": {"path": str(lockfile), "type": "lockfile"},
                "packages": [package],
            })
        (self.logs / "results.json").write_text(json.dumps({"results": results}), encoding="utf-8")
        (self.logs / "exit-code.txt").write_text(str(int(bool(ids)) if code is None else code), encoding="utf-8")
        (self.logs / "scanner.stderr").write_text(stderr, encoding="utf-8")

    def add_vendor_lock(self):
        lockfile = self.root / "vendor/wrapped/Cargo.lock"
        lockfile.parent.mkdir(parents=True)
        lockfile.write_text("vendor lock", encoding="utf-8")
        self.lockfiles.append(lockfile)
        return lockfile

    def exception(self, advisory_id=RUSTSEC, *, expiry="2027-03-01", reason="Approved test exception."):
        with self.config.open("a", encoding="utf-8") as config:
            config.write(f'[[IgnoredVulns]]\nid = "{advisory_id}"\n')
            if reason is not None:
                config.write(f'reason = "{reason}"\n')
            if expiry is not None:
                config.write(f"effectiveUntil = {expiry}\n")

    def run_check(self, *, daily=False, today=date(2026, 12, 3)):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = gate.check(self.root, self.lockfiles, self.config, today, daily=daily)
        return code, stdout.getvalue(), stderr.getvalue()

    def run_publish(self, *, incomplete=False):
        with patch.dict(os.environ, self.env), contextlib.redirect_stdout(io.StringIO()):
            gate.publish(self.root, incomplete=incomplete)

    def create_issue(self, *, incomplete=False):
        issue = {"number": 42, "html_url": "https://example.com/issues/42"}
        with patch.object(gate, "gh_api", side_effect=[[[]], issue]) as api:
            self.run_publish(incomplete=incomplete)
        args, payload = api.call_args_list[1].args
        self.assertEqual(args, ["--method", "POST", "repos/example/jbotci/issues", "--input", "-"])
        self.assertIn("https://github.com/example/jbotci/actions/runs/953", payload["body"])
        return {**issue, "body": payload["body"], "user": {"login": "github-actions[bot]"}}

    def test_checked_in_exceptions_use_the_policy_schema(self):
        gate.read_exceptions(REPOSITORY_ROOT / "osv-scanner.toml")

    def test_clean_scan_leaves_tracker_alone(self):
        with patch.object(gate, "gh_api") as api:
            self.assertEqual(self.run_check()[0], 0)
            self.assertEqual(self.run_check(daily=True)[0], 0)
            self.run_publish()
        api.assert_not_called()

    def test_unexcepted_vendored_finding_blocks_pr_and_creates_then_updates_one_issue(self):
        vendored = self.add_vendor_lock()
        self.set_scan((RUSTSEC, GHSA), findings_in=[vendored])
        code, stdout, _ = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn(str(vendored), stdout)
        self.assertNotIn(str(self.lockfile), stdout)

        self.assertEqual(self.run_check(daily=True)[0], 0)
        issue = self.create_issue()
        self.assertEqual(issue["body"].count(RUSTSEC), 2)  # Link text and destination.
        self.assertIn(str(vendored), issue["body"])
        self.assertNotIn(GHSA, issue["body"])

        other_user = {**issue, "number": 43, "user": {"login": "contributor"}}
        with patch.object(gate, "gh_api", side_effect=[[[other_user], [issue]], issue]) as api:
            self.run_publish()
        args, _ = api.call_args_list[1].args
        self.assertEqual(args, ["--method", "PATCH", "repos/example/jbotci/issues/42", "--input", "-"])

    def test_keeps_findings_for_each_lockfile_when_they_share_an_advisory(self):
        vendored = self.add_vendor_lock()
        self.set_scan((RUSTSEC,))
        _, stdout, _ = self.run_check()
        self.assertIn("OSV matched 2 advisory groups", stdout)
        for lockfile in (self.lockfile, vendored):
            self.assertIn(str(lockfile), stdout)
        self.exception()
        self.assertEqual(self.run_check()[0], 0)

    def test_prefers_rustsec_alias_when_ghsa_is_the_only_record(self):
        self.set_scan((GHSA,), aliases=(RUSTSEC,))
        findings = gate.completed_findings(self.logs, self.lockfiles)
        self.assertEqual([finding.advisory_id for finding in findings], [RUSTSEC])
        self.exception()
        self.assertEqual(self.run_check()[0], 0)

    def test_cve_alias_exception_fails_and_names_the_canonical_id(self):
        self.set_scan((RUSTSEC, GHSA), aliases=(CVE,))
        self.exception(CVE)
        code, stdout, _ = self.run_check(daily=True)
        self.assertEqual(code, 1)
        self.assertIn(f"Use `{RUSTSEC}`", stdout)
        issue = self.create_issue(incomplete=True)
        self.assertIn("Exception policy errors", issue["body"])
        self.assertIn(CVE, issue["body"])

    def test_canonical_exception_does_not_allow_an_extra_alias_entry(self):
        self.set_scan((RUSTSEC, GHSA))
        self.exception()
        self.exception(GHSA)
        code, stdout, _ = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn(f"uses alias `{GHSA}`", stdout)

    def test_expiry_date_starts_at_midnight_utc_and_is_reported_per_finding(self):
        self.set_scan((RUSTSEC,))
        self.exception()
        self.assertEqual(self.run_check(daily=True, today=date(2027, 2, 28))[0], 0)
        for daily in (False, True):
            with self.subTest(daily=daily):
                code, stdout, _ = self.run_check(daily=daily, today=date(2027, 3, 1))
                self.assertEqual(code, 1)
                self.assertIn("0 have no exception", stdout)
        issue = self.create_issue(incomplete=True)
        self.assertIn("Incomplete daily scan", issue["body"])
        self.assertIn("Findings with expired exceptions", issue["body"])
        self.assertIn(str(self.lockfile), issue["body"])
        self.assertIn("expired on 2027-03-01", issue["body"])
        self.assertNotIn("Advisories without an exception", issue["body"])

    def test_missing_or_invalid_fields_fail(self):
        for fields in ({"expiry": None}, {"expiry": '"2027-03-01"'}, {"reason": None}, {"reason": " "}):
            with self.subTest(fields=fields):
                self.config.write_text("", encoding="utf-8")
                self.exception(**fields)
                code, _, stderr = self.run_check()
                self.assertEqual(code, 2)
                self.assertIn("Could not read exception policy", stderr)
        issue = self.create_issue(incomplete=True)
        self.assertIn("Exception policy errors", issue["body"])
        self.assertIn("nonempty reason and an expiry date", issue["body"])

    def test_package_overrides_are_rejected(self):
        self.config.write_text('[[PackageOverrides]]\nname = "glib"\nignore = true\n', encoding="utf-8")
        code, _, stderr = self.run_check()
        self.assertEqual(code, 2)
        self.assertIn("Only IgnoredVulns", stderr)

    def test_obsolete_exception_is_reported_in_pr_log_and_daily_issue(self):
        self.exception()
        code, stdout, _ = self.run_check()
        self.assertEqual(code, 0)
        self.assertIn("Obsolete exceptions", stdout)
        self.assertIn(RUSTSEC, stdout)
        self.assertEqual(self.run_check(daily=True)[0], 0)
        issue = self.create_issue()
        self.assertIn("Obsolete exceptions", issue["body"])
        self.assertIn(RUSTSEC, issue["body"])

    def test_expired_obsolete_exception_fails_and_is_reported_in_daily_issue(self):
        self.exception()
        self.assertEqual(self.run_check(daily=True, today=date(2027, 3, 1))[0], 1)
        issue = self.create_issue(incomplete=True)
        self.assertIn("Expired exceptions", issue["body"])
        self.assertIn("Obsolete exceptions", issue["body"])

    def test_api_or_scanner_failure_updates_the_same_tracker_and_stays_incomplete(self):
        issue = self.create_issue(incomplete=True)
        for code, error in ((129, "API query failed"), (1, "Error during extraction")):
            with self.subTest(code=code), patch.object(gate, "gh_api", side_effect=[[[issue]], issue]) as api:
                self.set_scan((RUSTSEC,), code=code, stderr=error)
                with self.assertRaisesRegex(ValueError, "OSV scan incomplete"):
                    self.run_check(daily=True)
                api.assert_not_called()
                self.run_publish(incomplete=True)
                args, payload = api.call_args_list[1].args
                self.assertEqual(args, ["--method", "PATCH", "repos/example/jbotci/issues/42", "--input", "-"])
                self.assertIn("Incomplete daily scan", payload["body"])
                self.assertIn("https://github.com/example/jbotci/actions/runs/953", payload["body"])
                self.assertNotIn("Advisories without an exception", payload["body"])

    def test_multiple_open_tracking_issues_fail_without_an_issue_write(self):
        issue = self.create_issue(incomplete=True)
        duplicate = {**issue, "number": 43}
        with patch.object(gate, "gh_api", return_value=[[issue, duplicate]]) as api:
            with self.assertRaisesRegex(ValueError, "More than one open"):
                self.run_publish(incomplete=True)
        api.assert_called_once()

    def test_mismatched_or_incomplete_scanner_results_fail(self):
        self.set_scan((RUSTSEC,), code=0)
        with self.assertRaisesRegex(ValueError, "exit code disagrees"):
            self.run_check()
        self.set_scan()
        vendored = self.add_vendor_lock()
        with self.assertRaisesRegex(ValueError, "did not report packages for.*vendor/wrapped/Cargo.lock"):
            self.run_check()
        self.set_scan()
        self.lockfiles.remove(vendored)
        with self.assertRaisesRegex(ValueError, "unexpected or repeated source"):
            self.run_check()

    def test_scan_passes_every_lockfile_and_records_input_digests(self):
        self.add_vendor_lock()

        def run(command, **kwargs):
            if "--output-file" in command:
                self.assertEqual(
                    [argument for flag, argument in zip(command, command[1:]) if flag == "-L"],
                    self.lockfiles,
                )
                self.set_scan()
            return subprocess.CompletedProcess(command, 0)

        with patch.object(gate.subprocess, "run", side_effect=run):
            gate.scan(Path("osv-scanner"), self.root, self.lockfiles, self.config)
        inputs = (self.logs / "inputs.txt").read_text(encoding="utf-8").splitlines()
        for path in [*self.lockfiles, self.config]:
            self.assertIn(f"SHA-256 {hashlib.sha256(path.read_bytes()).hexdigest()}  {path}", inputs)


class AdvisoryWorkflowTests(unittest.TestCase):
    def setUp(self):
        self.workflow = yaml.load(WORKFLOW.read_text(encoding="utf-8"), Loader=yaml.BaseLoader)
        self.jobs = self.workflow["jobs"]

    def test_workflow_permissions_and_triggers(self):
        self.assertEqual(set(self.workflow["on"]), {"pull_request", "schedule"})
        self.assertEqual(self.workflow["on"]["pull_request"], {"types": ["opened", "synchronize", "reopened", "edited"]})
        self.assertEqual(self.workflow["permissions"], {})
        detector = self.jobs["lockfile-changes"]
        self.assertEqual(self.jobs["daily-advisories"]["permissions"], {"issues": "write"})
        self.assertEqual(self.jobs["advisory-gate"]["permissions"], {"contents": "read"})
        self.assertEqual(detector["permissions"], {"contents": "read"})
        for job in self.jobs.values():
            for step in job["steps"]:
                if "uses" in step:
                    self.assertRegex(step["uses"], r"@[0-9a-f]{40}$")

    def test_every_pr_event_can_run_the_gate_when_lockfiles_change(self):
        detector = self.jobs["lockfile-changes"]
        self.assertEqual(detector["if"], "github.event_name == 'pull_request'")
        self.assertNotIn("needs", detector)
        self.assertTrue(all("if" not in step for step in detector["steps"]))

        advisory = self.jobs["advisory-gate"]
        self.assertEqual(advisory["needs"], "lockfile-changes")
        self.assertEqual(advisory["if"], "needs.lockfile-changes.outputs.changed == 'true'")
        self.assertEqual(
            [(step["name"], step["if"]) for step in advisory["steps"] if "if" in step],
            [("Save scan evidence", "always()")],
        )

    def test_final_daily_step_reports_failures(self):
        job = self.jobs["daily-advisories"]
        self.assertEqual(job["if"], "github.event_name == 'schedule' && github.ref == 'refs/heads/main' && github.repository == 'int19h/jbotci'")
        self.assertEqual(job["steps"][-1]["if"], "failure()")
        self.assertIn("publish", job["steps"][-1]["run"])
        self.assertIn("--incomplete", job["steps"][-1]["run"])
        for step in job["steps"]:
            self.assertNotIn("continue-on-error", step)

    def git(self, root, *args):
        return subprocess.run(
            ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", *args],
            cwd=root,
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()

    def make_base(self, root):
        self.git(root, "init", "--initial-branch=main")
        (root / "Cargo.lock").write_text("base lock", encoding="utf-8")
        self.git(root, "add", ".")
        self.git(root, "commit", "-m", "Base")

    def changed(self, root):
        command = next(step["run"] for step in self.jobs["lockfile-changes"]["steps"] if step.get("id") == "diff")
        output = root / "output"
        output.unlink(missing_ok=True)
        subprocess.run(
            ["bash", "-e", "-o", "pipefail", "-c", command],
            env={**os.environ, "GITHUB_OUTPUT": str(output)},
            cwd=root,
            check=True,
        )
        return output.read_text(encoding="utf-8")

    def test_lockfile_diff_uses_the_pr_merge_base_side(self):
        for relative in ("README.md", "Cargo.lock", "vendor/wrapped/Cargo.lock"):
            with self.subTest(path=relative), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                self.make_base(root)
                self.git(root, "checkout", "-b", "pr")
                changed = root / relative
                changed.parent.mkdir(parents=True, exist_ok=True)
                changed.write_text("PR change", encoding="utf-8")
                self.git(root, "add", ".")
                self.git(root, "commit", "-m", "PR")
                self.git(root, "checkout", "main")
                if relative == "README.md":
                    (root / "Cargo.lock").write_text("main lock update", encoding="utf-8")
                    self.git(root, "commit", "-am", "Change lock on main only")
                self.git(root, "merge", "--no-ff", "-m", "Synthetic PR merge", "pr")

                expected = "false" if relative == "README.md" else "true"
                self.assertEqual(self.changed(root), f"changed={expected}\n")

    def test_retargeting_same_pr_head_rechecks_the_new_base(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.make_base(root)
            self.git(root, "checkout", "-b", "dependency")
            (root / "Cargo.lock").write_text("dependency lock update", encoding="utf-8")
            self.git(root, "commit", "-am", "Update dependencies")
            self.git(root, "checkout", "-b", "pr")
            (root / "README.md").write_text("child PR", encoding="utf-8")
            self.git(root, "add", "README.md")
            self.git(root, "commit", "-m", "Child PR")
            head = self.git(root, "rev-parse", "pr")

            for base, expected in (("dependency", "false"), ("main", "true")):
                with self.subTest(base=base):
                    self.git(root, "checkout", "--detach", base)
                    self.git(root, "merge", "--no-ff", "-m", "Synthetic PR merge", head)
                    self.assertEqual(self.git(root, "rev-parse", "HEAD^2"), head)
                    self.assertEqual(self.changed(root), f"changed={expected}\n")
