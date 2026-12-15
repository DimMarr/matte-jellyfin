//! The session in the app's LocalStorage (docs/apps/storage.md in Matte):
//! kept until the app is removed, written whole or not at all. It holds
//! the access token, so it has a store of its own in a folder only the app
//! can open ([`private_store`]): the file is never readable by others, not
//! even while it is written. The rest of LocalStorage stays readable, as
//! Home reads the Next up stills in it.

use crate::api::{PublicUser, Server, User};
use matte_storage::LocalStorage;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// The session's key in its store.
const KEY: &str = "session";
/// The private store's folder, in LocalStorage's.
const PRIVATE_DIR: &str = "private";

/// The store the session is kept in: a folder of LocalStorage's that only
/// the app can open (0700), made so before anything goes in it. Values are
/// written into their folder first, so they are private from the start.
pub fn private_store(local: &LocalStorage) -> LocalStorage {
    let dir = local.dir().join(PRIVATE_DIR);
    let made = std::fs::create_dir_all(&dir).and_then(|_| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)));
    if let Err(e) = made {
        // Saving then fails: the viewer is told, nothing is written elsewhere.
        log::error!("jellyfin: can't make the session's folder private: {e}");
    }
    LocalStorage::new(dir)
}
/// Where the session was before LocalStorage, in the app's data folder.
const OLD_FILE: &str = "jellyfin.json";

/// What is kept between boots: this box's id, the servers set up with who
/// is signed in on each, and what to reopen on. Never a password.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// This box, for the server's list of devices: random, made once.
    pub device_id: String,
    pub servers: Vec<SavedServer>,
    /// The id of the server in use.
    #[serde(default)]
    pub last_server: Option<String>,
    /// Ask which server at launch, when there are several.
    #[serde(default)]
    pub ask_server: bool,
    /// Ask who is watching at launch, when several are signed in.
    #[serde(default)]
    pub ask_user: bool,
}

/// A server set up, with the users signed in there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedServer {
    /// The server's own id; the address for a server saved before it was kept.
    pub id: String,
    pub url: String,
    pub name: String,
    /// What the viewer called it, if not its own name.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub users: Vec<User>,
    /// The id of the user in use here.
    #[serde(default)]
    pub last_user: Option<String>,
}

impl SavedServer {
    /// What to call it: the viewer's name for it, else its own.
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    /// Saved by 0.4.x, which didn't keep the server's id.
    pub fn unidentified(&self) -> bool {
        self.id.is_empty() || self.id == self.url
    }
}

/// Where to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    PickServer,
    PickUser,
    Ready,
}

/// The shape saved by 0.4.x: one server and user, the others kept aside.
#[derive(Deserialize)]
struct Old {
    device_id: String,
    server: Option<Server>,
    user: Option<User>,
    #[serde(default)]
    others: Vec<OldAccount>,
}

#[derive(Deserialize)]
struct OldAccount {
    server: Server,
    user: Option<User>,
}

impl Old {
    fn upgrade(self) -> Session {
        let mut s = Session { device_id: self.device_id, servers: vec![], last_server: None, ask_server: false, ask_user: false };
        let all = self.server.map(|server| OldAccount { server, user: self.user }).into_iter().chain(self.others);
        for a in all {
            let id = if a.server.id.is_empty() { a.server.url.clone() } else { a.server.id.clone() };
            let last_user = a.user.as_ref().map(|u| u.id.clone());
            s.last_server.get_or_insert_with(|| id.clone());
            s.servers.push(SavedServer { id, url: a.server.url, name: a.server.name, label: None, users: a.user.into_iter().collect(), last_user });
        }
        s
    }
}

/// A saved session, in the new shape or the one before it.
fn parse(v: serde_json::Value) -> serde_json::Result<Session> {
    match v.get("servers") {
        Some(_) => serde_json::from_value(v),
        None => serde_json::from_value::<Old>(v).map(Old::upgrade),
    }
}

impl Session {
    /// The saved one, or a new one (none yet, or a damaged one).
    pub fn load(store: &LocalStorage) -> Self {
        match store.get_json::<serde_json::Value>(KEY) {
            Ok(Some(v)) => match parse(v) {
                Ok(s) => return s,
                Err(e) => log::warn!("jellyfin: the saved session: {e}; sign in again"),
            },
            Ok(None) => {}
            Err(e) => log::warn!("jellyfin: the saved session: {e}; sign in again"),
        }
        Self { device_id: device_id(), ..Self::empty() }
    }

