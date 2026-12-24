//! The project tree: every file of the project, to read the ones around the
//! changes as well.

use std::cmp::Ordering;
use std::collections::HashSet;

use super::{App, Focus};
use crate::git::{ChangedFile, FileStatus};
use crate::tree::{Tree, TreePane, tree_order};

/// How many unchanged files keep their lines and highlighting; one opened
/// before that is read again.
const KEEP_PLAIN: usize = 12;

/// Which tree the side panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeMode {
    Changes,
    Project,
}

/// Every file of the project and their tree; a leaf holds the index of its
/// path in `paths`.
pub struct Project {
    /// Sorted, each once.
    pub paths: Vec<String>,
    pub pane: TreePane,
}

/// The folders above `path`: `a`, `a/b` for `a/b/c.txt`.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(i, _)| &path[..i])
}

impl App {
    /// The project tree of `paths` and the changed files: the folders with
    /// changes in them are pointed out. They start open, unless `before`
    /// (the folders an earlier tree had, and the open ones) knew the folder.
    fn project_of(
        &self,
        mut paths: Vec<String>,
        before: Option<(HashSet<String>, HashSet<String>)>,
    ) -> Project {
        let changed = &self.files[..self.changed];
        paths.extend(changed.iter().map(|f| f.path.clone()));
        paths.sort();
        paths.dedup();
        let hot: HashSet<&str> = changed.iter().flat_map(|f| ancestors(&f.path)).collect();
        let tree = Tree::from_paths(
            paths.iter().map(String::as_str),
            |dir| hot.contains(dir),
            |dir, marked| match &before {
                Some((known, open)) if known.contains(dir) => open.contains(dir),
                _ => marked,
            },
        );
        Project {
            paths,
            pane: TreePane::new(tree),
        }
    }

    /// Lists the files of the project, once; says why when it cannot.
    pub(super) fn load_project(&mut self) -> bool {
        if self.project.is_some() {
            return true;
        }
        let Some(repo) = &self.repo else {
            self.say("These files are not in a repository: there is no project to show");
            return false;
        };
        match repo.all_files(&self.spec.right, self.spec.include_untracked) {
            Ok(paths) => {
                self.project = Some(self.project_of(paths, None));
                true
            }
            Err(e) => {
                self.say(e.to_string());
                false
            }
        }
    }

    /// Lists the project's files again after a reload, keeping the folders
    /// that were open and the place in the tree.
    pub(super) fn reload_project(&mut self) {
        let Some(old) = self.project.take() else {
            return;
        };
        let Some(repo) = &self.repo else { return };
        match repo.all_files(&self.spec.right, self.spec.include_untracked) {
            Ok(paths) => {
                let before = (old.pane.tree.dirs(), old.pane.tree.open_dirs());
                let mut p = self.project_of(paths, Some(before));
                p.pane.sel = old.pane.sel.min(p.pane.tree.rows.len().saturating_sub(1));
                p.pane.scroll = old.pane.scroll;
                self.project = Some(p);
            }
            Err(e) => {
                self.mode = TreeMode::Changes;
                self.say(e.to_string());
            }
        }
    }

    /// Switches the side panel between the changed files and every file of
    /// the project, showing the panel if it was hidden.
    pub fn toggle_project(&mut self) {
        let to = match self.mode {
            TreeMode::Changes => TreeMode::Project,
            TreeMode::Project => TreeMode::Changes,
        };
        if to == TreeMode::Project && !self.load_project() {
            return;
        }
        let folder = self.shown_folder().map(str::to_string);
        self.mode = to;
        self.show_tree = true;
        self.tree_hidden_for_one = false;
        self.relayout();
        if !self.tree_width_visible() {
            self.focus_diff();
            return self.say("The screen is too narrow for the tree");
        }
        if to == TreeMode::Project {
            self.focus = Focus::Tree;
        }
        // The folder on screen stays, where the other tree has it too.
        if !folder.is_some_and(|dir| self.select_folder(&dir)) {
            self.reveal_current();
        }
    }

    /// Selects the file on screen in the side panel, opening its folders.
    pub(super) fn reveal_current(&mut self) {
        let Some(idx) = self.current else { return };
        let leaf = match self.shown_project() {
            Some(p) => p.paths.binary_search(&self.files[idx].path).ok(),
            None => Some(idx),
        };
        if let Some(leaf) = leaf
            && let Some(row) = self.pane_mut().tree.reveal(leaf)
        {
            self.pane_mut().sel = row;
            self.keep_tree_selection_visible();
        }
    }

    /// The path of a leaf of the side panel's tree.
    pub fn leaf_path(&self, leaf: usize) -> &str {
        match self.shown_project() {
            Some(p) => &p.paths[leaf],
            None => &self.files[leaf].path,
        }
    }

    /// The file at `path` if it changed or was opened.
    pub fn file_at(&self, path: &str) -> Option<&ChangedFile> {
        self.by_path.get(path).map(|&i| &self.files[i])
    }

    /// Opens the file of a leaf of the side panel's tree.
    pub(super) fn open_leaf(&mut self, leaf: usize) {
        let path = self.leaf_path(leaf).to_string();
        self.open_path(&path);
    }

    /// Opens the file at `path`: a changed one as a comparison, any other
    /// alone, to be read.
    pub fn open_path(&mut self, path: &str) {
        if self.file().is_some_and(|f| f.path == path) {
            return;
        }
        let idx = match self.by_path.get(path) {
            Some(&i) => i,
            None => {
                let i = self.files.len();
                self.files.push(ChangedFile {
                    path: path.to_string(),
                    old_path: path.to_string(),
                    status: FileStatus::Unchanged,
                });
                self.by_path.insert(path.to_string(), i);
                i
            }
        };
        self.open(idx);
        if idx >= self.changed {
            self.keep_plain(idx);
        }
    }

    /// Remembers that an unchanged file was opened and lets go of the lines
    /// of the one opened longest ago, past `KEEP_PLAIN`.
    fn keep_plain(&mut self, idx: usize) {
        self.recent_plain.retain(|&i| i != idx);
        self.recent_plain.push_back(idx);
        while self.recent_plain.len() > KEEP_PLAIN {
            if let Some(old) = self.recent_plain.pop_front()
                && Some(old) != self.current
            {
                self.views.remove(&old);
            }
        }
    }

    /// The changed file the tree shows next after `path` (`dir` > 0) or
    /// before it.
    pub(super) fn changed_near(&self, path: &str, dir: isize) -> Option<usize> {
        let order = &self.changes.tree.order;
        let after = |&&i: &&usize| tree_order(&self.files[i].path, path) == Ordering::Greater;
        let before = |&&i: &&usize| tree_order(&self.files[i].path, path) == Ordering::Less;
        if dir > 0 {
            order.iter().find(after).copied()
        } else {
            order.iter().rev().find(before).copied()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_above() {
        assert_eq!(ancestors("a/b/c.txt").collect::<Vec<_>>(), ["a", "a/b"]);
        assert_eq!(ancestors("c.txt").count(), 0);
    }
}
