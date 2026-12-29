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

//! The formulas of an xls, xlsb or ods sheet, as Excel's text (plans/archive/IronCalc-DB2.md CG5.3), for a workbook the
//! engine's own reader does not open (CalcGrid opens it as values, `moqui-calc` `workbook_model`, and types these over
//! them).
//!
//! calamine decodes an xls's and an xlsb's formulas to Excel's syntax; an xls formula it cannot decode comes back as a
//! text that says so, and one it decodes wrongly (a reference to another sheet, an xlsb area's relative columns:
//! [`decoded_reliably`]) is not as the file has it: both are left out here, so their cells keep their values. An ods's
//! are OpenFormula (`of:=SUM([.A1:.A3])`), translated by [`open_formula_to_excel`]; one that cannot be (a reference
//! across sheets, another file's) is left out.
//!
//! No xls reaches here today: [`super::check_book`] refuses one before calamine opens it. Its branches stay, tested on
//! formula text, for a bounded xls reader.

use calamine::{Range, Reader, Sheets};
use moqui_lib::error::Error as LibError;

use super::{span_refusal, MAX_SHEET_CELLS};

/// A formula of a sheet: its cell (row and column from 1) and its text in Excel's syntax, without its `=`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetFormula {
    pub row: u32,
    pub column: u32,
    pub text: String,
}

/// The namespace of an ods formula's Excel functions the engine knows by their names.
const MICROSOFT: &str = "COM.MICROSOFT.";
/// What calamine writes for an xls formula it does not decode.
const UNDECODED: &str = "Unrecognised formula";
/// The last column of a sheet, XFD.
const LAST_COLUMN: u32 = 16_384;

/// Whether calamine decoded an xls or xlsb formula as it is in the file. calamine 0.38 wrote a reference to another
/// sheet with its column wrong (an xls's `PtgRef3d` shifted it, `PtgArea3d` and the xlsb's kept the relative flags in
/// it), an xlsb area's relative columns past the last one, and a mixed reference with its `$` on the other part
/// (`$A1` came out `A$1`): such a formula would calculate other cells than the file's, so its cell keeps its value.
/// 0.41 reads these columns and flags by one function for both formats, but still leaves the sheet's name unquoted;
/// what is refused here stays until real files of both formats were read with it. Not when it names another sheet (a `!` outside
/// a text), a cell past column XFD, or a cell absolute in one part only.
fn decoded_reliably(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    let mut letters = String::new();
    // the `$`s of the reference being read, both ends of a range (`dollars`) and of the end being read (`end`): one in
    // either is a mixed reference, whatever its form (`$A1`, `A$1`, `$A1:B2`, `$1:2`, `$A:B`)
    let mut dollars = 0_u8;
    let mut end = 0_u8;
    while let Some(ch) = chars.next() {
        let in_reference = ch == '$' || ch == ':' || ch == '_' || ch == '.' || ch.is_ascii_alphanumeric();
        if !in_reference {
            if dollars == 1 {
                return false;
            }
            dollars = 0;
            end = 0;
        }
        match ch {
            '"' => {
                letters.clear();
                for next in chars.by_ref() {
                    if next == '"' {
                        break;
                    }
                }
            }
            '!' => return false,
            // between a column's letters and its row (`$B$2`), or before them
            '$' => {
                dollars = dollars.saturating_add(1);
                end = end.saturating_add(1);
            }
            ':' => {
                letters.clear();
                end = 0;
            }
            ch if ch.is_ascii_alphabetic() => letters.push(ch),
            ch if ch.is_ascii_digit() && !letters.is_empty() => {
                // letters and digits are a cell unless a function's name goes on (`LOG10(`, `ATAN2(`)
                while chars.next_if(char::is_ascii_digit).is_some() {}
                let name_goes_on = chars
                    .peek()
                    .is_some_and(|next| *next == '(' || *next == '_' || *next == '.' || next.is_ascii_alphanumeric());
                if !name_goes_on && (end == 1 || column_number(&letters).is_none_or(|column| column > LAST_COLUMN)) {
                    return false;
                }
                letters.clear();
                end = 0;
            }
            _ => letters.clear(),
        }
    }
    dollars != 1
}

/// A column's letters as its number from 1, or None past any column.
fn column_number(letters: &str) -> Option<u32> {
    if letters.len() > 3 {
        return None;
    }
    letters.chars().try_fold(0_u32, |number, ch| {
        let digit = u32::from(ch.to_ascii_uppercase()) - u32::from('A') + 1;
        number.checked_mul(26).and_then(|number| number.checked_add(digit))
    })
}

