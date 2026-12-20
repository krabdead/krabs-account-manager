//! Expired-login alerts: a set of user ids whose cookie Roblox rejected. Never touches cookie text outside the request.
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

use crate::roblox::{cookie_header, TIMEOUT};
use crate::AppState;

const EVERY: Duration = Duration::from_secs(15 * 60);
const FIRST: Duration = Duration::from_secs(10);
const GAP: Duration = Duration::from_secs(2); // gentle on Roblox rate limits
const PARALLEL: usize = 4;

/// Pure set logic. ok: Some(true) valid, Some(false) rejected, None unknown (network error: leave as is).
/// Returns (set changed, flipped OK -> expired).
pub fn update(set: &mut HashSet<u64>, id: u64, ok: Option<bool>) -> (bool, bool) {
    match ok {
        Some(false) => {
            let flipped = set.insert(id);
            (flipped, flipped)
        }
        Some(true) => (set.remove(&id), false),
        None => (false, false),
    }
}

fn emit(state: &AppState) {
    let mut v: Vec<u64> = state.expired.lock().map(|s| s.iter().copied().collect()).unwrap_or_default();
    v.sort_unstable();
    if let Some(app) = state.app.get() {
        // tray tooltip is the only signal while the window is hidden
        if let Some(t) = app.tray_by_id("main") {
            let _ = t.set_tooltip(Some(if v.is_empty() { "Krab's Account Manager".to_string() } else { format!("Krab's Account Manager - {} login(s) expired", v.len()) }));
        }
        let _ = app.emit("login_alerts", v);
    }
}

/// Records one check result; logs history once per OK -> expired flip.
/// `probed`: the cookie that was checked; a result for an old cookie (re-logged in mid-check) is dropped.
pub fn record(state: &AppState, id: u64, probed: Option<&str>, ok: Option<bool>) {
    // drop results for accounts that were removed / locked / re-logged in while the request was in flight
    let name = match state.session.lock() {
        Ok(s) if s.password.is_some() => match s.accounts.iter().find(|a| a.user_id == id) {
            Some(a) if probed.map_or(true, |c| c == a.cookie) => a.name.clone(),
            _ => return,
        },
        _ => return,
    };
    let (changed, flipped) = match state.expired.lock() {
        Ok(mut set) => update(&mut set, id, ok),
        Err(_) => return,
    };
    if flipped {
        crate::log_event(state, Some(id), &name, "login_expired", "Login expired".into());
    }
    if changed {
        emit(state);
    }
}

/// Drops one id (account removed or re-logged in).
pub fn forget(state: &AppState, id: u64) {
    if state.expired.lock().map(|mut s| s.remove(&id)).unwrap_or(false) {
        emit(state);
    }
}

/// Clears everything (lock, reset_all).
pub fn clear(state: &AppState) {
    if state.expired.lock().map(|mut s| std::mem::take(&mut *s).len() > 0).unwrap_or(false) {
        emit(state);
    }
}

/// Only HTTP 401 means expired; 403 / 429 / network errors are unknown (status::robux treats 403 as invalid, too eager here).
async fn probe(client: &reqwest::Client, cookie: &str, id: u64) -> Option<bool> {
    let r = client
        .get(format!("https://economy.roblox.com/v1/users/{id}/currency"))
        .header("Cookie", cookie_header(cookie))
        .header("Referer", "https://www.roblox.com/")
        .timeout(TIMEOUT)
        .send()
        .await
        .ok()?;
    match r.status().as_u16() {
        401 => Some(false),
        200 => Some(true),
        _ => None,
    }
}

pub async fn watch_loop(app: tauri::AppHandle) {
    let mut due: Option<Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let state = app.state::<AppState>();
        let accts: Vec<(u64, String)> = match state.session.lock() {
            Ok(s) if s.password.is_some() => s.accounts.iter().map(|a| (a.user_id, a.cookie.clone())).collect(),
            _ => {
                due = None; // locked: restart the schedule on next unlock
                continue;
            }
        };
        let d = *due.get_or_insert_with(|| Instant::now() + FIRST);
        if Instant::now() < d {
            continue;
        }
        due = Some(Instant::now() + EVERY);
        // 4 at a time, GAP between batches: many accounts must not stretch a cycle to minutes
        for batch in accts.chunks(PARALLEL) {
            let tasks: Vec<_> = batch
                .iter()
                .cloned()
                .map(|(id, cookie)| {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<AppState>();
                        let mut ok = probe(&state.client, &cookie, id).await;
                        if ok == Some(false) {
                            // expired only if two checks in a row say so
                            tokio::time::sleep(Duration::from_secs(5)).await;
                            ok = probe(&state.client, &cookie, id).await;
                        }
                        record(&state, id, Some(&cookie), ok);
                    })
                })
                .collect();
            for t in tasks {
                let _ = t.await;
            }
            tokio::time::sleep(GAP).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flip_logic() {
        let mut s = HashSet::new();
        assert_eq!(update(&mut s, 1, Some(true)), (false, false));
        assert_eq!(update(&mut s, 1, Some(false)), (true, true)); // OK -> expired
        assert_eq!(update(&mut s, 1, Some(false)), (false, false)); // already expired: no repeat
        assert_eq!(update(&mut s, 1, None), (false, false)); // unknown keeps it
        assert!(s.contains(&1));
        assert_eq!(update(&mut s, 1, Some(true)), (true, false)); // recovered
        assert!(s.is_empty());
        assert_eq!(update(&mut s, 2, None), (false, false)); // unknown never flags
        assert!(s.is_empty());
    }
}
