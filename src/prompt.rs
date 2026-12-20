//! A window with a line to type in and a list under it: what the finder and
//! the text search share. `read` turns an event into what it asks for; the
//! window decides what that does.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

/// The most characters a query holds.
const QUERY_MAX: usize = 256;

/// What is typed, and the place in the list under it.
#[derive(Debug, Default)]
pub struct Prompt {
    pub query: String,
    /// The selected row of the list.
    pub sel: usize,
    /// The first row on screen.
    pub scroll: usize,
}

/// Where the window is on screen, as last drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    /// The whole window: a click outside closes it.
    pub frame: Rect,
    /// The list: a click on a row chooses it.
    pub list: Rect,
}

/// What an event asks the window for.
#[derive(Debug, PartialEq)]
pub enum Action {
    /// Not for the window: the rest of the viewer handles it (a new size,
    /// `F5`).
    Pass,
    /// Taken, and nothing changes (a key with no use here).
    Nothing,
    /// The query changed.
    Edited,
    /// The selection moved.
    Moved,
    /// The row chosen, by `Enter` or a click.
    Accept(usize),
    Close,
    /// `Backspace` on an empty query: closes, and the `Backspace`s still
    /// coming while it is held down must not reach the viewer.
    CloseHeld,
}

impl Prompt {
    /// Adds typed or pasted text: its first line, without control
    /// characters, up to `QUERY_MAX` characters in all.
    pub fn type_text(&mut self, s: &str) {
        let room = QUERY_MAX.saturating_sub(self.query.chars().count());
        let line = s.lines().next().unwrap_or_default();
        self.query
            .extend(line.chars().filter(|c| !c.is_control()).take(room));
    }

    /// Moves the selection in a list of `len` rows, `height` of them on
    /// screen.
    pub fn move_by(&mut self, delta: isize, len: usize, height: usize) {
        let last = len.saturating_sub(1) as isize;
        self.sel = (self.sel as isize).saturating_add(delta).clamp(0, last) as usize;
        let h = height.max(1);
        if self.sel < self.scroll {
            self.scroll = self.sel;
        } else if self.sel >= self.scroll + h {
            self.scroll = self.sel + 1 - h;
        }
    }

    /// Back to the top of the list, for new results.
    pub fn rewind(&mut self) {
        self.sel = 0;
        self.scroll = 0;
    }

