//! Optional format plugins (v2.8.0): RAW full develop + PDF render
//! as separate DLLs in a `plugins/` folder next to the exe, so the
//! main binary stays ~7MB. Narrow C ABI, versioned:
//!
//!   u32  viewshelf_plugin_api_version()          -> 1
//!   cstr viewshelf_plugin_kind()                 -> "raw" | "pdf"
//!   i32  viewshelf_plugin_page_count(path,len)   -> pages or -1
//!   i32  viewshelf_plugin_render(path,len,page, **out, *out_len)
//!        -> 0 ok (JPEG bytes in *out), else error code
//!   void viewshelf_plugin_free(ptr, len)
//!
//! Trust rules:
//! - Only `plugins/viewshelf-{raw,pdf}.dll` next to the exe (or the
//!   config dir fallback) is ever loaded; no PATH search, and the
//!   loader uses LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
//!   LOAD_LIBRARY_SEARCH_SYSTEM32 so a planted sibling DLL cannot
//!   hijack the plugin's own dependencies.
//! - A `.sha256` sidecar next to the DLL, when present, must match
//!   or the plugin is refused. Downloads always verify against
//!   the release manifest hash before placement.
//! - Network happens ONLY inside download_plugin(), which the UI
//!   calls from an explicit user click. Fixed HTTPS URLs under the
//!   official repo's latest release; a native HTTPS client
//!   (ureq+native-tls, no subprocess, no console window) does the
//!   transfer with size/time caps; the zip is unpacked
//!   with the embedded 7-Zip into a staging dir, the DLL hash is
//!   verified against viewshelf-plugins.json from the same
//!   release, then moved into plugins/ and loaded immediately
//!   (no restart).
//!
//! Privacy: logs carry plugin kind + result code only.

use super::*;
use serde::Serialize;
use std::sync::Mutex;

pub const PLUGIN_API_VERSION: u32 = 1;
pub const PLUGIN_KINDS: &[&str] = &["raw", "pdf"];

const RELEASE_BASE: &str =
    "https://github.com/perhapsspy/ViewShelf/releases/latest/download";
const MANIFEST_NAME: &str = "viewshelf-plugins.json";
const MAX_PLUGIN_ZIP_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RENDER_BYTES: usize = 64 * 1024 * 1024;

static PLUGINS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Called once at startup with the config dir (exe folder when
/// writable). plugins/ lives under it.
pub fn set_plugins_base(dir: &Path) {
    let _ = PLUGINS_DIR.set(dir.join("plugins"));
}

pub fn plugins_dir() -> PathBuf {
    PLUGINS_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("plugins"))
}

pub fn plugin_dll_name(kind: &str) -> String {
    format!("viewshelf-{kind}.dll")
}

pub fn plugin_zip_name(kind: &str) -> String {
    format!("viewshelf-plugin-{kind}.zip")
}

/// Sibling DLL a plugin loads from its own folder (v2.9.0):
/// RAW develop is LibRaw, PDF render is pdfium. Both ship inside
/// the plugin zip and must be extracted/placed with the plugin.
pub fn plugin_dependency_name(kind: &str) -> Option<&'static str> {
    match kind {
        "raw" => Some("libraw.dll"),
        "pdf" => Some("pdfium.dll"),
        _ => None,
    }
}

/// Manual placement (v2.8.5): users copy the test-set/release
/// `plugins` folder next to the exe as-is, which may contain the
/// plugin ZIPs rather than loose DLLs, or keep the cargo output
/// name (viewshelf_raw.dll) inside plugins/. A ZIP found in a
/// plugins folder is unpacked in place (hash sidecar inside
/// verified when present) at first actual use, not at startup
/// or on a status query.
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()
        .and_then(|e| e.parent().map(|d| d.to_path_buf()))
}

