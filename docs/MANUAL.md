# ViewShelf Manual

[한국어](MANUAL.ko.md) · [FAQ](FAQ.md)

ViewShelf is a portable Windows viewer for image collections.
Browse archives, image folders, and EPUB/TXT/DOCX/HWPX documents
like books on a shelf, and read them page by page or as a vertical
scroll.

## 1. Installation and first run

- There is no installer. Extract `viewshelf-portable.zip`, put
  `viewshelf.exe` wherever you like, and run it.
- Settings and thumbnails live in a single `viewshelf.db` file
  next to the exe, so moving the folder moves everything (see
  section 7).
- Requires the Microsoft Edge WebView2 runtime (included with
  Windows 10/11).
- The exe is not code-signed, so SmartScreen may warn on first
  run. Choose "More info → Run anyway". Alternatively, check
  "Unblock" in the zip file's Properties before extracting, and
  it runs without a warning. Repeat for each new version.
- Updates: at startup the app checks for a new version (turn
  this off in settings) and shows a notice bar when one exists.
  Nothing downloads until you click. The new exe is
  hash-verified, the current exe is kept as `.exe.old`, and the
  app restarts into the new version; the old exe is deleted
  only after the new version has started successfully, and
  restored if the restart fails. Manual updating works too:
  download the new zip and replace the exe. Settings and
  thumbnails stay in `viewshelf.db` and carry over.
- Coming from Comic Viewer (v1.x)? Put `viewshelf.exe` in the
  same folder and the old `comic-viewer.db` is migrated to
  `viewshelf.db` automatically on first launch (settings,
  thumbnails, and saved passwords included).
- The app starts windowed by default and remembers window
  size/position. Fullscreen / maximized / windowed at startup is
  a setting. Toggle fullscreen with `F` / `F11` / `Alt+Enter`
  or the button.

## 2. Opening books

- **Open folder**: "Open folder" in the top-bar Open menu, or
  `Ctrl+Shift+O`, picks a parent folder and shows its volumes as
  a cover list. The folder picker lists folders only; images and
  files inside appear in the list after opening.
- **Open file**: "Open file (incl. images)" in the Open menu, or
  `Ctrl+O`, opens a single image or archive. Opening a
  single image shows the images in its folder starting from that
  page.
- **Drag & drop**: drop files/folders from Explorer onto the
  window. Several items from one folder open that folder's list;
  a mix from different folders opens only the first.
