# ViewShelf

[한국어](README.ko.md)

A portable Windows viewer for image collections — browse archives and
folders like books on a shelf, and read them page by page or as a
vertical scroll. Comics, webtoons, photo sets, scanned documents:
anything that lives in image collections, archives, or documents works.

**One exe, no installation** (Tauri v2 + Rust). Opens ZIP, CBZ, RAR, CBR,
7z, CB7 and TAR-family archives (tar / tar.gz / tar.xz / tar.bz2 /
tar.zst / cbt), plain image folders, and EPUB/TXT/DOCX/HWPX documents. Formats are detected by
file signature, so a mislabeled extension still opens. Split archives
(`.part1.rar`, `.001`, …) and archives nested inside archives are
handled too.

- Starts windowed by default and remembers window size/position
  (fullscreen / maximized / windowed at startup is a setting).
  Fullscreen toggles via `F` / `F11` / `Alt+Enter` or the button.
  Floating UI appears on top/bottom edge hover/click or `Tab`, and
  hides as soon as you scroll or turn a page (📌 pin keeps it visible)
- Resizable window; layout adapts to window size
- Explorer right-click **"ViewShelf로 열기"** ("Open with ViewShelf";
  the menu label stays Korean), `[` / `]` to move to the adjacent
  volume/chapter
- Open a parent folder to get a cover-thumbnail grid/list of its
  volumes, with search filter and breadcrumbs. Folder/container items
  always carry a 📁 folder badge, regardless of the meta toggle
- Page turning (single page / two-page spread, left-to-right or
  right-to-left) and vertical scroll, with aspect-ratio auto-detection
- EPUB/TXT/DOCX/HWPX books list and read too (DOCX/HWPX: body text): embedded EPUB covers and table of
  contents, TXT encoding detection (CP949/UTF-8/UTF-16) with
  chapter-heading splitting, font size / line spacing / margin /
  theme (dark / light / sepia; global defaults + per-book overrides).
  Text renders as plain text only, so book scripts and external
  resources never run or load. PDF is not supported
