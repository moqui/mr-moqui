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

//! The engine work of a CalcGrid workbook (plans/archive/IronCalc-DB.md, Architecture and Phase 0 results), with no
//! ExecutionContext: a data sheet filled with rows ([`fill`]), the stored form of a workbook ([`stored_form`]) and what
//! a view needs of its sheets ([`layout`]).
//!
//! A data sheet is a header row of column names and a row for each record, declared as an Excel table so a formula may
//! name its columns (`Orders[amount]`). The engine turns such a name into a fixed range when the formula is typed, so
//! the ranges are kept right by the engine's own row insertion: the stored form keeps two empty data rows (2 and 3)
//! under the header, a fill inserts the rows it needs between them, and the stored form deletes them again. The stored
//! form has no row of data, no value computed from one, and none of the data's texts in the workbook's shared strings.

use std::collections::HashMap;
use std::time::Duration;

use moqui_core::context::Error;
use moqui_core::workbook::ironcalc::base::expressions::lexer::util::get_tokens;
use moqui_core::workbook::ironcalc::base::expressions::token::TokenType;
use moqui_core::workbook::ironcalc::base::formatter::dates::from_ironcalc_serial;
use moqui_core::workbook::ironcalc::base::number_format::{get_new_num_fmt_index, get_num_fmt};
use moqui_core::workbook::ironcalc::base::types::{
    Alignment, Cell, DateSystem, HorizontalAlignment, NumFmt, Style, Table, TableColumn, TableStyleInfo,
    VerticalAlignment, Workbook,
};
use moqui_core::workbook::ironcalc::base::{Model, UserModel};
use serde_json::{json, Value as Json};

/// The data rows a stored data sheet keeps, empty, so ranges over the data have rows to stretch from.
pub const STUB_ROWS: i32 = 2;
/// A character and a cell's padding in pixels, for a fitted column, and the limits of one.
const FIT_CHAR: f64 = 7.5;
const FIT_PAD: f64 = 16.0;
const FIT_MIN: f64 = 50.0;
const FIT_MAX: f64 = 360.0;

/// A cell of a data sheet. A date, a time and a time stamp are Excel serial numbers, shown by their formats: a date's
/// counted from 1899-12-30, which a fill writes in the workbook's own date system.
#[derive(Clone, Debug, PartialEq)]
pub enum CellData {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    Date(f64),
    Time(f64),
    DateTime(f64),
}

/// The rows of one data sheet, as its source gave them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetRows {
    /// The sheet's name in the workbook.
    pub name: String,
    /// The header row: the columns' names.
    pub columns: Vec<String>,
    pub rows: Vec<Vec<CellData>>,
    /// The source had more rows than the sheet takes.
    pub truncated: bool,
}

fn engine(message: String) -> Error {
    Error::new(format!("Spreadsheet engine: {message}"))
}

/// A new workbook with one empty sheet named `sheet`.
///
/// # Errors
///
/// Returns the engine's error for a sheet name it refuses.
pub fn new_model(sheet: &str) -> Result<Model<'static>, Error> {
    let mut model = Model::new_empty("workbook", "en", "UTC", "en").map_err(engine)?;
    model.rename_sheet_by_index(0, sheet).map_err(engine)?;
    Ok(model)
}

/// The model of a new document over the data sheet `data`: that sheet, whose rows are the database's and are not typed
/// in, and an empty one beside it to type in, so a new document is a workbook its author can write in at once.
///
/// # Errors
///
/// Returns the engine's error for a name a sheet cannot have.
pub fn new_document(data: &str) -> Result<Model<'static>, Error> {
    let mut model = new_model(data)?;
    let own = if data.eq_ignore_ascii_case("Sheet1") {
        "Sheet2"
    } else {
        "Sheet1"
    };
    model.add_sheet(own).map_err(engine)?;
    Ok(model)
}

/// The model of a stored workbook ([`stored_form`]), its conditional formats not drawn before it is calculated.
///
/// # Errors
///
/// Returns the engine's error for bytes that are not one.
pub fn open_stored(bytes: &[u8]) -> Result<Model<'static>, Error> {
    moqui_core::workbook::model_of_bytes(bytes)
}

fn sheet_index(model: &Model<'_>, name: &str) -> Option<u32> {
    model
        .workbook
        .get_worksheet_names()
        .iter()
        .position(|found| found.eq_ignore_ascii_case(name))
        .and_then(|index| u32::try_from(index).ok())
}

