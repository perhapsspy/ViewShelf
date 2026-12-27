//! Rename backend (v2.0.0): single + batch rename with preview
//! validation done again here (the frontend preview is advisory;
//! this is authoritative), split-archive volumes renamed together,
//! two-phase moves so name swaps inside a batch work, and DB
//! linkage (cover thumbnail keys, resume slot, per-folder view /
//! index keys) carried over to the new name.
//!
//! Contract: `rename_items(pairs)` where pairs = [{ item, newName }]
//! -> { results: [{ id, oldPath, newPath, ok, errorKind }] } in
//! input order. errorKind is null on success, else "invalid_name" |
//! "conflict" | "not_found" | "permission" | "locked" |
//! "unsupported_kind" | "other". Undo is the same call with the
//! names swapped (the frontend keeps the previous names).
//!
//! Logs carry counts and error kinds only — never filenames.

use crate::core::split_part_info;
use crate::delete::{
    classify_io_error, path_key, validate_delete_path, SplitIndex,
    MAX_BATCH_ITEMS,
};
use crate::library::{fs_path, Item};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamePair {
    pub item: Item,
    pub new_name: String,
}

fn renamable_kind(kind: &str) -> bool {
    matches!(kind, "archive" | "folder" | "container" | "text" | "unsupported" | "photo" | "pdf" | "video")
}

/// Windows filename rules, applied on every OS so behavior (and the
/// preview) is identical: no separators or <>:"|?*, no control
/// chars, no trailing dot/space, no reserved device names.
pub fn validate_new_name(name: &str) -> Result<(), &'static str> {
    // Windows caps a name at 255 UTF-16 code units (astral
    // characters count double), not 255 chars.
    if name.is_empty() || name.encode_utf16().count() > 255 {
        return Err("invalid_name");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("invalid_name");
    }
    if name
        .chars()
        .any(|c| (c as u32) < 0x20 || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
    {
        return Err("invalid_name");
    }
    // Reserved device names, compared after trimming the
    // trailing dots/spaces Win32 itself strips ("CON .zip"
    // still opens the console device).
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end_matches([' ', '.'])
        .to_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4",
        "COM5", "COM6", "COM7", "COM8", "COM9", "LPT0", "LPT1", "LPT2",
        "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        return Err("invalid_name");
    }
    Ok(())
}

struct Move {
    pair_index: usize,
    from: PathBuf,
    to: PathBuf,
    temp: Option<PathBuf>,
    done: bool,
}

/// Expand one pair into filesystem moves. A split archive renames
/// every volume: the new stem comes from newName minus the
/// representative's split suffix (".part1.rar", ".7z.001", ".rar"
/// for old-style sets), and each volume keeps its own suffix.
fn expand_moves(
    pair_index: usize,
    pair: &RenamePair,
    split_index: &mut SplitIndex,
) -> Result<Vec<Move>, &'static str> {
    if !renamable_kind(&pair.item.kind) {
        return Err("unsupported_kind");
    }
    validate_new_name(&pair.new_name)?;
    let path = validate_delete_path(&pair.item.path)?;
    let parent = path.parent().ok_or("other")?.to_path_buf();
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .ok_or("other")?;
    // Parent-folder grouping: the batch shares one enumeration
    // per folder instead of rescanning it for every pair.
    let parts = split_index.parts(&path);
    let is_split = parts.len() > 1 || split_part_info(&file_name).is_some();
    if !is_split {
        return Ok(vec![Move {
            pair_index,
            from: path,
            to: parent.join(&pair.new_name),
            temp: None,
            done: false,
        }]);
    }
    // Representative stem/suffix.
    let (rep_stem, rep_suffix) = match split_part_info(&file_name) {
        Some(info) => {
            let suffix = file_name
                .get(info.stem.len()..)
                .ok_or("other")?
                .to_string();
            (info.stem, suffix)
        }
        // Old-style first volume "book.rar" with .rNN siblings.
        None => {
            let stem_end = file_name.len().checked_sub(4).ok_or("other")?;
            (
                file_name.get(..stem_end).ok_or("other")?.to_string(),
                file_name.get(stem_end..).ok_or("other")?.to_string(),
            )
        }
    };
    let _ = rep_stem;
    let new_stem = if pair
        .new_name
        .to_lowercase()
        .ends_with(&rep_suffix.to_lowercase())
        && pair.new_name.len() > rep_suffix.len()
    {
        pair.new_name[..pair.new_name.len() - rep_suffix.len()].to_string()
    } else {
        // Extension editing was allowed or the suffix changed:
        // strip the last extension and keep volume suffixes.
        match pair.new_name.rfind('.') {
            Some(dot) if dot > 0 => pair.new_name[..dot].to_string(),
            _ => pair.new_name.clone(),
        }
    };
    if new_stem.is_empty() {
        return Err("invalid_name");
    }
    let mut moves = Vec::new();
    for part in parts {
        let part_name = part
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .ok_or("other")?;
        let suffix = match split_part_info(&part_name) {
            Some(info) => part_name
                .get(info.stem.len()..)
                .ok_or("other")?
                .to_string(),
            None => part_name
                .get(part_name.len().saturating_sub(4)..)
                .ok_or("other")?
                .to_string(), // .rar
        };
        let target_name = format!("{new_stem}{suffix}");
        validate_new_name(&target_name)?;
        moves.push(Move {
            pair_index,
            from: part,
            to: parent.join(target_name),
            temp: None,
            done: false,
        });
    }
    Ok(moves)
}

