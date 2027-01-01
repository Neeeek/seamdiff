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
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use super::{App, Focus, Msg, Overlay, TreeMode};
use crate::git::{GREP_MAX, Repo, Source};

fn git(dir: &Path, args: &[&str]) {
    assert!(git_ok(dir, args), "git {args:?}");
}

/// git as the tests' own user, with no settings of whoever runs them;
/// whether it succeeded (a merge with conflicts does not).
fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ann")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git runs")
        .success()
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
    review_of(dir, &[])
}

/// A review of `revs`, as on the command line.
fn review_of(dir: &Path, revs: &[&str]) -> (App, Receiver<Msg>) {
    let repo = Repo::discover(dir).unwrap();
    let revs: Vec<String> = revs.iter().map(|r| r.to_string()).collect();
    let spec = repo.spec(&revs, false, false).unwrap();
    let files = repo.changes(&spec).unwrap();
    let (jobs, _) = channel();
    let (msgs, rx) = channel();
    let mut app = App::new(1, Some(repo), spec, files, false, jobs, msgs);
    app.asked = Some(super::Asked {
        revs,
        staged: false,
    });
    app.focus = Focus::Diff;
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
    let area = app.geom.area;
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
    let found = repo.grep(&Source::Worktree, true, "needle", &run).unwrap();
    assert_eq!(found.hits.len(), GREP_MAX);
    assert!(found.more);

    let stop = AtomicBool::new(true);
    assert!(repo.grep(&Source::Worktree, true, "needle", &stop).is_err());

    let rev = Source::Rev {
        rev: "no-such-revision".into(),
        label: String::new(),
    };
    assert!(repo.grep(&rev, true, "needle", &run).is_err());
}

fn click(app: &mut App, x: u16, y: u16) {
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }));
}

/// A reload forgets the lines found, which may have moved: Enter looks
/// again.
#[test]
fn a_reload_forgets_the_lines_found() {
    let dir = repo(&[("a.txt", "one\nneedle\n")]);
    fs::write(dir.join("a.txt"), "one\nneedle\nmore\n").unwrap();
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/needle⏎⎋");
    answer(&mut app, &rx);
    fs::write(dir.join("a.txt"), "zero\none\ntwo\nneedle\n").unwrap();
    app.reload().unwrap();
    keys(&mut app, "/");
    assert!(draw(&mut app).contains("Enter looks for the text"));
    keys(&mut app, "⏎");
    answer(&mut app, &rx);
    keys(&mut app, "⏎");
    let m = app.mark.expect("a line marked");
    assert_eq!(m.line, 3);
}

/// Only the repeats of a held Backspace are swallowed, not a press later.
#[test]
fn a_later_backspace_goes_back() {
    let dir = repo(&[("a.txt", "a\n")]);
    fs::write(dir.join("a.txt"), "b\n").unwrap();
    let (mut app, _rx) = review(&dir);
    app.from_list = true;
    let back = Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    keys(&mut app, "o");
    app.handle(back.clone());
    assert!(app.finder().is_none());
    app.handle(back.clone());
    assert!(!app.back, "a repeat is swallowed");
    app.swallow_backspace = Some(std::time::Instant::now() - Duration::from_secs(1));
    app.handle(back);
    assert!(app.back, "a press a second later goes back");
}

/// A click right after a new size still lands in the list.
#[test]
fn a_click_after_a_resize() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "o");
    draw(&mut app);
    app.handle(Event::Resize(120, 30));
    let list = crate::prompt::place(app.geom.area).unwrap().list;
    click(&mut app, list.x + 2, list.y + 1);
    assert!(app.finder().is_none());
    assert_eq!(app.file().map(|f| f.path.as_str()), Some("b.txt"));
}

/// The selection stays on show when the window gets lower.
#[test]
fn the_selection_after_a_resize() {
    let files: Vec<(String, String)> = (0..30)
        .map(|i| (format!("f{i:02}.txt"), "x\n".to_string()))
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let dir = repo(&files);
    fs::write(dir.join("f00.txt"), "y\n").unwrap();
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "o");
    draw(&mut app);
    for _ in 0..15 {
        app.handle(Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)));
    }
    app.handle(Event::Resize(120, 12));
    let frame = draw(&mut app);
    assert!(frame.contains("f15.txt"), "{frame}");
}

/// The mark goes once the view moves, and stays gone when it moves back.
#[test]
fn the_mark_goes_for_good() {
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let dir = repo(&[("long.txt", &text)]);
    fs::write(dir.join("long.txt"), text.replace("line 100", "zebra")).unwrap();
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/zebra⏎");
    answer(&mut app, &rx);
    keys(&mut app, "⏎");
    assert!(app.mark.is_some());
    keys(&mut app, "jk");
    assert!(app.mark.is_none());
}

/// In a review of a revision against the working tree, untracked files are
/// not part of it: neither in the project nor found by the search.
#[test]
fn untracked_files_out_of_a_revision_review() {
    let dir = repo(&[("a.txt", "needle\n")]);
    fs::write(dir.join("new.txt"), "needle too\n").unwrap();
    let (mut app, rx) = review_of(&dir, &["HEAD"]);
    assert!(app.load_project());
    let paths = &app.project.as_ref().unwrap().paths;
    assert_eq!(paths, &["a.txt"]);
    keys(&mut app, "/needle⏎");
    answer(&mut app, &rx);
    let hits: Vec<&str> = match app.search().and_then(|s| s.found.as_ref()) {
        Some(Ok(g)) => g.hits.iter().map(|h| h.path.as_str()).collect(),
        _ => Vec::new(),
    };
    assert_eq!(hits, ["a.txt"]);
}

/// A search whose review is closed stops.
#[test]
fn a_search_stops_with_its_review() {
    let dir = repo(&[("a.txt", "needle\n")]);
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "/needle⏎");
    let Overlay::Search(s) = &app.overlay else {
        panic!("the search is open")
    };
    let stop = s.running.clone().expect("a search under way");
    drop(app);
    assert!(stop.load(Ordering::Relaxed));
}

/// Files git cannot read: the lines found come with a warning, and none
/// found is not a failure.
#[cfg(unix)]
#[test]
fn grep_with_unreadable_files() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo(&[("a.txt", "keep\n")]);
    let locked = dir.join("locked.txt");
    fs::write(&locked, "keep\n").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_ok() {
        return; // root reads it all the same
    }
    let repo = Repo::discover(&dir).unwrap();
    let run = AtomicBool::new(false);
    let found = repo.grep(&Source::Worktree, true, "keep", &run).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert!(found.warning.is_some());
    let none = repo.grep(&Source::Worktree, true, "absent", &run).unwrap();
    assert!(none.hits.is_empty());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
}

/// A search done while its window is closed says so.
#[test]
fn a_search_done_says_so() {
    let dir = repo(&[("a.txt", "needle\n")]);
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/needle⏎⎋");
    answer(&mut app, &rx);
    assert_eq!(
        app.flash.as_deref(),
        Some("Search done: 1 line, / shows it")
    );
}

/// Going to a line found far to the right scrolls sideways to it.
#[test]
fn a_line_found_far_right() {
    let line = format!("{}needle\n", "\tx".repeat(100));
    let dir = repo(&[("a.txt", &line), ("b.txt", "b\n")]);
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    let (mut app, rx) = review(&dir);
    keys(&mut app, "/needle⏎");
    answer(&mut app, &rx);
    keys(&mut app, "⏎");
    let frame = draw(&mut app);
    assert!(app.hscroll > 0);
    assert!(frame.contains("needle"), "{frame}");
}

