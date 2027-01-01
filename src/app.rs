//! Viewer state: the file list, the loaded comparison, scrolling and input.

mod find;
#[cfg(test)]
mod flows;
mod folder;
mod input;
mod project;
mod resume;
mod search;
mod viewed;
mod wrapping;

use folder::is_in;
use project::Project;
pub use project::TreeMode;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::Event;
use ratatui::layout::{Position, Rect};

use crate::git::{self, ChangedFile, Content, FileStatus, Repo, Source, Spec};
use crate::highlight::{self, Highlighted};
use crate::memory::{Memory, Panel, Place};
use crate::model::{Block, LineMap, Side, compute_blocks};
use crate::tree::{Tree, TreePane, tree_order};
use crate::wrap::Rows;

pub const NO_BLOCK: u32 = u32::MAX;

pub enum Msg {
    Input(Event),
    /// Work done in the background, for the review with this id: one left for
    /// the repository list may still have had some under way.
    Highlight(u64, highlight::Done),
    /// A `--fetch` finished: the ref it updated, or why it could not.
    Fetched(u64, Result<git::Fetched, String>),
    /// A text search finished: the review, the search, what it found.
    Grepped(u64, u64, Result<git::Grep, String>),
}

/// What a trial merge with the base fetched found.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflicts {
    /// The base, such as `origin/main`.
    pub base: String,
    /// The files that would conflict; none where it merges cleanly.
    pub files: HashSet<String>,
    /// The paths here those conflicts involve (see `git::Trial::here`).
    pub here: HashSet<String>,
}

impl Conflicts {
    fn of(base: String, t: git::Trial) -> Conflicts {
        Conflicts {
            base,
            files: t.files.into_iter().collect(),
            here: t.here.into_iter().collect(),
        }
    }

    /// Whether `path`, or a folder it is in, is caught in a conflict.
    fn involve(&self, path: &str) -> bool {
        let mut p = path;
        loop {
            if self.here.contains(p) {
                return true;
            }
            match p.rfind('/') {
                Some(i) => p = &p[..i],
                None => return false,
            }
        }
    }
}

/// Fetching the base of a `--branch` review from origin.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetch {
    Idle,
    Running,
    /// The last fetch failed: the review uses the local base.
    Failed(String),
}

/// The loaded comparison of one file.
pub struct FileView {
    pub left: Arc<Vec<String>>,
    pub right: Arc<Vec<String>>,
    /// Shown instead of the text: "Binary file", "File is too large", …
    pub left_note: Option<String>,
    pub right_note: Option<String>,
    pub blocks: Vec<Block>,
    /// Block index per line, or NO_BLOCK.
    pub line_block_l: Vec<u32>,
    pub line_block_r: Vec<u32>,
    /// The rows the lines of each side take on screen.
    pub rows_l: Rows,
    pub rows_r: Rows,
    /// The columns and the tab width the lines are wrapped to, if they are.
    wrapped_to: Option<(usize, usize)>,
    /// From the rows of one side to those of the other.
    pub map: LineMap,
    pub hl_l: Option<Highlighted>,
    pub hl_r: Option<Highlighted>,
    /// Highlighting jobs sent for this file and not answered yet.
    pub hl_pending: u8,
    ignore_ws: bool,
    /// An unchanged file, shown to be read: nothing to compare.
    pub plain: bool,
    /// What differs besides the lines shown: the mode, the kind of file,
    /// the line endings or the newline at the end.
    pub differs: Option<String>,
}

impl FileView {
    pub fn lines(&self, side: Side) -> &[String] {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    pub fn line_block(&self, side: Side) -> &[u32] {
        match side {
            Side::Left => &self.line_block_l,
            Side::Right => &self.line_block_r,
        }
    }

    pub fn rows(&self, side: Side) -> &Rows {
        match side {
            Side::Left => &self.rows_l,
            Side::Right => &self.rows_r,
        }
    }

    /// The rows a difference covers on one side.
    pub fn block_rows(&self, b: &Block, side: Side) -> Range<usize> {
        let (start, end) = match side {
            Side::Left => (b.l1, b.l2),
            Side::Right => (b.r1, b.r2),
        };
        self.rows(side).first(start)..self.rows(side).first(end)
    }

    pub fn highlight(&self, side: Side) -> Option<&Highlighted> {
        match side {
            Side::Left => self.hl_l.as_ref(),
            Side::Right => self.hl_r.as_ref(),
        }
    }

    fn rebuild(&mut self, ignore_ws: bool) {
        let comparable = !self.plain && self.left_note.is_none() && self.right_note.is_none();
        self.blocks = if comparable {
            compute_blocks(&self.left, &self.right, ignore_ws)
        } else {
            Vec::new()
        };
        self.line_block_l = vec![NO_BLOCK; self.left.len()];
        self.line_block_r = vec![NO_BLOCK; self.right.len()];
        for (i, b) in self.blocks.iter().enumerate() {
            self.line_block_l[b.l1..b.l2].fill(i as u32);
            self.line_block_r[b.r1..b.r2].fill(i as u32);
        }
        self.map = LineMap::new(&self.blocks, &self.rows_l, &self.rows_r);
        self.ignore_ws = ignore_ws;
    }
}

/// What is drawn over the review and takes the keys first; one at a time.
#[derive(Debug, Default)]
pub enum Overlay {
    #[default]
    None,
    /// The list of keys, scrolled by this many rows.
    Help(usize),
    Finder(crate::finder::Finder),
    Search(search::Search),
}

/// A line a search went to, marked until the view moves: in the file on
/// screen (opening another one forgets it), at the scroll it was shown at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub side: Side,
    pub line: usize,
    /// The column of the text found, which tells the row of a wrapped line.
    pub col: usize,
    pub top: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Tree,
    Diff,
}

