//! Single-file portable database (`viewshelf.db` next to the exe):
//! app settings + thumbnail blobs in one SQLite file, so thumbnails
//! never accumulate as thousands of loose image files and the whole
//! cache wipes with one DELETE + VACUUM.
//!
//! Privacy: thumbnail blobs can be encrypted (ChaCha20-Poly1305) with a
//! random master key that is itself wrapped by Windows DPAPI (user
//! scope) before being stored in the DB. The wrapped key does not
//! travel: copy the DB to another PC/user and the settings still read
//! fine, but thumbnails cannot be decrypted and are regenerated.
//! Off Windows (dev/QA builds only) the wrap key is derived from a
//! machine identity string — obfuscation, not real protection; the
//! shipped Windows build always uses DPAPI.
//!
//! Failure policy: the DB is a cache + settings store, never a single
//! point of failure. Schema policy (v1.5.0, patches are frequent):
//! the running build takes over. A table whose shape does not match
//! what this build expects — older, newer, or hand-mangled — is
//! dropped and recreated rather than failing or limping; settings
//! JSON and wrapped secrets are salvaged when readable, thumbnail
//! rows and per-folder view state are disposable. A corrupt file is
//! backed up (newest few kept) and recreated, salvaging settings
//! first when they still read. Crypto failures never downgrade to
//! plaintext and never mass-delete: an undecryptable thumbnail is a
//! session cache miss (the row stays, so returning to the original
//! PC/user revives it), and a thumbnail that cannot be encrypted is
//! simply not stored — the caller still displays the bytes it
//! already has. Saved archive passwords live here too, DPAPI-wrapped,
//! never as plaintext. The single-slot resume entry and per-folder
//! view state (basis/order) also live here; both are disposable by
//! design and never logged (they contain paths).

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension};
#[cfg(not(windows))]
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_CAP_BYTES: u64 = 200 * 1024 * 1024;
pub const DEFAULT_CAP_COUNT: u64 = 2_000;
pub const DEFAULT_EXPIRE_DAYS: u64 = 30;
/// Absolute ceiling for one stored thumbnail, whatever the policy cap
/// says: real thumbnails are <= ~1MB, anything bigger is a bug or a
/// hostile DB row and is refused / treated as a miss.
pub const MAX_THUMB_BYTES: u64 = 4 * 1024 * 1024;
/// Corrupt-DB backups kept next to the DB (oldest pruned beyond this).
const MAX_CORRUPT_BACKUPS: usize = 3;
/// Schema version stamped into PRAGMA user_version. The stamp is
/// informational: compatibility is decided by table shape (see
/// ensure_schema), and the running build always re-stamps its own
/// version after taking over.
const SCHEMA_VERSION: i64 = 4;

#[derive(Clone, Copy)]
pub struct ThumbPolicy {
    pub cap_bytes: u64,
    pub cap_count: u64,
    pub expire_days: u64,
    pub encrypt: bool,
}

impl Default for ThumbPolicy {
    fn default() -> Self {
        ThumbPolicy {
            cap_bytes: DEFAULT_CAP_BYTES,
            cap_count: DEFAULT_CAP_COUNT,
            expire_days: DEFAULT_EXPIRE_DAYS,
            encrypt: true,
        }
    }
}

/* ---------------- connection split (v2.7.2) ----------------
   The old design held one Mutex<Option<DbState>> around a single
   connection for every operation: a cover put (encrypt + insert +
   cap enforcement) blocked settings reads, progress saves, and
   every other cover. Now:
   - writes go through one writer connection (SQLite allows one
     writer anyway), held only for the SQL itself;
   - reads check out one of up to READER_CONNECTIONS read-only
     connections, so cover/settings/progress reads proceed in
     parallel and never queue behind a write's crypto or scans;
   - policy and the master key live in their own RwLocks and are
     snapshotted, so encrypt/decrypt/DPAPI run outside every lock;
   - long sweeps (expire, cap enforcement, encryption conversion)
     work in chunks, releasing the writer between chunks.
   Journal mode stays DELETE (no -wal/-shm side files next to the
   exe); busy_timeout absorbs the brief exclusive moment at a
   writer commit. Callers clone the Arc<Db> out from under a brief
   RwLock read, so shutdown never waits on in-flight work. */

const READER_CONNECTIONS: usize = 4;

#[derive(Clone, Copy)]
struct PolicyState {
    policy: ThumbPolicy,
    /// False until the caller applies the user's real policy via
    /// set_policy. init() must never expire/evict under the *default*
    /// policy: a user who raised the caps would lose thumbnails on
    /// every restart before their settings were even read.
    applied: bool,
}

struct ReaderPool {
    path: PathBuf,
    idle: Mutex<Vec<Connection>>,
    created: Mutex<usize>,
    available: Condvar,
}

struct ReaderGuard {
    pool: Arc<ReaderPool>,
    conn: Option<Connection>,
}

impl std::ops::Deref for ReaderGuard {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("reader guard holds a connection")
    }
}

impl Drop for ReaderGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            self.pool
                .idle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(conn);
            self.pool.available.notify_one();
        }
    }
}

impl ReaderPool {
    fn new(path: &Path) -> Arc<Self> {
        Arc::new(ReaderPool {
            path: path.to_path_buf(),
            idle: Mutex::new(Vec::new()),
            created: Mutex::new(0),
            available: Condvar::new(),
        })
    }

    fn open_reader(&self) -> Option<Connection> {
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        let _ = conn.execute_batch(
            "PRAGMA busy_timeout=3000;
             PRAGMA query_only=ON;
             PRAGMA cache_size=-2000;",
        );
        Some(conn)
    }

    /// Check out a reader, opening lazily up to the cap. Returns
    /// None only when opening fails (caller falls back to the
    /// writer); waits when every reader is busy.
    fn checkout(self: &Arc<Self>) -> Option<ReaderGuard> {
        loop {
            if let Some(conn) = self
                .idle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop()
            {
                return Some(ReaderGuard { pool: self.clone(), conn: Some(conn) });
            }
            {
                let mut created = self.created.lock().unwrap_or_else(|e| e.into_inner());
                if *created < READER_CONNECTIONS {
                    *created += 1;
                    drop(created);
                    return match self.open_reader() {
                        Some(conn) => Some(ReaderGuard {
                            pool: self.clone(),
                            conn: Some(conn),
                        }),
                        None => {
                            *self.created.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
                            None
                        }
                    };
                }
            }
            let idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            if !idle.is_empty() {
                continue;
            }
            let _guard = self
                .available
                .wait(idle)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct Db {
    writer: Mutex<Connection>,
    readers: Arc<ReaderPool>,
    policy: RwLock<PolicyState>,
    /// Unwrapped master key, cached after first use. `None` until
    /// needed; `Some(None)` = unwrap failed (foreign DB) — encrypted
    /// rows are then session cache misses, never deleted.
    key: RwLock<Option<Option<[u8; 32]>>>,
    /// Reference counts of thumbnail keys with a fetch/store in
    /// flight. Prune paths (expire / LRU cap enforcement) skip
    /// these keys: a row being read or written right now must not
    /// be evicted under its user, even when its `accessed_at`
    /// stamp is old (the stamp only refreshes hourly). Explicit
    /// deletes (user delete, wipe, invalid-row cleanup) are not
    /// prunes and ignore this.
    thumb_in_use: Mutex<HashMap<String, u32>>,
}

impl Db {
    fn policy(&self) -> PolicyState {
        *self.policy.read().unwrap_or_else(|e| e.into_inner())
    }

    fn set_policy_state(&self, policy: ThumbPolicy) {
        *self.policy.write().unwrap_or_else(|e| e.into_inner()) =
            PolicyState { policy, applied: true };
    }

    /// Run a read on a pooled reader (writer fallback if readers
    /// cannot open). The closure must not call back into Db reads:
    /// nested checkouts could exhaust the pool.
    fn with_read<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        match self.readers.checkout() {
            Some(guard) => f(&guard),
            None => {
                let conn = self.writer.lock().unwrap_or_else(|e| e.into_inner());
                f(&conn)
            }
        }
    }

    fn with_write<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        let conn = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        f(&conn)
    }

    /// Mark a thumbnail key in use until the guard drops.
    fn mark_thumb_in_use(&self, key: &str) -> ThumbUseGuard<'_> {
        let mut map = self.thumb_in_use.lock().unwrap_or_else(|e| e.into_inner());
        *map.entry(key.to_string()).or_insert(0) += 1;
        ThumbUseGuard { db: self, key: key.to_string() }
    }

    /// Run one prune chunk with the in-use set held stable:
    /// keys with a fetch/store in flight (plus `protect`) are
    /// passed to `f` as the exclusion list, and the in-use lock
    /// is held while `f` deletes, so a fetch starting mid-chunk
    /// cannot mark a key after the snapshot but before its row
    /// is deleted — it waits for the chunk, then reads whatever
    /// survived. Returns None when the protected set is
    /// implausibly large (a cover stampede queued on the reader
    /// pool): the prune defers to its next trigger instead of
    /// building an unbounded NOT IN list. Caps may sit exceeded
    /// until then — that is the safe direction.
    /// Lock order: thumb_in_use -> writer; no other path holds
    /// the writer while taking thumb_in_use.
    fn with_prune_protection<T>(
        &self,
        protect: Option<&str>,
        f: impl FnOnce(&[String]) -> T,
    ) -> Option<T> {
        const MAX_PRUNE_PROTECTED: usize = 512;
        let map = self.thumb_in_use.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > MAX_PRUNE_PROTECTED {
            return None;
        }
        let mut keys: Vec<String> = map.keys().cloned().collect();
        if let Some(key) = protect {
            if !map.contains_key(key) {
                keys.push(key.to_string());
            }
        }
        Some(f(&keys))
    }
}

/// RAII in-use mark for one thumbnail key (see Db::thumb_in_use).
struct ThumbUseGuard<'a> {
    db: &'a Db,
    key: String,
}

impl Drop for ThumbUseGuard<'_> {
    fn drop(&mut self) {
        let mut map = self.db.thumb_in_use.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = map.get_mut(&self.key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(&self.key);
            }
        }
    }
}

/// Longest thumbnail key accepted. Real keys are hashed stems
/// (~40 chars); the cap only refuses crafted/hostile callers.
const MAX_THUMB_KEY_BYTES: usize = 4096;

fn valid_thumb_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_THUMB_KEY_BYTES
}

fn state() -> &'static RwLock<Option<Arc<Db>>> {
    static STATE: OnceLock<RwLock<Option<Arc<Db>>>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(None))
}

/// Serializes init/shutdown only; ordinary operations never take it.
fn lifecycle() -> &'static Mutex<()> {
    static LIFECYCLE: OnceLock<Mutex<()>> = OnceLock::new();
    LIFECYCLE.get_or_init(|| Mutex::new(()))
}

fn db() -> Option<Arc<Db>> {
    state().read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn is_ready() -> bool {
    state().read().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Open (or create) the DB at `path`. Deliberately takes no policy
/// and enforces nothing: the caller reads settings first, then calls
/// set_policy with the user's real caps (see policy_applied).
/// Returns a short non-identifying status token for the log.
pub fn init(path: &Path) -> &'static str {
    let _lifecycle = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    if state().read().unwrap_or_else(|e| e.into_inner()).is_some() {
        return "already";
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let (conn, status) = match open_checked(path) {
        Ok(pair) => pair,
        Err(_) => {
            // Corrupt or unreadable: salvage settings if they still
            // read, keep a backup, start fresh, restore the salvage.
            let salvaged = salvage_settings_json(path);
            let backup = backup_path(path);
            if std::fs::rename(path, &backup).is_err() {
                let _ = std::fs::remove_file(path);
            }
            prune_corrupt_backups(path);
            match open_checked(path) {
                Ok((conn, _)) => {
                    if let Some(json) = salvaged {
                        let _ = conn.execute(
                            "INSERT INTO settings (id, json) VALUES (1, ?1)
                             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
                            params![json],
                        );
                    }
                    (conn, "recreated")
                }
                Err(_) => return "failed",
            }
        }
    };
    let db = Arc::new(Db {
        writer: Mutex::new(conn),
        readers: ReaderPool::new(path),
        policy: RwLock::new(PolicyState {
            policy: ThumbPolicy::default(),
            applied: false,
        }),
        key: RwLock::new(None),
        thumb_in_use: Mutex::new(HashMap::new()),
    });
    *state().write().unwrap_or_else(|e| e.into_inner()) = Some(db);
    status
}

/// Keep only the newest MAX_CORRUPT_BACKUPS `<db>.corrupt-*` files so
/// a repeatedly-corrupting DB cannot litter the exe folder forever.
fn prune_corrupt_backups(path: &Path) {
    let Some(parent) = path.parent() else { return };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "viewshelf.db".to_string());
    let prefix = format!("{name}.corrupt-");
    let mut backups: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                backups.push(e.path());
            }
        }
    }
    if backups.len() <= MAX_CORRUPT_BACKUPS {
        return;
    }
    // Backup names embed a unix-seconds stamp: lexical = chronological.
    backups.sort();
    let excess = backups.len() - MAX_CORRUPT_BACKUPS;
    for old in backups.iter().take(excess) {
        let _ = std::fs::remove_file(old);
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let stamp = now_ms() / 1000;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "viewshelf.db".to_string());
    // Same-second repeat corruption must not overwrite the last backup.
    for n in 0..100 {
        let candidate = if n == 0 {
            path.with_file_name(format!("{name}.corrupt-{stamp}"))
        } else {
            path.with_file_name(format!("{name}.corrupt-{stamp}-{n}"))
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    path.with_file_name(format!("{name}.corrupt-{stamp}-overflow"))
}

/* ---------------- schema takeover ----------------
   The running build owns the schema. Each expected table is checked
   by shape: required columns present with compatible types and PK,
   and no extra NOT NULL column without a default (which would break
   our inserts). A missing table is created; an incompatible one is
   dropped and recreated — settings JSON and wrapped meta secrets
   are salvaged first when readable, everything else (thumbnails,
   folder view state, resume slot) is disposable. Unknown tables
   are left alone: they cannot conflict with ours. */

struct TableSpec {
    name: &'static str,
    create_sql: &'static str,
    /// (column, declared-type substring, is primary key)
    columns: &'static [(&'static str, &'static str, bool)],
}

const TABLE_SPECS: &[TableSpec] = &[
    TableSpec {
        name: "meta",
        create_sql: "CREATE TABLE meta (
             key TEXT PRIMARY KEY, value BLOB NOT NULL)",
        columns: &[("key", "TEXT", true), ("value", "BLOB", false)],
    },
    TableSpec {
        name: "settings",
        create_sql: "CREATE TABLE settings (
             id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL)",
        columns: &[("id", "INT", true), ("json", "TEXT", false)],
    },
    TableSpec {
        name: "thumbs",
        create_sql: "CREATE TABLE thumbs (
             key TEXT PRIMARY KEY,
             kind TEXT NOT NULL,
             data BLOB NOT NULL,
             encrypted INTEGER NOT NULL DEFAULT 0,
             bytes INTEGER NOT NULL,
             created_at INTEGER NOT NULL,
             accessed_at INTEGER NOT NULL)",
        columns: &[
            ("key", "TEXT", true),
            ("kind", "TEXT", false),
            ("data", "BLOB", false),
            ("encrypted", "INT", false),
            ("bytes", "INT", false),
            ("created_at", "INT", false),
            ("accessed_at", "INT", false),
        ],
    },
    TableSpec {
        name: "folder_index",
        create_sql: "CREATE TABLE folder_index (
             key TEXT PRIMARY KEY,
             basis TEXT NOT NULL,
             ord TEXT NOT NULL,
             parse_tags INTEGER NOT NULL,
             folder_mtime INTEGER NOT NULL,
             entry_count INTEGER NOT NULL,
             total INTEGER NOT NULL,
             sections TEXT NOT NULL,
             updated_at INTEGER NOT NULL)",
        columns: &[
            ("key", "TEXT", true),
            ("basis", "TEXT", false),
            ("ord", "TEXT", false),
            ("parse_tags", "INT", false),
            ("folder_mtime", "INT", false),
            ("entry_count", "INT", false),
            ("total", "INT", false),
            ("sections", "TEXT", false),
            ("updated_at", "INT", false),
        ],
    },
    TableSpec {
        name: "book_settings",
        create_sql: "CREATE TABLE book_settings (
             key TEXT PRIMARY KEY,
             data TEXT NOT NULL,
             updated_at INTEGER NOT NULL)",
        columns: &[
            ("key", "TEXT", true),
            ("data", "TEXT", false),
            ("updated_at", "INT", false),
        ],
    },
    TableSpec {
        name: "book_progress",
        create_sql: "CREATE TABLE book_progress (
             key TEXT PRIMARY KEY,
             path TEXT NOT NULL,
             data TEXT NOT NULL,
             updated_at INTEGER NOT NULL)",
        columns: &[
            ("key", "TEXT", true),
            ("path", "TEXT", false),
            ("data", "TEXT", false),
            ("updated_at", "INT", false),
        ],
    },
    TableSpec {
        name: "photo_marks",
        create_sql: "CREATE TABLE photo_marks (
             path TEXT PRIMARY KEY,
             rating INTEGER NOT NULL DEFAULT 0,
             flag TEXT NOT NULL DEFAULT '',
             updated_at INTEGER NOT NULL)",
        columns: &[
            ("path", "TEXT", true),
            ("rating", "INT", false),
            ("flag", "TEXT", false),
            ("updated_at", "INT", false),
        ],
    },
    TableSpec {
        name: "folder_view",
        create_sql: "CREATE TABLE folder_view (
             key TEXT PRIMARY KEY,
             basis TEXT NOT NULL,
             ord TEXT NOT NULL,
             updated_at INTEGER NOT NULL)",
        columns: &[
            ("key", "TEXT", true),
            ("basis", "TEXT", false),
            ("ord", "TEXT", false),
            ("updated_at", "INT", false),
        ],
    },
];

