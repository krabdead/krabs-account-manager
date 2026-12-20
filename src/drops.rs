//! Games page: spot rare drops by reading Roblox windows with Windows' built-in OCR.
//! Screen only: no injection, no memory reads, no input sent to Roblox.

use crate::{log_event, roblox::LaunchTarget, settings, AppState};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

const DEDUPE: Duration = Duration::from_secs(60);
const KEEP: usize = 100;
pub const MINIMIZED: &str = "Window is minimized â€” Windows can't capture it. Restore it to scan.";

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DropHit {
    pub ts: u64,
    pub user_id: u64,
    pub name: String,
    pub place_id: u64,
    pub keyword: String,
    pub text: String,
}

/// Recent drops (newest first) + the (account, keyword) pairs seen lately, for the 60 s dedupe.
pub struct Feed {
    recent: VecDeque<DropHit>,
    seen: Vec<(u64, String, Instant)>,
}

impl Feed {
    pub const fn new() -> Self {
        Feed { recent: VecDeque::new(), seen: Vec::new() }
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

    pub fn push(&mut self, d: DropHit) {
        self.recent.push_front(d);
        self.recent.truncate(KEEP);
    }

    pub fn recent(&self, n: usize) -> Vec<DropHit> {
        self.recent.iter().take(n).cloned().collect()
    }
}

pub static FEED: Mutex<Feed> = Mutex::new(Feed::new());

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

/// Every 3 s: OCR the windows of accounts in an enabled watched game, report keyword hits.
pub async fn scan_loop(app: AppHandle) {
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let state = app.state::<AppState>();
        let watches: Vec<settings::GameWatch> = settings::load(&settings::settings_file())
            .game_watches
            .into_iter()
            .filter(|w| w.enabled && !w.keywords.is_empty())
            .collect();
        let jobs: Vec<_> = clients(&state)
            .into_iter()
            .filter_map(|(u, n, h, p)| watches.iter().find(|w| Some(w.place_id) == p).map(|w| (u, n, h, w.clone())))
            .collect();
        if jobs.is_empty() {
            continue;
        }
        // OCR blocks (WinRT .join()), keep it off the async workers
        let Ok(found) = tauri::async_runtime::spawn_blocking(move || {
            jobs.into_iter()
                .filter_map(|(u, n, h, w)| scan(h).ok().map(|lines| (u, n, w.place_id, find(&lines, &w.keywords))))
                .collect::<Vec<_>>()
        })
        .await
        else {
            continue;
        };
        for (user_id, name, place_id, hits) in found {
            for (keyword, text) in hits {
                let Ok(mut feed) = FEED.lock() else { continue };
                if !feed.fresh(user_id, &keyword, Instant::now()) {
                    continue;
                }
                let d = DropHit { ts: now_secs(), user_id, name: name.clone(), place_id, keyword, text };
                feed.push(d.clone());
                drop(feed);
                let _ = app.emit("drop", &d);
                log_event(&state, Some(user_id), &name, "drop", format!("{}: {}", d.keyword, d.text));
            }
        }
    }
}

// ---- capture + OCR ----

/// OCR lines of a Roblox window. Err(MINIMIZED) for minimized windows.
pub fn scan(hwnd: isize) -> Result<Vec<String>, String> {
    let (w, h, px) = capture(hwnd)?;
    ocr(w, h, &px)
}

/// BGRA pixels (top-down, alpha forced opaque) of the whole window.
fn capture(hwnd: isize) -> Result<(i32, i32, Vec<u8>), String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow};
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain GDI calls on handles created and freed here; hwnd validity is checked first
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("Window is gone".into());
        }
        if IsIconic(hwnd) != 0 {
            return Err(MINIMIZED.into());
        }
        // PrintWindow waits on the window's thread with no timeout: a frozen client would stall every scan
        if crate::grid::is_hung(hwnd) {
            return Err("Window is not responding".into());
        }
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 || w > 8192 || h > 8192 {
            return Err("Window has no usable size".into());
        }
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bmp);
        // 2 = PW_RENDERFULLCONTENT: copies DWM's image, works for DirectX windows like Roblox
        let printed = PrintWindow(hwnd, dc, 2) != 0;
        SelectObject(dc, old); // GetDIBits needs the bitmap out of any DC
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let got = GetDIBits(screen, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        if !printed || got == 0 {
            return Err("Could not capture the window".into());
        }
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        Ok((w, h, px))
    }
}