impl Focus {
    /// A focus as given in an option or a setting.
    pub fn parse(s: &str) -> Option<Focus> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tree" => Some(Focus::Tree),
            "diff" => Some(Focus::Diff),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Focus::Tree => "tree",
            Focus::Diff => "diff",
        }
    }
}

/// Screen areas from the last layout, for mouse hits and scroll limits.
#[derive(Clone, Copy, Debug, Default)]
pub struct Geometry {
    pub area: Rect,
    pub toolbar: Rect,
    pub tree: Rect,
    pub left_code: Rect,
    pub left_nums: Rect,
    pub conn: Rect,
    pub right_nums: Rect,
    pub right_code: Rect,
    pub scrollbar: Rect,
    pub body_h: u16,
    pub btn_prev_diff: Rect,
    pub btn_next_diff: Rect,
    pub btn_prev_file: Rect,
    pub btn_next_file: Rect,
}

impl Geometry {
    /// `single`: the one side a new or deleted file has, shown across the
    /// whole width; the other side and the connector get no room.
    pub fn compute(area: Rect, show_tree: bool, nums_w: u16, single: Option<Side>) -> Geometry {
        let mut g = Geometry {
            area,
            ..Default::default()
        };
        let (x, y, w, h) = (area.x, area.y, area.width, area.height);
        g.toolbar = Rect::new(x, y, w, 1.min(h));
        let body_y = y + 2.min(h);
        let body_h = h.saturating_sub(3);
        g.body_h = body_h;
        let tree_w = if show_tree && w >= 70 {
            (u32::from(w) * 22 / 100).clamp(24, 48) as u16
        } else {
            0
        };
        if tree_w > 0 {
            g.tree = Rect::new(x, body_y, tree_w, body_h);
        }
        let dx = x + tree_w + u16::from(tree_w > 0);
        let dw = w.saturating_sub(dx - x);
        g.scrollbar = Rect::new((dx + dw).saturating_sub(1), body_y, 1.min(dw), body_h);
        let cw = dw.saturating_sub(1);
        if let Some(side) = single {
            let nums_w = nums_w.min(cw);
            let nums = Rect::new(dx, body_y, nums_w, body_h);
            let code = Rect::new(dx + nums_w, body_y, cw - nums_w, body_h);
            let none = Rect::new(dx, body_y, 0, body_h);
            g.conn = none;
            (g.left_nums, g.left_code, g.right_nums, g.right_code) = match side {
                Side::Left => (nums, code, none, none),
                Side::Right => (none, none, nums, code),
            };
            return g;
        }
        let conn_w = if cw >= 120 {
            6
        } else if cw >= 70 {
            4
        } else {
            2
        };
        let side_w = cw.saturating_sub(conn_w) / 2;
        let right_w = cw.saturating_sub(conn_w).saturating_sub(side_w);
        let nums_w = nums_w.min(side_w);
        g.left_code = Rect::new(dx, body_y, side_w - nums_w, body_h);
        g.left_nums = Rect::new(dx + side_w - nums_w, body_y, nums_w, body_h);
        g.conn = Rect::new(dx + side_w, body_y, conn_w.min(cw), body_h);
        g.right_nums = Rect::new(g.conn.right(), body_y, nums_w.min(right_w), body_h);
        g.right_code = Rect::new(
            g.right_nums.right(),
            body_y,
            right_w.saturating_sub(nums_w),
            body_h,
        );
        g
    }

    pub fn anchor(&self) -> isize {
        (self.body_h / 3) as isize
    }

    pub fn side_at(&self, p: Position) -> Option<Side> {
        if self.left_code.contains(p) || self.left_nums.contains(p) {
            Some(Side::Left)
        } else if self.right_code.contains(p)
            || self.right_nums.contains(p)
            || self.conn.contains(p)
            || self.scrollbar.contains(p)
        {
            Some(Side::Right)
        } else {
            None
        }
    }
}

pub struct App {
    repo: Option<Repo>,
    pub spec: Spec,
    pub files: Vec<ChangedFile>,
    /// The tree of the changed files.
    pub changes: TreePane,
    /// How many of `files` came from the list of changes; the others were
    /// opened from the project tree.
    pub changed: usize,
    /// The index in `files` of each path.
    by_path: HashMap<String, usize>,
    /// Which tree the side panel shows.
    pub mode: TreeMode,
    /// Every file of the project, listed the first time it is needed.
    pub project: Option<Project>,
    /// Unchanged files opened, the latest last.
    recent_plain: VecDeque<usize>,
    /// The help, the finder or the search, while open.
    pub overlay: Overlay,
    /// When a window was closed by `Backspace` on an empty line, or the
    /// last repeat of it: more of them, held down, do not go back to the
    /// repository list.
    swallow_backspace: Option<Instant>,
    /// The text search last closed, to open again as it was.
    last_search: Option<search::Search>,
    pub mark: Option<Mark>,
    pub current: Option<usize>,
    views: HashMap<usize, FileView>,
    /// What the keys go to while the tree shows; see `focused`.
    pub focus: Focus,
    /// The side whose scroll position is authoritative; the other follows.
    pub master: Side,
    pub top: isize,
    pub hscroll: usize,
    /// The editor driven by the keyboard.
    pub kb_side: Side,
    pub show_tree: bool,
    pub ignore_ws: bool,
    /// Long lines wrap, and do not go on past the edge.
    pub wrap: bool,
    /// Columns from one tab stop to the next.
    pub tab_width: usize,
    /// The difference reached with next / previous, while the view stays put.
    nav: Option<(usize, Side, isize)>,
    /// A short message shown in the status bar until `flash_until`.
    pub flash: Option<String>,
    pub flash_until: Option<Instant>,
    pub quit: bool,
    /// Opened from the repository list, which `b` goes back to.
    pub from_list: bool,
    /// Left for the repository list.
    pub back: bool,
    /// Tells this review from others opened before it in the same pane.
    pub id: u64,
    pub geom: Geometry,
    generation: u64,
    hl_jobs: Sender<highlight::Job>,
    dragging_scrollbar: bool,
    /// A `--branch` review: its base can be fetched (`F`).
    pub branch: bool,
    /// What the review was asked for, worked out again on a reload: HEAD
    /// or a branch may have moved since. None for two files.
    pub asked: Option<Asked>,
    /// The tree was shown or hidden by the reader. If not, it is hidden
    /// while one file has changed, or none.
    pub(super) tree_asked: bool,
    pub fetch: Fetch,
    /// What the trial merge after the last fetch found.
    pub conflicts: Option<Conflicts>,
    /// Opened with `--fetch`: called again, it fetches again.
    pub fetch_on_open: bool,
    /// Where the focus starts was asked for: it wins over the one remembered.
    pub focus_asked: bool,
    /// The folder of what is remembered of reviews, this one's file in it,
    /// and the place last written there.
    memory_dir: Option<PathBuf>,
    memory: Option<Memory>,
    saved: Option<Place>,
    /// The side panel as last written there, or as it was left the last
    /// time.
    saved_panel: Panel,
    /// Files marked as viewed, with the versions they were marked at, and
    /// those of them that are still the same.
    marks: BTreeMap<String, String>,
    viewed: HashSet<String>,
    msgs: Sender<Msg>,
}

