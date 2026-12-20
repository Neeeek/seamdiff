//! The text search (`/`): lines of the project that hold what is typed,
//! found by `git grep` in the background.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::Position;

use super::{App, Focus, Msg, TreeMode};
use crate::git::{FileStatus, Grep};
use crate::model::Side;

/// The search window: what is typed and what the last search found.
#[derive(Debug, Default)]
pub struct Search {
    pub query: String,
    /// What the shown results were found for.
    pub searched: String,
    pub found: Option<Result<Grep, String>>,
    /// A search under way, which this flag stops.
    pub running: Option<Arc<AtomicBool>>,
    /// Tells the answer of the search under way from older ones.
    pub id: u64,
    pub sel: usize,
    pub scroll: usize,
}

impl Search {
    pub fn hits(&self) -> usize {
        match &self.found {
            Some(Ok(g)) => g.hits.len(),
            _ => 0,
        }
    }

    fn stop(&mut self) {
        if let Some(s) = self.running.take() {
            s.store(true, Ordering::Relaxed);
        }
    }
}

impl App {
    /// Opens the search window, with the last search in it.
    pub fn open_search(&mut self) {
        if !self.window_fits() {
            return self.say("The screen is too small for this window");
        }
        if self.repo.is_none() {
            return self.say("These files are not in a repository: there is nothing to search");
        }
        self.help = false;
        self.finder = None;
        let s = self.last_search.take().unwrap_or_default();
        self.search = Some(s);
    }

    /// Closes the window. A search under way goes on: its answer is there
    /// when the window opens again.
    pub(super) fn close_search(&mut self) {
        if let Some(s) = self.search.take() {
            self.last_search = Some(s);
        }
    }

    /// Looks for what is typed, in the background.
    fn run_search(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let Some(s) = self.search.as_mut() else {
            return;
        };
        if s.query.is_empty() {
            return;
        }
        s.stop();
        let stop = Arc::new(AtomicBool::new(false));
        s.running = Some(Arc::clone(&stop));
        s.id += 1;
        s.searched = s.query.clone();
        s.found = None;
        s.sel = 0;
        s.scroll = 0;
        let (tx, review, id, query) = (self.msgs.clone(), self.id, s.id, s.query.clone());
        let src = self.spec.right.clone();
        thread::spawn(move || {
            let found = repo.grep(&src, &query, &stop);
            let _ = tx.send(Msg::Grepped(review, id, found));
        });
    }

    /// The answer of a search: the lines found, those of the file on screen
    /// first.
    pub fn apply_grep(&mut self, id: u64, found: Result<Grep, String>) {
        let current = self.file().map(|f| f.path.clone());
        // In the window, or in the one closed while it searched.
        let Some(s) = [self.search.as_mut(), self.last_search.as_mut()]
            .into_iter()
            .flatten()
            .find(|s| s.id == id && s.running.is_some())
        else {
            return;
        };
        s.running = None;
        s.found = Some(found.map(|mut g| {
            if let Some(c) = current {
                g.hits.sort_by_key(|h| h.path != c);
            }
            g
        }));
    }

    /// Whether a search is under way (for `--snapshot`, which waits).
    pub fn searching(&self) -> bool {
        [&self.search, &self.last_search]
            .into_iter()
            .flatten()
            .any(|s| s.running.is_some())
    }

    /// Opens the file of a line found and shows the line.
    fn go_to_hit(&mut self, i: usize) {
        let hit = match self.search.as_ref().and_then(|s| s.found.as_ref()) {
            Some(Ok(g)) => g.hits.get(i).cloned(),
            _ => None,
        };
        let Some(hit) = hit else { return };
        self.close_search();
        let unchanged = self
            .file_at(&hit.path)
            .is_none_or(|f| f.status == FileStatus::Unchanged);
        if unchanged && self.mode == TreeMode::Changes && self.load_project() {
            self.mode = TreeMode::Project;
        }
        self.open_path(&hit.path);
        self.reveal_current();
        self.focus = Focus::Diff;
        self.goto_line(hit.line.saturating_sub(1));
    }