fn plugin_search_dirs() -> Vec<PathBuf> {
    // v2.8.5: only the two plugins/ folders (next to the exe and
    // in the config dir). The exe folder itself, its parent and
    // the AppData root are no longer searched: a DLL dropped in a
    // broadly-writable ancestor must not become code we load.
    let mut dirs = vec![plugins_dir()];
    if let Some(exe) = exe_dir() {
        dirs.push(exe.join("plugins"));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

fn plugin_dll_names(kind: &str) -> [String; 2] {
    [format!("viewshelf-{kind}.dll"), format!("viewshelf_{kind}.dll")]
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(fs_path(dir)) {
        for entry in entries.flatten().take(64) {
            let path = entry.path();
            if path.is_dir() { out.push(path); }
        }
    }
    out
}

fn find_plugin_dll(kind: &str) -> Option<PathBuf> {
    let names = plugin_dll_names(kind);
    for dir in plugin_search_dirs() {
        for name in &names {
            let cand = dir.join(name);
            if cand.is_file() { return Some(cand); }
        }
    }
    // One level down inside any plugins folder
    // (plugins/viewshelf-plugin-raw/viewshelf-raw.dll).
    for dir in plugin_search_dirs() {
        if dir.file_name().map(|n| n != "plugins").unwrap_or(true) {
            continue;
        }
        for sub in subdirs(&dir) {
            for name in &names {
                let cand = sub.join(name);
                if cand.is_file() { return Some(cand); }
            }
        }
    }
    None
}

fn find_plugin_zip(kind: &str) -> Option<PathBuf> {
    let zip_name = plugin_zip_name(kind);
    for dir in plugin_search_dirs() {
        let cand = dir.join(&zip_name);
        if cand.is_file() { return Some(cand); }
        if dir.file_name().map(|n| n == "plugins").unwrap_or(false) {
            for sub in subdirs(&dir) {
                let cand = sub.join(&zip_name);
                if cand.is_file() { return Some(cand); }
            }
        }
    }
    None
}

/// Unpack a locally placed plugin ZIP into plugins/ and return
/// the DLL path. Same contained extraction + sidecar hash check
/// as the in-app download.
fn install_plugin_from_local_zip(kind: &str) -> Option<PathBuf> {
    let zip_path = find_plugin_zip(kind)?;
    let dir = plugins_dir();
    fs::create_dir_all(&dir).ok()?;
    let staging = dir.join(format!(".install-{kind}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).ok()?;
    let result = (|| {
        let contents = list_contents(&zip_path, &|| false).ok()?;
        let dll_name = plugin_dll_name(kind);
        let wanted: Vec<String> = contents.entries.iter()
            .map(|e| e.name.clone())
            .filter(|name| {
                let base = entry_norm(name);
                let base = base.rsplit('/').next().unwrap_or(&base);
                base == dll_name
                    || Some(base) == plugin_dependency_name(kind)
                    || base.ends_with(".sha256")
            })
            .collect();
        if !wanted.iter().any(|n| entry_norm(n).ends_with(&dll_name)) {
            return None;
        }
        extract_entries(&zip_path, &staging, &wanted, Some(&contents),
                        &|_| {}, &|| false, true).ok()?;
        let dll_src = find_file_named(&staging, &dll_name, 3)?;
        if let Some(expected) = sidecar_hash(&dll_src) {
            if sha256_file_hex(&dll_src).as_deref() != Some(expected.as_str()) {
                emit_log(&format!("plugin refused kind={kind} reason=hash"));
                return None;
            }
        }
        for name in &wanted {
            let base = entry_norm(name);
            let base = base.rsplit('/').next().unwrap_or(&base).to_string();
            let Some(src) = find_file_named(&staging, &base, 3) else {
                continue;
            };
            let dest = dir.join(&base);
            let tmp = dir.join(format!(".{base}.tmp-{}", std::process::id()));
            fs::copy(fs_path(&src), fs_path(&tmp)).ok()?;
            let _ = fs::remove_file(fs_path(&dest));
            fs::rename(fs_path(&tmp), fs_path(&dest)).ok()?;
        }
        let dll = dir.join(&dll_name);
        dll.is_file().then_some(dll)
    })();
    let _ = fs::remove_dir_all(&staging);
    if result.is_some() {
        emit_log(&format!("plugin installed from local zip kind={kind}"));
    }
    result
}

fn ensure_plugin_dll(kind: &str) -> Option<PathBuf> {
    find_plugin_dll(kind).or_else(|| install_plugin_from_local_zip(kind))
}

static LOAD_DETAIL: Mutex<Option<std::collections::HashMap<String, String>>> =
    Mutex::new(None);

fn set_load_detail(kind: &str, detail: Option<String>) {
    let mut guard = LOAD_DETAIL.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(Default::default);
    match detail {
        Some(d) => { map.insert(kind.to_string(), d); }
        None => { map.remove(kind); }
    }
}

fn load_detail(kind: &str) -> Option<String> {
    LOAD_DETAIL.lock().unwrap_or_else(|e| e.into_inner())
        .as_ref().and_then(|m| m.get(kind).cloned())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStatus {
    pub kind: String,
    /// "missing" | "installed" | "hash_mismatch" | "load_failed" | "api_mismatch"
    pub state: String,
    pub sha256: Option<String>,
    pub api_version: Option<u32>,
    /// Machine-readable reason detail, e.g. "missing_dependency"
    /// when the plugin's sibling DLL (libraw/pdfium) is absent.
    pub detail: Option<String>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha256_file_hex(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(fs_path(path)).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Expected hash from a `.sha256` sidecar ("<hex>  <name>" or bare
/// hex), when present and well-formed.
fn sidecar_hash(dll: &Path) -> Option<String> {
    let sidecar = dll.with_extension("dll.sha256");
    let text = read_file_limited(&sidecar, 4096)?;
    let text = String::from_utf8_lossy(&text);
    let token = text.split_whitespace().next()?;
    (token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| token.to_lowercase())
}

struct LoadedPlugin {
    #[cfg(windows)]
    handle: isize,
    render: unsafe extern "C" fn(*const u8, usize, u32, *mut *mut u8, *mut usize) -> i32,
    page_count: unsafe extern "C" fn(*const u8, usize) -> i32,
    free: unsafe extern "C" fn(*mut u8, usize),
    api_version: u32,
    /// SHA-256 of the DLL file at load time; a later status query
    /// compares it with the file on disk (restart-required when a
    /// reinstall replaced the file under the loaded copy).
    sha256: Option<String>,
}

// The DLL stays loaded for the process lifetime (plugins are few
// and small); calls are serialized per plugin so a non-thread-safe
// plugin cannot corrupt itself.
static LOADED: Mutex<Option<std::collections::HashMap<String, LoadedPlugin>>> =
    Mutex::new(None);

fn load_plugin(kind: &str) -> Result<(), String> {
    if !PLUGIN_KINDS.contains(&kind) {
        return Err("plugin_unknown".to_string());
    }
    {
        let guard = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().map(|m| m.contains_key(kind)).unwrap_or(false) {
            return Ok(());
        }
    }
    let Some(dll) = ensure_plugin_dll(kind) else {
        return Err("plugin_missing".to_string());
    };
    if let Some(expected) = sidecar_hash(&dll) {
        match sha256_file_hex(&dll) {
            Some(actual) if actual == expected => {}
            _ => {
                emit_log(&format!("plugin refused kind={kind} reason=hash"));
                return Err("plugin_hash_mismatch".to_string());
            }
        }
    }
    #[cfg(windows)]
    {
        let loaded = load_plugin_windows(&dll, kind)?;
        let mut guard = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .get_or_insert_with(Default::default)
            .insert(kind.to_string(), loaded);
        emit_log(&format!("plugin loaded kind={kind}"));
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = dll;
        Err("plugin_unsupported_os".to_string())
    }
}

#[cfg(windows)]
fn load_plugin_windows(dll: &Path, kind: &str) -> Result<LoadedPlugin, String> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    let wide: Vec<u16> = dll
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if handle.is_null() {
        let code = unsafe { GetLastError() };
        emit_log(&format!("plugin refused kind={kind} reason=load code={code}"));
        // 126 = a dependency DLL was not found (e.g. pdfium.dll or
        // a CRT runtime); surface it instead of a bare failure.
        set_load_detail(kind, Some(if code == 126 {
            "missing_dependency".to_string()
        } else {
            format!("os_error_{code}")
        }));
        return Err("plugin_load_failed".to_string());
    }
    set_load_detail(kind, None);
    macro_rules! sym {
        ($name:literal, $ty:ty) => {{
            let proc = unsafe {
                GetProcAddress(handle, concat!($name, "\0").as_ptr())
            };
            match proc {
                Some(p) => unsafe { std::mem::transmute::<_, $ty>(p) },
                None => {
                    emit_log(&format!("plugin refused kind={kind} reason=api"));
                    return Err("plugin_api_mismatch".to_string());
                }
            }
        }};
    }
    let api_fn: unsafe extern "C" fn() -> u32 =
        sym!("viewshelf_plugin_api_version", unsafe extern "C" fn() -> u32);
    let kind_fn: unsafe extern "C" fn() -> *const std::ffi::c_char =
        sym!("viewshelf_plugin_kind", unsafe extern "C" fn() -> *const std::ffi::c_char);
    let render = sym!(
        "viewshelf_plugin_render",
        unsafe extern "C" fn(*const u8, usize, u32, *mut *mut u8, *mut usize) -> i32
    );
    let page_count = sym!(
        "viewshelf_plugin_page_count",
        unsafe extern "C" fn(*const u8, usize) -> i32
    );
    let free = sym!(
        "viewshelf_plugin_free",
        unsafe extern "C" fn(*mut u8, usize)
    );
    let api_version = unsafe { api_fn() };
    if api_version != PLUGIN_API_VERSION {
        emit_log(&format!("plugin refused kind={kind} reason=api"));
        return Err("plugin_api_mismatch".to_string());
    }
    let reported = unsafe {
        let ptr = kind_fn();
        if ptr.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    };
    if reported != kind {
        emit_log(&format!("plugin refused kind={kind} reason=kind"));
        return Err("plugin_api_mismatch".to_string());
    }
    Ok(LoadedPlugin {
        handle: handle as isize,
        render,
        page_count,
        free,
        api_version,
        sha256: sha256_file_hex(dll),
    })
}

/// Status query WITHOUT loading the DLL (v2.8.5): startup and
/// the settings panel must not execute plugin code. Loading
/// happens at first actual use (render / page count). A plugin
/// ZIP sitting in plugins/ counts as installed; it is unpacked
/// on that first use. When a loaded copy's hash differs from
/// the file on disk, detail="restart_required".
pub fn plugin_status(kind: &str) -> PluginStatus {
    let Some(dll) = find_plugin_dll(kind) else {
        if find_plugin_zip(kind).is_some() {
            return PluginStatus {
                kind: kind.to_string(),
                state: "installed".to_string(),
                sha256: None,
                api_version: None,
                detail: None,
            };
        }
        return PluginStatus {
            kind: kind.to_string(),
            state: "missing".to_string(),
            sha256: None,
            api_version: None,
            detail: None,
        };
    };
    let sha256 = sha256_file_hex(&dll);
    if let Some(expected) = sidecar_hash(&dll) {
        if sha256.as_deref() != Some(expected.as_str()) {
            return PluginStatus {
                kind: kind.to_string(),
                state: "hash_mismatch".to_string(),
                sha256,
                api_version: None,
                detail: None,
            };
        }
    }
    let dep_ok = match plugin_dependency_name(kind) {
        Some(dep) => dll.parent()
            .map(|d| d.join(dep).is_file()).unwrap_or(false)
            || plugin_search_dirs().iter()
                .any(|d| d.join(dep).is_file()),
        None => true,
    };
    if !dep_ok {
        return PluginStatus {
            kind: kind.to_string(),
            state: "load_failed".to_string(),
            sha256,
            api_version: None,
            detail: Some("missing_dependency".to_string()),
        };
    }
    // A previous load attempt may have recorded a failure detail;
    // surface it without retrying the load here.
    let (api, restart_required) = {
        let guard = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref().and_then(|m| m.get(kind)) {
            Some(p) => (Some(p.api_version),
                        p.sha256.is_some() && p.sha256 != sha256),
            None => (None, false),
        }
    };
    if restart_required {
        return PluginStatus {
            kind: kind.to_string(),
            state: "installed".to_string(),
            sha256,
            api_version: api,
            detail: Some("restart_required".to_string()),
        };
    }
    if api.is_none() {
        if let Some(detail) = load_detail(kind) {
            return PluginStatus {
                kind: kind.to_string(),
                state: "load_failed".to_string(),
                sha256,
                api_version: None,
                detail: Some(detail),
            };
        }
    }
    PluginStatus {
        kind: kind.to_string(),
        state: "installed".to_string(),
        sha256,
        api_version: api,
        detail: None,
    }
}

pub fn all_plugin_status() -> Vec<PluginStatus> {
    PLUGIN_KINDS.iter().map(|k| plugin_status(k)).collect()
}

/// Presence check only (DLL or installable ZIP in plugins/);
/// never loads. Actual use goes through plugin_render /
/// plugin_page_count, which load on demand.
pub fn plugin_available(kind: &str) -> bool {
    PLUGIN_KINDS.contains(&kind)
        && plugin_status(kind).state == "installed"
}

/// Page count via plugin (PDF). RAW returns 1.
pub fn plugin_page_count(kind: &str, path: &Path) -> Result<u32, String> {
    load_plugin(kind)?;
    let guard = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let plugin = guard
        .as_ref()
        .and_then(|m| m.get(kind))
        .ok_or_else(|| "plugin_missing".to_string())?;
    let path_str = path.to_string_lossy();
    let count = unsafe {
        (plugin.page_count)(path_str.as_ptr(), path_str.len())
    };
    if count <= 0 || count > 100_000 {
        return Err("plugin_render_failed".to_string());
    }
    Ok(count as u32)
}

/// Render one page/photo to JPEG bytes via plugin.
pub fn plugin_render(kind: &str, path: &Path, page: u32) -> Result<Vec<u8>, String> {
    load_plugin(kind)?;
    let guard = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let plugin = guard
        .as_ref()
        .and_then(|m| m.get(kind))
        .ok_or_else(|| "plugin_missing".to_string())?;
    let path_str = path.to_string_lossy();
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut out_len: usize = 0;
    let code = unsafe {
        (plugin.render)(
            path_str.as_ptr(),
            path_str.len(),
            page,
            &mut out,
            &mut out_len,
        )
    };
    if code != 0 || out.is_null() || out_len == 0 || out_len > MAX_RENDER_BYTES {
        if !out.is_null() && out_len > 0 && out_len <= MAX_RENDER_BYTES * 4 {
            unsafe { (plugin.free)(out, out_len) };
        }
        emit_log(&format!("plugin render failed kind={kind} code={code}"));
        return Err("plugin_render_failed".to_string());
    }
    let bytes = unsafe { std::slice::from_raw_parts(out, out_len) }.to_vec();
    unsafe { (plugin.free)(out, out_len) };
    if jpeg_dimensions(&bytes).is_none() {
        return Err("plugin_render_failed".to_string());
    }
    Ok(bytes)
}

/* ---------------- in-app download (explicit click only) ---------------- */

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDownloadResult {
    pub kind: String,
    pub sha256: String,
    pub version: String,
}

/// HTTPS agent for update/plugin downloads.
///
/// The TLS provider MUST be set explicitly: ureq defaults to
/// Rustls, but this build only enables native-tls (Schannel on
/// Windows), so the default made every HTTPS request fail
/// before touching the network ("provider Rustls requires
/// feature: rustls") — update check and plugin downloads were
/// dead from v2.9.2 to v2.9.6. Root certs must also be
/// PlatformVerifier: the WebPki default needs the
/// native-tls-webpki-roots feature, which is not enabled.
fn download_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_global(Some(std::time::Duration::from_secs(180)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    ureq::Agent::new_with_config(config)
}

fn http_download(url: &str, dest: &Path, max_bytes: u64) -> Result<(), String> {
    // Native HTTPS (ureq + OS TLS: Schannel on Windows): no
    // subprocess, so no console window can flash on Windows. Fixed URL from the caller,
    // HTTPS only (redirects included), hard size + time caps.
    // A 404 means the release asset does not exist yet; report
    // that distinctly so the UI can say so instead of blaming
    // the network.
    let agent = download_agent();
    let mut response = match agent.get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => {
            return Err("plugin_release_missing".to_string());
        }
        Err(_) => return Err("plugin_download_failed".to_string()),
    };
    if !response.status().is_success() {
        return Err(if response.status().as_u16() == 404 {
            "plugin_release_missing".to_string()
        } else {
            "plugin_download_failed".to_string()
        });
    }
    let mut reader = response.body_mut().as_reader();
    let mut file = fs::File::create(fs_path(dest))
        .map_err(|_| "plugin_install_failed".to_string())?;
    let mut written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|_| "plugin_download_failed".to_string())?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > max_bytes {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err("plugin_download_failed".to_string());
        }
        file.write_all(&buf[..n])
            .map_err(|_| "plugin_install_failed".to_string())?;
    }
    if written == 0 {
        let _ = fs::remove_file(dest);
        return Err("plugin_download_failed".to_string());
    }
    Ok(())
}

struct ManifestEntry {
    version: String,
    zip_sha256: String,
    dll_sha256: String,
    api_version: u32,
}

fn parse_manifest(bytes: &[u8], kind: &str) -> Result<ManifestEntry, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| "plugin_manifest_invalid".to_string())?;
    let entry = value
        .get("plugins")
        .and_then(|p| p.get(kind))
        .ok_or_else(|| "plugin_manifest_invalid".to_string())?;
    let get_str = |key: &str| -> Result<String, String> {
        entry
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "plugin_manifest_invalid".to_string())
    };
    let zip_sha256 = get_str("zipSha256")?.to_lowercase();
    let dll_sha256 = get_str("dllSha256")?.to_lowercase();
    let valid_hash = |h: &str| {
        h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())
    };
    if !valid_hash(&zip_sha256) || !valid_hash(&dll_sha256) {
        return Err("plugin_manifest_invalid".to_string());
    }
    Ok(ManifestEntry {
        version: get_str("version")?,
        zip_sha256,
        dll_sha256,
        api_version: entry
            .get("apiVersion")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32,
    })
}

/// Download + verify + install one plugin from the official
/// latest release, then load it so it applies without restart.
/// `on_progress` receives coarse stage tokens for the UI bar:
/// "manifest" | "download" | "verify" | "install" | "done".
/// One automatic retry on transfer failure; hash mismatch never
/// retries (it means the bytes are wrong, not the network).
static PLUGIN_DOWNLOADING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn download_plugin(
    kind: &str,
    cache_root: &Path,
    on_progress: &dyn Fn(&str),
) -> Result<PluginDownloadResult, String> {
    if !PLUGIN_KINDS.contains(&kind) {
        return Err("plugin_unknown".to_string());
    }
    if PLUGIN_DOWNLOADING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err("plugin_busy".to_string());
    }
    let result = download_plugin_guarded(kind, cache_root, on_progress);
    PLUGIN_DOWNLOADING.store(false, std::sync::atomic::Ordering::SeqCst);
    result
}