fn index_paths(files: &[ChangedFile]) -> HashMap<String, usize> {
    files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.clone(), i))
        .collect()
}

pub fn digits(n: usize) -> u16 {
    let mut d = 1;
    let mut n = n / 10;
    while n > 0 {
        d += 1;
        n /= 10;
    }
    d
}

fn human_size(n: u64) -> String {
    let n = n as f64;
    if n >= 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else if n >= 1024.0 {
        format!("{:.1} KB", n / 1024.0)
    } else {
        format!("{n} B")
    }
}

/// The lines of a version, or the note shown instead of them.
fn unpack(c: Content) -> (Vec<String>, Option<String>) {
    match c {
        Content::Text(t) => (git::split_lines(&t), None),
        Content::Missing => (Vec::new(), None),
        Content::Binary(n) => (Vec::new(), Some(format!("Binary file, {}", human_size(n)))),
        Content::TooLarge(n) => (
            Vec::new(),
            Some(format!("File is too large ({})", human_size(n))),
        ),
        Content::Error(e) => (Vec::new(), Some(e)),
    }
}

impl App {
    pub fn new(
        id: u64,
        repo: Option<Repo>,
        spec: Spec,
        files: Vec<ChangedFile>,
        ignore_ws: bool,
        hl_jobs: Sender<highlight::Job>,
        msgs: Sender<Msg>,
    ) -> App {
        let changes = TreePane::new(Tree::build(&files));
        let changed = files.len();
        let by_path = index_paths(&files);
        let mut app = App {
            repo,
            spec,
            files,
            changes,
            changed,
            by_path,
            mode: TreeMode::Changes,
            project: None,
            recent_plain: VecDeque::new(),
            overlay: Overlay::None,
            swallow_backspace: None,
            last_search: None,
            mark: None,
            current: None,
            views: HashMap::new(),
            focus: Focus::Tree,
            master: Side::Right,
            top: 0,
            hscroll: 0,
            kb_side: Side::Right,
            show_tree: true,
            ignore_ws,
            wrap: false,
            tab_width: crate::render::TAB_WIDTH,
            nav: None,
            flash: None,
            flash_until: None,
            quit: false,
            from_list: false,
            back: false,
            id,
            geom: Geometry::default(),
            generation: 0,
            hl_jobs,
            dragging_scrollbar: false,
            branch: false,
            asked: None,
            tree_asked: false,
            fetch: Fetch::Idle,
            conflicts: None,
            fetch_on_open: false,
            focus_asked: false,
            memory_dir: None,
            memory: None,
            saved: None,
            saved_panel: Panel::default(),
            marks: BTreeMap::new(),
            viewed: HashSet::new(),
            msgs,
        };
        if app.changed <= 1 {
            app.show_tree = false;
        }
        app
    }

    /// Opens the first file; call once the screen size is known, so that
    /// the first difference lands where it should.
    pub fn start(&mut self, area: Rect) {
        self.set_area(area);
        if let Some(&first) = self.changes.tree.order.first() {
            self.open(first);
        }
    }

    pub fn set_area(&mut self, area: Rect) {
        let nums = self.nums_width();
        self.geom = Geometry::compute(area, self.show_tree, nums, self.single());
        self.fit_lines();
    }

    /// The only side of a new file (right) or a deleted one (left): there is
    /// nothing to compare it with, so it is shown alone, across the width.
    pub fn single(&self) -> Option<Side> {
        let f = self.file()?;
        if !f.status.has_left() {
            Some(Side::Right)
        } else if !f.status.has_right() {
            Some(Side::Left)
        } else {
            None
        }
    }

    pub fn relayout(&mut self) {
        self.set_area(self.geom.area);
    }

    pub fn nums_width(&self) -> u16 {
        let n = self.view().map_or(1, |v| v.left.len().max(v.right.len()));
        digits(n).max(3) + 2
    }

    pub fn view(&self) -> Option<&FileView> {
        self.views.get(&self.current?)
    }

    pub fn file(&self) -> Option<&ChangedFile> {
        self.files.get(self.current?)
    }

    pub fn tree_width_visible(&self) -> bool {
        self.geom.tree.width > 0
    }

    /// What the keys go to: the diff whenever there is no tree on screen.
    pub fn focused(&self) -> Focus {
        if self.tree_width_visible() {
            self.focus
        } else {
            Focus::Diff
        }
    }

    // ------------------------------------------------------------------
    // Loading
    // ------------------------------------------------------------------

    fn read(&self, src: &Source, path: &str) -> Content {
        match (&self.repo, src) {
            (_, Source::File(p)) => git::read_file(p),
            (Some(repo), _) => repo.read(src, path),
            (None, _) => Content::Missing,
        }
    }