fn table_columns(
    conn: &Connection,
    table: &str,
) -> Result<Vec<(String, String, bool, bool, bool)>, rusqlite::Error> {
    // (name, declared type, notnull, has default, is pk)
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)? != 0,
            r.get::<_, Option<String>>(4)?.is_some(),
            r.get::<_, i64>(5)? > 0,
        ))
    })?;
    rows.collect()
}

fn table_compatible(conn: &Connection, spec: &TableSpec) -> bool {
    let kind: Option<String> = conn
        .query_row(
            "SELECT type FROM sqlite_master WHERE name = ?1",
            params![spec.name],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if kind.as_deref() != Some("table") {
        return false;
    }
    let Ok(columns) = table_columns(conn, spec.name) else {
        return false;
    };
    for (name, type_sub, is_pk) in spec.columns {
        let Some((_, declared, _, _, pk)) =
            columns.iter().find(|(n, ..)| n == name)
        else {
            return false;
        };
        if !declared.to_uppercase().contains(type_sub) {
            return false;
        }
        if *is_pk && !pk {
            return false;
        }
    }
    // Extra columns are fine only when our inserts can omit them.
    for (name, _, notnull, has_default, _) in &columns {
        if spec.columns.iter().any(|(n, ..)| n == name) {
            continue;
        }
        if *notnull && !has_default {
            return false;
        }
    }
    true
}

/// Best-effort salvage before a table is dropped: settings JSON and
/// the wrapped meta secrets (thumbnail key, saved passwords). The
/// resume slot and folder views are deliberately not salvaged.
fn salvage_before_drop(
    conn: &Connection,
    table: &str,
) -> (Option<String>, Vec<(String, Vec<u8>)>) {
    let mut settings_json = None;
    let mut meta_rows = Vec::new();
    if table == "settings" {
        settings_json = conn
            .query_row("SELECT json FROM settings WHERE id = 1", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten();
    }
    if table == "meta" {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT key, value FROM meta
             WHERE key IN ('thumb_key_wrapped', 'saved_passwords_wrapped')",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            }) {
                meta_rows = rows.flatten().collect();
            }
        }
    }
    (settings_json, meta_rows)
}

/// Create/repair every expected table. Returns true when any table
/// had to be reset (dropped + recreated) — the takeover path.
fn ensure_schema(conn: &Connection) -> Result<bool, rusqlite::Error> {
    let mut reset = false;
    for spec in TABLE_SPECS {
        let exists: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1",
                params![spec.name],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .unwrap_or(false);
        if exists && table_compatible(conn, spec) {
            continue;
        }
        if exists {
            // Incompatible shape (or a view/trigger squatting on the
            // name): salvage what is worth keeping, then take over.
            let (settings_json, meta_rows) = salvage_before_drop(conn, spec.name);
            let kind: Option<String> = conn
                .query_row(
                    "SELECT type FROM sqlite_master WHERE name = ?1",
                    params![spec.name],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten();
            match kind.as_deref() {
                Some("view") => {
                    conn.execute_batch(&format!("DROP VIEW IF EXISTS {}", spec.name))?
                }
                Some("trigger") => {
                    conn.execute_batch(&format!("DROP TRIGGER IF EXISTS {}", spec.name))?
                }
                _ => conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", spec.name))?,
            }
            conn.execute_batch(spec.create_sql)?;
            if let Some(json) = settings_json {
                let _ = conn.execute(
                    "INSERT INTO settings (id, json) VALUES (1, ?1)",
                    params![json],
                );
            }
            for (key, value) in meta_rows {
                let _ = conn.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                );
            }
            reset = true;
        } else {
            conn.execute_batch(spec.create_sql)?;
        }
    }
    migrate_legacy_book_tables(conn);
    migrate_legacy_resume_slot(conn, now_ms());
    // Indexes: a same-named index on another table would silently
    // shadow ours with CREATE INDEX IF NOT EXISTS; drop it first.
    // idx_thumbs_accessed is a COVERING index (accessed_at, bytes,
    // key): enforce_caps runs COUNT(*)+SUM(bytes) on every put and
    // the victim scan selects key/bytes in accessed order — with
    // the old accessed_at-only index both walked the table (blob
    // pages included) under the DB lock, measured 1.4ms/put at
    // 2,000 rows and 34ms/put at 50,000; covering: 0.14ms / 2.8ms.
    for (index, table, column) in [
        ("idx_thumbs_accessed", "thumbs", "accessed_at, bytes, key"),
        ("idx_folder_view_updated", "folder_view", "updated_at"),
        ("idx_folder_index_updated", "folder_index", "updated_at"),
        ("idx_book_settings_updated", "book_settings", "updated_at"),
        ("idx_book_progress_updated", "book_progress", "updated_at"),
        ("idx_photo_marks_updated", "photo_marks", "updated_at"),
    ] {
        let existing: Option<(String, Option<String>)> = conn
            .query_row(
                "SELECT tbl_name, sql FROM sqlite_master
                 WHERE type = 'index' AND name = ?1",
                params![index],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        if let Some((owner, sql)) = &existing {
            // Wrong table, or an older narrower definition of ours:
            // recreate so CREATE IF NOT EXISTS cannot keep it.
            let stale = owner != table
                || (index == "idx_thumbs_accessed"
                    && !sql.as_deref().unwrap_or("").contains("bytes"));
            if stale {
                conn.execute_batch(&format!("DROP INDEX IF EXISTS {index}"))?;
            }
        }
        conn.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS {index} ON {table}({column})"
        ))?;
    }
    // This build owns the file now; stamp its schema version even
    // over a newer build's stamp.
    conn.execute_batch(&format!("PRAGMA user_version={SCHEMA_VERSION};"))?;
    // Probe every table the app is about to use; a failure here
    // sends init() down the backup-and-recreate path instead of
    // limping with a half-broken schema.
    for spec in TABLE_SPECS {
        conn.prepare(&format!("SELECT * FROM {} LIMIT 0", spec.name))?;
    }
    Ok(reset)
}

/// Settings JSON from a DB file that failed to open, if it reads.
fn salvage_settings_json(path: &Path) -> Option<String> {
    let conn = Connection::open(path).ok()?;
    conn.query_row("SELECT json FROM settings WHERE id = 1", [], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
}

fn open_checked(path: &Path) -> Result<(Connection, &'static str), rusqlite::Error> {
    let conn = Connection::open(path)?;
    // Single-file cleanliness: rollback journal (no -wal/-shm side
    // files next to the exe), wait briefly on locks instead of failing.
    conn.execute_batch(
        "PRAGMA journal_mode=DELETE;
         PRAGMA synchronous=NORMAL;
         PRAGMA busy_timeout=3000;
         PRAGMA foreign_keys=ON;
         PRAGMA secure_delete=ON;",
    )?;
    // Startup audit (v1.6.0): quick_check over a full-size thumb DB
    // (~200MB) measured ~97ms on the critical path before the first
    // window. Small DBs still check synchronously; large ones get a
    // schema/settings probe here and a full background check after
    // startup (background_integrity_check), so corruption is still
    // detected and logged without delaying launch. A probe failure
    // still takes the backup-and-recreate path in init().
    let db_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if db_bytes <= 32 * 1024 * 1024 {
        let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(rusqlite::Error::InvalidQuery);
        }
    }
    let reset = ensure_schema(&conn)?;
    Ok((conn, if reset { "schema_reset" } else { "ok" }))
}

/// Apply the user's real thumbnail policy and enforce it. This is
/// the only entry point that expires/evicts at startup.
/// Store the policy now, expire/enforce in the background after a
/// short delay. Startup audit: expire+enforce measured ~93ms
/// (COUNT/SUM scan over a full thumb table) before the first
/// window; put_thumb enforces caps on insert anyway, so deferring
/// the startup sweep changes nothing observable.
pub fn set_policy_deferred(policy: ThumbPolicy) {
    if let Some(db) = db() {
        db.set_policy_state(policy);
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if let Some(db) = db() {
            expire_old(&db);
            enforce_caps(&db, None);
        }
    });
}

/// Full integrity check on a side connection (background startup
/// work for large DBs; see open_checked). Read-only intent: the
/// result is logged by the caller, never acted on mid-session.
pub fn background_integrity_check(path: &Path) -> bool {
    let Ok(conn) = Connection::open(path) else { return false };
    let _ = conn.execute_batch("PRAGMA busy_timeout=3000;");
    conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
        .map(|check| check == "ok")
        .unwrap_or(false)
}

pub fn set_policy(policy: ThumbPolicy) {
    if let Some(db) = db() {
        db.set_policy_state(policy);
        expire_old(&db);
        enforce_caps(&db, None);
    }
}

/* ---------------- settings ---------------- */

pub fn load_settings_json() -> Option<String> {
    db()?.with_read(|conn| {
        conn.query_row("SELECT json FROM settings WHERE id = 1", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
    })
}

pub fn save_settings_json(json: &str) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| {
        conn.execute(
            "INSERT INTO settings (id, json) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
            params![json],
        )
        .is_ok()
    })
}

/* ---------------- settings schema migration ----------------
   The settings JSON carries `schemaVersion` (current:
   SETTINGS_SCHEMA_VERSION). Builds before it existed stamped
   `settingsVersion` with the same numbering, and the oldest files
   have neither; both read as their number / 0 here. Migration is a
   pure function over the parsed JSON so every historical shape is
   pinned by unit tests; load_settings in main.rs owns the IO and
   the saved-password side effect. */

/// Current settings JSON schema version. Bump when a migration step
/// is added to migrate_settings; never renumber existing steps.
pub const SETTINGS_SCHEMA_VERSION: i64 = 7;

pub struct SettingsMigration {
    pub settings: serde_json::Value,
    /// True when anything changed and the result should be persisted.
    pub migrated: bool,
    /// Plaintext `savedPasswords` stripped from an old settings
    /// file, for the caller to move into wrapped DB storage (or
    /// drop). Never present in `settings`.
    pub legacy_passwords: Option<serde_json::Value>,
}

/// Merge a saved settings value over `defaults` and migrate it to
/// the current schema. Existing values (including unknown keys from
/// a newer build) are preserved; a newer schema stamp is never
/// downgraded.
pub fn migrate_settings(
    saved: &serde_json::Value,
    defaults: &serde_json::Value,
) -> SettingsMigration {
    use serde_json::json;
    let mut settings = defaults.clone();
    let mut migrated = false;
    // schemaVersion is authoritative when present; settingsVersion
    // is the pre-schemaVersion stamp with the same numbering.
    let version = saved["schemaVersion"]
        .as_i64()
        .or_else(|| saved["settingsVersion"].as_i64())
        .unwrap_or(0);
    if let (Some(dst), Some(src)) = (settings.as_object_mut(), saved.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    // Migration to v2: never auto-open the last folder, and start
    // windowed (not fullscreen) even if an older settings file
    // says otherwise.
    if version < 2 {
        settings["startMode"] = json!("windowed");
        migrated = true;
    }
    // Migration to v3: the single librarySort split into view basis
    // (filename/title/author) + order (asc/desc/date). Map the old
    // value; anything unrecognized takes the defaults. Invalid
    // basis/order values from any source are likewise replaced —
    // takeover over error, per the schema policy.
    if version < 3 || settings.get("librarySort").is_some() {
        let (basis, order) = match settings["librarySort"].as_str() {
            Some("filename") => ("filename", "asc"),
            Some("filenameDesc") => ("filename", "desc"),
            Some("title") | Some("name") => ("title", "asc"),
            Some("titleDesc") | Some("nameDesc") => ("title", "desc"),
            Some("author") => ("author", "asc"),
            Some("mtimeDesc") => ("title", "mtimeDesc"),
            Some("mtimeAsc") => ("title", "mtimeAsc"),
            _ => ("title", "asc"),
        };
        // Only fill from the legacy value when the new keys were not
        // already set by a newer build.
        if saved.get("libraryBasis").is_none() {
            settings["libraryBasis"] = json!(basis);
        }
        if saved.get("libraryOrder").is_none() {
            settings["libraryOrder"] = json!(order);
        }
        migrated = true;
    }
    if !matches!(
        settings["libraryBasis"].as_str(),
        Some("filename" | "title" | "author")
    ) {
        settings["libraryBasis"] = json!("title");
        migrated = true;
    }
    if !matches!(
        settings["libraryOrder"].as_str(),
        Some("asc" | "desc" | "mtimeDesc" | "mtimeAsc")
    ) {
        settings["libraryOrder"] = json!("asc");
        migrated = true;
    }
    // Migration to v6 (ViewShelf rename): UI language preference.
    // Anything but auto/ko/en (including a missing value when the
    // defaults carry none) is corrected to auto — takeover over
    // error, same as basis/order above.
    if !matches!(settings["language"].as_str(), Some("auto" | "ko" | "en")) {
        settings["language"] = json!("auto");
        migrated = true;
    }
    let mut legacy_passwords = None;
    if let Some(obj) = settings.as_object_mut() {
        if obj.remove("lastFolder").is_some() {
            migrated = true;
        }
        if obj.remove("librarySort").is_some() {
            migrated = true;
        }
        // Migration to v4 (settings consolidation): context-menu
        // registration state duplicated the registry itself; the
        // registry is now the source of truth and only the opt-out
        // preference is kept.
        if obj.remove("contextMenuRegistered").is_some() {
            migrated = true;
        }
        if obj.remove("contextMenuCommand").is_some() {
            migrated = true;
        }
        // Migration to v5: auto-update was removed (v1.6.1); its
        // toggle is dropped so a leftover value is simply ignored.
        if obj.remove("autoUpdateCheck").is_some() {
            migrated = true;
        }
        // Migration to v7: filename encoding is per-book now
        // (book_encoding table); the global value is dropped.
        if obj.remove("filenameEncoding").is_some() {
            migrated = true;
        }
        // Saved passwords used to live as plaintext in settings.
        if let Some(legacy) = obj.remove("savedPasswords") {
            migrated = true;
            legacy_passwords = Some(legacy);
        }
    }
    // Stamp the current schema (both fields, so a downgrade to a
    // pre-schemaVersion build still sees its version). A stamp from
    // a newer build is kept as-is.
    if version <= SETTINGS_SCHEMA_VERSION {
        // Check the *saved* stamps: the defaults merge above would
        // otherwise mask a missing stamp and the file would never
        // be re-persisted with it.
        if saved["schemaVersion"] != json!(SETTINGS_SCHEMA_VERSION)
            || saved["settingsVersion"] != json!(SETTINGS_SCHEMA_VERSION)
        {
            migrated = true;
        }
        settings["schemaVersion"] = json!(SETTINGS_SCHEMA_VERSION);
        settings["settingsVersion"] = json!(SETTINGS_SCHEMA_VERSION);
    }
    SettingsMigration { settings, migrated, legacy_passwords }
}

/// Ensure a settings value about to be persisted carries the
/// current schema stamp (a partial update from the frontend must
/// not be able to strip or roll it back). Newer stamps are kept.
pub fn stamp_settings_schema(settings: &mut serde_json::Value) {
    use serde_json::json;
    let version = settings["schemaVersion"]
        .as_i64()
        .or_else(|| settings["settingsVersion"].as_i64())
        .unwrap_or(0);
    if version <= SETTINGS_SCHEMA_VERSION {
        settings["schemaVersion"] = json!(SETTINGS_SCHEMA_VERSION);
        settings["settingsVersion"] = json!(SETTINGS_SCHEMA_VERSION);
    }
}

/* ---------------- per-book progress + per-folder view state ----------------
   Disposable by design (schema takeover drops them without
   salvage) and containing paths, so never logged.

   Progress: one row per book (key = item id, which embeds the
   path and any chapter/nested suffix), newest first, LRU-capped
   by the progressCap setting (default 200, 0 = off, max 1000).
   Reaching the last page deletes the row (frontend calls
   delete_progress). The pre-existing single resume slot is
   absorbed on first open: migrated into book_progress (if still
   inside its old 7-day TTL) and the meta row removed. */

pub const RESUME_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const RESUME_KEY: &str = "resume_slot";
const MAX_RESUME_BYTES: usize = 64 * 1024;
const MAX_FOLDER_VIEWS: i64 = 1000;
pub const DEFAULT_PROGRESS_CAP: i64 = 200;
pub const MAX_PROGRESS_CAP: i64 = 1000;

fn valid_basis(v: &str) -> bool {
    matches!(v, "filename" | "title" | "author")
}
fn valid_order(v: &str) -> bool {
    matches!(v, "asc" | "desc" | "mtimeDesc" | "mtimeAsc")
}

/// Validate + stamp a progress slot JSON value. The backend owns
/// savedAt so ordering cannot be forged or skewed by the frontend.
fn prepare_resume(json_text: &str, now: i64) -> Option<String> {
    if json_text.len() > MAX_RESUME_BYTES {
        return None;
    }
    let mut value: serde_json::Value = serde_json::from_str(json_text).ok()?;
    let obj = value.as_object_mut()?;
    let item = obj.get("item")?.as_object()?;
    let path = item.get("path")?.as_str()?;
    if path.is_empty() || path.len() > 4096 {
        return None;
    }
    let page = obj.get("page")?.as_i64()?;
    if !(0..=1_000_000).contains(&page) {
        return None;
    }
    if let Some(ratio) = obj.get("scrollRatio").and_then(|v| v.as_f64()) {
        let clamped = if ratio.is_finite() { ratio.clamp(0.0, 1.0) } else { 0.0 };
        obj.insert("scrollRatio".to_string(), serde_json::json!(clamped));
    }
    if let Some(count) = obj.get("pageCount").and_then(|v| v.as_i64()) {
        if !(0..=1_000_000).contains(&count) {
            obj.remove("pageCount");
        }
    }
    obj.insert("savedAt".to_string(), serde_json::json!(now));
    serde_json::to_string(&value).ok()
}

/// Row key for a slot: item id (path + chapter suffix) when
/// present, else path + nested entry.
fn progress_key(value: &serde_json::Value) -> Option<String> {
    let item = value.get("item")?;
    if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
        if !id.is_empty() && id.len() <= 8192 {
            return Some(id.to_string());
        }
    }
    let path = item.get("path")?.as_str()?;
    match item.get("nestedEntry").and_then(|v| v.as_str()) {
        Some(nested) if !nested.is_empty() => Some(format!("{path}#{nested}")),
        _ => Some(path.to_string()),
    }
}

