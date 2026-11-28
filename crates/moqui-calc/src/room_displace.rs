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

//! The formulas a room took for undo, moved with the data (plans/archive/IronCalc-DB2.md CG5.2). A refresh that changes
//! a data sheet's number of rows makes the workbook again from its stored form ([`Room::refresh`]): the engine deletes
//! the data rows past the stub and inserts the new ones, and every formula over the data moves with them
//! (`=SUM(Orders!B2:B101)` becomes `=SUM(Orders!B2:B151)`). The formulas an undo would type again were taken before,
//! over the old rows; here each goes through the same two steps of the engine's displacement, so an undo restores
//! ranges over the data as it is now.
//!
//! Only cells' contents move: a `restore` step's cells and an `input` step's value (the formulas a deletion took). A
//! conditional format's range and formulas stay as they were taken, as the live rules do: the engine moves only the
//! rules of the sheet whose rows move, and a data sheet holds none (`room_rules.rs`). A formula the engine's parser
//! does not give back as it was taken (it names a sheet no longer there) is left as it is.

use std::collections::HashMap;

use moqui_core::workbook::ironcalc::base::expressions::parser::stringify::{to_string_displaced, DisplaceData};
use moqui_core::workbook::ironcalc::base::expressions::parser::{new_parser_english, Parser};
use moqui_core::workbook::ironcalc::base::expressions::types::CellReferenceRC;
use moqui_core::workbook::ironcalc::base::language::get_default_language;
use moqui_core::workbook::ironcalc::base::locale::get_default_locale;
use serde_json::Value as Json;

use super::Room;
use crate::fill::STUB_ROWS;

/// The engine's steps that move a data sheet of `before` rows to `after` through the stored form: its rows past the
/// stub deleted, then the new ones inserted, both below the stub's first row ([`crate::fill::stored_form`],
/// [`crate::fill::fill`]).
fn moves(sheet: u32, before: usize, after: usize) -> Vec<DisplaceData> {
    let past_stub = |rows: usize| i32::try_from(rows).unwrap_or(i32::MAX).saturating_sub(STUB_ROWS);
    let mut steps = Vec::new();
    if past_stub(before) > 0 {
        steps.push(DisplaceData::Row {
            sheet,
            row: STUB_ROWS + 1,
            delta: -past_stub(before),
        });
    }
    if past_stub(after) > 0 {
        steps.push(DisplaceData::Row {
            sheet,
            row: STUB_ROWS + 1,
            delta: past_stub(after),
        });
    }
    steps
}

/// A parser over the room's workbook as it is now, with a sheet of its own to read the formulas on, and the
/// displacements to put the taken formulas through.
struct Mover<'a> {
    parser: Parser<'a>,
    steps: Vec<DisplaceData>,
    /// The sheet the formulas are read on: none of the workbook's (`scratch_sheet`).
    scratch: String,
}

/// A sheet name none of `names` is, which a formula is read on: an unqualified reference is then on no data sheet, as
/// a restored cell's never is, and the displacement leaves it; a reference to a data sheet names it.
fn scratch_sheet(names: &[String]) -> String {
    let taken = |name: &str| names.iter().any(|found| found.eq_ignore_ascii_case(name));
    (0..)
        .map(|at| format!("CalcGridUndo{at}"))
        .find(|name| !taken(name))
        .expect("an unbounded range holds a name no sheet has")
}

impl Mover<'_> {
    /// `text` (a cell's content as typed) at a cell, moved, or None when it is no formula, moves nothing, or is not
    /// one the parser gives back as it was taken. It is read on the scratch sheet, not the step's: the step's place
    /// may hold another sheet now (a deleted sheet's steps, its place since taken by a data sheet or by none), and an
    /// unqualified reference is on the restored cell's own sheet, never a data sheet, whichever that is.
    fn moved(&mut self, text: &str, row: i32, column: i32) -> Option<String> {
        let body = text.strip_prefix('=')?;
        let context = CellReferenceRC {
            sheet: self.scratch.clone(),
            row,
            column,
        };
        let (locale, language) = (get_default_locale(), get_default_language());
        let node = self.parser.parse(body, &context);
        if to_string_displaced(&node, &context, &DisplaceData::None, locale, language) != body {
            return None;
        }
        let mut now = body.to_string();
        for step in &self.steps {
            let node = self.parser.parse(&now, &context);
            now = to_string_displaced(&node, &context, step, locale, language);
        }
        (now != body).then(|| format!("={now}"))
    }

    /// Move the formulas of one undo step, in place.
    fn step(&mut self, step: &mut Json) {
        let int = |key: &str| step[key].as_i64().and_then(|at| i32::try_from(at).ok());
        match step["op"].as_str().unwrap_or_default() {
            "input" => {
                let (Some(row), Some(column)) = (int("row"), int("column")) else {
                    return;
                };
                let moved = step["value"].as_str().and_then(|text| self.moved(text, row, column));
                if let Some(moved) = moved {
                    step["value"] = Json::String(moved);
                }
            }
            "restore" => {
                let (Some(top), Some(left)) = (int("row"), int("column")) else {
                    return;
                };
                let Some(rows) = step["cells"].as_array_mut() else {
                    return;
                };
                for (r, cells) in rows.iter_mut().enumerate() {
                    let Some(cells) = cells.as_array_mut() else { continue };
                    for (c, cell) in cells.iter_mut().enumerate() {
                        let (Ok(r), Ok(c)) = (i32::try_from(r), i32::try_from(c)) else {
                            continue;
                        };
                        let moved = cell.as_str().and_then(|text| self.moved(text, top + r, left + c));
                        if let Some(moved) = moved {
                            *cell = Json::String(moved);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Room {
    /// After a refresh made the workbook again with other row counts (`before`, each data sheet's name and rows then),
    /// move the formulas the room took for undo as the engine moved the workbook's own ([`Mover`]).
    pub(super) fn move_undo_formulas(&mut self, before: &[(String, usize)]) {
        let counts: HashMap<String, usize> = before.iter().map(|(name, rows)| (name.to_lowercase(), *rows)).collect();
        let model = self.model.get_model();
        let names = model.workbook.get_worksheet_names();
        let mut steps = Vec::new();
        for (name, after) in &self.data_rows {
            let (Some(&was), Some(at)) = (
                counts.get(&name.to_lowercase()),
                names.iter().position(|found| found.eq_ignore_ascii_case(name)),
            ) else {
                continue;
            };
            if was != *after {
                steps.extend(moves(u32::try_from(at).unwrap_or(u32::MAX), was, *after));
            }
        }
        if steps.is_empty() || self.inverses.is_empty() {
            return;
        }
        let scratch = scratch_sheet(&names);
        let mut sheets = names;
        sheets.push(scratch.clone());
        let mut parser = new_parser_english(
            sheets,
            model.workbook.get_defined_names_with_scope(),
            model.workbook.tables.clone(),
        );
        parser.set_named_functions(model.workbook.get_named_functions_with_scope());
        let mut mover = Mover { parser, steps, scratch };
        for inverse in self.inverses.values_mut() {
            for step in inverse.iter_mut() {
                mover.step(step);
            }
        }
    }
}
