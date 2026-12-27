//! Delete-to-recycle-bin / permanent delete backend (v2.0.0).
//!
//! Frontend contract:
//! - `plan_delete(items)` -> { ok, count, totalBytes, folderCount,
//!   folderFileCount, folderBytes, splitExtraCount, deletableCount,
//!   skippedCount, folderCapped, recycleUnavailableCount,
//!   recycleUnavailableIds }. The recycle fields predict, per item,
//!   whether the recycle bin can serve its path (UNC / mapped
//!   network drive / removable or otherwise bin-less volume /
//!   over-long shell path), so the frontend's first confirmation
//!   already says "permanent" where that is what will happen —
//!   no approve-recycle-then-approve-permanent double prompt.
//!   `count` is the number of items
//!   handed in; `ok` means at least one item is deletable.
//!   archive-chapter items (and unknown kinds / unsafe paths) are
//!   skipped, never deleted. A nested-archive item deletes its
//!   OUTER file: item.path is the real file on disk. Folder sizes are a
//!   recursive aggregate (symlinks not followed, capped — see
//!   MAX_FOLDER_FILES / MAX_FOLDER_DEPTH, `folderCapped` reports a
//!   truncated aggregate). Split archives count every volume found
//!   next to the representative item: the extra volumes land in
//!   `splitExtraCount` and their bytes in `totalBytes`.
//! - `delete_items(items, permanent)` -> { results: [{ id, path,
//!   ok, errorKind }] }, one result per input item, in input order.
//!   errorKind is null on success, else one of "not_found" |
//!   "permission" | "locked" | "recycle_unavailable" |
//!   "unsupported_kind" | "other". permanent=false moves each path
//!   to the Windows recycle bin individually (SHFileOperationW);
//!   paths the bin cannot serve report "recycle_unavailable"
//!   without attempting. The frontend splits mixed selections by
//!   the plan's prediction and deletes those permanently under
//!   the same single approval; a prediction miss surfaces as a
//!   failure notice, never a second approval prompt. A split archive is reported as
//!   its representative item: extra volumes are deleted first and
//!   the representative last, any volume failure fails the item
//!   with the first failure's kind (a vanished extra volume is not
//!   a failure — the goal is already met for that volume).
//! - `reveal_in_explorer(path)` -> bool.
//!
//! Safety: empty / relative / drive-root / share-root paths and any
//! path with a `..` segment are refused ("other"). Deleting a
//! symlink removes the link only, never its target. An `archive`
//! item whose path has become a real directory is refused rather
//! than recursively deleted. Logs carry counts and error kinds
//! only — never filenames or paths (see sanitize_log in main.rs).

use crate::core::{
    is_device_namespace_path, path_has_trailing_dot_or_space_segment, split_part_info,
    SplitKind,
};
use crate::library::{fs_path, paired_jpeg, xmp_sidecar_path, Item};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Folder-aggregate caps for plan_delete: beyond these the walk
/// stops and `folderCapped` is set instead of scanning forever.
const MAX_FOLDER_FILES: u64 = 100_000;
/// Total entries (files + directories) examined per aggregate.
/// The file cap alone does not bound a tree of empty folders:
/// the walk (and its stack) would grow without limit.
const MAX_FOLDER_ENTRIES: u64 = 200_000;
const MAX_FOLDER_DEPTH: u32 = 32;

fn deletable_kind(kind: &str) -> bool {
    matches!(
        kind,
        "archive" | "folder" | "container" | "text" | "unsupported" | "photo" | "pdf" | "video"
        | "nested-archive" | "archive-chapter"
    )
}

/// Extra files that travel with a photo item: paired JPEG (when
/// the pair-delete setting is on) and the XMP sidecar (always —
/// it describes this photo only). Representative first.
fn photo_parts(path: &Path, pair_delete: bool) -> Vec<PathBuf> {
    let mut parts = vec![path.to_path_buf()];
    if pair_delete {
        if let Some(jpeg) = paired_jpeg(path) {
            parts.push(jpeg);
        }
    }
    let xmp = xmp_sidecar_path(path);
    if fs::metadata(fs_path(&xmp)).map(|m| m.is_file()).unwrap_or(false) {
        parts.push(xmp);
    }
    parts
}

/* ---------------- path safety ---------------- */

/// Validate a deletion target. Absolute paths only (Unix, Windows
/// drive, UNC, and verbatim forms are all recognized regardless of
/// the host OS so the checks are unit-testable), never a root
/// itself ("/", "C:\", "\\server\share", "\\?\C:\"), and no `..`
/// segment anywhere — a crafted "C:\books\.." must not turn into
/// deleting the parent. `.` segments are tolerated (harmless).
pub(crate) fn validate_delete_path(raw: &str) -> Result<PathBuf, &'static str> {
    // Windows verbatim paths cap at 32767 chars; anything longer
    // is crafted input, not a scanned book.
    if raw.is_empty() || raw.len() > 32_767 {
        return Err("other");
    }
    // Characters no Windows filename may contain. Refusing them
    // here matters beyond tidiness: the recycle path hands the
    // string to SHFileOperationW, where `*`/`?` would be parsed
    // as wildcards and could recycle far more than the one item
    // the user approved. A `:` past the drive letter names an
    // NTFS alternate data stream, not the book itself.
    // (`?` is allowed once, as the verbatim-prefix marker.)
    let verbatim = raw.starts_with("\\\\?\\") || raw.starts_with("//?/");
    if raw.char_indices().any(|(index, c)| {
        (c as u32) < 0x20
            || matches!(c, '<' | '>' | '"' | '|' | '*')
            || (c == '?' && !(verbatim && index == 2))
    }) {
        return Err("other");
    }
    // Device namespace (\\.\..., \\?\GLOBALROOT\...) never
    // names a deletable/renamable book, and a trailing dot/space
    // segment ("C:\\books\\.. \\secret", "foo. ") resolves under
    // Win32 to a different name than spelled — both refused.
    // Rename shares this validation for its source path.
    if is_device_namespace_path(raw) || path_has_trailing_dot_or_space_segment(raw) {
        return Err("other");
    }
    let segments: Vec<&str> = raw
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segments.iter().any(|s| *s == "..") {
        return Err("other");
    }
    // Colon only as the drive letter ("C:") or the verbatim
    // marker ("?"); anywhere else it is an ADS separator.
    for (index, segment) in segments.iter().enumerate() {
        if segment.contains(':')
            && !(index == 0 && (*segment == "?" || is_windows_drive_segment(segment)))
            && !(index == 1 && segments[0] == "?" && is_windows_drive_segment(segment))
        {
            return Err("other");
        }
    }
    let lower = raw.to_lowercase();
    // Minimum segment counts so a root/share itself never qualifies:
    // the last segment must be a real entry under the root.
    let min_segments = if lower.starts_with("\\\\?\\unc\\") {
        5 // ?, UNC, server, share, entry
    } else if lower.starts_with("\\\\?\\") {
        3 // ?, C:, entry
    } else if raw.starts_with("\\\\") || raw.starts_with("//") {
        3 // server, share, entry
    } else if is_windows_drive_path(raw) {
        2 // C:, entry
    } else if raw.starts_with('/') {
        1 // entry under /
    } else {
        return Err("other"); // relative (incl. drive-relative "C:foo")
    };
    if segments.len() < min_segments {
        return Err("other");
    }
    Ok(PathBuf::from(raw))
}

