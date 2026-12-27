//! Input: what keys and the pointer do.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use std::time::{Duration, Instant};

use super::{App, Focus, Overlay};
use crate::model::Side;
use crate::prompt::Action;

impl App {
    /// What an event does while the finder or the search is open; `false`
    /// for one it leaves to the rest of the viewer (a new size, `F5`).
    fn window_event(&mut self, ev: &Event) -> bool {
        if !matches!(self.overlay, Overlay::Finder(_) | Overlay::Search(_)) {
            return false;
        }
        let Some(place) = crate::prompt::place(self.geom.area) else {
            // Too small to show: it would take keys unseen.
            self.close_overlay();
            return false;
        };
        let (action, fresh) = match &mut self.overlay {
            Overlay::Finder(f) => (f.prompt.read(ev, f.hits.len(), place), false),
            Overlay::Search(s) => (s.prompt.read(ev, s.hits(), place), s.fresh()),
            Overlay::None | Overlay::Help(_) => return false,
        };
        if action == Action::Pass {
            return false;
        }
        if matches!(ev, Event::Key(_)) {
            self.flash = None;
        }
        let finder = matches!(self.overlay, Overlay::Finder(_));
        match action {
            Action::Pass | Action::Nothing | Action::Moved => {}
            Action::Edited if finder => self.update_finder(),
            Action::Edited => {}
            Action::Close => self.close_overlay(),
            Action::CloseHeld => {
                self.close_overlay();
                self.swallow_backspace = Some(Instant::now());
            }
            Action::Enter(i) | Action::Click(i) if finder => self.choose(i),
            // Enter looks for a query not yet looked for; on the same one,
            // and with a click, it goes to the line.
            Action::Enter(_) if fresh => self.run_search(),
            Action::Enter(i) | Action::Click(i) => self.go_to_hit(i),
        }
        true
    }

    pub fn handle(&mut self, ev: Event) {
        // The windows take what is typed as it is, not by key.
        if self.window_event(&ev) {
            return;
        }
        match crate::keys::to_latin(ev) {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Mouse(m) => self.mouse(m),
            Event::Resize(w, h) => {
                self.set_area(Rect::new(0, 0, w, h));
                // A window that no longer shows would still take the keys.
                if !self.window_fits() && !matches!(self.overlay, Overlay::Help(_)) {
                    self.close_overlay();
                }
            }
            _ => {}
        }
        // The mark of a line found goes once the view moves, for good.
        if let Some(m) = self.mark
            && self.top_of(m.side) != m.top
        {
            self.mark = None;
        }
    }

    /// `F`: a `--branch` review reloads and fetches its base.
    fn reload_and_fetch(&mut self) {
        if self.repo.is_some()
            && let Err(e) = self.reload()
        {
            self.say(e.to_string());
        }
        self.start_fetch();
    }

    fn page(&self) -> isize {
        (self.geom.body_h as isize - 2).max(1)
    }

    fn key(&mut self, k: KeyEvent) {
        self.flash = None;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);

        // F5 reloads (with Shift, fetches first, like F), whatever is open:
        // herdr and Claude Code send it when the review is called again
        // (Claude Code marks that, and it fetches if the review did).
        if k.code == KeyCode::F(5) {
            self.close_overlay();
            self.swallow_backspace = None;
            let again = k.modifiers.contains(KeyModifiers::HYPER);
            if shift || again && self.fetch_on_open {
                return self.reload_and_fetch();
            }
            if let Err(e) = self.reload() {
                self.say(e.to_string());
            }
            return;
        }
        // Backspace held down after it closed a window: the repeats, which
        // come closer together than presses do.
        if let Some(last) = self.swallow_backspace.take()
            && k.code == KeyCode::Backspace
            && last.elapsed() < Duration::from_millis(500)
        {
            self.swallow_backspace = Some(Instant::now());
            return;
        }

        if let Overlay::Help(scroll) = &mut self.overlay {
            // The scrolling keys scroll it; any other closes it.
            let page = (self.geom.body_h as isize - 6).max(1);
            let step = match k.code {
                KeyCode::Char('j') | KeyCode::Down => 1,
                KeyCode::Char('k') | KeyCode::Up => -1,
                KeyCode::Char(' ') | KeyCode::PageDown => page,
                KeyCode::PageUp => -page,
                KeyCode::Char('g') | KeyCode::Home => -1000,
                KeyCode::Char('G') | KeyCode::End => 1000,
                _ => 0,
            };
            if step != 0 {
                // Kept within the list when drawn.
                *scroll = scroll.saturating_add_signed(step);
                return;
            }
            self.close_overlay();
            if matches!(
                k.code,
                KeyCode::Char('q') | KeyCode::Esc | KeyCode::Char('?') | KeyCode::F(1)
            ) {
                return;
            }
        }

