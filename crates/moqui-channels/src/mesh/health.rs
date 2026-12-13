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

//! A radio's health (plans/archive/Chat-Mesh.md §4.12, CM8; docs/interfaces/Chat-Mesh.md#health,
//! docs/tools/Monitoring.md).
//!
//! - **On its row**, written by the node holding it at each refresh (every minute) beside what CM3 and CM4 write (status,
//!   last frame, battery, airtime, queue depth): the direct sends waiting for their acknowledgement (`unackedCount`)
//!   and when the oldest delivery waiting on it was made (`queueOldestDate`). The readiness check
//!   (`MeshRadioServices.check#RadioReadiness`, provider `chat.meshRadios`) reads the rows, so it sees a radio whose
//!   node stopped too: a last frame that stops moving.
//! - **Gauges** ([`register`]), a series for each radio this node holds (CM16: attribute `moqui.mesh.radio`, its
//!   `meshRadioId`, kept by the conf's `telemetry/metric` entries): connected (1 or 0), its battery, its last frame's
//!   age, the share of its airtime budget used, the deliveries waiting on it and the oldest of them, its sends not
//!   acknowledged, and how many radios it heard in the last hour ([`note_heard`]; which ones, and when each, stay on
//!   the Mesh section's heard list, as a series a heard radio would have no bound). Eight gauges of the SDK's 64; each
//!   gives at most [`RADIO_SERIES_MAX`] series, the radios past it folded into one ([`series`]).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::now_millis;
use super::radio::{Radio, Session};

const DELIVERY: &str = "moqui.chat.ChatBridgeDelivery";
const RADIO: &str = "moqui.chat.MeshRadio";
/// How long a radio stays connected before it is no longer taken as losing its link over and over.
pub const STABLE: std::time::Duration = std::time::Duration::from_secs(120);
/// A first drop older than this when the radio connects again was one long outage, not a link that keeps dropping
/// (the readiness check's RADIO_UNSTABLE age, MeshRadio.js).
pub const OUTAGE_MS: i64 = 5 * 60_000;

/// The radio connected at `at`: a `downSinceDate` older than [`OUTAGE_MS`] is cleared (one long outage, now over); a
/// younger one stays until the radio has been connected [`STABLE`]. A failure is logged.
pub fn note_up(facade: &EntityFacade, radio_id: &str, at: i64) {
    let cleared = facade.find(RADIO).and_then(|find| {
        find.eq("meshRadioId", Value::string(radio_id))
            .condition(moqui_core::entity::Condition::less(
                "downSinceDate",
                moqui_core::user::stamp_value(at - OUTAGE_MS),
            ))
            .disable_authz()
            .update_all(vec![("downSinceDate".to_string(), Value::Null)])
    });
    if let Err(error) = cleared {
        tracing::warn!("Mesh radio {radio_id}: its long outage was not cleared: {error}");
    }
}

/// The radio's link went down at `at`: its `downSinceDate`, unless it is down since earlier (a link that comes back and
/// drops again keeps the first). A failure is logged.
pub fn note_down(facade: &EntityFacade, radio_id: &str, at: i64) {
    let written = facade.find(RADIO).and_then(|find| {
        find.eq("meshRadioId", Value::string(radio_id))
            .condition(moqui_core::entity::Condition::is_null("downSinceDate"))
            .disable_authz()
            .update_all(vec![("downSinceDate".to_string(), moqui_core::user::stamp_value(at))])
    });
    if let Err(error) = written {
        tracing::warn!("Mesh radio {radio_id}: when it went down was not written: {error}");
    }
}

/// What a refresh found of a radio's queue and the radios it heard, for the gauges between refreshes.
pub struct QueueSeen {
    depth: AtomicI64,
    /// When the oldest waiting delivery was made, epoch milliseconds; 0 for none.
    oldest: AtomicI64,
    /// The radios heard within [`HEARD_WITHIN_SECS`] when its contacts were last read; -1 before the first read.
    heard: AtomicI64,
}

impl Default for QueueSeen {
    fn default() -> Self {
        Self {
            depth: AtomicI64::new(0),
            oldest: AtomicI64::new(0),
            heard: AtomicI64::new(-1),
        }
    }
}

/// A radio heard within this many seconds counts for the gauge `moqui.mesh.radio.heard`.
pub const HEARD_WITHIN_SECS: i64 = 3600;

