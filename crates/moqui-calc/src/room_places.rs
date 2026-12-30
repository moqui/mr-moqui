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

//! Where the cells that an edit changed are now, and which of them others changed since: the log's rows after the edit
//! followed one by one ([`Places::follow`]), each as the room applied it. An undo is applied at the place it names, not
//! where its cells went, so it is followed there: a deletion undone puts the rows, columns or sheet back with what they
//! held, and sheets have the engine's ids, which a sheet put back does not keep.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value as Json;

use super::takeback::{area_of, int, kind_of, Cells};

/// An op of the log: the row's edit, and its place among the row's ops.
pub(super) type Key = (i64, usize);

/// The rows or the columns of a sheet as they were, and where each is now: runs (`was`, `now`, `len`) in the order they
/// are in now.
pub(super) struct Axis {
    runs: Vec<(i64, i64, i64)>,
    size: i64,
}

impl Axis {
    pub(super) fn new(size: i64) -> Self {
        Self {
            runs: vec![(1, 1, size)],
            size,
        }
    }

    /// `count` put in before `at`.
    pub(super) fn insert(&mut self, at: i64, count: i64) {
        let mut runs = Vec::with_capacity(self.runs.len() + 1);
        for &(was, now, len) in &self.runs {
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
        self.runs = runs;
    }

    /// `count` from `at` taken out: which they were, as runs of where they were, how far after `at`, and how many.
    pub(super) fn delete(&mut self, at: i64, count: i64) -> Vec<(i64, i64, i64)> {
        let end = at + count;
        let mut runs = Vec::with_capacity(self.runs.len() + 1);
        let mut out = Vec::new();
        for &(was, now, len) in &self.runs {
            let head = (at - now).clamp(0, len);
            if head > 0 {
                runs.push((was, now, head));
            }
            let from = (end - now).clamp(0, len);
            if from > head {
                out.push((was + head, now + head - at, from - head));
            }
            if from < len {
                runs.push((was + from, now + from - count, len - from));
            }
        }
        self.runs = runs;
        out
    }

    /// `count` put in before `at`, some of which are those that [`Axis::delete`] took out there.
    fn put_back(&mut self, at: i64, count: i64, gone: &[(i64, i64, i64)]) {
        self.insert(at, count);
        self.runs
            .extend(gone.iter().map(|&(was, offset, len)| (was, at + offset, len)));
        self.runs.sort_unstable_by_key(|run| run.1);
        // runs that go on from each other are one, so an axis all back is as it was
        self.runs.dedup_by(|next, run| {
            let goes_on = run.0 + run.2 == next.0 && run.1 + run.2 == next.1;
            if goes_on {
                run.2 += next.2;
            }
            goes_on
        });
    }

    /// Those now in `from` to `to`, as runs of the first and last as they were.
    pub(super) fn was(&self, from: i64, to: i64) -> Vec<(i64, i64)> {
        let first = self.runs.partition_point(|&(_, now, len)| now + len <= from);
        self.runs[first..]
            .iter()
            .take_while(|run| run.1 <= to)
            .map(|&(was, now, len)| (was + (from - now).max(0), was + (to - now).min(len - 1)))
            .collect()
    }

    /// Whether each is where it was.
    fn still(&self) -> bool {
        self.runs
            .iter()
            .all(|&(was, now, len)| was == now && (was, len) == (1, self.size))
    }

    /// The runs in the order they were in, for [`now`].
    fn placed(&self) -> Vec<(i64, i64, i64)> {
        let mut runs = self.runs.clone();
        runs.sort_unstable();
        runs
    }
}

/// Where the row or column that was at `was` is now, if it is there, by the runs of [`Axis::placed`].
pub(super) fn now(placed: &[(i64, i64, i64)], was: i64) -> Option<i64> {
    let at = placed.partition_point(|run| run.0 <= was).checked_sub(1)?;
    let (from, now, len) = placed[at];
    (was < from + len).then_some(now + was - from)
}

/// What a change is of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Of {
    Cells,
    Widths,
    Heights,
    Panes,
}

/// What an op changed, as it was named at the edit followed from: areas of cells, or runs of columns or rows.
#[derive(PartialEq, Debug)]
struct Touch {
    of: Of,
    areas: Vec<Cells>,
    /// What of it was taken back since.
    off: Vec<Cells>,
}

