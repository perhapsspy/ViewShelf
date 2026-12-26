//! EPUB/TXT text books (v2.7.0). EPUB is parsed as a ZIP: container
//! -> OPF manifest/spine -> XHTML chapters stripped to plain text.
//! Nothing from the book is ever rendered as HTML, so scripts and
//! external resources cannot run or load by construction. TXT bytes
//! are decoded (UTF-8/UTF-16 BOM, UTF-8 validity, else CP949) and
//! split into chapters by headings or size.

use super::*;

pub(crate) const MAX_TEXT_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CHAPTER_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CHAPTERS: usize = 2000;
/// Cumulative budget for one text book: every chapter/section byte
/// read (EPUB spine, DOCX document, HWPX sections) is charged
/// against it, and the book is refused once the total would pass
/// it. Per-chapter caps alone allowed 2000 x 8MB of decompression
/// (and a spine repeating one idref thousands of times).
pub(crate) const MAX_TOTAL_TEXT_BYTES: u64 = 96 * 1024 * 1024;
/// Embedded-cover ceiling (EPUB cover, DOCX thumbnail, HWPX
/// preview): the thumbnail pipeline never displays more than this.
pub(crate) const MAX_TEXT_COVER_BYTES: u64 = 16 * 1024 * 1024;

/// Charge `bytes` against a running total; Err once over budget.
fn charge_budget(spent: &mut u64, bytes: u64, budget: u64) -> Result<(), String> {
    *spent = spent.saturating_add(bytes);
    if *spent > budget {
        return Err("본문이 너무 커서 열지 않았어.".to_string());
    }
    Ok(())
}

fn read_entry_capped(
    archive: &Path,
    entry: &ZipEntryInfo,
    cap: u64,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<u8>> {
    if entry.size > cap || entry.encrypted {
        return None;
    }
    let mut out = Vec::with_capacity(entry.size as usize);
    zip_extract_entry(archive, entry, None, &mut out, cancelled).ok()?;
    Some(out)
}

fn xml_attr(tag: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pat = format!("{attr}={quote}");
        if let Some(i) = tag.find(&pat) {
            let rest = &tag[i + pat.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(decode_entities(&rest[..end]));
            }
        }
    }
    None
}

/// All start-tags with the given local name (namespace prefix ignored).
fn xml_tags<'a>(xml: &'a str, local: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;
    while let Some(rel) = xml[i..].find('<') {
        let start = i + rel;
        let Some(end_rel) = xml[start..].find('>') else { break };
        let tag = &xml[start..start + end_rel + 1];
        i = start + end_rel + 1;
        if tag.starts_with("</") || tag.starts_with("<!") || tag.starts_with("<?") {
            continue;
        }
        let name: String = tag[1..]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
            .collect();
        let local_name = name.rsplit(':').next().unwrap_or(&name);
        if local_name.eq_ignore_ascii_case(local) {
            out.push(tag);
        }
        if i >= bytes.len() {
            break;
        }
    }
    out
}

