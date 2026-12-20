//! Drop screenshots: PNG files in %APPDATA%\RobloxAccountManager\drops\, newest 500 kept.
//!
//! CONTRACT: `dir()`, `save(png, ts, user_id) -> file name`, command `drop_image {file}` -> data URL.

use std::path::{Path, PathBuf};

pub const KEEP: usize = 500;

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("RobloxAccountManager").join("drops")
}

/// Writes `png` into `dir` as "<ts>-<user_id>[-n].png", then deletes the oldest PNGs beyond KEEP.
/// Returns the file name (no path).
pub fn save_in(_dir: &Path, _png: &[u8], _ts: u64, _user_id: u64) -> Result<String, String> {
    todo!("shots agent")
}

pub fn save(png: &[u8], ts: u64, user_id: u64) -> Result<String, String> {
    save_in(&dir(), png, ts, user_id)
}

/// Deletes the oldest *.png files in `dir` until at most `keep` are left.
pub fn prune(_dir: &Path, _keep: usize) {
    todo!("shots agent")
}

/// Bytes of a screenshot by file name; rejects anything that isn't a plain "<digits>-<digits>[-n].png" name.
pub fn read_in(_dir: &Path, _file: &str) -> Result<Vec<u8>, String> {
    todo!("shots agent")
}

/// "data:image/png;base64,…" for the UI (CSP img-src allows data:).
#[tauri::command]
pub fn drop_image(file: String) -> Result<String, String> {
    use base64::Engine;
    let b = read_in(&dir(), &file)?;
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)))
}
