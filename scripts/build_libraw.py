#!/usr/bin/env python3
"""Build libraw.dll (static CRT) into vendor/libraw/.

The RAW plugin loads libraw.dll dynamically from its own folder,
the same pattern as pdfium.dll for the PDF plugin. Static CRT is
required: the DLL must not depend on a separately installed
VCRUNTIME140.dll (v2.8.4 lesson).

Paths:
- Windows (CI): nmake -f Makefile.msvc with /MD patched to /MT
  in the fetched source tree. Finds vcvars64.bat via vswhere
  when cl.exe is not already on PATH.
- Linux cross-build: clang-cl + lld-link against the cargo-xwin
  MSVC sysroot cache (~/.cache/cargo-xwin), same toolchain the
  core exe cross-build uses.

Idempotent when vendor/libraw/libraw.dll already exists
(--force rebuilds). Verifies the result imports no VC runtime
DLL and exports the C API entry points the plugin resolves.
"""
import argparse, concurrent.futures, glob, os, shutil, struct
import subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# LibRaw 202611 snapshot (0.23.0-Snapshot202611), pinned by
# commit: Nikon HE/HE* decoding + Nikon ZR support exist only
# there, not in stable 0.22.3. Keep in sync with fetch_libraw.py.
VERSION = "0.23.0-Snapshot202611"
COMMIT = "42f89c165763272a5482a254c446337f8048e0df"
SRC_DIR = os.path.join(ROOT, "vendor", "libraw-src", f"LibRaw-{COMMIT}")
OUT_DIR = os.path.join(ROOT, "vendor", "libraw")
OUT_DLL = os.path.join(OUT_DIR, "libraw.dll")


def ensure_source():
    if os.path.isfile(os.path.join(SRC_DIR, "libraw", "libraw.h")) and \
            os.path.isfile(os.path.join(
                SRC_DIR, "src", "decoders", "nikonhe.cpp")):
        return True
    fetch = os.path.join(ROOT, "scripts", "fetch_libraw.py")
    return subprocess.call([sys.executable, fetch]) == 0


def find_vcvars():
    """Locate vcvars64.bat without assuming a VS version/edition.

    vswhere first (any product carrying the VC x64 tools), then a
    glob over the standard install roots as a fallback. The
    windows-latest image moves between VS releases (2022/17,
    2026/18, Enterprise/Community), so no path is hardcoded.
    """
    roots = []
    vswhere = os.path.join(
        os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"),
        "Microsoft Visual Studio", "Installer", "vswhere.exe")
    if os.path.isfile(vswhere):
        for extra in (["-requires",
                       "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"],
                      []):
            try:
                out = subprocess.check_output(
                    [vswhere, "-latest", "-products", "*"] + extra +
                    ["-property", "installationPath"],
                    text=True, stderr=subprocess.DEVNULL)
            except (OSError, subprocess.CalledProcessError):
                continue
            roots += [line.strip() for line in out.splitlines()
                      if line.strip()]
    for root in roots:
        cand = os.path.join(root, "VC", "Auxiliary", "Build",
                            "vcvars64.bat")
        if os.path.isfile(cand):
            return cand
    patterns = []
    for env in ("ProgramFiles", "ProgramFiles(x86)"):
        base = os.environ.get(env)
        if base:
            patterns.append(os.path.join(
                base, "Microsoft Visual Studio", "*", "*",
                "VC", "Auxiliary", "Build", "vcvars64.bat"))
    # Newest version first; edition name breaks ties.
    for cand in sorted((p for pat in patterns for p in glob.glob(pat)),
                       reverse=True):
        if os.path.isfile(cand):
            return cand
    return None


