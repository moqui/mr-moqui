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

//! `org.moqui.resource.SpreadsheetServices`: read a spreadsheet (xlsx, xlsm, xlsb, or ods) into rows, and load those
//! rows into an entity. New with the moqui-poi port; the Java component wrote xlsx and read nothing.
//!
//! The file is `contentBytes` or the resource at `location`. The format is found from the content. Every read passes
//! [`check_book`] before calamine opens the file, in one of the server's [`BOOK_SLOTS`]: a zip is held to
//! [`MAX_EXPANDED_BYTES`] and its parts to [`MAX_STYLES`] and [`MAX_SHARED_STRINGS`], an ods to the cells and text calamine
//! would make of it ([`REQUEST_CELLS`] for a read a request waits on, [`MAX_SHEET_CELLS`] for one that asks for more),
//! and an xls is refused (`spreadsheet_guard.rs` says why). A cell keeps its
//! type: text, a number (a whole number is a `Long`), a boolean, or a date as a time stamp in the user's zone. An empty
//! or error cell is null, and a row of only empty cells is skipped.
//!
//! `calculate#Spreadsheet` is in `spreadsheet_calc.rs`, on the IronCalc engine.
//!
//! Files previews read through [`preview_rows`] (the first rows of one sheet) and [`sheet_text`] (the text of every
//! sheet, for search). Both stop reading an xlsx or xlsb sheet as soon as they have enough.

#[path = "spreadsheet_apart.rs"]
mod away;
pub(crate) use away::{model as model_apart, work_apart, APART};
#[path = "spreadsheet_calc.rs"]
mod calc;
#[path = "spreadsheet_formula.rs"]
mod formula;
#[path = "spreadsheet_guard.rs"]
mod guard;
pub use formula::{open_formula_to_excel, SheetFormula};
#[cfg(test)]
pub(crate) use guard::set_test_slot_wait;
pub use guard::{
    book_slot, book_slot_for, check_book, check_book_for_engine, is_slot_busy, BookSlot, SlotBusy, SlotUse,
    BACKGROUND_SLOTS, BOOK_SLOTS, MAX_BOOK_TEXT, MAX_DEFINED_NAMES, MAX_ENGINE_ELEMENTS, MAX_RELATIONSHIPS,
    MAX_SHARED_STRINGS, MAX_SHEETS, MAX_STYLES, USER_SLOTS,
};

use std::collections::BTreeMap;
use std::io::Cursor;

use super::util::{has_error, param_text};

use calamine::{Cell, Data, DataRef, Range, Reader, Sheets};
use indexmap::IndexMap;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::service::call::{sync_with, CallOptions};

/// Whole numbers up to this size read as a `Long`; Excel keeps every number as a double.
const WHOLE_LIMIT: f64 = 9_007_199_254_740_992.0;

/// The most cells, empty ones included, the used area of a sheet may span for a caller that keeps a whole sheet or book
/// (the ETL and grid readers, CalcGrid's open): calamine makes a dense grid from the first used cell to the last, so two
/// cells far apart would ask for billions, and an ods book is made whole. A cell is some 60 bytes there, with its
/// formula, so this is about 120 MB a read.
pub const MAX_SHEET_CELLS: u64 = 2_000_000;

/// The most cells a read made while a request waits may make ([`MAX_SHEET_CELLS`] for one that asks for more):
/// `read#Spreadsheet` and `load#SpreadsheetEntity`, the Files preview and `extractText`.
pub const REQUEST_CELLS: u64 = 500_000;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_spreadsheet)?;
    rust_service!(map, load_spreadsheet_entity)?;
    calc::register(map)
}

fn flag(parameters: &BTreeMap<String, Value>, name: &str, default: bool) -> bool {
    match parameters.get(name) {
        Some(Value::Bool(flag)) => *flag,
        Some(value) if !is_empty(value) => {
            let text = to_plain_string(value);
            text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("y")
        }
        _ => default,
    }
}

fn number(parameters: &BTreeMap<String, Value>, name: &str) -> Option<usize> {
    match parameters.get(name) {
        Some(Value::I32(number)) => usize::try_from(*number).ok(),
        Some(Value::I64(number)) => usize::try_from(*number).ok(),
        Some(value) if !is_empty(value) => to_plain_string(value).parse().ok(),
        _ => None,
    }
}

/// The rows of a sheet: the first row as the header when `headerRow` holds, then each row.
struct Sheet {
    names: Vec<String>,
    headers: Vec<String>,
    rows: Vec<Vec<Value>>,
}

/// One sheet read whole, for the ETL `SheetExtractor` and the grid's file source (plans/archive/Tools-Database.md §9.1,
/// §10.3): every row of the used area that has a value, each with its row number in the sheet (from 1), cells typed as
/// [`cell_value`] reads them. No header is taken out; the caller picks its header row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetData {
    pub sheet_names: Vec<String>,
    pub sheet_name: String,
    pub rows: Vec<Vec<Value>>,
    /// The sheet row number of each of `rows`.
    pub row_numbers: Vec<u32>,
    /// The sheet column number (from 1) of the first value of each of `rows`: the used area's first column.
    pub first_column: u32,
}

/// Read sheet `sheet_name` (by index `sheet_index` when empty) of a spreadsheet's bytes (xlsx, xlsm, xlsb or ods; an
/// xls is refused by [`check_book`]), refusing a used area over [`MAX_SHEET_CELLS`] cells.
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet, it has no such sheet, or the sheet is too large.
pub fn read_sheet_bytes(bytes: &[u8], sheet_name: &str, sheet_index: usize) -> Result<SheetData, LibError> {
    if crate::apart::on() {
        return away::read_sheet_bytes(bytes, sheet_name, sheet_index);
    }
    read_sheet_here(bytes, sheet_name, sheet_index)
}

fn read_sheet_here(bytes: &[u8], sheet_name: &str, sheet_index: usize) -> Result<SheetData, LibError> {
    let (mut book, _slot) = open_book(bytes, MAX_SHEET_CELLS)?;
    let names = book.sheet_names();
    let chosen = if sheet_name.is_empty() {
        names.get(sheet_index).cloned().ok_or_else(|| {
            LibError::new(format!(
                "The spreadsheet has no sheet {sheet_index}, it has {}",
                names.len()
            ))
        })?
    } else if names.iter().any(|name| name == sheet_name) {
        sheet_name.to_string()
    } else {
        return Err(LibError::new(format!(
            "The spreadsheet has no sheet named {sheet_name}, it has {}",
            names.join(", ")
        )));
    };
    book_sheet(&mut book, names, chosen, MAX_SHEET_CELLS)
}

/// The longest a workbook takes in a process of its own ([`crate::apart`]).
pub const APART_TIME: std::time::Duration = away::TIME;

/// Every sheet of a spreadsheet's bytes, in order, from one read of the file ([`BookSheets`]). It is read in this
/// process: a caller with a stranger's file does its work in one of its own ([`crate::apart::register`]).
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet.
pub fn read_book_bytes(bytes: &[u8]) -> Result<BookSheets, LibError> {
    read_book_checked(checked_book(bytes, MAX_SHEET_CELLS, false)?)
}

/// Bytes that passed [`check_book`] (or [`check_book_for_engine`]), with the slot they are read in: one check and one
/// slot for a caller that tries more than one reader (CalcGrid's open: the engine's, then calamine's).
pub struct CheckedBook<'a> {
    bytes: &'a [u8],
    slot: BookSlot,
    lost: Vec<&'static str>,
}

impl CheckedBook<'_> {
    /// The bytes that passed the check.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// What the book has that a workbook opened from it does not, by its parts' names, checked for the engine: its
    /// macros, pivot tables, comments, tables, links to other workbooks and form controls, in English. Never the whole
    /// of it: what else a reader leaves out (print settings, data validation, protection) has no part of its own.
    #[must_use]
    pub fn lost(&self) -> &[&'static str] {
        &self.lost
    }
}

/// A slot ([`book_slot`]), then [`check_book`] of `bytes` with an ods held to `cells`; with `engine`, the check of
/// [`check_book_for_engine`] too, for a book the IronCalc engine may read.
///
/// # Errors
///
/// When no slot frees or the check refuses the bytes.
pub fn checked_book(bytes: &[u8], cells: u64, engine: bool) -> Result<CheckedBook<'_>, LibError> {
    let slot = book_slot()?;
    let lost = if engine {
        check_book_for_engine(bytes, cells)?
    } else {
        check_book(bytes, cells)?;
        Vec::new()
    };
    Ok(CheckedBook { bytes, slot, lost })
}

/// Every sheet of a checked book, as [`read_book_bytes`] answers them, in the book's slot.
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet.
pub fn read_book_checked(checked: CheckedBook<'_>) -> Result<BookSheets, LibError> {
    let book = calamine::open_workbook_auto_from_rs(Cursor::new(checked.bytes.to_vec()))
        .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))?;
    let names = book.sheet_names();
    Ok(BookSheets {
        book,
        names,
        next: 0,
        _slot: checked.slot,
    })
}

/// The sheets of an open spreadsheet, each turned into rows when it is asked for, so one is used and dropped before the
/// next: each sheet's name and what [`read_sheet_bytes`] answers for it, a sheet that cannot be read or is too large as
/// its error. An xlsx or xlsb sheet is also parsed only then; calamine parses an ods book whole when it opens,
/// so for those only the rows are made a sheet at a time. A sheet's `sheet_names` is left empty: [`BookSheets::names`]
/// has them once. It holds one of the server's [`BOOK_SLOTS`] while it lives.
pub struct BookSheets {
    book: Sheets<Cursor<Vec<u8>>>,
    names: Vec<String>,
    next: usize,
    _slot: BookSlot,
}

impl BookSheets {
    /// The book's sheets, in order.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The formulas of sheet `name` in Excel's syntax, a pass of their own over the sheet
    /// (plans/archive/IronCalc-DB2.md CG5.3): an xls's that calamine decodes, an xlsb's, an ods's translated from
    /// OpenFormula ([`open_formula_to_excel`]); none for an xlsx, which the engine reads itself.
    ///
    /// # Errors
    ///
    /// Returns an error when the sheet's formulas cannot be read, or span more than the cell cap.
    pub fn formulas(&mut self, name: &str) -> Result<Vec<SheetFormula>, LibError> {
        formula::sheet_formulas(&mut self.book, name)
    }
}

impl Iterator for BookSheets {
    type Item = (String, Result<SheetData, LibError>);

    fn next(&mut self) -> Option<Self::Item> {
        let name = self.names.get(self.next)?.clone();
        self.next += 1;
        let read = book_sheet(&mut self.book, Vec::new(), name.clone(), MAX_SHEET_CELLS);
        Some((name, read))
    }
}

/// Sheet `chosen` of an open book whose sheets are `names`, its used area at most `cells`.
fn book_sheet(
    book: &mut Sheets<Cursor<Vec<u8>>>,
    names: Vec<String>,
    chosen: String,
    cells: u64,
) -> Result<SheetData, LibError> {
    let range = sheet_range(book, &chosen, cells)?;
    let zone = crate::l10n::time_zone();
    let (first_row, first_column) = range.start().unwrap_or((0, 0));
    let mut rows = Vec::new();
    let mut row_numbers = Vec::new();
    for (index, row) in range.rows().enumerate() {
        let values: Vec<Value> = row.iter().map(|cell| cell_value(cell, &zone)).collect();
        if values.iter().all(Value::is_null) {
            continue;
        }
        rows.push(values);
        row_numbers.push(
            first_row
                .saturating_add(u32::try_from(index).unwrap_or(u32::MAX))
                .saturating_add(1),
        );
    }
    Ok(SheetData {
        sheet_names: names,
        sheet_name: chosen,
        rows,
        row_numbers,
        first_column: first_column.saturating_add(1),
    })
}

