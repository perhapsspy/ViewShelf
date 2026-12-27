//! Folder scanning: classification, library items, image collection.

use super::*;

/* ---------------- long paths + signature sniffing ---------------- */

/// Path for filesystem/process arguments: on Windows, paths over 240
/// chars get the `\\?\` prefix so MAX_PATH does not bite. Display and
/// item paths always keep the plain form.
pub fn fs_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(windows_long_path(&path.to_string_lossy()))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Hard ceiling on one directory enumeration. Callers cap their
/// own use well below this; the ceiling exists so a pathological
/// folder (millions of entries) is never materialized whole.
pub(crate) const MAX_DIR_ENTRIES: usize = 100_001;

/// Stream a directory lazily: `f` sees each (name, display path,
/// entry) as the OS yields it and returns false to stop. Child
/// display paths are rebuilt from the unprefixed parent so a
/// `\\?\` prefix never leaks into item paths. Returns false when
/// the directory cannot be opened at all.
///
/// This is the only enumeration primitive: collecting the whole
/// listing into a Vec first (the old read_dir_entries_capped)
/// defeated every caller's early exit — classifying a subfolder
/// enumerated up to 4001 entries even when the first two already
/// decided it, which on a NAS was the dominant scan cost.
pub(crate) fn for_each_dir_entry_capped(
    dir: &Path,
    cap: usize,
    cancelled: &dyn Fn() -> bool,
    f: &mut dyn FnMut(String, PathBuf, fs::DirEntry) -> bool,
) -> bool {
    let Ok(rd) = fs::read_dir(fs_path(dir)) else { return false };
    let mut seen = 0usize;
    for e in rd.flatten() {
        if seen >= cap {
            break;
        }
        if seen % 256 == 255 && cancelled() {
            break;
        }
        seen += 1;
        #[cfg(test)]
        DIR_ENTRIES_YIELDED.with(|c| c.set(c.get() + 1));
        let name = e.file_name().to_string_lossy().into_owned();
        if !f(name.clone(), dir.join(&name), e) {
            break;
        }
    }
    true
}

// Test-only enumeration counter (thread-local: classification
// runs on the caller's thread), so tests can prove early exits
// really stop enumerating instead of collecting first.
#[cfg(test)]
thread_local! {
    static DIR_ENTRIES_YIELDED: std::cell::Cell<usize> = std::cell::Cell::new(0);
}