/// What became of a sheet since an edit.
pub(super) struct Since {
    /// Its place now; none when it is gone.
    pub(super) sheet: Option<u32>,
    rows: Axis,
    columns: Axis,
    /// Rows or columns taken out were put back once the others, or the sheets, had moved: what they held is elsewhere.
    pub(super) strayed: bool,
    pub(super) rows_now: Vec<(i64, i64, i64)>,
    pub(super) columns_now: Vec<(i64, i64, i64)>,
    touched: BTreeMap<Key, Touch>,
}

fn meet(a: Cells, b: Cells) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

impl Since {
    fn new() -> Self {
        Self {
            sheet: None,
            rows: Axis::new(super::SHEET_ROWS),
            columns: Axis::new(super::SHEET_COLUMNS),
            strayed: false,
            rows_now: Vec::new(),
            columns_now: Vec::new(),
            touched: BTreeMap::new(),
        }
    }

    /// Whether its rows and columns are where they were.
    pub(super) fn still(&self) -> bool {
        self.rows.still() && self.columns.still()
    }

    /// Whether nothing of it is changed.
    fn untouched(&self) -> bool {
        self.touched.values().all(|touch| {
            let back = |&area: &Cells| changed_of(&[touch], area).iter().flatten().all(|on| !on);
            !touch.off.is_empty() && touch.areas.iter().all(back)
        })
    }

    /// What `op` changes here, as it was named then; none for an op that changes nothing with a place.
    fn touch_of(&self, op: &Json) -> Option<(Of, Vec<Cells>)> {
        let whole = i64::MAX;
        Some(match kind_of(op) {
            "freeze" => (Of::Panes, vec![(1, 1, whole, whole)]),
            "width" => {
                let from = int(op, "column", 1);
                let runs = self.columns.was(from, int(op, "columnEnd", from));
                (Of::Widths, runs.into_iter().map(|(a, b)| (1, a, whole, b)).collect())
            }
            "height" => {
                let from = int(op, "row", 1);
                let runs = self.rows.was(from, int(op, "rowEnd", from));
                (Of::Heights, runs.into_iter().map(|(a, b)| (a, 1, b, whole)).collect())
            }
            _ => {
                let (top, left, bottom, right) = area_of(op)?;
                let columns = self.columns.was(left, right);
                let rows = self.rows.was(top, bottom).into_iter();
                let areas = rows.flat_map(|(top, bottom)| columns.iter().map(move |&(l, r)| (top, l, bottom, r)));
                (Of::Cells, areas.collect())
            }
        })
    }

    fn touch(&mut self, key: Key, op: &Json) {
        if let Some((of, areas)) = self.touch_of(op).filter(|(_, areas)| !areas.is_empty()) {
            let off = Vec::new();
            self.touched.insert(key, Touch { of, areas, off });
        }
    }

    /// `op` of `undone` taken back at the place it names, by the undo `by`: nothing of it is left when that is where its
    /// cells are and nobody changed them after it.
    fn untouch(&mut self, undone: Key, by: Key, op: &Json) {
        let Some((of, areas)) = self.touch_of(op) else { return };
        let same = self
            .touched
            .get(&undone)
            .is_some_and(|touch| touch.of == of && touch.areas == areas && touch.off.is_empty());
        let later = || {
            self.touched
                .range((std::ops::Bound::Excluded(undone), std::ops::Bound::Unbounded))
                .any(|(_, touch)| {
                    touch.of == of && touch.areas.iter().any(|one| areas.iter().any(|area| meet(*one, *area)))
                })
        };
        if same && !later() {
            self.touched.remove(&undone);
        } else {
            self.touch(by, op);
        }
    }

    /// The step `op` took back a part of the edit `target`.
    fn take_off(&mut self, target: i64, op: &Json) {
        let Some((of, areas)) = self.touch_of(op) else { return };
        for (_, touch) in self.touched.range_mut((target, 0)..=(target, usize::MAX)) {
            if touch.of == of {
                touch.off.extend(&areas);
            }
        }
    }

    /// Which cells of an area others changed, by row and column of it.
    pub(super) fn changed(&self, area: Cells) -> Vec<Vec<bool>> {
        let cells: Vec<&Touch> = self.touched.values().filter(|touch| touch.of == Of::Cells).collect();
        changed_of(&cells, area)
    }

