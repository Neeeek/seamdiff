//! Drawing: toolbar, file tree, two editors and the connector between them.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Fetch, FileView, Focus, NO_BLOCK, Overlay, digits};
use crate::git::{ChangedFile, FileStatus, Source};
use crate::highlight::HlSpan;
use crate::model::{BlockKind, Side, Span};
use crate::theme::*;
use crate::unicode;
use crate::wrap::Row;

mod windows;

pub(crate) use windows::occurrences;

/// Columns from one tab stop to the next, unless set otherwise.
pub const TAB_WIDTH: usize = 2;

/// A tab width as given in an option or a setting: from 1 to 16.
pub fn tab_width(s: &str) -> Option<usize> {
    s.trim().parse().ok().filter(|n| (1..=16).contains(n))
}

/// The column left free before the code.
pub const CODE_PAD: u16 = 1;

pub fn draw(app: &mut App, buf: &mut Buffer) {
    let area = buf.area;
    app.set_area(area);
    let g = app.geom;
    fill(buf, area, EDITOR_BG);
    if area.width < 20 || area.height < 5 {
        text(
            buf,
            area.x,
            area.y,
            area.width,
            "Too small",
            Style::new().fg(PANEL_FG),
        );
        return;
    }

    draw_toolbar(app, buf);
    draw_status(app, buf);

    if g.tree.width > 0 {
        draw_tree(app, buf);
    }

    match (app.shown_folder(), app.view()) {
        (Some(dir), _) => draw_folder(app, buf, dir),
        (None, Some(v)) => {
            draw_headers(app, buf);
            match app.single() {
                Some(side) => draw_editor(app, buf, v, side),
                None => {
                    draw_editor(app, buf, v, Side::Left);
                    draw_editor(app, buf, v, Side::Right);
                    draw_connector(app, buf, v);
                }
            }
            draw_scrollbar(app, buf, v);
        }
        (None, None) => {
            let r = Rect::new(
                g.left_code.x,
                g.left_code.y,
                g.scrollbar.right() - g.left_code.x,
                g.body_h,
            );
            centered(buf, r, "No changes", Style::new().fg(PANEL_DIM));
            // What there is to do in a review with nothing to review.
            if app.in_repo() && r.height >= 4 {
                let below = Rect::new(r.x, r.y + 2, r.width, r.height - 2);
                centered(
                    buf,
                    below,
                    "a  every file    o  find a file    /  search the text",
                    Style::new().fg(PANEL_DIM),
                );
            }
        }
    }

    match &app.overlay {
        Overlay::None => {}
        &Overlay::Help(scroll) => {
            let kept = draw_help(buf, area, scroll);
            app.overlay = Overlay::Help(kept);
        }
        Overlay::Finder(_) => windows::draw_finder(app, buf, area),
        Overlay::Search(_) => windows::draw_search(app, buf, area),
    }
}

// ---------------------------------------------------------------------------
// Primitives
// ---------------------------------------------------------------------------

pub(crate) fn fill(buf: &mut Buffer, r: Rect, bg: Color) {
    let r = r.intersection(buf.area);
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            buf[(x, y)].reset();
            buf[(x, y)].set_bg(bg);
        }
    }
}

/// Writes `s` clipped to `max` columns; returns the column after it.
pub(crate) fn text(buf: &mut Buffer, x: u16, y: u16, max: u16, s: &str, style: Style) -> u16 {
    if max == 0 || y >= buf.area.bottom() {
        return x;
    }
    buf.set_stringn(x, y, s, max as usize, style).0
}

pub(crate) fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Keeps the end of a path: `…/controllers/UserController.java`.
pub(crate) fn truncate_left(s: &str, max: usize) -> String {
    let s = &*unicode::reveal(s);
    if width(s) <= max {
        return s.to_string();
    }
    if max <= 1 {
        return "…".chars().take(max).collect();
    }
    let mut out: Vec<&str> = Vec::new();
    let mut w = 1;
    for g in s.graphemes(true).rev() {
        let gw = width(g);
        if w + gw > max {
            break;
        }
        w += gw;
        out.push(g);
    }
    out.reverse();
    format!("…{}", out.concat())
}

pub(crate) fn truncate_right(s: &str, max: usize) -> String {
    let s = &*unicode::reveal(s);
    if width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 1;
    for g in s.graphemes(true) {
        let gw = width(g);
        if w + gw > max {
            break;
        }
        w += gw;
        out.push_str(g);
    }
    out.push('…');
    out
}

fn centered(buf: &mut Buffer, r: Rect, s: &str, style: Style) {
    if r.width == 0 || r.height == 0 {
        return;
    }
    let s = truncate_right(s, r.width as usize);
    let x = r.x + (r.width - width(&s) as u16) / 2;
    let y = r.y + r.height / 3;
    text(buf, x, y, r.width, &s, style);
}

// ---------------------------------------------------------------------------
// Toolbar, status line, help
// ---------------------------------------------------------------------------

