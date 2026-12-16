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

//! `run#TerminalCommand` (docs/ui/Terminal.md "Driving a session"): one line typed at a shell's prompt, waited on to
//! its end, and answered with its exit status and its own output. The shell's marks (OSC 133) say where the command
//! starts and ends, so it needs a shell that writes them and is at its prompt; anything else is for a send and a wait.
//! Called again with no text it goes on with the line typed last, for a caller that waits in slices. What a program
//! prints can hold marks too, so the exit status and the cut of the output are what the terminal showed, not proof.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use super::drive::{about, caller_and_target, count_of, out, timeout_of, Out, WaitSlot, WAIT_STEP};
use super::marks::{Marks, Placed};
use super::services::{refuse, text};
use super::session::{now_millis, Session, NOT_AT_PROMPT};

/// How long a shell that is starting, or a command that is just ending, may take to its prompt before a run is refused.
const PROMPT_WAIT: Duration = Duration::from_secs(3);
/// A session older than this with no mark has a shell that writes none.
const MARKS_AGE_MS: i64 = 10_000;
/// The characters of output answered when the call does not say, and at most.
const OUTPUT: usize = 20_000;
const OUTPUT_MAX: usize = 200_000;

pub(super) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, run_terminal_command)
}

/// How far a run's line has come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Progress {
    /// Its command's start.
    started: Option<u64>,
    /// Where its output ends, with the exit status the shell gave: its end mark, or the next prompt.
    end: Option<(u64, Option<i32>)>,
    /// That end is a prompt drawn again after a line that failed before it ran, its text in the output.
    redrawn: bool,
}

/// How far the line typed at count `from` has come. A line of only a comment starts no command, and one that does not
/// parse has an end and no start: the next prompt ends them.
fn progress(marks: &Marks, from: u64) -> Progress {
    let started = marks.first('C', from).map(|mark| mark.count);
    let after = started.unwrap_or(from);
    let prompt = marks.first('A', after);
    let before = |mark: &Placed| prompt.is_none_or(|prompt| mark.count < prompt.count);
    let finished = marks.first('D', after).filter(before);
    let redrawn = match prompt {
        None if started.is_none() && finished.is_none() => marks.prompt_after(from, Instant::now()),
        _ => None,
    };
    let end = match (finished, prompt) {
        // without its start, an end alone may be that of a command typed before: the prompt says it is this line's
        (Some(finished), Some(_)) => Some((finished.count, finished.status)),
        (Some(finished), None) if started.is_some() => Some((finished.count, finished.status)),
        (None, Some(prompt)) => Some((prompt.count, None)),
        _ => redrawn.map(|count| (count, None)),
    };
    Progress {
        started,
        end,
        redrawn: redrawn.is_some(),
    }
}

/// The line as it is typed: one line of text, since each line would be a command of its own and a control character
/// is a key.
fn line_of(text: &str) -> Result<String, &'static str> {
    let line = text.trim_end_matches(['\r', '\n']);
    if line.contains(['\r', '\n']) {
        return Err("A run takes one line: join the commands with && or ;, or send the lines and wait");
    }
    if line.chars().any(char::is_control) {
        return Err("A run's line has no control characters or tabs: send them as keys");
    }
    Ok(line.to_string())
}

/// Type `line` at the prompt: the count it was typed at, or the refusal's code and message.
fn typed(session: &Arc<Session>, line: &str) -> Result<u64, (&'static str, String)> {
    let deadline = Instant::now() + PROMPT_WAIT;
    loop {
        let (sending, line) = (Arc::clone(session), line.to_string());
        let sent = crate::edge::block_on(async move { sending.send_line(line).await })
            .unwrap_or_else(|_| Err("That terminal session no longer reads its input".to_string()));
        match sent {
            Ok(count) => return Ok(count),
            Err(why) if why != NOT_AT_PROMPT => return Err(("badInput", why)),
            Err(_) => {}
        }
        let (marked, user) = session.marks(|marks| (marks.any(), marks.user_typed()));
        if Instant::now() >= deadline || (!marked && now_millis() - session.started > MARKS_AGE_MS) {
            return Err(if user {
                (
                    "busy",
                    "The user has typed at the prompt since it was shown, and a line typed now would join theirs: ask \
                     them to run or clear it (Ctrl+C)"
                        .to_string(),
                )
            } else if marked {
                (
                    "busy",
                    "The shell is not at its prompt: a command, another shell or an unfinished line is open in it. Read \
                     the screen; send input to it, or wait for its prompt"
                        .to_string(),
                )
            } else {
                (
                    "noMarks",
                    "This session's shell does not mark its commands (OSC 133), so a run cannot tell where one ends: \
                     send the line, then wait and read"
                        .to_string(),
                )
            });
        }
        std::thread::sleep(WAIT_STEP);
    }
}

