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

use std::borrow::Cow;

use mail_parser::{MessageParser, MessagePart, PartFlags, PartRole};
use moqui_core::resource::malware::{self, Refusal, Round};

/// How deep a message in a message in a message is read; one deeper is refused, as nobody has looked at its files.
const DEPTH: usize = 5;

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
/// The scanner does not answer: the message is to be tried again later.
pub(super) fn without_refused<'a>(raw: &'a [u8], account_id: &str) -> Result<Cow<'a, [u8]>, String> {
    let Some(mut round) = Round::begin(&format!("mail account {account_id}")) else {
        return Ok(Cow::Borrowed(raw));
    };
    // one that is no message is its reader's to refuse
    let Some(message) = MessageParser::default().parse(raw) else {
        return Ok(Cow::Borrowed(raw));
    };
    let from = message
        .from()
        .and_then(|list| list.first())
        .and_then(|mailbox| mailbox.address().map(str::to_string))
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut copied = 0;
    for (index, part) in message.root().parts().filter(is_file).enumerate() {
        let name = name_of(&part, index);
        let Some((bad, refusal)) = refused(&mut round, &part, &name, 0) else {
            continue;
        };
        // the sender gave it, not the user whose mailbox it came to
        let place = format!("mail to account {account_id}");
        let file = malware::Incoming {
            name: &bad,
            place: &place,
            giver: malware::Giver::Stranger(&from),
        };
        let told = malware::refuse(&file, &refusal).message().to_string();
        if refusal.is_for_now() {
            return Err(told);
        }
        let start = offset(part.offset_header(), raw).max(copied);
        out.extend_from_slice(&raw[copied..start]);
        write_note(&mut out, raw, &part, &name, &told);
        copied = offset(part.offset_end(), raw).max(start);
    }
    if copied == 0 {
        return Ok(Cow::Borrowed(raw));
    }
    out.extend_from_slice(&raw[copied..]);
    Ok(Cow::Owned(out))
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
