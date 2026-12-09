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

//! Waves across cells (plan 16 §4.5) and the start gates.
//!
//! - [`plan`]: staging, a one-box in the canary cell, the rest of the canary cell and one low-traffic cell, one
//!   high-traffic cell, 25% of the rest, then the rest. A group changes at most one cell per cloud; a wave 5 group
//!   changes at most 3 cells.
//! - [`WaveRun`]: start a group, bake it, record the actual bake time and sample. An alarm rolls back every started
//!   cell and stops the unstarted ones, with no person in the loop.
//! - [`may_start`]: no rollout in a cell with an open S0 or S1 or no error budget left, unless a fast path has two
//!   senior approvals and no other fast path runs. A normal rollout starts only inside the deploy window.

use jiff::civil::{Date, Weekday};
use jiff::Timestamp;

const HOUR_MS: i64 = 3_600_000;

/// The traffic class of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Traffic {
    Low,
    High,
}

/// One cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub id: String,
    pub cloud: String,
    pub staging: bool,
    pub canary: bool,
    pub traffic: Traffic,
}

/// Cells that change together, and the bake after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub wave: u8,
    pub cells: Vec<String>,
    /// Wave 1: one member and at most 10% of the canary cell's runs.
    pub one_box: bool,
    pub bake_ms: i64,
    pub min_runs: u64,
    /// Wave 0 bakes until the full test suite passes.
    pub needs_tests: bool,
}

fn group(wave: u8, cells: Vec<String>, bake_h: i64, min_runs: u64) -> Group {
    Group {
        wave,
        cells,
        one_box: false,
        bake_ms: bake_h * HOUR_MS,
        min_runs,
        needs_tests: false,
    }
}

/// Split cells into groups with at most one cell per cloud and at most `max` cells.
fn by_cloud(cells: &[&Cell], max: usize) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<&Cell>> = Vec::new();
    for cell in cells {
        let slot = groups
            .iter_mut()
            .find(|g| g.len() < max && g.iter().all(|c| c.cloud != cell.cloud));
        match slot {
            Some(g) => g.push(cell),
            None => groups.push(vec![cell]),
        }
    }
    groups
        .into_iter()
        .map(|g| g.into_iter().map(|c| c.id.clone()).collect())
        .collect()
}

/// The wave plan, in order. Cells sort by ID inside each choice, so the plan is the same each time.
#[must_use]
pub fn plan(cells: &[Cell]) -> Vec<Group> {
    let mut sorted: Vec<&Cell> = cells.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    let mut out = Vec::new();
    let staging: Vec<String> = sorted.iter().filter(|c| c.staging).map(|c| c.id.clone()).collect();
    if !staging.is_empty() {
        out.push(Group {
            needs_tests: true,
            ..group(0, staging, 0, 0)
        });
    }
    let mut rest: Vec<&Cell> = sorted.iter().copied().filter(|c| !c.staging).collect();
    if let Some(pos) = rest.iter().position(|c| c.canary) {
        let canary = rest.remove(pos);
        out.push(Group {
            one_box: true,
            ..group(1, vec![canary.id.clone()], 1, 100)
        });
        out.push(group(2, vec![canary.id.clone()], 12, 0));
    }
    if let Some(pos) = rest.iter().position(|c| c.traffic == Traffic::Low) {
        let low = rest.remove(pos);
        out.push(group(2, vec![low.id.clone()], 12, 0));
    }
    if let Some(pos) = rest.iter().position(|c| c.traffic == Traffic::High) {
        let high = rest.remove(pos);
        out.push(group(3, vec![high.id.clone()], 4, 0));
    }
    let quarter = rest.len().div_ceil(4);
    let (four, five) = rest.split_at(quarter);
    for cells in by_cloud(four, usize::MAX) {
        out.push(group(4, cells, 2, 0));
    }
    for cells in by_cloud(five, 3) {
        out.push(group(5, cells, 2, 0));
    }
    out
}

/// The state of a wave run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveStatus {
    Running,
    RolledBack,
    Done,
}

/// The actual bake of one group (§4.5 rule 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BakeRecord {
    pub cells: Vec<String>,
    pub bake_ms: i64,
    pub runs: u64,
}

/// One rollout across cells.
#[derive(Debug, Clone)]
pub struct WaveRun {
    pub groups: Vec<Group>,
    pub status: WaveStatus,
    next: usize,
    current: Option<(usize, i64)>,
    pub records: Vec<BakeRecord>,
    started: Vec<String>,
    /// A fast path cuts each bake to a quarter.
    pub fast_path: bool,
}

