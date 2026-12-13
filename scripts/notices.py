#!/usr/bin/env python3
"""Print the licence notices of what is linked into alean for a Rust target.

    scripts/notices.py TARGET

The notices come from the crates themselves, the MIT one where a crate offers a choice. licenses/
holds the notice of each crate that ships none, and those of the standard library with the crates
in it (library/Cargo.lock of the Rust release), in a file for the toolchain's version: a new
toolchain needs a new one.
"""

import json
import pathlib
import re
import subprocess
import sys

target = sys.argv[1]
root = pathlib.Path(__file__).resolve().parent.parent


def cargo(*args):
    return subprocess.run(["cargo", *args, "--locked"], cwd=root, check=True, text=True,
                          stdout=subprocess.PIPE).stdout


packages = {(p["name"], "v" + p["version"]): p
            for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]}
tree = cargo("tree", "-p", "lean-cli", "-e", "normal", "--target", target,
             "--prefix", "none", "--format", "{p}")
notices = {}  # text -> the names it covers
kept = {f.name: f.read_text(encoding="utf-8") for f in (root / "licenses").iterdir()}
rust = re.search(r'channel = "(.+)"', (root / "rust-toolchain.toml").read_text())[1]
if f"rust-standard-library-{rust}" not in kept:
    sys.exit(f"add the notices of the Rust standard library as licenses/rust-standard-library-{rust}")
notices[kept[f"rust-standard-library-{rust}"]] = [f"Rust standard library {rust}"]
for name, version in sorted({tuple(line.split()[:2]) for line in tree.splitlines()}):
    package = packages[name, version]
    if package["source"] is None:  # a crate of this repository
        continue
    home = pathlib.Path(package["manifest_path"]).parent
    files = [f for f in sorted(home.rglob("*"))
             if f.is_file() and f.name.upper().startswith(("LICENSE", "COPYING", "NOTICE"))
             and "wasm-stdlib" not in f.parts]  # tree-sitter's libc for wasm, which is not linked
    if any(f.name == "LICENSE-MIT" for f in files):
        files = [f for f in files if f.name not in ("LICENSE-APACHE", "COPYING")]
    texts = [f.read_text(encoding="utf-8") for f in files]
    if not texts:
        if name not in kept:
            sys.exit(f"{name} {version} ships no licence file; add its notice as licenses/{name}")
        texts = [kept[name]]
    for text in texts:
        notices.setdefault(text, []).append(f"{name} {version}")

print("\nalean contains the following software under these notices.")
for text, names in notices.items():
    print(f"\n{'-' * 80}\n{', '.join(names)}\n\n{text.strip()}")
