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

//! What a spreadsheet must pass before calamine (or the IronCalc engine) opens it, so a small file cannot make either
//! build gigabytes (Big-Reviews1 6.6, review). It fails closed: what it cannot read as calamine reads it is refused.
//!
//! calamine reads an xlsx or xlsb sheet when it is asked for, and [`super::bounded_range`] and the visits hold it cell by
//! cell; but it reads every style and shared string when the book opens, and it reads an ods or an xls book whole:
//!
//! - **Every part.** A zip is held to [`super::MAX_EXPANDED_BYTES`] ([`super::check_expanded_size`]). Each XML part is
//!   then read, and refused when it does not parse cleanly; the styles (`xf`, `font`, `fill`, `border`, `numFmt`) and
//!   shared strings (`si`, and an xlsb's `BrtSSTItem` records) are counted in all of them, and the book is refused past
//!   [`MAX_STYLES`] of a kind or [`MAX_SHARED_STRINGS`]: a 5-byte `<xf/>` is a style of a couple of hundred bytes.
//! - **An ods.** A row or cell says how many times it repeats (`table:number-rows-repeated`, `number-columns-repeated`),
//!   and calamine makes each copy, with a second grid of formula text; a `text:s` adds the spaces its `text:c` asks for.
//!   So `content.xml` is read as calamine reads it, and the book is refused when the cells calamine would make pass the
//!   caller's cap or their text [`MAX_BOOK_TEXT`]. An attribute quick-xml does not read cleanly, a cell inside a cell, an
//!   end tag that does not match, a number that does not parse, or anything else calamine would not take in a row, is
//!   refused rather than guessed at.
//! - **An xls** (an OLE compound file of BIFF records) copies a shared string, up to 65,535 characters, into each of the
//!   14-byte records that names it, decodes a shared formula again for each of its cells, and makes each sheet a dense
//!   grid from its first cell to its last. Bounding those would mean reading the compound file and every record kind
//!   calamine reads, so an xls is refused: it is to be saved as xlsx or ods.
//!
//! A book is also read only in one of [`BOOK_SLOTS`] at a time across the server ([`book_slot`]).

use std::io::{BufReader, Cursor, Read};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error as LibError;
use moqui_lib::sync::{lock, wait_timeout};
use quick_xml::events::{BytesStart, Event};

/// The most characters of text, values and formulas, that calamine may copy for an ods it reads whole, every repeated
/// copy counted.
pub const MAX_BOOK_TEXT: u64 = super::MAX_EXPANDED_BYTES;

/// The most of each kind of style a book may hold (`xf`, `font`, `fill`, `border`, `numFmt`, counted in all its parts):
/// Excel's own limit is about 64,000 cell formats, with a few cell-style and differential formats besides. A style is a
/// couple of hundred bytes when calamine reads it.
pub const MAX_STYLES: u64 = 100_000;

/// The most shared strings a book may hold.
pub const MAX_SHARED_STRINGS: u64 = 1_048_576;

/// How many books the server reads at once, and how long a read waits for its turn before it is refused.
pub const BOOK_SLOTS: usize = 4;
const SLOT_WAIT: Duration = Duration::from_secs(30);

/// The first bytes of an OLE compound file, which an xls is.
const COMPOUND_FILE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// calamine's caps on an ods sheet: the rows a table's repeats reach, the cells one row's repeats reach.
const ODS_MAX_ROWS: u64 = 1_048_576;
const ODS_MAX_COLUMNS: u64 = 16_384;

/// The style elements counted, by local name.
const STYLE_NAMES: [&str; 5] = ["xf", "font", "fill", "border", "numFmt"];

static SLOTS_IN_USE: Mutex<usize> = Mutex::new(0);
static SLOT_FREED: Condvar = Condvar::new();

/// One of the [`BOOK_SLOTS`] a book is read in; the slot is free again when this drops.
#[derive(Debug)]
pub struct BookSlot(());

impl Drop for BookSlot {
    fn drop(&mut self) {
        let mut used = lock(&SLOTS_IN_USE);
        *used = used.saturating_sub(1);
        SLOT_FREED.notify_one();
    }
}