/// The table name of a data sheet: its name as an identifier, which a formula's `Name[column]` takes, with `_` before
/// it when the engine's lexer would not read it as a table's (a cell's name such as `Q1`, `FY2026` or `R1C1`, `TRUE`,
/// a name that starts with a digit or a letter other than A to Z). The layout gives it to the views (`table`).
#[must_use]
pub fn table_name(sheet: &str) -> String {
    let name: String = sheet
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { '_' })
        .collect();
    if names_a_table(&name) {
        name
    } else {
        format!("_{name}")
    }
}

/// The table names of the data sheets `sheets`, in the document's order: each one's [`table_name`], and one an
/// earlier data sheet took (`Q1` and `_Q1`, `a b` and `a_b`) with `_2`, `_3` after it, so each data sheet has its own
/// and every room names them alike.
#[must_use]
pub fn table_names<S: AsRef<str>>(sheets: &[S]) -> Vec<String> {
    let mut names: Vec<String> = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let base = table_name(sheet.as_ref());
        let mut name = base.clone();
        let mut next = 2;
        while names.iter().any(|taken| taken.to_lowercase() == name.to_lowercase()) {
            name = format!("{base}_{next}");
            next += 1;
        }
        names.push(name);
    }
    names
}

/// The table name of the data sheet `sheet` among the data sheets `sheets` ([`table_names`]); its own
/// [`table_name`] when it is not one of them.
#[must_use]
pub fn table_name_among<S: AsRef<str>>(sheets: &[S], sheet: &str) -> String {
    sheets
        .iter()
        .position(|found| found.as_ref().eq_ignore_ascii_case(sheet))
        .and_then(|at| table_names(sheets).into_iter().nth(at))
        .unwrap_or_else(|| table_name(sheet))
}

/// Whether the engine's lexer reads `name[x]` as a structured reference of the table `name`.
pub(crate) fn names_a_table(name: &str) -> bool {
    reads_as_table(&format!("{name}[x]"), name)
}

/// Whether the engine's lexer reads `reference` as one structured reference, of the table `name`.
pub(crate) fn reads_as_table(reference: &str, name: &str) -> bool {
    match get_tokens(reference).as_slice() {
        [only] => matches!(&only.token, TokenType::StructuredReference { table_name, .. } if table_name == name),
        _ => false,
    }
}

fn column_letters(column: i32) -> String {
    moqui_core::workbook::ironcalc::base::expressions::utils::number_to_column(column)
        .unwrap_or_else(|| "A".to_string())
}

/// The table `name` over a data sheet of `rows` data rows (never fewer than the stub's).
fn table(name: &str, sheet: &str, columns: &[String], rows: i32) -> Table {
    let last = column_letters(i32::try_from(columns.len().max(1)).unwrap_or(1));
    let name = name.to_string();
    Table {
        name: name.clone(),
        display_name: name,
        sheet_name: sheet.to_string(),
        reference: format!("A1:{last}{}", rows.max(STUB_ROWS) + 1),
        totals_row_count: 0,
        header_row_count: 1,
        header_row_dxf_id: None,
        data_dxf_id: None,
        totals_row_dxf_id: None,
        columns: columns
            .iter()
            .enumerate()
            .map(|(index, name)| TableColumn {
                id: u32::try_from(index + 1).unwrap_or(u32::MAX),
                name: name.clone(),
                ..TableColumn::default()
            })
            .collect(),
        style_info: TableStyleInfo {
            name: None,
            show_first_column: false,
            show_last_column: false,
            show_row_stripes: false,
            show_column_stripes: false,
        },
        has_filters: false,
    }
}

/// The style indexes a fill writes with, found or made in the workbook.
struct Styles {
    /// A text, a number and a boolean: the plain style, never the workbook's style 0, which an overlay's author could
    /// make one that hides or alters every data cell (a `;;;` format, a white font).
    plain: i32,
    header: i32,
    date: i32,
    time: i32,
    date_time: i32,
    /// The workbook's date system: a date's serial is written in it (an Excel for Mac workbook counts from 1904).
    dates: DateSystem,
}

impl Styles {
    /// The styles of a plain cell, a header, a date, a time and a time stamp.
    fn specs() -> [Style; 5] {
        let mut header = Style::default();
        header.font.b = true;
        let format = |format: &str| Style {
            num_fmt: format.to_string(),
            alignment: Some(Alignment {
                horizontal: HorizontalAlignment::Left,
                vertical: VerticalAlignment::Bottom,
                wrap_text: false,
            }),
            ..Style::default()
        };
        [
            Style::default(),
            header,
            format("yyyy-mm-dd"),
            format("hh:mm:ss"),
            format("yyyy-mm-dd hh:mm:ss"),
        ]
    }