fn is_windows_drive_segment(segment: &str) -> bool {
    let b = segment.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Identity key for batch deduplication / grouping. Windows
/// filesystems are case-insensitive, so "A.zip" and "a.zip" are
/// one file there; on case-sensitive filesystems they are two,
/// and folding them would delete/rename the wrong entry.
pub(crate) fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

fn is_windows_drive_path(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
}

/// Strip a `\\?\` verbatim prefix for shell APIs, which reject it:
/// "\\?\C:\x" -> "C:\x", "\\?\UNC\server\share\x" ->
/// "\\server\share\x". Anything else passes through unchanged.
fn strip_verbatim_prefix(raw: &str) -> String {
    let lower = raw.to_lowercase();
    if lower.starts_with("\\\\?\\unc\\") {
        format!("\\\\{}", &raw[8..])
    } else if lower.starts_with("\\\\?\\") {
        raw[4..].to_string()
    } else {
        raw.to_string()
    }
}

/// True for UNC paths (any spelling). Network locations have no
/// recycle bin, so recycle deletes refuse them up front.
fn is_unc_path(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    lower.starts_with("\\\\?\\unc\\")
        || (raw.starts_with("\\\\") && !lower.starts_with("\\\\?\\"))
        || raw.starts_with("//")
}

/// True when the recycle bin cannot serve this path. Predicted
/// up front (plan_delete) so the confirmation popup can say
/// "permanent" the first time: UNC paths, mapped network drives,
/// removable / CD-ROM / unknown volumes (no recycle bin — the
/// shell would permanently delete or fail), and paths too long
/// for the shell API. Off Windows there is no recycle bin at
/// all, so everything is unavailable there.
fn recycle_unavailable(path: &Path) -> bool {
    recycle_unavailable_path(&path.to_string_lossy())
}

/// Batch form: drive-type lookups (a syscall per item in the
/// old form) are cached per drive root for the batch. The cache
/// lives only for one plan/delete call, so a drive swapped
/// between batches is re-probed.
fn recycle_unavailable_cached(
    path: &Path,
    drive_cache: &mut HashMap<String, bool>,
) -> bool {
    let raw = path.to_string_lossy();
    let display = strip_verbatim_prefix(&raw);
    if is_windows_drive_path(&display) {
        let root = display[..2].to_uppercase();
        if let Some(&unavailable) = drive_cache.get(&root) {
            // UNC/long-path checks still apply per path.
            return unavailable
                || is_unc_path(&raw)
                || display.chars().count() > 240;
        }
        let unavailable = recycle_unavailable_path(&raw);
        // Cache only the drive-type component: recompute it by
        // probing a short path on the same drive.
        let probe = format!("{root}\\x");
        drive_cache.insert(root, recycle_unavailable_path(&probe));
        return unavailable;
    }
    recycle_unavailable_path(&raw)
}

fn recycle_unavailable_path(raw: &str) -> bool {
    if is_unc_path(raw) {
        return true;
    }
    // SHFileOperationW has no long-path support (see
    // classify_shell_error); predict that failure instead of
    // discovering it after the user approved a recycle move.
    if strip_verbatim_prefix(raw).chars().count() > 240 {
        return true;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows_sys::Win32::System::WindowsProgramming::{
            DRIVE_FIXED, DRIVE_RAMDISK,
        };
        let display = strip_verbatim_prefix(raw);
        if is_windows_drive_path(&display) {
            let root: Vec<u16> = format!("{}\\", &display[..2])
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: root is a NUL-terminated wide string that
            // outlives the call.
            let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
            // Only fixed disks (and RAM disks) reliably have a
            // recycle bin; remote/removable/CD-ROM/unknown and
            // no-root volumes do not.
            return !matches!(drive_type, DRIVE_FIXED | DRIVE_RAMDISK);
        }
        // A Windows path that is neither UNC nor drive-letter
        // (e.g. a device path) has no bin either.
        true
    }
    #[cfg(not(windows))]
    {
        let _ = raw;
        true
    }
}

/* ---------------- split volumes ---------------- */

/// Parent-folder split-volume index for one batch. The old
/// form re-enumerated the parent directory for every archive
/// item (a 500-book selection in one folder = 500 directory
/// walks, each classifying every entry). This enumerates each
/// parent once and indexes only split-relevant names by group
/// key, so per-item lookup is a hash hit. Memory is bounded by
/// the number of split volumes + `.rar` names in the folder,
/// not the folder size.
#[derive(Default)]
pub(crate) struct SplitIndex {
    parents: HashMap<String, ParentSplitIndex>,
}

#[derive(Default)]
struct ParentSplitIndex {
    /// group_key -> (volume index, lowercased name, entry name),
    /// sorted by (index, lowercased name).
    by_group: HashMap<String, Vec<(u32, String, String)>>,
    /// lowercased ".rar" name -> entry name (old-style first
    /// volume lookup for a `.rNN` representative).
    rar_names: HashMap<String, String>,
}

/// Directory entries examined per parent before giving up on
/// finding further volumes (resource bound; a folder larger
/// than this is pathological for a book library).
const MAX_PARENT_ENTRIES: usize = 100_000;

impl SplitIndex {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn parent_index(&mut self, parent: &Path) -> &ParentSplitIndex {
        let key = path_key(parent);
        self.parents.entry(key).or_insert_with(|| {
            let mut index = ParentSplitIndex::default();
            if let Ok(rd) = fs::read_dir(fs_path(parent)) {
                for entry in rd.flatten().take(MAX_PARENT_ENTRIES) {
                    // Directories named like a volume are not volumes.
                    match entry.file_type() {
                        Ok(ft) if ft.is_dir() => continue,
                        Ok(_) => {}
                        Err(_) => continue,
                    }
                    let entry_name =
                        entry.file_name().to_string_lossy().into_owned();
                    if let Some(info) = split_part_info(&entry_name) {
                        index.by_group.entry(info.group_key).or_default().push((
                            info.index,
                            entry_name.to_lowercase(),
                            entry_name,
                        ));
                    } else if entry_name.to_lowercase().ends_with(".rar") {
                        index
                            .rar_names
                            .entry(entry_name.to_lowercase())
                            .or_insert(entry_name);
                    }
                }
            }
            for volumes in index.by_group.values_mut() {
                volumes.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            }
            index
        })
    }

    /// Every volume of the split set `path` belongs to: the
    /// representative path first, then the extra volumes in the
    /// same folder sorted by volume index. A non-split archive
    /// returns just itself. Old-style RAR is covered both ways:
    /// "book.rar" (volume 1, no split suffix of its own) picks
    /// up "book.r00"..., and a "book.r00" representative picks
    /// up "book.rar" + siblings.
    pub(crate) fn parts(&mut self, path: &Path) -> Vec<PathBuf> {
        let primary = path.to_path_buf();
        let Some(name) = path.file_name().map(|s| s.to_string_lossy().into_owned())
        else {
            return vec![primary];
        };
        let Some(parent) = path.parent().map(|p| p.to_path_buf()) else {
            return vec![primary];
        };
        let info = split_part_info(&name);
        // Old-style first volume: "book.rar" with "book.rNN" siblings.
        let old_rar_stem = if info.is_none() && name.to_lowercase().ends_with(".rar") {
            Some(name[..name.len() - 4].to_lowercase())
        } else {
            None
        };
        if info.is_none() && old_rar_stem.is_none() {
            return vec![primary];
        }
        let index = self.parent_index(&parent);
        let mut extras: Vec<(u32, String, PathBuf)> = Vec::new();
        if let Some(info) = &info {
            if let Some(volumes) = index.by_group.get(&info.group_key) {
                for (volume_index, lower_name, entry_name) in volumes {
                    if entry_name.eq_ignore_ascii_case(&name) {
                        continue; // the representative itself
                    }
                    extras.push((
                        *volume_index,
                        lower_name.clone(),
                        parent.join(entry_name),
                    ));
                }
            }
            // OldRar sets: "book.rar" is volume 1.
            if info.kind == SplitKind::OldRar {
                let first = format!("{}.rar", info.stem.to_lowercase());
                if let Some(entry_name) = index.rar_names.get(&first) {
                    if !entry_name.eq_ignore_ascii_case(&name) {
                        extras.push((
                            1,
                            entry_name.to_lowercase(),
                            parent.join(entry_name),
                        ));
                    }
                }
            }
        } else if let Some(stem) = &old_rar_stem {
            let group_key = format!("{stem}\u{1}oldrar");
            if let Some(volumes) = index.by_group.get(&group_key) {
                for (volume_index, lower_name, entry_name) in volumes {
                    extras.push((
                        *volume_index,
                        lower_name.clone(),
                        parent.join(entry_name),
                    ));
                }
            }
        }
        extras.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut parts = vec![primary];
        parts.extend(extras.into_iter().map(|(_, _, p)| p));
        parts
    }
}

/// Single-item convenience form of SplitIndex::parts.
pub(crate) fn split_parts(path: &Path) -> Vec<PathBuf> {
    SplitIndex::new().parts(path)
}

/* ---------------- folder aggregate ---------------- */

#[derive(Clone, Copy)]
struct FolderStats {
    files: u64,
    bytes: u64,
    capped: bool,
}

/// Recursive file count + byte total under a real directory.
/// Symlinks are counted as single entries (link size) and never
/// followed; unreadable subfolders are skipped. Stops at the caps
/// and reports `capped` instead of walking an unbounded tree.
fn aggregate_folder(root: &Path) -> FolderStats {
    aggregate_folder_capped(root, MAX_FOLDER_FILES, MAX_FOLDER_DEPTH)
}

fn aggregate_folder_capped(root: &Path, max_files: u64, max_depth: u32) -> FolderStats {
    let mut stats = FolderStats { files: 0, bytes: 0, capped: false };
    let mut entries_seen: u64 = 0;
    let mut stack: Vec<(PathBuf, u32)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(fs_path(&dir)) else {
            continue;
        };
        for entry in rd.flatten() {
            entries_seen += 1;
            if entries_seen > MAX_FOLDER_ENTRIES {
                stats.capped = true;
                return stats;
            }
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                // file_type() does not follow symlinks: a link to a
                // directory lands in the file branch below.
                if depth + 1 > max_depth {
                    stats.capped = true;
                    continue;
                }
                stack.push((dir.join(entry.file_name()), depth + 1));
            } else {
                if stats.files >= max_files {
                    stats.capped = true;
                    return stats;
                }
                stats.files += 1;
                // DirEntry::metadata is symlink_metadata: link size
                // for links, never the target's.
                stats.bytes = stats
                    .bytes
                    .saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    stats
}

/* ---------------- plan ---------------- */

pub fn plan_delete_impl(items: &[Item], pair_delete: bool) -> Value {
    let mut total_bytes: u64 = 0;
    let mut folder_count: u64 = 0;
    let mut folder_file_count: u64 = 0;
    let mut folder_bytes: u64 = 0;
    let mut split_extra_count: u64 = 0;
    let mut deletable_count: u64 = 0;
    let mut skipped_count: u64 = 0;
    let mut folder_capped = false;
    let mut recycle_unavailable_ids: Vec<String> = Vec::new();
    // Batch grouping: one parent enumeration per folder (split
    // volumes), one aggregate per distinct folder path, one
    // stat per distinct volume, one drive-type probe per drive
    // — however many selected items share them.
    let mut split_index = SplitIndex::new();
    let mut folder_stats_cache: HashMap<String, FolderStats> = HashMap::new();
    let mut file_size_cache: HashMap<String, u64> = HashMap::new();
    let mut drive_cache: HashMap<String, bool> = HashMap::new();

    for item in items {
        if !deletable_kind(&item.kind) {
            skipped_count += 1;
            continue;
        }
        let Ok(path) = validate_delete_path(&item.path) else {
            skipped_count += 1;
            continue;
        };
        deletable_count += 1;
        if recycle_unavailable_cached(&path, &mut drive_cache) {
            recycle_unavailable_ids.push(item.id.clone());
        }
        if matches!(item.kind.as_str(), "archive" | "nested-archive" | "archive-chapter" | "photo") {
            let parts = if item.kind == "photo" {
                photo_parts(&path, pair_delete)
            } else {
                split_index.parts(&path)
            };
            split_extra_count += (parts.len() - 1) as u64;
            for part in &parts {
                let size = *file_size_cache
                    .entry(path_key(part))
                    .or_insert_with(|| {
                        fs::symlink_metadata(fs_path(part))
                            .map(|m| m.len())
                            .unwrap_or(0)
                    });
                total_bytes = total_bytes.saturating_add(size);
            }
        } else {
            if matches!(item.kind.as_str(), "folder" | "container") {
                folder_count += 1;
            }
            match fs::symlink_metadata(fs_path(&path)) {
                Ok(md) if md.is_dir() => {
                    let stats = *folder_stats_cache
                        .entry(path_key(&path))
                        .or_insert_with(|| aggregate_folder(&path));
                    folder_file_count = folder_file_count.saturating_add(stats.files);
                    folder_bytes = folder_bytes.saturating_add(stats.bytes);
                    total_bytes = total_bytes.saturating_add(stats.bytes);
                    folder_capped = folder_capped || stats.capped;
                }
                Ok(md) => {
                    // Folder item whose path is now a file/symlink:
                    // deleting removes just that entry.
                    total_bytes = total_bytes.saturating_add(md.len());
                }
                Err(_) => {}
            }
        }
    }

    json!({
        "ok": deletable_count > 0,
        "count": items.len(),
        "totalBytes": total_bytes,
        "folderCount": folder_count,
        "folderFileCount": folder_file_count,
        "folderBytes": folder_bytes,
        "splitExtraCount": split_extra_count,
        "deletableCount": deletable_count,
        "skippedCount": skipped_count,
        "folderCapped": folder_capped,
        "recycleUnavailableCount": recycle_unavailable_ids.len(),
        "recycleUnavailableIds": recycle_unavailable_ids,
    })
}

/* ---------------- deletion ---------------- */

pub(crate) fn classify_io_error(err: &std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    // Windows sharing/lock violations first: their ErrorKind is not
    // stable across releases, the raw codes (32/33) are.
    #[cfg(windows)]
    match err.raw_os_error() {
        Some(32) | Some(33) => return "locked",
        Some(5) => return "permission",
        Some(2) | Some(3) => return "not_found",
        _ => {}
    }
    match err.kind() {
        ErrorKind::NotFound => "not_found",
        ErrorKind::PermissionDenied => "permission",
        _ => "other",
    }
}

/// Clear the read-only flag on a file or a whole tree (never
/// following symlinks), so a retry can succeed where the flag was
/// the only blocker. Bounded; best-effort.
fn clear_readonly_tree(path: &Path) {
    const MAX_ENTRIES: usize = 200_000;
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    let mut seen = 0usize;
    while let Some(current) = stack.pop() {
        seen += 1;
        if seen > MAX_ENTRIES {
            return;
        }
        let Ok(md) = fs::symlink_metadata(fs_path(&current)) else {
            continue;
        };
        if md.file_type().is_symlink() {
            continue; // never touch the target
        }
        if md.permissions().readonly() {
            let mut perms = md.permissions();
            perms.set_readonly(false);
            let _ = fs::set_permissions(fs_path(&current), perms);
        }
        if md.is_dir() {
            if let Ok(rd) = fs::read_dir(fs_path(&current)) {
                for entry in rd.flatten() {
                    // Bound memory as well as work: a directory
                    // with millions of entries must not push them
                    // all before the seen-cap can bite. Symlink
                    // children are never queued (their targets
                    // are not ours to chmod).
                    if seen + stack.len() >= MAX_ENTRIES {
                        return;
                    }
                    match entry.file_type() {
                        Ok(ft) if ft.is_symlink() => continue,
                        Ok(_) => {}
                        Err(_) => continue,
                    }
                    stack.push(current.join(entry.file_name()));
                }
            }
        }
    }
}

fn path_gone(path: &Path) -> bool {
    matches!(
        fs::symlink_metadata(fs_path(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    )
}

/// Permanently delete one file, symlink (link only), or directory
/// tree. One retry after clearing read-only flags. `allow_dir`
/// is false for file items (archive/text/...): if the path has
/// become a real directory since the scan — or is swapped for
/// one mid-delete — refuse instead of recursively deleting a
/// tree the user approved as a single file. The check runs on
/// the fresh stat here, not only in the caller, to narrow the
/// swap window.
fn delete_path_permanent(path: &Path, allow_dir: bool) -> Result<(), &'static str> {
    let md = fs::symlink_metadata(fs_path(path)).map_err(|e| classify_io_error(&e))?;
    if md.is_dir() && !allow_dir {
        return Err("other");
    }
    let attempt = |path: &Path| -> std::io::Result<()> {
        if md.file_type().is_symlink() {
            // Link only, never the target. A directory symlink /
            // junction needs remove_dir on Windows; a file symlink
            // needs remove_file. Try both.
            fs::remove_file(fs_path(path)).or_else(|_| fs::remove_dir(fs_path(path)))
        } else if md.is_dir() {
            // remove_dir_all does not follow symlinks inside the
            // tree; links are removed as links.
            fs::remove_dir_all(fs_path(path))
        } else {
            fs::remove_file(fs_path(path))
        }
    };
    match attempt(path) {
        Ok(()) => Ok(()),
        Err(first) => {
            if path_gone(path) {
                return Ok(());
            }
            clear_readonly_tree(path);
            match attempt(path) {
                Ok(()) => Ok(()),
                Err(_) if path_gone(path) => Ok(()),
                Err(second) => Err(classify_io_error(&second)),
            }
            .map_err(|kind| {
                // Prefer the retry's classification, but a first
                // permission failure that the retry turned into a
                // generic error still reads as permission.
                if kind == "other" && classify_io_error(&first) == "permission" {
                    "permission"
                } else {
                    kind
                }
            })
        }
    }
}

/// Move one path to the Windows recycle bin. Off Windows there is
/// no recycle bin to offer, so this always reports unavailable and
/// the frontend falls back to asking about permanent deletion.
fn recycle_path(path: &Path, allow_dir: bool) -> Result<(), &'static str> {
    if !allow_dir {
        match fs::symlink_metadata(fs_path(path)) {
            Ok(md) if md.is_dir() => return Err("other"),
            Ok(_) => {}
            Err(e) => return Err(classify_io_error(&e)),
        }
    }
    if recycle_unavailable(path) {
        return Err("recycle_unavailable");
    }
    #[cfg(windows)]
    {
        shell_recycle(path)
    }
    #[cfg(not(windows))]
    {
        Err("recycle_unavailable")
    }
}

#[cfg(windows)]
fn classify_shell_error(code: i32, display_path: &str) -> &'static str {
    match code {
        2 | 3 => "not_found",
        5 | 0x78 => "permission", // ERROR_ACCESS_DENIED / DE_ACCESSDENIEDSRC
        32 | 33 => "locked",      // sharing / lock violation
        0x81 => "recycle_unavailable", // DE_FILENAMETOOLONG
        // The shell API has no long-path support; a failure on a
        // very long path is most usefully reported as "recycle
        // unavailable" so permanent deletion (which uses \\?\)
        // can be offered instead.
        _ if display_path.chars().count() > 240 => "recycle_unavailable",
        _ => "other",
    }
}

#[cfg(windows)]
fn shell_recycle_once(display_path: &str) -> Result<(), &'static str> {
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_NOCONFIRMATION, FOF_SILENT,
        FO_DELETE, SHFILEOPSTRUCTW,
    };
    // pFrom is a double-NUL-terminated list; one path per call so
    // success/failure is attributable per file.
    let mut wide: Vec<u16> = display_path.encode_utf16().collect();
    wide.push(0);
    wide.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: wide.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: op and wide outlive the call; pFrom points at the
    // double-NUL-terminated buffer above.
    let code = unsafe { SHFileOperationW(&mut op) };
    if path_gone(Path::new(display_path)) {
        return Ok(());
    }
    if code == 0 && op.fAnyOperationsAborted == 0 {
        // Shell claims success but the path is still there.
        return Err("other");
    }
    Err(classify_shell_error(code, display_path))
}

