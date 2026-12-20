//! Discord webhook alerts. Fire-and-forget through one queue (Discord allows ~5 requests / 2 s per webhook).
//! Never log, emit or return the webhook URL.
//!
//! CONTRACT: `notify(app, kind, name, detail, png)`, command `test_discord`.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const CAP: usize = 30;
/// Queued messages holding a screenshot (each is MBs); older ones lose the image, not the alert.
const IMG_CAP: usize = 6;
/// Discord's attachment limit is higher, but keep requests small.
const MAX_PNG: usize = 7 * 1024 * 1024;
const RETRIES: usize = 3;
const GAP: Duration = Duration::from_millis(450);

struct Msg {
    payload: Value,
    png: Option<Arc<Vec<u8>>>,
}

static QUEUE: Mutex<VecDeque<Msg>> = Mutex::new(VecDeque::new());
static STARTED: AtomicBool = AtomicBool::new(false);
/// No request before this instant (set by 429 retry_after, shared by test and worker sends).
static NEXT_OK: Mutex<Option<Instant>> = Mutex::new(None);

/// Own client: a webhook URL must never be followed through a redirect, and the shared client may follow them.
fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("discord http client")
    })
}

/// Forget-password reset: drops everything still queued.
pub fn wipe() {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn wanted(webhook: &str, events: &[String], kind: &str) -> bool {
    !webhook.is_empty() && events.iter().any(|e| e == kind)
}

fn strip_image(p: &mut Value) {
    if let Some(e) = p["embeds"][0].as_object_mut() {
        e.remove("image");
    }
}

fn push(q: &mut VecDeque<Msg>, m: Msg) {
    q.push_back(m);
    while q.len() > CAP {
        q.pop_front();
    }
    while q.iter().filter(|m| m.png.is_some()).count() > IMG_CAP {
        if let Some(m) = q.iter_mut().find(|m| m.png.is_some()) {
            m.png = None;
            strip_image(&mut m.payload);
        }
    }
}

fn payload(kind: &str, name: &str, detail: &str, with_image: bool) -> Value {
    let (title, color) = match kind {
        "drop" => ("Rare drop!", 0xf472b6),
        "gave_up" => ("Gave up rejoining", 0xfb7185),
        "rejoin" => ("Rejoined", 0x4ade80),
        "login_expired" => ("Login expired", 0xfb7185),
        "ended" => ("Session ended", 0x9488b3),
        k => (k, 0x9488b3),
    };
    let description: String = format!("**{name}** — {detail}").chars().take(1000).collect();
    let mut embed = json!({ "title": title, "description": description, "color": color });
    if with_image {
        embed["image"] = json!({ "url": "attachment://drop.png" });
    }
    json!({ "username": "Krab's Account Manager", "embeds": [embed] })
}

enum Sent {
    Ok,
    Retry(f64),
    Fail(String),
}

/// One POST. Errors carry no URL.
async fn send(client: &reqwest::Client, url: &str, p: &Value, png: Option<&[u8]>) -> Sent {
    let req = client.post(url).timeout(Duration::from_secs(15)); // a stalled request must not stop the queue
    let req = match png {
        Some(b) => {
            let part = reqwest::multipart::Part::bytes(b.to_vec()).file_name("drop.png");
            let Ok(part) = part.mime_str("image/png") else { return Sent::Fail("bad image".into()) };
            let form = reqwest::multipart::Form::new().text("payload_json", p.to_string()).part("files[0]", part);
            req.multipart(form)
        }
        None => req.json(p),
    };
    match req.send().await {
        Err(e) => Sent::Fail(e.without_url().to_string()),
        Ok(r) if r.status().is_success() => Sent::Ok,
        Ok(r) if r.status().as_u16() == 429 => {
            let v: Value = r.json().await.unwrap_or_default();
            Sent::Retry(v["retry_after"].as_f64().unwrap_or(1.0).clamp(0.0, 30.0))
        }
        Ok(r) => Sent::Fail(format!("Discord answered {}", r.status().as_u16())),
    }
}

/// Waits out NEXT_OK, then sends once.
async fn send_paced(url: &str, p: &Value, png: Option<&[u8]>) -> Sent {
    let wait = NEXT_OK.lock().unwrap_or_else(|e| e.into_inner()).and_then(|t| t.checked_duration_since(Instant::now()));
    if let Some(w) = wait {
        tokio::time::sleep(w).await;
    }
    let r = send(client(), url, p, png).await;
    if let Sent::Retry(s) = &r {
        *NEXT_OK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + Duration::from_secs_f64(*s));
    }
    r
}

/// One message: up to RETRIES retries on 429; an image that is too big or fails to upload is resent without it.
async fn deliver(url: String, mut m: Msg) {
    if m.png.as_ref().is_some_and(|b| b.len() > MAX_PNG) {
        m.png = None;
        strip_image(&mut m.payload);
    }
    let mut retries = 0;
    loop {
        match send_paced(&url, &m.payload, m.png.as_deref().map(|v| v.as_slice())).await {
            Sent::Ok => return,
            Sent::Retry(_) if retries < RETRIES => retries += 1,
            Sent::Retry(_) => return,
            Sent::Fail(_) if m.png.is_some() => {
                m.png = None;
                strip_image(&mut m.payload);
            }
            Sent::Fail(_) => return,
        }
    }
}

