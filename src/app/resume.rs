//! Going back to where a review was left the last time.

use std::path::PathBuf;

use super::App;
use crate::git::FileStatus;
use crate::memory::{Memory, Place, hash};

impl App {
    /// Remembers this review in `dir`. Two files (`--files`) are not.
    pub fn remember_in(&mut self, dir: Option<PathBuf>) {
        self.memory_dir = dir;
        self.find_memory();
        let changed = self.check_viewed();
        if changed > 0 {
            self.say(viewed_changed(changed));
        }
    }

    /// Finds the file of this review: of the repository, the branch checked
    /// out and what is compared.
    pub(super) fn find_memory(&mut self) {
        let (Some(dir), Some(repo), Some(asked)) = (&self.memory_dir, &self.repo, &self.asked)
        else {
            return;
        };
        let review = serde_json::json!([
            repo.root.to_string_lossy(),
            repo.current_branch(),
            asked.revs,
            asked.staged,
            self.branch,
        ])
        .to_string();
        if self.memory.as_ref().is_none_or(|m| !m.is_of(&review)) {
            let memory = Memory::new(dir, review);
            if self.branch {
                self.marks = memory.marks();
            }
            self.memory = Some(memory);
            self.saved = None;
        }
    }

    /// Where the review is now.
    fn place(&self) -> Option<Place> {
        let f = self.file()?;
        let lines = self.view()?.lines(self.master);
        let (top, _) = self.place_of(self.top);
        let telling = |i: &usize| lines[*i].contains(char::is_alphanumeric);
        let line = (top..lines.len()).find(telling).unwrap_or(top);
        Some(Place {
            path: f.path.clone(),
            unchanged: f.status == FileStatus::Unchanged,
            side: self.master,
            top,
            line,
            hash: lines.get(line).map_or(0, |l| hash(l)),
            block: self.current_block(),
            focus: self.focus,
        })
    }

    /// Whether the place is another than the one last saved.
    pub fn has_moved(&self) -> bool {
        self.memory.is_some()
            && self
                .place()
                .is_some_and(|p| self.saved.as_ref() != Some(&p))
    }

    pub fn save_place(&mut self) {
        if self.has_moved()
            && let (Some(m), Some(p)) = (&self.memory, self.place())
        {
            m.save(&p);
            self.saved = Some(p);
        }
    }

    /// Goes to where the review was left, once it has started. A file that
    /// is no longer there leaves it at the first one.
    pub fn resume(&mut self) {
        let Some(p) = self.memory.as_ref().and_then(Memory::load) else {
            return;
        };
        let start = self.place();
        if self.go_to(&p)
            && self.place().map(|now| (now.path, now.top)) != start.map(|s| (s.path, s.top))
        {
            let mut msg = format!("Back where you left off: {}", p.path);
            // Said on opening, just before.
            if let Some(said) = self.flash.take() {
                msg = format!("{said}. {msg}");
            }
            self.say(msg);
        }
        if !self.focus_asked {
            self.focus = p.focus;
        }
    }

    fn go_to(&mut self, p: &Place) -> bool {
        let is_there = self.by_path.contains_key(&p.path)
            || p.unchanged
                && self.load_project()
                && self
                    .project
                    .as_ref()
                    .is_some_and(|pr| pr.paths.binary_search(&p.path).is_ok());
        if !is_there {
            return false;
        }
        let focus = self.focus;
        self.show_file(&p.path);
        self.focus = focus;
        let side = self.single().unwrap_or(p.side);
        let Some(line) = self.view().map(|v| p.top_in(v.lines(side))) else {
            return false;
        };
        if let Some(i) = p.block {
            self.goto_block(i);
        }
        let at = (self.master, self.top, self.nav);
        self.scroll_to(side, (line, 0));
        // Still at that difference, unless it is elsewhere by now. (The row
        // may be another one of the line, where it is wrapped.)
        if p.block.is_some() && at.0 == side {
            let first = |a: &App, top| a.place_of(top).0;
            if first(self, at.1) == first(self, self.top) {
                (self.master, self.top, self.nav) = at;
            }
        }
        true
    }
}

/// Says that `n` files marked as viewed are no longer what they were.
pub(super) fn viewed_changed(n: usize) -> String {
    match n {
        1 => "1 viewed file has changed since".to_string(),
        n => format!("{n} viewed files have changed since"),
    }
}
