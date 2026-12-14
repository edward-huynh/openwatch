//! Where the collector's address and token come from, and where they are saved.
//!
//! Order: `OPS_URL` + `OPS_TOKEN` in the environment; otherwise the address from
//! `~/.config/openwatch/config.json` and the token from the macOS Keychain (service `openwatch`; an entry saved under the old service name `com.viewix.ops` is still read). On other
//! systems there is no Keychain here, so the token is kept in that file (mode 600). A token written in the file by an
//! earlier version is still read.

use serde::{Deserialize, Serialize};
use std::{env, fs, path::PathBuf};

#[derive(Debug, Clone)]
pub struct Config {
    /// The collector's base URL including its prefix, for example `https://ops.example.com/ops-api`.
    pub url: String,
    pub token: String,
}

/// How the window looks. Kept in its own small file so that clearing the connection does not reset it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    /// Follows macOS (applied when the app starts and when this is chosen).
    System,
}

impl Appearance {
    fn word(self) -> &'static str {
        match self {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
            Appearance::System => "system",
        }
    }
}

fn appearance_path() -> PathBuf {
    path().with_file_name("appearance")
}

pub fn appearance() -> Appearance {
    match fs::read_to_string(appearance_path()).unwrap_or_default().trim() {
        "light" => Appearance::Light,
        "system" => Appearance::System,
        _ => Appearance::Dark,
    }
}

pub fn set_appearance(value: Appearance) -> Result<(), String> {
    let file = appearance_path();
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Không tạo được {}: {e}", dir.display()))?;
    }
    fs::write(&file, value.word()).map_err(|e| format!("Không ghi được {}: {e}", file.display()))
}

const ADMIN_ACCOUNT: &str = "admin-token";

/// The second token, the one that lets the app change things on the server (clean unused images). Environment first,
/// then the Keychain. Kept apart from the reading token so a copy of that one cannot change anything.
pub fn admin_token() -> Option<String> {
    env::var("OPS_ADMIN_TOKEN").ok().filter(|t| !t.trim().is_empty()).or_else(|| secret::get_account(ADMIN_ACCOUNT)).filter(|t| !t.trim().is_empty())
}

pub fn set_admin_token(token: &str) -> Result<(), String> {
    let token = token.trim();
    if token.len() < 16 {
        return Err("Token thao tác phải từ 16 ký tự (OPS_ADMIN_TOKEN trong deploy/.env).".into());
    }
    secret::set_account(ADMIN_ACCOUNT, token).map_err(|_| "Không ghi được vào Keychain.".to_string())
}

pub fn clear_admin_token() {
    secret::delete_account(ADMIN_ACCOUNT);
}

fn last_page_path() -> PathBuf {
    path().with_file_name("page")
}

/// The number of the page open when the app was closed (its place in the sidebar order), if one was saved.
pub fn last_page() -> Option<usize> {
    fs::read_to_string(last_page_path()).ok()?.trim().parse().ok()
}

pub fn set_last_page(index: usize) {
    // Not worth a message when it fails: the app just opens on the overview next time.
    let file = last_page_path();
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(file, index.to_string());
}

fn notifications_path() -> PathBuf {
    path().with_file_name("notifications")
}

/// Whether a new alert pops up a macOS notification. On unless the file says `off`.
pub fn notifications() -> bool {
    fs::read_to_string(notifications_path()).unwrap_or_default().trim() != "off"
}

pub fn set_notifications(on: bool) -> Result<(), String> {
    let file = notifications_path();
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Không tạo được {}: {e}", dir.display()))?;
    }
    fs::write(&file, if on { "on" } else { "off" }).map_err(|e| format!("Không ghi được {}: {e}", file.display()))
}

#[derive(Serialize, Deserialize, Default)]
struct FileConfig {
    #[serde(default)]
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
}

const SERVICE: &str = "openwatch";
#[cfg(target_os = "macos")]
const LEGACY_SERVICE: &str = "com.viewix.ops";
const ACCOUNT: &str = "collector-token";

/// `Ok(None)` when nothing is configured yet; `Err` when something is configured but wrong.
pub fn load() -> Result<Option<Config>, String> {
    if let (Ok(url), Ok(token)) = (env::var("OPS_URL"), env::var("OPS_TOKEN")) {
        return normalize(&url, &token).map(Some);
    }
    let file = read_file();
    if file.url.trim().is_empty() {
        return Ok(None);
    }
    let token = secret::get().or(file.token).unwrap_or_default();
    if token.trim().is_empty() {
        return Ok(None); // an address without a token is still "not configured"
    }
    normalize(&file.url, &token).map(Some)
}

