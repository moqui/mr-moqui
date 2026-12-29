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

//! Read-only mail, contact and calendar parts (plans/archive/Document-Reading.md). No imports or remote loads.
use std::io::BufReader;

use super::{charge, json, member_entry, Document, Result};
use crate::context::ExecutionContext;
use mail_parser::{MessageParser, PartRole};
use moqui_lib::{
    object::{to_plain_string, Value},
    pim::{line, vcard},
};

pub(super) fn mail(ext: &str, bytes: &[u8], selected: Option<&str>, doc: &mut Document) -> Result {
    let mut index = 0;
    if ext == "eml" {
        return one(bytes, 1, selected, &mut index, doc);
    }
    if !bytes.starts_with(b"From ") {
        return Err("malformed");
    }
    let mut valid = false;
    // a list alone ends where a read is refused, and the messages after it are counted
    let is_list = doc.info && selected.is_none();
    let (mut count, mut is_full) = (0, false);
    for (i, msg) in mail_parser::mailbox::mbox::MessageIterator::new(BufReader::new(bytes)).enumerate() {
        doc.check()?;
        count += 1;
        if is_full {
            continue;
        }
        if i >= super::MEMBERS && !is_list {
            return Err("limit");
        }
        let r = msg
            .map_err(|_| "malformed")
            .and_then(|m| one(&m.unwrap_contents(), i + 1, selected, &mut index, doc));
        match r {
            Err("malformed") => doc.warn(&format!("Message {} could not be read", i + 1)),
            Err("limit") if is_list => is_full = true,
            Err(e) => return Err(e),
            Ok(()) => valid = true,
        }
        if doc.member.is_some() || (doc.cut && selected.is_none()) {
            break;
        }
    }
    if !valid {
        return Err("malformed");
    }
    if is_full {
        doc.warn("Only the first messages are listed");
    }
    if is_list {
        doc.outline.push(json!({"messages": count}));
    }
    Ok(())
}

