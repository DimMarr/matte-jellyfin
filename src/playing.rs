//! What the player is told about a title of the server, besides where it
//! is: its About (story, year, genres, who made it, poster) and its
//! chapters (decision 0026). Fetched when it is chosen; without them (an
//! old server, no network for a moment) it plays all the same.

use crate::api::{Api, Details, Item, Kind, MediaStream, Segment};
use std::path::{Path, PathBuf};
use tvos_app::{Chapter, PlayAbout, PlaySegment, PlaySubtitle, SegmentKind};

/// The poster the player shows, 2:3, at twice its size on the stage.
const POSTER: (u32, u32) = (416, 624);
/// Actors named in the About panel, in the server's order.
const STARRING: usize = 3;

/// Where the poster of what plays is kept: one at a time.
pub fn dir(data: &Path) -> PathBuf {
    data.join("playing")
}

/// What is fetched before playing.
pub struct Fetched {
    pub details: Details,
    pub poster: Option<PathBuf>,
    pub segments: Vec<Segment>,
}

/// The item's details, its segments and its poster in `dir` (on a worker
/// thread). The poster and the segments are best effort: without them,
/// About shows the rest, and there is nothing to skip.
pub fn fetch(api: &Api, item: &Item, dir: &Path) -> Result<Fetched, tvos_http::Error> {
    // The segments meanwhile: a slow answer adds no wait to the rest.
    std::thread::scope(|s| {
        let segments = s.spawn(|| {
            api.segments(&item.id).unwrap_or_else(|e| {
                log::info!("jellyfin: no segments: {e}");
                Vec::new()
            })
        });
        let details = api.details(&item.id)?;
        let poster = poster(api, item, dir);
        let segments = segments.join().unwrap_or_default();
        Ok(Fetched { details, poster, segments })
    })
}

