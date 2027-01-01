//! Snapshot tests: the viewer runs on a small repository made here, renders
//! one frame (`--snapshot <file>.cells`, after the keys given) and the frame
//! is compared with the one stored in `tests/snapshots/`.
//!
//! A frame holds the text and a map of the background colors (see
//! `snapshot::to_cells`). After a change that is meant to alter the screen,
//! run `cargo insta review` (or `INSTA_UPDATE=always cargo test`) and check
//! the new frames before keeping them.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;

/// Runs the viewer and returns the frame it renders.
fn frame(dir: &Path, args: &[&str], keys: &str, size: &str) -> String {
    // Most keys here are for the diff.
    let args = [&["--focus", "diff"], args].concat();
    frame_with(dir, &args, keys, size, &[])
}

fn frame_with(dir: &Path, args: &[&str], keys: &str, size: &str, env: &[(&str, &str)]) -> String {
    static N: AtomicUsize = AtomicUsize::new(0);
    let out_dir = root().join("frames");
    fs::create_dir_all(&out_dir).unwrap();
    let out = out_dir.join(format!("{}.cells", N.fetch_add(1, Ordering::Relaxed)));
    let mut cmd = clean(env!("CARGO_BIN_EXE_seamdiff"), &root());
    cmd.current_dir(dir)
        .args(args)
        .args(["--snapshot".as_ref(), out.as_os_str()])
        .args(["--size", size]);
    if !keys.is_empty() {
        cmd.args(["--keys", keys]);
    }
    cmd.envs(env.iter().copied());
    let res = cmd.output().expect("seamdiff runs");
    assert!(
        res.status.success(),
        "seamdiff {args:?} failed: {}",
        String::from_utf8_lossy(&res.stderr)
    );
    fs::read_to_string(&out).unwrap()
}

macro_rules! shot {
    ($name:ident, $args:expr, $keys:expr) => {
        shot!($name, $args, $keys, "160x40");
    };
    ($name:ident, $args:expr, $keys:expr, $size:expr) => {
        #[test]
        fn $name() {
            insta::assert_snapshot!(frame(shop(), &$args, $keys, $size));
        }
    };
}

// The working tree against HEAD, file by file (the tree sorts them:
// assets/logo.bin, docs/delivery.md, src/cart.ts, src/catalog.ts,
// src/discount.ts, src/legacy.ts, src/validate.ts).
shot!(worktree_first_file, [], "");
shot!(worktree_second_file, [], "]");
shot!(worktree_third_file, [], "] ]");
shot!(worktree_fourth_file, [], "] ] ]");
shot!(worktree_fifth_file, [], "] ] ] ]");
shot!(worktree_sixth_file, [], "] ] ] ] ]");
shot!(worktree_seventh_file, [], "] ] ] ] ] ]");
shot!(worktree_last_file_back, [], "[");

// Changes inside a text file (`src/cart.ts`, third in the tree).
shot!(cart_next_change, [], "] ] n");
shot!(cart_next_change_twice, [], "] ] n n");
shot!(cart_ignore_whitespace, [], "] ] w");
shot!(cart_scroll_sideways, [], "] ] l l");
shot!(cart_narrow, [], "] ]", "80x24");
// Long lines wrapped: a changed file and a new one, alone.
shot!(wrap_cart, [], "] ] z", "100x30");
shot!(wrap_new_file, [], "] ] ] ] z", "60x16");

// Options and panels.
shot!(prev_change_wraps, [], "N");
shot!(help, [], "?");
shot!(tree_hidden, [], "t");
// A folder of the tree, in place of the file opened last.
shot!(folder, [], "] ] tab k");
shot!(folder_closed_wide, [], "] ] tab k h", "220x16");
shot!(folder_back_to_the_file, [], "] ] n tab k h tab");
shot!(tree_focus_moves, [], "tab j j enter");
shot!(cyrillic_layout, [], "т");
shot!(narrow, [], "", "80x24");
shot!(wide_and_short, [], "", "220x16");

