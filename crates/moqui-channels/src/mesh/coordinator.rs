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

//! A node's mesh coordinator (as GroupMe's, [`crate::groupme::push`]): one thread a node, started by the first mesh
//! bridge's `start`. Every [`Timing::pass`] it lists the mesh bridges that are not disabled and their radios, claims or
//! renews their leases in one pass ([`crate::lease::claim_all`], rows `mesh:<bridge>`) and runs a worker for each radio
//! it holds, at most [`Timing::node_max`]; one another node holds runs nothing here. A worker opens the radio's
//! [`Session`] and steps it until stopped (the lease lost, the bridge disabled or gone, the node stopping), opening it
//! again when its connection's settings change. A radio that cannot be opened (no path, a TCP host that is not local)
//! is written to its row and the bridge's status, and tried again in a minute; the other radios go on.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_core::entity::{Condition, EntityFacade};
use moqui_core::service::chat_bridge::{note_status, BridgeInfo};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_mesh::ConnectOptions;

use super::radio::{update_radio, RadioRow, Session};
use super::{now_millis, pause, Inner, LEASE_PREFIX};

const BRIDGE: &str = "moqui.chat.ChatBridge";
/// A radio that could not be opened is tried again after this.
const REOPEN_WAIT: Duration = Duration::from_secs(60);

/// How a node's coordinator is timed: the defaults, or a test's.
#[derive(Clone, Debug)]
pub struct Timing {
    /// How often it lists the radios and claims their leases.
    pub pass: Duration,
    /// How long a claim lasts.
    pub lease: Duration,
    /// The most radios a node holds.
    pub node_max: usize,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            pass: Duration::from_secs(15),
            lease: Duration::from_secs(120),
            node_max: 32,
        }
    }
}

/// A radio the coordinator knows: its row and bridge as last read, and its worker while it holds it.
struct Known {
    slot: Arc<Mutex<(RadioRow, BridgeInfo)>>,
    worker: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

#[derive(Default)]
struct State {
    known: HashMap<String, Known>,
    held: HashSet<String>,
    claimed: Option<Instant>,
}

/// A node's mesh coordinator. See the module notes.
pub struct Coordinator {
    member: String,
    stop: AtomicBool,
    woken: Mutex<bool>,
    signal: Condvar,
    state: Mutex<State>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

impl Coordinator {
    /// This node's coordinator for `inner`, started when none runs (or the last one ended).
    ///
    /// # Errors
    ///
    /// When its thread cannot be made.
    pub fn ensure(inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>) -> Result<Arc<Self>, String> {
        let mut slot = lock(&inner.coordinator);
        if let Some(running) = slot.as_ref() {
            let alive = lock(&running.thread)
                .as_ref()
                .is_some_and(|handle| !handle.is_finished());
            if alive && !running.stop.load(Ordering::SeqCst) {
                return Ok(Arc::clone(running));
            }
        }
        let factory = weak
            .upgrade()
            .ok_or_else(|| "noContext: the server is stopping".to_string())?;
        let instance =
            moqui_core::cluster::instance_id(&factory).unwrap_or_else(|| format!("node-{}", std::process::id()));
        // a token of this coordinator's own: an older one's release never frees its leases
        let token = (u64::from(std::process::id()) << 20)
            ^ NEXT.fetch_add(1, Ordering::SeqCst)
            ^ jiff::Timestamp::now().as_millisecond().unsigned_abs();
        let instance: String = instance.chars().take(48).collect();
        let coordinator = Arc::new(Self {
            member: format!("{instance}#{:x}", token & 0xff_ffff_ffff),
            stop: AtomicBool::new(false),
            woken: Mutex::new(false),
            signal: Condvar::new(),
            state: Mutex::new(State::default()),
            thread: Mutex::new(None),
        });
        let running = Arc::clone(&coordinator);
        let inner_weak = Arc::downgrade(inner);
        let factory_weak = weak.clone();
        let handle = std::thread::Builder::new()
            .name("moqui-mesh".to_string())
            .spawn(framework_thread(move || running.run(&inner_weak, &factory_weak)))
            .map_err(|error| format!("noThread: the mesh coordinator did not start: {error}"))?;
        *lock(&coordinator.thread) = Some(handle);
        *slot = Some(Arc::clone(&coordinator));
        Ok(coordinator)
    }

