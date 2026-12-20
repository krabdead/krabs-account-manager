//! Drop screenshots: PNG files in %APPDATA%\RobloxAccountManager\drops\, newest 500 kept.
//!
//! CONTRACT: `dir()`, `save(png, ts, user_id) -> file name`, command `drop_image {file}` -> data URL.

use std::path::{Path, PathBuf};

pub const KEEP: usize = 500;

/// None when %APPDATA% is unset: never fall back to the working directory.
pub fn try_dir() -> Result<PathBuf, String> {
    std::env::var_os("APPDATA")
        .map(|b| PathBuf::from(b).join("RobloxAccountManager").join("drops"))
        .ok_or_else(|| "APPDATA is not set, can't save shots".to_string())
}

/// For callers that only delete/list: empty path (matches nothing) when APPDATA is unset.
pub fn dir() -> PathBuf {
    try_dir().unwrap_or_default()
}

/// Writes `png` into `dir` as "<ts>-<user_id>[-n].png" (tmp file, then rename, so a failed write leaves no
/// half file), then deletes the oldest PNGs beyond KEEP, never the one just written. Returns the file name (no path).
pub fn save_in(dir: &Path, png: &[u8], ts: u64, user_id: u64) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("shot dir: {e}"))?;
    for n in 0.. {
        let name = if n == 0 { format!("{ts}-{user_id}.png") } else { format!("{ts}-{user_id}-{n}.png") };
        let dest = dir.join(&name);
        if dest.exists() {
            continue; // never overwrite an existing shot
        }
        let tmp = dir.join(format!("{name}.tmp"));
        let r = std::fs::write(&tmp, png).and_then(|_| std::fs::rename(&tmp, &dest));
        if let Err(e) = r {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("shot write: {e}"));
        }
        // read_dir of ~500 files per hit is slow: prune on the 1st save, then every 20th (folder may hold KEEP+19)
        static SAVES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
            prune_except(dir, KEEP, Some(&name));
        }
        return Ok(name);
    }
    unreachable!()
}

pub fn save(png: &[u8], ts: u64, user_id: u64) -> Result<String, String> {
    save_in(&try_dir()?, png, ts, user_id)
}

/// Deletes the oldest *.png files in `dir` until at most `keep` are left.
pub fn prune(dir: &Path, keep: usize) {
    prune_except(dir, keep, None)
}

fn prune_except(dir: &Path, keep: usize, skip: Option<&str>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<(std::time::SystemTime, std::ffi::OsString, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png") && e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.file_name(), e.path()))
        .collect();
    if v.len() <= keep {
        return;
    }
    let excess = v.len() - keep;
    v.sort();
    v.retain(|(_, n, _)| Some(n.to_string_lossy().as_ref()) != skip);
    for (_, _, p) in v.iter().take(excess) {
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
    fn prune_spares_new_file() {
        let d = tmp("sp");
        std::fs::create_dir_all(&d).unwrap();
        for i in 2..=4 {
            std::fs::write(d.join(format!("{i}-1.png")), b"x").unwrap();
        }
        // "1-1.png" sorts oldest (equal mtimes) but is the one just written
        std::fs::write(d.join("1-1.png"), b"x").unwrap();
        prune_except(&d, 2, Some("1-1.png"));
        assert!(d.join("1-1.png").exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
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
    let b = read_in(&try_dir()?, &file)?;
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)))
}
