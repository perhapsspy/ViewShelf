//! Embedded 7-Zip binary + child-process safety (job objects).

use super::*;

/* ---------------- child process safety ----------------
   Every 7z child is registered; on app exit all children are killed.
   On Windows children are also assigned to a Job Object with
   KILL_ON_JOB_CLOSE, so even if the app is force-killed / crashes,
   no orphan 7z keeps eating CPU/disk. */

pub(crate) fn child_registry() -> &'static Mutex<std::collections::HashSet<u32>> {
    static REG: OnceLock<Mutex<std::collections::HashSet<u32>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attrs: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            class: i32,
            info: *mut c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // JOBOBJECT_EXTENDED_LIMIT_INFORMATION layout (x64).
    #[repr(C)]
    struct BasicLimitInfo {
        per_process_user_time: i64,
        per_job_user_time: i64,
        limit_flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    struct IoCounters {
        read_ops: u64, write_ops: u64, other_ops: u64,
        read_bytes: u64, write_bytes: u64, other_bytes: u64,
    }
    #[repr(C)]
    struct ExtendedLimitInfo {
        basic: BasicLimitInfo,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
    const JOB_OBJECT_LIMIT_ACTIVE_PROCESS: u32 = 0x8;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;

    fn job_handle() -> *mut c_void {
        static JOB: OnceLock<usize> = OnceLock::new();
        *JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job.is_null() {
                return 0;
            }
            let mut info: ExtendedLimitInfo = std::mem::zeroed();
            info.basic.limit_flags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            // Headroom above the in-process semaphore (4): the
            // startup self-check child is not semaphore-gated.
            info.basic.active_process_limit = 8;
            SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &mut info as *mut _ as *mut c_void,
                std::mem::size_of::<ExtendedLimitInfo>() as u32,
            );
            job as usize // intentionally leaked: closing it kills children
        }) as *mut c_void
    }

    /// Assign to the job; false when the child could not be
    /// jailed (job creation failed, process already gone, limit
    /// reached). The caller logs it: an unjailed child loses
    /// kill-on-close, which must never fail silently.
    pub fn assign(pid: u32) -> bool {
        unsafe {
            let job = job_handle();
            if job.is_null() {
                return false;
            }
            // PROCESS_SET_QUOTA | PROCESS_TERMINATE
            let process = OpenProcess(0x0100 | 0x0001, 0, pid);
            if process.is_null() {
                return false;
            }
            let ok = AssignProcessToJobObject(job, process) != 0;
            CloseHandle(process);
            ok
        }
    }

    pub fn kill(pid: u32) {
        unsafe {
            let process = OpenProcess(0x0001, 0, pid); // PROCESS_TERMINATE
            if !process.is_null() {
                TerminateProcess(process, 1);
                CloseHandle(process);
            }
        }
    }
}

pub(crate) fn register_child(pid: u32) {
    child_registry().lock().unwrap_or_else(|e| e.into_inner()).insert(pid);
    #[cfg(windows)]
    if !win_job::assign(pid) {
        // Meta only (no pid/path): the log allow-list carries it.
        emit_log("seven job_assign_failed");
    }
}

/* Global 7z concurrency gate. Cover workers (4) plus page
   extraction plus listing could previously spawn unbounded 7z
   children; past the Job Object limit, assignment silently
   failed and children ran unjailed. Every list/extract run now
   holds one of MAX_SEVEN_CHILDREN permits for its whole life,
   acquired cancellably so queued cover work yields.

   Priority: background work (covers, page thumbnails — the
   `low_priority` extraction flag) may never take the last slot,
   and never takes a freed slot while a user action is queued.
   On a slow removable drive four cover extractions otherwise
   held every slot and the page the user just clicked queued
   behind them with no priority at all (condvar wakeup order is
   arbitrary, so background could also win repeatedly). */
pub(crate) const MAX_SEVEN_CHILDREN: usize = 4;
/// Slots background 7z work must always leave for the user.
pub(crate) const SEVEN_USER_RESERVE: usize = 1;

#[derive(Default)]
pub(crate) struct SevenGateState {
    pub(crate) active: usize,
    pub(crate) waiting_user: usize,
}

impl SevenGateState {
    pub(crate) fn admissible(&self, background: bool) -> bool {
        if background {
            self.waiting_user == 0
                && self.active + SEVEN_USER_RESERVE < MAX_SEVEN_CHILDREN
        } else {
            self.active < MAX_SEVEN_CHILDREN
        }
    }
}

pub(crate) struct SevenPermit;

