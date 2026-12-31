"""Focused tests for tools/browser_tests.py."""
from __future__ import annotations

import io
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

from tools import browser_tests

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]


class BrowserTestRunnerTests(unittest.TestCase):
    def test_parts_cover_every_discovered_test_once_and_reject_empty_parts(self) -> None:
        files, _ = browser_tests.select_browser_tests(REPOSITORY_ROOT)
        parts = [browser_tests.select_test_part(files, i, 6) for i in range(1, 7)]
        self.assertEqual(sorted(path for part in parts for path in part), sorted(files))
        self.assertEqual(len({path for part in parts for path in part}), len(files))
        self.assertEqual(browser_tests.select_test_part(files, None, None), files)
        for part, count in ((None, 4), (1, None), (0, 4), (5, 4), (1, 0), (len(files) + 1, len(files) + 1)):
            with self.subTest(part=part, count=count), self.assertRaises(browser_tests.BrowserTestError):
                browser_tests.select_test_part(files, part, count)

    def test_runner_passes_each_part_to_node_once(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tests_dir, public = root / "crates/demo/tests", root / "public"
            tests_dir.mkdir(parents=True)
            public.mkdir(parents=True)
            (public / "index.html").write_text("<html>ok</html>", encoding="utf-8")
            files = [f"crates/demo/tests/test-{i}.browser.test.mjs" for i in range(7)]
            for name in files:
                (root / name).write_text("// fixture\n", encoding="utf-8")
            fake_node = root / "fake_node.py"
            fake_node.write_text(
                "import sys\n"
                "files = [x for x in sys.argv if x.endswith('.browser.test.mjs')]\n"
                "for name in files: print('NODE_FILE=' + name)\n"
                "print('ℹ tests', len(files)); print('ℹ pass', len(files)); print('ℹ fail 0')\n",
                encoding="utf-8",
            )
            observed = []
            for part in range(1, 7):
                args = browser_tests.build_parser().parse_args([
                    "--public-dir", str(public), "--part", str(part), "--parts", "6",
                ])
                out = io.StringIO()
                with redirect_stdout(out):
                    self.assertEqual(browser_tests.run_browser_tests(
                        args, repo_root=root, excluded={}, node_command=(sys.executable, str(fake_node)),
                    ), 0)
                observed.extend(line.removeprefix("NODE_FILE=") for line in out.getvalue().splitlines()
                                if line.startswith("NODE_FILE="))
            self.assertCountEqual(observed, files)

    def test_discovery_finds_new_browser_test_file_automatically(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tests_dir = root / "crates/demo/tests"
            tests_dir.mkdir(parents=True)
            for name in ("alpha.browser.test.mjs", "beta.browser.test.mjs", "unit.test.mjs", "excluded.browser.test.mjs"):
                (tests_dir / name).write_text("", encoding="utf-8")

            selected, skipped = browser_tests.select_browser_tests(
                root, excluded={"crates/demo/tests/excluded.browser.test.mjs": "Needs a server."}
            )
            self.assertEqual(selected, ["crates/demo/tests/alpha.browser.test.mjs", "crates/demo/tests/beta.browser.test.mjs"])
            self.assertEqual(skipped, [("crates/demo/tests/excluded.browser.test.mjs", "Needs a server.")])

    def test_missing_excluded_entry_fails_and_repo_entries_exist(self) -> None:
        selected, skipped = browser_tests.select_browser_tests(REPOSITORY_ROOT)
        self.assertGreater(len(selected), 0)
        for path, reason in skipped:
            self.assertTrue((REPOSITORY_ROOT / path).is_file(), path)
            self.assertTrue(reason.strip(), path)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "crates/demo/tests").mkdir(parents=True)
            (root / "crates/demo/tests/alpha.browser.test.mjs").write_text("", encoding="utf-8")
            with self.assertRaisesRegex(browser_tests.BrowserTestError, "Excluded browser test does not exist"):
                browser_tests.select_browser_tests(
                    root, excluded={"crates/demo/tests/missing.browser.test.mjs": "Stale."}
                )

    def test_failing_and_all_skipped_runs_fail_while_passing_succeeds(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tests_dir, public = root / "crates/demo/tests", root / "public"
            tests_dir.mkdir(parents=True)
            public.mkdir(parents=True)
            (public / "index.html").write_text("<html>ok</html>", encoding="utf-8")

            skipped_file = tests_dir / "skipped.browser.test.mjs"
            passing_file = tests_dir / "passing.browser.test.mjs"
            failing_file = tests_dir / "failing.browser.test.mjs"
            for path in (skipped_file, passing_file, failing_file):
                path.write_text("// fixture\n", encoding="utf-8")

            fake_node = root / "fake_node.py"
            fake_node.write_text(
                "import os, sys; from urllib.request import urlopen\n"
                "assert urlopen(os.environ['JBOTCI_TEST_URL']).read() == b'<html>ok</html>'\n"
                "t = sys.argv[-1]\n"
                "if t.endswith('skipped.browser.test.mjs'): print('ℹ tests 1\\nℹ pass 0\\nℹ fail 0\\nℹ skipped 1'); raise SystemExit(0)\n"
                "if t.endswith('passing.browser.test.mjs'): print('ℹ tests 1\\nℹ pass 1\\nℹ fail 0\\nℹ skipped 0'); raise SystemExit(0)\n"
                "print('✖ named failure\\nℹ tests 1\\nℹ pass 0\\nℹ fail 1\\nℹ skipped 0'); raise SystemExit(1)\n",
                encoding="utf-8",
            )

            def invoke(target: Path, node_cmd: tuple[str, ...]) -> tuple[int, str, str]:
                args = browser_tests.build_parser().parse_args(["--public-dir", str(public), "--concurrency", "1", str(target)])
                out, err = io.StringIO(), io.StringIO()
                with redirect_stdout(out), redirect_stderr(err):
                    code = browser_tests.run_browser_tests(args, repo_root=root, excluded={}, node_command=node_cmd)
                return code, out.getvalue(), err.getvalue()

            fake_cmd = (sys.executable, str(fake_node))
            code, _, stderr = invoke(skipped_file, fake_cmd)
            self.assertEqual(code, 1)
            self.assertIn("no browser tests executed", stderr)
            self.assertEqual(invoke(passing_file, fake_cmd)[0], 0)
            code, stdout, _ = invoke(failing_file, fake_cmd)
            self.assertEqual(code, 1)
            self.assertIn("named failure", stdout)

            if shutil.which("node"):
                passing_file.write_text(
                    'import assert from "node:assert/strict"; import test from "node:test";\n'
                    'test("real node", () => { assert.ok(process.env.JBOTCI_TEST_URL); });\n',
                    encoding="utf-8",
                )
                self.assertEqual(invoke(passing_file, ("node",))[0], 0)


if __name__ == "__main__":
    unittest.main()