/* ---------------- no-replace rename ----------------
   Plain fs::rename overwrites an existing destination on Unix
   (and MoveFileEx with REPLACE would on Windows). Every move
   in this module — to temp, to final, and especially rollback
   — must instead fail when the destination appeared meanwhile:
   a file created at the old name while a rename was in flight
   is somebody else's data, and rolling back over it would
   destroy it. */

fn already_exists(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::AlreadyExists
        || matches!(err.raw_os_error(), Some(17) | Some(80) | Some(183))
}

fn classify_rename_error(err: &std::io::Error) -> &'static str {
    if already_exists(err) {
        "conflict"
    } else {
        classify_io_error(err)
    }
}

/// Rename `from` to `to`, failing if `to` already exists.
/// Windows: MoveFileExW without MOVEFILE_REPLACE_EXISTING is
/// atomic no-replace. Unix: regular files go through
/// hard-link + unlink (link fails EEXIST atomically, same
/// inode, same folder so same filesystem); directories and
/// symlinks fall back to an existence check + rename, which
/// keeps a narrow race on dev platforms only.
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let wide = |path: &Path| -> Vec<u16> {
            path.to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect()
        };
        let from_wide = wide(&fs_path(from));
        let to_wide = wide(&fs_path(to));
        // SAFETY: both buffers are NUL-terminated and outlive
        // the call; flags=0 means no replace, no copy fallback.
        let ok = unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), 0) };
        if ok != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(windows))]
    {
        let md = fs::symlink_metadata(fs_path(from))?;
        if md.is_file() && !md.file_type().is_symlink() {
            fs::hard_link(fs_path(from), fs_path(to))?;
            if let Err(err) = fs::remove_file(fs_path(from)) {
                // Undo the link so the file lives in one place.
                let _ = fs::remove_file(fs_path(to));
                return Err(err);
            }
            return Ok(());
        }
        if fs::symlink_metadata(fs_path(to)).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "destination exists",
            ));
        }
        fs::rename(fs_path(from), fs_path(to))
    }
}

