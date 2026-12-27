//! Archive listing: 7z -slt parsing, contents cache, list_contents.

use super::*;

/// One image entry inside an archive.
#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
}

/// Entry name with forward slashes, for structure/display logic.
pub fn entry_norm(name: &str) -> String {
    name.replace('\\', "/")
}

/// One non-folder entry inside an archive, whatever its type.
#[derive(Debug, Clone)]
pub struct ContentEntry {
    pub name: String,
    pub size: u64,
    pub encrypted: bool,
    /// Symlink/hardlink entry (detected at listing time). Treated
    /// as a trap: never a page/chapter, never extracted. See
    /// extract.rs for the post-extraction purge backstop.
    pub is_symlink: bool,
}

/// Full listing of an archive: every entry, so images, nested
/// archives, and ComicInfo.xml are all visible from one pass.
/// `entries` holds files only (every existing consumer assumes
/// that); explicit folder entries are kept separately in `folders`
/// for the entry-list command.
#[derive(Clone)]
pub(crate) struct ArchiveContents {
    pub(crate) entries: Vec<ContentEntry>,
    pub(crate) folders: Vec<String>,
    pub(crate) zip: Option<Arc<ZipArchive>>,
}

impl ArchiveContents {
    /// Image entries in reading (natural) order.
    pub(crate) fn images(&self) -> Vec<ArchiveEntry> {
        let mut images: Vec<ArchiveEntry> = self
            .entries
            .iter()
            .filter(|e| !e.is_symlink && (is_image_name(&e.name) || is_raw_name(&e.name)))
            .map(|e| ArchiveEntry { name: e.name.clone(), size: e.size })
            .collect();
        images.sort_by(|a, b| natural_path_compare(&entry_norm(&a.name), &entry_norm(&b.name)));
        images
    }

    /// Archive entries inside this archive (chapter candidates),
    /// in natural order.
    pub(crate) fn nested_archives(&self) -> Vec<ContentEntry> {
        let mut nested: Vec<ContentEntry> = self
            .entries
            .iter()
            .filter(|e| !e.is_symlink && is_nested_archive_name(&e.name))
            .cloned()
            .collect();
        nested.sort_by(|a, b| natural_path_compare(&entry_norm(&a.name), &entry_norm(&b.name)));
        nested
    }

    /// Text-book entries (EPUB/TXT/DOCX/HWPX) in natural order:
    /// chapter candidates alongside nested archives, so a ZIP
    /// holding only a TXT (or images + a novel) opens the text
    /// instead of dropping it as a non-image.
    pub(crate) fn text_books(&self) -> Vec<ContentEntry> {
        let mut texts: Vec<ContentEntry> = self
            .entries
            .iter()
            .filter(|e| !e.is_symlink && is_nested_text_name(&e.name))
            .cloned()
            .collect();
        texts.sort_by(|a, b| natural_path_compare(&entry_norm(&a.name), &entry_norm(&b.name)));
        texts
    }

