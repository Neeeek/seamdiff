//! The windows over the review for something typed: the finder and the
//! text search, and the text of their lists with what matches marked.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;

use super::{centered, draw_box, fill, status_color, text, truncate_left, truncate_right, width};
use crate::app::App;
use crate::app::Overlay;
use crate::git::FileStatus;
use crate::prompt::{Place, place};
use crate::theme::*;
use crate::unicode;

/// A window over the review for something typed: its frame, the line typed
/// on (a prompt, the text, a cursor, `note` on the right) and a rule under
/// it. Returns the room for the list below, or `None` on a screen too small.
fn draw_prompt_box(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    typed: &str,
    note: &str,
) -> Option<Rect> {
    let Place { frame: r, list } = place(area)?;
    draw_box(buf, r, title);

    let y = r.y + 1;
    let right = r.right() - 2;
    let x = text(
        buf,
        r.x + 2,
        y,
        2,
        "> ",
        Style::new().fg(ACCENT).bg(PANEL_BG),
    );
    // The note takes at most half the line, the query the rest.
    let line = right.saturating_sub(x) as usize;
    let note = truncate_right(note, (line / 2).saturating_sub(3));
    let nw = width(&note) as u16;
    let room = right.saturating_sub(x + nw + 3) as usize;
    let shown = truncate_left(typed, room.saturating_sub(1));
    let x = text(
        buf,
        x,
        y,
        room as u16,
        &shown,
        Style::new().fg(PANEL_FG).bg(PANEL_BG),
    );
    text(buf, x, y, 1, "▏", Style::new().fg(ACCENT).bg(PANEL_BG));
    text(
        buf,
        right.saturating_sub(nw),
        y,
        nw,
        &note,
        Style::new().fg(PANEL_DIM).bg(PANEL_BG),
    );
    let border = Style::new().fg(PANEL_BORDER).bg(PANEL_BG);
    for x in r.left() + 1..r.right() - 1 {
        buf[(x, r.y + 2)].set_symbol("─").set_style(border);
    }
    Some(list)
}

/// The finder: what is typed, and the files it matches, best first.
pub(super) fn draw_finder(app: &mut App, buf: &mut Buffer, area: Rect) {
    let Some(f) = app.finder() else { return };
    let total = app.project.as_ref().map_or(0, |p| p.paths.len());
    let mut count = format!("{} of {total}", f.total);
    if let Some(l) = &f.as_latin {
        count = format!("as {}  ·  {count}", unicode::reveal(l));
    }
    let Some(list) = draw_prompt_box(buf, area, " Open a file ", &f.prompt.query, &count) else {
        return;
    };
    // The selection on show, whatever the height now.
    if let Overlay::Finder(f) = &mut app.overlay {
        f.prompt.move_by(0, f.hits.len(), list.height as usize);
    }
    let Some(f) = app.finder() else { return };

    if f.hits.is_empty() {
        let msg = if f.prompt.query.is_empty() {
            "No files"
        } else {
            "No file matches"
        };
        centered(buf, list, msg, Style::new().fg(PANEL_DIM).bg(PANEL_BG));
        return;
    }
    let Some(p) = app.project.as_ref() else {
        return;
    };
    for (row, hit) in f
        .hits
        .iter()
        .enumerate()
        .skip(f.prompt.scroll)
        .take(list.height as usize)
    {
        let y = list.y + (row - f.prompt.scroll) as u16;
        let bg = if row == f.prompt.sel {
            SELECTION_BG
        } else {
            PANEL_BG
        };
        fill(buf, Rect::new(list.x, y, list.width, 1), bg);
        let Some(path) = p.paths.get(hit.item) else {
            continue;
        };
        let status = app
            .file_at(path)
            .map_or(FileStatus::Unchanged, |f| f.status);
        let mut style = Style::new().fg(status_color(status)).bg(bg);
        if status == FileStatus::Deleted {
            style = style.add_modifier(Modifier::CROSSED_OUT);
        }
        let mark = Style::new().fg(ACCENT).bg(bg).add_modifier(Modifier::BOLD);
        draw_marked(
            buf,
            list.x + 1,
            y,
            list.width.saturating_sub(2),
            path,
            &hit.positions,
            Keep::End,
            style,
            mark,
        );
    }
}

