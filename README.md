<p align="center"><img src="docs/icon.png" width="96" alt="ViewShelf icon"></p>

# ViewShelf

[한국어](README.ko.md)

**Portable Windows viewer for image collections and documents. One exe, no installation.**

![ViewShelf library and reader preview](docs/preview.en.png)

**[⬇ Download](https://github.com/perhapsspy/ViewShelf/releases/latest)** · [Manual](docs/MANUAL.md) · [FAQ](docs/FAQ.md)

<a href="https://www.buymeacoffee.com/perhapsspy" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" style="height: 60px !important;width: 217px !important;" ></a>

Free and open source. A coffee is appreciated if it helps.

## Highlights

- One exe (Tauri v2 + Rust). Settings and thumbnails in `viewshelf.db` next to the exe
- Archives and folders as a cover library. Page turning and vertical scroll
- Resume per item, with progress on the cover
- Search, sorting, category chips, duplicate badges, index rail
- Rename, multi-select delete, Explorer right-click menu, drag & drop
- RAW preview and culling: ratings, pick/reject, compare, EXIF, XMP sidecars
- Optional RAW develop and PDF plugins, downloaded in-app with hash verification
- Glass UI, adjustable transparency, English/Korean

## Getting started

1. Download `viewshelf-portable.zip` from the [latest release](https://github.com/perhapsspy/ViewShelf/releases/latest)
2. Extract `viewshelf.exe` anywhere and run it
3. Open from Explorer right-click, the **Open** button (`Ctrl+O` / `Ctrl+Shift+O`), or drag & drop

Updates are checked at startup (can be turned off). Download and exe replacement happen only on click, after hash verification.

> Unsigned exe, so SmartScreen may warn: "More info → Run anyway". Requires WebView2 (included with Windows 10/11).

Details: [Manual](docs/MANUAL.md) · [FAQ](docs/FAQ.md)

## Supported formats

- Archives: ZIP/CBZ, RAR/CBR, 7z/CB7, TAR family. Split, nested, password-protected
- Documents: EPUB, TXT, DOCX, HWPX. PDF via optional plugin
- Images: jpg, png, webp, gif, avif, jxl, bmp, tif, hif/heic/heif
- RAW: CR2/CR3, NEF, ARW, DNG, ORF, RW2, PEF, RAF, SRW, 3FR, FFF

Detection is by file signature, not extension.

## Privacy

- No telemetry, analytics, or crash reporting
- Network only for the startup update check and downloads you click
- Thumbnails encrypted by default. Diagnostic log has no filenames or paths
- Paths are stored in plaintext in `viewshelf.db`, so the DB is not for sharing

## Building

```bash
python3 scripts/fetch_vendor.py   # pinned 7-Zip, SHA-256 verified
pip install pillow
python3 scripts/make_icon.py
cd src-tauri && cargo build --release --locked
```

Windows needs Rust stable MSVC, VS Build Tools C++, WebView2, Python 3. GitHub Actions builds the portable zip; a `v*` tag publishes a release.

## License

[MIT](LICENSE).

- 7-Zip 26.06 x64 by Igor Pavlov, embedded for extraction. LGPL plus unRAR restriction. https://www.7-zip.org/
- LibRaw 202611 snapshot in the RAW plugin, for Nikon HE/HE* and ZR support. LGPL-2.1, separate DLL. https://github.com/LibRaw/LibRaw
- Tauri and Rust crates under their own licenses, listed in the app's About section

## Code signing policy

Free code signing provided by SignPath.io, certificate by SignPath Foundation.

Signing is being set up. Until a signed release is published, downloads remain unsigned. Only binaries built from this repository by its GitHub Actions workflow are submitted for signing.

- Authors/committers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Reviewers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Approvers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))

Privacy policy: no telemetry or personal data transmission. Network use is limited to the startup update check (can be turned off) and plugin or update downloads you click.

## Changelog

[CHANGELOG.md](CHANGELOG.md) (Korean)