#[cfg(test)]
pub(crate) fn reset_dir_entries_yielded() {
    DIR_ENTRIES_YIELDED.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn dir_entries_yielded() -> usize {
    DIR_ENTRIES_YIELDED.with(|c| c.get())
}

/// Sniff an archive signature from the first `bytes` of a file.
/// 8 bytes during library scans (cheap), 512 when opening (tar magic).
pub(crate) fn sniff_file(path: &Path, bytes: usize) -> Option<ArchiveFormat> {
    let mut buf = vec![0u8; bytes];
    let mut file = fs::File::open(fs_path(path)).ok()?;
    let mut filled = 0usize;
    while filled < bytes {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    sniff_format(&buf[..filled])
}

/// Resolve a split-volume part to its first volume when that file
/// exists next to it; otherwise return the path unchanged.
pub(crate) fn first_part_path(path: &Path) -> PathBuf {
    let Some(name) = path.file_name().map(|s| s.to_string_lossy().into_owned()) else {
        return path.to_path_buf();
    };
    if is_first_part(&name) || split_part_info(&name).is_none() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    for candidate in first_part_candidates(&name) {
        let candidate_path = parent.join(&candidate);
        if candidate_path != path && fs::metadata(fs_path(&candidate_path)).is_ok() {
            return candidate_path;
        }
    }
    path.to_path_buf()
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) is_dir: bool,
    pub(crate) is_symlink: bool,
    pub(crate) size: u64,
    pub(crate) mtime: f64,
}

pub(crate) fn read_entries(dir: &Path) -> Vec<Entry> {
    read_entries_counted(dir).0
}

pub(crate) fn read_entries_cancellable(
    dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Vec<Entry> {
    read_entries_counted_cancellable(dir, cancelled).0
}

/// read_entries plus the raw directory-entry count (including
/// skipped names), so callers that need a cache fingerprint do
/// not enumerate the folder a second time just to count it.
pub(crate) fn read_entries_counted(dir: &Path) -> (Vec<Entry>, usize) {
    read_entries_counted_cancellable(dir, &|| false)
}

pub(crate) fn read_entries_counted_cancellable(
    dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> (Vec<Entry>, usize) {
    let mut entries = Vec::new();
    let mut raw_count = 0usize;
    // Enumeration itself is capped (MAX_DIR_ENTRIES, matching the
    // folder-index probe) and cancellation-polled: counting a
    // million-entry folder to the end helps nobody. Entries are
    // classified as they stream in; nothing is collected first.
    for_each_dir_entry_capped(dir, MAX_DIR_ENTRIES, cancelled, &mut |name, path, e| {
        raw_count += 1;
        if entries.len() >= 20_000 || is_skipped_name(&name) {
            return true; // hard cap / junk: count it, never materialize it
        }
        // file_type comes from the directory entry itself (no extra stat,
        // important on slow/network drives).
        let ft = e.file_type().ok();
        let is_symlink = ft.map(|t| t.is_symlink()).unwrap_or(false);
        let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false)
            || (is_symlink && fs_path(&path).is_dir());
        let (size, mtime) = if is_dir {
            (0, 0.0)
        } else {
            e.metadata().map(|m| (m.len(), mtime_ms(&m))).unwrap_or((0, 0.0))
        };
        entries.push(Entry { name, path, is_dir, is_symlink, size, mtime });
        true
    });
    (entries, raw_count)
}

/// Bounded, shallow folder classification for streaming scans.
/// Only direct entries are inspected, with early exits and a scan cap, so
/// classifying one child never recurses into a huge subtree. A folder whose
/// images live only in subfolders reads as a container (clicking in then
/// shows the book), which keeps huge libraries responsive.
pub(crate) fn analyze_folder_shallow(dir: &Path) -> FolderKind {
    analyze_folder_depth(dir, 0, &|| false)
}

pub(crate) fn analyze_folder_shallow_cancellable(
    dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> FolderKind {
    analyze_folder_depth(dir, 0, cancelled)
}

pub(crate) fn analyze_folder_depth(
    dir: &Path,
    depth: usize,
    cancelled: &dyn Fn() -> bool,
) -> FolderKind {
    let mut images = 0usize;
    let mut others = 0usize; // archives + text books + subfolders
    let mut archives = 0usize; // archive/text book files
    let mut subdirs: Vec<PathBuf> = Vec::new();
    let mut scanned = 0usize;
    let mut sniffed = 0usize;
    let mut truncated = false;
    let mut decided: Option<FolderKind> = None;
    // Streamed, not collected: every early exit below stops the
    // enumeration itself, so classifying a series folder on a NAS
    // reads its first entries, not up to 4001 of them.
    for_each_dir_entry_capped(dir, 4001, cancelled, &mut |name, path, e| {
        scanned += 1;
        if scanned > 4000 {
            truncated = true;
            return false;
        }
        if scanned % 256 == 0 && cancelled() {
            truncated = true;
            return false;
        }
        if is_skipped_name(&name) {
            return true;
        }
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            others += 1;
            if subdirs.len() < 2 {
                subdirs.push(path);
            }
        } else if is_image_name(&name) || is_raw_name(&name) {
            images += 1;
        } else if is_pdf_name(&name) || is_video_name(&name) {
            others += 1;
            archives += 1;
        } else if is_unsupported_book_name(&name) {
            // Listed with a reason, never a gate: a folder of PDFs
            // is a container the user can open and see, not Empty.
            others += 1;
            archives += 1;
        } else if is_text_book_name(&name) {
            // EPUB/TXT/DOCX/HWPX are books: a folder holding only
            // text books is a container, images+text is mixed.
            // Ignoring them classified such folders Empty and the
            // books vanished from the parent listing.
            others += 1;
            archives += 1;
        } else if is_archive_name(&name) || split_part_info(&name).is_some() {
            others += 1;
            archives += 1;
        } else if !is_known_non_archive_name(&name) && sniffed < 32 {
            // Renamed archive with a foreign/no extension. Bounded:
            // classification must stay cheap on huge folders.
            sniffed += 1;
            if sniff_file(&path, 512).is_some() {
                others += 1;
                archives += 1;
            } else {
                return true;
            }
        } else {
            return true;
        }
        if images > 0 && others > 0 {
            decided = Some(FolderKind::Mixed);
            return false;
        }
        // Enough evidence: a folder full of images is a book even if a
        // stray subfolder hides far down the listing.
        if images >= 100 {
            decided = Some(FolderKind::Book);
            return false;
        }
        /* Two or more child books/archives and no images yet: this
           can only end as Container (or Mixed if images show up
           later), and both display as a container item. The wrapper
           case needs exactly one subfolder, already excluded. On a
           NAS this turns a full subfolder enumeration per series
           folder into reading its first two entries. */
        if others >= 2 {
            decided = Some(FolderKind::Container);
            return false;
        }
        if others >= 1 && scanned >= 1000 {
            decided = Some(FolderKind::Container);
            return false;
        }
        true
    });
    if let Some(kind) = decided {
        return kind;
    }
    // Transparent wrapper: a folder whose only content is one subfolder
    // (common after unzipping "제목/제목/001.jpg") classifies as whatever
    // that subfolder is, so the book/chapters show without an extra click.
    if images == 0 && archives == 0 && subdirs.len() == 1 && !truncated && depth < 4 {
        return analyze_folder_depth(&subdirs[0], depth + 1, cancelled);
    }
    classify_folder(FolderCounts {
        direct_images: images,
        child_books: others,
        child_containers: 0,
    })
}

/// If `dir` contains exactly one entry and it is a subfolder, return it.
/// Used to unwrap single-wrapper folders when listing a library.
pub(crate) fn single_wrapper_child(dir: &Path) -> Option<PathBuf> {
    /* Lazy iteration with early exit: read_dir_entries would
       materialize the whole listing first, which on a NAS made
       every folder open enumerate the folder once just to learn
       it is not a wrapper, before the real scan enumerated it
       again. Two entries are enough to decide. */
    let mut found: Option<PathBuf> = None;
    let mut count = 0usize;
    let Ok(rd) = fs::read_dir(fs_path(dir)) else { return None };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_skipped_name(&name) {
            continue;
        }
        count += 1;
        if count > 1 {
            return None;
        }
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            found = Some(dir.join(&name));
        } else {
            return None;
        }
    }
    found
}

