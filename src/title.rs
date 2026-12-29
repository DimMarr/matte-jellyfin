//! What a title's page says of it beyond its name: ratings, genres, who
//! made it, what the file is like (4K, HDR, 5.1, languages), and its cast.

use crate::api::{Details, Item, MediaStream, Person, Version};

/// Cards on a title's cast shelf.
const CAST: usize = 20;
/// Languages named before "+N".
const LANGUAGES: usize = 3;

/// "★ 7.8 · 87%": the community's score out of 10, the critics' out of 100.
/// Either is left out when the server has none (0 is "none" too).
pub fn ratings(d: &Details) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(r) = d.community_rating.filter(|r| *r > 0.0) {
        v.push(format!("★ {r:.1}"));
    }
    if let Some(r) = d.critic_rating.filter(|r| *r > 0.0) {
        v.push(format!("{}%", r.round() as u32));
    }
    v
}

/// "Drama, Sci-Fi · Directed by Denis Villeneuve".
pub fn facts(d: &Details) -> String {
    let mut v = Vec::new();
    if !d.genres.is_empty() {
        v.push(d.genres.iter().take(4).cloned().collect::<Vec<_>>().join(", "));
    }
    let directors: Vec<&str> = d.people.iter().filter(|p| p.kind == "Director" && !p.name.is_empty()).map(|p| p.name.as_str()).take(2).collect();
    if !directors.is_empty() {
        v.push(format!("Directed by {}", directors.join(" and ")));
    }
    v.join(" · ")
}

/// The file's labels: "4K", "Dolby Vision", "HDR10", "5.1", "Atmos", from
/// its default video and audio.
pub fn badges(streams: &[MediaStream]) -> Vec<String> {
    let first = |kind: &str| {
        let all: Vec<&MediaStream> = streams.iter().filter(|s| s.kind == kind).collect();
        all.iter().find(|s| s.is_default).or_else(|| all.first()).copied()
    };
    let mut v = Vec::new();
    if let Some(s) = first("Video") {
        if s.width.is_some_and(|w| w >= 3800) || s.height.is_some_and(|h| h >= 2000) {
            v.push("4K".to_string());
        }
        let t = s.video_range_type.to_ascii_uppercase();
        if t.starts_with("DOVI") {
            v.push("Dolby Vision".into());
        }
        if t.contains("HDR10PLUS") {
            v.push("HDR10+".into());
        } else if t.contains("HDR10") {
            v.push("HDR10".into());
        } else if t == "HLG" {
            v.push("HLG".into());
        } else if t.is_empty() && s.video_range.eq_ignore_ascii_case("HDR") {
            v.push("HDR".into());
        }
    }
    if let Some(s) = first("Audio") {
        match s.channels {
            Some(8) => v.push("7.1".into()),
            Some(6) => v.push("5.1".into()),
            _ => {}
        }
        if s.audio_spatial_format.eq_ignore_ascii_case("DolbyAtmos") {
            v.push("Atmos".into());
        } else if s.audio_spatial_format.eq_ignore_ascii_case("DTSX") {
            v.push("DTS:X".into());
        }
    }
    v
}

/// A version's row: ("Director's Cut", "1080p · 5.1 · 2 h 35 min · 12.4 GB").
/// `n` names one the server doesn't.
pub fn version_label(v: &Version, n: usize) -> (String, String) {
    let name = match v.name.trim() {
        "" => format!("Version {n}"),
        name => name.to_string(),
    };
    let mut detail = badges(&v.media_streams);
    if let Some(r) = resolution(&v.media_streams).filter(|r| !detail.iter().any(|d| d == r)) {
        detail.insert(0, r.into());
    }
    // Said by the name already ("2160p", "4K").
    detail.retain(|d| !name.eq_ignore_ascii_case(d) && !(d == "4K" && name.eq_ignore_ascii_case("2160p")));
    if let Some(ms) = v.run_time_ticks.map(|t| t / 10_000).filter(|ms| *ms > 0) {
        detail.push(crate::minutes(ms));
    }
    if let Some(b) = v.size.filter(|b| *b > 0) {
        detail.push(if b >= 1_000_000_000 { format!("{:.1} GB", b as f64 / 1e9) } else { format!("{} MB", (b / 1_000_000).max(1)) });
    }
    (name, detail.join(" · "))
}