impl WaveRun {
    #[must_use]
    pub fn new(groups: Vec<Group>) -> Self {
        Self {
            groups,
            status: WaveStatus::Running,
            next: 0,
            current: None,
            records: Vec::new(),
            started: Vec::new(),
            fast_path: false,
        }
    }

    /// Start the next group. `None` while a group bakes, after a rollback, or at the end.
    pub fn begin(&mut self, now: i64) -> Option<&Group> {
        if self.status != WaveStatus::Running || self.current.is_some() {
            return None;
        }
        let Some(group) = self.groups.get(self.next) else {
            self.status = WaveStatus::Done;
            return None;
        };
        self.current = Some((self.next, now));
        for cell in &group.cells {
            if !self.started.contains(cell) {
                self.started.push(cell.clone());
            }
        }
        self.next += 1;
        self.groups.get(self.next - 1)
    }

    /// End the bake of the current group when its time, sample and test gates pass. Returns true when it ended.
    pub fn bake(&mut self, now: i64, runs: u64, tests_pass: bool) -> bool {
        let Some((index, since)) = self.current else {
            return false;
        };
        let group = &self.groups[index];
        let need = if self.fast_path {
            group.bake_ms / 4
        } else {
            group.bake_ms
        };
        if now - since < need || runs < group.min_runs || (group.needs_tests && !tests_pass) {
            return false;
        }
        self.records.push(BakeRecord {
            cells: group.cells.clone(),
            bake_ms: now - since,
            runs,
        });
        self.current = None;
        if self.next == self.groups.len() {
            self.status = WaveStatus::Done;
        }
        true
    }

    /// An alarm in any started cell: roll back every started cell. Unstarted groups never start.
    pub fn alarm(&mut self) -> Vec<String> {
        if self.status == WaveStatus::RolledBack {
            return Vec::new();
        }
        self.status = WaveStatus::RolledBack;
        self.current = None;
        self.started.clone()
    }

    /// The cells that changed, in order.
    #[must_use]
    pub fn started(&self) -> &[String] {
        &self.started
    }
}

/// Is `now` inside the deploy window of the on-call team? Monday to Friday 09:00–17:00 local time, Friday only
/// before 12:00, and never on a listed holiday.
#[must_use]
pub fn deploy_window(now_ms: i64, utc_offset_min: i32, holidays: &[Date]) -> bool {
    let (Ok(stamp), Ok(offset)) = (
        Timestamp::from_millisecond(now_ms),
        jiff::tz::Offset::from_seconds(utc_offset_min.saturating_mul(60)),
    ) else {
        return false;
    };
    let local = offset.to_datetime(stamp);
    let hour = local.hour();
    let day = local.date();
    if holidays.contains(&day) {
        return false;
    }
    match day.weekday() {
        Weekday::Saturday | Weekday::Sunday => false,
        Weekday::Friday => (9..12).contains(&hour),
        _ => (9..17).contains(&hour),
    }
}

/// The health of one cell at rollout start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellHealth {
    pub open_s0_or_s1: bool,
    /// The share of the 4-week error budget left, 0 to 1.
    pub budget_left: f64,
}

/// A fast path request (P0 or security fix).
#[derive(Debug, Clone, Copy)]
pub struct FastPath<'a> {
    pub approvers: &'a [String],
    pub seniors: &'a [String],
}

/// Why a rollout may not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusal {
    /// The cell already runs a rollout.
    CellBusy,
    /// An open S0 or S1, or no error budget left.
    Unhealthy,
    /// A fast path needs two distinct senior approvers.
    Approvals,
    /// Another fast path runs.
    FastPathBusy,
    /// Outside working hours of the on-call team.
    OutsideWindow,
}

/// The start gate of §4.5 rules 3–5.
///
/// # Errors
///
/// The [`StartRefusal`].
pub fn may_start(
    health: CellHealth,
    in_window: bool,
    fast: Option<FastPath>,
    other_fast_path: bool,
) -> Result<(), StartRefusal> {
    if let Some(fast) = fast {
        let mut seniors: Vec<&String> = fast.approvers.iter().filter(|a| fast.seniors.contains(a)).collect();
        seniors.sort();
        seniors.dedup();
        if seniors.len() < 2 {
            return Err(StartRefusal::Approvals);
        }
        if other_fast_path {
            return Err(StartRefusal::FastPathBusy);
        }
        return Ok(());
    }
    if health.open_s0_or_s1 || health.budget_left <= 0.0 {
        return Err(StartRefusal::Unhealthy);
    }
    if !in_window {
        return Err(StartRefusal::OutsideWindow);
    }
    Ok(())
}
