//! What the player is told about a title of the server, besides where it
//! is: its About (story, year, genres, who made it, poster) and its
//! chapters (decision 0026). Fetched when it is chosen; without them (an
//! old server, no network for a moment) it plays all the same.
//!
//! The sandbox's player (`org.matte.player.v1`) takes no segments to skip
//! yet: the server's aren't fetched.

use crate::api::{Api, Details, Item, Kind, MediaStream, Method, PlaybackInfo};
use crate::system::player::{About, Chapter, Credit};
use matte_storage::CacheStorage;
use std::path::{Path, PathBuf};

/// The poster the player shows, 2:3, at twice its size on the stage.
const POSTER: (u32, u32) = (416, 624);
/// Actors named in the About panel, in the server's order.
const STARRING: usize = 3;

/// Where the player's posters were kept before CacheStorage, in the data
/// folder: removed at start.
pub const OLD_DIR: &str = "playing";

/// The key of an item's poster for the player in the cache.
fn key(id: &str) -> String {
    format!("player-poster/{id}")
}

/// What is fetched before playing.
pub struct Fetched {
    pub details: Details,
    /// How to play it: as it is, or as the server converts it.
    pub plan: Plan,
    /// In the cache (`/cache`): the shell copies it when `Play` names it.
    pub poster: Option<PathBuf>,
}

/// The item's details and its poster (on a worker thread). The poster is
/// best effort: without it, About shows the rest.
pub fn fetch(api: &Api, item: &Item, cache: &CacheStorage) -> Result<Fetched, matte_http::Error> {
    let details = api.details(&item.id)?;
    let poster = poster(api, item, cache);
    let plan = plan(api, &item.id, api.playback_info(&item.id, &crate::decode::device_profile(), None, None));
    Ok(Fetched { details, plan, poster })
}

/// What the player is given to open a title, and what the server is told
/// about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub url: String,
    pub method: Method,
    /// Names this playback to the server: its own when it converts.
    pub session: String,
}

impl Plan {
    /// The file as it is, which is what was done before the server was
    /// asked (and what is done when it can't be).
    pub fn direct(api: &Api, id: &str) -> Plan {
        Plan { url: api.stream_url(id), method: Method::DirectPlay, session: crate::session::device_id() }
    }
}

/// How to play `id` from what the server said of it for this box. The file
/// as it is when the server agrees, else its conversion; and the file as it
/// is when the server couldn't say, or sent something that isn't a path on
/// itself: the player then refuses what it can't decode, as before.
pub fn plan(api: &Api, id: &str, info: Result<PlaybackInfo, matte_http::Error>) -> Plan {
    let info = match info {
        Ok(i) => i,
        Err(e) => {
            log::info!("jellyfin: playing as it is, the server wasn't asked how: {e}");
            return Plan::direct(api, id);
        }
    };
    let source = info.media_sources.iter().find(|s| s.id == id).or_else(|| info.media_sources.first());
    let session = Some(info.play_session_id.clone()).filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    let direct = Plan { session: session.clone().unwrap_or_else(crate::session::device_id), ..Plan::direct(api, id) };
    let Some(source) = source else { return direct };
    if source.supports_direct_play || source.transcoding_url.is_empty() {
        return direct;
    }
    match (api.server_url(&source.transcoding_url), session) {
        (Some(url), Some(session)) => Plan { url, method: Method::Transcode, session },
        _ => {
            log::warn!("jellyfin: the server's conversion can't be used, playing as it is");
            direct
        }
    }
}

/// The poster, kept in the app's cache: the system may take it away, and it
/// is fetched again then. Best effort.
fn poster(api: &Api, item: &Item, cache: &CacheStorage) -> Option<PathBuf> {
    if !item.has_poster() {
        return None;
    }
    let key = key(&item.id);
    if let Ok(Some(path)) = cache.path(&key) {
        return Some(path);
    }
    match api.poster(&item.id, item.poster_tag(), POSTER.0, POSTER.1).and_then(|b| cache.set(&key, b).map_err(|e| matte_http::Error::Network(e.to_string()))) {
        // The path the shell reads it from.
        Ok(()) => cache.path(&key).ok().flatten(),
        Err(e) => {
            log::info!("jellyfin: no poster for the player: {e}");
            None
        }
    }
}