    /// Unsupported book-like entries (PDF/DOC/HWP/...): listed as
    /// unsupported chapters with a reason, never silently dropped
    /// and never blocking the readable chapters beside them.
    pub(crate) fn unsupported_books(&self) -> Vec<ContentEntry> {
        let mut out: Vec<ContentEntry> = self
            .entries
            .iter()
            .filter(|e| {
                if e.is_symlink { return false; }
                let base = e.name.rsplit(['/', '\\']).next().unwrap_or(&e.name);
                is_unsupported_book_name(base)
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| natural_path_compare(&entry_norm(&a.name), &entry_norm(&b.name)));
        out
    }

    /// Shallowest ComicInfo.xml entry, if any.
    pub(crate) fn comic_info(&self) -> Option<&ContentEntry> {
        self.entries
            .iter()
            .filter(|e| !e.is_symlink && is_comic_info_name(&e.name))
            .min_by_key(|e| entry_norm(&e.name).matches('/').count())
    }

    pub(crate) fn encrypted_any(&self) -> bool {
        self.entries.iter().any(|e| e.encrypted)
    }

    pub(crate) fn total_bytes(&self) -> u64 {
        self.entries
            .iter()
            .filter(|e| !e.is_symlink)
            .fold(0u64, |acc, e| acc.saturating_add(e.size))
    }

    pub(crate) fn has_symlink(&self) -> bool {
        self.entries.iter().any(|e| e.is_symlink)
    }

    /// Rough heap footprint for the contents-cache byte budget.
    pub(crate) fn estimated_bytes(&self) -> u64 {
        let entries: u64 = self
            .entries
            .iter()
            .map(|e| (e.name.len() as u64).saturating_add(64))
            .fold(0u64, |a, b| a.saturating_add(b));
        let folders: u64 = self
            .folders
            .iter()
            .map(|f| (f.len() as u64).saturating_add(32))
            .fold(0u64, |a, b| a.saturating_add(b));
        let zip: u64 = self
            .zip
            .as_ref()
            .map(|z| {
                z.entries
                    .iter()
                    .map(|e| (e.name.len() as u64).saturating_add(96))
                    .fold(0u64, |a, b| a.saturating_add(b))
            })
            .unwrap_or(0);
        entries.saturating_add(folders).saturating_add(zip)
    }

    pub(crate) fn find(&self, name: &str) -> Option<&ContentEntry> {
        self.entries
            .iter()
            .find(|e| e.name == name)
            .or_else(|| {
                let norm = entry_norm(name);
                self.entries.iter().find(|e| entry_norm(&e.name) == norm)
            })
    }
}

/// Hard cap on entries accepted from one archive listing. A real
/// book is thousands of pages; beyond this the listing itself is
/// the attack (memory), so parsing stops and the archive is refused.
pub const MAX_ARCHIVE_ENTRIES: usize = 100_000;

/// Parse `7z l -slt` output into all non-folder entries. Pure, so it
/// is unit testable without a real archive. Entry names keep 7z's own
/// spelling (Windows 7z lists backslash paths) because extraction
/// arguments must match it; normalized form is derived where needed.
pub fn parse_archive_contents(text: &str) -> Vec<ContentEntry> {
    parse_archive_contents_capped(text).0
}

/// Like parse_archive_contents, but reports whether the entry cap
/// truncated the listing (caller must refuse the archive then:
/// a partial listing would silently hide pages).
pub fn parse_archive_contents_capped(text: &str) -> (Vec<ContentEntry>, bool) {
    let (entries, _folders, truncated) = parse_archive_listing_capped(text);
    (entries, truncated)
}

/// Full listing parse: file entries plus explicit folder names,
/// both under the same entry cap. Junk folders (__MACOSX etc.)
/// are dropped like junk files, consistently with every other
/// listing consumer.
pub fn parse_archive_listing_capped(
    text: &str,
) -> (Vec<ContentEntry>, Vec<String>, bool) {
    let mut entries: Vec<ContentEntry> = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    let mut current_path: Option<String> = None;
    let mut current_size: u64 = 0;
    let mut current_folder = false;
    let mut current_encrypted = false;
    let mut current_link = false;
    let mut seen_separator = false;
    let mut truncated = false;
    let flush = |path: &mut Option<String>,
                     folder: bool,
                     size: u64,
                     encrypted: bool,
                     link: bool,
                     entries: &mut Vec<ContentEntry>,
                     folders: &mut Vec<String>,
                     truncated: &mut bool| {
        if let Some(p) = path.take() {
            if is_skipped_name(&p) {
                return;
            }
            if entries.len() + folders.len() >= MAX_ARCHIVE_ENTRIES {
                *truncated = true;
            } else if folder && !link {
                folders.push(p);
            } else {
                entries.push(ContentEntry {
                    name: p, size, encrypted, is_symlink: link,
                });
            }
        }
    };
    for line in text.lines() {
        if line.trim() == "----------" {
            seen_separator = true;
            continue;
        }
        if !seen_separator {
            continue;
        }
        if let Some(v) = line.strip_prefix("Path = ") {
            flush(
                &mut current_path,
                current_folder,
                current_size,
                current_encrypted,
                current_link,
                &mut entries,
                &mut folders,
                &mut truncated,
            );
            current_path = Some(v.trim().to_string());
            current_size = 0;
            current_folder = false;
            current_encrypted = false;
            current_link = false;
        } else if let Some(v) = line.strip_prefix("Folder = ") {
            current_folder = v.trim() == "+";
        } else if let Some(v) = line.strip_prefix("Attributes = ") {
            // Real 7z-format listings have no "Folder =" field; folders
            // are "Attributes = D...." (ZIP/tar/RAR do emit Folder).
            // The QA fake always emitted Folder, hiding this.
            let attrs = v.trim();
            if attrs.starts_with('D') || attrs.starts_with("d") && attrs.contains("rwx") {
                current_folder = true;
            }
            // Unix mode string (tar/zip/rar listings): 'l' type =
            // symlink. Hardlinks surface via the Link fields below.
            if attrs.starts_with('l') && attrs.contains("rwx") {
                current_link = true;
            }
        } else if let Some(v) = line.strip_prefix("Size = ") {
            current_size = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("Encrypted = ") {
            current_encrypted = v.trim() == "+";
        } else if let Some(v) = line
            .strip_prefix("Symbolic Link = ")
            .or_else(|| line.strip_prefix("Hard Link = "))
            .or_else(|| line.strip_prefix("Link = "))
        {
            if !v.trim().is_empty() {
                current_link = true;
            }
        }
    }
    flush(
        &mut current_path,
        current_folder,
        current_size,
        current_encrypted,
        current_link,
        &mut entries,
        &mut folders,
        &mut truncated,
    );
    (entries, folders, truncated)
}

/* ---------------- 7z invocation with passwords ---------------- */

#[derive(Debug)]
pub(crate) struct SevenFail {
    pub(crate) msg: String,
    /// The failure looks like a missing/wrong password.
    pub(crate) password: bool,
    pub(crate) cancelled: bool,
    /// Built-in ZIP extraction cannot handle this entry; use 7z.
    pub(crate) fallback: bool,
    /// Retrying (another password, extract-all, per-entry) cannot
    /// help and would only amplify work: output/size/time caps,
    /// symlink entries, unusable entry names.
    pub(crate) fatal: bool,
}

impl SevenFail {
    pub(crate) fn other(msg: String) -> Self {
        SevenFail { msg, password: false, cancelled: false, fallback: false, fatal: false }
    }
    pub(crate) fn password() -> Self {
        SevenFail {
            msg: "password".to_string(),
            password: true,
            cancelled: false,
            fallback: false,
            fatal: false,
        }
    }
    pub(crate) fn cancelled() -> Self {
        SevenFail {
            msg: "취소됨".to_string(),
            password: false,
            cancelled: true,
            fallback: false,
            fatal: false,
        }
    }
    pub(crate) fn fatal(msg: String) -> Self {
        SevenFail { msg, password: false, cancelled: false, fallback: false, fatal: true }
    }
}

/// Internal marker prefixing fatal extraction errors (caps, symlink,
/// unusable names) so callers know retrying cannot help. Stripped
/// before any error reaches the frontend.
pub(crate) const FATAL_MARKER: &str = "\u{1}FATAL:";

pub fn is_fatal_error(err: &str) -> bool {
    err.starts_with(FATAL_MARKER)
}

pub fn user_error(err: &str) -> String {
    err.strip_prefix(FATAL_MARKER).unwrap_or(err).to_string()
}

pub(crate) fn password_hint(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("password") || lower.contains("encrypted")
}


/// Caps on 7z child output. A listing is ~200 bytes/entry, so 64MB
/// covers the 100k-entry cap with room to spare; beyond that the
/// archive (or a hostile fake) is flooding us and gets killed.
pub(crate) const MAX_LIST_STDOUT_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_CHILD_STDERR_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_EXTRACT_STDOUT_BYTES: u64 = 16 * 1024 * 1024;

/// Read a child pipe to EOF but retain at most `cap` bytes. On
/// overflow the flag is set (the wait loop kills the child) and the
/// rest is drained/discarded so the child never blocks on a full
/// pipe in the meantime. Memory stays bounded by cap + one chunk.
pub(crate) fn spawn_capped_reader<R: Read + Send + 'static>(
    mut reader: R,
    cap: u64,
) -> (
    std::thread::JoinHandle<Vec<u8>>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let overflow = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = overflow.clone();
    let handle = std::thread::spawn(move || {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if (buf.len() as u64) < cap {
                        let keep = ((cap - buf.len() as u64) as usize).min(n);
                        buf.extend_from_slice(&chunk[..keep]);
                        if keep < n {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                    } else {
                        flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                Err(_) => break,
            }
        }
        buf
    });
    (handle, overflow)
}

/// Kill + reap + unregister a child, whatever state it is in. Used
/// on cancel/timeout/cap and when try_wait itself errors (the child
/// must never be left running or registered).
pub(crate) fn kill_child(child: &mut std::process::Child, pid: u32) {
    let _ = child.kill();
    let _ = child.wait();
    unregister_child(pid);
}

/// Listing time budget by archive size: 120s base plus ~4MB/s
/// of whole-file scan, capped at 15 minutes.
pub(crate) fn list_timeout_secs(archive_bytes: u64) -> u64 {
    (120 + archive_bytes / (4 * 1024 * 1024)).clamp(120, 900)
}

/// Run `7z l -slt` once with an optional password. stdin is closed so
/// an encrypted archive fails fast instead of prompting forever.
/// Output is byte-capped and the run is time-capped; exceeding
/// either kills the child.
pub(crate) fn run_seven_list(
    archive: &Path,
    password: Option<&str>,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, SevenFail> {
    let _permit = acquire_seven_permit(cancelled, false)
        .ok_or_else(SevenFail::cancelled)?;
    let mut cmd = seven_command().map_err(SevenFail::other)?;
    cmd.args(["l", "-slt", "-sccUTF-8", "-scsUTF-8"]);
    if let Some(pw) = password {
        // NOTE: 7-Zip only accepts the password as a -p argument;
        // it is visible in the process list to the same user while
        // the child runs. Documented in the README.
        cmd.arg(format!("-p{pw}"));
    }
    cmd.arg("--")
        .arg(fs_path(archive))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|_| SevenFail::other("내장 7-Zip을 실행하지 못했어.".to_string()))?;
    let pid = child.id();
    register_child(pid);
    let (stdout_thread, stdout_overflow) = match child.stdout.take() {
        Some(out) => {
            let (h, f) = spawn_capped_reader(out, MAX_LIST_STDOUT_BYTES);
            (Some(h), f)
        }
        None => (None, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))),
    };
    let (stderr_thread, stderr_overflow) = match child.stderr.take() {
        Some(err) => {
            let (h, f) = spawn_capped_reader(err, MAX_CHILD_STDERR_BYTES);
            (Some(h), f)
        }
        None => (None, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))),
    };
    // Listing a pathological archive must not hang forever, but
    // the budget scales with archive size: some formats scan the
    // whole file to list, and a multi-GB archive on a camera
    // card legitimately needs minutes at removable-media speed.
    // The old flat 120s killed exactly those listings.
    let archive_bytes = fs::metadata(fs_path(archive)).map(|m| m.len()).unwrap_or(0);
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(list_timeout_secs(archive_bytes));
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if cancelled() {
                    kill_child(&mut child, pid);
                    return Err(SevenFail::cancelled());
                }
                if stdout_overflow.load(std::sync::atomic::Ordering::SeqCst)
                    || stderr_overflow.load(std::sync::atomic::Ordering::SeqCst)
                {
                    kill_child(&mut child, pid);
                    return Err(SevenFail::fatal(
                        "압축파일 목록이 너무 커서 멈췄어.".to_string(),
                    ));
                }
                if std::time::Instant::now() > deadline {
                    kill_child(&mut child, pid);
                    return Err(SevenFail::fatal(
                        "압축파일 목록을 읽는 데 너무 오래 걸려서 멈췄어.".to_string(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(_) => {
                kill_child(&mut child, pid);
                return Err(SevenFail::other("압축파일을 처리하지 못했어.".to_string()));
            }
        }
    };
    unregister_child(pid);
    if stdout_overflow.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(SevenFail::fatal(
            "압축파일 목록이 너무 커서 멈췄어.".to_string(),
        ));
    }
    let text = stdout_thread
        .map(|t| String::from_utf8_lossy(&t.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    let stderr = stderr_thread
        .map(|t| String::from_utf8_lossy(&t.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    if status.success() || !parse_archive_contents(&text).is_empty() {
        // 7z sometimes exits with a warning code yet lists fine.
        return Ok(text);
    }
    let hint = password_hint(&stderr) || password_hint(&text);
    // 7z stderr can quote entry names/paths: never surface it raw.
    // The frontend maps this to a kind phrase; detail stays out.
    Err(SevenFail {
        msg: "압축파일을 읽지 못했어. 파일이 손상됐을 수 있어.".to_string(),
        password: hint,
        cancelled: false,
        fallback: false,
        fatal: false,
    })
}

/// Cached archive listings, keyed by path+mtime+size, bounded by a
/// total byte budget (a listing of 100k long names is megabytes;
/// caching dozens unbounded would grow without limit). Oldest
/// inserted evicts first. Cleared when the filename-encoding
/// setting changes (names decode differently).
pub(crate) const CONTENTS_CACHE_BUDGET_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) struct ContentsCache {
    pub(crate) map: HashMap<String, Arc<ArchiveContents>>,
    pub(crate) order: std::collections::VecDeque<String>,
    pub(crate) bytes: u64,
}

pub(crate) fn contents_cache() -> &'static Mutex<ContentsCache> {
    static CACHE: OnceLock<Mutex<ContentsCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(ContentsCache {
            map: HashMap::new(),
            order: std::collections::VecDeque::new(),
            bytes: 0,
        })
    })
}

