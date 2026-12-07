//! How focus moves in Jellyfin: a pure state machine, so the remote's
//! behaviour is tested without a server or a window. What is on screen
//! follows from the server's data, so the caller says (`Counts`).

use tvos_app::{step, Action};

/// The sections after the server's libraries, in the left pane's order.
pub const SEARCH: &str = "Search";
pub const ACCOUNT: &str = "Account";

/// Posters per row in the library.
pub const COLUMNS: usize = 5;

/// What is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    /// A list: no server yet, or its users.
    #[default]
    Setup,
    /// The sections and the one open: posters, or rows for the account.
    Library,
    /// A film, a show's seasons or a season's episodes, over the library.
    Page,
    /// A list over any of these, closed with Back: the servers, the address
    /// of one to add, a question, a code to enter on another device.
    Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub place: Place,
    /// Rows or posters of what is open.
    pub items: usize,
    /// The posters have a letter rail (a library sorted by name): the
    /// focused poster's letter.
    pub rail: Option<usize>,
    /// The key is held.
    pub held: bool,
}

/// Rows a held key moves at a time: about a screen.
pub const HELD_ROWS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// OK on row or poster `i` of what is open.
    Open(usize),
    /// Another section has the focus: show it.
    Section(usize),
    /// OK on the search bar: type what to look for.
    Search,
    /// OK on a library's sort bar: choose how it is sorted.
    Sort,
    /// OK on the rail: the first title of this letter.
    Jump(usize),
    /// Back on a page or the code: close it.
    Parent,
}

/// What an action did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Focus moved: draw it again.
    Moved,
    /// Back at the start: the viewer leaves the app.
    Exit,
    /// Something only the app's data can answer.
    Do(Effect),
}

/// Focus in Jellyfin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nav {
    /// The server's libraries, then Search and Account.
    pub sections: usize,
    pub section: usize,
    /// Focus is in the section's content (else on the sections).
    pub in_content: bool,
    /// There, on the bar above the posters: Search's, or a library's
    /// sort.
    pub on_bar: bool,
    /// On the letter rail at the posters' right.
    pub on_rail: bool,
    /// The rail's letter focused there.
    pub letter: usize,
    /// Poster or row focused in the section.
    pub item: usize,
    /// Row focused in the setup list or on the page.
    pub row: usize,
    /// Rows to come back to, one per page below.
    rows: Vec<usize>,
}

/// On the first library: searching is a choice, not where one starts.
impl Default for Nav {
    fn default() -> Self {
        Self { sections: 2, section: 0, in_content: false, on_bar: false, on_rail: false, letter: 0, item: 0, row: 0, rows: Vec::new() }
    }
}

impl Nav {
    /// With `libraries` before Search and Account.
    pub fn with(libraries: usize) -> Self {
        Self { sections: libraries + 2, ..Self::default() }
    }

    pub fn search(&self) -> usize {
        self.sections - 2
    }

    pub fn account(&self) -> usize {
        self.sections - 1
    }

    pub fn on_search(&self) -> bool {
        self.section == self.search()
    }

    /// A page opens over what is on screen, focus on its first row.
    pub fn push(&mut self) {
        self.rows.push(self.row);
        self.row = 0;
    }

    /// A page closed without Back: the row it was opened from.
    pub fn pop(&mut self) {
        self.row = self.rows.pop().unwrap_or(0);
    }

    /// Back at the sections (signed in, or out).
    pub fn reset(&mut self) {
        *self = Self::with(self.sections - 2);
    }

    fn columns(&self) -> usize {
        if self.section == self.account() {
            1
        } else {
            COLUMNS
        }
    }