/// A slot to read a book in, waiting up to 30 seconds while [`BOOK_SLOTS`] other reads hold theirs. A book's cells
/// are a few hundred megabytes at the caps, so a few at once is what one server takes.
///
/// # Errors
///
/// When no slot frees within the wait.
pub fn book_slot() -> Result<BookSlot, LibError> {
    book_slot_within(SLOT_WAIT)
}

/// [`book_slot`], waiting at most `wait`.
pub(super) fn book_slot_within(wait: Duration) -> Result<BookSlot, LibError> {
    let deadline = Instant::now() + wait;
    let mut used = lock(&SLOTS_IN_USE);
    while *used >= BOOK_SLOTS {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(LibError::new(format!(
                "The server is reading {BOOK_SLOTS} other spreadsheets: try again in a moment"
            )));
        }
        used = wait_timeout(&SLOT_FREED, used, left).0;
    }
    *used += 1;
    Ok(BookSlot(()))
}

/// Refuse bytes that calamine (or the engine) would open into more than the limits allow, `cells` the most an ods may
/// make; pass anything else, for the reader to judge.
///
/// # Errors
///
/// When a zip expands too far or has bytes in front of it, a part does not read, the bytes are an xls, the book holds
/// too many styles or shared strings, or an ods would make more cells or text than the limits or cannot be read as
/// calamine reads it.
pub fn check_book(bytes: &[u8], cells: u64) -> Result<(), LibError> {
    if bytes.starts_with(&COMPOUND_FILE) {
        return Err(LibError::new(
            "An xls spreadsheet (Excel 97-2003) is not read here: save it as xlsx or ods",
        ));
    }
    super::check_expanded_size(bytes, super::expanded_limit())?;
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(());
    };
    check_parts(&mut archive)?;
    let Ok(content) = archive.by_name("content.xml") else {
        return Ok(());
    };
    OdsScan::new(cells, MAX_BOOK_TEXT).scan(BufReader::new(content))
}

/// Refuse a book whose XML parts do not read cleanly, or that holds more than [`MAX_STYLES`] of a style or
/// [`MAX_SHARED_STRINGS`]; every XML part and every shared-string part is read, whatever names it.
fn check_parts(archive: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Result<(), LibError> {
    let mut styles = [0_u64; STYLE_NAMES.len()];
    let mut strings = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))?;
        let name = entry.name().map(|name| name.to_ascii_lowercase()).unwrap_or_default();
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let mut reader = quick_xml::Reader::from_reader(BufReader::new(&mut entry));
            let config = reader.config_mut();
            config.check_end_names = true;
            config.expand_empty_elements = true;
            let mut buf = Vec::new();
            loop {
                match reader.read_event_into(&mut buf) {
                    Ok(Event::Start(element)) => {
                        let local = element.local_name();
                        let local = local.as_ref();
                        if local == "si" {
                            strings += 1;
                        } else if let Some(kind) = STYLE_NAMES.iter().position(|style| *style == local) {
                            styles[kind] += 1;
                        }
                    }
                    Ok(Event::Eof) => break,
                    Err(err) => {
                        return Err(LibError::new(format!(
                            "Could not read spreadsheet: its part {name}: {err}"
                        )))
                    }
                    Ok(_) => {}
                }
                buf.clear();
                refuse_counts(&styles, strings)?;
            }
        } else if name.ends_with("sharedstrings.bin") {
            strings = strings.saturating_add(binary_records(&mut entry, 0x0013, &name)?);
            refuse_counts(&styles, strings)?;
        }
    }
    Ok(())
}

fn refuse_counts(styles: &[u64; STYLE_NAMES.len()], strings: u64) -> Result<(), LibError> {
    if let Some(kind) = styles.iter().position(|count| *count > MAX_STYLES) {
        return Err(LibError::new(format!(
            "The spreadsheet has more than {MAX_STYLES} styles ({})",
            STYLE_NAMES[kind]
        )));
    }
    if strings > MAX_SHARED_STRINGS {
        return Err(LibError::new(format!(
            "The spreadsheet has more than {MAX_SHARED_STRINGS} shared strings"
        )));
    }
    Ok(())
}

