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

//! What a wait looks at (docs/ui/Terminal.md "Driving a session"): `wait#TerminalSession`, `moqui term wait` and the
//! prompt's `wait`. A pattern is matched on the output written since a program's last input, not on what was on the
//! screen before it, so the end marker of the command before cannot end the wait for this one's. With no such input the
//! whole screen counts, since what is waited for may be there already; so does a full-screen program's, which draws in
//! place.

use std::time::{Duration, Instant};

use super::marks::Sent;
use super::output::Shown;
use super::screen::{Read, Scope};
use super::session::{now_millis, Session, Span};

/// A line typed at a shell's prompt is echoed before its command starts. Until the start's mark the echo matches
/// nothing; a shell that has written none after this long marks no starts (or waits for the rest of an open quote).
const ECHO: Duration = Duration::from_secs(2);
/// After an input the status is the last command's until a new one is said. One that says none for this long is taken as
/// it is.
const STATUS: Duration = Duration::from_secs(5);
/// The output fed at a time, and the lines after which it is matched, so a line that scrolls off again in one look is
/// not missed.
const CHUNK: usize = 1024;
const LINES: usize = 900;

/// What a wait waits for: any one of them ends it.
#[derive(Default)]
pub(crate) struct Until {
    pub(crate) statuses: Vec<String>,
    pub(crate) pattern: Option<regex::Regex>,
    pub(crate) prompt: bool,
    pub(crate) quiet_ms: Option<i64>,
    pub(crate) ended: bool,
}

/// One wait on a session.
pub(crate) struct Watch {
    /// The count of the output it looks from: marks and output after it are new.
    from: u64,
    /// No program had sent input: what the screen showed when the wait began counts too.
    whole: bool,
    /// The input sent at `from`.
    sent: Option<Sent>,
    /// The new output as text: where it starts, how far it is fed, and the terminal it is on.
    shown: Option<(u64, u64, Shown)>,
}

/// What one look read of the session.
#[derive(Default)]
pub(crate) struct Seen {
    screen: Option<Read>,
    /// Where the new output starts, and the part of it not yet fed.
    span: Option<(u64, Span)>,
}

impl Watch {
    /// A wait that begins now; `asked` is the count an earlier slice of the same wait, or a send, answered: only what
    /// came after it counts, also once the server started again and knows of no send.
    pub fn begin(session: &Session, asked: Option<u64>) -> Self {
        session.marks(|marks| {
            let last = marks.last_sent().map(|sent| sent.count);
            let from = asked.or(last).unwrap_or(marks.count());
            Self {
                from,
                whole: asked.is_none() && last.is_none(),
                sent: marks.sent_at(from),
                shown: None,
            }
        })
    }

    /// The count it looks from, for the wait's next slice.
    pub fn from(&self) -> u64 {
        self.from
    }

    /// Where the output a pattern is matched on starts: after the mark of the command's start when there is one. `None`
    /// while only the typed line's echo can have come.
    fn start(&self, session: &Session) -> Option<u64> {
        let Some(sent) = self.sent else {
            // a send from before the server started: a line typed at the prompt is echoed up to its command's start
            return session.marks(|marks| match marks.first('C', self.from) {
                Some(started) if marks.prompted_at(self.from) => Some(started.count),
                _ => Some(self.from),
            });
        };
        let (started, prompted) = session.marks(|marks| (marks.first('C', self.from), marks.first('A', self.from)));
        if let Some(started) = started {
            return Some(started.count);
        }
        let echo = sent.entered && sent.at_prompt && prompted.is_none() && sent.at.elapsed() < ECHO;
        (!echo).then_some(self.from)
    }

    /// What `until` needs read of the session: nothing but for a pattern.
    pub fn reading(&self, session: &Session, until: &Until) -> Reading {
        if until.pattern.is_none() {
            return Reading::default();
        }
        if session.marks(super::marks::Marks::full_screen) {
            return Reading {
                screen: true,
                span: None,
            };
        }
        let start = self.start(session);
        let fed = match (&self.shown, start) {
            (Some((from, fed, _)), Some(start)) if *from == start => *fed,
            _ => start.unwrap_or_default(),
        };
        Reading {
            screen: self.whole,
            span: start.map(|start| (start, fed)),
        }
    }

    /// What of `until` holds now, if anything; an ended session ends any wait.
    pub fn matched(&mut self, session: &Session, until: &Until, seen: Seen) -> Option<&'static str> {
        // read before the status, which is said first
        let said = session
            .marks(|marks| marks.sent_at(self.from))
            .is_none_or(|sent| sent.status || sent.at.elapsed() >= STATUS);
        let info = session.info();
        let ended = info.ended.is_some();
        let status = if ended { "ended" } else { info.status.as_str() };
        if (said || ended) && until.statuses.iter().any(|wanted| wanted == status) {
            return Some("status");
        }
        // a prompt after the wait began, or after the last input a program sent (a quick command ends before its wait)
        let prompted = || {
            session.marks(|marks| match self.sent {
                Some(sent) if sent.entered => marks.prompt_after(self.from, Instant::now()).is_some(),
                _ => marks.first('A', self.from).is_some(),
            })
        };
        if until.prompt && prompted() {
            return Some("prompt");
        }
        if until.pattern.as_ref().is_some_and(|pattern| self.shows(pattern, seen)) {
            return Some("pattern");
        }
        if let Some(quiet) = until.quiet_ms {
            if info.last_output > 0 && now_millis() - info.last_output >= quiet {
                return Some("quiet");
            }
        }
        ended.then_some("ended")
    }

    /// Whether what was read shows `pattern`.
    fn shows(&mut self, pattern: &regex::Regex, seen: Seen) -> bool {
        if seen.screen.is_some_and(|read| pattern.is_match(&read.lines.join("\n"))) {
            return true;
        }
        let Some((start, span)) = seen.span else {
            return false;
        };
        // begun again where the output starts elsewhere now, or where the ring no longer held the next of it
        let goes_on = self
            .shown
            .as_ref()
            .is_some_and(|(from, fed, _)| *from == start && *fed == span.from);
        if !goes_on {
            self.shown = Some((start, span.from, Shown::new(span.cols, span.rows)));
        }
        let Some((_, fed, shown)) = self.shown.as_mut() else {
            return false;
        };
        *fed = span.from + span.bytes.len() as u64;
        let mut lines = 0;
        for chunk in span.bytes.chunks(CHUNK) {
            shown.feed(chunk);
            lines += chunk.iter().filter(|byte| **byte == b'\n').count() + chunk.len() / usize::from(span.cols.max(1));
            if lines >= LINES {
                lines = 0;
                if pattern.is_match(&shown.text()) {
                    return true;
                }
            }
        }
        !span.bytes.is_empty() && pattern.is_match(&shown.text())
    }
}

/// What a look reads ([`Watch::reading`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Reading {
    /// The screen's last rows.
    screen: bool,
    /// Where the new output starts, and from where it is not yet fed.
    span: Option<(u64, u64)>,
}

impl Reading {
    pub async fn read(self, session: &Session) -> Seen {
        let mut seen = Seen::default();
        if self.screen {
            let rows = usize::from(session.info().rows.max(1));
            seen.screen = session.screen(Scope::Last(rows), false).await;
        }
        if let Some((start, fed)) = self.span {
            seen.span = session.span(fed, None).await.map(|span| (start, span));
        }
        seen
    }
}