/* ---------------- batch path matching ----------------
   Delete/rename of N items used to rescan the small state tables
   (progress / book settings / folder view / folder index) once
   per item. The batch forms scan each table once and match every
   row against all paths at once: a row matches a path when it
   equals it or sits under it at a separator boundary. Matching
   checks the row's own separator prefixes against a hash set of
   the batch paths — O(rows x depth), independent of batch size. */

/// Separator-prefix candidates of `row`, longest first: the row
/// itself, then each prefix ending right before a separator.
fn separator_prefixes<'a>(row: &'a str, separators: &[char]) -> Vec<&'a str> {
    let mut out = vec![row];
    for (index, ch) in row.char_indices().rev() {
        if separators.contains(&ch) && index > 0 {
            out.push(&row[..index]);
        }
    }
    out
}

/// True when `row` equals or sits inside any path in `paths`.
fn row_at_or_inside(row: &str, paths: &HashSet<&str>, separators: &[char]) -> bool {
    separator_prefixes(row, separators)
        .iter()
        .any(|prefix| paths.contains(prefix))
}

/// Longest batch path that `row` equals or sits inside, if any.
/// Longest wins so a nested rename (folder + book inside it)
/// maps a row by its most specific rename.
fn longest_matching_path<'a>(
    row: &str,
    paths: &HashMap<&'a str, usize>,
    separators: &[char],
) -> Option<(&'a str, usize)> {
    // separator_prefixes is longest-first.
    for prefix in separator_prefixes(row, separators) {
        if let Some((&path, &index)) = paths.get_key_value(prefix) {
            return Some((path, index));
        }
    }
    None
}

/// Run `f` in one write transaction on the writer connection.
/// Multi-row batch updates (key renames with temp-key phases)
/// must not be observable half-applied by reader connections,
/// and a failure mid-batch rolls back instead of stranding rows
/// under temp keys. Falls back to running without a transaction
/// if BEGIN fails (should not happen: the writer lock is held
/// and nothing else opens transactions on this connection).
fn write_tx<T>(conn: &Connection, f: impl FnOnce(&Connection) -> T) -> T {
    match conn.unchecked_transaction() {
        Ok(tx) => {
            let out = f(&tx);
            let _ = tx.commit();
            out
        }
        Err(_) => f(conn),
    }
}

/// Apply key renames `(old, new)` to one keyed table in a single
/// transaction. Semantics preserved from the old per-item form:
/// an existing row at the destination wins and the source row is
/// dropped — unless the destination is itself a source in this
/// batch (swap / chain), in which case both rows move. Duplicate
/// destinations keep the first source. Moves go through unique
/// temp keys so swaps cannot collide midway. `existing` is the
/// table's full key set when the caller already scanned it;
/// otherwise destination existence is probed by primary key.
fn apply_key_renames_conn(
    conn: &Connection,
    table: &str,
    moves: Vec<(String, String)>,
    existing: Option<&HashSet<String>>,
) {
    // Dedupe by source (first wins), drop no-ops.
    let mut seen_sources: HashSet<String> = HashSet::new();
    let moves: Vec<(String, String)> = moves
        .into_iter()
        .filter(|(old, new)| old != new && seen_sources.insert(old.clone()))
        .collect();
    if moves.is_empty() {
        return;
    }
    write_tx(conn, |conn| {
        let sources: HashSet<String> =
            moves.iter().map(|(old, _)| old.clone()).collect();
        let destination_exists = |key: &str| -> bool {
            match existing {
                Some(set) => set.contains(key),
                None => conn
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE key = ?1"),
                        params![key],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|n| n > 0)
                    .unwrap_or(false),
            }
        };
        let mut claimed_destinations: HashSet<String> = HashSet::new();
        let mut effective: Vec<(String, String)> = Vec::new();
        let mut dropped: Vec<String> = Vec::new();
        for (old, new) in moves {
            let blocked = (destination_exists(&new) && !sources.contains(&new))
                || !claimed_destinations.insert(new.clone());
            if blocked {
                dropped.push(old);
            } else {
                effective.push((old, new));
            }
        }
        for old in &dropped {
            let _ = conn.execute(
                &format!("DELETE FROM {table} WHERE key = ?1"),
                params![old],
            );
        }
        // Phase 1: sources to temp keys. Phase 2: temp to final.
        let mut temps: Vec<(String, String)> = Vec::with_capacity(effective.len());
        for (index, (old, new)) in effective.into_iter().enumerate() {
            let mut temp = format!("\0viewshelf-rename-{index}");
            let mut salt = 0u32;
            while destination_exists(&temp)
                || sources.contains(&temp)
                || claimed_destinations.contains(&temp)
            {
                salt += 1;
                temp = format!("\0viewshelf-rename-{index}-{salt}");
            }
            if conn
                .execute(
                    &format!("UPDATE {table} SET key = ?2 WHERE key = ?1"),
                    params![old, temp],
                )
                .map(|n| n > 0)
                .unwrap_or(false)
            {
                temps.push((temp, new));
            }
        }
        for (temp, new) in temps {
            let _ = conn.execute(
                &format!("UPDATE {table} SET key = ?2 WHERE key = ?1"),
                params![temp, new],
            );
        }
    });
}

fn prune_progress_conn(conn: &Connection, cap: i64) {
    let cap = cap.clamp(0, MAX_PROGRESS_CAP);
    let _ = conn.execute(
        "DELETE FROM book_progress WHERE key IN (
             SELECT key FROM book_progress
             ORDER BY updated_at DESC LIMIT -1 OFFSET ?1)",
        params![cap],
    );
}

fn save_progress_conn(conn: &Connection, json_text: &str, now: i64, cap: i64) -> bool {
    if cap <= 0 {
        return false;
    }
    let Some(prepared) = prepare_resume(json_text, now) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&prepared) else {
        return false;
    };
    let (Some(key), Some(path)) = (
        progress_key(&value),
        value["item"]["path"].as_str().map(|s| s.to_string()),
    ) else {
        return false;
    };
    // Monotonic stamp: rapid saves inside one millisecond still
    // order correctly for LRU.
    let max_updated: i64 = conn
        .query_row("SELECT COALESCE(MAX(updated_at), 0) FROM book_progress", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    let stamp = now.max(max_updated + 1);
    let stored = conn
        .execute(
            "INSERT INTO book_progress (key, path, data, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
                 path = excluded.path, data = excluded.data,
                 updated_at = excluded.updated_at",
            params![key, path, prepared, stamp],
        )
        .is_ok();
    if stored {
        prune_progress_conn(conn, cap);
    }
    stored
}

fn list_progress_conn(conn: &Connection, limit: i64) -> Vec<String> {
    let limit = limit.clamp(0, MAX_PROGRESS_CAP);
    let Ok(mut stmt) = conn.prepare(
        "SELECT data FROM book_progress ORDER BY updated_at DESC LIMIT ?1",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![limit], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten()
        .filter(|text| prepare_resume(text, 0).is_some() || {
            // prepare_resume stamps savedAt=0 here only as a shape
            // check; the stored text keeps its real stamp.
            serde_json::from_str::<serde_json::Value>(text)
                .map(|v| v["item"]["path"].is_string() && v["page"].is_i64())
                .unwrap_or(false)
        })
        .collect()
}

/// Absorb the legacy single resume slot into book_progress.
fn migrate_legacy_resume_slot(conn: &Connection, now: i64) {
    let raw: Option<Vec<u8>> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            params![RESUME_KEY],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(raw) = raw else { return };
    // Whatever happens, the single slot is gone after this.
    let _ = conn.execute("DELETE FROM meta WHERE key = ?1", params![RESUME_KEY]);
    let Ok(text) = String::from_utf8(raw) else { return };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    let saved_at = value["savedAt"].as_i64().unwrap_or(0);
    if saved_at <= 0 || now - saved_at > RESUME_TTL_MS {
        return; // expired legacy slot: erased, not migrated
    }
    // Keep the original stamp so recency ordering stays honest.
    let _ = save_progress_conn(conn, &text, saved_at, DEFAULT_PROGRESS_CAP);
}

fn delete_progress_conn(conn: &Connection, key: &str) -> bool {
    conn.execute("DELETE FROM book_progress WHERE key = ?1", params![key])
        .map(|n| n > 0)
        .unwrap_or(false)
}

/// (key, path) of every progress row. The table is capped
/// (MAX_PROGRESS_CAP), so one scan per batch is bounded; the
/// heavy `data` column is fetched only for rows a rename
/// actually touches.
fn progress_key_paths(conn: &Connection) -> Vec<(String, String)> {
    let Ok(mut stmt) = conn.prepare("SELECT key, path FROM book_progress") else {
        return Vec::new();
    };
    let Ok(mapped) = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    mapped.flatten().collect()
}

/// Keys of progress rows at/inside any of `paths` (scan half;
/// the caller deletes on the writer so the scan can run on a
/// reader). One scan for the whole batch.
fn progress_keys_for_paths(conn: &Connection, paths: &[String]) -> Vec<String> {
    let path_set: HashSet<&str> = paths.iter().map(|p| p.as_str()).collect();
    progress_key_paths(conn)
        .into_iter()
        .filter(|(_, row_path)| row_at_or_inside(row_path, &path_set, &['/', '\\']))
        .map(|(key, _)| key)
        .collect()
}

fn delete_keys_conn(conn: &Connection, table: &str, keys: &[String]) {
    if keys.is_empty() {
        return;
    }
    write_tx(conn, |conn| {
        for key in keys {
            let _ = conn.execute(
                &format!("DELETE FROM {table} WHERE key = ?1"),
                params![key],
            );
        }
    });
}

/// Drop progress for deleted books and anything inside them
/// (folder delete: descendant books; archive delete: chapters).
fn delete_progress_for_paths_conn(conn: &Connection, paths: &[String]) {
    let keys = progress_keys_for_paths(conn, paths);
    delete_keys_conn(conn, "book_progress", &keys);
}

fn delete_progress_for_path_conn(conn: &Connection, path: &str) {
    delete_progress_for_paths_conn(conn, &[path.to_string()]);
}

/// Pure rename computation over a batch of renames
/// `(old_path, new_path, new_name)`: (old key, new key, mapped
/// path, JSON) per affected row, matched against the original
/// row paths so swaps/chains map correctly. Split from IO so
/// the scan/JSON work runs outside the writer lock. Rows whose
/// stored JSON is oversize (hostile DB) are skipped, not parsed.
fn rename_progress_updates(
    rows: &[(String, String, String)],
    renames: &[(String, String, String)],
) -> Vec<(String, String, String, String)> {
    let old_paths: HashMap<&str, usize> = renames
        .iter()
        .enumerate()
        .filter(|(_, (old, new, _))| old != new)
        .map(|(index, (old, _, _))| (old.as_str(), index))
        .collect();
    if old_paths.is_empty() {
        return Vec::new();
    }
    let mut updates = Vec::new();
    for (key, row_path, data) in rows {
        let Some((old_path, rename_index)) =
            longest_matching_path(row_path, &old_paths, &['/', '\\'])
        else {
            continue;
        };
        if data.len() > MAX_RESUME_BYTES {
            continue;
        }
        let (_, new_path, new_name) = &renames[rename_index];
        let rest = &row_path[old_path.len()..];
        let mapped_path = format!("{new_path}{rest}");
        let Ok(mut slot) = serde_json::from_str::<serde_json::Value>(data) else {
            continue;
        };
        let exact = rest.is_empty();
        slot["item"]["path"] = serde_json::json!(mapped_path);
        if let Some(id) = slot["item"]["id"].as_str().map(|s| s.to_string()) {
            if let Some(id_rest) = id.strip_prefix(old_path) {
                slot["item"]["id"] = serde_json::json!(format!("{new_path}{id_rest}"));
            } else if exact {
                slot["item"]["id"] = serde_json::json!(mapped_path);
            }
        }
        if exact {
            slot["item"]["fileName"] = serde_json::json!(new_name);
            slot["displayName"] = serde_json::json!(new_name);
        }
        if slot["parentPath"].as_str() == Some(old_path) {
            slot["parentPath"] = serde_json::json!(new_path);
        }
        let Some(new_key) = progress_key(&slot) else { continue };
        let Ok(text) = serde_json::to_string(&slot) else { continue };
        updates.push((key.clone(), new_key, mapped_path, text));
    }
    updates
}

/// Apply progress rename updates in one transaction, with the
/// same destination semantics as apply_key_renames_conn (an
/// existing destination row wins unless it is itself moving;
/// swaps go through temp keys). `existing_keys` is every key in
/// the table from the caller's scan.
fn apply_progress_updates_conn(
    conn: &Connection,
    updates: Vec<(String, String, String, String)>,
    existing_keys: &HashSet<String>,
) {
    let mut seen_sources: HashSet<String> = HashSet::new();
    let updates: Vec<_> = updates
        .into_iter()
        .filter(|(key, _, _, _)| seen_sources.insert(key.clone()))
        .collect();
    if updates.is_empty() {
        return;
    }
    write_tx(conn, |conn| {
        let sources: HashSet<String> =
            updates.iter().map(|(key, _, _, _)| key.clone()).collect();
        let mut claimed: HashSet<String> = HashSet::new();
        let mut effective = Vec::new();
        for update in updates {
            let (_, new_key, _, _) = &update;
            let blocked = (existing_keys.contains(new_key)
                && !sources.contains(new_key))
                || !claimed.insert(new_key.clone());
            if blocked {
                // Destination row wins; the source row goes.
                let _ = conn.execute(
                    "DELETE FROM book_progress WHERE key = ?1",
                    params![update.0],
                );
            } else {
                effective.push(update);
            }
        }
        // Rewrite path/data under temp keys first so a swap's
        // second half cannot collide with the first.
        let mut temps = Vec::with_capacity(effective.len());
        for (index, (key, new_key, mapped_path, text)) in
            effective.into_iter().enumerate()
        {
            let mut temp = format!("\0viewshelf-rename-{index}");
            let mut salt = 0u32;
            while existing_keys.contains(&temp)
                || sources.contains(&temp)
                || claimed.contains(&temp)
            {
                salt += 1;
                temp = format!("\0viewshelf-rename-{index}-{salt}");
            }
            if conn
                .execute(
                    "UPDATE book_progress SET key = ?2, path = ?3, data = ?4
                     WHERE key = ?1",
                    params![key, temp, mapped_path, text],
                )
                .map(|n| n > 0)
                .unwrap_or(false)
            {
                temps.push((temp, new_key));
            }
        }
        for (temp, new_key) in temps {
            let _ = conn.execute(
                "UPDATE book_progress SET key = ?2 WHERE key = ?1",
                params![temp, new_key],
            );
        }
    });
}

/// Scan half of a progress rename batch: (updates, all existing
/// keys). Runs on a reader in the public form; the conn form
/// below is for tests / single-connection callers.
fn progress_rename_plan(
    conn: &Connection,
    renames: &[(String, String, String)],
) -> (Vec<(String, String, String, String)>, HashSet<String>) {
    let key_paths = progress_key_paths(conn);
    let existing_keys: HashSet<String> =
        key_paths.iter().map(|(key, _)| key.clone()).collect();
    let old_paths: HashMap<&str, usize> = renames
        .iter()
        .enumerate()
        .filter(|(_, (old, new, _))| old != new)
        .map(|(index, (old, _, _))| (old.as_str(), index))
        .collect();
    if old_paths.is_empty() {
        return (Vec::new(), existing_keys);
    }
    let mut rows: Vec<(String, String, String)> = Vec::new();
    for (key, row_path) in key_paths {
        if longest_matching_path(&row_path, &old_paths, &['/', '\\']).is_none() {
            continue;
        }
        // Length-guarded fetch: a hostile oversize row is skipped
        // without allocating it.
        let data: Option<String> = conn
            .query_row(
                "SELECT CASE WHEN length(data) <= ?2 THEN data END
                 FROM book_progress WHERE key = ?1",
                params![key, MAX_RESUME_BYTES as i64],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten();
        if let Some(data) = data {
            rows.push((key, row_path, data));
        }
    }
    (rename_progress_updates(&rows, renames), existing_keys)
}

/// Carry progress over a batch of renames: one (key, path) scan,
/// `data` fetched only for matched rows, one write transaction.
fn rename_progress_batch_conn(
    conn: &Connection,
    renames: &[(String, String, String)],
) {
    let (updates, existing_keys) = progress_rename_plan(conn, renames);
    apply_progress_updates_conn(conn, updates, &existing_keys);
}

fn rename_progress_conn(conn: &Connection, old_path: &str, new_path: &str, new_name: &str) {
    rename_progress_batch_conn(
        conn,
        &[(old_path.to_string(), new_path.to_string(), new_name.to_string())],
    );
}

pub fn save_progress(json_text: &str, cap: i64) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| save_progress_conn(conn, json_text, now_ms(), cap))
}

