"""Drift check: process state in workspace sources builds outside requests (#1335).

The server charges each allocation to the request that makes it, and a
finished request must own no live bytes. Two forms of process state are
built by the first request that reads them, and stay charged to that
request:

- a raw `LazyLock` or `OnceLock` static;
- a `thread_local!` entry whose initialiser is not `const`. A pooled
  thread builds it inside the first request that it runs.

`jbotci_process_table::ProcessTable` builds a static outside every request
account, and `jbotci_process_table::build_outside_request` does the same for
a `thread_local!` initialiser. This check finds both raw forms in
`crates/*/src` and `apps/*/src`. It is a cheap text search, not a proof:
review still owns unusual constructs.
"""

from __future__ import annotations

import pathlib
import re
import unittest


REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]

RAW_LAZY_STATIC = re.compile(
    r"\bstatic\s+(?P<name>[A-Z_][A-Z0-9_]*)\s*:\s*(?:std::sync::)?(?:LazyLock|OnceLock)\s*<"
)

# The crate that implements ProcessTable holds the only intended OnceLock.
EXEMPT_CRATES = {pathlib.Path("crates/jbotci-process-table")}

# A `thread_local!` initialiser that builds nothing at run time, or builds
# outside every request account.
ALLOWED_THREAD_LOCAL_INIT = re.compile(
    r"(?:const\s*\{|jbotci_process_table::build_outside_request\s*\()"
)

# The brackets that a `thread_local!` body can nest.
CLOSING = {"{": "}", "(": ")", "[": "]"}

# A raw lazy static or a non-const `thread_local!` entry that must stay as
# it is, as `path::NAME`, with the reason.
ALLOWLIST = {
    "apps/jbotci-server/src/main.rs::RAW": (
        "test control: shows that a raw lazy static stays charged, so the "
        "ProcessTable test can tell the two apart"
    ),
}


def workspace_sources() -> list[tuple[str, str]]:
    sources: list[tuple[str, str]] = []
    for pattern in ("crates/*/src/**/*.rs", "apps/*/src/**/*.rs"):
        for path in sorted(REPO_ROOT.glob(pattern)):
            relative = path.relative_to(REPO_ROOT)
            if any(relative.is_relative_to(crate) for crate in EXEMPT_CRATES):
                continue
            sources.append((relative.as_posix(), path.read_text(encoding="utf-8")))
    return sources


def raw_lazy_statics() -> list[str]:
    found: list[str] = []
    for relative, text in workspace_sources():
        for match in RAW_LAZY_STATIC.finditer(text):
            line = text.count("\n", 0, match.start()) + 1
            found.append(f"{relative}::{match.group('name')}:{line}")
    return found


def matching_close(text: str, start: int) -> int:
    """Return the index after the bracket that closes `text[start]`.

    Line comments and string literals are skipped, so a bracket in them
    does not count.
    """
    expected = [CLOSING[text[start]]]
    index = start + 1
    while expected:
        if text.startswith("//", index):
            index = text.index("\n", index)
            continue
        char = text[index]
        if char == '"':
            index += 1
            while text[index] != '"':
                index += 2 if text[index] == "\\" else 1
        elif char in CLOSING:
            expected.append(CLOSING[char])
        elif char in ")}]":
            if char != expected.pop():
                raise ValueError(f"unbalanced {char!r} at offset {index}")
        index += 1
    return index


def top_level_entries(body: str, offset: int) -> list[tuple[str, int]]:
    """Split a `thread_local!` body at its top-level semicolons.

    Each entry comes with its offset in the file.
    """
    entries: list[tuple[str, int]] = []
    depth = 0
    start = 0
    index = 0
    while index < len(body):
        if body.startswith("//", index):
            index = body.index("\n", index)
            continue
        char = body[index]
        if char in CLOSING:
            depth += 1
        elif char in ")}]":
            depth -= 1
        elif char == ";" and depth == 0:
            entries.append((body[start:index], offset + start))
            start = index + 1
        index += 1
    entries.append((body[start:], offset + start))
    return entries


