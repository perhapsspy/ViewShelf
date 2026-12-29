// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "256"]

mod core;
mod db;
mod delete;
mod rename;
mod library;
mod registry;

use library::Item;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};

struct AppState {
    // Arc so async commands can clone it before awaiting
    // (State borrows cannot cross an await point).
    settings: Arc<Mutex<Value>>,
    initial_target: Mutex<Option<String>>,
    /// Target from a second instance, kept until the frontend takes
    /// it: the open-target event alone can be lost if it fires before
    /// the frontend listener is registered.
    pending_target: Mutex<Option<String>>,
    /// Bumped to cancel/invalidate an in-flight folder scan.
    scan_gen: Arc<AtomicU64>,
    /// Bumped to cancel/invalidate an in-flight archive listing/open.
    extract_gen: Arc<AtomicU64>,
    /// Bumped to cancel in-flight page extraction (user jumped pages,
    /// switched volumes, or an urgent page preempts prefetch).
    page_gen: Arc<AtomicU64>,
    /// Bumped to cancel all cover-thumbnail work (lowest priority).
    cover_gen: Arc<AtomicU64>,
}

fn default_settings() -> Value {
    json!({
        "direction": "ltr",
        "spread": false,
        "coverAlone": true,
        "fit": "screen",
        "modePref": "auto",
        "webtoonWidth": 900,
        "webtoonGap": 0,
        "background": "#111111",
        "glassTransparency": 45,
        "backgroundTransparency": 0,
        "autoNextVolume": true,
        "startMode": "windowed",
        "libraryView": "grid",
        "libraryBasis": "title",
        "libraryOrder": "asc",
        "libraryMetaInfo": true,
        "resumeEnabled": true,
        "progressCap": 200,
        "recentFoldersEnabled": true,
        "textFontSize": 18,
        "textLineHeight": 1.7,
        "textMargin": 24,
        "textTheme": "dark",
        "recentFolders": [],
        "parseNameTags": true,
        "language": "auto",
        "settingsVersion": 7,
        "schemaVersion": 7,
        "windowState": null,
        "contextMenuOptOut": false,
        "trimMargins": false,
        "trimStrength": 24,
        "magnifier": false,
        "brightness": 100,
        "contrast": 100,
        "gamma": 100,
        "grayscale": false,
        "invert": false,
        "noUpscale": false,
        "spreadOffset": false,
        "rememberPasswords": false,
        "thumbEncrypt": true,
        "thumbCapMb": 200,
        "thumbCapCount": 2000,
        "thumbExpireDays": 30,
        "thumbClearOnExit": false,
        "scrollPreset": "smooth",
        "wheelScale": 1.4,
        "touchpadScale": 1.0,
        "smoothScrollMs": 280,
        "scrollEasing": "easeOut",
        "inertiaFriction": 0.94,
        "keyboardScrollPct": 45,
        "menuPinned": false,
        "libraryThumbSize": 170,
        "cullAutoAdvance": true,
        "cullWriteXmp": true,
        "cullPairDelete": true,
        "exifOverlay": false,
        "histogram": false,
        "pluginNoticeRawDismissed": false,
        "pluginNoticePdfDismissed": false,
        "autoUpdateCheck": true,
        "holdZoom": true,
        "convertDismissedPaths": [],
        // LUT preview (page mode only): selected is
        // "" | "preset:<id>" | "file:<path>".
        "lutEnabled": false,
        "lutSelected": "",
        "lutStrength": 100,
        "lutUserFiles": [],
    })
}

/// Portable: settings live next to the exe when that folder is writable,
/// otherwise under %APPDATA%\ViewShelf. The write probe runs once
/// per process (cached): config_dir() is called on every log line and
/// settings save, and must not touch the disk each time. The probe
/// name is unique and created with create_new, so it never truncates
/// or follows a pre-planted file/symlink of a predictable name.
fn config_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let probe = dir.join(format!(
                    ".viewshelf-write-test-{}-{stamp}",
                    std::process::id()
                ));
                let writable = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&probe)
                    .is_ok();
                let _ = fs::remove_file(&probe);
                if writable {
                    return dir.to_path_buf();
                }
            }
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            return choose_appdata_config_dir(Path::new(&appdata));
        }
        std::env::temp_dir().join("viewshelf")
    })
    .clone()
}

/// %APPDATA% fallback folder, with pre-2.0 continuity: when the exe
/// folder is not writable and the old %APPDATA%\Comic Viewer folder
/// holds the database (either name — viewshelf.db there means the
/// rename migration already ran inside it), keep using that folder
/// so settings/thumbnails carry over instead of starting fresh
/// under %APPDATA%\ViewShelf. Once a viewshelf.db exists in the
/// new folder it wins and the legacy folder is left untouched.
fn choose_appdata_config_dir(appdata: &Path) -> PathBuf {
    let new_dir = appdata.join("ViewShelf");
    if new_dir.join("viewshelf.db").exists() {
        return new_dir;
    }
    let legacy_dir = appdata.join("Comic Viewer");
    if legacy_dir.join("comic-viewer.db").exists()
        || legacy_dir.join("viewshelf.db").exists()
    {
        return legacy_dir;
    }
    new_dir
}

fn settings_path() -> PathBuf {
    config_dir().join("viewshelf-settings.json")
}

/// Pre-2.0 settings JSON fallback name; read once for migration,
/// then removed like the current-name fallback (see load_settings).
fn legacy_settings_path() -> PathBuf {
    config_dir().join("comic-viewer-settings.json")
}

/// Single-file DB next to the exe (config_dir falls back to
/// %APPDATA% only when the exe folder is not writable): settings and
/// thumbnail blobs live here, nowhere else.
fn db_path() -> PathBuf {
    config_dir().join("viewshelf.db")
}

/// Pre-2.0 DB migration, run before db::init: if viewshelf.db is
/// absent and comic-viewer.db is present in the config folder,
/// rename it into place (copy via a temp sibling when rename
/// fails, e.g. a locked file; if that fails too, db::init simply
/// creates a fresh DB). When both exist the new DB wins and the
/// old file is left untouched. Returns true when a migration
/// happened. Pure filesystem logic, unit-tested below.
fn migrate_legacy_db_file(dir: &Path) -> bool {
    let new_db = dir.join("viewshelf.db");
    let old_db = dir.join("comic-viewer.db");
    if new_db.exists() || !old_db.exists() {
        return false;
    }
    let migrated = fs::rename(&old_db, &new_db).is_ok() || {
        // Copy to a temp sibling first so a partial copy never
        // poses as the migrated DB.
        let tmp = dir.join(format!(".viewshelf-db-migrating-{}", std::process::id()));
        let copied = fs::copy(&old_db, &tmp).is_ok() && fs::rename(&tmp, &new_db).is_ok();
        if copied {
            let _ = fs::remove_file(&old_db);
        } else {
            let _ = fs::remove_file(&tmp);
        }
        copied
    };
    if migrated {
        // A hot journal from a crashed pre-2.0 run belongs with the
        // DB; move it alongside so SQLite can still roll back.
        let old_journal = dir.join("comic-viewer.db-journal");
        let new_journal = dir.join("viewshelf.db-journal");
        if old_journal.exists() && !new_journal.exists() {
            let _ = fs::rename(&old_journal, &new_journal);
        }
    }
    migrated
}

fn thumb_policy(settings: &Value) -> db::ThumbPolicy {
    let cap_mb = settings["thumbCapMb"].as_u64().unwrap_or(200).clamp(10, 4096);
    db::ThumbPolicy {
        cap_bytes: cap_mb * 1024 * 1024,
        cap_count: settings["thumbCapCount"].as_u64().unwrap_or(2000).clamp(50, 50_000),
        expire_days: settings["thumbExpireDays"].as_u64().unwrap_or(30).min(3650),
        encrypt: settings["thumbEncrypt"].as_bool().unwrap_or(true),
    }
}

fn cache_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| migrate_legacy_cache_dir(&std::env::temp_dir()))
        .clone()
}

/// Extraction cache under temp/viewshelf-cache. A pre-2.0
/// comic-viewer-cache is renamed into place when the new folder
/// does not exist yet (best-effort: a failed rename just starts
/// with a fresh cache). When both exist the new one wins and the
/// old folder is left for the OS temp cleaner.
fn migrate_legacy_cache_dir(temp: &Path) -> PathBuf {
    let new_root = temp.join("viewshelf-cache");
    let old_root = temp.join("comic-viewer-cache");
    if !new_root.exists() && old_root.exists() {
        let _ = fs::rename(&old_root, &new_root);
    }
    new_root
}