pub fn list_progress(limit: i64) -> Vec<String> {
    let Some(db) = db() else { return Vec::new() };
    db.with_read(|conn| list_progress_conn(conn, limit))
}

pub fn delete_progress(key: &str) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| delete_progress_conn(conn, key))
}

pub fn prune_progress(cap: i64) {
    if let Some(db) = db() {
        db.with_write(|conn| prune_progress_conn(conn, cap));
    }
}

/// Batch form: one scan + one write transaction for every
/// deleted path, instead of a full table scan per item.
pub fn delete_progress_for_paths(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    // Scan on a reader, delete on the writer: the table scan no
    // longer blocks other writers.
    let Some(db) = db() else { return };
    let keys = db.with_read(|conn| progress_keys_for_paths(conn, paths));
    if keys.is_empty() {
        return;
    }
    db.with_write(|conn| delete_keys_conn(conn, "book_progress", &keys));
}

pub fn delete_progress_for_path(path: &str) {
    delete_progress_for_paths(&[path.to_string()]);
}

/// Batch form: progress for every renamed item moves with one
/// scan and one write transaction (see rename_progress_batch_conn).
pub fn rename_progress_batch(renames: &[(String, String, String)]) {
    if renames.iter().all(|(old, new, _)| old == new) {
        return;
    }
    let Some(db) = db() else { return };
    // Scan + JSON work on a reader; the apply step runs as one
    // transaction on the writer.
    let (updates, existing_keys) =
        db.with_read(|conn| progress_rename_plan(conn, renames));
    if updates.is_empty() {
        return;
    }
    db.with_write(|conn| apply_progress_updates_conn(conn, updates, &existing_keys));
}

pub fn rename_progress(old_path: &str, new_path: &str, new_name: &str) {
    rename_progress_batch(&[(
        old_path.to_string(),
        new_path.to_string(),
        new_name.to_string(),
    )]);
}

/* Compatibility wrappers (QA harness + most-recent slot): the
   single-slot API now reads/writes the per-book table. */
fn save_resume_conn(conn: &Connection, json_text: &str, now: i64) -> bool {
    save_progress_conn(conn, json_text, now, DEFAULT_PROGRESS_CAP)
}

fn load_resume_conn(conn: &Connection, now: i64) -> Option<String> {
    migrate_legacy_resume_slot(conn, now);
    list_progress_conn(conn, 1).into_iter().next()
}

pub fn save_resume(json_text: &str) -> bool {
    save_progress(json_text, DEFAULT_PROGRESS_CAP)
}

pub fn load_resume() -> Option<String> {
    let db = db()?;
    // Legacy-slot migration is a write; only take the writer when
    // a legacy row actually exists.
    let has_legacy = db.with_read(|conn| {
        conn.query_row(
            "SELECT COUNT(*) FROM meta WHERE key = ?1",
            params![RESUME_KEY],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    });
    if has_legacy {
        db.with_write(|conn| migrate_legacy_resume_slot(conn, now_ms()));
    }
    db.with_read(|conn| list_progress_conn(conn, 1).into_iter().next())
}

pub fn clear_resume() -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| {
        let _ = conn.execute("DELETE FROM meta WHERE key = ?1", params![RESUME_KEY]);
        conn.execute("DELETE FROM book_progress", []).is_ok()
    })
}

/// Per-folder view state: basis + order remembered per folder (or
/// chapter-list) key, capped with oldest-first pruning.
fn save_folder_view_conn(
    conn: &Connection,
    key: &str,
    basis: &str,
    order: &str,
    now: i64,
) -> bool {
    if key.is_empty() || key.len() > 4096 || !valid_basis(basis) || !valid_order(order) {
        return false;
    }
    let stored = conn
        .execute(
            "INSERT INTO folder_view (key, basis, ord, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
                 basis = excluded.basis, ord = excluded.ord,
                 updated_at = excluded.updated_at",
            params![key, basis, order, now],
        )
        .is_ok();
    if stored {
        let _ = conn.execute(
            "DELETE FROM folder_view WHERE key IN (
                 SELECT key FROM folder_view
                 ORDER BY updated_at DESC LIMIT -1 OFFSET ?1)",
            params![MAX_FOLDER_VIEWS],
        );
    }
    stored
}

fn get_folder_view_conn(conn: &Connection, key: &str) -> Option<(String, String)> {
    let (basis, order): (String, String) = conn
        .query_row(
            "SELECT basis, ord FROM folder_view WHERE key = ?1",
            params![key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten()?;
    if valid_basis(&basis) && valid_order(&order) {
        Some((basis, order))
    } else {
        None
    }
}

pub fn save_folder_view(key: &str, basis: &str, order: &str) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| save_folder_view_conn(conn, key, basis, order, now_ms()))
}

pub fn get_folder_view(key: &str) -> Option<(String, String)> {
    db()?.with_read(|conn| get_folder_view_conn(conn, key))
}

/* Per-book settings overrides (v2.4.0): one JSON row per book
   holding only the fields the user changed for that book (mode,
   filename encoding, cover/spread pairing, margin trim, image
   correction). Absent field = global default applies; deleting the
   row (or a field) returns the book to the global defaults. Keys
   are the book path, with a NUL + entry suffix for nested chapters.
   Legacy book_mode / book_encoding rows migrate into this table. */
const MAX_BOOK_SETTINGS: i64 = 5000;
const MAX_BOOK_SETTINGS_BYTES: usize = 4096;

fn valid_book_mode(mode: &str) -> bool { matches!(mode, "book" | "webtoon") }
fn valid_book_encoding(enc: &str) -> bool {
    matches!(enc, "auto" | "cp949" | "sjis" | "gbk" | "utf8")
}

/// Whitelist + range-check an override object. Unknown fields and
/// invalid values are dropped; encoding "auto" means no override.
pub fn sanitize_book_settings(data: &serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Map};
    let mut out = Map::new();
    let Some(obj) = data.as_object() else { return json!({}) };
    if let Some(mode) = obj.get("mode").and_then(|v| v.as_str()) {
        if valid_book_mode(mode) {
            out.insert("mode".into(), json!(mode));
        }
    }
    if let Some(enc) = obj.get("encoding").and_then(|v| v.as_str()) {
        if valid_book_encoding(enc) && enc != "auto" {
            out.insert("encoding".into(), json!(enc));
        }
    }
    for key in ["coverAlone", "spreadOffset", "trimMargins",
                "grayscale", "invert"] {
        if let Some(v) = obj.get(key).and_then(|v| v.as_bool()) {
            out.insert(key.into(), json!(v));
        }
    }
    for (key, lo, hi) in [("trimStrength", 0.0, 100.0),
                          ("brightness", 30.0, 200.0),
                          ("contrast", 30.0, 200.0),
                          ("gamma", 40.0, 250.0)] {
        if let Some(v) = obj.get(key).and_then(|v| v.as_f64()) {
            if v.is_finite() {
                out.insert(key.into(), json!(v.clamp(lo, hi).round()));
            }
        }
    }
    serde_json::Value::Object(out)
}

fn save_book_settings_conn(
    conn: &Connection, key: &str, data: &serde_json::Value, now: i64,
) -> bool {
    if key.is_empty() || key.len() > 4096 { return false; }
    let clean = sanitize_book_settings(data);
    if clean.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        // No overrides left: the row itself goes away.
        return conn.execute(
            "DELETE FROM book_settings WHERE key = ?1", params![key]).is_ok();
    }
    let Ok(text) = serde_json::to_string(&clean) else { return false };
    if text.len() > MAX_BOOK_SETTINGS_BYTES { return false; }
    let stored = conn.execute(
        "INSERT INTO book_settings (key, data, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET data = excluded.data,
             updated_at = excluded.updated_at",
        params![key, text, now]).is_ok();
    if stored {
        let _ = conn.execute(
            "DELETE FROM book_settings WHERE key IN (
                 SELECT key FROM book_settings
                 ORDER BY updated_at DESC LIMIT -1 OFFSET ?1)",
            params![MAX_BOOK_SETTINGS]);
    }
    stored
}

fn get_book_settings_conn(conn: &Connection, key: &str) -> Option<serde_json::Value> {
    // Length-guarded: stored rows are capped at
    // MAX_BOOK_SETTINGS_BYTES on save; a hostile DB row must not
    // be allocated whole just to be sanitized away.
    let text: String = conn.query_row(
        "SELECT CASE WHEN length(data) <= ?2 THEN data END
         FROM book_settings WHERE key = ?1",
        params![key, (MAX_BOOK_SETTINGS_BYTES * 4) as i64],
        |r| r.get::<_, Option<String>>(0)).optional().ok().flatten().flatten()?;
    let parsed: serde_json::Value = serde_json::from_str(&text).ok()?;
    let clean = sanitize_book_settings(&parsed);
    if clean.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        None
    } else {
        Some(clean)
    }
}

pub fn save_book_settings(key: &str, data: &serde_json::Value) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| save_book_settings_conn(conn, key, data, now_ms()))
}

pub fn get_book_settings(key: &str) -> Option<serde_json::Value> {
    db()?.with_read(|conn| get_book_settings_conn(conn, key))
}

/* ---------------- photo culling marks (v2.8.0) ----------------
   Rating/flag per photo path, mirrored to the XMP sidecar by
   the caller when that setting is on. The DB copy is what makes
   badges/filters fast without reading every sidecar at scan. */

pub fn save_photo_mark(path: &str, rating: i32, flag: &str) -> bool {
    let Some(db) = db() else { return false };
    // Rating -1 normalizes to 0 + reject flag (v2.8.5): the
    // stored model is rating 0..=5, reject only in the flag.
    let flag = if matches!(flag, "pick" | "reject") { flag }
        else if rating < 0 { "reject" } else { "" };
    let rating = rating.clamp(0, 5);
    db.with_write(|conn| {
        if rating == 0 && flag.is_empty() {
            conn.execute("DELETE FROM photo_marks WHERE path = ?1", params![path])
                .is_ok()
        } else {
            conn.execute(
                "INSERT INTO photo_marks (path, rating, flag, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                   rating = excluded.rating, flag = excluded.flag,
                   updated_at = excluded.updated_at",
                params![path, rating, flag, now_ms()],
            )
            .is_ok()
        }
    })
}

/// Marks for many paths in one query: path -> (rating, flag).
pub fn photo_marks_for(
    paths: &[String],
) -> std::collections::HashMap<String, (i32, String)> {
    let mut out = std::collections::HashMap::new();
    let Some(db) = db() else { return out };
    if paths.is_empty() {
        return out;
    }
    db.with_read(|conn| {
        for chunk in paths.chunks(400) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT path, rating, flag FROM photo_marks WHERE path IN ({placeholders})"
            );
            if let Ok(mut stmt) = conn.prepare(&sql) {
                let params: Vec<&dyn rusqlite::ToSql> =
                    chunk.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
                if let Ok(rows) = stmt.query_map(params.as_slice(), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i32>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        // Legacy rows may carry rating -1.
                        let flag = if matches!(row.2.as_str(), "pick" | "reject") {
                            row.2
                        } else if row.1 < 0 {
                            "reject".to_string()
                        } else {
                            String::new()
                        };
                        out.insert(row.0, (row.1.clamp(0, 5), flag));
                    }
                }
            }
        }
    });
    out
}

pub fn delete_photo_marks_for_paths(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let Some(db) = db() else { return };
    db.with_write(|conn| {
        for chunk in paths.chunks(400) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!("DELETE FROM photo_marks WHERE path IN ({placeholders})");
            let params: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
            let _ = conn.execute(&sql, params.as_slice());
        }
    });
}

/// Clear every override for one book (back to global defaults).
pub fn clear_book_settings(key: &str) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| {
        conn.execute(
            "DELETE FROM book_settings WHERE key = ?1", params![key]).is_ok()
    })
}

/// Keys of book-settings rows at/inside any of `paths` (nested
/// chapter keys carry a NUL suffix). One scan for the batch;
/// the table is capped at MAX_BOOK_SETTINGS rows.
fn book_settings_keys_for_paths(conn: &Connection, paths: &[String]) -> Vec<String> {
    let path_set: HashSet<&str> = paths.iter().map(|p| p.as_str()).collect();
    let Ok(mut stmt) = conn.prepare("SELECT key FROM book_settings") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten()
        .filter(|key| row_at_or_inside(key, &path_set, &['/', '\\', '\0']))
        .collect()
}

fn delete_book_settings_for_paths_conn(conn: &Connection, paths: &[String]) {
    let keys = book_settings_keys_for_paths(conn, paths);
    delete_keys_conn(conn, "book_settings", &keys);
}

/// Drop overrides for deleted books and anything inside them.
/// Batch form: one scan + one write transaction per delete
/// batch instead of a full scan per item.
pub fn delete_book_settings_for_paths(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let Some(db) = db() else { return };
    let keys = db.with_read(|conn| book_settings_keys_for_paths(conn, paths));
    if keys.is_empty() {
        return;
    }
    db.with_write(|conn| delete_keys_conn(conn, "book_settings", &keys));
}

pub fn delete_book_settings_for_path(path: &str) {
    delete_book_settings_for_paths(&[path.to_string()]);
}

/// Fold legacy book_mode / book_encoding tables (pre-v2.4.0) into
/// book_settings, then drop them. Existing book_settings fields win.
fn migrate_legacy_book_tables(conn: &Connection) {
    for (table, field) in [("book_mode", "mode"), ("book_encoding", "encoding")] {
        let exists: bool = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![table], |r| r.get::<_, i64>(0),
        ).map(|n| n > 0).unwrap_or(false);
        if !exists { continue; }
        let value_col = if table == "book_mode" { "mode" } else { "encoding" };
        let rows: Vec<(String, String, i64)> = {
            let Ok(mut stmt) = conn.prepare(&format!(
                "SELECT key, {value_col}, updated_at FROM {table}")) else {
                continue;
            };
            let Ok(mapped) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?,
                    r.get::<_, i64>(2).unwrap_or(0)))
            }) else { continue };
            mapped.flatten().collect()
        };
        for (key, value, updated_at) in rows {
            let mut data = get_book_settings_conn(conn, &key)
                .unwrap_or_else(|| serde_json::json!({}));
            if data.get(field).is_none() {
                data[field] = serde_json::json!(value);
                save_book_settings_conn(conn, &key, &data, updated_at);
            }
        }
        let _ = conn.execute_batch(&format!("DROP TABLE IF EXISTS {table}"));
    }
}