    /// Nothing set up, no device id yet.
    pub fn empty() -> Self {
        Self { device_id: String::new(), servers: vec![], last_server: None, ask_server: false, ask_user: false }
    }

    /// Move a session saved by a version before LocalStorage
    /// (`<data>/jellyfin.json`) into `store`, so updating doesn't sign
    /// the viewer out. One already in `store` wins.
    pub fn migrate(data_dir: &Path, store: &LocalStorage) {
        let old = data_dir.join(OLD_FILE);
        let Ok(b) = std::fs::read(&old) else { return };
        if !store.contains(KEY) {
            match serde_json::from_slice(&b).and_then(parse) {
                Ok(s) => {
                    if let Err(e) = s.save(store) {
                        // Kept where it was: read again next time.
                        return log::warn!("jellyfin: can't move the session to local storage: {e}");
                    }
                }
                Err(e) => log::warn!("jellyfin: {}: {e}; sign in again", old.display()),
            }
        }
        let _ = std::fs::remove_file(&old);
    }

    fn index(&self) -> Option<usize> {
        let id = self.last_server.as_deref()?;
        self.servers.iter().position(|s| s.id == id)
    }

    /// The server in use.
    pub fn server(&self) -> Option<&SavedServer> {
        self.index().map(|i| &self.servers[i])
    }

    fn server_mut(&mut self) -> Option<&mut SavedServer> {
        self.index().map(|i| &mut self.servers[i])
    }

    /// Who is watching: the server's last user, if still signed in.
    pub fn user(&self) -> Option<&User> {
        let s = self.server()?;
        let id = s.last_user.as_deref()?;
        s.users.iter().find(|u| u.id == id && !u.token.is_empty())
    }

    /// Set `s` up, or update it if known (by id, else by address), and use it.
    pub fn add_server(&mut self, s: Server) {
        let by_id = (!s.id.is_empty()).then(|| self.servers.iter().position(|k| k.id == s.id)).flatten();
        let by_url = self.servers.iter().position(|k| k.url == s.url);
        let i = match by_id.or(by_url) {
            Some(i) => i,
            None => {
                let id = if s.id.is_empty() { s.url.clone() } else { s.id.clone() };
                self.servers.push(SavedServer { id, url: s.url.clone(), name: s.name.clone(), label: None, users: vec![], last_user: None });
                self.servers.len() - 1
            }
        };
        let k = &mut self.servers[i];
        if !s.id.is_empty() && k.id != s.id {
            k.id = s.id;
        }
        // Tokens are not sent to an address the viewer has not signed in to:
        // an id answering from elsewhere keeps its users, who sign in again.
        if k.url != s.url {
            k.users.iter_mut().for_each(|u| u.token.clear());
        }
        k.url = s.url;
        k.name = s.name;
        let id = k.id.clone();
        // Another entry at this address is the same server, saved before
        // its id was known: one entry is kept, the id's.
        if let Some(j) = by_url.filter(|&j| j != i) {
            let dup = self.servers.remove(j);
            self.merge(if j < i { i - 1 } else { i }, dup);
        }
        self.last_server = Some(id);
    }

    /// A server found on the network answered as `s`. Its reply is
    /// untrusted: an id saved at another address is that saved server, used
    /// at its own address and left as it is (its id comes back). Anything
    /// else is set up as [`Self::add_server`] does.
    pub fn add_found(&mut self, s: Server) -> Option<String> {
        let saved = self.servers.iter().find(|k| !s.id.is_empty() && k.id == s.id && k.url != s.url);
        if let Some(id) = saved.map(|k| k.id.clone()) {
            self.use_server(&id);
            return Some(id);
        }
        self.add_server(s);
        None
    }

    /// The server saved as `old` (0.4.x kept its address for its id) has
    /// the id `id`: kept, where it is and with its sign-ins. Not when
    /// another entry has it already. Whether it changed.
    pub fn identify(&mut self, old: &str, id: &str) -> bool {
        if id.is_empty() || id == old || self.servers.iter().any(|k| k.id == id) {
            return false;
        }
        let Some(k) = self.servers.iter_mut().find(|k| k.id == old) else { return false };
        k.id = id.to_string();
        if self.last_server.as_deref() == Some(old) {
            self.last_server = Some(id.to_string());
        }
        true
    }

