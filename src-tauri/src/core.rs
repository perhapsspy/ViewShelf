//! Pure logic: name classification, natural ordering, folder classification.
//! Ported from the Electron version's src/lib/core.js. No external deps,
//! so it can be unit-tested standalone with `rustc --test core.rs`.

use std::cmp::Ordering;
use std::sync::OnceLock;

/* Diagnostic log sink. core/library code cannot call main.rs's
   log_line directly (the QA harness compiles core+db+library
   without main), so main registers its sanitizing logger here at
   startup and library code emits pre-sanitized-shape lines
   (stage/kind/format/dimensions only — never filenames or paths)
   through emit_log. No sink registered = no-op. */
static LOG_SINK: OnceLock<fn(&str)> = OnceLock::new();

pub fn set_log_sink(sink: fn(&str)) {
    let _ = LOG_SINK.set(sink);
}

pub fn emit_log(msg: &str) {
    if let Some(sink) = LOG_SINK.get() {
        sink(msg);
    }
}

pub const IMAGE_EXTS: &[&str] = &[
    ".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif", ".bmp", ".jfif", ".tif", ".tiff", ".jxl",
    // Camera HEIF (Nikon Z series writes .HIF; phones .heic/.heif).
    // Listed and paired like JPEG; decoding goes through the
    // Windows shell thumbnail provider (the image crate and
    // WebView2 have no HEIF decoder of their own), with an
    // explicit unsupported notice when that is unavailable.
    ".hif", ".heic", ".heif",
];
pub const HEIF_EXTS: &[&str] = &[".hif", ".heic", ".heif"];
pub const ARCHIVE_EXTS: &[&str] = &[
    ".zip", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".tar", ".cbt", ".tgz", ".txz", ".tbz2",
    ".tzst",
];
/// Compound archive extensions; checked before the single-extension list
/// so "book.tar.gz" is a tarball, not a plain ".gz".
pub const ARCHIVE_COMPOUND_EXTS: &[&str] = &[".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"];
/// Extensions that are never sniffed for an archive signature during a
/// library scan: images, documents (several are ZIP containers that
/// would otherwise masquerade as comic archives), media, executables.
pub const NON_ARCHIVE_EXTS: &[&str] = &[
    ".txt", ".md", ".pdf", ".epub", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".odt",
    ".ods", ".odp", ".hwp", ".hwpx", ".mp3", ".mp4", ".mkv", ".avi", ".mov", ".wmv", ".webm",
    ".wav", ".flac", ".ogg", ".m4a", ".exe", ".dll", ".msi", ".bat", ".cmd", ".sh", ".json",
    ".xml", ".html", ".htm", ".css", ".js", ".ini", ".log", ".nfo", ".sfv", ".par2", ".torrent",
    ".iso", ".img", ".dmg", ".apk", ".jar", ".db", ".sqlite", ".lnk", ".url", ".srt", ".ass",
    ".vtt", ".ttf", ".otf", ".woff", ".woff2",
    // Camera-card companions: XMP sidecars (one per photo —
    // sniffing each on a card was pure waste), Nikon volume
    // marker, video thumbnail companions.
    ".xmp", ".dsc", ".thm",
];
const SKIP_DIR_NAMES: &[&str] = &[
    "__macosx",
    "@eadir",
    ".git",
    "node_modules",
    "$recycle.bin",
    "system volume information",
];

pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) => name.get(i..).map(|s| s.to_lowercase()).unwrap_or_default(),
        None => String::new(),
    }
}

pub fn is_image_name(name: &str) -> bool {
    IMAGE_EXTS.contains(&ext_of(name).as_str())
}

pub fn is_heif_name(name: &str) -> bool {
    HEIF_EXTS.contains(&ext_of(name).as_str())
}

/// The rendered companion a camera writes beside a RAW file:
/// JPEG, or HEIF on bodies that offer RAW+HEIF (Nikon Z). A
/// same-stem companion is absorbed into the RAW item/page
/// instead of showing as a duplicate photo.
pub fn is_camera_pair_image_name(name: &str) -> bool {
    matches!(ext_of(name).as_str(), ".jpg" | ".jpeg" | ".jfif") || is_heif_name(name)
}

/// The archive extension of a name (compound-aware), lowercased,
/// e.g. ".tar.gz" for "book.TAR.GZ". None when not an archive name.
pub fn archive_ext_of(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    for ext in ARCHIVE_COMPOUND_EXTS {
        if lower.ends_with(ext) && lower.len() > ext.len() {
            return Some(ext.to_string());
        }
    }
    let ext = ext_of(name);
    if ARCHIVE_EXTS.contains(&ext.as_str()) {
        Some(ext)
    } else {
        None
    }
}

pub fn is_archive_name(name: &str) -> bool {
    archive_ext_of(name).is_some()
}

/// Text books: listed and read as text, never as archives (an
/// .epub/.docx/.hwpx is a ZIP, but its pages are chapters).
/// Legacy binary .doc/.hwp and .pdf are deliberately excluded.
pub fn is_text_book_name(name: &str) -> bool {
    matches!(ext_of(name).as_str(), ".epub" | ".txt" | ".docx" | ".hwpx")
}

/// Book-like documents this build deliberately does not read
/// (legacy binary DOC/HWP, PDF, office sheets/slides, e-book
/// formats without a parser). They are listed as unsupported
/// items with a reason instead of vanishing or blocking the
/// folder/archive that contains them.
pub fn is_pdf_name(name: &str) -> bool {
    ext_of(name) == ".pdf"
}

/// Video files: listed with a shell thumbnail, played by the OS
/// default player (never decoded in-app).
pub fn is_video_name(name: &str) -> bool {
    matches!(
        ext_of(name).as_str(),
        ".mp4" | ".mkv" | ".avi" | ".mov" | ".wmv" | ".webm" | ".m4v"
            | ".ts" | ".mpg" | ".mpeg" | ".flv"
    )
}

pub fn is_unsupported_book_name(name: &str) -> bool {
    matches!(
        ext_of(name).as_str(),
        ".doc" | ".hwp" | ".xls" | ".xlsx" | ".ppt" | ".pptx" | ".odt"
            | ".ods" | ".odp" | ".mobi" | ".azw" | ".azw3" | ".djvu"
    )
}

/// A text-book entry inside an archive (chapter candidate, same
/// role nested archives play for image books).
pub fn is_nested_text_name(entry_name: &str) -> bool {
    let base = entry_name.rsplit(['/', '\\']).next().unwrap_or(entry_name);
    is_text_book_name(base)
}

