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

//! A workbook that someone else wrote is read in a process of its own ([`crate::apart`]): each read of
//! [`spreadsheet`](super) that takes a file's bytes, and the engine's reader ([`model`]). The server holds the workbook's
//! place ([`super::book_slot`]) as its process reads.

use std::io;
use std::time::Duration;

use moqui_helper::process::apart::Frames;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{Sheet, SheetData, SheetPreview, SheetText, SlotUse, TextLimits};
use crate::apart::{self, values, Failed, Reading};

/// The work's name.
pub(crate) const APART: &str = "workbook";
/// The longest a workbook takes to read: an ETL run's may hold a million cells.
pub(crate) const TIME: Duration = Duration::from_secs(300);

/// Ask for one read of `file`: the head of its answer, and the reading its rows come by.
fn ask(read: &str, mut args: Json, file: &[u8]) -> Result<(Json, Reading), LibError> {
    args["read"] = json!(read);
    let mut reading = apart::read(APART, &args, file, TIME, None)?;
    let answer = reading.answer()?;
    Ok((answer, reading))
}

fn text(json: &Json) -> String {
    json.as_str().unwrap_or_default().to_string()
}

fn texts(json: &Json) -> Vec<String> {
    json.as_array().into_iter().flatten().map(text).collect()
}

fn count(json: &Json) -> usize {
    json.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or_default()
}

fn numbers(json: &Json) -> Vec<u32> {
    let list = json.as_array().into_iter().flatten();
    list.filter_map(|number| number.as_u64().and_then(|n| u32::try_from(n).ok()))
        .collect()
}

pub(super) fn read_sheet_bytes(file: &[u8], name: &str, index: usize) -> Result<SheetData, LibError> {
    let _slot = super::book_slot()?;
    let (head, mut reading) = ask("sheet", json!({"name": name, "index": index}), file)?;
    Ok(SheetData {
        sheet_names: texts(&head["names"]),
        sheet_name: text(&head["name"]),
        rows: values::rows(&reading.bytes()?)?,
        row_numbers: numbers(&head["numbers"]),
        first_column: u32::try_from(count(&head["firstColumn"])).unwrap_or(1),
    })
}

pub(super) fn read_table(
    file: &[u8],
    name: &str,
    index: usize,
    header_row: bool,
    max_rows: Option<usize>,
) -> Result<Sheet, LibError> {
    let _slot = super::book_slot()?;
    let args = json!({"name": name, "index": index, "headerRow": header_row, "maxRows": max_rows});
    let (head, mut reading) = ask("table", args, file)?;
    Ok(Sheet {
        names: texts(&head["names"]),
        headers: texts(&head["headers"]),
        rows: values::rows(&reading.bytes()?)?,
    })
}

pub(super) fn preview_rows(
    file: &[u8],
    name: &str,
    max_rows: usize,
    max_cols: usize,
) -> Result<SheetPreview, LibError> {
    let _slot = super::book_slot()?;
    let args = json!({"name": name, "maxRows": max_rows, "maxCols": max_cols});
    let (head, mut reading) = ask("preview", args, file)?;
    Ok(SheetPreview {
        sheet_names: texts(&head["names"]),
        sheet_name: text(&head["name"]),
        rows: values::rows(&reading.bytes()?)?,
        truncated: head["truncated"] == true,
    })
}

pub(super) fn sheet_text(file: &[u8], max_chars: usize) -> Result<String, LibError> {
    let _slot = super::book_slot_for(SlotUse::Background)?;
    let (_, mut reading) = ask("text", json!({ "maxChars": max_chars }), file)?;
    String::from_utf8(reading.bytes()?).map_err(|_| Failed::Garbled.into())
}

pub(super) fn sheet_text_rows(
    file: &[u8],
    name: &str,
    index: usize,
    limits: TextLimits,
) -> Result<Option<SheetText>, LibError> {
    let _slot = super::book_slot()?;
    let args = json!({"name": name, "index": index, "maxRows": limits.max_rows, "maxCols": limits.max_columns,
        "maxCellChars": limits.max_cell_chars, "maxChars": limits.max_chars});
    let (head, mut reading) = ask("textRows", args, file)?;
    if head.is_null() {
        return Ok(None);
    }
    let rows = values::rows(&reading.bytes()?)?;
    let cell = |value: Value| match value {
        Value::String(text) => text,
        _ => String::new(),
    };
    Ok(Some(SheetText {
        sheet_names: texts(&head["names"]),
        sheet_name: text(&head["name"]),
        rows: rows
            .into_iter()
            .map(|row| row.into_iter().map(cell).collect())
            .collect(),
        row_numbers: numbers(&head["numbers"]),
    }))
}

/// The engine's model of an xlsx, as [`ironcalc`] stores one.
pub(crate) fn model(file: &[u8], name: &str) -> Result<Vec<u8>, LibError> {
    let _slot = super::book_slot()?;
    let (_, mut reading) = ask("model", json!({ "name": name }), file)?;
    Ok(reading.bytes()?)
}

/// The other side: do the read in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    match answer_of(args, file) {
        Ok((head, body)) => {
            apart::answer(out, &head)?;
            out.send(&body)
        }
        Err(refused) => apart::refuse(out, refused.message()),
    }
}

fn answer_of(args: &Json, file: &[u8]) -> Result<(Json, Vec<u8>), LibError> {
    let (name, index) = (text(&args["name"]), count(&args["index"]));
    let (max_rows, max_cols) = (count(&args["maxRows"]), count(&args["maxCols"]));
    match args["read"].as_str().unwrap_or_default() {
        "sheet" => {
            let sheet = super::read_sheet_here(file, &name, index)?;
            let head = json!({"names": sheet.sheet_names, "name": sheet.sheet_name, "numbers": sheet.row_numbers,
                "firstColumn": sheet.first_column});
            Ok((head, values::bytes(&sheet.rows)?))
        }
        "table" => {
            let max_rows = args["maxRows"].is_u64().then_some(max_rows);
            let sheet = super::read_table_here(file, &name, index, args["headerRow"] == true, max_rows)?;
            Ok((
                json!({"names": sheet.names, "headers": sheet.headers}),
                values::bytes(&sheet.rows)?,
            ))
        }
        "preview" => {
            let sheet = super::preview_rows_here(file, &name, max_rows, max_cols)?;
            let head = json!({"names": sheet.sheet_names, "name": sheet.sheet_name, "truncated": sheet.truncated});
            Ok((head, values::bytes(&sheet.rows)?))
        }
        "text" => {
            let text = super::sheet_text_here(file, count(&args["maxChars"]))?;
            Ok((json!({}), text.into_bytes()))
        }
        "textRows" => {
            let limits = TextLimits {
                max_rows,
                max_columns: max_cols,
                max_cell_chars: count(&args["maxCellChars"]),
                max_chars: count(&args["maxChars"]),
            };
            let Some(sheet) = super::sheet_text_rows_here(file, &name, index, limits)? else {
                return Ok((Json::Null, Vec::new()));
            };
            let head = json!({"names": sheet.sheet_names, "name": sheet.sheet_name, "numbers": sheet.row_numbers});
            let rows: Vec<Vec<Value>> = sheet
                .rows
                .into_iter()
                .map(|row| row.into_iter().map(Value::String).collect())
                .collect();
            Ok((head, values::bytes(&rows)?))
        }
        "model" => {
            let model =
                crate::workbook::open_xlsx_here(file, &name).map_err(|err| LibError::new(err.message().to_string()))?;
            Ok((json!({}), model.to_bytes()))
        }
        _ => Err(LibError::new("This read of a workbook is not known")),
    }
}
