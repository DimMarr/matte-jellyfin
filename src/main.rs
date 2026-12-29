//! Jellyfin: the films and shows of a Jellyfin server, played with the
//! system player. A sandboxed Matte app (Matte decisions 0024 and 0035 to
//! 0040): it reaches the system only through `system`.
//!
//! `nav` moves the focus, `api` talks to the server and `session` keeps it
//! and the access token in the app's data folder. Every request runs on a
//! worker thread; answers to a question that is no longer asked (another
//! user, another page) are dropped. While a title from the server plays,
//! the player says where it is (`Event::Playback`) and the app tells the
//! server, in order, from a thread of its own.

mod api;
mod avatars;
mod demo;
mod discovery;
mod featured;
mod filter;
mod nav;
mod next_up;
mod pick;
mod pictures;
// Matte's own (examples/hello-sandboxed), copied without its unused
// `app()`: kept in its own format.
#[allow(clippy::type_complexity)]
#[rustfmt::skip]
mod platform;
mod playing;
mod results;
mod session;
mod sort;
mod system;
mod title;
mod tmdb;
mod tracks;
mod unsent;
mod views_cache;

slint::include_modules!();

use api::{Account, Api, Details, Item, Items, Kind, PublicUser, Report, Server, User, View, ViewKind};
use discovery::Found;
use matte_http::{Client, Error};
use nav::{Counts, Effect, Nav, Place, Step, COLUMNS, SEARCH};
use pictures::{Decoded, Failures, Pic, Wanted, Workers};
use session::{Launch, Session};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use system::{player, Action, App, Event, Intent, RequestText, TextLayout, Tone};

/// Geometry of ui/screen.slint: list rows and poster rows, and how much
/// shows above and below.
const ROW: f32 = 96.0;
const POSTER_ROW: f32 = 452.0;
/// By `Place` (0 unused); the pickers (`Place::Pick`) have cards, not rows.
const LIST_TOP: [f32; 5] = [0.0, 170.0, 430.0, 370.0, 0.0];
/// Under the search bar.
const SEARCH_LIST_TOP: f32 = 280.0;
/// Under a code.
const CODE_LIST_TOP: f32 = 700.0;
const SETUP_ROW: f32 = 120.0;
/// Pictures are scaled to the size they are drawn at, in the screen's
/// pixels: the renderer scales a picture without filtering it, so one of
/// another size would be drawn jagged.
///
/// Posters in the grid and on Home.
const POSTER: (u32, u32) = (232, 348);
/// The poster of an open page that has no backdrop.
const PAGE_POSTER: (u32, u32) = (300, 450);
/// An open page's backdrop: it fills the screen.
const BACKDROP: (u32, u32) = (1920, 1080);
/// An episode's still on its season's shelf, 16:9.
const EPISODE: (u32, u32) = (400, 225);
/// Geometry of ui/page.slint's shelf: from card to card, posters and
/// stills, and the width it shows between the margins.
const SHELF_PITCH: f32 = 272.0;
const SHELF_EPISODE_PITCH: f32 = 436.0;
const SHELF_VIEW: f32 = 1728.0;
/// Jellyfin's logo, on the setup screen and above the sections.
const LOGO: u32 = 420;
const LOGO_SMALL: u32 = 52;
/// A user's picture on "Who's watching?": ui/pick.slint's circle.
const AVATAR: (u32, u32) = (160, 160);
/// "Choose a picture": the bank in rows of this many.
const PICTURE_COLUMNS: usize = 8;
/// The signed-in user's picture at the top right of the library, and on
/// the Account panel.
const AVATAR_HEADER: (u32, u32) = (64, 64);
const AVATAR_PANEL: (u32, u32) = (112, 112);
/// How long the network is listened to for servers.
const DISCOVERY_WAIT: Duration = Duration::from_secs(3);
/// About 240 kB each on a 1080p screen.
const POSTERS_KEPT: usize = 80;
/// The most titles a jump to a letter loads at once.
const JUMP_MAX: usize = 1000;
use api::PAGE;
/// Threads fetching the grids' and shelves' pictures.
const POSTER_WORKERS: usize = 3;
/// How often the server is asked whether the code was entered, and how long.
const CODE_POLL: Duration = Duration::from_secs(2);
/// How long after playback stops Next up is fetched again: the server
/// first hears where it stopped.
const NEXT_UP_AFTER_PLAYBACK: Duration = Duration::from_secs(3);
const CODE_LIFE: Duration = Duration::from_secs(600);
/// Longest address, user name or password typed for a server.
const MAX_TYPED: u32 = 128;
/// How long a stopped app waits for the server to hear where playback
/// stopped, within the second it has to exit.
const STOP_WAIT: Duration = Duration::from_millis(800);
/// How long the next episode waits for the viewer before it starts.
const COUNTDOWN: Duration = Duration::from_secs(10);
/// The next episode's still, 16:9, at its size on screen.
const STILL: (u32, u32) = (880, 495);
/// Under the countdown.
const UP_NEXT_LIST_TOP: f32 = 560.0;

/// Home's rows, as last heard.
#[derive(Default)]
struct Home {
    rows: Vec<Shelf>,
    loading: bool,
    /// Asked once: an empty Home is then really empty.
    loaded: bool,
    /// Something changed while it was loading: ask again after.
    stale: bool,
    /// When it was last asked for, so passing over it doesn't ask again.
    asked: Option<Instant>,
}

/// Home isn't asked again sooner when focus passes over it.
const HOME_FRESH: Duration = Duration::from_secs(30);

/// A row of Home.
struct Shelf {
    title: String,
    kind: ShelfKind,
    items: Vec<Item>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShelfKind {
    /// The films and shows last added, in turn above Watch: OK plays a
    /// film, opens a show.
    Featured,
    /// What was left in the middle, films and episodes, then the next
    /// episode of each show being watched: OK plays it.
    NextUp,
    /// The films and shows marked as favorites, by name: OK plays a film,
    /// opens a show.
    Favorites,
}

/// A heart, on the 24 by 24 grid of the theme's icons.
const HEART: &str = "M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z";

/// Home's featured titles, and Next up's cards.
const FEATURED: usize = 8;
const NEXT_UP: usize = 12;
/// How many favorites Home's row shows.
const FAVORITES: usize = 24;
/// From one of Home's rows to the next, and how far the rows slide up
/// (the featured title leaving) once the focus is past the first.
const HOME_ROW_PITCH: f32 = 350.0;
const HOME_LIFT: f32 = 440.0;
/// How long a featured title stays before the next, as on the system's
/// Home (unless Watch has the focus).
const FEATURED_EVERY: Duration = Duration::from_secs(10);
/// Geometry of ui/browse.slint: Next up's cards (16:9), from one to the
/// next, how many show across; the box a featured title's logo fits in.
const CARD: (u32, u32) = (352, 198);
const CARD_PITCH: f32 = 392.0;
const CARD_ACROSS: usize = 4;
const HERO_LOGO: (u32, u32) = (540, 200);
/// Search's rows (ui/browse.slint's geometry): the first starts under the
/// field; a row's name is this high, then its cards, their captions and a
/// gap; once scrolled, the focused row's name is at `SEARCH_FOCUS_Y`.
const SEARCH_TOP: f32 = 250.0;
const SEARCH_HEAD: f32 = 56.0;
const SEARCH_CAPTION: f32 = 76.0;
const SEARCH_GAP: f32 = 30.0;
const SEARCH_FOCUS_Y: f32 = 120.0;
const POSTER_PITCH: f32 = 272.0;
/// A library's posters start under the tabs and the sort button; once
/// scrolled, the focused row stands this far from the top, the row above
/// it peeking.
const GRID_TOP: f32 = 250.0;
const GRID_FOCUS_Y: f32 = 300.0;
/// Home's backdrop is asked for once the focus rests on a title (longer
/// than a held key repeats), unless it was shown lately.
const BACKDROP_REST: Duration = Duration::from_millis(300);
/// The backdrops kept: five at 1080p (6 MB each), one at 4K.
const BACKDROPS_BYTES: usize = 32 << 20;

/// Films or shows, loaded a page at a time.
#[derive(Default)]
struct Library {
    items: Vec<Item>,
    /// Where the next page starts; None before the first.
    next: Option<usize>,
    total: usize,
    /// How many titles match the filter, as the server counted them (None
    /// before it answered).
    found: Option<usize>,
    loading: bool,
    error: Option<String>,
    /// A letter of the rail starts there: loading up to it.
    want: Option<usize>,
}

/// A film, show, season or episode opened over the library.
struct Page {
    item: Item,
    /// The show a season is of.
    series: String,
    children: Vec<Item>,
    loading: bool,
    error: Option<String>,
    /// A show's: the episode its first button plays, once the server said.
    next: Next,
    /// How far its shelf is scrolled, kept while a page is over it.
    shelf_scroll: f32,
    /// Genres, people and streams, once the server said (a film, an
    /// episode or a show).
    details: Option<Details>,
    /// Not the title's own page but its cast and crew, opened from a
    /// show's: `children` are the people.
    cast: bool,
}

/// What a show's first button plays, as far as the server said.
#[derive(Clone, Default)]
#[allow(clippy::large_enum_variant)]
enum Next {
    #[default]
    Loading,
    Known(Target),
    /// The show has no episode to play.
    Nothing,
    /// It couldn't be asked: OK asks again.
    Failed,
}

/// The episode a show or a season plays from its page.
#[derive(Clone)]
struct Target {
    item: Item,
    /// Everything was watched: it plays again from the first.
    again: bool,
}

/// What OK does on a row of a page (made and dropped at once: not boxed).
#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
enum Act {
    /// Not known yet.
    Nothing,
    /// Ask the server again what a show's first button plays.
    RetryTarget,
    Play(Item, u64),
    /// Mark it watched (true) or unwatched.
    Mark(bool),
    /// Add it to the favorites (true) or take it off.
    Favorite(bool),
    Retry,
    /// Open the season, episode, film or person.
    Child(usize),
    /// A show's cast and crew, on a page of their own.
    Cast,
    /// The audio track and subtitles this title starts with.
    Tracks,
    /// Which of its files plays.
    Versions,
}

impl Page {
    /// A film's or an episode's shelf is its cast.
    fn set_details(&mut self, d: Details) {
        if self.playable() {
            self.children = title::cast(&d.people);
        }
        self.details = Some(d);
    }

    /// A page of people (a film's, or a show's cast): its shelf is photos.
    fn of_people(&self) -> bool {
        !self.children.is_empty() && self.children.iter().all(|c| c.kind == Kind::Person)
    }

    fn playable(&self) -> bool {
        matches!(self.item.kind, Kind::Movie | Kind::Episode)
    }

    /// The episode a show's or season's first button plays.
    fn target(&self) -> Next {
        match self.item.kind {
            Kind::Series => self.next.clone(),
            Kind::Season if self.loading && self.children.is_empty() => Next::Loading,
            Kind::Season => {
                let episodes: Vec<&Item> = self.children.iter().filter(|e| e.kind == Kind::Episode).collect();
                match pick(&episodes) {
                    Some(t) => Next::Known(t),
                    None => Next::Nothing,
                }
            }
            _ => Next::Nothing,
        }
    }
}

/// The episode of a season to watch, as the server's Next up picks it for a
/// show: the one in progress, else the first not seen after the last seen,
/// else the first not seen, else the first again.
fn pick(episodes: &[&Item]) -> Option<Target> {
    let known = |e: &&Item| Target { item: (*e).clone(), again: false };
    if let Some(e) = episodes.iter().find(|e| !e.played() && e.resume_ms() > 0) {
        return Some(known(e));
    }
    let last_seen = episodes.iter().rposition(|e| e.played());
    let after = last_seen.and_then(|i| episodes[i + 1..].iter().find(|e| !e.played()));
    if let Some(e) = after.or_else(|| episodes.iter().find(|e| !e.played())) {
        return Some(known(e));
    }
    episodes.first().map(|e| Target { item: (*e).clone(), again: true })
}

/// "S2 · E5", or "E5" within a season.
fn episode_number(i: &Item, season: bool) -> String {
    match (season, i.parent_index_number, i.index_number) {
        (true, Some(s), Some(e)) => format!("S{s} · E{e}"),
        (_, _, Some(e)) => format!("E{e}"),
        _ => i.name.clone(),
    }
}

/// A title of the server being played.
struct Playing {
    api: Api,
    item: Item,
    /// The version played; the item's id when it has only one.
    source: String,
    /// The file's streams, as the server described them: what to name when
    /// it can't be played.
    streams: Vec<api::MediaStream>,
    /// What the player was asked to open: the shell's news about it says.
    url: String,
    /// Names this playback to the server.
    session: String,
    started: bool,
    /// Where it resumes, until the player is there: a position reported
    /// before that would lose the place.
    resume_ms: Option<u64>,
    /// The last position the player told.
    last_ms: u64,
}

struct Told {
    api: Api,
    what: Report,
    id: String,
    source: String,
    session: String,
    position_ms: u64,
    paused: bool,
}

/// What the system keyboard is open for.
enum Typing {
    Server,
    User,
    Password {
        user: String,
    },
    /// The name of a film or a show to find.
    Search,
    /// The server in use's name here; empty for its own.
    Label,
}

/// Which picker is in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picker {
    Servers,
    Users,
    Pictures,
}

/// What is over the app's pages, the last one in front.
enum Over {
    /// The signed-in user's account, opened from the avatar.
    Account,
    /// The server in use: rename it, remove it.
    ServerSettings,
    /// "Choose your server", over what was in front.
    Servers,
    /// "Who's watching?", over what was in front.
    Users,
    /// "Choose a picture", the signed-in user's, from the Account panel.
    Pictures,
    /// A server to add, the one in use untouched until it answers.
    Add,
    /// Something that can't be undone, asked first.
    Ask(Question),
    Code(Code),
    /// How the library in front is sorted and filtered.
    Sort,
    /// Its genre filter: Any, or one of the library's genres.
    Genre,
    /// Its decade filter.
    Decade,
    /// The next episode, about to start.
    Next(Box<UpNext>),
    /// The page's title: its audio track and subtitles, for this time.
    Tracks,
    /// Its audio tracks.
    Audio,
    /// Its subtitles.
    Subtitles,
    /// The page's title: which of its files plays.
    Versions,
}

/// The episode after the one that just ended, starting by itself unless
/// the viewer says no.
struct UpNext {
    /// The one that ended: its page becomes this one's.
    after: String,
    item: Item,
    ends: Instant,
    still: Option<slint::Image>,
}

impl UpNext {
    /// How much of the countdown has gone, 0 to 1.
    fn progress(&self) -> f32 {
        let d = self.ends.saturating_duration_since(Instant::now());
        // In hundredths, as often as it is drawn: the same frame twice is
        // the same picture (screenshots).
        ((1.0 - d.as_secs_f32() / COUNTDOWN.as_secs_f32()) * 100.0).floor() / 100.0
    }

    /// Whole seconds before it starts, rounded up.
    fn left(&self) -> u64 {
        let d = self.ends.saturating_duration_since(Instant::now());
        d.as_millis().div_ceil(1000) as u64
    }
}

/// The questions asked before doing what can't be undone. The app draws
/// them itself, as a list over what it shows, Cancel first and focused.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Question {
    SignOut,
    Remove,
    /// Every episode of the show or season in front, watched (true) or
    /// unwatched.
    Mark(bool),
}

/// A code on screen. Dropping it stops the thread that waits for it.
struct Code {
    text: String,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Code {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// A row of a list.
#[derive(Default)]
struct Row {
    label: String,
    value: String,
    description: String,
    icon: &'static str,
    /// As `ListRow`'s: 3 for what can't be undone.
    tone: i32,
    /// A switch, on or off; else a plain value.
    switch: Option<bool>,
    open: Open,
}

/// What OK does on a row of the setup.
#[derive(Default, Clone)]
enum Open {
    #[default]
    Nothing,
    Address,
    Connect(String),
    Servers,
    Users,
    /// Flip "Ask who's watching at launch".
    AskUser,
    /// Flip "Ask which server at launch".
    AskServer,
    ServerSettings,
    /// "Choose a picture".
    Picture,
    Rename,
    Remove,
    SignOut,
    /// Yes to the question in front.
    Yes(Question),
    Close,
    /// The next episode, now.
    PlayNext,
    /// Sort the library in front this way (the same: the other way round).
    Sort(sort::By),
    /// Flip a yes-or-no filter of the library in front.
    Toggle(Toggle),
    /// Choose its genre, from the library's.
    Genres,
    /// Filter by this genre (an index in the list shown), or any.
    Genre(Option<usize>),
    Decades,
    Decade(Option<u16>),
    /// Show every title again.
    ClearFilters,
    /// Choose the audio track of the title in front.
    Audios,
    /// Choose its subtitles.
    SubtitleList,
    /// Start with this audio stream (its index).
    Audio(i64),
    /// Start with this subtitle stream (its index), or with none.
    Subtitle(Option<i64>),
    /// Back to the user's Jellyfin settings.
    SettingsTracks,
    /// Play this version of the title in front (its id).
    Version(String),
}

/// A yes-or-no filter.
#[derive(Clone, Copy)]
enum Toggle {
    Unwatched,
    Favorites,
    Uhd,
}

struct Jellyfin {
    app: App,
    ui: slint::Weak<JellyfinWindow>,
    nav: Nav,
    session: Session,
    /// Where the session is kept, only the app can read it.
    private: matte_storage::LocalStorage,
    http: Client,
    /// Bumped when the server, the user or what is open changes: answers
    /// to older requests are dropped.
    epoch: u64,
    /// A request of the setup is in flight.
    busy: bool,
    error: Option<String>,
    users: Vec<PublicUser>,
    /// The server answered who its users are, or couldn't: "Who's
    /// watching?" shows its cards only then, all at once.
    users_known: bool,
    /// The user whose card gets the focus once the cards are shown.
    want_user: Option<String>,
    /// Whether each user (by id) may change their picture, as the server
    /// said when they came in use.
    may_change_picture: HashMap<String, bool>,
    /// The signed-in user's audio and subtitle settings, as the server said
    /// when they came in use and when a title was played.
    prefs: tracks::Prefs,
    /// What the viewer chose for a file (by its version's id, the title's
    /// own when it has only one) over those, kept while the app runs.
    tracks: HashMap<String, tracks::Override>,
    /// The version the viewer chose for a title (by id), as long.
    versions: HashMap<String, String>,
    /// Versions that are items of their own, by id, as the server has them:
    /// since Jellyfin 12, each keeps its own place.
    places: HashMap<String, Item>,
    /// The Account panel in front offers "Change picture": as known when
    /// it opened, so no row appears above the focused one.
    panel_picture: bool,
    /// The pictures of the bank, at their size on "Choose a picture",
    /// once it has been opened.
    bank: Vec<slint::Image>,
    /// Servers found on the network, the last time it was searched.
    found: Vec<Found>,
    /// The network is being searched.
    searching: bool,
    /// Counts the searches of the network: the answer of an older one is
    /// dropped.
    lan: u64,
    /// Servers (ids, or addresses of those found) that didn't answer.
    not_answering: HashSet<String>,
    /// The address of the server found that is being tried.
    trying: Option<String>,
    /// What was searched, the films and the shows, as the sections are.
    /// The server's libraries the app shows, as last heard.
    views: Vec<View>,
    /// The viewer was told this server has none the app can show.
    told_no_library: bool,
    /// One per section: each library's items, what was searched, and none
    /// for Account.
    libraries: Vec<Library>,
    /// What is searched; empty before the first search.
    query: String,
    /// The remote's key is held.
    held: bool,
    home: Home,
    /// Counts the sorts chosen: answers for an older one are dropped.
    sortings: u64,
    /// How each library is sorted, by its id.
    sorts: HashMap<String, sort::Sort>,
    /// How each library is filtered, by its id.
    filters: HashMap<String, filter::Filter>,
    /// The genres of a library (its id), as the server listed them last.
    genres: Option<(String, Vec<filter::Genre>)>,
    /// Counts the searches: answers to an older one are dropped.
    searches: u64,
    pages: Vec<Page>,
    posters: HashMap<String, Option<slint::Image>>,
    /// Their ids, oldest used first.
    poster_order: VecDeque<String>,
    /// The open page's poster at its size there: the title's id, the epoch
    /// it was asked in, and the poster once it is here.
    page_poster: Option<(String, u64, Option<slint::Image>)>,
    /// Posters the server couldn't give: asked again later, or at the
    /// next launch if it has none.
    posters_failed: Failures,
    /// Backdrops, shaded where the text sits, last shown last: going back
    /// to a title shows its own at once. At most `BACKDROPS_BYTES`.
    backdrops: VecDeque<(String, slint::Image)>,
    /// The backdrop on its way, and the epoch it was asked in.
    backdrop_asked: Option<(String, u64)>,
    /// Backdrops the server couldn't give, by title, as `posters_failed`.
    backdrops_failed: Failures,
    queue: Option<Arc<Workers>>,
    scroll: f32,
    /// The user name and address last typed, to correct rather than type
    /// again.
    typed_user: String,
    typed_server: String,
    /// The server offers sign-in with a code.
    codes: bool,
    over: Vec<Over>,
    /// Counts the addresses tried: the answer of an older one is dropped.
    attempt: u64,
    /// What the system keyboard open was asked for.
    typing: Option<Typing>,
    /// On screen: not under the player or the system keyboard.
    visible: bool,
    playing: Option<Playing>,
    /// Marks are being sent: another waits.
    marking: bool,
    /// A favorite is being saved: another waits.
    favoriting: bool,
    /// A title was chosen and its details are on their way: a second OK
    /// doesn't start it twice.
    starting: bool,
    tell: Option<(Sender<Job>, JoinHandle<()>)>,
    /// Counts the next episode down.
    ticker: slint::Timer,
    /// Home's backdrop: the title whose backdrop is wanted, the wait
    /// before asking for it, and the one on screen until it comes.
    backdrop_wanted: Option<String>,
    backdrop_rest: slint::Timer,
    /// Turns Home's featured titles.
    featured_timer: slint::Timer,
    backdrop_shown: Option<slint::Image>,
    m_tiles: Rc<VecModel<PosterTile>>,
    m_heads: Rc<VecModel<HomeHead>>,
    m_home: Rc<VecModel<HomeCard>>,
    m_rows: Rc<VecModel<SettingRow>>,
    m_buttons: Rc<VecModel<PageButton>>,
    m_shelf: Rc<VecModel<PosterTile>>,
    m_cards: Rc<VecModel<PickCard>>,
}

thread_local! {
    static JELLYFIN: RefCell<Option<Jellyfin>> = const { RefCell::new(None) };
}

fn with(f: impl FnOnce(&mut Jellyfin)) {
    JELLYFIN.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            f(s);
            s.sync();
        }
    });
}

/// Run `f` on the app's state from any thread (on the UI thread, later).
fn later(f: impl FnOnce(&mut Jellyfin) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with(f));
}