/// Display stem of an archive file name: archive extension stripped
/// (compound-aware). For signature-detected archives with a foreign
/// extension ("book.bin") the last extension is stripped instead.
pub fn archive_stem(name: &str) -> String {
    if let Some(ext) = archive_ext_of(name) {
        // ext is ASCII, but never slice blindly: a name whose lowercase
        // form changed byte length must not turn this into a panic.
        if let Some(stem) = name.get(..name.len().saturating_sub(ext.len())) {
            return stem.to_string();
        }
    }
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

/// True for names whose extension already settles the question during a
/// scan, so no header sniffing is needed (images + known documents).
pub fn is_known_non_archive_name(name: &str) -> bool {
    is_image_name(name) || NON_ARCHIVE_EXTS.contains(&ext_of(name).as_str())
}

/// An archive entry (inside another archive) that is itself a book:
/// archive extension, but not a split-volume fragment.
pub fn is_nested_archive_name(entry_name: &str) -> bool {
    let base = entry_name.rsplit(['/', '\\']).next().unwrap_or(entry_name);
    is_archive_name(base) && split_part_info(base).is_none()
}

pub fn is_skipped_name(name: &str) -> bool {
    // Skip known metadata/junk segments only. A leading "./" (some ZIP
    // writers prefix every entry with it) and dot-prefixed content
    // folders are real content, not junk: skipping them made whole
    // books read as "no images".
    name.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .any(|seg| {
            let lower = seg.to_lowercase();
            SKIP_DIR_NAMES.contains(&lower.as_str())
                || matches!(
                    lower.as_str(),
                    ".ds_store" | "thumbs.db" | "desktop.ini" | ".spotlight-v100"
                        | ".trashes" | ".fseventsd" | ".appledouble" | ".lsyncd"
                )
        })
}

#[derive(PartialEq)]
enum Chunk {
    Num(String),
    Str(String),
}

fn digit_value(c: char) -> Option<u32> {
    if c.is_ascii_digit() {
        Some(c as u32 - '0' as u32)
    } else if ('\u{ff10}'..='\u{ff19}').contains(&c) {
        Some(c as u32 - 0xff10) // fullwidth digits ０-９
    } else {
        None
    }
}

fn natural_chunks(s: &str) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_is_digit: Option<bool> = None;
    for c in s.chars() {
        let is_digit = digit_value(c).is_some();
        if current_is_digit == Some(is_digit) {
            if is_digit {
                current.push(char::from_digit(digit_value(c).unwrap(), 10).unwrap());
            } else {
                current.push(c);
            }
        } else {
            if let Some(was_digit) = current_is_digit {
                chunks.push(if was_digit {
                    Chunk::Num(std::mem::take(&mut current))
                } else {
                    Chunk::Str(std::mem::take(&mut current))
                });
            }
            current_is_digit = Some(is_digit);
            if is_digit {
                current.push(char::from_digit(digit_value(c).unwrap(), 10).unwrap());
            } else {
                current.push(c);
            }
        }
    }
    if let Some(was_digit) = current_is_digit {
        chunks.push(if was_digit { Chunk::Num(current) } else { Chunk::Str(current) });
    }
    chunks
}

/// Collation rank for Korean-locale ordering: Hangul before Latin,
/// other scripts after. Whitespace and common separators are ignored
/// for the primary comparison ("제 2 화" vs "제10화" must compare the
/// numbers, not the space), and only break exact ties.
fn char_rank(c: char) -> u8 {
    match c {
        '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7a3}' => 0,
        'a'..='z' | 'A'..='Z' => 1,
        _ => 2,
    }
}

fn compare_str_chunk(a: &str, b: &str) -> Ordering {
    let filtered = |s: &str| -> Vec<char> {
        s.chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-' | '.' | '·' | '~'))
            .collect()
    };
    let (fa, fb) = (filtered(a), filtered(b));
    for (x, y) in fa.iter().zip(fb.iter()) {
        let ord = char_rank(*x)
            .cmp(&char_rank(*y))
            .then_with(|| x.to_lowercase().cmp(y.to_lowercase()));
        if ord != Ordering::Equal {
            return ord;
        }
    }
    fa.len().cmp(&fb.len())
}

/// Natural sort comparator: "2화" < "10화", "page2" < "page10",
/// "제 2 화" < "제10화", fullwidth digits count as numbers, Hangul
/// sorts before Latin (Korean locale), case-insensitive with the
/// original string as final tie-break ("001" < "01" < "1").
pub fn natural_compare(a: &str, b: &str) -> Ordering {
    let ca = natural_chunks(a);
    let cb = natural_chunks(b);
    for (x, y) in ca.iter().zip(cb.iter()) {
        match (x, y) {
            (Chunk::Num(x), Chunk::Num(y)) => {
                let xt = x.trim_start_matches('0');
                let yt = y.trim_start_matches('0');
                // Compare by significant length, then lexicographically:
                // exact for arbitrarily long numbers.
                let ord = xt.len().cmp(&yt.len()).then_with(|| xt.cmp(yt));
                if ord != Ordering::Equal {
                    return ord;
                }
                if x.len() != y.len() {
                    return y.len().cmp(&x.len()); // 001 < 01 < 1
                }
            }
            (Chunk::Str(x), Chunk::Str(y)) => {
                let ord = compare_str_chunk(x, y);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Chunk::Num(_), Chunk::Str(_)) => return Ordering::Less,
            (Chunk::Str(_), Chunk::Num(_)) => return Ordering::Greater,
        }
    }
    ca.len().cmp(&cb.len()).then_with(|| a.cmp(b))
}