/// Text content of the first element with the given local name.
fn xml_element_text(xml: &str, local: &str) -> Option<String> {
    // ASCII case-insensitive search on the original: lowercasing
    // first shifts byte indices for chars like 'İ'.
    fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
        let (h, n) = (haystack.as_bytes(), needle.as_bytes());
        if n.is_empty() || h.len() < n.len() { return None; }
        h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
    }
    for prefix in ["", "dc:"] {
        let open = format!("<{prefix}{local}");
        if let Some(i) = find_ci(xml, &open) {
            let after = &xml[i..];
            let gt = after.find('>')?;
            if after[..gt].ends_with('/') {
                continue;
            }
            let close = format!("</{prefix}{local}>");
            if let Some(end) = find_ci(&xml[i + gt..], &close) {
                let text = strip_tags(&after[gt + 1..gt + end]);
                let text = text.trim().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

pub(crate) fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        // Bounded window: an unbounded find(';') over '&'-repeated
        // input is O(n^2) and uncancellable.
        let window = &tail.as_bytes()[..tail.len().min(13)];
        let Some(semi) = window.iter().position(|&b| b == b';') else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..semi];
        let decoded: Option<String> = match entity {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            "nbsp" => Some("\u{00a0}".into()),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32)
                .map(|c| c.to_string()),
        };
        match decoded {
            Some(d) => out.push_str(&d),
            None => out.push_str(&tail[..semi + 1]),
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// XHTML -> plain text. Script/style/head blocks are dropped whole;
/// block elements become line breaks. The result is only ever shown
/// as text nodes, never parsed as markup.
pub(crate) fn strip_tags(html: &str) -> String {
    let mut rest = html.to_string();
    // ASCII case-insensitive search on the original string:
    // lowercasing first shifts byte indices for chars like 'İ'
    // whose lowercase form has a different byte length.
    fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
        let h = haystack.as_bytes();
        let n = needle.as_bytes();
        if n.is_empty() || h.len() < n.len() {
            return None;
        }
        h.windows(n.len())
            .position(|w| w.eq_ignore_ascii_case(n))
    }
    for block in ["script", "style", "head"] {
        let open = format!("<{block}");
        let close = format!("</{block}>");
        let mut out = String::with_capacity(rest.len());
        let mut cur = 0usize;
        while let Some(rel) = find_ascii_ci(&rest[cur..], &open) {
            let i = cur + rel;
            out.push_str(&rest[cur..i]);
            match find_ascii_ci(&rest[i..], &close) {
                Some(end) => cur = i + end + close.len(),
                None => { cur = rest.len(); break; }
            }
        }
        out.push_str(&rest[cur..]);
        rest = out;
    }
    let mut out = String::with_capacity(rest.len());
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tag = String::new();
            for tc in chars.by_ref() {
                if tc == '>' { break; }
                tag.push(tc);
            }
            let name: String = tag.trim_start_matches('/')
                .chars().take_while(|c| c.is_alphanumeric())
                .collect::<String>().to_lowercase();
            if matches!(name.as_str(),
                "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                | "tr" | "blockquote" | "section" | "article" | "hr") {
                out.push('\n');
            }
        } else {
            out.push(c);
        }
    }
    let decoded = decode_entities(&out);
    let mut lines: Vec<&str> = Vec::new();
    let mut blank_run = 0;
    for line in decoded.lines() {
        let line = line.trim();
        if line.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() { lines.push(""); }
        } else {
            blank_run = 0;
            lines.push(line);
        }
    }
    while lines.last() == Some(&"") { lines.pop(); }
    lines.join("\n")
}

pub(crate) fn join_href_for_test(base_dir: &str, href: &str) -> String {
    join_href(base_dir, href)
}

fn join_href(base_dir: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let href = percent_decode(href);
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').collect()
    };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = if bytes[i] == b'%' && i + 2 < bytes.len() {
            // Byte-level hex: slicing &str here panics when the
            // two bytes after '%' split a multi-byte char.
            let digit = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            match (digit(bytes[i + 1]), digit(bytes[i + 2])) {
                (Some(hi), Some(lo)) => Some(hi * 16 + lo),
                _ => None,
            }
        } else {
            None
        };
        if let Some(v) = hex {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) struct EpubParts {
    pub(crate) chapters: Vec<(String, String)>, // (title, text)
    pub(crate) metadata: Option<Metadata>,
    pub(crate) cover_entry: Option<String>,
}

