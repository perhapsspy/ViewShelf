//! Windows Explorer context-menu registration (per-user, HKCU).
//! Adds "ViewShelf로 열기" to archives and folders without hijacking
//! the default double-click association. The command always points
//! at the current exe path, so moving the portable exe and
//! relaunching re-registers. The pre-2.0 verb (LEGACY_VERB) is
//! removed on register/unregister so the menu never shows both.

use serde_json::{json, Value};

pub const VERB: &str = "ViewShelfOpen";
pub const LABEL: &str = "ViewShelf로 열기";
/// Verb registered by pre-2.0 builds (Comic Viewer). Cleaned up
/// whenever the new verb is registered or unregistered.
pub const LEGACY_VERB: &str = "ComicViewerOpen";
pub const EXTS: &[&str] = &[
    ".zip", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".tar", ".cbt", ".tgz", ".txz", ".tbz2",
    ".tzst", ".epub", ".txt", ".docx", ".hwpx",
];

/// Registry keys (without the HKCU prefix) that hold `verb`.
fn keys_for_verb(verb: &str) -> Vec<String> {
    let mut keys: Vec<String> = EXTS
        .iter()
        .map(|ext| format!("Software\\Classes\\SystemFileAssociations\\{ext}\\shell\\{verb}"))
        .collect();
    keys.push(format!("Software\\Classes\\Directory\\shell\\{verb}"));
    keys.push(format!(
        "Software\\Classes\\Directory\\Background\\shell\\{verb}"
    ));
    keys
}

/// Registry keys (without the HKCU prefix) that hold our verb.
pub fn context_menu_keys() -> Vec<String> {
    keys_for_verb(VERB)
}

/// Registry keys that held the pre-2.0 verb; removed on
/// register/unregister so only one menu entry survives the rename.
pub fn legacy_context_menu_keys() -> Vec<String> {
    keys_for_verb(LEGACY_VERB)
}

pub fn command_for(exe: &str, placeholder: &str) -> String {
    format!("\"{exe}\" \"{placeholder}\"")
}

/// Absolute reg.exe path: never resolve a system tool through PATH /
/// the current directory, where a planted reg.exe could run instead.
#[cfg(windows)]
fn reg_exe() -> String {
    match std::env::var("SystemRoot") {
        Ok(root) if !root.is_empty() => format!("{root}\\System32\\reg.exe"),
        _ => "C:\\Windows\\System32\\reg.exe".to_string(),
    }
}

