//! Jellyfin's titles in Home's featured banner: the films and shows last
//! added to the server and not watched yet, shown full screen in turn with
//! the other apps' (docs/apps/content.md, `Featured`). Watch opens
//! `jellyfin://item/<id>` here: a film plays from where it was left, a
//! show opens on its page.
//!
//! Like Next up, the row stays on Home while Jellyfin isn't running: it is
//! refreshed when the app starts signed in, after signing in and after
//! playback, and signing out takes it off. Backdrops and logos are kept
//! in LocalStorage, fetched once per title; the shell copies them when the
//! row is published.

use crate::api::{Api, Item, Kind as ItemKind};
use crate::next_up::uri;
use crate::system::content::{Featured, FeaturedKind, Item as Card, Kind, Publish};
use matte_http::Error;
use matte_storage::LocalStorage;
use std::path::PathBuf;

/// The row's id, unique within the app.
pub const CHANNEL: &str = "featured";
/// Titles in turn on Home: a few, with the other apps'.
const SHOWN: usize = 6;
/// Backdrops at Home's stage size (it fills the screen).
const BACKDROP: (u32, u32) = (1920, 1080);
/// Logos, wide enough for where Home puts the title.
const LOGO_WIDTH: u32 = 800;
/// Genres shown on the details line.
const GENRES: usize = 3;
/// The overview, cut at a word: Home shows a few lines of it.
const OVERVIEW: usize = 600;
/// The prefix of the pictures' keys in LocalStorage.
const PREFIX: &str = "featured/";

/// One title, with its pictures in LocalStorage.
pub struct Title {
    item: Item,
    backdrop: PathBuf,
    logo: Option<PathBuf>,
}

fn key(id: &str, what: &str) -> String {
    format!("{PREFIX}{id}/{what}")
}

/// The picture at `key`, fetched with `get` if it isn't kept yet.
fn kept(store: &LocalStorage, key: &str, get: impl FnOnce() -> Result<Vec<u8>, Error>) -> Option<PathBuf> {
    if let Ok(Some(path)) = store.path(key) {
        return Some(path);
    }
    match get() {
        Ok(bytes) => match store.set(key, bytes) {
            Ok(()) => store.path(key).ok().flatten(),
            Err(e) => {
                log::warn!("jellyfin: a featured picture: {e}");
                None
            }
        },
        Err(e) => {
            log::info!("jellyfin: no featured picture: {e}");
            None
        }
    }
}

/// Fetch the featured titles and their pictures into `store` (on a worker
/// thread). A title whose backdrop can't be had is left out; pictures of
/// titles no longer listed are deleted.
pub fn fetch(api: &Api, store: &LocalStorage) -> Result<Vec<Title>, Error> {
    let items = api.featured(SHOWN)?.items;
    let mut out = Vec::new();
    for item in items.into_iter().filter(|i| i.has_backdrop() && i.production_year.is_some()) {
        let Some(backdrop) = kept(store, &key(&item.id, "backdrop"), || api.backdrop(&item.id, item.backdrop_tag(), BACKDROP.0, BACKDROP.1)) else {
            continue;
        };
        let logo = if item.has_logo() { kept(store, &key(&item.id, "logo"), || api.logo(&item.id, item.logo_tag(), LOGO_WIDTH)) } else { None };
        out.push(Title { item, backdrop, logo });
    }
    forget_others(store, |id| out.iter().any(|t| t.item.id == id));
    Ok(out)
}

/// Delete the pictures of titles for which `keep` is false.
fn forget_others(store: &LocalStorage, keep: impl Fn(&str) -> bool) {
    let Ok(keys) = store.keys() else { return };
    for key in keys {
        let id = key.strip_prefix(PREFIX).and_then(|rest| rest.split('/').next());
        if id.is_some_and(|id| !keep(id)) {
            let _ = store.remove(&key);
        }
    }
}

/// Everything about the row goes: signed out, or server forgotten.
pub fn forget(store: &LocalStorage) {
    forget_others(store, |_| false);
}

/// `text` cut to `max` bytes at most, at a word, with an ellipsis.
fn shortened(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &text[..end];
    let cut = cut.rsplit_once(char::is_whitespace).map_or(cut, |(before, _)| before);
    format!("{}…", cut.trim_end_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation()))
}

