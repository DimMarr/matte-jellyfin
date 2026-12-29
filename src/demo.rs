//! A made-up server for headless screenshots and tests
//! (`matte-jellyfin --headless --script "server-demo ... shot:x.png"`): the
//! steps the SDK hands over (`App::on_script_step`). Never a real server:
//! headless runs make no request (`Jellyfin::ask`).

use crate::api::{Item, PublicUser, Server, User, View, ViewKind};
use crate::{Jellyfin, Library};
use slint::{Rgb8Pixel, SharedPixelBuffer};

/// Run one of the demo steps; whether `step` is one.
pub fn step(j: &mut Jellyfin, step: &str) -> bool {
    match step {
        // A server found, its users to choose from.
        "server-demo" => {
            j.forget();
            j.session = crate::session::Session { device_id: j.session.device_id.clone(), ..crate::session::Session::empty() };
            j.session.add_server(server());
            j.users = vec![user("Ana", true), user("Leo", false)];
            j.codes = true;
            j.users_known = true;
            j.nav.reset();
        }
        // "Choose your server": two saved (the first also found on the
        // network), one only found.
        "servers-demo" => {
            j.forget();
            j.session = crate::session::Session { device_id: j.session.device_id.clone(), ..crate::session::Session::empty() };
            j.session.add_server(Server { id: "a".repeat(32), ..server() });
            j.session.add_server(Server { id: "c".repeat(32), url: "https://jellyfin.example.com".into(), name: "Grandma's".into() });
            j.session.last_server = None;
            let found = |id: &str, url: &str, name: &str| crate::discovery::Found { id: id.repeat(32), url: url.into(), name: name.into() };
            j.found = vec![found("a", "http://192.168.1.20:8096", "Living room"), found("b", "http://nas.local:8096", "NAS")];
            j.nav.reset();
        }
        // "Who's watching?": Ana with her picture, Leo without one.
        "users-demo" => {
            j.forget();
            j.session = crate::session::Session { device_id: j.session.device_id.clone(), ..crate::session::Session::empty() };
            j.session.add_server(server());
            let ana = PublicUser { id: "u-ana".into(), primary_image_tag: Some("demo".into()), ..user("Ana", true) };
            j.users = vec![ana, PublicUser { id: "u-leo".into(), ..user("Leo", false) }];
            j.codes = true;
            let (w, h) = crate::AVATAR;
            j.posters.insert(format!("u-ana#avatar@{w}x{h}"), Some(avatar(crate::AVATAR)));
            j.users_known = true;
            j.nav.reset();
        }
        // "Who's watching?" before the server has answered.
        "users-loading-demo" => j.users_known = false,
        // A server that takes no codes.
        "no-codes-demo" => j.codes = false,
        // The signed-in user may change their picture (the server said so
        // when they came in use).
        "account-demo" => {
            let tag = j.session.user().and_then(|u| u.image_tag.clone());
            j.account_known(crate::Account { image_tag: tag, may_change_picture: true, ..Default::default() });
        }
        // The panel is open: the server's answer comes only now.
        "late-account-demo" => j.account_known(crate::Account { image_tag: None, may_change_picture: true, ..Default::default() }),
        // Ana and Leo signed in, Leo last, then a new start: asked who is
        // watching, or not.
        "ask-demo" | "reopen-demo" => {
            j.forget();
            j.session = crate::session::Session { device_id: j.session.device_id.clone(), ..crate::session::Session::empty() };
            j.session.add_server(server());
            for (id, name) in [("u-ana", "Ana"), ("u-leo", "Leo")] {
                j.session.signed_in(User { id: id.into(), name: name.into(), token: "demo".into(), image_tag: None });
            }
            j.session.ask_user = step == "ask-demo";
            j.codes = true;
            j.launched();
        }
        // The server turned the token of who is watching down.
        "refused-demo" => {
            if let Some(id) = j.session.user().map(|u| u.id.clone()) {
                j.refused(&id);
            }
        }
        // The server in use doesn't answer when its libraries are asked for.
        "unreachable-demo" => j.views_failed(matte_http::Error::Network("connection refused".into())),
        // Quick Connect: the code to enter on a phone.
        "code-demo" => {
            j.open_over(crate::Over::Code(crate::Code { text: "482913".into(), cancelled: Default::default() }));
        }
        // Signed in: films and shows, some with posters, some watched.
        "library-demo" => {
            j.forget();
            j.session = crate::session::Session { device_id: j.session.device_id.clone(), ..crate::session::Session::empty() };
            let other = Server { id: String::new(), url: "https://jellyfin.example.com".into(), name: "Grandma's".into() };
            j.session.add_server(other);
            j.session.add_server(server());
            j.session.signed_in(User { id: "a1".into(), name: "Ana".into(), token: "demo".into(), image_tag: Some("demo".into()) });
            // Her picture, at the top right and on the Account panel.
            for (w, h) in [crate::AVATAR_HEADER, crate::AVATAR_PANEL] {
                j.posters.insert(format!("a1#avatar@{w}x{h}"), Some(avatar((w, h))));
            }
            let views = vec![
                View { id: "v1".into(), name: "Films".into(), kind: ViewKind::Films },
                View { id: "v2".into(), name: "Shows".into(), kind: ViewKind::Shows },
            ];
            j.set_views(views);
            // Home is first.
            j.libraries[1] = library(films());
            j.libraries[2] = library(shows());
            for (n, i) in j.libraries.iter().flat_map(|l| l.items.iter()).enumerate() {
                if i.has_poster() {
                    j.posters.insert(i.id.clone(), Some(poster(n)));
                    j.poster_order.push_back(i.id.clone());
                }
            }
            j.nav.reset();
        }
        // Home: a film and an episode left in the middle, the next episode
        // of a show, what is new in each library.
        "home-demo" => {
            let films = films();
            let eps = episodes("Severance");
            let shelf = |title: &str, kind, items: Vec<Item>| crate::Shelf { title: title.into(), kind, items };
            let resumed = films[1].clone();
            j.home.rows = vec![
                // The last added with a backdrop, films and shows.
                shelf(
                    "",
                    crate::ShelfKind::Featured,
                    shows().into_iter().chain(films.iter().rev().cloned()).filter(|i| i.has_backdrop()).take(crate::FEATURED).collect(),
                ),
                shelf("Continue watching", crate::ShelfKind::NextUp, vec![resumed.clone(), eps[1].clone(), eps[3].clone()]),
                shelf("Favorites", crate::ShelfKind::Favorites, films.iter().chain(shows().iter()).filter(|i| i.favorite()).cloned().collect()),
            ];
            (j.home.loaded, j.home.loading) = (true, false);
            // Continue watching's pictures (16:9): an episode's still, a
            // film's backdrop, as the server would send them.
            let (w, h) = crate::CARD;
            for (n, i) in [&resumed, &eps[1], &eps[3]].into_iter().enumerate() {
                let key = match i.kind {
                    crate::api::Kind::Episode => format!("{}@{w}x{h}", i.id),
                    _ => format!("{}#backdrop@{w}x{h}", i.id),
                };
                j.posters.insert(key, Some(still_at(w, h, n)));
            }
            // Favorites' backdrops too.
            for (n, i) in j.home.rows[2].items.iter().filter(|i| i.has_backdrop()).enumerate() {
                j.posters.insert(format!("{}#backdrop@{w}x{h}", i.id), Some(still_at(w, h, n + 3)));
            }
            // The featured title's backdrop, as if it had loaded.
            j.backdrop_shown = Some(backdrop());
        }
        // What a search for "e" found: films, shows, episodes, people and a
        // collection, each in its row.
        "search-demo" => {
            let mut found: Vec<Item> = films().into_iter().chain(shows()).filter(|i| i.name.contains('e')).take(7).collect();
            found.extend(episodes("Severance").into_iter().take(5));
            for (n, name) in ["Emily Blunt", "Eva Green", "Ewan McGregor", "Elizabeth Olsen"].iter().enumerate() {
                found.push(item(serde_json::json!({"Id": format!("a{n:03}"), "Name": name, "Type": "Person", "ImageTags": {"Primary": "t"}})));
            }
            found.push(item(serde_json::json!({"Id": "c001", "Name": "The Dune Collection", "Type": "BoxSet", "ImageTags": {"Primary": "t"}})));
            j.query = "e".into();
            j.searches += 1;
            let i = j.nav.search();
            j.libraries[i] = library(crate::results::arrange(found));
            // Their pictures, as the server would send them.
            let (w, h) = crate::CARD;
            for (n, it) in j.libraries[i].items.clone().iter().enumerate() {
                if it.kind == crate::api::Kind::Episode {
                    j.posters.insert(format!("{}@{w}x{h}", it.id), Some(still_at(w, h, n)));
                } else {
                    j.posters.insert(it.id.clone(), Some(poster(n)));
                }
            }
        }
        // A collection's page, its films loaded.
        "saga-demo" => {
            let saga = item(serde_json::json!({
                "Id": "c001",
                "Name": "The Dune Collection",
                "Type": "BoxSet",
                "Overview": "The made-up server's collection: every film of the saga, in the order they came out.",
                "ImageTags": {"Primary": "t"},
                "BackdropImageTags": ["b"],
            }));
            j.open(saga, String::new());
            if let Some(p) = j.pages.last_mut() {
                p.loading = false;
                p.children = films().into_iter().take(9).collect();
            }
            pictures(j);
        }
        // The page in front (a film, an episode or a show) has its details:
        // genres, who made it, a 4K HDR file with DTS-HD MA audio.
        "film-demo" => {
            let Some(p) = j.pages.last_mut() else { return true };
            p.set_details(details());
            pictures(j);
        }
        // The same film in three versions: a 4K file, a 1080p one and a
        // longer cut.
        "versions-demo" => {
            let Some(p) = j.pages.last_mut() else { return true };
            let d = versions(&p.item.id);
            p.set_details(d);
            pictures(j);
        }
        // The longer cut was left at 30 minutes on its own (Jellyfin 12).
        "place-demo" => j.place_known(item(serde_json::json!({
            "Id": "e0c0", "Type": "Movie", "RunTimeTicks": HOUR * 5 / 2, "UserData": {"PlaybackPositionTicks": HOUR / 2},
        }))),
        // The page in front (a show or a season) has loaded.
        "page-demo" => {
            let show = j.pages.first().map(|p| p.item.name.clone()).unwrap_or_default();
            let Some(p) = j.pages.last_mut() else { return true };
            p.loading = false;
            p.children = match p.item.kind {
                crate::api::Kind::Series => seasons(&p.item.id),
                // A person's: their films, as the server would list them.
                crate::api::Kind::Person => films().into_iter().rev().take(6).collect(),
                _ => episodes(&show),
            };
            // The show is picked up where it was left: S2 · E2, halfway.
            if p.item.kind == crate::api::Kind::Series {
                let e = episodes(&show).remove(1);
                p.next = crate::Next::Known(crate::Target { item: e, again: false });
            }
            pictures(j);
        }
        // The page in front's pictures are here.
        "pictures-demo" => pictures(j),
        // An episode played to the end: the next one, counted down.
        "next-demo" => {
            let mut next = episodes("Severance").remove(3);
            next.overview = "Mark leads the team through a new file while Helly looks for a way out, and Irving finds a painting he has never seen.".into();
            j.load_still(&next);
            j.up_next("e003".into(), next);
            if let Some(crate::Over::Next(n)) = j.over.last_mut() {
                n.still = Some(still());
            }
        }
        _ => return false,
    }
    true
}