def build_windows():
    makefile = os.path.join(SRC_DIR, "Makefile.msvc")
    with open(makefile, encoding="utf-8", errors="replace") as f:
        text = f.read()
    for obj in ("nikonhe.obj", "sony_arw6.obj"):
        if obj not in text:
            print(f"Makefile.msvc lacks {obj}; not the pinned "
                  f"LibRaw {VERSION} source", file=sys.stderr)
            return 1
    if "/MD" in text:
        # Static CRT: /MT instead of the upstream /MD default.
        with open(makefile, "w", encoding="utf-8") as f:
            f.write(text.replace("/MD", "/MT"))
    cmd = ["nmake", "-f", "Makefile.msvc", "bin\\libraw.dll"]
    if shutil.which("cl") and shutil.which("nmake"):
        rc = subprocess.call(cmd, cwd=SRC_DIR)
    else:
        vcvars = find_vcvars()
        if not vcvars:
            print("vcvars64.bat not found; run from a VS dev prompt",
                  file=sys.stderr)
            return 1
        # Run through a real .bat file. Passing a command string
        # with embedded quotes to cmd /c via an argv list gets
        # re-quoted by list2cmdline, and cmd then reports the
        # vcvars path (spaces and all) as "not recognized" --
        # exactly the windows-latest CI failure on v2.9.0.
        script = "\r\n".join([
            "@echo off",
            f'call "{vcvars}" >nul',
            "if errorlevel 1 exit /b %errorlevel%",
            f'cd /d "{SRC_DIR}"',
            "nmake -f Makefile.msvc bin\\libraw.dll",
            "exit /b %errorlevel%",
            "",
        ])
        fd, bat_path = tempfile.mkstemp(suffix=".bat",
                                        prefix="viewshelf-libraw-")
        try:
            with os.fdopen(fd, "w", encoding="ascii",
                           errors="replace") as f:
                f.write(script)
            rc = subprocess.call(["cmd", "/c", bat_path])
        finally:
            try:
                os.unlink(bat_path)
            except OSError:
                pass
    if rc != 0:
        return rc
    built = os.path.join(SRC_DIR, "bin", "libraw.dll")
    if not os.path.isfile(built):
        print(f"missing {built}", file=sys.stderr)
        return 1
    os.makedirs(OUT_DIR, exist_ok=True)
    shutil.copyfile(built, OUT_DLL)
    return 0


def build_linux_cross():
    xwin = os.path.expanduser("~/.cache/cargo-xwin/xwin")
    clang_cl = shutil.which("clang-cl") or "/usr/lib/llvm-23/bin/clang-cl"
    lld_link = shutil.which("lld-link") or "/usr/lib/llvm-23/bin/lld-link"
    if not (os.path.isdir(xwin) and os.path.isfile(clang_cl)):
        print("cargo-xwin sysroot or clang-cl missing; "
              "build the core exe once (cargo xwin build) first",
              file=sys.stderr)
        return 1
    # Glob, not a list: the snapshot's new decoders
    # (nikonhe.cpp, sony_arw6.cpp) are picked up automatically.
    sources = sorted(
        p for p in glob.glob(os.path.join(SRC_DIR, "src", "**", "*.cpp"),
                             recursive=True)
        if not p.endswith("_ph.cpp"))
    names = {os.path.basename(p) for p in sources}
    if not {"nikonhe.cpp", "sony_arw6.cpp"} <= names:
        print(f"LibRaw sources lack snapshot decoders; not the "
              f"pinned {VERSION} source", file=sys.stderr)
        return 1
    obj_dir = os.path.join(SRC_DIR, "object-vs")
    os.makedirs(obj_dir, exist_ok=True)
    includes = [
        f"/imsvc{xwin}/crt/include",
        f"/imsvc{xwin}/sdk/include/ucrt",
        f"/imsvc{xwin}/sdk/include/um",
        f"/imsvc{xwin}/sdk/include/shared",
        f"/imsvc{xwin}/sdk/include/winrt",
    ]
    base = [clang_cl, "--target=x86_64-pc-windows-msvc",
            "-Wno-unused-command-line-argument",
            "/EHsc", "/MT", "/O2", "/W0", "/nologo",
            "/DWIN32", "/DLIBRAW_BUILDLIB", f"/I{SRC_DIR}"] + includes

    def compile_one(src):
        name = os.path.splitext(os.path.basename(src))[0]
        obj = os.path.join(obj_dir, name + ".obj")
        if os.path.isfile(obj) and \
                os.path.getmtime(obj) > os.path.getmtime(src):
            return obj
        rc = subprocess.call(base + [f"/Fo{obj}", "/c", src])
        return obj if rc == 0 else None

    with concurrent.futures.ThreadPoolExecutor(
            max_workers=os.cpu_count() or 4) as pool:
        objs = list(pool.map(compile_one, sources))
    if any(o is None for o in objs):
        print("LibRaw compile failed", file=sys.stderr)
        return 1
    os.makedirs(OUT_DIR, exist_ok=True)
    link = [lld_link, "/DLL", f"/OUT:{OUT_DLL}", "/MACHINE:X64",
            f"/LIBPATH:{xwin}/crt/lib/x86_64",
            f"/LIBPATH:{xwin}/sdk/lib/um/x86_64",
            f"/LIBPATH:{xwin}/sdk/lib/ucrt/x86_64",
            "kernel32.lib", "user32.lib", "advapi32.lib",
            "shell32.lib", "ole32.lib", "ws2_32.lib"] + objs
    return subprocess.call(link)