fn details(i: &Item, t: &Title) -> Featured {
    let series = i.kind == ItemKind::Series;
    Featured {
        kind: if series { FeaturedKind::Series } else { FeaturedKind::Movie },
        year: i64::from(i.production_year.unwrap_or_default()),
        genres: (!i.genres.is_empty()).then(|| i.genres.iter().take(GENRES).cloned().collect()),
        runtime_min: if series { None } else { i.runtime_ms().map(|ms| (ms / 60_000) as i64).filter(|m| *m > 0) },
        seasons: if series { i.child_count.filter(|n| *n > 0).map(i64::from) } else { None },
        rating: i.official_rating.clone().filter(|r| !r.trim().is_empty()),
        overview: shortened(&i.overview, OVERVIEW),
        backdrop: t.backdrop.to_string_lossy().into_owned(),
        logo: t.logo.as_ref().map(|p| p.to_string_lossy().into_owned()),
    }
}

/// Home's featured row.
pub fn row(titles: &[Title]) -> Publish {
    Publish {
        id: CHANNEL.into(),
        kind: Kind::Featured,
        title: None,
        items: titles
            .iter()
            .map(|t| Card {
                id: t.item.id.clone(),
                title: t.item.name.clone(),
                subtitle: None,
                uri: uri(&t.item.id),
                picture: None,
                progress: None,
                featured: Some(details(&t.item, t)),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(v: serde_json::Value, logo: bool) -> Title {
        Title {
            item: serde_json::from_value(v).unwrap(),
            backdrop: PathBuf::from("/data/local-storage/featured/b"),
            logo: logo.then(|| PathBuf::from("/data/local-storage/featured/l")),
        }
    }

    #[test]
    fn a_film_has_its_runtime_and_opens_itself() {
        let id = "0123456789abcdef0123456789abcdef";
        let t = title(
            serde_json::json!({
                "Id": id, "Name": "Dune: Part Two", "Type": "Movie", "ProductionYear": 2024,
                "Genres": ["Science Fiction", "Adventure", "Drama", "Action"], "OfficialRating": "PG-13",
                "RunTimeTicks": 99_600_000_000u64, "Overview": "Paul Atreides unites with the Fremen.",
                "BackdropImageTags": ["b1"], "ImageTags": { "Logo": "l1" }
            }),
            true,
        );
        assert!(t.item.has_backdrop() && t.item.has_logo());
        let c = row(&[t]);
        assert_eq!((c.id.as_str(), c.kind), (CHANNEL, Kind::Featured));
        let card = &c.items[0];
        assert_eq!(card.title, "Dune: Part Two");
        assert_eq!(card.uri, format!("jellyfin://item/{id}"));
        let f = card.featured.as_ref().unwrap();
        assert_eq!((f.kind, f.year, f.runtime_min, f.seasons), (FeaturedKind::Movie, 2024, Some(166), None));
        assert_eq!(f.genres.as_deref(), Some(&["Science Fiction".to_string(), "Adventure".into(), "Drama".into()][..]), "three at most");
        assert_eq!(f.rating.as_deref(), Some("PG-13"));
        assert_eq!(f.backdrop, "/data/local-storage/featured/b");
        assert_eq!(f.logo.as_deref(), Some("/data/local-storage/featured/l"));
    }

    #[test]
    fn a_show_has_its_seasons() {
        let t = title(
            serde_json::json!({
                "Id": "fedcba9876543210fedcba9876543210", "Name": "Severance", "Type": "Series",
                "ProductionYear": 2022, "ChildCount": 2, "RunTimeTicks": 30_000_000_000u64,
                "BackdropImageTags": ["b"]
            }),
            false,
        );
        let f = row(&[t]).items[0].featured.clone().unwrap();
        assert_eq!((f.kind, f.runtime_min, f.seasons), (FeaturedKind::Series, None, Some(2)));
        assert_eq!((f.genres, f.rating, f.logo), (None, None, None));
    }

    #[test]
    fn a_long_overview_is_cut_at_a_word() {
        assert_eq!(shortened("  short  ", 600), "short");
        assert_eq!(shortened("one two three", 9), "one two…");
        assert_eq!(shortened("deux étés, encore", 10), "deux…", "never inside a character");
    }

    #[test]
    fn pictures_of_titles_gone_are_deleted() {
        let dir = std::env::temp_dir().join(format!("jellyfin-featured-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = LocalStorage::new(&dir);
        for k in [key("a", "backdrop"), key("a", "logo"), key("b", "backdrop"), "next-up/a".into()] {
            store.set(&k, "x").unwrap();
        }
        forget_others(&store, |id| id == "a");
        assert_eq!(store.keys().unwrap(), ["featured/a/backdrop", "featured/a/logo", "next-up/a"]);
        forget(&store);
        assert_eq!(store.keys().unwrap(), ["next-up/a"], "Next up's are not this row's");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
