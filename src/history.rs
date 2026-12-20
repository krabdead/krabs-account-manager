//! Session history log (JSON next to settings) and a live session timer.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_EVENTS: usize = 500;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    /// Unix seconds.
    pub ts: u64,
    pub user_id: Option<u64>,
    pub name: String,
    /// "launch" | "closed" | "crash" | "rejoin" | "rejoin_failed" | "gave_up"
    pub kind: String,
    pub detail: String,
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
        let events = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<VecDeque<Event>>(&b).ok())
            .unwrap_or_default();
        let mut h = History { events };
        while h.events.len() > MAX_EVENTS {
            h.events.pop_front();
        }
        h
    }

    pub fn push(&mut self, ev: Event) {
        self.events.push_back(ev);
        while self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
    }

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
}

/// Live session timers keyed by process id.
#[derive(Default)]
pub struct Sessions {
    started: HashMap<u32, (u64, Instant)>,
}

impl Sessions {
    pub fn start(&mut self, pid: u32, user: u64) {
        self.started.insert(pid, (user, Instant::now()));
    }

    pub fn end(&mut self, pid: u32) -> Option<(u64, Duration)> {
        self.started.remove(&pid).map(|(u, t)| (u, t.elapsed()))
    }

    pub fn pids(&self) -> Vec<u32> {
        self.started.keys().copied().collect()
    }

    pub fn elapsed_secs(&self, pid: u32) -> Option<u64> {
        self.started.get(&pid).map(|(_, t)| t.elapsed().as_secs())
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
        Event { ts, user_id: Some(1), name: "a".into(), kind: "launch".into(), detail: String::new() }
    }

    #[test]
    fn cap_and_order() {
        let mut h = History::default();
        for i in 0..520 {
            h.push(ev(i));
        }
        assert_eq!(h.events.len(), 500);
        let r = h.recent(3);
        assert_eq!(r.iter().map(|e| e.ts).collect::<Vec<_>>(), vec![519, 518, 517]);
        assert_eq!(h.events.front().unwrap().ts, 20);
        h.clear();
        assert!(h.recent(5).is_empty());
    }

    #[test]
    fn corrupt_and_missing_are_empty() {
        let d = tmp_dir();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("h.json");
        assert!(History::load(&p).recent(1).is_empty());
        std::fs::write(&p, "{nope").unwrap();
        assert!(History::load(&p).recent(1).is_empty());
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
        s.start(10, 7);
        assert!(s.elapsed_secs(10).is_some() && s.elapsed_secs(11).is_none());
        let (u, _) = s.end(10).unwrap();
        assert_eq!(u, 7);
        assert!(s.end(10).is_none());
    }
}