// The pointer on the shop: the tree's rows start at row 2 (assets, logo.bin,
// docs, delivery.md, src, cart.ts, ...); the toolbar's buttons are at
// columns 2 (previous change), 5 (next change), 11 (previous file) and 23
// (next file).
shot!(click_tree_file, [], "click:10,7");
shot!(click_tree_folder_folds, [], "click:5,2");
shot!(click_next_file, [], "click:23,0");
shot!(click_prev_file, [], "] ] click:11,0");
shot!(click_next_change, [], "click:5,0");
shot!(click_prev_change, [], "] ] n n click:2,0");
shot!(click_closes_help, [], "? click:80,20");

// Other comparisons.
shot!(staged, ["--staged"], "");
shot!(staged_second_file, ["--staged"], "]");
shot!(branch, ["--branch"], "");
shot!(branch_viewed, ["--branch"], "v v");
// Up from src/cart.ts to its folder.
shot!(branch_viewed_folder, ["--branch"], "] ] tab k v");
shot!(branch_folder, ["--branch"], "] ] v tab k k");
shot!(branch_folder_all_viewed, ["--branch"], "] ] tab k v j j j");
shot!(viewed_needs_a_branch, [], "v");
shot!(range, ["main..feature/cart"], "");
shot!(range_merge_base, ["main...feature/cart"], "");
shot!(two_revisions, ["feature/cart", "main"], "");
shot!(one_revision, ["main"], "");

// An untracked repository inside shows as a folder with a name, opened
// with a note (it was a row without a name).
#[test]
fn nested_repository() {
    insta::assert_snapshot!(frame(nested_repo(), &[], "]", "100x12"));
}

// Every file of the project (`a`). Its tree: assets, logo.bin, docs,
// delivery.md, lib (closed: no changes in it), src and its files, README.md.
shot!(project_tree, [], "a");
shot!(project_and_back, [], "a a");
shot!(project_unchanged_file, [], "a G");
shot!(project_unchanged_ignore_whitespace, [], "a G w");
shot!(project_next_from_last, [], "a G ]");
shot!(project_prev_from_last, [], "a G [");
// src/coupon.ts did not change in the working tree: between catalog.ts and
// discount.ts. `]` and `[` go through every file here, `n` the changes.
shot!(project_next_from_unchanged, [], "a j j j j j j ]");
shot!(project_prev_from_unchanged, [], "a j j j j j j [");
shot!(project_next_change_from_unchanged, [], "a G tab n");
shot!(project_click_file, [], "a click:10,13");
shot!(project_unchanged_then_changes, [], "a G a");
shot!(project_staged, ["--staged"], "a");
shot!(project_range, ["main..feature/cart"], "a");
shot!(project_narrow, [], "a", "60x20");

// The finder (`o`, `Ctrl+P`).
shot!(finder_open, [], "o");
shot!(finder_ctrl_p, [], "c-p");
shot!(finder_query, [], "o c a r t");
shot!(finder_opens_a_change, [], "o c a r t enter");
// README.md did not change: the tree turns to the project's, to show it.
shot!(finder_opens_unchanged, [], "o r e a d enter");
shot!(finder_moves, [], "o down down");
shot!(finder_moves_and_opens, [], "o down down enter");
shot!(finder_no_match, [], "o x q z");
shot!(finder_wrong_layout, [], "o с ф к е");
shot!(finder_closes_ctrl_g, [], "o c a c-g");
shot!(finder_closes_esc, [], "o c a esc");
shot!(finder_clears_ctrl_u, [], "o c a c-u");
// The first Backspace takes the letter, the second closes the finder; the
// third, as if held down, does nothing (no "not opened from a list").
shot!(finder_backspace, [], "o c backspace backspace backspace");
shot!(finder_f5_reloads, [], "o c a f5");
shot!(finder_click_opens, [], "o c a r t click:40,4");
shot!(finder_click_outside_closes, [], "o click:2,38");
shot!(finder_narrow, [], "o c a", "60x16");

#[test]
fn finder_hidden_characters() {
    let dir = root().join("odd-names");
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    write(&dir, "notes/a\u{202E}gpj.md", "# A\n");
    write(&dir, "notes/b.md", "# B\n");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "Notes"]);
    write(&dir, "notes/b.md", "# B\nmore\n");
    insta::assert_snapshot!(frame(&dir, &[], "o n o t", "100x12"));
}

