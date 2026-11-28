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

//! Table references kept in formulas (plans/archive/IronCalc-DB2.md CG7.1). The engine turns `Orders[amount]` into a
//! fixed range (`Orders!$B$2:$B$1001`) when it parses a formula and keeps no text of it, so a formula over a data sheet
//! reads back as fixed ranges, and an edit of it would log ranges that read other rows in the rooms of other scopes,
//! whose data has other row counts. [`table_references`] names such a range by its table again: exactly the data rows
//! of a column, `Orders[amount]`; of several columns, `Orders[[region]:[amount]]`; the header and the data,
//! `Orders[[#All],[amount]]`. Only a range absolute at both ends (`Orders!$B$2:$B$1001`, as the engine shows a table
//! reference) is named: one typed with relative or mixed ends stays cells, which a fill across moves as it does any
//! range. Anything else is left as it is too: a single cell, part of the rows, whole columns or rows, more than the
//! table, a column whose header is empty or named twice (the engine takes the first of a name), and a reference the
//! engine's lexer would not read back as the table's.

use std::borrow::Cow;

use moqui_core::workbook::ironcalc::base::expressions::lexer::util::get_tokens;
use moqui_core::workbook::ironcalc::base::expressions::token::TokenType;
use moqui_core::workbook::ironcalc::base::Model;

use crate::fill;

/// A data sheet's table, as a range over it is named.
#[derive(Clone, Debug, PartialEq)]
pub struct DataTable {
    /// The table's name, which a formula's `Name[column]` takes.
    pub name: String,
    /// The sheet it is on.
    pub sheet: String,
    /// Its first and last columns, its header row and its last row.
    pub first_column: i32,
    pub last_column: i32,
    pub header_row: i32,
    pub last_row: i32,
    /// Each column's name, none when it is empty or another column has it too.
    pub columns: Vec<Option<String>>,
}

impl DataTable {
    /// The name of the column at `column` of the sheet, when a reference may name it.
    fn column(&self, column: i32) -> Option<&str> {
        let index = usize::try_from(column - self.first_column).ok()?;
        self.columns.get(index)?.as_deref()
    }
}

/// The tables of the data sheets `sheets` of `model`: each data sheet's table ([`fill::table_names`]) as the engine
/// holds it, with one header row and no totals row, as a fill makes it.
pub fn data_tables<'a>(model: &Model<'_>, sheets: impl IntoIterator<Item = &'a str>) -> Vec<DataTable> {
    let sheets: Vec<&str> = sheets.into_iter().collect();
    sheets
        .iter()
        .zip(fill::table_names(&sheets))
        .filter_map(|(sheet, name)| {
            let sheet = *sheet;
            let table = model.workbook.tables.get(&name)?;
            if !table.sheet_name.eq_ignore_ascii_case(sheet)
                || table.header_row_count != 1
                || table.totals_row_count != 0
            {
                return None;
            }
            let (first, last) = match get_tokens(&table.reference).as_slice() {
                [only] => match &only.token {
                    TokenType::Range {
                        sheet: None,
                        left,
                        right,
                    } => (left.clone(), right.clone()),
                    _ => return None,
                },
                _ => return None,
            };
            let names: Vec<&str> = table.columns.iter().map(|column| column.name.as_str()).collect();
            let columns = names
                .iter()
                .map(|name| {
                    (!name.is_empty() && names.iter().filter(|other| *other == name).count() == 1)
                        .then(|| (*name).to_string())
                })
                .collect();
            Some(DataTable {
                name: table.name.clone(),
                sheet: table.sheet_name.clone(),
                first_column: first.column.min(last.column),
                last_column: first.column.max(last.column),
                header_row: first.row.min(last.row),
                last_row: first.row.max(last.row),
                columns,
            })
        })
        .collect()
}

/// A table column's name as a structured reference writes it between its brackets: `[`, `]`, `#`, `@` and `'` each
/// after an apostrophe, as the engine's lexer reads them back (js/WebrootCalc.js `calc.columnReference`).
fn column_reference(name: &str) -> String {
    let mut text = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '[' | ']' | '#' | '@' | '\'') {
            text.push('\'');
        }
        text.push(ch);
    }
    text
}

/// The structured reference that names the range `rows` by `columns` of `table`, when one names exactly it.
fn table_reference(table: &DataTable, rows: (i32, i32), columns: (i32, i32)) -> Option<String> {
    let all = if rows == (table.header_row + 1, table.last_row) {
        false
    } else if rows == (table.header_row, table.last_row) {
        true
    } else {
        return None;
    };
    if columns.0 < table.first_column || columns.1 > table.last_column {
        return None;
    }
    let first = column_reference(table.column(columns.0)?);
    let name = &table.name;
    if columns.0 == columns.1 {
        return Some(if all {
            format!("{name}[[#All],[{first}]]")
        } else {
            format!("{name}[{first}]")
        });
    }
    let last = column_reference(table.column(columns.1)?);
    Some(if all {
        format!("{name}[[#All],[{first}]:[{last}]]")
    } else {
        format!("{name}[[{first}]:[{last}]]")
    })
}

/// [`table_reference`], when the engine's lexer reads it back as one reference of the table.
fn reference_read_back(table: &DataTable, rows: (i32, i32), columns: (i32, i32)) -> Option<String> {
    table_reference(table, rows, columns).filter(|reference| fill::reads_as_table(reference, &table.name))
}

/// `formula` (with its `=`) with each range over a data sheet's table that a table reference names exactly in that
/// reference's place; `context` is the sheet of the formula's cell, which a range with no sheet name is on. A text that
/// is not a formula, or that the engine's lexer refuses, is answered as it is.
#[must_use]
pub fn table_references<'f>(tables: &[DataTable], context: &str, formula: &'f str) -> Cow<'f, str> {
    let Some(body) = formula.strip_prefix('=') else {
        return Cow::Borrowed(formula);
    };
    if tables.is_empty() {
        return Cow::Borrowed(formula);
    }
    let tokens = get_tokens(body);
    if tokens
        .iter()
        .any(|marked| matches!(marked.token, TokenType::Illegal(_)))
    {
        return Cow::Borrowed(formula);
    }
    let chars: Vec<char> = body.chars().collect();
    let mut text = String::from("=");
    let mut at = 0usize;
    for marked in &tokens {
        let TokenType::Range { sheet, left, right } = &marked.token else {
            continue;
        };
        if !(left.absolute_row && left.absolute_column && right.absolute_row && right.absolute_column) {
            continue;
        }
        let sheet = sheet.as_deref().unwrap_or(context);
        let Some(table) = tables.iter().find(|table| table.sheet.eq_ignore_ascii_case(sheet)) else {
            continue;
        };
        let rows = (left.row.min(right.row), left.row.max(right.row));
        let columns = (left.column.min(right.column), left.column.max(right.column));
        let Some(reference) = reference_read_back(table, rows, columns) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (usize::try_from(marked.start), usize::try_from(marked.end)) else {
            continue;
        };
        if start < at || end > chars.len() || start > end {
            continue;
        }
        // the token's start takes in the spaces before it, which are kept
        let spaces = chars[start..end].iter().take_while(|ch| ch.is_whitespace()).count();
        text.extend(&chars[at..start + spaces]);
        text.push_str(&reference);
        at = end;
    }
    if at == 0 {
        return Cow::Borrowed(formula);
    }
    text.extend(&chars[at..]);
    Cow::Owned(text)
}

#[cfg(test)]
#[path = "structured_tests.rs"]
mod tests;
