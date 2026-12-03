"""Exercise the advisory policy and workflow without writing GitHub issues."""

from __future__ import annotations

import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from datetime import datetime
from pathlib import Path
from unittest.mock import patch

import yaml

from tools import cargo_advisories as gate


WORKFLOW = Path(__file__).resolve().parents[2] / ".github/workflows/cargo-advisories.yml"
RUSTSEC = "RUSTSEC-2024-0429"
GHSA = "GHSA-wrw7-89jp-8q8g"


class AdvisoryPolicyTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.lockfile = self.root / "Cargo.lock"
        self.config = self.root / "osv-scanner.toml"
        self.logs = self.root / "logs"
        self.logs.mkdir()
        self.config.write_text("", encoding="utf-8")
        self.set_scan()

    def set_scan(self, ids=(), code=None, stderr=""):
        package = {"package": {"name": "glib", "version": "0.18.5"}}
        if ids:
            package.update(
                vulnerabilities=[{"id": id} for id in ids],
                groups=[{"ids": list(ids), "aliases": [RUSTSEC, GHSA]}],
            )
        (self.logs / "results.json").write_text(json.dumps({
            "results": [{
                "source": {"path": str(self.lockfile), "type": "lockfile"},
                "packages": [package],
            }],
        }), encoding="utf-8")
        (self.logs / "exit-code.txt").write_text(str(int(bool(ids)) if code is None else code), encoding="utf-8")
        (self.logs / "scanner.stderr").write_text(stderr, encoding="utf-8")

    def exception(self, id=RUSTSEC, *, expiry="2027-03-01", reason="Approved test exception."):
        with self.config.open("a", encoding="utf-8") as config:
            config.write(f'[[IgnoredVulns]]\nid = "{id}"\n')
            if reason is not None:
                config.write(f'reason = "{reason}"\n')
            if expiry is not None:
                config.write(f"effectiveUntil = {expiry}\n")

    def run_check(self, *, track=False, now=datetime(2026, 12, 3)):
        stdout, stderr = io.StringIO(), io.StringIO()
        with (
            patch.object(gate, "LOCKFILE", self.lockfile),
            patch.object(gate, "EXCEPTION_FILE", self.config),
            patch.object(gate, "datetime") as clock,
            patch.dict(os.environ, {
                "GITHUB_REPOSITORY": "example/jbotci",
                "GITHUB_SHA": "a" * 40,
                "GITHUB_RUN_ID": "953",
            }),
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(stderr),
        ):
            clock.now.return_value = now
            code = gate.check(self.root, track)
        return code, stdout.getvalue(), stderr.getvalue()

    def test_clean_scan_leaves_tracker_alone(self):
        with patch.object(gate, "gh_api") as api:
            self.assertEqual(self.run_check()[0], 0)
            self.assertEqual(self.run_check(track=True)[0], 0)
        api.assert_not_called()

    def test_unexcepted_finding_blocks_pr_and_creates_then_updates_one_issue(self):
        self.set_scan((RUSTSEC, GHSA))
        with patch.object(gate, "gh_api") as api:
            code, stdout, _ = self.run_check()
            self.assertEqual(code, 1)
            self.assertIn(RUSTSEC, stdout)
            api.assert_not_called()

            issue = {"number": 42, "html_url": "https://example.com/issues/42"}
            api.side_effect = [[[]], issue]
            self.assertEqual(self.run_check(track=True)[0], 0)
            create = api.call_args_list[1].args
            self.assertEqual(create[0], ["--method", "POST", "repos/example/jbotci/issues", "--input", "-"])
            self.assertEqual(create[1]["body"].count(RUSTSEC), 2)  # Link text and destination.
            self.assertNotIn(GHSA, create[1]["body"])

            api.reset_mock()
            open_issue = {**issue, "body": create[1]["body"], "user": {"login": "github-actions[bot]"}}
            other_user = {**open_issue, "number": 43, "user": {"login": "contributor"}}
            api.side_effect = [[[other_user], [open_issue]], issue]
            self.assertEqual(self.run_check(track=True)[0], 0)
            update = api.call_args_list[1].args
            self.assertEqual(update[0], ["--method", "PATCH", "repos/example/jbotci/issues/42", "--input", "-"])

    def test_canonical_exception_covers_a_result_with_only_its_alias(self):
        self.set_scan((GHSA,))
        self.exception()
        self.assertEqual(self.run_check()[0], 0)

    def test_duplicate_alias_exceptions_fail(self):
        self.set_scan((RUSTSEC, GHSA))
        self.exception()
        self.exception(GHSA)
        code, _, stderr = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("Use one exception", stderr)

    def test_expiry_date_starts_at_midnight_utc(self):
        self.set_scan((RUSTSEC,))
        self.exception()
        code, stdout, stderr = self.run_check(now=datetime(2027, 3, 1))
        self.assertEqual(code, 1)
        self.assertIn("1 lack a current exception", stdout)
        self.assertIn("expired on 2027-03-01", stderr)

    def test_missing_or_empty_fields_fail(self):
        for fields in ({"expiry": None}, {"reason": None}, {"reason": " "}):
            with self.subTest(fields=fields):
                self.config.write_text("", encoding="utf-8")
                self.exception(**fields)
                with self.assertRaises(ValueError):
                    self.run_check()

    def test_package_overrides_are_rejected(self):
        self.config.write_text('[[PackageOverrides]]\nname = "glib"\nignore = true\n', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Only IgnoredVulns"):
            self.run_check()

    def test_obsolete_exception_is_reported_without_failing(self):
        self.exception()
        code, stdout, _ = self.run_check()
        self.assertEqual(code, 0)
        self.assertIn(f"Obsolete exception: {RUSTSEC}", stdout)

    def test_api_or_scanner_failure_cannot_pass_or_update_the_tracker(self):
        for code, error in ((129, "API query failed"), (1, "Error during extraction")):
            with self.subTest(code=code), patch.object(gate, "gh_api") as api:
                self.set_scan((RUSTSEC,), code=code, stderr=error)
                with self.assertRaisesRegex(ValueError, "OSV scan incomplete"):
                    self.run_check(track=True)
                api.assert_not_called()

    def test_mismatched_or_incomplete_scanner_results_fail(self):
        self.set_scan((RUSTSEC,), code=0)
        with self.assertRaisesRegex(ValueError, "exit code disagrees"):
            self.run_check()
        self.set_scan()
        (self.logs / "results.json").write_text('{"results":[]}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "did not report packages"):
            self.run_check()


class AdvisoryWorkflowTests(unittest.TestCase):
    def test_workflow_permissions_and_triggers(self):
        workflow = yaml.load(WORKFLOW.read_text(encoding="utf-8"), Loader=yaml.BaseLoader)
        self.assertEqual(set(workflow["on"]), {"pull_request", "schedule"})
        self.assertEqual(workflow["permissions"], {})
        jobs = workflow["jobs"]
        self.assertEqual(jobs["daily-advisories"]["permissions"], {"issues": "write"})
        self.assertEqual(jobs["advisory-gate"]["permissions"], {"contents": "read"})
        self.assertEqual(jobs["lockfile-changes"]["permissions"], {"contents": "read"})
        for job in jobs.values():
            for step in job["steps"]:
                if "uses" in step:
                    self.assertRegex(step["uses"], r"@[0-9a-f]{40}$")

    def test_lockfile_diff_uses_the_pr_merge_base_side(self):
        workflow = yaml.safe_load(WORKFLOW.read_text(encoding="utf-8"))
        jobs = workflow["jobs"]
        self.assertEqual(jobs["advisory-gate"]["needs"], "lockfile-changes")
        self.assertEqual(jobs["advisory-gate"]["if"], "needs.lockfile-changes.outputs.changed == 'true'")
        command = next(step["run"] for step in jobs["lockfile-changes"]["steps"] if step.get("id") == "diff")
        for relative in ("README.md", "Cargo.lock", "vendor/wrapped/Cargo.lock"):
            with self.subTest(path=relative), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)

                def git(*args):
                    subprocess.run(
                        ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", *args],
                        cwd=root,
                        check=True,
                        capture_output=True,
                    )

                git("init", "--initial-branch=main")
                (root / "Cargo.lock").write_text("base lock", encoding="utf-8")
                git("add", ".")
                git("commit", "-m", "Base")
                git("checkout", "-b", "pr")
                changed = root / relative
                changed.parent.mkdir(parents=True, exist_ok=True)
                changed.write_text("PR change", encoding="utf-8")
                git("add", ".")
                git("commit", "-m", "PR")
                git("checkout", "main")
                if relative == "README.md":
                    (root / "Cargo.lock").write_text("main lock update", encoding="utf-8")
                    git("commit", "-am", "Change lock on main only")
                git("merge", "--no-ff", "-m", "Synthetic PR merge", "pr")

                output = root / "output"
                subprocess.run(
                    ["bash", "-e", "-o", "pipefail", "-c", command],
                    env={**os.environ, "GITHUB_OUTPUT": str(output)},
                    cwd=root,
                    check=True,
                )
                expected = "false" if relative == "README.md" else "true"
                self.assertEqual(output.read_text(encoding="utf-8"), f"changed={expected}\n")
