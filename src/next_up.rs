//! Jellyfin's Next up on Home: the next episode of each show being
//! watched, published as Home's Up next row (decision 0022,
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
    let items = api.next_up(SHOWN)?.items;
    let mut out = Vec::new();
    for item in items {
        let key = format!("{PREFIX}{}", item.id);
        let still = if let Ok(Some(path)) = store.path(&key) {
            Some(path)
        } else if item.has_poster() {
            match api.poster(&item.id, item.poster_tag(), STILL.0, STILL.1) {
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
                subtitle: Some(episode_line(i)),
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