/// `run#TerminalCommand`: `text` typed as one line at the shell's prompt, waited on for at most `timeoutSeconds`; with
/// no `text`, the line typed at `fromCount` (the last one sent by default) waited on further. Answers `finished`,
/// `exitStatus` (the command's, or the session's when the line ended it) and `output`, its middle left out past
/// `maxChars` (`truncated`), with `startLost` when the kept output no longer holds its start.
pub fn run_terminal_command(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let line = match line_of(&text(parameters, "text")) {
        Ok(line) => line,
        Err(why) => return refuse("badInput", why),
    };
    if !line.is_empty() {
        // input runs code: never under an agent's fence or in a sim, as a send is not
        moqui_core::entity::fence::check_effect(moqui_core::entity::fence::Effect::Process, "run#TerminalCommand")?;
    }
    let (_registry, session) = match caller_and_target(parameters, !line.is_empty()) {
        Ok(found) => found,
        Err(refused) => return refused,
    };
    // one look holds nothing up
    let _slot = match WaitSlot::take(&session.username) {
        None if !(line.is_empty() && timeout_of(parameters).is_zero()) => {
            return refuse("limit", "At most 4 waits on terminal sessions at once")
        }
        slot => slot,
    };
    let from = if line.is_empty() {
        let last = || session.marks(|marks| marks.last_sent().map(|sent| sent.count));
        match count_of(parameters, "fromCount").or_else(last) {
            Some(from) => from,
            None => {
                return refuse(
                    "badInput",
                    "Nothing was typed in that session to go on with: give the text to run",
                )
            }
        }
    } else {
        match typed(&session, &line) {
            Ok(from) => from,
            Err((code, why)) => return refuse(code, &why),
        }
    };
    let deadline = Instant::now() + timeout_of(parameters);
    let (progress, ended) = loop {
        // the end is read before the marks, so the marks of what it wrote last are in them
        let ended = session.info().ended;
        let progress = session.marks(|marks| progress(marks, from));
        if progress.end.is_some() || ended.is_some() || Instant::now() >= deadline {
            break (progress, ended);
        }
        std::thread::sleep(WAIT_STEP.min(deadline.saturating_duration_since(Instant::now())));
    };
    let start = progress.started.unwrap_or(from);
    let (reading, end) = (Arc::clone(&session), progress.end.map(|(end, _)| end));
    let span = crate::edge::block_on(async move { reading.span(start, end).await })
        .ok()
        .flatten();
    let max = count_of(parameters, "maxChars").map_or(OUTPUT, |max| {
        usize::try_from(max).unwrap_or(OUTPUT_MAX).clamp(200, OUTPUT_MAX)
    });
    let (output, truncated, lost) = span.map_or_else(Default::default, |span| {
        // with no start mark the line's echo comes first
        let echo = if progress.started.is_none() && span.from == start {
            span.bytes
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(span.bytes.len(), |at| at + 1)
        } else {
            0
        };
        let mut bytes = &span.bytes[echo..];
        if progress.redrawn {
            bytes = &bytes[..bytes.iter().rposition(|byte| *byte == b'\n').unwrap_or(0)];
        }
        let (output, truncated) = super::output::text(bytes, span.cols, span.rows, max);
        (output, truncated, span.from > start)
    });
    let finished = progress.end.is_some() || ended.is_some();
    let status = match (progress.end, &ended) {
        (Some((_, status)), _) => status.map(i64::from),
        (None, Some((status, _))) => Some(i64::from(*status)),
        (None, None) => None,
    };
    let mut value = about(&session, None);
    value["exitStatus"] = serde_json::json!(status);
    value["count"] = serde_json::json!(session.marks(Marks::count));
    value["from"] = serde_json::json!(from);
    value["started"] = serde_json::json!(progress.started.is_some());
    value["finished"] = serde_json::json!(finished);
    value["timedOut"] = serde_json::json!(!finished);
    value["output"] = serde_json::json!(output);
    value["truncated"] = serde_json::json!(truncated);
    value["startLost"] = serde_json::json!(lost);
    out(value)
}

#[cfg(test)]
mod tests {
    use super::{line_of, progress, Progress};
    use crate::term::marks::Marks;
    use crate::term::track::Tracker;

    fn marks(output: &[u8]) -> Marks {
        let (mut marks, mut tracker) = (Marks::default(), Tracker::default());
        marks.output(output.len(), &tracker.feed(output).marks, false);
        marks
    }

    #[test]
    fn a_line_ends_at_its_end_mark_or_the_next_prompt() {
        let typed = b"\x1b]133;A\x07$ ".len() as u64;
        let of = |after: &str| progress(&marks(format!("\x1b]133;A\x07$ {after}").as_bytes()), typed);
        let (c, d, a) = ("\x1b]133;C\x07", "\x1b]133;D;3\x07", "\x1b]133;A\x07");
        let count = |text: &str| typed + text.len() as u64;
        assert_eq!(of("ls\r\n"), Progress::default());
        let running = of(&format!("ls\r\n{c}out"));
        assert_eq!(
            (running.started, running.end),
            (Some(count(&format!("ls\r\n{c}"))), None)
        );
        let ended = format!("ls\r\n{c}out{d}");
        assert_eq!(of(&ended).end, Some((count(&ended), Some(3))));
        // a comment starts nothing; a line that does not parse has an end alone, which only the prompt makes its own
        let comment = format!("# x\r\n{a}");
        assert_eq!(
            (of(&comment).started, of(&comment).end),
            (None, Some((count(&comment), None)))
        );
        assert_eq!(of(&format!("echo )\r\nbad{d}")).end, None);
        assert_eq!(
            of(&format!("echo )\r\nbad{d}{a}")).end,
            Some((count(&format!("echo )\r\nbad{d}")), Some(3)))
        );
        // the next line's marks are not this one's
        let next = format!("ls\r\n{c}{d}{a}$ x\r\n{c}");
        assert_eq!(of(&next).end, Some((count(&format!("ls\r\n{c}{d}")), Some(3))));
    }

    #[test]
    fn a_run_takes_one_line() {
        assert_eq!(line_of("ls -l\n").unwrap(), "ls -l");
        assert!(line_of("cd x\nls").is_err());
        assert!(line_of("ls\x03").is_err());
        assert_eq!(line_of("").unwrap(), "");
    }
}