fn load_settings() -> Value {
    let defaults = default_settings();
    let mut settings = defaults.clone();
    let mut migrated = false;
    let mut legacy_passwords: Option<Value> = None;
    // Pre-2.0 rename migration: comic-viewer.db -> viewshelf.db in
    // the config folder, before the DB is opened.
    if migrate_legacy_db_file(&config_dir()) {
        log_line("db migrated");
    }
    // DB first (settings + thumbnails in one portable file). init()
    // enforces nothing; the user's real thumbnail policy is applied
    // below, after settings are known, so raised caps are honored
    // from the first enforcement.
    let db_status = db::init(&db_path());
    log_line(&format!("db init status={db_status}"));
    let mut from_db = false;
    if let Some(text) = db::load_settings_json() {
        match serde_json::from_str::<Value>(&text) {
            Ok(saved) => {
                from_db = true;
                // Schema migration (versionless / settingsVersion /
                // schemaVersion shapes) is a pure, unit-tested
                // function in db.rs; existing values are preserved.
                let m = db::migrate_settings(&saved, &defaults);
                settings = m.settings;
                migrated = m.migrated;
                legacy_passwords = m.legacy_passwords;
            }
            Err(_) => {
                // Unparseable settings: discard and take over with
                // defaults (schema policy — never block on old state).
                log_line("settings parse_failed");
            }
        }
    }
    if !from_db {
        // One-time migration from the pre-DB settings JSON (current
        // name first, then the pre-2.0 comic-viewer-settings.json).
        let legacy_text = fs::read_to_string(settings_path())
            .or_else(|_| fs::read_to_string(legacy_settings_path()));
        if let Ok(text) = legacy_text {
            match serde_json::from_str::<Value>(&text) {
                Ok(saved) => {
                    let m = db::migrate_settings(&saved, &defaults);
                    settings = m.settings;
                    legacy_passwords = m.legacy_passwords;
                    migrated = true;
                }
                Err(_) => {
                    log_line("settings legacy_parse_failed");
                }
            }
        }
    }
    // Saved passwords used to live as plaintext in settings (stripped
    // by migrate_settings). Move them into DPAPI-wrapped DB storage.
    // If wrapping fails, the passwords are dropped rather than kept
    // in plaintext.
    if let Some(legacy) = legacy_passwords {
        migrated = true;
        let list: Vec<String> = legacy
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .filter(|p| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if !list.is_empty()
            && settings["rememberPasswords"] == json!(true)
            && db::is_ready()
        {
            let stored = db::store_saved_passwords(&list);
            log_line(&format!("passwords migrated stored={stored}"));
        }
    }
    db::set_policy_deferred(thumb_policy(&settings));
    if migrated || !from_db {
        persist_settings(&settings);
        // Settings now live in the DB; remove the legacy JSON so a
        // stale copy (possibly with saved passwords) does not linger.
        // Only when the DB actually holds the settings now.
        if db::is_ready() && db::load_settings_json().is_some() {
            let _ = fs::remove_file(settings_path());
            let _ = fs::remove_file(legacy_settings_path());
        }
    }
    settings
}

fn persist_settings(settings: &Value) -> bool {
    // Defense in depth: plaintext saved passwords must never reach
    // disk through settings, whatever the caller put in the value.
    let mut clean = settings.clone();
    if let Some(obj) = clean.as_object_mut() {
        obj.remove("savedPasswords");
    }
    // Every persisted settings value carries the current schema
    // stamp, whatever the caller put in the value.
    db::stamp_settings_schema(&mut clean);
    let settings = &clean;
    let text = serde_json::to_string(settings).unwrap_or_default();
    if db::save_settings_json(&text) {
        return true;
    }
    // DB unavailable (unwritable folder etc.): legacy JSON fallback so
    // settings still survive the run.
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(
        &path,
        serde_json::to_string_pretty(settings).unwrap_or_default(),
    )
    .is_ok()
}

/// Append-only diagnostic log next to the settings file, so a user who
/// hits an open failure can send the reason instead of guessing.
/// Rotated past ~1MB (one generation kept); never blocks on errors.
fn log_path() -> PathBuf {
    // Pre-2.0 comic-viewer.log is left as-is; new lines go here.
    config_dir().join("viewshelf.log")
}
/// Privacy-first: the log must never contain filenames, paths,
/// titles, or author names. Only stage names, error kinds, formats,
/// and booleans are recorded. As a backstop, every line is rebuilt
/// from an allow-list of tokens: a token survives only if it is a
/// known stage/kind word or a `key=value` pair whose key is known
/// and whose value is a short [a-z0-9_.+-] token (numbers, booleans,
/// version strings, whitelisted extensions). Anything else — a path,
/// a title, a panic message a caller formatted in — is dropped, not
/// merely character-filtered.
const LOG_TOKENS: &[&str] = &[
    "start", "version", "os", "db", "init", "status", "settings",
    "parse_failed", "legacy_parse_failed", "preserved", "passwords",
    "migrated", "stored", "resolve_target", "open_book", "get_pages", "get_page_thumb",
    "get_cover", "scan", "failed", "panic", "kind", "at", "ext",
    "selfcheck", "cache_writable", "temp_writable", "seven_unpacked",
    "seven_runs", "thumbs", "cleared", "count", "ui", "log", "opened",
    "by", "user", "clear_cache", "ok", "event", "init_failed",
    "delete", "reveal", "rename", "plugin", "photo", "mark", "download", "installed", "rejected",
    "save_settings_failed", "page_extract_failed", "open_failed", "integrity",
    // Thumbnail failure meta (cover.rs log_thumb_failure) and the
    // archive entry-list command.
    "thumb", "list_archive_entries", "wheel_no_turn",
    "seven", "job_assign_failed",
];
const LOG_KEYS: &[&str] = &[
    "version", "os", "status", "kind", "at", "ext", "count",
    "cache_writable", "temp_writable", "seven_unpacked", "seven_runs",
    "preserved", "stored", "ok",
    // Thumbnail failure meta: stage/format/dimensions/size/fallback
    // are enums and numbers, never filenames.
    "stage", "format", "w", "h", "bytes", "fallback",
    // Wheel no-turn meta (stage.js): state enums/numbers only.
    "reason", "mode", "fit", "spread", "dir", "zoom", "deltaY", "deltaX",
    "deltaMode", "accum", "page", "pages", "armed", "anim", "focus", "ui",
    "thumb", "settings", "streak", "steps", "scrollTop", "scrollMax", "plugin", "rating", "flag",
];

fn sanitize_log(msg: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut out_len = 0usize;
    for token in msg.split_whitespace() {
        if out_len >= 400 {
            break;
        }
        // Timestamp brackets etc. never survive: token must match
        // the allow-list exactly or be a known key=value pair.
        if LOG_TOKENS.contains(&token) {
            out_len += token.len() + 1;
            out.push(token.to_string());
            continue;
        }
        if let Some((key, value)) = token.split_once('=') {
            let value_ok = !value.is_empty()
                && value.len() <= 32
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | ':'));
            if LOG_KEYS.contains(&key) && value_ok {
                out_len += key.len() + value.len() + 2;
                out.push(format!("{key}={value}"));
            }
        }
        // Everything else is dropped entirely.
    }
    if out.is_empty() {
        "event".to_string()
    } else {
        out.join(" ")
    }
}

/// Classify an error into a non-identifying kind for the log. The
/// full message still goes to the user's own screen (toast), never
/// to the log file.
fn err_kind(err: &str) -> &'static str {
    if err.starts_with("PASSWORD_REQUIRED") {
        "password_required"
    } else if err.starts_with("PASSWORD_WRONG") {
        "password_wrong"
    } else if err.contains("취소") {
        "cancelled"
    } else if err.contains("이미지가 없") || err.contains("이미지를 찾지 못") {
        "no_images"
    } else if err.contains("분할") {
        "split_missing_part"
    } else if err.contains("중첩") {
        "nested"
    } else if err.contains("경로를 찾지 못") {
        "path_not_found"
    } else if err.contains("지원하지 않는") {
        "unsupported"
    } else if err.contains("너무 많") || err.contains("너무 커") || err.contains("너무 깊이") {
        "too_large"
    } else if err.contains("목록") || err.contains("읽지 못") {
        "list_failed"
    } else if err.contains("해제") || err.contains("추출") {
        "extract_failed"
    } else if err.contains("7-Zip") {
        "seven_failed"
    } else if err.contains("내부 오류") {
        "internal"
    } else {
        "other"
    }
}

/// Extension only, from a whitelist — never a filename-derived
/// suffix (a crafted name like "title.cbz" is fine, but
/// "my-diary-2026.1234567890" must not leak its tail).
fn ext_only(path: &str) -> String {
    const KNOWN: &[&str] = &[
        ".zip", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".tar", ".cbt",
        ".tgz", ".txz", ".tbz2", ".tzst", ".gz", ".xz", ".bz2", ".zst",
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif", ".jxl",
        ".bmp", ".jfif", ".tif", ".tiff", ".hif", ".heic", ".heif",
        ".epub", ".txt", ".docx", ".hwpx", ".pdf", ".doc", ".hwp",
    ];
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    let lower = name.to_lowercase();
    for ext in KNOWN {
        if lower.ends_with(ext) {
            return ext.to_string();
        }
    }
    // Split-volume suffixes (.001, .part1.rar handled above, .r00).
    if let Some(dot) = lower.rfind('.') {
        let suffix = &lower[dot + 1..];
        if (suffix.len() == 3 && suffix.chars().all(|c| c.is_ascii_digit()))
            || (suffix.len() == 3
                && suffix.starts_with('r')
                && suffix[1..].chars().all(|c| c.is_ascii_digit()))
        {
            return ".split".to_string();
        }
    }
    ".none".to_string()
}

/// Log size ceiling. Past it the log rotates to viewshelf.log.1
/// (one generation kept, older rotations removed) instead of the
/// old truncate-on-overflow, which destroyed exactly the history
/// a user would send after a failure.
const LOG_MAX_BYTES: u64 = 1_000_000;

#[derive(Default)]
struct LogState {
    /// Current log size, tracked in memory after the first stat so
    /// log_line does not metadata()+create_dir_all() on every call
    /// (it runs on cover/scan worker threads). None = not stat'ed yet.
    size: Option<u64>,
    parent_ready: bool,
}

fn rotated_log_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

fn rotate_log(path: &Path) {
    let rotated = rotated_log_path(path);
    let _ = fs::remove_file(&rotated);
    // Prune any older generations a previous scheme may have left.
    for n in 2..=4 {
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".{n}"));
        let _ = fs::remove_file(PathBuf::from(name));
    }
    if fs::rename(path, &rotated).is_err() {
        // Rename can fail while another process holds the file;
        // truncating still bounds the size.
        let _ = fs::remove_file(path);
    }
}

/// Append one already-sanitized line, rotating first when the cap
/// would be exceeded. Split from log_line so rotation is unit
/// testable against a temp path. Never blocks the caller on errors.
fn append_log_line(path: &Path, msg: &str, cap: u64, state: &mut LogState) {
    use std::io::Write;
    if !state.parent_ready {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        state.parent_ready = true;
    }
    let size = *state
        .size
        .get_or_insert_with(|| fs::metadata(path).map(|m| m.len()).unwrap_or(0));
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("[{secs}] {msg}\n");
    if size > 0 && size + line.len() as u64 > cap {
        rotate_log(path);
        state.size = Some(0);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        if f.write_all(line.as_bytes()).is_ok() {
            state.size = Some(state.size.unwrap_or(0) + line.len() as u64);
        }
    }
}

pub fn log_line(msg: &str) {
    // Serialized: concurrent cover/scan workers must not interleave
    // partial lines or race the rotation rename.
    static STATE: std::sync::OnceLock<Mutex<LogState>> = std::sync::OnceLock::new();
    let msg = sanitize_log(msg);
    let path = log_path();
    let mut state = STATE
        .get_or_init(|| Mutex::new(LogState::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    append_log_line(&path, &msg, LOG_MAX_BYTES, &mut state);
}

#[tauri::command]
fn log_event(message: String) {
    // Frontend sends "<stage> kind=<kind>" only. Enforce that exact
    // shape here (stage/kind from fixed vocabularies); anything else
    // is logged as a bare ui event. sanitize_log is the backstop.
    const STAGES: &[&str] = &[
        "init_failed",
        "save_settings_failed",
        "page_extract_failed",
        "open_failed",
    ];
    const KINDS: &[&str] = &[
        "password_required", "password_wrong", "cancelled", "no_images",
        "split_missing_part", "nested", "path_not_found", "unsupported",
        "too_large", "list_failed", "extract_failed", "seven_failed",
        "internal", "other",
    ];
    let mut parts = message.split_whitespace();
    let stage = parts.next().unwrap_or("");
    let kind = parts
        .next()
        .and_then(|t| t.strip_prefix("kind="))
        .unwrap_or("");
    if STAGES.contains(&stage) && KINDS.contains(&kind) && parts.next().is_none() {
        log_line(&format!("ui {stage} kind={kind}"));
    } else {
        log_line("ui event");
    }
}

/// Non-identifying panic classification. Panic messages can embed
/// user strings (the v1.1.0 char-boundary panic quoted a filename
/// character), so the message itself is never logged.
fn panic_kind(payload: &(dyn std::any::Any + Send)) -> &'static str {
    let msg: &str = if let Some(s) = payload.downcast_ref::<&str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.as_str()
    } else {
        return "unknown";
    };
    if msg.contains("char boundary") {
        "char_boundary"
    } else if msg.contains("index out of bounds") {
        "index_oob"
    } else if msg.contains("called `Option::unwrap()`") || msg.contains("called `Result::unwrap()`") {
        "unwrap_none"
    } else if msg.contains("capacity overflow") || msg.contains("overflow") {
        "overflow"
    } else {
        "other"
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let kind = panic_kind(info.payload());
        // Source location only (our file/line), never the message.
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or("?"), l.line()))
            .unwrap_or_else(|| "unknown".to_string());
        log_line(&format!("panic kind={kind} at={loc}"));
    }));
}

/// Run a blocking open-path operation; a panic becomes a plain error
/// (logged by kind) instead of killing the task/app.
fn guarded<T>(
    stage: &str,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(payload) => {
            log_line(&format!("{stage} panic kind={}", panic_kind(&*payload)));
            Err("여는 중 내부 오류가 발생했어. 다시 시도해줘.".to_string())
        }
    }
}