/// Compare relative paths segment by segment (nested image folders).
pub fn natural_path_compare(a: &str, b: &str) -> Ordering {
    let pa: Vec<&str> = a.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let pb: Vec<&str> = b.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    for (x, y) in pa.iter().zip(pb.iter()) {
        let ord = natural_compare(x, y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    pa.len().cmp(&pb.len())
}

/// Byte index of the bracket closing the leading tag group, or None.
/// Brackets inside the group are fine when balanced: "[xxx(yyx)] 제목"
/// and "[xxx (yyy)] 제목" both count. Unbalanced or mismatched
/// brackets ("[xxx(yyy] 제목") return None. Mirrors tagGroupEnd in
/// src/core.js.
fn tag_group_end(rest: &str) -> Option<usize> {
    let mut stack: Vec<char> = Vec::new();
    for (i, ch) in rest.char_indices() {
        match ch {
            '[' => stack.push(']'),
            '(' => stack.push(')'),
            '【' => stack.push('】'),
            ']' | ')' | '】' => {
                if stack.pop() != Some(ch) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(i);
                }
            }
            _ => {
                if stack.is_empty() {
                    return None;
                }
            }
        }
    }
    None
}

/// Parse leading bracket tags: "[작가] 제목", "(작가) 제목",
/// "[작가][장르] 제목", "【작가】 제목". Returns (tags, title).
/// A bracket group only counts as a tag when a non-empty title follows,
/// so "[작가]" alone or "제목 [부제]" are left untouched.
pub fn parse_name_tags(name: &str) -> (Vec<String>, String) {
    let mut tags = Vec::new();
    let mut rest = name.trim();
    loop {
        let Some(end) = tag_group_end(rest) else { break };
        let open_len = rest.chars().next().map(char::len_utf8).unwrap_or(0);
        let close_len = rest[end..].chars().next().map(char::len_utf8).unwrap_or(0);
        let Some(inner) = rest.get(open_len..end).map(str::trim) else { break };
        let Some(after) = rest.get(end + close_len..).map(str::trim_start) else {
            break;
        };
        if inner.is_empty() || after.is_empty() {
            break;
        }
        tags.push(inner.to_string());
        rest = after;
    }
    if tags.is_empty() {
        (tags, name.trim().to_string())
    } else {
        (tags, rest.to_string())
    }
}

/// Sort key for library items: title (tags excluded) first, then tags,
/// then the full name. "[작가] 제목 2" sorts with "제목 10", not by 작가.
pub fn title_sort_compare(a: &str, b: &str) -> Ordering {
    let (tags_a, title_a) = parse_name_tags(a);
    let (tags_b, title_b) = parse_name_tags(b);
    natural_compare(&title_a, &title_b)
        .then_with(|| natural_compare(&tags_a.join(" "), &tags_b.join(" ")))
        .then_with(|| a.cmp(b))
}

/// Author-grouping sort: tags first, then title.
// Mirrored in src/core.js for the frontend sort; the Rust copy is
// kept under unit test so both implementations stay in sync.
#[cfg_attr(not(test), allow(dead_code))]
pub fn author_sort_compare(a: &str, b: &str) -> Ordering {
    let (tags_a, title_a) = parse_name_tags(a);
    let (tags_b, title_b) = parse_name_tags(b);
    natural_compare(&tags_a.join(" "), &tags_b.join(" "))
        .then_with(|| natural_compare(&title_a, &title_b))
        .then_with(|| a.cmp(b))
}

/// Structure of image entries inside an archive.
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveStructure {
    /// Common wrapper prefix stripped for display ("" when none),
    /// always ending in '/' when non-empty.
    pub strip_prefix: String,
    /// (entry prefix incl. strip_prefix, display name, page count).
    /// Empty when the archive is a single book.
    pub chapters: Vec<(String, String, usize)>,
}

/// Detect wrapper folders and chapter subfolders in archive entries.
/// - "책/001.jpg", "책/002.jpg"        -> wrapper "책/" stripped, one book
/// - "01화/001.jpg", "02화/001.jpg"    -> two chapters
/// - "책/01화/001.jpg", "책/02화/..."  -> wrapper stripped, two chapters
/// - direct images present             -> one book (no chapter split)
pub fn analyze_archive_structure(names: &[String]) -> ArchiveStructure {
    let segments: Vec<Vec<&str>> = names
        .iter()
        .map(|n| n.split('/').filter(|s| !s.is_empty()).collect())
        .collect();
    // Strip repeated single-wrapper prefixes.
    let mut depth = 0usize;
    loop {
        if segments.is_empty()
            || !segments.iter().all(|s| s.len() > depth + 1)
        {
            break;
        }
        let first = segments[0][depth];
        if segments.iter().all(|s| s[depth] == first) {
            depth += 1;
        } else {
            break;
        }
    }
    let strip_prefix = if depth > 0 && !segments.is_empty() {
        format!("{}/", segments[0][..depth].join("/"))
    } else {
        String::new()
    };
    // Chapter split only when no image sits directly at the (stripped) top.
    let mut groups: Vec<(String, usize)> = Vec::new();
    let mut has_direct = false;
    for segs in &segments {
        if segs.len() == depth + 1 {
            has_direct = true;
            break;
        }
        let name = segs[depth].to_string();
        match groups.iter_mut().find(|(g, _)| *g == name) {
            Some((_, count)) => *count += 1,
            None => groups.push((name, 1)),
        }
    }
    let chapters = if !has_direct && groups.len() >= 2 {
        groups.sort_by(|a, b| title_sort_compare(&a.0, &b.0));
        groups
            .into_iter()
            .map(|(name, count)| (format!("{strip_prefix}{name}/"), name, count))
            .collect()
    } else {
        Vec::new()
    };
    ArchiveStructure { strip_prefix, chapters }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderKind {
    Book,
    Container,
    Mixed,
    Empty,
}

#[derive(Default, Clone, Copy)]
pub struct FolderCounts {
    pub direct_images: usize,
    pub child_books: usize,
    pub child_containers: usize,
}

/// Decide what a folder is from counts gathered by the scanner.
pub fn classify_folder(c: FolderCounts) -> FolderKind {
    let has_children = c.child_books > 0 || c.child_containers > 0;
    if c.direct_images > 0 && has_children {
        FolderKind::Mixed
    } else if c.direct_images > 0 {
        FolderKind::Book
    } else if has_children {
        FolderKind::Container
    } else {
        FolderKind::Empty
    }
}

/// FNV-1a 64-bit hash, hex encoded. Used for cache directory keys.
pub fn fnv1a_hex(data: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/* ---------------- archive format signatures ---------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Rar,
    SevenZip,
    Gzip,
    Xz,
    Bzip2,
    Zstd,
    Tar,
}

/// Identify an archive from its leading bytes, regardless of extension.
/// `header` may be as short as 8 bytes (library-scan sniffing); tar
/// detection needs the "ustar" magic at offset 257, so it only fires
/// when at least 265 bytes are supplied (open/resolve path).
pub fn sniff_format(header: &[u8]) -> Option<ArchiveFormat> {
    let starts = |magic: &[u8]| header.len() >= magic.len() && &header[..magic.len()] == magic;
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") || starts(b"PK\x07\x08") {
        return Some(ArchiveFormat::Zip);
    }
    if starts(b"Rar!\x1a\x07") {
        return Some(ArchiveFormat::Rar);
    }
    if starts(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        return Some(ArchiveFormat::SevenZip);
    }
    if starts(&[0x1f, 0x8b]) {
        return Some(ArchiveFormat::Gzip);
    }
    if starts(&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]) {
        return Some(ArchiveFormat::Xz);
    }
    if header.len() >= 4 && &header[..3] == b"BZh" && (b'1'..=b'9').contains(&header[3]) {
        return Some(ArchiveFormat::Bzip2);
    }
    if starts(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Some(ArchiveFormat::Zstd);
    }
    if header.len() >= 265 && &header[257..262] == b"ustar" {
        return Some(ArchiveFormat::Tar);
    }
    None
}

/// Format implied by a file/entry name, when the name says so.
/// Split first parts resolve through their inner extension
/// ("book.7z.001" -> SevenZip, "book.part1.rar" -> Rar).
pub fn format_from_name(name: &str) -> Option<ArchiveFormat> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let ext = match archive_ext_of(base) {
        Some(ext) => ext,
        None => {
            let info = split_part_info(base)?;
            // "book.7z.001": look at the name under the numeric suffix.
            let inner = base.get(..base.len().saturating_sub(4))?;
            if info.kind == SplitKind::Numeric {
                return format_from_name(inner);
            }
            return None;
        }
    };
    Some(match ext.as_str() {
        ".zip" | ".cbz" => ArchiveFormat::Zip,
        ".rar" | ".cbr" => ArchiveFormat::Rar,
        ".7z" | ".cb7" => ArchiveFormat::SevenZip,
        ".tar" | ".cbt" => ArchiveFormat::Tar,
        ".tgz" | ".tar.gz" => ArchiveFormat::Gzip,
        ".txz" | ".tar.xz" => ArchiveFormat::Xz,
        ".tbz2" | ".tar.bz2" => ArchiveFormat::Bzip2,
        ".tzst" | ".tar.zst" => ArchiveFormat::Zstd,
        _ => return None,
    })
}

/* ---------------- split (multi-volume) archives ---------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitKind {
    /// "book.part1.rar" / ".part01.rar" / ".part001.rar" (also .zip/.7z)
    Part,
    /// Old-style RAR continuation: "book.r00", "book.r01", ...
    /// ("book.rar" itself is the first volume when present.)
    OldRar,
    /// Generic numbered split: "book.001", "book.7z.001", "book.zip.001"
    Numeric,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitInfo {
    pub kind: SplitKind,
    /// 1-based volume index. For OldRar, ".r00" is index 2 because
    /// "book.rar" (when present) is volume 1; a lone ".r00" set is
    /// re-based by the caller once siblings are known.
    pub index: u32,
    /// Grouping key shared by every volume of the set (lowercased).
    pub group_key: String,
    /// Display stem with the split suffix removed ("book").
    pub stem: String,
    /// Archive extension of the set (".rar", ".7z", ...), "" if unknown.
    pub archive_ext: String,
}

fn trailing_digits(s: &str) -> usize {
    s.bytes().rev().take_while(|b| b.is_ascii_digit()).count()
}

/// Classify a file name as one volume of a split archive set.
pub fn split_part_info(name: &str) -> Option<SplitInfo> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);

    // NOTE: indices must come from `base` itself, never from a
    // lowercased copy — lowercasing can change byte length (e.g. 'İ'),
    // and slicing `base` at a lowercased index panics on non-ASCII
    // names. That bug made every Korean title ending in digits
    // unopenable and emptied library scans (v1.1.0 regression).
    if let Some(dot) = base.rfind('.') {
        let ext_owned = base[dot..].to_lowercase();
        let ext = ext_owned.as_str();
        // "book.partN.rar" (also .zip/.7z/.cbz/.cbr/.cb7)
        if matches!(ext, ".rar" | ".zip" | ".7z" | ".cbz" | ".cbr" | ".cb7") {
            let before = &base[..dot];
            let digits = trailing_digits(before);
            if digits > 0 {
                let part_at = before.len() - digits;
                // ".part" is 5 ASCII bytes; get() keeps this panic-free
                // when the bytes before the digits are a multibyte char.
                let is_part = part_at >= 5
                    && before
                        .get(part_at - 5..part_at)
                        .map(|s| s.eq_ignore_ascii_case(".part"))
                        .unwrap_or(false);
                if is_part {
                    let index: u32 = before[part_at..].parse().ok()?;
                    if index == 0 {
                        return None;
                    }
                    let stem = before.get(..part_at - 5)?.to_string();
                    if stem.is_empty() {
                        return None;
                    }
                    return Some(SplitInfo {
                        kind: SplitKind::Part,
                        index,
                        group_key: format!("{}\u{1}part{ext}", stem.to_lowercase()),
                        stem,
                        archive_ext: ext.to_string(),
                    });
                }
            }
        }
        // Old-style RAR: "book.r00" .. "book.r99"
        if ext.len() == 4
            && ext.starts_with(".r")
            && ext.get(2..).map(|t| t.bytes().all(|b| b.is_ascii_digit())).unwrap_or(false)
        {
            let stem = base[..dot].to_string();
            if stem.is_empty() {
                return None;
            }
            let n: u32 = ext.get(2..)?.parse().ok()?;
            return Some(SplitInfo {
                kind: SplitKind::OldRar,
                index: n + 2,
                group_key: format!("{}\u{1}oldrar", stem.to_lowercase()),
                stem,
                archive_ext: ".rar".to_string(),
            });
        }
        // Generic numeric split: "book.001", "book.7z.001", "book.zip.001"
        if ext.len() == 4
            && ext.get(1..).map(|t| t.bytes().all(|b| b.is_ascii_digit())).unwrap_or(false)
        {
            let index: u32 = ext.get(1..)?.parse().ok()?;
            if index == 0 {
                return None;
            }
            let inner = &base[..dot];
            if inner.is_empty() {
                return None;
            }
            let (stem, archive_ext) = match archive_ext_of(inner) {
                Some(e) => (archive_stem(inner), e),
                None => (inner.to_string(), String::new()),
            };
            return Some(SplitInfo {
                kind: SplitKind::Numeric,
                index,
                group_key: format!("{}\u{1}num", inner.to_lowercase()),
                stem,
                archive_ext,
            });
        }
    }
    None
}

/// Candidate first-volume file names for a split part, most likely
/// first. The caller checks which candidate actually exists.
/// "book.part03.rar" -> ["book.part01.rar"] (digit width preserved);
/// "book.r05" -> ["book.rar", "book.r00"]; "book.7z.003" -> ["book.7z.001"].
pub fn first_part_candidates(name: &str) -> Vec<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let Some(info) = split_part_info(base) else {
        return Vec::new();
    };
    match info.kind {
        SplitKind::Part => {
            let Some(dot) = base.rfind('.') else { return Vec::new() };
            let before = &base[..dot];
            let digits = trailing_digits(before);
            let width = digits.max(1);
            vec![format!(
                "{}{:0width$}{}",
                before.get(..before.len() - digits).unwrap_or(before),
                1,
                &base[dot..],
                width = width
            )]
        }
        SplitKind::OldRar => {
            vec![format!("{}.rar", info.stem), format!("{}.r00", info.stem)]
        }
        SplitKind::Numeric => {
            vec![format!(
                "{}.001",
                base.get(..base.len().saturating_sub(4)).unwrap_or(base)
            )]
        }
    }
}

/// True when this volume is certainly the first of its set.
/// OldRar ".r00" is only first when no "book.rar" sibling exists,
/// which needs filesystem knowledge, so it reports false here.
pub fn is_first_part(name: &str) -> bool {
    match split_part_info(name) {
        Some(info) => info.kind != SplitKind::OldRar && info.index == 1,
        None => false,
    }
}

/* ---------------- ZIP filename encoding detection ----------------
   Legacy ZIPs store entry names as raw bytes in the creator's locale
   encoding (CP949 / Shift-JIS / GBK) with no UTF-8 flag. The library
   decodes the names with each candidate encoding and keeps the
   decoding that scores best here. Script purity alone cannot separate
   CP949 from GBK (each decodes the other's bytes into plausible
   characters), so common-character bonuses carry the decision:
   real filenames use common syllables/kanji, cross-decoded gibberish
   mostly does not. */

const COMMON_HANGUL: &str = "이그에를한수하다의가로으로으로에서와과도은는이다있다없다되다사람우리저것들때문지금까지대한통해위해주고싶다\
제화권페이지표지제목작가완결번외단행본연재최신업데이트이미지파일책만화소설이야기사랑세계시간마음생각친구가족학교선생님학생\
오늘내일어제지금여기저기어디무엇어떻게왜정말너무많이조금다시먼저나중함께혼자같이모든다른같은새로운큰작은좋은나쁜예쁜\
남자여자아이어른청년소년소녀왕자공주기사마법전투모험여행도시마을집방문창하늘바다산강숲꽃나무동물고양이강아지새물고기\
봄여름가을겨울아침점심저녁밤낮태양달별구름비눈바람불빛어둠소리목소리노래그림사진영화음악게임학교시험공부일회사돈가격";
const COMMON_HAN: &str = "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面而方后多定行学法所民得经十三之进着等部度家电力里如水化高自二理起小物现实加量都两体制机当使点从业本去把性好应开它合还因由其些然前外天政四日那社义事平形相全表间样与关各重新线内数正心反你明看原又么利比或但质气第向道命此变条只没结解问意建月公无系军很情者最立代想已通并提直题党程展五果料象员革位入常文总次品式活设及管特件长求老头基资边流路级少图山统接知较将组见计别她手角期根论运农指几九区强放决西被干做必战先回则任取据处队南给色光门即保治北造百规热领七海口东导器压志世金增争济阶油思术极交受联什认六共权收证改清己美再采转更单风切打白教速花带安场身车例真务具万每目至达走积示议声报斗完类八离华名确才科张信马节话米整空元况今集温传土许步群广石记需段研界拉林律叫且究观越织装影算低持音众书布复容儿须际商非验连断深难近矿千周委素技备半办青省列习响约支般史感劳便团往酸历市克何除消构府称太准精值号率族维划选标写存候毛亲快效斯院查江型眼王按格养易置派层片始却专状育厂京识适属圆包火住调满县局照参红细引听该铁价严龙飞";

fn is_hangul_syllable(c: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&c)
}
fn is_kana(c: char) -> bool {
    ('\u{3040}'..='\u{30ff}').contains(&c)
}
fn is_han(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3400}'..='\u{4dbf}').contains(&c)
}

/// Score one decoded entry name as a filename in its presumed language.
/// `had_errors` is the decoder's replacement-character signal.
pub fn score_decoded_name(s: &str, had_errors: bool) -> i32 {
    let mut score = if had_errors { -25 } else { 0 };
    for c in s.chars() {
        score += match c {
            '\u{fffd}' => -12,
            c if c.is_control() => -12,
            c if is_hangul_syllable(c) => {
                if COMMON_HANGUL.contains(c) { 5 } else { 2 }
            }
            c if is_kana(c) => 6, // kana is an unambiguous Japanese signal
            c if is_han(c) => {
                if COMMON_HAN.contains(c) { 5 } else { 2 }
            }
            // Halfwidth katakana: classic mojibake residue.
            '\u{ff66}'..='\u{ff9f}' => -3,
            // Private-use / compatibility junk from cross-decoding.
            '\u{e000}'..='\u{f8ff}' => -6,
            c if c.is_ascii_alphanumeric() => 1,
            ' ' | '.' | '_' | '-' | '(' | ')' | '[' | ']' | '/' | '\\' | '+' | '&' | '\'' | ','
            | '!' | '~' | '#' => 1,
            c if c.is_alphabetic() => 1,
            _ => 0,
        };
    }
    score
}

/* ---------------- ComicInfo.xml ---------------- */

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ComicMetadata {
    pub title: Option<String>,
    pub series: Option<String>,
    pub writer: Option<String>,
    pub number: Option<String>,
    pub volume: Option<String>,
}

impl ComicMetadata {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.series.is_none()
            && self.writer.is_none()
            && self.number.is_none()
            && self.volume.is_none()
    }
}