    fn load(&self, idx: usize) -> FileView {
        let f = &self.files[idx];
        let lc = if f.status.has_left() {
            self.read(&self.spec.left, &f.old_path)
        } else {
            Content::Missing
        };
        let rc = if f.status.has_right() {
            self.read(&self.spec.right, &f.path)
        } else {
            Content::Missing
        };
        let plain_missing = f.status == FileStatus::Unchanged && matches!(rc, Content::Missing);
        let text_differs = match (&lc, &rc) {
            (Content::Text(a), Content::Text(b)) if a != b => endings_differ(a, b),
            _ => None,
        };
        let (left, left_note) = unpack(lc);
        let (right, mut right_note) = unpack(rc);
        if plain_missing {
            // Listed by git (added, then deleted from the disk), but not there.
            right_note = Some(match &self.spec.right {
                Source::Worktree => "Not in the working tree".to_string(),
                Source::Index => "Not in the index".to_string(),
                other => format!("Not in {}", other.label()),
            });
        }
        let mut v = FileView {
            rows_l: Rows::per_line(left.len()),
            rows_r: Rows::per_line(right.len()),
            wrapped_to: None,
            left: Arc::new(left),
            right: Arc::new(right),
            left_note,
            right_note,
            blocks: Vec::new(),
            line_block_l: Vec::new(),
            line_block_r: Vec::new(),
            map: LineMap::default(),
            hl_l: None,
            hl_r: None,
            hl_pending: 0,
            ignore_ws: self.ignore_ws,
            plain: f.status == FileStatus::Unchanged,
            differs: None,
        };
        v.rebuild(self.ignore_ws);
        // Changed, and yet the lines are the same: say what changed.
        if !v.plain && (v.blocks.is_empty() || f.status == FileStatus::TypeChanged) {
            v.differs = if v.blocks.is_empty() {
                text_differs
            } else {
                None
            }
            .or_else(|| {
                let repo = self.repo.as_ref()?;
                let l = repo.mode(&self.spec.left, &f.old_path)?;
                let r = repo.mode(&self.spec.right, &f.path)?;
                modes_differ(l, r)
            });
        }
        for (side, lines, path) in [
            (Side::Left, &v.left, &f.old_path),
            (Side::Right, &v.right, &f.path),
        ] {
            if !lines.is_empty() {
                let job = highlight::Job {
                    file: idx,
                    side,
                    generation: self.generation,
                    path: path.clone(),
                    lines: Arc::clone(lines),
                };
                if self.hl_jobs.send(job).is_ok() {
                    v.hl_pending += 1;
                }
            }
        }
        v
    }

    pub fn apply_highlight(&mut self, done: highlight::Done) {
        if done.generation != self.generation {
            return;
        }
        if let Some(v) = self.views.get_mut(&done.file) {
            v.hl_pending = v.hl_pending.saturating_sub(1);
            match done.side {
                Side::Left => v.hl_l = done.result,
                Side::Right => v.hl_r = done.result,
            }
        }
    }

    pub fn open(&mut self, idx: usize) {
        if idx >= self.files.len() {
            return;
        }
        if !self.views.contains_key(&idx) {
            let v = self.load(idx);
            self.views.insert(idx, v);
        }
        let ws = self.ignore_ws;
        if let Some(v) = self.views.get_mut(&idx)
            && v.ignore_ws != ws
        {
            v.rebuild(ws);
        }
        self.current = Some(idx);
        self.mark = None;
        self.reveal_current();
        self.hscroll = 0;
        self.master = self.single().unwrap_or(Side::Right);
        self.top = 0;
        self.nav = None;
        self.relayout();
        if self.view().is_some_and(|v| !v.blocks.is_empty()) {
            self.goto_block(0);
        }
    }

    pub fn reload(&mut self) -> Result<()> {
        let Some(repo) = &self.repo else {
            // Two files: read them again.
            let (master, top) = (self.master, self.place_of(self.top));
            self.generation += 1;
            self.views.clear();
            self.current = None;
            if let Some(&first) = self.changes.tree.order.first() {
                self.open(first);
                // Still at the first difference, if the place is its.
                let nav = self.nav;
                self.scroll_to(master, top);
                self.nav = nav;
            }
            self.say("Reloaded the two files");
            return Ok(());
        };
        // HEAD, the base or a named branch may have moved since.
        let mut moved = false;
        if let Some(a) = &self.asked {
            let spec = repo.spec(&a.revs, a.staged, self.branch)?;
            moved = spec.list_args != self.spec.list_args;
            self.spec = spec;
        }
        let files = repo.changes(&self.spec)?;
        // The trial merge again, against the base already fetched: a commit
        // or a merge since may have changed the answer. Local and quick.
        if let Some(c) = &self.conflicts {
            let found = repo.conflicts(&format!("refs/remotes/{}", c.base));
            self.conflicts = found.map(|t| Conflicts::of(c.base.clone(), t));
        }
        let before: HashSet<String> = self.files[..self.changed]
            .iter()
            .map(|f| f.path.clone())
            .collect();
        let keep = self.file().map(|f| f.path.clone());
        let folder = self.shown_folder().map(str::to_string);
        let (master, top) = (self.master, self.place_of(self.top));
        self.generation += 1;
        self.views.clear();
        self.recent_plain.clear();
        self.files = files;
        self.changed = self.files.len();
        self.by_path = index_paths(&self.files);
        let closed = self.changes.tree.folders(|n| !n.expanded);
        self.changes = TreePane {
            tree: Tree::build(&self.files),
            ..std::mem::take(&mut self.changes)
        };
        self.changes.tree.close(&closed);
        self.reload_project();
        let rows = self.changes.tree.rows.len();
        self.changes.sel = self.changes.sel.min(rows.saturating_sub(1));
        self.current = None;
        self.mark = None;
        // The same file, changed or not, if it is still there.
        if let Some(p) = keep.and_then(|p| self.now_at(&p)) {
            self.open_path(&p);
            // Stay where the reader was.
            self.scroll_to(self.single().unwrap_or(master), top);
        } else if let Some(&first) = self.changes.tree.order.first() {
            self.open(first);
        }
        if !folder.is_some_and(|dir| self.select_folder(&dir)) {
            self.keep_file_on_screen();
        }
        // The finder holds places in the list of files, and the search
        // lines of files: both changed.
        if self.finder().is_some() {
            self.update_finder();
        }
        if let Overlay::Search(s) = &mut self.overlay {
            s.forget();
        }
        if let Some(s) = &mut self.last_search {
            s.forget();
        }
        if !self.tree_asked && !self.show_tree && self.changed > 1 {
            self.show_tree = true;
            self.relayout();
        }
        let mut msg = reload_message(&before, &self.files[..self.changed]);
        if moved {
            let what = match &self.asked {
                _ if self.branch => "the base moved",
                Some(a) if a.revs.is_empty() => "HEAD moved",
                _ => "the revisions moved",
            };
            msg = msg.replacen("Reloaded", &format!("Reloaded, {what}"), 1);
        }
        // Another branch may be checked out by now.
        self.find_memory();
        let before = std::mem::take(&mut self.viewed);
        self.check_viewed();
        let changed = self.files[..self.changed]
            .iter()
            .filter(|f| before.contains(&f.path) && !self.is_viewed(&f.path))
            .count();
        if changed > 0 {
            msg += &format!(". {}", resume::viewed_changed(changed));
        }
        self.say(msg);
        Ok(())
    }