/// Open a file path or URL with the OS default handler.
fn shell_open(target: &str) {
    #[cfg(windows)]
    {
        // ShellExecuteW directly: no cmd.exe, no PATH/CWD lookup,
        // and the target is one argument (no shell quoting games).
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show_cmd: i32,
            ) -> *mut std::ffi::c_void;
        }
        let wide = |text: &str| -> Vec<u16> {
            text.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let operation = wide("open");
        let file = wide(target);
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

/// Open the diagnostic log in the OS default viewer. The log contains
/// no filenames/paths (see sanitize_log), so it is safe to share.
#[tauri::command]
fn open_log() {
    let path = log_path();
    if !path.exists() {
        log_line("log opened by user");
    }
    shell_open(&path.to_string_lossy());
}

/// Open the support page in the external browser. The URL is a
/// fixed constant — the frontend cannot ask for arbitrary URLs.
#[tauri::command]
fn open_support_link() {
    shell_open("https://www.buymeacoffee.com/perhapsspy");
}

/// Play a video file with the OS default player. Extension and
/// existence are validated; the frontend cannot open arbitrary
/// programs through this.
#[tauri::command]
fn open_video(path: String) -> Result<(), String> {
    if !crate::core::is_video_name(&path) || !Path::new(&path).is_file() {
        return Err("unsupported".to_string());
    }
    shell_open(&path);
    Ok(())
}

fn exe_path_string() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// First existing file/folder path from argv (skips flags and the exe
/// path). Relative paths resolve against `cwd` when given: a second
/// instance's relative argument is relative to *its* working folder,
/// not the already-running instance's.
fn target_from_argv(argv: &[String], cwd: Option<&str>) -> Option<String> {
    for arg in argv.iter().skip(1) {
        if arg.is_empty() || arg.starts_with('-') {
            continue;
        }
        let path = Path::new(arg);
        if path.is_absolute() {
            if path.exists() {
                return Some(arg.clone());
            }
        } else if let Some(cwd) = cwd {
            let joined = Path::new(cwd).join(path);
            if joined.exists() {
                return Some(joined.to_string_lossy().into_owned());
            }
        } else if path.exists() {
            return Some(arg.clone());
        }
    }
    None
}

/// Register the Explorer context menu if needed. Because the exe is
/// portable, re-register whenever the exe path changed since last time.
/// The opt-out decision is read synchronously; everything that
/// spawns reg.exe (the already-registered query and the write
/// itself, only needed when the exe moved) runs on a background
/// thread so it never delays the first window.
fn ensure_context_menu(app: &AppHandle) {
    let exe = exe_path_string();
    {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
        if settings["contextMenuOptOut"] == json!(true) {
            return;
        }
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // Already pointing at this exe? The registry itself is the
        // source of truth (v1.6.0 settings consolidation: the old
        // contextMenuRegistered/Command settings duplicated it).
        // The query spawns reg.exe (time-capped at 5s): it must
        // not run on the setup/UI thread either.
        if registry::registered_command().as_deref()
            == Some(registry::command_for(&exe, "%1").as_str())
        {
            return;
        }
        // The user may have opted out since the decision above.
        {
            let state = app.state::<AppState>();
            let settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
            if settings["contextMenuOptOut"] == json!(true) {
                return;
            }
        }
        let res = registry::register(&exe);
        if res["ok"] == json!(true) {
            let state = app.state::<AppState>();
            let settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
            if settings["contextMenuOptOut"] == json!(true) {
                // Opted out while registering: undo it.
                drop(settings);
                let _ = registry::unregister();
                return;
            }
            drop(settings);
            // Nothing to persist: registration state lives in the
            // registry, opt-out in settings.
        }
    });
}

fn progress_emitter(app: AppHandle) -> impl Fn(u32) + Send + 'static {
    move |percent| {
        let _ = app.emit("extract-progress", percent);
    }
}

/// Runtime asset-protocol scope: the static config scope is empty.
/// Only the extraction cache and the exact folder/file the user
/// opens become readable through asset: URLs — never the parent
/// directory recursively (that exposed every sibling book and
/// everything beside it). Sibling books are allowed when they
/// themselves are opened, one target at a time.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum AssetTarget {
    Dir(PathBuf, bool), // path, recursive
    File(PathBuf),
}

/// Decide the scope grant for one opened path. Pure apart from the
/// caller's canonicalization, so the policy is unit-testable:
/// - a folder book/library folder: itself, recursive — except a
///   filesystem root or the home directory / its ancestor, which
///   get non-recursive only (direct files readable, the whole
///   subtree never granted in one call; child books are granted
///   when opened);
/// - an image file: its folder non-recursively (sibling pages);
/// - any other file (archive/text): the file alone — its pages
///   come from the cache, not from beside it.
fn asset_scope_targets(canon: &Path, is_dir: bool, home: Option<&Path>) -> Vec<AssetTarget> {
    if is_dir {
        let is_root = canon.parent().is_none();
        let home_or_ancestor = home
            .map(|h| h == canon || h.starts_with(canon))
            .unwrap_or(false);
        return vec![AssetTarget::Dir(
            canon.to_path_buf(),
            !(is_root || home_or_ancestor),
        )];
    }
    if core::is_image_name(&canon.to_string_lossy()) {
        if let Some(parent) = canon.parent() {
            return vec![AssetTarget::Dir(parent.to_path_buf(), false)];
        }
    }
    vec![AssetTarget::File(canon.to_path_buf())]
}

fn allow_asset_path(app: &AppHandle, path: &Path) {
    // Validate before granting: the path must exist, must not be
    // a device-namespace path, and is canonicalized so symlink /
    // ".." spellings grant the real target, not the spelling.
    if core::is_device_namespace_path(&path.to_string_lossy()) {
        return;
    }
    // Fast path: same spelling already granted this session —
    // skip the NAS stat/canonicalize entirely (get_pages batches
    // repeat the same archive path constantly).
    static GRANTED_PATHS: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let granted = GRANTED_PATHS
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    let spelling = path.to_string_lossy().into_owned();
    if granted.lock().unwrap_or_else(|e| e.into_inner()).contains(&spelling) {
        return;
    }
    let Ok(md) = fs::metadata(library::fs_path(path)) else {
        return;
    };
    let Ok(canon) = fs::canonicalize(library::fs_path(path)) else {
        return;
    };
    static HOME_CANON: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let home = HOME_CANON.get_or_init(|| {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .and_then(|h| fs::canonicalize(h).ok())
    });
    let targets = asset_scope_targets(&canon, md.is_dir(), home.as_deref());
    {
        let mut g = granted.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 4096 { g.clear(); }
        g.insert(spelling);
    }
    // Dedupe: allow_directory compiles glob patterns and takes the
    // scope lock on every call, and callers (get_pages batches,
    // scans) repeat the same targets constantly. The scope only
    // ever grows during a run, so remembering grants is safe.
    static ALLOWED: std::sync::OnceLock<Mutex<std::collections::HashSet<AssetTarget>>> =
        std::sync::OnceLock::new();
    let scope = app.asset_protocol_scope();
    let mut allowed = ALLOWED
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if allowed.len() > 4096 {
        allowed.clear();
    }
    for target in targets {
        if allowed.insert(target.clone()) {
            match &target {
                AssetTarget::Dir(dir, recursive) => {
                    let _ = scope.allow_directory(dir, *recursive);
                }
                AssetTarget::File(file) => {
                    let _ = scope.allow_file(file);
                }
            }
        }
    }
}

/* ---------------- commands ---------------- */

#[tauri::command]
fn get_initial_state(state: State<'_, AppState>, window: WebviewWindow) -> Value {
    // Frontend handshake reached: this version started fine, so
    // a pending update's rollback copy (.exe.old) can be dropped.
    library::confirm_update_start();
    json!({
        "settings": state.settings.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        "initialTarget": state.initial_target.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        "isFullscreen": window.is_fullscreen().unwrap_or(false),
        "appVersion": env!("CARGO_PKG_VERSION"),
    })
}

#[tauri::command]
fn take_pending_target(state: State<'_, AppState>) -> Option<String> {
    state.pending_target.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[tauri::command]
fn save_settings(state: State<'_, AppState>, partial: Value) -> Value {
    let mut settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
    let prev_encrypt = settings["thumbEncrypt"].as_bool().unwrap_or(true);
    let prev_remember = settings["rememberPasswords"].as_bool().unwrap_or(false);
    let prev_resume = settings["resumeEnabled"].as_bool().unwrap_or(true);
    if let (Some(dst), Some(src)) = (settings.as_object_mut(), partial.as_object()) {
        for (k, v) in src {
            if matches!(k.as_str(), "lastFolder" | "savedPasswords" | "librarySort"
                | "contextMenuRegistered" | "contextMenuCommand"
                | "filenameEncoding") {
                // Removed/plaintext-password keys: never persist.
                // Passwords go through remember_password (DPAPI).
                continue;
            }
            dst.insert(k.clone(), v.clone());
        }
        // recentFolders is capped at 12 short paths by the UI;
        // enforce it here so settings cannot grow unbounded.
        if let Some(list) = dst.get_mut("recentFolders").and_then(|v| v.as_array_mut()) {
            list.retain(|p| p.as_str().map_or(false, |s| !s.is_empty() && s.len() <= 4096));
            list.truncate(12);
        }
        // Same bound for the user LUT list (paths only).
        if let Some(list) = dst.get_mut("lutUserFiles").and_then(|v| v.as_array_mut()) {
            list.retain(|p| p.as_str().map_or(false, |s| !s.is_empty() && s.len() <= 4096));
            list.truncate(32);
        }
    }
    let remember = settings["rememberPasswords"].as_bool().unwrap_or(false);
    let resume_enabled = settings["resumeEnabled"].as_bool().unwrap_or(true);
    // Per-book progress cap: 0 = off (erases), max 1000.
    let progress_cap = settings["progressCap"]
        .as_i64()
        .unwrap_or(db::DEFAULT_PROGRESS_CAP)
        .clamp(0, db::MAX_PROGRESS_CAP);
    settings["progressCap"] = json!(progress_cap);
    let persisted = persist_settings(&settings);
    let policy = thumb_policy(&settings);
    let encrypt_changed = policy.encrypt != prev_encrypt;
    let mut snapshot = settings.clone();
    if !persisted {
        // Honest failure: the UI toasts instead of the setting
        // silently reverting next launch.
        snapshot["_persistFailed"] = json!(true);
    }
    drop(settings);
    db::set_policy(policy);
    if encrypt_changed {
        // Re-encrypt/decrypt existing rows off the UI path.
        std::thread::spawn(db::convert_encryption);
    }
    if prev_resume && !resume_enabled {
        // Turning resume off erases all progress for real.
        db::clear_resume();
    }
    // Shrinking the cap (including to 0) prunes LRU immediately.
    db::prune_progress(progress_cap);
    if prev_remember && !remember {
        // Turning remembering off erases the stored list for real,
        // and every in-memory plaintext (submitted + known too).
        db::store_saved_passwords(&[]);
        library::clear_all_passwords();
    }
    snapshot
}

/// Remember one archive password (DPAPI-wrapped in the DB, newest
/// last, capped at 20). Also seeds the session list. Returns false
/// when storage failed — never falls back to plaintext.
#[tauri::command]
fn remember_password(pw: String) -> bool {
    if pw.is_empty() || pw.len() > 1024 {
        return false;
    }
    let mut list = db::load_saved_passwords().unwrap_or_default();
    list.retain(|p| p != &pw);
    list.push(pw);
    if list.len() > 20 {
        list.drain(..list.len() - 20);
    }
    let stored = db::store_saved_passwords(&list);
    if stored {
        library::set_session_passwords(list);
    }
    stored
}

/// Erase every remembered password.
#[tauri::command]
fn forget_passwords() -> bool {
    library::clear_all_passwords();
    db::store_saved_passwords(&[])
}

/* Per-book progress (absorbs the old single resume slot) +
   per-folder view state. Both contain paths: stored in the DB,
   never logged. */
fn progress_settings(state: &State<'_, AppState>) -> (bool, i64) {
    let settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
    let enabled = settings["resumeEnabled"].as_bool().unwrap_or(true);
    let cap = settings["progressCap"]
        .as_i64()
        .unwrap_or(db::DEFAULT_PROGRESS_CAP)
        .clamp(0, db::MAX_PROGRESS_CAP);
    (enabled && cap > 0, cap)
}

#[tauri::command]
fn get_progress_list(state: State<'_, AppState>) -> Vec<Value> {
    let (enabled, cap) = progress_settings(&state);
    if !enabled {
        return Vec::new();
    }
    db::list_progress(cap)
        .into_iter()
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect()
}

#[tauri::command]
fn delete_progress(key: String) -> bool {
    key.len() <= 32_768 && db::delete_progress(&key)
}
#[tauri::command]
fn get_resume(state: State<'_, AppState>) -> Option<Value> {
    let (enabled, _) = progress_settings(&state);
    if !enabled {
        return None;
    }
    db::load_resume().and_then(|text| serde_json::from_str(&text).ok())
}

#[tauri::command]
fn save_resume(state: State<'_, AppState>, slot: Value) -> bool {
    let (enabled, cap) = progress_settings(&state);
    if !enabled {
        return false;
    }
    match serde_json::to_string(&slot) {
        // One progress record is a few hundred bytes; reject blobs.
        Ok(text) if text.len() <= 64 * 1024 => db::save_progress(&text, cap),
        _ => false,
    }
}

#[tauri::command]
fn clear_resume() -> bool {
    db::clear_resume()
}

#[tauri::command]
fn get_folder_view(key: String) -> Option<Value> {
    if key.len() > 32_768 {
        return None;
    }
    db::get_folder_view(&key).map(|(basis, order)| {
        json!({ "basis": basis, "order": order })
    })
}

#[tauri::command]
fn save_folder_view(key: String, basis: String, order: String) -> bool {
    // Whitelist basis/order like start_scan: they are DB values
    // the frontend later trusts as sort state.
    key.len() <= 32_768
        && matches!(basis.as_str(), "title" | "author" | "filename")
        && matches!(order.as_str(), "asc" | "desc" | "mtimeDesc" | "mtimeAsc")
        && db::save_folder_view(&key, &basis, &order)
}

#[tauri::command]
fn get_book_settings(key: String) -> Option<Value> {
    if key.len() > 32_768 {
        return None;
    }
    db::get_book_settings(&key)
}

#[tauri::command]
fn save_book_settings(key: String, data: Value) -> bool {
    // Per-book settings are a few fields; reject blobs like resume.
    key.len() <= 32_768
        && serde_json::to_string(&data).is_ok_and(|t| t.len() <= 64 * 1024)
        && db::save_book_settings(&key, &data)
}

#[tauri::command]
fn clear_book_settings(key: String) -> bool {
    key.len() <= 32_768 && db::clear_book_settings(&key)
}

#[tauri::command]
fn set_filename_encoding(enc: String) {
    library::set_filename_encoding(&enc);
}

#[tauri::command]
fn submit_password(pw: String) {
    if pw.len() <= 1024 {
        library::submit_password(&pw);
    }
}

fn extract_cancelled(gen: &Arc<AtomicU64>, mine: u64) -> Arc<dyn Fn() -> bool + Send + Sync> {
    let gen = gen.clone();
    Arc::new(move || gen.load(Ordering::SeqCst) != mine)
}

/// Admission control for heavy commands (see library::AdmissionGate
/// for the policy): at most 8 heavy operations at once, background
/// work (covers/thumbnails) at most 4 and always leaving slots for
/// the user's action, excess queueing cancellably and rejected
/// past a bounded queue instead of piling stale work onto the
/// blocking pool. Acquired inside the blocking closure, so the
/// async command itself never blocks.
fn acquire_heavy(
    priority: library::Priority,
    cancelled: &dyn Fn() -> bool,
) -> Option<library::AdmissionGuard<'static>> {
    library::heavy_gate().acquire(priority, cancelled)
}

