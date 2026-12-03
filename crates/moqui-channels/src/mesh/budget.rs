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

//! Each radio's airtime budget (plans/archive/Chat-Mesh.md §4.4, CM4; docs/interfaces/Chat-Mesh.md#airtime): a share of
//! time over a rolling window ([`Budget`]), and what the radio spent in it ([`Meter`]).
//!
//! - **The region** ([`legal_limit_pct`]): in the EU's 862 to 870 MHz the duty cycle of each sub-band of ETSI EN 300
//!   220-2 V3.3.1 (2025-03) Table 1, for the whole channel (its centre ± half its bandwidth); a channel across two
//!   sub-bands, or partly outside 862 to 870 MHz, takes the lowest limit it touches, and one touching an alarm band,
//!   where such a radio may not send, 0: the radio sends nothing ([`Budget::blocked`]). Elsewhere no duty cycle is known.
//! - **The budget's share** defaults to half the region's limit and at most 1% (a flood is sent again by every repeater
//!   that hears it), 1% where no limit is known, and is never set above the limit; the window is at most an hour, as a
//!   duty cycle is measured.
//! - **Spent** is estimated at each send from the radio's preset and the packet's bytes (moqui-mesh's
//!   [`moqui_mesh::airtime`]), and replaced by the radio's own count where it gives one: each time its transmit
//!   seconds are read ([`Meter::radio_count`], every minute), the estimates since the last read give way to the
//!   difference. The count is in whole seconds, so a minute may show up to a second less, made up at the next read.
//!   A radio that says only its share of the last hour it spent sending (a radio running Meshtastic, its
//!   `air_util_tx`; CM11b) has that share stand for the window ([`Meter::radio_share`]): the budget compares it with its
//!   own share, and the estimates since the read before stay on top until the radio's figure has them.
//! - **Who may spend** ([`Priority::ceiling_pct`]): a command's answer and the radio's own replies to a line up to
//!   twice the budget, never past the region's limit; a direct message up to the whole budget; a tagged message up to
//!   90% of it; the rest up to 75%, so the last quarter is kept for the others. A send the budget cannot take now
//!   learns how long until it can ([`Meter::check`]). A send that fits reserves its airtime at once ([`Meter::reserve`],
//!   a [`Hold`] until it is sent), so two threads cannot both take the last of the budget.
//! - **Answers** ([`Meter::answer`]): besides the ceiling, at most [`ANSWERS_AN_HOUR`] to one key and from one room
//!   with the node; past either, one busy line an hour, then nothing.
//! - **The clock** is the system's, moved on by [`Meter::advance`] in tests.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use moqui_lib::sync::lock;

use super::now_millis;

/// A delivery's priority on the mesh, highest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// A chat command's answer (the node's room with its user, tag 0), and the radio's own reply to a line.
    Command,
    /// A direct room's message.
    Direct,
    /// A message its sender tagged for the mesh ([`super::policy::MARK`]).
    Tagged,
    /// The rest.
    Rest,
}

impl Priority {
    /// Its `ChatBridgePriority` enumeration.
    pub fn enum_id(self) -> &'static str {
        match self {
            Priority::Command => "CrpCommand",
            Priority::Direct => "CrpDirect",
            Priority::Tagged => "CrpTagged",
            Priority::Rest => "CrpRest",
        }
    }

    pub fn of_enum(enum_id: &str) -> Option<Priority> {
        [Priority::Command, Priority::Direct, Priority::Tagged, Priority::Rest]
            .into_iter()
            .find(|priority| priority.enum_id() == enum_id)
    }

    /// The share of the budget, in percent, this priority may fill (a command's answers past the budget, never past the
    /// region's limit).
    pub fn ceiling_pct(self) -> i64 {
        match self {
            Priority::Command => 200,
            Priority::Direct => 100,
            Priority::Tagged => 90,
            Priority::Rest => 75,
        }
    }
}

