//! Session history log (JSON next to settings) and a live session timer.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// shortcut: playtime stats only cover kept history (last MAX_EVENTS events), upgrade to a separate totals file if older playtime matters.
const MAX_EVENTS: usize = 5000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Event {
    /// Unix seconds.
    pub ts: u64,
    pub user_id: Option<u64>,
    pub name: String,
    /// "launch" | "closed" | "crash" | "rejoin" | "rejoin_failed" | "gave_up"
    pub kind: String,
    pub detail: String,
    /// Seconds played ("ended"/"closed" only).
    #[serde(default)]
    pub secs: u64,
    #[serde(default)]
    pub place_id: u64,
}

#[derive(Serialize, Debug, PartialEq, Default)]
pub struct PlaytimeStats {
    pub total_secs: u64,
    pub by_account: Vec<AccountPlay>,
    pub by_game: Vec<GamePlay>,
    pub drops: DropStats,
}
/// Counts of "drop" events (written by the games tab) in the same range.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct DropStats {
    pub total: u64,
    pub by_keyword: Vec<(String, u64)>,
    pub by_account: Vec<(String, u64)>,
}
#[derive(Serialize, Debug, PartialEq)]
pub struct AccountPlay {
    pub user_id: u64,
    pub name: String,
    pub secs: u64,
}
#[derive(Serialize, Debug, PartialEq)]
pub struct GamePlay {
    pub place_id: u64,
    pub secs: u64,
}

#[derive(Default)]
pub struct History {
    events: VecDeque<Event>,
}

pub fn history_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("RobloxAccountManager").join("history.json")
}

impl History {
    /// Missing or corrupt file gives an empty history.
    pub fn load(path: &Path) -> History {
        let events = match std::fs::read(path) {
            Ok(b) => serde_json::from_slice::<VecDeque<Event>>(&b).unwrap_or_else(|_| {
                crate::settings::backup_bad(path);
                VecDeque::new()
            }),
            Err(_) => VecDeque::new(),
        };
        let mut h = History { events };
        while h.events.len() > MAX_EVENTS {
            h.events.pop_front();
        }
        h
    }

    pub fn push(&mut self, ev: Event) {
        self.events.push_back(ev);
        while self.events.len() > MAX_EVENTS {
            // drops are noisy: evict the oldest drop first so playtime events survive
            match self.events.iter().position(|e| e.kind == "drop") {
                Some(i) => { self.events.remove(i); }
                None => { self.events.pop_front(); }
            }
        }
    }

    // shortcut: full compact-JSON rewrite per event (atomic, no data loss); a real debounce needs lib.rs log_event_ex, upgrade if history I/O shows up.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        fn err(ctx: &'static str) -> impl Fn(std::io::Error) -> String {
            move |e| format!("{ctx}: {e}")
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(err("create dir"))?;
        }
        let json = serde_json::to_vec(&self.events).map_err(|e| format!("serialize: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        let mut f = std::fs::File::create(&tmp).map_err(err("create tmp"))?;
        f.write_all(&json).map_err(err("write"))?;
        f.sync_all().map_err(err("sync"))?;
        drop(f);
        std::fs::rename(&tmp, path).map_err(err("rename"))
    }

    /// Newest first.
    pub fn recent(&self, n: usize) -> Vec<Event> {
        self.events.iter().rev().take(n).cloned().collect()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    /// Sums "ended"/"closed" playtime for events at or after `now - days` (None = all).
    pub fn playtime(&self, days: Option<u32>, now: u64) -> PlaytimeStats {
        let since = days.map_or(0, |d| now.saturating_sub(d as u64 * 86_400));
        let mut acc: Vec<AccountPlay> = Vec::new();
        let mut games: Vec<GamePlay> = Vec::new();
        let mut total = 0u64;
        for e in self.events.iter().filter(|e| e.ts >= since && e.secs > 0 && (e.kind == "ended" || e.kind == "closed")) {
            total += e.secs;
            if let Some(uid) = e.user_id {
                match acc.iter_mut().find(|a| a.user_id == uid) {
                    Some(a) => { a.secs += e.secs; a.name = e.name.clone(); }
                    None => acc.push(AccountPlay { user_id: uid, name: e.name.clone(), secs: e.secs }),
                }
            }
            if e.place_id != 0 {
                match games.iter_mut().find(|g| g.place_id == e.place_id) {
                    Some(g) => g.secs += e.secs,
                    None => games.push(GamePlay { place_id: e.place_id, secs: e.secs }),
                }
            }
        }
        acc.sort_by(|a, b| b.secs.cmp(&a.secs));
        games.sort_by(|a, b| b.secs.cmp(&a.secs));
        let mut drops = DropStats::default();
        let bump = |v: &mut Vec<(String, u64)>, k: String| match v.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => v.push((k, 1)),
        };
        for e in self.events.iter().filter(|e| e.ts >= since && e.kind == "drop") {
            drops.total += 1;
            // detail is "<keyword>: <OCR line>"
            bump(&mut drops.by_keyword, e.detail.split(": ").next().unwrap_or("").trim().to_string());
            bump(&mut drops.by_account, e.name.clone());
        }
        drops.by_keyword.sort_by(|a, b| b.1.cmp(&a.1));
        drops.by_account.sort_by(|a, b| b.1.cmp(&a.1));
        PlaytimeStats { total_secs: total, by_account: acc, by_game: games, drops }
    }

    /// Latest launch/ended/closed timestamp per account.
    pub fn last_played(&self) -> HashMap<u64, u64> {
        let mut m = HashMap::new();
        for e in self.events.iter().filter(|e| matches!(e.kind.as_str(), "launch" | "ended" | "closed")) {
            if let Some(u) = e.user_id {
                let t = m.entry(u).or_insert(0);
                *t = (*t).max(e.ts);
            }
        }
        m
    }
}

