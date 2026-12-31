#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Print the licences of every Rust crate built into Rotifer."""
import json
import pathlib
import subprocess

run = lambda *args: subprocess.run(args, check=True, capture_output=True, text=True).stdout
used = set()
for line in run("cargo", "tree", "--locked", "-e", "normal", "--prefix", "none", "-f", "{p}").splitlines():
    name, version = line.split()[:2]
    used.add((name, version.lstrip("v")))

for p in sorted(json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"], key=lambda p: p["name"]):
    if (p["name"], p["version"]) not in used or p["name"] == "rotifer":
        continue
    print("=" * 72)
    print(p["name"], p["version"], "-", p["license"] or "see below")
    print(p["repository"] or "")
    folder = pathlib.Path(p["manifest_path"]).parent
    for f in sorted(folder.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE")):
            print(f"\n--- {f.name} ---\n")
            print(f.read_text(errors="replace"))