/// Variation selectors after ASCII, two in a row, and characters with no
/// width at all are tagged; an emoji's own selector is not.
#[test]
fn hidden_selectors() {
    let dir = root().join("selectors");
    write(&dir, "old.js", "let admin = 1;\n");
    write(
        &dir,
        "new.js",
        "let admin = 1;\nlet admin\u{FE01} = 2;\nconst s = 'x\u{E0100}\u{E0101}';\nok('\u{2764}\u{FE0F}');\nnote('\u{1D173}');\n",
    );
    insta::assert_snapshot!(frame(&dir, &["--files", "old.js", "new.js"], "", "100x8"));
}

// The text search (`/`): "sum" is in src/cart.ts, src/coupon.ts (did not
// change in the working tree) and src/discount.ts.
shot!(search_open, [], "/");
shot!(search_found, [], "/ s u m enter");
shot!(search_goes_to_line, [], "/ s u m enter down enter");
shot!(
    search_unchanged_file,
    [],
    "/ f u n c t i o n space c o u p o n enter enter"
);
shot!(search_nothing, [], "/ q q z enter");
shot!(search_case, [], "/ S U M enter");
shot!(search_staged, ["--staged"], "/ s u m enter");
shot!(search_range, ["main..feature/cart"], "/ s u m enter");
shot!(search_again_keeps_query, [], "/ s u m enter esc /");
shot!(search_closes_ctrl_g, [], "/ s u c-g");
shot!(search_wrong_layout_key, [], ".");
shot!(search_f5_reloads, [], "/ s u m enter f5");

#[test]
fn search_overrides_repository_settings() {
    let dir = root().join("grep-config");
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "grep.column", "true"]);
    git(&dir, &["config", "submodule.recurse", "true"]);
    git(&dir, &["config", "grep.patternType", "perl"]);
    write(&dir, "a.txt", "one total\n");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "A"]);
    write(&dir, "a.txt", "one total\ntwo a.b\n");
    write(&dir, "new.txt", "total: a:b\n");
    insta::assert_snapshot!(frame(&dir, &[], "/ t o t a l enter", "100x12"));
    // As text, not a pattern: "a.b" does not find "a:b".
    insta::assert_snapshot!(frame(&dir, &[], "/ a . b enter", "100x12"));
}

// Found by review.
// A line found is marked in its own file only.
shot!(
    search_mark_stays,
    [],
    "/ f u n c t i o n space c o u p o n enter enter ]"
);
// Typed after a search: the lines are still those of the last one.
shot!(search_edited, [], "/ s u m enter c-u c a r t");
// Backspace held down after it closed the finder does nothing more.
shot!(
    finder_backspace_held,
    [],
    "o c backspace backspace backspace backspace backspace"
);
// A path typed with a Russian layout on: `ыкс.сфкеюеы` is `src/cart.ts`.
shot!(finder_wrong_layout_path, [], "o ы к с . с ф к е ю е ы");
// Too small for the windows: they do not open.
shot!(finder_too_small, [], "o", "60x7");
shot!(help_short_screen, [], "?", "120x30");
// Taller than the screen: it scrolls, and says there is more.
shot!(help_scrolled, [], "? G", "100x24");
shot!(shift_f5_fetches, ["--branch"], "s-f5");
// A long query searched, then edited: the note on the right keeps to its
// half of the line.
shot!(
    search_long_note,
    [],
    "/ a b c d e f g h i j a b c d e f g h i j a b c d e f g h i j a b c d e f g h i j a b c d e f g h i j a b c d e f g h i j enter z",
    "100x14"
);

#[test]
fn unchanged_binary_file() {
    let dir = root().join("binary");
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    write(&dir, "logo.bin", [0u8, 1, 2, 0, 3]);
    write(&dir, "notes.txt", "a\n");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "Start"]);
    write(&dir, "notes.txt", "b\n");
    insta::assert_snapshot!(frame(&dir, &[], "a k", "100x8"));
}

