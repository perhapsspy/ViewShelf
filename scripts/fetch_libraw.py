#!/usr/bin/env python3
"""Fetch pinned LibRaw source for the RAW plugin (binary-less repo).

Downloads the official LibRaw release tarball, verifies its
SHA-256, extracts the source into vendor/libraw-src/, and copies
the license texts into vendor/libraw/ so the plugin zip can carry
them. Building libraw.dll is scripts/build_libraw.py.
Idempotent when the source is already present.

LibRaw is dual-licensed LGPL-2.1 / CDDL-1.0; ViewShelf ships it
under the LGPL as a separate DLL (dynamic loading), with the
license text included in the plugin zip.
"""
import hashlib, io, os, shutil, sys, tarfile, urllib.request

VERSION = "0.22.3"
URL = f"https://www.libraw.org/data/LibRaw-{VERSION}.tar.gz"
SHA256 = "789f3c33466210a1a0907f747a97c715d21bbf4af712f257fcbbd90111b227e4"

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC_DEST = os.path.join(ROOT, "vendor", "libraw-src")
LIB_DEST = os.path.join(ROOT, "vendor", "libraw")
SRC_DIR = os.path.join(SRC_DEST, f"LibRaw-{VERSION}")


def main():
    marker = os.path.join(SRC_DIR, "libraw", "libraw.h")
    if os.path.isfile(marker):
        print(f"LibRaw {VERSION} source already present")
    else:
        print(f"downloading {URL}")
        with urllib.request.urlopen(URL, timeout=180) as resp:
            data = resp.read()
        digest = hashlib.sha256(data).hexdigest()
        if digest != SHA256:
            print(f"SHA-256 mismatch: {digest} != {SHA256}",
                  file=sys.stderr)
            return 1
        os.makedirs(SRC_DEST, exist_ok=True)
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
            for member in tar.getmembers():
                # Contained extraction: no absolute or escaping paths.
                name = member.name.replace("\\", "/")
                if name.startswith("/") or ".." in name.split("/"):
                    print(f"unsafe path in tarball: {name}",
                          file=sys.stderr)
                    return 1
            tar.extractall(SRC_DEST, filter="data")
        if not os.path.isfile(marker):
            print("LibRaw source not found after extraction",
                  file=sys.stderr)
            return 1
        print(f"LibRaw {VERSION} source -> {SRC_DIR}")
    os.makedirs(LIB_DEST, exist_ok=True)
    for src_name, dst_name in (("LICENSE.LGPL", "LICENSE-LibRaw.txt"),
                               ("COPYRIGHT", "COPYRIGHT-LibRaw.txt")):
        src = os.path.join(SRC_DIR, src_name)
        if os.path.isfile(src):
            shutil.copyfile(src, os.path.join(LIB_DEST, dst_name))
    return 0


if __name__ == "__main__":
    sys.exit(main())