THREAD_LOCAL = re.compile(r"\bthread_local!\s*[{(]")
THREAD_LOCAL_ENTRY = re.compile(r"\bstatic\s+(?P<name>[A-Z_][A-Z0-9_]*)\s*:")


def lazy_thread_locals_in(relative: str, text: str) -> list[str]:
    """Find `thread_local!` entries whose initialiser runs at first use."""
    found: list[str] = []
    for macro in THREAD_LOCAL.finditer(text):
        open_index = macro.end() - 1
        close_index = matching_close(text, open_index)
        body = text[open_index + 1 : close_index - 1]
        for entry, entry_offset in top_level_entries(body, open_index + 1):
            static = THREAD_LOCAL_ENTRY.search(entry)
            if static is None:
                continue
            initialiser = entry[entry.index("=", static.end()) + 1 :].lstrip()
            if ALLOWED_THREAD_LOCAL_INIT.match(initialiser):
                continue
            line = text.count("\n", 0, entry_offset + static.start()) + 1
            found.append(f"{relative}::{static.group('name')}:{line}")
    return found


def lazy_thread_locals() -> list[str]:
    found: list[str] = []
    for relative, text in workspace_sources():
        found.extend(lazy_thread_locals_in(relative, text))
    return found


class ProcessTableDriftTests(unittest.TestCase):
    def test_workspace_lazy_statics_are_process_tables(self) -> None:
        unexpected = [
            entry for entry in raw_lazy_statics() if entry.rsplit(":", 1)[0] not in ALLOWLIST
        ]
        self.assertEqual(
            unexpected,
            [],
            "use jbotci_process_table::ProcessTable for these statics, or add "
            "them to ALLOWLIST with a reason",
        )

    def test_workspace_thread_locals_build_outside_requests(self) -> None:
        unexpected = [
            entry
            for entry in lazy_thread_locals()
            if entry.rsplit(":", 1)[0] not in ALLOWLIST
        ]
        self.assertEqual(
            unexpected,
            [],
            "give these thread_local! entries a `const { ... }` initialiser, "
            "build them with jbotci_process_table::build_outside_request, or "
            "add them to ALLOWLIST with a reason",
        )

    def test_every_allowlist_entry_still_exists(self) -> None:
        present = {
            entry.rsplit(":", 1)[0] for entry in raw_lazy_statics() + lazy_thread_locals()
        }
        self.assertEqual(sorted(set(ALLOWLIST) - present), [])

    def test_the_pattern_finds_both_raw_forms(self) -> None:
        samples = [
            "static A: LazyLock<u8> = LazyLock::new(|| 1);",
            "pub static B: std::sync::OnceLock<u8> = std::sync::OnceLock::new();",
            "    static C:\n        OnceLock<Vec<u8>> = OnceLock::new();",
        ]
        names = [RAW_LAZY_STATIC.search(sample).group("name") for sample in samples]
        self.assertEqual(names, ["A", "B", "C"])
        self.assertIsNone(
            RAW_LAZY_STATIC.search("static D: ProcessTable<u8> = ProcessTable::new(|| 1);")
        )

    def test_the_thread_local_scan_flags_only_initialisers_run_at_first_use(self) -> None:
        source = """
thread_local! {
    /// A doc comment with a bracket ( and a semicolon;
    static CONST_CELL: Cell<u8> = const { Cell::new(0) };
    static CONST_BLOCK: RefCell<Vec<u8>> = const {
        let empty = Vec::new();
        RefCell::new(empty)
    };
    pub(crate) static TABLE: Options =
        jbotci_process_table::build_outside_request(Options::default);
    static ALLOCATING: RefCell<Vec<u8>> = RefCell::new(Vec::with_capacity(64));
    static TEXT: String = String::from("const { ; }");
}

thread_local!(static PAREN: Vec<u8> = vec![1, 2, 3]);
"""
        self.assertEqual(
            lazy_thread_locals_in("sample.rs", source),
            ["sample.rs::ALLOCATING:11", "sample.rs::TEXT:12", "sample.rs::PAREN:15"],
        )


if __name__ == "__main__":
    unittest.main()