/// The radio's contacts were read at `now_secs` (epoch seconds), each with when it was last heard by the radio's own
/// clock: how many were heard within [`HEARD_WITHIN_SECS`], for the gauge. One heard "in the future" (a radio whose
/// clock runs ahead) counts as heard now.
pub fn note_heard(radio: &Radio, last_heard: impl IntoIterator<Item = Option<u32>>, now_secs: i64) {
    let count = heard_within(last_heard, now_secs);
    radio
        .queue_seen
        .heard
        .store(i64::try_from(count).unwrap_or(i64::MAX), Ordering::Relaxed);
}

/// How many of `last_heard` (epoch seconds, none for a contact never heard) are within [`HEARD_WITHIN_SECS`] of
/// `now_secs`, one ahead of it counted.
#[must_use]
pub fn heard_within(last_heard: impl IntoIterator<Item = Option<u32>>, now_secs: i64) -> usize {
    last_heard
        .into_iter()
        .flatten()
        .filter(|&at| now_secs - i64::from(at) <= HEARD_WITHIN_SECS)
        .count()
}

/// When the oldest delivery waiting on bridge `bridge_id` was made; none when none waits or it cannot be read.
pub fn queue_oldest(facade: &EntityFacade, bridge_id: &str) -> Option<i64> {
    let row = facade.find(DELIVERY).and_then(|find| {
        find.eq("chatBridgeId", Value::string(bridge_id))
            .eq("statusEnumId", Value::string("CdsPending"))
            .select_field("createdDate")
            .order_by("createdDate", false)
            .limit(1)
            .disable_authz()
            .list()
    });
    match row {
        Ok(rows) => rows
            .values()
            .first()
            .and_then(|row| row.get("createdDate"))
            .and_then(moqui_core::user::value_millis),
        Err(error) => {
            tracing::warn!("Mesh bridge {bridge_id}: its oldest delivery was not read: {error}");
            None
        }
    }
}

/// The health fields of the session's radio, for its row (with `depth`, the queue CM4 counted).
pub fn fields(session: &Session, facade: &EntityFacade, depth: Option<i64>) -> Vec<(String, Value)> {
    let radio = &session.radio;
    let oldest = queue_oldest(facade, &session.row.chat_bridge_id);
    if let Some(depth) = depth {
        radio.queue_seen.depth.store(depth, Ordering::Relaxed);
    }
    radio.queue_seen.oldest.store(oldest.unwrap_or(0), Ordering::Relaxed);
    let mut fields = Vec::new();
    // connected long enough: no longer losing its link
    if radio.is_connected() && session.up_since.is_some_and(|since| since.elapsed() >= STABLE) {
        fields.push(("downSinceDate".to_string(), Value::Null));
    }
    fields.extend([
        (
            "unackedCount".to_string(),
            Value::I64(i64::try_from(radio.unacknowledged()).unwrap_or(i64::MAX)),
        ),
        (
            "queueOldestDate".to_string(),
            oldest.map_or(Value::Null, moqui_core::user::stamp_value),
        ),
    ]);
    fields
}

/// This factory's mesh gauges: the radios opened on this node, held weakly (a radio closed and dropped is gone).
#[derive(Default)]
struct Gauges {
    radios: Mutex<Vec<Weak<Radio>>>,
}

/// The extension slot of the gauges, which the callbacks hold weakly.
struct GaugesSlot(Arc<Gauges>);

/// `radio` read by the current factory's mesh gauges, registered on its telemetry the first time.
pub fn register(radio: &Arc<Radio>) {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return;
    };
    let slot = factory.extension(|factory| {
        let gauges = Arc::new(Gauges::default());
        observe(factory, &gauges);
        GaugesSlot(gauges)
    });
    let mut radios = lock(&slot.0.radios);
    radios.retain(|held| held.strong_count() > 0);
    radios.push(Arc::downgrade(radio));
}

/// The radios the current factory's gauges read now (a test's check that a session registers its radio).
#[cfg(test)]
pub(crate) fn gauged() -> usize {
    ExecutionContext::with_current(|ec| ec.factory().extension_if_present::<GaugesSlot>())
        .flatten()
        .map_or(0, |slot| held(&slot.0).len())
}

/// The radios `radio` heard in the last hour as its last contacts read found, -1 before one (a test's check).
#[cfg(test)]
pub(crate) fn heard_now(radio: &Radio) -> i64 {
    radio.queue_seen.heard.load(Ordering::Relaxed)
}

/// The radios this node holds now.
fn held(gauges: &Gauges) -> Vec<Arc<Radio>> {
    lock(&gauges.radios)
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|radio| !radio.is_closed())
        .collect()
}

