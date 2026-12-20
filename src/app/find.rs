//! The finder: a file of the project by the letters of its name (`o`,
//! `Ctrl+P`).

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::Position;

use super::{App, Focus, TreeMode};
use crate::finder::Finder;
use crate::git::FileStatus;

/// The most characters a query holds.
const QUERY_MAX: usize = 256;

/// Adds typed or pasted text to a query: its first line, without control
/// characters, up to `QUERY_MAX` characters in all.
pub(super) fn add_typed(query: &mut String, s: &str) {
    let room = QUERY_MAX.saturating_sub(query.chars().count());
    let line = s.lines().next().unwrap_or_default();
    query.extend(line.chars().filter(|c| !c.is_control()).take(room));
}

impl App {
    /// Opens the finder on every file of the project.
    pub fn open_finder(&mut self) {
        if !self.window_fits() {
            return self.say("The screen is too small for this window");
        }
        if !self.load_project() {
            return;
        }
        self.help = false;
        self.finder = Some(Finder::default());
        self.update_finder();
    }

    /// Matches what is typed again.
    pub(super) fn update_finder(&mut self) {
        let (Some(f), Some(p)) = (self.finder.as_mut(), self.project.as_ref()) else {
            self.finder = None;
            return;
        };
        let first: Vec<usize> = self
            .changes
            .tree
            .order
            .iter()
            .filter_map(|&i| p.paths.binary_search(&self.files[i].path).ok())
            .collect();
        f.update(&p.paths, &first);
    }

    fn close_finder(&mut self) {
        self.finder = None;
    }

    /// Opens the selected file and closes the finder.
    fn choose(&mut self, i: usize) {
        let path = match (&self.finder, &self.project) {
            (Some(f), Some(p)) => f.hits.get(i).and_then(|h| p.paths.get(h.item)).cloned(),
            _ => None,
        };
        let Some(path) = path else { return };
        self.close_finder();
        let unchanged = self
            .file_at(&path)
            .is_none_or(|f| f.status == FileStatus::Unchanged);
        if unchanged && self.mode == TreeMode::Changes {
            // Only the project tree has it: show that one, so that the
            // selection there is the file on screen.
            self.mode = TreeMode::Project;
        }
        self.open_path(&path);
        self.reveal_current();
        self.focus = Focus::Diff;
    }

    fn type_text(&mut self, s: &str) {
        let Some(f) = self.finder.as_mut() else {
            return;
        };
        add_typed(&mut f.query, s);
        self.update_finder();
    }

    /// Whether the windows of the finder and the search fit on the screen.
    pub fn window_fits(&self) -> bool {
        let a = self.geom.area;
        a.width >= 24 && a.height >= 8
    }

    fn move_finder(&mut self, delta: isize) {
        let h = self.geom.finder_list.height as usize;
        if let Some(f) = self.finder.as_mut() {
            f.move_by(delta);
            f.keep_visible(h);
        }
    }

    /// What an event does while the finder is open; `false` for one it
    /// leaves to the rest of the viewer (a new size, `F5`).
    pub(super) fn finder_event(&mut self, ev: &Event) -> bool {
        let page = (self.geom.finder_list.height as isize - 1).max(1);
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                let alt = k.modifiers.contains(KeyModifiers::ALT);
                if k.code == KeyCode::F(5) {
                    self.close_finder();
                    return false;
                }
                self.flash = None;
                if ctrl {
                    // By key, whatever the layout: Ctrl+G with a Russian one
                    // types Ctrl+П.
                    if let Event::Key(k) = crate::keys::to_latin(ev.clone()) {
                        match k.code {
                            KeyCode::Char('g' | 'c') => self.close_finder(),
                            KeyCode::Char('u') => {
                                if let Some(f) = self.finder.as_mut() {
                                    f.query.clear();
                                }
                                self.update_finder();
                            }
                            KeyCode::Char('p' | 'k') => self.move_finder(-1),
                            KeyCode::Char('n' | 'j') => self.move_finder(1),
                            _ => {}
                        }
                    }
                    return true;
                }
                match k.code {
                    KeyCode::Char(c) if !alt => self.type_text(c.encode_utf8(&mut [0; 4])),
                    KeyCode::Esc => self.close_finder(),
                    KeyCode::Enter => {
                        let sel = self.finder.as_ref().map_or(0, |f| f.sel);
                        self.choose(sel);
                    }
                    KeyCode::Backspace => {
                        let emptied = self
                            .finder
                            .as_mut()
                            .is_some_and(|f| f.query.pop().is_none());
                        if emptied {
                            // Held down, the next one would go back to the
                            // repository list.
                            self.close_finder();
                            self.swallow_backspace = true;
                        } else {
                            self.update_finder();
                        }
                    }
                    KeyCode::Up => self.move_finder(-1),
                    KeyCode::Down => self.move_finder(1),
                    KeyCode::PageUp => self.move_finder(-page),
                    KeyCode::PageDown => self.move_finder(page),
                    KeyCode::Home => self.move_finder(isize::MIN / 2),
                    KeyCode::End => self.move_finder(isize::MAX / 2),
                    _ => {}
                }
                true
            }
            Event::Paste(s) => {
                self.type_text(s);
                true
            }
            Event::Mouse(m) => {
                let p = Position::new(m.column, m.row);
                let list = self.geom.finder_list;
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        if list.contains(p) {
                            let scroll = self.finder.as_ref().map_or(0, |f| f.scroll);
                            self.choose(scroll + (p.y - list.y) as usize);
                        } else if !self.geom.finder_box.contains(p) {
                            self.close_finder();
                        }
                    }
                    MouseEventKind::ScrollDown => self.move_finder(3),
                    MouseEventKind::ScrollUp => self.move_finder(-3),
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }
}