fn parse_epub(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<EpubParts, String> {
    parse_epub_budget(path, cancelled, MAX_TOTAL_TEXT_BYTES)
}

pub(crate) fn parse_epub_budget(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
    budget: u64,
) -> Result<EpubParts, String> {
    let zip = parse_zip(path).map_err(|_| "EPUB을 읽지 못했어.".to_string())?;
    let by_name: HashMap<String, &ZipEntryInfo> = zip
        .entries
        .iter()
        .map(|e| (entry_norm(&e.name), e))
        .collect();
    let read = |name: &str, cap: u64| -> Option<Vec<u8>> {
        by_name
            .get(name)
            .and_then(|e| read_entry_capped(path, e, cap, cancelled))
    };
    let container = read("META-INF/container.xml", 1024 * 1024)
        .ok_or("EPUB 구조를 찾지 못했어.")?;
    let container = String::from_utf8_lossy(&container);
    let opf_path = xml_tags(&container, "rootfile")
        .first()
        .and_then(|tag| xml_attr(tag, "full-path"))
        .ok_or("EPUB 구조를 찾지 못했어.")?;
    let opf = read(&entry_norm(&opf_path), 4 * 1024 * 1024)
        .ok_or("EPUB 목차를 읽지 못했어.")?;
    let opf = String::from_utf8_lossy(&opf).into_owned();
    let opf_dir = match opf_path.rfind('/') {
        Some(i) => opf_path[..i].to_string(),
        None => String::new(),
    };
    // manifest: id -> (href, media-type, properties)
    let mut manifest: HashMap<String, (String, String, String)> = HashMap::new();
    for tag in xml_tags(&opf, "item") {
        if let (Some(id), Some(href)) = (xml_attr(tag, "id"), xml_attr(tag, "href")) {
            manifest.insert(
                id,
                (
                    join_href(&opf_dir, &href),
                    xml_attr(tag, "media-type").unwrap_or_default(),
                    xml_attr(tag, "properties").unwrap_or_default(),
                ),
            );
        }
    }
    // Spine idrefs deduplicated (first occurrence wins): a spine
    // repeating one chapter thousands of times must not multiply
    // the decompression work or the book.
    let mut seen_idrefs = std::collections::HashSet::new();
    let spine: Vec<String> = xml_tags(&opf, "itemref")
        .iter()
        .filter_map(|tag| xml_attr(tag, "idref"))
        .filter(|id| {
            manifest
                .get(id)
                .map(|(_, mt, _)| mt.contains("html"))
                .unwrap_or(false)
        })
        .filter(|id| seen_idrefs.insert(id.clone()))
        .collect();
    if spine.is_empty() {
        return Err("EPUB 본문을 찾지 못했어.".to_string());
    }
    // TOC titles: EPUB3 nav first, then NCX.
    let mut toc_titles: HashMap<String, String> = HashMap::new();
    let nav_href = manifest
        .values()
        .find(|(_, _, props)| props.split_whitespace().any(|p| p == "nav"))
        .map(|(href, _, _)| href.clone());
    if let Some(nav) = nav_href.and_then(|h| read(&h, 4 * 1024 * 1024)) {
        let nav = String::from_utf8_lossy(&nav);
        let nav_dir = nav_href_dir(&manifest);
        for chunk in nav.split("<a ").skip(1).chain(nav.split("<a\n").skip(1)) {
            let Some(gt) = chunk.find('>') else { continue };
            let Some(href) = xml_attr(&format!("<a {}", &chunk[..gt]), "href") else {
                continue;
            };
            let Some(end) = chunk[gt..].find("</a>") else { continue };
            let title = strip_tags(&chunk[gt + 1..gt + end]);
            let title = title.trim().to_string();
            if !title.is_empty() {
                toc_titles
                    .entry(join_href(&nav_dir, &href))
                    .or_insert(title);
            }
        }
    }
    if toc_titles.is_empty() {
        let ncx_href = manifest
            .values()
            .find(|(_, mt, _)| mt.contains("ncx"))
            .map(|(href, _, _)| href.clone());
        if let Some(ncx) = ncx_href.and_then(|h| read(&h, 4 * 1024 * 1024)) {
            let ncx = String::from_utf8_lossy(&ncx);
            for point in ncx.split("<navPoint").skip(1) {
                let title = xml_element_text(point, "text");
                let src = xml_tags(point, "content")
                    .first()
                    .and_then(|tag| xml_attr(tag, "src"));
                if let (Some(title), Some(src)) = (title, src) {
                    toc_titles
                        .entry(join_href(&opf_dir, &src))
                        .or_insert(title);
                }
            }
        }
    }
    let mut chapters = Vec::new();
    let mut spent: u64 = 0;
    for id in spine.iter().take(MAX_CHAPTERS) {
        if cancelled() {
            return Err("취소됨".to_string());
        }
        let Some((href, _, _)) = manifest.get(id) else { continue };
        // Charge the declared size before decompressing anything:
        // over-budget books are refused, not partially read.
        if let Some(entry) = by_name.get(href) {
            charge_budget(&mut spent, entry.size, budget)?;
        }
        let Some(bytes) = read(href, MAX_CHAPTER_BYTES) else { continue };
        let html = String::from_utf8_lossy(&bytes);
        let text = strip_tags(&html);
        if text.trim().is_empty() {
            continue;
        }
        let title = toc_titles
            .get(href)
            .cloned()
            .or_else(|| {
                text.lines()
                    .next()
                    .filter(|l| l.chars().count() <= 80)
                    .map(|l| l.to_string())
            })
            .unwrap_or_else(|| format!("{}장", chapters.len() + 1));
        chapters.push((title, text));
    }
    if chapters.is_empty() {
        return Err("EPUB 본문이 비어 있어.".to_string());
    }
    let cover_id = xml_tags(&opf, "meta")
        .iter()
        .find(|tag| xml_attr(tag, "name").as_deref() == Some("cover"))
        .and_then(|tag| xml_attr(tag, "content"));
    let cover_entry = cover_id
        .and_then(|id| manifest.get(&id).map(|(href, _, _)| href.clone()))
        .or_else(|| {
            manifest
                .values()
                .find(|(_, mt, props)| {
                    mt.starts_with("image/")
                        && props.split_whitespace().any(|p| p == "cover-image")
                })
                .map(|(href, _, _)| href.clone())
        });
    let metadata = Metadata {
        title: xml_element_text(&opf, "title"),
        series: None,
        writer: xml_element_text(&opf, "creator"),
        number: None,
        volume: None,
    };
    Ok(EpubParts {
        chapters,
        metadata: (metadata.title.is_some() || metadata.writer.is_some())
            .then_some(metadata),
        cover_entry,
    })
}

fn nav_href_dir(manifest: &HashMap<String, (String, String, String)>) -> String {
    manifest
        .values()
        .find(|(_, _, props)| props.split_whitespace().any(|p| p == "nav"))
        .and_then(|(href, _, _)| href.rfind('/').map(|i| href[..i].to_string()))
        .unwrap_or_default()
}

/// Embedded EPUB cover image bytes, for the thumbnail pipeline.
pub(crate) fn epub_cover_bytes(path: &Path, cancelled: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    let zip = parse_zip(path).ok()?;
    let by_name: HashMap<String, &ZipEntryInfo> = zip
        .entries
        .iter()
        .map(|e| (entry_norm(&e.name), e))
        .collect();
    let container = by_name
        .get("META-INF/container.xml")
        .and_then(|e| read_entry_capped(path, e, 1024 * 1024, cancelled))?;
    let container = String::from_utf8_lossy(&container);
    let opf_path = xml_tags(&container, "rootfile")
        .first()
        .and_then(|tag| xml_attr(tag, "full-path"))?;
    let opf = by_name
        .get(&entry_norm(&opf_path))
        .and_then(|e| read_entry_capped(path, e, 4 * 1024 * 1024, cancelled))?;
    let opf = String::from_utf8_lossy(&opf);
    let opf_dir = match opf_path.rfind('/') {
        Some(i) => opf_path[..i].to_string(),
        None => String::new(),
    };
    let mut manifest: HashMap<String, (String, String, String)> = HashMap::new();
    for tag in xml_tags(&opf, "item") {
        if let (Some(id), Some(href)) = (xml_attr(tag, "id"), xml_attr(tag, "href")) {
            manifest.insert(
                id,
                (
                    join_href(&opf_dir, &href),
                    xml_attr(tag, "media-type").unwrap_or_default(),
                    xml_attr(tag, "properties").unwrap_or_default(),
                ),
            );
        }
    }
    let cover_id = xml_tags(&opf, "meta")
        .iter()
        .find(|tag| xml_attr(tag, "name").as_deref() == Some("cover"))
        .and_then(|tag| xml_attr(tag, "content"));
    let cover_href = cover_id
        .and_then(|id| manifest.get(&id).map(|(href, _, _)| href.clone()))
        .or_else(|| {
            manifest
                .values()
                .find(|(_, mt, props)| {
                    mt.starts_with("image/")
                        && props.split_whitespace().any(|p| p == "cover-image")
                })
                .map(|(href, _, _)| href.clone())
        })?;
    by_name
        .get(&cover_href)
        .and_then(|e| read_entry_capped(path, e, MAX_TEXT_COVER_BYTES, cancelled))
}

/// Embedded cover/thumbnail bytes for a text book file, by format:
/// EPUB cover image, DOCX docProps/thumbnail.*, HWPX
/// Preview/PrvImage.*. Fixed entry names only, size-capped; TXT
/// has none. Nothing here follows relationships or external refs.
pub(crate) fn text_cover_bytes(
    path: &Path,
    ext: &str,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<u8>> {
    match ext {
        ".epub" => epub_cover_bytes(path, cancelled),
        ".docx" | ".hwpx" => {
            let zip = parse_zip(path).ok()?;
            let prefixes: &[&str] = if ext == ".docx" {
                &["docProps/thumbnail."]
            } else {
                &["Preview/PrvImage."]
            };
            let entry = zip.entries.iter().find(|e| {
                let norm = entry_norm(&e.name);
                prefixes.iter().any(|p| norm.starts_with(p))
                    && is_image_name(&norm)
            })?;
            read_entry_capped(path, entry, MAX_TEXT_COVER_BYTES, cancelled)
        }
        _ => None,
    }
}

/// Decode TXT bytes: BOMs first, then valid UTF-8, else CP949
/// (EUC-KR superset). Japanese Shift-JIS text without BOM would be
/// misread as CP949; Korean is the primary case here.
pub(crate) fn decode_text_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let (text, _, _) = encoding_rs::UTF_16LE.decode(bytes);
        // UTF_16LE.decode handles a BE BOM by swapping per spec.
        return text.into_owned();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    let (text, _, _) = encoding_rs::EUC_KR.decode(bytes);
    text.into_owned()
}

fn is_chapter_heading(line: &str) -> bool {
    let line = line.trim();
    if line.is_empty() || line.chars().count() > 60 {
        return false;
    }
    let lower = line.to_lowercase();
    if lower.starts_with("chapter ") || lower.starts_with("prologue")
        || lower.starts_with("epilogue")
    {
        return true;
    }
    if ["프롤로그", "에필로그", "서장", "종장", "외전"]
        .iter()
        .any(|k| line.starts_with(k))
    {
        return true;
    }
    // 제12장 / 제 3 화 / 12장 / 3화 style headings.
    let body = line.strip_prefix('제').unwrap_or(line).trim_start();
    let digits: usize = body.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = body[digits..].trim_start();
        if rest.starts_with(['장', '화', '부', '권', '편']) {
            return true;
        }
    }
    false
}