        // Global keys.
        match k.code {
            KeyCode::Char('c') if ctrl => {
                self.quit = true;
                return;
            }
            KeyCode::Char('q') | KeyCode::Esc => {
                self.quit = true;
                return;
            }
            KeyCode::Char('?') | KeyCode::F(1) => {
                self.show_help();
                return;
            }
            // Ctrl+B scrolls a page up.
            KeyCode::Char('b') | KeyCode::Backspace if !ctrl => {
                if self.from_list {
                    self.back = true;
                } else {
                    self.say("This review was not opened from a repository list");
                }
                return;
            }
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Char('f') if !ctrl => {
                if self.focus == Focus::Tree || !self.tree_width_visible() {
                    self.focus_diff();
                } else {
                    self.focus = Focus::Tree;
                }
                return;
            }
            KeyCode::Char('t') => {
                self.show_tree = !self.show_tree;
                self.tree_hidden_for_one = false;
                self.relayout();
                if !self.tree_width_visible() {
                    self.focus_diff();
                }
                return;
            }
            KeyCode::Char('a') if !ctrl => return self.toggle_project(),
            KeyCode::Char('v') if !ctrl => return self.toggle_viewed(),
            KeyCode::Char('o') if !ctrl => return self.open_finder(),
            KeyCode::Char('p') if ctrl => return self.open_finder(),
            KeyCode::Char('/') if !ctrl => return self.open_search(),
            KeyCode::Char('w' | 'W') => return self.set_ignore_ws(!self.ignore_ws),
            KeyCode::Char('z' | 'Z') if !ctrl => return self.toggle_wrap(),
            KeyCode::Char('r') => {
                if let Err(e) = self.reload() {
                    self.say(e.to_string());
                }
                return;
            }
            KeyCode::Char('F') => return self.reload_and_fetch(),
            KeyCode::Char(']') => return self.step_file(1),
            KeyCode::Char('[') => return self.step_file(-1),
            KeyCode::Right if alt => return self.step_file(1),
            KeyCode::Left if alt => return self.step_file(-1),
            KeyCode::Char('n') | KeyCode::F(7) if !shift => return self.next_diff(),
            KeyCode::Down if alt || (ctrl && shift) => return self.next_diff(),
            KeyCode::Char('N') | KeyCode::Char('p') => return self.prev_diff(),
            KeyCode::F(7) => return self.prev_diff(),
            KeyCode::Up if alt || (ctrl && shift) => return self.prev_diff(),
            KeyCode::Char('s') if self.single().is_some() => {
                return self.say("This file has one side only");
            }
            KeyCode::Char('s') => {
                self.kb_side = self.kb_side.other();
                self.say(format!(
                    "Keyboard scrolls the {} side",
                    if self.kb_side == Side::Left {
                        "left"
                    } else {
                        "right"
                    }
                ));
                return;
            }
            _ => {}
        }

