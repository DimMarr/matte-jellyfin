//! Which audio track and subtitles a title starts with: the Jellyfin user's
//! own settings (their languages, when to show subtitles), unless the
//! viewer chose otherwise on the title's page. Pure: the streams are the
//! server's (`MediaStream`), the choice is by their `Index`, which is also
//! the stream's number in the file (FFmpeg's), what the player is told.

use crate::api::MediaStream;

/// When subtitles are shown without being asked, Jellyfin's "Subtitle mode".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// The file's own flags: a track marked default or forced; and the
    /// preferred language when the sound isn't in it.
    #[default]
    Default,
    /// Always, in the preferred language.
    Always,
    /// Only the parts in another language (forced tracks).
    OnlyForced,
    None,
    /// Subtitles in the preferred language, when the sound isn't in it.
    Smart,
}

impl Mode {
    /// From the server's word ("OnlyForced"); Default for any other.
    pub fn parse(s: &str) -> Mode {
        match s {
            "Always" => Mode::Always,
            "OnlyForced" => Mode::OnlyForced,
            "None" => Mode::None,
            "Smart" => Mode::Smart,
            _ => Mode::Default,
        }
    }
}

/// What the user set in Jellyfin (their profile's playback settings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// ISO 639-2 ("eng"), empty for none.
    pub audio_language: String,
    pub subtitle_language: String,
    pub mode: Mode,
    /// "Play default audio track regardless of language": the file's own
    /// default wins over the language.
    pub play_default_audio: bool,
}

impl Default for Prefs {
    /// Jellyfin's own defaults: no language, the file's flags.
    fn default() -> Self {
        Prefs { audio_language: String::new(), subtitle_language: String::new(), mode: Mode::Default, play_default_audio: true }
    }
}

/// Subtitles to start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sub {
    /// No opinion: the player's own pick.
    Auto,
    /// None at all, even a default one.
    Off,
    /// This stream (its index).
    Stream(i64),
}

/// What a title starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// The audio stream's index; None: the player's own pick.
    pub audio: Option<i64>,
    pub subtitle: Sub,
}

/// What the viewer chose for a title (for this session): over their settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Override {
    pub audio: Option<i64>,
    /// Some(None): no subtitles.
    pub subtitle: Option<Option<i64>>,
}

impl Override {
    pub fn is_empty(&self) -> bool {
        *self == Override::default()
    }
}

/// The audio tracks the player can pick from: those of the file itself.
pub fn audio_tracks(streams: &[MediaStream]) -> Vec<&MediaStream> {
    streams.iter().filter(|s| s.kind == "Audio" && !s.is_external).collect()
}

/// The subtitles to offer: of the file, and next to it when they are text
/// (a picture can't be fetched as a file).
pub fn subtitle_tracks(streams: &[MediaStream]) -> Vec<&MediaStream> {
    streams.iter().filter(|s| s.kind == "Subtitle" && (!s.is_external || s.is_text_subtitle_stream)).collect()
}

/// The ISO 639-2/T code ("fra") of a language, however it is written
/// ("fre", "fr", "FRA", "pt-BR"): so that Jellyfin's B and T codes meet.
fn canon(code: &str) -> String {
    let c = code.trim().to_ascii_lowercase();
    let c = c.split(['-', '_']).next().unwrap_or_default();
    let t = match c {
        "fre" | "fr" => "fra",
        "ger" | "de" => "deu",
        "dut" | "nl" => "nld",
        "chi" | "zh" => "zho",
        "cze" | "cs" => "ces",
        "gre" | "el" => "ell",
        "ice" | "is" => "isl",
        "mac" | "mk" => "mkd",
        "may" | "ms" => "msa",
        "per" | "fa" => "fas",
        "rum" | "ro" => "ron",
        "slo" | "sk" => "slk",
        "wel" | "cy" => "cym",
        "arm" | "hy" => "hye",
        "baq" | "eu" => "eus",
        "bur" | "my" => "mya",
        "geo" | "ka" => "kat",
        "alb" | "sq" => "sqi",
        "tib" | "bo" => "bod",
        "en" => "eng",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "ja" => "jpn",
        "ko" => "kor",
        "ru" => "rus",
        "sv" => "swe",
        "da" => "dan",
        "no" | "nb" | "nn" => "nor",
        "fi" => "fin",
        "pl" => "pol",
        "tr" => "tur",
        "ar" => "ara",
        "he" => "heb",
        "hi" => "hin",
        "hu" => "hun",
        other => other,
    };
    t.to_string()
}

