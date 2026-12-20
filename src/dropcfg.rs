//! Games page config: watched games, detection checklists, rarity tiers and Discord alerts.
//! Own file (drops.json next to settings.json) so the webhook never rides along in get_settings,
//! save_settings, export or import. The full webhook never goes back to the UI.
//!
//! CONTRACT (other modules and the UI rely on these names; do not rename):
//! - `current()` cached config; `store(cfg)` cleans, saves, updates the cache.
//! - commands: get_drop_config, save_drop_config {config}, set_discord_webhook {url}.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Kinds that can be sent to Discord.
pub const EVENTS: [&str; 5] = ["drop", "gave_up", "rejoin", "login_expired", "ended"];
/// Built-in sound names the UI can synthesize.
pub const SOUNDS: [&str; 5] = ["chime", "bell", "fanfare", "ping", "none"];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Item {
    /// Text to look for on screen, case-insensitive (trimmed, 1..=40 chars).
    pub text: String,
    /// Name of a tier in `DropConfig::tiers`; unknown names fall back to no tier ("").
    pub tier: String,
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Tier {
    pub name: String,
    /// "#rrggbb"
    pub color: String,
    /// one of SOUNDS
    pub sound: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct GameWatch {
    pub place_id: u64,
    pub name: String,
    pub enabled: bool,
    pub items: Vec<Item>,
    /// OCR lines containing any of these (case-insensitive) are skipped, e.g. reward-screen text.
    pub ignore: Vec<String>,
    /// Only alert when an item starts a line, alone or followed by a dash ("MYTHIC - RAID BOSS"), so sentences that
    /// merely mention the word don't count. The line above is then taken as the item's name.
    pub line_start: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct DropConfig {
    pub watches: Vec<GameWatch>,
    pub tiers: Vec<Tier>,
    /// Secret. Valid https Discord webhook URL or "".
    pub discord_webhook: String,
    /// Subset of EVENTS.
    pub discord_events: Vec<String>,
    /// APL ignore phrases, line-start rule and Limited tier were added once (so undoing them by hand sticks).
    #[serde(default)] // false for files saved before this field, not DropConfig::default()'s true
    pub apl_seeded: bool,
}

/// What the UI sees: the webhook only as set / not set.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PublicConfig {
    pub watches: Vec<GameWatch>,
    pub tiers: Vec<Tier>,
    pub discord_events: Vec<String>,
    pub discord_set: bool,
}

/// Anime Pixel Legends (root place of universe 10774764208).
pub const APL_PLACE: u64 = 127888232241302;

impl Default for DropConfig {
    fn default() -> Self {
        let tier = |n: &str, c: &str, s: &str| Tier { name: n.into(), color: c.into(), sound: s.into() };
        let item = |t: &str, tier: &str, on: bool| Item { text: t.into(), tier: tier.into(), enabled: on };
        DropConfig {
            watches: vec![GameWatch {
                place_id: APL_PLACE,
                name: "Anime Pixel Legends".into(),
                enabled: true,
                items: vec![
                    item("Divine", "Divine", true),
                    item("Secret", "Secret", true),
                    item("Mythic", "Mythic", true),
                    item("Shiny", "Legendary", true),
                    item("Legendary", "Legendary", false),
                    item("Epic", "Epic", false),
                    item("Limited", LIMITED, true),
                ],
                ignore: apl_ignore(),
                line_start: true,
            }],
            tiers: vec![
                tier("Divine", "#fde047", "fanfare"),
                tier("Secret", "#f472b6", "fanfare"),
                tier("Mythic", "#f43f5e", "bell"),
                tier("Legendary", "#fbbf24", "chime"),
                tier("Epic", "#a78bfa", "ping"),
                tier("Rare", "#60a5fa", "ping"),
                limited_tier(),
            ],
            discord_webhook: String::new(),
            apl_seeded: true,
            discord_events: ["drop", "gave_up", "login_expired"].map(String::from).to_vec(),
        }
    }
}

/// None when %APPDATA% is unset: never fall back to the working directory.
pub fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|b| PathBuf::from(b).join("RobloxAccountManager").join("drops.json"))
}

const NO_APPDATA: &str = "APPDATA is not set, can't save settings";

