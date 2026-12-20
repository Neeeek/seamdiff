//! The finder: a file of the project by the letters of its name (`o`,
//! `Ctrl+P`).

use ratatui::crossterm::event::Event;

use super::{App, Overlay};
use crate::finder::Finder;
use crate::prompt::Action;

impl App {
    /// Opens the finder on every file of the project.
    pub fn open_finder(&mut self) {
        if !self.window_fits() {
            return self.say("The screen is too small for this window");
        }
        if !self.load_project() {
            return;
        }
        self.close_overlay();
        self.overlay = Overlay::Finder(Finder::default());
        self.update_finder();
    }

    /// Matches what is typed again.
    pub(super) fn update_finder(&mut self) {
        let Some(p) = self.project.as_ref() else {
            return self.close_overlay();
        };
        let first: Vec<usize> = self
            .changes
            .tree
            .order
            .iter()
            .filter_map(|&i| p.paths.binary_search(&self.files[i].path).ok())
            .collect();
        if let Overlay::Finder(f) = &mut self.overlay {
            f.update(&p.paths, &first);
        }
    }

    /// Opens the file of row `i` and closes the finder.
    fn choose(&mut self, i: usize) {
        let path = match (self.finder(), &self.project) {
            (Some(f), Some(p)) => f.hits.get(i).and_then(|h| p.paths.get(h.item)).cloned(),
            _ => None,
        };
        let Some(path) = path else { return };
        self.close_overlay();
        self.show_file(&path);
    }

    /// Whether the windows of the finder and the search fit on the screen.
    pub fn window_fits(&self) -> bool {
        let a = self.geom.area;
        a.width >= 24 && a.height >= 8
    }

    /// What an event does while the finder is open; `false` for one it
    /// leaves to the rest of the viewer (a new size, `F5`).
    pub(super) fn finder_event(&mut self, ev: &Event) -> bool {
        let place = self.geom.prompt;
        let Overlay::Finder(f) = &mut self.overlay else {
            return false;
        };
        let action = f.prompt.read(ev, f.hits.len(), place);
        if action == Action::Pass {
            return false;
        }
        if matches!(ev, Event::Key(_)) {
            self.flash = None;
        }
        match action {
            Action::Pass | Action::Nothing | Action::Moved => {}
            Action::Edited => self.update_finder(),
            Action::Accept(i) => self.choose(i),
            Action::Close => self.close_overlay(),
            Action::CloseHeld => {
                self.close_overlay();
                self.swallow_backspace = true;
            }
        }
        true
    }
}