/// Redraw in `wait`: what failed to load is asked for again if it is
/// still on screen.
fn wake_in(wait: Duration) {
    slint::Timer::single_shot(wait, || with(|_| {}));
}

/// A tile's picture: here, on its way (the tile stays plain until it
/// is), or none to show (the tile shows its placeholder).
enum Picture {
    Here(slint::Image),
    Coming,
    Missing,
}

impl Picture {
    fn image(self) -> Option<slint::Image> {
        match self {
            Picture::Here(i) => Some(i),
            _ => None,
        }
    }

    /// `has-poster`, `poster` and `loading` of a `PosterTile`.
    fn tile(self) -> (bool, slint::Image, bool) {
        match self {
            Picture::Here(i) => (true, i, false),
            Picture::Coming => (false, Default::default(), true),
            Picture::Missing => (false, Default::default(), false),
        }
    }
}

fn update_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    for (i, item) in items.iter().enumerate() {
        if i < model.row_count() {
            if model.row_data(i).as_ref() != Some(item) {
                model.set_row_data(i, item.clone());
            }
        } else {
            model.push(item.clone());
        }
    }
    while model.row_count() > items.len() {
        model.remove(model.row_count() - 1);
    }
}

fn main() {
    let app = match system::start() {
        Ok(a) => a,
        Err(e) => {
            log::error!("{e}");
            std::process::exit(2);
        }
    };
    let ui = JellyfinWindow::new().expect("window");
    // The sandbox doesn't say the viewer's Reduce motion yet: animated.
    ui.set_reduce_motion(false);
    let scale = ui.window().scale_factor();
    ui.set_logo(logo(on_screen(LOGO, scale)));
    ui.set_logo_small(logo(on_screen(LOGO_SMALL, scale)));
    let m_tiles = Rc::new(VecModel::default());
    let m_rows = Rc::new(VecModel::default());
    let m_cards = Rc::new(VecModel::default());
    ui.set_pick_cards(ModelRc::from(m_cards.clone()));
    ui.set_tiles(ModelRc::from(m_tiles.clone()));
    let (m_heads, m_home) = (Rc::new(VecModel::default()), Rc::new(VecModel::default()));
    ui.set_home_heads(ModelRc::from(m_heads.clone()));
    ui.set_home_cards(ModelRc::from(m_home.clone()));
    ui.set_rows(ModelRc::from(m_rows.clone()));
    let (m_buttons, m_shelf) = (Rc::new(VecModel::default()), Rc::new(VecModel::default()));
    ui.set_page_buttons(ModelRc::from(m_buttons.clone()));
    ui.set_shelf(ModelRc::from(m_shelf.clone()));
    let private = session::private_store(app.local_storage());
    Session::migrate(app.data_dir(), &private);
    // Posters and stills were kept in the data folder before LocalStorage
    // and CacheStorage: fetched again where they belong now.
    for old in [playing::OLD_DIR, next_up::OLD_DIR] {
        let _ = std::fs::remove_dir_all(app.data_dir().join(old));
    }
    let _ = std::fs::remove_file(app.data_dir().join(views_cache::OLD_FILE));
    let jellyfin = Jellyfin {
        app: app.clone(),
        ui: ui.as_weak(),
        nav: Nav::default(),
        session: Session::load(&private),
        private,
        http: Client::default(),
        epoch: 0,
        busy: false,
        error: None,
        users: Vec::new(),
        users_known: false,
        want_user: None,
        may_change_picture: HashMap::new(),
        prefs: tracks::Prefs::default(),
        tracks: HashMap::new(),
        versions: HashMap::new(),
        places: HashMap::new(),
        panel_picture: false,
        bank: Vec::new(),
        found: Vec::new(),
        searching: false,
        lan: 0,
        not_answering: HashSet::new(),
        trying: None,
        views: Vec::new(),
        held: false,
        sortings: 0,
        home: Home::default(),
        sorts: sort::load(app.data_dir(), app.local_storage()),
        filters: filter::load(app.local_storage()),
        genres: None,
        told_no_library: false,
        libraries: no_libraries(),
        query: String::new(),
        searches: 0,
        pages: Vec::new(),
        posters: HashMap::new(),
        poster_order: VecDeque::new(),
        page_poster: None,
        posters_failed: Failures::default(),
        backdrops: VecDeque::new(),
        backdrop_asked: None,
        backdrops_failed: Failures::default(),
        queue: None,
        scroll: 0.0,
        typed_user: String::new(),
        typed_server: String::new(),
        codes: false,
        over: Vec::new(),
        attempt: 0,
        typing: None,
        visible: true,
        playing: None,
        starting: false,
        marking: false,
        favoriting: false,
        tell: None,
        ticker: slint::Timer::default(),
        backdrop_wanted: None,
        backdrop_rest: slint::Timer::default(),
        featured_timer: slint::Timer::default(),
        backdrop_shown: None,
        m_tiles,
        m_heads,
        m_home,
        m_rows,
        m_buttons,
        m_shelf,
        m_cards,
    };
    JELLYFIN.with(|s| *s.borrow_mut() = Some(jellyfin));
    with(|j| j.show_sections());
    app.on_event(|e| with(|j| j.event(e)));
    if system::headless() {
        // A made-up server for screenshots: never a real one.
        app.on_script_step(|step| {
            let mut known = false;
            with(|j| known = demo::step(j, step));
            known
        });
    }
    ui.show().expect("show");
    if let Err(e) = app.run() {
        log::error!("{e}");
    }
}

/// Jellyfin's logo, built into the program (assets/apps/README.md),
/// `size` pixels wide and high.
fn logo(size: u32) -> slint::Image {
    match image::load_from_memory(include_bytes!("../ui/jellyfin.png")) {
        Ok(i) => {
            let i = i.resize_exact(size, size, image::imageops::FilterType::CatmullRom).into_rgba8();
            slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(i.as_raw(), i.width(), i.height()))
        }
        Err(e) => {
            log::error!("the built-in logo is damaged: {e}");
            slint::Image::default()
        }
    }
}

/// Search, before the server's libraries are known.
fn no_libraries() -> Vec<Library> {
    vec![Library::default()]
}

/// What to check when a certificate is refused. Never plain HTTP: the
/// password would go in the clear.
const CERTIFICATE: &str = "Check this device's date and time, and the server's certificate.";

/// What went wrong, for the viewer.
fn explain(e: &Error) -> String {
    match e {
        Error::Status(401 | 403) => "The server refused access. Sign in again.".into(),
        Error::Status(s) => format!("The server answered with error {s}."),
        Error::Certificate => format!("The server's certificate isn't accepted. {CERTIFICATE}"),
        Error::Network(m) => format!("The server can't be reached: {m}."),
        Error::TooLarge => "The server's answer is too large.".into(),
    }
}