/// https, a Discord host, path /api/webhooks/<digits>/<token>, at most 200 chars.
pub fn valid_webhook(url: &str) -> bool {
    if url.len() > 200 {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else { return false };
    // exact host compare also rejects userinfo (@), ports (:) and look-alike hosts
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !matches!(host, "discord.com" | "discordapp.com" | "ptb.discord.com" | "canary.discord.com") {
        return false;
    }
    let Some(p) = path.strip_prefix("api/webhooks/") else { return false };
    // token charset also rules out whitespace, ?, #, .. and extra segments
    let Some((id, token)) = p.split_once('/') else { return false };
    !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
        && !token.is_empty()
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Case-insensitive dedupe on `key`, keeping the first, capped at `max`.
fn uniq<T>(v: &mut Vec<T>, max: usize, key: impl Fn(&T) -> String) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|x| seen.insert(key(x).to_lowercase()));
    v.truncate(max);
}

fn trim_to(s: &mut String, max: usize) {
    *s = s.trim().chars().take(max).collect::<String>().trim().to_string();
}

fn hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// Trim + cap + dedupe everything; invalid webhook -> "", unknown events dropped.
/// Raid/reward popups in Anime Pixel Legends that mention rarities without being a drop.
fn apl_ignore() -> Vec<String> {
    ["already have", "awakened", "no piece this time"].map(String::from).to_vec()
}

/// APL's "exclusive" rarity: the drop card says LIMITED.
const LIMITED: &str = "Limited (exclusive)";

fn limited_tier() -> Tier {
    Tier { name: LIMITED.into(), color: "#4ade80".into(), sound: "fanfare".into() }
}

/// Brings configs saved by v2.0.0 up to the APL defaults once: ignore phrases, line-start rule, Limited item + tier.
fn seed_apl(c: &mut DropConfig) {
    if c.apl_seeded {
        return;
    }
    c.apl_seeded = true;
    let Some(w) = c.watches.iter_mut().find(|w| w.place_id == APL_PLACE) else { return };
    if w.ignore.is_empty() {
        w.ignore = apl_ignore();
    }
    w.line_start = true;
    if !w.items.iter().any(|i| i.text.eq_ignore_ascii_case("limited")) {
        w.items.push(Item { text: "Limited".into(), tier: LIMITED.into(), enabled: true });
    }
    if !c.tiers.iter().any(|t| t.name.eq_ignore_ascii_case(LIMITED)) {
        c.tiers.push(limited_tier());
    }
}

pub fn clean(c: &mut DropConfig) {
    for t in &mut c.tiers {
        trim_to(&mut t.name, 20);
        t.color = t.color.trim().to_lowercase();
        if !hex_color(&t.color) {
            t.color = "#a78bfa".into();
        }
        if !SOUNDS.contains(&t.sound.as_str()) {
            t.sound = "chime".into();
        }
    }
    c.tiers.retain(|t| !t.name.is_empty());
    uniq(&mut c.tiers, 12, |t| t.name.clone());

    c.watches.retain(|w| w.place_id != 0);
    uniq(&mut c.watches, 20, |w| w.place_id.to_string());
    for w in &mut c.watches {
        trim_to(&mut w.name, 60);
        for i in &mut w.items {
            trim_to(&mut i.text, 40);
            i.tier = match c.tiers.iter().find(|t| t.name.eq_ignore_ascii_case(i.tier.trim())) {
                Some(t) => t.name.clone(),
                None => String::new(),
            };
        }
        w.items.retain(|i| !i.text.is_empty());
        uniq(&mut w.items, 50, |i| i.text.clone());
        w.ignore.iter_mut().for_each(|p| trim_to(p, 60));
        w.ignore.retain(|p| !p.is_empty());
        uniq(&mut w.ignore, 30, |p| p.clone());
    }

    c.discord_events.retain(|e| EVENTS.contains(&e.as_str()));
    uniq(&mut c.discord_events, usize::MAX, |e| e.clone());
    c.discord_webhook = c.discord_webhook.trim().to_string();
    if !valid_webhook(&c.discord_webhook) {
        c.discord_webhook.clear();
    }
}

/// Missing or corrupt file gives defaults; a corrupt one is copied to .bad first so the webhook isn't lost when defaults get saved over it.
pub fn load(path: &Path) -> DropConfig {
    let mut c = match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
            crate::settings::backup_bad(path);
            DropConfig::default()
        }),
        Err(_) => DropConfig::default(),
    };
    seed_apl(&mut c);
    clean(&mut c);
    c
}