fn download_plugin_guarded(
    kind: &str,
    cache_root: &Path,
    on_progress: &dyn Fn(&str),
) -> Result<PluginDownloadResult, String> {
    let staging = cache_root.join(format!("plugin-dl-{kind}"));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|_| "plugin_install_failed".to_string())?;
    let result = download_plugin_inner(kind, &staging, on_progress);
    let _ = fs::remove_dir_all(&staging);
    match &result {
        Ok(_) => emit_log(&format!("plugin installed kind={kind}")),
        Err(code) => emit_log(&format!("plugin install failed kind={kind} code={code}")),
    }
    result
}

fn download_plugin_inner(
    kind: &str,
    staging: &Path,
    on_progress: &dyn Fn(&str),
) -> Result<PluginDownloadResult, String> {
    on_progress("manifest");
    let manifest_path = staging.join(MANIFEST_NAME);
    let manifest_url = format!("{RELEASE_BASE}/{MANIFEST_NAME}");
    match http_download(&manifest_url, &manifest_path, 1024 * 1024) {
        Ok(()) => {}
        Err(code) if code == "plugin_release_missing" => return Err(code),
        Err(_) => http_download(&manifest_url, &manifest_path, 1024 * 1024)?,
    }
    let manifest_bytes = read_file_limited(&manifest_path, 1024 * 1024)
        .ok_or_else(|| "plugin_manifest_invalid".to_string())?;
    let entry = parse_manifest(&manifest_bytes, kind)?;
    if entry.api_version != PLUGIN_API_VERSION {
        return Err("plugin_api_mismatch".to_string());
    }

    on_progress("download");
    let zip_name = plugin_zip_name(kind);
    let zip_path = staging.join(&zip_name);
    let zip_url = format!("{RELEASE_BASE}/{zip_name}");
    http_download(&zip_url, &zip_path, MAX_PLUGIN_ZIP_BYTES)
        .or_else(|_| http_download(&zip_url, &zip_path, MAX_PLUGIN_ZIP_BYTES))?;

    on_progress("verify");
    match sha256_file_hex(&zip_path) {
        Some(actual) if actual == entry.zip_sha256 => {}
        _ => return Err("plugin_hash_mismatch".to_string()),
    }
    // Unpack with the embedded 7-Zip through the same contained
    // extraction path archives use (traversal/symlink safe).
    let unpack = staging.join("unpack");
    fs::create_dir_all(&unpack).map_err(|_| "plugin_install_failed".to_string())?;
    let contents = list_contents(&zip_path, &|| false)
        .map_err(|_| "plugin_install_failed".to_string())?;
    let dll_name = plugin_dll_name(kind);
    let wanted: Vec<String> = contents
        .entries
        .iter()
        .map(|e| e.name.clone())
        .filter(|name| {
            let base = entry_norm(name);
            let base = base.rsplit('/').next().unwrap_or(&base);
            base == dll_name
                || Some(base) == plugin_dependency_name(kind)
                || base.ends_with(".sha256")
        })
        .collect();
    if !wanted.iter().any(|n| entry_norm(n).ends_with(&dll_name)) {
        return Err("plugin_install_failed".to_string());
    }
    extract_entries(
        &zip_path,
        &unpack,
        &wanted,
        Some(&contents),
        &|_| {},
        &|| false,
        true,
    )
    .map_err(|_| "plugin_install_failed".to_string())?;
    let dll_src = find_file_named(&unpack, &dll_name, 3)
        .ok_or_else(|| "plugin_install_failed".to_string())?;
    match sha256_file_hex(&dll_src) {
        Some(actual) if actual == entry.dll_sha256 => {}
        _ => return Err("plugin_hash_mismatch".to_string()),
    }

    on_progress("install");
    let dir = plugins_dir();
    fs::create_dir_all(&dir).map_err(|_| "plugin_install_failed".to_string())?;
    // Place every verified file (plugin dll + its sibling
    // dependency dll + hash sidecars) atomically-ish: copy
    // to a temp name in the target dir, then rename over.
    let mut placed: Vec<PathBuf> = Vec::new();
    for name in &wanted {
        let base = entry_norm(name);
        let base = base.rsplit('/').next().unwrap_or(&base).to_string();
        let Some(src) = find_file_named(&unpack, &base, 3) else {
            continue;
        };
        let dest = dir.join(&base);
        let tmp = dir.join(format!(".{base}.tmp-{}", std::process::id()));
        fs::copy(fs_path(&src), fs_path(&tmp))
            .map_err(|_| "plugin_install_failed".to_string())?;
        let _ = fs::remove_file(fs_path(&dest));
        fs::rename(fs_path(&tmp), fs_path(&dest))
            .map_err(|_| "plugin_install_failed".to_string())?;
        placed.push(dest);
    }
    if !placed.iter().any(|p| p.ends_with(&dll_name)) {
        return Err("plugin_install_failed".to_string());
    }
    // Record the verified hash as the sidecar so later loads keep
    // checking it even if the zip carried none.
    let sidecar = dir.join(format!("{dll_name}.sha256"));
    let _ = fs::write(
        fs_path(&sidecar),
        format!("{}  {}\n", entry.dll_sha256, dll_name),
    );
    // No load here (v2.8.5): the DLL loads at first actual use.
    // A previously loaded copy keeps serving until restart; the
    // status query then reports restart_required.
    set_load_detail(kind, None);
    on_progress("done");
    Ok(PluginDownloadResult {
        kind: kind.to_string(),
        sha256: entry.dll_sha256,
        version: entry.version,
    })
}

