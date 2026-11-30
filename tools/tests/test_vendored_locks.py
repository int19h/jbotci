from __future__ import annotations

import pathlib
import tomllib
import unittest


REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
ROOT_LOCK = REPO_ROOT / "Cargo.lock"
VENDORED_ANNOTATE_SNIPPETS_LOCK = (
    REPO_ROOT / "crates" / "vendor" / "annotate-snippets" / "Cargo.lock"
)


def _packages_by_name(lock_path: pathlib.Path) -> dict[str, set[tuple[str, str | None, str | None]]]:
    with lock_path.open("rb") as handle:
        data = tomllib.load(handle)
    packages: dict[str, set[tuple[str, str | None, str | None]]] = {}
    for pkg in data["package"]:
        packages.setdefault(pkg["name"], set()).add(
            (pkg["version"], pkg.get("source"), pkg.get("checksum"))
        )
    return packages


class VendoredLockTests(unittest.TestCase):
    def test_vendored_annotate_snippets_lock_matches_workspace_shared_packages(self) -> None:
        root_packages = _packages_by_name(ROOT_LOCK)
        vendored_packages = _packages_by_name(VENDORED_ANNOTATE_SNIPPETS_LOCK)

        shared_names = sorted(root_packages.keys() & vendored_packages.keys())
        self.assertTrue(shared_names, "expected shared packages between root and vendored locks")
        for expected in ("annotate-snippets", "anstyle", "memchr", "unicode-width"):
            self.assertIn(expected, shared_names)

        mismatches: list[str] = []
        for name in shared_names:
            for entry in sorted(vendored_packages[name]):
                if entry not in root_packages[name]:
                    mismatches.append(
                        f"{name}: vendored has {entry}, root has {sorted(root_packages[name])}"
                    )

        self.assertEqual(
            mismatches,
            [],
            "vendored annotate-snippets Cargo.lock drifted from root Cargo.lock:\n"
            + "\n".join(mismatches),
        )


if __name__ == "__main__":
    unittest.main()
