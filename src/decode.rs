//! What this box plays as it is, from what the server says of a file.
//!
//! The SDK doesn't say which codecs the box decodes, so the table is here,
//! in one place: edit it as the box learns more. The same table is what the
//! server is told (`device_profile`) to choose between sending the file as
//! it is and converting it: a file with a stream outside it is played
//! converted by the server, so the page says so.

use crate::api::MediaStream;

/// Containers (FFmpeg's names, as the server lists them) the player opens.
const CONTAINERS: &[&str] =
    &["matroska", "mkv", "webm", "mov", "mp4", "m4v", "avi", "mpegts", "ts", "m2ts", "mpeg", "mpg", "flv", "ogg", "ogv", "asf", "wmv", "3gp"];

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

/// Picture the server is allowed to send, in bits a second: a TV box on a
/// home network, so as much as the file has.
const MAX_BITRATE: u64 = 200_000_000;

/// What the box is, for Jellyfin's `PlaybackInfo` (a "device profile"):
/// built from the tables above, so that the server and the page agree on
/// what plays as it is. When it doesn't, the server converts to one
/// Matroska stream, and
/// copies the video when the box takes it: only the sound is converted when
/// only the sound is the problem.
pub fn device_profile() -> serde_json::Value {
    let join = |l: &[&str]| l.join(",");
    // The lossless parts of DTS aren't taken (`lossless_dts`).
    let not_dts_hd: Vec<serde_json::Value> = ["DTS-HD MA", "DTS-HD HRA", "DTS-HD MA + DTS:X", "DTS:X"]
        .iter()
        .map(|p| serde_json::json!({"Condition": "NotEquals", "Property": "AudioProfile", "Value": p, "IsRequired": false}))
        .collect();
    let sub = |format: &str, method: &str| serde_json::json!({"Format": format, "Method": method});
    serde_json::json!({
        "Name": "Matte",
        "MaxStreamingBitrate": MAX_BITRATE,
        "MaxStaticBitrate": MAX_BITRATE,
        "MusicStreamingTranscodingBitrate": 192_000,
        "DirectPlayProfiles": [
            {"Type": "Video", "Container": join(CONTAINERS), "VideoCodec": join(VIDEO), "AudioCodec": join(AUDIO)},
        ],
        "TranscodingProfiles": [
            {
                "Type": "Video",
                // One Matroska stream over HTTP, read as a file is: the
                // player doesn't open HLS playlists (Matte's decision 0052,
                // "Not yet").
                "Container": "mkv",
                "Protocol": "http",
                "Context": "Streaming",
                "VideoCodec": "h264,hevc",
                "AudioCodec": "aac,ac3,eac3",
                "MaxAudioChannels": "6",
            },
        ],
        "CodecProfiles": [
            {"Type": "VideoAudio", "Codec": "dts", "Conditions": not_dts_hd},
        ],
        // Text and picture subtitles inside the file are the player's;
        // text ones may also come as a file (VTT) of their own.
        "SubtitleProfiles": [
            sub("srt", "Embed"), sub("subrip", "Embed"), sub("ass", "Embed"), sub("ssa", "Embed"), sub("vtt", "Embed"), sub("webvtt", "Embed"),
            sub("pgssub", "Embed"), sub("dvdsub", "Embed"), sub("dvbsub", "Embed"),
            sub("vtt", "External"), sub("srt", "External"), sub("subrip", "External"), sub("ass", "External"), sub("ssa", "External"),
        ],
    })
}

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

/// What the page says under Play of a file the box can't play as it is
/// (`cannot_play`'s reason): the server converts it, the sound alone when
/// that is what the box can't take.
pub fn conversion(reason: &str) -> String {
    if reason.ends_with(" audio") {
        format!("Plays with the sound converted by the server ({reason})")
    } else {
        format!("Plays converted by the server ({reason})")
    }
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
    fn the_device_profile_is_made_of_the_tables() {
        let p = device_profile();
        let direct = &p["DirectPlayProfiles"][0];
        let has = |key: &str, name: &str| direct[key].as_str().unwrap().split(',').any(|c| c == name);
        assert!(has("Container", "mkv") && has("Container", "matroska") && has("VideoCodec", "hevc") && has("AudioCodec", "eac3"));
        assert!(!has("AudioCodec", "truehd") && !has("VideoCodec", "prores"), "what the box can't decode isn't offered");
        // One Matroska stream, with the video copied when it can be: h264
        // and hevc are taken.
        let t = &p["TranscodingProfiles"][0];
        assert_eq!((&t["Container"], &t["Protocol"], &t["Type"]), (&"mkv".into(), &"http".into(), &"Video".into()));
        assert_eq!((&t["VideoCodec"], &t["AudioCodec"]), (&"h264,hevc".into(), &"aac,ac3,eac3".into()));
        // DTS-HD is refused: its core alone plays.
        let dts = &p["CodecProfiles"][0];
        assert_eq!((&dts["Type"], &dts["Codec"]), (&"VideoAudio".into(), &"dts".into()));
        assert!(dts["Conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["Property"] == "AudioProfile" && c["Value"] == "DTS-HD MA" && c["Condition"] == "NotEquals"));
        assert!(p["MaxStreamingBitrate"].as_u64().unwrap() >= 100_000_000);
    }

    #[test]
    fn the_page_says_what_the_server_converts() {
        assert_eq!(conversion("DTS-HD MA audio"), "Plays with the sound converted by the server (DTS-HD MA audio)");
        assert_eq!(conversion("PRORES video"), "Plays converted by the server (PRORES video)");
    }

    #[test]
    fn unknown_video_and_containers_are_named() {
        let streams = [s("Video", "prores", "", true), s("Audio", "aac", "LC", true)];
        assert_eq!(cannot_play("mov", &streams).as_deref(), Some("PRORES video"));
        assert_eq!(cannot_play("iso", &[]).as_deref(), Some("ISO file"));
    }
}
