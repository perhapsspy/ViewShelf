#!/usr/bin/env python3
"""Create docs/releases/<tag>.md from a template.

Usage: python scripts/make_release_notes.py v2.9.0
The file becomes the GitHub release body via CI (body_path).
Fill in the bullets before tagging; do not overwrite an existing file.
"""
import pathlib
import sys

TEMPLATE = """## 한국어

- 

플러그인이 필요하신 분은 아래 플러그인 zip을 받으시거나, 앱 안에서 안내에 따라 설치하시면 됩니다. 코어만으로도 RAW 미리보기와 컬링은 동작합니다.

## English

- 

If you need the plugins, download the plugin zips below or install them from inside the app. RAW preview and culling work with the core alone.
"""


def main() -> int:
    if len(sys.argv) != 2 or not sys.argv[1].startswith("v"):
        print(__doc__)
        return 2
    tag = sys.argv[1]
    root = pathlib.Path(__file__).resolve().parent.parent
    path = root / "docs" / "releases" / f"{tag}.md"
    if path.exists():
        print(f"already exists: {path}")
        return 1
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(TEMPLATE, encoding="utf-8")
    print(f"created: {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
