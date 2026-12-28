//! ComicInfo metadata, covers, thumbnails, legacy thumb migration.

use super::*;

pub(crate) fn decode_xml_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // Honor an XML encoding declaration (e.g. encoding="euc-kr").
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
    if let Some(at) = head.find("encoding") {
        let tail = &head[at..];
        if let Some(q) = tail.find(['"', '\'']) {
            let label = &tail[q + 1..];
            if let Some(end) = label.find(['"', '\'']) {
                if let Some(enc) = encoding_rs::Encoding::for_label(label[..end].as_bytes()) {
                    return enc.decode(bytes).0.into_owned();
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// ComicInfo.xml metadata from an archive, when present and readable.
pub(crate) fn archive_metadata(
    archive: &Path,
    contents: &ArchiveContents,
    cancelled: &dyn Fn() -> bool,
) -> Option<Metadata> {
    let entry = contents.comic_info()?;
    if entry.size > 1_000_000 {
        return None;
    }
    let bytes = extract_entry_bytes(archive, &entry.name, contents, cancelled).ok()?;
    parse_comic_info(&decode_xml_text(&bytes)).map(Metadata::from)
}

/// ComicInfo.xml metadata from a folder book (direct child only).
pub(crate) fn folder_metadata(dir: &Path) -> Option<Metadata> {
    // Streamed with early exit: ComicInfo.xml is usually found in
    // the first entries; never enumerate a huge folder for it.
    let mut found = None;
    for_each_dir_entry_capped(dir, 20_000, &|| false, &mut |name, path, _e| {
        if name.eq_ignore_ascii_case("comicinfo.xml") {
            // Size checked from metadata before any read.
            found = read_file_limited(&path, 1_000_000)
                .and_then(|bytes| parse_comic_info(&decode_xml_text(&bytes)))
                .map(Metadata::from);
            return false;
        }
        true
    });
    found
}

/// Extract one image of an archive for use as a cover (the first
/// by default; later candidates are the fallback when the first
/// page cannot produce a thumbnail). Listing + one entry; never
/// touches the rest of the archive. Archives whose pages live in
/// a nested archive materialize the first nested chapter
/// (size-capped) and take its cover.
pub(crate) fn archive_cover(
    archive: &Path,
    cache_root: &Path,
    cancelled: &dyn Fn() -> bool,
    entry_prefix: Option<&str>,
) -> Option<PathBuf> {
    archive_cover_candidate(archive, cache_root, cancelled, entry_prefix, 0)
}

pub(crate) fn archive_cover_candidate(
    archive: &Path,
    cache_root: &Path,
    cancelled: &dyn Fn() -> bool,
    entry_prefix: Option<&str>,
    candidate: usize,
) -> Option<PathBuf> {
    let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
    archive_cover_inner(archive, cache_root, cancelled, entry_prefix, 0, candidate)
}

pub(crate) fn archive_cover_inner(
    archive: &Path,
    cache_root: &Path,
    cancelled: &dyn Fn() -> bool,
    entry_prefix: Option<&str>,
    depth: usize,
    candidate: usize,
) -> Option<PathBuf> {
    let archive = first_part_path(archive);
    let base_key = format!(
        "{}-{}",
        cache_key(&archive),
        fnv1a_hex(entry_prefix.unwrap_or(""))
    );
    let key = if candidate == 0 {
        base_key
    } else {
        format!("{base_key}-c{candidate}")
    };
    let lock = key_lock(&format!("cover:{key}"));
    let _guard = lock.lock_cancellable(cancelled)?;
    let dest = cache_root.join("covers").join(&key);
    let contents = list_contents(&archive, cancelled).ok()?;
    let images = contents.images();
    let first = images
        .iter()
        .filter(|e| entry_prefix.map(|p| entry_norm(&e.name).starts_with(p)).unwrap_or(true))
        .nth(candidate);
    let Some(first) = first else {
        // No direct pages: the cover lives in the first nested archive.
        if candidate > 0 || entry_prefix.is_some() || depth >= MAX_NESTED_DEPTH {
            return None;
        }
        let nested = contents.nested_archives().into_iter().next()?;
        if nested.size > MAX_NESTED_COVER_BYTES {
            return None;
        }
        let inner = materialize_nested(
            &archive,
            std::slice::from_ref(&nested.name),
            cache_root,
            cancelled,
            true,
            MAX_NESTED_COVER_BYTES,
        )
        .ok()?;
        return archive_cover_inner(&inner, cache_root, cancelled, None, depth + 1, 0);
    };
    if first.size > MAX_SINGLE_PAGE_BYTES {
        return None;
    }
    // Reuse an earlier extraction only when it is byte-complete:
    // a cover extraction cancelled mid-write (book opened, library
    // left) used to leave a truncated file here that every later
    // visit — thumbnail regeneration included — reused unverified,
    // so the cell stayed blank forever. Truncated WebP was the
    // visible case: valid RIFF magic, undecodable frame.
    if let Some(existing) = collect_images(&dest, true).into_iter().next() {
        if contained_file(&dest, &existing.path)
            && fs::metadata(fs_path(&existing.path))
                .map(|m| m.len() == first.size)
                .unwrap_or(false)
        {
            return Some(existing.path);
        }
    }
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest).ok()?;
    if extract_entries(
        &archive,
        &dest,
        std::slice::from_ref(&first.name),
        Some(&contents),
        &|_| {},
        cancelled,
        true,
    )
    .is_err()
    {
        // Never leave a partial extraction behind to be reused.
        let _ = fs::remove_dir_all(&dest);
        return None;
    }
    let extracted = collect_images(&dest, true)
        .into_iter()
        .find(|i| {
            contained_file(&dest, &i.path)
                && fs::metadata(fs_path(&i.path))
                    .map(|m| m.len() == first.size)
                    .unwrap_or(false)
        })
        .map(|i| i.path);
    let Some(extracted) = extracted else {
        let _ = fs::remove_dir_all(&dest);
        return None;
    };
    // Neutral cache name: the entry filename does not need to persist
    // on disk (privacy-first).
    let neutral = dest.join(format!("cover{}", ext_of(&first.name)));
    if extracted != neutral {
        let _ = fs::remove_file(fs_path(&neutral));
        if fs::rename(fs_path(&extracted), fs_path(&neutral)).is_ok() {
            return Some(neutral);
        }
    }
    Some(extracted)
}

/// Cover thumbnails are generated at 480x640 (v1.6.0: 720px made
/// first-fill noticeably slow and slightly soft is acceptable).
/// A 160px preview is generated first so cells fill fast, then the
/// 480px version replaces it in the background. Existing 720px rows
/// are reused as the full version — lowering the target must not
/// force a mass regeneration.
pub(crate) const COVER_THUMB_W: u32 = 480;
pub(crate) const COVER_THUMB_H: u32 = 640;
pub(crate) const COVER_PREVIEW_W: u32 = 160;
pub(crate) const COVER_PREVIEW_H: u32 = 213;

fn encode_jpeg_rgb(img: &image::RgbImage) -> Option<Vec<u8>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Jpeg).ok()?;
    Some(buf.into_inner())
}

fn thumb_jpeg_from(img: &image::DynamicImage, max_w: u32, max_h: u32) -> Option<Vec<u8>> {
    // thumbnail() upscales small images to the bounds; never store
    // more pixels than the original has (display CSS upscales).
    // JPEG has no alpha: flatten first so RGBA sources (alpha
    // WebP/PNG) never fail the encode.
    let thumb = img
        .thumbnail(max_w.min(img.width()), max_h.min(img.height()))
        .to_rgb8();
    encode_jpeg_rgb(&thumb)
}

/// MIME for bytes the webview can display as an <img>, sniffed from
/// magic bytes. None for anything else (JXL/TIFF originals, empty
/// or truncated files, non-images): storing those as a thumbnail
/// row poisoned the cache — the row was reused forever and the
/// cell stayed blank while the book itself opened fine.
pub(crate) fn sniff_displayable_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 16 {
        return None;
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if &bytes[4..8] == b"ftyp"
        && matches!(&bytes[8..12], b"avif" | b"avis")
    {
        Some("image/avif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

/// Container-completeness check: magic bytes alone accepted a
/// truncated extraction (valid RIFF header, half a VP8 frame) as
/// a "full" thumbnail row, and the blank cell then survived every
/// regeneration. Each format's own end marker / declared size
/// must agree with the actual length. Trailing zero padding is
/// tolerated (some encoders pad); anything else after the end
/// marker is not.
pub(crate) fn complete_image_bytes(bytes: &[u8]) -> bool {
    let Some(mime) = sniff_displayable_mime(bytes) else {
        return false;
    };
    let trimmed = match bytes.iter().rposition(|b| *b != 0) {
        Some(at) => &bytes[..=at],
        None => return false,
    };
    match mime {
        "image/jpeg" => trimmed.ends_with(&[0xFF, 0xD9]),
        "image/png" => trimmed.ends_with(b"IEND\xaeB`\x82"),
        "image/webp" => {
            let declared =
                u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8;
            declared <= bytes.len()
        }
        "image/gif" => trimmed.ends_with(&[0x3B]),
        "image/bmp" => {
            let declared =
                u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
            declared == 0 || declared <= bytes.len()
        }
        // AVIF box walking is not worth it here; the decoder /
        // webview verdict stands.
        _ => true,
    }
}

/// A cached thumbnail row is reusable only when its bytes are a
/// complete displayable image. Rows written by older builds
/// (empty file, JXL/TIFF original under a jpeg MIME guess,
/// truncated extraction) fail this and are deleted +
/// regenerated instead of blanking the cell forever.
pub(crate) fn valid_thumb_bytes(bytes: &[u8]) -> bool {
    complete_image_bytes(bytes)
}

/// data: URL for thumbnail bytes, MIME sniffed from magic bytes so
/// stored originals (avif/webp covers the decoder cannot read) also
/// display. The frontend passes data: URLs through untouched and
/// does NOT convert filesystem paths, so a cover must never be
/// returned as a raw path.
pub(crate) fn thumb_data_url(bytes: &[u8]) -> String {
    use base64::Engine;
    let mime = sniff_displayable_mime(bytes).unwrap_or("image/jpeg");
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/* ---------------- thumbnail failure logging ----------------
   Privacy-first meta only: stage, error kind, sniffed format,
   whitelisted extension, dimensions, byte size. Never a filename
   or path. Deduped per signature for the session so a library
   full of failing covers cannot flood the log (rotation is the
   backstop). Lines go through core::emit_log; main's sanitize_log
   allow-list is the second gate. */

fn log_ext(path: &Path) -> &'static str {
    const KNOWN: &[&str] = &[
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif", ".jxl", ".bmp", ".jfif",
        ".hif", ".heic", ".heif",
        ".tif", ".tiff", ".zip", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".tar",
        ".cbt", ".tgz", ".txz", ".tbz2", ".tzst", ".epub", ".txt", ".docx", ".hwpx", ".pdf", ".cr2", ".cr3", ".nef", ".arw", ".dng", ".orf", ".rw2", ".pef", ".raf", ".srw", ".3fr", ".fff",
    ];
    let ext = ext_of(&path.to_string_lossy());
    KNOWN.iter().copied().find(|k| *k == ext).unwrap_or(".none")
}

pub(crate) fn log_thumb_failure(
    original: &Path,
    stage: &str,
    kind: &str,
    format: &str,
    width: u32,
    height: u32,
    fallback: &str,
) {
    let bytes = fs::metadata(fs_path(original)).map(|m| m.len()).unwrap_or(0);
    let line = format!(
        "thumb failed stage={stage} kind={kind} format={format} ext={} w={width} h={height} bytes={bytes} fallback={fallback}",
        log_ext(original)
    );
    static SEEN: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    let mut guard = seen.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() > 512 {
        guard.clear();
    }
    if guard.insert(line.clone()) {
        drop(guard);
        emit_log(&line);
    }
}

/// Stable DB key stem for an item's cover. Resolution suffixes hang
/// off the stem: :160 preview, :480 full (current), :720 full
/// (v1.3.3-v1.5.0, reused as-is), unsuffixed legacy 320px (reused
/// as a preview). No suffix change ever forces regeneration of a
/// row that is already good enough for its stage.
pub(crate) fn cover_key_stem(item: &Item) -> String {
    match item.kind.as_str() {
        "archive" | "archive-chapter" => {
            let archive = first_part_path(Path::new(&item.path));
            format!(
                "cover:{}-{}",
                cache_key(&archive),
                fnv1a_hex(item.entry_prefix.as_deref().unwrap_or(""))
            )
        }
        _ => format!(
            "cover:item:{}",
            fnv1a_hex(&format!(
                "{}|{}|{}|{}|{}|{}",
                item.kind,
                item.path,
                item.mtime,
                item.size.unwrap_or(0),
                item.entry_prefix.as_deref().unwrap_or(""),
                item.nested_entry.as_deref().unwrap_or("")
            ))
        ),
    }
}

/// Every DB thumbnail key an item's cover may live under (all
/// resolution suffixes + the unsuffixed legacy row). Capture these
/// BEFORE the underlying file is deleted: the archive stem embeds
/// the file's size/mtime, so after deletion the same item derives a
/// different stem and its rows would be orphaned.
pub(crate) fn cover_thumb_keys(item: &Item) -> Vec<String> {
    let stem = cover_key_stem(item);
    vec![
        format!("{stem}:160"),
        format!("{stem}:480"),
        format!("{stem}:720"),
        stem,
    ]
}

/// Delete previously captured cover thumbnail rows (see
/// cover_thumb_keys for why capture and deletion are separate).
pub(crate) fn delete_cover_thumb_keys(keys: &[String]) {
    for key in keys {
        crate::db::delete_thumb(key);
    }
}

/// Drop an item's extracted cover files (all candidate slots)
/// alongside its DB rows on manual regeneration. DB-only deletion
/// left a truncated extraction in cache/covers/ that regeneration
/// then reused, so "썸네일 다시 만들기" could never heal it.
pub(crate) fn delete_extracted_cover_dirs(item: &Item, cache_root: &Path) {
    let covers = cache_root.join("covers");
    match item.kind.as_str() {
        "archive" | "archive-chapter" => {
            let base = format!(
                "{}-{}",
                cache_key(&first_part_path(Path::new(&item.path))),
                fnv1a_hex(item.entry_prefix.as_deref().unwrap_or(""))
            );
            let _ = fs::remove_dir_all(covers.join(&base));
            for candidate in 1..4 {
                let _ = fs::remove_dir_all(covers.join(format!("{base}-c{candidate}")));
            }
        }
        "text" => {
            let _ = fs::remove_dir_all(
                covers.join(format!("text-{}", cache_key(Path::new(&item.path)))),
            );
        }
        "pdf" => {
            let _ = fs::remove_dir_all(
                covers.join(format!("pdf-{}", cache_key(Path::new(&item.path)))),
            );
        }
        "video" => {
            let _ = fs::remove_dir_all(
                covers.join(format!("video-{}", cache_key(Path::new(&item.path)))),
            );
        }
        _ => {}
    }
}

/// How thumbnail bytes were produced. Original means the decoder
/// could not read the image and the (displayable, size-capped)
/// original bytes are stored instead — callers store those once
/// under the full key, never duplicated under preview+full.
pub(crate) enum ThumbBytes {
    Downscaled(Vec<u8>),
    Original(Vec<u8>),
}

impl ThumbBytes {
    pub(crate) fn into_bytes(self) -> Vec<u8> {
        match self {
            ThumbBytes::Downscaled(b) | ThumbBytes::Original(b) => b,
        }
    }
}

/// Original bytes as a storable thumbnail, when displayable in the
/// webview and within the DB row ceiling. Size first: never read a
/// multi-GB original just to reject it. The cap matches
/// MAX_THUMB_BYTES: a 2-4MB undecodable original (e.g. an exotic
/// WebP variant) is still stored and displayed instead of leaving
/// the cell blank. Non-displayable originals (JXL/TIFF/empty) are
/// refused — caching them blanked the cell permanently.
fn original_thumb_bytes(original: &Path) -> Option<Vec<u8>> {
    let bytes = read_file_limited(original, crate::db::MAX_THUMB_BYTES)?;
    valid_thumb_bytes(&bytes).then_some(bytes)
}

fn fallback_token(original: &Path) -> &'static str {
    match fs::metadata(fs_path(original)) {
        Ok(md) if md.len() > crate::db::MAX_THUMB_BYTES => "too_large",
        Ok(_) => "not_displayable",
        Err(_) => "io",
    }
}

/// Decode one image for a background thumbnail: charged against
/// the shared pixel budget (see pages::acquire_thumb_decode_budget)
/// so concurrent high-resolution decodes cannot thrash slow
/// media. HEIF (.HIF/.heic) has no decoder here or in WebView2:
/// the Windows shell thumbnail provider renders it to JPEG
/// when the HEIF extensions are installed.
pub(crate) fn decode_for_thumbnail(
    original: &Path,
) -> Result<image::DynamicImage, DecodeFail> {
    if is_heif_name(&original.to_string_lossy()) {
        let _budget = acquire_thumb_decode_budget(24_000_000);
        return shell_thumbnail_jpeg_sized(original, 640)
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .ok_or(DecodeFail {
                stage: "decode",
                kind: "unsupported",
                format: "heif",
                width: 0,
                height: 0,
            });
    }
    let pixels = probe_image_header(original)
        .map(|(w, h, _)| (w as u64) * (h as u64))
        .unwrap_or(64_000_000);
    let _budget = acquire_thumb_decode_budget(pixels);
    decode_image_file_detailed(original)
}

/// Thumbnail bytes for an original image file: downscaled JPEG when
/// decodable, else the original bytes when small enough to store.
/// Every downscale failure is meta-logged (see log_thumb_failure),
/// including when the original-bytes fallback saves the cell.
pub(crate) fn thumbnail_bytes_detailed(
    original: &Path,
    max_w: u32,
    max_h: u32,
) -> Option<ThumbBytes> {
    match decode_for_thumbnail(original) {
        Ok(img) => match thumb_jpeg_from(&img, max_w, max_h) {
            Some(bytes) => Some(ThumbBytes::Downscaled(bytes)),
            None => {
                let fallback = original_thumb_bytes(original);
                log_thumb_failure(
                    original,
                    "encode",
                    "encoding",
                    "unknown",
                    img.width(),
                    img.height(),
                    if fallback.is_some() { "original" } else { fallback_token(original) },
                );
                fallback.map(ThumbBytes::Original)
            }
        },
        Err(fail) => decode_fail_fallback(original, fail).map(ThumbBytes::Original),
    }
}

/// Log a decode failure (meta only) and return the original-bytes
/// fallback when one is storable.
fn decode_fail_fallback(original: &Path, fail: DecodeFail) -> Option<Vec<u8>> {
    let fallback = original_thumb_bytes(original);
    // Header dims may be missing when the decoder could not even be
    // constructed; probe once on this failure path.
    let (w, h, format) = if fail.width == 0 {
        probe_image_header(original)
            .map(|(w, h, f)| (w, h, f))
            .unwrap_or((0, 0, fail.format))
    } else {
        (fail.width, fail.height, fail.format)
    };
    log_thumb_failure(
        original,
        fail.stage,
        fail.kind,
        format,
        w,
        h,
        if fallback.is_some() { "original" } else { fallback_token(original) },
    );
    fallback
}

pub(crate) fn thumbnail_bytes_for(original: &Path, max_w: u32, max_h: u32) -> Option<Vec<u8>> {
    thumbnail_bytes_detailed(original, max_w, max_h).map(ThumbBytes::into_bytes)
}

/// Preview + full thumbnails from ONE decode. The two-stage flow
/// used to decode the cover twice (160px, then 480px); decode is
/// the dominant cost — measured 1600x2133: WebP decode ~440ms of a
/// ~455ms preview generation, JPEG ~44ms of ~62ms — so the second
/// decode roughly doubled cover-fill work. The preview is derived
/// from the 480px image (a few ms) and both rows are stored; the
/// full stage then hits the DB. Original = undecodable fallback
/// bytes (store under the full key only).
pub(crate) enum CoverThumbs {
    Both { preview: Vec<u8>, full: Vec<u8> },
    Original(Vec<u8>),
}

pub(crate) fn make_cover_thumbs(original: &Path) -> Option<CoverThumbs> {
    let img = match decode_for_thumbnail(original) {
        Ok(img) => img,
        Err(fail) => {
            return decode_fail_fallback(original, fail).map(CoverThumbs::Original);
        }
    };
    let full_img = img
        .thumbnail(
            COVER_THUMB_W.min(img.width()),
            COVER_THUMB_H.min(img.height()),
        )
        .to_rgb8();
    let Some(full) = encode_jpeg_rgb(&full_img) else {
        let fallback = original_thumb_bytes(original);
        log_thumb_failure(
            original,
            "encode",
            "encoding",
            "unknown",
            img.width(),
            img.height(),
            if fallback.is_some() { "original" } else { fallback_token(original) },
        );
        return fallback.map(CoverThumbs::Original);
    };
    let preview = thumb_jpeg_from(
        &image::DynamicImage::ImageRgb8(full_img),
        COVER_PREVIEW_W,
        COVER_PREVIEW_H,
    )
    .unwrap_or_else(|| full.clone());
    Some(CoverThumbs::Both { preview, full })
}

/// Last-resort display bytes when nothing could be stored: the
/// original itself as a data: URL (never a raw path — the frontend
/// assigns cover URLs to img.src verbatim). Capped well above the
/// DB row ceiling so a >4MB undecodable WebP still shows; beyond
/// the cap the cell stays blank and the failure is already logged.
pub(crate) const MAX_ORIGINAL_DATA_URL_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn original_data_url(original: &Path) -> Option<String> {
    let bytes = read_file_limited(original, MAX_ORIGINAL_DATA_URL_BYTES)?;
    valid_thumb_bytes(&bytes).then(|| thumb_data_url(&bytes))
}

/// First image under a folder in natural entry order, stopping
/// at the first hit (bounded walk, cancellable). RAW+companion
/// pairs resolve to the RAW, matching collect_images.
pub(crate) fn first_image_in_folder(
    dir: &Path,
    recursive: bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<PathBuf> {
    fn walk(
        dir: &Path,
        depth: usize,
        recursive: bool,
        cancelled: &dyn Fn() -> bool,
        budget: &mut usize,
    ) -> Option<PathBuf> {
        if *budget == 0 || cancelled() {
            return None;
        }
        let mut entries = read_entries_cancellable(dir, cancelled);
        entries.sort_by(|a, b| natural_compare(&a.name, &b.name));
        let raw_stems: std::collections::HashSet<String> = entries
            .iter()
            .filter(|e| !e.is_dir && is_raw_name(&e.name))
            .filter_map(|e| e.path.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .collect();
        for e in &entries {
            if *budget == 0 || cancelled() {
                return None;
            }
            *budget -= 1;
            if e.is_dir {
                if recursive && depth < 8 && !e.is_symlink {
                    if let Some(hit) = walk(&e.path, depth + 1, recursive, cancelled, budget) {
                        return Some(hit);
                    }
                }
            } else if is_raw_name(&e.name) {
                return Some(e.path.clone());
            } else if is_image_name(&e.name) {
                let paired = is_camera_pair_image_name(&e.name)
                    && e.path
                        .file_stem()
                        .map(|s| raw_stems.contains(&s.to_string_lossy().to_lowercase()))
                        .unwrap_or(false);
                if !paired {
                    return Some(e.path.clone());
                }
            }
        }
        None
    }
    let mut budget = 20_000usize;
    walk(dir, 0, recursive, cancelled, &mut budget)
}

pub(crate) fn cover_original(
    item: &Item,
    cache_root: &Path,
    depth: usize,
    cancelled: &dyn Fn() -> bool,
    candidate: usize,
) -> Option<String> {
    // Only archive-backed kinds have a next-page candidate; every
    // other kind has exactly one cover source.
    if candidate > 0
        && !matches!(
            item.kind.as_str(),
            "archive" | "archive-chapter" | "nested-archive" | "container"
        )
    {
        return None;
    }
    match item.kind.as_str() {
        "archive" => archive_cover_candidate(
            Path::new(&item.path),
            cache_root,
            cancelled,
            None,
            candidate,
        )
        .map(|p| p.to_string_lossy().into_owned()),
        "archive-chapter" => archive_cover_candidate(
            Path::new(&item.path),
            cache_root,
            cancelled,
            item.entry_prefix.as_deref(),
            candidate,
        )
        .map(|p| p.to_string_lossy().into_owned()),
        "nested-archive" => {
            let chain = split_chain(item.nested_entry.as_deref().unwrap_or(""));
            if chain.is_empty() {
                return None;
            }
            let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
            let inner = materialize_nested(
                Path::new(&item.path),
                &chain,
                cache_root,
                cancelled,
                true,
                MAX_NESTED_COVER_BYTES,
            )
            .ok()?;
            archive_cover_inner(&inner, cache_root, cancelled, None, chain.len(), candidate)
                .map(|p| p.to_string_lossy().into_owned())
        }
        "text" if item.nested_entry.is_none()
            && matches!(ext_of(&item.file_name).as_str(), ".epub" | ".docx" | ".hwpx") =>
        {
            // Embedded cover (EPUB image / DOCX thumbnail / HWPX
            // preview) -> extracted file for the normal thumbnail
            // pipeline (removed after storing, like archive covers).
            // A text book inside an archive has no direct cover:
            // item.path is the outer archive, not the book.
            let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
            let bytes = text_cover_bytes(
                Path::new(&item.path),
                &ext_of(&item.file_name),
                cancelled,
            )?;
            if !valid_thumb_bytes(&bytes) {
                return None;
            }
            let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
                "png"
            } else if bytes.starts_with(b"RIFF") {
                "webp"
            } else if bytes.starts_with(b"GIF") {
                "gif"
            } else {
                "jpg"
            };
            let dest_dir = cache_root
                .join("covers")
                .join(format!("text-{}", cache_key(Path::new(&item.path))));
            fs::create_dir_all(&dest_dir).ok()?;
            let dest = dest_dir.join(format!("cover.{ext}"));
            fs::write(&dest, &bytes).ok()?;
            Some(dest.to_string_lossy().into_owned())
        }
        "photo" => {
            // RAW cover = embedded preview (or paired JPEG when
            // the RAW carries none), through the thumb pipeline.
            let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
            match photo_page_jpeg(Path::new(&item.path), cache_root) {
                Some(path) => Some(path.to_string_lossy().into_owned()),
                None => paired_jpeg(Path::new(&item.path))
                    .map(|p| p.to_string_lossy().into_owned()),
            }
        }
        "pdf" => {
            if !plugin_available("pdf") {
                return None;
            }
            let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
            let bytes = plugin_render("pdf", Path::new(&item.path), 0).ok()?;
            let dest_dir = cache_root
                .join("covers")
                .join(format!("pdf-{}", cache_key(Path::new(&item.path))));
            fs::create_dir_all(&dest_dir).ok()?;
            let dest = dest_dir.join("cover.jpg");
            fs::write(&dest, &bytes).ok()?;
            Some(dest.to_string_lossy().into_owned())
        }
        "video" => {
            // Windows shell thumbnail first; None falls back to
            // the frontend play icon.
            let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
            let bytes = shell_thumbnail_jpeg(Path::new(&item.path))?;
            if !valid_thumb_bytes(&bytes) {
                return None;
            }
            let dest_dir = cache_root
                .join("covers")
                .join(format!("video-{}", cache_key(Path::new(&item.path))));
            fs::create_dir_all(&dest_dir).ok()?;
            let dest = dest_dir.join("cover.jpg");
            fs::write(&dest, &bytes).ok()?;
            Some(dest.to_string_lossy().into_owned())
        }
        "folder" => {
            // First image only, early-exit: collecting every
            // image recursively just to take the first made a
            // DCIM/100NC_ZR cover enumerate thousands of photos
            // on the card, outside the cover semaphore. A RAW
            // first image goes through its embedded preview
            // (decoding the NEF itself never worked).
            let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
            let first = first_image_in_folder(
                Path::new(&item.path),
                !item.self_images,
                cancelled,
            )?;
            if is_raw_name(&first.to_string_lossy()) {
                match photo_page_jpeg(&first, cache_root) {
                    Some(path) => Some(path.to_string_lossy().into_owned()),
                    None => paired_jpeg(&first)
                        .map(|p| p.to_string_lossy().into_owned()),
                }
            } else {
                Some(first.to_string_lossy().into_owned())
            }
        }
        "container" if depth < 2 => {
            // Bounded: only inspect the first few children (natural order)
            // instead of scanning/classifying the whole container.
            let mut entries = read_entries(Path::new(&item.path));
            entries.sort_by(|a, b| natural_compare(&a.name, &b.name));
            for e in entries.into_iter().take(6) {
                let kind = if e.is_dir {
                    match analyze_folder_shallow(&e.path) {
                        FolderKind::Book => "folder",
                        FolderKind::Empty => continue,
                        _ => "container",
                    }
                } else if is_text_book_name(&e.name) {
                    "text"
                } else if is_archive_name(&e.name)
                    || split_part_info(&e.name).is_some()
                    || (!is_known_non_archive_name(&e.name)
                        && sniff_file(&e.path, 512).is_some())
                {
                    "archive"
                } else {
                    continue;
                };
                let child = to_item(&e, kind);
                if cancelled() {
                    return None;
                }
                if let Some(url) = cover_original(&child, cache_root, depth + 1, cancelled, candidate) {
                    return Some(url);
                }
            }
            None
        }
        _ => None,
    }
}

fn remove_extracted_cover(original: &Path, cache_root: &Path) {
    if original.starts_with(cache_root.join("covers")) {
        if let Some(dir) = original.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn put_cover_thumb(original: &Path, key: &str, bytes: &[u8]) {
    if !crate::db::put_thumb(key, "cover", bytes) {
        // Display still works from the returned bytes; the next
        // visit regenerates. Log why it will not stick (cap /
        // encryption unavailable) without identifying the book.
        log_thumb_failure(original, "db_store", "not_stored", "unknown", 0, 0, "none");
    }
}

/// Cover thumbnail as a data: URL from the single-file DB cache.
/// DB hit = no archive listing/extraction at all. On a miss the cover
/// is extracted once, thumbnailed into the DB, and the extracted file
/// is removed so covers never accumulate as loose files. The result
/// is ALWAYS a data: URL (or None): the frontend assigns it to
/// img.src verbatim, so the old raw-path fallback rendered as a
/// broken image and was cached by the frontend as "full" forever —
/// one of the ways a WebP book that opens fine never got a cover.
///
/// Progressive stages (v1.6.0): "preview" returns any cached row
/// (480/720 = full quality, 160/legacy-320 = preview); on a miss it
/// generates BOTH sizes from one decode (see make_cover_thumbs) and
/// returns the preview, so the "full" upgrade is a DB hit instead
/// of a second decode. "full" returns a cached 480/720 row or
/// generates 480px and drops the preview/legacy rows. Cached rows
/// whose bytes are not a displayable image are deleted and
/// regenerated, never served.
pub fn cover_for_stage(
    item: &Item,
    cache_root: &Path,
    depth: usize,
    cancelled: &dyn Fn() -> bool,
    stage: &str,
) -> Option<(String, &'static str)> {
    let stem = cover_key_stem(item);
    let full_keys = [format!("{stem}:480"), format!("{stem}:720")];
    let preview_keys = [format!("{stem}:160"), stem.clone()];
    let db_ready = crate::db::is_ready();
    if db_ready {
        let mut keys: Vec<String> = full_keys.to_vec();
        if stage != "full" {
            keys.extend(preview_keys.iter().cloned());
        }
        let (hit, invalid) =
            crate::db::get_thumb_first_valid(&keys, valid_thumb_bytes);
        if invalid > 0 {
            log_thumb_failure(
                Path::new(&item.path),
                "db_cache",
                "invalid_bytes",
                "unknown",
                0,
                0,
                "regenerate",
            );
        }
        if let Some((index, bytes)) = hit {
            let quality = if index < full_keys.len() { "full" } else { "preview" };
            return Some((thumb_data_url(&bytes), quality));
        }
    }
    // No automatic password attempts for covers: at most the
    // proven per-archive password is tried (see password.rs).
    // Candidate pages: the first page normally; when it cannot
    // produce a thumbnail at all (corrupt, over the pixel ceiling
    // and too large to serve as-is, undecodable variant), the next
    // pages get a bounded chance instead of a permanently blank
    // cell that regeneration could never fix.
    for candidate in 0..4 {
        if cancelled() {
            return None;
        }
        let Some(original) = without_auto_passwords(|| {
            cover_original(item, cache_root, depth, cancelled, candidate)
        }) else {
            if candidate == 0 && !cancelled() {
                // Extraction/listing found no cover image. Item
                // kind + whitelisted extension only; deduped.
                log_thumb_failure(
                    Path::new(&item.path),
                    "original",
                    "no_cover",
                    "unknown",
                    0,
                    0,
                    "none",
                );
            }
            return None;
        };
        if cancelled() {
            return None;
        }
        let original_path = Path::new(&original);
        if db_ready && stage != "full" {
            match make_cover_thumbs(original_path) {
                Some(CoverThumbs::Both { preview, full }) => {
                    put_cover_thumb(original_path, &full_keys[0], &full);
                    put_cover_thumb(original_path, &preview_keys[0], &preview);
                    remove_extracted_cover(original_path, cache_root);
                    return Some((thumb_data_url(&preview), "preview"));
                }
                Some(CoverThumbs::Original(bytes)) => {
                    // Undecodable but displayable: store once as
                    // full and say so, so no upgrade round-trip
                    // happens.
                    put_cover_thumb(original_path, &full_keys[0], &bytes);
                    for old in &preview_keys {
                        crate::db::delete_thumb(old);
                    }
                    remove_extracted_cover(original_path, cache_root);
                    return Some((thumb_data_url(&bytes), "full"));
                }
                None => {}
            }
        } else {
            let (max_w, max_h, key, quality) = if stage == "full" {
                (COVER_THUMB_W, COVER_THUMB_H, full_keys[0].clone(), "full")
            } else {
                (COVER_PREVIEW_W, COVER_PREVIEW_H, preview_keys[0].clone(), "preview")
            };
            if let Some(thumb) = thumbnail_bytes_detailed(original_path, max_w, max_h) {
                let is_original = matches!(thumb, ThumbBytes::Original(_));
                let bytes = thumb.into_bytes();
                if db_ready {
                    // Original bytes live under the full key even
                    // when found at preview stage (no duplicates).
                    let store_key = if is_original { &full_keys[0] } else { &key };
                    put_cover_thumb(original_path, store_key, &bytes);
                    if stage == "full" || is_original {
                        for old in &preview_keys {
                            crate::db::delete_thumb(old);
                        }
                        remove_extracted_cover(original_path, cache_root);
                    }
                }
                let quality = if is_original { "full" } else { quality };
                return Some((thumb_data_url(&bytes), quality));
            }
        }
        // Nothing storable (undecodable and >4MB, or DB
        // unavailable and generation failed): serve the original
        // itself as a data: URL when displayable, called full so
        // the frontend does not loop. Beyond the data-URL cap,
        // fall through to the next candidate page.
        if let Some(url) = original_data_url(original_path) {
            return Some((url, "full"));
        }
        remove_extracted_cover(original_path, cache_root);
    }
    None
}

/// Page thumbnail for the thumbnail drawer, DB-cached like covers.
/// Streaming pages are extracted through the normal page cache first
/// (visible thumbs only, lowest priority via the cover semaphore);
/// folder pages thumbnail straight from the file.
pub fn page_thumbnail(
    cache_root: &Path,
    archive: Option<&Path>,
    nested_entry: Option<&str>,
    request: Option<&PageRequest>,
    file_path: Option<&Path>,
    cancelled: &dyn Fn() -> bool,
) -> Option<String> {
    let key = match (archive, request, file_path) {
        (Some(archive), Some(req), _) => format!(
            "page:{}",
            fnv1a_hex(&format!(
                "{}|{}|{}",
                cache_key(&first_part_path(archive)),
                nested_entry.unwrap_or(""),
                req.entry
            ))
        ),
        (_, _, Some(file)) => {
            let (mtime, size) = fs::metadata(fs_path(file))
                .map(|m| (mtime_ms(&m) as i64, m.len()))
                .unwrap_or((0, 0));
            format!(
                "pagefile:{}",
                fnv1a_hex(&format!("{}|{mtime}|{size}", file.to_string_lossy()))
            )
        }
        _ => return None,
    };
    if crate::db::is_ready() {
        // Validated like covers: a poisoned row is deleted and
        // regenerated instead of blanking the drawer cell forever.
        let (hit, _invalid) =
            crate::db::get_thumb_first_valid(std::slice::from_ref(&key), valid_thumb_bytes);
        if let Some((_, bytes)) = hit {
            return Some(thumb_data_url(&bytes));
        }
    }
    let _permit = cover_semaphore().acquire_cancellable(cancelled)?;
    let page_path: PathBuf = match (archive, request, file_path) {
        (Some(archive), Some(req), _) => {
            let got = get_archive_pages_nested(
                archive,
                cache_root,
                std::slice::from_ref(req),
                nested_entry,
                cancelled,
                true,
            )
            .ok()?;
            got.into_iter().next()?.path?
        }
        (_, _, Some(file)) => {
            // Only image files are thumbnailed from a raw path.
            if !is_image_name(&file.to_string_lossy()) {
                return None;
            }
            file.to_path_buf()
        }
        _ => return None,
    };
    if cancelled() {
        return None;
    }
    let bytes = thumbnail_bytes_for(&page_path, 320, 420)?;
    if crate::db::is_ready() {
        crate::db::put_thumb(&key, "page", &bytes);
    }
    Some(thumb_data_url(&bytes))
}

/// One-time migration of the pre-DB file thumbnail cache: archive
/// covers under cache/covers/<legacy-key>/cover.* move into the DB
/// under the same key (reusing the already-downscaled thumbs/*.jpg
/// when present), then both legacy directories are removed so loose
/// thumbnail files stop accumulating. Returns the imported count.
pub fn migrate_legacy_thumbs(cache_root: &Path) -> usize {
    if !crate::db::is_ready() {
        return 0;
    }
    let covers_dir = cache_root.join("covers");
    let thumbs_dir = cache_root.join("thumbs");
    let mut imported = 0usize;
    if let Ok(rd) = fs::read_dir(&covers_dir) {
        for entry in rd.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let Some(legacy_key) = dir.file_name().map(|n| n.to_string_lossy().into_owned())
            else {
                continue;
            };
            let Some(cover) = collect_images(&dir, true).into_iter().next() else {
                continue;
            };
            let db_key = format!("cover:{legacy_key}:480");
            if crate::db::get_thumb(&db_key).is_some() {
                continue;
            }
            // Regenerate at cover resolution from the extracted cover
            // file; the legacy thumbs/*.jpg are 320px previews.
            let bytes =
                thumbnail_bytes_for(&cover.path, COVER_THUMB_W, COVER_THUMB_H);
            if let Some(bytes) = bytes {
                let accessed = fs::metadata(&cover.path)
                    .map(|m| mtime_ms(&m) as i64)
                    .unwrap_or(0);
                crate::db::put_thumb_at(&db_key, "cover", &bytes, accessed);
                imported += 1;
            }
        }
    }
    let _ = fs::remove_dir_all(&covers_dir);
    let _ = fs::remove_dir_all(&thumbs_dir);
    imported
}

pub(crate) fn cover_key_for_item(item: &Item) -> String {
    format!("{}:480", cover_key_stem(item))
}

/// Image via the Windows shell thumbnail provider
/// (IShellItemImageFactory): video covers, and HEIF photos
/// (camera .HIF/.heic) that neither the image crate nor
/// WebView2 can decode — the shell can, when the HEIF Image
/// Extensions are installed. Any failure returns None and the
/// caller shows its placeholder / unsupported notice.
pub(crate) fn shell_thumbnail_jpeg(path: &Path) -> Option<Vec<u8>> {
    shell_thumbnail_jpeg_sized(path, 480)
}
#[cfg(not(windows))]
pub(crate) fn shell_thumbnail_jpeg_sized(_path: &Path, _px: u32) -> Option<Vec<u8>> {
    None
}
#[cfg(windows)]
pub(crate) fn shell_thumbnail_jpeg_sized(path: &Path, px: u32) -> Option<Vec<u8>> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP,
        BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName,
        SIIGBF_BIGGERSIZEOK, SIIGBF_RESIZETOFIT,
    };
    unsafe {
        let owned = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Option<Vec<u8>> {
            let wide: Vec<u16> = path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
            let factory: IShellItemImageFactory = item.cast().ok()?;
            let hbmp: HBITMAP = factory
                .GetImage(
                    SIZE { cx: px.clamp(16, 4096) as i32, cy: px.clamp(16, 4096) as i32 },
                    SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                )
                .ok()?;
            if hbmp.is_invalid() {
                return None;
            }
            let mut bmp: BITMAP = std::mem::zeroed();
            let got = GetObjectW(
                hbmp.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut BITMAP as _),
            );
            if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
                let _ = DeleteObject(hbmp.into());
                return None;
            }
            let (w, h) = (bmp.bmWidth, bmp.bmHeight.abs());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                ..std::mem::zeroed()
            };
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let dc = CreateCompatibleDC(None);
            let lines = GetDIBits(
                dc,
                hbmp,
                0,
                h as u32,
                Some(pixels.as_mut_ptr() as _),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            let _ = DeleteObject(hbmp.into());
            if lines == 0 {
                return None;
            }
            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            for px in pixels.chunks_exact(4) {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
            let img = image::RgbImage::from_raw(w as u32, h as u32, rgb)?;
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(img)
                .write_to(&mut out, image::ImageFormat::Jpeg)
                .ok()?;
            Some(out.into_inner())
        })();
        if owned {
            CoUninitialize();
        }
        result
    }
}
