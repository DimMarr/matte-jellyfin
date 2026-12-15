//! What this box plays as it is, from what the server says of a file.
//!
//! The SDK doesn't say which codecs the box decodes, so the table is here,
//! in one place: edit it as the box learns more. A file with a stream
//! outside it may still play (the server may transcode it, decision to
//! come), so the page only says "may not play".

use crate::api::MediaStream;

/// Containers (FFmpeg's names, as the server lists them) the player opens.
const CONTAINERS: &[&str] = &["matroska", "webm", "mov", "mp4", "m4v", "avi", "mpegts", "ts", "m2ts", "mpeg", "mpg", "flv", "ogg", "ogv", "asf", "wmv", "3gp"];

/// Video codecs decoded, by GPU or in software.
const VIDEO: &[&str] = &["h264", "hevc", "mpeg2video", "mpeg4", "mpeg1video", "vp8", "vp9", "av1", "vc1", "wmv3", "msmpeg4v3", "mjpeg"];

/// Audio codecs decoded. DTS is the core only: see `lossless_dts`.
const AUDIO: &[&str] = &[
    "aac",
    "mp3",
    "mp2",
    "ac3",
    "eac3",
    "flac",
    "opus",
    "vorbis",
    "alac",
    "dts",
    "wmav2",
    "wmapro",
    "wmav1",
    "pcm_s16le",
    "pcm_s24le",
    "pcm_s32le",
    "pcm_s16be",
    "pcm_s24be",
    "pcm_u8",
    "pcm_bluray",
    "pcm_dvd",
];

/// What a viewer would call a codec in a sentence.
fn name(s: &MediaStream) -> String {
    match s.codec.to_ascii_lowercase().as_str() {
        "truehd" => "TrueHD".into(),
        "hevc" => "HEVC".into(),
        "h264" => "H.264".into(),
        "mpeg2video" => "MPEG-2".into(),
        _ => s.format(),
    }
}

/// DTS-HD (Master Audio, High Resolution) and DTS:X carry a lossless or
/// extended part on top of the core; the box doesn't take them.
fn lossless_dts(s: &MediaStream) -> bool {
    let p = s.profile.to_ascii_uppercase();
    s.codec.eq_ignore_ascii_case("dts") && (p.contains("DTS-HD") || p.contains("DTS:X") || s.audio_spatial_format.eq_ignore_ascii_case("DTSX"))
}

/// Why the file may not play on this box, as "DTS-HD MA audio", else None.
/// Only what the player picks first is looked at: the default video and
/// the default (else the first) audio. `container` is the file's, as the
/// server lists it ("matroska,webm"), empty when unknown.
pub fn cannot_play(container: &str, streams: &[MediaStream]) -> Option<String> {
    let names: Vec<String> = container.split(',').map(|c| c.trim().to_ascii_lowercase()).filter(|c| !c.is_empty()).collect();
    if !names.is_empty() && !names.iter().any(|c| CONTAINERS.contains(&c.as_str())) {
        return Some(format!("{} file", names[0].to_ascii_uppercase()));
    }
    let first = |kind: &str| {
        let all: Vec<&MediaStream> = streams.iter().filter(|s| s.kind == kind).collect();
        all.iter().find(|s| s.is_default).or_else(|| all.first()).copied()
    };
    if let Some(v) = first("Video").filter(|v| !v.codec.is_empty() && !VIDEO.contains(&v.codec.to_ascii_lowercase().as_str())) {
        return Some(format!("{} video", name(v)));
    }
    if let Some(a) = first("Audio").filter(|a| !a.codec.is_empty() && (lossless_dts(a) || !AUDIO.contains(&a.codec.to_ascii_lowercase().as_str()))) {
        return Some(format!("{} audio", name(a)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(kind: &str, codec: &str, profile: &str, is_default: bool) -> MediaStream {
        MediaStream { kind: kind.into(), codec: codec.into(), profile: profile.into(), is_default, ..Default::default() }
    }

    #[test]
    fn a_file_with_dts_hd_audio_may_not_play() {
        let streams = [s("Video", "hevc", "Main 10", true), s("Audio", "dts", "DTS-HD MA", true)];
        assert_eq!(cannot_play("matroska,webm", &streams).as_deref(), Some("DTS-HD MA audio"));
        let streams = [s("Video", "h264", "High", true), s("Audio", "truehd", "", true)];
        assert_eq!(cannot_play("matroska,webm", &streams).as_deref(), Some("TrueHD audio"));
    }

    #[test]
    fn a_file_the_box_decodes_shows_nothing() {
        let streams = [s("Video", "hevc", "Main 10", true), s("Audio", "eac3", "", true), s("Audio", "dts", "DTS-HD MA", false)];
        // The other audio track isn't the one played.
        assert_eq!(cannot_play("matroska,webm", &streams), None);
        let core = [s("Video", "h264", "High", true), s("Audio", "dts", "DTS", true)];
        assert_eq!(cannot_play("mov,mp4,m4a,3gp,3g2,mj2", &core), None);
        // Nothing known: nothing said.
        assert_eq!(cannot_play("", &[]), None);
    }

    #[test]
    fn unknown_video_and_containers_are_named() {
        let streams = [s("Video", "prores", "", true), s("Audio", "aac", "LC", true)];
        assert_eq!(cannot_play("mov", &streams).as_deref(), Some("PRORES video"));
        assert_eq!(cannot_play("iso", &[]).as_deref(), Some("ISO file"));
    }
}
