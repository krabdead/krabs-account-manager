//! Server/target helpers: private links, share links, username lookup, server picking.
use crate::roblox::{cookie_header, net_err, RobloxError, TIMEOUT};

#[derive(Debug, PartialEq)]
pub enum PrivateLink {
    Direct { place_id: u64, link_code: String },
    Share { code: String },
}

fn query_param<'a>(q: &'a str, key: &str) -> Option<&'a str> {
    q.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v)).filter(|v| !v.is_empty())
}

fn code_ok(s: &str) -> bool {
    s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn parse_private_link(text: &str) -> Option<PrivateLink> {
    let t = text.trim();
    let low = t.to_ascii_lowercase();
    let rest = low.strip_prefix("https://").or_else(|| low.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest).strip_prefix("roblox.com/")?;
    // Same offsets in `t` as in `low` (ASCII lowercase), so codes keep their case.
    let off = t.len() - rest.len();
    let (path, q) = t[off..].split_once('?')?;
    let q = q.split('#').next().unwrap_or("");
    if path.eq_ignore_ascii_case("share") {
        let code = query_param(q, "code").filter(|c| code_ok(c))?;
        let ty = query_param(q, "type")?;
        return ty.eq_ignore_ascii_case("server").then(|| PrivateLink::Share { code: code.into() });
    }
    // lowercase path: "/Games/" must not fall through to a public-game join
    let path = path.to_ascii_lowercase();
    let tail = path.rsplit_once("games/")?.1;
    let n = tail.bytes().take_while(u8::is_ascii_digit).count();
    let place_id = tail[..n].parse().ok()?;
    let code = query_param(q, "privateServerLinkCode").filter(|c| code_ok(c))?;
    Some(PrivateLink::Direct { place_id, link_code: code.into() })
}

pub async fn resolve_share(client: &reqwest::Client, cookie: &str, code: &str) -> Result<(u64, String), RobloxError> {
    let url = "https://apis.roblox.com/sharelinks/v1/resolve-link";
    let body = serde_json::json!({"linkId": code, "linkType": "Server"}).to_string();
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
        n => return Err(RobloxError::Other(format!("Share link failed (HTTP {n})"))),
    }
    let bad = || RobloxError::Other("Share link invalid or expired".into());
    let v: serde_json::Value = r.json().await.map_err(|_| bad())?;
    let d = &v["privateServerInviteData"];
    Ok((d["placeId"].as_u64().ok_or_else(bad)?, d["linkCode"].as_str().ok_or_else(bad)?.to_string()))
}

pub async fn user_id_by_name(client: &reqwest::Client, name: &str) -> Result<Option<u64>, RobloxError> {
    let r = client
        .post("https://users.roblox.com/v1/usernames/users")
        .json(&serde_json::json!({"usernames": [name.trim()], "excludeBannedUsers": true}))
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(net_err)?;
    if r.status().as_u16() != 200 {
        return Err(RobloxError::Other(format!("Roblox returned HTTP {}", r.status().as_u16())));
    }
    let v: serde_json::Value = r.json().await.map_err(|_| RobloxError::Other("Unexpected response from Roblox".into()))?;
    Ok(v["data"].get(0).and_then(|u| u["id"].as_u64()))
}

/// Fullest server that still has `need` free slots.
pub fn choose_server(servers: &[serde_json::Value], need: u32) -> Option<String> {
    servers
        .iter()
        .filter_map(|s| {
            let (max, playing) = (s["maxPlayers"].as_u64()?, s["playing"].as_u64()?);
            let free = max.checked_sub(playing)?;
            if free >= need as u64 { Some((free, s["id"].as_str()?.to_string())) } else { None }
        })
        .min_by_key(|(free, _)| *free)
        .map(|(_, id)| id)
}

