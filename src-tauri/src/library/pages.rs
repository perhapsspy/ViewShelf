//! Page cache: extraction-on-demand, JXL transcode, display downscale.

use super::*;

/* ---------------- cache + concurrency guards ---------------- */

pub(crate) fn cache_key(source: &Path) -> String {
    let (mtime, size) = fs::metadata(fs_path(source))
        .map(|m| (mtime_ms(&m) as i64, m.len()))
        .unwrap_or((0, 0));
    fnv1a_hex(&format!("{}|{mtime}|{size}", source.to_string_lossy()))
}

/// Counting semaphore capping concurrent cover extractions at 4
/// (v1.6.0, was 2: cover fill felt slow). Still bounded and
/// cancellable, and opening a book cancels the whole generation,
/// so covers never compete with the user's action.
pub(crate) struct Semaphore {
    pub(crate) state: Mutex<usize>,
    pub(crate) cond: Condvar,
    pub(crate) limit: usize,
}
impl Semaphore {
    /// Acquire, but give up (None) if `cancelled` turns true while waiting,
    /// so queued cover work never blocks higher-priority user work.
    pub(crate) fn acquire_cancellable(&self, cancelled: &dyn Fn() -> bool) -> Option<SemaphoreGuard<'_>> {
        let mut active = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancelled() {
                if *active < self.limit {
                    // Pass a possibly-designated wakeup on.
                    self.cond.notify_one();
                }
                return None;
            }
            if *active < self.limit {
                *active += 1;
                return Some(SemaphoreGuard { sem: self });
            }
            let (guard, _) = self
                .cond
                .wait_timeout(active, std::time::Duration::from_millis(80))
                .unwrap_or_else(|e| e.into_inner());
            active = guard;
        }
    }
}
pub(crate) struct SemaphoreGuard<'a> {
    pub(crate) sem: &'a Semaphore,
}
impl Drop for SemaphoreGuard<'_> {
    fn drop(&mut self) {
        let mut active = self.sem.state.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        self.sem.cond.notify_one();
    }
}
pub(crate) fn cover_semaphore() -> &'static Semaphore {
    static SEM: OnceLock<Semaphore> = OnceLock::new();
    SEM.get_or_init(|| Semaphore { state: Mutex::new(0), cond: Condvar::new(), limit: 4 })
}

/* Background decode pixel budget. The cover semaphore caps
   workers at 4, but four concurrent 45-100Mpx decodes (camera
   card full of high-resolution JPEG/NEF previews) thrash both
   memory (~4 bytes/px before resize copies) and a slow
   removable drive, starving the page the user opened. Charge
   each background thumbnail decode its header pixel count
   against one budget: small covers still run 4-wide, a 100Mpx
   decode runs essentially alone. User-path decodes (display
   downscale) never wait on this budget. */
pub(crate) const THUMB_DECODE_PIXEL_BUDGET: u64 = 128_000_000;

pub(crate) struct PixelBudgetGuard {
    charge: u64,
}

impl Drop for PixelBudgetGuard {
    fn drop(&mut self) {
        let (lock, cond) = thumb_pixel_budget();
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.used = state.used.saturating_sub(self.charge);
        cond.notify_all();
    }
}

#[derive(Default)]
struct PixelBudgetState {
    used: u64,
    /// Large decodes queued: small ones must not jump ahead of
    /// them forever (a 128Mpx charge only fits an empty budget).
    waiting_large: usize,
}

fn thumb_pixel_budget() -> &'static (Mutex<PixelBudgetState>, Condvar) {
    static BUDGET: OnceLock<(Mutex<PixelBudgetState>, Condvar)> = OnceLock::new();
    BUDGET.get_or_init(|| (Mutex::new(PixelBudgetState::default()), Condvar::new()))
}

/// Charge for one decode: at least 8Mpx (tiny images still cost
/// a file read on slow media), at most the whole budget (a
/// single huge decode always proceeds, alone).
pub(crate) fn thumb_decode_charge(pixels: u64) -> u64 {
    pixels.clamp(8_000_000, THUMB_DECODE_PIXEL_BUDGET)
}

pub(crate) fn acquire_thumb_decode_budget(pixels: u64) -> PixelBudgetGuard {
    let charge = thumb_decode_charge(pixels);
    let large = charge > THUMB_DECODE_PIXEL_BUDGET / 2;
    let (lock, cond) = thumb_pixel_budget();
    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut queued_large = false;
    loop {
        let fits = state.used + charge <= THUMB_DECODE_PIXEL_BUDGET
            || state.used == 0;
        // Small decodes yield to a queued large one; the large
        // waiter itself proceeds as soon as the budget drains.
        let yields = !large && state.waiting_large > 0 && state.used > 0;
        if fits && !yields {
            break;
        }
        if large && !queued_large {
            state.waiting_large += 1;
            queued_large = true;
        }
        state = cond.wait(state).unwrap_or_else(|e| e.into_inner());
    }
    if queued_large {
        state.waiting_large = state.waiting_large.saturating_sub(1);
    }
    state.used += charge;
    PixelBudgetGuard { charge }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/* ---------------- streaming page cache ----------------
   Opening an archive only lists entries. Pages are extracted on demand
   (current page first, neighbours prefetched by the frontend) into
   cache/pages/<archive-key>/page-<index>.<ext>, bounded by an LRU cap.
   ZIP entries are random-access; solid 7z/RAR entries may need the
   block decoded from its start, so a requested window is extracted in
   one 7z run and cached pages are never re-extracted. */

pub const MAX_SINGLE_PAGE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_ARCHIVE_PAGES: usize = 20_000;
pub const PAGE_CACHE_CAP_BYTES: u64 = 500 * 1024 * 1024;
pub const TOTAL_CACHE_CAP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// In-memory last-access stamps for page-cache LRU (extraction mtime is
/// the fallback for files from a previous run).
pub(crate) fn page_access() -> &'static Mutex<HashMap<PathBuf, i64>> {
    static ACCESS: OnceLock<Mutex<HashMap<PathBuf, i64>>> = OnceLock::new();
    ACCESS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn touch_page(path: &Path) {
    let mut access = page_access().lock().unwrap_or_else(|e| e.into_inner());
    // Bound the map: stamps for long-evicted pages are useless.
    // Keep the most recent half when it grows past the threshold.
    if access.len() > 8192 {
        let cutoff = now_ms() - 86_400_000;
        access.retain(|_, stamp| *stamp >= cutoff);
        if access.len() > 8192 {
            access.clear();
        }
    }
    access.insert(path.to_path_buf(), now_ms());
}

pub(crate) fn page_cache_file(cache_root: &Path, key: &str, index: usize, entry: &str) -> PathBuf {
    let ext = ext_of(entry);
    let ext = ext.trim_start_matches('.');
    let ext = if ext.is_empty() { "img" } else { ext };
    cache_root
        .join("pages")
        .join(key)
        .join(format!("page-{index:06}.{ext}"))
}

/// A cached page is reusable only when its size matches the listing,
/// so a file left behind by a killed extraction is never served.
pub(crate) fn cached_page(path: &Path, expected_size: u64) -> bool {
    fs::metadata(fs_path(path)).map(|m| m.len() == expected_size).unwrap_or(false)
}

/// One page the frontend wants materialized.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRequest {
    pub index: usize,
    pub entry: String,
    pub size: u64,
    /// Optional display bound: when the page's long side exceeds
    /// 1.5x this, a downscaled JPEG (long side = max_dim) is cached
    /// next to the extracted original and served instead, so the
    /// webview never decodes a multi-megapixel page just to show it
    /// at viewport size. Absent (older frontend / QA harness) keeps
    /// the original behavior exactly.
    #[serde(default)]
    pub max_dim: Option<u32>,
    /// Explicit user retry: ignore the cached copy (it may be the
    /// very thing that failed to decode) and re-extract.
    #[serde(default)]
    pub force: bool,
}