/// A run of an inline ETL mapping in place of `load#SpreadsheetEntity`'s own loop: moqui-tools installs it
/// (plans/archive/Tools-Database.md §10.3), so the load maps its rows as an ETL run does; without it the loop below
/// runs.
pub type InlineLoad = fn(&BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, LibError>;

static INLINE_LOAD: std::sync::OnceLock<InlineLoad> = std::sync::OnceLock::new();

/// Have `load#SpreadsheetEntity` run through `load`. The first install wins.
pub fn install_inline_load(load: InlineLoad) {
    let _ = INLINE_LOAD.set(load);
}

/// The file a service was given: `contentBytes`, else the resource at `location`.
fn file_bytes(parameters: &BTreeMap<String, Value>) -> Result<Vec<u8>, LibError> {
    match parameters.get("contentBytes") {
        Some(Value::Bytes(bytes)) if !bytes.is_empty() => Ok(bytes.clone()),
        _ => {
            let location = param_text(parameters, "location");
            if location.is_empty() {
                return Err(LibError::new("A spreadsheet needs contentBytes or a location"));
            }
            let found = ExecutionContext::with_current(|ctx| ctx.factory().resource().get(&location))
                .ok_or_else(|| LibError::new("no execution context is entered"))?;
            match found {
                Ok(resource) if resource.exists() => resource.read_bytes().map_err(|err| LibError::new(err.message())),
                _ => Err(LibError::new(format!("Could not find spreadsheet at [{location}]"))),
            }
        }
    }
}

fn read_sheet(parameters: &BTreeMap<String, Value>) -> Result<Sheet, LibError> {
    let bytes = file_bytes(parameters)?;
    let read = if crate::apart::on() {
        away::read_table
    } else {
        read_table_here
    };
    read(
        &bytes,
        &param_text(parameters, "sheetName"),
        number(parameters, "sheetIndex").unwrap_or(0),
        flag(parameters, "headerRow", true),
        number(parameters, "maxRows"),
    )
}

/// The rows of a sheet in this process, the first as its headers with `header_row`, at most `max_rows` of the others.
fn read_table_here(
    bytes: &[u8],
    sheet_name: &str,
    index: usize,
    header_row: bool,
    max_rows: Option<usize>,
) -> Result<Sheet, LibError> {
    let (mut book, _slot) = open_book(bytes, REQUEST_CELLS)?;
    let names = book.sheet_names();
    let sheet_name = sheet_name.to_string();
    let chosen = if sheet_name.is_empty() {
        names
            .get(index)
            .cloned()
            .ok_or_else(|| LibError::new(format!("The spreadsheet has no sheet {index}, it has {}", names.len())))?
    } else if names.contains(&sheet_name) {
        sheet_name
    } else {
        return Err(LibError::new(format!(
            "The spreadsheet has no sheet named {sheet_name}, it has {}",
            names.join(", ")
        )));
    };
    let range = sheet_range(&mut book, &chosen, REQUEST_CELLS)?;
    let (headers, rows) = sheet_rows(&range, header_row, max_rows);
    Ok(Sheet { names, headers, rows })
}

/// The used area of sheet `name`, refused when it spans more than `cells` or its text passes
/// [`MAX_EXPANDED_BYTES`]. An xlsx or xlsb sheet is read cell by cell and refused as soon as it passes either; an ods
/// book calamine read whole when it opened, after [`check_book`] held it to `cells` and [`MAX_BOOK_TEXT`],
/// and its range is checked after. An xls never opens.
fn sheet_range(book: &mut Sheets<Cursor<Vec<u8>>>, name: &str, cells: u64) -> Result<Range<Data>, LibError> {
    let failed = |err: &dyn std::fmt::Display| LibError::new(format!("Could not read sheet {name}: {err}"));
    match book {
        Sheets::Xlsx(xlsx) => {
            let mut reader = match xlsx.worksheet_cells_reader(name) {
                Ok(reader) => reader,
                Err(calamine::XlsxError::NotAWorksheet(_)) => return Ok(Range::default()),
                Err(err) => return Err(failed(&err)),
            };
            bounded_range(name, cells, || reader.next_cell().map_err(|err| failed(&err)))
        }
        Sheets::Xlsb(xlsb) => {
            let mut reader = xlsb.worksheet_cells_reader(name).map_err(|err| failed(&err))?;
            bounded_range(name, cells, || reader.next_cell().map_err(|err| failed(&err)))
        }
        _ => {
            let range = book.worksheet_range(name).map_err(|err| failed(&err))?;
            match span_refusal(name, range.get_size(), cells) {
                Some(refusal) => Err(refusal),
                None => Ok(range),
            }
        }
    }
}

/// The refusal of a sheet whose used area of `(rows, columns)` spans more than `cells`, else none.
fn span_refusal(name: &str, (rows, columns): (usize, usize), cells: u64) -> Option<LibError> {
    let span = u64::try_from(rows)
        .unwrap_or(u64::MAX)
        .saturating_mul(u64::try_from(columns).unwrap_or(u64::MAX));
    (span > cells).then(|| {
        LibError::new(format!(
            "Sheet {name} spans more than {cells} cells: {rows} rows by {columns} columns"
        ))
    })
}

/// The non-empty cells `next` reads, as calamine's `worksheet_range` makes them, or an error once their area spans
/// more than `max_cells`.
fn bounded_range<'a>(
    name: &str,
    max_cells: u64,
    mut next: impl FnMut() -> Result<Option<Cell<DataRef<'a>>>, LibError>,
) -> Result<Range<Data>, LibError> {
    let mut cells = Vec::new();
    let (mut first, mut last) = ((u32::MAX, u32::MAX), (0_u32, 0_u32));
    // a shared string is kept once in the file and copied into each cell that names it
    let mut text: u64 = 0;
    while let Some(cell) = next()? {
        if matches!(cell.get_value(), DataRef::Empty) {
            continue;
        }
        text = text.saturating_add(data_ref_text(cell.get_value()));
        if text > expanded_limit() {
            return Err(LibError::new(format!(
                "Sheet {name} holds more than {} MiB of text",
                expanded_limit() / (1024 * 1024)
            )));
        }
        let (row, column) = cell.get_position();
        first = (first.0.min(row), first.1.min(column));
        last = (last.0.max(row), last.1.max(column));
        let span = (u64::from(last.0 - first.0) + 1) * (u64::from(last.1 - first.1) + 1);
        if span > max_cells {
            return Err(LibError::new(format!(
                "Sheet {name} spans more than {max_cells} cells, from row {} column {} to row {} column {}",
                first.0 + 1,
                first.1 + 1,
                last.0 + 1,
                last.1 + 1
            )));
        }
        cells.push(Cell::new((row, column), Data::from(cell.get_value().clone())));
    }
    // calamine's own limit (MAX_CELLS) is well above ours, which the loop has already held to
    Range::from_sparse(cells).map_err(|err| LibError::new(format!("Sheet {name}: {err}")))
}

/// The bytes of a cell's text, for the text a read may copy.
fn data_ref_text(value: &DataRef<'_>) -> u64 {
    match value {
        DataRef::String(text) | DataRef::DateTimeIso(text) | DataRef::DurationIso(text) => text.len() as u64,
        DataRef::SharedString(text) => text.len() as u64,
        _ => 0,
    }
}

