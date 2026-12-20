//! Roblox web calls + launching the Player. Cookies never go in URLs or error text.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand::Rng;

pub(crate) const TIMEOUT: Duration = Duration::from_secs(15);

pub struct User {
    pub user_id: u64,
    pub name: String,
    pub display_name: String,
}

#[derive(Debug)]
pub enum RobloxError {
    CookieInvalid,
    Other(String),
}

impl std::fmt::Display for RobloxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RobloxError::CookieInvalid => write!(f, "Cookie invalid or expired"),
            RobloxError::Other(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for RobloxError {}

pub(crate) fn cookie_header(cookie: &str) -> String {
    format!(".ROBLOSECURITY={cookie}")
}

// Drop reqwest's detail: its text can embed the URL, and we want zero chance of leaking anything.
pub(crate) fn net_err(_: reqwest::Error) -> RobloxError {
    RobloxError::Other("Network error".into())
}

pub async fn get_user(client: &reqwest::Client, cookie: &str) -> Result<User, RobloxError> {
    let r = client
        .get("https://users.roblox.com/v1/users/authenticated")
        .header("Cookie", cookie_header(cookie))
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(net_err)?;
    match r.status().as_u16() {
        401 => return Err(RobloxError::CookieInvalid),
        200 => {}
        n => return Err(RobloxError::Other(format!("Roblox returned HTTP {n}"))),
    }
    let bad = || RobloxError::Other("Unexpected response from Roblox".into());
    let v: serde_json::Value = r.json().await.map_err(|_| bad())?;
    Ok(User {
        user_id: v["id"].as_u64().ok_or_else(bad)?,
        name: v["name"].as_str().ok_or_else(bad)?.to_string(),
        display_name: v["displayName"].as_str().ok_or_else(bad)?.to_string(),
    })
}

pub async fn get_auth_ticket(client: &reqwest::Client, cookie: &str) -> Result<String, RobloxError> {
    let url = "https://auth.roblox.com/v1/authentication-ticket";
    let send = |csrf: Option<String>| {
        // Body "{}" + JSON content type: without it Roblox answers 415.
        let mut rb = client
            .post(url)
            .header("Cookie", cookie_header(cookie))
            .header("Referer", "https://www.roblox.com/")
            .header("Content-Type", "application/json")
            .body("{}")
            .timeout(TIMEOUT);
        if let Some(t) = csrf {
            rb = rb.header("x-csrf-token", t);
        }
        rb.send()
    };
    let mut r = send(None).await.map_err(net_err)?;
    if r.status().as_u16() == 403 {
        let csrf = r
            .headers()
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if csrf.is_some() {
            r = send(csrf).await.map_err(net_err)?;
        }
    }
    let ticket = r
        .headers()
        .get("rbx-authentication-ticket")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty());
    match ticket {
        Some(t) => Ok(t.to_string()),
        None if r.status().as_u16() == 401 => Err(RobloxError::CookieInvalid),
        None => Err(RobloxError::Other(format!("No auth ticket (HTTP {})", r.status().as_u16()))),
    }
}

/// "" -> None; digits; or roblox.com/games/<id>/... (optional www., optional locale like en-gb).
pub fn parse_place_id(text: &str) -> Result<Option<u64>, String> {
    let err = || "Not a place ID or game link".to_string();
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let digits = |s: &str| -> Option<u64> {
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 { None } else { s[..n].parse().ok() }
    };
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return digits(text).map(Some).ok_or_else(err);
    }
    // ASCII lowercase keeps byte offsets identical, so slicing the lowered copy is safe.
    let low = text.to_ascii_lowercase();
    let rest = low
        .strip_prefix("https://")
        .or_else(|| low.strip_prefix("http://"))
        .ok_or_else(err)?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = rest.strip_prefix("roblox.com/").ok_or_else(err)?;
    let after_locale = {
        let b = rest.as_bytes();
        let l = |i: usize| b.get(i).is_some_and(u8::is_ascii_lowercase);
        if l(0) && l(1) {
            if b.get(2) == Some(&b'-') && l(3) && l(4) { &rest[5..] } else { &rest[2..] }
        } else {
            rest
        }
    };
    let after_locale = after_locale.strip_prefix('/').unwrap_or("\0");
    // locale form has "/games/"; bare form has no locale. Try both.
    let tail = after_locale
        .strip_prefix("games/")
        .or_else(|| rest.strip_prefix("games/"))
        .ok_or_else(err)?;
    digits(tail).map(Some).ok_or_else(err)
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum LaunchTarget {
    Home,
    Place(u64),
    Server { place_id: u64, job_id: String },
    Follow { user_id: u64 },
    Private { place_id: u64, link_code: String },
}

/// Place id a launch goes to; 0 when unknown (home, follow).
pub fn place_of(t: &LaunchTarget) -> u64 {
    match t {
        LaunchTarget::Place(p) | LaunchTarget::Server { place_id: p, .. } | LaunchTarget::Private { place_id: p, .. } => *p,
        _ => 0,
    }
}

#[cfg(test)]
pub fn build_launch_uri(ticket: &str, place_id: Option<u64>, browser_tracker_id: u64, launch_time_ms: u64) -> String {
    let t = place_id.map_or(LaunchTarget::Home, LaunchTarget::Place);
    build_target_uri(ticket, &t, browser_tracker_id, launch_time_ms)
}