/// One materialized page, or a withheld page with a notice token.
/// A page over the decoded-pixel ceiling is not served at all
/// (the webview decoding it would spike memory the same way);
/// `notice = Some("too_many_pixels")` lets the frontend explain
/// the placeholder instead of showing a generic failure.
#[derive(Debug, Clone)]
pub struct PageResult {
    pub index: usize,
    pub path: Option<PathBuf>,
    pub notice: Option<&'static str>,
}

impl PageResult {
    fn served(index: usize, path: PathBuf) -> Self {
        PageResult { index, path: Some(path), notice: None }
    }
    fn withheld(index: usize, notice: &'static str) -> Self {
        PageResult { index, path: None, notice: Some(notice) }
    }
}

/// Header-only check: is this image over the decoded-pixel
/// ceiling? JXL has no header probe here, so it goes through the
/// detailed decoder's limit verdict.
pub(crate) fn image_over_pixel_limit(path: &Path) -> bool {
    if ext_of(&path.to_string_lossy()) == ".jxl" {
        return matches!(
            decode_image_file_detailed(path),
            Err(fail) if fail.kind == "too_large"
        );
    }
    match image::image_dimensions(fs_path(path)) {
        Ok((w, h)) => dims_over_limit(w, h),
        Err(_) => false,
    }
}

/* ---------------- JXL decoding ----------------
   WebView2/Chromium cannot display JPEG XL, so .jxl pages and covers
   are transcoded to PNG in the cache with the pure-Rust jxl-oxide
   decoder. Conversion failure falls back to the original file. */

/// JXL input ceiling: a page-sized JXL is far below this; beyond it
/// the file is treated as undecodable instead of feeding the decoder
/// an unbounded stream.
pub(crate) const MAX_JXL_BYTES: u64 = 128 * 1024 * 1024;

/// Why a decode failed, in log-safe tokens only (no filenames):
/// the stage that gave up, the error kind, the sniffed format and
/// the header dimensions when they could be read. Thumbnail
/// failures log this so a book whose pages open in the webview but
/// whose cover never generates is diagnosable from the log alone.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DecodeFail {
    pub(crate) stage: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) format: &'static str,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

fn image_format_token(format: Option<image::ImageFormat>) -> &'static str {
    match format {
        Some(image::ImageFormat::Jpeg) => "jpeg",
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::WebP) => "webp",
        Some(image::ImageFormat::Gif) => "gif",
        Some(image::ImageFormat::Bmp) => "bmp",
        Some(image::ImageFormat::Avif) => "avif",
        Some(image::ImageFormat::Tiff) => "tiff",
        Some(image::ImageFormat::Ico) => "ico",
        Some(_) => "other",
        None => "unknown",
    }
}

fn image_err_kind(err: &image::ImageError) -> &'static str {
    match err {
        image::ImageError::IoError(_) => "io",
        image::ImageError::Decoding(_) => "decoding",
        image::ImageError::Encoding(_) => "encoding",
        image::ImageError::Parameter(_) => "parameter",
        image::ImageError::Limits(_) => "limits",
        image::ImageError::Unsupported(_) => "unsupported",
        _ => "other",
    }
}

/// Decoded-pixel ceiling for every format, checked from the header
/// BEFORE allocating the pixel buffer. Previously only JXL had
/// this guard and other formats were dimension-checked after a
/// full decode, so a 16383x16383 WebP (268M px, ~1GB RGBA) was
/// fully decoded by up to 4 cover workers at once — covers stalled
/// or the process died instead of falling back to the original.
pub(crate) const MAX_DECODE_PIXELS: u64 = 100_000_000;
pub(crate) const MAX_DECODE_SIDE: u32 = 20_000;

pub(crate) fn dims_over_limit(w: u32, h: u32) -> bool {
    w > MAX_DECODE_SIDE || h > MAX_DECODE_SIDE || (w as u64) * (h as u64) > MAX_DECODE_PIXELS
}

