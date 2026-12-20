//! Auto-rejoin decision logic. Pure: time and liveness are passed in, nothing is spawned.
use std::time::{Duration, Instant};

/// Roblox bot checks: launches must be spaced at least this far apart.
pub const MIN_GAP: Duration = Duration::from_secs(18);
const BACKOFF: [u64; 5] = [10, 30, 60, 120, 300];
const STABLE: Duration = Duration::from_secs(120);
const GIVE_UP_WINDOW: Duration = Duration::from_secs(600);
const GIVE_UP_FAILS: usize = 6;

pub struct Watch {
    pub user_id: u64,
    pub pid: u32,
    pub target: String,
    pub fails: u32,
    pub next_try: Option<Instant>,
    pub gave_up: bool,
    fail_times: Vec<Instant>,
    launched_at: Option<Instant>,
    inflight: bool, // relaunch handed out, waiting for launched()/failed()
}

#[derive(Default)]
pub struct Rejoiner {
    watches: Vec<Watch>,
    last_launch: Option<Instant>,
    closed: Vec<u64>, // closed by the user, waiting for take_closed()
}

impl Watch {
    fn record_failure(&mut self, now: Instant) {
        self.fails += 1;
        self.fail_times.push(now);
        self.fail_times.retain(|t| now.duration_since(*t) <= GIVE_UP_WINDOW);
        if self.fail_times.len() >= GIVE_UP_FAILS {
            self.gave_up = true;
            self.next_try = None;
        } else {
            let secs = BACKOFF[(self.fails as usize - 1).min(BACKOFF.len() - 1)];
            self.next_try = Some(now + Duration::from_secs(secs));
        }
    }
}