/// A reload says how the files with changes differ from before.
#[test]
fn what_a_reload_says() {
    let dir = repo(&[("a.txt", "a\n")]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    app.reload().unwrap();
    assert_eq!(
        app.flash.as_deref(),
        Some("Reloaded: the same 1 file with changes")
    );
    fs::write(dir.join("b.txt"), "new\n").unwrap();
    app.reload().unwrap();
    assert_eq!(
        app.flash.as_deref(),
        Some("Reloaded: 2 files with changes, 1 new")
    );
    fs::write(dir.join("a.txt"), "a\n").unwrap();
    app.reload().unwrap();
    assert_eq!(
        app.flash.as_deref(),
        Some("Reloaded: 1 file with changes, 1 no longer")
    );
    fs::remove_file(dir.join("b.txt")).unwrap();
    app.reload().unwrap();
    assert_eq!(app.flash.as_deref(), Some("Reloaded: no changes left"));
    app.reload().unwrap();
    assert_eq!(app.flash.as_deref(), Some("Reloaded: still no changes"));
}

/// A trial merge names the files that would conflict, and none where the
/// merge is clean.
#[test]
fn trial_merge_conflicts() {
    let dir = repo(&[("a.txt", "one\ntwo\n"), ("b.txt", "b\n")]);
    git(&dir, &["switch", "-q", "-c", "feat"]);
    fs::write(dir.join("a.txt"), "one\nmine\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Mine"]);
    git(&dir, &["switch", "-q", "main"]);
    fs::write(dir.join("a.txt"), "one\ntheirs\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Theirs"]);
    git(&dir, &["branch", "clean", "feat"]);
    git(&dir, &["switch", "-q", "feat"]);
    let repo = Repo::discover(&dir).unwrap();
    let names = |t: Option<crate::git::Trial>| t.map(|t| t.files);
    assert_eq!(
        names(repo.conflicts("main")),
        Some(vec!["a.txt".to_string()])
    );
    assert_eq!(names(repo.conflicts("clean")), Some(Vec::new()));
    assert_eq!(repo.conflicts("no-such-branch"), None);
}

/// The file on screen that would conflict says why in the status bar.
#[test]
fn the_status_bar_says_why() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    fs::write(dir.join("a.txt"), "b\n").unwrap();
    fs::write(dir.join("b.txt"), "c\n").unwrap();
    let (mut app, _rx) = review(&dir);
    app.conflicts = Some(super::Conflicts {
        base: "origin/main".into(),
        files: ["a.txt".to_string()].into(),
        here: ["a.txt".to_string()].into(),
    });
    app.flash = None;
    let frame = draw(&mut app);
    assert!(
        frame.contains("also changed in origin/main: merging would conflict"),
        "{frame}"
    );
    assert!(frame.contains("a.txt !"), "{frame}");
}

#[test]
fn the_fetch_message_names_the_files() {
    let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
    assert_eq!(
        super::conflicts_said(&set(&[])),
        ", it merges without conflicts"
    );
    assert_eq!(
        super::conflicts_said(&set(&["b.ts", "a.ts"])),
        ", merging it would conflict in a.ts, b.ts"
    );
    assert_eq!(
        super::conflicts_said(&set(&["d", "c", "b", "a"])),
        ", merging it would conflict in a, b and 2 more"
    );
}

#[test]
fn f_needs_a_repository() {
    let dir = repo(&[("a.txt", "a\n")]);
    let (mut app, _rx) = review(&dir);
    app.repo = None;
    app.start_fetch();
    assert_eq!(app.flash.as_deref(), Some("F needs a git repository"));
}

#[test]
fn a_reload_after_a_commit() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    assert_eq!(app.changed, 1);
    git(&dir, &["commit", "-qam", "Change a"]);
    app.reload().unwrap();
    assert_eq!(app.changed, 0);
    assert_eq!(
        app.flash.as_deref(),
        Some("Reloaded, HEAD moved: no changes left")
    );
}

#[test]
fn deleted_and_back_is_one_file() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    git(&dir, &["rm", "-q", "--cached", "a.txt"]);
    fs::write(dir.join("a.txt"), "new a\n").unwrap();
    let (mut app, _rx) = review(&dir);
    assert_eq!(app.changed, 1);
    assert_eq!(app.files[0].status, crate::git::FileStatus::Modified);
    app.reload().unwrap();
    assert_eq!(
        app.flash.as_deref(),
        Some("Reloaded: the same 1 file with changes")
    );
}

#[test]
fn a_staged_name_like_a_stage() {
    let dir = repo(&[("x.txt", "x\n")]);
    fs::write(dir.join("0:x.txt"), "its own text\n").unwrap();
    git(&dir, &["add", "0:x.txt"]);
    let repo = Repo::discover(&dir).unwrap();
    match repo.read(&Source::Index, "0:x.txt") {
        crate::git::Content::Text(t) => assert_eq!(t, "its own text\n"),
        _ => panic!("not read"),
    }
}

#[test]
fn the_tree_comes_with_more_files() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    assert!(!app.show_tree);
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    app.reload().unwrap();
    assert!(app.show_tree);
}

/// Opening a review writes nothing to the repository: not the index that
/// `git diff` would refresh, and so no hook runs either.
#[test]
fn a_review_leaves_the_index_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let hook = dir.join(".git/hooks/post-index-change");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(
        &hook,
        "#!/bin/sh\ntouch \"$(dirname \"$0\")/../hook-ran\"\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    // The same text with another time: the index is out of date.
    let old = std::time::SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(dir.join("a.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    let index = fs::read(dir.join(".git/index")).unwrap();
    let (mut app, _rx) = review(&dir);
    app.reload().unwrap();
    assert_eq!(app.changed, 1, "only b.txt has changes");
    assert!(
        fs::read(dir.join(".git/index")).unwrap() == index,
        "the index was written"
    );
    assert!(!dir.join(".git/hook-ran").exists());
}

/// A file named in Latin-1, not UTF-8: listed, read and compared as itself.
#[test]
fn a_name_that_is_not_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = repo(&[("a.txt", "a\n")]);
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    let put = |text: &str, msg: &str| {
        fs::write(dir.join("blob"), text).unwrap();
        let out = Command::new("git")
            .current_dir(&*dir)
            .args(["hash-object", "-w", "blob"])
            .output()
            .unwrap();
        let sha = String::from_utf8(out.stdout).unwrap();
        let mut info = std::ffi::OsString::from(format!("100644,{},", sha.trim()));
        info.push(name);
        let ok = Command::new("git")
            .current_dir(&*dir)
            .args(["update-index", "--add", "--cacheinfo"])
            .arg(info)
            .status()
            .unwrap();
        assert!(ok.success());
        git(&dir, &["commit", "-qm", msg]);
    };
    put("old line\n", "Add the file");
    put("new line\n", "Change the file");
    let (app, _rx) = review_of(&dir, &["HEAD~1", "HEAD"]);
    assert_eq!(app.changed, 1);
    let path = &app.files[0].path;
    assert_eq!(crate::unicode::reveal(path), "caf\\xE9.txt");
    let repo = Repo::discover(&dir).unwrap();
    for (src, text) in [
        (&app.spec.left, "old line\n"),
        (&app.spec.right, "new line\n"),
    ] {
        match repo.read(src, path) {
            crate::git::Content::Text(t) => assert_eq!(t, text),
            _ => panic!("not read"),
        }
    }
}

/// After the conflict is resolved by a merge, a reload tries the merge
/// again and the labels go, with no fetch.
#[test]
fn a_reload_sees_the_conflict_resolved() {
    let dir = repo(&[("a.txt", "one\ntwo\n"), ("b.txt", "b\n")]);
    git(&dir, &["switch", "-q", "-c", "feat"]);
    fs::write(dir.join("a.txt"), "one\nmine\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Mine"]);
    git(&dir, &["switch", "-q", "main"]);
    fs::write(dir.join("a.txt"), "one\ntheirs\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Theirs"]);
    // main stands for origin's copy of the base.
    git(&dir, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(&dir, &["switch", "-q", "feat"]);
    fs::write(dir.join("b.txt"), "b changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    app.conflicts = Some(super::Conflicts {
        base: "origin/main".into(),
        files: ["a.txt".to_string()].into(),
        here: ["a.txt".to_string()].into(),
    });
    app.reload().unwrap();
    assert!(app.conflict_base("a.txt").is_some(), "still conflicts");
    // Resolve: take main's line and merge.
    assert!(!git_ok(&dir, &["merge", "-q", "origin/main"]));
    fs::write(dir.join("a.txt"), "one\ntheirs\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Merge main"]);
    app.reload().unwrap();
    assert!(app.conflict_base("a.txt").is_none());
    assert!(app.conflicts.as_ref().is_some_and(|c| c.files.is_empty()));
}