async fn worker() {
    loop {
        let m = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        let Some(m) = m else {
            tokio::time::sleep(Duration::from_millis(300)).await;
            continue;
        };
        let url = crate::dropcfg::current().discord_webhook;
        if url.is_empty() {
            continue;
        }
        // own task: a panic in one delivery is caught here and doesn't end the worker (alerts would stop for good)
        let _ = tauri::async_runtime::spawn(deliver(url, m)).await;
        tokio::time::sleep(GAP).await;
    }
}

/// Queues an alert if `kind` is in dropcfg::current().discord_events and a webhook is set. Never blocks, never fails.
/// `png` (drops only) is attached as multipart `files[0]`.
pub fn notify(_app: &AppHandle, kind: &str, name: &str, detail: &str, png: Option<Vec<u8>>) {
    let cfg = crate::dropcfg::current();
    if !wanted(&cfg.discord_webhook, &cfg.discord_events, kind) {
        return;
    }
    let p = payload(kind, name, detail, png.is_some());
    push(&mut QUEUE.lock().unwrap_or_else(|e| e.into_inner()), Msg { payload: p, png: png.map(Arc::new) });
    if !STARTED.swap(true, Ordering::SeqCst) {
        tauri::async_runtime::spawn(worker());
    }
}

/// Sends a test message now; Err with a short reason (no URL) if Discord refuses or no webhook is set.
#[tauri::command]
pub async fn test_discord(_app: AppHandle) -> Result<(), String> {
    let url = crate::dropcfg::current().discord_webhook;
    if url.is_empty() {
        return Err("No Discord webhook set".into());
    }
    let p = json!({ "username": "Krab's Account Manager", "embeds": [{
        "title": "Test alert", "description": "Test alert — Discord alerts work.", "color": 0x4ade80 }] });
    match send_paced(&url, &p, None).await {
        Sent::Ok => Ok(()),
        Sent::Retry(_) => Err("Discord is rate limiting, try again in a moment".into()),
        Sent::Fail(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_colors_and_image() {
        let p = payload("drop", "Bob", "Mythic Sword", true);
        let e = &p["embeds"][0];
        assert_eq!(e["title"], "Rare drop!");
        assert_eq!(e["color"], 0xf472b6);
        assert_eq!(e["description"], "**Bob** — Mythic Sword");
        assert_eq!(e["image"]["url"], "attachment://drop.png");
        assert_eq!(p["username"], "Krab's Account Manager");
        let p = payload("login_expired", "A", "d", false);
        assert_eq!(p["embeds"][0]["title"], "Login expired");
        assert_eq!(p["embeds"][0]["color"], 0xfb7185);
        assert!(p["embeds"][0].get("image").is_none());
        assert_eq!(payload("rejoin", "A", "d", false)["embeds"][0]["color"], 0x4ade80);
        assert_eq!(payload("ended", "A", "d", false)["embeds"][0]["title"], "Session ended");
        assert_eq!(payload("gave_up", "A", "d", false)["embeds"][0]["title"], "Gave up rejoining");
        assert_eq!(payload("weird", "A", "d", false)["embeds"][0]["title"], "weird");
    }

    #[test]
    fn description_truncates() {
        let p = payload("drop", "n", &"é".repeat(2000), false);
        assert_eq!(p["embeds"][0]["description"].as_str().unwrap().chars().count(), 1000);
    }

    #[test]
    fn queue_drops_oldest() {
        let mut q = VecDeque::new();
        for i in 0..CAP + 5 {
            push(&mut q, Msg { payload: json!(i), png: None });
        }
        assert_eq!(q.len(), CAP);
        assert_eq!(q.front().unwrap().payload, json!(5));
    }

    #[test]
    fn image_cap_strips_oldest_image_keeps_alert() {
        let mut q = VecDeque::new();
        for _ in 0..IMG_CAP + 2 {
            push(&mut q, Msg { payload: payload("drop", "n", "d", true), png: Some(Arc::new(vec![1])) });
        }
        assert_eq!(q.len(), IMG_CAP + 2);
        assert_eq!(q.iter().filter(|m| m.png.is_some()).count(), IMG_CAP);
        assert!(q[0].png.is_none() && q[0].payload["embeds"][0].get("image").is_none());
        assert!(q[IMG_CAP + 1].payload["embeds"][0].get("image").is_some());
    }

    #[test]
    fn filtering() {
        let ev = vec!["drop".to_string()];
        assert!(wanted("https://x", &ev, "drop"));
        assert!(!wanted("https://x", &ev, "ended"));
        assert!(!wanted("", &ev, "drop"));
    }
}