/// Split TXT into (title, text) chapters by headings; without enough
/// headings, chunk by size at paragraph boundaries.
pub(crate) fn split_text_chapters(text: &str) -> Vec<(String, String)> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut title = String::new();
    let mut body = String::new();
    let mut headings = 0;
    for line in normalized.lines() {
        // Cap during construction: a heading-per-line TXT must not
        // build an unbounded chapter vector before truncation.
        if is_chapter_heading(line) && chapters.len() < MAX_CHAPTERS {
            headings += 1;
            if !body.trim().is_empty() {
                chapters.push((
                    if title.is_empty() { "시작".into() } else { title.clone() },
                    body.trim().to_string(),
                ));
            }
            title = line.trim().to_string();
            body = String::new();
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    if !body.trim().is_empty() || chapters.is_empty() {
        chapters.push((
            if title.is_empty() { "본문".into() } else { title },
            body.trim().to_string(),
        ));
    }
    if headings >= 2 {
        return chapters.into_iter().take(MAX_CHAPTERS).collect();
    }
    // No usable headings: re-chunk the whole text by size.
    let full = normalized.trim();
    if full.chars().count() <= 12000 {
        return vec![("본문".into(), full.to_string())];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;
    for para in full.split("\n") {
        current.push_str(para);
        current.push('\n');
        current_chars += para.chars().count() + 1;
        if current_chars >= 12000 {
            out.push((format!("{}장", out.len() + 1), current.trim().to_string()));
            current = String::new();
            current_chars = 0;
            if out.len() >= MAX_CHAPTERS {
                break;
            }
        }
    }
    if !current.trim().is_empty() {
        out.push((format!("{}장", out.len() + 1), current.trim().to_string()));
    }
    out
}

/* ---------------- DOCX / HWPX (ZIP + XML) ----------------
   Body text only, extracted from fixed entry names: DOCX
   word/document.xml, HWPX Contents/section<N>.xml. Relationships
   are never followed, external resources never fetched, macros
   (word/vbaProject.bin) and embedded objects are never read —
   the result is plain text nodes, same as EPUB. Entry sizes are
   charged against the same total budget as EPUB chapters. */

/// Plain text from one Office-XML body document. Only `<*:t>` text
/// runs contribute; paragraphs become line breaks, table cells
/// tabs, rows line breaks. Field instructions (instrText) and
/// deleted text (delText) are different local names, so they are
/// excluded by construction.
fn office_xml_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 2);
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    let mut in_text = false;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let Some(end_rel) = xml[i..].find('>') else { break };
            let tag = &xml[i + 1..i + end_rel];
            i += end_rel + 1;
            let closing = tag.starts_with('/');
            let self_closing = tag.ends_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
                .collect();
            let local = name.rsplit(':').next().unwrap_or(&name);
            match local {
                "t" if !self_closing => in_text = !closing,
                "p" if closing => out.push('\n'),
                "tab" if !closing => out.push('\t'),
                "br" | "cr" | "lineBreak" if !closing => out.push('\n'),
                "tc" if closing => out.push('\t'),
                "tr" if closing => out.push('\n'),
                _ => {}
            }
        } else {
            let next = xml[i..].find('<').map(|r| i + r).unwrap_or(bytes.len());
            if in_text {
                out.push_str(&decode_entities(&xml[i..next]));
            }
            i = next;
        }
    }
    // Collapse the blank-line runs paragraph markup produces.
    let mut lines: Vec<&str> = Vec::new();
    let mut blank_run = 0usize;
    for line in out.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push("");
            }
        } else {
            blank_run = 0;
            lines.push(line);
        }
    }
    while lines.last() == Some(&"") {
        lines.pop();
    }
    lines.join("\n")
}