#[cfg(windows)]
fn shell_recycle(path: &Path) -> Result<(), &'static str> {
    // The shell API rejects \\?\ verbatim prefixes; strip it. (A
    // path that only works verbatim then fails in the shell and is
    // classified recycle_unavailable by length, see above.)
    let display = strip_verbatim_prefix(&path.to_string_lossy());
    match shell_recycle_once(&display) {
        Ok(()) => Ok(()),
        Err(kind) => {
            // Read-only entries can make the shell abort silently
            // under FOF_NOCONFIRMATION; clear and retry once.
            if path_gone(path) {
                return Ok(());
            }
            clear_readonly_tree(path);
            shell_recycle_once(&display).map_err(|retry_kind| {
                if retry_kind == "other" {
                    kind
                } else {
                    retry_kind
                }
            })
        }
    }
}

/// True for kinds that name a directory tree; file kinds must
/// never turn into a recursive delete (see delete_path_permanent).
fn kind_allows_dir(kind: &str) -> bool {
    matches!(kind, "folder" | "container")
}

/// Delete one item whose split volumes were resolved up front
/// (batch snapshot, before any deletion changed the folder).
/// `already_deleted` holds path_keys of targets an earlier item
/// in this batch already removed — a duplicate item, a second
/// representative of the same split set, or a book inside an
/// already-deleted folder is a success (the goal is met), not a
/// spurious not_found.
fn delete_one(
    item: &Item,
    permanent: bool,
    parts: &[PathBuf],
    already_deleted: &mut HashSet<String>,
    drive_cache: &mut HashMap<String, bool>,
) -> Result<(), &'static str> {
    if !deletable_kind(&item.kind) {
        return Err("unsupported_kind");
    }
    let path = validate_delete_path(&item.path)?;
    if already_deleted.contains(&path_key(&path)) {
        return Ok(());
    }
    let md = fs::symlink_metadata(fs_path(&path)).map_err(|e| classify_io_error(&e))?;
    if matches!(item.kind.as_str(), "archive" | "nested-archive" | "archive-chapter" | "photo" | "pdf" | "text" | "video") && md.is_dir() {
        // The representative path became a real directory since the
        // scan; never recursively delete what was listed as a file.
        return Err("other");
    }
    // Extra split volumes first, representative last: a failure
    // leaves the representative in place so the item stays visible
    // and the delete can be retried.
    let targets: Vec<PathBuf> = if matches!(item.kind.as_str(), "archive" | "nested-archive" | "archive-chapter" | "photo")
        && !parts.is_empty()
    {
        let mut ordered: Vec<PathBuf> = parts[1..].to_vec();
        ordered.push(parts[0].clone());
        ordered
    } else {
        vec![path]
    };
    // Recycle preflight: if any volume cannot go to the bin,
    // fail before deleting the others — a half-recycled split
    // set helps nobody, and the plan already predicted this so
    // the frontend should have split the batch.
    if !permanent
        && targets
            .iter()
            .any(|target| recycle_unavailable_cached(target, drive_cache))
    {
        return Err("recycle_unavailable");
    }
    let allow_dir = kind_allows_dir(&item.kind);
    let mut first_error: Option<&'static str> = None;
    for (index, target) in targets.iter().enumerate() {
        let is_representative = index + 1 == targets.len();
        if already_deleted.contains(&path_key(target)) {
            continue;
        }
        let result = if permanent {
            delete_path_permanent(target, allow_dir)
        } else {
            recycle_path(target, allow_dir)
        };
        match result {
            Ok(()) => {
                already_deleted.insert(path_key(target));
            }
            Err(kind) => {
                // An extra volume that already vanished is not a
                // failure; the representative's absence was checked
                // above and still counts.
                if !is_representative && kind == "not_found" {
                    already_deleted.insert(path_key(target));
                    continue;
                }
                if first_error.is_none() {
                    first_error = Some(kind);
                }
            }
        }
    }
    match first_error {
        None => Ok(()),
        Some(kind) => Err(kind),
    }
}