/// A branch whose base moved on in origin since it began: someone pushed
/// a change to the same line of `a.txt`. The review fetches it, and a merge
/// would conflict in `a.txt` (not in `b.txt`).
fn conflicts_repo(name: &str) -> PathBuf {
    {
        let top = root().join(name);
        let origin = top.join("origin.git");
        let work = top.join("work");
        let other = top.join("other");
        fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(&top, &["clone", "-q", origin.to_str().unwrap(), "work"]);
        write(&work, "a.txt", "one\ntwo\nthree\n");
        write(&work, "b.txt", "left alone\n");
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "Start"]);
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["remote", "set-head", "origin", "main"]);
        git(&work, &["switch", "-q", "-c", "feat"]);
        write(&work, "a.txt", "one\nmine\nthree\n");
        write(&work, "b.txt", "changed here\n");
        git(&work, &["commit", "-q", "-am", "Mine"]);
        git(&top, &["clone", "-q", origin.to_str().unwrap(), "other"]);
        write(&other, "a.txt", "one\ntheirs\nthree\n");
        git(&other, &["commit", "-q", "-am", "Theirs"]);
        git(&other, &["push", "-q", "origin", "main"]);
        work
    }
}

#[test]
fn conflicts_after_fetch() {
    insta::assert_snapshot!(frame(
        &conflicts_repo("conflicts-wide"),
        &["--branch", "--fetch"],
        "",
        "140x10"
    ));
}

#[test]
fn conflicts_on_a_narrow_screen() {
    insta::assert_snapshot!(frame(
        &conflicts_repo("conflicts-narrow"),
        &["--branch", "--fetch"],
        "",
        "90x10"
    ));
}

/// A plain review (HEAD ↔ working tree) checks for conflicts too: the
/// file that would conflict is committed, so not in the tree, and the
/// message after the fetch names it.
#[test]
fn conflicts_in_a_plain_review() {
    let dir = conflicts_repo("conflicts-plain");
    fs::write(dir.join("b.txt"), "b changed again\n").unwrap();
    insta::assert_snapshot!(frame(&dir, &["--fetch"], "", "140x10"));
}

/// The file that would conflict, opened from the tree of every file: not
/// changed here, and still labelled in its header.
#[test]
fn conflicts_on_an_unchanged_file() {
    let dir = conflicts_repo("conflicts-unchanged");
    fs::write(dir.join("b.txt"), "b changed again\n").unwrap();
    insta::assert_snapshot!(frame(&dir, &["--fetch"], "a k", "140x10"));
}

/// F fetches in a plain review as well.
#[test]
fn f_fetches_in_a_plain_review() {
    insta::assert_snapshot!(frame(
        &conflicts_repo("conflicts-plain-f"),
        &[],
        "F",
        "140x10"
    ));
}

/// A project with folders that hold no changes: its tree is app, main.ts,
/// lib (closed), README.md; lib holds format (closed) and money.ts.
fn folders_frame(keys: &str) -> String {
    frame(folders_repo(), &[], keys, "100x14")
}

#[test]
fn project_folders_closed() {
    insta::assert_snapshot!(folders_frame("a"));
}

#[test]
fn project_folder_opens() {
    insta::assert_snapshot!(folders_frame("a j l j j"));
}

#[test]
fn project_reload_keeps_folders() {
    insta::assert_snapshot!(folders_frame("a j l j j r"));
}

/// The long catalog alone, for scrolling.
fn catalog_frame(keys: &str) -> String {
    frame(long_repo(), &[], keys, "160x40")
}

macro_rules! long {
    ($name:ident, $keys:expr) => {
        #[test]
        fn $name() {
            insta::assert_snapshot!(catalog_frame($keys));
        }
    };
}

long!(long_top, "");
long!(long_next_change, "n");
long!(long_second_change, "n n");
long!(long_third_change, "n n n");
long!(long_prev_change_from_top, "N");
long!(long_lines, "j j j");
long!(long_page, "pgdn");
long!(long_pages, "pgdn pgdn pgdn");
long!(long_half_pages, "d d u");
long!(long_end, "G");
long!(long_end_and_home, "G g");
long!(long_left_side, "s pgdn");
long!(long_left_side_lines, "s j j j j j");
long!(long_scroll_back_from_end, "G pgup");

