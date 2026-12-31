import io
import json
from pathlib import Path
import tempfile
import unittest

from tools.ci_normal_artifacts import select_artifacts


class NormalArtifactTests(unittest.TestCase):
    def test_all_targets_are_selected_and_missing_or_duplicate_fails(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            packages = []
            records = []
            for package, targets in (("jbotci-workspace", (("jbotci_workspace", "lib"),
                                                            ("fixture_suite", "test"),
                                                            ("workspace_cli", "bin"))),
                                     ("jbotci-jvozba", (("jbotci_jvozba", "lib"),))):
                metadata_targets = []
                for name, target_kind in targets:
                    kind = [target_kind]
                    metadata_targets.append({"name": name, "kind": kind, "test": True})
                    path = root / (name + ".bin")
                    path.write_text(name)
                    records.append({"reason": "compiler-artifact", "package_id": package,
                                    "target": {"name": name, "kind": kind},
                                    "profile": {"test": True}, "executable": str(path)})
                packages.append({"id": package, "name": package, "targets": metadata_targets})
            metadata = {"packages": packages}
            encode = lambda rows: io.StringIO("\n".join(map(json.dumps, rows)))
            select_artifacts(encode(records), metadata, root / "out")
            self.assertEqual((root / "out/workspace/fixture_suite").read_text(), "fixture_suite")
            self.assertEqual((root / "out/workspace/workspace_cli").read_text(), "workspace_cli")
            self.assertEqual((root / "out/jvozba/jbotci_jvozba").read_text(), "jbotci_jvozba")
            with self.assertRaises(ValueError):
                select_artifacts(encode(records[:-1]), metadata, root / "missing")
            duplicate = dict(records[0], executable=str(root / "other"))
            with self.assertRaises(ValueError):
                select_artifacts(encode(records + [duplicate]), metadata, root / "duplicate")
            packages[0]["targets"].append({"name": "fixture_suite", "kind": ["bin"], "test": True})
            with self.assertRaises(ValueError):
                select_artifacts(encode(records), metadata, root / "name_collision")