/* ---------------- folder index cache (quick-jump sections) ----------------
   The section map for one folder + basis/order/parse-tags combo,
   validated by folder mtime + entry count. Disposable like folder
   view state: a validation miss deletes the row and the caller
   recollects. Sections are stored as compact JSON
   [["ㄱ",0],["A",120],...] — group letters and start indices only,
   no filenames. */

pub struct FolderIndexRow {
    pub total: i64,
    pub sections_json: String,
}

const MAX_FOLDER_INDEXES: i64 = 1000;
const MAX_SECTIONS_BYTES: usize = 64 * 1024;

fn folder_index_key(path: &str, basis: &str, order: &str, parse_tags: bool) -> String {
    format!("{path}\0{basis}\0{order}\0{}", parse_tags as u8)
}

fn save_folder_index_conn(
    conn: &Connection,
    path: &str,
    basis: &str,
    order: &str,
    parse_tags: bool,
    folder_mtime: i64,
    entry_count: i64,
    total: i64,
    sections_json: &str,
    now: i64,
) -> bool {
    if path.is_empty() || path.len() > 4096 || !valid_basis(basis)
        || !matches!(order, "asc" | "desc")
        || !(0..=20_000).contains(&total)
        || !(0..=100_000).contains(&entry_count)
        || sections_json.len() > MAX_SECTIONS_BYTES
        || serde_json::from_str::<serde_json::Value>(sections_json).is_err()
    {
        return false;
    }
    let key = folder_index_key(path, basis, order, parse_tags);
    let stored = conn
        .execute(
            "INSERT INTO folder_index
                 (key, basis, ord, parse_tags, folder_mtime, entry_count,
                  total, sections, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(key) DO UPDATE SET
                 folder_mtime = excluded.folder_mtime,
                 entry_count = excluded.entry_count,
                 total = excluded.total,
                 sections = excluded.sections,
                 updated_at = excluded.updated_at",
            params![key, basis, order, parse_tags as i64, folder_mtime,
                    entry_count, total, sections_json, now],
        )
        .is_ok();
    if stored {
        let _ = conn.execute(
            "DELETE FROM folder_index WHERE key IN (
                 SELECT key FROM folder_index
                 ORDER BY updated_at DESC LIMIT -1 OFFSET ?1)",
            params![MAX_FOLDER_INDEXES],
        );
    }
    stored
}

/// Cached section map, only when folder mtime + entry count still
/// match the probe. A mismatch deletes the row (never serve a map
/// that might lie) and reads as a miss.
fn get_folder_index_conn(
    conn: &Connection,
    path: &str,
    basis: &str,
    order: &str,
    parse_tags: bool,
    folder_mtime: i64,
    entry_count: i64,
) -> Option<FolderIndexRow> {
    if !valid_basis(basis) || !matches!(order, "asc" | "desc") {
        return None;
    }
    let key = folder_index_key(path, basis, order, parse_tags);
    let row: Option<(i64, i64, i64, Option<String>)> = conn
        .query_row(
            "SELECT folder_mtime, entry_count, total,
                    CASE WHEN length(sections) <= ?2 THEN sections END
             FROM folder_index WHERE key = ?1",
            params![key, MAX_SECTIONS_BYTES as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .ok()
        .flatten();
    let (mtime, count, total, sections_json) = row?;
    let sections_json = sections_json?;
    if !(0..=20_000).contains(&total) {
        return None;
    }
    if mtime != folder_mtime || count != entry_count {
        let _ = conn.execute(
            "DELETE FROM folder_index WHERE key = ?1", params![key]);
        return None;
    }
    Some(FolderIndexRow { total, sections_json })
}

#[allow(clippy::too_many_arguments)]
pub fn save_folder_index(
    path: &str, basis: &str, order: &str, parse_tags: bool,
    folder_mtime: i64, entry_count: i64, total: i64, sections_json: &str,
) -> bool {
    let Some(db) = db() else { return false };
    db.with_write(|conn| save_folder_index_conn(conn, path, basis, order, parse_tags,
        folder_mtime, entry_count, total, sections_json, now_ms()))
}

pub fn get_folder_index(
    path: &str, basis: &str, order: &str, parse_tags: bool,
    folder_mtime: i64, entry_count: i64,
) -> Option<FolderIndexRow> {
    let db = db()?;
    // Read on a reader; a validation mismatch deletes the stale
    // row on the writer, guarded by the fingerprint that was read
    // so a fresher row stored meanwhile is never deleted.
    let row = db.with_read(|conn| {
        if !valid_basis(basis) || !matches!(order, "asc" | "desc") {
            return None;
        }
        let key = folder_index_key(path, basis, order, parse_tags);
        conn.query_row(
            "SELECT folder_mtime, entry_count, total,
                    CASE WHEN length(sections) <= ?2 THEN sections END
             FROM folder_index WHERE key = ?1",
            params![key, MAX_SECTIONS_BYTES as i64],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?, r.get::<_, Option<String>>(3)?)),
        )
        .optional()
        .ok()
        .flatten()
    })?;
    let (mtime, count, total, sections_json) = row;
    let sections_json = sections_json?;
    if !(0..=20_000).contains(&total) {
        return None;
    }
    if mtime != folder_mtime || count != entry_count {
        let key = folder_index_key(path, basis, order, parse_tags);
        db.with_write(|conn| {
            let _ = conn.execute(
                "DELETE FROM folder_index
                 WHERE key = ?1 AND folder_mtime = ?2 AND entry_count = ?3",
                params![key, mtime, count],
            );
        });
        return None;
    }
    Some(FolderIndexRow { total, sections_json })
}

/* ---------------- saved archive passwords ----------------
   Opt-in remembered passwords, DPAPI-wrapped (user scope) in the
   meta table. They are never written to the settings JSON. On a
   foreign PC/user the blob simply does not unwrap: the list reads
   as absent and the user is prompted again. Note the remaining
   exposure, documented in the README: 7-Zip takes the password as
   a `-p` command-line argument, visible to other processes of the
   same user while extraction runs. */

const SAVED_PASSWORDS_KEY: &str = "saved_passwords_wrapped";

/// Wrap arbitrary bytes for at-rest storage (DPAPI on Windows).
fn wrap_bytes(data: &[u8]) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        dpapi_protect(data)
    }
    #[cfg(not(windows))]
    {
        encrypt_with(&machine_key(), data)
    }
}

fn unwrap_bytes(wrapped: &[u8]) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        dpapi_unprotect(wrapped)
    }
    #[cfg(not(windows))]
    {
        decrypt_with(&machine_key(), wrapped)
    }
}

/// The remembered passwords, or None when none are stored / the blob
/// does not unwrap here / the DB is unavailable.
pub fn load_saved_passwords() -> Option<Vec<String>> {
    let db = db()?;
    let wrapped: Vec<u8> = db.with_read(|conn| {
        conn.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            params![SAVED_PASSWORDS_KEY],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    })?;
    // Unwrap (DPAPI) outside every lock.
    let plain = unwrap_bytes(&wrapped)?;
    let list: Vec<String> = serde_json::from_slice(&plain).ok()?;
    Some(list.into_iter().filter(|p| !p.is_empty()).take(64).collect())
}

/// Store (or, for an empty list, erase) the remembered passwords.
/// Returns false when wrapping/storage failed — the caller must not
/// fall back to plaintext anywhere.
pub fn store_saved_passwords(passwords: &[String]) -> bool {
    let Some(db) = db() else { return false };
    if passwords.is_empty() {
        return db.with_write(|conn| {
            conn.execute("DELETE FROM meta WHERE key = ?1", params![SAVED_PASSWORDS_KEY])
                .is_ok()
        });
    }
    // Wrap (DPAPI) outside every lock.
    let Ok(plain) = serde_json::to_vec(passwords) else { return false };
    let Some(wrapped) = wrap_bytes(&plain) else { return false };
    db.with_write(|conn| {
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SAVED_PASSWORDS_KEY, wrapped],
        )
        .is_ok()
    })
}

/* ---------------- master key wrapping ---------------- */

fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).ok()?;
    Some(buf)
}

/// Wrap the master key for storage in the DB. Windows: DPAPI (bound to
/// this PC + user account). Elsewhere: ChaCha20-Poly1305 under a key
/// derived from a machine identity — dev/QA only.
fn wrap_key(key: &[u8; 32]) -> Option<Vec<u8>> {
    wrap_bytes(key)
}

fn unwrap_key(wrapped: &[u8]) -> Option<[u8; 32]> {
    unwrap_bytes(wrapped)?.try_into().ok()
}

#[cfg(not(windows))]
fn machine_key() -> [u8; 32] {
    // COMIC_VIEWER_MACHINE_ID lets QA simulate "another PC".
    let id = std::env::var("COMIC_VIEWER_MACHINE_ID").unwrap_or_else(|_| {
        let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
        let user = std::env::var("USER").unwrap_or_default();
        format!("{}|{}", host.trim(), user)
    });
    let mut hasher = Sha256::new();
    hasher.update(b"comic-viewer-thumb-key-v1|");
    hasher.update(id.as_bytes());
    hasher.finalize().into()
}

#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut output,
        );
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let wrapped =
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        Some(wrapped)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut output,
        );
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let plain =
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        Some(plain)
    }
}

/* ---------------- blob crypto ---------------- */

fn encrypt_with(key: &[u8; 32], plain: &[u8]) -> Option<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce_bytes = random_bytes::<12>()?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher.encrypt(nonce, plain).ok()?;
    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Some(out)
}

fn decrypt_with(key: &[u8; 32], blob: &[u8]) -> Option<Vec<u8>> {
    if blob.len() <= 12 {
        return None;
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(&blob[..12]), &blob[12..])
        .ok()
}

/// The master key, creating and storing it (wrapped) on first use.
/// `None` when an existing wrapped key cannot be unwrapped here
/// (DB created on another PC/user, or DPAPI hiccup): encrypted
/// thumbnails then read as session cache misses and new ones are
/// not stored. Rows and the wrapped key are left untouched — the
/// same DB back on its home PC/user decrypts everything again.
fn master_key(db: &Db) -> Option<[u8; 32]> {
    if let Some(cached) = *db.key.read().unwrap_or_else(|e| e.into_inner()) {
        return cached;
    }
    let wrapped: Option<Vec<u8>> = db.with_read(|conn| {
        conn.query_row(
            "SELECT value FROM meta WHERE key = 'thumb_key_wrapped'",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    });
    // Unwrap (DPAPI) outside every lock.
    let key = match wrapped {
        Some(w) => unwrap_key(&w),
        None => create_and_store_key(db),
    };
    let mut cache = db.key.write().unwrap_or_else(|e| e.into_inner());
    // A racing thread may have cached first; its value came from
    // the same stored wrapped key (creation is writer-serialized).
    if cache.is_none() {
        *cache = Some(key);
    }
    (*cache).flatten()
}

fn create_and_store_key(db: &Db) -> Option<[u8; 32]> {
    // Generate + wrap outside the writer lock, then insert only
    // if still absent: a racing creator's key wins and is the one
    // returned, so no thumbnail is ever encrypted under a key
    // that was not stored.
    let candidate = random_bytes::<32>()?;
    let wrapped_candidate = wrap_key(&candidate)?;
    let stored_wrapped: Option<Vec<u8>> = db.with_write(|conn| {
        let existing: Option<Vec<u8>> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'thumb_key_wrapped'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if existing.is_some() {
            return existing;
        }
        match conn.execute(
            "INSERT INTO meta (key, value) VALUES ('thumb_key_wrapped', ?1)",
            params![wrapped_candidate],
        ) {
            Ok(_) => Some(wrapped_candidate.clone()),
            Err(_) => conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'thumb_key_wrapped'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten(),
        }
    });
    match stored_wrapped {
        Some(w) if w == wrapped_candidate => Some(candidate),
        Some(w) => unwrap_key(&w),
        None => None,
    }
}

/* ---------------- thumbnails ---------------- */

enum ThumbFetch {
    Hit(Vec<u8>),
    /// No row, or a row that cannot be read here (foreign DB /
    /// undecryptable): a session miss, the row is kept.
    Miss,
    /// Row present but its plain bytes are not a usable thumbnail
    /// (oversize, or rejected by the caller's validator). The row
    /// has already been deleted so it cannot blank a cell forever.
    Invalid,
}

fn get_thumb_internal(
    db: &Db,
    key: &str,
    valid: Option<&dyn Fn(&[u8]) -> bool>,
) -> ThumbFetch {
    if !valid_thumb_key(key) {
        return ThumbFetch::Miss;
    }
    // In-use mark for the whole fetch: prune (expire / LRU caps)
    // must not evict the row mid-read, however old its hourly
    // access stamp is. Released on every return path by Drop.
    let _in_use = db.mark_thumb_in_use(key);
    // One length-guarded query on a reader: a hostile/corrupt DB
    // must not make us allocate an unbounded blob just to
    // discover it is not a thumbnail (the CASE keeps oversize
    // data inside SQLite). Decrypt/validate run outside every
    // lock; the rare side effects (invalid-row delete, hourly
    // LRU stamp) go through the writer, guarded by the values
    // that were read so a row replaced meanwhile is never
    // clobbered.
    enum Raw {
        Miss,
        Oversize(i64),
        Row { data: Vec<u8>, encrypted: i64, accessed_at: i64 },
    }
    let raw = db.with_read(|conn| {
        let row: Option<(i64, i64, i64, Option<Vec<u8>>)> = conn
            .query_row(
                "SELECT length(data), encrypted, accessed_at,
                        CASE WHEN length(data) <= ?2 THEN data END
                 FROM thumbs WHERE key = ?1",
                params![key, (MAX_THUMB_BYTES + 64) as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .ok()
            .flatten();
        match row {
            None => Raw::Miss,
            Some((len, _, _, _)) if len < 0 || len as u64 > MAX_THUMB_BYTES + 64 => {
                Raw::Oversize(len)
            }
            Some((_, encrypted, accessed_at, Some(data))) => {
                Raw::Row { data, encrypted, accessed_at }
            }
            Some(_) => Raw::Miss,
        }
    });
    let (data, encrypted, accessed_at) = match raw {
        Raw::Miss => return ThumbFetch::Miss,
        Raw::Oversize(len) => {
            db.with_write(|conn| {
                let _ = conn.execute(
                    "DELETE FROM thumbs WHERE key = ?1 AND length(data) = ?2",
                    params![key, len],
                );
            });
            return ThumbFetch::Invalid;
        }
        Raw::Row { data, encrypted, accessed_at } => (data, encrypted, accessed_at),
    };
    let plain = if encrypted != 0 {
        let Some(master) = master_key(db) else {
            return ThumbFetch::Miss;
        };
        // Undecryptable row: session miss only, never a delete (the
        // row may be perfectly fine on its home PC/user).
        match decrypt_with(&master, &data) {
            Some(plain) => plain,
            None => return ThumbFetch::Miss,
        }
    } else {
        data.clone()
    };
    if let Some(valid) = valid {
        if !valid(&plain) {
            db.with_write(|conn| {
                let _ = conn.execute(
                    "DELETE FROM thumbs WHERE key = ?1 AND data = ?2",
                    params![key, data],
                );
            });
            return ThumbFetch::Invalid;
        }
    }
    let now = now_ms();
    if now - accessed_at > 3_600_000 {
        db.with_write(|conn| {
            let _ = conn.execute(
                "UPDATE thumbs SET accessed_at = ?1
                 WHERE key = ?2 AND accessed_at = ?3",
                params![now, key, accessed_at],
            );
        });
    }
    ThumbFetch::Hit(plain)
}

/// Fetch a thumbnail's plain bytes. Updates the LRU access stamp at
/// most once an hour per row to avoid a write transaction per cover.
pub fn get_thumb(key: &str) -> Option<Vec<u8>> {
    let db = db()?;
    match get_thumb_internal(&db, key, None) {
        ThumbFetch::Hit(bytes) => Some(bytes),
        _ => None,
    }
}

/// First usable thumbnail among `keys` in priority order. Reads
/// run on pooled reader connections, so cover lookups proceed in
/// parallel and never queue behind another cover's put. Rows
/// whose bytes fail `valid` are deleted and
/// counted so the caller can log/regenerate; undecryptable rows
/// (foreign DB) are kept and simply skipped.
/// Returns (winning key index + bytes, invalid rows deleted).
pub fn get_thumb_first_valid(
    keys: &[String],
    valid: impl Fn(&[u8]) -> bool,
) -> (Option<(usize, Vec<u8>)>, usize) {
    let Some(db) = db() else {
        return (None, 0);
    };
    let mut invalid = 0usize;
    for (index, key) in keys.iter().enumerate() {
        match get_thumb_internal(&db, key, Some(&valid)) {
            ThumbFetch::Hit(bytes) => return (Some((index, bytes)), invalid),
            ThumbFetch::Invalid => invalid += 1,
            ThumbFetch::Miss => {}
        }
    }
    (None, invalid)
}

/// Store a thumbnail (plain JPEG/PNG bytes). When encryption is on
/// but cannot be performed (foreign DB, DPAPI failure), the store is
/// skipped — never downgraded to plaintext; the caller still has the
/// bytes to display. A single thumbnail larger than the whole cap
/// (or the absolute ceiling) is refused outright instead of evicting
/// everything else and then itself. Returns whether it was stored.
pub fn put_thumb(key: &str, kind: &str, plain: &[u8]) -> bool {
    put_thumb_at(key, kind, plain, now_ms())
}

/// Like put_thumb with an explicit access stamp (legacy migration
/// keeps the original file mtime so LRU order survives).
pub fn put_thumb_at(key: &str, kind: &str, plain: &[u8], accessed_at: i64) -> bool {
    if !valid_thumb_key(key) || kind.is_empty() || kind.len() > 64 {
        return false;
    }
    let Some(db) = db() else { return false };
    // In-use for encrypt + insert + cap enforcement, so a
    // concurrent prune cannot evict the row being stored (the
    // `protect` argument below covers this call's own sweep;
    // the mark covers everyone else's).
    let _in_use = db.mark_thumb_in_use(key);
    let policy = db.policy();
    if plain.len() as u64 > MAX_THUMB_BYTES
        || (policy.applied && plain.len() as u64 > policy.policy.cap_bytes)
    {
        return false;
    }
    // Encrypt outside every lock.
    let (data, encrypted) = if policy.policy.encrypt {
        match master_key(&db).and_then(|k| encrypt_with(&k, plain)) {
            Some(ciphertext) => (ciphertext, 1),
            None => return false,
        }
    } else {
        (plain.to_vec(), 0)
    };
    let now = now_ms();
    let data_len = data.len() as i64;
    let stored = db.with_write(|conn| {
        conn.execute(
            "INSERT INTO thumbs (key, kind, data, encrypted, bytes, created_at, accessed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(key) DO UPDATE SET
                 kind = excluded.kind, data = excluded.data,
                 encrypted = excluded.encrypted, bytes = excluded.bytes,
                 accessed_at = excluded.accessed_at",
            params![key, kind, data, encrypted, data_len, now, accessed_at],
        )
        .is_ok()
    });
    if stored && policy.applied {
        enforce_caps(&db, Some(key));
    }
    stored
}

/// Chunk size for sweeps that release the writer between chunks.
const SWEEP_CHUNK: i64 = 256;

fn expire_old(db: &Db) {
    let policy = db.policy();
    if !policy.applied || policy.policy.expire_days == 0 {
        return;
    }
    // Saturating: expire_days comes from user settings and must
    // not overflow the cutoff arithmetic however large it is.
    let cutoff = now_ms().saturating_sub(
        (policy.policy.expire_days.min(36_500) as i64).saturating_mul(86_400_000),
    );
    loop {
        // Fresh protected set per chunk, held stable across
        // the delete: keys with a fetch/store in flight are
        // never expired under their user. When the set is
        // implausibly large the sweep defers.
        let Some(deleted) = db.with_prune_protection(None, |protected| {
            db.with_write(|conn| {
            let placeholders = vec!["?"; protected.len()].join(",");
            let sql = if protected.is_empty() {
                "DELETE FROM thumbs WHERE key IN (
                     SELECT key FROM thumbs WHERE accessed_at < ? LIMIT ?)"
                    .to_string()
            } else {
                format!(
                    "DELETE FROM thumbs WHERE key IN (
                         SELECT key FROM thumbs
                         WHERE accessed_at < ? AND key NOT IN ({placeholders})
                         LIMIT ?)"
                )
            };
            let mut values: Vec<rusqlite::types::Value> =
                vec![rusqlite::types::Value::Integer(cutoff)];
            values.extend(
                protected.iter().cloned().map(rusqlite::types::Value::Text),
            );
            values.push(rusqlite::types::Value::Integer(SWEEP_CHUNK));
            conn.execute(&sql, params_from_iter(values)).unwrap_or(0)
            })
        }) else {
            return;
        };
        if (deleted as i64) < SWEEP_CHUNK {
            return;
        }
        std::thread::yield_now();
    }
}

/// LRU eviction: oldest-accessed first until both caps hold. The row
/// just inserted (`protect`) is never evicted by its own insert.
/// Works in chunks, releasing the writer between them and
/// re-reading the caps each round (policy may change mid-sweep,
/// and other writers proceed between chunks).
fn enforce_caps(db: &Db, protect: Option<&str>) {
    loop {
        let policy = db.policy();
        if !policy.applied {
            return;
        }
        // In-use keys (plus the just-inserted `protect`) are
        // excluded from victim selection entirely, so the sweep
        // walks past them to older idle rows instead of deleting
        // a cover mid-fetch or stalling on the first chunk.
        let Some(deleted) = db.with_prune_protection(protect, |protected| {
            db.with_write(|conn| {
            let (count, bytes): (i64, i64) = match conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(bytes), 0) FROM thumbs",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ) {
                Ok(v) => v,
                Err(_) => return 0,
            };
            let mut count = count.max(0) as u64;
            let mut bytes = bytes.max(0) as u64;
            if count <= policy.policy.cap_count && bytes <= policy.policy.cap_bytes {
                return 0;
            }
            let victims: Vec<(String, i64)> = {
                let placeholders = vec!["?"; protected.len()].join(",");
                let sql = if protected.is_empty() {
                    "SELECT key, bytes FROM thumbs
                     ORDER BY accessed_at ASC LIMIT ?"
                        .to_string()
                } else {
                    format!(
                        "SELECT key, bytes FROM thumbs
                         WHERE key NOT IN ({placeholders})
                         ORDER BY accessed_at ASC LIMIT ?"
                    )
                };
                let mut stmt = match conn.prepare(&sql) {
                    Ok(s) => s,
                    Err(_) => return 0,
                };
                let mut values: Vec<rusqlite::types::Value> = protected
                    .iter()
                    .cloned()
                    .map(rusqlite::types::Value::Text)
                    .collect();
                values.push(rusqlite::types::Value::Integer(SWEEP_CHUNK));
                let mapped = stmt.query_map(params_from_iter(values), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                });
                match mapped {
                    Ok(iter) => iter.flatten().collect(),
                    Err(_) => return 0,
                }
            };
            let mut deleted = 0usize;
            for (key, size) in victims {
                if count <= policy.policy.cap_count
                    && bytes <= policy.policy.cap_bytes
                {
                    break;
                }
                if conn
                    .execute("DELETE FROM thumbs WHERE key = ?1", params![key])
                    .is_ok()
                {
                    deleted += 1;
                    count = count.saturating_sub(1);
                    bytes = bytes.saturating_sub(size.max(0) as u64);
                }
            }
            deleted
            })
        }) else {
            return; // implausibly many in flight: defer the sweep
        };
        if deleted == 0 {
            return;
        }
        std::thread::yield_now();
    }
}

