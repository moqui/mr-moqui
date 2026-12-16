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

//! What a session's shell marks (OSC 133, [`super::track`]) and the input a program sent it say of its commands
//! (docs/ui/Terminal.md "Driving a session"): each prompt (A), start (C) and end (D) with the count of the session's
//! output just after it, so a wait matches only what came after a send, and a run's output is the bytes between its
//! C and its D, read from the ring. Anything that writes to the terminal can write a mark: an exit status from one is
//! what the shell said, never proof.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::track::Mark;

/// The marks a session keeps; older ones are dropped first.
const KEPT: usize = 256;

/// The sends a session keeps.
const SENDS: usize = 16;
/// The output quiet this long after a prompt's end mark, with nothing after it, is a prompt the shell waits at.
const SETTLED: Duration = Duration::from_secs(1);

/// A mark placed in the session's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    /// A, B, C or D.
    pub kind: char,
    /// The count of the output just after the mark.
    pub count: u64,
    /// The exit status a D gave.
    pub status: Option<i32>,
}

/// The last input a program sent (`send#TerminalInput`, `run#TerminalCommand`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sent {
    /// The count of the output when it was sent.
    pub count: u64,
    /// It held an Enter.
    pub entered: bool,
    /// The shell was at its prompt.
    pub at_prompt: bool,
    pub at: Instant,
    /// The session's status was said after it.
    pub status: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Marks {
    count: u64,
    kept: VecDeque<Placed>,
    /// The last inputs programs sent, oldest first.
    sends: VecDeque<Sent>,
    /// The count when a program last sent an Enter.
    entered: Option<u64>,
    /// The count when the user last typed in one of their windows.
    typed: Option<u64>,
    last_output: Option<Instant>,
    /// A program has the alternate screen.
    full_screen: bool,
}

impl Marks {
    /// Of a session whose first byte is count `count` + 1 (one taken back from the holder).
    pub fn starting_at(count: u64) -> Self {
        Self {
            count,
            ..Self::default()
        }
    }

    /// A read of `len` bytes of output, with its marks; `full_screen` when a program has the alternate screen after it.
    pub fn output(&mut self, len: usize, marks: &[Mark], full_screen: bool) {
        self.full_screen = full_screen;
        for mark in marks.iter().filter(|mark| matches!(mark.kind, 'A'..='D')) {
            self.kept.push_back(Placed {
                kind: mark.kind,
                count: self.count + mark.at as u64,
                status: mark.status,
            });
        }
        while self.kept.len() > KEPT {
            self.kept.pop_front();
        }
        self.count += len as u64;
        self.last_output = Some(Instant::now());
    }

    /// A program's input, sent now.
    pub fn sent(&mut self, entered: bool) {
        let now = Instant::now();
        let mut sent = Sent {
            count: self.count,
            entered,
            at_prompt: self.prompted_since(self.entered, now),
            at: now,
            status: false,
        };
        // two with no output between them are one
        if let Some(before) = self.sends.pop_back_if(|before| before.count == self.count) {
            sent.entered |= before.entered;
            sent.at_prompt |= before.at_prompt;
        }
        self.sends.push_back(sent);
        while self.sends.len() > SENDS {
            self.sends.pop_front();
        }
        if entered {
            self.entered = Some(self.count);
        }
    }

    /// The user typed `bytes`; what their terminal answers a program on its own is not typing.
    pub fn typed(&mut self, bytes: &[u8]) {
        if !answers(bytes) {
            self.typed = Some(self.count);
        }
    }

    /// The session's status was said, or changed.
    pub fn status(&mut self) {
        for sent in &mut self.sends {
            sent.status = true;
        }
    }

    /// The bytes of output so far.
    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn last_sent(&self) -> Option<Sent> {
        self.sends.back().copied()
    }

    /// The input sent at count `at`.
    pub fn sent_at(&self, at: u64) -> Option<Sent> {
        self.sends.iter().find(|sent| sent.count == at).copied()
    }

    pub fn full_screen(&self) -> bool {
        self.full_screen
    }

    /// Whether the shell has written any mark.
    pub fn any(&self) -> bool {
        self.kept.iter().any(|mark| mark.kind != 'B')
    }

    /// The first mark of `kind` after count `after`.
    pub fn first(&self, kind: char, after: u64) -> Option<Placed> {
        self.kept
            .iter()
            .find(|mark| mark.kind == kind && mark.count > after)
            .copied()
    }