/// Called again by Claude Code: F5 marked "again" fetches when the review
/// was opened with a fetch, and only reloads when it was not.
#[test]
fn called_again_fetches_as_it_opened() {
    let dir = repo(&[("a.txt", "a\n")]);
    let (mut app, _rx) = review(&dir);
    let again = KeyEvent::new(KeyCode::F(5), KeyModifiers::HYPER);
    app.handle(Event::Key(again));
    assert_eq!(app.fetch, super::Fetch::Idle);
    app.fetch_on_open = true;
    app.handle(Event::Key(again));
    assert_ne!(app.fetch, super::Fetch::Idle);
}

#[test]
fn messages_say_what_is_wrong() {
    let dir = repo(&[("a.txt", "a\n")]);
    // origin/HEAD names a branch that is gone: main is used instead.
    git(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/old",
        ],
    );
    let repo = Repo::discover(&dir).unwrap();
    let spec = repo.branch_spec().unwrap();
    assert!(spec.left.label().contains("main"), "{}", spec.left.label());
    // A branch with no commit in common with the base.
    git(&dir, &["switch", "-q", "--orphan", "alone"]);
    fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(&dir, &["add", "b.txt"]);
    git(&dir, &["commit", "-qm", "Alone"]);
    let err = repo.branch_spec().unwrap_err().to_string();
    assert_eq!(err, "HEAD has no commit in common with main");
    // Inside .git: git's own reason.
    let Err(err) = Repo::discover(&dir.join(".git")) else {
        panic!("opened inside .git");
    };
    let err = err.to_string();
    assert!(err.contains("work tree"), "{err}");
}

#[test]
fn grep_lines_lose_their_cr() {
    let dir = repo(&[("a.txt", "first line\r\nsecond line\r\n")]);
    let repo = Repo::discover(&dir).unwrap();
    let run = AtomicBool::new(false);
    let found = repo.grep(&Source::Worktree, true, "second", &run).unwrap();
    assert_eq!(found.hits[0].text, "second line");
}

/// Changed files whose lines are the same say what changed instead.
#[test]
fn what_differs_besides_the_lines() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo(&[
        ("crlf.txt", "a\nb\n"),
        ("nonl.txt", "a\nb\n"),
        ("mode.sh", "echo\n"),
        ("real.txt", "target.txt"),
        ("target.txt", "t\n"),
    ]);
    fs::write(dir.join("crlf.txt"), "a\r\nb\r\n").unwrap();
    fs::write(dir.join("nonl.txt"), "a\nb").unwrap();
    fs::set_permissions(dir.join("mode.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(dir.join("real.txt")).unwrap();
    std::os::unix::fs::symlink("target.txt", dir.join("real.txt")).unwrap();
    let (mut app, _rx) = review(&dir);
    let mut said = Vec::new();
    for i in 0..app.changed {
        app.open(i);
        let f = app.files[i].path.clone();
        said.push(format!(
            "{f}: {}",
            app.view().unwrap().differs.clone().unwrap_or_default()
        ));
    }
    said.sort();
    assert_eq!(
        said,
        [
            "crlf.txt: Only the line endings: LF → CRLF",
            "mode.sh: Only the mode: 644 → 755",
            "nonl.txt: Only the newline at the end removed",
            "real.txt: Now a symbolic link: the right side is where it points",
        ]
    );
}

/// A version git cannot give is said, not shown as an empty file.
#[test]
fn an_unmerged_file_says_so() {
    let dir = repo(&[("a.txt", "one\n")]);
    git(&dir, &["switch", "-q", "-c", "other"]);
    fs::write(dir.join("a.txt"), "theirs\n").unwrap();
    git(&dir, &["commit", "-qam", "Theirs"]);
    git(&dir, &["switch", "-q", "main"]);
    fs::write(dir.join("a.txt"), "ours\n").unwrap();
    git(&dir, &["commit", "-qam", "Ours"]);
    assert!(
        !git_ok(&dir, &["merge", "-q", "other"]),
        "the merge was meant to conflict"
    );
    let repo = Repo::discover(&dir).unwrap();
    match repo.read(&Source::Index, "a.txt") {
        crate::git::Content::Error(e) => assert!(e.starts_with("Unmerged"), "{e}"),
        crate::git::Content::Missing => panic!("read as missing"),
        _ => panic!("read as if fine"),
    }
    match repo.read(&Source::Index, "no-such.txt") {
        crate::git::Content::Missing => {}
        _ => panic!("a missing file is just missing"),
    }
}

/// The base renamed a file this branch changed, in the same line: the
/// conflict is named by the new name, and the file here, under its old
/// name, is marked too.
#[test]
fn a_conflict_in_a_file_the_base_renamed() {
    let dir = repo(&[("old.txt", "one\ntwo\nthree\nfour\nfive\n")]);
    git(&dir, &["switch", "-q", "-c", "feat"]);
    fs::write(dir.join("old.txt"), "one\nmine\nthree\nfour\nfive\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Mine"]);
    git(&dir, &["switch", "-q", "main"]);
    git(&dir, &["mv", "old.txt", "new.txt"]);
    fs::write(dir.join("new.txt"), "one\ntheirs\nthree\nfour\nfive\n").unwrap();
    git(&dir, &["commit", "-q", "-am", "Theirs"]);
    git(&dir, &["switch", "-q", "feat"]);
    let repo = Repo::discover(&dir).unwrap();
    let t = repo.conflicts("main").unwrap();
    assert_eq!(t.files, ["new.txt"]);
    assert!(t.here.contains(&"old.txt".to_string()), "{:?}", t.here);
}

/// Without a tree on screen the keys go to the diff, whatever the focus; it
/// is back on the tree once there is room again.
#[test]
fn no_tree_no_focus_on_it() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    fs::write(dir.join("a.txt"), "x\n".repeat(200)).unwrap();
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    app.focus = Focus::Tree;
    app.handle(Event::Resize(40, 30));
    assert!(!app.tree_width_visible());
    let top = app.top;
    keys(&mut app, "jj");
    assert_eq!(app.file().unwrap().path, "a.txt");
    assert_eq!(app.top, top + 2);
    app.handle(Event::Resize(120, 30));
    assert_eq!(app.focused(), Focus::Tree);
    keys(&mut app, "j");
    assert_eq!(app.file().unwrap().path, "b.txt");
}