/// Move `current` back to `original` without ever overwriting:
/// if something else now sits at `original`, land next to it
/// under a visible recovery name instead of destroying either
/// file or stranding this one at a hidden temp name.
fn rollback_move(current: &Path, original: &Path) {
    match rename_no_replace(current, original) {
        Ok(()) => return,
        Err(err) if !already_exists(&err) => {
            // Genuine failure (locked, permission): one retry
            // after a breath is not meaningful here; leave the
            // file where it is rather than guessing.
            return;
        }
        Err(_) => {}
    }
    let Some(parent) = original.parent() else { return };
    let Some(file_name) = original.file_name().map(|s| s.to_string_lossy().into_owned())
    else {
        return;
    };
    let (stem, ext) = match file_name.rfind('.') {
        Some(dot) if dot > 0 => (&file_name[..dot], &file_name[dot..]),
        _ => (file_name.as_str(), ""),
    };
    for n in 1..=100u32 {
        let candidate = if n == 1 {
            parent.join(format!("{stem} (복구){ext}"))
        } else {
            parent.join(format!("{stem} (복구 {n}){ext}"))
        };
        match rename_no_replace(current, &candidate) {
            Ok(()) => return,
            Err(err) if already_exists(&err) => continue,
            Err(_) => return,
        }
    }
}

/// Roll back every move of failed pairs, in reverse order so
/// chains unwind the way they were wound. Finished volumes
/// come back from their final name, unfinished from temp.
fn rollback_failed(moves: &mut [Move], errors: &HashMap<usize, &'static str>) {
    for mv in moves.iter_mut().rev() {
        if !errors.contains_key(&mv.pair_index) {
            continue;
        }
        if mv.done {
            rollback_move(&mv.to.clone(), &mv.from.clone());
            mv.done = false;
        } else if let Some(temp) = mv.temp.take() {
            rollback_move(&temp, &mv.from.clone());
        }
    }
}

