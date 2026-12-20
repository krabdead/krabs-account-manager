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
    /// item name from the line above, e.g. "Arsenal Horror Rifle" ("" if unknown)
    #[serde(default)]
    pub title: String,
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

/// Lowercase words (letter/digit runs) of a line or keyword, with the byte offsets where each starts and ends.
fn words_at(s: &str) -> Vec<(Vec<char>, usize, usize)> {
    let mut out = Vec::new();
    let mut cur: Vec<char> = Vec::new();
    let mut from = 0;
    for (i, c) in s.char_indices() {
        if c.is_alphanumeric() {
            if cur.is_empty() {
                from = i;
            }
            cur.extend(c.to_lowercase());
        } else if !cur.is_empty() {
            out.push((std::mem::take(&mut cur), from, i));
        }
    }
    if !cur.is_empty() {
        out.push((cur, from, s.len()));
    }
    out
}

fn words(s: &str) -> Vec<Vec<char>> {
    words_at(s).into_iter().map(|w| w.0).collect()
}

/// Same word, or one wrong letter in a word of 5+ letters (OCR misreads like "Mythlc").
/// shortcut: substitutions only, no dropped or extra letters.
fn word_eq(a: &[char], b: &[char]) -> bool {
    a.len() == b.len() && {
        let d = a.iter().zip(b).filter(|(x, y)| x != y).count();
        d == 0 || (d == 1 && b.len() >= 5)
    }
}

/// True if the keyword's words appear in the line as whole, consecutive words ("Mythic" is not in "MYTHICS").
fn has(line: &[Vec<char>], k: &[Vec<char>]) -> bool {
    !k.is_empty() && k.len() <= line.len() && line.windows(k.len()).any(|w| w.iter().zip(k).all(|(a, b)| word_eq(a, b)))
}

/// Byte offset where the keyword (whole words) begins if it starts the line and then ends or goes on with a dash
/// ("MYTHIC - RAID BOSS", "Mythic"), or, when OCR merged the name line in front ("RIFLE MYTHIC - RAID BOSS"),
/// if a dash follows it mid-line. Not "NO PIECE THIS TIME (LIMITED 0.6%...)" or "SECRET BOSS NEARBY".
fn starts(line: &str, k: &[Vec<char>]) -> Option<usize> {
    let w = words_at(line);
    if k.is_empty() || k.len() > w.len() {
        return None;
    }
    // w[0] is the line's first letter run, so only symbols (OCR noise like "• ") can come before it
    (0..=w.len() - k.len()).find_map(|s| {
        if !k.iter().enumerate().all(|(j, kw)| word_eq(&w[s + j].0, kw)) {
            return None;
        }
        let rest = line[w[s + k.len() - 1].2..].trim_start();
        let dash = rest.starts_with(['-', '–', '—', '‒', '―', '−', '_', '~', ':', '|']);
        let ok = if s == 0 { rest.is_empty() || dash } else { dash && !line[..w[s].1].trim_end().ends_with(['(', '[']) };
        ok.then_some(w[s].1)
    })
}

/// "ARSENAL HORROR RIFLE" -> "Arsenal Horror Rifle"; None for lines that don't look like a name.
fn title(line: &str) -> Option<String> {
    let t = line.trim();
    if t.is_empty() || t.chars().count() > 40 || !t.chars().any(char::is_alphabetic) {
        return None;
    }
    let cap = |w: &str| -> String {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect()).unwrap_or_default()
    };
    Some(t.split_whitespace().map(cap).collect::<Vec<_>>().join(" "))
}

