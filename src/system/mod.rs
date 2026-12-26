//! How Jellyfin reaches Matte as a sandboxed app (Matte decisions 0035 to
//! 0040): its Varlink APIs through `matte-sdk`, and the Slint platform that
//! draws into the shell's buffers (`crate::platform`, Matte's own).
//!
//! The rest of the app keeps one handle on the system, [`App`]: cheap to
//! clone, UI thread only. Every call to the system is best effort: an
//! error is logged (it ends up in `matte-appctl logs`) and the app goes on.
//!
//! Run with `--headless --script "<steps>"` it needs no system (`script`):
//! it plays the steps (remote actions by name, `wait:<ms>`, `open:<uri>`,
//! `shot:<file.png>`, and the app's own, see [`App::on_script_step`]) with
//! simulated time, and logs what it would have asked the system for. The
//! tests and the screenshots run that way.

mod script;

pub use matte_sdk::{content, player, Intent, RequestText, TextLayout, Tone};

use crate::platform;
use matte_storage::{CacheStorage, LocalStorage};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Where a sandboxed app's own folders are, in its container.
const DATA: &str = "/data";
const CACHE: &str = "/cache";
/// The most characters a toast may have (`dev.mattetv.notify.v1`).
const TOAST_MAX: usize = 200;

/// A remote action meant for the app. The system keeps Home, Menu, the
/// volume and power; the media keys and the rest aren't used here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
}

impl Action {
    /// The action of a name the system sends (`"up"`, `"ok"`...).
    pub fn from_name(name: &str) -> Option<Action> {
        Some(match name {
            "up" => Action::Up,
            "down" => Action::Down,
            "left" => Action::Left,
            "right" => Action::Right,
            "ok" => Action::Ok,
            "back" => Action::Back,
            _ => return None,
        })
    }
}

/// What happens to the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Do what the intent says: show the start screen, or what a URI names.
    /// It comes at the start, and again for a URI while the app is open.
    Open(Intent),
    Action(Action),
    /// On screen, or covered by the player or the system keyboard.
    Visible(bool),
    /// The system keyboard closed: the text, or `None` if the viewer left
    /// without it. One request at a time.
    Text(Option<String>),
    /// Where what [`App::play`] started is, or how it ended.
    Playback(player::Event),
    /// Save now: the event loop ends right after.
    Stop,
}

/// Move `index` by `delta` within `0..len`: `None` at either end. The
/// usual focus step in a list.
pub fn step(index: usize, len: usize, delta: i32) -> Option<usize> {
    let next = index as i64 + delta as i64;
    (next >= 0 && (next as usize) < len).then_some(next as usize)
}

/// The app runs a script, not under Matte: work it would do in the
/// background can be done at once (screenshots must not depend on timing),
/// and nothing reaches a server.
pub fn headless() -> bool {
    std::env::args().any(|a| a == "--headless")
}

/// The app's handle on the system. Cheap to clone; UI thread only.
#[derive(Clone)]
pub struct App {
    inner: Rc<Inner>,
}

/// What handles the app's events.
type Handler = Box<dyn FnMut(Event)>;
/// What runs the app's own script steps; whether it knew the step.
type ScriptSteps = Box<dyn FnMut(&str) -> bool>;

struct Inner {
    /// The system's APIs; `None` in a headless run.
    sdk: Option<&'static matte_sdk::App>,
    data_dir: PathBuf,
    local: LocalStorage,
    cache: CacheStorage,
    handler: RefCell<Option<Handler>>,
    script_steps: RefCell<Option<ScriptSteps>>,
}