/// Unwrap single-wrapper folder chains (bounded).
pub(crate) fn unwrap_folder(dir: &Path) -> PathBuf {
    let mut current = dir.to_path_buf();
    for _ in 0..4 {
        match single_wrapper_child(&current) {
            Some(child) => current = child,
            None => break,
        }
    }
    current
}

pub(crate) fn to_item(e: &Entry, kind: &str) -> Item {
    let name = if matches!(kind, "archive" | "text" | "unsupported" | "photo" | "pdf" | "video") {
        archive_stem(&e.name)
    } else {
        e.name.clone()
    };
    let (tags, title) = parse_name_tags(&name);
    Item {
        id: e.path.to_string_lossy().into_owned(),
        name,
        file_name: e.name.clone(),
        path: e.path.to_string_lossy().into_owned(),
        kind: kind.to_string(),
        ext: archive_ext_of(&e.name).unwrap_or_else(|| ext_of(&e.name)),
        size: if e.is_dir { None } else { Some(e.size) },
        mtime: e.mtime,
        self_images: false,
        tags,
        title,
        entry_prefix: None,
        page_count: None,
        nested_entry: None,
        metadata: None,
        rating: 0,
        flag: String::new(),
        paired_jpeg: false,
    }
}

/// Item for a split-archive set: shown once, under the first volume,
/// with the volumes' sizes summed and the split suffix stripped.
pub(crate) fn split_item(first: &Entry, info: &SplitInfo, total_size: u64) -> Item {
    let (tags, title) = parse_name_tags(&info.stem);
    Item {
        id: first.path.to_string_lossy().into_owned(),
        name: info.stem.clone(),
        file_name: first.name.clone(),
        path: first.path.to_string_lossy().into_owned(),
        kind: "archive".to_string(),
        ext: if info.archive_ext.is_empty() {
            ext_of(&first.name)
        } else {
            info.archive_ext.clone()
        },
        size: Some(total_size),
        mtime: first.mtime,
        self_images: false,
        tags,
        title,
        entry_prefix: None,
        page_count: None,
        nested_entry: None,
        metadata: None,
        rating: 0,
        flag: String::new(),
        paired_jpeg: false,
    }
}

/// Group split-archive volumes over an entry list. `absorbed`
/// marks entries that are part of a shown set; `group_item_at`
/// maps the entry index where the set's single item belongs to
/// that item. `sniff_single_numeric` distinguishes the real scan
/// (a lone "book.001" surfaces only with an archive signature)
/// from the name-only index pre-pass (never sniffs).
pub(crate) fn split_groups(
    entries: &[Entry],
    sniff_single_numeric: bool,
) -> (std::collections::HashSet<usize>, HashMap<usize, Item>) {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, e) in entries.iter().enumerate() {
        if e.is_dir {
            continue;
        }
        if let Some(info) = split_part_info(&e.name) {
            groups.entry(info.group_key.clone()).or_default().push(idx);
        }
    }
    // Old-style RAR first volumes ("book.rar" of a "book.rNN" set)
    // are looked up by lowercase name; build that map once instead
    // of lowercasing every entry per group.
    let mut by_lower_name: Option<HashMap<String, usize>> = None;
    let mut absorbed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut group_item_at: HashMap<usize, Item> = HashMap::new();
    for members in groups.values() {
        let infos: Vec<(usize, SplitInfo)> = members
            .iter()
            .map(|&idx| (idx, split_part_info(&entries[idx].name).unwrap()))
            .collect();
        let info = &infos[0].1;
        let mut all: Vec<(usize, u32)> =
            infos.iter().map(|(idx, i)| (*idx, i.index)).collect();
        if info.kind == SplitKind::OldRar {
            let map = by_lower_name.get_or_insert_with(|| {
                entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| !e.is_dir)
                    .map(|(idx, e)| (e.name.to_lowercase(), idx))
                    .collect()
            });
            let first_name = format!("{}.rar", info.stem).to_lowercase();
            if let Some(&idx) = map.get(&first_name) {
                if !members.contains(&idx) {
                    all.push((idx, 1));
                }
            }
        }
        // Plain "book.001" is ambiguous (could be any split file):
        // only surface it when siblings exist or the header is an
        // archive signature. "book.7z.001" is unambiguous by name.
        let show = match info.kind {
            SplitKind::Part | SplitKind::OldRar => true,
            SplitKind::Numeric => {
                !info.archive_ext.is_empty()
                    || all.len() >= 2
                    || (sniff_single_numeric
                        && info.index == 1
                        && sniff_file(&entries[members[0]].path, 512).is_some())
            }
        };
        if !show {
            continue;
        }
        let total_size: u64 = all
            .iter()
            .fold(0u64, |acc, (idx, _)| acc.saturating_add(entries[*idx].size));
        let (first_idx, _) = *all.iter().min_by_key(|(_, index)| *index).unwrap();
        for (idx, _) in &all {
            absorbed.insert(*idx);
        }
        group_item_at.insert(
            first_idx,
            split_item(&entries[first_idx], info, total_size),
        );
    }
    (absorbed, group_item_at)
}

