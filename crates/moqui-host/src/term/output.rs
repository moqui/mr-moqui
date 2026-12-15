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
//! ([`super::waiting`]) and what a run answers ([`super::run`]). The session's screen ([`super::screen`]) holds what came
//! before it too, so it cannot say what is new. A line the width wrapped is one line here.

use std::num::NonZeroU16;

/// The lines kept above the screen.
const SCROLLBACK: usize = 2000;
/// Of output with more lines than that, the first ones kept.
const HEAD: usize = 700;
/// The bytes taken at a time while the first lines are waited for.
const CHUNK: usize = 8 * 1024;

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

/// `bytes` of output as text of at most about `max` characters, its middle left out when it is longer, and whether it
/// was.
pub(super) fn text(bytes: &[u8], cols: u16, rows: u16, max: usize) -> (String, bool) {
    let mut shown = Shown::new(cols, rows);
    let mut head: Option<Vec<(String, bool)>> = None;
    let mut rest = bytes;
    while !rest.is_empty() {
        let (chunk, after) = rest.split_at(rest.len().min(CHUNK));
        shown.feed(chunk);
        rest = after;
        if head.is_none() {
            let above = shown.above();
            if above.len() >= HEAD {
                head = Some(above.into_iter().take(HEAD).collect());
            }
        }
    }
    let mut tail = shown.above();
    match head {
        // the scrollback is full: its first lines are gone, and the head's are put in the place of some of the rest
        Some(head) if tail.len() >= SCROLLBACK => {
            tail.drain(..HEAD);
            tail.extend(shown.on_screen());
            let (first, last) = (joined(&head), joined(&tail));
            (
                format!(
                    "{}\n[... output left out ...]\n{}",
                    head_of(&first, max / 2),
                    tail_of(&last, max / 2)
                ),
                true,
            )
        }
        _ => {
            tail.extend(shown.on_screen());
            let all = joined(&tail);
            let count = all.chars().count();
            if count <= max {
                return (all, false);
            }
            let (first, last) = (head_of(&all, max / 2), tail_of(&all, max / 2));
            let left = count - first.chars().count() - last.chars().count();
            (format!("{first}\n[... {left} characters left out ...]\n{last}"), true)
        }
    }
}

/// The first `max` characters, back to a line's end when one is near.
fn head_of(text: &str, max: usize) -> &str {
    let end = text.char_indices().nth(max).map_or(text.len(), |(at, _)| at);
    if end == text.len() {
        return text;
    }
    let cut = &text[..end];
    match cut.rfind('\n') {
        Some(line) if line >= end / 2 => &cut[..line],
        _ => cut,
    }
}

/// The last `max` characters, on to a line's start when one is near.
fn tail_of(text: &str, max: usize) -> &str {
    let count = text.chars().count();
    if count <= max {
        return text;
    }
    let start = text.char_indices().nth(count - max).map_or(0, |(at, _)| at);
    let cut = &text[start..];
    match cut.find('\n') {
        Some(line) if line < cut.len() / 2 => &cut[line + 1..],
        _ => cut,
    }
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn output_is_read_as_lines_and_cut_in_the_middle() {
        assert_eq!(
            text(b"\x1b[1mone\x1b[0m\r\n10%\r100%\r\n", 80, 24, 1000),
            ("one\n100%".to_string(), false)
        );
        // a line the width wrapped is one
        assert_eq!(text("x".repeat(25).as_bytes(), 10, 5, 1000).0, "x".repeat(25));
        let many: String = (0..20_000).map(|n| format!("line {n}\r\n")).collect();
        let (cut, left_out) = text(many.as_bytes(), 80, 24, 1000);
        assert!(left_out && cut.len() < 1100, "{}", cut.len());
        assert!(
            cut.starts_with("line 0\nline 1\n") && cut.ends_with("\nline 19999"),
            "{cut}"
        );
        assert!(cut.contains("left out"));
        let some: String = (0..100).map(|n| format!("line {n}\r\n")).collect();
        let (cut, left_out) = text(some.as_bytes(), 80, 24, 200);
        assert!(
            left_out && cut.starts_with("line 0\n") && cut.ends_with("\nline 99"),
            "{cut}"
        );
    }
}