/// Bumped whenever the contents cache is cleared (filename
/// encoding changed): in-flight listings from the old generation
/// must neither be joined by new callers nor repopulate the
/// cache with names decoded the old way.
fn contents_cache_generation_cell() -> &'static std::sync::atomic::AtomicU64 {
    static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    &GEN
}

pub(crate) fn contents_cache_generation() -> u64 {
    contents_cache_generation_cell().load(std::sync::atomic::Ordering::SeqCst)
}

pub(crate) fn clear_contents_cache() {
    contents_cache_generation_cell().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut cache = contents_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.map.clear();
    cache.order.clear();
    cache.bytes = 0;
}

/// Error when a split volume's first part is missing next to it.
pub(crate) fn check_split_first(archive: &Path) -> Result<(), String> {
    let Some(name) = archive.file_name().map(|s| s.to_string_lossy().into_owned()) else {
        return Ok(());
    };
    if split_part_info(&name).is_none() || is_first_part(&name) {
        return Ok(());
    }
    let parent = archive.parent().unwrap_or(Path::new(""));
    let candidates = first_part_candidates(&name);
    let exists = candidates
        .iter()
        .any(|c| fs::metadata(fs_path(&parent.join(c))).is_ok());
    if exists {
        Ok(())
    } else {
        Err("분할 압축 첫 조각이 없어. 첫 조각 파일이 같은 폴더에 있는지 확인해줘.".to_string())
    }
}

