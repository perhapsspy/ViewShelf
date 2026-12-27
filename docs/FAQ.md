# ViewShelf FAQ

[한국어](FAQ.ko.md) · [Manual](MANUAL.md)

## A file won't open. Why?

Usually one of the following:

- **Unsupported format**: legacy DOC/HWP are not supported,
  and PDF needs the optional pdfium plugin (opening a PDF
  without it shows the install notice bar). Archives must be
  ZIP/CBZ/RAR/CBR/7z/CB7/TAR-family;
  documents must be EPUB/TXT/DOCX/HWPX. Formats are detected by
  file signature, so a file with a wrong extension still opens.
- **Damaged file**: an unfinished download or a corrupted file
  fails listing or extraction. Check whether another archive
  tool can open it.
- **Password**: a password-protected archive asks for the
  password in a dialog. A wrong password won't open it.
- **Missing first split part**: a middle part such as
  `.part2.rar` or `.002` can't open on its own. The first part
  (`.part1.rar`, `.001`, …) must be in the same folder.
- **Deep nesting**: archives inside archives open up to the
  outer archive plus two nested levels. Deeper nesting is
  refused for safety.
- **Pixel/size caps**: images over 100 megapixels are not served;
  the reason shows as a placeholder. Abnormal single pages over
  512 MB are skipped too.
- **No images**: an archive with no readable images, or a
  document with an empty body, won't open. Symlink entries are
  excluded for safety.

You can check the failure in `viewshelf.log` via "Open diagnostic
log" in settings. The log records no filenames or paths.

## How are passwords stored?

- By default, an entered password is remembered only for the
  session. Opening the next volume of a series tries up to 8
  most recent passwords automatically. They are gone when the
  app exits.
- If "Remember archive passwords" is enabled in settings, they
  are stored in the DB (`viewshelf.db`) wrapped with Windows
  DPAPI — never plaintext, and they won't unwrap on another PC
  or account. Turning saving off deletes saved passwords.
- One limitation: the bundled 7-Zip only accepts passwords via
  the `-p` command-line argument, so while extraction runs,
  other processes of the same user can see it in the process
  list. That exposure is a limitation of the 7-Zip approach.

## It's slow on my NAS. Does delete use the Recycle Bin?

- The list streams in and cover thumbnails generate for visible
  items first at low priority, but folder scanning and cover
  generation are bound by network speed. Larger folders take
  longer to fill in.
- Opening a book cancels thumbnail work immediately, so
  extraction wins while reading. Solid 7z/RAR may need decoding
  from the block start on page jumps, so they can be slower
  than ZIP.
- Duplicate detection never hashes files, so it adds no NAS
  load.
- Locations without a Recycle Bin, such as a NAS, delete
  permanently. The first confirmation popup already says
  "permanent" — check before approving. It can't be undone.

## Where is the thumbnail cache? Is it encrypted? How do I clear it?

- Thumbnails live only inside `viewshelf.db` next to the exe;
  they never litter the disk as separate files. If the exe
  folder isn't writable, `%APPDATA%\ViewShelf\viewshelf.db` is
  used instead.
- Encryption is on by default: ChaCha20-Poly1305, with the key
  wrapped by Windows DPAPI (bound to this PC and account). If
  the DB moves to another PC, settings still read fine but
  thumbnails can't be decrypted and are regenerated
  automatically. It can be turned off in settings.
- Limits are 200 MB total, 2,000 entries, 30-day expiry by
  default (adjustable), with LRU eviction.
- To clear: "Clear thumbnail cache" in settings wipes them in
  one go. An auto-delete-on-exit option also exists.

## What about privacy? What is stored where?

- **Network**: used only for the startup update check (can be
  turned off in settings) and for plugin or update downloads
  you click. Nothing about your library is sent.
- **Log (`viewshelf.log`)**: written next to the DB and records
  **no filenames, paths, titles, or author names** — only the
  stage (open/scan/extract), error kind, file extension, and
  self-check results. Past 1 MB it rotates to `viewshelf.log.1`,
  one generation kept. It is safe to attach to a bug report
  as-is; it reveals nothing about what you read.
- **DB (`viewshelf.db`)**: no reading-history list is kept, but
  state storage is not zero. The following are stored **with
  their paths in plaintext**:
  - Recent folders: up to 12
  - Continue-viewing progress: default 200 books (setting
    0–1000)
  - Per-folder view basis/sort: up to 1,000 entries
  - Per-book settings: up to 5,000 entries
  - Folder index cache: up to 1,000 entries
  - Photo rating marks: photo path, rating, and pick/reject flag
  - Paths where the convert-to-ZIP suggestion was dismissed

  Thumbnail encryption and DPAPI-wrapped passwords do not hide
  these paths, so the DB file itself is not meant for sharing —
  sharing it can reveal recent folders and the book you were
  reading.