fn draw_toolbar(app: &mut App, buf: &mut Buffer) {
    let r = app.geom.toolbar;
    fill(buf, r, PANEL_BG);
    let base = Style::new().fg(PANEL_FG).bg(PANEL_BG);
    let dim = Style::new().fg(PANEL_DIM).bg(PANEL_BG);
    let btn = Style::new()
        .fg(ACCENT)
        .bg(PANEL_BG)
        .add_modifier(Modifier::BOLD);
    let max = r.right();
    let y = r.y;

    let mut x = r.x + 1;
    let button = |buf: &mut Buffer, x: &mut u16, s: &str| -> Rect {
        let start = *x;
        *x = text(buf, *x, y, max.saturating_sub(*x), s, btn);
        Rect::new(start, y, *x - start, 1)
    };
    app.geom.btn_prev_diff = button(buf, &mut x, " ↑ ");
    app.geom.btn_next_diff = button(buf, &mut x, " ↓ ");
    x = text(buf, x, y, max.saturating_sub(x), " │ ", dim);
    app.geom.btn_prev_file = button(buf, &mut x, " ← ");
    let (pos, all) = app.place_in_files();
    let pos = pos.map_or("–".to_string(), |p| (p + 1).to_string());
    let folder = app.shown_folder().is_some();
    let pos = match app.current {
        None => "0".into(),
        Some(_) if folder => "–".into(),
        Some(_) => pos,
    };
    x = text(
        buf,
        x,
        y,
        max.saturating_sub(x),
        &format!("{pos}/{}", files(all)),
        base,
    );
    app.geom.btn_next_file = button(buf, &mut x, " → ");
    if !folder {
        x = text(buf, x, y, max.saturating_sub(x), " │ ", dim);
    }

    let n = app.block_count();
    let diffs = match (app.current_block(), n) {
        _ if folder => String::new(),
        (_, 0) if app.view().is_some_and(|v| v.plain) => "Unchanged".to_string(),
        (_, 0)
            if app
                .view()
                .is_some_and(|v| v.left_note.is_some() || v.right_note.is_some()) =>
        {
            "Contents differ".to_string()
        }
        (_, 0) => match app.view().and_then(|v| v.differs.clone()) {
            Some(d) => d,
            None => "No differences".to_string(),
        },
        (Some(i), n) => match app.view().and_then(|v| v.differs.as_deref()) {
            Some(d) => format!("Difference {} of {n}  ·  {d}", i + 1),
            None => format!("Difference {} of {n}", i + 1),
        },
        (None, 1) => "1 difference".to_string(),
        (None, n) => format!("{n} differences"),
    };
    let x = text(buf, x, y, max.saturating_sub(x), &diffs, base);

    // Right side: what is compared and the active options. Where the
    // toolbar is too narrow, the help hint goes first, then the right-hand
    // version (the editor headers name both), then the base; the notes
    // (whitespace, a fetch that failed) stay longest.
    let left = app.spec.left.label();
    let compared = format!("{left}  ↔  {}", app.spec.right.label());
    let mut notes = String::new();
    if app.ignore_ws {
        notes.push_str("   ·  whitespace ignored");
    }
    match app.fetch {
        Fetch::Running => notes.push_str("   ·  fetching…"),
        Fetch::Failed(_) => notes.push_str("   ·  not fetched"),
        Fetch::Idle => {}
    }
    let notes_only = notes.trim_start().to_string();
    // Conflicts with the base: a red label at the right end, there as long
    // as they are, the last thing a narrow toolbar loses.
    let mut max = max;
    if let Some(c) = app.conflicts.as_ref().filter(|c| !c.files.is_empty()) {
        let n = c.files.len();
        let full = format!(" ! merging {} would conflict in {} ", c.base, files(n));
        let short = format!(
            " ! {} ",
            if n == 1 {
                "1 conflict".to_string()
            } else {
                format!("{n} conflicts")
            }
        );
        let label = [full, short]
            .into_iter()
            .find(|l| max.saturating_sub(width(l) as u16 + 1) > x + 2);
        if let Some(l) = label {
            let w = width(&l) as u16;
            let lx = max - w;
            text(buf, lx, y, w, &l, conflict_label());
            max = lx.saturating_sub(1);
        }
    }
    for right in [
        format!("{compared}{notes}   ?  help "),
        format!("{compared}{notes} "),
        format!("{left}{notes} "),
        format!("{notes_only} "),
    ] {
        if right.trim().is_empty() {
            continue;
        }
        let w = width(&right) as u16;
        let rx = max.saturating_sub(w);
        if rx > x + 2 {
            text(buf, rx, y, w, &right, dim);
            break;
        }
    }
}

/// Key hints on the right of the status bar; `?` lists every key.
const HINTS: &str =
    "n/N change   ]/[ file   a all files   o find   / search   ? all keys   q quit ";
/// The same for a review opened from the repository list.
const HINTS_FROM_LIST: &str = "n/N change   ]/[ file   a all files   o find   / search   b repositories   ? all keys   q quit ";

fn draw_status(app: &App, buf: &mut Buffer) {
    let a = app.geom.area;
    let r = Rect::new(a.x, a.bottom() - 1, a.width, 1);
    fill(buf, r, PANEL_BG);
    let max = r.width.saturating_sub(1);

    // Left: a passing message, or else the file on screen.
    let (left, left_style) = match (&app.flash, app.shown_folder()) {
        (Some(msg), _) => (msg.clone(), Style::new().fg(ACCENT).bg(PANEL_BG)),
        (None, Some(dir)) => {
            let tick = if app.is_folder_viewed(dir) {
                "✓ "
            } else {
                ""
            };
            let label = format!("{tick}{dir}/");
            (label, Style::new().fg(PANEL_FG).bg(PANEL_BG))
        }
        (None, None) => {
            let label = app.file().map_or_else(String::new, |f| match f.status {
                FileStatus::Renamed if f.old_path != f.path => {
                    format!("{} → {}", f.old_path, f.path)
                }
                _ => f.path.clone(),
            });
            let viewed = app.file().is_some_and(|f| app.is_viewed(&f.path));
            let label = if viewed {
                format!("✓ {label}")
            } else {
                label
            };
            (label, Style::new().fg(PANEL_FG).bg(PANEL_BG))
        }
    };

    // Why the file on screen is marked red: after its path, while there is
    // no message.
    let why = app
        .file()
        .and_then(|f| app.conflict_base(&f.path))
        .filter(|_| app.flash.is_none() && app.shown_folder().is_none())
        .map(|base| format!("   also changed in {base}: merging would conflict"));
    // Right: the hints, unless the screen is too narrow for them, or a
    // message needs the room for the moment it is shown, or why the file
    // would conflict.
    let hints_text = if app.from_list {
        HINTS_FROM_LIST
    } else {
        HINTS
    };
    let hw = width(hints_text) as u16;
    let room = r.width.saturating_sub(hw + 2);
    let hints =
        r.width > hw + 30 && why.is_none() && (app.flash.is_none() || width(&left) as u16 <= room);
    let mut left_max = max;
    if hints {
        text(
            buf,
            r.right() - hw,
            r.y,
            hw,
            hints_text,
            Style::new().fg(PANEL_DIM).bg(PANEL_BG),
        );
        left_max = room;
    }
    let why_w = why.as_ref().map_or(0, |w| width(w) as u16);
    let path_max = if why_w > 0 && left_max > why_w + 20 {
        left_max - why_w
    } else {
        left_max
    };
    let shown = if app.flash.is_some() {
        left
    } else {
        truncate_left(&left, path_max as usize)
    };
    let x = text(buf, r.x + 1, r.y, path_max, &shown, left_style);
    if let Some(why) = why.filter(|_| path_max < left_max) {
        text(
            buf,
            x,
            r.y,
            (r.x + 1 + left_max).saturating_sub(x),
            &why,
            Style::new().fg(LABEL_DELETED).bg(PANEL_BG),
        );
    }
}

