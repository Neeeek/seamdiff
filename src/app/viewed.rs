//! Marks on the files of a branch review already looked at (`v`). A mark is
//! for the two versions compared: when either changes, it no longer counts.

use super::{App, unpack};
use crate::git::FileStatus;

impl App {
    /// Whether the changed file at `path` is marked and still as it was.
    pub fn is_viewed(&self, path: &str) -> bool {
        self.viewed.contains(path)
    }

    pub fn viewed_count(&self) -> usize {
        self.viewed.len()
    }

    /// Compares the marked files with what they were when marked. Returns
    /// how many are among the changes but no longer the same.
    pub(super) fn check_viewed(&mut self) -> usize {
        self.viewed.clear();
        let Some(repo) = self.repo.as_ref().filter(|_| !self.marks.is_empty()) else {
            return 0;
        };
        let marked: Vec<_> = self.files[..self.changed]
            .iter()
            .filter(|f| self.marks.contains_key(&f.path))
            .collect();
        let now = repo.versions(&self.spec, &marked);
        for f in &marked {
            if now.get(&f.path).is_some_and(|v| *v == self.marks[&f.path]) {
                self.viewed.insert(f.path.clone());
            }
        }
        marked.len() - self.viewed.len()
    }

    /// `v`: marks the file on screen as viewed and goes to the next one that
    /// is not, or takes the mark off.
    pub(super) fn toggle_viewed(&mut self) {
        if !self.branch {
            return self.say("Files are marked as viewed in a branch review (--branch)");
        }
        let (Some(repo), Some(f)) = (&self.repo, self.file().cloned()) else {
            return;
        };
        if f.status == FileStatus::Unchanged {
            return self.say("Only changed files are marked as viewed");
        }
        let path = f.path.clone();
        if self.viewed.contains(&path) {
            self.viewed.remove(&path);
            self.marks.remove(&path);
            self.save_marks();
            return self.say("No longer marked as viewed");
        }
        let Some(version) = repo.versions(&self.spec, &[&f]).remove(&path) else {
            return self.say("This one cannot be marked as viewed");
        };
        // What is marked is what was on screen, not what an agent has
        // written since.
        if !self.is_as_on_disk() {
            if let Err(e) = self.reload() {
                return self.say(e.to_string());
            }
            return self.say("The file has changed since it was opened: reloaded, not marked");
        }
        self.marks.insert(path.clone(), version);
        self.viewed.insert(path);
        self.save_marks();
        let (n, all) = (self.viewed.len(), self.changed);
        match self.next_not_viewed() {
            Some(next) => {
                self.open(next);
                self.say(format!("Viewed {n} of {all}"));
            }
            None => self.say(format!("Viewed all {all}: v takes the mark off")),
        }
    }

    /// Whether the right side on screen is what the file holds now.
    fn is_as_on_disk(&self) -> bool {
        let (Some(f), Some(v)) = (self.file(), self.view()) else {
            return false;
        };
        if !f.status.has_right() {
            return true;
        }
        let (lines, note) = unpack(self.read(&self.spec.right, &f.path));
        lines == *v.right && note == v.right_note
    }

    /// The next file in the tree without a mark, from the top again after
    /// the last.
    fn next_not_viewed(&self) -> Option<usize> {
        let order = &self.changes.tree.order;
        let here = order.iter().position(|&i| Some(i) == self.current)?;
        let (before, after) = order.split_at(here);
        after
            .iter()
            .chain(before)
            .copied()
            .find(|&i| !self.is_viewed(&self.files[i].path))
    }

    fn save_marks(&self) {
        if let Some(m) = &self.memory {
            m.save_marks(&self.marks);
        }
    }
}
