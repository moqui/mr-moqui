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

//! The `<edge>` conf (plans/archive/Edge-Node.md §5.2): the delegated services, the queue's kinds and limits and the
//! replicated sets, read once per factory with this node's role, so two servers in one process (a test's edge node and
//! local node) each keep their own.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use moqui_lib::node::MNode;

use super::NodeRole;
use crate::context::ExecutionContextFactory;

/// One entity of a replicated set: its full name and the fields copied besides the primary key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplicaEntity {
    pub name: String,
    pub fields: Vec<String>,
}

/// A replicated set (`<replicate set="..">`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplicaSet {
    pub name: String,
    pub entities: Vec<ReplicaEntity>,
}

/// A delegated service (`<delegate service=".." allow-anonymous=".." timeout-seconds=".."/>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delegate {
    /// A caller with no user may call it on the edge node when the edge node has no definition of the service to
    /// check (a webhook of a comms engine). With a definition, the definition's `authenticate` decides.
    pub allow_anonymous: bool,
    /// How long the edge node waits for the local node's answer, when shorter than the link's answer timeout (60 s):
    /// for a caller that cannot wait that long, as the SIP engine's routing of a call while it rings (E8).
    pub timeout: Option<Duration>,
}

/// The `<edge>` conf of one factory.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeSettings {
    /// This node's role (`instance@node-role`), as the property was when the settings were first read. Read it through
    /// [`EdgeSettings::edge_node`], [`EdgeSettings::all_in_one`] and [`EdgeSettings::takes_links`].
    pub role: NodeRole,
    /// The services an edge node runs on its local node, and the only ones a local node runs for it, by canonical
    /// name (`create#moqui.X` for `create-moqui.X`, as the service facade names them).
    pub delegates: BTreeMap<String, Delegate>,
    /// The handler service of each queue kind.
    pub kinds: BTreeMap<String, String>,
    /// The service a sender calls for an item of the kind that failed for good (`queue-kind` `failed-service`), so a
    /// failure is not silent: after its last refusal, past the retention period or the size cap, or at unpairing.
    pub failed: BTreeMap<String, String>,
    pub sets: Vec<ReplicaSet>,
    pub retention_days: u32,
    pub max_bytes: u64,
    /// The share of a pairing's size cap, in percent, past which an edge node's SMTP listener refuses new mail for that
    /// pairing for now (`queue-mail-percent`, at most 100): mail answered 250 is then never what the cap fails
    /// (SEC-MAIL-86, [`super::queue::has_room`]).
    pub mail_percent: u64,
    /// A pairing's content calls (`PutContent`) open at once at most (`content-calls`, at least 1), each holding up to
    /// an item's content in memory; past them a call is refused for now (SEC-CLU-83).
    pub content_calls: usize,
    /// The longest one content call may take, all of it (`content-call-seconds`, at least 1): a call that sends slowly
    /// but never stops ends too (SEC-CLU-83).
    pub content_call_time: Duration,
    /// The content files kept for one pairing's deliveries at most, whatever their size (`queue-max-content-files`);
    /// 0 for no cap. At it, as at `max_bytes`, an edge node pauses the pairing (SEC-CLU-02, [`super::caps`]).
    pub max_content_files: u64,
    /// The replicated records an edge node keeps for one pairing at most (`replica-max-rows`), all its sets together;
    /// a pairing's `EdgeClient.replicaMaxRows` above 0 in place of it. At it the pairing pauses (SEC-CLU-02,
    /// [`super::caps`]).
    pub replica_max_rows: u64,
    pub max_attempts: u32,
    /// The wait after the first refusal, doubled after each up to [`MAX_RETRY`].
    pub retry_first: Duration,
    /// Balancing a pool (plans/archive/Edge-Node2.md §4.4): the cookie a terminate host's requests are sticky by, where the
    /// host names none (`sticky-cookie`, the session cookie's name by default).
    pub sticky_cookie: String,
    /// The failures or time-outs in a row that set a member aside (`set-aside-failures`), at least 1.
    pub set_aside_failures: u32,
    /// How long a member is set aside before it is tried again (`set-aside-seconds`).
    pub set_aside_for: Duration,
    /// On a node with the front set, a request forwarded down a link: the longest gap in its body as it goes
    /// (`forward-idle-seconds`), and the longest wait for its answer's head once its body is all sent
    /// (`forward-head-seconds`). An upload whose answer comes once it is stored is bounded by neither while it moves.
    pub forward_idle: Duration,
    pub forward_head: Duration,
    /// The longest wait for the answer's head of a forwarded GET or HEAD with no body (`forward-first-byte-seconds`,
    /// at most `forward-head-seconds`): short, so one a hung member holds goes once more to another member and the
    /// hung one is set aside before the client gives up. Any other request waits `forward_head`.
    pub forward_first_byte: Duration,
    /// SSH connections an SSH tunnel port pipes at once (`ssh-tunnels`), at least 1 and at most [`MAX_SSH_TUNNELS`].
    pub ssh_tunnels: usize,
}

