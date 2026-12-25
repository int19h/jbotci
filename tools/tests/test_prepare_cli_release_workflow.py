"""File-text regressions; workflow gates enforce runtime and static behavior."""

from __future__ import annotations

import re
import stat
import unittest
from pathlib import Path

from tools.release_compiler import toolchain_channel
from tools.workflow_pins import PinError, exactly_one, job_env_values, mapping_values


REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
PREPARE_WORKFLOW = (
    REPOSITORY_ROOT / ".github" / "workflows" / "prepare-cli-release.yml"
)
TEST_WORKFLOW = REPOSITORY_ROOT / ".github" / "workflows" / "test.yml"
RELEASE_DRAFT_SCRIPT = (
    REPOSITORY_ROOT / ".github" / "scripts" / "prepare_release_draft.sh"
)
CARGO_COMMAND = (
    'RUSTFLAGS="-C target-feature=-crt-static" cargo rustc --release --locked '
    "-p jbotci --bin jbotci -- -C target-feature=+crt-static"
)
COMBINED_TEST_COMMAND = (
    "python3 -m unittest tools.tests.test_ci_workflow_split "
    "tools.tests.test_vendored_locks "
    "tools.tests.test_process_tables "
    "tools.tests.test_cargo_cache tools.tests.test_cargo_cache_units tools.tests.test_cargo_cache_identity "
    "tools.tests.test_cli_release "
    "tools.tests.test_release_compiler "
    "tools.tests.test_prepare_cli_release_workflow "
    "tools.tests.test_release_draft_script -v"
)


class PrepareCliReleaseWorkflowTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.workflow = PREPARE_WORKFLOW.read_text(encoding="utf-8")
        cls.test_workflow = TEST_WORKFLOW.read_text(encoding="utf-8")
        cls.release_draft_script = RELEASE_DRAFT_SCRIPT.read_text(encoding="utf-8")
        cls.linux_job = cls.workflow.split("  build-linux:\n", 1)[1].split(
            "  build-macos:\n", 1
        )[0]
        cls.build_step = cls.linux_job.split(
            "      - name: Build in pinned native Alpine toolchain\n", 1
        )[1].split("      - name: Reject dynamically linked ELF output\n", 1)[0]

    def test_release_targets_use_one_pinned_rust_version(self) -> None:
        version = toolchain_channel(
            (REPOSITORY_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
        )
        pattern = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+")
        jobs = job_env_values(self.workflow, "RUSTUP_TOOLCHAIN")
        self.assertEqual(
            [(name, value) for name, value in jobs],
            [("build-macos", version), ("build-windows", version)],
        )
        self.assertEqual(mapping_values(self.workflow, "RUSTUP_TOOLCHAIN"), [version, version])
        for name, next_job in (("build-macos", "build-windows"), ("build-windows", "package")):
            job = self.workflow.split(f"  {name}:\n", 1)[1].split(f"  {next_job}:\n", 1)[0]
            self.assertEqual(exactly_one(job, "RUSTUP_TOOLCHAIN", pattern), version)
        self.assertEqual(self.workflow.count(f"--env RUSTUP_TOOLCHAIN={version}"), 1)
        gate = "tools.release_compiler gate --file rust-toolchain.toml"
        self.assertEqual(self.workflow.count(gate), 3)
        linux_gate = (
            "python3 -m tools.release_compiler gate --file rust-toolchain.toml "
            '--host "${EXPECTED_RUST_HOST}"'
        )
        self.assertEqual(self.build_step.count(linux_gate), 1)
        self.assertLess(self.build_step.index("                python3 \\\n"), self.build_step.index(gate))
        self.assertLess(self.build_step.index(gate), self.build_step.index('test "$(g++ -dumpmachine)"'))
        self.assertLess(self.build_step.index(gate), self.build_step.index(CARGO_COMMAND))
        self.assertEqual(self.workflow.count("tools.release_compiler expect-version"), 2)
        self.assertEqual(self.workflow.count("rustc -vV"), 0)
        self.assertEqual(self.workflow.count("rustc --version"), 0)
        self.assertNotIn("sed ", self.workflow)
        self.assertIn("      RUST_BUILD_IMAGE: rust:1.100.0-alpine3.24\n", self.linux_job)
        self.assertIn('"${RUST_BUILD_IMAGE}"', self.build_step)
        self.assertNotIn("1.96.0", self.workflow)
        windows = self.workflow.split("  build-windows:\n", 1)[1].split("  package:\n", 1)[0]
        self.assertNotIn("shell: bash", windows)
        build = windows.split("      - name: Build jbotci\n", 1)[1].split("      - name:", 1)[0]
        self.assertIn("shell: pwsh", build)
        self.assertIn("python -m tools.release_compiler gate --file rust-toolchain.toml", build)
        cargo_at = build.index("cargo build --release --locked -p jbotci")
        self.assertIn("$LASTEXITCODE", build[cargo_at:])

    def test_a_step_toolchain_override_fails_the_any_depth_pin(self) -> None:
        version = toolchain_channel(
            (REPOSITORY_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
        )
        pattern = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+")
        job = self.workflow.split("  build-macos:\n", 1)[1].split("  build-windows:\n", 1)[0]
        self.assertEqual(exactly_one(job, "RUSTUP_TOOLCHAIN", pattern), version)
        overridden = job.replace(
            "      - name: Build jbotci\n",
            '      - name: Build jbotci\n        env: {RUSTUP_TOOLCHAIN: "1.99.0"}\n',
            1,
        )
        with self.assertRaises(PinError):
            exactly_one(overridden, "RUSTUP_TOOLCHAIN", pattern)
        document = "jobs:\n  build-macos:\n" + job
        overridden_document = "jobs:\n  build-macos:\n" + overridden
        self.assertEqual(job_env_values(document, "RUSTUP_TOOLCHAIN"), [("build-macos", version)])
        self.assertEqual(
            job_env_values(overridden_document, "RUSTUP_TOOLCHAIN"),
            [("build-macos", version)],
        )
        self.assertEqual(
            mapping_values(overridden_document, "RUSTUP_TOOLCHAIN"),
            [version, "1.99.0"],
        )

    def test_macos_and_windows_install_and_assert_the_pinned_compiler(self) -> None:
        jobs = [("build-macos", "build-windows"), ("build-windows", "package")]
        for name, next_job in jobs:
            with self.subTest(job=name):
                job = self.workflow.split(f"  {name}:\n", 1)[1].split(
                    f"  {next_job}:\n", 1
                )[0]
                self.assertIn("      RUSTUP_TOOLCHAIN: 1.100.0\n", job)
                install = job.index("      - name: Install pinned Rust toolchain\n")
                build = job.index("      - name: Build jbotci\n")
                self.assertLess(install, build)
                step = job[install:build]
                self.assertIn("rustup toolchain install", step)
                self.assertIn("RUSTUP_TOOLCHAIN", step)
                self.assertIn("--profile minimal", step)
                self.assertIn("tools.release_compiler expect-version", step)
                self.assertIn('--expect "rustc 1.100.0 (0ef1bc386 2026-11-09)"', step)
                self.assertNotIn("rustc --version", step)

    def test_matrix_declares_both_native_alpine_bindgen_targets(self) -> None:
        self.assertIn(
            "            target: x86_64-unknown-linux-musl\n"
            "            bindgen_target: x86_64-alpine-linux-musl\n",
            self.linux_job,
        )
        self.assertIn(
            "            target: aarch64-unknown-linux-musl\n"
            "            bindgen_target: aarch64-alpine-linux-musl\n",
            self.linux_job,
        )
        self.assertEqual(self.linux_job.count("            bindgen_target:"), 2)

    def test_bindgen_target_is_passed_explicitly_into_the_container(self) -> None:
        self.assertEqual(
            self.build_step.count(
                '--env EXPECTED_BINDGEN_TARGET="${{ matrix.bindgen_target }}"'
            ),
            1,
        )

    def test_compiler_and_header_probes_precede_the_bindgen_override(self) -> None:
        apk_end = self.build_step.index("                zstd-dev\n")
        compiler_probe = self.build_step.index(
            'test "$(g++ -dumpmachine)" = "${EXPECTED_BINDGEN_TARGET}"'
        )
        header_probe = self.build_step.index(
            'printf "%s\\n" "#include <bits/c++config.h>" | clang++'
        )
        rust_target = self.build_step.index(
            '--target="${EXPECTED_RUST_HOST}"', header_probe
        )
        bindgen_target = self.build_step.index(
            '--target="${EXPECTED_BINDGEN_TARGET}"', rust_target
        )
        language = self.build_step.index("-x c++", bindgen_target)
        syntax_only = self.build_step.index("-fsyntax-only", bindgen_target)
        probe_end = self.build_step.index("                -\n", syntax_only)
        bindgen_override = self.build_step.index(
            'export BINDGEN_EXTRA_CLANG_ARGS="--target=${EXPECTED_BINDGEN_TARGET}"'
        )
        cargo_command = self.build_step.index(CARGO_COMMAND)
        probe_targets = [
            line.strip().removesuffix(" \\")
            for line in self.build_step[header_probe:probe_end].splitlines()
            if line.strip().startswith("--target=")
        ]

        self.assertLess(
            apk_end,
            compiler_probe,
            "g++ must not be queried until build-base has been installed",
        )
        self.assertLess(compiler_probe, header_probe)
        self.assertLess(header_probe, rust_target)
        self.assertLess(rust_target, bindgen_target)
        self.assertLess(bindgen_target, language)
        self.assertLess(language, syntax_only)
        self.assertLess(syntax_only, bindgen_override)
        self.assertLess(bindgen_override, cargo_command)
        self.assertEqual(
            probe_targets,
            [
                '--target="${EXPECTED_RUST_HOST}"',
                '--target="${EXPECTED_BINDGEN_TARGET}"',
            ],
        )

    def test_split_crt_flags_wrap_one_exact_native_cargo_invocation(self) -> None:
        cargo_commands = [
            line.strip()
            for line in self.build_step.splitlines()
            if line.strip().startswith(("cargo ", "RUSTFLAGS="))
        ]
        self.assertEqual(cargo_commands, [CARGO_COMMAND])
        self.assertNotIn("--target", cargo_commands[0])
        self.assertNotIn("CARGO_BUILD_TARGET", self.build_step)
        self.assertLess(
            self.build_step.index("target-feature=-crt-static"),
            self.build_step.index("target-feature=+crt-static"),
        )

    def test_linux_consumers_keep_the_native_target_release_path(self) -> None:
        self.assertEqual(
            self.build_step.count('build_root="${RUNNER_TEMP}/linux-build"'), 1
        )
        self.assertEqual(
            self.build_step.count("--env CARGO_TARGET_DIR=/out/target"), 1
        )
        self.assertEqual(
            self.build_step.count('--volume "${build_root}:/out"'), 1
        )
        self.assertEqual(self.linux_job.count("target/release/jbotci"), 3)
        self.assertIn(
            'test -x "${build_root}/target/release/jbotci"', self.linux_job
        )
        self.assertEqual(
            self.linux_job.count(
                'binary="${RUNNER_TEMP}/linux-build/target/release/jbotci"'
            ),
            2,
        )

    def test_normal_ci_runs_this_module_with_the_release_tool_tests(self) -> None:
        self.assertEqual(self.test_workflow.count(COMBINED_TEST_COMMAND), 1)

    def test_draft_state_machine_is_an_executable_repository_script(self) -> None:
        mode = stat.S_IMODE(RELEASE_DRAFT_SCRIPT.stat().st_mode)
        self.assertEqual(mode, 0o755)
        self.assertTrue(self.release_draft_script.startswith("#!/usr/bin/env bash\n"))
        self.assertIn("set -euo pipefail", self.release_draft_script)

    def test_workflow_draft_step_is_only_explicit_script_wiring(self) -> None:
        draft_step = self.workflow.split(
            "      - name: Create or safely resume the exact draft\n", 1
        )[1]
        expected_invocation = (
            '          .github/scripts/prepare_release_draft.sh \\\n'
            '            --repository "${GITHUB_REPOSITORY}" \\\n'
            '            --sha "${RELEASE_SHA}" \\\n'
            '            --tag "${RELEASE_TAG}" \\\n'
            '            --version "${RELEASE_VERSION}" \\\n'
            '            --release-dir "${RUNNER_TEMP}/release" \\\n'
            '            --state-dir "${RUNNER_TEMP}/release-state" \\\n'
            '            --summary "${GITHUB_STEP_SUMMARY}"\n'
        )
        self.assertEqual(draft_step.count(expected_invocation), 1)
        self.assertNotIn("gh api", draft_step)
        self.assertNotIn("gh release", draft_step)

    def test_script_uses_validated_raw_write_responses_and_release_ids(self) -> None:
        script = self.release_draft_script
        self.assertNotIn("gh release", script)
        self.assertNotIn("--method PATCH", script)
        self.assertIn('"repos/${repository}/git/refs"', script)
        self.assertIn('"repos/${repository}/releases"', script)
        self.assertIn(
            '"https://uploads.github.com/repos/${repository}/releases/'
            '${release_id}/assets?name=${encoded_asset_name}"',
            script,
        )
        self.assertIn(
            '"repos/${repository}/releases/assets/${asset_id}"', script
        )
        self.assertIn("created-tag.json", script)
        self.assertIn("created-release.json", script)
        self.assertIn("(.assets | length == 0)", script)

    def test_script_keeps_full_pagination_and_explicit_state_outputs(self) -> None:
        script = self.release_draft_script
        self.assertEqual(script.count("gh api --paginate --slurp"), 3)
        self.assertNotIn("$(select_release)", script)
        self.assertNotIn("$(verify_tag", script)


if __name__ == "__main__":
    unittest.main()
