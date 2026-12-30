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

//! One edit of an agent taken back on its own, whatever came after it and after a save too: what a person's undo does not
//! do, which goes back from their newest edit and no further than the last save.
//!
//! [`Room::kept_undo`] is what the caller keeps of an edit: its place in the document's log and the steps that set back the
//! cells, sizes and charts it changed. [`Room::steps_back`] makes of them, and of the log's rows since, the steps that
//! apply now: rows, columns and sheets that moved since move the cells with them ([`super::places`]), and what a later
//! edit changed is left as it is and named. Rows, columns and sheets that the edit itself put in or took out are taken back only while
//! nothing else changed in the document, by the room's own undo ([`super::Room::undo_row`]).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use moqui_core::context::Error;
use moqui_core::workbook::ironcalc::base::expressions::utils::{number_to_column, quote_name};
use serde_json::{json, Value as Json};

use super::places::{index, now, Of, Places, Row, Since};
use super::{check_area_of, Room, MAX_CALL_CELLS, SHEET_COLUMNS, SHEET_ROWS};
use crate::charts::{check_count, quoted_title};
use crate::log::{self, LogRow};

/// The most steps kept of an edit, and the most that set it back.
const MAX_STEPS: usize = 1_000;
/// The most cells of the steps kept of an edit: up to three steps set back an edit's area (its contents cleared, its
/// formats cleared, and what was there put back).
const MAX_KEPT_CELLS: i64 = 3 * MAX_CALL_CELLS;
/// The most edits after it that are looked through.
const MAX_LATER_OPS: usize = 20_000;
/// The most places named as left.
const MAX_LEFT: usize = 20;

/// The edits that move rows, columns or sheets.
fn moves(kind: &str) -> bool {
    matches!(
        kind,
        "insertRows"
            | "deleteRows"
            | "insertColumns"
            | "deleteColumns"
            | "addSheet"
            | "deleteSheet"
            | "moveSheet"
            | "renameSheet"
    )
}

pub(super) fn kind_of(op: &Json) -> &str {
    op["op"].as_str().unwrap_or_default()
}

pub(super) fn int(op: &Json, key: &str, default: i64) -> i64 {
    op[key].as_i64().unwrap_or(default)
}

/// Refuse an edit whose caller read the document at edit `read` and names cells by their place, when rows, columns or
/// sheets moved since: `rows` are the log's after it, `last` the last edit.
///
/// # Errors
///
/// The refusal.
pub fn check_unmoved(rows: &[LogRow], last: i64, read: i64) -> Result<(), Error> {
    let whole = read <= last && rows.first().map_or(read == last, |row| row.seq == read + 1);
    let moved = rows
        .iter()
        .any(|row| row.kind == log::UNDO || row.kind == log::REVERT || row.ops.iter().any(|op| moves(kind_of(op))));
    if whole && !moved {
        return Ok(());
    }
    Err(Error::new(
        "Rows, columns or sheets may have moved since the sheet was read: read it again, then say where",
    ))
}

/// Cells from a first row and column to a last, inclusive.
pub(super) type Cells = (i64, i64, i64, i64);

/// The cells an edit changes, none for one that changes no cell's content or style.
pub(super) fn area_of(op: &Json) -> Option<Cells> {
    let (row, column) = (int(op, "row", 1), int(op, "column", 1));
    let (width, height) = (int(op, "width", 1).max(1), int(op, "height", 1).max(1));
    let area = (row, column, row + height - 1, column + width - 1);
    let grid = |cells: &Json| {
        let rows = cells.as_array()?;
        let across = rows.iter().map(|row| row.as_array().map_or(0, Vec::len)).max()?;
        Some((
            row,
            column,
            row + i64::try_from(rows.len()).ok()? - 1,
            column + i64::try_from(across).ok()? - 1,
        ))
    };
    match kind_of(op) {
        "input" => Some((row, column, row, column)),
        "paste" => grid(&op["rows"]),
        "restore" => grid(&op["cells"]),
        "clear" | "clearFormatting" | "style" | "merge" | "unmerge" => Some(area),
        "border" => Some((row - 1, column - 1, area.2 + 1, area.3 + 1)),
        "fill" => Some(match (op["toRow"].as_i64(), op["toColumn"].as_i64()) {
            (Some(to), _) => (row.min(to), column, area.2.max(to), area.3),
            (None, Some(to)) => (row, column.min(to), area.2, area.3.max(to)),
            (None, None) => area,
        }),
        _ => None,
    }
}