    /// The base `path` would conflict with in a merge, if it would.
    pub fn conflict_base(&self, path: &str) -> Option<&str> {
        self.conflicts
            .as_ref()
            .filter(|c| c.involve(path))
            .map(|c| c.base.as_str())
    }

    /// Whether the files are in a repository (not `--files`).
    pub fn in_repo(&self) -> bool {
        self.repo.is_some()
    }

    pub fn finder(&self) -> Option<&crate::finder::Finder> {
        match &self.overlay {
            Overlay::Finder(f) => Some(f),
            _ => None,
        }
    }

    pub fn search(&self) -> Option<&search::Search> {
        match &self.overlay {
            Overlay::Search(s) => Some(s),
            _ => None,
        }
    }

    /// Closes what is over the review. A search under way goes on: its
    /// answer is there when its window opens again.
    pub(super) fn close_overlay(&mut self) {
        if let Overlay::Search(s) = std::mem::take(&mut self.overlay) {
            self.last_search = Some(s);
        }
    }

    /// Shows the help over the review.
    fn show_help(&mut self) {
        self.close_overlay();
        self.overlay = Overlay::Help(0);
    }

    /// Shows the file chosen in a window, in the tree that holds it.
    fn show_file(&mut self, path: &str) {
        let unchanged = self
            .file_at(path)
            .is_none_or(|f| f.status == FileStatus::Unchanged);
        if unchanged && self.mode == TreeMode::Changes && self.load_project() {
            // Only the project tree has it: show that one, so that the
            // selection there is the file on screen.
            self.mode = TreeMode::Project;
        }
        self.open_path(path);
        self.reveal_current();
        self.focus = Focus::Diff;
    }

    /// Shows `msg` in the status bar for a few seconds.
    pub fn say(&mut self, msg: impl Into<String>) {
        self.say_for(msg, Duration::from_millis(2500));
    }

    fn say_for(&mut self, msg: impl Into<String>, how_long: Duration) {
        self.flash = Some(msg.into());
        self.flash_until = Some(Instant::now() + how_long);
    }

    /// Fetches the default branch from origin in the background, then
    /// tries a merge with it; `apply_fetch` takes the answer.
    pub fn start_fetch(&mut self) {
        if self.fetch == Fetch::Running {
            return self.say("Already fetching");
        }
        let Some(repo) = self.repo.clone() else {
            return self.say("F needs a git repository");
        };
        self.fetch = Fetch::Running;
        let tx = self.msgs.clone();
        let id = self.id;
        thread::spawn(move || {
            let _ = tx.send(Msg::Fetched(id, repo.fetch_and_try_merge()));
        });
    }

    /// After a fetch: in a `--branch` review the base may have moved, so the
    /// comparison is worked out again, and reloaded if it changed.
    pub fn apply_fetch(&mut self, result: Result<git::Fetched, String>) {
        let fetched = match result {
            Ok(f) => {
                self.fetch = Fetch::Idle;
                // After a failed fetch the last answer stays, as the base
                // does.
                self.conflicts = f.conflicts.map(|t| Conflicts::of(f.base.clone(), t));
                Some(f.base)
            }
            Err(e) => {
                self.fetch = Fetch::Failed(e);
                None
            }
        };
        let Some(repo) = &self.repo else {
            return;
        };
        let moved = match repo.branch_spec() {
            _ if !self.branch => false,
            Ok(spec) => {
                let moved = spec.list_args != self.spec.list_args;
                self.spec = spec;
                moved
            }
            Err(e) => return self.say(e.to_string()),
        };
        if moved && let Err(e) = self.reload() {
            return self.say(e.to_string());
        }
        match (&self.fetch, fetched) {
            (Fetch::Failed(e), _) => {
                let msg = if self.branch {
                    format!("Fetch failed, the base is local: {e}")
                } else {
                    format!("Fetch failed: {e}")
                };
                self.say_for(msg, Duration::from_secs(8));
            }
            (_, Some(r)) => {
                let mut msg = match (self.branch, moved) {
                    (false, _) => format!("Fetched {r}"),
                    (true, true) => format!("Fetched {r}: new base"),
                    (true, false) => format!("Fetched {r}: the base is the same"),
                };
                if let Some(c) = &self.conflicts {
                    msg += &conflicts_said(&c.files);
                }
                self.say_for(msg, Duration::from_secs(6));
            }
            _ => {}
        }
    }