pub(crate) fn decode_image_file_detailed(
    path: &Path,
) -> Result<image::DynamicImage, DecodeFail> {
    let fail = |stage, kind, format, width, height| DecodeFail {
        stage,
        kind,
        format,
        width,
        height,
    };
    if ext_of(&path.to_string_lossy()) == ".jxl" {
        if fs::metadata(fs_path(path)).map(|m| m.len()).unwrap_or(u64::MAX)
            > MAX_JXL_BYTES
        {
            return Err(fail("limits", "too_large", "jxl", 0, 0));
        }
        let file = fs::File::open(fs_path(path))
            .map_err(|_| fail("open", "io", "jxl", 0, 0))?;
        let decoder = jxl_oxide::integration::JxlDecoder::new(std::io::BufReader::new(file))
            .map_err(|e| fail("decode", image_err_kind(&e), "jxl", 0, 0))?;
        let (w, h) = image::ImageDecoder::dimensions(&decoder);
        if dims_over_limit(w, h) {
            return Err(fail("limits", "too_large", "jxl", w, h));
        }
        return image::DynamicImage::from_decoder(decoder)
            .map_err(|e| fail("decode", image_err_kind(&e), "jxl", w, h));
    }
    /* Guess the format from magic bytes, not the extension:
       pages are routinely mislabeled (WebP bytes in a .jpg
       entry, PNG in .webp), and extension-based decoding made
       cover thumbnails fail for exactly those books while the
       webview displayed the pages fine. */
    let reader = image::ImageReader::open(fs_path(path))
        .map_err(|_| fail("open", "io", "unknown", 0, 0))?
        .with_guessed_format()
        .map_err(|_| fail("open", "io", "unknown", 0, 0))?;
    let format = image_format_token(reader.format());
    // into_decoder parses the header only; dimensions are known
    // before any pixel allocation. Animated WebP/GIF report the
    // canvas size and from_decoder yields the first frame.
    let decoder = reader
        .into_decoder()
        .map_err(|e| fail("header", image_err_kind(&e), format, 0, 0))?;
    let (w, h) = image::ImageDecoder::dimensions(&decoder);
    if dims_over_limit(w, h) {
        return Err(fail("limits", "too_large", format, w, h));
    }
    image::DynamicImage::from_decoder(decoder)
        .map_err(|e| fail("decode", image_err_kind(&e), format, w, h))
}

pub(crate) fn decode_image_file(path: &Path) -> Option<image::DynamicImage> {
    decode_image_file_detailed(path).ok()
}

/// Header-only dimension/format probe for failure logging when the
/// decoder itself could not be constructed. None for JXL (the
/// detailed decode already reports its dimensions).
pub(crate) fn probe_image_header(path: &Path) -> Option<(u32, u32, &'static str)> {
    if ext_of(&path.to_string_lossy()) == ".jxl" {
        return None;
    }
    let reader = image::ImageReader::open(fs_path(path))
        .ok()?
        .with_guessed_format()
        .ok()?;
    let format = image_format_token(reader.format());
    let (w, h) = reader.into_dimensions().ok()?;
    Some((w, h, format))
}

pub(crate) fn convert_jxl_to_png(src: &Path, dest: &Path) -> bool {
    let Some(img) = decode_image_file(src) else {
        return false;
    };
    if let Some(parent) = dest.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    static JXL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = dest.with_extension(format!(
        "tmp{}-{}",
        std::process::id(),
        JXL_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    // Transcoded PNG is cache content: refuse absurd outputs (the
    // pixel-dimension guard already bounds this, belt and braces).
    let ok = img.save_with_format(&tmp, image::ImageFormat::Png).is_ok()
        && fs::metadata(&tmp).map(|m| m.len()).unwrap_or(u64::MAX)
            <= MAX_SINGLE_PAGE_BYTES
        && fs::rename(&tmp, dest).is_ok();
    if !ok {
        let _ = fs::remove_file(&tmp);
    }
    ok
}

/// Cache file for a page; JXL pages are served as transcoded PNG.
pub(crate) fn page_dest(cache_root: &Path, key: &str, req: &PageRequest) -> PathBuf {
    if is_raw_name(&req.entry) {
        // RAW archive page: served as its extracted JPEG preview.
        cache_root
            .join("pages")
            .join(key)
            .join(format!("page-{:06}.jpg", req.index))
    } else if ext_of(&req.entry) == ".jxl" {
        cache_root
            .join("pages")
            .join(key)
            .join(format!("page-{:06}.png", req.index))
    } else {
        page_cache_file(cache_root, key, req.index, &req.entry)
    }
}

/* ---------------- display downscale cache ----------------
   When a request carries max_dim and the extracted page's long side
   exceeds 1.5x it, a JPEG copy scaled to long side = max_dim is
   cached beside the original (page-000001.d2048.jpg) and served
   instead. It lives in the same pages/<key>/ directory, so the page
   cap / LRU prune (scan_page_cache) covers it like any other page
   file. Anything that could lose information or motion — animated
   GIF/WebP/APNG, images with real alpha, formats the decoder cannot
   read (AVIF/TIFF) — and every failure along the way falls back to
   serving the original, so this is purely a display optimization. */

/// Sanity bounds for a requested display size; outside them the
/// request is treated as unbounded (original served).
pub(crate) const MIN_MAX_DIM: u32 = 16;
pub(crate) const MAX_MAX_DIM: u32 = 16_384;
/// Decoded-pixel ceiling, mirroring the JXL guard in decode_image_file.
pub(crate) const MAX_DOWNSCALE_PIXELS: u64 = MAX_DECODE_PIXELS;

/// PNG animation check: an acTL chunk before the first IDAT makes it
/// APNG. Chunk-walks headers only (seeking over data), bounded.
pub(crate) fn png_is_animated(path: &Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut f) = fs::File::open(fs_path(path)) else { return false };
    let mut sig = [0u8; 8];
    if f.read_exact(&mut sig).is_err() || sig != *b"\x89PNG\r\n\x1a\n" {
        return false;
    }
    for _ in 0..64 {
        let mut head = [0u8; 8];
        if f.read_exact(&mut head).is_err() {
            return false;
        }
        let len = u32::from_be_bytes(head[0..4].try_into().unwrap()) as u64;
        match &head[4..8] {
            b"acTL" => return true,
            b"IDAT" | b"IEND" => return false,
            _ => {
                // Skip chunk data + CRC.
                if f.seek(SeekFrom::Current((len + 4) as i64)).is_err() {
                    return false;
                }
            }
        }
    }
    false
}

/// WebP animation/alpha check from the RIFF chunk headers: VP8X
/// feature flags (0x02 animation, 0x10 alpha) or explicit ANIM/ALPH
/// chunks. Static lossy WebP (VP8 ) and lossless without alpha pass;
/// any alpha that slips through is caught again after decoding.
pub(crate) fn webp_is_animated_or_alpha(path: &Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut f) = fs::File::open(fs_path(path)) else { return true };
    let mut head = [0u8; 12];
    if f.read_exact(&mut head).is_err() || &head[0..4] != b"RIFF" || &head[8..12] != b"WEBP" {
        return true; // not really WebP: let the original be served
    }
    for _ in 0..16 {
        let mut chunk = [0u8; 8];
        if f.read_exact(&mut chunk).is_err() {
            return false;
        }
        let len = u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as u64;
        match &chunk[0..4] {
            b"ANIM" | b"ALPH" => return true,
            b"VP8X" => {
                let mut flags = [0u8; 1];
                if f.read_exact(&mut flags).is_err() {
                    return true;
                }
                if flags[0] & 0x12 != 0 {
                    return true;
                }
                // Rest of VP8X data + padding.
                let skip = len.saturating_sub(1) + (len % 2);
                if f.seek(SeekFrom::Current(skip as i64)).is_err() {
                    return false;
                }
            }
            b"VP8 " | b"VP8L" => return false, // image data: no animation
            _ => {
                if f.seek(SeekFrom::Current((len + (len % 2)) as i64)).is_err() {
                    return false;
                }
            }
        }
    }
    false
}

