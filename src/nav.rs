//! How focus moves in Jellyfin: a pure state machine, so the remote's
//! behaviour is tested without a server or a window. What is on screen
//! follows from the server's data, so the caller says (`Counts`).

use crate::system::{step, Action};

/// The section after the server's libraries.
pub const SEARCH: &str = "Search";

/// Posters per row in the library, across the screen's width.
pub const COLUMNS: usize = 6;

/// What is on screen. The numbers are ui/main.slint's `place`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    /// The sections and the one open: posters.
    #[default]
    Library = 1,
    /// A film, a show's seasons or a season's episodes, over the library.
    Page = 2,
    /// A list over any of these, closed with Back: the account, the address
    /// of a server to add, a question, a code to enter on another device.
    Over = 3,
    /// Cards in one row, to pick one: servers, users.
    Pick = 4,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Counts {
    pub place: Place,
    /// Rows or posters of what is open.
    pub items: usize,
    /// The posters have a letter rail (a library sorted by name): the
    /// focused poster's letter.
    pub rail: Option<usize>,
    /// The key is held.
    pub held: bool,
    /// On Home: the cards of each of its rows shown.
    pub home: Vec<usize>,
    /// Home's first row is its featured titles (Watch): Left and Right go
    /// round them, as on the system's Home.
    pub home_loop: bool,
    /// On a page: its first `buttons` rows are its buttons, side by side;
    /// the rest its shelf of seasons, episodes or films, below them.
    pub buttons: usize,
    /// A picker opened over something: Back closes it.
    pub over: bool,
    /// Under a picker's cards, lines OK acts on, one under the other:
    /// rows `items` and on, Down from the cards.
    pub footer: usize,
    /// A picker's cards in a grid of this many columns; 0: one row.
    pub columns: usize,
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
    /// OK on Home's card `.1` of row `.0`.
    Home(usize, usize),
    /// OK on the avatar right of the tabs: the account.
    Account,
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
    /// The server's libraries, then Search.
    pub sections: usize,
    pub section: usize,
    /// On the avatar, right of the last tab.
    pub on_avatar: bool,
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
    /// On Home: the row focused, and the card each row was left on.
    pub home_row: usize,
    pub home_cols: Vec<usize>,
    /// Row focused in the setup list or on the page.
    pub row: usize,
    /// On a page: the button and the shelf's card last focused, so that
    /// Up and Down go back where they were.
    pub button: usize,
    pub card: usize,
    /// Focus to come back to (row, button, card), one per page below.
    rows: Vec<(usize, usize, usize)>,
}

/// On the first library: searching is a choice, not where one starts.
impl Default for Nav {
    fn default() -> Self {
        Self {
            sections: 1,
            section: 0,
            on_avatar: false,
            in_content: false,
            on_bar: false,
            on_rail: false,
            letter: 0,
            item: 0,
            home_row: 0,
            home_cols: Vec::new(),
            row: 0,
            button: 0,
            card: 0,
            rows: Vec::new(),
        }
    }
}

impl Nav {
    /// With `libraries` before Search.
    pub fn with(libraries: usize) -> Self {
        Self { sections: libraries + 1, ..Self::default() }
    }

    pub fn search(&self) -> usize {
        self.sections - 1
    }

    pub fn on_search(&self) -> bool {
        self.section == self.search()
    }

    /// A page opens over what is on screen, focus on its first row.
    pub fn push(&mut self) {
        self.rows.push((self.row, self.button, self.card));
        (self.row, self.button, self.card) = (0, 0, 0);
    }

    /// A page closed without Back: the row it was opened from.
    pub fn pop(&mut self) {
        (self.row, self.button, self.card) = self.rows.pop().unwrap_or_default();
    }