    /// Whether others changed the sizes of any of the columns or rows from `from` to `to`, or the frozen panes.
    pub(super) fn sized(&self, of: Of, from: i64, to: i64) -> bool {
        let at = if of == Of::Widths {
            (1, from, 1, to)
        } else {
            (from, 1, to, 1)
        };
        self.touched
            .values()
            .any(|touch| touch.of == of && changed_of(&[touch], at).iter().flatten().any(|on| *on))
    }
}

/// How many of `areas` each cell of an area is in.
fn covered<'a>(areas: impl Iterator<Item = &'a Cells>, (top, left, bottom, right): Cells) -> Vec<Vec<i64>> {
    let (rows, columns) = (index(bottom - top + 1), index(right - left + 1));
    // each counted at its corners, then summed over the rows and the columns
    let mut counts = vec![vec![0_i64; columns + 1]; rows + 1];
    for &(from_row, from_column, to_row, to_column) in areas {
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
    counts.truncate(rows);
    let mut above = vec![0_i64; columns];
    for row in &mut counts {
        row.truncate(columns);
        let mut across = 0;
        for (count, above) in row.iter_mut().zip(&mut above) {
            across += *count;
            *above += across;
            *count = *above;
        }
    }
    counts
}

/// Which cells of an area the `touched` changed, but for what of each was taken back.
fn changed_of(touched: &[&Touch], area: Cells) -> Vec<Vec<bool>> {
    // a change of whole rows or columns is looked at along its own size
    let area = (
        area.0,
        area.1,
        if area.2 == i64::MAX { area.0 } else { area.2 },
        if area.3 == i64::MAX { area.1 } else { area.3 },
    );
    let whole = touched.iter().filter(|touch| touch.off.is_empty());
    let mut changed: Vec<Vec<bool>> = covered(whole.flat_map(|touch| &touch.areas), area)
        .into_iter()
        .map(|row| row.into_iter().map(|count| count > 0).collect())
        .collect();
    for touch in touched.iter().filter(|touch| !touch.off.is_empty()) {
        let (on, off) = (covered(touch.areas.iter(), area), covered(touch.off.iter(), area));
        for (changed, (on, off)) in changed.iter_mut().zip(on.iter().zip(&off)) {
            for (changed, (on, off)) in changed.iter_mut().zip(on.iter().zip(off)) {
                *changed |= *on > 0 && *off == 0;
            }
        }
    }
    changed
}

pub(super) fn index(number: i64) -> usize {
    usize::try_from(number).unwrap_or(0)
}

/// What a deletion took, to be put back by its undo.
enum Gone {
    /// Rows or columns of it, and where its columns or rows were then.
    Lines(Vec<(i64, i64, i64)>, Vec<(i64, i64, i64)>),
    Sheet,
}

/// The sheets of a document from an edit on.
pub(super) struct Places {
    /// The sheets in order, each the engine's id and which of `sheets` it is.
    order: Vec<(u64, usize)>,
    /// How many there were at the edit: the first of `sheets`.
    kept: usize,
    pub(super) sheets: Vec<Since>,
    gone: HashMap<Key, (usize, Gone)>,
    /// The engine's id of the sheet an op added or moved.
    named: HashMap<Key, u64>,
    /// The engine's ids of the sheets there are now.
    ids: Vec<u64>,
    /// A deletion of rows, columns or a sheet was undone after something else was done: its undo types again every
    /// formula there was, where it was then.
    pub(super) retyped: bool,
}

/// What a row of the log does to the places.
pub(super) enum Row<'a> {
    /// Its ops as they are.
    Done,
    /// They take back a part of an edit.
    TakesBack(i64),
    /// They are the ops of the edit `target`, undone: with `steps`, what the room did to undo them when it still knows,
    /// and whether nothing came between the two.
    Undoes {
        target: i64,
        steps: Option<&'a [Json]>,
        next: bool,
    },
}

impl Places {
    /// The sheets with the engine's ids `ids`, in order, to be followed to those with the ids `now`.
    pub(super) fn new(ids: impl Iterator<Item = u64>, now: Vec<u64>) -> Self {
        let order: Vec<(u64, usize)> = ids.enumerate().map(|(at, id)| (id, at)).collect();
        Self {
            kept: order.len(),
            sheets: order.iter().map(|_| Since::new()).collect(),
            order,
            gone: HashMap::new(),
            named: HashMap::new(),
            ids: now,
            retyped: false,
        }
    }