    /// The pictures of the users of the server in use, as `public` has
    /// them (0.4.x didn't keep them). Whether one changed.
    pub fn pictures(&mut self, public: &[PublicUser]) -> bool {
        let Some(s) = self.server_mut() else { return false };
        let mut changed = false;
        for u in &mut s.users {
            if let Some(p) = public.iter().find(|p| !p.id.is_empty() && p.id == u.id) {
                if u.image_tag != p.primary_image_tag {
                    u.image_tag = p.primary_image_tag.clone();
                    changed = true;
                }
            }
        }
        changed
    }

    /// The picture of `user_id`, on the server in use, is now `tag`'s.
    /// Whether it changed.
    pub fn set_picture(&mut self, user_id: &str, tag: Option<String>) -> bool {
        match self.server_mut().and_then(|s| s.users.iter_mut().find(|u| u.id == user_id)) {
            Some(u) if u.image_tag != tag => {
                u.image_tag = tag;
                true
            }
            _ => false,
        }
    }

    /// `dup`, saved at the address server `i` now has, folds into it. Its
    /// users were signed in at that address: they keep their tokens.
    fn merge(&mut self, i: usize, dup: SavedServer) {
        let k = &mut self.servers[i];
        for u in dup.users {
            match k.users.iter_mut().find(|x| x.id == u.id) {
                Some(x) if x.token.is_empty() => *x = u,
                Some(_) => {}
                None => k.users.push(u),
            }
        }
        let signed_in = |k: &SavedServer| k.last_user.as_ref().is_some_and(|id| k.users.iter().any(|u| &u.id == id && !u.token.is_empty()));
        if !signed_in(k) && dup.last_user.is_some() {
            k.last_user = dup.last_user;
        }
        k.label = k.label.take().or(dup.label);
    }

    /// Use the server `id`, as it was left.
    pub fn use_server(&mut self, id: &str) {
        if self.servers.iter().any(|s| s.id == id) {
            self.last_server = Some(id.into());
        }
    }

    /// `u` is signed in on the server in use, and is who is watching.
    pub fn signed_in(&mut self, u: User) {
        let Some(s) = self.server_mut() else { return };
        s.last_user = Some(u.id.clone());
        match s.users.iter_mut().find(|k| k.id == u.id) {
            Some(k) => *k = u,
            None => s.users.push(u),
        }
    }

    /// Who is watching, among those of the server in use.
    pub fn use_user(&mut self, id: &str) {
        if let Some(s) = self.server_mut().filter(|s| s.users.iter().any(|u| u.id == id)) {
            s.last_user = Some(id.into());
        }
    }

    /// Forget who is watching, and their sign-in.
    pub fn sign_out(&mut self) -> Option<User> {
        let s = self.server_mut()?;
        let id = s.last_user.take()?;
        let i = s.users.iter().position(|u| u.id == id)?;
        Some(s.users.remove(i))
    }

    /// Forget the server in use; the first of the others is next. Those who
    /// were signed in there come back, to be signed out.
    pub fn remove_server(&mut self) -> Vec<User> {
        let Some(i) = self.index() else { return vec![] };
        let gone = self.servers.remove(i);
        self.last_server = self.servers.first().map(|s| s.id.clone());
        gone.users
    }

    /// Call the server in use `label`; empty goes back to its own name.
    pub fn rename(&mut self, label: &str) {
        let label = label.trim();
        if let Some(s) = self.server_mut() {
            s.label = (!label.is_empty()).then(|| label.to_string());
        }
    }

    /// The server turned `user_id`'s token down: they must sign in again.
    pub fn expire(&mut self, user_id: &str) {
        if let Some(u) = self.server_mut().and_then(|s| s.users.iter_mut().find(|u| u.id == user_id)) {
            u.token.clear();
        }
    }

    /// Who is watching is asked: asked to, and several are signed in on
    /// the server in use.
    pub fn ask_who(&self) -> bool {
        self.ask_user && self.server().is_some_and(|s| s.users.iter().filter(|u| !u.token.is_empty()).count() >= 2)
    }

    /// What to show at launch.
    pub fn launch(&self) -> Launch {
        if self.server().is_none() || (self.ask_server && self.servers.len() > 1) {
            return Launch::PickServer;
        }
        match self.user() {
            None => Launch::PickUser,
            Some(_) if self.ask_who() => Launch::PickUser,
            Some(_) => Launch::Ready,
        }
    }

    /// Save it in `store`, which must be [`private_store`]'s.
    pub fn save(&self, store: &LocalStorage) -> std::io::Result<()> {
        let private = std::fs::metadata(store.dir()).map(|m| m.permissions().mode() & 0o077 == 0)?;
        if !private {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "the session's folder isn't private"));
        }
        store.set_json(KEY, self)
    }
}