/// Live session timers keyed by process id.
#[derive(Default)]
pub struct Sessions {
    started: HashMap<u32, (u64, u64, Instant)>,
}

impl Sessions {
    pub fn start(&mut self, pid: u32, user: u64, place_id: u64) {
        self.started.insert(pid, (user, place_id, Instant::now()));
    }

    /// Returns (user id, elapsed, place id).
    pub fn end(&mut self, pid: u32) -> Option<(u64, Duration, u64)> {
        self.started.remove(&pid).map(|(u, p, t)| (u, t.elapsed(), p))
    }

    pub fn pids(&self) -> Vec<u32> {
        self.started.keys().copied().collect()
    }

    pub fn place(&self, pid: u32) -> Option<u64> {
        self.started.get(&pid).map(|(_, p, _)| *p)
    }

    pub fn elapsed_secs(&self, pid: u32) -> Option<u64> {
        self.started.get(&pid).map(|(_, _, t)| t.elapsed().as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir() -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("ram-history-{}-{n}", std::process::id()))
    }

    fn ev(ts: u64) -> Event {
        Event { ts, user_id: Some(1), name: "a".into(), kind: "launch".into(), detail: String::new(), secs: 0, place_id: 0 }
    }

    #[test]
    fn playtime_aggregates() {
        let mut h = History::default();
        let mk = |ts, uid, name: &str, kind: &str, secs, place_id| Event {
            ts, user_id: Some(uid), name: name.into(), kind: kind.into(), detail: String::new(), secs, place_id,
        };
        let now = 10 * 86_400;
        h.push(mk(1, 1, "old", "ended", 500, 5)); // outside 2-day window
        h.push(mk(now - 100, 1, "a", "ended", 60, 5));
        h.push(mk(now - 50, 2, "b", "closed", 300, 6));
        h.push(mk(now - 40, 1, "a", "ended", 30, 5));
        h.push(mk(now - 30, 1, "a", "launch", 999, 5)); // wrong kind
        let s = h.playtime(Some(2), now);
        assert_eq!(s.total_secs, 390);
        assert_eq!(s.by_account.iter().map(|a| (a.user_id, a.secs)).collect::<Vec<_>>(), vec![(2, 300), (1, 90)]);
        assert_eq!(s.by_game.iter().map(|g| (g.place_id, g.secs)).collect::<Vec<_>>(), vec![(6, 300), (5, 90)]);
        assert_eq!(h.playtime(None, now).total_secs, 890);
    }

