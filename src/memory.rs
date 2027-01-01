//! What is remembered of a review from one time it is opened to the next:
//! the place it was left at, how its file tree was, and the files marked as
//! viewed. Each review has a small file of its own in the person's state
//! folder; nothing is written to the repository. Text of the files is not
//! kept, only hashes.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::app::Focus;
use crate::model::Side;

/// Reviews not opened for this long are forgotten.
const KEEP: Duration = Duration::from_secs(90 * 24 * 3600);

/// Where a review is: the file on screen, how far it is scrolled, and what
/// the keys go to.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: String,
    /// Opened from the project tree, not one of the changes.
    pub unchanged: bool,
    pub side: Side,
    /// The first line on screen of that side.
    pub top: usize,
    /// The first line from there on with something to tell it by, and the
    /// hash of its text: it finds the place again after lines came or went.
    pub line: usize,
    pub hash: u64,
    /// The difference gone to, if the view has not moved since.
    pub block: Option<usize>,
    pub focus: Focus,
}

impl Place {
    fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "unchanged": self.unchanged,
            "side": if self.side == Side::Left { "left" } else { "right" },
            "top": self.top,
            "line": self.line,
            "hash": self.hash,
            "block": self.block,
            "focus": self.focus.name(),
        })
    }

    fn from_json(v: &Value) -> Option<Place> {
        let n = |k: &str| v.get(k)?.as_u64().map(|n| n as usize);
        Some(Place {
            path: v.get("path")?.as_str()?.to_string(),
            unchanged: v.get("unchanged")?.as_bool()?,
            side: match v.get("side")?.as_str()? {
                "left" => Side::Left,
                _ => Side::Right,
            },
            top: n("top")?,
            line: n("line")?,
            hash: v.get("hash")?.as_u64()?,
            block: n("block"),
            focus: Focus::parse(v.get("focus")?.as_str()?)?,
        })
    }

    /// The first line on screen now that the side has `lines`: the line
    /// remembered is looked for by its text, the nearest one first.
    pub fn top_in(&self, lines: &[String]) -> usize {
        let same = |i: &usize| hash(&lines[*i]) == self.hash;
        let found = (0..lines.len())
            .filter(same)
            .min_by_key(|i| i.abs_diff(self.line))
            .unwrap_or(self.line);
        (self.top + found).saturating_sub(self.line)
    }
}

/// How the side panel was: which tree it showed, whether it did, and the
/// folders that are not as a tree starts with them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    /// The tree of every file, not that of the changes.
    pub project: bool,
    /// Shown or hidden by the reader; none when that was left to how many
    /// files have changed.
    pub shown: Option<bool>,
    /// The folders closed in the tree of the changes, where all start open.
    pub closed: Vec<String>,
    /// In the tree of every file, where those with changes start open: the
    /// others that are open, and those of them that are closed.
    pub project_open: Vec<String>,
    pub project_closed: Vec<String>,
}

impl Panel {
    fn to_json(&self) -> Value {
        json!({
            "project": self.project,
            "shown": self.shown,
            "closed": self.closed,
            "project_open": self.project_open,
            "project_closed": self.project_closed,
        })
    }

    fn from_json(v: &Value) -> Option<Panel> {
        let paths = |k: &str| serde_json::from_value(v.get(k)?.clone()).ok();
        Some(Panel {
            project: v.get("project")?.as_bool()?,
            shown: v.get("shown")?.as_bool(),
            closed: paths("closed")?,
            project_open: paths("project_open")?,
            project_closed: paths("project_closed")?,
        })
    }
}

/// FNV-1a: the same in every version of the program, unlike the standard
/// library's hasher.
pub fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The file that remembers one review.
pub struct Memory {
    file: PathBuf,
    /// Which review it is: two whose names hash alike are still told apart.
    review: String,
}

impl Memory {
    pub fn new(dir: &Path, review: String) -> Memory {
        Memory {
            file: dir.join(format!("{:016x}.json", hash(&review))),
            review,
        }
    }

    pub fn is_of(&self, review: &str) -> bool {
        self.review == review
    }

    fn read(&self) -> Option<Value> {
        let v: Value = serde_json::from_str(&fs::read_to_string(&self.file).ok()?).ok()?;
        (v.get("review")?.as_str()? == self.review).then_some(v)
    }

    pub fn load(&self) -> Option<Place> {
        Place::from_json(self.read()?.get("place")?)
    }

    pub fn save(&self, place: &Place) {
        self.write("place", place.to_json());
    }

    /// None as well for a review last opened before the panel was kept.
    pub fn panel(&self) -> Option<Panel> {
        Panel::from_json(self.read()?.get("panel")?)
    }

