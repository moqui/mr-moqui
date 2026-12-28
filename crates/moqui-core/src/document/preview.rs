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

//! `preview#Document` (DocumentServices.xml has the contract): what a person sees of a file without a program for it: what an
//! archive holds, a message, the subjects of a mailbox, the text of an Office document, the first rows of a table
//! (plans/File-Opening.md, step A2). The readers are those Assist has, in a process of their own.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use moqui_lib::error::Error as LibError;
use moqui_lib::json::from_json;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::convert::{bytes_of, localized, seconds};
use super::{away, readers, Document, Permit, Result};
use crate::context::ExecutionContext;
use crate::entity::EntityFacade;

type Map = BTreeMap<String, Value>;

/// The most characters of a cell that are shown.
const CELL: usize = 1_000;
/// The most subjects of a mailbox that are shown.
const SUBJECTS: usize = 200;

/// How much of a file is shown.
#[derive(Clone, Copy)]
struct Most {
    rows: usize,
    chars: usize,
}

#[derive(Debug, Default, PartialEq)]
struct Preview {
    kind: &'static str,
    text: Option<String>,
    rows: Vec<Vec<Value>>,
    /// The tables, and the one whose rows are shown.
    sheets: Vec<String>,
    sheet: Option<String>,
    truncated: bool,
}

pub(crate) fn register(
    map: &mut BTreeMap<&'static str, crate::extension::RustServiceFn>,
) -> std::result::Result<(), String> {
    crate::rust_service!(map, preview_document)
}

fn preview_document(parameters: &Map, _: &EntityFacade) -> std::result::Result<Map, LibError> {
    let text = |name: &str| {
        let value = parameters.get(name).filter(|value| !is_empty(value));
        value.map(to_plain_string).unwrap_or_default()
    };
    let count = |name: &str, usual: usize, most: usize| {
        let given = text(name).parse::<usize>().ok().filter(|count| *count > 0);
        given.unwrap_or(usual).min(most)
    };
    let most = Most {
        rows: count("maxRows", 100, 1_000),
        chars: count("maxChars", 50_000, 200_000),
    };
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("preview#Document needs an execution context"))?;
    let started = Instant::now();
    let previewed = Permit::take().and_then(|_slot| {
        let opened = factory.resource().open(&text("location")).unwrap_or_else(|err| {
            tracing::warn!("A file to preview could not be opened: {err}");
            None
        });
        let bytes = bytes_of(opened.map(|opened| opened.source))?;
        preview(&text("fileName"), &bytes, &text("table"), most)
    });
    // no name and no text of the file here
    tracing::debug!(
        outcome = previewed.as_ref().err().copied().unwrap_or("ok"),
        kind = previewed.as_ref().map_or("", |previewed| previewed.kind),
        elapsed_ms = started.elapsed().as_millis(),
        "document previewed"
    );
    let previewed = match previewed {
        Ok(previewed) => previewed,
        Err(code) => return Ok(Map::from([("reasonCode".to_string(), Value::string(code))])),
    };
    let mut out = Map::from([
        ("kind".to_string(), Value::string(previewed.kind)),
        ("truncated".to_string(), Value::Bool(previewed.truncated)),
    ]);
    if let Some(text) = previewed.text {
        out.insert("text".to_string(), Value::String(text));
        return Ok(out);
    }
    out.insert(
        "rows".to_string(),
        Value::List(previewed.rows.into_iter().map(Value::List).collect()),
    );
    if previewed.kind == "spreadsheet" {
        out.insert(
            "sheetNames".to_string(),
            Value::List(previewed.sheets.into_iter().map(Value::String).collect()),
        );
        out.insert(
            "sheetName".to_string(),
            previewed.sheet.map_or(Value::Null, Value::String),
        );
    }
    Ok(out)
}

fn preview(name: &str, bytes: &[u8], table: &str, most: Most) -> Result<Preview> {
    let kind = readers::kind_of(name, "", bytes)?.0;
    let mut doc = Document {
        deadline: Some(Instant::now() + seconds()),
        range: json!({}),
        view: "auto".to_string(),
        views: vec!["text"],
        ..Document::default()
    };
    match kind.as_str() {
        "zip" | "tar" | "gz" | "tgz" | "mbox" => doc.info = true,
        "eml" => {}
        "docx" | "odt" | "pptx" | "odp" | "epub" | "rtf" => {}
        "xlsx" | "xlsm" | "xlsb" | "ods" => doc.info = true,
        "sqlite" | "sqlite3" | "db" => {
            doc.first_rows = Some(most.rows);
            if !table.is_empty() {
                doc.range = json!({"table": table});
            }
        }
        _ => return Err("unsupportedFormat"),
    }
    away::parse(name, "", bytes, &mut doc)?;
    doc.check()?;
    // what the readers of these leave out, as notes or hidden text, is no more of the file to see
    match kind.as_str() {
        "docx" | "odt" | "pptx" | "odp" | "epub" | "rtf" => return Ok(document(&doc, most.chars)),
        "xlsx" | "xlsm" | "xlsb" | "ods" => return Ok(workbook(&doc)),
        _ => {}
    }
    let mut shown = match kind.as_str() {
        "eml" => message(&doc, most.chars),
        "mbox" => mailbox(&doc, most.chars),
        "zip" | "tar" | "gz" | "tgz" => archive(&doc, name, most.chars),
        _ => rows(&doc, most.chars),
    };
    shown.truncated |= doc.cut || !doc.warnings.is_empty();
    Ok(shown)
}