/// The rows and the columns of a grid of cells.
fn grid_size(cells: &Json) -> (i64, i64) {
    let rows = cells.as_array().map(Vec::as_slice).unwrap_or_default();
    let across = rows.iter().map(|row| row.as_array().map_or(0, Vec::len)).max();
    (count(rows.len()), count(across.unwrap_or(0)))
}

/// The cells a kept step sets back, or the columns or rows of a size.
fn step_cells(step: &Json) -> i64 {
    let span = |from: i64, to: i64| to.saturating_sub(from).saturating_add(1).max(0);
    match kind_of(step) {
        "freeze" => 0,
        "width" => {
            let from = int(step, "column", 1);
            span(from, int(step, "columnEnd", from))
        }
        "height" => {
            let from = int(step, "row", 1);
            span(from, int(step, "rowEnd", from))
        }
        "restore" => {
            let (rows, columns) = grid_size(&step["cells"]);
            rows.saturating_mul(columns)
        }
        _ => int(step, "width", 1)
            .max(1)
            .saturating_mul(int(step, "height", 1).max(1)),
    }
}

/// Whether the steps kept of an edit set back no more cells in all than a call's do.
fn within_kept(steps: &[Json]) -> bool {
    steps
        .iter()
        .fold(0_i64, |cells, step| cells.saturating_add(step_cells(step)))
        <= MAX_KEPT_CELLS
}

/// Whether a kept step is of cells, columns or rows of the sheet, no more than an edit is held to.
fn in_bounds(step: &Json) -> bool {
    let span = |from: i64, to: i64, size: i64| 1 <= from && from <= to && to <= size;
    match kind_of(step) {
        "freeze" => true,
        "width" => {
            let from = int(step, "column", 1);
            span(from, int(step, "columnEnd", from), SHEET_COLUMNS)
        }
        "height" => {
            let from = int(step, "row", 1);
            span(from, int(step, "rowEnd", from), SHEET_ROWS)
        }
        "restore" => {
            let (rows, columns) = grid_size(&step["cells"]);
            let area = json!({"row": step["row"], "column": step["column"], "height": rows, "width": columns});
            check_area_of(&area).is_ok()
        }
        _ => check_area_of(step).is_ok(),
    }
}

/// The rows of the log after edit `seq` whose changes are still there, `rows` being those from it on: a row taken back
/// and the one that took it back leave nothing.
fn standing(rows: &[LogRow]) -> BTreeSet<i64> {
    let by: BTreeMap<i64, &LogRow> = rows.iter().map(|row| (row.seq, row)).collect();
    rows.iter()
        .skip(1)
        .filter(|row| match row.kind.as_str() {
            log::EDIT | log::REDO => row.undone.is_none(),
            // what took back an edit before this one changed cells; one after it, only what that one had
            log::UNDO | log::TAKE_BACK => !row
                .target
                .and_then(|target| by.get(&target))
                .is_some_and(|target| target.undone.is_some() && target.seq != rows[0].seq),
            _ => false,
        })
        .map(|row| row.seq)
        .collect()
}

