//! The pickers: "Choose your server" and "Who's watching?", as cards in one
//! row (`Place::Pick`). Built here from the session, what was found on the
//! network and the server's public users; `main` only draws and opens them.

use crate::api::PublicUser;
use crate::discovery::Found;
use crate::session::{SavedServer, Session};

/// `PickCard.kind` in ui/pick.slint.
pub const SERVER: i32 = 0;
pub const USER: i32 = 1;
pub const ADD: i32 = 2;
pub const OTHER: i32 = 3;
/// A picture of the bank (src/avatars.rs), to choose as one's own.
pub const BANK: i32 = 4;

/// Under "Who's watching?"'s cards, when the server takes codes.
pub const QUICK_CONNECT: &str = "Sign in with Quick Connect";
pub const QUICK_CONNECT_CAPTION: &str = "Approve this TV from the Jellyfin app on your phone or computer.";

/// Names and addresses from the network are untrusted: at most this long.
const MAX_LABEL: usize = 40;

/// Colours for a user without a picture: Matte's app colours.
const PALETTE: [u32; 6] = [0x1E7A50, 0x2B6CB0, 0x8C3A55, 0xB8432F, 0x2C7484, 0x6A4BC4];

/// What OK on a card does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    /// A saved server, by id.
    Saved(String),
    /// A server found on the network, not saved: its address.
    Found(String),
    /// Type an address.
    Address,
    /// A user of the server in use: signed in already, or to sign in
    /// (`password`: the keyboard opens for it).
    User { id: String, name: String, signed_in: bool, password: bool },
    /// Type a user name.
    Other,
    /// Quick Connect.
    Phone,
    /// Picture `i` of the bank, as the signed-in user's.
    Picture(usize),
    /// No picture for the signed-in user.
    RemovePicture,
}

/// A button under a picker's cards, with a line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub label: &'static str,
    pub caption: &'static str,
    pub open: Open,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub kind: i32,
    pub label: String,
    pub detail: String,
    pub badge: String,
    /// A user's: their first letter on `colour` when no picture.
    pub initial: String,
    pub colour: u32,
    /// A user's picture: their id and the picture's tag.
    pub picture: Option<(String, String)>,
    pub open: Open,
}

impl Card {
    fn new(kind: i32, label: &str, open: Open) -> Self {
        Card { kind, label: short(label), detail: String::new(), badge: String::new(), initial: String::new(), colour: 0, picture: None, open }
    }

    fn user(id: &str, name: &str, tag: Option<&str>, open: Open) -> Self {
        let key = if id.is_empty() { name } else { id };
        Card {
            initial: name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(),
            colour: initial_colour(key),
            picture: tag.filter(|_| !id.is_empty()).map(|t| (id.to_string(), t.to_string())),
            ..Card::new(USER, name, open)
        }
    }

    /// A picture's name, in `detail`: not drawn, for the logs and tests.
    fn named(mut self, name: &str) -> Self {
        self.detail = name.into();
        self
    }
}

/// Behind a picture of the bank while it is drawn.
const BANK_GROUND: u32 = 0x2A2733;

/// `s` without control characters, cut to `MAX_LABEL` characters.
fn short(s: &str) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    match clean.char_indices().nth(MAX_LABEL) {
        Some((i, _)) => format!("{}…", clean[..i].trim_end()),
        None => clean,
    }
}

/// An address as shown: without its scheme.
fn address(url: &str) -> String {
    short(url.strip_prefix("http://").or_else(|| url.strip_prefix("https://")).unwrap_or(url))
}

/// The saved servers (those found on the network say so), the others
/// found, then "Enter an address".
pub fn server_cards(session: &Session, found: &[Found]) -> Vec<Card> {
    let known = |f: &Found, s: &SavedServer| f.id == s.id || f.url == s.url;
    let mut cards: Vec<Card> = session
        .servers
        .iter()
        .map(|s| {
            let mut c = Card::new(SERVER, s.title(), Open::Saved(s.id.clone()));
            c.detail = address(&s.url);
            // Only a badge: a reply from the network never changes where a
            // saved server is reached (a LAN reply is untrusted).
            if found.iter().any(|f| known(f, s)) {
                c.badge = "found".into();
            }
            c
        })
        .collect();
    for f in found.iter().filter(|f| !session.servers.iter().any(|s| known(f, s))) {
        let mut c = Card::new(SERVER, &f.name, Open::Found(f.url.clone()));
        c.detail = address(&f.url);
        cards.push(c);
    }
    cards.push(Card::new(ADD, "Enter an address", Open::Address));
    cards
}