/// "4K", "1080p", "720p": by the width first, as a wide film's height is cut.
fn resolution(streams: &[MediaStream]) -> Option<&'static str> {
    let s = streams.iter().find(|s| s.kind == "Video")?;
    let (w, h) = (s.width.unwrap_or(0), s.height.unwrap_or(0));
    [("4K", 3800, 2000), ("1440p", 2500, 1400), ("1080p", 1800, 1000), ("720p", 1200, 700)]
        .into_iter()
        .find(|(_, min_w, min_h)| w >= *min_w || h >= *min_h)
        .map(|(name, ..)| name)
        .or((w > 0 || h > 0).then_some("SD"))
}

/// "English" for "eng"; the code itself, upper case, when unknown.
pub(crate) fn language(code: &str) -> String {
    let name = match code.to_ascii_lowercase().as_str() {
        "eng" => "English",
        "fre" | "fra" => "French",
        "ger" | "deu" => "German",
        "spa" => "Spanish",
        "ita" => "Italian",
        "por" => "Portuguese",
        "jpn" => "Japanese",
        "kor" => "Korean",
        "chi" | "zho" => "Chinese",
        "rus" => "Russian",
        "dut" | "nld" => "Dutch",
        "swe" => "Swedish",
        "nor" => "Norwegian",
        "dan" => "Danish",
        "fin" => "Finnish",
        "pol" => "Polish",
        "tur" => "Turkish",
        "ara" => "Arabic",
        "hin" => "Hindi",
        "heb" => "Hebrew",
        "cze" | "ces" => "Czech",
        "gre" | "ell" => "Greek",
        "hun" => "Hungarian",
        "" | "und" => return String::new(),
        _ => return code.to_ascii_uppercase(),
    };
    name.into()
}

/// "English, French, +1".
fn languages(streams: &[MediaStream], kind: &str) -> String {
    let mut names: Vec<String> = Vec::new();
    for s in streams.iter().filter(|s| s.kind == kind) {
        let l = language(&s.language);
        if !l.is_empty() && !names.contains(&l) {
            names.push(l);
        }
    }
    let more = names.len().saturating_sub(LANGUAGES);
    names.truncate(LANGUAGES);
    if more > 0 {
        names.push(format!("+{more}"));
    }
    names.join(", ")
}

/// "Audio: English, French · Subtitles: English".
pub fn tracks(streams: &[MediaStream]) -> String {
    let mut v = Vec::new();
    for (label, kind) in [("Audio", "Audio"), ("Subtitles", "Subtitle")] {
        let l = languages(streams, kind);
        if !l.is_empty() {
            v.push(format!("{label}: {l}"));
        }
    }
    v.join(" · ")
}