/// The default of `forward-idle-seconds`.
pub const DEFAULT_FORWARD_IDLE: Duration = Duration::from_secs(120);
/// The default of `forward-head-seconds`.
pub const DEFAULT_FORWARD_HEAD: Duration = Duration::from_secs(3600);
/// The default of `forward-first-byte-seconds`.
pub const DEFAULT_FORWARD_FIRST_BYTE: Duration = Duration::from_secs(30);
/// The default of `ssh-tunnels`.
pub const DEFAULT_SSH_TUNNELS: usize = 256;
/// The most `ssh-tunnels`: far below what a semaphore holds, and more connections than one port pipes.
pub const MAX_SSH_TUNNELS: usize = 1_000_000;
/// The longest of the waits in seconds (`set-aside-seconds` and the `forward-*-seconds`): a day. A larger number
/// would overflow the clock it is added to.
pub const MAX_WAIT: Duration = Duration::from_secs(86_400);

/// The default of `content-calls`.
pub const DEFAULT_CONTENT_CALLS: usize = 4;
/// The default of `content-call-seconds`: 64 MiB at about 1 Mbit/s.
pub const DEFAULT_CONTENT_CALL_TIME: Duration = Duration::from_secs(900);
/// The most `content-calls`.
pub const MAX_CONTENT_CALLS: usize = 1024;

/// The default of `queue-mail-percent`.
pub const DEFAULT_MAIL_PERCENT: u64 = 90;

/// The default of `queue-max-content-files`.
pub const DEFAULT_MAX_CONTENT_FILES: u64 = 10_000;

/// The default of `replica-max-rows`.
pub const DEFAULT_REPLICA_MAX_ROWS: u64 = 1_000_000;

/// The longest wait between a receiver's refusals of an item.
pub const MAX_RETRY: Duration = Duration::from_secs(600);

impl Default for EdgeSettings {
    fn default() -> Self {
        Self {
            role: NodeRole::Normal,
            delegates: BTreeMap::new(),
            kinds: BTreeMap::new(),
            failed: BTreeMap::new(),
            sets: Vec::new(),
            retention_days: 14,
            max_bytes: 1024 * 1024 * 1024,
            mail_percent: DEFAULT_MAIL_PERCENT,
            content_calls: DEFAULT_CONTENT_CALLS,
            content_call_time: DEFAULT_CONTENT_CALL_TIME,
            max_content_files: DEFAULT_MAX_CONTENT_FILES,
            replica_max_rows: DEFAULT_REPLICA_MAX_ROWS,
            max_attempts: 10,
            retry_first: Duration::from_secs(5),
            sticky_cookie: crate::user::SESSION_COOKIE_NAME.to_string(),
            set_aside_failures: 3,
            set_aside_for: Duration::from_secs(30),
            forward_idle: DEFAULT_FORWARD_IDLE,
            forward_head: DEFAULT_FORWARD_HEAD,
            forward_first_byte: DEFAULT_FORWARD_FIRST_BYTE,
            ssh_tunnels: DEFAULT_SSH_TUNNELS,
        }
    }
}

