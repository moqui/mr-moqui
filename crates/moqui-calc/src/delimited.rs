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
//! A CSV or TSV file as a workbook of one sheet, for [`crate::book::workbook_model`], in the process that reads a file.
//! Every row and text of the file is in the sheet, and only what is plainly a number is one: a leading zero, a long id, a
//! date, a percent, a decimal comma and a text that looks like a formula stay the text they are. A file past what a sheet
//! holds is refused, never cut, since a copy saved from it would be without the rest and not say so.

use std::collections::HashMap;

use csv::StringRecord;
use moqui_core::context::Error;
use moqui_core::service::spreadsheet::MAX_SHEET_CELLS;
use moqui_core::workbook::ironcalc::base::Model;
use moqui_core::workbook::{CellStyle, WorkbookWriter};

/// What a sheet holds, in rows, columns and characters of a cell (Excel counts UTF-16 units).
const MAX_ROWS: usize = 1_048_576;
const MAX_COLUMNS: usize = 16_384;
const MAX_CELL_CHARS: usize = 32_767;
/// The most digits a number keeps exactly, as in Excel.
const MAX_DIGITS: usize = 15;
/// The most decimals a number format has, as in Excel.
const MAX_DECIMALS: usize = 30;
/// The most digits of a whole number shown as they are without a format of its own.
const PLAIN_DIGITS: usize = 11;
/// The delimiters looked for, the first the one of a tie, and how many records are looked at.
const DELIMITERS: [u8; 4] = *b",;\t|";
const SAMPLE_RECORDS: usize = 20;

/// Whether a file is read here: its name ends with `.csv`, `.tsv` or `.tab`, and its first bytes are not a zip's or an
/// OLE compound file's, which is a workbook under another name, or no file to read.
#[must_use]
pub fn is_delimited(name: &str, bytes: &[u8]) -> bool {
    extension(name).is_some_and(|extension| matches!(extension.as_str(), "csv" | "tsv" | "tab"))
        && !bytes.starts_with(b"PK\x03\x04")
        && !bytes.starts_with(b"PK\x05\x06")
        && !bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
}

fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
}

/// The workbook of a CSV or TSV file: one sheet, named for the file. The text is UTF-8 or UTF-16 by its mark, else UTF-8,
/// else Windows-1252. The delimiter is the one a first line `sep=;` names, a tab for a `.tsv` or `.tab`, else the one the
/// first records agree on ([`delimiter_of`]).
///
/// # Errors
///
/// A file that is no text, one with more rows, columns or cells than a sheet or a workbook here holds, or with a longer
/// text than a cell does.
pub fn model(bytes: &[u8], name: &str) -> Result<Model<'static>, Error> {
    let decoded = decode(bytes);
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    if text.contains('\0') {
        return Err(Error::new(
            "The file is not text, so it cannot be opened as a CSV or TSV file",
        ));
    }
    let (named, text) = named_delimiter(text);
    let delimiter = named.unwrap_or_else(|| match extension(name).as_deref() {
        Some("tsv" | "tab") => b'\t',
        _ => delimiter_of(text),
    });
    let kept_as_text = text_columns(text, delimiter)?;

    let mut writer = WorkbookWriter::new()?;
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let sheet = writer.add_sheet(&crate::service::sheet_name(stem))?;
    let plain = writer.style(&CellStyle::default());
    let mut records = Records::new(text, delimiter);
    while let Some((row, record)) = records.next()? {
        for (column, field) in record.iter().enumerate().filter(|(_, field)| !field.is_empty()) {
            // both are within a sheet: text_columns read them
            let at = |index: usize| i32::try_from(index).map_err(|_| Error::new("Too many rows for a sheet"));
            let (row, sheet_column) = (at(row)?, at(column + 1)?);
            let number = match shape(field) {
                Shape::Number { whole, decimals } if !kept_as_text[column] => {
                    field.parse().ok().map(|number: f64| (number, whole, decimals))
                }
                _ => None,
            };
            let Some((number, whole, decimals)) = number else {
                writer.text(sheet, row, sheet_column, field, plain)?;
                continue;
            };
            // shown with the digits it has: 1.50 as 1.50, and a long whole number not as 1.23E+11
            let style = if decimals > 0 {
                writer.style(&number_format(format!("0.{}", "0".repeat(decimals))))
            } else if whole > PLAIN_DIGITS {
                writer.style(&number_format("0".to_string()))
            } else {
                plain
            };
            writer.number(sheet, row, sheet_column, number, style)?;
        }
    }
    writer.fit_columns(sheet)?;
    writer.into_model()
}

fn number_format(format: String) -> CellStyle {
    CellStyle {
        number_format: Some(format),
        ..CellStyle::default()
    }
}

fn decode(bytes: &[u8]) -> String {
    let marked = match bytes {
        [0xFF, 0xFE, ..] => Some("utf-16le"),
        [0xFE, 0xFF, ..] => Some("utf-16be"),
        _ => None,
    };
    moqui_lib::pim::line::decode_charset(bytes, marked)
}

/// The delimiter a first line `sep=;` names, as Excel reads one, and the text after that line; else none, and the text.
fn named_delimiter(text: &str) -> (Option<u8>, &str) {
    let end = text.find(['\r', '\n']).unwrap_or(text.len());
    let (line, rest) = text.split_at(end);
    match line.as_bytes() {
        [b's' | b'S', b'e' | b'E', b'p' | b'P', b'=', delimiter]
            if (delimiter.is_ascii_punctuation() || *delimiter == b'\t') && *delimiter != b'"' =>
        {
            let after = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix(['\r', '\n']));
            (Some(*delimiter), after.unwrap_or(rest))
        }
        _ => (None, text),
    }
}