/// Halves the image (nearest pixel) until it fits `max` on both sides.
fn shrink(mut w: i32, mut h: i32, mut px: Vec<u8>, max: i32) -> (i32, i32, Vec<u8>) {
    while w > max || h > max {
        let (nw, nh) = (w / 2, h / 2);
        let mut out = Vec::with_capacity((nw * nh * 4) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let i = (((y * 2) * w + x * 2) * 4) as usize;
                out.extend_from_slice(&px[i..i + 4]);
            }
        }
        (w, h, px) = (nw, nh, out);
    }
    (w, h, px)
}

fn ocr(w: i32, h: i32, px: &[u8]) -> Result<Vec<String>, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    let run = || -> windows::core::Result<Vec<String>> {
        let max = OcrEngine::MaxImageDimension()? as i32;
        let (w, h, px) = shrink(w, h, px.to_vec(), max);
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let writer = DataWriter::new()?;
        writer.WriteBytes(&px)?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, w, h)?;
        let res = engine.RecognizeAsync(&bmp)?.join()?;
        res.Lines()?.into_iter().map(|l| l.Text().map(|t| t.to_string_lossy())).collect()
    };
    run().map_err(|e| format!("Windows OCR failed: {}", e.message()))
}

// ---- commands ----

#[tauri::command]
pub fn drop_feed(limit: Option<usize>) -> Vec<DropHit> {
    FEED.lock().map(|f| f.recent(limit.unwrap_or(50).min(KEEP))).unwrap_or_default()
}

/// OCR text of this account's window right now, to tune keywords.
#[tauri::command]
pub async fn test_drop_scan(user_id: u64, state: State<'_, AppState>) -> Result<String, String> {
    let hwnd = clients(&state).into_iter().find(|c| c.0 == user_id).map(|c| c.2).ok_or("This account has no Roblox window open")?;
    let lines = tauri::async_runtime::spawn_blocking(move || scan(hwnd)).await.map_err(|e| e.to_string())??;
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
    }

    #[test]
    fn feed_keeps_newest_100() {
        let mut f = Feed::new();
        for i in 0..150 {
            f.push(DropHit { ts: i, user_id: 1, name: "a".into(), place_id: 1, keyword: "k".into(), text: String::new() });
        }
        let r = f.recent(500);
        assert_eq!((r.len(), r[0].ts, r[99].ts), (100, 149, 50));
    }

    #[test]
    fn place_of_targets() {
        assert_eq!(place_of(&LaunchTarget::Place(7)), Some(7));
        assert_eq!(place_of(&LaunchTarget::Private { place_id: 8, link_code: "x".into() }), Some(8));
        assert_eq!(place_of(&LaunchTarget::Follow { user_id: 1 }), None);
        assert_eq!(place_of(&LaunchTarget::Home), None);
    }

    /// Real capture + OCR on whatever window is in front: `cargo test --lib -- --ignored ocr_foreground`.
    #[test]
    #[ignore]
    fn ocr_foreground() {
        let h = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
        let lines = scan(h).unwrap();
        println!("{} lines: {:?}", lines.len(), lines.iter().take(5).collect::<Vec<_>>());
        assert!(!lines.is_empty());
    }

    #[test]
    fn shrink_halves_to_fit() {
        let (w, h, px) = shrink(10, 4, vec![9; 10 * 4 * 4], 4);
        assert_eq!((w, h, px.len()), (2, 1, 2 * 4));
    }
}
