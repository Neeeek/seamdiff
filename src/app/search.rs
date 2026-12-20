//! The text search (`/`): lines of the project that hold what is typed,
//! found by `git grep` in the background.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use ratatui::crossterm::event::Event;

use super::{App, Mark, Msg, Overlay};
use crate::git::Grep;
use crate::model::Side;
use crate::prompt::{Action, Prompt};

/// The search window: what is typed and what the last search found.
#[derive(Debug, Default)]
pub struct Search {
    /// What is typed, and the place in the list of lines found.
    pub prompt: Prompt,
    /// What the shown results were found for.
    pub searched: String,
    pub found: Option<Result<Grep, String>>,
    /// A search under way, which this flag stops.
    pub running: Option<Arc<AtomicBool>>,
    /// Tells the answer of the search under way from older ones.
    pub id: u64,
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

    /// Whether `Enter` looks for the query, rather than going to the line
    /// chosen: a query edited since, or one without an answer to go to.
    fn fresh(&self) -> bool {
        let answered = matches!(self.found, Some(Ok(_))) || self.running.is_some();
        self.prompt.query != self.searched || !answered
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
        self.close_overlay();
        let s = self.last_search.take().unwrap_or_default();
        self.overlay = Overlay::Search(s);
    }

    /// Looks for what is typed, in the background.
    fn run_search(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let Overlay::Search(s) = &mut self.overlay else {
            return;
        };
        if s.prompt.query.is_empty() {
            return;
        }
        s.stop();
        let stop = Arc::new(AtomicBool::new(false));
        s.running = Some(Arc::clone(&stop));
        s.id += 1;
        s.searched = s.prompt.query.clone();
        s.found = None;
        s.prompt.rewind();
        let (tx, review, id, query) = (self.msgs.clone(), self.id, s.id, s.searched.clone());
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
        let open = match &mut self.overlay {
            Overlay::Search(s) => Some(s),
            _ => None,
        };
        // In the window, or in the one closed while it searched.
        let Some(s) = [open, self.last_search.as_mut()]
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
        [self.search(), self.last_search.as_ref()]
            .into_iter()
            .flatten()
            .any(|s| s.running.is_some())
    }

    /// Opens the file of a line found and shows the line.
    fn go_to_hit(&mut self, i: usize) {
        let hit = match self.search().and_then(|s| s.found.as_ref()) {
            Some(Ok(g)) => g.hits.get(i).cloned(),
            _ => None,
        };
        let Some(hit) = hit else { return };
        self.close_overlay();
        self.show_file(&hit.path);
        self.goto_line(hit.line.saturating_sub(1));
    }

    /// Scrolls the right side so that `line` (from 0) is at the anchor, and
    /// marks it until the view moves.
    pub fn goto_line(&mut self, line: usize) {
        let side = self.single().unwrap_or(Side::Right);
        let Some(v) = self.view() else { return };
        if line >= v.lines(side).len() {
            return self.say("That line is not shown: the file cannot be shown as text");
        }
        let a = self.geom.anchor();
        self.master = side;
        self.top = (line as isize - a).clamp(0, self.max_top(side));
        self.nav = None;
        self.mark = Some(Mark {
            side,
            line,
            top: self.top,
        });
    }

    /// What an event does while the search window is open; `false` for one
    /// it leaves to the rest of the viewer (a new size, `F5`).
    pub(super) fn search_event(&mut self, ev: &Event) -> bool {
        let place = self.geom.prompt;
        let Overlay::Search(s) = &mut self.overlay else {
            return false;
        };
        let action = s.prompt.read(ev, s.hits(), place);
        let fresh = s.fresh();
        if action == Action::Pass {
            return false;
        }
        if matches!(ev, Event::Key(_)) {
            self.flash = None;
        }
        match action {
            Action::Pass | Action::Nothing | Action::Moved | Action::Edited => {}
            // Enter looks for a new query; a click on a line, and Enter on
            // the same query, go to the line.
            Action::Accept(_) if fresh && matches!(ev, Event::Key(_)) => self.run_search(),
            Action::Accept(i) => self.go_to_hit(i),
            Action::Close => self.close_overlay(),
            Action::CloseHeld => {
                self.close_overlay();
                self.swallow_backspace = true;
            }
        }
        true
    }
}
