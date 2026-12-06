//! The server's libraries as last heard, in the app's data folder: the
//! sections show at once when the app starts, before the server answers.

use crate::api::View;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize)]
struct Saved {
    /// Whose they are: the server's address and the user's id.
    key: String,
    views: Vec<View>,
}

/// The libraries saved for `key`, if any.
pub fn load(path: &Path, key: &str) -> Option<Vec<View>> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (saved.key == key).then_some(saved.views)
}

/// Keep `views` for `key`; best effort.
pub fn save(path: &Path, key: &str, views: &[View]) {
    let saved = Saved { key: key.into(), views: views.to_vec() };
    let Ok(b) = serde_json::to_vec(&saved) else { return };
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, path)) {
        log::warn!("jellyfin: {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ViewKind;

    #[test]
    fn the_libraries_are_kept_for_one_server_and_user() {
        let dir = std::env::temp_dir().join(format!("jf-views-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("libraries.json");
        let v = vec![View { id: "a1".into(), name: "Films".into(), kind: ViewKind::Films }];
        save(&path, "http://nas u1", &v);
        assert_eq!(load(&path, "http://nas u1"), Some(v));
        assert_eq!(load(&path, "http://nas u2"), None, "another user's");
        let _ = std::fs::remove_dir_all(dir);
    }
}