/// reg.exe runs are time-capped: a hung registry call (AV hook,
/// corrupted hive) must not stall startup registration or the
/// settings toggle forever. On timeout the child is killed.
#[cfg(windows)]
const REG_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(windows)]
fn run_reg(args: &[&str], capture: bool) -> Option<std::process::Output> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(reg_exe());
    cmd.args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(std::process::Stdio::null())
        .stdout(if capture {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let deadline = std::time::Instant::now() + REG_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(windows)]
fn reg(args: &[&str]) -> bool {
    run_reg(args, false)
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Default value of a registry key, if present.
#[cfg(windows)]
fn reg_query_default(key: &str) -> Option<String> {
    let out = run_reg(&["query", key, "/ve"], true)?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(at) = line.find("REG_SZ") {
            let value = line[at + "REG_SZ".len()..].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Verb-collision guard: if our verb key already points at a
/// *different* program (different exe basename) that still exists,
/// do not hijack it. Our own moved/renamed exe (old path gone, or
/// same basename) re-registers as before.
#[cfg(windows)]
fn verb_owned_by_other(key: &str, exe: &str) -> bool {
    let Some(existing) = reg_query_default(&format!("{key}\\command")) else {
        return false;
    };
    let existing_exe = existing.trim_start_matches('"');
    let existing_exe = existing_exe.split('"').next().unwrap_or("");
    if existing_exe.eq_ignore_ascii_case(exe) {
        return false;
    }
    let base = |p: &str| {
        p.rsplit(['\\', '/'])
            .next()
            .unwrap_or(p)
            .to_lowercase()
    };
    base(existing_exe) != base(exe) && std::path::Path::new(existing_exe).exists()
}

/// Delete a registry key if it exists. An absent key is success
/// (reg delete on a missing key exits nonzero, which must not fail
/// an otherwise complete unregister); a present-but-undeletable key
/// is failure.
#[cfg(windows)]
fn reg_delete_if_present(key: &str) -> bool {
    if !reg(&["query", key, "/ve"]) {
        return true;
    }
    reg(&["delete", key, "/f"])
}

pub fn register(exe: &str) -> Value {
    #[cfg(windows)]
    {
        // Remove the pre-2.0 verb first so the menu never shows
        // both entries. Best-effort: a leftover legacy key must not
        // fail registering the new verb. (No verb_owned_by_other
        // guard here: the legacy verb name is ours, and its command
        // legitimately points at the old exe basename.)
        for key in legacy_context_menu_keys() {
            // Best-effort: delete directly instead of query+delete
            // (halves the reg.exe spawns; an absent key just fails
            // the delete, which is ignored here).
            let _ = reg(&["delete", &format!("HKCU\\{key}"), "/f"]);
        }
        let mut ok = true;
        for key in context_menu_keys() {
            let base = format!("HKCU\\{key}");
            if verb_owned_by_other(&base, exe) {
                ok = false;
                continue;
            }
            // "%V\." so a drive root (C:\) does not escape the closing
            // quote and mangle the argument.
            let placeholder = if key.contains("Background") { "%V\\." } else { "%1" };
            let command = command_for(exe, placeholder);
            // Quoted: an exe path with spaces must stay one token.
            let icon = format!("\"{exe}\",0");
            ok = reg(&["add", &base, "/ve", "/d", LABEL, "/f"]) && ok;
            ok = reg(&["add", &base, "/v", "Icon", "/d", &icon, "/f"]) && ok;
            ok = reg(&["add", &format!("{base}\\command"), "/ve", "/d", &command, "/f"]) && ok;
        }
        json!({ "ok": ok })
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        json!({ "ok": false, "reason": "not-windows" })
    }
}

pub fn unregister() -> Value {
    #[cfg(windows)]
    {
        let mut ok = true;
        for key in context_menu_keys() {
            // Absent is fine (partial registration / manual delete):
            // failing here used to leave opt-out unsaved and the
            // next launch re-registered against the user's intent.
            ok = reg_delete_if_present(&format!("HKCU\\{key}")) && ok;
        }
        // The legacy verb goes too (absent is fine, present but
        // undeletable is a failure the caller should hear about).
        for key in legacy_context_menu_keys() {
            ok = reg_delete_if_present(&format!("HKCU\\{key}")) && ok;
        }
        json!({ "ok": ok })
    }
    #[cfg(not(windows))]
    {
        json!({ "ok": false, "reason": "not-windows" })
    }
}

pub fn is_registered() -> bool {
    #[cfg(windows)]
    {
        reg(&[
            "query",
            &format!(
                "HKCU\\Software\\Classes\\SystemFileAssociations\\.zip\\shell\\{VERB}\\command"
            ),
            "/ve",
        ])
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_cover_exts_and_folders() {
        let keys = context_menu_keys();
        assert_eq!(keys.len(), EXTS.len() + 2);
        assert!(keys.iter().any(|k| k.contains(".7z")));
        assert!(keys.iter().any(|k| k.contains("Directory\\Background")));
    }

    #[test]
    fn command_quoting() {
        assert_eq!(
            command_for("C:\\Apps\\viewshelf.exe", "%1"),
            "\"C:\\Apps\\viewshelf.exe\" \"%1\""
        );
    }

    #[test]
    fn keys_use_new_verb_and_legacy_keys_use_old() {
        let keys = context_menu_keys();
        assert!(keys.iter().all(|k| k.ends_with("\\ViewShelfOpen")));
        let legacy = legacy_context_menu_keys();
        assert_eq!(legacy.len(), keys.len());
        assert!(legacy.iter().all(|k| k.ends_with("\\ComicViewerOpen")));
        // Same locations, only the verb differs.
        for (new, old) in keys.iter().zip(legacy.iter()) {
            assert_eq!(
                new.replace("ViewShelfOpen", "ComicViewerOpen"),
                *old
            );
        }
        assert_eq!(LABEL, "ViewShelf로 열기");
    }
}

/// The command currently registered for archives, if any. The
/// registry is the source of truth for registration state.
pub fn registered_command() -> Option<String> {
    #[cfg(windows)]
    {
        reg_query_default(&format!(
            "HKCU\\Software\\Classes\\SystemFileAssociations\\.zip\\shell\\{VERB}\\command"
        ))
    }
    #[cfg(not(windows))]
    {
        None
    }
}
