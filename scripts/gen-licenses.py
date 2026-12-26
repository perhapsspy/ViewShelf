#!/usr/bin/env python3
"""Regenerate the crate-license list embedded in src/index.html.

Reads `cargo metadata --locked` for src-tauri (all platforms, build
deps included) and replaces the <pre id="crateLicenses"> body.
Run after dependency changes:  python3 scripts/gen-licenses.py
"""
import html
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1"],
    cwd=ROOT / "src-tauri", text=True))
ids = {n["id"] for n in meta["resolve"]["nodes"]}
pkgs = [p for p in meta["packages"]
        if p["id"] in ids and p["name"] != "viewshelf"]
lines = []
for p in sorted(pkgs, key=lambda x: (x["name"].lower(), x["version"])):
    lic = p.get("license") or (
        "license-file: " + p["license_file"] if p.get("license_file")
        else "표기 없음")
    lines.append(f"{p['name']} {p['version']} — {lic}")
index = ROOT / "src" / "index.html"
text = index.read_text()
new, n = re.subn(r'(<pre id="crateLicenses" class="crate-licenses">).*?(</pre>)',
                 lambda m: m.group(1) + html.escape("\n".join(lines)) + m.group(2),
                 text, flags=re.S)
assert n == 1, "crateLicenses block not found"
index.write_text(new)
print(f"embedded {len(lines)} crates")
