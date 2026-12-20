//! Encrypted account store. Byte-compatible with the Python store.py:
//! file = DPAPI( {"v":2,"salt":b64,"data":<Fernet token>} ), key = scrypt(N=2^15,r=8,p=1).

use base64::{engine::general_purpose::{STANDARD, URL_SAFE}, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Account {
    pub user_id: u64,
    pub name: String,
    pub display_name: String,
    pub cookie: String,
    /// "" = no group.
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub note: String,
    /// Hex like "#a855f7", or "".
    #[serde(default)]
    pub color: String,
}

// Hand-written so a stray {:?} can never print the cookie.
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("user_id", &self.user_id)
            .field("name", &self.name)
            .field("display_name", &self.display_name)
            .field("cookie", &"<hidden>")
            .field("group", &self.group)
            .field("note", &self.note)
            .field("color", &self.color)
            .finish()
    }
}

#[derive(Debug)]
pub enum StoreError {
    WrongPassword,
    Other(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::WrongPassword => write!(f, "wrong password"),
            StoreError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for StoreError {}

fn other<E: std::fmt::Display>(ctx: &str) -> impl FnOnce(E) -> StoreError + '_ {
    // Only the error's own message (io / json structural), never data being processed.
    move |e| StoreError::Other(format!("{ctx}: {e}"))
}

pub fn accounts_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("RobloxAccountManager").join("accounts.dat")
}

