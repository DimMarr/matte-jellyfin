//! The part of Jellyfin's HTTP API the app uses (server 10.9 and later).
//!
//! Everything the server sends is checked or limited here: sizes, ids (they
//! go into URLs), missing fields. Calls block: the app makes them on
//! worker threads.

use crate::filter::{Filter, Genre};
use matte_http::{Client, Error, Headers};
use serde::{Deserialize, Serialize};

/// Jellyfin counts time in 100 ns ticks.
const TICKS_PER_MS: u64 = 10_000;
/// The largest answer taken: a page of items is far below it.
const MAX_JSON: u64 = 8 << 20;
const MAX_IMAGE: u64 = 8 << 20;

/// A picture's version in its URL: its tag, made safe.
fn tag_param(tag: Option<&str>) -> String {
    match tag {
        Some(t) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric()) => format!("&tag={t}"),
        _ => String::new(),
    }
}
/// The pictures named with each title. Thumb isn't used, but without it
/// Jellyfin (10.11) leaves out the show's backdrop of an episode
/// (`ParentBackdropItemId`): Home's episodes would have none.
const IMAGES: &str = "Primary,Backdrop,Thumb";
/// Items asked for at a time.
pub const PAGE: usize = 100;
/// Seasons of a show, episodes of a season: one request, at most this many.
const MAX_CHILDREN: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Server {
    /// The server's own id; empty in sessions saved before it was kept.
    #[serde(default)]
    pub id: String,
    pub url: String,
    pub name: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub name: String,
    pub token: String,
    /// The version of the user's picture, if they have one.
    #[serde(default)]
    pub image_tag: Option<String>,
}

/// The token is never printed.
impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "User({})", self.name)
    }
}

/// A user the server offers on its sign-in screen.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PublicUser {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub primary_image_tag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum Kind {
    Movie,
    Series,
    Season,
    Episode,
    /// Someone of a title's cast or crew: its id names their pictures and,
    /// as `personIds`, their titles.
    Person,
    /// A collection of films.
    BoxSet,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    /// How the server sorts it by name ("shawshank redemption").
    #[serde(deserialize_with = "or_default")]
    pub sort_name: String,
    #[serde(rename = "Type")]
    pub kind: Kind,
    #[serde(deserialize_with = "or_default")]
    pub overview: String,
    pub production_year: Option<u32>,
    /// When it first aired or came out (ISO 8601; `fields=PremiereDate`).
    pub premiere_date: Option<String>,
    pub official_rating: Option<String>,
    pub run_time_ticks: Option<u64>,
    /// Season or episode number.
    pub index_number: Option<u32>,
    pub parent_index_number: Option<u32>,
    #[serde(deserialize_with = "or_default")]
    pub series_name: String,
    /// The show an episode or a season is of.
    #[serde(deserialize_with = "or_default")]
    pub series_id: String,
    /// A library's: "movies", "tvshows", "boxsets", "music"...
    #[serde(deserialize_with = "or_default")]
    pub collection_type: String,
    /// The season an episode is of.
    #[serde(deserialize_with = "or_default")]
    pub season_id: String,
    /// Asked for only where shown (`fields=Genres`).
    #[serde(deserialize_with = "or_default")]
    pub genres: Vec<String>,
    /// A person's: what they did in the title ("Mark S."), as a card says.
    /// Never sent by the server: made from a `Person`.
    #[serde(skip)]
    pub role: String,
    /// A show's seasons (`fields=ChildCount`).
    pub child_count: Option<u32>,
    #[serde(deserialize_with = "or_default")]
    image_tags: ImageTags,
    /// Its full-screen pictures, if it has any.
    #[serde(deserialize_with = "or_default")]
    backdrop_image_tags: Vec<String>,
    /// Where an episode's or a season's backdrop comes from: its show.
    #[serde(deserialize_with = "or_default")]
    parent_backdrop_item_id: String,
    #[serde(deserialize_with = "or_default")]
    parent_backdrop_image_tags: Vec<String>,
    /// An episode's show's poster, if it has one.
    series_primary_image_tag: Option<String>,
    #[serde(deserialize_with = "or_default")]
    user_data: UserData,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct ImageTags {
    primary: Option<String>,
    /// The title as a picture, transparent around it.
    logo: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct UserData {
    playback_position_ticks: u64,
    played: bool,
    unplayed_item_count: Option<u32>,
    /// A show's or season's: how much of it was seen.
    played_percentage: Option<f64>,
    is_favorite: bool,
    /// When it was last played (ISO 8601, UTC).
    last_played_date: Option<String>,
}

/// What the player's About and Chapters show of an item, beyond what
/// lists carry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Details {
    #[serde(deserialize_with = "or_default")]
    pub genres: Vec<String>,
    /// Out of 10.
    pub community_rating: Option<f32>,
    /// Out of 100 (the critics' score).
    pub critic_rating: Option<f32>,
    #[serde(deserialize_with = "or_default")]
    pub people: Vec<Person>,
    #[serde(deserialize_with = "or_default")]
    pub chapters: Vec<ChapterInfo>,
    /// The file's video, audio and subtitle streams.
    #[serde(deserialize_with = "or_default")]
    pub media_streams: Vec<MediaStream>,
    /// Its files: more than one when the title has several versions.
    #[serde(deserialize_with = "or_default")]
    pub media_sources: Vec<Version>,
}

impl Details {
    /// The versions to choose from, in the server's order: those with a
    /// file, and an id that can go into a URL.
    pub fn versions(&self) -> Vec<&Version> {
        self.media_sources.iter().filter(|v| is_id(&v.id) && v.kind != "Placeholder").collect()
    }

    /// The version `chosen`, else the first: Jellyfin's default. None when
    /// the server names none: the item is its own only file.
    pub fn version(&self, chosen: Option<&str>) -> Option<&Version> {
        let all = self.versions();
        all.iter().find(|v| Some(v.id.as_str()) == chosen).or(all.first()).copied()
    }

    /// The streams of the version `chosen` (or the default one).
    pub fn streams(&self, chosen: Option<&str>) -> &[MediaStream] {
        self.version(chosen).map(|v| v.media_streams.as_slice()).filter(|s| !s.is_empty()).unwrap_or(&self.media_streams)
    }
}

/// One file of a title (Jellyfin's media source): "2160p", "Director's Cut".
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Version {
    /// The id of the version's own item.
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    /// What follows the title in the file's name, or the whole name.
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    /// "Default", "Grouping", or "Placeholder" when there is no file.
    #[serde(rename = "Type", deserialize_with = "or_default")]
    pub kind: String,
    pub run_time_ticks: Option<u64>,
    /// In bytes.
    pub size: Option<u64>,
    #[serde(deserialize_with = "or_default")]
    pub media_streams: Vec<MediaStream>,
}

/// One stream of an item's file, as the server describes it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaStream {
    /// "Video", "Audio", "Subtitle"...
    #[serde(rename = "Type", deserialize_with = "or_default")]
    pub kind: String,
    /// FFmpeg's name: "hevc", "dts", "subrip".
    #[serde(deserialize_with = "or_default")]
    pub codec: String,
    /// A finer name when there is one: "DTS-HD MA", "Main 10", "LC".
    #[serde(deserialize_with = "or_default")]
    pub profile: String,
    /// The one the player picks first among its kind.
    pub is_default: bool,
    /// Its number in the item's streams: a subtitle file's URL names it.
    pub index: i64,
    /// A file next to the video (subtitles), not in it.
    pub is_external: bool,
    /// Text a player can draw (SRT, ASS, WebVTT), not pictures (PGS).
    pub is_text_subtitle_stream: bool,
    /// Only the foreign-language parts.
    pub is_forced: bool,
    /// ISO 639-2 ("eng", "fre").
    #[serde(deserialize_with = "or_default")]
    pub language: String,
    /// Given by whoever made it ("SDH").
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    /// A picture's size in pixels.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Audio channels: 2, 6 (5.1), 8 (7.1).
    pub channels: Option<u32>,
    /// "SDR" or "HDR".
    #[serde(deserialize_with = "or_default")]
    pub video_range: String,
    /// "SDR", "HDR10", "HLG", "DOVI", "DOVIWithHDR10"...
    #[serde(deserialize_with = "or_default")]
    pub video_range_type: String,
    /// "None", "DolbyAtmos", "DTSX".
    #[serde(deserialize_with = "or_default")]
    pub audio_spatial_format: String,
}