/// The text search: what is typed, and the lines found.
pub(super) fn draw_search(app: &mut App, buf: &mut Buffer, area: Rect) {
    let Some(s) = app.search() else { return };
    let note = match (&s.running, &s.found) {
        (Some(_), _) => "searching…".to_string(),
        // Typed since: the lines are those of the last search.
        (None, Some(_)) if s.prompt.query != s.searched => {
            format!(
                "Enter: search  ·  lines with {}",
                unicode::reveal(&s.searched)
            )
        }
        (None, Some(Ok(g))) => {
            let n = g.hits.len();
            let mut note = match n {
                _ if g.more => format!("the first {n} lines"),
                1 => "1 line".to_string(),
                n => format!("{n} lines"),
            };
            if g.warning.is_some() {
                note.push_str("  ·  some files could not be read");
            }
            note
        }
        (None, Some(Err(_))) => "failed".to_string(),
        (None, None) => String::new(),
    };
    let Some(list) = draw_prompt_box(buf, area, " Search the project ", &s.prompt.query, &note)
    else {
        return;
    };
    if let Overlay::Search(s) = &mut app.overlay {
        let n = s.hits();
        s.prompt.move_by(0, n, list.height as usize);
    }
    let Some(s) = app.search() else { return };
    let dim = Style::new().fg(PANEL_DIM).bg(PANEL_BG);
    let g = match &s.found {
        Some(Ok(g)) => g,
        Some(Err(e)) => {
            let msg = truncate_right(e, list.width.saturating_sub(4) as usize);
            centered(
                buf,
                list,
                &msg,
                Style::new().fg(STATUS_DELETED).bg(PANEL_BG),
            );
            return;
        }
        None if s.running.is_some() => return,
        None => {
            centered(buf, list, "Enter looks for the text in every file", dim);
            return;
        }
    };
    if g.hits.is_empty() {
        centered(buf, list, "No line holds it", dim);
        return;
    }
    let path_w = (list.width as usize * 2 / 5).max(10);
    for (row, hit) in g
        .hits
        .iter()
        .enumerate()
        .skip(s.prompt.scroll)
        .take(list.height as usize)
    {
        let y = list.y + (row - s.prompt.scroll) as u16;
        let bg = if row == s.prompt.sel {
            SELECTION_BG
        } else {
            PANEL_BG
        };
        fill(buf, Rect::new(list.x, y, list.width, 1), bg);
        let status = app
            .file_at(&hit.path)
            .map_or(FileStatus::Unchanged, |f| f.status);
        let place = format!(":{}", hit.line);
        let room = path_w.saturating_sub(width(&place));
        let x = text(
            buf,
            list.x + 1,
            y,
            room as u16,
            &truncate_left(&hit.path, room),
            Style::new().fg(status_color(status)).bg(bg),
        );
        let x = text(buf, x, y, width(&place) as u16, &place, dim.bg(bg));
        let x = x.max(list.x + 1 + path_w as u16) + 2;
        let line = hit.text.replace('\t', " ");
        let line = line.trim_start();
        let room = list.right().saturating_sub(x + 1);
        let marks = occurrences(line, &s.searched);
        draw_marked(
            buf,
            x,
            y,
            room,
            line,
            &marks,
            Keep::Start,
            Style::new().fg(PANEL_FG).bg(bg),
            Style::new().fg(ACCENT).bg(bg).add_modifier(Modifier::BOLD),
        );
    }
}

