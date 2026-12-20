//! Discord webhook alerts. Fire-and-forget through one queue (Discord allows ~5 requests / 2 s per webhook).
//! Never log, emit or return the webhook URL.
//!
//! CONTRACT: `notify(app, kind, name, detail, png)`, command `test_discord`.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const CAP: usize = 30;
const GAP: Duration = Duration::from_millis(450);

struct Msg {
    payload: Value,
    png: Option<Vec<u8>>,
}

static QUEUE: Mutex<VecDeque<Msg>> = Mutex::new(VecDeque::new());
static STARTED: AtomicBool = AtomicBool::new(false);

fn wanted(webhook: &str, events: &[String], kind: &str) -> bool {
    !webhook.is_empty() && events.iter().any(|e| e == kind)
}

fn push(q: &mut VecDeque<Msg>, m: Msg) {
    q.push_back(m);
    while q.len() > CAP {
        q.pop_front();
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

async fn worker(app: AppHandle) {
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
        let client = app.state::<crate::AppState>().client.clone();
        if let Sent::Retry(s) = send(&client, &url, &m.payload, m.png.as_deref()).await {
            tokio::time::sleep(Duration::from_secs_f64(s)).await;
            let _ = send(&client, &url, &m.payload, m.png.as_deref()).await;
        }
        tokio::time::sleep(GAP).await;
    }
}

/// Queues an alert if `kind` is in dropcfg::current().discord_events and a webhook is set. Never blocks, never fails.
/// `png` (drops only) is attached as multipart `files[0]`.
pub fn notify(app: &AppHandle, kind: &str, name: &str, detail: &str, png: Option<Vec<u8>>) {
    let cfg = crate::dropcfg::current();
    if !wanted(&cfg.discord_webhook, &cfg.discord_events, kind) {
        return;
    }
    let p = payload(kind, name, detail, png.is_some());
    push(&mut QUEUE.lock().unwrap_or_else(|e| e.into_inner()), Msg { payload: p, png });
    if !STARTED.swap(true, Ordering::SeqCst) {
        tauri::async_runtime::spawn(worker(app.clone()));
    }
}

/// Sends a test message now; Err with a short reason (no URL) if Discord refuses or no webhook is set.
#[tauri::command]
pub async fn test_discord(app: AppHandle) -> Result<(), String> {
    let url = crate::dropcfg::current().discord_webhook;
    if url.is_empty() {
        return Err("No Discord webhook set".into());
    }
    let client = app.state::<crate::AppState>().client.clone();
    let p = json!({ "username": "Krab's Account Manager", "embeds": [{
        "title": "Test alert", "description": "Test alert — Discord alerts work.", "color": 0x4ade80 }] });
    match send(&client, &url, &p, None).await {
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
    fn filtering() {
        let ev = vec!["drop".to_string()];
        assert!(wanted("https://x", &ev, "drop"));
        assert!(!wanted("https://x", &ev, "ended"));
        assert!(!wanted("", &ev, "drop"));
    }
}