/// The About panel's content.
pub fn about(item: &Item, d: &Details, poster: Option<&Path>) -> About {
    let names = |kind: &str, max: usize| -> Option<String> {
        let v: Vec<&str> = d.people.iter().filter(|p| p.kind == kind && !p.name.is_empty()).map(|p| p.name.as_str()).take(max).collect();
        (!v.is_empty()).then(|| v.join(", "))
    };
    let mut credits = Vec::new();
    if let Some(n) = names("Director", 2) {
        credits.push(Credit { role: "Director".into(), name: n });
    }
    if let Some(n) = names("Actor", STARRING) {
        credits.push(Credit { role: "Starring".into(), name: n });
    }
    About {
        // An episode: its own name, its show's is the player's title.
        title: (item.kind == Kind::Episode).then(|| item.name.clone()),
        year: item.production_year.map(i64::from),
        runtime_min: item.runtime_ms().map(|ms| (ms / 60_000) as i64).filter(|m| *m > 0),
        score: d.community_rating.filter(|r| *r > 0.0).map(f64::from),
        rating: item.official_rating.clone().filter(|r| !r.is_empty()),
        genres: (!d.genres.is_empty()).then(|| d.genres.clone()),
        overview: (!item.overview.is_empty()).then(|| item.overview.clone()),
        credits: (!credits.is_empty()).then_some(credits),
        poster: poster.map(|p| p.to_string_lossy().into_owned()),
    }
}

/// The chapters, in order. One chapter alone isn't worth a button.
pub fn chapters(d: &Details) -> Vec<Chapter> {
    let mut v: Vec<Chapter> =
        d.chapters.iter().map(|c| Chapter { title: Some(c.name.trim().to_string()).filter(|t| !t.is_empty()), start_ms: c.start_ms() as i64 }).collect();
    v.sort_by_key(|c| c.start_ms);
    v.dedup_by_key(|c| c.start_ms);
    if v.len() < 2 {
        v.clear();
    }
    v
}

