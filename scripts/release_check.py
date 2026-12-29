#!/usr/bin/env python3
"""Release pre-flight checks that must pass before publishing.

Catches the silent-stop failure mode: an async test awaiting a
promise that never settles lets Node exit 0 with later test groups
never running. Exit code alone is not proof; every expected
"passed" log line in the test files must appear in the run output.

Usage:
  python3 scripts/release_check.py        full local pre-flight
  python3 scripts/release_check.py --ci   skip the local portable
      zip check (a fresh CI checkout has no built zip); version,
      notes, syntax and full test-group checks still run.
"""
import argparse
import json
import re
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
failures = []

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--ci", action="store_true",
                    help="skip local portable zip checks (CI checkout)")
args = parser.parse_args()


def check(name, ok, detail=""):
    print(f"{'PASS' if ok else 'FAIL'} | {name}" + (f" | {detail}" if detail else ""))
    if not ok:
        failures.append(name)


def run(cmd, timeout=300):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True,
                          text=True, timeout=timeout)


# 1. Version consistency
conf = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())
version = conf["version"]
cargo = (ROOT / "src-tauri/Cargo.toml").read_text()
lock = (ROOT / "src-tauri/Cargo.lock").read_text()
check("version tauri.conf == Cargo.toml",
      f'version = "{version}"' in cargo, version)
check("version Cargo.lock viewshelf",
      re.search(r'name = "viewshelf"\nversion = "' + re.escape(version) + '"',
                lock) is not None)
changelog = (ROOT / "CHANGELOG.md").read_text()
check("CHANGELOG top entry is current version",
      changelog.split("## v", 1)[1].startswith(version))
notes_path = ROOT / f"docs/releases/v{version}.md"
check("release notes exist", notes_path.exists(), str(notes_path.name))
if notes_path.exists():
    notes = notes_path.read_text()
    check("release notes body has no version duplicate",
          version not in notes and f"v{version}" not in notes)
    check("release notes KO+EN", "한국어" in notes and "English" in notes)

# 2. JS syntax
bad = []
for f in sorted((ROOT / "src/js").glob("*.js")) + [ROOT / "src/core.js",
                                                  ROOT / "src/bridge.js"]:
    if f.exists() and run(["node", "--check", str(f)]).returncode != 0:
        bad.append(f.name)
check("JS syntax (node --check)", not bad, ",".join(bad))

# 2b. Download TLS regression guard (v2.9.2-v2.9.6: ureq default
# Rustls provider + native-tls-only build = every update/plugin
# HTTPS request dead). The shipped app and the qa crate must use
# the identical ureq TLS feature, the agent must pin NativeTls +
# PlatformVerifier, the regression test must exist, and CI must
# actually run it (a test nobody runs hid this for 5 releases).
def ureq_features(toml_text):
    m = re.search(r'^ureq\s*=.*$', toml_text, re.M)
    if not m:
        return None
    f = re.search(r'features\s*=\s*\[([^\]]*)\]', m.group(0))
    return sorted(re.findall(r'"([^"]+)"', f.group(1))) if f else []


app_tls = ureq_features(cargo)
qa_tls = ureq_features((ROOT / "qa/Cargo.toml").read_text())
check("ureq TLS feature app == qa (native-tls, no rustls)",
      app_tls == qa_tls == ["native-tls-no-default"],
      f"app={app_tls} qa={qa_tls}")
plugin_rs = (ROOT / "src-tauri/src/library/plugin.rs").read_text()
check("download_agent pins NativeTls + PlatformVerifier",
      "TlsProvider::NativeTls" in plugin_rs
      and "RootCerts::PlatformVerifier" in plugin_rs)
check("TLS regression test exists",
      "fn download_agent_uses_native_tls" in plugin_rs)
workflow = (ROOT / ".github/workflows/build.yml").read_text()
check("CI runs qa cargo tests (TLS regression included)",
      "cargo test --manifest-path qa/Cargo.toml" in workflow)

# 3. Tests: exit code AND every expected log line present
for test in ["test/core.test.js", "test/frontend.test.js"]:
    src = (ROOT / test).read_text()
    expected = re.findall(r"console\.log\('([^']+passed[^']*)'\)", src)
    proc = run(["node", test], timeout=180)
    missing = [e for e in expected if e not in proc.stdout]
    check(f"{test} exit 0", proc.returncode == 0,
          f"exit={proc.returncode}")
    check(f"{test} all {len(expected)} groups ran", not missing,
          "missing: " + "; ".join(missing) if missing else "")

# 4. Local portable zip vs update manifest (local pre-flight only;
# CI has no built zip in the checkout, the build job makes it)
zip_path = ROOT / f"releases/viewshelf-portable-v{version}.zip"
upd_path = ROOT / "releases/viewshelf-update.json"
if args.ci:
    print("SKIP | local portable zip checks (--ci)")
elif zip_path.exists() and upd_path.exists():
    import hashlib
    digest = hashlib.sha256(zip_path.read_bytes()).hexdigest()
    upd = json.loads(upd_path.read_text())
    check("local zip sha256 == update.json",
          upd.get("zipSha256") == digest and upd.get("version") == version)
    with zipfile.ZipFile(zip_path) as z:
        check("local zip integrity + exe present",
              z.testzip() is None and "viewshelf.exe" in z.namelist())
else:
    check("local portable zip exists", False, str(zip_path))

print(f"---- {'FAILURES: ' + ', '.join(failures) if failures else 'ALL PASS'}")
sys.exit(1 if failures else 0)
