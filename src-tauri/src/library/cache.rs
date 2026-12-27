//! Cache pruning (LRU caps), cache-root preparation, self-check.

use super::*;

/// Total size of a directory tree, never following symlinks/
/// junctions (cycle-safe) and saturating on overflow.
pub(crate) fn dir_size(dir: &Path) -> u64 {
    fn walk(dir: &Path, total: &mut u64, depth: usize) {
        if depth > 16 {
            return;
        }
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                if md.file_type().is_symlink() {
                    continue;
                }
                if md.is_dir() {
                    walk(&e.path(), total, depth + 1);
                } else if md.is_file() {
                    *total = total.saturating_add(md.len());
                }
            }
        }
    }
    let mut total = 0u64;
    walk(dir, &mut total, 0);
    total
}

/// Prune throttling state: (last prune instant, bytes promoted
/// since). Page extraction calls prune after every batch; walking
/// the whole cache each time is wasted IO when little changed.
pub(crate) fn prune_state() -> &'static Mutex<(Option<std::time::Instant>, u64)> {
    static STATE: OnceLock<Mutex<(Option<std::time::Instant>, u64)>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new((None, 0)))
}

/// Throttled prune for the page-extraction path: runs at most every
/// 30s unless >=64MB was promoted since the last run.
pub(crate) fn prune_cache_throttled(
    cache_root: &Path,
    protected: &std::collections::HashSet<PathBuf>,
    promoted_bytes: u64,
) {
    {
        let mut state = prune_state().lock().unwrap_or_else(|e| e.into_inner());
        state.1 = state.1.saturating_add(promoted_bytes);
        let due = match state.0 {
            None => true,
            Some(last) => {
                last.elapsed() >= std::time::Duration::from_secs(30)
                    || state.1 >= 64 * 1024 * 1024
            }
        };
        if !due {
            return;
        }
        state.0 = Some(std::time::Instant::now());
        state.1 = 0;
    }
    prune_cache_inner(cache_root, TOTAL_CACHE_CAP_BYTES, protected);
}

/// Prune the whole cache beyond a total size cap (startup / explicit).
/// Page cache is LRU; legacy whole-book extractions and cover/
/// thumbnail caches are evicted oldest-first. The page cache has its
/// own 500MB cap, so the 2GB total is a backstop that mainly cleans
/// up legacy extractions. Single scan of the page cache feeds both
/// the page cap and the total.
pub fn prune_cache(cache_root: &Path, cap_bytes: u64) {
    {
        let mut state = prune_state().lock().unwrap_or_else(|e| e.into_inner());
        state.0 = Some(std::time::Instant::now());
        state.1 = 0;
    }
    prune_cache_inner(
        cache_root,
        cap_bytes,
        &std::collections::HashSet::new(),
    );
}

