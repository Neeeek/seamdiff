//! The text search (`/`): lines of the project that hold what is typed,
//! found by `git grep` in the background.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use super::{App, Mark, Msg, Overlay};
use crate::git::Grep;
use crate::model::Side;
use crate::prompt::Prompt;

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

    /// Forgets the lines found, which a reload makes out of date; the query
    /// stays, for `Enter` to look for again.
    pub(super) fn forget(&mut self) {
        self.stop();
        self.found = None;
        self.searched.clear();
        self.prompt.rewind();
    }

    /// Whether `Enter` looks for the query, rather than going to the line
    /// chosen: a query edited since, or one without an answer to go to.
    pub(super) fn fresh(&self) -> bool {
        let answered = matches!(self.found, Some(Ok(_))) || self.running.is_some();
        self.prompt.query != self.searched || !answered
    }
}

/// A search no one will see the answer of (the review closed) stops.
impl Drop for Search {
    fn drop(&mut self) {
        self.stop();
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
    pub(super) fn run_search(&mut self) {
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
        let (src, untracked) = (self.spec.right.clone(), self.spec.include_untracked);
        thread::spawn(move || {
            let found = repo.grep(&src, untracked, &query, &stop);
            let _ = tx.send(Msg::Grepped(review, id, found));
        });
    }

    /// The answer of a search: the lines found, those of the file on screen
    /// first.
    pub fn apply_grep(&mut self, id: u64, found: Result<Grep, String>) {
        let current = self.file().map(|f| f.path.clone());
        let closed = self.last_search.as_ref().is_some_and(|s| s.id == id);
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
        // Done while its window was closed: say so.
        if closed {
            let msg = match &s.found {
                Some(Ok(g)) if g.hits.len() == 1 => "Search done: 1 line, / shows it".to_string(),
                Some(Ok(g)) if g.hits.is_empty() => "Search done: no line holds it".to_string(),
                Some(Ok(g)) => format!("Search done: {} lines, / shows them", g.hits.len()),
                _ => "Search failed: / shows why".to_string(),
            };
            self.say(msg);
        }
    }

    /// Whether a search is under way (for `--snapshot`, which waits).
    pub fn searching(&self) -> bool {
        [self.search(), self.last_search.as_ref()]
            .into_iter()
            .flatten()
            .any(|s| s.running.is_some())
    }

    /// Opens the file of a line found and shows the line.
    pub(super) fn go_to_hit(&mut self, i: usize) {
        let hit = match self.search().and_then(|s| s.found.as_ref()) {
            Some(Ok(g)) => g.hits.get(i).cloned(),
            _ => None,
        };
        let Some(hit) = hit else { return };
        let searched = self
            .search()
            .map(|s| s.searched.clone())
            .unwrap_or_default();
        self.close_overlay();
        self.show_file(&hit.path);
        let at = crate::render::occurrences(&hit.text, &searched)
            .first()
            .copied();
        let col = at.map_or(0, |at| {
            crate::render::column_of(&hit.text, at, self.tab_width)
        });
        self.goto_line(hit.line.saturating_sub(1), col);
        // Sideways to the text found, if it is past the right edge.
        if let Some(at) = at
            && self.mark.is_some()
            && !self.wrap
        {
            self.show_column(&hit.text, at, searched.chars().count());
        }
    }

    /// Scrolls sideways so that the characters `at..at + len` of `line` (a
    /// line of the side on show) are in view, a third of the way in.
    fn show_column(&mut self, line: &str, at: usize, len: usize) {
        let side = self.single().unwrap_or(Side::Right);
        let code = match side {
            Side::Left => self.geom.left_code,
            Side::Right => self.geom.right_code,
        };
        let room = code.width.saturating_sub(1) as usize;
        let start = crate::render::column_of(line, at, self.tab_width);
        let end = crate::render::column_of(line, at + len, self.tab_width);
        self.hscroll = if end <= room {
            0
        } else {
            start.saturating_sub(room / 3)
        };
    }

    /// Scrolls the right side so that `line` (from 0) is at the anchor, or
    /// the row of it with column `col`, and marks it until the view moves.
    pub fn goto_line(&mut self, line: usize, col: usize) {
        let side = self.single().unwrap_or(Side::Right);
        let Some(v) = self.view() else { return };
        if line >= v.lines(side).len() {
            return self.say("That line is not shown: the file cannot be shown as text");
        }
        self.put(side, (line, col), self.geom.anchor());
        self.nav = None;
        self.mark = Some(Mark {
            side,
            line,
            col,
            top: self.top,
        });
    }
}