/* ---------------- app auto-update (GitHub release) ----------------
   Quiet check only when the setting allows it; download only on
   explicit click. Manifest viewshelf-update.json in the latest
   release: {version, zip, zipSha256, exeSha256}. The portable exe
   is replaced by renaming the running exe aside (allowed on
   Windows), moving the verified new exe in, launching it, and
   exiting; any failure before the rename leaves the old exe. */

pub fn version_newer(latest: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v').split('.')
            .map(|p| p.chars().take_while(|c| c.is_ascii_digit())
                .collect::<String>().parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parse(latest), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y { return x > y; }
    }
    false
}

struct UpdateManifest { version: String, zip: String, zip_sha256: String, exe_sha256: String }

fn fetch_update_manifest(staging: &Path) -> Result<UpdateManifest, String> {
    fs::create_dir_all(staging).map_err(|_| "update_failed".to_string())?;
    let path = staging.join("viewshelf-update.json");
    http_download(&format!("{RELEASE_BASE}/viewshelf-update.json"), &path, 1024 * 1024)
        .map_err(|c| if c == "plugin_release_missing" { "update_release_missing".to_string() } else { "update_check_failed".to_string() })?;
    let bytes = read_file_limited(&path, 1024 * 1024).ok_or("update_manifest_invalid")?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| "update_manifest_invalid")?;
    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string())
        .ok_or_else(|| "update_manifest_invalid".to_string());
    let zip = get("zip")?;
    if zip.contains('/') || zip.contains('\\') || !zip.ends_with(".zip") {
        return Err("update_manifest_invalid".to_string());
    }
    Ok(UpdateManifest { version: get("version")?, zip,
        zip_sha256: get("zipSha256")?.to_lowercase(),
        exe_sha256: get("exeSha256")?.to_lowercase() })
}

