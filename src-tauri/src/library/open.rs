//! open_book / resolve_target: book opening and target resolution.

use super::*;

pub(crate) fn pages_json(images: Vec<PageImage>, cache_root: &Path, cancelled: &(dyn Fn() -> bool + Sync)) -> Value {
    // JXL folder pages transcode to PNG cache (the webview cannot
    // display JPEG XL). Transcoding every page sequentially at
    // open made a JXL folder book wait for the whole book; jobs
    // now run on a bounded worker pool (unique tmp names in
    // convert_jxl_to_png keep same-dest races safe), cached pages
    // skip work, and cancellation stops queued jobs. Failure
    // keeps the original path, as before.
    let mut paths: Vec<PathBuf> = images.iter().map(|img| img.path.clone()).collect();
    let mut jobs: Vec<(usize, PathBuf, PathBuf)> = Vec::new(); // (index, src, dest)
    let mut seen_dest = std::collections::HashSet::new();
    for (i, img) in images.iter().enumerate() {
        if ext_of(&img.name) != ".jxl" {
            continue;
        }
        let (mtime, size) = fs::metadata(fs_path(&img.path))
            .map(|m| (mtime_ms(&m) as i64, m.len()))
            .unwrap_or((0, 0));
        let key = fnv1a_hex(&format!("{}|{mtime}|{size}", img.path.to_string_lossy()));
        let dest = cache_root.join("jxl").join(format!("{key}.png"));
        if fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
            paths[i] = dest;
        } else if seen_dest.insert(dest.clone()) {
            jobs.push((i, img.path.clone(), dest));
        } else {
            // Same dest as an earlier job: filled in after the pool.
            jobs.push((usize::MAX, img.path.clone(), dest));
            paths[i] = PathBuf::new(); // placeholder, resolved below
        }
    }
    if !jobs.is_empty() && !cancelled() {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 4)
            .min(jobs.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Vec<std::sync::atomic::AtomicBool> =
            jobs.iter().map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let next = &next;
                let jobs = &jobs;
                let results = &results;
                scope.spawn(move || loop {
                    if cancelled() {
                        return;
                    }
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((_, src, dest)) = jobs.get(at) else { return };
                    if convert_jxl_to_png(src, dest) {
                        results[at].store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        });
        for (job, ok) in jobs.iter().zip(results.iter()) {
            let (i, src, dest) = job;
            let converted = ok.load(std::sync::atomic::Ordering::Relaxed)
                || fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false);
            if *i != usize::MAX {
                if converted {
                    paths[*i] = dest.clone();
                }
            } else {
                // Duplicate-dest placeholder: find its page by src.
                for (pi, img) in images.iter().enumerate() {
                    if img.path == *src && paths[pi].as_os_str().is_empty() {
                        paths[pi] = if converted { dest.clone() } else { src.clone() };
                    }
                }
            }
        }
    }
    // Any placeholder left by cancellation falls back to the source.
    for (i, img) in images.iter().enumerate() {
        if paths[i].as_os_str().is_empty() {
            paths[i] = img.path.clone();
        }
    }
    // RAW folder pages serve the extracted preview JPEG (plugin
    // develop when installed); the original path rides along as
    // `source` for rating/EXIF. A RAW without a usable preview
    // keeps its path and the reader placeholder explains.
    for (img, path) in images.iter().zip(paths.iter_mut()) {
        if is_raw_name(&img.name) {
            if let Some(served) = photo_page_jpeg(&img.path, cache_root) {
                *path = served;
            }
        }
    }
    Value::Array(
        images
            .into_iter()
            .zip(paths)
            .map(|(img, path)| json!({
                "name": img.name,
                "path": path.to_string_lossy(),
                "source": img.path.to_string_lossy(),
                "raw": is_raw_name(&img.name),
            }))
            .collect(),
    )
}

/// Streaming page list for loose photo/folder books: entry
/// carries the source path, path stays null, and get_pages
/// materializes each page on demand (RAW preview extraction,
/// HEIF shell render, display downscale into the local cache).
/// Opening a DCIM/100NC_ZR folder therefore reads only the
/// directory, however many 24Mpx photos it holds — the old
/// pages_json path extracted every RAW preview sequentially
/// before the first page could show.
pub(crate) fn pages_json_streaming(images: Vec<PageImage>) -> Value {
    Value::Array(
        images
            .into_iter()
            .map(|img| json!({
                "name": img.name,
                "entry": img.path.to_string_lossy(),
                "size": 0,
                "path": null,
                "source": img.path.to_string_lossy(),
                "raw": is_raw_name(&img.name),
            }))
            .collect(),
    )
}

pub(crate) fn with_metadata(mut value: Value, metadata: &Option<Metadata>) -> Value {
    if let Some(meta) = metadata {
        value["metadata"] = json!(meta);
    }
    value
}

