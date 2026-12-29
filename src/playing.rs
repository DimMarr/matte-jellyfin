//! What the player is told about a title of the server, besides where it
//! is: its About (story, year, genres, who made it, poster) and its
//! chapters (decision 0026). Fetched when it is chosen; without them (an
//! old server, no network for a moment) it plays all the same.
//!
//! The sandbox's player (`dev.mattetv.player.v1`) takes no segments to skip
//! yet: the server's aren't fetched.

use crate::api::{Api, Details, Item, Kind, MediaStream};
use crate::system::player::{About, Chapter, Credit, Subtitle, MAX_SUBTITLES};
use crate::tracks::{self, Choice, Override, Prefs, Sub};
use matte_storage::CacheStorage;
use std::collections::HashMap;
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
    /// Its chapters are those of the version played.
    pub details: Details,
    /// The file as it is, with the tracks to start with.
    pub plan: Plan,
    /// In the cache (`/cache`): the shell copies it when `Play` names it.
    pub poster: Option<PathBuf>,
}

/// The item's details and its poster, and the file with the tracks the
/// user's settings (`known` when the server can't be asked now) and the
/// viewer's choices take (on a worker thread): the `version` they chose,
/// else Jellyfin's default, and the tracks chosen for it in `over`. The poster is best effort:
/// without it, About shows the rest. The file always goes as it is: the
/// player decides what it can decode, the server never converts it.
pub fn fetch(
    api: &Api,
    item: &Item,
    cache: &CacheStorage,
    version: Option<&str>,
    over: &HashMap<String, Override>,
    known: Prefs,
) -> Result<Fetched, matte_http::Error> {
    let mut details = api.details(&item.id)?;
    let source = details.version(version).map_or(&item.id, |v| &v.id).clone();
    if source != item.id {
        // The item's chapters are of its own file: another cut has others.
        // Without them, none rather than wrong ones.
        details.chapters = api.details(&source).map(|d| d.chapters).unwrap_or_default();
    }
    let poster = poster(api, item, cache);
    // Their settings as they are now: changed on another device meanwhile.
    let prefs = api.account().map(|a| a.tracks).unwrap_or(known);
    let plan = Plan::of(api, &item.id, &details, version, over, &prefs);
    Ok(Fetched { details, plan, poster })
}

/// What the player is given to open a title, and what the server is told
/// about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub url: String,
    /// The version played; the item's id when it has only one.
    pub source: String,
    /// Names this playback to the server.
    pub session: String,
    /// The starting tracks (decision 0062): the file's own audio and
    /// subtitle streams by their index in it (-1: no subtitles), or
    /// `subtitle_external`, a place in `subtitles`.
    pub audio_stream: Option<i64>,
    pub subtitle_stream: Option<i64>,
    pub subtitle_external: Option<i64>,
    /// The subtitles in files of their own, next to the video.
    pub subtitles: Vec<Subtitle>,
}

impl Plan {
    /// The file as it is, with no tracks said: what is done when its
    /// details couldn't be fetched.
    pub fn direct(api: &Api, id: &str) -> Plan {
        Plan {
            url: api.stream_url(id, id),
            source: id.into(),
            session: crate::session::device_id(),
            audio_stream: None,
            subtitle_stream: None,
            subtitle_external: None,
            subtitles: vec![],
        }
    }

    /// The `version` chosen of a title (or its default one), with the
    /// tracks the viewer chose for it, else those of their settings.
    pub fn of(api: &Api, id: &str, details: &Details, version: Option<&str>, over: &HashMap<String, Override>, prefs: &Prefs) -> Plan {
        let source = details.version(version).map_or(id, |v| &v.id);
        let streams = details.streams(version);
        let choice = tracks::choose(streams, prefs, &over.get(source).copied().unwrap_or_default());
        Plan::direct_with(api, id, source, streams, choice)
    }

    /// The file `source` as it is, with these tracks (what `streams` says of it).
    fn direct_with(api: &Api, id: &str, source: &str, streams: &[MediaStream], choice: Choice) -> Plan {
        let external: Vec<&MediaStream> =
            streams.iter().filter(|s| s.kind == "Subtitle" && s.is_external && s.is_text_subtitle_stream).take(MAX_SUBTITLES).collect();
        let subtitles: Vec<Subtitle> = external
            .iter()
            .enumerate()
            .filter_map(|(n, s)| {
                let url = api.server_url(&format!("/Videos/{id}/{source}/Subtitles/{}/0/Stream.vtt", s.index))?;
                Some(subtitle(url, s, n + 1))
            })
            .collect();
        let (mut subtitle_stream, mut subtitle_external) = (None, None);
        match choice.subtitle {
            Sub::Auto => {}
            Sub::Off => subtitle_stream = Some(-1),
            Sub::Stream(i) => match external.iter().position(|s| s.index == i) {
                // A file next to the video: its place in the list given.
                Some(p) if p < subtitles.len() => subtitle_external = Some(p as i64),
                Some(_) => {}
                None => subtitle_stream = Some(i),
            },
        }
        Plan {
            url: api.stream_url(id, source),
            source: source.into(),
            audio_stream: choice.audio,
            subtitle_stream,
            subtitle_external,
            subtitles,
            ..Plan::direct(api, id)
        }
    }
}

