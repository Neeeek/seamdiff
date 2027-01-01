//! The file trees: of the changed files, and of the whole project.
//! Directories that hold a single directory are joined into one row
//! (`src/main/java`) to keep deep paths short.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use crate::git::ChangedFile;

#[derive(Debug)]
pub struct Node {
    pub name: String,
    /// The whole path from the root, for a folder the last one joined.
    pub path: String,
    pub depth: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// Index into the file list for leaves.
    pub file: Option<usize>,
    pub expanded: bool,
    /// A folder with something in it to point out (changes, in the
    /// project tree).
    pub marked: bool,
}

#[derive(Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    roots: Vec<usize>,
    /// Visible nodes, top to bottom.
    pub rows: Vec<usize>,
    /// File indices in display order (for next / previous file).
    pub order: Vec<usize>,
}

/// A tree as shown in the side panel: the selected row and the first row
/// on screen.
#[derive(Debug, Default)]
pub struct TreePane {
    pub tree: Tree,
    pub sel: usize,
    pub scroll: usize,
}

impl TreePane {
    pub fn new(tree: Tree) -> TreePane {
        TreePane {
            tree,
            sel: 0,
            scroll: 0,
        }
    }

    /// Scrolls so that the selected row is among the `height` on screen.
    pub fn keep_visible(&mut self, height: usize) {
        let h = height.max(1);
        if self.sel < self.scroll {
            self.scroll = self.sel;
        } else if self.sel >= self.scroll + h {
            self.scroll = self.sel + 1 - h;
        }
    }

    /// Scrolls by `delta` rows, keeping `height` rows filled when it can.
    pub fn scroll_by(&mut self, delta: isize, height: usize) {
        let max = self.tree.rows.len().saturating_sub(height);
        self.scroll = (self.scroll as isize + delta).clamp(0, max as isize) as usize;
    }

    /// The path of the selected row, if it is a folder.
    pub fn selected_folder(&self) -> Option<&str> {
        let node = &self.tree.nodes[*self.tree.rows.get(self.sel)?];
        node.file.is_none().then_some(node.path.as_str())
    }

    /// Whether the selected row is a folder that is open.
    pub fn selected_is_open(&self) -> bool {
        self.tree.is_dir(self.sel)
            && self
                .tree
                .rows
                .get(self.sel)
                .is_some_and(|&id| self.tree.nodes[id].expanded)
    }

    /// Opens a closed folder or closes an open one.
    pub fn toggle(&mut self, row: usize) {
        if let Some(&id) = self.tree.rows.get(row) {
            let open = self.tree.nodes[id].expanded;
            self.tree.set_expanded(row, !open);
        }
    }
}

struct Rule<'a> {
    marked: &'a dyn Fn(&str) -> bool,
    open: &'a dyn Fn(&str, bool) -> bool,
}