/// What one scan learned from its single enumeration, so callers
/// never re-enumerate the folder for a fingerprint or an
/// unreadable check afterwards.
pub struct ScanOutcome {
    pub total: usize,
    /// False when the (unwrapped) folder could not be opened at
    /// all: moved/deleted, NAS offline, or no permission. The UI
    /// must show an error, not a merely empty folder.
    pub readable: bool,
    /// Raw directory entries seen (cache fingerprint), counted
    /// during the same enumeration that produced the items.
    pub entry_count: usize,
    /// Folder mtime in ms at scan start (cache fingerprint).
    pub folder_mtime: i64,
    /// The unwrapped folder actually listed.
    pub path: PathBuf,
    /// True when the item cap stopped the scan early; the
    /// fingerprint then does not describe the whole folder and
    /// must not be cached against these items.
    pub truncated: bool,
}

/// Stream one folder level: items are handed to `emit` in chunks
/// as they are classified, so the UI fills progressively instead
/// of waiting for a huge folder to finish. `cancelled` is polled
/// during enumeration and classification; when it turns true the
/// scan stops early. Callers sort for display when done.
///
/// One enumeration serves everything: name-known items emit
/// *during* the enumeration (first paint does not wait for the
/// whole listing, let alone subfolder classification), the
/// retained entry list is shared with `on_enumerated` (the
/// quick-jump index computes from it instead of enumerating the
/// folder again), and the outcome carries the cache fingerprint.
/// Split-archive volumes group into a single item under the first
/// volume (sizes summed; emitted once enumeration completes,
/// since grouping needs every sibling), plain ".rar" files are
/// held back for the same reason (one may be volume 1 of an
/// old-style set), and files with a foreign/no extension are
/// recognized as archives by signature sniff in the parallel
/// classification phase (images and known document extensions
/// are never sniffed).
pub fn scan_folder_stream_ex(
    dir: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
    on_enumerated: Option<&dyn Fn(Arc<Vec<Entry>>, &Path, i64, usize)>,
    emit: &mut dyn FnMut(Vec<Item>),
) -> ScanOutcome {
    // Opening a wrapper folder lists what's inside the wrapper.
    let unwrapped = unwrap_folder(dir);
    let dir: &Path = &unwrapped;
    let folder_mtime = fs::metadata(fs_path(dir))
        .map(|m| mtime_ms(&m) as i64)
        .unwrap_or(0);
    const CHUNK: usize = 40;
    const MAX_ITEMS: usize = 20_000;
    let mut chunk: Vec<Item> = Vec::with_capacity(CHUNK);
    let mut total = 0usize;
    let mut direct_images = 0usize;
    let mut raw_count = 0usize;
    let mut truncated = false;
    let mut entries: Vec<Entry> = Vec::new();
    let mut pending: Vec<usize> = Vec::new();
    let mut held_rar: Vec<usize> = Vec::new();
    let mut held_split: Vec<usize> = Vec::new();
    // RAW photos + JPEGs wait for pairing (RAW+JPEG = one item).
    let mut held_photo: Vec<usize> = Vec::new();
    let mut held_jpeg: Vec<usize> = Vec::new();
    let flush = |chunk: &mut Vec<Item>, total: &mut usize, emit: &mut dyn FnMut(Vec<Item>)| {
        if !chunk.is_empty() {
            *total += chunk.len();
            emit(std::mem::take(chunk));
        }
    };

    /* Phase A, streamed: classify by name as entries arrive.
       Subfolders and unknown files queue for phase B; split
       volumes and plain .rar files wait for grouping. */
    let readable = for_each_dir_entry_capped(
        dir,
        MAX_DIR_ENTRIES,
        cancelled,
        &mut |name, path, e| {
            if cancelled() {
                return false;
            }
            raw_count += 1;
            if entries.len() >= MAX_ITEMS || is_skipped_name(&name) {
                return true; // count it, never materialize it
            }
            if total + chunk.len() >= MAX_ITEMS {
                truncated = true;
                return false;
            }
            let ft = e.file_type().ok();
            let is_symlink = ft.map(|t| t.is_symlink()).unwrap_or(false);
            let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false)
                || (is_symlink && fs_path(&path).is_dir());
            let (size, mtime) = if is_dir {
                (0, 0.0)
            } else {
                e.metadata().map(|m| (m.len(), mtime_ms(&m))).unwrap_or((0, 0.0))
            };
            let idx = entries.len();
            entries.push(Entry { name, path, is_dir, is_symlink, size, mtime });
            let entry = &entries[idx];
            if entry.is_dir {
                pending.push(idx);
            } else if split_part_info(&entry.name).is_some() {
                // Grouped after enumeration (needs all siblings).
                held_split.push(idx);
            } else if is_raw_name(&entry.name) {
                held_photo.push(idx);
            } else if is_pdf_name(&entry.name) {
                chunk.push(to_item(entry, "pdf"));
            } else if is_video_name(&entry.name) {
                chunk.push(to_item(entry, "video"));
            } else if is_unsupported_book_name(&entry.name) {
                chunk.push(to_item(entry, "unsupported"));
            } else if is_text_book_name(&entry.name) {
                chunk.push(to_item(entry, "text"));
            } else if is_archive_name(&entry.name) {
                if ext_of(&entry.name) == ".rar" {
                    held_rar.push(idx);
                } else {
                    chunk.push(to_item(entry, "archive"));
                }
            } else if matches!(ext_of(&entry.name).as_str(), ".jpg" | ".jpeg" | ".jfif") {
                held_jpeg.push(idx);
            } else if is_image_name(&entry.name) {
                direct_images += 1;
            } else if is_known_non_archive_name(&entry.name) {
                // Not a book; skip without touching the file.
            } else {
                pending.push(idx);
            }
            if chunk.len() >= CHUNK {
                flush(&mut chunk, &mut total, emit);
            }
            !cancelled()
        },
    );
    flush(&mut chunk, &mut total, emit);
    let outcome = |total: usize, truncated: bool| ScanOutcome {
        total,
        readable,
        entry_count: raw_count,
        folder_mtime,
        path: unwrapped.clone(),
        truncated,
    };
    if !readable || truncated || cancelled() {
        return outcome(total, truncated);
    }

    let entries = Arc::new(entries);
    if let Some(on_enumerated) = on_enumerated {
        // Share this enumeration with the index pre-pass; it must
        // not enumerate the folder a second time.
        on_enumerated(entries.clone(), dir, folder_mtime, raw_count);
    }

    // Split groups + held .rar files, now that siblings are known.
    let (absorbed, group_item_at) = split_groups(&entries, true);
    for item in group_item_at.into_values() {
        if total + chunk.len() >= MAX_ITEMS {
            truncated = true;
            break;
        }
        chunk.push(item);
        if chunk.len() >= CHUNK {
            flush(&mut chunk, &mut total, emit);
        }
    }
    if !truncated {
        for idx in held_rar {
            if absorbed.contains(&idx) {
                continue;
            }
            if total + chunk.len() >= MAX_ITEMS {
                truncated = true;
                break;
            }
            chunk.push(to_item(&entries[idx], "archive"));
            if chunk.len() >= CHUNK {
                flush(&mut chunk, &mut total, emit);
            }
        }
    }
    flush(&mut chunk, &mut total, emit);
    if truncated || cancelled() {
        return outcome(total, truncated);
    }
    // RAW photos: one item each; a same-stem JPEG is absorbed
    // into the pair instead of counting as a loose image.
    {
        let raw_stems: std::collections::HashSet<String> = held_photo
            .iter()
            .filter_map(|&idx| {
                entries[idx]
                    .path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
            })
            .collect();
        let jpeg_stems: std::collections::HashSet<String> = held_jpeg
            .iter()
            .filter_map(|&idx| {
                entries[idx]
                    .path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
            })
            .collect();
        for &idx in &held_jpeg {
            let stem = entries[idx]
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !raw_stems.contains(&stem) {
                direct_images += 1;
            }
        }
        for &idx in &held_photo {
            if total + chunk.len() >= MAX_ITEMS {
                truncated = true;
                break;
            }
            let mut item = to_item(&entries[idx], "photo");
            let stem = entries[idx]
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            item.paired_jpeg = jpeg_stems.contains(&stem);
            chunk.push(item);
            if chunk.len() >= CHUNK {
                flush(&mut chunk, &mut total, emit);
            }
        }
        flush(&mut chunk, &mut total, emit);
        if truncated || cancelled() {
            return outcome(total, truncated);
        }
    }
    // Split fragments no shown set absorbed (e.g. a lone
    // "book.002"): fall back to the signature sniff, as before.
    for idx in held_split {
        if !absorbed.contains(&idx) {
            pending.push(idx);
        }
    }

    /* Phase B: classification is the slow part on network drives
       (every subfolder costs a directory read, every unknown
       file a sniff), so it runs in parallel and each result
       emits as it lands, not at a batch barrier gated by the
       slowest subfolder. */
    if !pending.is_empty() {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get()).unwrap_or(4).clamp(1, 8)
            .min(pending.len());
        // Set when the receiver hits the item cap or cancellation:
        // workers stop classifying instead of finishing the whole
        // pending list into a dropped channel.
        let stop = std::sync::atomic::AtomicBool::new(false);
        let classify = |entry: &Entry| -> Option<Item> {
            if entry.is_dir {
                match analyze_folder_shallow_cancellable(&entry.path, &|| {
                    cancelled() || stop.load(std::sync::atomic::Ordering::Relaxed)
                }) {
                    FolderKind::Book => Some(to_item(entry, "folder")),
                    FolderKind::Container | FolderKind::Mixed => {
                        Some(to_item(entry, "container"))
                    }
                    FolderKind::Empty => None,
                }
            } else if sniff_file(&entry.path, 512).is_some() {
                // Archive signature under a foreign/no extension.
                Some(to_item(entry, "archive"))
            } else {
                None
            }
        };
        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<Item>>(workers * 2);
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let tx = tx.clone();
                let next = &next;
                let pending = &pending;
                let entries = &entries;
                let classify = &classify;
                let stop = &stop;
                scope.spawn(move || loop {
                    if cancelled() || stop.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&idx) = pending.get(at) else { return };
                    if tx.send(classify(&entries[idx])).is_err() {
                        return;
                    }
                });
            }
            drop(tx);
            for item in rx {
                if cancelled() || total + chunk.len() >= MAX_ITEMS {
                    if total + chunk.len() >= MAX_ITEMS {
                        truncated = true;
                    }
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
                if let Some(item) = item {
                    chunk.push(item);
                }
                if chunk.len() >= CHUNK {
                    flush(&mut chunk, &mut total, emit);
                }
            }
            flush(&mut chunk, &mut total, emit);
        });
    }
    if cancelled() {
        return outcome(total, truncated);
    }
    if direct_images > 0 && total + chunk.len() >= MAX_ITEMS {
        truncated = true; // self-images item cut by the cap
    }
    if direct_images > 0 && total + chunk.len() > 0 && total + chunk.len() < MAX_ITEMS {
        let base = dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (tags, title) = parse_name_tags(&base);
        chunk.push(Item {
            id: format!("{}#self", dir.to_string_lossy()),
            name: format!("{base} (이미지)"),
            file_name: base.clone(),
            path: dir.to_string_lossy().into_owned(),
            kind: "folder".to_string(),
            ext: String::new(),
            size: None,
            mtime: folder_mtime as f64,
            self_images: true,
            tags,
            title,
            entry_prefix: None,
            page_count: None,
            nested_entry: None,
            metadata: None,
            rating: 0,
            flag: String::new(),
            paired_jpeg: false,
        });
    }
    flush(&mut chunk, &mut total, emit);
    outcome(total, truncated)
}

