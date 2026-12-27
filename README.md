<p align="center"><img src="docs/icon.png" width="96" alt="ViewShelf icon"></p>

# ViewShelf

[한국어](README.ko.md)

**A portable Windows viewer for image collections and documents — one exe, no installation.**

Browse archives and folders like books on a shelf, then read page by page or as a vertical scroll.

![ViewShelf library and reader preview](docs/preview.en.png)

**[⬇ Download the latest release](https://github.com/perhapsspy/ViewShelf/releases/latest)** · [Manual](docs/MANUAL.md) · [FAQ](docs/FAQ.md)

<a href="https://www.buymeacoffee.com/perhapsspy" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" style="height: 60px !important;width: 217px !important;" ></a>

Free and open source. If you find it useful, a coffee is always appreciated.

## Highlights

- **One exe, no installation** (Tauri v2 + Rust). Settings and thumbnails live in a single `viewshelf.db` next to the exe.
- Opens ZIP/CBZ, RAR/CBR, 7z/CB7, TAR-family archives, image folders, and EPUB/TXT/DOCX/HWPX documents — detected by file signature, so a mislabeled extension still opens. Split and nested archives work too.
- Page turning (single page / two-page spread, either direction) and vertical scroll, with aspect-ratio auto-detection.
- Cover-thumbnail library with search, sorting, category chips, duplicate badges, and an index rail. Large and NAS folders stream in progressively.
- Per-item resume — a progress bar on the cover, and opening a book picks up where you left off.
- Rename (inline and pattern batch), multi-select delete, Explorer right-click menu, drag & drop.
- Glass UI with adjustable transparency; English/Korean UI.
- RAW photo previews and culling — ratings, pick/reject, compare view, EXIF, XMP sidecar storage.
- Optional plugins — RAW develop and PDF rendering download in-app into a `plugins/` folder (hash-verified).
- Privacy first: the network is used only for the startup update check (can be turned off in settings) and when you click a plugin or update download. Thumbnails are encrypted by default, and the diagnostic log contains no filenames or paths.

## Getting started

Download `viewshelf-portable.zip` from the [latest release](https://github.com/perhapsspy/ViewShelf/releases/latest), extract `viewshelf.exe` wherever you like, and run it. The zip also contains `README.txt` (links) and copies of the manual/FAQ under `docs/`.

- Right-click an archive/folder in Explorer → **ViewShelf로 열기** ("Open with ViewShelf"; the menu label stays Korean)
- Or launch the app: the **Open** button menu for a folder/file (`Ctrl+Shift+O`/`Ctrl+O`), or drag & drop onto the window
- Updates: the app checks for a new version at startup (can be turned off in settings) and shows a notice bar when one exists. Downloading and replacing the exe happens only when you click, with hash verification; the previous exe is kept as `.exe.old` until the new version has started successfully, and restored if the restart fails. Replacing the exe manually works too; `viewshelf.db` next to it carries your settings over. Coming from Comic Viewer (v1.x)? Put `viewshelf.exe` in the same folder and `comic-viewer.db` is migrated automatically.

> The exe is not code-signed, so SmartScreen may warn on first run — choose "More info → Run anyway". See [SmartScreen](#smartscreen-warning). Requires the Microsoft Edge WebView2 runtime (included with Windows 10/11).

Full documentation: [Manual](docs/MANUAL.md) · [FAQ](docs/FAQ.md)

---

## Details

### Supported formats

- Archives: ZIP, CBZ, RAR, CBR, 7z, CB7, TAR family (tar / tar.gz / tar.xz / tar.bz2 / tar.zst / cbt), including split archives (`.part1.rar`, `.001`, …) and archives nested inside archives. Password-protected archives open via a dialog.
- Documents: EPUB (embedded cover, table of contents), TXT (CP949/UTF-8/UTF-16 encoding detection, chapter-heading splitting), DOCX/HWPX (body text). Text renders as plain text only — book scripts and external resources never run or load.
- Images: jpg, jpeg, png, webp, gif, avif, jxl, bmp, jfif, tif, tiff, hif/heic/heif (HEIF via the Windows HEIF Image Extensions). Hidden files and `__MACOSX` are excluded.
- RAW photos: CR2/CR3/NEF/ARW/DNG/ORF/RW2/PEF/RAF/SRW/3FR/FFF and similar show their embedded preview; a RAW+JPG pair counts as one photo.
- PDF: rendered by the optional pdfium plugin.
- A wrapper folder inside an archive is peeled transparently; multiple chapter subfolders become a chapter list. An archive holding one folder (or one nested archive) plus small info files (`info.txt`, `.nfo`, …) opens straight as the book, with the info text under "Info" in the reader's More menu.

### Library

- Large folders stream in progressively; you can navigate away or cancel mid-scan. Work priority: the book you opened > folder scan > cover thumbnails.
- Cover grid/list, name search, and sorting. View basis (filename / title / category) and sort order are separate; search scope and the ㄱ–ㅎ / A–Z index rail follow the basis. All sorting is natural (chapter 2 < chapter 10), remembered per folder.
- Leading filename categories like `[Category]` / `(Category)` show as chips; clicking a chip searches that category.
- Metadata line per item (format, size, date); folder (📁) and duplicate ("Dup ×N") badges always show. Duplicates are same size + normalized name — contents are never hashed (NAS cost). The overflow menu can show duplicates only or select every copy except the first.
- Recent folders (up to 12) and "Continue viewing" on the start screen, each removable; turning a feature off in settings erases its stored data.
- Resume is per item (default up to 200, adjustable 0–1000): a thin progress bar on the cover, automatic continuation on open (text books include scroll position), right-click "Open from start" to restart. Finishing an item deletes its record.

### Reading

- Floating top/bottom bars on edge hover/click or `Tab`; 📌 pins them. Starts windowed and remembers size/position; fullscreen via `F` / `F11` / `Alt+Enter`.
- `[` / `]` move to the adjacent volume/chapter. At the last/first page, pressing once more moves to the next/previous volume (can be turned off).
- Single-page view: right is always next; the direction setting applies to two-page spreads. Clicking the outer 2/5 of the screen turns pages; the center 1/5 toggles the menu on click and moves the window when dragged. No double-click zoom — use Ctrl+wheel, `+`/`-`, or the magnifier (`G`).
- Vertical scroll with drag + inertia; wheel scale, smoothing, and friction are adjustable (presets included).
- Reader overflow menu: magnifier, thumbnails, Show in Explorer (`Shift+E`), View archive contents (`E`, no extraction; click a page entry to jump), Contents (`C`, text books), per-book settings.
- Per-book overrides (reading mode, encoding, cover offset, trimming, image adjustment, text appearance) win over global defaults and can be reset per group or per book.

### Photo culling and plugins

- Rate `0`-`5`, pick `P`, reject `X` — in the photo view and on library selections, with optional auto-advance after rating.
- Marks are stored in XMP sidecars and the DB in parallel, so Lightroom/Bridge/Capture One see them (existing sidecar fields are preserved).
- Filter chips (all / pick / reject / unrated / rating threshold), bulk reject delete, rating badges on covers.
- Compare with `C` — 2-4 photos side by side, synchronized zoom/pan, rate while comparing.
- EXIF under More → Info plus an optional one-line overlay; optional histogram.
- RAW develop and PDF are optional plugins. Download from the notice bar or settings: the hash is verified and files land in `plugins/` next to the exe. A plugin loads when first used, not at startup, so installing applies without restart. Manual placement works too: put the release zip as-is, or its DLL, into the `plugins/` folder next to the exe (or the settings folder's `plugins/`); a zip installs on first use. DLLs placed anywhere else are not searched. Replacing a DLL that is already loaded needs an app restart, and settings say so.

### Organizing

- Rename inline in the library cell, or pattern batch rename (find/replace, prefix/suffix, numbering, category format) in an editable sheet with conflict marking and one undo step. Extensions are protected by default; split archives rename together.
- Delete with `Del` (Recycle Bin) / `Shift+Del` (permanent), in the reader or multi-selected in the library (Ctrl/Shift+click, rubber band, select mode, `Ctrl+A`). Locations without a Recycle Bin (NAS) say "permanent" in the first confirmation. Deleting a chapter or nested archive deletes the whole outer file, since entries inside an archive cannot be removed individually; the next volume after deletion is the next item outside it. Copy/move/new-folder/extract are deliberately left to Explorer.
- Convert to ZIP: a single archive can be converted to a plain ZIP from the overflow menu (also suggested for large non-ZIP archives). Conversion **replaces the original file** and keeps only the images: non-image entries such as info text or ComicInfo are dropped, and a password is removed. A confirmation dialog states this, including how many non-image entries would be lost, before anything happens. Chapters, nested archives, and multi-book containers cannot be converted, and conversion is refused for duplicate entry names or output beyond plain ZIP limits (4 GB total or per file, 65,535 entries).

### Keyboard shortcuts

Press `?` or `H` in the app for the full list, or hold `Alt` to see hint badges on buttons. The essentials:

| Key | Action |
|---|---|
| ← → / Space / PgDn / PgUp | Turn page / scroll |
| `[` `]` | Previous / next volume or chapter |
| Ctrl+O / Ctrl+Shift+O | Open file / open folder |
| Ctrl+F | Search the library |
| F / F11 / Alt+Enter | Fullscreen |
| Del / Shift+Del | Delete to Recycle Bin / permanently |
| Esc | Step back (close popup → fullscreen → reader → parent folder → start screen) |
| 0-5 / P / X | Rate photo / pick / reject |
| C | Compare photos (select 2-4) |

### Explorer context menu

Registered automatically on first launch for archive files (12 types), folders, and folder background, under `HKCU\Software\Classes\...` — no admin rights, and the default double-click association is untouched. Moving the exe re-registers the new path on next launch. Register/unregister in settings. EPUB/TXT/DOCX/HWPX are not registered; open those from the library or by drag & drop.

### Settings, cache, and privacy

- `viewshelf.db` (SQLite) next to the exe holds settings, thumbnails, recent folders, resume, per-folder view, and per-book settings. If that folder isn't writable, `%APPDATA%\ViewShelf\` is used. Deleting the DB resets everything.
- Thumbnails: capped (200 MB / 2,000 entries / 30 days by default), LRU-evicted, encrypted by default (ChaCha20-Poly1305, key wrapped by Windows DPAPI). One-click clear in settings.
- Page cache in `%TEMP%\viewshelf-cache\`: opening an archive only lists entries; pages extract individually when viewed, so multi-GB archives open instantly.
- Saved archive passwords are DPAPI-wrapped and off by default. Note that 7-Zip takes passwords via the `-p` command-line argument, so during extraction other processes of the same user can see it in the process list — a limitation of the 7-Zip approach.
- **Paths are stored in plaintext in the DB** (recent folders, resume, per-book settings, photo rating marks with their paths, and the paths where you dismissed the convert suggestion), so the DB file is not meant for sharing. The diagnostic log `viewshelf.log`, by contrast, records **no filenames, paths, or titles** — only stage, error kind, and extension — and is safe to share when reporting problems. The network is used only for the startup update check (can be turned off) and plugin/update downloads you click (official release assets); nothing else is sent.

### How it works

Vanilla JS frontend over Tauri IPC; archive extraction via an embedded 7-Zip console binary unpacked to `%TEMP%` on first use, keeping the distribution a single exe. Opening = listing entries only; the current page extracts first, the next prefetches, and in-flight work cancels on jumps. EPUBs are parsed directly as ZIP for body text, contents, and cover.

## Building

The repository carries no binaries. Fetch/generate the two build inputs first (both gitignored):

```bash
python3 scripts/fetch_vendor.py   # vendor/7z.exe + vendor/7z.dll (pinned 7-Zip 26.06, SHA-256 verified)
pip install pillow
python3 scripts/make_icon.py      # src-tauri/icons/* + src/icon.png
```

GitHub Actions (`.github/workflows/build.yml`) runs the same steps on a Windows runner and uploads the portable zip; pushing a `v*` tag publishes a release.

Windows (Rust stable MSVC, VS Build Tools C++, WebView2, Python 3):

```powershell
python scripts\fetch_vendor.py
pip install pillow; python scripts\make_icon.py
cd src-tauri; cargo build --release --locked
# Package from the repo root:
#   python scripts\release.py --exe src-tauri\target\release\viewshelf.exe
```

Linux cross-build: add clang/lld, cargo-xwin, and a system `7z`/`7zz`, then `cargo xwin build --release --locked --target x86_64-pc-windows-msvc` in `src-tauri`.

QA fixtures regenerate with `python3 qa/make_fixtures.py` (Pillow + py7zr; see `qa/FIXTURES.md`). After changing dependencies, regenerate the embedded crate license list with `python3 scripts/gen-licenses.py`.

```
src/            Frontend (vanilla JS): bridge, core logic, per-screen modules
src-tauri/src/  Rust: library scan/archive/text books, DB, delete, rename, registry
vendor/         Embedded 7z.exe / 7z.dll and their license (fetched, not in repo)
docs/           Manual and FAQ (EN/KO)
qa/             Fixture generator and QA harnesses
```

## License

ViewShelf is released under the [MIT License](LICENSE).

- **7-Zip** (`vendor/7z.exe`, `vendor/7z.dll`): by Igor Pavlov, version 26.06 (x64), from https://www.7-zip.org/. GNU LGPL plus the unRAR license restriction (parts BSD 2/3-Clause); full text in `vendor/License-7zip.txt`. The unRAR restriction means it may not be used to recreate the RAR compression algorithm (this app only extracts).
- **LibRaw** (`libraw.dll` in the RAW plugin zip): 202611 snapshot (0.23.0-Snapshot202611, commit `42f89c165763272a5482a254c446337f8048e0df`), from https://github.com/LibRaw/LibRaw (snapshot notes: https://www.libraw.org/node/2882). The snapshot is pinned instead of stable 0.22.3 because only it decodes Nikon HE/HE* NEF and supports the Nikon ZR. Dual-licensed LGPL-2.1 / CDDL-1.0; ViewShelf ships it under the LGPL as a separate DLL loaded dynamically, with the license text inside the plugin zip. Source: `scripts/fetch_libraw.py` downloads the pinned commit archive (SHA-256 verified) and `scripts/build_libraw.py` builds it.
  - `7z.exe` SHA256: `dc0493429fe28136fcb177a0e77c9875cbb3b0bff5f2f8eeba4df302e98cef76`
  - `7z.dll` SHA256: `500db9eb17f3c21b729ba41dd02ecfe1823da05028c7e4ba129084cc74cc364e`
- Tauri and Rust crates: each package's own license; the full list is embedded in the app's settings "About" section.

## Code signing policy

Free code signing provided by SignPath.io, certificate by SignPath Foundation.

Signing is being set up under this policy; until a signed release is published, current downloads remain unsigned (see [SmartScreen warning](#smartscreen-warning)). Only binaries built from this repository's own source by the project's GitHub Actions workflow are submitted for signing.

Team roles (single-maintainer project):

- Authors/committers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Reviewers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Approvers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))

Privacy policy: ViewShelf has no telemetry, analytics, or crash reporting, and never transmits your files, filenames, paths, or other personal information to any networked system. The network is used only for the startup update check against GitHub Releases (which can be turned off in settings) and for plugin or update downloads you explicitly click.

## SmartScreen warning

The exe is unsigned, so SmartScreen may warn. Options, with different scopes:

1. **Unblock (personal use, simplest):** right-click the zip → Properties → check "Unblock" → OK, then extract. Repeat per version.
2. **Self-sign + local trust (this PC only):** `scripts/sign-selfsigned.ps1` signs the exe and registers the certificate in this PC's trust stores. Requires `signtool.exe` from the Windows SDK; re-sign each new exe.
3. **Proper code signing (wider distribution):** Azure Artifact Signing (from $9.99/month; individuals only in US/Canada, organizations in Korea), OV certificate (~$99–$300/year, hardware token/cloud HSM), EV ($300+/year; since 2024 it no longer bypasses SmartScreen instantly). Even signed, SmartScreen warns until reputation builds under the same publisher name.

## Changelog

See [CHANGELOG.md](CHANGELOG.md) (Korean).