fn zip_entry_map<'a>(zip: &'a ZipArchive) -> HashMap<String, &'a ZipEntryInfo> {
    zip.entries
        .iter()
        .map(|e| (entry_norm(&e.name), e))
        .collect()
}

/// DOCX/HWPX -> (chapters, metadata). `ext` is ".docx" or ".hwpx".
pub(crate) fn parse_office_text(
    path: &Path,
    ext: &str,
    cancelled: &dyn Fn() -> bool,
    budget: u64,
) -> Result<(Vec<(String, String)>, Option<Metadata>), String> {
    let zip = parse_zip(path).map_err(|_| "문서를 읽지 못했어.".to_string())?;
    let by_name = zip_entry_map(&zip);
    let mut spent: u64 = 0;
    let mut read_budgeted = |entry: &ZipEntryInfo,
                             spent: &mut u64|
     -> Result<Option<Vec<u8>>, String> {
        charge_budget(spent, entry.size, budget)?;
        Ok(read_entry_capped(
            path,
            entry,
            MAX_TOTAL_TEXT_BYTES.min(budget.max(1)),
            cancelled,
        ))
    };
    let mut body = String::new();
    if ext == ".docx" {
        let entry = by_name
            .get("word/document.xml")
            .ok_or("DOCX 본문을 찾지 못했어.")?;
        let bytes = read_budgeted(entry, &mut spent)?
            .ok_or("DOCX 본문을 읽지 못했어.")?;
        body = office_xml_text(&String::from_utf8_lossy(&bytes));
    } else {
        // HWPX sections in natural order: section0, section1, ...
        // Only the fixed Contents/section<N>.xml shape is read —
        // no other entry name can be pulled in.
        let mut sections: Vec<(&String, &&ZipEntryInfo)> = by_name
            .iter()
            .filter(|(name, _)| {
                name.strip_prefix("Contents/section")
                    .and_then(|rest| rest.strip_suffix(".xml"))
                    .map(|num| {
                        !num.is_empty() && num.chars().all(|c| c.is_ascii_digit())
                    })
                    .unwrap_or(false)
            })
            .collect();
        sections.sort_by(|a, b| natural_path_compare(a.0, b.0));
        if sections.is_empty() {
            return Err("HWPX 본문을 찾지 못했어.".to_string());
        }
        for (_, entry) in sections.into_iter().take(MAX_CHAPTERS) {
            if cancelled() {
                return Err("취소됨".to_string());
            }
            let Some(bytes) = read_budgeted(entry, &mut spent)? else {
                continue;
            };
            let text = office_xml_text(&String::from_utf8_lossy(&bytes));
            if !text.trim().is_empty() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(&text);
            }
        }
    }
    if body.trim().is_empty() {
        return Err("본문이 비어 있어.".to_string());
    }
    // Optional core metadata; fixed names, small cap, best-effort.
    let meta_entry = if ext == ".docx" {
        "docProps/core.xml"
    } else {
        "Contents/content.hpf"
    };
    let metadata = by_name
        .get(meta_entry)
        .and_then(|e| read_entry_capped(path, e, 1024 * 1024, cancelled))
        .and_then(|bytes| {
            let xml = String::from_utf8_lossy(&bytes).into_owned();
            let meta = Metadata {
                title: xml_element_text(&xml, "title"),
                series: None,
                writer: xml_element_text(&xml, "creator"),
                number: None,
                volume: None,
            };
            (meta.title.is_some() || meta.writer.is_some()).then_some(meta)
        });
    Ok((split_text_chapters(&body), metadata))
}