    /// Drops the status message once its time is up; true if it did.
    pub fn expire_flash(&mut self) -> bool {
        match self.flash_until {
            Some(t) if Instant::now() >= t => {
                self.flash = None;
                self.flash_until = None;
                true
            }
            _ => false,
        }
    }

    pub fn set_ignore_ws(&mut self, on: bool) {
        self.ignore_ws = on;
        if let Some(idx) = self.current {
            let (master, top) = (self.master, self.top);
            if let Some(v) = self.views.get_mut(&idx) {
                v.rebuild(on);
            }
            self.master = master;
            self.top = top.clamp(0, self.max_top(master));
            self.nav = None;
        }
        self.say(if on {
            "Whitespace ignored: spacing-only changes are hidden"
        } else {
            "Whitespace compared: spacing changes are shown"
        });
    }

    // ------------------------------------------------------------------
    // Scrolling
    // ------------------------------------------------------------------

    fn n_rows(&self, side: Side) -> usize {
        self.view().map_or(0, |v| v.rows(side).len())
    }

    /// The last row can scroll up to two thirds of the screen.
    pub fn max_top(&self, side: Side) -> isize {
        let h = self.geom.body_h as isize;
        (self.n_rows(side) as isize + h / 3 - h).max(0)
    }

    /// First visible row of a side. The follower is placed so that the
    /// row one third down the screen corresponds to the master's.
    pub fn top_of(&self, side: Side) -> isize {
        if side == self.master {
            return self.top;
        }
        let Some(v) = self.view() else { return 0 };
        let a = self.geom.anchor() as f64;
        let p = self.top as f64 + a + 0.5;
        let q = v.map.convert(self.master, p);
        let t = (q - a - 0.5).round() as isize;
        t.clamp(0, self.max_top(side))
    }

    fn set_master(&mut self, side: Side) {
        if self.master != side {
            let t = self.top_of(side);
            self.master = side;
            self.top = t;
        }
    }

    pub fn scroll(&mut self, side: Side, delta: isize) {
        let single = self.single();
        let side = single.unwrap_or(side);
        if single.is_some() {
            self.set_master(side);
            self.top = (self.top + delta).clamp(0, self.max_top(side));
            return;
        }
        for _ in 0..delta.unsigned_abs() {
            self.step(side, delta.signum());
        }
    }

    /// One line up or down. The side scrolled leads, unless the other would
    /// jump with it, where it has more lines than this one (lines deleted or
    /// added on that side alone), or this one is at its end: then the other
    /// leads, a line at a time, so that no line is skipped. Both start from
    /// where they are on screen, so that changing the lead moves neither.
    fn step(&mut self, side: Side, dir: isize) {
        let other = side.other();
        let (here, there) = (self.top_of(side), self.top_of(other));
        let (master, top) = (self.master, self.top);
        self.master = side;
        self.top = (here + dir).clamp(0, self.max_top(side));
        if self.top != here && (self.top_of(other) - there).abs() <= 1 {
            return;
        }
        self.master = other;
        self.top = (there + dir).clamp(0, self.max_top(other));
        if self.top == there {
            // Both at their end.
            (self.master, self.top) = (master, top);
        }
    }

    pub fn scroll_to_end(&mut self, end: bool) {
        let side = self.longer_side();
        self.master = side;
        self.top = if end { self.max_top(side) } else { 0 };
    }

    /// The side with more rows, which the scrollbar stands for.
    pub fn longer_side(&self) -> Side {
        if self.n_rows(Side::Left) > self.n_rows(Side::Right) {
            Side::Left
        } else {
            Side::Right
        }
    }

    pub fn hscroll_by(&mut self, delta: isize) {
        if self.wrap {
            return;
        }
        self.hscroll = (self.hscroll as isize + delta).max(0) as usize;
    }

    // ------------------------------------------------------------------
    // Differences
    // ------------------------------------------------------------------

    pub fn block_count(&self) -> usize {
        self.view().map_or(0, |v| v.blocks.len())
    }

    /// The difference last navigated to, if the view has not moved since.
    pub fn current_block(&self) -> Option<usize> {
        let (i, m, t) = self.nav?;
        (m == self.master && t == self.top).then_some(i)
    }

    pub fn goto_block(&mut self, i: usize) {
        let Some(v) = self.view() else { return };
        let Some(b) = v.blocks.get(i) else { return };
        let a = self.geom.anchor();
        let side = if b.r1 == b.r2 {
            Side::Left
        } else {
            Side::Right
        };
        let row = v.block_rows(b, side).start;
        self.master = side;
        self.top = (row as isize - a).clamp(0, self.max_top(side));
        self.nav = Some((i, self.master, self.top));
    }

    /// Right-side row the next / previous search starts from.
    fn reference_row(&self) -> isize {
        let t = self.top_of(Side::Right);
        if t == 0 && self.top_of(Side::Left) == 0 {
            -1
        } else {
            t + self.geom.anchor()
        }
    }

