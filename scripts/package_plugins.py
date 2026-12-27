#!/usr/bin/env python3
"""Package RAW/PDF plugin zips + viewshelf-plugins.json manifest.

Expects built DLLs (cargo build --release in plugins-src/{raw,pdf},
or cross-built paths passed with --raw-dll/--pdf-dll),
vendor/libraw/libraw.dll (scripts/build_libraw.py) and
vendor/pdfium/pdfium.dll (scripts/fetch_pdfium.py).

Outputs into releases/:
  viewshelf-plugin-raw.zip   (viewshelf-raw.dll + libraw.dll +
                              LibRaw LGPL/COPYRIGHT + .sha256)
  viewshelf-plugin-pdf.zip   (viewshelf-pdf.dll + pdfium.dll + ...)
  viewshelf-plugins.json     (version/zipSha256/dllSha256/apiVersion)

The in-app downloader fetches these from the latest GitHub
release and verifies both hashes before placement.
"""
import argparse, hashlib, json, os, sys, zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
API_VERSION = 1

README = """ViewShelf plugin
================
Manual install: put this zip itself into the "plugins" folder
next to viewshelf.exe (create it if missing), or copy the DLL
file(s) inside it there. The app picks it up on next open; no
restart needed. The .sha256 file is optional; when present the
app verifies the DLL hash and refuses to load on mismatch.
"""


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def read_version():
    with open(os.path.join(ROOT, "src-tauri", "Cargo.toml"),
              encoding="utf-8") as f:
        for line in f:
            if line.startswith("version"):
                return line.split('"')[1]
    return "0.0.0"


def package(kind, dll_path, extra_files, out_dir, version):
    dll_name = f"viewshelf-{kind}.dll"
    with open(dll_path, "rb") as f:
        dll = f.read()
    dll_hash = sha256_bytes(dll)
    zip_path = os.path.join(out_dir, f"viewshelf-plugin-{kind}.zip")
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(dll_name, dll)
        z.writestr(f"{dll_name}.sha256", f"{dll_hash}  {dll_name}\n")
        for name, path in extra_files:
            z.write(path, name)
        z.writestr("README.txt", README)
    with open(zip_path, "rb") as f:
        zip_hash = sha256_bytes(f.read())
    print(f"{zip_path} dll={dll_hash[:12]} zip={zip_hash[:12]}")
    return {
        "version": version,
        "zipSha256": zip_hash,
        "dllSha256": dll_hash,
        "apiVersion": API_VERSION,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--raw-dll", default=os.path.join(
        ROOT, "plugins-src/raw/target/release/viewshelf_raw.dll"))
    ap.add_argument("--pdf-dll", default=os.path.join(
        ROOT, "plugins-src/pdf/target/release/viewshelf_pdf.dll"))
    ap.add_argument("--pdfium", default=os.path.join(
        ROOT, "vendor/pdfium/pdfium.dll"))
    ap.add_argument("--libraw", default=os.path.join(
        ROOT, "vendor/libraw/libraw.dll"))
    ap.add_argument("--out", default=os.path.join(ROOT, "releases"))
    args = ap.parse_args()
    for path in (args.raw_dll, args.pdf_dll, args.pdfium, args.libraw):
        if not os.path.isfile(path):
            print(f"missing: {path}", file=sys.stderr)
            return 1
    os.makedirs(args.out, exist_ok=True)
    version = read_version()
    raw_extras = [("libraw.dll", args.libraw)]
    for name in ("LICENSE-LibRaw.txt", "COPYRIGHT-LibRaw.txt"):
        path = os.path.join(ROOT, "vendor/libraw", name)
        if os.path.isfile(path):
            raw_extras.append((name, path))
    pdf_extras = [("pdfium.dll", args.pdfium)]
    license_path = os.path.join(ROOT, "vendor/pdfium/LICENSE-pdfium.txt")
    if os.path.isfile(license_path):
        pdf_extras.append(("LICENSE-pdfium.txt", license_path))
    manifest = {
        "raw": package("raw", args.raw_dll, raw_extras,
                       args.out, version),
        "pdf": package("pdf", args.pdf_dll, pdf_extras,
                       args.out, version),
    }
    manifest_path = os.path.join(args.out, "viewshelf-plugins.json")
    with open(manifest_path, "w", encoding="utf-8") as f:
        json.dump({"plugins": manifest}, f, indent=2)
        f.write("\n")
    print(manifest_path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