fn heavy_rejected(cancelled: &dyn Fn() -> bool) -> String {
    if cancelled() {
        "취소됨".to_string()
    } else {
        "요청이 많아서 잠시 멈췄어. 다시 시도해줘.".to_string()
    }
}

/// Path arguments from the frontend are bounded and never device
/// namespace paths, whatever the caller asks for.
fn valid_path_arg(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 32_768
        && !core::is_device_namespace_path(path)
}

#[tauri::command]
async fn resolve_target(
    app: AppHandle,
    state: State<'_, AppState>,
    target_path: String,
) -> Result<Value, String> {
    allow_asset_path(&app, Path::new(&target_path));
    // Starting a new open cancels any extraction still in flight, and
    // all cover-thumbnail work yields to the book being opened.
    state.cover_gen.fetch_add(1, Ordering::SeqCst);
    state.page_gen.fetch_add(1, Ordering::SeqCst);
    let mine = state.extract_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let cancelled = extract_cancelled(&state.extract_gen, mine);
    let progress = progress_emitter(app);
    let cache = cache_root();
    let target = PathBuf::from(&target_path);
    let label = ext_only(&target_path);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let Some(_permit) = acquire_heavy(library::Priority::User, &*cancelled) else {
            return Err(heavy_rejected(&*cancelled));
        };
        guarded("resolve_target", || {
            library::resolve_target(&target, &cache, &progress, &*cancelled)
        })
    })
    .await
    .map_err(|_| "여는 중 내부 오류가 발생했어. 다시 시도해줘.".to_string())?;
    if let Err(e) = &result {
        log_line(&format!("resolve_target failed ext={label} kind={}", err_kind(&e)));
    }
    result.map_err(|e| library::user_error(&e))
}

/// Start a streaming folder scan. Items arrive as `scan-chunk` events
/// ({generation, path, items}); `scan-done` ({generation, path, total})
/// finishes it. Starting a new scan (or cancel_scan) invalidates the old
/// generation, so stale chunks never pollute the new list.
///
/// Quick-jump index (v1.6.0): for asc/desc orders the backend emits
/// `scan-index` with the WHOLE folder's section map — from the DB
/// cache when folder mtime + entry count still validate, else
/// name-only from the scan's own enumeration (complete=false,
/// "collecting"; the folder is enumerated once, not once per
/// consumer). After classification finishes it emits the exact map
/// (complete=true) and caches it. The rail therefore never reflects
/// only the items streamed so far.
#[tauri::command]
fn start_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    dir: String,
    generation: u64,
    basis: Option<String>,
    order: Option<String>,
    parse_tags: Option<bool>,
) {
    state.scan_gen.store(generation, Ordering::SeqCst);
    let scan_gen = state.scan_gen.clone();
    // Whitelist basis/order: they become DB cache keys, so an
    // arbitrary caller string must not mint unbounded rows.
    let basis = match basis.as_deref() {
        Some("author") => "author",
        Some("filename") => "filename",
        _ => "title",
    }
    .to_string();
    let order = match order.as_deref() {
        Some("desc") => "desc",
        Some("mtimeDesc") => "mtimeDesc",
        Some("mtimeAsc") => "mtimeAsc",
        _ => "asc",
    }
    .to_string();
    let parse_tags = parse_tags.unwrap_or(true);
    if !valid_path_arg(&dir) {
        let _ = app.emit(
            "scan-error",
            json!({ "generation": generation, "path": dir,
                    "message": "폴더를 읽지 못했어" }),
        );
        return;
    }
    std::thread::spawn(move || {
        let cancelled = {
            let scan_gen = scan_gen.clone();
            move || scan_gen.load(Ordering::SeqCst) != generation
        };
        /* Admission: one scan at a time. Starting a new scan
           bumps the generation, cancelling the previous scan's
           classification workers; this scan queues cancellably
           until the old one unwinds instead of two worker pools
           contending on the NAS at once. A superseded scan exits
           here without touching the disk. */
        let Some(_scan_permit) =
            library::scan_gate().acquire(library::Priority::User, &cancelled)
        else {
            return;
        };
        // Off the command thread: is_dir() on a NAS path is a
        // network round trip and must not stall the UI thread.
        allow_asset_path(&app, Path::new(&dir));
        let path = dir.clone();
        let rail_order = matches!(order.as_str(), "asc" | "desc");

        /* Quick-jump index pre-pass, fed by the scan's own
           enumeration: scan_folder_stream_ex hands its retained
           entry list to on_enumerated, and this thread computes
           the section map from that snapshot (DB cache first,
           validated by the same fingerprint). The folder is
           enumerated exactly once per scan — previously the
           probe, the name collection, the unreadable check, the
           scan, and the final fingerprint probe enumerated it up
           to four times. */
        let (index_tx, index_rx) = std::sync::mpsc::channel::<(
            Arc<Vec<library::Entry>>,
            PathBuf,
            i64,
            usize,
        )>();
        if rail_order {
            let app = app.clone();
            let cancelled = cancelled.clone();
            let (basis, order, path) = (basis.clone(), order.clone(), path.clone());
            std::thread::spawn(move || {
                let snapshot = loop {
                    if cancelled() {
                        return;
                    }
                    match index_rx.recv_timeout(Duration::from_millis(80)) {
                        Ok(snapshot) => break snapshot,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                };
                let (entries, unwrapped, folder_mtime, entry_count) = snapshot;
                if cancelled() {
                    return;
                }
                let unwrapped_str = unwrapped.to_string_lossy().into_owned();
                let cached = db::get_folder_index(
                    &unwrapped_str, &basis, &order, parse_tags,
                    folder_mtime, entry_count as i64,
                );
                match cached {
                    Some(row) => {
                        let sections: Value =
                            serde_json::from_str(&row.sections_json).unwrap_or(json!([]));
                        if !cancelled() {
                            let _ = app.emit("scan-index", json!({
                                "generation": generation, "path": path,
                                "total": row.total, "sections": sections,
                                "complete": true, "cached": true,
                                "basis": basis, "order": order, "parseTags": parse_tags,
                            }));
                        }
                    }
                    None => {
                        if let Some(index) = library::index_from_entries(
                            &entries, &unwrapped, folder_mtime, entry_count,
                            &basis, &order, parse_tags, &cancelled,
                        ) {
                            if !cancelled() {
                                let _ = app.emit("scan-index", json!({
                                    "generation": generation, "path": path,
                                    "total": index.total, "sections": index.sections,
                                    "complete": false, "cached": false,
                                    "basis": basis, "order": order,
                                    "parseTags": parse_tags,
                                }));
                            }
                        }
                    }
                }
            });
        }
        let on_enumerated = move |entries: Arc<Vec<library::Entry>>,
                                  unwrapped: &Path,
                                  folder_mtime: i64,
                                  entry_count: usize| {
            let _ = index_tx.send((
                entries,
                unwrapped.to_path_buf(),
                folder_mtime,
                entry_count,
            ));
        };

        let mut all_items: Vec<library::Item> = Vec::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            library::scan_folder_stream_ex(
                Path::new(&dir),
                &cancelled,
                if rail_order { Some(&on_enumerated) } else { None },
                &mut |items| {
                    let mut items = items.to_vec();
                    library::decorate_photo_marks(&mut items);
                    if rail_order {
                        all_items.extend(items.iter().cloned());
                    }
                    let _ = app.emit(
                        "scan-chunk",
                        json!({ "generation": generation, "path": path, "items": items }),
                    );
                },
            )
        }));
        match result {
            Ok(outcome) => {
                if cancelled() {
                    return;
                }
                if !outcome.readable {
                    let _ = app.emit(
                        "scan-error",
                        json!({ "generation": generation, "path": path,
                                "message": "폴더를 읽지 못했어" }),
                    );
                    return;
                }
                if rail_order {
                    // Exact map from the classified items, cached
                    // under the fingerprint from the scan's own
                    // enumeration (no re-probe). A truncated scan
                    // still reports its map but never caches it:
                    // its fingerprint does not cover the folder.
                    let (total_items, sections) = library::build_folder_index(
                        &all_items, &basis, &order, parse_tags);
                    if !outcome.truncated {
                        if let Ok(sections_json) = serde_json::to_string(&sections) {
                            db::save_folder_index(
                                &outcome.path.to_string_lossy(), &basis, &order,
                                parse_tags, outcome.folder_mtime,
                                outcome.entry_count as i64,
                                total_items as i64, &sections_json);
                        }
                    }
                    let _ = app.emit("scan-index", json!({
                        "generation": generation, "path": path,
                        "total": total_items, "sections": sections,
                        "complete": true, "cached": false,
                        "basis": basis, "order": order,
                        "parseTags": parse_tags,
                    }));
                }
                let _ = app.emit(
                    "scan-done",
                    json!({ "generation": generation, "path": path,
                            "total": outcome.total }),
                );
            }
            Err(payload) => {
                log_line(&format!("scan panic kind={}", panic_kind(&*payload)));
                let _ = app.emit(
                    "scan-error",
                    json!({ "generation": generation, "path": path, "message": "폴더를 읽는 중 오류가 발생했어" }),
                );
            }
        }
    });
}