    /// Its name in the leases.
    pub fn member(&self) -> &str {
        &self.member
    }

    /// The bridges whose radios it holds now.
    pub fn held(&self) -> HashSet<String> {
        lock(&self.state).held.clone()
    }

    /// Run a pass now.
    pub fn wake(&self) {
        *lock(&self.woken) = true;
        self.signal.notify_all();
    }

    /// Stop bridge `bridge_id`'s worker now (disabled); the next pass lets its lease lapse.
    pub fn stop_bridge(&self, bridge_id: &str) {
        let mut state = lock(&self.state);
        if let Some(known) = state.known.get_mut(bridge_id) {
            if let Some((stop, _)) = known.worker.take() {
                stop.store(true, Ordering::SeqCst);
            }
        }
        state.held.remove(bridge_id);
        drop(state);
        self.wake();
    }

    /// Stop it and every worker, letting its leases go.
    pub fn stop_all(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
        let handle = lock(&self.thread).take();
        if let Some(handle) = handle {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    fn run(&self, inner: &Weak<Inner>, weak: &Weak<ExecutionContextFactory>) {
        loop {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            let pass = {
                let Some(factory) = weak.upgrade() else { break };
                if factory.is_shutting_down() {
                    break;
                }
                let Some(inner) = inner.upgrade() else { break };
                let Some(facade) = factory.entity() else { break };
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                let timing = inner.timing();
                // a panic in a pass (a claim, a read) is logged, and the next pass runs
                let worked = std::panic::catch_unwind(AssertUnwindSafe(|| self.pass(&inner, weak, &facade, &timing)));
                if worked.is_err() {
                    tracing::error!("Mesh: the coordinator's pass failed; the next one runs as usual");
                }
                timing.pass
            };
            let guard = lock(&self.woken);
            let (mut guard, _) = self
                .signal
                .wait_timeout_while(guard, pass, |woken| !*woken && !self.stop.load(Ordering::SeqCst))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = false;
        }
        // stopped: every worker, and the leases go
        let workers: Vec<(Arc<AtomicBool>, JoinHandle<()>)> = lock(&self.state)
            .known
            .drain()
            .filter_map(|(_, known)| known.worker)
            .collect();
        for (stop, _) in &workers {
            stop.store(true, Ordering::SeqCst);
        }
        lock(&self.state).held.clear();
        if let Some(factory) = weak.upgrade() {
            if let Some(facade) = factory.entity() {
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                if let Err(error) = crate::lease::release_all(&facade, LEASE_PREFIX, &self.member) {
                    tracing::warn!("Mesh: the coordinator's leases were not let go: {error}");
                }
            }
        }
    }

    /// One pass: the radios, their leases, their workers.
    fn pass(&self, inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>, facade: &EntityFacade, timing: &Timing) {
        let bridges = match facade.find(BRIDGE).and_then(|find| {
            find.eq("typeEnumId", Value::string(inner.driver().bridge_type()))
                .condition(Condition::or(vec![
                    Condition::is_null("statusId"),
                    Condition::not_equals("statusId", Value::string("CbsDisabled")),
                ]))
                .select_field("chatBridgeId")
                .disable_authz()
                .list()
        }) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!("Mesh: the bridges were not listed: {error}");
                return;
            }
        };
        let ids: Vec<String> = bridges
            .values()
            .iter()
            .filter_map(|row| row.get("chatBridgeId").map(to_plain_string))
            .filter(|id| !id.is_empty())
            .collect();
        let mut rows: HashMap<String, (RadioRow, BridgeInfo)> = HashMap::new();
        for id in &ids {
            // each bridge on its own: one that cannot be read leaves the others
            let radio = RadioRow::of_bridge(facade, id);
            let bridge = crate::groupme::push::slot_of(facade, id);
            match (radio, bridge) {
                (Ok(Some(radio)), Ok(Some(bridge))) => {
                    rows.insert(id.clone(), (radio, bridge.info));
                }
                (Ok(None), _) | (_, Ok(None)) => {}
                (Err(error), _) | (_, Err(error)) => tracing::warn!("Mesh bridge {id} was not read: {error}"),
            }
        }
        let mut state = lock(&self.state);
        // a bridge gone or disabled: its worker stops
        let gone: Vec<String> = state
            .known
            .keys()
            .filter(|id| !rows.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            if let Some(Known {
                worker: Some((stop, _)),
                ..
            }) = state.known.remove(&id)
            {
                stop.store(true, Ordering::SeqCst);
            }
        }
        let mut candidates: Vec<String> = Vec::new();
        for (id, read) in rows {
            match state.known.get(&id) {
                Some(known) => *lock(&known.slot) = read,
                None => {
                    state.known.insert(
                        id.clone(),
                        Known {
                            slot: Arc::new(Mutex::new(read)),
                            worker: None,
                        },
                    );
                }
            }
            candidates.push(id);
        }
        candidates.sort();
        let held = match crate::lease::claim_all(
            facade,
            LEASE_PREFIX,
            &candidates,
            &self.member,
            timing.node_max,
            timing.lease,
        ) {
            Ok(held) => {
                state.claimed = Some(Instant::now());
                held
            }
            Err(error) => {
                tracing::warn!("Mesh: the radios' leases were not claimed: {error}");
                if state.claimed.is_some_and(|at| at.elapsed() < timing.lease * 2 / 3) {
                    state.held.clone()
                } else {
                    HashSet::new()
                }
            }
        };
        for (id, known) in &mut state.known {
            let holds = held.contains(id);
            let running = known
                .worker
                .as_ref()
                .is_some_and(|(stop, handle)| !handle.is_finished() && !stop.load(Ordering::SeqCst));
            if holds && !running {
                let stop = Arc::new(AtomicBool::new(false));
                let slot = Arc::clone(&known.slot);
                let (inner, weak, flag) = (Arc::downgrade(inner), weak.clone(), Arc::clone(&stop));
                match std::thread::Builder::new()
                    .name(format!("moqui-mesh-work-{id}"))
                    .spawn(framework_thread(move || work(&inner, &weak, &slot, &flag)))
                {
                    Ok(handle) => known.worker = Some((stop, handle)),
                    Err(error) => tracing::error!("Mesh bridge {id}: its worker did not start: {error}"),
                }
            } else if !holds {
                if let Some((stop, _)) = known.worker.take() {
                    stop.store(true, Ordering::SeqCst);
                    tracing::info!("Mesh bridge {id}: this node no longer holds its radio");
                }
            }
        }
        state.held = held;
    }
}

/// A held radio's worker: its session stepped until stopped, opened again when its connection's settings change.
fn work(
    inner: &Weak<Inner>,
    weak: &Weak<ExecutionContextFactory>,
    slot: &Mutex<(RadioRow, BridgeInfo)>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::SeqCst) {
        let (Some(factory), Some(inner)) = (weak.upgrade(), inner.upgrade()) else {
            return;
        };
        if factory.is_shutting_down() {
            return;
        }
        let Some(facade) = factory.entity() else { return };
        let (row, bridge) = lock(slot).clone();
        let opened = {
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            Session::open(&inner, row.clone(), bridge, ConnectOptions::default())
        };
        let mut session = match opened {
            Ok(session) => session,
            Err(error) => {
                tracing::error!("Mesh bridge {}: its radio was not opened: {error}", row.chat_bridge_id);
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                let now = now_millis();
                update_radio(
                    &facade,
                    &row.mesh_radio_id,
                    vec![
                        ("statusId".to_string(), Value::string("MrsNotConnected")),
                        ("lastErrorText".to_string(), Value::string(&error)),
                        ("lastErrorDate".to_string(), moqui_core::user::stamp_value(now)),
                    ],
                );
                note_status(&facade, &row.chat_bridge_id, false, Some(&error));
                drop((factory, inner));
                pause(stop, REOPEN_WAIT);
                continue;
            }
        };
        drop(factory);
        while !stop.load(Ordering::SeqCst) {
            let Some(factory) = weak.upgrade() else { break };
            if factory.is_shutting_down() {
                break;
            }
            if lock(slot).0.reach != session.row.reach {
                tracing::info!(
                    "Mesh bridge {}: its radio's connection changed; opening it again",
                    row.chat_bridge_id
                );
                break;
            }
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            let stepped = std::panic::catch_unwind(AssertUnwindSafe(|| {
                session.step(&inner, &facade, Duration::from_secs(1))
            }));
            if stepped.is_err() {
                tracing::error!("Mesh bridge {}: a step failed", row.chat_bridge_id);
            }
        }
        session.close(&inner);
    }
}