/// Delete thumbnail rows (superseded cover resolution keys, or
/// every cover key of a deleted batch). Explicit deletes ignore
/// the in-use prune protection: the caller owns the decision.
/// One write transaction for the whole batch.
pub fn delete_thumbs(keys: &[String]) {
    let keys: Vec<String> = keys
        .iter()
        .filter(|key| valid_thumb_key(key))
        .cloned()
        .collect();
    if keys.is_empty() {
        return;
    }
    if let Some(db) = db() {
        db.with_write(|conn| delete_keys_conn(conn, "thumbs", &keys));
    }
}

pub fn delete_thumb(key: &str) {
    delete_thumbs(&[key.to_string()]);
}

/// Move thumbnail rows to new keys (items renamed). An existing
/// row at a new key wins and the old row is dropped, unless the
/// destination is itself moving in this batch (swap). One write
/// transaction for every key of every renamed item, instead of
/// two writer round-trips per key.
pub fn rename_thumbs(pairs: &[(String, String)]) {
    let moves: Vec<(String, String)> = pairs
        .iter()
        .filter(|(old, new)| valid_thumb_key(old) && valid_thumb_key(new))
        .cloned()
        .collect();
    if moves.is_empty() {
        return;
    }
    if let Some(db) = db() {
        db.with_write(|conn| apply_key_renames_conn(conn, "thumbs", moves, None));
    }
}

pub fn rename_thumb(old_key: &str, new_key: &str) {
    rename_thumbs(&[(old_key.to_string(), new_key.to_string())]);
}

/// Map one folder-state key over a batch of renames. Key shapes:
/// folder_view "path:<dir>" / "archive:<path>\0...", folder_index
/// "<dir>\0<basis>...", book_settings "<path>[\0<entry>]".
/// Exact and descendant keys move; the longest matching old path
/// wins so nested renames map by their most specific entry.
fn map_folder_key_batch(
    key: &str,
    renames: &[(String, String)],
    old_paths: &HashMap<&str, usize>,
) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for prefix in ["path:", "archive:", ""] {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        if let Some((old_path, index)) =
            longest_matching_path(rest, old_paths, &['/', '\\', '\0'])
        {
            let mapped = format!(
                "{prefix}{}{}",
                renames[index].1,
                &rest[old_path.len()..]
            );
            if best
                .as_ref()
                .map(|(len, _)| old_path.len() > *len)
                .unwrap_or(true)
            {
                best = Some((old_path.len(), mapped));
            }
        }
    }
    best.map(|(_, mapped)| mapped)
}

fn map_folder_key(key: &str, old_path: &str, new_path: &str) -> Option<String> {
    let renames = [(old_path.to_string(), new_path.to_string())];
    let old_paths: HashMap<&str, usize> = [(old_path, 0)].into_iter().collect();
    map_folder_key_batch(key, &renames, &old_paths)
}

/// Scan half of a folder-key rename batch: per table, the moves
/// plus the table's full existing key set (for destination
/// semantics in apply_key_renames_conn). Each table is scanned
/// once for the whole batch — the old per-item form rescanned
/// all three tables for every renamed item.
fn folder_key_rename_plan(
    conn: &Connection,
    renames: &[(String, String)],
) -> Vec<(&'static str, Vec<(String, String)>, HashSet<String>)> {
    let old_paths: HashMap<&str, usize> = renames
        .iter()
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .map(|(index, (old, _))| (old.as_str(), index))
        .collect();
    if old_paths.is_empty() {
        return Vec::new();
    }
    let mut plan = Vec::new();
    for table in ["folder_view", "folder_index", "book_settings"] {
        let keys: Vec<String> = {
            let Ok(mut stmt) = conn.prepare(&format!("SELECT key FROM {table}"))
            else {
                continue;
            };
            let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0))
            else {
                continue;
            };
            rows.flatten().collect()
        };
        let existing: HashSet<String> = keys.iter().cloned().collect();
        let moves: Vec<(String, String)> = keys
            .into_iter()
            .filter_map(|key| {
                map_folder_key_batch(&key, renames, &old_paths)
                    .map(|new_key| (key, new_key))
            })
            .collect();
        if !moves.is_empty() {
            plan.push((table, moves, existing));
        }
    }
    plan
}

fn rename_folder_keys_batch_conn(conn: &Connection, renames: &[(String, String)]) {
    for (table, moves, existing) in folder_key_rename_plan(conn, renames) {
        apply_key_renames_conn(conn, table, moves, Some(&existing));
    }
}

fn rename_folder_keys_conn(conn: &Connection, old_path: &str, new_path: &str) {
    rename_folder_keys_batch_conn(
        conn,
        &[(old_path.to_string(), new_path.to_string())],
    );
}

/// Carry per-folder view/index state over a batch of renames:
/// one scan per table on a reader, moves applied per table in
/// one write transaction each.
pub fn rename_folder_keys_batch(renames: &[(String, String)]) {
    if renames.iter().all(|(old, new)| old == new) {
        return;
    }
    let Some(db) = db() else { return };
    let plan = db.with_read(|conn| folder_key_rename_plan(conn, renames));
    for (table, moves, existing) in plan {
        db.with_write(|conn| {
            apply_key_renames_conn(conn, table, moves, Some(&existing))
        });
    }
}

pub fn rename_folder_keys(old_path: &str, new_path: &str) {
    rename_folder_keys_batch(&[(old_path.to_string(), new_path.to_string())]);
}

/// One-click wipe: delete every thumbnail and shrink the file.
pub fn clear_thumbs() -> u64 {
    let Some(db) = db() else { return 0 };
    db.with_write(|conn| {
        let removed = conn
            .execute("DELETE FROM thumbs", [])
            .map(|n| n as u64)
            .unwrap_or(0);
        let _ = conn.execute_batch("VACUUM");
        removed
    })
}

/// Exit-path wipe: DELETE only, no VACUUM. VACUUM over a ~200MB DB
/// can take seconds and the user is trying to leave; the space is
/// reclaimed by the next manual clear or reused by new thumbnails.
pub fn clear_thumbs_no_vacuum() -> u64 {
    let Some(db) = db() else { return 0 };
    db.with_write(|conn| {
        conn.execute("DELETE FROM thumbs", [])
            .map(|n| n as u64)
            .unwrap_or(0)
    })
}

/// Convert all rows to the policy's encryption state (settings
/// toggle). Rows that cannot be decrypted here are kept as-is.
///
/// Chunked with the DB lock released between chunks: the old
/// version loaded every thumbnail blob into memory at once and
/// held the global lock for the whole conversion, stalling every
/// cover/settings call behind a 200MB decrypt. A single-run guard
/// keeps overlapping toggles from racing; if the policy flips
/// mid-run the loop re-reads it per chunk and converts toward the
/// latest state instead of finishing a stale direction.
pub fn convert_encryption() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _guard = Guard;
    // 8 rows x <=4MB ceiling bounds a chunk's memory; the query
    // below also excludes oversize rows outright so a hostile
    // blob is never allocated.
    const CHUNK: i64 = 8;
    let Some(db) = db() else { return };
    // No master key here (foreign DB): leave every row exactly as
    // it is. Converting what we cannot decrypt would mean
    // deleting it.
    let Some(master) = master_key(&db) else { return };
    let mut changed_total = 0u64;
    let mut cursor = String::new();
    let mut want_seen: Option<i64> = None;
    loop {
        let want = if db.policy().policy.encrypt { 1 } else { 0 };
        if want_seen != Some(want) {
            // First chunk, or the toggle flipped mid-run: restart
            // the scan toward the current policy.
            want_seen = Some(want);
            cursor = String::new();
        }
        // Read the chunk on a reader, convert outside every lock,
        // apply on the writer guarded by the bytes that were read
        // (a row rewritten meanwhile is left for the next pass).
        let rows: Vec<(String, Vec<u8>)> = db.with_read(|conn| {
            let mut stmt = match conn.prepare(
                "SELECT key, data FROM thumbs
                 WHERE encrypted != ?1 AND key > ?2
                   AND length(data) <= ?4
                 ORDER BY key LIMIT ?3",
            ) {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
            let mapped = stmt.query_map(
                params![want, cursor, CHUNK, (MAX_THUMB_BYTES + 64) as i64],
                |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            });
            match mapped {
                Ok(iter) => iter.flatten().collect(),
                Err(_) => Vec::new(),
            }
        });
        if rows.is_empty() {
            break;
        }
        let mut converted_rows: Vec<(String, Vec<u8>, Vec<u8>)> = Vec::new();
        for (key, data) in rows {
            cursor = key.clone();
            let converted = if want == 1 {
                encrypt_with(&master, &data)
            } else {
                decrypt_with(&master, &data)
            };
            // Unconvertible rows stay in their current state
            // (session misses), never deleted; the cursor has
            // already moved past them.
            if let Some(new_data) = converted {
                converted_rows.push((key, data, new_data));
            }
        }
        if !converted_rows.is_empty() {
            changed_total += db.with_write(|conn| {
                let mut changed = 0u64;
                for (key, old_data, new_data) in &converted_rows {
                    if conn
                        .execute(
                            "UPDATE thumbs SET data = ?1, encrypted = ?2, bytes = ?3
                             WHERE key = ?4 AND encrypted != ?2 AND data = ?5",
                            params![new_data, want, new_data.len() as i64, key, old_data],
                        )
                        .map(|n| n > 0)
                        .unwrap_or(false)
                    {
                        changed += 1;
                    }
                }
                changed
            });
        }
        std::thread::yield_now();
    }
    if changed_total > 0 {
        db.with_write(|conn| {
            // Plaintext remnants of a decrypt conversion (or
            // ciphertext of an encrypt conversion) must not linger
            // in free pages. secure_delete=ON already zeroes freed
            // content; VACUUM also shrinks the file back.
            let _ = conn.execute_batch("VACUUM");
        });
        enforce_caps(&db, None);
    }
}