impl EdgeSettings {
    /// A dedicated edge node (`front`, `front_edge` or `edge`): no business data of its own, so a path it switches as a whole goes
    /// the edge way for every item.
    pub fn edge_node(&self) -> bool {
        self.role.edge_node()
    }

    /// An all-in-one node (`moqui_conf__instance__node_role=all-in-one`, E12): a full server that decides per item by its owner
    /// ([`super::owner`]).
    pub fn all_in_one(&self) -> bool {
        self.role.all_in_one()
    }

    /// The edge end of a link, a dedicated edge node or an all-in-one node: it accepts links, and its queue and
    /// delegated calls go to its paired node.
    pub fn takes_links(&self) -> bool {
        self.role.takes_links()
    }

    /// The settings of a merged conf's `<edge>`, for a node of the given role. A bad number keeps its default, logged.
    pub fn parse(conf: &MNode, role: NodeRole) -> Self {
        let mut settings = Self {
            role,
            ..Self::default()
        };
        let Some(edge) = conf.first_named("edge") else {
            return settings;
        };
        let number = |name: &str, default: u64| -> u64 {
            let raw = edge.attribute(name).unwrap_or_default();
            let raw = raw.trim();
            if raw.is_empty() {
                return default;
            }
            let parsed: Result<u64, _> = raw.parse();
            parsed.unwrap_or_else(|_| {
                tracing::error!("edge {name}=\"{raw}\" is not a whole number; {default} is used");
                default
            })
        };
        settings.retention_days = u32::try_from(number("queue-retention-days", 14)).unwrap_or(14);
        settings.max_bytes = number("queue-max-megabytes", 1024).saturating_mul(1024 * 1024);
        settings.max_content_files = number("queue-max-content-files", DEFAULT_MAX_CONTENT_FILES);
        settings.mail_percent = number("queue-mail-percent", DEFAULT_MAIL_PERCENT).min(100);
        settings.content_calls = usize::try_from(number("content-calls", DEFAULT_CONTENT_CALLS as u64))
            .unwrap_or(DEFAULT_CONTENT_CALLS)
            .clamp(1, MAX_CONTENT_CALLS);
        settings.replica_max_rows = number("replica-max-rows", DEFAULT_REPLICA_MAX_ROWS);
        settings.max_attempts = u32::try_from(number("queue-max-attempts", 10)).unwrap_or(10).max(1);
        let retry = edge.attribute("queue-retry-seconds").unwrap_or_default();
        if !retry.trim().is_empty() {
            let seconds: Result<f64, _> = retry.trim().parse();
            match seconds {
                Ok(seconds) if seconds.is_finite() && seconds > 0.0 => {
                    settings.retry_first = Duration::from_secs_f64(seconds).min(MAX_RETRY);
                }
                _ => tracing::error!("edge queue-retry-seconds=\"{retry}\" is not a positive number; 5 is used"),
            }
        }
        let cookie = edge.attribute("sticky-cookie").unwrap_or_default();
        match cookie.trim() {
            "" => {}
            name if super::hosts::valid_cookie_name(name) => settings.sticky_cookie = name.to_string(),
            name => tracing::error!(
                "edge sticky-cookie=\"{name}\" is not a cookie name; {} is used",
                settings.sticky_cookie
            ),
        }
        settings.set_aside_failures = u32::try_from(number("set-aside-failures", 3)).unwrap_or(3).max(1);
        settings.set_aside_for = Duration::from_secs(number("set-aside-seconds", 30)).min(MAX_WAIT);
        let at_least_one =
            |name: &str, default: Duration| Duration::from_secs(number(name, default.as_secs()).max(1)).min(MAX_WAIT);
        settings.forward_idle = at_least_one("forward-idle-seconds", DEFAULT_FORWARD_IDLE);
        settings.content_call_time = at_least_one("content-call-seconds", DEFAULT_CONTENT_CALL_TIME);
        settings.forward_head = at_least_one("forward-head-seconds", DEFAULT_FORWARD_HEAD);
        settings.forward_first_byte =
            at_least_one("forward-first-byte-seconds", DEFAULT_FORWARD_FIRST_BYTE).min(settings.forward_head);
        settings.ssh_tunnels = usize::try_from(number("ssh-tunnels", DEFAULT_SSH_TUNNELS as u64))
            .unwrap_or(MAX_SSH_TUNNELS)
            .clamp(1, MAX_SSH_TUNNELS);
        for delegate in edge.named_iter("delegate") {
            let service = delegate.attribute("service").unwrap_or_default();
            let service = service.trim();
            if service.is_empty() {
                continue;
            }
            let allow_anonymous = delegate
                .attribute("allow-anonymous")
                .is_some_and(|flag| flag.trim() == "true");
            let timeout = delegate
                .attribute("timeout-seconds")
                .and_then(|raw| delegate_timeout(service, raw.trim()));
            settings.delegates.insert(
                crate::service::call::canonical(service),
                Delegate {
                    allow_anonymous,
                    timeout,
                },
            );
        }
        for kind in edge.named_iter("queue-kind") {
            let name = kind.attribute("name").unwrap_or_default().trim().to_string();
            let service = kind.attribute("service").unwrap_or_default().trim().to_string();
            if name.is_empty() || service.is_empty() {
                tracing::error!("an edge queue-kind needs a name and a service; one without is left out");
                continue;
            }
            let failed = kind.attribute("failed-service").unwrap_or_default().trim().to_string();
            if !failed.is_empty() {
                settings.failed.insert(name.clone(), failed);
            }
            settings.kinds.insert(name, service);
        }
        for set in edge.named_iter("replicate") {
            let name = set.attribute("set").unwrap_or_default().trim().to_string();
            if name.is_empty() {
                tracing::error!("an edge replicate needs a set name; one without is left out");
                continue;
            }
            let entities: Vec<ReplicaEntity> = set
                .named_iter("entity")
                .filter_map(|entity| {
                    let entity_name = entity.attribute("name").unwrap_or_default().trim().to_string();
                    let fields = entity
                        .attribute("fields")
                        .unwrap_or_default()
                        .split(',')
                        .map(str::trim)
                        .filter(|field| !field.is_empty())
                        .map(str::to_string)
                        .collect();
                    (!entity_name.is_empty()).then_some(ReplicaEntity {
                        name: entity_name,
                        fields,
                    })
                })
                .collect();
            settings.sets.push(ReplicaSet { name, entities });
        }
        settings
    }

