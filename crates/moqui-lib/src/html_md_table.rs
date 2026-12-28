/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! A table of HTML as one of markdown, for [`super`]: a markdown table has no spans, so a cell over several columns or rows
//! has empty ones after it, and its first row is its head.

/// The most columns and rows that empty cells are written for. A cell that is there is never left out.
const MOST_SPAN: usize = 256;
/// The bytes of a cell beside its text.
const AROUND: usize = 3;

#[derive(Default)]
pub(super) struct Table {
    rows: Vec<Vec<String>>,
    /// Whether a row has begun, and whether it has a cell yet.
    in_row: bool,
    has_cell: bool,
    /// The number of the row that is open or comes next, those that are not written counted too.
    row: usize,
    /// For each column, the number of the first row that no cell above reaches into. Kept so that a row takes no work for the
    /// columns it has no cell in.
    covered: Vec<usize>,
    /// The bytes its cells take when they are written.
    bytes: usize,
}

impl Table {
    pub(super) fn bytes_written(&self) -> usize {
        self.bytes
    }

    /// The next cell of the row, `columns` wide and `rows` high.
    pub(super) fn cell(&mut self, text: String, columns: usize, rows: usize) {
        if !std::mem::replace(&mut self.has_cell, true) {
            self.rows.push(Vec::new());
        }
        let Some(row) = self.rows.last_mut() else { return };
        // the columns that a cell above reaches into come first
        while self.covered.get(row.len()).is_some_and(|to| *to > self.row) {
            row.push(String::new());
            self.bytes += AROUND;
        }
        let from = row.len();
        self.bytes += text.len() + AROUND;
        row.push(text);
        for _ in 1..columns.clamp(1, MOST_SPAN) {
            row.push(String::new());
            self.bytes += AROUND;
        }
        let rows = rows.clamp(1, MOST_SPAN);
        if rows > 1 {
            self.covered.resize(self.covered.len().max(row.len()), 0);
            for to in &mut self.covered[from..row.len()] {
                *to = (*to).max(self.row + rows);
            }
        }
    }

    pub(super) fn begin_row(&mut self) {
        self.end_row();
        self.in_row = true;
    }

    /// The row ends. One with no cell of its own is not written, though a cell above reaches into it.
    pub(super) fn end_row(&mut self) {
        let begun = std::mem::take(&mut self.in_row);
        let has_cell = std::mem::take(&mut self.has_cell);
        self.row += usize::from(begun || has_cell);
    }

    /// Its lines, none when it has no cell.
    pub(super) fn lines(&self) -> impl Iterator<Item = String> + '_ {
        let width = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        self.rows.iter().enumerate().flat_map(move |(at, row)| {
            let cells = (0..width).map(|column| row.get(column).map_or("", String::as_str));
            let cells: Vec<&str> = cells.collect();
            let under = (at == 0).then(|| format!("|{}", " --- |".repeat(width)));
            std::iter::once(format!("| {} |", cells.join(" | "))).chain(under)
        })
    }
}