    /// The right-side row each difference starts at.
    fn right_rows(&self) -> Vec<isize> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        let row = |b| v.block_rows(b, Side::Right).start as isize;
        v.blocks.iter().map(row).collect()
    }

    pub fn next_diff(&mut self) {
        if self.shown_folder().is_some() {
            return self.step_to_not_viewed(1);
        }
        let next = match self.current_block() {
            Some(i) => Some(i + 1),
            None => {
                let r = self.reference_row();
                self.right_rows().iter().position(|&row| row > r)
            }
        };
        match next {
            Some(i) if i < self.block_count() => self.goto_block(i),
            _ => self.step_to_not_viewed(1),
        }
    }

    pub fn prev_diff(&mut self) {
        if self.shown_folder().is_some() {
            return self.step_to_not_viewed(-1);
        }
        let prev = match self.current_block() {
            Some(i) => i.checked_sub(1),
            None => {
                let r = self.reference_row();
                self.right_rows().iter().rposition(|&row| row < r)
            }
        };
        match prev {
            Some(i) => self.goto_block(i),
            None => self.step_to_not_viewed(-1),
        }
    }

    /// Opens the next / previous file of the tree on screen; of the changes
    /// when there is none.
    pub fn step_file(&mut self, dir: isize) {
        if self.goes_through_project() {
            return self.step_in_project(dir);
        }
        match self.files_from_here(dir).first() {
            Some(&idx) => self.open(idx),
            None => self.say_no_more(dir),
        }
    }

    /// The changed files after the one on screen in the tree (`dir` > 0),
    /// or those before it, the nearest first. Those of a folder on screen
    /// are after it.
    fn files_from_here(&self, dir: isize) -> Vec<usize> {
        let order = &self.changes.tree.order;
        let at = |i: usize| order.iter().position(|&o| o == i);
        let first =
            |wanted: &dyn Fn(&str) -> bool| order.iter().position(|&i| wanted(&self.files[i].path));
        let in_folder = self.shown_folder().map(|folder| {
            // With nothing changed in it: where a file of it would be.
            let inside = format!("{folder}/");
            first(&|p| is_in(p, folder))
                .or_else(|| first(&|p| tree_order(p, &inside).is_gt()))
                .unwrap_or(order.len())
        });
        let of_file = || match (self.current.and_then(at), self.file()) {
            (Some(p), _) if dir > 0 => p + 1,
            (Some(p), _) => p,
            // From an unchanged file: the nearest change in the tree.
            (None, Some(f)) if f.status == FileStatus::Unchanged => {
                let near = self.changed_near(&f.path, dir).and_then(at);
                match near {
                    Some(p) if dir > 0 => p,
                    Some(p) => p + 1,
                    None if dir > 0 => order.len(),
                    None => 0,
                }
            }
            (None, _) => 0,
        };
        let here = in_folder.unwrap_or_else(of_file);
        let (before, after) = order.split_at(here);
        if dir > 0 {
            after.to_vec()
        } else {
            before.iter().rev().copied().collect()
        }
    }

    fn say_no_more(&mut self, dir: isize) {
        if self.changes.tree.order.is_empty() {
            return self.say("No changes");
        }
        let on_change = self.current.is_some_and(|i| i < self.changed);
        if on_change && self.shown_folder().is_none() {
            return self.say(if dir > 0 {
                "Last difference in the last file"
            } else {
                "First difference"
            });
        }
        // From a file or a folder without changes: they are the other way.
        let (here, there) = match dir > 0 {
            true => ("below", "above"),
            false => ("above", "below"),
        };
        let n = crate::render::files(self.files_from_here(-dir).len());
        self.say(format!("No changes {here}, {n} with changes {there}"));
    }

    // ------------------------------------------------------------------
    // Tree
    // ------------------------------------------------------------------

    /// The project, when the side panel shows its tree.
    pub fn shown_project(&self) -> Option<&Project> {
        self.project
            .as_ref()
            .filter(|_| self.mode == TreeMode::Project)
    }

    /// The tree in the side panel.
    pub fn pane(&self) -> &TreePane {
        self.shown_project().map_or(&self.changes, |p| &p.pane)
    }

    pub fn pane_mut(&mut self) -> &mut TreePane {
        match (&self.mode, &mut self.project) {
            (TreeMode::Project, Some(p)) => &mut p.pane,
            _ => &mut self.changes,
        }
    }

    pub fn keep_tree_selection_visible(&mut self) {
        let h = self.geom.tree.height as usize;
        self.pane_mut().keep_visible(h);
    }

    fn tree_select(&mut self, row: usize) {
        let pane = self.pane_mut();
        if pane.tree.rows.is_empty() {
            return;
        }
        pane.sel = row.min(pane.tree.rows.len() - 1);
        let id = pane.tree.rows[pane.sel];
        let file = pane.tree.nodes[id].file;
        self.keep_tree_selection_visible();
        if let Some(leaf) = file {
            self.open_leaf(leaf);
        }
    }
}

/// What differs between two texts whose lines are the same: the line
/// endings, or the newline at the end.
fn endings_differ(a: &str, b: &str) -> Option<String> {
    let kind = |s: &str| match (s.contains("\r\n"), s.replace("\r\n", "").contains('\n')) {
        (true, true) => "mixed",
        (true, false) => "CRLF",
        _ => "LF",
    };
    let lf = |s: &str| s.replace("\r\n", "\n");
    let (la, lb) = (lf(a), lf(b));
    if la == lb {
        return Some(format!("Only the line endings: {} → {}", kind(a), kind(b)));
    }
    if la.trim_end_matches('\n') == lb.trim_end_matches('\n') {
        return Some(if lb.ends_with('\n') {
            "Only a newline added at the end".to_string()
        } else {
            "Only the newline at the end removed".to_string()
        });
    }
    None
}

/// What a change of mode means, if there is one.
fn modes_differ(l: u32, r: u32) -> Option<String> {
    const LINK: u32 = 0o120000;
    match (l == LINK, r == LINK) {
        _ if l == r => None,
        (false, true) => Some("Now a symbolic link: the right side is where it points".into()),
        (true, false) => {
            Some("No longer a symbolic link: the left side is where it pointed".into())
        }
        _ => Some(format!("Only the mode: {:o} → {:o}", l & 0o777, r & 0o777)),
    }
}

/// What a review was asked for: the revisions as typed and `--staged`
/// (`--branch` is `App::branch`).
pub struct Asked {
    pub revs: Vec<String>,
    pub staged: bool,
}