pub async fn pick_server(client: &reqwest::Client, place_id: u64, need_slots: u32) -> Result<Option<String>, RobloxError> {
    let mut cursor = String::new();
    for _ in 0..3 {
        let mut rb = client
            .get(format!("https://games.roblox.com/v1/games/{place_id}/servers/Public"))
            .query(&[("sortOrder", "Desc"), ("limit", "100")])
            .timeout(TIMEOUT);
        if !cursor.is_empty() {
            rb = rb.query(&[("cursor", cursor.as_str())]);
        }
        let r = rb.send().await.map_err(net_err)?;
        if r.status().as_u16() != 200 {
            return Err(RobloxError::Other(format!("Roblox returned HTTP {}", r.status().as_u16())));
        }
        let v: serde_json::Value = r.json().await.map_err(|_| RobloxError::Other("Unexpected response from Roblox".into()))?;
        if let Some(id) = v["data"].as_array().and_then(|a| choose_server(a, need_slots)) {
            return Ok(Some(id));
        }
        match v["nextPageCursor"].as_str() {
            Some(c) if !c.is_empty() => cursor = c.to_string(),
            _ => break,
        }
    }
    Ok(None)
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct ServerInfo {
    pub id: String,
    pub playing: u32,
    pub max_players: u32,
    pub ping: Option<u32>,
    pub fps: Option<f64>,
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct ServerPage {
    pub servers: Vec<ServerInfo>,
    pub next_cursor: Option<String>,
}

pub fn parse_servers(v: &serde_json::Value) -> ServerPage {
    let servers = v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let id = s["id"].as_str().filter(|i| !i.is_empty() && i.len() <= 64 && i.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))?;
                    Some(ServerInfo {
                        id: id.to_string(),
                        playing: s["playing"].as_u64().unwrap_or(0) as u32,
                        max_players: s["maxPlayers"].as_u64().unwrap_or(0) as u32,
                        ping: s["ping"].as_u64().map(|p| p as u32),
                        fps: s["fps"].as_f64(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let next_cursor = v["nextPageCursor"].as_str().filter(|c| !c.is_empty()).map(str::to_string);
    ServerPage { servers, next_cursor }
}

pub async fn list_servers(client: &reqwest::Client, place_id: u64, cursor: Option<&str>, small_first: bool) -> Result<ServerPage, RobloxError> {
    let mut rb = client
        .get(format!("https://games.roblox.com/v1/games/{place_id}/servers/Public"))
        .query(&[("sortOrder", if small_first { "Asc" } else { "Desc" }), ("excludeFullGames", "true"), ("limit", "100")])
        .timeout(TIMEOUT);
    if let Some(c) = cursor.filter(|c| !c.is_empty()) {
        if c.len() > 1024 || !c.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-=+/".contains(&b)) {
            return Err(RobloxError::Other("Invalid cursor".into()));
        }
        rb = rb.query(&[("cursor", c)]); // reqwest percent-encodes
    }
    let r = rb.send().await.map_err(net_err)?;
    match r.status().as_u16() {
        200 => {}
        429 => return Err(RobloxError::Other("Roblox is rate limiting, try again in a minute".into())),
        n => return Err(RobloxError::Other(format!("Roblox returned HTTP {n}"))),
    }
    let v: serde_json::Value = r.json().await.map_err(|_| RobloxError::Other("Unexpected response from Roblox".into()))?;
    Ok(parse_servers(&v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_list() {
        let p = parse_servers(&json!({"nextPageCursor":"abc=","data":[
            {"id":"1f2e-AB","playing":3,"maxPlayers":10,"ping":50,"fps":59.5},
            {"id":"../x","playing":1,"maxPlayers":10},
            {"id":"","playing":1,"maxPlayers":10},
            {"id":"ab","playing":2,"maxPlayers":8}]}));
        assert_eq!(p.next_cursor.as_deref(), Some("abc="));
        assert_eq!(p.servers.len(), 2);
        assert_eq!(p.servers[0], ServerInfo { id: "1f2e-AB".into(), playing: 3, max_players: 10, ping: Some(50), fps: Some(59.5) });
        assert_eq!(p.servers[1].ping, None);
        assert_eq!(parse_servers(&json!({})).servers.len(), 0);
    }

    #[test]
    fn links() {
        assert_eq!(
            parse_private_link(" https://www.roblox.com/games/123/Some-Name?privateServerLinkCode=AbC123 "),
            Some(PrivateLink::Direct { place_id: 123, link_code: "AbC123".into() })
        );
        assert_eq!(
            parse_private_link("https://roblox.com/en-gb/games/7?x=1&privateServerLinkCode=Zz"),
            Some(PrivateLink::Direct { place_id: 7, link_code: "Zz".into() })
        );
        assert_eq!(
            parse_private_link("https://www.roblox.com/share?code=AbCd9&type=Server"),
            Some(PrivateLink::Share { code: "AbCd9".into() })
        );
        assert_eq!(
            parse_private_link("https://www.roblox.com/Games/42/N?privateServerLinkCode=XyZ"),
            Some(PrivateLink::Direct { place_id: 42, link_code: "XyZ".into() })
        );
        for bad in [
            "https://www.roblox.com/games/123/Name",
            "https://www.roblox.com/share?code=abc&type=ExperienceDetails",
            "https://evil.com/share?code=abc&type=Server",
            "https://www.roblox.com/games/x/N?privateServerLinkCode=A",
            "https://www.roblox.com/games/1/N?privateServerLinkCode=a%26b",
            "junk",
        ] {
            assert_eq!(parse_private_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn choose() {
        let s = [
            json!({"id":"a","maxPlayers":10,"playing":10}),
            json!({"id":"b","maxPlayers":10,"playing":2}),
            json!({"id":"c","maxPlayers":10,"playing":7}),
            json!({"id":"d","maxPlayers":10}),
        ];
        assert_eq!(choose_server(&s, 2).as_deref(), Some("c"));
        assert_eq!(choose_server(&s, 5).as_deref(), Some("b"));
        assert_eq!(choose_server(&s, 9), None);
    }
}