pub fn save(c: &DropConfig, path: &Path) -> Result<(), String> {
    use std::io::Write;
    fn err(ctx: &'static str) -> impl Fn(std::io::Error) -> String {
        move |e| format!("{ctx}: {e}")
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err("create dir"))?;
    }
    let json = serde_json::to_vec_pretty(c).map_err(|e| format!("serialize: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    let r = (|| {
        let mut f = std::fs::File::create(&tmp).map_err(err("create tmp"))?;
        f.write_all(&json).map_err(err("write"))?;
        f.sync_all().map_err(err("sync"))?;
        drop(f);
        std::fs::rename(&tmp, path).map_err(err("rename"))
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

static CACHE: Mutex<Option<DropConfig>> = Mutex::new(None);
/// Held across read-modify-write in the commands, so two saves can't undo each other (e.g. a cleared webhook coming back).
static EDIT: Mutex<()> = Mutex::new(());

/// Forget-password reset: deletes drops.json (it holds the webhook) and resets the cache to defaults.
/// A failed delete is returned (and the cache is kept) so the caller doesn't claim the webhook is gone.
pub fn wipe() -> Result<(), String> {
    let _g = EDIT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = file() {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("delete drops.json: {e}")),
            _ => {}
        }
    }
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(DropConfig::default());
    Ok(())
}

/// Cached config (loaded from `file()` on first use). Cheap enough for the 3 s scan loop.
pub fn current() -> DropConfig {
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    c.get_or_insert_with(|| file().map(|f| load(&f)).unwrap_or_default()).clone()
}

/// Cleans, saves to `file()` and refreshes the cache.
pub fn store(mut cfg: DropConfig) -> Result<DropConfig, String> {
    clean(&mut cfg);
    save(&cfg, &file().ok_or(NO_APPDATA)?)?;
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg.clone());
    Ok(cfg)
}

pub fn public(c: &DropConfig) -> PublicConfig {
    PublicConfig { watches: c.watches.clone(), tiers: c.tiers.clone(), discord_events: c.discord_events.clone(), discord_set: !c.discord_webhook.is_empty() }
}

#[tauri::command]
pub fn get_drop_config() -> PublicConfig {
    public(&current())
}

/// Saves everything but the webhook, which stays as stored.
#[tauri::command]
pub fn save_drop_config(config: PublicConfig) -> Result<PublicConfig, String> {
    let _g = EDIT.lock().unwrap_or_else(|e| e.into_inner());
    let cur = current();
    let cfg = DropConfig { watches: config.watches, tiers: config.tiers, discord_events: config.discord_events, discord_webhook: cur.discord_webhook, apl_seeded: cur.apl_seeded };
    store(cfg).map(|c| public(&c))
}

