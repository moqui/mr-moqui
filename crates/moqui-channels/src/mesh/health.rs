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

//! A radio's health (plans/Chat-Mesh.md §4.12, CM8; docs/interfaces/Chat-Mesh.md#health, docs/tools/Monitoring.md).
//!
//! - **On its row**, written by the node holding it at each refresh (every minute) beside what CM3 and CM4 write (status,
//!   last frame, battery, airtime, queue depth): the direct sends waiting for their acknowledgement (`unackedCount`)
//!   and when the oldest delivery waiting on it was made (`queueOldestDate`). The readiness check
//!   (`MeshRadioServices.check#RadioReadiness`, provider `chat.meshRadios`) reads the rows, so it sees a radio whose
//!   node stopped too: a last frame that stops moving.
//! - **Gauges** ([`register`]), for this node's radios together (a gauge carries no attributes, and the SDK holds at
//!   most 64): radios connected and down, the lowest battery, the oldest last frame, the highest share of an airtime
//!   budget used, the deliveries waiting and the oldest of them, and the sends not acknowledged.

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

/// What a refresh found of a radio's queue, for the gauges between refreshes.
#[derive(Default)]
pub struct QueueSeen {
    depth: AtomicI64,
    /// When the oldest waiting delivery was made, epoch milliseconds; 0 for none.
    oldest: AtomicI64,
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

/// The radios this node holds now.
fn held(gauges: &Gauges) -> Vec<Arc<Radio>> {
    lock(&gauges.radios)
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|radio| !radio.is_closed())
        .collect()
}

fn max_of(values: impl Iterator<Item = f64>) -> Option<f64> {
    values.fold(None, |max, value| Some(max.map_or(value, |max: f64| max.max(value))))
}

fn observe(factory: &ExecutionContextFactory, gauges: &Arc<Gauges>) {
    let telemetry = moqui_core::telemetry::for_factory(factory);
    let gauge = |name: &str, read: fn(&[Arc<Radio>]) -> Option<f64>| {
        let weak = Arc::downgrade(gauges);
        telemetry.observe_gauge(name, move || {
            let gauges = weak.upgrade()?;
            read(&held(&gauges))
        });
    };
    gauge("moqui.mesh.radios_connected", |radios| {
        Some(radios.iter().filter(|radio| radio.is_connected()).count() as f64)
    });
    gauge("moqui.mesh.radios_down", |radios| {
        Some(radios.iter().filter(|radio| !radio.is_connected()).count() as f64)
    });
    gauge("moqui.mesh.battery_min_volts", |radios| {
        radios
            .iter()
            .filter(|radio| radio.is_connected())
            .filter_map(|radio| radio.core.connection().status().battery_mv)
            .map(|mv| f64::from(mv) / 1000.0)
            .reduce(f64::min)
    });
    gauge("moqui.mesh.last_frame_max_seconds", |radios| {
        max_of(radios.iter().filter_map(|radio| {
            let last = radio.core.connection().status().last_frame?;
            Some(last.elapsed().as_secs_f64())
        }))
        .or(Some(0.0))
    });
    gauge("moqui.mesh.airtime_used_max_ratio", |radios| {
        max_of(radios.iter().filter_map(|radio| {
            let allowed = radio.meter.budget().airtime_ms();
            (allowed > 0).then(|| radio.meter.used(radio.meter.now()) as f64 / allowed as f64)
        }))
        .or(Some(0.0))
    });
    gauge("moqui.mesh.queue_depth", |radios| {
        Some(
            radios
                .iter()
                .map(|radio| radio.queue_seen.depth.load(Ordering::Relaxed) as f64)
                .sum(),
        )
    });
    gauge("moqui.mesh.queue_oldest_seconds", |radios| {
        let now = now_millis();
        max_of(radios.iter().filter_map(|radio| {
            let oldest = radio.queue_seen.oldest.load(Ordering::Relaxed);
            (oldest > 0).then(|| (now.saturating_sub(oldest)).max(0) as f64 / 1000.0)
        }))
        .or(Some(0.0))
    });
    gauge("moqui.mesh.unacknowledged", |radios| {
        Some(radios.iter().map(|radio| radio.unacknowledged() as f64).sum())
    });
}
