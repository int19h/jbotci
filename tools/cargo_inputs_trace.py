"""Trace build input reads without retaining command secrets or environment values."""
from __future__ import annotations

from dataclasses import dataclass, field, replace
from enum import Enum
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
UNFINISHED_MARK = " <unfinished ...>"
RESUME_LINE = re.compile(r"<\.\.\. (\w+|\?\?\?) resumed>(.*)", re.DOTALL)
PID_CHANGED = re.compile(r"^(.*) <pid changed to (\d+) \.\.\.>$")
SUPERSEDED = re.compile(r"\+\+\+ superseded by execve in pid (\d+) \+\+\+")
CLONE_CALL = re.compile(r"(?:clone3?|fork|vfork)\(")
CHILD_PID = re.compile(r"= (\d+)(?:<[^>]*>)?\s*$")
FAILED_CLONE = re.compile(r"= (?:-1\b|\?\s*ERESTART)")
UNKNOWN_RESULT = re.compile(r"= \?\s*$")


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


class CloneState(Enum):
    """Result of one clone, fork, vfork, or clone3 call.

    `IN_FLIGHT` has no result yet. `UNKNOWN_CHILD` is a bare `= ?`, or the
    parent exited before strace read the result: a child can still exist.
    `FAILED` is `-1` or `? ERESTART`. `RETURNED` names one child pid.
    """

    IN_FLIGHT = "in-flight"
    UNKNOWN_CHILD = "unknown-child"
    FAILED = "failed"
    RETURNED = "returned"


@dataclass
class CloneCall:
    """One clone call. `saved` is the parent process at the call."""

    id: int
    parent: int
    entry: int
    saved: Process | None
    phase: CloneState
    child: int | None = None
    slot: Generation | None = None


@dataclass
class Generation:
    """State for one lifetime of a numeric pid."""

    first: int
    exit: int | None = None
    eligible: set[int] = field(default_factory=set)
    blocked: bool = False
    accepted: bool = False
    owned: bool = False
    owner: int | None = None
    process: Process | None = None
    pending: str | None = None
    waiting: list[tuple[int, str]] = field(default_factory=list)
    identity: dict = field(default_factory=lambda: {"exe": None, "cmdline": None, "parent": None})
    buffer_closed: bool = False
    deferred: CloneCall | None = None
    open_clone: int | None = None
    # The pending text was moved here by `superseded by execve`.
    exec_switch: bool = False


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


