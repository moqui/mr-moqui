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
use std::time::Instant;

use super::track::Mark;

/// The marks a session keeps; older ones are dropped first.
const KEPT: usize = 256;

/// A mark placed in the session's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    /// A, C or D.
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
}

#[derive(Debug, Default)]
pub(crate) struct Marks {
    count: u64,
    kept: VecDeque<Placed>,
    sent: Option<Sent>,
    /// The count when a program last sent an Enter.
    entered: Option<u64>,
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
        for mark in marks.iter().filter(|mark| matches!(mark.kind, 'A' | 'C' | 'D')) {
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
    }

    /// A program's input, sent now.
    pub fn sent(&mut self, entered: bool) {
        self.sent = Some(Sent {
            count: self.count,
            entered,
            at_prompt: self.at_prompt(),
            at: Instant::now(),
        });
        if entered {
            self.entered = Some(self.count);
        }
    }

    /// The bytes of output so far.
    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn last_sent(&self) -> Option<Sent> {
        self.sent
    }

    pub fn full_screen(&self) -> bool {
        self.full_screen
    }

    /// Whether the shell has written any mark.
    pub fn any(&self) -> bool {
        !self.kept.is_empty()
    }

    /// The first mark of `kind` after count `after`.
    pub fn first(&self, kind: char, after: u64) -> Option<Placed> {
        self.kept
            .iter()
            .find(|mark| mark.kind == kind && mark.count > after)
            .copied()
    }

    /// Whether the shell is at its prompt: that was its last mark, and no program has sent an Enter since.
    pub fn at_prompt(&self) -> bool {
        self.kept
            .back()
            .is_some_and(|last| last.kind == 'A' && self.entered.is_none_or(|entered| entered < last.count))
    }
}
