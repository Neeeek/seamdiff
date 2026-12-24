//! Marks on the files of a branch review already looked at (`v`). A mark is
//! for the two versions compared: when either changes, it no longer counts.

use super::{App, Focus, unpack};
use crate::git::{ChangedFile, FileStatus};
use crate::render::files;

impl App {
    /// Whether the changed file at `path` is marked and still as it was.
    pub fn is_viewed(&self, path: &str) -> bool {
        self.viewed.contains(path)
    }

    pub fn viewed_count(&self) -> usize {
        self.viewed.len()
    }

    /// Whether there are changes in the folder `dir` and all are viewed.
    pub fn is_folder_viewed(&self, dir: &str) -> bool {
        if self.viewed.is_empty() {
            return false;
        }
        let mut inside = self.changed_in(dir).peekable();
        inside.peek().is_some() && inside.all(|i| self.is_viewed(&self.files[i].path))
    }

    /// The changed files in the folder `dir`, at any depth.
    fn changed_in(&self, dir: &str) -> impl Iterator<Item = usize> {
        (0..self.changed).filter(move |&i| is_in(&self.files[i].path, dir))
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

    /// `v`: marks the file on screen as viewed, or every one in the folder
    /// selected in the tree, and goes to the next one that is not; or takes
    /// the mark off.
    pub(super) fn toggle_viewed(&mut self) {
        if !self.branch {
            return self.say("Files are marked as viewed in a branch review (--branch)");
        }
        if self.focused() == Focus::Tree
            && let Some(dir) = self.pane().selected_folder().map(str::to_string)
        {
            return self.toggle_folder_viewed(&dir);
        }
        let (Some(repo), Some(idx), Some(f)) = (&self.repo, self.current, self.file().cloned())
        else {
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
        if !self.is_as_on_disk(idx) {
            if let Err(e) = self.reload() {
                return self.say(e.to_string());
            }
            return self.say("The file has changed since it was opened: reloaded, not marked");
        }
        self.marks.insert(path.clone(), version);
        self.viewed.insert(path);
        self.save_marks();
        let (n, all) = (self.viewed.len(), self.changed);
        match self.next_not_viewed(|i| i == idx) {
            Some(next) => {
                self.open(next);
                self.say(format!("Viewed {n} of {all}"));
            }
            None => self.say(format!("Viewed all {all}: v takes the mark off")),
        }
    }

    /// Marks the changed files in the folder `dir` that are not yet, or
    /// takes the marks off when all are.
    fn toggle_folder_viewed(&mut self, dir: &str) {
        let Some(repo) = &self.repo else { return };
        let inside: Vec<usize> = self.changed_in(dir).collect();
        if inside.is_empty() {
            return self.say(format!("Nothing has changed in {dir}"));
        }
        let left: Vec<usize> = inside
            .iter()
            .copied()
            .filter(|&i| !self.is_viewed(&self.files[i].path))
            .collect();
        if left.is_empty() {
            for &i in &inside {
                let path = &self.files[i].path;
                self.viewed.remove(path);
                self.marks.remove(path);
            }
            self.save_marks();
            let n = files(inside.len());
            return self.say(format!("No longer marked as viewed: {n} in {dir}"));
        }
        let asked: Vec<&ChangedFile> = left.iter().map(|&i| &self.files[i]).collect();
        let mut versions = repo.versions(&self.spec, &asked);
        let (mut marked, mut written, mut cannot) = (0, 0, 0);
        for i in left {
            let path = self.files[i].path.clone();
            let Some(version) = versions.remove(&path) else {
                cannot += 1;
                continue;
            };
            // One that was opened is marked as it was shown; the others as
            // they are now.
            if self.views.contains_key(&i) && !self.is_as_on_disk(i) {
                written += 1;
                continue;
            }
            self.marks.insert(path.clone(), version);
            self.viewed.insert(path);
            marked += 1;
        }
        if marked > 0 {
            self.save_marks();
        }
        if written > 0
            && let Err(e) = self.reload()
        {
            return self.say(e.to_string());
        }
        let mut msg = Vec::new();
        if marked > 0 {
            let (n, all) = (self.viewed.len(), self.changed);
            msg.push(format!("Viewed {} in {dir}, {n} of {all}", files(marked)));
        }
        if written > 0 {
            let n = files(written);
            msg.push(format!("Changed since opened: {n}, reloaded, not marked"));
        }
        if cannot > 0 {
            msg.push(format!("Cannot be marked as viewed: {}", files(cannot)));
        }
        if marked + written > 0
            && let Some(next) = self.next_not_viewed(|i| is_in(&self.files[i].path, dir))
        {
            self.open(next);
        }
        self.say(msg.join(". "));
    }

    /// `n` and `N` past the differences of a file: opens the nearest file
    /// after it (`dir` > 0), or before it at its last difference, that is
    /// not viewed; the nearest one when all are.
    pub(super) fn step_to_not_viewed(&mut self, dir: isize) {
        let all = self.viewed.len() >= self.changed;
        let left = |app: &App, dir| -> Vec<usize> {
            let mut files = app.files_from_here(dir);
            files.retain(|&i| all || !app.is_viewed(&app.files[i].path));
            files
        };
        if let Some(&idx) = left(self, dir).first() {
            self.open(idx);
            if dir < 0 {
                self.goto_block(self.block_count().saturating_sub(1));
            }
            return;
        }
        if all || self.viewed.is_empty() {
            return self.say_no_more(dir);
        }
        let (here, there) = match dir > 0 {
            true => ("below", "above"),
            false => ("above", "below"),
        };
        self.say(match left(self, -dir).len() {
            0 => "All the other files are viewed".to_string(),
            n => format!("Nothing left {here}, {n} not viewed {there}"),
        });
    }

    /// Whether the right side of an opened file is what it holds now.
    fn is_as_on_disk(&self, idx: usize) -> bool {
        let (f, Some(v)) = (&self.files[idx], self.views.get(&idx)) else {
            return false;
        };
        if !f.status.has_right() {
            return true;
        }
        let (lines, note) = unpack(self.read(&self.spec.right, &f.path));
        lines == *v.right && note == v.right_note
    }

    /// The next file in the tree without a mark from the first that is
    /// `here`, from the top again after the last.
    fn next_not_viewed(&self, here: impl Fn(usize) -> bool) -> Option<usize> {
        let order = &self.changes.tree.order;
        let here = order.iter().position(|&i| here(i)).unwrap_or(0);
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

/// Whether `path` is in the folder `dir`, at any depth.
fn is_in(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir).is_some_and(|p| p.starts_with('/'))
}