/// Meta-info wrapper case (v2.7.6, nested-archive form v2.7.7):
/// the book itself — one wrapper folder holding the pages, chapter
/// subfolders, or nested archive(s) — plus only a few small info
/// files beside it at the root (release notes / 작품 정보 / info).
/// Those files are information about the book, not chapters, so a
/// single nested archive opens straight as the book (several keep
/// the chapter list) and the info content rides along as
/// `infoTexts` for the reader's 더보기 "정보". A large info file,
/// many of them, one inside a folder, or any non-info text book
/// (EPUB/DOCX/HWPX, a real TXT novel) keeps the chapter list —
/// that shape reads as a real mixed archive.
pub(crate) const META_TXT_MAX_COUNT: usize = 3;
pub(crate) const META_TXT_MAX_EACH_BYTES: u64 = 64 * 1024;
pub(crate) const META_TXT_MAX_TOTAL_BYTES: u64 = 128 * 1024;

/// Root-level file names that read as book information rather than
/// content: plain-text extensions, plus the extensionless names
/// release packs actually use ("info", "readme").
pub(crate) fn is_meta_info_name(norm: &str) -> bool {
    if norm.contains('/') {
        return false;
    }
    if matches!(ext_of(norm).as_str(), ".txt" | ".nfo" | ".md") {
        return true;
    }
    matches!(
        norm.to_lowercase().as_str(),
        "info" | "readme" | "정보" | "작품정보"
    )
}

/// Stricter name test for flat image books: only files actually
/// named as information are absorbed; a generic 설명.txt beside
/// flat images stays a text chapter.
pub(crate) fn is_info_named(norm: &str) -> bool {
    if norm.contains('/') {
        return false;
    }
    let lower = norm.to_lowercase();
    let stem = lower.rsplit_once('.').map(|(s, _)| s).unwrap_or(&lower);
    matches!(stem, "info" | "readme" | "정보" | "작품정보")
        || matches!(ext_of(norm).as_str(), ".nfo" | ".md")
}

/// The root info files of an archive, when every text book in it
/// is one of them and they stay within the meta caps. Empty when
/// the shape does not qualify (caller decides whether the book
/// shape — wrapper/chapters/nested — qualifies at all).
pub(crate) fn meta_info_entries(
    contents: &ArchiveContents,
    texts: &[ContentEntry],
) -> Vec<ContentEntry> {
    let mut candidates: Vec<ContentEntry> = contents
        .entries
        .iter()
        .filter(|e| !e.is_symlink && is_meta_info_name(&entry_norm(&e.name)))
        .cloned()
        .collect();
    if candidates.is_empty() || candidates.len() > META_TXT_MAX_COUNT {
        return Vec::new();
    }
    // Any text book that is not a root info file (EPUB/DOCX/HWPX,
    // a txt inside a folder) is real content: keep the list.
    if texts
        .iter()
        .any(|t| !candidates.iter().any(|c| c.name == t.name))
    {
        return Vec::new();
    }
    let total: u64 = candidates
        .iter()
        .fold(0u64, |acc, e| acc.saturating_add(e.size));
    if total > META_TXT_MAX_TOTAL_BYTES
        || candidates.iter().any(|e| e.size > META_TXT_MAX_EACH_BYTES)
    {
        return Vec::new();
    }
    candidates.sort_by(|a, b| {
        natural_path_compare(&entry_norm(&a.name), &entry_norm(&b.name))
    });
    candidates
}

/// Read the meta txt files (bounded, decoded like TXT books) for
/// the reader info dialog. Unreadable ones are skipped, never
/// blocking the book itself.
pub(crate) fn info_texts_json(
    archive: &Path,
    contents: &ArchiveContents,
    entries: &[ContentEntry],
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Value {
    let mut out = Vec::new();
    for entry in entries {
        let Ok(bytes) = extract_entry_bytes(archive, &entry.name, contents, cancelled)
        else {
            continue;
        };
        if bytes.len() as u64 > META_TXT_MAX_EACH_BYTES {
            continue;
        }
        let text = decode_text_bytes(&bytes);
        let text: String = text.trim().chars().take(20_000).collect();
        if text.is_empty() {
            continue;
        }
        let name = entry_norm(&entry.name)
            .rsplit('/')
            .next()
            .unwrap_or(&entry.name)
            .to_string();
        out.push(json!({ "name": name, "text": text }));
    }
    Value::Array(out)
}

pub(crate) fn with_info_texts(mut value: Value, info_texts: &Value) -> Value {
    if info_texts.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        value["infoTexts"] = info_texts.clone();
    }
    value
}

/// Merge outer-package info texts into a result that may already
/// carry its own (inner wrapper meta): outer first, inner after,
/// exact duplicates dropped.
pub(crate) fn merge_info_texts(mut value: Value, outer: &Value) -> Value {
    let Some(outer) = outer.as_array().filter(|a| !a.is_empty()) else {
        return value;
    };
    let mut merged: Vec<Value> = outer.clone();
    if let Some(inner) = value["infoTexts"].as_array() {
        for info in inner {
            if !merged.contains(info) {
                merged.push(info.clone());
            }
        }
    }
    value["infoTexts"] = Value::Array(merged);
    value
}

