//! Filename-encoding + archive password session state.

use super::*;

/* ---------------- session state: encoding + passwords ----------------
   Set from the frontend via set_filename_encoding / submit_password /
   set_session_passwords. Passwords live only in memory here;
   persistence (when the user opts in) is DPAPI-wrapped in the DB
   (db::store_saved_passwords), loaded by main at startup. */

pub(crate) fn filename_encoding() -> &'static Mutex<String> {
    static ENC: OnceLock<Mutex<String>> = OnceLock::new();
    ENC.get_or_init(|| Mutex::new("auto".to_string()))
}

/// "auto" | "cp949" | "sjis" | "gbk" | "utf8". Changing it invalidates
/// cached listings, whose entry names were decoded with the old value.
pub fn set_filename_encoding(encoding: &str) {
    let value = match encoding {
        "cp949" | "sjis" | "gbk" | "utf8" => encoding,
        _ => "auto",
    };
    let mut guard = filename_encoding().lock().unwrap_or_else(|e| e.into_inner());
    if *guard != value {
        *guard = value.to_string();
        drop(guard);
        clear_contents_cache();
    }
}

pub(crate) fn current_encoding() -> String {
    filename_encoding().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Passwords typed during this session (most recent first) and the
/// saved list injected by the frontend, kept apart so re-injecting the
/// saved list never drops a password the user just typed.
pub(crate) struct PasswordState {
    pub(crate) submitted: Vec<String>,
    pub(crate) saved: Vec<String>,
    /// Archive cache-key -> password that worked for it (None = the
    /// archive needs no password). Avoids re-trying wrong passwords
    /// (expensive on solid archives) for every page.
    pub(crate) known: HashMap<String, Option<String>>,
}

pub(crate) fn password_state() -> &'static Mutex<PasswordState> {
    static PW: OnceLock<Mutex<PasswordState>> = OnceLock::new();
    PW.get_or_init(|| {
        Mutex::new(PasswordState {
            submitted: Vec::new(),
            saved: Vec::new(),
            known: HashMap::new(),
        })
    })
}

pub fn submit_password(password: &str) {
    if password.is_empty() {
        return;
    }
    let mut state = password_state().lock().unwrap_or_else(|e| e.into_inner());
    state.submitted.retain(|p| p != password);
    state.submitted.insert(0, password.to_string());
    state.submitted.truncate(32);
    // A newly submitted password must actually be tried on retry:
    // drop per-archive "known" verdicts (incl. a stale None recorded
    // from an unencrypted entry of a partly-encrypted archive).
    state.known.clear();
}

/// Forget every in-memory password: submitted, saved, and the
/// per-archive known verdicts (which hold plaintext too). Used by
/// forget-passwords and by turning password remembering off —
/// clearing only the saved list left typed/known plaintext alive
/// for the rest of the session.
pub fn clear_all_passwords() {
    let mut state = password_state().lock().unwrap_or_else(|e| e.into_inner());
    state.submitted.clear();
    state.saved.clear();
    state.known.clear();
}

thread_local! {
    /// Depth of `without_auto_passwords` scopes on this thread.
    static SUPPRESS_AUTO: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Run `f` with automatic session-password attempts suppressed:
/// `session_passwords()` reads empty inside, so listing/extraction
/// tries at most the per-archive proven password (known) or none.
/// Cover generation runs under this — filling a library grid must
/// not spray every saved password at every encrypted archive
/// (a full 7z run per wrong candidate, password visible in the
/// child argv each time). Opening the book is where candidates
/// are tried.
pub(crate) fn without_auto_passwords<T>(f: impl FnOnce() -> T) -> T {
    SUPPRESS_AUTO.with(|d| d.set(d.get() + 1));
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            SUPPRESS_AUTO.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    let _guard = Guard;
    f()
}

pub fn set_session_passwords(passwords: Vec<String>) {
    let mut state = password_state().lock().unwrap_or_else(|e| e.into_inner());
    // Stored oldest-first (frontend appends); try newest first, since
    // the most recently remembered password is the likeliest match
    // for the next volume of the same series.
    let mut saved: Vec<String> =
        passwords.into_iter().filter(|p| !p.is_empty()).take(64).collect();
    saved.reverse();
    state.saved = saved;
}

/// Automatic password attempts per operation are capped: every wrong
/// candidate costs a full 7z run (expensive on solid archives), and
/// an unbounded saved list would multiply that per page batch. The
/// remembered per-archive verdict and a freshly typed password are
/// always tried first, so the cap only trims stale saved entries.
pub(crate) const MAX_AUTO_PASSWORD_CANDIDATES: usize = 8;

/// Candidate passwords in try order: freshly submitted first, then saved.
pub(crate) fn session_passwords() -> Vec<String> {
    if SUPPRESS_AUTO.with(|d| d.get()) > 0 {
        return Vec::new();
    }
    let state = password_state().lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<String> = Vec::new();
    for pw in state.submitted.iter().chain(state.saved.iter()) {
        if !out.contains(pw) {
            out.push(pw.clone());
        }
    }
    out
}

pub(crate) fn known_password(archive_key: &str) -> Option<Option<String>> {
    password_state().lock().unwrap_or_else(|e| e.into_inner()).known.get(archive_key).cloned()
}

pub(crate) fn remember_password(archive_key: &str, password: Option<String>) {
    let mut state = password_state().lock().unwrap_or_else(|e| e.into_inner());
    if state.known.len() > 512 {
        state.known.clear();
    }
    state.known.insert(archive_key.to_string(), password);
}

/// Ordered password candidates for one operation. A remembered
/// verdict goes first but never *blocks* the session passwords: a
/// stale known value (wrong password, or None from a partly
/// encrypted archive) must not make a correct submitted password
/// untriable. When the requested entries are known encrypted, the
/// no-password attempt is pointless and skipped.
pub(crate) fn password_candidates(
    known: &Option<Option<String>>,
    passwords: &[String],
    requested_encrypted: bool,
) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = Vec::new();
    let push = |cand: Option<String>, out: &mut Vec<Option<String>>| {
        if !out.contains(&cand) {
            out.push(cand);
        }
    };
    if requested_encrypted {
        if let Some(Some(pw)) = known {
            push(Some(pw.clone()), &mut out);
        }
        for pw in passwords.iter().take(MAX_AUTO_PASSWORD_CANDIDATES) {
            push(Some(pw.clone()), &mut out);
        }
    } else {
        push(None, &mut out);
        if let Some(Some(pw)) = known {
            push(Some(pw.clone()), &mut out);
        }
        for pw in passwords.iter().take(MAX_AUTO_PASSWORD_CANDIDATES) {
            push(Some(pw.clone()), &mut out);
        }
    }
    out
}

/// Final password error for the frontend. The prefix is the contract:
/// PASSWORD_REQUIRED when no password was available to try,
/// PASSWORD_WRONG when candidates existed but none worked.
pub(crate) fn password_error(tried_any: bool) -> String {
    if tried_any {
        "PASSWORD_WRONG: 비밀번호가 맞지 않아.".to_string()
    } else {
        "PASSWORD_REQUIRED: 비밀번호가 걸린 압축파일이야.".to_string()
    }
}