pub struct ThumbStats {
    pub count: u64,
    pub bytes: u64,
    pub encrypted: u64,
}

pub fn thumb_stats() -> ThumbStats {
    let Some(db) = db() else {
        return ThumbStats { count: 0, bytes: 0, encrypted: 0 };
    };
    db.with_read(|conn| {
        conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(bytes), 0),
                    COALESCE(SUM(encrypted), 0) FROM thumbs",
            [],
            |r| {
                Ok(ThumbStats {
                    count: r.get::<_, i64>(0)?.max(0) as u64,
                    bytes: r.get::<_, i64>(1)?.max(0) as u64,
                    encrypted: r.get::<_, i64>(2)?.max(0) as u64,
                })
            },
        )
        .unwrap_or(ThumbStats { count: 0, bytes: 0, encrypted: 0 })
    })
}

/// Test/QA helper: drop the in-memory connection so a fresh init()
/// reopens (simulates app restart / moving the DB).
#[cfg_attr(not(test), allow(dead_code))]
pub fn shutdown_for_test() {
    let _lifecycle = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    *state().write().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod settings_migration_tests {
    use super::*;
    use serde_json::json;

    fn defaults() -> serde_json::Value {
        json!({
            "direction": "ltr",
            "startMode": "windowed",
            "settingsVersion": SETTINGS_SCHEMA_VERSION,
            "schemaVersion": SETTINGS_SCHEMA_VERSION,
            "language": "auto",
            "libraryBasis": "title",
            "libraryOrder": "asc",
            "rememberPasswords": false,
        })
    }

    #[test]
    fn versionless_old_json_migrates_and_preserves_values() {
        // Oldest shape: no version stamp at all, fullscreen start,
        // lastFolder + plaintext passwords still present.
        let saved = json!({
            "direction": "rtl",
            "startMode": "fullscreen",
            "lastFolder": "D:/comics",
            "savedPasswords": ["pw1"],
            "rememberPasswords": true,
            "customFutureKey": 42,
        });
        let m = migrate_settings(&saved, &defaults());
        assert!(m.migrated);
        assert_eq!(m.settings["direction"], json!("rtl")); // preserved
        assert_eq!(m.settings["customFutureKey"], json!(42)); // unknown kept
        assert_eq!(m.settings["startMode"], json!("windowed")); // v2 step
        assert_eq!(m.settings["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
        assert_eq!(m.settings["settingsVersion"], json!(SETTINGS_SCHEMA_VERSION));
        assert!(m.settings.get("lastFolder").is_none());
        assert!(m.settings.get("savedPasswords").is_none());
        assert_eq!(m.legacy_passwords, Some(json!(["pw1"])));
    }

    #[test]
    fn settings_version_only_shape_gains_schema_version() {
        // Pre-schemaVersion build at v2: values untouched, only the
        // new stamp is added (and persisted once).
        let saved = json!({
            "direction": "rtl",
            "startMode": "maximized",
            "settingsVersion": 2,
        });
        let m = migrate_settings(&saved, &defaults());
        assert!(m.migrated);
        assert_eq!(m.settings["startMode"], json!("maximized"));
        assert_eq!(m.settings["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
        assert!(m.legacy_passwords.is_none());
    }

    #[test]
    fn current_schema_is_unchanged() {
        let saved = json!({
            "direction": "rtl",
            "startMode": "fullscreen",
            "settingsVersion": SETTINGS_SCHEMA_VERSION,
            "schemaVersion": SETTINGS_SCHEMA_VERSION,
            "language": "ko",
            "libraryBasis": "author",
            "libraryOrder": "desc",
        });
        let m = migrate_settings(&saved, &defaults());
        assert!(!m.migrated);
        assert_eq!(m.settings["language"], json!("ko"));
        assert_eq!(m.settings["libraryBasis"], json!("author"));
        assert_eq!(m.settings["direction"], json!("rtl"));
        assert_eq!(m.settings["startMode"], json!("fullscreen"));
        assert_eq!(m.settings["rememberPasswords"], json!(false)); // default filled
    }

    #[test]
    fn newer_schema_stamp_is_never_downgraded() {
        let saved = json!({
            "direction": "rtl",
            "schemaVersion": 99,
            "settingsVersion": 99,
            "libraryBasis": "filename",
            "libraryOrder": "asc",
            "futureKey": "x",
        });
        let m = migrate_settings(&saved, &defaults());
        assert!(!m.migrated);
        assert_eq!(m.settings["schemaVersion"], json!(99));
        assert_eq!(m.settings["futureKey"], json!("x"));
        let mut v = saved.clone();
        stamp_settings_schema(&mut v);
        assert_eq!(v["schemaVersion"], json!(99));
    }

    #[test]
    fn non_object_saved_falls_back_to_defaults() {
        let m = migrate_settings(&json!([1, 2, 3]), &defaults());
        assert_eq!(m.settings["direction"], json!("ltr"));
        assert_eq!(m.settings["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
    }

    #[test]
    fn stamp_repairs_missing_or_rolled_back_version() {
        let mut v = json!({ "direction": "rtl" });
        stamp_settings_schema(&mut v);
        assert_eq!(v["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
        assert_eq!(v["settingsVersion"], json!(SETTINGS_SCHEMA_VERSION));
        let mut v = json!({ "schemaVersion": 0, "settingsVersion": 0 });
        stamp_settings_schema(&mut v);
        assert_eq!(v["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
    }
    #[test]
    fn legacy_library_sort_maps_to_basis_and_order() {
        for (sort, basis, order) in [
            ("filename", "filename", "asc"),
            ("filenameDesc", "filename", "desc"),
            ("title", "title", "asc"),
            ("titleDesc", "title", "desc"),
            ("author", "author", "asc"),
            ("mtimeDesc", "title", "mtimeDesc"),
            ("mtimeAsc", "title", "mtimeAsc"),
            ("name", "title", "asc"),
            ("bogus-value", "title", "asc"),
        ] {
            let saved = json!({
                "schemaVersion": 2, "settingsVersion": 2,
                "librarySort": sort,
            });
            let m = migrate_settings(&saved, &defaults());
            assert_eq!(m.settings["libraryBasis"], json!(basis), "{sort}");
            assert_eq!(m.settings["libraryOrder"], json!(order), "{sort}");
            assert!(m.settings.get("librarySort").is_none(), "{sort} removed");
        }
    }

    #[test]
    fn invalid_basis_order_take_defaults() {
        let saved = json!({
            "schemaVersion": 3, "settingsVersion": 3,
            "libraryBasis": "bogus", "libraryOrder": 42,
        });
        let m = migrate_settings(&saved, &defaults());
        assert_eq!(m.settings["libraryBasis"], json!("title"));
        assert_eq!(m.settings["libraryOrder"], json!("asc"));
    }

    #[test]
    fn removed_auto_update_setting_is_dropped() {
        // v1.6.1 removed auto-update; a leftover toggle from a
        // v1.6.0 settings file must be ignored, not preserved.
        let saved = json!({
            "schemaVersion": 4, "settingsVersion": 4,
            "autoUpdateCheck": false,
            "direction": "rtl",
        });
        let m = migrate_settings(&saved, &defaults());
        assert!(m.migrated);
        assert!(m.settings.get("autoUpdateCheck").is_none());
        assert_eq!(m.settings["direction"], json!("rtl"));
        assert_eq!(m.settings["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
    }

    #[test]
    fn language_migration_corrects_invalid_values() {
        // v5 settings (no language key) gain the auto default.
        let saved = json!({
            "schemaVersion": 5, "settingsVersion": 5,
            "direction": "rtl",
        });
        let m = migrate_settings(&saved, &defaults());
        assert!(m.migrated);
        assert_eq!(m.settings["language"], json!("auto"));
        assert_eq!(m.settings["schemaVersion"], json!(SETTINGS_SCHEMA_VERSION));
        // Invalid values from any source are corrected to auto.
        for bad in [json!("fr"), json!(""), json!(42), json!(null)] {
            let saved = json!({
                "schemaVersion": 6, "settingsVersion": 6,
                "language": bad,
            });
            let m = migrate_settings(&saved, &defaults());
            assert_eq!(m.settings["language"], json!("auto"), "{bad}");
        }
        // Valid values are preserved.
        for good in ["auto", "ko", "en"] {
            let saved = json!({
                "schemaVersion": 6, "settingsVersion": 6,
                "language": good,
            });
            let m = migrate_settings(&saved, &defaults());
            assert_eq!(m.settings["language"], json!(good));
        }
    }
}

#[cfg(test)]
mod schema_takeover_tests {
    use super::*;

    fn mem() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    #[test]
    fn fresh_db_creates_all_tables() {
        let conn = mem();
        assert!(!ensure_schema(&conn).unwrap());
        for spec in TABLE_SPECS {
            assert!(table_compatible(&conn, spec), "{}", spec.name);
        }
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn old_schema_missing_folder_view_is_upgraded_in_place() {
        // v1.4.0 shape: meta/settings/thumbs only, with data.
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL);
             CREATE TABLE settings (
                 id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
             CREATE TABLE thumbs (
                 key TEXT PRIMARY KEY, kind TEXT NOT NULL,
                 data BLOB NOT NULL,
                 encrypted INTEGER NOT NULL DEFAULT 0,
                 bytes INTEGER NOT NULL, created_at INTEGER NOT NULL,
                 accessed_at INTEGER NOT NULL);
             INSERT INTO settings VALUES (1, '{\"keep\":true}');
             INSERT INTO thumbs VALUES ('k', 'cover', X'01', 0, 1, 1, 1);
             PRAGMA user_version=1;",
        )
        .unwrap();
        assert!(!ensure_schema(&conn).unwrap(), "no reset needed");
        let json: String = conn
            .query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(json, "{\"keep\":true}");
        let thumbs: i64 = conn
            .query_row("SELECT COUNT(*) FROM thumbs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(thumbs, 1, "thumbnails survive a compatible upgrade");
    }

    #[test]
    fn incompatible_thumbs_dropped_settings_kept() {
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE settings (
                 id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
             INSERT INTO settings VALUES (1, '{\"keep\":1}');
             CREATE TABLE thumbs (key TEXT PRIMARY KEY, payload TEXT);
             INSERT INTO thumbs VALUES ('k', 'x');",
        )
        .unwrap();
        assert!(ensure_schema(&conn).unwrap(), "reset happened");
        let json: String = conn
            .query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(json, "{\"keep\":1}");
        // Recreated thumbs accepts our inserts again.
        conn.execute(
            "INSERT INTO thumbs VALUES ('k','cover',X'01',0,1,1,1)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn incompatible_settings_salvages_json() {
        // Extra NOT NULL column without default breaks our inserts.
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE settings (
                 id INTEGER PRIMARY KEY, json TEXT NOT NULL,
                 extra TEXT NOT NULL);
             INSERT INTO settings VALUES (1, '{\"keep\":2}', 'x');",
        )
        .unwrap();
        assert!(ensure_schema(&conn).unwrap());
        let json: String = conn
            .query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(json, "{\"keep\":2}", "settings salvaged across reset");
        conn.execute(
            "INSERT INTO settings (id, json) VALUES (1, '{}')
             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
            [],
        )
        .unwrap();
    }

    #[test]
    fn extra_nullable_column_is_compatible() {
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE thumbs (
                 key TEXT PRIMARY KEY, kind TEXT NOT NULL,
                 data BLOB NOT NULL,
                 encrypted INTEGER NOT NULL DEFAULT 0,
                 bytes INTEGER NOT NULL, created_at INTEGER NOT NULL,
                 accessed_at INTEGER NOT NULL, future_note TEXT);
             INSERT INTO thumbs (key, kind, data, bytes, created_at, accessed_at)
             VALUES ('k', 'cover', X'01', 1, 1, 1);",
        )
        .unwrap();
        assert!(!ensure_schema(&conn).unwrap());
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM thumbs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn view_squatting_on_table_name_is_replaced() {
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE real_data (x TEXT);
             CREATE VIEW thumbs AS SELECT x AS key FROM real_data;",
        )
        .unwrap();
        assert!(ensure_schema(&conn).unwrap());
        let kind: String = conn
            .query_row(
                "SELECT type FROM sqlite_master WHERE name = 'thumbs'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kind, "table");
    }

    #[test]
    fn meta_reset_salvages_wrapped_secrets() {
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL,
                               extra TEXT NOT NULL);
             INSERT INTO meta VALUES ('thumb_key_wrapped', X'AA', 'x');
             INSERT INTO meta VALUES ('resume_slot', X'BB', 'x');",
        )
        .unwrap();
        assert!(ensure_schema(&conn).unwrap());
        let kept: Vec<u8> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'thumb_key_wrapped'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, vec![0xAA]);
        let resume: Option<Vec<u8>> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'resume_slot'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert!(resume.is_none(), "resume slot is disposable");
    }

    #[test]
    fn progress_per_book_lru_migration_rename_delete() {
        let conn = mem();
        ensure_schema(&conn).unwrap();
        let slot = |path: &str, page: i64| {
            format!(
                "{{\"item\":{{\"id\":\"{path}\",\"path\":\"{path}\",\"fileName\":\"b.zip\"}},\"page\":{page},\"pageCount\":100}}"
            )
        };
        // One row per book, newest first.
        assert!(save_progress_conn(&conn, &slot("D:/a.zip", 10), 1_000, 200));
        assert!(save_progress_conn(&conn, &slot("D:/b.zip", 3), 2_000, 200));
        assert!(save_progress_conn(&conn, &slot("D:/a.zip", 11), 3_000, 200));
        let list = list_progress_conn(&conn, 200);
        assert_eq!(list.len(), 2);
        assert!(list[0].contains("D:/a.zip") && list[0].contains("\"page\":11"));
        // LRU cap: third book at cap 2 evicts the oldest (b).
        assert!(save_progress_conn(&conn, &slot("D:/c.zip", 1), 4_000, 2));
        let list = list_progress_conn(&conn, 200);
        assert_eq!(list.len(), 2);
        assert!(!list.iter().any(|t| t.contains("D:/b.zip")));
        // Cap 0 = off: nothing saved, prune erases all.
        assert!(!save_progress_conn(&conn, &slot("D:/d.zip", 1), 5_000, 0));
        prune_progress_conn(&conn, 0);
        assert!(list_progress_conn(&conn, 200).is_empty());
        // Legacy single slot migrates (inside TTL) and is absorbed.
        let legacy = format!(
            "{{\"item\":{{\"id\":\"D:/old.zip\",\"path\":\"D:/old.zip\"}},\"page\":42,\"savedAt\":{}}}",
            10_000
        );
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('resume_slot', ?1)",
            params![legacy.as_bytes()],
        )
        .unwrap();
        migrate_legacy_resume_slot(&conn, 10_000 + 1000);
        let list = list_progress_conn(&conn, 200);
        assert_eq!(list.len(), 1);
        assert!(list[0].contains("\"page\":42"));
        let rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM meta WHERE key = 'resume_slot'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0, "single slot absorbed");
        // Expired legacy slot is erased, not migrated.
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('resume_slot', ?1)",
            params![legacy.as_bytes()],
        )
        .unwrap();
        migrate_legacy_resume_slot(&conn, 10_000 + RESUME_TTL_MS + 1);
        assert_eq!(list_progress_conn(&conn, 200).len(), 1);
        // Rename carries the row; delete removes it (and children).
        rename_progress_conn(&conn, "D:/old.zip", "D:/new.zip", "new.zip");
        let list = list_progress_conn(&conn, 200);
        assert!(list[0].contains("D:/new.zip"), "{}", list[0]);
        assert!(save_progress_conn(
            &conn,
            &slot("D:/new.zip/inner.zip", 5),
            20_000,
            200
        ));
        delete_progress_for_path_conn(&conn, "D:/new.zip");
        assert!(list_progress_conn(&conn, 200).is_empty());
        // Invalid shapes refused.
        assert!(!save_progress_conn(&conn, "not json", 0, 200));
        assert!(!save_progress_conn(&conn, "{\"page\":1}", 0, 200));
    }

    #[test]
    fn folder_view_roundtrip_validation_and_prune() {
        let conn = mem();
        ensure_schema(&conn).unwrap();
        assert!(save_folder_view_conn(&conn, "path:D:/a", "author", "desc", 1));
        assert_eq!(
            get_folder_view_conn(&conn, "path:D:/a"),
            Some(("author".to_string(), "desc".to_string()))
        );
        assert!(!save_folder_view_conn(&conn, "path:D:/b", "bogus", "asc", 2));
        assert!(!save_folder_view_conn(&conn, "path:D:/b", "title", "bogus", 2));
        assert!(get_folder_view_conn(&conn, "path:D:/missing").is_none());
        // Cap: oldest pruned beyond MAX_FOLDER_VIEWS.
        for i in 0..(MAX_FOLDER_VIEWS + 5) {
            save_folder_view_conn(
                &conn,
                &format!("path:D:/f{i}"),
                "title",
                "asc",
                100 + i,
            );
        }
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM folder_view", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, MAX_FOLDER_VIEWS);
        assert!(get_folder_view_conn(&conn, "path:D:/a").is_none(), "oldest pruned");
    }

    #[test]
    fn book_settings_roundtrip_validation() {
        let conn = mem();
        ensure_schema(&conn).unwrap();
        let data = serde_json::json!({
            "mode": "webtoon", "encoding": "cp949",
            "coverAlone": false, "trimMargins": true, "trimStrength": 40,
            "brightness": 120, "grayscale": true,
            "bogus": 1, "contrast": 9999,
        });
        assert!(save_book_settings_conn(&conn, "D:/a/book.zip", &data, 1));
        let got = get_book_settings_conn(&conn, "D:/a/book.zip").unwrap();
        assert_eq!(got["mode"], "webtoon");
        assert_eq!(got["encoding"], "cp949");
        assert_eq!(got["coverAlone"], false);
        assert_eq!(got["brightness"], 120.0);
        assert_eq!(got["contrast"], 200.0, "clamped to range");
        assert!(got.get("bogus").is_none(), "unknown field dropped");
        // Invalid enum values are dropped, not stored.
        assert!(save_book_settings_conn(&conn, "D:/a/x.zip",
            &serde_json::json!({"mode": "bogus", "encoding": "nope"}), 2));
        assert!(get_book_settings_conn(&conn, "D:/a/x.zip").is_none());
        // Clearing all fields (empty object / encoding auto) removes
        // the row: the book returns to global defaults.
        assert!(save_book_settings_conn(&conn, "D:/a/book.zip",
            &serde_json::json!({}), 3));
        assert!(get_book_settings_conn(&conn, "D:/a/book.zip").is_none());
        assert!(get_book_settings_conn(&conn, "D:/a/missing.zip").is_none());
    }

    #[test]
    fn book_settings_legacy_tables_migrate() {
        let conn = mem();
        conn.execute_batch(
            "CREATE TABLE book_mode (key TEXT PRIMARY KEY,
                 mode TEXT NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE book_encoding (key TEXT PRIMARY KEY,
                 encoding TEXT NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO book_mode VALUES ('D:/a/book.zip', 'webtoon', 5);
             INSERT INTO book_encoding VALUES ('D:/a/book.zip', 'sjis', 6);
             INSERT INTO book_encoding VALUES ('D:/a/other.zip', 'cp949', 7);",
        ).unwrap();
        ensure_schema(&conn).unwrap();
        let got = get_book_settings_conn(&conn, "D:/a/book.zip").unwrap();
        assert_eq!(got["mode"], "webtoon");
        assert_eq!(got["encoding"], "sjis");
        assert_eq!(get_book_settings_conn(&conn, "D:/a/other.zip")
            .unwrap()["encoding"], "cp949");
        for table in ["book_mode", "book_encoding"] {
            let n: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1",
                params![table], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "legacy table dropped");
        }
    }

    #[test]
    fn book_settings_rename_and_delete_follow_path() {
        let conn = mem();
        ensure_schema(&conn).unwrap();
        assert!(save_book_settings_conn(&conn, "D:/a/book.zip\0ch1",
            &serde_json::json!({"mode": "book", "brightness": 130}), 1));
        assert!(save_book_settings_conn(&conn, "D:/a/book.zip2",
            &serde_json::json!({"mode": "webtoon"}), 2));
        rename_folder_keys_conn(&conn, "D:/a/book.zip", "D:/a/renamed.zip");
        let moved = get_book_settings_conn(&conn, "D:/a/renamed.zip\0ch1")
            .expect("overrides follow rename, nested key included");
        assert_eq!(moved["brightness"], 130.0);
        assert!(get_book_settings_conn(&conn, "D:/a/book.zip\0ch1").is_none());
        assert!(get_book_settings_conn(&conn, "D:/a/book.zip2").is_some(),
            "sibling prefix must not move");
    }
}

#[cfg(test)]
mod folder_index_tests {
    use super::*;

    #[test]
    fn folder_index_roundtrip_and_validation_miss_deletes() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        let sections = "[[\"#\",0],[\"ㄱ\",2],[\"A\",9]]";
        assert!(save_folder_index_conn(
            &conn, "D:/lib", "title", "asc", true, 111, 42, 12, sections, 1));
        let hit = get_folder_index_conn(&conn, "D:/lib", "title", "asc", true, 111, 42)
            .expect("validated hit");
        assert_eq!(hit.total, 12);
        assert_eq!(hit.sections_json, sections);
        // Different basis/order/parse-tags are different maps.
        assert!(get_folder_index_conn(&conn, "D:/lib", "author", "asc", true, 111, 42).is_none());
        assert!(get_folder_index_conn(&conn, "D:/lib", "title", "desc", true, 111, 42).is_none());
        assert!(get_folder_index_conn(&conn, "D:/lib", "title", "asc", false, 111, 42).is_none());
        // Folder changed (mtime or count): miss + row deleted, so a
        // later probe with the old fingerprint cannot revive it.
        assert!(get_folder_index_conn(&conn, "D:/lib", "title", "asc", true, 222, 42).is_none());
        assert!(get_folder_index_conn(&conn, "D:/lib", "title", "asc", true, 111, 42).is_none(),
            "stale row deleted on validation miss");
        // Invalid inputs refused.
        assert!(!save_folder_index_conn(
            &conn, "D:/lib", "bogus", "asc", true, 1, 1, 1, "[]", 2));
        assert!(!save_folder_index_conn(
            &conn, "D:/lib", "title", "mtimeDesc", true, 1, 1, 1, "[]", 2));
        assert!(!save_folder_index_conn(
            &conn, "D:/lib", "title", "asc", true, 1, 1, 1, "not json", 2));
    }
}

#[cfg(test)]
mod batch_and_prune_tests {
    use super::*;

    fn mem() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        conn
    }

    fn slot(path: &str, page: i64) -> String {
        format!(
            "{{\"item\":{{\"id\":\"{path}\",\"path\":\"{path}\",\"fileName\":\"b.zip\"}},\"page\":{page},\"pageCount\":100}}"
        )
    }

    #[test]
    fn batch_delete_progress_and_book_settings_one_scan() {
        let conn = mem();
        for (path, page) in [
            ("D:/lib/a.zip", 1),
            ("D:/lib/a.zip/inner.zip", 2),
            ("D:/lib/b.zip", 3),
            ("D:/lib/b.zip2", 4),
            ("D:/other/c.zip", 5),
        ] {
            assert!(save_progress_conn(&conn, &slot(path, page), 1_000 + page, 200));
        }
        delete_progress_for_paths_conn(
            &conn,
            &["D:/lib/a.zip".to_string(), "D:/lib/b.zip".to_string()],
        );
        let mut left: Vec<String> = progress_key_paths(&conn)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        left.sort();
        assert_eq!(left, vec!["D:/lib/b.zip2", "D:/other/c.zip"]);

        for key in ["D:/lib/a.zip", "D:/lib/a.zip\0ch1", "D:/lib/b.zip2"] {
            assert!(save_book_settings_conn(
                &conn,
                key,
                &serde_json::json!({"mode": "book"}),
                1,
            ));
        }
        delete_book_settings_for_paths_conn(&conn, &["D:/lib/a.zip".to_string()]);
        assert!(get_book_settings_conn(&conn, "D:/lib/a.zip").is_none());
        assert!(get_book_settings_conn(&conn, "D:/lib/a.zip\0ch1").is_none());
        assert!(get_book_settings_conn(&conn, "D:/lib/b.zip2").is_some());
    }

    #[test]
    fn batch_rename_progress_swap_keeps_both_rows() {
        let conn = mem();
        assert!(save_progress_conn(&conn, &slot("D:/a.zip", 10), 1_000, 200));
        assert!(save_progress_conn(&conn, &slot("D:/b.zip", 20), 2_000, 200));
        // Swap: each destination is the other's source. The old
        // sequential form dropped one row.
        rename_progress_batch_conn(
            &conn,
            &[
                ("D:/a.zip".to_string(), "D:/b.zip".to_string(), "b.zip".to_string()),
                ("D:/b.zip".to_string(), "D:/a.zip".to_string(), "a.zip".to_string()),
            ],
        );
        let list = list_progress_conn(&conn, 200);
        assert_eq!(list.len(), 2, "{list:?}");
        assert!(list.iter().any(|t| t.contains("D:/a.zip") && t.contains("\"page\":20")));
        assert!(list.iter().any(|t| t.contains("D:/b.zip") && t.contains("\"page\":10")));
    }

    #[test]
    fn batch_rename_folder_keys_swap_and_existing_wins() {
        let conn = mem();
        assert!(save_folder_view_conn(&conn, "path:D:/a", "author", "desc", 1));
        assert!(save_folder_view_conn(&conn, "path:D:/b", "title", "asc", 2));
        rename_folder_keys_batch_conn(
            &conn,
            &[
                ("D:/a".to_string(), "D:/b".to_string()),
                ("D:/b".to_string(), "D:/a".to_string()),
            ],
        );
        assert_eq!(
            get_folder_view_conn(&conn, "path:D:/a"),
            Some(("title".to_string(), "asc".to_string()))
        );
        assert_eq!(
            get_folder_view_conn(&conn, "path:D:/b"),
            Some(("author".to_string(), "desc".to_string()))
        );
        // Destination exists and is not moving: it wins, source drops.
        rename_folder_keys_batch_conn(
            &conn,
            &[("D:/a".to_string(), "D:/b".to_string())],
        );
        assert!(get_folder_view_conn(&conn, "path:D:/a").is_none());
        assert_eq!(
            get_folder_view_conn(&conn, "path:D:/b"),
            Some(("author".to_string(), "desc".to_string()))
        );
        // map_folder_key single form still maps descendants only.
        assert_eq!(
            map_folder_key("path:D:/a/sub", "D:/a", "D:/x"),
            Some("path:D:/x/sub".to_string())
        );
        assert_eq!(map_folder_key("path:D:/a2", "D:/a", "D:/x"), None);
    }

    #[test]
    fn prune_skips_in_use_thumb_keys() {
        // File-backed Db so enforce_caps/expire_old run for real.
        let dir = std::env::temp_dir().join(format!(
            "viewshelf-db-prune-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("viewshelf.db");
        let (conn, _) = open_checked(&path).unwrap();
        let db = Arc::new(Db {
            writer: Mutex::new(conn),
            readers: ReaderPool::new(&path),
            policy: RwLock::new(PolicyState {
                policy: ThumbPolicy {
                    cap_bytes: 10,
                    cap_count: 1,
                    expire_days: 1,
                    encrypt: false,
                },
                applied: true,
            }),
            key: RwLock::new(None),
            thumb_in_use: Mutex::new(HashMap::new()),
        });
        let old = now_ms() - 10 * 86_400_000;
        db.with_write(|conn| {
            for (key, accessed) in [("cover:inuse", old), ("cover:idle", old + 1)] {
                conn.execute(
                    "INSERT INTO thumbs (key, kind, data, encrypted, bytes, created_at, accessed_at)
                     VALUES (?1, 'cover', X'0102030405', 0, 5, 1, ?2)",
                    params![key, accessed],
                )
                .unwrap();
            }
        });
        let count_key = |db: &Db, key: &str| -> i64 {
            db.with_read(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM thumbs WHERE key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .unwrap()
            })
        };
        {
            // Held in use: both prunes must skip it, evicting the
            // idle row instead (cap_count=1, both expired).
            let _guard = db.mark_thumb_in_use("cover:inuse");
            let _guard2 = db.mark_thumb_in_use("cover:inuse");
            expire_old(&db);
            assert_eq!(count_key(&db, "cover:inuse"), 1, "expire skips in-use");
            assert_eq!(count_key(&db, "cover:idle"), 0, "idle expired");
            // Re-add an idle row newer than the in-use one; cap
            // enforcement evicts idle first despite LRU order.
            db.with_write(|conn| {
                conn.execute(
                    "INSERT INTO thumbs (key, kind, data, encrypted, bytes, created_at, accessed_at)
                     VALUES ('cover:idle2', 'cover', X'0102030405', 0, 5, 1, ?1)",
                    params![now_ms()],
                )
                .unwrap();
            });
            enforce_caps(&db, None);
            assert_eq!(count_key(&db, "cover:inuse"), 1, "caps skip in-use");
            assert_eq!(count_key(&db, "cover:idle2"), 0, "idle evicted for cap");
        }
        // Guard dropped (refcount back to zero): prune may take it.
        expire_old(&db);
        assert_eq!(count_key(&db, "cover:inuse"), 0, "released key expires");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;

    fn temp_db(name: &str) -> (Arc<Db>, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "viewshelf-db-concurrency-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("viewshelf.db");
        let (conn, _) = open_checked(&path).unwrap();
        let db = Arc::new(Db {
            writer: Mutex::new(conn),
            readers: ReaderPool::new(&path),
            policy: RwLock::new(PolicyState {
                policy: ThumbPolicy::default(),
                applied: true,
            }),
            key: RwLock::new(None),
            thumb_in_use: Mutex::new(HashMap::new()),
        });
        (db, dir)
    }

    fn insert_thumb(db: &Db, key: &str, data: &[u8]) {
        db.with_write(|conn| {
            conn.execute(
                "INSERT INTO thumbs (key, kind, data, encrypted, bytes, created_at, accessed_at)
                 VALUES (?1, 'cover', ?2, 0, ?3, 1, 1)
                 ON CONFLICT(key) DO UPDATE SET data = excluded.data",
                params![key, data, data.len() as i64],
            )
            .unwrap();
        });
    }

    #[test]
    fn readers_proceed_while_writer_is_held() {
        let (db, dir) = temp_db("reader-vs-writer");
        insert_thumb(&db, "cover:a", b"jpeg-bytes");
        // Warm one reader connection.
        assert!(matches!(
            get_thumb_internal(&db, "cover:a", None),
            ThumbFetch::Hit(_)
        ));
        // Hold the writer for 400ms (a long sweep/VACUUM stand-in):
        // reads must not queue behind it.
        let writer_db = db.clone();
        let holder = std::thread::spawn(move || {
            let _guard = writer_db.writer.lock().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(400));
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let started = std::time::Instant::now();
        for _ in 0..8 {
            assert!(matches!(
                get_thumb_internal(&db, "cover:a", None),
                ThumbFetch::Hit(_)
            ));
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(250),
            "reads blocked behind writer: {elapsed:?}"
        );
        holder.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_reads_and_writes_stay_consistent() {
        let (db, dir) = temp_db("mixed");
        for i in 0..16 {
            insert_thumb(&db, &format!("cover:{i}"), &[i as u8; 64]);
        }
        let mut handles = Vec::new();
        for t in 0..8 {
            let db = db.clone();
            handles.push(std::thread::spawn(move || {
                for round in 0..40 {
                    let i = (t + round) % 16;
                    match get_thumb_internal(&db, &format!("cover:{i}"), None) {
                        ThumbFetch::Hit(bytes) => {
                            assert_eq!(bytes.len(), 64);
                        }
                        _ => panic!("thumb {i} must hit"),
                    }
                    if round % 7 == 0 {
                        insert_thumb(&db, &format!("cover:{i}"), &[i as u8; 64]);
                    }
                    // Policy/key snapshots never block readers.
                    let _ = db.policy();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        // VACUUM still works with idle reader connections open.
        let removed = db.with_write(|conn| {
            let n = conn.execute("DELETE FROM thumbs", []).unwrap();
            conn.execute_batch("VACUUM").unwrap();
            n
        });
        assert_eq!(removed, 16);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn master_key_creation_races_to_one_key() {
        let (db, dir) = temp_db("key-race");
        let mut handles = Vec::new();
        for _ in 0..8 {
            let db = db.clone();
            handles.push(std::thread::spawn(move || master_key(&db)));
        }
        let keys: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(keys.iter().all(|k| k.is_some() && *k == keys[0]),
            "all racers agree on the stored key");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Move photo marks with renamed photos (swap-safe via temp keys).
pub fn rename_photo_marks_batch(renames: &[(String, String)]) {
    let renames: Vec<_> = renames.iter().filter(|(o, n)| o != n).collect();
    if renames.is_empty() {
        return;
    }
    let Some(db) = db() else { return };
    db.with_write(|conn| {
        for (i, (old, _)) in renames.iter().enumerate() {
            let _ = conn.execute(
                "UPDATE photo_marks SET path = ?1 WHERE path = ?2",
                rusqlite::params![format!("\u{1}rename-{i}"), old],
            );
        }
        for (i, (_, new)) in renames.iter().enumerate() {
            let _ = conn.execute(
                "UPDATE OR REPLACE photo_marks SET path = ?1 WHERE path = ?2",
                rusqlite::params![new, format!("\u{1}rename-{i}")],
            );
        }
    });
}