    fn of(workbook: &mut Workbook) -> Self {
        sound_num_fmts(&mut workbook.styles.num_fmts);
        let [plain, header, date, time, date_time] = Self::specs().map(|style| {
            let styles = &mut workbook.styles;
            let index = styles
                .get_style_index(&style)
                .unwrap_or_else(|| styles.create_new_style(&style));
            // the format its number format id stands for is the spec's, whatever the workbook's own formats say
            let at = usize::try_from(index).unwrap_or(usize::MAX);
            let shown = styles
                .cell_xfs
                .get(at)
                .map(|xf| get_num_fmt(xf.num_fmt_id, &styles.num_fmts));
            if shown.as_deref() == Some(style.num_fmt.as_str()) {
                return index;
            }
            let num_fmt_id = get_new_num_fmt_index(&styles.num_fmts);
            styles.num_fmts.push(NumFmt {
                num_fmt_id,
                format_code: style.num_fmt.clone(),
            });
            let Some(mut xf) = styles.cell_xfs.get(at).cloned() else {
                return index;
            };
            xf.num_fmt_id = num_fmt_id;
            styles.cell_xfs.push(xf);
            i32::try_from(styles.cell_xfs.len() - 1).unwrap_or(index)
        });
        Self {
            plain,
            header,
            date,
            time,
            date_time,
            dates: workbook.settings.date_system,
        }
    }

    /// The styles a fill made, if the workbook has them all.
    fn found(workbook: &Workbook) -> Option<Self> {
        let [plain, header, date, time, date_time] = Self::specs().map(|style| workbook.styles.get_style_index(&style));
        Some(Self {
            plain: plain?,
            header: header?,
            date: date?,
            time: time?,
            date_time: date_time?,
            dates: workbook.settings.date_system,
        })
    }
}

/// A workbook's own number formats made sound: an id given twice keeps its first format, and a built-in id (below the
/// engine's first custom one) keeps the built-in format. The engine reads a workbook's format before its built-in
/// one, so an overlay that gave id 0 (`general`) the format `;;;`, or an id twice, would draw the plain and date
/// styles of the data cells as that (plans/archive/IronCalc-DB2.md CG4 review).
pub(crate) fn sound_num_fmts(num_fmts: &mut Vec<NumFmt>) {
    let first_custom = get_new_num_fmt_index(&[]);
    let mut seen = std::collections::HashSet::new();
    num_fmts.retain(|num_fmt| {
        seen.insert(num_fmt.num_fmt_id)
            && (num_fmt.num_fmt_id >= first_custom || num_fmt.format_code == get_num_fmt(num_fmt.num_fmt_id, &[]))
    });
}

/// The cells of a data row, with their column, and how wide each column shows (`widths`, in characters, grown).
fn row_cells(
    cells: &[CellData],
    styles: &Styles,
    shared: &mut impl FnMut(&str) -> i32,
    widths: &mut [usize],
) -> Vec<(i32, Cell)> {
    cells
        .iter()
        .enumerate()
        .filter_map(|(column, cell)| {
            let (made, shown) = match cell {
                CellData::Empty => return None,
                CellData::Text(text) => (
                    Cell::SharedString {
                        si: shared(text),
                        s: styles.plain,
                    },
                    text.chars().count(),
                ),
                CellData::Number(number) => (
                    Cell::NumberCell {
                        v: *number,
                        s: styles.plain,
                    },
                    10,
                ),
                CellData::Bool(flag) => (
                    Cell::BooleanCell {
                        v: *flag,
                        s: styles.plain,
                    },
                    5,
                ),
                CellData::Date(number) => (
                    Cell::NumberCell {
                        v: from_ironcalc_serial(*number, styles.dates),
                        s: styles.date,
                    },
                    10,
                ),
                CellData::Time(number) => (
                    Cell::NumberCell {
                        v: *number,
                        s: styles.time,
                    },
                    8,
                ),
                CellData::DateTime(number) => (
                    Cell::NumberCell {
                        v: from_ironcalc_serial(*number, styles.dates),
                        s: styles.date_time,
                    },
                    19,
                ),
            };
            if let Some(width) = widths.get_mut(column) {
                *width = (*width).max(shown);
            }
            Some((i32::try_from(column + 1).unwrap_or(i32::MAX), made))
        })
        .collect()
}