    /// The shell's last mark but a prompt's end (B).
    fn last(&self) -> Option<Placed> {
        self.kept.iter().rev().find(|mark| mark.kind != 'B').copied()
    }

    /// Whether the shell was at its prompt at count `at`.
    pub fn prompted_at(&self, at: u64) -> bool {
        let before = |mark: &&Placed| mark.kind != 'B' && mark.count <= at;
        self.kept.iter().rev().find(before).is_some_and(|mark| mark.kind == 'A')
    }

    /// The prompt after count `after`: its mark, or failing one the end of a prompt (B) that is the last of the output
    /// and has settled. bash draws its prompt again so, with no other mark, when a history expansion fails. A prompt's
    /// end alone is no proof: one drawn again by Ctrl+L, or after a line typed ahead of it, has output after it.
    pub fn prompt_after(&self, after: u64, now: Instant) -> Option<u64> {
        if let Some(prompt) = self.first('A', after) {
            return Some(prompt.count);
        }
        let end = self.kept.back().filter(|mark| mark.kind == 'B')?;
        let settled = end.count > after
            && end.count == self.count
            && self.last_output.is_some_and(|last| now.duration_since(last) >= SETTLED)
            && self.last().is_some_and(|last| last.kind == 'A');
        settled.then_some(end.count)
    }

    /// Whether the shell is at its prompt, and was there after `input`.
    fn prompted_since(&self, input: Option<u64>, now: Instant) -> bool {
        self.last().is_some_and(|last| last.kind == 'A')
            && input.is_none_or(|input| self.prompt_after(input, now).is_some())
    }

    /// Whether a line may be typed at the shell's prompt: it is there, and neither a program's Enter nor anything the
    /// user typed came since.
    pub fn at_prompt(&self) -> bool {
        self.prompted_since(self.entered.max(self.typed), Instant::now())
    }

    /// Whether only what the user typed keeps a line from the prompt.
    pub fn user_typed(&self) -> bool {
        let now = Instant::now();
        self.prompted_since(self.entered, now) && !self.prompted_since(self.typed, now)
    }
}

/// Whether `bytes` from a window are its terminal's own answer or report: an OSC or DCS, a cursor position, device
/// attributes, a mode, the focus, the mouse.
fn answers(bytes: &[u8]) -> bool {
    match bytes {
        [0x1b, b']' | b'P', ..] => true,
        [0x1b, b'[', b'M', ..] => true,
        [0x1b, b'[', .., last] => matches!(last, b'R' | b'c' | b'n' | b'y' | b't' | b'I' | b'O' | b'M' | b'm'),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::Marks;
    use crate::term::track::Tracker;

    const A: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

    fn writes(marks: &mut Marks, output: &str) {
        marks.output(output.len(), &Tracker::default().feed(output.as_bytes()).marks, false);
    }

    #[test]
    fn a_prompt_drawn_again_after_a_failed_line_is_one_once_it_settled() {
        let mut marks = Marks::default();
        writes(&mut marks, A);
        assert!(marks.at_prompt());
        marks.sent(true);
        let from = marks.count();
        writes(
            &mut marks,
            "echo \"!x\"\r\nbash: !x\": event not found\r\n$ \x1b]133;B\x07",
        );
        let later = Instant::now() + Duration::from_secs(2);
        assert_eq!(marks.prompt_after(from, Instant::now()), None, "not settled");
        assert_eq!(marks.prompt_after(from, later), Some(marks.count()));
        // output after the prompt's end, as of a line typed ahead of it, is no prompt
        writes(&mut marks, "ls\r\n");
        assert_eq!(marks.prompt_after(from, later), None);
    }

    #[test]
    fn what_the_user_typed_since_the_prompt_keeps_a_line_away() {
        let mut marks = Marks::default();
        writes(&mut marks, A);
        // the terminal's own answers are not typing: the cursor's place, the focus
        marks.typed(b"\x1b[12;40R");
        marks.typed(b"\x1b[I");
        assert!(marks.at_prompt());
        marks.typed(b"rm -rf ");
        writes(&mut marks, "rm -rf ");
        assert!(!marks.at_prompt() && marks.user_typed());
        writes(&mut marks, "^C\r\n");
        writes(&mut marks, A);
        assert!(marks.at_prompt() && !marks.user_typed());
    }
}