/// Open a text item -> { item, pages: [{name, text}], textBook }.
pub(crate) fn open_text_book(
    item: &Item,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, String> {
    open_text_book_file(item, Path::new(&item.path), &ext_of(&item.file_name), cancelled)
}

/// Open the text file at `path` (format from `ext`) while keeping
/// `item` as the returned identity — a text book materialized out
/// of an archive keeps its archive/chapter identity for resume,
/// siblings, and the title bar.
pub(crate) fn open_text_book_file(
    item: &Item,
    path: &Path,
    ext: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let size = fs::metadata(fs_path(path)).map(|m| m.len()).unwrap_or(0);
    if size > MAX_TEXT_FILE_BYTES {
        return Err("파일이 너무 커서 열지 않았어.".to_string());
    }
    let (chapters, metadata) = match ext {
        ".epub" => {
            let parts = parse_epub(path, cancelled)?;
            (parts.chapters, parts.metadata)
        }
        ".docx" | ".hwpx" => {
            parse_office_text(path, ext, cancelled, MAX_TOTAL_TEXT_BYTES)?
        }
        ".txt" => {
            // Bounded read: metadata size is only a pre-check; the
            // read itself is capped so a file growing (or a lying
            // filesystem) between stat and read cannot force an
            // unbounded allocation.
            let bytes = read_file_limited(path, MAX_TEXT_FILE_BYTES)
                .ok_or("파일을 읽지 못했어.")?;
            if cancelled() {
                return Err("취소됨".to_string());
            }
            let text = decode_text_bytes(&bytes);
            if text.trim().is_empty() {
                return Err("본문이 비어 있어.".to_string());
            }
            (split_text_chapters(&text), None)
        }
        _ => return Err("지원하지 않는 파일 형식이야.".to_string()),
    };
    let mut out_item = item.clone();
    if metadata.is_some() {
        out_item.metadata = metadata.clone();
    }
    let pages: Vec<Value> = chapters
        .into_iter()
        .map(|(title, text)| json!({ "name": title, "text": text }))
        .collect();
    Ok(with_metadata(
        json!({
            "item": out_item,
            "pages": pages,
            "streaming": false,
            "textBook": true,
        }),
        &metadata,
    ))
}
