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

/// None when APPDATA is unset: nothing is ever written under the working directory.
pub fn log_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|b| PathBuf::from(b).join("RobloxAccountManager").join("drops_log.json"))
}

fn load_log() -> Vec<DropHit> {
    log_file().map(|f| load(&f)).unwrap_or_default()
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
/// Serializes log saves and `wipe`, so a save that started before a wipe can't bring the old log back.
static SAVE: Mutex<()> = Mutex::new(());
/// Worker-wide problem (OCR unavailable, scan crashed), shown on every client row without its own status.
static NOTE: Mutex<Option<String>> = Mutex::new(None);
/// Last capture/OCR error per account.
static ERRS: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);

/// Forget-password reset: deletes the drop log and all screenshots.
pub fn wipe() {
    let _s = SAVE.lock().unwrap_or_else(|e| e.into_inner());
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
    if let Some(f) = log_file() {
        let _ = std::fs::remove_file(f);
        let _ = std::fs::remove_dir_all(shots::dir());
    }
}

/// Every drop ever logged (newest first, capped at 5000), for stats and the gallery.
pub fn all() -> Vec<DropHit> {
    let mut g = LOG.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(load_log).clone()
}

fn add(d: DropHit) {
    let _s = SAVE.lock().unwrap_or_else(|e| e.into_inner());
    let snapshot = {
        let mut g = LOG.lock().unwrap_or_else(|e| e.into_inner());
        let log = g.get_or_insert_with(load_log);
        push_capped(log, d);
        log.clone()
    };
    // outside the LOG lock: drop_feed/drop_stats run on the UI thread. No APPDATA: kept in memory only.
    if let Some(f) = log_file() {
        let _ = save(&f, &snapshot);
    }
}

/// Lowercase letters only: digits (timers, counts) and spacing don't make a line "different".
fn norm(line: &str) -> String {
    line.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect()
}

/// The (account, keyword, line) sightings seen lately, for the 60 s dedupe.
pub struct Feed {
    seen: Vec<(u64, String, String, Instant)>,
}

impl Feed {
    pub const fn new() -> Self {
        Feed { seen: Vec::new() }
    }

    /// False if this account saw this keyword (any case) on this line text in the last 60 s. A repeat sighting
    /// restarts the 60 s, so text that stays on screen (a HUD label) alerts once, not every minute. A different
    /// line with the same keyword is a different drop.
    pub fn fresh(&mut self, user_id: u64, keyword: &str, line: &str, now: Instant) -> bool {
        self.seen.retain(|s| now.saturating_duration_since(s.3) < DEDUPE);
        let (k, l) = (keyword.to_lowercase(), norm(line));
        if let Some(s) = self.seen.iter_mut().find(|s| s.0 == user_id && s.1 == k && s.2 == l) {
            s.3 = now;
            return false;
        }
        self.seen.push((user_id, k, l, now));
        true
    }

    /// Window unchanged since the last scan: whatever it showed is still on screen, keep it quiet.
    pub fn touch(&mut self, user_id: u64, now: Instant) {
        self.seen.iter_mut().filter(|s| s.0 == user_id).for_each(|s| s.3 = now);
    }
}

const MAX_LINES: usize = 5; // lines reported per keyword per scan

/// True if `k` is in `l` (both lowercase). Keywords of 5+ chars also match with one wrong character, for OCR
/// misreads like "Mythlc". shortcut: substitutions only, no dropped or extra letters.
fn has(l: &[char], k: &[char]) -> bool {
    k.len() <= l.len()
        && l.windows(k.len()).any(|w| {
            let d = w.iter().zip(k).filter(|(a, b)| a != b).count();
            d == 0 || (d == 1 && k.len() >= 5)
        })
}