    /// Whether an edge node runs `service` (a canonical name) on its local node.
    pub fn delegates(&self, service: &str) -> bool {
        self.delegates.contains_key(service)
    }

    /// The delegated service `service` (a canonical name), if the conf lists it.
    pub fn delegate(&self, service: &str) -> Option<&Delegate> {
        self.delegates.get(service)
    }

    /// The wait after the `attempt`th refusal (1 is the first).
    pub fn retry_after(&self, attempt: u32) -> Duration {
        let doubled = self
            .retry_first
            .saturating_mul(1_u32 << attempt.saturating_sub(1).min(16));
        doubled.min(MAX_RETRY)
    }
}

/// A delegate's `timeout-seconds`: none when empty; one that is not a positive number is logged and left out.
fn delegate_timeout(service: &str, raw: &str) -> Option<Duration> {
    if raw.is_empty() {
        return None;
    }
    let seconds: Result<f64, _> = raw.parse();
    match seconds {
        Ok(seconds) if seconds.is_finite() && seconds > 0.0 => Some(Duration::from_secs_f64(seconds)),
        _ => {
            tracing::error!(
                "edge delegate {service} timeout-seconds=\"{raw}\" is not a positive number; it is left out"
            );
            None
        }
    }
}

/// Set once some factory of this process takes links (an edge or all-in-one node) with delegated services, so a service call on any other node
/// does not look its factory's settings up.
static DELEGATING: AtomicBool = AtomicBool::new(false);