    /// Scrolls the right side so that `line` (from 0) is at the anchor, and
    /// marks it until the view moves.
    pub fn goto_line(&mut self, line: usize) {
        let side = match self.single() {
            Some(s) => s,
            None => Side::Right,
        };
        let Some(v) = self.view() else { return };
        if line >= v.lines(side).len() {
            return self.say("That line is not shown: the file cannot be shown as text");
        }
        let a = self.geom.anchor();
        self.master = side;
        self.top = (line as isize - a).clamp(0, self.max_top(side));
        self.nav = None;
        self.mark = Some((side, line, self.top));
    }

    fn type_query(&mut self, text: &str) {
        if let Some(s) = self.search.as_mut() {
            super::find::add_typed(&mut s.query, text);
        }
    }

    fn move_search(&mut self, delta: isize) {
        let h = self.geom.finder_list.height.max(1) as usize;
        if let Some(s) = self.search.as_mut() {
            let last = s.hits().saturating_sub(1) as isize;
            s.sel = (s.sel as isize + delta).clamp(0, last) as usize;
            if s.sel < s.scroll {
                s.scroll = s.sel;
            } else if s.sel >= s.scroll + h {
                s.scroll = s.sel + 1 - h;
            }
        }
    }

    /// What an event does while the search window is open; `false` for one
    /// it leaves to the rest of the viewer (a new size, `F5`).
    pub(super) fn search_event(&mut self, ev: &Event) -> bool {
        let page = (self.geom.finder_list.height as isize - 1).max(1);
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                let alt = k.modifiers.contains(KeyModifiers::ALT);
                if k.code == KeyCode::F(5) {
                    self.close_search();
                    return false;
                }
                self.flash = None;
                if ctrl {
                    if let Event::Key(k) = crate::keys::to_latin(ev.clone()) {
                        match k.code {
                            KeyCode::Char('g' | 'c') => self.close_search(),
                            KeyCode::Char('u') => {
                                if let Some(s) = self.search.as_mut() {
                                    s.query.clear();
                                }
                            }
                            KeyCode::Char('p' | 'k') => self.move_search(-1),
                            KeyCode::Char('n' | 'j') => self.move_search(1),
                            _ => {}
                        }
                    }
                    return true;
                }
                match k.code {
                    KeyCode::Char(c) if !alt => self.type_query(c.encode_utf8(&mut [0; 4])),
                    KeyCode::Esc => self.close_search(),
                    KeyCode::Enter => {
                        // A new query is looked for; the same one opens the
                        // line chosen.
                        let (fresh, sel) = self.search.as_ref().map_or((true, 0), |s| {
                            let answered = matches!(s.found, Some(Ok(_))) || s.running.is_some();
                            (s.query != s.searched || !answered, s.sel)
                        });
                        if fresh {
                            self.run_search();
                        } else {
                            self.go_to_hit(sel);
                        }
                    }
                    KeyCode::Backspace => {
                        let emptied = self
                            .search
                            .as_mut()
                            .is_some_and(|s| s.query.pop().is_none());
                        if emptied {
                            self.close_search();
                            self.swallow_backspace = true;
                        }
                    }
                    KeyCode::Up => self.move_search(-1),
                    KeyCode::Down => self.move_search(1),
                    KeyCode::PageUp => self.move_search(-page),
                    KeyCode::PageDown => self.move_search(page),
                    KeyCode::Home => self.move_search(isize::MIN / 2),
                    KeyCode::End => self.move_search(isize::MAX / 2),
                    _ => {}
                }
                true
            }
            Event::Paste(t) => {
                self.type_query(t);
                true
            }
            Event::Mouse(m) => {
                let p = Position::new(m.column, m.row);
                let list = self.geom.finder_list;
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        if list.contains(p) {
                            let scroll = self.search.as_ref().map_or(0, |s| s.scroll);
                            self.go_to_hit(scroll + (p.y - list.y) as usize);
                        } else if !self.geom.finder_box.contains(p) {
                            self.close_search();
                        }
                    }
                    MouseEventKind::ScrollDown => self.move_search(3),
                    MouseEventKind::ScrollUp => self.move_search(-3),
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }
}
