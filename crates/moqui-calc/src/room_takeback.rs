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
//! apply now: rows, columns and sheets that moved since move the cells with them, and what a later edit changed is left
//! as it is and named. Rows, columns and sheets that the edit itself put in or took out are taken back only while
//! nothing else changed in the document, by the room's own undo ([`super::Room::undo_row`]).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use moqui_core::context::Error;
use moqui_core::workbook::ironcalc::base::expressions::utils::{number_to_column, quote_name};
use serde_json::{json, Value as Json};

use super::Room;
use crate::log::{self, LogRow};

/// The most steps kept of an edit, and the most that set it back.
const MAX_STEPS: usize = 1_000;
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

fn kind_of(op: &Json) -> &str {
    op["op"].as_str().unwrap_or_default()
}

fn int(op: &Json, key: &str, default: i64) -> i64 {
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

/// The rows or the columns of a sheet as they were, and where each is now: runs (`was`, `now`, `len`) in order.
struct Axis(Vec<(i64, i64, i64)>);

impl Axis {
    fn new(size: i64) -> Self {
        Self(vec![(1, 1, size)])
    }

    /// `count` put in before `at`.
    fn insert(&mut self, at: i64, count: i64) {
        let mut runs = Vec::with_capacity(self.0.len() + 1);
        for &(was, now, len) in &self.0 {
            if now >= at {
                runs.push((was, now + count, len));
            } else if now + len <= at {
                runs.push((was, now, len));
            } else {
                let head = at - now;
                runs.push((was, now, head));
                runs.push((was + head, at + count, len - head));
            }
        }
        self.0 = runs;
    }

    /// `count` from `at` taken out.
    fn delete(&mut self, at: i64, count: i64) {
        let end = at + count;
        let mut runs = Vec::with_capacity(self.0.len() + 1);
        for &(was, now, len) in &self.0 {
            let head = (at - now).clamp(0, len);
            if head > 0 {
                runs.push((was, now, head));
            }
            let from = (end - now).clamp(0, len);
            if from < len {
                runs.push((was + from, now + from - count, len - from));
            }
        }
        self.0 = runs;
    }

    /// Where the row or column that was at `was` is now, if it is there.
    fn now(&self, was: i64) -> Option<i64> {
        let at = self.0.partition_point(|run| run.0 <= was).checked_sub(1)?;
        let (from, now, len) = self.0[at];
        (was < from + len).then_some(now + was - from)
    }

    /// The first and last of those now in `from` to `to`, as they were.
    fn was(&self, from: i64, to: i64) -> Option<(i64, i64)> {
        let first = self.0.partition_point(|&(_, now, len)| now + len <= from);
        let end = self.0.partition_point(|&(_, now, _)| now <= to);
        if first >= end {
            return None;
        }
        let (was, now, _) = self.0[first];
        let (last_was, last_now, last_len) = self.0[end - 1];
        Some((was + (from - now).max(0), last_was + (to - last_now).min(last_len - 1)))
    }
}

/// Cells from a first row and column to a last, inclusive.
type Cells = (i64, i64, i64, i64);

/// What became of a sheet since an edit: its place, its rows and columns, and the cells and sizes others changed, as they
/// were named then.
struct Since {
    sheet: Option<i64>,
    rows: Axis,
    columns: Axis,
    touched: Vec<Cells>,
    heights: Vec<(i64, i64)>,
    widths: Vec<(i64, i64)>,
    frozen: bool,
    moved: bool,
    /// The cells that held a formula before the edit: what it reads is elsewhere once rows, columns or sheets moved.
    formulas: HashSet<(i64, i64)>,
}

impl Since {
    fn new(sheet: i64) -> Self {
        Self {
            sheet: Some(sheet),
            rows: Axis::new(super::SHEET_ROWS),
            columns: Axis::new(super::SHEET_COLUMNS),
            touched: Vec::new(),
            heights: Vec::new(),
            widths: Vec::new(),
            frozen: false,
            moved: false,
            formulas: HashSet::new(),
        }
    }

    /// Follow an edit: what it moved, and with `counts` what it changed. `back` when it was taken back.
    fn follow(&mut self, op: &Json, counts: bool, back: bool) {
        let Some(here) = self.sheet else { return };
        let (kind, sheet) = (kind_of(op), int(op, "sheet", 0));
        match kind {
            "deleteSheet" => {
                self.moved = true;
                self.sheet = match (back, sheet.cmp(&here)) {
                    (false, std::cmp::Ordering::Equal) => None,
                    (false, std::cmp::Ordering::Less) => Some(here - 1),
                    (true, std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => Some(here + 1),
                    _ => Some(here),
                };
            }
            "moveSheet" => {
                self.moved = true;
                let (from, to) = if back {
                    (int(op, "to", 0), sheet)
                } else {
                    (sheet, int(op, "to", 0))
                };
                self.sheet = Some(if here == from {
                    to
                } else if from < here && here <= to {
                    here - 1
                } else if to <= here && here < from {
                    here + 1
                } else {
                    here
                });
            }
            "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns" => {
                // a formula set back reads other cells by their place, on whichever sheet they are
                self.moved = true;
                if sheet == here {
                    let (axis, at) = if kind.ends_with("Rows") {
                        (&mut self.rows, int(op, "row", 1))
                    } else {
                        (&mut self.columns, int(op, "column", 1))
                    };
                    let count = int(op, "count", 1).max(1);
                    if kind.starts_with("insert") == back {
                        axis.delete(at, count);
                    } else {
                        axis.insert(at, count);
                    }
                }
            }
            "freeze" if sheet == here && counts => self.frozen = true,
            "width" if sheet == here && counts => {
                let from = int(op, "column", 1);
                self.widths.extend(self.columns.was(from, int(op, "columnEnd", from)));
            }
            "height" if sheet == here && counts => {
                let from = int(op, "row", 1);
                self.heights.extend(self.rows.was(from, int(op, "rowEnd", from)));
            }
            _ if sheet == here && counts => {
                let Some((top, left, bottom, right)) = area_of(op) else {
                    return;
                };
                if let (Some((top, bottom)), Some((left, right))) =
                    (self.rows.was(top, bottom), self.columns.was(left, right))
                {
                    self.touched.push((top, left, bottom, right));
                }
            }
            _ => {}
        }
    }

    /// Which cells of an area others changed, by row and column of it.
    fn changed(&self, (top, left, bottom, right): Cells) -> Vec<Vec<bool>> {
        let (rows, columns) = (index(bottom - top + 1), index(right - left + 1));
        // each area others changed counted at its corners, then summed over the rows and the columns
        let mut counts = vec![vec![0_i64; columns + 1]; rows + 1];
        for &(from_row, from_column, to_row, to_column) in &self.touched {
            let (r1, r2) = (from_row.max(top) - top, to_row.min(bottom) - top + 1);
            let (c1, c2) = (from_column.max(left) - left, to_column.min(right) - left + 1);
            if r1 >= r2 || c1 >= c2 {
                continue;
            }
            counts[index(r1)][index(c1)] += 1;
            counts[index(r1)][index(c2)] -= 1;
            counts[index(r2)][index(c1)] -= 1;
            counts[index(r2)][index(c2)] += 1;
        }
        let mut above = vec![0_i64; columns + 1];
        counts
            .iter()
            .take(rows)
            .map(|row| {
                let mut across = 0;
                row.iter()
                    .zip(&mut above)
                    .take(columns)
                    .map(|(count, above)| {
                        *above += count;
                        across += *above;
                        across > 0
                    })
                    .collect()
            })
            .collect()
    }
}

fn index(number: i64) -> usize {
    usize::try_from(number).unwrap_or(0)
}

/// The cells an edit changes, none for one that changes no cell's content or style.
fn area_of(op: &Json) -> Option<Cells> {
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
        let named = applied.iter().any(|op| kind_of(op) == "renameSheet");
        let moved: Vec<String> = applied
            .iter()
            .filter(|op| !(named && kind_of(op) == "addSheet"))
            .filter_map(|op| self.moved_text(op))
            .collect();
        let mut kept = json!({"seq": seq, "steps": steps, "styles": styles, "moved": moved});
        if applied.iter().any(|op| kind_of(op) == "charts") {
            kept["charts"] = json!({"before": charts, "after": self.charts});
        }
        Some(kept)
    }

    /// What an edit that moves rows, columns or sheets did, in words; none for another.
    fn moved_text(&self, op: &Json) -> Option<String> {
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
        if standing.is_empty() && self.inverses.contains_key(&seq) {
            return Ok(Back::Whole);
        }
        if rows.iter().map(|row| row.ops.len()).sum::<usize>() > MAX_LATER_OPS {
            return Err(gone());
        }
        let mut since: BTreeMap<u64, Since> = BTreeMap::new();
        let steps = kept["steps"].as_array().map(Vec::as_slice).unwrap_or_default();
        // from the last step, which sets back what was there before the edit: one before it sets back what the edit itself
        // left half way, and is written over
        let mut decided: HashSet<(u64, i64, i64)> = HashSet::new();
        for step in steps.iter().rev() {
            let Some(id) = step["sheetId"].as_u64() else { continue };
            let sheet = since.entry(id).or_insert_with(|| Since::new(int(step, "sheet", 0)));
            let Some((top, left, bottom, right)) = area_of(step).filter(|_| kind_of(step) != "clearFormatting") else {
                continue;
            };
            for row in top..=bottom {
                for column in left..=right {
                    if decided.insert((id, row, column)) {
                        let content = step["cells"][index(row - top)][index(column - left)].as_str();
                        if content.is_some_and(|text| text.starts_with('=')) {
                            sheet.formulas.insert((row, column));
                        }
                    }
                }
            }
        }
        let mut charts_changed = false;
        for row in &rows[1..] {
            let counts = standing.contains(&row.seq);
            let target = (row.kind == log::UNDO).then(|| row.target.unwrap_or(0));
            let before = target.map(|target| {
                rows.iter()
                    .find(|row| row.seq == target)
                    .cloned()
                    .or_else(|| undoes(target))
            });
            let ops = match &before {
                None => &row.ops,
                Some(Some(undone)) => &undone.ops,
                Some(None) => return Err(gone()),
            };
            let back = before.is_some();
            let mut follow = |op: &Json| {
                charts_changed |= counts && kind_of(op) == "charts";
                for sheet in since.values_mut() {
                    sheet.follow(op, counts, back);
                }
            };
            if back {
                ops.iter().rev().for_each(&mut follow);
            } else {
                ops.iter().for_each(&mut follow);
            }
        }
        // a sheet whose place does not come out as the workbook has it is not one to write by place
        for (id, sheet) in &mut since {
            let place = self
                .model()
                .workbook
                .worksheets
                .iter()
                .position(|worksheet| u64::from(worksheet.sheet_id) == *id)
                .and_then(|place| i64::try_from(place).ok());
            if sheet.sheet != place {
                sheet.sheet = None;
            }
        }
        let mut out = Vec::new();
        let mut left = Left::default();
        for step in steps {
            let Some(here) = step["sheetId"].as_u64().and_then(|id| since.get(&id)) else {
                continue;
            };
            let Some(sheet) = here.sheet.and_then(|sheet| u32::try_from(sheet).ok()) else {
                left.gone = true;
                continue;
            };
            if self.data_sheet_name(sheet).is_some() && !matches!(kind_of(step), "width" | "height" | "freeze") {
                continue;
            }
            step_now(step, here, sheet, &kept["styles"], &mut out, &mut left);
            if out.len() > MAX_STEPS {
                return Err(gone());
            }
        }
        let mut left = left.words(self);
        left.extend(
            kept["moved"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|text| text.as_str().map(str::to_string)),
        );
        if kept["charts"].is_object() {
            let (charts, passed) = charts_back(&kept["charts"], &self.charts, charts_changed);
            if charts != self.charts {
                out.push(json!({"op": "charts", "charts": charts}));
            }
            left.extend(passed);
        }
        Ok(Back::Steps(out, left))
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
            left.push(format!("the chart {}", chart_name(was)));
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

fn chart_name(chart: &Json) -> String {
    let title: String = chart["title"].as_str().unwrap_or_default().chars().take(60).collect();
    json!(title).to_string()
}

/// The cells and sizes left as they are.
#[derive(Default)]
struct Left {
    /// By sheet and column, the rows.
    cells: BTreeMap<(u32, i64), BTreeSet<i64>>,
    sizes: bool,
    gone: bool,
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
        out
    }
}

/// A kept step as the steps that apply to its sheet now, at the place `sheet`: its cells where they are now, without those
/// others changed, which go to `left`.
fn step_now(step: &Json, since: &Since, sheet: u32, styles: &Json, out: &mut Vec<Json>, left: &mut Left) {
    let kind = kind_of(step);
    let (row, column) = (int(step, "row", 1), int(step, "column", 1));
    match kind {
        "freeze" => {
            if since.frozen || since.moved {
                left.sizes = true;
            } else {
                out.push(json!({"op": kind, "sheet": sheet, "rows": step["rows"], "columns": step["columns"]}));
            }
            return;
        }
        "width" | "height" => {
            let (axis, sized, from, end) = if kind == "width" {
                (&since.columns, &since.widths, column, "columnEnd")
            } else {
                (&since.rows, &since.heights, row, "rowEnd")
            };
            let to = int(step, end, from);
            // one that moved apart is not set back as one
            let place = axis
                .now(from)
                .zip(axis.now(to))
                .filter(|(first, last)| last - first == to - from);
            match place {
                Some((first, last)) if !sized.iter().any(|run| run.0 <= to && from <= run.1) => {
                    let mut now = json!({"op": kind, "sheet": sheet, kind: step[kind]});
                    now[if kind == "width" { "column" } else { "row" }] = json!(first);
                    now[end] = json!(last);
                    out.push(now);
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
    let places: Vec<Option<i64>> = (area.1..=area.3).map(|column| since.columns.now(column)).collect();
    // each row's runs of cells that are set back; rows below each other with the same runs are one block
    let mut blocks: Vec<Block> = Vec::new();
    let mut open = 0;
    for (r, changed) in changed.iter().enumerate() {
        let Some(now_row) = since.rows.now(area.0 + count(r)) else {
            continue;
        };
        let mut runs: Vec<Block> = Vec::new();
        for c in 0..columns {
            let Some(now_column) = places[c] else { continue };
            // a formula set back would read cells that are elsewhere now
            let stale = since.moved && since.formulas.contains(&(area.0 + count(r), area.1 + count(c)));
            if changed[c] || stale {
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