/// A review opened again goes back to where it was left: the file, the line
/// (found by its text when lines came before it) and the focus.
#[test]
fn back_where_it_was_left() {
    let long: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", &long), ("c.txt", "c\n")]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    fs::write(dir.join("b.txt"), long.replace("line 5\n", "line five\n")).unwrap();
    let state = Temp(dir.with_extension("state"));
    let open = |focus_asked| {
        let (mut app, rx) = review(&dir);
        app.focus_asked = focus_asked;
        app.remember_in(Some(state.to_path_buf()));
        app.resume();
        (app, rx)
    };
    let at = |app: &App| (app.file().unwrap().path.clone(), app.top);
    let first_line = |app: &App| app.view().unwrap().right[app.top as usize].clone();

    // Nothing to go back to at first.
    let (mut app, _rx) = open(false);
    assert_eq!((at(&app).0.as_str(), app.flash.is_some()), ("a.txt", false));
    keys(&mut app, "]");
    app.scroll(crate::model::Side::Right, 60);
    app.focus = Focus::Tree;
    let left = at(&app);
    assert!(app.has_moved());
    app.save_place();
    assert!(!app.has_moved());

    let (app, _rx) = open(false);
    assert_eq!((at(&app), app.focus), (left.clone(), Focus::Tree));
    assert!(app.flash.as_deref().unwrap().contains("b.txt"));
    // The focus asked for wins.
    assert_eq!(open(true).0.focus, Focus::Diff);

    // Lines came before the place.
    let line = first_line(&app);
    let text = fs::read_to_string(dir.join("b.txt")).unwrap();
    fs::write(dir.join("b.txt"), format!("{}{text}", "new\n".repeat(7))).unwrap();
    let (mut app, _rx) = open(false);
    assert_eq!((at(&app).1, first_line(&app)), (left.1 + 7, line));

    // On a difference: `n` goes on from it.
    keys(&mut app, "[n");
    assert_eq!(
        (at(&app).0.as_str(), app.current_block()),
        ("b.txt", Some(0))
    );
    app.save_place();
    assert_eq!(open(false).0.current_block(), Some(0));

    // Another branch is another review.
    git(&dir, &["switch", "-q", "-c", "other"]);
    assert_eq!(at(&open(false).0).0, "a.txt");
    // One switched to while the review is open is saved as its own.
    app.reload().unwrap();
    assert!(app.has_moved());
    git(&dir, &["switch", "-q", "main"]);

    // The file is no longer among the changes: the same one all the same.
    git(&dir, &["commit", "-q", "-m", "B", "b.txt"]);
    let (mut app, _rx) = open(false);
    assert_eq!(at(&app).0, "b.txt");
    assert_eq!(
        app.flash.as_deref(),
        Some("Back where you left off: b.txt. 1 file changed: n and N go to it")
    );

    // An unchanged file read from the project tree is gone back to as well.
    app.show_file("c.txt");
    app.save_place();
    let (app, _rx) = open(false);
    assert_eq!(at(&app).0, "c.txt");
    assert!(app.shown_project().is_some());
    fs::remove_file(dir.join("c.txt")).unwrap();
    git(&dir, &["commit", "-qam", "Rest"]);
    let (app, _rx) = open(false);
    assert!(app.file().is_none());
}

/// A review of `dir` opened as it was left, remembered in `state`.
fn reopened(dir: &Path, state: &Path) -> (App, Receiver<Msg>) {
    let (mut app, rx) = review(dir);
    app.focus = Focus::Tree;
    app.remember_in(Some(state.to_path_buf()));
    app.resume();
    (app, rx)
}

/// The side panel: its tree and whether it is on screen.
fn panel(app: &App) -> (TreeMode, bool) {
    (app.mode, app.tree_width_visible())
}

/// The file tree comes back as it was left, with or without changes, and so
/// do the folders open in it.
#[test]
fn the_tree_as_it_was_left() {
    let dir = repo(&[
        ("docs/one.txt", "1\n"),
        ("lib/two.txt", "2\n"),
        ("src/a.txt", "a\n"),
        ("src/b.txt", "b\n"),
    ]);
    let state = Temp(dir.with_extension("state"));
    let open = || reopened(&dir, &state);
    let folders = |app: &App| app.pane().tree.folders(|n| n.expanded);

    // Opened and closed again, a review without changes leaves no trace.
    let (mut app, _rx) = open();
    assert_eq!(panel(&app), (TreeMode::Changes, false));
    assert!(!app.has_moved());

    // The tree of every file, before any was opened.
    keys(&mut app, "a");
    assert!(app.has_moved());
    app.save_place();
    assert!(!app.has_moved());
    let (mut app, _rx) = open();
    assert_eq!(panel(&app), (TreeMode::Project, true));
    assert_eq!((app.focused(), app.file().is_none()), (Focus::Tree, true));

    // A file read in it; `a` goes to the changes only from a tree on screen.
    assert!(app.select_folder("lib"));
    keys(&mut app, "lj");
    assert_eq!(on(&app), "lib/two.txt");
    app.save_place();
    let (mut app, _rx) = open();
    assert_eq!(
        (on(&app).as_str(), app.focused()),
        ("lib/two.txt", Focus::Tree)
    );
    assert_eq!(panel(&app), (TreeMode::Project, true));
    assert_eq!(folders(&app), ["lib"]);
    keys(&mut app, "ta");
    assert_eq!(panel(&app), (TreeMode::Project, true));
    keys(&mut app, "a");
    assert_eq!(panel(&app), (TreeMode::Changes, true));
    keys(&mut app, "at");
    app.save_place();
    let (mut app, _rx) = open();
    assert_eq!(panel(&app), (TreeMode::Project, false));
    keys(&mut app, "a");
    assert_eq!(panel(&app), (TreeMode::Project, true));
    app.save_place();

    // Changes came: the same file and tree, and the folder with them opens.
    fs::write(dir.join("src/a.txt"), "changed\n").unwrap();
    fs::write(dir.join("src/b.txt"), "changed\n").unwrap();
    let (mut app, _rx) = open();
    assert_eq!(on(&app), "lib/two.txt");
    assert_eq!(panel(&app), (TreeMode::Project, true));
    assert_eq!(folders(&app), ["lib", "src"]);
    let said = app.flash.clone().unwrap();
    assert!(
        said.ends_with("2 files changed: n and N go to them"),
        "{said}"
    );
    // Closed by hand, it stays so, and in the tree of the changes too.
    assert!(app.select_folder("src"));
    keys(&mut app, "h");
    app.show_file("lib/two.txt");
    app.save_place();
    let (mut app, _rx) = open();
    assert_eq!(folders(&app), ["lib"]);
    keys(&mut app, "a");
    assert_eq!(
        (app.mode, folders(&app)),
        (TreeMode::Changes, vec!["src".into()])
    );
    keys(&mut app, "f");
    assert!(app.select_folder("src"));
    keys(&mut app, "h");
    app.save_place();
    let (mut app, _rx) = open();
    assert_eq!((app.mode, folders(&app).len()), (TreeMode::Changes, 0));
    // A project not listed this time keeps its folders.
    app.reload().unwrap();
    assert_eq!((app.mode, folders(&app).len()), (TreeMode::Changes, 0));
    keys(&mut app, "a");
    assert_eq!(folders(&app), ["lib"]);

    // The file changed itself: its comparison, in the same tree.
    app.save_place();
    fs::write(dir.join("lib/two.txt"), "changed\n").unwrap();
    let (app, _rx) = open();
    assert_eq!((on(&app).as_str(), app.block_count()), ("lib/two.txt", 1));
    assert_eq!(panel(&app), (TreeMode::Project, true));
}