pub fn scan_folder_stream(
    dir: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: &mut dyn FnMut(Vec<Item>),
) -> usize {
    scan_folder_stream_ex(dir, cancelled, None, emit).total
}

/// True when the (unwrapped) folder cannot be enumerated at all.
/// Prefer ScanOutcome::readable from a scan already running;
/// this standalone probe enumerates (lazily, one entry) and is
/// only for callers with no scan in flight.
pub fn folder_unreadable(dir: &Path) -> bool {
    let unwrapped = unwrap_folder(dir);
    fs::read_dir(fs_path(&unwrapped)).is_err()
}

/// Scan one folder level -> library items (books + containers), sorted.
/// Used where a complete list is needed (sibling books for [ ] keys);
/// classification is shallow/bounded so this stays fast on huge folders.
pub fn scan_folder(dir: &Path) -> Vec<Item> {
    let mut items = Vec::new();
    scan_folder_stream(dir, &|| false, &mut |mut chunk| items.append(&mut chunk));
    // Decorate-sort with the title/tags already on each item:
    // title_sort_compare re-parsed bracket tags per comparison.
    let mut keyed: Vec<(String, String, Item)> = items
        .into_iter()
        .map(|item| {
            let title = if item.title.is_empty() {
                parse_name_tags(&item.name).1
            } else {
                item.title.clone()
            };
            let tags = if item.tags.is_empty() {
                parse_name_tags(&item.name).0.join(" ")
            } else {
                item.tags.join(" ")
            };
            (title, tags, item)
        })
        .collect();
    keyed.sort_by(|a, b| {
        natural_compare(&a.0, &b.0)
            .then_with(|| natural_compare(&a.1, &b.1))
            .then_with(|| a.2.name.cmp(&b.2.name))
    });
    keyed.into_iter().map(|(_, _, item)| item).collect()
}