// The pointer on the long file: the left editor spans columns 1 to 73, the
// right one 86 to 158, the scroll bar is column 159, rows 2 to 38.
long!(long_wheel_left_side, "wheel-down:40,20 wheel-down:40,20");
long!(long_wheel_right_side, "wheel-down:120,20 wheel-down:120,20");
long!(long_wheel_back_up, "pgdn wheel-up:40,20");
long!(long_shift_wheel_sideways, "shift-wheel-down:40,20");
long!(long_wheel_right, "wheel-right:40,20");
long!(long_scrollbar_click, "click:159,30");
long!(
    long_scrollbar_drag,
    "press:159,10 drag:159,25 drag:159,35 release:159,35"
);
long!(long_drag_without_press, "drag:159,30");
long!(long_click_picks_keyboard_side, "click:40,20 j j j");

/// Two files compared with `--files`, outside any repository.
fn files_frame(keys: &str) -> String {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let dir = root().join("pair");
        write(&dir, "old/cart.ts", CART);
        write(&dir, "new/cart.ts", CART_EDITED);
        dir
    });
    frame(
        dir,
        &["--files", "old/cart.ts", "new/cart.ts"],
        keys,
        "160x40",
    )
}

/// Two files deep in folders: the headers keep their names.
#[test]
fn files_with_long_paths() {
    let dir = root().join("pair-deep/a/rather/long/folder/name/for/the/test");
    write(&dir, "old/cart.ts", "one\n");
    write(&dir, "new/cart.ts", "two\n");
    let old = dir.join("old/cart.ts");
    let new = dir.join("new/cart.ts");
    insta::assert_snapshot!(frame(
        &dir,
        &["--files", old.to_str().unwrap(), new.to_str().unwrap()],
        "",
        "100x6"
    ));
}

#[test]
fn files_pair() {
    insta::assert_snapshot!(files_frame(""));
}

#[test]
fn files_pair_next_change() {
    insta::assert_snapshot!(files_frame("n n"));
}

#[test]
fn files_pair_ignore_whitespace() {
    insta::assert_snapshot!(files_frame("w"));
}

#[test]
fn files_pair_no_project() {
    insta::assert_snapshot!(files_frame("a"));
}

#[test]
fn project_of_a_clean_repository() {
    insta::assert_snapshot!(frame(&projects().join("alpha"), &[], "a j", "100x12"));
}

#[test]
fn nothing_changed() {
    let dir = root().join("clean");
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    write(&dir, "notes.txt", "one\ntwo\n");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "Notes"]);
    insta::assert_snapshot!(frame(&dir, &[], "", "100x20"));
}

#[test]
fn no_commits_yet() {
    let dir = root().join("fresh");
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    write(&dir, "hello.txt", "hello\n");
    insta::assert_snapshot!(frame(&dir, &[], "", "100x20"));
}

/// A folder holding repositories, opened from herdr: the list to pick from.
fn list_frame(keys: &str) -> String {
    let dir = projects();
    let cwd = dir.to_str().unwrap();
    frame_with(
        dir,
        &[],
        keys,
        "100x20",
        &[("SEAMDIFF_PICK", "{}"), ("SEAMDIFF_CWD", cwd)],
    )
}

#[test]
fn repository_list() {
    insta::assert_snapshot!(list_frame(""));
}

#[test]
fn repository_list_down() {
    insta::assert_snapshot!(list_frame("j"));
}

#[test]
fn repository_list_wheel() {
    insta::assert_snapshot!(list_frame("wheel-down:20,5"));
}

