//! Jellyfin, run headless (no shell), with a made-up server (`demo` steps):
//! never a real one.

use std::path::{Path, PathBuf};
use std::process::Command;

const FOCUS: [u8; 3] = [0xFF, 0xFF, 0xFF];
const GROUND: [u8; 3] = [0x0E, 0x0D, 0x0C];
/// Leo's colour, from the palette of users without a picture.
const LEO: [u8; 3] = [0x6A, 0x4B, 0xC4];

/// Run `script` and shoot the screen: the picture and what the app logged
/// (what it asked the shell for).
fn render(name: &str, script: &str) -> (PathBuf, String) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("jellyfin-render");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(format!("{name}.png"));
    // Never signed in before.
    let data = dir.join(format!("data-{name}"));
    let _ = std::fs::remove_dir_all(&data);
    let run = Command::new(env!("CARGO_BIN_EXE_matte-jellyfin"))
        .args(["--headless", "--data", &data.to_string_lossy()])
        .args(["--script", &format!("{script} shot:{}", out.display())])
        .output()
        .expect("run matte-jellyfin");
    assert!(run.status.success());
    (out, String::from_utf8_lossy(&run.stderr).into_owned())
}

fn pixel(png_path: &Path, x: u32, y: u32) -> [u8; 3] {
    let shot = image::open(png_path).unwrap().into_rgb8();
    assert_eq!(shot.dimensions(), (1920, 1080));
    shot.get_pixel(x, y).0
}

