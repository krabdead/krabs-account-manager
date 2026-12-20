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
pub fn save_in(dir: &Path, png: &[u8], ts: u64, user_id: u64) -> Result<String, String> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|e| format!("shot dir: {e}"))?;
    for n in 0.. {
        let name = if n == 0 { format!("{ts}-{user_id}.png") } else { format!("{ts}-{user_id}-{n}.png") };
        // create_new: never overwrite an existing shot
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Ok(mut f) => {
                f.write_all(png).map_err(|e| format!("shot write: {e}"))?;
                prune(dir, KEEP);
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("shot write: {e}")),
        }
    }
    unreachable!()
}

pub fn save(png: &[u8], ts: u64, user_id: u64) -> Result<String, String> {
    save_in(&dir(), png, ts, user_id)
}

/// Deletes the oldest *.png files in `dir` until at most `keep` are left.
pub fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<(std::time::SystemTime, std::ffi::OsString, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png") && e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.file_name(), e.path()))
        .collect();
    if v.len() <= keep {
        return;
    }
    v.sort();
    for (_, _, p) in &v[..v.len() - keep] {
        let _ = std::fs::remove_file(p);
    }
}

fn valid_name(file: &str) -> bool {
    let Some(stem) = file.strip_suffix(".png") else { return false };
    let parts: Vec<&str> = stem.split('-').collect();
    (parts.len() == 2 || parts.len() == 3)
        && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Bytes of a screenshot by file name; rejects anything that isn't a plain "<digits>-<digits>[-n].png" name.
pub fn read_in(dir: &Path, file: &str) -> Result<Vec<u8>, String> {
    if !valid_name(file) {
        return Err("bad file name".into());
    }
    let p = dir.join(file);
    let len = std::fs::metadata(&p).map_err(|_| "shot not found".to_string())?.len();
    if len > 20 * 1024 * 1024 {
        return Err("shot too large".into());
    }
    std::fs::read(&p).map_err(|_| "shot not readable".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shots-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn roundtrip_and_collision() {
        let d = tmp("rt");
        assert_eq!(save_in(&d, b"a", 10, 5).unwrap(), "10-5.png");
        assert_eq!(save_in(&d, b"b", 10, 5).unwrap(), "10-5-1.png");
        assert_eq!(save_in(&d, b"c", 10, 5).unwrap(), "10-5-2.png");
        assert_eq!(read_in(&d, "10-5.png").unwrap(), b"a");
        assert_eq!(read_in(&d, "10-5-1.png").unwrap(), b"b");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn prune_keeps_newest() {
        let d = tmp("pr");
        std::fs::create_dir_all(&d).unwrap();
        for i in 1..=5 {
            std::fs::write(d.join(format!("{i}-1.png")), b"x").unwrap();
        }
        std::fs::write(d.join("note.txt"), b"x").unwrap();
        std::fs::create_dir(d.join("sub.png")).unwrap();
        prune(&d, 2);
        let mut left: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into()).collect();
        left.sort();
        // equal mtimes possible: name tie-break keeps the highest names
        assert_eq!(left.len(), 4);
        assert!(left.contains(&"note.txt".to_string()) && left.contains(&"sub.png".to_string()));
        assert!(left.contains(&"5-1.png".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn bad_names_rejected() {
        let d = tmp("bad");
        for n in ["../x.png", "a.png", "1-2.png.exe", "C:\\x\\1-2.png", "", "1.png", "1-2-3-4.png", "1--2.png", "..\\1-2.png"] {
            assert!(read_in(&d, n).is_err(), "{n}");
        }
        assert!(valid_name("1-2.png") && valid_name("1-2-3.png"));
    }
}

/// "data:image/png;base64,…" for the UI (CSP img-src allows data:).
#[tauri::command]
pub fn drop_image(file: String) -> Result<String, String> {
    use base64::Engine;
    let b = read_in(&dir(), &file)?;
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)))
}