/// What is left of the characters that are shown.
struct Room {
    left: usize,
    is_cut: bool,
}

impl Room {
    fn take(&mut self, text: &str, most: usize) -> String {
        let most = most.min(self.left);
        let shown: String = text.chars().take(most).collect();
        self.is_cut |= shown.len() < text.len();
        self.left -= shown.chars().count();
        shown
    }
}

fn text_of(text: &str, most: usize) -> Preview {
    let mut room = Room {
        left: most,
        is_cut: false,
    };
    Preview {
        kind: "text",
        text: Some(room.take(text, most)),
        truncated: room.is_cut,
        ..Preview::default()
    }
}

fn names_of(outline: &[Json]) -> Vec<&str> {
    let members = outline.iter().filter(|entry| entry["member"].is_string());
    members.filter_map(|entry| entry["name"].as_str()).collect()
}

/// The text of an Office document, a presentation or a book, its paragraphs on lines of their own.
fn document(doc: &Document, most: usize) -> Preview {
    let lines: Vec<&str> = doc.parts.iter().filter_map(|part| part["text"].as_str()).collect();
    let mut shown = text_of(lines.join("\n").trim(), most);
    shown.truncated |= doc.cut;
    shown
}

/// The sheets of a workbook that opens. Its rows are read with their formats elsewhere (`readSheetPreview`).
fn workbook(doc: &Document) -> Preview {
    let sheets = doc.outline.iter().filter_map(|entry| entry["sheet"].as_str());
    Preview {
        kind: "spreadsheet",
        sheets: sheets.map(str::to_string).collect(),
        ..Preview::default()
    }
}

/// A message: who wrote what to whom, the names of its attachments, and its text.
fn message(doc: &Document, most: usize) -> Preview {
    let text = doc
        .parts
        .first()
        .and_then(|part| part["text"].as_str())
        .unwrap_or_default()
        .trim_end();
    let names = names_of(&doc.outline);
    if names.is_empty() {
        return text_of(text, most);
    }
    let mut room = Room {
        left: CELL,
        is_cut: false,
    };
    let mut names = room.take(&names.join(", "), CELL);
    if room.is_cut {
        names.push_str(" ...");
    }
    let attached = localized("Attachments: ${names}").replace("${names}", &names);
    // after the four lines the reader begins with, so that a long text does not push them out
    let end = text.match_indices('\n').nth(3).map_or(text.len(), |(at, _)| at + 1);
    let (head, body) = text.split_at(end);
    text_of(&format!("{head}{attached}\n{body}"), most)
}

/// A mailbox: how many messages it has, and the first subjects.
fn mailbox(doc: &Document, most: usize) -> Preview {
    let count = doc
        .outline
        .iter()
        .find_map(|entry| entry["messages"].as_u64())
        .unwrap_or_default();
    let mut text = localized("Messages: ${count}").replace("${count}", &count.to_string());
    text.push('\n');
    let mut listed = 0;
    let none = localized("(no subject)");
    for entry in doc
        .outline
        .iter()
        .filter(|entry| entry["subject"].is_string())
        .take(SUBJECTS)
    {
        let subject = entry["subject"].as_str().filter(|subject| !subject.trim().is_empty());
        text.push_str(&format!("\n{}. {}", entry["message"], subject.unwrap_or(&none)));
        listed += 1;
    }
    let mut shown = text_of(&text, most);
    shown.truncated |= listed < count;
    shown
}

/// What an archive holds: the name and the size of each file.
fn archive(doc: &Document, name: &str, most: usize) -> Preview {
    let mut room = Room {
        left: most,
        is_cut: false,
    };
    let mut rows = Vec::new();
    for entry in &doc.outline {
        if room.left == 0 {
            room.is_cut = true;
            break;
        }
        let mut within = entry["name"].as_str().unwrap_or_default();
        // a file that was compressed alone may not say its name: it is then that of the file without its end
        if doc.format == "gz" && within == super::formats::UNNAMED {
            let own = name.rsplit(['/', '\\']).next().unwrap_or_default();
            within = own.rsplit_once('.').map_or(within, |(stem, _)| stem);
        }
        rows.push(vec![Value::String(room.take(within, CELL)), from_json(&entry["size"])]);
    }
    Preview {
        kind: "archive",
        rows,
        truncated: room.is_cut,
        ..Preview::default()
    }
}

/// The first rows of a table under its columns, as a sheet's.
fn rows(doc: &Document, most: usize) -> Preview {
    let mut room = Room {
        left: most,
        is_cut: false,
    };
    let tables = doc.outline.iter().filter_map(|entry| entry["table"].as_str());
    let shown = doc.outline.iter().find(|entry| entry["columns"].is_array());
    let columns: Vec<&str> = shown
        .and_then(|table| table["columns"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .collect();
    let mut rows = Vec::new();
    if !columns.is_empty() {
        let head = columns.iter().map(|column| Value::String(room.take(column, CELL)));
        rows.push(head.collect());
    }
    for row in doc.parts.iter().filter_map(|part| part["rows"].get(0)) {
        if room.left == 0 {
            room.is_cut = true;
            break;
        }
        let cells = columns.iter().map(|column| {
            let cell = to_plain_string(&from_json(&row[*column]));
            Value::String(room.take(&cell, CELL))
        });
        rows.push(cells.collect());
    }
    Preview {
        kind: "spreadsheet",
        rows,
        sheets: tables.map(str::to_string).collect(),
        sheet: shown.and_then(|table| table["table"].as_str()).map(str::to_string),
        truncated: room.is_cut,
        ..Preview::default()
    }
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;