/// The rolling window's default and longest length: an hour, as a duty cycle is measured (ETSI EN 300 220).
pub const WINDOW_MINUTES: i64 = 60;
/// The most deliveries waiting on a radio before the oldest of the lowest are dropped.
pub const QUEUE_CAP: u32 = 50;
/// The answers a key gets, and a room with the node gives, an hour (a command's answers and the radio's replies to
/// lines); past them one busy line, then nothing.
pub const ANSWERS_AN_HOUR: u32 = 20;
/// The line sent once when the answers are over their limit.
pub const BUSY_LINE: &str = "Busy: this radio's airtime for answers is used up. Try again later.";
/// The share where no regional duty cycle is known, and the most of a default share.
const SHARE_MAX_DEFAULT: f64 = 1.0;
/// How long a reservation stands at most, should its holder never release it.
const HOLD_MS: i64 = 60_000;
/// The longest a held delivery waits before it is looked at again (a budget raised in between takes effect).
const WAIT_MAX_MS: i64 = 10 * 60_000;
const WAIT_MIN_MS: i64 = 1_000;
const HOUR_MS: i64 = 3_600_000;

/// The EU's sub-bands from 862 to 870 MHz with their duty cycle in percent: ETSI EN 300 220-2 V3.3.1 (2025-03) Table 1,
/// bands K0 to Q (25 mW e.r.p., 500 mW in O; P's 5 mW band with no duty cycle is not counted, as a mesh radio sends
/// more). The alarm bands between them, where a non-specific device may not send at all, are 0.
const EU_SUB_BANDS: [(i64, i64, f64); 10] = [
    (862_000, 863_000, 0.1),  // K0
    (863_000, 865_000, 0.1),  // K
    (865_000, 868_000, 1.0),  // L
    (868_000, 868_600, 1.0),  // M
    (868_600, 868_700, 0.0),  // alarms
    (868_700, 869_200, 0.1),  // N
    (869_200, 869_400, 0.0),  // social alarms, alarms
    (869_400, 869_650, 10.0), // O
    (869_650, 869_700, 0.0),  // alarms
    (869_700, 870_000, 1.0),  // Q
];

/// The region's duty cycle limit, in percent, for a channel at `frequency_khz` of `bandwidth_hz` (the whole channel,
/// its centre ± half its bandwidth): the one sub-band it fits in, else the lowest it touches (0 for an alarm band, also
/// when it is partly outside 862 to 870 MHz); none wholly outside them, where none is known.
pub fn legal_limit_pct(frequency_khz: Option<i64>, bandwidth_hz: Option<i64>) -> Option<f64> {
    let centre = frequency_khz? * 1000;
    let half = bandwidth_hz.unwrap_or(0).max(0) / 2;
    let (low, high) = (centre - half, centre + half);
    EU_SUB_BANDS
        .iter()
        .filter(|(from, to, _)| from * 1000 < high.max(low + 1) && to * 1000 > low)
        .map(|(_, _, pct)| *pct)
        .reduce(f64::min)
}

/// The default share for a radio whose region's limit is `legal_pct`: half of it and at most 1% (a flood is sent again
/// by every repeater that hears it), or 1% where none is known.
pub fn default_share_pct(legal_pct: Option<f64>) -> f64 {
    legal_pct.map_or(SHARE_MAX_DEFAULT, |legal| (legal / 2.0).min(SHARE_MAX_DEFAULT))
}

/// A radio's budget: a share of time over a rolling window, its queue cap and the region's limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// Percent of the window the radio may send.
    pub share_pct: f64,
    pub window_ms: i64,
    pub queue_cap: u32,
    /// The region's duty cycle limit in percent, where one is known.
    pub legal_pct: Option<f64>,
}

impl Budget {
    /// A radio's budget from its row's settings, each default where it has none: the share never above the region's
    /// limit, the window at most an hour.
    pub fn of(
        share_pct: Option<f64>,
        window_minutes: Option<i64>,
        queue_cap: Option<i64>,
        (frequency_khz, bandwidth_hz): (Option<i64>, Option<i64>),
    ) -> Budget {
        let legal_pct = legal_limit_pct(frequency_khz, bandwidth_hz);
        let share = share_pct
            .filter(|share| share.is_finite() && *share > 0.0)
            .unwrap_or_else(|| default_share_pct(legal_pct));
        Budget {
            share_pct: legal_pct.map_or(share, |legal| share.min(legal)),
            window_ms: window_minutes
                .filter(|minutes| *minutes > 0)
                .unwrap_or(WINDOW_MINUTES)
                .min(WINDOW_MINUTES)
                * 60_000,
            queue_cap: queue_cap
                .and_then(|cap| u32::try_from(cap).ok())
                .filter(|cap| *cap > 0)
                .unwrap_or(QUEUE_CAP),
            legal_pct,
        }
    }