const HELP: &[(&str, &str)] = &[
    ("", "Differences"),
    ("n  F7  Alt+↓", "next difference (then next file)"),
    ("N  p  Shift+F7  Alt+↑", "previous difference"),
    ("]  [  Alt+→  Alt+←", "next / previous file"),
    ("", "Scrolling"),
    ("j k  ↑ ↓", "line"),
    ("Space  PgDn  PgUp", "page"),
    ("d u  Ctrl+D  Ctrl+U", "half a page"),
    ("g G  Home End", "top / bottom"),
    ("h l  ← →  0", "sideways, back to column 0"),
    ("s", "keyboard drives the other editor"),
    ("", "File tree"),
    ("j k  ↑ ↓  g G", "move"),
    ("Enter  Space", "open a file, open / close a folder"),
    ("h l  ← →", "close / open a folder"),
    ("", "View"),
    ("f  Tab", "switch between the tree and the diff"),
    ("w", "ignore whitespace on / off"),
    ("z", "wrap long lines / cut them"),
    ("t", "show / hide the file tree"),
    ("a", "tree of every file / of the changes"),
    ("?  F1", "this list (j k to scroll it)"),
    ("", "Finding"),
    ("o  Ctrl+P", "find a file by name"),
    ("/", "search the text of every file"),
    ("Enter  ↑ ↓", "open what is selected, move in the list"),
    ("Ctrl+W  Ctrl+U", "erase a word, the whole query"),
    ("Esc  Ctrl+G", "close the window"),
    ("", "Review"),
    ("v", "branch review: mark a file / folder viewed"),
    ("r  F5", "reload the changes"),
    ("F  Shift+F5", "fetch main, check for conflicts, reload"),
    ("b  Backspace", "back to the repository list it came from"),
    ("q  Esc", "close"),
    ("", "Mouse"),
    ("wheel", "scrolls the editor under the pointer"),
    ("Shift+wheel", "scrolls sideways"),
    ("click / drag", "open a file, move the scrollbar"),
];

/// The list of keys: in two columns where the screen is wide enough (the
/// second from "Finding" on), else in one, scrolled by `scroll` rows where
/// it is taller than the screen. Returns the scroll, kept within the list.
fn draw_help(buf: &mut Buffer, area: Rect, scroll: usize) -> usize {
    const COL: u16 = 76;
    let split = HELP
        .iter()
        .position(|(k, d)| k.is_empty() && *d == "Finding");
    let columns: Vec<&[(&str, &str)]> = match split {
        Some(i) if area.width >= 2 * COL + 6 => vec![&HELP[..i], &HELP[i..]],
        _ => vec![HELP],
    };
    let rows = columns.iter().map(|c| c.len()).max().unwrap_or(0) as u16;
    // A blank row above and below the list where there is room.
    let pad = if rows + 4 <= area.height.saturating_sub(2) {
        1
    } else {
        0
    };
    let w = (COL * columns.len() as u16 + 4).min(area.width.saturating_sub(4));
    let h = (rows + 2 + 2 * pad).min(area.height.saturating_sub(2));
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    draw_box(buf, r, " Keys ");
    let shown = h.saturating_sub(2 + 2 * pad) as usize;
    let scroll = scroll.min((rows as usize).saturating_sub(shown));
    for (c, column) in columns.iter().enumerate() {
        let x0 = r.x + c as u16 * COL;
        let cw = COL.min(r.right().saturating_sub(x0 + 1));
        for (y, (k, d)) in (r.y + 1 + pad..).zip(column.iter().skip(scroll)) {
            if y >= r.bottom() - 1 - pad {
                break;
            }
            if k.is_empty() {
                text(
                    buf,
                    x0 + 2,
                    y,
                    cw.saturating_sub(4),
                    d,
                    Style::new()
                        .fg(ACCENT)
                        .bg(PANEL_BG)
                        .add_modifier(Modifier::BOLD),
                );
            } else {
                text(
                    buf,
                    x0 + 4,
                    y,
                    24.min(cw.saturating_sub(4)),
                    k,
                    Style::new().fg(PANEL_FG).bg(PANEL_BG),
                );
                text(
                    buf,
                    x0 + 29,
                    y,
                    cw.saturating_sub(31),
                    d,
                    Style::new().fg(PANEL_DIM).bg(PANEL_BG),
                );
            }
        }
    }
    // More above or below: said on the bottom border.
    let more = match (scroll > 0, scroll + shown < rows as usize) {
        (true, true) => " ↑ ↓ more ",
        (false, true) => " ↓ more: j ",
        (true, false) => " ↑ more: k ",
        (false, false) => "",
    };
    if !more.is_empty() && r.width > 14 {
        let mw = width(more) as u16;
        text(
            buf,
            r.right().saturating_sub(mw + 2),
            r.bottom() - 1,
            mw,
            more,
            Style::new().fg(ACCENT).bg(PANEL_BG),
        );
    }
    scroll
}

/// A window with a rounded border and a title in it.
fn draw_box(buf: &mut Buffer, r: Rect, title: &str) {
    fill(buf, r, PANEL_BG);
    let border = Style::new().fg(PANEL_BORDER).bg(PANEL_BG);
    for x in r.left()..r.right() {
        buf[(x, r.top())].set_symbol("─").set_style(border);
        buf[(x, r.bottom() - 1)].set_symbol("─").set_style(border);
    }
    for y in r.top()..r.bottom() {
        buf[(r.left(), y)].set_symbol("│").set_style(border);
        buf[(r.right() - 1, y)].set_symbol("│").set_style(border);
    }
    buf[(r.left(), r.top())].set_symbol("╭");
    buf[(r.right() - 1, r.top())].set_symbol("╮");
    buf[(r.left(), r.bottom() - 1)].set_symbol("╰");
    buf[(r.right() - 1, r.bottom() - 1)].set_symbol("╯");
    text(
        buf,
        r.x + 2,
        r.y,
        r.width.saturating_sub(4),
        title,
        Style::new()
            .fg(PANEL_FG)
            .bg(PANEL_BG)
            .add_modifier(Modifier::BOLD),
    );
}