impl MediaStream {
    /// What a viewer would call its format: "DTS-HD MA", "TRUEHD", "AAC".
    /// The profile only when it names the codec too ("DTS-HD MA" for dts,
    /// never "LC" for aac or "Main 10" for hevc).
    pub fn format(&self) -> String {
        let codec = self.codec.trim().to_ascii_uppercase();
        let profile = self.profile.trim();
        if !codec.is_empty() && profile.to_ascii_uppercase().contains(&codec) {
            profile.to_string()
        } else {
            codec
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Person {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    /// The character an actor plays.
    #[serde(deserialize_with = "or_default")]
    pub role: String,
    /// The version of their picture, if they have one.
    pub primary_image_tag: Option<String>,
    /// "Director", "Actor", "Writer"...
    #[serde(rename = "Type", deserialize_with = "or_default")]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ChapterInfo {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    pub start_position_ticks: u64,
}

impl ChapterInfo {
    pub fn start_ms(&self) -> u64 {
        self.start_position_ticks / TICKS_PER_MS
    }
}

/// "2024-03-12T00:00:00.0000000Z" as "12 Mar 2024"; None if it isn't a date.
pub fn short_date(iso: &str) -> Option<String> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let date = iso.get(..10)?;
    let mut p = date.split('-');
    let (y, m, d) = (p.next()?.parse::<u32>().ok()?, p.next()?.parse::<usize>().ok()?, p.next()?.parse::<u32>().ok()?);
    // Jellyfin sends year 1 for "no date".
    if y < 1900 || !(1..=31).contains(&d) || !(1..=12).contains(&m) {
        return None;
    }
    Some(format!("{d} {} {y}", MONTHS[m - 1]))
}

/// `null` reads as the default: Jellyfin sends both null and nothing.
fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

impl Item {
    /// A person as a card: their picture is `/Items/{id}/Images/Primary`
    /// like any item's. `role` is what a card says under the name.
    pub fn person(p: &Person, role: &str) -> Item {
        Item {
            id: p.id.clone(),
            name: p.name.clone(),
            kind: Kind::Person,
            role: role.to_string(),
            image_tags: ImageTags { primary: p.primary_image_tag.clone().filter(|t| !t.is_empty()), logo: None },
            ..Default::default()
        }
    }

    pub fn has_poster(&self) -> bool {
        self.image_tags.primary.is_some()
    }

    pub fn has_backdrop(&self) -> bool {
        !self.backdrop_image_tags.is_empty()
    }

    /// The item whose backdrop stands for this one's: its own, else its
    /// show's.
    pub fn backdrop_id(&self) -> Option<&str> {
        if self.has_backdrop() {
            Some(&self.id)
        } else if !self.parent_backdrop_image_tags.is_empty() && !self.parent_backdrop_item_id.is_empty() {
            Some(&self.parent_backdrop_item_id)
        } else {
            None
        }
    }

    pub fn has_logo(&self) -> bool {
        self.image_tags.logo.is_some()
    }

    /// The version of its poster, if it has one.
    pub fn poster_tag(&self) -> Option<&str> {
        self.image_tags.primary.as_deref()
    }

    /// The version of the backdrop `backdrop_id` names.
    pub fn backdrop_tag(&self) -> Option<&str> {
        if self.has_backdrop() { self.backdrop_image_tags.first() } else { self.parent_backdrop_image_tags.first() }.map(String::as_str)
    }

    pub fn logo_tag(&self) -> Option<&str> {
        self.image_tags.logo.as_deref()
    }

    /// What stands for it as a poster: an episode's is its show's (its own
    /// picture is a 16:9 still).
    pub fn poster_item(&self) -> Item {
        if self.kind != Kind::Episode || self.series_id.is_empty() {
            return self.clone();
        }
        let mut show = self.clone();
        show.id = self.series_id.clone();
        show.image_tags.primary = self.series_primary_image_tag.clone();
        show
    }

    pub fn played(&self) -> bool {
        self.user_data.played
    }

    /// Seen, at least in part: a film or episode started, a show or season
    /// with an episode seen.
    pub fn started(&self) -> bool {
        self.played() || self.resume_ms() > 0 || self.user_data.played_percentage.is_some_and(|p| p > 0.0)
    }

    pub fn favorite(&self) -> bool {
        self.user_data.is_favorite
    }

    pub fn set_favorite(&mut self, on: bool) {
        self.user_data.is_favorite = on;
    }

    /// When it was last played, in seconds since 1970.
    pub fn last_played_s(&self) -> Option<u64> {
        self.user_data.last_played_date.as_deref().and_then(crate::unsent::parse_date)
    }

    /// Episodes not seen yet (series and seasons).
    pub fn unplayed(&self) -> Option<u32> {
        self.user_data.unplayed_item_count
    }

    /// Its premiere as people write it: "12 Mar 2024".
    pub fn air_date(&self) -> Option<String> {
        self.premiere_date.as_deref().and_then(short_date)
    }

    pub fn runtime_ms(&self) -> Option<u64> {
        self.run_time_ticks.map(|t| t / TICKS_PER_MS).filter(|t| *t > 0)
    }

    /// Where it was left, 0 from the start.
    pub fn resume_ms(&self) -> u64 {
        self.user_data.playback_position_ticks / TICKS_PER_MS
    }

    /// How much of it was seen, if it was left in the middle.
    pub fn progress(&self) -> f32 {
        match self.runtime_ms() {
            Some(t) => (self.resume_ms() as f32 / t as f32).clamp(0.0, 1.0),
            None => 0.0,
        }
    }
}

/// One of the server's libraries, as a section of the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub id: String,
    pub name: String,
    pub kind: ViewKind,
}

impl View {
    /// Home: the first section, not one of the server's libraries.
    pub fn home() -> Self {
        View { id: "home".into(), name: "Home".into(), kind: ViewKind::Home }
    }
}

/// What a library holds, as far as the app goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewKind {
    /// Not a library: Home, before them.
    Home,
    Films,
    Shows,
    Collections,
    /// Films and shows together.
    Mixed,
}

impl ViewKind {
    /// None: a library the app can't show yet (music, photos, live TV,
    /// books...).
    pub fn of(collection_type: &str) -> Option<Self> {
        match collection_type {
            "movies" => Some(Self::Films),
            "tvshows" => Some(Self::Shows),
            "boxsets" => Some(Self::Collections),
            "" | "mixed" => Some(Self::Mixed),
            _ => None,
        }
    }

    /// The items of such a library that are listed in its grid.
    fn types(self) -> &'static str {
        match self {
            Self::Home => "Movie,Series",
            Self::Films => "Movie",
            Self::Shows => "Series",
            Self::Collections => "BoxSet",
            Self::Mixed => "Movie,Series",
        }
    }
}

/// One page of a list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Items {
    pub items: Vec<Item>,
    /// Items the server sent, before any was left out: where the next page
    /// starts.
    pub received: usize,
    pub total: usize,
}

/// What is being watched, for the server to remember.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    Started,
    Progress,
    Stopped,
}

/// A host of the home network, by its address or the kind of its name:
/// the only ones tried over plain HTTP without the user asking for it.
fn is_local(host: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let name = match host.rsplit_once(':') {
        Some((h, p)) if !host.ends_with(']') && p.parse::<u16>().is_ok() => h,
        _ => host,
    };
    let name = name.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if let Ok(a) = name.parse::<Ipv4Addr>() {
        return a.is_private() || a.is_loopback() || a.is_link_local();
    }
    if let Ok(a) = name.parse::<Ipv6Addr>() {
        let s = a.segments()[0];
        return a.is_loopback() || s & 0xfe00 == 0xfc00 || s & 0xffc0 == 0xfe80;
    }
    let last = name.rsplit('.').next().unwrap_or_default();
    // A number in the last place is an address in an odd notation.
    let number = last.is_empty() || last.starts_with("0x") || last.bytes().all(|b| b.is_ascii_digit());
    !number && (!name.contains('.') || name.ends_with(".home.arpa") || matches!(last, "local" | "lan" | "home" | "internal"))
}

/// The addresses to try for what the user typed. Encrypted first; plain
/// HTTP, how Jellyfin runs on most home networks, only for a host of the
/// home network: anywhere else someone on the way could block HTTPS to be
/// sent the password in the clear. There it takes a typed "http://".
pub fn candidates(typed: &str) -> Vec<String> {
    // As copied from a browser: "http://nas:8096/web/#/home".
    let t = typed.trim().split(['#', '?']).next().unwrap_or_default();
    let lower = t.to_ascii_lowercase();
    let scheme = ["http://", "https://"].into_iter().find(|s| lower.starts_with(s));
    let t = &t[scheme.map_or(0, str::len)..];
    if t.contains("://") || t.contains(|c: char| c.is_whitespace() || c.is_control() || c == '@') {
        return vec![];
    }
    let (host, path) = t.split_once('/').unwrap_or((t, ""));
    // Letter case says nothing in a host: one server is listed once.
    let host = host.to_ascii_lowercase();
    if host.is_empty() || (scheme.is_none() && path.is_empty() && host.ends_with(':')) {
        return vec![];
    }
    // "/web" is only dropped from the path: a host may have that name.
    let path = format!("/{path}");
    let path = path.trim_end_matches("index.html").trim_end_matches('/');
    let path = path.strip_suffix("/web").unwrap_or(path).trim_end_matches('/');
    if let Some(scheme) = scheme {
        return vec![format!("{scheme}{host}{path}")];
    }
    let host = host.as_str();
    let has_port = match host.rsplit_once(':') {
        Some((before, port)) => !before.ends_with(':') && port.parse::<u16>().is_ok(),
        None => false,
    };
    if !is_local(host) {
        vec![format!("https://{host}{path}")]
    } else if has_port {
        vec![format!("https://{host}{path}"), format!("http://{host}{path}")]
    } else {
        vec![format!("https://{host}{path}"), format!("http://{host}:8096{path}"), format!("http://{host}{path}")]
    }
}