/// Replace the rows of each data sheet of an open workbook with `sheets`' rows, in place, when that can be done: each
/// sheet is there, with the columns it has now and the styles a fill made, and has as many rows as before (the caller
/// sees to that, so nothing moves and only what reads the rows needs evaluating). Gives false, having changed nothing,
/// when it cannot be done: the workbook is then made again ([`fill`]).
///
/// # Errors
///
/// Returns the engine's error.
pub fn refill(model: &mut UserModel<'static>, sheets: &[SheetRows]) -> Result<bool, Error> {
    let Some(styles) = Styles::found(&model.get_model().workbook) else {
        return Ok(false);
    };
    let mut indexes = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let Some(index) = sheet_index(model.get_model(), &sheet.name) else {
            return Ok(false);
        };
        let columns = i32::try_from(sheet.columns.len()).unwrap_or(i32::MAX);
        let header_is = |column: i32, expected: &str| {
            model
                .get_model()
                .get_formatted_cell_value(index, 1, column)
                .is_ok_and(|text| text == expected)
        };
        let same_header = sheet
            .columns
            .iter()
            .enumerate()
            .all(|(at, name)| header_is(i32::try_from(at + 1).unwrap_or(i32::MAX), name))
            && header_is(columns + 1, "");
        if !same_header {
            return Ok(false);
        }
        indexes.push(index);
    }
    for (sheet, index) in sheets.iter().zip(indexes) {
        let mut widths = vec![0; sheet.columns.len()];
        let rows: Vec<Vec<(i32, Cell)>> = sheet
            .rows
            .iter()
            .map(|cells| {
                row_cells(
                    cells,
                    &styles,
                    &mut |text| model.intern_shared_string(text),
                    &mut widths,
                )
            })
            .collect();
        let count = i32::try_from(sheet.rows.len()).map_err(|_| Error::new("Too many rows for a sheet"))?;
        model
            .replace_rows(index, 2, count.max(STUB_ROWS), rows)
            .map_err(engine)?;
    }
    Ok(true)
}

/// Fill each data sheet of `model` with its rows, adding a sheet the workbook does not have, and give the model made
/// again over the filled workbook, not yet evaluated. A sheet the workbook has is in the stored form: its header and
/// [`STUB_ROWS`] empty rows, with the workbook's formulas over them.
///
/// # Errors
///
/// Returns the engine's error: a sheet name it refuses, or rows that would break an array formula.
pub fn fill(mut model: Model<'static>, sheets: &[SheetRows]) -> Result<Model<'static>, Error> {
    // the engine's own steps first, while its caches match the workbook: new sheets, and the rows that stretch ranges
    let mut indexes = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let rows = i32::try_from(sheet.rows.len()).map_err(|_| Error::new("Too many rows for a sheet"))?;
        let index = match sheet_index(&model, &sheet.name) {
            Some(index) => {
                if rows > STUB_ROWS {
                    model
                        .insert_rows(index, STUB_ROWS + 1, rows - STUB_ROWS)
                        .map_err(engine)?;
                }
                index
            }
            None => {
                if let Err(refused) = model.add_sheet(&sheet.name) {
                    // a sheet the engine takes for the same name (in capitals beyond ASCII, which a saved overlay
                    // may hold) is renamed aside, so the data sheet is added and the document opens
                    let names: Vec<String> = sheets.iter().map(|sheet| sheet.name.clone()).collect();
                    let clashing = model
                        .workbook
                        .get_worksheet_names()
                        .iter()
                        .position(|name| name.to_uppercase() == sheet.name.to_uppercase())
                        .and_then(|at| u32::try_from(at).ok());
                    let aside = clashing.and_then(|at| crate::upload::rename_aside(&mut model, at, &names));
                    if aside.is_none() {
                        return Err(engine(refused));
                    }
                    tracing::warn!(sheet = %sheet.name, renamed = ?aside, "A sheet in the place of a data sheet is renamed aside");
                    model.add_sheet(&sheet.name).map_err(engine)?;
                }
                sheet_index(&model, &sheet.name).ok_or_else(|| Error::new("The sheet was not added"))?
            }
        };
        indexes.push((index, rows));
    }
    let mut workbook = model.workbook;
    let styles = Styles::of(&mut workbook);
    let mut strings: HashMap<String, i32> = HashMap::new();
    for (index, text) in workbook.shared_strings.iter().enumerate() {
        strings
            .entry(text.clone())
            .or_insert(i32::try_from(index).unwrap_or(i32::MAX));
    }
    let tables = table_names(&sheets.iter().map(|sheet| sheet.name.as_str()).collect::<Vec<_>>());
    for ((sheet, (index, rows)), table_name) in sheets.iter().zip(indexes).zip(tables) {
        let mut shared = |text: &str, all: &mut Vec<String>| -> i32 {
            if let Some(found) = strings.get(text) {
                return *found;
            }
            let made = i32::try_from(all.len()).unwrap_or(i32::MAX);
            all.push(text.to_string());
            strings.insert(text.to_string(), made);
            made
        };
        let mut all = std::mem::take(&mut workbook.shared_strings);
        let worksheet = workbook
            .worksheets
            .get_mut(index as usize)
            .ok_or_else(|| Error::new("The sheet is not in the workbook"))?;
        let mut widths: Vec<usize> = sheet.columns.iter().map(|name| name.chars().count()).collect();
        let header: Vec<(i32, Cell)> = sheet
            .columns
            .iter()
            .enumerate()
            .map(|(column, name)| {
                (
                    i32::try_from(column + 1).unwrap_or(i32::MAX),
                    Cell::SharedString {
                        si: shared(name, &mut all),
                        s: styles.header,
                    },
                )
            })
            .collect();
        worksheet.sheet_data.set_row(1, header);
        for (row, cells) in sheet.rows.iter().enumerate() {
            let written = row_cells(cells, &styles, &mut |text| shared(text, &mut all), &mut widths);
            worksheet
                .sheet_data
                .set_row(i32::try_from(row + 2).unwrap_or(i32::MAX), written);
        }
        worksheet.set_frozen_rows(1).map_err(engine)?;
        for (column, chars) in widths.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let pixels = (*chars as f64 * FIT_CHAR + FIT_PAD).clamp(FIT_MIN, FIT_MAX);
            worksheet
                .set_column_width(i32::try_from(column + 1).unwrap_or(i32::MAX), pixels)
                .map_err(engine)?;
        }
        workbook.shared_strings = all;
        let name = worksheet_name(&workbook, index);
        workbook
            .tables
            .insert(table_name.clone(), table(&table_name, &name, &sheet.columns, rows));
    }
    moqui_core::workbook::model_of(workbook)
}