pub struct PageImage {
    pub name: String,
    pub path: PathBuf,
}

/// All images under a folder (recursive), natural-sorted by relative path.
pub fn collect_images(dir: &Path, recursive: bool) -> Vec<PageImage> {
    collect_images_cancellable(dir, recursive, &|| false)
}

pub fn collect_images_cancellable(
    dir: &Path,
    recursive: bool,
    cancelled: &dyn Fn() -> bool,
) -> Vec<PageImage> {
    const MAX_PAGES: usize = 5_000;
    fn walk(
        dir: &Path,
        rel: &str,
        depth: usize,
        recursive: bool,
        cancelled: &dyn Fn() -> bool,
        visited: &mut std::collections::HashSet<PathBuf>,
        out: &mut Vec<PageImage>,
    ) {
        if out.len() >= MAX_PAGES || cancelled() {
            return;
        }
        // Junction/symlink cycle guard: never revisit a real directory.
        if let Ok(canon) = fs::canonicalize(fs_path(dir)) {
            if !visited.insert(canon) {
                return;
            }
        }
        let entries_here = read_entries_cancellable(dir, cancelled);
        let raw_stems: std::collections::HashSet<String> = entries_here
            .iter()
            .filter(|e| !e.is_dir && is_raw_name(&e.name))
            .filter_map(|e| {
                e.path.file_stem().map(|s| s.to_string_lossy().to_lowercase())
            })
            .collect();
        for e in entries_here {
            if out.len() >= MAX_PAGES || cancelled() {
                return;
            }
            let rel_path = if rel.is_empty() {
                e.name.clone()
            } else {
                format!("{rel}/{}", e.name)
            };
            if e.is_dir {
                // Never descend into symlinked/junction directories.
                if recursive && depth < 8 && !e.is_symlink {
                    walk(&e.path, &rel_path, depth + 1, recursive, cancelled, visited, out);
                }
            } else if is_raw_name(&e.name) {
                out.push(PageImage { name: rel_path, path: e.path });
            } else if is_image_name(&e.name) {
                // RAW+JPEG pair: the RAW page represents both.
                let paired = matches!(ext_of(&e.name).as_str(), ".jpg" | ".jpeg" | ".jfif")
                    && e.path
                        .file_stem()
                        .map(|s| raw_stems.contains(&s.to_string_lossy().to_lowercase()))
                        .unwrap_or(false);
                if !paired {
                    out.push(PageImage { name: rel_path, path: e.path });
                }
            }
        }
    }
    let mut found = Vec::new();
    let mut visited = std::collections::HashSet::new();
    walk(dir, "", 0, recursive, cancelled, &mut visited, &mut found);
    found.sort_by(|a, b| natural_path_compare(&a.name, &b.name));
    found
}