pub(crate) fn acquire_seven_permit(
    cancelled: &dyn Fn() -> bool,
    background: bool,
) -> Option<SevenPermit> {
    let (lock, cond) = seven_gate();
    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
    if cancelled() {
        return None;
    }
    if state.admissible(background) {
        state.active += 1;
        return Some(SevenPermit);
    }
    if !background {
        state.waiting_user += 1;
    }
    let result = loop {
        if cancelled() {
            break None;
        }
        if state.admissible(background) {
            state.active += 1;
            break Some(SevenPermit);
        }
        let (guard, _) = cond
            .wait_timeout(state, std::time::Duration::from_millis(80))
            .unwrap_or_else(|e| e.into_inner());
        state = guard;
    };
    if !background {
        state.waiting_user = state.waiting_user.saturating_sub(1);
        if result.is_none() {
            // A queued user action leaving may unblock background.
            cond.notify_all();
        }
    }
    result
}

impl Drop for SevenPermit {
    fn drop(&mut self) {
        let (lock, cond) = seven_gate();
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.active = state.active.saturating_sub(1);
        // notify_all: the next admissible waiter depends on the
        // priority mix; waking one background waiter must not
        // consume the wakeup a queued user action needed.
        cond.notify_all();
    }
}

fn seven_gate() -> &'static (Mutex<SevenGateState>, Condvar) {
    static GATE: OnceLock<(Mutex<SevenGateState>, Condvar)> = OnceLock::new();
    GATE.get_or_init(|| (Mutex::new(SevenGateState::default()), Condvar::new()))
}

pub(crate) fn unregister_child(pid: u32) {
    child_registry().lock().unwrap_or_else(|e| e.into_inner()).remove(&pid);
}

/// Kill every registered child process. Called on app exit so a hung
/// extraction can never keep the app (or the machine) hostage.
pub fn kill_all_children() {
    let pids: Vec<u32> = child_registry().lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
    for pid in pids {
        #[cfg(windows)]
        win_job::kill(pid);
        #[cfg(not(windows))]
        {
            let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
        }
    }
}

/* ---------------- embedded 7-Zip ---------------- */

// Deflate-compressed by build.rs (~1.1MB embedded instead of
// ~2.5MB raw); decompressed only when unpacking to temp, and the
// unpacked files are still verified against the SHA-256 of the
// decompressed originals below.
#[cfg(windows)]
pub(crate) const SEVEN_EXE_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/7z.exe.deflate"));
#[cfg(windows)]
pub(crate) const SEVEN_DLL_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/7z.dll.deflate"));

/// Inflate one embedded 7-Zip binary. The cap keeps a corrupt
/// embedded blob from expanding without bound; the real binaries
/// are well under it, and the caller hash-verifies the result.
/// (Not Windows-gated so the round-trip test runs on Linux too.)
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn seven_inflate(deflated: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    const MAX_SEVEN_LEN: u64 = 64 * 1024 * 1024;
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(deflated)
        .take(MAX_SEVEN_LEN + 1)
        .read_to_end(&mut out)
        .map_err(|_| "seven inflate failed".to_string())?;
    if out.len() as u64 > MAX_SEVEN_LEN {
        return Err("seven inflate failed".to_string());
    }
    Ok(out)
}

