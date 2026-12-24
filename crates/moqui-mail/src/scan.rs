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

//! The malware scan of the files of a message that comes in (`moqui_core::resource::malware`), before it is stored, given to an
//! email rule or answered for: delivered over SMTP, fetched by IMAP or POP3, or imported.
//!
//! A message is not lost for a file the scan refuses: the file's part becomes a short text that says so, under the
//! file's name with `.txt` after it, and everything that reads the message sees that one ([`without_refused`] gives the
//! message's text again). A message attached to one is a file, and so are its own files: it goes whole when one of them is
//! refused. While the scanner does not answer, the message is not taken: a sending server is told to try
//! again, and a sync reads it again later.
//!
//! A file can be made to take a scanner longer than its time limit, whoever sends it, and must not end the sync of the
//! mailbox it was sent to. So where a mailbox is read, a file with no answer while the scanner does answer a ping holds up
//! its own message alone ([`NotYet::Outlasted`]), and in the third session its place has a note too. It is never let in.
//! Many files that each take nearly as long as they may do the same together, so the files of a message have a time limit
//! too, and the messages of a session ([`Time`]).

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mail_parser::{MessageParser, MessagePart, PartFlags, PartRole};
use moqui_core::context::ExecutionContext;
use moqui_core::resource::malware::{self, Refusal, Round};
use sha2::{Digest, Sha256};

/// How deep a message in a message in a message is read; one deeper is refused, as nobody has looked at its files.
const DEPTH: usize = 5;
/// The sessions of a mailbox that read a message again for a file that outlasts the scanner; in the last of them the file's
/// place has a note.
pub(super) const SESSIONS: u32 = 3;

/// The time that the files of a message have together where no session reads it, as a sync's have.
const MESSAGE: Duration = Duration::from_secs(180);

/// The time that a session of a mailbox has for the scans of its messages, so that slow ones do not take it past its end.
pub(super) struct Time {
    /// The whole session's: a sync's lease, a poll's transaction.
    session: Duration,
    spent: Cell<Duration>,
}

impl Time {
    pub(super) fn of(session: Duration) -> Self {
        Self {
            session,
            spent: Cell::new(Duration::ZERO),
        }
    }

    /// What the files of the next message have together: a fifth of the session, and nothing once half of the session went
    /// by in scans.
    fn message(&self) -> Duration {
        if self.spent.get() * 2 < self.session {
            self.session / 5
        } else {
            Duration::ZERO
        }
    }
}

/// Why a message is not taken now, with what its reader is told.
#[derive(Debug)]
pub(super) enum NotYet {
    /// The scanner does not answer, so no other message can be taken either.
    NoScanner(String),
    /// The scanner answers, but was not done with a file of this message in its time limit, or with all of them in theirs.
    Outlasted(String),
    /// The session has no more time to scan, and this message has a file to scan. It says nothing of the message, so it is
    /// not counted.
    NoTime(String),
}

/// A message to take, without the files the scan refused.
pub(super) struct Taken<'a> {
    pub(super) raw: Cow<'a, [u8]>,
    /// A file is left out that the scanner was never done with, so nobody knows whether it is bad.
    pub(super) unscanned: bool,
}

/// The messages with a file that outlasted the scanner, by their account and digest, and in how many sessions so far: for
/// the mailboxes that keep no count of their own, those read by POP3 and by `poll#EmailServer`. In memory, so a server that
/// starts counts anew, and each member of a cluster its own.
#[derive(Default)]
struct Outlasted(Mutex<BTreeMap<(String, [u8; 32]), u32>>);

/// The most messages counted; past them the count of all starts anew.
const MOST_COUNTED: usize = 1000;

/// The files of a message, as its store keeps them (`store::parse_message`): the attachments, and media shown in both
/// bodies.
pub(super) fn is_file(part: &MessagePart<'_>) -> bool {
    part.is_attachment() || part.role() == PartRole::MediaBody
}