        match self.focused() {
            Focus::Diff => self.diff_key(k, ctrl),
            Focus::Tree => self.tree_key(k),
        }
    }

    fn diff_key(&mut self, k: KeyEvent, ctrl: bool) {
        let side = self.kb_side;
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => self.scroll(side, 1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll(side, -1),
            // With Ctrl or without: some hosts keep Ctrl+D to themselves.
            KeyCode::Char('d') => self.scroll(side, self.page() / 2),
            KeyCode::Char('u') => self.scroll(side, -self.page() / 2),
            KeyCode::Char('f') if ctrl => self.scroll(side, self.page()),
            KeyCode::Char('b') if ctrl => self.scroll(side, -self.page()),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll(side, self.page()),
            KeyCode::PageUp => self.scroll(side, -self.page()),
            KeyCode::Char('g') | KeyCode::Home => self.scroll_to_end(false),
            KeyCode::Char('G') | KeyCode::End => self.scroll_to_end(true),
            KeyCode::Char('h' | 'l') | KeyCode::Left | KeyCode::Right if self.wrap => {
                self.say("Long lines wrap: nothing to scroll sideways, z cuts them")
            }
            KeyCode::Char('h') | KeyCode::Left => self.hscroll_by(-4),
            KeyCode::Char('l') | KeyCode::Right => self.hscroll_by(4),
            KeyCode::Char('0') => self.hscroll = 0,
            _ => {}
        }
    }

    fn tree_key(&mut self, k: KeyEvent) {
        let sel = self.pane().sel;
        let is_dir = self.pane().tree.is_dir(sel);
        let last = self.pane().tree.rows.len().saturating_sub(1);
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => self.tree_select(sel + 1),
            KeyCode::Char('k') | KeyCode::Up => self.tree_select(sel.saturating_sub(1)),
            KeyCode::PageDown => self.tree_select(sel + self.page() as usize),
            KeyCode::PageUp => self.tree_select(sel.saturating_sub(self.page() as usize)),
            KeyCode::Char('g') | KeyCode::Home => self.tree_select(0),
            KeyCode::Char('G') | KeyCode::End => self.tree_select(last),
            KeyCode::Char('h') | KeyCode::Left => {
                if self.pane().selected_is_open() {
                    self.pane_mut().tree.set_expanded(sel, false);
                } else if let Some(p) = self.pane().tree.parent_row(sel) {
                    self.tree_select(p);
                }
            }
            KeyCode::Char('l') | KeyCode::Right => {
                if is_dir {
                    self.pane_mut().tree.set_expanded(sel, true);
                } else {
                    self.focus = Focus::Diff;
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if is_dir {
                    self.pane_mut().toggle(sel);
                } else {
                    self.focus = Focus::Diff;
                }
            }
            _ => {}
        }
    }

    fn mouse(&mut self, m: MouseEvent) {
        let p = Position::new(m.column, m.row);
        let shift = m.modifiers.contains(KeyModifiers::SHIFT);
        let g = self.geom;
        match m.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let d: isize = if m.kind == MouseEventKind::ScrollDown {
                    3
                } else {
                    -3
                };
                if let Overlay::Help(scroll) = &mut self.overlay {
                    *scroll = scroll.saturating_add_signed(d);
                } else if g.tree.contains(p) {
                    self.pane_mut().scroll_by(d, g.tree.height as usize);
                } else if self.shown_folder().is_some() {
                    // Nothing to scroll.
                } else if shift {
                    self.hscroll_by(d * 2);
                } else if let Some(side) = g.side_at(p) {
                    self.scroll(side, d);
                }
            }
            MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight
                if self.shown_folder().is_some() => {}
            MouseEventKind::ScrollLeft => self.hscroll_by(-6),
            MouseEventKind::ScrollRight => self.hscroll_by(6),
            MouseEventKind::Down(MouseButton::Left) => {
                self.flash = None;
                if matches!(self.overlay, Overlay::Help(_)) {
                    self.close_overlay();
                    return;
                }
                if g.tree.contains(p) {
                    self.focus = Focus::Tree;
                    let row = self.pane().scroll + (p.y - g.tree.y) as usize;
                    if row < self.pane().tree.rows.len() {
                        if self.pane().tree.is_dir(row) {
                            let pane = self.pane_mut();
                            pane.sel = row;
                            pane.toggle(row);
                        } else {
                            self.tree_select(row);
                        }
                    }
                } else if self.shown_folder().is_some() && g.side_at(p).is_some() {
                    self.focus_diff();
                } else if g.scrollbar.contains(p) {
                    self.focus = Focus::Diff;
                    self.dragging_scrollbar = true;
                    self.jump_scrollbar(p.y);
                } else if let Some(side) = g.side_at(p) {
                    self.focus = Focus::Diff;
                    self.kb_side = side;
                } else if g.btn_prev_diff.contains(p) {
                    self.prev_diff();
                } else if g.btn_next_diff.contains(p) {
                    self.next_diff();
                } else if g.btn_prev_file.contains(p) {
                    self.step_file(-1);
                } else if g.btn_next_file.contains(p) {
                    self.step_file(1);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_scrollbar => {
                self.jump_scrollbar(p.y)
            }
            MouseEventKind::Up(_) => self.dragging_scrollbar = false,
            _ => {}
        }
    }

    fn jump_scrollbar(&mut self, y: u16) {
        let sb = self.geom.scrollbar;
        if sb.height == 0 {
            return;
        }
        let side = self.longer_side();
        let frac = (y.saturating_sub(sb.y)) as f64 / sb.height as f64;
        let row = (frac * self.n_rows(side) as f64) as isize;
        self.master = side;
        self.top = (row - self.geom.body_h as isize / 2).clamp(0, self.max_top(side));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Source, Spec};

    #[test]
    fn back_to_the_list() {
        let press = |from_list, code, mods| {
            let (jobs, _) = std::sync::mpsc::channel();
            let (msgs, _) = std::sync::mpsc::channel();
            let spec = Spec {
                left: Source::File("a".into()),
                right: Source::File("b".into()),
                list_args: Vec::new(),
                include_untracked: false,
            };
            let mut app = App::new(0, None, spec, Vec::new(), false, jobs, msgs);
            app.from_list = from_list;
            app.handle(Event::Key(KeyEvent::new(code, mods)));
            assert!(!app.quit);
            (app.back, app.flash.is_some())
        };
        // `и` is the key of `b` with a Russian layout on.
        for code in [KeyCode::Char('b'), KeyCode::Char('и'), KeyCode::Backspace] {
            assert_eq!(press(true, code, KeyModifiers::NONE), (true, false));
            assert_eq!(press(false, code, KeyModifiers::NONE), (false, true));
        }
        // Ctrl+B scrolls a page up.
        let ctrl_b = press(true, KeyCode::Char('b'), KeyModifiers::CONTROL);
        assert_eq!(ctrl_b, (false, false));
    }
}