/// Tabs are 2 columns wide unless `tab_width` in config.env or, before it,
/// `--tab-width` says otherwise.
#[test]
fn tab_widths() {
    let dir = root().join("tab-widths");
    write(&dir, "a.txt", "");
    write(&dir, "b.txt", "\tone\n\t\ttwo\nx\tthree\n");
    write(&dir, "config/config.env", "tab_width=4\n");
    write(&dir, "wrong/config.env", "tab_width=0\n");
    // The columns at which the words start, from the start of the code.
    let columns = |args: &[&str], config: Option<&str>| {
        let args = [&["--files", "a.txt", "b.txt"], args].concat();
        let config = config.map(|c| dir.join(c).display().to_string());
        let env: Vec<_> = config
            .iter()
            .map(|c| ("HERDR_PLUGIN_CONFIG_DIR", c.as_str()))
            .collect();
        let frame = frame_with(&dir, &args, "", "120x20", &env);
        let at = |word: &str| {
            let line = frame.lines().find(|l| l.contains(word)).expect(word);
            line[..line.find(word).unwrap()].chars().count()
        };
        let x = at("x ");
        ["one", "two", "three"].map(|w| at(w) - x)
    };
    assert_eq!(columns(&[], None), [2, 4, 2]);
    assert_eq!(columns(&[], Some("config")), [4, 8, 4]);
    assert_eq!(columns(&["--tab-width", "8"], Some("config")), [8, 16, 8]);
    assert_eq!(columns(&["--tab-width", "1"], None), [1, 2, 2]);
    // Not a width: as if not set.
    assert_eq!(columns(&[], Some("wrong")), [2, 4, 2]);
}

/// The keys go to the tree at first, unless `focus` in config.env or, before
/// it, `--focus` says otherwise.
#[test]
fn focus_at_first() {
    let dir = root().join("focus-config");
    write(&dir, "config.env", "focus=diff\n");
    let dir = dir.display().to_string();
    let config = [("HERDR_PLUGIN_CONFIG_DIR", dir.as_str())];
    // The second file is on screen when `j` went to the tree.
    let second = |args: &[&str], env: &[(&str, &str)]| {
        let frame = frame_with(shop(), args, "j j", "160x40", env);
        let first = frame_with(shop(), args, "", "160x40", env);
        assert!(first.contains("1/7 files"), "{first}");
        !frame.contains("1/7 files")
    };
    assert!(second(&[], &[]));
    assert!(!second(&[], &config));
    assert!(!second(&["--focus", "diff"], &[]));
    assert!(second(&["--focus", "tree"], &config));
}

#[test]
fn tree_focus_at_first() {
    insta::assert_snapshot!(frame_with(shop(), &[], "", "160x40", &[]));
}

/// Long lines wrap with `--wrap` or `wrap` in config.env, as with `z`.
#[test]
fn wrap_asked_for() {
    let dir = root().join("wrap");
    write(&dir, "a.txt", "");
    write(&dir, "b.txt", format!("{}zebra\n", "word ".repeat(40)));
    write(&dir, "on/config.env", "wrap=true\n");
    write(&dir, "off/config.env", "wrap=false\n");
    let wraps = |args: &[&str], keys: &str, config: Option<&str>| {
        let args = [&["--files", "a.txt", "b.txt"], args].concat();
        let config = config.map(|c| dir.join(c).display().to_string());
        let env: Vec<_> = config
            .iter()
            .map(|c| ("HERDR_PLUGIN_CONFIG_DIR", c.as_str()))
            .collect();
        frame_with(&dir, &args, keys, "100x20", &env).contains("zebra")
    };
    assert!(!wraps(&[], "", None));
    assert!(wraps(&[], "z", None));
    assert!(wraps(&["--wrap"], "", None));
    assert!(wraps(&[], "", Some("on")));
    assert!(!wraps(&[], "z", Some("on")));
    assert!(!wraps(&[], "", Some("off")));
}

/// Two files read again are still at the difference they were at.
#[test]
fn two_files_reloaded_in_place() {
    let dir = root().join("two-reloaded");
    let old: String = (0..60).map(|i| format!("line {i}\n")).collect();
    write(&dir, "a.txt", &old);
    write(&dir, "b.txt", old.replace("line 40\n", "changed\n"));
    for keys in ["r", "z r"] {
        let frame = frame_with(&dir, &["--files", "a.txt", "b.txt"], keys, "100x20", &[]);
        assert!(frame.contains("Difference 1 of 1"), "{keys}: {frame}");
    }
}
