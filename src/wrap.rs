//! Long lines wrapped to the width of the editors (`z`): which rows of the
//! screen the lines of one side take.

use unicode_segmentation::UnicodeSegmentation;

use crate::render::columns;

/// The rows the lines of one side take, a row each unless wrapped.
#[derive(Debug, Default)]
pub struct Rows {
    lines: usize,
    wrapped: Option<Wrapped>,
}

#[derive(Debug)]
struct Wrapped {
    /// The first row of each line, and after the last one where a next line
    /// would start.
    first: Vec<usize>,
    rows: Vec<Row>,
}

/// One row: a line of the file from some column on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    /// The column of the line it starts at.
    pub col: usize,
    /// The character at that column: the byte and the column it starts at,
    /// before `col` for one wider than a row, which goes on over several.
    pub byte: usize,
    pub at: usize,
    /// How far in the row is drawn: a line that goes on lines up with its
    /// first letter.
    pub indent: usize,
}

impl Rows {
    pub fn per_line(lines: usize) -> Rows {
        Rows {
            lines,
            wrapped: None,
        }
    }

    /// Lines wrapped to `width` columns, at least one.
    pub fn wrap(lines: &[String], width: usize, tab_width: usize) -> Rows {
        let mut first = Vec::with_capacity(lines.len() + 1);
        let mut rows = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            first.push(rows.len());
            wrap_line(i, line, width.max(1), tab_width, &mut rows);
        }
        first.push(rows.len());
        Rows {
            lines: lines.len(),
            wrapped: Some(Wrapped { first, rows }),
        }
    }

    pub fn len(&self) -> usize {
        self.wrapped.as_ref().map_or(self.lines, |w| w.rows.len())
    }

    pub fn lines(&self) -> usize {
        self.lines
    }

    /// How many rows a line takes.
    pub fn taken(&self, line: usize) -> usize {
        self.first(line + 1) - self.first(line)
    }

    /// The first row of a line; past the last line, as if more followed.
    pub fn first(&self, line: usize) -> usize {
        match &self.wrapped {
            Some(w) if line <= self.lines => w.first[line],
            Some(w) => w.rows.len() + (line - self.lines),
            None => line,
        }
    }

    /// The row that column `col` of a line is on.
    pub fn row_of(&self, line: usize, col: usize) -> usize {
        match &self.wrapped {
            Some(w) if line < self.lines => {
                let (a, b) = (w.first[line], w.first[line + 1]);
                let after = w.rows[a..b].partition_point(|r| r.col <= col);
                a + after.saturating_sub(1)
            }
            _ => self.first(line),
        }
    }

    /// The line on a row, and the column it goes on from there.
    pub fn place(&self, row: usize) -> (usize, usize) {
        match &self.wrapped {
            Some(w) => match w.rows.get(row) {
                Some(r) => (r.line, r.col),
                None => (self.lines + (row - w.rows.len()), 0),
            },
            None => (row, 0),
        }
    }

    /// A row that is there, and the column the next one goes on from, for a
    /// line that does.
    pub fn get(&self, row: usize) -> Option<(Row, Option<usize>)> {
        if row >= self.len() {
            return None;
        }
        let Some(w) = &self.wrapped else {
            let line = Row {
                line: row,
                ..Row::default()
            };
            return Some((line, None));
        };
        let r = w.rows[row];
        let next = w.rows.get(row + 1).filter(|n| n.line == r.line);
        Some((r, next.map(|n| n.col)))
    }
}

