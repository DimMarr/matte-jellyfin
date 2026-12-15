//! Where playback stopped, when the server couldn't be told (the Wi-Fi
//! dropped at the end of a film): kept in the app's LocalStorage and told
//! later, at the next start or the next report that goes through. Only the
//! teller's thread reads and writes it.

use matte_storage::LocalStorage;
use serde::{Deserialize, Serialize};

const KEY: &str = "unsent-stops";
/// The most kept: one per title, the oldest dropped first.
const MAX: usize = 50;
/// Older than this, it isn't worth telling: the viewer has moved on.
const MAX_AGE_S: u64 = 30 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Unsent {
    /// The server's address and the user's id: whose place it is.
    pub server: String,
    pub user: String,
    pub id: String,
    pub session: String,
    /// Stops kept before the server was told this are direct plays.
    #[serde(default)]
    pub method: crate::api::Method,
    pub position_ms: u64,
    /// When it stopped, in seconds since 1970.
    pub at: u64,
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn load(store: &LocalStorage) -> Vec<Unsent> {
    store.get_json(KEY).ok().flatten().unwrap_or_default()
}

fn save(store: &LocalStorage, all: &[Unsent]) {
    let r = if all.is_empty() { store.remove(KEY).map(|_| ()) } else { store.set_json(KEY, all) };
    if let Err(e) = r {
        log::warn!("jellyfin: can't keep the places not told: {e}");
    }
}

/// Keep `u` to tell later, in place of an older one of the same title.
pub fn keep(store: &LocalStorage, u: Unsent) {
    let mut all = load(store);
    all.retain(|o| !(o.server == u.server && o.user == u.user && o.id == u.id));
    all.push(u);
    let over = all.len().saturating_sub(MAX);
    all.drain(..over);
    save(store, &all);
}

/// The places kept for `server` and `user`, taken out (too old ones are
/// dropped on the way): `put_back` those that couldn't be told again.
pub fn take(store: &LocalStorage, server: &str, user: &str, now: u64) -> Vec<Unsent> {
    let all = load(store);
    if all.is_empty() {
        return vec![];
    }
    let (mine, rest): (Vec<_>, Vec<_>) = all.into_iter().filter(|u| u.at + MAX_AGE_S >= now).partition(|u| u.server == server && u.user == user);
    save(store, &rest);
    mine
}

/// Told after all: not kept any more.
pub fn remove(store: &LocalStorage, server: &str, user: &str, id: &str) {
    let mut all = load(store);
    let before = all.len();
    all.retain(|o| !(o.server == server && o.user == user && o.id == id));
    if all.len() != before {
        save(store, &all);
    }
}

pub fn put_back(store: &LocalStorage, back: Vec<Unsent>) {
    for u in back {
        keep(store, u);
    }
}

/// `date` (Jellyfin's "2026-12-15T10:20:30.1234567Z") in seconds since
/// 1970; None if it isn't one.
pub fn parse_date(date: &str) -> Option<u64> {
    let (d, t) = date.split_once('T')?;
    let mut d = d.splitn(3, '-').map(|n| n.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = t.trim_end_matches('Z').splitn(3, ':');
    let (h, min) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let s = t.next()?.split('.').next()?.parse::<i64>().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + s).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(server: &str, id: &str, at: u64) -> Unsent {
        Unsent { server: server.into(), user: "u1".into(), id: id.into(), session: "s".into(), method: Default::default(), position_ms: 1000, at }
    }

    #[test]
    fn kept_until_taken_by_their_server_and_user() {
        let dir = std::env::temp_dir().join(format!("jf-unsent-{}", std::process::id()));
        let store = LocalStorage::new(&dir);
        let now = 2_000_000_000;
        keep(&store, u("http://a", "f1", now));
        keep(&store, u("http://b", "f2", now));
        keep(&store, u("http://a", "f1", now + 5));
        keep(&store, u("http://a", "old", now - MAX_AGE_S - 1));
        assert_eq!(take(&store, "http://a", "u1", now + 10), vec![u("http://a", "f1", now + 5)], "one per title, the old one dropped");
        assert!(take(&store, "http://a", "u1", now + 10).is_empty(), "taken out");
        assert_eq!(take(&store, "http://b", "u1", now + 10).len(), 1, "another server's stays");
        put_back(&store, vec![u("http://a", "f1", now)]);
        assert_eq!(take(&store, "http://a", "u1", now).len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn at_most_max_kept() {
        let dir = std::env::temp_dir().join(format!("jf-unsent-max-{}", std::process::id()));
        let store = LocalStorage::new(&dir);
        for i in 0..MAX + 3 {
            keep(&store, u("http://a", &format!("f{i}"), 2_000_000_000));
        }
        let all = take(&store, "http://a", "u1", 2_000_000_000);
        assert_eq!(all.len(), MAX);
        assert_eq!(all[0].id, "f3", "the oldest dropped");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stop_keeps_how_it_was_played() {
        let old = r#"{"server":"http://a","user":"u1","id":"f1","session":"s","position_ms":1000,"at":5}"#;
        let o: Unsent = serde_json::from_str(old).unwrap();
        assert_eq!(o.method, crate::api::Method::DirectPlay, "kept before the method was: a direct play");
        let t = Unsent { method: crate::api::Method::Transcode, ..o };
        let back: Unsent = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back.method, crate::api::Method::Transcode);
    }

    #[test]
    fn jellyfin_dates() {
        assert_eq!(parse_date("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_date("2026-12-15T10:20:30.1234567Z"), Some(1_797_330_030));
        assert_eq!(parse_date("2000-02-29T00:00:00.0000000Z"), Some(951_782_400));
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(parse_date("2026-13-01T00:00:00Z"), None);
    }
}