/// The same local address with Jellyfin's usual port, if another was typed.
pub fn usual_port(typed: &str) -> Option<String> {
    let first = candidates(typed).into_iter().last()?;
    let (scheme, rest) = first.split_once("://")?;
    let host = rest.split('/').next()?;
    let typed_scheme = ["http://", "https://"].iter().any(|s| typed.trim().to_ascii_lowercase().starts_with(s));
    let (host, port) = match host.rsplit_once(':').filter(|_| !host.ends_with(']')) {
        Some(x) => x,
        // Without a scheme, the usual port was tried already.
        None if typed_scheme => (host, "0"),
        None => return None,
    };
    (port.parse::<u16>().is_ok_and(|p| p != 8096) && is_local(host))
        .then(|| if typed_scheme { format!("{scheme}://{host}:8096") } else { format!("{host}:8096") })
}

/// The episode that follows `id` in a show's list that starts with it
/// (`startItemId`): the one after it, if it is listed.
pub fn after(episodes: &[Item], id: &str) -> Option<Item> {
    let i = episodes.iter().position(|e| e.id == id)?;
    episodes.get(i + 1).filter(|e| e.kind == Kind::Episode).cloned()
}

/// The signed-in user, as `Api::account` has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub image_tag: Option<String>,
    /// An administrator, or allowed to change their own settings.
    pub may_change_picture: bool,
    /// Their audio and subtitle settings.
    pub tracks: crate::tracks::Prefs,
}

/// Where user `id`'s picture is sent or removed: Jellyfin 10.9's route,
/// then 10.8's.
fn picture_paths(id: &str) -> [String; 2] {
    [format!("/UserImage?userId={id}"), format!("/Users/{id}/Images/Primary")]
}

/// The newer route isn't there: the server is older.
fn older_route(e: &Error) -> bool {
    matches!(e, Error::Status(404 | 405))
}

/// `data` in base64 (RFC 4648, padded): how Jellyfin takes a picture.
pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The library grid's request: its titles from the `start`th, sorted and
/// filtered.
fn library_path(user: &str, view: &View, start: usize, limit: usize, sort: crate::sort::Sort, filter: &Filter) -> String {
    format!(
        "/Items?userId={user}&parentId={}&includeItemTypes={}&recursive=true&{}{}\
         &startIndex={start}&limit={limit}&enableImageTypes={IMAGES}&imageTypeLimit=1&collapseBoxSetItems=false&fields=Overview,SortName",
        view.id,
        view.kind.types(),
        sort.query(),
        filter.query()
    )
}

/// The request counting the titles before a letter of the rail, among
/// those that pass the filter.
fn letter_path(user: &str, view: &View, before: &str, filter: &Filter) -> String {
    format!(
        "/Items?userId={user}&parentId={}&includeItemTypes={}&recursive=true&collapseBoxSetItems=false&{before}{}&limit=0",
        view.id,
        view.kind.types(),
        filter.query()
    )
}

/// Titles asked for at a time when looking one up by its TMDB id: only
/// their ids come back, so a page is small.
const TMDB_PAGE: usize = 500;
/// Pages looked through at most: 50,000 titles.
const TMDB_PAGES: usize = 100;

/// The page from `start` of the titles of type `kind` with TMDB id `tmdb`
/// (or with any, on a server that ignores the id), their ids only.
fn tmdb_path(user: &str, kind: &str, tmdb: u64, start: usize) -> String {
    format!(
        "/Items?userId={user}&recursive=true&includeItemTypes={kind}&anyProviderIdEquals=Tmdb.{tmdb}&hasTmdbId=true&fields=ProviderIds\
         &enableImages=false&enableUserData=false&sortBy=SortName&sortOrder=Ascending&startIndex={start}&limit={TMDB_PAGE}"
    )
}

/// The id of item `i` if its TMDB id is `wanted`.
fn has_tmdb(i: &serde_json::Value, wanted: &str) -> Option<String> {
    let ids = i.get("ProviderIds")?.as_object()?;
    let found = ids.iter().any(|(k, v)| k.eq_ignore_ascii_case("tmdb") && v.as_str().map(str::trim) == Some(wanted));
    let id = i.get("Id")?.as_str()?;
    (found && is_id(id)).then(|| id.to_string())
}

pub(crate) fn is_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// A value in a URL's query, whatever the user typed.
fn encoded(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A value inside the quotes of the Authorization header.
fn quoted(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ',')).collect()
}

fn parse<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(body).map_err(|e| {
        log::warn!("jellyfin: can't read the answer: {e}");
        Error::Network("the server's answer makes no sense".into())
    })
}

/// A sign-in waiting for its code to be entered on another device. The
/// secret is as good as a password until then: no Debug.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuickConnect {
    pub code: String,
    secret: String,
}

/// Talks to one server, as one user once signed in.
#[derive(Clone)]
pub struct Api {
    http: Client,
    pub url: String,
    device_id: String,
    user: Option<User>,
}

impl Api {
    pub fn new(http: Client, url: &str, device_id: &str, user: Option<User>) -> Self {
        Self { http, url: url.trim_end_matches('/').into(), device_id: device_id.into(), user }
    }

    pub fn headers(&self) -> Headers {
        let mut v =
            format!("MediaBrowser Client=\"Matte\", Device=\"Matte\", DeviceId=\"{}\", Version=\"{}\"", quoted(&self.device_id), env!("CARGO_PKG_VERSION"));
        if let Some(u) = &self.user {
            v.push_str(&format!(", Token=\"{}\"", quoted(&u.token)));
        }
        vec![("Authorization".into(), v)]
    }

    fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, Error> {
        parse(&self.http.get(&format!("{}{path}", self.url), &self.headers(), MAX_JSON)?)
    }

    /// Same server, same sign-in.
    pub fn same_session(&self, other: &Api) -> bool {
        self.url == other.url && self.user == other.user
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> Result<Vec<u8>, Error> {
        self.http.post(&format!("{}{path}", self.url), &self.headers(), &body.to_string(), MAX_JSON)
    }

    pub fn user_id(&self) -> &str {
        self.user.as_ref().map(|u| u.id.as_str()).unwrap_or_default()
    }

    /// Whether a Jellyfin server answers there, and its name.
    pub fn server(&self) -> Result<Server, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Info {
            id: String,
            #[serde(default, deserialize_with = "or_default")]
            server_name: String,
        }
        const PATH: &str = "/System/Info/Public";
        let (body, located) = self.http.get_located(&format!("{}{PATH}", self.url), &self.headers(), MAX_JSON)?;
        let i: Info = parse(&body)?;
        // Redirected to HTTPS: used from now on, as a sign-in can't follow a
        // redirect and would send the password in the clear first.
        let url = match located.strip_suffix(PATH) {
            Some(u) if u.starts_with("https://") => u.to_string(),
            _ => self.url.clone(),
        };
        if !is_id(&i.id) {
            return Err(Error::Network("this isn't a Jellyfin server".into()));
        }
        let name = if i.server_name.is_empty() { "Jellyfin".into() } else { i.server_name };
        Ok(Server { id: i.id, url, name })
    }

    pub fn public_users(&self) -> Result<Vec<PublicUser>, Error> {
        let mut u: Vec<PublicUser> = self.get("/Users/Public")?;
        u.truncate(50);
        Ok(u)
    }

    /// Whether users can sign in with a code (the server may have it off).
    pub fn quick_connect_enabled(&self) -> Result<bool, Error> {
        self.get("/QuickConnect/Enabled")
    }