/// The cast and crew as cards: actors first, in the server's order, then
/// directors, then writers; a person once (their first credit), at most
/// `CAST`. An actor's card says their role, the others' their job.
pub fn cast(people: &[Person]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for kind in [&["Actor", "GuestStar"][..], &["Director"], &["Writer"]] {
        for p in people.iter().filter(|p| kind.contains(&p.kind.as_str()) && !p.name.is_empty() && crate::api::is_id(&p.id)) {
            if out.len() < CAST && !out.iter().any(|i| i.id == p.id) {
                let role = if p.kind == "Actor" || p.kind == "GuestStar" { p.role.as_str() } else { p.kind.as_str() };
                out.push(Item::person(p, role));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(width: u32, range_type: &str) -> MediaStream {
        MediaStream { kind: "Video".into(), is_default: true, width: Some(width), video_range_type: range_type.into(), ..Default::default() }
    }

    fn audio(language: &str, channels: u32, spatial: &str) -> MediaStream {
        MediaStream { kind: "Audio".into(), language: language.into(), channels: Some(channels), audio_spatial_format: spatial.into(), ..Default::default() }
    }

    fn person(id: &str, kind: &str, role: &str) -> Person {
        Person { id: id.into(), name: format!("Name {id}"), kind: kind.into(), role: role.into(), primary_image_tag: None }
    }

    #[test]
    fn badges_say_what_the_file_is_like() {
        let streams = [video(3840, "DOVIWithHDR10"), audio("eng", 8, "DolbyAtmos")];
        assert_eq!(badges(&streams), ["4K", "Dolby Vision", "HDR10", "7.1", "Atmos"]);
        let plain = [video(1920, "SDR"), audio("eng", 6, "None")];
        assert_eq!(badges(&plain), ["5.1"]);
        assert!(badges(&[video(1280, ""), audio("eng", 2, "")]).is_empty());
    }

    #[test]
    fn a_version_says_how_it_differs() {
        let v = Version {
            name: "Director's Cut".into(),
            run_time_ticks: Some(90 * 60 * 10_000_000),
            size: Some(12_430_000_000),
            media_streams: vec![video(1920, "SDR"), audio("eng", 6, "")],
            ..Default::default()
        };
        let length = crate::minutes(90 * 60_000);
        assert_eq!(version_label(&v, 1), ("Director's Cut".into(), format!("1080p · 5.1 · {length} · 12.4 GB")));
        let v = Version { name: "1080p".into(), run_time_ticks: None, size: Some(700_000_000), ..v };
        assert_eq!(version_label(&v, 1).1, "5.1 · 700 MB", "its name says 1080p already");
        assert_eq!(version_label(&Version::default(), 2), ("Version 2".into(), String::new()));
    }

    #[test]
    fn languages_are_named_once_and_capped() {
        let mut streams: Vec<MediaStream> = ["eng", "fre", "eng", "xyz", "jpn", "ger"].iter().map(|l| audio(l, 2, "")).collect();
        streams.push(MediaStream { kind: "Subtitle".into(), language: "eng".into(), ..Default::default() });
        assert_eq!(tracks(&streams), "Audio: English, French, XYZ, +2 · Subtitles: English");
        assert_eq!(tracks(&[audio("und", 2, "")]), "");
    }

    #[test]
    fn ratings_and_facts_leave_out_what_is_missing() {
        let d = Details { community_rating: Some(7.84), critic_rating: Some(87.0), genres: vec!["Drama".into(), "Sci-Fi".into()], ..Default::default() };
        assert_eq!(ratings(&d), ["★ 7.8", "87%"]);
        assert_eq!(facts(&d), "Drama, Sci-Fi");
        let d = Details { community_rating: Some(0.0), people: vec![person("a", "Director", "")], ..Default::default() };
        assert!(ratings(&d).is_empty());
        assert_eq!(facts(&d), "Directed by Name a");
    }

    #[test]
    fn the_cast_has_actors_first_then_crew_each_once() {
        let people = [
            person("e", "Writer", ""),
            person("d", "Director", ""),
            person("a", "Actor", "Paul"),
            // Directs and acts: once, as an actor.
            person("d", "Actor", "A cameo"),
            person("b", "Actor", "Chani"),
            // Not an id: it would go into a URL.
            person("../x", "Actor", "Bad"),
            Person { name: String::new(), ..person("n", "Actor", "") },
        ];
        let c = cast(&people);
        let named: Vec<(&str, &str)> = c.iter().map(|i| (i.id.as_str(), i.role.as_str())).collect();
        assert_eq!(named, [("a", "Paul"), ("d", "A cameo"), ("b", "Chani"), ("e", "Writer")]);
        let many: Vec<Person> = (0..30).map(|n| person(&format!("{n:02}"), "Actor", "")).collect();
        assert_eq!(cast(&many).len(), CAST);
    }
}