/// Cache a section map the frontend computed from a complete item
/// list (basis/order changed after the scan finished). The backend
/// probes the folder itself, so the fingerprint is never forged.
#[tauri::command]
async fn cache_folder_index(
    dir: String,
    basis: String,
    order: String,
    parse_tags: bool,
    total: i64,
    sections: Value,
) -> bool {
    // The frontend-computed map is untrusted input to the DB:
    // whitelist basis/order (cache keys), bound total/sections.
    if !valid_path_arg(&dir)
        || !matches!(basis.as_str(), "title" | "author" | "filename")
        || !matches!(order.as_str(), "asc" | "desc")
        || !(0..=20_000).contains(&total)
    {
        return false;
    }
    let Some(rows) = sections.as_array() else { return false };
    if rows.len() > 128
        || rows.iter().any(|row| {
            let Some(pair) = row.as_array() else { return true };
            pair.len() != 2
                || pair[0].as_str().is_none_or(|g| g.is_empty() || g.len() > 8)
                || pair[1].as_i64().is_none_or(|i| !(0..=20_000).contains(&i))
        })
    {
        return false;
    }
    // Async + blocking pool: the probe reads the directory and the
    // save writes the DB; as a sync command both ran on the main
    // thread and stalled the UI on slow drives.
    tauri::async_runtime::spawn_blocking(move || {
        let (unwrapped, folder_mtime, entry_count) =
            library::folder_index_probe(Path::new(&dir));
        let Ok(sections_json) = serde_json::to_string(&sections) else {
            return false;
        };
        db::save_folder_index(
            &unwrapped.to_string_lossy(), &basis, &order, parse_tags,
            folder_mtime, entry_count as i64, total, &sections_json)
    })
    .await
    .unwrap_or(false)
}

/// Existence check for recent-folder pruning. Async + blocking
/// pool: stat on a slow drive must not stall the UI thread.
#[tauri::command]
async fn paths_exist(paths: Vec<String>) -> Vec<bool> {
    // Recent-folder pruning only (<=12); cap so a stray caller
    // cannot turn this into a NAS stat storm.
    let paths: Vec<String> = paths.into_iter().take(64).collect();
    tauri::async_runtime::spawn_blocking(move || {
        paths.iter()
            .map(|p| library::fs_path(Path::new(p)).is_dir())
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) {
    state.scan_gen.fetch_add(1, Ordering::SeqCst);
}

#[tauri::command]
fn cancel_extract(state: State<'_, AppState>) {
    state.extract_gen.fetch_add(1, Ordering::SeqCst);
    state.page_gen.fetch_add(1, Ordering::SeqCst);
}

/// Cancel in-flight page extraction/prefetch. The frontend calls this
/// when the user jumps (slider, [ ] volume change) or when an urgent
/// page must preempt a prefetch batch; the 7z child is killed promptly.
#[tauri::command]
fn cancel_pages(state: State<'_, AppState>) {
    state.page_gen.fetch_add(1, Ordering::SeqCst);
}

/// Materialize specific pages of a streaming archive book. Only the
/// requested entries are extracted (one 7z run for the batch); cached
/// pages return immediately. Returns [{index, path}].
#[tauri::command]
async fn get_pages(
    app: AppHandle,
    state: State<'_, AppState>,
    archive_path: String,
    requests: Vec<library::PageRequest>,
    nested_entry: Option<String>,
) -> Result<Value, String> {
    allow_asset_path(&app, Path::new(&archive_path));
    let mine = state.page_gen.load(Ordering::SeqCst);
    let cancelled = extract_cancelled(&state.page_gen, mine);
    let cache = cache_root();
    let label = ext_only(&archive_path);
    let pages = match tauri::async_runtime::spawn_blocking(move || {
        let Some(_permit) = acquire_heavy(library::Priority::User, &*cancelled) else {
            return Err(heavy_rejected(&*cancelled));
        };
        guarded("get_pages", || {
            library::get_archive_pages_nested(
                Path::new(&archive_path),
                &cache,
                &requests,
                nested_entry.as_deref(),
                &*cancelled,
                false,
            )
        })
    })
    .await
    .map_err(|_| "페이지를 불러오지 못했어.".to_string())?
    {
        Ok(p) => p,
        Err(e) => {
            log_line(&format!("get_pages failed ext={label} kind={}", err_kind(&e)));
            return Err(library::user_error(&e));
        }
    };
    // Loose photo/folder pages serve originals from under the
    // opened folder; when that folder is a drive root the asset
    // grant is deliberately non-recursive, so grant each served
    // file's own folder (bounded, one level) or originals under
    // DCIM/100NC_ZR would not load. Cache paths are already in
    // scope; allow_asset_path dedupes repeat spellings.
    for result in &pages {
        if let Some(path) = &result.path {
            allow_asset_path(&app, path);
        }
    }
    Ok(json!(pages
        .into_iter()
        .map(|result| json!({
            "index": result.index,
            "path": result.path.map(|p| p.to_string_lossy().into_owned()),
            "notice": result.notice,
        }))
        .collect::<Vec<_>>()))
}

#[tauri::command]
async fn open_book(app: AppHandle, state: State<'_, AppState>, item: Item) -> Result<Value, String> {
    allow_asset_path(&app, Path::new(&item.path));
    state.cover_gen.fetch_add(1, Ordering::SeqCst);
    state.page_gen.fetch_add(1, Ordering::SeqCst);
    let mine = state.extract_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let cancelled = extract_cancelled(&state.extract_gen, mine);
    let progress = progress_emitter(app);
    let cache = cache_root();
    let label = ext_only(&item.path);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let Some(_permit) = acquire_heavy(library::Priority::User, &*cancelled) else {
            return Err(heavy_rejected(&*cancelled));
        };
        guarded("open_book", || {
            library::open_book(&item, &cache, &progress, &*cancelled)
        })
    })
    .await
    .map_err(|_| "여는 중 내부 오류가 발생했어. 다시 시도해줘.".to_string())?;
    if let Err(e) = &result {
        log_line(&format!("open_book failed ext={label} kind={}", err_kind(&e)));
    }
    result.map_err(|e| library::user_error(&e))
}

/// Cover thumbnails are the lowest-priority work: any cancel_covers call
/// (opening a book, leaving the library) invalidates the generation and
/// in-flight cover extractions abort / queued ones never start.
#[tauri::command]
async fn get_cover(
    state: State<'_, AppState>,
    item: Item,
    generation: u64,
    stage: Option<String>,
) -> Result<Option<Value>, String> {
    // No allow_asset_path: covers are always data: URLs, and this
    // ran (stat + glob-pattern compile + scope lock) on every cover
    // request during library fill.
    let cover_gen = state.cover_gen.clone();
    if cover_gen.load(Ordering::SeqCst) != generation {
        // Distinct signal so the frontend can resync its generation
        // instead of silently showing no covers forever.
        return Err("COVER_STALE".to_string());
    }
    let cancelled: Arc<dyn Fn() -> bool + Send + Sync> =
        Arc::new(move || cover_gen.load(Ordering::SeqCst) != generation);
    let cache = cache_root();
    let stage = stage.unwrap_or_else(|| "full".to_string());
    let result = tauri::async_runtime::spawn_blocking(move || {
        // Background: rejected/queued-out covers are simply absent.
        let Some(_permit) = acquire_heavy(library::Priority::Background, &*cancelled)
        else {
            return None;
        };
        guarded("get_cover", || {
            Ok::<Option<(String, &'static str)>, String>(
                library::cover_for_stage(&item, &cache, 0, &*cancelled, &stage))
        })
        .unwrap_or(None)
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(result.map(|(url, quality)| json!({ "url": url, "quality": quality })))
}

/// Per-item thumbnail refresh (v2.9.1): drop only this item's
/// cached cover rows AND its extracted cover files; the frontend
/// then re-queues its cover so it regenerates without wiping the
/// whole thumbnail DB. Rows-only deletion could not heal a
/// truncated extraction left in the cover cache.
#[tauri::command]
async fn refresh_cover(item: Item) -> Value {
    let cache = cache_root();
    let removed = tauri::async_runtime::spawn_blocking(move || {
        let keys = library::cover_thumb_keys(&item);
        let n = keys.len();
        library::delete_cover_thumb_keys(&keys);
        library::delete_extracted_cover_dirs(&item, &cache);
        n
    })
    .await
    .unwrap_or(0);
    json!({ "ok": true, "removed": removed })
}

#[tauri::command]
fn cancel_covers(state: State<'_, AppState>) -> u64 {
    state.cover_gen.fetch_add(1, Ordering::SeqCst) + 1
}

/// File/folder picker. Runs on a dedicated OS thread, NOT the
/// shared spawn_blocking pool: after a rescan (Ctrl+R) the pool is
/// busy with cover/page/scan-adjacent blocking work, and the modal
/// dialog queued behind it — the open button looked frozen. A
/// dedicated thread also keeps the blocking rfd call off the main
/// thread (required by tauri-plugin-dialog) without competing with
/// any worker pool. One dialog at a time: a second call while one
/// is open returns None immediately instead of stacking modals.
/// Extensions the file picker shows. Images belong here: a
/// single image opens directly (resolve_target starts a photo
/// book at that image), but the old archive-only filter hid
/// every image in the picker, which read as "images cannot be
/// opened". Keep in step with core::IMAGE_EXTS + ARCHIVE_EXTS
/// + the text-book extensions.
const OPEN_FILE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "jfif", "tif", "tiff", "jxl", "hif",
    "heic", "heif", "zip",
    "cbz", "rar", "cbr", "7z", "cb7", "tar", "cbt", "tgz", "txz", "tbz2", "tzst", "epub", "txt",
    "docx", "hwpx",
];
const OPEN_IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "jfif", "tif", "tiff", "jxl", "hif",
    "heic", "heif",
];

#[tauri::command]
async fn open_dialog(app: AppHandle, kind: String, title: Option<String>) -> Option<String> {
    use std::sync::atomic::AtomicBool;
    use tauri_plugin_dialog::DialogExt;
    static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
    if DIALOG_OPEN
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return None;
    }
    let (tx, mut rx) = tauri::async_runtime::channel::<Option<String>>(1);
    let spawned = std::thread::Builder::new()
        .name("open-dialog".to_string())
        .spawn(move || {
            // Title comes from the frontend (localized); cap it so
            // a stray caller string cannot mint a huge window title.
            let title = title
                .map(|t| t.trim().chars().take(120).collect::<String>())
                .filter(|t| !t.is_empty());
            let dialog = app.dialog().file();
            let dialog = match title {
                Some(title) => dialog.set_title(title),
                None => dialog,
            };
            let picked = if kind == "file" {
                dialog
                    .add_filter("ViewShelf", OPEN_FILE_EXTS)
                    .add_filter("Images", OPEN_IMAGE_EXTS)
                    .blocking_pick_file()
            } else if kind == "lut" {
                dialog
                    .add_filter("LUT", &["cube"])
                    .blocking_pick_file()
            } else {
                dialog.blocking_pick_folder()
            };
            let result = picked
                .and_then(|p| p.into_path().ok())
                .map(|p| p.to_string_lossy().into_owned());
            DIALOG_OPEN.store(false, Ordering::SeqCst);
            let _ = tx.blocking_send(result);
        });
    if spawned.is_err() {
        DIALOG_OPEN.store(false, Ordering::SeqCst);
        return None;
    }
    rx.recv().await.flatten()
}

/// LUT preview: read one user-picked .cube file as text for the
/// frontend parser. Extension and size are bounded here (a 64^3
/// table is ~8 MB of text; 24 MB leaves generous headroom) and the
/// path is never logged. Preview only — nothing is written back.
const LUT_FILE_MAX_BYTES: u64 = 24 * 1024 * 1024;