/* ---------------- quick-jump folder index ----------------
   The index rail must reflect the WHOLE folder, not just the items
   streamed so far. On folder open the backend therefore collects
   names first (one directory read, no subfolder classification, no
   archive listing) and computes the section map for the current
   basis/order; the frontend rail works from that map while the
   classification scan streams in. When the scan completes, the
   map is recomputed from the real items and cached in the DB
   (validated later by folder mtime + entry count). */

/// Section map for one folder under one basis/order.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderIndex {
    /// Total items in displayed (sorted) order.
    pub total: usize,
    /// (group, first index) pairs in displayed order.
    pub sections: Vec<(String, usize)>,
    /// True when computed from the fully classified item list (or a
    /// validated cache of one); false for the name-only pre-pass.
    pub complete: bool,
    /// Directory entries seen (cache validation fingerprint).
    pub entry_count: usize,
    /// Folder mtime in ms (cache validation fingerprint).
    pub folder_mtime: i64,
    /// The unwrapped folder the index belongs to.
    pub path: String,
}

const HANGUL_INITIALS: [&str; 14] = [
    "ㄱ", "ㄴ", "ㄷ", "ㄹ", "ㅁ", "ㅂ", "ㅅ", "ㅇ", "ㅈ", "ㅊ", "ㅋ", "ㅌ", "ㅍ", "ㅎ",
];
const HANGUL_INITIAL_FOLD: [usize; 19] = [0, 0, 1, 2, 2, 3, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13];

/// Index group of a basis key; mirrors ComicCore.indexGroupForKey.
pub fn index_group_for_key(key: &str) -> String {
    let s = key.trim_start();
    let Some(ch) = s.chars().next() else { return "#".to_string() };
    let code = ch as u32;
    if (0xac00..=0xd7a3).contains(&code) {
        let initial = ((code - 0xac00) / 588) as usize;
        return HANGUL_INITIALS[HANGUL_INITIAL_FOLD[initial]].to_string();
    }
    const JAMO: &str = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
    if let Some(jamo) = JAMO.chars().position(|c| c == ch) {
        return HANGUL_INITIALS[HANGUL_INITIAL_FOLD[jamo]].to_string();
    }
    if ch.is_ascii_alphabetic() {
        return ch.to_ascii_uppercase().to_string();
    }
    "#".to_string()
}

/// The string an item is keyed/indexed by; mirrors
/// ComicCore.itemBasisKey (untagged author items key as "" so they
/// form one front block).
fn item_basis_key(item: &Item, basis: &str, parse_tags: bool) -> String {
    if basis == "filename" || !parse_tags {
        return if item.file_name.is_empty() {
            item.name.clone()
        } else {
            item.file_name.clone()
        };
    }
    if basis == "author" {
        let tags = if item.tags.is_empty() {
            parse_name_tags(&item.name).0
        } else {
            item.tags.clone()
        };
        return if tags.is_empty() { String::new() } else { tags.join(" ") };
    }
    if item.title.is_empty() {
        parse_name_tags(&item.name).1
    } else {
        item.title.clone()
    }
}

/// Section map from an item list (any order in, displayed order
/// out). Sort keys are computed once per item (decorate-sort):
/// the old comparator re-parsed name tags and re-joined tag lists
/// on every comparison, O(n log n) allocations on a 20k folder.
/// Ordering mirrors ComicCore.libraryCompare for asc/desc.
pub fn build_folder_index(
    items: &[Item],
    basis: &str,
    order: &str,
    parse_tags: bool,
) -> (usize, Vec<(String, usize)>) {
    struct Keyed<'a> {
        item: &'a Item,
        group_key: String,
        title_key: String,
        tags_key: String,
        filename_key: &'a str,
    }
    let mut keyed: Vec<Keyed> = items
        .iter()
        .map(|item| Keyed {
            item,
            group_key: item_basis_key(item, basis, parse_tags),
            title_key: item_basis_key(item, "title", true),
            tags_key: if item.tags.is_empty() {
                parse_name_tags(&item.name).0.join(" ")
            } else {
                item.tags.join(" ")
            },
            filename_key: if item.file_name.is_empty() {
                &item.name
            } else {
                &item.file_name
            },
        })
        .collect();
    keyed.sort_by(|a, b| {
        let filename_cmp = natural_compare(a.filename_key, b.filename_key)
            .then_with(|| natural_compare(&a.item.name, &b.item.name));
        let cmp = if basis == "filename" || !parse_tags {
            filename_cmp
        } else if basis == "author" {
            natural_compare(&a.group_key, &b.group_key)
                .then_with(|| natural_compare(&a.title_key, &b.title_key))
                .then(filename_cmp)
        } else {
            natural_compare(&a.title_key, &b.title_key)
                .then_with(|| natural_compare(&a.tags_key, &b.tags_key))
                .then(filename_cmp)
        };
        if order == "desc" { cmp.reverse() } else { cmp }
    });
    let mut sections: Vec<(String, usize)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (i, entry) in keyed.iter().enumerate() {
        let group = index_group_for_key(&entry.group_key);
        if seen.insert(group.clone()) {
            sections.push((group, i));
        }
    }
    (keyed.len(), sections)
}