#[cfg(windows)]
fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>, StoreError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let len = u32::try_from(data.len()).map_err(|_| StoreError::Other("data too large".into()))?;
    let src = CRYPT_INTEGER_BLOB { cbData: len, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: src points to live `data`; out is filled by the OS and freed with LocalFree below.
    let ok = unsafe {
        if protect {
            CryptProtectData(&src, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&src, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 {
        let code = std::io::Error::last_os_error();
        return Err(StoreError::Other(format!("DPAPI failed: {code}")));
    }
    // SAFETY: on success pbData points to cbData bytes allocated by the OS.
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Ok(v)
}

#[cfg(not(windows))]
fn dpapi(_: &[u8], _: bool) -> Result<Vec<u8>, StoreError> {
    Err(StoreError::Other("DPAPI requires Windows".into()))
}

pub fn protect(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    dpapi(data, true)
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    dpapi(data, false)
}

fn fernet(password: &str, salt: &[u8]) -> Result<fernet::Fernet, StoreError> {
    let params = scrypt::Params::new(15, 8, 1, 32).map_err(other("scrypt params"))?;
    let mut key = [0u8; 32];
    scrypt::scrypt(password.as_bytes(), salt, &params, &mut key).map_err(other("scrypt"))?;
    fernet::Fernet::new(&URL_SAFE.encode(key)).ok_or_else(|| StoreError::Other("bad key".into()))
}

fn read_doc(path: &Path) -> Result<serde_json::Value, StoreError> {
    let raw = std::fs::read(path).map_err(other("read accounts file"))?;
    let plain = unprotect(&raw)?;
    serde_json::from_slice(&plain).map_err(|_| StoreError::Other("accounts file is corrupt".into()))
}

pub fn needs_setup(path: &Path) -> bool {
    if !path.exists() {
        return true;
    }
    matches!(read_doc(path), Ok(serde_json::Value::Array(_)))
}

pub fn load_accounts(password: &str, path: &Path) -> Result<Vec<Account>, StoreError> {
    if !path.exists() {
        return Ok(vec![]);
    }
    let doc = read_doc(path)?;
    let corrupt = || StoreError::Other("accounts file is corrupt".into());
    if doc.is_array() {
        // v1 file (DPAPI only): any password accepted; next save writes v2.
        return serde_json::from_value(doc).map_err(|_| corrupt());
    }
    let salt = STANDARD.decode(doc["salt"].as_str().ok_or_else(corrupt)?).map_err(|_| corrupt())?;
    let token = doc["data"].as_str().ok_or_else(corrupt)?;
    let plain = fernet(password, &salt)?.decrypt(token).map_err(|_| StoreError::WrongPassword)?;
    serde_json::from_slice(&plain).map_err(|_| corrupt())
}

/// `accounts.dat.bak`: the previous file, kept by save_accounts.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut bak = path.as_os_str().to_owned();
    bak.push(".bak");
    PathBuf::from(bak)
}

pub fn save_accounts(accounts: &[Account], password: &str, path: &Path) -> Result<(), StoreError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(other("create dir"))?;
    }
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let json = serde_json::to_vec(accounts).map_err(other("serialize"))?;
    let data = fernet(password, &salt)?.encrypt(&json);
    let doc = serde_json::json!({"v": 2, "salt": STANDARD.encode(salt), "data": data});
    let blob = protect(doc.to_string().as_bytes())?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut f = std::fs::File::create(&tmp).map_err(other("create temp file"))?;
    f.write_all(&blob).map_err(other("write"))?;
    f.flush().map_err(other("flush"))?;
    f.sync_all().map_err(other("sync"))?; // else power loss can leave an empty file after rename
    drop(f);
    // keep the last good file: a bad save (bug, AV) can then be undone by hand. Best effort.
    if path.exists() {
        let _ = std::fs::copy(path, backup_path(path));
    }
    std::fs::rename(&tmp, path).map_err(other("replace accounts file"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_cookie() {
        let a = Account { cookie: "SECRETCOOKIE".into(), ..Default::default() };
        assert!(!format!("{a:?}").contains("SECRETCOOKIE"));
    }

    fn tmp_path() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ram_store_{:016x}", OsRng.next_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("accounts.dat")
    }

    fn sample() -> Vec<Account> {
        vec![
            Account { user_id: 1, name: "a".into(), display_name: "Aa".into(), cookie: "SECRETCOOKIE_abc123".into(), group: "main".into(), note: "n".into(), color: "#a855f7".into() },
            Account { user_id: 2, name: "b".into(), display_name: "Bb".into(), cookie: "SECRETCOOKIE_def456".into(), ..Default::default() },
        ]
    }

    #[test]
    fn account_json_without_new_keys() {
        let a: Account = serde_json::from_str(r#"{"user_id":1,"name":"a","display_name":"A","cookie":"c"}"#).unwrap();
        assert_eq!((a.group.as_str(), a.note.as_str(), a.color.as_str()), ("", "", ""));
    }

    #[test]
    fn roundtrip_and_flags() {
        let p = tmp_path();
        assert!(needs_setup(&p));
        assert_eq!(load_accounts("x", &p).unwrap(), vec![]);
        save_accounts(&sample(), "pw", &p).unwrap();
        assert!(!needs_setup(&p));
        assert_eq!(load_accounts("pw", &p).unwrap(), sample());
        let raw = std::fs::read(&p).unwrap();
        assert!(!raw.windows(10).any(|w| w == b"SECRETCOOK"));
        assert!(!p.with_extension("dat.tmp").exists());
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn wrong_password() {
        let p = tmp_path();
        save_accounts(&sample(), "pw", &p).unwrap();
        assert!(matches!(load_accounts("nope", &p), Err(StoreError::WrongPassword)));
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn keeps_previous_as_bak() {
        let p = tmp_path();
        save_accounts(&sample()[..1], "pw", &p).unwrap();
        assert!(!p.with_extension("dat.bak").exists());
        save_accounts(&sample(), "pw", &p).unwrap();
        assert_eq!(load_accounts("pw", &p.with_extension("dat.bak")).unwrap(), sample()[..1].to_vec());
        assert_eq!(load_accounts("pw", &p).unwrap(), sample());
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn v1_file() {
        let p = tmp_path();
        let blob = protect(&serde_json::to_vec(&sample()).unwrap()).unwrap();
        std::fs::write(&p, blob).unwrap();
        assert!(needs_setup(&p));
        assert_eq!(load_accounts("anything", &p).unwrap(), sample());
        save_accounts(&sample(), "new", &p).unwrap();
        assert!(!needs_setup(&p));
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    // Cross-check with the Python app: PY_COMPAT_FILE = a v2 file written by store.py
    // with password "pw-compat-123" holding one account named "py".
    #[test]
    fn python_file() {
        let Ok(p) = std::env::var("PY_COMPAT_FILE") else { return };
        let accts = load_accounts("pw-compat-123", std::path::Path::new(&p)).unwrap();
        assert_eq!(accts.len(), 1);
        assert_eq!(accts[0].name, "py");
    }
}