fn sheet_rows(range: &Range<Data>, header_row: bool, max_rows: Option<usize>) -> (Vec<String>, Vec<Vec<Value>>) {
    let zone = crate::l10n::time_zone();
    let mut rows = range.rows();
    let headers = if header_row {
        rows.next()
            .map(|row| {
                row.iter()
                    .map(|cell| cell_value(cell, &zone))
                    .map(|value| to_plain_string(&value).trim().to_string())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut out = Vec::new();
    for row in rows {
        if max_rows.is_some_and(|max| out.len() >= max) {
            break;
        }
        let values: Vec<Value> = row.iter().map(|cell| cell_value(cell, &zone)).collect();
        if values.iter().all(Value::is_null) {
            continue;
        }
        out.push(values);
    }
    (headers, out)
}

fn cell_value(cell: &Data, zone: &jiff::tz::TimeZone) -> Value {
    match cell {
        Data::Empty | Data::Error(_) => Value::Null,
        Data::String(text) => Value::string(text),
        Data::Bool(flag) => Value::Bool(*flag),
        Data::Int(number) => Value::I64(*number),
        #[allow(clippy::cast_possible_truncation)]
        Data::Float(number) => {
            if number.fract() == 0.0 && number.abs() < WHOLE_LIMIT {
                Value::I64(*number as i64)
            } else {
                Value::F64(*number)
            }
        }
        Data::DateTime(stamp) => {
            if stamp.is_duration() {
                Value::F64(stamp.as_f64())
            } else {
                excel_timestamp(stamp, zone).unwrap_or(Value::F64(stamp.as_f64()))
            }
        }
        Data::DateTimeIso(text) | Data::DurationIso(text) => Value::string(text),
    }
}

/// An Excel date as a time stamp of that wall time in `zone`: its date and time as the text reader reads them
/// ([`excel_civil`]), in the workbook's date system.
fn excel_timestamp(stamp: &calamine::ExcelDateTime, zone: &jiff::tz::TimeZone) -> Option<Value> {
    let stamp = excel_civil(stamp)?.to_zoned_datetime(zone.clone()).ok()?.timestamp();
    Some(Value::Timestamp(stamp))
}

/// An Excel date's wall time, in the workbook's date system (days from 1900, or from 1904 as a Mac workbook may
/// count them) with Excel's 1900 leap day. A time alone (a serial under one day) is on 1899-12-30, the serial's zero.
#[allow(clippy::cast_possible_truncation)]
fn excel_civil(stamp: &calamine::ExcelDateTime) -> Option<jiff::civil::DateTime> {
    if (0.0..1.0).contains(&stamp.as_f64()) {
        let millis = (stamp.as_f64() * 86_400_000.0).round() as i64;
        let zero = jiff::civil::date(1899, 12, 30).at(0, 0, 0, 0);
        return zero.checked_add(jiff::Span::new().milliseconds(millis)).ok();
    }
    let (year, month, day, hour, minute, second, milli) = stamp.to_ymd_hms_milli();
    jiff::civil::DateTime::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        i32::from(milli) * 1_000_000,
    )
    .ok()
}

/// Visit the non-empty cells of sheet `name` in row order until `visit` returns false. An xlsx or xlsb sheet is read
/// cell by cell, so a visit that stops early reads no more of it; an ods sheet was read whole when the book opened.
pub(crate) fn visit_cells(
    book: &mut Sheets<Cursor<Vec<u8>>>,
    name: &str,
    mut visit: impl FnMut(u32, u32, Data) -> bool,
) -> Result<(), LibError> {
    let failed = |err: &dyn std::fmt::Display| LibError::new(format!("Could not read sheet {name}: {err}"));
    match book {
        Sheets::Xlsx(xlsx) => {
            let mut reader = match xlsx.worksheet_cells_reader(name) {
                Ok(reader) => reader,
                Err(calamine::XlsxError::NotAWorksheet(_)) => return Ok(()),
                Err(err) => return Err(failed(&err)),
            };
            while let Some(cell) = reader.next_cell().map_err(|err| failed(&err))? {
                if matches!(cell.get_value(), DataRef::Empty) {
                    continue;
                }
                let (row, column) = cell.get_position();
                if !visit(row, column, Data::from(cell.get_value().clone())) {
                    break;
                }
            }
        }
        Sheets::Xlsb(xlsb) => {
            let mut reader = xlsb.worksheet_cells_reader(name).map_err(|err| failed(&err))?;
            while let Some(cell) = reader.next_cell().map_err(|err| failed(&err))? {
                if matches!(cell.get_value(), DataRef::Empty) {
                    continue;
                }
                let (row, column) = cell.get_position();
                if !visit(row, column, Data::from(cell.get_value().clone())) {
                    break;
                }
            }
        }
        _ => {
            let range = book.worksheet_range(name).map_err(|err| failed(&err))?;
            let (top, left) = range.start().unwrap_or((0, 0));
            for (row, column, data) in range.used_cells() {
                let (row, column) = (
                    top + u32::try_from(row).unwrap_or(u32::MAX - top),
                    left + u32::try_from(column).unwrap_or(u32::MAX - left),
                );
                if !visit(row, column, data.clone()) {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// The most characters a preview shows of a cell, the rest cut: a shared string may be named by every cell of a sheet.
const PREVIEW_CELL_CHARS: usize = 1000;

/// A cell as a preview shows it: [`cell_value`], with a date as its text in `zone` (the time left off at midnight), and
/// text cut at [`PREVIEW_CELL_CHARS`].
fn preview_cell(cell: &Data, zone: &jiff::tz::TimeZone) -> Value {
    match cell_value(cell, zone) {
        Value::String(text) if text.chars().count() > PREVIEW_CELL_CHARS => {
            Value::string(text.chars().take(PREVIEW_CELL_CHARS).collect::<String>())
        }
        Value::Timestamp(stamp) => {
            let zoned = stamp.to_zoned_datetime(zone.clone());
            let format = if zoned.hour() == 0 && zoned.minute() == 0 && zoned.second() == 0 {
                "%Y-%m-%d"
            } else {
                "%Y-%m-%d %H:%M"
            };
            Value::string(zoned.strftime(format).to_string())
        }
        other => other,
    }
}

/// The most a zipped workbook (xlsx, xlsb, ods) may expand to, all its parts together, before a reader builds it in
/// memory: deflate expands about a thousand times, so a file within the upload limits could otherwise ask for tens of
/// gigabytes (SEC-TLS-114). The readers build each part's XML as a tree, several times its size, so the limit is 64 MiB
/// of parts: a sheet of hundreds of thousands of cells.
pub const MAX_EXPANDED_BYTES: u64 = 64 * 1024 * 1024;
/// The most parts a zipped workbook may have (ASVS 5.2.3): a sheet, a drawing, a picture and a relationship file each
/// are one.
const MAX_PARTS: usize = 10_000;

/// Refuse a zipped workbook with more than [`MAX_PARTS`] parts, or whose parts expand past `limit` bytes together, by
/// inflating each (the sizes a zip declares may be false), before a reader parses it. Whatever the zip reader opens is
/// checked, and one with bytes in front of it (which the readers open too) is refused; a file it does not open passes,
/// for its reader to judge.
///
/// # Errors
///
/// When there are too many parts, they expand past `limit`, the zip has bytes in front of it, or a part does not read.
pub fn check_expanded_size(bytes: &[u8], limit: u64) -> Result<(), LibError> {
    use std::io::Read as _;
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(());
    };
    if archive.offset() > 0 || !bytes.starts_with(b"PK") {
        return Err(LibError::new(
            "Could not read spreadsheet: the zip has bytes in front of it",
        ));
    }
    if archive.len() > MAX_PARTS {
        return Err(LibError::new(format!(
            "The spreadsheet has {} parts, more than the {MAX_PARTS} one may have",
            archive.len()
        )));
    }
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))?;
        let room = limit.saturating_sub(total);
        let read = std::io::copy(&mut entry.take(room.saturating_add(1)), &mut std::io::sink())
            .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))?;
        total = total.saturating_add(read);
        if total > limit {
            return Err(LibError::new(format!(
                "The spreadsheet expands to more than {} MiB",
                limit / (1024 * 1024)
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// A test's smaller [`MAX_EXPANDED_BYTES`], so a bomb that passes it is small.
    static EXPANDED_LIMIT: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_EXPANDED_BYTES) };
}

/// [`MAX_EXPANDED_BYTES`], or a test's smaller one.
fn expanded_limit() -> u64 {
    #[cfg(test)]
    {
        EXPANDED_LIMIT.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_EXPANDED_BYTES
    }
}

/// An open book and the slot it is read in.
pub(crate) type OpenBook = (Sheets<Cursor<Vec<u8>>>, BookSlot);

/// The book of `bytes` after [`check_book`] held it to `cells`, read in one of the server's [`BOOK_SLOTS`] (the slot
/// with it); none when calamine does not read it as a spreadsheet.
fn open_checked(bytes: &[u8], cells: u64) -> Result<Option<OpenBook>, LibError> {
    Ok(open_guarded(bytes, cells, SlotUse::Request)?.ok())
}

pub(crate) fn open_book(bytes: &[u8], cells: u64) -> Result<OpenBook, LibError> {
    open_book_for(bytes, cells, SlotUse::Request)
}

fn open_book_for(bytes: &[u8], cells: u64, kind: SlotUse) -> Result<OpenBook, LibError> {
    open_guarded(bytes, cells, kind)?.map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))
}

/// The book, or calamine's refusal of it, after [`check_book`], in a slot.
fn open_guarded(bytes: &[u8], cells: u64, kind: SlotUse) -> Result<Result<OpenBook, calamine::Error>, LibError> {
    let slot = book_slot_for(kind)?;
    check_book(bytes, cells)?;
    Ok(calamine::open_workbook_auto_from_rs(Cursor::new(bytes.to_vec())).map(|book| (book, slot)))
}

/// Files and document reads must select from the same visible sheets. Reject ambiguous
/// names before filtering because the workbook engine resolves a sheet by name.
pub(crate) fn visible_sheet_names(book: &Sheets<Cursor<Vec<u8>>>) -> Result<Vec<String>, LibError> {
    let mut names = std::collections::HashSet::new();
    let mut visible = Vec::new();
    for sheet in book.sheets_metadata() {
        if !names.insert(sheet.name.to_lowercase()) {
            return Err(LibError::new("The workbook has duplicate sheet names"));
        }
        if sheet.visible == calamine::SheetVisible::Visible {
            visible.push(sheet.name.clone());
        }
    }
    Ok(visible)
}

/// The first rows of one visible sheet, for a preview.
#[derive(Debug, Default, PartialEq)]
pub struct SheetPreview {
    pub sheet_names: Vec<String>,
    pub sheet_name: String,
    /// From the first used row and column; an empty cell is null.
    pub rows: Vec<Vec<Value>>,
    /// Whether the sheet has rows or columns past those in `rows`.
    pub truncated: bool,
}

/// The first `max_rows` rows and `max_cols` columns of sheet `sheet_name` (the first sheet when empty), from the first
/// used row and column.
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet calamine reads, or it has no sheet of that name.
pub fn preview_rows(
    bytes: &[u8],
    sheet_name: &str,
    max_rows: usize,
    max_cols: usize,
) -> Result<SheetPreview, LibError> {
    if crate::apart::on() {
        return away::preview_rows(bytes, sheet_name, max_rows, max_cols);
    }
    preview_rows_here(bytes, sheet_name, max_rows, max_cols)
}

fn preview_rows_here(
    bytes: &[u8],
    sheet_name: &str,
    max_rows: usize,
    max_cols: usize,
) -> Result<SheetPreview, LibError> {
    let (mut book, _slot) = open_book(bytes, REQUEST_CELLS)?;
    let names = visible_sheet_names(&book)?;
    let chosen = if sheet_name.is_empty() {
        match names.first() {
            Some(first) => first.clone(),
            None => return Ok(SheetPreview::default()),
        }
    } else if names.iter().any(|name| name == sheet_name) {
        sheet_name.to_string()
    } else {
        return Err(LibError::new(format!(
            "The spreadsheet has no sheet named {sheet_name}, it has {}",
            names.join(", ")
        )));
    };
    let zone = crate::l10n::time_zone();
    let max_rows = u32::try_from(max_rows.max(1)).unwrap_or(u32::MAX);
    let max_cols = u32::try_from(max_cols.max(1)).unwrap_or(u32::MAX);
    // A very wide sheet: no more cells are kept than a square preview of the widest columns would hold.
    let cap = usize::try_from(u64::from(max_rows) * u64::from(max_cols) * 4).unwrap_or(usize::MAX);
    let mut cells = Vec::new();
    let mut first_row = None;
    let mut truncated = false;
    visit_cells(&mut book, &chosen, |row, column, data| {
        let first = *first_row.get_or_insert(row);
        if row - first >= max_rows {
            truncated = true;
            return false;
        }
        if cells.len() < cap {
            cells.push((row - first, column, preview_cell(&data, &zone)));
        } else {
            truncated = true;
        }
        true
    })?;
    let left = cells.iter().map(|(_, column, _)| *column).min().unwrap_or(0);
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for (row, column, value) in cells {
        let column = column - left;
        if column >= max_cols {
            truncated = true;
            continue;
        }
        let (row, column) = (row as usize, column as usize);
        if rows.len() <= row {
            rows.resize_with(row + 1, Vec::new);
        }
        let cells = &mut rows[row];
        if cells.len() <= column {
            cells.resize(column + 1, Value::Null);
        }
        cells[column] = value;
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for row in &mut rows {
        row.resize(width, Value::Null);
    }
    Ok(SheetPreview {
        sheet_names: names,
        sheet_name: chosen,
        rows,
        truncated,
    })
}

/// The text of every visible sheet, for search: each sheet's name on a line, then its rows, the cells of a row separated by a
/// tab. At most `max_chars` characters; reading stops there.
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet calamine reads. A sheet that cannot be read is logged and
/// left out.
pub(crate) fn sheet_text(bytes: &[u8], max_chars: usize) -> Result<String, LibError> {
    if crate::apart::on() {
        return away::sheet_text(bytes, max_chars);
    }
    sheet_text_here(bytes, max_chars)
}

fn sheet_text_here(bytes: &[u8], max_chars: usize) -> Result<String, LibError> {
    // only the Drive's background extraction reads a book's text (extract#DriveFileText): one slot at most
    let (mut book, _slot) = open_book_for(bytes, REQUEST_CELLS, SlotUse::Background)?;
    let zone = crate::l10n::time_zone();
    let mut text = String::new();
    let mut chars = 0;
    for name in visible_sheet_names(&book)? {
        if chars >= max_chars {
            break;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&name);
        chars += name.chars().count() + 1;
        let mut last_row = None;
        let visited = visit_cells(&mut book, &name, |row, _column, data| {
            text.push(if last_row == Some(row) { '\t' } else { '\n' });
            last_row = Some(row);
            let cell = to_plain_string(&preview_cell(&data, &zone));
            chars += cell.chars().count() + 1;
            text.push_str(&cell);
            chars < max_chars
        });
        if let Err(err) = visited {
            tracing::warn!("{}", err.message());
        }
    }
    if chars > max_chars {
        if let Some((cut, _)) = text.char_indices().nth(max_chars) {
            text.truncate(cut);
        }
    }
    Ok(text)
}

/// The limits of [`sheet_text_rows`]: a sheet past any of them is refused, never cut short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextLimits {
    /// The most rows with a value, a header row among them.
    pub max_rows: usize,
    /// The most columns, from the first used one to the last.
    pub max_columns: usize,
    /// The most characters of one cell's text.
    pub max_cell_chars: usize,
    /// The most characters of all the cells' text together.
    pub max_chars: usize,
}

/// One sheet's rows as text ([`sheet_text_rows`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetText {
    pub sheet_names: Vec<String>,
    pub sheet_name: String,
    /// The rows with a value, from the first used column, each as wide as the widest; an empty cell is `""`.
    pub rows: Vec<Vec<String>>,
    /// The sheet row number of each of `rows`, from 1.
    pub row_numbers: Vec<u32>,
}

/// Sheet `sheet_name` (by index `sheet_index` when empty) of a spreadsheet's bytes as rows of text, as a delimited
/// file would give them, for an import that reads a workbook as it reads a CSV. A cell's text is its cached value: a
/// formula is never evaluated, and its value is the one the writer saved. A whole number has no decimals (a code
/// typed as a number has already lost its leading zeros), a date is ISO (`2024-03-01`, `2024-03-01T12:30:00`, a time
/// alone `08:30:00`, with no time zone), a boolean `true` or `false`, and an error cell its code (`#DIV/0!`). Rows
/// with no value are left out. The file passes [`check_book`] first (an xls is refused, an ods held to what calamine
/// would make of it when it opens, at most twice the cells `limits` allow, from 100,000 to [`MAX_SHEET_CELLS`]); an
/// xlsx or xlsb sheet is then read cell by cell, so a sheet past `limits`, or whose rows by its width would pass that
/// many cells, is refused before more of it is read. An ods sheet is held to the same limits after calamine has read
/// the book.
///
/// `Ok(None)` when the bytes are not a spreadsheet this build reads.
///
/// # Errors
///
/// When [`check_book`] refuses the file, the book has no such sheet, a sheet does not read, or it passes `limits`.
pub fn sheet_text_rows(
    bytes: &[u8],
    sheet_name: &str,
    sheet_index: usize,
    limits: TextLimits,
) -> Result<Option<SheetText>, LibError> {
    if crate::apart::on() {
        return away::sheet_text_rows(bytes, sheet_name, sheet_index, limits);
    }
    sheet_text_rows_here(bytes, sheet_name, sheet_index, limits)
}

fn sheet_text_rows_here(
    bytes: &[u8],
    sheet_name: &str,
    sheet_index: usize,
    limits: TextLimits,
) -> Result<Option<SheetText>, LibError> {
    let cap = (limits.max_rows as u64)
        .saturating_mul(limits.max_columns as u64)
        .saturating_mul(2)
        .clamp(100_000, MAX_SHEET_CELLS);
    let Some((mut book, _slot)) = open_checked(bytes, cap)? else {
        return Ok(None);
    };
    let names = book.sheet_names();
    let chosen = if sheet_name.is_empty() {
        names.get(sheet_index).cloned().ok_or_else(|| {
            LibError::new(format!(
                "The spreadsheet has no sheet {}, it has {}",
                sheet_index + 1,
                names.len()
            ))
        })?
    } else if names.iter().any(|name| name == sheet_name) {
        sheet_name.to_string()
    } else {
        return Err(LibError::new(format!(
            "The spreadsheet has no sheet named {sheet_name}, it has {}",
            names.join(", ")
        )));
    };
    let mut cells: Vec<(u32, u32, String)> = Vec::new();
    let (mut left, mut right) = (u32::MAX, 0_u32);
    let (mut last_row, mut rows) = (None, 0_usize);
    let mut chars = 0_usize;
    let mut refused = None;
    visit_cells(&mut book, &chosen, |row, column, data| {
        let text = cell_text(&data);
        if text.is_empty() {
            return true;
        }
        let new_row = last_row != Some(row);
        let width = u64::from(right.max(column) - left.min(column)) + 1;
        let problem = if new_row && rows >= limits.max_rows {
            Some(format!("Sheet {chosen} has more than {} rows", limits.max_rows))
        } else if usize::try_from(width).unwrap_or(usize::MAX) > limits.max_columns {
            Some(format!("Sheet {chosen} has more than {} columns", limits.max_columns))
        } else if (rows as u64 + u64::from(new_row)).saturating_mul(width) > cap {
            Some(format!(
                "Sheet {chosen} spans more than {cap} cells, its rows with a value by its columns"
            ))
        } else {
            let length = text.chars().count();
            chars = chars.saturating_add(length);
            if length > limits.max_cell_chars {
                Some(format!(
                    "Cell {} of sheet {chosen} is longer than {} characters",
                    cell_name(row, column),
                    limits.max_cell_chars
                ))
            } else if chars > limits.max_chars {
                Some(format!(
                    "The text of sheet {chosen} is longer than {} characters",
                    limits.max_chars
                ))
            } else {
                None
            }
        };
        if let Some(problem) = problem {
            refused = Some(LibError::new(problem));
            return false;
        }
        if last_row != Some(row) {
            (last_row, rows) = (Some(row), rows + 1);
        }
        (left, right) = (left.min(column), right.max(column));
        cells.push((row, column, text));
        true
    })?;
    if let Some(refused) = refused {
        return Err(refused);
    }
    let (rows, row_numbers) = text_grid(cells, left, right);
    Ok(Some(SheetText {
        sheet_names: names,
        sheet_name: chosen,
        rows,
        row_numbers,
    }))
}

/// The rows of `cells` (row, column, text), in row order, each from column `left` to `right` with `""` where a row has
/// no value, and the sheet row number of each, from 1.
fn text_grid(cells: Vec<(u32, u32, String)>, left: u32, right: u32) -> (Vec<Vec<String>>, Vec<u32>) {
    let width = if cells.is_empty() {
        0
    } else {
        (right - left) as usize + 1
    };
    let mut rows: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (row, column, text) in cells {
        let cells = rows.entry(row).or_insert_with(|| vec![String::new(); width]);
        cells[(column - left) as usize] = text;
    }
    let numbers = rows.keys().map(|row| row.saturating_add(1)).collect();
    (rows.into_values().collect(), numbers)
}

/// A cell's name as Excel writes it, from 0-based `row` and `column`: `B7`.
fn cell_name(row: u32, column: u32) -> String {
    let mut letters = Vec::new();
    let mut left = column + 1;
    while left > 0 {
        let digit = (left - 1) % 26;
        letters.push(char::from(b'A' + u8::try_from(digit).unwrap_or(0)));
        left = (left - 1) / 26;
    }
    letters.iter().rev().collect::<String>() + &(u64::from(row) + 1).to_string()
}

/// A cell as the text [`sheet_text_rows`] gives it.
pub(crate) fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(text) | Data::DateTimeIso(text) | Data::DurationIso(text) => text.clone(),
        Data::Bool(flag) => flag.to_string(),
        Data::Int(number) => number.to_string(),
        #[allow(clippy::cast_possible_truncation)]
        Data::Float(number) => {
            if number.fract() == 0.0 && number.abs() < WHOLE_LIMIT {
                (*number as i64).to_string()
            } else {
                number.to_string()
            }
        }
        Data::Error(error) => error.to_string(),
        Data::DateTime(stamp) => excel_date_text(stamp),
    }
}