/// List every entry of an archive without extracting anything.
/// ZIP files use the built-in parser (correct legacy-name decoding);
/// other formats go through 7z, trying session passwords when the
/// archive turns out to be encrypted. Split volumes redirect to the
/// first volume. Results are cached per archive version.
pub(crate) fn list_contents(
    archive: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<Arc<ArchiveContents>, String> {
    let resolved = first_part_path(archive);
    // first_part_path already stat'ed every first-volume
    // candidate; re-checking here (check_split_first) repeated
    // those NAS stats on every open. Unresolved + non-first
    // split part means the first volume is missing.
    if resolved == archive {
        if let Some(name) = archive.file_name().map(|n| n.to_string_lossy()) {
            if split_part_info(&name).is_some() && !is_first_part(&name) {
                return Err(
                    "분할 압축 첫 조각이 없어. 첫 조각 파일이 같은 폴더에 있는지 확인해줘."
                        .to_string(),
                );
            }
        }
    }
    let archive = resolved;
    let key = cache_key(&archive);
    if let Some(cached) = contents_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map
        .get(&key)
    {
        return Ok(cached.clone());
    }
    /* Single-flight: opening a book, its cover, page extraction
       and the entry list all list the same archive, often
       concurrently. One leader lists (one 7z run / one central
       directory parse); followers share the result, wait
       cancellably, and retry if the leader was cancelled. The
       flight key carries the cache generation so an encoding
       change never joins a stale-decoding flight. */
    static FLIGHTS: OnceLock<SingleFlight<Arc<ArchiveContents>, String>> = OnceLock::new();
    let flights = FLIGHTS.get_or_init(|| SingleFlight::new(64));
    let generation = contents_cache_generation();
    let flight_key = format!("{generation}:{key}");
    flights.run(
        &flight_key,
        cancelled,
        &|| "취소됨".to_string(),
        || list_contents_uncached(&archive, &key, generation, cancelled),
    )
}

fn list_contents_uncached(
    archive: &Path,
    key: &str,
    generation: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Arc<ArchiveContents>, String> {
    // A direct compute past the flight cap (or a just-finished
    // flight) may have populated the cache meanwhile.
    if let Some(cached) = contents_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map
        .get(key)
    {
        return Ok(cached.clone());
    }
    let name = archive
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Signature wins over extension: a .cbz that is really RAR (or a
    // renamed .bin that is really ZIP) opens by content.
    let format = sniff_file(&archive, 512).or_else(|| format_from_name(&name));

    if format == Some(ArchiveFormat::Zip) {
        if let Some(zip) = parse_zip(&archive).ok().filter(|z| !z.entries.is_empty()) {
            let entries = zip
                .entries
                .iter()
                .filter(|e| !e.name.ends_with('/') && !is_skipped_name(&e.name))
                .map(|e| ContentEntry {
                    name: e.name.clone(),
                    size: e.size,
                    encrypted: e.encrypted,
                    is_symlink: e.is_symlink,
                })
                .collect();
            let folders = zip
                .entries
                .iter()
                .filter(|e| e.name.ends_with('/') && !e.is_symlink && !is_skipped_name(&e.name))
                .map(|e| e.name.clone())
                .collect();
            let contents = Arc::new(ArchiveContents {
                entries,
                folders,
                zip: Some(Arc::new(zip)),
            });
            cache_contents(key, &contents, generation);
            return Ok(contents);
        }
        // Spanned/multi-disk ZIP or a damaged central directory:
        // fall through to 7z, which is more forgiving.
    }

    let passwords = session_passwords();
    let known = known_password(&key);
    // Known first, then no-password, then session passwords: a stale
    // known verdict must not block a freshly submitted password.
    let candidates = password_candidates(&known, &passwords, false);
    let mut last_msg = "압축파일을 읽지 못했어. 파일이 손상됐을 수 있어.".to_string();
    let mut saw_password_hint = false;
    for candidate in candidates {
        match run_seven_list(&archive, candidate.as_deref(), cancelled) {
            Ok(text) => {
                let (entries, folders, truncated) =
                    parse_archive_listing_capped(&text);
                if truncated {
                    return Err(format!(
                        "압축파일 항목이 너무 많아({}개 초과). 안전을 위해 열지 않았어.",
                        MAX_ARCHIVE_ENTRIES
                    ));
                }
                let contents = Arc::new(ArchiveContents {
                    entries,
                    folders,
                    zip: None,
                });
                // Only record the password when it was actually needed
                // or nothing is encrypted; a header-readable encrypted
                // archive still has to find its password at extraction.
                if candidate.is_some() || !contents.encrypted_any() {
                    remember_password(&key, candidate);
                }
                cache_contents(key, &contents, generation);
                return Ok(contents);
            }
            Err(fail) => {
                if fail.cancelled || fail.fatal {
                    return Err(fail.msg);
                }
                saw_password_hint |= fail.password;
                last_msg = fail.msg;
                if !fail.password {
                    break; // passwords will not fix a non-password failure
                }
            }
        }
    }
    if saw_password_hint {
        let tried = !passwords.is_empty()
            || matches!(&known, Some(Some(_)));
        Err(password_error(tried))
    } else {
        Err(last_msg)
    }
}

pub(crate) fn cache_contents(
    key: &str,
    contents: &Arc<ArchiveContents>,
    generation: u64,
) {
    if generation != contents_cache_generation() {
        return; // cleared mid-listing: do not repopulate stale names
    }
    let size = contents.estimated_bytes();
    if size > CONTENTS_CACHE_BUDGET_BYTES {
        return; // one huge listing is used once, never cached
    }
    let mut cache = contents_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = cache.map.insert(key.to_string(), contents.clone()) {
        cache.bytes = cache.bytes.saturating_sub(old.estimated_bytes());
    } else {
        cache.order.push_back(key.to_string());
    }
    cache.bytes = cache.bytes.saturating_add(size);
    while cache.bytes > CONTENTS_CACHE_BUDGET_BYTES || cache.map.len() > 64 {
        let Some(oldest) = cache.order.pop_front() else { break };
        if oldest == key {
            // Just inserted: keep it, evict the next-oldest instead.
            cache.order.push_back(oldest);
            if cache.order.len() <= 1 {
                break;
            }
            continue;
        }
        if let Some(evicted) = cache.map.remove(&oldest) {
            cache.bytes = cache.bytes.saturating_sub(evicted.estimated_bytes());
        }
    }
}

/* ---------------- entry list for the frontend ---------------- */

/// One row of the archive entry list. `name` is normalized to
/// forward slashes with no trailing slash; `is_dir` distinguishes
/// folders (size 0). Implicit parent folders are synthesized, so a
/// tree can be built from the flat list alone.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntryInfo {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub encrypted: bool,
    pub is_symlink: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveListing {
    pub entries: Vec<ArchiveEntryInfo>,
    /// Files + folders in the archive, before the return cap.
    pub total: usize,
    /// True when `entries` was cut at MAX_LISTED_ENTRIES.
    pub truncated: bool,
    /// Any file entry is encrypted. When the header itself is
    /// encrypted and no session password works, listing fails with
    /// PASSWORD_REQUIRED / PASSWORD_WRONG instead (same contract
    /// as open_book), so the frontend can prompt and retry.
    pub encrypted: bool,
}

/// Cap on rows returned to the frontend in one call. The listing
/// itself is already capped at MAX_ARCHIVE_ENTRIES; this bounds
/// the IPC payload / DOM work for pathological archives.
pub const MAX_LISTED_ENTRIES: usize = 20_000;

/// List an archive's entries (name/size/folder/encrypted) without
/// extracting anything. Reuses the cached listing and the session
/// password candidates, exactly like opening the book.
pub fn list_archive_entries(
    archive: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<ArchiveListing, String> {
    let contents = list_contents(archive, cancelled)?;
    Ok(build_archive_listing(&contents))
}

pub(crate) fn build_archive_listing(contents: &ArchiveContents) -> ArchiveListing {
    let mut rows: Vec<ArchiveEntryInfo> = Vec::new();
    let mut seen_dirs: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut push_dir = |name: &str, rows: &mut Vec<ArchiveEntryInfo>| {
        let name = name.trim_end_matches('/');
        if !name.is_empty() && seen_dirs.insert(name.to_string()) {
            rows.push(ArchiveEntryInfo {
                name: name.to_string(),
                size: 0,
                is_dir: true,
                encrypted: false,
                is_symlink: false,
            });
        }
    };
    // Pathological names/depths must not amplify into O(depth^2)
    // ancestor rows; over-long entries are dropped from the listing.
    let sane = |norm: &str| norm.len() <= 4096 && norm.matches('/').count() <= 64;
    for folder in &contents.folders {
        let norm = entry_norm(folder);
        if !sane(&norm) || rows.len() >= MAX_LISTED_ENTRIES * 2 { continue; }
        // Ancestors first so parents precede children after sorting
        // ties are broken by depth below.
        let mut at = 0;
        while let Some(slash) = norm[at..].find('/') {
            push_dir(&norm[..at + slash], &mut rows);
            at += slash + 1;
        }
        push_dir(&norm, &mut rows);
    }
    for entry in &contents.entries {
        let norm = entry_norm(&entry.name);
        if !sane(&norm) || rows.len() >= MAX_LISTED_ENTRIES * 2 { continue; }
        let mut at = 0;
        while let Some(slash) = norm[at..].find('/') {
            push_dir(&norm[..at + slash], &mut rows);
            at += slash + 1;
        }
        rows.push(ArchiveEntryInfo {
            name: norm,
            size: entry.size,
            is_dir: false,
            encrypted: entry.encrypted,
            is_symlink: entry.is_symlink,
        });
    }
    rows.sort_by(|a, b| {
        natural_path_compare(&a.name, &b.name)
            .then_with(|| b.is_dir.cmp(&a.is_dir))
    });
    let total = rows.len();
    let truncated = total > MAX_LISTED_ENTRIES;
    rows.truncate(MAX_LISTED_ENTRIES);
    ArchiveListing {
        entries: rows,
        total,
        truncated,
        encrypted: contents.encrypted_any(),
    }
}