/// SHA-256 of a byte slice (embedded-binary verification).
#[cfg(windows)]
pub(crate) fn sha256_of(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

/// True when `path` exists as a plain (non-symlink/junction) file
/// whose SHA-256 matches the embedded original. Size alone is never
/// trusted: the unpack directory lives at a predictable temp path,
/// so a same-size planted binary must be detected and replaced.
#[cfg(windows)]
pub(crate) fn seven_file_valid(path: &Path, expected_len: usize, expected_hash: &[u8; 32]) -> bool {
    use sha2::{Digest, Sha256};
    let Ok(md) = fs::symlink_metadata(path) else { return false };
    if md.file_type().is_symlink() || !md.is_file() || md.len() != expected_len as u64 {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else { return false };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    &<[u8; 32]>::from(hasher.finalize()) == expected_hash
}

/// True when `dir` is (or became) a symlink/junction: never unpack
/// or execute through a redirected directory.
#[cfg(windows)]
pub(crate) fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Unpack the embedded 7z.exe/7z.dll to temp and return 7z.exe path.
/// The directory is keyed by the embedded content hash; reuse is
/// verified by SHA-256 of both files on every call (antivirus
/// quarantine or a planted same-size binary then self-heals by
/// re-unpacking), symlink/junction directories or files are never
/// followed, and a failed unpack is NOT cached: the next call
/// retries, falling back to a per-process directory when the shared
/// one is locked or redirected.
/// On non-Windows (dev only), falls back to `7z` on PATH.
pub(crate) fn seven_bin() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        static BIN: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
        // (exe len, exe hash, dll len, dll hash, dir tag) of the
        // decompressed originals; the decompressed bytes themselves
        // are dropped here and re-inflated only when unpacking, so
        // nothing extra stays resident.
        static META: OnceLock<Result<(usize, [u8; 32], usize, [u8; 32], String), String>> =
            OnceLock::new();
        let (exe_len, exe_hash, dll_len, dll_hash, dir_tag) = META
            .get_or_init(|| {
                let exe = seven_inflate(SEVEN_EXE_DEFLATE)?;
                let dll = seven_inflate(SEVEN_DLL_DEFLATE)?;
                let exe_hash = sha256_of(&exe);
                let dll_hash = sha256_of(&dll);
                let tag: String = exe_hash[..8]
                    .iter()
                    .chain(dll_hash[..8].iter())
                    .map(|b| format!("{b:02x}"))
                    .collect();
                Ok((exe.len(), exe_hash, dll.len(), dll_hash, tag))
            })
            .as_ref()
            .map_err(|e| e.clone())?;
        let valid_pair = |bin: &Path| {
            !is_link(bin.parent().unwrap_or(bin))
                && seven_file_valid(bin, *exe_len, exe_hash)
                && seven_file_valid(&bin.with_file_name("7z.dll"), *dll_len, dll_hash)
        };
        let cache = BIN.get_or_init(|| Mutex::new(None));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(bin) = guard.as_ref() {
            if valid_pair(bin) {
                return Ok(bin.clone());
            }
            *guard = None; // quarantined/planted/corrupt: unpack again
        }
        let unpack = |dir: &Path| -> Result<PathBuf, String> {
            if is_link(dir) {
                return Err("seven dir is a link".to_string());
            }
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            if is_link(dir) {
                return Err("seven dir is a link".to_string());
            }
            // DLL first: a usable exe must never appear without it.
            for (name, deflated, len, hash) in [
                ("7z.dll", SEVEN_DLL_DEFLATE, *dll_len, dll_hash),
                ("7z.exe", SEVEN_EXE_DEFLATE, *exe_len, exe_hash),
            ] {
                let target = dir.join(name);
                if seven_file_valid(&target, len, hash) {
                    continue;
                }
                let bytes = seven_inflate(deflated)?;
                if bytes.len() != len || &sha256_of(&bytes) != hash {
                    return Err("seven inflate verify failed".to_string());
                }
                // Write via a unique temp name + rename so concurrent
                // instances never see a half-written binary. A planted
                // symlink/file at the target is removed first (rename
                // onto a link must never write through it).
                static SEQ: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                let tmp = dir.join(format!(
                    "{name}.tmp{}-{}",
                    std::process::id(),
                    SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                ));
                // create_new: never write through a pre-planted
                // file/symlink at the temp name.
                {
                    use std::io::Write as _;
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&tmp)
                        .map_err(|e| e.to_string())?;
                    f.write_all(&bytes).map_err(|e| e.to_string())?;
                }
                if is_link(&target) {
                    let _ = fs::remove_file(&target);
                }
                match fs::rename(&tmp, &target) {
                    Ok(()) => {}
                    Err(_) if seven_file_valid(&target, len, hash) => {
                        let _ = fs::remove_file(&tmp);
                    }
                    Err(_) => {
                        // Locked by a running instance with stale
                        // content: one remove+rename retry, then the
                        // caller falls back to a per-process dir.
                        let _ = fs::remove_file(&target);
                        fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
                    }
                }
                if !seven_file_valid(&target, len, hash) {
                    return Err("seven unpack verify failed".to_string());
                }
            }
            Ok(dir.join("7z.exe"))
        };
        let shared = std::env::temp_dir().join(format!("viewshelf-7z-{dir_tag}"));
        let bin = match unpack(&shared) {
            Ok(bin) => bin,
            Err(_) => {
                let own = std::env::temp_dir()
                    .join(format!("viewshelf-7z-{dir_tag}-{}", std::process::id()));
                unpack(&own)?
            }
        };
        *guard = Some(bin.clone());
        Ok(bin)
    }
    #[cfg(not(windows))]
    {
        // Dev/test override so harnesses can substitute a fake 7z.
        if let Ok(p) = std::env::var("COMIC_VIEWER_7Z") {
            return Ok(PathBuf::from(p));
        }
        Ok(PathBuf::from("7z"))
    }
}

pub(crate) fn seven_command() -> Result<Command, String> {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(seven_bin()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::seven_inflate;
    use std::io::Write as _;

    #[test]
    fn seven_inflate_round_trip() {
        let raw: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(&raw).unwrap();
        let deflated = enc.finish().unwrap();
        assert!(deflated.len() < raw.len());
        assert_eq!(seven_inflate(&deflated).unwrap(), raw);
        assert!(seven_inflate(b"not deflate").is_err());
    }
}