/// True when any pixel is not fully opaque. Only called when the
/// decoded image actually carries an alpha channel.
pub(crate) fn image_has_real_alpha(img: &image::DynamicImage) -> bool {
    if !img.color().has_alpha() {
        return false;
    }
    img.to_rgba8().pixels().any(|p| p[3] < 255)
}

/// Cache path of the display copy: page-000001.jpg -> page-000001.d2048.jpg
pub(crate) fn downscale_dest(original: &Path, max_dim: u32) -> PathBuf {
    let stem = original
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    original.with_file_name(format!("{stem}.d{max_dim}.jpg"))
}


/// Magic-byte format sniff. A mislabeled entry (PNG bytes in a
/// .jpg name) is served by the asset protocol with the wrong
/// content type and can fail to decode in the webview even though
/// the image is fine; correcting the served extension is the
/// cheap fallback before declaring damage.
pub(crate) fn sniff_image_ext(path: &Path) -> Option<&'static str> {
    use std::io::Read;
    let mut buf = [0u8; 16];
    let mut f = fs::File::open(fs_path(path)).ok()?;
    let n = f.read(&mut buf).ok()?;
    let b = &buf[..n];
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) { return Some(".jpg"); }
    if b.starts_with(&[0x89, b'P', b'N', b'G']) { return Some(".png"); }
    if b.starts_with(b"GIF8") { return Some(".gif"); }
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return Some(".webp");
    }
    if b.starts_with(b"BM") { return Some(".bmp"); }
    if b.starts_with(&[0x49, 0x49, 0x2A, 0x00])
        || b.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]) { return Some(".tif"); }
    if b.len() >= 12 && &b[4..8] == b"ftyp"
        && (&b[8..12] == b"avif" || &b[8..12] == b"avis") {
        return Some(".avif");
    }
    None
}

/// If the cached page's bytes disagree with its extension, serve a
/// sibling copy with the true extension (bytes unchanged).
pub(crate) fn correct_served_ext(path: &Path) -> PathBuf {
    let ext = ext_of(&path.to_string_lossy());
    if ext == ".jxl" { return path.to_path_buf(); }
    let Some(real) = sniff_image_ext(path) else {
        return path.to_path_buf();
    };
    let same = real == ext || (real == ".jpg" && ext == ".jpeg")
        || (real == ".tif" && ext == ".tiff");
    if same { return path.to_path_buf(); }
    let corrected = path.with_extension(real.trim_start_matches('.'));
    // Reuse only a byte-complete copy: a copy interrupted by a
    // kill used to be served forever (len > 0 was the whole check)
    // and the page never decoded. Copy via temp + rename so an
    // interrupted copy never lands at the served path either.
    let source_len = fs::metadata(fs_path(path)).map(|m| m.len()).unwrap_or(0);
    let fresh = source_len > 0
        && fs::metadata(fs_path(&corrected))
            .map(|m| m.len() == source_len)
            .unwrap_or(false);
    if !fresh {
        static CORRECT_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let tmp = corrected.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            CORRECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let copied = fs::copy(fs_path(path), fs_path(&tmp))
            .map(|n| n == source_len)
            .unwrap_or(false)
            && fs::rename(fs_path(&tmp), fs_path(&corrected)).is_ok();
        if !copied {
            let _ = fs::remove_file(fs_path(&tmp));
            return path.to_path_buf();
        }
    }
    corrected
}

/// Display copies are JPEGs we wrote via temp + rename, but a
/// copy left by an older build (or a kill mid-rename on a network
/// cache) can be truncated while its header still parses; the
/// fresh check must not serve it forever. EOI tail = complete.
pub(crate) fn jpeg_tail_complete(path: &Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut f) = fs::File::open(fs_path(path)) else {
        return false;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < 4 {
        return false;
    }
    if f.seek(SeekFrom::Start(len - 2)).is_err() {
        return false;
    }
    let mut tail = [0u8; 2];
    f.read_exact(&mut tail).is_ok() && tail == [0xFF, 0xD9]
}

/// Serve `original`, or a cached display copy scaled to `max_dim`
/// when the original is much larger than the display bound. Returns
/// (path, bytes newly written). Every ineligible format and every
/// failure returns the original unchanged.
pub(crate) fn maybe_downscale(original: &Path, max_dim: u32) -> (PathBuf, u64) {
    let dest = downscale_dest(original, max_dim);
    maybe_downscale_to(original, &dest, max_dim)
}