/// The most series one gauge gives: past it, the radios after the first `RADIO_SERIES_MAX - 1` (by id) are one series,
/// [`OTHER`], their values folded as the gauge folds them. A node holds one radio a bridge, so this is a ceiling
/// against a node with very many bridges, not a limit anyone meets.
pub const RADIO_SERIES_MAX: usize = 16;
/// The series of the radios past [`RADIO_SERIES_MAX`]: in parentheses, which no radio's id has.
pub const OTHER: &str = "(other)";
/// The attribute that names a gauge's radio (its `meshRadioId`), kept by the conf's `telemetry/metric` entries.
pub const RADIO_ATTRIBUTE: &str = "moqui.mesh.radio";

/// How a gauge folds the radios past [`RADIO_SERIES_MAX`] into one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Sum,
    Min,
    Max,
}

/// One series a radio (`(radio id, value)`, a radio with no value left out), in the order of their ids, within
/// [`RADIO_SERIES_MAX`]: the first `RADIO_SERIES_MAX - 1` each its own and the rest one [`OTHER`] series by `fold`.
#[must_use]
pub fn series(mut values: Vec<(String, f64)>, fold: Fold) -> Vec<(String, f64)> {
    values.sort_by(|a, b| a.0.cmp(&b.0));
    if values.len() <= RADIO_SERIES_MAX {
        return values;
    }
    let rest = values.split_off(RADIO_SERIES_MAX - 1);
    let folded = rest.iter().map(|(_, value)| *value).reduce(|a, b| match fold {
        Fold::Sum => a + b,
        Fold::Min => a.min(b),
        Fold::Max => a.max(b),
    });
    if let Some(folded) = folded {
        values.push((OTHER.to_string(), folded));
    }
    values
}

fn observe(factory: &ExecutionContextFactory, gauges: &Arc<Gauges>) {
    let telemetry = moqui_core::telemetry::for_factory(factory);
    let gauge = |name: &str, fold: Fold, read: fn(&Radio) -> Option<f64>| {
        let weak = Arc::downgrade(gauges);
        telemetry.observe_gauge_series(name, move || {
            let Some(gauges) = weak.upgrade() else {
                return Vec::new();
            };
            let values = held(&gauges)
                .iter()
                .filter_map(|radio| Some((radio.radio_id.clone(), read(radio)?)))
                .collect();
            series(values, fold)
                .into_iter()
                .map(|(radio, value)| {
                    let mut attributes = moqui_core::entity::document::Document::default();
                    attributes.insert(RADIO_ATTRIBUTE.to_string(), Value::string(radio));
                    (attributes, value)
                })
                .collect()
        });
    };
    // 1 connected, 0 down (the other series: how many of them are connected)
    gauge("moqui.mesh.radio.connected", Fold::Sum, |radio| {
        Some(if radio.is_connected() { 1.0 } else { 0.0 })
    });
    gauge("moqui.mesh.radio.battery_volts", Fold::Min, |radio| {
        let mv = radio.core.link_status().battery_mv.filter(|_| radio.is_connected())?;
        Some(f64::from(mv) / 1000.0)
    });
    gauge("moqui.mesh.radio.last_frame_seconds", Fold::Max, |radio| {
        Some(radio.core.link_status().last_frame?.elapsed().as_secs_f64())
    });
    gauge("moqui.mesh.radio.airtime_used_ratio", Fold::Max, |radio| {
        let allowed = radio.meter.budget().airtime_ms();
        Some(if allowed > 0 {
            radio.meter.used(radio.meter.now()) as f64 / allowed as f64
        } else {
            0.0
        })
    });
    gauge("moqui.mesh.radio.queue_depth", Fold::Sum, |radio| {
        Some(radio.queue_seen.depth.load(Ordering::Relaxed) as f64)
    });
    gauge("moqui.mesh.radio.queue_oldest_seconds", Fold::Max, |radio| {
        let oldest = radio.queue_seen.oldest.load(Ordering::Relaxed);
        Some(if oldest > 0 {
            now_millis().saturating_sub(oldest).max(0) as f64 / 1000.0
        } else {
            0.0
        })
    });
    gauge("moqui.mesh.radio.unacknowledged", Fold::Sum, |radio| {
        Some(radio.unacknowledged() as f64)
    });
    // none until its contacts were first read (every 10 minutes); the other series: the most any of them heard
    gauge("moqui.mesh.radio.heard", Fold::Max, |radio| {
        let heard = radio.queue_seen.heard.load(Ordering::Relaxed);
        (heard >= 0).then_some(heard as f64)
    });
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;