/// An Excel date, time or duration as ISO text: a date alone at midnight, a time alone for a serial under one day, and a
/// duration as hours, minutes and seconds (`36:00:00`). Seconds keep their milliseconds when there are any.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn excel_date_text(stamp: &calamine::ExcelDateTime) -> String {
    let fraction = |milli: u16| {
        if milli == 0 {
            String::new()
        } else {
            format!(".{milli:03}")
        }
    };
    if stamp.is_duration() {
        let millis = (stamp.as_f64().abs() * 86_400_000.0).round() as u64;
        let sign = if stamp.as_f64() < 0.0 { "-" } else { "" };
        let (seconds, milli) = (millis / 1000, (millis % 1000) as u16);
        return format!(
            "{sign}{:02}:{:02}:{:02}{}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            fraction(milli)
        );
    }
    let Some(civil) = excel_civil(stamp) else {
        return stamp.as_f64().to_string();
    };
    let (year, month, day) = (civil.year(), civil.month(), civil.day());
    let (hour, minute, second) = (civil.hour(), civil.minute(), civil.second());
    let milli = u16::try_from(civil.subsec_nanosecond() / 1_000_000).unwrap_or(0);
    let time = format!("{hour:02}:{minute:02}:{second:02}{}", fraction(milli));
    if (0.0..1.0).contains(&stamp.as_f64()) {
        time
    } else if hour == 0 && minute == 0 && second == 0 && milli == 0 {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02}T{time}")
    }
}

/// `read#Spreadsheet`: the sheet names and the rows of one sheet, each a map by header or, without a header row, a
/// list of the cells.
fn read_spreadsheet(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let sheet = read_sheet(parameters)?;
    let header_row = flag(parameters, "headerRow", true);
    let row_list = if header_row {
        sheet
            .rows
            .iter()
            .map(|row| Value::Map(row_map(&sheet.headers, row)))
            .collect()
    } else {
        sheet.rows.into_iter().map(Value::List).collect()
    };
    let mut out = BTreeMap::new();
    out.insert(
        "sheetNameList".to_string(),
        Value::List(sheet.names.into_iter().map(Value::String).collect()),
    );
    out.insert(
        "headerList".to_string(),
        Value::List(sheet.headers.into_iter().map(Value::String).collect()),
    );
    out.insert("rowList".to_string(), Value::List(row_list));
    Ok(out)
}

/// A row by header. A column with a blank header is left out; a repeated header keeps the first value.
fn row_map(headers: &[String], row: &[Value]) -> moqui_lib::object::ValueMap {
    let mut map = IndexMap::default();
    for (header, value) in headers.iter().zip(row) {
        if !header.is_empty() && !map.contains_key(header) {
            map.insert(header.clone(), value.clone());
        }
    }
    map
}