pub fn check_update(current: &str, cache_root: &Path) -> Result<Value, String> {
    let staging = cache_root.join("update-check");
    let m = fetch_update_manifest(&staging)?;
    let _ = fs::remove_dir_all(&staging);
    Ok(json!({ "current": current, "latest": m.version,
               "available": version_newer(&m.version, current) }))
}

static UPDATE_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Download, verify, stage the new exe next to the current one.
/// Returns the staged exe path; the caller swaps + restarts.
/// Single-run: a second concurrent call is refused, never queued
/// (two swaps racing would corrupt the .exe.old rollback).
pub fn download_update(current: &str, cache_root: &Path,
                       on_progress: &dyn Fn(&str)) -> Result<PathBuf, String> {
    if UPDATE_RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err("update_busy".to_string());
    }
    let result = download_update_inner(current, cache_root, on_progress);
    if result.is_err() {
        UPDATE_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    // On success the guard stays set: apply_update_and_restart is
    // next and exits the process; a second download in between
    // must not stage over the verified exe.
    result
}

fn download_update_inner(current: &str, cache_root: &Path,
                       on_progress: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let staging = cache_root.join("update-dl");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|_| "update_failed".to_string())?;
    let result = (|| {
        on_progress("manifest");
        let m = fetch_update_manifest(&staging)?;
        if !version_newer(&m.version, current) { return Err("update_none".to_string()); }
        on_progress("download");
        let zip_path = staging.join(&m.zip);
        http_download(&format!("{RELEASE_BASE}/{}", m.zip), &zip_path, 256 * 1024 * 1024)
            .map_err(|_| "update_download_failed".to_string())?;
        on_progress("verify");
        if sha256_file_hex(&zip_path).as_deref() != Some(m.zip_sha256.as_str()) {
            return Err("update_hash_mismatch".to_string());
        }
        let unpack = staging.join("unpack");
        fs::create_dir_all(&unpack).map_err(|_| "update_failed".to_string())?;
        let contents = list_contents(&zip_path, &|| false)
            .map_err(|_| "update_failed".to_string())?;
        let wanted: Vec<String> = contents.entries.iter().map(|e| e.name.clone())
            .filter(|n| entry_norm(n).rsplit('/').next() == Some("viewshelf.exe"))
            .collect();
        if wanted.is_empty() { return Err("update_failed".to_string()); }
        extract_entries(&zip_path, &unpack, &wanted, Some(&contents),
                        &|_| {}, &|| false, true)
            .map_err(|_| "update_failed".to_string())?;
        let exe_src = find_file_named(&unpack, "viewshelf.exe", 3)
            .ok_or_else(|| "update_failed".to_string())?;
        if sha256_file_hex(&exe_src).as_deref() != Some(m.exe_sha256.as_str()) {
            return Err("update_hash_mismatch".to_string());
        }
        on_progress("install");
        let current_exe = std::env::current_exe().map_err(|_| "update_failed".to_string())?;
        let staged = current_exe.with_extension("exe.new");
        fs::copy(fs_path(&exe_src), fs_path(&staged))
            .map_err(|_| "update_install_failed".to_string())?;
        Ok(staged)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Marker written by the swap, removed by the NEW version once
/// it has actually started (frontend initial-state handshake).
/// Until then .exe.old stays on disk as the rollback copy: a new
/// exe that crashes before the UI comes up must not delete the
/// only working copy on its way down.
fn update_marker_path(current: &Path) -> PathBuf {
    current.with_extension("exe.update-pending")
}

/// Swap staged exe in and relaunch. Old exe renamed aside first;
/// if the move or the spawn fails the old exe is restored under
/// its original name and this process keeps running.
pub fn apply_update_and_restart(staged: &Path) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|_| "update_failed".to_string())?;
    let old = current.with_extension("exe.old");
    let _ = fs::remove_file(fs_path(&old));
    fs::rename(fs_path(&current), fs_path(&old))
        .map_err(|_| "update_install_failed".to_string())?;
    if fs::rename(fs_path(staged), fs_path(&current)).is_err() {
        let _ = fs::rename(fs_path(&old), fs_path(&current));
        UPDATE_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
        return Err("update_install_failed".to_string());
    }
    let marker = update_marker_path(&current);
    let _ = fs::write(fs_path(&marker), b"pending\n");
    match std::process::Command::new(&current).spawn() {
        Ok(_) => std::process::exit(0),
        Err(_) => {
            // New exe would not even start: put the old one back.
            let _ = fs::remove_file(fs_path(&marker));
            let _ = fs::rename(fs_path(&current), fs_path(staged));
            let _ = fs::rename(fs_path(&old), fs_path(&current));
            UPDATE_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
            Err("update_install_failed".to_string())
        }
    }
}