/// Core of rename_items: filesystem work only. Returns the contract
/// value plus (pair_index, old representative path, new
/// representative path) for successes, for DB linkage in the wrapper.
pub fn rename_items_impl(
    pairs: &[RenamePair],
) -> (Value, Vec<(usize, String, String)>) {
    let mut errors: HashMap<usize, &'static str> = HashMap::new();
    let mut moves: Vec<Move> = Vec::new();
    // One parent enumeration per folder for the whole batch.
    let mut split_index = SplitIndex::new();
    for (index, pair) in pairs.iter().enumerate() {
        if index >= MAX_BATCH_ITEMS {
            errors.insert(index, "other");
            continue;
        }
        match expand_moves(index, pair, &mut split_index) {
            Ok(mut expanded) => {
                // Representative must exist; extra split volumes may
                // legitimately be missing (incomplete set) — skip
                // those instead of failing the whole rename.
                let mut kept = Vec::new();
                for (i, mv) in expanded.drain(..).enumerate() {
                    if fs::symlink_metadata(fs_path(&mv.from)).is_ok() {
                        kept.push(mv);
                    } else if i == 0 {
                        errors.insert(index, "not_found");
                    }
                }
                if !errors.contains_key(&index) {
                    moves.extend(kept);
                }
            }
            Err(kind) => {
                errors.insert(index, kind);
            }
        }
    }
    // Unchanged names are a successful no-op, excluded from moves so
    // they cannot conflict with themselves.
    moves.retain(|mv| mv.from != mv.to);
    // Duplicate targets inside the batch: every pair aiming at a
    // duplicated target conflicts. Duplicate sources (the same
    // file renamed twice, or two representatives of one split
    // set) and nested sources (a folder and a book inside it)
    // are likewise ambiguous — conflict instead of half-moving.
    let mut target_counts: HashMap<String, usize> = HashMap::new();
    let mut source_counts: HashMap<String, usize> = HashMap::new();
    for mv in &moves {
        *target_counts.entry(path_key(&mv.to)).or_insert(0) += 1;
        *source_counts.entry(path_key(&mv.from)).or_insert(0) += 1;
    }
    let source_keys: HashSet<String> =
        moves.iter().map(|mv| path_key(&mv.from)).collect();
    for mv in &moves {
        if errors.contains_key(&mv.pair_index) {
            continue;
        }
        let target_key = path_key(&mv.to);
        let duplicate_target =
            target_counts.get(&target_key).copied().unwrap_or(0) > 1;
        let duplicate_source =
            source_counts.get(&path_key(&mv.from)).copied().unwrap_or(0) > 1;
        // An ancestor of this source is also moving: after the
        // ancestor goes to its temp name this path no longer
        // resolves, so the batch cannot be done as stated.
        let nested_source = mv.from.ancestors().skip(1).any(|ancestor| {
            source_keys.contains(&path_key(ancestor))
        });
        // Existing target conflicts unless it is one of the batch's
        // own sources (swap) or the same path in different case.
        let exists = fs::symlink_metadata(fs_path(&mv.to)).is_ok();
        let own_source = source_keys.contains(&target_key);
        if duplicate_target
            || duplicate_source
            || nested_source
            || (exists && !own_source)
        {
            errors.insert(mv.pair_index, "conflict");
        }
    }
    moves.retain(|mv| !errors.contains_key(&mv.pair_index));

    // Phase 1: everything to a unique temp name in the same
    // folder. Phase 2: temp -> final. Swaps and case-only
    // renames work, and a failure rolls the pair's volumes back
    // to their old names. Every step is no-replace: a temp name
    // squatted by another process is retried under a new name,
    // a final/old name occupied meanwhile is never overwritten.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for (i, mv) in moves.iter_mut().enumerate() {
        if errors.contains_key(&mv.pair_index) {
            continue;
        }
        let parent = mv.from.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut last_error: Option<std::io::Error> = None;
        for attempt in 0..16u32 {
            let temp = parent.join(format!(
                ".viewshelf-rename-{}-{stamp}-{i}-{attempt}",
                std::process::id()
            ));
            match rename_no_replace(&mv.from, &temp) {
                Ok(()) => {
                    mv.temp = Some(temp);
                    last_error = None;
                    break;
                }
                Err(err) if already_exists(&err) => {
                    last_error = Some(err);
                    continue;
                }
                Err(err) => {
                    last_error = Some(err);
                    break;
                }
            }
        }
        if let Some(err) = last_error {
            errors
                .entry(mv.pair_index)
                .or_insert_with(|| classify_rename_error(&err));
        }
    }
    // Roll back pairs that failed phase 1 (their other volumes
    // may already sit at temp names).
    rollback_failed(&mut moves, &errors);
    for mv in moves.iter_mut() {
        if errors.contains_key(&mv.pair_index) {
            continue;
        }
        let Some(temp) = mv.temp.clone() else { continue };
        match rename_no_replace(&temp, &mv.to) {
            Ok(()) => {
                mv.temp = None;
                mv.done = true;
            }
            Err(e) => {
                errors
                    .entry(mv.pair_index)
                    .or_insert_with(|| classify_rename_error(&e));
            }
        }
    }
    // Roll back pairs that failed phase 2.
    rollback_failed(&mut moves, &errors);

    let mut succeeded: Vec<(usize, String, String)> = Vec::new();
    let mut results: Vec<Value> = Vec::with_capacity(pairs.len());
    for (index, pair) in pairs.iter().enumerate() {
        let parent = Path::new(&pair.item.path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        // Representative target: first move of the pair, else the
        // plain parent/newName (no-op rename).
        let new_path = moves
            .iter()
            .find(|mv| mv.pair_index == index)
            .map(|mv| mv.to.to_string_lossy().into_owned())
            .unwrap_or_else(|| parent.join(&pair.new_name).to_string_lossy().into_owned());
        match errors.get(&index) {
            None => {
                succeeded.push((index, pair.item.path.clone(), new_path.clone()));
                results.push(json!({
                    "id": pair.item.id, "oldPath": pair.item.path,
                    "newPath": new_path, "ok": true, "errorKind": null,
                }));
            }
            Some(kind) => {
                results.push(json!({
                    "id": pair.item.id, "oldPath": pair.item.path,
                    "newPath": new_path, "ok": false, "errorKind": kind,
                }));
            }
        }
    }
    (json!({ "results": results }), succeeded)
}

/* ---------------- commands ---------------- */