/// `load#SpreadsheetEntity`: each row of the sheet stored (or created) as a record of `entityName`, through the entity
/// auto service, so authorization, ECAs, and the caller's transaction apply. A column's field is its header unless
/// `fieldMap` names another; a column that is not a field of the entity is not set.
fn load_spreadsheet_entity(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if let Some(load) = INLINE_LOAD.get() {
        return load(parameters);
    }
    let entity_name = param_text(parameters, "entityName");
    if entity_name.is_empty() {
        return Err(LibError::new("load#SpreadsheetEntity needs an entityName"));
    }
    let verb = match param_text(parameters, "loadMode").as_str() {
        "" | "store" => "store",
        "create" => "create",
        other => return Err(LibError::new(format!("loadMode {other} is not create or store"))),
    };
    let mut reading = parameters.clone();
    reading.insert("headerRow".to_string(), Value::Bool(true));
    let sheet = read_sheet(&reading)?;
    let field_map: BTreeMap<String, String> = match parameters.get("fieldMap") {
        Some(Value::Map(map)) => map
            .iter()
            .map(|(column, field)| (column.clone(), to_plain_string(field)))
            .collect(),
        _ => BTreeMap::new(),
    };
    let fields: Vec<String> = sheet
        .headers
        .iter()
        .map(|header| field_map.get(header).cloned().unwrap_or_else(|| header.clone()))
        .collect();
    let service = format!("{verb}#{entity_name}");
    let mut count: i64 = 0;
    for row in &sheet.rows {
        let values: BTreeMap<String, Value> = row_map(&fields, row)
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .collect();
        sync_with(&service, &values, &CallOptions::default()).map_err(|err| LibError::new(err.message()))?;
        if has_error() {
            break;
        }
        count += 1;
    }
    let mut out = BTreeMap::new();
    out.insert("recordCount".to_string(), Value::I64(count));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SEC-TLS-114: a zipped workbook is inflated, part by part, against a limit before a reader parses it; one past it
    /// is refused whatever sizes it declares, and a file that is not a zip passes to its reader.
    #[test]
    fn a_workbook_that_expands_past_the_limit_is_refused() {
        use std::io::Write as _;
        let mut zipped = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut zipped);
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for part in ["xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"] {
                writer.start_file(part, options).unwrap();
                writer.write_all(&vec![b' '; 2 * 1024 * 1024]).unwrap();
            }
            writer.finish().unwrap();
        }
        let bytes = zipped.into_inner();
        assert!(bytes.len() < 64 * 1024, "{}", bytes.len());
        let refused = super::check_expanded_size(&bytes, 3 * 1024 * 1024).unwrap_err();
        assert!(refused.to_string().contains("expands to more than 3 MiB"), "{refused}");
        super::check_expanded_size(&bytes, 4 * 1024 * 1024).unwrap();
        super::check_expanded_size(b"a,b\n1,2\n", 1).unwrap();
        // one byte in front, which the zip reader skips: refused, never passed unchecked
        let mut prefixed = b"X".to_vec();
        prefixed.extend_from_slice(&bytes);
        let refused = super::check_expanded_size(&prefixed, 4 * 1024 * 1024).unwrap_err();
        assert!(refused.to_string().contains("bytes in front"), "{refused}");
    }

    /// An ods sheet, which calamine reads whole, is held to the same cell cap as an xlsx one after it is read.
    #[test]
    fn a_whole_read_sheet_past_the_cell_cap_is_refused() {
        // an xls sheet at its largest: 65,536 rows by 256 columns
        let refused = super::span_refusal("Huge", (65_536, 256), MAX_SHEET_CELLS).expect("past the cap");
        assert!(refused.to_string().contains("Sheet Huge spans more than"), "{refused}");
        assert!(super::span_refusal("Small", (1_000, 26), MAX_SHEET_CELLS).is_none());
        assert!(super::span_refusal("Empty", (0, 0), MAX_SHEET_CELLS).is_none());
    }

    #[test]
    fn whole_numbers_are_longs_and_dates_are_time_stamps() {
        let zone = jiff::tz::TimeZone::UTC;
        assert_eq!(cell_value(&Data::Float(3.0), &zone), Value::I64(3));
        assert_eq!(cell_value(&Data::Float(2.5), &zone), Value::F64(2.5));
        assert_eq!(cell_value(&Data::Empty, &zone), Value::Null);
        let serial = |value, is_1904| {
            let stamp = calamine::ExcelDateTime::new(value, calamine::ExcelDateTimeType::DateTime, is_1904);
            excel_timestamp(&stamp, &zone).unwrap()
        };
        assert_eq!(
            serial(45352.5, false),
            Value::Timestamp("2024-03-01T12:00:00Z".parse().unwrap())
        );
        assert_eq!(
            serial(43890.5, true),
            Value::Timestamp("2024-03-01T12:00:00Z".parse().unwrap())
        );
        assert_eq!(
            serial(0.25, false),
            Value::Timestamp("1899-12-30T06:00:00Z".parse().unwrap())
        );
    }

    #[test]
    fn a_sheet_whose_cells_span_too_large_an_area_is_refused() {
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        sheet.write_string(0, 0, "first").unwrap();
        sheet.write_string(1_048_575, 16_383, "last").unwrap();
        let bytes = book.save_to_buffer().unwrap();
        let mut parameters = BTreeMap::new();
        parameters.insert("contentBytes".to_string(), Value::Bytes(bytes));
        let Err(err) = read_sheet(&parameters) else {
            panic!("a sparse sheet over the cell limit is refused");
        };
        assert!(err.message().contains("spans more than"), "{}", err.message());

        // The same two cells close together read as before.
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        sheet.write_string(0, 0, "first").unwrap();
        sheet.write_string(2, 3, "last").unwrap();
        let mut parameters = BTreeMap::new();
        parameters.insert("contentBytes".to_string(), Value::Bytes(book.save_to_buffer().unwrap()));
        let read = read_sheet(&parameters).unwrap();
        assert_eq!(read.headers, vec!["first", "", "", ""]);
        assert_eq!(
            read.rows,
            vec![vec![Value::Null, Value::Null, Value::Null, Value::string("last")]]
        );
    }

    fn preview_book() -> Vec<u8> {
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet().set_name("Orders").unwrap();
        // The used area starts at row 2, column B.
        sheet.write_string(1, 1, "item").unwrap();
        sheet.write_string(1, 2, "qty").unwrap();
        sheet.write_string(1, 3, "note").unwrap();
        for row in 0..50_u32 {
            sheet.write_string(row + 2, 1, format!("W-{row}")).unwrap();
            sheet.write_number(row + 2, 2, f64::from(row)).unwrap();
        }
        sheet.write_string(4, 3, "rush").unwrap();
        let other = book.add_worksheet().set_name("Notes").unwrap();
        other.write_string(0, 0, "Hello sheet").unwrap();
        book.save_to_buffer().unwrap()
    }

    #[test]
    fn a_preview_has_the_first_rows_from_the_used_area_and_stops_there() {
        let bytes = preview_book();
        let preview = preview_rows(&bytes, "", 5, 10).unwrap();
        assert_eq!(preview.sheet_names, vec!["Orders", "Notes"]);
        assert_eq!(preview.sheet_name, "Orders");
        assert!(preview.truncated);
        assert_eq!(preview.rows.len(), 5);
        assert_eq!(
            preview.rows[0],
            vec![Value::string("item"), Value::string("qty"), Value::string("note")]
        );
        assert_eq!(preview.rows[1], vec![Value::string("W-0"), Value::I64(0), Value::Null]);
        assert_eq!(preview.rows[3][2], Value::string("rush"));

        // Two columns: the third is cut.
        let narrow = preview_rows(&bytes, "Orders", 2, 2).unwrap();
        assert_eq!(
            narrow.rows,
            vec![
                vec![Value::string("item"), Value::string("qty")],
                vec![Value::string("W-0"), Value::I64(0)],
            ]
        );
        assert!(narrow.truncated);

        let notes = preview_rows(&bytes, "Notes", 5, 5).unwrap();
        assert_eq!(notes.rows, vec![vec![Value::string("Hello sheet")]]);
        assert!(!notes.truncated);
        assert!(preview_rows(&bytes, "Missing", 5, 5).is_err());
        assert!(preview_rows(b"not a spreadsheet", "", 5, 5).is_err());
    }

    #[test]
    fn hidden_sheet_is_neither_previewed_by_name_nor_indexed() {
        let mut book = rust_xlsxwriter::Workbook::new();
        book.add_worksheet()
            .set_name("Visible")
            .unwrap()
            .write_string(0, 0, "ok")
            .unwrap();
        book.add_worksheet()
            .set_name("Private")
            .unwrap()
            .set_hidden(true)
            .write_string(0, 0, "hidden content")
            .unwrap();
        let data = book.save_to_buffer().unwrap();
        let preview = preview_rows(&data, "", 10, 10).unwrap();
        assert_eq!(preview.sheet_names, ["Visible"]);
        assert_eq!(preview.sheet_name, "Visible");
        assert!(preview_rows(&data, "Private", 10, 10).is_err());
        let indexed = sheet_text(&data, 1000).unwrap();
        assert!(indexed.contains("ok"));
        assert!(!indexed.contains("Private") && !indexed.contains("hidden content"));
    }

    #[test]
    fn sheet_text_has_every_sheet_and_stops_at_the_limit() {
        let bytes = preview_book();
        let text = sheet_text(&bytes, 100_000).unwrap();
        assert!(text.starts_with("Orders\nitem\tqty\tnote\nW-0\t0\n"), "{text:?}");
        assert!(text.contains("W-49\t49"));
        assert!(text.ends_with("Notes\nHello sheet"), "{text:?}");
        let short = sheet_text(&bytes, 12).unwrap();
        assert_eq!(short, "Orders\nitem");
        assert!(sheet_text(b"nope", 10).is_err());
    }

    #[test]
    fn a_header_row_keys_the_rows_and_blank_rows_are_skipped() {
        let mut book = crate::screen::xlsx::XlsxBook::default();
        book.start_sheet("Data");
        book.header("itemId");
        book.header("qty");
        for (id, qty) in [("A", 2.0), ("", 0.0), ("B", 3.5)] {
            let id_value = if id.is_empty() { Value::Null } else { Value::string(id) };
            let qty_value = if id.is_empty() { Value::Null } else { Value::F64(qty) };
            book.cell(&[(id_value, String::new())], Default::default()).unwrap();
            book.cell(&[(qty_value, String::new())], Default::default()).unwrap();
            book.end_row().unwrap();
        }
        let bytes = book.to_bytes().unwrap();
        let mut parameters = BTreeMap::new();
        parameters.insert("contentBytes".to_string(), Value::Bytes(bytes));
        let sheet = read_sheet(&parameters).unwrap();
        assert_eq!(sheet.names, vec!["Data".to_string()]);
        assert_eq!(sheet.headers, vec!["itemId".to_string(), "qty".to_string()]);
        assert_eq!(sheet.rows.len(), 2);
        let first = row_map(&sheet.headers, &sheet.rows[0]);
        assert_eq!(first.get("itemId"), Some(&Value::string("A")));
        assert_eq!(first.get("qty"), Some(&Value::I64(2)));
        assert_eq!(
            row_map(&sheet.headers, &sheet.rows[1]).get("qty"),
            Some(&Value::F64(3.5))
        );
    }

    const WIDE: TextLimits = TextLimits {
        max_rows: 100,
        max_columns: 20,
        max_cell_chars: 100,
        max_chars: 10_000,
    };

    /// A workbook of an import: a header row, values of each kind, a formula whose saved value is not what it would
    /// calculate to, and a second sheet.
    fn import_book() -> Vec<u8> {
        use rust_xlsxwriter::{ExcelDateTime, Format, Formula, Workbook};
        let mut book = Workbook::new();
        let notes = book.add_worksheet().set_name("Notes").unwrap();
        notes.write_string(0, 0, "Read me").unwrap();
        let sheet = book.add_worksheet().set_name("Rows").unwrap();
        let day = Format::new().set_num_format("yyyy-mm-dd");
        let stamp = Format::new().set_num_format("yyyy-mm-dd hh:mm");
        let clock = Format::new().set_num_format("hh:mm:ss");
        for (column, header) in ["code", "qty", "price", "day", "at", "time", "flag", "sum"]
            .iter()
            .enumerate()
        {
            sheet.write_string(1, column as u16 + 1, *header).unwrap();
        }
        sheet.write_number(2, 1, 7.0).unwrap();
        sheet.write_number(2, 2, 3.0).unwrap();
        sheet.write_number(2, 3, 2.5).unwrap();
        let date = ExcelDateTime::from_ymd(2024, 3, 1).unwrap();
        sheet.write_datetime_with_format(2, 4, &date, &day).unwrap();
        let at = ExcelDateTime::from_ymd(2024, 3, 1).unwrap().and_hms(12, 30, 0).unwrap();
        sheet.write_datetime_with_format(2, 5, &at, &stamp).unwrap();
        let time = ExcelDateTime::from_hms(8, 30, 0).unwrap();
        sheet.write_datetime_with_format(2, 6, &time, &clock).unwrap();
        sheet.write_boolean(2, 7, true).unwrap();
        sheet.write_formula(2, 8, Formula::new("=1+1").set_result("7")).unwrap();
        // a blank row, then a row with only its last cell
        sheet.write_string(4, 8, "last").unwrap();
        book.save_to_buffer().unwrap()
    }

    /// An OpenDocument spreadsheet of two sheets, written as a zip of its parts.
    fn import_ods(rows: &str) -> Vec<u8> {
        ods_of(&format!(
            r#"<table:table table:name="Notes"><table:table-row><table:table-cell office:value-type="string"><text:p>Read me</text:p></table:table-cell></table:table-row></table:table>
<table:table table:name="Rows">{rows}</table:table>"#
        ))
    }

    /// An OpenDocument spreadsheet of these tables.
    fn ods_of(tables: &str) -> Vec<u8> {
        use std::io::Write as _;
        let content = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 office:version="1.2"><office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"#
        );
        let manifest = r#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2">