/// Display copy at an explicit cache destination. Loose folder /
/// photo pages use this: their originals live on the user's
/// (possibly removable, read-only) drive, so the display copy
/// must never be written beside the original.
pub(crate) fn maybe_downscale_to(
    original: &Path,
    dest: &Path,
    max_dim: u32,
) -> (PathBuf, u64) {
    let fallback = || (original.to_path_buf(), 0);
    if !(MIN_MAX_DIM..=MAX_MAX_DIM).contains(&max_dim) {
        return fallback();
    }
    let ext = ext_of(&original.to_string_lossy());
    if is_heif_name(&original.to_string_lossy()) {
        // No HEIF decoder in this build or WebView2: the Windows
        // shell provider renders it (HEIF extensions permitting).
        // Failure returns the original; the caller withholds it
        // with an unsupported-format notice instead of serving
        // bytes the webview cannot show.
        let fresh = match (fs::metadata(fs_path(dest)), fs::metadata(fs_path(original))) {
            (Ok(d), Ok(o)) => {
                d.len() > 0
                    && d.modified().ok() >= o.modified().ok()
                    && jpeg_tail_complete(dest)
            }
            _ => false,
        };
        if fresh {
            touch_page(dest);
            return (dest.to_path_buf(), 0);
        }
        let Some(bytes) = shell_thumbnail_jpeg_sized(original, max_dim) else {
            return fallback();
        };
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        static HEIF_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let tmp = dest.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            HEIF_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let written = fs::write(fs_path(&tmp), &bytes).is_ok()
            && fs::rename(fs_path(&tmp), fs_path(dest)).is_ok();
        if written {
            touch_page(dest);
            return (dest.to_path_buf(), bytes.len() as u64);
        }
        let _ = fs::remove_file(fs_path(&tmp));
        return fallback();
    }
    match ext.as_str() {
        // GIF may be animated (and palette-transparent); AVIF/TIFF
        // have no decoder in this build. Originals are served as-is.
        ".gif" | ".avif" | ".tif" | ".tiff" => return fallback(),
        ".png" if png_is_animated(original) => return fallback(),
        ".webp" if webp_is_animated_or_alpha(original) => return fallback(),
        _ => {}
    }
    // Header-only dimension probe first: pages already near display
    // size never pay a decode. (JXL originals have no probe; they
    // are checked after decoding, and normally arrive here as the
    // transcoded PNG anyway.)
    if ext != ".jxl" {
        match image::image_dimensions(fs_path(original)) {
            Ok((w, h)) => {
                if w.max(h) as u64 * 2 <= max_dim as u64 * 3
                    || (w as u64) * (h as u64) > MAX_DOWNSCALE_PIXELS
                {
                    return fallback();
                }
            }
            Err(_) => return fallback(),
        }
    }
    // Reuse a previous display copy when it is at least as new as
    // the original and really is within the bound.
    let fresh = match (fs::metadata(fs_path(dest)), fs::metadata(fs_path(original))) {
        (Ok(d), Ok(o)) => {
            d.len() > 0
                && d.modified().ok() >= o.modified().ok()
                && jpeg_tail_complete(dest)
                && image::image_dimensions(fs_path(dest))
                    .map(|(w, h)| w.max(h) <= max_dim)
                    .unwrap_or(false)
        }
        _ => false,
    };
    if fresh {
        touch_page(dest);
        return (dest.to_path_buf(), 0);
    }
    let Some(img) = decode_image_file(original) else {
        return fallback();
    };
    let (w, h) = (img.width(), img.height());
    if w.max(h) as u64 * 2 <= max_dim as u64 * 3
        || (w as u64) * (h as u64) > MAX_DOWNSCALE_PIXELS
        || image_has_real_alpha(&img)
    {
        return fallback();
    }
    let (tw, th) = if w >= h {
        (max_dim, ((h as u64 * max_dim as u64 + w as u64 / 2) / w as u64).max(1) as u32)
    } else {
        (((w as u64 * max_dim as u64 + h as u64 / 2) / h as u64).max(1) as u32, max_dim)
    };
    let resized = img
        .resize_exact(tw, th, image::imageops::FilterType::Triangle)
        .to_rgb8();
    // Write to a temp sibling, then rename: a killed encode never
    // leaves a half-written display copy in the cache.
    static DOWNSCALE_SEQ: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = dest.with_extension(format!(
        "tmp{}-{}",
        std::process::id(),
        DOWNSCALE_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let written = (|| -> Option<u64> {
        // create_new: a planted file/symlink at the temp name is
        // never written through.
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(fs_path(&tmp))
            .ok()?;
        let mut encoder =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 85);
        encoder
            .encode(resized.as_raw(), tw, th, image::ExtendedColorType::Rgb8)
            .ok()?;
        drop(file);
        let len = fs::metadata(fs_path(&tmp)).map(|m| m.len()).ok()?;
        if len == 0 || len > MAX_SINGLE_PAGE_BYTES {
            return None;
        }
        fs::rename(fs_path(&tmp), fs_path(dest)).ok()?;
        Some(len)
    })();
    match written {
        Some(len) => {
            touch_page(dest);
            (dest.to_path_buf(), len)
        }
        None => {
            let _ = fs::remove_file(fs_path(&tmp));
            fallback()
        }
    }
}

/// Extract (or reuse) the requested pages of an archive. Missing pages
/// are extracted in one batch, in index order, so a contiguous window
/// of a solid archive costs one pass over its block. Returns
/// [{index, path}] for every requested page that is available; a page
/// whose single-entry size is absurd is skipped, not fatal.
/// `cancelled` aborts extraction promptly (user jumped elsewhere).
/// `nested_entry` addresses an archive inside `archive` (see Item).
/// Extract a RAW file's embedded JPEG preview to `dest`
/// (archive RAW pages + folder RAW pages share this).
pub(crate) fn convert_raw_preview(src: &Path, dest: &Path) -> bool {
    let Some(preview) = raw_preview(src) else { return false };
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
    if fs::write(fs_path(&tmp), &preview.jpeg).is_err() {
        return false;
    }
    let _ = fs::remove_file(fs_path(dest));
    fs::rename(fs_path(&tmp), fs_path(dest)).is_ok()
}

/// Cached preview/render JPEG for one photo file: plugin develop
/// when the RAW plugin is installed, embedded preview otherwise.
/// Cache key includes the source fingerprint + plugin presence,
/// so installing the plugin upgrades quality without stale hits.
pub fn photo_page_jpeg(
    src: &Path,
    cache_root: &Path,
) -> Option<PathBuf> {
    let plugin = plugin_available("raw");
    // "plugin2": pre-fix plugin fallback could return
    // undecodable bytes that were cached under "plugin";
    // orphan those entries instead of serving them forever.
    let key = fnv1a_hex(&format!(
        "{}|{}",
        cache_key(src),
        if plugin { "plugin2" } else { "preview" }
    ));
    let dest = cache_root.join("raw").join(format!("{key}.jpg"));
    if fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
        touch_page(&dest);
        return Some(dest);
    }
    if plugin {
        // Validate before caching: a plugin returning garbage
        // (old RAW fallback on CR2/DNG/RAF) must fall through
        // to the embedded preview, never poison the cache.
        // plugin_render checks too; this is the cache-site
        // guard so no future caller path can skip it.
        if let Ok(bytes) = plugin_render("raw", src, 0)
            .and_then(|bytes| {
                jpeg_dimensions(&bytes)
                    .map(|_| bytes)
                    .ok_or_else(|| "plugin_render_failed".to_string())
            })
        {
            if let Some(parent) = dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
            if fs::write(fs_path(&tmp), &bytes).is_ok() {
                let _ = fs::remove_file(fs_path(&dest));
                if fs::rename(fs_path(&tmp), fs_path(&dest)).is_ok() {
                    touch_page(&dest);
                    return Some(dest);
                }
            }
            let _ = fs::remove_file(fs_path(&tmp));
        }
        // Plugin render failed: preview still beats a blank page.
    }
    convert_raw_preview(src, &dest).then_some(dest)
}

