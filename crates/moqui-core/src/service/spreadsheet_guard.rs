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

//! What a spreadsheet must pass before calamine opens it, so a small file cannot make it build gigabytes (Big-Reviews1
//! 6.6, review).
//!
//! calamine reads an xlsx or xlsb sheet when it is asked for, and [`super::bounded_range`] and the visits hold it cell by
//! cell. It reads an ods or an xls book whole when it opens, before any limit of ours applies:
//!
//! - An ods row or cell says how many times it repeats (`table:number-rows-repeated`, `number-columns-repeated`), and
//!   calamine makes each copy, up to 100 million cells, with a second grid of formula text; a `text:s` adds the spaces
//!   its `text:c` asks for. So `content.xml` is read first, as calamine will read it, and the book is refused when the
//!   cells or the text calamine would make pass [`MAX_BOOK_CELLS`] or [`MAX_BOOK_TEXT`].
//! - An xls (an OLE compound file of BIFF records) copies a shared string, up to 65,535 characters, into each of the
//!   14-byte records that names it, decodes a shared formula again for each of its cells, and makes each sheet a dense
//!   grid from its first cell to its last. Bounding those would mean reading the compound file and every record kind
//!   calamine reads, so an xls is refused: it is to be saved as xlsx or ods.
//!
//! A zip is first held to [`super::MAX_EXPANDED_BYTES`] by [`super::check_expanded_size`].

use std::io::{BufReader, Cursor};

use moqui_lib::error::Error as LibError;
use quick_xml::events::{BytesStart, Event};

/// The most cells calamine may make for a book it reads whole (an ods): those it reads, and the dense grid of each sheet
/// from its first value to its last. The same as one xlsx sheet's area ([`super::MAX_SHEET_CELLS`]).
pub const MAX_BOOK_CELLS: u64 = super::MAX_SHEET_CELLS;

/// The most characters of text, values and formulas, that calamine may copy for a book it reads whole, every repeated
/// copy counted.
pub const MAX_BOOK_TEXT: u64 = super::MAX_EXPANDED_BYTES;

/// The first bytes of an OLE compound file, which an xls is.
const COMPOUND_FILE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// calamine's caps on an ods sheet: the rows a table's repeats reach, the cells one row's repeats reach.
const ODS_MAX_ROWS: u64 = 1_048_576;
const ODS_MAX_COLUMNS: u64 = 16_384;

/// Refuse bytes that calamine would open into more than the limits allow; pass anything else, for calamine to judge.
///
/// # Errors
///
/// When a zip expands too far or has bytes in front of it, the bytes are an xls, or an ods would make more cells or text
/// than the limits.
pub fn check_book(bytes: &[u8]) -> Result<(), LibError> {
    check_book_within(bytes, super::expanded_limit(), MAX_BOOK_CELLS, MAX_BOOK_TEXT)
}

fn check_book_within(bytes: &[u8], expanded: u64, cells: u64, text: u64) -> Result<(), LibError> {
    if bytes.starts_with(&COMPOUND_FILE) {
        return Err(LibError::new(
            "An xls spreadsheet (Excel 97-2003) is not read here: save it as xlsx or ods",
        ));
    }
    super::check_expanded_size(bytes, expanded)?;
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(());
    };
    let Ok(content) = archive.by_name("content.xml") else {
        return Ok(());
    };
    OdsScan::new(cells, text).scan(BufReader::new(content))
}

/// The count of what calamine makes of an ods `content.xml`, as `ods.rs` (`read_table`, `read_row`, `get_range`,
/// `get_datatype`) reads it. Where this cannot say exactly it counts more, never less.
struct OdsScan {
    max_cells: u64,
    max_text: u64,
    cells: u64,
    text: u64,
}

/// A table as it is read: what its dense grid will hold.
#[derive(Default)]
struct Table {
    rows: u64,
    seen_value: bool,
    empty_rows: u64,
    grid_rows: u64,
    left: u64,
    right: u64,
}

/// A row as it is read: the cells calamine keeps of it, and where its values are.
#[derive(Default)]
struct Row {
    kept: u64,
    pending_empty: u64,
    text: u64,
    left: Option<u64>,
    right: u64,
}

fn attribute(element: &BytesStart<'_>, name: &str) -> Option<String> {
    element
        .try_get_attribute(name)
        .ok()
        .flatten()
        .map(|found| found.value.into_owned())
}

fn count(element: &BytesStart<'_>, name: &str) -> u64 {
    attribute(element, name)
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(1)
}

/// A content.xml this read cannot follow is refused: it is not read past what was counted.
fn unreadable(err: &quick_xml::Error) -> LibError {
    LibError::new(format!("Could not read spreadsheet: its content.xml: {err}"))
}

fn is_cell(element: &BytesStart<'_>) -> bool {
    matches!(element.name().as_ref(), "table:table-cell" | "table:covered-table-cell")
}

impl OdsScan {
    fn new(max_cells: u64, max_text: u64) -> Self {
        Self {
            max_cells,
            max_text,
            cells: 0,
            text: 0,
        }
    }

    fn refused(&self) -> Option<LibError> {
        self.refused_with(0)
    }

    /// The refusal of the counts so far with `grid` more cells, else none.
    fn refused_with(&self, grid: u64) -> Option<LibError> {
        if self.cells.saturating_add(grid) > self.max_cells {
            Some(LibError::new(format!(
                "The spreadsheet would make more than {} cells (its repeated rows and columns counted)",
                self.max_cells
            )))
        } else if self.text > self.max_text {
            Some(LibError::new(format!(
                "The spreadsheet would make more than {} MiB of text (its repeated cells counted)",
                self.max_text / (1024 * 1024)
            )))
        } else {
            None
        }
    }