/// The made-up genres: each title has one, by its number.
pub fn genres() -> Vec<crate::filter::Genre> {
    [("0a01", "Comedy"), ("0a02", "Drama"), ("0a03", "Science Fiction")]
        .iter()
        .map(|(id, name)| crate::filter::Genre { id: (*id).into(), name: (*name).into() })
        .collect()
}

/// What the made-up server answers for the library in front, as the
/// real one would: the titles that pass its filter.
pub fn serve(j: &mut Jellyfin) {
    let Some(v) = j.library_view().cloned() else { return };
    let all = match v.id.as_str() {
        "v1" => films(),
        "v2" => shows(),
        _ => return,
    };
    let f = j.filter();
    let passes = |i: &Item| {
        let n: usize = i.id[1..].parse().unwrap_or(0);
        !(f.unwatched && i.played())
            && !(f.favorites && !i.favorite())
            // Every third film is in 4K.
            && !(f.uhd && !n.is_multiple_of(3))
            && f.genre.as_ref().is_none_or(|g| genres().get(n % 3).is_some_and(|x| x.id == g.id))
            && f.decade.is_none_or(|d| i.production_year.is_some_and(|y| y / 10 * 10 == u32::from(d)))
    };
    let items: Vec<Item> = all.into_iter().filter(passes).collect();
    let section = j.nav.section;
    j.libraries[section] = library(items);
}