/// A subtitle file for the player, named as the Subtitles list will show it.
fn subtitle(url: String, s: &MediaStream, n: usize) -> Subtitle {
    let (name, _) = tracks::subtitle_label(s, n);
    Subtitle {
        url,
        language: Some(s.language.clone()).filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("und")),
        name: Some(name),
        default: Some(false),
        forced: Some(s.is_forced),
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

    const AUTO: Choice = Choice { audio: None, subtitle: Sub::Auto };

    fn streams() -> Vec<MediaStream> {
        let s = |kind: &str, index, language: &str, external: bool| MediaStream {
            kind: kind.into(),
            index,
            language: language.into(),
            is_external: external,
            is_text_subtitle_stream: kind == "Subtitle",
            ..Default::default()
        };
        vec![s("Video", 0, "", false), s("Audio", 1, "fre", false), s("Audio", 2, "eng", false), s("Subtitle", 3, "eng", false), s("Subtitle", 4, "fre", true)]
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

    #[test]
    fn the_version_chosen_is_played_with_its_own_tracks() {
        let d: Details = serde_json::from_str(
            r#"{"MediaSources":[
                {"Id":"00ff","MediaStreams":[{"Type":"Audio","Index":1},{"Type":"Audio","Index":2}]},
                {"Id":"00ee","MediaStreams":[{"Type":"Audio","Index":1},{"Type":"Audio","Index":2},
                    {"Type":"Subtitle","Index":3,"IsExternal":true,"IsTextSubtitleStream":true}]}]}"#,
        )
        .unwrap();
        let over = HashMap::from([("00ff".to_string(), Override { audio: Some(2), subtitle: None })]);
        let p = Plan::of(&api(), "00ff", &d, None, &over, &Prefs::default());
        assert_eq!((p.source.as_str(), p.audio_stream), ("00ff", Some(2)));
        let p = Plan::of(&api(), "00ff", &d, Some("00ee"), &over, &Prefs::default());
        assert_eq!((p.source.as_str(), p.audio_stream), ("00ee", None), "the tracks were chosen for the other file");
        assert_eq!(p.url, "http://nas:8096/Videos/00ff/stream?static=true&mediaSourceId=00ee");
        assert_eq!(p.subtitles[0].url, "http://nas:8096/Videos/00ff/00ee/Subtitles/3/0/Stream.vtt");
    }

    #[test]
    fn a_file_played_as_it_is_starts_with_the_chosen_tracks_of_the_file() {
        // English sound, the French subtitles are a file next to the video.
        let p = Plan::direct_with(&api(), "00ff", "00ff", &streams(), Choice { audio: Some(2), subtitle: Sub::Stream(4) });
        assert_eq!(p.url, "http://nas:8096/Videos/00ff/stream?static=true&mediaSourceId=00ff");
        assert_eq!((p.audio_stream, p.subtitle_stream, p.subtitle_external), (Some(2), None, Some(0)));
        assert_eq!(p.subtitles.len(), 1);
        assert_eq!(p.subtitles[0].url, "http://nas:8096/Videos/00ff/00ff/Subtitles/4/0/Stream.vtt");
        assert_eq!((p.subtitles[0].language.as_deref(), p.subtitles[0].name.as_deref()), (Some("fre"), Some("French")));
        // An embedded one is the file's, by its number; none at all is -1.
        let p = Plan::direct_with(&api(), "00ff", "00ff", &streams(), Choice { audio: None, subtitle: Sub::Stream(3) });
        assert_eq!((p.audio_stream, p.subtitle_stream, p.subtitle_external), (None, Some(3), None));
        let p = Plan::direct_with(&api(), "00ff", "00ff", &streams(), Choice { audio: None, subtitle: Sub::Off });
        assert_eq!((p.subtitle_stream, p.subtitle_external), (Some(-1), None));
        // No opinion: the player's pick, the file next to the video offered.
        let p = Plan::direct_with(&api(), "00ff", "00ff", &streams(), AUTO);
        assert_eq!((p.audio_stream, p.subtitle_stream, p.subtitle_external, p.subtitles.len()), (None, None, None, 1));
    }
}