pub fn build_target_uri(ticket: &str, target: &LaunchTarget, browser_tracker_id: u64, launch_time_ms: u64) -> String {
    let req = match target {
        LaunchTarget::Home => {
            return format!(
                "roblox-player:1+launchmode:app+gameinfo:{ticket}+launchtime:{launch_time_ms}\
                 +browsertrackerid:{browser_tracker_id}+robloxLocale:en_us+gameLocale:en_us"
            );
        }
        LaunchTarget::Place(p) => format!("RequestGame&browserTrackerId={browser_tracker_id}&placeId={p}"),
        LaunchTarget::Server { place_id, job_id } => format!(
            "RequestGameJob&browserTrackerId={browser_tracker_id}&placeId={place_id}&gameId={}",
            pct_encode(job_id)
        ),
        LaunchTarget::Follow { user_id } => format!("RequestFollowUser&browserTrackerId={browser_tracker_id}&userId={user_id}"),
        LaunchTarget::Private { place_id, link_code } => format!(
            "RequestPrivateGame&browserTrackerId={browser_tracker_id}&placeId={place_id}&linkCode={}",
            pct_encode(link_code)
        ),
    };
    let pl = format!("https://assetgame.roblox.com/game/PlaceLauncher.ashx?request={req}&isPlayTogetherGame=false");
    format!(
        "roblox-player:1+launchmode:play+gameinfo:{ticket}+launchtime:{launch_time_ms}\
         +placelauncherurl:{}+browsertrackerid:{browser_tracker_id}+robloxLocale:en_us+gameLocale:en_us",
        pct_encode(&pl)
    )
}

pub async fn launch_target(client: &reqwest::Client, cookie: &str, target: &LaunchTarget) -> Result<(), RobloxError> {
    let ticket = get_auth_ticket(client, cookie).await?;
    let tracker = rand::thread_rng().gen_range(10u64.pow(11)..10u64.pow(12));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let uri = build_target_uri(&ticket, target, tracker, now);
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (op, file) = (wide("open"), wide(&uri));
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let rc = unsafe {
        ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1)
    };
    if (rc as usize) <= 32 {
        return Err(RobloxError::Other("Roblox Player not installed?".into()));
    }
    Ok(())
}

// shortcut: Roblox may change this mechanism
pub fn enable_multi_instance() -> Result<(), String> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "ROBLOX_singletonMutex".encode_utf16().chain(Some(0)).collect();
    // SAFETY: name is NUL-terminated; handle is either leaked on purpose or closed here.
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if h.is_null() {
            return Err(format!("CreateMutexW failed (error {})", GetLastError()));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Roblox (or our pre-update self) made it first: keep our handle (leaked) so it outlives that owner
            return Err("Roblox was already open. If extra accounts don't launch, close all Roblox and restart the manager.".into());
        }
    }
    Ok(()) // handle intentionally leaked: held for the life of the process
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_id_ok() {
        assert_eq!(parse_place_id(""), Ok(None));
        assert_eq!(parse_place_id("  "), Ok(None));
        assert_eq!(parse_place_id(" 1818 "), Ok(Some(1818)));
        for u in [
            "https://www.roblox.com/games/1818/Some-Game",
            "http://roblox.com/games/1818",
            "https://www.roblox.com/en-gb/games/1818/x",
            "https://roblox.com/fr/games/1818?x=1",
            "HTTPS://WWW.ROBLOX.COM/Games/1818",
        ] {
            assert_eq!(parse_place_id(u), Ok(Some(1818)), "{u}");
        }
    }

    #[test]
    fn place_id_bad() {
        for u in [
            "abc",
            "12a",
            "https://evil.com/games/1818",
            "https://www.roblox.com/games/",
            "https://www.roblox.com/games/abc",
            "https://www.roblox.com/eng/games/1818",
            "https://www.roblox.com/en-g/games/1818",
            "99999999999999999999999",
        ] {
            assert!(parse_place_id(u).is_err(), "{u}");
        }
    }

    #[test]
    fn uri_no_place() {
        assert_eq!(
            build_launch_uri("T", None, 123, 456),
            "roblox-player:1+launchmode:app+gameinfo:T+launchtime:456+browsertrackerid:123+robloxLocale:en_us+gameLocale:en_us"
        );
    }

    #[test]
    fn uri_with_place() {
        assert_eq!(
            build_launch_uri("T", Some(1818), 123, 456),
            "roblox-player:1+launchmode:play+gameinfo:T+launchtime:456+placelauncherurl:https%3A%2F%2Fassetgame.roblox.com%2Fgame%2FPlaceLauncher.ashx%3Frequest%3DRequestGame%26browserTrackerId%3D123%26placeId%3D1818%26isPlayTogetherGame%3Dfalse+browsertrackerid:123+robloxLocale:en_us+gameLocale:en_us"
        );
    }

    #[test]
    fn uri_targets() {
        let u = |t| build_target_uri("T", &t, 1, 2);
        assert!(u(LaunchTarget::Server { place_id: 5, job_id: "a-b c".into() })
            .contains("request%3DRequestGameJob%26browserTrackerId%3D1%26placeId%3D5%26gameId%3Da-b%2520c%26isPlay"));
        assert!(u(LaunchTarget::Follow { user_id: 9 }).contains("request%3DRequestFollowUser%26browserTrackerId%3D1%26userId%3D9%26"));
        assert!(u(LaunchTarget::Private { place_id: 5, link_code: "XY".into() })
            .contains("request%3DRequestPrivateGame%26browserTrackerId%3D1%26placeId%3D5%26linkCode%3DXY%26"));
        assert_eq!(u(LaunchTarget::Home), build_launch_uri("T", None, 1, 2));
    }
    #[test]
    fn error_text() {
        assert_eq!(RobloxError::CookieInvalid.to_string(), "Cookie invalid or expired");
    }
}
