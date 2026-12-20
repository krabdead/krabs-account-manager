//! Discord webhook alerts. Fire-and-forget through one queue (Discord allows ~5 requests / 2 s per webhook).
//! Never log, emit or return the webhook URL.
//!
//! CONTRACT: `notify(app, kind, name, detail, png)`, command `test_discord`.

use tauri::AppHandle;

/// Queues an alert if `kind` is in dropcfg::current().discord_events and a webhook is set. Never blocks, never fails.
/// `png` (drops only) is attached as multipart `files[0]`.
pub fn notify(_app: &AppHandle, _kind: &str, _name: &str, _detail: &str, _png: Option<Vec<u8>>) {
    todo!("discord agent")
}

/// Sends a test message now; Err with a short reason (no URL) if Discord refuses or no webhook is set.
#[tauri::command]
pub async fn test_discord(_app: AppHandle) -> Result<(), String> {
    todo!("discord agent")
}