// ---------------------------------------------------------------------------
// File tree
// ---------------------------------------------------------------------------

fn status_color(s: FileStatus) -> Color {
    match s {
        FileStatus::Added | FileStatus::Copied => STATUS_ADDED,
        FileStatus::Deleted => STATUS_DELETED,
        FileStatus::Untracked => STATUS_UNTRACKED,
        FileStatus::Unmerged => STATUS_CONFLICT,
        FileStatus::Modified | FileStatus::Renamed | FileStatus::TypeChanged => STATUS_MODIFIED,
        FileStatus::Unchanged => PANEL_FG,
    }
}

fn draw_tree(app: &mut App, buf: &mut Buffer) {
    let g = app.geom;
    let r = g.tree;
    let header = Rect::new(r.x, g.toolbar.y + 1, r.width, 1);
    fill(buf, header, HEADER_BG);
    fill(buf, r, PANEL_BG);
    let title = match app.shown_project() {
        // How many files it has is in the toolbar.
        Some(_) if app.changed == 0 => " Project  no changes".to_string(),
        Some(_) => format!(" Project  {} changed", app.changed),
        None if app.viewed_count() > 0 => {
            format!(" Changes  {}/{} viewed", app.viewed_count(), app.changed)
        }
        None => format!(" Changes  {}", files(app.changed)),
    };
    text(
        buf,
        header.x,
        header.y,
        header.width,
        &title,
        Style::new().fg(HEADER_FG).bg(HEADER_BG),
    );

    // Separator between the tree and the editors.
    let sx = r.right();
    for y in header.y..r.bottom() {
        buf[(sx, y)]
            .set_symbol("│")
            .set_style(Style::new().fg(PANEL_BORDER).bg(EDITOR_BG));
    }

    let pane = app.pane_mut();
    let max_scroll = pane.tree.rows.len().saturating_sub(r.height as usize);
    pane.scroll = pane.scroll.min(max_scroll);
    let pane = app.pane();
    for i in 0..r.height as usize {
        let row = pane.scroll + i;
        let Some(&id) = pane.tree.rows.get(row) else {
            break;
        };
        let node = &pane.tree.nodes[id];
        let y = r.y + i as u16;
        // The selection, unless the tree on show does not hold the file on
        // screen (an unchanged one, in the tree of changes) and the reader
        // is not moving in it.
        let selected = row == pane.sel
            && (app.focused() == Focus::Tree
                || node
                    .file
                    .is_some_and(|leaf| app.file().is_some_and(|f| f.path == app.leaf_path(leaf))));
        let bg = if selected {
            if app.focused() == Focus::Tree {
                SELECTION_BG
            } else {
                SELECTION_BG_INACTIVE
            }
        } else {
            PANEL_BG
        };
        if selected {
            fill(buf, Rect::new(r.x, y, r.width, 1), bg);
        }
        let mut x = r.x + 1 + (node.depth as u16) * 2;
        let max = r.right().saturating_sub(1);
        match node.file {
            None => {
                let arrow = if node.expanded { "▾ " } else { "▸ " };
                x = text(
                    buf,
                    x,
                    y,
                    max.saturating_sub(x),
                    arrow,
                    Style::new().fg(PANEL_DIM).bg(bg),
                );
                // Everything changed in it is viewed: as such a file, but
                // with the tick after the name, which keeps its room.
                let viewed = app.is_folder_viewed(&node.path);
                let tick_w = if viewed { 2 } else { 0 };
                // In the project tree, a folder with changes in it.
                let fg = if viewed {
                    PANEL_DIM
                } else if node.marked {
                    STATUS_MODIFIED
                } else {
                    PANEL_FG
                };
                let room = max.saturating_sub(x + tick_w) as usize;
                let name = truncate_right(&node.name, room);
                let style = Style::new().fg(fg).bg(bg);
                x = text(buf, x, y, max.saturating_sub(x), &name, style);
                if viewed {
                    let tick = Style::new().fg(STATUS_ADDED).bg(bg);
                    text(buf, x, y, max.saturating_sub(x), " ✓", tick);
                }
            }
            Some(leaf) => {
                x += 2;
                let path = app.leaf_path(leaf);
                let file = app.file_at(path);
                let status = file.map_or(FileStatus::Unchanged, |f| f.status);
                let conflict = app.conflict_base(path).is_some();
                let mut style = Style::new().fg(status_color(status)).bg(bg);
                if status == FileStatus::Deleted {
                    style = style.add_modifier(Modifier::CROSSED_OUT);
                }
                // A merge with the base would conflict here: red, and `!`
                // after the name, which keeps its room.
                let mark_w = if conflict { 2 } else { 0 };
                if conflict {
                    style = style.fg(LABEL_DELETED);
                }
                // Viewed: a tick where folders have their arrow, and the
                // name steps back.
                if app.is_viewed(path) {
                    let tick = Style::new().fg(STATUS_ADDED).bg(bg);
                    text(buf, x - 2, y, max.saturating_sub(x - 2), "✓", tick);
                    if !conflict {
                        style = style.fg(PANEL_DIM);
                    }
                }
                let room = max.saturating_sub(x + mark_w) as usize;
                let name = truncate_right(&node.name, room);
                x = text(buf, x, y, max.saturating_sub(x), &name, style);
                if conflict {
                    x = text(
                        buf,
                        x,
                        y,
                        max.saturating_sub(x),
                        " !",
                        Style::new()
                            .fg(LABEL_DELETED)
                            .bg(bg)
                            .add_modifier(Modifier::BOLD),
                    );
                }
                if let Some(f) = file
                    && f.status == FileStatus::Renamed
                    && f.old_path != f.path
                {
                    let old = f.old_path.rsplit('/').next().unwrap_or(&f.old_path);
                    if old != node.name {
                        let s = format!(" ← {}", unicode::reveal(old));
                        text(
                            buf,
                            x,
                            y,
                            max.saturating_sub(x),
                            &s,
                            Style::new().fg(PANEL_DIM).bg(bg),
                        );
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Editors
// ---------------------------------------------------------------------------

fn draw_headers(app: &App, buf: &mut Buffer) {
    let g = app.geom;
    let y = g.toolbar.y + 1;
    let left = Rect::new(g.left_code.x, y, g.left_code.width + g.left_nums.width, 1);
    let mid = Rect::new(g.conn.x, y, g.conn.width, 1);
    let right = Rect::new(
        g.right_nums.x,
        y,
        g.right_nums.width + g.right_code.width + g.scrollbar.width,
        1,
    );
    for r in [left, mid, right] {
        fill(buf, r, HEADER_BG);
    }
    let Some(f) = app.file() else { return };
    if f.status == FileStatus::Unchanged {
        draw_plain_header(app, buf, f);
    } else if let Some(side) = app.single() {
        draw_single_header(app, buf, f, side);
    } else {
        draw_pair_header(app, buf, f, left, right);
    }
    // A merge with the base would conflict in this file: said at the right
    // end of the header, over what is there.
    if let Some(base) = app.conflict_base(&f.path) {
        let end = g.scrollbar.x;
        for label in [
            format!(" ! conflicts with {base} "),
            " ! conflict ".to_string(),
        ] {
            let w = width(&label) as u16;
            if end.saturating_sub(w) > g.right_nums.x.min(g.left_code.x) + 20 {
                text(buf, end - w, y, w, &label, conflict_label());
                break;
            }
        }
    }
}

/// A folder selected in the tree, in place of the editors: what has changed
/// in it, and what the keys do with it.
fn draw_folder(app: &App, buf: &mut Buffer, dir: &str) {
    let g = app.geom;
    let left = g.tree.right() + 1;
    let r = Rect::new(left, g.tree.y, g.area.right() - left, g.body_h);
    let header = Rect::new(r.x, g.toolbar.y + 1, r.width, 1);
    fill(buf, header, HEADER_BG);
    let x = r.x + 2;
    let max = r.right().saturating_sub(1);
    let path = truncate_left(&format!("{dir}/"), max.saturating_sub(x) as usize);
    let style = Style::new().fg(PANEL_FG).bg(HEADER_BG);
    text(buf, x, header.y, max.saturating_sub(x), &path, style);

    let on = |color| Style::new().fg(color).bg(EDITOR_BG);
    let (kinds, viewed) = app.folder_changes(dir);
    let all: usize = kinds.iter().map(|(_, n)| n).sum();
    let mut lines: Vec<Vec<(String, Style)>> = Vec::new();
    let mut changes = vec![(
        match all {
            0 => "No changes".to_string(),
            1 => "1 changed file: ".to_string(),
            n => format!("{n} changed files: "),
        },
        on(PANEL_FG),
    )];
    for (i, (status, n)) in kinds.iter().enumerate() {
        if i > 0 {
            changes.push((", ".to_string(), on(PANEL_FG)));
        }
        let kind = match (all, kinds.len()) {
            (1, _) => status.name().to_string(),
            (_, 1) => format!("all {}", status.name()),
            _ => format!("{n} {}", status.name()),
        };
        changes.push((kind, on(status_color(*status))));
    }
    lines.push(changes);
    let marks = app.branch && all > 0;
    if marks {
        let tick = if viewed == all { "✓ " } else { "" };
        lines.push(vec![
            (tick.to_string(), on(STATUS_ADDED)),
            (format!("{viewed} of {all} viewed"), on(PANEL_FG)),
        ]);
    }
    lines.push(Vec::new());
    let open = app.pane().selected_is_open();
    let mut hints = format!("Enter  {} the folder", if open { "close" } else { "open" });
    if marks {
        hints.push_str(match viewed == all {
            true => "    v  take the marks off",
            false => "    v  mark all as viewed",
        });
    }
    lines.push(vec![(hints, on(PANEL_DIM))]);
    for (y, line) in (r.y + 1..r.bottom()).zip(lines) {
        let mut x = x;
        for (s, style) in line {
            x = text(buf, x, y, max.saturating_sub(x), &s, style);
        }
    }
}

/// The headers of a file shown in both editors.
fn draw_pair_header(app: &App, buf: &mut Buffer, f: &ChangedFile, left: Rect, right: Rect) {
    let y = left.y;
    let focus_mark = |side: Side| app.focused() == Focus::Diff && app.kb_side == side;
    for (r, side, label, path, missing) in [
        (
            left,
            Side::Left,
            app.spec.left.label(),
            &f.old_path,
            !f.status.has_left(),
        ),
        (
            right,
            Side::Right,
            app.spec.right.label(),
            &f.path,
            !f.status.has_right(),
        ),
    ] {
        let mut x = r.x;
        if focus_mark(side) {
            buf[(x, y)]
                .set_symbol("▎")
                .set_style(Style::new().fg(ACCENT).bg(HEADER_BG));
        }
        x += 1;
        let max = r.right().saturating_sub(1);
        // A long path (`--files`) is cut at the left, to keep the name.
        let label = if matches!(app.spec.left, Source::File(_)) {
            truncate_left(&label, max.saturating_sub(x) as usize)
        } else {
            label
        };
        x = text(
            buf,
            x,
            y,
            max.saturating_sub(x),
            &label,
            Style::new().fg(PANEL_FG).bg(HEADER_BG),
        );
        let note = if missing {
            Some(
                if side == Side::Left {
                    "(new file)"
                } else {
                    "(deleted)"
                }
                .to_string(),
            )
        } else if side == Side::Right && path == &f.old_path {
            None
        } else {
            Some(path.clone())
        };
        if let Some(n) = note {
            x += 2;
            let n = truncate_left(&n, max.saturating_sub(x) as usize);
            text(
                buf,
                x,
                y,
                max.saturating_sub(x),
                &n,
                Style::new().fg(HEADER_FG).bg(HEADER_BG),
            );
        }
    }
}

/// The tint behind the lines of a file shown alone: green when it is new,
/// red when it is deleted.
fn single_tint(side: Side) -> Color {
    match side {
        Side::Left => DELETED_FILE_BG,
        Side::Right => NEW_FILE_BG,
    }
}

/// What the header of a file shown alone says: its label, the label's
/// color (the tree's, but red when deleted) and a note on where a copy came
/// from.
fn single_label(f: &ChangedFile) -> (&'static str, Color, Option<String>) {
    match f.status {
        FileStatus::Deleted => ("DELETED FILE", LABEL_DELETED, None),
        FileStatus::Untracked => ("NEW FILE (untracked)", STATUS_UNTRACKED, None),
        FileStatus::Copied => (
            "NEW FILE",
            STATUS_ADDED,
            Some(format!("a copy of {}", f.old_path)),
        ),
        FileStatus::Added => ("NEW FILE", STATUS_ADDED, None),
        // These have both sides and are never shown alone.
        FileStatus::Modified
        | FileStatus::Renamed
        | FileStatus::TypeChanged
        | FileStatus::Unmerged
        | FileStatus::Unchanged => ("NEW FILE", STATUS_ADDED, None),
    }
}

/// The header of a file shown alone: a label that says it is new or
/// deleted (and whether git knows a new one yet), its path, a note for a
/// copied file and, on the right, the only version it is in, which is why it
/// is alone. The label always shows; then the path, the note and the version,
/// as room allows.
fn draw_single_header(app: &App, buf: &mut Buffer, f: &ChangedFile, side: Side) {
    let g = app.geom;
    let (nums, code, version, path) = match side {
        Side::Left => (g.left_nums, g.left_code, app.spec.left.label(), &f.old_path),
        Side::Right => (g.right_nums, g.right_code, app.spec.right.label(), &f.path),
    };
    let y = g.toolbar.y + 1;
    let r = Rect::new(nums.x, y, nums.width + code.width + g.scrollbar.width, 1);
    fill(buf, r, HEADER_BG);
    if app.focused() == Focus::Diff {
        buf[(r.x, y)]
            .set_symbol("▎")
            .set_style(Style::new().fg(ACCENT).bg(HEADER_BG));
    }
    let max = r.right().saturating_sub(1);
    let (label, color, note) = single_label(f);
    let x = text(
        buf,
        r.x + 1,
        y,
        max.saturating_sub(r.x + 1),
        &format!(" {label} "),
        Style::new()
            .fg(LABEL_FG)
            .bg(color)
            .add_modifier(Modifier::BOLD),
    ) + 2;

    let room = max.saturating_sub(x) as usize;
    let note = note.map(|n| format!("  ·  {}", unicode::reveal(&n)));
    let only = format!("only in {version}");
    let pw = width(&unicode::reveal(path));
    let nw = note.as_deref().map_or(0, width);
    let show_note = pw + nw <= room;
    let used = pw + if show_note { nw } else { 0 };
    let show_only = used + 3 + width(&only) <= room;

    let x = text(
        buf,
        x,
        y,
        max.saturating_sub(x),
        &truncate_left(path, room),
        Style::new().fg(PANEL_FG).bg(HEADER_BG),
    );
    let dim = Style::new().fg(HEADER_FG).bg(HEADER_BG);
    if let Some(n) = note.filter(|_| show_note) {
        text(buf, x, y, max.saturating_sub(x), &n, dim);
    }
    if show_only {
        let w = width(&only) as u16;
        text(buf, max - w, y, w, &only, dim);
    }
}

/// The header of an unchanged file: its path and, on the right, the version
/// it is read from.
fn draw_plain_header(app: &App, buf: &mut Buffer, f: &ChangedFile) {
    let g = app.geom;
    let y = g.toolbar.y + 1;
    let r = Rect::new(
        g.right_nums.x,
        y,
        g.right_nums.width + g.right_code.width + g.scrollbar.width,
        1,
    );
    fill(buf, r, HEADER_BG);
    if app.focused() == Focus::Diff {
        buf[(r.x, y)]
            .set_symbol("▎")
            .set_style(Style::new().fg(ACCENT).bg(HEADER_BG));
    }
    let max = r.right().saturating_sub(1);
    let x = r.x + 2;
    let room = max.saturating_sub(x) as usize;
    let version = app.spec.right.label();
    let pw = width(&unicode::reveal(&f.path));
    text(
        buf,
        x,
        y,
        max.saturating_sub(x),
        &truncate_left(&f.path, room),
        Style::new().fg(PANEL_FG).bg(HEADER_BG),
    );
    if pw + 3 + width(&version) <= room {
        let w = width(&version) as u16;
        text(
            buf,
            max - w,
            y,
            w,
            &version,
            Style::new().fg(HEADER_FG).bg(HEADER_BG),
        );
    }
}

fn draw_editor(app: &App, buf: &mut Buffer, v: &FileView, side: Side) {
    let g = app.geom;
    let (code, nums) = match side {
        Side::Left => (g.left_code, g.left_nums),
        Side::Right => (g.right_code, g.right_nums),
    };
    let lines = v.lines(side);
    let rows = v.rows(side);
    let line_block = v.line_block(side);
    let hl = v.highlight(side);
    let top = app.top_of(side);
    let d = digits(lines.len().max(v.lines(side.other()).len())).max(3) as usize;
    // A file shown alone is new or deleted throughout: plain code on a light
    // tint reads better than every line in the color of a change, and the
    // tint still says which it is.
    let tint = app.single().filter(|_| !v.plain).map(single_tint);

    for row in 0..g.body_h {
        let y = code.y + row;
        let at = top + row as isize;
        let Some((piece, next)) = usize::try_from(at).ok().and_then(|i| rows.get(i)) else {
            continue;
        };
        let ln = piece.line;
        let bi = line_block[ln];
        let (bg, inline_bg, changed, inline) = if let Some(t) = tint {
            (t, t, false, None)
        } else if bi == NO_BLOCK {
            (EDITOR_BG, EDITOR_BG, false, None)
        } else {
            let b = &v.blocks[bi as usize];
            let c = colors(b.kind);
            let spans = match side {
                Side::Left => b.inline_l.get(ln - b.l1),
                Side::Right => b.inline_r.get(ln - b.r1),
            };
            (c.line, c.inline, true, spans.map(Vec::as_slice))
        };

        // Line number, padded by one column on both sides.
        fill(buf, Rect::new(nums.x, y, nums.width, 1), bg);
        // The line a search went to, until the view moves: the row of it
        // with the text found.
        let marked = app.mark.is_some_and(|m| {
            m.side == side && rows.row_of(m.line, m.col) as isize == at && top == m.top
        });
        // A line that goes on has its number once.
        let n = if piece.col == 0 {
            (ln + 1).to_string()
        } else {
            String::new()
        };
        let num = if marked {
            format!("▸{n:>d$} ")
        } else {
            format!(" {n:>d$} ")
        };
        let fg = if marked {
            ACCENT
        } else if changed {
            LINE_NUMBER_CHANGED
        } else {
            LINE_NUMBER
        };
        let nx = nums.right().saturating_sub(width(&num) as u16).max(nums.x);
        text(
            buf,
            nx,
            y,
            nums.right() - nx,
            &num,
            Style::new().fg(fg).bg(bg),
        );

        let spans = hl.and_then(|h| h.get(ln)).map(Vec::as_slice).unwrap_or(&[]);
        draw_code(
            buf,
            code,
            y,
            &lines[ln],
            piece,
            next.unwrap_or(usize::MAX),
            spans,
            inline.unwrap_or(&[]),
            bg,
            inline_bg,
            app.hscroll,
            app.tab_width,
        );
    }

    if tint.is_none() {
        draw_insertion_marks(buf, v, side, code, nums, top, g.body_h);
    }

    // Notes for files that cannot be shown as text.
    let note = match side {
        Side::Left => v.left_note.as_deref(),
        Side::Right => v.right_note.as_deref(),
    };
    if let Some(n) = note {
        centered(
            buf,
            Rect::new(code.x, code.y, code.width + nums.width, g.body_h),
            n,
            Style::new().fg(PANEL_DIM).bg(EDITOR_BG),
        );
    }
}

/// Where lines were added on the other side, this side marks the insertion
/// point with a thin line: an underline of the line above.
fn draw_insertion_marks(
    buf: &mut Buffer,
    v: &FileView,
    side: Side,
    code: Rect,
    nums: Rect,
    top: isize,
    body_h: u16,
) {
    for b in &v.blocks {
        let rows = v.block_rows(b, side);
        if !rows.is_empty() {
            continue;
        }
        let color = colors(b.kind).marker;
        let rel = rows.start as isize - top;
        if rel < 0 || rel > body_h as isize {
            continue;
        }
        let x0 = code.left().min(nums.left());
        let x1 = code.right().max(nums.right());
        if rel == 0 {
            // At the very top there is no line above: mark the gutter only.
            for x in nums.left()..nums.right() {
                buf[(x, code.y)].set_symbol("▔").set_fg(color);
            }
            continue;
        }
        let y = code.y + (rel - 1) as u16;
        let underline = Style::new()
            .add_modifier(Modifier::UNDERLINED)
            .underline_color(color);
        for x in x0..x1 {
            buf[(x, y)].set_style(underline);
        }
    }
}

/// One row of code with syntax colors, changed words and tabs expanded: the
/// columns of the line from `piece` to `end`, or the edge.
#[allow(clippy::too_many_arguments)]
fn draw_code(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    line: &str,
    piece: Row,
    end: usize,
    hl: &[HlSpan],
    inline: &[Span],
    bg: Color,
    inline_bg: Color,
    hscroll: usize,
    tab_width: usize,
) {
    fill(buf, Rect::new(area.x, y, area.width, 1), bg);
    let pad = CODE_PAD + piece.indent as u16;
    if area.width <= pad {
        return;
    }
    let x0 = area.x + pad;
    // Only one of the two is not 0.
    let hscroll = hscroll + piece.col;
    let avail = ((area.width - pad) as usize).min(end - piece.col);
    let mut hi = hl.partition_point(|s| s.end <= piece.byte);
    let mut ii = inline.partition_point(|s| s.end <= piece.byte);
    let mut col = piece.at;
    for (i, g) in line[piece.byte..].grapheme_indices(true) {
        let i = piece.byte + i;
        if col >= hscroll + avail {
            break;
        }
        while hi < hl.len() && hl[hi].end <= i {
            hi += 1;
        }
        while ii < inline.len() && inline[ii].end <= i {
            ii += 1;
        }
        let (fg, modifier) = match hl.get(hi) {
            Some(s) if s.start <= i => (s.fg, s.modifier),
            _ => (EDITOR_FG, Modifier::empty()),
        };
        let cbg = match inline.get(ii) {
            Some(s) if s.start <= i => inline_bg,
            _ => bg,
        };
        let style = Style::new().fg(fg).bg(cbg).add_modifier(modifier);

        let tab = tab_width - col % tab_width;
        let mut put = |sym: &str, w: usize, style: Style| {
            place(buf, x0, y, hscroll, avail, col, sym, w, style);
            col += w;
        };
        if g == "\t" {
            put("\t", tab, style);
        } else if g.chars().any(char::is_control) {
            put("·", 1, style);
        } else if unicode::hides_something(g) {
            // Make it visible: the reviewer must see what the compiler sees.
            let mark = Style::new().fg(INVISIBLE_FG).bg(INVISIBLE_BG);
            for (j, c) in g.char_indices() {
                if let Some(name) = unicode::invisible_name(c) {
                    for k in 0..name.len() {
                        put(&name[k..k + 1], 1, mark);
                    }
                } else if UnicodeWidthChar::width(c).unwrap_or(0) > 0 {
                    let w = UnicodeWidthChar::width(c).unwrap_or(1);
                    put(&g[j..j + c.len_utf8()], w, style);
                }
            }
        } else {
            match width(g) {
                0 => {}
                w => put(g, w, style),
            }
        }
    }
}

/// Puts one grapheme of code at column `col` of the visible window.
#[allow(clippy::too_many_arguments)]
fn place(
    buf: &mut Buffer,
    x0: u16,
    y: u16,
    hscroll: usize,
    avail: usize,
    col: usize,
    sym: &str,
    w: usize,
    style: Style,
) {
    let fits = col >= hscroll && col + w <= hscroll + avail;
    if fits && sym != "\t" {
        let x = x0 + (col - hscroll) as u16;
        buf[(x, y)].set_symbol(sym).set_style(style);
        // Cells hidden behind a wide character.
        for k in 1..w as u16 {
            buf[(x + k, y)].reset();
            buf[(x + k, y)].set_style(style);
        }
    } else {
        // Tabs, and wide characters cut by an edge, become spaces.
        for c in col.max(hscroll)..(col + w).min(hscroll + avail) {
            buf[(x0 + (c - hscroll) as u16, y)]
                .set_symbol(" ")
                .set_style(style);
        }
    }
}

/// The style of what says a merge with the base would conflict.
fn conflict_label() -> Style {
    Style::new()
        .fg(LABEL_FG)
        .bg(LABEL_DELETED)
        .add_modifier(Modifier::BOLD)
}

/// "1 file", "2 files".
pub fn files(n: usize) -> String {
    if n == 1 {
        "1 file".to_string()
    } else {
        format!("{n} files")
    }
}

/// The columns a character takes at column `col` of a line: tabs, hidden and
/// wide characters counted as `draw_code` draws them.
pub fn columns(g: &str, col: usize, tab_width: usize) -> usize {
    if g == "\t" {
        tab_width - col % tab_width
    } else if g.chars().any(char::is_control) {
        1
    } else if unicode::hides_something(g) {
        g.chars()
            .map(|c| match unicode::invisible_name(c) {
                Some(name) => name.len(),
                None => UnicodeWidthChar::width(c).unwrap_or(0),
            })
            .sum()
    } else {
        width(g)
    }
}

/// The column, in a line of code as drawn, at which its character `at`
/// starts.
pub fn column_of(line: &str, at: usize, tab_width: usize) -> usize {
    let mut col = 0;
    let mut chars = 0;
    for g in line.graphemes(true) {
        if chars >= at {
            break;
        }
        chars += g.chars().count();
        col += columns(g, col, tab_width);
    }
    col
}

// ---------------------------------------------------------------------------
// Connector
// ---------------------------------------------------------------------------

/// Lower blocks, from empty to full, in eighths of a cell.
const LOWER: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

/// The glyph for a cell whose eighths `lo..hi` (0 = top) belong to the band.
fn band_cell(lo: i64, hi: i64, band: Color, bg: Color) -> (&'static str, Color, Color) {
    match (lo, hi) {
        (0, 8) => (" ", band, band),
        (lo, 8) => (LOWER[(8 - lo) as usize], band, bg),
        // The band holds the top: paint the free bottom part in the background color.
        (0, hi) => (LOWER[(8 - hi) as usize], bg, band),
        (lo, hi) if hi - lo >= 4 => {
            if lo + hi < 8 {
                ("▀", band, bg)
            } else {
                ("▄", band, bg)
            }
        }
        (lo, hi) => match lo + hi {
            ..=4 => ("▔", band, bg),
            12.. => ("▁", band, bg),
            _ => ("─", band, bg),
        },
    }
}

fn draw_connector(app: &App, buf: &mut Buffer, v: &FileView) {
    let r = app.geom.conn;
    if r.width == 0 || r.height == 0 {
        return;
    }
    let top_l = app.top_of(Side::Left);
    let top_r = app.top_of(Side::Right);
    let h = r.height as f64;
    let w = r.width as usize;
    for b in &v.blocks {
        let left = v.block_rows(b, Side::Left);
        let right = v.block_rows(b, Side::Right);
        let a1 = (left.start as isize - top_l) as f64;
        let a2 = (left.end as isize - top_l) as f64;
        let b1 = (right.start as isize - top_r) as f64;
        let b2 = (right.end as isize - top_r) as f64;
        if (a2 < 0.0 && b2 < 0.0) || (a1 > h && b1 > h) {
            continue;
        }
        let band = colors(b.kind).band;
        for c in 0..w {
            // An S-curve from the left editor to the right one.
            let t = (c as f64 + 0.5) / w as f64;
            let e = t * t * (3.0 - 2.0 * t);
            let top = a1 + (b1 - a1) * e;
            let bot = a2 + (b2 - a2) * e;
            let t8 = (top * 8.0).round() as i64;
            let b8 = ((bot * 8.0).round() as i64).max(t8 + 1);
            let first = t8.div_euclid(8).max(0);
            let last = (b8 - 1).div_euclid(8).min(r.height as i64 - 1);
            for row in first..=last {
                let lo = (t8 - row * 8).clamp(0, 8);
                let hi = (b8 - row * 8).clamp(0, 8);
                if hi <= lo {
                    continue;
                }
                let (sym, fg, bg) = band_cell(lo, hi, band, EDITOR_BG);
                let cell = &mut buf[(r.x + c as u16, r.y + row as u16)];
                cell.set_symbol(sym).set_fg(fg).set_bg(bg);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Scrollbar with change marks
// ---------------------------------------------------------------------------

fn draw_scrollbar(app: &App, buf: &mut Buffer, v: &FileView) {
    let r = app.geom.scrollbar;
    if r.width == 0 || r.height == 0 {
        return;
    }
    let side = app.longer_side();
    let n = v.rows(side).len().max(1) as f64;
    let h = r.height as f64;
    let top = app.top_of(side) as f64;
    let thumb_a = (top / n * h).floor() as i64;
    let thumb_b = (((top + h) / n * h).ceil() as i64).max(thumb_a + 1);
    let mut marks: Vec<Option<Color>> = vec![None; r.height as usize];
    let rank = |k: BlockKind| match k {
        BlockKind::Modify => 3,
        BlockKind::Insert => 2,
        BlockKind::Delete => 1,
    };
    let mut ranks = vec![0; r.height as usize];
    // A file shown alone is one change from end to end: no marks.
    for b in v.blocks.iter().filter(|_| app.single().is_none()) {
        let rows = v.block_rows(b, side);
        let ra = ((rows.start as f64 / n) * h).floor() as usize;
        let rb = (((rows.end as f64 / n) * h).ceil() as usize).max(ra + 1);
        for row in ra..rb.min(r.height as usize) {
            if rank(b.kind) > ranks[row] {
                ranks[row] = rank(b.kind);
                marks[row] = Some(colors(b.kind).marker);
            }
        }
    }
    for (i, mark) in marks.iter().enumerate() {
        let in_thumb = (thumb_a..thumb_b).contains(&(i as i64));
        let bg = if in_thumb { SCROLL_THUMB } else { SCROLL_TRACK };
        let cell = &mut buf[(r.x, r.y + i as u16)];
        match mark {
            Some(c) => cell.set_symbol("▐").set_fg(*c).set_bg(bg),
            None => cell.set_symbol(" ").set_bg(bg),
        };
    }
}
