//! Games page: spot rare drops by reading Roblox windows with Windows' built-in OCR.
//! Screen only: no injection, no memory reads, no input sent to Roblox.
//!
//! CONTRACT (UI + dropstats rely on these): `DropHit` fields, `all()`, event "drop" (payload DropHit),
//! history kind "drop", commands drop_feed {limit, placeId?}, test_drop_scan {userId}, drop_clients.

use crate::{capture, log_event, roblox::LaunchTarget, AppState};
use serde::Serialize;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

const DEDUPE: Duration = Duration::from_secs(60);
const KEEP: usize = 100;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DropHit {
    pub ts: u64,
    pub user_id: u64,
    pub name: String,
    pub place_id: u64,
    /// checklist item text that matched
    pub item: String,
    /// tier name of that item ("" = none)
    pub tier: String,
    /// OCR line it was found in (at most 200 chars)
    pub text: String,
    /// screenshot file name in shots::dir(), if saved
    pub shot: Option<String>,
}

pub fn log_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("RobloxAccountManager").join("drops_log.json")
}

/// Every drop ever logged (newest first, capped at 5000), for stats and the gallery.
pub fn all() -> Vec<DropHit> {
    todo!("scan agent: persisted log, loaded once from log_file()")
}

/// Recent drops (newest first) + the (account, keyword) pairs seen lately, for the 60 s dedupe.
pub struct Feed {
    recent: VecDeque<DropHit>,
    seen: Vec<(u64, String, Instant)>,
}

impl Feed {
    pub const fn new() -> Self {
        Feed { recent: VecDeque::new(), seen: Vec::new() }
    }

    /// False if this account saw this keyword (any case) in the last 60 s. A repeat sighting restarts the
    /// 60 s, so text that stays on screen (a HUD label) alerts once, not every minute.
    pub fn fresh(&mut self, user_id: u64, keyword: &str, now: Instant) -> bool {
        self.seen.retain(|s| now.saturating_duration_since(s.2) < DEDUPE);
        let k = keyword.to_lowercase();
        if let Some(s) = self.seen.iter_mut().find(|s| s.0 == user_id && s.1 == k) {
            s.2 = now;
            return false;
        }
        self.seen.push((user_id, k, now));
        true
    }

    pub fn push(&mut self, d: DropHit) {
        self.recent.push_front(d);
        self.recent.truncate(KEEP);
    }

    pub fn recent(&self, n: usize) -> Vec<DropHit> {
        self.recent.iter().take(n).cloned().collect()
    }
}

pub static FEED: Mutex<Feed> = Mutex::new(Feed::new());

/// (keyword, line) for each keyword found in the OCR lines, case-insensitive; first matching line wins.
pub fn find(lines: &[String], keywords: &[String]) -> Vec<(String, String)> {
    keywords
        .iter()
        .filter(|k| !k.trim().is_empty())
        .filter_map(|k| {
            let kl = k.to_lowercase();
            lines.iter().find(|l| l.to_lowercase().contains(&kl)).map(|l| (k.clone(), l.chars().take(200).collect()))
        })
        .collect()
}

/// Place a launch target joins; None for home and "join a friend".
pub fn place_of(t: &LaunchTarget) -> Option<u64> {
    match t {
        LaunchTarget::Place(p) | LaunchTarget::Server { place_id: p, .. } | LaunchTarget::Private { place_id: p, .. } => Some(*p),
        LaunchTarget::Home | LaunchTarget::Follow { .. } => None,
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Known clients as (user_id, name, hwnd, place).
fn clients(state: &AppState) -> Vec<(u64, String, isize, Option<u64>)> {
    let cs: Vec<_> = state
        .clients
        .lock()
        .map(|c| c.iter().filter_map(|c| c.user_id.map(|u| (u, c.name.clone(), c.hwnd))).collect())
        .unwrap_or_default();
    let t = state.targets.lock().map(|t| t.clone()).unwrap_or_default();
    cs.into_iter().map(|(u, n, h)| (u, n, h, t.get(&u).and_then(place_of))).collect()
}

/// Scan worker: own std::thread (one OCR engine), every ~3 s. See the scan agent brief.
pub fn start(_app: AppHandle) {
    todo!("scan agent")
}

// ---- commands ----

#[tauri::command]
pub fn drop_feed(limit: Option<usize>) -> Vec<DropHit> {
    FEED.lock().map(|f| f.recent(limit.unwrap_or(50).min(KEEP))).unwrap_or_default()
}

/// OCR text of this account's window right now, to tune keywords.
#[tauri::command]
pub async fn test_drop_scan(user_id: u64, state: State<'_, AppState>) -> Result<String, String> {
    let hwnd = clients(&state).into_iter().find(|c| c.0 == user_id).map(|c| c.2).ok_or("This account has no Roblox window open")?;
    let lines = tauri::async_runtime::spawn_blocking(move || {
        let f = capture::capture(hwnd)?;
        capture::Ocr::new()?.read(&f)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(lines.join("\n"))
}

#[derive(Serialize)]
pub struct WatchRow {
    user_id: u64,
    name: String,
    place_id: Option<u64>,
    minimized: bool,
}

/// Open clients with the place they were launched into and whether the window is minimized (not scannable).
#[tauri::command]
pub fn drop_clients(state: State<'_, AppState>) -> Vec<WatchRow> {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
    clients(&state)
        .into_iter()
        // SAFETY: IsIconic on a stale handle just returns 0
        .map(|(user_id, name, h, place_id)| WatchRow { user_id, name, place_id, minimized: unsafe { IsIconic(h as _) } != 0 })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn find_is_case_insensitive_and_per_keyword() {
        let lines = s(&["You got a MYTHIC Goku!", "Secret boss nearby", "mythic again"]);
        let hits = find(&lines, &s(&["Mythic", "secret", "Divine", " "]));
        assert_eq!(hits, vec![("Mythic".into(), "You got a MYTHIC Goku!".into()), ("secret".into(), "Secret boss nearby".into())]);
        assert!(find(&[], &s(&["Mythic"])).is_empty());
    }

    #[test]
    fn dedupe_60s_per_account_and_keyword() {
        let mut f = Feed::new();
        let t = Instant::now();
        assert!(f.fresh(1, "Mythic", t));
        assert!(!f.fresh(1, "mythic", t + Duration::from_secs(59)));
        assert!(f.fresh(2, "Mythic", t)); // other account
        assert!(f.fresh(1, "Secret", t)); // other keyword
        assert!(!f.fresh(1, "Mythic", t + Duration::from_secs(61))); // still on screen at 59 s: stays quiet
        assert!(f.fresh(1, "Mythic", t + Duration::from_secs(61 + 60)));
    }

    #[test]
    fn feed_keeps_newest_100() {
        let mut f = Feed::new();
        for i in 0..150 {
            f.push(DropHit { ts: i, user_id: 1, name: "a".into(), place_id: 1, item: "k".into(), tier: String::new(), text: String::new(), shot: None });
        }
        let r = f.recent(500);
        assert_eq!((r.len(), r[0].ts, r[99].ts), (100, 149, 50));
    }

    #[test]
    fn place_of_targets() {
        assert_eq!(place_of(&LaunchTarget::Place(7)), Some(7));
        assert_eq!(place_of(&LaunchTarget::Private { place_id: 8, link_code: "x".into() }), Some(8));
        assert_eq!(place_of(&LaunchTarget::Follow { user_id: 1 }), None);
        assert_eq!(place_of(&LaunchTarget::Home), None);
    }
}