    /// The channel touches a band where the radio may not send at all (an EU alarm band): it sends nothing.
    pub fn blocked(&self) -> bool {
        self.legal_pct.is_some_and(|legal| legal <= 0.0)
    }

    /// The airtime the window allows, in milliseconds.
    pub fn airtime_ms(&self) -> i64 {
        (self.window_ms as f64 * self.share_pct / 100.0) as i64
    }

    /// What `priority` may fill of the window, in milliseconds: its share of the budget, never past the region's limit.
    pub fn ceiling_ms(&self, priority: Priority) -> i64 {
        let ceiling = self.airtime_ms() * priority.ceiling_pct() / 100;
        match self.legal_pct {
            Some(legal) => ceiling.min((self.window_ms as f64 * legal / 100.0) as i64),
            None => ceiling,
        }
    }
}

impl Default for Budget {
    fn default() -> Self {
        Budget::of(None, None, None, (None, None))
    }
}

/// Whether an answer goes ([`Meter::answer`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Send,
    /// Over the limit: the busy line goes in its place, once an hour.
    Busy,
    /// Over the limit, and told already: nothing goes.
    Drop,
}

#[derive(Clone, Copy, Debug)]
struct Spend {
    at: i64,
    ms: i64,
    /// The radio's own count, not an estimate.
    measured: bool,
}

/// One key's or room's answers this hour: since when, how many, whether it was told it is busy.
#[derive(Clone, Copy, Debug)]
struct Answers {
    since: i64,
    count: u32,
    told: bool,
}

#[derive(Default)]
struct State {
    budget: Option<Budget>,
    spent: VecDeque<Spend>,
    /// Airtime reserved by sends that fit and have not gone yet: by id, when and how much.
    held: HashMap<u64, (i64, i64)>,
    next_hold: u64,
    /// The radio's transmit seconds when last read, and when.
    read: Option<(i64, u32)>,
    /// The radio gave its own count at its last read.
    counts: bool,
    /// When the radio's share of the last hour was last taken ([`Meter::radio_share`]), and the figure's change count.
    share_read: Option<(i64, u64)>,
    answers: HashMap<String, Answers>,
    /// Deliveries dropped since [`Meter::take_dropped`].
    dropped: u64,
    /// When a delivery was last held, collapsed into a digest or dropped for the budget.
    limited_at: Option<i64>,
}

impl State {
    fn budget(&self) -> Budget {
        self.budget.unwrap_or_default()
    }

    fn prune(&mut self, at: i64) {
        let window = self.budget().window_ms;
        while self.spent.front().is_some_and(|spend| spend.at + window <= at) {
            self.spent.pop_front();
        }
    }

    fn used(&mut self, at: i64) -> i64 {
        self.prune(at);
        self.held.retain(|_, (since, _)| at - *since < HOLD_MS);
        self.spent.iter().map(|spend| spend.ms).sum::<i64>() + self.held.values().map(|(_, ms)| ms).sum::<i64>()
    }

    fn hold(&mut self, at: i64, ms: i64) -> u64 {
        self.next_hold += 1;
        self.held.insert(self.next_hold, (at, ms));
        self.next_hold
    }

    fn check(&mut self, priority: Priority, at: i64, need_ms: i64) -> Result<(), i64> {
        let budget = self.budget();
        if budget.blocked() {
            return Err(WAIT_MAX_MS);
        }
        let used = self.used(at);
        let ceiling = budget.ceiling_ms(priority);
        if used == 0 || used + need_ms <= ceiling {
            return Ok(());
        }
        // until enough of the oldest leaves the window
        let excess = used + need_ms - ceiling;
        let mut freed = 0;
        let mut wait = budget.window_ms;
        for spend in &self.spent {
            freed += spend.ms;
            if freed >= excess {
                wait = spend.at + budget.window_ms - at;
                break;
            }
        }
        Err(wait.clamp(WAIT_MIN_MS, WAIT_MAX_MS))
    }
}