fn worksheet_name(workbook: &Workbook, index: u32) -> String {
    workbook
        .worksheets
        .get(index as usize)
        .map(|sheet| sheet.get_name())
        .unwrap_or_default()
}

/// The stored form of a workbook: `model` (as bytes of [`Model::to_bytes`]) with each data sheet (its name and the
/// data rows it holds) cut back to its header and [`STUB_ROWS`] empty rows, the texts only the data used dropped from
/// the shared strings, and every formula evaluated over the empty data, for as long as it takes.
///
/// # Errors
///
/// Returns the engine's error.
pub fn stored_form(bytes: &[u8], data: &[(String, usize)]) -> Result<Vec<u8>, Error> {
    stored_form_within(bytes, data, None)
}

/// [`stored_form`], its evaluation held to `limit` (a room's `calc@max-ms`): past it the formulas not done hold
/// `#CALC!`.
///
/// # Errors
///
/// Returns the engine's error.
pub fn stored_form_within(bytes: &[u8], data: &[(String, usize)], limit: Option<Duration>) -> Result<Vec<u8>, Error> {
    let mut model = moqui_core::workbook::model_of_bytes(bytes)?;
    let mut emptied = Vec::new();
    let tables = table_names(&data.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>());
    for ((name, rows), table_name) in data.iter().zip(tables) {
        let Some(index) = sheet_index(&model, name) else {
            continue;
        };
        let rows = i32::try_from(*rows).map_err(|_| Error::new("Too many rows for a sheet"))?;
        if rows > STUB_ROWS {
            model
                .delete_rows(index, STUB_ROWS + 1, rows - STUB_ROWS)
                .map_err(engine)?;
        }
        emptied.push((index, table_name));
    }
    let mut workbook = model.workbook;
    for (index, table_name) in &emptied {
        let Some(worksheet) = workbook.worksheets.get_mut(*index as usize) else {
            continue;
        };
        for row in 2..=(STUB_ROWS + 1) {
            worksheet.sheet_data.remove_row(row);
        }
        let name = worksheet.get_name();
        if let Some(found) = workbook.tables.get_mut(table_name) {
            let columns: Vec<String> = found.columns.iter().map(|column| column.name.clone()).collect();
            *found = table(table_name, &name, &columns, 0);
        }
    }
    // the shared strings again, from the cells that are left
    let old = std::mem::take(&mut workbook.shared_strings);
    let mut kept: Vec<String> = Vec::new();
    let mut moved: HashMap<i32, i32> = HashMap::new();
    for worksheet in &mut workbook.worksheets {
        let texts: Vec<(i32, i32, i32, i32)> = worksheet
            .sheet_data
            .cells()
            .filter_map(|(row, column, cell)| match cell.as_ref() {
                Cell::SharedString { si, s } => Some((row, column, *si, *s)),
                _ => None,
            })
            .collect();
        for (row, column, si, s) in texts {
            let new = *moved.entry(si).or_insert_with(|| {
                kept.push(
                    usize::try_from(si)
                        .ok()
                        .and_then(|at| old.get(at))
                        .cloned()
                        .unwrap_or_default(),
                );
                i32::try_from(kept.len() - 1).unwrap_or(i32::MAX)
            });
            worksheet
                .sheet_data
                .set_cell(row, column, Cell::SharedString { si: new, s });
        }
    }
    workbook.shared_strings = kept;
    let mut model = moqui_core::workbook::model_of(workbook)?;
    model.set_evaluation_time_limit(limit);
    model.evaluate();
    Ok(model.to_bytes())
}

