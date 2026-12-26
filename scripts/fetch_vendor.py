#!/usr/bin/env python3
"""Fetch the embedded 7-Zip binaries into vendor/.

The repository does not carry vendor/7z.exe and vendor/7z.dll (binary
blobs); they are embedded into the exe at build time via include_bytes!,
so fetch them once before building:

    python3 scripts/fetch_vendor.py

Downloads the pinned official 7-Zip x64 installer from the ip7z GitHub
release, verifies its SHA-256, extracts 7z.exe/7z.dll, and verifies
their SHA-256 too before placing them in vendor/.

Extraction uses a system 7z/7zz if one is on PATH (the installer is a
self-extracting archive). On Windows without one, it falls back to a
silent install into a temp directory and copies the two files out.
"""
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VENDOR = ROOT / "vendor"

# Pinned 7-Zip release. Bump all four values together when updating;
# the installer hash is the one published for the official release
# (also in the winget manifest for 7zip.7zip).
VERSION = "26.06"
INSTALLER = "7z2606-x64.exe"
URL = f"https://github.com/ip7z/7zip/releases/download/{VERSION}/{INSTALLER}"
INSTALLER_SHA256 = (
    "9b697f65ecc2d9b0152f5ee96d72dde522a7827690349d9307935dacf40f42ec")
FILE_SHA256 = {
    "7z.exe": "dc0493429fe28136fcb177a0e77c9875cbb3b0bff5f2f8eeba4df302e98cef76",
    "7z.dll": "500db9eb17f3c21b729ba41dd02ecfe1823da05028c7e4ba129084cc74cc364e",
}


def fail(msg):
    print(f"fetch_vendor: {msg}", file=sys.stderr)
    sys.exit(1)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def already_ok():
    return all(
        (VENDOR / name).exists() and sha256(VENDOR / name) == digest
        for name, digest in FILE_SHA256.items())


def extract(installer, dest):
    """Extract the installer into dest; return dir holding 7z.exe."""
    seven = shutil.which("7z") or shutil.which("7zz")
    if not seven and sys.platform == "win32":
        # GitHub's Windows runners (and most Windows installs) have
        # 7-Zip here but not necessarily on PATH.
        for base in (os.environ.get("ProgramFiles", r"C:\Program Files"),
                     os.environ.get("ProgramFiles(x86)",
                                    r"C:\Program Files (x86)")):
            cand = Path(base) / "7-Zip" / "7z.exe"
            if cand.exists():
                seven = str(cand)
                break
    if seven:
        subprocess.run([seven, "x", "-y", f"-o{dest}", str(installer)],
                       check=True, stdout=subprocess.DEVNULL)
        return dest
    if sys.platform == "win32":
        # NSIS-style silent install; /D must be the last argument and
        # unquoted. Installs only into the temp dir, nothing registered
        # beyond what the installer itself does there.
        subprocess.run([str(installer), "/S", f"/D={dest}"], check=True)
        return dest
    fail("no 7z/7zz on PATH to extract the installer; install 7-Zip "
         "(https://www.7-zip.org/) and retry, or extract "
         f"{INSTALLER} manually and copy 7z.exe/7z.dll into vendor/")


def main():
    if already_ok():
        print(f"vendor/7z.exe + 7z.dll already present (7-Zip {VERSION})")
        return
    VENDOR.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="viewshelf-7zip-") as td:
        td = Path(td)
        installer = td / INSTALLER
        print(f"downloading {URL}")
        try:
            urllib.request.urlretrieve(URL, installer)
        except OSError as e:
            fail(f"download failed: {e}")
        digest = sha256(installer)
        if digest != INSTALLER_SHA256:
            fail(f"installer SHA-256 mismatch: got {digest}, "
                 f"expected {INSTALLER_SHA256}")
        out = extract(installer, td / "extracted")
        for name, expected in FILE_SHA256.items():
            src = out / name
            if not src.exists():
                # Installer layouts have kept both files at the root so
                # far; search one level down before giving up.
                hits = list(out.rglob(name))
                if not hits:
                    fail(f"{name} not found in extracted installer")
                src = hits[0]
            digest = sha256(src)
            if digest != expected:
                fail(f"{name} SHA-256 mismatch: got {digest}, "
                     f"expected {expected}")
            shutil.copyfile(src, VENDOR / name)
            print(f"vendor/{name} ok (sha256 verified)")
    print(f"7-Zip {VERSION} binaries ready in vendor/")


if __name__ == "__main__":
    main()