/// What a radio spent of its budget. See the module notes.
#[derive(Default)]
pub struct Meter {
    state: Mutex<State>,
    skew: AtomicI64,
}

impl Meter {
    /// The meter's clock, in Unix milliseconds.
    pub fn now(&self) -> i64 {
        now_millis() + self.skew.load(Ordering::SeqCst)
    }

    /// Moves the meter's clock on (a test's).
    pub fn advance(&self, millis: i64) {
        self.skew.fetch_add(millis, Ordering::SeqCst);
    }

    pub fn set_budget(&self, budget: Budget) {
        lock(&self.state).budget = Some(budget);
    }

    pub fn budget(&self) -> Budget {
        lock(&self.state).budget()
    }

    /// What the row says was spent in the window (`used_ms`, written at `written_at`, by this process or another node
    /// that held the radio): where it is more than the meter counts, the difference is added at `written_at`. Taken at
    /// each session's start, so neither a restart nor a radio moving between nodes starts the window empty.
    pub fn seed(&self, at: i64, written_at: i64, used_ms: i64) {
        let mut state = lock(&self.state);
        let missing = used_ms - state.used(at);
        if missing <= 0 || written_at + state.budget().window_ms <= at {
            return;
        }
        let place = state.spent.iter().position(|spend| spend.at > written_at);
        let spend = Spend {
            at: written_at,
            ms: missing,
            measured: false,
        };
        match place {
            Some(place) => state.spent.insert(place, spend),
            None => state.spent.push_back(spend),
        }
    }

    /// An estimated send of `airtime`.
    pub fn spend(&self, at: i64, airtime: Duration) {
        let ms = i64::try_from(airtime.as_millis()).unwrap_or(i64::MAX).max(1);
        lock(&self.state).spent.push_back(Spend {
            at,
            ms,
            measured: false,
        });
    }

    /// The radio's own count of its transmit seconds since it started: the estimates since the last read give way to
    /// the difference. The first read, and one after the radio restarted (a smaller count), only start the count.
    pub fn radio_count(&self, at: i64, tx_secs: u32) {
        let mut state = lock(&self.state);
        if let Some((since, before)) = state.read.filter(|(_, before)| *before <= tx_secs) {
            state.spent.retain(|spend| spend.measured || spend.at <= since);
            state.spent.push_back(Spend {
                at,
                ms: i64::from(tx_secs - before) * 1000,
                measured: true,
            });
        }
        state.read = Some((at, tx_secs));
        state.counts = true;
    }

    /// The radio's own share of the last hour it spent sending, `share_pct` percent, `figure` the count of its
    /// metrics' changes (CM11b): it stands for the window as one measured spend, the window's length times the share;
    /// the estimates made since the read before stay on top of it, as the radio's figure may not have them yet, and
    /// older ones give way to it. The same figure taken before changes nothing: the estimates since go on counting.
    pub fn radio_share(&self, at: i64, share_pct: f64, figure: u64) {
        let mut state = lock(&self.state);
        if state.share_read.is_some_and(|(_, taken)| figure == taken) {
            return;
        }
        let share = if share_pct.is_finite() {
            share_pct.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let since = state.share_read.map_or(at, |(read, _)| read);
        state.spent.retain(|spend| !spend.measured && spend.at > since);
        let ms = (state.budget().window_ms as f64 * share / 100.0).round() as i64;
        let place = state
            .spent
            .iter()
            .position(|spend| spend.at > at)
            .unwrap_or(state.spent.len());
        state.spent.insert(place, Spend { at, ms, measured: true });
        state.share_read = Some((at, figure));
        state.read = None;
        state.counts = true;
    }

    /// The radio gave no count (a firmware before protocol v8): estimates only.
    pub fn no_radio_count(&self) {
        let mut state = lock(&self.state);
        state.read = None;
        state.share_read = None;
        state.counts = false;
    }

    /// Whether the radio counts its own airtime.
    pub fn radio_counts(&self) -> bool {
        lock(&self.state).counts
    }

    /// The airtime spent in the window, in milliseconds.
    pub fn used(&self, at: i64) -> i64 {
        lock(&self.state).used(at)
    }

    /// Whether a send of `need_ms` at `priority` fits the budget now; else how long until it does, in milliseconds
    /// (from 1 s to 10 minutes). A send into an empty window always fits, however long it is.
    ///
    /// # Errors
    ///
    /// The wait, when it does not fit.
    pub fn check(&self, priority: Priority, at: i64, need_ms: i64) -> Result<(), i64> {
        lock(&self.state).check(priority, at, need_ms)
    }

    /// Whether a send of `need_ms` at `priority` fits the budget now, as [`Meter::check`], its airtime reserved at once
    /// until the [`Hold`] goes (the send counts its own airtime as it goes).
    ///
    /// # Errors
    ///
    /// The wait, when it does not fit.
    pub fn reserve(&self, priority: Priority, at: i64, need_ms: i64) -> Result<Hold<'_>, i64> {
        let mut state = lock(&self.state);
        state.check(priority, at, need_ms)?;
        let id = state.hold(at, need_ms);
        Ok(Hold { meter: self, id })
    }

