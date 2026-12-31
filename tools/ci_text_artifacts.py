"""Select the three Cargo artifacts needed by the text checks."""

import json
from pathlib import Path
import shutil
import sys


def select_artifacts(stream, destination):
    selected = {"xtask-full": set(), "tree_parity": set(), "blocks_grammar_order": set()}
    for line in stream:
        message = json.loads(line)
        if message.get("reason") != "compiler-artifact":
            continue
        target = message["target"]
        name = target["name"]
        if name not in selected or not message.get("executable"):
            continue
        if not message["manifest_path"].endswith("/xtask-full/Cargo.toml"):
            continue
        if name == "xtask-full":
            if message["profile"]["test"] or "bin" not in target["kind"]:
                continue
        elif not message["profile"]["test"] or "test" not in target["kind"]:
            continue
        selected[name].add(Path(message["executable"]))
    for name, paths in selected.items():
        if len(paths) != 1:
            raise ValueError(f"expected one {name} artifact, got {len(paths)}")
    destination.mkdir(parents=True, exist_ok=True)
    for name, paths in selected.items():
        shutil.copy2(next(iter(paths)), destination / name)


def main():
    with open(sys.argv[1], encoding="utf-8") as stream:
        select_artifacts(stream, Path(sys.argv[2]))


if __name__ == "__main__":
    main()