    fn library(&mut self, action: Action, c: &Counts) -> Vec<Step> {
        let n = c.items;
        let moved = vec![Step::Moved];
        if !self.in_content {
            return match action {
                Action::Up | Action::Down => {
                    let d = if action == Action::Up { -1 } else { 1 };
                    match step(self.section, self.sections, d) {
                        Some(s) => {
                            self.section = s;
                            self.item = 0;
                            vec![Step::Do(Effect::Section(s))]
                        }
                        None => vec![],
                    }
                }
                Action::Right | Action::Ok if self.on_search() => {
                    (self.in_content, self.on_bar) = (true, true);
                    // OK goes straight to typing.
                    if action == Action::Ok {
                        vec![Step::Do(Effect::Search)]
                    } else {
                        moved
                    }
                }
                Action::Right | Action::Ok if n > 0 => {
                    self.in_content = true;
                    moved
                }
                Action::Back => vec![Step::Exit],
                _ => vec![],
            };
        }
        if self.on_bar {
            return match action {
                Action::Ok if self.on_search() => vec![Step::Do(Effect::Search)],
                Action::Ok => vec![Step::Do(Effect::Sort)],
                Action::Back | Action::Left => {
                    (self.in_content, self.on_bar) = (false, false);
                    moved
                }
                Action::Down if n > 0 => {
                    (self.on_bar, self.item) = (false, 0);
                    moved
                }
                _ => vec![],
            };
        }
        if self.on_rail {
            return match action {
                Action::Up | Action::Down => {
                    let d = if action == Action::Up { -1 } else { 1 };
                    match step(self.letter, crate::sort::LETTERS, d) {
                        Some(l) => {
                            self.letter = l;
                            moved
                        }
                        None => vec![],
                    }
                }
                Action::Ok => vec![Step::Do(Effect::Jump(self.letter))],
                Action::Left | Action::Back => {
                    self.on_rail = false;
                    moved
                }
                _ => vec![],
            };
        }
        let (i, columns) = (self.item, self.columns());
        // The row's last poster: the rail is next.
        if let (Action::Right, Some(l)) = (action, c.rail) {
            if i % columns + 1 == columns || i + 1 >= n {
                (self.on_rail, self.letter) = (true, l);
                return moved;
            }
        }
        // Held: a screen at a time, in the same column where it can.
        let rows = if c.held { HELD_ROWS } else { 1 };
        if action == Action::Down && rows > 1 && i + columns < n {
            self.item = (i + rows * columns).min(n - 1);
            if self.item / columns == (n - 1) / columns && self.item % columns != i % columns {
                self.item = ((n - 1) / columns * columns + i % columns).min(n - 1);
            }
            return moved;
        }
        if action == Action::Up && rows > 1 && i >= rows * columns {
            self.item = i - rows * columns;
            return moved;
        }
        if action == Action::Up && self.section != self.account() && i < columns {
            self.on_bar = true;
            return moved;
        }
        let next = match action {
            Action::Back => {
                self.in_content = false;
                return moved;
            }
            Action::Left if i.is_multiple_of(columns) => {
                self.in_content = false;
                return moved;
            }
            Action::Ok if i < n => return vec![Step::Do(Effect::Open(i))],
            Action::Left => Some(i - 1),
            Action::Right if i % columns + 1 < columns && i + 1 < n => Some(i + 1),
            Action::Up => i.checked_sub(columns),
            Action::Down if i + columns < n => Some(i + columns),
            // Partial last row: land on its last poster.
            Action::Down if (i / columns + 1) * columns < n => Some(n - 1),
            _ => None,
        };
        match next {
            Some(i) => {
                self.item = i;
                moved
            }
            None => vec![],
        }
    }

    /// On the sections, the one last open.
    pub fn launch(&mut self) {
        self.in_content = false;
        self.on_bar = false;
        self.on_rail = false;
        self.row = 0;
        self.rows.clear();
    }

    /// One remote action.
    pub fn handle(&mut self, action: Action, c: &Counts) -> Vec<Step> {
        if c.place == Place::Library {
            return self.library(action, c);
        }
        match action {
            Action::Up | Action::Down => {
                let d = if action == Action::Up { -1 } else { 1 };
                match step(self.row, c.items, d) {
                    Some(i) => {
                        self.row = i;
                        vec![Step::Moved]
                    }
                    None => vec![],
                }
            }
            Action::Ok if self.row < c.items => vec![Step::Do(Effect::Open(self.row))],
            Action::Back if c.place == Place::Setup => vec![Step::Exit],
            Action::Back | Action::Left if matches!(c.place, Place::Page | Place::Over) => {
                self.row = self.rows.pop().unwrap_or(0);
                vec![Step::Do(Effect::Parent)]
            }
            _ => vec![],
        }
    }