fn xml_unescape(s: &str) -> String {
    // Longest real entity is "&#x10FFFF;" (10 chars). Capping the
    // ';' search window keeps a hostile ComicInfo full of '&' with
    // no ';' from turning this into an O(n^2) scan.
    const MAX_ENTITY_LEN: usize = 12;
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        // Byte-window search (';' is ASCII, so no char-boundary issue).
        let window = &tail.as_bytes()[..tail.len().min(MAX_ENTITY_LEN + 2)];
        let Some(semi) = window.iter().position(|&b| b == b';') else {
            // Not an entity: emit '&' literally and move one char on.
            out.push('&');
            rest = tail.get(1..).unwrap_or("");
            continue;
        };
        let Some(entity) = tail.get(1..semi) else { out.push_str(tail); return out; };
        let decoded: Option<String> = match entity {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(entity.get(2..).unwrap_or(""), 16).ok().and_then(char::from_u32).map(String::from)
            }
            _ if entity.starts_with('#') => {
                entity.get(1..).unwrap_or("").parse::<u32>().ok().and_then(char::from_u32).map(String::from)
            }
            _ => None,
        };
        match decoded {
            Some(d) => {
                out.push_str(&d);
                rest = tail.get(semi + 1..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = tail.get(1..).unwrap_or("");
            }
        }
    }
    out.push_str(rest);
    out
}