/// Those signed in on `server` (or who were), then its other public users,
/// then "Other", always last.
pub fn user_cards(server: &SavedServer, public: &[PublicUser]) -> Vec<Card> {
    let password = |id: &str, name: &str| public.iter().find(|p| same(&p.id, &p.name, id, name)).is_none_or(|p| p.has_password);
    let mut cards: Vec<Card> = server
        .users
        .iter()
        .map(|u| {
            let signed_in = !u.token.is_empty();
            let open = Open::User { id: u.id.clone(), name: u.name.clone(), signed_in, password: password(&u.id, &u.name) };
            let mut c = Card::user(&u.id, &u.name, u.image_tag.as_deref(), open);
            if !signed_in {
                c.badge = "Sign in again".into();
            }
            c
        })
        .collect();
    for p in public.iter().filter(|p| !server.users.iter().any(|u| same(&u.id, &u.name, &p.id, &p.name))) {
        let open = Open::User { id: p.id.clone(), name: p.name.clone(), signed_in: false, password: p.has_password };
        cards.push(Card::user(&p.id, &p.name, p.primary_image_tag.as_deref(), open));
    }
    cards.push(Card::new(OTHER, "Other", Open::Other));
    cards
}

/// Under "Who's watching?"'s cards when the server takes codes.
pub fn users_button(codes: bool) -> Option<Button> {
    codes.then_some(Button { label: QUICK_CONNECT, caption: QUICK_CONNECT_CAPTION, open: Open::Phone })
}

/// "Choose a picture": the bank's, in its order.
pub fn picture_cards(names: &[&str]) -> Vec<Card> {
    names.iter().enumerate().map(|(i, name)| Card { colour: BANK_GROUND, ..Card::new(BANK, "", Open::Picture(i)) }.named(name)).collect()
}

/// Under the pictures, when the user has one.
pub fn pictures_button(has_picture: bool) -> Option<Button> {
    has_picture.then_some(Button { label: "Remove picture", caption: "", open: Open::RemovePicture })
}

/// The same user: by id, or by name when one has no id.
fn same(id_a: &str, name_a: &str, id_b: &str, name_b: &str) -> bool {
    if id_a.is_empty() || id_b.is_empty() {
        name_a == name_b
    } else {
        id_a == id_b
    }
}

