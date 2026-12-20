//! Public avatar headshots and game icons. No cookies needed; nothing is logged.
use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use crate::roblox::{net_err, RobloxError, TIMEOUT};

#[derive(Serialize, Clone, Debug)]
pub struct GameInfo {
    pub place_id: u64,
    pub name: String,
    pub icon: String,
}

fn bad() -> RobloxError {
    RobloxError::Other("Unexpected response from Roblox".into())
}

/// Only https images served from *.rbxcdn.com are accepted.
fn safe_image(s: &str) -> bool {
    reqwest::Url::parse(s)
        .map(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| h.ends_with(".rbxcdn.com")))
        .unwrap_or(false)
}

/// Parse a thumbnails `{"data":[{targetId,state,imageUrl}]}` body into (targetId, url).
pub fn parse_thumbs(v: &Value) -> Vec<(u64, String)> {
    v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    if e["state"].as_str()? != "Completed" {
                        return None;
                    }
                    let url = e["imageUrl"].as_str().filter(|u| safe_image(u))?;
                    Some((e["targetId"].as_u64()?, url.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parse a games.roblox.com `{"data":[{id,name}]}` body into (universeId, name).
pub fn parse_games(v: &Value) -> Vec<(u64, String)> {
    v["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|e| Some((e["id"].as_u64()?, e["name"].as_str()?.to_string()))).collect())
        .unwrap_or_default()
}

async fn get_json(client: &reqwest::Client, url: &str) -> Result<Value, RobloxError> {
    let r = client.get(url).timeout(TIMEOUT).send().await.map_err(net_err)?;
    match r.status().as_u16() {
        200 => r.json().await.map_err(|_| bad()),
        n => Err(RobloxError::Other(format!("Roblox returned HTTP {n}"))),
    }
}

fn join(ids: &[u64]) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

pub async fn avatars(client: &reqwest::Client, user_ids: &[u64]) -> Result<Vec<(u64, String)>, RobloxError> {
    let (mut out, mut last_err) = (Vec::new(), None);
    for chunk in user_ids.chunks(100) {
        let url = format!(
            "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={}&size=150x150&format=Png&isCircular=false",
            join(chunk)
        );
        // one bad chunk (rate limit) must not drop the others
        match get_json(client, &url).await {
            Ok(v) => out.extend(parse_thumbs(&v)),
            Err(e) => last_err = Some(e),
        }
    }
    // shortcut: a partial failure looks like "no avatar" for that chunk; fine below 100 accounts.
    match last_err {
        Some(e) if out.is_empty() => Err(e),
        _ => Ok(out),
    }
}

pub async fn games(client: &reqwest::Client, place_ids: &[u64]) -> Result<Vec<GameInfo>, RobloxError> {
    // place -> universe; failures skip that place
    let mut places: Vec<(u64, u64)> = Vec::new();
    for &p in place_ids.iter().take(50) {
        let url = format!("https://apis.roblox.com/universes/v1/places/{p}/universe");
        if let Some(u) = get_json(client, &url).await.ok().and_then(|v| v["universeId"].as_u64()) {
            places.push((p, u));
        }
    }
    if places.is_empty() {
        return Ok(Vec::new());
    }
    let uids: Vec<u64> = places.iter().map(|x| x.1).collect();
    let names: HashMap<u64, String> =
        parse_games(&get_json(client, &format!("https://games.roblox.com/v1/games?universeIds={}", join(&uids))).await?)
            .into_iter()
            .collect();
    let icons: HashMap<u64, String> = get_json(
        client,
        &format!(
            "https://thumbnails.roblox.com/v1/games/icons?universeIds={}&size=150x150&format=Png&isCircular=false",
            join(&uids)
        ),
    )
    .await
    .map(|v| parse_thumbs(&v).into_iter().collect())
    .unwrap_or_default();
    Ok(places
        .into_iter()
        .filter_map(|(place_id, u)| {
            Some(GameInfo { place_id, name: names.get(&u)?.clone(), icon: icons.get(&u).cloned().unwrap_or_default() })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_thumbs_and_rejects_bad() {
        let v = serde_json::json!({"data":[
            {"targetId":1,"state":"Completed","imageUrl":"https://tr.rbxcdn.com/a/150/150/Image/Png"},
            {"targetId":2,"state":"Pending","imageUrl":""},
            {"targetId":3,"state":"Completed","imageUrl":"https://evil.com/x.png"},
            {"targetId":4,"state":"Completed","imageUrl":"http://tr.rbxcdn.com/x.png"},
            {"targetId":5,"state":"Completed","imageUrl":"https://rbxcdn.com.evil.com/x.png"},
            {"targetId":6,"state":"Completed"}
        ]});
        assert_eq!(parse_thumbs(&v), vec![(1, "https://tr.rbxcdn.com/a/150/150/Image/Png".to_string())]);
        assert!(parse_thumbs(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn parses_games() {
        let v = serde_json::json!({"data":[{"id":9,"name":"Adopt Me"},{"id":8}]});
        assert_eq!(parse_games(&v), vec![(9, "Adopt Me".to_string())]);
    }
}