    #[test]
    fn last_played_and_drops() {
        let mut h = History::default();
        let mk = |ts, uid, name: &str, kind: &str, detail: &str| Event {
            ts, user_id: Some(uid), name: name.into(), kind: kind.into(), detail: detail.into(), secs: 0, place_id: 0,
        };
        let now = 10 * 86_400;
        h.push(mk(100, 1, "a", "launch", ""));
        h.push(mk(300, 1, "a", "closed", ""));
        h.push(mk(200, 2, "b", "ended", ""));
        h.push(mk(900, 3, "c", "crash", "")); // not a play event
        let lp = h.last_played();
        assert_eq!((lp[&1], lp[&2], lp.get(&3)), (300, 200, None));

        h.push(mk(1, 1, "a", "drop", "Sword: old line")); // outside 2-day window
        h.push(mk(now - 30, 1, "a", "drop", "Sword: got Sword: x"));
        h.push(mk(now - 20, 2, "b", "drop", "Sword: y"));
        h.push(mk(now - 10, 2, "b", "drop", "Gem: z"));
        let d = h.playtime(Some(2), now).drops;
        assert_eq!(d.total, 3);
        assert_eq!(d.by_keyword, vec![("Sword".to_string(), 2), ("Gem".to_string(), 1)]);
        assert_eq!(d.by_account, vec![("b".to_string(), 2), ("a".to_string(), 1)]);
        assert_eq!(h.playtime(None, now).drops.total, 4);
        assert_eq!(History::default().playtime(None, now).drops.total, 0);
    }

    #[test]
    fn cap_and_order() {
        let mut h = History::default();
        for i in 0..520 {
            h.push(ev(i));
        }
        for i in 520..5100 {
            h.push(ev(i));
        }
        assert_eq!(h.events.len(), MAX_EVENTS);
        let r = h.recent(3);
        assert_eq!(r.iter().map(|e| e.ts).collect::<Vec<_>>(), vec![5099, 5098, 5097]);
        assert_eq!(h.events.front().unwrap().ts, 100);
        h.clear();
        assert!(h.recent(5).is_empty());
    }

    #[test]
    fn drops_evicted_before_playtime() {
        let mut h = History::default();
        let mk = |ts, kind: &str, detail: &str| Event {
            ts, user_id: Some(1), name: "a".into(), kind: kind.into(), detail: detail.into(), secs: 60, place_id: 1,
        };
        h.push(mk(1, "closed", ""));
        for i in 0..MAX_EVENTS as u64 + 10 {
            h.push(mk(2 + i, "drop", "Item: x"));
        }
        assert_eq!(h.events.len(), MAX_EVENTS);
        assert_eq!(h.playtime(None, 99_999).total_secs, 60);
        // keyword split is on ": ", so a colon inside the item name survives
        h.push(mk(99_000, "drop", "Time: Sword: line"));
        let d = h.playtime(None, 99_999).drops;
        assert!(d.by_keyword.iter().any(|k| k.0 == "Time"));
        let mut h2 = History::default();
        h2.push(mk(5, "drop", "Key:Part: line"));
        assert_eq!(h2.playtime(None, 99_999).drops.by_keyword[0].0, "Key:Part");
    }

    #[test]
    fn corrupt_and_missing_are_empty() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("h.json");
        assert!(History::load(&p).recent(1).is_empty());
        std::fs::write(&p, "{nope").unwrap();
        assert!(History::load(&p).recent(1).is_empty());
        assert_eq!(std::fs::read_to_string(d.join("h.json.bad")).unwrap(), "{nope");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn roundtrip() {
        let d = tmp_dir();
        let p = d.join("sub").join("h.json");
        let mut h = History::default();
        h.push(ev(1));
        h.push(ev(2));
        h.save(&p).unwrap();
        let l = History::load(&p);
        assert_eq!(l.recent(10), vec![ev(2), ev(1)]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn sessions() {
        let mut s = Sessions::default();
        s.start(10, 7, 99);
        assert!(s.elapsed_secs(10).is_some() && s.elapsed_secs(11).is_none());
        let (u, _, p) = s.end(10).unwrap();
        assert_eq!((u, p), (7, 99));
        assert!(s.end(10).is_none());
    }
}