fn server() -> Server {
    Server { id: String::new(), url: "http://192.168.1.20:8096".into(), name: "Living room".into() }
}

fn user(name: &str, has_password: bool) -> PublicUser {
    PublicUser { id: String::new(), name: name.into(), has_password, primary_image_tag: None }
}

fn library(items: Vec<Item>) -> Library {
    Library { next: Some(items.len()), total: items.len(), found: Some(items.len()), items, loading: false, error: None, want: None }
}

/// An item as the server would send it.
fn item(json: serde_json::Value) -> Item {
    serde_json::from_value(json).expect("a made-up item")
}

const HOUR: u64 = 36_000_000_000;

fn films() -> Vec<Item> {
    let names = [
        "Arrival",
        "Blade Runner 2049",
        "Coco",
        "Dune",
        "Everything Everywhere All at Once",
        "Fargo",
        "Gravity",
        "Her",
        "Inception",
        "Jaws",
        "Knives Out",
        "Lady Bird",
    ];
    names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            item(serde_json::json!({
                "Id": format!("f{n:03}"),
                "Name": name,
                "Type": "Movie",
                "ProductionYear": 1975 + (n as u32 * 4) % 48,
                "RunTimeTicks": 2 * HOUR,
                "OfficialRating": "PG-13",
                "Overview": "A film from the made-up server, with an overview long enough to wrap over the three lines the page gives it, as real ones do.",
                "ImageTags": if n % 4 == 3 { serde_json::Value::Null } else { serde_json::json!({"Primary": "t"}) },
                "BackdropImageTags": if n % 2 == 0 || n == 1 { serde_json::json!(["b"]) } else { serde_json::json!([]) },
                "UserData": {
                    "PlaybackPositionTicks": if n == 1 { HOUR } else { 0 },
                    "Played": n == 2,
                    "IsFavorite": matches!(n, 0 | 3 | 4 | 8),
                },
            }))
        })
        .collect()
}

