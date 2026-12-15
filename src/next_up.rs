//! Jellyfin's Next up on Home: the next episode of each show being
//! watched, and the films left in the middle, most recently played first,
//! published as Home's Up next row (decision 0022,
//! docs/apps/content.md). Picking a card opens `jellyfin://item/<id>`
//! here, which plays it from where it was left.
//!
//! Home shows the row while Jellyfin isn't running, so it is refreshed
//! when the app starts signed in, after signing in and after playback;
//! signing out takes it off Home. Its stills are in LocalStorage (under
//! `/data`), not the cache: they are what Home shows after a refresh. The
//! shell copies each one when the row is published.

use crate::api::{Api, Item};
use crate::system::content::{Item as Card, Kind, Publish};
use matte_http::Error;
use matte_storage::LocalStorage;
use std::path::PathBuf;

/// The row's id, unique within the app.
pub const CHANNEL: &str = "next-up";
/// Cards in the row: a glance, not the library.
const SHOWN: usize = 10;
/// Card stills, 16:9 at their size on Home (the shell scales them to fit).
const STILL: (u32, u32) = (400, 225);
/// The URIs the cards open, `jellyfin://item/<id>`.
const ITEM_URI: &str = "jellyfin://item/";

/// The URI that opens `id`.
pub fn uri(id: &str) -> String {
    format!("{ITEM_URI}{id}")
}

/// The item a `jellyfin://item/<id>` URI names.
pub fn item_of(uri: &str) -> Option<&str> {
    uri.strip_prefix(ITEM_URI).map(|id| id.trim_end_matches('/')).filter(|id| !id.is_empty() && !id.contains('/'))
}

/// Where the cards' stills were kept before LocalStorage, in the data
/// folder: removed at start (the row is fetched again then).
pub const OLD_DIR: &str = "next-up";
/// The prefix of the stills' keys in LocalStorage.
const PREFIX: &str = "next-up/";

/// Fetch Next up and the stills of its episodes into `store` (on a worker
/// thread). Stills of episodes no longer listed are deleted.
pub fn fetch(api: &Api, store: &LocalStorage) -> Result<Vec<(Item, Option<PathBuf>)>, Error> {
    let episodes = api.next_up(SHOWN)?.items;
    // Without them, the row is the episodes as before.
    let films = api.resume_films(SHOWN).map(|l| l.items).unwrap_or_else(|e| {
        log::info!("jellyfin: no films for Next up: {e}");
        vec![]
    });
    let played = if films.is_empty() { vec![] } else { api.played_episodes(PLAYED).map(|l| l.items).unwrap_or_default() };
    let items = merge(episodes, films, &played);
    let mut out = Vec::new();
    for item in items {
        let key = format!("{PREFIX}{}", item.id);
        // A film's own picture is a poster: its backdrop is the 16:9 one.
        let film_still = (item.kind == crate::api::Kind::Movie).then(|| item.backdrop_id().map(str::to_string)).flatten();
        let still = if let Ok(Some(path)) = store.path(&key) {
            Some(path)
        } else if film_still.is_some() || item.has_poster() {
            let got = match &film_still {
                Some(id) => api.backdrop(id, item.backdrop_tag(), STILL.0, STILL.1),
                None => api.poster(&item.id, item.poster_tag(), STILL.0, STILL.1),
            };
            match got {
                Ok(bytes) => match store.set(&key, bytes) {
                    Ok(()) => store.path(&key).ok().flatten(),
                    Err(e) => {
                        log::warn!("jellyfin: a Next up still: {e}");
                        None
                    }
                },
                // The card shows its title instead.
                Err(e) => {
                    log::info!("jellyfin: no still for a Next up episode: {e}");
                    None
                }
            }
        } else {
            None
        };
        out.push((item, still));
    }
    forget_others(store, |id| out.iter().any(|(i, _)| i.id == id));
    Ok(out)
}

/// Episodes played, asked for to place the films among the shows.
const PLAYED: usize = 50;

/// Next up's episodes and the films left in the middle in one row, most
/// recently played first, at most `SHOWN`. An episode counts from when its
/// show was last watched (`played`, most recent first); Next up's own order
/// is kept among episodes.
fn merge(episodes: Vec<Item>, films: Vec<Item>, played: &[Item]) -> Vec<Item> {
    let show_played = |e: &Item| {
        let show = played.iter().find(|p| p.series_id == e.series_id && !e.series_id.is_empty()).and_then(Item::last_played_s);
        show.max(e.last_played_s()).unwrap_or(0)
    };
    // Next up's order wins: an episode is never put after a later one.
    let mut floor = u64::MAX;
    let mut keyed: Vec<(u64, Item)> = episodes
        .into_iter()
        .map(|e| {
            floor = floor.min(show_played(&e));
            (floor, e)
        })
        .collect();
    for f in films {
        let k = f.last_played_s().unwrap_or(0);
        let at = keyed.iter().position(|(o, _)| *o < k).unwrap_or(keyed.len());
        keyed.insert(at, (k, f));
    }
    keyed.into_iter().map(|(_, i)| i).take(SHOWN).collect()
}

/// Delete the stills of episodes for which `keep` is false.
fn forget_others(store: &LocalStorage, keep: impl Fn(&str) -> bool) {
    let Ok(keys) = store.keys() else { return };
    for key in keys {
        if key.strip_prefix(PREFIX).is_some_and(|id| !keep(id)) {
            let _ = store.remove(&key);
        }
    }
}