fn read_lut_file_at(path: &Path) -> Result<String, String> {
    let is_cube = path
        .extension()
        .and_then(|e| e.to_str())
        .map_or(false, |e| e.eq_ignore_ascii_case("cube"));
    if !is_cube {
        return Err("LUT_PARSE: not a .cube file".to_string());
    }
    let meta = fs::metadata(path).map_err(|_| "LUT_PARSE: unreadable".to_string())?;
    if !meta.is_file() {
        return Err("LUT_PARSE: not a file".to_string());
    }
    if meta.len() > LUT_FILE_MAX_BYTES {
        return Err("LUT_TOO_LARGE: file".to_string());
    }
    let bytes = fs::read(path).map_err(|_| "LUT_PARSE: unreadable".to_string())?;
    if bytes.len() as u64 > LUT_FILE_MAX_BYTES {
        return Err("LUT_TOO_LARGE: file".to_string());
    }
    // .cube is ASCII; lossy conversion keeps a stray byte in a
    // TITLE/comment from rejecting an otherwise valid table.
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[tauri::command]
async fn read_lut_file(path: String) -> Result<String, String> {
    if !valid_path_arg(&path) {
        return Err("LUT_PARSE: bad path".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || {
        read_lut_file_at(Path::new(&path))
    })
    .await
    .map_err(|_| "LUT_PARSE: unreadable".to_string())?
}

/// Archive entry list (name/size/isDir/encrypted) without
/// extracting anything. Reuses the cached listing + session
/// passwords; a header-encrypted archive with no working password
/// fails with PASSWORD_REQUIRED / PASSWORD_WRONG (same contract as
/// open_book) so the frontend can prompt and retry. Rows are
/// capped (see library::MAX_LISTED_ENTRIES) with total/truncated
/// reporting the cut.
#[tauri::command]
async fn list_archive_entries(path: String) -> Result<Value, String> {
    if !valid_path_arg(&path) {
        return Err("압축파일 목록을 읽지 못했어.".to_string());
    }
    let label = ext_only(&path);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let Some(_permit) = acquire_heavy(library::Priority::User, &|| false) else {
            return Err(heavy_rejected(&|| false));
        };
        guarded("list_archive_entries", || {
            library::list_archive_entries(Path::new(&path), &|| false)
        })
    })
    .await
    .map_err(|_| "압축파일 목록을 읽지 못했어.".to_string())?;
    match result {
        Ok(listing) => Ok(serde_json::to_value(listing)
            .unwrap_or_else(|_| json!({ "entries": [], "total": 0, "truncated": false, "encrypted": false }))),
        Err(e) => {
            log_line(&format!(
                "list_archive_entries failed ext={label} kind={}",
                err_kind(&e)
            ));
            Err(library::user_error(&e))
        }
    }
}

#[tauri::command]
fn toggle_fullscreen(window: WebviewWindow) -> bool {
    let next = !window.is_fullscreen().unwrap_or(false);
    let _ = window.set_fullscreen(next);
    next
}

#[tauri::command]
async fn register_context_menu(
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let settings = state.settings.clone();
    let exe = exe_path_string();
    let res = tauri::async_runtime::spawn_blocking(move || registry::register(&exe))
        .await
        .unwrap_or_else(|_| json!({ "ok": false }));
    if res["ok"] == json!(true) {
        let mut settings = settings.lock().unwrap_or_else(|e| e.into_inner());
        settings["contextMenuOptOut"] = json!(false);
        persist_settings(&settings);
    }
    Ok(res)
}

#[tauri::command]
async fn unregister_context_menu(
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let settings = state.settings.clone();
    let res = tauri::async_runtime::spawn_blocking(registry::unregister)
        .await
        .unwrap_or_else(|_| json!({ "ok": false }));
    // Record the user's intent even if some key deletion failed;
    // otherwise ensure_context_menu re-registers next launch.
    if res["reason"] != json!("not-windows") {
        let mut settings = settings.lock().unwrap_or_else(|e| e.into_inner());
        settings["contextMenuOptOut"] = json!(true);
        persist_settings(&settings);
    }
    Ok(res)
}

#[tauri::command]
async fn context_menu_status() -> bool {
    tauri::async_runtime::spawn_blocking(registry::is_registered)
        .await
        .unwrap_or(false)
}

/// One-click thumbnail wipe (DB rows + VACUUM + extracted cover
/// files). Settings stay.
#[tauri::command]
async fn clear_thumbs() -> Value {
    let cache = cache_root();
    let removed = tauri::async_runtime::spawn_blocking(move || {
        let removed = db::clear_thumbs();
        let _ = std::fs::remove_dir_all(cache.join("covers"));
        removed
    })
    .await
    .unwrap_or(0);
    log_line(&format!("thumbs cleared count={removed}"));
    json!({ "ok": true, "removed": removed })
}

#[tauri::command]
async fn thumb_stats() -> Value {
    // COUNT/SUM over the thumbs table under the DB lock: keep it
    // off the main thread like every other DB-touching command.
    let stats = tauri::async_runtime::spawn_blocking(db::thumb_stats)
        .await
        .unwrap_or(db::ThumbStats { count: 0, bytes: 0, encrypted: 0 });
    json!({
        "count": stats.count,
        "bytes": stats.bytes,
        "encrypted": stats.encrypted,
    })
}

/// Thumbnail-drawer page thumbnail (DB-cached data URL). Lowest
/// priority like covers: opening a book cancels via cover generation
/// on the frontend side (queue dropped), backend semaphore caps work.
#[tauri::command]
async fn get_page_thumb(
    state: State<'_, AppState>,
    archive_path: Option<String>,
    nested_entry: Option<String>,
    index: Option<usize>,
    entry: Option<String>,
    size: Option<u64>,
    file_path: Option<String>,
) -> Result<Option<String>, String> {
    // Generation-token cancellation, like covers/pages: opening
    // a book (cover/extract gen) or jumping pages (page gen)
    // cancels in-flight thumbnail extraction instead of letting
    // it run to completion for a drawer nobody is looking at.
    let gens = (
        state.cover_gen.clone(),
        state.page_gen.clone(),
        state.extract_gen.clone(),
    );
    let snapshot = (
        gens.0.load(Ordering::SeqCst),
        gens.1.load(Ordering::SeqCst),
        gens.2.load(Ordering::SeqCst),
    );
    let cancelled: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
        gens.0.load(Ordering::SeqCst) != snapshot.0
            || gens.1.load(Ordering::SeqCst) != snapshot.1
            || gens.2.load(Ordering::SeqCst) != snapshot.2
    });
    let cache = cache_root();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(_permit) = acquire_heavy(library::Priority::Background, &*cancelled)
        else {
            return None;
        };
        guarded("get_page_thumb", || {
            let request = match (index, entry) {
                (Some(index), Some(entry)) => Some(library::PageRequest {
                    index,
                    entry,
                    size: size.unwrap_or(0),
                    // Display-bounded: a HEIF page renders via
                    // the shell provider and a huge page never
                    // decodes full-size just for a drawer thumb.
                    max_dim: Some(640), force: false,
                }),
                _ => None,
            };
            Ok::<Option<String>, String>(library::page_thumbnail(
                &cache,
                archive_path.as_deref().map(Path::new),
                nested_entry.as_deref(),
                request.as_ref(),
                file_path.as_deref().map(Path::new),
                &*cancelled,
            ))
        })
        .unwrap_or(None)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn clear_cache(state: State<'_, AppState>) -> Result<Value, String> {
    // Cancel in-flight work first so nothing is writing into the
    // tree being deleted (and no child holds files open).
    state.scan_gen.fetch_add(1, Ordering::SeqCst);
    state.extract_gen.fetch_add(1, Ordering::SeqCst);
    state.page_gen.fetch_add(1, Ordering::SeqCst);
    state.cover_gen.fetch_add(1, Ordering::SeqCst);
    library::kill_all_children();
    let removed = tauri::async_runtime::spawn_blocking(|| {
        // Brief settle so cancelled extractions release handles.
        std::thread::sleep(Duration::from_millis(150));
        let root = cache_root();
        let ok = match fs::remove_dir_all(&root) {
            Ok(()) => true,
            Err(_) => !root.exists(),
        };
        library::prepare_cache_root(&root);
        ok
    })
    .await
    .unwrap_or(false);
    log_line(&format!("clear_cache ok={removed}"));
    Ok(json!({ "ok": removed }))
}

/* ---------------- app ---------------- */


/// Persist current window size/position (logical px) into settings.
fn save_window_state(app: &AppHandle, window: &WebviewWindow) {
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap_or_else(|e| e.into_inner());
    let maximized = window.is_maximized().unwrap_or(false);
    if maximized || window.is_minimized().unwrap_or(false) {
        // Maximized/minimized bounds must not overwrite the last
        // normal bounds: un-maximizing next launch would restore
        // a screen-filling window (minimized coords are -32000).
        let mut saved = settings["windowState"].clone();
        if !saved.is_object() {
            saved = json!({});
        }
        saved["maximized"] = json!(maximized);
        settings["windowState"] = saved;
        persist_settings(&settings);
        return;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let Ok(size) = window.inner_size() else { return };
    let Ok(pos) = window.outer_position() else { return };
    settings["windowState"] = json!({
        "width": (size.width as f64 / scale).round(),
        "height": (size.height as f64 / scale).round(),
        "x": (pos.x as f64 / scale).round(),
        "y": (pos.y as f64 / scale).round(),
        "maximized": false,
    });
    persist_settings(&settings);
}

/// Apply saved bounds, clamped inside the overlapping monitor's work area.
fn restore_window_state(window: &WebviewWindow, saved: &Value) {
    use tauri::{LogicalPosition, LogicalSize};
    let (Some(mut w), Some(mut h)) = (saved["width"].as_f64(), saved["height"].as_f64()) else {
        return;
    };
    // Pick the monitor the saved position overlaps (secondary
    // monitors included, negative coordinates too); only fall
    // back to primary when no connected monitor overlaps. Each
    // monitor's rect is converted with its own scale factor, and
    // the work area (taskbar excluded) is the clamp target.
    let saved_x = saved["x"].as_f64().unwrap_or(0.0);
    let saved_y = saved["y"].as_f64().unwrap_or(0.0);
    let monitor_rect = |m: &tauri::Monitor| {
        let scale = m.scale_factor();
        let area = m.work_area();
        (
            area.size.width as f64 / scale,
            area.size.height as f64 / scale,
            area.position.x as f64 / scale,
            area.position.y as f64 / scale,
        )
    };
    let (mut mon_w, mut mon_h, mut mon_x, mut mon_y) = (1920.0, 1080.0, 0.0, 0.0);
    let monitors = window.available_monitors().unwrap_or_default();
    let overlapping = monitors.iter().find(|m| {
        let (mw, mh, mx, my) = monitor_rect(m);
        saved_x + 160.0 > mx && saved_x < mx + mw - 80.0
            && saved_y >= my - 40.0 && saved_y < my + mh - 40.0
    });
    if let Some(monitor) = overlapping
        .or_else(|| monitors.first())
    {
        let (mw, mh, mx, my) = monitor_rect(monitor);
        mon_w = mw;
        mon_h = mh;
        mon_x = mx;
        mon_y = my;
    } else if let Ok(Some(monitor)) = window.primary_monitor() {
        let (mw, mh, mx, my) = monitor_rect(&monitor);
        mon_w = mw;
        mon_h = mh;
        mon_x = mx;
        mon_y = my;
    }
    // Non-finite or inverted bounds from a corrupt settings value
    // must never panic in clamp (min > max) or resize to nonsense.
    if !w.is_finite() || !h.is_finite() {
        return;
    }
    let clamp_safe = |v: f64, lo: f64, hi: f64| {
        if hi < lo {
            lo
        } else {
            v.clamp(lo, hi)
        }
    };
    w = clamp_safe(w, 480.0, mon_w.max(480.0));
    h = clamp_safe(h, 360.0, mon_h.max(360.0));
    let _ = window.set_size(LogicalSize::new(w, h));
    if let (Some(x), Some(y)) = (saved["x"].as_f64(), saved["y"].as_f64()) {
        if x.is_finite() && y.is_finite() {
            // Keep at least part of the title bar reachable on screen.
            let cx = clamp_safe(x, mon_x - w + 160.0, mon_x + mon_w - 160.0);
            let cy = clamp_safe(y, mon_y, mon_y + mon_h - 80.0);
            let _ = window.set_position(LogicalPosition::new(cx, cy));
        }
    }
}


/* ---------------- photo culling + plugins (v2.8.0) ---------------- */

#[tauri::command]
async fn get_photo_marks(paths: Vec<String>) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        let capped: Vec<String> = paths.into_iter().take(100_000).collect();
        let marks = db::photo_marks_for(&capped);
        let mut out = serde_json::Map::new();
        for (path, (rating, flag)) in marks {
            out.insert(path, json!({ "rating": rating, "flag": flag }));
        }
        // XMP fallback for paths the DB does not know yet.
        for path in &capped {
            if !out.contains_key(path) {
                if let Some(mark) =
                    library::read_xmp_mark(std::path::Path::new(path))
                {
                    db::save_photo_mark(path, mark.rating, mark.flag);
                    out.insert(path.clone(),
                        json!({ "rating": mark.rating, "flag": mark.flag }));
                }
            }
        }
        Value::Object(out)
    })
    .await
    .unwrap_or_else(|_| json!({}))
}

