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

//! `org.moqui.resource.SpreadsheetServices`: read a spreadsheet (xlsx, xlsm, xlsb, xls, or ods) into rows, and load those
//! rows into an entity. New with the moqui-poi port; the Java component wrote xlsx and read nothing.
//!
//! The file is `contentBytes` or the resource at `location`. The format is found from the content. A cell keeps its
//! type: text, a number (a whole number is a `Long`), a boolean, or a date as a time stamp in the user's zone. An empty
//! or error cell is null, and a row of only empty cells is skipped.
//!
//! `calculate#Spreadsheet` is in `spreadsheet_calc.rs`, on the IronCalc engine.
//!
//! Files previews read through [`preview_rows`] (the first rows of one sheet) and [`sheet_text`] (the text of every
//! sheet, for search). Both stop reading an xlsx or xlsb sheet as soon as they have enough.

#[path = "spreadsheet_calc.rs"]
mod calc;
#[path = "spreadsheet_formula.rs"]
mod formula;
pub use formula::{open_formula_to_excel, SheetFormula};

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

/// The most cells, empty ones included, the used area of an xlsx or xlsb sheet may span. calamine makes a dense grid
/// from the first used cell to the last, so two cells far apart would ask for billions.
const MAX_SHEET_CELLS: u64 = 10_000_000;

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

/// Read sheet `sheet_name` (by index `sheet_index` when empty) of a spreadsheet's bytes (xlsx, xlsm, xlsb, xls or
/// ods), refusing a used area over [`MAX_SHEET_CELLS`] cells.
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet, it has no such sheet, or the sheet is too large.
pub fn read_sheet_bytes(bytes: &[u8], sheet_name: &str, sheet_index: usize) -> Result<SheetData, LibError> {
    let mut book = open_book(bytes)?;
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
    book_sheet(&mut book, names, chosen)
}

/// Every sheet of a spreadsheet's bytes, in order, from one read of the file ([`BookSheets`]).
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet.
pub fn read_book_bytes(bytes: &[u8]) -> Result<BookSheets, LibError> {
    let book = open_book(bytes)?;
    let names = book.sheet_names();
    Ok(BookSheets { book, names, next: 0 })
}

/// The sheets of an open spreadsheet, each turned into rows when it is asked for, so one is used and dropped before the
/// next: each sheet's name and what [`read_sheet_bytes`] answers for it, a sheet that cannot be read or is too large as
/// its error. An xlsx or xlsb sheet is also parsed only then; calamine parses an xls or ods book whole when it opens,
/// so for those only the rows are made a sheet at a time. A sheet's `sheet_names` is left empty: [`BookSheets::names`]
/// has them once.
pub struct BookSheets {
    book: Sheets<Cursor<Vec<u8>>>,
    names: Vec<String>,
    next: usize,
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
        let read = book_sheet(&mut self.book, Vec::new(), name.clone());
        Some((name, read))
    }
}

/// Sheet `chosen` of an open book whose sheets are `names`.
fn book_sheet(book: &mut Sheets<Cursor<Vec<u8>>>, names: Vec<String>, chosen: String) -> Result<SheetData, LibError> {
    let range = sheet_range(book, &chosen)?;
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
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes))
        .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))?;
    let names = book.sheet_names();
    let sheet_name = param_text(parameters, "sheetName");
    let chosen = if sheet_name.is_empty() {
        let index = number(parameters, "sheetIndex").unwrap_or(0);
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
    let range = sheet_range(&mut book, &chosen)?;
    let max_rows = number(parameters, "maxRows");
    let (headers, rows) = sheet_rows(&range, flag(parameters, "headerRow", true), max_rows);
    Ok(Sheet { names, headers, rows })
}

/// The used area of sheet `name`, refused when it spans more than [`MAX_SHEET_CELLS`]. An xlsx or xlsb sheet is read
/// cell by cell and refused as soon as it spans more; calamine reads an xls or ods sheet whole (an xls sheet is at most
/// 65,536 rows by 256 columns, and calamine caps the cells of an ods one), and its range is checked after.
fn sheet_range(book: &mut Sheets<Cursor<Vec<u8>>>, name: &str) -> Result<Range<Data>, LibError> {
    let failed = |err: &dyn std::fmt::Display| LibError::new(format!("Could not read sheet {name}: {err}"));
    match book {
        Sheets::Xlsx(xlsx) => {
            let mut reader = match xlsx.worksheet_cells_reader(name) {
                Ok(reader) => reader,
                Err(calamine::XlsxError::NotAWorksheet(_)) => return Ok(Range::default()),
                Err(err) => return Err(failed(&err)),
            };
            bounded_range(name, || reader.next_cell().map_err(|err| failed(&err)))
        }
        Sheets::Xlsb(xlsb) => {
            let mut reader = xlsb.worksheet_cells_reader(name).map_err(|err| failed(&err))?;
            bounded_range(name, || reader.next_cell().map_err(|err| failed(&err)))
        }
        _ => {
            let range = book.worksheet_range(name).map_err(|err| failed(&err))?;
            match span_refusal(name, range.get_size()) {
                Some(refusal) => Err(refusal),
                None => Ok(range),
            }
        }
    }
}