/// (keyword, line) for each OCR line containing a keyword (case-insensitive, up to 5 lines per keyword).
pub fn find(lines: &[String], keywords: &[String]) -> Vec<(String, String)> {
    let low: Vec<(Vec<char>, &String)> = lines.iter().map(|l| (l.to_lowercase().chars().collect(), l)).collect();
    let mut out = Vec::new();
    for k in keywords.iter().filter(|k| !k.trim().is_empty()) {
        let kl: Vec<char> = k.to_lowercase().chars().collect();
        out.extend(low.iter().filter(|(l, _)| has(l, &kl)).take(MAX_LINES).map(|(_, o)| (k.clone(), o.chars().take(200).collect())));
    }
    out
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

/// Sets the worker-wide problem; the first time a new message appears it is also printed and emitted.
fn set_note(app: &AppHandle, msg: Option<String>) {
    let mut g = NOTE.lock().unwrap_or_else(|e| e.into_inner());
    if *g != msg {
        if let Some(m) = &msg {
            eprintln!("drop scan: {m}");
            let _ = app.emit("drop-error", m);
        }
        *g = msg;
    }
}

fn set_err(uid: u64, msg: Option<String>) {
    let mut g = ERRS.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    match msg {
        Some(e) => m.insert(uid, e),
        None => m.remove(&uid),
    };
}

/// Scan worker: own std::thread (one OCR engine), every ~3 s.
pub fn start(app: AppHandle) {
    let _ = std::thread::Builder::new().name("drop-scan".into()).spawn(move || {
        // MTA: WinRT `.join()` blocks, which a single-threaded apartment can't do
        // SAFETY: plain COM init at thread start
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let mut ocr: Option<capture::Ocr> = None;
        let mut prints: HashMap<isize, (u64, u64)> = HashMap::new();
        let mut feed = Feed::new();
        loop {
            std::thread::sleep(Duration::from_secs(3));
            // a panic in one tick must not kill the worker
            if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(&app, &mut ocr, &mut prints, &mut feed))) {
                let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                set_note(&app, Some(format!("Drop scan crashed: {m}")));
            }
        }
    });
}

fn tick(app: &AppHandle, ocr: &mut Option<capture::Ocr>, prints: &mut HashMap<isize, (u64, u64)>, feed: &mut Feed) {
    let state = app.state::<AppState>();
    // locked app: no screenshots, no posts
    if state.session.lock().map_or(true, |s| crate::unlocked(&s).is_err()) {
        prints.clear();
        return;
    }
    let cfg = dropcfg::current();
    let cs = clients(&state);
    prints.retain(|h, _| cs.iter().any(|c| c.2 == *h));
    if let Some(m) = ERRS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.retain(|u, _| cs.iter().any(|c| c.0 == *u));
    }
    for (uid, name, hwnd, place) in cs {
        let watch = place.and_then(|p| cfg.watches.iter().find(|w| w.enabled && w.place_id == p));
        let items: Vec<_> = watch.map(|w| w.items.iter().filter(|i| i.enabled && !i.text.trim().is_empty()).collect()).unwrap_or_default();
        let Some(watch) = watch.filter(|_| !items.is_empty()) else {
            prints.remove(&hwnd); // not scanned now: when it is again, the first frame must be read
            set_err(uid, None);
            continue;
        };
        let keys: Vec<String> = items.iter().map(|i| i.text.clone()).collect();
        let frame = match capture::capture(hwnd) {
            Ok(f) => f,
            Err(e) => {
                set_err(uid, Some(e));
                continue;
            }
        };
        // the key set is part of the fingerprint: a new keyword must be tried on an unchanged frame
        let fp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&keys, watch.place_id).hash(&mut h);
            (capture::fingerprint(&frame), h.finish())
        };
        if prints.get(&hwnd) == Some(&fp) {
            feed.touch(uid, Instant::now());
            continue;
        }
        if ocr.is_none() {
            match capture::Ocr::new() {
                Ok(o) => *ocr = Some(o),
                Err(e) => set_note(app, Some(e)),
            }
        }
        let Some(o) = ocr.as_ref() else { continue };
        let lines = match o.read(&frame) {
            Ok(l) => l,
            Err(e) => {
                set_err(uid, Some(e));
                continue;
            }
        };
        set_err(uid, None);
        prints.insert(hwnd, fp);
        // (item, line, tier); keywords differing only in case share one hit and keep the first non-empty tier
        let now = Instant::now();
        let hits: Vec<(String, String, String)> = find(&lines, &keys)
            .into_iter()
            .filter(|(item, text)| feed.fresh(uid, item, text, now))
            .map(|(item, text)| {
                let tier = items.iter().filter(|i| i.text.to_lowercase() == item.to_lowercase()).map(|i| i.tier.clone()).find(|t| !t.is_empty()).unwrap_or_default();
                (item, text, tier)
            })
            .collect();
        if hits.is_empty() {
            continue;
        }
        // PNG encode, shot save + prune, log rewrite and Discord post run off the scan thread
        let (app2, place_id) = (app.clone(), watch.place_id);
        let _ = std::thread::Builder::new().name("drop-save".into()).spawn(move || {
            let state = app2.state::<AppState>();
            let png = capture::encode_png(&frame).ok();
            for (item, text, tier) in hits {
                let ts = now_secs();
                let shot = png.as_ref().and_then(|p| shots::save(p, ts, uid).ok());
                let hit = DropHit { ts, user_id: uid, name: name.clone(), place_id, item: item.clone(), tier, text: text.clone(), shot };
                add(hit.clone());
                let _ = app2.emit("drop", &hit);
                log_event(&state, Some(uid), &name, "drop", format!("{item}: {text}"));
                discord::notify(&app2, "drop", &name, &format!("{item}: {text}"), png.clone());
            }
        });
    }
    if ocr.is_some() {
        set_note(app, None);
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
    /// Why this window can't be scanned right now (minimized, hidden, not responding, no size, OCR or capture
    /// failed), else None.
    status: Option<String>,
}

