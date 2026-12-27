#!/usr/bin/env python3
"""Fetch pinned pdfium.dll for the PDF plugin (binary-less repo).

Downloads the bblanchon/pdfium-binaries win-x64 build, verifies
the archive SHA-256, and places bin/pdfium.dll + LICENSE into
vendor/pdfium/. Idempotent when already present.
"""
import hashlib, io, os, sys, tarfile, urllib.request

VERSION = "chromium/7881"
URL = ("https://github.com/bblanchon/pdfium-binaries/releases/download/"
       "chromium%2F7881/pdfium-win-x64.tgz")
SHA256 = "73cc0de638ac2095e7445bf56a38200a5b7c7ca0e9f4ba144598f2457377ac08"

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEST = os.path.join(ROOT, "vendor", "pdfium")


def main():
    dll = os.path.join(DEST, "pdfium.dll")
    if os.path.isfile(dll) and os.path.getsize(dll) > 1_000_000:
        print("pdfium.dll already present")
        return 0
    print(f"downloading {URL}")
    with urllib.request.urlopen(URL, timeout=120) as resp:
        data = resp.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != SHA256:
        print(f"SHA-256 mismatch: {digest} != {SHA256}", file=sys.stderr)
        return 1
    os.makedirs(DEST, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        for member in tar.getmembers():
            name = member.name.replace("\\", "/")
            if name.endswith("bin/pdfium.dll"):
                src = tar.extractfile(member)
                with open(dll, "wb") as f:
                    f.write(src.read())
            elif name.endswith("LICENSE") or name == "LICENSE":
                src = tar.extractfile(member)
                if src:
                    with open(os.path.join(DEST, "LICENSE-pdfium.txt"), "wb") as f:
                        f.write(src.read())
    if not os.path.isfile(dll):
        print("pdfium.dll not found in archive", file=sys.stderr)
        return 1
    print(f"pdfium.dll -> {dll} ({os.path.getsize(dll)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