/// The indices of the characters of `line` in each place `query` is,
/// without regard to case unless it holds an upper-case letter (as the
/// search does).
pub(crate) fn occurrences(line: &str, query: &str) -> Vec<usize> {
    let exact = query.chars().any(char::is_uppercase);
    let fold = |c: char| {
        if exact {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let l: Vec<char> = line.chars().map(fold).collect();
    let q: Vec<char> = query.chars().map(fold).collect();
    let mut out = Vec::new();
    if q.is_empty() || q.len() > l.len() {
        return out;
    }
    let mut i = 0;
    while i + q.len() <= l.len() {
        if l[i..i + q.len()] == q[..] {
            out.extend(i..i + q.len());
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Which part of a string too long for its room stays.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Keep {
    /// The end (a path: its file name).
    End,
    /// The start, unless that leaves the first marked character out: then
    /// from a little before it (a line found).
    Start,
}

/// How `s` shows in `max` columns: its graphemes as `unicode::reveal`
/// shows them, each with whether it holds a character at `marked` (indices
/// of characters of `s`), cut as `keep` says, with `…` where it is cut.
fn fit_marked(s: &str, marked: &[usize], max: usize, keep: Keep) -> Vec<(String, bool)> {
    // Linear in the length of `s`: a line found can be thousands of
    // characters, drawn on every frame.
    let mut is_marked = vec![false; s.chars().count()];
    for &i in marked {
        if let Some(m) = is_marked.get_mut(i) {
            *m = true;
        }
    }
    let mut parts = Vec::new();
    let mut widths = Vec::new();
    let mut ci = 0;
    for g in s.graphemes(true) {
        let n = g.chars().count();
        let shown = unicode::reveal(g).into_owned();
        widths.push(width(&shown));
        parts.push((shown, is_marked[ci..ci + n].contains(&true)));
        ci += n;
    }
    let total: usize = widths.iter().sum();
    if total <= max {
        return parts;
    }
    if max == 0 {
        return Vec::new();
    }
    let ellipsis = || ("…".to_string(), false);
    match keep {
        Keep::End => {
            let (mut start, mut tail) = (0, total);
            while start < parts.len() && tail + 1 > max {
                tail -= widths[start];
                start += 1;
            }
            let mut out = vec![ellipsis()];
            out.extend(parts.drain(start..));
            out
        }
        Keep::Start => {
            let mut start = 0;
            if let Some(f) = parts.iter().position(|(_, m)| *m) {
                let mut before: usize = widths[..f].iter().sum();
                if before + widths[f] + 1 > max {
                    // The first mark at about a third of the room.
                    while start < f && before + 1 > max / 3 {
                        before -= widths[start];
                        start += 1;
                    }
                }
            }
            let mut out = Vec::new();
            let mut used = 0;
            if start > 0 {
                out.push(ellipsis());
                used = 1;
            }
            let mut end = start;
            while end < parts.len() && used + widths[end] < max {
                used += widths[end];
                end += 1;
            }
            if end == parts.len() - 1 && used + widths[end] <= max {
                end += 1;
            }
            out.extend(parts.drain(start..end));
            if end < widths.len() {
                out.push(ellipsis());
            }
            out
        }
    }
}

/// Writes `s` in `max` columns, the characters at `marked` (indices of its
/// characters) in `mark`, cut as `keep` says (`fit_marked`).
#[allow(clippy::too_many_arguments)]
fn draw_marked(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    max: u16,
    s: &str,
    marked: &[usize],
    keep: Keep,
    style: Style,
    mark: Style,
) {
    let end = x.saturating_add(max);
    let mut x = x;
    for (p, m) in fit_marked(s, marked, max as usize, keep) {
        x = text(
            buf,
            x,
            y,
            end.saturating_sub(x),
            &p,
            if m { mark } else { style },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of `fit_marked`, the marked graphemes in brackets.
    fn fit(s: &str, marked: &[usize], max: usize, keep: Keep) -> String {
        fit_marked(s, marked, max, keep)
            .into_iter()
            .map(|(p, m)| if m { format!("[{p}]") } else { p })
            .collect()
    }

    #[test]
    fn marks_fit_their_room() {
        assert_eq!(
            fit("src/cart.ts", &[4, 5], 20, Keep::End),
            "src/[c][a]rt.ts"
        );
        assert_eq!(fit("src/cart.ts", &[4, 5], 8, Keep::End), "…[c][a]rt.ts");
        assert_eq!(fit("let total = 1;", &[4], 8, Keep::Start), "let [t]ot…");
        // A mark past the room: from a little before it.
        let line = format!("{} needle tail", "x".repeat(40));
        let marks: Vec<usize> = (41..47).collect();
        assert_eq!(
            fit(&line, &marks, 20, Keep::Start),
            "…xxxx [n][e][e][d][l][e] tail"
        );
    }

    #[test]
    fn marks_stay_on_their_characters() {
        // A hidden character takes several columns, a combining one none.
        let line = "a\u{200B}b e\u{301} needle";
        let marks = occurrences(line, "needle");
        assert_eq!(
            fit(line, &marks, 40, Keep::Start),
            "a⟨ZWSP⟩b e\u{301} [n][e][e][d][l][e]"
        );
        let cut = fit(
            &format!("{line} and more and more"),
            &marks,
            24,
            Keep::Start,
        );
        assert!(cut.contains("[n][e][e][d][l][e]"), "{cut}");
    }

    #[test]
    fn a_long_line_fits_quickly() {
        // 4096 characters with the match at the end, as a minified file
        // gives: linear, so well under a millisecond each.
        let line = format!("{}needle", "x".repeat(4090));
        let marks = occurrences(&line, "needle");
        let start = std::time::Instant::now();
        for _ in 0..50 {
            let fit = fit(&line, &marks, 60, Keep::Start);
            assert!(fit.contains("[n][e][e][d][l][e]"));
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn occurrences_by_case() {
        assert_eq!(occurrences("Sum sum", "sum"), [0, 1, 2, 4, 5, 6]);
        assert_eq!(occurrences("Sum sum", "Sum"), [0, 1, 2]);
        assert!(occurrences("ab", "abc").is_empty());
    }
}
