"""Drift check: lazy statics in workspace sources use `ProcessTable` (#1335).

The server charges each allocation to the request that makes it, and a
finished request must own no live bytes. A raw `LazyLock` or `OnceLock`
static is built by the first request that reads it, and stays charged to
that request. `jbotci_process_table::ProcessTable` builds outside every
request account. This check finds raw lazy statics in `crates/*/src` and
`apps/*/src`. It is a cheap text search, not a proof: review still owns
unusual constructs.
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

# A raw lazy static that must stay raw, as `path::NAME`, with the reason.
ALLOWLIST = {
    "apps/jbotci-server/src/main.rs::RAW": (
        "test control: shows that a raw lazy static stays charged, so the "
        "ProcessTable test can tell the two apart"
    ),
}


def raw_lazy_statics() -> list[str]:
    found: list[str] = []
    for pattern in ("crates/*/src/**/*.rs", "apps/*/src/**/*.rs"):
        for path in sorted(REPO_ROOT.glob(pattern)):
            relative = path.relative_to(REPO_ROOT)
            if any(relative.is_relative_to(crate) for crate in EXEMPT_CRATES):
                continue
            text = path.read_text(encoding="utf-8")
            for match in RAW_LAZY_STATIC.finditer(text):
                line = text.count("\n", 0, match.start()) + 1
                found.append(f"{relative.as_posix()}::{match.group('name')}:{line}")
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

    def test_every_allowlist_entry_still_exists(self) -> None:
        present = {entry.rsplit(":", 1)[0] for entry in raw_lazy_statics()}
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


if __name__ == "__main__":
    unittest.main()
