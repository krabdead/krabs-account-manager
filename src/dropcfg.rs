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
        todo!("dropcfg agent: default tiers + APL starter checklist, discord_events = drop, gave_up, login_expired")
    }
}

pub fn file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("RobloxAccountManager").join("drops.json")
}

/// https, host discord.com or discordapp.com, path /api/webhooks/..., at most 200 chars.
pub fn valid_webhook(_url: &str) -> bool {
    todo!("dropcfg agent")
}

/// Trim + cap + dedupe everything; invalid webhook -> "", unknown events dropped.
pub fn clean(_c: &mut DropConfig) {
    todo!("dropcfg agent")
}

/// Missing or corrupt file gives defaults.
pub fn load(_path: &Path) -> DropConfig {
    todo!("dropcfg agent")
}

pub fn save(_c: &DropConfig, _path: &Path) -> Result<(), String> {
    todo!("dropcfg agent")
}

static CACHE: Mutex<Option<DropConfig>> = Mutex::new(None);

/// Cached config (loaded from `file()` on first use). Cheap enough for the 3 s scan loop.
pub fn current() -> DropConfig {
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    c.get_or_insert_with(|| load(&file())).clone()
}

/// Cleans, saves to `file()` and refreshes the cache.
pub fn store(mut cfg: DropConfig) -> Result<DropConfig, String> {
    clean(&mut cfg);
    save(&cfg, &file())?;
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
    let cur = current();
    let cfg = DropConfig { watches: config.watches, tiers: config.tiers, discord_events: config.discord_events, discord_webhook: cur.discord_webhook };
    store(cfg).map(|c| public(&c))
}

/// "" clears the webhook; an invalid URL is an error (and the old one stays).
#[tauri::command]
pub fn set_discord_webhook(url: String) -> Result<PublicConfig, String> {
    let url = url.trim().to_string();
    if !url.is_empty() && !valid_webhook(&url) {
        return Err("That isn't a Discord webhook link (https://discord.com/api/webhooks/…)".into());
    }
    store(DropConfig { discord_webhook: url, ..current() }).map(|c| public(&c))
}