/// The server answered 401 to `user_id`: they stay listed, to sign in
/// again, and what to show next.
pub fn on_refused(session: &mut Session, user_id: &str) -> Launch {
    session.expire(user_id);
    session.launch()
}

/// 32 random hexadecimal digits.
pub fn device_id() -> String {
    let mut b = [0u8; 16];
    if let Err(e) = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)) {
        log::warn!("jellyfin: /dev/urandom: {e}");
    }
    b.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srv(id: &str, url: &str) -> Server {
        Server { id: id.into(), url: url.into(), name: url.to_uppercase() }
    }
    fn user(id: &str, name: &str) -> User {
        User { id: id.into(), name: name.into(), token: "t".into(), image_tag: None }
    }
    fn empty() -> Session {
        Session { device_id: "d".into(), ..Session::empty() }
    }
    fn parsed(j: &str) -> Session {
        parse(serde_json::from_str(j).unwrap()).unwrap()
    }

    #[test]
    fn migrates_a_session_with_others() {
        let s = parsed(
            r#"{"device_id":"d","server":{"url":"a","name":"A"},"user":{"id":"u1","name":"ana","token":"t"},"others":[{"server":{"url":"b","name":"B"},"user":null}]}"#,
        );
        assert_eq!(s.servers.len(), 2);
        assert_eq!(s.server().unwrap().url, "a");
        assert_eq!(s.user().unwrap().name, "ana");
        assert!(s.servers[1].users.is_empty());
        assert!(!s.ask_server && !s.ask_user);
    }

    #[test]
    fn adding_a_known_server_merges() {
        let mut s = empty();
        s.add_server(srv("", "a"));
        s.add_server(srv("X", "a"));
        assert_eq!((s.servers.len(), s.servers[0].id.as_str()), (1, "X"));
        assert_eq!(s.last_server.as_deref(), Some("X"));
        s.add_server(srv("X", "c"));
        assert_eq!((s.servers.len(), s.servers[0].url.as_str()), (1, "c"));
        s.add_server(srv("", "c"));
        assert_eq!((s.servers.len(), s.servers[0].id.as_str()), (1, "X"));
    }

    #[test]
    fn a_known_id_at_a_new_address_must_sign_in_again() {
        let mut s = empty();
        s.add_server(srv("X", "a"));
        s.signed_in(user("u1", "ana"));
        s.add_server(srv("X", "c"));
        assert_eq!((s.servers.len(), s.servers[0].url.as_str()), (1, "c"));
        assert_eq!(s.servers[0].users.len(), 1);
        assert!(s.user().is_none());
        // The same address keeps its sign-in.
        let mut s = empty();
        s.add_server(srv("X", "a"));
        s.signed_in(user("u1", "ana"));
        s.add_server(srv("X", "a"));
        assert!(s.user().is_some());
    }

    #[test]
    fn several_users_and_the_last_one_wins() {
        let mut s = empty();
        s.add_server(srv("X", "a"));
        s.signed_in(user("u1", "ana"));
        s.signed_in(user("u2", "leo"));
        assert_eq!(s.user().unwrap().name, "leo");
        s.use_user("u1");
        assert_eq!(s.user().unwrap().name, "ana");
        let dir = std::env::temp_dir().join(format!("matte-jellyfin-last-{}", std::process::id()));
        let store = private_store(&LocalStorage::new(dir.join("local-storage")));
        s.save(&store).unwrap();
        assert_eq!(Session::load(&store).user().unwrap().name, "ana");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn removing_the_one_in_use_falls_back() {
        let mut s = empty();
        s.add_server(srv("B", "b"));
        s.add_server(srv("A", "a"));
        s.signed_in(user("u1", "ana"));
        let gone = s.remove_server();
        assert_eq!(gone.len(), 1);
        assert_eq!(s.server().unwrap().id, "B");
        s.signed_in(user("u2", "leo"));
        assert_eq!(s.sign_out().unwrap().name, "leo");
        assert!(s.user().is_none());
        assert_eq!(s.launch(), Launch::PickUser);
    }

    #[test]
    fn launch_asks_only_when_there_is_a_choice() {
        let mut s = empty();
        assert_eq!(s.launch(), Launch::PickServer);
        s.add_server(srv("A", "a"));
        assert_eq!(s.launch(), Launch::PickUser);
        s.signed_in(user("u1", "ana"));
        assert_eq!(s.launch(), Launch::Ready);
        s.ask_user = true;
        assert_eq!(s.launch(), Launch::Ready, "one user: nothing to ask");
        s.signed_in(user("u2", "leo"));
        assert_eq!(s.launch(), Launch::PickUser);
        s.ask_user = false;
        assert_eq!(s.launch(), Launch::Ready);
        s.ask_server = true;
        assert_eq!(s.launch(), Launch::Ready, "one server: nothing to ask");
        s.add_server(srv("B", "b"));
        assert_eq!(s.launch(), Launch::PickServer);
    }

    #[test]
    fn who_is_asked_with_both_switches_on() {
        let mut s = empty();
        s.add_server(srv("A", "a"));
        s.signed_in(user("u1", "ana"));
        s.add_server(srv("B", "b"));
        (s.ask_server, s.ask_user) = (true, true);
        assert!(!s.ask_who(), "one user on B");
        s.signed_in(user("u2", "leo"));
        s.signed_in(user("u3", "max"));
        assert_eq!(s.launch(), Launch::PickServer, "the server first");
        assert!(s.ask_who(), "then who, once B is chosen");
        s.expire("u2");
        assert!(!s.ask_who(), "one still signed in");
        s.ask_user = false;
        s.signed_in(user("u2", "leo"));
        assert!(!s.ask_who());
    }

    #[test]
    fn a_found_server_never_moves_a_saved_one() {
        let mut s = empty();
        s.add_server(srv("X", "a"));
        s.signed_in(user("u1", "ana"));
        s.add_server(srv("Y", "b"));
        // A host on the network claims X's id.
        assert_eq!(s.add_found(srv("X", "rogue")).as_deref(), Some("X"));
        assert_eq!(s.servers.len(), 2);
        assert_eq!(s.servers[0].url, "a", "X stays where it was saved");
        assert_eq!(s.server().unwrap().id, "X", "and is opened there");
        assert_eq!(s.user().map(|u| u.token.as_str()), Some("t"), "still signed in");
        // A new one, or one at its saved address, is set up as typed.
        assert_eq!(s.add_found(srv("Z", "c")), None);
        assert_eq!((s.servers.len(), s.server().unwrap().id.as_str()), (3, "Z"));
        assert_eq!(s.add_found(srv("X", "a")), None);
        assert_eq!(s.server().unwrap().url, "a");
        // Only a typed address moves it.
        s.add_server(srv("X", "d"));
        assert_eq!(s.server().unwrap().url, "d");
    }

    #[test]
    fn an_old_server_gets_its_id_where_it_is() {
        let mut s = parsed(
            r#"{"device_id":"d","server":{"url":"a","name":"A"},"user":{"id":"u1","name":"ana","token":"t"},"others":[{"server":{"id":"Y","url":"b","name":"B"},"user":null}]}"#,
        );
        assert!(s.server().unwrap().unidentified());
        assert!(!s.servers[1].unidentified());
        assert!(!s.identify("a", "Y"), "Y is saved already");
        assert!(s.identify("a", "X"));
        let k = s.server().unwrap();
        assert_eq!((k.id.as_str(), k.url.as_str()), ("X", "a"));
        assert!(!k.unidentified());
        assert_eq!(s.user().map(|u| u.token.as_str()), Some("t"));
        assert!(!s.identify("a", "Z"), "nothing saved as \"a\" any more");
    }

    #[test]
    fn old_users_get_their_pictures() {
        let mut s = parsed(r#"{"device_id":"d","server":{"url":"a","name":"A"},"user":{"id":"u1","name":"ana","token":"t"}}"#);
        assert_eq!(s.user().unwrap().image_tag, None);
        let public = |tag: Option<&str>| PublicUser { id: "u1".into(), name: "ana".into(), has_password: true, primary_image_tag: tag.map(Into::into) };
        assert!(s.pictures(&[public(Some("p"))]));
        assert_eq!(s.user().unwrap().image_tag.as_deref(), Some("p"));
        assert!(!s.pictures(&[public(Some("p"))]), "nothing new");
        assert!(!s.pictures(&[PublicUser { id: "u2".into(), ..public(None) }]), "someone else");
    }

    #[test]
    fn a_new_picture_is_kept() {
        let mut s = empty();
        s.add_server(srv("a", "http://a"));
        s.signed_in(user("u1", "ana"));
        assert!(s.set_picture("u1", Some("t2".into())));
        assert_eq!(s.user().unwrap().image_tag.as_deref(), Some("t2"));
        assert!(!s.set_picture("u1", Some("t2".into())), "the same");
        assert!(s.set_picture("u1", None), "removed");
        assert_eq!(s.user().unwrap().image_tag, None);
        assert!(!s.set_picture("u9", Some("t".into())), "nobody of that id");
    }

    #[test]
    fn rename_and_reset() {
        let mut s = empty();
        s.add_server(srv("A", "a"));
        s.rename(" Den ");
        assert_eq!(s.server().unwrap().title(), "Den");
        s.rename("");
        assert_eq!(s.server().unwrap().title(), "A");
    }

    #[test]
    fn an_expired_user_must_sign_in_again() {
        let mut s = empty();
        s.add_server(srv("A", "a"));
        s.signed_in(user("u1", "ana"));
        s.expire("u1");
        assert!(s.user().is_none());
        assert_eq!(s.server().unwrap().users.len(), 1);
    }

    #[test]
    fn one_entry_per_server_id() {
        // Saved by 0.4.x at "b" (its id unknown), then signed in at "a".
        let mut s = empty();
        s.add_server(srv("", "b"));
        s.signed_in(user("u2", "leo"));
        s.add_server(srv("X", "a"));
        s.signed_in(user("u1", "ana"));
        // X answers at "b": the same server as the old entry there.
        s.add_server(srv("X", "b"));
        assert_eq!(s.servers.len(), 1, "{:?}", s.servers);
        let k = &s.servers[0];
        assert_eq!((k.id.as_str(), k.url.as_str()), ("X", "b"));
        let token = |id: &str| k.users.iter().find(|u| u.id == id).map(|u| u.token.clone());
        assert_eq!(token("u1").as_deref(), Some(""), "signed in at \"a\": not sent to \"b\"");
        assert_eq!(token("u2").as_deref(), Some("t"), "signed in at \"b\" already");
        assert_eq!(s.user().map(|u| u.name.as_str()), Some("leo"));
    }

    #[test]
    fn a_refused_token_asks_to_sign_in_again() {
        let mut s = empty();
        s.add_server(srv("A", "a"));
        s.signed_in(user("u1", "ana"));
        s.signed_in(user("u2", "leo"));
        assert_eq!(on_refused(&mut s, "u2"), Launch::PickUser);
        assert!(s.user().is_none());
        let cards = crate::pick::user_cards(s.server().unwrap(), &[]);
        let leo = cards.iter().find(|c| c.label == "leo").unwrap();
        assert_eq!(leo.badge, "Sign in again");
        assert_eq!(cards.iter().find(|c| c.label == "ana").unwrap().badge, "");
    }

    #[test]
    fn saved_privately_and_read_back() {
        let dir = std::env::temp_dir().join(format!("matte-jellyfin-session-{}", std::process::id()));
        let store = private_store(&LocalStorage::new(dir.join("local-storage")));
        let mut s = Session::load(&store);
        assert_eq!((s.device_id.len(), s.servers.len()), (32, 0));
        s.add_server(srv("X", "http://nas:8096"));
        s.signed_in(user("ab", "Ana"));
        s.save(&store).unwrap();
        assert_eq!(std::fs::metadata(store.dir()).unwrap().permissions().mode() & 0o777, 0o700);
        let open = LocalStorage::new(dir.join("open"));
        std::fs::create_dir_all(open.dir()).unwrap();
        std::fs::set_permissions(open.dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(s.save(&open).is_err(), "never in a folder others can read");
        assert!(Session::load(&store) == s);
        store.set(KEY, "{").unwrap();
        assert_eq!(Session::load(&store).user(), None, "a damaged one: signed out");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_from_before_local_storage_is_kept() {
        let dir = std::env::temp_dir().join(format!("matte-jellyfin-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = private_store(&LocalStorage::new(dir.join("local-storage")));
        std::fs::write(dir.join(OLD_FILE), r#"{"device_id":"d","server":{"url":"a","name":"a"},"user":{"id":"ab","name":"ana","token":"t"}}"#).unwrap();
        Session::migrate(&dir, &store);
        let s = Session::load(&store);
        assert_eq!((s.device_id.as_str(), s.user().map(|u| u.name.clone())), ("d", Some("ana".into())));
        assert!(!dir.join(OLD_FILE).exists(), "moved, not copied");
        // Nothing to move: nothing changes.
        Session::migrate(&dir, &store);
        assert_eq!(Session::load(&store).device_id, "d");
        let _ = std::fs::remove_dir_all(dir);
    }
}
