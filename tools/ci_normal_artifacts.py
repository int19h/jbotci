"""Select the root and jvozba test executables from a workspace build."""

import json
from pathlib import Path
import shutil
import sys


PACKAGES = {"jbotci-workspace": "workspace", "jbotci-jvozba": "jvozba"}


def select_artifacts(stream, metadata, destination):
    packages = {p["id"]: p for p in metadata["packages"] if p["name"] in PACKAGES}
    if {p["name"] for p in packages.values()} != set(PACKAGES):
        raise ValueError("expected both normal test packages")
    expected = {}
    for package_id, package in packages.items():
        group = PACKAGES[package["name"]]
        for target in package["targets"]:
            if target["test"] and set(target["kind"]) & {"lib", "bin", "test", "example"}:
                key = (package_id, target["name"], tuple(target["kind"]))
                expected[key] = (group, target["name"])
    if len(set(expected.values())) != len(expected):
        raise ValueError("test targets have duplicate destination names")
    selected = {key: set() for key in expected}
    for line in stream:
        message = json.loads(line)
        if message.get("reason") != "compiler-artifact" or not message.get("executable"):
            continue
        if not message["profile"]["test"]:
            continue
        target = message["target"]
        key = (message["package_id"], target["name"], tuple(target["kind"]))
        if key in selected:
            selected[key].add(Path(message["executable"]))
    for key, paths in selected.items():
        if len(paths) != 1:
            raise ValueError(f"expected one executable for {key}, got {len(paths)}")
    for key, paths in selected.items():
        group, name = expected[key]
        folder = destination / group
        folder.mkdir(parents=True, exist_ok=True)
        shutil.copy2(next(iter(paths)), folder / name)


def main():
    with open(sys.argv[1], encoding="utf-8") as stream, open(sys.argv[2], encoding="utf-8") as meta:
        select_artifacts(stream, json.load(meta), Path(sys.argv[3]))


if __name__ == "__main__":
    main()