    /// Reads an event for a window with a list of `len` rows at `place`.
    pub fn read(&mut self, ev: &Event, len: usize, place: Place) -> Action {
        let height = place.list.height as usize;
        let page = (height as isize - 1).max(1);
        let move_by = |p: &mut Prompt, d: isize| {
            p.move_by(d, len, height);
            Action::Moved
        };
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if k.code == KeyCode::F(5) {
                    return Action::Pass;
                }
                if k.modifiers.contains(KeyModifiers::CONTROL) {
                    // By key, whatever the layout: Ctrl+G with a Russian one
                    // types Ctrl+П.
                    let Event::Key(k) = crate::keys::to_latin(ev.clone()) else {
                        return Action::Nothing;
                    };
                    return match k.code {
                        KeyCode::Char('g' | 'c') => Action::Close,
                        KeyCode::Char('u') => {
                            self.query.clear();
                            Action::Edited
                        }
                        KeyCode::Char('p' | 'k') => move_by(self, -1),
                        KeyCode::Char('n' | 'j') => move_by(self, 1),
                        _ => Action::Nothing,
                    };
                }
                let alt = k.modifiers.contains(KeyModifiers::ALT);
                match k.code {
                    KeyCode::Char(c) if !alt => {
                        self.type_text(c.encode_utf8(&mut [0; 4]));
                        Action::Edited
                    }
                    KeyCode::Esc => Action::Close,
                    KeyCode::Enter => Action::Accept(self.sel),
                    KeyCode::Backspace => match self.query.pop() {
                        Some(_) => Action::Edited,
                        None => Action::CloseHeld,
                    },
                    KeyCode::Up => move_by(self, -1),
                    KeyCode::Down => move_by(self, 1),
                    KeyCode::PageUp => move_by(self, -page),
                    KeyCode::PageDown => move_by(self, page),
                    KeyCode::Home => move_by(self, isize::MIN),
                    KeyCode::End => move_by(self, isize::MAX),
                    _ => Action::Nothing,
                }
            }
            Event::Paste(s) => {
                self.type_text(s);
                Action::Edited
            }
            Event::Mouse(m) => {
                let p = Position::new(m.column, m.row);
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) if place.list.contains(p) => {
                        Action::Accept(self.scroll + (p.y - place.list.y) as usize)
                    }
                    MouseEventKind::Down(MouseButton::Left) if !place.frame.contains(p) => {
                        Action::Close
                    }
                    MouseEventKind::ScrollDown => move_by(self, 3),
                    MouseEventKind::ScrollUp => move_by(self, -3),
                    _ => Action::Nothing,
                }
            }
            _ => Action::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyEvent, MouseEvent};

    fn key(code: KeyCode, mods: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, mods))
    }

    fn click(x: u16, y: u16) -> Event {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        })
    }

    const PLACE: Place = Place {
        frame: Rect::new(10, 5, 40, 12),
        list: Rect::new(11, 8, 38, 8),
    };

    #[test]
    fn typing_and_erasing() {
        let mut p = Prompt::default();
        let none = KeyModifiers::NONE;
        assert_eq!(
            p.read(&key(KeyCode::Char('a'), none), 0, PLACE),
            Action::Edited
        );
        assert_eq!(
            p.read(&Event::Paste("bc\nd\u{7}".into()), 0, PLACE),
            Action::Edited
        );
        assert_eq!(p.query, "abc");
        let ctrl_u = key(KeyCode::Char('г'), KeyModifiers::CONTROL);
        assert_eq!(p.read(&ctrl_u, 0, PLACE), Action::Edited);
        assert_eq!(p.query, "");
        let back = key(KeyCode::Backspace, none);
        assert_eq!(p.read(&back, 0, PLACE), Action::CloseHeld);
        p.type_text(&"x".repeat(1000));
        assert_eq!(p.query.len(), QUERY_MAX);
    }

    #[test]
    fn moving_in_the_list() {
        let mut p = Prompt::default();
        let none = KeyModifiers::NONE;
        p.read(&key(KeyCode::End, none), 20, PLACE);
        assert_eq!((p.sel, p.scroll), (19, 12));
        p.read(&key(KeyCode::PageUp, none), 20, PLACE);
        assert_eq!((p.sel, p.scroll), (12, 12));
        p.read(&key(KeyCode::Home, none), 20, PLACE);
        assert_eq!((p.sel, p.scroll), (0, 0));
        p.read(&key(KeyCode::Char('n'), KeyModifiers::CONTROL), 20, PLACE);
        assert_eq!(
            p.read(&key(KeyCode::Enter, none), 20, PLACE),
            Action::Accept(1)
        );
        // An empty list keeps the selection at the top.
        p.read(&key(KeyCode::Down, none), 0, PLACE);
        assert_eq!(p.sel, 0);
    }

    #[test]
    fn clicks_and_what_passes() {
        let mut p = Prompt {
            scroll: 4,
            ..Prompt::default()
        };
        assert_eq!(p.read(&click(20, 10), 30, PLACE), Action::Accept(6));
        assert_eq!(p.read(&click(20, 6), 30, PLACE), Action::Nothing);
        assert_eq!(p.read(&click(0, 0), 30, PLACE), Action::Close);
        let f5 = key(KeyCode::F(5), KeyModifiers::SHIFT);
        assert_eq!(p.read(&f5, 30, PLACE), Action::Pass);
        assert_eq!(p.read(&Event::Resize(80, 24), 30, PLACE), Action::Pass);
    }
}