/// Everything about the row goes: signed out, or server forgotten.
pub fn forget(store: &LocalStorage) {
    forget_others(store, |_| false);
}

/// "S2 · E4 · The Episode" under the show's name.
fn episode_line(i: &Item) -> String {
    match (i.parent_index_number, i.index_number) {
        (Some(s), Some(e)) => format!("S{s} · E{e} · {}", i.name),
        (None, Some(e)) => format!("E{e} · {}", i.name),
        _ => i.name.clone(),
    }
}

/// "42 min left" of a film.
fn left(i: &Item) -> Option<String> {
    let left = i.runtime_ms()?.saturating_sub(i.resume_ms());
    let m = (left + 30_000) / 60_000;
    Some(if m >= 60 { format!("{} h {:02} min left", m / 60, m % 60) } else { format!("{} min left", m.max(1)) })
}

/// Home's Up next row from Next up.
pub fn row(items: &[(Item, Option<PathBuf>)]) -> Publish {
    Publish {
        id: CHANNEL.into(),
        kind: Kind::UpNext,
        title: Some("Next up".into()),
        items: items
            .iter()
            .map(|(i, still)| Card {
                id: i.id.clone(),
                title: if i.series_name.is_empty() { i.name.clone() } else { i.series_name.clone() },
                subtitle: if i.kind == crate::api::Kind::Movie { left(i) } else { Some(episode_line(i)) },
                uri: uri(&i.id),
                picture: still.as_ref().map(|p| p.to_string_lossy().into_owned()),
                // Left in the middle: how far.
                progress: (i.resume_ms() > 0).then(|| f64::from(i.progress())),
                featured: None,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(id: &str, series: &str, s: u32, e: u32, name: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "Id": id, "Name": name, "Type": "Episode", "SeriesName": series,
            "ParentIndexNumber": s, "IndexNumber": e, "RunTimeTicks": 36_000_000_000u64,
            "UserData": { "PlaybackPositionTicks": 9_000_000_000u64 }
        }))
        .unwrap()
    }

    #[test]
    fn the_row_names_the_show_and_opens_the_episode() {
        let id = "0123456789abcdef0123456789abcdef";
        let items = vec![(episode(id, "Severance", 2, 4, "Woe's Hollow"), Some(PathBuf::from("/data/local-storage/next-up/x.jpg")))];
        let c = row(&items);
        assert_eq!((c.id.as_str(), c.kind), (CHANNEL, Kind::UpNext));
        let card = &c.items[0];
        assert_eq!(card.title, "Severance");
        assert_eq!(card.subtitle.as_deref(), Some("S2 · E4 · Woe's Hollow"));
        assert_eq!(card.uri, format!("jellyfin://item/{id}"));
        assert_eq!(card.progress, Some(0.25), "left a quarter of the way in");
        assert_eq!(card.picture.as_deref(), Some("/data/local-storage/next-up/x.jpg"));
        assert_eq!(item_of(&card.uri), Some(id));
    }

    fn film(id: &str, played: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "Id": id, "Name": "Heat", "Type": "Movie", "RunTimeTicks": 36_000_000_000u64,
            "UserData": { "PlaybackPositionTicks": 10_800_000_000u64, "LastPlayedDate": played }
        }))
        .unwrap()
    }

    fn played(series: &str, at: &str) -> Item {
        serde_json::from_value(serde_json::json!({ "Id": "e", "Type": "Episode", "SeriesId": series, "UserData": { "LastPlayedDate": at } })).unwrap()
    }

    #[test]
    fn films_go_among_the_shows_by_when_they_were_played() {
        let mut a = episode("a1", "A", 1, 2, "x");
        a.series_id = "sa".into();
        let mut b = episode("b1", "B", 1, 2, "y");
        b.series_id = "sb".into();
        let shows = [played("sa", "2026-12-10T20:00:00Z"), played("sb", "2026-12-01T20:00:00Z")];
        let row = merge(vec![a, b], vec![film("f1", "2026-12-05T20:00:00Z"), film("f2", "2026-11-01T20:00:00Z")], &shows);
        let ids: Vec<_> = row.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a1", "f1", "b1", "f2"]);
        let c = row_of(&row);
        assert_eq!(c.items[1].title, "Heat");
        assert_eq!(c.items[1].subtitle.as_deref(), Some("42 min left"), "18 min into an hour");
    }

    fn row_of(items: &[Item]) -> Publish {
        row(&items.iter().map(|i| (i.clone(), None)).collect::<Vec<_>>())
    }

    #[test]
    fn stills_of_episodes_no_longer_listed_go() {
        let dir = std::env::temp_dir().join(format!("matte-jellyfin-next-up-{}", std::process::id()));
        let store = LocalStorage::new(&dir);
        for key in ["next-up/a", "next-up/b", "session"] {
            store.set(key, "x").unwrap();
        }
        forget_others(&store, |id| id == "a");
        assert_eq!(store.keys().unwrap(), ["next-up/a", "session"]);
        forget(&store);
        assert_eq!(store.keys().unwrap(), ["session"], "the rest of the app's storage is kept");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_item_uris_are_understood() {
        assert_eq!(item_of("jellyfin://item/abc/"), Some("abc"));
        assert_eq!(item_of("jellyfin://item/"), None);
        assert_eq!(item_of("jellyfin://item/a/b"), None);
        assert_eq!(item_of("jellyfin://show/abc"), None);
        assert_eq!(item_of("https://example.com"), None);
    }
}