/// The colour of a user without a picture, always the same for an id.
pub fn initial_colour(id: &str) -> u32 {
    // FNV-1a: stable across runs and builds, unlike `DefaultHasher`.
    let h = id.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    PALETTE[h as usize % PALETTE.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Server, User};

    fn session() -> Session {
        let mut s = Session::empty();
        s.add_server(Server { id: "a".repeat(32), url: "http://192.168.1.20:8096".into(), name: "Living room".into() });
        s
    }

    fn found(id: char, url: &str, name: &str) -> Found {
        Found { id: id.to_string().repeat(32), url: url.into(), name: name.into() }
    }

    #[test]
    fn saved_then_found_then_address() {
        let found = [found('b', "http://nas.local:8096", "NAS"), found('a', "http://192.168.1.20:8096", "Living room")];
        let cards = server_cards(&session(), &found);
        let shown: Vec<(&str, &str, &str)> = cards.iter().map(|c| (c.label.as_str(), c.detail.as_str(), c.badge.as_str())).collect();
        assert_eq!(shown, [("Living room", "192.168.1.20:8096", "found"), ("NAS", "nas.local:8096", ""), ("Enter an address", "", "")]);
        assert_eq!(cards[0].open, Open::Saved("a".repeat(32)), "its saved address, not the reply's");
        assert_eq!(cards[1].open, Open::Found("http://nas.local:8096".into()));
        assert_eq!((cards[1].kind, cards[2].kind, cards[2].open.clone()), (SERVER, ADD, Open::Address));
    }

    #[test]
    fn a_saved_server_found_elsewhere_keeps_its_address() {
        let mut session = Session::empty();
        session.add_server(Server { id: "x".repeat(32), url: "https://a".into(), name: "A".into() });
        let cards = server_cards(&session, &[found('x', "http://b", "Not A")]);
        assert_eq!(cards.len(), 2, "not listed again");
        assert_eq!((cards[0].badge.as_str(), cards[0].detail.as_str()), ("found", "a"));
        assert_eq!(cards[0].open, Open::Saved("x".repeat(32)));
        assert_eq!(cards[1].kind, ADD);
    }

    #[test]
    fn a_long_name_from_the_network_is_cut() {
        let cards = server_cards(&Session::empty(), &[found('c', "http://10.0.0.2:8096", &"x\u{7}".repeat(500))]);
        assert_eq!(cards[0].label.chars().count(), MAX_LABEL + 1);
        assert!(cards[0].label.ends_with('…') && !cards[0].label.contains('\u{7}'));
    }

    #[test]
    fn signed_in_users_first_then_public_then_other() {
        let mut s = session();
        s.signed_in(User { id: "u-ana".into(), name: "Ana".into(), token: "t".into(), image_tag: Some("tag".into()) });
        let server = s.server().unwrap().clone();
        let public = |id: &str, name: &str, has_password| PublicUser { id: id.into(), name: name.into(), has_password, primary_image_tag: None };
        let cards = user_cards(&server, &[public("u-ana", "Ana", true), public("u-leo", "Leo", false)]);
        let labels: Vec<&str> = cards.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Ana", "Leo", "Other"]);
        assert_eq!(cards.iter().map(|c| c.kind).collect::<Vec<_>>(), [USER, USER, OTHER]);
        assert_eq!(cards[0].open, Open::User { id: "u-ana".into(), name: "Ana".into(), signed_in: true, password: true });
        assert_eq!(cards[0].picture, Some(("u-ana".into(), "tag".into())));
        assert_eq!(cards[1].open, Open::User { id: "u-leo".into(), name: "Leo".into(), signed_in: false, password: false });
        assert_eq!((cards[1].initial.as_str(), cards[1].picture.clone()), ("L", None));
        let saved = user_cards(&server, &[]);
        assert_eq!(saved.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Ana", "Other"], "the server didn't answer");
    }

    #[test]
    fn quick_connect_is_a_button_under_the_cards() {
        let b = users_button(true).unwrap();
        assert_eq!((b.label, b.open), (QUICK_CONNECT, Open::Phone));
        assert!(!b.caption.is_empty());
        assert_eq!(users_button(false), None, "the server takes no codes");
    }

    #[test]
    fn the_bank_then_remove() {
        let cards = picture_cards(&["fox", "cat"]);
        assert_eq!(cards.iter().map(|c| (c.kind, c.open.clone())).collect::<Vec<_>>(), [(BANK, Open::Picture(0)), (BANK, Open::Picture(1))]);
        assert_eq!((cards[1].label.as_str(), cards[1].detail.as_str()), ("", "cat"));
        assert_eq!(pictures_button(true).map(|b| b.open), Some(Open::RemovePicture));
        assert_eq!(pictures_button(false), None, "no picture to remove");
    }

    #[test]
    fn an_expired_user_signs_in_again() {
        let mut s = session();
        s.signed_in(User { id: "u-ana".into(), name: "Ana".into(), token: "t".into(), image_tag: None });
        s.expire("u-ana");
        let cards = user_cards(s.server().unwrap(), &[]);
        assert_eq!(cards[0].badge, "Sign in again");
        assert!(matches!(cards[0].open, Open::User { signed_in: false, password: true, .. }));
    }

    #[test]
    fn the_same_user_always_gets_the_same_colour() {
        assert_eq!(initial_colour("u-leo"), initial_colour("u-leo"));
        assert!(PALETTE.contains(&initial_colour("u-leo")));
        let colours: std::collections::HashSet<u32> = (0..60).map(|i| initial_colour(&format!("user-{i}"))).collect();
        assert!(colours.len() >= 4, "spread over the palette: {colours:?}");
    }
}
