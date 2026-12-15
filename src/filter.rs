//! How a library's grid is filtered, kept per library in the app's data
//! folder next to its sort.

use crate::api::{is_id, ViewKind};
use matte_storage::LocalStorage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A genre of a library, as the server lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Genre {
    pub id: String,
    pub name: String,
}

/// Which titles a library shows; all of them when nothing is set.
///
/// Jellyfin's `/Items` has no parameter for HDR (only `isHd` and `is4K`
/// exist for the picture's size), so there is no HDR filter.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    /// Not watched yet.
    pub unwatched: bool,
    pub favorites: bool,
    /// A 4K file.
    pub uhd: bool,
    pub genre: Option<Genre>,
    /// The first year of the decade: 1990 for the nineties.
    pub decade: Option<u16>,
}

/// The decades offered, newest first.
pub const DECADES: [u16; 9] = [2020, 2010, 2000, 1990, 1980, 1970, 1960, 1950, 1940];

/// "1990s".
pub fn decade_label(first: u16) -> String {
    format!("{first}s")
}

impl Filter {
    /// Nothing is filtered out.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The parameters to add to an `/Items` query, each after an `&`.
    pub fn query(&self) -> String {
        let mut q = String::new();
        if self.unwatched {
            q.push_str("&isPlayed=false");
        }
        if self.favorites {
            q.push_str("&isFavorite=true");
        }
        if self.uhd {
            q.push_str("&is4K=true");
        }
        // The id goes into a URL: only one that looks like one.
        if let Some(g) = self.genre.as_ref().filter(|g| is_id(&g.id)) {
            q.push_str(&format!("&genreIds={}", g.id));
        }
        if let Some(d) = self.decade {
            let years: Vec<String> = (d..d + 10).map(|y| y.to_string()).collect();
            q.push_str(&format!("&years={}", years.join(",")));
        }
        q
    }

    /// What is filtered, in a few words: "Unwatched, Comedy".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.unwatched {
            parts.push("Unwatched".into());
        }
        if self.favorites {
            parts.push("Favorites".into());
        }
        if self.uhd {
            parts.push("4K".into());
        }
        parts.extend(self.genre.iter().map(|g| g.name.clone()));
        parts.extend(self.decade.map(decade_label));
        parts.join(", ")
    }

    /// Without what a library of `kind` can't be filtered by: 4K is for
    /// films, genres and decades for films and shows.
    pub fn only(mut self, kind: ViewKind) -> Self {
        if kind == ViewKind::Shows || kind == ViewKind::Collections {
            self.uhd = false;
        }
        if kind == ViewKind::Collections {
            (self.genre, self.decade) = (None, None);
        }
        self
    }
}

/// The bar above a library's posters: its sort, then what is filtered and
/// how many titles that leaves (once the server said).
pub fn bar_text(sort: crate::sort::Sort, filter: &Filter, found: Option<usize>) -> String {
    if filter.is_empty() {
        return format!("Sort: {} · {}", sort.by.label(), sort.order());
    }
    let count = match found {
        Some(0) => " · no titles".to_string(),
        Some(1) => " · 1 title".to_string(),
        Some(n) => format!(" · {n} titles"),
        None => String::new(),
    };
    format!("Sort & filter: {} · {}{count}", sort.by.label(), filter.summary())
}

/// Their key in LocalStorage.
const KEY: &str = "filters";

/// Each library's filter, by its id.
pub fn load(store: &LocalStorage) -> HashMap<String, Filter> {
    store.get_json(KEY).ok().flatten().unwrap_or_default()
}

/// Keep them; best effort.
pub fn save(store: &LocalStorage, filters: &HashMap<String, Filter>) {
    if let Err(e) = store.set_json(KEY, filters) {
        log::warn!("jellyfin: can't keep the filters: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sort::{By, Sort};

    fn comedy() -> Genre {
        Genre { id: "0123abcd".into(), name: "Comedy".into() }
    }

    #[test]
    fn filters_are_the_servers_parameters() {
        assert_eq!(Filter::default().query(), "");
        assert!(Filter::default().is_empty());
        let f = Filter { unwatched: true, favorites: true, uhd: true, genre: Some(comedy()), decade: Some(1990) };
        assert_eq!(f.query(), "&isPlayed=false&isFavorite=true&is4K=true&genreIds=0123abcd&years=1990,1991,1992,1993,1994,1995,1996,1997,1998,1999");
        let g = Filter { genre: Some(Genre { id: "x&evil=1".into(), name: "Bad".into() }), ..Default::default() };
        assert_eq!(g.query(), "", "an id that isn't one stays out of the URL");
    }

    #[test]
    fn the_bar_says_the_sort_the_filters_and_how_many_match() {
        let sort = Sort::default();
        assert_eq!(bar_text(sort, &Filter::default(), Some(1204)), "Sort: Name · A to Z", "no filter: the sort alone");
        let f = Filter { unwatched: true, genre: Some(comedy()), ..Default::default() };
        assert_eq!(bar_text(sort, &f, Some(42)), "Sort & filter: Name · Unwatched, Comedy · 42 titles");
        assert_eq!(bar_text(sort, &f, Some(1)), "Sort & filter: Name · Unwatched, Comedy · 1 title");
        assert_eq!(bar_text(sort, &f, Some(0)), "Sort & filter: Name · Unwatched, Comedy · no titles");
        assert_eq!(bar_text(Sort::new(By::Rating), &f, None), "Sort & filter: Rating · Unwatched, Comedy", "not counted yet");
        let d = Filter { favorites: true, uhd: true, decade: Some(1990), ..Default::default() };
        assert_eq!(d.summary(), "Favorites, 4K, 1990s");
    }

    #[test]
    fn films_and_shows_only_have_what_suits_them() {
        let f = Filter { unwatched: true, uhd: true, genre: Some(comedy()), decade: Some(2000), ..Default::default() };
        assert_eq!(f.clone().only(ViewKind::Films), f);
        assert_eq!(f.clone().only(ViewKind::Shows), Filter { uhd: false, ..f.clone() });
        assert_eq!(f.only(ViewKind::Collections), Filter { unwatched: true, ..Default::default() });
    }

    #[test]
    fn filters_are_kept_per_library_and_the_sorts_file_is_not_touched() {
        let dir = std::env::temp_dir().join(format!("jf-filter-{}", std::process::id()));
        let store = LocalStorage::new(dir.join("local-storage"));
        assert!(load(&store).is_empty());
        let mut m = HashMap::new();
        m.insert("lib1".to_string(), Filter { favorites: true, decade: Some(1980), ..Default::default() });
        save(&store, &m);
        assert_eq!(load(&store), m);
        // A filter saved by an older version lacks the newer fields.
        store.set("filters", br#"{"lib1":{"unwatched":true}}"#).unwrap();
        assert_eq!(load(&store)["lib1"], Filter { unwatched: true, ..Default::default() });
        assert!(!store.contains("sort"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
