//! How a library's grid is sorted, kept per library in the app's data
//! folder.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum By {
    #[default]
    Name,
    DateAdded,
    Released,
    Rating,
    Runtime,
    Random,
}

impl By {
    pub const ALL: [By; 6] = [By::Name, By::DateAdded, By::Released, By::Rating, By::Runtime, By::Random];

    pub fn label(self) -> &'static str {
        match self {
            By::Name => "Name",
            By::DateAdded => "Date added",
            By::Released => "Release date",
            By::Rating => "Rating",
            By::Runtime => "Runtime",
            By::Random => "Random",
        }
    }

    /// The order it starts in: what one usually wants first.
    fn descending_first(self) -> bool {
        matches!(self, By::DateAdded | By::Released | By::Rating)
    }

    /// Jellyfin's `sortBy` fields; ties are then broken by name.
    fn fields(self) -> &'static [&'static str] {
        match self {
            By::Name => &["SortName"],
            By::DateAdded => &["DateCreated"],
            By::Released => &["PremiereDate", "ProductionYear"],
            By::Rating => &["CommunityRating"],
            By::Runtime => &["Runtime"],
            By::Random => &["Random"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Sort {
    pub by: By,
    pub descending: bool,
}

impl Sort {
    /// Sorted by `by`, in the order it starts in.
    pub fn new(by: By) -> Self {
        Self { by, descending: by.descending_first() }
    }

    /// OK on a sort: another one starts in its own order, the same one
    /// turns around (Random shuffles again).
    pub fn chosen(self, by: By) -> Self {
        if by == self.by && by != By::Random {
            Self { descending: !self.descending, ..self }
        } else {
            Self::new(by)
        }
    }

    /// "A to Z", "Newest first"...
    pub fn order(self) -> &'static str {
        match (self.by, self.descending) {
            (By::Name, false) => "A to Z",
            (By::Name, true) => "Z to A",
            (By::DateAdded | By::Released, true) => "Newest first",
            (By::DateAdded | By::Released, false) => "Oldest first",
            (By::Rating, true) => "Best first",
            (By::Rating, false) => "Worst first",
            (By::Runtime, false) => "Shortest first",
            (By::Runtime, true) => "Longest first",
            (By::Random, _) => "Shuffled",
        }
    }

    /// The query's `sortBy` and `sortOrder`, one order per field: ties
    /// go A to Z whichever way the rest goes.
    pub fn query(self) -> String {
        let order = if self.descending { "Descending" } else { "Ascending" };
        let mut by: Vec<&str> = self.by.fields().to_vec();
        let mut orders = vec![order; by.len()];
        if !matches!(self.by, By::Name | By::Random) {
            by.push("SortName");
            orders.push("Ascending");
        }
        format!("sortBy={}&sortOrder={}", by.join(","), orders.join(","))
    }
}

/// Each library's sort, by its id.
pub fn load(path: &Path) -> HashMap<String, Sort> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Keep them; best effort.
pub fn save(path: &Path, sorts: &HashMap<String, Sort>) {
    let Ok(b) = serde_json::to_vec(sorts) else { return };
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, path)) {
        log::warn!("jellyfin: {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_a_sort_twice_turns_it_around() {
        let s = Sort::default();
        assert_eq!((s.by, s.order()), (By::Name, "A to Z"));
        let s = s.chosen(By::Name);
        assert_eq!(s.order(), "Z to A");
        let s = s.chosen(By::DateAdded);
        assert_eq!(s.order(), "Newest first", "a new sort starts in its own order");
        assert_eq!(s.query(), "sortBy=DateCreated,SortName&sortOrder=Descending,Ascending", "ties A to Z");
        assert_eq!(Sort::default().query(), "sortBy=SortName&sortOrder=Ascending");
        assert_eq!(s.chosen(By::DateAdded).order(), "Oldest first");
        let r = Sort::new(By::Random);
        assert_eq!(r.chosen(By::Random), r, "random shuffles again, it has no other way round");
    }

    #[test]
    fn sorts_are_kept_per_library() {
        let dir = std::env::temp_dir().join(format!("jf-sort-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sort.json");
        let mut m = HashMap::new();
        m.insert("lib1".to_string(), Sort::new(By::Rating));
        save(&path, &m);
        assert_eq!(load(&path), m);
        assert!(load(&dir.join("none.json")).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