#[tauri::command]
async fn set_photo_mark(
    path: String,
    rating: i32,
    flag: String,
    write_xmp: Option<bool>,
    flag_changed: Option<bool>,
) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        if !valid_path_arg(&path) {
            return json!({ "ok": false, "errorKind": "other" });
        }
        // Rating 0..=5 always; reject lives only in the flag.
        let (rating, flag) = library::normalize_mark(rating, &flag);
        db::save_photo_mark(&path, rating, flag);
        let mut xmp_ok = true;
        if write_xmp.unwrap_or(true) {
            // Label is touched only on an explicit pick/reject
            // change; rating-only writes preserve foreign labels.
            let label_change = if flag_changed.unwrap_or(false) {
                Some(flag)
            } else {
                None
            };
            xmp_ok = library::write_xmp_mark(
                std::path::Path::new(&path),
                library::PhotoMark { rating, flag },
                label_change,
            ).is_ok();
        }
        log_line(&format!("photo mark rating={rating} flag={}", if flag.is_empty() { "none" } else { flag }));
        json!({ "ok": true, "xmpOk": xmp_ok })
    })
    .await
    .unwrap_or_else(|_| json!({ "ok": false, "errorKind": "other" }))
}

#[tauri::command]
async fn get_exif(path: String) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        if !valid_path_arg(&path) {
            return json!(null);
        }
        match library::photo_exif(std::path::Path::new(&path)) {
            Some(exif) => json!({
                "summary": exif.summary(),
                "make": exif.make, "model": exif.model, "lens": exif.lens,
                "iso": exif.iso, "fNumber": exif.f_number,
                "exposure": exif.exposure, "focalMm": exif.focal_mm,
                "takenAt": exif.taken_at,
                "width": exif.width, "height": exif.height,
            }),
            None => json!(null),
        }
    })
    .await
    .unwrap_or_else(|_| json!(null))
}

/// Full-size image path for one photo (compare view): RAW goes
/// through preview/develop conversion into the cache, plain
/// images serve in place.
#[tauri::command]
async fn get_photo_image(app: AppHandle, path: String) -> Value {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !valid_path_arg(&path) {
            return json!({ "ok": false });
        }
        let p = std::path::Path::new(&path);
        if library::is_raw_name(&path) {
            match library::photo_page_jpeg(p, &cache_root()) {
                Some(jpeg) => {
                    allow_asset_path(&app2, &jpeg);
                    json!({ "ok": true, "path": jpeg.to_string_lossy() })
                }
                None => json!({ "ok": false }),
            }
        } else {
            allow_asset_path(&app2, p);
            json!({ "ok": true, "path": path })
        }
    })
    .await
    .unwrap_or_else(|_| json!({ "ok": false }))
}

#[tauri::command]
async fn plugin_status() -> Value {
    tauri::async_runtime::spawn_blocking(|| {
        let items: Vec<Value> = library::all_plugin_status()
            .iter()
            .map(|status| {
                json!({
                    "kind": status.kind,
                    "state": status.state,
                    "installed": status.state == "installed",
                    "sha256": status.sha256,
                    "apiVersion": status.api_version,
                    "detail": status.detail,
                })
            })
            .collect();
        json!(items)
    })
    .await
    .unwrap_or_else(|_| json!([]))
}

/// In-app plugin download. Network happens only here, only on
/// the user's click; progress goes out as "plugin-progress"
/// events {kind, stage}.
#[tauri::command]
async fn download_plugin(app: AppHandle, kind: String) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        if kind != "raw" && kind != "pdf" {
            return json!({ "ok": false, "errorKind": "plugin_unknown" });
        }
        let app2 = app.clone();
        let kind2 = kind.clone();
        let result = library::download_plugin(&kind, &cache_root(), &move |stage| {
            let _ = app2.emit(
                "plugin-progress",
                json!({ "kind": kind2, "stage": stage }),
            );
        });
        match result {
            Ok(done) => json!({
                "ok": true, "kind": done.kind,
                "sha256": done.sha256, "version": done.version,
            }),
            Err(error_kind) => json!({ "ok": false, "errorKind": error_kind }),
        }
    })
    .await
    .unwrap_or_else(|_| json!({ "ok": false, "errorKind": "plugin_install_failed" }))
}

#[tauri::command]
async fn check_update() -> Value {
    tauri::async_runtime::spawn_blocking(|| {
        match library::check_update(env!("CARGO_PKG_VERSION"), &cache_root()) {
            Ok(v) => v,
            Err(code) => json!({ "available": false, "errorKind": code,
                                  "current": env!("CARGO_PKG_VERSION") }),
        }
    }).await.unwrap_or_else(|_| json!({ "available": false }))
}

#[tauri::command]
async fn download_update(app: AppHandle) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        let app2 = app.clone();
        let staged = library::download_update(
            env!("CARGO_PKG_VERSION"), &cache_root(), &move |stage| {
                let _ = app2.emit("plugin-progress",
                    json!({ "kind": "update", "stage": stage }));
            });
        match staged {
            Ok(path) => match library::apply_update_and_restart(&path) {
                Ok(()) => json!({ "ok": true }),
                Err(code) => json!({ "ok": false, "errorKind": code }),
            },
            Err(code) => json!({ "ok": false, "errorKind": code }),
        }
    }).await.unwrap_or_else(|_| json!({ "ok": false, "errorKind": "update_failed" }))
}

#[tauri::command]
async fn convert_archive(app: AppHandle, item: Item) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        let app2 = app.clone();
        match library::convert_archive(&item, &cache_root(), &move |pct| {
            let _ = app2.emit("convert-progress", json!({ "percent": pct }));
        }) {
            Ok(v) => { let mut v = v; v["ok"] = json!(true); v }
            Err(code) => json!({ "ok": false, "errorKind": code }),
        }
    }).await.unwrap_or_else(|_| json!({ "ok": false, "errorKind": "convert_failed" }))
}

#[tauri::command]
fn cancel_convert() { library::cancel_convert(); }

/// Conversion confirmation data (non-image count, encryption)
/// or the refusal token, before anything is replaced.
#[tauri::command]
async fn convert_preview(item: Item) -> Value {
    tauri::async_runtime::spawn_blocking(move || {
        match library::convert_preview(&item) {
            Ok(v) => v,
            Err(code) => json!({ "ok": false, "errorKind": code }),
        }
    }).await.unwrap_or_else(|_| json!({ "ok": false, "errorKind": "convert_failed" }))
}

fn main() {
    library::cleanup_old_exe();
    // Library code logs thumbnail-failure meta through this sink
    // (it cannot call log_line directly; see core::emit_log).
    core::set_log_sink(log_line);
    install_panic_hook();
    log_line(&format!(
        "start version={} os={}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS
    ));
    std::thread::spawn(|| {
        for line in library::self_check(&cache_root()) {
            log_line(&line);
        }
    });
    let settings = load_settings();
    if settings["rememberPasswords"] == json!(true) {
        if let Some(saved) = db::load_saved_passwords() {
            library::set_session_passwords(saved);
        }
    }
    library::prepare_cache_root(&cache_root());
    library::set_plugins_base(&config_dir());
    let argv: Vec<String> = std::env::args().collect();
    // No auto-open of the last folder: start empty unless a path was
    // passed on the command line (Explorer context menu / drag-drop).
    let initial_target = target_from_argv(&argv, None);
    let start_mode = settings["startMode"]
        .as_str()
        .unwrap_or("windowed")
        .to_string();

    let saved_window_state = settings["windowState"].clone();
    let state = AppState {
        settings: Arc::new(Mutex::new(settings)),
        initial_target: Mutex::new(initial_target),
        pending_target: Mutex::new(None),
        scan_gen: Arc::new(AtomicU64::new(0)),
        extract_gen: Arc::new(AtomicU64::new(0)),
        page_gen: Arc::new(AtomicU64::new(0)),
        cover_gen: Arc::new(AtomicU64::new(0)),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            if let Some(target) = target_from_argv(&argv, Some(&cwd)) {
                if let Some(state) = app.try_state::<AppState>() {
                    *state.pending_target.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(target.clone());
                }
                let _ = app.emit("open-target", target);
            }
        }))
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            take_pending_target,
            save_settings,
            resolve_target,
            start_scan,
            cancel_scan,
            cancel_extract,
            cancel_pages,
            get_pages,
            open_book,
            get_cover,
            refresh_cover,
            cancel_covers,
            open_dialog,
            read_lut_file,
            list_archive_entries,
            toggle_fullscreen,
            register_context_menu,
            unregister_context_menu,
            context_menu_status,
            clear_cache,
            clear_thumbs,
            thumb_stats,
            get_page_thumb,
            log_event,
            open_log,
            open_support_link,
            open_video,
            set_filename_encoding,
            submit_password,
            remember_password,
            forget_passwords,
            get_resume,
            save_resume,
            clear_resume,
            get_progress_list,
            delete_progress,
            get_folder_view,
            save_folder_view,
            get_book_settings,
            save_book_settings,
            clear_book_settings,
            cache_folder_index,
            paths_exist,
            delete::plan_delete,
            delete::delete_items,
            delete::reveal_in_explorer,
            rename::rename_items,
            get_photo_marks,
            set_photo_mark,
            get_exif,
            get_photo_image,
            plugin_status,
            download_plugin,
            check_update,
            download_update,
            convert_archive,
            cancel_convert,
            convert_preview,
        ])
        .setup(move |app| {
            // Legacy thumbnail migration + cache prune: background
            // work, spawned first so it overlaps window setup instead
            // of starting after it. (Kept in setup, not main: a
            // second instance must not prune the primary's cache.)
            std::thread::spawn(|| {
                // Move pre-DB file thumbnails into the DB, then prune
                // the remaining (page/nested) file cache as before.
                let imported = library::migrate_legacy_thumbs(&cache_root());
                if imported > 0 {
                    log_line(&format!("thumbs migrated count={imported}"));
                }
                library::prune_cache(&cache_root(), 2 * 1024 * 1024 * 1024);
                let integrity_ok = db::background_integrity_check(&db_path());
                log_line(&format!("db integrity ok={integrity_ok}"));
            });
            // Extraction cache is always asset-readable; user folders
            // are added at runtime as they are opened.
            let _ = app
                .asset_protocol_scope()
                .allow_directory(cache_root(), true);
            let window = app
                .get_webview_window("main")
                .expect("main window missing");
            // Restore saved window size/position (windowed start default),
            // clamped to a connected monitor so it never lands off-screen.
            restore_window_state(&window, &saved_window_state);
            match start_mode.as_str() {
                "fullscreen" => {
                    let _ = window.set_fullscreen(true);
                }
                "maximized" => {
                    let _ = window.maximize();
                }
                _ => {
                    if saved_window_state["maximized"] == json!(true) {
                        let _ = window.maximize();
                    }
                }
            }
            // Notify the frontend when fullscreen changes (F key, Esc, OS),
            // and remember window size/position (throttled, not fullscreen).
            let app_handle = app.handle().clone();
            let win = window.clone();
            let last_fs = Mutex::new(window.is_fullscreen().unwrap_or(false));
            let last_save = Mutex::new(Instant::now() - Duration::from_secs(10));
            window.on_window_event(move |event| {
                match event {
                    WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                        let now_fs = win.is_fullscreen().unwrap_or(false);
                        if matches!(event, WindowEvent::Resized(_)) {
                            let mut last = last_fs.lock().unwrap_or_else(|e| e.into_inner());
                            if *last != now_fs {
                                *last = now_fs;
                                let _ = app_handle.emit("fullscreen-changed", now_fs);
                            }
                        }
                        if now_fs {
                            return;
                        }
                        let mut last = last_save.lock().unwrap_or_else(|e| e.into_inner());
                        if last.elapsed() < Duration::from_millis(400) {
                            return;
                        }
                        *last = Instant::now();
                        drop(last);
                        save_window_state(&app_handle, &win);
                    }
                    WindowEvent::CloseRequested { .. } => {
                        if !win.is_fullscreen().unwrap_or(false) {
                            save_window_state(&app_handle, &win);
                        }
                        // Exit must always work: cancel background work,
                        // kill child processes, and leave immediately
                        // instead of waiting on hung extractions.
                        let state = app_handle.state::<AppState>();
                        state.scan_gen.fetch_add(1, Ordering::SeqCst);
                        state.extract_gen.fetch_add(1, Ordering::SeqCst);
                        state.page_gen.fetch_add(1, Ordering::SeqCst);
                        state.cover_gen.fetch_add(1, Ordering::SeqCst);
                        library::kill_all_children();
                        let clear_on_exit = state
                            .settings
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())["thumbClearOnExit"]
                            == json!(true);
                        if clear_on_exit {
                            // No VACUUM on exit (seconds on a full DB).
                            db::clear_thumbs_no_vacuum();
                        }
                        app_handle.exit(0);
                    }
                    _ => {}
                }
            });
            ensure_context_menu(app.handle());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running ViewShelf");
}

