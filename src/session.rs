//! The session in the app's LocalStorage (docs/apps/storage.md in Matte):
//! kept until the app is removed, written whole or not at all. It holds
//! the access token, so it has a store of its own in a folder only the app
//! can open ([`private_store`]): the file is never readable by others, not
//! even while it is written. The rest of LocalStorage stays readable, as
//! Home reads the Next up stills in it.

use crate::api::{Account, Server, Session};
use matte_storage::LocalStorage;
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

impl Session {
    /// The saved one, or a new one (none yet, or a damaged one).
    pub fn load(store: &LocalStorage) -> Self {
        match store.get_json(KEY) {
            Ok(Some(s)) => return s,
            Ok(None) => {}
            Err(e) => log::warn!("jellyfin: the saved session: {e}; sign in again"),
        }
        Self { device_id: device_id(), server: None, user: None, others: vec![] }
    }

    /// Move a session saved by a version before LocalStorage
    /// (`<data>/jellyfin.json`) into `store`, so updating doesn't sign
    /// the viewer out. One already in `store` wins.
    pub fn migrate(data_dir: &Path, store: &LocalStorage) {
        let old = data_dir.join(OLD_FILE);
        let Ok(b) = std::fs::read(&old) else { return };
        if !store.contains(KEY) {
            match serde_json::from_slice::<Session>(&b) {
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

    /// Use `server`, the one in use kept aside with its sign-in. A server
    /// already known comes back with its own.
    pub fn use_server(&mut self, server: Server) {
        if self.server.as_ref().is_some_and(|s| s.url == server.url) {
            self.server = Some(server);
            return;
        }
        let user = match self.others.iter().position(|a| a.server.url == server.url) {
            Some(i) => self.others.remove(i).user,
            None => None,
        };
        let user = std::mem::replace(&mut self.user, user);
        if let Some(server) = self.server.replace(server) {
            self.others.insert(0, Account { server, user });
        }
    }

    /// Forget the server in use; the one used before it, if any, is next.
    pub fn remove_server(&mut self) {
        (self.server, self.user) = match self.others.is_empty() {
            true => (None, None),
            false => {
                let a = self.others.remove(0);
                (Some(a.server), a.user)
            }
        };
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
    use crate::api::User;

    #[test]
    fn servers_keep_their_sign_in() {
        let server = |u: &str| Server { id: String::new(), url: u.into(), name: u.into() };
        let user = |n: &str| Some(User { id: "ab".into(), name: n.into(), token: "t".into(), image_tag: None });
        // A file from before there were several.
        let mut s: Session = serde_json::from_str(r#"{"device_id":"d","server":{"url":"a","name":"a"},"user":{"id":"ab","name":"ana","token":"t"}}"#).unwrap();
        s.use_server(server("b"));
        assert_eq!((s.user.clone(), s.others.len()), (None, 1));
        s.user = user("bob");
        s.use_server(server("a"));
        assert_eq!((s.user.clone(), s.others.len()), (user("ana").map(|u| User { id: "ab".into(), ..u }), 1));
        s.use_server(server("a"));
        assert_eq!(s.others.len(), 1, "the same one again");
        s.remove_server();
        assert_eq!((s.server.clone().unwrap().url.as_str(), s.user.clone().unwrap().name.as_str()), ("b", "bob"));
        s.remove_server();
        assert!(s.server.is_none() && s.user.is_none());
    }

    #[test]
    fn saved_privately_and_read_back() {
        let dir = std::env::temp_dir().join(format!("matte-jellyfin-session-{}", std::process::id()));
        let store = private_store(&LocalStorage::new(dir.join("local-storage")));
        let mut s = Session::load(&store);
        assert_eq!((s.device_id.len(), &s.server), (32, &None));
        s.server = Some(Server { id: String::new(), url: "http://nas:8096".into(), name: "Den".into() });
        s.user = Some(User { id: "ab".into(), name: "Ana".into(), token: "t".into(), image_tag: None });
        s.save(&store).unwrap();
        assert_eq!(std::fs::metadata(store.dir()).unwrap().permissions().mode() & 0o777, 0o700);
        let open = LocalStorage::new(dir.join("open"));
        std::fs::create_dir_all(open.dir()).unwrap();
        std::fs::set_permissions(open.dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(s.save(&open).is_err(), "never in a folder others can read");
        assert!(Session::load(&store) == s);
        store.set(KEY, "{").unwrap();
        assert_eq!(Session::load(&store).user, None, "a damaged one: signed out");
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
        assert_eq!((s.device_id.as_str(), s.user.map(|u| u.name)), ("d", Some("ana".into())));
        assert!(!dir.join(OLD_FILE).exists(), "moved, not copied");
        // Nothing to move: nothing changes.
        Session::migrate(&dir, &store);
        assert_eq!(Session::load(&store).device_id, "d");
        let _ = std::fs::remove_dir_all(dir);
    }
}