fn shows() -> Vec<Item> {
    ["Bluey", "Severance", "The Office"]
        .iter()
        .enumerate()
        .map(|(n, name)| {
            item(serde_json::json!({
                "Id": format!("s{n:03}"),
                "Name": name,
                "Type": "Series",
                "ProductionYear": 2018 + n as u32,
                "Overview": "A show from the made-up server.",
                "ImageTags": {"Primary": "t"},
                "BackdropImageTags": ["b"],
                "UserData": {"UnplayedItemCount": n * 3, "IsFavorite": n == 1},
            }))
        })
        .collect()
}

/// The film `id` with three files: itself, and two more.
fn versions(id: &str) -> crate::api::Details {
    let mut json = details_json();
    let hd = serde_json::json!([
        {"Index": 0, "Type": "Video", "Codec": "h264", "IsDefault": true, "Width": 1920, "Height": 804, "VideoRange": "SDR", "VideoRangeType": "SDR"},
        {"Index": 1, "Type": "Audio", "Codec": "ac3", "IsDefault": true, "Language": "eng", "Channels": 6},
        {"Index": 2, "Type": "Subtitle", "Codec": "subrip", "Language": "eng"},
    ]);
    json["MediaSources"] = serde_json::json!([
        {"Id": id, "Name": "2160p", "Type": "Default", "RunTimeTicks": 2 * HOUR, "Size": 58_300_000_000u64, "MediaStreams": json["MediaStreams"]},
        {"Id": "ab10", "Name": "1080p", "Type": "Default", "RunTimeTicks": 2 * HOUR, "Size": 9_800_000_000u64, "MediaStreams": hd},
        {"Id": "e0c0", "Name": "Extended Cut", "Type": "Default", "RunTimeTicks": HOUR * 5 / 2, "Size": 12_400_000_000u64, "MediaStreams": hd},
    ]);
    serde_json::from_value(json).expect("made-up versions")
}