/// The poster in `dir`, best effort.
fn poster(api: &Api, item: &Item, dir: &Path) -> Option<PathBuf> {
    if item.has_poster() {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(format!("{}.jpg", item.id));
        // The last title's poster goes.
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.path() != path {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        if path.exists() {
            Some(path)
        } else {
            match api.poster(&item.id, POSTER.0, POSTER.1).and_then(|b| std::fs::write(&path, b).map_err(|e| tvos_http::Error::Network(e.to_string()))) {
                Ok(()) => Some(path),
                Err(e) => {
                    log::info!("jellyfin: no poster for the player: {e}");
                    None
                }
            }
        }
    } else {
        None
    }
}

/// The subtitle files next to the video: the stream carries only those in
/// it. Text ones only; the server gives them in their own format when the
/// player reads it, else as SRT.
pub fn subtitles(api: &Api, item: &Item, streams: &[MediaStream]) -> Vec<PlaySubtitle> {
    streams
        .iter()
        .filter(|s| s.kind == "Subtitle" && s.is_external && s.is_text_subtitle_stream)
        .map(|s| {
            let (ext, format) = match s.codec.to_ascii_lowercase().as_str() {
                // Asked in their own format, the server sends the file as
                // it is: styles and positions kept.
                "ass" => ("ass", "ass"),
                "ssa" => ("ssa", "ass"),
                "webvtt" | "vtt" => ("vtt", "webvtt"),
                _ => ("srt", "srt"),
            };
            PlaySubtitle {
                url: api.subtitle_url(&item.id, s.index, ext),
                language: s.language.clone(),
                title: s.title.clone(),
                forced: s.is_forced,
                default: s.is_default,
                format: Some(format.into()),
            }
        })
        .collect()
}

/// What the player may skip, in order. Unknown kinds and empty ones are
/// left out.
pub fn segments(list: &[Segment]) -> Vec<PlaySegment> {
    let mut v: Vec<PlaySegment> = list
        .iter()
        .filter_map(|s| {
            let kind = match s.kind.as_str() {
                "Intro" => SegmentKind::Intro,
                "Outro" => SegmentKind::Outro,
                "Recap" => SegmentKind::Recap,
                "Preview" => SegmentKind::Preview,
                "Commercial" => SegmentKind::Commercial,
                _ => return None,
            };
            let (start_ms, end_ms) = (s.start_ticks / 10_000, s.end_ticks / 10_000);
            // Under a second isn't worth a button.
            (end_ms > start_ms + 1_000).then_some(PlaySegment { kind, start_ms, end_ms })
        })
        .collect();
    v.sort_by_key(|s| s.start_ms);
    v
}

/// The About panel's content.
pub fn about(item: &Item, d: &Details, poster: Option<&Path>) -> PlayAbout {
    let names = |kind: &str, max: usize| -> Option<String> {
        let v: Vec<&str> = d.people.iter().filter(|p| p.kind == kind && !p.name.is_empty()).map(|p| p.name.as_str()).take(max).collect();
        (!v.is_empty()).then(|| v.join(", "))
    };
    let mut credits = Vec::new();
    if let Some(n) = names("Director", 2) {
        credits.push(("Director".to_string(), n));
    }
    if let Some(n) = names("Actor", STARRING) {
        credits.push(("Starring".to_string(), n));
    }
    PlayAbout {
        // An episode: its own name, its show's is the player's title.
        title: if item.kind == Kind::Episode { item.name.clone() } else { String::new() },
        year: item.production_year,
        runtime_min: item.runtime_ms().map(|ms| (ms / 60_000) as u32).filter(|m| *m > 0),
        score: d.community_rating.filter(|r| *r > 0.0),
        rating: item.official_rating.clone().filter(|r| !r.is_empty()),
        genres: d.genres.clone(),
        overview: item.overview.clone(),
        credits,
        poster: poster.map(|p| p.to_string_lossy().into_owned()),
    }
}

/// The chapters, in order. One chapter alone isn't worth a button.
pub fn chapters(d: &Details) -> Vec<Chapter> {
    let mut v: Vec<Chapter> = d.chapters.iter().map(|c| Chapter { title: c.name.trim().to_string(), start_ms: c.start_ms() }).collect();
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
    fn subtitle_files_and_segments_for_the_player() {
        let user = crate::api::User { id: "u1".into(), name: "Ana".into(), token: "tok".into() };
        let api = Api::new(tvos_http::Client::default(), "http://jf:8096", "dev", Some(user));
        let mut film = Item::default();
        film.id = "f1".into();
        let streams: Vec<MediaStream> = serde_json::from_str(
            r#"[{"Type":"Video","Codec":"h264","Index":0},
                {"Type":"Subtitle","Codec":"subrip","Index":2,"IsExternal":true,"IsTextSubtitleStream":true,"Language":"fre","IsForced":true},
                {"Type":"Subtitle","Codec":"ass","Index":3,"IsExternal":true,"IsTextSubtitleStream":true,"Language":"eng","Title":"SDH","IsDefault":true},
                {"Type":"Subtitle","Codec":"subrip","Index":4,"IsTextSubtitleStream":true,"Language":"eng"},
                {"Type":"Subtitle","Codec":"PGSSUB","Index":5,"IsExternal":true,"IsTextSubtitleStream":false}]"#,
        )
        .unwrap();
        let s = subtitles(&api, &film, &streams);
        assert_eq!(s.len(), 2, "files next to the video, as text: not the file's own, not pictures");
        assert_eq!(s[0].url, "http://jf:8096/Videos/f1/f1/Subtitles/2/Stream.srt");
        assert_eq!((s[0].language.as_str(), s[0].forced, s[0].default, s[0].format.as_deref()), ("fre", true, false, Some("srt")));
        assert_eq!((s[1].url.ends_with("/Subtitles/3/Stream.ass"), s[1].title.as_str(), s[1].default), (true, "SDH", true));
        assert!(!s[0].url.contains("tok"), "the token goes in the headers");
        let list: Vec<Segment> = serde_json::from_str(
            r#"[{"Type":"Outro","StartTicks":30000000000,"EndTicks":36000000000},
                {"Type":"Intro","StartTicks":600000000,"EndTicks":1500000000},
                {"Type":"Unknown","StartTicks":0,"EndTicks":100000000},
                {"Type":"Recap","StartTicks":0,"EndTicks":5000000}]"#,
        )
        .unwrap();
        let v = segments(&list);
        assert_eq!(
            v.iter().map(|s| (s.kind, s.start_ms, s.end_ms)).collect::<Vec<_>>(),
            [(SegmentKind::Intro, 60_000, 150_000), (SegmentKind::Outro, 3_000_000, 3_600_000)]
        );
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
        assert_eq!(a.title, "", "a film's name is the player's title");
        assert_eq!((a.year, a.runtime_min, a.score, a.rating.as_deref()), (Some(2008), Some(10), Some(6.8), None));
        assert_eq!(a.credits, [("Director".to_string(), "Sacha Goedegebure".to_string()), ("Starring".to_string(), "A".to_string())]);
        assert_eq!(a.poster.as_deref(), Some("/data/p.jpg"));
        let c = chapters(&d);
        assert_eq!(c.iter().map(|c| (c.title.as_str(), c.start_ms)).collect::<Vec<_>>(), [("Previously on", 0), ("Intro", 15_000)]);
        let one: Details = serde_json::from_str(r#"{"Chapters":[{"Name":"Chapter 1","StartPositionTicks":0}],"People":null}"#).unwrap();
        assert!(chapters(&one).is_empty(), "one chapter: no button");
    }
}
