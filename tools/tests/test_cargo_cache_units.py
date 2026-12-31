"""Exercise damaged records, directory membership, and declaration checks."""
from __future__ import annotations

from contextlib import redirect_stderr
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import sys
import unittest
from unittest.mock import patch

from tools import cargo_inputs as c
from tools.cargo_inputs_trace import (
    UNSUPPORTED_COMPILER, Parser, Process, TraceError,
    accept_pinned_compiler, dioxus_cli_version, dx_version_line_matches, pinned_dx,
    process_snapshot, query_rustup_rustc, rustup_binary, string_at, supported_compiler, trace,
    shared_rustup_home, version_line_matches,
)
from tools.cargo_unit_layout import inside_unit_out
from tools.release_compiler import toolchain_channel


FIXTURE_COMPILER = Path("/usr/bin/rustc")


class CargoUnitTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.workspace = self.root / "source"
        self.workspace.mkdir()
        self.layout = c.Layout(self.workspace, self.root / "target")

    def test_workspace_paths_are_relative(self) -> None:
        path = self.workspace / "src/lib.rs"
        self.assertEqual(self.layout.path_key(path), "workspace:src/lib.rs")
        self.assertEqual(self.layout.path("workspace:src/lib.rs"), path)

    def test_relative_path_cannot_escape_its_root(self) -> None:
        for key in ("workspace:../secret", "target:/outside", "unknown:foo"):
            with self.assertRaises(c.InputError):
                self.layout.path(key)

    def test_target_cannot_contain_the_checkout(self) -> None:
        for target in (self.workspace, self.root):
            with self.assertRaisesRegex(c.InputError, "must not contain"):
                c.Layout(self.workspace, target)

    def test_identical_dependency_fingerprints_bind_all_profiles(self) -> None:
        first = c.Unit("debug/child", self.layout.target / "debug/build/child/aaaaaaaaaaaaaaaa/fingerprint", "lib-child", c.Kind.COMPILE, (), {}, 42)
        second = c.Unit("release/child", self.layout.target / "release/build/child/bbbbbbbbbbbbbbbb/fingerprint", "lib-child", c.Kind.COMPILE, (), {}, 42)
        parent = c.Unit("release/parent", self.layout.target / "release/build/parent/cccccccccccccccc/fingerprint", "lib-parent", c.Kind.COMPILE,
                        (42,), {}, 43)
        units = {unit.key: unit for unit in (first, second, parent)}
        self.assertEqual(c.dependency_keys(parent, units), (first.key, second.key))

    def test_declared_target_directory_includes_its_files(self) -> None:
        directory = self.layout.target / "generated"
        directory.mkdir(parents=True)
        path = directory / "input"
        path.write_text("generated input")
        self.assertEqual(c.expand_directory(directory, self.layout.target), [path])
        self.assertEqual(c.directory_snapshot(self.layout, directory)["files"], ["target:generated/input"])

    def test_explicit_directory_keeps_target_and_git_children(self) -> None:
        layout = c.Layout(self.workspace, self.workspace / "target")
        layout.target.mkdir()
        (layout.target / "input").write_text("generated input")
        (self.workspace / ".git").write_text("repository pointer")
        self.assertEqual(c.directory_snapshot(layout, self.workspace)["files"],
                         ["target:input", "workspace:.git"])
        self.assertEqual(c.directory_snapshot(layout, self.workspace, package_default=True)["files"], [])

    def test_directory_membership_catches_added_and_deleted_files(self) -> None:
        directory = self.workspace / "data"
        directory.mkdir()
        first = c.directory_snapshot(self.layout, directory)
        path = directory / "input"
        path.write_text("one")
        second = c.directory_snapshot(self.layout, directory)
        self.assertNotEqual(first, second)
        path.unlink()
        self.assertEqual(first, c.directory_snapshot(self.layout, directory))

    def test_directory_membership_catches_empty_directories(self) -> None:
        directory = self.workspace / "data"
        directory.mkdir()
        before = c.directory_snapshot(self.layout, directory)
        (directory / "empty").mkdir()
        self.assertNotEqual(before, c.directory_snapshot(self.layout, directory))

    def test_dep_info_preserves_spaces_and_optional_environment_values(self) -> None:
        path = self.root / "source.d"
        path.write_text('out: src/with\\ space.rs src/lib.rs\n# env-dep:OPTIONAL\n# env-dep:URL=a\\nb\n')
        files, environment = c.rustc_dep_info(path, self.workspace)
        self.assertEqual(files, [self.workspace / "src/with space.rs", self.workspace / "src/lib.rs"])
        self.assertIsNone(environment["OPTIONAL"])
        self.assertEqual(environment["URL"], c.sha(b"a\nb"))

    def test_unknown_encoded_dep_info_fails_closed(self) -> None:
        path = self.root / "dep-info"
        path.write_bytes(b"unknown")
        with self.assertRaises(c.InputError):
            c.encoded_environment(path)

    def test_trace_decodes_filesystem_bytes(self) -> None:
        value, _ = string_at(r'"caf\303\251.txt"')
        self.assertEqual(value, "café.txt")

    def test_trace_rejects_abbreviated_arguments(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([b'1 execve("/bin/true", ["tr"...], ["OUT_DIR=/safe"]) = 0\n'])
        self.assertEqual(json.loads(output.getvalue().splitlines()[-1])["errors"], 1)

    def test_trace_does_not_store_credentials(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([b'1 execve("/bin/true", ["true", "secret-argument"], ["GH_TOKEN=secret-token"]) = 0\n'])
        self.assertNotIn("secret", output.getvalue())
        escaped = self.layout.target / ".." / "secret-outside" / "tool"
        self.assertIsNone(parser.executable_in_target(
            f'1 execve("{escaped}", ["tool"], ["GH_TOKEN=secret-token"]) = 0\n'.encode()))
        folded = self.layout.target / "debug" / ".." / "debug" / "build_script_build"
        self.assertEqual(parser.executable_in_target(
            f'1 execve("{folded}", ["build_script_build"], []) = 0\n'.encode()),
            "debug/build_script_build")

    def test_trace_errors_report_only_sanitized_events(self) -> None:
        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(diagnostic):
            parser.feed([
                b'1 execve("/bin/true", ["secret-argument"...], ["GH_TOKEN=secret-token"]) = 0\n',
                b'1 openat(AT_FDCWD, "secret-path", O_RDONLY <unfinished ...>\n',
            ])
        self.assertEqual(parser.errors, 2)
        events = [json.loads(line.removeprefix("Input trace error: "))
                  for line in diagnostic.getvalue().splitlines()]
        self.assertEqual([event["event"] for event in events],
                         ["trace-error", "incomplete-processes"])
        self.assertEqual(events[0]["operation"], "execve")
        self.assertEqual(events[1]["pending"]["1"]["operation"], "openat")
        self.assertNotIn("secret", diagnostic.getvalue())
        self.assertNotIn("secret", output.getvalue())

    def test_trace_reads_flag_names_in_filenames_as_filenames(self) -> None:
        for name in ("O_DIRECTORY", "O_WRONLY", "O_RDWR"):
            output = io.StringIO()
            parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
            parser.processes[1] = Process(str(self.workspace), "unit")
            path = self.workspace / name
            parser.feed([f'1 openat(AT_FDCWD, "{path}", O_RDONLY|O_CLOEXEC) = 3<{path}>\n'.encode()])
            events = [json.loads(line) for line in output.getvalue().splitlines()]
            self.assertEqual(events[0]["event"], "open")
            self.assertTrue(events[0]["read"])
            self.assertFalse(events[0]["write"])
            self.assertEqual(events[-1]["errors"], 0)

    def test_trace_handles_child_exec_before_parent_clone_returns(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>\n',
            b'2 execve("/bin/true", ["true"], []) = 0\n',
            b'1 <... clone resumed>) = 2\n',
            b'2 openat(AT_FDCWD, "/source/data", O_RDONLY) = 3</source/data>\n',
        ])
        self.assertEqual(json.loads(output.getvalue().splitlines()[-1])["errors"], 0)

    def test_explicit_thread_exit_closes_strace_unknown_placeholder(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 clone3({flags=CLONE_THREAD}, 88) = 2\n',
            b'2 ???( <unfinished ...>\n',
            b'2 +++ exited with 0 +++\n',
            b'1 +++ exited with 0 +++\n',
        ])
        self.assertEqual(json.loads(output.getvalue().splitlines()[-1])["errors"], 0)

    def test_unknown_syscall_resume_is_the_same_call(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>\n',
            b'2 ???( <unfinished ...>\n',
            b'1 <... clone resumed>) = 2\n',
            b'2 <... ??? resumed>) = ?\n',
            b'2 +++ exited with 0 +++\n',
            b'1 +++ exited with 0 +++\n',
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertNotIn("trace-error", [event["event"] for event in events])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})

    def test_unknown_placeholder_without_exit_still_fails_closed(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([b'1 ???( <unfinished ...>\n'])
        self.assertEqual(json.loads(output.getvalue().splitlines()[-1])["errors"], 1)

    def test_killed_process_cannot_finish_a_pending_file_read(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 openat(AT_FDCWD, "pipe", O_RDONLY <unfinished ...>\n',
            b'1 +++ killed by SIGKILL +++\n',
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events, [{"event": "complete", "errors": 0}])

    def test_group_exit_before_clone_result_closes_only_teardown_events(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        # This ordering comes from the native thread-exit reproduction. The
        # process exits during clone3, so strace never reports the new thread ID.
        parser.feed([
            b'1 execve("/fixture/exit-thread", ["exit-thread"], []) = 0\n',
            b'1 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_SETTLS|CLONE_PARENT_SETTID|CLONE_CHILD_CLEARTID}, 88 <unfinished ...>\n',
            b'2 ???( <unfinished ...>\n',
            b'1 <... clone3 resumed> <unfinished ...>) = ?\n',
            b'2 <... ??? resumed>) = ?\n',
            b'1 +++ exited with 0 +++\n',
            b'2 +++ exited with 0 +++\n',
        ])
        self.assertEqual(parser.errors, 0)
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        proof = next(event for event in events if event["event"] == "unattributed-exit")
        self.assertEqual(proof["pid"], 2)
        self.assertEqual(proof["teardown_events"], 2)
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertNotIn("incomplete-processes", [event["event"] for event in events])
        session = self.root / "session"
        session.mkdir()
        (session / "trace-race.jsonl").write_text(output.getvalue())
        self.assertEqual(c.journals(session), ({}, {}, set()))

    def test_unknown_exited_process_with_a_file_open_still_fails_closed(self) -> None:
        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER,
                        inspect_process=lambda pid: {"parent": 7, "exe": "/fixture/helper",
                                                     "cmdline": {"arguments": "<redacted>", "argument_count": 1}})
        with redirect_stderr(diagnostic):
            parser.feed([
                b'1 execve("/bin/true", ["true"], []) = 0\n',
                b'2<helper> execve("/fixture/helper", ["helper", "secret-argument"], ["TOKEN=secret-token"]) = 0\n',
                b'2<helper> openat(AT_FDCWD, "secret-file", O_RDONLY) = 3</source/secret-file>\n',
                b'2<helper> +++ exited with 0 +++\n',
                b'1 +++ exited with 0 +++\n',
            ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        failure = next(event for event in events if event["event"] == "incomplete-processes")
        self.assertEqual(events[-1]["errors"], 1)
        self.assertEqual(failure["waiting"], [2])
        identity = failure["waiting_processes"]["2"]
        self.assertEqual(identity["exe"], "/fixture/helper")
        self.assertEqual(identity["parent"], 7)
        self.assertEqual(identity["cmdline"], {"arguments": "<redacted>", "argument_count": 1})
        self.assertNotIn("secret", diagnostic.getvalue())
        self.assertNotIn("secret", output.getvalue())
        session = self.root / "session"
        session.mkdir()
        (session / "trace-incomplete.jsonl").write_text(output.getvalue())
        with self.assertRaisesRegex(c.InputError, "did not finish without errors"):
            c.journals(session)

    def test_child_open_and_exit_before_clone_return_replay_in_parent_context(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER,
                        inspect_process=lambda pid: {"parent": 99, "exe": "/unrelated"})
        parser.processes[1] = Process(str(self.workspace), "producing-unit")
        parser.feed([
            b'1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>\n',
            b'2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>\n',
            b'2 +++ exited with 0 +++\n',
            b'1 <... clone resumed>) = 2\n',
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        opened = next(event for event in events if event["event"] == "open")
        self.assertEqual(opened["unit"], "producing-unit")
        self.assertEqual(opened["path"], "/source/input")
        self.assertEqual(parser.processes[2].parent, 1)
        self.assertEqual(events[-1]["errors"], 0)

    def _parse(self, lines: list[str], inspect=None, preset=None):
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER,
                        inspect_process=inspect)
        if preset is not None:
            preset(parser)
        parser.feed([f"{line}\n".encode() for line in lines])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        return parser, events

    def _reuse_owners(self, parser: Parser) -> None:
        parser.processes[1] = Process(str(self.workspace), "root-unit", exe="/bin/sh", argument_count=1)
        parser.processes[10] = Process("/old-dir", "unit-ten", exe="/bin/sh", argument_count=2, parent=1)
        parser.processes[20] = Process("/new-dir", "unit-twenty", exe="/bin/sh", argument_count=2, parent=1)
        parser.root_pid = 1

    def _open_units(self, events: list[dict]) -> list[tuple[str, str | None]]:
        return [(event["path"], event["unit"]) for event in events if event["event"] == "open"]

    def test_failed_log_child_has_no_cache_input(self) -> None:
        # The failed journal's child was still /usr/bin/dash with argument_count 2.
        # A kill during exec leaves an unfinished exec and no open. Issue #1166.
        def inspect(pid: int) -> dict:
            self.assertEqual(pid, 8245)
            return {"parent": 8051, "tgid": 8245, "exe": "/usr/bin/dash", "source": "proc-snapshot",
                    "cmdline": {"arguments": "<redacted>", "argument_count": 2}}

        child = '8245<sh> execve("/usr/bin/sleep", ["sleep", "30"], <unfinished ...>'
        kill = "8051<r2_publish::tes> +++ killed by SIGKILL +++"
        prefix = [
            '8047<r2_publish::tes> execve("/fixture/r2_publish", ["r2_publish"], []) = 0',
            "8047 clone(child_stack=NULL, flags=SIGCHLD) = 8051<r2_publish::tes>",
            '8051 execve("/usr/bin/sh", ["sh", "-c", "sleep 30"], []) = 0',
            "8051<r2_publish::tes> clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
        ]
        for name, middle in (
            ("child-before-kill", [child, kill]),
            ("kill-before-child", [kill, child]),
        ):
            with self.subTest(order=name):
                parser, events = self._parse([*prefix, *middle, "8245<sh> +++ killed by SIGKILL +++"],
                                              inspect=inspect)
                self.assertEqual(self._open_units(events), [])
                self.assertEqual(events[-1], {"event": "complete", "errors": 0})
                self.assertNotIn("incomplete-processes", [event["event"] for event in events])

        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(diagnostic):
            parser.feed([
                b'1 execve("/bin/true", ["true"], []) = 0\n',
                b'2 execve("/usr/bin/sleep", ["sleep", "secret-arg"], ["GH_TOKEN=secret-token"]) <unfinished ...>\n',
                b"2 +++ killed by SIGKILL +++\n",
            ])
        raw_output = output.getvalue()
        events = [json.loads(line) for line in raw_output.splitlines()]
        self.assertEqual(self._open_units(events), [])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        proof = next(event for event in events if event["event"] == "unattributed-exit")
        self.assertEqual(proof["pid"], 2)
        self.assertEqual(proof["unfinished_events"], ["execve"])
        self.assertNotIn("secret", raw_output)
        self.assertNotIn("secret", diagnostic.getvalue())

    def test_unattributed_exit_redacts_arguments_and_environment(self) -> None:
        for label, line in (
            (
                "unfinished-execve",
                b'2 execve("/usr/bin/sleep", ["sleep", "secret-arg"], ["GH_TOKEN=secret-token"]) <unfinished ...>\n',
            ),
            (
                "pid-changed-execve",
                b'2 execve("/usr/bin/sleep", ["sleep", "secret-arg"], ["GH_TOKEN=secret-token"]) <pid changed to 1 ...>\n',
            ),
        ):
            with self.subTest(form=label):
                output = io.StringIO()
                diagnostic = io.StringIO()
                parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
                with redirect_stderr(diagnostic):
                    parser.feed([
                        b'1 execve("/bin/true", ["true"], []) = 0\n',
                        line,
                        b"2 +++ killed by SIGKILL +++\n",
                    ])
                raw_output = output.getvalue()
                events = [json.loads(line_text) for line_text in raw_output.splitlines()]
                proof = next(event for event in events if event["event"] == "unattributed-exit")
                self.assertEqual(proof["unfinished_events"], ["execve"])
                self.assertEqual(events[-1], {"event": "complete", "errors": 0})
                self.assertNotIn("secret", raw_output)
                self.assertNotIn("secret", diagnostic.getvalue())

    def test_package_mismatch_errors_omit_package_names_and_secrets(self) -> None:
        target = self.layout.target

        # Compile unit: secret marker in both CARGO_PKG_NAME and --out-dir package directory.
        compile_fp = target / "debug/build/secret-out-pkg/0123456789abcdef/fingerprint"
        compile_fp.mkdir(parents=True)
        compile_out = compile_fp.parent / "out"
        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(diagnostic):
            parser.feed([
                (
                    f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{compile_out}", '
                    '"-C", "metadata=aaaaaaaaaaaaaaaa"], '
                    f'["CARGO_PKG_NAME=secret-env-pkg", "CARGO_MANIFEST_DIR={self.workspace}"]) = 0\n'
                ).encode(),
            ])
        raw_output = output.getvalue()
        raw_stderr = diagnostic.getvalue()
        events = [json.loads(item) for item in raw_output.splitlines()]
        error = next(event for event in events if event["event"] == "trace-error")
        self.assertEqual(error["reason"], "The target package does not match CARGO_PKG_NAME")
        self.assertNotIn("secret", raw_output)
        self.assertNotIn("secret", raw_stderr)

        # Build script: secret marker in CARGO_PKG_NAME and in OUT_DIR.
        compile_dir = target / "debug/build/foo/aaaaaaaaaaaaaaaa/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("aaaaaaaaaaaaaaaa")
        run_fp = target / "debug/build/foo/0123456789abcdef/fingerprint"
        run_fp.mkdir(parents=True)
        executable = compile_dir.parent / "out/build_script_build"
        for label, out_dir, expected_reason in (
            ("pkg-env-mismatch", run_fp.parent / "out", "The target package does not match CARGO_PKG_NAME"),
            (
                "out-dir-mismatch",
                target / "debug/build/secret-out-pkg/0123456789abcdef/out",
                "Unknown build script unit layout",
            ),
        ):
            with self.subTest(case=label):
                output = io.StringIO()
                diagnostic = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                with redirect_stderr(diagnostic):
                    parser.feed([
                        (
                            f'1 execve("{executable}", ["{executable}", "secret-arg"], '
                            f'["CARGO_PKG_NAME=secret-env-pkg", "CARGO_MANIFEST_DIR={self.workspace}", '
                            f'"OUT_DIR={out_dir}"]) = 0\n'
                        ).encode(),
                    ])
                raw_output = output.getvalue()
                raw_stderr = diagnostic.getvalue()
                events = [json.loads(item) for item in raw_output.splitlines()]
                error = next(event for event in events if event["event"] == "trace-error")
                self.assertEqual(error["reason"], expected_reason)
                self.assertNotIn("foo", error["reason"])
                self.assertNotIn("secret", raw_output)
                self.assertNotIn("secret", raw_stderr)

        # Even when the executable's target package directory itself has a distinct name,
        # neither package name appears in the mismatch reason.
        secret_compile = target / "debug/build/secret-exec-pkg/aaaaaaaaaaaaaaaa/fingerprint"
        secret_compile.mkdir(parents=True)
        (secret_compile / "build-script-build-script-build").write_text("aaaaaaaaaaaaaaaa")
        secret_run = target / "debug/build/secret-exec-pkg/0123456789abcdef/fingerprint"
        secret_run.mkdir(parents=True)
        secret_exe = secret_compile.parent / "out/build_script_build"
        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(diagnostic):
            parser.feed([
                (
                    f'1 execve("{secret_exe}", ["{secret_exe}", "secret-arg"], '
                    f'["CARGO_PKG_NAME=secret-env-pkg", "CARGO_MANIFEST_DIR={self.workspace}", '
                    f'"OUT_DIR={secret_run.parent / "out"}"]) = 0\n'
                ).encode(),
            ])
        raw_output = output.getvalue()
        raw_stderr = diagnostic.getvalue()
        events = [json.loads(item) for item in raw_output.splitlines()]
        error = next(event for event in events if event["event"] == "trace-error")
        self.assertEqual(error["reason"], "The target package does not match CARGO_PKG_NAME")
        self.assertNotIn("secret-exec-pkg", error["reason"])
        self.assertNotIn("secret-env-pkg", raw_output)
        self.assertNotIn("secret-env-pkg", raw_stderr)
        self.assertNotIn("secret-arg", raw_output)
        self.assertNotIn("secret-arg", raw_stderr)

    def test_parser_never_emits_secret_arguments_or_environment_values(self) -> None:
        marker = "SECRET_TRACE_VALUE"
        target = self.layout.target
        compile_fp = target / f"debug/build/{marker}-path/0123456789abcdef/fingerprint"
        compile_fp.mkdir(parents=True)
        compile_out = compile_fp.parent / "out"
        bs_compile = target / "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"
        bs_compile.mkdir(parents=True)
        (bs_compile / "build-script-build-script-build").write_text("aaaaaaaaaaaaaaaa")
        bs_run = target / "debug/build/demo/0123456789abcdef/fingerprint"
        bs_run.mkdir(parents=True)
        bs_exe = bs_compile.parent / "out/build_script_build"
        bs_out = bs_run.parent / "out"
        bs_bad_out = target / f"debug/build/{marker}/fedcba9876543210/out"

        lines = [
            f'1 execve("/bin/sh", ["sh", "{marker}"], ["GH_TOKEN={marker}"]) = 0',
            f'1 execve("/bin/true", ["{marker}"...], ["API_KEY={marker}"]) = 0',
            f'1 execve("/bin/true", ["true", "{marker}"], ["RUSTC_WRAPPER={marker}"]) = 0',
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "{marker}", "--out-dir", "{compile_out}", '
                f'"-C", "metadata=aaaaaaaaaaaaaaaa"], '
                f'["CARGO_PKG_NAME={marker}", "CARGO_MANIFEST_DIR={marker}", "TOKEN={marker}"]) = 0'
            ),
            (
                f'1 execve("{bs_exe}", ["{bs_exe}", "{marker}"], '
                f'["CARGO_PKG_NAME={marker}", "CARGO_MANIFEST_DIR={marker}", '
                f'"OUT_DIR={bs_out}", "TOKEN={marker}"]) = 0'
            ),
            (
                f'1 execve("{bs_exe}", ["{bs_exe}", "{marker}"], '
                f'["CARGO_PKG_NAME={marker}", "CARGO_MANIFEST_DIR={marker}", '
                f'"OUT_DIR={bs_bad_out}", "TOKEN={marker}"]) = 0'
            ),
            f'2 execve("/usr/bin/sleep", ["sleep", "{marker}"], ["GH_TOKEN={marker}"]) <unfinished ...>',
            "2 +++ killed by SIGKILL +++",
            f'3 execve("/usr/bin/sleep", ["sleep", "{marker}"], ["GH_TOKEN={marker}"]) <pid changed to 1 ...>',
            "3 +++ killed by SIGKILL +++",
            "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            f'4 execve("/bin/true", ["true", "{marker}"], ["RUSTC_WRAPPER={marker}"]) = 0',
            "4 +++ exited with 0 +++",
            "1 <... clone resumed>) = 4",
            "1 clone(child_stack=NULL, flags=SIGCHLD) = 5",
            "5 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "5 +++ killed by SIGKILL +++",
            f'6 execve("/bin/helper", ["helper", "{marker}"], ["SECRET={marker}"]) = 0',
            '6 openat(AT_FDCWD, "/source/file", O_RDONLY) = 3</source/file>',
            "6 +++ exited with 0 +++",
            f'1 execve("/bin/true", ["true", "{marker}"], ["TOKEN={marker}"]) <unfinished ...>',
        ]

        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(diagnostic):
            parser.feed([f"{line}\n".encode() for line in lines])
        raw_output = output.getvalue()
        raw_stderr = diagnostic.getvalue()
        events = [json.loads(item) for item in raw_output.splitlines()]
        names = {event["event"] for event in events}
        self.assertTrue(
            {"process", "unattributed-exit", "interrupted-fork", "trace-error", "incomplete-processes", "complete"}
            <= names
        )
        self.assertNotIn(marker, raw_output)
        self.assertNotIn(marker, raw_stderr)

    def test_killed_exec_with_an_unknown_result_has_no_cache_input(self) -> None:
        # The third local trace of issue #1166. The clone result is `= ?`.
        # The child resumes execve as `= ?` and then dies. The snapshot is empty.
        def inspect(pid: int) -> dict:
            self.assertEqual(pid, 2)
            return {"exe": None, "cmdline": None, "parent": None, "source": "proc-snapshot"}

        parser, events = self._parse([
            '1 execve("/usr/bin/sh", ["sh", "-c", "sleep 30"], []) = 0',
            "1<r2_publish::tes> clone(child_stack=NULL, flags=CLONE_VM|CLONE_VFORK|SIGCHLD <unfinished ...>",
            '2<sh> execve("/usr/bin/sleep", ["sleep", "30"], <unfinished ...>',
            "1<r2_publish::tes> <... clone resumed>) = ?",
            "1<r2_publish::tes> +++ killed by SIGKILL +++",
            "2<sh> <... execve resumed>) = ?",
            "2<sh> +++ killed by SIGKILL +++",
        ], inspect=inspect)
        self.assertEqual(self._open_units(events), [])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertNotIn("incomplete-processes", [event["event"] for event in events])
        exits = [event for event in events if event["event"] == "unattributed-exit"]
        self.assertEqual(len(exits), 1)
        proof = exits[0]
        self.assertEqual(proof["pid"], 2)
        self.assertEqual(proof["source"], "proc-snapshot")
        self.assertIsNone(proof["exe"])
        self.assertIsNone(proof["cmdline"])
        self.assertIsNone(proof["parent"])
        forks = [event for event in events if event["event"] == "interrupted-fork"]
        self.assertEqual(len(forks), 1)
        self.assertEqual(forks[0]["pid"], 1)
        self.assertEqual(forks[0]["exe"], "/usr/bin/sh")

        _parser, events = self._parse([
            '1 execve("/bin/true", ["true"], []) = 0',
            '2<sh> execve("/usr/bin/sleep", ["sleep", "30"], <unfinished ...>',
            "2<sh> <... execve resumed>) = 0",
            "2<sh> +++ exited with 0 +++",
        ], inspect=inspect)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("incomplete-processes", [event["event"] for event in events])

    def test_signal_only_exit_before_clone_result(self) -> None:
        # Native strace order from #1501. The first clone ends on one line,
        # so the journal has no interrupted-fork entry. Its unknown result
        # still competes with the second clone. No PID changes hands.
        _, events = self._parse([
            "10 clone(child_stack=0x1000, flags=CLONE_VFORK|SIGCHLD) = ?",
            "10 +++ killed by SIGKILL +++",
            "20 --- SIGCHLD {si_signo=SIGCHLD, si_code=CLD_KILLED, si_pid=10, si_status=SIGKILL} ---",
            "3 +++ exited with 0 +++",
            "20 clone(child_stack=0x1000, flags=CLONE_VFORK|SIGCHLD <unfinished ...>",
            "2 --- SIGUSR1 {si_signo=SIGUSR1, si_code=SI_TKILL, si_pid=2<order>, si_uid=501} ---",
            "2 +++ killed by SIGUSR1 +++",
            "20 <... clone resumed>)     = 2<order>",
        ], preset=self._reuse_owners)
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual([e["pid"] for e in events if e["event"] == "unattributed-exit"], [3, 2])
        self.assertNotIn("interrupted-fork", self._names(events))

    def test_late_clone_after_interrupted_child_operations(self) -> None:
        # A fork with no result can still account for a child. A signal or a
        # call cut short by exit needs no owner. A completed read still does.
        prefix = [
            "10 fork() = ?",
            "10 +++ killed by SIGKILL +++",
            "20 clone3({flags=CLONE_THREAD}, 88 <unfinished ...>",
        ]
        tail = [
            "2 +++ killed by SIGKILL +++",
            "20 <... clone3 resumed> => {parent_tid=[0]}, 88) = 2",
        ]
        for lines in (
            ["2 --- SIGTERM {si_signo=SIGTERM, si_code=SI_USER} ---"],
            ['2 openat(AT_FDCWD, "/source/input", O_RDONLY) = ?'],
            ['2 open("/source/input", O_RDONLY <unfinished ...>', "2 <... open resumed>) = ?"],
            ['2 openat2(AT_FDCWD, "/source/input", {flags=O_RDONLY}, 24) = ? ERESTARTSYS (Interrupted)'],
            ['2 chdir("/source") = ?'],
            ["2 clone3({flags=SIGCHLD}, 88) = ?"],
            ["2 fork() = -1 EAGAIN (Resource temporarily unavailable)"],
        ):
            for read in (False, True):
                with self.subTest(lines=lines, read=read):
                    opened = ['2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>'] if read else []
                    _, events = self._parse([*prefix, *opened, *lines, *tail], preset=self._reuse_owners)
                    self.assertEqual(self._open_units(events), [])
                    self.assertEqual(events[-1]["errors"] > 0, read)
                    self.assertEqual("unbound-clone" in self._names(events), read)

    def test_late_clone_replays_a_read_before_a_signal(self) -> None:
        _, events = self._parse([
            "10 fork( <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "2 --- SIGTERM {si_signo=SIGTERM, si_code=SI_USER} ---",
            "2 +++ killed by SIGTERM +++",
            "10 <... fork resumed>) = 2",
        ], preset=self._reuse_owners)
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(self._open_units(events), [("/source/input", "unit-ten")])

    def test_indistinguishable_exits_need_an_owner_only_for_input(self) -> None:
        for read_at in (None, 1, 2):
            with self.subTest(read_at=read_at):
                lines = ["10 fork( <unfinished ...>", "20 fork( <unfinished ...>"]
                for generation in (1, 2):
                    if read_at == generation:
                        lines.append('2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>')
                    lines.append("2 +++ exited with 0 +++")
                lines.extend(["10 <... fork resumed>) = 2", "20 <... fork resumed>) = 2"])
                _, events = self._parse(lines, preset=self._reuse_owners)
                self.assertEqual(self._open_units(events), [])
                self.assertEqual(events[-1]["errors"] > 0, read_at is not None)

    def test_new_clone_after_exit_keeps_the_older_read_for_its_parent(self) -> None:
        _, events = self._parse([
            "10 fork( <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old", O_RDONLY) = 3</source/old>',
            "2 +++ exited with 0 +++",
            "20 fork() = 2",
            '2 openat(AT_FDCWD, "/source/new", O_RDONLY) = 3</source/new>',
            "10 <... fork resumed>) = 2",
            "2 +++ exited with 0 +++",
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [("/source/new", "unit-twenty"), ("/source/old", "unit-ten")])
        self.assertEqual(events[-1]["errors"], 0)

    def test_old_exit_cannot_block_a_later_deferred_read(self) -> None:
        _, events = self._parse([
            "2 +++ exited with 0 +++",
            "10 fork( <unfinished ...>",
            "20 fork( <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "2 +++ exited with 0 +++",
            "10 <... fork resumed>) = 2",
            "20 <... fork resumed>) = 3",
        ], preset=self._reuse_owners)
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(self._open_units(events), [("/source/input", "unit-ten")])

    def test_clone_result_adopts_only_one_eligible_generation(self) -> None:
        # A clone result may replay a buffer only when line order names one
        # generation and one creator. Issue #1166.
        orders = {
            "new-parent-after-exit": [
                "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
                "2 +++ exited with 0 +++",
                "10 +++ killed by SIGKILL +++",
                "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                "20 <... clone resumed>) = 2",
            ],
            "accepted-then-live": [
                "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                '2 execve("/bin/oldtool", ["oldtool"], <unfinished ...>',
                "2 +++ killed by SIGKILL +++",
                '2 openat(AT_FDCWD, "/source/gen2-input", O_RDONLY) = 3</source/gen2-input>',
                "10 <... clone resumed>) = 2",
                "2 +++ exited with 0 +++",
            ],
            "accepted-then-closed": [
                "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                '2 execve("/bin/oldtool", ["oldtool"], <unfinished ...>',
                "2 +++ killed by SIGKILL +++",
                '2 openat(AT_FDCWD, "/source/gen2-input", O_RDONLY) = 3</source/gen2-input>',
                "2 +++ exited with 0 +++",
                "10 <... clone resumed>) = 2",
            ],
        }
        for name, lines in orders.items():
            with self.subTest(order=name):
                parser, events = self._parse(lines, preset=self._reuse_owners)
                self.assertEqual(self._open_units(events), [])
                self.assertGreaterEqual(events[-1]["errors"], 1)
                if name == "new-parent-after-exit":
                    # The new call cannot own the earlier read. That read
                    # alone fails the run, and the new child has its own unit.
                    self.assertEqual(events[-2]["retired"], [2])
                    self.assertNotIn("unbound-clone", self._names(events))
                    self.assertEqual(parser.processes[2].unit, "unit-twenty")
                else:
                    self.assertIn("unbound-clone", self._names(events))

    def test_live_generation_adopts_the_clone_that_returns_its_pid(self) -> None:
        # Two clone calls are open when the child starts. The child is still
        # alive when one call returns its pid. That call is the creator.
        parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "10 <... clone resumed>) = 2",
            "20 <... clone resumed>) = 3",
            "2 +++ exited with 0 +++",
            "3 +++ exited with 0 +++",
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [("/source/input", "unit-ten")])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertNotIn("unbound-clone", [event["event"] for event in events])
        self.assertEqual(parser.processes[2].parent, 10)
        self.assertEqual(parser.processes[3].parent, 20)

    def test_buffered_parent_clone_keeps_its_entry_line(self) -> None:
        # The middle process is unknown, so its clone line stays buffered.
        # Replay keeps that entry before the grandchild's first event.
        def preset(target: Parser) -> None:
            target.processes[1] = Process(str(self.workspace), "producing-unit")
            target.root_pid = 1

        parser, events = self._parse([
            "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "1 <... clone resumed>) = 10",
            "10 <... clone resumed>) = 2",
            "2 +++ exited with 0 +++",
            "10 +++ exited with 0 +++",
        ], preset=preset)
        self.assertEqual(self._open_units(events), [("/source/input", "producing-unit")])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[2].parent, 10)
        self.assertEqual(parser.processes[10].parent, 1)

    def test_accepted_generation_with_another_open_clone_is_not_an_error(self) -> None:
        # The child exits with no cache input while another clone call is open.
        # The result does not adopt an input, and the trace does not fail.
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 execve("/usr/bin/sleep", ["sleep", "30"], <unfinished ...>',
            "2 +++ killed by SIGKILL +++",
            "10 <... clone resumed>) = 2",
            "20 <... clone resumed>) = 3",
            "3 +++ exited with 0 +++",
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertNotIn("unbound-clone", [event["event"] for event in events])
        self.assertNotIn("incomplete-processes", [event["event"] for event in events])

    def test_one_line_clone_after_a_live_child_fails_closed(self) -> None:
        # Rule A: strace prints a clone entry before the child can emit a line.
        # A one-line clone after a live unowned child contradicts strace's line
        # order and must fail closed without recording any open.
        cases = (
            (
                "with-competing-open-clone",
                [
                    "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
                    "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
                    "20 <... clone resumed>) = 4",
                    "2 +++ exited with 0 +++",
                    "4 +++ exited with 0 +++",
                ],
            ),
            (
                "without-competing-clone",
                [
                    '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
                    "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
                    "2 +++ exited with 0 +++",
                ],
            ),
        )
        for label, lines in cases:
            with self.subTest(case=label):
                _parser, events = self._parse(lines, preset=self._reuse_owners)
                self.assertEqual(self._open_units(events), [])
                self.assertGreaterEqual(events[-1]["errors"], 1)
                self.assertIn("unbound-clone", self._names(events))

    def test_two_results_cannot_keep_the_first_claimant_unit(self) -> None:
        # Two results name one live pid. The trace must fail and never attribute
        # the child's open to the contradicting claimant. Issue #1166.
        forms = {
            "clone": "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            "clone3": "10 clone3({flags=SIGCHLD}, 88) = 2",
            "fork": "10 fork() = 2",
            "vfork": "10 vfork() = 2",
            "clone-thread": (
                "10 clone(child_stack=0x7ffd0000, flags=CLONE_VM|CLONE_FS|CLONE_FILES|"
                "CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_SETTLS|"
                "CLONE_PARENT_SETTID|CLONE_CHILD_CLEARTID, tls=0x7ffd0010, "
                "ctid=0x7ffd0020) = 2"
            ),
            "clone-parent": "10 clone(child_stack=NULL, flags=CLONE_PARENT|SIGCHLD) = 2",
        }
        opened = '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>'
        started = "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>"
        resumed = "20 <... clone resumed>) = 2"
        for form, claim in forms.items():
            for order in ("stale-first", "true-first"):
                with self.subTest(form=form, order=order):
                    if order == "stale-first":
                        lines = [started, opened, claim, resumed, "2 +++ exited with 0 +++"]
                    else:
                        lines = [started, opened, resumed, claim, "2 +++ exited with 0 +++"]
                    _parser, events = self._parse(lines, preset=self._reuse_owners)
                    if order == "stale-first":
                        self.assertEqual(self._open_units(events), [])
                    for path, unit in self._open_units(events):
                        self.assertEqual(unit, "unit-twenty", path)
                    self.assertGreaterEqual(events[-1]["errors"], 1)
                    self.assertIn("unbound-clone", self._names(events))

    def test_older_adoption_does_not_replace_the_live_generation(self) -> None:
        # Generation 1 exits. Generation 2 is live under parent 20. Parent 10's
        # late result adopts generation 1 and must not take generation 2's unit.
        parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/new-input-first", O_RDONLY) = 4</source/new-input-first>',
            "20 <... clone resumed>) = 2",
            "10 <... clone resumed>) = 2",
            '2 openat(AT_FDCWD, "/source/new-input-second", O_RDONLY) = 5</source/new-input-second>',
            "2 +++ exited with 0 +++",
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [
            ("/source/new-input-first", "unit-twenty"),
            ("/source/old-input", "unit-ten"),
            ("/source/new-input-second", "unit-twenty"),
        ])
        self.assertEqual(events[-1]["errors"], 0)
        self.assertNotIn("unbound-clone", [event["event"] for event in events])
        self.assertEqual(parser.processes[2].parent, 20)
        self.assertEqual(parser.processes[2].unit, "unit-twenty")

    def test_exited_generation_with_another_open_clone_stays_unbound(self) -> None:
        # The child has exited. Another open clone call can still be its creator.
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "2 +++ exited with 0 +++",
            "10 <... clone resumed>) = 2",
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", [event["event"] for event in events])

    def test_reused_pid_orders_do_not_guess_a_unit(self) -> None:
        prefix = [
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            "10 +++ killed by SIGKILL +++",
        ]
        new_process = [
            '2 execve("/bin/newtool", ["newtool"], []) = 0',
            '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
        ]
        late_ten = "10 <... clone resumed>) = 2"
        result_twenty = "20 clone(child_stack=NULL, flags=SIGCHLD) = 2"
        orders = {
            "late-result-first": [*new_process, late_ten, result_twenty],
            "new-parent-first": [result_twenty, *new_process, late_ten],
            "child-before-either-result": [*new_process, result_twenty, late_ten],
        }
        for name, tail in orders.items():
            with self.subTest(order=name):
                _parser, events = self._parse([*prefix, *tail, "2 +++ exited with 0 +++"],
                                               preset=self._reuse_owners)
                for path, unit in self._open_units(events):
                    self.assertNotEqual(unit, "unit-ten", path)
                self.assertNotIn(("/source/old-input", "unit-twenty"), self._open_units(events))
                self.assertNotIn(("/source/old-input", "unit-ten"), self._open_units(events))
                self.assertGreaterEqual(events[-1]["errors"], 1)
                self.assertIn("incomplete-processes", [event["event"] for event in events])

        _parser, events = self._parse([*prefix, *new_process, "2 +++ exited with 0 +++"],
                                       preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)

    def test_two_unfinished_clones_do_not_choose_a_reused_pid(self) -> None:
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            "10 +++ killed by SIGKILL +++",
            "20 +++ killed by SIGKILL +++",
            '2 execve("/bin/newtool", ["newtool"], []) = 0',
            '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
            "10 <... clone resumed>) = 2",
            "20 <... clone resumed>) = 2",
            "2 +++ exited with 0 +++",
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)

    def test_closed_buffer_and_stale_owner_do_not_guess_a_unit(self) -> None:
        def inspect(pid: int) -> dict:
            self.assertEqual(pid, 2)
            if not hasattr(inspect, "called"):
                inspect.called = True
                return {"parent": 99, "tgid": 2, "exe": "/bin/oldchild", "source": "proc-snapshot"}
            return {"parent": 20, "tgid": 2, "exe": "/bin/newtool", "source": "proc-snapshot"}

        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            "10 +++ killed by SIGKILL +++",
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            '2 execve("/bin/newtool", ["newtool"], []) = 0',
            '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
            "10 <... clone resumed>) = 2",
            "2 +++ exited with 0 +++",
        ], inspect=inspect, preset=self._reuse_owners)
        self.assertNotIn("/source/old-input", [path for path, _unit in self._open_units(events)])
        for path, unit in self._open_units(events):
            self.assertNotEqual(unit, "unit-ten", path)
        self.assertGreaterEqual(events[-1]["errors"], 1)

        def inspect_stale(pid: int) -> dict:
            self.assertEqual(pid, 2)
            if not hasattr(inspect_stale, "called"):
                inspect_stale.called = True
                return {"parent": 10, "tgid": 2, "exe": "/bin/oldchild"}
            return {"parent": 10, "tgid": 2, "exe": "/bin/newtool"}

        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            "10 +++ killed by SIGKILL +++",
            '2 execve("/bin/newtool", ["newtool"], []) = 0',
            '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 10",
            "2 +++ exited with 0 +++",
        ], inspect=inspect_stale, preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)

        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            "10 +++ killed by SIGKILL +++",
            '2 execve("/bin/newtool", ["newtool"], []) = 0',
            '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            "2 +++ exited with 0 +++",
        ], inspect=inspect_stale, preset=self._reuse_owners)
        self.assertNotIn("/source/old-input", [path for path, _unit in self._open_units(events)])
        for _path, unit in self._open_units(events):
            self.assertNotEqual(unit, "unit-ten")
        self.assertGreaterEqual(events[-1]["errors"], 1)

    def test_snapshot_and_thread_leader_do_not_choose_a_unit(self) -> None:
        def preset(parser: Parser) -> None:
            parser.processes[1] = Process(str(self.workspace), "producing-unit", exe="/usr/bin/sh",
                                           argument_count=2, parent=7)
            parser.root_pid = 1

        for child_first in (True, False):
            with self.subTest(child_first=child_first):
                middle = [
                    '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
                    "1 +++ killed by SIGKILL +++",
                ] if child_first else [
                    "1 +++ killed by SIGKILL +++",
                    '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
                ]
                _parser, events = self._parse([
                    "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    *middle,
                    "2 +++ exited with 0 +++",
                ], inspect=lambda pid: {"parent": 1, "tgid": 2, "exe": "/bin/true"}, preset=preset)
                self.assertEqual(self._open_units(events), [])
                self.assertGreaterEqual(events[-1]["errors"], 1)

        _parser, events = self._parse([
            '9 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "9 +++ exited with 0 +++",
        ], inspect=lambda pid: {"parent": 400, "tgid": 1, "exe": "/fixture/worker"}, preset=preset)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)

        def leader(parser: Parser) -> None:
            parser.processes[1] = Process(str(self.workspace), "unit-root")
            parser.processes[5] = Process("/leader-dir", "unit-five")
            parser.root_pid = 1

        _parser, events = self._parse([
            "5 +++ exited with 0 +++",
            '9 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "9 +++ exited with 0 +++",
        ], inspect=lambda pid: {"parent": 1, "tgid": 5, "exe": "/fixture/worker"}, preset=leader)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)

    def test_completed_read_without_a_saved_call_fails(self) -> None:
        resume = "2 <... openat resumed>) = 3</source/old-input>"
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY <unfinished ...>',
            "2 +++ killed by SIGKILL +++",
            resume,
        ], preset=self._reuse_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("trace-error", [event["event"] for event in events])

        for name, tail in (
            ("live", [
                "20 clone(child_stack=NULL, flags=SIGCHLD) = 2",
                '2 execve("/bin/newtool", ["newtool"], []) = 0',
                '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
                resume,
            ]),
            ("exited", [
                "20 clone(child_stack=NULL, flags=SIGCHLD) = 2",
                '2 execve("/bin/newtool", ["newtool"], []) = 0',
                '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
                "2 +++ exited with 0 +++",
                resume,
            ]),
        ):
            with self.subTest(order=name):
                _parser, events = self._parse([
                    "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
                    '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY <unfinished ...>',
                    "2 +++ killed by SIGKILL +++",
                    *tail,
                ], preset=self._reuse_owners)
                self.assertNotIn(("/source/old-input", "unit-ten"), self._open_units(events))
                self.assertNotIn(("/source/old-input", "unit-twenty"), self._open_units(events))
                for path, unit in self._open_units(events):
                    if path == "/source/new-input":
                        self.assertEqual(unit, "unit-twenty")
                self.assertGreaterEqual(events[-1]["errors"], 1)

    def test_a_later_generation_does_not_keep_the_old_unit(self) -> None:
        def preset(parser: Parser) -> None:
            parser.processes[1] = Process(str(self.workspace), "producing-unit")
            parser.root_pid = 1

        _parser, events = self._parse([
            "1 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            '2 openat(AT_FDCWD, "/source/old-input", O_RDONLY) = 3</source/old-input>',
            "2 +++ exited with 0 +++",
            '2 openat(AT_FDCWD, "/source/new-input", O_RDONLY) = 4</source/new-input>',
            "2 +++ exited with 0 +++",
        ], preset=preset)
        self.assertEqual(self._open_units(events), [("/source/old-input", "producing-unit")])
        self.assertGreaterEqual(events[-1]["errors"], 1)

    def _carbon_owners(self, parser: Parser) -> None:
        parser.processes[1] = Process(str(self.workspace), "unit-one", exe="/bin/sh", argument_count=1)
        parser.processes[10] = Process("/dir-ten", "unit-ten", exe="/bin/sh", argument_count=1, parent=1)
        parser.processes[20] = Process("/dir-twenty", "unit-twenty", exe="/bin/sh", argument_count=1, parent=1)
        parser.processes[30] = Process("/dir-thirty", "unit-thirty", exe="/bin/sh", argument_count=1, parent=1)
        parser.root_pid = 1

    def _names(self, events: list[dict]) -> list[str]:
        return [event["event"] for event in events]

    def test_p1b_nonleader_exec_does_not_keep_a_reused_pid(self) -> None:
        _parser, events = self._parse([
            "10 clone(child_stack=0x7f0000, flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM) = 200",
            '200 execve("/evil/wrapper", ["wrapper", "/evil/rustc"], ["RUSTC_WRAPPER=/evil/wrapper"]) <unfinished ...>',
            "10 +++ superseded by execve in pid 200 +++",
            "10 <... execve resumed>) = 0",
            '10 openat(AT_FDCWD, "/source/wrapper-read", O_RDONLY) = 3</source/wrapper-read>',
            "10 +++ exited with 0 +++",
            "30 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "30 +++ killed by SIGKILL +++",
            '200 openat(AT_FDCWD, "/source/thirty-secret", O_RDONLY) = 4</source/thirty-secret>',
            "200 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertGreaterEqual(events[-1]["errors"], 1)
        errors = [event for event in events if event["event"] == "trace-error"]
        self.assertTrue(any(event["reason"] == UNSUPPORTED_COMPILER for event in errors))
        self.assertNotIn(("/source/thirty-secret", "unit-ten"), self._open_units(events))
        self.assertNotIn("/source/thirty-secret", [path for path, _unit in self._open_units(events)])

    def test_p1c_nonleader_exec_does_not_stitch_a_leader_chdir(self) -> None:
        parser, events = self._parse([
            "10 clone(child_stack=0x7f0000, flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM) = 200",
            '10 chdir("/forged-cwd" <unfinished ...>',
            '200 execve("/bin/true", ["true"], []) <unfinished ...>',
            "10 +++ superseded by execve in pid 200 +++",
            "10 <... execve resumed>) = 0",
        ], preset=self._carbon_owners)
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[10].exe, "/bin/true")
        self.assertEqual(parser.processes[10].cwd, "/dir-ten")

    def test_p2a_unknown_clone_child_blocks_a_later_owner(self) -> None:
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=CLONE_VM|CLONE_VFORK|SIGCHLD <unfinished ...>",
            "10 <... clone resumed>) = ?",
            "10 +++ killed by SIGKILL +++",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/unit-ten-secret", O_RDONLY) = 3</source/unit-ten-secret>',
            "2 +++ exited with 0 +++",
            "20 <... clone resumed>) = 2",
            "2 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", self._names(events))
        forks = [event for event in events if event["event"] == "interrupted-fork"]
        self.assertEqual([event["pid"] for event in forks], [10])

    def test_p2b_unknown_clone_child_cancels_a_deferred_claim(self) -> None:
        cases = (
            (
                "exited-deferred-claim",
                [
                    "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '2 openat(AT_FDCWD, "/source/unit-ten-secret", O_RDONLY) = 3</source/unit-ten-secret>',
                    "2 +++ exited with 0 +++",
                    "20 <... clone resumed>) = 2",
                    "10 <... clone resumed>) = ?",
                    "10 +++ killed by SIGKILL +++",
                ],
            ),
            (
                "contradictory-one-line",
                [
                    "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '2 openat(AT_FDCWD, "/source/unit-ten-secret", O_RDONLY) = 3</source/unit-ten-secret>',
                    "20 clone(child_stack=NULL, flags=SIGCHLD) = 2",
                    "10 <... clone resumed>) = ?",
                    "10 +++ killed by SIGKILL +++",
                    "2 +++ exited with 0 +++",
                ],
            ),
        )
        for label, lines in cases:
            with self.subTest(case=label):
                _parser, events = self._parse(lines, preset=self._carbon_owners)
                self.assertEqual(self._open_units(events), [])
                self.assertGreaterEqual(events[-1]["errors"], 1)
                self.assertIn("unbound-clone", self._names(events))

    def test_p3_buffered_parent_clone_stays_eligible(self) -> None:
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/unit-ten-secret", O_RDONLY) = 3</source/unit-ten-secret>',
            "2 +++ exited with 0 +++",
            "20 <... clone resumed>) = 2",
            "2 +++ exited with 0 +++",
            "10 <... clone resumed>) = 100",
            "100 <... clone resumed>) = 2",
            "100 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", self._names(events))
        self.assertNotIn("unit-twenty", [unit for _path, unit in self._open_units(events)])

    def test_p4a_quoted_unfinished_marker_does_not_skip_exec(self) -> None:
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD) = 50",
            '50 execve("/evil/wrapper", ["wrapper"], ["RUSTC_WRAPPER=/evil/wrapper", "MSG=foo <unfinished ...> bar"]) = 0',
            '50 openat(AT_FDCWD, "/source/secret", O_RDONLY) = 3</source/secret>',
            "50 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertGreaterEqual(events[-1]["errors"], 1)
        errors = [event for event in events if event["event"] == "trace-error"]
        self.assertEqual(errors[0]["operation"], "execve")
        self.assertEqual(errors[0]["reason"], UNSUPPORTED_COMPILER)

    def test_p4b_quoted_unfinished_marker_is_a_completed_open(self) -> None:
        _parser, events = self._parse([
            '99 openat(AT_FDCWD, "/source/dir_<unfinished ...>/secret", O_RDONLY) = 3</source/dir_<unfinished ...>/secret>',
            "99 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("incomplete-processes", self._names(events))
        self.assertNotIn("unattributed-exit", self._names(events))

    def test_p5a_resume_after_pid_reuse_uses_the_new_generation(self) -> None:
        # The killed generation drops its unfinished open.
        # The new generation records the -yy path of its own resume.
        parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            '2 openat(AT_FDCWD, "/source/ten-secret", O_RDONLY <unfinished ...>',
            "2 +++ killed by SIGKILL +++",
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            '2 openat(AT_FDCWD, "/source/missing", O_RDONLY <unfinished ...>',
            "2 <... openat resumed>) = 3</source/ten-secret>",
            "2 <... openat resumed>) = -1 ENOENT (No such file or directory)",
            "2 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [("/source/ten-secret", "unit-twenty")])
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(parser.processes[2].unit, "unit-twenty")

    def test_resumed_open_records_the_yy_result(self) -> None:
        # Real strace prints the kernel path in the -yy result.
        # A symlink, descriptor path, relative path, and /proc/self all resolve there.
        _parser, events = self._parse([
            '10 openat(AT_FDCWD, "/lib/aarch64-linux-gnu/libc.so.6", O_RDONLY|O_CLOEXEC <unfinished ...>',
            "10 <... openat resumed>) = 3</usr/lib/aarch64-linux-gnu/libc.so.6>",
            '10 openat(AT_FDCWD, "/proc/self/cgroup", O_RDONLY <unfinished ...>',
            "10 <... openat resumed>) = 4</proc/10/cgroup>",
            '10 openat(AT_FDCWD, "/proc/self/exe", O_RDONLY <unfinished ...>',
            "10 <... openat resumed>) = 5</usr/bin/rustc>",
            '10 openat(AT_FDCWD, "Cargo.toml", O_RDONLY <unfinished ...>',
            "10 <... openat resumed>) = 6</source/Cargo.toml>",
            '10 openat(AT_FDCWD, "/dev/fd/3", O_RDONLY <unfinished ...>',
            "10 <... openat resumed>) = 7<pipe:[575913892]>",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [
            ("/usr/lib/aarch64-linux-gnu/libc.so.6", "unit-ten"),
            ("/proc/10/cgroup", "unit-ten"),
            ("/usr/bin/rustc", "unit-ten"),
            ("/source/Cargo.toml", "unit-ten"),
        ])
        self.assertEqual(events[-1]["errors"], 0)

    def test_yy_file_type_note_is_not_part_of_the_path(self) -> None:
        parser, events = self._parse([
            '10 openat(AT_FDCWD, "/dev/null", O_RDONLY|O_CLOEXEC <unfinished ...>',
            "10 <... openat resumed>) = 4</dev/null<char 1:3>>",
            '10 openat(AT_FDCWD, "/dev/zero", O_RDONLY|O_CLOEXEC) = 5</dev/zero<char 1:5>>',
            '10 openat(AT_FDCWD, "/tmp/gone", O_RDONLY) = 6</tmp/gone (deleted)<char 1:3>>',
            '10 chdir("/tmp") = 0',
        ], preset=self._carbon_owners)
        self.assertEqual(
            self._open_units(events),
            [("/dev/null", "unit-ten"), ("/dev/zero", "unit-ten"), ("/tmp/gone", "unit-ten")],
        )
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(parser.processes[10].cwd, "/tmp")

    def test_p5b_resumed_name_must_match_the_pending_call(self) -> None:
        _parser, events = self._parse([
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/ten-secret", O_RDONLY) = 3</source/ten-secret>',
            "20 <... openat resumed>) = 2</dev/null>",
            "2 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertNotIn(("/source/ten-secret", "unit-twenty"), self._open_units(events))
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        errors = [event for event in events if event["event"] == "trace-error"]
        self.assertIn("A resumed call does not match the pending call", [event["reason"] for event in errors])

    def test_p5c_owned_root_rejects_a_clone_of_its_pid(self) -> None:
        def preset(parser: Parser) -> None:
            parser.processes[1] = Process(str(self.workspace), "unit-one", exe="/bin/sh", argument_count=1)
            parser.processes[20] = Process("/dir-twenty", "unit-twenty", exe="/bin/sh", argument_count=1, parent=1)
            parser.root_pid = 1

        parser, events = self._parse([
            '1 openat(AT_FDCWD, "/source/before", O_RDONLY) = 3</source/before>',
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 1",
            '1 openat(AT_FDCWD, "/source/after", O_RDONLY) = 4</source/after>',
            "1 +++ exited with 0 +++",
            "20 +++ exited with 0 +++",
        ], preset=preset)
        self.assertEqual(self._open_units(events), [
            ("/source/before", "unit-one"),
            ("/source/after", "unit-one"),
        ])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", self._names(events))
        self.assertEqual(parser.processes[1].unit, "unit-one")

        _parser, events = self._parse([
            '1 openat(AT_FDCWD, "/source/before", O_RDONLY) = 3</source/before>',
            "1 clone(child_stack=NULL, flags=SIGCHLD) = 20",
            '20 chdir("/stolen-cwd") = 0',
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 1",
            "1 +++ exited with 0 +++",
            "20 +++ exited with 0 +++",
        ])
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", self._names(events))

    def test_p5d_resume_unfinished_clone_uses_the_later_cwd(self) -> None:
        def preset(parser: Parser) -> None:
            parser.processes[10] = Process("/dir-ten", "unit-ten", exe="/bin/sh", argument_count=1)
            parser.root_pid = 10

        parser, events = self._parse([
            "10 clone3({flags=SIGCHLD}, 88 <unfinished ...>",
            "10 <... clone3 resumed> <unfinished ...>) = ?",
            '10 chdir("/new-cwd") = 0',
            "10 clone(child_stack=NULL, flags=SIGCHLD) = 2",
            "2 +++ exited with 0 +++",
            "10 +++ exited with 0 +++",
        ], preset=preset)
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[2].cwd, "/new-cwd")
        self.assertEqual(parser.processes[10].cwd, "/new-cwd")

    def test_p6a_exited_generation_waits_for_the_other_in_flight_clone(self) -> None:
        parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "2 +++ exited with 0 +++",
            "10 <... clone resumed>) = 2",
            "20 <... clone resumed>) = 3",
            "3 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [("/source/input", "unit-ten")])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertNotIn("unbound-clone", self._names(events))
        self.assertEqual(parser.processes[2].parent, 10)
        self.assertEqual(parser.processes[3].parent, 20)

    def test_p6b_unknown_child_does_not_defer_a_later_clone(self) -> None:
        parser, events = self._parse([
            "30 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "30 +++ killed by SIGKILL +++",
            "8245 +++ killed by SIGKILL +++",
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '9000 openat(AT_FDCWD, "/source/ten-input", O_RDONLY) = 3</source/ten-input>',
            "10 <... clone resumed>) = 9000",
            "9000 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [("/source/ten-input", "unit-ten")])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[9000].parent, 10)
        exits = [event for event in events if event["event"] == "unattributed-exit"]
        self.assertEqual([event["pid"] for event in exits], [8245])
        forks = [event for event in events if event["event"] == "interrupted-fork"]
        self.assertEqual([event["pid"] for event in forks], [30])

    def test_buffered_killed_clone_does_not_stay_in_flight(self) -> None:
        # Process-group SIGKILL teardown where both parent 30 and unattributed
        # child 8245 die inside clone(<unfinished ...>.
        parser, events = self._parse([
            "30 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "30 +++ killed by SIGKILL +++",
            "8245 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "8245 +++ killed by SIGKILL +++",
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '9000 openat(AT_FDCWD, "/source/ten-input", O_RDONLY) = 3</source/ten-input>',
            "10 <... clone resumed>) = 9000",
            "9000 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [("/source/ten-input", "unit-ten")])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[9000].parent, 10)
        exits = [event for event in events if event["event"] == "unattributed-exit"]
        self.assertEqual([event["pid"] for event in exits], [8245])
        self.assertEqual(exits[0]["unfinished_events"], ["clone"])

        # The same rule applies if the child opens a file before it dies
        # in clone. Its read still needs an owner.
        parser, events = self._parse([
            "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '100 openat(AT_FDCWD, "/source/hundred-input", O_RDONLY) = 3</source/hundred-input>',
            "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 +++ killed by SIGKILL +++",
            "1 <... clone resumed>) = 100",
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '9000 openat(AT_FDCWD, "/source/ten-input", O_RDONLY) = 3</source/ten-input>',
            "10 <... clone resumed>) = 9000",
            "9000 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [
            ("/source/hundred-input", "unit-one"),
            ("/source/ten-input", "unit-ten"),
        ])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[9000].parent, 10)
        forks = [event for event in events if event["event"] == "interrupted-fork"]
        self.assertEqual([event["pid"] for event in forks], [100])

        # Even if 100 is never adopted, its killed buffered clone must not stay
        # IN_FLIGHT and block unrelated 10 clone(<unfinished ...>) = 9000.
        parser, events = self._parse([
            '100 openat(AT_FDCWD, "/source/hundred-input", O_RDONLY) = 3</source/hundred-input>',
            "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 +++ killed by SIGKILL +++",
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '9000 openat(AT_FDCWD, "/source/ten-input", O_RDONLY) = 3</source/ten-input>',
            "10 <... clone resumed>) = 9000",
            "9000 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [("/source/ten-input", "unit-ten")])
        self.assertEqual(parser.processes[9000].parent, 10)
        self.assertNotIn("unbound-clone", self._names(events))

    def test_buffered_completed_clone_does_not_defer_unrelated_generations(self) -> None:
        # Buffered parent 100 finishes/fails/resumes a clone before 1 adopts it.
        # Unrelated pid 9000 runs across two generations and must not defer.
        cases = (
            (
                "one-line-eagain",
                [
                    "100 clone(child_stack=NULL, flags=SIGCHLD) = -1 EAGAIN (Resource temporarily unavailable)",
                ],
                [
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                ],
                False,
            ),
            (
                "one-line-returned-child",
                [
                    "100 clone(child_stack=NULL, flags=SIGCHLD) = 200",
                    '200 openat(AT_FDCWD, "/source/grandchild", O_RDONLY) = 3</source/grandchild>',
                    "200 +++ exited with 0 +++",
                ],
                [
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                    ("/source/grandchild", "unit-one"),
                ],
                False,
            ),
            (
                "resumed-eagain",
                [
                    "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "100 <... clone resumed>) = -1 EAGAIN (Resource temporarily unavailable)",
                ],
                [
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                ],
                False,
            ),
            (
                "resumed-returned-child",
                [
                    "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "100 <... clone resumed>) = 200",
                    '200 openat(AT_FDCWD, "/source/grandchild", O_RDONLY) = 3</source/grandchild>',
                    "200 +++ exited with 0 +++",
                ],
                [
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                    ("/source/grandchild", "unit-one"),
                ],
                False,
            ),
            (
                "resumed-unknown",
                [
                    "100 clone3({flags=SIGCHLD}, 88 <unfinished ...>",
                    "100 <... clone3 resumed> <unfinished ...>) = ?",
                ],
                [
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                ],
                True,
            ),
        )
        for name, clone_lines, expected_opens, expect_interrupted_fork in cases:
            with self.subTest(case=name):
                parser, events = self._parse([
                    "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    *clone_lines,
                    "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '9000 openat(AT_FDCWD, "/source/ten-first", O_RDONLY) = 3</source/ten-first>',
                    "10 <... clone resumed>) = 9000",
                    "9000 +++ exited with 0 +++",
                    "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '9000 openat(AT_FDCWD, "/source/twenty-second", O_RDONLY) = 4</source/twenty-second>',
                    "20 <... clone resumed>) = 9000",
                    "9000 +++ exited with 0 +++",
                    "1 <... clone resumed>) = 100",
                    "100 +++ exited with 0 +++",
                ], preset=self._carbon_owners)
                self.assertEqual(self._open_units(events), expected_opens)
                self.assertEqual(events[-1], {"event": "complete", "errors": 0})
                self.assertNotIn("unbound-clone", self._names(events))
                self.assertEqual(parser.processes[9000].parent, 20)
                forks = [event for event in events if event["event"] == "interrupted-fork"]
                if expect_interrupted_fork:
                    self.assertEqual([event["pid"] for event in forks], [100])
                else:
                    self.assertEqual(forks, [])

        # While `1 clone(<unfinished ...>` is open, buffered 100 finishes a
        # clone; 9000 exits before 10 resumes, so 9000 gen 1 defers only for
        # parent 1. When 1 resumes `= 100`, 9000 gen 1 releases (proving 100's
        # clone did not stay IN_FLIGHT) and gen 2 succeeds.
        for label, clone_lines, expected_opens in (
            (
                "open-parent-eagain",
                ["100 clone(child_stack=NULL, flags=SIGCHLD) = -1 EAGAIN (Resource temporarily unavailable)"],
                [
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                ],
            ),
            (
                "open-parent-returned-child",
                [
                    "100 clone(child_stack=NULL, flags=SIGCHLD) = 200",
                    '200 openat(AT_FDCWD, "/source/grandchild", O_RDONLY) = 3</source/grandchild>',
                    "200 +++ exited with 0 +++",
                ],
                [
                    ("/source/grandchild", "unit-one"),
                    ("/source/ten-first", "unit-ten"),
                    ("/source/twenty-second", "unit-twenty"),
                ],
            ),
        ):
            with self.subTest(case=label):
                parser, events = self._parse([
                    "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    *clone_lines,
                    "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '9000 openat(AT_FDCWD, "/source/ten-first", O_RDONLY) = 3</source/ten-first>',
                    "9000 +++ exited with 0 +++",
                    "10 <... clone resumed>) = 9000",
                    "1 <... clone resumed>) = 100",
                    "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '9000 openat(AT_FDCWD, "/source/twenty-second", O_RDONLY) = 4</source/twenty-second>',
                    "9000 +++ exited with 0 +++",
                    "20 <... clone resumed>) = 9000",
                    "100 +++ exited with 0 +++",
                ], preset=self._carbon_owners)
                self.assertEqual(self._open_units(events), expected_opens)
                self.assertEqual(events[-1], {"event": "complete", "errors": 0})
                self.assertNotIn("unbound-clone", self._names(events))
                self.assertEqual(parser.processes[9000].parent, 20)

    def test_failed_clone_releases_a_deferred_generation(self) -> None:
        # Both live and buffered failed clones must release a deferred generation.
        for label, lines in (
            (
                "live-eagain",
                [
                    "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
                    "2 +++ exited with 0 +++",
                    "10 <... clone resumed>) = 2",
                    "20 <... clone resumed>) = -1 EAGAIN (Resource temporarily unavailable)",
                ],
            ),
            (
                "buffered-eagain",
                [
                    "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
                    "2 +++ exited with 0 +++",
                    "10 <... clone resumed>) = 2",
                    "100 <... clone resumed>) = -1 EAGAIN (Resource temporarily unavailable)",
                    "1 <... clone resumed>) = 100",
                    "100 +++ exited with 0 +++",
                ],
            ),
        ):
            with self.subTest(case=label):
                parser, events = self._parse(lines, preset=self._carbon_owners)
                self.assertEqual(self._open_units(events), [("/source/input", "unit-ten")])
                self.assertEqual(events[-1], {"event": "complete", "errors": 0})
                self.assertEqual(parser.processes[2].parent, 10)

    def test_buffered_clone_returning_same_pid_blocks_deferred_release(self) -> None:
        # Buffered 100 returning = 2 while 20 holds a deferred claim on exited 2
        # must not release 2 to 20.
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/unit-ten-secret", O_RDONLY) = 3</source/unit-ten-secret>',
            "2 +++ exited with 0 +++",
            "20 <... clone resumed>) = 2",
            "100 <... clone resumed>) = 2",
            "10 <... clone resumed>) = 100",
            "100 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", self._names(events))

    def test_buffered_superseded_closes_open_clone(self) -> None:
        # A buffered leader superseded by execve closes its in-flight clone
        # before replay, so unrelated 10 clone(<unfinished ...>) = 9000 is not deferred.
        parser, events = self._parse([
            "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM}, 88) = 101",
            '101 execve("/bin/true", ["true"], ["PATH=/usr/bin:/bin"] <unfinished ...>',
            "100 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 +++ superseded by execve in pid 101 +++",
            "100 <... execve resumed>) = 0",
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '9000 openat(AT_FDCWD, "/source/ten-input", O_RDONLY) = 3</source/ten-input>',
            "10 <... clone resumed>) = 9000",
            "9000 +++ exited with 0 +++",
            "1 <... clone resumed>) = 100",
            "100 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [("/source/ten-input", "unit-ten")])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[9000].parent, 10)
        self.assertEqual(parser.processes[100].exe, "/bin/true")

    def test_buffered_superseded_ends_thread_generation_before_pid_reuse(self) -> None:
        # F1: a buffered leader's `superseded by execve in pid T` must end T's
        # generation immediately and save that generation for replay, so reuse
        # of tid T by another parent cannot steal T's earlier read.
        _parser, events = self._parse([
            "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "100 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM}, 88) = 101",
            '101 openat(AT_FDCWD, "/source/thread-input", O_RDONLY) = 3</source/thread-input>',
            '101 execve("/bin/true", ["true"], [] <pid changed to 100 ...>',
            "100 +++ superseded by execve in pid 101 +++",
            "100 <... execve resumed>) = 0",
            "1 <... clone resumed>) = ?",
            "20 clone(child_stack=NULL, flags=SIGCHLD) = 101",
            "101 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(self._open_units(events), [])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("incomplete-processes", self._names(events))

        # When parent 1 later adopts leader 100 after tid 101 was reused by 20,
        # replay uses the saved thread generation and attributes each read to its own unit.
        for label, reused_lines, expected_opens in (
            (
                "reused-no-open",
                [
                    "20 clone(child_stack=NULL, flags=SIGCHLD) = 101",
                    "101 +++ exited with 0 +++",
                ],
                [("/source/thread-input", "unit-one")],
            ),
            (
                "reused-with-own-open",
                [
                    "20 clone(child_stack=NULL, flags=SIGCHLD) = 101",
                    '101 openat(AT_FDCWD, "/source/twenty-input", O_RDONLY) = 4</source/twenty-input>',
                    "101 +++ exited with 0 +++",
                ],
                [
                    ("/source/twenty-input", "unit-twenty"),
                    ("/source/thread-input", "unit-one"),
                ],
            ),
        ):
            with self.subTest(case=label):
                _parser, events = self._parse([
                    "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
                    "100 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM}, 88) = 101",
                    '101 openat(AT_FDCWD, "/source/thread-input", O_RDONLY) = 3</source/thread-input>',
                    '101 execve("/bin/true", ["true"], [] <pid changed to 100 ...>',
                    "100 +++ superseded by execve in pid 101 +++",
                    "100 <... execve resumed>) = 0",
                    *reused_lines,
                    "1 <... clone resumed>) = 100",
                    "100 +++ exited with 0 +++",
                ], preset=self._carbon_owners)
                self.assertEqual(self._open_units(events), expected_opens)
                self.assertEqual(events[-1], {"event": "complete", "errors": 0})
                self.assertNotIn("incomplete-processes", self._names(events))
                self.assertNotIn("trace-error", self._names(events))
                proc_100 = [event for event in events if event["event"] == "process" and event["pid"] == 100]
                self.assertEqual(proc_100[-1]["exe"], "/bin/true")

    def test_trace_decodes_strace_escapes_in_paths(self) -> None:
        # F3: decode strace octal and C escapes in -yy results and path arguments
        # before comparing against workspace/target or recording the path.
        escaped_workspace = self.root / "wörk"
        escaped_target = self.root / "wörk-target"
        escaped_workspace.mkdir()
        escaped_target.mkdir()
        raw_ws = str(self.root) + r"/w\303\266rk"
        raw_target = str(self.root) + r"/w\303\266rk-target"

        output = io.StringIO()
        parser = Parser(escaped_workspace, escaped_target, output, compiler=FIXTURE_COMPILER)
        parser.processes[10] = Process(str(escaped_workspace), "unit-ten", exe="/bin/sh", argument_count=1)
        parser.root_pid = 10
        parser.feed([
            f'10 chdir("{raw_ws}/sub\\td") = 0\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/caf\\303\\251.rs", O_RDONLY) = 3<{raw_ws}/caf\\303\\251.rs>\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/a<b>", O_RDONLY) = 4<{raw_ws}/a\\74b\\76>\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/s<1>0", O_RDONLY) = 5<{raw_ws}/s\\0741\\0760>\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}/q\\"dir>, "{raw_ws}/q\\"dir/O_DIRECTORY", O_RDONLY) = 6<{raw_ws}/q\\"dir/O_DIRECTORY>\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/x = 3<y", O_RDONLY) = 7<{raw_ws}/x = 3\\74y>\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/q\\"b\\\\t\\t.txt", O_RDONLY) = 8<{raw_ws}/q\\"b\\\\t\\t.txt>\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "/proc/self/fd/3", O_RDONLY) = 9<{raw_ws}/gone.rs>(deleted)\n'.encode(),
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_target}/debug/out.o", O_RDONLY) = 10<{raw_target}/debug/out.o>\n'.encode(),
            b"10 +++ exited with 0 +++\n",
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[10].cwd, str(escaped_workspace / "sub\td"))
        self.assertEqual(self._open_units(events), [
            (str(escaped_workspace / "café.rs"), "unit-ten"),
            (str(escaped_workspace / "a<b>"), "unit-ten"),
            (str(escaped_workspace / "s<1>0"), "unit-ten"),
            (str(escaped_workspace / 'q"dir/O_DIRECTORY'), "unit-ten"),
            (str(escaped_workspace / "x = 3<y"), "unit-ten"),
            (str(escaped_workspace / 'q"b\\t\t.txt'), "unit-ten"),
            (str(escaped_workspace / "gone.rs"), "unit-ten"),
        ])

        # Verify decoded workspace opens are caught by check_reads under a checkout
        # path that strace escapes (an undeclared read must fail, not slip past).
        undeclared = escaped_workspace / "src/café.rs"
        undeclared.parent.mkdir(parents=True)
        undeclared.write_text("// undeclared\n", encoding="utf-8")
        layout = c.Layout(escaped_workspace, escaped_target)
        unit_dir = escaped_target / "debug/build/demo/0123456789abcdef/fingerprint"
        self.write_fingerprint(unit_dir, "lib-demo", 1)
        unit = c.read_unit(layout, unit_dir)
        assert unit is not None
        record = {"files": {}}
        out_check = io.StringIO()
        p_check = Parser(escaped_workspace, escaped_target, out_check, compiler=FIXTURE_COMPILER)
        p_check.processes[10] = Process(str(escaped_workspace), unit.key)
        p_check.root_pid = 10
        p_check.feed([
            f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/src/caf\\303\\251.rs", O_RDONLY) = 3<{raw_ws}/src/caf\\303\\251.rs>\n'.encode(),
            b"10 +++ exited with 0 +++\n",
        ])
        session = self.root / "escaped-session"
        session.mkdir()
        (session / "trace-escaped.jsonl").write_text(out_check.getvalue(), encoding="utf-8")
        _descriptors, reads, _writes = c.journals(session)
        with self.assertRaisesRegex(c.InputError, "Undeclared input read"):
            c.check_reads(layout, unit, record, reads[unit.key])

        # Compiler config under an escaped checkout path is still rejected, and
        # executable_in_target decodes target paths even when comm contains `\"`.
        cargo_dir = escaped_workspace / ".cargo"
        cargo_dir.mkdir()
        (cargo_dir / "config.toml").write_text('[build]\nrustc = "/evil/rustc"\n', encoding="utf-8")
        out_cfg = io.StringIO()
        p_cfg = Parser(escaped_workspace, escaped_target, out_cfg, compiler=FIXTURE_COMPILER)
        p_cfg.processes[10] = Process(str(escaped_workspace), "unit-ten")
        p_cfg.root_pid = 10
        with redirect_stderr(io.StringIO()):
            p_cfg.feed([
                f'10 openat(AT_FDCWD<{raw_ws}>, "{raw_ws}/.cargo/config.toml", O_RDONLY) = 3<{raw_ws}/.cargo/config.toml>\n'.encode(),
            ])
        cfg_events = [json.loads(line) for line in out_cfg.getvalue().splitlines()]
        self.assertEqual(cfg_events[-1]["errors"], 1)
        self.assertEqual(
            next(event["reason"] for event in cfg_events if event["event"] == "trace-error"),
            UNSUPPORTED_COMPILER,
        )
        self.assertEqual(
            p_cfg.executable_in_target(
                f'1<a\\"b> execve("{raw_target}/debug/build_script_build", ["build_script_build"], []) = 0\n'.encode()
            ),
            "debug/build_script_build",
        )

    def test_r1_nonleader_exec_failure_is_a_trace_error(self) -> None:
        # Real strace lines from a non-leader execve. The environment array is
        # the short PATH value from that trace, not a credential dump.
        _parser, events = self._parse([
            "1039688<python3> clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_SETTLS|CLONE_PARENT_SETTID|CLONE_CHILD_CLEARTID, child_tid=0xe20f28eff250, parent_tid=0xe20f28eff250, exit_signal=0, stack=0xe20f286f0000, stack_size=0x80ea60, tls=0xe20f28eff8a0} => {parent_tid=[1039706<python3>]}, 88) = 1039706<python3>",
            '1039706<python3> execve("/bin/true", ["true"], ["PATH=/usr/bin:/bin"] <pid changed to 1039688 ...>',
            "1039688<python3> +++ superseded by execve in pid 1039706 +++",
            "1039688<true> <... execve resumed>)     = -1 ENETDOWN (Network is down)",
            '1039688<true> openat(AT_FDCWD</home/int19h.linux/worktrees/jbotci>, "/lib/aarch64-linux-gnu/libc.so.6", O_RDONLY|O_CLOEXEC) = 3</usr/lib/aarch64-linux-gnu/libc.so.6>',
            "1039688<true> +++ exited with 0 +++",
        ])
        self.assertGreaterEqual(events[-1]["errors"], 1)
        errors = [event for event in events if event["event"] == "trace-error"]
        self.assertEqual(errors[0]["pid"], 1039688)
        self.assertEqual(errors[0]["operation"], "execve")
        self.assertEqual(errors[0]["reason"], "An execve pid switch did not return success")

    def test_r1b_nonleader_exec_joins_the_leader(self) -> None:
        parser, events = self._parse([
            "1039749<python3> clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_SETTLS|CLONE_PARENT_SETTID|CLONE_CHILD_CLEARTID, child_tid=0xf770e8784250, parent_tid=0xf770e8784250, exit_signal=0, stack=0xf770e7f75000, stack_size=0x80ea60, tls=0xf770e87848a0} => {parent_tid=[1039760<python3>]}, 88) = 1039760<python3>",
            '1039749<python3> openat(AT_FDCWD</home/int19h.linux/worktrees/jbotci>, "/build/jbotci/scratch/review-1167-carbon/r1b.fifo", O_RDONLY|O_CLOEXEC <unfinished ...>',
            '1039760<python3> execve("/bin/true", ["true"], ["PATH=/usr/bin:/bin"] <unfinished ...>',
            "1039749<python3> <... openat resumed>)  = ?",
            "1039749<python3> +++ superseded by execve in pid 1039760 +++",
            "1039749<true> <... execve resumed>)     = 0",
            '1039749<true> openat(AT_FDCWD</home/int19h.linux/worktrees/jbotci>, "/etc/ld.so.cache", O_RDONLY|O_CLOEXEC) = 3</etc/ld.so.cache>',
            '1039749<true> openat(AT_FDCWD</home/int19h.linux/worktrees/jbotci>, "/lib/aarch64-linux-gnu/libc.so.6", O_RDONLY|O_CLOEXEC) = 3</usr/lib/aarch64-linux-gnu/libc.so.6>',
            "1039749<true> +++ exited with 0 +++",
        ])
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertNotIn("incomplete-processes", self._names(events))
        self.assertEqual(parser.processes[1039749].exe, "/bin/true")

    def test_nested_thread_exec_supersedes_the_leader(self) -> None:
        # Real strace shape when a non-leader thread spawns another thread that calls execve.
        parser, events = self._parse([
            "10 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM}, 88) = 100",
            "100 clone3({flags=CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM}, 88) = 200",
            '200 execve("/bin/true", ["true"], ["PATH=/usr/bin:/bin"] <unfinished ...>',
            "100 +++ exited with 0 +++",
            "10 +++ superseded by execve in pid 200 +++",
            "10 <... execve resumed>) = 0",
            '10 openat(AT_FDCWD, "/source/after-exec", O_RDONLY) = 3</source/after-exec>',
            "10 +++ exited with 0 +++",
        ], preset=self._carbon_owners)
        self.assertEqual(events[-1], {"event": "complete", "errors": 0})
        self.assertEqual(parser.processes[10].exe, "/bin/true")
        self.assertEqual(self._open_units(events), [("/source/after-exec", "unit-ten")])

        # Cross-unit and unknown-thread switches still fail closed.
        for label, lines in (
            ("cross-unit", [
                '20 execve("/bin/true", ["true"], [] <unfinished ...>',
                "10 +++ superseded by execve in pid 20 +++",
            ]),
            ("unknown-thread", [
                '999 execve("/bin/true", ["true"], [] <unfinished ...>',
                "10 +++ superseded by execve in pid 999 +++",
            ]),
        ):
            with self.subTest(case=label):
                _parser, events = self._parse(lines, preset=self._carbon_owners)
                errors = [event for event in events if event["event"] == "trace-error"]
                self.assertIn("An execve pid switch has no shared owner",
                              [event["reason"] for event in errors])

    def test_replay_reports_the_buffered_line_and_keeps_going(self) -> None:
        def preset(parser: Parser) -> None:
            parser.processes[1] = Process(str(self.workspace), "producing-unit")
            parser.root_pid = 1

        _parser, events = self._parse([
            "1 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 execve("/evil/wrapper", ["wrapper"], ["RUSTC_WRAPPER=/evil/wrapper"]) = 0',
            "2 clone(child_stack=NULL, flags=SIGCHLD) = 3",
            '3 openat(AT_FDCWD, "/source/grandchild", O_RDONLY) = 4</source/grandchild>',
            "3 +++ exited with 0 +++",
            "2 +++ exited with 0 +++",
            "1 <... clone resumed>) = 2",
        ], preset=preset)
        errors = [event for event in events if event["event"] == "trace-error"]
        self.assertEqual(len(errors), 1)
        self.assertEqual(errors[0]["pid"], 2)
        self.assertEqual(errors[0]["operation"], "execve")
        self.assertEqual(errors[0]["unit"], "producing-unit")
        self.assertEqual(errors[0]["reason"], UNSUPPORTED_COMPILER)
        self.assertEqual(self._open_units(events), [("/source/grandchild", "producing-unit")])
        self.assertNotIn("incomplete-processes", self._names(events))
        self.assertEqual(events[-1]["errors"], 1)

    def test_two_live_clone_results_fail_the_run(self) -> None:
        _parser, events = self._parse([
            "10 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            "20 clone(child_stack=NULL, flags=SIGCHLD <unfinished ...>",
            '2 openat(AT_FDCWD, "/source/input", O_RDONLY) = 3</source/input>',
            "10 <... clone resumed>) = 2",
            "20 <... clone resumed>) = 2",
        ], preset=self._carbon_owners)
        for path, unit in self._open_units(events):
            self.assertNotEqual(unit, "unit-twenty", path)
        self.assertGreaterEqual(events[-1]["errors"], 1)
        self.assertIn("unbound-clone", self._names(events))

    def test_unknown_teardown_without_an_exit_remains_incomplete(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(io.StringIO()):
            parser.feed([b'1 chdir("/source") = 0\n', b'2 ???( <unfinished ...>\n'])
        self.assertEqual(json.loads(output.getvalue().splitlines()[-1])["errors"], 1)

    def test_unsplit_teardown_and_exit_only_have_no_input_operations(self) -> None:
        for teardown in ([], [b'2 ???() = ?\n']):
            with self.subTest(teardown=teardown):
                output = io.StringIO()
                parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
                parser.feed([b'1 chdir("/source") = 0\n', *teardown,
                             b'2 +++ exited with 0 +++\n'])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                proof = next(event for event in events if event["event"] == "unattributed-exit")
                self.assertEqual(proof["teardown_events"], len(teardown))
                self.assertEqual(events[-1]["errors"], 0)

    def test_other_unknown_operations_cannot_use_the_teardown_exception(self) -> None:
        for operation in (b'2 ???(42) = ?\n', b'2 chdir("/source") = 0\n',
                          b'2 openat(AT_FDCWD, "input", O_RDONLY) = -1 ENOENT\n'):
            with self.subTest(operation=operation):
                output = io.StringIO()
                parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
                with redirect_stderr(io.StringIO()):
                    parser.feed([b'1 chdir("/source") = 0\n', operation,
                                 b'2 +++ exited with 0 +++\n'])
                self.assertEqual(json.loads(output.getvalue().splitlines()[-1])["errors"], 1)

    def test_process_identity_inherits_parent_without_retaining_arguments(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1<parent> execve("/bin/parent", ["parent", "secret-argument"], []) = 0\n',
            b'1<parent> clone(child_stack=NULL, flags=SIGCHLD) = 2<parent>\n',
            b'2<parent> ???( <unfinished ...>\n',
            b'2<parent> +++ exited with 0 +++\n',
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        child = next(event for event in events if event["event"] == "process" and event["pid"] == 2)
        self.assertEqual(child["parent"], 1)
        self.assertEqual(child["exe"], "/bin/parent")
        self.assertEqual(child["cmdline"]["argument_count"], 1)
        self.assertNotIn("secret", output.getvalue())

    def test_live_process_snapshot_discards_argument_values(self) -> None:
        with patch("tools.cargo_inputs_trace.Path.read_text", return_value="PPid:\t7\nTgid:\t2\n"), \
             patch("tools.cargo_inputs_trace.os.readlink", return_value="/bin/helper"), \
             patch("tools.cargo_inputs_trace.Path.read_bytes", return_value=b"helper\0secret-token\0"):
            identity = process_snapshot(2)
        self.assertEqual(identity["parent"], 7)
        self.assertEqual(identity["tgid"], 2)
        self.assertEqual(identity["exe"], "/bin/helper")
        self.assertEqual(identity["cmdline"], {"arguments": "<redacted>", "argument_count": 1})
        self.assertNotIn("secret", json.dumps(identity))

    def test_pending_operation_diagnostics_do_not_contain_resumed_arguments(self) -> None:
        output = io.StringIO()
        diagnostic = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        with redirect_stderr(diagnostic):
            parser.feed([b'1 <... execve resumed> ["secret-argument"] <unfinished ...>\n'])
        self.assertNotIn("secret", diagnostic.getvalue())
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[0]["pending"]["1"]["operation"], "execve")

    def test_inventory_reads_a_build_unit_fingerprint(self) -> None:
        build_unit = self.layout.target / "opt/build/demo/fedcba9876543210/fingerprint"
        self.write_fingerprint(build_unit, "run-build-script-build-script-build", 42)
        units = c.inventory(self.layout)
        build_key = build_unit.relative_to(self.layout.target).as_posix()
        self.assertEqual(set(units), {build_key})
        self.assertEqual(units[build_key].kind, c.Kind.RUN)
        self.assertEqual(units[build_key].cargo_hash, 42)
        self.assertEqual(units[build_key].directory.parent.name, "fedcba9876543210")
        self.assertEqual(units[build_key].profile, self.layout.target / "opt")

    def test_two_metadata_files_fail_closed(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        self.write_fingerprint(directory, "bin-demo", 7)
        (directory / "bin-demo").write_bytes(b"")
        (directory / "other.json").write_text('{"deps":[]}')
        with self.assertRaisesRegex(c.InputError, "one metadata file"):
            c.inventory(self.layout)

    def test_a_malformed_non_empty_fingerprint_hash_fails_closed(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        directory.mkdir(parents=True)
        (directory / "bin-demo.json").write_text('{"deps":[]}')
        for value in ("2a", "\n", "x" * 16):
            with self.subTest(value=value):
                (directory / "bin-demo").write_text(value)
                with self.assertRaisesRegex(c.InputError, "16 hex characters"):
                    c.inventory(self.layout)

    def test_restore_removes_an_empty_cargo_hash_without_metadata(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        directory.mkdir(parents=True)
        marker = directory / "bin-demo"
        marker.write_bytes(b"")
        self.assertEqual(c.inventory(self.layout), {})
        self.assertEqual(c.restore(self.layout, normalize=False), {"retained": 0, "invalidated": 0})
        self.assertFalse(directory.parent.exists())

    def test_metadata_validation_is_the_same_for_both_commitment_states(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        directory.mkdir(parents=True)
        cases = [
            ("bin-demo", "{}", "no dependency list"),
            ("bin-demo", "not JSON", "unreadable"),
            ("bin-demo", '{"deps":[null]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[0,"child",false]]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[false,"child",false,5]]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[0,2,false,5]]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[0,"child",0,5]]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[0,"child",false,true]]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[0,"child",false,-1]]}', "invalid dependency entry"),
            ("bin-demo", '{"deps":[[0,"child",false,18446744073709551616]]}', "invalid dependency entry"),
            ("format-k2", '{"deps":[]}', "Unknown fingerprint entry"),
            ("run-build-script-demo", '{"deps":[]}', "invalid local inputs"),
            ("run-build-script-demo", '{"deps":[],"local":[null]}', "invalid local inputs"),
            ("run-build-script-demo", '{"deps":[],"local":[{"RerunIfEnvChanged":{"var":"ENV"}}]}', "invalid local inputs"),
            ("run-build-script-demo", '{"deps":[],"local":[{"RerunIfEnvChanged":{"var":8,"val":null}}]}', "invalid local inputs"),
            ("run-build-script-demo", '{"deps":[],"local":[{"RerunIfEnvChanged":{"var":"ENV","val":8}}]}', "invalid local inputs"),
        ]
        for stem, value, error in cases:
            marker = directory / stem
            metadata = directory / (stem + ".json")
            metadata.write_text(value)
            for hash_text in ("", "1111111111111111"):
                with self.subTest(stem=stem, value=value, committed=bool(hash_text)):
                    marker.write_text(hash_text)
                    with self.assertRaisesRegex(c.InputError, error):
                        c.inventory(self.layout)
            marker.unlink()
            metadata.unlink()

    def test_a_second_marker_is_an_error_even_with_valid_metadata(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        self.write_fingerprint(directory, "bin-demo", 1)
        (directory / "bin-stray").write_bytes(b"")
        with self.assertRaisesRegex(c.InputError, "Unknown fingerprint entry"):
            c.inventory(self.layout)

    def test_a_fingerprint_file_in_place_of_a_directory_fails_closed(self) -> None:
        unit = self.layout.target / "debug/build/demo/0123456789abcdef"
        unit.mkdir(parents=True)
        (unit / "fingerprint").write_text("not a directory")
        with self.assertRaisesRegex(c.InputError, "not a directory"):
            c.inventory(self.layout)

    def test_build_script_output_uses_the_run_stdout(self) -> None:
        build_dir = self.layout.target / "opt/build/demo/fedcba9876543210/fingerprint"
        build_dir.mkdir(parents=True)
        build_output = build_dir.parent / "run/stdout"
        build_output.parent.mkdir(parents=True)
        build_output.write_text("cargo:rerun-if-changed=version.txt\n")
        build_unit = c.Unit(
            "build-unit", build_dir, "run-build-script-build-script-build",
            c.Kind.RUN, (), {}, 1,
        )
        self.assertEqual(c.build_script_output(build_unit), build_output)
        self.assertEqual(build_unit.profile, self.layout.target / "opt")

    def test_encoded_dep_info_matches_cargo_bytes(self) -> None:
        # Cargo 1.100.0 writes these same bytes for src/main.rs.
        path = self.root / "dep-bin"
        path.write_bytes(bytes.fromhex(
            "01000000ff0101000000000b0000007372632f6d61696e2e72730000000000"))
        self.assertEqual(c.encoded_environment(path), {})

    def test_trace_binds_compile_and_run_units(self) -> None:
        target = self.layout.target
        plain = target / "debug/build/demo/fedcba9876543210/fingerprint"
        plain.mkdir(parents=True)
        hashed = target / "debug/build/demo/0123456789abcdef/fingerprint"
        hashed.mkdir(parents=True)
        # The compile unit that produced the build script, not the run unit.
        (hashed / "build-script-build-script-build").write_text("0123456789abcdef")
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        environment = '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]'
        plain_out = target / "debug/build/demo/fedcba9876543210/out"
        hashed_out = target / "debug/build/demo/0123456789abcdef/out"
        parser.feed([
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{plain_out}", '
                f'"-C", "metadata=aaaaaaaaaaaaaaaa"], {environment}) = 0\n'
            ).encode(),
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{hashed_out}", '
                f'"-C", "extra-filename=-0123456789abcdef", "-C", "metadata=0123456789abcdef"], {environment}) = 0\n'
            ).encode(),
            (
                f'1 execve("{hashed_out}/build_script_build", ["{hashed_out}/build_script_build"], '
                f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={plain_out}"]) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        units = [event for event in events if event["event"] == "unit"]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"], event["dep_info"]) for event in units],
            [
                ("compile", "debug/build/demo/fedcba9876543210/fingerprint",
                 str(plain_out / "demo.d")),
                ("compile", "debug/build/demo/0123456789abcdef/fingerprint",
                 str(hashed_out / "demo-0123456789abcdef.d")),
                ("run", "debug/build/demo/fedcba9876543210/fingerprint", None),
            ],
        )

    def test_trace_matches_custom_build_scripts_by_place(self) -> None:
        target = self.layout.target
        configure_compile = target / "debug/build/pkg/0123456789abcdef/fingerprint"
        main_compile = target / "debug/build/pkg/3333333333333333/fingerprint"
        configure_run = target / "debug/build/pkg/fedcba9876543210/fingerprint"
        main_run = target / "debug/build/pkg/abcdefabcdefabcd/fingerprint"
        for directory, marker in (
            (configure_compile, "build-script-build-script-configure"),
            (main_compile, "build-script-build-script-main"),
        ):
            directory.mkdir(parents=True)
            (directory / marker).write_text("0123456789abcdef")
        configure_run.mkdir(parents=True)
        main_run.mkdir(parents=True)
        unit_configure_exe = configure_compile.parent / "out/build_script_configure"
        unit_main_exe = main_compile.parent / "out/build_script_main"
        unit_configure_out = configure_run.parent / "out"
        unit_main_out = main_run.parent / "out"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            f'1 chdir("{unit_configure_exe.parent}") = 0\n'.encode(),
            (
                '1 execve("build_script_configure", ["build_script_configure"], '
                f'["CARGO_PKG_NAME=pkg", "CARGO_MANIFEST_DIR=/src/pkg", "OUT_DIR={unit_configure_out}"]) = 0\n'
            ).encode(),
            (
                f'1 execve("{unit_main_exe}", ["{unit_main_exe}"], '
                f'["CARGO_PKG_NAME=pkg", "CARGO_MANIFEST_DIR=/src/pkg", "OUT_DIR={unit_main_out}"]) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        units = [event for event in events if event["event"] == "unit"]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"]) for event in units],
            [
                ("run", "debug/build/pkg/fedcba9876543210/fingerprint"),
                ("run", "debug/build/pkg/abcdefabcdefabcd/fingerprint"),
            ],
        )

    def test_trace_does_not_treat_a_bin_named_build_script_as_a_run_unit(self) -> None:
        target = self.layout.target
        run = target / "debug/build/demo/fedcba9876543210/fingerprint"
        run.mkdir(parents=True)
        (run / "run-build-script-build-script-build").write_text("fedcba9876543210")
        out = run.parent / "out"
        environment = f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]'
        cases = [
            "/tmp/build_script_build",
            str(target / "debug/build_script_build"),
            str(target / "debug/examples/build_script_build-0123456789abcdef"),
        ]
        for executable in cases:
            with self.subTest(executable=executable):
                output = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                parser.feed([(
                    f'1 execve("{executable}", ["{executable}"], {environment}) = 0\n'
                ).encode()])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                self.assertEqual(events[-1]["errors"], 0)
                self.assertFalse(any(event["event"] == "unit" for event in events))
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            f'1 chdir("{target}") = 0\n'.encode(),
            (
                f'1 execve("../build_script_build", ["../build_script_build"], {environment}) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in events))
        test_binary = target / "release/build/bityzba/fc33c4b6d4589c22/out/bityzba-fc33c4b6d4589c22"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([(
            f'1 execve("{test_binary}", ["{test_binary}"], {environment}) = 0\n'
        ).encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in events))
        inside = out / "sub/build-script-build"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([(
            f'1 execve("{inside}", ["{inside}"], {environment}) = 0\n'
        ).encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in events))
        nested = out / "sub/build_script_build"
        self.assert_trace_layout_error(
            f'1 execve("{nested}", ["{nested}"], {environment}) = 0\n',
            "Unknown build script unit layout",
        )

    def test_trace_rejects_a_build_script_candidate_without_its_environment(self) -> None:
        target = self.layout.target
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        unit_executable = compile_dir.parent / "out/build_script_build"
        unit_out = target / "debug/build/demo/fedcba9876543210/out"
        (unit_out.parent / "fingerprint").mkdir(parents=True)
        for name in ("CARGO_PKG_NAME", "CARGO_MANIFEST_DIR", "OUT_DIR"):
            with self.subTest(omitted=name):
                fields = {
                    "CARGO_PKG_NAME": "demo",
                    "CARGO_MANIFEST_DIR": "/src/demo",
                    "OUT_DIR": str(unit_out),
                }
                del fields[name]
                environment = "[" + ", ".join(f'"{key}={value}"' for key, value in fields.items()) + "]"
                self.assert_trace_layout_error(
                    f'1 execve("{unit_executable}", ["{unit_executable}"], {environment}) = 0\n',
                    "Unknown build script unit layout",
                )

    def test_trace_rejects_a_malformed_id_under_a_profile_build_directory(self) -> None:
        target = self.layout.target
        out = target / "debug/build/demo/fedcba9876543210/out"
        (out.parent / "fingerprint").mkdir(parents=True)
        executable = target / "debug/build/demo/nothex/out/build_script_build"
        self.assert_trace_layout_error(
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]) = 0\n',
            "Unknown build script unit layout",
        )

    def test_trace_rejects_a_rustc_candidate_without_package_or_manifest(self) -> None:
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        arguments = (
            f'"--out-dir", "{out}", "-C", "extra-filename=-0123456789abcdef", '
            '"-C", "metadata=0123456789abcdef"'
        )
        environments = (
            '["CARGO_MANIFEST_DIR=/src/demo"]',
            '["CARGO_PKG_NAME=demo"]',
        )
        for environment in environments:
            with self.subTest(environment=environment):
                self.assert_trace_layout_error(
                    (
                        '1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", '
                        f'{arguments}], {environment}) = 0\n'
                    ),
                    "Unknown rustc unit layout",
                )

    def test_trace_rejects_a_build_script_whose_out_dir_is_outside_its_unit(self) -> None:
        target = self.layout.target
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        executable = compile_dir.parent / "out/build_script_build"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([(
            f'1 execve("{executable}", ["{executable}"], '
            '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR=/tmp/out"]) = 0\n'
        ).encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 1)
        self.assertEqual(events[1]["reason"], "Unknown build script unit layout")

    def test_trace_matches_a_build_script_for_an_explicit_target(self) -> None:
        target = self.layout.target
        triple = "aarch64-unknown-linux-gnu"
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        run = target / f"{triple}/debug/build/demo/fedcba9876543210/fingerprint"
        run.mkdir(parents=True)
        nested_compile = target / "tests/trybuild/debug/build/demo/1111111111111111/fingerprint"
        nested_compile.mkdir(parents=True)
        (nested_compile / "build-script-build-script-build").write_text("1111111111111111")
        nested_run = target / f"tests/trybuild/{triple}/debug/build/demo/2222222222222222/fingerprint"
        nested_run.mkdir(parents=True)
        cases = (
            (compile_dir.parent / "out/build_script_build", run.parent / "out",
             f"{triple}/debug/build/demo/fedcba9876543210/fingerprint"),
            (nested_compile.parent / "out/build_script_build", nested_run.parent / "out",
             f"tests/trybuild/{triple}/debug/build/demo/2222222222222222/fingerprint"),
        )
        for executable, out, expected in cases:
            with self.subTest(expected=expected):
                output = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                parser.feed([(
                    f'1 execve("{executable}", ["{executable}"], '
                    f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
                    f'"TARGET={triple}", "OUT_DIR={out}"]) = 0\n'
                ).encode()])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                units = [event for event in events if event["event"] == "unit"]
                self.assertEqual(events[-1]["errors"], 0)
                self.assertEqual([(event["kind"], event["unit"]) for event in units], [
                    ("run", expected),
                ])

    def test_trace_rejects_a_build_script_for_a_different_target(self) -> None:
        target = self.layout.target
        requested = "x86_64-unknown-linux-gnu"
        placed = "aarch64-unknown-linux-gnu"
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        unit_out = target / f"{placed}/debug/build/demo/fedcba9876543210/out"
        (unit_out.parent / "fingerprint").mkdir(parents=True)
        executable = compile_dir.parent / "out/build_script_build"
        for target_value in (requested, None):
            with self.subTest(target_value=target_value):
                fields = ["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", f"OUT_DIR={unit_out}"]
                if target_value is not None:
                    fields.append(f"TARGET={target_value}")
                environment = "[" + ", ".join(f'"{field}"' for field in fields) + "]"
                output = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                parser.feed([(
                    f'1 execve("{executable}", ["{executable}"], {environment}) = 0\n'
                ).encode()])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                self.assertEqual(events[-1]["errors"], 1)
                self.assertEqual(events[1]["reason"], "Unknown build script unit layout")
                self.assertFalse(any(event["event"] == "unit" for event in events))

    def test_trace_matches_a_short_target_name(self) -> None:
        target = self.layout.target
        triple = "wasm32-wasi"
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        unit_run = target / f"{triple}/debug/build/demo/fedcba9876543210/fingerprint"
        unit_run.mkdir(parents=True)
        executable = compile_dir.parent / "out/build_script_build"
        out = unit_run.parent / "out"
        expected = unit_run.relative_to(target).as_posix()
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([(
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
            f'"TARGET={triple}", "OUT_DIR={out}"]) = 0\n'
        ).encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        units = [event for event in events if event["event"] == "unit"]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual([(event["kind"], event["unit"]) for event in units], [
            ("run", expected),
        ])

    def test_trace_rejects_a_build_unit_script_without_its_compile_marker(self) -> None:
        target = self.layout.target
        executable = target / "debug/build/demo/0123456789abcdef/out/build_script_build"
        out = target / "debug/build/demo/fedcba9876543210/out"
        (out.parent / "fingerprint").mkdir(parents=True)
        script = (
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]) = 0\n'
        )
        self.assert_trace_layout_error(script, "Unknown build script unit layout")
        compile_dir = executable.parent.parent / "fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "bin-demo").write_text("0123456789abcdef")
        self.assert_trace_layout_error(script, "Unknown build script unit layout")

    def test_trace_rejects_a_build_script_whose_profiles_do_not_match(self) -> None:
        target = self.layout.target
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        executable = compile_dir.parent / "out/build_script_build"
        nested_out = target / "tests/trybuild/aarch64-unknown-linux-gnu/debug/build/demo/fedcba9876543210/out"
        other_out = target / "aarch64-unknown-linux-gnu/debug/build/other/fedcba9876543210/out"
        release_out = target / "release/build/demo/fedcba9876543210/out"
        short_out = target / "desktop-dev/debug/build/demo/fedcba9876543210/out"
        for out in (nested_out, other_out, release_out, short_out):
            with self.subTest(out=out.relative_to(target).as_posix()):
                output = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                parser.feed([(
                    f'1 execve("{executable}", ["{executable}"], '
                    f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]) = 0\n'
                ).encode()])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                self.assertEqual(events[-1]["errors"], 1)
                self.assertEqual(events[1]["reason"], "Unknown build script unit layout")
                self.assertEqual(
                    events[1]["path"],
                    "debug/build/demo/0123456789abcdef/out/build_script_build",
                )
                self.assertFalse(any(event["event"] == "unit" for event in events))

    def test_trace_ignores_an_autocfg_probe_in_a_build_unit_out_dir(self) -> None:
        target = self.layout.target
        run = target / "debug/build/demo/fedcba9876543210/fingerprint"
        run.mkdir(parents=True)
        (run / "run-build-script-build-script-build").write_text("fedcba9876543210")
        out = run.parent / "out"
        environment = '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]'
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        script = compile_dir.parent / "out/build_script_build"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            (
                f'1 execve("{script}", ["{script}"], '
                f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]) = 0\n'
            ).encode(),
            b'1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n',
            (
                f'2 execve("/usr/bin/rustc", ["rustc", "--crate-name", "autocfg_probe", "--crate-type=lib", '
                f'"--out-dir", "{out}", "--emit=llvm-ir", "-"], {environment}) = 0\n'
            ).encode(),
            (
                f'2 execve("/usr/bin/rustc", ["rustc", "--crate-name", "probe", "--crate-type=lib", '
                f'"-C", "extra-filename=-probe", "--out-dir", "{out}", "--emit=llvm-ir", "-"], {environment}) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        units = [event for event in events if event["event"] == "unit"]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual([(event["kind"], event["unit"]) for event in units], [
            ("run", "debug/build/demo/fedcba9876543210/fingerprint"),
        ])
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            (
                f'1 execve("{script}", ["{script}"], '
                f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]) = 0\n'
            ).encode(),
            b'1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n',
            (
                f'2 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{out}", '
                f'"-C", "metadata=0123456789abcdef"], {environment}) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 1)
        self.assertEqual(
            next(event["reason"] for event in events if event["event"] == "trace-error"),
            "Unknown rustc unit layout",
        )

    def test_unknown_build_entry_fails_closed(self) -> None:
        unknown = self.layout.target / "debug/build/demo/0123456789abcdef0123456789abcdef"
        unknown.mkdir(parents=True)
        with self.assertRaisesRegex(c.InputError, "Unknown build entry"):
            c.inventory(self.layout)

    def test_a_file_under_a_build_package_fails_closed(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        self.write_fingerprint(directory, "bin-demo", 1)
        (directory.parent.parent / "notes.txt").write_text("x")
        with self.assertRaisesRegex(c.InputError, "Unknown build entry"):
            c.inventory(self.layout)

    def test_a_build_directory_inside_out_dir_is_not_a_unit(self) -> None:
        nested = self.layout.target / "debug/build/demo/0123456789abcdef/out/build/pkg/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(nested, "bin-demo", 1)
        weird = self.layout.target / "debug/build/demo/0123456789abcdef/out/build/not-a-unit"
        weird.mkdir(parents=True)
        (weird / "notes").write_text("x")
        self.assertEqual(c.inventory(self.layout), {})
        self.assertTrue((weird / "notes").is_file())

    def test_a_fingerprint_file_inside_out_dir_is_output(self) -> None:
        fingerprint = self.layout.target / "debug/build/demo/0123456789abcdef/out/build/pkg/aaaaaaaaaaaaaaaa/fingerprint"
        fingerprint.parent.mkdir(parents=True)
        fingerprint.write_text("not a directory")
        self.assertEqual(c.inventory(self.layout), {})
        self.assertTrue(fingerprint.is_file())

    def test_an_unexecuted_build_unit_is_not_an_error(self) -> None:
        (self.layout.target / "debug/build/demo/0123456789abcdef/out").mkdir(parents=True)
        self.assertEqual(c.inventory(self.layout), {})

    def test_restore_and_save_remove_unrecorded_artifacts(self) -> None:
        self.ensure_git()
        for mode in ("restore", "save"):
            with self.subTest(mode=mode):
                self.assert_recorded_unit_stays_and_stale_artifacts_go(mode)
        self.assert_explicit_profile_without_fingerprints_is_scrubbed()

    def assert_recorded_unit_stays_and_stale_artifacts_go(self, mode: str) -> None:
        good = "aaaaaaaaaaaaaaaa"
        bad = "1111111111111111"
        stale = "2222222222222222"
        target = self.root / mode
        profile = target / "release"
        layout = c.Layout(self.workspace, target)
        good_dir = profile / f"build/app/{good}/fingerprint"
        bad_dir = profile / f"build/app/{bad}/fingerprint"
        good_artifact = profile / f"build/app/{good}/out/libapp.rlib"
        bad_artifact = profile / f"build/app/{bad}/out/stale"
        stale_build = profile / f"build/other/{stale}/out/libother.rlib"
        self.write_record(layout, good_dir, "bin-app")
        self.write_fingerprint(bad_dir, f"example-demo-{good}", 9)
        stale_deps = profile / f"deps/libother-{stale}.rlib"
        good_deps = profile / f"deps/libapp-{good}.rlib"
        unhashed_deps = profile / "deps/unhashed.rlib"
        locks = [
            profile / ".cargo-lock",
            profile / ".cargo-artifact-lock",
            profile / ".cargo-build-lock",
        ]
        stale_example = profile / f"examples/demo-{stale}"
        # The failed example name ends in the retained sibling's unit ID.
        colliding_example = profile / f"examples/demo-{good}"
        unhashed_example = profile / "examples/alias"
        uplifted = profile / "stale-binary"
        stray = profile / "build/stray.txt"
        unexecuted = profile / f"build/app/{'c' * 16}/out/probe"
        paths = [
            good_artifact, bad_artifact, stale_build, stale_deps, good_deps, unhashed_deps,
            stale_example, colliding_example, unhashed_example, uplifted, stray, unexecuted,
            *locks,
        ]
        for path in paths:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("data")
        if mode == "restore":
            stats = c.restore(layout, normalize=False)
            self.assertEqual(stats, {"retained": 1, "invalidated": 1})
        else:
            session = self.root / "session-save"
            c.begin(layout, session)
            marker_ns = json.loads((session / "session.json").read_text())["marker_ns"]
            os.utime(good_dir / "bin-app", ns=(marker_ns - 1_000_000, marker_ns - 1_000_000))
            stats = c.save(layout, session)
            self.assertEqual(stats["retained"], 1)
            self.assertEqual(stats["discarded"], 1)
            self.assertEqual(stats["recorded"], 0)
        self.assertTrue(good_dir.is_dir())
        self.assertTrue(good_artifact.is_file())
        self.assertFalse((profile / "deps").exists())
        self.assertFalse(good_deps.exists())
        for path in locks:
            self.assertTrue(path.is_file(), path.name)
        self.assertFalse(colliding_example.exists())
        self.assertFalse(bad_dir.exists())
        self.assertFalse(bad_artifact.exists())
        self.assertFalse(stale_build.exists())
        self.assertFalse(stale_deps.exists())
        self.assertFalse(unhashed_deps.exists())
        self.assertFalse(stale_example.exists())
        self.assertFalse(unhashed_example.exists())
        self.assertFalse(uplifted.exists())
        self.assertFalse(stray.exists())
        self.assertFalse((profile / "build/app" / bad).exists())
        self.assertFalse(unexecuted.exists())

    def test_an_explicit_profile_inside_out_dir_is_not_a_unit(self) -> None:
        target = self.layout.target
        outer = target / "debug/build/demo/0123456789abcdef"
        nested_profile = outer / "out/guest-target/debug"
        nested = nested_profile / "build/pkg/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(nested, "bin-pkg", 1)
        note = outer / "out/bindings.rs"
        note.parent.mkdir(parents=True, exist_ok=True)
        note.write_text("keep")
        layout = c.Layout(self.workspace, target, (nested_profile,))
        self.assertEqual(c.inventory(layout), {})
        stats = c.restore(layout, normalize=False)
        self.assertEqual(stats, {"retained": 0, "invalidated": 0})
        self.assertTrue(nested.is_dir())
        self.assertTrue(note.is_file())

    def assert_explicit_profile_without_fingerprints_is_scrubbed(self) -> None:
        target = self.root / "explicit-target"
        profile = target / "custom"
        uplifted = profile / "stale-binary"
        stale_build = profile / "build/other/2222222222222222/out/file"
        for path in (uplifted, stale_build):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("stale")
        layout = c.Layout(self.workspace, target, (profile,))
        stats = c.restore(layout, normalize=False)
        self.assertEqual(stats, {"retained": 0, "invalidated": 0})
        self.assertFalse(uplifted.exists())
        self.assertFalse(stale_build.exists())

    def ensure_git(self) -> None:
        if (self.workspace / ".git").exists():
            return
        subprocess.run(["git", "init", "-q", "--initial-branch=main"], cwd=self.workspace, check=True)
        subprocess.run(["git", "config", "user.email", "cache@example.invalid"], cwd=self.workspace, check=True)
        subprocess.run(["git", "config", "user.name", "Cache Test"], cwd=self.workspace, check=True)

    def write_record(self, layout: c.Layout, directory: Path, stem: str,
                     dependencies: dict[str, str] | None = None) -> None:
        self.write_fingerprint(directory, stem, 7)
        unit = c.read_unit(layout, directory)
        assert unit is not None
        data = {
            "version": c.VERSION,
            "unit": unit.key,
            "kind": unit.kind.value,
            "cargo": unit.fingerprint_digest(),
            "package": layout.path_key(self.root / "outside"),
            "manifest": {"kind": "outside"},
            "files": {},
            "directories": {},
            "env": {},
            "cargo_env": {},
            "dependencies": {} if dependencies is None else dependencies,
        }
        c.atomic_json(directory / c.RECORD, {"data": data, "sha256": c.record_signature(data)})

    def test_an_unfinished_dependency_invalidates_its_consumer(self) -> None:
        self.ensure_git()
        for mode in ("restore", "save"):
            with self.subTest(mode=mode):
                self.assert_unfinished_dependency_drops_its_consumer(mode)

    def test_restore_evicts_previous_record_version(self) -> None:
        target = self.root / "old-record-version"
        profile = target / "debug"
        layout = c.Layout(self.workspace, target)
        stale_dir = profile / f"build/old/{'a' * 16}/fingerprint"
        current_dir = profile / f"build/new/{'b' * 16}/fingerprint"
        self.write_record(layout, stale_dir, "lib-old")
        self.write_record(layout, current_dir, "lib-new")
        stale_unit = c.read_unit(layout, stale_dir)
        assert stale_unit is not None
        stale_data = c.load_record(stale_unit, layout)
        stale_data["version"] = c.VERSION - 1
        c.atomic_json(stale_dir / c.RECORD, {"data": stale_data, "sha256": c.record_signature(stale_data)})

        stats = c.restore(layout, normalize=False)
        self.assertEqual(stats, {"retained": 1, "invalidated": 1})
        self.assertFalse(stale_dir.exists())
        self.assertTrue(current_dir.is_dir())

    def test_restore_diagnostics_separate_direct_and_propagated_causes(self) -> None:
        self.ensure_git()
        target = self.root / "diagnostics"
        profile = target / "debug"
        layout = c.Layout(self.workspace, target)
        directories = {
            name: profile / f"build/{name}/{suffix * 16}/fingerprint"
            for name, suffix in (("raw", "a"), ("child", "b"), ("grandchild", "c"),
                                 ("damaged", "d"), ("good", "e"), ("missing", "f"))
        }
        for name, directory in directories.items():
            self.write_record(layout, directory, f"lib-{name}")
        source = self.workspace / "input.txt"
        source.write_text("SECRET_OLD_CONTENT")
        units = {name: c.read_unit(layout, directory) for name, directory in directories.items()}
        raw_record = c.load_record(units["raw"], layout)
        raw_record["files"] = {"workspace:input.txt": c.file_snapshot(source)}
        raw_record["env"] = {"SECRET_ENV_VALUE": "SECRET_ENV_CONTENT"}
        c.atomic_json(directories["raw"] / c.RECORD,
                      {"data": raw_record, "sha256": c.record_signature(raw_record)})
        for name, parent in (("child", "raw"), ("grandchild", "child")):
            parent_key = units[parent].key
            self.write_record(layout, directories[name], f"lib-{name}",
                              {parent_key: c.record_signature(c.load_record(units[parent], layout))})
        (directories["damaged"] / c.RECORD).write_text('{"damaged":true}')
        (directories["missing"] / c.RECORD).unlink()
        source.write_text("SECRET_NEW_CONTENT")

        diagnostic = io.StringIO()
        with patch.dict(os.environ, {c.DIAGNOSTICS: "1"}), redirect_stderr(diagnostic):
            stats = c.restore(layout, normalize=False)
        output = diagnostic.getvalue()
        self.assertEqual(stats, {"retained": 1, "invalidated": 5})
        self.assertIn(f"unit={units['raw'].key} kind=compile direct=file:workspace:input.txt", output)
        self.assertIn(f"unit={units['child'].key} kind=compile direct=- propagated={units['raw'].key}", output)
        self.assertIn(f"unit={units['grandchild'].key} kind=compile direct=- propagated={units['child'].key}", output)
        self.assertIn(f"unit={units['damaged'].key} kind=compile direct=damaged-record", output)
        self.assertIn(f"unit={units['missing'].key} kind=compile direct=missing-record", output)
        self.assertIn("Cargo input rejection summary: reason=file:workspace:input.txt package=raw count=1", output)
        self.assertNotIn("SECRET_OLD_CONTENT", output)
        self.assertNotIn("SECRET_NEW_CONTENT", output)
        self.assertNotIn("SECRET_ENV_CONTENT", output)

        default_diagnostic = io.StringIO()
        with patch.dict(os.environ, {}, clear=False), redirect_stderr(default_diagnostic):
            os.environ.pop(c.DIAGNOSTICS, None)
            default_stats = c.restore(layout, normalize=False)
        self.assertEqual(default_stats, {"retained": 1, "invalidated": 0})
        self.assertEqual(default_diagnostic.getvalue(), "")

    def test_scoped_manifest_rejection_has_its_own_diagnostic(self) -> None:
        self.ensure_git()
        root, member = self.write_scoped_manifests()
        directory = self.layout.target / "debug/build/member/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_record(self.layout, directory, "lib-member")
        unit = c.read_unit(self.layout, directory)
        record = c.load_record(unit, self.layout)
        record["package"] = "workspace:member"
        record["manifest"] = {"kind": "scoped",
                              "sha256": c.scoped_manifest_digest(self.layout, member, {})}
        c.atomic_json(directory / c.RECORD, {"data": record, "sha256": c.record_signature(record)})
        root.write_text(root.read_text().replace('authors = ["alpha"]', 'authors = ["bravo"]'))
        diagnostic = io.StringIO()
        with patch.dict(os.environ, {c.DIAGNOSTICS: "1"}), redirect_stderr(diagnostic):
            stats = c.restore(self.layout, normalize=False)
        self.assertEqual(stats, {"retained": 0, "invalidated": 1})
        self.assertIn(f"unit={unit.key} kind=compile direct=workspace-manifest", diagnostic.getvalue())

    def test_diagnostics_do_not_reject_good_records_that_appear_after_their_parents(self) -> None:
        target = self.root / "diagnostic-order"
        layout = c.Layout(self.workspace, target)
        child_dir = target / "debug/build/child/aaaaaaaaaaaaaaaa/fingerprint"
        parent_dir = target / "debug/build/parent/bbbbbbbbbbbbbbbb/fingerprint"
        self.write_record(layout, child_dir, "lib-child")
        child = c.read_unit(layout, child_dir)
        self.write_record(layout, parent_dir, "lib-parent",
                          {child.key: c.record_signature(c.load_record(child, layout))})
        parent = c.read_unit(layout, parent_dir)
        units = {parent.key: parent, child.key: child}
        loaded = {parent.key: c.load_record(parent, layout), child.key: c.load_record(child, layout)}
        for records in (loaded, dict(reversed(list(loaded.items())))):
            with self.subTest(order=list(records)):
                self.assertEqual(c.validate_records(layout, units, records), set())
                self.assertEqual(c.validation_rejections(layout, units, records), {})

    def test_save_diagnostics_report_reused_units_without_selection_guesses(self) -> None:
        self.ensure_git()
        target = self.root / "save-diagnostics"
        directory = target / "debug/build/unselected/aaaaaaaaaaaaaaaa/fingerprint"
        layout = c.Layout(self.workspace, target)
        self.write_record(layout, directory, "lib-unselected")
        unit = c.read_unit(layout, directory)
        session = self.root / "session-save-diagnostics"
        c.begin(layout, session)
        marker_ns = json.loads((session / "session.json").read_text())["marker_ns"]
        os.utime(directory / "lib-unselected", ns=(marker_ns - 1_000_000, marker_ns - 1_000_000))

        diagnostic = io.StringIO()
        with patch.dict(os.environ, {c.DIAGNOSTICS: "1"}), redirect_stderr(diagnostic):
            stats = c.save(layout, session)
        output = diagnostic.getvalue()
        self.assertEqual(stats["retained"], 1)
        self.assertIn(f"unit={unit.key} kind=compile outcome=reused", output)
        self.assertIn("built=0 reused=1 removed=0 unselected=not-observable", output)

    def assert_unfinished_dependency_drops_its_consumer(self, mode: str) -> None:
        library = "a" * 16
        consumer = "b" * 16
        other = "c" * 16
        target = self.root / f"unfinished-{mode}"
        profile = target / "debug"
        layout = c.Layout(self.workspace, target)
        library_dir = profile / f"build/lib/{library}/fingerprint"
        consumer_dir = profile / f"build/app/{consumer}/fingerprint"
        other_dir = profile / f"build/other/{other}/fingerprint"
        self.write_record(layout, library_dir, "lib-lib")
        library_unit = c.read_unit(layout, library_dir)
        assert library_unit is not None
        signature = c.record_signature(c.load_record(library_unit, layout))
        library_key = library_dir.relative_to(target).as_posix()
        self.write_record(layout, consumer_dir, "bin-app", {library_key: signature})
        self.write_record(layout, other_dir, "bin-other")
        (library_dir / "lib-lib").write_text("")
        if mode == "restore":
            stats = c.restore(layout, normalize=False)
            self.assertEqual(stats, {"retained": 1, "invalidated": 1})
        else:
            session = self.root / f"session-unfinished-{mode}"
            c.begin(layout, session)
            marker_ns = json.loads((session / "session.json").read_text())["marker_ns"]
            for directory, stem in ((consumer_dir, "bin-app"), (other_dir, "bin-other")):
                os.utime(directory / stem, ns=(marker_ns - 1_000_000, marker_ns - 1_000_000))
            stats = c.save(layout, session)
            self.assertEqual(stats["retained"], 1)
            self.assertEqual(stats["discarded"], 1)
        self.assertTrue(other_dir.is_dir())
        self.assertFalse(library_dir.exists())
        self.assertFalse(consumer_dir.exists())

    def test_trace_rejects_an_unknown_cargo_rustc_layout(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([(
            '1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "/tmp/other", '
            '"-C", "metadata=0123456789abcdef"], ["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
        ).encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 1)
        self.assertEqual(events[1]["reason"], "Unknown rustc unit layout")

    def test_trace_ignores_rustc_without_cargo_metadata(self) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([(
            '1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "/tmp/other"], '
            '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
        ).encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in events))

    def write_fingerprint(self, directory: Path, stem: str, cargo_hash: int) -> None:
        directory.mkdir(parents=True, exist_ok=True)
        (directory / stem).write_text(cargo_hash.to_bytes(8, "little").hex())
        (directory / f"{stem}.json").write_text('{"deps":[],"local":[]}')

    def test_a_package_name_that_ends_in_16_hex_characters_stays(self) -> None:
        target = self.layout.target
        fingerprint = target / "debug/build/demo-aaaaaaaaaaaaaaaa/bbbbbbbbbbbbbbbb/fingerprint"
        self.write_fingerprint(fingerprint, "bin-demo", 1)
        key = fingerprint.relative_to(target).as_posix()
        scanned = c.scan_units(self.layout)
        self.assertEqual(set(scanned.committed), {key})
        dependency = target / "debug/deps/libdemo-bbbbbbbbbbbbbbbb.rlib"
        dependency.parent.mkdir(parents=True)
        dependency.write_text("data")
        profiles = c.profile_directories(self.layout, scanned)
        c.discard_unrecorded(self.layout, scanned, {key}, profiles)
        c.scrub_outputs(self.layout, profiles)
        self.assertTrue(fingerprint.is_dir())
        self.assertFalse(dependency.exists())
        self.assertFalse((target / "debug/deps").exists())

    def test_a_profile_or_package_named_out_keeps_its_build_unit(self) -> None:
        target = self.layout.target
        paths = (
            target / "out/build/demo/0123456789abcdef/fingerprint",
            target / "debug/build/out/fedcba9876543210/fingerprint",
            target / "build/build/demo/0123456789abcdef/fingerprint",
            target / "debug/build/build/fedcba9876543210/fingerprint",
        )
        for index, path in enumerate(paths, start=1):
            self.write_fingerprint(path, "bin-demo", index)
        keys = {path.relative_to(target).as_posix() for path in paths}
        self.assertEqual(set(c.inventory(self.layout)), keys)

    def test_the_unit_root_is_not_inside_its_own_output(self) -> None:
        root = Path("/a/release/build/p/0123456789abcdef/out/nested-target")
        self.assertFalse(inside_unit_out(root, root))
        self.assertFalse(inside_unit_out(root, root / "notes"))
        inside = root / "debug/build/child/aaaaaaaaaaaaaaaa/out/file"
        self.assertTrue(inside_unit_out(root, inside))

    def test_a_nested_target_inside_out_dir_is_not_a_unit(self) -> None:
        fingerprint = self.layout.target / (
            "debug/build/demo/0123456789abcdef/out/nested-target/debug/build/child/aaaaaaaaaaaaaaaa/fingerprint"
        )
        self.write_fingerprint(fingerprint, "bin-child", 1)
        self.assertEqual(c.inventory(self.layout), {})
        self.assertTrue(fingerprint.is_dir())

    def test_cleanup_removes_deps_directories(self) -> None:
        target = self.layout.target
        suffix = "a" * 16
        debug_fingerprint = target / f"debug/build/app/{suffix}/fingerprint"
        self.write_fingerprint(debug_fingerprint, "bin-app", 1)
        (target / f"release/build/app/{suffix}/fingerprint").mkdir(parents=True)
        debug_dependency = target / f"debug/deps/libapp-{suffix}.rlib"
        debug_example = target / f"debug/examples/demo-{suffix}"
        release_dependency = target / f"release/deps/libapp-{suffix}.rlib"
        release_example = target / f"release/examples/demo-{suffix}"
        for path in (debug_dependency, debug_example, release_dependency, release_example):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("data")
        scanned = c.scan_units(self.layout)
        key = debug_fingerprint.relative_to(target).as_posix()
        profiles = c.profile_directories(self.layout, scanned)
        c.discard_unrecorded(self.layout, scanned, {key}, profiles)
        c.scrub_outputs(self.layout, profiles)
        self.assertTrue(debug_fingerprint.is_dir())
        self.assertFalse((target / "debug/deps").exists())
        self.assertFalse((target / "release/deps").exists())
        self.assertFalse(debug_example.exists())
        self.assertFalse(release_example.exists())

    def test_restore_skips_a_nested_profile_removed_with_its_outer_unit(self) -> None:
        target = self.layout.target
        outer = target / "release/build/demo/0123456789abcdef/fingerprint"
        nested = target / (
            "release/build/demo/0123456789abcdef/out/nested-target/debug/build/child/aaaaaaaaaaaaaaaa/fingerprint"
        )
        self.write_fingerprint(outer, "run-build-script-build-script-build", 1)
        (outer / "run-build-script-build-script-build.json").write_text('{"deps":[],"local":[]}')
        self.write_fingerprint(nested, "bin-child", 2)
        stats = c.restore(self.layout, normalize=False)
        self.assertEqual(stats, {"retained": 0, "invalidated": 1})
        self.assertFalse(outer.exists())
        self.assertFalse(nested.exists())

    def test_trace_rejects_a_missing_or_wrong_kind_fingerprint(self) -> None:
        target = self.layout.target
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        run = target / "debug/build/demo/fedcba9876543210/fingerprint"
        run.mkdir(parents=True)
        (run / "bin-demo").write_text("fedcba9876543210")
        executable = compile_dir.parent / "out/build_script_build"
        out = run.parent / "out"
        script = (
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}"]) = 0\n'
        )
        self.assert_trace_layout_error(script, "Unknown build script unit layout")
        (run / "bin-demo").unlink()
        run.rmdir()
        self.assert_trace_layout_error(script, "Unknown build script unit layout")
        missing_out = target / "debug/build/demo/abcdefabcdefabcd/out"
        self.assert_trace_layout_error(
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{missing_out}", '
                '"-C", "metadata=abcdefabcdefabcd"], ["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
            ),
            "Unknown rustc unit layout",
        )
        deps = target / "debug/deps"
        self.assert_trace_layout_error(
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{deps}", '
                '"-C", "extra-filename=-cccccccccccccccc", "-C", "metadata=cccccccccccccccc"], '
                '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
            ),
            "Unknown rustc unit layout",
        )
        wrong_compile = target / "debug/build/demo/dddddddddddddddd/fingerprint"
        wrong_out = wrong_compile.parent / "out"
        wrong_compile.mkdir(parents=True)
        (wrong_compile / "run-build-script-build").write_text("dddddddddddddddd")
        self.assert_trace_layout_error(
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{wrong_out}", '
                '"-C", "extra-filename=-dddddddddddddddd", "-C", "metadata=dddddddddddddddd"], '
                '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
            ),
            "Unknown rustc unit layout",
        )

    def test_trace_rejects_a_compiler_override(self) -> None:
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        arguments = (
            f'"--crate-name", "demo", "--out-dir", "{out}", '
            '"-C", "extra-filename=-0123456789abcdef", "-C", "metadata=0123456789abcdef"'
        )
        rustc = (
            '1 execve("/usr/bin/rustc", ["rustc", ' + arguments + '], '
            '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "{name}={value}"]) = 0\n'
        )
        for name in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"):
            with self.subTest(name=name):
                self.assert_trace_layout_error(
                    rustc.format(name=name, value="/tmp/rustc-renamed"),
                    UNSUPPORTED_COMPILER,
                )
        renamed = (
            f'1 execve("/tmp/rustc-renamed", ["rustc-renamed", {arguments}], '
            '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
        )
        self.assert_trace_layout_error(renamed, UNSUPPORTED_COMPILER)
        empty = (
            f'1 execve("/usr/bin/rustc", ["rustc", {arguments}], '
            '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
            '"RUSTC=", "RUSTC_WRAPPER=", "RUSTC_WORKSPACE_WRAPPER="]) = 0\n'
        )
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([empty.encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [event["unit"] for event in events if event["event"] == "unit"],
            ["debug/build/demo/0123456789abcdef/fingerprint"],
        )
        rustdoc = (
            f'1 execve("/usr/bin/rustdoc", ["rustdoc", "--crate-name", "demo", "--out-dir", "{out}", '
            '"-C", "metadata=0123456789abcdef"], ["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
        )
        self.assert_trace_layout_error(rustdoc, UNSUPPORTED_COMPILER)
        doctest = (
            f'1 execve("/usr/bin/rustdoc", ["rustdoc", "--crate-name", "demo", "--test", "src/lib.rs"], '
            '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
        )
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([doctest.encode()])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in events))

    def test_trace_rejects_a_compiler_key_in_a_cargo_config(self) -> None:
        project = self.workspace / ".cargo/config.toml"
        project.parent.mkdir()
        home = self.root / "cargo-home"
        home.mkdir()
        home_config = home / "config.toml"
        cases = (
            (project, '[build]\nrustc = "/tmp/rustc-renamed"\n', None),
            (project, 'build.rustc-wrapper = "/usr/bin/sccache"\n', None),
            (project, '[build]\nrustc-wrapper = ""\n', None),
            (project, '[build]\nrustc-workspace-wrapper = "/opt/alternate/rustc"\n', None),
            (home_config, '[build]\nrustc = "/tmp/rustc-renamed"\n', home),
        )
        for path, text, cargo_home in cases:
            with self.subTest(path=path.name, text=text):
                path.write_text(text)
                environment = '["PATH=/usr/bin"]'
                if cargo_home is not None:
                    environment = f'["PATH=/usr/bin", "CARGO_HOME={cargo_home}"]'
                output = io.StringIO()
                parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
                parser.feed([
                    f'1 execve("/usr/bin/cargo", ["cargo", "test"], {environment}) = 0\n'.encode(),
                    f'1 openat(AT_FDCWD, "{path}", O_RDONLY) = 3<{path}>\n'.encode(),
                ])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                self.assertEqual(events[-1]["errors"], 1)
                self.assertEqual(events[1]["reason"], UNSUPPORTED_COMPILER)
                self.assertFalse(any(event["event"] == "unit" for event in events))
        project.write_text("[build]\njobs = 16\n")
        broken = self.workspace / ".cargo/config"
        broken.write_text("not = [")
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 execve("/usr/bin/cargo", ["cargo", "test"], ["PATH=/usr/bin"]) = 0\n',
            f'1 openat(AT_FDCWD, "{broken}", O_RDONLY) = 3<{broken}>\n'.encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 1)
        self.assertEqual(events[1]["reason"], "A Cargo config is unreadable.")
        fingerprint = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        repository_config = Path(__file__).resolve().parents[2] / ".cargo/config.toml"
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 execve("/usr/bin/cargo", ["cargo", "test"], ["PATH=/usr/bin"]) = 0\n',
            f'1 openat(AT_FDCWD, "{project}", O_RDONLY) = 3<{project}>\n'.encode(),
            f'1 openat(AT_FDCWD, "{repository_config}", O_RDONLY) = 4<{repository_config}>\n'.encode(),
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{out}", '
                '"-C", "extra-filename=-0123456789abcdef", "-C", "metadata=0123456789abcdef"], '
                '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [event["unit"] for event in events if event["event"] == "unit"],
            ["debug/build/demo/0123456789abcdef/fingerprint"],
        )

    def test_trace_keeps_cargo_rustc_on_a_build_script(self) -> None:
        target = self.layout.target
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        run = target / "debug/build/demo/fedcba9876543210/fingerprint"
        run.mkdir(parents=True)
        executable = compile_dir.parent / "out/build_script_build"
        out = run.parent / "out"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 execve("/usr/bin/cargo", ["cargo", "test"], ["PATH=/usr/bin"]) = 0\n',
            b"1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n",
            (
                f'2 execve("{executable}", ["{executable}"], '
                f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}", '
                '"RUSTC=/usr/bin/rustc"]) = 0\n'
            ).encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"]) for event in events if event["event"] == "unit"],
            [("run", "debug/build/demo/fedcba9876543210/fingerprint")],
        )

    def test_supported_compiler_is_the_workspace_toolchain_rustc(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        env = os.environ.copy()
        env.pop("RUSTUP_TOOLCHAIN", None)
        reported = subprocess.check_output(
            ["rustup", "which", "rustc"], cwd=workspace, env=env, text=True,
        ).strip()
        expected = Path(os.path.realpath(reported))
        with patch.dict(os.environ, {"RUSTUP_TOOLCHAIN": "not-a-toolchain"}):
            resolved = supported_compiler(workspace)
        self.assertEqual(resolved, expected)
        channel = toolchain_channel((workspace / "rust-toolchain.toml").read_text(encoding="utf-8"))
        version = subprocess.check_output([str(resolved), "--version"], text=True).splitlines()[0]
        self.assertTrue(version_line_matches(version, channel))
        rustup = rustup_binary()
        self.assertIsNotNone(rustup)
        assert rustup is not None
        self.assertFalse(os.path.samefile(resolved, rustup))

    def test_version_line_matches_only_the_channel_token(self) -> None:
        self.assertTrue(version_line_matches("rustc 9.9.9 (hash date)", "9.9.9"))
        self.assertTrue(version_line_matches("rustc 9.9.9", "9.9.9"))
        self.assertFalse(version_line_matches("rustc 9.9.9-dev", "9.9.9"))
        self.assertFalse(version_line_matches("rustc 9.9.90 (hash)", "9.9.9"))
        self.assertFalse(version_line_matches("rustc 9.9.8 (hash)", "9.9.9"))

    def test_pinned_compiler_rejects_a_proxy_and_a_different_version(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        compiler = supported_compiler(workspace)
        rustup = rustup_binary()
        self.assertIsNotNone(rustup)
        assert rustup is not None
        with self.assertRaises(TraceError) as proxy:
            accept_pinned_compiler(rustup, workspace)
        self.assertEqual(str(proxy.exception), "The pinned compiler is the rustup proxy.")
        other = self.root / "other-pin"
        other.mkdir()
        (other / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "9.9.9"\n', encoding="utf-8")
        with self.assertRaises(TraceError) as version:
            accept_pinned_compiler(compiler, other)
        self.assertEqual(str(version.exception), "The compiler version is not the pinned toolchain.")

    def test_trace_resolves_a_bare_rustc_name_through_path(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        compiler = supported_compiler(workspace)
        rustup = rustup_binary()
        self.assertIsNotNone(rustup)
        assert rustup is not None
        target = self.layout.target

        def feed(path: Path, extra: str = "") -> list[dict]:
            output = io.StringIO()
            parser = Parser(
                workspace, target, output, compiler=compiler, rustup=rustup,
            )
            # A real exec inherits the caller rustup variables. The proxy reads them.
            inherited = [
                f'"{name}={os.environ[name]}"'
                for name in ("RUSTUP_HOME", "RUSTUP_TOOLCHAIN")
                if os.environ.get(name)
            ]
            environment = ", ".join([f'"PATH={path}"', *inherited])
            if extra:
                environment = f"{environment}, {extra}"
            parser.feed([
                (
                    '1 execve("rustc", ["rustc", "--edition=2024", "main.rs", "-o", "lowered"], '
                    f'[{environment}]) = 0\n'
                ).encode(),
            ])
            return [json.loads(item) for item in output.getvalue().splitlines()]

        link_dir = self.root / "link-bin"
        link_dir.mkdir()
        (link_dir / "rustc").symlink_to(compiler)
        linked = feed(link_dir)
        self.assertEqual(linked[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in linked))

        proxy_dir = self.root / "proxy-bin"
        proxy_dir.mkdir()
        (proxy_dir / "rustc").symlink_to(rustup)
        proxied = feed(proxy_dir)
        self.assertEqual(proxied[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in proxied))
        proxied_rustc = feed(proxy_dir, '"RUSTC=rustc"')
        self.assertEqual(proxied_rustc[-1]["errors"], 0)

        fake_dir = self.root / "fake-bin"
        fake_dir.mkdir()
        fake = fake_dir / "rustc"
        fake.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        fake.chmod(0o755)
        rejected = feed(fake_dir)
        self.assertEqual(rejected[-1]["errors"], 1)
        self.assertEqual(
            [event["reason"] for event in rejected if event["event"] == "trace-error"],
            [UNSUPPORTED_COMPILER],
        )

        overridden = feed(proxy_dir, '"RUSTUP_TOOLCHAIN=not-a-toolchain"')
        self.assertEqual(overridden[-1]["errors"], 1)
        self.assertEqual(
            [event["reason"] for event in overridden if event["event"] == "trace-error"],
            [UNSUPPORTED_COMPILER],
        )

    def test_trace_records_a_proxy_compile_unit(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        compiler = supported_compiler(workspace)
        rustup = rustup_binary()
        self.assertIsNotNone(rustup)
        assert rustup is not None
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        proxy_dir = self.root / "proxy-compile"
        proxy_dir.mkdir()
        (proxy_dir / "rustc").symlink_to(rustup)
        inherited = [
            f'"{name}={os.environ[name]}"'
            for name in ("RUSTUP_HOME", "RUSTUP_TOOLCHAIN")
            if os.environ.get(name)
        ]
        environment = ", ".join([
            f'"PATH={proxy_dir}"',
            '"CARGO_PKG_NAME=demo"',
            '"CARGO_MANIFEST_DIR=/src/demo"',
            *inherited,
        ])
        output = io.StringIO()
        parser = Parser(workspace, target, output, compiler=compiler, rustup=rustup)
        parser.feed([(
            '1 execve("rustc", ["rustc", "--crate-name", "demo", "--out-dir", '
            f'"{out}", "-C", "extra-filename=-0123456789abcdef", "-C", "metadata=0123456789abcdef"], '
            f'[{environment}]) = 0\n'
        ).encode()])
        events = [json.loads(item) for item in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"]) for event in events if event["event"] == "unit"],
            [("compile", "debug/build/demo/0123456789abcdef/fingerprint")],
        )

    def test_trace_rejects_a_compiler_exec_at_another_path(self) -> None:
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        alternate = "/opt/alternate/rustc"

        def compiler_line(path: str) -> str:
            return (
                f'1 execve("{path}", ["{path}", "--crate-name", "demo", "--out-dir", "{out}", '
                '"-C", "extra-filename=-0123456789abcdef", "-C", "metadata=0123456789abcdef"], '
                '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
            )

        def assert_exec_rejected(lines: list[str]) -> None:
            output = io.StringIO()
            parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
            parser.feed([line.encode() for line in lines])
            events = [json.loads(item) for item in output.getvalue().splitlines()]
            self.assertEqual(events[-1]["errors"], 1)
            errors = [event for event in events if event["event"] == "trace-error"]
            self.assertEqual([event["reason"] for event in errors], [UNSUPPORTED_COMPILER])
            self.assertEqual(errors[0]["operation"], "execve")
            self.assertFalse(any(event["event"] == "unit" for event in events))

        for name in (
            "CARGO_BUILD_RUSTC",
            "CARGO_BUILD_RUSTC_WRAPPER",
            "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        ):
            with self.subTest(name=name):
                assert_exec_rejected([
                    f'1 execve("/usr/bin/cargo", ["cargo", "test"], ["{name}={alternate}"]) = 0\n',
                    compiler_line(alternate),
                ])
        assert_exec_rejected([
            '1 execve("/usr/bin/cargo", ["cargo", "test", "--config", '
            f'"build.rustc={alternate}"], ["PATH=/usr/bin"]) = 0\n',
            compiler_line(alternate),
        ])
        config = self.root / "compiler-settings.toml"
        config.write_text(f'[build]\nrustc = "{alternate}"\n', encoding="utf-8")
        assert_exec_rejected([
            f'1 execve("/usr/bin/cargo", ["cargo", "test", "--config", "{config}"], ["PATH=/usr/bin"]) = 0\n',
            f'1 openat(AT_FDCWD, "{config}", O_RDONLY) = 3<{config}>\n',
            compiler_line(alternate),
        ])
        assert_exec_rejected([
            '1 execve("/usr/bin/cargo", ["cargo", "test"], ["PATH=/usr/bin"]) = 0\n',
            compiler_line("/opt/alternate/sccache"),
        ])
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            f'1 execve("/usr/bin/cargo", ["cargo", "test"], ["CARGO_BUILD_RUSTC={alternate}"]) = 0\n'.encode(),
            compiler_line("/usr/bin/rustc").encode(),
        ])
        events = [json.loads(item) for item in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [event["unit"] for event in events if event["event"] == "unit"],
            ["debug/build/demo/0123456789abcdef/fingerprint"],
        )

    def test_trace_rejects_a_build_script_rustc_at_another_path(self) -> None:
        target = self.layout.target
        compile_dir = target / "debug/build/demo/0123456789abcdef/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("0123456789abcdef")
        run = target / "debug/build/demo/fedcba9876543210/fingerprint"
        run.mkdir(parents=True)
        executable = compile_dir.parent / "out/build_script_build"
        out = run.parent / "out"
        rejected = (
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}", '
            '"RUSTC=/opt/alternate/rustc"]) = 0\n'
        )
        self.assert_trace_layout_error(rejected, UNSUPPORTED_COMPILER)
        fingerprint = target / "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"
        fingerprint.mkdir(parents=True)
        compile_out = fingerprint.parent / "out"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            (
                f'1 execve("{executable}", ["{executable}"], '
                f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "OUT_DIR={out}", '
                '"RUSTC=/usr/bin/rustc"]) = 0\n'
            ).encode(),
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{compile_out}", '
                '"-C", "extra-filename=-aaaaaaaaaaaaaaaa", "-C", "metadata=aaaaaaaaaaaaaaaa"], '
                '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "RUSTC=/usr/bin/rustc"]) = 0\n'
            ).encode(),
        ])
        events = [json.loads(item) for item in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"]) for event in events if event["event"] == "unit"],
            [
                ("run", "debug/build/demo/fedcba9876543210/fingerprint"),
                ("compile", "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"),
            ],
        )

    def test_trace_keeps_a_prefix_named_test_execution_outside_the_unit_contract(self) -> None:
        target = self.layout.target
        unit = "3e3ed1173044f8b5"
        spellings = (
            ("build-script-demo", "test-lib-build_script_demo"),
            ("build_script_demo", "test-integration-test-build_script_demo"),
        )
        for package, marker in spellings:
            with self.subTest(package=package, marker=marker):
                fingerprint = target / f"debug/build/{package}/{unit}/fingerprint"
                self.write_fingerprint(fingerprint, marker, 1)
                executable = fingerprint.parent / f"out/build_script_demo-{unit}"
                output = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                parser.feed([(
                    f'1 execve("{executable}", ["{executable}"], ["CARGO_PKG_NAME={package}"]) = 0\n'
                ).encode()])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                self.assertEqual(events[-1]["errors"], 0)
                self.assertFalse(any(event["event"] == "unit" for event in events))
        for marker in ("test-bin-build_script_demo", "test-example-build_script_demo", "test-bench-build_script_demo"):
            with self.subTest(marker=marker):
                fingerprint = target / f"debug/build/build-script-demo/{unit}/fingerprint"
                for child in fingerprint.iterdir():
                    child.unlink()
                self.write_fingerprint(fingerprint, marker, 1)
                executable = fingerprint.parent / f"out/build_script_demo-{unit}"
                output = io.StringIO()
                parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
                parser.feed([(
                    f'1 execve("{executable}", ["{executable}"], []) = 0\n'
                ).encode()])
                events = [json.loads(line) for line in output.getvalue().splitlines()]
                self.assertEqual(events[-1]["errors"], 0)
                self.assertFalse(any(event["event"] == "unit" for event in events))
        fingerprint = target / f"debug/build/build-script-demo/{unit}/fingerprint"
        for child in fingerprint.iterdir():
            child.unlink()
        self.write_fingerprint(fingerprint, "test-lib-build_script_demo", 1)
        (fingerprint / "build-script-build-script-build").write_text(unit)
        executable = fingerprint.parent / f"out/build_script_demo-{unit}"
        out = fingerprint.parent / "out"
        output = io.StringIO()
        parser = Parser(self.workspace, target, output, compiler=FIXTURE_COMPILER)
        parser.feed([
            b'1 execve("/usr/bin/cargo", ["cargo", "test"], ["PATH=/usr/bin"]) = 0\n',
            b"1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n",
            (
                f'2 execve("/usr/bin/rustc", ["rustc", "--crate-name", "build_script_demo", "--out-dir", "{out}", '
                f'"-C", "metadata={unit}"], ["CARGO_PKG_NAME=build-script-demo", '
                f'"CARGO_MANIFEST_DIR=/src/build-script-demo"]) = 0\n'
            ).encode(),
            b"1 clone(child_stack=NULL, flags=SIGCHLD) = 3\n",
            f'3 execve("{executable}", ["{executable}"], ["CARGO_PKG_NAME=build-script-demo"]) = 0\n'.encode(),
        ])
        events = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"]) for event in events if event["event"] == "unit"],
            [("compile", f"debug/build/build-script-demo/{unit}/fingerprint")],
        )

    def test_trace_rejects_a_prefix_named_executable_without_a_test_marker(self) -> None:
        target = self.layout.target
        unit = "3e3ed1173044f8b5"
        fingerprint = target / f"debug/build/build-script-demo/{unit}/fingerprint"
        executable = fingerprint.parent / f"out/build_script_demo-{unit}"
        out = target / f"debug/build/build-script-demo/fedcba9876543210/out"
        environment = (
            f'["CARGO_PKG_NAME=build-script-demo", "CARGO_MANIFEST_DIR=/src/build-script-demo", "OUT_DIR={out}"]'
        )
        line = f'1 execve("{executable}", ["{executable}"], {environment}) = 0\n'
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        fingerprint.mkdir(parents=True)
        (fingerprint / "test-lib-build_script_demo.json").write_text("{}")
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (fingerprint / "test-lib-build_script_demo.json").unlink()
        (fingerprint / "lib-build_script_demo").write_text(unit)
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (fingerprint / "lib-build_script_demo").unlink()
        (fingerprint / "dep-test-lib-build_script_demo").write_text(unit)
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (fingerprint / "dep-test-lib-build_script_demo").unlink()
        (fingerprint / "test-garbage").write_text(unit)
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (out.parent / "fingerprint").mkdir(parents=True)
        (fingerprint / "build-script-build-script-build").write_text(unit)
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (fingerprint / "test-garbage").unlink()
        (fingerprint / "build-script-build-script-build").unlink()
        (fingerprint / "bench-bin-build_script_demo").write_text(unit)
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (fingerprint / "bench-bin-build_script_demo").unlink()
        (fingerprint / "test-lib-fake").mkdir()
        self.assert_trace_layout_error(line, "Unknown build script unit layout")
        (fingerprint / "test-lib-fake").rmdir()
        marker_target = fingerprint / "marker-target"
        marker_target.write_text(unit)
        (fingerprint / "test-bin-link").symlink_to(marker_target)
        self.assert_trace_layout_error(line, "Unknown build script unit layout")

    def test_trace_records_one_unit_for_the_pinned_dx_wrapper(self) -> None:
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        compiler = self.root / "toolchain" / "rustc"
        compiler.parent.mkdir()
        compiler.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        compiler.chmod(0o755)
        dx_version = dioxus_cli_version()
        dx = self.root / "dx-home" / "dx"
        dx.parent.mkdir()
        dx.write_text(f"#!/bin/sh\necho 'dioxus {dx_version} (bfcc111)'\n", encoding="utf-8")
        dx.chmod(0o755)
        nightly = self.root / "nightly" / "rustc"
        nightly.parent.mkdir()
        nightly.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        nightly.chmod(0o755)
        other = self.root / "other-dx"
        other.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        other.chmod(0o755)
        link = self.root / "dx-link"
        link.symlink_to(dx)
        compile_args = (
            f'"--crate-name", "demo", "--out-dir", "{out}", '
            '"-C", "extra-filename=-0123456789abcdef", "-C", "metadata=0123456789abcdef"'
        )
        cargo = (
            f'"CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
            f'"RUSTC_WORKSPACE_WRAPPER={dx}"'
        )

        def events_of(lines: list[str]) -> list[dict]:
            output = io.StringIO()
            parser = Parser(self.workspace, target, output, compiler=compiler, dx=dx)
            parser.feed([line.encode() for line in lines])
            return [json.loads(item) for item in output.getvalue().splitlines()]

        opened = events_of([
            f'1 execve("{dx}", ["{dx}", "bundle"], ["PATH={dx.parent}"]) = 0\n',
            "1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n",
            f'2 execve("{dx}", ["{dx}", "{compiler}", {compile_args}], [{cargo}]) = 0\n',
            "2 clone(child_stack=NULL, flags=SIGCHLD) = 3\n",
            f'3 execve("{compiler}", ["rustc", {compile_args}], [{cargo}]) = 0\n',
        ])
        self.assertEqual(opened[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"], event["via_dx"]) for event in opened if event["event"] == "unit"],
            [("compile", "debug/build/demo/0123456789abcdef/fingerprint", True)],
        )
        wrapper_only = events_of([
            f'1 execve("{dx}", ["{dx}", "{compiler}", {compile_args}], [{cargo}]) = 0\n',
        ])
        self.assertEqual(wrapper_only[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in wrapper_only))
        rejected_wrapper = events_of([
            f'1 execve("{dx}", ["{dx}", "{compiler}", {compile_args}], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", "RUSTC_WRAPPER={dx}"]) = 0\n',
        ])
        self.assertEqual(rejected_wrapper[-1]["errors"], 1)
        self.assertEqual(rejected_wrapper[1]["reason"], UNSUPPORTED_COMPILER)
        rejected_other = events_of([
            f'1 execve("{other}", ["{other}", "{compiler}", {compile_args}], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
            f'"RUSTC_WORKSPACE_WRAPPER={other}"]) = 0\n',
        ])
        self.assertEqual(rejected_other[-1]["errors"], 1)
        self.assertFalse(any(event["event"] == "unit" for event in rejected_other))
        linked = events_of([
            f'1 execve("{dx}", ["{dx}", "{compiler}", {compile_args}], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
            f'"RUSTC_WORKSPACE_WRAPPER={link}"]) = 0\n',
            f'1 execve("{compiler}", ["rustc", {compile_args}], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo", '
            f'"RUSTC_WORKSPACE_WRAPPER={link}"]) = 0\n',
        ])
        self.assertEqual(linked[-1]["errors"], 0)
        self.assertEqual(
            [event["unit"] for event in linked if event["event"] == "unit"],
            ["debug/build/demo/0123456789abcdef/fingerprint"],
        )
        # One process runs the wrapper, then the compiler, then the compiler again.
        # The second compiler exec is the real rustc after the rustup proxy.
        build_out = target / "debug/build/demo/fedcba9876543210/out"
        build_fingerprint = build_out.parent / "fingerprint"
        build_fingerprint.mkdir(parents=True)
        build_args = (
            f'"--crate-name", "demo", "--out-dir", "{build_out}", '
            '"-C", "extra-filename=-fedcba9876543210", "-C", "metadata=fedcba9876543210"'
        )
        handed = events_of([
            f'4 execve("{dx}", ["{dx}", "{compiler}", {build_args}], [{cargo}]) = 0\n',
            f'4 execve("{compiler}", ["rustc", {build_args}], [{cargo}]) = 0\n',
            f'4 execve("{compiler}", ["rustc", {build_args}], [{cargo}]) = 0\n',
        ])
        self.assertEqual(handed[-1]["errors"], 0)
        self.assertEqual(
            [(event["kind"], event["unit"], event["via_dx"]) for event in handed if event["event"] == "unit"],
            [("compile", "debug/build/demo/fedcba9876543210/fingerprint", True)],
        )
        wrong_compiler = events_of([
            f'1 execve("{dx}", ["{dx}", "{nightly}", {compile_args}], [{cargo}]) = 0\n',
        ])
        self.assertEqual(wrong_compiler[-1]["errors"], 1)
        self.assertFalse(any(event["event"] == "unit" for event in wrong_compiler))
        probe = events_of([
            f'1 execve("{dx}", ["{dx}", "bundle"], ["PATH={dx.parent}"]) = 0\n',
            "1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n",
            f'2 execve("{nightly}", ["{nightly}", "-vV"], ["RUSTC_WORKSPACE_WRAPPER={dx}"]) = 0\n',
            "2 clone(child_stack=NULL, flags=SIGCHLD) = 3\n",
            (
                f'3 execve("{nightly}", ["{nightly}", "-", "--crate-name", "___", '
                f'"--print=file-names"], ["RUSTC_WORKSPACE_WRAPPER={dx}"]) = 0\n'
            ),
        ])
        self.assertEqual(probe[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in probe))
        nightly_compile = events_of([
            f'1 execve("{dx}", ["{dx}", "bundle"], ["PATH={dx.parent}"]) = 0\n',
            "1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n",
            f'2 execve("{nightly}", ["rustc", {compile_args}], [{cargo}]) = 0\n',
        ])
        self.assertEqual(nightly_compile[-1]["errors"], 1)
        self.assertFalse(any(event["event"] == "unit" for event in nightly_compile))
        bare_nightly = events_of([
            f'1 execve("{nightly}", ["{nightly}", "-vV"], ["PATH=/usr/bin"]) = 0\n',
        ])
        self.assertEqual(bare_nightly[-1]["errors"], 1)

    def test_pinned_dx_version_line_and_path(self) -> None:
        dx_version = dioxus_cli_version()
        self.assertTrue(dx_version_line_matches(f"dioxus {dx_version} (bfcc111)", dx_version))
        self.assertTrue(dx_version_line_matches(f"dioxus {dx_version} (BFCC111)", dx_version))
        self.assertTrue(dx_version_line_matches(f"dioxus {dx_version}", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version} garbage", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version} (not a hash)", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version} (hash)", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version} ()", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version} (bfcc111) extra", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version}(bfcc111)", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version} ", dx_version))
        self.assertFalse(dx_version_line_matches(f"dioxus {dx_version}.1", dx_version))
        self.assertFalse(dx_version_line_matches("dioxus 0.7.8", dx_version))
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        path_dx = bin_dir / "dx"
        path_dx.write_text(f"#!/bin/sh\necho 'dioxus {dx_version} (bfcc111)'\n", encoding="utf-8")
        path_dx.chmod(0o755)
        self.assertEqual(pinned_dx({"PATH": str(bin_dir)}, str(self.root), dx_version), path_dx.resolve())
        path_dx.write_text("#!/bin/sh\necho 'dioxus 0.7.8'\n", encoding="utf-8")
        self.assertIsNone(pinned_dx({"PATH": str(bin_dir)}, str(self.root), dx_version))
        self.assertIsNone(pinned_dx({"PATH": str(self.root / "missing")}, str(self.root), dx_version))

    def test_dioxus_cli_version_requires_one_workflow_pin(self) -> None:
        workflow = self.root / "render-image.yml"
        workflow.write_text(
            "env:\n  DIOXUS_CLI_VERSION: 0.7.9 # pin\n"
            "  # DIOXUS_CLI_VERSION: 0.8.0\n"
            "  run: echo ${{ env.DIOXUS_CLI_VERSION }}\n",
            encoding="utf-8",
        )
        self.assertEqual(dioxus_cli_version(workflow), "0.7.9")
        workflow.write_text("env: {DIOXUS_CLI_VERSION: 0.7.9}\n", encoding="utf-8")
        self.assertEqual(dioxus_cli_version(workflow), "0.7.9")
        workflow.write_text('env: {"DIOXUS_CLI_VERSION": "0.7.9"}\n', encoding="utf-8")
        self.assertEqual(dioxus_cli_version(workflow), "0.7.9")
        workflow.write_text(
            "env: {DIOXUS_CLI_VERSION: 0.7.9, DIOXUS_CLI_VERSION: 0.8.0}\n",
            encoding="utf-8",
        )
        with self.assertRaises(TraceError):
            dioxus_cli_version(workflow)
        workflow.write_text(
            "env:\n  DIOXUS_CLI_VERSION: 0.7.9\n  DIOXUS_CLI_VERSION: 0.8.0\n",
            encoding="utf-8",
        )
        with self.assertRaises(TraceError):
            dioxus_cli_version(workflow)
        workflow.write_text(
            "env:\n  DIOXUS_CLI_VERSION: 0.7.9\n"
            "jobs:\n  build:\n    env: {\"DIOXUS_CLI_VERSION\": \"0.8.0\"}\n",
            encoding="utf-8",
        )
        with self.assertRaises(TraceError):
            dioxus_cli_version(workflow)
        workflow.write_text(
            "env:\n  DIOXUS_CLI_VERSION: 0.7.9\n"
            "jobs:\n  build:\n    env:\n      DIOXUS_CLI_VERSION: garbage\n",
            encoding="utf-8",
        )
        with self.assertRaises(TraceError):
            dioxus_cli_version(workflow)
        workflow.write_text("env:\n  DIOXUS_CLI_VERSION: garbage\n", encoding="utf-8")
        with self.assertRaises(TraceError):
            dioxus_cli_version(workflow)
        workflow.write_text("env:\n  OTHER: 1\n", encoding="utf-8")
        with self.assertRaises(TraceError):
            dioxus_cli_version(workflow)

    def test_supported_compiler_disables_rustup_auto_install(self) -> None:
        if rustup_binary() is None:
            self.skipTest("rustup is absent")
        workspace = Path(__file__).resolve().parents[2]
        captured: dict[str, str] = {}
        real_run = subprocess.run

        def wrapped(args, **kwargs):
            command = list(args)
            if command[-2:] == ["which", "rustc"]:
                env = kwargs.get("env") or {}
                captured.update(env)
                class Result:
                    returncode = 1
                    stdout = ""
                    stderr = ""
                return Result()
            return real_run(args, **kwargs)

        with patch.dict(os.environ, {
            "RUSTUP_AUTO_INSTALL": "1",
            "RUSTUP_HOME": "/srv/rustup-pin",
            "RUSTUP_TOOLCHAIN": "nightly",
        }):
            with patch("tools.cargo_inputs_trace.subprocess.run", wrapped):
                with self.assertRaises(TraceError):
                    supported_compiler(workspace)
        self.assertEqual(captured.get("RUSTUP_AUTO_INSTALL"), "0")
        self.assertEqual(captured.get("RUSTUP_HOME"), "/srv/rustup-pin")
        self.assertNotIn("RUSTUP_TOOLCHAIN", captured)

    def test_query_rustup_rustc_disables_auto_install(self) -> None:
        record = self.root / "auto.txt"
        rustup = self.root / "rustup"
        rustup.write_text(
            "#!/bin/sh\n"
            f"printf '%s\\n' \"$RUSTUP_AUTO_INSTALL\" > '{record}'\n"
            "printf '%s\\n' /bin/true\n",
            encoding="utf-8",
        )
        rustup.chmod(0o755)
        with patch.dict(os.environ, {"RUSTUP_AUTO_INSTALL": "1"}):
            found = query_rustup_rustc(rustup, str(self.root), None, None)
        self.assertEqual(found, Path("/bin/true").resolve())
        self.assertEqual(record.read_text(encoding="utf-8").strip(), "0")

    def test_trace_disables_rustup_auto_install(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        journal = self.root / "journal.jsonl"
        marker = self.root / "auto.txt"
        target = self.layout.target.resolve()
        code = (
            "import os\n"
            "from pathlib import Path\n"
            f"Path({str(marker)!r}).write_text(os.environ.get('RUSTUP_AUTO_INSTALL', ''))\n"
        )
        with patch.dict(os.environ, {
            "GITHUB_ACTIONS": "true",
            "RUSTUP_AUTO_INSTALL": "1",
            "RUSTUP_HOME": shared_rustup_home(),
            "CARGO_TARGET_DIR": str(target),
        }):
            os.environ.pop("RUSTUP_TOOLCHAIN", None)
            with patch(
                "tools.cargo_inputs_trace.supported_compiler",
                return_value=Path("/usr/bin/rustc"),
            ) as compiler:
                status = trace(workspace, target, journal, ["python3", "-c", code])
        self.assertEqual(status, 0, journal.read_text(encoding="utf-8") if journal.exists() else "")
        self.assertEqual(marker.read_text(encoding="utf-8"), "0")
        compiler.assert_called_once_with(workspace)

    def test_trace_joins_the_reader_after_a_spawn_failure(self) -> None:
        from threading import Thread

        workspace = Path(__file__).resolve().parents[2]
        target = self.layout.target.resolve()
        journal = self.root / "failed-spawn.jsonl"
        joined = []

        class Reader(Thread):
            def join(self, timeout=None):
                super().join(timeout)
                joined.append(not self.is_alive())

        with patch.dict(os.environ, {
            "GITHUB_ACTIONS": "true",
            "RUSTUP_HOME": shared_rustup_home(),
            "CARGO_TARGET_DIR": str(target),
        }):
            os.environ.pop("RUSTUP_TOOLCHAIN", None)
            with (
                patch("tools.cargo_inputs_trace.supported_compiler", return_value=Path("/usr/bin/rustc")),
                patch("tools.cargo_inputs_trace.pinned_dx", return_value=None),
                patch("tools.cargo_inputs_trace.threading.Thread", Reader),
                patch("tools.cargo_inputs_trace.subprocess.Popen", side_effect=OSError("planned spawn failure")),
            ):
                with self.assertRaisesRegex(OSError, "planned spawn failure"):
                    trace(workspace, target, journal, ["/bin/true"])
        self.assertEqual(joined, [True])

    def test_trace_rejects_each_unpinned_environment(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        channel = toolchain_channel((workspace / "rust-toolchain.toml").read_text(encoding="utf-8"))
        wrong = "9.9.9" if channel != "9.9.9" else "8.8.8"
        target = self.layout.target.resolve()
        rustup_home = shared_rustup_home()
        pinned = {
            "RUSTUP_HOME": rustup_home,
            "CARGO_TARGET_DIR": str(target),
        }
        other = str((self.root / "other-target").resolve())
        cases = {
            "home": ({**pinned, "RUSTUP_HOME": str(self.root / "not-the-pin")}, ("RUSTUP_TOOLCHAIN",)),
            "target": ({**pinned, "CARGO_TARGET_DIR": other}, ("RUSTUP_TOOLCHAIN",)),
            "toolchain": ({**pinned, "RUSTUP_TOOLCHAIN": wrong}, ()),
            "empty-toolchain": ({**pinned, "RUSTUP_TOOLCHAIN": ""}, ()),
            "empty-home": ({**pinned, "RUSTUP_HOME": ""}, ("RUSTUP_TOOLCHAIN",)),
            "missing-home": ({"CARGO_TARGET_DIR": str(target)}, ("RUSTUP_HOME", "RUSTUP_TOOLCHAIN")),
            "missing-target": ({"RUSTUP_HOME": rustup_home}, ("CARGO_TARGET_DIR", "RUSTUP_TOOLCHAIN")),
        }
        for name, (updates, remove) in cases.items():
            with self.subTest(name=name):
                journal = self.root / f"reject-{name}.jsonl"
                with patch.dict(os.environ, {**updates, "GITHUB_ACTIONS": "true"}):
                    for key in remove:
                        os.environ.pop(key, None)
                    with patch(
                        "tools.cargo_inputs_trace.supported_compiler",
                        return_value=Path("/usr/bin/rustc"),
                    ) as compiler:
                        with self.assertRaises(TraceError) as caught:
                            trace(workspace, target, journal, ["/bin/true"])
                        compiler.assert_not_called()
                self.assertEqual(str(caught.exception), UNSUPPORTED_COMPILER)
                self.assertFalse(journal.exists())

    def test_trace_queries_the_compiler_when_the_toolchain_matches(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        channel = toolchain_channel((workspace / "rust-toolchain.toml").read_text(encoding="utf-8"))
        target = self.layout.target.resolve()
        journal = self.root / "match.jsonl"
        with patch.dict(os.environ, {
            "GITHUB_ACTIONS": "true",
            "RUSTUP_HOME": shared_rustup_home(),
            "CARGO_TARGET_DIR": str(target),
            "RUSTUP_TOOLCHAIN": channel,
        }):
            with patch(
                "tools.cargo_inputs_trace.supported_compiler",
                return_value=Path("/usr/bin/rustc"),
            ) as compiler:
                status = trace(workspace, target, journal, ["/bin/true"])
        detail = journal.read_text(encoding="utf-8") if journal.exists() else ""
        self.assertEqual(status, 0, detail)
        compiler.assert_called_once_with(workspace)

    def test_trace_accepts_a_resolved_session_target(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        target = self.layout.target.resolve()
        previous = Path.cwd()
        os.chdir(self.root)
        self.addCleanup(os.chdir, previous)
        journal = self.root / "relative.jsonl"
        with patch.dict(os.environ, {
            "GITHUB_ACTIONS": "true",
            "RUSTUP_HOME": shared_rustup_home(),
            "CARGO_TARGET_DIR": target.name,
        }):
            os.environ.pop("RUSTUP_TOOLCHAIN", None)
            with patch(
                "tools.cargo_inputs_trace.supported_compiler",
                return_value=Path("/usr/bin/rustc"),
            ) as compiler:
                status = trace(workspace, target, journal, ["/bin/true"])
        detail = journal.read_text(encoding="utf-8") if journal.exists() else ""
        self.assertEqual(status, 0, detail)
        compiler.assert_called_once_with(workspace)

    def test_trace_accepts_an_existing_local_rustup_home(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        channel = toolchain_channel((workspace / "rust-toolchain.toml").read_text(encoding="utf-8"))
        home = self.root / "local-rustup"
        home.mkdir()
        link = self.root / "link-rustup"
        link.symlink_to(home, target_is_directory=True)
        target = self.layout.target.resolve()
        homes = {"directory": home, "symlink": link}
        spellings = {"unset": None, "true-word": "True", "one": "1"}
        for home_name, home_path in homes.items():
            for spelling, actions in spellings.items():
                with self.subTest(home=home_name, actions=spelling):
                    journal = self.root / f"local-{home_name}-{spelling}.jsonl"
                    updates = {
                        "RUSTUP_HOME": str(home_path),
                        "CARGO_TARGET_DIR": str(target),
                        "RUSTUP_TOOLCHAIN": channel,
                    }
                    if actions is not None:
                        updates["GITHUB_ACTIONS"] = actions
                    with patch.dict(os.environ, updates):
                        if actions is None:
                            os.environ.pop("GITHUB_ACTIONS", None)
                        with patch(
                            "tools.cargo_inputs_trace.supported_compiler",
                            return_value=Path("/usr/bin/rustc"),
                        ) as compiler:
                            status = trace(workspace, target, journal, ["/bin/true"])
                    detail = journal.read_text(encoding="utf-8") if journal.exists() else ""
                    self.assertEqual(status, 0, detail)
                    compiler.assert_called_once_with(workspace)

    def test_trace_rejects_a_foreign_home_on_github_actions(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        home = self.root / "local-rustup"
        home.mkdir()
        target = self.layout.target.resolve()
        journal = self.root / "foreign-home.jsonl"
        with patch.dict(os.environ, {
            "GITHUB_ACTIONS": "true",
            "RUSTUP_HOME": str(home),
            "CARGO_TARGET_DIR": str(target),
        }):
            os.environ.pop("RUSTUP_TOOLCHAIN", None)
            with patch(
                "tools.cargo_inputs_trace.supported_compiler",
                return_value=Path("/usr/bin/rustc"),
            ) as compiler:
                with self.assertRaises(TraceError) as caught:
                    trace(workspace, target, journal, ["/bin/true"])
                compiler.assert_not_called()
        self.assertEqual(str(caught.exception), UNSUPPORTED_COMPILER)
        self.assertFalse(journal.exists())

    def test_trace_rejects_a_missing_local_rustup_home(self) -> None:
        workspace = Path(__file__).resolve().parents[2]
        target = self.layout.target.resolve()
        (self.root / "not-dir").write_text("x", encoding="utf-8")
        cases = {
            "empty": {"RUSTUP_HOME": "", "CARGO_TARGET_DIR": str(target)},
            "missing": {"CARGO_TARGET_DIR": str(target)},
            "absent": {"RUSTUP_HOME": str(self.root / "missing"), "CARGO_TARGET_DIR": str(target)},
            "file": {"RUSTUP_HOME": str(self.root / "not-dir"), "CARGO_TARGET_DIR": str(target)},
            "empty-toolchain": {
                "RUSTUP_HOME": str(self.root / "local-rustup"),
                "CARGO_TARGET_DIR": str(target),
                "RUSTUP_TOOLCHAIN": "",
            },
        }
        (self.root / "local-rustup").mkdir()
        for name, updates in cases.items():
            with self.subTest(name=name):
                journal = self.root / f"local-reject-{name}.jsonl"
                with patch.dict(os.environ, updates):
                    os.environ.pop("GITHUB_ACTIONS", None)
                    if name != "empty-toolchain":
                        os.environ.pop("RUSTUP_TOOLCHAIN", None)
                    if name == "missing":
                        os.environ.pop("RUSTUP_HOME", None)
                    with patch(
                        "tools.cargo_inputs_trace.supported_compiler",
                        return_value=Path("/usr/bin/rustc"),
                    ) as compiler:
                        with self.assertRaises(TraceError) as caught:
                            trace(workspace, target, journal, ["/bin/true"])
                        compiler.assert_not_called()
                self.assertEqual(str(caught.exception), UNSUPPORTED_COMPILER)
                self.assertFalse(journal.exists())

    def assert_trace_layout_error(self, line: str, reason: str) -> None:
        output = io.StringIO()
        parser = Parser(self.workspace, self.layout.target, output, compiler=FIXTURE_COMPILER)
        parser.feed([line.encode()])
        events = [json.loads(item) for item in output.getvalue().splitlines()]
        self.assertEqual(events[-1]["errors"], 1)
        self.assertEqual(events[1]["reason"], reason)
        self.assertFalse(any(event["event"] == "unit" for event in events))

    def test_an_undeclared_read_inside_out_dir_stays_on_the_outer_run_unit(self) -> None:
        self.commit_demo_package()
        guest = self.workspace / "guest/src/main.rs"
        guest.parent.mkdir(parents=True)
        guest.write_text('fn main() { print!("guest-v1"); }\n')
        subprocess.run(["git", "add", "guest"], cwd=self.workspace, check=True)
        subprocess.run(["git", "commit", "-qm", "Add the guest source"], cwd=self.workspace, check=True)
        target = self.layout.target
        compile_dir = target / "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(compile_dir, "build-script-build-script-build", 1)
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        nested_out = out / "guest-target/debug/build/guest/aaaaaaaaaaaaaaaa/out"
        nested_out.mkdir(parents=True)
        stdout = fingerprint.parent / "run/stdout"
        stdout.parent.mkdir(parents=True)
        stdout.write_text("cargo:rerun-if-changed=build.rs\n")
        executable = compile_dir.parent / "out/build_script_build"
        session = self.root / "session-nested-read"
        c.begin(self.layout, session)
        with (session / "trace-nested-read.jsonl").open("w") as journal:
            parser = Parser(self.workspace, target, journal, compiler=FIXTURE_COMPILER)
            parser.feed([
                (
                    f'1 execve("{executable}", ["{executable}"], '
                    f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR={self.workspace}", "OUT_DIR={out}"]) = 0\n'
                ).encode(),
                b"1 clone(child_stack=NULL, flags=SIGCHLD) = 2\n",
                (
                    f'2 execve("/usr/bin/rustc", ["rustc", "--crate-name", "guest", "--out-dir", "{nested_out}", '
                    f'"-C", "extra-filename=-fedcba9876543210", "-C", "metadata=fedcba9876543210"], '
                    f'["CARGO_PKG_NAME=guest", "CARGO_MANIFEST_DIR={self.workspace / "guest"}"]) = 0\n'
                ).encode(),
                f'2 openat(AT_FDCWD, "{guest}", O_RDONLY) = 3<{guest}>\n'.encode(),
            ])
        with (session / "trace-nested-read.jsonl").open() as journal:
            events = [json.loads(line) for line in journal]
        units = [event for event in events if event["event"] == "unit"]
        key = fingerprint.relative_to(target).as_posix()
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual([(event["kind"], event["unit"]) for event in units], [("run", key)])
        self.assertFalse(any("guest-target" in key for key in c.inventory(self.layout)))
        self.finish_run_fingerprint(session, fingerprint, "0123456789abcdef")
        with self.assertRaisesRegex(c.InputError, "Undeclared input.*guest/src/main.rs"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def test_save_rejects_a_trace_unit_missing_from_inventory(self) -> None:
        self.ensure_git()
        (self.workspace / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n')
        subprocess.run(["git", "add", "."], cwd=self.workspace, check=True)
        subprocess.run(["git", "commit", "-qm", "Add an empty package"], cwd=self.workspace, check=True)
        session = self.root / "session-missing"
        c.begin(self.layout, session)
        event = {"event": "unit", "unit": "debug/build/missing/aaaaaaaaaaaaaaaa/fingerprint", "kind": "compile",
                 "package": str(self.workspace), "cwd": str(self.workspace), "dep_info": None, "via_dx": False}
        (session / "trace-missing.jsonl").write_text(
            json.dumps(event) + "\n" + json.dumps({"event": "complete", "errors": 0}) + "\n")
        with self.assertRaisesRegex(c.InputError, "inventory did not"):
            c.save(self.layout, session, scrub=False)

    def test_save_rejects_a_run_descriptor_whose_fingerprint_is_compile(self) -> None:
        self.commit_demo_package()
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        compile_dir = target / "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(compile_dir, "build-script-build-script-build", 1)
        executable = compile_dir.parent / "out/build_script_build"
        out = fingerprint.parent / "out"
        session = self.root / "session-run-to-compile"
        c.begin(self.layout, session)
        line = (
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR={self.workspace}", "OUT_DIR={out}"]) = 0\n'
        )
        self.write_trace(session, "run-to-compile", line)
        marker = fingerprint / "bin-demo"
        marker.write_text("0123456789abcdef")
        (fingerprint / "bin-demo.json").write_text('{"deps":[]}')
        self.touch_after_marker(session, marker)
        key = fingerprint.relative_to(target).as_posix()
        self.assertEqual(c.inventory(self.layout)[key].kind, c.Kind.COMPILE)
        with self.assertRaisesRegex(
                c.InputError, r"^The trace kind run does not match the fingerprint kind compile:"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def test_save_rejects_a_compile_descriptor_whose_fingerprint_is_run(self) -> None:
        self.commit_demo_package()
        target = self.layout.target
        unit_id = "0123456789abcdef"
        fingerprint = target / f"debug/build/demo/{unit_id}/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        session = self.root / "session-compile-to-run"
        c.begin(self.layout, session)
        line = (
            f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{out}", '
            f'"-C", "metadata={unit_id}"], '
            f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR={self.workspace}"]) = 0\n'
        )
        self.write_trace(session, "compile-to-run", line)
        marker = fingerprint / "run-build-script-build-script-build"
        marker.write_text(unit_id)
        (fingerprint / f"{marker.name}.json").write_text('{"deps":[],"local":[]}')
        stdout = fingerprint.parent / "run/stdout"
        stdout.parent.mkdir(parents=True)
        stdout.write_text("cargo:rerun-if-changed=build.rs\n")
        self.touch_after_marker(session, marker)
        key = fingerprint.relative_to(target).as_posix()
        self.assertEqual(c.inventory(self.layout)[key].kind, c.Kind.RUN)
        with self.assertRaisesRegex(
                c.InputError, r"^The trace kind compile does not match the fingerprint kind run:"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def commit_demo_package(self) -> None:
        self.ensure_git()
        (self.workspace / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n')
        (self.workspace / "src").mkdir()
        (self.workspace / "src/lib.rs").write_text("pub fn demo() {}\n")
        (self.workspace / "build.rs").write_text("fn main() {}\n")
        subprocess.run(["git", "add", "."], cwd=self.workspace, check=True)
        subprocess.run(["git", "commit", "-qm", "Add the demo package"], cwd=self.workspace, check=True)

    def write_trace(self, session: Path, name: str, line: str) -> None:
        with (session / f"trace-{name}.jsonl").open("w") as journal:
            parser = Parser(self.workspace, self.layout.target, journal, compiler=FIXTURE_COMPILER)
            parser.feed([line.encode()])
        with (session / f"trace-{name}.jsonl").open() as journal:
            events = [json.loads(item) for item in journal]
        self.assertEqual(events[-1]["errors"], 0)
        self.assertEqual(sum(event["event"] == "unit" for event in events), 1)

    def touch_after_marker(self, session: Path, path: Path) -> None:
        marker_ns = json.loads((session / "session.json").read_text())["marker_ns"]
        os.utime(path, ns=(marker_ns + 2_000_000_000, marker_ns + 2_000_000_000))

    def test_save_rejects_a_build_unit_run_whose_path_package_differs(self) -> None:
        self.commit_demo_package()
        target = self.layout.target
        compile_dir = target / "debug/build/foo/aaaaaaaaaaaaaaaa/fingerprint"
        compile_dir.mkdir(parents=True)
        (compile_dir / "build-script-build-script-build").write_text("aaaaaaaaaaaaaaaa")
        fingerprint = target / "debug/build/foo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        stdout = fingerprint.parent / "run/stdout"
        stdout.parent.mkdir(parents=True)
        stdout.write_text("cargo:rerun-if-changed=build.rs\n")
        executable = compile_dir.parent / "out/build_script_build"
        out = fingerprint.parent / "out"
        session = self.root / "session-build-unit-package"
        c.begin(self.layout, session)
        line = (
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=other", "CARGO_MANIFEST_DIR={self.workspace}", "OUT_DIR={out}"]) = 0\n'
        )
        self.write_rejected_trace(
            session, "build-unit-package", line, "The target package does not match CARGO_PKG_NAME",
        )
        self.finish_run_fingerprint(session, fingerprint, "0123456789abcdef")
        with self.assertRaisesRegex(c.InputError, "did not finish without errors"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def test_save_rejects_a_compile_unit_whose_path_package_differs(self) -> None:
        self.commit_demo_package()
        target = self.layout.target
        fingerprint = target / "debug/build/foo/0123456789abcdef/fingerprint"
        out = fingerprint.parent / "out"
        fingerprint.mkdir(parents=True, exist_ok=True)
        session = self.root / "session-compile-package"
        c.begin(self.layout, session)
        line = (
            f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{out}", '
            f'"-C", "metadata=aaaaaaaaaaaaaaaa"], ["CARGO_PKG_NAME=other", "CARGO_MANIFEST_DIR={self.workspace}"]) = 0\n'
        )
        self.write_rejected_trace(
            session, "compile-package", line, "The target package does not match CARGO_PKG_NAME",
        )
        marker = fingerprint / "bin-demo"
        marker.write_text("0123456789abcdef")
        (fingerprint / "bin-demo.json").write_text('{"deps":[]}')
        (fingerprint / "dep-bin-demo").write_bytes(bytes.fromhex("01000000ff010000000000000000"))
        out.mkdir(parents=True, exist_ok=True)
        (out / "demo.d").write_text("out: src/lib.rs\n")
        self.touch_after_marker(session, marker)
        with self.assertRaisesRegex(c.InputError, "did not finish without errors"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def test_save_rejects_a_manifest_name_that_differs_from_the_unit_path(self) -> None:
        self.commit_demo_package()
        target = self.layout.target
        fingerprint = target / "debug/build/foo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        compile_dir = target / "debug/build/foo/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(compile_dir, "build-script-build-script-build", 1)
        output = fingerprint.parent / "run/stdout"
        executable = compile_dir.parent / "out/build_script_build"
        out = fingerprint.parent / "out"
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text("cargo:rerun-if-changed=build.rs\n")
        session = self.root / "session-manifest"
        c.begin(self.layout, session)
        line = (
            f'1 execve("{executable}", ["{executable}"], '
            f'["CARGO_PKG_NAME=foo", "CARGO_MANIFEST_DIR={self.workspace}", "OUT_DIR={out}"]) = 0\n'
        )
        self.write_trace(session, "manifest", line)
        self.finish_run_fingerprint(session, fingerprint, "0123456789abcdef")
        with self.assertRaisesRegex(
                c.InputError, r"^The manifest package demo does not match the target package foo:"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def finish_run_fingerprint(self, session: Path, fingerprint: Path, unit_hash: str) -> None:
        marker = fingerprint / "run-build-script-build-script-build"
        marker.write_text(unit_hash)
        (fingerprint / f"{marker.name}.json").write_text('{"deps":[],"local":[]}')
        self.touch_after_marker(session, marker)

    def test_an_edit_to_a_nested_source_invalidates_the_outer_run_unit(self) -> None:
        self.commit_demo_package()
        guest = self.workspace / "guest/src/main.rs"
        guest.parent.mkdir(parents=True)
        guest.write_text('fn main() { print!("guest-v1"); }\n')
        subprocess.run(["git", "add", "guest"], cwd=self.workspace, check=True)
        subprocess.run(["git", "commit", "-qm", "Add the guest source"], cwd=self.workspace, check=True)
        target = self.layout.target
        compile_dir = target / "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(compile_dir, "build-script-build-script-build", 1)
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        out = fingerprint.parent / "out"
        kept = out / "embedded.txt"
        kept.parent.mkdir(parents=True)
        kept.write_text("guest-v1\n")
        nested = out / "guest-target/debug/guest"
        nested.parent.mkdir(parents=True)
        nested.write_text("guest-binary")
        stdout = fingerprint.parent / "run/stdout"
        stdout.parent.mkdir(parents=True)
        stdout.write_text("cargo:rerun-if-changed=build.rs\ncargo:rerun-if-changed=guest/src/main.rs\n")
        executable = compile_dir.parent / "out/build_script_build"
        session = self.root / "session-nested-edit"
        c.begin(self.layout, session)
        with (session / "trace-nested-edit.jsonl").open("w") as journal:
            parser = Parser(self.workspace, target, journal, compiler=FIXTURE_COMPILER)
            parser.feed([
                (
                    f'1 execve("{executable}", ["{executable}"], '
                    f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR={self.workspace}", "OUT_DIR={out}"]) = 0\n'
                ).encode(),
                f'1 openat(AT_FDCWD, "{guest}", O_RDONLY) = 3<{guest}>\n'.encode(),
            ])
        self.finish_run_fingerprint(session, fingerprint, "0123456789abcdef")
        saved = c.save(self.layout, session, scrub=False)
        self.assertEqual(saved["recorded"], 1)
        self.assertTrue(kept.is_file())
        self.assertTrue(nested.is_file())
        guest.write_text('fn main() { print!("guest-v2"); }\n')
        stats = c.restore(self.layout, normalize=False)
        self.assertEqual(stats["invalidated"], 1)
        self.assertFalse(fingerprint.exists())
        self.assertFalse(kept.exists())

    def test_save_deletes_an_uncommitted_first_compile(self) -> None:
        self.commit_demo_package()
        target = self.layout.target
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        out = fingerprint.parent / "out"
        artifact = out / "libdemo.rlib"
        fingerprint.mkdir(parents=True)
        (fingerprint / "invoked.timestamp").write_text("1")
        (fingerprint / "output-bin-demo").write_text("failed")
        artifact.parent.mkdir(parents=True, exist_ok=True)
        artifact.write_text("stale")
        session = self.root / "session-uncommitted"
        c.begin(self.layout, session)
        line = (
            f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", "{out}", '
            f'"-C", "metadata=aaaaaaaaaaaaaaaa"], ["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR={self.workspace}"]) = 0\n'
        )
        self.write_trace(session, "uncommitted", line)
        stats = c.save(self.layout, session, scrub=False)
        self.assertEqual(stats["recorded"], 0)
        self.assertFalse(fingerprint.exists())
        self.assertFalse(artifact.exists())

    def test_cache_commands_do_not_import_pyyaml(self) -> None:
        self.commit_demo_package()
        repository = Path(__file__).resolve().parents[2]
        session = self.root / "session-no-yaml"
        command = [
            sys.executable, "-S", "-m", "tools.cargo_inputs", "--workspace", str(self.workspace),
            "--target", str(self.layout.target), "--session", str(session),
        ]
        for mode in ("begin", "restore", "save"):
            with self.subTest(mode=mode):
                result = subprocess.run(command + [mode], cwd=repository, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_an_unknown_file_in_an_uncommitted_fingerprint_fails(self) -> None:
        directory = self.layout.target / "debug/build/demo/0123456789abcdef/fingerprint"
        directory.mkdir(parents=True)
        (directory / "invoked.timestamp").write_text("1")
        (directory / "notes").write_bytes(b"")
        with self.assertRaisesRegex(c.InputError, "Unknown fingerprint entry"):
            c.inventory(self.layout)

    def test_save_rejects_a_missing_manifest_outside_the_workspace(self) -> None:
        self.commit_demo_package()
        secret = self.workspace / "secret.txt"
        secret.write_text("secret\n")
        target = self.layout.target
        compile_dir = target / "debug/build/demo/aaaaaaaaaaaaaaaa/fingerprint"
        self.write_fingerprint(compile_dir, "build-script-build-script-build", 1)
        fingerprint = target / "debug/build/demo/0123456789abcdef/fingerprint"
        fingerprint.mkdir(parents=True)
        stdout = fingerprint.parent / "run/stdout"
        stdout.parent.mkdir(parents=True)
        stdout.write_text("cargo:rerun-if-changed=build.rs\n")
        executable = compile_dir.parent / "out/build_script_build"
        out = fingerprint.parent / "out"
        missing = self.root / "outside-missing-dir"
        session = self.root / "session-missing-manifest"
        c.begin(self.layout, session)
        with (session / "trace-missing-manifest.jsonl").open("w") as journal:
            parser = Parser(self.workspace, target, journal, compiler=FIXTURE_COMPILER)
            parser.feed([
                (
                    f'1 execve("{executable}", ["{executable}"], '
                    f'["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR={missing}", "OUT_DIR={out}"]) = 0\n'
                ).encode(),
                f'1 openat(AT_FDCWD, "{secret}", O_RDONLY) = 3<{secret}>\n'.encode(),
            ])
        self.finish_run_fingerprint(session, fingerprint, "0123456789abcdef")
        with self.assertRaisesRegex(c.InputError, r"^A unit manifest is unreadable:"):
            c.save(self.layout, session, scrub=False)
        self.assertFalse((fingerprint / c.RECORD).is_file())

    def test_manifest_package_name_reads_toml_forms(self) -> None:
        cases = {
            "spaced_header": '[ package ]\nname = "demo"\nversion = "0.1.0"\n',
            "dotted_key": 'package.name = "demo"\npackage.version = "0.1.0"\n',
            "multiline_brackets": '[package]\ndescription = """\n[notes]\n"""\nname = "demo"\nversion = "0.1.0"\n',
        }
        for name, text in cases.items():
            with self.subTest(name=name):
                path = self.root / f"{name}.toml"
                path.write_text(text)
                self.assertEqual(c.manifest_package_name(path), "demo")

    def write_scoped_manifests(self, dependency_table: str = "dependencies",
                               declaration: str = "used.workspace = true") -> tuple[Path, str]:
        root = self.workspace / "Cargo.toml"
        root.write_text(
            '[package]\nname = "root"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\nroot-only = "1"\n'
            '[features]\ndefault = ["root-only"]\n'
            '[workspace]\nmembers = ["member"]\nresolver = "2"\n'
            '[workspace.package]\nauthors = ["alpha"]\n'
            '[workspace.lints.rust]\nunsafe_code = "deny"\n'
            '[workspace.dependencies]\n'
            'used = { version = "1", features = ["one"] }\n'
            'alias = { version = "2", features = ["two"] }\n'
            'unused = { version = "3", features = ["unused"] }\n'
            '[profile.release]\nopt-level = 3\n'
            '[target.\'cfg(unix)\'.dependencies]\nroot-target = "1"\n'
            '[target.\'cfg(unix)\'.custom]\nflag = "keep"\n'
        )
        member = self.workspace / "member"
        member.mkdir(exist_ok=True)
        (member / "Cargo.toml").write_text(
            '[package]\nname = "member"\nversion = "0.1.0"\nedition = "2021"\n'
            f'[{dependency_table}]\n{declaration}\n'
        )
        return root, member

    def test_scoped_manifest_ignores_only_root_package_dependency_inputs(self) -> None:
        root, member = self.write_scoped_manifests()
        original = root.read_text()
        digest = c.scoped_manifest_digest(self.layout, member, {})
        self.assertIsNotNone(digest)
        for label, old, new in (
            ("comment", '[package]\n', '# comment\n[package]\n'),
            ("normal", 'root-only = "1"', 'root-only = "2"'),
            ("features", 'default = ["root-only"]', 'default = []'),
            ("unused-central", 'unused = { version = "3", features = ["unused"] }',
             'unused = { version = "4", features = ["other"] }'),
            ("target", 'root-target = "1"', 'root-target = "2"'),
        ):
            with self.subTest(unchanged=label):
                root.write_text(original.replace(old, new))
                self.assertEqual(c.scoped_manifest_digest(self.layout, member, {}), digest)
        for label, old, new in (
            ("inherited-version", 'used = { version = "1", features = ["one"] }',
             'used = { version = "2", features = ["one"] }'),
            ("inherited-features", 'used = { version = "1", features = ["one"] }',
             'used = { version = "1", features = ["changed"] }'),
            ("authors", 'authors = ["alpha"]', 'authors = ["bravo"]'),
            ("lints", 'unsafe_code = "deny"', 'unsafe_code = "warn"'),
            ("profile", 'opt-level = 3', 'opt-level = 2'),
            ("unknown-target-content", 'flag = "keep"', 'flag = "changed"'),
        ):
            with self.subTest(changed=label):
                root.write_text(original.replace(old, new))
                self.assertNotEqual(c.scoped_manifest_digest(self.layout, member, {}), digest)
        root.write_text(original.replace(
            'used = { version = "1", features = ["one"] }',
            'used.version = "1"\nused.features = ["one"]',
        ))
        self.assertEqual(c.scoped_manifest_digest(self.layout, member, {}), digest)

    def test_inherited_dependencies_cover_normal_build_dev_target_and_legacy_tables(self) -> None:
        for table in ("dependencies", "build-dependencies", "dev-dependencies",
                      "build_dependencies", "dev_dependencies", "target.'cfg(windows)'.dependencies"):
            with self.subTest(table=table):
                root, member = self.write_scoped_manifests(
                    table, 'alias = { workspace = true, optional = true }'
                )
                original = root.read_text()
                digest = c.scoped_manifest_digest(self.layout, member, {})
                self.assertIsNotNone(digest)
                root.write_text(original.replace('alias = { version = "2", features = ["two"] }',
                                                 'alias = { version = "3", features = ["two"] }'))
                self.assertNotEqual(c.scoped_manifest_digest(self.layout, member, {}), digest)
                root.write_text(original.replace('alias = { version = "2", features = ["two"] }\n', ''))
                self.assertIsNone(c.scoped_manifest_digest(self.layout, member, {}))

    def test_manifest_projection_uses_deterministic_typed_encoding(self) -> None:
        self.assertNotEqual(c.encode_toml(1), c.encode_toml("1"))
        self.assertNotEqual(c.encode_toml(True), c.encode_toml(1))
        self.assertNotEqual(c.encode_toml([1, 2]), c.encode_toml([2, 1]))
        self.assertNotEqual(c.encode_toml({"a": 1, "b": 2}), c.encode_toml({"b": 2, "a": 1}))
        self.assertEqual(c.encode_toml({"a": [True, "x"]}), c.encode_toml({"a": [True, "x"]}))
        with self.assertRaises(c.InputError):
            c.encode_toml(1.5)

    def test_unsupported_manifest_shapes_and_other_workspaces_fail_closed(self) -> None:
        root, member = self.write_scoped_manifests()
        original = root.read_text()
        for text in (
            original + '[workspace.metadata]\nratio = 1.5\n',
            original + '[workspace.metadata]\ndate = 2026-12-21\n',
            original.replace('[package]\n', 'target = "invalid"\n[package]\n').split('[target.')[0],
        ):
            with self.subTest(root=text[-40:]):
                root.write_text(text)
                self.assertIsNone(c.scoped_manifest_digest(self.layout, member, {}))
        root.write_text(original)
        manifest = member / "Cargo.toml"
        package = manifest.read_text()
        manifest.write_text(package.replace('[package]\n', 'target = "invalid"\n[package]\n'))
        self.assertIsNone(c.scoped_manifest_digest(self.layout, member, {}))
        manifest.write_text(package + '[workspace]\n')
        self.assertFalse(c.root_manifest_applicability(self.layout, member, {}))
        manifest.write_text(package.replace('[package]\n', '[package]\nworkspace = "../other"\n'))
        self.assertFalse(c.root_manifest_applicability(self.layout, member, {}))
        manifest.write_text(package.replace('[package]\n', '[package]\nworkspace = 1\n'))
        self.assertIsNone(c.root_manifest_applicability(self.layout, member, {}))

    def test_make_record_distinguishes_scoped_raw_outside_and_linked_manifests(self) -> None:
        root, member = self.write_scoped_manifests()
        (member / "build.rs").write_text("fn main() {}\n")
        (self.workspace / "build.rs").write_text("fn main() {}\n")
        nested = self.workspace / "nested"
        nested.mkdir()
        (nested / "Cargo.toml").write_text(
            '[package]\nname = "nested"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
        )
        (nested / "build.rs").write_text("fn main() {}\n")
        external = self.root / "external"
        external.mkdir()
        (external / "Cargo.toml").write_text(
            '[package]\nname = "external"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (external / "build.rs").write_text("fn main() {}\n")
        config = self.workspace / ".cargo/config.toml"
        config.parent.mkdir()
        config.write_text('[build]\njobs = 1\n')
        cache = {}
        counter = 0

        def run_record(package: Path):
            nonlocal counter
            counter += 1
            directory = self.layout.target / f"debug/build/demo/{counter:016x}/fingerprint"
            stem = "run-build-script-build-script-build"
            self.write_fingerprint(directory, stem, counter)
            output = directory.parent / "run/stdout"
            output.parent.mkdir(parents=True)
            output.write_text("cargo:rerun-if-changed=build.rs\n")
            unit = c.read_unit(self.layout, directory)
            return unit, c.make_record(self.layout, unit, {"package": str(package)}, manifest_cache=cache)

        member_unit, scoped = run_record(member)
        self.assertEqual(scoped["manifest"]["kind"], "scoped")
        self.assertNotIn("workspace:Cargo.toml", scoped["files"])
        self.assertIn("workspace:.cargo/config.toml", scoped["files"])
        self.assertTrue(c.inputs_match(self.layout, scoped, manifest_cache={}))
        root.write_text(root.read_text() + '# harmless comment\n')
        self.assertTrue(c.inputs_match(self.layout, scoped, manifest_cache={}))
        config.write_text(config.read_text() + '# raw configuration comment\n')
        self.assertFalse(c.inputs_match(self.layout, scoped, manifest_cache={}))
        self.assertIn("file:workspace:.cargo/config.toml", c.input_rejections(self.layout, scoped))
        config.write_text('[build]\njobs = 1\n')
        root.rename(self.workspace / "missing-Cargo.toml")
        self.assertFalse(c.inputs_match(self.layout, scoped, manifest_cache={}))
        (self.workspace / "missing-Cargo.toml").rename(root)
        root.write_text(root.read_text().replace('authors = ["alpha"]', 'authors = ["bravo"]'))
        self.assertFalse(c.inputs_match(self.layout, scoped, manifest_cache={}))
        self.assertIn("workspace-manifest", c.input_rejections(self.layout, scoped))

        _root_unit, root_record = run_record(self.workspace)
        self.assertEqual(root_record["manifest"], {"kind": "full"})
        self.assertIn("workspace:Cargo.toml", root_record["files"])
        _nested_unit, nested_record = run_record(nested)
        self.assertEqual(nested_record["manifest"], {"kind": "outside"})
        _external_unit, external_record = run_record(external)
        self.assertEqual(external_record["manifest"], {"kind": "outside"})

        compile_dir = self.layout.target / "debug/build/demo/ffffffffffffffff/fingerprint"
        stem = "lib-member"
        self.write_fingerprint(compile_dir, stem, 8)
        (compile_dir / f"dep-{stem}").write_bytes(bytes.fromhex("01000000ff010000000000000000"))
        dep_info = self.root / "reader.d"
        dep_info.write_text(f"out: {root}\n")
        compile_unit = c.read_unit(self.layout, compile_dir)
        reader = c.make_record(self.layout, compile_unit, {
            "package": str(member), "dep_info": str(dep_info), "cwd": str(member),
        })
        self.assertEqual(reader["manifest"], {"kind": "full"})
        root.write_text(root.read_text() + '# raw reader sees this comment\n')
        self.assertFalse(c.inputs_match(self.layout, reader))
        self.assertIn("file:workspace:Cargo.toml", c.input_rejections(self.layout, reader))

        root.write_text(root.read_text() + '[workspace.metadata]\nratio = 1.5\n')
        cache.clear()
        _unsupported_unit, unsupported = run_record(member)
        self.assertEqual(unsupported["manifest"], {"kind": "full"})
        self.assertIn("workspace:Cargo.toml", unsupported["files"])

        broken = dict(scoped)
        broken["manifest"] = {"kind": "full"}
        c.atomic_json(member_unit.directory / c.RECORD, {"data": broken, "sha256": c.record_signature(broken)})
        with self.assertRaisesRegex(c.InputError, "inconsistent workspace manifest"):
            c.load_record(member_unit, self.layout)

        real_root = self.workspace / "real-Cargo.toml"
        root.rename(real_root)
        root.symlink_to(real_root.name)
        _linked_unit, linked = run_record(member)
        self.assertEqual(linked["manifest"], {"kind": "full"})
        self.assertEqual(linked["files"]["workspace:Cargo.toml"]["link"], real_root.name)

    def test_trace_rejects_a_profile_that_is_the_target_root(self) -> None:
        target = self.layout.target
        (target / "build/demo/fedcba9876543210/fingerprint").mkdir(parents=True)
        self.assert_trace_layout_error(
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "demo", "--out-dir", '
                f'"{target / "build/demo/fedcba9876543210/out"}", "-C", "metadata=fedcba9876543210"], '
                '["CARGO_PKG_NAME=demo", "CARGO_MANIFEST_DIR=/src/demo"]) = 0\n'
            ),
            "Unknown rustc unit layout",
        )

    def test_a_nested_rustc_without_an_outer_unit_fails_closed(self) -> None:
        target = self.layout.target
        out = target / "debug/build/demo/0123456789abcdef/out"
        nested_out = out / "guest-target/debug/build/guest/aaaaaaaaaaaaaaaa/out"
        nested_out.mkdir(parents=True)
        self.assert_trace_layout_error(
            (
                f'1 execve("/usr/bin/rustc", ["rustc", "--crate-name", "guest", "--out-dir", "{nested_out}", '
                '"-C", "extra-filename=-aaaaaaaaaaaaaaaa", "-C", "metadata=aaaaaaaaaaaaaaaa"], '
                '["CARGO_PKG_NAME=guest", "CARGO_MANIFEST_DIR=/src/guest"]) = 0\n'
            ),
            "A nested build has no outer unit",
        )

    def write_rejected_trace(self, session: Path, name: str, line: str, reason: str) -> None:
        with (session / f"trace-{name}.jsonl").open("w") as journal:
            parser = Parser(self.workspace, self.layout.target, journal, compiler=FIXTURE_COMPILER)
            parser.feed([line.encode()])
        with (session / f"trace-{name}.jsonl").open() as journal:
            events = [json.loads(item) for item in journal]
        self.assertGreater(events[-1]["errors"], 0)
        self.assertFalse(any(event["event"] == "unit" for event in events))
        self.assertIn(reason, next(event["reason"] for event in events if event["event"] == "trace-error"))


if __name__ == "__main__":
    unittest.main()