thread_local! {
    static CURRENT: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Why the app couldn't start.
#[derive(Debug)]
pub enum Error {
    /// Not started by Matte: its API sockets aren't there.
    NotStarted(matte_sdk::Error),
    Io(std::io::Error),
    Platform(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotStarted(e) => write!(f, "not started by Matte (run it from Home, or with --headless --script): {e}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Platform(e) => write!(f, "Slint platform: {e}"),
        }
    }
}

/// Connect to the system (or set up a scripted run) and install the
/// platform Slint draws with. Call it once, first thing in `main`, before
/// the first Slint component is made.
pub fn start() -> Result<App, Error> {
    logger::init();
    let (sdk, data_dir, cache_dir) = match script::args() {
        Some((steps, data)) => {
            std::fs::create_dir_all(&data).map_err(Error::Io)?;
            script::install(steps).map_err(|e| Error::Platform(e.to_string()))?;
            // The cache next to it: what a scripted run cached is its own.
            let cache = PathBuf::from(format!("{}-cache", data.display()));
            (None, data, cache)
        }
        None => {
            let sdk: &'static matte_sdk::App = Box::leak(Box::new(matte_sdk::App::connect().map_err(Error::NotStarted)?));
            platform::install(sdk);
            platform::on_event(from_system);
            listen_to_player(sdk);
            (Some(sdk), PathBuf::from(DATA), PathBuf::from(CACHE))
        }
    };
    let app = App {
        inner: Rc::new(Inner {
            sdk,
            local: LocalStorage::new(matte_storage::local_dir(&data_dir)),
            cache: CacheStorage::new(cache_dir),
            data_dir,
            handler: RefCell::new(None),
            script_steps: RefCell::new(None),
        }),
    };
    CURRENT.with(|c| *c.borrow_mut() = Some(app.clone()));
    Ok(app)
}

/// What the system says, for the app (UI thread, from the platform). Frame
/// bookkeeping stays with the platform; the media keys and the rest aren't
/// used here.
fn from_system(e: matte_sdk::Event) {
    use matte_sdk::Event as E;
    match e {
        E::Open(intent) => deliver(Event::Open(intent)),
        E::Action(name) => {
            if let Some(a) = Action::from_name(&name) {
                deliver(Event::Action(a));
            }
        }
        E::Text(t) => deliver(Event::Text(t)),
        E::Visible(v) => deliver(Event::Visible(v)),
        E::Stop => deliver(Event::Stop),
        _ => {}
    }
}

/// The player's news, read on a thread of its own and handed to the UI
/// thread.
fn listen_to_player(sdk: &matte_sdk::App) {
    let events = match sdk.player_events() {
        Ok(e) => e,
        Err(e) => return log::warn!("jellyfin: no news from the player: {e}"),
    };
    let spawned = std::thread::Builder::new().name("player".into()).spawn(move || {
        for e in events {
            let _ = slint::invoke_from_event_loop(move || deliver(Event::Playback(e)));
        }
        log::info!("jellyfin: the player's events ended");
    });
    if let Err(e) = spawned {
        log::warn!("jellyfin: no news from the player: {e}");
    }
}

/// Hand an event to the app's handler (UI thread).
fn deliver(event: Event) {
    let Some(app) = CURRENT.with(|c| c.borrow().clone()) else { return };
    // Taken out while it runs: it may call back into the App.
    let taken = app.inner.handler.borrow_mut().take();
    if let Some(mut h) = taken {
        h(event);
        let mut slot = app.inner.handler.borrow_mut();
        if slot.is_none() {
            *slot = Some(h);
        }
    }
}

/// A script step the platform doesn't know, for the app's own: whether it
/// knew it.
fn script_step(step: &str) -> bool {
    let Some(app) = CURRENT.with(|c| c.borrow().clone()) else { return false };
    let taken = app.inner.script_steps.borrow_mut().take();
    let Some(mut f) = taken else { return false };
    let known = f(step);
    *app.inner.script_steps.borrow_mut() = Some(f);
    known
}

/// Log a call's failure; the app goes on.
/// The system answered `InvalidParameter`: it doesn't know a field of the
/// request (they are all optional, so it is only that).
fn refused_as_unknown(r: &Result<(), matte_sdk::Error>) -> bool {
    r.as_ref().err().is_some_and(|e| format!("{e:?}").contains("InvalidParameter"))
}

fn logged(what: &str, r: Result<(), matte_sdk::Error>) {
    if let Err(e) = r {
        log::warn!("jellyfin: {what}: {e:?}");
    }
}

/// What a headless run would have asked the system for, as one line of
/// JSON for the tests: `{"type": <kind>, ...the request}`. Header values
/// carry credentials: their names only.
fn log_request(kind: &str, request: impl serde::Serialize) {
    let mut v = serde_json::to_value(request).unwrap_or_default();
    if let Some(headers) = v.get_mut("headers").and_then(|h| h.as_array_mut()) {
        for h in headers {
            h["value"] = "…".into();
        }
    }
    let mut line = serde_json::Map::new();
    line.insert("type".into(), kind.into());
    match v {
        serde_json::Value::Object(o) => line.extend(o),
        v => {
            line.insert("value".into(), v);
        }
    }
    log::info!("request: {}", serde_json::Value::Object(line));
}

/// `text` cut to what a toast may hold.
fn toast_text(text: String) -> String {
    if text.chars().count() <= TOAST_MAX {
        return text;
    }
    let mut t: String = text.chars().take(TOAST_MAX - 1).collect();
    t.push('…');
    t
}

impl App {
    /// The app's own folder: `/data` in its container, kept until it is
    /// uninstalled.
    pub fn data_dir(&self) -> &Path {
        &self.inner.data_dir
    }

    /// Values the app keeps, by key, until it is removed (in `/data`).
    pub fn local_storage(&self) -> &LocalStorage {
        &self.inner.local
    }

    /// Values the app can fetch or make again (in `/cache`): the system may
    /// empty it.
    pub fn cache_storage(&self) -> &CacheStorage {
        &self.inner.cache
    }

    /// Set what handles [`Event`]s (replacing any before).
    pub fn on_event(&self, f: impl FnMut(Event) + 'static) {
        *self.inner.handler.borrow_mut() = Some(Box::new(f));
    }

    /// Steps of its own a headless script may use: `f` gets each step the
    /// platform doesn't know and says whether it knew it.
    pub fn on_script_step(&self, f: impl FnMut(&str) -> bool + 'static) {
        *self.inner.script_steps.borrow_mut() = Some(Box::new(f));
    }

    /// Run until the system stops the app. Show a window first.
    pub fn run(&self) -> Result<(), Error> {
        slint::run_event_loop().map_err(|e| Error::Platform(e.to_string()))
    }

    /// The viewer is done with the app (Back on its first screen).
    pub fn close(&self) {
        match self.inner.sdk {
            Some(s) => logged("quit", s.request_quit()),
            None => log_request("close", serde_json::json!({})),
        }
    }

    /// Play with the system player. It takes the screen; its news comes as
    /// [`Event::Playback`]. The token goes in `headers`, never in the URL.
    ///
    /// A system older than the request's newer fields answers
    /// `InvalidParameter` to the call itself, which is synchronous: it is
    /// called again without them, the starting tracks (decision 0062) first
    /// and then the subtitle files (decision 0052), and the viewer picks
    /// what the player offers.
    pub fn play(&self, mut request: player::Play) {
        match self.inner.sdk {
            Some(s) => {
                let mut r = s.play(&request);
                if refused_as_unknown(&r) && (request.audio_stream.is_some() || request.subtitle_stream.is_some() || request.subtitle_external.is_some()) {
                    log::info!("jellyfin: the system doesn't know the starting tracks, playing without");
                    (request.audio_stream, request.subtitle_stream, request.subtitle_external) = (None, None, None);
                    r = s.play(&request);
                }
                if refused_as_unknown(&r) && request.subtitles.is_some() {
                    log::info!("jellyfin: the system doesn't know subtitle files, playing without");
                    request.subtitles = None;
                    r = s.play(&request);
                }
                logged("play", r)
            }
            None => log_request("play", &request),
        }
    }

    /// Show a row on Home, in place of the app's row with the same id.
    pub fn publish(&self, row: content::Publish) {
        match self.inner.sdk {
            Some(s) => logged("publish on Home", s.publish(&row)),
            None => log_request("publish", &row),
        }
    }

    /// Take a row off Home.
    pub fn unpublish(&self, id: &str) {
        match self.inner.sdk {
            Some(s) => logged("unpublish from Home", s.unpublish(id)),
            None => log_request("unpublish", serde_json::json!({ "id": id })),
        }
    }

    fn toast(&self, text: String, tone: Tone, history: bool) {
        let text = toast_text(text);
        match self.inner.sdk {
            Some(s) => logged("toast", s.notify(&text, tone, history)),
            None => log_request("notify", serde_json::json!({ "text": text, "tone": tone, "history": history })),
        }
    }

    /// A toast for news the screen already shows, or for an answer to the
    /// key just pressed.
    pub fn flash(&self, text: impl Into<String>, tone: Tone) {
        self.toast(text.into(), tone, false)
    }

    /// A toast also kept in Quick settings: failures, and what the viewer
    /// may have missed.
    pub fn notify(&self, text: impl Into<String>, tone: Tone) {
        self.toast(text.into(), tone, true)
    }

    /// Ask for text with the system keyboard; [`Event::Text`] answers.
    pub fn text_input(&self, request: RequestText) {
        match self.inner.sdk {
            Some(s) => logged("keyboard", s.request_text_with(&request)),
            None => log_request("text_input", &request),
        }
    }
}

/// The log, on stderr: Matte keeps an app's stderr (`matte-appctl logs`).
mod logger {
    struct Stderr;

    impl log::Log for Stderr {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Info
        }

        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                eprintln!("{} {}", r.level(), r.args());
            }
        }

        fn flush(&self) {}
    }

    pub fn init() {
        if log::set_logger(&Stderr).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_stays_in_the_list() {
        assert_eq!(step(0, 3, -1), None);
        assert_eq!(step(0, 3, 1), Some(1));
        assert_eq!(step(2, 3, 1), None);
        assert_eq!(step(0, 0, 1), None);
    }

    #[test]
    fn toasts_fit_what_the_system_takes() {
        assert_eq!(toast_text("Server removed".into()), "Server removed");
        let long = toast_text("é".repeat(300));
        assert_eq!(long.chars().count(), TOAST_MAX);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn only_the_actions_the_app_uses_are_known() {
        assert_eq!(Action::from_name("ok"), Some(Action::Ok));
        assert_eq!(Action::from_name("back"), Some(Action::Back));
        assert_eq!(Action::from_name("play-pause"), None);
    }
}