/// Lexical containment for loose folder pages: `src` must sit
/// under `dir` with no parent-directory component anywhere, so
/// a crafted entry cannot escape the opened folder. (Symlinked
/// files inside the user's own folder stay servable, as before.)
pub(crate) fn loose_entry_allowed(dir: &Path, src: &Path) -> bool {
    use std::path::Component;
    let clean = |p: &Path| {
        !p.components()
            .any(|c| matches!(c, Component::ParentDir))
    };
    clean(dir) && clean(src) && src != dir && src.starts_with(dir)
}

/// Serve one loose photo/folder page on demand. Returns the
/// result (None = page unavailable) and display-copy bytes
/// newly written to the cache.
fn serve_loose_page(
    src: &Path,
    cache_root: &Path,
    req: &PageRequest,
) -> (Option<PageResult>, u64) {
    let name = src.to_string_lossy();
    // Base servable file: RAW -> embedded preview / developed
    // JPEG in cache; JXL -> transcoded PNG in cache; HEIF ->
    // shell-rendered JPEG in cache; anything else is itself.
    let base: PathBuf = if is_raw_name(&name) {
        match photo_page_jpeg(src, cache_root) {
            Some(path) => path,
            None => return (None, 0),
        }
    } else if ext_of(&name) == ".jxl" {
        let dest = cache_root
            .join("jxl")
            .join(format!("{}.png", cache_key(src)));
        if req.force {
            let _ = fs::remove_file(fs_path(&dest));
        }
        if fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false)
            || convert_jxl_to_png(src, &dest)
        {
            dest
        } else {
            src.to_path_buf()
        }
    } else if is_heif_name(&name) {
        let px = req.max_dim.unwrap_or(2560);
        let dest = cache_root
            .join("pages")
            .join("loose")
            .join(format!("{}.h{px}.jpg", cache_key(src)));
        if req.force {
            let _ = fs::remove_file(fs_path(&dest));
        }
        let (served, written) = maybe_downscale_to(src, &dest, px);
        if served == dest {
            return (Some(PageResult::served(req.index, served)), written);
        }
        // No shell HEIF renderer: explain, never serve bytes
        // the webview cannot decode as a broken image.
        return (Some(PageResult::withheld(req.index, "unsupported_format")), 0);
    } else {
        src.to_path_buf()
    };
    if let Some(max_dim) = req.max_dim {
        let dest = cache_root
            .join("pages")
            .join("loose")
            .join(format!("{}.d{max_dim}.jpg", cache_key(&base)));
        if req.force {
            let _ = fs::remove_file(fs_path(&dest));
        }
        let (served, written) = maybe_downscale_to(&base, &dest, max_dim);
        if served == base && image_over_pixel_limit(&base) {
            // Display copy could not be made (over the decode
            // ceiling): withhold with the reason instead of
            // handing the webview a >100Mpx original to decode.
            return (Some(PageResult::withheld(req.index, "too_many_pixels")), written);
        }
        return (Some(PageResult::served(req.index, served)), written);
    }
    (Some(PageResult::served(req.index, base)), 0)
}

pub fn get_archive_pages_nested(
    archive: &Path,
    cache_root: &Path,
    requests: &[PageRequest],
    nested_entry: Option<&str>,
    cancelled: &dyn Fn() -> bool,
    low_priority: bool,
) -> Result<Vec<PageResult>, String> {
    // PDF book: pages render through the PDF plugin on demand.
    if is_pdf_name(&archive.to_string_lossy()) {
        let mut out = Vec::new();
        for req in requests.iter().take(128) {
            if cancelled() {
                return Err("취소됨".to_string());
            }
            let key = fnv1a_hex(&format!("{}|pdf|{}", cache_key(archive), req.index));
            let dest = cache_root.join("pdf").join(format!("{key}.jpg"));
            if fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) && !req.force {
                touch_page(&dest);
                out.push(PageResult::served(req.index, dest));
                continue;
            }
            match plugin_render("pdf", archive, req.index as u32) {
                Ok(bytes) => {
                    if let Some(parent) = dest.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
                    if fs::write(fs_path(&tmp), &bytes).is_ok() {
                        let _ = fs::remove_file(fs_path(&dest));
                        if fs::rename(fs_path(&tmp), fs_path(&dest)).is_ok() {
                            touch_page(&dest);
                            out.push(PageResult::served(req.index, dest));
                            continue;
                        }
                    }
                    let _ = fs::remove_file(fs_path(&tmp));
                }
                Err(code) => return Err(code),
            }
        }
        return Ok(out);
    }
    // Loose photo/folder book: entry carries the source file
    // path. Two shapes share this branch:
    // - a single opened RAW photo: siblings in its folder only;
    // - a photo folder book (DCIM/100NC_ZR, a camera card root):
    //   files under that folder, recursively.
    // Pages materialize on demand exactly like archive pages —
    // RAW previews extract per viewed page, display variants are
    // downscaled into the local cache — instead of extracting
    // every preview / decoding every original up front, which
    // on a slow card made opening the folder take minutes.
    let archive_is_dir = fs::metadata(fs_path(archive))
        .map(|m| m.is_dir())
        .unwrap_or(false);
    if is_raw_name(&archive.to_string_lossy()) || archive_is_dir {
        let parent = archive.parent().map(|p| p.to_path_buf());
        let mut out = Vec::new();
        let mut written_bytes: u64 = 0;
        for req in requests.iter().take(128) {
            if cancelled() {
                return Err("취소됨".to_string());
            }
            let src = Path::new(&req.entry);
            let allowed = if archive_is_dir {
                loose_entry_allowed(archive, src)
            } else {
                src.parent().map(|p| p.to_path_buf()) == parent
            };
            if !allowed
                || !(is_raw_name(&req.entry) || is_image_name(&req.entry))
            {
                continue;
            }
            let (result, written) = serve_loose_page(src, cache_root, req);
            written_bytes = written_bytes.saturating_add(written);
            if let Some(result) = result {
                out.push(result);
            }
        }
        if written_bytes > 0 {
            let protected: std::collections::HashSet<PathBuf> =
                out.iter().filter_map(|r| r.path.clone()).collect();
            prune_cache_throttled(cache_root, &protected, written_bytes);
        }
        return Ok(out);
    }
    let effective = match nested_entry {
        Some(chain) if !chain.is_empty() => {
            materialize_nested(archive, &split_chain(chain), cache_root, cancelled, low_priority, MAX_NESTED_BYTES)?
        }
        _ => first_part_path(archive),
    };
    get_archive_pages(&effective, cache_root, requests, cancelled, low_priority)
}