/// "" clears the webhook; an invalid URL is an error (and the old one stays).
#[tauri::command]
pub fn set_discord_webhook(url: String) -> Result<PublicConfig, String> {
    let url = url.trim().to_string();
    if !url.is_empty() && !valid_webhook(&url) {
        return Err("That isn't a Discord webhook link (https://discord.com/api/webhooks/…)".into());
    }
    let _g = EDIT.lock().unwrap_or_else(|e| e.into_inner());
    store(DropConfig { discord_webhook: url, ..current() }).map(|c| public(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir() -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("dropcfg-test-{n}-{:?}", std::thread::current().id()).replace(['(', ')'], ""))
    }

    const HOOK: &str = "https://discord.com/api/webhooks/1/abc";

    #[test]
    fn defaults_are_clean() {
        let d = DropConfig::default();
        let mut c = d.clone();
        clean(&mut c);
        assert_eq!(c, d);
        assert!(d.watches[0].items.iter().all(|i| d.tiers.iter().any(|t| t.name == i.tier)));
    }

    #[test]
    fn webhook_validation() {
        assert!(valid_webhook(HOOK));
        assert!(valid_webhook("https://discordapp.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("http://discord.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://example.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://discord.com.evil.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://discord.com@evil.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://evil.com@discord.com/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://discord.com:8080/api/webhooks/1/abc"));
        assert!(!valid_webhook("https://discord.com/other/1"));
        assert!(!valid_webhook("https://discord.com/api/webhooks/"));
        assert!(!valid_webhook("https://discord.com/api/webhooks/1 2"));
        assert!(!valid_webhook(&format!("{HOOK}{}", "a".repeat(200))));
        assert!(!valid_webhook(""));
        assert!(valid_webhook("https://ptb.discord.com/api/webhooks/123/aB_-9"));
        assert!(valid_webhook("https://canary.discord.com/api/webhooks/123/aB_-9"));
        for bad in [
            "https://discord.com/api/webhooks/abc/tok",
            "https://discord.com/api/webhooks/1/tok?wait=true",
            "https://discord.com/api/webhooks/1/tok#x",
            "https://discord.com/api/webhooks/1/../x",
            "https://discord.com/api/webhooks/1/tok/extra",
            "https://discord.com/api/webhooks/1",
            "https://discord.com/api/webhooks//tok",
            "https://evil.discord.com/api/webhooks/1/tok",
        ] {
            assert!(!valid_webhook(bad), "{bad}");
        }
    }

    #[test]
    fn clean_caps_dedupes_and_falls_back() {
        let mut c = DropConfig::default();
        let item = |t: &str, tier: &str| Item { text: t.into(), tier: tier.into(), enabled: true };
        c.tiers = vec![
            Tier { name: " Big ".into(), color: "#ABCDEF".into(), sound: "bell".into() },
            Tier { name: "big".into(), ..Default::default() },
            Tier { name: "  ".into(), ..Default::default() },
            Tier { name: "Bad".into(), color: "red".into(), sound: "boom".into() },
        ];
        c.watches = vec![
            GameWatch { place_id: 0, ..Default::default() },
            GameWatch {
                place_id: 5,
                name: format!("  {}  ", "n".repeat(100)),
                enabled: true,
                items: vec![item(" Foo ", "BIG"), item("foo", "Bad"), item("", "Bad"), item("x", "nope"), item(&"y".repeat(60), "")],
                ignore: vec![],
                line_start: false,
            },
            GameWatch { place_id: 5, ..Default::default() },
        ];
        c.watches[1].items.extend((0..80).map(|i| item(&format!("i{i}"), "")));
        c.discord_events = ["drop", "bogus", "drop", "ended"].map(String::from).to_vec();
        c.discord_webhook = " http://bad ".into();
        clean(&mut c);
        assert_eq!(c.tiers.len(), 2);
        assert_eq!((c.tiers[0].name.as_str(), c.tiers[0].color.as_str(), c.tiers[0].sound.as_str()), ("Big", "#abcdef", "bell"));
        assert_eq!((c.tiers[1].color.as_str(), c.tiers[1].sound.as_str()), ("#a78bfa", "chime"));
        assert_eq!(c.watches.len(), 1);
        let w = &c.watches[0];
        assert_eq!(w.name.len(), 60);
        assert_eq!(w.items.len(), 50);
        assert_eq!((w.items[0].text.as_str(), w.items[0].tier.as_str()), ("Foo", "Big"));
        assert_eq!(w.items[1].text, "x");
        assert_eq!(w.items[1].tier, "");
        assert_eq!(w.items[2].text.len(), 40);
        assert_eq!(c.discord_events, ["drop", "ended"]);
        assert_eq!(c.discord_webhook, "");
    }

    #[test]
    fn caps_tiers_and_watches() {
        let mut c = DropConfig::default();
        c.tiers = (0..30).map(|i| Tier { name: format!("t{i}"), ..Default::default() }).collect();
        c.watches = (1..40).map(|i| GameWatch { place_id: i, ..Default::default() }).collect();
        clean(&mut c);
        assert_eq!((c.tiers.len(), c.watches.len()), (12, 20));
    }

    #[test]
    fn load_partial_corrupt_missing() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("d.json");
        assert_eq!(load(&p), DropConfig::default());
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(load(&p), DropConfig::default());
        assert!(d.join("d.json.bad").exists() || std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("d.json.bad")));
        std::fs::write(&p, r#"{"discord_events":["ended"]}"#).unwrap();
        let c = load(&p);
        assert_eq!(c.discord_events, ["ended"]);
        assert_eq!(c.tiers, DropConfig::default().tiers);
    }

    #[test]
    fn apl_seeded_once_and_capped() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("d.json");
        // a v2.0.0 file: APL watch, no ignore list, no seeded flag
        std::fs::write(&p, format!(r#"{{"watches":[{{"place_id":{APL_PLACE},"name":"APL","enabled":true,"items":[]}},{{"place_id":9}}]}}"#)).unwrap();
        let c = load(&p);
        assert_eq!(c.watches[0].ignore, ["already have", "awakened", "no piece this time"]);
        assert!(c.watches[1].ignore.is_empty() && c.apl_seeded);
        assert!(c.watches[0].line_start && !c.watches[1].line_start);
        assert!(c.watches[0].items.iter().any(|i| i.text == "Limited" && i.tier == LIMITED)); // tier added too, so clean kept it
        assert!(load(&p).tiers.iter().filter(|t| t.name == LIMITED).count() == 1);
        // cleared by hand and saved: stays empty
        let mut c2 = c.clone();
        c2.watches[0].ignore.clear();
        save(&c2, &p).unwrap();
        assert!(load(&p).watches[0].ignore.is_empty());
        let mut c3 = c;
        c3.watches[1].ignore = (0..40).map(|i| format!(" p{i} {}", "x".repeat(80))).chain([" P0 ".to_string(), "".into()]).collect();
        clean(&mut c3);
        assert_eq!(c3.watches[1].ignore.len(), 30);
        assert_eq!(c3.watches[1].ignore[0].chars().count(), 60);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn v200_file_migrates_without_losing_anything() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("d.json");
        // v2.0.0 shape: no line_start / ignore / apl_seeded, no Limited tier
        std::fs::write(&p, format!(r##"{{"watches":[{{"place_id":{APL_PLACE},"name":"APL","enabled":false,"items":[{{"text":"Mythic","tier":"Mythic","enabled":true}}]}},{{"place_id":42,"name":"Other","enabled":true,"items":[{{"text":"Rare","tier":"","enabled":true}}]}}],"tiers":[{{"name":"Mythic","color":"#f43f5e","sound":"bell"}}],"discord_webhook":"{HOOK}","discord_events":["drop"]}}"##)).unwrap();
        let c = load(&p);
        assert_eq!(c.discord_webhook, HOOK);
        assert_eq!(c.discord_events, ["drop"]);
        assert_eq!(c.watches.len(), 2);
        let (a, o) = (&c.watches[0], &c.watches[1]);
        assert!(!a.enabled && a.line_start && !a.ignore.is_empty());
        assert_eq!(a.items.iter().filter(|i| i.text == "Limited" && i.tier == LIMITED).count(), 1);
        assert_eq!(c.tiers.iter().filter(|t| t.name == LIMITED).count(), 1);
        assert!(!o.line_start && o.ignore.is_empty() && o.items.len() == 1);
        // save + load again, and a second load of the unsaved file: still one Limited item and tier
        save(&c, &p).unwrap();
        let c2 = load(&p);
        assert_eq!(c2, c);
        assert_eq!(c2.watches[0].items.iter().filter(|i| i.text == "Limited").count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn limited_tier_survives_full_tier_list_of_old_file() {
        let mut c = DropConfig { apl_seeded: false, ..Default::default() };
        c.tiers.retain(|t| t.name != LIMITED);
        c.watches[0].items.retain(|i| i.text != "Limited");
        seed_apl(&mut c);
        seed_apl(&mut c);
        clean(&mut c);
        assert_eq!(c.tiers.iter().filter(|t| t.name == LIMITED).count(), 1);
        assert_eq!(c.watches[0].items.iter().filter(|i| i.text == "Limited" && i.tier == LIMITED).count(), 1);
    }

    #[test]
    fn save_load_roundtrip_keeps_webhook() {
        let p = tmp_dir().join("sub").join("drops.json");
        let c = DropConfig { discord_webhook: HOOK.into(), ..Default::default() };
        save(&c, &p).unwrap();
        assert_eq!(load(&p), c);
        // save_drop_config rebuilds from the UI copy plus the stored webhook
        let ui = public(&c);
        assert!(ui.discord_set);
        let mut back = DropConfig { watches: ui.watches, tiers: ui.tiers, discord_events: ui.discord_events, discord_webhook: c.discord_webhook.clone(), apl_seeded: true };
        clean(&mut back);
        assert_eq!(back, c);
    }
}