    fn release(&self, id: u64) {
        lock(&self.state).held.remove(&id);
    }

    /// Whether an answer of `need_ms` goes to the keys and rooms `names` (`key:<hex>`, `room:<id>`): within
    /// [`ANSWERS_AN_HOUR`] for each and the command's ceiling it is sent and counted; else, once an hour for them and
    /// while the ceiling has room for it (`busy_ms`), the busy line goes in its place; else nothing. What goes is
    /// reserved until the [`Hold`] goes.
    pub fn answer(&self, names: &[String], at: i64, need_ms: i64, busy_ms: i64) -> (Answer, Option<Hold<'_>>) {
        let mut state = lock(&self.state);
        state.answers.retain(|_, answers| at - answers.since < HOUR_MS);
        let fresh = Answers {
            since: at,
            count: 0,
            told: false,
        };
        let counts: Vec<Answers> = names
            .iter()
            .map(|name| state.answers.get(name).copied().unwrap_or(fresh))
            .collect();
        let within = counts.iter().all(|answers| answers.count < ANSWERS_AN_HOUR);
        if within && state.check(Priority::Command, at, need_ms).is_ok() {
            for (name, answers) in names.iter().zip(counts) {
                state.answers.insert(
                    name.clone(),
                    Answers {
                        count: answers.count + 1,
                        ..answers
                    },
                );
            }
            let id = state.hold(at, need_ms);
            return (Answer::Send, Some(Hold { meter: self, id }));
        }
        state.limited_at = Some(at);
        if counts.iter().any(|answers| answers.told) || state.check(Priority::Command, at, busy_ms).is_err() {
            return (Answer::Drop, None);
        }
        for (name, answers) in names.iter().zip(counts) {
            state.answers.insert(name.clone(), Answers { told: true, ..answers });
        }
        let id = state.hold(at, busy_ms);
        (Answer::Busy, Some(Hold { meter: self, id }))
    }

    /// A delivery held, collapsed into a digest or dropped for the budget.
    pub fn note_limited(&self, at: i64) {
        lock(&self.state).limited_at = Some(at);
    }

    /// A delivery dropped for the queue's cap.
    pub fn note_dropped(&self, at: i64) {
        let mut state = lock(&self.state);
        state.dropped += 1;
        state.limited_at = Some(at);
    }

    /// The deliveries dropped since last asked.
    pub fn take_dropped(&self) -> u64 {
        std::mem::take(&mut lock(&self.state).dropped)
    }

    /// When a delivery was last held, collapsed or dropped for the budget.
    pub fn limited_at(&self) -> Option<i64> {
        lock(&self.state).limited_at
    }
}

/// Airtime reserved for a send that fit ([`Meter::reserve`], [`Meter::answer`]), given back when it goes: by then the
/// send counted its own.
#[must_use]
pub struct Hold<'a> {
    meter: &'a Meter,
    id: u64,
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.meter.release(self.id);
    }
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