/// Which of two paths a tree shows first: on each level folders before
/// files, then by name as `sort_key` orders them.
pub fn tree_order(a: &str, b: &str) -> Ordering {
    let (mut pa, mut pb) = (a.split('/').peekable(), b.split('/').peekable());
    loop {
        match (pa.next(), pb.next()) {
            (Some(x), Some(y)) => {
                let x_dir = pa.peek().is_some();
                let y_dir = pb.peek().is_some();
                if x == y && x_dir && y_dir {
                    continue;
                }
                return match (x_dir, y_dir) {
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    _ => sort_key(x).cmp(&sort_key(y)),
                };
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<(String, usize)>,
}

fn sort_key(s: &str) -> (String, String) {
    (s.to_lowercase(), s.to_string())
}

impl Tree {
    /// The tree of the changed files, every folder open.
    pub fn build(files: &[ChangedFile]) -> Tree {
        Tree::from_paths(
            files.iter().map(|f| f.path.as_str()),
            |_| false,
            |_, _| true,
        )
    }

    /// A tree of `paths`; a leaf holds the index of its path. `marked`
    /// says which folders to point out, `open` (given the folder's path and
    /// whether it is marked) which ones start open.
    pub fn from_paths<'a>(
        paths: impl IntoIterator<Item = &'a str>,
        marked: impl Fn(&str) -> bool,
        open: impl Fn(&str, bool) -> bool,
    ) -> Tree {
        let mut root = Dir::default();
        for (i, path) in paths.into_iter().enumerate() {
            let mut parts: Vec<&str> = path.split('/').collect();
            let name = parts.pop().unwrap_or_default().to_string();
            let mut dir = &mut root;
            for p in parts {
                dir = dir.dirs.entry(p.to_string()).or_default();
            }
            dir.files.push((name, i));
        }
        let mut t = Tree::default();
        let rule = Rule {
            marked: &marked,
            open: &open,
        };
        let roots = t.add_dir(&root, None, 0, "", &rule);
        t.roots = roots;
        let mut order = Vec::new();
        for &r in &t.roots.clone() {
            t.collect_files(r, &mut order);
        }
        t.order = order;
        t.refresh();
        t
    }

    fn add_dir(
        &mut self,
        dir: &Dir,
        parent: Option<usize>,
        depth: usize,
        prefix: &str,
        rule: &Rule,
    ) -> Vec<usize> {
        let mut ids = Vec::new();
        let mut dirs: Vec<(&String, &Dir)> = dir.dirs.iter().collect();
        dirs.sort_by_key(|(n, _)| sort_key(n));
        for (name, sub) in dirs {
            // Join chains of single directories.
            let mut name = name.clone();
            let mut sub = sub;
            while sub.files.is_empty() && sub.dirs.len() == 1 {
                let (n, s) = sub.dirs.iter().next().unwrap();
                name = format!("{name}/{n}");
                sub = s;
            }
            let path = format!("{prefix}{name}");
            let marked = (rule.marked)(&path);
            let id = self.nodes.len();
            self.nodes.push(Node {
                name,
                depth,
                parent,
                children: Vec::new(),
                file: None,
                expanded: (rule.open)(&path, marked),
                marked,
                path: path.clone(),
            });
            let children = self.add_dir(sub, Some(id), depth + 1, &format!("{path}/"), rule);
            self.nodes[id].children = children;
            ids.push(id);
        }
        let mut files: Vec<&(String, usize)> = dir.files.iter().collect();
        files.sort_by_key(|(n, _)| sort_key(n));
        for (name, idx) in files {
            let id = self.nodes.len();
            self.nodes.push(Node {
                name: name.clone(),
                path: format!("{prefix}{name}"),
                depth,
                parent,
                children: Vec::new(),
                file: Some(*idx),
                expanded: false,
                marked: false,
            });
            ids.push(id);
        }
        ids
    }

    /// The paths of the open folders.
    pub fn open_dirs(&self) -> HashSet<String> {
        self.nodes
            .iter()
            .filter(|n| n.file.is_none() && n.expanded)
            .map(|n| n.path.clone())
            .collect()
    }

    /// The paths of all folders.
    pub fn dirs(&self) -> HashSet<String> {
        self.nodes
            .iter()
            .filter(|n| n.file.is_none())
            .map(|n| n.path.clone())
            .collect()
    }

    /// The paths of the folders that are as `wanted`, top to bottom.
    pub fn folders(&self, wanted: impl Fn(&Node) -> bool) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|n| n.file.is_none() && wanted(n))
            .map(|n| n.path.clone())
            .collect()
    }

    /// Closes the folders at the paths `dirs`, those that are there.
    pub fn close(&mut self, dirs: &[String]) {
        for n in &mut self.nodes {
            if n.file.is_none() && dirs.contains(&n.path) {
                n.expanded = false;
            }
        }
        self.refresh();
    }

    fn collect_files(&self, id: usize, out: &mut Vec<usize>) {
        let n = &self.nodes[id];
        if let Some(f) = n.file {
            out.push(f);
        }
        for &c in &n.children {
            self.collect_files(c, out);
        }
    }

    pub fn refresh(&mut self) {
        fn walk(t: &Tree, id: usize, rows: &mut Vec<usize>) {
            rows.push(id);
            let n = &t.nodes[id];
            if n.expanded {
                for &c in &n.children {
                    walk(t, c, rows);
                }
            }
        }
        let mut rows = Vec::new();
        for &r in &self.roots {
            walk(self, r, &mut rows);
        }
        self.rows = rows;
    }

    /// The visible row of a file, expanding its directories if needed.
    pub fn reveal(&mut self, file: usize) -> Option<usize> {
        let id = self.nodes.iter().position(|n| n.file == Some(file))?;
        self.reveal_node(id)
    }

    /// The visible row of the folder at `path`, expanding those it is in if
    /// needed.
    pub fn reveal_folder(&mut self, path: &str) -> Option<usize> {
        let is_it = |n: &Node| n.file.is_none() && n.path == path;
        let id = self.nodes.iter().position(is_it)?;
        self.reveal_node(id)
    }

    fn reveal_node(&mut self, id: usize) -> Option<usize> {
        let mut p = self.nodes[id].parent;
        let mut changed = false;
        while let Some(pid) = p {
            if !self.nodes[pid].expanded {
                self.nodes[pid].expanded = true;
                changed = true;
            }
            p = self.nodes[pid].parent;
        }
        if changed {
            self.refresh();
        }
        self.rows.iter().position(|&r| r == id)
    }

    pub fn is_dir(&self, row: usize) -> bool {
        self.rows
            .get(row)
            .is_some_and(|&id| self.nodes[id].file.is_none())
    }

    pub fn set_expanded(&mut self, row: usize, expanded: bool) {
        if let Some(&id) = self.rows.get(row)
            && self.nodes[id].file.is_none()
            && self.nodes[id].expanded != expanded
        {
            self.nodes[id].expanded = expanded;
            self.refresh();
        }
    }

    pub fn parent_row(&self, row: usize) -> Option<usize> {
        let id = *self.rows.get(row)?;
        let parent = self.nodes[id].parent?;
        self.rows.iter().position(|&r| r == parent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::FileStatus;

    fn f(p: &str) -> ChangedFile {
        ChangedFile {
            path: p.into(),
            old_path: p.into(),
            status: FileStatus::Modified,
        }
    }

    #[test]
    fn joins_single_directories() {
        let files = vec![
            f("src/main/java/app/A.java"),
            f("src/main/java/app/web/B.java"),
            f("build.gradle"),
        ];
        let t = Tree::build(&files);
        let names: Vec<_> = t
            .rows
            .iter()
            .map(|&r| (t.nodes[r].depth, t.nodes[r].name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                (0, "src/main/java/app"),
                (1, "web"),
                (2, "B.java"),
                (1, "A.java"),
                (0, "build.gradle")
            ]
        );
        assert_eq!(t.order, vec![1, 0, 2]);
    }

    #[test]
    fn pane_scrolls_to_the_selection() {
        let files: Vec<_> = (0..10).map(|i| f(&format!("f{i}.txt"))).collect();
        let mut p = TreePane::new(Tree::build(&files));
        p.sel = 7;
        p.keep_visible(3);
        assert_eq!(p.scroll, 5);
        p.sel = 2;
        p.keep_visible(3);
        assert_eq!(p.scroll, 2);
        p.scroll_by(100, 3);
        assert_eq!(p.scroll, 7);
        p.scroll_by(-100, 3);
        assert_eq!(p.scroll, 0);
    }

    #[test]
    fn pane_folds_a_folder() {
        let mut p = TreePane::new(Tree::build(&[f("src/a.ts"), f("src/b.ts")]));
        assert!(p.selected_is_open());
        p.toggle(0);
        assert!(!p.selected_is_open());
        assert_eq!(p.tree.rows.len(), 1);
        p.toggle(0);
        assert_eq!(p.tree.rows.len(), 3);
    }

    #[test]
    fn order_of_paths_is_the_tree_order() {
        let paths = [
            "b.txt",
            "A/z.txt",
            "a/b/c.txt",
            "a/b.txt",
            "a/a/x.txt",
            "README.md",
            "src/main.rs",
            "src/app/input.rs",
            "Src2/x.rs",
        ];
        let t = Tree::from_paths(paths, |_| false, |_, _| true);
        let shown: Vec<&str> = t.order.iter().map(|&i| paths[i]).collect();
        let mut sorted = paths.to_vec();
        sorted.sort_by(|a, b| tree_order(a, b));
        assert_eq!(shown, sorted);
    }

    #[test]
    fn marked_folders_start_open() {
        let paths = ["app/main.ts", "lib/money.ts", "lib/format/date.ts"];
        let t = Tree::from_paths(paths, |d| d == "app", |_, marked| marked);
        let rows: Vec<(&str, bool, bool)> = t
            .rows
            .iter()
            .map(|&r| {
                let n = &t.nodes[r];
                (n.path.as_str(), n.expanded, n.marked)
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("app", true, true),
                ("app/main.ts", false, false),
                ("lib", false, false)
            ]
        );
        assert_eq!(t.open_dirs(), HashSet::from(["app".to_string()]));
        assert_eq!(t.dirs().len(), 3);
    }
}