/// Case-insensitive (ASCII) search for `<prefix` where prefix is a tag
/// name; returns the byte index of '<'. Works on the original string:
/// lowercasing the whole document and reusing its indices panics when
/// a character's lowercase form has a different byte length ('İ').
fn find_tag(xml: &str, from: usize, prefix: &str) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = xml.get(i + 1..)?;
            if rest.len() >= prefix.len()
                && rest
                    .get(..prefix.len())
                    .map(|s| s.eq_ignore_ascii_case(prefix))
                    .unwrap_or(false)
            {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// Text of the first `<tag>...</tag>` (case-insensitive, exact tag name
/// so `<Series>` never matches `<SeriesGroup>`), CDATA unwrapped.
fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let mut from = 0usize;
    loop {
        let at = find_tag(xml, from, tag)?;
        let after = at + 1 + tag.len();
        let boundary = xml.get(after..)?.chars().next()?;
        if boundary == '>' || boundary.is_whitespace() {
            let gt = xml.get(after..)?.find('>')? + after;
            if xml.get(..gt).map(|s| s.ends_with('/')).unwrap_or(false) {
                return None; // self-closing: empty value
            }
            let close_prefix = format!("/{tag}");
            let end = find_tag(xml, gt + 1, &close_prefix)?;
            let inner = xml.get(gt + 1..end)?.trim();
            let inner = inner
                .strip_prefix("<![CDATA[")
                .and_then(|s| s.strip_suffix("]]>"))
                .map(|s| s.trim())
                .unwrap_or(inner);
            let text = xml_unescape(inner).trim().to_string();
            return if text.is_empty() { None } else { Some(text) };
        }
        from = after;
    }
}

/// Parse the display fields out of a ComicInfo.xml document.
/// Returns None when none of the fields carry a value.
pub fn parse_comic_info(xml: &str) -> Option<ComicMetadata> {
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let meta = ComicMetadata {
        title: xml_tag_text(xml, "Title"),
        series: xml_tag_text(xml, "Series"),
        writer: xml_tag_text(xml, "Writer").or_else(|| xml_tag_text(xml, "Penciller")),
        number: xml_tag_text(xml, "Number"),
        volume: xml_tag_text(xml, "Volume"),
    };
    if meta.is_empty() {
        None
    } else {
        Some(meta)
    }
}

pub fn is_comic_info_name(entry_name: &str) -> bool {
    entry_name
        .rsplit(['/', '\\'])
        .next()
        .map(|b| b.eq_ignore_ascii_case("comicinfo.xml"))
        .unwrap_or(false)
}

/* ---------------- Windows path-segment safety ---------------- */

/// True when a path segment ends in a dot or space. Win32 strips
/// trailing dots/spaces per component, so ".. ", "...", "foo. "
/// silently resolve to a different name than the one spelled —
/// the classic safe-join / delete-path bypass. Exact "." and ".."
/// also match; callers that tolerate those spellings exempt them
/// explicitly before asking.
pub fn segment_has_trailing_dot_or_space(segment: &str) -> bool {
    segment.ends_with('.') || segment.ends_with(' ')
}

/// True when any segment of `path` (either separator) carries a
/// trailing dot/space, exempting the exact "." segment. ".." is
/// NOT exempted here: it ends in a dot, so it reports true, which
/// is what destructive-path validation wants.
pub fn path_has_trailing_dot_or_space_segment(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|seg| seg != "." && segment_has_trailing_dot_or_space(seg))
}

/// True for Windows device-namespace paths: `\\.\...` (device
/// namespace, incl. `\\.\C:\...` and `\\.\GLOBALROOT\...`) and
/// `\\?\GLOBALROOT\...`. These reach devices / the object
/// manager, never a book folder, and must not be treated as UNC
/// or verbatim file paths. Ordinary `\\?\C:\...` and
/// `\\?\UNC\...` verbatim paths are not device paths.
pub fn is_device_namespace_path(path: &str) -> bool {
    let norm = path.replace('/', "\\").to_lowercase();
    norm.starts_with("\\\\.\\")
        || norm == "\\\\."
        || norm.starts_with("\\\\?\\globalroot\\")
        || norm == "\\\\?\\globalroot"
}

/* ---------------- Windows long paths ---------------- */

