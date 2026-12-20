//! Drop stats per game, computed from the persisted drop log (drops::all()).
//!
//! CONTRACT: `stats(hits, place_id, now) -> Stats`, command `drop_stats {placeId}`.

use crate::drops::DropHit;
use serde::Serialize;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Count {
    /// account name, item text or tier name
    pub key: String,
    pub user_id: Option<u64>,
    /// tier of the item (items only), else ""
    pub tier: String,
    pub count: u64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct Stats {
    pub place_id: u64,
    pub total: u64,
    /// drops in the last 24 h
    pub last_24h: u64,
    /// total / hours between the first drop and now (at least 1 h)
    pub per_hour: f64,
    /// sorted by count desc, then key
    pub per_account: Vec<Count>,
    pub per_item: Vec<Count>,
    pub per_tier: Vec<Count>,
    /// account with the most drops (first of per_account)
    pub best: Option<Count>,
    pub first_ts: Option<u64>,
    pub last_ts: Option<u64>,
}

/// Stats over `hits` for one place. `now` is unix seconds.
pub fn stats(_hits: &[DropHit], _place_id: u64, _now: u64) -> Stats {
    todo!("stats agent")
}

#[tauri::command]
pub fn drop_stats(place_id: u64) -> Stats {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    stats(&crate::drops::all(), place_id, now)
}