/// What the form shows as the saved address.
pub fn saved_url() -> String {
    env::var("OPS_URL").ok().filter(|u| !u.trim().is_empty()).unwrap_or_else(|| read_file().url)
}

pub fn save(url: &str, token: &str) -> Result<Config, String> {
    let config = normalize(url, token)?;
    let in_file = secret::set(&config.token).is_err();
    write_file(&FileConfig { url: config.url.clone(), token: in_file.then(|| config.token.clone()) })?;
    Ok(config)
}

pub fn clear() -> Result<(), String> {
    secret::delete();
    match fs::remove_file(path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Không xoá được {}: {e}", path().display())),
    }
}

/// Where the token is kept, in words, for the form.
pub fn token_home() -> &'static str {
    if cfg!(target_os = "macos") {
        "Token được lưu trong Keychain của macOS."
    } else {
        "Token được lưu trong file cấu hình (quyền 600)."
    }
}

pub fn path() -> PathBuf {
    let home = PathBuf::from(env::var("HOME").unwrap_or_default()).join(".config");
    let new = home.join("openwatch");
    // Settings kept by the first versions live in the old folder; keep using it until the new one exists.
    let old = home.join("viewix-ops");
    (if !new.exists() && old.exists() { old } else { new }).join("config.json")
}

fn read_file() -> FileConfig {
    fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write_file(config: &FileConfig) -> Result<(), String> {
    let path = path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Không tạo được {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("Không ghi được {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn normalize(url: &str, token: &str) -> Result<Config, String> {
    let url = url.trim().trim_end_matches('/').to_string();
    let token = token.trim().to_string();
    if url.is_empty() {
        return Err("Địa chỉ collector đang trống.".into());
    }
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")) {
        return Err("Địa chỉ phải bắt đầu bằng https:// (http chỉ chấp nhận cho localhost).".into());
    }
    if token.is_empty() {
        return Err("Token đang trống.".into());
    }
    Ok(Config { url, token })
}

#[cfg(target_os = "macos")]
mod secret {
    use super::{ACCOUNT, SERVICE};
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    pub fn get() -> Option<String> {
        get_account(ACCOUNT)
    }
    pub fn set(token: &str) -> Result<(), ()> {
        set_generic_password(SERVICE, ACCOUNT, token.as_bytes()).map_err(|_| ())
    }
    pub fn delete() {
        delete_account(ACCOUNT);
    }
    pub fn get_account(account: &str) -> Option<String> {
        let bytes = get_generic_password(SERVICE, account).or_else(|_| get_generic_password(super::LEGACY_SERVICE, account)).ok()?;
        String::from_utf8(bytes).ok()
    }
    pub fn set_account(account: &str, token: &str) -> Result<(), ()> {
        set_generic_password(SERVICE, account, token.as_bytes()).map_err(|_| ())
    }
    pub fn delete_account(account: &str) {
        let _ = delete_generic_password(SERVICE, account);
        let _ = delete_generic_password(super::LEGACY_SERVICE, account);
    }
}

#[cfg(not(target_os = "macos"))]
mod secret {
    pub fn get() -> Option<String> {
        None
    }
    pub fn set(_: &str) -> Result<(), ()> {
        Err(())
    }
    pub fn delete() {}
    pub fn get_account(_: &str) -> Option<String> {
        None
    }
    pub fn set_account(_: &str, _: &str) -> Result<(), ()> {
        Err(())
    }
    pub fn delete_account(_: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_requires_https() {
        assert_eq!(normalize(" https://ops.example.com/ops-api/ ", " tok ").unwrap().url, "https://ops.example.com/ops-api");
        assert!(normalize("http://ops.example.com", "t").is_err());
        assert!(normalize("http://127.0.0.1:9299", "t").is_ok());
        assert!(normalize("https://x", "  ").is_err());
        assert!(normalize("", "t").is_err());
    }

    #[test]
    fn an_old_file_with_a_token_still_parses() {
        let f: FileConfig = serde_json::from_str(r#"{"url":"https://a/ops-api","token":"abc"}"#).unwrap();
        assert_eq!(f.token.as_deref(), Some("abc"));
        let g: FileConfig = serde_json::from_str(r#"{"url":"https://a/ops-api"}"#).unwrap();
        assert!(g.token.is_none());
    }

    #[test]
    fn the_token_is_not_written_when_the_keychain_holds_it() {
        let text = serde_json::to_string(&FileConfig { url: "https://a".into(), token: None }).unwrap();
        assert!(!text.contains("token"));
    }
}