/// The formulas of sheet `name` of an open book: an xls's that calamine decodes, an xlsb's, an ods's translated. None
/// for an xlsx (the engine reads its own). Refused, as the sheet's values are, when they span more than
/// [`MAX_SHEET_CELLS`] cells.
pub(super) fn sheet_formulas<RS: std::io::Read + std::io::Seek>(
    book: &mut Sheets<RS>,
    name: &str,
) -> Result<Vec<SheetFormula>, LibError> {
    let failed =
        |err: &dyn std::fmt::Display| LibError::new(format!("Could not read the formulas of sheet {name}: {err}"));
    match book {
        Sheets::Xlsx(_) => Ok(Vec::new()),
        Sheets::Xlsb(xlsb) => {
            let mut reader = xlsb.worksheet_cells_reader(name).map_err(|err| failed(&err))?;
            let mut formulas = Vec::new();
            let (mut first, mut last) = ((u32::MAX, u32::MAX), (0_u32, 0_u32));
            // a formula whose tokens calamine does not decode (an Excel token it lacks, PtgMemArea, PtgMemFunc) is one
            // cell's: calamine has read its record past before it decodes it, so it keeps its value and the next is read,
            // however many there are (a column filled down with one); a part that does not read (I/O, zip, XML) fails at
            // the same place again, and ends the pass (AGENTS.md failure tolerance)
            let mut skipped = 0_usize;
            let mut first_error = None;
            loop {
                let cell = match reader.next_formula() {
                    Ok(Some(cell)) => cell,
                    Ok(None) => break,
                    Err(
                        err @ (calamine::XlsbError::Io(_)
                        | calamine::XlsbError::Zip(_)
                        | calamine::XlsbError::Xml(_)
                        | calamine::XlsbError::XmlAttr(_)),
                    ) => return Err(failed(&err)),
                    Err(err) => {
                        skipped += 1;
                        first_error.get_or_insert_with(|| err.to_string());
                        continue;
                    }
                };
                let (row, column) = cell.get_position();
                first = (first.0.min(row), first.1.min(column));
                last = (last.0.max(row), last.1.max(column));
                let span = (u64::from(last.0 - first.0) + 1) * (u64::from(last.1 - first.1) + 1);
                if span > MAX_SHEET_CELLS {
                    return Err(LibError::new(format!(
                        "The formulas of sheet {name} span more than {MAX_SHEET_CELLS} cells"
                    )));
                }
                let text = cell.get_value();
                if !text.is_empty() && decoded_reliably(text) {
                    formulas.push(SheetFormula {
                        row: row.saturating_add(1),
                        column: column.saturating_add(1),
                        text: text.clone(),
                    });
                }
            }
            if skipped > 0 {
                tracing::warn!(sheet = name, skipped, error = ?first_error, "Formulas of an xlsb sheet calamine does not decode keep their values");
            }
            Ok(formulas)
        }
        Sheets::Xls(xls) => {
            let range = xls.worksheet_formula(name).map_err(|err| failed(&err))?;
            used_formulas(name, &range, |text| {
                (!text.starts_with(UNDECODED) && decoded_reliably(text)).then(|| text.to_string())
            })
        }
        Sheets::Ods(ods) => {
            let range = ods.worksheet_formula(name).map_err(|err| failed(&err))?;
            used_formulas(name, &range, open_formula_to_excel)
        }
    }
}

/// The used cells of a sheet's formula range, each through `text` (None leaves it out).
fn used_formulas(
    name: &str,
    range: &Range<String>,
    text: impl Fn(&str) -> Option<String>,
) -> Result<Vec<SheetFormula>, LibError> {
    if let Some(refusal) = span_refusal(name, range.get_size(), MAX_SHEET_CELLS) {
        return Err(refusal);
    }
    let (first_row, first_column) = range.start().unwrap_or((0, 0));
    let mut formulas = Vec::new();
    for (row, column, found) in range.used_cells() {
        let Some(text) = text(found) else { continue };
        let (Ok(row), Ok(column)) = (u32::try_from(row), u32::try_from(column)) else {
            continue;
        };
        formulas.push(SheetFormula {
            row: first_row.saturating_add(row).saturating_add(1),
            column: first_column.saturating_add(column).saturating_add(1),
            text,
        });
    }
    Ok(formulas)
}

