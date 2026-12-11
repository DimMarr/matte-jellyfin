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
mod demo;
mod featured;
mod nav;
mod next_up;
// Matte's own (examples/hello-sandboxed), copied unchanged: kept in its
// own format, and its `app()` isn't used here.
#[allow(dead_code, clippy::type_complexity)]
#[rustfmt::skip]
mod platform;
mod playing;
mod session;
mod sort;
mod system;
mod views_cache;

slint::include_modules!();

use api::{Api, Item, Items, Kind, PublicUser, Report, Server, Session, User, View, ViewKind};
use matte_http::{Client, Error};
use nav::{Counts, Effect, Nav, Place, Step, ACCOUNT, COLUMNS, SEARCH};
use slint::{ComponentHandle, Model, ModelRc, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use system::{player, Action, App, Event, RequestText, TextLayout, Tone};

/// Geometry of ui/screen.slint: list rows and poster rows, and how much
/// shows above and below.
const ROW: f32 = 96.0;
const POSTER_ROW: f32 = 452.0;
const LIST_TOP: [f32; 4] = [370.0, 170.0, 430.0, 370.0];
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
/// About 240 kB each on a 1080p screen.
const POSTERS_KEPT: usize = 80;
/// The most titles a jump to a letter loads at once.
const JUMP_MAX: usize = 1000;
use api::PAGE;
/// Posters asked for and not loaded yet, newest first; more are forgotten
/// (asked again if they come back on screen).
const POSTERS_QUEUED: usize = 40;
const POSTER_WORKERS: usize = 3;
/// Memory one picture may take while decoding.
const MAX_DECODE_BYTES: u64 = 48 << 20;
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
}

/// Home's featured titles, and Next up's cards.
const FEATURED: usize = 8;
const NEXT_UP: usize = 12;
/// How long a featured title stays before the next, as on the system's
/// Home (unless Watch has the focus).
const FEATURED_EVERY: Duration = Duration::from_secs(10);
/// Geometry of ui/browse.slint: Next up's cards (16:9), from one to the
/// next, how many show across; the box a featured title's logo fits in.
const CARD: (u32, u32) = (352, 198);
const CARD_PITCH: f32 = 392.0;
const CARD_ACROSS: usize = 4;
const HERO_LOGO: (u32, u32) = (540, 200);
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
    Retry,
    /// Open the season or episode.
    Child(usize),
}

impl Page {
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

/// Which of a title's pictures.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pic {
    Primary,
    Backdrop,
    /// Kept with its transparency, fitted in the size asked.
    Logo,
}

/// A picture decoded, still to be put in a `slint::Image` (on the UI
/// thread: they aren't `Send`).
enum Decoded {
    Rgb(SharedPixelBuffer<Rgb8Pixel>),
    Rgba(SharedPixelBuffer<Rgba8Pixel>),
}

impl Decoded {
    fn image(self) -> slint::Image {
        match self {
            Decoded::Rgb(b) => slint::Image::from_rgb8(b),
            Decoded::Rgba(b) => slint::Image::from_rgba8(b),
        }
    }
}

struct PosterJob {
    epoch: u64,
    api: Api,
    id: String,
    pic: Pic,
    /// Where it is kept: the id, or the id and the size of a still.
    key: String,
    /// In the screen's pixels.
    size: (u32, u32),
}

type PosterQueue = Arc<(Mutex<Vec<PosterJob>>, Condvar)>;

/// A title of the server being played.
struct Playing {
    api: Api,
    item: Item,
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
}

/// What is over the app's pages, the last one in front.
enum Over {
    Servers,
    /// A server to add, the one in use untouched until it answers.
    Add,
    /// Something that can't be undone, asked first.
    Ask(Question),
    Code(Code),
    /// How the library in front is sorted.
    Sort,
    /// The next episode, about to start.
    Next(Box<UpNext>),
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
    open: Open,
}

/// What OK does on a row of the setup.
#[derive(Default, Clone)]
enum Open {
    #[default]
    Nothing,
    /// Ask the server for its users again.
    Retry,
    Address,
    Connect(String),
    User(PublicUser),
    Code,
    Name,
    Servers,
    /// Use this one of the others.
    Switch(usize),
    Add,
    Remove,
    /// Yes to the question in front.
    Yes(Question),
    Close,
    /// The next episode, now.
    PlayNext,
    /// Sort the library in front this way (the same: the other way round).
    Sort(sort::By),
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
    /// They couldn't be loaded.
    users_failed: bool,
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
    /// Counts the searches: answers to an older one are dropped.
    searches: u64,
    pages: Vec<Page>,
    posters: HashMap<String, Option<slint::Image>>,
    /// Their ids, oldest used first.
    poster_order: VecDeque<String>,
    /// The open page's poster at its size there: the title's id, the epoch
    /// it was asked in, and the poster once it is here.
    page_poster: Option<(String, u64, Option<slint::Image>)>,
    /// Posters the server couldn't give, not asked again until the next
    /// launch.
    posters_failed: HashSet<String>,
    /// Backdrops, shaded where the text sits, last shown last: going back
    /// to a title shows its own at once. At most `BACKDROPS_BYTES`.
    backdrops: VecDeque<(String, slint::Image)>,
    /// The backdrop on its way, and the epoch it was asked in.
    backdrop_asked: Option<(String, u64)>,
    /// Backdrops the server couldn't give, not asked again until the next
    /// launch.
    backdrops_failed: HashSet<String>,
    queue: Option<PosterQueue>,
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
    /// A title was chosen and its details are on their way: a second OK
    /// doesn't start it twice.
    starting: bool,
    tell: Option<(Sender<Told>, JoinHandle<()>)>,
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
        users_failed: false,
        views: Vec::new(),
        held: false,
        sortings: 0,
        home: Home::default(),
        sorts: sort::load(app.data_dir(), app.local_storage()),
        told_no_library: false,
        libraries: no_libraries(),
        query: String::new(),
        searches: 0,
        pages: Vec::new(),
        posters: HashMap::new(),
        poster_order: VecDeque::new(),
        page_poster: None,
        posters_failed: HashSet::new(),
        backdrops: VecDeque::new(),
        backdrop_asked: None,
        backdrops_failed: HashSet::new(),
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
            slint::Image::from_rgba8(SharedPixelBuffer::clone_from_slice(i.as_raw(), i.width(), i.height()))
        }
        Err(e) => {
            log::error!("the built-in logo is damaged: {e}");
            slint::Image::default()
        }
    }
}