- **Explorer right-click**: "ViewShelf로 열기" ("Open with
  ViewShelf"; the menu label stays Korean) is registered
  automatically on first launch. Targets are 12 archive types
  (`.zip .cbz .rar .cbr .7z .cb7 .tar .cbt .tgz .txz .tbz2
  .tzst`), folders, and folder background. EPUB/TXT/DOCX/HWPX
  files are not registered — open those from the library or by
  drag & drop. The default double-click association is left
  untouched. Moving the exe re-registers the new path on next
  launch; register/unregister is in settings (unregistering
  stops automatic re-registration). Stored under
  `HKCU\Software\Classes\...`, so no admin rights are needed.
- **Start screen**: the app starts on the start screen; the last
  folder is never auto-opened. Recent folders (up to 12) and
  continue-viewing items are shown, each removable individually,
  all at once, or with saving turned off. Missing local folders
  are pruned automatically, but UNC/NAS paths are kept even
  while unreachable.

## 3. Supported formats

- **Archives**: ZIP, CBZ, RAR, CBR, 7z, CB7, and the TAR family
  (tar / tar.gz / tar.xz / tar.bz2 / tar.zst / cbt). Formats are
  detected by file signature, so a mislabeled extension still
  opens.
- **Image folders**: a folder of images is one volume/chapter.
  Supported images: jpg, jpeg, png, webp, gif, avif, jxl, bmp,
  jfif, tif, tiff, hif/heic/heif (HEIF renders through the Windows
  shell when the HEIF Image Extensions are installed, with an
  install notice otherwise; JXL is converted to PNG by a built-in
  decoder). Camera cards open directly: a DCIM folder with one
  photo folder unwraps to its contents, and pages stream on
  demand so slow removable media stays responsive. Hidden files and `__MACOSX` are excluded; images in
  nested folders are included in natural-sort order.
- **Documents**: EPUB, TXT, DOCX, HWPX. EPUB uses its embedded
  cover and table of contents; TXT gets encoding detection
  (CP949/UTF-8/UTF-16) and chapter-heading splitting; DOCX/HWPX
  extract body text. Text renders as plain text only, so book
  scripts and external resources never run or load.
- **RAW photos**: TIFF-family RAW (CR2, CR3, NEF, ARW, DNG, ORF,
  RW2, PEF, RAF, SRW, …) shows its embedded preview JPEG. A
  same-stem JPG or HEIF is treated as a RAW pair and shown once.
- **PDF**: pages render once the optional pdfium plugin is
  installed. Without it, PDFs list normally and opening one
  shows the install notice bar.
- **Not supported**: legacy DOC/HWP.
- **Nested archives**: archives inside archives open too — the
  outer archive plus up to two nested levels; deeper nesting is
  refused for safety. TXT/EPUB/DOCX/HWPX inside an archive open
  as books, and an archive mixing images and text shows a
  chapter list.
- **Split archives**: `.part1.rar`, `.001`, and similar are
  supported. The first part must be in the same folder. Renaming
  and deleting apply to all parts together.
- **Passwords**: password-protected archives open via a password
  dialog. Entered passwords are remembered for the session and
  tried automatically on the next volume (up to 8 most recent).
  If saving is enabled in settings, they are stored in the DB
  wrapped with DPAPI (never plaintext). See the FAQ for details.
- **Wrapper layouts**: a wrapper folder inside an archive/folder
  is peeled transparently. An archive holding one folder — or one
  nested archive — plus a few small info files (`info.txt`,
  `info`, `.nfo`; up to 3, each 64 KB, 128 KB total) opens
  straight as the book; the info content shows under "Info" in
  the reader's More menu. Multiple chapter subfolders or nested
  archives become a chapter list (the info still follows into
  the reader).

## 4. Library (browsing)

- **View basis and sort order**: the basis (filename / title /
  category) and the sort order (ascending / descending /
  recently modified / oldest) are separate. Filename basis uses
  the raw filename including its category, title basis the title
  without the category, category basis groups by category and
  sorts by title inside a group. Search scope and the right
  index rail follow the basis. The choice is remembered per
  folder. Open the menu with the top-bar button or `B`.
- **Natural sort**: all sorting is natural (chapter 2 <
  chapter 10; leading zeros, spaces, and full-width digits
  handled; Korean first).
- **Category chips**: leading filename categories like
  `[Category]` or `(Category)` show as chips; clicking a chip
  searches that category. Turn off "Split category prefix" in
  settings to show and sort by raw filename instead.
- **Search**: the top search box or `Ctrl+F`. Covers category,
  title, and filename.
- **Index rail**: click/drag the right rail to jump by ㄱ–ㅎ /
  A–Z section. It follows the view basis.
- **Grid/list and meta**: the overflow menu (⋯, `.` key) holds
  grid/list (`V`), meta info (`I`: format, size, modified date
  in one line), select mode (`S`), and duplicates only (`U`).
  The folder badge (📁) and duplicate badge stay visible even
  with meta off. Page count shows only for chapter items and
  books opened this session — archives are never opened just to
  count.
- **Duplicates**: items with the same size + normalized name
  (ignoring copy suffixes, case, and spacing) get a "Dup ×N"
  badge. The overflow menu can show duplicates only or select
  every copy except the first, wired into the delete flow. File
  contents are never hashed.
- **Thumbnail size**: `Ctrl+wheel` in the library.
- **Multi-select**: Ctrl/Shift+click, rubber-band drag on empty
  space, select-mode checkboxes, or Shift+arrow keys;
  `Ctrl+A` selects all. The top bar shows the selection count
  and total size.
- **Renaming**: clicking a name, `F2` on a single item, or
  right-click "Edit name" edits inline in the cell (Tab next,
  Enter down, Esc cancel). Select several rows and paste
  multi-line text to fill names in order. Right-click "Rename
  (pattern batch)" or `F2` with a multi-selection opens the
  pattern dialog: find/replace, prefix/suffix, numbering (start
  value and zero padding), and category format unification
  (`[Category]` / `(Category)` / `【Category】` / remove). The
  pattern fills editable cells, each cell can then be
  hand-edited, and conflicting, duplicate, or invalid names are
  excluded and marked. Extensions are protected by default and
  only change when explicitly enabled. One undo step is offered
  after applying. Copy/move/new-folder/extract are deliberately
  left to Explorer.
- **Deleting**: `Del` sends to the Recycle Bin, `Shift+Del`
  deletes permanently. Deleting a folder asks for confirmation
  with the inner file count and size. Locations without a
  Recycle Bin (NAS etc.) say "permanent" in the first
  confirmation popup, so one approval is enough. Split archives
  delete all parts together. Items inside an archive cannot be
  deleted individually: deleting a chapter or nested archive
  deletes the whole outer file, and reading continues with the
  next item outside it.
- **Convert to ZIP**: a single archive can be converted to a
  plain ZIP from its overflow menu; large non-ZIP archives also
  get a suggestion bar. Conversion replaces the original file
  and keeps only the images. Non-image entries (info text,
  ComicInfo, and similar) are dropped and any password is
  removed. A confirmation dialog states this first, including
  how many non-image entries would be lost. Chapters, nested
  archives, and multi-book containers cannot be converted.
  Duplicate entry names, and output beyond plain ZIP limits
  (4 GB total or per file, 65,535 entries), are refused.
- **Right-click menu**: Open / Open from start (only when the
  saved position is past the start) / Edit name / Rename
  (pattern batch) / Delete / Delete permanently / View archive
  contents (archive and chapter items only) / Show in Explorer.
  With a multi-selection, Open from start and View archive
  contents are omitted.
- **Large folders**: the list streams in progressively; you can
  navigate away or cancel mid-scan. Cover thumbnails are
  generated for visible items first at low priority.

## 5. Reading

- **Reading modes**: page turning (single page / two-page
  spread) and vertical scroll. The default is aspect-ratio
  auto-detection; `M` switches. A manual switch is saved for
  that book only.
- **Spread direction**: the left-to-right / right-to-left
  setting (`R`, `6`/`7`) applies only to two-page spreads. In
  single-page view, right is always next. "Show cover alone"
  and cover offset (`O`, shifts the pairing by one) can be set
  per book.
- **Click zones**: in page mode, clicking the left 2/5 goes to
  the previous page and the right 2/5 to the next (two-page
  spreads follow the direction setting). Clicking the center
  1/5 toggles the menus, and dragging from the center moves the
  window (disabled in fullscreen). While zoomed, click-turning
  is disabled and dragging pans instead.
- **Wheel**: page mode turns pages, vertical scroll scrolls,
  and while zoomed the wheel pans (Shift+wheel sideways).
  `Ctrl+wheel` zooms (in vertical scroll it adjusts column
  width). There is no double-click zoom.
- **Zoom**: `Ctrl+wheel`, `+`/`-`, or the magnifier (`G`).
  `Ctrl+wheel` zooms smoothly around the cursor, `+`/`-`
  around the viewport center. Holding the left button on the
  page zooms to 2x until released (move while holding to pan;
  can be turned off in settings). Fit
  modes are width (`8`) / screen (`9`·`1`) / original size
  (`0`, zoom reset), cycled with `A`. `Shift+R` rotates 90°.
- **Vertical scroll**: click-drag to scroll with inertia on
  release. Wheel scale, smooth-scroll duration/easing, inertia
  friction, and keyboard scroll amount are adjustable in
  settings (presets: snappy / smooth / heavy; separate wheel and
  touchpad scales), as are column width and image gap.
- **Floating bars**: the top/bottom bars appear on edge
  hover/click or `Tab` and hide as soon as you scroll or turn a
  page. 📌 pins them. They hold the page slider, thumbnail
  drawer (▦, `T`), and previous/next volume buttons.
- **Volume boundary**: at the last (or first) page, pressing
  next (or previous) once more moves to the next (or previous)
  volume — the boundary press is deliberate, so you never skip
  volumes by accident. It can be turned off in settings. `[` /
  `]` move to the adjacent volume/chapter directly.
- **Continue viewing**: progress is saved per book (default 200
  books, adjustable 0–1000 in settings). A saved book shows a
  thin progress bar at the bottom of its cover and appears under
  "Continue viewing" on the start screen. Opening it resumes
  automatically at the saved page (text books include the scroll
  position); right-click "Open from start" starts over.
  Finishing an item deletes its record, and the oldest entries
  are pruned first.
- **Info (metadata files)**: for an archive holding one folder
  or one nested archive plus small info files, their content
  shows under "Info" in the More menu.
- **View archive contents**: More menu or `E`. Lists the
  archive's entries without extracting anything; filter by name
  and click a page entry to jump to that page. Symlink entries
  are excluded and marked 🔗.
- **Contents**: text books (EPUB/TXT/DOCX/HWPX) open a table of
  contents with `C`.
- **This book settings**: the More menu's "This book" groups —
  reading mode, filename encoding, cover, margin trimming,
  image adjustment (brightness/contrast/gamma/grayscale/invert),
  and text (font size / line spacing / margin / theme) — apply
  to that book only and override the global defaults. Overridden
  groups show a dot (●); the ↺ button resets one group and
  "Reset this book's settings" resets all. Overrides follow
  renames and are removed on delete.
- **LUT preview**: the More menu's "LUT preview" applies a
  built-in preset (film, cinema, vintage, mono, warm/cool,
  high/low contrast) or your own .cube file (1D/3D) at
  0-100% strength. Loaded files stay in the list across
  restarts and can be removed from it. Page mode only;
  original files are never changed.
- **Deleting while reading**: `Del` sends the current volume to
  the Recycle Bin, `Shift+Del` deletes it permanently.

### Shortcut summary

| Key | Action |
|---|---|
| ← → | Turn page (single page: right is next; direction applies to spreads) |
| Space / PgDn / ↓ | Next page (scroll views: scroll down; at the bottom, next volume) |
| PgUp / ↑ / Shift+Space | Previous page / scroll up (at the top, previous volume) |
| Ctrl+PgDn / Ctrl+PgUp | Jump 10 pages |
| `[` `]` | Previous / next volume or chapter |
| Home / End | First / last page |
| Tab | Show/hide menus |
| M / D / R / A / T | Mode / spread / direction / fit / thumbnail drawer |
| 5 / 6 / 7 / 2 | Vertical scroll / spread right-to-left / spread left-to-right / toggle spread |
| 8 / 9·1 / 0 | Fit width / fit screen / original size |
| G / O / + / - / Shift+R | Magnifier / cover offset / zoom in / zoom out / rotate 90° |
| `.` / C / E / Shift+E | More menu / contents (text) / archive contents / show in Explorer |
| Ctrl+O / Ctrl+Shift+O | Open file / open folder |
| Ctrl+F / Ctrl+, / B | Search library / settings / basis·sort menu |
| S / I / V / U | Select mode / meta / grid-list / duplicates only |
| F2 / Del / Shift+Del | Edit name (multi: pattern batch) / delete / delete permanently |
| F / F11 / Alt+Enter | Toggle fullscreen |
| ? or H | Shortcut help |
| Alt (hold) | Show shortcut hint badges on buttons |
| Esc | Step back: close popups/menus/settings → exit fullscreen → close drawer/reader → clear search/selection → parent folder → at a drive/share root, once more goes to the start screen |

Letter shortcuts don't fire with Ctrl/Meta/Alt held, nor while
focus is in a text field such as search (fullscreen
`F11`/`Alt+Enter`, `Ctrl+,`, and Esc are the exceptions). Mouse
back/forward buttons turn pages (Shift: previous/next volume).

## 5.5 Photo culling and plugins

- Opening a photo folder lists photos as covers; clicking one
  pages through every photo in the folder.
- Rate `0`-`5`, pick `P`, reject `X` — in the photo view and on
  library multi-selections, plus context-menu and selection-bar
  buttons. Auto-advance after rating is a setting.
- Marks save to `.xmp` sidecars and the DB in parallel;
  Lightroom/Bridge/Capture One read the same sidecars, and
  existing sidecar fields are preserved. Sidecar saving can be
  turned off in settings.
- Folders with photos show filter chips (all / pick / reject /
  unrated / rating threshold), plus a bulk reject-delete button
  when rejects exist.
- Compare: select 2-4 photos and press `C`. Wheel zoom and drag
  pan stay synchronized across cells; `Tab` moves focus and
  `0`-`5`/`P`/`X` rate the focused cell. `Esc` closes.
- EXIF lives under More → Info; a one-line overlay and a
  histogram can be enabled in settings.
- Deleting a RAW can take its paired JPG along (setting); the
  `.xmp` sidecar always goes with the photo.
- Plugins: RAW develop and PDF rendering ship as optional
  plugins to keep the core exe small. Download from the notice
  bar or Settings (Advanced > Plugins): the official release
  asset and hash manifest are verified, files land in `plugins/`
  next to the exe. A plugin loads when first used, not at
  startup, so installing applies without restart. The network
  is used for the startup update check (can be turned off) and
  when you click download. On failure, retry from the notice
  bar. Manual placement: put the release zip as-is, or its DLL,
  into the `plugins/` folder next to the exe or the settings
  folder's `plugins/`; only those two folders are searched, and
  a zip installs on first use. Replacing a DLL that is already
  loaded needs an app restart, which settings indicate. A
  `.sha256` file beside a DLL makes the app refuse to load it
  on hash mismatch.
- The RAW plugin develops through LibRaw (202611 snapshot):
  maker formats (CR2/CR3/NEF/ARW/ORF/RW2/PEF/RAF/SRW/DNG, …)
  with per-camera color matrices and the as-shot white
  balance, cropped to the camera's active area. Nikon HE/HE*
  NEF (Z6 III/Z8/Z9/Zf/ZR) develops too. The plugin zip
  carries `libraw.dll` plus its LGPL license text. Files LibRaw
  refuses fall back to the embedded preview.

## 6. Settings

Open settings with `Ctrl+,` or the gear button, and use its
search box to find items. Rows that differ from the default are
highlighted, and the ↺ button resets that one row to its
default.

- **General**: language (auto/Korean/English), split category
  prefix, library thumbnail size, continue-viewing on/off and
  its limit (0 = off, max 1000, default 200), recent folders
  on/off (up to 12). Turning continue-viewing or recent folders
  off asks whether to delete the existing records.
- **Reading defaults**: reading mode (auto-detect / page mode /
  vertical scroll), show cover alone, cover offset, don't
  upscale small images, margin trimming (on/strength), image
  adjustment (brightness/contrast/gamma/grayscale/invert).
  These are global defaults; per-book settings win.
- **Scroll**: column width, image gap, and scroll-feel presets
  with details (wheel/touchpad scale, smooth-scroll duration,
  easing, inertia friction, keyboard scroll amount). Column
  width/gap are global-only.
- **Text**: global defaults for font size, line spacing, margin,
  and theme (dark / light / sepia).
- **Screen · Startup**: background color, glass bar transparency
  (0–80%, default 45%), background transparency (0–80%, default
  0%; shows what is behind the window, opaque in fullscreen),
  volume-boundary movement, window state at startup. Text colors
  adapt automatically to a light background.
- **File**: remember archive passwords on/off. Turning it off
  deletes saved passwords.
- **Thumbnails·DB**: thumbnail encryption on/off, size cap
  (default 200 MB), count cap (default 2,000), expiry (default
  30 days), delete automatically on exit, current usage, and
  clear thumbnail cache.
- **Explorer · Diagnostics**: register/unregister the context
  menu, clear extraction cache, open diagnostic log.

## 7. Files: viewshelf.db, viewshelf.log, and the temp cache

### viewshelf.db (settings, thumbnails, records)

- Location: a single `viewshelf.db` file (SQLite) next to the
  exe. If that folder isn't writable, `%APPDATA%\ViewShelf\` is
  used instead.
- Contents: settings, cover/drawer thumbnails, continue-viewing
  progress, recent folders, per-folder view basis/sort, per-book
  settings, the folder index cache, and (if saving is enabled)
  DPAPI-wrapped passwords — all in this one file. Thumbnails do
  not litter the disk as separate files.
- Backup/move: copy this file along with the exe and settings
  and records come with it. For updates, replace only the exe.
- Reset: quit the app and delete this file to reset settings,
  thumbnails, and records all at once. A corrupt DB is backed up
  (`.corrupt-*`) and recreated.
- Thumbnail encryption: on by default. Thumbnails are encrypted
  with ChaCha20-Poly1305 and the key is wrapped by Windows DPAPI
  (bound to this PC and account). If the DB moves to another PC,
  settings still read fine but thumbnails can't be decrypted and
  are regenerated automatically. It can be turned off in
  settings.
- **Paths are plaintext**: recent folders, continue-viewing,
  per-folder view, per-book settings, the folder index, photo
  rating marks (path, rating, pick/reject flag), and the paths
  where the convert-to-ZIP suggestion was dismissed are stored
  with their paths in plaintext. Thumbnail encryption and
  DPAPI-wrapped passwords do not hide these paths, so the DB
  file itself is not meant for sharing — sharing it can reveal
  recent folders and the book you were reading.
- Thumbnail limits: 200 MB total, 2,000 entries, 30-day expiry
  by default (adjustable), LRU eviction, covers capped at 480px.
  "Clear thumbnail cache" in settings wipes them in one go, and
  an auto-delete-on-exit option exists.

### viewshelf.log (diagnostic log)

- Location: `viewshelf.log` next to `viewshelf.db`. The "Open
  diagnostic log" button in settings opens it directly.
- Privacy-first: it records **no filenames, paths, titles, or
  author names** — only the stage (open/scan/extract), error
  kind (password needed, no images, extraction failed, …), file
  extension, and self-check results (cache writability, embedded
  7-Zip runnable). Panic messages are recorded by kind only,
  never verbatim.
- Size cap: past 1 MB it rotates to `viewshelf.log.1`, one
  generation kept.
- Bug reports: the log is safe to attach as-is; it reveals
  nothing about what you read. Attaching it when reporting an
  open/extraction failure helps diagnosis. Do not attach the DB
  file.

### Temporary extraction cache

- Location: `%TEMP%\viewshelf-cache\` under the system temp
  folder. Opening an archive only lists its entries; pages are
  extracted individually when viewed and cached here, so a
  multi-GB archive opens instantly.
- Cleanup: the page cache is LRU-capped at 500 MB and the total
  cache at 2 GB, auto-trimmed. "Clear extraction cache" in
  settings empties it manually.
- Safe to delete: with the app closed, deleting this folder is
  safe; pages are simply re-extracted on next open. Cache
  filenames are hash/page-number based, so original filenames
  don't leak there either.

## 8. Troubleshooting

- **Won't open**: check the format is supported, the file isn't
  damaged, and the download finished. Split archives need the
  first part in the same folder; nesting is limited to the outer
  archive plus two levels. PDF and legacy DOC/HWP are not
  supported. Abnormal single pages over 512 MB and images over
  100 megapixels are not opened for safety; the reason shows as
  a placeholder.
- **Password keeps failing**: check Caps Lock and keyboard
  language. A DB created on another PC/account holds passwords
  DPAPI can't unwrap there, so they must be re-entered.
- **Thumbnails don't appear**: covers are generated for visible
  items first at low priority, so large folders take a while.
  Password-protected archives don't get automatic password tries
  for cover generation, so a cover may only appear after opening
  the book once and entering the password. If they still don't
  appear, clear the thumbnail cache in settings and reopen. A DB
  brought from another PC has undecryptable thumbnails that
  regenerate automatically.
- **Slow / NAS**: the list streams in and thumbnails generate
  for visible items first, but on a NAS, scanning and cover
  generation are bound by network speed. Solid 7z/RAR may need
  decoding from the block start on page jumps, so they can be
  slower than ZIP. Opening a book cancels thumbnail work
  immediately, so extraction wins while reading. Duplicate
  detection never hashes files, avoiding NAS cost.
- **Delete shows as permanent**: normal on locations without a
  Recycle Bin, such as a NAS. The confirmation popup says so.
- **Settings don't save**: if the exe folder isn't writable,
  `%APPDATA%\ViewShelf\` is used. A save failure is reported by
  toast, and the change then applies only to this session.
- **Checking the log**: "Open diagnostic log" in settings opens
  `viewshelf.log`. It contains no filenames or paths, so it can
  be attached to a bug report as-is (see section 7).