/// Whether two codes are the same language; an unknown one is none.
pub fn same_language(a: &str, b: &str) -> bool {
    let (a, b) = (canon(a), canon(b));
    !a.is_empty() && a != "und" && a == b
}

/// The audio to start with, as Jellyfin picks it: the language first, but
/// the file's default before it when the user plays default tracks. The
/// index, and whether it is a choice: None when the file's own order is the
/// answer (the player's pick is the same).
fn pick_audio(audio: &[&MediaStream], prefs: &Prefs) -> Option<i64> {
    if prefs.play_default_audio && audio.iter().any(|s| s.is_default) {
        return None;
    }
    if prefs.audio_language.is_empty() {
        return None;
    }
    // In the language; the default of those, else the first.
    let matching: Vec<&&MediaStream> = audio.iter().filter(|s| same_language(&s.language, &prefs.audio_language)).collect();
    matching.iter().find(|s| s.is_default).or(matching.first()).map(|s| s.index)
}

/// Subtitles of the preferred language, the whole ones before the forced
/// ones, the default of them first.
fn in_language<'a>(subs: &[&'a MediaStream], language: &str) -> Option<&'a MediaStream> {
    let mut same: Vec<&MediaStream> = subs.iter().copied().filter(|s| same_language(&s.language, language)).collect();
    same.sort_by_key(|s| (s.is_forced, !s.is_default, s.index));
    same.first().copied()
}

/// What `streams` starts with, from the user's settings `prefs`, unless the
/// viewer chose (`over`: a choice that names no stream of the file is
/// ignored).
pub fn choose(streams: &[MediaStream], prefs: &Prefs, over: &Override) -> Choice {
    let audio = audio_tracks(streams);
    let subs = subtitle_tracks(streams);
    let by = |tracks: &[&MediaStream], i: i64| tracks.iter().any(|s| s.index == i);
    let audio_choice = over.audio.filter(|i| by(&audio, *i)).or_else(|| pick_audio(&audio, prefs));
    // The sound that will play, for the subtitles' sake: the choice, else
    // the file's default, else its first.
    let playing =
        audio_choice.and_then(|i| audio.iter().find(|s| s.index == i)).or_else(|| audio.iter().find(|s| s.is_default)).or_else(|| audio.first()).copied();
    let subtitle = match over.subtitle {
        Some(None) => Sub::Off,
        Some(Some(i)) if by(&subs, i) => Sub::Stream(i),
        _ => subtitles(&subs, playing, prefs),
    };
    Choice { audio: audio_choice, subtitle }
}

/// The subtitles by the user's mode and the language of the sound.
fn subtitles(subs: &[&MediaStream], playing: Option<&MediaStream>, prefs: &Prefs) -> Sub {
    let wanted = prefs.subtitle_language.as_str();
    let spoken = playing.map(|a| a.language.as_str()).unwrap_or_default();
    // The sound is in the language of the subtitles asked for: nothing to
    // read. Unknown: the sound may well be foreign.
    let understood = !wanted.is_empty() && same_language(spoken, wanted);
    let stream = |s: Option<&MediaStream>| s.map_or(Sub::Off, |s| Sub::Stream(s.index));
    match prefs.mode {
        Mode::None => Sub::Off,
        Mode::OnlyForced => {
            // Forced parts of the language of the sound.
            let forced: Vec<&MediaStream> = subs.iter().copied().filter(|s| s.is_forced && (spoken.is_empty() || same_language(&s.language, spoken))).collect();
            stream(forced.iter().find(|s| s.is_default).or(forced.first()).copied())
        }
        Mode::Always => {
            if wanted.is_empty() {
                // No language: the file's own default, else the first.
                stream(subs.iter().find(|s| s.is_default && !s.is_forced).or(subs.iter().find(|s| !s.is_forced)).copied())
            } else {
                stream(in_language(subs, wanted))
            }
        }
        Mode::Smart => {
            if wanted.is_empty() || spoken.is_empty() || spoken.eq_ignore_ascii_case("und") {
                Sub::Auto
            } else if understood {
                Sub::Off
            } else {
                stream(in_language(subs, wanted))
            }
        }
        Mode::Default => {
            // What the file flags, in the language when there are several;
            // else the language, when the sound is foreign to it.
            // (A forced track is of the sound's own language.)
            let mut flagged: Vec<&MediaStream> =
                subs.iter().copied().filter(|s| s.is_default || (s.is_forced && (spoken.is_empty() || same_language(&s.language, spoken)))).collect();
            flagged.sort_by_key(|s| (!same_language(&s.language, wanted), s.is_forced, s.index));
            if let Some(s) = flagged.first() {
                return Sub::Stream(s.index);
            }
            if !wanted.is_empty() && !understood && !spoken.is_empty() {
                if let Some(s) = in_language(subs, wanted) {
                    return Sub::Stream(s.index);
                }
            }
            Sub::Auto
        }
    }
}