/// Batch size ceiling for delete/rename commands. A library
/// selection is at most thousands; the cap only refuses crafted
/// unbounded work. Excess items report "other", in order.
pub(crate) const MAX_BATCH_ITEMS: usize = 100_000;

/// Core of delete_items: filesystem work only. Returns the contract
/// value plus the indices of successfully deleted items, so the
/// command wrapper can run thumbnail/resume cleanup and logging.
/// Split volumes for the whole batch are resolved first, grouped
/// by parent folder (one enumeration per folder), before any
/// deletion changes what a later item would find.
pub fn delete_items_impl(items: &[Item], permanent: bool, pair_delete: bool) -> (Value, Vec<usize>) {
    let mut split_index = SplitIndex::new();
    let parts_by_item: Vec<Vec<PathBuf>> = items
        .iter()
        .map(|item| {
            if matches!(item.kind.as_str(), "archive" | "nested-archive" | "archive-chapter" | "photo") {
                match validate_delete_path(&item.path) {
                    Ok(path) => {
                        if item.kind == "photo" {
                            photo_parts(&path, pair_delete)
                        } else {
                            split_index.parts(&path)
                        }
                    }
                    Err(_) => Vec::new(),
                }
            } else {
                Vec::new()
            }
        })
        .collect();
    let mut results: Vec<Value> = Vec::with_capacity(items.len());
    let mut succeeded: Vec<usize> = Vec::new();
    let mut already_deleted: HashSet<String> = HashSet::new();
    // Roots of folder trees deleted earlier in this batch: an
    // item inside one is already gone with it.
    let mut deleted_roots: Vec<String> = Vec::new();
    let mut drive_cache: HashMap<String, bool> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        let inside_deleted_root = deletable_kind(&item.kind)
            && validate_delete_path(&item.path)
                .map(|path| {
                    let key = path_key(&path);
                    deleted_roots.iter().any(|root| {
                        key == *root
                            || key
                                .strip_prefix(root.as_str())
                                .map(|rest| rest.starts_with(['/', '\\']))
                                .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        let outcome = if index >= MAX_BATCH_ITEMS {
            Err("other")
        } else if inside_deleted_root {
            Ok(())
        } else {
            delete_one(
                item,
                permanent,
                &parts_by_item[index],
                &mut already_deleted,
                &mut drive_cache,
            )
        };
        match outcome {
            Ok(()) => {
                if kind_allows_dir(&item.kind) {
                    if let Ok(path) = validate_delete_path(&item.path) {
                        deleted_roots.push(path_key(&path));
                    }
                }
                succeeded.push(index);
                results.push(json!({
                    "id": item.id, "path": item.path,
                    "ok": true, "errorKind": null,
                }));
            }
            Err(kind) => {
                results.push(json!({
                    "id": item.id, "path": item.path,
                    "ok": false, "errorKind": kind,
                }));
            }
        }
    }
    (json!({ "results": results }), succeeded)
}

/* ---------------- commands ---------------- */

#[tauri::command]
pub async fn plan_delete(items: Vec<Item>, pair_delete: Option<bool>) -> Value {
    tauri::async_runtime::spawn_blocking(move || plan_delete_impl(&items, pair_delete.unwrap_or(false)))
        .await
        .unwrap_or_else(|_| {
            json!({
                "ok": false, "count": 0, "totalBytes": 0, "folderCount": 0,
                "folderFileCount": 0, "folderBytes": 0, "splitExtraCount": 0,
                "deletableCount": 0, "skippedCount": 0, "folderCapped": false,
                "recycleUnavailableCount": 0, "recycleUnavailableIds": [],
            })
        })
}

#[tauri::command]
pub async fn delete_items(items: Vec<Item>, permanent: bool, pair_delete: Option<bool>) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        // Capture cover thumbnail keys BEFORE deleting: the archive
        // stem embeds file size/mtime, so it cannot be derived
        // after the file is gone.
        let cover_keys: Vec<Vec<String>> = items
            .iter()
            .map(|item| {
                if deletable_kind(&item.kind) {
                    crate::library::cover_thumb_keys(item)
                } else {
                    Vec::new()
                }
            })
            .collect();
        let (value, succeeded) = delete_items_impl(&items, permanent, pair_delete.unwrap_or(false));
        // DB cleanup batched: one thumbnail delete transaction,
        // one scan each for book settings and progress — the old
        // per-item form rescanned both tables for every book.
        // Progress at/inside deleted items is cleared;
        // folder_index rows self-invalidate via the folder
        // mtime/count fingerprint, so they are left alone.
        let thumb_keys: Vec<String> = succeeded
            .iter()
            .flat_map(|&index| cover_keys[index].iter().cloned())
            .collect();
        crate::db::delete_thumbs(&thumb_keys);
        let deleted_paths: Vec<String> = succeeded
            .iter()
            .map(|&index| items[index].path.clone())
            .collect();
        crate::db::delete_book_settings_for_paths(&deleted_paths);
        crate::db::delete_progress_for_paths(&deleted_paths);
        crate::db::delete_photo_marks_for_paths(&deleted_paths);
        // Counts and kinds only — never filenames or paths.
        if !succeeded.is_empty() {
            crate::log_line(&format!("delete ok count={}", succeeded.len()));
        }
        let mut failed_kinds: Vec<(&str, usize)> = Vec::new();
        if let Some(results) = value["results"].as_array() {
            for result in results {
                if let Some(kind) = result["errorKind"].as_str() {
                    match failed_kinds.iter_mut().find(|(k, _)| *k == kind) {
                        Some((_, n)) => *n += 1,
                        None => failed_kinds.push((kind, 1)),
                    }
                }
            }
        }
        for (kind, n) in failed_kinds {
            crate::log_line(&format!("delete failed kind={kind} count={n}"));
        }
        value
    })
    .await
    .unwrap_or_else(|_| json!({ "results": [] }))
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> bool {
    let ok = reveal_in_explorer_impl(&path);
    crate::log_line(&format!("reveal ok={ok}"));
    ok
}

fn reveal_in_explorer_impl(path: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Same validation as delete/rename: an absolute item path
        // with no quote/wildcard/control characters, so the
        // /select,"..." argument below cannot be broken out of
        // by a crafted string.
        if validate_delete_path(path).is_err() {
            return false;
        }
        if fs::symlink_metadata(fs_path(Path::new(path))).is_err() {
            return false;
        }
        // Absolute explorer.exe path: never resolve through PATH or
        // the current directory. raw_arg keeps the canonical
        // /select,"<path>" shape explorer parses, spaces included
        // (a Windows path cannot contain a double quote).
        let explorer = match std::env::var("SystemRoot") {
            // Only trust a plain drive-rooted SystemRoot; a
            // tampered environment must not redirect the spawn.
            Ok(root)
                if is_windows_drive_path(&format!("{root}\\x"))
                    && !root.contains('"') =>
            {
                format!("{root}\\explorer.exe")
            }
            _ => "C:\\Windows\\explorer.exe".to_string(),
        };
        let display = strip_verbatim_prefix(path);
        std::process::Command::new(explorer)
            .raw_arg(format!("/select,\"{display}\""))
            .spawn()
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "viewshelf-delete-test-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(kind: &str, path: &Path) -> Item {
        Item {
            id: path.to_string_lossy().into_owned(),
            name: path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            file_name: path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            kind: kind.to_string(),
            ext: String::new(),
            size: None,
            mtime: 0.0,
            self_images: false,
            tags: Vec::new(),
            title: String::new(),
            entry_prefix: None,
            page_count: None,
            nested_entry: None,
            metadata: None,
            rating: 0,
            flag: String::new(),
            paired_jpeg: false,
        }
    }

    fn write(path: &Path, bytes: usize) {
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn split_part_volumes_plan_and_delete() {
        let dir = temp_dir("part");
        let p1 = dir.join("[작가] 한글 제목.part1.rar");
        let p2 = dir.join("[작가] 한글 제목.part2.rar");
        let other = dir.join("[작가] 한글 제목.part1.zip");
        write(&p1, 100);
        write(&p2, 50);
        write(&other, 999);
        let items = vec![item("archive", &p1)];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["ok"], json!(true));
        assert_eq!(plan["count"], json!(1));
        assert_eq!(plan["deletableCount"], json!(1));
        assert_eq!(plan["skippedCount"], json!(0));
        assert_eq!(plan["splitExtraCount"], json!(1));
        assert_eq!(plan["totalBytes"], json!(150));
        let (value, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert_eq!(value["results"][0]["ok"], json!(true));
        assert_eq!(value["results"][0]["errorKind"], Value::Null);
        assert!(!p1.exists() && !p2.exists());
        assert!(other.exists(), "different split set untouched");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_numeric_volumes_plan_and_delete() {
        let dir = temp_dir("numeric");
        let p1 = dir.join("한글책.7z.001");
        let p2 = dir.join("한글책.7z.002");
        let p3 = dir.join("한글책.7z.003");
        write(&p1, 10);
        write(&p2, 20);
        write(&p3, 30);
        let items = vec![item("archive", &p1)];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["splitExtraCount"], json!(2));
        assert_eq!(plan["totalBytes"], json!(60));
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert!(!p1.exists() && !p2.exists() && !p3.exists());
        // Plain numeric split without archive extension.
        let q1 = dir.join("그냥책.001");
        let q2 = dir.join("그냥책.002");
        write(&q1, 5);
        write(&q2, 6);
        let items = vec![item("archive", &q1)];
        assert_eq!(plan_delete_impl(&items, false)["splitExtraCount"], json!(1));
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert!(!q1.exists() && !q2.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_old_rar_volumes_from_both_representatives() {
        let dir = temp_dir("oldrar");
        let first = dir.join("옛날책.rar");
        let r00 = dir.join("옛날책.r00");
        let r01 = dir.join("옛날책.r01");
        write(&first, 10);
        write(&r00, 10);
        write(&r01, 10);
        // Representative is the .rar first volume.
        let items = vec![item("archive", &first)];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["splitExtraCount"], json!(2));
        assert_eq!(plan["totalBytes"], json!(30));
        // Representative is a .r00 volume: .rar + .r01 are extras.
        let items = vec![item("archive", &r00)];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["splitExtraCount"], json!(2));
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert!(!first.exists() && !r00.exists() && !r01.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_aggregate_counts_recursively() {
        let dir = temp_dir("folder");
        let book = dir.join("한글 폴더");
        fs::create_dir_all(book.join("하위")).unwrap();
        write(&book.join("001.jpg"), 100);
        write(&book.join("하위").join("002.jpg"), 200);
        write(&book.join("하위").join("003.jpg"), 300);
        let items = vec![item("folder", &book)];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["folderCount"], json!(1));
        assert_eq!(plan["folderFileCount"], json!(3));
        assert_eq!(plan["folderBytes"], json!(600));
        assert_eq!(plan["totalBytes"], json!(600));
        assert_eq!(plan["folderCapped"], json!(false));
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert!(!book.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn folder_aggregate_and_delete_do_not_follow_symlinks() {
        let dir = temp_dir("symlink");
        let outside = dir.join("밖의파일.jpg");
        write(&outside, 500);
        let book = dir.join("책폴더");
        fs::create_dir_all(&book).unwrap();
        write(&book.join("001.jpg"), 100);
        std::os::unix::fs::symlink(&outside, book.join("링크.jpg")).unwrap();
        let stats = aggregate_folder(&book);
        assert_eq!(stats.files, 2);
        // Link counted at link size, target bytes not included.
        assert!(stats.bytes < 500, "bytes={}", stats.bytes);
        let items = vec![item("container", &book)];
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert!(!book.exists());
        assert!(outside.exists(), "symlink target untouched");
        // Deleting a symlink item removes the link only.
        let link = dir.join("링크책.zip");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let items = vec![item("archive", &link)];
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0]);
        assert!(fs::symlink_metadata(&link).is_err());
        assert!(outside.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn aggregate_caps_stop_the_walk() {
        let dir = temp_dir("caps");
        for i in 0..10 {
            write(&dir.join(format!("{i}.jpg")), 1);
        }
        let stats = aggregate_folder_capped(&dir, 4, 32);
        assert_eq!(stats.files, 4);
        assert!(stats.capped);
        // Depth cap: file at the top counts, deep file does not.
        let deep_root = temp_dir("deep");
        write(&deep_root.join("top.jpg"), 1);
        let mut deep = deep_root.clone();
        for _ in 0..40 {
            deep = deep.join("d");
        }
        fs::create_dir_all(&deep).unwrap();
        write(&deep.join("bottom.jpg"), 1);
        let stats = aggregate_folder(&deep_root);
        assert_eq!(stats.files, 1);
        assert!(stats.capped);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&deep_root);
    }

    #[test]
    fn unsafe_paths_are_refused() {
        for raw in [
            "",
            "relative/book.zip",
            "book.zip",
            "/",
            "C:\\",
            "C:",
            "C:book.zip",
            "\\\\server\\share",
            "\\\\server\\share\\",
            "\\\\?\\C:\\",
            "\\\\?\\UNC\\server\\share",
            "/tmp/books/..",
            "C:\\books\\..\\secret.zip",
            // Trailing dot/space disguises + device namespace.
            "C:\\books\\.. \\secret.zip",
            "C:\\books\\...\\secret.zip",
            "C:\\books\\foo. \\secret.zip",
            "/tmp/books/foo /secret.zip",
            "\\\\.\\C:\\books\\secret.zip",
            "\\\\.\\GLOBALROOT\\Device\\secret",
            "\\\\?\\GLOBALROOT\\Device\\secret",
            "//./C:/books/secret.zip",
            // Shell wildcards / ADS / quote injection shapes.
            "C:\\books\\*.zip",
            "C:\\books\\book?.zip",
            "C:\\books\\book.zip:hidden",
            "C:\\books\\book.zip:$DATA",
            "C:\\books\\\"book\".zip",
            "/tmp/books/*.zip",
        ] {
            assert_eq!(validate_delete_path(raw), Err("other"), "{raw:?}");
        }
        for raw in [
            "/tmp/book.zip",
            "C:\\books\\한글책.zip",
            "\\\\server\\share\\books\\book.zip",
            "\\\\?\\C:\\books\\book.zip",
            "\\\\?\\UNC\\server\\share\\book.zip",
        ] {
            assert!(validate_delete_path(raw).is_ok(), "{raw:?}");
        }
        // Through delete_one as well.
        let mut bad = item("folder", Path::new("/"));
        bad.path = "/".to_string();
        assert_eq!(
            delete_one(
                &bad,
                true,
                &[],
                &mut HashSet::new(),
                &mut HashMap::new()
            ),
            Err("other")
        );
        assert_eq!(plan_delete_impl(&[bad], true)["skippedCount"], json!(1));
    }

    #[test]
    fn readonly_file_permanent_delete() {
        let dir = temp_dir("readonly");
        let file = dir.join("읽기전용.zip");
        write(&file, 10);
        let mut perms = fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&file, perms).unwrap();
        let items = vec![item("archive", &file)];
        let (value, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0], "{value}");
        assert!(!file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_not_found() {
        let dir = temp_dir("missing");
        let items = vec![item("archive", &dir.join("없는책.zip"))];
        let (value, succeeded) = delete_items_impl(&items, true, false);
        assert!(succeeded.is_empty());
        assert_eq!(value["results"][0]["ok"], json!(false));
        assert_eq!(value["results"][0]["errorKind"], json!("not_found"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn chapter_and_nested_delete_outer_file() {
        let dir = temp_dir("skipped");
        let file = dir.join("이미지콜렉션.zip");
        write(&file, 10);
        let items = vec![
            item("archive-chapter", &file),
            item("nested-archive", &file),
            item("archive", &file),
        ];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["count"], json!(3));
        assert_eq!(plan["deletableCount"], json!(3));
        assert_eq!(plan["skippedCount"], json!(0));
        // Chapter item (reader delete while viewing a chapter):
        // deletes the outer file itself, like nested-archive.
        let (value, succeeded) = delete_items_impl(&items[..1], true, false);
        assert_eq!(succeeded, vec![0], "{value}");
        assert!(!file.exists(), "chapter delete removes the outer file");
        write(&file, 10);
        let (value, succeeded) = delete_items_impl(&items[1..2], true, false);
        assert_eq!(succeeded, vec![0], "{value}");
        assert!(!file.exists(), "nested delete removes the outer file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn recycle_is_unavailable_off_windows() {
        let dir = temp_dir("recycle");
        let file = dir.join("책.zip");
        write(&file, 10);
        let items = vec![item("archive", &file)];
        let (value, succeeded) = delete_items_impl(&items, false);
        assert!(succeeded.is_empty());
        assert_eq!(
            value["results"][0]["errorKind"],
            json!("recycle_unavailable")
        );
        assert!(file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn network_paths_have_no_recycle_bin() {
        assert!(is_unc_path("\\\\server\\share\\book.zip"));
        assert!(is_unc_path("//server/share/book.zip"));
        assert!(is_unc_path("\\\\?\\UNC\\server\\share\\book.zip"));
        assert!(!is_unc_path("C:\\books\\book.zip"));
        assert!(!is_unc_path("\\\\?\\C:\\books\\book.zip"));
        assert!(!is_unc_path("/tmp/book.zip"));
        assert_eq!(
            strip_verbatim_prefix("\\\\?\\C:\\books\\book.zip"),
            "C:\\books\\book.zip"
        );
        assert_eq!(
            strip_verbatim_prefix("\\\\?\\UNC\\server\\share\\book.zip"),
            "\\\\server\\share\\book.zip"
        );
        assert_eq!(strip_verbatim_prefix("C:\\a.zip"), "C:\\a.zip");
    }

    #[test]
    fn recycle_prediction_covers_unc_and_long_paths() {
        // UNC spellings: no recycle bin on a NAS/share.
        assert!(recycle_unavailable_path("\\\\nas\\books\\한글책.zip"));
        assert!(recycle_unavailable_path("//nas/books/book.zip"));
        assert!(recycle_unavailable_path(
            "\\\\?\\UNC\\nas\\books\\book.zip"
        ));
        // Over-long shell path predicts unavailable on any host.
        let long = format!("C:\\{}\\book.zip", "a".repeat(240));
        assert!(recycle_unavailable_path(&long));
        #[cfg(windows)]
        {
            // A normal fixed-drive path is bin-served; the test
            // host's C: is a fixed disk in practice.
            assert!(!recycle_unavailable_path("C:\\books\\book.zip"));
        }
        #[cfg(not(windows))]
        {
            // No recycle bin off Windows at all.
            assert!(recycle_unavailable_path("/tmp/book.zip"));
            assert!(recycle_unavailable_path("C:\\books\\book.zip"));
        }
    }

    #[test]
    fn plan_reports_recycle_unavailable_items() {
        let dir = temp_dir("plan-recycle");
        let local = dir.join("로컬책.zip");
        write(&local, 10);
        let mut nas = item("archive", &local);
        nas.id = "nas-item".to_string();
        nas.path = "\\\\nas\\books\\한글책.zip".to_string();
        let items = vec![item("archive", &local), nas];
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["deletableCount"], json!(2));
        // The NAS item is always predicted unavailable; the local
        // temp file is too off Windows (no bin there).
        let ids = plan["recycleUnavailableIds"].as_array().unwrap();
        assert!(ids.iter().any(|v| v == "nas-item"), "{plan}");
        assert_eq!(
            plan["recycleUnavailableCount"].as_u64().unwrap() as usize,
            ids.len()
        );
        #[cfg(not(windows))]
        assert_eq!(plan["recycleUnavailableCount"], json!(2));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_duplicate_and_inside_deleted_folder_succeed() {
        let dir = temp_dir("batch-dup");
        let folder = dir.join("폴더");
        fs::create_dir_all(&folder).unwrap();
        let inside = folder.join("안쪽.zip");
        write(&inside, 10);
        let solo = dir.join("혼자.part1.rar");
        let solo2 = dir.join("혼자.part2.rar");
        write(&solo, 10);
        write(&solo2, 10);
        // Folder first, then the book inside it, then the same
        // split representative twice: every goal is met, so
        // every item succeeds instead of reporting not_found.
        let items = vec![
            item("container", &folder),
            item("archive", &inside),
            item("archive", &solo),
            item("archive", &solo),
            item("archive", &solo2),
        ];
        let (value, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded, vec![0, 1, 2, 3, 4], "{value}");
        assert!(!folder.exists() && !solo.exists() && !solo2.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_index_groups_many_items_in_one_folder() {
        let dir = temp_dir("split-index");
        let mut items = Vec::new();
        for n in 0..20 {
            let p1 = dir.join(format!("책{n}.part1.rar"));
            let p2 = dir.join(format!("책{n}.part2.rar"));
            write(&p1, 10);
            write(&p2, 20);
            items.push(item("archive", &p1));
        }
        // Unrelated files the index must not pick up.
        write(&dir.join("다른책.zip"), 999);
        let plan = plan_delete_impl(&items, false);
        assert_eq!(plan["splitExtraCount"], json!(20));
        assert_eq!(plan["totalBytes"], json!(20 * 30));
        let (_, succeeded) = delete_items_impl(&items, true, false);
        assert_eq!(succeeded.len(), 20);
        assert!(dir.join("다른책.zip").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_path_that_became_directory_is_refused() {
        let dir = temp_dir("became-dir");
        let path = dir.join("책.zip");
        fs::create_dir_all(&path).unwrap();
        write(&path.join("keep.jpg"), 10);
        let items = vec![item("archive", &path)];
        let (value, succeeded) = delete_items_impl(&items, true, false);
        assert!(succeeded.is_empty(), "{value}");
        assert!(path.join("keep.jpg").exists(), "tree untouched");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn io_error_classification() {
        use std::io::{Error, ErrorKind};
        assert_eq!(
            classify_io_error(&Error::new(ErrorKind::NotFound, "x")),
            "not_found"
        );
        assert_eq!(
            classify_io_error(&Error::new(ErrorKind::PermissionDenied, "x")),
            "permission"
        );
        assert_eq!(
            classify_io_error(&Error::new(ErrorKind::InvalidData, "x")),
            "other"
        );
    }
}
