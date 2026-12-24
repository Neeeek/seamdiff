//! A folder selected in the tree: while the keys go to the tree, it is what
//! the screen is about, in place of the file opened last.

use super::{App, Focus};
use crate::git::FileStatus;

impl App {
    /// The folder on screen: the one selected, while the keys go to the tree.
    pub fn shown_folder(&self) -> Option<&str> {
        if self.focused() != Focus::Tree {
            return None;
        }
        self.pane().selected_folder()
    }

    /// The changed files in the folder `dir`, at any depth.
    pub(super) fn changed_in(&self, dir: &str) -> impl Iterator<Item = usize> {
        (0..self.changed).filter(move |&i| is_in(&self.files[i].path, dir))
    }

    /// How many files of each kind have changed in the folder `dir`, and how
    /// many of all are viewed.
    pub fn folder_changes(&self, dir: &str) -> (Vec<(FileStatus, usize)>, usize) {
        let mut kinds: Vec<(FileStatus, usize)> = Vec::new();
        let mut viewed = 0;
        for f in self.changed_in(dir).map(|i| &self.files[i]) {
            match kinds.iter_mut().find(|(s, _)| *s == f.status) {
                Some((_, n)) => *n += 1,
                None => kinds.push((f.status, 1)),
            }
            viewed += usize::from(self.is_viewed(&f.path));
        }
        // The most first; the tree's order among equals.
        kinds.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        (kinds, viewed)
    }

    /// Selects the folder `dir` in the side panel, if its tree has it.
    pub(super) fn select_folder(&mut self, dir: &str) -> bool {
        let Some(row) = self.pane_mut().tree.reveal_folder(dir) else {
            return false;
        };
        self.pane_mut().sel = row;
        self.keep_tree_selection_visible();
        true
    }

    /// Gives the keys to the diff: the file opened last is on screen, and
    /// the selection goes from a folder back to it.
    pub(super) fn focus_diff(&mut self) {
        self.focus = Focus::Diff;
        if self.pane().selected_folder().is_some() {
            self.reveal_current();
        }
    }
}

/// Whether `path` is in the folder `dir`, at any depth.
pub(super) fn is_in(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir).is_some_and(|p| p.starts_with('/'))
}