/// A tree of the changes with none left is not shown, even if it was.
#[test]
fn no_empty_tree_of_changes() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let state = Temp(dir.with_extension("state"));
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    let (mut app, _rx) = reopened(&dir, &state);
    assert_eq!(panel(&app), (TreeMode::Changes, false));
    keys(&mut app, "t");
    app.save_place();
    let (app, _rx) = reopened(&dir, &state);
    assert_eq!(panel(&app), (TreeMode::Changes, true));
    git(&dir, &["commit", "-qam", "A"]);
    let (app, _rx) = reopened(&dir, &state);
    assert_eq!(panel(&app), (TreeMode::Changes, false));
    assert_eq!(on(&app), "a.txt");
}

/// The file on screen stays when it is committed, opened again or reloaded,
/// and is followed where a change moved it. One that is gone leaves the
/// first change, or nothing.
#[test]
fn the_same_file_wherever_it_is() {
    let text: String = (0..30).map(|i| format!("line {i} of it\n")).collect();
    let dir = repo(&[
        ("a/a.txt", "a\n"),
        ("b.txt", &text),
        ("c.txt", "c\n"),
        ("d.txt", "d\n"),
    ]);
    let state = Temp(dir.with_extension("state"));
    for (path, was) in [("a/a.txt", "a\n"), ("b.txt", &text), ("d.txt", "d\n")] {
        fs::write(dir.join(path), format!("{was}more\n")).unwrap();
    }
    let (mut left, _rx1) = reopened(&dir, &state);
    left.show_file("b.txt");
    left.focus = Focus::Tree;
    left.save_place();

    // Committed. The tree of the changes does not have it, so the keys go
    // to the diff: a folder would be on screen in its place.
    git(&dir, &["commit", "-q", "-m", "B", "b.txt"]);
    let (app, _rx2) = reopened(&dir, &state);
    left.reload().unwrap();
    for app in [&app, &left] {
        assert_eq!((on(app).as_str(), app.block_count()), ("b.txt", 0));
        assert_eq!(panel(app), (TreeMode::Changes, true));
        assert_eq!((app.focused(), app.shown_folder()), (Focus::Diff, None));
    }

    // Moved.
    git(&dir, &["mv", "b.txt", "moved.txt"]);
    let (mut app, _rx3) = reopened(&dir, &state);
    left.reload().unwrap();
    assert_eq!(
        (on(&app), on(&left)),
        ("moved.txt".into(), "moved.txt".into())
    );
    assert_eq!(
        app.flash.as_deref(),
        Some("Back where you left off: moved.txt, moved from b.txt")
    );
    app.save_place();

    // Deleted: shown as such, until that is committed.
    git(&dir, &["commit", "-qam", "Move"]);
    fs::write(dir.join("c.txt"), "changed\n").unwrap();
    fs::remove_file(dir.join("moved.txt")).unwrap();
    let (app, _rx4) = reopened(&dir, &state);
    assert_eq!(
        (on(&app), app.single()),
        ("moved.txt".into(), Some(crate::model::Side::Left))
    );
    git(&dir, &["commit", "-q", "-m", "Gone", "moved.txt"]);
    let (app, _rx5) = reopened(&dir, &state);
    assert_eq!((on(&app).as_str(), app.flash.is_some()), ("c.txt", false));
    git(&dir, &["commit", "-qam", "C"]);
    let (app, _rx6) = reopened(&dir, &state);
    assert!(app.file().is_none());
}

/// `]` and `[` go through the files of the tree on screen, `n` and `N`
/// through the changes whichever it is.
#[test]
fn files_of_the_tree_on_screen() {
    let names = ["a.txt", "b.txt", "c.txt", "d.txt", "lib/e.txt", "lib/f.txt"];
    let files: Vec<(&str, &str)> = names.iter().map(|n| (*n, "text\n")).collect();
    let dir = repo(&files);
    for changed in ["b.txt", "d.txt"] {
        fs::write(dir.join(changed), "changed\n").unwrap();
    }
    let (mut app, _rx) = review(&dir);
    let from = |app: &mut App, path: &str, press: &str| {
        app.show_file(path);
        keys(app, press);
        on(app)
    };

    // Every file: folders come first.
    app.show_file("a.txt");
    assert_eq!(panel(&app), (TreeMode::Project, true));
    assert_eq!(from(&mut app, "b.txt", "]"), "c.txt");
    assert!(draw(&mut app).contains("5/6 files"));
    assert!(draw(&mut app).contains("Project  2 changed"));
    assert_eq!(from(&mut app, "b.txt", "["), "a.txt");
    assert_eq!(from(&mut app, "b.txt", "n"), "d.txt");
    assert_eq!(from(&mut app, "c.txt", "n"), "d.txt");
    assert_eq!(from(&mut app, "c.txt", "N"), "b.txt");
    // Into a closed folder, and out of a selected one.
    assert_eq!(from(&mut app, "a.txt", "["), "lib/f.txt");
    assert_eq!(from(&mut app, "lib/f.txt", "]"), "a.txt");
    for (press, path) in [("]", "lib/e.txt"), ("[", "lib/e.txt")] {
        app.show_file("lib/e.txt");
        app.focus = Focus::Tree;
        assert!(app.select_folder("lib"));
        keys(&mut app, press);
        assert_eq!(on(&app), path);
    }
    assert_eq!(app.flash.as_deref(), Some("The first file of the project"));
    assert_eq!(from(&mut app, "d.txt", "]"), "d.txt");
    assert_eq!(app.flash.as_deref(), Some("The last file of the project"));
    // No changes that way: says where they are.
    assert_eq!(from(&mut app, "a.txt", "N"), "a.txt");
    assert_eq!(
        app.flash.as_deref(),
        Some("No changes above, 2 files with changes below")
    );

    // Without the tree, and in that of the changes: those only.
    keys(&mut app, "t");
    assert_eq!(from(&mut app, "b.txt", "]"), "d.txt");
    assert_eq!(from(&mut app, "c.txt", "["), "b.txt");
    assert!(draw(&mut app).contains("1/2 files"));
    keys(&mut app, "aa");
    assert_eq!(panel(&app), (TreeMode::Changes, true));
    assert_eq!(from(&mut app, "b.txt", "]"), "d.txt");

    // Nothing has changed at all.
    git(&dir, &["commit", "-qam", "All"]);
    app.reload().unwrap();
    keys(&mut app, "n");
    assert_eq!(app.flash.as_deref(), Some("No changes"));
}

/// `a` after a file found by name, in a review that hides the tree: the
/// tree of every file, not the empty one of the changes.
#[test]
fn every_file_from_a_hidden_tree() {
    let dir = repo(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "ob⏎");
    assert_eq!((on(&app).as_str(), app.show_tree), ("b.txt", false));
    keys(&mut app, "a");
    assert_eq!(panel(&app), (TreeMode::Project, true));
    assert_eq!(
        app.leaf_path(
            app.pane().tree.nodes[app.pane().tree.rows[app.pane().sel]]
                .file
                .unwrap()
        ),
        "b.txt"
    );
}

/// A file of long lines, one changed, and as many short ones after it.
fn long_lines() -> (String, String) {
    let line = |i: usize| format!("{i} {}\n", "lorem ipsum ".repeat(i % 13));
    let old: String = (0..150).map(line).collect();
    let new = old.replace("\n90 lorem", "\n90 dolor");
    (old, new)
}

