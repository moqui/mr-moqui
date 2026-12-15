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

//! A stretch of a session's output as text, on a terminal of its own: what a wait matches its pattern on
//! ([`super::waiting`]). The session's screen ([`super::screen`]) holds what came
//! before it too, so it cannot say what is new. A line the width wrapped is one line here.

use std::num::NonZeroU16;

/// The lines kept above the screen.
const SCROLLBACK: usize = 2000;
pub(super) struct Shown {
    parser: vt100::Parser,
}

impl Shown {
    pub fn new(cols: u16, rows: u16) -> Self {
        let size = |value: u16| NonZeroU16::new(value).unwrap_or(NonZeroU16::MIN);
        Self {
            parser: vt100::Parser::new(size(rows), size(cols), SCROLLBACK),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    /// The lines that scrolled off, with whether each goes on in the next one.
    fn above(&mut self) -> Vec<(String, bool)> {
        let screen = self.parser.screen_mut();
        let (rows, cols) = screen.size();
        screen.set_scrollback(usize::MAX);
        let total = screen.scrollback();
        let mut lines = Vec::with_capacity(total);
        let mut offset = total;
        while offset > 0 {
            screen.set_scrollback(offset);
            let page = offset.min(usize::from(rows.get()));
            lines.extend(
                (0..rows.get())
                    .zip(screen.rows(0, cols.get()))
                    .take(page)
                    .map(|(row, line)| (line, screen.row_wrapped(row))),
            );
            offset -= page;
        }
        screen.set_scrollback(0);
        lines
    }

    fn on_screen(&self) -> Vec<(String, bool)> {
        let screen = self.parser.screen();
        (0..screen.size().0.get())
            .zip(screen.rows(0, screen.size().1.get()))
            .map(|(row, line)| (line, screen.row_wrapped(row)))
            .collect()
    }

    /// All its lines, the last [`SCROLLBACK`] above the screen and the screen's.
    pub fn text(&mut self) -> String {
        let mut lines = self.above();
        lines.extend(self.on_screen());
        joined(&lines)
    }
}

/// The lines as text: wrapped ones joined, their ends trimmed, the empty ones at the end left out.
fn joined(lines: &[(String, bool)]) -> String {
    let mut text = String::new();
    for (line, wrapped) in lines {
        if *wrapped {
            text.push_str(line);
        } else {
            text.push_str(line.trim_end());
            text.push('\n');
        }
    }
    text.truncate(text.trim_end().len());
    text
}