/// The sound that plays with `choice`: the one chosen, else the file's
/// default, else its first.
pub fn audio_in_use(streams: &[MediaStream], choice: Choice) -> Option<&MediaStream> {
    let audio = audio_tracks(streams);
    choice.audio.and_then(|i| audio.iter().find(|s| s.index == i)).or_else(|| audio.iter().find(|s| s.is_default)).or_else(|| audio.first()).copied()
}

/// What `choice` starts with, in words: ("English", "French"); "Off" for no
/// subtitles, "Automatic" for the player's pick.
pub fn summary(streams: &[MediaStream], choice: Choice) -> (String, String) {
    let n = |kind: &str, index: i64| {
        streams
            .iter()
            .filter(|s| s.kind == kind && (kind == "Audio" || !s.is_external || s.is_text_subtitle_stream))
            .position(|s| s.index == index)
            .map_or(1, |p| p + 1)
    };
    let audio =
        audio_in_use(streams, choice).map(|s| audio_label(s, n("Audio", s.index)).0.split(" · ").next().unwrap_or_default().to_string()).unwrap_or_default();
    let subtitle = match choice.subtitle {
        Sub::Off => "Off".to_string(),
        Sub::Auto => "Automatic".to_string(),
        Sub::Stream(i) => match streams.iter().find(|s| s.index == i) {
            Some(s) => subtitle_label(s, n("Subtitle", i)).0.split(" · ").next().unwrap_or_default().to_string(),
            None => "Automatic".to_string(),
        },
    };
    (audio, subtitle)
}

/// "5.1" for 6 channels.
fn channels(n: u32) -> String {
    match n {
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} ch"),
    }
}

/// "English", or "Track 2" when the file names no language.
fn language_name(s: &MediaStream, n: usize) -> String {
    match crate::title::language(&s.language) {
        l if l.is_empty() => format!("Track {n}"),
        l => l,
    }
}

/// An audio track's row: ("English", "DTS-HD MA · 5.1").
pub fn audio_label(s: &MediaStream, n: usize) -> (String, String) {
    let mut name = language_name(s, n);
    if !s.title.trim().is_empty() && !s.title.trim().eq_ignore_ascii_case(&name) {
        name = format!("{name} · {}", s.title.trim());
    }
    let detail: Vec<String> = [Some(s.format()).filter(|f| !f.is_empty()), s.channels.map(channels)].into_iter().flatten().collect();
    (name, detail.join(" · "))
}