/// The lines on screen on the right side: the number, where the line starts
/// there, and the row.
fn numbered(app: &mut App) -> Vec<(usize, usize)> {
    let nums = app.geom.right_nums;
    let frame = draw(app);
    let rows = frame.lines().skip(nums.y as usize).enumerate();
    rows.take(nums.height as usize)
        .filter_map(|(y, l)| {
            let num: String = l
                .chars()
                .skip(nums.x as usize)
                .take(nums.width as usize)
                .collect();
            Some((num.trim_matches(['▸', ' ']).parse().ok()?, y))
        })
        .collect()
}

/// Wrapping lines, and other widths once they are, leave the reader where
/// they were: at the difference, or at the line a third of the way down.
#[test]
fn wrapping_stays_in_place() {
    let (old, new) = long_lines();
    let dir = repo(&[("a.txt", &old)]);
    fs::write(dir.join("a.txt"), new).unwrap();
    let (mut app, _rx) = review(&dir);
    let a = app.geom.anchor() as usize;
    let at_anchor = |app: &mut App| {
        let on = numbered(app);
        on.iter().rev().find(|(_, y)| *y <= a).unwrap().0
    };
    // On the difference, which is line 91.
    assert_eq!((app.current_block(), at_anchor(&mut app)), (Some(0), 91));
    let before = app.top;
    keys(&mut app, "z");
    assert!(app.top > before);
    assert!(numbered(&mut app).contains(&(91, a)));
    assert_eq!(app.current_block(), Some(0));
    app.handle(Event::Resize(90, 40));
    let lower = app.geom.anchor() as usize;
    assert!(numbered(&mut app).contains(&(91, lower)));
    assert_eq!(app.current_block(), Some(0));
    app.handle(Event::Resize(120, 30));
    keys(&mut app, "z");
    assert_eq!((app.top, app.current_block()), (before, Some(0)));

    // Elsewhere: the same line, whichever way it is laid out.
    app.scroll(crate::model::Side::Right, -30);
    let (top, line) = (app.top, at_anchor(&mut app));
    keys(&mut app, "z");
    assert_eq!(at_anchor(&mut app), line);
    keys(&mut app, "z");
    assert_eq!(app.top, top);
    // The top stays the top.
    keys(&mut app, "gz");
    assert_eq!(app.top, 0);

    // `n` and `N` count from what is on screen, and go to its first row.
    keys(&mut app, "n");
    assert!(numbered(&mut app).contains(&(91, a)));
    keys(&mut app, "GN");
    assert!(numbered(&mut app).contains(&(91, a)));

    // Nothing is past the edge.
    keys(&mut app, "l");
    assert_eq!(app.hscroll, 0);
    assert!(app.flash.as_deref().unwrap().contains("wrap"));
}

/// The two sides stay row by row next to each other where the lines are the
/// same, also where only their spaces are.
#[test]
fn wrapped_sides_line_up() {
    let (old, _) = long_lines();
    let dir = repo(&[("a.txt", &old)]);
    let spaced = old.replace("lorem ipsum ", "lorem   ipsum   ");
    fs::write(dir.join("a.txt"), &spaced).unwrap();
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "zw");
    assert_eq!(app.block_count(), 0);
    let v = app.view().unwrap();
    assert!(v.rows_r.len() > v.rows_l.len());
    for line in 0..150 {
        use crate::model::Side;
        let (l, r) = (v.rows_l.first(line), v.rows_r.first(line));
        assert_eq!(v.map.convert(Side::Left, l as f64), r as f64);
        assert_eq!(v.map.convert(Side::Right, r as f64), l as f64);
    }
}

/// With lines wrapped, a text found far into a line is on screen, its row
/// marked, and the mark goes with it to another width.
#[test]
fn a_line_found_in_a_wrapped_one() {
    let line = format!("{}needle\n", "\tx".repeat(2000));
    let dir = repo(&[("a.txt", &line), ("b.txt", "b\n")]);
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    let (mut app, rx) = review(&dir);
    keys(&mut app, "z/needle⏎");
    answer(&mut app, &rx);
    keys(&mut app, "⏎");
    let found = |app: &mut App| {
        let frame = draw(app);
        let row = frame.lines().find(|l| l.contains("needle"));
        row.is_some_and(|l| l.contains('▸'))
    };
    assert!(found(&mut app), "{}", draw(&mut app));
    assert_eq!(app.hscroll, 0);
    app.handle(Event::Resize(90, 20));
    assert!(found(&mut app), "{}", draw(&mut app));
    keys(&mut app, "k");
    assert!(app.mark.is_none());
}

/// A reload, and opening the review again, go to the line that was at the
/// top, wrapped or not.
#[test]
fn wrapped_and_opened_again() {
    let (old, new) = long_lines();
    let dir = repo(&[("a.txt", &old)]);
    fs::write(dir.join("a.txt"), &new).unwrap();
    let state = Temp(dir.with_extension("state"));
    let open = |wrap| {
        let (mut app, _rx) = review(&dir);
        app.wrap = wrap;
        app.relayout();
        app.remember_in(Some(state.to_path_buf()));
        app.resume();
        app
    };
    let first = |app: &mut App| numbered(app)[0];

    let mut app = open(true);
    // On the difference first, the top in the middle of a line or not.
    app.save_place();
    assert_eq!(open(true).current_block(), Some(0));
    app.scroll(crate::model::Side::Right, 40);
    while first(&mut app).1 != 0 {
        app.scroll(crate::model::Side::Right, 1);
    }
    let (line, _) = first(&mut app);
    app.save_place();
    assert_eq!(first(&mut open(true)), (line, 0));
    assert_eq!(first(&mut open(false)), (line, 0));

    // A line before it got longer, and takes more rows.
    let longer = new.replace("\n3 lorem", &format!("\n3 {}lorem", "x ".repeat(300)));
    fs::write(dir.join("a.txt"), longer).unwrap();
    app.reload().unwrap();
    assert_eq!(first(&mut app), (line, 0));
}

/// A review of the branch, remembered in `state`.
fn branch_review(dir: &Path, state: &Path) -> App {
    let repo = Repo::discover(dir).unwrap();
    let spec = repo.spec(&[], false, true).unwrap();
    let files = repo.changes(&spec).unwrap();
    let (jobs, _) = channel();
    let (msgs, _) = channel();
    let mut app = App::new(1, Some(repo), spec, files, false, jobs, msgs);
    app.branch = true;
    app.asked = Some(super::Asked {
        revs: Vec::new(),
        staged: false,
    });
    app.remember_in(Some(state.to_path_buf()));
    app.start(Rect::new(0, 0, 120, 30));
    app
}

/// The file on screen.
fn on(app: &App) -> String {
    app.file().unwrap().path.clone()
}

/// The files marked as viewed.
fn viewed(app: &App) -> String {
    let mut v: Vec<_> = app.viewed.iter().cloned().collect();
    v.sort();
    v.join(" ")
}

