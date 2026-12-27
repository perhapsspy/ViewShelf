//! Extraction into staging: 7z runs, limits, promotion helpers.

use super::*;

/// Join an entry name under a destination directory, refusing path
/// traversal ("../", absolute paths) from hostile archives.
pub(crate) fn safe_join(dest: &Path, entry_name: &str) -> Option<PathBuf> {
    let mut out = dest.to_path_buf();
    let mut any = false;
    for part in entry_norm(entry_name).split('/') {
        if part.is_empty() || part == "." || part == ".." {
            continue;
        }
        // Win32 strips trailing dots/spaces per component, so
        // ".. ", "...", ". ", "foo. " would resolve to a different
        // name than spelled (".. " -> parent). Reject the entry
        // outright instead of joining a disguised traversal.
        if segment_has_trailing_dot_or_space(part) {
            return None;
        }
        // Windows drive/ADS separators have no business in entry names.
        if part.contains(':') {
            return None;
        }
        out.push(part);
        any = true;
    }
    if any {
        Some(out)
    } else {
        None
    }
}

/// Walk a staging tree without following symlinks/junctions,
/// returning (total file bytes, saw_symlink). Stops early once the
/// total exceeds `cap` (the caller only needs "too big"), and the
/// walk itself is entry-capped so monitoring a bomb stays cheap.
/// Saturating arithmetic throughout: declared/actual sizes are
/// attacker-controlled.
pub(crate) fn staging_scan(dir: &Path, cap: u64) -> (u64, bool) {
    fn walk(dir: &Path, cap: u64, total: &mut u64, saw_link: &mut bool, budget: &mut usize) {
        if *total > cap || *budget == 0 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if *total > cap || *budget == 0 {
                return;
            }
            *budget -= 1;
            let Ok(md) = e.metadata() else { continue };
            // DirEntry::metadata does not follow symlinks.
            if md.file_type().is_symlink() {
                *saw_link = true;
            } else if md.is_dir() {
                walk(&e.path(), cap, total, saw_link, budget);
            } else if md.is_file() {
                *total = total.saturating_add(md.len());
            }
        }
    }
    let mut total = 0u64;
    let mut saw_link = false;
    let mut budget = 200_000usize;
    walk(dir, cap, &mut total, &mut saw_link, &mut budget);
    (total, saw_link)
}

/// Remove every symlink/junction inside staging (the link itself,
/// never its target). Listing-stage detection excludes link
/// entries from extraction requests; this is the backstop for
/// duplicate-name copies 7z extracts by name and for listings
/// that did not flag the link. A link pointing outside staging is
/// a trap: later writes through it would escape, so links are
/// purged during the run (periodic monitor) and again after it,
/// before any promotion. Returns how many links were removed.
pub(crate) fn purge_staging_links(dir: &Path) -> usize {
    fn walk(dir: &Path, removed: &mut usize, budget: &mut usize) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let Ok(md) = e.metadata() else { continue };
            if md.file_type().is_symlink() {
                // File link: remove_file. Directory link/junction
                // on Windows: remove_dir removes the link itself.
                if fs::remove_file(e.path()).is_ok()
                    || fs::remove_dir(e.path()).is_ok()
                {
                    *removed += 1;
                }
            } else if md.is_dir() {
                walk(&e.path(), removed, budget);
            }
        }
    }
    let mut removed = 0usize;
    let mut budget = 200_000usize;
    walk(dir, &mut removed, &mut budget);
    removed
}

/// Post-extraction containment: `path` must be a regular file whose
/// canonical location is inside the canonical staging dir, and not
/// itself a symlink. Defends against traversal/symlink entries that
/// 7z may have materialized pointing outside the staging area.
pub(crate) fn contained_file(staging: &Path, path: &Path) -> bool {
    let Ok(md) = fs::symlink_metadata(fs_path(path)) else { return false };
    if md.file_type().is_symlink() || !md.is_file() {
        return false;
    }
    let (Ok(root), Ok(real)) = (
        fs::canonicalize(fs_path(staging)),
        fs::canonicalize(fs_path(path)),
    ) else {
        return false;
    };
    real.starts_with(&root)
}