/// The delimiter by which the most of the first records have one number of fields, over one; a comma on a tie.
fn delimiter_of(text: &str) -> u8 {
    let agreed = |delimiter: u8| {
        let mut widths: HashMap<usize, usize> = HashMap::new();
        let mut records = Records::new(text, delimiter);
        for _ in 0..SAMPLE_RECORDS {
            let Ok(Some((_, record))) = records.next() else { break };
            if record.len() > 1 {
                *widths.entry(record.len()).or_default() += 1;
            }
        }
        widths.into_values().max().unwrap_or(0)
    };
    let mut best = (DELIMITERS[0], 0);
    for delimiter in DELIMITERS {
        let agreed = agreed(delimiter);
        if agreed > best.1 {
            best = (delimiter, agreed);
        }
    }
    best.0
}

/// The columns whose every cell stays a text, as one of them is an id a number would lose digits of ([`Shape::Digits`]): a
/// column of ids is then one kind of cell, sorted and compared alike. The file is held to its limits here, before
/// anything is made of it.
fn text_columns(text: &str, delimiter: u8) -> Result<Vec<bool>, Error> {
    let mut kept = Vec::new();
    let mut cells = 0_u64;
    let mut records = Records::new(text, delimiter);
    while let Some((row, record)) = records.next()? {
        for (column, field) in record.iter().enumerate().filter(|(_, field)| !field.is_empty()) {
            cells += 1;
            if row > MAX_ROWS {
                return Err(Error::new(
                    "The file has more than 1,048,576 rows, the most a sheet holds",
                ));
            }
            if column >= MAX_COLUMNS {
                return Err(Error::new(
                    "The file has more than 16,384 columns, the most a sheet holds",
                ));
            }
            if cells > MAX_SHEET_CELLS {
                return Err(Error::new(
                    "The file has more than 2,000,000 cells, the most that can be opened",
                ));
            }
            if field.len() > MAX_CELL_CHARS && field.encode_utf16().count() > MAX_CELL_CHARS {
                return Err(Error::new(format!(
                    "Row {row} has a cell of more than 32,767 characters, the most a cell holds"
                )));
            }
            if kept.len() <= column {
                kept.resize(column + 1, false);
            }
            kept[column] = kept[column] || matches!(shape(field), Shape::Digits);
        }
    }
    Ok(kept)
}

/// What the text of a cell is.
enum Shape {
    /// `-?(0|[1-9]\d*)(\.\d+)?` with at most [`MAX_DIGITS`] digits before the point: how many those are, and the decimals
    /// it is shown with. An amount written with more digits than a number keeps (0.30000000000000004) is the nearest one,
    /// as in Excel, and shown in the general format (0 decimals here): a text would be left out of every sum.
    Number {
        whole: usize,
        decimals: usize,
    },
    /// An id a number would not keep: a leading zero, or more digits before the point than it holds.
    Digits,
    Text,
}

fn shape(field: &str) -> Shape {
    let unsigned = field.strip_prefix('-').unwrap_or(field);
    let (whole, part) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || !digits(part) {
        return Shape::Text;
    }
    if (whole.len() > 1 && whole.starts_with('0')) || whole.len() > MAX_DIGITS {
        return Shape::Digits;
    }
    // a zero with a sign, which a number does not keep
    if unsigned.len() < field.len() && unsigned.bytes().all(|byte| matches!(byte, b'0' | b'.')) {
        return Shape::Text;
    }
    let decimals = if whole.len() == unsigned.len() { 0 } else { part.len() };
    // the digits from the first that is no zero
    let significant = if whole == "0" {
        part.trim_start_matches('0').len()
    } else {
        whole.len() + decimals
    };
    let kept = significant <= MAX_DIGITS && decimals <= MAX_DECIMALS;
    Shape::Number {
        whole: whole.len(),
        decimals: if kept { decimals } else { 0 },
    }
}

/// The records of a text, each with its row from 1. A blank line, which the reader passes over, has a row of its own, so
/// each record is in the row a spreadsheet gives it.
struct Records<'a> {
    text: &'a [u8],
    reader: csv::Reader<&'a [u8]>,
    record: StringRecord,
    row: usize,
    /// Where in the text the last record ended.
    end: usize,
}

impl<'a> Records<'a> {
    fn new(text: &'a str, delimiter: u8) -> Self {
        let text = text.as_bytes();
        Self {
            text,
            reader: csv::ReaderBuilder::new()
                .has_headers(false)
                .flexible(true)
                .delimiter(delimiter)
                .from_reader(text),
            record: StringRecord::new(),
            row: 0,
            end: 0,
        }
    }

    fn next(&mut self) -> Result<Option<(usize, &StringRecord)>, Error> {
        let blank = self.blank_lines();
        let read = self.reader.read_record(&mut self.record);
        if !read.map_err(|err| Error::new(format!("The file could not be read: {err}")))? {
            return Ok(None);
        }
        self.row += blank + 1;
        self.end = usize::try_from(self.reader.position().byte()).unwrap_or(usize::MAX);
        Ok(Some((self.row, &self.record)))
    }

    /// The blank lines after the last record.
    fn blank_lines(&self) -> usize {
        let mut rest = self.text.get(self.end..).unwrap_or_default();
        // the second half of the last record's own line end
        if self.end > 0 && self.text[self.end - 1] == b'\r' {
            rest = rest.strip_prefix(b"\n").unwrap_or(rest);
        }
        let mut count = 0;
        while let Some(after) = rest
            .strip_prefix(b"\r\n")
            .or_else(|| rest.strip_prefix(b"\n"))
            .or_else(|| rest.strip_prefix(b"\r"))
        {
            count += 1;
            rest = after;
        }
        count
    }
}

#[cfg(test)]
#[path = "delimited_tests.rs"]
mod tests;