/// `v` marks the files of a branch review, one after another; a mark is kept
/// for the next time and falls once either version changes.
#[test]
fn viewed_marks() {
    let dir = repo(&[
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("c.txt", "c\n"),
        ("d", "d\n"),
    ]);
    git(&dir, &["switch", "-q", "-c", "work"]);
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    fs::write(dir.join("b.txt"), "changed\n").unwrap();
    fs::remove_file(dir.join("c.txt")).unwrap();
    git(&dir, &["commit", "-qam", "Work"]);
    std::os::unix::fs::symlink("a.txt", dir.join("link")).unwrap();
    let state = Temp(dir.with_extension("state"));
    let open = || branch_review(&dir, &state);

    let mut app = open();
    keys(&mut app, "v");
    assert_eq!(
        (on(&app).as_str(), viewed(&app).as_str()),
        ("b.txt", "a.txt")
    );
    // The last one goes round to the first without a mark.
    keys(&mut app, "[v");
    assert_eq!((on(&app).as_str(), viewed(&app).as_str()), ("a.txt", ""));
    keys(&mut app, "]]vv");
    assert_eq!(
        (on(&app).as_str(), viewed(&app).as_str()),
        ("a.txt", "c.txt link")
    );
    keys(&mut app, "vv");
    assert_eq!(viewed(&app), "a.txt b.txt c.txt link");
    assert!(app.flash.as_deref().unwrap().contains("all 4"));
    let frame = draw(&mut app);
    assert!(
        frame.contains("4/4 viewed") && frame.contains("✓ a.txt"),
        "{frame}"
    );

    // Kept; a file that changed, or a link that leads elsewhere, is not.
    assert_eq!(viewed(&open()), "a.txt b.txt c.txt link");
    fs::write(dir.join("b.txt"), "changed again\n").unwrap();
    fs::remove_file(dir.join("link")).unwrap();
    std::os::unix::fs::symlink("d", dir.join("link")).unwrap();
    app.reload().unwrap();
    assert_eq!(viewed(&app), "a.txt c.txt");
    assert!(
        app.flash
            .as_deref()
            .unwrap()
            .contains("2 viewed files have changed")
    );
    let app = open();
    assert_eq!(viewed(&app), "a.txt c.txt");
    assert!(
        app.flash
            .as_deref()
            .unwrap()
            .contains("2 viewed files have changed")
    );

    // Committing what was viewed changes nothing in it.
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "More"]);
    assert_eq!(viewed(&open()), "a.txt c.txt");

    // Written after it was opened: not marked, but shown anew.
    let mut app = open();
    keys(&mut app, "]");
    fs::write(dir.join("b.txt"), "not seen\n").unwrap();
    keys(&mut app, "v");
    assert_eq!(
        (on(&app).as_str(), viewed(&app).as_str()),
        ("b.txt", "a.txt c.txt")
    );
    assert_eq!(app.view().unwrap().right[0], "not seen");

    // The mode alone changes too.
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(dir.join("a.txt"), mode).unwrap();
    assert_eq!(viewed(&open()), "c.txt");

    // Only in branch reviews.
    let (mut app, _rx) = review(&dir);
    keys(&mut app, "v");
    assert!(app.flash.as_deref().unwrap().contains("--branch"));
    assert_eq!(viewed(&app), "");
}

/// `v` on a folder of the tree is for every changed file in it.
#[test]
fn viewed_folders() {
    let dir = repo(&[
        ("api/v1/one.txt", "1\n"),
        ("api/v1/two.txt", "2\n"),
        ("api/list.txt", "3\n"),
        ("api/same.txt", "4\n"),
        ("apis.txt", "5\n"),
        ("docs/same.txt", "6\n"),
        ("web/page.txt", "7\n"),
    ]);
    git(&dir, &["switch", "-q", "-c", "work"]);
    let changed = ["api/v1/one.txt", "api/v1/two.txt", "api/list.txt"];
    for p in changed.iter().chain(&["apis.txt", "web/page.txt"]) {
        fs::write(dir.join(p), "changed\n").unwrap();
    }
    let state = Temp(dir.with_extension("state"));
    let open = || branch_review(&dir, &state);
    let said = |app: &App| app.flash.clone().unwrap_or_default();
    let all = "api/list.txt api/v1/one.txt api/v1/two.txt";

    // From the first file, api/v1/one.txt, up to `v1`, closed, then marked:
    // on to the next file outside it.
    let mut app = open();
    assert_eq!(app.focused(), Focus::Tree);
    keys(&mut app, "khv");
    assert_eq!(viewed(&app), "api/v1/one.txt api/v1/two.txt");
    assert_eq!(on(&app), "api/list.txt");
    assert_eq!(said(&app), "Viewed 2 files in api/v1, 2 of 5");
    let frame = draw(&mut app);
    assert!(
        frame.contains("▸ v1 ✓") && !frame.contains("▾ api ✓"),
        "{frame}"
    );

    // A folder with some marked: the rest are, and `apis.txt` is not in it.
    keys(&mut app, "gv");
    assert_eq!(viewed(&app), all);
    assert_eq!(on(&app), "web/page.txt");
    assert_eq!(said(&app), "Viewed 1 file in api, 3 of 5");
    assert!(draw(&mut app).contains("▾ api ✓"));
    assert_eq!(viewed(&open()), all);

    // With the keys going to the diff, `v` is for the file on screen.
    keys(&mut app, "gfv");
    assert_eq!(on(&app), "apis.txt");
    assert_eq!(viewed(&app), format!("{all} web/page.txt"));

    // All marked: the marks come off, those of the folder only.
    keys(&mut app, "fgv");
    assert_eq!(viewed(&app), "web/page.txt");
    assert_eq!(said(&app), "No longer marked as viewed: 3 files in api");
    assert_eq!(app.pane().selected_folder(), Some("api"));
    assert_eq!(viewed(&open()), "web/page.txt");

    // Among every file of the project, only the changed ones count.
    keys(&mut app, "agv");
    assert_eq!(viewed(&app), format!("{all} web/page.txt"));
    let row = |app: &App, path: &str| {
        let tree = &app.pane().tree;
        let at = |&id: &usize| tree.nodes[id].path == path;
        tree.rows.iter().position(at).unwrap()
    };
    let docs = row(&app, "docs");
    app.tree_select(docs);
    keys(&mut app, "v");
    assert_eq!(said(&app), "Nothing has changed in docs");
    keys(&mut app, "agv");
    assert_eq!(viewed(&app), "web/page.txt");

    // Written after it was opened: not marked but shown anew; one that was
    // not opened is marked as it is.
    let mut app = open();
    app.open_path("api/v1/two.txt");
    fs::write(dir.join("api/v1/two.txt"), "not seen\n").unwrap();
    fs::write(dir.join("api/list.txt"), "not opened\n").unwrap();
    keys(&mut app, "gv");
    assert_eq!(viewed(&app), "api/list.txt api/v1/one.txt web/page.txt");
    assert_eq!(on(&app), "api/v1/two.txt");
    assert_eq!(app.view().unwrap().right[0], "not seen");
    assert_eq!(
        said(&app),
        "Viewed 2 files in api, 3 of 5. Changed since opened: 1 file, reloaded, not marked"
    );

    // A repository in the folder cannot be marked; the rest is.
    let sub = dir.join("docs/sub");
    fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q"]);
    git(&sub, &["commit", "-q", "--allow-empty", "-m", "Inside"]);
    fs::write(dir.join("docs/same.txt"), "changed\n").unwrap();
    git(&dir, &["add", "docs"]);
    let mut app = open();
    let docs = row(&app, "docs");
    app.tree_select(docs);
    keys(&mut app, "v");
    assert_eq!(on(&app), "docs/sub");
    assert_eq!(
        said(&app),
        "Viewed 1 file in docs, 4 of 7. Cannot be marked as viewed: 1 file"
    );
    app.tree_select(docs);
    keys(&mut app, "v");
    assert_eq!(said(&app), "Cannot be marked as viewed: 1 file");
    assert!(app.is_viewed("docs/same.txt") && !app.is_folder_viewed("docs"));
}