/// A subtitle track's row: ("French", "SRT · Forced").
pub fn subtitle_label(s: &MediaStream, n: usize) -> (String, String) {
    let mut name = language_name(s, n);
    if !s.title.trim().is_empty() && !s.title.trim().eq_ignore_ascii_case(&name) {
        name = format!("{name} · {}", s.title.trim());
    }
    let codec = match s.codec.to_ascii_lowercase().as_str() {
        "subrip" | "srt" => "SRT".to_string(),
        "hdmv_pgs_subtitle" | "pgssub" => "PGS".to_string(),
        "dvd_subtitle" | "dvdsub" => "DVD".to_string(),
        _ => s.format(),
    };
    let detail: Vec<&str> =
        [Some(codec.as_str()).filter(|c| !c.is_empty()), s.is_forced.then_some("Forced"), s.is_external.then_some("File")].into_iter().flatten().collect();
    (name, detail.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(index: i64, language: &str, is_default: bool) -> MediaStream {
        MediaStream { kind: "Audio".into(), index, language: language.into(), is_default, codec: "ac3".into(), ..Default::default() }
    }

    fn sub(index: i64, language: &str, is_default: bool, is_forced: bool) -> MediaStream {
        MediaStream { kind: "Subtitle".into(), index, language: language.into(), is_default, is_forced, codec: "subrip".into(), ..Default::default() }
    }

    fn prefs(audio: &str, subs: &str, mode: Mode, default_audio: bool) -> Prefs {
        Prefs { audio_language: audio.into(), subtitle_language: subs.into(), mode, play_default_audio: default_audio }
    }

    /// A multi-language MKV: video, French sound (the default), English
    /// sound, English and French subtitles.
    fn film() -> Vec<MediaStream> {
        vec![
            MediaStream { kind: "Video".into(), index: 0, is_default: true, ..Default::default() },
            audio(1, "fre", true),
            audio(2, "eng", false),
            sub(3, "eng", false, false),
            sub(4, "fre", false, false),
        ]
    }

    /// The same, with forced French subtitles too.
    fn film_forced() -> Vec<MediaStream> {
        let mut f = film();
        f.push(sub(5, "fre", false, true));
        f
    }

    #[test]
    fn english_sound_and_french_subtitles_as_set() {
        let none = Override::default();
        for mode in [Mode::Always, Mode::Default] {
            let c = choose(&film(), &prefs("eng", "fre", mode, false), &none);
            assert_eq!(c, Choice { audio: Some(2), subtitle: Sub::Stream(4) }, "{mode:?}");
        }
        // "Play default audio track regardless of language" keeps the file's.
        let c = choose(&film(), &prefs("eng", "fre", Mode::Always, true), &none);
        assert_eq!(c, Choice { audio: None, subtitle: Sub::Stream(4) });
    }

    #[test]
    fn no_settings_leave_it_to_the_player() {
        let c = choose(&film(), &Prefs::default(), &Override::default());
        assert_eq!(c, Choice { audio: None, subtitle: Sub::Auto });
        assert_eq!(choose(&[], &prefs("eng", "fre", Mode::Always, false), &Override::default()), Choice { audio: None, subtitle: Sub::Off });
    }

    #[test]
    fn smart_shows_subtitles_only_for_a_foreign_sound() {
        let p = prefs("", "fre", Mode::Smart, false);
        // The default sound is French: understood, nothing to read.
        assert_eq!(choose(&film(), &p, &Override::default()).subtitle, Sub::Off);
        // English sound chosen: French subtitles.
        let c = choose(&film(), &p, &Override { audio: Some(2), subtitle: None });
        assert_eq!(c, Choice { audio: Some(2), subtitle: Sub::Stream(4) });
        // Sound of unknown language: no opinion.
        let unknown = [audio(1, "und", true), sub(2, "fre", false, false)];
        assert_eq!(choose(&unknown, &p, &Override::default()).subtitle, Sub::Auto);
    }

    #[test]
    fn only_forced_and_none() {
        let p = prefs("", "fre", Mode::OnlyForced, false);
        // French sound by default: its forced subtitles.
        assert_eq!(choose(&film_forced(), &p, &Override::default()).subtitle, Sub::Stream(5));
        // English sound: no forced English track.
        assert_eq!(choose(&film_forced(), &p, &Override { audio: Some(2), subtitle: None }).subtitle, Sub::Off);
        assert_eq!(choose(&film(), &prefs("eng", "fre", Mode::None, false), &Override::default()).subtitle, Sub::Off);
    }

    #[test]
    fn default_mode_follows_the_files_flags_first() {
        let mut streams = film();
        streams[3].is_default = true;
        let c = choose(&streams, &prefs("", "fre", Mode::Default, false), &Override::default());
        assert_eq!(c.subtitle, Sub::Stream(3), "the one the file marks");
        // Several flagged: the language wins, the whole before the forced.
        streams[4].is_default = true;
        assert_eq!(choose(&streams, &prefs("", "fre", Mode::Default, false), &Override::default()).subtitle, Sub::Stream(4));
    }

    #[test]
    fn languages_match_across_iso_codes() {
        for (a, b) in [("fre", "fra"), ("ger", "deu"), ("dut", "nld"), ("chi", "zho"), ("fr", "fre"), ("pt-BR", "por"), ("ENG", "en")] {
            assert!(same_language(a, b), "{a} {b}");
        }
        assert!(!same_language("eng", "fre") && !same_language("", "") && !same_language("und", "und"));
        // A French-subtitle user whose file says "fra".
        let streams = [audio(1, "eng", true), sub(2, "fra", false, false)];
        assert_eq!(choose(&streams, &prefs("", "fre", Mode::Always, true), &Override::default()).subtitle, Sub::Stream(2));
    }

    #[test]
    fn the_viewers_choice_is_over_the_settings() {
        let p = prefs("eng", "fre", Mode::Always, false);
        let o = Override { audio: Some(1), subtitle: Some(None) };
        assert_eq!(choose(&film(), &p, &o), Choice { audio: Some(1), subtitle: Sub::Off });
        let o = Override { audio: None, subtitle: Some(Some(3)) };
        assert_eq!(choose(&film(), &p, &o), Choice { audio: Some(2), subtitle: Sub::Stream(3) });
        // A stream the file doesn't have, a video's: the settings.
        let o = Override { audio: Some(9), subtitle: Some(Some(0)) };
        assert_eq!(choose(&film(), &p, &o), Choice { audio: Some(2), subtitle: Sub::Stream(4) });
    }

    #[test]
    fn a_subtitle_file_next_to_the_video_is_offered_when_it_is_text() {
        let mut file = sub(7, "eng", false, false);
        file.is_external = true;
        let mut picture = sub(8, "eng", false, false);
        picture.is_external = true;
        picture.is_text_subtitle_stream = false;
        file.is_text_subtitle_stream = true;
        let all = [audio(1, "eng", true), file, picture];
        let offered: Vec<i64> = subtitle_tracks(&all).iter().map(|s| s.index).collect();
        assert_eq!(offered, [7]);
        let mut ext = audio(4, "fre", false);
        ext.is_external = true;
        assert!(audio_tracks(&[ext]).is_empty(), "a sound in another file isn't the player's to pick");
    }

    #[test]
    fn settings_are_read_by_their_names() {
        assert_eq!(Mode::parse("OnlyForced"), Mode::OnlyForced);
        assert_eq!(Mode::parse("Smart"), Mode::Smart);
        assert_eq!(Mode::parse("Default"), Mode::Default);
        assert_eq!(Mode::parse("whatever"), Mode::Default);
    }

    #[test]
    fn the_summary_names_the_sound_and_the_subtitles() {
        let c = choose(&film(), &prefs("eng", "fre", Mode::Always, false), &Override::default());
        assert_eq!(summary(&film(), c), ("English".to_string(), "French".to_string()));
        let c = choose(&film(), &Prefs::default(), &Override::default());
        assert_eq!(summary(&film(), c), ("French".to_string(), "Automatic".to_string()), "the file's default sound");
        let c = choose(&film(), &Prefs::default(), &Override { audio: None, subtitle: Some(None) });
        assert_eq!(summary(&film(), c).1, "Off");
    }

    #[test]
    fn rows_say_what_a_track_is() {
        let mut a = audio(1, "eng", true);
        a.codec = "dts".into();
        a.profile = "DTS-HD MA".into();
        a.channels = Some(8);
        assert_eq!(audio_label(&a, 1), ("English".into(), "DTS-HD MA · 7.1".into()));
        let mut s = sub(2, "fre", false, true);
        s.title = "Forced".into();
        assert_eq!(subtitle_label(&s, 1), ("French · Forced".into(), "SRT · Forced".into()));
        assert_eq!(audio_label(&audio(3, "", false), 2).0, "Track 2");
    }
}
