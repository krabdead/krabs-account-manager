//! Drop stats per game, computed from the persisted drop log (drops::all()).
//!
//! CONTRACT: `stats(hits, place_id, now) -> Stats`, command `drop_stats {placeId}`.

use crate::drops::DropHit;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Count {
    /// account name, item text or tier name
    pub key: String,
    pub user_id: Option<u64>,
    /// tier of the item (items only), else ""
    pub tier: String,
    pub count: u64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct Stats {
    pub place_id: u64,
    pub total: u64,
    /// drops in the last 24 h
    pub last_24h: u64,
    /// last_24h / hours between the first drop and now, clamped to 1..=24 h
    pub per_hour: f64,
    /// sorted by count desc, then key
    pub per_account: Vec<Count>,
    pub per_item: Vec<Count>,
    pub per_tier: Vec<Count>,
    /// account with the most drops (first of per_account)
    pub best: Option<Count>,
    pub first_ts: Option<u64>,
    pub last_ts: Option<u64>,
}

/// Stats over `hits` for one place. `now` is unix seconds.
pub fn stats(hits: &[DropHit], place_id: u64, now: u64) -> Stats {
    // oldest first so "latest name/tier" and "first spelling" follow ts, not input order
    let mut h: Vec<&DropHit> = hits.iter().filter(|x| x.place_id == place_id).collect();
    if h.is_empty() {
        return Stats { place_id, ..Default::default() };
    }
    h.sort_by_key(|x| x.ts);
    let (first, last) = (h[0].ts, h[h.len() - 1].ts);

    let mut acc: HashMap<u64, Count> = HashMap::new();
    let mut items: HashMap<String, Count> = HashMap::new();
    let mut tiers: HashMap<String, Count> = HashMap::new();
    for x in &h {
        let a = acc.entry(x.user_id).or_insert_with(|| Count { key: String::new(), user_id: Some(x.user_id), tier: String::new(), count: 0 });
        a.key = x.name.clone();
        a.count += 1;
        let i = items.entry(x.item.to_lowercase()).or_insert_with(|| Count { key: x.item.clone(), user_id: None, tier: String::new(), count: 0 });
        i.tier = x.tier.clone();
        i.count += 1;
        let tn = if x.tier.is_empty() { "No tier" } else { &x.tier };
        tiers.entry(tn.to_string()).or_insert_with(|| Count { key: tn.to_string(), user_id: None, tier: String::new(), count: 0 }).count += 1;
    }
    fn sorted<K>(m: HashMap<K, Count>) -> Vec<Count> {
        let mut v: Vec<Count> = m.into_values().collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.key.cmp(&b.key)));
        v
    }
    let per_account = sorted(acc);
    let total = h.len() as u64;
    let last_24h = h.iter().filter(|x| x.ts > now.saturating_sub(86400) && x.ts <= now).count() as u64;
    Stats {
        place_id,
        total,
        last_24h,
        // recent rate: last 24 h over the time covered (1..=24 h), so old history doesn't flatten it
        per_hour: last_24h as f64 / (now.saturating_sub(first) as f64 / 3600.0).clamp(1.0, 24.0),
        best: per_account.first().cloned(),
        per_account,
        per_item: sorted(items),
        per_tier: sorted(tiers),
        first_ts: Some(first),
        last_ts: Some(last),
    }
}

#[tauri::command]
pub fn drop_stats(place_id: u64) -> Stats {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    stats(&crate::drops::all(), place_id, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(ts: u64, uid: u64, name: &str, place: u64, item: &str, tier: &str) -> DropHit {
        DropHit { ts, user_id: uid, name: name.into(), place_id: place, item: item.into(), tier: tier.into(), text: String::new(), title: String::new(), shot: None }
    }

    #[test]
    fn empty() {
        let s = stats(&[], 7, 1000);
        assert_eq!(s, Stats { place_id: 7, ..Default::default() });
        assert!(s.best.is_none() && s.first_ts.is_none());
    }

    #[test]
    fn filters_place() {
        let h = [hit(10, 1, "a", 1, "x", ""), hit(20, 2, "b", 2, "y", "")];
        let s = stats(&h, 1, 100);
        assert_eq!((s.total, s.per_account.len(), s.first_ts, s.last_ts), (1, 1, Some(10), Some(10)));
    }

    #[test]
    fn ordering_ties_and_names() {
        let h = [
            hit(1, 1, "old", 1, "x", "rare"),
            hit(2, 2, "beta", 1, "x", "rare"),
            hit(3, 1, "new", 1, "y", ""),
            hit(4, 3, "alpha", 1, "y", ""),
        ];
        let s = stats(&h, 1, 10);
        let keys: Vec<_> = s.per_account.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["new", "alpha", "beta"]); // user 1 has 2; ties by key
        assert_eq!(s.best.unwrap().user_id, Some(1));
        let t: Vec<_> = s.per_tier.iter().map(|c| (c.key.as_str(), c.count)).collect();
        assert_eq!(t, [("No tier", 2), ("rare", 2)]);
    }

    #[test]
    fn items_case_insensitive() {
        let h = [hit(1, 1, "a", 1, "Gold Key", "rare"), hit(2, 1, "a", 1, "gold key", "epic")];
        let s = stats(&h, 1, 10);
        assert_eq!(s.per_item.len(), 1);
        let c = &s.per_item[0];
        assert_eq!((c.key.as_str(), c.tier.as_str(), c.count), ("Gold Key", "epic", 2));
    }

    #[test]
    fn per_hour_floor() {
        let h = [hit(100, 1, "a", 1, "x", ""), hit(110, 1, "a", 1, "x", "")];
        assert_eq!(stats(&h, 1, 200).per_hour, 2.0); // < 1 h elapsed -> 1 h
        assert_eq!(stats(&h, 1, 100 + 7200).per_hour, 1.0);
    }

    #[test]
    fn per_hour_recent_window_and_future() {
        let now = 1_000_000;
        // old drop long ago + 2 recent: rate over 24 h, not over weeks; future drop not counted
        let h = [hit(1000, 1, "a", 1, "x", ""), hit(now - 10, 1, "a", 1, "x", ""), hit(now - 20, 1, "a", 1, "x", ""), hit(now + 500, 1, "a", 1, "x", "")];
        let s = stats(&h, 1, now);
        assert_eq!(s.last_24h, 2);
        assert_eq!(s.per_hour, 2.0 / 24.0);
    }

    #[test]
    fn last_24h_boundary() {
        let now = 200_000;
        let h = [hit(now - 86400, 1, "a", 1, "x", ""), hit(now - 86399, 1, "a", 1, "x", "")];
        assert_eq!(stats(&h, 1, now).last_24h, 1); // exactly 24 h ago is out
    }
}
