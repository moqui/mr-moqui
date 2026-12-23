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
//! message's text again). While the scanner does not answer, the message is not taken: a sending server is told to try
//! again, and a sync reads it again later.

use std::borrow::Cow;

use mail_parser::{MessageParser, MessagePart, PartRole};
use moqui_core::entity::EntityFacade;
use moqui_core::resource::malware;
use moqui_core::service::util::field_text;

use super::implementation::find_one;

/// Whose message it is, for the record of a finding.
#[derive(Clone, Copy)]
pub(super) struct Mailbox<'a> {
    pub(super) facade: &'a EntityFacade,
    /// The mail account; empty for a server's own mailbox (`poll#EmailServer`).
    pub(super) account_id: &'a str,
}

impl Mailbox<'_> {
    fn owner(&self) -> Option<String> {
        if self.account_id.is_empty() {
            return None;
        }
        find_one(self.facade, super::sync::ACCOUNT, "emailAccountId", self.account_id)
            .ok()
            .flatten()
            .map(|row| field_text(&row, "userId"))
            .filter(|id| !id.is_empty())
    }
}

/// The files of a message, as its store keeps them (`store::parse_message`): the attachments, and media shown in both
/// bodies.
pub(super) fn is_file(part: &MessagePart<'_>) -> bool {
    part.is_attachment() || part.role() == PartRole::MediaBody
}

/// `raw` with the files the malware scan refuses taken out; `raw` itself with no scanner set, or nothing refused. It
/// waits for the scanner, so not in a transaction.
///
/// # Errors
///
/// The scanner does not answer: the message is to be tried again later.
pub(super) fn without_refused<'a>(raw: &'a [u8], mailbox: Mailbox<'_>) -> Result<Cow<'a, [u8]>, String> {
    if !malware::is_on() {
        return Ok(Cow::Borrowed(raw));
    }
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
        let name = part.attachment_name().map(str::trim).filter(|name| !name.is_empty());
        let name = name.map_or_else(|| format!("attachment-{}", index + 1), str::to_string);
        let content = part.decoded();
        let Err(refusal) = malware::scan(&name, content.len() as u64, &mut content.as_ref()) else {
            continue;
        };
        let place = format!("mail from {from}, account {}", mailbox.account_id);
        let owner = mailbox.owner();
        let file = malware::Incoming {
            name: &name,
            place: &place,
            user_id: owner.as_deref(),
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