/// An OpenFormula of an ods cell (`of:=SUM([.A1:.A3];[Data.B2])`) in Excel's syntax without its `=`
/// (`SUM(A1:A3,Data!B2)`): a reference in brackets as Excel writes it, the separator of arguments `,`, an inline array's
/// rows separated by `;`. One written by Excel (`msoxl:=`) is Excel's already. None for a formula this does not
/// translate: a reference across sheets or to another file, or one that does not close.
#[must_use]
pub fn open_formula_to_excel(formula: &str) -> Option<String> {
    let formula = formula.trim();
    if let Some(excel) = formula.strip_prefix("msoxl:") {
        return Some(excel.strip_prefix('=').unwrap_or(excel).to_string());
    }
    let body = formula.strip_prefix("of:").unwrap_or(formula);
    let body = body.strip_prefix('=')?;
    let mut out = String::with_capacity(body.len());
    // Excel's own functions an ods names in Microsoft's namespace (COM.MICROSOFT.CONCAT): the engine knows them by name
    let mut word = String::new();
    let mut chars = body.chars().peekable();
    let mut braces = 0_usize;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                out.push(ch);
                loop {
                    let next = chars.next()?;
                    out.push(next);
                    if next == '"' {
                        if chars.peek() == Some(&'"') {
                            out.push('"');
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
            }
            '[' => {
                let mut inside = String::new();
                let mut quoted = false;
                loop {
                    let next = chars.next()?;
                    if next == '\'' {
                        quoted = !quoted;
                    } else if next == ']' && !quoted {
                        break;
                    }
                    inside.push(next);
                }
                out.push_str(&reference(&inside)?);
            }
            '{' => {
                braces += 1;
                out.push(ch);
            }
            '}' => {
                braces = braces.saturating_sub(1);
                out.push(ch);
            }
            ';' => out.push(','),
            '|' if braces > 0 => out.push(';'),
            other => out.push(other),
        }
        // a namespace is a prefix of a function's name, outside a text and a reference
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' {
            word.push(ch);
            if word.eq_ignore_ascii_case(MICROSOFT) {
                out.truncate(out.len() - MICROSOFT.len());
                word.clear();
            }
        } else {
            word.clear();
        }
    }
    Some(out)
}

/// A reference's text in an OpenFormula's brackets (`.A1`, `$Data.$A$1:.B3`, `'My data'.A1`) as Excel writes it.
fn reference(text: &str) -> Option<String> {
    let parts = split_outside_quotes(text, ':');
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let mut sheet: Option<String> = None;
    let mut cells = Vec::with_capacity(parts.len());
    for part in parts {
        // another file's, `'file:///…'#$Sheet1.A1`
        if part.contains('#') && !part.ends_with("#REF!") {
            return None;
        }
        let (named, cell) = match rsplit_outside_quotes(part, '.') {
            Some((named, cell)) => (named, cell),
            None => ("", part),
        };
        let named = named.strip_prefix('$').unwrap_or(named);
        if !named.is_empty() {
            match &sheet {
                Some(first) if first != named => return None,
                Some(_) => {}
                None if cells.is_empty() => sheet = Some(named.to_string()),
                None => return None,
            }
        }
        if cell.is_empty() {
            return None;
        }
        cells.push(cell);
    }
    let cells = cells.join(":");
    Some(match sheet {
        Some(sheet) => format!("{}!{cells}", excel_sheet(&sheet)),
        None => cells,
    })
}

/// A sheet's name as Excel writes it before `!`: as it is, or in quotes (the quotes it came in kept) when it holds
/// other than letters, digits, `_` and `.`.
fn excel_sheet(name: &str) -> String {
    if name.starts_with('\'') {
        return name.to_string();
    }
    if !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.') {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// `text` split at each `separator` outside single quotes.
fn split_outside_quotes(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (at, ch) in text.char_indices() {
        if ch == '\'' {
            quoted = !quoted;
        } else if ch == separator && !quoted {
            parts.push(&text[start..at]);
            start = at + ch.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// `text` split at its last `separator` outside single quotes.
fn rsplit_outside_quotes(text: &str, separator: char) -> Option<(&str, &str)> {
    let mut quoted = false;
    let mut found = None;
    for (at, ch) in text.char_indices() {
        if ch == '\'' {
            quoted = !quoted;
        } else if ch == separator && !quoted {
            found = Some(at);
        }
    }
    found.map(|at| (&text[..at], &text[at + separator.len_utf8()..]))
}

#[cfg(test)]
#[path = "spreadsheet_formula_tests.rs"]
mod tests;