<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
</manifest:manifest>"#;
        let mut zipped = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut zipped);
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            writer.start_file("mimetype", stored).unwrap();
            writer
                .write_all(b"application/vnd.oasis.opendocument.spreadsheet")
                .unwrap();
            for (name, part) in [("META-INF/manifest.xml", manifest), ("content.xml", content.as_str())] {
                writer.start_file(name, stored).unwrap();
                writer.write_all(part.as_bytes()).unwrap();
            }
            writer.finish().unwrap();
        }
        zipped.into_inner()
    }

    const ODS_ROWS: &str = r#"<table:table-row><table:table-cell office:value-type="string"><text:p>code</text:p></table:table-cell><table:table-cell office:value-type="string"><text:p>day</text:p></table:table-cell><table:table-cell office:value-type="string"><text:p>sum</text:p></table:table-cell></table:table-row>
<table:table-row><table:table-cell office:value-type="string"><text:p>007</text:p></table:table-cell><table:table-cell office:value-type="date" office:date-value="2024-03-01"/><table:table-cell table:formula="of:=1+1" office:value-type="float" office:value="7"/></table:table-row>"#;

    /// 6.6 (Big-Reviews1, E:A2-02): an import reads a workbook's sheet as a CSV's rows: from the used area, every cell
    /// its text, a date ISO, a formula its saved value and never calculated.
    #[test]
    fn a_sheet_reads_as_rows_of_text_with_saved_values_and_iso_dates() {
        let bytes = import_book();
        let read = sheet_text_rows(&bytes, "Rows", 0, WIDE).unwrap().unwrap();
        assert_eq!(read.sheet_names, vec!["Notes", "Rows"]);
        assert_eq!(read.sheet_name, "Rows");
        assert_eq!(
            read.rows,
            vec![
                vec!["code", "qty", "price", "day", "at", "time", "flag", "sum"],
                vec![
                    "7",
                    "3",
                    "2.5",
                    "2024-03-01",
                    "2024-03-01T12:30:00",
                    "08:30:00",
                    "true",
                    "7"
                ],
                vec!["", "", "", "", "", "", "", "last"],
            ]
        );
        // by index; the first sheet when none is named
        let first = sheet_text_rows(&bytes, "", 0, WIDE).unwrap().unwrap();
        assert_eq!(
            (first.sheet_name.as_str(), first.rows.clone()),
            ("Notes", vec![vec!["Read me".to_string()]])
        );
        assert_eq!(
            sheet_text_rows(&bytes, "", 1, WIDE).unwrap().unwrap().sheet_name,
            "Rows"
        );
        let missing = sheet_text_rows(&bytes, "Other", 0, WIDE).unwrap_err();
        assert!(
            missing.message().contains("no sheet named Other, it has Notes, Rows"),
            "{missing}"
        );
        let past = sheet_text_rows(&bytes, "", 2, WIDE).unwrap_err();
        assert!(past.message().contains("no sheet 3, it has 2"), "{past}");

        let ods = import_ods(ODS_ROWS);
        let read = sheet_text_rows(&ods, "Rows", 0, WIDE).unwrap().unwrap();
        assert_eq!(read.sheet_names, vec!["Notes", "Rows"]);
        assert_eq!(
            read.rows,
            vec![vec!["code", "day", "sum"], vec!["007", "2024-03-01", "7"]]
        );

        // not a spreadsheet: none, for the caller to say so
        assert_eq!(sheet_text_rows(b"a,b\n1,2\n", "", 0, WIDE).unwrap(), None);
        assert_eq!(sheet_text_rows(b"PK\x03\x04 not a zip", "", 0, WIDE).unwrap(), None);
    }

    /// A workbook that counts its dates from 1904 (`workbookPr date1904`, as an old Mac Excel wrote): the typed reader
    /// of `read#Spreadsheet` reads its dates in that system, as the text reader does, not four years and a day later.
    #[test]
    fn a_1904_workbook_reads_its_dates_in_its_own_system() {
        use rust_xlsxwriter::{Format, Workbook};
        use std::io::{Read as _, Write as _};
        let mut book = Workbook::new();
        let sheet = book.add_worksheet().set_name("Rows").unwrap();
        sheet.write_string(0, 0, "day").unwrap();
        sheet.write_string(0, 1, "at").unwrap();
        // 2024-03-01 and its 12:30, counted from 1904-01-01
        let day = Format::new().set_num_format("yyyy-mm-dd");
        let stamp = Format::new().set_num_format("yyyy-mm-dd hh:mm");
        sheet.write_number_with_format(1, 0, 43890.0, &day).unwrap();
        sheet
            .write_number_with_format(1, 1, 43890.0 + 12.5 / 24.0, &stamp)
            .unwrap();
        let written = book.save_to_buffer().unwrap();
        // the 1904 switch, which the writer does not set, put into the workbook part
        let mut archive = zip::ZipArchive::new(Cursor::new(written)).unwrap();
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).unwrap();
                let name = entry.name().unwrap().to_string();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if name == "xl/workbook.xml" {
                    let text = String::from_utf8(bytes).unwrap();
                    assert!(text.contains("<workbookPr"), "{text}");
                    bytes = text
                        .replacen("<workbookPr", "<workbookPr date1904=\"1\"", 1)
                        .into_bytes();
                }
                writer
                    .start_file(name.as_str(), zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(&bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        let bytes = out.into_inner();

        let mut parameters = BTreeMap::new();
        parameters.insert("contentBytes".to_string(), Value::Bytes(bytes.clone()));
        let read = read_sheet(&parameters).unwrap();
        let zone = crate::l10n::time_zone();
        let civil = |value: &Value| match value {
            Value::Timestamp(stamp) => stamp
                .to_zoned_datetime(zone.clone())
                .strftime("%Y-%m-%dT%H:%M:%S")
                .to_string(),
            other => panic!("not a time stamp: {other:?}"),
        };
        let row = row_map(&read.headers, &read.rows[0]);
        assert_eq!(civil(row.get("day").unwrap()), "2024-03-01T00:00:00");
        assert_eq!(civil(row.get("at").unwrap()), "2024-03-01T12:30:00");
        // the text reader agrees
        let text = sheet_text_rows(&bytes, "Rows", 0, WIDE).unwrap().unwrap();
        assert_eq!(text.rows[1], vec!["2024-03-01", "2024-03-01T12:30:00"]);
    }

    #[test]
    fn a_date_cell_is_iso_text_in_either_date_system() {
        use calamine::{ExcelDateTime, ExcelDateTimeType};
        let text = |serial, kind, is_1904| excel_date_text(&ExcelDateTime::new(serial, kind, is_1904));
        assert_eq!(text(45352.0, ExcelDateTimeType::DateTime, false), "2024-03-01");
        assert_eq!(text(45352.5, ExcelDateTimeType::DateTime, false), "2024-03-01T12:00:00");
        assert_eq!(text(43890.0, ExcelDateTimeType::DateTime, true), "2024-03-01");
        assert_eq!(text(0.25, ExcelDateTimeType::DateTime, false), "06:00:00");
        assert_eq!(text(1.5, ExcelDateTimeType::TimeDelta, false), "36:00:00");
        assert_eq!(cell_name(6, 1), "B7");
        assert_eq!(cell_name(0, 27), "AB1");
    }

    /// A sheet past a limit is refused with what to change, before more of it is read; a zip that expands too far is
    /// refused before it is parsed.
    #[test]
    fn a_sheet_past_a_limit_is_refused_with_the_limit_named() {
        let bytes = import_book();
        let limited = |limits: TextLimits| sheet_text_rows(&bytes, "Rows", 0, limits).unwrap_err().to_string();
        let rows = limited(TextLimits { max_rows: 2, ..WIDE });
        assert!(rows.contains("Sheet Rows has more than 2 rows"), "{rows}");
        let columns = limited(TextLimits { max_columns: 7, ..WIDE });
        assert!(columns.contains("Sheet Rows has more than 7 columns"), "{columns}");
        let cell = limited(TextLimits {
            max_cell_chars: 10,
            ..WIDE
        });
        assert!(
            cell.contains("Cell F3 of sheet Rows is longer than 10 characters"),
            "{cell}"
        );
        let text = limited(TextLimits { max_chars: 40, ..WIDE });
        assert!(
            text.contains("The text of sheet Rows is longer than 40 characters"),
            "{text}"
        );
        // at the limits exactly, read
        let exact = TextLimits {
            max_rows: 3,
            max_columns: 8,
            max_cell_chars: 19,
            max_chars: 1000,
        };
        assert_eq!(
            sheet_text_rows(&bytes, "Rows", 0, exact).unwrap().unwrap().rows.len(),
            3
        );
        // an ods, read whole by calamine, is held to the same limits
        let ods = import_ods(ODS_ROWS);
        let refused = sheet_text_rows(&ods, "Rows", 0, TextLimits { max_columns: 2, ..WIDE }).unwrap_err();
        assert!(refused.to_string().contains("more than 2 columns"), "{refused}");
    }

    /// The entry points of a read: `readSheet` (sheet_text_rows), `read#Spreadsheet` and `load#SpreadsheetEntity`
    /// (read_sheet), the Files preview (preview_rows) and `extractText` (sheet_text). Each refusal of `bytes`, each
    /// expected to contain `expected`.
    fn every_entry_point_refuses(bytes: &[u8], expected: &str) {
        let started = std::time::Instant::now();
        let mut parameters = BTreeMap::new();
        parameters.insert("contentBytes".to_string(), Value::Bytes(bytes.to_vec()));
        let refusals = [
            ("readSheet", sheet_text_rows(bytes, "", 0, WIDE).map(|_| ()).err()),
            ("read#Spreadsheet", read_sheet(&parameters).map(|_| ()).err()),
            ("readSheetPreview", preview_rows(bytes, "", 5, 5).map(|_| ()).err()),
            ("extractText", sheet_text(bytes, 1000).map(|_| ()).err()),
            ("read_sheet_bytes", read_sheet_bytes(bytes, "", 0).map(|_| ()).err()),
            ("read_book_bytes", read_book_bytes(bytes).map(|_| ()).err()),
            (
                "open_xlsx (CalcGrid, calculate#Spreadsheet)",
                crate::workbook::open_xlsx(bytes, "hostile")
                    .map(|_| ())
                    .err()
                    .map(|err| LibError::new(err.message())),
            ),
        ];
        for (entry, refused) in refusals {
            let refused = refused.unwrap_or_else(|| panic!("{entry} read it"));
            assert!(refused.message().contains(expected), "{entry}: {refused}");
        }
        // refused before anything of its size is made (the time includes waiting for a slot other tests hold)
        assert!(
            started.elapsed() < std::time::Duration::from_secs(12),
            "{:?}",
            started.elapsed()
        );
    }

    /// Big-Reviews1 6.6 review: an ods row repeated to a million rows, of a cell repeated 95 times, is about 1 KB and
    /// would make about 100 million cells when calamine opens it; a `text:s` asking for billions of spaces is a few
    /// bytes. Both are refused from content.xml, before calamine opens the book.
    #[test]
    fn an_ods_that_repeats_its_way_past_the_limits_is_refused_before_it_opens() {
        let repeated = ods_of(
            r#"<table:table table:name="Huge"><table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="95" office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        assert!(repeated.len() < 4096, "{}", repeated.len());
        every_entry_point_refuses(&repeated, "cells (its repeated rows and columns counted)");
        let spaces = ods_of(
            r#"<table:table table:name="Spaces"><table:table-row><table:table-cell office:value-type="string"><text:p><text:s text:c="4000000000"/></text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&spaces, "MiB of text");
        // a cell of a few thousand characters repeated across a row and down the sheet
        let long = "y".repeat(4000);
        let text = ods_of(&format!(
            r#"<table:table table:name="Text"><table:table-row table:number-rows-repeated="20000"><table:table-cell table:number-columns-repeated="20" office:value-type="string"><text:p>{long}</text:p></table:table-cell></table:table-row></table:table>"#
        ));
        every_entry_point_refuses(&text, "would make more than");
        // empty rows in the middle are made too: two values a million rows apart, 20 columns wide
        let apart = ods_of(
            r#"<table:table table:name="Apart"><table:table-row><table:table-cell table:number-columns-repeated="20" office:value="1" office:value-type="float"/></table:table-row><table:table-row table:number-rows-repeated="1000000"><table:table-cell/></table:table-row><table:table-row><table:table-cell office:value="2" office:value-type="float"/></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&apart, "cells (its repeated rows and columns counted)");
    }

    /// A LibreOffice file ends each sheet with its unused rows and columns, repeated to the sheet's edge and empty:
    /// calamine makes none of them, and the file reads.
    #[test]
    fn an_ods_with_the_empty_repeats_a_spreadsheet_program_writes_reads() {
        let saved = ods_of(
            r#"<table:table table:name="Saved"><table:table-row table:number-rows-repeated="3"><table:table-cell/></table:table-row><table:table-row><table:table-cell office:value-type="string"><text:p>a</text:p></table:table-cell><table:table-cell table:number-columns-repeated="16383"/></table:table-row><table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="1024"/></table:table-row><table:table-row><table:table-cell table:number-columns-repeated="2"/><table:table-cell office:value="5" office:value-type="float"/><table:table-cell table:number-columns-repeated="16381"/></table:table-row><table:table-row table:number-rows-repeated="1048569"><table:table-cell table:number-columns-repeated="16384"/></table:table-row></table:table>"#,
        );
        check_book(&saved, REQUEST_CELLS).unwrap();
        let read = sheet_text_rows(&saved, "", 0, WIDE).unwrap().unwrap();
        assert_eq!(read.rows, vec![vec!["a", "", ""], vec!["", "", "5"]]);
        assert_eq!(read.row_numbers, vec![4, 7]);
        assert_eq!(preview_rows(&saved, "", 10, 10).unwrap().rows.len(), 4);
    }

    /// The first bytes of an xls (an OLE compound file), then BIFF records: the content does not matter, since an xls
    /// is refused by its signature before calamine reads anything of it.
    fn xls_with(records: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        bytes.resize(512, 0);
        bytes.extend_from_slice(records);
        bytes
    }

    /// A BIFF record: its type, its length and its data.
    fn biff(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut record = kind.to_le_bytes().to_vec();
        record.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
        record.extend_from_slice(data);
        record
    }

    /// Big-Reviews1 6.6 review: an xls is read whole when calamine opens it, and a 14-byte LABELSST copies a shared
    /// string of up to 65,535 characters, and two cells far apart make a dense grid; an xls is refused at every entry
    /// point.
    #[test]
    fn an_xls_is_refused_at_every_entry_point() {
        // an SST of one long string, then many LABELSST records naming it
        let mut sst = 1_u32.to_le_bytes().to_vec();
        sst.extend_from_slice(&1_u32.to_le_bytes());
        sst.extend_from_slice(&8000_u16.to_le_bytes());
        sst.push(0);
        sst.extend(std::iter::repeat_n(b'z', 8000));
        let mut records = biff(0x00FC, &sst);
        for row in 0..75_000_u32 {
            let mut label = u16::try_from(row % 65_536).unwrap().to_le_bytes().to_vec();
            label.extend_from_slice(&[0, 0, 0, 0]);
            label.extend_from_slice(&0_u32.to_le_bytes());
            records.extend(biff(0x00FD, &label));
        }
        every_entry_point_refuses(
            &xls_with(&records),
            "An xls spreadsheet (Excel 97-2003) is not read here",
        );
        // a NUMBER at A1 and another at IV65536
        let number = |row: u16, column: u16| {
            let mut data = row.to_le_bytes().to_vec();
            data.extend_from_slice(&column.to_le_bytes());
            data.extend_from_slice(&[0, 0]);
            data.extend_from_slice(&1.0_f64.to_le_bytes());
            biff(0x0203, &data)
        };
        let span = [number(0, 0), number(65_535, 255)].concat();
        every_entry_point_refuses(&xls_with(&span), "save it as xlsx or ods");
    }

    /// A zip that expands past the limit is refused at every entry point (SEC-TLS-114), here under a test's 1 MiB limit
    /// so the bomb is small; and a shared string named by every cell is held to the same bytes of text.
    #[test]
    fn a_zip_bomb_and_a_repeated_shared_string_are_refused_at_every_entry_point() {
        use std::io::Write as _;
        EXPANDED_LIMIT.with(|limit| limit.set(1024 * 1024));
        let mut bomb = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut bomb);
            let deflated =
                zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            writer.start_file("xl/worksheets/sheet1.xml", deflated).unwrap();
            writer.write_all(&vec![b' '; 2 * 1024 * 1024]).unwrap();
            writer.finish().unwrap();
        }
        every_entry_point_refuses(&bomb.into_inner(), "expands to more than 1 MiB");
        let mut parts = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for part in 0..=MAX_PARTS {
            parts.start_file(format!("xl/{part}"), stored).unwrap();
        }
        every_entry_point_refuses(
            &parts.finish().unwrap().into_inner(),
            "10001 parts, more than the 10000",
        );

        // one shared string of 4,000 characters in 500 cells: 2 MB of text from a file of a few KB
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        let long = "s".repeat(4000);
        for row in 0..500 {
            sheet.write_string(row, 0, &long).unwrap();
        }
        let bytes = book.save_to_buffer().unwrap();
        let mut parameters = BTreeMap::new();
        parameters.insert("contentBytes".to_string(), Value::Bytes(bytes.clone()));
        let refused = read_sheet(&parameters).map(|_| ()).unwrap_err();
        assert!(refused.message().contains("holds more than 1 MiB of text"), "{refused}");
        let refused = read_sheet_bytes(&bytes, "", 0).unwrap_err();
        assert!(refused.message().contains("holds more than 1 MiB of text"), "{refused}");
        // the preview cuts each cell, extractText and readSheet stop at their own limits
        let preview = preview_rows(&bytes, "", 3, 3).unwrap();
        assert_eq!(preview.rows[0][0], Value::string("s".repeat(PREVIEW_CELL_CHARS)));
        assert_eq!(sheet_text(&bytes, 10_000).unwrap().chars().count(), 10_000);
        let refused = sheet_text_rows(
            &bytes,
            "",
            0,
            TextLimits {
                max_cell_chars: 5000,
                ..WIDE
            },
        )
        .unwrap_err();
        assert!(refused.message().contains("longer than 10000 characters"), "{refused}");
        EXPANDED_LIMIT.with(|limit| limit.set(MAX_EXPANDED_BYTES));
    }

    /// readSheet's grid, rows with a value by the width, is held to the sheet cell cap even where the script's own
    /// limits are the largest a workbook has.
    #[test]
    fn a_text_grid_past_the_cell_cap_is_refused() {
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        sheet.write_string(0, 16_000, "far").unwrap();
        for row in 1..700 {
            sheet.write_number(row, 0, 1.0).unwrap();
        }
        let widest = TextLimits {
            max_rows: 1_048_576,
            max_columns: 16_384,
            max_cell_chars: 32_767,
            max_chars: 64 * 1024 * 1024,
        };
        let refused = sheet_text_rows(&book.save_to_buffer().unwrap(), "", 0, widest).unwrap_err();
        assert!(refused.message().contains("spans more than 2000000 cells"), "{refused}");
    }

    /// Big-Reviews1 6.6 re-review: the guard fails closed. An attribute quick-xml cannot read (`a` with no value), which
    /// calamine reads past to the next, would have hidden a repeat, a `text:c` or a table's name; a cell inside a text
    /// cell, which calamine ends at the inner cell's end and then reads the rest as the row's cells, would have hidden
    /// 94 repeated cells of a million rows. Each is refused.
    #[test]
    fn an_ods_the_guard_cannot_read_as_calamine_does_is_refused() {
        let junk_repeat = ods_of(
            r#"<table:table table:name="Junk"><table:table-row a b="" table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="95" office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&junk_repeat, "a malformed attribute in table:table-row");
        let junk_spaces = ods_of(
            r#"<table:table table:name="Junk"><table:table-row><table:table-cell office:value-type="string"><text:p><text:s a b="" text:c="4000000000"/></text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&junk_spaces, "a malformed attribute in text:s");
        let junk_name = ods_of(
            r#"<table:table a b="" table:name="Junk"><table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="95" office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&junk_name, "a malformed attribute in table:table");
        // the same key twice, which calamine takes the first of
        let twice = ods_of(
            r#"<table:table table:name="Twice"><table:table-row table:number-rows-repeated="1" table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="95" office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&twice, "a malformed attribute");
        let nested = ods_of(
            r#"<table:table table:name="Nested"><table:table-row table:number-rows-repeated="1048576"><table:table-cell office:value-type="string"><text:p>x</text:p><table:table-cell/><table:table-cell table:number-columns-repeated="94" office:value-type="string"><text:p>y</text:p></table:table-cell></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&nested, "a cell inside a cell");
        // a repeat in entities, as calamine reads it, is counted; one that is not a number is refused
        let entity = ods_of(
            r#"<table:table table:name="Entity"><table:table-row table:number-rows-repeated="&#49;048576"><table:table-cell table:number-columns-repeated="95" office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&entity, "cells (its repeated rows and columns counted)");
        let word = ods_of(
            r#"<table:table table:name="Word"><table:table-row table:number-rows-repeated="many"><table:table-cell office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        every_entry_point_refuses(&word, "is not a number");
    }

    /// An xlsb's workbook part is read as records though the package's relationships name it, and its sheets are counted.
    #[test]
    fn an_xlsbs_named_workbook_part_is_read_as_its_records() {
        let package = br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.bin"/></Relationships>"#;
        // BrtBeginBook and BrtEndBook, neither with a body
        let workbook = [0x83, 0x01, 0x00, 0x84, 0x01, 0x00];
        let bytes = xlsx_with_parts(&[("_rels/.rels", package), ("xl/workbook.bin", &workbook)]);
        check_book(&bytes, MAX_SHEET_CELLS).unwrap();
    }

    /// An xlsx as a spreadsheet program writes it (`import_book`), with one of its parts put in place of its own.
    fn xlsx_with_part(path: &str, part: &[u8]) -> Vec<u8> {
        xlsx_with_parts(&[(path, part)])
    }

    /// [`xlsx_with_part`] for several parts.
    fn xlsx_with_parts(parts: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::{Read as _, Write as _};
        let mut archive = zip::ZipArchive::new(Cursor::new(import_book())).unwrap();
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let deflated =
                zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let mut placed = Vec::new();
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).unwrap();
                let name = entry.name().unwrap().to_string();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                writer.start_file(name.as_str(), deflated).unwrap();
                match parts.iter().find(|(path, _)| *path == name) {
                    Some((path, part)) => {
                        writer.write_all(part).unwrap();
                        placed.push(*path);
                    }
                    None => writer.write_all(&bytes).unwrap(),
                }
            }
            for (path, part) in parts.iter().filter(|(path, _)| !placed.contains(path)) {
                writer.start_file(*path, deflated).unwrap();
                writer.write_all(part).unwrap();
            }
            writer.finish().unwrap();
        }
        out.into_inner()
    }

    /// Big-Reviews1 6.6 re-review: calamine (and the engine) read every style and shared string when a book opens, and a
    /// 5-byte `<xf/>` is a style of a couple of hundred bytes: a styles part of 100,000 of them, an sst of 2 million
    /// empty strings and an xlsb's 1.1 million empty BrtSSTItem records are refused at every entry point, an xlsx of
    /// ordinary shape reads.
    #[test]
    fn a_book_of_too_many_styles_or_shared_strings_is_refused_at_every_entry_point() {
        let mut styles = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs count="100001">"#,
        );
        for _ in 0..=MAX_STYLES {
            styles.push_str("<xf/>");
        }
        styles.push_str("</cellXfs></styleSheet>");
        let bytes = xlsx_with_part("xl/styles.xml", styles.as_bytes());
        assert!(bytes.len() < 64 * 1024, "{}", bytes.len());
        every_entry_point_refuses(&bytes, "more than 100000 styles (xf)");

        let mut strings = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        );
        for _ in 0..2_000_000 {
            strings.push_str("<si/>");
        }
        strings.push_str("</sst>");
        let bytes = xlsx_with_part("xl/sharedStrings.xml", strings.as_bytes());
        every_entry_point_refuses(&bytes, "more than 1048576 shared strings");

        let records: Vec<u8> = std::iter::repeat_n([0x13_u8, 0x00], 1_100_000).flatten().collect();
        let bytes = xlsx_with_part("xl/sharedStrings.bin", &records);
        every_entry_point_refuses(&bytes, "more than 1048576 shared strings");

        // a part that does not parse is refused, whichever it is
        let bytes = xlsx_with_part("xl/theme/theme1.xml", b"<a:theme><a:x></a:y></a:theme>");
        every_entry_point_refuses(&bytes, "Could not read spreadsheet: its part xl/theme/theme1.xml");

        // as a spreadsheet program writes one: styles, strings, dates, a formula
        let ordinary = import_book();
        check_book(&ordinary, REQUEST_CELLS).unwrap();
        assert_eq!(read_sheet_bytes(&ordinary, "Rows", 0).unwrap().rows.len(), 3);
        crate::workbook::open_xlsx(&ordinary, "ordinary").unwrap();
    }

    /// The tests that hold more than one slot at once, one at a time: two of them waiting on each other's slots would
    /// wait out their 30 seconds.
    static SLOT_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A book is read in one of a few slots across the server: past them a read waits, and is refused once its wait
    /// ends.
    #[test]
    fn books_are_read_a_few_at_a_time() {
        let _alone = SLOT_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let held: Vec<BookSlot> = (0..BOOK_SLOTS).map(|_| book_slot().unwrap()).collect();
        let started = std::time::Instant::now();
        let refused =
            guard::book_slot_within(SlotUse::Request, None, std::time::Duration::from_millis(50)).unwrap_err();
        assert!(refused.message().contains("other spreadsheets"), "{refused}");
        assert!(started.elapsed() >= std::time::Duration::from_millis(50));
        drop(held);
        drop(book_slot().unwrap());
    }

    /// Big-Reviews1 6.6 third review: the Drive's background extraction holds at most one slot, so uploads leave the
    /// others to imports, CalcGrid and the ETL; and one user holds at most two.
    #[test]
    fn background_reads_take_one_slot_and_a_user_two() {
        let _alone = SLOT_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use std::time::Duration;
        let wait = Duration::from_millis(50);
        let long = Duration::from_secs(30);
        let background = guard::book_slot_within(SlotUse::Background, None, long).unwrap();
        let refused = guard::book_slot_within(SlotUse::Background, None, wait).unwrap_err();
        assert!(refused.message().contains("being read for search"), "{refused}");
        // a request still reads beside it
        drop(guard::book_slot_within(SlotUse::Request, None, long).unwrap());
        drop(background);
        let user = || Some("spec-sheet-user".to_string());
        let first = guard::book_slot_within(SlotUse::Request, user(), long).unwrap();
        let second = guard::book_slot_within(SlotUse::Request, user(), long).unwrap();
        let refused = guard::book_slot_within(SlotUse::Request, user(), wait).unwrap_err();
        assert!(refused.message().contains("2 of your spreadsheets"), "{refused}");
        // another user is not held back by this one
        drop(guard::book_slot_within(SlotUse::Request, Some("spec-other".to_string()), long).unwrap());
        drop((first, second));
        drop(guard::book_slot_within(SlotUse::Request, user(), long).unwrap());
    }

    /// Big-Reviews1 6.6 third review: calamine keeps each sheet, defined name and relationship of a workbook when it opens
    /// it, at a few times its XML; past their caps a book is refused, the workbook part the package's relationships name
    /// is read whatever its name ends with, and an ods's tables are held to the same sheets.
    #[test]
    fn a_book_of_too_many_sheets_names_or_relationships_is_refused() {
        let many = |element: &str, count: u64| {
            let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><workbook><sheets>"#);
            for index in 0..=count {
                xml.push_str(&format!(r#"<{element} name="S{index}"/>"#));
            }
            xml.push_str("</sheets></workbook>");
            xml
        };
        let sheets = xlsx_with_part("xl/workbook.xml", many("sheet", MAX_SHEETS).as_bytes());
        every_entry_point_refuses(&sheets, "more than 10000 sheets");
        let names = xlsx_with_part("xl/workbook.xml", many("definedName", MAX_DEFINED_NAMES).as_bytes());
        every_entry_point_refuses(&names, "more than 100000 defined names");
        let mut rels = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><Relationships>"#);
        for index in 0..=MAX_RELATIONSHIPS {
            rels.push_str(&format!(r#"<Relationship Id="r{index}" Type="x" Target="y"/>"#));
        }
        rels.push_str("</Relationships>");
        let bytes = xlsx_with_part("xl/_rels/workbook.xml.rels", rels.as_bytes());
        every_entry_point_refuses(&bytes, "more than 100000 relationships");

        // the package names the workbook Book.dat: it is read as XML, its sheets counted, a broken one refused
        let package = br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="/xl/Book.dat"/></Relationships>"#;
        let renamed =
            |workbook: &[u8]| xlsx_with_parts(&[("_rels/.rels", package.as_slice()), ("xl/Book.dat", workbook)]);
        every_entry_point_refuses(&renamed(many("sheet", MAX_SHEETS).as_bytes()), "more than 10000 sheets");
        every_entry_point_refuses(
            &renamed(b"<workbook><sheets></workbook>"),
            "Could not read spreadsheet: its part xl/book.dat",
        );

        // an ods of 10,001 empty tables, which extractText would visit one by one
        let tables: String = (0..=MAX_SHEETS)
            .map(|index| format!(r#"<table:table table:name="T{index}"></table:table>"#))
            .collect();
        every_entry_point_refuses(&ods_of(&tables), "more than 10000 sheets");

        // a book of ordinary shape: its workbook, rels and package parts pass
        check_book(&import_book(), REQUEST_CELLS).unwrap();
    }

    /// The engine (open_xlsx) builds every cell of every sheet: past its callers' cap of cells (`c` in the sheet parts)
    /// a book is refused before it reads, while calamine's readers, which stream a sheet, are not held to it.
    #[test]
    fn the_engine_is_given_no_more_cells_than_its_cap() {
        let mut sheet = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">"#,
        );
        for _ in 0..=MAX_SHEET_CELLS {
            sheet.push_str("<c/>");
        }
        sheet.push_str("</row></sheetData></worksheet>");
        let bytes = xlsx_with_part("xl/worksheets/sheet2.xml", sheet.as_bytes());
        let refused = crate::workbook::open_xlsx(&bytes, "cells").err().expect("refused");
        assert!(refused.message().contains("more than 2000000 cells"), "{refused}");
        check_book(&bytes, REQUEST_CELLS).unwrap();
    }

    /// Big-Reviews1 6.6 fourth review: calamine looks a part up by its name with `\` as `/` in ASCII lower case, and takes
    /// the last entry of a name while a lookup here takes the first; a zip with two entries of one such name is refused,
    /// so a second package part cannot name a workbook past the check.
    #[test]
    fn a_zip_with_two_parts_of_one_name_is_refused() {
        let package = br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/evil.dat"/></Relationships>"#;
        let bytes = xlsx_with_parts(&[
            ("_RELS\\.rels", package.as_slice()),
            ("xl/evil.dat", b"<workbook><sheets></workbook>"),
        ]);
        every_entry_point_refuses(&bytes, "two of its parts are named _RELS\\.rels");
    }

    /// Big-Reviews1 6.6 fourth review: the engine builds a tree of every part, a node of each element: past
    /// MAX_ENGINE_ELEMENTS in all its parts a book is refused before open_xlsx reads, while calamine's readers, which
    /// do not build such trees, are not held to it.
    #[test]
    fn the_engine_is_given_no_more_elements_than_its_cap() {
        let mut part = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><unknown>"#);
        for _ in 0..=MAX_ENGINE_ELEMENTS {
            part.push_str("<x/>");
        }
        part.push_str("</unknown>");
        let bytes = xlsx_with_part("xl/custom.xml", part.as_bytes());
        assert!(bytes.len() < 256 * 1024, "{}", bytes.len());
        let refused = crate::workbook::open_xlsx(&bytes, "elements").err().expect("refused");
        assert!(refused.message().contains("more than 4000000 elements"), "{refused}");
        check_book(&bytes, REQUEST_CELLS).unwrap();
    }

    /// Big-Reviews1 6.6 fifth review: the engine follows a relationship to a part of any name, so a worksheet named
    /// `s1.dat` of too many elements is refused by open_xlsx as one named `.xml` is; a part that is not XML (a printer's
    /// settings) is counted to where it stops parsing, as the engine stops there, and does not refuse the book.
    #[test]
    fn the_engine_counts_a_part_of_any_name() {
        let mut part = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><worksheet><sheetData>"#);
        for _ in 0..=MAX_ENGINE_ELEMENTS {
            part.push_str("<x/>");
        }
        part.push_str("</sheetData></worksheet>");
        let bytes = xlsx_with_part("xl/worksheets/s1.dat", part.as_bytes());
        let refused = crate::workbook::open_xlsx(&bytes, "s1").err().expect("refused");
        assert!(refused.message().contains("more than 4000000 elements"), "{refused}");
        check_book(&bytes, REQUEST_CELLS).unwrap();

        let settings: Vec<u8> = (0..4096_u32).map(|byte| (byte % 251) as u8).collect();
        let bytes = xlsx_with_part("xl/printerSettings/printerSettings1.bin", &settings);
        crate::workbook::open_xlsx(&bytes, "settings").unwrap();
    }

    /// Read by a process of its own, a workbook gives what it gives here.
    #[cfg(unix)]
    #[test]
    fn a_workbook_read_apart_is_the_one_read_here() {
        // a refusal by its message: where it was raised is another line
        fn same<T: std::fmt::Debug>(read: impl Fn() -> Result<T, LibError>) {
            let shown = |read: Result<T, LibError>| format!("{:?}", read.map_err(|err| err.message().to_string()));
            assert_eq!(shown(crate::apart::tests::apart_again(&read)), shown(read()));
        }
        let limits = TextLimits {
            max_rows: 100,
            max_columns: 50,
            max_cell_chars: 1_000,
            max_chars: 10_000,
        };
        let few = TextLimits { max_rows: 1, ..limits };
        for book in [preview_book(), import_book(), b"no workbook".to_vec()] {
            same(|| read_sheet_bytes(&book, "", 0));
            same(|| read_sheet_bytes(&book, "No such", 0));
            same(|| preview_rows(&book, "", 2, 3));
            same(|| sheet_text(&book, 500));
            same(|| sheet_text_rows(&book, "", 0, limits));
            same(|| sheet_text_rows(&book, "", 0, few));
            let parameters = BTreeMap::from([("contentBytes".to_string(), Value::Bytes(book.clone()))]);
            same(|| read_sheet(&parameters).map(|sheet| (sheet.names, sheet.headers, sheet.rows)));
            same(|| {
                crate::workbook::open_xlsx(&book, "book")
                    .map(|model| model.to_bytes())
                    .map_err(|err| LibError::new(err.message().to_string()))
            });
        }
    }
}
