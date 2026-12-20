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
    pub presets: Vec<Preset>,
    /// Seconds between launching accounts (clamped 10..=120).
    pub launch_delay_secs: u32,
    pub start_with_windows: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    /// Mute + lower the priority of Roblox windows that aren't in front.
    pub quiet_background: bool,
    /// Games page: games whose windows are OCR-scanned for rare-drop keywords.
    pub game_watches: Vec<GameWatch>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct GameWatch {
    pub place_id: u64,
    pub name: String,
    pub keywords: Vec<String>,
    pub enabled: bool,
}

/// Anime Pixel Legends (root place of universe 10774764208).
pub const APL_PLACE: u64 = 127888232241302;

pub fn default_watches() -> Vec<GameWatch> {
    let kw = ["Mythic", "Secret", "Divine", "Legendary", "Shiny"];
    vec![GameWatch { place_id: APL_PLACE, name: "Anime Pixel Legends".into(), keywords: kw.map(String::from).to_vec(), enabled: true }]
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub user_ids: Vec<u64>,
    pub place: String,
    pub same_server: bool,
    pub follow: String,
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
    [("next_page", "Ctrl+Alt+Right"), ("prev_page", "Ctrl+Alt+Left"), ("focus_next", "Ctrl+Alt+Down"), ("close_all", ""), ("toggle_switcher", "")]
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
            presets: vec![],
            launch_delay_secs: 18,
            start_with_windows: false,
            start_minimized: false,
            close_to_tray: false,
            quiet_background: false,
            game_watches: default_watches(),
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
    for p in &mut s.presets {
        p.user_ids.sort_unstable();
        p.user_ids.dedup();
        p.place = p.place.trim().chars().take(300).collect();
        p.follow = p.follow.trim().chars().take(300).collect();
    }
    let mut seen = std::collections::HashSet::new();
    s.presets.retain_mut(|p| {
        p.name = p.name.trim().to_string();
        !p.name.is_empty() && seen.insert(p.name.to_lowercase())
    });
    s.presets.truncate(30);
    s.launch_delay_secs = s.launch_delay_secs.clamp(10, 120);
    let mut seen = std::collections::HashSet::new();
    s.game_watches.retain(|w| w.place_id != 0 && seen.insert(w.place_id));
    s.game_watches.truncate(20);
    for w in &mut s.game_watches {
        w.name = w.name.trim().chars().take(60).collect();
        for k in &mut w.keywords {
            *k = k.trim().chars().take(40).collect::<String>().trim_end().to_string();
        }
        let mut seen = std::collections::HashSet::new();
        w.keywords.retain(|k| !k.is_empty() && seen.insert(k.to_lowercase()));
        w.keywords.truncate(30);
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
        assert!(s.presets.is_empty() && s.launch_delay_secs == 18);
        assert!(!s.start_with_windows && !s.start_minimized && !s.close_to_tray);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn clean_presets_and_delay() {
        let pr = |n: &str| Preset { name: n.into(), user_ids: vec![3, 1, 3], place: format!(" {} ", "x".repeat(400)), ..Default::default() };
        let mut s = Settings { presets: vec![pr(" A "), pr("a"), pr(" ")], launch_delay_secs: 1, ..Default::default() };
        s.presets.extend((0..40).map(|i| pr(&format!("p{i}"))));
        clean(&mut s);
        assert_eq!(s.presets.len(), 30);
        assert_eq!(s.presets[0].name, "A");
        assert_eq!(s.presets[0].user_ids, vec![1, 3]);
        assert_eq!(s.presets[0].place.len(), 300);
        assert_eq!(s.launch_delay_secs, 10);
        s.launch_delay_secs = 999;
        clean(&mut s);
        assert_eq!(s.launch_delay_secs, 120);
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
    fn clean_game_watches() {
        let w = |id: u64, kws: Vec<String>| GameWatch { place_id: id, name: format!("  g{id} "), keywords: kws, enabled: true };
        let mut kws: Vec<String> = vec![" Mythic ".into(), "mythic".into(), "  ".into(), "x".repeat(50)];
        kws.extend((0..40).map(|i| format!("k{i}")));
        let mut s = Settings { game_watches: vec![w(0, vec![]), w(5, kws), w(5, vec![])], ..Default::default() };
        s.game_watches.extend((10..40).map(|i| w(i, vec![])));
        clean(&mut s);
        assert_eq!(s.game_watches.len(), 20);
        let g = &s.game_watches[0];
        assert_eq!((g.place_id, g.name.as_str()), (5, "g5"));
        assert_eq!(g.keywords.len(), 30);
        assert_eq!(g.keywords[0], "Mythic");
        assert_eq!(g.keywords[1], "x".repeat(40));
        assert_eq!(s.game_watches[1].place_id, 10);
    }

    #[test]
    fn old_file_gets_default_watch() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.json");
        std::fs::write(&p, r#"{"auto_arrange":true}"#).unwrap();
        assert_eq!(load(&p).game_watches, default_watches());
        std::fs::write(&p, r#"{"game_watches":[]}"#).unwrap();
        assert!(load(&p).game_watches.is_empty()); // removing the default sticks
        std::fs::remove_dir_all(&d).ok();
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