fn one(raw: &[u8], ordinal: usize, selected: Option<&str>, index: &mut usize, doc: &mut Document) -> Result {
    charge(doc, 1, 0)?;
    let message = MessageParser::default().parse(raw).ok_or("malformed")?;
    if !message.headers().iter().any(|h| !h.raw_name().trim().is_empty()) || !raw.contains(&b':') {
        return Err("malformed");
    }
    let subject = message.subject().unwrap_or_default();
    doc.outline
        .push(json!({"message":ordinal,"subject":subject.chars().take(160).collect::<String>()}));
    if !doc.info && selected.is_none() {
        let from = message
            .from()
            .and_then(|list| list.first())
            .and_then(|f| f.address())
            .unwrap_or_default();
        let to = message
            .to()
            .map(|list| {
                list.mailboxes()
                    .filter_map(|m| m.address())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let date = message.date().map(|date| date.to_rfc3339()).unwrap_or_default();
        let mut text = format!("From: {from}\nTo: {to}\nDate: {date}\nSubject: {subject}\n");
        if message.text_body().next().is_none() {
            // the HTML of a mail is held to as much as a text file's is before it is read
            let mut room = super::super::MAX_CHARS;
            for i in 0..message.html_body().len() {
                doc.check()?;
                if let Some(mut html) = message.body_html(i) {
                    if let Some((end, _)) = html.char_indices().nth(room) {
                        doc.warn("Text reached the extraction limit. The last record may be incomplete.");
                        html.to_mut().truncate(end);
                    }
                    room -= html.chars().count();
                    for block in crate::screen::html_text::html_text(&html).blocks {
                        text.push('\n');
                        text.push_str(&block.text);
                    }
                }
            }
        } else {
            for i in 0..message.text_body().len() {
                if let Some(t) = message.body_text(i) {
                    text.push('\n');
                    text.push_str(&t);
                }
            }
        }
        if !doc.text(json!({"message":ordinal}), &text) {
            return Ok(());
        }
    }
    for part in message
        .root()
        .parts()
        .filter(|p| p.is_attachment() || p.role() == PartRole::MediaBody)
    {
        charge(doc, 1, 0)?;
        *index += 1;
        let ext = if part.is_message() {
            "eml"
        } else {
            match part.content_type().and_then(|c| c.subtype()) {
                Some("plain") => "txt",
                Some("calendar") => "ics",
                Some("html") => "html",
                Some("pdf") => "pdf",
                _ => "bin",
            }
        };
        let name = part
            .attachment_name()
            .filter(|n| {
                !n.is_empty() && n.len() <= 1024 && !n.contains(['\\', '/']) && !n.chars().any(char::is_control)
            })
            .map(str::to_owned)
            .unwrap_or_else(|| format!("attachment-{index}.{ext}"));
        if member_entry(doc, selected, *index, &name, None) {
            if doc.range["message"].as_u64().is_some_and(|id| id != ordinal as u64) {
                return Err("invalidRange");
            }
            let data = part.decoded();
            charge(doc, 0, data.len())?;
            doc.member = Some((name, data.into_owned()));
            break;
        }
        if let Some(entry) = doc.outline.last_mut() {
            entry["message"] = json!(ordinal)
        }
    }
    Ok(())
}

pub(super) fn cards(ext: &str, bytes: &[u8], doc: &mut Document) -> Result {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "malformed")?
        .trim_start_matches('\u{feff}');
    if text.len() > 2_000_000 || text.split(['\n', '\r']).count() > 100_000 {
        return Err("limit");
    }
    if ext == "vcf" {
        if !text.trim_start().to_ascii_uppercase().starts_with("BEGIN:VCARD") {
            return Err("malformed");
        }
        let cards = vcard::parse(text);
        if cards.is_empty() {
            return Err("malformed");
        }
        charge(doc, cards.len(), 0)?;
        for (i, mut card) in cards.into_iter().enumerate() {
            card.retain(|key, _| !key.starts_with("photo"));
            let at = json!({"section":format!("s{}",i+1),"contact":i+1});
            doc.outline.push(at.clone());
            if !doc.text(at, &to_plain_string(&Value::Map(card))) {
                break;
            }
        }
    } else {
        if !text.trim_start().to_ascii_uppercase().starts_with("BEGIN:VCALENDAR") {
            return Err("malformed");
        }
        let parsed = ExecutionContext::with_current(|ec| {
            let tool = ec.factory().get_tool("ICalendar", &[]).ok()?;
            tool.call(ec, "parse", &[Value::string(text)]).ok()
        })
        .flatten();
        if let Some(Value::Map(calendar)) = parsed {
            if let Some(Value::List(events)) = calendar
                .get("events")
                .filter(|v| matches!(v,Value::List(l) if !l.is_empty()))
            {
                charge(doc, events.len(), 0)?;
                for (i, event) in events.iter().enumerate() {
                    let at = json!({"section":format!("s{}",i+1),"event":i+1});
                    doc.outline.push(at.clone());
                    if !doc.text(at, &to_plain_string(event)) {
                        break;
                    }
                }
                return Ok(());
            }
        }
        // Hosts without the DAV tools still have the shared content-line decoder.
        doc.warn("Calendar shown as event properties without recurrence expansion");
        let mut body = String::new();
        let mut index = 0;
        let mut event = false;
        for p in line::unfold(text).iter().filter_map(|l| line::parse_line(l)) {
            doc.check()?;
            if p.name == "BEGIN" && p.value.eq_ignore_ascii_case("VEVENT") {
                event = true;
                body.clear()
            }
            if !event {
                continue;
            }
            match p.name.as_str() {
                "END" if p.value.eq_ignore_ascii_case("VEVENT") => {
                    charge(doc, 1, 0)?;
                    index += 1;
                    let at = json!({"section":format!("s{index}"),"event":index});
                    doc.outline.push(at.clone());
                    if !doc.text(at, &body) {
                        break;
                    }
                    event = false;
                }
                "SUMMARY" | "DTSTART" | "DTEND" | "RRULE" | "DESCRIPTION" | "LOCATION" | "ORGANIZER" | "ATTENDEE" => {
                    body.push_str(&p.name);
                    if let Some(zone) = p.param("TZID") {
                        body.push_str(&format!(" ({zone})"))
                    }
                    body.push_str(": ");
                    body.push_str(&line::unescape(&p.value));
                    body.push('\n');
                }
                _ => {}
            }
        }
        if index == 0 {
            return Err("malformed");
        }
    }
    Ok(())
}