pub(crate) fn prune_cache_inner(
    cache_root: &Path,
    cap_bytes: u64,
    protected: &std::collections::HashSet<PathBuf>,
) {
    // Cover/thumbnail caches: keep at most ~2000 entries each, oldest first.
    for sub in ["covers", "thumbs", "jxl"] {
        let dir = cache_root.join(sub);
        if let Ok(rd) = fs::read_dir(&dir) {
            let mut entries: Vec<(PathBuf, i64)> = rd
                .flatten()
                .map(|e| {
                    let m = e.metadata().map(|m| mtime_ms(&m) as i64).unwrap_or(0);
                    (e.path(), m)
                })
                .collect();
            if entries.len() > 2000 {
                entries.sort_by_key(|e| e.1);
                for (path, _) in entries.iter().take(entries.len() - 2000) {
                    if path.is_dir() {
                        let _ = fs::remove_dir_all(path);
                    } else {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }
    let (page_files, page_total) = scan_page_cache(cache_root);
    let other_total: u64 = ["books", "covers", "thumbs", "nested", "jxl"]
        .iter()
        .map(|sub| dir_size(&cache_root.join(sub)))
        .fold(0u64, |a, b| a.saturating_add(b));
    // Page cap first, using the same scan for the total below.
    let page_cap = PAGE_CACHE_CAP_BYTES.min(cap_bytes);
    let mut page_total = evict_pages(page_files.clone(), page_total, page_cap, protected);
    let mut total = page_total.saturating_add(other_total);
    if total <= cap_bytes {
        return;
    }
    // Legacy whole-book cache dirs, oldest lastUsed first.
    let books_dir = cache_root.join("books");
    if let Ok(rd) = fs::read_dir(&books_dir) {
        let mut dirs: Vec<(PathBuf, u64, i64)> = Vec::new();
        for e in rd.flatten() {
            let dir = e.path();
            if !dir.is_dir() {
                continue;
            }
            // Read both meta names: pre-2.0 cache dirs (carried over
            // by the cache-root rename) carry the old name; nothing
            // writes either name anymore, this only feeds LRU order.
            let last_used = fs::read_to_string(dir.join(".viewshelf-meta.json"))
                .or_else(|_| fs::read_to_string(dir.join(".comic-viewer-meta.json")))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|m| m["lastUsed"].as_i64())
                .unwrap_or(0);
            dirs.push((dir.clone(), dir_size(&dir), last_used));
        }
        dirs.sort_by_key(|d| d.2);
        for (dir, size, _) in dirs {
            if total <= cap_bytes {
                break;
            }
            if fs::remove_dir_all(&dir).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
    if total > cap_bytes {
        // Materialized nested archives, oldest first (re-extractable).
        let nested_dir = cache_root.join("nested");
        if let Ok(rd) = fs::read_dir(&nested_dir) {
            let mut dirs: Vec<(PathBuf, u64, i64)> = rd
                .flatten()
                .map(|e| {
                    let dir = e.path();
                    let m = e.metadata().map(|m| mtime_ms(&m) as i64).unwrap_or(0);
                    let size = dir_size(&dir);
                    (dir, size, m)
                })
                .collect();
            dirs.sort_by_key(|d| d.2);
            for (dir, size, _) in dirs {
                if total <= cap_bytes {
                    break;
                }
                if fs::remove_dir_all(&dir).is_ok() {
                    total = total.saturating_sub(size);
                }
            }
        }
    }
    if total > cap_bytes {
        // Still over: squeeze the page cache below its usual cap,
        // reusing the original scan (evicted files just fail removal).
        let allowed = cap_bytes.saturating_sub(total.saturating_sub(page_total));
        page_total = evict_pages(page_files, page_total, allowed, protected);
        let _ = page_total;
    }
}

/* ---------------- startup self-check ----------------
   Non-identifying diagnostics only: versions, writability booleans,
   and whether the embedded 7-Zip unpacks and runs. No paths, no
   filenames, nothing about the user's library. */

/// Ensure the fixed cache root is a real directory, not a symlink/
/// junction planted at the predictable temp path (which would
/// redirect every cache write/read). A link is removed (link only,
/// never its target) and recreated as a plain directory.
pub fn prepare_cache_root(cache_root: &Path) -> bool {
    if let Ok(md) = fs::symlink_metadata(cache_root) {
        if md.file_type().is_symlink() {
            // remove_dir removes a junction link itself on Windows;
            // remove_file covers a plain symlink. Neither follows.
            let _ = fs::remove_dir(cache_root);
            let _ = fs::remove_file(cache_root);
        }
    }
    if fs::create_dir_all(cache_root).is_err() {
        return false;
    }
    fs::symlink_metadata(cache_root)
        .map(|m| m.is_dir() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn self_check(cache_root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    let cache_ok = prepare_cache_root(cache_root) && {
        let probe = cache_root.join(format!(
            ".write-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let ok = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .is_ok();
        let _ = fs::remove_file(&probe);
        ok
    };
    lines.push(format!("selfcheck cache_writable={cache_ok}"));
    let temp_ok = {
        let probe = std::env::temp_dir().join(format!(
            ".viewshelf-write-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let ok = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .is_ok();
        let _ = fs::remove_file(&probe);
        ok
    };
    lines.push(format!("selfcheck temp_writable={temp_ok}"));
    match seven_bin() {
        Ok(bin) => {
            let unpacked = fs::metadata(&bin).map(|m| m.len() > 0).unwrap_or(false);
            lines.push(format!("selfcheck seven_unpacked={unpacked}"));
            // `7z i` prints format/codec info and exits 0; it proves the
            // binary + dll actually load and run on this machine.
            let mut cmd = Command::new(&bin);
            cmd.arg("i");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            let ran = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|st| st.success())
                .unwrap_or(false);
            lines.push(format!("selfcheck seven_runs={ran}"));
        }
        Err(_) => lines.push("selfcheck seven_unpacked=false seven_runs=false".to_string()),
    }
    lines
}