/// Whether an edit types a formula, or may copy one.
fn types_formulas(ops: &[Json]) -> bool {
    let formula = |value: &Json| value.as_str().is_some_and(|text| text.starts_with('='));
    ops.iter().any(|op| match kind_of(op) {
        "input" => formula(&op["value"]),
        "paste" => op["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_array)
            .flatten()
            .any(formula),
        "fill" => true,
        _ => false,
    })
}

/// How an edit is taken back now.
pub enum Back {
    /// Nothing else changed since, and the room still has all it took: by its undo.
    Whole,
    /// These steps, with what they leave as it is, in words.
    Steps(Vec<Json>, Vec<String>),
}

impl Room {
    /// What takes back the edit of row `seq` with the ops `applied` later: the steps that set back the cells, sizes and
    /// charts it changed, each with its sheet's own id, the styles they name by place, and in words the rows, columns
    /// and sheets it moved. `charts` are those before it. None when it took too many steps to keep.
    #[must_use]
    pub fn kept_undo(&self, seq: i64, applied: &[Json], charts: &[Json]) -> Option<Json> {
        let tables = self.data_tables();
        let mut styles: Vec<Json> = Vec::new();
        let mut places: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut steps = Vec::new();
        for step in self.inverses.get(&seq)? {
            let op = step["part"]
                .as_u64()
                .and_then(|part| applied.get(usize::try_from(part).ok()?));
            let kind = kind_of(step);
            if op.is_none_or(|op| moves(kind_of(op)))
                || !matches!(
                    kind,
                    "clear" | "clearFormatting" | "restore" | "width" | "height" | "freeze"
                )
            {
                continue;
            }
            let sheet = u32::try_from(int(step, "sheet", 0)).ok()?;
            let mut step = step.clone();
            step["sheetId"] = json!(self.model().workbook.worksheets.get(sheet as usize)?.sheet_id);
            if let Some(fields) = step.as_object_mut() {
                fields.remove("part");
            }
            if kind == "restore" {
                let name = self.sheet_name(sheet).unwrap_or_default();
                for cell in step["cells"]
                    .as_array_mut()?
                    .iter_mut()
                    .filter_map(Json::as_array_mut)
                    .flatten()
                {
                    if let Some(formula) = cell.as_str().filter(|text| text.starts_with('=')) {
                        *cell = json!(crate::structured::table_references(&tables, &name, formula));
                    }
                }
                for style in step["styles"]
                    .as_array_mut()?
                    .iter_mut()
                    .filter_map(Json::as_array_mut)
                    .flatten()
                {
                    let place = *places.entry(style.to_string()).or_insert_with(|| {
                        styles.push(style.clone());
                        styles.len() - 1
                    });
                    *style = json!(place);
                }
            }
            steps.push(step);
            if steps.len() > MAX_STEPS {
                return None;
            }
        }
        if !within_kept(&steps) {
            return None;
        }
        let named = applied.iter().any(|op| kind_of(op) == "renameSheet");
        let moved: Vec<String> = applied
            .iter()
            .enumerate()
            .filter(|(_, op)| !(named && kind_of(op) == "addSheet"))
            .filter_map(|(part, op)| {
                let undone = self.inverses.get(&seq)?.iter();
                let undone: Vec<&Json> = undone.filter(|step| step["part"] == json!(part)).collect();
                self.moved_text(op, &undone)
            })
            .collect();
        let sheets: Vec<Json> = self
            .model()
            .workbook
            .worksheets
            .iter()
            .map(|worksheet| json!([worksheet.sheet_id, worksheet.get_name()]))
            .collect();
        let mut kept = json!({"seq": seq, "sheets": sheets, "steps": steps, "styles": styles, "moved": moved});
        if applied.iter().any(|op| kind_of(op) == "charts") {
            kept["charts"] = json!({"before": charts, "after": self.charts});
        }
        Some(kept)
    }

    /// What an edit that moves rows, columns or sheets did, in words; none for another. `undone` are the steps that take it
    /// back, which know the sheet that it deleted or moved.
    fn moved_text(&self, op: &Json, undone: &[&Json]) -> Option<String> {
        let sheet = || {
            u32::try_from(int(op, "sheet", 0))
                .ok()
                .and_then(|sheet| self.sheet_name(sheet))
                .unwrap_or_default()
        };
        let span = |from: &str, to: &str| {
            if from == to {
                from.to_string()
            } else {
                format!("{from} to {to}")
            }
        };
        let (count, row) = (int(op, "count", 1).max(1), int(op, "row", 1));
        let rows = || span(&row.to_string(), &(row + count - 1).to_string());
        let columns = || {
            let name = |at: i64| i32::try_from(at).ok().and_then(number_to_column).unwrap_or_default();
            let column = int(op, "column", 1);
            span(&name(column), &name(column + count - 1))
        };
        Some(match kind_of(op) {
            "insertRows" => format!("the rows put in at {} {}", sheet(), rows()),
            "deleteRows" => format!("the rows {} taken out of {}", rows(), sheet()),
            "insertColumns" => format!("the columns put in at {} {}", sheet(), columns()),
            "deleteColumns" => format!("the columns {} taken out of {}", columns(), sheet()),
            "renameSheet" => format!("the sheet named {}", op["name"].as_str().unwrap_or_default()),
            "addSheet" => "a sheet added".to_string(),
            "deleteSheet" => {
                let name = undone.iter().find(|step| kind_of(step) == "renameSheet")?["name"].as_str()?;
                format!("the sheet {name} taken out")
            }
            "moveSheet" => {
                let id = undone.first()?["sheetId"].as_u64()?;
                let mut worksheets = self.model().workbook.worksheets.iter();
                // one that the edit then deleted is named as that
                let moved = worksheets.find(|worksheet| u64::from(worksheet.sheet_id) == id)?;
                format!("the sheet {} moved", moved.get_name())
            }
            _ => return None,
        })
    }

    /// How the edit of `kept` ([`Room::kept_undo`]) by `editor` is taken back in the room as it is now. `rows` are the log's
    /// from that edit on, all of them, and `undoes` finds a row before them that one of them took back.
    ///
    /// # Errors
    ///
    /// An error when the log does not say what came after it, or it was taken back already.
    pub fn steps_back(
        &self,
        kept: &Json,
        editor: &str,
        rows: &[LogRow],
        undoes: &dyn Fn(i64) -> Option<LogRow>,
    ) -> Result<Back, Error> {
        let gone = || {
            Error::new("The sheet went back to an earlier version since, or too much changed, so this change is not taken back")
        };
        let seq = int(kept, "seq", 0);
        let edit = rows.first().filter(|row| row.seq == seq).ok_or_else(gone)?;
        if edit.kind != log::EDIT || edit.user_id != editor || rows.iter().any(|row| row.kind == log::REVERT) {
            return Err(gone());
        }
        if edit.undone.is_some() {
            return Err(Error::new("That change was taken back already"));
        }
        let standing = standing(rows);
        let too_many = rows.iter().map(|row| row.ops.len()).sum::<usize>() > MAX_LATER_OPS;
        let places = if too_many {
            None
        } else {
            self.followed(kept, rows, undoes)
        };
        let places = places.ok_or_else(gone)?;
        let charts_changed = rows[1..]
            .iter()
            .any(|row| standing.contains(&row.seq) && row.ops.iter().any(|op| kind_of(op) == "charts"));
        if standing.is_empty() && places.as_they_were() && self.inverses.contains_key(&seq) {
            return Ok(Back::Whole);
        }
        let sheets = kept["sheets"].as_array().map(Vec::as_slice).unwrap_or_default();
        let ids: Vec<u64> = sheets.iter().filter_map(|sheet| sheet[0].as_u64()).collect();
        let steps = kept["steps"].as_array().map(Vec::as_slice).unwrap_or_default();
        if !steps.iter().all(in_bounds) || !within_kept(steps) {
            return Err(gone());
        }
        let stale = self.stale_formulas(sheets, steps, &places);
        // its own formulas may have been typed again where they were, over what is there now
        let retyped = places.retyped && types_formulas(&edit.ops);
        let mut out = Vec::new();
        let mut left = Left::default();
        for step in steps {
            let Some((id, here)) = step["sheetId"]
                .as_u64()
                .and_then(|id| Some((id, places.kept(&ids, id)?)))
            else {
                left.gone = true;
                continue;
            };
            let Some(sheet) = here.sheet else {
                left.gone = true;
                continue;
            };
            if self.data_sheet_name(sheet).is_some() && !matches!(kind_of(step), "width" | "height" | "freeze") {
                continue;
            }
            let stays = |row: i64, column: i64| retyped || stale.contains(&(id, row, column));
            step_now(step, here, sheet, &kept["styles"], &stays, &mut out, &mut left);
            if out.len() > MAX_STEPS {
                return Err(gone());
            }
        }
        let mut left = left.words(self);
        // what the edit itself moved goes back by the room's undo alone, which ends at a save
        let why = if standing.is_empty() && places.as_they_were() {
            "the sheet was saved since"
        } else {
            "something else changed since"
        };
        left.extend(
            kept["moved"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .map(|text| format!("{text} ({why})")),
        );
        if kept["charts"].is_object() {
            let (charts, passed) = charts_back(&kept["charts"], &self.charts, charts_changed);
            left.extend(passed);
            if charts != self.charts {
                if let Err(why) = check_count(&charts) {
                    // with those added since they are more than a document holds: they stay as they are
                    let put_back = charts.iter().filter(|chart| !self.charts.contains(chart));
                    let stay = self
                        .charts
                        .iter()
                        .filter(|chart| !charts.iter().any(|one| one["id"] == chart["id"]));
                    let named = put_back.chain(stay);
                    left.extend(named.map(|chart| format!("the chart {} ({why})", quoted_title(chart))));
                } else {
                    out.push(json!({"op": "charts", "charts": charts}));
                }
            }
        }
        Ok(Back::Steps(out, left))
    }

    /// The sheets followed from the edit of `kept` through the `rows` after it; none when what became of them cannot be told.
    fn followed(&self, kept: &Json, rows: &[LogRow], undoes: &dyn Fn(i64) -> Option<LogRow>) -> Option<Places> {
        let ids = kept["sheets"].as_array()?.iter().filter_map(|sheet| sheet[0].as_u64());
        let worksheets = self.model().workbook.worksheets.iter();
        let now = worksheets.map(|worksheet| u64::from(worksheet.sheet_id)).collect();
        let mut places = Places::new(ids, now);
        for row in rows.iter().skip(1) {
            let target = row.target.unwrap_or(0);
            let followed = match row.kind.as_str() {
                log::UNDO => {
                    let before = rows.iter().find(|row| row.seq == target).cloned();
                    let undone = before.or_else(|| undoes(target))?;
                    // the parts of it that the room passed by did nothing
                    let mut ops = undone.ops;
                    for &part in self.skipped.get(&row.seq).into_iter().flatten() {
                        if let Some(op) = ops.get_mut(part).filter(|op| !kind_of(op).ends_with("Sheet")) {
                            *op = Json::Null;
                        }
                    }
                    let undoes = Row::Undoes {
                        target,
                        steps: self.inverses.get(&target).map(Vec::as_slice),
                        next: target + 1 == row.seq,
                    };
                    places.follow(row.seq, &ops, &undoes)
                }
                log::TAKE_BACK => places.follow(row.seq, &row.ops, &Row::TakesBack(target)),
                _ => places.follow(row.seq, &row.ops, &Row::Done),
            };
            if !followed {
                return None;
            }
        }
        places.settle().then_some(places)
    }

    /// The cells that held a formula before the edit which would not read now what it read then: it names its cells by
    /// their place, and they are elsewhere, or a sheet by a name that is another's or no one's. By the sheet's id, row and
    /// column.
    fn stale_formulas(&self, sheets: &[Json], steps: &[Json], places: &Places) -> HashSet<(u64, i64, i64)> {
        let mut still: HashSet<u64> = HashSet::new();
        let mut gone: Vec<String> = Vec::new();
        for (sheet, since) in sheets.iter().zip(&places.sheets) {
            let name = sheet[1].as_str().unwrap_or_default();
            let named = since.sheet.and_then(|at| self.sheet_name(at));
            if since.still() {
                still.extend(sheet[0].as_u64());
            }
            if !since.still() || named.as_deref() != Some(name) {
                gone.push(name.to_lowercase().replace('\'', "''"));
            }
        }
        // from the last step, which sets back what was there before the edit: one before it sets back what the edit itself
        // left half way, and is written over
        let mut decided: HashSet<(u64, i64, i64)> = HashSet::new();
        let mut stale = HashSet::new();
        for step in steps.iter().rev() {
            let Some(id) = step["sheetId"].as_u64() else { continue };
            let Some((top, left, bottom, right)) = area_of(step).filter(|_| kind_of(step) != "clearFormatting") else {
                continue;
            };
            for row in top..=bottom {
                for column in left..=right {
                    if !decided.insert((id, row, column)) {
                        continue;
                    }
                    let content = step["cells"][index(row - top)][index(column - left)].as_str();
                    let Some(formula) = content.filter(|text| text.starts_with('=')) else {
                        continue;
                    };
                    let formula = formula.to_lowercase();
                    if places.retyped || !still.contains(&id) || gone.iter().any(|name| formula.contains(name)) {
                        stale.insert((id, row, column));
                    }
                }
            }
        }
        stale
    }

    /// Apply the steps that set an edit back ([`Room::steps_back`]), here or in another room of the document that follows
    /// its log: they are not undone in turn.
    pub fn set_back(&mut self, steps: &[Json]) {
        let _ = self.take_back(steps);
        self.rules_passed = 0;
    }
}

/// The charts with an edit's changes set back, but for those changed since, which are named.
fn charts_back(kept: &Json, now: &[Json], changed_since: bool) -> (Vec<Json>, Vec<String>) {
    let list = |key: &str| kept[key].as_array().cloned().unwrap_or_default();
    let (before, after) = (list("before"), list("after"));
    if !changed_since && after == now {
        return (before, Vec::new());
    }
    let find = |charts: &[Json], id: &Json| charts.iter().find(|chart| &chart["id"] == id).cloned();
    let mut out: Vec<Json> = now.to_vec();
    let mut left = Vec::new();
    for was in &after {
        let old = find(&before, &was["id"]);
        if old.as_ref() == Some(was) {
            continue;
        }
        let Some(at) = out.iter().position(|chart| chart["id"] == was["id"]) else {
            continue;
        };
        if &out[at] != was {
            left.push(format!("the chart {}", quoted_title(was)));
        } else if let Some(old) = old {
            out[at] = old;
        } else {
            out.remove(at);
        }
    }
    out.extend(
        before
            .iter()
            .filter(|chart| find(&after, &chart["id"]).is_none() && find(now, &chart["id"]).is_none())
            .cloned(),
    );
    (out, left)
}

/// The cells and sizes left as they are.
#[derive(Default)]
struct Left {
    /// By sheet and column, the rows.
    cells: BTreeMap<(u32, i64), BTreeSet<i64>>,
    sizes: bool,
    gone: bool,
    strayed: bool,
}

impl Left {
    fn words(&self, room: &Room) -> Vec<String> {
        let mut out = Vec::new();
        for ((sheet, column), rows) in &self.cells {
            let name = quote_name(&room.sheet_name(*sheet).unwrap_or_default());
            let column = i32::try_from(*column)
                .ok()
                .and_then(number_to_column)
                .unwrap_or_default();
            let mut runs: Vec<(i64, i64)> = Vec::new();
            for &row in rows {
                match runs.last_mut() {
                    Some(run) if run.1 + 1 == row => run.1 = row,
                    _ => runs.push((row, row)),
                }
            }
            out.extend(runs.into_iter().map(|(first, last)| {
                if first == last {
                    format!("{name}!{column}{first}")
                } else {
                    format!("{name}!{column}{first}:{column}{last}")
                }
            }));
        }
        if out.len() > MAX_LEFT {
            let more = out.len() - MAX_LEFT;
            out.truncate(MAX_LEFT);
            out.push(format!("{more} more places"));
        }
        if self.sizes {
            out.push("widths, heights or frozen panes".to_string());
        }
        if self.gone {
            out.push("a sheet that is no longer there".to_string());
        }
        if self.strayed {
            out.push("cells that were taken out and put back elsewhere".to_string());
        }
        out
    }
}

/// A kept step as the steps that apply to its sheet now, at the place `sheet`: its cells where they are now, without those
/// others changed and those that `stays` says of, which go to `left`.
fn step_now(
    step: &Json,
    since: &Since,
    sheet: u32,
    styles: &Json,
    stays: &dyn Fn(i64, i64) -> bool,
    out: &mut Vec<Json>,
    left: &mut Left,
) {
    let kind = kind_of(step);
    let (row, column) = (int(step, "row", 1), int(step, "column", 1));
    match kind {
        "freeze" => {
            if since.sized(Of::Panes, 1, 1) || !since.still() {
                left.sizes = true;
            } else {
                out.push(json!({"op": kind, "sheet": sheet, "rows": step["rows"], "columns": step["columns"]}));
            }
            return;
        }
        "width" | "height" => {
            let (placed, of, from, end) = if kind == "width" {
                (&since.columns_now, Of::Widths, column, "columnEnd")
            } else {
                (&since.rows_now, Of::Heights, row, "rowEnd")
            };
            let to = int(step, end, from);
            // one that moved apart is not set back as one
            let place = now(placed, from)
                .zip(now(placed, to))
                .filter(|(first, last)| last - first == to - from);
            match place {
                Some((first, last)) if !since.sized(of, from, to) => {
                    let mut sized = json!({"op": kind, "sheet": sheet, kind: step[kind]});
                    sized[if kind == "width" { "column" } else { "row" }] = json!(first);
                    sized[end] = json!(last);
                    out.push(sized);
                }
                _ => left.sizes = true,
            }
            return;
        }
        _ => {}
    }
    let Some(area) = area_of(step) else { return };
    let changed = since.changed(area);
    let columns = index(area.3 - area.1 + 1);
    let places: Vec<Option<i64>> = (area.1..=area.3)
        .map(|column| now(&since.columns_now, column))
        .collect();
    // each row's runs of cells that are set back; rows below each other with the same runs are one block
    let mut blocks: Vec<Block> = Vec::new();
    let mut open = 0;
    for (r, changed) in changed.iter().enumerate() {
        let Some(now_row) = now(&since.rows_now, area.0 + count(r)) else {
            left.strayed |= since.strayed;
            continue;
        };
        let mut runs: Vec<Block> = Vec::new();
        for c in 0..columns {
            let Some(now_column) = places[c] else {
                left.strayed |= since.strayed;
                continue;
            };
            if changed[c] || stays(area.0 + count(r), area.1 + count(c)) {
                left.cells.entry((sheet, now_column)).or_default().insert(now_row);
                continue;
            }
            match runs.last_mut() {
                Some(run) if run.c + run.width == c && run.column + count(run.width) == now_column => run.width += 1,
                _ => runs.push(Block {
                    row: now_row,
                    column: now_column,
                    r,
                    c,
                    width: 1,
                    height: 1,
                }),
            }
        }
        let above = &mut blocks[open..];
        let goes_on = above.len() == runs.len()
            && above.iter().zip(&runs).all(|(above, run)| {
                (above.column, above.c, above.width) == (run.column, run.c, run.width)
                    && above.r + above.height == r
                    && above.row + count(above.height) == now_row
            });
        if goes_on {
            above.iter_mut().for_each(|block| block.height += 1);
        } else {
            open = blocks.len();
            blocks.extend(runs);
        }
    }
    for block in blocks {
        let mut now = json!({"op": kind, "sheet": sheet, "row": block.row, "column": block.column});
        if kind == "restore" {
            let part = |key: &str, value: &dyn Fn(&Json) -> Json| -> Json {
                (block.r..block.r + block.height)
                    .map(|r| {
                        (block.c..block.c + block.width)
                            .map(|c| value(&step[key][r][c]))
                            .collect::<Json>()
                    })
                    .collect()
            };
            now["cells"] = part("cells", &Json::clone);
            now["styles"] = part("styles", &|place| {
                place
                    .as_u64()
                    .and_then(|place| styles.get(usize::try_from(place).ok()?))
                    .cloned()
                    .unwrap_or(Json::Null)
            });
        } else {
            now["width"] = json!(block.width);
            now["height"] = json!(block.height);
        }
        out.push(now);
    }
}

/// Cells of a kept step set back together: where they are now, and where they are in the step (`r`, `c`).
struct Block {
    row: i64,
    column: i64,
    r: usize,
    c: usize,
    width: usize,
    height: usize,
}

fn count(number: usize) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

#[cfg(test)]
#[path = "room_takeback_tests.rs"]
mod tests;