- No reading-history list is kept, but state storage is not zero:
  recent folders (up to 12), per-item reading progress ("continue viewing"), per-folder
  view state and per-book settings are stored **with their paths in
  plaintext** in `viewshelf.db` (see [Privacy](#privacy)). The last
  folder is never auto-opened on launch
- Glass UI: library bar, menus, dialogs, settings and toasts are
  translucent with rounded corners and soft shadows. Glass-bar and
  background transparency are adjustable in settings, and text
  colors adapt automatically to a light background. An archive
  holding one folder plus small info txt files opens straight as
  the book; the txt content shows under "Info" in the reader's More menu.
  The same applies to an archive holding one nested archive plus small
  info files (`info.txt` + inner zip): the inner archive opens straight
  as the book and the info shows the same way; several nested archives
  keep the chapter list
- UI in English and Korean, auto-detected from the system language and
  switchable in settings

## Getting started

Download `viewshelf-portable.zip`, extract `viewshelf.exe` wherever you
like, and run it. There is no installer. The zip also contains
`README.txt` (links) and copies of the manual/FAQ under `docs/`.

Full documentation: [Manual](docs/MANUAL.md) ·
[FAQ](docs/FAQ.md)

- Right-click an archive/folder in Explorer → **ViewShelf로 열기**
- Or launch the app and use the **Open** button (`Ctrl+Shift+O` for a
  folder, `Ctrl+O` for a file); it starts on the start screen
- Drag & drop files/folders onto the window also works, with a drop
  overlay: several from one folder open that folder's list, a mix
  from different folders opens only the first
- Recent folders on the start screen (up to 12): remove one or clear
  all; missing local folders are pruned automatically, but UNC/NAS
  paths are kept even while unreachable. Turning the feature off in
  settings erases the stored list too
- Duplicates (same size + normalized name, ignoring copy suffixes,
  case and spacing) get a "Dup ×N" badge. The overflow menu (⋯) can
  show duplicates only (`U`) or select every copy except the first
  (wired into the delete flow). File contents are never hashed
  (NAS cost)
- Opening a single image shows the images in its folder starting from
  that page
- If you move the exe, the Explorer context menu re-registers itself to
  the new path on next launch

> The exe is not code-signed, so SmartScreen may warn on first run.
> Choose "More info → Run anyway". See
> [SmartScreen](#smartscreen-warning) below for options.
> Requires the Microsoft Edge WebView2 runtime (included with
> Windows 10/11).

Updates are manual: download the new zip and replace the exe. Your
settings and thumbnails live in `viewshelf.db` next to the exe and
carry over. Coming from Comic Viewer (v1.x)? Put `viewshelf.exe` in the
same folder and the old `comic-viewer.db` is migrated to
`viewshelf.db` automatically on first launch — settings, thumbnails and
saved passwords included.

### Library (browsing)

- Large folders stream in: the list fills progressively, you can
  navigate away or cancel mid-scan, and cover thumbnails are generated
  for visible items first during idle time
- Work priority: extracting the book you opened > folder scan > cover
  thumbnails. Opening a book cancels thumbnail work immediately, and
  thumbnail 7-Zip runs at low process priority
- Cover grid/list toggle, name search filter, and sorting. The view
  basis (filename / title / category) and sort order (ascending /
  descending / recently modified / oldest) are separate; search scope
  and the ㄱ–ㅎ / A–Z index rail follow the view basis. Filename basis
  uses the raw filename including its category, title basis the title
  without the category, category basis groups by category and sorts
  by title inside a group. All sorting is natural (chapter 2 <
  chapter 10; leading zeros, spaces and full-width digits handled;
  Korean first), and the choice is remembered per folder
- Leading filename categories like `[Category]`, `(Category)` are
  shown as category chips; search covers category, title and filename.
  Clicking a chip searches that category. Turn off "split category
  prefix" in settings to show and sort by raw filename instead.
  (ComicInfo author metadata is separate from this category term)
- Metadata line per item (on by default): format, size and modified
  date in one line. Page count shows only for chapter items and books
  opened this session — archives are never opened just to count. The
  toggle is "Meta" (`I`) in the library overflow menu (⋯). The folder
  badge (📁) and duplicate badge stay visible even with meta off
- The library overflow menu (⋯, `.` key) holds select mode (`S`),
  meta (`I`), duplicates only (`U`), select duplicates (keep first),
  and grid/list (`V`). The view-basis/sort menu opens with `B`
- Folders (containers) open in place; breadcrumbs and the up button
  take you back. A folder of images and an archive are each treated as
  one volume/chapter
- Nested layouts: a wrapper folder inside an archive/folder is peeled
  transparently. Multiple chapter subfolders become a chapter list you
  can pick from or step through with `[` / `]`
- Resume: reading progress is kept per item (default up to 200,
  adjustable 0–1000 in settings). There is no banner or chip — a
  saved book shows a thin progress bar at the bottom of its cover
  and appears under "Continue viewing" on the start screen;
  opening it resumes automatically at the saved page (text books
  include the scroll position), and right-click "Open from start"
  starts over. Finishing an item deletes its record; turning the
  feature off or clearing it in settings deletes stored entries

### Reading

- Top/bottom floating bars: shown on edge hover/click or `Tab`, hidden
  when reading starts, 📌 to pin
- Page slider, thumbnail drawer (▦), previous/next volume buttons
- At the last (or first) page, pressing next (or previous) once more
  moves to the next (or previous) volume — the boundary press is
  deliberate, so you never skip volumes by accident. Can be turned off
  in settings
- Page direction: in single-page view, right is always next. The
  left-to-right / right-to-left direction setting applies only to
  two-page spreads
- In page mode, clicking the left/right 2/5 of the screen turns to
  the previous/next page; the center 1/5 toggles the menu on click
  and moves the window when dragged (two-page spreads follow the
  direction setting; while zoomed, click-turning is disabled and
  dragging pans instead). There is no double-click zoom — zoom with Ctrl+mouse
  wheel, `+`/`-`, or the magnifier (`G`). While zoomed, the wheel pans
  instead of turning pages (Shift+wheel pans sideways)
- Reader overflow menu (⋯, `.` key): magnifier, thumbnails, Show in
  Explorer (`Shift+E`), View archive contents (`E`), Contents (`C`,
  text books only), This book settings, pin menu. "View archive
  contents" lists the archive's entries without extracting anything;
  in the reader you can filter by name and click a page entry to jump
  to that page
- Vertical scroll: click-drag to scroll with inertia on release. Wheel
  scale, smooth-scroll duration/easing, inertia friction and keyboard
  scroll amount are adjustable in settings (presets: snappy / smooth /
  heavy; separate wheel and touchpad scales)

### Renaming

- Clicking a name, `F2` on a single item, or right-click "Edit name"
  edits inline in the library cell. The batch pattern rename dialog
  opens from right-click "Rename (pattern batch)" or `F2` with a
  multi-selection: find/replace, prefix/suffix, numbering (start value
  and zero padding), and category format unification (`[Category]` /
  `(Category)` / `【Category】` / remove)
- The batch dialog is an editable sheet (current name → new-name
  cell): the pattern fills the cells, then each cell can be
  hand-edited (manual cells survive later pattern tweaks).
  Tab/Enter moves between cells; select rows and paste to fill.
  Conflicting, duplicate, or invalid names are excluded and marked
- Extensions are protected by default and only change when you
  explicitly enable it. Split archives rename all parts together
- Excel-style inline editing: click a name to edit in place (Tab
  next, Enter down, Esc cancel); paste multi-line text with several
  rows selected to fill names in order. Changed rows highlight,
  conflicts mark immediately, apply/discard all at once
- One undo step is offered after applying. Copy/move/new-folder/
  extract are deliberately left to Explorer

### Per-book settings (overrides)
- Global settings are the defaults; a book's own settings win.
  In the reader overflow menu (⋯), "This book" groups are reading
  mode, filename encoding, cover (alone/offset), margin trimming
  (on/strength), image adjustment
  (brightness/contrast/gamma/grayscale/invert), and text (font size /
  line spacing / margin / theme dark-light-sepia). The text group
  shows only for EPUB/TXT books. Changes here save for that book
  only; manual reading-mode switches and the cover-offset shortcut
  (`O`) use the same per-book structure
- Overridden groups show a dot (●), as does the overflow button.
  The ↺ button resets one group; "Reset this book's settings"
  returns everything to the global defaults
- The matching rows in the settings panel are the global
  defaults. Scroll column width/gap stay global-only
- Overrides follow renames and are removed on delete

### Deleting

- While reading: `Del` sends the current volume to the Recycle Bin,
  `Shift+Del` deletes it permanently
- In the library: Ctrl/Shift+click, rubber-band drag on empty space,
  select-mode checkboxes, or Shift+arrow keys to multi-select,
  `Ctrl+A` to select all, then delete in bulk. The top bar shows the
  selection count and total size. Deleting a folder asks for
  confirmation with an extra warning
- Locations without a Recycle Bin (NAS etc.) say "permanent" in the
  first confirmation popup, so one approval is enough
- Split archives: all parts are deleted together
- Library item right-click menu: Open / Open from start (only when the
  saved resume page is past the start) / Edit name / Rename
  (pattern batch) / Delete / Delete permanently / View archive contents (archive and
  chapter items only) / Show location. With a multi-selection, Open
  from start and View archive contents are omitted and pattern
  rename/delete apply to the whole selection
- Reader right-click menu: Show in Explorer / View archive contents
  (disabled for non-archives)

### Keyboard shortcuts

Reader:

| Key | Action |
|---|---|
| ← → | Turn page (single page: right is always next; direction setting applies to two-page spreads) |
| Space / PgDn / ↓ | Next page (in vertical scroll / text / fit-width or original: scroll down; Space/PgDn at the very bottom goes to the next volume/chapter) |
| PgUp / ↑ | Previous page (in scroll views: scroll up; PgUp/Shift+Space at the very top goes to the previous volume/chapter) |
| Shift+Space | Scroll up in scroll views |
| Backspace | Previous page |
| Ctrl+PgDn / Ctrl+PgUp | Jump 10 pages forward / back |
| `[` `]` | Previous / next volume or chapter |
| Home / End | First / last page |
| Tab | Show/hide menus (edge hover also shows them) |
| M / D / R / A / T | Mode / spread / direction / fit / thumbnail drawer |
| `.` | Overflow menu |
| C | Table of contents (EPUB/TXT/DOCX/HWPX text books only) |
| E / Shift+E | View archive contents / Show in Explorer |
| 5 | Vertical scroll |
| 6 / 7 | Two-page spread right-to-left / left-to-right |
| 2 | Toggle two-page spread |
| 8 / 9·1 / 0 | Fit width / fit screen / original size (zoom reset). 3 and 4 are unassigned |
| G / O | Magnifier / cover offset (per-book) |
| + / - | Zoom in / out (`=`/`_` also work) |
| Shift+R | Rotate 90° |

Library and global:

| Key | Action |
|---|---|
| Ctrl+O / Ctrl+Shift+O | Open file (archive filter) / open folder |
| Ctrl+F | Search the library |
| Ctrl+, | Open/close settings |
| B | View-basis/sort menu (library) |
| `.` | Overflow menu (library/reader) |
| S / I / V / U | Select mode / meta info / grid-list / duplicates only (library overflow items) |
| Arrow keys / Home / End | Move between items / first-last item (library, from the focused item) |
| Shift+arrow keys | Extend selection range (library) |
| Enter / Space | Open the focused item (library) |
| Ctrl+A | Select all (library) |
| Ctrl+V | With several rows selected, paste multiple lines to fill names in selection order (inline rename) |
| F2 | Edit name (pattern batch rename with a multi-selection) |
| Del / Shift+Del | Delete to Recycle Bin / permanently (reader: current volume; library: selection) |
| F / F11 / Alt+Enter | Toggle fullscreen |
| ? or H | Shortcut help |
| Alt (hold) | Show shortcut hint badges on toolbar/menu buttons |
| Esc | Step back: close popups / contents / archive contents / context menu / help / settings → exit fullscreen → close thumbnail drawer or reader → list → clear search/selection → chapter list to parent book list, otherwise parent folder → at a drive/share root, once more goes to the start screen (recent folders) |

Mouse:

| Input | Action |
|---|---|
| Mouse wheel | Pages: turn; scroll mode: vertical move; while zoomed: pan (Shift+wheel sideways) |
| Ctrl+wheel | Zoom (vertical scroll: column width); drag to pan. No double-click zoom |
| Ctrl+wheel in library | Thumbnail size |
| Left/right click (outer 2/5) | Previous / next page (two-page spreads follow direction; disabled while zoomed) |
| Center click / drag (middle 1/5) | Toggle menu / move window |
| Drag in scroll mode | Scroll pages (inertia on release) |
| Mouse back/forward buttons | Previous / next page (Shift: previous / next volume) |
| Right-click (library/reader) | Item menu / reveal and archive contents |
| Ctrl/Shift+click, drag on empty space | Multi-select (library, rubber-band selection) |
| Right index rail click/drag | Quick jump by ㄱ–ㅎ / A–Z section (follows the view basis) |

Letter shortcuts don't fire with Ctrl/Meta/Alt held, nor while focus
is in a text field such as search (fullscreen `F11`/`Alt+Enter`,
`Ctrl+,` and Esc are the exceptions). Ctrl+F is find, not fullscreen.

## Explorer context menu

- Targets: `.zip .cbz .rar .cbr .7z .cb7 .tar .cbt .tgz .txz .tbz2
  .tzst` files (12 types), folders, and folder background
- Menu label: **ViewShelf로 열기** ("Open with ViewShelf"; the label
  is Korean even with the English UI). EPUB/TXT/DOCX/HWPX files are not
  registered — open those from the library or by drag & drop. The
  default double-click association is left untouched
- Registered automatically on first launch; moving the exe updates the
  path on next launch
- Register/unregister in app settings (⚙). Unregistering stops the
  automatic re-registration
- Stored under `HKCU\Software\Classes\...` — no admin rights needed

## Settings and cache locations

- Settings + thumbnails: a single `viewshelf.db` file (SQLite) next to
  the exe. Settings and cover/drawer thumbnails live only in this file;
  no per-file thumbnail litter. Path-bearing entries (recent folders,
  resume, per-folder view, per-book settings, folder index) live in
  the same DB (see [Privacy](#privacy)). (If that folder isn't writable,
  `%APPDATA%\ViewShelf\` is used instead.) An existing
  `comic-viewer.db` from Comic Viewer v1.x is migrated automatically.
  - Thumbnail limits: 200 MB total, 2,000 entries, 30-day expiry by
    default (adjustable), LRU eviction, covers capped at 480px (a
    160px preview fills in first and is replaced in the background;
    existing 720px covers are reused), generated at low priority for
    visible items plus a lookahead in the scroll direction (items
    scrolled past quickly are skipped)
  - Thumbnail encryption on by default: ChaCha20-Poly1305 with the key
    wrapped by Windows DPAPI (bound to this PC and account). If the DB
    moves to another PC, settings still read fine but thumbnails can't
    be decrypted and are regenerated automatically. Can be turned off
    in settings
  - "Clear thumbnail cache" in settings wipes them in one go
    (+VACUUM); an auto-delete-on-exit option exists too. A corrupt DB
    is backed up (`.corrupt-*`) and recreated
  - Legacy `comic-viewer-settings.json` and file-based thumbnail caches
    are migrated into the DB on first launch and the originals cleaned
    up
- Page cache: `%TEMP%\viewshelf-cache\`. Opening an archive only lists
  its entries; pages are extracted individually when viewed and cached
  here, so a multi-GB archive opens instantly and only the pages you
  jump to get extracted. Page cache is LRU-capped at 500 MB, total
  cache at 2 GB, auto-trimmed; can be cleared in settings. Only
  abnormal entries over 512 MB for a single page are skipped.
- Password-protected archives open via a password dialog. Entered
  passwords are remembered for the session and tried automatically on
  the next volume of a series (up to 8 most recent). If you enable
  saving in settings, they are stored in the DB **wrapped with DPAPI**
  (never plaintext, won't unwrap on another PC/account). Note: 7-Zip
  only accepts passwords via the `-p` command-line argument, so while
  extraction runs, other processes of the same user can see it in the
  process list — that exposure is a limitation of the 7-Zip approach.
- Supported images: jpg, jpeg, png, webp, gif, avif, jxl, bmp, jfif,
  tif, tiff (no HEIC; JXL is converted to PNG by a built-in decoder).
  Hidden files, `__MACOSX` and the like are excluded; images in nested
  folders are included in natural-sort order.

## Privacy

No reading-history list is kept. The following, however, are stored
in `viewshelf.db` **with paths in plaintext**. Thumbnail encryption
and DPAPI-wrapped passwords do not hide these paths, so unlike the
log, the DB file itself is not meant for sharing (sharing it can
reveal recent folders and the book you were reading).

- **Recent folders**: up to 12 recently opened folder paths (stored
  in settings). Remove one or clear all on the start screen; turning
  the feature off in settings deletes the list
- **Resume**: per-item reading progress (path, display name, page,
  plus scroll ratio for text books; default up to 200 items,
  adjustable 0–1000, oldest pruned first). Turning it off or
  clearing it in settings deletes the records
- **Per-folder view**: view basis and sort order keyed by folder /
  chapter-list path (up to 1,000 entries, oldest pruned first)
- **Per-book settings**: override values keyed by book path (plus the
  nested entry name for nested items; up to 5,000 entries). They
  follow renames, are removed on delete, and "Reset this book's
  settings" clears that book's entry
- **Folder index cache**: ㄱ–ㅎ/A–Z section data keyed by folder path
  (up to 1,000 entries)

There is no dedicated button that wipes per-folder view, per-book
settings and the folder index all at once. To erase everything, quit
the app and delete `viewshelf.db` — settings and thumbnails go with
it.

- **Diagnostic log**: when opening/extraction fails, a `viewshelf.log`
  is written next to the settings file (openable from the settings
  panel; rotated to `viewshelf.log.1` past 1 MB, one generation
  kept). It records **no filenames, paths, titles or author names** —
  only the stage (open/scan/extract), error kind (password needed, no
  images, extraction failed, …), file extension, and self-check
  results (cache writability, embedded 7-Zip runnable). Panic
  messages are recorded by kind only, never verbatim. The log is safe
  to share as-is; it reveals nothing about what you read.
- Cache filenames are hash/page-number based, so original filenames
  don't leak there either.
- Thumbnails are encrypted by default (see above), saved passwords are
  DPAPI-wrapped and off by default, and nothing is sent over the
  network.

## How it works

- Frontend is vanilla JS; IPC goes through Tauri invoke and the asset
  protocol (`src/bridge.js`).
- Archive extraction uses an embedded 7-Zip console binary (`7z.exe` +
  `7z.dll`) unpacked to `%TEMP%` on first use, so ZIP/7z/RAR all share
  one path and the distribution stays a single exe.
- Streaming access: opening = listing entries only. The current page is
  extracted first, the next page prefetched, and in-flight extraction
  is cancelled on slider jumps / volume changes. ZIP allows per-entry
  random access, so jumps are fast. Solid 7z/RAR may need decoding from
  the block start, so contiguous ranges are extracted in one 7-Zip run
  and cached pages are never re-extracted. Vertical scroll extracts /
  decodes only pages near the viewport.
- EPUBs are parsed directly as ZIP: only body text, table of contents
  and cover come out. TXT files get encoding detection and
  chapter-heading splitting. Neither runs or loads markup, scripts or
  external resources from inside the book.

## Building

The repository carries no binaries. Two build inputs are fetched /
generated locally first (both are gitignored):

```bash
python3 scripts/fetch_vendor.py   # vendor/7z.exe + vendor/7z.dll
pip install pillow
python3 scripts/make_icon.py      # src-tauri/icons/* + src/icon.png
```

`fetch_vendor.py` downloads the pinned official 7-Zip 26.06 x64
installer from the [ip7z GitHub release](https://github.com/ip7z/7zip/releases),
verifies its SHA-256, extracts `7z.exe`/`7z.dll` (using a system
7z/7zz if present, else a silent install into a temp dir on Windows),
verifies their SHA-256 too, and places them in `vendor/`. They are
embedded into the exe at build time, so this step is required.
`make_icon.py` regenerates the app icon (PNG + multi-size ICO) and the
start-screen icon from code. GitHub Actions
(`.github/workflows/build.yml`) runs exactly these steps on a Windows
runner, builds, and uploads the portable zip; pushing a `v*` tag also
publishes it as a GitHub release.

### On Windows

Requirements: Rust (stable, MSVC toolchain), Visual Studio Build Tools
(C++), WebView2 runtime, Python 3 (for the two scripts above).

```powershell
python scripts\fetch_vendor.py
pip install pillow; python scripts\make_icon.py
cd src-tauri
cargo build --release --locked
# Output: target\release\viewshelf.exe  (this single file is the distribution)
# Package the portable zip from the repo root:
#   python scripts\release.py --exe src-tauri\target\release\viewshelf.exe
```

### Cross-building from Linux (cargo-xwin)

Requirements: Rust, clang/lld, cargo-xwin, Python 3 + Pillow, and a
system `7z`/`7zz` for `fetch_vendor.py` extraction.

```bash
python3 scripts/fetch_vendor.py
pip install pillow && python3 scripts/make_icon.py
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
cd src-tauri
cargo xwin build --release --locked --target x86_64-pc-windows-msvc
# Output: target/x86_64-pc-windows-msvc/release/viewshelf.exe
```

QA fixtures are likewise not in the repo; regenerate them with
`python3 qa/make_fixtures.py` (needs Pillow + py7zr; see
`qa/FIXTURES.md`).

`python3 scripts/release.py` cross-builds and packages the portable zip
(`releases/viewshelf-portable-v<version>.zip`: the exe, `README.txt`
with links, and the manual/FAQ under `docs/`);
`--skip-build` reuses an existing exe.

After changing dependencies, regenerate the crate license list:
`python3 scripts/gen-licenses.py` (embedded in the settings "About"
section).

## Project structure

```
src/                    Frontend (vanilla JS)
  bridge.js             Wraps Tauri invoke/events as a window.viewer API
  core.js               Pure logic (natural sort, categories, duplicates, Esc staging, …)
  js/                   Per-screen modules (library/reader/shortcuts/menus/
                        settings/resume/recent folders/rename/delete/text books/i18n, …)
src-tauri/
  src/main.rs           App entry, window/fullscreen, commands, settings, single instance
  src/library.rs        Library module entry point
  src/library/          Folder scan, archive open/extract/cache, covers,
                        nested/split, passwords, EPUB/TXT/DOCX/HWPX text books
  src/db.rs             Settings+thumbnail SQLite DB, thumbnail encryption (DPAPI key wrap),
                        resume, per-folder view, per-book settings, folder index
  src/delete.rs         Delete planning/execution (Recycle Bin vs permanent)
  src/rename.rs         Rename execution/undo
  src/registry.rs       Explorer context menu register/unregister (HKCU)
  src/core.rs           Pure logic (natural sort, classification) + unit tests
vendor/                 Embedded 7z.exe / 7z.dll and their license
```

Core logic tests: `rustc --edition 2021 --test src-tauri/src/core.rs -o /tmp/core-test && /tmp/core-test`

QA: `qa/run_qa.sh` verifies 58 fixtures (opening/sorting/failure cases,
disguised extensions, CP949/Shift-JIS filenames, passwords, split and
nested archives, TAR family, AVIF/JXL, ComicInfo, long names, malicious
archives, DB security) plus runtime-generated hostile cases; all are
hard checks with a non-zero exit on failure. `qa/run_fake7z_tests.sh`
verifies the fake 7z itself (63 cases). Real RAR decoding and Windows
GUI behavior still need on-device confirmation. Rust unit tests include
a 1,800-case filename matrix and 20,000-case random Unicode fuzz
(no-panic) run.

## Support

ViewShelf is free and open source. If it is useful to you, a coffee
is appreciated.

<a href="https://www.buymeacoffee.com/perhapsspy" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" style="height: 60px !important;width: 217px !important;" ></a>

## License

ViewShelf is released under the [MIT License](LICENSE).

Third-party notices:

- **7-Zip** (`vendor/7z.exe`, `vendor/7z.dll`): by Igor Pavlov,
  **version 26.06 (x64)**, console binaries from the official
  distribution at https://www.7-zip.org/. Distributed under the GNU
  LGPL plus the unRAR license restriction (parts BSD 2/3-Clause); full
  text in `vendor/License-7zip.txt`. Source code is available from
  https://www.7-zip.org/. The unRAR restriction means it may not be
  used to recreate the RAR compression algorithm (this app only
  extracts).
  - `7z.exe` SHA256: `dc0493429fe28136fcb177a0e77c9875cbb3b0bff5f2f8eeba4df302e98cef76`
  - `7z.dll` SHA256: `500db9eb17f3c21b729ba41dd02ecfe1823da05028c7e4ba129084cc74cc364e`
- Tauri and Rust crates: each package's own license. The full list is
  embedded in the app's settings "About" section (regenerate with
  `scripts/gen-licenses.py`).

## SmartScreen warning

The distributed exe is unsigned by default. Three options, with
**different scopes**:

### 1. Unblock the file (personal use, simplest)
Downloaded files carry Mark of the Web, which triggers SmartScreen.
- Right-click the zip → Properties → check "Unblock" at the bottom →
  OK, **then** extract (unblocking the extracted exe works too)
- Effect: this copy runs without a warning. Repeat for each new
  version.

### 2. Self-sign + local trust (this PC only)
`scripts/sign-selfsigned.ps1` creates a self-signed certificate, signs
the exe, and registers it in this PC's trust stores (Trusted Root /
Trusted Publishers).

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sign-selfsigned.ps1 -ExePath .\viewshelf.exe
```

- Requires `signtool.exe` from the Windows SDK
- Effect: the warning disappears **only on this PC**. Other PCs don't
  trust the certificate. Re-sign each new exe (the certificate is
  reused).

### 3. Proper code signing (for wider distribution)
- **Azure Artifact Signing** (formerly Trusted Signing): from
  $9.99/month, but individual developers only in the US/Canada; in
  Korea only organizations can apply.
- **OV certificate**: roughly $99–$300/year depending on vendor (key
  must live on a hardware token / cloud HSM, which can add cost).
  Available worldwide.
- **EV certificate**: $300+/year. Since 2024 EV no longer bypasses
  SmartScreen instantly, so it isn't worth buying just to avoid the
  warning.
- Common limit: even properly signed, **SmartScreen warns at first.**
  Reputation builds as downloads/installs accumulate under the same
  publisher name (reportedly weeks, hundreds of installs), after which
  the warning goes away.

For personal use option 1 is enough; option 2 if unblocking each time
gets old.

## Microsoft Store

Not decided. For now ViewShelf ships as a portable exe; a Store release
may be revisited later.

## Changelog

See [CHANGELOG.md](CHANGELOG.md) (Korean).