/// `n` and `N` pass by the viewed files while others are left; `]` and `[`
/// go through all.
#[test]
fn differences_not_viewed() {
    let two = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    let dir = repo(&[
        ("a.txt", "a\n"),
        ("b.txt", two),
        ("c.txt", "c\n"),
        ("d.txt", two),
        ("e.txt", "e\n"),
    ]);
    git(&dir, &["switch", "-q", "-c", "work"]);
    for p in ["a.txt", "c.txt", "e.txt"] {
        fs::write(dir.join(p), "changed\n").unwrap();
    }
    for p in ["b.txt", "d.txt"] {
        let text = two.replace('2', "two").replace('8', "eight");
        fs::write(dir.join(p), text).unwrap();
    }
    let state = Temp(dir.with_extension("state"));
    let mut app = branch_review(&dir, &state);
    let said = |app: &App| app.flash.clone().unwrap_or_default();

    // b and c viewed: from a to the first difference of d, and back.
    keys(&mut app, "]vv[[[");
    assert_eq!(
        (on(&app).as_str(), viewed(&app).as_str()),
        ("a.txt", "b.txt c.txt")
    );
    keys(&mut app, "n");
    assert_eq!((on(&app).as_str(), app.current_block()), ("d.txt", Some(0)));
    keys(&mut app, "N");
    assert_eq!(on(&app), "a.txt");
    keys(&mut app, "N");
    assert_eq!(said(&app), "Nothing left above, 2 not viewed below");
    // Backwards it is the last difference of a file, as ever.
    keys(&mut app, "]]]]N");
    assert_eq!((on(&app).as_str(), app.current_block()), ("d.txt", Some(1)));

    // The other keys go into them, and there `n` goes through the
    // differences before it leaves.
    keys(&mut app, "[[");
    assert_eq!((on(&app).as_str(), app.current_block()), ("b.txt", Some(0)));
    keys(&mut app, "n");
    assert_eq!((on(&app).as_str(), app.current_block()), ("b.txt", Some(1)));
    keys(&mut app, "n");
    assert_eq!(on(&app), "d.txt");

    // Nothing left on one side: says how many there are on the other.
    keys(&mut app, "]v");
    assert_eq!(viewed(&app), "b.txt c.txt e.txt");
    assert_eq!(on(&app), "a.txt");
    keys(&mut app, "nnn");
    assert_eq!(on(&app), "d.txt");
    assert_eq!(said(&app), "Nothing left below, 1 not viewed above");
    keys(&mut app, "[[[v");
    assert_eq!(viewed(&app), "a.txt b.txt c.txt e.txt");
    keys(&mut app, "[N");
    assert_eq!(on(&app), "c.txt");
    assert_eq!(said(&app), "Nothing left above, 1 not viewed below");
    keys(&mut app, "nN");
    assert_eq!(on(&app), "d.txt");
    assert_eq!(said(&app), "All the other files are viewed");

    // All viewed: through every file again.
    keys(&mut app, "v");
    assert_eq!(app.viewed_count(), 5);
    keys(&mut app, "[[[n");
    assert_eq!(on(&app), "b.txt");
    keys(&mut app, "N");
    assert_eq!(on(&app), "a.txt");
}

/// A folder selected in the tree is on screen in place of the file opened
/// last, and the keys start from it.
#[test]
fn folders_on_screen() {
    let long: String = (0..200).map(|i| format!("{i}\n")).collect();
    let dir = repo(&[
        ("api/v1/one.txt", &long),
        ("api/v1/two.txt", "2\n"),
        ("docs/same.txt", "3\n"),
        ("web/page.txt", "4\n"),
        ("web/same.txt", "5\n"),
        ("z.txt", "6\n"),
    ]);
    fs::write(
        dir.join("api/v1/one.txt"),
        long.replace("\n50\n", "\nfifty\n")
            .replace("\n150\n", "\n!\n"),
    )
    .unwrap();
    fs::remove_file(dir.join("api/v1/two.txt")).unwrap();
    fs::write(dir.join("web/page.txt"), "changed\n").unwrap();
    fs::write(dir.join("web/new.txt"), "new\n").unwrap();
    fs::write(dir.join("z.txt"), "changed\n").unwrap();
    let (mut app, _rx) = review(&dir);
    let folder = |app: &App| app.shown_folder().map(str::to_string);
    let select = |app: &mut App, path: &str| {
        assert_eq!(app.focused(), Focus::Tree);
        assert!(app.select_folder(path), "{path}");
        assert_eq!(app.shown_folder(), Some(path));
    };

    // The file's place is kept while the folder is on screen.
    keys(&mut app, "n");
    assert_eq!(app.current_block(), Some(1));
    let top = app.top;
    keys(&mut app, "fk");
    assert_eq!(folder(&app).as_deref(), Some("api/v1"));
    let frame = draw(&mut app);
    assert!(
        frame.contains("2 changed files: 1 modified, 1 deleted"),
        "{frame}"
    );
    assert!(!frame.contains("fifty"), "{frame}");
    assert!(frame.contains("–/5 files"), "{frame}");
    let wheel = |app: &mut App, kind| {
        app.handle(Event::Mouse(MouseEvent {
            kind,
            column: 80,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }));
    };
    wheel(&mut app, MouseEventKind::ScrollDown);
    wheel(&mut app, MouseEventKind::ScrollRight);
    assert_eq!((app.top, app.hscroll), (top, 0));

    // Closed, then back to the file, by key or by a click: the folder opens
    // again, as the file is in it.
    keys(&mut app, "h");
    assert!(draw(&mut app).contains("Enter  open the folder"));
    keys(&mut app, "f");
    assert_eq!((folder(&app), app.focused()), (None, Focus::Diff));
    assert_eq!((on(&app).as_str(), app.top), ("api/v1/one.txt", top));
    assert!(app.pane().selected_folder().is_none());
    keys(&mut app, "fk");
    assert!(folder(&app).is_some());
    wheel(&mut app, MouseEventKind::Down(MouseButton::Left));
    assert_eq!((folder(&app), app.focused()), (None, Focus::Diff));
    assert_eq!((on(&app).as_str(), app.top), ("api/v1/one.txt", top));
    assert!(app.pane().selected_folder().is_none());

    // Forward goes into the folder, back to the file before it.
    keys(&mut app, "f");
    for (press, file) in [
        ("n", "web/new.txt"),
        ("]", "web/new.txt"),
        ("N", "api/v1/two.txt"),
        ("[", "api/v1/two.txt"),
    ] {
        select(&mut app, "web");
        keys(&mut app, press);
        assert_eq!((on(&app).as_str(), folder(&app)), (file, None), "{press}");
    }

    // The tree of every file keeps the folder; one without changes is
    // between those around it.
    select(&mut app, "web");
    keys(&mut app, "a");
    assert_eq!(folder(&app).as_deref(), Some("web"));
    select(&mut app, "docs");
    assert!(draw(&mut app).contains("No changes"));
    keys(&mut app, "n");
    assert_eq!(on(&app), "web/new.txt");
    select(&mut app, "docs");
    keys(&mut app, "N");
    assert_eq!(on(&app), "api/v1/two.txt");
    // Only that tree has it.
    select(&mut app, "docs");
    keys(&mut app, "a");
    assert_eq!((folder(&app), on(&app).as_str()), (None, "api/v1/two.txt"));

    // A reload keeps it, while there are changes in it.
    select(&mut app, "web");
    keys(&mut app, "r");
    assert_eq!(folder(&app).as_deref(), Some("web"));
    fs::remove_file(dir.join("web/new.txt")).unwrap();
    fs::write(dir.join("web/page.txt"), "4\n").unwrap();
    keys(&mut app, "r");
    assert_eq!((folder(&app), on(&app).as_str()), (None, "api/v1/two.txt"));

    // Without the tree there is a file on screen, the one selected.
    select(&mut app, "api/v1");
    keys(&mut app, "tt");
    assert_eq!((folder(&app), app.focused()), (None, Focus::Diff));
    assert!(app.pane().selected_folder().is_none());
}