/// RAII staging directory: removed on drop, including panic/error
/// paths, so a failed extraction never leaves a bomb behind.
pub(crate) struct StagingDir(pub(crate) PathBuf);
impl StagingDir {
    pub(crate) fn create(path: PathBuf) -> Result<Self, String> {
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).map_err(|_| "임시 폴더를 만들지 못했어.".to_string())?;
        Ok(StagingDir(path))
    }
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Limits for one 7z extraction run, derived from the listing's
/// declared sizes by the caller.
pub(crate) struct ExtractLimits {
    /// Kill when staging grows past this (compression bomb / lying
    /// declared sizes).
    pub(crate) output_cap: u64,
    pub(crate) timeout: std::time::Duration,
}

pub(crate) fn extract_limits(declared_bytes: u64) -> ExtractLimits {
    // Legit extraction writes exactly the declared bytes; slack
    // covers directory entries and duplicate-name entries already
    // counted by the caller. Anything beyond is a bomb or a lie.
    let slack = (16 * 1024 * 1024u64).max(declared_bytes / 64);
    ExtractLimits {
        output_cap: declared_bytes.saturating_add(slack),
        // ~1.5MB/s floor plus a generous base for solid-block
        // decode. The old 4MB/s floor assumed a local disk: a
        // camera card / USB stick under thumbnail contention
        // delivers far less, and for a solid archive the bytes
        // actually read (the whole block before the requested
        // pages) are not in `declared_bytes` at all, so legit
        // extractions were killed as "too slow". Progress also
        // extends the deadline in run_seven_extract; this is the
        // no-progress budget, capped so a hung child cannot run
        // forever.
        timeout: std::time::Duration::from_secs(
            (120 + declared_bytes / (1536 * 1024)).clamp(120, 1800),
        ),
    }
}

