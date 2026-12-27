#!/usr/bin/env python3
"""Build the portable ViewShelf exe and zip it for manual distribution.

The in-app updater (startup check, click-to-download from GitHub
releases, hash-verified exe swap) reads the manifest this script
writes, but uploading stays manual. It cross-builds the Windows
exe and writes releases/viewshelf-portable-v<version>.zip
containing the exe, a README.txt with links (GitHub, manual,
support), and copies of the manual/FAQ under docs/. The exe stays
portable on its own; the extra files are documentation only.
"""
import argparse
import hashlib
import json
import os
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = (ROOT / "src-tauri" / "target" / "x86_64-pc-windows-msvc"
       / "release" / "viewshelf.exe")


def fail(msg):
    print(f"release: {msg}", file=sys.stderr)
    sys.exit(1)


def version():
    text = (ROOT / "src-tauri" / "tauri.conf.json").read_text()
    return json.loads(text)["version"]


def build():
    env = dict(os.environ)
    env["PATH"] = str(Path.home() / ".cargo" / "bin") + ":" + env["PATH"]
    subprocess.run(
        ["cargo", "xwin", "build", "--manifest-path", "src-tauri/Cargo.toml",
         "--locked", "--release", "--target", "x86_64-pc-windows-msvc"],
        cwd=ROOT, env=env, check=True)
    if not EXE.exists():
        fail(f"built exe not found at {EXE}")
    return EXE


DOC_FILES = ["MANUAL.md", "MANUAL.ko.md", "FAQ.md", "FAQ.ko.md"]


def readme_txt(ver):
    return f"""ViewShelf v{ver}
================

Portable viewer for image collections and documents (Windows).
No installation: run viewshelf.exe wherever you extracted it.
Settings/thumbnails live in viewshelf.db next to the exe.

GitHub:  https://github.com/perhapsspy/ViewShelf
Manual:  docs/MANUAL.md (English) / docs/MANUAL.ko.md (한국어)
FAQ:     docs/FAQ.md (English) / docs/FAQ.ko.md (한국어)
Support: https://www.buymeacoffee.com/perhapsspy

ViewShelf is free and open source (MIT). If it is useful to you,
a coffee is appreciated.

---

ViewShelf v{ver}
================

이미지 컬렉션·문서 뷰어 (Windows, 포터블).
설치 과정 없음: 압축을 푼 곳에서 viewshelf.exe를 실행하면 된다.
설정·썸네일은 exe 옆 viewshelf.db에 저장된다.

GitHub:  https://github.com/perhapsspy/ViewShelf
설명서:  docs/MANUAL.ko.md (한국어) / docs/MANUAL.md (English)
Q&A:     docs/FAQ.ko.md (한국어) / docs/FAQ.md (English)
후원:    https://www.buymeacoffee.com/perhapsspy

ViewShelf는 무료 오픈소스(MIT)다. 쓸모가 있었다면 커피 한 잔으로
응원할 수 있다.
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip-build", action="store_true",
                    help="reuse the existing Windows release exe")
    ap.add_argument("--exe", type=Path, default=None,
                    help="exe to package (implies --skip-build); use for "
                         "native Windows/CI builds whose output is not at "
                         "the cargo-xwin cross-build path")
    args = ap.parse_args()
    ver = version()
    if args.exe is not None:
        exe = args.exe if args.exe.is_absolute() else ROOT / args.exe
    else:
        exe = EXE if args.skip_build else build()
    if not exe.exists():
        fail(f"exe not found at {exe}")
    docs = []
    for name in DOC_FILES:
        doc = ROOT / "docs" / name
        if not doc.exists():
            fail(f"doc not found at {doc}")
        docs.append((name, doc.read_bytes()))
    data = exe.read_bytes()
    zip_path = ROOT / "releases" / f"viewshelf-portable-v{ver}.zip"
    zip_path.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("viewshelf.exe", data)
        z.writestr("README.txt", readme_txt(ver))
        for name, doc_data in docs:
            z.writestr(f"docs/{name}", doc_data)
    manifest = {
        "version": ver,
        "zip": zip_path.name,
        "zipSha256": hashlib.sha256(zip_path.read_bytes()).hexdigest(),
        "exeSha256": hashlib.sha256(data).hexdigest(),
    }
    (ROOT / "releases" / "viewshelf-update.json").write_text(
        json.dumps(manifest, indent=2) + "\n")
    print(f"built v{ver}: {zip_path} (exe {len(data)} bytes, "
          f"README.txt + {len(docs)} docs) + viewshelf-update.json")


if __name__ == "__main__":
    main()