- **Temp cache (`%TEMP%\viewshelf-cache\`)**: extracted pages
  are cached here. Filenames are hash/page-number based, so
  original filenames don't leak. The page cache is LRU-capped
  at 500 MB and the total cache at 2 GB, auto-trimmed, and can
  be cleared in settings. With the app closed, deleting the
  folder is safe.

## How does deleting work?

- The default is the Recycle Bin: `Del` in the library or while
  reading sends the item/volume there, restorable from the
  Recycle Bin.
- `Shift+Del` deletes permanently. It can't be undone.
- Deleting a folder asks for confirmation with the inner file
  count and size. If the counting cap is hit, the popup says
  the actual size may be larger.
- Locations without a Recycle Bin (NAS etc.) say "permanent" in
  the first confirmation popup. A bulk delete mixing both kinds
  shows how many go to the Recycle Bin and how many are deleted
  permanently.
- Split archives delete all parts together. Items inside an
  archive cannot be deleted individually: deleting a chapter
  or nested archive deletes the whole outer file, and the next
  volume shown is the next item outside it.

## Is there auto-update?

The app checks for a new version at startup (turn it off in
settings if you prefer) and shows a notice bar when one exists.
Nothing downloads until you click: the new exe is hash-verified,
the current one is kept as `.exe.old`, and the app restarts into
the new version. The old exe is deleted only after the new
version has started successfully; if the restart fails, the old
exe is restored. Manual updating works too: download the new
zip and replace `viewshelf.exe` only. Settings, thumbnails, and
records live in `viewshelf.db` next to the exe and carry over.
If you move the exe to another folder, the Explorer context
menu re-registers to the new path on next launch.

## What about macOS support?

ViewShelf is currently Windows-only. No macOS build is provided,
and there is no confirmed plan for one.

## How do I open PDFs?

The PDF engine (pdfium) is an optional plugin so the core exe
stays small. Opening a PDF shows an install notice bar at the
bottom; clicking download verifies the hash, places the files
in `plugins/` next to the exe, and the PDF opens right away.
You can also install from Settings (Advanced > Plugins). For
manual placement, put the release zip as-is, or its DLL, into
the `plugins/` folder next to the exe (or the settings folder's
`plugins/`); only those two folders are searched, and a zip
installs on first use. Plugins load when first used, not at
startup. The network is used for the startup update check (can
be turned off) and when you click download.

## How are RAW photos shown? Where do ratings go?

The core extracts the embedded preview JPEG from the RAW file.
With the RAW develop plugin, LibRaw (202611 snapshot) develops
the sensor data, including compressed RAW (CR2/CR3/NEF/ARW, …)
and Nikon HE/HE* NEF, with per-camera color matrices and the
as-shot white balance. Ratings and pick/reject marks save to `.xmp` sidecars
and the DB in parallel, so other tools (Lightroom, …) share
them.

## How do I turn off continue-viewing (resume) saving?

- Turn off "Save continue-viewing progress" in settings; it asks
  whether to delete existing records, and progress is no longer
  saved.
- Or set the continue-viewing limit to 0 (default 200, max
  1000). Lowering the limit prunes the oldest entries first.
- To only erase records, use "Clear all" under Continue viewing
  on the start screen or "Clear continue-viewing" in settings.
  Finishing a book deletes its record automatically.

## How do I reset settings?

- Per item: rows that differ from the default are highlighted in
  settings, and the ↺ button resets that one row.
- Per book: "Reset this book's settings" in the reader's More
  menu clears that book's overrides only.
- Everything: there is no dedicated button. Quit the app and
  delete `viewshelf.db` next to the exe to reset settings,
  thumbnails, recent folders, continue-viewing, per-folder view,
  and per-book settings all at once. Copy the file first if you
  want a backup; putting the copy back restores the previous
  state (the thumbnail encryption key is bound to this PC and
  account, so thumbnails only decrypt there).

## SmartScreen warns on first run

The exe is not code-signed, which triggers the warning.

- Simplest: choose "More info → Run anyway" on the warning, or
  check "Unblock" in the zip file's Properties before extracting
  so it runs without a warning. Repeat for each new version.
- Self-signing and registering local trust removes the warning
  on this PC only; other PCs still warn.

## How do viewshelf.db and viewshelf.log work for backup/moving?

- `viewshelf.db`: copy it along with the exe and settings,
  thumbnails, and records come with it. Note that the thumbnail
  encryption key and saved passwords are DPAPI-bound to the
  current PC and account, so on another PC thumbnails regenerate
  automatically and passwords must be re-entered. Paths inside
  are plaintext, so don't share the file with others.
- `viewshelf.log`: no need to back it up. It exists for bug
  reports and contains no filenames or paths, so it can be
  shared as-is.
- The temp cache (`%TEMP%\viewshelf-cache\`) never needs
  copying; pages are re-extracted as needed.