    pub fn save_panel(&self, panel: &Panel) {
        self.write("panel", panel.to_json());
    }

    /// The files marked as viewed, each with what tells its versions (see
    /// `Repo::versions`).
    pub fn marks(&self) -> BTreeMap<String, String> {
        self.read()
            .and_then(|v| serde_json::from_value(v.get("viewed")?.clone()).ok())
            .unwrap_or_default()
    }

    pub fn save_marks(&self, marks: &BTreeMap<String, String>) {
        self.write("viewed", json!(marks));
    }

    /// Writes one thing down, keeping the others. A review that cannot be
    /// remembered is no reason to bother its reader, so errors are left
    /// alone.
    fn write(&self, what: &str, value: Value) {
        let Some(dir) = self.file.parent() else {
            return;
        };
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
        if !self.file.exists() {
            forget_old(dir);
        }
        // In one step: a reader never sees half of it.
        let new = self
            .file
            .with_extension(format!("{}.tmp", std::process::id()));
        let mut all = self
            .read()
            .unwrap_or_else(|| json!({ "review": self.review }));
        all[what] = value;
        let text = all.to_string();
        if fs::write(&new, text).is_err() || fs::rename(&new, &self.file).is_err() {
            let _ = fs::remove_file(&new);
        }
    }
}

/// Removes what was last written longer than `KEEP` ago.
fn forget_old(dir: &Path) {
    let now = SystemTime::now();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > KEEP));
        let path = entry.path();
        if old && path.extension().is_some_and(|e| e == "json" || e == "tmp") {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Place {
        Place {
            path: "src/cart.ts".into(),
            unchanged: false,
            side: Side::Left,
            top: 10,
            line: 12,
            hash: hash("  total()"),
            block: Some(3),
            focus: Focus::Diff,
        }
    }

    #[test]
    fn a_place_there_and_back() {
        let dir = std::env::temp_dir().join(format!("seamdiff-memory-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let one = Memory::new(&dir, "one".into());
        assert_eq!(one.load(), None);
        one.save(&place());
        assert_eq!(one.load(), Some(place()));
        let two = Place {
            block: None,
            ..place()
        };
        one.save(&two);
        assert_eq!(one.load(), Some(two.clone()));
        // The marks and the place do not overwrite each other.
        assert!(one.marks().is_empty());
        let marks = BTreeMap::from([("a.ts".to_string(), "1 2".to_string())]);
        one.save_marks(&marks);
        assert_eq!(one.load(), Some(two));
        one.save(&place());
        assert_eq!((one.load(), one.marks()), (Some(place()), marks));
        // Nor does the panel.
        assert_eq!(one.panel(), None);
        for shown in [None, Some(false)] {
            let panel = Panel {
                project: true,
                shown,
                closed: vec!["src".into()],
                project_open: vec!["docs".into(), "docs/api".into()],
                project_closed: Vec::new(),
            };
            one.save_panel(&panel);
            assert_eq!((one.load(), one.panel()), (Some(place()), Some(panel)));
        }
        assert_eq!(Memory::new(&dir, "two".into()).load(), None);
        // Another review whose name hashes alike, and a file cut short.
        let other = Memory {
            file: one.file.clone(),
            review: "other".into(),
        };
        assert_eq!(other.load(), None);
        fs::write(&one.file, "{\"review\":\"one\",\"pla").unwrap();
        assert_eq!(one.load(), None);

        // What is old goes when another review is first written down.
        let long_ago = SystemTime::now() - KEEP - Duration::from_secs(60);
        let file = fs::File::options().write(true).open(&one.file).unwrap();
        file.set_modified(long_ago).unwrap();
        Memory::new(&dir, "three".into()).save(&place());
        assert!(!one.file.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_line_is_found_again() {
        let lines = |before: usize, text: &str| {
            let mut v = vec!["x".to_string(); before];
            v.push(text.into());
            v.extend(vec!["y".to_string(); 30]);
            v
        };
        let p = place();
        assert_eq!(p.top_in(&lines(12, "  total()")), 10);
        assert_eq!(p.top_in(&lines(20, "  total()")), 18);
        assert_eq!(p.top_in(&lines(1, "  total()")), 0);
        // Gone: the same number.
        assert_eq!(p.top_in(&lines(20, "sum()")), 10);
        assert_eq!(p.top_in(&[]), 10);
        // Twice: the nearest.
        let mut twice = lines(2, "  total()");
        twice[14] = "  total()".into();
        assert_eq!(p.top_in(&twice), 12);
    }
}