    /// The sheet that had the engine's id `id` at the edit.
    pub(super) fn kept(&self, ids: &[u64], id: u64) -> Option<&Since> {
        ids.iter().position(|one| *one == id).and_then(|at| self.sheets.get(at))
    }

    /// Follow the row `seq` of the log. False when what it did cannot be known.
    pub(super) fn follow(&mut self, seq: i64, ops: &[Json], row: &Row<'_>) -> bool {
        match row {
            Row::Done => ops.iter().enumerate().all(|(part, op)| self.done((seq, part), op)),
            Row::TakesBack(target) => {
                for (part, op) in ops.iter().enumerate() {
                    let Some(sheet) = self.sheet_at(op) else { continue };
                    if sheet
                        .touched
                        .range((*target, 0)..=(*target, usize::MAX))
                        .next()
                        .is_some()
                    {
                        sheet.take_off(*target, op);
                    } else {
                        sheet.touch((seq, part), op);
                    }
                }
                true
            }
            Row::Undoes { target, steps, next } => {
                if !next && ops.iter().any(|op| kind_of(op).starts_with("delete")) {
                    self.retyped = true;
                }
                // the sheet's id that the steps of an op name
                let named = |part: usize| {
                    (*steps)?
                        .iter()
                        .filter(|step| step["part"].as_u64() == u64::try_from(part).ok())
                        .find_map(|step| step["sheetId"].as_u64())
                };
                ops.iter()
                    .enumerate()
                    .rev()
                    .all(|(part, op)| self.undone((*target, part), (seq, part), op, named(part)))
            }
        }
    }

    fn sheet_at(&mut self, op: &Json) -> Option<&mut Since> {
        let at = usize::try_from(int(op, "sheet", 0)).ok()?;
        let (_, sheet) = *self.order.get(at)?;
        self.sheets.get_mut(sheet)
    }

    /// Another sheet, at the end, as the engine adds one.
    fn add(&mut self, sheet: Option<usize>) -> u64 {
        let id = self.order.iter().map(|one| one.0).max().unwrap_or(0).max(1) + 1;
        let sheet = sheet.unwrap_or_else(|| {
            self.sheets.push(Since::new());
            self.sheets.len() - 1
        });
        self.order.push((id, sheet));
        id
    }

    fn shift(&mut self, from: usize, to: i64) {
        if from < self.order.len() {
            let sheet = self.order.remove(from);
            self.order.insert(index(to).min(self.order.len()), sheet);
        }
    }

    fn done(&mut self, key: Key, op: &Json) -> bool {
        let kind = kind_of(op);
        let at = index(int(op, "sheet", 0));
        match kind {
            "addSheet" => {
                let id = self.add(None);
                self.named.insert(key, id);
            }
            "deleteSheet" if at < self.order.len() => {
                let (_, sheet) = self.order.remove(at);
                self.gone.insert(key, (sheet, Gone::Sheet));
            }
            "moveSheet" => {
                if let Some(&(id, _)) = self.order.get(at) {
                    self.named.insert(key, id);
                }
                self.shift(at, int(op, "to", 0));
            }
            "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns" => {
                let Some(&(_, at)) = self.order.get(at) else {
                    return true;
                };
                let (axis, across, from, count) = self.sheets[at].lines(op);
                if kind.starts_with("insert") {
                    axis.insert(from, count);
                } else {
                    let gone = Gone::Lines(axis.delete(from, count), across.runs.clone());
                    self.gone.insert(key, (at, gone));
                }
            }
            _ => {
                if let Some(sheet) = self.sheet_at(op) {
                    sheet.touch(key, op);
                }
            }
        }
        true
    }