#[tauri::command]
pub async fn rename_items(pairs: Vec<RenamePair>) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        // Capture cover keys before renaming (archive stem embeds
        // path-derived cache key); recompute after with the new path.
        let old_keys: Vec<Vec<String>> = pairs
            .iter()
            .map(|pair| {
                if renamable_kind(&pair.item.kind) {
                    crate::library::cover_thumb_keys(&pair.item)
                } else {
                    Vec::new()
                }
            })
            .collect();
        let (value, succeeded) = rename_items_impl(&pairs);
        // DB linkage batched: one thumbnail-key transaction, one
        // scan per folder-state table, one progress scan — the
        // old per-item form rescanned all of them for every
        // renamed book, and its sequential key moves lost rows
        // on name swaps.
        let mut thumb_pairs: Vec<(String, String)> = Vec::new();
        let mut folder_renames: Vec<(String, String)> = Vec::new();
        let mut progress_renames: Vec<(String, String, String)> = Vec::new();
        for (index, old_path, new_path) in &succeeded {
            if old_path == new_path {
                continue;
            }
            let mut new_item = pairs[*index].item.clone();
            new_item.path = new_path.clone();
            new_item.id = new_path.clone();
            if let Some(name) = Path::new(new_path).file_name() {
                new_item.file_name = name.to_string_lossy().into_owned();
            }
            let new_keys = crate::library::cover_thumb_keys(&new_item);
            for (old_key, new_key) in old_keys[*index].iter().zip(new_keys.iter()) {
                thumb_pairs.push((old_key.clone(), new_key.clone()));
            }
            folder_renames.push((old_path.clone(), new_path.clone()));
            progress_renames.push((
                old_path.clone(),
                new_path.clone(),
                pairs[*index].new_name.clone(),
            ));
        }
        crate::db::rename_thumbs(&thumb_pairs);
        crate::db::rename_folder_keys_batch(&folder_renames);
        crate::db::rename_progress_batch(&progress_renames);
        crate::db::rename_photo_marks_batch(&folder_renames);
        // XMP sidecars follow renamed photos (best-effort; the DB
        // mark already moved, and a leftover sidecar is harmless).
        for (old_path, new_path) in &folder_renames {
            let old_xmp = crate::library::xmp_sidecar_path(Path::new(old_path));
            let new_xmp = crate::library::xmp_sidecar_path(Path::new(new_path));
            if old_xmp != new_xmp
                && std::fs::metadata(&old_xmp).map(|m| m.is_file()).unwrap_or(false)
                && std::fs::metadata(&new_xmp).is_err()
            {
                let _ = std::fs::rename(&old_xmp, &new_xmp);
            }
        }
        if !succeeded.is_empty() {
            crate::log_line(&format!("rename ok count={}", succeeded.len()));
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
            crate::log_line(&format!("rename failed kind={kind} count={n}"));
        }
        value
    })
    .await
    .unwrap_or_else(|_| json!({ "results": [] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "viewshelf-rename-test-{}-{tag}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(dir: &Path, name: &str, kind: &str) -> Item {
        let path = dir.join(name);
        Item {
            id: path.to_string_lossy().into_owned(),
            name: name.rsplit('.').nth(1).unwrap_or(name).to_string(),
            file_name: name.to_string(),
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

    fn pair(dir: &Path, name: &str, kind: &str, new_name: &str) -> RenamePair {
        RenamePair { item: item(dir, name, kind), new_name: new_name.to_string() }
    }

    #[test]
    fn validate_names() {
        assert!(validate_new_name("[작가] 제목 1권.zip").is_ok());
        assert!(validate_new_name("").is_err());
        assert!(validate_new_name("a/b.zip").is_err());
        assert!(validate_new_name("a:b.zip").is_err());
        assert!(validate_new_name("제목.").is_err());
        assert!(validate_new_name("제목 ").is_err());
        assert!(validate_new_name("CON.zip").is_err());
        assert!(validate_new_name("con").is_err());
        assert!(validate_new_name("CON .zip").is_err());
        assert!(validate_new_name("COM0.zip").is_err());
        // 255 UTF-16 units: 128 astral chars = 256 units.
        assert!(validate_new_name(&"\u{1F600}".repeat(127)).is_ok());
        assert!(validate_new_name(&"\u{1F600}".repeat(128)).is_err());
    }

    #[test]
    fn single_and_folder_rename() {
        let dir = temp_dir("single");
        fs::write(dir.join("[작가] 옛제목.zip"), b"x").unwrap();
        fs::create_dir(dir.join("옛 폴더")).unwrap();
        fs::write(dir.join("옛 폴더").join("001.jpg"), b"x").unwrap();
        let pairs = vec![
            pair(&dir, "[작가] 옛제목.zip", "archive", "[작가] 새제목.zip"),
            pair(&dir, "옛 폴더", "container", "새 폴더"),
        ];
        let (value, succeeded) = rename_items_impl(&pairs);
        assert_eq!(succeeded.len(), 2, "{value}");
        assert!(dir.join("[작가] 새제목.zip").exists());
        assert!(dir.join("새 폴더").join("001.jpg").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflict_duplicate_and_swap() {
        let dir = temp_dir("conflict");
        fs::write(dir.join("a.zip"), b"a").unwrap();
        fs::write(dir.join("b.zip"), b"b").unwrap();
        fs::write(dir.join("c.zip"), b"c").unwrap();
        // a -> b conflicts with existing b (not in batch).
        let (value, succeeded) =
            rename_items_impl(&[pair(&dir, "a.zip", "archive", "b.zip")]);
        assert!(succeeded.is_empty());
        assert_eq!(value["results"][0]["errorKind"], "conflict");
        // Duplicate targets both conflict, nothing moves.
        let pairs = vec![
            pair(&dir, "a.zip", "archive", "x.zip"),
            pair(&dir, "c.zip", "archive", "x.zip"),
        ];
        let (_v, succeeded) = rename_items_impl(&pairs);
        assert!(succeeded.is_empty());
        assert!(dir.join("a.zip").exists() && dir.join("c.zip").exists());
        // Swap inside one batch works (two-phase).
        let pairs = vec![
            pair(&dir, "a.zip", "archive", "b.zip"),
            pair(&dir, "b.zip", "archive", "a.zip"),
        ];
        let (_v, succeeded) = rename_items_impl(&pairs);
        assert_eq!(succeeded.len(), 2);
        assert_eq!(fs::read(dir.join("a.zip")).unwrap(), b"b");
        assert_eq!(fs::read(dir.join("b.zip")).unwrap(), b"a");
        // Undo = swapped call restores.
        let pairs = vec![
            pair(&dir, "b.zip", "archive", "a.zip"),
            pair(&dir, "a.zip", "archive", "b.zip"),
        ];
        let (_v, succeeded) = rename_items_impl(&pairs);
        assert_eq!(succeeded.len(), 2);
        assert_eq!(fs::read(dir.join("a.zip")).unwrap(), b"a");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_volumes_rename_together() {
        let dir = temp_dir("split");
        for name in ["책.part1.rar", "책.part2.rar", "책.part3.rar"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        for name in ["묶음.7z.001", "묶음.7z.002"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        for name in ["옛.rar", "옛.r00", "옛.r01"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let pairs = vec![
            pair(&dir, "책.part1.rar", "archive", "[작가] 새책.part1.rar"),
            pair(&dir, "묶음.7z.001", "archive", "새묶음.7z.001"),
            pair(&dir, "옛.rar", "archive", "새것.rar"),
        ];
        let (value, succeeded) = rename_items_impl(&pairs);
        assert_eq!(succeeded.len(), 3, "{value}");
        for name in [
            "[작가] 새책.part1.rar", "[작가] 새책.part2.rar", "[작가] 새책.part3.rar",
            "새묶음.7z.001", "새묶음.7z.002",
            "새것.rar", "새것.r00", "새것.r01",
        ] {
            assert!(dir.join(name).exists(), "missing {name}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_never_overwrites_a_new_file() {
        let dir = temp_dir("rollback");
        // A file created at the original name while the rename
        // was in flight must survive the rollback; the renamed
        // file lands under a recovery name.
        let temp = dir.join(".viewshelf-rename-test");
        fs::write(&temp, b"mine").unwrap();
        let original = dir.join("책.zip");
        fs::write(&original, b"someone-else").unwrap();
        rollback_move(&temp, &original);
        assert_eq!(fs::read(&original).unwrap(), b"someone-else");
        assert_eq!(fs::read(dir.join("책 (복구).zip")).unwrap(), b"mine");
        assert!(!temp.exists());
        // Unoccupied original: plain restore.
        let temp2 = dir.join(".viewshelf-rename-test2");
        fs::write(&temp2, b"back").unwrap();
        let original2 = dir.join("돌아올책.zip");
        rollback_move(&temp2, &original2);
        assert_eq!(fs::read(&original2).unwrap(), b"back");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase2_conflict_rolls_back_without_overwriting() {
        let dir = temp_dir("phase2");
        fs::write(dir.join("a.zip"), b"a").unwrap();
        fs::write(dir.join("b.zip"), b"b").unwrap();
        fs::write(dir.join("c.zip"), b"c").unwrap();
        // a->b looks like a swap partner, but b->c conflicts
        // with the existing c, so b never vacates: a's phase 2
        // must fail no-replace and roll back, leaving b intact.
        let pairs = vec![
            pair(&dir, "a.zip", "archive", "b.zip"),
            pair(&dir, "b.zip", "archive", "c.zip"),
        ];
        let (value, succeeded) = rename_items_impl(&pairs);
        assert!(succeeded.is_empty(), "{value}");
        assert_eq!(value["results"][0]["errorKind"], "conflict");
        assert_eq!(value["results"][1]["errorKind"], "conflict");
        assert_eq!(fs::read(dir.join("a.zip")).unwrap(), b"a");
        assert_eq!(fs::read(dir.join("b.zip")).unwrap(), b"b");
        assert_eq!(fs::read(dir.join("c.zip")).unwrap(), b"c");
        // No temp files stranded.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("viewshelf-rename"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_and_nested_sources_conflict() {
        let dir = temp_dir("dup-source");
        fs::write(dir.join("a.zip"), b"a").unwrap();
        let pairs = vec![
            pair(&dir, "a.zip", "archive", "x.zip"),
            pair(&dir, "a.zip", "archive", "y.zip"),
        ];
        let (_v, succeeded) = rename_items_impl(&pairs);
        assert!(succeeded.is_empty());
        assert!(dir.join("a.zip").exists());
        // Folder + book inside it in one batch: the book
        // conflicts, the folder still renames with the book
        // inside under its old name.
        fs::create_dir(dir.join("폴더")).unwrap();
        fs::write(dir.join("폴더").join("책.zip"), b"x").unwrap();
        let mut inner = pair(&dir, "책.zip", "archive", "새책.zip");
        inner.item.path = dir.join("폴더").join("책.zip").to_string_lossy().into_owned();
        inner.item.id = inner.item.path.clone();
        let pairs = vec![pair(&dir, "폴더", "container", "새폴더"), inner];
        let (value, succeeded) = rename_items_impl(&pairs);
        assert_eq!(succeeded.len(), 1, "{value}");
        assert_eq!(value["results"][1]["errorKind"], "conflict");
        assert!(dir.join("새폴더").join("책.zip").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_missing_unsupported() {
        let dir = temp_dir("invalid");
        fs::write(dir.join("a.zip"), b"a").unwrap();
        let pairs = vec![
            pair(&dir, "a.zip", "archive", "나쁜/이름.zip"),
            pair(&dir, "없는.zip", "archive", "새.zip"),
            pair(&dir, "a.zip", "archive-chapter", "새.zip"),
        ];
        let (value, succeeded) = rename_items_impl(&pairs);
        assert!(succeeded.is_empty());
        assert_eq!(value["results"][0]["errorKind"], "invalid_name");
        assert_eq!(value["results"][1]["errorKind"], "not_found");
        assert_eq!(value["results"][2]["errorKind"], "unsupported_kind");
        assert!(dir.join("a.zip").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