/// Apply the `\\?\` extended-length prefix when a Windows path exceeds
/// the classic MAX_PATH comfort zone (>240 chars). Pure string logic so
/// it is unit-testable anywhere; the caller only uses the result for
/// filesystem/process arguments, never for display. Relative paths and
/// already-prefixed paths pass through unchanged.
pub fn windows_long_path(path: &str) -> String {
    if path.chars().count() <= 240 || path.starts_with("\\\\?\\") {
        return path.to_string();
    }
    // Device-namespace paths must never be rewritten into the
    // verbatim-UNC form (\\.\C:\x -> \\?\UNC\.\C:\x would
    // change what the path reaches). Likewise, prefixing a path
    // whose segments Win32 would normalize ("." / ".." / trailing
    // dot-or-space) changes its meaning: under \\?\ those
    // segments are literal names. Leave such paths unprefixed —
    // MAX_PATH may reject them, but they never open a different
    // file than the one spelled.
    if is_device_namespace_path(path)
        || path
            .split(['/', '\\'])
            .any(|seg| seg == "." || seg == ".." || segment_has_trailing_dot_or_space(seg))
    {
        return path.to_string();
    }
    let normalized = path.replace('/', "\\");
    if let Some(unc) = normalized.strip_prefix("\\\\") {
        return format!("\\\\?\\UNC\\{unc}");
    }
    let bytes = normalized.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'\\' {
        return format!("\\\\?\\{normalized}");
    }
    path.to_string()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_unescape_entities_and_bomb() {
        assert_eq!(xml_unescape("a &amp; b &lt;x&gt; &#65; &#x42;"), "a & b <x> A B");
        assert_eq!(xml_unescape("no entities"), "no entities");
        assert_eq!(xml_unescape("a & b"), "a & b");
        assert_eq!(xml_unescape("&unknown;"), "&unknown;");
        // Entity bomb: many '&' with no ';' must stay linear and literal.
        let bomb = "&".repeat(100_000);
        assert_eq!(xml_unescape(&bomb), bomb);
        let bomb2 = "&amp".repeat(50_000);
        assert_eq!(xml_unescape(&bomb2).len(), bomb2.len());
    }

    #[test]
    fn natural_order_numbers() {
        assert_eq!(natural_compare("2화", "10화"), Ordering::Less);
        assert_eq!(natural_compare("page10", "page2"), Ordering::Greater);
        assert_eq!(natural_compare("001", "01"), Ordering::Less);
        assert_eq!(natural_compare("01", "1"), Ordering::Less);
        assert_eq!(natural_compare("a", "A"), Ordering::Greater);
        assert_eq!(natural_compare("vol2", "vol2"), Ordering::Equal);
    }

    #[test]
    fn natural_path_order() {
        assert_eq!(natural_path_compare("1/2.jpg", "1/10.jpg"), Ordering::Less);
        assert_eq!(natural_path_compare("2/a.jpg", "10/a.jpg"), Ordering::Less);
    }

    #[test]
    fn classification() {
        assert!(is_image_name("a.JPG"));
        assert!(is_archive_name("a.cbz"));
        assert!(is_skipped_name("__MACOSX/x.jpg"));
        assert!(is_skipped_name(".DS_Store"));
        assert!(!is_skipped_name("1권.zip"));
        assert!(!is_skipped_name("./001.jpg"));
        assert!(!is_skipped_name(".book/001.jpg"));
        assert!(!is_skipped_name(".제목.zip"));
        assert_eq!(
            classify_folder(FolderCounts { direct_images: 3, child_books: 0, child_containers: 0 }),
            FolderKind::Book
        );
        assert_eq!(
            classify_folder(FolderCounts { direct_images: 3, child_books: 1, child_containers: 0 }),
            FolderKind::Mixed
        );
        assert_eq!(
            classify_folder(FolderCounts { direct_images: 0, child_books: 2, child_containers: 0 }),
            FolderKind::Container
        );
        assert_eq!(classify_folder(FolderCounts::default()), FolderKind::Empty);
    }

    #[test]
    fn natural_order_mixed() {
        // Spaces/separators must not defeat number comparison.
        assert_eq!(natural_compare("제 2 화", "제10화"), Ordering::Less);
        assert_eq!(natural_compare("제2화", "제 10 화"), Ordering::Less);
        assert_eq!(natural_compare("vol_2", "vol-10"), Ordering::Less);
        assert_eq!(natural_compare("1권 2화", "1권 10화"), Ordering::Less);
        assert_eq!(natural_compare("2권 1화", "10권 1화"), Ordering::Less);
        // Leading zeros: value first, then width.
        assert_eq!(natural_compare("009", "010"), Ordering::Less);
        assert_eq!(natural_compare("page007", "page7"), Ordering::Less);
        assert_eq!(natural_compare("page7", "page007"), Ordering::Greater);
        // Fullwidth digits are numbers.
        assert_eq!(natural_compare("２화", "１０화"), Ordering::Less);
        // Hangul before Latin (Korean locale), case-insensitive.
        assert_eq!(natural_compare("가나다", "abc"), Ordering::Less);
        assert_eq!(natural_compare("abc", "가나다"), Ordering::Greater);
        assert_eq!(natural_compare("Apple2", "apple10"), Ordering::Less);
        assert_eq!(natural_compare("a", "A"), Ordering::Greater); // stable tie-break
        // Number before letters at the same position.
        assert_eq!(natural_compare("2화", "가화"), Ordering::Less);
        // Long numbers compare exactly.
        assert_eq!(
            natural_compare("p99999999999999999999", "p100000000000000000000"),
            Ordering::Less
        );
        let mut names = vec!["제10화", "제2화", "제1화", "제 20 화", "제3화"];
        names.sort_by(|a, b| natural_compare(a, b));
        assert_eq!(names, vec!["제1화", "제2화", "제3화", "제10화", "제 20 화"]);
    }

    #[test]
    fn name_tags() {
        assert_eq!(
            parse_name_tags("[작가] 제목 01"),
            (vec!["작가".to_string()], "제목 01".to_string())
        );
        assert_eq!(
            parse_name_tags("(작가명) 제목"),
            (vec!["작가명".to_string()], "제목".to_string())
        );
        assert_eq!(
            parse_name_tags("[작가][장르] 제목 2"),
            (vec!["작가".to_string(), "장르".to_string()], "제목 2".to_string())
        );
        assert_eq!(
            parse_name_tags("【작가】제목"),
            (vec!["작가".to_string()], "제목".to_string())
        );
        // Balanced brackets inside a tag, with or without a space.
        assert_eq!(
            parse_name_tags("[xxx(yyx)] xxxx"),
            (vec!["xxx(yyx)".to_string()], "xxxx".to_string())
        );
        assert_eq!(
            parse_name_tags("[xxx (yyy)] xxxx"),
            (vec!["xxx (yyy)".to_string()], "xxxx".to_string())
        );
        assert_eq!(
            parse_name_tags("(xxx[yyy]) 제목"),
            (vec!["xxx[yyy]".to_string()], "제목".to_string())
        );
        assert_eq!(
            parse_name_tags("[xxx (yyy)][장르] 제목"),
            (
                vec!["xxx (yyy)".to_string(), "장르".to_string()],
                "제목".to_string()
            )
        );
        // Unbalanced inner brackets, or no title after: not a tag.
        assert_eq!(
            parse_name_tags("[xxx(yyy] 제목"),
            (vec![], "[xxx(yyy] 제목".to_string())
        );
        assert_eq!(
            parse_name_tags("[xxx (yyy)]"),
            (vec![], "[xxx (yyy)]".to_string())
        );
        // No title after the bracket, or bracket not at the front: not a tag.
        assert_eq!(parse_name_tags("[작가]"), (vec![], "[작가]".to_string()));
        assert_eq!(
            parse_name_tags("제목 [부제]"),
            (vec![], "제목 [부제]".to_string())
        );
        assert_eq!(parse_name_tags("제목 01"), (vec![], "제목 01".to_string()));
        // Title sort ignores tags; author sort groups by tag.
        assert_eq!(title_sort_compare("[작가] 제목 2", "제목 10"), Ordering::Less);
        assert_eq!(title_sort_compare("[나작가] 가", "[가작가] 나"), Ordering::Less);
        assert_eq!(author_sort_compare("[나작가] 가", "[가작가] 나"), Ordering::Greater);
        assert_eq!(author_sort_compare("[작가] 제목 2", "[작가] 제목 10"), Ordering::Less);
    }

    #[test]
    fn archive_structure() {
        let v = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Single wrapper folder: stripped, one book.
        let st = analyze_archive_structure(&v(&["책/001.jpg", "책/002.jpg"]));
        assert_eq!(st.strip_prefix, "책/");
        assert!(st.chapters.is_empty());
        // Double wrapper.
        let st = analyze_archive_structure(&v(&["a/b/001.jpg", "a/b/002.jpg"]));
        assert_eq!(st.strip_prefix, "a/b/");
        assert!(st.chapters.is_empty());
        // Chapter subfolders.
        let st = analyze_archive_structure(&v(&[
            "01화/001.jpg", "01화/002.jpg", "02화/001.jpg", "10화/001.jpg",
        ]));
        assert_eq!(st.strip_prefix, "");
        assert_eq!(
            st.chapters,
            vec![
                ("01화/".to_string(), "01화".to_string(), 2),
                ("02화/".to_string(), "02화".to_string(), 1),
                ("10화/".to_string(), "10화".to_string(), 1),
            ]
        );
        // Wrapper + chapters.
        let st = analyze_archive_structure(&v(&[
            "책/01화/001.jpg", "책/02화/001.jpg", "책/02화/002.jpg",
        ]));
        assert_eq!(st.strip_prefix, "책/");
        assert_eq!(st.chapters.len(), 2);
        assert_eq!(st.chapters[1].0, "책/02화/");
        // Direct images: one book, no split.
        let st = analyze_archive_structure(&v(&["001.jpg", "002.jpg", "부록/001.jpg"]));
        assert!(st.chapters.is_empty());
        // Plain book.
        let st = analyze_archive_structure(&v(&["001.jpg", "002.jpg"]));
        assert_eq!(st.strip_prefix, "");
        assert!(st.chapters.is_empty());
    }

    #[test]
    fn hash_stable() {
        assert_eq!(fnv1a_hex("abc"), fnv1a_hex("abc"));
        assert_ne!(fnv1a_hex("abc"), fnv1a_hex("abd"));
    }
    #[test]
    fn archive_names_and_stems() {
        assert!(is_archive_name("book.cb7"));
        assert!(is_archive_name("book.cbt"));
        assert!(is_archive_name("book.tar.gz"));
        assert!(is_archive_name("book.TGZ"));
        assert!(is_archive_name("book.tar.zst"));
        assert!(!is_archive_name("book.gz"));
        assert!(!is_archive_name("book.zipx"));
        assert_eq!(archive_ext_of("book.tar.xz").as_deref(), Some(".tar.xz"));
        assert_eq!(archive_stem("book.tar.gz"), "book");
        assert_eq!(archive_stem("[작가] 제목.cbz"), "[작가] 제목");
        assert_eq!(archive_stem("book.bin"), "book");
        assert_eq!(archive_stem("book"), "book");
        assert!(is_image_name("page.jxl"));
        assert!(is_known_non_archive_name("doc.epub"));
        assert!(is_known_non_archive_name("page.jpg"));
        assert!(!is_known_non_archive_name("book.bin"));
        assert!(!is_known_non_archive_name("book"));
        assert!(is_nested_archive_name("chapters/01.cbz"));
        assert!(is_nested_archive_name("01.tar.gz"));
        assert!(!is_nested_archive_name("01.part1.rar"));
        assert!(!is_nested_archive_name("001.jpg"));
    }

    #[test]
    fn signature_sniffing() {
        assert_eq!(sniff_format(b"PK\x03\x04rest"), Some(ArchiveFormat::Zip));
        assert_eq!(sniff_format(b"PK\x05\x06rest"), Some(ArchiveFormat::Zip));
        assert_eq!(sniff_format(b"Rar!\x1a\x07\x00\x00"), Some(ArchiveFormat::Rar));
        assert_eq!(sniff_format(b"Rar!\x1a\x07\x01\x00"), Some(ArchiveFormat::Rar));
        assert_eq!(
            sniff_format(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 0, 4]),
            Some(ArchiveFormat::SevenZip)
        );
        assert_eq!(sniff_format(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0]), Some(ArchiveFormat::Gzip));
        assert_eq!(
            sniff_format(&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0, 0]),
            Some(ArchiveFormat::Xz)
        );
        assert_eq!(sniff_format(b"BZh9...."), Some(ArchiveFormat::Bzip2));
        assert_eq!(sniff_format(b"BZh0...."), None);
        assert_eq!(
            sniff_format(&[0x28, 0xb5, 0x2f, 0xfd, 0, 0]),
            Some(ArchiveFormat::Zstd)
        );
        // Tar needs the ustar magic at offset 257: invisible in 8 bytes.
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(sniff_format(&tar), Some(ArchiveFormat::Tar));
        assert_eq!(sniff_format(&tar[..8]), None);
        assert_eq!(sniff_format(b"\xff\xd8\xff\xe0jpeg"), None);
        assert_eq!(sniff_format(b""), None);
        assert_eq!(format_from_name("book.cb7"), Some(ArchiveFormat::SevenZip));
        assert_eq!(format_from_name("book.tar.bz2"), Some(ArchiveFormat::Bzip2));
        assert_eq!(format_from_name("book.7z.001"), Some(ArchiveFormat::SevenZip));
        assert_eq!(format_from_name("book.001"), None);
    }

    #[test]
    fn split_patterns() {
        let p = split_part_info("book.part1.rar").unwrap();
        assert_eq!((p.kind, p.index, p.stem.as_str()), (SplitKind::Part, 1, "book"));
        let p = split_part_info("[작가] 제목.part03.rar").unwrap();
        assert_eq!(p.index, 3);
        assert_eq!(p.stem, "[작가] 제목");
        assert_eq!(first_part_candidates("book.part03.rar"), vec!["book.part01.rar"]);
        assert_eq!(first_part_candidates("book.part3.rar"), vec!["book.part1.rar"]);
        assert_eq!(first_part_candidates("book.part003.rar"), vec!["book.part001.rar"]);
        assert!(is_first_part("book.part01.rar"));
        assert!(!is_first_part("book.part02.rar"));
        // Same set groups together regardless of case.
        assert_eq!(
            split_part_info("Book.part1.rar").unwrap().group_key,
            split_part_info("book.part2.rar").unwrap().group_key
        );

        let p = split_part_info("book.r00").unwrap();
        assert_eq!((p.kind, p.index), (SplitKind::OldRar, 2));
        assert_eq!(
            first_part_candidates("book.r05"),
            vec!["book.rar".to_string(), "book.r00".to_string()]
        );
        assert!(!is_first_part("book.r00")); // depends on book.rar sibling

        let p = split_part_info("book.7z.002").unwrap();
        assert_eq!((p.kind, p.index, p.stem.as_str(), p.archive_ext.as_str()),
                   (SplitKind::Numeric, 2, "book", ".7z"));
        assert_eq!(first_part_candidates("book.7z.002"), vec!["book.7z.001"]);
        let p = split_part_info("book.001").unwrap();
        assert_eq!((p.stem.as_str(), p.archive_ext.as_str()), ("book", ""));
        assert!(is_first_part("book.001"));

        assert!(split_part_info("book.rar").is_none());
        assert!(split_part_info("001.jpg").is_none());
        assert!(split_part_info("book.part0.rar").is_none());
        assert!(split_part_info("book.000").is_none());
        assert!(split_part_info("chapter.1").is_none());
    }

    #[test]
    fn encoding_scores() {
        // Real decodings beat cross-decoded gibberish.
        assert!(score_decoded_name("페이지 001.jpg", false)
            > score_decoded_name("其捞瘤 001.jpg", false));
        assert!(score_decoded_name("第1话 封面.jpg", false)
            > score_decoded_name("뒤1뺐 룐충.jpg", false));
        assert!(score_decoded_name("ページ001.jpg", false)
            > score_decoded_name("儁乕僕001.jpg", false));
        assert!(score_decoded_name("제1화 표지.jpg", false)
            > score_decoded_name("力1拳 钎瘤.jpg", false));
        // Decoder errors and replacement chars are heavily penalized.
        assert!(score_decoded_name("페이지.jpg", true)
            < score_decoded_name("페이지.jpg", false));
        assert!(score_decoded_name("\u{fffd}\u{fffd}.jpg", false) < 0);
        assert!(score_decoded_name("001.jpg", false) > 0);
    }

    #[test]
    fn comic_info_parsing() {
        let xml = r#"<?xml version="1.0"?>
<ComicInfo><Title>제목 &amp; 부제</Title><Series>시리즈</Series>
<SeriesGroup>그룹</SeriesGroup><Number>3</Number><Volume>1</Volume>
<Writer>작가</Writer><PageCount>20</PageCount></ComicInfo>"#;
        let meta = parse_comic_info(xml).unwrap();
        assert_eq!(meta.title.as_deref(), Some("제목 & 부제"));
        assert_eq!(meta.series.as_deref(), Some("시리즈")); // not SeriesGroup
        assert_eq!(meta.writer.as_deref(), Some("작가"));
        assert_eq!(meta.number.as_deref(), Some("3"));
        assert_eq!(meta.volume.as_deref(), Some("1"));
        // CDATA, entities, case-insensitivity, empty tags.
        let xml = "<comicinfo><title><![CDATA[A <B>]]></title><writer></writer>\
                   <number>&#51;</number></comicinfo>";
        let meta = parse_comic_info(xml).unwrap();
        assert_eq!(meta.title.as_deref(), Some("A <B>"));
        assert_eq!(meta.writer, None);
        assert_eq!(meta.number.as_deref(), Some("3"));
        assert!(parse_comic_info("<ComicInfo></ComicInfo>").is_none());
        assert!(parse_comic_info("not xml").is_none());
        assert!(is_comic_info_name("book/ComicInfo.xml"));
        assert!(!is_comic_info_name("ComicInfo.xml.bak"));
    }

    #[test]
    fn long_paths() {
        let short = r"C:\books\제목.zip";
        assert_eq!(windows_long_path(short), short);
        let long = format!(r"C:\books\{}\제목.zip", "가".repeat(240));
        assert_eq!(windows_long_path(&long), format!(r"\\?\{long}"));
        let unc = format!(r"\\server\share\{}\제목.zip", "a".repeat(240));
        assert_eq!(
            windows_long_path(&unc),
            format!(r"\\?\UNC\server\share\{}\제목.zip", "a".repeat(240))
        );
        let already = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(windows_long_path(&already), already);
        let relative = format!(r"books\{}\제목.zip", "a".repeat(300));
        assert_eq!(windows_long_path(&relative), relative);
        // Device namespace: never rewritten to verbatim-UNC form.
        let device = format!(r"\\.\C:\books\{}\제목.zip", "a".repeat(240));
        assert_eq!(windows_long_path(&device), device);
        let globalroot = format!(r"\\?\GLOBALROOT\Device\{}", "a".repeat(240));
        assert_eq!(windows_long_path(&globalroot), globalroot);
        // Segments Win32 would normalize: prefixing would change
        // the target, so the path stays unprefixed.
        for seg in [".. ", "...", "foo. ", "foo.", ".", ".."] {
            let p = format!(r"C:\books\{seg}\{}\제목.zip", "a".repeat(240));
            assert_eq!(windows_long_path(&p), p, "{seg:?}");
        }
    }

    #[test]
    fn device_namespace_and_trailing_segments() {
        for p in [
            r"\\.\C:\books\x.zip",
            r"\\.\GLOBALROOT\Device\HarddiskVolume1\x",
            r"\\?\GLOBALROOT\Device\x",
            "//./C:/books/x.zip",
            "//?/globalroot/Device/x",
        ] {
            assert!(is_device_namespace_path(p), "{p}");
        }
        for p in [
            r"C:\books\x.zip",
            r"\\?\C:\books\x.zip",
            r"\\?\UNC\server\share\x.zip",
            r"\\server\share\x.zip",
        ] {
            assert!(!is_device_namespace_path(p), "{p}");
        }
        assert!(path_has_trailing_dot_or_space_segment(r"C:\books\.. \x.zip"));
        assert!(path_has_trailing_dot_or_space_segment(r"C:\books\...\x.zip"));
        assert!(path_has_trailing_dot_or_space_segment("/tmp/foo. /x.zip"));
        assert!(path_has_trailing_dot_or_space_segment(r"C:\books\..\x.zip"));
        assert!(!path_has_trailing_dot_or_space_segment(r"C:\books\.\x.zip"));
        assert!(!path_has_trailing_dot_or_space_segment(r"C:\books\제목 1권.zip"));
    }
    #[test]
    fn korean_digit_names_do_not_panic() {
        // v1.1.0 regression corpus: Korean titles ending in digits made
        // split_part_info slice inside a Hangul syllable and panic,
        // breaking both opening and library scans.
        for name in [
            "벙어리123.zip",
            "제목1.zip",
            "제목12.cbz",
            "가1.rar",
            "한글제목2024.7z",
            "[작가] 제목3.zip",
            "(작가) 제목 10권2.zip",
            "벙어리123.part1.rar",
            "제목.part02.rar",
            "제목2.r00",
            "제목2.001",
            "제목2.7z.001",
            "123제목.zip",
            "제목１２３.zip",
            "😀제목123.zip",
            "제목😀123.zip",
            "İ제목123.zip",
            "제목İ123.ZIP",
            "Ｋ제목123.zip",
        ] {
            let _ = split_part_info(name);
            let _ = first_part_candidates(name);
            let _ = is_first_part(name);
            let _ = archive_stem(name);
            let _ = archive_ext_of(name);
            let _ = ext_of(name);
            let _ = parse_name_tags(name);
            let _ = format_from_name(name);
            let _ = is_nested_archive_name(name);
        }
        assert!(split_part_info("벙어리123.zip").is_none());
        assert!(split_part_info("제목1.zip").is_none());
        let p = split_part_info("벙어리123.part1.rar").unwrap();
        assert_eq!(p.stem, "벙어리123");
        assert_eq!(first_part_candidates("제목.part02.rar"), vec!["제목.part01.rar"]);
        // Length-changing lowercase before the extension must not
        // misalign indices (İ -> i̇ expands, Ｋ -> k shrinks).
        assert!(split_part_info("İ123.zip").is_none());
        assert_eq!(archive_stem("İ제목123.zip"), "İ제목123");
    }

    #[test]
    fn comic_info_length_changing_lowercase() {
        // 'İ' lowercases to two chars; indices from a lowercased copy
        // used to panic/misalign when applied to the original XML.
        let xml = "<ComicInfo><Title>İstanbul İ</Title><Series>İ시리즈</Series></ComicInfo>";
        let meta = parse_comic_info(xml).unwrap();
        assert_eq!(meta.title.as_deref(), Some("İstanbul İ"));
        assert_eq!(meta.series.as_deref(), Some("İ시리즈"));
        let xml = "<ComicInfo><Writer>Ｋ작가</Writer></ComicInfo>";
        assert_eq!(parse_comic_info(xml).unwrap().writer.as_deref(), Some("Ｋ작가"));
    }

    /// Deterministic pseudo-random Unicode fuzz: parser functions must
    /// never panic on arbitrary filenames / entry names / XML.
    #[test]
    fn unicode_fuzz_no_panic() {
        // xorshift64, fixed seed: reproducible corpus.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        const POOL: &[char] = &[
            '가', '벙', '제', '목', '화', '권', '作', '家', '第', '話', 'あ', 'ア', '한',
            'a', 'Z', 'İ', 'ı', 'Ｋ', 'ß', 'ﬀ', 'ﬀ', 'é', 'Ω', 'Ж', '😀', '🎉',
            '0', '1', '9', '１', '２', '.', ' ', '_', '-', '(', ')', '[', ']', '【', '】',
            '/', '\\', '&', ';', '#', '<', '>', '=', '"', '\'', 'p', 'a', 'r', 't',
        ];
        const SUFFIXES: &[&str] = &[
            ".zip", ".cbz", ".rar", ".7z", ".part1.rar", ".part02.zip", ".r00", ".001",
            ".7z.001", ".tar.gz", ".jpg", ".webp", "", ".", "..zip",
        ];
        let mut cases = 0usize;
        for _ in 0..20_000 {
            let len = (next() % 24) as usize;
            let mut name: String = (0..len)
                .map(|_| POOL[(next() as usize) % POOL.len()])
                .collect();
            name.push_str(SUFFIXES[(next() as usize) % SUFFIXES.len()]);
            let _ = split_part_info(&name);
            let _ = first_part_candidates(&name);
            let _ = is_first_part(&name);
            let _ = archive_stem(&name);
            let _ = archive_ext_of(&name);
            let _ = ext_of(&name);
            let _ = parse_name_tags(&name);
            let _ = format_from_name(&name);
            let _ = is_nested_archive_name(&name);
            let _ = is_skipped_name(&name);
            let _ = is_image_name(&name);
            let _ = is_archive_name(&name);
            let _ = score_decoded_name(&name, false);
            let _ = natural_compare(&name, "제목10.zip");
            let _ = title_sort_compare(&name, "[작가] 제목2.zip");
            let _ = author_sort_compare(&name, "제목2.zip");
            let xml = format!("<ComicInfo><Title>{name}</Title></ComicInfo>");
            let _ = parse_comic_info(&xml);
            let _ = parse_comic_info(&name);
            cases += 1;
        }
        assert_eq!(cases, 20_000);
    }

    #[test]
    fn filename_matrix_no_panic() {
        // Curated matrix: scripts x decorations x numeric shapes.
        let stems = [
            "제목", "벙어리", "第1話", "タイトル", "标题", "Title", "😀😀", "제 목",
            "[작가] 제목", "(작가) 제목", "【作家】題名", "제목 (완결)", "제목[부제]",
            "123", "001", "제1화", "1화", "vol.2", "İSTANBUL", "ＫＫＫ",
        ];
        let tails = ["", "1", "12", "123", " 1", " 10권", "１２", "😀", " part1", ".part1"];
        let exts = [".zip", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".tar.gz", ".001", ".r00"];
        let mut cases = 0usize;
        for stem in stems {
            for tail in tails {
                for ext in exts {
                    let name = format!("{stem}{tail}{ext}");
                    let _ = split_part_info(&name);
                    let _ = first_part_candidates(&name);
                    let _ = archive_stem(&name);
                    let _ = parse_name_tags(&name);
                    let _ = format_from_name(&name);
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 20 * 10 * 9);
    }
}