    /// A page: its buttons in a line, its shelf in a line under them. Left
    /// from the first button goes back, as Back does.
    fn page(&mut self, action: Action, c: &Counts) -> Vec<Step> {
        let (n, b) = (c.items, c.buttons.min(c.items));
        let on_shelf = self.row >= b;
        let next = match action {
            Action::Ok if self.row < n => return vec![Step::Do(Effect::Open(self.row))],
            Action::Back => {
                self.pop();
                return vec![Step::Do(Effect::Parent)];
            }
            Action::Left if self.row == 0 && b > 0 => {
                self.pop();
                return vec![Step::Do(Effect::Parent)];
            }
            Action::Left if self.row > 0 && self.row != b => Some(self.row - 1),
            Action::Right if self.row + 1 < n && self.row + 1 != b => Some(self.row + 1),
            Action::Down if !on_shelf && n > b => {
                self.button = self.row;
                Some(b + self.card.min(n - b - 1))
            }
            Action::Up if on_shelf && b > 0 => {
                self.card = self.row - b;
                Some(self.button.min(b - 1))
            }
            _ => None,
        };
        match next {
            Some(i) => {
                self.row = i;
                vec![Step::Moved]
            }
            None => vec![],
        }
    }

    /// Back at the sections (signed in, or out).
    pub fn reset(&mut self) {
        *self = Self::with(self.sections - 1);
    }