/// Info files riding beside a nested archive in each ancestor
/// package (outer zip: info.txt + inner.zip). Opening the inner
/// chapter directly — picked from the chapter list, or the single
/// nested archive opened through — must not lose the outer info,
/// so each ancestor level whose only content is nested
/// archive(s) + root info files contributes its info texts.
/// Best-effort: an unreadable ancestor just contributes nothing.
pub(crate) fn ancestor_info_texts(
    outer: &Path,
    chain: &[String],
    cache_root: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for level in 0..chain.len() {
        let archive = if level == 0 {
            first_part_path(outer)
        } else {
            match materialize_nested(
                outer,
                &chain[..level],
                cache_root,
                cancelled,
                false,
                MAX_NESTED_BYTES,
            ) {
                Ok(path) => path,
                Err(_) => break,
            }
        };
        let Ok(contents) = list_contents(&archive, cancelled) else {
            break;
        };
        // Same shape gate as the direct open: nested archive(s)
        // only, no direct pages, no unsupported books beside them.
        if !contents.images().is_empty()
            || contents.nested_archives().is_empty()
            || !contents.unsupported_books().is_empty()
        {
            continue;
        }
        let meta = meta_info_entries(&contents, &contents.text_books());
        if meta.is_empty() {
            continue;
        }
        if let Some(infos) =
            info_texts_json(&archive, &contents, &meta, cancelled).as_array()
        {
            for info in infos {
                if !out.contains(info) {
                    out.push(info.clone());
                }
            }
        }
    }
    Value::Array(out)
}