/// `raw` with the files the malware scan refuses taken out; `raw` itself with no scanner set, or nothing refused. It
/// waits for the scanner, so not in a transaction. `account_id` is the mail account it came to, empty for a server's own
/// mailbox (`poll#EmailServer`).
///
/// # Errors
///
/// The scanner does not answer, or not in time: the message is to be tried again later.
pub(super) fn without_refused<'a>(raw: &'a [u8], account_id: &str) -> Result<Cow<'a, [u8]>, String> {
    match noted(raw, account_id, None, MESSAGE) {
        Ok(taken) => Ok(taken.raw),
        Err(NotYet::NoScanner(told) | NotYet::Outlasted(told) | NotYet::NoTime(told)) => Err(told),
    }
}

/// [`without_refused`] for a message read from its mailbox in a session with `time`, which had a file that outlasted the
/// scanner in `before` sessions already.
///
/// # Errors
///
/// The message is to be read again in the next session.
pub(super) fn in_session<'a>(raw: &'a [u8], account_id: &str, before: u32, time: &Time) -> Result<Taken<'a>, NotYet> {
    let started = Instant::now();
    let taken = noted(raw, account_id, Some(before), time.message());
    time.spent.set(time.spent.get() + started.elapsed());
    taken
}

/// [`in_session`] for a mailbox that keeps no count of its own.
///
/// # Errors
///
/// As [`in_session`].
pub(super) fn in_counted_session<'a>(raw: &'a [u8], account_id: &str, time: &Time) -> Result<Taken<'a>, NotYet> {
    let counted = ExecutionContext::with_current(|ec| ec.factory().extension(|_| Outlasted::default()));
    let Some(counted) = counted.filter(|_| malware::is_on()) else {
        return in_session(raw, account_id, 0, time);
    };
    let message = (account_id.to_string(), Sha256::digest(raw).into());
    let before = moqui_lib::sync::lock(&counted.0).get(&message).copied().unwrap_or(0);
    let taken = in_session(raw, account_id, before, time);
    let mut counts = moqui_lib::sync::lock(&counted.0);
    match &taken {
        Ok(_) => {
            counts.remove(&message);
        }
        Err(NotYet::Outlasted(_)) => {
            if counts.len() >= MOST_COUNTED {
                counts.clear();
            }
            counts.insert(message, before + 1);
        }
        Err(NotYet::NoScanner(_) | NotYet::NoTime(_)) => {}
    }
    taken
}

