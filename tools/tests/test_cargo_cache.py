"""Keep every retained Cargo unit tied to its own input content."""

from __future__ import annotations

from enum import Enum
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import json
import unittest
from unittest.mock import patch
from uuid import uuid4


from tools import cargo_inputs
from tools.cargo_inputs_trace import shared_rustup_home

ROOT = Path(__file__).resolve().parents[2]

COAUTHOR = "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"


class Version(Enum):
    A = "version-A"
    B = "version-B"


@unittest.skipUnless(sys.platform == "linux", "The CI Cargo cache runs on Linux.")
class CargoCacheTests(unittest.TestCase):
    watch_native_tree = True
    def setUp(self) -> None:
        target = os.environ.get("CARGO_TARGET_DIR")
        self.assertTrue(target, "Set CARGO_TARGET_DIR before this test.")
        self.target = Path(target).resolve()
        cases = self.target / "tests" / "cargo-cache"
        cases.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(prefix="cargo-inputs-", dir=os.environ.get("TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.case = Path(temporary.name)
        self.repo = self.case / "source"
        self.repo.mkdir()
        identity = uuid4().hex
        # An owned profile isolates snapshots without another Cargo target directory.
        self.profile = f"cache-{identity}"
        self.profile_dir = self.target / self.profile
        self.assertFalse(self.profile_dir.exists())
        self.addCleanup(shutil.rmtree, self.profile_dir, ignore_errors=True)
        global_config = self.case / "gitconfig"
        global_config.write_text("", encoding="utf-8")
        # CI has the pinned home. A local run uses the rustup home on this machine.
        pinned_home = shared_rustup_home()
        if Path(pinned_home).is_dir():
            rustup_home = pinned_home
        else:
            rustup_home = os.environ.get("RUSTUP_HOME") or str(Path.home() / ".rustup")
        self.assertTrue(Path(rustup_home).is_dir(), rustup_home)
        self.env = dict(
            os.environ,
            CARGO_TARGET_DIR=str(self.target),
            CARGO_BUILD_JOBS="8",
            GIT_CONFIG_GLOBAL=str(global_config),
            GIT_CONFIG_NOSYSTEM="1",
            RUSTUP_HOME=rustup_home,
        )
        # The trace reads the workspace pin. The fixture uses the project file.
        # An ambient toolchain override must not select a different compiler.
        self.env.pop("RUSTUP_TOOLCHAIN", None)
        (self.repo / "rust-toolchain.toml").write_text(
            (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"), encoding="utf-8",
        )
        self._run(["git", "init", "--initial-branch=main", "--object-format=sha1"])
        self._run(["git", "config", "user.name", "Cache regression"])
        self._run(["git", "config", "user.email", "cache-regression@example.invalid"])
        (self.repo / "src").mkdir()
        (self.repo / "Cargo.toml").write_text(
            '[package]\nname = "cache-audit"\nversion = "0.1.0"\nedition = "2021"\n'
            f'\n[workspace]\n\n[profile.{self.profile}]\ninherits = "dev"\n',
            encoding="utf-8",
        )
        self._write_source(Version.A)
        self._run(["cargo", "generate-lockfile", "--offline"])
        self.states: list[Path] = []
        self.layout = cargo_inputs.Layout(self.repo, self.target, (self.profile_dir,))
        self.last_detection: dict[str, bool] = {}

    def _run(self, arguments: list[str]) -> subprocess.CompletedProcess[str]:
        result = subprocess.run(
            arguments,
            cwd=self.repo,
            env=self.env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(
            result.returncode, 0, f"{arguments!r}\n{result.stdout}\n{result.stderr}"
        )
        return result

    def _write_source(self, version: Version) -> None:
        (self.repo / "src/main.rs").write_text(
            f'fn main() {{ println!("{version.value}"); }}\n', encoding="utf-8"
        )

    def _commit(self, version: Version) -> str:
        self._write_source(version)
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", f"Build {version.value} for #951", "-m", COAUTHOR])
        commit = self._run(["git", "rev-parse", "HEAD"]).stdout.strip()
        return commit

    def _build(self, *selection: str, subcommand: str = "build") -> str:
        state = self.case / f"state-{len(self.states)}"
        self.states.append(state)
        cargo_inputs.begin(self.layout, state)
        cargo_inputs.restore(self.layout)
        result = self._trace_build(state, subcommand, *selection)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        marker = json.loads((state / "session.json").read_text())["marker_ns"]
        self.last_detection = {key: unit.built_after(marker) for key, unit in cargo_inputs.inventory(self.layout).items()}
        cargo_inputs.save(self.layout, state, scrub=False)
        return result.stdout + result.stderr

    def _trace_build(self, state: Path, subcommand: str, *selection: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, "-m", "tools.cargo_inputs", "--workspace", str(self.repo),
             "--target", str(self.target), "--session", str(state), "trace", "--",
             "cargo", subcommand, "--offline", "--verbose", "--profile", self.profile, "-j", "8", *selection],
            cwd=self.repo, env=dict(self.env, PYTHONPATH=str(ROOT)), capture_output=True, text=True,
        )

    def _binary(self) -> str:
        return self._run([str(self.profile_dir / "cache-audit")]).stdout.strip()

    def _snapshot(self) -> Path:
        destination = self.case / "saved-target"
        shutil.copytree(self.profile_dir, destination)
        return destination

    def _restore(self, snapshot: Path) -> None:
        shutil.rmtree(self.profile_dir)
        shutil.copytree(snapshot, self.profile_dir)

    def test_failed_run_keeps_the_last_successful_target(self) -> None:
        commit_a = self._commit(Version.A)
        self._build()
        self.assertEqual(self._binary(), Version.A.value)
        saved = self._snapshot()

        self._commit(Version.B)
        self._build()
        self.assertEqual(self._binary(), Version.B.value)
        # A later job failure prevents replacement of the saved cache.
        self._restore(saved)
        self._run(["git", "checkout", "--detach", commit_a])
        build = self._build()

        self.assertIn('println!("version-A")', (self.repo / "src/main.rs").read_text())
        self.assertIn("Fresh cache-audit", build)
        self.assertEqual(self._binary(), Version.A.value)

    def test_failed_rebuild_leaves_an_uncommitted_fingerprint(self) -> None:
        other = self.repo / "src/bin/other.rs"
        other.parent.mkdir()
        other.write_text("fn main() {}\n")
        self._commit(Version.A)
        self._build()
        by_stem = {unit.stem: unit for unit in cargo_inputs.inventory(self.layout).values()}
        broken = by_stem["bin-cache-audit"]
        fresh = by_stem["bin-other"]
        self.assertTrue((broken.directory / cargo_inputs.RECORD).is_file())

        (self.repo / "src/main.rs").write_text('compile_error!("rebuild failed");\n')
        state = self.case / "failed-rebuild"
        cargo_inputs.begin(self.layout, state)
        result = self._trace_build(state, "build", "--bin", "cache-audit")
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("rebuild failed", result.stderr)
        self.assertEqual((broken.directory / broken.stem).read_bytes(), b"")
        self.assertTrue((broken.directory / f"{broken.stem}.json").is_file())
        self.assertEqual(set(cargo_inputs.inventory(self.layout)), {fresh.key})
        descriptors, _, _ = cargo_inputs.journals(state)
        self.assertEqual(set(descriptors), {broken.key})

        snapshot = self._snapshot()
        for operation in ("save", "restore"):
            with self.subTest(operation=operation):
                self._restore(snapshot)
                if operation == "save":
                    stats = cargo_inputs.save(self.layout, state)
                else:
                    stats = cargo_inputs.restore(self.layout, normalize=False)
                self.assertEqual(stats["retained"], 1)
                self.assertFalse(broken.directory.parent.exists())
                self.assertTrue((fresh.directory / cargo_inputs.RECORD).is_file())

    def test_cargo_recreates_example_copies_after_cache_cleanup(self) -> None:
        example = self.repo / "examples/demo.rs"
        example.parent.mkdir()
        example.write_text("fn main() {}\n")
        self._commit(Version.A)
        state = self.case / "example"
        cargo_inputs.begin(self.layout, state)
        result = self._trace_build(state, "build", "--example", "demo")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        copy = self.profile_dir / "examples/demo"
        self.assertTrue(copy.is_file())

        stats = cargo_inputs.save(self.layout, state)
        self.assertEqual(stats["retained"], 1)
        self.assertFalse(copy.exists())
        stats = cargo_inputs.restore(self.layout, normalize=False)
        self.assertEqual(stats["retained"], 1)

        result = self._run(["cargo", "build", "--offline", "--verbose", "--profile", self.profile, "--example", "demo"])
        self.assertIn("Fresh cache-audit", result.stderr)
        self.assertTrue(copy.is_file())

    def test_three_successful_builds_keep_the_selected_feature_current(self) -> None:
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(manifest.read_text() + "\n[features]\nextra = []\n")
        (self.repo / "build-mode").write_text("extra\n")
        self._commit(Version.A)
        self._build("--features", "extra")
        self.assertEqual(self._binary(), Version.A.value)
        (self.repo / "build-mode").write_text("default\n")
        self._commit(Version.B)
        self._build()
        self.assertEqual(self._binary(), Version.B.value)
        (self.repo / "build-mode").write_text("extra\n")
        self._commit(Version.B)
        self._run(["git", "checkout-index", "--all", "--force"])
        self._build("--features", "extra")
        self.assertEqual(self._binary(), Version.B.value)

    def test_successful_library_build_does_not_refresh_retained_binary(self) -> None:
        (self.repo / "src/lib.rs").write_text("pub fn version() -> &'static str { \"library\" }\n")
        (self.repo / "build-mode").write_text("binary\n")
        self._commit(Version.A)
        self._build("--bin", "cache-audit")
        self.assertEqual(self._binary(), Version.A.value)
        (self.repo / "build-mode").write_text("library\n")
        self._commit(Version.B)
        self._build("--lib")
        (self.repo / "build-mode").write_text("binary\n")
        self._commit(Version.B)
        self._run(["git", "checkout-index", "--all", "--force"])
        self._build("--bin", "cache-audit")
        self.assertEqual(self._binary(), Version.B.value)

    def test_default_features_revert_with_current_source(self) -> None:
        manifest = self.repo / "Cargo.toml"
        base = manifest.read_text()
        manifest.write_text(base + '\n[features]\ndefault = ["extra"]\nextra = []\n')
        self._commit(Version.A)
        self._build()
        self.assertEqual(self._binary(), Version.A.value)

        manifest.write_text(base + '\n[features]\ndefault = []\nextra = []\n')
        self._commit(Version.B)
        self._build()
        self.assertEqual(self._binary(), Version.B.value)

        manifest.write_text(base + '\n[features]\ndefault = ["extra"]\nextra = []\n')
        self._commit(Version.B)
        self._run(["git", "checkout-index", "--all", "--force"])
        self._build()
        self.assertEqual(self._binary(), Version.B.value)

    def test_path_dependency_source_is_not_fixed_by_the_lockfile(self) -> None:
        dependency = self.repo / "vendor/local-dependency"
        (dependency / "src").mkdir(parents=True)
        (dependency / "Cargo.toml").write_text(
            '[package]\nname = "local-dependency"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        source = dependency / "src/lib.rs"
        source.write_text("pub fn version() -> &'static str { \"version-A\" }\n")
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(manifest.read_text() +
            '\n[dependencies]\nlocal-dependency = { path = "vendor/local-dependency" }\n')
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text(
            'fn main() { println!("{}", local_dependency::version()); }\n')
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Use path dependency for #951", "-m", COAUTHOR])
        self._build()
        lockfile = (self.repo / "Cargo.lock").read_bytes()
        self.assertEqual(self._binary(), Version.A.value)
        source.write_text("pub fn version() -> &'static str { \"version-B\" }\n")
        self._run(["git", "commit", "-am", "Change path input for #951", "-m", COAUTHOR])
        self._build()
        self.assertEqual(self._binary(), Version.B.value)
        self.assertEqual((self.repo / "Cargo.lock").read_bytes(), lockfile)

    def test_unselected_consumer_keeps_its_original_dependency_record(self) -> None:
        library = self.repo / "src/lib.rs"
        library.write_text("pub fn version() -> &'static str { \"version-A\" }\n")
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text('fn main() { println!("{}", cache_audit::version()); }\n')
        self._run(["git", "commit", "-am", "Use the library for #951", "-m", COAUTHOR])
        self._build("--bin", "cache-audit")
        self.assertEqual(self._binary(), Version.A.value)
        library.write_text("pub fn version() -> &'static str { \"version-B\" }\n")
        self._run(["git", "commit", "-am", "Edit the library for #951", "-m", COAUTHOR])
        self._build("--lib")
        self._build("--bin", "cache-audit")
        self.assertEqual(self._binary(), Version.B.value)

    def test_build_script_regenerates_output_from_changed_input(self) -> None:
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(manifest.read_text() + "\n[features]\nextra = []\n")
        (self.repo / "build-mode").write_text("extra\n")
        (self.repo / "build.rs").write_text(
            'fn main() {\n'
            ' println!("cargo:rerun-if-changed=version.txt");\n'
            ' let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());\n'
            ' std::fs::write(out.join("version.txt"), std::fs::read("version.txt").unwrap()).unwrap();\n'
            '}\n')
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text(
            'fn main() { println!("{}", include_str!(concat!(env!("OUT_DIR"), "/version.txt"))); }\n')
        source = self.repo / "version.txt"
        source.write_text(Version.A.value)
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Add build inputs for #951", "-m", COAUTHOR])
        self._build("--features", "extra")
        self.assertEqual(self._binary(), Version.A.value)
        source.write_text(Version.B.value)
        (self.repo / "build-mode").write_text("default\n")
        self._run(["git", "commit", "-am", "Change build input for #951", "-m", COAUTHOR])
        self._build()
        self.assertEqual(self._binary(), Version.B.value)
        (self.repo / "build-mode").write_text("extra\n")
        self._run(["git", "commit", "-am", "Select the old script variant for #951", "-m", COAUTHOR])
        self._run(["git", "checkout-index", "--all", "--force"])
        self._build("--features", "extra")
        self.assertEqual(self._binary(), Version.B.value)

    def test_fresh_units_keep_their_fingerprint_mtimes(self) -> None:
        (self.repo / "version.txt").write_text("unchanged")
        (self.repo / "build.rs").write_text(
            'fn main() { println!("cargo:rerun-if-changed=version.txt"); }\n')
        self._commit(Version.A)
        self._build()
        self.assertEqual(len(self.last_detection), 3)
        self.assertTrue(all(self.last_detection.values()))
        before = {key: (unit.directory / unit.stem).stat().st_mtime_ns
                  for key, unit in cargo_inputs.inventory(self.layout).items()}
        self._build()
        self.assertFalse(any(self.last_detection.values()))
        after = {key: (unit.directory / unit.stem).stat().st_mtime_ns
                 for key, unit in cargo_inputs.inventory(self.layout).items()}
        self.assertEqual(before, after)

    def test_rebuilt_build_script_updates_its_compile_and_run_fingerprints(self) -> None:
        script = self.repo / "build.rs"
        script.write_text('fn main() { println!("cargo:rerun-if-changed=build.rs"); }\n')
        self._commit(Version.A)
        self._build()
        script.write_text(script.read_text() + "// source edit\n")
        self._run(["git", "commit", "-am", "Edit build script for #951", "-m", COAUTHOR])
        self._build()
        self.assertEqual(len(self.last_detection), 3)
        self.assertTrue(all(self.last_detection.values()))

    def test_undeclared_proc_macro_read_fails_the_contract_check(self) -> None:
        macro = self.repo / "macro"
        (macro / "src").mkdir(parents=True)
        (macro / "Cargo.toml").write_text(
            '[package]\nname="input-macro"\nversion="0.1.0"\nedition="2021"\n[lib]\nproc-macro=true\n')
        (macro / "src/lib.rs").write_text(
            '#[proc_macro] pub fn read_input(_: proc_macro::TokenStream) -> proc_macro::TokenStream {'
            ' std::fs::read("hidden.txt").unwrap(); "fn main() {}".parse().unwrap() }\n')
        (self.repo / "hidden.txt").write_text("undeclared")
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(manifest.read_text() + '\n[dependencies]\ninput-macro={path="macro"}\n')
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text("input_macro::read_input!();\n")
        self._run(["git", "commit", "-am", "Read macro input for #951", "-m", COAUTHOR])
        with self.assertRaisesRegex(cargo_inputs.InputError, "Undeclared input.*hidden.txt"):
            self._build()

    def test_native_cpp_edit_after_restore_rebuilds_the_native_crate(self) -> None:
        native = self.repo / "native"
        native.mkdir()
        (native / "CMakeLists.txt").write_text("# Constant across the source edit\n")
        cpp = native / "version.cpp"
        cpp.write_text('extern "C" int version() { return 1; }\n')
        # The fixture runs the same copy function as the vendored native crate.
        helper = (ROOT / "crates/vendor/llama-cpp-sys-4/build_inputs.rs").read_text()
        if not self.watch_native_tree:
            helper = helper.replace("source.display()", 'source.join("CMakeLists.txt").display()')
        (self.repo / "external.h").write_text("// external header input\n")
        (self.repo / "build_inputs.rs").write_text(helper)
        (self.repo / "build.rs").write_text("""
mod build_inputs;
fn main() {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    build_inputs::prepare_native_source(std::path::Path::new("native"), &out.join("native"), &out);
    build_inputs::emit_header_input(out.join("native/version.cpp").to_str().unwrap(), &out);
    build_inputs::emit_header_input("external.h", &out);
    std::fs::read("external.h").unwrap();
    assert!(std::process::Command::new("c++").args(["-c", "-o"]).arg(out.join("version.o"))
        .arg(out.join("native/version.cpp")).status().unwrap().success());
    assert!(std::process::Command::new("ar").arg("crs").arg(out.join("libversion.a"))
        .arg(out.join("version.o")).status().unwrap().success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=version");
}
""")
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text(
            'extern "C" { fn version() -> i32; } fn main() { println!("{}", unsafe { version() }); }\n')
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Add native fixture for #951", "-m", COAUTHOR])
        self._build()
        self.assertEqual(self._binary(), "1")
        fresh = self._run(["cargo", "build", "--offline", "--verbose", "--profile", self.profile, "-j", "8"])
        self.assertIn("Fresh cache-audit", fresh.stderr)
        saved = self._snapshot()
        cpp.write_text('extern "C" int version() { return 2; }\n')
        self._run(["git", "commit", "-am", "Edit native source for #951", "-m", COAUTHOR])
        self._restore(saved)
        self._build()
        self.assertEqual(self._binary(), "2")
        cpp.write_text('extern "C" int version() { return 3; }\n')
        self._run(["cargo", "build", "--offline", "--profile", self.profile, "-j", "8"])
        self.assertEqual(self._binary(), "3")
        (self.repo / "external.h").write_text("// changed external header\n")
        changed = self._run(["cargo", "build", "--offline", "--verbose", "--profile", self.profile, "-j", "8"])
        self.assertIn("Compiling cache-audit", changed.stderr)



    def test_nested_cargo_builds_receive_input_records(self) -> None:
        child = self.repo / "child"
        (child / "src").mkdir(parents=True)
        (child / "Cargo.toml").write_text(
            '[package]\nname="nested-input-child"\nversion="0.1.0"\nedition="2021"\n[workspace]\n'
            f'[profile.{self.profile}]\ninherits="dev"\n')
        (child / "src/main.rs").write_text('fn main() {}\n')
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text("""
fn main() {
    assert!(std::process::Command::new("cargo").args(["build", "--offline", "--manifest-path", "child/Cargo.toml", "--profile"])
        .arg(std::env::var("NESTED_PROFILE").unwrap()).args(["-j", "8"]).status().unwrap().success());
}
""")
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Add nested build for #951", "-m", COAUTHOR])
        self.env["NESTED_PROFILE"] = self.profile
        self._build(subcommand="run")
        units = cargo_inputs.inventory(self.layout)
        child_units = [unit for unit in units.values() if "nested-input-child" in unit.key]
        self.assertTrue(child_units)
        self.assertTrue(all((unit.directory / cargo_inputs.RECORD).exists() for unit in child_units))

    def test_damaged_record_is_deleted_and_rebuilt(self) -> None:
        self._commit(Version.A)
        self._build()
        unit = next(unit for unit in cargo_inputs.inventory(self.layout).values() if unit.kind == cargo_inputs.Kind.COMPILE)
        (unit.directory / cargo_inputs.RECORD).write_text('{"damaged":true}')
        output = self._build()
        self.assertIn("Compiling cache-audit", output)
        self.assertEqual(self._binary(), Version.A.value)
        self.assertTrue((unit.directory / cargo_inputs.RECORD).exists())

    def test_undeclared_build_script_read_fails_the_contract_check(self) -> None:
        (self.repo / "secret.txt").write_text("secret")
        (self.repo / "build.rs").write_text(
            'fn main() { println!("cargo:rerun-if-changed=build.rs"); std::fs::read_to_string("secret.txt").unwrap(); }\n')
        self._commit(Version.A)
        with self.assertRaisesRegex(cargo_inputs.InputError, "Undeclared input.*secret.txt"):
            self._build()

    def test_unreadable_workspace_dep_info_fails_the_contract_check(self) -> None:
        self._commit(Version.A)
        with patch.object(cargo_inputs, "encoded_environment", side_effect=cargo_inputs.InputError("unsupported dep-info")):
            with self.assertRaisesRegex(cargo_inputs.InputError, "Cannot record the input contract.*unsupported dep-info"):
                self._build()

    def test_a_flag_name_in_an_undeclared_input_does_not_hide_its_read(self) -> None:
        (self.repo / "O_DIRECTORY").write_text("undeclared input")
        (self.repo / "build.rs").write_text(
            'fn main() { println!("cargo:rerun-if-changed=build.rs"); '
            'std::fs::read("O_DIRECTORY").unwrap(); }\n')
        self._commit(Version.A)
        with self.assertRaisesRegex(cargo_inputs.InputError, "Undeclared input.*O_DIRECTORY"):
            self._build()

    def test_a_build_cannot_rewrite_tracked_inputs_even_with_the_same_bytes(self) -> None:
        (self.repo / "build.rs").write_text(
            'fn main() { println!("cargo:rerun-if-changed=build.rs"); '
            'let source = std::fs::read("src/main.rs").unwrap(); '
            'std::fs::write("src/main.rs", source).unwrap(); }\n')
        self._commit(Version.A)
        with self.assertRaisesRegex(cargo_inputs.InputError, "A build changed a tracked checkout input"):
            self._build()

    def test_option_env_is_a_rustc_environment_dependency(self) -> None:
        self._commit(Version.A)
        (self.repo / "src/main.rs").write_text(
            'fn main() { println!("{}", option_env!("JBOTCI_WEB_EMBEDDINGS_BASE_URL").unwrap_or("unset")); }\n')
        self._run(["git", "commit", "-am", "Read the optional URL for #951", "-m", COAUTHOR])
        self._build()
        self.assertEqual(self._binary(), "unset")
        unit = next(iter(cargo_inputs.inventory(self.layout).values()))
        record = cargo_inputs.load_record(unit, self.layout)
        self.assertIn("JBOTCI_WEB_EMBEDDINGS_BASE_URL", record["cargo_env"])
        self.assertIsNone(record["cargo_env"]["JBOTCI_WEB_EMBEDDINGS_BASE_URL"])
        self.env["JBOTCI_WEB_EMBEDDINGS_BASE_URL"] = "https://example.invalid/B"
        output = self._build()
        self.assertIn("Compiling cache-audit", output)
        self.assertEqual(self._binary(), "https://example.invalid/B")

    def _write_directory_registry_package(self, registry: Path, name: str, version: str) -> Path:
        package = registry / f"{name}-{version}"
        (package / "src").mkdir(parents=True)
        (package / "Cargo.toml").write_text(
            f'[package]\nname = "{name}"\nversion = "{version}"\nedition = "2021"\n',
            encoding="utf-8",
        )
        (package / "src/lib.rs").write_text(
            f'pub fn version() -> &\'static str {{ "{version}" }}\n',
            encoding="utf-8",
        )
        checksums = {
            relative: hashlib.sha256((package / relative).read_bytes()).hexdigest()
            for relative in ("Cargo.toml", "src/lib.rs")
        }
        (package / ".cargo-checksum.json").write_text(
            json.dumps({"files": checksums}),
            encoding="utf-8",
        )
        return package

    def write_root_manifest_fixture(self, script_declaration: str = "build.rs") -> Path:
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(
            '[package]\nname = "cache-audit"\nversion = "0.1.0"\nedition = "2021"\n'
            'authors.workspace = true\n'
            '[workspace]\nmembers = ["leaf", "reader", "sibling"]\nresolver = "2"\n'
            '[workspace.package]\nauthors = ["alpha"]\n'
            '[workspace.dependencies]\nleaf = { path = "leaf" }\nxmlwriter = "0.1"\n'
            '[dependencies]\nleaf.workspace = true\n'
            f'[profile.{self.profile}]\ninherits = "dev"\n',
            encoding="utf-8",
        )
        (self.repo / "src/main.rs").write_text('fn main() { println!("root"); }\n')
        for name in ("leaf", "reader", "sibling"):
            (self.repo / name / "src").mkdir(parents=True)
        (self.repo / "leaf/Cargo.toml").write_text(
            '[package]\nname = "leaf"\nversion = "0.1.0"\nedition = "2021"\nauthors.workspace = true\n'
        )
        (self.repo / "leaf/src/lib.rs").write_text(
            'pub fn author() -> &\'static str { env!("AUTHOR") }\n'
        )
        (self.repo / "leaf/src/main.rs").write_text('fn main() { println!("{}", leaf::author()); }\n')
        (self.repo / "leaf/build.rs").write_text(
            'fn main() {\n'
            f'    println!("cargo:rerun-if-changed={script_declaration}");\n'
            '    println!("cargo:rustc-env=AUTHOR={}", std::env::var("CARGO_PKG_AUTHORS").unwrap());\n'
            '}\n'
        )
        (self.repo / "reader/Cargo.toml").write_text(
            '[package]\nname = "reader"\nversion = "0.1.0"\nedition = "2021"\nauthors.workspace = true\n'
        )
        (self.repo / "reader/src/main.rs").write_text(
            'fn main() { println!("{}", include_str!("../../Cargo.toml").len()); }\n'
        )
        (self.repo / "sibling/Cargo.toml").write_text(
            '[package]\nname = "sibling"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (self.repo / "sibling/src/main.rs").write_text('fn main() { println!("sibling"); }\n')
        return manifest

    def package_detections(self, package: str) -> dict[str, bool]:
        return {key: built for key, built in self.last_detection.items() if f"/build/{package}/" in key}

    def test_root_dependency_edit_keeps_leaf_units_and_detects_raw_and_inherited_inputs(self) -> None:
        manifest = self.write_root_manifest_fixture()
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._commit(Version.A)
        self._build("--workspace", "--locked")
        saved = self._snapshot()

        manifest.write_text(manifest.read_text()
                            .replace('[dependencies]\nleaf.workspace = true',
                                     '[dev-dependencies]\nleaf.workspace = true')
                            .replace('xmlwriter = "0.1"\n', ''))
        self._run(["git", "commit", "-am", "Move the root dependency for #1371", "-m", COAUTHOR])
        self._restore(saved)
        output = self._build("--workspace", "--locked")
        self.assertTrue(self.package_detections("leaf"))
        self.assertFalse(any(self.package_detections("leaf").values()), output)
        self.assertFalse(any(self.package_detections("sibling").values()), output)
        self.assertIn("Compiling reader", output)
        self.assertEqual(self._run([str(self.profile_dir / "reader")]).stdout.strip(),
                         str(len(manifest.read_bytes())))
        self.assertEqual(self._run([str(self.profile_dir / "leaf")]).stdout.strip(), "alpha")

        manifest.write_text(manifest.read_text() + '# only a comment\n')
        self._run(["git", "commit", "-am", "Comment the root manifest for #1371", "-m", COAUTHOR])
        output = self._build("--workspace", "--locked")
        self.assertFalse(any(self.package_detections("leaf").values()), output)
        self.assertIn("Compiling reader", output)
        self.assertEqual(self._run([str(self.profile_dir / "reader")]).stdout.strip(),
                         str(len(manifest.read_bytes())))

        manifest.write_text(manifest.read_text().replace('authors = ["alpha"]', 'authors = ["bravo"]'))
        self._run(["git", "commit", "-am", "Change inherited authors for #1371", "-m", COAUTHOR])
        output = self._build("--workspace", "--locked")
        self.assertTrue(all(self.package_detections("leaf").values()), output)
        self.assertTrue(all(self.package_detections("sibling").values()), output)
        self.assertEqual(self._run([str(self.profile_dir / "leaf")]).stdout.strip(), "bravo")
        self.assertEqual(self._run([str(self.profile_dir / "reader")]).stdout.strip(),
                         str(len(manifest.read_bytes())))
        expected = {name: self._run([str(self.profile_dir / name)]).stdout
                    for name in ("leaf", "reader", "sibling")}

        shutil.rmtree(self.profile_dir)
        self._build("--workspace", "--locked")
        for name, behavior in expected.items():
            self.assertEqual(self._run([str(self.profile_dir / name)]).stdout, behavior)

    def test_root_script_read_requires_a_declaration_and_directories_keep_raw_inputs(self) -> None:
        manifest = self.write_root_manifest_fixture()
        script = self.repo / "leaf/build.rs"
        script.write_text(script.read_text().replace(
            '    println!("cargo:rustc-env',
            '    let _ = std::fs::read("../Cargo.toml").unwrap();\n    println!("cargo:rustc-env',
        ))
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._commit(Version.A)
        with self.assertRaisesRegex(cargo_inputs.InputError, r"Undeclared input.*Cargo\.toml"):
            self._build("--workspace", "--locked")

        script.write_text(script.read_text().replace(
            'println!("cargo:rerun-if-changed=build.rs")',
            'println!("cargo:rerun-if-changed=build.rs");\n    println!("cargo:rerun-if-changed=../Cargo.toml")',
        ))
        self._run(["git", "commit", "-am", "Declare the root script input for #1371", "-m", COAUTHOR])
        self._build("--workspace", "--locked")
        run_unit = next(unit for unit in cargo_inputs.inventory(self.layout).values()
                        if "/build/leaf/" in unit.key and unit.kind == cargo_inputs.Kind.RUN)
        record = cargo_inputs.load_record(run_unit, self.layout)
        self.assertEqual(record["manifest"], {"kind": "full"})
        manifest.write_text(manifest.read_text() + '# declared raw read\n')
        self._run(["git", "commit", "-am", "Change the declared root input for #1371", "-m", COAUTHOR])
        output = self._build("--workspace", "--locked")
        self.assertTrue(self.package_detections("leaf")[run_unit.key], output)

        script.write_text(script.read_text().replace(
            'println!("cargo:rerun-if-changed=../Cargo.toml")',
            'println!("cargo:rerun-if-changed=..")',
        ))
        self._run(["git", "commit", "-am", "Declare the workspace directory for #1371", "-m", COAUTHOR])
        self._build("--workspace", "--locked")
        run_unit = next(unit for unit in cargo_inputs.inventory(self.layout).values()
                        if "/build/leaf/" in unit.key and unit.kind == cargo_inputs.Kind.RUN)
        record = cargo_inputs.load_record(run_unit, self.layout)
        self.assertIn("workspace:.", record["directories"])
        self.assertEqual(record["manifest"], {"kind": "full"})

    def test_virtual_workspace_ignores_unreferenced_dependency_declarations(self) -> None:
        shutil.rmtree(self.repo / "src")
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(
            '[workspace]\nmembers = ["leaf", "sibling"]\nresolver = "2"\n'
            '[workspace.package]\nauthors = ["alpha"]\n'
            '[workspace.dependencies]\nleaf = { path = "leaf" }\nxmlwriter = "0.1"\n'
            f'[profile.{self.profile}]\ninherits = "dev"\n'
        )
        for name in ("leaf", "sibling"):
            (self.repo / name / "src").mkdir(parents=True)
            (self.repo / name / "Cargo.toml").write_text(
                f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (self.repo / name / "src/main.rs").write_text(f'fn main() {{ println!("{name}"); }}\n')
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Add a virtual workspace for #1371", "-m", COAUTHOR])
        self._build("--workspace", "--locked")
        manifest.write_text(manifest.read_text().replace('xmlwriter = "0.1"\n', ''))
        self._run(["git", "commit", "-am", "Remove an unused central declaration for #1371", "-m", COAUTHOR])
        output = self._build("--workspace", "--locked")
        self.assertFalse(any(self.last_detection.values()), output)

    def write_feature_registry(self) -> Path:
        registry = self.repo / "vendor"
        for version in ("0.1.0", "0.1.1"):
            package = self._write_directory_registry_package(registry, "ext", version)
            manifest = package / "Cargo.toml"
            manifest.write_text(manifest.read_text() + '[features]\nextra = []\n')
            (package / "src/lib.rs").write_text(
                'pub fn version() -> &\'static str {\n'
                f'    if cfg!(feature = "extra") {{ "extra-{version}" }} else {{ "{version}" }}\n'
                '}\n'
            )
            checksums = {
                relative: hashlib.sha256((package / relative).read_bytes()).hexdigest()
                for relative in ("Cargo.toml", "src/lib.rs")
            }
            (package / ".cargo-checksum.json").write_text(json.dumps({"files": checksums}))
        return registry

    def test_inherited_dependency_tables_and_root_feature_unification(self) -> None:
        self.write_feature_registry()
        shutil.rmtree(self.repo / "src")
        manifest = self.repo / "Cargo.toml"
        members = ["sibling"]
        central = []
        (self.repo / "sibling/src").mkdir(parents=True)
        (self.repo / "sibling/Cargo.toml").write_text(
            '[package]\nname = "sibling"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (self.repo / "sibling/src/main.rs").write_text('fn main() { println!("sibling"); }\n')

        def write_root() -> None:
            manifest.write_text(
                '[workspace]\nmembers = [' + ', '.join(f'"{name}"' for name in members) + ']\n'
                'exclude = ["vendor/ext-0.1.0", "vendor/ext-0.1.1"]\nresolver = "2"\n'
                '[workspace.dependencies]\n' + ''.join(f'{entry}\n' for entry in central) +
                f'[profile.{self.profile}]\ninherits = "dev"\n'
            )

        def commit(message: str) -> None:
            self._run(["git", "add", "."])
            self._run(["git", "commit", "-m", message, "-m", COAUTHOR])

        cases = (
            ("normal", "dependencies", False),
            ("renamed", "dependencies", False),
            ("build", "build-dependencies", False),
            ("dev", "dev-dependencies", True),
            ("target", "target.'cfg(unix)'.dependencies", False),
        )
        for name, table, is_test in cases:
            package_name = f"consumer-{name}"
            dependency = f"dep_{name}"
            members.append(package_name)
            central.append(f'{dependency} = {{ package = "ext", version = "=0.1.0", path = "vendor/ext-0.1.0", features = [] }}')
            directory = self.repo / package_name
            (directory / "src").mkdir(parents=True)
            (directory / "Cargo.toml").write_text(
                f'[package]\nname = "{package_name}"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[{table}]\n{dependency}.workspace = true\n'
            )
            if name == "build":
                (directory / "build.rs").write_text(
                    'fn main() {\n'
                    '    println!("cargo:rerun-if-changed=build.rs");\n'
                    '    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());\n'
                    f'    std::fs::write(out.join("version.txt"), {dependency}::version()).unwrap();\n'
                    '}\n'
                )
                (directory / "src/main.rs").write_text(
                    'fn main() { println!("{}", include_str!(concat!(env!("OUT_DIR"), "/version.txt"))); }\n'
                )
            elif is_test:
                (directory / "src/lib.rs").write_text(
                    '#[cfg(test)]\nmod tests {\n'
                    '    #[test]\n'
                    f'    fn prints_version() {{ println!("{{}}", {dependency}::version()); }}\n'
                    '}\n'
                )
            else:
                (directory / "src/main.rs").write_text(
                    f'fn main() {{ println!("{{}}", {dependency}::version()); }}\n'
                )
            write_root()
            self._run(["cargo", "generate-lockfile", "--offline"])
            commit(f"Add {name} inherited dependency for #1371")
            selection = ("--package", package_name, "--package", "sibling", "--locked")
            self._build(*selection, subcommand="test" if is_test else "build")
            if not is_test:
                self.assertEqual(self._run([str(self.profile_dir / package_name)]).stdout.strip(), "0.1.0")

            index = next(index for index, entry in enumerate(central) if entry.startswith(dependency + " ="))
            if name == "normal":
                central[index] = f'{dependency} = {{ package = "ext", version = "=0.1.0", path = "vendor/ext-0.1.0", features = ["extra"] }}'
                expected = "extra-0.1.0"
                old_lock = (self.repo / "Cargo.lock").read_bytes()
            else:
                central[index] = f'{dependency} = {{ package = "ext", version = "=0.1.1", path = "vendor/ext-0.1.1", features = [] }}'
                expected = "0.1.1"
                old_lock = None
            write_root()
            if old_lock is None:
                (self.repo / "Cargo.lock").unlink()
            self._run(["cargo", "generate-lockfile", "--offline"])
            if old_lock is not None:
                self.assertEqual((self.repo / "Cargo.lock").read_bytes(), old_lock)
            commit(f"Change {name} inherited dependency for #1371")
            output = self._build(*selection, subcommand="test" if is_test else "build")
            self.assertTrue(all(self.package_detections(package_name).values()), output)
            self.assertFalse(any(self.package_detections("sibling").values()), output)
            if not is_test:
                self.assertEqual(self._run([str(self.profile_dir / package_name)]).stdout.strip(), expected)

        (self.repo / "src").mkdir()
        consumer = self.repo / "feature-consumer"
        (consumer / "src").mkdir(parents=True)
        (consumer / "Cargo.toml").write_text(
            '[package]\nname = "feature-consumer"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\next.workspace = true\n'
        )
        (consumer / "src/main.rs").write_text('fn main() { println!("{}", ext::version()); }\n')
        (self.repo / "src/main.rs").write_text('fn main() { println!("{}", ext::version()); }\n')
        members.append("feature-consumer")
        central.append('ext = { version = "=0.1.0", path = "vendor/ext-0.1.0", features = [] }')
        write_root()
        manifest.write_text(manifest.read_text().replace(
            '[workspace]\n',
            '[package]\nname = "cache-audit"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\next = { version = "=0.1.0", path = "vendor/ext-0.1.0", features = [] }\n[workspace]\n',
        ))
        self._run(["cargo", "generate-lockfile", "--offline"])
        commit("Add a root feature edge for #1371")
        feature_selection = ("--package", "cache-audit", "--package", "feature-consumer",
                             "--package", "sibling", "--locked")
        self._build(*feature_selection)
        self.assertEqual(self._run([str(self.profile_dir / "feature-consumer")]).stdout.strip(), "0.1.0")
        consumer_unit = next(unit for unit in cargo_inputs.inventory(self.layout).values()
                             if "/build/feature-consumer/" in unit.key)
        old_record = cargo_inputs.load_record(consumer_unit, self.layout)
        manifest.write_text(manifest.read_text().replace(
            'ext = { version = "=0.1.0", path = "vendor/ext-0.1.0", features = [] }\n[workspace]',
            'ext = { version = "=0.1.0", path = "vendor/ext-0.1.0", features = ["extra"] }\n[workspace]',
        ))
        self.assertTrue(cargo_inputs.inputs_match(self.layout, old_record))
        commit("Unify an extra feature through the root for #1371")
        output = self._build(*feature_selection)
        self.assertTrue(any(self.package_detections("feature-consumer").values()), output)
        self.assertFalse(any(self.package_detections("sibling").values()), output)
        self.assertEqual(self._run([str(self.profile_dir / "feature-consumer")]).stdout.strip(), "extra-0.1.0")

    def test_manifest_cycle_restores_original_signatures_after_partial_failure(self) -> None:
        manifest = self.repo / "Cargo.toml"
        manifest.write_text(manifest.read_text() + '\n[features]\nextra = []\n')
        library = self.repo / "src/lib.rs"
        library.write_text('pub fn version() -> &\'static str { "version-A" }\n')
        (self.repo / "src/main.rs").write_text('fn main() { println!("{}", cache_audit::version()); }\n')
        commit_a = self._commit(Version.A)
        self._build("--locked")
        self._build("--features", "extra", "--locked")
        saved = self._snapshot()

        def signatures() -> dict[str, str]:
            return {key: cargo_inputs.record_signature(cargo_inputs.load_record(unit, self.layout))
                    for key, unit in cargo_inputs.inventory(self.layout).items()}

        original = signatures()
        library.write_text('pub fn version() -> &\'static str { "version-B" }\n')
        output = self._build("--lib", "--features", "extra", "--locked")
        self.assertIn("Compiling cache-audit", output)
        self.assertFalse(any("bin-cache-audit" in unit.stem and built
                             for unit in cargo_inputs.inventory(self.layout).values()
                             for built in (self.last_detection[unit.key],)))

        library.write_text('compile_error!("partial B failed");\n')
        failed_state = self.case / "failed-partial-b"
        cargo_inputs.begin(self.layout, failed_state)
        failed = self._trace_build(failed_state, "build", "--bin", "cache-audit", "--locked")
        self.assertNotEqual(failed.returncode, 0, failed.stdout + failed.stderr)
        stats = cargo_inputs.save(self.layout, failed_state, scrub=False)
        self.assertEqual(stats["recorded"], 0)
        for unit in cargo_inputs.inventory(self.layout).values():
            self.assertTrue((unit.directory / cargo_inputs.RECORD).is_file())

        self._restore(saved)
        self._run(["git", "checkout", "--detach", "--force", commit_a])
        output = self._build("--locked")
        self.assertFalse(any(self.last_detection.values()), output)
        output = self._build("--features", "extra", "--locked")
        self.assertFalse(any(self.last_detection.values()), output)
        self.assertEqual(self._binary(), Version.A.value)
        self.assertEqual(signatures(), original)

    def test_manifest_source_and_lock_edge_change_keeps_unchanged_crates_fresh(self) -> None:
        # Unchanged crates stay fresh across a combined change of a manifest, a source, and the lock.
        (self.repo / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["unchanged", "consumer", "helper"]\nresolver = "2"\n'
            f'\n[profile.{self.profile}]\ninherits = "dev"\n',
            encoding="utf-8",
        )
        shutil.rmtree(self.repo / "src")
        for name, manifest, source in (
            (
                "unchanged",
                '[package]\nname = "unchanged"\nversion = "0.1.0"\nedition = "2021"\n',
                'fn main() { println!("unchanged"); }\n',
            ),
            (
                "consumer",
                '[package]\nname = "consumer"\nversion = "0.1.0"\nedition = "2021"\n',
                'fn main() { println!("before-edge"); }\n',
            ),
            (
                "helper",
                '[package]\nname = "helper"\nversion = "0.1.0"\nedition = "2021"\n',
                'pub fn label() -> &\'static str { "from-helper" }\n',
            ),
        ):
            directory = self.repo / name
            (directory / "src").mkdir(parents=True)
            (directory / "Cargo.toml").write_text(manifest, encoding="utf-8")
            filename = "lib.rs" if name == "helper" else "main.rs"
            (directory / "src" / filename).write_text(source, encoding="utf-8")
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Add workspace crates for #1330", "-m", COAUTHOR])
        self._build("--workspace", "--locked")
        self.assertEqual(self._run([str(self.profile_dir / "unchanged")]).stdout.strip(), "unchanged")
        self.assertEqual(self._run([str(self.profile_dir / "consumer")]).stdout.strip(), "before-edge")
        saved = self._snapshot()
        old_lock = (self.repo / "Cargo.lock").read_bytes()

        (self.repo / "consumer/Cargo.toml").write_text(
            '[package]\nname = "consumer"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\nhelper = { path = "../helper" }\n',
            encoding="utf-8",
        )
        (self.repo / "consumer/src/main.rs").write_text(
            'fn main() { println!("{}", helper::label()); }\n',
            encoding="utf-8",
        )
        self._run(["cargo", "generate-lockfile", "--offline"])
        self.assertNotEqual((self.repo / "Cargo.lock").read_bytes(), old_lock)
        self._run(["git", "commit", "-am", "Add workspace dependency edge for #1330", "-m", COAUTHOR])

        self._restore(saved)
        output = self._build("--workspace", "--locked")
        self.assertIn("Fresh unchanged", output)
        self.assertIn("Fresh helper", output)
        self.assertIn("Compiling consumer", output)
        self.assertEqual(self._run([str(self.profile_dir / "consumer")]).stdout.strip(), "from-helper")

    def test_cargo_lock_version_change_rebuilds_affected_units_and_keeps_unrelated_units(self) -> None:
        registry = self.case / "local-registry"
        self._write_directory_registry_package(registry, "ext", "0.1.0")
        ext_011 = self._write_directory_registry_package(registry, "ext", "0.1.1")
        hidden_011 = self.case / "ext-0.1.1-hidden"

        (self.repo / ".cargo").mkdir()
        (self.repo / ".cargo/config.toml").write_text(
            '[source.crates-io]\nreplace-with = "local-registry"\n\n'
            f'[source.local-registry]\ndirectory = "{registry}"\n',
            encoding="utf-8",
        )
        (self.repo / "Cargo.toml").write_text(
            '[workspace]\n'
            'members = ["unchanged", "consumer", "script-consumer", "pm", "macro-consumer", "lock-reader"]\n'
            'resolver = "2"\n'
            f'\n[profile.{self.profile}]\ninherits = "dev"\n',
            encoding="utf-8",
        )
        shutil.rmtree(self.repo / "src")
        packages = (
            (
                "unchanged",
                '[package]\nname = "unchanged"\nversion = "0.1.0"\nedition = "2021"\n',
                'fn main() { println!("unchanged"); }\n',
            ),
            (
                "consumer",
                '[package]\nname = "consumer"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\next = "0.1"\n',
                'fn main() { println!("{}", ext::version()); }\n',
            ),
            (
                "script-consumer",
                '[package]\nname = "script-consumer"\nversion = "0.1.0"\nedition = "2021"\n'
                '[build-dependencies]\next = "0.1"\n',
                'fn main() { println!("{}", include_str!(concat!(env!("OUT_DIR"), "/v.txt"))); }\n',
            ),
            (
                "pm",
                '[package]\nname = "pm"\nversion = "0.1.0"\nedition = "2021"\n'
                '[lib]\nproc-macro = true\n[dependencies]\next = "0.1"\n',
                None,
            ),
            (
                "macro-consumer",
                '[package]\nname = "macro-consumer"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\npm = { path = "../pm" }\n',
                'fn main() { println!("{}", pm::ver!()); }\n',
            ),
            (
                "lock-reader",
                '[package]\nname = "lock-reader"\nversion = "0.1.0"\nedition = "2021"\n',
                'fn main() { println!("{}", include_str!("../../Cargo.lock").contains("0.1.1")); }\n',
            ),
        )
        for name, manifest, main_source in packages:
            directory = self.repo / name
            (directory / "src").mkdir(parents=True)
            (directory / "Cargo.toml").write_text(manifest, encoding="utf-8")
            if main_source is not None:
                (directory / "src/main.rs").write_text(main_source, encoding="utf-8")
        (self.repo / "script-consumer/build.rs").write_text(
            'fn main() {\n'
            '    println!("cargo:rerun-if-changed=build.rs");\n'
            '    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());\n'
            '    std::fs::write(out.join("v.txt"), ext::version()).unwrap();\n'
            '}\n',
            encoding="utf-8",
        )
        (self.repo / "pm/src/lib.rs").write_text(
            '#[proc_macro]\n'
            'pub fn ver(_: proc_macro::TokenStream) -> proc_macro::TokenStream {\n'
            '    format!("{:?}", ext::version()).parse().unwrap()\n'
            '}\n',
            encoding="utf-8",
        )

        # Generate lockfiles for ext 0.1.0 and ext 0.1.1 without changing any manifest.
        shutil.move(str(ext_011), str(hidden_011))
        self._run(["cargo", "generate-lockfile", "--offline"])
        lock_010 = (self.repo / "Cargo.lock").read_text(encoding="utf-8")
        shutil.move(str(hidden_011), str(ext_011))
        self._run(["cargo", "update", "--offline", "-p", "ext", "--precise", "0.1.1"])
        lock_011 = (self.repo / "Cargo.lock").read_text(encoding="utf-8")
        self.assertNotEqual(lock_010, lock_011)
        (self.repo / "Cargo.lock").write_text(lock_010, encoding="utf-8")
        self._run(["git", "add", "."])
        self._run(["git", "commit", "-m", "Build workspace with ext 0.1.0 for #1330", "-m", COAUTHOR])

        self._build("--workspace", "--locked")
        for binary, expected in (
            ("unchanged", "unchanged"),
            ("consumer", "0.1.0"),
            ("script-consumer", "0.1.0"),
            ("macro-consumer", "0.1.0"),
            ("lock-reader", "false"),
        ):
            self.assertEqual(self._run([str(self.profile_dir / binary)]).stdout.strip(), expected)
        saved_010 = self._snapshot()

        # Change only Cargo.lock and restore the target directory built from lock_010.
        (self.repo / "Cargo.lock").write_text(lock_011, encoding="utf-8")
        self._run(["git", "commit", "-am", "Update ext to 0.1.1 in Cargo.lock for #1330", "-m", COAUTHOR])
        self._restore(saved_010)
        output = self._build("--workspace", "--locked")
        self.assertIn("Fresh unchanged", output)
        for crate in ("ext v0.1.1", "consumer", "script-consumer", "pm", "macro-consumer", "lock-reader"):
            self.assertIn(f"Compiling {crate}", output)
        for binary, expected in (
            ("unchanged", "unchanged"),
            ("consumer", "0.1.1"),
            ("script-consumer", "0.1.1"),
            ("macro-consumer", "0.1.1"),
            ("lock-reader", "true"),
        ):
            self.assertEqual(self._run([str(self.profile_dir / binary)]).stdout.strip(), expected)

        # Edit consumer source and revert Cargo.lock to 0.1.0: old 0.1.0 consumer must rebuild.
        (self.repo / "consumer/src/main.rs").write_text(
            'fn main() { println!("edited-{}", ext::version()); }\n',
            encoding="utf-8",
        )
        (self.repo / "Cargo.lock").write_text(lock_010, encoding="utf-8")
        self._run(["git", "commit", "-am", "Edit consumer and revert Cargo.lock for #1330", "-m", COAUTHOR])
        revert_output = self._build("--workspace", "--locked")
        self.assertIn("Fresh unchanged", revert_output)
        self.assertIn("Fresh ext v0.1.0", revert_output)
        self.assertIn("Compiling consumer", revert_output)
        self.assertIn("Compiling lock-reader", revert_output)
        self.assertEqual(self._run([str(self.profile_dir / "consumer")]).stdout.strip(), "edited-0.1.0")
        self.assertEqual(self._run([str(self.profile_dir / "lock-reader")]).stdout.strip(), "false")

        # Remove ext 0.1.0 from the registry and switch back to 0.1.1: restore drops 0.1.0 units cleanly.
        shutil.rmtree(registry / "ext-0.1.0")
        (self.repo / "Cargo.lock").write_text(lock_011, encoding="utf-8")
        self._run(["git", "commit", "-am", "Return to ext 0.1.1 without 0.1.0 sources for #1330", "-m", COAUTHOR])
        missing_output = self._build("--workspace", "--locked")
        self.assertIn("Fresh unchanged", missing_output)
        self.assertIn("Fresh ext v0.1.1", missing_output)
        self.assertEqual(self._run([str(self.profile_dir / "consumer")]).stdout.strip(), "edited-0.1.1")

    def test_undeclared_cargo_lock_read_fails_the_contract_check(self) -> None:
        sibling = self.repo / "sibling"
        (sibling / "src").mkdir(parents=True)
        (sibling / "Cargo.toml").write_text(
            '[package]\nname = "sibling"\nversion = "0.1.0"\nedition = "2021"\n',
            encoding="utf-8",
        )
        (sibling / "src/lib.rs").write_text("pub fn noop() {}\n", encoding="utf-8")
        (self.repo / "Cargo.toml").write_text(
            '[package]\nname = "cache-audit"\nversion = "0.1.0"\nedition = "2021"\n'
            f'\n[workspace]\nmembers = ["sibling"]\n\n[profile.{self.profile}]\ninherits = "dev"\n',
            encoding="utf-8",
        )
        self._run(["cargo", "generate-lockfile", "--offline"])
        (self.repo / "build.rs").write_text(
            'fn main() {\n'
            '    println!("cargo:rerun-if-changed=build.rs");\n'
            '    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());\n'
            '    let lock = std::fs::read_to_string("Cargo.lock").unwrap();\n'
            '    std::fs::write(out.join("lock.txt"), lock).unwrap();\n'
            '}\n',
            encoding="utf-8",
        )
        self._commit(Version.A)
        with self.assertRaisesRegex(cargo_inputs.InputError, "Undeclared input.*Cargo\\.lock"):
            self._build("--locked")

        (self.repo / "build.rs").write_text(
            'fn main() {\n'
            '    println!("cargo:rerun-if-changed=build.rs");\n'
            '    println!("cargo:rerun-if-changed=Cargo.lock");\n'
            '    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());\n'
            '    let lock = std::fs::read_to_string("Cargo.lock").unwrap();\n'
            '    std::fs::write(out.join("lock.txt"), lock).unwrap();\n'
            '}\n',
            encoding="utf-8",
        )
        (self.repo / "src/main.rs").write_text(
            'fn main() { println!("{}", include_str!(concat!(env!("OUT_DIR"), "/lock.txt")).contains("0.2.0")); }\n',
            encoding="utf-8",
        )
        self._run(["git", "commit", "-am", "Declare Cargo.lock in build script for #1330", "-m", COAUTHOR])
        self._build("--locked")
        self.assertEqual(self._binary(), "false")

        (sibling / "Cargo.toml").write_text(
            '[package]\nname = "sibling"\nversion = "0.2.0"\nedition = "2021"\n',
            encoding="utf-8",
        )
        self._run(["cargo", "generate-lockfile", "--offline"])
        self._run(["git", "commit", "-am", "Update sibling version in Cargo.lock for #1330", "-m", COAUTHOR])
        output = self._build("--locked")
        self.assertIn("Compiling cache-audit", output)
        self.assertEqual(self._binary(), "true")


if __name__ == "__main__":
    unittest.main()