#[test]
fn servers_are_cards_and_the_address_is_last() {
    // Two saved servers (the first also found), one only found, then
    // "Enter an address".
    let (p, _) = render("servers", "servers-demo");
    assert_eq!(pixel(&p, 327, 540), FOCUS, "the first card's ring");
    assert_ne!(pixel(&p, 648, 540), FOCUS, "the second card isn't focused");
    let (_, log) = render("address", "servers-demo right right right ok");
    assert!(log.contains(r#""title":"Server address""#) && log.contains(r#""layout":"address""#), "{log}");
}

#[test]
fn a_saved_server_leads_to_who_is_watching() {
    // OK on Living room: its users (none answer headless), then OK on
    // "Other" asks for a user name.
    let (_, log) = render("server-then-user", "servers-demo ok ok");
    assert!(log.contains(r#""title":"User name""#), "{log}");
}

#[test]
fn back_from_who_is_watching_goes_to_the_servers() {
    // OK on Living room: its users, none signed in. Back: the servers
    // again, the first focused, rather than out of the app.
    let (p, log) = render("server-then-back", "servers-demo ok back");
    assert!(!log.contains(r#""type":"close""#), "{log}");
    assert_eq!(pixel(&p, 327, 540), FOCUS, "the first card's ring");
}

#[test]
fn who_is_watching_shows_avatars() {
    // Ana has a picture, Leo his initial on his colour.
    let (p, _) = render("users", "users-demo");
    assert_eq!(pixel(&p, 506, 500), FOCUS, "Ana's ring");
    assert_eq!(pixel(&p, 840, 500), LEO, "the centre of Leo's circle");
}

#[test]
fn the_library_is_a_grid_of_posters() {
    // Right: the next tab (Films) opens; Down: into its posters.
    let (p, _) = render("library", "library-demo right down");
    // The first poster has the focus ring; the screen's margin is ground.
    assert_eq!(pixel(&p, 84, 400), FOCUS, "the focused poster's ring");
    assert_eq!(pixel(&p, 40, 900), GROUND);
}

/// From Home's tab, past Search: the avatar.
const AVATAR: &str = "library-demo up right right right right";

#[test]
fn account_is_the_avatar_at_the_top_right() {
    // Its ring, above the avatar's top; none on the tabs alone.
    let (p, _) = render("avatar", AVATAR);
    assert_eq!(pixel(&p, 1792, 38), FOCUS, "the avatar's ring");
    let (p, _) = render("no-avatar-ring", "library-demo");
    assert_ne!(pixel(&p, 1792, 38), FOCUS, "Home's tab is focused, not the avatar");
    // OK: the Account panel, Switch user focused first.
    let (p, _) = render("account", &format!("{AVATAR} ok"));
    assert_eq!(pixel(&p, 1000, 420), FOCUS, "Switch user is focused");
    assert_ne!(pixel(&p, 1000, 540), FOCUS, "Switch server isn't");
}

#[test]
fn asking_who_is_watching_is_saved_at_once() {
    let (_, _) = render("ask-user", &format!("{AVATAR} ok down down ok"));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("jellyfin-render/data-ask-user");
    let kept = std::fs::read_to_string(dir.join("local-storage/private/session")).expect("the session");
    assert!(kept.contains(r#""ask_user":true"#) && kept.contains(r#""ask_server":false"#), "{kept}");
}

#[test]
fn signing_out_is_asked_first_and_answered_no_unless_yes_is_chosen() {
    // The avatar > Sign out, the last row: Cancel is focused.
    for no in ["ok", "back"] {
        let (_, log) = render("sign-out-no", &format!("{AVATAR} ok down down down down down ok {no}"));
        assert!(!log.contains("Signed out"), "{no}: {log}");
    }
    let (_, log) = render("sign-out-yes", &format!("{AVATAR} ok down down down down down ok down ok"));
    assert!(log.contains("Signed out of Jellyfin"), "{log}");
}

#[test]
fn renaming_a_server() {
    // The avatar > Server settings > Rename: the keyboard, with its name.
    let (_, log) = render("rename", &format!("{AVATAR} ok down down down down ok ok"));
    let ask = log.lines().find(|l| l.contains(r#""title":"Server name""#)).expect(&log);
    assert!(ask.contains(r#""initial":"Living room""#) && ask.contains(r#""min_length":0"#), "{ask}");
}

#[test]
fn removing_a_server_is_asked_first() {
    // The avatar > Server settings > Remove this server > Remove.
    let (_, log) = render("remove-no", &format!("{AVATAR} ok down down down down ok down ok back"));
    assert!(!log.contains("Server removed"), "{log}");
    let (_, log) = render("remove-yes", &format!("{AVATAR} ok down down down down ok down ok down ok"));
    assert!(log.contains("Server removed"), "{log}");
}

#[test]
fn search_is_after_the_libraries_and_finds_films_and_shows() {
    // After the libraries: Search; OK types what to look for.
    let (_, log) = render("search", "library-demo right right right ok");
    assert!(log.contains(r#""title":"Search""#) && log.contains(r#""done_label":"Search""#), "{log}");
    // What was found: the first result has the focus, under the bar.
    let (p, _) = render("found", "library-demo right right right down search-demo down");
    assert_eq!(pixel(&p, 84, 400), FOCUS, "the first result's ring");
}

#[test]
fn a_film_plays_with_the_token_in_the_headers_only() {
    let (_, log) = render("play", "library-demo right down ok ok");
    let play = log.lines().find(|l| l.contains(r#""type":"play""#)).expect(&log);
    assert!(play.contains("/Videos/f000/stream?static=true"), "{play}");
    assert!(play.contains(r#""headers":[{"name":"Authorization","value":"…"}]"#), "{play}");
    assert!(!log.contains("Token="), "the token is never logged");
}

#[test]
fn the_next_episode_is_counted_down_and_can_be_cancelled() {
    // Play now has the focus: OK plays it, from the start.
    let (p, log) = render("next-now", "library-demo right next-demo ok");
    let play = log.lines().find(|l| l.contains(r#""type":"play""#)).expect(&log);
    assert!(play.contains("/Videos/e004/stream") && play.contains(r#""start_ms":0"#), "{play}");
    assert_ne!(pixel(&p, 1500, 620), FOCUS, "the countdown is gone");
    // Back, or Cancel: nothing plays.
    for no in ["back", "down ok"] {
        let (_, log) = render("next-cancel", &format!("library-demo right next-demo {no}"));
        assert!(!log.contains(r#""type":"play""#), "{no}: {log}");
    }
    let (p, _) = render("next", "library-demo right next-demo");
    assert_eq!(pixel(&p, 1500, 620), FOCUS, "Play now is focused");
}

#[test]
fn a_show_is_picked_up_from_its_page() {
    // A show's first button resumes where it was left: S2 · E2, at 10 min.
    let (_, log) = render("show-resume", "library-demo right right down ok page-demo ok");
    let play = log.lines().find(|l| l.contains(r#""type":"play""#)).expect(&log);
    assert!(play.contains("/Videos/e002/stream") && play.contains(r#""start_ms":600000"#), "{play}");
    // Marking a whole show (the button right of Resume) is asked first;
    // Back says no.
    let (_, log) = render("show-mark", "library-demo right right down ok page-demo right ok back");
    assert!(!log.contains(r#""type":"play""#) && !log.contains("Marked"), "{log}");
}

#[test]
fn a_library_is_sorted_from_its_bar_and_the_sort_is_kept() {
    // Up from the first row: the sort bar; OK lists the sorts, Date added.
    let (_, _) = render("sort", "library-demo right down up ok down ok");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("jellyfin-render/data-sort");
    let kept = std::fs::read_to_string(dir.join("local-storage/sort")).expect("the sorts in LocalStorage");
    assert!(kept.contains(r#""v1":{"by":"DateAdded","descending":true}"#), "{kept}");
}

#[test]
fn the_letter_rail_is_right_of_the_last_column() {
    // From the row's last poster, Right: the rail, on that poster's letter
    // (F), then Down to G. The poster loses the focus.
    let (p, _) = render("rail", "library-demo right down right right right right right right down");
    assert_eq!(pixel(&p, 1782, 421), FOCUS, "G on the rail is focused");
    assert_ne!(pixel(&p, 1444, 400), FOCUS, "the poster isn't");
}

#[test]
fn home_comes_first_and_resumes_what_was_left() {
    // Home is the first tab: Down, Watch on the featured titles; Down
    // again, Next up, whose first card resumes the film at 1 h.
    let (_, log) = render("home-resume", "library-demo home-demo down down ok");
    let play = log.lines().find(|l| l.contains(r#""type":"play""#)).expect(&log);
    assert!(play.contains("/Videos/f001/stream") && play.contains(r#""start_ms":3600000"#), "{play}");
    // Next up has the shows' episodes too, after the film.
    let (_, log) = render("home-rows", "library-demo home-demo down down right ok");
    let play = log.lines().find(|l| l.contains(r#""type":"play""#)).expect(&log);
    assert!(play.contains("/Videos/e002/stream"), "{play}");
    // Watch on a show opens it: nothing plays.
    let (_, log) = render("home-watch", "library-demo home-demo down ok");
    assert!(!log.contains(r#""type":"play""#), "{log}");
}

#[test]
fn launch_asks_who_is_watching_when_set() {
    // Ana and Leo signed in, Leo last: "Who's watching?", Leo focused.
    let (p, _) = render("launch-ask", "ask-demo");
    assert_eq!(pixel(&p, 840, 500), LEO, "the centre of Leo's circle");
    assert_eq!(pixel(&p, LEO_RING.0, LEO_RING.1), FOCUS, "Leo's ring");
}

#[test]
fn launch_reopens_the_last_user() {
    // Not asked: Leo's library, his initial at the top right.
    let (p, _) = render("launch-last", "reopen-demo");
    assert_ne!(pixel(&p, 840, 500), LEO, "no picker");
    assert_eq!(pixel(&p, HEADER_AVATAR.0, HEADER_AVATAR.1), LEO, "Leo's avatar");
}

#[test]
fn a_refused_token_asks_to_sign_in_again() {
    let (p, log) = render("refused", "reopen-demo refused-demo");
    assert!(log.contains("Sign in again, Leo"), "{log}");
    // Ana, Leo, Other: Leo's card, in the middle, is focused.
    assert_eq!(pixel(&p, 866, 500), FOCUS, "Leo's card is focused");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("jellyfin-render/data-refused");
    let kept = std::fs::read_to_string(dir.join("local-storage/private/session")).expect("the session");
    assert!(kept.contains(r#""name":"Leo""#) && kept.contains(r#""name":"Ana""#), "both kept");
}

#[test]
fn an_unreachable_server_is_chosen_again() {
    // "Choose your server": Living room, then "Enter an address".
    let (p, _) = render("unreachable", "reopen-demo unreachable-demo");
    assert_eq!(pixel(&p, 648, 540), FOCUS, "Living room's ring");
}

#[test]
fn an_unreachable_server_keeps_the_cached_library() {
    // Films and shows known from before: they stay, no picker.
    let (p, _) = render("unreachable-cached", "library-demo right down unreachable-demo");
    assert_eq!(pixel(&p, 84, 400), FOCUS, "the focused poster's ring");
    assert_ne!(pixel(&p, 648, 540), FOCUS, "no server card");
}

/// Leo's ring, his the second of four cards (Ana, Leo, Other, phone).
const LEO_RING: (u32, u32) = (746, 500);
/// The centre of the avatar at the top right.
const HEADER_AVATAR: (u32, u32) = (1792, 78);