/// `raw` with a note for each file refused; `before` as [`in_session`]'s, none where a file that outlasts the scanner is
/// waited for as the scanner itself is. The files have the time `limit` together; those left then get their notes unsent
/// in the last session.
fn noted<'a>(raw: &'a [u8], account_id: &str, before: Option<u32>, limit: Duration) -> Result<Taken<'a>, NotYet> {
    let owner = format!("mail account {account_id}");
    let last = Instant::now() + limit;
    let round = || Round::begin(&owner).map(|round| round.until(last));
    let as_it_is = Taken {
        raw: Cow::Borrowed(raw),
        unscanned: false,
    };
    let Some(mut scans) = round() else {
        return Ok(as_it_is);
    };
    // one that is no message is its reader's to refuse
    let Some(message) = MessageParser::default().parse(raw) else {
        return Ok(as_it_is);
    };
    let from = message
        .from()
        .and_then(|list| list.first())
        .and_then(|mailbox| mailbox.address().map(str::to_string))
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut copied = 0;
    let mut unscanned = false;
    for (index, part) in message.root().parts().filter(is_file).enumerate() {
        let name = name_of(&part, index);
        let mut told = Refusal::Unreadable.text(&name);
        if !unscanned || Instant::now() < last {
            let Some((bad, refusal)) = refused(&mut scans, &part, &name, 0) else {
                continue;
            };
            if refusal.is_for_now() && limit.is_zero() {
                return Err(NotYet::NoTime(refusal.text(&bad)));
            }
            // the sender gave it, not the user whose mailbox it came to
            let place = format!("mail to account {account_id}");
            let file = malware::Incoming {
                name: &bad,
                place: &place,
                giver: malware::Giver::Stranger(&from),
            };
            told = malware::refuse(&file, &refusal).message().to_string();
            if refusal.is_for_now() {
                let Some(before) = before.filter(|_| scans.outlasted()) else {
                    return Err(NotYet::NoScanner(told));
                };
                if before + 1 < SESSIONS {
                    return Err(NotYet::Outlasted(told));
                }
                tracing::warn!(
                    account = %account_id,
                    "The malware scanner was not done with the file {bad:?} of a message to account {account_id} in \
                     {SESSIONS} sessions: a note takes its place, and that of the others there is no time for"
                );
                told = Refusal::Unreadable.text(&bad);
                unscanned = true;
                // for the message's other files: a round ends with its first file that has no answer
                match round() {
                    Some(next) => scans = next,
                    None => return Err(NotYet::NoScanner(told)),
                }
            }
        }
        let start = offset(part.offset_header(), raw).max(copied);
        out.extend_from_slice(&raw[copied..start]);
        write_note(&mut out, raw, &part, &name, &told);
        copied = offset(part.offset_end(), raw).max(start);
    }
    if copied == 0 {
        return Ok(as_it_is);
    }
    out.extend_from_slice(&raw[copied..]);
    Ok(Taken {
        raw: Cow::Owned(out),
        unscanned,
    })
}

fn name_of(part: &MessagePart<'_>, index: usize) -> String {
    let name = part.attachment_name().map(str::trim).filter(|name| !name.is_empty());
    name.map_or_else(|| format!("attachment-{}", index + 1), str::to_string)
}

/// The file refused in `part`, by its name, and why: the part itself, or one of a message it holds, `depth` messages deep.
/// A mail that waits is read again, so what was found clean is not sent again.
fn refused(round: &mut Round, part: &MessagePart<'_>, name: &str, depth: usize) -> Option<(String, Refusal)> {
    round.renew();
    if let Err(refusal) = round.scan_unless_known(name, &part.decoded()) {
        return Some((name.to_string(), refusal));
    }
    let unread = |part: &MessagePart<'_>| part.flags().contains(PartFlags::LIMIT_REACHED);
    let is_message = part.is_content_type("message", "rfc822") || part.is_content_type("message", "global");
    let unreadable = match part.nested() {
        Some(_) if depth >= DEPTH => true,
        Some(message) if message.parts().any(|part| unread(&part)) => true,
        Some(message) => {
            return message
                .parts()
                .filter(is_file)
                .enumerate()
                .find_map(|(index, part)| refused(round, &part, &name_of(&part, index), depth + 1))
        }
        None => is_message || unread(part),
    };
    unreadable.then(|| (name.to_string(), Refusal::Unreadable))
}

fn offset(at: u32, raw: &[u8]) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX).min(raw.len())
}

/// The part that stands for a refused one: `text`, as a file of its own. A message that is one file alone keeps its
/// header fields, but for those that describe the content.
fn write_note(out: &mut Vec<u8>, raw: &[u8], part: &MessagePart<'_>, name: &str, text: &str) {
    for header in part.headers() {
        if header.raw_name().to_ascii_lowercase().starts_with("content-") {
            continue;
        }
        let field = &raw[offset(header.offset_field(), raw)..offset(header.offset_end(), raw)];
        out.extend_from_slice(field.trim_ascii_end());
        out.extend_from_slice(b"\r\n");
    }
    let mut encoded = String::new();
    for byte in format!("{name}.txt").bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    out.extend_from_slice(
        format!(
            "Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\
             Content-Disposition: attachment; filename*=utf-8''{encoded}\r\n\r\n{text}\r\n"
        )
        .as_bytes(),
    );
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