/// The records of type `kind` in an xlsb part (MS-XLSB 2.1.4: a type of one or two bytes and a size of up to four, each
/// in seven-bit groups, then the body). A part that ends inside a record is refused.
fn binary_records(part: &mut impl Read, kind: u16, name: &str) -> Result<u64, LibError> {
    let broken = || {
        LibError::new(format!(
            "Could not read spreadsheet: its part {name} ends inside a record"
        ))
    };
    let mut reader = BufReader::new(part);
    let mut found = 0_u64;
    loop {
        let Some(first) = read_byte(&mut reader)? else {
            return Ok(found);
        };
        let mut record = u16::from(first & 0x7F);
        if first & 0x80 != 0 {
            let second = read_byte(&mut reader)?.ok_or_else(broken)?;
            record |= u16::from(second & 0x7F) << 7;
        }
        let mut size = 0_u64;
        for group in 0..4 {
            let next = read_byte(&mut reader)?.ok_or_else(broken)?;
            size |= u64::from(next & 0x7F) << (7 * group);
            if next & 0x80 == 0 {
                break;
            }
        }
        if record == kind {
            found += 1;
        }
        let skipped = std::io::copy(&mut (&mut reader).take(size), &mut std::io::sink())
            .map_err(|err| LibError::new(format!("Could not read spreadsheet: {err}")))?;
        if skipped < size {
            return Err(broken());
        }
    }
}

/// The next byte of `reader`, none at its end.
fn read_byte(reader: &mut impl Read) -> Result<Option<u8>, LibError> {
    let mut one = [0_u8; 1];
    match reader.read(&mut one) {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some(one[0])),
        Err(err) => Err(LibError::new(format!("Could not read spreadsheet: {err}"))),
    }
}

/// The count of what calamine makes of an ods `content.xml`, as `ods.rs` (`read_table`, `read_row`, `get_range`,
/// `get_datatype`) reads it. Where this cannot say exactly it counts more, never less; what it cannot read as calamine
/// does, it refuses.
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

/// An element's attributes as calamine's `RawAttrIter` (`attrs.rs`) reads them: a key is everything to the `=`, its
/// end trimmed, and a value what the quotes hold, raw. They are taken only once quick-xml has read every attribute of
/// the element cleanly (no key without a value, no unquoted value, no key twice), so a malformed one that calamine reads
/// past cannot hide one this read would have counted.
fn attributes(element: &BytesStart<'_>) -> Result<Vec<(String, String)>, LibError> {
    let malformed = |err: &dyn std::fmt::Display| {
        LibError::new(format!(
            "Could not read spreadsheet: a malformed attribute in {}: {err}",
            element.name().as_ref()
        ))
    };
    for attribute in element.attributes() {
        attribute.map_err(|err| malformed(&err))?;
    }
    let raw = element.attributes_raw();
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            return Ok(out);
        }
        let start = pos;
        while pos < bytes.len() && bytes[pos] != b'=' {
            pos += 1;
        }
        if pos >= bytes.len() {
            return Err(malformed(&"a key with no value"));
        }
        let key = raw[start..pos].trim_ascii_end().to_string();
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let quote = match bytes.get(pos) {
            Some(quote @ (b'"' | b'\'')) => *quote,
            _ => return Err(malformed(&"a value with no quotes")),
        };
        pos += 1;
        let value_start = pos;
        while pos < bytes.len() && bytes[pos] != quote {
            pos += 1;
        }
        out.push((key, raw[value_start..pos].to_string()));
        if pos < bytes.len() {
            pos += 1;
        }
    }
}

/// The first value of `name`, raw, as calamine's `raw_attr` takes it.
fn value<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// The number `name` holds (1 when it is absent), its entities read as calamine reads them; one that does not parse is
/// refused, as calamine refuses it.
fn count(attributes: &[(String, String)], name: &str) -> Result<u64, LibError> {
    let Some(raw) = value(attributes, name) else {
        return Ok(1);
    };
    quick_xml::escape::unescape(raw)
        .ok()
        .and_then(|number| number.parse::<u64>().ok())
        .ok_or_else(|| LibError::new(format!("Could not read spreadsheet: {name} is not a number: {raw}")))
}

