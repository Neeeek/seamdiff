//! Long lines wrapped to the editors (`z`), and staying at the same place in
//! the text as the rows change.

use super::{App, Mark};
use crate::model::{LineMap, Side};
use crate::render::CODE_PAD;
use crate::wrap::Rows;

impl App {
    pub(super) fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.hscroll = 0;
        self.relayout();
        self.say(if self.wrap {
            "Long lines wrap"
        } else {
            "Long lines are cut: h and l scroll sideways"
        });
    }

    /// The line at a row of the leading side, and the column it goes on
    /// from there.
    pub(super) fn place_of(&self, row: isize) -> (usize, usize) {
        let row = row.max(0) as usize;
        self.view()
            .map_or((0, 0), |v| v.rows(self.master).place(row))
    }

    /// Puts a place in the text of `side` at the top.
    pub(super) fn scroll_to(&mut self, side: Side, (line, col): (usize, usize)) {
        self.put(side, (line, col), 0);
        self.nav = None;
    }

    /// Puts a place in the text of `side` `below` rows under the top.
    pub(super) fn put(&mut self, side: Side, (line, col): (usize, usize), below: isize) {
        let row = self.view().map_or(0, |v| v.rows(side).row_of(line, col));
        self.master = side;
        self.top = (row as isize - below).clamp(0, self.max_top(side));
    }

    /// The columns text wraps to: the same on both sides, for lines that
    /// are the same to take as many rows. None where it does not wrap.
    fn wrap_width(&self) -> Option<usize> {
        let g = &self.geom;
        let w = match self.single() {
            Some(Side::Left) => g.left_code.width,
            Some(Side::Right) => g.right_code.width,
            None => g.left_code.width.min(g.right_code.width),
        };
        let w = w.saturating_sub(CODE_PAD) as usize;
        (self.wrap && w > 0).then_some(w)
    }

    /// Lays out the file on screen anew if the editors have another width
    /// or wrapping was turned on or off. What was a third of the way down
    /// stays there, unless the file is at its top.
    pub(super) fn fit_lines(&mut self) {
        let to = self.wrap_width().map(|w| (w, self.tab_width));
        if self.view().is_none_or(|v| v.wrapped_to == to) {
            return;
        }
        let a = self.geom.anchor();
        let block = self.current_block();
        let mark = self.mark.filter(|m| self.top_of(m.side) == m.top);
        let place = (self.top > 0).then(|| self.place_of(self.top + a));

        let Some(v) = self.current.and_then(|i| self.views.get_mut(&i)) else {
            return;
        };
        let rows = |lines: &[String]| match to {
            Some((width, tab_width)) => Rows::wrap(lines, width, tab_width),
            None => Rows::per_line(lines.len()),
        };
        v.rows_l = rows(&v.left);
        v.rows_r = rows(&v.right);
        v.map = LineMap::new(&v.blocks, &v.rows_l, &v.rows_r);
        v.wrapped_to = to;

        self.nav = None;
        if let Some(i) = block {
            self.goto_block(i);
        } else if let Some(m) = mark {
            self.put(m.side, (m.line, m.col), a);
        } else if let Some(p) = place {
            self.put(self.master, p, a);
        }
        self.mark = mark.map(|m| Mark {
            top: self.top_of(m.side),
            ..m
        });
    }
}