/// What the viewer is told when `item` couldn't be played, from the
/// player's `error` ("Can't play this: …"). The shell already shows that
/// error: only a stream named here (the one the player would pick, as the
/// server describes the file) adds to it, else None.
pub fn why_not_played(item: &Item, error: &str, streams: &[MediaStream]) -> Option<String> {
    let what = match item.kind {
        Kind::Movie => "This film",
        Kind::Episode => "This episode",
        _ => "This title",
    };
    let low = error.to_ascii_lowercase();
    // A word of the error, not part of one ("dts" is also in "pts/dts").
    let says = |w: &str| !w.is_empty() && low.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == w);
    if !["decoder", "decode", "codec", "unsupported", "supported"].iter().any(|w| low.contains(w)) {
        return None;
    }
    for (kind, part) in [("Audio", "audio"), ("Video", "video")] {
        let of_kind = || streams.iter().filter(|s| s.kind == kind);
        let Some(s) = of_kind().find(|s| s.is_default).or_else(|| of_kind().next()) else { continue };
        if (says(part) || says(&s.codec.to_ascii_lowercase())) && !s.format().is_empty() {
            return Some(format!("{what}'s {part} ({}) can't be played on this box.", s.format()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api() -> Api {
        Api::new(matte_http::Client::default(), "http://nas:8096", "dev", None)
    }

    fn info(json: &str) -> Result<PlaybackInfo, matte_http::Error> {
        Ok(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn a_file_the_server_sends_as_it_is_plays_as_it_is() {
        let p = plan(&api(), "00ff", info(r#"{"PlaySessionId":"ps1","MediaSources":[{"Id":"00ff","SupportsDirectPlay":true}]}"#));
        assert_eq!((p.method, p.session.as_str()), (Method::DirectPlay, "ps1"));
        assert_eq!(p.url, "http://nas:8096/Videos/00ff/stream?static=true&mediaSourceId=00ff");
    }

    #[test]
    fn a_file_the_box_cannot_play_is_the_servers_conversion_without_its_token() {
        let json = r#"{"PlaySessionId":"ps2","MediaSources":[{"Id":"00ff","SupportsDirectPlay":false,
            "TranscodingUrl":"/videos/00ff/master.m3u8?MediaSourceId=00ff&api_key=secret&PlaySessionId=ps2"}]}"#;
        let p = plan(&api(), "00ff", info(json));
        assert_eq!((p.method, p.session.as_str()), (Method::Transcode, "ps2"));
        assert_eq!(p.url, "http://nas:8096/videos/00ff/master.m3u8?MediaSourceId=00ff&PlaySessionId=ps2");
    }

    #[test]
    fn what_cannot_be_used_plays_as_it_is() {
        let other = r#"{"PlaySessionId":"p","MediaSources":[{"Id":"00ff","TranscodingUrl":"http://evil.example/master.m3u8"}]}"#;
        let nothing = r#"{"PlaySessionId":"p","MediaSources":[{"Id":"00ff"}]}"#;
        let no_session = r#"{"MediaSources":[{"Id":"00ff","TranscodingUrl":"/videos/00ff/master.m3u8"}]}"#;
        for json in [other, nothing, no_session, r#"{}"#] {
            let p = plan(&api(), "00ff", info(json));
            assert_eq!(p.method, Method::DirectPlay, "{json}");
            assert!(p.url.contains("static=true") && !p.session.is_empty());
        }
        let p = plan(&api(), "00ff", Err(matte_http::Error::Status(500)));
        assert_eq!(p.method, Method::DirectPlay);
    }

    #[test]
    fn why_a_title_did_not_play_names_the_stream_at_fault() {
        let mut film = Item::default();
        film.kind = Kind::Movie;
        let s = |kind: &str, codec: &str, profile: &str, is_default| MediaStream {
            kind: kind.into(),
            codec: codec.into(),
            profile: profile.into(),
            is_default,
            ..Default::default()
        };
        let streams = [s("Video", "hevc", "Main 10", false), s("Audio", "ac3", "", false), s("Audio", "dts", "DTS-HD MA", true)];
        // The default audio track is the one played.
        assert_eq!(
            why_not_played(&film, "Can't play this: no audio decoder for dts", &streams).as_deref(),
            Some("This film's audio (DTS-HD MA) can't be played on this box.")
        );
        assert_eq!(
            why_not_played(&film, "Can't play this: video decoder failed", &streams).as_deref(),
            Some("This film's video (HEVC) can't be played on this box.")
        );
        // "dts" here isn't the codec, and nothing says decoding failed; a
        // bare "Decoder not found" names nothing: the shell's word is enough.
        assert_eq!(why_not_played(&film, "Can't play this: non monotonic pts/dts", &streams), None);
        assert_eq!(why_not_played(&film, "Can't play this: Decoder not found", &streams), None);
        let mut other = Item::default();
        other.kind = Kind::Other;
        let aac = [s("Audio", "aac", "LC", false)];
        assert_eq!(why_not_played(&other, "unsupported audio codec", &aac).as_deref(), Some("This title's audio (AAC) can't be played on this box."));
    }

    #[test]
    fn about_and_chapters_from_the_server() {
        let item: Item = serde_json::from_str(
            r#"{"Id":"0123456789abcdef0123456789abcdef","Name":"Big Buck Bunny","Type":"Movie","Overview":"A rabbit.",
                "ProductionYear":2008,"RunTimeTicks":6000000000,"OfficialRating":null}"#,
        )
        .unwrap();
        let d: Details = serde_json::from_str(
            r#"{"Genres":["Animation","Short"],"CommunityRating":6.8,
                "People":[{"Name":"Sacha Goedegebure","Type":"Director"},{"Name":"A","Type":"Actor"},{"Name":"W","Type":"Writer"}],
                "Chapters":[{"Name":"Intro","StartPositionTicks":150000000},{"Name":"Previously on","StartPositionTicks":0}]}"#,
        )
        .unwrap();
        let a = about(&item, &d, Some(Path::new("/data/p.jpg")));
        assert_eq!(a.title, None, "a film's name is the player's title");
        assert_eq!((a.year, a.runtime_min, a.rating.as_deref()), (Some(2008), Some(10), None));
        assert!((a.score.unwrap() - 6.8).abs() < 1e-6);
        let credit = |role: &str, name: &str| Credit { role: role.into(), name: name.into() };
        assert_eq!(a.credits, Some(vec![credit("Director", "Sacha Goedegebure"), credit("Starring", "A")]));
        assert_eq!(a.poster.as_deref(), Some("/data/p.jpg"));
        let c = chapters(&d);
        assert_eq!(c.iter().map(|c| (c.title.as_deref(), c.start_ms)).collect::<Vec<_>>(), [(Some("Previously on"), 0), (Some("Intro"), 15_000)]);
        let one: Details = serde_json::from_str(r#"{"Chapters":[{"Name":"Chapter 1","StartPositionTicks":0}],"People":null}"#).unwrap();
        assert!(chapters(&one).is_empty(), "one chapter: no button");
    }
}
