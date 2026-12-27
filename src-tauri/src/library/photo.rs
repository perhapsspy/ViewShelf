//! Photo support (v2.8.0): RAW embedded-preview extraction, EXIF,
//! XMP sidecar ratings, RAW+JPEG pairing.
//!
//! RAW preview strategy: most TIFF-family RAW files (CR2/NEF/ARW/
//! DNG/ORF/RW2/PEF/SRW/NRW...) carry a full-size JPEG preview
//! referenced from an IFD (JPEGInterchangeFormat or JPEG-compressed
//! strips). CR3 (ISO-BMFF) and RAF embed a JPEG at a known/container
//! offset. The parser below walks IFDs with hard bounds (entry
//! count, offset range, candidate size) and validates every
//! candidate as a real JPEG (SOI + SOF dimensions + EOI) before
//! serving it. Some bodies (Hasselblad FFF) embed no JPEG at
//! all, only an uncompressed RGB preview IFD; that raster is
//! re-encoded to JPEG as the next fallback, ahead of the
//! bounded SOI scan for containers the TIFF walk cannot read.
//! Nothing here demosaics: that is the
//! optional RAW plugin's job (see plugin.rs). Preview extraction
//! is a seek + copy, so it costs no meaningful exe size or time.
//!
//! Privacy: this module never logs filenames or paths.

use super::*;
use serde::Serialize;

/// Camera RAW extensions whose embedded preview we can show.
/// TIFF-family first; RAF (Fujifilm) and CR3 (Canon BMFF) go
/// through the container/scan path; X3F (Sigma) preview scan.
pub const RAW_EXTS: &[&str] = &[
    ".cr2", ".cr3", ".crw", ".nef", ".nrw", ".arw", ".srf", ".sr2", ".dng", ".orf", ".rw2",
    ".rwl", ".pef", ".raf", ".srw", ".mrw", ".3fr", ".fff", ".iiq", ".x3f", ".erf", ".kdc",
    ".mos",
];

pub fn is_raw_name(name: &str) -> bool {
    RAW_EXTS.contains(&ext_of(name).as_str())
}

/// A photo item in the library: a RAW file (its paired JPEG, when
/// present, is absorbed into the same item). Plain JPEGs stay
/// folder-book pages as before; culling targets RAW shoots.
pub fn is_photo_name(name: &str) -> bool {
    is_raw_name(name)
}

const MAX_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SCAN_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IFD_ENTRIES: usize = 512;
const MAX_IFDS: usize = 16;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExifInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f_number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focal_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orientation: Option<u32>,
}

impl ExifInfo {
    pub fn is_empty(&self) -> bool {
        self.make.is_none()
            && self.model.is_none()
            && self.lens.is_none()
            && self.iso.is_none()
            && self.f_number.is_none()
            && self.exposure.is_none()
            && self.focal_mm.is_none()
            && self.taken_at.is_none()
    }
    /// One-line summary for the reader overlay, e.g.
    /// "Canon EOS R5 · RF24-105mm · 50mm · f/2.8 · 1/250 · ISO 400".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let camera = match (&self.make, &self.model) {
            (Some(make), Some(model)) => {
                if model.to_lowercase().starts_with(&make.to_lowercase()) {
                    model.clone()
                } else {
                    format!("{make} {model}")
                }
            }
            (None, Some(model)) => model.clone(),
            (Some(make), None) => make.clone(),
            (None, None) => String::new(),
        };
        if !camera.is_empty() {
            parts.push(camera);
        }
        if let Some(lens) = &self.lens {
            parts.push(lens.clone());
        }
        if let Some(focal) = self.focal_mm {
            parts.push(format!("{}mm", trim_num(focal)));
        }
        if let Some(f) = self.f_number {
            parts.push(format!("f/{}", trim_num(f)));
        }
        if let Some(exp) = &self.exposure {
            parts.push(format!("{exp}s"));
        }
        if let Some(iso) = self.iso {
            parts.push(format!("ISO {iso}"));
        }
        parts.join(" · ")
    }
}

fn trim_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

pub struct RawPreview {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub exif: ExifInfo,
}

/* ---------------- JPEG validation ---------------- */

/// Dimensions from a JPEG SOF0/SOF2 segment; None when the bytes
/// are not a plausible JPEG (SOI, segment walk, EOI present).
pub fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut at = 2usize;
    let mut dims = None;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        if marker == 0xD9 {
            break;
        }
        if marker == 0xDA {
            // Start of scan: entropy data follows; dimensions must
            // already be known. EOI must exist near the end.
            let tail = &bytes[bytes.len().saturating_sub(4096)..];
            if !tail.windows(2).any(|w| w == [0xFF, 0xD9]) {
                return None;
            }
            return dims;
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            at += 2;
            continue;
        }
        let len = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        if len < 2 || at + 2 + len > bytes.len() {
            return None;
        }
        if matches!(marker, 0xC0 | 0xC1 | 0xC2) && len >= 7 {
            let h = u16::from_be_bytes([bytes[at + 5], bytes[at + 6]]) as u32;
            let w = u16::from_be_bytes([bytes[at + 7], bytes[at + 8]]) as u32;
            if w == 0 || h == 0 || (w as u64) * (h as u64) > 400_000_000 {
                return None;
            }
            dims = Some((w, h));
        }
        at += 2 + len;
    }
    dims
}

