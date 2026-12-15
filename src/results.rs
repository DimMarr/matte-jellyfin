//! Search's results as rows, one per kind: films, shows, episodes, people,
//! collections.

use crate::api::{Item, Kind};

/// At most this many of each kind: a row is not a list to scroll through.
pub const PER_KIND: usize = 24;

/// A row of results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Films,
    Shows,
    Episodes,
    People,
    Collections,
}

/// The rows, top to bottom.
pub const ORDER: [Group; 5] = [Group::Films, Group::Shows, Group::Episodes, Group::People, Group::Collections];

impl Group {
    pub fn of(kind: Kind) -> Option<Group> {
        Some(match kind {
            Kind::Movie => Group::Films,
            Kind::Series => Group::Shows,
            Kind::Episode => Group::Episodes,
            Kind::Person => Group::People,
            Kind::BoxSet => Group::Collections,
            Kind::Season | Kind::Other => return None,
        })
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::Films => "Films",
            Group::Shows => "Shows",
            Group::Episodes => "Episodes",
            Group::People => "People",
            Group::Collections => "Collections",
        }
    }

    /// Its cards are 16:9 stills, not 2:3 posters.
    pub fn wide(self) -> bool {
        self == Group::Episodes
    }
}

/// `items` in the order of the rows (each kind in the order it came in),
/// at most `PER_KIND` of each, none twice; what is not a row is dropped.
pub fn arrange(items: Vec<Item>) -> Vec<Item> {
    let mut seen = std::collections::HashSet::new();
    let items: Vec<Item> = items.into_iter().filter(|i| seen.insert(i.id.clone())).collect();
    ORDER.iter().flat_map(|g| items.iter().filter(move |i| Group::of(i.kind) == Some(*g)).take(PER_KIND)).cloned().collect()
}

/// The rows of items `arrange` made: each kind that has results, with how
/// many. Row `r`'s cards are the items after those of the rows before it.
pub fn rows(items: &[Item]) -> Vec<(Group, usize)> {
    ORDER.iter().map(|g| (*g, items.iter().filter(|i| Group::of(i.kind) == Some(*g)).count())).filter(|(_, n)| *n > 0).collect()
}

/// Where card `col` of row `row` is among the arranged items.
pub fn flat(rows: &[(Group, usize)], row: usize, col: usize) -> Option<usize> {
    let (_, n) = rows.get(row)?;
    (col < *n).then(|| rows[..row].iter().map(|(_, n)| n).sum::<usize>() + col)
}

/// What an episode's card says under its name: "Severance · S2 · E3".
pub fn episode_line(e: &Item) -> String {
    let mut d = Vec::new();
    if !e.series_name.is_empty() {
        d.push(e.series_name.clone());
    }
    d.extend(e.parent_index_number.map(|s| format!("S{s}")));
    d.extend(e.index_number.map(|n| format!("E{n}")));
    d.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: &str) -> Item {
        serde_json::from_value(serde_json::json!({"Id": id, "Type": kind})).unwrap()
    }

    #[test]
    fn rows_come_in_order_and_only_with_results() {
        let found = arrange(vec![item("c", "BoxSet"), item("e", "Episode"), item("f", "Movie"), item("s", "Season"), item("g", "Movie"), item("p", "Person")]);
        let ids: Vec<&str> = found.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["f", "g", "e", "p", "c"]);
        let r = rows(&found);
        assert_eq!(r.iter().map(|(g, n)| (g.title(), *n)).collect::<Vec<_>>(), [("Films", 2), ("Episodes", 1), ("People", 1), ("Collections", 1)]);
        assert_eq!((flat(&r, 0, 1), flat(&r, 1, 0), flat(&r, 3, 0), flat(&r, 1, 1), flat(&r, 4, 0)), (Some(1), Some(2), Some(4), None, None));
    }

    #[test]
    fn a_kind_is_capped_and_a_title_is_not_twice() {
        let many: Vec<Item> = (0..40).map(|n| item(&format!("m{n}"), "Movie")).chain([item("m1", "Movie"), item("s1", "Series")]).collect();
        let found = arrange(many);
        assert_eq!(rows(&found).iter().map(|(_, n)| *n).collect::<Vec<_>>(), [PER_KIND, 1]);
    }

    #[test]
    fn an_episode_says_its_show_season_and_number() {
        let e: Item =
            serde_json::from_value(serde_json::json!({"Id": "a", "Type": "Episode", "SeriesName": "Severance", "ParentIndexNumber": 1, "IndexNumber": 2}))
                .unwrap();
        assert_eq!(episode_line(&e), "Severance · S1 · E2");
        assert_eq!(episode_line(&item("b", "Episode")), "");
    }
}