#[cfg(test)]
mod rename_migration_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "viewshelf-migration-test-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn legacy_db_only_is_moved() {
        // Korean folder name: migration must not care.
        let dir = temp_dir("한글폴더");
        fs::write(dir.join("comic-viewer.db"), b"old-db-bytes").unwrap();
        assert!(migrate_legacy_db_file(&dir));
        assert_eq!(fs::read(dir.join("viewshelf.db")).unwrap(), b"old-db-bytes");
        assert!(!dir.join("comic-viewer.db").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn both_dbs_new_wins_and_old_is_preserved() {
        let dir = temp_dir("both");
        fs::write(dir.join("comic-viewer.db"), b"old").unwrap();
        fs::write(dir.join("viewshelf.db"), b"new").unwrap();
        assert!(!migrate_legacy_db_file(&dir));
        assert_eq!(fs::read(dir.join("viewshelf.db")).unwrap(), b"new");
        assert_eq!(fs::read(dir.join("comic-viewer.db")).unwrap(), b"old");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_db_only_is_untouched() {
        let dir = temp_dir("new-only");
        fs::write(dir.join("viewshelf.db"), b"new").unwrap();
        assert!(!migrate_legacy_db_file(&dir));
        assert_eq!(fs::read(dir.join("viewshelf.db")).unwrap(), b"new");
        assert!(!dir.join("comic-viewer.db").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_db_is_a_no_op() {
        let dir = temp_dir("none");
        assert!(!migrate_legacy_db_file(&dir));
        assert!(!dir.join("viewshelf.db").exists());
        assert!(!dir.join("comic-viewer.db").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn appdata_choice_prefers_legacy_until_new_db_exists() {
        let appdata = temp_dir("appdata");
        // Nothing anywhere: new folder.
        assert_eq!(
            choose_appdata_config_dir(&appdata),
            appdata.join("ViewShelf")
        );
        // Legacy DB present: keep using the legacy folder so the
        // rename migration runs there.
        fs::create_dir_all(appdata.join("Comic Viewer")).unwrap();
        fs::write(appdata.join("Comic Viewer").join("comic-viewer.db"), b"x").unwrap();
        assert_eq!(
            choose_appdata_config_dir(&appdata),
            appdata.join("Comic Viewer")
        );
        // Migration already ran inside the legacy folder: stay.
        fs::rename(
            appdata.join("Comic Viewer").join("comic-viewer.db"),
            appdata.join("Comic Viewer").join("viewshelf.db"),
        )
        .unwrap();
        assert_eq!(
            choose_appdata_config_dir(&appdata),
            appdata.join("Comic Viewer")
        );
        // A DB in the new folder wins from then on.
        fs::create_dir_all(appdata.join("ViewShelf")).unwrap();
        fs::write(appdata.join("ViewShelf").join("viewshelf.db"), b"y").unwrap();
        assert_eq!(
            choose_appdata_config_dir(&appdata),
            appdata.join("ViewShelf")
        );
        let _ = fs::remove_dir_all(&appdata);
    }

    #[test]
    fn legacy_cache_dir_is_renamed_once() {
        let temp = temp_dir("cache");
        fs::create_dir_all(temp.join("comic-viewer-cache").join("pages")).unwrap();
        fs::write(
            temp.join("comic-viewer-cache").join("pages").join("한글.jpg"),
            b"img",
        )
        .unwrap();
        let root = migrate_legacy_cache_dir(&temp);
        assert_eq!(root, temp.join("viewshelf-cache"));
        assert!(root.join("pages").join("한글.jpg").exists());
        assert!(!temp.join("comic-viewer-cache").exists());
        // Both present: new wins, old left alone.
        fs::create_dir_all(temp.join("comic-viewer-cache")).unwrap();
        let root = migrate_legacy_cache_dir(&temp);
        assert_eq!(root, temp.join("viewshelf-cache"));
        assert!(temp.join("comic-viewer-cache").exists());
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn open_file_filter_includes_images() {
        // The file picker must show every image type the app
        // opens directly, not just archives/books.
        for ext in crate::core::IMAGE_EXTS {
            let bare = ext.trim_start_matches('.');
            assert!(OPEN_FILE_EXTS.contains(&bare), "missing image ext {bare}");
            assert!(OPEN_IMAGE_EXTS.contains(&bare), "missing image ext {bare}");
        }
        for ext in crate::core::ARCHIVE_EXTS {
            let bare = ext.trim_start_matches('.');
            assert!(OPEN_FILE_EXTS.contains(&bare), "missing archive ext {bare}");
        }
        for ext in ["epub", "txt", "docx", "hwpx"] {
            assert!(OPEN_FILE_EXTS.contains(&ext), "missing book ext {ext}");
        }
    }

    #[test]
    fn read_lut_file_bounds_extension_and_size() {
        let dir = temp_dir("lut-file");
        let cube = dir.join("따뜻함.cube");
        fs::write(&cube, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        assert!(read_lut_file_at(&cube).unwrap().contains("LUT_3D_SIZE"));
        let upper = dir.join("UPPER.CUBE");
        fs::write(&upper, "LUT_1D_SIZE 2\n").unwrap();
        assert!(read_lut_file_at(&upper).is_ok());
        let not_cube = dir.join("photo.jpg");
        fs::write(&not_cube, "LUT_3D_SIZE 2\n").unwrap();
        assert!(read_lut_file_at(&not_cube)
            .unwrap_err()
            .starts_with("LUT_PARSE"));
        assert!(read_lut_file_at(&dir.join("missing.cube"))
            .unwrap_err()
            .starts_with("LUT_PARSE"));
        let defaults = default_settings();
        assert_eq!(defaults["lutEnabled"], json!(false));
        assert_eq!(defaults["lutStrength"], json!(100));
        assert_eq!(defaults["lutUserFiles"], json!([]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_settings_carry_language_and_current_schema() {
        let defaults = default_settings();
        assert_eq!(defaults["language"], json!("auto"));
        assert_eq!(defaults["schemaVersion"], json!(db::SETTINGS_SCHEMA_VERSION));
        assert_eq!(defaults["settingsVersion"], json!(db::SETTINGS_SCHEMA_VERSION));
    }

    #[test]
    fn log_rotation_keeps_one_generation_and_prunes_older() {
        let dir = temp_dir("log-rotate");
        let path = dir.join("viewshelf.log");
        // Stale older generations from a previous scheme.
        fs::write(dir.join("viewshelf.log.2"), b"old").unwrap();
        let mut state = LogState::default();
        // Cap fits roughly two short lines.
        for _ in 0..10 {
            append_log_line(&path, "start version=2.5.0 os=windows", 100, &mut state);
        }
        let current = fs::read_to_string(&path).unwrap();
        assert!(current.len() <= 100, "current log bounded: {}", current.len());
        let rotated = fs::read_to_string(dir.join("viewshelf.log.1")).unwrap();
        assert!(!rotated.is_empty(), "previous generation kept");
        assert!(rotated.len() <= 100);
        assert!(!dir.join("viewshelf.log.2").exists(), "older generations pruned");
        // Tracked size matches the file (no per-line stat needed).
        assert_eq!(state.size, Some(current.len() as u64));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_rotation_handles_preexisting_oversize_file() {
        let dir = temp_dir("log-oversize");
        let path = dir.join("viewshelf.log");
        fs::write(&path, vec![b'x'; 5000]).unwrap();
        let mut state = LogState::default();
        append_log_line(&path, "start", 1000, &mut state);
        assert_eq!(fs::metadata(dir.join("viewshelf.log.1")).unwrap().len(), 5000);
        assert!(fs::metadata(&path).unwrap().len() < 100);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_scope_never_grants_parent_or_home_recursively() {
        let home = Path::new("/home/user");
        // Library folder: itself recursive, never its parent.
        assert_eq!(
            asset_scope_targets(Path::new("/home/user/comics"), true, Some(home)),
            vec![AssetTarget::Dir(PathBuf::from("/home/user/comics"), true)]
        );
        // Home and its ancestors: non-recursive only.
        assert_eq!(
            asset_scope_targets(home, true, Some(home)),
            vec![AssetTarget::Dir(home.to_path_buf(), false)]
        );
        assert_eq!(
            asset_scope_targets(Path::new("/home"), true, Some(home)),
            vec![AssetTarget::Dir(PathBuf::from("/home"), false)]
        );
        assert_eq!(
            asset_scope_targets(Path::new("/"), true, Some(home)),
            vec![AssetTarget::Dir(PathBuf::from("/"), false)]
        );
        // Archive/text file: the file alone.
        assert_eq!(
            asset_scope_targets(Path::new("/home/user/comics/a.zip"), false, Some(home)),
            vec![AssetTarget::File(PathBuf::from("/home/user/comics/a.zip"))]
        );
        // Image file: sibling pages via non-recursive parent.
        assert_eq!(
            asset_scope_targets(Path::new("/home/user/comics/001.jpg"), false, Some(home)),
            vec![AssetTarget::Dir(PathBuf::from("/home/user/comics"), false)]
        );
        // ext_only keeps text-book extensions for diagnostics.
        assert_eq!(ext_only("book.epub"), ".epub");
        assert_eq!(ext_only("book.docx"), ".docx");
        assert_eq!(sanitize_log("seven job_assign_failed"), "seven job_assign_failed");
    }

    #[test]
    fn sanitize_log_keeps_thumb_meta_and_drops_paths() {
        let line = "thumb failed stage=decode kind=decoding format=webp                     ext=.webp w=800 h=1200 bytes=12345 fallback=original";
        assert_eq!(sanitize_log(line), line);
        assert_eq!(
            sanitize_log("thumb failed C:/comics/secret-title.webp"),
            "thumb failed"
        );
        assert_eq!(
            sanitize_log("list_archive_entries failed ext=.cbz kind=password_required"),
            "list_archive_entries failed ext=.cbz kind=password_required"
        );
    }
}