/// The most rows of a sheet whose own heights a view is sent ([`layout`]); the rows past them are drawn at the default
/// height.
pub const MAX_LAYOUT_HEIGHTS: usize = 5_000;

/// The rows of a sheet with a height of their own, as `[row, pixels]` (plans/archive/IronCalc-DB2.md CG2.3), in row
/// order, at most [`MAX_LAYOUT_HEIGHTS`]. A hidden row is drawn at its height: CalcGrid does not hide rows.
fn row_heights(worksheet: &moqui_core::workbook::ironcalc::base::types::Worksheet) -> Vec<Json> {
    let mut rows: Vec<(i32, f64)> = worksheet
        .rows
        .iter()
        .filter(|row| row.custom_height && row.height > 0.0)
        .map(|row| {
            (
                row.r,
                (row.height * moqui_core::workbook::ironcalc::base::ROW_HEIGHT_FACTOR).round(),
            )
        })
        .collect();
    rows.sort_by_key(|(row, _)| *row);
    rows.into_iter()
        .take(MAX_LAYOUT_HEIGHTS)
        .map(|(row, height)| json!([row, height]))
        .collect()
}

/// What a view needs of each sheet: its name, its used rows and columns, the width of each used column in pixels,
/// the heights of the rows that have their own ([`row_heights`]), the frozen rows and columns, and whether it is one of
/// `data` (a read-only data sheet), with a data sheet's column names (`headers`, its first row).
#[must_use]
pub fn layout(model: &Model<'_>, data: &[(String, usize)]) -> Json {
    let data_names: Vec<&str> = data.iter().map(|(name, _)| name.as_str()).collect();
    let sheets: Vec<Json> = model
        .workbook
        .worksheets
        .iter()
        .enumerate()
        .map(|(index, worksheet)| {
            let name = worksheet.get_name();
            let dimension = worksheet.dimension();
            let widths: Vec<f64> = (1..=dimension.max_column.max(1))
                .map(|column| worksheet.get_column_width(column).unwrap_or(90.0).round())
                .collect();
            let rows = data
                .iter()
                .find(|(found, _)| found.eq_ignore_ascii_case(&name))
                .map(|(_, rows)| *rows);
            // a data sheet's columns by name, which a reference into it names (`Orders[amount]`)
            let headers: Vec<String> = match (rows, u32::try_from(index)) {
                (Some(_), Ok(sheet)) => (1..=dimension.max_column)
                    .map(|column| model.get_formatted_cell_value(sheet, 1, column).unwrap_or_default())
                    .collect(),
                _ => Vec::new(),
            };
            json!({
                "headers": headers,
                "table": rows.map(|_| table_name_among(&data_names, &name)),
                "index": index,
                "name": name,
                "rows": dimension.max_row.max(1),
                "columns": dimension.max_column.max(1),
                "widths": widths,
                "heights": row_heights(worksheet),
                "frozenRows": worksheet.frozen_rows,
                "frozenColumns": worksheet.frozen_columns,
                "data": rows.is_some(),
                "dataRows": rows,
                "hidden": !matches!(worksheet.state, moqui_core::workbook::ironcalc::base::types::SheetState::Visible),
            })
        })
        .collect();
    Json::Array(sheets)
}

#[cfg(test)]
#[path = "fill_tests.rs"]
mod tests;