fn is_cell(element: &BytesStart<'_>) -> bool {
    matches!(element.name().as_ref(), "table:table-cell" | "table:covered-table-cell")
}

/// A content.xml this read cannot follow is refused: it is not read past what was counted.
fn unreadable(err: &dyn std::fmt::Display) -> LibError {
    LibError::new(format!("Could not read spreadsheet: its content.xml: {err}"))
}

type Xml<R> = quick_xml::Reader<R>;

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
        // calamine's settings, but an end tag that does not match is refused here
        config.check_end_names = true;
        config.trim_text(false);
        config.check_comments = false;
        config.expand_empty_elements = true;
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(element)) => {
                    let attributes = attributes(&element)?;
                    if element.name().as_ref() == "table:table" && value(&attributes, "table:name").is_some() {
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

    fn table<R: std::io::BufRead>(&mut self, reader: &mut Xml<R>) -> Result<(), LibError> {
        let mut table = Table {
            left: u64::MAX,
            ..Table::default()
        };
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(element)) => {
                    let attributes = attributes(&element)?;
                    match element.name().as_ref() {
                        "table:table-row" => {}
                        // calamine reads a cell only in a row, a table only outside one
                        "table:table" | "table:table-cell" | "table:covered-table-cell" => {
                            return Err(unreadable(&"a table or cell outside a row"))
                        }
                        _ => {
                            buf.clear();
                            continue;
                        }
                    }
                    let repeat = count(&attributes, "table:number-rows-repeated")?.min(ODS_MAX_ROWS - table.rows);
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
                Ok(Event::Eof) => return Err(unreadable(&"it ends inside a table")),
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

    /// A row's cells; anything else in it but white space, which calamine refuses too, is refused.
    fn row<R: std::io::BufRead>(&mut self, reader: &mut Xml<R>) -> Result<Row, LibError> {
        let mut row = Row::default();
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(element)) if is_cell(&element) => {
                    let attributes = attributes(&element)?;
                    let repeats = count(&attributes, "table:number-columns-repeated")?;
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
                    .any(|name| value(&attributes, name).is_some());
                    // every value an attribute gives, all of them where a key comes twice
                    let given: u64 = attributes
                        .iter()
                        .filter(|(key, _)| {
                            matches!(
                                key.as_str(),
                                "office:string-value" | "office:date-value" | "office:time-value" | "table:formula"
                            )
                        })
                        .map(|(_, value)| value.len() as u64)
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
                            .saturating_add(given.saturating_add(content).saturating_mul(repeats));
                    } else {
                        row.pending_empty = repeats;
                    }
                }
                Ok(Event::End(element)) if element.name().as_ref() == "table:table-row" => return Ok(row),
                Ok(Event::Text(text)) if text.as_ref().bytes().all(|byte| byte.is_ascii_whitespace()) => {}
                Ok(Event::Eof) => return Err(unreadable(&"it ends inside a row")),
                Err(err) => return Err(unreadable(&err)),
                Ok(other) => return Err(unreadable(&format!("{other:?} in a row"))),
            }
            buf.clear();
        }
    }
}

/// The most characters calamine may make of a cell's content, read to the cell's end: its text, a space for each a
/// `text:s` asks for, and one for each other element or entity. A cell inside a cell is refused: calamine ends a text
/// cell at the first end of a cell and reads the rest as the row's.
fn cell_text<R: std::io::BufRead>(reader: &mut Xml<R>) -> Result<u64, LibError> {
    let mut length: u64 = 0;
    let mut depth = 1_u32;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) => {
                if is_cell(&element) {
                    return Err(unreadable(&"a cell inside a cell"));
                }
                let attributes = attributes(&element)?;
                depth += 1;
                length = length.saturating_add(match element.name().as_ref() {
                    "text:s" => count(&attributes, "text:c")?,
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
            Ok(Event::Eof) => return Err(unreadable(&"it ends inside a cell")),
            Err(err) => return Err(unreadable(&err)),
            Ok(_) => {}
        }
        buf.clear();
    }
}