    fn library(&mut self, action: Action, c: &Counts) -> Vec<Step> {
        let n = c.items;
        let moved = vec![Step::Moved];
        // The tabs across the top: Left and Right open the next section
        // at once; Down goes into it. Back goes Home, then leaves.
        if !self.in_content {
            if self.on_avatar {
                match action {
                    Action::Left => {
                        self.on_avatar = false;
                        return moved;
                    }
                    Action::Ok => return vec![Step::Do(Effect::Account)],
                    // As from the last tab.
                    Action::Down | Action::Back => self.on_avatar = false,
                    _ => return vec![],
                }
            }
            return match action {
                Action::Left | Action::Right => {
                    let d = if action == Action::Left { -1 } else { 1 };
                    match step(self.section, self.sections, d) {
                        Some(s) => {
                            self.section = s;
                            self.item = 0;
                            vec![Step::Do(Effect::Section(s))]
                        }
                        // Past the last tab: the avatar.
                        None if d == 1 => {
                            self.on_avatar = true;
                            moved
                        }
                        None => vec![],
                    }
                }
                Action::Down | Action::Ok if self.on_search() => {
                    (self.in_content, self.on_bar) = (true, true);
                    // OK goes straight to typing.
                    if action == Action::Ok {
                        vec![Step::Do(Effect::Search)]
                    } else {
                        moved
                    }
                }
                Action::Down | Action::Ok if n > 0 => {
                    self.in_content = true;
                    moved
                }
                Action::Back if self.section != 0 => {
                    (self.section, self.item) = (0, 0);
                    vec![Step::Do(Effect::Section(0))]
                }
                Action::Back => vec![Step::Exit],
                _ => vec![],
            };
        }
        if self.on_bar {
            return match action {
                Action::Ok if self.on_search() => vec![Step::Do(Effect::Search)],
                Action::Ok => vec![Step::Do(Effect::Sort)],
                Action::Back | Action::Up => {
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
        if !c.home.is_empty() {
            return self.home(action, &c.home, c.home_loop);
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
        let (i, columns) = (self.item, COLUMNS);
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
        // Above the first row: the bar, else the tabs.
        if action == Action::Up && i < columns {
            self.on_bar = true;
            return moved;
        }
        let next = match action {
            Action::Back => {
                self.in_content = false;
                return moved;
            }
            // The screen's edge: nothing further.
            Action::Left if i.is_multiple_of(columns) => None,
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

    /// Home's rows of cards: Up and Down between rows, each back on the
    /// card it was left on; Up from the first to the tabs.
    fn home(&mut self, action: Action, rows: &[usize], looped: bool) -> Vec<Step> {
        self.home_cols.resize(rows.len(), 0);
        let r = self.home_row.min(rows.len() - 1);
        let col = self.home_cols[r].min(rows[r].saturating_sub(1));
        let moved = vec![Step::Moved];
        match action {
            // Search's first row: the bar above it; Home's: the tabs.
            Action::Up if r == 0 && self.on_search() => {
                self.on_bar = true;
                moved
            }
            Action::Up if r == 0 => {
                self.in_content = false;
                moved
            }
            Action::Up | Action::Down => {
                let d = if action == Action::Up { -1 } else { 1 };
                match step(r, rows.len(), d) {
                    Some(n) => {
                        self.home_row = n;
                        moved
                    }
                    None => vec![],
                }
            }
            Action::Left | Action::Right if r == 0 && looped && rows[0] > 1 => {
                let d = if action == Action::Left { rows[0] - 1 } else { 1 };
                self.home_cols[0] = (col + d) % rows[0];
                moved
            }
            Action::Left if col > 0 => {
                self.home_cols[r] = col - 1;
                moved
            }
            Action::Back => {
                self.in_content = false;
                moved
            }
            Action::Right if col + 1 < rows[r] => {
                self.home_cols[r] = col + 1;
                moved
            }
            Action::Ok => vec![Step::Do(Effect::Home(r, col))],
            _ => vec![],
        }
    }

    /// On the sections, the one last open.
    pub fn launch(&mut self) {
        self.in_content = false;
        self.on_avatar = false;
        self.on_bar = false;
        self.on_rail = false;
        (self.row, self.button, self.card) = (0, 0, 0);
        self.rows.clear();
    }

    /// A picker: its cards in a row (or a grid of `columns`), the lines
    /// of its footer under them.
    fn pick(&mut self, action: Action, c: &Counts) -> Vec<Step> {
        let moved = |j: &mut Self, i: usize| {
            j.row = i;
            vec![Step::Moved]
        };
        let on_cards = self.row < c.items;
        let cols = if c.columns == 0 { c.items.max(1) } else { c.columns };
        match action {
            Action::Left | Action::Right if on_cards => {
                let d = if action == Action::Left { -1 } else { 1 };
                let start = self.row / cols * cols;
                let len = (c.items - start).min(cols);
                match step(self.row - start, len, d) {
                    Some(i) => moved(self, start + i),
                    None => vec![],
                }
            }
            Action::Down if on_cards => {
                let (line, last) = (self.row / cols, (c.items - 1) / cols);
                if self.row + cols < c.items {
                    moved(self, self.row + cols)
                } else if line < last {
                    moved(self, c.items - 1)
                } else if c.footer > 0 {
                    self.card = self.row;
                    moved(self, c.items)
                } else {
                    vec![]
                }
            }
            Action::Up if on_cards && self.row >= cols => moved(self, self.row - cols),
            Action::Down if self.row + 1 < c.items + c.footer => moved(self, self.row + 1),
            Action::Up if self.row > c.items => moved(self, self.row - 1),
            Action::Up if self.row >= c.items && c.items > 0 => moved(self, self.card.min(c.items - 1)),
            Action::Ok if self.row < c.items + c.footer => vec![Step::Do(Effect::Open(self.row))],
            Action::Back if c.over => {
                self.pop();
                vec![Step::Do(Effect::Parent)]
            }
            Action::Back => vec![Step::Exit],
            _ => vec![],
        }
    }

    /// One remote action.
    pub fn handle(&mut self, action: Action, c: &Counts) -> Vec<Step> {
        if c.place == Place::Library {
            return self.library(action, c);
        }
        if c.place == Place::Page {
            return self.page(action, c);
        }
        if c.place == Place::Pick {
            return self.pick(action, c);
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
            Action::Back | Action::Left if c.place == Place::Over => {
                self.pop();
                vec![Step::Do(Effect::Parent)]
            }
            _ => vec![],
        }
    }

    /// Keep focus valid after the lists change size.
    pub fn clamp(&mut self, c: &Counts) {
        self.sections = self.sections.max(1);
        self.section = self.section.min(self.sections - 1);
        match c.place {
            Place::Library => {
                self.item = self.item.min(c.items.saturating_sub(1));
                if c.items == 0 && self.on_search() {
                    // Nothing found: the bar keeps the focus.
                    self.on_bar = self.in_content;
                }
                self.in_content &= c.items > 0 || self.on_bar;
                self.on_rail &= self.in_content && !self.on_bar && c.rail.is_some();
                if !c.home.is_empty() {
                    self.home_row = self.home_row.min(c.home.len() - 1);
                    self.home_cols.resize(c.home.len(), 0);
                    for (col, n) in self.home_cols.iter_mut().zip(&c.home) {
                        *col = (*col).min(n.saturating_sub(1));
                    }
                }
            }
            Place::Pick => self.row = self.row.min((c.items + c.footer).saturating_sub(1)),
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
    fn a_list_over_is_closed_with_back() {
        let c = at(Place::Over, 2);
        let mut j = Nav::with(2);
        j.launch();
        j.handle(Action::Down, &c);
        assert!(j.handle(Action::Down, &c).is_empty(), "no wrap");
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(1))]);
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Do(Effect::Parent)]);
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
        let c = at(Place::Library, 15); // rows of 6, 6, 3
        let mut j = Nav::with(2);
        assert_eq!(j.handle(Action::Right, &c), vec![Step::Do(Effect::Section(1))], "the next tab opens at once");
        j.handle(Action::Down, &c);
        assert!(j.in_content);
        for _ in 0..9 {
            j.handle(Action::Right, &c);
        }
        assert_eq!(j.item, 5, "stops at the row's end");
        j.handle(Action::Down, &c);
        j.handle(Action::Down, &c);
        assert_eq!(j.item, 14, "the partial row's last poster");
        assert!(j.handle(Action::Down, &c).is_empty());
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(14))]);
        j.handle(Action::Left, &c);
        j.handle(Action::Left, &c);
        assert_eq!(j.item, 12);
        assert!(j.handle(Action::Left, &c).is_empty(), "the screen's edge");
        assert!(j.in_content);
        j.handle(Action::Back, &c);
        assert!(!j.in_content, "Back: the tabs");
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Do(Effect::Section(0))], "then Home");
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Exit], "then out");
    }

    #[test]
    fn the_search_bar_is_above_the_results() {
        let (none, some) = (at(Place::Library, 0), at(Place::Library, 7));
        let mut j = Nav { section: 1, ..Nav::with(2) };
        assert_eq!(j.handle(Action::Right, &none), vec![Step::Do(Effect::Section(2))], "Search is after the libraries");
        assert_eq!(j.handle(Action::Ok, &none), vec![Step::Do(Effect::Search)]);
        j.clamp(&none);
        assert!(j.in_content && j.on_bar, "nothing found yet: still on the bar");
        assert!(j.handle(Action::Down, &none).is_empty());
        j.handle(Action::Down, &some);
        assert!(!j.on_bar);
        j.handle(Action::Down, &some);
        assert_eq!(j.item, 6);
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
    fn search_results_are_rows_under_the_bar() {
        let c = Counts { home: vec![4, 2, 7], ..at(Place::Library, 13) };
        let mut j = Nav { section: 2, in_content: true, on_bar: true, ..Nav::with(2) };
        assert!(j.on_search());
        j.handle(Action::Down, &c);
        assert!(!j.on_bar && j.home_row == 0, "down from the bar: the first row");
        j.handle(Action::Right, &c);
        j.handle(Action::Right, &c);
        j.handle(Action::Down, &c);
        assert_eq!((j.home_row, j.home_cols[1]), (1, 0), "the next row, at its own card");
        j.handle(Action::Right, &c);
        assert!(j.handle(Action::Right, &c).is_empty(), "the row's end");
        j.handle(Action::Up, &c);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Home(0, 2))], "back in the column it was left in");
        j.handle(Action::Up, &c);
        assert!(j.on_bar && j.in_content, "up from the first row: the search bar, not the tabs");
        j.handle(Action::Down, &c);
        j.handle(Action::Back, &c);
        assert!(!j.in_content, "back: the tabs");
    }

    #[test]
    fn the_libraries_come_first_then_search() {
        let mut j = Nav::with(2);
        assert_eq!((j.section, j.search()), (0, 2), "on the first library");
        j.section = 2;
        j.reset();
        assert_eq!((j.sections, j.section), (3, 0));
        assert!(Nav::with(0).on_search(), "no library: Search first");
        let mut j = Nav { section: 9, ..Nav::with(1) };
        j.clamp(&at(Place::Library, 0));
        assert_eq!(j.section, 1, "a library gone: the last section");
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
    }

    #[test]
    fn the_letter_rail_is_right_of_the_last_column() {
        let c = Counts { rail: Some(3), ..at(Place::Library, 40) };
        let mut j = Nav { in_content: true, ..Nav::with(2) };
        j.handle(Action::Right, &c);
        assert!(!j.on_rail, "not from the first column");
        for _ in 0..4 {
            j.handle(Action::Right, &c);
        }
        assert_eq!(j.item, 5);
        j.handle(Action::Right, &c);
        assert_eq!((j.on_rail, j.letter), (true, 3), "on the focused poster's letter");
        j.handle(Action::Down, &c);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Jump(4))]);
        j.handle(Action::Left, &c);
        assert!(!j.on_rail && j.item == 5, "back where it was");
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
        assert_eq!(j.item, 19, "the last row, same column");
        j.handle(Action::Up, &held);
        assert_eq!(j.item, 7);
    }

    #[test]
    fn home_rows_remember_their_card() {
        let c = Counts { home: vec![3, 8], ..at(Place::Library, 2) };
        let mut j = Nav { in_content: true, ..Nav::with(2) };
        j.handle(Action::Right, &c);
        j.handle(Action::Right, &c);
        assert!(j.handle(Action::Right, &c).is_empty(), "the row's end");
        j.handle(Action::Down, &c);
        assert_eq!((j.home_row, j.home_cols[1]), (1, 0), "the next row, at its own card");
        j.handle(Action::Right, &c);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Home(1, 1))]);
        j.handle(Action::Up, &c);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Home(0, 2))], "back on the card it was left on");
        for _ in 0..3 {
            j.handle(Action::Left, &c);
        }
        assert!(j.in_content && j.home_cols[0] == 0, "the screen's edge");
        j.handle(Action::Up, &c);
        assert!(!j.in_content, "up from the first row: the tabs");
    }

    #[test]
    fn home_goes_round_its_featured_titles() {
        let c = Counts { home: vec![3, 5], home_loop: true, ..at(Place::Library, 2) };
        let mut j = Nav { in_content: true, ..Nav::with(2) };
        j.handle(Action::Left, &c);
        assert_eq!(j.home_cols[0], 2, "Left on the first: the last");
        j.handle(Action::Right, &c);
        assert_eq!(j.home_cols[0], 0, "Right on the last: the first");
        j.handle(Action::Down, &c);
        assert!(j.handle(Action::Left, &c).is_empty(), "Next up doesn't go round");
    }

    #[test]
    fn pick_is_a_row_of_cards() {
        let c = at(Place::Pick, 3);
        let mut j = Nav::with(0);
        assert_eq!(j.handle(Action::Right, &c), vec![Step::Moved]);
        j.handle(Action::Right, &c);
        assert!(j.handle(Action::Right, &c).is_empty(), "no wrap");
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(2))]);
        j.handle(Action::Left, &c);
        assert_eq!(j.row, 1);
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Exit]);
        let over = Counts { over: true, ..c };
        assert_eq!(j.handle(Action::Back, &over), vec![Step::Do(Effect::Parent)]);
    }

    #[test]
    fn the_footer_is_under_the_cards() {
        let c = Counts { footer: 1, ..at(Place::Pick, 3) };
        let mut j = Nav::with(0);
        j.handle(Action::Right, &c);
        assert_eq!(j.handle(Action::Down, &c), vec![Step::Moved]);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(3))], "the footer");
        assert!(j.handle(Action::Right, &c).is_empty() && j.handle(Action::Down, &c).is_empty());
        j.handle(Action::Up, &c);
        assert_eq!(j.row, 1, "back on the card it left");
        assert!(j.handle(Action::Down, &at(Place::Pick, 3)).is_empty(), "no footer");
        j.row = 3;
        j.clamp(&at(Place::Pick, 3));
        assert_eq!(j.row, 2, "the footer gone");
    }

    #[test]
    fn footer_lines_are_one_under_the_other() {
        // "Who's watching?": the cards, Quick Connect, the server's line.
        let c = Counts { footer: 2, ..at(Place::Pick, 3) };
        let mut j = Nav::with(0);
        j.handle(Action::Right, &c);
        j.handle(Action::Down, &c);
        assert_eq!(j.row, 3, "the first line");
        assert_eq!(j.handle(Action::Down, &c), vec![Step::Moved]);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(4))], "the second line");
        assert!(j.handle(Action::Down, &c).is_empty());
        j.handle(Action::Up, &c);
        assert_eq!(j.row, 3);
        j.handle(Action::Up, &c);
        assert_eq!(j.row, 1, "back on the card it left");
    }

    #[test]
    fn a_grid_of_cards() {
        // 16 pictures in two rows of 8, "Remove picture" under them.
        let c = Counts { columns: 8, footer: 1, ..at(Place::Pick, 16) };
        let mut j = Nav::with(0);
        assert!(j.handle(Action::Left, &c).is_empty() && j.handle(Action::Up, &c).is_empty());
        for _ in 0..10 {
            j.handle(Action::Right, &c);
        }
        assert_eq!(j.row, 7, "a row ends at its last column");
        j.handle(Action::Down, &c);
        assert_eq!(j.row, 15, "the same column, a row down");
        assert!(j.handle(Action::Right, &c).is_empty());
        j.handle(Action::Left, &c);
        assert_eq!(j.handle(Action::Down, &c), vec![Step::Moved]);
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(16))], "the footer");
        j.handle(Action::Up, &c);
        assert_eq!(j.row, 14, "back on the picture it left");
        j.handle(Action::Up, &c);
        assert_eq!(j.row, 6);
        // A last row not full: Down from a column past its end goes to its
        // last card.
        let c = Counts { columns: 4, ..at(Place::Pick, 6) };
        j.row = 3;
        j.handle(Action::Down, &c);
        assert_eq!(j.row, 5);
        assert!(j.handle(Action::Down, &c).is_empty(), "no footer");
    }

    #[test]
    fn the_avatar_is_right_of_the_last_tab() {
        let c = at(Place::Library, 4);
        let mut j = Nav { section: 2, ..Nav::with(2) };
        assert_eq!(j.handle(Action::Right, &c), vec![Step::Moved]);
        assert!(j.on_avatar);
        assert!(j.handle(Action::Right, &c).is_empty());
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Account)]);
        j.handle(Action::Left, &c);
        assert!(!j.on_avatar);
        assert_eq!(j.section, 2);
        j.handle(Action::Right, &c);
        j.handle(Action::Down, &c);
        assert!(!j.on_avatar && j.in_content && j.on_bar, "down into Search");
        let mut b = Nav { section: 2, on_avatar: true, ..Nav::with(2) };
        assert_eq!(b.handle(Action::Back, &c), vec![Step::Do(Effect::Section(0))]);
        assert!(!b.on_avatar);
    }

    #[test]
    fn pages_stack_and_give_the_row_back() {
        let c = at(Place::Page, 4);
        let mut j = Nav { item: 7, in_content: true, ..Nav::with(2) };
        j.push();
        j.handle(Action::Right, &c);
        j.handle(Action::Right, &c);
        j.push(); // a season of the show
        assert_eq!(j.row, 0);
        j.clamp(&at(Place::Page, 0)); // loading
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Do(Effect::Parent)]);
        assert_eq!(j.row, 2);
        assert_eq!(j.handle(Action::Back, &c), vec![Step::Do(Effect::Parent)]);
        assert_eq!((j.item, j.in_content), (7, true), "the library is where it was");
    }

    #[test]
    fn a_page_is_a_line_of_buttons_over_a_shelf() {
        // Play and Mark as watched, then three seasons.
        let c = Counts { place: Place::Page, items: 5, buttons: 2, ..Default::default() };
        let mut j = Nav::with(2);
        j.push();
        assert!(j.handle(Action::Up, &c).is_empty());
        j.handle(Action::Right, &c);
        assert_eq!(j.row, 1);
        assert!(j.handle(Action::Right, &c).is_empty(), "the buttons end there");
        j.handle(Action::Down, &c);
        assert_eq!(j.row, 2, "the shelf's first card");
        assert!(j.handle(Action::Left, &c).is_empty(), "the shelf's start stays");
        j.handle(Action::Right, &c);
        j.handle(Action::Right, &c);
        assert_eq!(j.row, 4);
        assert!(j.handle(Action::Right, &c).is_empty());
        j.handle(Action::Up, &c);
        assert_eq!(j.row, 1, "back on the button it left");
        j.handle(Action::Down, &c);
        assert_eq!(j.row, 4, "back on the card it left");
        assert_eq!(j.handle(Action::Ok, &c), vec![Step::Do(Effect::Open(4))]);
        j.handle(Action::Up, &c);
        j.handle(Action::Left, &c);
        assert_eq!(j.handle(Action::Left, &c), vec![Step::Do(Effect::Parent)]);
    }

    #[test]
    fn an_empty_library_keeps_focus_on_the_sections() {
        let c = at(Place::Library, 0);
        let mut j = Nav { in_content: true, item: 3, ..Nav::with(2) };
        j.clamp(&c);
        assert!(!j.in_content);
        assert!(j.handle(Action::Down, &c).is_empty());
    }
}
