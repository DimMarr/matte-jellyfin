//! The server's libraries as last heard, in the app's CacheStorage: the
//! sections show at once when the app starts, before the server answers.
//! If the system took them away, the app waits for the server as on its
//! first run.

use crate::api::View;
use matte_storage::CacheStorage;
use serde::{Deserialize, Serialize};

/// Where they were kept before CacheStorage, in the data folder: removed
/// at start.
pub const OLD_FILE: &str = "libraries.json";
/// Their key in the cache.
const KEY: &str = "libraries";

#[derive(Serialize, Deserialize)]
struct Saved {
    /// Whose they are: the server's address and the user's id.
    key: String,
    views: Vec<View>,
}

/// The libraries saved for `key`, if any.
pub fn load(cache: &CacheStorage, key: &str) -> Option<Vec<View>> {
    let saved: Saved = cache.get_json(KEY).ok()??;
    (saved.key == key).then_some(saved.views)
}

/// Keep `views` for `key`; best effort.
pub fn save(cache: &CacheStorage, key: &str, views: &[View]) {
    let saved = Saved { key: key.into(), views: views.to_vec() };
    if let Err(e) = cache.set_json(KEY, &saved) {
        log::warn!("jellyfin: can't cache the libraries: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ViewKind;

    #[test]
    fn the_libraries_are_kept_for_one_server_and_user() {
        let dir = std::env::temp_dir().join(format!("jf-views-{}", std::process::id()));
        let cache = CacheStorage::new(&dir);
        assert_eq!(load(&cache, "http://nas u1"), None, "none yet, or taken away");
        let v = vec![View { id: "a1".into(), name: "Films".into(), kind: ViewKind::Films }];
        save(&cache, "http://nas u1", &v);
        assert_eq!(load(&cache, "http://nas u1"), Some(v));
        assert_eq!(load(&cache, "http://nas u2"), None, "another user's");
        let _ = std::fs::remove_dir_all(dir);
    }
}