/// Whether a factory of this process may delegate service calls.
pub(crate) fn delegating() -> bool {
    DELEGATING.load(Ordering::Acquire)
}

/// The `<edge>` conf of `factory`, for the role the node booted with ([`init`]), read the first time and kept. A
/// factory made with no boot (a tool, a test's own) takes the node's role as it is at each call. Settings a test put in
/// place as the factory's own `EdgeSettings` extension come first.
pub fn settings(factory: &ExecutionContextFactory) -> Arc<EdgeSettings> {
    if let Some(given) = factory.extension_if_present::<EdgeSettings>() {
        return given;
    }
    let by_role = factory.extension(|_| ByRole::default());
    let pinned = *by_role.pinned.lock().unwrap_or_else(PoisonError::into_inner);
    read(factory, &by_role, pinned.unwrap_or_else(|| super::role_of(factory)))
}

/// At boot: hold the node to the role it booted with, so a later change of the `instance@node-role` property (a spec's step
/// as another role) does not change what this node delegates, queues or replicates. On a node that takes links, read
/// the `<edge>` conf now, so a service it delegates goes to the link from the first call, before the link is installed
/// or with no listener at all (then failing as offline), and never runs here.
pub(crate) fn init(factory: &ExecutionContextFactory) {
    let role = super::role_of(factory);
    if role.takes_links() {
        settings_as(factory, role);
    } else {
        let by_role = factory.extension(|_| ByRole::default());
        *by_role.pinned.lock().unwrap_or_else(PoisonError::into_inner) = Some(role);
    }
}

/// The settings read so far, by role, and the role the node is held to once [`settings_as`] named one.
#[derive(Default)]
struct ByRole {
    pinned: Mutex<Option<NodeRole>>,
    read: Mutex<HashMap<NodeRole, Arc<EdgeSettings>>>,
}

/// [`settings`] for a node of the given role, which [`settings`] then keeps to: at boot ([`init`]), and in tests.
pub(super) fn settings_as(factory: &ExecutionContextFactory, role: NodeRole) -> Arc<EdgeSettings> {
    let by_role = factory.extension(|_| ByRole::default());
    *by_role.pinned.lock().unwrap_or_else(PoisonError::into_inner) = Some(role);
    read(factory, &by_role, role)
}

/// The settings of `role`, read from the conf the first time.
fn read(factory: &ExecutionContextFactory, by_role: &ByRole, role: NodeRole) -> Arc<EdgeSettings> {
    if let Some(settings) = by_role.read.lock().unwrap_or_else(PoisonError::into_inner).get(&role) {
        return Arc::clone(settings);
    }
    let settings = match MNode::parse_shared("moqui-conf", &factory.conf_text()) {
        Ok(conf) => EdgeSettings::parse(&conf, role),
        Err(err) => {
            tracing::error!("the edge conf could not be read ({err}); nothing is delegated, queued or replicated");
            EdgeSettings {
                role,
                ..EdgeSettings::default()
            }
        }
    };
    if settings.takes_links() && !settings.delegates.is_empty() {
        DELEGATING.store(true, Ordering::Release);
    }
    let mut kept = by_role.read.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(kept.entry(role).or_insert_with(|| Arc::new(settings)))
}

#[cfg(test)]
#[path = "conf_tests.rs"]
mod tests;