    /// Keep focus valid after the lists change size.
    pub fn clamp(&mut self, c: &Counts) {
        self.sections = self.sections.max(2);
        self.section = self.section.min(self.sections - 1);
        match c.place {
            Place::Library => {
                self.item = self.item.min(c.items.saturating_sub(1));
                if self.section == self.account() {
                    self.on_bar = false;
                } else if c.items == 0 && self.on_search() {
                    // Nothing found: the bar keeps the focus.
                    self.on_bar = self.in_content;
                }
                self.in_content &= c.items > 0 || self.on_bar;
                self.on_rail &= self.in_content && !self.on_bar && c.rail.is_some();
            }
            // A page still loading has no rows: the focus to come back to
            // must survive that, so it is only kept within a filled list.
            _ if c.items > 0 => self.row = self.row.min(c.items - 1),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(place: Place, items: usize) -> Counts {
        Counts { place, items, ..Default::default() }
    }

    #[test]
    fn setup_is_a_list_and_back_leaves() {
        let c = at(Place::Setup, 2);
        let mut j = Nav::with(2);
        j.launch();
        j.handle(Action::Down, &c);
        assert!(j.handle(Action::Down, &c).is_empty(), "no wrap");
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(1))]);
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Exit]);
    }

    #[test]
    fn back_from_the_code_returns_to_the_setup_row() {
        let mut j = Nav { row: 1, ..Nav::with(2) };
        j.push();
        assert_eq!(j.handle(Action::Back, &at(Place::Over, 1)), vec![Step::Do(Effect::Parent)]);
        assert_eq!(j.row, 1);
    }

    #[test]
    fn library_grid() {
        let c = at(Place::Library, 12); // rows of 5, 5, 2
        let mut j = Nav::with(2);
        assert_eq!(j.handle(Action::Down, &c), vec![Step::Do(Effect::Section(1))]);
        j.handle(Action::Right, &c);
        assert!(j.in_content);
        for _ in 0..9 {
            j.handle(Action::Right, &c);
        }
        assert_eq!(j.item, 4, "stops at the row's end");
        j.handle(Action::Down, &c);
        j.handle(Action::Down, &c);
        assert_eq!(j.item, 11, "the partial row's last poster");
        assert!(j.handle(Action::Down, &c).is_empty());
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(11))]);
        j.handle(Action::Left, &c);
        assert_eq!(j.item, 10);
        j.handle(Action::Left, &c);
        assert!(!j.in_content, "left of the first column: the sections");
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Exit]);
    }

    #[test]
    fn the_search_bar_is_above_the_results() {
        let (none, some) = (at(Place::Library, 0), at(Place::Library, 7));
        let mut j = Nav { section: 1, ..Nav::with(2) };
        assert_eq!(j.handle(Action::Down, &none), vec![Step::Do(Effect::Section(2))], "Search is after the libraries");
        assert_eq!(j.handle(Action::Ok, &none), vec![Step::Do(Effect::Search)]);
        j.clamp(&none);
        assert!(j.in_content && j.on_bar, "nothing found yet: still on the bar");
        assert!(j.handle(Action::Down, &none).is_empty());
        j.handle(Action::Down, &some);
        assert!(!j.on_bar);
        j.handle(Action::Down, &some);
        assert_eq!(j.item, 5);
        j.handle(Action::Up, &some);
        j.handle(Action::Up, &some);
        assert!(j.on_bar, "above the first row");
        assert_eq!(j.handle(Action::Ok, &some), vec![Step::Do(Effect::Search)]);
        j.handle(Action::Back, &some);
        assert!(!j.in_content && !j.on_bar, "back on the sections");
        let mut j = Nav { section: 2, in_content: true, item: 3, ..Nav::with(2) };
        j.clamp(&none);
        assert!(j.in_content && j.on_bar, "the results went away");
    }

    #[test]
    fn the_libraries_come_first_then_search_and_account() {
        let mut j = Nav::with(3);
        assert_eq!((j.section, j.search(), j.account()), (0, 3, 4), "on the first library");
        j.section = 4;
        j.reset();
        assert_eq!((j.sections, j.section), (5, 0));
        assert!(Nav::with(0).on_search(), "no library: Search first");
        let mut j = Nav { section: 9, ..Nav::with(1) };
        j.clamp(&at(Place::Library, 0));
        assert_eq!(j.section, 2, "a library gone: the last section");
    }

    #[test]
    fn a_library_is_sorted_from_the_bar_above_it() {
        let c = at(Place::Library, 7);
        let mut j = Nav { in_content: true, ..Nav::with(2) };
        j.handle(Action::Right, &c);
        j.handle(Action::Up, &c);
        assert!(j.on_bar, "up from the first row");
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Sort)]);
        j.handle(Action::Down, &c);
        assert_eq!((j.on_bar, j.item), (false, 0));
        let mut a = Nav { section: 3, in_content: true, ..Nav::with(2) };
        a.handle(Action::Up, &at(Place::Library, 3));
        assert!(!a.on_bar, "Account has no bar");
    }

    #[test]
    fn the_letter_rail_is_right_of_the_last_column() {
        let c = Counts { rail: Some(3), ..at(Place::Library, 40) };
        let mut j = Nav { in_content: true, ..Nav::with(2) };
        j.handle(Action::Right, &c);
        assert!(!j.on_rail, "not from the first column");
        for _ in 0..3 {
            j.handle(Action::Right, &c);
        }
        assert_eq!(j.item, 4);
        j.handle(Action::Right, &c);
        assert_eq!((j.on_rail, j.letter), (true, 3), "on the focused poster's letter");
        j.handle(Action::Down, &c);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Jump(4))]);
        j.handle(Action::Left, &c);
        assert!(!j.on_rail && j.item == 4, "back where it was");
        // Sorted otherwise: no rail.
        let none = at(Place::Library, 40);
        assert!(j.handle(Action::Right, &none).is_empty());
    }

    #[test]
    fn a_held_key_moves_a_screen_at_a_time() {
        let held = Counts { held: true, ..at(Place::Library, 23) };
        let mut j = Nav { in_content: true, item: 1, ..Nav::with(2) };
        j.handle(Action::Down, &held);
        assert_eq!(j.item, 1 + HELD_ROWS * COLUMNS);
        j.handle(Action::Down, &held);
        assert_eq!(j.item, 21, "the last row, same column");
        j.handle(Action::Up, &held);
        assert_eq!(j.item, 11);
    }

    #[test]
    fn account_is_one_column() {
        let c = at(Place::Library, 2);
        let mut j = Nav { section: 3, in_content: true, ..Nav::with(2) };
        assert!(j.handle(Action::Right, &c).is_empty());
        j.handle(Action::Down, &c);
        assert_eq!(j.item, 1);
        j.handle(Action::Left, &c);
        assert!(!j.in_content);
    }

    #[test]
    fn pages_stack_and_give_the_row_back() {
        let c = at(Place::Page, 4);
        let mut j = Nav { item: 7, in_content: true, ..Nav::with(2) };
        j.push();
        j.handle(Action::Down, &c);
        j.handle(Action::Down, &c);
        j.push(); // a season of the show
        assert_eq!(j.row, 0);
        j.clamp(&at(Place::Page, 0)); // loading
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Do(Effect::Parent)]);
        assert_eq!(j.row, 2);
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Do(Effect::Parent)]);
        assert_eq!((j.item, j.in_content), (7, true), "the library is where it was");
    }

    #[test]
    fn an_empty_library_keeps_focus_on_the_sections() {
        let c = at(Place::Library, 0);
        let mut j = Nav { in_content: true, item: 3, ..Nav::with(2) };
        j.clamp(&c);
        assert!(!j.in_content);
        assert!(j.handle(Action::Right, &c).is_empty());
    }
}