/// What a reload says: how many files have changes, and how that set
/// differs from the one before (the text within a file is not compared).
fn reload_message(before: &HashSet<String>, now: &[ChangedFile]) -> String {
    let new = now.iter().filter(|f| !before.contains(&f.path)).count();
    let now_paths: HashSet<&str> = now.iter().map(|f| f.path.as_str()).collect();
    let gone = before
        .iter()
        .filter(|p| !now_paths.contains(p.as_str()))
        .count();
    let files = crate::render::files(now.len());
    match (now.len(), new, gone) {
        (0, 0, 0) => "Reloaded: still no changes".to_string(),
        (0, _, _) => "Reloaded: no changes left".to_string(),
        (_, 0, 0) => format!("Reloaded: the same {files} with changes"),
        _ => {
            let mut msg = format!("Reloaded: {files} with changes");
            if new > 0 {
                msg += &format!(", {new} new");
            }
            if gone > 0 {
                msg += &format!(", {gone} no longer");
            }
            msg
        }
    }
}

/// The end of the message after a fetch: whether the base merges, and else
/// the files that would conflict, by name when there are few.
fn conflicts_said(files: &HashSet<String>) -> String {
    let mut names: Vec<&str> = files.iter().map(String::as_str).collect();
    names.sort_unstable();
    match names.len() {
        0 => ", it merges without conflicts".into(),
        1..=3 => format!(", merging it would conflict in {}", names.join(", ")),
        n => format!(
            ", merging it would conflict in {} and {} more",
            names[..2].join(", "),
            n - 2
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_alone_takes_the_width() {
        let area = Rect::new(0, 0, 100, 20);
        let two = Geometry::compute(area, false, 5, None);
        assert!(two.left_code.width > 0 && two.conn.width > 0 && two.right_code.width > 0);

        // New: the right side, numbers first, up to the scrollbar.
        let g = Geometry::compute(area, false, 5, Some(Side::Right));
        assert_eq!(
            (g.left_nums.width, g.left_code.width, g.conn.width),
            (0, 0, 0)
        );
        assert_eq!(
            (g.right_nums.x, g.right_nums.width, g.right_code.x),
            (0, 5, 5)
        );
        assert_eq!(g.right_code.right(), g.scrollbar.x);

        // Deleted: the left side, laid out the same way.
        let g = Geometry::compute(area, false, 5, Some(Side::Left));
        assert_eq!(
            (g.right_nums.width, g.right_code.width, g.conn.width),
            (0, 0, 0)
        );
        assert_eq!((g.left_nums.x, g.left_nums.width, g.left_code.x), (0, 5, 5));
        assert_eq!(g.left_code.right(), g.scrollbar.x);
        assert_eq!(g.side_at(Position::new(60, 5)), Some(Side::Left));

        // Beside the tree.
        let g = Geometry::compute(area, true, 5, Some(Side::Right));
        assert_eq!(g.right_nums.x, g.tree.right() + 1);
        assert_eq!(g.right_code.right(), g.scrollbar.x);
    }

    /// Scrolling one side a row at a time shows every row of both: where the
    /// other side has lines this one lacks, it does not jump past them, long
    /// lines wrapped or not.
    #[test]
    fn scrolling_shows_every_row() {
        // Left: 200 lines, of which 56..152 are gone on the right; and a
        // block of 30 lines on the right where the left has 3.
        let long = |i: usize| "word ".repeat(i * 7 % 40);
        let left: Vec<String> = (0..200).map(|i| format!("l{i} {}", long(i))).collect();
        let mut right: Vec<String> = left[..56].to_vec();
        right.extend(left[152..170].iter().cloned());
        right.extend((0..30).map(|i| format!("new{i} {}", long(i + 3))));
        right.extend(left[173..].iter().cloned());
        for (side, wrap) in [
            (Side::Left, false),
            (Side::Right, false),
            (Side::Left, true),
            (Side::Right, true),
        ] {
            let (jobs, _) = std::sync::mpsc::channel();
            let (msgs, _) = std::sync::mpsc::channel();
            let spec = Spec {
                left: Source::File("a".into()),
                right: Source::File("b".into()),
                list_args: Vec::new(),
                include_untracked: false,
            };
            let mut app = App::new(0, None, spec, Vec::new(), false, jobs, msgs);
            let mut v = FileView {
                left: Arc::new(left.clone()),
                right: Arc::new(right.clone()),
                left_note: None,
                right_note: None,
                blocks: Vec::new(),
                line_block_l: Vec::new(),
                line_block_r: Vec::new(),
                rows_l: Rows::per_line(left.len()),
                rows_r: Rows::per_line(right.len()),
                wrapped_to: None,
                map: LineMap::default(),
                hl_l: None,
                hl_r: None,
                hl_pending: 0,
                ignore_ws: false,
                plain: false,
                differs: None,
            };
            v.rebuild(false);
            app.views.insert(0, v);
            app.current = Some(0);
            app.wrap = wrap;
            app.set_area(Rect::new(0, 0, 160, 30));
            assert_eq!(app.n_rows(Side::Left) > left.len(), wrap);
            let steps = app.n_rows(Side::Left) + app.n_rows(Side::Right);
            let tops = |a: &App| (a.top_of(Side::Left), a.top_of(Side::Right));
            let mut seen = tops(&app);
            for _ in 0..steps {
                app.scroll(side, 1);
                let now = tops(&app);
                assert!(
                    (now.0 - seen.0).abs() <= 1 && (now.1 - seen.1).abs() <= 1,
                    "scrolling the {side:?} side jumped from {seen:?} to {now:?}"
                );
                seen = now;
            }
            assert_eq!(seen, (app.max_top(Side::Left), app.max_top(Side::Right)));
            for _ in 0..steps {
                app.scroll(side, -1);
                let now = tops(&app);
                assert!((now.0 - seen.0).abs() <= 1 && (now.1 - seen.1).abs() <= 1);
                seen = now;
            }
            assert_eq!(seen, (0, 0));
        }
    }
}