/// Adds the rows of a line. It breaks before a word, or within one where
/// that would leave most of the row empty.
fn wrap_line(line: usize, text: &str, width: usize, tab_width: usize, out: &mut Vec<Row>) {
    let mut row = Row {
        line,
        ..Row::default()
    };
    // Most lines fit, and most are plain ASCII.
    if text.len() <= width && text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return out.push(row);
    }
    let mut room = width;
    let mut col = 0;
    // The start of the last word, where the row can end.
    let mut word: Option<(usize, usize)> = None;
    // The columns before the first letter.
    let mut lead: Option<usize> = None;
    let mut after_blank = false;
    for (i, g) in text.grapheme_indices(true) {
        let blank = g.chars().all(char::is_whitespace);
        if !blank {
            if lead.is_none() {
                lead = Some(col);
            } else if after_blank {
                word = Some((i, col));
            }
        }
        after_blank = blank;
        let end = col + columns(g, col, tab_width);
        while end > row.col + room {
            let (byte, at, from) = match word.take() {
                Some((b, c)) if c > row.col && c - row.col >= room / 3 => (b, c, c),
                _ if col > row.col => (i, col, col),
                // Wider than the row on its own: it goes on in the next one.
                _ => (i, col, row.col + room),
            };
            out.push(row);
            let indent = lead.unwrap_or(0).min(width / 3);
            room = width - indent;
            row = Row {
                line,
                col: from,
                byte,
                at,
                indent,
            };
        }
        col = end;
    }
    out.push(row);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of each row, indented as drawn.
    fn rows(text: &str, width: usize) -> Vec<String> {
        let rows = Rows::wrap(&[text.to_string()], width, 4);
        let mut out = Vec::new();
        for i in 0..rows.len() {
            let (r, _) = rows.get(i).unwrap();
            let end = rows.get(i + 1).map_or(text.len(), |(n, _)| n.byte);
            out.push(" ".repeat(r.indent) + &text[r.byte..end]);
        }
        out
    }

    #[test]
    fn breaks_between_words() {
        assert_eq!(rows("", 10), [""]);
        assert_eq!(rows("just fits!", 10), ["just fits!"]);
        assert_eq!(rows("one two three", 10), ["one two ", "three"]);
        // Rows after the first line up with the first letter.
        assert_eq!(
            rows("  one two three four", 12),
            ["  one two ", "  three four"]
        );
        // But not so far in that little room is left.
        assert_eq!(
            rows("        one two three", 12),
            ["        one ", "    two ", "    three"]
        );
        // A word longer than a row breaks where the row ends, and so does
        // one that would leave the row before it almost empty.
        assert_eq!(rows("abcdefghijklm", 5), ["abcde", "fghij", "klm"]);
        assert_eq!(rows("a bcdefghijklmn", 10), ["a bcdefghi", "jklmn"]);
        // The spaces stay, also at the end.
        assert_eq!(rows("abc       ", 5), ["abc  ", "     "]);
    }

    #[test]
    fn wide_characters_and_tabs() {
        assert_eq!(rows("доставка заказа", 10), ["доставка ", "заказа"]);
        // Two columns each: a row of five holds two.
        assert_eq!(rows("日本語日本", 5), ["日本", "語日", "本"]);
        assert_eq!(rows("\tab cd", 7), ["\tab ", "  cd"]);
        // Hidden characters are as wide as their names, `ZWSP`.
        assert_eq!(rows("ab\u{200b}cd", 6), ["ab\u{200b}", "cd"]);
    }

    /// Whatever the width, every column of a line is on one row, and the
    /// rows go forward.
    #[test]
    fn nothing_is_lost() {
        let odd = format!("a{} b", "\u{fe0f}\u{200d}".repeat(9));
        for text in [
            "\t\tx",
            "日本 語",
            &odd,
            "  a  b   ccccccccc d ",
            "\u{200b}",
        ] {
            let all: usize = text
                .graphemes(true)
                .fold(0, |col, g| col + columns(g, col, 4));
            for width in 1..30 {
                let rows = Rows::wrap(&[text.to_string()], width, 4);
                for i in 0..rows.len() {
                    let (r, next) = rows.get(i).unwrap();
                    let end = next.unwrap_or(all);
                    assert!(end > r.col, "{text:?} at {width}: {rows:?}");
                    assert!(end - r.col + r.indent <= width, "{text:?} at {width}");
                    assert_eq!(rows.row_of(0, r.col), i);
                    assert_eq!(rows.row_of(0, end - 1), i);
                    assert_eq!(rows.place(i), (0, r.col));
                }
            }
        }
    }

    #[test]
    fn rows_of_lines() {
        let lines = ["one two three", "", "x"].map(String::from);
        let rows = Rows::wrap(&lines, 8, 4);
        assert_eq!(rows.len(), 4);
        assert_eq!([0, 1, 2, 3, 5].map(|l| rows.first(l)), [0, 2, 3, 4, 6]);
        assert_eq!(rows.row_of(0, 9), 1);
        assert_eq!(rows.row_of(0, 99), 1);
        assert_eq!([1, 2, 5].map(|r| rows.place(r)), [(0, 8), (1, 0), (4, 0)]);
        assert!(rows.get(4).is_none());

        let rows = Rows::per_line(3);
        assert_eq!((rows.len(), rows.first(3), rows.row_of(1, 50)), (3, 3, 1));
        assert_eq!(rows.place(7), (7, 0));
        assert!(rows.get(3).is_none());
        assert!(Rows::wrap(&[], 8, 4).get(0).is_none());
    }
}
