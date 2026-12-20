//! Games page: spot rare drops by reading Roblox windows with Windows' built-in OCR.
//! Screen only: no injection, no memory reads, no input sent to Roblox.
//!
//! CONTRACT (UI + dropstats rely on these): `DropHit` fields, `all()`, event "drop" (payload DropHit),
//! history kind "drop", commands drop_feed {limit, placeId?}, test_drop_scan {userId}, drop_clients.

use crate::{capture, discord, dropcfg, log_event, roblox::LaunchTarget, shots, AppState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

const DEDUPE: Duration = Duration::from_secs(60);
const CAP: usize = 5000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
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

/// Missing or corrupt file = empty log.
fn load(path: &Path) -> Vec<DropHit> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Temp file + rename, so a crash never leaves a half-written log.
fn save(path: &Path, log: &[DropHit]) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(log).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Newest first, capped.
fn push_capped(log: &mut Vec<DropHit>, d: DropHit) {
    log.insert(0, d);
    log.truncate(CAP);
}

static LOG: Mutex<Option<Vec<DropHit>>> = Mutex::new(None);

/// Forget-password reset: deletes the drop log and all screenshots.
pub fn wipe() {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
    let _ = std::fs::remove_file(log_file());
    let _ = std::fs::remove_dir_all(shots::dir());
}

/// Every drop ever logged (newest first, capped at 5000), for stats and the gallery.
pub fn all() -> Vec<DropHit> {
    let mut g = LOG.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| load(&log_file())).clone()
}

fn add(d: DropHit) {
    let snapshot = {
        let mut g = LOG.lock().unwrap_or_else(|e| e.into_inner());
        let log = g.get_or_insert_with(|| load(&log_file()));
        push_capped(log, d);
        log.clone()
    };
    let _ = save(&log_file(), &snapshot); // outside the lock: drop_feed/drop_stats run on the UI thread
}

/// The (account, keyword) pairs seen lately, for the 60 s dedupe.
pub struct Feed {
    seen: Vec<(u64, String, Instant)>,
}

impl Feed {
    pub const fn new() -> Self {
        Feed { seen: Vec::new() }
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

    /// Window unchanged since the last scan: whatever it showed is still on screen, keep it quiet.
    pub fn touch(&mut self, user_id: u64, now: Instant) {
        self.seen.iter_mut().filter(|s| s.0 == user_id).for_each(|s| s.2 = now);
    }
}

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

/// Scan worker: own std::thread (one OCR engine), every ~3 s.
pub fn start(app: AppHandle) {
    let _ = std::thread::Builder::new().name("drop-scan".into()).spawn(move || {
        let mut ocr: Option<capture::Ocr> = None;
        let mut prints: HashMap<isize, u64> = HashMap::new();
        let mut feed = Feed::new();
        loop {
            std::thread::sleep(Duration::from_secs(3));
            // a panic in one tick must not kill the worker
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(&app, &mut ocr, &mut prints, &mut feed)));
        }
    });
}