    /// A new code to show.
    pub fn quick_connect(&self) -> Result<QuickConnect, Error> {
        let q: QuickConnect = parse(&self.post("/QuickConnect/Initiate", &serde_json::json!({}))?)?;
        let ok = |s: &str, max| !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_alphanumeric());
        if ok(&q.code, 12) && ok(&q.secret, 256) {
            Ok(q)
        } else {
            Err(Error::Network("the server's answer makes no sense".into()))
        }
    }

    /// Whether the code was entered by a signed-in user.
    pub fn quick_connect_approved(&self, q: &QuickConnect) -> Result<bool, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            #[serde(default)]
            authenticated: bool,
        }
        self.get::<Answer>(&format!("/QuickConnect/Connect?secret={}", q.secret)).map(|a| a.authenticated)
    }

    pub fn sign_in_with_code(&self, q: &QuickConnect) -> Result<User, Error> {
        self.signed_in("/Users/AuthenticateWithQuickConnect", &serde_json::json!({ "Secret": q.secret }))
    }

    pub fn sign_in(&self, name: &str, password: &str) -> Result<User, Error> {
        self.signed_in("/Users/AuthenticateByName", &serde_json::json!({ "Username": name, "Pw": password }))
    }

    fn signed_in(&self, path: &str, body: &serde_json::Value) -> Result<User, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            user: AnswerUser,
            access_token: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct AnswerUser {
            id: String,
            name: String,
            #[serde(default)]
            primary_image_tag: Option<String>,
        }
        let a: Answer = parse(&self.post(path, body)?)?;
        if !is_id(&a.user.id) || a.access_token.is_empty() {
            return Err(Error::Network("the server's answer makes no sense".into()));
        }
        Ok(User { id: a.user.id, name: a.user.name, token: a.access_token, image_tag: a.user.primary_image_tag })
    }

    /// The server forgets the token.
    pub fn sign_out(&self) -> Result<(), Error> {
        self.post("/Sessions/Logout", &serde_json::json!({})).map(|_| ())
    }

    fn items(&self, path: &str) -> Result<Items, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            #[serde(default)]
            items: Vec<serde_json::Value>,
            #[serde(default)]
            total_record_count: usize,
        }
        let a: Answer = self.get(path)?;
        let received = a.items.len();
        // One that can't be read is left out, not the whole page.
        let read = |v| serde_json::from_value::<Item>(v).map_err(|e| log::warn!("jellyfin: item left out: {e}")).ok();
        let items: Vec<Item> = a.items.into_iter().filter_map(read).filter(|i| is_id(&i.id)).collect();
        Ok(Items { items, received, total: a.total_record_count })
    }

    /// The user's libraries the app can show, in the user's order.
    pub fn views(&self) -> Result<Vec<View>, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            #[serde(default)]
            items: Vec<Entry>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        #[derive(Default)]
        struct Entry {
            id: String,
            #[serde(deserialize_with = "or_default")]
            name: String,
            #[serde(deserialize_with = "or_default")]
            collection_type: String,
            /// "CollectionFolder" for a library; "Channel" for a plugin's.
            #[serde(rename = "Type", deserialize_with = "or_default")]
            kind: String,
        }
        let a: Answer = self.get(&format!("/UserViews?userId={}", self.user_id()))?;
        Ok(a.items
            .into_iter()
            .filter(|e| is_id(&e.id) && (e.kind == "CollectionFolder" || !e.collection_type.is_empty()))
            .filter_map(|e| Some(View { kind: ViewKind::of(&e.collection_type)?, id: e.id, name: e.name }))
            .collect())
    }

    /// The films or shows of a library, by name, from the `start`th.
    // Uncollapsed: a film in a collection is listed itself, where the server
    // would put the collection.
    pub fn library(&self, view: &View, start: usize, limit: usize, sort: crate::sort::Sort, filter: &Filter) -> Result<Items, Error> {
        self.items(&library_path(self.user_id(), view, start, limit, sort, filter))
    }

    /// The genres of a library's titles, by name.
    pub fn genres(&self, view: &View) -> Result<Vec<Genre>, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            #[serde(default)]
            items: Vec<Entry>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        #[derive(Default)]
        struct Entry {
            id: String,
            #[serde(deserialize_with = "or_default")]
            name: String,
        }
        let a: Answer = self.get(&format!(
            "/Genres?userId={}&parentId={}&includeItemTypes={}&sortBy=SortName&sortOrder=Ascending&limit={MAX_CHILDREN}",
            self.user_id(),
            view.id,
            view.kind.types()
        ))?;
        Ok(a.items.into_iter().filter(|e| is_id(&e.id) && !e.name.is_empty()).map(|e| Genre { id: e.id, name: e.name }).collect())
    }

    /// How many titles of a library sorted by name come before letter `i`
    /// of the rail (`sort::LETTERS`): where it starts in the grid.
    pub fn letter_index(&self, view: &View, i: usize, descending: bool, filter: &Filter) -> Result<usize, Error> {
        let Some(before) = crate::sort::before(i, descending) else { return Ok(0) };
        Ok(self.items(&letter_path(self.user_id(), view, &before, filter))?.total)
    }

    /// Films and episodes left in the middle, last watched first.
    pub fn resume(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!(
            "/UserItems/Resume?userId={}&mediaTypes=Video&limit={limit}&fields=Overview,SortName&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))
    }

    /// Films left in the middle, last watched first.
    pub fn resume_films(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!(
            "/UserItems/Resume?userId={}&includeItemTypes=Movie&limit={limit}&fields=Overview,SortName&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))
    }

    /// The episodes last played, most recent first: when each show was
    /// last watched.
    pub fn played_episodes(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!(
            "/Items?userId={}&includeItemTypes=Episode&recursive=true&isPlayed=true&sortBy=DatePlayed&sortOrder=Descending&limit={limit}&enableImageTypes=Primary&imageTypeLimit=0",
            self.user_id()
        ))
    }

    /// Films and shows for Home's featured titles: the last added that
    /// weren't watched and have a backdrop, newest first.
    pub fn featured(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!(
            "/Items?userId={}&includeItemTypes=Movie,Series&recursive=true&isPlayed=false&imageTypes=Backdrop\
             &sortBy=DateCreated,SortName&sortOrder=Descending&limit={limit}&collapseBoxSetItems=false\
             &fields=Overview,Genres,ChildCount&enableImageTypes=Primary,Backdrop,Logo&imageTypeLimit=1",
            self.user_id()
        ))
    }

    /// The films of a collection, by release.
    pub fn collection(&self, id: &str) -> Result<Items, Error> {
        self.items(&format!(
            "/Items?userId={}&parentId={id}&sortBy=PremiereDate,SortName&sortOrder=Ascending&limit={MAX_CHILDREN}&enableImageTypes={IMAGES}&imageTypeLimit=1&fields=Overview",
            self.user_id()
        ))
    }

    /// What has `term` in its name, as rows' worth: up to `PER_KIND` films,
    /// shows, episodes and collections (one `/Items` request each, so a
    /// kind with many matches doesn't crowd out the others), and people
    /// (`/Persons`), in the order of the rows. Kinds that failed are left
    /// out unless none answered.
    pub fn search(&self, term: &str) -> Result<Items, Error> {
        let limit = crate::results::PER_KIND;
        let user = self.user_id();
        let term = encoded(term);
        let mut found = Vec::new();
        let mut failed = None;
        let mut asked = Vec::new();
        for kind in ["Movie", "Series", "Episode", "BoxSet"] {
            asked.push(self.items(&format!(
                "/Items?userId={user}&searchTerm={term}&includeItemTypes={kind}&recursive=true&limit={limit}\
                 &enableImageTypes={IMAGES}&imageTypeLimit=1&collapseBoxSetItems=false&fields=Overview,PremiereDate"
            )));
        }
        asked.push(self.items(&format!("/Persons?userId={user}&searchTerm={term}&limit={limit}&enableImageTypes=Primary&imageTypeLimit=1")));
        for r in asked {
            match r {
                Ok(l) => found.extend(l.items),
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        if let (Some(e), true) = (failed, found.is_empty()) {
            return Err(e);
        }
        let items = crate::results::arrange(found);
        Ok(Items { received: items.len(), total: items.len(), items })
    }

    /// The next episode of each show being watched (Jellyfin's Next up):
    /// the one left in the middle, else the one after the last watched.
    pub fn next_up(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!("/Shows/NextUp?userId={}&limit={limit}&fields=Overview&enableImageTypes={IMAGES}&imageTypeLimit=1", self.user_id()))
    }

    /// Next up for Home's row: without episodes left in the middle, which
    /// Continue watching has.
    pub fn next_up_unstarted(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!(
            "/Shows/NextUp?userId={}&limit={limit}&enableResumable=false&fields=Overview,SortName&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))
    }

    /// Where to pick a show up: the episode left in the middle, else the
    /// one after the last watched, else the first (Jellyfin's Next up for
    /// one show). None when every episode was watched.
    pub fn show_next_up(&self, series: &str) -> Result<Option<Item>, Error> {
        let l = self.items(&format!(
            "/Shows/NextUp?userId={}&seriesId={series}&limit=1&fields=Overview&enableImageTypes={IMAGES}&imageTypeLimit=1&disableFirstEpisode=false",
            self.user_id()
        ))?;
        Ok(l.items.into_iter().next())
    }

    /// The show's first episode not watched (`unwatched`) or first of all,
    /// specials and missing ones left out.
    pub fn first_episode(&self, series: &str, unwatched: bool) -> Result<Option<Item>, Error> {
        let played = if unwatched { "&isPlayed=false" } else { "" };
        let l = self.items(&format!(
            "/Items?userId={}&parentId={series}&recursive=true&includeItemTypes=Episode&isMissing=false{played}\
             &sortBy=ParentIndexNumber,IndexNumber&sortOrder=Ascending&limit=50&fields=Overview&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))?;
        let first = l.items.iter().find(|e| e.parent_index_number != Some(0)).or(l.items.first());
        Ok(first.cloned())
    }

    /// Every episode of a show, or of one season of it.
    pub fn all_episodes(&self, series: &str, season: Option<&str>) -> Result<Items, Error> {
        let season = season.map(|s| format!("&seasonId={s}")).unwrap_or_default();
        self.items(&format!("/Shows/{series}/Episodes?userId={}{season}&limit={MAX_CHILDREN}", self.user_id()))
    }

    /// Mark an item watched; a show or a season, every episode of it.
    pub fn mark_played(&self, id: &str) -> Result<(), Error> {
        self.post(&format!("/UserPlayedItems/{id}?userId={}", self.user_id()), &serde_json::json!({})).map(|_| ())
    }

    /// Mark one film or episode unwatched, from the start. (The server's
    /// own way is a DELETE, which the HTTP client doesn't make: a show or
    /// a season is done an episode at a time.)
    pub fn mark_unplayed(&self, id: &str) -> Result<(), Error> {
        let body = serde_json::json!({ "Played": false, "PlaybackPositionTicks": 0, "PlayCount": 0 });
        self.post(&format!("/UserItems/{id}/UserData?userId={}", self.user_id()), &body).map(|_| ())
    }

    /// Add `id` to the user's favorites, or take it off.
    pub fn set_favorite(&self, id: &str, on: bool) -> Result<(), Error> {
        let url = format!("{}/UserFavoriteItems/{id}?userId={}", self.url, self.user_id());
        if on {
            self.http.post(&url, &self.headers(), "{}", MAX_JSON).map(|_| ())
        } else {
            self.http.delete(&url, &self.headers(), MAX_JSON).map(|_| ())
        }
    }

    /// The films and shows the user marked as favorites, by name.
    pub fn favorites(&self, limit: usize) -> Result<Items, Error> {
        self.items(&format!(
            "/Items?userId={}&includeItemTypes=Movie,Series&recursive=true&isFavorite=true&sortBy=SortName&sortOrder=Ascending\
             &limit={limit}&collapseBoxSetItems=false&fields=Overview,SortName&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))
    }

    pub fn seasons(&self, series: &str) -> Result<Items, Error> {
        self.items(&format!("/Shows/{series}/Seasons?userId={}&fields=Overview&limit={MAX_CHILDREN}", self.user_id()))
    }

    pub fn episodes(&self, series: &str, season: &str) -> Result<Items, Error> {
        self.items(&format!("/Shows/{series}/Episodes?userId={}&seasonId={season}&fields=Overview,PremiereDate&enableImageTypes=Primary,Thumb&imageTypeLimit=1&limit={MAX_CHILDREN}", self.user_id()))
    }

    /// The episode after `episode` in its show, across seasons; None after
    /// the last one.
    pub fn next_episode(&self, series: &str, episode: &str) -> Result<Option<Item>, Error> {
        if !is_id(series) {
            return Ok(None);
        }
        let l = self.items(&format!(
            "/Shows/{series}/Episodes?userId={}&startItemId={episode}&limit=2&isMissing=false&fields=Overview&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))?;
        Ok(after(&l.items, episode))
    }

    /// The id of the film or show (`kind`: "Movie" or "Series") the server
    /// has with TMDB id `tmdb`, if it has one.
    ///
    /// Servers 10.9 to 10.11 take no provider id in `/Items`: they ignore
    /// `anyProviderIdEquals` and list every title with a TMDB id. So each
    /// title's ids are checked here, a page at a time, until it is found;
    /// a server that does take it answers with it on the first page.
    pub fn by_tmdb(&self, kind: &str, tmdb: u64) -> Result<Option<String>, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            #[serde(default)]
            items: Vec<serde_json::Value>,
            #[serde(default)]
            total_record_count: usize,
        }
        let wanted = tmdb.to_string();
        let mut start = 0;
        for _ in 0..TMDB_PAGES {
            let a: Answer = self.get(&tmdb_path(self.user_id(), kind, tmdb, start))?;
            if let Some(id) = a.items.iter().find_map(|i| has_tmdb(i, &wanted)) {
                return Ok(Some(id));
            }
            start += a.items.len();
            if a.items.is_empty() || start >= a.total_record_count {
                break;
            }
        }
        Ok(None)
    }

    /// Episode `episode` of season `season` of show `series`, if the server
    /// has it (missing ones left out).
    pub fn episode_at(&self, series: &str, season: u32, episode: u32) -> Result<Option<Item>, Error> {
        if !is_id(series) {
            return Ok(None);
        }
        let l = self.items(&format!(
            "/Shows/{series}/Episodes?userId={}&season={season}&isMissing=false&fields=Overview&enableImageTypes={IMAGES}&imageTypeLimit=1&limit={MAX_CHILDREN}",
            self.user_id()
        ))?;
        Ok(l.items.into_iter().find(|e| e.parent_index_number == Some(season) && e.index_number == Some(episode)))
    }

    /// One item as it is now (its position changes as it is watched).
    pub fn item(&self, id: &str) -> Result<Item, Error> {
        let i: Item = self.get(&format!("/Items/{id}?userId={}", self.user_id()))?;
        if is_id(&i.id) {
            Ok(i)
        } else {
            Err(Error::Network("the server's answer makes no sense".into()))
        }
    }

    /// Genres, people, chapters and streams of one item, for the player.
    pub fn details(&self, id: &str) -> Result<Details, Error> {
        self.get(&format!("/Items/{id}?userId={}&fields=Genres,People,Chapters,MediaStreams,MediaSources", self.user_id()))
    }

    /// The films and shows of the server a person is in, newest first.
    pub fn person_titles(&self, id: &str) -> Result<Items, Error> {
        if !is_id(id) {
            return Ok(Items::default());
        }
        self.items(&format!(
            "/Items?userId={}&personIds={id}&recursive=true&includeItemTypes=Movie,Series&sortBy=PremiereDate,SortName&sortOrder=Descending&limit={MAX_CHILDREN}&fields=Overview&enableImageTypes={IMAGES}&imageTypeLimit=1",
            self.user_id()
        ))
    }

    /// The poster, cropped to fill `width` x `height`. `tag` names the
    /// picture's version: the server keeps its answer for it.
    pub fn poster(&self, id: &str, tag: Option<&str>, width: u32, height: u32) -> Result<Vec<u8>, Error> {
        let url = format!("{}/Items/{id}/Images/Primary?fillWidth={width}&fillHeight={height}&quality=90{}", self.url, tag_param(tag));
        self.http.get(&url, &self.headers(), MAX_IMAGE)
    }

    /// A user's picture, a square of `size` pixels.
    pub fn avatar(&self, user_id: &str, tag: Option<&str>, size: u32) -> Result<Vec<u8>, Error> {
        if !is_id(user_id) {
            return Err(Error::Network("not a user id".into()));
        }
        let url = format!("{}/Users/{user_id}/Images/Primary?fillWidth={size}&fillHeight={size}&quality=90{}", self.url, tag_param(tag));
        self.http.get(&url, &self.headers(), MAX_IMAGE)
    }

    /// The signed-in user as the server has them now: their picture's
    /// version, and whether they may change it.
    pub fn account(&self) -> Result<Account, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Answer {
            #[serde(default)]
            primary_image_tag: Option<String>,
            #[serde(default)]
            policy: Option<Policy>,
            #[serde(default)]
            configuration: Option<Configuration>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Configuration {
            #[serde(default, deserialize_with = "or_default")]
            audio_language_preference: String,
            #[serde(default, deserialize_with = "or_default")]
            subtitle_language_preference: String,
            #[serde(default, deserialize_with = "or_default")]
            subtitle_mode: String,
            #[serde(default)]
            play_default_audio_track: Option<bool>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Policy {
            #[serde(default)]
            is_administrator: bool,
            #[serde(default)]
            enable_user_preference_access: bool,
        }
        let id = self.user_id();
        if !is_id(id) {
            return Err(Error::Network("not a user id".into()));
        }
        let a: Answer = self.get(&format!("/Users/{id}"))?;
        let may_change_picture = a.policy.is_some_and(|p| p.is_administrator || p.enable_user_preference_access);
        let tracks = a.configuration.map_or_else(Default::default, |c| crate::tracks::Prefs {
            audio_language: c.audio_language_preference,
            subtitle_language: c.subtitle_language_preference,
            mode: crate::tracks::Mode::parse(&c.subtitle_mode),
            play_default_audio: c.play_default_audio_track.unwrap_or(true),
        });
        Ok(Account { image_tag: a.primary_image_tag.filter(|t| !t.is_empty()), may_change_picture, tracks })
    }

    /// The signed-in user's picture is now `png`.
    pub fn set_picture(&self, png: &[u8]) -> Result<(), Error> {
        let body = base64(png);
        self.picture_route(|url| self.http.post_bytes(url, &self.headers(), "image/png", body.as_bytes(), MAX_JSON))
    }

    /// The signed-in user has no picture any more.
    pub fn remove_picture(&self) -> Result<(), Error> {
        self.picture_route(|url| self.http.delete(url, &self.headers(), MAX_JSON))
    }

    /// `send` to the user's picture on 10.9 and later, else where 10.8
    /// keeps it.
    fn picture_route(&self, send: impl Fn(&str) -> Result<Vec<u8>, Error>) -> Result<(), Error> {
        let id = self.user_id();
        if !is_id(id) {
            return Err(Error::Network("not a user id".into()));
        }
        let [new, old] = picture_paths(id);
        match send(&format!("{}{new}", self.url)) {
            Err(e) if older_route(&e) => send(&format!("{}{old}", self.url)).map(|_| ()),
            r => r.map(|_| ()),
        }
    }

    /// The first backdrop, cropped to fill `width` x `height`.
    pub fn backdrop(&self, id: &str, tag: Option<&str>, width: u32, height: u32) -> Result<Vec<u8>, Error> {
        let url = format!("{}/Items/{id}/Images/Backdrop/0?fillWidth={width}&fillHeight={height}&quality=85{}", self.url, tag_param(tag));
        self.http.get(&url, &self.headers(), MAX_IMAGE)
    }

    /// The logo, at most `width` pixels wide, as a PNG (it keeps its
    /// transparency).
    pub fn logo(&self, id: &str, tag: Option<&str>, width: u32) -> Result<Vec<u8>, Error> {
        let url = format!("{}/Items/{id}/Images/Logo?maxWidth={width}&format=Png{}", self.url, tag_param(tag));
        self.http.get(&url, &self.headers(), MAX_IMAGE)
    }

    /// The file itself, as it is: `static` means never transcoded. The
    /// token goes in the headers. `source` is the version, `id` itself when
    /// there is only one.
    pub fn stream_url(&self, id: &str, source: &str) -> String {
        format!("{}/Videos/{id}/stream?static=true&mediaSourceId={source}", self.url)
    }

    /// A path on the server (a subtitle file's) as a URL of this server, else None. Only a path on
    /// the server is taken: one naming another host (or a scheme) is never
    /// followed, whatever the server said, and the token it may carry
    /// (`api_key`) is dropped, as the URL is logged: it goes in the headers.
    pub fn server_url(&self, path: &str) -> Option<String> {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let plain = |b: u8| b > b' ' && b != 0x7f && b != b'\\' && b != b'#';
        let relative = path.starts_with('/') && !path.starts_with("//") && path.bytes().all(plain) && query.bytes().all(plain);
        if !relative || path.contains("://") || path.split('/').any(|s| s == ".." || s.eq_ignore_ascii_case("%2e%2e")) {
            return None;
        }
        let kept: Vec<&str> = query
            .split('&')
            .filter(|kv| !kv.is_empty() && !kv.split('=').next().is_some_and(|k| k.eq_ignore_ascii_case("api_key") || k.eq_ignore_ascii_case("apikey")))
            .collect();
        let query = if kept.is_empty() { String::new() } else { format!("?{}", kept.join("&")) };
        Some(format!("{}{path}{query}", self.url))
    }

    pub fn report(&self, what: Report, id: &str, source: &str, play_session: &str, position_ms: u64, paused: bool) -> Result<(), Error> {
        let path = match what {
            Report::Started => "/Sessions/Playing",
            Report::Progress => "/Sessions/Playing/Progress",
            Report::Stopped => "/Sessions/Playing/Stopped",
        };
        let body = serde_json::json!({
            "ItemId": id,
            "MediaSourceId": source,
            "PlaySessionId": play_session,
            "PositionTicks": position_ms.saturating_mul(TICKS_PER_MS),
            "IsPaused": paused,
            "CanSeek": true,
            // The file itself, always: the server never converts it.
            "PlayMethod": "DirectPlay",
        });
        self.post(path, &body).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    /// A server that answers every request with `body`, and sends what it
    /// got: (request line, Authorization, body).
    fn server(status: u16, body: &'static str) -> (Api, Receiver<(String, String, String)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut first, mut auth, mut len) = (String::new(), String::new(), 0usize);
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    let line = line.trim().to_string();
                    let low = line.to_ascii_lowercase();
                    if first.is_empty() {
                        first = line;
                    } else if low.starts_with("authorization:") {
                        auth = line;
                    } else if let Some(n) = low.strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = tx.send((first, auth, String::from_utf8(b).unwrap()));
            }
        });
        let user = User { id: "ab12".into(), name: "Ana".into(), token: "t0k\"en".into(), image_tag: None };
        (Api::new(Client::default(), &url, "dev-1", Some(user)), rx)
    }

    #[test]
    fn addresses_to_try() {
        assert_eq!(candidates("nas"), ["https://nas", "http://nas:8096", "http://nas"]);
        assert_eq!(candidates(" 192.168.1.5:8096/ "), ["https://192.168.1.5:8096", "http://192.168.1.5:8096"]);
        assert_eq!(candidates("HTTP://NAS/Jelly/"), ["http://nas/Jelly"]);
        assert_eq!(candidates("http://web"), ["http://web"], "a host of that name");
        assert_eq!(candidates("https://web/web/#/home"), ["https://web"]);
        assert_eq!(candidates("a.example/jf"), ["https://a.example/jf"], "no plain HTTP outside the home network");
        for copied in ["/web/#/home", "/web/index.html#!/login.html?x=y", "/web", "/web/", "/#/home"] {
            assert_eq!(candidates(&format!("http://10.0.0.9:8096{copied}")), ["http://10.0.0.9:8096"], "{copied}");
        }
        assert_eq!(candidates("http://nas/jelly/web/#/home"), ["http://nas/jelly"]);
        assert_eq!(candidates("8.8.8.8:8096"), ["https://8.8.8.8:8096"]);
        assert_eq!(candidates("http://a.example"), ["http://a.example"], "unless asked for");
        for local in ["jelly.local", "jellyfin.home:8096", "10.0.2.2:8096", "[fe80::1]:8096", "127.0.0.1"] {
            assert!(candidates(local).len() > 1, "{local}");
        }
        for far in ["134744072", "172.32.0.1", "[2001:db8::1]:8096", "local.example.com"] {
            assert_eq!(candidates(far).len(), 1, "{far}");
        }
        for bad in ["", "  ", "a b", "ftp://x", "http://", "user@host", "#/home", "user@host/web/#x"] {
            assert!(candidates(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn the_usual_port_is_offered_for_another_one() {
        assert_eq!(usual_port("192.168.1.190:8086").as_deref(), Some("192.168.1.190:8096"));
        assert_eq!(usual_port("http://nas:80/web/#/home").as_deref(), Some("http://nas:8096"));
        assert_eq!(usual_port("http://192.168.1.20").as_deref(), Some("http://192.168.1.20:8096"));
        for none in ["192.168.1.190:8096", "nas", "httpbox", "a.example:8086", "", "8.8.8.8:1"] {
            assert_eq!(usual_port(none), None, "{none}");
        }
    }

    #[test]
    fn sign_in_with_a_code() {
        let (api, rx) = server(200, r#"{"Code":"123456","Secret":"ab12","Authenticated":true}"#);
        let q = api.quick_connect().unwrap();
        assert_eq!(q.code, "123456");
        assert!(api.quick_connect_approved(&q).unwrap());
        assert!(rx.recv().unwrap().0.starts_with("POST /QuickConnect/Initiate"));
        assert!(rx.recv().unwrap().0.starts_with("GET /QuickConnect/Connect?secret=ab12"));
        let (bad, _rx) = server(200, r#"{"Code":"1","Secret":"a&b"}"#);
        assert!(bad.quick_connect().is_err(), "a secret that would change the URL");
    }

    #[test]
    fn the_server_keeps_its_id() {
        let (api, _rx) = server(200, r#"{"Id":"0123456789abcdef0123456789abcdef","ServerName":"Den"}"#);
        let s = api.server().unwrap();
        assert_eq!((s.id.as_str(), s.name.as_str()), ("0123456789abcdef0123456789abcdef", "Den"));
    }

    #[test]
    fn public_users_have_pictures() {
        let (api, _rx) = server(200, r#"[{"Name":"Ana","Id":"a1b2","PrimaryImageTag":"t1","HasPassword":true},{"Name":"Bo","Id":"c3"}]"#);
        let u = api.public_users().unwrap();
        assert_eq!((u[0].id.as_str(), u[0].primary_image_tag.as_deref()), ("a1b2", Some("t1")));
        assert_eq!(u[1].primary_image_tag, None);
    }

    #[test]
    fn base64_of_known_vectors() {
        // RFC 4648, section 10.
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), coded, "{plain}");
        }
        assert_eq!(base64(&[0xFB, 0xFF, 0xBF, 0x00]), "+/+/AA==", "the last two letters");
        assert_eq!(base64(&[0x89, b'P', b'N', b'G']), "iVBORw==", "a PNG's start");
    }

    #[test]
    fn a_picture_goes_to_the_new_route_then_the_old_one() {
        assert_eq!(picture_paths("ab12"), ["/UserImage?userId=ab12".to_string(), "/Users/ab12/Images/Primary".to_string()]);
        assert!(older_route(&Error::Status(404)) && older_route(&Error::Status(405)));
        for no in [Error::Status(400), Error::Status(403), Error::Status(500), Error::Network("refused".into())] {
            assert!(!older_route(&no), "{no}");
        }
        // 10.9 and later: one request, the PNG in base64.
        let (api, rx) = server(204, "");
        api.set_picture(b"foo").unwrap();
        let (line, auth, body) = rx.recv().unwrap();
        assert!(line.starts_with("POST /UserImage?userId=ab12 "), "{line}");
        assert!(auth.contains(r#"Token="t0ken""#), "{auth}");
        assert_eq!(body, "Zm9v");
        assert!(rx.try_recv().is_err(), "no second try");
        // 10.8: the new route isn't there, the old one is tried.
        let (api, rx) = server(404, "");
        assert_eq!(api.remove_picture(), Err(Error::Status(404)));
        assert!(rx.recv().unwrap().0.starts_with("DELETE /UserImage?userId=ab12 "));
        assert!(rx.recv().unwrap().0.starts_with("DELETE /Users/ab12/Images/Primary "));
        // Refused: not tried elsewhere.
        let (api, rx) = server(403, "");
        assert_eq!(api.set_picture(b"x"), Err(Error::Status(403)));
        rx.recv().unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "asked once");
    }

    #[test]
    fn the_users_audio_and_subtitle_settings_are_read() {
        let json =
            r#"{"Configuration":{"AudioLanguagePreference":"eng","SubtitleLanguagePreference":"fre","SubtitleMode":"Smart","PlayDefaultAudioTrack":false}}"#;
        let t = server(200, json).0.account().unwrap().tracks;
        assert_eq!((t.audio_language.as_str(), t.subtitle_language.as_str()), ("eng", "fre"));
        assert_eq!((t.mode, t.play_default_audio), (crate::tracks::Mode::Smart, false));
        // Not said (null language, no setting): Jellyfin's defaults.
        let t = server(200, r#"{"Configuration":{"AudioLanguagePreference":null,"SubtitleMode":"Default"}}"#).0.account().unwrap().tracks;
        assert_eq!(t, crate::tracks::Prefs::default());
        assert_eq!(server(200, "{}").0.account().unwrap().tracks, crate::tracks::Prefs::default());
    }

    #[test]
    fn who_may_change_their_picture() {
        let policy = |p: &'static str| server(200, p).0.account().unwrap().may_change_picture;
        assert!(policy(r#"{"Policy":{"IsAdministrator":true,"EnableUserPreferenceAccess":false}}"#));
        assert!(policy(r#"{"Policy":{"IsAdministrator":false,"EnableUserPreferenceAccess":true}}"#));
        assert!(!policy(r#"{"Policy":{"IsAdministrator":false,"EnableUserPreferenceAccess":false}}"#));
        assert!(!policy(r#"{"Name":"Ana"}"#), "not said: not offered");
        let (api, rx) = server(200, r#"{"PrimaryImageTag":"t2","Policy":{}}"#);
        assert_eq!(api.account().unwrap(), Account { image_tag: Some("t2".into()), may_change_picture: false, ..Default::default() });
        assert!(rx.recv().unwrap().0.starts_with("GET /Users/ab12 "));
    }

    #[test]
    fn signed_in_users_keep_their_picture_tag() {
        let (api, _rx) = server(200, r#"{"User":{"Id":"ab12","Name":"Ana","PrimaryImageTag":"t9"},"AccessToken":"tok"}"#);
        assert_eq!(api.sign_in("Ana", "pw").unwrap().image_tag.as_deref(), Some("t9"));
    }

    #[test]
    fn a_user_saved_without_a_picture_loads() {
        let u: User = serde_json::from_str(r#"{"id":"ab","name":"ana","token":"t"}"#).unwrap();
        assert_eq!(u.image_tag, None);
        let s: Server = serde_json::from_str(r#"{"url":"http://x","name":"Den"}"#).unwrap();
        assert_eq!(s.id, "");
    }

    #[test]
    fn a_filtered_library_asks_the_server_for_those_titles() {
        let films = View { id: "f1".into(), name: "Films".into(), kind: ViewKind::Films };
        let f = Filter { unwatched: true, decade: Some(2010), ..Default::default() };
        let path = library_path("ab12", &films, 0, 100, Default::default(), &f);
        assert!(path.contains("&sortBy=SortName&sortOrder=Ascending&isPlayed=false&years=2010,2011,"), "{path}");
        assert!(!path.contains("isFavorite"), "{path}");
        // The letter rail counts among the same titles.
        let path = letter_path("ab12", &films, "nameLessThan=S", &Filter { favorites: true, ..Default::default() });
        assert!(path.ends_with("&collapseBoxSetItems=false&nameLessThan=S&isFavorite=true&limit=0"), "{path}");
    }

    #[test]
    fn favorites_are_added_with_a_post_and_removed_with_a_delete() {
        let (api, rx) = server(200, "");
        api.set_favorite("00ff", true).unwrap();
        assert_eq!(rx.recv().unwrap().0, "POST /UserFavoriteItems/00ff?userId=ab12 HTTP/1.1");
        api.set_favorite("00ff", false).unwrap();
        assert_eq!(rx.recv().unwrap().0, "DELETE /UserFavoriteItems/00ff?userId=ab12 HTTP/1.1");
        let (api, rx) = server(200, r#"{"Items":[{"Id":"00ff","Name":"Film","Type":"Movie","UserData":{"IsFavorite":true}}],"TotalRecordCount":1}"#);
        let got = api.favorites(24).unwrap();
        assert!(got.items[0].favorite());
        let (line, ..) = rx.recv().unwrap();
        assert!(line.contains("isFavorite=true") && line.contains("includeItemTypes=Movie,Series"), "{line}");
    }

    #[test]
    fn the_genres_of_a_library_are_listed_without_bad_ids() {
        let (api, rx) = server(200, r#"{"Items":[{"Id":"0a","Name":"Comedy"},{"Id":"../x","Name":"Evil"},{"Id":"0b","Name":null}]}"#);
        let films = View { id: "f1".into(), name: "Films".into(), kind: ViewKind::Films };
        assert_eq!(api.genres(&films).unwrap(), vec![Genre { id: "0a".into(), name: "Comedy".into() }]);
        let (line, ..) = rx.recv().unwrap();
        assert!(line.starts_with("GET /Genres?userId=ab12&parentId=f1&includeItemTypes=Movie&"), "{line}");
    }

    #[test]
    fn a_title_is_found_by_its_tmdb_id_and_only_by_it() {
        // A server that ignores the filter lists every title with a TMDB
        // id: 6031 and a bad id are not 603.
        let (api, rx) = server(
            200,
            r#"{"Items":[
                {"Id":"0a","ProviderIds":{"Tmdb":"6031","Imdb":"tt0133093"}},
                {"Id":"../x","ProviderIds":{"Tmdb":"603"}},
                {"Id":"0b","ProviderIds":null},
                {"Id":"0c","ProviderIds":{"tmdb":" 603 "}}
            ],"TotalRecordCount":4}"#,
        );
        assert_eq!(api.by_tmdb("Movie", 603).unwrap().as_deref(), Some("0c"));
        let (line, ..) = rx.recv().unwrap();
        assert!(
            line.starts_with("GET /Items?userId=ab12&recursive=true&includeItemTypes=Movie&anyProviderIdEquals=Tmdb.603&hasTmdbId=true&fields=ProviderIds"),
            "{line}"
        );
        assert!(line.contains("&startIndex=0&limit=500 "), "{line}");
        // Not on the server: one page, the whole list, nothing.
        let (api, rx) = server(200, r#"{"Items":[{"Id":"0a","ProviderIds":{"Tmdb":"6031"}}],"TotalRecordCount":1}"#);
        assert_eq!(api.by_tmdb("Series", 1396).unwrap(), None);
        assert!(rx.recv().unwrap().0.contains("includeItemTypes=Series&anyProviderIdEquals=Tmdb.1396"));
        assert!(rx.try_recv().is_err(), "asked once");
    }

    #[test]
    fn the_next_page_is_asked_until_every_title_was_seen() {
        let (api, rx) = server(200, r#"{"Items":[{"Id":"0a","ProviderIds":{"Tmdb":"1"}}],"TotalRecordCount":3}"#);
        assert_eq!(api.by_tmdb("Movie", 603).unwrap(), None);
        let lines: Vec<String> = (0..3).map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap().0).collect();
        assert!(lines[2].contains("&startIndex=2&"), "{lines:?}");
    }

    #[test]
    fn an_episode_is_found_by_its_season_and_number() {
        let (api, rx) = server(
            200,
            r#"{"Items":[
                {"Id":"e1","Type":"Episode","ParentIndexNumber":1,"IndexNumber":4},
                {"Id":"e2","Type":"Episode","ParentIndexNumber":1,"IndexNumber":5}
            ]}"#,
        );
        assert_eq!(api.episode_at("00ff", 1, 5).unwrap().map(|e| e.id).as_deref(), Some("e2"));
        assert!(rx.recv().unwrap().0.starts_with("GET /Shows/00ff/Episodes?userId=ab12&season=1&isMissing=false&"));
        assert_eq!(api.episode_at("00ff", 1, 6).unwrap(), None);
        assert_eq!(api.episode_at("../x", 1, 5).unwrap(), None);
    }

    #[test]
    fn items_survive_missing_and_null_fields_and_bad_ids() {
        let (api, rx) = server(
            200,
            r#"{"Items":[
                {"Id":"00ff","Name":"A","Type":"Movie","RunTimeTicks":36000000000,"Overview":null,
                 "ImageTags":{"Primary":"x"},"UserData":{"PlaybackPositionTicks":18000000000,"Played":false}},
                {"Id":"../../evil","Name":"B","Type":"Movie"},
                {"Id":"02","Name":"C","Type":"Episode","IndexNumber":-1},
                {"Id":"01","Name":null,"Type":"Hologram","UserData":null,"ImageTags":null}],
               "TotalRecordCount":7}"#,
        );
        let films = View { id: "f1".into(), name: "Films".into(), kind: ViewKind::Films };
        let got = api.library(&films, 100, PAGE, Default::default(), &Default::default()).unwrap();
        assert_eq!((got.items.len(), got.received, got.total), (2, 4, 7));
        let a = &got.items[0];
        assert_eq!((a.runtime_ms(), a.resume_ms(), a.progress()), (Some(3_600_000), 1_800_000, 0.5));
        assert!(a.has_poster() && a.overview.is_empty());
        assert_eq!((got.items[1].kind, got.items[1].has_poster(), got.items[1].progress()), (Kind::Other, false, 0.0));
        let (line, auth, _) = rx.recv().unwrap();
        assert!(
            line.contains("parentId=f1&includeItemTypes=Movie&recursive=true&sortBy=SortName&sortOrder=Ascending&")
                && line.contains("startIndex=100")
                && line.contains("userId=ab12"),
            "{line}"
        );
        assert!(!line.contains("t0k"), "the token is never in the URL");
        assert!(auth.contains("Token=\"t0ken\"") && auth.contains("DeviceId=\"dev-1\""), "{auth}");
    }

    #[test]
    fn what_is_searched_stays_in_its_parameter() {
        let (api, rx) = server(200, r#"{"Items":[{"Id":"01","Type":"Series"}],"TotalRecordCount":1}"#);
        // The server's one answer comes five times (four kinds, people): once.
        assert_eq!(api.search("é a&b=c#/ +%").unwrap().items.len(), 1);
        let lines: Vec<String> = (0..5).map(|_| rx.recv().unwrap().0).collect();
        let term = "&searchTerm=%C3%A9%20a%26b%3Dc%23%2F%20%2B%25&";
        assert!(lines[0].contains(&format!("/Items?userId=ab12{term}includeItemTypes=Movie&")), "{}", lines[0]);
        assert!(
            lines[1].contains("includeItemTypes=Series&") && lines[2].contains("includeItemTypes=Episode&") && lines[3].contains("includeItemTypes=BoxSet&")
        );
        assert!(lines[4].starts_with("GET /Persons?userId=ab12") && lines[4].contains(term), "{}", lines[4]);
    }

    #[test]
    fn signing_in() {
        let (api, rx) = server(200, r#"{"User":{"Id":"ab-12","Name":"Ana"},"AccessToken":"secret"}"#);
        let u = api.sign_in("Ana", "p\"w").unwrap();
        assert_eq!((u.id.as_str(), u.token.as_str()), ("ab-12", "secret"));
        assert!(!format!("{u:?}").contains("secret"));
        let (line, _, body) = rx.recv().unwrap();
        assert!(line.starts_with("POST /Users/AuthenticateByName"));
        assert_eq!(body, r#"{"Pw":"p\"w","Username":"Ana"}"#);
        let (api, _rx) = server(401, "");
        assert_eq!(api.sign_in("Ana", "x").unwrap_err(), Error::Status(401));
    }

    #[test]
    fn only_a_jellyfin_server_is_one() {
        let (api, _rx) = server(200, r#"{"Id":"abcd","ServerName":"Den"}"#);
        assert_eq!(api.server().unwrap().name, "Den");
        let (api, _rx) = server(200, "<html>a router</html>");
        assert!(api.server().is_err());
    }

    #[test]
    fn dates_are_short() {
        assert_eq!(short_date("2024-03-12T00:00:00.0000000Z").as_deref(), Some("12 Mar 2024"));
        assert_eq!(short_date("1999-12-01").as_deref(), Some("1 Dec 1999"));
        assert_eq!(short_date("0001-01-01T00:00:00Z"), None);
        assert_eq!(short_date("2024-13-01"), None);
        assert_eq!(short_date("soon"), None);
        let i: Item = serde_json::from_str(r#"{"Id":"a","PremiereDate":"2021-07-04T00:00:00Z"}"#).unwrap();
        assert_eq!(i.air_date().as_deref(), Some("4 Jul 2021"));
    }

    #[test]
    fn progress_reports() {
        let (api, rx) = server(204, "");
        api.report(Report::Progress, "00ff", "00ff", "ps", 1500, true).unwrap();
        let (line, _, body) = rx.recv().unwrap();
        assert!(line.starts_with("POST /Sessions/Playing/Progress "));
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["PositionTicks"], 15_000_000u64);
        assert_eq!(v["PlayMethod"], "DirectPlay");
        assert_eq!((&v["IsPaused"], &v["ItemId"]), (&true.into(), &"00ff".into()));
    }

    #[test]
    fn only_a_path_on_the_server_is_followed_and_without_its_token() {
        let api = Api::new(Client::default(), "http://nas:8096/jf", "dev-1", None);
        assert_eq!(
            api.server_url("/videos/00ff/stream.mkv?DeviceId=d&api_key=secret&PlaySessionId=p&ApiKey=x").as_deref(),
            Some("http://nas:8096/jf/videos/00ff/stream.mkv?DeviceId=d&PlaySessionId=p")
        );
        assert_eq!(api.server_url("/videos/a/stream.mkv?api_key=s").as_deref(), Some("http://nas:8096/jf/videos/a/stream.mkv"));
        for bad in [
            "",
            "videos/a",
            "http://evil.example/videos/a",
            "//evil.example/a",
            "/\\evil.example/a",
            "https://evil.example/",
            "/a/../../b",
            "/a b",
            "/a\r\nHost: x",
            "/redirect/http://evil.example/",
        ] {
            assert_eq!(api.server_url(bad), None, "{bad:?}");
        }
        // A URL in a value of the query stays a value.
        assert!(api.server_url("/videos/a/stream.mkv?next=http://x.example/").is_some());
    }

    fn episode(id: &str, season: u32, n: u32) -> Item {
        serde_json::from_value(serde_json::json!({"Id": id, "Type": "Episode", "ParentIndexNumber": season, "IndexNumber": n})).unwrap()
    }

    #[test]
    fn the_next_episode_follows_across_seasons_and_none_after_the_finale() {
        let show = [episode("a1", 1, 3), episode("a2", 1, 4), episode("b1", 2, 1)];
        assert_eq!(after(&show, "a1").map(|e| e.id), Some("a2".into()), "S01E03 leads to S01E04");
        assert_eq!(after(&show, "a2").map(|e| e.id), Some("b1".into()), "the season's last leads to the next season's first");
        assert_eq!(after(&show, "b1"), None, "the finale starts nothing");
        assert_eq!(after(&show, "zz"), None, "not listed");
        let mut extra = show.to_vec();
        extra.push(serde_json::from_value(serde_json::json!({"Id": "x", "Type": "Movie"})).unwrap());
        assert_eq!(after(&extra, "b1"), None, "only an episode follows");
    }

    #[test]
    fn the_next_episode_is_asked_from_the_one_that_ended() {
        let (api, rx) = server(200, r#"{"Items":[{"Id":"0a","Type":"Episode"},{"Id":"0b","Type":"Episode"}],"TotalRecordCount":9}"#);
        assert_eq!(api.next_episode("5e", "0a").unwrap().map(|e| e.id), Some("0b".into()));
        let line = rx.recv().unwrap().0;
        assert!(line.starts_with("GET /Shows/5e/Episodes?userId=ab12&startItemId=0a&limit=2&"), "{line}");
        assert_eq!(api.next_episode("../x", "0a").unwrap(), None, "a show id that isn't one");
    }

    #[test]
    fn the_libraries_are_the_servers_own_in_its_order() {
        let (api, rx) = server(
            200,
            r#"{"Items":[
                {"Id":"a1","Name":"Films","CollectionType":"movies","Type":"CollectionFolder"},
                {"Id":"a0","Name":"A plugin's channel","Type":"Channel"},
                {"Id":"a2","Name":"Music","CollectionType":"music"},
                {"Id":"a3","Name":"Kids' films","CollectionType":"movies"},
                {"Id":"a4","Name":"Anime","CollectionType":"tvshows"},
                {"Id":"a5","Name":"Collections","CollectionType":"boxsets"},
                {"Id":"a6","Name":"Live TV","CollectionType":"livetv"},
                {"Id":"a7","Name":"Things","Type":"CollectionFolder"}]}"#,
        );
        let v = api.views().unwrap();
        let got: Vec<(&str, ViewKind)> = v.iter().map(|v| (v.name.as_str(), v.kind)).collect();
        use ViewKind::*;
        assert_eq!(got, [("Films", Films), ("Kids' films", Films), ("Anime", Shows), ("Collections", Collections), ("Things", Mixed)]);
        assert!(rx.recv().unwrap().0.starts_with("GET /UserViews?userId=ab12 "));
    }

    #[test]
    fn the_first_version_is_the_default_one() {
        let d: Details = serde_json::from_str(
            r#"{"MediaStreams":[{"Type":"Audio","Index":9}],"MediaSources":[
                {"Id":"../x","Name":"Not an id"},
                {"Id":"0c","Name":"No file","Type":"Placeholder"},
                {"Id":"0a","Name":"2160p","Type":"Default","MediaStreams":[{"Type":"Audio","Index":1}]},
                {"Id":"0b","Name":"1080p","Type":"Grouping","MediaStreams":[{"Type":"Audio","Index":2}]}]}"#,
        )
        .unwrap();
        assert_eq!(d.versions().iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["2160p", "1080p"]);
        assert_eq!(d.version(None).unwrap().id, "0a");
        assert_eq!((d.version(Some("0b")).unwrap().id.as_str(), d.streams(Some("0b"))[0].index), ("0b", 2));
        assert_eq!(d.version(Some("gone")).unwrap().id, "0a", "a version removed meanwhile");
        let d: Details = serde_json::from_str(r#"{"MediaStreams":[{"Type":"Audio","Index":9}],"MediaSources":null}"#).unwrap();
        assert!(d.version(None).is_none());
        assert_eq!(d.streams(None)[0].index, 9);
    }

    #[test]
    fn a_report_names_the_version_played() {
        let (api, rx) = server(200, "");
        api.report(Report::Stopped, "0a", "0b", "s", 1000, true).unwrap();
        let (_, _, body) = rx.recv().unwrap();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!((&v["ItemId"], &v["MediaSourceId"]), (&"0a".into(), &"0b".into()));
    }

    #[test]
    fn marking_watched_and_unwatched() {
        let (api, rx) = server(200, "{}");
        api.mark_played("0a").unwrap();
        assert!(rx.recv().unwrap().0.starts_with("POST /UserPlayedItems/0a?userId=ab12 "));
        api.mark_unplayed("0b").unwrap();
        let (line, _, body) = rx.recv().unwrap();
        assert!(line.starts_with("POST /UserItems/0b/UserData?userId=ab12 "), "{line}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!((&v["Played"], &v["PlaybackPositionTicks"]), (&false.into(), &0.into()));
    }

    #[test]
    fn the_stream_is_the_file_itself_without_the_token() {
        let (api, _rx) = server(200, "");
        let u = api.stream_url("00ff", "00ee");
        assert!(u.ends_with("/Videos/00ff/stream?static=true&mediaSourceId=00ee"));
        assert!(!u.contains("t0k"));
    }
}