/// Open a book item -> { item, pages, streaming?, metadata? } or
/// { item, chapters, streaming, metadata? } for chaptered/nested books.
/// Archives are NOT extracted here: only the entry listing is read, and
/// each page carries {name, entry, size, path: null}. The frontend asks
/// for pages via get_pages as they are needed, so a multi-GB archive
/// opens immediately. Folder books keep direct file paths.
pub fn open_book(
    item: &Item,
    cache_root: &Path,
    on_progress: &dyn Fn(u32),
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Value, String> {
    // IPC boundary: kind and extension must agree. A crafted item
    // must not get an arbitrary file read as text (kind=text on a
    // .zip/.exe path), an EPUB opened as a comic archive, or a
    // file treated as a folder book. Signature-detected archives
    // with foreign extensions stay allowed (archive kind, non-text
    // extension); text kinds are extension-exact.
    match item.kind.as_str() {
        "text" => {
            let chain = split_chain(item.nested_entry.as_deref().unwrap_or(""));
            if let Some(last) = chain.last() {
                // Text book inside an archive: the entry name is
                // the format authority, the outer path the archive.
                if !is_nested_text_name(last) {
                    return Err("지원하지 않는 파일 형식이야.".to_string());
                }
                let base = entry_norm(last)
                    .rsplit('/')
                    .next()
                    .unwrap_or(last)
                    .to_string();
                let materialized = materialize_nested(
                    Path::new(&item.path),
                    &chain,
                    cache_root,
                    cancelled,
                    false,
                    MAX_TEXT_FILE_BYTES,
                )?;
                return open_text_book_file(
                    item,
                    &materialized,
                    &ext_of(&base),
                    cancelled,
                );
            }
            let path_ext = ext_of(&item.path);
            if !is_text_book_name(&item.path)
                || (!item.file_name.is_empty() && ext_of(&item.file_name) != path_ext)
            {
                return Err("지원하지 않는 파일 형식이야.".to_string());
            }
            return open_text_book(item, cancelled);
        }
        "archive" | "archive-chapter" | "nested-archive" => {
            if is_text_book_name(&item.path) {
                return Err("지원하지 않는 파일 형식이야.".to_string());
            }
            if item.kind == "nested-archive" {
                let chain = split_chain(item.nested_entry.as_deref().unwrap_or(""));
                if chain.is_empty()
                    || !chain.last().map(|n| is_nested_archive_name(n)).unwrap_or(false)
                {
                    return Err("지원하지 않는 파일 형식이야.".to_string());
                }
            }
            return open_archive_item(item, cache_root, on_progress, cancelled);
        }
        "photo" => {
            if !is_raw_name(&item.path) {
                return Err("지원하지 않는 파일 형식이야.".to_string());
            }
            return open_photo_book(item, cache_root, cancelled);
        }
        "pdf" => {
            if !is_pdf_name(&item.path) {
                return Err("지원하지 않는 파일 형식이야.".to_string());
            }
            return open_pdf_book(item, cache_root);
        }
        "unsupported" => {
            return Err("지원하지 않는 파일 형식이야.".to_string());
        }
        "folder" | "container" => {
            if !fs::metadata(fs_path(Path::new(&item.path)))
                .map(|m| m.is_dir())
                .unwrap_or(false)
            {
                return Err("경로를 찾지 못했어.".to_string());
            }
        }
        _ => return Err("지원하지 않는 파일 형식이야.".to_string()),
    }
    let images = collect_images_cancellable(Path::new(&item.path), !item.self_images, cancelled);
    if cancelled() {
        return Err("취소됨".to_string());
    }
    if images.is_empty() {
        // A folder always opens as a list, whatever it holds:
        // classification is a display hint, not an access gate.
        // Children (books, text, unsupported-with-reason, nested
        // folders) come back as the chapter list; a truly empty
        // folder is an empty list, not an error.
        let children = scan_folder(Path::new(&item.path));
        return Ok(json!({
            "item": item,
            "chapters": children,
            "streaming": false,
            "totalBytes": 0,
        }));
    }
    let metadata = folder_metadata(Path::new(&item.path));
    let mut out_item = item.clone();
    if metadata.is_some() {
        out_item.metadata = metadata.clone();
    }
    // A folder of photos opened as a book (clicked from its
    // parent) is still a photo book: rating bar, RAW preview
    // state and the develop entry point must show, exactly as
    // when a single RAW is opened from the library list. A
    // JPEG-only folder counts too (v2.8.5): camera JPEG shoots
    // have no RAW to trigger culling mode, and the rating bar
    // was missing for exactly those folders.
    let has_raw = images.iter().any(|img| is_raw_name(&img.name));
    let camera_only = !images.is_empty() && images.iter().all(|img| {
        is_camera_pair_image_name(&img.name)
    });
    let photo_book = has_raw || camera_only;
    // Photo folders stream (see pages_json_streaming): a camera
    // card folder must open from its directory listing alone.
    let (pages, streaming) = if photo_book {
        (pages_json_streaming(images), true)
    } else {
        (pages_json(images, cache_root, cancelled), false)
    };
    Ok(with_metadata(
        json!({
            "item": out_item,
            "pages": pages,
            "streaming": streaming,
            "photoBook": photo_book,
            "rawPluginInstalled": plugin_available("raw"),
        }),
        &metadata,
    ))
}

/// Photo book: every photo/image in the same folder as pages
/// (RAW+JPEG pairs collapsed), streaming so previews/develops
/// materialize on demand through get_pages. startPage points at
/// the clicked photo. `photoBook` tells the frontend culling
/// keys and the plugin notice apply.
pub(crate) fn open_photo_book(
    item: &Item,
    cache_root: &Path,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Value, String> {
    let _ = cache_root;
    let path = Path::new(&item.path);
    let parent = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let images = collect_images_cancellable(&parent, false, cancelled);
    if cancelled() {
        return Err("취소됨".to_string());
    }
    let start_page = images.iter().position(|i| i.path == path).unwrap_or(0);
    if images.is_empty() {
        return Err("RAW 미리보기를 찾지 못했어.".to_string());
    }
    let pages: Vec<Value> = images
        .iter()
        .map(|img| {
            json!({
                "name": img.name,
                "entry": img.path.to_string_lossy(),
                // No per-page stat: a full card folder would pay
                // thousands of metadata reads just to open.
                "size": 0,
                "path": null,
                "source": img.path.to_string_lossy(),
                "raw": is_raw_name(&img.name),
            })
        })
        .collect();
    Ok(json!({
        "item": item,
        "pages": pages,
        "streaming": true,
        "photoBook": true,
        "startPage": start_page,
        "rawPluginInstalled": plugin_available("raw"),
    }))
}

/// PDF book through the PDF plugin; without it the frontend
/// shows the install notice bar (error token PLUGIN_PDF_MISSING).
pub(crate) fn open_pdf_book(item: &Item, cache_root: &Path) -> Result<Value, String> {
    let _ = cache_root;
    if !plugin_available("pdf") {
        return Err("PLUGIN_PDF_MISSING".to_string());
    }
    let count = plugin_page_count("pdf", Path::new(&item.path))
        .map_err(|code| {
            // Load-side failures (missing/hash/api/dependency)
            // route to the plugin notice bar, which shows the
            // broken state and the reinstall path.
            if code.starts_with("plugin_") && code != "plugin_render_failed" {
                "PLUGIN_PDF_MISSING".to_string()
            } else {
                "PDF를 열지 못했어.".to_string()
            }
        })?;
    let pages: Vec<Value> = (0..count)
        .map(|i| {
            json!({
                "name": format!("{}.jpg", i + 1),
                "entry": format!("pdf:{i}"),
                "size": 0,
                "path": null,
                "source": item.path,
                "raw": false,
            })
        })
        .collect();
    Ok(json!({
        "item": item,
        "pages": pages,
        "streaming": true,
        "pdfBook": true,
    }))
}

pub(crate) fn open_archive_item(
    item: &Item,
    cache_root: &Path,
    on_progress: &dyn Fn(u32),
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Value, String> {
    on_progress(10); // listing phase; UI shows "목록 조회 중"
    let chain = split_chain(item.nested_entry.as_deref().unwrap_or(""));
    let effective = if chain.is_empty() {
        first_part_path(Path::new(&item.path))
    } else {
        materialize_nested(
            Path::new(&item.path),
            &chain,
            cache_root,
            cancelled,
            false,
            MAX_NESTED_BYTES,
        )?
    };
    let contents = list_contents(&effective, cancelled)?;
    check_password_available(&effective, &contents)?;
    if cancelled() {
        return Err("취소됨".to_string());
    }
    let images = contents.images();
    if images.len() > MAX_ARCHIVE_PAGES {
        return Err(format!(
            "이미지가 너무 많아({}장). 안전을 위해 열지 않았어.",
            images.len()
        ));
    }
    let nested = if chain.len() < MAX_NESTED_DEPTH {
        contents.nested_archives()
    } else {
        Vec::new()
    };
    // Text books inside the archive are chapters too (a final
    // text entry may sit one level deeper than a nested archive).
    let mut texts = if chain.len() <= MAX_NESTED_DEPTH {
        contents.text_books()
    } else {
        Vec::new()
    };
    let unsupported = contents.unsupported_books();
    let text_child = |entry: &ContentEntry| -> Item {
        let base = entry_norm(&entry.name)
            .rsplit('/')
            .next()
            .unwrap_or(&entry.name)
            .to_string();
        let name = archive_stem(&base);
        let (tags, title) = parse_name_tags(&name);
        let mut child_chain = chain.clone();
        child_chain.push(entry.name.clone());
        let child_chain = join_chain(&child_chain);
        Item {
            id: format!("{}#{child_chain}", item.path),
            name,
            file_name: base.clone(),
            path: item.path.clone(),
            kind: "text".to_string(),
            ext: ext_of(&base),
            size: Some(entry.size),
            mtime: item.mtime,
            self_images: false,
            tags,
            title,
            entry_prefix: None,
            page_count: None,
            nested_entry: Some(child_chain),
            metadata: None,
            rating: 0,
            flag: String::new(),
            paired_jpeg: false,
        }
    };
    let metadata = archive_metadata(&effective, &contents, cancelled);
    let mut out_item = item.clone();
    if metadata.is_some() {
        out_item.metadata = metadata.clone();
    }
    on_progress(100);
    let total_image_bytes: u64 = images
        .iter()
        .fold(0u64, |acc, e| acc.saturating_add(e.size));
    let names: Vec<String> = images.iter().map(|e| entry_norm(&e.name)).collect();
    let structure = analyze_archive_structure(&names);
    // Book + only small root info files: the info files are book
    // information, not chapters (see meta_info_entries). Shapes:
    // wrapper folder / chapter subfolders holding the pages, or
    // nested archive(s) with no direct pages (info + inner.zip).
    // Flat images + root info files qualify too: meta_info_entries
    // already requires every text book to be a small root info file,
    // so a real novel beside the images keeps the chapter list.
    let meta_shape = !images.is_empty()
        || (images.is_empty() && !nested.is_empty());
    let flat_images = !images.is_empty()
        && structure.strip_prefix.is_empty() && structure.chapters.is_empty();
    let meta_entries = if meta_shape && unsupported.is_empty() {
        let entries = meta_info_entries(&contents, &texts);
        if flat_images
            && !entries.iter().all(|e| is_info_named(&entry_norm(&e.name)))
        {
            Vec::new()
        } else {
            entries
        }
    } else {
        Vec::new()
    };
    let mut info_texts = if meta_entries.is_empty() {
        Value::Array(Vec::new())
    } else {
        info_texts_json(&effective, &contents, &meta_entries, cancelled)
    };
    if !meta_entries.is_empty() {
        texts.retain(|t| !meta_entries.iter().any(|m| m.name == t.name));
    }
    // Opened as a nested chapter: info files beside this archive
    // in ancestor packages still belong to the book.
    if !chain.is_empty() {
        let ancestor = ancestor_info_texts(
            Path::new(&item.path),
            &chain,
            cache_root,
            cancelled,
        );
        if let Some(outer) = ancestor.as_array().filter(|a| !a.is_empty()) {
            let mut merged = outer.clone();
            if let Some(own) = info_texts.as_array() {
                for info in own {
                    if !merged.contains(info) {
                        merged.push(info.clone());
                    }
                }
            }
            info_texts = Value::Array(merged);
        }
    }

    let pages_for = |prefix: &str| -> Vec<Value> {
        images
            .iter()
            .filter(|e| prefix.is_empty() || entry_norm(&e.name).starts_with(prefix))
            .map(|e| {
                // Display name without wrapper/chapter prefix; the entry
                // keeps the archive's original spelling for extraction.
                let norm = entry_norm(&e.name);
                let display = norm
                    .strip_prefix(prefix)
                    .unwrap_or(&norm)
                    .strip_prefix(&structure.strip_prefix)
                    .unwrap_or_else(|| norm.strip_prefix(prefix).unwrap_or(&norm))
                    .to_string();
                json!({
                    "name": display,
                    "entry": e.name,
                    "size": e.size,
                    "path": Value::Null,
                })
            })
            .collect()
    };

    // A selected chapter: pages under its prefix.
    if item.kind == "archive-chapter" {
        let prefix = item.entry_prefix.clone().unwrap_or_default();
        let pages = pages_for(&prefix);
        if pages.is_empty() {
            return Ok(with_metadata(
                json!({
                    "item": out_item,
                    "chapters": [],
                    "streaming": true,
                    "totalBytes": 0,
                    "unsupportedReason": "no_readable_entries",
                }),
                &metadata,
            ));
        }
        return Ok(with_info_texts(with_metadata(
            json!({
                "item": out_item,
                "pages": pages,
                "streaming": true,
                "totalBytes": total_image_bytes,
            }),
            &metadata,
        ), &info_texts));
    }

    // Single nested archive and nothing else but root info files
    // (tar.gz's inner tar, a zip wrapping one cbz, info.txt +
    // inner.zip): open through it transparently. The returned
    // item carries nestedEntry so get_pages finds its way, and
    // the info files ride along for 더보기 "정보".
    if images.is_empty() && texts.is_empty() && unsupported.is_empty() && nested.len() == 1 {
        let mut inner_item = out_item.clone();
        let mut new_chain = chain.clone();
        new_chain.push(nested[0].name.clone());
        inner_item.kind = "nested-archive".to_string();
        inner_item.nested_entry = Some(join_chain(&new_chain));
        let mut result = open_archive_item(&inner_item, cache_root, on_progress, cancelled)?;
        if result.get("metadata").is_none() {
            if let Some(meta) = &metadata {
                result["metadata"] = json!(meta);
                result["item"]["metadata"] = json!(meta);
            }
        }
        return Ok(merge_info_texts(result, &info_texts));
    }

    // Single text book and nothing else (a ZIP wrapping one TXT /
    // EPUB / DOCX / HWPX): open it directly as a text book.
    if images.is_empty() && nested.is_empty() && unsupported.is_empty() && texts.len() == 1 {
        let child = text_child(&texts[0]);
        return open_book(&child, cache_root, on_progress, cancelled);
    }

    if images.is_empty() && nested.is_empty() && texts.is_empty() && unsupported.is_empty() {
        if !contents.nested_archives().is_empty() || !contents.text_books().is_empty() {
            // Too deep to open through, but the archive itself
            // still opens as a (reason-carrying) empty chapter
            // list instead of an error gate.
            return Ok(with_metadata(
                json!({
                    "item": out_item,
                    "chapters": [],
                    "streaming": true,
                    "totalBytes": 0,
                    "unsupportedReason": "nested_too_deep",
                }),
                &metadata,
            ));
        }
        return Ok(with_metadata(
            json!({
                "item": out_item,
                "chapters": [],
                "streaming": true,
                "totalBytes": 0,
                "unsupportedReason": "no_readable_entries",
            }),
            &metadata,
        ));
    }

    // Chapter subfolders, nested archives, and/or text books:
    // hand back a chapter list instead of flattened pages. Mixed
    // image+text archives therefore show the image chapter(s)
    // and each text book side by side; neither is dropped.
    if !structure.chapters.is_empty() || !nested.is_empty() || !texts.is_empty()
        || !unsupported.is_empty()
    {
        let mut children: Vec<Item> = Vec::new();
        let mut flat_image_chapter = false;
        if !structure.chapters.is_empty() {
            for (prefix, name, count) in &structure.chapters {
                let (tags, title) = parse_name_tags(name);
                children.push(Item {
                    id: format!("{}#{prefix}", item.path),
                    name: name.clone(),
                    file_name: name.clone(),
                    path: item.path.clone(),
                    kind: "archive-chapter".to_string(),
                    ext: item.ext.clone(),
                    size: item.size,
                    mtime: item.mtime,
                    self_images: false,
                    tags,
                    title,
                    entry_prefix: Some(prefix.clone()),
                    page_count: Some(*count),
                    nested_entry: item.nested_entry.clone(),
                    metadata: None,
                    rating: 0,
                    flag: String::new(),
                    paired_jpeg: false,
                });
            }
        } else if !images.is_empty() {
            flat_image_chapter = true;
            let name = format!("{} (이미지)", item.name);
            let (tags, title) = parse_name_tags(&name);
            children.push(Item {
                id: format!("{}#images", item.path),
                name: name.clone(),
                file_name: name,
                path: item.path.clone(),
                kind: "archive-chapter".to_string(),
                ext: item.ext.clone(),
                size: item.size,
                mtime: item.mtime,
                self_images: false,
                tags,
                title,
                entry_prefix: Some(structure.strip_prefix.clone()),
                page_count: Some(images.len()),
                nested_entry: item.nested_entry.clone(),
                metadata: None,
                rating: 0,
                flag: String::new(),
                paired_jpeg: false,
            });
        }
        for entry in &nested {
            let base = entry_norm(&entry.name)
                .rsplit('/')
                .next()
                .unwrap_or(&entry.name)
                .to_string();
            let name = archive_stem(&base);
            let (tags, title) = parse_name_tags(&name);
            let mut child_chain = chain.clone();
            child_chain.push(entry.name.clone());
            let child_chain = join_chain(&child_chain);
            children.push(Item {
                id: format!("{}#{child_chain}", item.path),
                name,
                file_name: base.clone(),
                path: item.path.clone(),
                kind: "nested-archive".to_string(),
                ext: archive_ext_of(&base).unwrap_or_default(),
                size: Some(entry.size),
                mtime: item.mtime,
                self_images: false,
                tags,
                title,
                entry_prefix: None,
                page_count: None,
                nested_entry: Some(child_chain),
                metadata: None,
                rating: 0,
                flag: String::new(),
                paired_jpeg: false,
            });
        }
        for entry in &texts {
            children.push(text_child(entry));
        }
        for entry in &unsupported {
            let mut child = text_child(entry);
            child.kind = "unsupported".to_string();
            children.push(child);
        }
        if flat_image_chapter {
            // Keep the direct-images chapter first; nested chapters
            // are already in natural order.
            let (head, tail) = children.split_at_mut(1);
            let _ = head;
            tail.sort_by(|a, b| title_sort_compare(&a.name, &b.name));
        } else {
            children.sort_by(|a, b| title_sort_compare(&a.name, &b.name));
        }
        let total_bytes = nested
            .iter()
            .chain(texts.iter())
            .chain(unsupported.iter())
            .fold(total_image_bytes, |acc, e| acc.saturating_add(e.size));
        return Ok(with_info_texts(with_metadata(
            json!({
                "item": out_item,
                "chapters": children,
                "streaming": true,
                "totalBytes": total_bytes,
            }),
            &metadata,
        ), &info_texts));
    }

    let pages = pages_for("");
    if pages.is_empty() {
        return Err("이미지를 찾지 못했어.".to_string());
    }
    let mut result = with_info_texts(with_metadata(
        json!({
            "item": out_item,
            "pages": pages,
            "streaming": true,
            "totalBytes": total_image_bytes,
        }),
        &metadata,
    ), &info_texts);
    // Convert suggestion only for LARGE streaming-unfriendly
    // single archives (non-ZIP container, RAR/7z solid paging,
    // >= 100MiB). Nested/chapter items never suggest: conversion
    // is refused for them (v2.8.5), so suggesting it would offer
    // an action that cannot run. Small archives page fine as-is;
    // conversion stays available in the 더보기 menu. A deflated
    // ZIP is random-access per entry, so it never suggests.
    const CONVERT_SUGGEST_MIN_BYTES: u64 = 100 * 1024 * 1024;
    let file_bytes = fs::metadata(fs_path(Path::new(&item.path)))
        .map(|m| m.len()).unwrap_or(0);
    let large = file_bytes.max(total_image_bytes)
        >= CONVERT_SUGGEST_MIN_BYTES;
    let reason = if !large || !chain.is_empty()
        || item.kind != "archive"
    {
        None
    } else if contents.zip.is_none() {
        Some("solid")
    } else { None };
    if let Some(reason) = reason {
        result["convertSuggestion"] = json!({ "reason": reason });
    }
    Ok(result)
}

/// Resolve any entry path into a library view or a reader view with
/// sibling books for the [ ] keys. Same shape as the Electron version.
/// Split volumes redirect to the first volume, and files whose
/// extension lies are recognized by archive signature.
pub fn resolve_target(
    target: &Path,
    cache_root: &Path,
    on_progress: &dyn Fn(u32),
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Value, String> {
    let md = fs::metadata(fs_path(target))
        .map_err(|_| "경로를 찾지 못했어.".to_string())?;

    if !md.is_dir() {
        // A middle split volume opens its set from the first volume.
        check_split_first(target)?;
        let target_owned = first_part_path(target);
        let target: &Path = &target_owned;
        let md = fs::metadata(fs_path(target)).unwrap_or(md);
        let parent = target.parent().unwrap_or(Path::new("")).to_path_buf();
        let name = target
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let is_archive = !is_raw_name(&name)
            && !is_pdf_name(&name)
            && (is_text_book_name(&name)
                || is_archive_name(&name)
                || split_part_info(&name).is_some()
                || sniff_file(target, 512).is_some());
        if is_archive {
            let siblings: Vec<Item> = scan_folder(&parent)
                .into_iter()
                .filter(|i| i.kind != "container" && i.kind != "unsupported")
                .collect();
            let index = siblings.iter().position(|i| Path::new(&i.path) == target);
            let item = match index {
                Some(i) => siblings[i].clone(),
                None => {
                    let entry = Entry {
                        name: name.clone(),
                        path: target.to_path_buf(),
                        is_dir: false,
                        is_symlink: false,
                        size: md.len(),
                        mtime: mtime_ms(&md),
                    };
                    match split_part_info(&name) {
                        Some(info) => split_item(&entry, &info, md.len()),
                        None => to_item(&entry, if is_text_book_name(&name) { "text" } else { "archive" }),
                    }
                }
            };
            let mut book = open_book(&item, cache_root, on_progress, cancelled)?;
            if book.get("chapters").is_some() {
                book["type"] = json!("archive-library");
                book["parentPath"] = json!(parent.to_string_lossy());
                book["siblings"] = json!(siblings);
                book["index"] = json!(index.unwrap_or(0));
                return Ok(book);
            }
            book["type"] = json!("book");
            book["siblings"] = json!(siblings);
            book["index"] = json!(index.unwrap_or(0));
            book["parentPath"] = json!(parent.to_string_lossy());
            return Ok(book);
        }
        if is_raw_name(&name) || is_pdf_name(&name) {
            let kind = if is_raw_name(&name) { "photo" } else { "pdf" };
            let siblings: Vec<Item> = scan_folder(&parent)
                .into_iter()
                .filter(|i| i.kind != "container" && i.kind != "unsupported")
                .collect();
            let index = siblings.iter().position(|i| Path::new(&i.path) == target);
            let item = match index {
                Some(i) => siblings[i].clone(),
                None => {
                    let entry = Entry {
                        name: name.clone(),
                        path: target.to_path_buf(),
                        is_dir: false,
                        is_symlink: false,
                        size: md.len(),
                        mtime: mtime_ms(&md),
                    };
                    to_item(&entry, kind)
                }
            };
            let mut book = open_book(&item, cache_root, on_progress, cancelled)?;
            book["type"] = json!("book");
            book["siblings"] = json!(siblings);
            book["index"] = json!(index.unwrap_or(0));
            book["parentPath"] = json!(parent.to_string_lossy());
            return Ok(book);
        }
        if is_image_name(&name) {
            let images = collect_images(&parent, false);
            let start_page = images
                .iter()
                .position(|i| i.path == target)
                .unwrap_or(0);
            let base = parent
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let metadata = folder_metadata(&parent);
            let (tags, title) = parse_name_tags(&base);
            let item = Item {
                id: parent.to_string_lossy().into_owned(),
                name: base.clone(),
                file_name: base.clone(),
                path: parent.to_string_lossy().into_owned(),
                kind: "folder".to_string(),
                ext: String::new(),
                size: None,
                mtime: mtime_ms(&md),
                self_images: true,
                tags,
                title,
                entry_prefix: None,
                page_count: None,
                nested_entry: None,
                metadata: metadata.clone(),
                rating: 0,
                flag: String::new(),
                paired_jpeg: false,
            };
            // An image opened directly is a photo book too
            // (v2.8.5): rating bar/EXIF over the folder's images,
            // starting at the clicked one.
            return Ok(with_metadata(
                json!({
                    "type": "book",
                    "item": item,
                    "pages": pages_json_streaming(images),
                    "streaming": true,
                    "siblings": [item],
                    "index": 0,
                    "parentPath": parent.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                    "startPage": start_page,
                    "photoBook": true,
                    "rawPluginInstalled": plugin_available("raw"),
                }),
                &metadata,
            ));
        }
        // Unsupported file: open its folder as a list (the item
        // shows there with its reason) instead of refusing.
        return Ok(json!({
            "type": "library",
            "path": parent.to_string_lossy(),
            "items": [],
            "streaming": true,
        }));
    }

    if analyze_folder_shallow(target) == FolderKind::Book {
        let parent = target.parent().unwrap_or(Path::new("")).to_path_buf();
        let siblings: Vec<Item> = scan_folder(&parent)
            .into_iter()
            .filter(|i| i.kind != "container" && i.kind != "unsupported")
            .collect();
        let index = siblings.iter().position(|i| Path::new(&i.path) == target);
        let item = match index {
            Some(i) => siblings[i].clone(),
            None => {
                let base = target
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (tags, title) = parse_name_tags(&base);
                Item {
                    id: target.to_string_lossy().into_owned(),
                    name: base.clone(),
                    file_name: base.clone(),
                    path: target.to_string_lossy().into_owned(),
                    kind: "folder".to_string(),
                    ext: String::new(),
                    size: None,
                    mtime: mtime_ms(&md),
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
        };
        // Classification said Book; if opening as a book still
        // fails (images vanished/unreadable), fall back to the
        // folder list rather than refusing the folder outright.
        // Cancellation is the one failure that stays an error.
        match open_book(&item, cache_root, on_progress, cancelled) {
            Ok(mut book) if book.get("chapters").is_none() => {
                book["type"] = json!("book");
                book["siblings"] = json!(siblings);
                book["index"] = json!(index.unwrap_or(0));
                book["parentPath"] = json!(parent.to_string_lossy());
                return Ok(book);
            }
            Ok(_) => {}
            Err(e) if e.contains("취소") => return Err(e),
            Err(_) => {}
        }
    }
    // Library items stream in via scan_folder_stream; return the path only
    // so a huge folder never blocks on a full scan here.
    Ok(json!({
        "type": "library",
        "path": target.to_string_lossy(),
        "items": [],
        "streaming": true,
    }))
}