/// (keyword, line, item name) for each OCR line with a keyword as whole words (case-insensitive, up to 5 lines per
/// keyword). Lines containing any `ignore` phrase (case and spacing ignored) are skipped. With `line_start` the
/// keyword must start the line (see `starts`) and the item's name is the text before it on a merged line, else the
/// nearest non-blank line above ("" if none).
pub fn find(lines: &[String], keywords: &[String], ignore: &[String], line_start: bool) -> Vec<(String, String, String)> {
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let ign: Vec<String> = ignore.iter().map(|p| squash(p)).filter(|p| !p.is_empty()).collect();
    let skip = |l: &String| {
        let l = squash(l);
        ign.iter().any(|p| l.contains(p.as_str()))
    };
    let mut out = Vec::new();
    for k in keywords {
        let kw = words(k);
        let hits = lines.iter().enumerate().filter(|(_, l)| !skip(l)).filter_map(|(i, l)| {
            if !line_start {
                return has(&words(l), &kw).then(|| (i, None));
            }
            starts(l, &kw).map(|at| (i, Some(at)))
        });
        out.extend(hits.take(MAX_LINES).map(|(i, at)| {
            let name = match at {
                Some(at) => title(&lines[i][..at]).or_else(|| lines[..i].iter().rev().find(|l| !l.trim().is_empty()).and_then(|l| title(l))).unwrap_or_default(),
                None => String::new(),
            };
            (k.clone(), lines[i].chars().take(200).collect(), name)
        }));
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
        let hits: Vec<(String, String, String, String)> = find(&lines, &keys, &watch.ignore, watch.line_start)
            .into_iter()
            .filter(|(item, text, title)| feed.fresh(uid, item, &format!("{title} {text}"), now)) // two cards with the same rarity line are two drops
            .map(|(item, text, title)| {
                let tier = items.iter().filter(|i| i.text.to_lowercase() == item.to_lowercase()).map(|i| i.tier.clone()).find(|t| !t.is_empty()).unwrap_or_default();
                (item, text, title, tier)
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
            for (item, text, title, tier) in hits {
                let ts = now_secs();
                let shot = png.as_ref().and_then(|p| shots::save(p, ts, uid).ok());
                // "Mythic: Arsenal Horror Rifle" when the card's name line was read, else the matched line
                let detail = if title.is_empty() { format!("{item}: {text}") } else { format!("{item}: {title}") };
                let hit = DropHit { ts, user_id: uid, name: name.clone(), place_id, item, tier, text, title, shot };
                add(hit.clone());
                let _ = app2.emit("drop", &hit);
                log_event(&state, Some(uid), &name, "drop", detail.clone());
                discord::notify(&app2, "drop", &name, &detail, png.clone());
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
        let hits = find(&lines, &s(&["Mythic", "secret", "Divine", " "]), &[], false);
        assert_eq!(
            hits,
            vec![
                ("Mythic".into(), "You got a MYTHIC Goku!".into(), String::new()),
                ("Mythic".into(), "mythic again".into(), String::new()),
                ("secret".into(), "Secret boss nearby".into(), String::new())
            ]
        );
        assert!(find(&[], &s(&["Mythic"]), &[], false).is_empty());
    }

    #[test]
    fn find_tolerates_one_misread_in_long_keywords() {
        assert_eq!(find(&s(&["You got a Mythlc Goku"]), &s(&["Mythic"]), &[], false).len(), 1);
        assert!(find(&s(&["Mythlc Goku"]), &s(&["Myth"]), &[], false).is_empty()); // whole words only now
        assert!(find(&s(&["Rore drop"]), &s(&["Rare"]), &[], false).is_empty()); // short keywords stay exact
        assert!(find(&s(&["Mylhlc"]), &s(&["Mythic"]), &[], false).is_empty()); // two wrong chars
    }

    // the false alert from the v2.0.0 bug report (raid-cleared popup in Anime Pixel Legends)
    const RAID: [&str; 2] = ["YOU ALREADY HAVE HIS MEDALS (OR THOSE MYTHICS ARE AWAKENED)", "NO PIECE THIS TIME (LIMITED 0.6% ON ABYSS)"];

    #[test]
    fn raid_popup_is_not_a_mythic_drop() {
        let kw = s(&["Mythic", "Secret", "Divine", "Shiny"]);
        assert!(find(&s(&RAID), &kw, &[], false).is_empty()); // whole words alone already stop it
        let ign = crate::dropcfg::DropConfig::default().watches[0].ignore.clone();
        assert!(find(&s(&RAID), &kw, &ign, false).is_empty());
        let mut lines = s(&RAID);
        lines.push("YOU GOT A MYTHIC PIECE!".into());
        assert_eq!(find(&lines, &kw, &ign, false), vec![("Mythic".into(), "YOU GOT A MYTHIC PIECE!".into(), String::new())]);
    }

    // real APL drop cards (user screenshots): name line, then "<RARITY> - <SOURCE>"
    #[test]
    fn apl_drop_cards_alert_at_line_start() {
        let cfg = crate::dropcfg::DropConfig::default();
        let w = &cfg.watches[0];
        let kw: Vec<String> = w.items.iter().filter(|i| i.enabled).map(|i| i.text.clone()).collect();
        let card = |name: &str, rarity: &str| s(&[name, rarity, "LV 6 · 10 (+10% STATS PER LV)", "TIER A (54% ROLL)"]);
        for (name, line, item, title) in [
            ("ARSENAL HORROR RIFLE", "MYTHIC - RAID BOSS", "Mythic", "Arsenal Horror Rifle"),
            ("ARSENAL HORROR RIFLE", "MYTHlC - RAID BOSS", "Mythic", "Arsenal Horror Rifle"),
            ("ARSENAL HORROR RIFLE", "MYTHIC- RAID BOSS", "Mythic", "Arsenal Horror Rifle"),
            ("FUSED DEVIL SCYTHE", "SECRET - TWIN DEVILS", "Secret", "Fused Devil Scythe"),
            ("TWIN DEVIL CLAWS", "LIMITED - TWIN DEVILS", "Limited", "Twin Devil Claws"),
        ] {
            assert_eq!(find(&card(name, line), &kw, &w.ignore, true), vec![(item.into(), line.into(), title.into())], "{line}");
        }
        let lim = w.items.iter().find(|i| i.text == "Limited").unwrap();
        assert!(lim.enabled && cfg.tiers.iter().any(|t| t.name == lim.tier && t.name.contains("exclusive")));
        // raid-cleared popup: none alert, even without the ignore list
        let popup = s(&["TWIN DEVILS - ABYSS", RAID[0], RAID[1], "SECRET BOSS NEARBY", "YOU GOT A MYTHIC PIECE!"]);
        assert!(find(&popup, &kw, &w.ignore, true).is_empty());
        assert!(find(&popup[..3], &kw, &[], true).is_empty());
        assert_eq!(find(&s(&["Mythic"]), &kw, &[], true), vec![("Mythic".into(), "Mythic".into(), String::new())]); // alone, no line above
    }

    #[test]
    fn whole_words_multi_word_and_ignore() {
        let l = s(&["Mythics are awakened", "You got a Beast Egg!", "beast eggs sold out", "Mythic Beast Egg"]);
        assert!(find(&l[..1], &s(&["Mythic", "awake"]), &[], false).is_empty());
        let hits = find(&l, &s(&["Beast Egg"]), &[], false);
        assert_eq!(hits.iter().map(|h| h.1.as_str()).collect::<Vec<_>>(), ["You got a Beast Egg!", "Mythic Beast Egg"]);
        assert_eq!(find(&s(&["Beast Eqg dropped"]), &s(&["Beast Egg"]), &[], false).len(), 0); // misread only in 5+ letter words
        assert_eq!(find(&s(&["Mythlc Beast Egg"]), &s(&["Mythic Beast Egg"]), &[], false).len(), 1);
        assert!(find(&s(&["Mythic Beast Egg"]), &s(&["Mythic"]), &s(&["  BEAST egg "]), false).is_empty()); // ignore is case-insensitive
    }

    fn ls(lines: &[&str], kw: &[&str], ign: &[&str]) -> Vec<(String, String, String)> {
        find(&s(lines), &s(kw), &s(ign), true)
    }

    #[test]
    fn line_start_must_alert_and_must_not() {
        let kw = ["Mythic", "Secret", "Limited"];
        for l in ["MYTHIC - RAID BOSS", "SECRET - TWIN DEVILS", "LIMITED - TWIN DEVILS"] {
            assert_eq!(ls(&["X ITEM", l], &kw, &[]).len(), 1, "{l}");
        }
        for l in ["THOSE MYTHICS ARE AWAKENED", "(LIMITED 0.6% ON ABYSS)", "TWIN DEVILS - ABYSS", "SECRET BOSS NEARBY", "YOU GOT A MYTHIC PIECE!"] {
            assert!(ls(&["X ITEM", l], &kw, &[]).is_empty(), "{l}");
        }
    }

    #[test]
    fn line_start_edge_cases() {
        let kw = ["Mythic"];
        // dash variants, no dash, extra spaces, lowercase, leading junk
        for l in ["MYTHIC-RAID", "MYTHIC – RAID", "MYTHIC — RAID", "MYTHIC ‒ RAID", "MYTHIC − RAID", "MYTHIC : RAID", "MYTHIC: RAID", "MYTHIC   -   RAID", "mythic - raid boss", "  • MYTHIC - RAID", "\"MYTHIC - RAID", "MYTHIC", "Mythic  ", "É MYTHIC - X"] { // last one: text before = merged name line
            assert_eq!(ls(&["NAME", l], &kw, &[]).len(), 1, "{l}");
        }
        assert!(ls(&["MYTHIC RAID BOSS"], &kw, &[]).is_empty()); // no dash, more words
        assert!(ls(&["MYTHICS - RAID"], &kw, &[]).is_empty()); // plural
        // merged lines: name comes from the text before the rarity
        assert_eq!(ls(&["x", "RAID BOSS MYTHIC - RAID BOSS"], &kw, &[])[0].2, "Raid Boss");
        assert_eq!(ls(&["ARSENAL HORROR RIFLE MYTHIC - RAID BOSS"], &kw, &[])[0].2, "Arsenal Horror Rifle");
        assert!(ls(&["NO PIECE (MYTHIC - 0.6%)"], &kw, &[]).is_empty()); // inside a bracket
        // name line: blank skipped, missing / first line gives "", non-name line above gives ""
        assert_eq!(ls(&["GOLD SWORD", "  ", "MYTHIC - X"], &kw, &[])[0].2, "Gold Sword");
        assert_eq!(ls(&["MYTHIC - X"], &kw, &[])[0].2, "");
        assert_eq!(ls(&["12 %", "MYTHIC - X"], &kw, &[])[0].2, "");
        assert_eq!(ls(&["ÄÖÜ ÉÈ ß SWORD", "MYTHIC - X", "ÄÖÜ"], &kw, &[])[0].2, "Äöü Éè SS Sword"); // no byte-slicing panic
        assert_eq!(ls(&["ÄÖÜ MYTHIC - X"], &kw, &[])[0].2, "Äöü");
        assert_eq!(ls(&["İSTANBUL MYTHIC - X", "MYTHİC - X"], &kw, &[]).len(), 1); // char-boundary safe
    }

    #[test]
    fn ignore_phrases_apply_to_the_matching_line() {
        let kw = ["Mythic"];
        assert!(ls(&["N", "MYTHIC - ALREADY   HAVE"], &kw, &["already have"]).is_empty()); // spacing
        assert!(ls(&["N", "MYTHIC - Already Have"], &kw, &[" ALREADY HAVE "]).is_empty()); // case, trimmed
        assert!(ls(&["N", "MYTHIC - XALREADY HAVEX"], &kw, &["already have"]).is_empty()); // substring, not whole word
        assert_eq!(ls(&["ALREADY HAVE", "MYTHIC - X"], &kw, &["already have"]).len(), 1); // the name line is not checked
        assert_eq!(ls(&["N", "MYTHIC - X"], &kw, &["", "  "]).len(), 1); // blank phrases ignored
        assert!(find(&s(&["Mythic Egg ÄÖ"]), &s(&["Mythic"]), &s(&["ÄÖ"]), false).is_empty());
    }

    #[test]
    fn whole_words_without_line_start() {
        let k = s(&["Limited"]);
        assert_eq!(find(&s(&["(LIMITED 0.6% ON ABYSS)", "LIMITEDS", "unlimited", "xx LIMITED - y"]), &k, &[], false).len(), 2);
        assert!(find(&s(&["MYTHICS ARE AWAKENED"]), &s(&["Mythic"]), &[], false).is_empty());
        assert!(find(&s(&["ÄÖÜ"]), &s(&["Ä"]), &[], false).is_empty());
    }

    #[test]
    fn dedupe_key_uses_item_name() {
        let (mut f, t) = (Feed::new(), Instant::now());
        let key = |title: &str, line: &str| format!("{title} {line}");
        assert!(f.fresh(1, "Mythic", &key("Gold Sword", "MYTHIC - RAID BOSS"), t));
        assert!(f.fresh(1, "Mythic", &key("Iron Axe", "MYTHIC - RAID BOSS"), t)); // other card, same rarity line
        assert!(!f.fresh(1, "Mythic", &key("Gold Sword", "MYTHIC - RAID BOSS"), t));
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
        DropHit { ts, user_id: 1, name: "a".into(), place_id, item: "k".into(), tier: String::new(), text: String::new(), title: String::new(), shot: None }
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