fn tick(app: &AppHandle, ocr: &mut Option<capture::Ocr>, prints: &mut HashMap<isize, u64>, feed: &mut Feed) {
    let state = app.state::<AppState>();
    let cfg = dropcfg::current();
    let cs = clients(&state);
    prints.retain(|h, _| cs.iter().any(|c| c.2 == *h));
    for (uid, name, hwnd, place) in cs {
        let Some(watch) = place.and_then(|p| cfg.watches.iter().find(|w| w.enabled && w.place_id == p)) else { continue };
        let items: Vec<_> = watch.items.iter().filter(|i| i.enabled && !i.text.trim().is_empty()).collect();
        if items.is_empty() {
            continue;
        }
        let Ok(frame) = capture::capture(hwnd) else { continue };
        let fp = capture::fingerprint(&frame);
        if prints.get(&hwnd) == Some(&fp) {
            feed.touch(uid, Instant::now());
            continue;
        }
        if ocr.is_none() {
            *ocr = capture::Ocr::new().ok();
        }
        let Some(Ok(lines)) = ocr.as_ref().map(|o| o.read(&frame)) else { continue };
        prints.insert(hwnd, fp);
        let keys: Vec<String> = items.iter().map(|i| i.text.clone()).collect();
        let mut png: Option<Option<Vec<u8>>> = None; // encoded once per frame, only if something hits
        for (item, text) in find(&lines, &keys) {
            if !feed.fresh(uid, &item, Instant::now()) {
                continue;
            }
            let png = png.get_or_insert_with(|| capture::encode_png(&frame).ok());
            let ts = now_secs();
            let shot = png.as_ref().and_then(|p| shots::save(p, ts, uid).ok());
            let tier = items.iter().find(|i| i.text == item).map(|i| i.tier.clone()).unwrap_or_default();
            let hit = DropHit { ts, user_id: uid, name: name.clone(), place_id: watch.place_id, item: item.clone(), tier, text: text.clone(), shot };
            add(hit.clone());
            let _ = app.emit("drop", &hit);
            log_event(&state, Some(uid), &name, "drop", format!("{item}: {text}"));
            discord::notify(app, "drop", &name, &format!("{item}: {text}"), png.clone());
        }
    }
}

/// Newest-first slice of `all`, optionally one place; limit default 50, max 500.
fn pick(all: &[DropHit], limit: Option<usize>, place_id: Option<u64>) -> Vec<DropHit> {
    all.iter().filter(|d| place_id.is_none_or(|p| d.place_id == p)).take(limit.unwrap_or(50).min(500)).cloned().collect()
}

// ---- commands ----

#[tauri::command]
pub fn drop_feed(limit: Option<usize>, place_id: Option<u64>) -> Vec<DropHit> {
    pick(&all(), limit, place_id)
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
        f.touch(1, t + Duration::from_secs(170)); // unchanged frame counts as still seen
        assert!(!f.fresh(1, "Mythic", t + Duration::from_secs(225)));
    }

    fn hit(ts: u64, place_id: u64) -> DropHit {
        DropHit { ts, user_id: 1, name: "a".into(), place_id, item: "k".into(), tier: String::new(), text: String::new(), shot: None }
    }

    #[test]
    fn log_caps_roundtrips_and_survives_corruption() {
        let mut log = Vec::new();
        for i in 0..CAP as u64 + 10 {
            push_capped(&mut log, hit(i, 1));
        }
        assert_eq!((log.len(), log[0].ts), (CAP, CAP as u64 + 9));
        let dir = std::env::temp_dir().join(format!("drops-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("drops_log.json");
        assert!(load(&f).is_empty()); // missing
        save(&f, &log).unwrap();
        assert_eq!(load(&f), log);
        std::fs::write(&f, b"{not json").unwrap();
        assert!(load(&f).is_empty()); // corrupt
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pick_filters_and_limits() {
        let all = vec![hit(5, 1), hit(4, 2), hit(3, 1), hit(2, 1)];
        assert_eq!(pick(&all, None, None).len(), 4);
        assert_eq!(pick(&all, Some(2), Some(1)).iter().map(|d| d.ts).collect::<Vec<_>>(), vec![5, 3]);
        assert!(pick(&all, None, Some(9)).is_empty());
        let big: Vec<_> = (0..600).map(|i| hit(i, 1)).collect();
        assert_eq!(pick(&big, Some(10_000), None).len(), 500);
    }

    #[test]
    fn place_of_targets() {
        assert_eq!(place_of(&LaunchTarget::Place(7)), Some(7));
        assert_eq!(place_of(&LaunchTarget::Private { place_id: 8, link_code: "x".into() }), Some(8));
        assert_eq!(place_of(&LaunchTarget::Follow { user_id: 1 }), None);
        assert_eq!(place_of(&LaunchTarget::Home), None);
    }
}