def yy_result_path(text: str) -> tuple[str, str] | None:
    """Return the descriptor and path from one strace `-yy` result.

    A result is `= 3</etc/passwd>` or `= 3</dev/null<char 1:3>>`.
    The inner note names the file type. It is not part of the path.
    """
    match = re.search(r"= (\d+)<(.*?)(?:<[^<>]*>)?>\s*$", text)
    if not match:
        return None
    opened = match[2]
    if opened.endswith(" (deleted)"):
        opened = opened[:-10]
    return match[1], opened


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
        # Current generation only. A preset parent lives here until its first
        # event copies the process onto that generation's record. An adoption
        # of an older generation does not write this slot.
        self.processes: dict[int, Process] = {}
        # Parent snapshot for an interrupted fork. Adoption reads the clone
        # call's saved state, not this map. Issue #1166.
        self.fork_states: dict[int, Process] = {}
        self.interrupted_forks: list[dict] = []
        self.inspect_process = inspect_process
        self.errors = 0
        self.root_pid: int | None = None
        # Index from a pid to its current generation. Process state, the
        # unfinished call, the waiting lines, the identity, and the closed
        # flag live on `generation_info[(pid, generation)]`.
        self.generation_of: dict[int, int] = {}
        self.line_no = 0
        self.next_clone_id = 1
        self.clone_calls: dict[int, CloneCall] = {}
        self.generation_info: dict[tuple[int, int], Generation] = {}
        self._replay: tuple[int, Generation] | None = None
        self._releasing = False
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
        if event["event"] in ("trace-error", "incomplete-processes", "unbound-clone"):
            print(f"Input trace error: {encoded}", file=sys.stderr)

    @property
    def waiting(self) -> dict[int, list[tuple[int, str]]]:
        """Return the current generation's buffered lines, keyed by pid."""
        found: dict[int, list[tuple[int, str]]] = {}
        for pid, generation in self.generation_of.items():
            info = self.generation_info.get((pid, generation))
            if info is not None and info.waiting:
                found[pid] = info.waiting
        return found

    def _blank_generation(self, first: int, *, owned: bool = False) -> Generation:
        return Generation(first=first, owned=owned)

    def _current_info(self, pid: int) -> Generation | None:
        generation = self.generation_of.get(pid)
        if generation is None:
            return None
        return self.generation_info.get((pid, generation))

    def _is_current(self, pid: int, info: Generation) -> bool:
        return self._current_info(pid) is info

    def _assign_process(self, pid: int, info: Generation, process: Process) -> None:
        """Store `process` on this generation. Update the pid slot only when it is current."""
        info.process = process
        if self._is_current(pid, info):
            self.processes[pid] = process

    def _generation_has_exited(self, pid: int) -> bool:
        """Return true when the current generation is a known process that has exited."""
        info = self._current_info(pid)
        return info is not None and info.process is not None and info.exit is not None

    def _bump_generation(self, pid: int) -> None:
        """Move the pid index to the next generation. The old record stays intact."""
        old = self.generation_of.get(pid, 1)
        self.generation_of[pid] = old + 1
        self.processes.pop(pid, None)

    def _no_cache_input(self, bodies: list[str]) -> bool:
        """Return true when an unknown generation records nothing the cache needs.

        Issue #1166. The decision uses the recorded lines only. A missing
        snapshot does not matter. The killed child of `sh -c sleep` opens no
        file, changes no directory, and completes no exec. Strace can show an
        unfinished exec, a resumed exec whose result is unknown, and a kill.
        A completed open, a directory change, a completed exec, or an
        unfinished call with no exit is not in this group.
        """
        saw_exit = False
        for body in bodies:
            if EXIT.fullmatch(body):
                saw_exit = True
                continue
            if TEARDOWN.fullmatch(body) or body.endswith(UNFINISHED_MARK) or PID_CHANGED.search(body):
                continue
            # `= ?` means the process died during exec. That is not a completed exec.
            if body.startswith(("execve(", "<... execve resumed>")) and not re.search(r"= 0\s*$", body):
                continue
            return False
        return saw_exit

    def _start_new_generation(self, pid: int) -> None:
        """Point the pid at a new generation. The exited record keeps its state.

        The buffer, unfinished syscall text, identity, and working directory
        stay on the generation that exited. Do not apply them to the next one.
        """
        self._bump_generation(pid)
        self.fork_states.pop(pid, None)

    def _retire_closed(self, pid: int) -> None:
        """Keep a closed unknown generation out of the next generation."""
        self._bump_generation(pid)

    def _remember_generation(self, pid: int) -> Generation:
        """Bind this unknown generation to the clone calls that can create it.

        Strace serializes lines. A child's first event cannot precede the entry
        of the clone that created it. A clone that already returned cannot
        create a generation that starts later. A bare `= ?` can still be the
        creator, so that call stays eligible.
        """
        generation = self.generation_of.setdefault(pid, 1)
        key = (pid, generation)
        info = self.generation_info.get(key)
        if info is None:
            eligible = {
                call.id for call in self.clone_calls.values()
                if call.phase in (CloneState.IN_FLIGHT, CloneState.UNKNOWN_CHILD)
                and call.entry < self.line_no
            }
            info = self._blank_generation(self.line_no)
            info.eligible = eligible
            self.generation_info[key] = info
        return info

    def _mark_exit(self, pid: int) -> None:
        generation = self.generation_of.get(pid)
        if generation is None:
            return
        info = self.generation_info.get((pid, generation))
        if info is not None and info.exit is None:
            info.exit = self.line_no

    def _clone_by_entry(self, parent: int) -> CloneCall | None:
        for call in self.clone_calls.values():
            if call.parent == parent and call.entry == self.line_no:
                return call
        return None

    def _begin_clone(self, parent: int, state: Process | None, parent_info: Generation,
                     *, hold: bool) -> CloneCall:
        """Register one clone call. `hold` keeps it as the parent's open call."""
        call = self._clone_by_entry(parent)
        if call is None:
            clone_id = self.next_clone_id
            self.next_clone_id += 1
            call = CloneCall(id=clone_id, parent=parent, entry=self.line_no,
                             saved=state, phase=CloneState.IN_FLIGHT, slot=parent_info)
            self.clone_calls[clone_id] = call
            # A buffered parent records this call before replay. Bind generations
            # that already started after this entry.
            for info in self.generation_info.values():
                if info.owned or info.blocked:
                    continue
                if call.entry < info.first and (info.exit is None or call.entry <= info.exit):
                    info.eligible.add(clone_id)
        else:
            if call.saved is None and state is not None:
                call.saved = state
            call.slot = parent_info
        if hold:
            parent_info.open_clone = call.id
        return call

    def _clear_open_clone(self, call: CloneCall) -> None:
        slot = call.slot
        if slot is not None and slot.open_clone == call.id:
            slot.open_clone = None

    def _discard_creator(self, call: CloneCall, *, keep_pid: int | None) -> None:
        for (pid, _generation), info in self.generation_info.items():
            if pid != keep_pid:
                info.eligible.discard(call.id)

    def _mark_returned(self, call: CloneCall, child: int) -> None:
        """A returned clone created one pid. It is not a creator of any other pid."""
        call.phase = CloneState.RETURNED
        call.child = child
        self._clear_open_clone(call)
        self._discard_creator(call, keep_pid=child)

    def _mark_failed(self, call: CloneCall) -> None:
        """A failed clone created no child. Drop the interrupted-fork snapshot."""
        call.phase = CloneState.FAILED
        call.child = None
        self._clear_open_clone(call)
        self.fork_states.pop(call.parent, None)
        self._discard_creator(call, keep_pid=None)

    def _mark_unknown(self, call: CloneCall) -> None:
        """The child pid is unknown. The call can still be that child's creator."""
        call.phase = CloneState.UNKNOWN_CHILD
        call.child = None
        self._clear_open_clone(call)
        for (pid, _generation), info in list(self.generation_info.items()):
            if call.id not in info.eligible or info.owned or info.accepted:
                continue
            claim = info.deferred
            if claim is None or claim.id == call.id:
                continue
            info.deferred = None
            info.blocked = True
            self._reject_claim(claim.parent, pid)

    def _unsettled_creators(self, info: Generation, call: CloneCall) -> bool:
        """Return true when another in-flight clone can still create this generation."""
        for clone_id in info.eligible:
            if clone_id == call.id:
                continue
            other = self.clone_calls.get(clone_id)
            if other is not None and other.phase == CloneState.IN_FLIGHT:
                return True
        return False

    def _has_unknown_creator(self, info: Generation, call: CloneCall) -> bool:
        for clone_id in info.eligible:
            if clone_id == call.id:
                continue
            other = self.clone_calls.get(clone_id)
            if other is not None and other.phase == CloneState.UNKNOWN_CHILD:
                return True
        return False

    def _deferred_conflict(self, call: CloneCall, child: int) -> Generation | None:
        """Return a generation that a late result and this result both claim."""
        for (pid, _generation), info in self.generation_info.items():
            if pid != child:
                continue
            deferred = info.deferred
            if deferred is None or deferred.id == call.id:
                continue
            if info.blocked or info.owned:
                continue
            if call.id in info.eligible or (
                info.exit is None and info is self._current_info(child)
            ):
                return info
        return None

    def _reject_claim(self, parent: int, child: int) -> None:
        """Fail a second result that claims a generation. Do not change its process."""
        self.errors += 1
        self.emit({"event": "unbound-clone", "pid": child, "parent": parent,
                   "reason": "The clone result does not name one generation"})

    def _competing_generation(self, child: int, current: Generation) -> bool:
        """Return true when another generation of `child` still has no creator."""
        for (pid, _generation), info in self.generation_info.items():
            if pid == child and info is not current and not info.owned:
                return True
        return False

    def _eligible_generations(self, call: CloneCall, child: int) -> list[Generation]:
        """Return generations of `child` that this clone call can still own.

        The clone entry is before the generation's first event. The generation
        does not exit before that entry. A blocked generation stays unowned.
        """
        found = []
        for (pid, _generation), info in self.generation_info.items():
            if pid != child or info.blocked or info.owned:
                continue
            if call.id not in info.eligible:
                continue
            if info.exit is not None and info.exit < call.entry:
                continue
            found.append(info)
        return found

    def _defer_exited(self, info: Generation, call: CloneCall) -> bool:
        """An exited generation waits only while another clone is still in flight.

        An unknown child is not a wait. That call can still be the creator, so
        the result fails instead of waiting.
        """
        if self._has_unknown_creator(info, call):
            return False
        return self._unsettled_creators(info, call)

    def _attach_fresh(self, parent: int, child: int, call: CloneCall) -> None:
        """Record a new child that has no buffered generation yet."""
        if call.saved is None:
            self._reject_claim(parent, child)
            return
        generation = self.generation_of.setdefault(child, 1)
        key = (child, generation)
        info = self.generation_info.get(key)
        if info is None:
            info = self._blank_generation(self.line_no)
            self.generation_info[key] = info
        process = replace(call.saved, parent=parent)
        info.first = self.line_no
        info.exit = None
        info.eligible = {call.id}
        info.blocked = False
        info.accepted = False
        info.owned = True
        info.owner = call.id
        info.buffer_closed = False
        info.deferred = None
        info.waiting = []
        info.pending = None
        info.open_clone = None
        self._assign_process(child, info, process)
        info.identity.update(process.identity(), source="journal")
        self.emit({"event": "process", "pid": child, **info.identity})

    def _replay_lines(self, pid: int, info: Generation, lines: list[tuple[int, str]]) -> None:
        """Replay one generation's lines. A bad line reports that line and continues."""
        for original, buffered in lines:
            saved_line = self.line_no
            saved_replay = self._replay
            self.line_no = original - 1
            self._replay = (pid, info)
            try:
                self.consume(buffered)
            except (TraceError, ValueError, SyntaxError, IndexError, KeyError, OSError) as error:
                self._report_trace_error(buffered, error, unit=self._process_unit(info), unit_known=True)
            finally:
                self.line_no = saved_line
                self._replay = saved_replay

    def _adopt_generation(self, parent: int, child: int, call: CloneCall, info: Generation) -> None:
        """Replay one certain generation under the clone's parent.

        Write only that generation's record. A later generation keeps its unit.
        """
        if info.owned and info.owner != call.id:
            self._reject_claim(parent, child)
            return
        if call.saved is None:
            self._reject_claim(parent, child)
            return
        info.owned = True
        info.owner = call.id
        info.buffer_closed = False
        info.deferred = None
        process = replace(call.saved, parent=parent)
        self._assign_process(child, info, process)
        info.identity.update(process.identity(), source="journal")
        self.emit({"event": "process", "pid": child, **info.identity})
        # Replay at the original line numbers. A clone entry stays before the
        # child events that follow it in the trace.
        lines = list(info.waiting)
        info.waiting = []
        self._replay_lines(child, info, lines)

    def _refuse_clone(self, parent: int, child: int, call: CloneCall, *, attach: bool) -> None:
        """Keep a buffer that this result cannot own, and fail the run."""
        self.errors += 1
        self.emit({"event": "unbound-clone", "pid": child, "parent": parent,
                   "reason": "The clone result does not name one generation"})
        info = self._current_info(child)
        if info is not None and info.exit is None:
            info.blocked = True
            return
        if info is not None and (info.waiting or info.buffer_closed):
            self._retire_closed(child)
        if not attach:
            return
        if self._generation_has_exited(child):
            self._start_new_generation(child)
        self._attach_fresh(parent, child, call)

    def _exited_release_blocked(self, info: Generation, claim: CloneCall, pid: int) -> bool:
        """Return true when an exited generation still has another possible creator."""
        for clone_id in info.eligible:
            if clone_id == claim.id:
                continue
            other = self.clone_calls.get(clone_id)
            if other is None:
                return True
            if other.phase in (CloneState.IN_FLIGHT, CloneState.UNKNOWN_CHILD):
                return True
            if other.phase == CloneState.RETURNED and other.child == pid:
                return True
        return False

    def _release_deferred(self) -> None:
        """Adopt a late result after every other in-flight creator is ruled out."""
        if self._releasing:
            return
        self._releasing = True
        try:
            while True:
                chosen: tuple[int, Generation, CloneCall] | None = None
                for (pid, _generation), info in list(self.generation_info.items()):
                    claim = info.deferred
                    if claim is None or info.owned or info.blocked or info.accepted:
                        continue
                    if self._unsettled_creators(info, claim):
                        continue
                    if self._has_unknown_creator(info, claim):
                        continue
                    if self._competing_generation(pid, info):
                        continue
                    if info.exit is not None and self._exited_release_blocked(info, claim, pid):
                        continue
                    chosen = (pid, info, claim)
                    break
                if chosen is None:
                    return
                pid, info, claim = chosen
                info.deferred = None
                info.eligible.add(claim.id)
                self._adopt_generation(claim.parent, pid, claim, info)
        finally:
            self._releasing = False

    def _resolve_clone(self, parent: int, child: int, call: CloneCall) -> None:
        """Adopt pid `child` only when one generation has a certain creator.

        A live generation has one creator. The result names that creator.
        An exited generation waits only for another in-flight clone.
        A bare `= ?` does not reach this method. The clone stays an unknown child.
        A second result that claims an owned generation fails the run.
        """
        try:
            self._resolve_clone_body(parent, child, call)
        finally:
            self._release_deferred()

    def _resolve_clone_body(self, parent: int, child: int, call: CloneCall) -> None:
        self._mark_returned(call, child)
        conflict = self._deferred_conflict(call, child)
        if conflict is not None:
            conflict.deferred = None
            conflict.blocked = True
            self._reject_claim(parent, child)
            return
        found = self._eligible_generations(call, child)
        if len(found) == 1:
            info = found[0]
            # A live pid has not been reused. This result names that generation.
            # When another in-flight call can create an exited generation, wait.
            live = info.exit is None
            sole = info.eligible == {call.id}
            # This generation recorded no cache input. There is nothing to adopt.
            if info.accepted:
                return
            if live or sole:
                self._adopt_generation(parent, child, call, info)
                return
            if self._defer_exited(info, call):
                info.deferred = call
                return
        if found:
            for info in found:
                info.blocked = True
            self._refuse_clone(parent, child, call, attach=False)
            return
        info = self._current_info(child)
        if info is not None and info.exit is None:
            # Strace can print the completed clone after the child has run.
            # The printed line is then after the first event.
            if info.owned:
                if info.owner != call.id:
                    self._reject_claim(parent, child)
                return
            if info.blocked or info.accepted or self._competing_generation(child, info):
                self._refuse_clone(parent, child, call, attach=False)
                return
            # Another in-flight clone can still be the creator. Do not emit yet.
            # An unknown child does not hold this generation.
            if self._unsettled_creators(info, call):
                info.deferred = call
                return
            info.eligible.add(call.id)
            self._adopt_generation(parent, child, call, info)
            return
        if info is not None and (info.waiting or info.buffer_closed):
            self._refuse_clone(parent, child, call, attach=True)
            return
        # A known exit frees the pid for a new generation before the preset check.
        # The check still rejects a live preset or the root pid with no generation.
        if self._generation_has_exited(child):
            self._start_new_generation(child)
        if child in self.processes or child == self.root_pid:
            self._reject_claim(parent, child)
            return
        self._attach_fresh(parent, child, call)

    def consume(self, line: str) -> None:
        match = LINE.fullmatch(line)
        if not match:
            return
        pid, name, body = int(match[1]), match[2], match[3]
        self.line_no += 1
        if self._replay is not None and pid == self._replay[0]:
            info = self._replay[1]
            if name:
                info.identity["comm"] = name
            self._apply_body(pid, info, body)
            return
        self.generation_of.setdefault(pid, 1)
        if self._generation_has_exited(pid):
            if not body.startswith("<... "):
                self._start_new_generation(pid)
        else:
            current = self._current_info(pid)
            if current is not None and current.buffer_closed and not body.startswith("<... "):
                self._retire_closed(pid)
        info = self._current_info(pid)
        if info is None and pid in self.processes:
            # A preset process is owned before its first line. A clone cannot take it.
            info = self._blank_generation(self.line_no, owned=True)
            info.process = self.processes[pid]
            self.generation_info[(pid, self.generation_of[pid])] = info
        if info is not None and info.process is not None:
            if name:
                info.identity["comm"] = name
            self._apply_body(pid, info, body)
            return
        if self.root_pid is None and not self.processes:
            info = self._blank_generation(self.line_no, owned=True)
            process = Process(str(self.workspace))
            info.process = process
            self.generation_info[(pid, self.generation_of[pid])] = info
            self.processes[pid] = process
            self.root_pid = pid
            if name:
                info.identity["comm"] = name
            self._apply_body(pid, info, body)
            return
        info = self._remember_generation(pid)
        if name:
            info.identity["comm"] = name
        self._buffer_unknown(pid, info, body, line)

    def _register_buffered_clone(self, pid: int, info: Generation, body: str) -> None:
        """Record a clone a buffered parent makes, before replay fills its process."""
        if body.startswith("<... "):
            return
        unfinished = body.endswith(UNFINISHED_MARK)
        text = body[: -len(UNFINISHED_MARK)] if unfinished else body
        if not CLONE_CALL.match(text):
            return
        self._begin_clone(pid, None, info, hold=unfinished)

    def _buffer_unknown(self, pid: int, info: Generation, body: str, line: str) -> None:
        """Keep an event whose generation has no reported parent yet."""
        identity = info.identity
        if not info.waiting and self.inspect_process is not None:
            identity.update(self.inspect_process(pid))
            self.emit({"event": "process", "pid": pid, **identity})
        if body.startswith("execve(") and body.endswith("= 0"):
            executable, end = string_at(body)
            arguments, _ = array_at(body, end)
            identity.update(exe=executable, cmdline={"arguments": "<redacted>",
                                                     "argument_count": max(0, len(arguments) - 1)})
            self.emit({"event": "process", "pid": pid, **identity})
        self._register_buffered_clone(pid, info, body)
        bodies = [LINE.fullmatch(item)[3] for _line_no, item in info.waiting]
        if EXIT.fullmatch(body) and self._no_cache_input(bodies + [body]):
            # A dying thread can have no reported clone result. The same
            # rule covers the killed child of `sh -c sleep` (issue #1166).
            # The trace is an unfinished exec, a resumed exec whose result
            # is unknown, and the kill. None of those lines records a file
            # the cache needs. A completed open, a directory change, or a
            # completed exec stays queued. The next event for this pid is
            # a new generation, so this identity does not cross.
            teardown = [item for item in bodies if TEARDOWN.fullmatch(item)]
            event = {"event": "unattributed-exit", "pid": pid, **identity,
                     "teardown_events": len(teardown),
                     "observed_teardown": teardown,
                     "termination": body}
            unfinished = [item for item in bodies if item.endswith(UNFINISHED_MARK) or PID_CHANGED.search(item)]
            if unfinished:
                event["unfinished_events"] = unfinished
            self.emit(event)
            info.exit = self.line_no
            info.accepted = True
            info.waiting = []
            self._bump_generation(pid)
            return
        info.waiting.append((self.line_no, line))
        if EXIT.fullmatch(body):
            self._mark_exit(pid)
            info.buffer_closed = True

    def _apply_body(self, pid: int, info: Generation, body: str) -> None:
        """Apply one strace line to the generation record in `info`.

        The unfinished marker counts only at the end of a line.
        A quoted copy of that marker does not start an unfinished call.
        """
        if EXIT.fullmatch(body):
            self._apply_exit(pid, info)
            return
        superseded = SUPERSEDED.fullmatch(body)
        if superseded:
            self._supersede(pid, info, int(superseded[1]))
            return
        changed = PID_CHANGED.fullmatch(body)
        if changed:
            self._pid_changed(info, changed[1])
            return
        # The marker counts only at the end of the line. The form
        # `<... NAME resumed> <unfinished ...>) = ?` does not end with it.
        if body.endswith(UNFINISHED_MARK):
            self._apply_unfinished(pid, info, body)
            return
        resumed = RESUME_LINE.fullmatch(body)
        if resumed:
            self._apply_resume(pid, info, resumed[1], resumed[2])
            return
        if body.startswith("--- "):
            return
        if info.pending:
            raise TraceError("A new call arrived while another call is pending")
        self._apply_complete(pid, info, body, from_resume=False)

    def _apply_exit(self, pid: int, info: Generation) -> None:
        """End this generation. An in-flight clone becomes an unknown child."""
        open_id = info.open_clone
        if open_id is not None:
            call = self.clone_calls.get(open_id)
            if call is not None and call.phase == CloneState.IN_FLIGHT:
                self._mark_unknown(call)
        info.pending = None
        info.open_clone = None
        if self._is_current(pid, info):
            fork = self.fork_states.pop(pid, None)
            if fork is not None:
                event = {"event": "interrupted-fork", "pid": pid, **fork.identity(),
                         "comm": info.identity.get("comm")}
                self.interrupted_forks.append(event)
                self.emit(event)
            self._mark_exit(pid)
        elif info.exit is None:
            info.exit = self.line_no

    def _pid_changed(self, info: Generation, prefix: str) -> None:
        """Save an execve that Linux moved onto the thread-group leader."""
        if info.pending:
            raise TraceError("A new call arrived while another call is pending")
        info.pending = prefix

    def _supersede(self, leader: int, leader_info: Generation, thread: int) -> None:
        """Move a non-leader execve onto the leader, or fail the run.

        Linux switches the execve thread to the leader pid. Strace then prints
        this line on the leader and resumes the execve there.
        """
        thread_info = self._current_info(thread)
        prefix = None if thread_info is None else thread_info.pending
        thread_process = None if thread_info is None else thread_info.process
        if thread_process is None:
            thread_process = self.processes.get(thread)
        leader_process = leader_info.process
        if leader_process is None:
            leader_process = self.processes.get(leader)
        shared = (
            prefix is not None
            and prefix.startswith("execve(")
            and thread_process is not None
            and leader_process is not None
            and thread_process.parent == leader
        )
        if thread_info is not None:
            open_id = thread_info.open_clone
            if open_id is not None:
                call = self.clone_calls.get(open_id)
                if call is not None and call.phase == CloneState.IN_FLIGHT:
                    self._mark_unknown(call)
            thread_info.pending = None
            thread_info.open_clone = None
            self.fork_states.pop(thread, None)
            if thread_info.exit is None:
                thread_info.exit = self.line_no
            if self._is_current(thread, thread_info):
                self._bump_generation(thread)
        open_id = leader_info.open_clone
        if open_id is not None:
            call = self.clone_calls.get(open_id)
            if call is not None and call.phase == CloneState.IN_FLIGHT:
                self._mark_unknown(call)
        leader_info.pending = None
        leader_info.open_clone = None
        if not shared:
            raise TraceError("An execve pid switch has no shared owner")
        leader_info.pending = prefix
        leader_info.exec_switch = True

    def _apply_unfinished(self, pid: int, info: Generation, body: str) -> None:
        if info.pending:
            raise TraceError("A new call arrived while another call is pending")
        info.pending = body[: -len(UNFINISHED_MARK)]
        if not CLONE_CALL.match(info.pending):
            return
        state = None if info.process is None else replace(info.process)
        if self._is_current(pid, info) and state is not None:
            self.fork_states[pid] = state
        self._begin_clone(pid, state, info, hold=True)

    def _apply_resume(self, pid: int, info: Generation, name: str, rest: str) -> None:
        """Join a resume to the saved call, or fail when the join is not certain."""
        if not info.pending:
            # The exit dropped the unfinished text, or the trace never saved the
            # call. A successful result is evidence. An unknown or failed result
            # is not.
            if self._succeeded_result(rest):
                raise TraceError("A resumed read has no saved call")
            return
        if name != operation_name(info.pending):
            raise TraceError("A resumed call does not match the pending call")
        joined = info.pending + rest
        if self._open_paths_conflict(info.pending, joined, pid):
            error = TraceError("A resumed path does not match the pending path")
            error.detail = self._path_conflict_note(info.pending, joined)
            raise error
        info.pending = None
        switched = info.exec_switch
        info.exec_switch = False
        if switched and joined.startswith("execve(") and not re.search(r"= 0\s*$", joined):
            raise TraceError("An execve pid switch did not return success")
        self._apply_complete(pid, info, joined, from_resume=True)

    def _succeeded_result(self, text: str) -> bool:
        """Return true for `= 0` or `= N`. A failure or `= ?` is not a success."""
        return re.search(r"= (?:0|\d+)(?:\s|$|<)", text) is not None

    def _path_conflict_note(self, pending: str, joined: str) -> str:
        """Return the two path strings for one conflict, each cut to 160 characters."""
        try:
            literal, _end = string_at(pending)
        except TraceError:
            literal = "?"
        resolved = yy_result_path(joined)
        opened = "?" if resolved is None else resolved[1]
        def clip(text: str) -> str:
            text = text.replace("\n", " ")
            return text if len(text) <= 160 else text[:160] + "..."
        return f"{clip(literal)} -> {clip(opened)}"

    def _open_paths_conflict(self, pending: str, joined: str, pid: int) -> bool:
        """Return true when an open argument and its result name two files.

        Strace prints the path argument and, after `-yy`, the path it resolved.
        A symbolic link uses two strings for one file. `/proc/self` and
        `/proc/thread-self` print as the traced pid. Those forms are one call.
        """
        if not pending.startswith(("open(", "openat(", "openat2(")):
            return False
        resolved = yy_result_path(joined)
        if resolved is None:
            return False
        try:
            literal, _end = string_at(pending)
        except TraceError:
            return False
        _descriptor, opened = resolved
        if not literal.startswith("/") or not opened.startswith("/"):
            # `pipe:[inode]` and `socket:[inode]` name a kernel object.
            # They are not a second file path.
            return False
        if self._is_descriptor_path(literal, pid):
            return False
        return not self._same_resolved_path(literal, opened, pid)

    def _is_descriptor_path(self, literal: str, pid: int) -> bool:
        """Return true for a path that names a process descriptor.

        `/proc/self/exe` and `/proc/self/fd/N` print as the file they name.
        `/dev/fd/N` is the same kind of path.
        """
        path = os.path.normpath(literal)
        if path in {f"/proc/{pid}/exe", "/proc/self/exe"}:
            return True
        for prefix in (
            f"/proc/{pid}/fd/",
            "/proc/self/fd/",
            "/proc/thread-self/fd/",
            "/dev/fd/",
        ):
            if path.startswith(prefix) and path.removeprefix(prefix).isdigit():
                return True
        return False

    def _same_resolved_path(self, literal: str, opened: str, pid: int) -> bool:
        """Return true when both strings name one file for this pid."""
        literal_path = os.path.normpath(literal)
        opened_path = os.path.normpath(opened)
        if literal_path == opened_path:
            return True
        if literal_path == "/proc/self" or literal_path.startswith("/proc/self/"):
            # The number is the thread id or the process id. Strace prints either one.
            suffix = literal_path.removeprefix("/proc/self")
            if re.fullmatch(rf"/proc/\d+{re.escape(suffix)}", opened_path):
                return True
        thread_prefix = "/proc/thread-self/"
        if literal_path.startswith(thread_prefix):
            suffix = literal_path.removeprefix(thread_prefix)
            if re.fullmatch(rf"/proc/\d+/task/\d+/{re.escape(suffix)}", opened_path):
                return True
        try:
            return os.path.realpath(literal_path) == os.path.realpath(opened_path)
        except OSError:
            return False

    def _apply_complete(self, pid: int, info: Generation, body: str, *, from_resume: bool) -> None:
        if CLONE_CALL.match(body):
            self._apply_clone_result(pid, info, body, from_resume=from_resume)
            return
        process = info.process
        if process is None:
            return
        if body.startswith("chdir(") and body.endswith("= 0"):
            directory, _ = string_at(body)
            process.cwd = str(Path(process.cwd) / directory)
            return
        if body.startswith("execve(") and re.search(r"= 0\s*$", body):
            self.consume_exec(pid, process, info.identity, body)
            return
        if not body.startswith(("open(", "openat(", "openat2(")):
            return
        result = re.search(r"= \d+<", body)
        resolved = yy_result_path(body)
        if result is None or resolved is None:
            return
        _, filename_end = string_at(body)
        flags = body[filename_end:result.start()]
        if re.search(r"\bO_DIRECTORY\b", flags):
            return
        access = re.search(r"\bO_(RDONLY|WRONLY|RDWR)\b", flags)
        if access is None:
            raise TraceError("Unknown file access mode in an input trace")
        _descriptor, opened = resolved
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

    def _apply_clone_result(self, pid: int, info: Generation, body: str, *, from_resume: bool) -> None:
        """Apply one clone result. A one-line call does not read `open_clone`."""
        child_match = CHILD_PID.search(body)
        failed = FAILED_CLONE.search(body) is not None
        unknown = not failed and UNKNOWN_RESULT.search(body) is not None
        state = None if info.process is None else replace(info.process)
        if from_resume:
            call = self.clone_calls.get(info.open_clone) if info.open_clone else None
            if call is None:
                call = self._begin_clone(pid, state, info, hold=False)
        else:
            call = self._begin_clone(pid, state, info, hold=False)
        if call.phase != CloneState.IN_FLIGHT:
            return
        if child_match:
            self.fork_states.pop(pid, None)
            self._resolve_clone(pid, int(child_match[1]), call)
            return
        if failed:
            self._mark_failed(call)
            return
        self._mark_unknown(call)

    def consume_exec(self, pid: int, process: Process, identity: dict, body: str) -> None:
        executable, end = string_at(body)
        arguments, end = array_at(body, end)
        environment, _ = array_at(body, end)
        process.exe = executable
        process.argument_count = max(0, len(arguments) - 1)
        identity.update(process.identity(), source="journal")
        self.emit({"event": "process", "pid": pid, **identity})

        env = dict(item.split("=", 1) for item in environment if "=" in item)
        if pid == self.root_pid and env.get("CARGO_HOME"):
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
            line = raw.decode("utf-8", errors="surrogateescape").rstrip("\n")
            try:
                self.consume(line)
            except (TraceError, ValueError, SyntaxError, IndexError, KeyError, OSError) as error:
                self._report_trace_error(line, error, unit=None, raw=raw)
        self._fail_unresolved_deferred()
        pending, waiting, retired = self._incomplete_state()
        if pending or waiting or retired:
            self.errors += len(pending) + len(waiting) + len(retired)
            event = {"event": "incomplete-processes",
                     "pending": pending,
                     "waiting": list(waiting),
                     "waiting_processes": waiting,
                     "interrupted_forks": self.interrupted_forks}
            if retired:
                event["retired"] = retired
            self.emit(event)
        self.emit({"event": "complete", "errors": self.errors})

    def _process_unit(self, info: Generation) -> str | None:
        process = info.process
        return None if process is None else process.unit

    def _reported_unit(self, pid: int) -> str | None:
        info = self._current_info(pid)
        process = None if info is None else info.process
        if process is None:
            process = self.processes.get(pid)
        return None if process is None else process.unit

    def _line_pid_operation(self, line: str) -> tuple[int | None, str]:
        match = LINE.fullmatch(line)
        if not match:
            return None, "unknown"
        pid = int(match[1])
        body = match[3]
        resumed = RESUME_LINE.fullmatch(body)
        if resumed:
            return pid, resumed[1]
        named = re.match(r"(\w+|\?\?\?)\(", body)
        if named:
            return pid, named[1]
        return pid, "unknown"

    def _report_trace_error(self, line: str, error: Exception, *,
                            unit: str | None, raw: bytes | None = None,
                            unit_known: bool = False) -> None:
        """Record one sanitized trace error for `line`.

        A raw line can contain credentials. Record no argument and no environment value.
        An executable under the traced target has no credential, so keep that relative path.
        """
        self.errors += 1
        pid, operation = self._line_pid_operation(line)
        if not unit_known and unit is None and pid is not None:
            unit = self._reported_unit(pid)
        event = {"event": "trace-error", "pid": pid, "operation": operation, "unit": unit,
                 "reason": str(error) if isinstance(error, TraceError) else type(error).__name__}
        detail = getattr(error, "detail", None)
        if isinstance(detail, str) and detail:
            event["detail"] = detail
        if raw is None:
            raw = line.encode("utf-8", errors="surrogateescape")
        relative = self.executable_in_target(raw)
        if relative is not None:
            event["path"] = relative
        self.emit(event)

    def _fail_unresolved_deferred(self) -> None:
        """Fail a late clone claim that never learned its creator."""
        for (pid, _generation), info in list(self.generation_info.items()):
            claim = info.deferred
            if claim is None or info.owned or info.accepted:
                continue
            info.deferred = None
            info.blocked = True
            self._reject_claim(claim.parent, pid)

    def _incomplete_state(self) -> tuple[dict, dict, list]:
        """Return unfinished calls, current buffers, and closed buffers still unowned."""
        pending = {}
        waiting = {}
        current = set()
        for pid, generation in self.generation_of.items():
            info = self.generation_info.get((pid, generation))
            if info is None:
                continue
            current.add((pid, generation))
            if info.pending:
                process = info.process
                pending[pid] = {"unit": None if process is None else process.unit,
                                "operation": operation_name(info.pending)}
            if info.waiting and not info.accepted:
                waiting[pid] = info.identity
        retired = []
        for key, info in self.generation_info.items():
            if key in current or info.accepted or info.owned or not info.waiting:
                continue
            retired.append(key[0])
        return pending, waiting, retired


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