    fn scan(mut self, content: impl std::io::BufRead) -> Result<(), LibError> {
        let mut reader = quick_xml::Reader::from_reader(content);
        let config = reader.config_mut();
        // as calamine reads it, so neither reads what the other does not
        config.check_end_names = false;
        config.trim_text(false);
        config.check_comments = false;
        config.expand_empty_elements = true;
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(element)) if element.name().as_ref() == "table:table" => {
                    if attribute(&element, "table:name").is_some() {
                        self.table(&mut reader)?;
                    }
                }
                Ok(Event::Eof) => return Ok(()),
                Err(err) => return Err(unreadable(&err)),
                Ok(_) => {}
            }
            buf.clear();
        }
    }

    fn table<R: std::io::BufRead>(&mut self, reader: &mut quick_xml::Reader<R>) -> Result<(), LibError> {
        let mut table = Table {
            left: u64::MAX,
            ..Table::default()
        };
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(element)) if element.name().as_ref() == "table:table-row" => {
                    let repeat = count(&element, "table:number-rows-repeated").min(ODS_MAX_ROWS - table.rows);
                    table.rows += repeat;
                    let row = self.row(reader)?;
                    // calamine keeps each row element once, for its data and again for its formulas
                    self.cells = self.cells.saturating_add(row.kept);
                    self.text = self.text.saturating_add(row.text);
                    if let Some(left) = row.left {
                        if table.seen_value {
                            table.grid_rows = table.grid_rows.saturating_add(table.empty_rows);
                        }
                        table.empty_rows = 0;
                        table.seen_value = true;
                        table.grid_rows = table.grid_rows.saturating_add(repeat);
                        table.left = table.left.min(left);
                        table.right = table.right.max(row.right);
                        // each copy of the row copies its text
                        self.text = self.text.saturating_add(row.text.saturating_mul(repeat));
                    } else if table.seen_value {
                        table.empty_rows = table.empty_rows.saturating_add(repeat);
                    }
                    let grid = if table.seen_value {
                        table.grid_rows.saturating_mul(table.right - table.left + 1)
                    } else {
                        0
                    };
                    if let Some(refused) = self.refused_with(grid) {
                        return Err(refused);
                    }
                }
                Ok(Event::End(element)) if element.name().as_ref() == "table:table" => break,
                Ok(Event::Eof) => break,
                Err(err) => return Err(unreadable(&err)),
                Ok(_) => {}
            }
            buf.clear();
        }
        if table.seen_value {
            let grid = table.grid_rows.saturating_mul(table.right - table.left + 1);
            self.cells = self.cells.saturating_add(grid);
        }
        self.refused().map_or(Ok(()), Err)
    }

    fn row<R: std::io::BufRead>(&mut self, reader: &mut quick_xml::Reader<R>) -> Result<Row, LibError> {
        let mut row = Row::default();
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(element)) if is_cell(&element) => {
                    let repeats = count(&element, "table:number-columns-repeated");
                    // a value or a formula: calamine keeps the cell; with none it is empty
                    let valued = [
                        "office:value-type",
                        "office:value",
                        "office:string-value",
                        "office:date-value",
                        "office:time-value",
                        "office:boolean-value",
                        "table:formula",
                    ]
                    .iter()
                    .any(|name| attribute(&element, name).is_some());
                    let attributes: u64 = [
                        "office:string-value",
                        "office:date-value",
                        "office:time-value",
                        "table:formula",
                    ]
                    .iter()
                    .filter_map(|name| attribute(&element, name))
                    .map(|value| value.len() as u64)
                    .sum();
                    let content = cell_text(reader)?;
                    // the empty cells before this one are kept now
                    row.kept += row.pending_empty.min(ODS_MAX_COLUMNS - row.kept);
                    row.pending_empty = 0;
                    let repeats = repeats.min(ODS_MAX_COLUMNS - row.kept);
                    if valued {
                        if repeats > 0 {
                            row.left.get_or_insert(row.kept);
                            row.right = row.kept + repeats - 1;
                        }
                        row.kept += repeats;
                        row.text = row
                            .text
                            .saturating_add(attributes.saturating_add(content).saturating_mul(repeats));
                    } else {
                        row.pending_empty = repeats;
                    }
                }
                Ok(Event::End(element)) if element.name().as_ref() == "table:table-row" => return Ok(row),
                Ok(Event::Eof) => return Ok(row),
                Err(err) => return Err(unreadable(&err)),
                Ok(_) => {}
            }
            buf.clear();
        }
    }
}

/// The most characters calamine may make of a cell's content, read to the cell's end: its text, a space for each a
/// `text:s` asks for, and one for each paragraph, tab, line break or entity.
fn cell_text<R: std::io::BufRead>(reader: &mut quick_xml::Reader<R>) -> Result<u64, LibError> {
    let mut length: u64 = 0;
    let mut depth = 1_u32;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) => {
                depth += 1;
                length = length.saturating_add(match element.name().as_ref() {
                    "text:s" => count(&element, "text:c"),
                    _ => 1,
                });
            }
            Ok(Event::End(_)) => {
                depth -= 1;
                if depth == 0 {
                    return Ok(length);
                }
            }
            Ok(Event::Text(text)) => length = length.saturating_add(text.len() as u64),
            Ok(Event::CData(text)) => length = length.saturating_add(text.len() as u64),
            Ok(Event::GeneralRef(_)) => length = length.saturating_add(4),
            Ok(Event::Eof) => return Ok(length),
            Err(err) => return Err(unreadable(&err)),
            Ok(_) => {}
        }
        buf.clear();
    }
}