/* ---------------- TIFF walk ---------------- */

struct TiffReader<'a> {
    file: &'a mut fs::File,
    little: bool,
    file_len: u64,
}

impl TiffReader<'_> {
    fn read_at(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        if offset.checked_add(len as u64)? > self.file_len || len > 16 * 1024 * 1024 {
            return None;
        }
        self.file.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; len];
        self.file.read_exact(&mut buf).ok()?;
        Some(buf)
    }
    fn u16(&self, b: &[u8], at: usize) -> Option<u16> {
        let v = [b.get(at).copied()?, b.get(at + 1).copied()?];
        Some(if self.little {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    }
    fn u32(&self, b: &[u8], at: usize) -> Option<u32> {
        let v = [
            b.get(at).copied()?,
            b.get(at + 1).copied()?,
            b.get(at + 2).copied()?,
            b.get(at + 3).copied()?,
        ];
        Some(if self.little {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        })
    }
}

fn type_size(ty: u16) -> Option<usize> {
    Some(match ty {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    })
}

struct IfdEntry {
    tag: u16,
    ty: u16,
    count: u32,
    value_field: [u8; 4],
}

impl IfdEntry {
    fn inline_u32(&self, little: bool) -> u32 {
        if little {
            u32::from_le_bytes(self.value_field)
        } else {
            u32::from_be_bytes(self.value_field)
        }
    }
}

/// Uncompressed RGB preview IFD (Hasselblad FFF shape): the
/// raster strips concatenated in order form the whole image.
struct RgbPreview {
    width: u32,
    height: u32,
    bits: u32, // 8 or 16, same for every channel
    spp: u32,  // 3 (RGB) or 4 (RGB + extra, dropped)
    strips: Vec<(u64, u64)>,
}

struct TiffWalk {
    previews: Vec<(u64, u64)>, // (offset, len) JPEG candidates
    rgb: Vec<RgbPreview>,
    little: bool,
    exif: ExifInfo,
}

fn entry_bytes(r: &mut TiffReader, e: &IfdEntry) -> Option<Vec<u8>> {
    let total = type_size(e.ty)?.checked_mul(e.count as usize)?;
    if total > 1024 * 1024 {
        return None;
    }
    if total <= 4 {
        return Some(e.value_field[..total].to_vec());
    }
    r.read_at(e.inline_u32(r.little) as u64, total)
}

fn entry_u32s(r: &mut TiffReader, e: &IfdEntry) -> Vec<u32> {
    let Some(bytes) = entry_bytes(r, e) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match e.ty {
        3 => {
            for i in 0..e.count as usize {
                if let Some(v) = r.u16(&bytes, i * 2) {
                    out.push(v as u32);
                }
            }
        }
        4 => {
            for i in 0..e.count as usize {
                if let Some(v) = r.u32(&bytes, i * 4) {
                    out.push(v);
                }
            }
        }
        1 | 6 | 7 => out.extend(bytes.iter().take(e.count as usize).map(|b| *b as u32)),
        _ => {}
    }
    out
}

fn entry_rational(r: &mut TiffReader, e: &IfdEntry) -> Option<f64> {
    let bytes = entry_bytes(r, e)?;
    if bytes.len() < 8 {
        return None;
    }
    let num = r.u32(&bytes, 0)? as f64;
    let den = r.u32(&bytes, 4)? as f64;
    if den == 0.0 {
        return None;
    }
    // SRATIONAL sign: reinterpret when the tag type says signed.
    let value = if e.ty == 10 {
        (num as u32 as i32) as f64 / (den as u32 as i32) as f64
    } else {
        num / den
    };
    value.is_finite().then_some(value)
}

fn entry_ascii(r: &mut TiffReader, e: &IfdEntry) -> Option<String> {
    let bytes = entry_bytes(r, e)?;
    let text: String = bytes
        .iter()
        .take_while(|b| **b != 0)
        .map(|b| *b as char)
        .collect();
    let text = text.trim().to_string();
    (!text.is_empty() && text.len() <= 256).then_some(text)
}

fn exposure_text(seconds: f64) -> String {
    if seconds <= 0.0 || !seconds.is_finite() {
        return String::new();
    }
    if seconds >= 1.0 {
        trim_num(seconds)
    } else {
        format!("1/{}", (1.0 / seconds).round() as i64)
    }
}

fn walk_ifd(r: &mut TiffReader, offset: u64, depth: usize, walk: &mut TiffWalk, seen: &mut usize) {
    if depth > 4 || *seen >= MAX_IFDS || offset == 0 {
        return;
    }
    *seen += 1;
    let Some(head) = r.read_at(offset, 2) else { return };
    let Some(count) = r.u16(&head, 0) else { return };
    let count = (count as usize).min(MAX_IFD_ENTRIES);
    let Some(body) = r.read_at(offset + 2, count * 12 + 4) else {
        return;
    };
    let mut entries: Vec<IfdEntry> = Vec::with_capacity(count);
    for i in 0..count {
        let at = i * 12;
        let (Some(tag), Some(ty), Some(cnt)) =
            (r.u16(&body, at), r.u16(&body, at + 2), r.u32(&body, at + 4))
        else {
            continue;
        };
        let mut value_field = [0u8; 4];
        value_field.copy_from_slice(&body[at + 8..at + 12]);
        entries.push(IfdEntry { tag, ty, count: cnt, value_field });
    }
    let next_ifd = r.u32(&body, count * 12).unwrap_or(0) as u64;

    let get = |tag: u16| entries.iter().find(|e| e.tag == tag);
    // JPEG preview references.
    if let (Some(off), Some(len)) = (get(513), get(514)) {
        let o = entry_u32s(r, off).first().copied().unwrap_or(0) as u64;
        let l = entry_u32s(r, len).first().copied().unwrap_or(0) as u64;
        if o > 0 && l > 0 && l <= MAX_PREVIEW_BYTES {
            walk.previews.push((o, l));
        }
    }
    // JPEG-compressed strips (Compression 6/7): first strip is
    // usually the whole preview in NEF/ARW sub-IFDs.
    if let Some(comp) = get(259) {
        let compression = entry_u32s(r, comp).first().copied().unwrap_or(0);
        if compression == 6 || compression == 7 {
            if let (Some(offs), Some(lens)) = (get(273), get(279)) {
                let offsets = entry_u32s(r, offs);
                let lengths = entry_u32s(r, lens);
                for (o, l) in offsets.iter().zip(lengths.iter()) {
                    if *o > 0 && *l > 0 && (*l as u64) <= MAX_PREVIEW_BYTES {
                        walk.previews.push((*o as u64, *l as u64));
                    }
                }
            }
        }
    }
    // Uncompressed RGB preview IFD (no JPEG anywhere in the
    // file, e.g. Hasselblad FFF): Compression 1/absent,
    // Photometric 2, chunky planar, 8/16-bit unsigned samples.
    // Anything else (predictor, float samples, planar-separate)
    // is skipped rather than risk serving a garbled raster.
    {
        macro_rules! first {
            ($tag:expr) => {
                get($tag).and_then(|e| entry_u32s(r, e).first().copied())
            };
        }
        let compression = first!(259).unwrap_or(1);
        let photometric = first!(262).unwrap_or(0);
        let spp = first!(277).unwrap_or(0);
        let planar = first!(284).unwrap_or(1);
        let predictor = first!(317).unwrap_or(1);
        let bits: Vec<u32> = get(258).map(|e| entry_u32s(r, e)).unwrap_or_default();
        let formats: Vec<u32> = get(339).map(|e| entry_u32s(r, e)).unwrap_or_default();
        let (w, h) = (first!(256).unwrap_or(0), first!(257).unwrap_or(0));
        let bits_ok = !bits.is_empty()
            && bits.iter().all(|b| *b == bits[0])
            && matches!(bits[0], 8 | 16);
        let pixels = (w as u64).saturating_mul(h as u64);
        if compression == 1
            && photometric == 2
            && matches!(spp, 3 | 4)
            && planar == 1
            && predictor == 1
            && bits_ok
            && formats.iter().all(|f| *f == 1)
            && w >= 16
            && h >= 16
            && pixels <= 36_000_000
        {
            if let (Some(offs), Some(lens)) = (get(273), get(279)) {
                let offsets = entry_u32s(r, offs);
                let lengths = entry_u32s(r, lens);
                let strips: Vec<(u64, u64)> = offsets
                    .iter()
                    .zip(lengths.iter())
                    .map(|(o, l)| (*o as u64, *l as u64))
                    .collect();
                let expected = pixels * spp as u64 * (bits[0] as u64 / 8);
                let total: u64 = strips.iter().map(|(_, l)| *l).sum();
                if !strips.is_empty()
                    && strips.iter().all(|(o, l)| *o > 0 && *l > 0)
                    && total >= expected
                    && expected <= 128 * 1024 * 1024
                {
                    walk.rgb.push(RgbPreview {
                        width: w,
                        height: h,
                        bits: bits[0],
                        spp,
                        strips,
                    });
                }
            }
        }
    }
    // EXIF-ish tags (first writer wins; IFD0 before sub-IFDs).
    let ex = &mut walk.exif;
    if ex.make.is_none() {
        ex.make = get(271).and_then(|e| entry_ascii(r, e));
    }
    if ex.model.is_none() {
        ex.model = get(272).and_then(|e| entry_ascii(r, e));
    }
    if ex.orientation.is_none() {
        ex.orientation = get(274).and_then(|e| entry_u32s(r, e).first().copied());
    }
    if ex.width.is_none() {
        ex.width = get(256).and_then(|e| entry_u32s(r, e).first().copied());
    }
    if ex.height.is_none() {
        ex.height = get(257).and_then(|e| entry_u32s(r, e).first().copied());
    }
    if ex.taken_at.is_none() {
        ex.taken_at = get(306).and_then(|e| entry_ascii(r, e));
    }
    if ex.exposure.is_none() {
        ex.exposure = get(33434)
            .and_then(|e| entry_rational(r, e))
            .map(exposure_text)
            .filter(|s| !s.is_empty());
    }
    if ex.f_number.is_none() {
        ex.f_number = get(33437).and_then(|e| entry_rational(r, e));
    }
    if ex.iso.is_none() {
        ex.iso = get(34855).and_then(|e| entry_u32s(r, e).first().copied());
    }
    if ex.taken_at.is_none() {
        ex.taken_at = get(36867).and_then(|e| entry_ascii(r, e));
    }
    if ex.focal_mm.is_none() {
        ex.focal_mm = get(37386).and_then(|e| entry_rational(r, e));
    }
    if ex.lens.is_none() {
        ex.lens = get(42036).and_then(|e| entry_ascii(r, e));
    }

    // SubIFDs + ExifIFD + next IFD.
    let mut children: Vec<u64> = Vec::new();
    if let Some(sub) = get(330) {
        children.extend(entry_u32s(r, sub).into_iter().map(|v| v as u64));
    }
    if let Some(exif_ifd) = get(34665) {
        children.extend(entry_u32s(r, exif_ifd).into_iter().map(|v| v as u64));
    }
    for child in children {
        walk_ifd(r, child, depth + 1, walk, seen);
    }
    if next_ifd != 0 {
        walk_ifd(r, next_ifd, depth, walk, seen);
    }
}

fn tiff_walk(file: &mut fs::File, file_len: u64) -> Option<TiffWalk> {
    let mut head = [0u8; 8];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    let little = match &head[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let mut r = TiffReader { file, little, file_len };
    // Classic TIFF magic 42; BigTIFF (43) is not a camera RAW shape.
    if r.u16(&head, 2)? != 42 {
        return None;
    }
    let first_ifd = r.u32(&head, 4)? as u64;
    let mut walk = TiffWalk {
        previews: Vec::new(),
        rgb: Vec::new(),
        little,
        exif: ExifInfo::default(),
    };
    let mut seen = 0usize;
    walk_ifd(&mut r, first_ifd, 0, &mut walk, &mut seen);
    Some(walk)
}

/* ---------------- container fallbacks ---------------- */

/// Fujifilm RAF: JPEG offset/length are big-endian u32 at 0x54/0x58.
fn raf_preview(file: &mut fs::File, file_len: u64) -> Option<(u64, u64)> {
    let mut head = [0u8; 92];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    if !head.starts_with(b"FUJIFILMCCD-RAW") {
        return None;
    }
    let off = u32::from_be_bytes(head[84..88].try_into().ok()?) as u64;
    let len = u32::from_be_bytes(head[88..92].try_into().ok()?) as u64;
    (off > 0 && len > 0 && len <= MAX_PREVIEW_BYTES && off + len <= file_len)
        .then_some((off, len))
}

/// Bounded scan for embedded JPEGs (CR3/X3F/unknown containers):
/// collect SOI positions, validate each candidate by walking to
/// its EOI through the segment structure (entropy data may contain
/// FF00 escapes and restart markers; a raw FFD9 search from the
/// SOS segment is the pragmatic end finder used by preview tools).
fn scan_jpeg_candidates(file: &mut fs::File, file_len: u64) -> Vec<(u64, u64)> {
    let scan_len = file_len.min(MAX_SCAN_BYTES);
    let mut data = vec![0u8; scan_len as usize];
    if file.seek(SeekFrom::Start(0)).is_err() || file.read_exact(&mut data).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 4 < data.len() && out.len() < 64 {
        if data[at] == 0xFF && data[at + 1] == 0xD8 && data[at + 2] == 0xFF {
            // Find EOI: last FFD9 before the next SOI / scan end,
            // capped at the preview ceiling.
            let limit = (at + MAX_PREVIEW_BYTES as usize).min(data.len());
            let mut end = None;
            let mut i = at + 2;
            while i + 1 < limit {
                if data[i] == 0xFF && data[i + 1] == 0xD9 {
                    end = Some(i + 2);
                    // Keep scanning a little: entropy data can
                    // contain FFD9-like pairs only via FF00 stuffing
                    // rules, so the first true EOI ends the image;
                    // trailing thumbnails start with a new SOI.
                    break;
                }
                i += 1;
            }
            if let Some(end) = end {
                if jpeg_dimensions(&data[at..end]).is_some() {
                    out.push((at as u64, (end - at) as u64));
                    at = end;
                    continue;
                }
            }
        }
        at += 1;
    }
    out
}

fn read_range(file: &mut fs::File, offset: u64, len: u64) -> Option<Vec<u8>> {
    if len == 0 || len > MAX_PREVIEW_BYTES {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len as usize];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Re-encode an uncompressed RGB preview IFD to JPEG. 16-bit
/// rasters in these files are linear (the Hasselblad FFF
/// secondary preview reads near-black raw), so they get a
/// 1/2.2 gamma on the way down to 8-bit; 8-bit rasters are
/// already display-ready and pass through untouched.
fn rgb_preview_jpeg(file: &mut fs::File, cand: &RgbPreview, little: bool) -> Option<Vec<u8>> {
    let pixels = (cand.width as usize).checked_mul(cand.height as usize)?;
    let expected = pixels.checked_mul(cand.spp as usize)? * (cand.bits as usize / 8);
    let mut raw = Vec::with_capacity(expected);
    for (off, len) in &cand.strips {
        if raw.len() >= expected {
            break;
        }
        let want = (*len).min((expected - raw.len()) as u64);
        // read_range caps at MAX_PREVIEW_BYTES; strips of a big
        // preview can exceed it, so read in bounded chunks.
        let mut done = 0u64;
        while done < want {
            let chunk = (want - done).min(MAX_PREVIEW_BYTES);
            raw.extend_from_slice(&read_range(file, off + done, chunk)?);
            done += chunk;
        }
    }
    if raw.len() < expected {
        return None;
    }
    raw.truncate(expected);
    let mut rgb = Vec::with_capacity(pixels * 3);
    match (cand.bits, cand.spp) {
        (8, 3) => rgb = raw,
        (8, _) => {
            for px in raw.chunks_exact(4) {
                rgb.extend_from_slice(&px[..3]);
            }
        }
        (16, spp) => {
            // Gamma LUT over the full 16-bit range.
            let lut: Vec<u8> = (0..=65535u32)
                .map(|v| ((v as f64 / 65535.0).powf(1.0 / 2.2) * 255.0).round() as u8)
                .collect();
            for px in raw.chunks_exact(spp as usize * 2) {
                for ch in 0..3 {
                    let v = if little {
                        u16::from_le_bytes([px[ch * 2], px[ch * 2 + 1]])
                    } else {
                        u16::from_be_bytes([px[ch * 2], px[ch * 2 + 1]])
                    };
                    rgb.push(lut[v as usize]);
                }
            }
        }
        _ => return None,
    }
    let img = image::RgbImage::from_raw(cand.width, cand.height, rgb)?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&img)
        .ok()?;
    Some(out.into_inner())
}

/// Largest valid embedded JPEG preview + EXIF for a RAW file.
/// None when the file carries no usable preview (the UI then
/// explains instead of showing a broken cell).
pub fn raw_preview(path: &Path) -> Option<RawPreview> {
    let mut file = fs::File::open(fs_path(path)).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len == 0 || file_len > 1024 * 1024 * 1024 {
        return None;
    }
    let mut exif = ExifInfo::default();
    let mut candidates: Vec<(u64, u64)> = Vec::new();
    let mut rgb_candidates: Vec<RgbPreview> = Vec::new();
    let mut little = true;
    if let Some(walk) = tiff_walk(&mut file, file_len) {
        exif = walk.exif;
        candidates.extend(walk.previews);
        rgb_candidates = walk.rgb;
        little = walk.little;
    }
    if let Some(raf) = raf_preview(&mut file, file_len) {
        candidates.push(raf);
    }
    // Largest candidate first; validate before serving. TIFF
    // candidates that fail validation fall through to the scan.
    candidates.sort_by_key(|(_, len)| std::cmp::Reverse(*len));
    candidates.dedup();
    for (off, len) in &candidates {
        if let Some(jpeg) = read_range(&mut file, *off, *len) {
            if let Some((width, height)) = jpeg_dimensions(&jpeg) {
                if exif.width.is_none() {
                    exif.width = Some(width);
                }
                if exif.height.is_none() {
                    exif.height = Some(height);
                }
                return Some(RawPreview { jpeg, width, height, exif });
            }
        }
    }
    // No usable JPEG: an uncompressed RGB preview IFD (FFF)
    // beats scanning the whole file for SOI bytes that may only
    // be raw sensor data. Display-ready 8-bit first, then the
    // largest raster.
    rgb_candidates.sort_by_key(|c| {
        (
            std::cmp::Reverse(c.bits == 8),
            std::cmp::Reverse((c.width as u64) * (c.height as u64)),
        )
    });
    for cand in &rgb_candidates {
        if let Some(jpeg) = rgb_preview_jpeg(&mut file, cand, little) {
            if jpeg_dimensions(&jpeg).is_some() {
                let (width, height) = (cand.width, cand.height);
                if exif.width.is_none() {
                    exif.width = Some(width);
                }
                if exif.height.is_none() {
                    exif.height = Some(height);
                }
                return Some(RawPreview { jpeg, width, height, exif });
            }
        }
    }
    let mut scanned = scan_jpeg_candidates(&mut file, file_len);
    scanned.sort_by_key(|(_, len)| std::cmp::Reverse(*len));
    for (off, len) in scanned {
        if let Some(jpeg) = read_range(&mut file, off, len) {
            if let Some((width, height)) = jpeg_dimensions(&jpeg) {
                // A tiny embedded thumbnail is not a preview.
                if width < 320 && height < 320 {
                    continue;
                }
                if exif.width.is_none() {
                    exif.width = Some(width);
                }
                if exif.height.is_none() {
                    exif.height = Some(height);
                }
                return Some(RawPreview { jpeg, width, height, exif });
            }
        }
    }
    None
}

/// EXIF for a plain JPEG (APP1 Exif segment), reusing the TIFF
/// walk over the segment payload. Bounded read: APP1 sits at the
/// head of the file.
pub fn jpeg_exif(path: &Path) -> Option<ExifInfo> {
    let bytes = read_file_limited(path, 4 * 1024 * 1024)?;
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut at = 2usize;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        let len = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        if len < 2 || at + 2 + len > bytes.len() {
            return None;
        }
        if marker == 0xE1 && bytes[at + 4..at + 10] == *b"Exif\0\0" {
            let payload = &bytes[at + 10..at + 2 + len];
            return exif_from_tiff_bytes(payload);
        }
        at += 2 + len;
    }
    None
}

fn exif_from_tiff_bytes(payload: &[u8]) -> Option<ExifInfo> {
    // Write the segment to a cursor-backed temp via a small shim:
    // TiffReader needs a File, so parse with an in-memory variant
    // by reusing the same walk over a temp file in the cache dir
    // would touch disk per photo; instead do a minimal direct
    // parse of the two IFDs we need through a byte reader.
    let little = match payload.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |b: &[u8], at: usize| -> Option<u16> {
        let v = [*b.get(at)?, *b.get(at + 1)?];
        Some(if little { u16::from_le_bytes(v) } else { u16::from_be_bytes(v) })
    };
    let u32_at = |b: &[u8], at: usize| -> Option<u32> {
        let v = [*b.get(at)?, *b.get(at + 1)?, *b.get(at + 2)?, *b.get(at + 3)?];
        Some(if little { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) })
    };
    if u16_at(payload, 2)? != 42 {
        return None;
    }
    let mut exif = ExifInfo::default();
    let mut queue = vec![u32_at(payload, 4)? as usize];
    let mut seen = 0usize;
    while let Some(offset) = queue.pop() {
        seen += 1;
        if seen > MAX_IFDS || offset == 0 {
            continue;
        }
        let Some(count) = u16_at(payload, offset) else { continue };
        let count = (count as usize).min(MAX_IFD_ENTRIES);
        for i in 0..count {
            let at = offset + 2 + i * 12;
            let (Some(tag), Some(ty), Some(cnt)) = (
                u16_at(payload, at),
                u16_at(payload, at + 2),
                u32_at(payload, at + 4),
            ) else {
                continue;
            };
            let total = match type_size(ty) {
                Some(s) => s.saturating_mul(cnt as usize),
                None => continue,
            };
            if total > 1024 * 1024 {
                continue;
            }
            let value: &[u8] = if total <= 4 {
                match payload.get(at + 8..at + 8 + total) {
                    Some(v) => v,
                    None => continue,
                }
            } else {
                let Some(off) = u32_at(payload, at + 8) else { continue };
                match payload.get(off as usize..off as usize + total) {
                    Some(v) => v,
                    None => continue,
                }
            };
            let ascii = |v: &[u8]| -> Option<String> {
                let s: String = v.iter().take_while(|b| **b != 0).map(|b| *b as char).collect();
                let s = s.trim().to_string();
                (!s.is_empty() && s.len() <= 256).then_some(s)
            };
            let first_u32 = |v: &[u8]| -> Option<u32> {
                match ty {
                    3 => u16_at(v, 0).map(|x| x as u32),
                    4 => u32_at(v, 0),
                    1 | 6 | 7 => v.first().map(|b| *b as u32),
                    _ => None,
                }
            };
            let rational = |v: &[u8]| -> Option<f64> {
                let num = u32_at(v, 0)? as f64;
                let den = u32_at(v, 4)? as f64;
                (den != 0.0).then_some(num / den)
            };
            match tag {
                271 if exif.make.is_none() => exif.make = ascii(value),
                272 if exif.model.is_none() => exif.model = ascii(value),
                274 if exif.orientation.is_none() => exif.orientation = first_u32(value),
                306 if exif.taken_at.is_none() => exif.taken_at = ascii(value),
                33434 if exif.exposure.is_none() => {
                    exif.exposure = rational(value).map(exposure_text).filter(|s| !s.is_empty())
                }
                33437 if exif.f_number.is_none() => exif.f_number = rational(value),
                34855 if exif.iso.is_none() => exif.iso = first_u32(value),
                36867 if exif.taken_at.is_none() => exif.taken_at = ascii(value),
                37386 if exif.focal_mm.is_none() => exif.focal_mm = rational(value),
                42036 if exif.lens.is_none() => exif.lens = ascii(value),
                330 | 34665 => {
                    // SubIFD / ExifIFD offsets (LONG array).
                    for j in 0..cnt as usize {
                        if let Some(off) = u32_at(value, j * 4) {
                            queue.push(off as usize);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(next) = u32_at(payload, offset + 2 + count * 12) {
            if next != 0 {
                queue.push(next as usize);
            }
        }
    }
    (!exif.is_empty()).then_some(exif)
}

/// EXIF for any photo file (RAW preview metadata or JPEG APP1).
pub fn photo_exif(path: &Path) -> Option<ExifInfo> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    if is_raw_name(&name) {
        raw_preview(path).map(|p| p.exif).filter(|e| !e.is_empty())
    } else if matches!(ext_of(&name).as_str(), ".jpg" | ".jpeg" | ".jfif") {
        jpeg_exif(path)
    } else {
        None
    }
}

/* ---------------- RAW+JPEG/HEIF pairing ---------------- */

/// The rendered sibling of a RAW file (same stem), when present:
/// JPEG first (directly decodable), then the HEIF companion
/// RAW+HEIF bodies write (Nikon Z: DSC_0001.NEF + DSC_0001.HIF).
pub fn paired_jpeg(raw: &Path) -> Option<PathBuf> {
    let stem = raw.file_stem()?.to_string_lossy().into_owned();
    let parent = raw.parent()?;
    for ext in ["jpg", "jpeg", "JPG", "JPEG", "Jpg", "Jpeg", "hif", "HIF", "heic", "HEIC", "heif", "HEIF"] {
        let candidate = parent.join(format!("{stem}.{ext}"));
        if candidate != raw && fs::metadata(fs_path(&candidate)).map(|m| m.is_file()).unwrap_or(false) {
            return Some(candidate);
        }
    }
    // Case-insensitive stem scan for mixed-case shoots (bounded).
    let mut found = None;
    for_each_dir_entry_capped(parent, 20_000, &|| false, &mut |name, path, _e| {
        let lower = name.to_lowercase();
        if is_camera_pair_image_name(&lower)
            && lower.rsplit('.').nth(1).map(|s| s == stem.to_lowercase()).unwrap_or(false)
        {
            found = Some(path);
            return false;
        }
        true
    });
    found
}

/// True when this JPEG/HEIF is the paired sibling of a RAW file in the
/// same folder (the pair shows as one photo item).
pub fn jpeg_has_raw_pair(jpeg: &Path) -> bool {
    let Some(stem) = jpeg.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
        return false;
    };
    let Some(parent) = jpeg.parent() else { return false };
    RAW_EXTS.iter().any(|ext| {
        let candidate = parent.join(format!("{stem}{ext}"));
        fs::metadata(fs_path(&candidate)).map(|m| m.is_file()).unwrap_or(false)
    })
}

/* ---------------- XMP sidecar ratings ---------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoMark {
    /// 0 unrated, 1..=5 stars. Never negative in our model:
    /// an XMP Rating of -1 normalizes to rating 0 + flag reject.
    pub rating: i32,
    /// "pick" | "reject" | "" (reject lives only in the flag).
    pub flag: &'static str,
}

impl Default for PhotoMark {
    fn default() -> Self {
        PhotoMark { rating: 0, flag: "" }
    }
}

pub fn xmp_sidecar_path(photo: &Path) -> PathBuf {
    photo.with_extension("xmp")
}

fn xmp_attr(xml: &str, name: &str) -> Option<String> {
    // Attribute form: xmp:Rating="3" (either quote).
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(at) = xml.find(&needle) {
            let rest = &xml[at + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(rest[..end].to_string());
            }
        }
    }
    // Element form: <xmp:Rating>3</xmp:Rating>
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    if let Some(at) = xml.find(&open) {
        let rest = &xml[at + open.len()..];
        if let Some(end) = rest.find(&close) {
            return Some(rest[..end].trim().to_string());
        }
    }
    None
}

/// Rating/flag from the XMP sidecar, when one exists and parses.
/// Label Green = pick, Red = reject (the cullpad/Lightroom-visible
/// convention); Rating -1 is also reject, normalized to
/// rating 0 + flag "reject" (the frontend only ever sees 0..=5).
pub fn read_xmp_mark(photo: &Path) -> Option<PhotoMark> {
    let bytes = read_file_limited(&xmp_sidecar_path(photo), 1024 * 1024)?;
    let xml = String::from_utf8_lossy(&bytes);
    let raw_rating = xmp_attr(&xml, "xmp:Rating")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(0)
        .clamp(-1, 5);
    let label = xmp_attr(&xml, "xmp:Label").unwrap_or_default();
    let flag = if raw_rating == -1 || label.eq_ignore_ascii_case("red") {
        "reject"
    } else if label.eq_ignore_ascii_case("green") {
        "pick"
    } else {
        ""
    };
    let rating = if raw_rating < 0 { 0 } else { raw_rating };
    Some(PhotoMark { rating, flag })
}

/// Normalize a mark coming from storage/frontend: rating into
/// 0..=5, a legacy -1 becoming flag "reject".
pub fn normalize_mark(rating: i32, flag: &str) -> (i32, &'static str) {
    let flag = match flag {
        "pick" => "pick",
        "reject" => "reject",
        _ if rating < 0 => "reject",
        _ => "",
    };
    (rating.clamp(0, 5), flag)
}

fn xml_escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Set/replace one attribute inside the first rdf:Description tag,
/// or return None when the document shape is unfamiliar (caller
/// then refuses to touch a sidecar it does not understand).
fn set_xmp_attr(xml: &str, name: &str, value: &str) -> Option<String> {
    // Existing attribute: replace its value in place.
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(at) = xml.find(&needle) {
            let rest = &xml[at + needle.len()..];
            let end = rest.find(quote)?;
            let mut out = String::with_capacity(xml.len() + 16);
            out.push_str(&xml[..at + needle.len()]);
            out.push_str(&xml_escape_attr(value));
            out.push_str(&rest[end..]);
            return Some(out);
        }
    }
    // Existing element form: replace its text.
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    if let (Some(at), Some(end_rel)) = (xml.find(&open), xml.find(&close)) {
        if end_rel > at {
            let mut out = String::with_capacity(xml.len() + 16);
            out.push_str(&xml[..at + open.len()]);
            out.push_str(&xml_escape_attr(value));
            out.push_str(&xml[end_rel..]);
            return Some(out);
        }
    }
    // Insert into the first rdf:Description start tag.
    let desc = xml.find("<rdf:Description")?;
    let tag_end = xml[desc..].find('>')? + desc;
    // Self-closing or open tag: insert before the closing bracket
    // (before "/>" when self-closing).
    let insert_at = if xml[..tag_end].ends_with('/') {
        tag_end - 1
    } else {
        tag_end
    };
    let mut out = String::with_capacity(xml.len() + 64);
    out.push_str(&xml[..insert_at]);
    out.push_str(&format!(" {name}=\"{}\"", xml_escape_attr(value)));
    out.push_str(&xml[insert_at..]);
    Some(out)
}

fn fresh_xmp(mark: PhotoMark, label_change: Option<&str>) -> String {
    // Only an explicit pick/reject change writes a Label; a plain
    // rating write on a fresh sidecar leaves Label out entirely.
    let label_attr = match label_change {
        Some("pick") => " xmp:Label=\"Green\"".to_string(),
        Some("reject") => " xmp:Label=\"Red\"".to_string(),
        _ => String::new(),
    };
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"ViewShelf\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmp:Rating=\"{}\"{}/>\n\
         </rdf:RDF>\n</x:xmpmeta>\n",
        mark.rating, label_attr
    )
}

/// Write rating/flag to the XMP sidecar, preserving other fields
/// (Lightroom develop settings in the same file must survive).
/// Atomic via temp sibling + rename. A sidecar whose shape we do
/// not recognize is left untouched and reported as an error.
///
/// Label rule (v2.8.5): an existing xmp:Label is modified ONLY
/// when the caller explicitly changed pick/reject
/// (`label_change` = Some("pick"|"reject"|"")). A rating-only
/// write never touches it, so a Lightroom color label (Blue,
/// Purple, ...) survives rating. Clearing the flag clears only
/// our Green/Red, never a foreign color.
///
/// Read rule: "no sidecar" (NotFound) creates a fresh one; any
/// other read failure (permission, too large, not a file) is an
/// error and the existing file is never overwritten blind.
pub fn write_xmp_mark(photo: &Path, mark: PhotoMark,
                      label_change: Option<&str>) -> Result<(), String> {
    let (rating, flag) = normalize_mark(mark.rating, mark.flag);
    let mark = PhotoMark { rating, flag };
    let sidecar = xmp_sidecar_path(photo);
    let existing = match fs::metadata(fs_path(&sidecar)) {
        Ok(md) if md.is_file() && md.len() <= 4 * 1024 * 1024 => {
            match read_file_limited(&sidecar, 4 * 1024 * 1024) {
                Some(bytes) => Some(bytes),
                None => return Err("xmp_read_failed".to_string()),
            }
        }
        Ok(_) => return Err("xmp_read_failed".to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err("xmp_read_failed".to_string()),
    };
    let xml = match existing {
        Some(bytes) => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if !text.contains("rdf:Description") {
                return Err("xmp_unrecognized".to_string());
            }
            let text = set_xmp_attr(&text, "xmp:Rating", &rating.to_string())
                .ok_or_else(|| "xmp_unrecognized".to_string())?;
            match label_change {
                None => text,
                Some("pick") => set_xmp_attr(&text, "xmp:Label", "Green")
                    .ok_or_else(|| "xmp_unrecognized".to_string())?,
                Some("reject") => set_xmp_attr(&text, "xmp:Label", "Red")
                    .ok_or_else(|| "xmp_unrecognized".to_string())?,
                Some(_) => {
                    // Explicit flag clear: drop only Green/Red.
                    let cur = xmp_attr(&text, "xmp:Label").unwrap_or_default();
                    if cur.eq_ignore_ascii_case("green")
                        || cur.eq_ignore_ascii_case("red")
                    {
                        set_xmp_attr(&text, "xmp:Label", "")
                            .ok_or_else(|| "xmp_unrecognized".to_string())?
                    } else {
                        text
                    }
                }
            }
        }
        None => fresh_xmp(mark, label_change),
    };
    let tmp = sidecar.with_extension(format!("xmp.tmp-{}", std::process::id()));
    fs::write(fs_path(&tmp), xml.as_bytes()).map_err(|_| "xmp_write_failed".to_string())?;
    // Rename over the target; Windows rename does not replace, so
    // remove-then-rename with the temp as the safety copy.
    let _ = fs::remove_file(fs_path(&sidecar));
    fs::rename(fs_path(&tmp), fs_path(&sidecar)).map_err(|_| {
        let _ = fs::remove_file(fs_path(&tmp));
        "xmp_write_failed".to_string()
    })
}