/// Startup housekeeping that must NOT delete the rollback copy:
/// a staged .exe.new with no pending swap is leftover junk, but
/// .exe.old + marker survive until confirm_update_start().
pub fn cleanup_old_exe() {
    if let Ok(current) = std::env::current_exe() {
        if !update_marker_path(&current).exists() {
            let _ = fs::remove_file(fs_path(&current.with_extension("exe.new")));
        }
    }
}

/// Called by the frontend handshake (get_initial_state): this
/// version reached a working UI, so the pending-update marker
/// and the .exe.old rollback copy can go.
pub fn confirm_update_start() {
    if let Ok(current) = std::env::current_exe() {
        let marker = update_marker_path(&current);
        if marker.exists() {
            let _ = fs::remove_file(fs_path(&marker));
            let _ = fs::remove_file(fs_path(&current.with_extension("exe.old")));
            let _ = fs::remove_file(fs_path(&current.with_extension("exe.new")));
        }
    }
}

#[cfg(test)]
mod update_tests {
    use super::{download_agent, version_newer};
    #[test]
    fn download_agent_uses_native_tls() {
        // Regression: ureq defaults to the Rustls provider, which
        // this build does not enable; without an explicit
        // NativeTls + PlatformVerifier config every update/plugin
        // HTTPS request fails before the network (v2.9.2-v2.9.6).
        let tls = download_agent().config().tls_config().clone();
        assert_eq!(tls.provider(), ureq::tls::TlsProvider::NativeTls);
        assert!(matches!(
            tls.root_certs(),
            ureq::tls::RootCerts::PlatformVerifier
        ));
    }
    #[test]
    fn version_compare() {
        assert!(version_newer("2.8.4", "2.8.3"));
        assert!(version_newer("v2.9.0", "2.8.9"));
        assert!(!version_newer("2.8.3", "2.8.3"));
        assert!(!version_newer("2.8.2", "2.8.3"));
    }
}

/* ---------------- streaming-unfriendly conversion ----------------
   Solid archives page slowly. Convert to a stored (no
   compression) flat ZIP and REPLACE the original in place:
   no copy is left behind, and non-image entries (info/text/
   ComicInfo) and any password are dropped, which is why the
   UI confirms first with the exact non-image count. Only a
   single plain archive converts (v2.8.5); chapter/nested/
   container items are refused so a virtual slice can never
   replace its whole outer file. The converted file is fsynced
   and verified before the swap; any failure before the swap
   keeps the original. Same-stem .zip when the container
   changes (rar/7z -> zip); split volumes are removed together. */