/// The refusal of a sheet whose used area of `(rows, columns)` spans more than [`MAX_SHEET_CELLS`], else none.
fn span_refusal(name: &str, (rows, columns): (usize, usize)) -> Option<LibError> {
    let span = u64::try_from(rows)
        .unwrap_or(u64::MAX)
        .saturating_mul(u64::try_from(columns).unwrap_or(u64::MAX));
    (span > MAX_SHEET_CELLS).then(|| {
        LibError::new(format!(
            "Sheet {name} spans more than {MAX_SHEET_CELLS} cells: {rows} rows by {columns} columns"
        ))
    })
}

/// The non-empty cells `next` reads, as calamine's `worksheet_range` makes them, or an error once their area spans
/// more than [`MAX_SHEET_CELLS`].
fn bounded_range<'a>(
    name: &str,
    mut next: impl FnMut() -> Result<Option<Cell<DataRef<'a>>>, LibError>,
) -> Result<Range<Data>, LibError> {
    let mut cells = Vec::new();
    let (mut first, mut last) = ((u32::MAX, u32::MAX), (0_u32, 0_u32));
    while let Some(cell) = next()? {
        if matches!(cell.get_value(), DataRef::Empty) {
            continue;
        }
        let (row, column) = cell.get_position();
        first = (first.0.min(row), first.1.min(column));
        last = (last.0.max(row), last.1.max(column));
        let span = (u64::from(last.0 - first.0) + 1) * (u64::from(last.1 - first.1) + 1);
        if span > MAX_SHEET_CELLS {
            return Err(LibError::new(format!(
                "Sheet {name} spans more than {MAX_SHEET_CELLS} cells, from row {} column {} to row {} column {}",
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
                excel_timestamp(stamp.as_f64(), zone).unwrap_or(Value::F64(stamp.as_f64()))
            }
        }
        Data::DateTimeIso(text) | Data::DurationIso(text) => Value::string(text),
    }
}

/// An Excel serial date (days since 1899-12-30) as a time stamp of that wall time in `zone`.
#[allow(clippy::cast_possible_truncation)]
fn excel_timestamp(serial: f64, zone: &jiff::tz::TimeZone) -> Option<Value> {
    let millis = (serial * 86_400_000.0).round() as i64;
    let zero = jiff::civil::date(1899, 12, 30).at(0, 0, 0, 0);
    let civil = zero.checked_add(jiff::Span::new().milliseconds(millis)).ok()?;
    let stamp = civil.to_zoned_datetime(zone.clone()).ok()?.timestamp();
    Some(Value::Timestamp(stamp))
}

/// Visit the non-empty cells of sheet `name` in row order until `visit` returns false. An xlsx or xlsb sheet is read
/// cell by cell, so a visit that stops early reads no more of it; an xls or ods sheet is read whole first.
fn visit_cells(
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

/// A cell as a preview shows it: [`cell_value`], with a date as its text in `zone` (the time left off at midnight).
fn preview_cell(cell: &Data, zone: &jiff::tz::TimeZone) -> Value {
    match cell_value(cell, zone) {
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

/// Refuse a zipped workbook whose parts expand past `limit` bytes together, by inflating each (the sizes a zip
/// declares may be false), before a reader parses it. Whatever the zip reader opens is checked, and one with bytes in
/// front of it (which the readers open too) is refused; a file it does not open passes, for its reader to judge.
///
/// # Errors
///
/// When the parts expand past `limit`, the zip has bytes in front of it, or a part does not read.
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

fn open_book(bytes: &[u8]) -> Result<Sheets<Cursor<Vec<u8>>>, LibError> {
    check_expanded_size(bytes, MAX_EXPANDED_BYTES)?;
    calamine::open_workbook_auto_from_rs(Cursor::new(bytes.to_vec()))
        .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))
}

/// The first rows of one sheet, for a preview.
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
    let mut book = open_book(bytes)?;
    let names = book.sheet_names();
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

/// The text of every sheet, for search: each sheet's name on a line, then its rows, the cells of a row separated by a
/// tab. At most `max_chars` characters; reading stops there.
///
/// # Errors
///
/// Returns an error when the bytes are not a spreadsheet calamine reads. A sheet that cannot be read is logged and
/// left out.
pub(crate) fn sheet_text(bytes: &[u8], max_chars: usize) -> Result<String, LibError> {
    let mut book = open_book(bytes)?;
    let zone = crate::l10n::time_zone();
    let mut text = String::new();
    let mut chars = 0;
    for name in book.sheet_names() {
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

    /// An xls or ods sheet, which calamine reads whole, is held to the same cell cap as an xlsx one after it is read.
    #[test]
    fn a_whole_read_sheet_past_the_cell_cap_is_refused() {
        // an xls sheet at its largest: 65,536 rows by 256 columns
        let refused = super::span_refusal("Huge", (65_536, 256)).expect("past the cap");
        assert!(refused.to_string().contains("Sheet Huge spans more than"), "{refused}");
        assert!(super::span_refusal("Small", (1_000, 26)).is_none());
        assert!(super::span_refusal("Empty", (0, 0)).is_none());
    }

    #[test]
    fn whole_numbers_are_longs_and_dates_are_time_stamps() {
        let zone = jiff::tz::TimeZone::UTC;
        assert_eq!(cell_value(&Data::Float(3.0), &zone), Value::I64(3));
        assert_eq!(cell_value(&Data::Float(2.5), &zone), Value::F64(2.5));
        assert_eq!(cell_value(&Data::Empty, &zone), Value::Null);
        let stamp = excel_timestamp(45352.5, &zone).unwrap();
        assert_eq!(stamp, Value::Timestamp("2024-03-01T12:00:00Z".parse().unwrap()));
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
            book.end_row();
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
}