/// Search and Account, before the server's libraries are known.
fn no_libraries() -> Vec<Library> {
    (0..2).map(|_| Library::default()).collect()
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

/// "2019 · 1 h 32 min · PG".
fn details(i: &Item) -> String {
    let mut d = Vec::new();
    if i.kind == Kind::Episode && !i.series_name.is_empty() {
        d.push(i.series_name.clone());
    }
    d.extend(i.production_year.map(|y| y.to_string()));
    if matches!(i.kind, Kind::Movie | Kind::Episode) {
        d.extend(i.runtime_ms().map(minutes));
    }
    d.extend(i.official_rating.clone().filter(|r| !r.is_empty()));
    if let Some(n) = i.unplayed().filter(|n| *n > 0) {
        let what = if i.kind == Kind::BoxSet { "title" } else { "episode" };
        d.push(format!("{} to watch", plural(n, what)));
    }
    if i.played() {
        d.push("Watched".into());
    }
    d.join(" · ")
}

/// Decode a picture and scale it to `size`, cropped in the middle.
fn decode_picture(data: &[u8], size: (u32, u32)) -> Result<SharedPixelBuffer<Rgb8Pixel>, String> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    r.limits(limits);
    let img = r.decode().map_err(|e| e.to_string())?;
    // Cropped first: scaling a very long picture whole would take far more
    // memory than decoding it.
    let (w, h) = (img.width().max(1), img.height().max(1));
    let cw = w.min((h * size.0 / size.1).max(1));
    let ch = h.min((w * size.1 / size.0).max(1));
    let img = img.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
    let img = img.resize_exact(size.0, size.1, image::imageops::FilterType::CatmullRom).into_rgb8();
    Ok(SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// Decode a logo and fit it in `size`, its proportions and transparency
/// kept.
fn decode_logo(data: &[u8], size: (u32, u32)) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    r.limits(limits);
    let img = r.decode().map_err(|e| e.to_string())?;
    let img = img.resize(size.0, size.1, image::imageops::FilterType::CatmullRom).into_rgba8();
    Ok(SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// Darken a page's backdrop where its text and shelf sit: towards the
/// left, the bottom and, a little, the top. Done once in the picture's
/// pixels: full-screen gradients drawn over it would be blended again at
/// every redraw.
fn shade_backdrop(p: &mut SharedPixelBuffer<Rgb8Pixel>) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // The design system's ground.
    let ground = [0x0B as f32, 0x0D as f32, 0x10 as f32];
    let rows: Vec<f32> = (0..h)
        .map(|y| {
            let v = y as f32 / h as f32;
            // Under the shelf, and a little under the top.
            let bottom = 0.94 * smooth((v - 0.38) / 0.42);
            let top = 0.5 * (1.0 - smooth(v / 0.22));
            bottom.max(top)
        })
        .collect();
    let columns: Vec<f32> = (0..w).map(|x| 0.94 * (1.0 - smooth((x as f32 / w as f32 - 0.28) / 0.5))).collect();
    for (i, px) in p.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let d = columns[x].max(rows[y]);
        let mix = |c: u8, g: f32| (c as f32 * (1.0 - d) + g * d).round() as u8;
        *px = Rgb8Pixel { r: mix(px.r, ground[0]), g: mix(px.g, ground[1]), b: mix(px.b, ground[2]) };
    }
}

/// `length` logical pixels in the screen's pixels.
fn on_screen(length: u32, scale: f32) -> u32 {
    ((length as f32 * scale).round() as u32).max(1)
}

fn poster_worker(q: PosterQueue) {
    loop {
        let job = {
            let mut g = q.0.lock().unwrap();
            loop {
                match g.pop() {
                    Some(j) => break j,
                    None => g = q.1.wait(g).unwrap(),
                }
            }
        };
        let (w, h) = job.size;
        let r = match job.pic {
            Pic::Primary => job.api.poster(&job.id, w, h).map_err(|e| e.to_string()).and_then(|b| decode_picture(&b, job.size).map(Decoded::Rgb)),
            Pic::Backdrop => job.api.backdrop(&job.id, w, h).map_err(|e| e.to_string()).and_then(|b| decode_picture(&b, job.size).map(Decoded::Rgb)),
            Pic::Logo => job.api.logo(&job.id, w).map_err(|e| e.to_string()).and_then(|b| decode_logo(&b, job.size).map(Decoded::Rgba)),
        };
        if let Err(e) = &r {
            log::info!("jellyfin: poster {}: {e}", job.id);
        }
        later(move |j| {
            // One of before a relaunch: launched() forgot it was asked.
            if j.epoch != job.epoch {
                return;
            }
            match r {
                Ok(b) => {
                    if let Some(slot) = j.posters.get_mut(&job.key) {
                        *slot = Some(b.image());
                    }
                }
                // Not asked again until the next launch: on every redraw
                // it would be.
                Err(_) => {
                    j.posters.remove(&job.key);
                    j.poster_order.retain(|k| *k != job.key);
                    j.posters_failed.insert(job.key);
                }
            }
        });
    }
}

/// What is watched, told to the server in order on a thread of its own.
fn teller() -> Option<(Sender<Told>, JoinHandle<()>)> {
    let (tx, rx) = std::sync::mpsc::channel::<Told>();
    let spawned = std::thread::Builder::new().name("jellyfin".into()).spawn(move || {
        for t in rx {
            let tell = || t.api.report(t.what, &t.id, &t.session, t.position_ms, t.paused);
            let mut r = tell();
            if r.is_err() && t.what == Report::Stopped {
                // The one that keeps the place: try again.
                std::thread::sleep(Duration::from_secs(2));
                r = tell();
            }
            match r {
                Ok(()) => log::info!("jellyfin: told {:?} at {} ms", t.what, t.position_ms),
                Err(e) => log::warn!("jellyfin: can't tell the server {:?}: {e}", t.what),
            }
            if t.what == Report::Stopped {
                // Its place, as the server has it now.
                if let Ok(item) = t.api.item(&t.id) {
                    later(move |j| {
                        // Ids of another server may be the same.
                        if j.api().is_some_and(|a| a.same_session(&t.api)) {
                            j.item_changed(item);
                        }
                    });
                }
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

impl Jellyfin {
    /// `size` in the screen's pixels.
    fn on_screen(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let scale = self.ui.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
        (on_screen(w, scale), on_screen(h, scale))
    }

    fn api(&self) -> Option<Api> {
        let s = self.session.server.as_ref()?;
        Some(Api::new(self.http.clone(), &s.url, &self.session.device_id, self.session.user.clone()))
    }

    fn place(&self) -> Place {
        if !self.over.is_empty() {
            Place::Over
        } else if self.session.server.is_none() || self.session.user.is_none() {
            Place::Setup
        } else if self.pages.is_empty() {
            Place::Library
        } else {
            Place::Page
        }
    }

    fn code(&self) -> Option<&Code> {
        match self.over.last() {
            Some(Over::Code(c)) => Some(c),
            _ => None,
        }
    }

    /// An address is asked for: the first server, or one to add.
    fn addressing(&self) -> bool {
        match self.over.last() {
            Some(o) => matches!(o, Over::Add),
            None => self.session.server.is_none(),
        }
    }

    /// Nothing of the last server or user is shown any more.
    fn forget(&mut self) {
        self.epoch += 1;
        self.busy = false;
        // A title's details asked for before are dropped with the rest.
        self.starting = false;
        self.error = None;
        self.users.clear();
        self.users_failed = false;
        self.codes = false;
        self.over.clear();
        self.attempt += 1;
        self.views.clear();
        self.home = Home::default();
        self.told_no_library = false;
        self.libraries = no_libraries();
        self.nav.sections = 2;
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
            Event::Open(uri) => {
                self.launched();
                // A card of Home's Next up row, or Watch on a featured
                // title: play it, or open the show.
                if let Some(id) = uri.as_deref().and_then(next_up::item_of) {
                    self.open_id(id.to_string());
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
            return;
        }
        let epoch = self.epoch;
        let signed_in = self.session.user.is_some();
        std::thread::spawn(move || {
            let r = ask(api);
            later(move |j| {
                if j.epoch != epoch {
                    return;
                }
                if signed_in && matches!(r, Err(Error::Status(401))) {
                    j.signed_out("Jellyfin: the server signed you out. Sign in again.", true);
                } else {
                    then(j, r);
                }
            });
        });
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
        match self.place() {
            Place::Setup if self.session.server.is_some() => self.load_users(),
            Place::Setup => {}
            _ => {
                self.load_views();
                self.load_section();
                self.refresh_home_rows();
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
                Ok(v) => {
                    if let Some(k) = j.views_key() {
                        views_cache::save(j.app.cache_storage(), &k, &v);
                    }
                    if v.is_empty() && !std::mem::replace(&mut j.told_no_library, true) {
                        j.app.notify("This server has no film or show library Jellyfin can show here. Search still works.", Tone::Info);
                    }
                    j.set_views(v);
                }
                // Search and Account still work; the libraries come back
                // with the next start.
                Err(e) if j.views.len() <= 1 => j.app.notify(format!("Jellyfin couldn't list your libraries. {}", explain(&e)), Tone::Warning),
                Err(e) => log::warn!("jellyfin: libraries: {}", explain(&e)),
            },
        );
    }

    /// Whose libraries: they differ by server and user.
    fn views_key(&self) -> Option<String> {
        Some(format!("{} {}", self.session.server.as_ref()?.url, self.session.user.as_ref()?.id))
    }

    /// The sections become `views`, then Search and Account. What was
    /// loaded of a library still listed is kept, and so is the focus on it.
    fn set_views(&mut self, server: Vec<View>) {
        let views: Vec<View> = std::iter::once(View::home()).chain(server).collect();
        if views == self.views && self.libraries.len() == views.len() + 2 {
            return;
        }
        let first = self.views.is_empty();
        let (on_search, on_account) = (self.nav.on_search(), self.nav.section == self.nav.account());
        let focused = self.views.get(self.nav.section).map(|v| v.id.clone());
        let mut libs = std::mem::take(&mut self.libraries);
        let searched = if libs.len() == self.views.len() + 2 { libs.remove(self.views.len()) } else { Library::default() };
        let mut old: HashMap<String, Library> = self.views.iter().map(|v| v.id.clone()).zip(libs).collect();
        self.libraries = views.iter().map(|v| old.remove(&v.id).unwrap_or_default()).collect();
        self.libraries.push(searched);
        self.libraries.push(Library::default());
        let n = views.len();
        // The same section stays focused: a library by its id, Search and
        // Account at the end. The first time, the first library, unless the
        // viewer is already busy elsewhere.
        // None: the focused library is gone, or this is the first list.
        let kept = match focused {
            Some(id) => views.iter().position(|v| v.id == id),
            None if first && !self.nav.in_content => None,
            None if on_search => Some(n),
            None if on_account => Some(n + 1),
            None => None,
        };
        self.views = views;
        self.nav.sections = n + 2;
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
        let (descending, sortings) = (self.sort().descending, self.sortings);
        let id = view.id.clone();
        self.ask(
            move |api| api.letter_index(&view, i, descending),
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

    /// How the library in front is sorted.
    fn sort(&self) -> sort::Sort {
        self.library_view().and_then(|v| self.sorts.get(&v.id)).copied().unwrap_or_default()
    }

    /// Home's rows again; what it shows stays until they come.
    fn load_home(&mut self) {
        if self.session.user.is_none() {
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
                let rows = vec![
                    Shelf { title: String::new(), kind: ShelfKind::Featured, items: featured },
                    Shelf { title: "Continue watching".into(), kind: ShelfKind::NextUp, items: up },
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
        let Some(s) = self.home.rows.get(row) else { return };
        let Some(item) = s.items.get(col).cloned() else { return };
        // Watch as on the system's Home: a film plays, a show opens.
        match s.kind {
            ShelfKind::Featured if item.kind != Kind::Movie => self.open(item, String::new()),
            ShelfKind::Featured | ShelfKind::NextUp => {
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
        self.sortings += 1;
        sort::save(self.app.local_storage(), &self.sorts);
        if let Some(l) = self.libraries.get_mut(self.nav.section) {
            *l = Library::default();
        }
        (self.nav.item, self.scroll) = (0, 0.0);
        self.load_section();
    }

    /// The left pane: the libraries, then Search and Account.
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
        sections.push(NavEntry { label: ACCOUNT.into(), icon: icons.get_accessibility() });
        ui.set_sections(ModelRc::new(VecModel::from(sections)));
    }

    fn load_users(&mut self) {
        self.busy = true;
        self.error = None;
        self.ask(
            |api| api.public_users().map(|u| (u, api.quick_connect_enabled().unwrap_or(false))),
            |j, r| {
                j.busy = false;
                j.users_failed = r.is_err();
                match r {
                    Ok((u, codes)) => (j.users, j.codes) = (u, codes),
                    Err(e) => j.error = Some(explain(&e)),
                }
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
        let (sort, sortings) = (self.sort(), self.sortings);
        self.ask(
            move |api| match (query, view) {
                (Some(q), _) => api.search(&q, start),
                (None, Some(v)) => api.library(&v, start, limit, sort),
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

    fn connect(&mut self, typed: &str) {
        self.typed_server = typed.trim().to_string();
        let candidates = api::candidates(typed);
        if candidates.is_empty() {
            self.error = Some("That isn't an address. It looks like 192.168.1.20:8096 or jellyfin.example.com.".into());
            return;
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
                    (Some(server), _) => j.connected(server),
                    (None, Some(e)) => j.error = Some(not_found(&j.typed_server, &e)),
                    (None, None) => {}
                }
            });
        });
    }

    fn connected(&mut self, server: Server) {
        log::info!("jellyfin: server {} at {}", server.name, server.url);
        self.use_server(server);
    }

    /// Use `server`, as it was left; the one in use stays signed in.
    fn use_server(&mut self, server: Server) {
        self.forget();
        self.typed_server.clear();
        self.typed_user.clear();
        self.session.use_server(server);
        self.show_server();
    }

    /// The server in use changed: its library, or who is watching.
    fn show_server(&mut self) {
        self.save();
        self.nav.reset();
        match self.session.user {
            Some(_) => self.load_views(),
            None if self.session.server.is_some() => self.load_users(),
            None => {}
        }
    }

    // --------------------------------------------------------- servers ----

    fn open_over(&mut self, o: Over) {
        self.error = None;
        self.scroll = 0.0;
        if matches!(o, Over::Add) {
            self.typed_server.clear();
        }
        self.over.push(o);
        self.nav.push();
    }

    /// Back where the list in front was opened from (`Nav` has the focus
    /// there already when it was Back).
    fn close_over(&mut self) {
        match self.over.pop() {
            // Whatever was being tried is of no use any more.
            Some(Over::Add) => {
                self.attempt += 1;
                self.busy = false;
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
        self.revoke();
        self.forget();
        self.typed_server.clear();
        self.session.remove_server();
        self.app.flash("Server removed", Tone::Info);
        self.show_server();
    }

    /// What a question asks, and what its button says.
    fn question(&self, q: Question) -> (String, String, &'static str) {
        let s = &self.session;
        let user = s.user.as_ref().map(|u| u.name.as_str()).unwrap_or_default();
        let server = s.server.as_ref().map(|s| s.name.as_str()).unwrap_or_default();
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
        self.session.user = Some(user);
        self.save();
        self.nav = Nav::default();
        self.load_views();
        self.load_section();
        self.refresh_home_rows();
    }

    /// `missed`: the viewer didn't ask for it, keep it in the
    /// notifications.
    fn signed_out(&mut self, why: &str, missed: bool) {
        log::info!("jellyfin: signed out");
        self.forget();
        self.session.user = None;
        self.save();
        self.nav.reset();
        // Home's rows were this account's.
        self.app.unpublish(next_up::CHANNEL);
        next_up::forget(self.app.local_storage());
        self.app.unpublish(featured::CHANNEL);
        featured::forget(self.app.local_storage());
        if missed {
            self.app.notify(why, Tone::Info);
        } else {
            self.app.flash(why, Tone::Info);
        }
        self.load_users();
    }

    /// Sign out here and, quietly, on the server.
    fn sign_out(&mut self) {
        self.revoke();
        self.signed_out("Signed out of Jellyfin", false);
    }

    /// The server in use forgets our token.
    fn revoke(&self) {
        if self.session.user.is_none() {
            return;
        }
        if let Some(api) = self.api().filter(|_| !system::headless()) {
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
            Typing::Server => self.connect(&text),
            Typing::User => {
                self.typed_user = text.trim().to_string();
                let user = self.typed_user.clone();
                self.type_text(Typing::Password { user }, String::new(), "");
            }
            Typing::Password { user } => self.sign_in(user, text),
            // Spaces only: nothing to look for.
            Typing::Search if text.trim().is_empty() => {}
            Typing::Search => self.search(text.trim()),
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
        self.load_section();
    }

    // ------------------------------------------------------------ rows ----

    /// The rows of the setup, what to do next first.
    fn setup_rows(&self) -> Vec<Row> {
        let row = |label: &str, description: &str, icon, open| Row { label: label.into(), description: description.into(), icon, open, ..Default::default() };
        match self.over.last() {
            Some(Over::Code(_)) => return vec![row("Cancel", "", "chevron-left", Open::Close)],
            Some(Over::Next(_)) => return vec![row("Play now", "", "play", Open::PlayNext), row("Cancel", "", "chevron-left", Open::Close)],
            Some(Over::Sort) => {
                let now = self.sort();
                return sort::By::ALL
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
                return vec![row("Cancel", "", "chevron-left", Open::Close), yes];
            }
            Some(Over::Servers) => {
                let about = |s: &Server, u: &Option<User>| match u {
                    Some(u) => format!("{} · {}", u.name, s.url),
                    None => format!("Not signed in · {}", s.url),
                };
                let mut rows = Vec::new();
                if let Some(s) = &self.session.server {
                    let mut r = row(&s.name, &about(s, &self.session.user), "check", Open::Close);
                    r.value = "In use".into();
                    rows.push(r);
                }
                for (i, a) in self.session.others.iter().enumerate() {
                    rows.push(row(&a.server.name, &about(&a.server, &a.user), "ethernet", Open::Switch(i)));
                }
                rows.push(row("Add a server", "The others stay signed in", "keyboard", Open::Add));
                return rows;
            }
            Some(Over::Add) | None => {}
        }
        if self.addressing() {
            let mut rows = Vec::new();
            // The likeliest slip, one press away.
            if let Some(a) = self.error.as_ref().and_then(|_| api::usual_port(&self.typed_server)) {
                rows.push(row(&format!("Try {a}"), "Jellyfin usually answers on port 8096", "restart", Open::Connect(a)));
            }
            rows.push(match self.typed_server.as_str() {
                "" => row("Enter the server's address", "Like 192.168.1.20:8096 or jellyfin.example.com", "keyboard", Open::Address),
                a => row("Correct the address", a, "keyboard", Open::Address),
            });
            return rows;
        }
        let mut rows = Vec::new();
        if self.users_failed {
            rows.push(row("Try again", "", "restart", Open::Retry));
        }
        rows.extend(self.users.iter().map(|u| row(&u.name, if u.has_password { "" } else { "No password" }, "accessibility", Open::User(u.clone()))));
        if self.codes {
            rows.push(row("Use your phone", "A code to enter in Jellyfin there; nothing to type here", "phone", Open::Code));
        }
        rows.push(row("Type a user name and password", "", "keyboard", Open::Name));
        rows.push(row("Servers", "Use another one, or add one", "ethernet", Open::Servers));
        rows.push(row("Remove this server", "", "info", Open::Remove));
        rows
    }

    /// Every row of the list in front.
    fn rows(&self) -> Vec<Row> {
        let row = |l: &str, v: &str, icon| Row { label: l.into(), value: v.into(), icon, ..Default::default() };
        match self.place() {
            Place::Setup | Place::Over => self.setup_rows(),
            Place::Library => {
                let user = self.session.user.as_ref().map(|u| u.name.as_str()).unwrap_or_default();
                let server = self.session.server.as_ref().map(|s| s.name.as_str()).unwrap_or_default();
                vec![row("Servers", server, "ethernet"), row("Sign out", user, "accessibility"), row("Remove this server", "", "info")]
            }
            Place::Page => self.page_rows().into_iter().map(|(r, _)| r).collect(),
        }
    }

    /// The rows of the page in front and what each does: its buttons
    /// first, then its seasons or episodes.
    fn page_rows(&self) -> Vec<(Row, Act)> {
        let Some(p) = self.pages.last() else { return vec![] };
        let row = |l: &str, v: &str, d: &str, icon| Row { label: l.into(), value: v.into(), description: d.into(), icon, ..Default::default() };
        let mut rows = Vec::new();
        if p.playable() {
            let at = p.item.resume_ms();
            if at > 0 {
                rows.push((row(&format!("Resume from {}", fmt_duration(at)), "", "", "play"), Act::Play(p.item.clone(), at)));
                rows.push((row("Play from the beginning", "", "", "restart"), Act::Play(p.item.clone(), 0)));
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
        }
        if p.playable() {
            return rows;
        }
        if p.error.is_some() && p.children.is_empty() {
            rows.push((row("Try again", "", "", "restart"), Act::Retry));
            return rows;
        }
        rows.extend(p.children.iter().enumerate().map(|(i, c)| {
            let value = match (c.kind, c.played(), c.resume_ms()) {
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
        let account = self.nav.section == self.nav.account();
        let items = match (place, self.libraries.get(self.nav.section)) {
            (Place::Library, Some(l)) if !account => l.items.len(),
            _ => self.rows().len(),
        };
        if place == Place::Library && self.on_home() {
            let home: Vec<usize> = self.home.rows.iter().map(|r| r.items.len()).collect();
            let home_loop = self.home.rows.first().is_some_and(|r| r.kind == ShelfKind::Featured);
            return Counts { place, items: home.len(), home, home_loop, ..Default::default() };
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
            Effect::Parent if !self.over.is_empty() => self.close_over(),
            Effect::Parent => {
                self.pages.pop();
                self.scroll = 0.0;
            }
            Effect::Open(i) => match self.place() {
                Place::Setup | Place::Over => self.setup_open(i),
                Place::Library if self.nav.section == self.nav.account() => match i {
                    0 => self.open_over(Over::Servers),
                    1 => self.open_over(Over::Ask(Question::SignOut)),
                    _ => self.open_over(Over::Ask(Question::Remove)),
                },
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
            Open::Retry => self.load_users(),
            Open::Address => self.type_text(Typing::Server, self.typed_server.clone(), ""),
            Open::Connect(a) => self.connect(&a),
            Open::User(u) if u.has_password => self.type_text(Typing::Password { user: u.name }, String::new(), ""),
            Open::User(u) => self.sign_in(u.name, String::new()),
            Open::Code => self.ask_code(),
            Open::Name => self.type_text(Typing::User, self.typed_user.clone(), ""),
            Open::Servers => self.open_over(Over::Servers),
            Open::Add => self.open_over(Over::Add),
            Open::Remove => self.open_over(Over::Ask(Question::Remove)),
            Open::Switch(i) => {
                if let Some(a) = self.session.others.get(i) {
                    let server = a.server.clone();
                    log::info!("jellyfin: server {} at {}", server.name, server.url);
                    self.use_server(server);
                }
            }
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
        }
    }

    /// The page of `item`, its seasons or episodes loading.
    fn open(&mut self, item: Item, series: String) {
        let loading = matches!(item.kind, Kind::Series | Kind::Season | Kind::BoxSet);
        let show = item.kind == Kind::Series;
        self.pages.push(Page { item, series, children: vec![], loading, error: None, next: Next::Loading, shelf_scroll: 0.0 });
        self.nav.push();
        self.scroll = 0.0;
        if loading {
            self.load_children();
        }
        if show {
            self.load_targets();
        }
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
        let Some(p) = self.pages.get_mut(i).filter(|p| matches!(p.item.kind, Kind::Series | Kind::Season | Kind::BoxSet)) else { return };
        p.loading = true;
        p.error = None;
        let (id, kind, series) = (p.item.id.clone(), p.item.kind, p.series.clone());
        let of = id.clone();
        self.ask(
            move |api| match kind {
                Kind::Series => api.seasons(&id),
                Kind::BoxSet => api.collection(&id),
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

    fn page_open(&mut self, i: usize) {
        let Some(act) = self.page_rows().get(i).map(|(_, a)| a.clone()) else { return };
        let Some(p) = self.pages.last() else { return };
        let series = if p.item.kind == Kind::Series { p.item.id.clone() } else { p.series.clone() };
        match act {
            Act::Nothing => {}
            Act::RetryTarget => self.load_targets(),
            Act::Play(item, at) => self.play(item, at),
            Act::Retry => self.load_children(),
            // A show or a season: every episode of it, asked first.
            Act::Mark(watched) if matches!(p.item.kind, Kind::Series | Kind::Season) => self.open_over(Over::Ask(Question::Mark(watched))),
            Act::Mark(watched) => {
                let item = p.item.clone();
                self.mark(item, watched);
            }
            Act::Child(c) => {
                let Some(c) = p.children.get(c).cloned() else { return };
                match c.kind {
                    // An episode's page: play it, or mark it.
                    Kind::Season | Kind::Episode | Kind::Movie => self.open(c, series),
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
        }
        self.load_targets();
        self.refresh_home_rows();
    }

    /// What the first button of each show open plays.
    fn load_targets(&mut self) {
        let shows: Vec<String> = self.pages.iter().filter(|p| p.item.kind == Kind::Series).map(|p| p.item.id.clone()).collect();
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
        if system::headless() {
            return self.start_playing(item, at_ms, None);
        }
        self.starting = true;
        let cache = self.app.cache_storage().clone();
        let it = item.clone();
        self.ask(
            move |api| playing::fetch(&api, &it, &cache),
            move |j, r| {
                j.starting = false;
                let r = r.map_err(|e| log::info!("jellyfin: playing without About and chapters: {e}")).ok();
                j.start_playing(item, at_ms, r);
            },
        );
    }

    fn start_playing(&mut self, item: Item, at_ms: u64, fetched: Option<playing::Fetched>) {
        let Some(api) = self.api() else { return };
        let title = if item.kind == Kind::Episode && !item.series_name.is_empty() { item.series_name.clone() } else { item.name.clone() };
        let server = self.session.server.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let subtitle = if item.kind == Kind::Episode { full_name(&item) } else { server };
        let url = api.stream_url(&item.id);
        let (about, chapters, streams) = match fetched {
            Some(f) => (Some(playing::about(&item, &f.details, f.poster.as_deref())), playing::chapters(&f.details), f.details.media_streams),
            None => (None, vec![], vec![]),
        };
        // The token goes in the headers: the URL is logged and shown. The
        // sandbox's player takes no subtitle files and no segments to skip
        // yet.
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
            subtitles: None,
            skip: None,
        });
        let resume_ms = (at_ms > 0).then_some(at_ms);
        self.playing = Some(Playing { api, item, streams, url, session: session::device_id(), started: false, resume_ms, last_ms: at_ms });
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
        let told = Told { api: p.api.clone(), what, id: p.item.id.clone(), session: p.session.clone(), position_ms, paused };
        if self.tell.is_none() {
            self.tell = teller();
        }
        if let Some((tx, _)) = &self.tell {
            let _ = tx.send(told);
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
        let id = item.id.clone();
        let (w, h) = self.on_screen(STILL);
        self.ask(
            move |api| api.poster(&id, w, h).map(|b| decode_picture(&b, (w, h))),
            |j, r| {
                if let (Some(Over::Next(n)), Ok(Ok(b))) = (j.over.last_mut(), r) {
                    n.still = Some(slint::Image::from_rgb8(b));
                }
            },
        );
    }

    /// Play item `id` from where it was left (a card on Home).
    /// What a Home URI names: a film or an episode plays from where it was
    /// left, a show (a featured title) opens on its page.
    fn open_id(&mut self, id: String) {
        if self.session.user.is_none() {
            return self.app.flash("Sign in to Jellyfin to play it", Tone::Info);
        }
        self.ask(
            move |api| api.item(&id),
            |j, r| match r {
                Ok(item) if matches!(item.kind, Kind::Series | Kind::Season | Kind::BoxSet) => j.open(item, String::new()),
                Ok(item) => {
                    let at = item.resume_ms();
                    j.play(item, at);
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
        if self.session.user.is_none() {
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
        if self.session.user.is_none() {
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
        let backdrop = self.pages.iter().rev().find_map(|p| p.item.backdrop_id().map(String::from));
        let backdrop = backdrop.and_then(|id| self.page_backdrop(&id));
        ui.set_has_backdrop(backdrop.is_some());
        ui.set_backdrop(backdrop.unwrap_or_default());
        let poster = self.pages.iter().rev().map(|p| p.item.clone()).find(|i| i.has_poster());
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
                icon: match r.icon {
                    "play" => icons.get_play(),
                    "restart" => icons.get_restart(),
                    "check" => icons.get_check(),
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
                        let title = match c.index_number {
                            Some(n) => format!("{n}. {}", c.name),
                            None => c.name.clone(),
                        };
                        let subtitle = match (c.played(), c.resume_ms()) {
                            (_, at) if at > 0 => c.runtime_ms().map(|t| format!("{} left", minutes(t.saturating_sub(at)))).unwrap_or_default(),
                            (true, _) => "Watched".to_string(),
                            _ => c.runtime_ms().map(minutes).unwrap_or_default(),
                        };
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
                    _ => {
                        let subtitle = c.production_year.map(|y| y.to_string()).unwrap_or_default();
                        (c.name.clone(), subtitle, self.poster(&c.poster_item()))
                    }
                };
                PosterTile {
                    title: title.into(),
                    subtitle: subtitle.into(),
                    has_poster: picture.is_some(),
                    poster: picture.unwrap_or_default(),
                    progress: c.progress(),
                    watched: c.played() && c.kind != Kind::Season,
                }
            })
            .collect();
        update_model(&self.m_shelf, tiles);
        update_model(&self.m_rows, Vec::new());
        ui.set_shelf_kind(kind);
        ui.set_shelf_title(title.into());
        ui.set_shelf_first(first as i32);
        ui.set_shelf_scroll(scroll);
    }

    fn page_poster(&mut self, item: &Item) -> Option<slint::Image> {
        match &self.page_poster {
            Some((id, _, Some(p))) if *id == item.id => return Some(p.clone()),
            // Asked, unless the answer was dropped since.
            Some((id, epoch, None)) if *id == item.id && *epoch == self.epoch => {}
            _ => {
                self.page_poster = Some((item.id.clone(), self.epoch, None));
                let (id, asked) = (item.id.clone(), item.id.clone());
                let size = self.on_screen(PAGE_POSTER);
                self.ask(
                    move |api| api.poster(&id, size.0, size.1).map(|b| decode_picture(&b, size)),
                    move |j, r| match (&mut j.page_poster, r) {
                        (Some((id, _, slot)), Ok(Ok(b))) if *id == asked => *slot = Some(slint::Image::from_rgb8(b)),
                        (_, Ok(Err(e))) => log::info!("jellyfin: poster {asked}: {e}"),
                        (_, Err(e)) => log::info!("jellyfin: poster {asked}: {e}"),
                        _ => {}
                    },
                );
            }
        }
        self.poster(item)
    }

    /// The backdrop of item `of`, if it is here: it is then the last used.
    fn backdrop(&mut self, of: &str) -> Option<slint::Image> {
        let i = self.backdrops.iter().position(|(id, _)| id == of)?;
        let b = self.backdrops.remove(i)?;
        let image = b.1.clone();
        self.backdrops.push_back(b);
        Some(image)
    }

    /// The backdrop of item `of`, if it is here; asked for if not, unless
    /// it is on its way or the server couldn't give it.
    fn page_backdrop(&mut self, of: &str) -> Option<slint::Image> {
        if let Some(b) = self.backdrop(of) {
            return Some(b);
        }
        let asked = self.backdrop_asked.as_ref().is_some_and(|(id, epoch)| id == of && *epoch == self.epoch);
        if asked || self.backdrops_failed.contains(of) {
            return None;
        }
        self.backdrop_asked = Some((of.to_string(), self.epoch));
        let (id, asked) = (of.to_string(), of.to_string());
        let size = self.on_screen(BACKDROP);
        self.ask(
            move |api| {
                api.backdrop(&id, size.0, size.1).map(|b| {
                    decode_picture(&b, size).map(|mut p| {
                        shade_backdrop(&mut p);
                        p
                    })
                })
            },
            move |j, r| {
                if j.backdrop_asked.as_ref().is_some_and(|(id, _)| *id == asked) {
                    j.backdrop_asked = None;
                }
                match r.map_err(|e| e.to_string()).and_then(|r| r) {
                    // Kept though the focus moved on meanwhile: it may come
                    // back.
                    Ok(b) => j.keep_backdrop(asked, slint::Image::from_rgb8(b)),
                    Err(e) => {
                        log::info!("jellyfin: backdrop {asked}: {e}");
                        j.backdrops_failed.insert(asked);
                    }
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
    fn poster(&mut self, item: &Item) -> Option<slint::Image> {
        self.picture(item, POSTER)
    }

    /// An episode's own picture, a still, at its size on a season's shelf.
    fn episode_still(&mut self, item: &Item) -> Option<slint::Image> {
        self.picture(item, EPISODE)
    }

    /// The picture of `item` at `size` (2:3 posters, or 16:9 stills) if
    /// it is here; asked for if not. Posters and stills are kept together.
    fn picture(&mut self, item: &Item, size: (u32, u32)) -> Option<slint::Image> {
        if !item.has_poster() {
            return None;
        }
        self.picture_of(&item.id, Pic::Primary, size)
    }

    /// A Next up card's picture (16:9): an episode's own, else the
    /// backdrop of the film or of the show.
    fn card_picture(&mut self, item: &Item) -> Option<slint::Image> {
        if item.kind == Kind::Episode && item.has_poster() {
            return self.picture(item, CARD);
        }
        let id = item.backdrop_id()?.to_string();
        self.picture_of(&id, Pic::Backdrop, CARD)
    }

    /// Picture `pic` of item `id` at `size`, if it is here; asked for if
    /// not.
    fn picture_of(&mut self, id: &str, pic: Pic, size: (u32, u32)) -> Option<slint::Image> {
        let key = match pic {
            Pic::Primary if size == POSTER => id.to_string(),
            Pic::Primary => format!("{id}@{}x{}", size.0, size.1),
            Pic::Backdrop => format!("{id}#backdrop@{}x{}", size.0, size.1),
            Pic::Logo => format!("{id}#logo"),
        };
        if self.posters_failed.contains(&key) {
            return None;
        }
        if let Some(p) = self.posters.get(&key) {
            let p = p.clone();
            if let Some(i) = self.poster_order.iter().position(|x| *x == key) {
                if let Some(id) = self.poster_order.remove(i) {
                    self.poster_order.push_back(id);
                }
            }
            return p;
        }
        if system::headless() {
            return None;
        }
        let api = self.api()?;
        let size = self.on_screen(size);
        let queue = self.queue.get_or_insert_with(|| {
            let q: PosterQueue = Default::default();
            for _ in 0..POSTER_WORKERS {
                let q = q.clone();
                let _ = std::thread::Builder::new().name("posters".into()).spawn(move || poster_worker(q));
            }
            q
        });
        let mut forgotten = Vec::new();
        {
            let mut g = queue.0.lock().unwrap();
            if g.len() >= POSTERS_QUEUED {
                forgotten.push(g.remove(0).key);
            }
            g.push(PosterJob { epoch: self.epoch, api, id: id.to_string(), pic, key: key.clone(), size });
            queue.1.notify_one();
        }
        self.posters.insert(key.clone(), None);
        self.poster_order.push_back(key);
        if self.poster_order.len() > POSTERS_KEPT {
            forgotten.extend(self.poster_order.pop_front());
        }
        for id in forgotten {
            self.posters.remove(&id);
            self.poster_order.retain(|x| *x != id);
        }
        None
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

    /// Next up's cards, placed (the row slid to keep the focused one in
    /// view); the focused card's index, and whether Watch has the focus.
    fn home_cards(&mut self) -> (Vec<HomeHead>, Vec<HomeCard>, i32, bool) {
        self.scroll = 0.0;
        let row = self.nav.home_row.min(self.home.rows.len().saturating_sub(1));
        let on_watch = self.nav.in_content && row == 0 && self.featured().is_some();
        let Some(r) = self.home.rows.iter().position(|s| s.kind == ShelfKind::NextUp) else {
            return (Vec::new(), Vec::new(), -1, on_watch);
        };
        let items = self.home.rows[r].items.clone();
        let col = self.nav.home_cols.get(r).copied().unwrap_or(0).min(items.len().saturating_sub(1));
        // The focus moves right until the third card, then the row.
        let off = col.saturating_sub(CARD_ACROSS - 2).min(items.len().saturating_sub(CARD_ACROSS));
        let mut cards = Vec::new();
        for (c, i) in items.iter().enumerate() {
            let picture = if c + 1 >= off && c <= off + CARD_ACROSS + 1 { self.card_picture(i) } else { None };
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
                    has_poster: picture.is_some(),
                    poster: picture.unwrap_or_default(),
                    progress: i.progress(),
                    watched: false,
                },
                x: 96.0 + (c as f32 - off as f32) * CARD_PITCH,
                y: 0.0,
            });
        }
        let focus = if self.nav.in_content && row == r { col as i32 } else { -1 };
        (vec![HomeHead { title: self.home.rows[r].title.clone().into(), y: 0.0 }], cards, focus, on_watch)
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
        let shown = self.featured_shown();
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
        let logo = if i.has_logo() { self.picture_of(&i.id, Pic::Logo, HERO_LOGO) } else { None };
        ui.set_has_hero_logo(logo.is_some());
        ui.set_hero_logo(logo.unwrap_or_default());
        let (title, mut info) = match i.kind {
            Kind::Episode if !i.series_name.is_empty() => {
                let mut d = vec![full_name(&i)];
                d.extend(i.runtime_ms().map(minutes));
                (i.series_name.clone(), d.join(" · "))
            }
            _ => (i.name.clone(), details(&i)),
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
                            j.page_backdrop(&id);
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
                let next = self.featured().map(|f| f.items[(at + 1) % n].id.clone());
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
        let grid = place == Place::Library && section != self.nav.account() && !home;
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
        } else if section == self.nav.account() {
            2
        } else {
            0
        });
        ui.set_in_content(self.nav.in_content);
        ui.set_on_bar(self.nav.on_bar);
        let rail = self.rail();
        ui.set_rail(rail.is_some());
        ui.set_on_rail(self.nav.on_rail);
        ui.set_letter(if self.nav.on_rail { self.nav.letter } else { rail.unwrap_or(0) } as i32);
        ui.set_jumping(self.libraries.get(self.nav.section).is_some_and(|l| l.want.is_some()));
        ui.set_query(self.query.as_str().into());
        let s = self.sort();
        ui.set_sort_text(format!("{} · {}", s.by.label(), s.order()).into());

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
                title = format!("Sort {name}");
                info = "Kept for this library.".into();
            }
            Place::Over if self.code().is_some() => {
                title = "Enter this code on your phone".into();
                info = "Open Jellyfin there, signed in. In your profile, choose Quick Connect and enter the code. This screen then goes on by itself.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Servers)) => {
                title = "Your servers".into();
                info = "Choose the one to watch from. Each stays signed in.".into();
            }
            Place::Over if matches!(self.over.last(), Some(Over::Ask(_))) => {
                let Some(Over::Ask(q)) = self.over.last() else { unreachable!() };
                (title, info, _) = self.question(*q);
            }
            Place::Setup | Place::Over => {
                match self.session.server.as_ref().filter(|_| !self.addressing()) {
                    None => {
                        title = "Connect to your server".into();
                        info = "Enter the address you open in a browser to use Jellyfin.".into();
                    }
                    Some(s) => {
                        title = "Who's watching?".into();
                        let plain = if s.url.starts_with("http://") { " · Not encrypted" } else { "" };
                        info = format!("{} · {}{plain}", s.name, s.url);
                    }
                }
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
                    None if searching => SEARCH.into(),
                    None => ACCOUNT.into(),
                };
                if let Some(l) = self.libraries.get(section).filter(|_| grid) {
                    if l.items.is_empty() {
                        empty = match (&l.error, l.next) {
                            (Some(e), _) => e.clone(),
                            _ if searching && self.query.is_empty() => "Find a film or a show by its name.".into(),
                            (None, None) if searching => "Searching…".into(),
                            (None, None) => "Loading…".into(),
                            _ if searching => format!("No film or show matches “{}”.", self.query),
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
                    info = details(&p.item);
                    overview = p.item.overview.clone();
                    if !p.playable() && p.children.is_empty() {
                        empty = match (&p.error, p.loading) {
                            (Some(e), _) => e.clone(),
                            (None, true) => "Loading…".into(),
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
        ui.set_error(matches!(place, Place::Setup | Place::Over) && self.error.is_some());
        ui.set_step(match self.over.last() {
            Some(Over::Servers | Over::Ask(_) | Over::Sort) => 0,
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
        if grid {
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
                    PosterTile {
                        title: i.name.as_str().into(),
                        subtitle: subtitle.into(),
                        has_poster: poster.is_some(),
                        poster: poster.unwrap_or_default(),
                        progress: i.progress(),
                        watched: i.played(),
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
        let pitch = if matches!(place, Place::Setup | Place::Over) && next.is_none() { SETUP_ROW } else { ROW };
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
                kind: 2,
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
    fn posters_fill_their_frame_and_damaged_ones_are_refused() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(300, 100, image::Rgb([9, 8, 7])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let p = decode_picture(png.get_ref(), POSTER).unwrap();
        assert_eq!((p.width(), p.height()), POSTER);
        let mut thin = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(1, 8000).write_to(&mut thin, image::ImageFormat::Png).unwrap();
        assert_eq!(decode_picture(thin.get_ref(), POSTER).unwrap().height(), POSTER.1);
        assert!(decode_picture(b"not a picture", POSTER).is_err());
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