/// Open clients with the place they were launched into and why a window can't be scanned, if so.
#[tauri::command]
pub fn drop_clients(state: State<'_, AppState>) -> Vec<WatchRow> {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
    let note = NOTE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let errs = ERRS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    clients(&state)
        .into_iter()
        .map(|(user_id, name, h, place_id)| {
            let status = capture::problem(h).or_else(|| errs.get(&user_id).cloned()).or_else(|| note.clone());
            // SAFETY: IsIconic on a stale handle just returns 0
            WatchRow { user_id, name, place_id, minimized: unsafe { IsIconic(h as _) } != 0, status }
        })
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
        assert_eq!(
            hits,
            vec![
                ("Mythic".into(), "You got a MYTHIC Goku!".into()),
                ("Mythic".into(), "mythic again".into()),
                ("secret".into(), "Secret boss nearby".into())
            ]
        );
        assert!(find(&[], &s(&["Mythic"])).is_empty());
    }

    #[test]
    fn find_tolerates_one_misread_in_long_keywords() {
        assert_eq!(find(&s(&["You got a Mythlc Goku"]), &s(&["Mythic"])).len(), 1);
        assert_eq!(find(&s(&["Mythlc Goku"]), &s(&["Myth"])).len(), 1); // exact substring still matches
        assert!(find(&s(&["Rore drop"]), &s(&["Rare"])).is_empty()); // short keywords stay exact
        assert!(find(&s(&["Mylhlc"]), &s(&["Mythic"])).is_empty()); // two wrong chars
    }

    #[test]
    fn dedupe_60s_per_account_and_keyword() {
        let mut f = Feed::new();
        let t = Instant::now();
        let l = "You got Mythic Goku";
        assert!(f.fresh(1, "Mythic", l, t));
        assert!(!f.fresh(1, "mythic", l, t + Duration::from_secs(59)));
        assert!(f.fresh(2, "Mythic", l, t)); // other account
        assert!(f.fresh(1, "Secret", l, t)); // other keyword
        assert!(f.fresh(1, "Mythic", "You got Mythic Vegeta", t + Duration::from_secs(59))); // other line, same keyword: a new drop
        assert!(!f.fresh(1, "Mythic", "you got mythic goku 2", t + Duration::from_secs(59))); // digits and spacing don't count
        assert!(!f.fresh(1, "Mythic", l, t + Duration::from_secs(61))); // still on screen at 59 s: stays quiet
        assert!(f.fresh(1, "Mythic", l, t + Duration::from_secs(61 + 60)));
        f.touch(1, t + Duration::from_secs(170)); // unchanged frame counts as still seen
        assert!(!f.fresh(1, "Mythic", l, t + Duration::from_secs(225)));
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
