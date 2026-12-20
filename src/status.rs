//! Account status: cookie validity, presence, Robux. Cookies never go in URLs or error text.
use serde::Serialize;
use serde_json::Value;

use crate::roblox::{cookie_header, net_err, RobloxError, TIMEOUT};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Presence {
    Offline,
    Online,
    InGame,
    InStudio,
    Unknown,
}

#[derive(Serialize, Clone, Debug)]
pub struct AccountStatus {
    pub user_id: u64,
    pub presence: Presence,
    pub place_id: Option<u64>,
    pub game_id: Option<String>,
    pub last_location: String,
    pub robux: Option<u64>,
    pub cookie_ok: bool,
}

pub type PresenceRow = (u64, Presence, Option<u64>, Option<String>, String);

fn bad() -> RobloxError {
    RobloxError::Other("Unexpected response from Roblox".into())
}

fn presence_type(n: u64) -> Presence {
    match n {
        0 => Presence::Offline,
        1 => Presence::Online,
        2 => Presence::InGame,
        3 => Presence::InStudio,
        _ => Presence::Unknown,
    }
}

/// Parse a presence.roblox.com `{"userPresences":[...]}` body.
pub fn parse_presence(v: &Value) -> Result<Vec<PresenceRow>, RobloxError> {
    let list = v["userPresences"].as_array().ok_or_else(bad)?;
    Ok(list
        .iter()
        .filter_map(|p| {
            let id = p["userId"].as_u64()?;
            let kind = p["userPresenceType"].as_u64().map_or(Presence::Unknown, presence_type);
            let game = p["gameId"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let loc = p["lastLocation"].as_str().unwrap_or("").to_string();
            Some((id, kind, p["placeId"].as_u64(), game, loc))
        })
        .collect())
}

/// Parse an economy `{"robux":N}` body.
pub fn parse_robux(v: &Value) -> Option<u64> {
    v["robux"].as_u64()
}

pub async fn presence(
    client: &reqwest::Client,
    cookie: &str,
    user_ids: &[u64],
) -> Result<Vec<PresenceRow>, RobloxError> {
    let url = "https://presence.roblox.com/v1/presence/users";
    let mut out = Vec::new();
    for chunk in user_ids.chunks(100) {
        let body = serde_json::json!({ "userIds": chunk }).to_string();
        let send = |csrf: Option<String>| {
            let mut rb = client
                .post(url)
                .header("Cookie", cookie_header(cookie))
                .header("Referer", "https://www.roblox.com/")
                .header("Content-Type", "application/json")
                .body(body.clone())
                .timeout(TIMEOUT);
            if let Some(t) = csrf {
                rb = rb.header("x-csrf-token", t);
            }
            rb.send()
        };
        let mut r = send(None).await.map_err(net_err)?;
        if r.status().as_u16() == 403 {
            let csrf = r.headers().get("x-csrf-token").and_then(|v| v.to_str().ok()).map(str::to_string);
            if csrf.is_some() {
                r = send(csrf).await.map_err(net_err)?;
            }
        }
        match r.status().as_u16() {
            401 => return Err(RobloxError::CookieInvalid),
            200 => {}
            n => return Err(RobloxError::Other(format!("Roblox returned HTTP {n}"))),
        }
        let v: Value = r.json().await.map_err(|_| bad())?;
        out.extend(parse_presence(&v)?);
    }
    Ok(out)
}

pub async fn robux(client: &reqwest::Client, cookie: &str, user_id: u64) -> Result<Option<u64>, RobloxError> {
    let r = client
        .get(format!("https://economy.roblox.com/v1/users/{user_id}/currency"))
        .header("Cookie", cookie_header(cookie))
        .header("Referer", "https://www.roblox.com/")
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(net_err)?;
    match r.status().as_u16() {
        401 | 403 => return Err(RobloxError::CookieInvalid),
        200 => {}
        n => return Err(RobloxError::Other(format!("Roblox returned HTTP {n}"))),
    }
    let v: Value = r.json().await.map_err(|_| bad())?;
    Ok(parse_robux(&v))
}

/// Never fails: errors become Unknown presence / no Robux. Only Roblox rejecting the cookie
/// sets cookie_ok=false; being offline does not.
pub async fn status(client: &reqwest::Client, cookie: &str, user_id: u64) -> AccountStatus {
    let mut s = AccountStatus {
        user_id,
        presence: Presence::Unknown,
        place_id: None,
        game_id: None,
        last_location: String::new(),
        robux: None,
        cookie_ok: true,
    };
    let r = robux(client, cookie, user_id).await;
    if matches!(r, Err(RobloxError::CookieInvalid)) {
        s.cookie_ok = false;
        return s;
    }
    s.robux = r.ok().flatten();
    match presence(client, cookie, &[user_id]).await {
        Ok(rows) => {
            if let Some((_, kind, place, game, loc)) = rows.into_iter().find(|x| x.0 == user_id) {
                (s.presence, s.place_id, s.game_id, s.last_location) = (kind, place, game, loc);
            }
        }
        Err(RobloxError::CookieInvalid) => s.cookie_ok = false,
        Err(_) => {}
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_presence() {
        let v: Value = serde_json::from_str(
            r#"{"userPresences":[
              {"userPresenceType":2,"lastLocation":"Adopt Me","placeId":920587237,"rootPlaceId":920587237,"gameId":"abc-123","userId":1},
              {"userPresenceType":0,"lastLocation":"Offline","placeId":null,"gameId":null,"userId":2},
              {"userPresenceType":3,"lastLocation":"Studio","userId":3},
              {"userPresenceType":9,"userId":4}
            ]}"#,
        )
        .unwrap();
        let r = parse_presence(&v).unwrap();
        assert_eq!(r[0], (1, Presence::InGame, Some(920587237), Some("abc-123".into()), "Adopt Me".into()));
        assert_eq!(r[1], (2, Presence::Offline, None, None, "Offline".into()));
        assert_eq!(r[2].1, Presence::InStudio);
        assert_eq!(r[3].1, Presence::Unknown);
        assert!(parse_presence(&serde_json::json!({})).is_err());
    }

    #[test]
    fn parses_robux() {
        assert_eq!(parse_robux(&serde_json::json!({"robux": 42})), Some(42));
        assert_eq!(parse_robux(&serde_json::json!({})), None);
    }

    #[test]
    fn presence_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&Presence::InGame).unwrap(), "\"ingame\"");
        assert_eq!(serde_json::to_string(&Presence::Offline).unwrap(), "\"offline\"");
    }
}
