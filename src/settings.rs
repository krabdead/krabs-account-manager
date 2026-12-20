//! App settings: plain JSON next to accounts.dat (not secret).

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub auto_arrange: bool,
    pub last_place: String,
    pub games: Vec<SavedGame>,
    pub auto_rejoin: bool,
    /// Empty = all launched accounts.
    pub rejoin_accounts: Vec<u64>,
    pub private_servers: Vec<PrivateServer>,
    pub hotkeys: Vec<HotkeyBinding>,
    /// Known group names, ordered.
    pub groups: Vec<String>,
    /// "" = default (obsidian).
    pub theme: String,
    pub darker: bool,
}

pub const THEMES: [&str; 6] = ["", "obsidian", "crimson", "ocean", "emerald", "gold"];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PrivateServer {
    pub name: String,
    pub link: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct HotkeyBinding {
    pub action: String,
    /// e.g. "Ctrl+Alt+Right"; empty = unbound.
    pub keys: String,
}

pub fn default_hotkeys() -> Vec<HotkeyBinding> {
    [("next_page", "Ctrl+Alt+Right"), ("prev_page", "Ctrl+Alt+Left"), ("focus_next", "Ctrl+Alt+Down"), ("close_all", "")]
        .into_iter()
        .map(|(a, k)| HotkeyBinding { action: a.into(), keys: k.into() })
        .collect()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            auto_arrange: false,
            last_place: String::new(),
            games: vec![],
            auto_rejoin: false,
            rejoin_accounts: vec![],
            private_servers: vec![],
            hotkeys: default_hotkeys(),
            groups: vec![],
            theme: String::new(),
            darker: false,
        }
    }
}

const MAX_LIST: usize = 50;

/// Trim, drop empty/duplicate entries, cap lists at 50.
pub fn clean(s: &mut Settings) {
    fn dedup<T>(v: &mut Vec<T>, key: impl Fn(&mut T) -> &mut String) {
        let mut seen = std::collections::HashSet::new();
        v.retain_mut(|x| {
            let k = key(x);
            *k = k.trim().to_string();
            !k.is_empty() && seen.insert(k.to_lowercase())
        });
        v.truncate(MAX_LIST);
    }
    for g in &mut s.games {
        g.place = g.place.trim().to_string();
    }
    dedup(&mut s.games, |g| &mut g.name);
    s.games.retain(|g| !g.place.is_empty());
    for p in &mut s.private_servers {
        p.link = p.link.trim().to_string();
    }
    dedup(&mut s.private_servers, |p| &mut p.name);
    s.private_servers.retain(|p| !p.link.is_empty());
    s.groups.iter_mut().for_each(|g| *g = g.trim().to_string());
    let mut seen = std::collections::HashSet::new();
    s.groups.retain(|g| !g.is_empty() && seen.insert(g.to_lowercase()));
    s.groups.truncate(MAX_LIST);
    s.rejoin_accounts.sort_unstable();
    s.rejoin_accounts.dedup();
    for h in &mut s.hotkeys {
        h.keys = h.keys.trim().to_string();
    }
    s.hotkeys.retain(|h| !h.action.trim().is_empty());
    if !THEMES.contains(&s.theme.as_str()) {
        s.theme.clear();
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SavedGame {
    pub name: String,
    /// Place ID or game link text, parsed at launch.
    pub place: String,
}

pub fn settings_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("RobloxAccountManager").join("settings.json")
}

/// Missing or corrupt file gives defaults; settings are not worth failing over.
pub fn load(path: &Path) -> Settings {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings, path: &Path) -> Result<(), String> {
    fn err(ctx: &'static str) -> impl Fn(std::io::Error) -> String {
        move |e| format!("{ctx}: {e}")
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err("create dir"))?;
    }
    let json = serde_json::to_vec_pretty(s).map_err(|e| format!("serialize: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp).map_err(err("create tmp"))?;
    f.write_all(&json).map_err(err("write"))?;
    f.sync_all().map_err(err("sync"))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(err("rename"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir() -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("ram-settings-{}-{n}", std::process::id()))
    }

    #[test]
    fn missing_is_default() {
        assert_eq!(load(&tmp_dir().join("nope.json")), Settings::default());
    }

    #[test]
    fn roundtrip() {
        let p = tmp_dir().join("sub").join("settings.json");
        let s = Settings {
            auto_arrange: true,
            last_place: "123".into(),
            games: vec![SavedGame { name: "Fav".into(), place: "https://www.roblox.com/games/1/x".into() }],
            auto_rejoin: true,
            rejoin_accounts: vec![5, 7],
            private_servers: vec![PrivateServer { name: "PS".into(), link: "https://roblox.com/games/1?privateServerLinkCode=1".into() }],
            groups: vec!["main".into()],
            ..Default::default()
        };
        save(&s, &p).unwrap();
        assert_eq!(load(&p), s);
        std::fs::remove_dir_all(p.parent().unwrap().parent().unwrap()).ok();
    }

    #[test]
    fn old_file_without_games() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.json");
        std::fs::write(&p, r#"{"auto_arrange":true,"last_place":"9"}"#).unwrap();
        let s = load(&p);
        assert!(s.games.is_empty() && s.last_place == "9");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn old_file_gets_new_defaults() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.json");
        std::fs::write(&p, r#"{"auto_arrange":true,"last_place":"9","games":[{"name":"a","place":"1"}]}"#).unwrap();
        let s = load(&p);
        assert!(!s.auto_rejoin && s.groups.is_empty() && s.private_servers.is_empty());
        assert_eq!(s.hotkeys, default_hotkeys());
        assert_eq!(s.hotkeys[0].keys, "Ctrl+Alt+Right");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn clean_trims_dedups_caps() {
        let mut s = Settings {
            games: (0..60).map(|i| SavedGame { name: format!(" g{i} "), place: "1".into() }).collect(),
            private_servers: vec![
                PrivateServer { name: " A ".into(), link: " l ".into() },
                PrivateServer { name: "a".into(), link: "l2".into() },
                PrivateServer { name: "".into(), link: "l3".into() },
            ],
            groups: vec![" main ".into(), "".into(), "Main".into(), "alts".into()],
            ..Default::default()
        };
        s.games.push(SavedGame { name: "x".into(), place: "  ".into() });
        clean(&mut s);
        assert_eq!(s.games.len(), 50);
        assert_eq!(s.games[0].name, "g0");
        assert_eq!(s.private_servers, vec![PrivateServer { name: "A".into(), link: "l".into() }]);
        assert_eq!(s.groups, vec!["main", "alts"]);
        s.theme = "ocean".into();
        clean(&mut s);
        assert_eq!(s.theme, "ocean");
        s.theme = "pink".into();
        clean(&mut s);
        assert_eq!(s.theme, "");
        assert!(!s.darker);
    }

    #[test]
    fn corrupt_and_partial() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.json");
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(load(&p), Settings::default());
        std::fs::write(&p, r#"{"auto_arrange":true,"extra":1}"#).unwrap();
        assert_eq!(load(&p), Settings { auto_arrange: true, ..Default::default() });
        std::fs::remove_dir_all(&d).ok();
    }
}