/// Run 7z extract for the given entries (empty = everything), reporting
/// percent progress parsed from stdout. Passing several entries extracts
/// them in ONE 7z run, which matters for solid 7z/RAR archives: a
/// contiguous page window then costs one pass over the solid block
/// instead of one pass per page. The staging directory is size-
/// monitored while the child runs: exceeding the declared-size cap,
/// flooding stdout/stderr, or running past the timeout kills the
/// child (fatal, never retried). Symlink entries are purged from
/// staging as they appear instead of refusing the whole archive;
/// listing-stage detection already excluded them from requests,
/// and extract-all never runs when the listing shows a link.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_seven_extract(
    archive: &Path,
    dest: &Path,
    only_entries: &[String],
    password: Option<&str>,
    on_progress: &dyn Fn(u32),
    cancelled: &dyn Fn() -> bool,
    low_priority: bool,
    limits: &ExtractLimits,
) -> Result<(), SevenFail> {
    // An entry name starting with '@' would be read by 7z as a
    // listfile argument, not a filename. The caller routes those
    // through the bounded extract-all path instead.
    if only_entries.iter().any(|e| e.starts_with('@')) {
        return Err(SevenFail::fatal("bad entry name".into()));
    }
    let _permit = acquire_seven_permit(cancelled, low_priority)
        .ok_or_else(SevenFail::cancelled)?;
    let mut cmd = seven_command().map_err(SevenFail::other)?;
    #[cfg(windows)]
    if low_priority {
        use std::os::windows::process::CommandExt;
        // BELOW_NORMAL_PRIORITY_CLASS: cover extraction yields CPU/disk
        // to the book the user actually opened.
        cmd.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    #[cfg(not(windows))]
    let _ = low_priority;
    cmd.args(["x", "-y", "-sccUTF-8", "-scsUTF-8", "-bsp1"])
        .arg(format!("-o{}", fs_path(dest).to_string_lossy()));
    if let Some(pw) = password {
        // -p argument exposure: see run_seven_list note / README.
        cmd.arg(format!("-p{pw}"));
    }
    if !only_entries.is_empty() {
        // -spd: treat file arguments as literal names, not wildcards.
        cmd.arg("-spd");
    }
    cmd.arg("--").arg(fs_path(archive));
    for entry in only_entries {
        cmd.arg(entry);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|_| SevenFail::other("내장 7-Zip을 실행하지 못했어.".to_string()))?;
    let child_pid = child.id();
    register_child(child_pid);
    // Read stdout on a side thread so the wait loop can poll
    // cancellation/caps and kill 7z promptly. Total bytes and line
    // length are both bounded; overflow sets the flag.
    let (tx, rx) = std::sync::mpsc::channel::<u32>();
    let stdout_overflow =
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stdout_thread = child.stdout.take().map(|mut stdout| {
        let flag = stdout_overflow.clone();
        std::thread::spawn(move || {
            let mut total: u64 = 0;
            let mut line: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 16 * 1024];
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        total = total.saturating_add(n as u64);
                        if total > MAX_EXTRACT_STDOUT_BYTES {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                            // Keep draining so the child does not block
                            // before the wait loop kills it.
                            continue;
                        }
                        for &b in &chunk[..n] {
                            if b == b'\n' || b == b'\r' {
                                let text = String::from_utf8_lossy(&line);
                                let trimmed = text.trim_start();
                                if trimmed.contains('%') {
                                    if let Some(pct) = trimmed
                                        .split('%')
                                        .next()
                                        .and_then(|v| v.trim().parse::<u32>().ok())
                                    {
                                        let _ = tx.send(pct.min(99));
                                    }
                                }
                                line.clear();
                            } else if line.len() < 64 * 1024 {
                                line.push(b);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        })
    });
    let (stderr_thread, stderr_overflow) = match child.stderr.take() {
        Some(err) => {
            let (h, f) = spawn_capped_reader(err, MAX_CHILD_STDERR_BYTES);
            (Some(h), f)
        }
        None => (None, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))),
    };
    /* Activity-aware deadline: `limits.timeout` is a no-progress
       (stall) budget, not a wall-clock kill. An extraction that
       is demonstrably moving — 7z percent advancing or staging
       growing — is never killed for being slow, which on a
       camera card is the normal case, not a hang. A hard cap
       still bounds a child that trickles progress forever. */
    let started = std::time::Instant::now();
    let hard_deadline = started + std::time::Duration::from_secs(3600);
    let mut deadline = started + limits.timeout;
    let mut last_pct: Option<u32> = None;
    let mut last_staging_size: u64 = 0;
    let mut last_scan = std::time::Instant::now()
        - std::time::Duration::from_millis(250);
    let status = loop {
        while let Ok(pct) = rx.try_recv() {
            if last_pct.map(|prev| pct > prev).unwrap_or(true) {
                last_pct = Some(pct);
                deadline = (std::time::Instant::now() + limits.timeout)
                    .min(hard_deadline);
            }
            on_progress(pct);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancelled() {
                    kill_child(&mut child, child_pid);
                    if let Some(t) = stdout_thread { let _ = t.join(); }
                    if let Some(t) = stderr_thread { let _ = t.join(); }
                    return Err(SevenFail::cancelled());
                }
                if stdout_overflow.load(std::sync::atomic::Ordering::SeqCst)
                    || stderr_overflow.load(std::sync::atomic::Ordering::SeqCst)
                {
                    kill_child(&mut child, child_pid);
                    return Err(SevenFail::fatal(
                        "압축 해제 출력이 너무 커서 멈췄어.".to_string(),
                    ));
                }
                if std::time::Instant::now() > deadline {
                    kill_child(&mut child, child_pid);
                    return Err(SevenFail::fatal(
                        "압축 해제가 너무 오래 걸려서 멈췄어.".to_string(),
                    ));
                }
                // Periodic staging-size / symlink monitoring.
                if last_scan.elapsed() >= std::time::Duration::from_millis(200) {
                    last_scan = std::time::Instant::now();
                    // Links are traps, not a reason to refuse the
                    // whole book: purge them as they appear so a
                    // later entry cannot write through one.
                    purge_staging_links(dest);
                    let (size, _saw_link) = staging_scan(dest, limits.output_cap);
                    if size > last_staging_size {
                        last_staging_size = size;
                        deadline = (std::time::Instant::now() + limits.timeout)
                            .min(hard_deadline);
                    }
                    if size > limits.output_cap {
                        kill_child(&mut child, child_pid);
                        return Err(SevenFail::fatal(
                            "추출 결과가 선언된 크기보다 너무 커서 멈췄어.".to_string(),
                        ));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            Err(_) => {
                kill_child(&mut child, child_pid);
                return Err(SevenFail::other("압축파일을 처리하지 못했어.".to_string()));
            }
        }
    };
    while let Ok(pct) = rx.try_recv() {
        on_progress(pct);
    }
    unregister_child(child_pid);
    if let Some(t) = stdout_thread { let _ = t.join(); }
    // Final containment/size verdict even when the child exited
    // before the next periodic scan.
    purge_staging_links(dest);
    let (size, _saw_link) = staging_scan(dest, limits.output_cap);
    if size > limits.output_cap {
        return Err(SevenFail::fatal(
            "추출 결과가 선언된 크기보다 너무 커서 멈췄어.".to_string(),
        ));
    }
    if !status.success() {
        let detail = stderr_thread
            .map(|t| t.join().unwrap_or_default())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let hint = password_hint(&detail);
        // stderr may quote paths; never shown raw.
        return Err(SevenFail {
            msg: "압축 해제에 실패했어. 파일이 손상됐을 수 있어.".to_string(),
            password: hint,
            cancelled: false,
            fallback: false,
            fatal: false,
        });
    }
    Ok(())
}

/// Extract-all fallback cap: when entry-name matching fails (7z decoded
/// a legacy name differently than we did), extracting everything and
/// matching by name/size is only sane below this total size.
pub(crate) const EXTRACT_ALL_FALLBACK_CAP: u64 = 1024 * 1024 * 1024;

/// Extract the given entries of an archive into `dest`, preserving
/// entry paths. ZIP entries the built-in reader can handle never touch
/// 7z; everything else tries, in order, the password known to work for
/// this archive, no password, and the session passwords. Final errors
/// carry the PASSWORD_REQUIRED / PASSWORD_WRONG contract prefix.
pub(crate) fn extract_entries(
    archive: &Path,
    dest: &Path,
    entries: &[String],
    contents: Option<&ArchiveContents>,
    on_progress: &dyn Fn(u32),
    cancelled: &dyn Fn() -> bool,
    low_priority: bool,
) -> Result<(), String> {
    extract_entries_inner(
        archive, dest, entries, contents, on_progress, cancelled, low_priority, true,
    )
}

/// `allow_extract_all`: the name-mismatch fallback that extracts the
/// whole archive (bounded). Disabled for metadata-sized reads, where
/// a ComicInfo.xml must never trigger a full solid-block decode.
#[allow(clippy::too_many_arguments)]
pub(crate) fn extract_entries_inner(
    archive: &Path,
    dest: &Path,
    entries: &[String],
    contents: Option<&ArchiveContents>,
    on_progress: &dyn Fn(u32),
    cancelled: &dyn Fn() -> bool,
    low_priority: bool,
    allow_extract_all: bool,
) -> Result<(), String> {
    // Listing-stage symlink defense: a requested entry that is a
    // link, shares its name with a link (7z extracts every copy by
    // name), or lives under a link directory is dropped from the
    // request. The rest of the book stays readable.
    let filtered_entries: Vec<String> = match contents {
        Some(c) if c.has_symlink() => {
            let link_names: Vec<String> = c
                .entries
                .iter()
                .filter(|e| e.is_symlink)
                .map(|e| entry_norm(&e.name))
                .collect();
            entries
                .iter()
                .filter(|name| {
                    let norm = entry_norm(name);
                    !link_names.iter().any(|link| {
                        norm == *link
                            || norm
                                .strip_prefix(link.as_str())
                                .map(|rest| rest.starts_with('/'))
                                .unwrap_or(false)
                    })
                })
                .cloned()
                .collect()
        }
        _ => entries.to_vec(),
    };
    if filtered_entries.is_empty() && !entries.is_empty() {
        // Everything requested was a link trap: nothing to extract,
        // and that is not an archive failure.
        return Ok(());
    }
    let entries: &[String] = &filtered_entries;
    let archive = first_part_path(archive);
    let key = cache_key(&archive);
    let passwords = session_passwords();
    let known = known_password(&key);
    let requested_encrypted = contents
        .map(|c| {
            entries.iter().any(|name| {
                c.find(name).map(|e| e.encrypted).unwrap_or(false)
            })
        })
        .unwrap_or(false);
    // Only a success that actually exercised encryption (or an archive
    // with nothing encrypted) proves a password verdict. Extracting a
    // plain ComicInfo from a partly-encrypted archive must not record
    // "no password needed" and poison later page extraction.
    let password_proven = requested_encrypted
        || contents.map(|c| !c.encrypted_any()).unwrap_or(false);
    let remember_if_proven = |candidate: &Option<String>| {
        if password_proven {
            remember_password(&key, candidate.clone());
        }
    };

    // Built-in ZIP path: exact name matching against the central
    // directory, so legacy-encoded names just work.
    if let Some(zip) = contents.and_then(|c| c.zip.as_ref()) {
        let found: Option<Vec<&ZipEntryInfo>> = entries
            .iter()
            .map(|name| {
                zip.entries
                    .iter()
                    .find(|e| &e.name == name)
                    .or_else(|| {
                        let norm = entry_norm(name);
                        zip.entries.iter().find(|e| entry_norm(&e.name) == norm)
                    })
            })
            .collect();
        if let Some(found) = found {
            let any_encrypted = found.iter().any(|e| e.encrypted);
            let candidates = password_candidates(&known, &passwords, any_encrypted);
            let mut zip_password_failed = false;
            let mut use_seven = candidates.is_empty();
            for candidate in &candidates {
                let mut attempt: Result<(), SevenFail> = Ok(());
                for (name, entry) in entries.iter().zip(found.iter()) {
                    let Some(out_path) = safe_join(dest, name) else {
                        attempt = Err(SevenFail::other("bad entry name".into()));
                        break;
                    };
                    if let Some(parent) = out_path.parent() {
                        let _ = fs::create_dir_all(fs_path(parent));
                    }
                    let mut out_file = match fs::File::create(fs_path(&out_path)) {
                        Ok(f) => f,
                        Err(e) => {
                            attempt = Err(SevenFail::other(e.to_string()));
                            break;
                        }
                    };
                    if let Err(fail) = zip_extract_entry(
                        &archive,
                        entry,
                        candidate.as_deref(),
                        &mut out_file,
                        cancelled,
                    ) {
                        attempt = Err(fail);
                        break;
                    }
                }
                match attempt {
                    Ok(()) => {
                        remember_if_proven(candidate);
                        return Ok(());
                    }
                    Err(fail) if fail.cancelled => return Err(fail.msg),
                    Err(fail) if fail.fallback => {
                        use_seven = true;
                        break;
                    }
                    Err(fail) if fail.password => {
                        zip_password_failed = true;
                        continue;
                    }
                    Err(_) => {
                        // Built-in ZIP reader failed for any other reason
                        // (SFX prefix offsets, exotic deflate, CRC...).
                        // Never let the new path break opening: 7z below
                        // is the judge, exactly as before v1.1.0.
                        use_seven = true;
                        break;
                    }
                }
            }
            if !use_seven && !zip_password_failed {
                // No candidates at all: encrypted, nothing to try.
                return Err(password_error(false));
            }
            // AES/exotic entries, or every password failed the built-in
            // check (password byte-encoding can differ): let 7z decide.
        }
    }

    // Declared output size for the requested entries, from the
    // listing. Duplicate-name entries count every copy (7z extracts
    // all of them by name). Unknown entries (no listing) get the
    // single-page ceiling as a bound instead of no bound.
    let declared: u64 = match contents {
        Some(c) => c
            .entries
            .iter()
            .filter(|e| {
                !e.is_symlink
                    && entries.iter().any(|name| {
                        name == &e.name || entry_norm(name) == entry_norm(&e.name)
                    })
            })
            .fold(0u64, |acc, e| acc.saturating_add(e.size)),
        None => MAX_SINGLE_PAGE_BYTES,
    };
    let total_declared = contents.map(|c| c.total_bytes()).unwrap_or(u64::MAX);
    // '@'-prefixed entry names cannot be passed to 7z literally
    // (listfile syntax): route them through bounded extract-all.
    let needs_extract_all = entries.iter().any(|e| e.starts_with('@'));
    let has_symlink = contents.map(|c| c.has_symlink()).unwrap_or(false);
    if needs_extract_all
        && (!allow_extract_all
            || total_declared > EXTRACT_ALL_FALLBACK_CAP
            || has_symlink)
    {
        return Err(format!("{FATAL_MARKER}이 항목 이름은 안전하게 추출할 수 없어."));
    }

    // 7z path with password attempts.
    let candidates = password_candidates(&known, &passwords, requested_encrypted);
    if candidates.is_empty() {
        return Err(password_error(false));
    }
    let mut last_msg = "압축 해제에 실패했어. 파일이 손상됐을 수 있어.".to_string();
    let mut saw_password_hint = requested_encrypted;
    // Extract-all is the expensive fallback: it runs at most once
    // per password candidate, and a non-password failure breaks the
    // loop, so it repeats only after a pure password failure (when
    // the next candidate may legitimately succeed).
    for candidate in &candidates {
        let named = if needs_extract_all {
            Err(SevenFail::other("at-entry".into()))
        } else {
            run_seven_extract(
                &archive,
                dest,
                entries,
                candidate.as_deref(),
                on_progress,
                cancelled,
                low_priority,
                &extract_limits(declared),
            )
        };
        match named {
            Ok(()) => {
                remember_if_proven(candidate);
                return Ok(());
            }
            Err(fail) if fail.cancelled => return Err(fail.msg),
            Err(fail) if fail.fatal => return Err(format!("{FATAL_MARKER}{}", fail.msg)),
            Err(fail) if fail.password => {
                saw_password_hint = true;
                last_msg = fail.msg;
                continue;
            }
            Err(fail) => {
                last_msg = fail.msg;
                // Name-spelling mismatch (or '@' entry): extract
                // everything (bounded by declared total + staging
                // monitor) and let the caller match by name/size.
                // Extract-all would materialize link entries the
                // listing already flagged; with links present the
                // named route is the only safe one.
                if allow_extract_all
                    && !has_symlink
                    && !entries.is_empty()
                    && total_declared <= EXTRACT_ALL_FALLBACK_CAP
                {
                    match run_seven_extract(
                        &archive,
                        dest,
                        &[],
                        candidate.as_deref(),
                        on_progress,
                        cancelled,
                        low_priority,
                        &extract_limits(total_declared),
                    ) {
                        Ok(()) => {
                            remember_if_proven(candidate);
                            return Ok(());
                        }
                        Err(f) if f.cancelled => return Err(f.msg),
                        Err(f) if f.fatal => return Err(format!("{FATAL_MARKER}{}", f.msg)),
                        Err(f) if f.password => {
                            saw_password_hint = true;
                            last_msg = f.msg;
                            continue;
                        }
                        Err(f) => {
                            last_msg = f.msg;
                        }
                    }
                }
                break;
            }
        }
    }
    if saw_password_hint {
        let tried = !passwords.is_empty() || matches!(&known, Some(Some(_)));
        Err(password_error(tried))
    } else {
        Err(last_msg)
    }
}

/// Extract one entry's bytes (ComicInfo.xml and other small files).
/// `max_bytes` is enforced before reading: declared size was checked
/// by the caller, and the extracted file's real size is checked
/// again here so a lying listing cannot force a huge allocation.
pub(crate) fn extract_entry_bytes(
    archive: &Path,
    entry_name: &str,
    contents: &ArchiveContents,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    const MAX_ENTRY_BYTES: u64 = 1024 * 1024;
    if let Some(entry) = contents.find(entry_name) {
        if entry.is_symlink {
            return Err("심링크 항목은 읽지 않았어.".to_string());
        }
        if entry.size > MAX_ENTRY_BYTES {
            return Err("항목이 너무 커.".to_string());
        }
    }
    if let Some(zip) = contents.zip.as_ref() {
        if let Some(entry) = zip.entries.iter().find(|e| e.name == entry_name) {
            let passwords = session_passwords();
            let candidates: Vec<Option<String>> = if entry.encrypted {
                passwords
                    .iter()
                    .take(MAX_AUTO_PASSWORD_CANDIDATES)
                    .cloned()
                    .map(Some)
                    .collect()
            } else {
                vec![None]
            };
            for candidate in &candidates {
                let mut buf: Vec<u8> = Vec::new();
                match zip_extract_entry(archive, entry, candidate.as_deref(), &mut buf, cancelled)
                {
                    Ok(()) => return Ok(buf),
                    Err(fail) if fail.cancelled => return Err(fail.msg),
                    Err(_) => continue,
                }
            }
        }
    }
    static STAGING_SEQ: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    let staging = StagingDir::create(std::env::temp_dir().join(format!(
        "viewshelf-entry-{}-{}-{}",
        std::process::id(),
        now_ms(),
        STAGING_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    )))?;
    let staging_path = staging.path().to_path_buf();
    extract_entries_inner(
        archive,
        &staging_path,
        std::slice::from_ref(&entry_name.to_string()),
        Some(contents),
        &|_| {},
        cancelled,
        false,
        false, // metadata-sized read: never extract the whole archive
    )?;
    let exact = safe_join(&staging_path, entry_name);
    let found = exact
        .filter(|p| contained_file(&staging_path, p))
        .or_else(|| {
            let base = entry_norm(entry_name).rsplit('/').next().unwrap_or("").to_string();
            find_file_named(&staging_path, &base, 0)
                .filter(|p| contained_file(&staging_path, p))
        });
    match found {
        Some(path) => read_file_limited(&path, MAX_ENTRY_BYTES)
            .ok_or_else(|| "항목을 읽지 못했어.".to_string()),
        None => Err("항목을 추출하지 못했어.".to_string()),
    }
}

/// Read a file only when its real size is within `max_bytes`
/// (metadata first, then a bounded read as backstop).
pub(crate) fn read_file_limited(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let md = fs::metadata(fs_path(path)).ok()?;
    if !md.is_file() || md.len() > max_bytes {
        return None;
    }
    let file = fs::File::open(fs_path(path)).ok()?;
    let mut buf = Vec::with_capacity(md.len() as usize);
    Read::by_ref(&mut &file)
        .take(max_bytes + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    Some(buf)
}

/// Bounded recursive search for a file by basename (extraction staging).
pub(crate) fn find_file_named(dir: &Path, base: &str, depth: usize) -> Option<PathBuf> {
    if depth > 6 {
        return None;
    }
    // Streamed: stop enumerating as soon as the file is found
    // (staging trees can hold thousands of extracted pages).
    let mut found = None;
    for_each_dir_entry_capped(dir, MAX_DIR_ENTRIES, &|| false, &mut |name, path, e| {
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            if let Some(hit) = find_file_named(&path, base, depth + 1) {
                found = Some(hit);
                return false;
            }
        } else if name == base {
            found = Some(path);
            return false;
        }
        true
    });
    found
}