    fn undone(&mut self, undone: Key, by: Key, op: &Json, named: Option<u64>) -> bool {
        let kind = kind_of(op);
        let at = index(int(op, "sheet", 0));
        let named = self.named.get(&undone).copied().or(named);
        match kind {
            "addSheet" => {
                // one added before the edit, when the room no longer knows which: the one that is not there now
                let missing = || {
                    let mut missing = self.order.iter().map(|one| one.0).filter(|id| !self.ids.contains(id));
                    missing.next().filter(|_| missing.next().is_none())
                };
                let Some(id) = named.or_else(missing) else { return false };
                // the engine keeps the last sheet there is
                if self.order.len() > 1 {
                    self.order.retain(|one| one.0 != id);
                }
            }
            "deleteSheet" => {
                // what it held is put back at the place it had, which is another sheet's when there are fewer now
                let back = at <= self.order.len();
                let sheet = self.gone.remove(&undone).map(|(sheet, _)| sheet).filter(|_| back);
                self.add(sheet);
                if back {
                    self.shift(self.order.len() - 1, int(op, "sheet", 0));
                }
            }
            "moveSheet" => {
                let Some(id) = named else { return false };
                if let Some(from) = self.order.iter().position(|one| one.0 == id) {
                    self.shift(from, int(op, "sheet", 0));
                }
            }
            "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns" => {
                let Some(&(_, sheet)) = self.order.get(at) else {
                    return true;
                };
                let gone = self.gone.remove(&undone);
                let (axis, across, from, count) = self.sheets[sheet].lines(op);
                let (gone, strayed) = match gone {
                    Some((of, Gone::Lines(gone, then))) if of == sheet && then == across.runs => (gone, None),
                    Some((of, _)) => (Vec::new(), Some(of)),
                    None => (Vec::new(), None),
                };
                if kind.starts_with("insert") {
                    axis.delete(from, count);
                } else {
                    axis.put_back(from, count, &gone);
                }
                if let Some(of) = strayed {
                    self.sheets[of].strayed = true;
                }
            }
            _ => {
                if let Some(sheet) = self.sheet_at(op) {
                    sheet.untouch(undone, by, op);
                }
            }
        }
        true
    }

    /// The end: each sheet is given its place. False when the sheets do not come out as the workbook has them.
    pub(super) fn settle(&mut self) -> bool {
        if !self.order.iter().map(|one| &one.0).eq(&self.ids) {
            return false;
        }
        for (place, &(_, sheet)) in self.order.iter().enumerate() {
            self.sheets[sheet].sheet = u32::try_from(place).ok();
        }
        for sheet in &mut self.sheets {
            sheet.rows_now = sheet.rows.placed();
            sheet.columns_now = sheet.columns.placed();
        }
        true
    }

    /// What the ops `ops`, followed as one row, changed on the sheet that was at `at`, and the rows and columns they took
    /// out of it, as they were before: all of it when they took the sheet out.
    pub(super) fn written(&self, at: usize, ops: &[Json]) -> Vec<Cells> {
        let Some(sheet) = self.sheets.get(at) else {
            return Vec::new();
        };
        let mut areas: Vec<Cells> = sheet.touched.values().flat_map(|touch| touch.areas.clone()).collect();
        for ((_, part), (of, gone)) in &self.gone {
            if *of != at {
                continue;
            }
            let lines = match gone {
                Gone::Lines(lines, _) => lines,
                Gone::Sheet => {
                    areas.push((1, 1, i64::MAX, i64::MAX));
                    continue;
                }
            };
            let rows = ops.get(*part).is_some_and(|op| kind_of(op).ends_with("Rows"));
            areas.extend(lines.iter().map(|&(was, _, len)| {
                if rows {
                    (was, 1, was + len - 1, i64::MAX)
                } else {
                    (1, was, i64::MAX, was + len - 1)
                }
            }));
        }
        areas
    }

    /// Whether the sheets are those of the edit, each as it was then.
    pub(super) fn as_they_were(&self) -> bool {
        !self.retyped
            && self.order.len() == self.kept
            && self.order.iter().enumerate().all(|(at, one)| at == one.1)
            && self.sheets[..self.kept]
                .iter()
                .all(|sheet| sheet.still() && sheet.untouched())
    }
}

impl Since {
    /// The axis an op of rows or columns moves, the one across it, where, and how many.
    fn lines(&mut self, op: &Json) -> (&mut Axis, &Axis, i64, i64) {
        let count = int(op, "count", 1).max(1);
        if kind_of(op).ends_with("Rows") {
            (&mut self.rows, &self.columns, int(op, "row", 1), count)
        } else {
            (&mut self.columns, &self.rows, int(op, "column", 1), count)
        }
    }
}