/// Split volumes belonging to `orig` (itself first). Local copy
/// of the delete-side grouping so the QA harness, which does not
/// include the delete module, still builds this file.
fn convert_split_parts(orig: &Path) -> Vec<PathBuf> {
    let primary = orig.to_path_buf();
    let Some(name) = orig.file_name().map(|n| n.to_string_lossy().into_owned())
    else { return vec![primary] };
    let Some(parent) = orig.parent() else { return vec![primary] };
    let info = split_part_info(&name);
    let old_rar_stem = if info.is_none() && name.to_lowercase().ends_with(".rar") {
        Some(name[..name.len() - 4].to_lowercase())
    } else { None };
    if info.is_none() && old_rar_stem.is_none() {
        return vec![primary];
    }
    let mut parts = vec![primary];
    if let Ok(entries) = fs::read_dir(fs_path(parent)) {
        for entry in entries.flatten() {
            let entry_name = entry.file_name().to_string_lossy().into_owned();
            if entry_name.eq_ignore_ascii_case(&name) { continue; }
            let Some(other) = split_part_info(&entry_name) else {
                // Old-style RAR volume 1 beside .rNN parts.
                if let Some(info) = &info {
                    if info.kind == SplitKind::OldRar
                        && entry_name.eq_ignore_ascii_case(
                            &format!("{}.rar", info.stem)) {
                        parts.push(parent.join(&entry_name));
                    }
                }
                continue;
            };
            let same = match (&info, &old_rar_stem) {
                (Some(info), _) => other.group_key == info.group_key,
                (None, Some(stem)) =>
                    other.group_key == format!("{stem}\u{1}oldrar"),
                _ => false,
            };
            if same { parts.push(parent.join(&entry_name)); }
        }
    }
    parts
}

static CONVERT_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static CONVERT_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub fn cancel_convert() {
    CONVERT_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// ZIP32 (no ZIP64) limits for the converted archive. The size
/// fields and offsets are u32 and 0xFFFFFFFF is the ZIP64 marker,
/// so anything reaching it is refused instead of truncating.
pub const CONVERT_MAX_ENTRIES: usize = 65_535;
pub const CONVERT_MAX_BYTES: u64 = 0xFFFF_FFFF;

/// Validate one archive for conversion and summarize what the
/// replacement would drop. Shared by the confirmation preview
/// and the conversion itself, so the dialog can never promise
/// something the converter then refuses (or vice versa).
fn convert_plan(item: &Item, cancelled: &dyn Fn() -> bool)
    -> Result<(Arc<ArchiveContents>, Vec<ArchiveEntry>, Value), String>
{
    // Single plain archives only (v2.8.5). A chapter/nested/
    // container item names a virtual slice of an outer file;
    // converting it would silently replace the WHOLE outer file
    // with just that slice. The frontend hides the menu for
    // those kinds; this is the backend refusal behind it.
    if item.kind != "archive" || item.nested_entry.is_some()
        || item.entry_prefix.is_some()
    {
        return Err("convert_unsupported_kind".to_string());
    }
    let effective = first_part_path(Path::new(&item.path));
    let contents = list_contents(&effective, cancelled)?;
    let images = contents.images();
    if images.is_empty() { return Err("convert_no_pages".to_string()); }
    // Duplicate entry names: extraction staging would overwrite
    // one copy with the other and the converted book would lose
    // pages silently. Refuse instead of guessing which copy wins.
    let mut seen = std::collections::HashSet::new();
    for entry in &contents.entries {
        if !seen.insert(entry_norm(&entry.name).to_lowercase()) {
            return Err("convert_duplicate_entries".to_string());
        }
    }
    if images.len() > CONVERT_MAX_ENTRIES {
        return Err("convert_too_large".to_string());
    }
    // Estimated output size: local headers + names + data +
    // central directory + end record, exactly as written below.
    let mut total: u64 = 22;
    for (i, img) in images.iter().enumerate() {
        if img.size >= CONVERT_MAX_BYTES {
            return Err("convert_too_large".to_string());
        }
        let base = entry_norm(&img.name);
        let base = base.rsplit('/').next().unwrap_or(&base);
        let name_len = format!("{:04}_{base}", i + 1).len() as u64;
        total = total.saturating_add(30 + name_len + img.size)
            .saturating_add(46 + name_len);
        if total >= CONVERT_MAX_BYTES {
            return Err("convert_too_large".to_string());
        }
    }
    let non_image = contents.entries.iter()
        .filter(|e| e.is_symlink
            || !(is_image_name(&e.name) || is_raw_name(&e.name)))
        .count();
    let encrypted = contents.entries.iter().any(|e| e.encrypted);
    let summary = json!({
        "ok": true,
        "pages": images.len(),
        "nonImageCount": non_image,
        "encrypted": encrypted,
    });
    Ok((contents, images, summary))
}

/// Confirmation-dialog data for conversion: page count, how many
/// non-image entries (info/text/ComicInfo/…) the replacement
/// drops, and whether a password would be stripped. Refusals
/// carry the same errorKind tokens convert_archive returns.
pub fn convert_preview(item: &Item) -> Result<Value, String> {
    let (_, _, summary) = convert_plan(item, &|| false)?;
    Ok(summary)
}

pub fn convert_archive(item: &Item, cache_root: &Path,
                       on_progress: &dyn Fn(u32)) -> Result<Value, String> {
    if CONVERT_RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err("convert_busy".to_string());
    }
    let result = convert_archive_inner(item, cache_root, on_progress);
    CONVERT_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    result
}