def pe_imports_and_exports(path):
    """Minimal PE reader: imported DLL names + exported names."""
    with open(path, "rb") as f:
        data = f.read()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[pe:pe + 4] == b"PE\0\0"
    nsec = struct.unpack_from("<H", data, pe + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    dd = opt + (112 if magic == 0x20B else 96)
    sections = []
    for i in range(nsec):
        off = opt + opt_size + i * 40
        vsize, vaddr, raw_size, raw_ptr = struct.unpack_from(
            "<IIII", data, off + 8)
        sections.append((vaddr, max(vsize, raw_size), raw_ptr))

    def rva_to_off(rva):
        for vaddr, vsize, raw_ptr in sections:
            if vaddr <= rva < vaddr + vsize:
                return raw_ptr + (rva - vaddr)
        return None

    def cstr(off):
        end = data.index(b"\0", off)
        return data[off:end].decode("ascii", "replace")

    imports = []
    imp_rva = struct.unpack_from("<I", data, dd + 8)[0]
    if imp_rva:
        off = rva_to_off(imp_rva)
        while True:
            name_rva = struct.unpack_from("<I", data, off + 12)[0]
            if name_rva == 0:
                break
            imports.append(cstr(rva_to_off(name_rva)))
            off += 20
    exports = []
    exp_rva = struct.unpack_from("<I", data, dd)[0]
    if exp_rva:
        off = rva_to_off(exp_rva)
        n_names = struct.unpack_from("<I", data, off + 24)[0]
        names_rva = struct.unpack_from("<I", data, off + 32)[0]
        names_off = rva_to_off(names_rva)
        for i in range(n_names):
            rva = struct.unpack_from("<I", data, names_off + i * 4)[0]
            exports.append(cstr(rva_to_off(rva)))
    return imports, exports


def verify():
    imports, exports = pe_imports_and_exports(OUT_DLL)
    bad = [i for i in imports
           if i.lower().startswith(("vcruntime", "msvcp", "msvcr"))]
    if bad:
        print(f"libraw.dll depends on VC runtime: {bad}",
              file=sys.stderr)
        return 1
    for sym in ("libraw_init", "libraw_open_wfile", "libraw_unpack",
                "libraw_dcraw_process", "libraw_dcraw_make_mem_image",
                "libraw_dcraw_clear_mem", "libraw_close",
                "libraw_adjust_to_raw_inset_crop", "libraw_version"):
        if sym not in exports:
            print(f"libraw.dll missing export {sym}", file=sys.stderr)
            return 1
    print(f"libraw.dll ok: {os.path.getsize(OUT_DLL)} bytes, "
          f"imports={imports}")
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--force", action="store_true")
    args = ap.parse_args()
    if os.path.isfile(OUT_DLL) and not args.force:
        print("libraw.dll already present")
        return verify()
    if not ensure_source():
        return 1
    rc = build_windows() if os.name == "nt" else build_linux_cross()
    if rc != 0:
        return rc
    return verify()


if __name__ == "__main__":
    sys.exit(main())