pub fn get_archive_pages(
    archive: &Path,
    cache_root: &Path,
    requests: &[PageRequest],
    cancelled: &dyn Fn() -> bool,
    low_priority: bool,
) -> Result<Vec<PageResult>, String> {
    let archive = first_part_path(archive);
    let key = cache_key(&archive);
    // Serialize extraction per archive: a prefetch and an urgent request
    // for the same book never run extraction twice over the same
    // entries. The urgent caller cancels the prefetch first (generation
    // bump), which kills its child and frees this lock quickly.
    let lock = key_lock(&format!("pages:{key}"));
    // Cancellable wait: a superseded prefetch must not sit in the
    // lock queue ahead of the urgent request that replaced it.
    let Some(_guard) = lock.lock_cancellable(cancelled) else {
        return Err("취소됨".to_string());
    };

    // Backend-enforced batch caps (the frontend batches ~8): request
    // count and total declared bytes are bounded here regardless of
    // what the caller asks, so one call cannot force unbounded
    // extraction work. Excess requests are simply not served.
    const MAX_PAGE_REQUESTS: usize = 128;
    const MAX_PAGE_BATCH_BYTES: u64 = 1024 * 1024 * 1024;
    let mut sorted: Vec<&PageRequest> = requests.iter().collect();
    sorted.sort_by_key(|r| r.index);
    sorted.dedup_by_key(|r| r.index);
    sorted.truncate(MAX_PAGE_REQUESTS);
    let mut declared_total: u64 = 0;
    sorted.retain(|r| {
        declared_total = declared_total.saturating_add(r.size);
        declared_total <= MAX_PAGE_BATCH_BYTES || r.size == 0
    });

    let mut available: Vec<PageResult> = Vec::new();
    let mut missing: Vec<&PageRequest> = Vec::new();
    for req in sorted {
        if req.index >= MAX_ARCHIVE_PAGES
            || req.size > MAX_SINGLE_PAGE_BYTES
            || req.entry.len() > 4096
            || !(is_image_name(&req.entry) || is_raw_name(&req.entry))
            || is_skipped_name(&req.entry)
        {
            continue; // absurd single entry: skip the page, keep the book
        }
        let dest = page_dest(cache_root, &key, req);
        if req.force {
            // Retry must not serve the same cached bytes again:
            // drop original + display copies, fall through to
            // re-extraction below.
            let _ = fs::remove_file(fs_path(&dest));
            for ext in ["jpg", "png", "gif", "webp", "bmp", "tif", "avif"] {
                let _ = fs::remove_file(fs_path(&dest.with_extension(ext)));
            }
            if let Some(max_dim) = req.max_dim {
                let _ = fs::remove_file(fs_path(&downscale_dest(&dest, max_dim)));
            }
        } else if is_raw_name(&req.entry) {
            if fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
                touch_page(&dest);
                available.push(PageResult::served(req.index, dest));
                continue;
            }
            let original = page_cache_file(cache_root, &key, req.index, &req.entry);
            if cached_page(&original, req.size) {
                if convert_raw_preview(&original, &dest) {
                    touch_page(&dest);
                    available.push(PageResult::served(req.index, dest));
                    continue;
                }
            }
        } else if ext_of(&req.entry) == ".jxl" {
            if fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
                touch_page(&dest);
                available.push(PageResult::served(req.index, dest));
                continue;
            }
            // A previously extracted original can transcode in place.
            let original = page_cache_file(cache_root, &key, req.index, &req.entry);
            if cached_page(&original, req.size) {
                if convert_jxl_to_png(&original, &dest) {
                    touch_page(&dest);
                    available.push(PageResult::served(req.index, dest));
                } else {
                    available.push(PageResult::served(req.index, original));
                }
                continue;
            }
        } else if cached_page(&dest, req.size) {
            touch_page(&dest);
            available.push(PageResult::served(req.index, dest));
            continue;
        }
        missing.push(req);
    }

    if !missing.is_empty() {
        // Listing (cached after open) enables the built-in ZIP path
        // and tells us whether entries are encrypted.
        let contents = list_contents(&archive, cancelled)?;
        let book_dir = cache_root.join("pages").join(&key);
        fs::create_dir_all(&book_dir).map_err(|e| e.to_string())?;
        // Extract into a staging dir, then promote verified files, so a
        // killed extraction never leaves a half-written page in cache.
        // RAII: the staging tree is removed on every exit path.
        let staging = StagingDir::create(
            book_dir.join(format!(".staging-{}-{}", std::process::id(), now_ms())),
        )?;
        let staging_path = staging.path().to_path_buf();
        let entries: Vec<String> = missing.iter().map(|r| r.entry.clone()).collect();
        let mut extract_err: Option<String> = None;
        if let Err(e) = extract_entries(
            &archive,
            &staging_path,
            &entries,
            Some(&contents),
            &|_| {},
            cancelled,
            low_priority,
        ) {
            if e == "취소됨" || e.starts_with("PASSWORD_") || is_fatal_error(&e) {
                return Err(user_error(&e));
            }
            // Batch failed (one bad entry, name-spelling mismatch, ...):
            // retry entry by entry so one bad page cannot kill the
            // book — but bounded: small batches only, entries already
            // extracted are not re-extracted, and the per-entry
            // retries never re-trigger the extract-all fallback
            // (that amplification is exactly what a hostile archive
            // would exploit).
            extract_err = Some(e);
            if missing.len() <= 16 {
                for req in &missing {
                    if cancelled() {
                        return Err("취소됨".to_string());
                    }
                    let already = safe_join(&staging_path, &req.entry)
                        .map(|p| cached_page(&p, req.size))
                        .unwrap_or(false);
                    if already {
                        continue;
                    }
                    let _ = extract_entries_inner(
                        &archive,
                        &staging_path,
                        std::slice::from_ref(&req.entry),
                        Some(&contents),
                        &|_| {},
                        cancelled,
                        low_priority,
                        false,
                    );
                }
            }
        }
        let mut promoted_bytes: u64 = 0;
        for req in &missing {
            // Exact path first; fall back to a recursive basename search
            // in case 7z normalized separators differently on disk.
            // Either way the file must be contained in staging.
            let exact = safe_join(&staging_path, &req.entry);
            let extracted = match exact {
                Some(p)
                    if cached_page(&p, req.size)
                        && contained_file(&staging_path, &p) =>
                {
                    Some(p)
                }
                _ => {
                    let base = entry_norm(&req.entry)
                        .rsplit('/').next().unwrap_or("").to_string();
                    collect_images(&staging_path, true).into_iter()
                        .find(|i| i.name.rsplit('/').next() == Some(base.as_str())
                            && cached_page(&i.path, req.size)
                            && contained_file(&staging_path, &i.path))
                        .map(|i| i.path)
                }
            };
            if let Some(extracted) = extracted {
                promoted_bytes = promoted_bytes.saturating_add(req.size);
                let dest = page_dest(cache_root, &key, req);
                if is_raw_name(&req.entry) && convert_raw_preview(&extracted, &dest) {
                    touch_page(&dest);
                    available.push(PageResult::served(req.index, dest));
                    continue;
                }
                if ext_of(&req.entry) == ".jxl" && convert_jxl_to_png(&extracted, &dest) {
                    touch_page(&dest);
                    available.push(PageResult::served(req.index, dest));
                    continue;
                }
                let dest = page_cache_file(cache_root, &key, req.index, &req.entry);
                let _ = fs::remove_file(fs_path(&dest));
                if fs::rename(fs_path(&extracted), fs_path(&dest)).is_ok() {
                    touch_page(&dest);
                    available.push(PageResult::served(req.index, dest));
                }
            }
        }
        drop(staging);
        if available.is_empty() {
            if let Some(e) = extract_err {
                return Err(e);
            }
        }
        // Keep the page cache (and therefore the total cache) bounded;
        // never evict pages this call just produced. One throttled
        // single-scan prune replaces the old double scan.
        let protected: std::collections::HashSet<PathBuf> =
            available.iter().filter_map(|r| r.path.clone()).collect();
        prune_cache_throttled(cache_root, &protected, promoted_bytes);
    }

    for result in available.iter_mut() {
        if let Some(path) = &result.path {
            result.path = Some(correct_served_ext(path));
        }
    }
    // Display downscale: swap in the bounded JPEG copy for requests
    // that asked for one. Runs after extraction/cache reuse so both
    // paths benefit; originals stay cached for unbounded requests.
    let mut downscaled_bytes: u64 = 0;
    if requests.iter().any(|r| r.max_dim.is_some()) {
        let mut bounds: HashMap<usize, u32> = HashMap::new();
        for req in requests {
            if let Some(max_dim) = req.max_dim {
                bounds.entry(req.index).or_insert(max_dim);
            }
        }
        for result in available.iter_mut() {
            if let (Some(&max_dim), Some(path)) =
                (bounds.get(&result.index), result.path.as_ref())
            {
                let (served, written) = maybe_downscale(path, max_dim);
                downscaled_bytes = downscaled_bytes.saturating_add(written);
                result.path = Some(served);
            }
        }
        if downscaled_bytes > 0 {
            // Display copies share the page cache: account them
            // against the same cap/LRU (throttled like extraction;
            // never evict what this call just returned).
            let protected: std::collections::HashSet<PathBuf> =
                available.iter().filter_map(|r| r.path.clone()).collect();
            prune_cache_throttled(cache_root, &protected, downscaled_bytes);
        }
    }

    // Withhold pages over the decoded-pixel ceiling, with a
    // notice the frontend turns into an explanation. Checked
    // last so cached, extracted, and downscaled paths all agree.
    for result in available.iter_mut() {
        if let Some(path) = &result.path {
            if image_over_pixel_limit(path) {
                result.path = None;
                result.notice = Some("too_many_pixels");
            } else if is_heif_name(&path.to_string_lossy()) {
                // HEIF original (no display copy could be made):
                // the webview cannot decode it; say why instead
                // of showing a broken image.
                result.path = None;
                result.notice = Some("unsupported_format");
            }
        }
    }
    available.sort_by_key(|r| r.index);
    Ok(available)
}