/// What the server says of a film: a 4K HDR10 file in Matroska, with
/// DTS-HD MA audio the box can't decode.
fn details() -> crate::api::Details {
    serde_json::from_value(details_json()).expect("made-up details")
}

fn details_json() -> serde_json::Value {
    serde_json::json!({
        "Genres": ["Science Fiction", "Drama", "Adventure"],
        "CommunityRating": 7.84,
        "CriticRating": 83,
        "People": [
            {"Id": "a001", "Name": "Timothée Chalamet", "Type": "Actor", "Role": "Paul Atreides", "PrimaryImageTag": "p"},
            {"Id": "a002", "Name": "Zendaya", "Type": "Actor", "Role": "Chani", "PrimaryImageTag": "p"},
            {"Id": "a003", "Name": "Rebecca Ferguson", "Type": "Actor", "Role": "Lady Jessica", "PrimaryImageTag": "p"},
            {"Id": "a004", "Name": "Oscar Isaac", "Type": "Actor", "Role": "Duke Leto Atreides"},
            {"Id": "a005", "Name": "Josh Brolin", "Type": "Actor", "Role": "Gurney Halleck", "PrimaryImageTag": "p"},
            {"Id": "a006", "Name": "Denis Villeneuve", "Type": "Director", "PrimaryImageTag": "p"},
            {"Id": "a007", "Name": "Jon Spaihts", "Type": "Writer"},
        ],
        "MediaSources": [{"Container": "matroska,webm"}],
        "MediaStreams": [
            {"Index": 0, "Type": "Video", "Codec": "hevc", "Profile": "Main 10", "IsDefault": true, "Width": 3840, "Height": 2160, "VideoRange": "HDR", "VideoRangeType": "HDR10"},
            {"Index": 1, "Type": "Audio", "Codec": "dts", "Profile": "DTS-HD MA", "IsDefault": true, "Language": "eng", "Channels": 8},
            {"Index": 2, "Type": "Audio", "Codec": "ac3", "Language": "fre", "Channels": 6},
            {"Index": 3, "Type": "Subtitle", "Codec": "subrip", "Language": "eng"},
            {"Index": 4, "Type": "Subtitle", "Codec": "subrip", "Language": "fre"},
        ],
    })
}

fn seasons(series: &str) -> Vec<Item> {
    (1..=2)
        .map(|n| {
            item(serde_json::json!({
                "Id": format!("{series}{n:02}"),
                "Name": format!("Season {n}"),
                "Type": "Season",
                "IndexNumber": n,
                "UserData": {"Played": n == 1, "UnplayedItemCount": if n == 1 { 0 } else { 8 }},
            }))
        })
        .collect()
}

fn episodes(series: &str) -> Vec<Item> {
    (1..=8)
        .map(|n| {
            item(serde_json::json!({
                "Id": format!("e{n:03}"),
                "Name": format!("Episode {n}"),
                "Type": "Episode",
                "SeriesName": series,
                "SeriesId": "5e",
                "IndexNumber": n,
                "ParentIndexNumber": 2,
                "ImageTags": {"Primary": "t"},
                "RunTimeTicks": HOUR / 2,
                "PremiereDate": format!("2023-0{}-1{}T00:00:00.0000000Z", 1 + n / 4, n),
                "Overview": format!("In episode {n}, the caravan reaches another outpost and the crew must decide whom to trust."),
                "UserData": {"Played": n == 1, "PlaybackPositionTicks": if n == 2 { HOUR / 6 } else { 0 }},
            }))
        })
        .collect()
}

