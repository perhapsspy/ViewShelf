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
   acquired cancellably so queued cover work yields. */
pub(crate) const MAX_SEVEN_CHILDREN: usize = 4;

pub(crate) struct SevenPermit;

pub(crate) fn acquire_seven_permit(cancelled: &dyn Fn() -> bool) -> Option<SevenPermit> {
    let (lock, cond) = seven_gate();
    let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if cancelled() {
            if *active < MAX_SEVEN_CHILDREN {
                cond.notify_one(); // pass a designated wakeup on
            }
            return None;
        }
        if *active < MAX_SEVEN_CHILDREN {
            *active += 1;
            return Some(SevenPermit);
        }
        let (guard, _) = cond
            .wait_timeout(active, std::time::Duration::from_millis(80))
            .unwrap_or_else(|e| e.into_inner());
        active = guard;
    }
}

impl Drop for SevenPermit {
    fn drop(&mut self) {
        let (lock, cond) = seven_gate();
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        cond.notify_one();
    }
}

fn seven_gate() -> &'static (Mutex<usize>, Condvar) {
    static GATE: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    GATE.get_or_init(|| (Mutex::new(0), Condvar::new()))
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

#[cfg(windows)]
pub(crate) const SEVEN_EXE: &[u8] = include_bytes!("../../../vendor/7z.exe");
#[cfg(windows)]
pub(crate) const SEVEN_DLL: &[u8] = include_bytes!("../../../vendor/7z.dll");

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
        static HASHES: OnceLock<([u8; 32], [u8; 32], String)> = OnceLock::new();
        let (exe_hash, dll_hash, dir_tag) = HASHES.get_or_init(|| {
            let exe_hash = sha256_of(SEVEN_EXE);
            let dll_hash = sha256_of(SEVEN_DLL);
            let tag: String = exe_hash[..8]
                .iter()
                .chain(dll_hash[..8].iter())
                .map(|b| format!("{b:02x}"))
                .collect();
            (exe_hash, dll_hash, tag)
        });
        let valid_pair = |bin: &Path| {
            !is_link(bin.parent().unwrap_or(bin))
                && seven_file_valid(bin, SEVEN_EXE.len(), exe_hash)
                && seven_file_valid(&bin.with_file_name("7z.dll"), SEVEN_DLL.len(), dll_hash)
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
            for (name, bytes, hash) in
                [("7z.dll", SEVEN_DLL, dll_hash), ("7z.exe", SEVEN_EXE, exe_hash)]
            {
                let target = dir.join(name);
                if seven_file_valid(&target, bytes.len(), hash) {
                    continue;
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
                    f.write_all(bytes).map_err(|e| e.to_string())?;
                }
                if is_link(&target) {
                    let _ = fs::remove_file(&target);
                }
                match fs::rename(&tmp, &target) {
                    Ok(()) => {}
                    Err(_) if seven_file_valid(&target, bytes.len(), hash) => {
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
                if !seven_file_valid(&target, bytes.len(), hash) {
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
