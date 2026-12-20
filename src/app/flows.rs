//! Tests of what happens over time, on a real repository: a reload under an
//! open window, a search answered after its window closed. `--snapshot`
//! cannot show these: it waits for each answer before the next key.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use super::{App, Msg};
use crate::git::{GREP_MAX, Repo, Source};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ann")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com")
        .status()
        .expect("git runs")
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository made for a test, removed after it.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Temp {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

/// A new repository with `files` committed, in a folder of its own.
fn repo(files: &[(&str, &str)]) -> Temp {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "seamdiff-flows-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    for (p, t) in files {
        let f = dir.join(p);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, t).unwrap();
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "Start"]);
    Temp(dir)
}

fn review(dir: &Path) -> (App, Receiver<Msg>) {
    let repo = Repo::discover(dir).unwrap();
    let spec = repo.spec(&[], false, false).unwrap();
    let files = repo.changes(&spec).unwrap();
    let (jobs, _) = channel();
    let (msgs, rx) = channel();
    let mut app = App::new(1, Some(repo), spec, files, false, jobs, msgs);
    app.start(Rect::new(0, 0, 120, 30));
    (app, rx)
}

fn keys(app: &mut App, keys: &str) {
    for c in keys.chars() {
        let code = match c {
            '⏎' => KeyCode::Enter,
            '⎋' => KeyCode::Esc,
            c => KeyCode::Char(c),
        };
        app.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }
}

fn draw(app: &mut App) -> String {
    let area = Rect::new(0, 0, 120, 30);
    let mut buf = Buffer::empty(area);
    crate::render::draw(app, &mut buf);
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

/// The answer of the search under way.
fn answer(app: &mut App, rx: &Receiver<Msg>) {
    loop {
        match rx.recv_timeout(Duration::from_secs(20)).expect("an answer") {
            Msg::Grepped(_, id, found) => return app.apply_grep(id, found),
            _ => continue,
        }
    }
}

/// A reload (as after a fetch) under the open finder, with fewer files
/// than before: the finder follows, nothing points past the list.
#[test]
fn reload_under_the_finder() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    fs::write(dir.join("z.txt"), "new\n").unwrap();
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "o");
    assert!(draw(&mut app).contains("z.txt"));
    fs::remove_file(dir.join("z.txt")).unwrap();
    app.reload().unwrap();
    let frame = draw(&mut app);
    assert!(frame.contains("2 of 2"), "{frame}");
    keys(&mut app, "z⏎");
    assert!(app.finder().is_some(), "z.txt is gone: nothing to open");
}

/// The mark of a line found stays with its file.
#[test]
fn the_mark_stays_with_its_file() {
    let dir = repo(&[("a.txt", "needle\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    fs::write(dir.join("c.txt"), "changed too\n").unwrap();
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/needle⏎");
    answer(&mut app, &rx);
    keys(&mut app, "⏎");
    assert!(draw(&mut app).contains('▸'));
    keys(&mut app, "]");
    assert!(!draw(&mut app).contains('▸'));
}

/// A search whose window closed before it answered: the answer is there
/// when the window opens again.
#[test]
fn a_search_closed_while_running() {
    let dir = repo(&[("a.txt", "needle\n")]);
    fs::write(dir.join("a.txt"), "needle\nmore\n").unwrap();
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/needle⏎⎋");
    answer(&mut app, &rx);
    keys(&mut app, "/");
    assert!(draw(&mut app).contains("1 line"));
    // Enter goes to it.
    keys(&mut app, "⏎");
    assert!(app.search().is_none());
    assert_eq!(app.file().map(|f| f.path.as_str()), Some("a.txt"));
}

/// Enter after a failed search tries again.
#[test]
fn enter_after_a_failure_searches_again() {
    let dir = repo(&[("a.txt", "needle\n")]);
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/needle");
    if let super::Overlay::Search(s) = &mut app.overlay {
        s.searched = "needle".into();
        s.found = Some(Err("it failed".into()));
    }
    keys(&mut app, "⏎");
    answer(&mut app, &rx);
    assert!(matches!(
        app.search().and_then(|s| s.found.as_ref()),
        Some(Ok(g)) if g.hits.len() == 1
    ));
}

#[test]
fn grep_stops_and_keeps_to_its_limit() {
    let many: String = (0..GREP_MAX + 10)
        .map(|i| format!("needle {i}\n"))
        .collect();
    let dir = repo(&[("many.txt", &many)]);
    let repo = Repo::discover(&dir).unwrap();
    let run = AtomicBool::new(false);
    let found = repo.grep(&Source::Worktree, "needle", &run).unwrap();
    assert_eq!(found.hits.len(), GREP_MAX);
    assert!(found.more);

    let stop = AtomicBool::new(true);
    assert!(repo.grep(&Source::Worktree, "needle", &stop).is_err());

    let rev = Source::Rev {
        rev: "no-such-revision".into(),
        label: String::new(),
    };
    assert!(repo.grep(&rev, "needle", &run).is_err());
}