/// The pictures of the page in front, as if the server had sent them: its
/// backdrop, and its seasons', episodes' or films' pictures.
fn pictures(j: &mut Jellyfin) {
    let Some(p) = j.pages.last() else { return };
    let children = p.children.clone();
    if let Some(id) = j.pages.iter().rev().find_map(|p| p.item.backdrop_id().map(String::from)) {
        j.keep_backdrop(id, backdrop());
    }
    for (n, c) in children.iter().enumerate() {
        if c.kind == crate::api::Kind::Episode {
            let (w, h) = crate::EPISODE;
            j.posters.insert(format!("{}@{w}x{h}", c.id), Some(still_at(w, h, n)));
        } else {
            j.posters.insert(c.id.clone(), Some(poster(n)));
        }
    }
}

/// A backdrop: a wide landscape of colour, shaded as the app shades one.
fn backdrop() -> slint::Image {
    let (w, h) = crate::BACKDROP;
    let mut b = SharedPixelBuffer::<Rgb8Pixel>::new(w, h);
    for (i, p) in b.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
        // A warm sky over a dark dune.
        let dune = y > 0.55 + 0.12 * (x * 6.0).sin() * (1.0 - x);
        *p = if dune {
            Rgb8Pixel { r: (120.0 + 60.0 * x) as u8, g: (70.0 + 30.0 * x) as u8, b: 40 }
        } else {
            Rgb8Pixel { r: (230.0 - 60.0 * y) as u8, g: (150.0 - 40.0 * y + 40.0 * x) as u8, b: (90.0 + 90.0 * x) as u8 }
        };
    }
    crate::pictures::shade_backdrop(&mut b);
    slint::Image::from_rgb8(b)
}

/// An episode's still at `w` x `h`, its own shade.
fn still_at(w: u32, h: u32, n: usize) -> slint::Image {
    let mut b = SharedPixelBuffer::<Rgb8Pixel>::new(w, h);
    let k = (n % 4) as f32 * 30.0;
    for (i, p) in b.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
        *p = Rgb8Pixel { r: (30.0 + 60.0 * x + k) as u8, g: (60.0 + 50.0 * (1.0 - y)) as u8, b: (90.0 + 80.0 * y) as u8 };
    }
    slint::Image::from_rgb8(b)
}

/// An episode's still: a 16:9 gradient.
fn still() -> slint::Image {
    let (w, h) = crate::STILL;
    let mut b = SharedPixelBuffer::<Rgb8Pixel>::new(w, h);
    for (i, p) in b.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
        *p = Rgb8Pixel { r: (30.0 + 60.0 * x) as u8, g: (60.0 + 50.0 * (1.0 - y)) as u8, b: (90.0 + 80.0 * y) as u8 };
    }
    slint::Image::from_rgb8(b)
}

/// A user's picture: a warm face-like disc on a cool ground.
fn avatar((w, h): (u32, u32)) -> slint::Image {
    let mut b = SharedPixelBuffer::<Rgb8Pixel>::new(w, h);
    for (i, p) in b.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32 - 0.5, (i as u32 / w) as f32 / h as f32);
        let head = x * x + (y - 0.4) * (y - 0.4) < 0.05;
        let shoulders = y > 0.75 && x.abs() < 0.4;
        *p = if head || shoulders {
            Rgb8Pixel { r: 222, g: (170.0 - 40.0 * y) as u8, b: 130 }
        } else {
            Rgb8Pixel { r: 60, g: (110.0 + 60.0 * y) as u8, b: 160 }
        };
    }
    slint::Image::from_rgb8(b)
}

/// A poster: a gradient of its own colour.
fn poster(n: usize) -> slint::Image {
    let (w, h) = crate::POSTER;
    let hue = [(0x6B, 0x4F, 0xC8), (0x1E, 0x7A, 0x50), (0xC8, 0x6B, 0x2E), (0x2E, 0x6B, 0xC8), (0xA8, 0x3A, 0x5A)][n % 5];
    let mut b = SharedPixelBuffer::<Rgb8Pixel>::new(w, h);
    for (i, p) in b.make_mut_slice().iter_mut().enumerate() {
        let y = (i as u32 / w) as f32 / h as f32;
        let k = 1.0 - 0.7 * y;
        *p = Rgb8Pixel { r: (hue.0 as f32 * k) as u8, g: (hue.1 as f32 * k) as u8, b: (hue.2 as f32 * k) as u8 };
    }
    slint::Image::from_rgb8(b)
}