impl Rejoiner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn track(&mut self, user_id: u64, pid: u32, target: String) {
        self.untrack(user_id);
        self.watches.push(Watch {
            user_id,
            pid,
            target,
            fails: 0,
            next_try: None,
            gave_up: false,
            fail_times: Vec::new(),
            launched_at: None,
            inflight: false,
        });
    }

    /// User closed it on purpose: never rejoin.
    pub fn untrack(&mut self, user_id: u64) {
        self.watches.retain(|w| w.user_id != user_id);
    }

    /// Any launch (manual too) restarts the MIN_GAP before the next rejoin.
    pub fn note_launch(&mut self, now: Instant) {
        self.last_launch = Some(now);
    }

    pub fn watches(&self) -> &[Watch] {
        &self.watches
    }

    #[cfg(test)]
    pub fn gave_up(&self, user_id: u64) -> bool {
        self.watches.iter().any(|w| w.user_id == user_id && w.gave_up)
    }

    /// Users whose client on_poll saw closed on purpose (now untracked); drains the list.
    pub fn take_closed(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.closed)
    }

    /// Accounts to relaunch now: at most one per call, none while `launching`.
    pub fn on_poll(
        &mut self,
        now: Instant,
        alive: impl Fn(u32) -> bool,
        launching: bool,
        // shortcut: a crash right after the user clicked into the window looks like a close, upgrade by checking the exit code
        user_closed: impl Fn(u32) -> bool,
    ) -> Vec<(u64, String)> {
        let mut closed = vec![];
        for w in self.watches.iter_mut().filter(|w| !w.gave_up && !w.inflight && w.next_try.is_none()) {
            if alive(w.pid) {
                if w.launched_at.is_some_and(|t| now.duration_since(t) > STABLE) {
                    w.fails = 0;
                    w.fail_times.clear();
                    w.launched_at = None;
                }
            } else if user_closed(w.pid) {
                closed.push(w.user_id);
            } else {
                if w.launched_at.is_some_and(|t| now.duration_since(t) > STABLE) {
                    w.fails = 0;
                    w.fail_times.clear();
                }
                w.launched_at = None;
                w.record_failure(now);
            }
        }
        self.watches.retain(|w| !closed.contains(&w.user_id));
        self.closed.extend(closed);
        if launching || self.last_launch.is_some_and(|t| now.duration_since(t) < MIN_GAP) {
            return vec![];
        }
        let due = self
            .watches
            .iter_mut()
            .filter(|w| !w.gave_up && !w.inflight && w.next_try.is_some_and(|t| t <= now))
            .min_by_key(|w| w.next_try);
        match due {
            Some(w) => {
                w.inflight = true;
                w.next_try = None;
                self.last_launch = Some(now);
                vec![(w.user_id, w.target.clone())]
            }
            None => vec![],
        }
    }

    /// Relaunch succeeded; backoff resets once the new pid stays alive > 2 min.
    pub fn launched(&mut self, user_id: u64, new_pid: u32, now: Instant) {
        if let Some(w) = self.watches.iter_mut().find(|w| w.user_id == user_id) {
            w.pid = new_pid;
            w.inflight = false;
            w.next_try = None;
            w.launched_at = Some(now);
        }
    }

    /// Relaunch skipped (launcher busy): try again in 5 s, no failure counted.
    pub fn postpone(&mut self, user_id: u64, now: Instant) {
        if let Some(w) = self.watches.iter_mut().find(|w| w.user_id == user_id) {
            w.inflight = false;
            w.next_try = Some(now + Duration::from_secs(5));
        }
    }

    /// Relaunch attempt failed.
    pub fn failed(&mut self, user_id: u64, now: Instant) {
        if let Some(w) = self.watches.iter_mut().find(|w| w.user_id == user_id) {
            w.inflight = false;
            w.record_failure(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }
    fn dead(_: u32) -> bool {
        false
    }
    fn up(_: u32) -> bool {
        true
    }
    fn never(_: u32) -> bool {
        false
    }

    #[test]
    fn user_close_is_not_a_crash() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        r.track(2, 11, "q".into());
        // only pid 10 was in the foreground just before dying
        assert!(r.on_poll(t, dead, false, |p| p == 10).is_empty());
        assert_eq!(r.take_closed(), vec![1]);
        assert!(r.take_closed().is_empty());
        assert_eq!(r.watches().len(), 1); // 2 still tracked, treated as crash
        assert_eq!(r.on_poll(t + s(10), dead, false, never), vec![(2, "q".to_string())]);
    }

    #[test]
    fn postpone_retries_without_failure() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        r.on_poll(t, dead, false, never);
        assert_eq!(r.on_poll(t + s(10), dead, false, never).len(), 1);
        r.postpone(1, t + s(10));
        assert_eq!(r.watches()[0].fails, 1); // only the original death
        assert!(r.on_poll(t + s(14), dead, false, never).is_empty());
        assert_eq!(r.on_poll(t + s(28), dead, false, never).len(), 1); // 5 s up, MIN_GAP passed
        assert_eq!(r.watches()[0].fails, 1);
    }

    #[test]
    fn alive_does_nothing() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        assert!(r.on_poll(t + s(500), up, false, never).is_empty());
    }

    #[test]
    fn dead_relaunches_after_grace() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "place".into());
        assert!(r.on_poll(t, dead, false, never).is_empty());
        assert!(r.on_poll(t + s(9), dead, false, never).is_empty());
        assert_eq!(r.on_poll(t + s(10), dead, false, never), vec![(1, "place".to_string())]);
        // handed out once only
        assert!(r.on_poll(t + s(30), dead, false, never).is_empty());
    }

    #[test]
    fn untrack_prevents_rejoin() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        r.on_poll(t, dead, false, never);
        r.untrack(1);
        assert!(r.on_poll(t + s(60), dead, false, never).is_empty());
        assert!(r.watches().is_empty());
    }

    #[test]
    fn launching_blocks() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        r.on_poll(t, dead, false, never);
        assert!(r.on_poll(t + s(20), dead, true, never).is_empty());
        assert_eq!(r.on_poll(t + s(22), dead, false, never).len(), 1);
    }

    #[test]
    fn backoff_sequence_and_give_up() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        let mut now = t;
        r.on_poll(now, dead, false, never); // death 1 -> +10
        for delay in [10u64, 30, 60, 120, 300] {
            assert!(r.on_poll(now + s(delay - 1), dead, false, never).is_empty(), "early {delay}");
            now += s(delay);
            assert_eq!(r.on_poll(now, dead, false, never).len(), 1, "due {delay}");
            r.failed(1, now);
        }
        assert!(r.gave_up(1)); // 6 failures inside 10 min (520 s)
        assert!(r.on_poll(now + s(1000), dead, false, never).is_empty());
    }

    #[test]
    fn failures_outside_window_do_not_give_up() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        let mut now = t;
        r.on_poll(now, dead, false, never);
        for _ in 0..8 {
            now += s(400); // always past the 10 min window pile-up
            r.on_poll(now, dead, false, never);
            r.failed(1, now);
        }
        assert!(!r.gave_up(1));
        assert_eq!(r.watches()[0].next_try, Some(now + s(300))); // capped
    }

    #[test]
    fn min_gap_between_launches() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "a".into());
        r.track(2, 11, "b".into());
        r.on_poll(t, dead, false, never);
        let first = r.on_poll(t + s(10), dead, false, never);
        assert_eq!(first.len(), 1); // one per poll
        assert!(r.on_poll(t + s(11), dead, false, never).is_empty());
        assert!(r.on_poll(t + s(27), dead, false, never).is_empty()); // 17 s
        assert_eq!(r.on_poll(t + s(28), dead, false, never).len(), 1); // 18 s
    }

    #[test]
    fn stable_relaunch_resets_backoff() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        r.on_poll(t, dead, false, never);
        r.on_poll(t + s(10), dead, false, never);
        r.launched(1, 20, t + s(12));
        assert_eq!(r.watches()[0].pid, 20);
        assert_eq!(r.watches()[0].fails, 1);
        r.on_poll(t + s(12 + 121), up, false, never);
        assert_eq!(r.watches()[0].fails, 0);
        // dies again: back to the 10 s grace
        r.on_poll(t + s(200), dead, false, never);
        assert_eq!(r.watches()[0].next_try, Some(t + s(210)));
    }

    #[test]
    fn quick_crash_after_relaunch_backs_off_more() {
        let t = Instant::now();
        let mut r = Rejoiner::new();
        r.track(1, 10, "p".into());
        r.on_poll(t, dead, false, never);
        r.on_poll(t + s(10), dead, false, never);
        r.launched(1, 20, t + s(12));
        r.on_poll(t + s(40), dead, false, never); // died within 2 min
        assert_eq!(r.watches()[0].next_try, Some(t + s(70))); // 30 s step
    }
}