fn convert_archive_inner(item: &Item, cache_root: &Path,
                       on_progress: &dyn Fn(u32)) -> Result<Value, String> {
    CONVERT_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    let cancelled = || CONVERT_CANCEL.load(std::sync::atomic::Ordering::SeqCst);
    let (contents, images, _) = convert_plan(item, &cancelled)?;
    let effective = first_part_path(Path::new(&item.path));
    let staging = cache_root.join("convert-staging");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|_| "convert_failed".to_string())?;
    let result = (|| {
        let entries: Vec<String> = images.iter().map(|e| e.name.clone()).collect();
        extract_entries(&effective, &staging, &entries, Some(&contents),
                        &|p| on_progress(p / 2), &cancelled, true)?;
        // Replace the original: same path for zip/cbz, same stem
        // .zip for other containers. Name/classification kept.
        let orig = Path::new(&item.path);
        let stem = orig.file_name()
            .and_then(|n| split_part_info(&n.to_string_lossy()))
            .map(|info| info.stem)
            .or_else(|| orig.file_stem()
                .map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "converted".to_string());
        let parent = orig.parent().unwrap_or(Path::new("."));
        let ext = orig.extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let is_split = orig.file_name()
            .map(|n| split_part_info(&n.to_string_lossy()).is_some())
            .unwrap_or(false);
        let mut dest = if (ext == "zip" || ext == "cbz") && !is_split {
            orig.to_path_buf()
        } else {
            parent.join(format!("{stem}.zip"))
        };
        if dest != orig && dest.exists() {
            // Never overwrite an unrelated file: fall back to a
            // suffixed name, original still removed after.
            let mut n = 2;
            dest = parent.join(format!("{stem} (변환).zip"));
            while dest.exists() {
                dest = parent.join(format!("{stem} (변환 {n}).zip"));
                n += 1;
            }
        }
        // Temp file with create_new: never truncate/follow a
        // pre-planted file or symlink of a predictable name.
        let mut tmp = parent.join(
            format!(".{stem}.converting-{}.zip", std::process::id()));
        let mut out = None;
        for n in 0..100 {
            if n > 0 {
                tmp = parent.join(format!(
                    ".{stem}.converting-{}-{n}.zip", std::process::id()));
            }
            match fs::OpenOptions::new().write(true).create_new(true)
                .open(fs_path(&tmp))
            {
                Ok(f) => { out = Some(f); break; }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err("convert_failed".to_string()),
            }
        }
        let mut out = out.ok_or_else(|| "convert_failed".to_string())?;
        let write_result = (|| -> Result<(), String> {
        let mut central: Vec<u8> = Vec::new();
        let mut offset: u64 = 0;
        for (i, img) in images.iter().enumerate() {
            if cancelled() { return Err("취소됨".to_string()); }
            on_progress(50 + ((i as u32 * 50) / images.len().max(1) as u32));
            // safe_join: a hostile entry name must not read
            // outside the extraction staging dir.
            let extracted = safe_join(&staging, &img.name)
                .ok_or_else(|| "convert_failed".to_string())?;
            let data = fs::read(fs_path(&extracted))
                .map_err(|_| "convert_failed".to_string())?;
            if data.len() as u64 >= CONVERT_MAX_BYTES {
                return Err("convert_too_large".to_string());
            }
            let base = entry_norm(&img.name);
            let base = base.rsplit('/').next().unwrap_or(&base).to_string();
            let name = format!("{:04}_{base}", i + 1);
            let name_b = name.as_bytes();
            let crc = crc32_of(&data);
            let size = data.len() as u32;
            let mut local = Vec::new();
            local.extend_from_slice(&0x04034b50u32.to_le_bytes());
            local.extend_from_slice(&20u16.to_le_bytes());
            local.extend_from_slice(&0x0800u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes()); // stored
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0x21u16.to_le_bytes());
            local.extend_from_slice(&crc.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name_b);
            out.write_all(&local).and_then(|_| out.write_all(&data))
                .map_err(|_| "convert_failed".to_string())?;
            central.extend_from_slice(&0x02014b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0x0800u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0u8; 12]);
            central.extend_from_slice(&(offset as u32).to_le_bytes());
            central.extend_from_slice(name_b);
            offset += (local.len() + data.len()) as u64;
            if offset >= CONVERT_MAX_BYTES {
                return Err("convert_too_large".to_string());
            }
        }
        out.write_all(&central).map_err(|_| "convert_failed".to_string())?;
        let mut end = Vec::new();
        end.extend_from_slice(&0x06054b50u32.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&(images.len() as u16).to_le_bytes());
        end.extend_from_slice(&(images.len() as u16).to_le_bytes());
        end.extend_from_slice(&(central.len() as u32).to_le_bytes());
        end.extend_from_slice(&(offset as u32).to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        out.write_all(&end).map_err(|_| "convert_failed".to_string())?;
        // Durable before the swap: a crash between rename and
        // flush must not leave a truncated book in place of the
        // original.
        out.sync_all().map_err(|_| "convert_failed".to_string())?;
        Ok(())
        })();
        drop(out);
        if let Err(e) = write_result {
            let _ = fs::remove_file(fs_path(&tmp));
            return Err(e);
        }
        // Verify the converted archive before touching the original.
        let check = list_contents(&tmp, &cancelled)
            .map_err(|_| "convert_failed".to_string())?;
        if check.images().len() != images.len() {
            let _ = fs::remove_file(fs_path(&tmp));
            return Err("convert_failed".to_string());
        }
        let before: u64 = convert_split_parts(orig).iter()
            .map(|p| fs::metadata(fs_path(p)).map(|m| m.len()).unwrap_or(0))
            .sum();
        if dest == orig {
            // Swap in place: original aside, converted in, drop old.
            let backup = parent.join(
                format!(".{stem}.orig-{}.tmp", std::process::id()));
            let _ = fs::remove_file(fs_path(&backup));
            fs::rename(fs_path(orig), fs_path(&backup))
                .map_err(|_| "convert_failed".to_string())?;
            if fs::rename(fs_path(&tmp), fs_path(&dest)).is_err() {
                let _ = fs::rename(fs_path(&backup), fs_path(orig));
                let _ = fs::remove_file(fs_path(&tmp));
                return Err("convert_failed".to_string());
            }
            let _ = fs::remove_file(fs_path(&backup));
            // Split siblings of a zip/cbz original go too.
            for part in convert_split_parts(orig) {
                if part != dest {
                    let _ = fs::remove_file(fs_path(&part));
                }
            }
        } else {
            fs::rename(fs_path(&tmp), fs_path(&dest))
                .map_err(|_| "convert_failed".to_string())?;
            for part in convert_split_parts(orig) {
                let _ = fs::remove_file(fs_path(&part));
            }
        }
        let after = fs::metadata(fs_path(&dest)).map(|m| m.len()).unwrap_or(0);
        on_progress(100);
        Ok(json!({ "path": dest.to_string_lossy(), "beforeBytes": before,
                   "afterBytes": after, "pages": images.len(),
                   "replaced": true }))
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}
