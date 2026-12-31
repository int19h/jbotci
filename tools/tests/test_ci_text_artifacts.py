import io
import json
from pathlib import Path
import tempfile
import unittest

from tools.ci_text_artifacts import select_artifacts


class TextArtifactTests(unittest.TestCase):
    def test_selects_one_of_each_and_rejects_missing_or_duplicate(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            records = []
            for name in ("xtask-full", "tree_parity", "blocks_grammar_order"):
                path = root / (name + ".bin")
                path.write_bytes(name.encode())
                records.append({
                    "reason": "compiler-artifact", "executable": str(path),
                    "manifest_path": "/repo/xtask-full/Cargo.toml",
                    "target": {"name": name, "kind": ["bin" if name == "xtask-full" else "test"]},
                    "profile": {"test": name != "xtask-full"},
                })
            encode = lambda values: io.StringIO("\n".join(map(json.dumps, values)))
            select_artifacts(encode(records), root / "out")
            for name in ("xtask-full", "tree_parity", "blocks_grammar_order"):
                self.assertEqual((root / "out" / name).read_bytes(), name.encode())
            with self.assertRaises(ValueError):
                select_artifacts(encode(records[:-1]), root / "missing")
            duplicate = dict(records[0], executable=str(root / "other.bin"))
            with self.assertRaises(ValueError):
                select_artifacts(encode(records + [duplicate]), root / "duplicate")
