//! `tmdb://` URIs (Matte's docs/apps/intents.md): another app, or Home, opens
//! a title by its TMDB id, and Jellyfin finds it on the server.
//!
//! - `tmdb://movie/<id>`: the film plays from where it was left.
//! - `tmdb://show/<id>`: the show opens on its page; `…/<season>` too.
//! - `tmdb://show/<id>/<season>/<episode>`: that episode plays from where
//!   it was left; the show's page opens when the server hasn't got it.
//!
//! Ids and numbers are digits only: they go into the server's URLs.

/// What a `tmdb://` URI names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    Movie(u64),
    Show { id: u64, season: Option<u32>, episode: Option<u32> },
}

impl Title {
    /// The TMDB id of the film or the show.
    pub fn id(self) -> u64 {
        match self {
            Title::Movie(id) | Title::Show { id, .. } => id,
        }
    }

    /// The server's item type it is found as.
    pub fn kind(self) -> &'static str {
        match self {
            Title::Movie(_) => "Movie",
            Title::Show { .. } => "Series",
        }
    }
}

/// The title a `tmdb://` URI names, or None for any other URI, or one
/// this app doesn't know. Scheme and host ignore case; a trailing slash,
/// a query and a fragment don't count.
pub fn parse(uri: &str) -> Option<Title> {
    let (scheme, rest) = uri.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("tmdb") {
        return None;
    }
    let rest = rest.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    let mut parts = rest.split('/');
    let host = parts.next()?.to_ascii_lowercase();
    let numbers: Vec<&str> = parts.collect();
    let id = number::<u64>(numbers.first()?)?;
    if id == 0 {
        return None;
    }
    match (host.as_str(), &numbers[1..]) {
        ("movie", []) => Some(Title::Movie(id)),
        // TMDB says "tv"; Matte's examples say "show".
        ("show" | "tv", rest) if rest.len() <= 2 => {
            let numbers: Option<Vec<u32>> = rest.iter().map(|n| number(n)).collect();
            let numbers = numbers?;
            let (season, episode) = (numbers.first().copied(), numbers.get(1).copied());
            Some(Title::Show { id, season, episode })
        }
        _ => None,
    }
}

/// Digits only: no sign, no space, no empty.
fn number<T: std::str::FromStr>(s: &str) -> Option<T> {
    (!s.is_empty() && s.len() <= 19 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_and_shows_are_read() {
        assert_eq!(parse("tmdb://movie/1368337"), Some(Title::Movie(1368337)));
        assert_eq!(parse("tmdb://show/1396"), Some(Title::Show { id: 1396, season: None, episode: None }));
        assert_eq!(parse("tmdb://show/1396/1"), Some(Title::Show { id: 1396, season: Some(1), episode: None }));
        assert_eq!(parse("tmdb://show/1396/1/5"), Some(Title::Show { id: 1396, season: Some(1), episode: Some(5) }));
        assert_eq!(parse("tmdb://tv/1396/0/2"), Some(Title::Show { id: 1396, season: Some(0), episode: Some(2) }));
    }

    #[test]
    fn case_slashes_queries_and_fragments_dont_count() {
        assert_eq!(parse("TMDB://Movie/603/"), Some(Title::Movie(603)));
        assert_eq!(parse("tmdb://movie/603?from=home#x"), Some(Title::Movie(603)));
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "jellyfin://item/00ff",
            "tmdb://",
            "tmdb://movie",
            "tmdb://movie/",
            "tmdb://movie/0",
            "tmdb://movie/abc",
            "tmdb://movie/-3",
            "tmdb://movie/+3",
            "tmdb://movie/603/1",
            "tmdb://movie/603&isFavorite=true",
            "tmdb://person/287",
            "tmdb://show/1396/x",
            "tmdb://show/1396/1/5/2",
            "tmdb://show/99999999999999999999",
            "tmdb:movie/603",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_title_says_what_the_server_lists_it_as() {
        assert_eq!(Title::Movie(603).kind(), "Movie");
        assert_eq!(parse("tmdb://show/1396/1/5").unwrap().kind(), "Series");
        assert_eq!(parse("tmdb://show/1396/1/5").unwrap().id(), 1396);
    }
}
