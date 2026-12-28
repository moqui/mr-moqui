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

//! A document that someone else wrote is read in a process of its own ([`crate::apart`]): an Office file, an e-book, mail,
//! an archive, a workbook or a SQLite file. A member of a mail or an archive is a document of its own, and goes to
//! another process. A PDF, a picture, plain text, a calendar and a contact file are read by [`readers`] here: the first by
//! Chromium in its own sandbox, and a picture's pixels in a process of their own by `service::images`.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use moqui_helper::process::apart::{Frames, Over};
use serde_json::{json, Value as Json};

use super::{readers, Document, Result};
use crate::apart::{self, Failed, Reading};

/// The work's name.
pub(crate) const APART: &str = "document";

/// The refusals a reader gives, so one that comes from a process is one of them.
const CODES: [&str; 13] = [
    "busy",
    "canceled",
    "encrypted",
    "featureOff",
    "invalidRange",
    "invalidView",
    "limit",
    "malformed",
    "needsTranscript",
    "needsVision",
    "timeout",
    "unavailable",
    "unsupportedFormat",
];
const VIEWS: [&str; 4] = ["text", "rows", "image", "transcript"];

/// Whether a document of this kind goes to a process of its own.
fn goes(kind: &str) -> bool {
    matches!(
        kind,
        "docx" | "odt" | "pptx" | "odp" | "epub" | "rtf" | "eml" | "mbox" | "zip" | "tar" | "gz" | "tgz"
    ) || is_workbook(kind)
        || is_sqlite(kind)
}

fn is_workbook(kind: &str) -> bool {
    cfg!(feature = "xlsx") && matches!(kind, "xlsx" | "xlsm" | "xlsb" | "ods")
}

fn is_sqlite(kind: &str) -> bool {
    cfg!(feature = "sqlite") && matches!(kind, "sqlite" | "sqlite3" | "db")
}

/// Read the document into `doc`, apart when it is of a kind that goes and there is a process for it.
pub(super) fn parse(name: &str, mime: &str, bytes: &[u8], doc: &mut Document) -> Result<()> {
    let kind = readers::kind_of(name, mime, bytes)?.0;
    if !goes(&kind) || !apart::on() {
        return readers::parse(name, mime, bytes, doc);
    }
    // the places of the server's workbooks hold for one that is read apart too
    #[cfg(feature = "xlsx")]
    let _slot = is_workbook(&kind)
        .then(|| crate::service::spreadsheet::book_slot().map_err(|_| "busy"))
        .transpose()?;
    let scratch = is_sqlite(&kind)
        .then(|| crate::script::host::sqlite::scratch_for_document().map_err(|_| "unavailable"))
        .transpose()?;
    let dir = scratch.as_ref().map(|scratch| scratch.path().to_path_buf());
    let args = json!({
        "name": name, "mime": mime, "info": doc.info, "range": doc.range, "view": doc.view, "query": doc.query,
        "caseSensitive": doc.case_sensitive, "vision": doc.vision, "expanded": doc.expanded,
        "memberCount": doc.member_count, "firstRows": doc.first_rows, "dir": dir.as_ref().map(|dir| dir.to_string_lossy()),
    });
    let (mut answer, mut reading) = ask(APART, args, bytes, doc, dir)?;
    let texts = |list: &Json| -> Vec<String> {
        let list = list.as_array().into_iter().flatten();
        list.filter_map(|text| text.as_str().map(str::to_string)).collect()
    };
    let count = |value: &Json| value.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or_default();
    doc.format = kind;
    doc.warnings = texts(&answer["warnings"]);
    doc.views = VIEWS
        .into_iter()
        .filter(|view| texts(&answer["views"]).iter().any(|given| given == view))
        .collect();
    doc.chars = count(&answer["chars"]);
    doc.cut = answer["cut"] == true;
    doc.expanded = count(&answer["expanded"]);
    doc.member_count = count(&answer["memberCount"]);
    if let Json::Array(outline) = answer["outline"].take() {
        doc.outline = outline;
    }
    if let Json::Array(parts) = answer["parts"].take() {
        doc.parts = parts;
    }
    if let Some(member) = answer["member"].as_str() {
        doc.member = Some((member.to_string(), reading.bytes().map_err(|err| failed(err, doc))?));
    }
    Ok(())
}

/// Have a process of its own do `work` with `args` on a file, within what `doc` has left of its time, which it is told in
/// `millis`: its answer, or its refusal as one of [`CODES`], and what sends the bytes that follow.
pub(super) fn ask(
    work: &'static str,
    mut args: Json,
    bytes: &[u8],
    doc: &Document,
    dir: Option<PathBuf>,
) -> Result<(Json, Reading)> {
    let left = doc.deadline.map_or(Duration::from_secs(30), |end| {
        end.saturating_duration_since(Instant::now())
    });
    args["millis"] = json!(u64::try_from(left.as_millis()).unwrap_or(u64::MAX));
    // the reader has a moment past the deadline to say so itself
    let time = left.saturating_add(Duration::from_secs(1));
    let mut reading = apart::read(work, &args, bytes, time, dir).map_err(|err| failed(err, doc))?;
    match reading
        .answer_while(&|| doc.check().is_err())
        .map_err(|err| failed(err, doc))?
    {
        Ok(answer) => Ok((answer, reading)),
        Err(refused) => Err(CODES.into_iter().find(|code| *code == refused).unwrap_or("malformed")),
    }
}

/// The refusal of a file whose process gave no answer.
pub(super) fn failed(failed: Failed, doc: &Document) -> &'static str {
    match failed {
        Failed::NotStarted => "unavailable",
        Failed::Over(Over::Stopped) => doc.check().err().unwrap_or("canceled"),
        // its reader gives up at the time limit by itself: one that did not took the memory, or never looked
        Failed::Over(Over::TooMuch) => "limit",
        Failed::Over(Over::Ended) | Failed::Garbled => "malformed",
    }
}

/// The other side: read the document as [`parse`] asked, in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let text = |name: &str| args[name].as_str().unwrap_or_default().to_string();
    let count = |name: &str| {
        args[name]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_default()
    };
    let mut doc = Document {
        info: args["info"] == true,
        size_bytes: file.len(),
        deadline: Instant::now().checked_add(Duration::from_millis(args["millis"].as_u64().unwrap_or_default())),
        range: args["range"].clone(),
        view: text("view"),
        query: args["query"].as_str().map(str::to_string),
        case_sensitive: args["caseSensitive"] == true,
        vision: args["vision"] == true,
        first_rows: args["firstRows"].as_u64().and_then(|rows| usize::try_from(rows).ok()),
        expanded: count("expanded"),
        member_count: count("memberCount"),
        views: vec!["text"],
        scratch: args["dir"].as_str().map(PathBuf::from),
        ..Document::default()
    };
    if let Err(refused) = readers::parse(&text("name"), &text("mime"), file, &mut doc) {
        return apart::refuse(out, refused);
    }
    apart::answer(
        out,
        &json!({
            "outline": doc.outline, "parts": doc.parts, "warnings": doc.warnings, "views": doc.views,
            "chars": doc.chars, "cut": doc.cut, "expanded": doc.expanded, "memberCount": doc.member_count,
            "member": doc.member.as_ref().map(|(name, _)| name),
        }),
    )?;
    match doc.member {
        Some((_, member)) => out.send(&member),
        None => Ok(()),
    }
}