/// One scan of the page cache: (path, bytes, last-access stamp) per
/// file plus the total. Shared by every prune path so the cache is
/// never walked twice for one enforcement.
pub(crate) fn scan_page_cache(cache_root: &Path) -> (Vec<(PathBuf, u64, i64)>, u64) {
    let pages_dir = cache_root.join("pages");
    let access = page_access().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut files: Vec<(PathBuf, u64, i64)> = Vec::new();
    let mut total: u64 = 0;
    if let Ok(books) = fs::read_dir(&pages_dir) {
        for book in books.flatten() {
            let dir = book.path();
            // Never descend through a symlinked/junction book dir.
            if book
                .file_type()
                .map(|t| t.is_symlink() || !t.is_dir())
                .unwrap_or(true)
            {
                continue;
            }
            if let Ok(rd) = fs::read_dir(&dir) {
                for e in rd.flatten() {
                    let Ok(md) = e.metadata() else { continue };
                    if !md.is_file() || md.file_type().is_symlink() {
                        continue;
                    }
                    total = total.saturating_add(md.len());
                    let path = e.path();
                    let stamp = access
                        .get(&path)
                        .copied()
                        .unwrap_or_else(|| mtime_ms(&md) as i64);
                    files.push((path, md.len(), stamp));
                }
            }
        }
    }
    (files, total)
}

/// Evict LRU pages from an already-scanned list until `total` fits
/// `cap_bytes`; returns the new total. Protected files are skipped.
pub(crate) fn evict_pages(
    mut files: Vec<(PathBuf, u64, i64)>,
    mut total: u64,
    cap_bytes: u64,
    protected: &std::collections::HashSet<PathBuf>,
) -> u64 {
    if total <= cap_bytes {
        return total;
    }
    files.sort_by_key(|f| f.2);
    for (path, size, _) in files {
        if total <= cap_bytes {
            break;
        }
        if protected.contains(&path) {
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
            page_access().lock().unwrap_or_else(|e| e.into_inner()).remove(&path);
        }
    }
    total
}
