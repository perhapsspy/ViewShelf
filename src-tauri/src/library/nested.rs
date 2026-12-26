//! Nested archives (archive inside archive) materialization.

use super::*;

/* ---------------- nested archives + ComicInfo metadata ---------------- */

/// Materialized inner archives are capped so a hostile or accidental
/// nesting cannot fill the disk; covers use a tighter cap.
pub const MAX_NESTED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub(crate) const MAX_NESTED_COVER_BYTES: u64 = 1024 * 1024 * 1024;
/// Outer archive + up to two nested levels (tar.gz -> zip chapters
/// still works; deeper nesting is refused).
pub(crate) const MAX_NESTED_DEPTH: usize = 2;
pub(crate) const CHAIN_SEP: char = '\u{1f}';

pub(crate) fn split_chain(chain: &str) -> Vec<String> {
    chain
        .split(CHAIN_SEP)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

pub(crate) fn join_chain(parts: &[String]) -> String {
    parts.join(&CHAIN_SEP.to_string())
}

/// Extract an archive-inside-an-archive (chain of entry names) into
/// the cache and return the innermost archive's path. Each level is
/// size-capped and cached by outer-archive version + chain, so
/// reopening the same chapter never re-extracts.
pub(crate) fn materialize_nested(
    outer: &Path,
    chain: &[String],
    cache_root: &Path,
    cancelled: &dyn Fn() -> bool,
    low_priority: bool,
    max_bytes: u64,
) -> Result<PathBuf, String> {
    // Archive levels are capped at MAX_NESTED_DEPTH; a final
    // text-book entry may sit one level deeper (zip > zip > txt)
    // because it is extracted, not opened as another archive.
    let limit = if chain.last().map(|n| is_nested_text_name(n)).unwrap_or(false) {
        MAX_NESTED_DEPTH + 1
    } else {
        MAX_NESTED_DEPTH
    };
    if chain.len() > limit {
        return Err("압축파일이 너무 깊이 중첩돼 있어.".to_string());
    }
    let outer = first_part_path(outer);
    let outer_key = cache_key(&outer);
    let mut current = outer;
    for (level, entry_name) in chain.iter().enumerate() {
        let contents = list_contents(&current, cancelled)?;
        let entry = contents
            .find(entry_name)
            .ok_or_else(|| "중첩 압축 항목을 찾지 못했어.".to_string())?
            .clone();
        if entry.size > max_bytes {
            return Err(format!(
                "중첩 압축파일이 너무 커({}MB).",
                entry.size / (1024 * 1024)
            ));
        }
        let hash = fnv1a_hex(&format!(
            "{outer_key}|{}",
            join_chain(&chain[..=level])
        ));
        let dir = cache_root.join("nested").join(&hash);
        let base = entry_norm(&entry.name)
            .rsplit('/')
            .next()
            .unwrap_or("nested.bin")
            .to_string();
        // Cache file name carries no entry filename (privacy-first):
        // hash directory + neutral name, extension kept for sniffing
        // fallbacks that look at the name.
        let dest = dir.join(format!("nested{}", ext_of(&base)));
        let lock = key_lock(&format!("nested:{hash}"));
        let Some(_guard) = lock.lock_cancellable(cancelled) else {
            return Err("취소됨".to_string());
        };
        if cached_page(&dest, entry.size) {
            current = dest;
            continue;
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let staging = StagingDir::create(
            dir.join(format!(".staging-{}-{}", std::process::id(), now_ms())),
        )?;
        let staging_path = staging.path().to_path_buf();
        let extracted = extract_entries(
            &current,
            &staging_path,
            std::slice::from_ref(&entry.name),
            Some(&contents),
            &|_| {},
            cancelled,
            low_priority,
        )
        .and_then(|()| {
            let exact = safe_join(&staging_path, &entry.name);
            match exact {
                Some(p)
                    if cached_page(&p, entry.size)
                        && contained_file(&staging_path, &p) =>
                {
                    Ok(p)
                }
                _ => find_file_named(&staging_path, &base, 0)
                    .filter(|p| {
                        cached_page(p, entry.size)
                            && contained_file(&staging_path, p)
                    })
                    .ok_or_else(|| "중첩 압축파일을 추출하지 못했어.".to_string()),
            }
        })?;
        let _ = fs::remove_file(fs_path(&dest));
        fs::rename(fs_path(&extracted), fs_path(&dest)).map_err(|e| e.to_string())?;
        drop(staging);
        current = dest;
    }
    Ok(current)
}

/// True when opening would actually hit encryption: page images are
/// encrypted, or there are no direct images and the nested chapters
/// are. An encrypted ComicInfo.xml alone (or an encrypted nested
/// extra next to plain pages) must not block opening the book.
pub(crate) fn encrypted_relevant(contents: &ArchiveContents) -> bool {
    // Book content = pages, nested archives, text books. Prompt
    // up front only when every piece of content is encrypted;
    // a plain text chapter next to encrypted pages (or plain
    // pages next to an encrypted TXT) still opens, and the
    // encrypted part prompts when actually opened.
    let mut any_content = false;
    let mut any_plain = false;
    for e in &contents.entries {
        if is_image_name(&e.name)
            || is_nested_archive_name(&e.name)
            || is_nested_text_name(&e.name)
        {
            any_content = true;
            if !e.encrypted {
                any_plain = true;
            }
        }
    }
    any_content && !any_plain
}

/// Fail fast at open time when the book is encrypted and there is no
/// password to try, so the frontend can prompt before showing pages
/// that would all fail. With candidate passwords present, extraction
/// is the judge (PASSWORD_WRONG if none work).
pub(crate) fn check_password_available(archive: &Path, contents: &ArchiveContents) -> Result<(), String> {
    if !encrypted_relevant(contents) {
        return Ok(());
    }
    let key = cache_key(&first_part_path(archive));
    if matches!(known_password(&key), Some(Some(_))) {
        return Ok(());
    }
    if session_passwords().is_empty() {
        return Err(password_error(false));
    }
    Ok(())
}
