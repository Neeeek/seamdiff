//! Going back to where a review was left the last time.

use std::path::PathBuf;
use std::time::Duration;

use super::{App, Focus, TreeMode};
use crate::git::{ChangedFile, FileStatus};
use crate::memory::{Memory, Panel, Place, hash};
use crate::render::files;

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
            self.saved = None;
            self.saved_panel = memory.panel().unwrap_or_default();
            self.memory = Some(memory);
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

    /// How the side panel is now.
    fn panel(&self) -> Panel {
        let was = &self.saved_panel;
        let (project_open, project_closed) = match &self.project {
            Some(p) => (
                p.pane.tree.folders(|n| n.expanded && !n.marked),
                p.pane.tree.folders(|n| !n.expanded && n.marked),
            ),
            // Not listed this time.
            None => (was.project_open.clone(), was.project_closed.clone()),
        };
        Panel {
            project: self.mode == TreeMode::Project,
            shown: self.tree_asked.then_some(self.show_tree),
            closed: self.changes.tree.folders(|n| !n.expanded),
            project_open,
            project_closed,
        }
    }

    /// Whether the place, or how the side panel is, differs from what was
    /// last saved.
    pub fn has_moved(&self) -> bool {
        self.memory.is_some() && (self.new_place().is_some() || self.panel() != self.saved_panel)
    }

    /// The place, if it is another than the one last saved.
    fn new_place(&self) -> Option<Place> {
        self.place().filter(|p| self.saved.as_ref() != Some(p))
    }

    pub fn save_place(&mut self) {
        let Some(m) = &self.memory else { return };
        if let Some(p) = self.new_place() {
            m.save(&p);
            self.saved = Some(p);
        }
        let panel = self.panel();
        if panel != self.saved_panel {
            m.save_panel(&panel);
            self.saved_panel = panel;
        }
    }

    /// Goes to where the review was left, once it has started: the same
    /// file, whether or not it still has changes, and the same tree. A file
    /// that is no longer there leaves it at the first one.
    pub fn resume(&mut self) {
        let Some(m) = &self.memory else { return };
        let (place, panel) = (m.load(), m.panel());
        let start = self.place();
        let project = match &panel {
            Some(p) => p.project,
            // Left by a version that did not keep the panel.
            None => place.as_ref().is_some_and(|p| p.unchanged),
        };
        self.restore_panel(project);
        // Only then the file in the tree, whichever it is now: the one the
        // review started with would open its folders.
        let there = place.as_ref().is_some_and(|p| self.go_to(p));
        self.reveal_current();
        let Some(p) = place else {
            if project && !self.focus_asked {
                self.focus = Focus::Tree;
            }
            return;
        };
        if there && self.place().map(|now| (now.path, now.top)) != start.map(|s| (s.path, s.top)) {
            // Said on opening, just before.
            let before = self.flash.take().map(|said| format!("{said}. "));
            let msg = before.unwrap_or_default() + &self.back_at(&p.path);
            self.say_for(msg, Duration::from_secs(4));
        }
        if !self.focus_asked {
            self.focus = p.focus;
            self.keep_file_on_screen();
        }
    }

    /// Says which file is on screen again, last seen at `path`, and that
    /// there are changes when it has none.
    fn back_at(&self, path: &str) -> String {
        let Some(f) = self.file() else {
            return String::new();
        };
        let mut msg = format!("Back where you left off: {}", f.path);
        if f.path != path {
            msg += &format!(", moved from {path}");
        }
        if f.status == FileStatus::Unchanged && self.changed > 0 {
            let it = if self.changed == 1 { "it" } else { "them" };
            msg += &format!(". {} changed: n and N go to {it}", files(self.changed));
        }
        msg
    }

    /// Shows the side panel as it was left, with the tree of every file if
    /// `project`.
    fn restore_panel(&mut self, project: bool) {
        let closed = std::mem::take(&mut self.saved_panel.closed);
        self.changes.tree.close(&closed);
        self.saved_panel.closed = closed;
        if project && self.load_project() {
            self.mode = TreeMode::Project;
        }
        // The tree of the changes has nothing to show when there are none.
        let empty = self.mode == TreeMode::Changes && self.changed == 0;
        if let Some(shown) = self.saved_panel.shown.filter(|shown| !(*shown && empty)) {
            self.show_tree = shown;
            self.tree_asked = true;
        }
        self.relayout();
    }

    /// Gives the keys to the diff when the tree on screen does not have the
    /// file, one without changes in the tree of the changes: with the keys
    /// there, the screen would be about what is selected in it.
    pub(super) fn keep_file_on_screen(&mut self) {
        if self.mode == TreeMode::Changes
            && self
                .file()
                .is_some_and(|f| f.status == FileStatus::Unchanged)
        {
            self.focus = Focus::Diff;
        }
    }

    /// Where the file seen at `path` is now: there, with changes or
    /// without, or where one of the changes moved it.
    pub(super) fn now_at(&mut self, path: &str) -> Option<String> {
        if self.by_path.contains_key(path) {
            return Some(path.to_string());
        }
        let moved = |f: &&ChangedFile| f.status == FileStatus::Renamed && f.old_path == path;
        if let Some(f) = self.files[..self.changed].iter().find(moved) {
            return Some(f.path.clone());
        }
        let there = self.load_project()
            && self
                .project
                .as_ref()
                .is_some_and(|p| p.paths.binary_search_by(|p| p.as_str().cmp(path)).is_ok());
        there.then(|| path.to_string())
    }

    fn go_to(&mut self, p: &Place) -> bool {
        let Some(path) = self.now_at(&p.path) else {
            return false;
        };
        self.open_path(&path);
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