/// Cheap folder fingerprint for cache validation: unwrapped path,
/// folder mtime, directory entry count. One read_dir, no stats
/// beyond the folder itself.
pub fn folder_index_probe(dir: &Path) -> (PathBuf, i64, usize) {
    let unwrapped = unwrap_folder(dir);
    let mtime = fs::metadata(fs_path(&unwrapped))
        .map(|m| mtime_ms(&m) as i64)
        .unwrap_or(0);
    let mut count = 0usize;
    if let Ok(rd) = fs::read_dir(fs_path(&unwrapped)) {
        for _ in rd.flatten() {
            count += 1;
            if count > 100_000 {
                break;
            }
        }
    }
    (unwrapped, mtime, count)
}

/// Name-only section map from an already-enumerated entry list:
/// candidate items without classifying subfolders or sniffing
/// unknown files. Directories are tentative containers and
/// unknown-extension files tentative archives, so the pre-pass
/// total can differ slightly from the classified scan; the
/// completed map replaces it. This is what lets the scan's single
/// enumeration feed the index rail with no second directory read.
pub fn index_from_entries(
    entries: &[Entry],
    unwrapped: &Path,
    folder_mtime: i64,
    entry_count: usize,
    basis: &str,
    order: &str,
    parse_tags: bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<FolderIndex> {
    let (absorbed, mut group_item_at) = split_groups(entries, false);
    let mut items: Vec<Item> = Vec::new();
    let mut direct_images = 0usize;
    for (idx, entry) in entries.iter().enumerate() {
        if cancelled() || items.len() >= 20_000 {
            return None;
        }
        if absorbed.contains(&idx) {
            if let Some(item) = group_item_at.remove(&idx) {
                items.push(item);
            }
        } else if entry.is_dir {
            items.push(to_item(entry, "container"));
        } else if is_raw_name(&entry.name) {
            items.push(to_item(entry, "photo"));
        } else if is_pdf_name(&entry.name) {
            items.push(to_item(entry, "pdf"));
        } else if is_video_name(&entry.name) {
            items.push(to_item(entry, "video"));
        } else if is_unsupported_book_name(&entry.name) {
            items.push(to_item(entry, "unsupported"));
        } else if is_text_book_name(&entry.name) {
            items.push(to_item(entry, "text"));
        } else if is_archive_name(&entry.name) {
            items.push(to_item(entry, "archive"));
        } else if is_image_name(&entry.name) {
            direct_images += 1;
        } else if is_known_non_archive_name(&entry.name) {
            continue;
        } else {
            // Unknown extension: tentative archive (the scan sniffs).
            items.push(to_item(entry, "archive"));
        }
    }
    if direct_images > 0 && !items.is_empty() {
        let base = unwrapped
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (tags, title) = parse_name_tags(&base);
        items.push(Item {
            id: format!("{}#self", unwrapped.to_string_lossy()),
            name: format!("{base} (이미지)"),
            file_name: base.clone(),
            path: unwrapped.to_string_lossy().into_owned(),
            kind: "folder".to_string(),
            ext: String::new(),
            size: None,
            mtime: folder_mtime as f64,
            self_images: true,
            tags,
            title,
            entry_prefix: None,
            page_count: None,
            nested_entry: None,
            metadata: None,
            rating: 0,
            flag: String::new(),
            paired_jpeg: false,
        });
    }
    let (total, sections) = build_folder_index(&items, basis, order, parse_tags);
    Some(FolderIndex {
        total,
        sections,
        complete: false,
        entry_count,
        folder_mtime,
        path: unwrapped.to_string_lossy().into_owned(),
    })
}

/// Fast name-only collection from one directory read. Prefer
/// index_from_entries on a scan's shared enumeration when a scan
/// is already running; this standalone form enumerates itself.
pub fn collect_folder_index_names(
    dir: &Path,
    basis: &str,
    order: &str,
    parse_tags: bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<FolderIndex> {
    let unwrapped = unwrap_folder(dir);
    let folder_mtime = fs::metadata(fs_path(&unwrapped))
        .map(|m| mtime_ms(&m) as i64)
        .unwrap_or(0);
    let (entries, entry_count) =
        read_entries_counted_cancellable(&unwrapped, cancelled);
    index_from_entries(
        &entries, &unwrapped, folder_mtime, entry_count,
        basis, order, parse_tags, cancelled,
    )
}
