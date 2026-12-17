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

//! An agent's edit tried on a copy of the open workbook ([`Room::of_copy`]), before its user is asked and before it is made:
//! what it comes to elsewhere in the workbook ([`Room::try_edit`]), and whether it would write over what someone changed
//! after the agent read it ([`Room::check_unchanged`]).

use std::collections::BTreeSet;

use moqui_core::context::Error;
use moqui_core::workbook::ironcalc::base::expressions::utils::{number_to_column, quote_name};
use moqui_core::workbook::ironcalc::base::types::CellType;
use serde_json::Value as Json;

use super::places::{now, Places, Row};
use super::takeback::{area_of, int, kind_of, Cells};
use super::Room;
use crate::log::LogRow;

/// The most errors told of an edit.
const MAX_ERRORS: usize = 200;

/// The edits that change what a cell holds.
fn writes(op: &Json) -> bool {
    matches!(kind_of(op), "input" | "paste" | "restore" | "clear" | "fill")
}

/// What an edit comes to on a copy.
pub struct Tried {
    /// Its ops, the cells named by their places.
    pub ops: Vec<Json>,
    /// The cells that are an error after it and were none before, wherever they are (`Summary!B2 #REF!`).
    pub broken: Vec<String>,
}

impl Room {
    fn sheet_ids(&self) -> Vec<u64> {
        let worksheets = self.model().workbook.worksheets.iter();
        worksheets.map(|worksheet| u64::from(worksheet.sheet_id)).collect()
    }

    /// The cells that are an error, by the place of their sheet, row and column.
    fn errors(&self) -> BTreeSet<(u32, i64, i64)> {
        let mut errors = BTreeSet::new();
        for (at, worksheet) in (0..).zip(&self.model().workbook.worksheets) {
            for (row, column, cell) in worksheet.sheet_data.cells() {
                if cell.get_type() == CellType::ErrorValue {
                    errors.insert((at, i64::from(row), i64::from(column)));
                }
            }
        }
        errors
    }

    /// Make the edit `ops` of `editor` on this copy, whole or not at all.
    ///
    /// # Errors
    ///
    /// As [`Room::edit`].
    pub fn try_edit(&mut self, editor: &str, ops: &[Json]) -> Result<Tried, Error> {
        let (ids, before) = (self.sheet_ids(), self.errors());
        let seq = self.seq;
        self.edit(editor, ops, true)?;
        let applied = self.own_log().last().filter(|row| row.seq > seq);
        let ops = applied.map(|row| row.ops.clone()).unwrap_or_default();
        let after = self.errors();
        let mut places = Places::new(ids.into_iter(), self.sheet_ids());
        let followed = places.follow(1, &ops, &Row::Done) && places.settle();
        // where each cell that was an error before is now
        let had: BTreeSet<(u32, i64, i64)> = before
            .into_iter()
            .filter(|_| followed)
            .filter_map(|(sheet, row, column)| {
                let since = places.sheets.get(sheet as usize)?;
                Some((
                    since.sheet?,
                    now(&since.rows_now, row)?,
                    now(&since.columns_now, column)?,
                ))
            })
            .collect();
        let broken = after
            .difference(&had)
            .take(MAX_ERRORS)
            .map(|&(sheet, row, column)| {
                let cell = self.cell_name(sheet, row, column);
                let (row, column) = (i32::try_from(row).unwrap_or(0), i32::try_from(column).unwrap_or(0));
                let text = self.model().get_formatted_cell_value(sheet, row, column);
                format!("{cell} {}", text.unwrap_or_default())
            })
            .collect();
        Ok(Tried { ops, broken })
    }

    fn cell_name(&self, sheet: u32, row: i64, column: i64) -> String {
        let name = quote_name(&self.sheet_name(sheet).unwrap_or_default());
        let column = i32::try_from(column)
            .ok()
            .and_then(number_to_column)
            .unwrap_or_default();
        format!("{name}!{column}{row}")
    }

    /// Refuse an edit with the ops `ops` ([`Tried::ops`]) that writes a cell, or takes one out, whose content was changed in
    /// `since`, the log's rows after the edit the document was read at: whoever changed it, as an agent in another
    /// conversation of the same user has the same editor. No row, column or sheet moved
    /// in them ([`super::check_unmoved`]).
    ///
    /// # Errors
    ///
    /// The refusal, naming a cell.
    pub fn check_unchanged(&self, since: &[LogRow], ops: &[Json]) -> Result<(), Error> {
        let theirs: Vec<(usize, Cells)> = since
            .iter()
            .flat_map(|row| &row.ops)
            .filter(|op| writes(op))
            .filter_map(|op| Some((usize::try_from(int(op, "sheet", 0)).ok()?, area_of(op)?)))
            .collect();
        if theirs.is_empty() {
            return Ok(());
        }
        let mut places = Places::new(self.sheet_ids().into_iter(), Vec::new());
        // a format is no content: it is written over nothing
        let own: Vec<Json> = ops
            .iter()
            .filter(|op| area_of(op).is_none() || writes(op))
            .cloned()
            .collect();
        places.follow(1, &own, &Row::Done);
        for (sheet, theirs) in theirs {
            let met = places.written(sheet, &own).into_iter().find_map(|own| {
                let (top, left) = (own.0.max(theirs.0), own.1.max(theirs.1));
                (top <= own.2.min(theirs.2) && left <= own.3.min(theirs.3)).then_some((top, left))
            });
            if let Some((row, column)) = met {
                let cell = self.cell_name(u32::try_from(sheet).unwrap_or(0), row, column);
                return Err(Error::new(format!(
                    "{cell} was changed since the sheet was read: read it again, then say what to write"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "room_try_tests.rs"]
mod tests;