/// "1:02:03" or "2:03".
fn fmt_duration(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// No server to use at the address typed.
fn not_found(typed: &str, e: &Error) -> String {
    if *e == Error::Certificate {
        return format!("{typed} answers, but its certificate isn't accepted. {CERTIFICATE}");
    }
    let why = match e {
        Error::Network(_) => "Check the address, and that the server is on.".to_string(),
        e => format!("{e}."),
    };
    let local = api::candidates(typed).len() > 1 || typed.to_ascii_lowercase().starts_with("http");
    let http = if local { "" } else { " If it has no HTTPS, type http:// first." };
    format!("No Jellyfin server answers at {typed}. {why}{http}")
}

fn minutes(ms: u64) -> String {
    let m = (ms + 30_000) / 60_000;
    if m >= 60 {
        format!("{} h {:02} min", m / 60, m % 60)
    } else {
        format!("{} min", m.max(1))
    }
}

fn plural(n: u32, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// "S1 · E2 · Name" of an episode, else its name.
fn full_name(i: &Item) -> String {
    match (i.kind, i.parent_index_number, i.index_number) {
        (Kind::Episode, Some(s), Some(e)) => format!("S{s} · E{e} · {}", i.name),
        _ => i.name.clone(),
    }
}

/// An episode's line under its title: "12 Mar 2024 · 42 min · Watched".
fn episode_info(e: &Item) -> String {
    let mut d: Vec<String> = e.air_date().into_iter().collect();
    d.extend(e.runtime_ms().map(minutes));
    if e.resume_ms() > 0 {
        d.extend(e.runtime_ms().map(|t| format!("{} left", minutes(t.saturating_sub(e.resume_ms())))));
    } else if e.played() {
        d.push("Watched".into());
    }
    d.join(" · ")
}

/// An episode's label on a season's shelf: "E5 · Name", else its name.
fn episode_label(e: &Item) -> String {
    match e.index_number {
        Some(n) => format!("E{n} · {}", e.name),
        None => e.name.clone(),
    }
}

/// An episode's caption on a season's shelf: runtime (or what is left)
/// and air date.
fn episode_caption(e: &Item) -> String {
    let mut d = Vec::new();
    match (e.played(), e.resume_ms()) {
        (_, at) if at > 0 => d.extend(e.runtime_ms().map(|t| format!("{} left", minutes(t.saturating_sub(at))))),
        (true, _) => d.push("Watched".to_string()),
        _ => d.extend(e.runtime_ms().map(minutes)),
    }
    d.extend(e.air_date());
    d.join(" · ")
}

/// "2019 · 1 h 32 min · PG · ★ 7.8 · 87%".
fn details(i: &Item, more: Option<&Details>) -> String {
    let mut d = Vec::new();
    if i.kind == Kind::Episode && !i.series_name.is_empty() {
        d.push(i.series_name.clone());
    }
    d.extend(i.production_year.map(|y| y.to_string()));
    if matches!(i.kind, Kind::Movie | Kind::Episode) {
        d.extend(i.runtime_ms().map(minutes));
    }
    d.extend(i.official_rating.clone().filter(|r| !r.is_empty()));
    if let Some(more) = more {
        d.extend(title::ratings(more));
    }
    if let Some(n) = i.unplayed().filter(|n| *n > 0) {
        let what = if i.kind == Kind::BoxSet { "title" } else { "episode" };
        d.push(format!("{} to watch", plural(n, what)));
    }
    if i.played() {
        d.push("Watched".into());
    }
    d.join(" · ")
}

/// `length` logical pixels in the screen's pixels.
fn on_screen(length: u32, scale: f32) -> u32 {
    ((length as f32 * scale).round() as u32).max(1)
}

/// What the teller's thread is given.
enum Job {
    Tell(Told),
    /// Tell the places kept from earlier, if the server hears now.
    Flush(Api),
}

/// What is watched, told to the server in order on a thread of its own.
/// A stop that can't be told is kept (`unsent`) and told later.
fn teller(store: matte_storage::LocalStorage) -> Option<(Sender<Job>, JoinHandle<()>)> {
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    let spawned = std::thread::Builder::new().name("jellyfin".into()).spawn(move || {
        for job in rx {
            let t = match job {
                Job::Tell(t) => t,
                Job::Flush(api) => {
                    flush(&store, &api);
                    continue;
                }
            };
            let tell = || t.api.report(t.what, &t.id, &t.source, &t.session, t.position_ms, t.paused);
            let mut r = tell();
            let (server, user) = (t.api.url.clone(), t.api.user_id().to_string());
            if r.is_err() && t.what == Report::Stopped {
                // The one that keeps the place: kept at once (the app may be
                // closing), then tried again.
                let at = unsent::now();
                let u = unsent::Unsent {
                    server: server.clone(),
                    user: user.clone(),
                    id: t.id.clone(),
                    source: t.source.clone(),
                    session: t.session.clone(),
                    position_ms: t.position_ms,
                    at,
                };
                unsent::keep(&store, u);
                std::thread::sleep(Duration::from_secs(2));
                r = tell();
                if r.is_ok() {
                    unsent::remove(&store, &server, &user, &t.id);
                }
            }
            match r {
                Ok(()) => {
                    log::info!("jellyfin: told {:?} at {} ms", t.what, t.position_ms);
                    flush(&store, &t.api);
                }
                Err(e) => log::warn!("jellyfin: can't tell the server {:?}: {e}", t.what),
            }
            if t.what == Report::Stopped {
                // Its place, as the server has it now: the title's, and the
                // version's own.
                let item = t.api.item(&t.id).ok();
                let version = if t.source != t.id { t.api.item(&t.source).ok() } else { None };
                later(move |j| {
                    // Ids of another server may be the same.
                    if j.api().is_some_and(|a| a.same_session(&t.api)) {
                        if let Some(v) = version {
                            j.place_known(v);
                        }
                        if let Some(i) = item {
                            j.item_changed(i);
                        }
                    }
                });
            }
        }
    });
    match spawned {
        Ok(h) => Some((tx, h)),
        Err(e) => {
            log::error!("jellyfin: {e}");
            None
        }
    }
}

/// Tell `api`'s server the places it missed, unless the title was played
/// again since (on another device): the server's is newer then.
fn flush(store: &matte_storage::LocalStorage, api: &Api) {
    let kept = unsent::take(store, &api.url, api.user_id(), unsent::now());
    let mut back = vec![];
    for (i, u) in kept.iter().enumerate() {
        match api.item(&u.id) {
            Ok(item) if item.last_played_s().is_some_and(|s| s > u.at) => log::info!("jellyfin: {} was played since, its old place dropped", u.id),
            // Gone from the server.
            Err(Error::Status(404)) => {}
            Err(e) => {
                log::info!("jellyfin: places not told yet: {e}");
                back.extend(kept[i..].iter().cloned());
                break;
            }
            Ok(_) => match api.report(Report::Stopped, &u.id, if u.source.is_empty() { &u.id } else { &u.source }, &u.session, u.position_ms, true) {
                Ok(()) => log::info!("jellyfin: told a missed stop at {} ms", u.position_ms),
                Err(e) => {
                    log::info!("jellyfin: places not told yet: {e}");
                    back.extend(kept[i..].iter().cloned());
                    break;
                }
            },
        }
    }
    unsent::put_back(store, back);
}

impl Jellyfin {
    /// `size` in the screen's pixels.
    fn on_screen(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let scale = self.ui.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
        (on_screen(w, scale), on_screen(h, scale))
    }

    fn api(&self) -> Option<Api> {
        let s = self.session.server()?;
        Some(Api::new(self.http.clone(), &s.url, &self.session.device_id, self.session.user().cloned()))
    }

    fn place(&self) -> Place {
        if self.picker().is_some() {
            Place::Pick
        } else if !self.over.is_empty() {
            Place::Over
        } else if self.pages.is_empty() {
            Place::Library
        } else {
            Place::Page
        }
    }

    /// The picker in front, if one is: over something, or with no server
    /// or no user in use.
    fn picker(&self) -> Option<Picker> {
        match self.over.last() {
            Some(Over::Servers) => Some(Picker::Servers),
            Some(Over::Users) => Some(Picker::Users),
            Some(Over::Pictures) => Some(Picker::Pictures),
            Some(_) => None,
            None if self.session.server().is_none() => Some(Picker::Servers),
            None if self.session.user().is_none() => Some(Picker::Users),
            None => None,
        }
    }

    fn code(&self) -> Option<&Code> {
        match self.over.last() {
            Some(Over::Code(c)) => Some(c),
            _ => None,
        }
    }

    /// An address is asked for: a server to add.
    fn addressing(&self) -> bool {
        matches!(self.over.last(), Some(Over::Add))
    }

    /// Nothing of the last server or user is shown any more.
    fn forget(&mut self) {
        self.epoch += 1;
        self.busy = false;
        // A title's details asked for before are dropped with the rest.
        self.starting = false;
        self.error = None;
        self.users.clear();
        self.users_known = false;
        self.want_user = None;
        self.trying = None;
        self.codes = false;
        self.over.clear();
        // Another user's settings and choices aren't this one's.
        self.prefs = tracks::Prefs::default();
        self.tracks.clear();
        self.versions.clear();
        self.places.clear();
        self.attempt += 1;
        self.views.clear();
        self.home = Home::default();
        self.told_no_library = false;
        self.libraries = no_libraries();
        self.nav.sections = 1;
        self.query.clear();
        self.pages.clear();
        self.posters.clear();
        self.poster_order.clear();
        self.posters_failed.clear();
        self.backdrops.clear();
        (self.backdrop_asked, self.backdrop_wanted, self.backdrop_shown) = (None, None, None);
        self.backdrops_failed.clear();
        self.scroll = 0.0;
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::Open(intent) => {
                self.launched();
                let Intent::Uri(uri) = intent else { return };
                // A card of Home's Next up row, or Watch on a featured
                // title: play it, or open the show.
                if let Some(id) = next_up::item_of(&uri) {
                    self.open_id(id.to_string());
                } else if let Some(title) = tmdb::parse(&uri) {
                    // Another app's title, by its TMDB id.
                    self.open_tmdb(title);
                }
            }
            // The sandbox doesn't say whether a key is held: one step each.
            Event::Action(action) => self.action(action),
            Event::Text(text) => {
                if let (Some(what), Some(text)) = (self.typing.take(), text) {
                    self.typed(what, text);
                }
            }
            Event::Playback(p) => match p.kind {
                player::EventKind::Progress => self.progress(p),
                player::EventKind::Ended => self.ended(p),
            },
            Event::Stop => self.stopping(),
            Event::Visible(v) => {
                self.visible = v;
                // Asleep, or Home: nothing starts on a screen nobody sees.
                if !v {
                    self.cancel_next();
                }
            }
        }
    }

    fn action(&mut self, action: Action) {
        let c = self.counts();
        for step in self.nav.handle(action, &c) {
            match step {
                Step::Moved => {}
                Step::Exit => self.app.close(),
                Step::Do(e) => self.effect(e),
            }
        }
        // A jump lasts while the viewer waits on the rail.
        if !self.nav.on_rail || self.place() != Place::Library {
            self.libraries.iter_mut().for_each(|l| l.want = None);
        }
        self.reconcile();
    }

    // -------------------------------------------------------- requests ----

    /// Run `ask` on a worker thread and hand its answer to `then`, unless
    /// the viewer has moved on meanwhile.
    fn ask<T: Send + 'static>(
        &mut self,
        ask: impl FnOnce(Api) -> Result<T, Error> + Send + 'static,
        then: impl FnOnce(&mut Jellyfin, Result<T, Error>) + Send + 'static,
    ) {
        let Some(api) = self.api() else { return };
        if system::headless() {
            // Screenshots and tests never reach a server: the script's
            // made-up data stands in (`demo`).
            log::info!("jellyfin: headless, no request to {}", api.url);
            // Nothing will answer: nothing is waited for.
            self.busy = false;
            return;
        }
        let epoch = self.epoch;
        let user = self.session.user().map(|u| u.id.clone());
        std::thread::spawn(move || {
            let r = ask(api);
            later(move |j| {
                if j.epoch != epoch {
                    return;
                }
                match (user, &r) {
                    // Asked for someone no longer watching: nothing to do.
                    (Some(id), Err(Error::Status(401))) => {
                        if j.session.user().is_some_and(|u| u.id == id) {
                            j.refused(&id);
                        }
                    }
                    _ => then(j, r),
                }
            });
        });
    }

    /// The server turned `id`'s token down: they stay listed, to sign in
    /// again, and "Who's watching?" is shown.
    fn refused(&mut self, id: &str) {
        let name = self.session.user().map(|u| u.name.clone()).unwrap_or_default();
        log::info!("jellyfin: the server refused the token");
        self.forget();
        let next = session::on_refused(&mut self.session, id);
        self.save();
        self.nav.reset();
        // Home's rows were this account's.
        self.app.unpublish(next_up::CHANNEL);
        next_up::forget(self.app.local_storage());
        self.app.unpublish(featured::CHANNEL);
        featured::forget(self.app.local_storage());
        self.app.flash(format!("Sign in again, {name}"), Tone::Info);
        match next {
            // Asked which server at launch: that first, their card waits.
            Launch::PickServer => self.open_over(Over::Servers),
            _ => {
                self.load_users();
                self.focus_user(id);
            }
        }
    }

    /// The card of the user `id` has the focus, now or once the cards
    /// are shown.
    fn focus_user(&mut self, id: &str) {
        self.want_user = Some(id.to_string());
        if self.users_known {
            self.users_shown();
        }
    }

    /// "Who's watching?"'s cards are shown: the one wanted focused.
    fn users_shown(&mut self) {
        self.users_known = true;
        // Not in front (the server didn't answer: its servers are): kept
        // for when it is.
        if self.picker() != Some(Picker::Users) {
            return;
        }
        if let Some(id) = self.want_user.take() {
            let at = self.cards().iter().position(|c| matches!(&c.open, pick::Open::User { id: k, .. } if *k == id));
            self.nav.row = at.unwrap_or(0);
        }
    }

    /// "Who's watching?" over the library, the last one focused.
    fn ask_who(&mut self) {
        self.open_over(Over::Users);
        self.load_users();
        if let Some(id) = self.session.server().and_then(|s| s.last_user.clone()) {
            self.focus_user(&id);
        }
    }

    fn save(&mut self) {
        if let Err(e) = self.session.save(&self.private) {
            log::error!("jellyfin: can't save the session: {e}");
            self.app.notify("Jellyfin couldn't save your sign-in. Try again.", Tone::Warning);
        }
    }

    /// The app has started: a fresh look at the server.
    fn launched(&mut self) {
        self.epoch += 1;
        // Pictures on their way are dropped with the rest: asked again when
        // on screen. Those that failed get another try.
        self.posters.retain(|_, p| p.is_some());
        let posters = &self.posters;
        self.poster_order.retain(|k| posters.contains_key(k));
        self.posters_failed.clear();
        self.backdrops_failed.clear();
        // Home's is wanted again: the one shown stays until it is here.
        self.backdrop_wanted = None;
        // Answers of before are dropped: Home is asked again, showing what
        // it had meanwhile.
        (self.home.loading, self.home.loaded, self.home.stale) = (false, false, false);
        self.busy = false;
        // A title's details asked for before are dropped with the rest.
        self.starting = false;
        self.error = None;
        self.over.clear();
        self.attempt += 1;
        self.pages.clear();
        self.scroll = 0.0;
        self.libraries.iter_mut().for_each(|l| *l = Library::default());
        self.query.clear();
        self.nav.launch();
        match self.picker() {
            Some(Picker::Servers) => self.discover(),
            Some(Picker::Users) => self.load_users(),
            Some(Picker::Pictures) => {}
            None => {
                self.load_account();
                self.load_views();
                self.load_section();
                self.refresh_home_rows();
                // Asked at launch: the last one used stays under it.
                match self.session.launch() {
                    Launch::PickServer => self.open_over(Over::Servers),
                    Launch::PickUser => self.ask_who(),
                    Launch::Ready => {}
                }
            }
        }
    }

    /// The libraries kept from last time, at once, then the server's.
    fn load_views(&mut self) {
        if self.views.is_empty() {
            let cached = self.views_key().and_then(|k| views_cache::load(self.app.cache_storage(), &k));
            // Home at least, at once.
            self.set_views(cached.unwrap_or_default());
        }
        self.ask(
            |api| api.views(),
            |j, r| match r {
                Err(e) => j.views_failed(e),
                Ok(v) => {
                    if let Some(s) = j.session.server() {
                        j.not_answering.remove(&s.id);
                    }
                    if let Some(k) = j.views_key() {
                        views_cache::save(j.app.cache_storage(), &k, &v);
                    }
                    if v.is_empty() && !std::mem::replace(&mut j.told_no_library, true) {
                        j.app.notify("This server has no film or show library Jellyfin can show here. Search still works.", Tone::Info);
                    }
                    j.set_views(v);
                    j.identify();
                    // The server answers: the places it missed, if any.
                    if let Some(api) = j.api() {
                        j.teller_job(Job::Flush(api));
                    }
                }
            },
        );
    }

    /// The libraries couldn't be listed.
    fn views_failed(&mut self, e: Error) {
        match e {
            // No answer, nothing to show: another server, or this one again.
            e @ (Error::Network(_) | Error::Certificate) if self.views.len() <= 1 => self.unreachable(&e),
            // No answer, but the libraries of last time are on screen: they
            // stay, and its card says so in the picker.
            e @ (Error::Network(_) | Error::Certificate) => {
                if let Some(s) = self.session.server() {
                    self.not_answering.insert(s.id.clone());
                }
                log::warn!("jellyfin: libraries: {}", explain(&e));
            }
            // Search and Account still work; the libraries come back
            // with the next start.
            e if self.views.len() <= 1 => self.app.notify(format!("Jellyfin couldn't list your libraries. {}", explain(&e)), Tone::Warning),
            e => log::warn!("jellyfin: libraries: {}", explain(&e)),
        }
    }

    /// Whose libraries: they differ by server and user.
    fn views_key(&self) -> Option<String> {
        Some(format!("{} {}", self.session.server()?.url, self.session.user()?.id))
    }

    /// The sections become `views`, then Search. What was
    /// loaded of a library still listed is kept, and so is the focus on it.
    fn set_views(&mut self, server: Vec<View>) {
        let views: Vec<View> = std::iter::once(View::home()).chain(server).collect();
        if views == self.views && self.libraries.len() == views.len() + 1 {
            return;
        }
        let first = self.views.is_empty();
        let on_search = self.nav.on_search();
        let focused = self.views.get(self.nav.section).map(|v| v.id.clone());
        let mut libs = std::mem::take(&mut self.libraries);
        let searched = if libs.len() == self.views.len() + 1 { libs.remove(self.views.len()) } else { Library::default() };
        let mut old: HashMap<String, Library> = self.views.iter().map(|v| v.id.clone()).zip(libs).collect();
        self.libraries = views.iter().map(|v| old.remove(&v.id).unwrap_or_default()).collect();
        self.libraries.push(searched);
        let n = views.len();
        // The same section stays focused: a library by its id, Search and
        // Account at the end. The first time, the first library, unless the
        // viewer is already busy elsewhere.
        // None: the focused library is gone, or this is the first list.
        let kept = match focused {
            Some(id) => views.iter().position(|v| v.id == id),
            None if first && !self.nav.in_content => None,
            None if on_search => Some(n),
            None => None,
        };
        self.views = views;
        self.nav.sections = n + 1;
        match kept {
            // The same section, maybe elsewhere in the list: where the
            // viewer was in it stays.
            Some(s) => self.nav.section = s,
            None => (self.nav.section, self.nav.item, self.nav.in_content, self.nav.on_bar) = (0, 0, false, false),
        }
        self.show_sections();
        // Home has a row per library.
        if self.home.loaded || self.home.loading {
            self.load_home();
        }
        self.load_section();
    }

    /// The letter rail, when the library in front is sorted by name: the
    /// focused poster's letter.
    fn rail(&self) -> Option<usize> {
        let l = self.libraries.get(self.nav.section)?;
        self.library_view()?;
        // A single row needs no letters to jump through.
        if self.place() != Place::Library || self.sort().by != sort::By::Name || l.total.max(l.items.len()) <= COLUMNS {
            return None;
        }
        Some(l.items.get(self.nav.item).map(|i| sort::item_letter(&i.sort_name, &i.name)).unwrap_or(0))
    }

    /// OK on letter `i` of the rail: its first title, once loaded that far.
    fn jump(&mut self, i: usize) {
        let Some(view) = self.library_view().cloned() else { return };
        let (descending, sortings, filter) = (self.sort().descending, self.sortings, self.filter());
        let id = view.id.clone();
        self.ask(
            move |api| api.letter_index(&view, i, descending, &filter),
            move |j, r| match r {
                Ok(at) => {
                    let Some(s) = j.views.iter().position(|v| v.id == id) else { return };
                    // Still on that letter, there: else it was given up.
                    if s != j.nav.section || !j.nav.on_rail || j.nav.letter != i || j.sortings != sortings {
                        return;
                    }
                    let Some(l) = j.libraries.get_mut(s) else { return };
                    l.want = Some(at);
                    j.landed();
                    j.load_section();
                    j.sync();
                }
                Err(e) => j.app.notify(explain(&e), Tone::Info),
            },
        );
    }

    /// A jump's title is loaded: the focus goes to it.
    fn landed(&mut self) {
        let Some(l) = self.libraries.get_mut(self.nav.section) else { return };
        let Some(at) = l.want else { return };
        let end = l.next.is_some_and(|n| n >= l.total);
        if at < l.items.len() || end && !l.loading {
            l.want = None;
            if !l.items.is_empty() {
                (self.nav.item, self.nav.on_rail) = (at.min(l.items.len() - 1), false);
            }
        }
    }

    /// The library in front: not Home, Search or Account.
    fn library_view(&self) -> Option<&View> {
        self.views.get(self.nav.section).filter(|v| v.kind != ViewKind::Home)
    }

    fn on_home(&self) -> bool {
        self.views.get(self.nav.section).is_some_and(|v| v.kind == ViewKind::Home)
    }

    /// The genres of the library in front, asked again (those known stay
    /// listed meanwhile).
    fn load_genres(&mut self) {
        let Some(view) = self.library_view().cloned() else { return };
        if system::headless() {
            self.genres = Some((view.id, demo::genres()));
            return;
        }
        self.ask(
            {
                let view = view.clone();
                move |api| api.genres(&view)
            },
            move |j, r| match r {
                Ok(list) => {
                    j.genres = Some((view.id, list));
                    // Focus on the genre in use.
                    if matches!(j.over.last(), Some(Over::Genre)) {
                        let at = j.filter().genre.and_then(|g| j.genres.as_ref().and_then(|(_, l)| l.iter().position(|x| x.id == g.id)));
                        j.nav.row = at.map_or(0, |i| i + 1);
                    }
                }
                Err(e) => j.app.notify(explain(&e), Tone::Info),
            },
        );
    }

    /// How the library in front is sorted.
    fn sort(&self) -> sort::Sort {
        self.library_view().and_then(|v| self.sorts.get(&v.id)).copied().unwrap_or_default()
    }

    /// How the library in front is filtered.
    fn filter(&self) -> filter::Filter {
        let Some(v) = self.library_view() else { return Default::default() };
        self.filters.get(&v.id).cloned().unwrap_or_default().only(v.kind)
    }

    /// Home's rows again; what it shows stays until they come.
    fn load_home(&mut self) {
        if self.session.user().is_none() {
            return;
        }
        if self.home.loading {
            self.home.stale = true;
            return;
        }
        (self.home.loading, self.home.asked) = (true, Some(Instant::now()));
        self.ask(
            move |api| {
                // A part that fails is only left out; Home fails if all do.
                let mut failed = None;
                let mut featured = Vec::new();
                match api.featured(FEATURED) {
                    Ok(l) => featured = l.items.into_iter().filter(|i| i.has_backdrop()).collect(),
                    Err(e) => {
                        log::info!("jellyfin: Home, featured: {}", explain(&e));
                        failed = Some(e);
                    }
                }
                // Left in the middle first (films too), then what comes
                // next: one card a show.
                let mut up: Vec<Item> = Vec::new();
                for r in [api.resume(NEXT_UP), api.next_up_unstarted(NEXT_UP)] {
                    match r {
                        Ok(l) => {
                            for i in l.items {
                                if i.series_id.is_empty() || !up.iter().any(|u| u.series_id == i.series_id) {
                                    up.push(i);
                                }
                            }
                        }
                        Err(e) => {
                            log::info!("jellyfin: Home, Next up: {}", explain(&e));
                            failed = Some(e);
                        }
                    }
                }
                up.truncate(NEXT_UP);
                let favorites = match api.favorites(FAVORITES) {
                    Ok(l) => l.items,
                    Err(e) => {
                        log::info!("jellyfin: Home, favorites: {}", explain(&e));
                        failed = Some(e);
                        Vec::new()
                    }
                };
                let rows = vec![
                    Shelf { title: String::new(), kind: ShelfKind::Featured, items: featured },
                    Shelf { title: "Continue watching".into(), kind: ShelfKind::NextUp, items: up },
                    Shelf { title: "Favorites".into(), kind: ShelfKind::Favorites, items: favorites },
                ];
                match failed {
                    Some(e) if rows.iter().all(|r| r.items.is_empty()) => Err(e),
                    _ => Ok(rows),
                }
            },
            |j, r| {
                j.home.loading = false;
                match r {
                    Ok(rows) => {
                        let rows: Vec<Shelf> = rows.into_iter().filter(|r| !r.items.is_empty()).collect();
                        // Focus stays on the same row, by name, and each row
                        // on its card, though rows came or went.
                        let titles: Vec<&str> = j.home.rows.iter().map(|r| r.title.as_str()).collect();
                        let cols: HashMap<&str, usize> = titles.iter().copied().zip(j.nav.home_cols.iter().copied()).collect();
                        let focused = titles.get(j.nav.home_row).copied();
                        let row = focused.and_then(|t| rows.iter().position(|r| r.title == t)).unwrap_or(0);
                        let new_cols: Vec<usize> = rows.iter().map(|r| cols.get(r.title.as_str()).copied().unwrap_or(0)).collect();
                        (j.nav.home_row, j.nav.home_cols) = (row, new_cols);
                        j.home.rows = rows;
                        j.home.loaded = true;
                    }
                    Err(e) if !j.home.loaded => {
                        j.home.loaded = true;
                        j.app.notify(format!("Jellyfin couldn't fetch Home. {}", explain(&e)), Tone::Info);
                    }
                    Err(e) => log::warn!("jellyfin: Home: {}", explain(&e)),
                }
                if std::mem::take(&mut j.home.stale) {
                    j.load_home();
                }
            },
        );
    }

    /// OK on a card of Home.
    fn home_open(&mut self, row: usize, col: usize) {
        // Search's rows: a film, show, episode, person or collection opens
        // its page.
        if self.nav.on_search() {
            let rows = self.found_rows();
            let item = results::flat(&rows, row, col).and_then(|i| self.libraries.get(self.nav.section)?.items.get(i)).cloned();
            if let Some(item) = item {
                self.open(item, String::new());
            }
            return;
        }
        let Some(s) = self.home.rows.get(row) else { return };
        let Some(item) = s.items.get(col).cloned() else { return };
        // Watch as on the system's Home: a film plays, a show opens.
        match s.kind {
            ShelfKind::Featured if item.kind != Kind::Movie => self.open(item, String::new()),
            ShelfKind::Favorites if item.kind != Kind::Movie => self.open(item, String::new()),
            ShelfKind::Featured | ShelfKind::NextUp | ShelfKind::Favorites => {
                let at = item.resume_ms();
                self.play(item, at);
            }
        }
    }

    /// The library in front, sorted by `by` (again: the other way round),
    /// from its first poster.
    fn sorted(&mut self, by: sort::By) {
        let Some(id) = self.library_view().map(|v| v.id.clone()) else { return };
        let s = self.sort().chosen(by);
        self.sorts.insert(id, s);
        sort::save(self.app.local_storage(), &self.sorts);
        self.reload();
    }

    /// The library in front, filtered as `f` says, from its first poster.
    fn filtered(&mut self, f: filter::Filter) {
        let Some(id) = self.library_view().map(|v| v.id.clone()) else { return };
        if self.filter() == f {
            return;
        }
        self.filters.insert(id, f);
        filter::save(self.app.local_storage(), &self.filters);
        self.reload();
    }

    /// The library in front asked again from its first poster, as it is
    /// now sorted and filtered.
    fn reload(&mut self) {
        self.sortings += 1;
        if let Some(l) = self.libraries.get_mut(self.nav.section) {
            *l = Library::default();
        }
        (self.nav.item, self.scroll) = (0, 0.0);
        self.load_section();
        if system::headless() {
            demo::serve(self);
        }
    }

    /// The tabs: the libraries, then Search.
    fn show_sections(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let icons = ui.global::<Icons>();
        let mut sections: Vec<NavEntry> = self
            .views
            .iter()
            .map(|v| NavEntry {
                label: v.name.as_str().into(),
                icon: match v.kind {
                    ViewKind::Home => icons.get_play(),
                    ViewKind::Films => icons.get_film(),
                    ViewKind::Shows => icons.get_tv(),
                    ViewKind::Collections => icons.get_folder(),
                    ViewKind::Mixed => icons.get_grid(),
                },
            })
            .collect();
        sections.push(NavEntry { label: SEARCH.into(), icon: icons.get_search() });
        ui.set_sections(ModelRc::new(VecModel::from(sections)));
    }

    fn load_users(&mut self) {
        self.busy = true;
        self.error = None;
        self.users_known = false;
        if system::headless() {
            // Nothing will answer: those saved are shown, as when the
            // server can't be reached.
            self.users_shown();
        }
        self.ask(
            |api| api.public_users().map(|u| (u, api.quick_connect_enabled().unwrap_or(false))),
            |j, r| {
                j.busy = false;
                let id = j.session.server().map(|s| s.id.clone()).unwrap_or_default();
                match r {
                    Ok((u, codes)) => {
                        if j.session.pictures(&u) {
                            j.save();
                        }
                        (j.users, j.codes) = (u, codes);
                        j.not_answering.remove(&id);
                        j.identify();
                    }
                    Err(e @ Error::Status(_)) => j.error = Some(explain(&e)),
                    Err(e) => j.not_answering_now(id, explain(&e)),
                }
                // Those saved at least, whatever the answer.
                j.users_shown();
            },
        );
    }

    /// A server saved by 0.4.x answered: its id, asked at its saved
    /// address (never moved, its sign-ins kept), and its users' pictures,
    /// which weren't kept either.
    fn identify(&mut self) {
        let Some(old) = self.session.server().filter(|s| s.unidentified()).map(|s| s.id.clone()) else { return };
        self.ask(
            |api| api.server().map(|s| (s, api.public_users().unwrap_or_default())),
            move |j, r| match r {
                Ok((server, users)) => {
                    if j.session.identify(&old, &server.id) {
                        j.not_answering.remove(&old);
                    }
                    j.session.pictures(&users);
                    j.save();
                }
                Err(e) => log::info!("jellyfin: the server's id: {e}"),
            },
        );
    }

    /// The first page of the section in front, or the next one when focus
    /// nears the end of what is loaded.
    fn load_section(&mut self) {
        if self.on_home() {
            if !self.home.loaded {
                self.load_home();
            }
            return;
        }
        let section = self.nav.section;
        let item = self.nav.item;
        let searching = self.nav.on_search();
        let query = searching.then(|| self.query.clone());
        let view = self.views.get(section).cloned();
        if !searching && view.is_none() {
            return;
        }
        if query.as_ref().is_some_and(String::is_empty) {
            return;
        }
        let search = self.searches;
        let Some(l) = self.libraries.get_mut(section) else { return };
        let start = l.next.unwrap_or(0);
        if l.loading || l.error.is_some() || l.next.is_some_and(|n| n >= l.total) {
            return;
        }
        if l.next.is_some() && item.max(l.want.unwrap_or(0)) + 4 * COLUMNS < l.items.len() {
            return;
        }
        l.loading = true;
        // On the way to a letter: all the way in one go.
        let limit = l.want.map_or(PAGE, |w| (w + 4 * COLUMNS).saturating_sub(start).clamp(PAGE, JUMP_MAX));
        let id = view.as_ref().map(|v| v.id.clone());
        let (sort, sortings, filter) = (self.sort(), self.sortings, self.filter());
        self.ask(
            move |api| match (query, view) {
                (Some(q), _) => api.search(&q),
                (None, Some(v)) => api.library(&v, start, limit, sort, &filter),
                (None, None) => Ok(Items::default()),
            },
            move |j, r| {
                // The search, or the library, asked for.
                // Where it is now: the sections may have moved meanwhile.
                // A library sorted otherwise since waits for its new answer.
                let section = if searching {
                    if j.searches != search {
                        return;
                    }
                    j.nav.search()
                } else {
                    if j.sortings != sortings {
                        return;
                    }
                    match j.views.iter().position(|v| Some(&v.id) == id.as_ref()) {
                        Some(i) => i,
                        None => return,
                    }
                };
                let Some(l) = j.libraries.get_mut(section) else { return };
                l.loading = false;
                match r {
                    Ok(Items { items, received, total }) => {
                        if searching && start == 0 {
                            // How many, never what was typed.
                            log::info!("jellyfin: search: {} found", items.len());
                        }
                        l.next = Some(start + received);
                        l.found = Some(total);
                        // An empty page ends the list whatever the total says;
                        // shuffled, one page: the next would be shuffled anew.
                        l.total = if received == 0 {
                            start
                        } else if sort.by == sort::By::Random && !searching {
                            start + received
                        } else {
                            total
                        };
                        // Shuffled pages may list a title twice.
                        let have: std::collections::HashSet<String> = l.items.iter().map(|i| i.id.clone()).collect();
                        l.items.extend(items.into_iter().filter(|i| !have.contains(&i.id)));
                        // The first results of a search: the focus goes to them.
                        let found = searching && start == 0 && !l.items.is_empty();
                        if found && j.nav.on_search() && j.nav.on_bar {
                            (j.nav.on_bar, j.nav.item) = (false, 0);
                        }
                        // On the way to a letter of the rail: further.
                        if l.want.is_some() && section == j.nav.section && j.nav.on_rail && j.place() == Place::Library {
                            j.landed();
                            j.load_section();
                            j.sync();
                        }
                    }
                    Err(e) => {
                        let why = explain(&e);
                        l.error = Some(why.clone());
                        l.want = None;
                        // The list itself has no room to say so.
                        if !l.items.is_empty() {
                            j.app.notify(why, Tone::Info);
                        }
                    }
                }
            },
        );
    }

    /// After every action: load what focus is getting close to, again if it
    /// failed.
    fn reconcile(&mut self) {
        if self.place() == Place::Library {
            if let Some(l) = self.libraries.get_mut(self.nav.section) {
                l.error = None;
            }
            self.load_section();
        }
    }

    // ----------------------------------------------------------- setup ----

    /// Try the address `typed`, or that of a server found `on_lan`.
    fn connect(&mut self, typed: &str, on_lan: bool) {
        self.typed_server = typed.trim().to_string();
        let candidates = api::candidates(typed);
        if candidates.is_empty() {
            return self.not_connected("That isn't an address. It looks like 192.168.1.20:8096 or jellyfin.example.com.".into());
        }
        self.busy = true;
        self.error = None;
        self.attempt += 1;
        if system::headless() {
            log::info!("jellyfin: headless, no server tried");
            return;
        }
        let (http, device, attempt) = (self.http.clone(), self.session.device_id.clone(), self.attempt);
        std::thread::spawn(move || {
            let mut last = None;
            let mut found = None;
            for url in candidates {
                match Api::new(http.clone(), &url, &device, None).server() {
                    Ok(s) => {
                        found = Some(s);
                        break;
                    }
                    Err(e) => {
                        log::info!("jellyfin: {url}: {e}");
                        // A refused certificate says more than the silence
                        // of the addresses tried after it.
                        if last != Some(Error::Certificate) {
                            last = Some(e);
                        }
                    }
                }
            }
            later(move |j| {
                if j.attempt != attempt {
                    return;
                }
                j.busy = false;
                match (found, last) {
                    (Some(server), _) => j.connected(server, on_lan),
                    (None, Some(e)) => j.not_connected(not_found(&j.typed_server, &e)),
                    (None, None) => {}
                }
            });
        });
    }

    /// A server answered. One found `on_lan` is untrusted: if it
    /// claims a saved server's id, that one opens at its saved address.
    /// Only an address typed moves a saved server.
    fn connected(&mut self, server: Server, on_lan: bool) {
        log::info!("jellyfin: server {} at {}", server.name, server.url);
        self.not_answering.remove(&server.url);
        self.not_answering.remove(&server.id);
        self.session_changed();
        if !on_lan {
            self.session.add_server(server);
            return self.show_server();
        }
        match self.session.add_found(server) {
            None => self.show_server(),
            Some(id) => {
                log::warn!("jellyfin: a server found on the network claims the id of {id}, saved elsewhere");
                self.use_server(&id);
                let title = self.session.server().map(|s| s.title().to_string()).unwrap_or_default();
                self.app.flash(format!("Opened {title} at its saved address"), Tone::Info);
            }
        }
    }

    /// No server answered at the address tried: a server found is marked,
    /// one typed on a picker is corrected as before.
    fn not_connected(&mut self, why: String) {
        if let Some(url) = self.trying.take() {
            self.not_answering.insert(url);
        } else if self.place() == Place::Pick {
            let typed = self.typed_server.clone();
            self.open_over(Over::Add);
            self.typed_server = typed;
        }
        self.error = Some(why);
    }

    /// The server in use didn't answer: marked, and the servers to choose
    /// from shown with why, unless they are.
    fn not_answering_now(&mut self, id: String, why: String) {
        let title = self.session.server().map(|s| s.title().to_string()).unwrap_or_default();
        self.not_answering.insert(id);
        if self.picker() == Some(Picker::Users) {
            self.open_over(Over::Servers);
        }
        self.error = Some(format!("{title} is not answering. {why}"));
    }

    /// The server in use didn't answer (`e`): "Choose your server", with
    /// why; choosing it again retries.
    fn unreachable(&mut self, e: &Error) {
        let id = self.session.server().map(|s| s.id.clone()).unwrap_or_default();
        if self.picker() != Some(Picker::Servers) {
            self.open_over(Over::Servers);
        }
        self.not_answering_now(id, explain(e));
    }

    /// Use the server `id`, as it was left; the one in use stays signed in.
    fn use_server(&mut self, id: &str) {
        self.session_changed();
        self.session.use_server(id);
        self.show_server();
        // Who's watching, when asked and several are signed in.
        if self.session.user().is_some() && self.session.ask_who() {
            self.ask_who();
        }
    }

    /// Listen for servers on the network, for "Choose your server".
    fn discover(&mut self) {
        // Headless: the demo's are found (`demo`), the network never asked.
        if system::headless() {
            return;
        }
        self.lan += 1;
        self.searching = true;
        let lan = self.lan;
        std::thread::spawn(move || {
            let found = discovery::search(DISCOVERY_WAIT);
            later(move |j| {
                if j.lan != lan {
                    return;
                }
                j.searching = false;
                // Closed meanwhile: nobody waits for them.
                if j.picker() == Some(Picker::Servers) {
                    j.set_found(found);
                }
            });
        });
    }

    /// The servers found are `found`: the focus stays on the card it was
    /// on (or the footer), wherever it now is.
    fn set_found(&mut self, found: Vec<Found>) {
        let before = self.cards();
        let at = |cards: &[pick::Card], i: usize| cards.get(i).map(|c| c.open.clone());
        let (row, card) = (at(&before, self.nav.row), at(&before, self.nav.card));
        self.found = found;
        let after = self.cards();
        let find = |o: Option<pick::Open>, or: usize| o.and_then(|o| after.iter().position(|c| c.open == o)).unwrap_or(or);
        // Not on a card: on the footer, under the cards.
        self.nav.row = find(row, if self.nav.row >= before.len() { after.len() } else { self.nav.row });
        self.nav.card = find(card, self.nav.card);
    }

    /// The server in use is about to change.
    fn session_changed(&mut self) {
        self.forget();
        self.typed_server.clear();
        self.typed_user.clear();
    }

    /// The server in use changed: its library, or who is watching.
    fn show_server(&mut self) {
        self.save();
        self.nav.reset();
        match self.session.user() {
            // Home's rows too, as after a sign-in.
            Some(_) => {
                self.load_account();
                self.load_views();
                self.load_section();
                self.refresh_home_rows();
            }
            None if self.session.server().is_some() => self.load_users(),
            None => self.discover(),
        }
    }

    // --------------------------------------------------------- servers ----

    fn open_over(&mut self, o: Over) {
        self.error = None;
        self.scroll = 0.0;
        if matches!(o, Over::Add) {
            self.typed_server.clear();
        }
        let servers = matches!(o, Over::Servers);
        self.over.push(o);
        self.nav.push();
        if servers {
            self.discover();
        }
    }

    /// Back where the list in front was opened from (`Nav` has the focus
    /// there already when it was Back).
    fn close_over(&mut self) {
        match self.over.pop() {
            // Whatever was being tried is of no use any more.
            Some(Over::Add | Over::Servers | Over::Users | Over::Pictures) => {
                self.attempt += 1;
                self.busy = false;
                self.trying = None;
            }
            // Cancelled, or started.
            Some(Over::Next(_)) => self.ticker.stop(),
            _ => {}
        }
        self.error = None;
        self.scroll = 0.0;
    }

    /// Forget the server in use, signing out of it.
    fn remove_server(&mut self) {
        let url = self.session.server().map(|s| s.url.clone()).unwrap_or_default();
        self.forget();
        self.typed_server.clear();
        let gone = self.session.remove_server();
        self.revoke(&url, gone);
        self.app.flash("Server removed", Tone::Info);
        self.show_server();
    }

    /// What a question asks, and what its button says.
    fn question(&self, q: Question) -> (String, String, &'static str) {
        let s = &self.session;
        let user = s.user().map(|u| u.name.as_str()).unwrap_or_default();
        let server = s.server().map(|s| s.title()).unwrap_or_default();
        match q {
            Question::SignOut => (
                format!("Sign out {user}?"),
                format!("Watching from {server} again will take a password or a code. Your other servers stay signed in."),
                "Sign out",
            ),
            Question::Remove => {
                (format!("Remove {server}?"), "It leaves this box's list, and you are signed out of it. Nothing changes on the server itself.".into(), "Remove")
            }
            Question::Mark(watched) => {
                let what = match self.pages.last().map(|p| &p.item) {
                    Some(i) if i.kind == Kind::Season && !i.series_name.is_empty() => format!("{} of {}", i.name, i.series_name),
                    Some(i) => i.name.clone(),
                    None => String::new(),
                };
                if watched {
                    (
                        format!("Mark {what} as watched?"),
                        "Every episode is marked watched, and where you stopped in them is forgotten.".into(),
                        "Mark as watched",
                    )
                } else {
                    (
                        format!("Mark {what} as unwatched?"),
                        "Every episode is marked unwatched, and where you stopped in them is forgotten.".into(),
                        "Mark as unwatched",
                    )
                }
            }
        }
    }

    fn confirmed(&mut self, q: Question) {
        match q {
            Question::SignOut => self.sign_out(),
            Question::Remove => self.remove_server(),
            Question::Mark(watched) => {
                if let Some(item) = self.pages.last().map(|p| p.item.clone()) {
                    self.mark(item, watched);
                }
            }
        }
    }

    // -------------------------------------------------- sign in by code ----

    /// Ask for a code, show it and wait for it to be entered elsewhere.
    fn ask_code(&mut self) {
        self.busy = true;
        self.error = None;
        self.ask(
            |api| api.quick_connect().map(|q| (api, q)),
            |j, r| {
                j.busy = false;
                let (api, q) = match r {
                    Ok(x) => x,
                    Err(e) => return j.error = Some(explain(&e)),
                };
                let cancelled = Arc::new(AtomicBool::new(false));
                j.open_over(Over::Code(Code { text: q.code.clone(), cancelled: cancelled.clone() }));
                log::info!("jellyfin: waiting for the code");
                let spawned = std::thread::Builder::new().name("code".into()).spawn(move || {
                    let until = Instant::now() + CODE_LIFE;
                    let r = loop {
                        std::thread::sleep(CODE_POLL);
                        if cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        match api.quick_connect_approved(&q) {
                            Ok(true) => break api.sign_in_with_code(&q).map_err(|e| explain(&e)),
                            // Gone from the server.
                            Err(Error::Status(404)) => break Err("The code expired. Ask for another one.".into()),
                            _ if Instant::now() > until => break Err("The code expired. Ask for another one.".into()),
                            // Not yet, or the network is away for a moment.
                            _ => {}
                        }
                    };
                    later(move |j| {
                        // Cancelled meanwhile: the session made for it goes.
                        if cancelled.load(Ordering::Relaxed) {
                            return j.drop_session(api, r.ok());
                        }
                        j.close_code();
                        match r {
                            Ok(u) => j.signed_in(u),
                            Err(e) => j.error = Some(e),
                        }
                    });
                });
                if let Err(e) = spawned {
                    log::error!("jellyfin: {e}");
                    j.close_code();
                }
            },
        );
    }

    fn close_code(&mut self) {
        if self.code().is_some() {
            self.close_over();
            self.nav.pop();
        }
    }

    /// Revoke a sign-in nobody waits for any more.
    fn drop_session(&self, api: Api, user: Option<User>) {
        let Some(user) = user else { return };
        let api = Api::new(self.http.clone(), &api.url, &self.session.device_id, Some(user));
        std::thread::spawn(move || {
            let _ = api.sign_out();
        });
    }

    fn sign_in(&mut self, name: String, password: String) {
        self.busy = true;
        self.error = None;
        let user = name.clone();
        let Some(api) = self.api() else { return };
        if system::headless() {
            log::info!("jellyfin: headless, no request to {}", api.url);
            return;
        }
        let epoch = self.epoch;
        std::thread::spawn(move || {
            let r = api.sign_in(&name, &password);
            later(move |j| {
                // Nobody waits for it any more: the session made for it goes.
                if j.epoch != epoch {
                    return j.drop_session(api, r.ok());
                }
                j.busy = false;
                match r {
                    Ok(u) => j.signed_in(u),
                    // Typed again at once, unless the viewer has gone elsewhere.
                    Err(Error::Status(401)) if j.visible => {
                        j.type_text(Typing::Password { user }, String::new(), "Wrong user name or password. Try again, or press Back to change the name.")
                    }
                    Err(Error::Status(401)) => j.error = Some("Wrong user name or password.".into()),
                    Err(e) => j.error = Some(explain(&e)),
                }
            });
        });
    }

    fn signed_in(&mut self, user: User) {
        log::info!("jellyfin: signed in");
        self.forget();
        self.session.signed_in(user);
        self.user_changed();
    }

    /// Who's watching is `id`, signed in already.
    fn use_user(&mut self, id: &str) {
        self.forget();
        self.session.use_user(id);
        self.user_changed();
    }

    /// Another user is watching: their library.
    fn user_changed(&mut self) {
        self.save();
        self.nav = Nav::default();
        self.load_account();
        self.load_views();
        self.load_section();
        self.refresh_home_rows();
    }

    /// Who was watching is signed out; `why` is flashed.
    fn signed_out(&mut self, why: &str) {
        log::info!("jellyfin: signed out");
        self.forget();
        self.session.sign_out();
        self.save();
        self.nav.reset();
        // Home's rows were this account's.
        self.app.unpublish(next_up::CHANNEL);
        next_up::forget(self.app.local_storage());
        self.app.unpublish(featured::CHANNEL);
        featured::forget(self.app.local_storage());
        self.app.flash(why, Tone::Info);
        self.load_users();
    }

    /// Sign out here and, quietly, on the server.
    fn sign_out(&mut self) {
        if let (Some(s), Some(u)) = (self.session.server(), self.session.user()) {
            self.revoke(&s.url.clone(), vec![u.clone()]);
        }
        self.signed_out("Signed out of Jellyfin");
    }

    /// The server at `url` forgets the tokens of `users`.
    fn revoke(&self, url: &str, users: Vec<User>) {
        if system::headless() || url.is_empty() {
            return;
        }
        for u in users.into_iter().filter(|u| !u.token.is_empty()) {
            let api = Api::new(self.http.clone(), url, &self.session.device_id, Some(u));
            std::thread::spawn(move || {
                if let Err(e) = api.sign_out() {
                    log::warn!("jellyfin: sign out: {e}");
                }
            });
        }
    }

    /// Ask for text with the system keyboard, `initial` in the field to
    /// correct; `why`, if not empty, says what went wrong with the last (in
    /// place of the subtitle: the sandbox's keyboard has no hint).
    fn type_text(&mut self, what: Typing, initial: String, why: &str) {
        let max_length = MAX_TYPED as i64;
        let mut request = match &what {
            Typing::Server => RequestText {
                title: "Server address".into(),
                subtitle: Some("of your Jellyfin server".into()),
                min_length: Some(1),
                max_length,
                done_label: Some("Connect".into()),
                layout: Some(TextLayout::Address),
                ..Default::default()
            },
            Typing::User => RequestText {
                title: "User name".into(),
                subtitle: Some("on your Jellyfin server".into()),
                min_length: Some(1),
                max_length,
                done_label: Some("Next".into()),
                ..Default::default()
            },
            Typing::Password { user } => RequestText {
                title: "Password".into(),
                subtitle: Some(format!("for {user}")),
                secret: true,
                // A Jellyfin user may have no password.
                min_length: Some(0),
                max_length,
                done_label: Some("Sign in".into()),
                ..Default::default()
            },
            Typing::Search => RequestText {
                title: "Search".into(),
                subtitle: Some("in films and shows".into()),
                min_length: Some(1),
                max_length,
                done_label: Some("Search".into()),
                ..Default::default()
            },
            Typing::Label => RequestText {
                title: "Server name".into(),
                subtitle: Some(format!("Empty for its own: {}", self.session.server().map(|s| s.name.as_str()).unwrap_or_default())),
                // Empty goes back to the server's own name.
                min_length: Some(0),
                max_length,
                done_label: Some("Rename".into()),
                ..Default::default()
            },
        };
        request.initial = (!initial.is_empty()).then_some(initial);
        if !why.is_empty() {
            request.subtitle = Some(why.into());
        }
        self.app.text_input(request);
        self.typing = Some(what);
    }

    /// The keyboard's text for the address, the user name or the password.
    fn typed(&mut self, what: Typing, text: String) {
        match what {
            Typing::Server => self.connect(&text, false),
            Typing::User => {
                self.typed_user = text.trim().to_string();
                let user = self.typed_user.clone();
                self.type_text(Typing::Password { user }, String::new(), "");
            }
            Typing::Password { user } => self.sign_in(user, text),
            // Spaces only: nothing to look for.
            Typing::Search if text.trim().is_empty() => {}
            Typing::Search => self.search(text.trim()),
            Typing::Label => {
                self.session.rename(&text);
                self.save();
            }
        }
    }

    fn search(&mut self, query: &str) {
        self.query = query.to_string();
        self.searches += 1;
        let i = self.nav.search();
        if let Some(l) = self.libraries.get_mut(i) {
            *l = Library::default();
        }
        self.scroll = 0.0;
        self.nav.item = 0;
        (self.nav.home_row, self.nav.home_cols) = (0, Vec::new());
        self.load_section();
    }

    /// What Search found, in its rows (kinds with results only).
    fn found_rows(&self) -> Vec<(results::Group, usize)> {
        if !self.nav.on_search() {
            return vec![];
        }
        self.libraries.get(self.nav.section).map(|l| results::rows(&l.items)).unwrap_or_default()
    }

    // ------------------------------------------------------------ rows ----

    /// The rows of the setup, what to do next first.
    fn setup_rows(&self) -> Vec<Row> {
        let row = |label: &str, description: &str, icon, open| Row { label: label.into(), description: description.into(), icon, open, ..Default::default() };
        match self.over.last() {
            Some(Over::Code(_)) => vec![row("Cancel", "", "chevron-left", Open::Close)],
            Some(Over::Next(_)) => vec![row("Play now", "", "play", Open::PlayNext), row("Cancel", "", "chevron-left", Open::Close)],
            Some(Over::Tracks) => {
                let Some((streams, choice)) = self.page_tracks() else { return vec![] };
                let audio = tracks::audio_tracks(&streams);
                let (a, s) = tracks::summary(&streams, choice);
                let mut rows = Vec::new();
                if !audio.is_empty() {
                    rows.push(Row { value: a, ..row("Audio", "The sound it starts with", "", Open::Audios) });
                }
                rows.push(Row { value: s, ..row("Subtitles", "Off, or one of the file's", "", Open::SubtitleList) });
                if self.page_override().is_some_and(|o| !o.is_empty()) {
                    rows.push(row("Use my Jellyfin settings", "Your languages, and when to show subtitles", "restart", Open::SettingsTracks));
                }
                rows
            }
            Some(Over::Audio) => {
                let Some((streams, choice)) = self.page_tracks() else { return vec![] };
                let now = tracks::audio_in_use(&streams, choice).map(|s| s.index);
                tracks::audio_tracks(&streams)
                    .iter()
                    .enumerate()
                    .map(|(n, s)| {
                        let (label, detail) = tracks::audio_label(s, n + 1);
                        row(&label, &detail, if now == Some(s.index) { "check" } else { "" }, Open::Audio(s.index))
                    })
                    .collect()
            }
            Some(Over::Subtitles) => {
                let Some((streams, choice)) = self.page_tracks() else { return vec![] };
                let mut rows = vec![row("Off", "", if choice.subtitle == tracks::Sub::Off { "check" } else { "" }, Open::Subtitle(None))];
                rows.extend(tracks::subtitle_tracks(&streams).iter().enumerate().map(|(n, s)| {
                    let (label, detail) = tracks::subtitle_label(s, n + 1);
                    row(&label, &detail, if choice.subtitle == tracks::Sub::Stream(s.index) { "check" } else { "" }, Open::Subtitle(Some(s.index)))
                }));
                rows
            }
            Some(Over::Versions) => {
                let Some((p, d)) = self.pages.last().and_then(|p| Some((p, p.details.as_ref()?))) else { return vec![] };
                let now = self.version_of(p);
                d.versions()
                    .iter()
                    .enumerate()
                    .map(|(n, v)| {
                        let (label, detail) = title::version_label(v, n + 1);
                        row(&label, &detail, if v.id == now { "check" } else { "" }, Open::Version(v.id.clone()))
                    })
                    .collect()
            }
            Some(Over::Genre) => {
                let now = self.filter().genre;
                let mut rows = vec![row("Any genre", "", if now.is_none() { "check" } else { "" }, Open::Genre(None))];
                match &self.genres {
                    Some((id, list)) if self.library_view().is_some_and(|v| v.id == *id) => rows.extend(
                        list.iter()
                            .enumerate()
                            .map(|(i, g)| row(&g.name, "", if now.as_ref().is_some_and(|n| n.id == g.id) { "check" } else { "" }, Open::Genre(Some(i)))),
                    ),
                    _ => rows.push(row("Loading genres…", "", "", Open::Nothing)),
                }
                rows
            }
            Some(Over::Decade) => {
                let now = self.filter().decade;
                let mut rows = vec![row("Any decade", "", if now.is_none() { "check" } else { "" }, Open::Decade(None))];
                rows.extend(
                    filter::DECADES.iter().map(|&d| row(&filter::decade_label(d), "", if now == Some(d) { "check" } else { "" }, Open::Decade(Some(d)))),
                );
                rows
            }
            Some(Over::Sort) => {
                let now = self.sort();
                let mut rows: Vec<Row> = sort::By::ALL
                    .iter()
                    .map(|&by| {
                        let mut r = row(by.label(), "", if by == now.by { "check" } else { "" }, Open::Sort(by));
                        r.value = if by == now.by { now.order() } else { sort::Sort::new(by).order() }.into();
                        if by == now.by {
                            r.description = match by {
                                sort::By::Random => "Press OK to shuffle again".into(),
                                _ => format!("Press OK for {}", now.chosen(by).order()),
                            };
                        } else if by == sort::By::Random {
                            r.description = format!("{} titles picked at random", api::PAGE);
                        }
                        r
                    })
                    .collect();
                let f = self.filter();
                let kind = self.library_view().map(|v| v.kind);
                let switch = |label: &str, on: bool, t| Row { switch: Some(on), ..row(label, "", "", Open::Toggle(t)) };
                rows.push(switch("Unwatched", f.unwatched, Toggle::Unwatched));
                rows.push(switch("Favorites", f.favorites, Toggle::Favorites));
                if matches!(kind, Some(ViewKind::Films | ViewKind::Mixed)) {
                    rows.push(switch("4K", f.uhd, Toggle::Uhd));
                }
                if kind != Some(ViewKind::Collections) {
                    let genre = f.genre.as_ref().map_or("Any", |g| g.name.as_str());
                    rows.push(Row { value: genre.into(), ..row("Genre", "", "", Open::Genres) });
                    let decade = f.decade.map_or("Any".into(), filter::decade_label);
                    rows.push(Row { value: decade, ..row("Decade", "", "", Open::Decades) });
                }
                if !f.is_empty() {
                    rows.push(row("Show every title", "Clear the filters", "restart", Open::ClearFilters));
                }
                rows
            }
            Some(Over::Ask(q)) => {
                let (_, _, yes) = self.question(*q);
                let (icon, tone) = match q {
                    Question::SignOut => ("accessibility", 3),
                    Question::Mark(true) => ("check", 0),
                    Question::Mark(false) => ("restart", 3),
                    Question::Remove => ("info", 3),
                };
                let yes = Row { tone, ..row(yes, "", icon, Open::Yes(*q)) };
                vec![row("Cancel", "", "chevron-left", Open::Close), yes]
            }
            Some(Over::Account) => {
                let s = &self.session;
                let user = s.user().map(|u| u.name.as_str()).unwrap_or_default();
                let server = s.server().map(|s| s.title()).unwrap_or_default();
                let toggle = |label: &str, on: bool, off: String, open| Row {
                    switch: Some(on),
                    ..row(label, if on { "On: asked each time Jellyfin opens" } else { &off }, "", open)
                };
                let mut rows = Vec::new();
                if self.panel_picture {
                    rows.push(row("Change picture", "Shown here and in Jellyfin's other apps", "", Open::Picture));
                }
                rows.extend([
                    row("Switch user", "Someone else on this server, or add one", "", Open::Users),
                    row("Switch server", "Another server, or add one", "", Open::Servers),
                    toggle("Ask who's watching at launch", s.ask_user, format!("Off: Jellyfin opens as {user}"), Open::AskUser),
                    toggle("Ask which server at launch", s.ask_server, format!("Off: Jellyfin opens on {server}"), Open::AskServer),
                    Row { value: server.into(), ..row("Server settings", "Rename it, or remove it", "", Open::ServerSettings) },
                    Row { tone: 3, ..row("Sign out", "", "", Open::SignOut) },
                ]);
                rows
            }
            Some(Over::ServerSettings) => {
                let s = self.session.server();
                let own = s.map(|s| s.name.as_str()).unwrap_or_default();
                vec![
                    Row { value: s.map(|s| s.title()).unwrap_or_default().into(), ..row("Rename", &format!("Its own name: {own}"), "", Open::Rename) },
                    Row { tone: 3, ..row("Remove this server", "From this box's list, signing everyone out of it", "", Open::Remove) },
                ]
            }
            Some(Over::Add) => {
                let mut rows = Vec::new();
                // The likeliest slip, one press away.
                if let Some(a) = self.error.as_ref().and_then(|_| api::usual_port(&self.typed_server)) {
                    rows.push(row(&format!("Try {a}"), "Jellyfin usually answers on port 8096", "restart", Open::Connect(a)));
                }
                rows.push(match self.typed_server.as_str() {
                    "" => row("Enter the server's address", "Like 192.168.1.20:8096 or jellyfin.example.com", "keyboard", Open::Address),
                    a => row("Correct the address", a, "keyboard", Open::Address),
                });
                rows
            }
            Some(Over::Servers | Over::Users | Over::Pictures) | None => vec![],
        }
    }

    /// Every row of the list in front.
    fn rows(&self) -> Vec<Row> {
        match self.place() {
            Place::Over => self.setup_rows(),
            Place::Pick => Vec::new(),
            Place::Library => vec![],
            Place::Page => self.page_rows().into_iter().map(|(r, _)| r).collect(),
        }
    }

    /// The rows of the page in front and what each does: its buttons
    /// first, then its seasons or episodes.
    fn page_rows(&self) -> Vec<(Row, Act)> {
        let Some(p) = self.pages.last() else { return vec![] };
        let row = |l: &str, v: &str, d: &str, icon| Row { label: l.into(), value: v.into(), description: d.into(), icon, ..Default::default() };
        let mut rows = Vec::new();
        if p.cast {
            return p.children.iter().enumerate().map(|(i, c)| (row(&c.name, &c.role, "", "folder"), Act::Child(i))).collect();
        }
        if p.playable() {
            let at = self.resume_of(p);
            if at > 0 {
                rows.push((row(&format!("Resume from {}", fmt_duration(at)), "", "", "play"), Act::Play(p.item.clone(), at)));
                rows.push((row("Start over", "", "From the beginning", "restart"), Act::Play(p.item.clone(), 0)));
            } else {
                rows.push((row("Play", "", "", "play"), Act::Play(p.item.clone(), 0)));
            }
        } else if matches!(p.item.kind, Kind::Series | Kind::Season) {
            let season = p.item.kind == Kind::Series;
            match p.target() {
                Next::Known(Target { item, again: true }) => {
                    let d = format!("{} · {}", episode_number(&item, season), item.name);
                    rows.push((row("Play again", "", &d, "restart"), Act::Play(item, 0)));
                }
                Next::Known(Target { item, .. }) if item.resume_ms() > 0 => {
                    let left = item.runtime_ms().map(|t| format!("{} · {} left", item.name, minutes(t.saturating_sub(item.resume_ms()))));
                    let at = item.resume_ms();
                    let label = format!("Resume {}", episode_number(&item, season));
                    rows.push((row(&label, "", &left.unwrap_or_else(|| item.name.clone()), "play"), Act::Play(item, at)));
                }
                Next::Known(Target { item, .. }) => {
                    rows.push((row(&format!("Play {}", episode_number(&item, season)), "", &item.name, "play"), Act::Play(item, 0)))
                }
                // Still loading: the row is kept, so that focus doesn't jump.
                Next::Loading => rows.push((row("Play", "", "", "play"), Act::Nothing)),
                Next::Failed => rows.push((row("Play", "", "Couldn't ask the server what's next: OK to try again", "restart"), Act::RetryTarget)),
                Next::Nothing => {}
            }
        } else if p.item.kind == Kind::BoxSet {
            // A collection plays the film in progress, else the first not
            // seen, in its order.
            let films = || p.children.iter().filter(|c| c.kind == Kind::Movie);
            let next = films().find(|c| c.resume_ms() > 0).or_else(|| films().find(|c| !c.played()));
            if let Some(f) = next {
                let at = f.resume_ms();
                let (label, d) = match (at, f.runtime_ms()) {
                    (0, _) => ("Play", f.name.clone()),
                    (_, Some(t)) => ("Resume", format!("{} · {} left", f.name, minutes(t.saturating_sub(at)))),
                    (_, None) => ("Resume", f.name.clone()),
                };
                rows.push((row(label, "", &d, "play"), Act::Play(f.clone(), at)));
            }
        }
        if p.playable() {
            // Several files of it: which one plays.
            if let Some(d) = p.details.as_ref().filter(|d| d.versions().len() > 1) {
                let now = self.version_of(p);
                let label = d.versions().iter().enumerate().find(|(_, v)| v.id == now).map(|(n, v)| title::version_label(v, n + 1));
                let (name, detail) = label.unwrap_or_default();
                let value = [name, detail].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · ");
                rows.push((row("Version", "", &value, "film"), Act::Versions));
            }
            // Something to choose from: another sound, or a subtitle.
            let streams = self.streams_of(p);
            if tracks::audio_tracks(streams).len() > 1 || !tracks::subtitle_tracks(streams).is_empty() {
                let (audio, subtitles) = tracks::summary(streams, self.tracks_of(p));
                let subtitles = if subtitles == "Automatic" { String::new() } else { format!("Subtitles {}", subtitles.to_lowercase()) };
                let value = [audio, subtitles].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · ");
                rows.push((row("Audio & subtitles", "", &value, "subtitles"), Act::Tracks));
            }
        }
        if matches!(p.item.kind, Kind::Movie | Kind::Episode) {
            rows.push(match p.item.played() {
                true => (row("Mark as unwatched", "", "", "restart"), Act::Mark(false)),
                false => (row("Mark as watched", "", "", "check"), Act::Mark(true)),
            });
        } else if matches!(p.item.kind, Kind::Series | Kind::Season) {
            // Partly seen: both ways.
            let seen = p.item.started() || p.children.iter().any(Item::started);
            if !p.item.played() {
                rows.push((row("Mark as watched", "", "Every episode", "check"), Act::Mark(true)));
            }
            if seen {
                rows.push((row("Mark as unwatched", "", "Every episode", "restart"), Act::Mark(false)));
            }
            if p.item.kind == Kind::Series && p.details.as_ref().is_some_and(|d| !title::cast(&d.people).is_empty()) {
                rows.push((row("Cast & crew", "", "", ""), Act::Cast));
            }
        }
        if matches!(p.item.kind, Kind::Movie | Kind::Series | Kind::Episode | Kind::BoxSet) {
            rows.push(match p.item.favorite() {
                true => (row("Favorite", "", "In your favorites: OK to remove it", "heart-solid"), Act::Favorite(false)),
                false => (row("Favorite", "", "Add it to your favorites", "heart"), Act::Favorite(true)),
            });
        }
        if p.playable() && p.children.is_empty() {
            return rows;
        }
        if p.error.is_some() && p.children.is_empty() {
            rows.push((row("Try again", "", "", "restart"), Act::Retry));
            return rows;
        }
        rows.extend(p.children.iter().enumerate().map(|(i, c)| {
            let value = match (c.kind, c.played(), c.resume_ms()) {
                (Kind::Person, ..) => c.role.clone(),
                (Kind::Season, true, _) | (_, true, 0) => "Watched".to_string(),
                (Kind::Season, ..) => c.unplayed().map(|n| format!("{n} to watch")).unwrap_or_default(),
                (_, _, at) if at > 0 => format!("At {}", fmt_duration(at)),
                _ => c.runtime_ms().map(minutes).unwrap_or_default(),
            };
            let label = match (c.kind, c.index_number) {
                (Kind::Episode, Some(n)) => format!("{n}. {}", c.name),
                _ => c.name.clone(),
            };
            (row(&label, &value, "", if c.kind == Kind::Season { "folder" } else { "play" }), Act::Child(i))
        }));
        rows
    }

    fn counts(&self) -> Counts {
        let place = self.place();
        let items = match (place, self.libraries.get(self.nav.section)) {
            (Place::Library, Some(l)) => l.items.len(),
            _ => self.rows().len(),
        };
        if place == Place::Library && self.on_home() {
            let home: Vec<usize> = self.home.rows.iter().map(|r| r.items.len()).collect();
            let home_loop = self.home.rows.first().is_some_and(|r| r.kind == ShelfKind::Featured);
            return Counts { place, items: home.len(), home, home_loop, ..Default::default() };
        }
        let found = if place == Place::Library { self.found_rows() } else { vec![] };
        if !found.is_empty() {
            return Counts { place, items, home: found.iter().map(|(_, n)| *n).collect(), ..Default::default() };
        }
        if place == Place::Pick {
            let items = self.cards().len();
            // Back from "Who's watching?" shown alone goes to the servers,
            // when there is another one.
            let over = !self.over.is_empty() || self.back_to_servers();
            let footer = self.pick_button().is_some() as usize + !self.pick_footer().is_empty() as usize;
            let columns = if self.picker() == Some(Picker::Pictures) { PICTURE_COLUMNS } else { 0 };
            return Counts { place, items, footer, columns, over, ..Default::default() };
        }
        let buttons = match place {
            Place::Page => self.page_rows().iter().filter(|(_, a)| !matches!(a, Act::Child(_))).count(),
            _ => 0,
        };
        Counts { place, items, rail: self.rail(), held: self.held, buttons, ..Default::default() }
    }

    // --------------------------------------------------------- effects ----

    fn effect(&mut self, e: Effect) {
        match e {
            Effect::Section(_) if self.on_home() => {
                self.scroll = 0.0;
                if self.home.asked.is_none_or(|t| t.elapsed() > HOME_FRESH) {
                    self.load_home();
                }
            }
            Effect::Section(_) => {
                self.scroll = 0.0;
                // Coming back to a section that failed tries again.
                if let Some(l) = self.libraries.get_mut(self.nav.section) {
                    l.error = None;
                }
                self.load_section();
            }
            Effect::Search => self.type_text(Typing::Search, self.query.clone(), ""),
            Effect::Sort if self.library_view().is_some() => {
                // On the sort in use: OK turns it around.
                let at = sort::By::ALL.iter().position(|b| *b == self.sort().by).unwrap_or(0);
                self.open_over(Over::Sort);
                self.nav.row = at;
            }
            Effect::Sort => {}
            Effect::Jump(i) => self.jump(i),
            Effect::Home(r, c) => self.home_open(r, c),
            Effect::Account => {
                let known = self.session.user().and_then(|u| self.may_change_picture.get(&u.id).copied());
                // Still unknown: not offered this time, asked again.
                self.panel_picture = known.unwrap_or(false);
                self.open_over(Over::Account);
                if known.is_none() {
                    self.load_account();
                }
            }
            Effect::Parent if !self.over.is_empty() => self.close_over(),
            Effect::Parent if self.back_to_servers() => self.open_over(Over::Servers),
            Effect::Parent => {
                self.pages.pop();
                self.scroll = 0.0;
            }
            Effect::Open(i) => match self.place() {
                Place::Over => self.setup_open(i),
                Place::Pick => self.pick_open(i),
                Place::Library => {
                    let item = self.libraries.get(self.nav.section).and_then(|l| l.items.get(i)).cloned();
                    if let Some(item) = item {
                        self.open(item, String::new());
                    }
                }
                Place::Page => self.page_open(i),
            },
        }
    }

    fn setup_open(&mut self, i: usize) {
        if self.busy {
            return;
        }
        match self.setup_rows().get(i).map(|r| r.open.clone()).unwrap_or_default() {
            Open::Nothing => {}
            Open::Address => self.type_text(Typing::Server, self.typed_server.clone(), ""),
            Open::Connect(a) => self.connect(&a, false),
            Open::Servers => self.open_over(Over::Servers),
            Open::Users => {
                self.open_over(Over::Users);
                self.load_users();
            }
            Open::AskUser => {
                self.session.ask_user = !self.session.ask_user;
                self.save();
            }
            Open::AskServer => {
                self.session.ask_server = !self.session.ask_server;
                self.save();
            }
            Open::ServerSettings => self.open_over(Over::ServerSettings),
            Open::Picture => self.open_over(Over::Pictures),
            Open::Rename => {
                let title = self.session.server().map(|s| s.title().to_string()).unwrap_or_default();
                self.type_text(Typing::Label, title, "");
            }
            Open::Remove => self.open_over(Over::Ask(Question::Remove)),
            Open::SignOut => self.open_over(Over::Ask(Question::SignOut)),
            Open::Yes(q) => {
                self.close_over();
                self.nav.pop();
                self.confirmed(q);
            }
            Open::Close => {
                self.close_over();
                self.nav.pop();
            }
            Open::PlayNext => self.play_next(),
            Open::Sort(by) => {
                self.close_over();
                self.nav.pop();
                self.sorted(by);
            }
            // The list stays open: several filters in a row.
            Open::Toggle(t) => {
                let mut f = self.filter();
                match t {
                    Toggle::Unwatched => f.unwatched = !f.unwatched,
                    Toggle::Favorites => f.favorites = !f.favorites,
                    Toggle::Uhd => f.uhd = !f.uhd,
                }
                self.filtered(f);
            }
            Open::Audios => {
                self.open_over(Over::Audio);
                let at = self.page_tracks().and_then(|(streams, c)| {
                    let now = tracks::audio_in_use(&streams, c)?.index;
                    tracks::audio_tracks(&streams).iter().position(|s| s.index == now)
                });
                self.nav.row = at.unwrap_or(0);
            }
            Open::SubtitleList => {
                self.open_over(Over::Subtitles);
                let at = self.page_tracks().and_then(|(streams, c)| match c.subtitle {
                    tracks::Sub::Off => Some(0),
                    tracks::Sub::Stream(i) => tracks::subtitle_tracks(&streams).iter().position(|s| s.index == i).map(|p| p + 1),
                    tracks::Sub::Auto => None,
                });
                self.nav.row = at.unwrap_or(0);
            }
            // Back on the title's choices, which say it now.
            Open::Audio(i) => {
                self.close_over();
                self.nav.pop();
                self.choose_tracks(|o| o.audio = Some(i));
            }
            Open::Subtitle(i) => {
                self.close_over();
                self.nav.pop();
                self.choose_tracks(|o| o.subtitle = Some(i));
            }
            // Back on the page, on the same button: Play may have become
            // Resume and Start over.
            Open::Version(id) => {
                self.close_over();
                self.nav.pop();
                self.keeping_button(|j| {
                    if let Some(p) = j.pages.last() {
                        j.versions.insert(p.item.id.clone(), id);
                    }
                });
                if let Some(id) = self.pages.last().map(|p| p.item.id.clone()) {
                    self.load_place(&id);
                }
            }
            Open::SettingsTracks => {
                self.choose_tracks(|o| *o = tracks::Override::default());
                self.nav.row = self.nav.row.min(self.setup_rows().len().saturating_sub(1));
            }
            Open::ClearFilters => {
                self.filtered(Default::default());
                // The row is gone: the focus stays in the list.
                self.nav.row = self.nav.row.min(self.setup_rows().len().saturating_sub(1));
            }
            Open::Genres => {
                self.open_over(Over::Genre);
                self.load_genres();
            }
            Open::Decades => {
                self.open_over(Over::Decade);
                self.nav.row = self.filter().decade.and_then(|d| filter::DECADES.iter().position(|x| *x == d)).map_or(0, |i| i + 1);
            }
            Open::Genre(i) => {
                let genre = match i {
                    Some(i) => match &self.genres {
                        Some((_, list)) => list.get(i).cloned(),
                        None => return,
                    },
                    None => None,
                };
                self.close_over();
                self.nav.pop();
                self.filtered(filter::Filter { genre, ..self.filter() });
            }
            Open::Decade(decade) => {
                self.close_over();
                self.nav.pop();
                self.filtered(filter::Filter { decade, ..self.filter() });
            }
        }
    }

    // --------------------------------------------------------- pickers ----

    /// The cards of the picker in front; "Not answering" on those that
    /// didn't.
    fn cards(&self) -> Vec<pick::Card> {
        let mut cards = match (self.picker(), self.session.server()) {
            (Some(Picker::Servers), _) => pick::server_cards(&self.session, &self.found),
            (Some(Picker::Users), Some(s)) if self.users_known => pick::user_cards(s, &self.users),
            (Some(Picker::Pictures), _) => pick::picture_cards(&avatars::NAMES),
            _ => Vec::new(),
        };
        for c in &mut cards {
            if let pick::Open::Saved(k) | pick::Open::Found(k) = &c.open {
                if self.not_answering.contains(k) {
                    c.badge = "Not answering".into();
                }
            }
        }
        cards
    }

    /// "Who's watching?" is in front, over nothing, and another server is
    /// saved: Back goes to "Choose your server" rather than out.
    fn back_to_servers(&self) -> bool {
        self.over.is_empty() && self.picker() == Some(Picker::Users) && self.session.servers.len() > 1
    }

    /// The line under the cards: search again, or change the server.
    fn pick_footer(&self) -> String {
        match (self.picker(), self.session.server()) {
            (Some(Picker::Servers), _) if self.searching => String::new(),
            (Some(Picker::Servers), _) => "Search again".into(),
            (Some(Picker::Users), Some(s)) if self.users_known => format!("{} · change server", s.title()),
            _ => String::new(),
        }
    }

    /// The button under the cards, above the footer: Quick Connect, or
    /// removing one's picture.
    fn pick_button(&self) -> Option<pick::Button> {
        match self.picker() {
            Some(Picker::Users) if self.users_known => pick::users_button(self.codes),
            Some(Picker::Pictures) => pick::pictures_button(self.session.user().is_some_and(|u| u.image_tag.is_some())),
            _ => None,
        }
    }

    fn pick_open(&mut self, i: usize) {
        if self.busy {
            return;
        }
        let cards = self.cards();
        let n = cards.len();
        let open = match (cards.into_iter().nth(i), self.pick_button()) {
            (Some(card), _) => card.open,
            // Under the cards: the button, then the footer.
            (None, Some(b)) if i == n => b.open,
            (None, _) => {
                return match self.picker() {
                    Some(Picker::Servers) => self.discover(),
                    Some(Picker::Pictures) => {}
                    _ => self.open_over(Over::Servers),
                }
            }
        };
        match open {
            pick::Open::Saved(id) => {
                log::info!("jellyfin: server {id}");
                self.use_server(&id);
            }
            pick::Open::Found(url) => {
                self.trying = Some(url.clone());
                self.connect(&url, true);
            }
            pick::Open::Address => self.type_text(Typing::Server, self.typed_server.clone(), ""),
            pick::Open::User { id, signed_in: true, .. } => self.use_user(&id),
            pick::Open::User { name, password: true, .. } => self.type_text(Typing::Password { user: name }, String::new(), ""),
            pick::Open::User { name, .. } => self.sign_in(name, String::new()),
            pick::Open::Other => self.type_text(Typing::User, self.typed_user.clone(), ""),
            pick::Open::Phone => self.ask_code(),
            pick::Open::Picture(n) => self.change_picture(avatars::png(n)),
            pick::Open::RemovePicture => self.change_picture(None),
        }
    }

    // --------------------------------------------------------- account ----

    /// The signed-in user as the server has them: whether they may change
    /// their picture, and the picture's version.
    fn load_account(&mut self) {
        self.ask(
            |api| api.account(),
            |j, r| match r {
                Ok(a) => j.account_known(a),
                Err(e) => log::info!("jellyfin: the account: {e}"),
            },
        );
    }

    fn account_known(&mut self, a: Account) {
        if let Some(id) = self.session.user().map(|u| u.id.clone()) {
            self.may_change_picture.insert(id, a.may_change_picture);
        }
        self.prefs = a.tracks;
        self.picture_changed(a.image_tag);
    }

    /// The signed-in user's picture is `tag`'s: kept, and shown wherever
    /// their old one was.
    fn picture_changed(&mut self, tag: Option<String>) {
        let Some(id) = self.session.user().map(|u| u.id.clone()) else { return };
        if !self.session.set_picture(&id, tag.clone()) {
            return;
        }
        self.save();
        if let Some(u) = self.users.iter_mut().find(|u| u.id == id) {
            u.primary_image_tag = tag;
        }
        let prefix = format!("{id}#avatar@");
        self.posters.retain(|k, _| !k.starts_with(&prefix));
        self.poster_order.retain(|k| !k.starts_with(&prefix));
        self.posters_failed.forget(&prefix);
    }

    /// The signed-in user's picture becomes `png`; none: removed.
    fn change_picture(&mut self, png: Option<&'static [u8]>) {
        self.busy = true;
        self.ask(
            move |api| {
                match png {
                    Some(png) => api.set_picture(png)?,
                    None => api.remove_picture()?,
                }
                api.account()
            },
            move |j, r| {
                j.busy = false;
                match r {
                    Ok(a) => {
                        j.account_known(a);
                        if matches!(j.over.last(), Some(Over::Pictures)) {
                            j.close_over();
                            j.nav.pop();
                        }
                        j.app.flash(if png.is_some() { "Picture changed" } else { "Picture removed" }, Tone::Info);
                    }
                    Err(e) => {
                        log::warn!("jellyfin: the picture: {e}");
                        j.app.flash("Couldn't change the picture", Tone::Warning);
                    }
                }
            },
        );
    }

    /// The signed-in user: their picture at `size`, or their initial on
    /// their colour; their name and the server's beside it.
    fn sync_avatar(&mut self, ui: &JellyfinWindow, size: (u32, u32)) {
        let (id, name, tag) = match self.session.user() {
            Some(u) => (u.id.clone(), u.name.clone(), u.image_tag.clone()),
            None => Default::default(),
        };
        let picture = match &tag {
            Some(t) if !id.is_empty() => self.picture_of(&id, Some(t), Pic::Avatar, size).image(),
            _ => None,
        };
        let [_, r, g, b] = pick::initial_colour(&id).to_be_bytes();
        ui.set_avatar_has_picture(picture.is_some());
        ui.set_avatar_picture(picture.unwrap_or_default());
        ui.set_avatar_initial(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default().into());
        ui.set_avatar_color(slint::Color::from_rgb_u8(r, g, b));
        ui.set_avatar_name(name.into());
        ui.set_avatar_server(self.session.server().map(|s| s.title()).unwrap_or_default().into());
    }

    fn sync_pick(&mut self, ui: &JellyfinWindow) {
        let cards: Vec<PickCard> = self
            .cards()
            .into_iter()
            .map(|c| {
                let picture = match (&c.picture, &c.open) {
                    (Some((id, tag)), _) => self.picture_of(id, Some(tag), Pic::Avatar, AVATAR).image(),
                    (None, pick::Open::Picture(n)) => self.bank_picture(*n),
                    _ => None,
                };
                let [_, r, g, b] = c.colour.to_be_bytes();
                PickCard {
                    kind: c.kind,
                    label: c.label.into(),
                    detail: c.detail.into(),
                    badge: c.badge.into(),
                    has_picture: picture.is_some(),
                    picture: picture.unwrap_or_default(),
                    initial: c.initial.into(),
                    color: slint::Color::from_rgb_u8(r, g, b),
                }
            })
            .collect();
        update_model(&self.m_cards, cards);
        let button = self.pick_button();
        ui.set_pick_button(button.as_ref().map(|b| b.label).unwrap_or_default().into());
        ui.set_pick_caption(button.as_ref().map(|b| b.caption).unwrap_or_default().into());
        ui.set_pick_columns(if self.picker() == Some(Picker::Pictures) { PICTURE_COLUMNS as i32 } else { 0 });
        ui.set_pick_footer(self.pick_footer().into());
        ui.set_pick_searching(self.searching);
        ui.set_focus_index(self.nav.row as i32);
    }

    /// Picture `n` of the bank, at its size on "Choose a picture".
    fn bank_picture(&mut self, n: usize) -> Option<slint::Image> {
        if self.bank.is_empty() {
            let size = self.on_screen(AVATAR);
            self.bank = (0..avatars::NAMES.len()).map(|i| avatars::image(i, size)).collect();
        }
        self.bank.get(n).cloned()
    }

    /// The page of `item`, its seasons or episodes loading.
    fn open(&mut self, item: Item, series: String) {
        let loading = matches!(item.kind, Kind::Series | Kind::Season | Kind::BoxSet | Kind::Person);
        let show = item.kind == Kind::Series;
        let id = item.id.clone();
        let described = matches!(item.kind, Kind::Movie | Kind::Episode | Kind::Series);
        let page = Page { item, series, children: vec![], loading, error: None, next: Next::Loading, shelf_scroll: 0.0, details: None, cast: false };
        self.pages.push(page);
        self.nav.push();
        self.scroll = 0.0;
        if loading {
            self.load_children();
        }
        if show {
            self.load_targets();
        }
        if described {
            self.load_details(id);
        }
    }

    /// What the page of `id` says beyond the lists' answers: genres, who
    /// made it, its file's streams. Best effort: the page does without.
    fn load_details(&mut self, id: String) {
        let of = id.clone();
        self.ask(
            move |api| api.details(&id),
            move |j, r| match r {
                Ok(d) => {
                    for p in j.pages.iter_mut().filter(|p| p.item.id == of && !p.cast) {
                        p.set_details(d.clone());
                    }
                    j.load_place(&of);
                }
                Err(e) => log::info!("jellyfin: no details for {of}: {}", explain(&e)),
            },
        );
    }

    /// The cast and crew of the show in front, on a page over it.
    fn open_cast(&mut self) {
        let Some(p) = self.pages.last() else { return };
        let Some(d) = p.details.as_ref() else { return };
        let children = title::cast(&d.people);
        let page = Page {
            item: p.item.clone(),
            series: p.series.clone(),
            children,
            loading: false,
            error: None,
            next: Next::Nothing,
            shelf_scroll: 0.0,
            details: None,
            cast: true,
        };
        self.pages.push(page);
        self.nav.push();
        self.scroll = 0.0;
    }

    /// The seasons or episodes of the page in front.
    fn load_children(&mut self) {
        if let Some(i) = self.pages.len().checked_sub(1) {
            self.load_children_at(i);
        }
    }

    /// The seasons or episodes of page `i`, again: what is shown stays
    /// until they come.
    fn load_children_at(&mut self, i: usize) {
        let Some(p) = self.pages.get_mut(i).filter(|p| matches!(p.item.kind, Kind::Series | Kind::Season | Kind::BoxSet | Kind::Person) && !p.cast) else {
            return;
        };
        p.loading = true;
        p.error = None;
        let (id, kind, series) = (p.item.id.clone(), p.item.kind, p.series.clone());
        let of = id.clone();
        self.ask(
            move |api| match kind {
                Kind::Series => api.seasons(&id),
                Kind::BoxSet => api.collection(&id),
                Kind::Person => api.person_titles(&id),
                _ => api.episodes(&series, &id),
            },
            move |j, r| {
                // Not necessarily the page in front any more.
                let Some(p) = j.pages.iter_mut().find(|p| p.item.id == of) else { return };
                p.loading = false;
                match r {
                    Ok(l) => p.children = l.items,
                    Err(e) => p.error = Some(explain(&e)),
                }
            },
        );
    }

    /// The version the title of `page` plays: the one chosen, else the
    /// server's first. The title's own id when it has only one.
    fn version_of<'a>(&'a self, page: &'a Page) -> &'a str {
        page.details.as_ref().and_then(|d| d.version(self.chosen_version(&page.item.id))).map_or(&page.item.id, |v| &v.id)
    }

    fn chosen_version(&self, id: &str) -> Option<&str> {
        self.versions.get(id).map(String::as_str)
    }

    /// The streams of that version.
    fn streams_of<'a>(&self, page: &'a Page) -> &'a [api::MediaStream] {
        page.details.as_ref().map(|d| d.streams(self.chosen_version(&page.item.id))).unwrap_or_default()
    }

    /// The title of `page`, as long as the version it plays.
    fn item_of(&self, page: &Page) -> Item {
        let mut item = page.item.clone();
        if let Some(v) = page.details.as_ref().and_then(|d| d.version(self.chosen_version(&item.id))) {
            item.run_time_ticks = v.run_time_ticks.or(item.run_time_ticks);
        }
        item
    }

    /// Where the title of `page` was left. Up to Jellyfin 10.11 its versions
    /// share one place, the title's; since 12 each has its own: that one
    /// counts when it isn't older. Else the title's, so that changing
    /// version in the middle goes on from there.
    fn resume_of(&self, page: &Page) -> u64 {
        let own = self.places.get(self.version_of(page)).filter(|v| v.resume_ms() > 0 && v.last_played_s() >= page.item.last_played_s());
        let at = own.unwrap_or(&page.item).resume_ms();
        // Past the end of a shorter cut.
        if self.item_of(page).runtime_ms().is_some_and(|end| at >= end) {
            return 0;
        }
        at
    }

    /// Ask the server where the version of title `id` in use was left, when
    /// it is another item than the title. Best effort.
    fn load_place(&mut self, id: &str) {
        let Some(version) = self.pages.iter().find(|p| p.item.id == id && !p.cast).map(|p| self.version_of(p).to_string()) else { return };
        if version == id {
            return;
        }
        self.ask(
            move |api| api.item(&version),
            |j, r| {
                if let Ok(v) = r {
                    j.place_known(v);
                }
            },
        );
    }

    /// The server's word on a version of a title.
    fn place_known(&mut self, version: Item) {
        self.keeping_button(|j| {
            j.places.insert(version.id.clone(), version);
        });
    }

    /// Do `change`, the focus staying on the page's Version button if it
    /// was there, whatever buttons come or go before it.
    fn keeping_button(&mut self, change: impl FnOnce(&mut Self)) {
        let at = |j: &Self| j.page_rows().iter().position(|(_, a)| matches!(a, Act::Versions));
        let focused = self.place() == Place::Page && at(self) == Some(self.nav.row);
        change(self);
        if let Some(i) = at(self).filter(|_| focused) {
            self.nav.row = i;
        }
    }

    /// What the viewer chose for the title of `page` over the user's settings.
    fn tracks_of(&self, page: &Page) -> tracks::Choice {
        let over = self.tracks.get(self.version_of(page)).copied().unwrap_or_default();
        tracks::choose(self.streams_of(page), &self.prefs, &over)
    }

    /// The streams of the page in front and what it starts with.
    fn page_tracks(&self) -> Option<(Vec<api::MediaStream>, tracks::Choice)> {
        let p = self.pages.last()?;
        p.details.as_ref()?;
        Some((self.streams_of(p).to_vec(), self.tracks_of(p)))
    }

    /// The viewer's choices for the page in front, if any.
    fn page_override(&self) -> Option<tracks::Override> {
        self.tracks.get(self.version_of(self.pages.last()?)).copied()
    }

    /// Change what the viewer chose for the page in front.
    fn choose_tracks(&mut self, change: impl FnOnce(&mut tracks::Override)) {
        let Some(id) = self.pages.last().map(|p| self.version_of(p).to_string()) else { return };
        let o = self.tracks.entry(id.clone()).or_default();
        change(o);
        if o.is_empty() {
            self.tracks.remove(&id);
        }
    }

    fn page_open(&mut self, i: usize) {
        let Some(act) = self.page_rows().get(i).map(|(_, a)| a.clone()) else { return };
        let Some(p) = self.pages.last() else { return };
        let series = if p.item.kind == Kind::Series { p.item.id.clone() } else { p.series.clone() };
        match act {
            Act::Nothing => {}
            Act::RetryTarget => self.load_targets(),
            Act::Play(item, at) => self.play(item, at),
            Act::Retry => self.load_children(),
            Act::Cast => self.open_cast(),
            Act::Tracks => self.open_over(Over::Tracks),
            Act::Versions => {
                let now = self.version_of(p);
                let at = p.details.as_ref().and_then(|d| d.versions().iter().position(|v| v.id == now));
                self.open_over(Over::Versions);
                self.nav.row = at.unwrap_or(0);
            }
            // A show or a season: every episode of it, asked first.
            Act::Mark(watched) if matches!(p.item.kind, Kind::Series | Kind::Season) => self.open_over(Over::Ask(Question::Mark(watched))),
            Act::Mark(watched) => {
                let item = p.item.clone();
                self.mark(item, watched);
            }
            Act::Favorite(on) => {
                let id = p.item.id.clone();
                self.favorite(id, on);
            }
            Act::Child(c) => {
                let Some(c) = p.children.get(c).cloned() else { return };
                match c.kind {
                    // An episode's page: play it, or mark it.
                    Kind::Season | Kind::Episode | Kind::Movie | Kind::Series | Kind::Person => self.open(c, series),
                    _ => self.app.flash("Matte can't open this", Tone::Info),
                }
            }
        }
    }

    /// Mark `item` watched or unwatched on the server, then show what it
    /// says now.
    fn mark(&mut self, item: Item, watched: bool) {
        if self.marking {
            return self.app.flash("Still marking the last one", Tone::Info);
        }
        self.marking = true;
        let (id, kind) = (item.id.clone(), item.kind);
        let series = if kind == Kind::Season { item.series_id.clone() } else { id.clone() };
        self.ask(
            move |api| {
                if watched {
                    return api.mark_played(&id);
                }
                let season = (kind == Kind::Season).then_some(id.as_str());
                match kind {
                    Kind::Series | Kind::Season => {
                        for e in api.all_episodes(&series, season)?.items.iter().filter(|e| e.played() || e.resume_ms() > 0) {
                            api.mark_unplayed(&e.id)?;
                        }
                        Ok(())
                    }
                    _ => api.mark_unplayed(&id),
                }
            },
            move |j, r| {
                j.marking = false;
                match r {
                    Ok(()) => j.app.flash(if watched { "Marked as watched" } else { "Marked as unwatched" }, Tone::Success),
                    Err(e) => j.app.flash(explain(&e), Tone::Warning),
                }
                // Part of it may have been done.
                j.refresh_pages();
            },
        );
    }

    /// Add the item `id` to the favorites (or take it off) on the server,
    /// then on every copy of it shown.
    fn favorite(&mut self, id: String, on: bool) {
        if self.favoriting {
            return self.app.flash("Still saving the last one", Tone::Info);
        }
        self.favoriting = true;
        let of = id.clone();
        self.ask(
            move |api| api.set_favorite(&id, on),
            move |j, r| {
                j.favoriting = false;
                match r {
                    Ok(()) => {
                        j.app.flash(if on { "Added to favorites" } else { "Removed from favorites" }, Tone::Success);
                        let put = |i: &mut Item| {
                            if i.id == of {
                                i.set_favorite(on);
                            }
                        };
                        j.libraries.iter_mut().flat_map(|l| l.items.iter_mut()).for_each(put);
                        for p in &mut j.pages {
                            put(&mut p.item);
                            p.children.iter_mut().for_each(put);
                        }
                        for s in &mut j.home.rows {
                            s.items.iter_mut().for_each(put);
                        }
                        // A library showing only favorites asks again.
                        let only: Vec<usize> =
                            j.views.iter().enumerate().filter(|(_, v)| j.filters.get(&v.id).is_some_and(|f| f.favorites)).map(|(i, _)| i).collect();
                        if !only.is_empty() {
                            j.sortings += 1;
                            for i in only {
                                if let Some(l) = j.libraries.get_mut(i) {
                                    *l = Library::default();
                                }
                            }
                            j.load_section();
                        }
                        // The Favorites row changed.
                        if j.home.loaded {
                            j.load_home();
                        }
                    }
                    Err(e) => j.app.flash(explain(&e), Tone::Warning),
                }
            },
        );
    }

    /// Everything open asked again: marks, counts, what plays next.
    fn refresh_pages(&mut self) {
        let ids: Vec<String> = self.pages.iter().map(|p| p.item.id.clone()).collect();
        for id in ids {
            self.ask(
                move |api| api.item(&id),
                |j, r| {
                    if let Ok(i) = r {
                        j.item_changed(i)
                    }
                },
            );
        }
        for i in 0..self.pages.len() {
            self.load_children_at(i);
            let id = self.pages[i].item.id.clone();
            self.load_place(&id);
        }
        self.load_targets();
        self.refresh_home_rows();
    }

    /// What the first button of each show open plays.
    fn load_targets(&mut self) {
        let shows: Vec<String> = self.pages.iter().filter(|p| p.item.kind == Kind::Series && !p.cast).map(|p| p.item.id.clone()).collect();
        for id in shows {
            let of = id.clone();
            let all_seen = self.pages.iter().find(|p| p.item.id == id).is_some_and(|p| p.item.played());
            self.ask(
                move |api| {
                    if let Some(e) = api.show_next_up(&id)? {
                        return Ok(Next::Known(Target { item: e, again: false }));
                    }
                    // Next up is empty after the last episode seen, even if
                    // others before it weren't: those come first.
                    if !all_seen {
                        if let Some(e) = api.first_episode(&id, true)? {
                            return Ok(Next::Known(Target { item: e, again: false }));
                        }
                    }
                    Ok(match api.first_episode(&id, false)? {
                        Some(e) => Next::Known(Target { item: e, again: true }),
                        None => Next::Nothing,
                    })
                },
                move |j, r| {
                    let next = r.unwrap_or_else(|e| {
                        log::warn!("jellyfin: where to pick the show up: {}", explain(&e));
                        Next::Failed
                    });
                    for p in j.pages.iter_mut().filter(|p| p.item.id == of) {
                        p.next = next.clone();
                    }
                },
            );
        }
    }

    // -------------------------------------------------------- playback ----

    /// Play `item` from `at_ms`: its details and poster first, for the
    /// player's About and Chapters; without them it plays all the same.
    fn play(&mut self, item: Item, at_ms: u64) {
        if self.api().is_none() || self.starting {
            return;
        }
        let (version, over, prefs) = (self.versions.get(&item.id).cloned(), self.tracks.clone(), self.prefs.clone());
        if system::headless() {
            // No server to ask: the page's details are what is known.
            let fetched = self.api().zip(self.pages.last().filter(|p| p.item.id == item.id)).and_then(|(api, p)| {
                let d = p.details.clone()?;
                Some(playing::Fetched { plan: playing::Plan::of(&api, &item.id, &d, version.as_deref(), &over, &prefs), details: d, poster: None })
            });
            return self.start_playing(item, at_ms, fetched);
        }
        self.starting = true;
        let cache = self.app.cache_storage().clone();
        let it = item.clone();
        self.ask(
            move |api| playing::fetch(&api, &it, &cache, version.as_deref(), &over, prefs),
            move |j, r| {
                j.starting = false;
                let r = r.map_err(|e| log::info!("jellyfin: playing without About and chapters: {e}")).ok();
                j.start_playing(item, at_ms, r);
            },
        );
    }

    fn start_playing(&mut self, mut item: Item, at_ms: u64, fetched: Option<playing::Fetched>) {
        let Some(api) = self.api() else { return };
        let title = if item.kind == Kind::Episode && !item.series_name.is_empty() { item.series_name.clone() } else { item.name.clone() };
        let server = self.session.server().map(|s| s.title().to_string()).unwrap_or_default();
        let subtitle = if item.kind == Kind::Episode { full_name(&item) } else { server };
        let (plan, about, chapters, streams) = match fetched {
            Some(f) => {
                let streams = f.details.streams(Some(&f.plan.source)).to_vec();
                // As long as the version played.
                item.run_time_ticks = f.details.version(Some(&f.plan.source)).and_then(|v| v.run_time_ticks).or(item.run_time_ticks);
                (f.plan, Some(playing::about(&item, &f.details, f.poster.as_deref())), playing::chapters(&f.details), streams)
            }
            None => (playing::Plan::direct(&api, &item.id), None, vec![], vec![]),
        };
        let url = plan.url.clone();
        // The token goes in the headers: the URL is logged and shown. The
        // sandbox's player takes no segments to skip yet.
        let headers = api.headers().into_iter().map(|(name, value)| player::Header { name, value }).collect();
        self.app.play(player::Play {
            url: url.clone(),
            title,
            subtitle: Some(subtitle),
            start_ms: Some(at_ms as i64),
            headers: Some(headers),
            about,
            chapters: (!chapters.is_empty()).then_some(chapters),
            trickplay: None,
            audio: None,
            subtitles: (!plan.subtitles.is_empty()).then_some(plan.subtitles),
            skip: None,
            audio_stream: plan.audio_stream,
            subtitle_stream: plan.subtitle_stream,
            subtitle_external: plan.subtitle_external,
        });
        let resume_ms = (at_ms > 0).then_some(at_ms);
        self.playing = Some(Playing { api, item, source: plan.source, streams, url, session: plan.session, started: false, resume_ms, last_ms: at_ms });
    }

    fn tell(&mut self, what: Report, position: u64, paused: bool) {
        let Some(p) = self.playing.as_mut().filter(|p| p.started) else { return };
        let position_ms = match p.resume_ms {
            Some(at) if position + 15_000 < at => at,
            _ => {
                p.resume_ms = None;
                position
            }
        };
        let told = Told { api: p.api.clone(), what, id: p.item.id.clone(), source: p.source.clone(), session: p.session.clone(), position_ms, paused };
        self.teller_job(Job::Tell(told));
    }

    fn teller_job(&mut self, job: Job) {
        if self.tell.is_none() {
            self.tell = teller(self.app.local_storage().clone());
        }
        if let Some((tx, _)) = &self.tell {
            let _ = tx.send(job);
        }
    }

    /// The shell's news of the title playing: opened (the first), then
    /// played, paused, and every few seconds in between.
    fn progress(&mut self, p: player::Event) {
        let Some(playing) = self.playing.as_mut().filter(|x| x.url == p.url) else { return };
        let what = if playing.started { Report::Progress } else { Report::Started };
        let position_ms = p.position_ms.max(0) as u64;
        playing.started = true;
        playing.last_ms = position_ms;
        self.tell(what, position_ms, p.paused.unwrap_or(false));
    }

    /// Playback is over, however it ended.
    fn ended(&mut self, r: player::Event) {
        let finished = r.finished.unwrap_or(false);
        if self.playing.as_ref().is_some_and(|p| p.url == r.url) {
            match &r.error {
                // Where it failed isn't where the viewer is: the server
                // keeps the last place it heard (nothing if it never
                // opened).
                Some(e) => {
                    let p = self.playing.as_ref().expect("checked above");
                    log::warn!("jellyfin: {} couldn't be played: {e}", p.item.id);
                    let why = playing::why_not_played(&p.item, e, &p.streams);
                    let last = p.last_ms;
                    self.tell(Report::Stopped, last, true);
                    // The shell has shown the player's error already.
                    if let Some(why) = why {
                        self.app.flash(why, Tone::Warning);
                    }
                }
                None => self.tell(Report::Stopped, r.position_ms.max(0) as u64, true),
            }
            let ended = self.playing.take().map(|p| p.item);
            // An episode seen to the end: the next one comes.
            if let Some(e) = ended.filter(|e| finished && r.error.is_none() && e.kind == Kind::Episode) {
                self.find_next(e);
            }
            // Next up changes with what was watched, once the server has
            // heard where it stopped.
            slint::Timer::single_shot(NEXT_UP_AFTER_PLAYBACK, || {
                with(|j| {
                    j.refresh_home_rows();
                    j.load_home();
                })
            });
        }
    }

    /// The episode after `ended`, counted down; nothing after the finale.
    fn find_next(&mut self, ended: Item) {
        let (series, id) = (ended.series_id.clone(), ended.id.clone());
        let here = self.here();
        self.ask(
            move |api| api.next_episode(&series, &id),
            move |j, r| match r {
                // The viewer has gone elsewhere meanwhile: not there.
                Ok(Some(_)) if j.here() != here => log::info!("jellyfin: moved on, no countdown"),
                Ok(Some(next)) => j.up_next(ended.id, next),
                Ok(None) => log::info!("jellyfin: that was the show's last episode"),
                // The viewer is back on the page, as without a next one.
                Err(e) => log::warn!("jellyfin: next episode: {}", explain(&e)),
            },
        );
    }

    /// Where the viewer is: what is open, and the focus in it.
    fn here(&self) -> (Place, Option<String>, usize, usize, usize) {
        (self.place(), self.pages.last().map(|p| p.item.id.clone()), self.nav.section, self.nav.item, self.nav.row)
    }

    /// Close the countdown, if it is up, without playing.
    fn cancel_next(&mut self) {
        if matches!(self.over.last(), Some(Over::Next(_))) {
            self.close_over();
            self.nav.pop();
        }
    }

    /// Show `next` over the app and count down to it.
    fn up_next(&mut self, after: String, next: Item) {
        if !self.over.is_empty() || self.playing.is_some() || self.starting || !self.visible {
            return;
        }
        log::info!("jellyfin: next episode {} in {} s", next.id, COUNTDOWN.as_secs());
        self.load_still(&next);
        self.open_over(Over::Next(Box::new(UpNext { after, item: next, ends: Instant::now() + COUNTDOWN, still: None })));
        self.ticker.start(slint::TimerMode::Repeated, Duration::from_millis(100), || with(|j| j.tick()));
    }

    /// A second of the countdown has gone.
    fn tick(&mut self) {
        match self.over.last() {
            Some(Over::Next(n)) if n.left() == 0 => self.play_next(),
            Some(Over::Next(_)) => {}
            _ => self.ticker.stop(),
        }
    }

    /// The episode counted down, now: its page takes the place of the one
    /// that ended.
    fn play_next(&mut self) {
        if !matches!(self.over.last(), Some(Over::Next(_))) {
            return;
        }
        let Some(Over::Next(n)) = self.over.pop() else { return };
        self.ticker.stop();
        self.nav.pop();
        self.scroll = 0.0;
        if let Some(p) = self.pages.last_mut().filter(|p| p.item.id == n.after) {
            p.item = n.item.clone();
            (p.details, p.children) = (None, vec![]);
            self.load_details(n.item.id.clone());
        }
        // Into the next season: the season under the page becomes it too.
        let below = self.pages.len().checked_sub(2).and_then(|i| self.pages.get(i));
        if let Some(old) = below.filter(|p| p.item.kind == Kind::Season && !n.item.season_id.is_empty() && p.item.id != n.item.season_id) {
            let (old, season) = (old.item.id.clone(), n.item.season_id.clone());
            self.ask(
                move |api| api.item(&season),
                move |j, r| {
                    let Ok(season) = r else { return };
                    let Some(p) = j.pages.iter_mut().find(|p| p.item.id == old) else { return };
                    let (series, id) = (p.series.clone(), season.id.clone());
                    (p.item, p.children, p.loading) = (season, vec![], true);
                    let of = id.clone();
                    j.ask(
                        move |api| api.episodes(&series, &id),
                        move |j, r| {
                            let Some(p) = j.pages.iter_mut().find(|p| p.item.id == of) else { return };
                            p.loading = false;
                            match r {
                                Ok(l) => p.children = l.items,
                                Err(e) => p.error = Some(explain(&e)),
                            }
                        },
                    );
                },
            );
        }
        self.play(n.item, 0);
    }

    /// The next episode's still, for the countdown.
    fn load_still(&mut self, item: &Item) {
        if !item.has_poster() {
            return;
        }
        let wanted = Wanted { pic: Pic::Primary, id: item.id.clone(), tag: item.poster_tag().map(String::from), size: self.on_screen(STILL) };
        let cache = self.app.cache_storage().clone();
        self.ask(
            move |api| wanted.get(&api, &cache),
            |j, r| {
                if let (Some(Over::Next(n)), Ok(Ok(b))) = (j.over.last_mut(), r) {
                    n.still = Some(b.image());
                }
            },
        );
    }

    /// Play item `id` from where it was left (a card on Home).
    /// What a Home URI names: a film or an episode plays from where it was
    /// left, a show (a featured title) opens on its page.
    fn open_id(&mut self, id: String) {
        if self.session.user().is_none() {
            return self.app.flash("Sign in to Jellyfin to play it", Tone::Info);
        }
        self.ask(
            move |api| api.item(&id),
            |j, r| match r {
                Ok(item) => j.open_or_play(item),
                Err(e) => j.app.flash(explain(&e), Tone::Warning),
            },
        );
    }

    /// A film or an episode plays from where it was left; a show, a
    /// season or a collection opens on its page.
    fn open_or_play(&mut self, item: Item) {
        if matches!(item.kind, Kind::Series | Kind::Season | Kind::BoxSet) {
            self.open(item, String::new());
        } else {
            let at = item.resume_ms();
            self.play(item, at);
        }
    }

    /// What a `tmdb://` URI names, found on the server by its TMDB id: a
    /// film or an episode plays from where it was left, a show opens on its
    /// page (also when the episode named isn't on the server).
    fn open_tmdb(&mut self, title: tmdb::Title) {
        if self.session.user().is_none() {
            return self.app.flash("Sign in to Jellyfin to play it", Tone::Info);
        }
        self.ask(
            move |api| {
                let Some(id) = api.by_tmdb(title.kind(), title.id())? else { return Ok(None) };
                if let tmdb::Title::Show { season: Some(s), episode: Some(e), .. } = title {
                    if let Some(episode) = api.episode_at(&id, s, e)? {
                        return Ok(Some((episode, None)));
                    }
                    return Ok(Some((api.item(&id)?, Some(format!("Season {s}, episode {e} isn't on your server")))));
                }
                Ok(Some((api.item(&id)?, None)))
            },
            move |j, r| match r {
                Ok(Some((item, missing))) => {
                    j.open_or_play(item);
                    if let Some(m) = missing {
                        j.app.flash(m, Tone::Info);
                    }
                }
                Ok(None) => {
                    let what = if matches!(title, tmdb::Title::Movie(_)) { "This film" } else { "This show" };
                    j.app.flash(format!("{what} isn't on your server"), Tone::Info);
                }
                Err(e) => j.app.flash(explain(&e), Tone::Warning),
            },
        );
    }

    /// What Jellyfin has on Home: Next up and the featured titles.
    fn refresh_home_rows(&mut self) {
        self.refresh_next_up();
        self.refresh_featured();
    }

    /// Fetch the featured titles and put them on Home (none takes them off).
    fn refresh_featured(&mut self) {
        if self.session.user().is_none() {
            return;
        }
        let store = self.app.local_storage().clone();
        self.ask(
            move |api| featured::fetch(&api, &store),
            |j, r| match r {
                Ok(titles) if titles.is_empty() => j.app.unpublish(featured::CHANNEL),
                Ok(titles) => j.app.publish(featured::row(&titles)),
                // Home keeps the titles it had.
                Err(e) => log::warn!("jellyfin: featured titles: {}", explain(&e)),
            },
        );
    }

    /// Fetch Next up and put it on Home (an empty list takes the row off).
    fn refresh_next_up(&mut self) {
        if self.session.user().is_none() {
            return;
        }
        let store = self.app.local_storage().clone();
        self.ask(
            move |api| next_up::fetch(&api, &store),
            |j, r| match r {
                Ok(items) if items.is_empty() => j.app.unpublish(next_up::CHANNEL),
                Ok(items) => j.app.publish(next_up::row(&items)),
                // Home keeps the row it had.
                Err(e) => log::warn!("jellyfin: Next up: {}", explain(&e)),
            },
        );
    }

    /// The app is stopped: give the server a moment to hear where playback
    /// stopped (Home stops playback, then the app).
    fn stopping(&mut self) {
        let Some((tx, thread)) = self.tell.take() else { return };
        drop(tx);
        let until = Instant::now() + STOP_WAIT;
        while !thread.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The server's word on an item after it was watched.
    fn item_changed(&mut self, item: Item) {
        // The show and season it is of have one more or less to watch.
        let above: Vec<String> = match item.kind {
            Kind::Episode => self.pages.iter().map(|p| &p.item).filter(|i| matches!(i.kind, Kind::Series | Kind::Season)).map(|i| i.id.clone()).collect(),
            _ => vec![],
        };
        if item.kind == Kind::Episode {
            self.load_targets();
        }
        for id in above {
            self.ask(
                move |api| api.item(&id),
                |j, r| {
                    if let Ok(i) = r {
                        j.item_changed(i)
                    }
                },
            );
        }
        let put = |i: &mut Item| {
            if i.id == item.id {
                *i = item.clone();
            }
        };
        self.libraries.iter_mut().flat_map(|l| l.items.iter_mut()).for_each(put);
        for p in &mut self.pages {
            put(&mut p.item);
            p.children.iter_mut().for_each(put);
        }
    }

    // ------------------------------------------------------------ view ----

    /// The page in front: its pictures, its buttons, and its shelf
    /// scrolled to keep the focused card in view.
    fn sync_page(&mut self, ui: &JellyfinWindow) {
        // Without a backdrop of its own, a season or an episode shows its
        // show's; and the same for a poster.
        // A person's page has their picture, not the film's behind it.
        let own = self.pages.last().is_some_and(|p| p.item.kind == Kind::Person);
        let chain: Vec<Item> = self.pages.iter().rev().take(if own { 1 } else { usize::MAX }).map(|p| p.item.clone()).collect();
        let backdrop = chain.iter().find(|i| i.backdrop_id().is_some()).cloned();
        let backdrop = backdrop.and_then(|i| self.page_backdrop(&i));
        ui.set_has_backdrop(backdrop.is_some());
        ui.set_backdrop(backdrop.unwrap_or_default());
        let poster = chain.iter().find(|i| i.has_poster()).cloned();
        let poster = poster.and_then(|i| self.page_poster(&i));
        ui.set_has_poster(poster.is_some());
        ui.set_poster(poster.unwrap_or_default());

        let icons = ui.global::<Icons>();
        let rows = self.page_rows();
        let buttons: Vec<PageButton> = rows
            .iter()
            .filter(|(_, a)| !matches!(a, Act::Child(_)))
            .map(|(r, _)| PageButton {
                label: r.label.as_str().into(),
                filled: r.icon == "heart-solid",
                icon: match r.icon {
                    "play" => icons.get_play(),
                    "restart" => icons.get_restart(),
                    "check" => icons.get_check(),
                    "subtitles" => icons.get_subtitles(),
                    "film" => icons.get_film(),
                    "heart" | "heart-solid" => HEART.into(),
                    _ => Default::default(),
                },
                caption: r.description.as_str().into(),
            })
            .collect();
        let b = buttons.len();
        update_model(&self.m_buttons, buttons);
        ui.set_focus_index(self.nav.row as i32);

        let Some(p) = self.pages.last() else { return };
        let (kind, title) = match p.item.kind {
            _ if p.of_people() => (3, "Cast & crew"),
            Kind::Person => (1, "On this server"),
            Kind::Series => (1, "Seasons"),
            Kind::Season => (2, "Episodes"),
            Kind::BoxSet if p.children.iter().all(|c| c.kind == Kind::Movie) => (1, "Films"),
            Kind::BoxSet => (1, "In this collection"),
            _ => (0, ""),
        };
        let n = if kind == 0 { 0 } else { p.children.len() };
        let (pitch, card) = if kind == 2 { (SHELF_EPISODE_PITCH, EPISODE.0 as f32) } else { (SHELF_PITCH, POSTER.0 as f32) };
        // Scrolled only when the focus would come within a card of an
        // edge, as far as the shelf goes.
        let mut scroll = p.shelf_scroll;
        if let Some(col) = self.nav.row.checked_sub(b).filter(|c| *c < n) {
            let left = col as f32 * pitch;
            if left - pitch < scroll {
                scroll = left - pitch;
            }
            if left + card + pitch > scroll + SHELF_VIEW {
                scroll = left + card + pitch - SHELF_VIEW;
            }
        }
        let end = (n as f32 * pitch - (pitch - card) - SHELF_VIEW).max(0.0);
        scroll = scroll.clamp(0.0, end);
        let first = ((scroll / pitch) as usize).saturating_sub(1);
        let shown: Vec<Item> = p.children.iter().take(n).skip(first).take((SHELF_VIEW / pitch).ceil() as usize + 3).cloned().collect();
        let show = p.item.clone();
        if let Some(p) = self.pages.last_mut() {
            p.shelf_scroll = scroll;
        }
        let tiles: Vec<PosterTile> = shown
            .iter()
            .map(|c| {
                let (title, subtitle, picture) = match c.kind {
                    Kind::Episode => {
                        let (title, subtitle) = (episode_label(c), episode_caption(c));
                        (title, subtitle, self.episode_still(c))
                    }
                    Kind::Season => {
                        let subtitle = match (c.played(), c.unplayed()) {
                            (true, _) => "Watched".to_string(),
                            (_, Some(n)) if n > 0 => plural(n, "episode") + " to watch",
                            _ => String::new(),
                        };
                        // A season without a poster shows its show's.
                        let picture = if c.has_poster() { self.poster(c) } else { self.poster(&show) };
                        (c.name.clone(), subtitle, picture)
                    }
                    Kind::Person => (c.name.clone(), c.role.clone(), self.poster(c)),
                    _ => {
                        let subtitle = c.production_year.map(|y| y.to_string()).unwrap_or_default();
                        (c.name.clone(), subtitle, self.poster(&c.poster_item()))
                    }
                };
                let (has_poster, poster, loading) = picture.tile();
                PosterTile {
                    title: title.into(),
                    subtitle: subtitle.into(),
                    has_poster,
                    poster,
                    loading,
                    progress: c.progress(),
                    watched: c.played() && c.kind != Kind::Season,
                    favorite: c.favorite() && c.kind != Kind::Season,
                }
            })
            .collect();
        update_model(&self.m_shelf, tiles);
        update_model(&self.m_rows, Vec::new());
        let facts = match self.pages.last().filter(|p| !p.cast) {
            Some(p) => {
                let d = p.details.as_ref();
                PageFacts {
                    facts: d.map(title::facts).unwrap_or_default().into(),
                    badges: ModelRc::new(VecModel::from(title::badges(self.streams_of(p)).into_iter().map(SharedString::from).collect::<Vec<_>>())),
                    tracks: title::tracks(self.streams_of(p)).into(),
                }
            }
            None => PageFacts::default(),
        };
        ui.set_page_facts(facts);
        ui.set_shelf_kind(kind);
        ui.set_shelf_title(title.into());
        ui.set_shelf_first(first as i32);
        ui.set_shelf_scroll(scroll);
    }

    fn page_poster(&mut self, item: &Item) -> Option<slint::Image> {
        let failed = format!("{}@page", item.id);
        match &self.page_poster {
            Some((id, _, Some(p))) if *id == item.id => return Some(p.clone()),
            // Asked, unless the answer was dropped since.
            Some((id, epoch, None)) if *id == item.id && *epoch == self.epoch => {}
            _ if self.posters_failed.waiting(&failed, Instant::now()) => {}
            _ => {
                self.page_poster = Some((item.id.clone(), self.epoch, None));
                let asked = item.id.clone();
                let wanted = Wanted { pic: Pic::Primary, id: item.id.clone(), tag: item.poster_tag().map(String::from), size: self.on_screen(PAGE_POSTER) };
                let cache = self.app.cache_storage().clone();
                self.ask(
                    move |api| wanted.get(&api, &cache),
                    move |j, r| {
                        let lasting = match (&mut j.page_poster, r) {
                            (Some((id, _, slot)), Ok(Ok(b))) if *id == asked => {
                                *slot = Some(b.image());
                                return;
                            }
                            (_, Ok(Ok(_))) => return,
                            (_, Ok(Err(e))) => {
                                log::info!("jellyfin: poster {asked}: {e}");
                                true
                            }
                            (_, Err(e)) => {
                                log::info!("jellyfin: poster {asked}: {e}");
                                pictures::lasting(&e)
                            }
                        };
                        if j.page_poster.as_ref().is_some_and(|(id, _, _)| *id == asked) {
                            j.page_poster = None;
                        }
                        if let Some(wait) = j.posters_failed.failed(format!("{asked}@page"), lasting, Instant::now()) {
                            wake_in(wait);
                        }
                    },
                );
            }
        }
        self.poster(item).image()
    }

    /// The backdrop of item `of`, if it is here: it is then the last used.
    fn backdrop(&mut self, of: &str) -> Option<slint::Image> {
        let i = self.backdrops.iter().position(|(id, _)| id == of)?;
        let b = self.backdrops.remove(i)?;
        let image = b.1.clone();
        self.backdrops.push_back(b);
        Some(image)
    }

    /// The backdrop standing for `item` (`Item::backdrop_id`), if it is
    /// here; asked for if not, unless it is on its way or the server
    /// couldn't give it lately.
    fn page_backdrop(&mut self, item: &Item) -> Option<slint::Image> {
        let of = item.backdrop_id()?;
        if let Some(b) = self.backdrop(of) {
            return Some(b);
        }
        let asked = self.backdrop_asked.as_ref().is_some_and(|(id, epoch)| id == of && *epoch == self.epoch);
        if asked || self.backdrops_failed.waiting(of, Instant::now()) {
            return None;
        }
        self.backdrop_asked = Some((of.to_string(), self.epoch));
        let asked = of.to_string();
        let wanted = Wanted { pic: Pic::Backdrop, id: of.to_string(), tag: item.backdrop_tag().map(String::from), size: self.on_screen(BACKDROP) };
        let cache = self.app.cache_storage().clone();
        self.ask(
            move |api| {
                // Kept on the disk as the server sent it, shaded here.
                wanted.get(&api, &cache).map(|r| {
                    r.map(|d| match d {
                        Decoded::Rgb(mut p) => {
                            pictures::shade_backdrop(&mut p);
                            p
                        }
                        Decoded::Rgba(_) => unreachable!("a backdrop is decoded without transparency"),
                    })
                })
            },
            move |j, r| {
                if j.backdrop_asked.as_ref().is_some_and(|(id, _)| *id == asked) {
                    j.backdrop_asked = None;
                }
                let lasting = match r {
                    // Kept though the focus moved on meanwhile: it may come
                    // back.
                    Ok(Ok(b)) => {
                        j.backdrops_failed.here(&asked);
                        return j.keep_backdrop(asked, slint::Image::from_rgb8(b));
                    }
                    Ok(Err(e)) => {
                        log::info!("jellyfin: backdrop {asked}: {e}");
                        true
                    }
                    Err(e) => {
                        log::info!("jellyfin: backdrop {asked}: {e}");
                        pictures::lasting(&e)
                    }
                };
                if let Some(wait) = j.backdrops_failed.failed(asked, lasting, Instant::now()) {
                    wake_in(wait);
                }
            },
        );
        None
    }

    fn keep_backdrop(&mut self, id: String, image: slint::Image) {
        let bytes = |i: &slint::Image| {
            let s = i.size();
            s.width as usize * s.height as usize * 3
        };
        self.backdrops.retain(|(i, _)| *i != id);
        self.backdrops.push_back((id, image));
        while self.backdrops.len() > 1 && self.backdrops.iter().map(|(_, i)| bytes(i)).sum::<usize>() > BACKDROPS_BYTES {
            self.backdrops.pop_front();
        }
    }

    /// The poster of `item` if it is here; asked for if not.
    fn poster(&mut self, item: &Item) -> Picture {
        self.picture(item, POSTER)
    }

    /// An episode's own picture, a still, at its size on a season's shelf.
    fn episode_still(&mut self, item: &Item) -> Picture {
        self.picture(item, EPISODE)
    }

    /// The picture of `item` at `size` (2:3 posters, or 16:9 stills) if
    /// it is here; asked for if not. Posters and stills are kept together.
    fn picture(&mut self, item: &Item, size: (u32, u32)) -> Picture {
        match item.poster_tag() {
            Some(tag) => self.picture_of(&item.id, Some(tag), Pic::Primary, size),
            None => Picture::Missing,
        }
    }

    /// A Next up card's picture (16:9): an episode's own, else the
    /// backdrop of the film or of the show.
    fn card_picture(&mut self, item: &Item) -> Picture {
        if item.kind == Kind::Episode && item.has_poster() {
            return self.picture(item, CARD);
        }
        match item.backdrop_id() {
            Some(id) => self.picture_of(id, item.backdrop_tag(), Pic::Backdrop, CARD),
            None => Picture::Missing,
        }
    }

    /// Picture `pic` of item `id` at `size`, if it is here; asked for if
    /// not.
    fn picture_of(&mut self, id: &str, tag: Option<&str>, pic: Pic, size: (u32, u32)) -> Picture {
        let key = match pic {
            Pic::Primary if size == POSTER => id.to_string(),
            Pic::Primary => format!("{id}@{}x{}", size.0, size.1),
            Pic::Backdrop => format!("{id}#backdrop@{}x{}", size.0, size.1),
            Pic::Logo => format!("{id}#logo"),
            Pic::Avatar => format!("{id}#avatar@{}x{}", size.0, size.1),
        };
        if let Some(p) = self.posters.get(&key) {
            let p = p.clone();
            if let Some(i) = self.poster_order.iter().position(|x| *x == key) {
                if let Some(id) = self.poster_order.remove(i) {
                    self.poster_order.push_back(id);
                }
            }
            return p.map_or(Picture::Coming, Picture::Here);
        }
        if system::headless() || self.posters_failed.waiting(&key, Instant::now()) {
            return Picture::Missing;
        }
        let Some(api) = self.api() else { return Picture::Missing };
        let wanted = Wanted { pic, id: id.to_string(), tag: tag.map(String::from), size: self.on_screen(size) };
        let cache = self.app.cache_storage().clone();
        let workers = self.queue.get_or_insert_with(|| Workers::start(POSTER_WORKERS, cache, || later(Jellyfin::pictures_done)));
        let mut forgotten: Vec<String> = workers.ask(self.epoch, api, wanted, key.clone()).into_iter().collect();
        self.posters.insert(key.clone(), None);
        self.poster_order.push_back(key);
        if self.poster_order.len() > POSTERS_KEPT {
            forgotten.extend(self.poster_order.pop_front());
        }
        for id in forgotten {
            self.posters.remove(&id);
            self.poster_order.retain(|x| *x != id);
        }
        Picture::Coming
    }

    /// The workers' pictures done since the last time, all at once: one
    /// redraw for them all.
    fn pictures_done(&mut self) {
        let Some(workers) = self.queue.clone() else { return };
        let now = Instant::now();
        for done in workers.take_done() {
            // One of before a relaunch: launched() forgot it was asked.
            if done.epoch != self.epoch {
                continue;
            }
            match done.result {
                Ok(b) => {
                    if let Some(slot) = self.posters.get_mut(&done.key) {
                        *slot = Some(b.image());
                    }
                    self.posters_failed.here(&done.key);
                }
                Err(f) => {
                    log::info!("jellyfin: picture {}: {}", done.key, f.why);
                    self.posters.remove(&done.key);
                    self.poster_order.retain(|k| *k != done.key);
                    if let Some(wait) = self.posters_failed.failed(done.key, f.lasting, now) {
                        wake_in(wait);
                    }
                }
            }
        }
    }

    /// Home's featured titles, if it has some.
    fn featured(&self) -> Option<&Shelf> {
        self.home.rows.first().filter(|r| r.kind == ShelfKind::Featured)
    }

    /// The featured title shown: Watch's, or the one whose turn it is.
    fn featured_shown(&self) -> Option<(usize, usize)> {
        let n = self.featured()?.items.len();
        Some((self.nav.home_cols.first().copied().unwrap_or(0).min(n.saturating_sub(1)), n))
    }

    /// Home's rows under the featured title (Next up, Favorites), their
    /// cards placed (each row slid to keep its focused card in view); the
    /// focused card's index in the cards, and whether Watch has the focus.
    fn home_cards(&mut self) -> (Vec<HomeHead>, Vec<HomeCard>, i32, bool) {
        self.scroll = 0.0;
        let row = self.nav.home_row.min(self.home.rows.len().saturating_sub(1));
        let on_watch = self.nav.in_content && row == 0 && self.featured().is_some();
        let shelves: Vec<usize> = (0..self.home.rows.len()).filter(|&r| self.home.rows[r].kind != ShelfKind::Featured).collect();
        let lift = self.home_lift();
        let (mut heads, mut cards, mut focus) = (Vec::new(), Vec::new(), -1);
        for (k, &r) in shelves.iter().enumerate() {
            let y = k as f32 * HOME_ROW_PITCH - lift;
            let kind = self.home.rows[r].kind;
            let items = self.home.rows[r].items.clone();
            let col = self.nav.home_cols.get(r).copied().unwrap_or(0).min(items.len().saturating_sub(1));
            // The focus moves right until the third card, then the row.
            let off = col.saturating_sub(CARD_ACROSS - 2).min(items.len().saturating_sub(CARD_ACROSS));
            for (c, i) in items.iter().enumerate() {
                let picture = if c + 1 >= off && c <= off + CARD_ACROSS + 1 { self.card_picture(i) } else { Picture::Coming };
                let (has_poster, poster, loading) = picture.tile();
                let left = Some(i.resume_ms()).filter(|at| *at > 0).and_then(|at| i.runtime_ms().map(|t| format!("{} left", minutes(t.saturating_sub(at)))));
                let (name, sub) = match (i.kind, i.parent_index_number, i.index_number) {
                    (Kind::Episode, Some(s), Some(e)) if !i.series_name.is_empty() => {
                        let at = format!("S{s} · E{e}");
                        (i.series_name.clone(), left.map(|l| format!("{at} · {l}")).unwrap_or(at))
                    }
                    _ => (i.name.clone(), left.or(i.production_year.map(|y| y.to_string())).unwrap_or_default()),
                };
                cards.push(HomeCard {
                    tile: PosterTile {
                        title: name.into(),
                        subtitle: sub.into(),
                        has_poster,
                        poster,
                        loading,
                        progress: i.progress(),
                        watched: false,
                        // The row says so already.
                        favorite: i.favorite() && kind != ShelfKind::Favorites,
                    },
                    x: 96.0 + (c as f32 - off as f32) * CARD_PITCH,
                    y,
                    w: CARD.0 as f32,
                    h: CARD.1 as f32,
                });
                if self.nav.in_content && row == r && c == col {
                    focus = cards.len() as i32 - 1;
                }
            }
            heads.push(HomeHead { title: self.home.rows[r].title.clone().into(), y });
        }
        (heads, cards, focus, on_watch)
    }

    /// Search's rows, placed in the screen's coordinates before scrolling:
    /// the heads, the cards, the focused card's index in them (-1: none),
    /// and how far the rows scroll (none until the focus is past the first).
    fn search_cards(&mut self) -> (Vec<HomeHead>, Vec<HomeCard>, i32, f32) {
        let rows = self.found_rows();
        self.nav.home_cols.resize(rows.len(), 0);
        let on = self.nav.in_content && !self.nav.on_bar;
        let focused = self.nav.home_row.min(rows.len() - 1);
        let (mut heads, mut cards, mut focus, mut scroll) = (Vec::new(), Vec::new(), -1, 0.0);
        let (mut top, mut start) = (SEARCH_TOP, 0);
        for (r, &(group, n)) in rows.iter().enumerate() {
            let (size, pitch, across, height) =
                if group.wide() { (CARD, CARD_PITCH, CARD_ACROSS, CARD.1 as f32) } else { (POSTER, POSTER_PITCH, COLUMNS, POSTER.1 as f32) };
            let col = self.nav.home_cols[r].min(n - 1);
            // The focus moves right until the third card, then the row.
            let off = col.saturating_sub(across - 2).min(n.saturating_sub(across));
            if r == focused && on && r > 0 {
                scroll = top - SEARCH_FOCUS_Y;
            }
            let items: Vec<Item> = self.libraries[self.nav.section].items.iter().skip(start).take(n).cloned().collect();
            for (c, i) in items.iter().enumerate() {
                let near = c + 1 >= off && c <= off + across + 1;
                let picture = match (near, group) {
                    (false, _) => Picture::Coming,
                    (_, results::Group::Episodes) => self.card_picture(i),
                    _ => self.poster(i),
                };
                let (has_poster, poster, loading) = picture.tile();
                let subtitle = match group {
                    results::Group::Episodes => results::episode_line(i),
                    results::Group::Collections => "Collection".into(),
                    results::Group::People => String::new(),
                    _ => i.production_year.map(|y| y.to_string()).unwrap_or_default(),
                };
                cards.push(HomeCard {
                    tile: PosterTile {
                        title: i.name.as_str().into(),
                        subtitle: subtitle.into(),
                        has_poster,
                        poster,
                        loading,
                        progress: i.progress(),
                        watched: i.played() && i.kind != Kind::Episode,
                        favorite: i.favorite(),
                    },
                    x: 96.0 + (c as f32 - off as f32) * pitch,
                    y: top + SEARCH_HEAD,
                    w: size.0 as f32,
                    h: size.1 as f32,
                });
                if on && r == focused && c == col {
                    focus = cards.len() as i32 - 1;
                }
            }
            heads.push(HomeHead { title: group.title().into(), y: top });
            top += SEARCH_HEAD + height + SEARCH_CAPTION + SEARCH_GAP;
            start += n;
        }
        (heads, cards, focus, scroll)
    }

    /// How far Home's rows slide up: once the focus is on the second, the
    /// featured title is out of the way.
    fn home_lift(&self) -> f32 {
        let past_first = self.nav.in_content
            && self.home.rows.iter().enumerate().filter(|(_, s)| s.kind != ShelfKind::Featured).skip(1).any(|(r, _)| r == self.nav.home_row);
        if past_first {
            HOME_LIFT
        } else {
            0.0
        }
    }

    /// The next featured title, every `FEATURED_EVERY`, while Home is on
    /// screen and Watch hasn't the focus: OK must play what is seen.
    fn featured_turn(&mut self) {
        let on_home = self.visible && self.over.is_empty() && self.place() == Place::Library && self.on_home();
        let Some((i, n)) = self.featured_shown() else { return };
        if !on_home || n < 2 || (self.nav.in_content && self.nav.home_row == 0) {
            return;
        }
        self.nav.home_cols.resize(self.home.rows.len(), 0);
        self.nav.home_cols[0] = (i + 1) % n;
    }

    /// Home's top: the focused card's title, what it is, its overview and,
    /// once the focus rests on it, its backdrop.
    fn home_hero(&mut self, ui: &JellyfinWindow) {
        if !self.featured_timer.running() {
            self.featured_timer.start(slint::TimerMode::Repeated, FEATURED_EVERY, || with(|j| j.featured_turn()));
        }
        // Slid out of the way by the rows under it.
        let shown = self.featured_shown().filter(|_| self.home_lift() == 0.0);
        ui.set_featured_count(shown.map_or(0, |(_, n)| n as i32));
        ui.set_featured_index(shown.map_or(0, |(i, _)| i as i32));
        let item = shown.and_then(|(i, _)| self.featured().map(|f| f.items[i].clone()));
        ui.set_has_featured(item.is_some());
        let Some(i) = item else {
            ui.set_heading("".into());
            ui.set_info("".into());
            ui.set_overview("".into());
            ui.set_has_hero_logo(false);
            ui.set_has_backdrop(false);
            return;
        };
        let logo = if i.has_logo() { self.picture_of(&i.id, i.logo_tag(), Pic::Logo, HERO_LOGO) } else { Picture::Missing };
        // While the logo is on its way, neither it nor the title: no title
        // replaced by a logo a moment later.
        let (has_logo, logo, logo_coming) = logo.tile();
        ui.set_has_hero_logo(has_logo);
        ui.set_hero_logo(logo);
        ui.set_hero_logo_coming(logo_coming);
        let (title, mut info) = match i.kind {
            Kind::Episode if !i.series_name.is_empty() => {
                let mut d = vec![full_name(&i)];
                d.extend(i.runtime_ms().map(minutes));
                (i.series_name.clone(), d.join(" · "))
            }
            _ => (i.name.clone(), details(&i, None)),
        };
        if let (at, Some(t)) = (i.resume_ms(), i.runtime_ms()) {
            if at > 0 {
                info = format!("{info} · {} left", minutes(t.saturating_sub(at)));
            }
        }
        ui.set_heading(title.into());
        ui.set_info(info.into());
        ui.set_overview(i.overview.clone().into());

        let want = i.backdrop_id().map(String::from);
        if want != self.backdrop_wanted {
            self.backdrop_wanted = want.clone();
            self.backdrop_rest.stop();
            match want {
                // Shown lately: at once.
                Some(id) if self.backdrops.iter().any(|(b, _)| *b == id) => {}
                Some(id) => self.backdrop_rest.start(slint::TimerMode::SingleShot, BACKDROP_REST, move || {
                    with(|j| {
                        if j.backdrop_wanted.as_deref() == Some(id.as_str()) && j.place() == Place::Library && j.on_home() {
                            j.page_backdrop(&i);
                        }
                    })
                }),
                None => self.backdrop_shown = None,
            }
        }
        // The last one stays until the next is here: no flash of black.
        if let Some(b) = self.backdrop_wanted.clone().and_then(|w| self.backdrop(&w)) {
            self.backdrop_shown = Some(b);
            // Once it is here, the next title's: its turn shows it at once.
            if let Some((at, n)) = shown.filter(|(_, n)| *n > 1) {
                let next = self.featured().map(|f| f.items[(at + 1) % n].clone());
                if let Some(next) = next.filter(|_| self.backdrop_asked.is_none()) {
                    self.page_backdrop(&next);
                }
            }
        }
        ui.set_has_backdrop(self.backdrop_shown.is_some());
        ui.set_backdrop(self.backdrop_shown.clone().unwrap_or_default());
    }

    /// Scroll so that row `row` of `n`, `pitch` high, shows with a little
    /// of its neighbours.
    fn scroll_to(&mut self, row: usize, n: usize, pitch: f32, top: f32) -> f32 {
        let viewport = 1080.0 - top;
        let content = n as f32 * pitch + 48.0;
        let at = row as f32 * pitch;
        let margin = if pitch > 200.0 { 40.0 } else { pitch };
        let mut s = self.scroll;
        s = s.max(at + pitch + margin - viewport).min(at - margin.min(at));
        self.scroll = s.clamp(0.0, (content - viewport).max(0.0));
        self.scroll
    }

    /// Push the state to the window.
    fn sync(&mut self) {
        let c = self.counts();
        self.nav.clamp(&c);
        let Some(ui) = self.ui.upgrade() else { return };
        let place = self.place();
        let section = self.nav.section;
        let home = place == Place::Library && self.on_home();
        let grid = place == Place::Library && !home;
        let searching = self.nav.on_search();
        let next = match self.over.last() {
            Some(Over::Next(n)) => Some((n.item.clone(), n.left(), n.still.clone(), n.progress())),
            _ => None,
        };
        let top = if next.is_some() {
            UP_NEXT_LIST_TOP
        } else if self.code().is_some() {
            CODE_LIST_TOP
        } else if grid {
            SEARCH_LIST_TOP
        } else {
            LIST_TOP[place as usize]
        };
        ui.set_place(place as i32);
        ui.set_section(section as i32);
        ui.set_section_kind(if home {
            3
        } else if searching {
            1
        } else {
            0
        });
        ui.set_in_content(self.nav.in_content);
        ui.set_on_bar(self.nav.on_bar);
        ui.set_on_avatar(self.nav.on_avatar);
        let account = matches!(self.over.last(), Some(Over::Account));
        ui.set_account(account);
        self.sync_avatar(&ui, if account { AVATAR_PANEL } else { AVATAR_HEADER });
        let rail = self.rail();
        ui.set_rail(rail.is_some());
        ui.set_on_rail(self.nav.on_rail);
        ui.set_letter(if self.nav.on_rail { self.nav.letter } else { rail.unwrap_or(0) } as i32);
        ui.set_jumping(self.libraries.get(self.nav.section).is_some_and(|l| l.want.is_some()));
        ui.set_query(self.query.as_str().into());
        let s = self.sort();
        let found = self.libraries.get(self.nav.section).and_then(|l| l.found);
        ui.set_sort_text(filter::bar_text(s, &self.filter(), found).into());

        let (mut title, mut info, mut overview, mut empty) = (String::new(), String::new(), String::new(), String::new());
        match place {
            Place::Over if next.is_some() => {
                let n = &next.as_ref().expect("checked").0;
                title = if n.series_name.is_empty() { n.name.clone() } else { n.series_name.clone() };
                info = [Some(full_name(n)), n.runtime_ms().map(minutes)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                overview = n.overview.clone();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Sort)) => {
                let name = self.views.get(self.nav.section).map(|v| v.name.as_str()).unwrap_or_default();
                title = format!("Sort and filter {name}");
                info = "Kept for this library.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Genre)) => {
                title = "Genre".into();
                info = "Only the titles of this genre.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Tracks)) => {
                title = "Audio & subtitles".into();
                info = "For this title, until the app closes. Otherwise your Jellyfin settings choose.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Audio)) => {
                title = "Audio".into();
                info = "The sound it starts with.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Subtitles)) => {
                title = "Subtitles".into();
                info = "Shown from the start. You can still change them while it plays.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Versions)) => {
                title = "Version".into();
                info = "The file that plays, until the app closes. Otherwise the server's first.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Decade)) => {
                title = "Decade".into();
                info = "Only the titles released in these ten years.".into();
            }
            Place::Over if self.code().is_some() => {
                title = "Enter this code on your phone".into();
                info = "Open Jellyfin there, signed in. In your profile, choose Quick Connect and enter the code. This screen then goes on by itself.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Account)) => {
                title = self.session.user().map(|u| u.name.clone()).unwrap_or_default();
                info = self.session.server().map(|s| format!("{} · {}", s.title(), s.url)).unwrap_or_default();
            }
            Place::Over if matches!(self.over.last(), Some(Over::ServerSettings)) => {
                title = "Server settings".into();
                info = self.session.server().map(|s| format!("{} · {}", s.title(), s.url)).unwrap_or_default();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Ask(_))) => {
                let Some(Over::Ask(q)) = self.over.last() else { unreachable!() };
                (title, info, _) = self.question(*q);
            }
            Place::Pick => {
                (title, info) = match self.picker() {
                    Some(Picker::Servers) => ("Choose your server".into(), if self.found.is_empty() { String::new() } else { "Found on your network".into() }),
                    Some(Picker::Pictures) => ("Choose a picture".into(), "Shown here and in Jellyfin's other apps.".into()),
                    _ if !self.users_known => ("Who's watching?".into(), "Loading…".into()),
                    _ => ("Who's watching?".into(), String::new()),
                };
                match self.picker() {
                    Some(Picker::Pictures) if self.busy => info = "Saving your picture…".into(),
                    // Loading the users: "Loading…" says it already.
                    Some(Picker::Users) if !self.users_known => {}
                    _ if self.busy => info = "Connecting…".into(),
                    _ => {}
                }
                empty = self.error.clone().unwrap_or_default();
            }
            // A server to add.
            Place::Over => {
                title = "Connect to your server".into();
                info = "Enter the address you open in a browser to use Jellyfin.".into();
                empty = match (&self.error, self.busy) {
                    (Some(e), _) => e.clone(),
                    (None, true) if self.addressing() => format!("Connecting to {}…", self.typed_server),
                    (None, true) => "Connecting…".into(),
                    _ => String::new(),
                };
            }
            Place::Library if home => {
                title = "Home".into();
                if self.home.rows.is_empty() {
                    empty = if self.home.loaded {
                        "Films and episodes you start, and what is new in your libraries, show here.".into()
                    } else {
                        "Loading…".into()
                    };
                }
            }
            Place::Library => {
                let view = self.views.get(section);
                title = match view {
                    Some(v) => v.name.clone(),
                    None => SEARCH.into(),
                };
                if let Some(l) = self.libraries.get(section).filter(|_| grid) {
                    if l.items.is_empty() {
                        empty = match (&l.error, l.next) {
                            (Some(e), _) => e.clone(),
                            _ if searching && self.query.is_empty() => "Find a film, show, episode, person or collection by its name.".into(),
                            (None, None) if searching => "Searching…".into(),
                            (None, None) => "Loading…".into(),
                            _ if searching => format!("Nothing matches “{}”.", self.query),
                            _ if !self.filter().is_empty() => "No titles match these filters.".into(),
                            _ => match view.map(|v| v.kind) {
                                Some(ViewKind::Films) => "This library has no films.".into(),
                                Some(ViewKind::Shows) => "This library has no shows.".into(),
                                Some(ViewKind::Collections) => "This library has no collections.".into(),
                                _ => "This library is empty.".into(),
                            },
                        };
                    }
                }
            }
            Place::Page => {
                if let Some(p) = self.pages.last() {
                    title = full_name(&p.item);
                    info = if p.cast { "Cast & crew".into() } else { details(&self.item_of(p), p.details.as_ref()) };
                    overview = if p.cast { String::new() } else { p.item.overview.clone() };
                    // On a season's episode: its own title, air date and overview.
                    let buttons = self.page_rows().iter().filter(|(_, a)| !matches!(a, Act::Child(_))).count();
                    let focused = self.nav.row.checked_sub(buttons).and_then(|c| p.children.get(c));
                    if let Some(e) = focused.filter(|_| p.item.kind == Kind::Season) {
                        title = full_name(e);
                        info = episode_info(e);
                        overview = e.overview.clone();
                    }
                    if !p.playable() && p.children.is_empty() {
                        empty = match (&p.error, p.loading) {
                            (Some(e), _) => e.clone(),
                            (None, true) => "Loading…".into(),
                            _ if p.item.kind == Kind::Person => "None of their films or shows is on this server.".into(),
                            _ => "Nothing to watch here.".into(),
                        };
                    }
                }
            }
        }
        ui.set_heading(title.into());
        ui.set_info(info.into());
        ui.set_overview(overview.into());
        ui.set_empty_text(empty.into());
        ui.set_error(place == Place::Over && self.error.is_some());
        ui.set_step(match self.over.last() {
            Some(
                Over::Account
                | Over::ServerSettings
                | Over::Ask(_)
                | Over::Sort
                | Over::Genre
                | Over::Decade
                | Over::Tracks
                | Over::Audio
                | Over::Subtitles
                | Over::Versions,
            ) => 0,
            _ if self.addressing() => 1,
            _ => 2,
        });
        ui.set_code(self.code().map(|c| c.text.as_str()).unwrap_or_default().into());
        ui.set_up_next(next.is_some());
        if let Some((_, left, still, progress)) = &next {
            let (left, progress) = (*left, *progress);
            ui.set_countdown(left as i32);
            ui.set_countdown_progress(progress);
            ui.set_has_still(still.is_some());
            ui.set_still(still.clone().unwrap_or_default());
        }

        if place == Place::Page {
            self.sync_page(&ui);
            return;
        }
        if place == Place::Pick {
            self.sync_pick(&ui);
            return;
        }
        update_model(&self.m_cards, Vec::new());
        update_model(&self.m_buttons, Vec::new());
        update_model(&self.m_shelf, Vec::new());

        if home {
            let (heads, tiles, focus, on_watch) = self.home_cards();
            update_model(&self.m_heads, heads);
            update_model(&self.m_home, tiles);
            ui.set_focus_index(focus);
            ui.set_on_watch(on_watch);
            ui.set_scroll(self.scroll);
            self.home_hero(&ui);
            return;
        }
        if grid && searching && !self.found_rows().is_empty() {
            let (heads, cards, focus, scroll) = self.search_cards();
            update_model(&self.m_tiles, Vec::new());
            update_model(&self.m_heads, heads);
            update_model(&self.m_home, cards);
            self.scroll = scroll;
            ui.set_focus_index(focus);
            ui.set_first(0);
            ui.set_scroll(scroll);
            return;
        }
        if grid {
            update_model(&self.m_heads, Vec::new());
            update_model(&self.m_home, Vec::new());
            let item = self.nav.item;
            // At the top (the tabs and the bar showing) until the focus is
            // past the first row; then the focused row at one height.
            let row = item / COLUMNS;
            let scroll = if !self.nav.in_content || self.nav.on_bar || row == 0 { 0.0 } else { GRID_TOP + row as f32 * POSTER_ROW - GRID_FOCUS_Y };
            self.scroll = scroll;
            let first = (((scroll - GRID_TOP).max(0.0) / POSTER_ROW) as usize).saturating_sub(1) * COLUMNS;
            let shown: Vec<Item> = self.libraries[section].items.iter().skip(first).take(5 * COLUMNS).cloned().collect();
            // Asked for last, loaded first: the top of the screen.
            let mut tiles: Vec<PosterTile> = shown
                .iter()
                .rev()
                .map(|i| {
                    let poster = self.poster(i);
                    let subtitle = match (i.kind, i.unplayed()) {
                        // Films and shows together: which one it is.
                        (k, _) if searching => {
                            let what = if k == Kind::Series { "Show" } else { "Film" };
                            i.production_year.map(|y| format!("{what} · {y}")).unwrap_or_else(|| what.into())
                        }
                        (Kind::Series, Some(n)) if n > 0 => plural(n, "episode"),
                        (Kind::BoxSet, _) => "Collection".into(),
                        _ => i.production_year.map(|y| y.to_string()).unwrap_or_default(),
                    };
                    let (has_poster, poster, loading) = poster.tile();
                    PosterTile {
                        title: i.name.as_str().into(),
                        subtitle: subtitle.into(),
                        has_poster,
                        poster,
                        loading,
                        progress: i.progress(),
                        watched: i.played(),
                        favorite: i.favorite(),
                    }
                })
                .collect();
            tiles.reverse();
            update_model(&self.m_tiles, tiles);
            ui.set_focus_index(item as i32);
            ui.set_first(first as i32);
            ui.set_scroll(scroll);
            return;
        }
        let rows = self.rows();
        let focus = if place == Place::Library { self.nav.item } else { self.nav.row };
        let pitch = if place == Place::Over && next.is_none() { SETUP_ROW } else { ROW };
        let scroll = self.scroll_to(focus, rows.len(), pitch, top);
        let first = ((scroll / pitch) as usize).saturating_sub(1);
        let count = ((1080.0 - top) / pitch).ceil() as usize + 3;
        let icons = ui.global::<Icons>();
        let icon = |name: &str| match name {
            "keyboard" => icons.get_keyboard(),
            "accessibility" => icons.get_accessibility(),
            "ethernet" => icons.get_ethernet(),
            "play" => icons.get_play(),
            "restart" => icons.get_restart(),
            "folder" => icons.get_folder(),
            "phone" => icons.get_phone(),
            "chevron-left" => icons.get_chevron_left(),
            "check" => icons.get_check(),
            "info" => icons.get_info(),
            _ => Default::default(),
        };
        let rows: Vec<SettingRow> = rows
            .into_iter()
            .skip(first)
            .take(count)
            .map(|r| SettingRow {
                label: r.label.into(),
                value: r.value.into(),
                description: r.description.into(),
                icon: icon(r.icon),
                tone: r.tone,
                kind: if r.switch.is_some() { 1 } else { 2 },
                on: r.switch.unwrap_or_default(),
                ..Default::default()
            })
            .collect();
        update_model(&self.m_rows, rows);
        ui.set_focus_index(focus as i32);
        ui.set_first(first as i32);
        ui.set_scroll(scroll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_names() {
        assert_eq!(minutes(5_520_000), "1 h 32 min");
        assert_eq!(minutes(20_000), "1 min");
        assert_eq!(plural(1, "episode"), "1 episode");
        assert_eq!(fmt_duration(3_723_000), "1:02:03");
        let mut e = Item::default();
        e.name = "Pilot".into();
        e.kind = Kind::Episode;
        (e.parent_index_number, e.index_number) = (Some(1), Some(2));
        assert_eq!(full_name(&e), "S1 · E2 · Pilot");
        e.kind = Kind::Movie;
        assert_eq!(full_name(&e), "Pilot");
    }

    #[test]
    fn episodes_are_labelled_with_number_and_date() {
        let e: Item = serde_json::from_value(serde_json::json!({
            "Id": "a", "Name": "Pilot", "Type": "Episode", "IndexNumber": 5, "PremiereDate": "2024-03-12T00:00:00.0000000Z",
            "RunTimeTicks": 36_000_000_000u64, "UserData": {"PlaybackPositionTicks": 12_000_000_000u64}
        }))
        .unwrap();
        assert_eq!(episode_label(&e), "E5 · Pilot");
        assert_eq!(episode_caption(&e), "40 min left · 12 Mar 2024");
        assert_eq!(episode_info(&e), "12 Mar 2024 · 1 h 00 min · 40 min left");
        let mut special = Item::default();
        special.name = "Special".into();
        assert_eq!(episode_label(&special), "Special");
    }

    #[test]
    fn a_season_plays_what_the_server_would_pick() {
        let e = |id: &str, played: bool, at: u64| -> Item {
            serde_json::from_value(serde_json::json!({"Id": id, "Type": "Episode", "UserData": {"Played": played, "PlaybackPositionTicks": at}})).unwrap()
        };
        let id = |v: &[Item]| {
            let refs: Vec<&Item> = v.iter().collect();
            pick(&refs).map(|t| (t.item.id, t.again))
        };
        // Started beats everything: E1 skipped, E3 half seen.
        assert_eq!(id(&[e("1", false, 0), e("2", true, 0), e("3", false, 9)]), Some(("3".into(), false)));
        // After the last one seen, not the skipped first.
        assert_eq!(id(&[e("1", false, 0), e("2", true, 0), e("3", false, 0)]), Some(("3".into(), false)));
        // The finale seen, earlier ones not: the first not seen.
        assert_eq!(id(&[e("1", false, 0), e("2", true, 0)]), Some(("1".into(), false)));
        assert_eq!(id(&[e("1", true, 0), e("2", true, 0)]), Some(("1".into(), true)), "all seen: again");
        assert_eq!(id(&[]), None);
    }

    #[test]
    fn a_server_not_found_says_what_to_check() {
        let e = Error::Network("Connect error".into());
        assert!(!not_found("nas:1", &e).contains("http://"));
        assert!(not_found("a.example", &e).contains("http://"));
    }

    #[test]
    fn a_refused_certificate_never_suggests_plain_http() {
        for m in [not_found("a.example", &Error::Certificate), not_found("nas:1", &Error::Certificate), explain(&Error::Certificate)] {
            assert!(m.contains("date") && !m.contains("http://"), "{m}");
        }
    }

    #[test]
    fn errors_name_no_address() {
        assert!(explain(&Error::Status(500)).contains("500"));
        assert!(explain(&Error::Status(401)).contains("Sign in"));
    }
}
