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

//! Session state owned by the [`ExecutionContext`] it belongs to.
//!
//! A bound web session also lives in the factory map and flushes to `moqui.server.HttpSession`.
//! The authorization cache stays on the context and is not written to the row. With no context
//! entered, reads see an empty session and writes are dropped.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar};
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use moqui_db::sql::{
    delete as sql_delete, insert as sql_insert, select as sql_select, update as sql_update, CompareOp, Condition,
    FieldRef, LimitOffset,
};
use moqui_lib::codec::hex_encode;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, wait, MutexGuard};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use super::authz::AuthzCheck;
use super::kept;
use super::login::now_millis;
use super::withhold::Withheld;
use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::driver::{DbConnection, DbRow};
use crate::entity::{cache, EntityFacade, EntityValue};

/// What the artifact authorization checks cached for the logged-in user, and when.
#[derive(Clone, Debug, Default)]
pub(crate) struct AuthzCache {
    pub(crate) generation: u64,
    pub(crate) groups: Option<Arc<std::collections::HashSet<String>>>,
    /// The earliest start or end still to come among the user's memberships when the groups were read: a membership
    /// begins or ends then with no write to move the generation ([`AuthzCache::pass_boundary`]).
    pub(crate) groups_until: Option<Value>,
    /// How many of those this session has passed. A read that one passed under is of memberships from before it, so it is
    /// not kept ([`super::authz`] `cached`).
    pub(crate) boundaries_passed: u64,
    /// The count of membership writes when they were last read ([`super::authz`] `note_written_memberships`).
    pub(crate) memberships_read: Option<u64>,
    /// The groups that read found, whoever made it and whether or not it was kept in `groups`.
    pub(crate) groups_read: Option<Arc<std::collections::HashSet<String>>>,
    /// The groups `unnarrowed` was read for: once they are not `groups_read`, the checks go.
    pub(crate) checked_groups: Option<Arc<std::collections::HashSet<String>>>,
    /// The count of writes to the checks' own rows that `checks` and `unnarrowed` are as of ([`super::authz`]
    /// `CHECK_WRITES`).
    pub(crate) check_writes: u64,
    pub(crate) checks: Option<Arc<[Arc<AuthzCheck>]>>,
    pub(crate) tarpit: BTreeMap<String, Arc<[TarpitCheck]>>,
    /// What is withheld from the user here: `turned_off` and the permissions of `floor` together ([`super::withhold`]). It
    /// belongs to the logged-in user, so a login or logout drops it with the rest of this cache.
    pub(crate) withheld: Option<Arc<Withheld>>,
    /// What the user turned off for agents, set for a run on the drawer or terminal, kept apart from what the credential
    /// withholds: it says that an agent is at work, and it stays when `floor` goes.
    pub(crate) turned_off: Option<Arc<Withheld>>,
    /// What a narrow credential's sign-in withholds (plans/archive/Sealed-Secrets.md §3.6 "Credential scope"): the sealed
    /// permissions its scope does not hold. Every narrowing set later keeps it ([`super::withhold`]), so the async,
    /// queued and agent work the request starts carries it; a login or logout drops it with the rest of this cache.
    pub(crate) floor: Option<Arc<Withheld>>,
    /// The scope of the narrow credential `floor` is of, carried with the request's async, queued and agent work.
    pub(crate) floor_scope: Option<String>,
    /// The user's checks without the narrowing of `withheld`, kept once read: a refusal asks whether the narrowing made
    /// it ([`super::authz`] `refused`).
    pub(crate) unnarrowed: Option<Arc<[Arc<AuthzCheck>]>>,
}

/// What narrows a user's authority in a session, of their [`AuthzCache`]: what they turned off for agents and what the
/// narrow credential they signed in by withholds. It is of one user.
#[derive(Clone, Debug, Default)]
pub(crate) struct Narrowing {
    withheld: Option<Arc<Withheld>>,
    turned_off: Option<Arc<Withheld>>,
    floor: Option<Arc<Withheld>>,
    floor_scope: Option<String>,
}

impl Narrowing {
    /// The narrowing of a user who turned off `turned_off` for agents, by a narrow credential of `floor_scope` when there
    /// is one: what [`Narrowing::carried`] gave, on the context of the work it was carried with.
    pub(crate) fn of(turned_off: Option<Arc<Withheld>>, floor_scope: Option<String>) -> Self {
        let floor = floor_scope
            .as_deref()
            .map(super::withhold::credential_floor)
            .map(Arc::new);
        Self {
            withheld: super::withhold::joined(turned_off.as_ref(), floor.as_deref()),
            turned_off,
            floor,
            floor_scope,
        }
    }

    /// What the user turned off for agents, and the scope of the credential, which gives its floor again.
    pub(crate) fn carried(&self) -> (Option<&Arc<Withheld>>, Option<&str>) {
        (self.turned_off.as_ref(), self.floor_scope.as_deref())
    }
}

impl AuthzCache {
    /// Nothing read yet, narrowed by `narrowing`: what a login of its user starts from.
    fn narrowed(narrowing: Narrowing) -> Self {
        Self {
            withheld: narrowing.withheld,
            turned_off: narrowing.turned_off,
            floor: narrowing.floor,
            floor_scope: narrowing.floor_scope,
            ..Self::default()
        }
    }

    fn narrowing(&self) -> Narrowing {
        Narrowing {
            withheld: self.withheld.clone(),
            turned_off: self.turned_off.clone(),
            floor: self.floor.clone(),
            floor_scope: self.floor_scope.clone(),
        }
    }

    /// Keep the earliest of `dates`, each a start or end of a membership, and the one noted before.
    pub(crate) fn note_boundaries(&mut self, dates: Vec<Value>) {
        for date in dates {
            let later = self
                .groups_until
                .as_ref()
                .is_some_and(|first| super::authz::grant_not_ended(Some(&date), first));
            if !later {
                self.groups_until = Some(date);
            }
        }
    }

    /// Drop what was read for the user's groups once a membership started or ended since, so a long-lived context (an
    /// agent run, a job) sees it. Only the groups' own rows go: what the user or a narrow credential withholds stays,
    /// since a cache read again without it would widen what the context may do.
    pub(crate) fn pass_boundary(&mut self) {
        let Some(until) = &self.groups_until else {
            return;
        };
        if super::authz::grant_not_ended(Some(until), &super::login::now_value()) {
            return;
        }
        self.groups_until = None;
        self.boundaries_passed += 1;
        self.groups = None;
        self.checks = None;
        self.unnarrowed = None;
        self.tarpit.clear();
    }
}

/// One tarpit rule for an artifact type, for the user's groups.
#[derive(Clone, Debug)]
pub(crate) struct TarpitCheck {
    pub(crate) artifact_name: String,
    pub(crate) name_is_pattern: bool,
    pub(crate) max_hits_count: i64,
    pub(crate) max_hits_duration: i64,
    pub(crate) tarpit_duration: i64,
}

/// The session cookie's name over plain http.
pub const SESSION_COOKIE_NAME: &str = "moqui.session";
/// The session cookie's name over https (SEC-WEB-05): a browser keeps a `__Host-` cookie only when it is `Secure`, has
/// `Path=/` and names no `Domain`, so a page on another host of the domain (a sibling subdomain, a plain-http page of
/// the same name) cannot plant or shadow it. A request over https reads only this name: one that brings the plain
/// name has no session, so its user signs in again once after the rename.
pub const SECURE_SESSION_COOKIE_NAME: &str = "__Host-moqui.session";

/// The session cookie's name for a request over https or plain http. On a dev instance the port it listens on follows
/// (`__Host-moqui.session.8443`): a browser keeps one set of cookies for every port of a host, so with one name two
/// servers on localhost replace each other's session and sign the user out of both.
pub fn session_cookie_name(https: bool) -> Cow<'static, str> {
    let name = if https {
        SECURE_SESSION_COOKIE_NAME
    } else {
        SESSION_COOKIE_NAME
    };
    match dev_cookie_port(https) {
        Some(port) => Cow::Owned(format!("{name}.{port}")),
        None => Cow::Borrowed(name),
    }
}

/// The port in a dev instance's session cookie name: the one its listener of the request's scheme has in the conf, else
/// (a proxy in front ends TLS) the other's. `None` for another purpose, a port of the kernel's choosing, and a node
/// behind an edge or front node, whose browsers are at that node's address and whose members share their sessions.
fn dev_cookie_port(https: bool) -> Option<u16> {
    use crate::context::conf_env::{setting, switch_on, webroot_setting};
    if !crate::devtools::is_dev_instance()
        || [crate::edge::NODE_URL, crate::edge::FRONT_URL]
            .iter()
            .any(|name| !setting(name).is_empty())
    {
        return None;
    }
    let schemes = if https { ["https", "http"] } else { ["http", "https"] };
    let scheme = schemes
        .into_iter()
        .find(|scheme| switch_on(&webroot_setting(&format!("{scheme}-listen-enabled"))))?;
    webroot_setting(&format!("{scheme}-listen-port"))
        .parse()
        .ok()
        .filter(|port| *port != 0)
}
pub const VISITOR_COOKIE_NAME: &str = "moqui.visitor";
/// The visitor cookie's name over https, the only one read there, as [`SECURE_SESSION_COOKIE_NAME`].
pub const SECURE_VISITOR_COOKIE_NAME: &str = "__Host-moqui.visitor";

/// The visitor cookie's name for a request over https or plain http.
pub fn visitor_cookie_name(https: bool) -> &'static str {
    if https {
        SECURE_VISITOR_COOKIE_NAME
    } else {
        VISITOR_COOKIE_NAME
    }
}

const HTTP_SESSION: &str = "moqui.server.HttpSession";
const VISITOR: &str = "moqui.server.Visitor";
pub(super) const VISIT: &str = "moqui.server.Visit";
const DELEGATED_SESSION: &str = "moqui.security.public.DelegatedSession";
const USER_ACCOUNT: &str = "moqui.security.UserAccount";
const SAVED: &str = "moqui.saved.parameters";
const ERROR_PARAMETERS: &str = "moqui.error.parameters";
const MESSAGE_PUBLIC: &str = "moqui.message.public";
const MESSAGE_ERROR: &str = "moqui.message.error";
/// The type of each saved message (`info`, `success`, `warning`, `danger`), in the order of the messages.
const MESSAGE_TYPES: &str = "moqui.message.types";
/// The validation errors a failed submit left, each `{form, field, serviceName, message}`.
const MESSAGE_VALIDATION: &str = "moqui.message.validationErrors";
const SCREEN_HISTORY: &str = "moqui.screen.history";
const LAST_PATH: &str = "moqui.screen.last.path";
const LAST_PARAMETERS: &str = "moqui.screen.last.parameters";
const MAX_FLUSH_ATTEMPTS: usize = 5;
/// Live sessions a factory keeps when `session-config` `max` is unset.
pub(crate) const DEFAULT_MAX_LIVE: usize = 10_000;
/// The bytes of attributes that each session of `session-config` `max` stands for: together the sessions in memory hold
/// no more than `max` of these, 160 MiB at the default, whatever a few of them hold.
const SESSION_BYTES: usize = 16 << 10;
const VISITOR_MAX_AGE: u64 = 31_536_000;
/// The attribute of a session with a new id ([`renew_id`]) until the first request with it: the id before, which that
/// request ends.
const MOVED_FROM: &str = "moquiMovedFrom";
/// The attribute of a session whose user got a new id for it ([`renew_id`]): `{to, until}`, that id and when this one ends
/// if the new one was not used before, epoch millis.
const MOVING: &str = "moquiMoving";
/// How long a session's old id goes on for a browser that did not get the new one ([`MOVING`]).
const MOVING_MILLIS: i64 = 30_000;
/// The attribute with the ids a session had before, each as [`id_hash`], the last [`RENEWED_KEPT`] of them: how a server
/// that did not see them end, or was started since, knows a late request with one ([`Renewed`]).
const RENEWED: &str = "moquiRenewedIds";
const RENEWED_KEPT: usize = 20;
/// How long after an old id ended a request with it is sent round again, once ([`Resolved::Again`]).
const AGAIN_MILLIS: i64 = 30_000;
/// How many requests with one old id are sent round: what [`Renewed::sent`] holds at the most.
const AGAIN_KEPT: usize = 50;
/// How long an id that was replaced is remembered when no session here says it had it ([`RENEWED`]).
const RENEWED_MILLIS: i64 = 3_600_000;
/// The attribute of a session made for a browser whose last one a limit ended, naming that setting of `session-config`
/// ([`BY_HOURS`], [`BY_COUNT`]): the sign-in page says so once (webroot `Login.xml`).
const ENDED_BY: &str = "moquiSessionEndedBy";
const BY_HOURS: &str = "absolute-hours";
const BY_COUNT: &str = "max-per-user";
/// How long the server that ended a session at a limit can say so.
const ENDED_BY_MILLIS: i64 = 24 * 3_600_000;
/// What a session holds while a sign-in is under way in it: the password proved ([`super::pre_authc`]), a provider's
/// sign-in begun (`service/sso.rs`, `service/sso_app.rs`), and a PASS site's (mr-pass `service/pass/Account.js`, framework
/// `org/moqui/public/Account.js`), with the visitor signed in there ([`SIGNED_IN`]).
const SIGN_IN_STEPS: [&str; 8] = [
    super::pre_authc::PRE_AUTHC,
    "moquiAuthFlowPending",
    "moquiAppAuthPending",
    "moquiAuthFlowAsked",
    "passSsoState",
    "passSsoHandoffId",
    "passSendableFactors",
    SIGNED_IN,
];
/// `sessionId` is dictionary type `id` (`VARCHAR(40)`). Hex encoding uses two characters per byte.
const SESSION_ID_BYTES: usize = 20;
/// `sessionToken` is `text-short` (`VARCHAR(63)`). Twenty bytes is forty hex characters.
const SESSION_TOKEN_BYTES: usize = 20;
const ROW_FIELDS: &[&str] = &[
    "sessionId",
    "userId",
    "visitId",
    "visitorId",
    "locale",
    "timeZone",
    "sessionToken",
    "attributes",
    "sessionRevision",
    "lastUpdatedStamp",
];
const INSERT_COLUMNS: &[&str] = ROW_FIELDS;

type SessionMac = Hmac<Sha256>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlushMode {
    Eventual,
    Guarantee,
}

/// Factory-owned sessions and the flush mode from the `webroot` webapp's `session-config` `flush`.
///
/// The lock is held only over memory. A flush copies what it writes, claims the id in `flushing`
/// and does its SQL without the lock.
pub struct SessionTable {
    pub(crate) mode: FlushMode,
    sessions: BTreeMap<String, LiveSession>,
    /// Millis of the last sweep of expired `HttpSession` rows.
    last_purge: i64,
    /// Most live sessions kept, from `session-config` `max`. `None` keeps every session.
    max_live: Option<usize>,
    /// The bytes added to sessions since [`evict_over_cap`] last counted what they hold.
    grown: usize,
    /// Ids a flush or a row delete is working on. One at a time per id.
    flushing: BTreeSet<String>,
    /// Signalled when an id leaves `flushing`.
    flushed: Arc<Condvar>,
    /// Sessions that expired since the listeners last heard, for their `sessionDestroyed` ([`take_expired`]).
    expired: Vec<String>,
    /// The last id a bounded flush reached; the next one starts after it ([`flush_dirty_bounded`]).
    flush_cursor: Option<String>,
    /// The ids that ended because their session has another, by [`id_hash`].
    renewed: HashMap<String, Renewed>,
    /// The ids of sessions a limit ended, by [`id_hash`], with the limit and when ([`ENDED_BY`]).
    limited: HashMap<String, (&'static str, i64)>,
}

impl SessionTable {
    pub(crate) fn new(mode: FlushMode, max_live: Option<usize>) -> Self {
        Self {
            mode,
            sessions: BTreeMap::new(),
            last_purge: 0,
            max_live,
            grown: 0,
            flushing: BTreeSet::new(),
            flushed: Arc::new(Condvar::new()),
            expired: Vec::new(),
            flush_cursor: None,
            renewed: HashMap::new(),
            limited: HashMap::new(),
        }
    }

    /// The session `id` ended at `limit`.
    fn note_limited(&mut self, id: &str, limit: &'static str) {
        self.limited.insert(id_hash(id), (limit, now_millis()));
    }

    /// Whether `id` names a session here that a request may be given now.
    fn is_live(&self, id: &str) -> bool {
        self.sessions
            .get(id)
            .is_some_and(|live| !live.retired && moving(&live.attributes).is_none_or(|(_, until)| now_millis() < until))
    }

    /// `id` ended, its session has the id `to` now. One that ended before stays ended since then.
    fn note_renewed(&mut self, id: &str, to: &str, ending: Ending) {
        let now = now_millis();
        let known = self.renewed.entry(id_hash(id)).or_insert_with(|| Renewed {
            to: to.to_string(),
            ended_at: None,
            again: true,
            follows: true,
            sent: HashMap::new(),
            noted: now,
        });
        known.to = to.to_string();
        known.follows &= ending.follows;
        known.again &= ending.again;
        known.ended_at.get_or_insert(ending.at);
    }

    /// Whether the session `id` ended here because it moved to another id (a sign-in, a re-authentication), not by signing out.
    fn has_moved(&self, id: &str) -> bool {
        self.renewed
            .get(&id_hash(id))
            .is_some_and(|known| known.again && known.ended_at.is_some())
    }

    /// The ids the session `id` says it had ([`RENEWED`]), for a server that did not see them end.
    fn note_renewed_before(&mut self, id: &str) {
        let Some(live) = self.sessions.get(id) else {
            return;
        };
        let now = now_millis();
        for hash in renewed_ids(&live.attributes) {
            self.renewed.entry(hash).or_insert_with(|| Renewed {
                to: id.to_string(),
                ended_at: None,
                again: false,
                follows: false,
                sent: HashMap::new(),
                noted: now,
            });
        }
    }

    /// What becomes of the web request `asked`, which came with the replaced id `id`; none when `id` is no such one.
    fn late(&mut self, id: &str, asked: Asked<'_>) -> Option<Late> {
        let (to, follows, again) = self.renewed_to(id)?;
        let known = self.renewed.get_mut(&id_hash(id))?;
        let before = known.ended_at.is_some_and(|ended_at| asked.at < ended_at);
        if before && follows {
            return Some(Late::Follows(to));
        }
        let now = now_millis();
        let soon = before || known.ended_at.is_some_and(|ended_at| now < ended_at + AGAIN_MILLIS);
        if !again || !soon {
            return Some(Late::Alone);
        }
        let full = known.sent.len() >= AGAIN_KEPT;
        Some(match known.sent.entry(id_hash(asked.what)) {
            // it came after the answer that sent it round: its client has no other cookie
            Entry::Occupied(sent) if asked.at >= *sent.get() => Late::Alone,
            // the same from another tab, on its way already
            Entry::Occupied(_) => Late::Again(to),
            Entry::Vacant(_) if full => Late::Alone,
            Entry::Vacant(sent) => {
                sent.insert(now);
                Late::Again(to)
            }
        })
    }

    /// The id the session of the ended id `id` has now, whether what had `id` goes on in it, and whether a request with
    /// `id` may be sent round to it ([`Renewed::again`]), through every id between.
    fn renewed_to(&self, id: &str) -> Option<(String, bool, bool)> {
        let mut known = self.renewed.get(&id_hash(id))?;
        let (mut follows, mut again) = (known.follows, known.again);
        for _ in 0..RENEWED_KEPT {
            if self.is_live(&known.to) {
                break;
            }
            // one that is still to end by its time says itself where its session goes
            let Some(next) = self.renewed.get(&id_hash(&known.to)) else {
                break;
            };
            follows &= next.follows;
            again &= next.again;
            known = next;
        }
        let due = self.sessions.get(&known.to).filter(|live| !live.retired);
        match due.and_then(|live| moving(&live.attributes)) {
            Some((to, until)) if until <= now_millis() => Some((to, follows, again)),
            _ => Some((known.to.clone(), follows, again)),
        }
    }
}

impl SessionTable {
    fn put(&mut self, id: String, live: LiveSession) {
        self.grown += held(&live);
        self.sessions.insert(id, live);
    }
}

/// The bytes a session's attributes take in memory, about: twice, as a session holds what its row has beside them.
fn held(live: &LiveSession) -> usize {
    2 * live
        .attributes
        .iter()
        .map(|(name, value)| name.len() + json_bytes(value))
        .sum::<usize>()
}

fn json_bytes(value: &Json) -> usize {
    std::mem::size_of::<Json>()
        + match value {
            Json::String(text) => text.len(),
            Json::Array(items) => items.iter().map(json_bytes).sum(),
            Json::Object(map) => map.iter().map(|(name, value)| name.len() + json_bytes(value)).sum(),
            Json::Null | Json::Bool(_) | Json::Number(_) => 0,
        }
}

/// A session id as [`RENEWED`] and [`Renewed`] keep it: the id itself is what a cookie names.
fn id_hash(id: &str) -> String {
    hex_encode(&Sha256::digest(id.as_bytes())[..16])
}

/// [`RENEWED`] of a session's attributes.
fn renewed_ids(attributes: &BTreeMap<String, Json>) -> Vec<String> {
    let ids = attributes.get(RENEWED).and_then(Json::as_array);
    ids.into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_string)
        .collect()
}

/// Add `id` to the ids the session of `attributes` had ([`RENEWED`]).
fn add_renewed_id(attributes: &mut BTreeMap<String, Json>, id: &str) {
    let mut ids = renewed_ids(attributes);
    let hash = id_hash(id);
    ids.retain(|known| *known != hash);
    ids.push(hash);
    let over = ids.len().saturating_sub(RENEWED_KEPT);
    attributes.insert(
        RENEWED.to_string(),
        Json::Array(ids.into_iter().skip(over).map(Json::String).collect()),
    );
}

/// [`MOVING`] of a session's attributes: the id its user got for it, and when this one ends.
fn moving(attributes: &BTreeMap<String, Json>) -> Option<(String, i64)> {
    let moving = attributes.get(MOVING)?;
    Some((moving.get("to")?.as_str()?.to_string(), moving.get("until")?.as_i64()?))
}

/// An attribute of the `webroot` webapp's `session-config` in the merged conf, trimmed.
fn session_config_attr(conf: &MNode, name: &str) -> String {
    conf.first_named("webapp-list")
        .and_then(|list| list.first_named_attrs("webapp", &[("name", "webroot")]))
        .and_then(|webapp| webapp.first_named("session-config"))
        .and_then(|config| config.attribute(name))
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

/// The flush mode (`session-config` `flush`) and the most live sessions (`max`, 10000 when unset; 0 or a negative
/// value keeps every session) from the merged conf.
pub(crate) fn settings_from_conf(conf: &MNode) -> Result<(FlushMode, Option<usize>), Error> {
    let mode = match session_config_attr(conf, "flush").as_str() {
        "" | "eventual" => FlushMode::Eventual,
        "guarantee" => FlushMode::Guarantee,
        other => {
            return Err(Error::new(format!(
                "session-config flush must be eventual or guarantee, not {other}"
            )))
        }
    };
    let max_live = match session_config_attr(conf, "max").parse::<i64>() {
        Ok(max) if max > 0 => Some(usize::try_from(max).unwrap_or(usize::MAX)),
        Ok(_) => None,
        Err(_) => Some(DEFAULT_MAX_LIVE),
    };
    Ok((mode, max_live))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Column {
    UserId,
    VisitId,
    VisitorId,
    Locale,
    TimeZone,
    SessionToken,
}

#[derive(Clone, Debug, Default)]
struct Columns {
    user_id: Option<String>,
    visit_id: Option<String>,
    visitor_id: Option<String>,
    locale: Option<String>,
    time_zone: Option<String>,
    session_token: Option<String>,
}

#[derive(Clone, Debug)]
struct Snapshot {
    revision: i64,
    revision_value: Value,
    columns: Columns,
    attributes: BTreeMap<String, Json>,
}

#[derive(Clone, Debug)]
struct LiveSession {
    columns: Columns,
    username: Option<String>,
    anonymous: bool,
    attributes: BTreeMap<String, Json>,
    dirty_columns: BTreeSet<Column>,
    dirty_json: BTreeSet<String>,
    snapshot: Option<Snapshot>,
    /// Its row was there when the request began that put this back in the table ([`store_view`]): without the row now, the
    /// session has ended meanwhile.
    had_row: bool,
    invalidated: bool,
    /// Previous id after password rotation. Not flushed and not adopted.
    retired: bool,
    /// Millis of the last request that bound this session.
    last_access: i64,
    /// Millis when `lastUpdatedStamp` was last written or queued for writing.
    touch_mark: i64,
    /// Write `lastUpdatedStamp` at the next flush even with no dirty field.
    touch: bool,
    /// Changes whenever something a flush writes changes, so a flush that ran without the lock
    /// can tell whether it wrote the latest state.
    revision: u64,
    /// The client address [`remember_client_ip`] last stored on the visit, so a request from the same address writes
    /// nothing. Not flushed.
    client_ip: Option<String>,
}

/// An id that ended because its session has another ([`renew_id`], [`rotate_on_password_login`]). While it is known, no
/// answer to a request with it sets a session cookie, which would take the place of the one the browser has by then.
#[derive(Clone, Debug)]
struct Renewed {
    to: String,
    /// When it ended, epoch millis: a request whose head came before that is the session's still, if `follows`. None when
    /// only the session's list names it ([`RENEWED`]), so it ended before now.
    ended_at: Option<i64>,
    /// Whether its session has another cookie to come back with: a request with it is sent round, for [`AGAIN_MILLIS`] or
    /// if its head came before the ending. Not after signing out, here or everywhere, nor when the time was up with no
    /// use of the new id.
    again: bool,
    /// The requests with it that were sent round, by [`id_hash`] of what they asked for ([`Asked::what`]), and when. A
    /// repeat is not sent again: the browser has no other cookie. Another server of a cluster does not know, and may send
    /// it once more.
    sent: HashMap<String, i64>,
    /// Whether what had the old id goes on in the session: after a re-authentication, by its own user. Not after a
    /// sign-in (the old session was another's, or nobody's), nor when the old id was ended for good.
    follows: bool,
    /// When this server learned of it.
    noted: i64,
}

/// How an old id ends: what of [`Renewed`] its ending decides.
#[derive(Clone, Copy, Debug)]
struct Ending {
    at: i64,
    again: bool,
    follows: bool,
}

/// A web request, as which session it is given depends on it ([`bind_request`]).
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> {
    /// When its head came, epoch millis ([`crate::web::WebRequest::arrived_at`]).
    pub at: i64,
    /// Its method and address: what tells its repeat ([`Resolved::Again`]).
    pub what: &'a str,
}

/// What becomes of a request with a replaced id ([`SessionTable::late`]).
enum Late {
    /// It began before the id ended, and is of the session that has this id now.
    Follows(String),
    /// Sent round, once, to the session that has this id now.
    Again(String),
    /// Served with a session for itself alone.
    Alone,
}

/// The session a request is given ([`resolve_id`]).
enum Resolved {
    /// The one its cookie names.
    Own(String),
    /// The one that had the cookie's id when the request began, under the id it has now.
    Followed(String),
    /// One made for it. `replaced` when the cookie's id is one that was replaced: it goes with the request, and its cookie
    /// is sent only for a sign-in ([`sends_session`]).
    Made { id: String, replaced: Option<String> },
    /// None: the browser is to send the request again, with the cookie it has by now.
    Again,
}

/// How the bound session stands to the id its request came with.
#[derive(Clone, Debug, Default)]
enum Standing {
    #[default]
    Plain,
    /// [`Resolved::Followed`], with the session's id at the bind.
    Followed(String),
    /// [`Resolved::Made`] in the place of this id, which was replaced.
    Replaced(String),
}

/// What [`flush_id`] writes, copied from the live session under the lock.
struct FlushPlan {
    revision: u64,
    columns: Columns,
    attributes: BTreeMap<String, Json>,
    dirty_columns: BTreeSet<Column>,
    dirty_json: BTreeSet<String>,
    snapshot: Option<Snapshot>,
    had_row: bool,
    invalidated: bool,
}

struct Base {
    exists: bool,
    revision: i64,
    revision_value: Value,
    columns: Columns,
    attributes: BTreeMap<String, Json>,
}

struct Merged {
    columns: Columns,
    attributes: BTreeMap<String, Json>,
    revision: i64,
}

#[derive(Clone, Default)]
pub(crate) struct Memory {
    pub(crate) authz: AuthzCache,
    /// The narrowed users this context has worked for, beside its own user: those signed in before on it, and in a scope
    /// of its own ([`super::system`]) or async work the ones it was made for, each with what narrowed them. An internal
    /// login of one of them here is as narrow ([`set_user`]). A sign-in with a credential drops it
    /// ([`forget_narrowed_callers`]); no web session stores it, so a request starts with none.
    narrowed_callers: Vec<(String, Narrowing)>,
    user_id: Option<String>,
    username: Option<String>,
    visit_id: Option<String>,
    visitor_id: Option<String>,
    locale: Option<String>,
    time_zone: Option<String>,
    csrf_token: Option<String>,
    anonymous: bool,
    flash: Vec<String>,
    flash_errors: Vec<String>,
    saved: BTreeMap<String, String>,
    errors: BTreeMap<String, String>,
    screen_history: Vec<String>,
    attributes: BTreeMap<String, Json>,
    bound_id: Option<String>,
    /// The bound session had an `HttpSession` row when it was bound.
    had_row: bool,
    factory: Option<Arc<ExecutionContextFactory>>,
    dirty_columns: BTreeSet<Column>,
    dirty_json: BTreeSet<String>,
    /// A shared device's request ([`super::device`]): the display account is this context's user for the request, and
    /// what the web session itself holds is kept here, so nothing of the device's identity is ever stored in it.
    device: Option<DeviceHold>,
    /// The kind of login key this context's user signed in with ([`super::login::LoginKeyKind`]), for this request
    /// only: never stored in the web session, and gone at the next login, logout or bind.
    login_key_kind: Option<super::login::LoginKeyKind>,
    /// The stored (hashed) key of the login key this context's user signed in with, of any kind, for this request only,
    /// as `login_key_kind` (`ec.user.loginKeyId`): the id of its `UserLoginKey` row, never the key itself.
    login_key_id: Option<String>,
    /// The stored (hashed) key of a device's key this context's user signed in with, for this request only, as
    /// `login_key_kind`: where a re-authentication in the request is kept for the device's next ones.
    device_key: Option<String>,
    /// The stored (hashed) key of a key made for one service alone (`UserLoginKey.scope`) this context's user signed in
    /// with, for this request only, as `login_key_kind`: the one key such a request may end.
    scoped_key: Option<String>,
    /// This context's user signed in by an app password, for this request only, as `login_key_kind`: a credential the
    /// sealed permissions refuse ([`narrow_credential`], plans/archive/Sealed-Secrets.md §3.6).
    app_password: Option<String>,
    /// The scope of the narrow credential this context's user signed in with, for this request only: the route an app
    /// password was taken for (`ai`, `ssh`, ...), or the one service a key was made for (`gateway`, `terminal`, `git`
    /// for an access token). The sealed permissions it still holds are that scope's own ([`narrow_scope`]).
    narrow_scope: Option<String>,
}

/// The identity of the bound web session under a request that runs as someone the session never holds: a shared
/// device's (with what the device may open, `scope`), or a key's made for one service alone ([`hold_for_scoped_key`],
/// no scope), which keeps the session's token, locale and time zone too (`kept`).
#[derive(Clone)]
struct DeviceHold {
    scope: Option<Arc<super::device::DeviceScope>>,
    user_id: Option<String>,
    username: Option<String>,
    anonymous: bool,
    kept: Option<KeptView>,
}

/// What of the web session a key's login made for one service alone would change, held as the session had it.
#[derive(Clone)]
struct KeptView {
    csrf_token: Option<String>,
    locale: Option<String>,
    time_zone: Option<String>,
    /// The session's attributes as the hold found them: what the request writes to them stays the request's.
    attributes: BTreeMap<String, Json>,
}

impl Memory {
    /// The session's user, for the thread's activity mirror (`context/activity.rs`).
    pub(crate) fn user_id(&self) -> Option<&str> {
        self.user_id.as_deref()
    }

    /// The narrowed users this session works or worked for: its own, when narrowed, and those before them. What a scope
    /// made from it is for ([`Memory::enter_scope`]), and what it keeps when its user changes ([`set_user`]).
    pub(crate) fn narrowed_callers(&self) -> Vec<(String, Narrowing)> {
        let own = self
            .user_id
            .iter()
            .map(|user_id| (user_id.clone(), self.authz.narrowing()));
        let outer = self.narrowed_callers.iter();
        own.chain(
            outer
                .filter(|(user_id, _)| self.user_id.as_ref() != Some(user_id))
                .cloned(),
        )
        .filter(|(_, narrowing)| narrowing.withheld.is_some() || narrowing.floor.is_some())
        .collect()
    }

    /// This session is of a scope, or of async work, made for `narrowed_callers`.
    pub(crate) fn enter_scope(&mut self, narrowed_callers: Vec<(String, Narrowing)>) {
        self.narrowed_callers = narrowed_callers;
    }
}

struct ThreadView {
    bound_id: Option<String>,
    factory: Option<Arc<ExecutionContextFactory>>,
    user_id: Option<String>,
    username: Option<String>,
    visit_id: Option<String>,
    visitor_id: Option<String>,
    locale: Option<String>,
    time_zone: Option<String>,
    csrf_token: Option<String>,
    anonymous: bool,
    attributes: BTreeMap<String, Json>,
    dirty_columns: BTreeSet<Column>,
    dirty_json: BTreeSet<String>,
    had_row: bool,
}

/// Borrow of one web session on this thread. Drop copies dirty fields back to the factory.
#[must_use = "dropping the guard unbinds the web session"]
pub struct SessionGuard {
    https: bool,
}

impl SessionGuard {
    pub fn session_id(&self) -> String {
        self.cookies().session_id()
    }

    pub fn visitor_id(&self) -> Option<String> {
        self.cookies().visitor_id()
    }

    pub fn session_cookie_header(&self) -> Result<String, Error> {
        self.cookies().session_cookie_header()
    }

    pub fn visitor_cookie_header(&self) -> Option<String> {
        self.cookies().visitor_cookie_header()
    }

    /// The bound session's cookies, for a response head made while the guard is held (a response sent as it is
    /// written, `web::stream`).
    pub fn cookies(&self) -> SessionCookies {
        SessionCookies { https: self.https }
    }
}

/// The cookies of the session bound on this thread, while its [`SessionGuard`] is held.
#[derive(Clone, Copy, Debug)]
pub struct SessionCookies {
    https: bool,
}

impl SessionCookies {
    pub fn session_id(&self) -> String {
        with_session(|session| session.bound_id.clone().unwrap_or_default())
    }

    pub fn visitor_id(&self) -> Option<String> {
        with_session(|session| session.visitor_id.clone())
    }

    pub fn session_cookie_header(&self) -> Result<String, Error> {
        format_session_cookie(&self.session_id(), self.https)
    }

    /// The visitor's cookie; none where the server keeps no visitors, though the session may have one from before.
    pub fn visitor_cookie_header(&self) -> Option<String> {
        bound_factory()
            .is_none_or(|factory| stats_enabled(&factory, "visitor-enabled"))
            .then(|| self.visitor_id())
            .flatten()
            .map(|visitor_id| format_visitor_cookie(&visitor_id, self.https))
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        unbind_current();
    }
}

/// Bind this thread to a factory session.
///
/// `session_cookie` is the `moqui.session` value. A bad MAC, a missing row, or a malformed value
/// mints a new id. `visitor_cookie` is the `moqui.visitor` value.
pub fn bind(
    factory: &Arc<ExecutionContextFactory>,
    session_cookie: Option<&str>,
    visitor_cookie: Option<&str>,
    https: bool,
) -> Result<SessionGuard, Error> {
    let presented = presented_id(session_cookie)?;
    let keeps_cookies = keeps_cookies(session_cookie, visitor_cookie);
    let found = resolve_id(factory, presented.as_deref(), None)?;
    bind_resolved(factory, found, keeps_cookies, visitor_cookie, https)
}

/// [`bind`] for the web request `asked`. Which session it belongs to was decided when its head came, however long its body
/// and its wait for a worker took: one that came with the id its session had before a re-authentication meanwhile is the
/// session's all the same, with none of the recent sign-in ([`began_before`]). `None` when the browser is to send it again
/// instead: it was on its way with an id that ended, which the browser has another for by now. That is once: a repeat with
/// the same id is of a client that never got the other, and is served as anybody's with no session, whose sign-in is taken.
///
/// # Errors
///
/// As [`bind`].
pub fn bind_request(
    factory: &Arc<ExecutionContextFactory>,
    session_cookie: Option<&str>,
    visitor_cookie: Option<&str>,
    https: bool,
    asked: Asked<'_>,
) -> Result<Option<SessionGuard>, Error> {
    let presented = presented_id(session_cookie)?;
    let found = resolve_id(factory, presented.as_deref(), Some(asked))?;
    let keeps_cookies = match &found {
        Resolved::Again => return Ok(None),
        // a visit is of a session that goes on; a sign-in in it starts its own
        Resolved::Made { replaced: Some(_), .. } => false,
        _ => keeps_cookies(session_cookie, visitor_cookie),
    };
    bind_resolved(factory, found, keeps_cookies, visitor_cookie, https).map(Some)
}

/// Whether the client keeps cookies. A request with no moqui cookie may come from one that keeps none, such as a crawler,
/// which would leave a Visitor and a Visit behind on every request. Its visit starts when the session cookie comes back or
/// a user logs in.
fn keeps_cookies(session_cookie: Option<&str>, visitor_cookie: Option<&str>) -> bool {
    [session_cookie, visitor_cookie]
        .iter()
        .any(|cookie| cookie.is_some_and(|value| !value.trim().is_empty()))
}

/// Bind this thread to the factory session `id`, already authenticated by the caller with a MAC of its own (the PASS
/// authority's session handle, `crate::pass_authority`, which is never a `moqui.session` cookie); `None`, or an id with
/// no session, mints a new one. Its visit starts when the id comes back or a user logs in, as for [`bind`].
pub fn bind_id(factory: &Arc<ExecutionContextFactory>, id: Option<&str>, https: bool) -> Result<SessionGuard, Error> {
    let id = id.filter(|id| is_session_id(id));
    let found = resolve_id(factory, id, None)?;
    bind_resolved(factory, found, id.is_some(), None, https)
}

fn bind_resolved(
    factory: &Arc<ExecutionContextFactory>,
    found: Resolved,
    keeps_cookies: bool,
    visitor_cookie: Option<&str>,
    https: bool,
) -> Result<SessionGuard, Error> {
    if !ExecutionContext::is_entered() {
        return Err(Error::new("no execution context"));
    }
    if with_session(|session| session.bound_id.is_some()) {
        return Err(Error::new("a web session is already bound"));
    }
    // the browser has the id it sends: the one before it ends
    let used = matches!(&found, Resolved::Own(_));
    let (id, created, standing) = match found {
        Resolved::Own(id) => (id, false, Standing::Plain),
        Resolved::Followed(id) => (id.clone(), false, Standing::Followed(id)),
        Resolved::Made { id, replaced } => (id, true, replaced.map_or(Standing::Plain, Standing::Replaced)),
        Resolved::Again => return Err(Error::new("no session for a request that is to be sent again")),
    };
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.made = created;
            request.standing = standing;
        }
    });
    touch_session(factory, &id);
    if used {
        end_id_before(factory, &id, true);
    }
    install_thread(factory, &id)?;
    if created {
        let scripts = factory.webapp_scripts();
        if scripts.has_listeners() {
            scripts.fire("sessionCreated", session_event(&id));
        }
    }
    let visit = if keeps_cookies {
        ensure_visit(factory, visitor_cookie)
    } else {
        Ok(())
    };
    if let Err(err) = visit.and_then(|_| refresh_from_account()) {
        unbind_current();
        if created {
            lock_sessions(factory).sessions.remove(&id);
        }
        return Err(err);
    }
    evict_over_cap(factory, &id);
    Ok(SessionGuard { https })
}

/// The event of a session listener: `{sessionId}`.
pub(crate) fn session_event(id: &str) -> Value {
    let mut map = indexmap::IndexMap::default();
    map.insert("sessionId".to_string(), Value::string(id));
    Value::Map(map)
}

/// Start the visit a bound web session put off, for a login on it.
pub(crate) fn start_deferred_visit() -> Result<(), Error> {
    let factory = with_session(|session| session.bound_id.as_ref().and(session.factory.clone()));
    match factory {
        Some(factory) => ensure_visit(&factory, None),
        None => Ok(()),
    }
}

/// `moqui.session={id}.{generation}.{mac}; HttpOnly; SameSite=Lax; Path=/`, or over `https` `__Host-moqui.session=...`
/// with `; Secure` ([`session_cookie_name`]); never a `Domain`. The generation names the keyring's `session` version
/// that signed it (plans/archive/Sealed-Secrets.md S2); with no keyring (no seal) the cookie is `{id}.{mac}` under the conf's
/// cookie key, as before the keyring.
pub fn format_session_cookie(session_id: &str, https: bool) -> Result<String, Error> {
    let (generation, mac) = sign_session(session_id)?;
    let value = match generation {
        Some(generation) => format!("{session_id}.{generation}.{mac}"),
        None => format!("{session_id}.{mac}"),
    };
    Ok(format!(
        "{}={value}{}",
        session_cookie_name(https),
        cookie_flags(https, None)
    ))
}

/// `moqui.visitor` cookie, over `https` `__Host-moqui.visitor` with `Secure`. `Max-Age` is one year.
pub fn format_visitor_cookie(visitor_id: &str, https: bool) -> String {
    format!(
        "{}={visitor_id}{}",
        visitor_cookie_name(https),
        cookie_flags(https, Some(VISITOR_MAX_AGE))
    )
}

/// Session id when the MAC matches under the version the cookie names (none: the key from before the keyring, while
/// the keyring's first `session` version verifies). Malformed values, a version that no longer verifies and a bad MAC
/// are `Ok(None)`.
pub fn verify_session_cookie(value: &str) -> Result<Option<String>, Error> {
    let Some((id, generation, tag_b64)) = split_session_cookie(value) else {
        return Ok(None);
    };
    let Ok(tag) = URL_SAFE_NO_PAD.decode(tag_b64) else {
        return Ok(None);
    };
    if mac_matches(id, generation, &tag)? {
        Ok(Some(id.to_string()))
    } else {
        Ok(None)
    }
}

/// The user of a session this node holds live: `None` when the node has no current copy (the
/// caller reads the `HttpSession` row), `Some(None)` when the session has no user or was rotated
/// away. An eventual flush has not written a new login yet, so the live copy comes first. A copy
/// another node changed is current only for the columns written here.
pub fn live_session_user_id(factory: &ExecutionContextFactory, session_id: &str) -> Option<Option<String>> {
    let absolute = absolute_millis(factory);
    let table = lock_sessions(factory);
    let live = table.sessions.get(session_id)?;
    if !table.is_live(session_id) {
        return Some(None);
    }
    if live.invalidated && !live.dirty_columns.contains(&Column::UserId) {
        return None;
    }
    // a socket or stream that stands on it ends with it
    if is_spent(&live.columns, &live.attributes, now_millis(), absolute) {
        return Some(None);
    }
    Some(live.columns.user_id.clone().filter(|user_id| !user_id.is_empty()))
}

/// Guarantee mode flushes the bound session. Eventual mode returns without writing, except a session whose row is not
/// written yet (new in this request, or a new id after sign-in) on a member of a pool behind an edge node ([`pooled`]),
/// or that of a sign-in where no visits are kept ([`flush_bound`]).
pub fn end_request() -> Result<(), Error> {
    flush_bound_if_guarantee()
}

/// Write the bound session now when it is new and this node is a member of a pool behind an edge node ([`pooled`]):
/// for a response whose head goes before the request ends (a streamed one), so its cookie never reaches the client
/// before its row. A failure is logged; the session stays dirty for the scheduled flush.
pub fn write_new_first() {
    let _ = flush_bound(pooled);
}

/// How long a [`pooled`] answer is kept before `edge/node@url` is read again.
const POOLED_READ_EVERY_MS: i64 = 10_000;

/// Whether this node may be one member of a pool behind an edge node or a front node (plans/archive/Edge-Node2.md §4.4, §4.7):
/// it dials one (`edge/node@url` or `edge/front-node@url`, read at most every [`POOLED_READ_EVERY_MS`]) and its cluster has
/// other live members (the heartbeat's list of peers, in memory). The edge node keeps a browser on the member its
/// session cookie hashes to, and moves it when that member goes or is drained: so a new session is written before its
/// response, as a new cookie can hash to another member than the one that made it ([`flush_bound`]), and a live copy
/// that sat idle is read again when it comes back ([`adopt_presented`]). A lone local node keeps both as before.
fn pooled(factory: &ExecutionContextFactory) -> bool {
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    static READ_AT: AtomicI64 = AtomicI64::new(i64::MIN);
    static DIALS: AtomicBool = AtomicBool::new(false);
    let now = now_millis();
    if now.saturating_sub(READ_AT.load(Ordering::Acquire)) > POOLED_READ_EVERY_MS {
        // pooled by an edge node, or by a front node (plans/archive/Edge-Node2.md §4.7)
        let dials = [crate::edge::NODE_URL, crate::edge::FRONT_URL]
            .iter()
            .any(|name| !crate::context::conf_env::setting(name).is_empty());
        DIALS.store(dials, Ordering::Release);
        READ_AT.store(now, Ordering::Release);
    }
    DIALS.load(Ordering::Acquire) && crate::cluster::has_live_peers(factory)
}

/// How long a live session sits unused on a [`pooled`] node before it is read again from its row when a request brings
/// it back: another member may have served it meanwhile.
const REREAD_IDLE_MS: i64 = 5_000;

/// Drop the clean snapshot for `id` and keep dirty fields. A missing id is left unset.
pub fn invalidate(id: &str) {
    let Some(factory) = bound_factory() else {
        return;
    };
    let mut table = lock_sessions(&factory);
    let Some(live) = table.sessions.get_mut(id) else {
        return;
    };
    live.snapshot = None;
    live.invalidated = true;
    live.revision = next_revision();
}

/// Write every dirty live session on this factory, in id order. The bound thread is synced first. Each session is
/// written on its own: one that fails is logged by its id and stays dirty for the next flush, and the rest are still
/// written.
///
/// # Errors
///
/// Returns an error, after the others are written, when the idle sweep or a session failed.
pub(crate) fn flush_dirty(factory: &ExecutionContextFactory) -> Result<(), Error> {
    flush_dirty_within(factory, None)
}

/// The most sessions one scheduler pass writes, and the longest it spends writing them ([`flush_dirty_bounded`]).
pub(crate) const FLUSH_PASS_SESSIONS: usize = 1000;
pub(crate) const FLUSH_PASS_TIME: Duration = Duration::from_secs(5);

/// How much of the dirty sessions one bounded flush writes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FlushBound {
    pub(crate) sessions: usize,
    pub(crate) time: Duration,
}

/// [`flush_dirty`] for the scheduler's pass: it writes at most `bound.sessions` sessions, or for at most `bound.time`,
/// starting after the last id the previous bounded flush reached and going round to the first ids, so a pass with many
/// dirty sessions does not hold the scheduler thread, and the sessions it leaves are written first by the next pass
/// (plans/archive/High-Level-Review.md HL-020). The host's flush at shutdown writes them all.
///
/// # Errors
///
/// As [`flush_dirty`].
pub(crate) fn flush_dirty_bounded(factory: &ExecutionContextFactory, bound: FlushBound) -> Result<(), Error> {
    flush_dirty_within(factory, Some(bound))
}

fn flush_dirty_within(factory: &ExecutionContextFactory, bound: Option<FlushBound>) -> Result<(), Error> {
    let started = std::time::Instant::now();
    sync_bound(factory);
    let mut failed = 0_usize;
    if let Err(err) = expire_idle(factory) {
        tracing::error!("could not expire idle sessions: {err}");
        failed += 1;
    }
    // In id order (the table is sorted), from just after the cursor round to it.
    let (ids, cursor) = {
        let table = lock_sessions(factory);
        let ids: Vec<String> = table
            .sessions
            .iter()
            .filter(|(_, live)| needs_flush(live))
            .map(|(id, _)| id.clone())
            .collect();
        (ids, table.flush_cursor.clone())
    };
    let split = cursor
        .as_deref()
        .filter(|_| bound.is_some())
        .map_or(0, |cursor| ids.partition_point(|id| id.as_str() <= cursor));
    let (before, after) = ids.split_at(split);
    let mut reached = None;
    for (written, id) in after.iter().chain(before).enumerate() {
        if bound.is_some_and(|bound| written >= bound.sessions || started.elapsed() >= bound.time) {
            break;
        }
        // Each is written on its own, and one that fails moves the cursor on too, so it does not hold back the rest.
        if let Err(err) = flush_id(factory, id) {
            tracing::error!("could not write session {id}: {err}");
            failed += 1;
        }
        reached = Some(id.clone());
    }
    if bound.is_some() {
        if let Some(reached) = reached {
            lock_sessions(factory).flush_cursor = Some(reached);
        }
    }
    if failed > 0 {
        return Err(Error::new(format!("{failed} session writes failed; each is logged")));
    }
    Ok(())
}

/// Move the bound session onto a new id after a successful password check.
///
/// When another request moved it first (a second click of the sign-in button, both requests bound to the one session),
/// this one starts a session of its own, with only what this request itself signed in and stored ([`stage_rotated`]): the
/// browser may have dropped the other's response, and its new id is never given to this request.
pub(crate) fn rotate_on_password_login() -> Result<(), Error> {
    let view = with_session(thread_view);
    let (Some(factory), Some(old_id)) = (view.factory.clone(), view.bound_id.clone()) else {
        return Ok(());
    };
    sync_bound(&factory);
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let new_id = random_hex(SESSION_ID_BYTES)?;
    let new_token = random_hex(SESSION_TOKEN_BYTES)?;
    // the id the browser sent, which a request still on its way may have: this session's own, one that was replaced
    // before, or none when the session was made for this request, whose id nobody has
    let sent = match standing() {
        Standing::Replaced(id) => Some(id),
        _ if session_made_for_request() => None,
        _ => Some(old_id.clone()),
    };
    let brought_user = view.user_id.is_some() && !signed_in_here(&view);
    let own = stage_rotated(&factory, &old_id, &new_id, &new_token, sent.as_deref(), view)?;
    {
        // A flush of the old id that is under way would write the row back after the delete.
        let _claim = FlushClaim::wait(&factory, &old_id);
        if let Err(err) = delete_session_row(&facade, &old_id) {
            lock_sessions(&factory).sessions.remove(&new_id);
            return Err(err);
        }
        retire_old(&factory, &old_id);
    }
    if own.is_none() && sent.as_ref() == Some(&old_id) {
        // another server may hold the old session live, and would go on serving the user it was of; and each is to know
        // a late request with its id, whose answer must not take the new cookie's place
        let ending = Ending {
            at: now_millis(),
            again: true,
            follows: false,
        };
        lock_sessions(&factory).note_renewed(&old_id, &new_id, ending);
        publish_session_end(&facade, &[&old_id], Some((&new_id, ending)));
    }
    invalidate(&old_id);
    invalidate(&new_id);
    if own.is_some() && brought_user {
        clear_login();
    }
    with_session(|session| {
        session.bound_id = Some(new_id.clone());
        session.csrf_token = Some(new_token);
        if let Some(attributes) = own {
            session.attributes = attributes;
            project_known(session);
        }
        if let Some(sent) = &sent {
            add_renewed_id(&mut session.attributes, sent);
        }
        session.dirty_columns.clear();
        session.dirty_json.clear();
    });
    let guarantee = lock_sessions(&factory).mode == FlushMode::Guarantee;
    if guarantee {
        flush_id(&factory, &new_id)?;
    }
    Ok(())
}

/// Move the bound session to a new id once its own user proved again who they are (a re-authentication, the login form,
/// an identity provider), so a copy of the old cookie gains nothing by it (SEC-WEB-05). The user, the attributes and the
/// session token stay, so the pages that are open go on. What the user proves is noted after it, so on the new id alone.
///
/// The answer that names the new id may be lost, and the sign-in must not end for that at once: the old id stays what it
/// was until the first request with the new one, which ends it on every server ([`end_id_before`]), and for
/// [`MOVING_MILLIS`] at the longest, whether or not anybody comes ([`MOVING`]). A request with the old id then is the
/// session's if its head came before ([`bind_request`]); its answer never carries a session cookie.
///
/// Nothing with no web session bound, for a session made for this request (a client that keeps no cookies), under a
/// scoped key's request, and when another request of the same browser moved the session meanwhile (two tabs, a double
/// click), before this one's bind or since: that one's new id is what the browser has.
///
/// # Errors
///
/// Returns an error when the system random source fails; the session is left as it was.
pub(crate) fn renew_id() -> Result<(), Error> {
    let (factory, old_id) = with_session(|session| (session.factory.clone(), session.bound_id.clone()));
    let (Some(factory), Some(old_id)) = (factory, old_id) else {
        return Ok(());
    };
    if session_made_for_request() || identity_held() || began_before() {
        return Ok(());
    }
    sync_bound(&factory);
    let new_id = random_hex(SESSION_ID_BYTES)?;
    let until = now_millis() + MOVING_MILLIS;
    {
        let mut table = lock_sessions(&factory);
        // moved meanwhile by another request of the browser
        let Some(old) = table.sessions.get_mut(&old_id).filter(|old| !old.retired) else {
            return Ok(());
        };
        // an id given earlier in this same request is new already
        if old.attributes.contains_key(MOVED_FROM) {
            return Ok(());
        }
        let mut born = old.clone();
        born.attributes
            .insert(MOVED_FROM.to_string(), Json::String(old_id.clone()));
        born.attributes.remove(MOVING);
        add_renewed_id(&mut born.attributes, &old_id);
        born.dirty_columns = all_columns();
        born.dirty_json = born.attributes.keys().cloned().collect();
        born.snapshot = None;
        born.had_row = false;
        born.invalidated = false;
        born.revision = next_revision();
        if old.attributes.remove(super::login::REAUTH_PASSWORD).is_some() {
            old.dirty_json.insert(super::login::REAUTH_PASSWORD.to_string());
        }
        set_moving(old, &new_id, until);
        table.put(new_id.clone(), born);
    }
    with_session(|session| {
        session.bound_id = Some(new_id.clone());
        session
            .attributes
            .insert(MOVED_FROM.to_string(), Json::String(old_id.clone()));
        session.attributes.remove(MOVING);
        add_renewed_id(&mut session.attributes, &old_id);
    });
    // written now: the next request, with either id, may come to another member of the cluster, or after a restart
    for id in [&new_id, &old_id] {
        if let Err(err) = flush_id(&factory, id) {
            tracing::warn!("a session with a new id could not be written yet; the scheduled flush will: {err}");
        }
    }
    if let Some(facade) = factory.entity() {
        publish_session_moving(&facade, &old_id, &new_id);
    }
    Ok(())
}

/// Note on a session that it ends at `until`, for the id `to` its user has now ([`MOVING`]).
fn set_moving(old: &mut LiveSession, to: &str, until: i64) {
    old.attributes
        .insert(MOVING.to_string(), serde_json::json!({ "to": to, "until": until }));
    old.dirty_json.insert(MOVING.to_string());
    old.revision = next_revision();
}

/// Whether the bound session got its id by a re-authentication after this request began ([`bind_request`]): whoever sent
/// it had the old id alone, which a copied cookie has too, so nothing of the recent sign-in is for it.
pub(crate) fn began_before() -> bool {
    matches!(standing(), Standing::Followed(_))
}

fn standing() -> Standing {
    REQUEST_SESSION.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|request| request.standing.clone())
            .unwrap_or_default()
    })
}

/// The id of the web session bound on this thread.
pub(crate) fn bound_session_id() -> Option<String> {
    with_session(|session| session.bound_id.clone())
}

/// Whether the answer to this web request, which came with the session `presented`, carries the bound session's cookie: it
/// has an id the browser was not sent. Never for a request that came with an id that was replaced ([`Renewed`]): the
/// browser has another cookie by then, and would lose its sign-in to this one. The exception is a request that signs in
/// itself, or begins to ([`SIGN_IN_STEPS`]), which a browser that never got that other cookie does.
pub fn sends_session(presented: Option<&str>) -> bool {
    let bound = with_session(|session| session.bound_id.clone());
    match standing() {
        Standing::Plain => presented != bound.as_deref(),
        Standing::Followed(id) => bound.as_deref() != Some(id.as_str()) && sign_in_under_way(),
        Standing::Replaced(_) => sign_in_under_way(),
    }
}

/// Whether the bound session goes with this web request: made in the place of an id that was replaced, with no sign-in in it
/// ([`sends_session`]).
pub fn session_ends_with_request() -> bool {
    matches!(standing(), Standing::Replaced(_)) && !sign_in_under_way()
}

/// Whether the bound session is another than the request's own, `presented`: its token was never sent to the client.
pub fn session_is_new(presented: Option<&str>) -> bool {
    let bound = with_session(|session| session.bound_id.clone());
    match standing() {
        Standing::Followed(id) => bound.as_deref() != Some(id.as_str()),
        _ => presented != bound.as_deref(),
    }
}

fn sign_in_under_way() -> bool {
    with_session(|session| {
        !by_program(&session.attributes) && SIGN_IN_STEPS.iter().any(|step| session.attributes.contains_key(*step))
    })
}

/// The first request with the id [`renew_id`] gave: the id before it ends, on every server, and so does another new id the
/// same old one got (a double click), since this is the one the browser kept. With `goes_on` what had the old id goes on in
/// the session ([`Renewed`]), and a request on its way with it is sent round; without, it is over.
fn end_id_before(factory: &ExecutionContextFactory, id: &str, goes_on: bool) {
    let before = {
        let mut table = lock_sessions(factory);
        let Some(live) = table.sessions.get_mut(id) else {
            return;
        };
        let Some(before) = live.attributes.remove(MOVED_FROM) else {
            return;
        };
        live.dirty_json.insert(MOVED_FROM.to_string());
        live.revision = next_revision();
        before.as_str().unwrap_or_default().to_string()
    };
    let mut ended = vec![before];
    let other = current_id(factory, &ended[0]);
    if other != ended[0] && other != id {
        ended.push(other);
    }
    let ending = Ending {
        at: now_millis(),
        again: goes_on,
        follows: goes_on,
    };
    end_replaced(factory, &ended, id, ending);
}

/// End the ids `ended` of the session that has the id `to` now, on every server, live and in their rows.
fn end_replaced(factory: &ExecutionContextFactory, ended: &[String], to: &str, ending: Ending) {
    for old in ended {
        lock_sessions(factory).note_renewed(old, to, ending);
        retire_old(factory, old);
    }
    let Some(facade) = factory.entity() else {
        return;
    };
    for old in ended {
        let _claim = FlushClaim::wait(factory, old);
        if let Err(err) = delete_session_row(&facade, old) {
            // ended on the servers that are up, by the message below; a member that starts later may find the row, which
            // says itself when it ends (MOVING)
            tracing::error!("the row of a session that has a new id was not deleted: {err}");
        }
    }
    publish_session_end(&facade, &ended.iter().collect::<Vec<_>>(), Some((to, ending)));
}

/// End the old ids whose time is up ([`MOVING`]), whether or not anybody came with the new ones.
fn end_moving(factory: &ExecutionContextFactory) {
    let now = now_millis();
    let due: Vec<(String, String, i64)> = lock_sessions(factory)
        .sessions
        .iter()
        .filter(|(_, live)| !live.retired)
        .filter_map(|(id, live)| moving(&live.attributes).map(|(to, until)| (id.clone(), to, until)))
        .filter(|(_, _, until)| *until <= now)
        .collect();
    for (id, to, until) in due {
        end_replaced(factory, &[id], &to, moving_ending(until));
    }
}

/// The ending of an old id whose time was up at `at`: nothing with it is sent round again, since a browser that did not
/// get the new one would go round with the old.
fn moving_ending(at: i64) -> Ending {
    Ending {
        at,
        again: false,
        follows: true,
    }
}

/// The id the session `id` has now, for an open socket or stream that stands on it: another one once a re-authentication
/// gave it a new id and the old one ended. The new cookie's holder is who opened the socket, or the user it was of. A new
/// upgrade with the old id is refused all the same, and nothing goes on past a sign-in or an id ended for good (signing
/// out everywhere).
pub fn current_id(factory: &ExecutionContextFactory, id: &str) -> String {
    let table = lock_sessions(factory);
    if table.is_live(id) {
        return id.to_string();
    }
    // ended by its time, before the sweep came to it
    if let Some((to, _)) = table
        .sessions
        .get(id)
        .filter(|live| !live.retired)
        .and_then(|live| moving(&live.attributes))
    {
        return to;
    }
    match table.renewed_to(id) {
        Some((to, true, _)) => to,
        _ => id.to_string(),
    }
}

/// The userId of the web session `id`, whether this server holds it live or only its row is there; none for a session that
/// ended.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub fn session_user_id(factory: &ExecutionContextFactory, id: &str) -> Result<Option<String>, Error> {
    // a login the eventual flush has not written yet is in the live session of this node
    if let Some(user_id) = live_session_user_id(factory, id) {
        return Ok(user_id);
    }
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let Some(row) = read_row(&facade, id)? else {
        return Ok(None);
    };
    if row_spent(&row, now_millis(), absolute_millis(factory))? {
        return Ok(None);
    }
    let base = base_from_row(&row)?;
    if moving(&base.attributes).is_some_and(|(_, until)| until <= now_millis()) {
        return Ok(None);
    }
    Ok(base.columns.user_id)
}

/// Replace the bound session after a logout: its id is retired and its row deleted with every attribute in it (the
/// one-time values a service left there, the screen state of the user who signed out), and the request goes on with a
/// new empty session of no user and no visit, which the response's cookie names (SEC-WEB-06). Only the visitor stays,
/// as the visitor cookie does. Nothing when no web session is bound.
///
/// # Errors
///
/// Returns an error when the new id cannot be made or the old row cannot be deleted; the session is left as it was.
pub(crate) fn renew_after_logout() -> Result<(), Error> {
    let (factory, old_id) = with_session(|session| (session.factory.clone(), session.bound_id.clone()));
    let (Some(factory), Some(old_id)) = (factory, old_id) else {
        return Ok(());
    };
    sync_bound(&factory);
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let new_id = random_hex(SESSION_ID_BYTES)?;
    let new_token = random_hex(SESSION_TOKEN_BYTES)?;
    // the browser has this id, unless the session was made for this request
    let sent = !session_made_for_request();
    let mut attributes = BTreeMap::new();
    let visitor_id = {
        let mut table = lock_sessions(&factory);
        let Some(old) = table.sessions.get(&old_id).filter(|old| !old.retired) else {
            return Err(Error::new("bound session is missing"));
        };
        let mut born = old.clone();
        born.columns = Columns {
            visitor_id: old.columns.visitor_id.clone(),
            session_token: Some(new_token.clone()),
            ..Columns::default()
        };
        born.username = None;
        born.anonymous = false;
        // nothing of the old session but the ids it had: a request that began in it and ends after the next sign-in must
        // not take that one's cookie
        born.attributes = BTreeMap::new();
        if let Some(ids) = old.attributes.get(RENEWED) {
            born.attributes.insert(RENEWED.to_string(), ids.clone());
        }
        if sent {
            add_renewed_id(&mut born.attributes, &old_id);
        }
        attributes.clone_from(&born.attributes);
        born.dirty_columns = all_columns();
        born.dirty_json = born.attributes.keys().cloned().collect();
        born.snapshot = None;
        born.had_row = false;
        born.invalidated = false;
        born.retired = false;
        born.client_ip = None;
        born.revision = next_revision();
        let visitor_id = born.columns.visitor_id.clone();
        table.put(new_id.clone(), born);
        visitor_id
    };
    {
        let _claim = FlushClaim::wait(&factory, &old_id);
        if let Err(err) = delete_session_row(&facade, &old_id) {
            lock_sessions(&factory).sessions.remove(&new_id);
            return Err(err);
        }
        retire_old(&factory, &old_id);
    }
    // another server may hold the old session live, and would go on serving its attributes
    let ending = Ending {
        at: now_millis(),
        again: false,
        follows: false,
    };
    if sent {
        lock_sessions(&factory).note_renewed(&old_id, &new_id, ending);
    }
    publish_session_end(&facade, &[&old_id], sent.then_some((&new_id, ending)));
    invalidate(&old_id);
    invalidate(&new_id);
    with_session(|session| {
        session.bound_id = Some(new_id.clone());
        session.csrf_token = Some(new_token);
        session.user_id = None;
        session.username = None;
        session.anonymous = false;
        session.visit_id = None;
        session.visitor_id = visitor_id;
        session.locale = None;
        session.time_zone = None;
        session.attributes = attributes;
        session.flash.clear();
        session.flash_errors.clear();
        session.saved.clear();
        session.errors.clear();
        session.screen_history.clear();
        session.authz = AuthzCache::default();
        session.login_key_kind = None;
        session.login_key_id = None;
        session.device_key = None;
        session.scoped_key = None;
        session.app_password = None;
        session.narrow_scope = None;
        session.dirty_columns.clear();
        session.dirty_json.clear();
    });
    // the new session holds nothing of an earlier request, as one the bind made for it
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.made = true;
        }
    });
    if lock_sessions(&factory).mode == FlushMode::Guarantee {
        flush_id(&factory, &new_id)?;
    }
    Ok(())
}

/// End another session of the signed-in user, by its visit: the `Visit` gets its `thruDate`, and each web session of
/// that visit (a live one on this node, and its `HttpSession` row) is ended as a rotated-away session is, so its cookie
/// starts over signed out. Only the user's own visit, and not the current one (a logout ends that). Returns how many
/// sessions were ended (none when the visit's session had already expired).
///
/// # Errors
///
/// Returns an error with nobody signed in, for the current visit, and for a visit that is not the user's (or not there).
pub fn end_user_visit(visit_id: &str) -> Result<usize, Error> {
    end_user_visit_using(visit_id, delete_session_row)
}

fn end_user_visit_using(
    visit_id: &str,
    delete: impl Fn(&EntityFacade, &str) -> Result<(), Error>,
) -> Result<usize, Error> {
    let visit_id = visit_id.trim();
    let Some(user_id) = current_user_id()?.filter(|id| !id.is_empty()) else {
        return Err(Error::new("A session is ended only by its signed in user"));
    };
    if visit_id.is_empty() {
        return Err(Error::new("No session (visit) to end"));
    }
    if session_key().as_deref() == Some(visit_id) {
        return Err(Error::new("This is the current session: sign out to end it"));
    }
    let factory = bound_factory()
        .or_else(|| ExecutionContext::with_current(|ec| Arc::clone(ec.factory())))
        .ok_or_else(|| Error::new("no execution context"))?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _authz = without_authz();
    let own = if is_session_key(visit_id) {
        !keys_of_user(&factory, &facade, &user_id, [visit_id])?.is_empty()
    } else {
        facade
            .find(VISIT)
            .map_err(Error::from)?
            .eq("visitId", Value::string(visit_id))
            .one()
            .map_err(Error::from)?
            .is_some_and(|row| row.get("userId").and_then(Value::as_str) == Some(user_id.as_str()))
    };
    if !own {
        return Err(Error::new(format!("Session {visit_id} is not one of yours")));
    }
    end_sessions_using(&factory, &facade, &user_id, Some(&[visit_id.to_string()]), delete)
}

/// End sessions of the user `user_id` (impl-admin F4, F42; `org.moqui.admin.IdentityServices.revoke#Sessions` and
/// `revoke#AccountAccess`): those of the visits `visit_ids` that are the user's, or with none every session and open
/// visit of the user. Each `Visit` gets its `thruDate` and each web session (a live one on this node and its
/// `HttpSession` row) is ended as [`end_user_visit`] ends one, with the session end published to the cluster. The
/// current request's own session and visit are kept (a logout ends them), under a new id when all the others of its user
/// ended ([`renew_id`]), and then the id it had ends at once. With none named and in a transaction, the sessions there are
/// once it has committed end too ([`end_sessions_once_committed`]). The caller checks who may do this; this function
/// decides nothing about authority. Returns how many web sessions were ended.
///
/// # Errors
///
/// Returns an error for an empty user id, with no execution context, or when the visits cannot be read.
pub fn end_user_sessions(user_id: &str, visit_ids: Option<&[String]>) -> Result<usize, Error> {
    let user_id = user_id.trim();
    if user_id.is_empty() {
        return Err(Error::new("No user whose sessions to end"));
    }
    let factory = bound_factory()
        .or_else(|| ExecutionContext::with_current(|ec| Arc::clone(ec.factory())))
        .ok_or_else(|| Error::new("no execution context"))?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _authz = without_authz();
    let ended = end_sessions_using(&factory, &facade, user_id, visit_ids, delete_session_row)?;
    // in a try or a preview this session goes on under its id, as the others do
    if visit_ids.is_some() || facade.sim_active() {
        return Ok(ended);
    }
    // the user ends every session but this one (a new password, "sign out everywhere"): a copy of this one's cookie is
    // another session too, so this one goes on under a new id, and what had the old one does not
    let renewed = if stored_user_id().as_deref() == Some(user_id) {
        renew_id().map(|()| {
            if let Some(id) = with_session(|session| session.bound_id.clone()) {
                end_id_before(&factory, &id, false);
                with_session(|session| session.attributes.remove(MOVED_FROM));
            }
        })
    } else {
        Ok(())
    };
    // once this session has the id it keeps, which the others leave alone
    publish_sessions_of(&factory, &facade, Some(user_id));
    end_sessions_once_committed(&factory, &facade, user_id);
    renewed.map(|()| ended)
}

/// End the sessions of `user_id` but this one again when the transaction in place commits: until then others read the
/// account as it was, its old password or its access, and may have signed in by that. Outside a transaction what the
/// caller wrote is there already, and nothing more is done.
fn end_sessions_once_committed(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, user_id: &str) {
    let tx = facade
        .transactions_for(super::login::USER_ACCOUNT)
        .ok()
        .filter(crate::transaction::TransactionManager::in_transaction);
    let Some(tx) = tx else {
        return;
    };
    let (factory, facade, user) = (Arc::clone(factory), facade.clone(), user_id.to_string());
    let registered = tx.on_commit(move || {
        let _authz = without_authz();
        if let Err(err) = end_sessions_using(&factory, &facade, &user, None, delete_session_row) {
            tracing::error!(user_id = %user, "the sessions begun before a commit were not ended: {err}");
        }
        publish_sessions_of(&factory, &facade, Some(&user));
    });
    if let Err(err) = registered {
        tracing::error!(%user_id, "the sessions begun before the commit will not be ended: {err}");
    }
}

/// Tell every other server to end the sessions of `user_id` (of everybody for None) that it holds, but this one: a server
/// writes a new session some time after its request, and until then only that server knows it.
fn publish_sessions_of(factory: &ExecutionContextFactory, facade: &EntityFacade, user_id: Option<&str>) {
    let bound = with_session(|session| session.bound_id.clone());
    let kept: BTreeSet<String> = bound
        .into_iter()
        .flat_map(|id| [current_id(factory, &id), id])
        .collect();
    let body = match user_id {
        Some(user_id) => serde_json::json!({ "ofUser": user_id, "except": kept }),
        None => serde_json::json!({ "ofEverybody": true, "except": kept }),
    };
    publish_session(facade, body);
}

/// The live sessions here that a message of another server names by their user or visit ([`publish_sessions_of`]).
fn live_sessions_of(factory: &ExecutionContextFactory, body: &Json) -> Vec<String> {
    let texts = |name: &str| -> BTreeSet<&str> {
        let list = body.get(name).and_then(Json::as_array);
        list.into_iter().flatten().filter_map(Json::as_str).collect()
    };
    let user_id = body.get("ofUser").and_then(Json::as_str);
    let everybody = body.get("ofEverybody").and_then(Json::as_bool).unwrap_or_default();
    let (visits, except) = (texts("ofVisits"), texts("except"));
    if user_id.is_none() && !everybody && visits.is_empty() {
        return Vec::new();
    }
    let named = |columns: &Columns| {
        let user = columns.user_id.as_deref();
        (user.is_some() && (everybody || user == user_id))
            || columns.visit_id.as_deref().is_some_and(|visit| visits.contains(visit))
    };
    lock_sessions(factory)
        .sessions
        .iter()
        .filter(|(id, live)| !live.retired && !except.contains(id.as_str()) && named(&live.columns))
        .map(|(id, _)| id.clone())
        .collect()
}

/// What [`end_every_session`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EndedSessions {
    /// The accounts whose sessions ended.
    pub accounts: usize,
    /// The sessions ended.
    pub sessions: usize,
    /// The accounts of which a session, or a connection signed in by a password, was not ended.
    pub accounts_not_ended: usize,
}

/// End every session of every account on every server, as [`end_user_sessions`] does for one (an emergency rotation,
/// plans/archive/Sealed-Secrets.md §3.11): each account that holds a session row or an open visit. One account whose sessions
/// cannot be ended is logged and the rest go on (failure tolerance). The caller's own current visit is kept. Every
/// account's `accessEndedDate` is set too, so the SSH connections signed in by a password end ([`super::standing`]).
///
/// # Errors
///
/// The session rows, the visits or the accounts cannot be read.
pub fn end_every_session(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
) -> Result<EndedSessions, Error> {
    let _authz = without_authz();
    let mut users = BTreeSet::new();
    for row in facade
        .find(HTTP_SESSION)
        .map_err(Error::from)?
        .condition(moqui_db::sql::Condition::is_not_null("userId"))
        .list()
        .map_err(Error::from)?
        .iter()
    {
        users.extend(row.get("userId").and_then(Value::as_str).map(str::to_string));
    }
    for visit in facade
        .find(VISIT)
        .map_err(Error::from)?
        .condition(moqui_db::sql::Condition::is_null("thruDate"))
        .condition(moqui_db::sql::Condition::is_not_null("userId"))
        .list()
        .map_err(Error::from)?
        .iter()
    {
        users.extend(visit.get("userId").and_then(Value::as_str).map(str::to_string));
    }
    // and those this node holds live, which an eventual flush may not have written yet
    users.extend(
        lock_sessions(factory)
            .sessions
            .values()
            .filter(|live| !live.retired)
            .filter_map(|live| live.columns.user_id.clone()),
    );
    let mut done = EndedSessions::default();
    let mut not_ended = BTreeSet::new();
    for user_id in users.into_iter().filter(|user_id| !user_id.trim().is_empty()) {
        match end_sessions_using(factory, facade, &user_id, None, delete_session_row) {
            Ok(count) => {
                done.accounts += 1;
                done.sessions += count;
            }
            Err(err) => {
                tracing::error!(user_id = %user_id, error = %err, "the sessions of an account were not ended");
                not_ended.insert(user_id);
            }
        }
    }
    publish_sessions_of(factory, facade, None);
    end_every_password_standing(facade, &mut not_ended)?;
    done.accounts_not_ended = not_ended.len();
    Ok(done)
}

/// Set every account's `accessEndedDate`. One that cannot be written is logged and added to `not_ended`, and the rest go
/// on.
///
/// # Errors
///
/// The accounts cannot be read.
fn end_every_password_standing(facade: &EntityFacade, not_ended: &mut BTreeSet<String>) -> Result<(), Error> {
    let accounts = facade
        .find(USER_ACCOUNT)
        .and_then(|find| find.select_field("userId").list())
        .map_err(Error::from)?;
    let now = super::login::now_value();
    for account in accounts.iter() {
        let Some(user_id) = account.get("userId").cloned() else {
            continue;
        };
        let ended = facade.find(USER_ACCOUNT).and_then(|find| {
            find.eq("userId", user_id.clone())
                .update_all([("accessEndedDate".to_string(), now.clone())])
        });
        if let Err(err) = ended {
            tracing::error!(?user_id, error = %err, "the end of an account's access was not kept");
            not_ended.insert(moqui_lib::object::to_plain_string(&user_id));
        }
    }
    Ok(())
}

/// Those of `keys` that a session of `user_id` has in a visit's place ([`SESSION_KEY`]): one live here, or a row.
fn keys_of_user<'a>(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    user_id: &str,
    keys: impl IntoIterator<Item = &'a str>,
) -> Result<BTreeSet<String>, Error> {
    let asked: BTreeSet<&str> = keys
        .into_iter()
        .map(str::trim)
        .filter(|key| is_session_key(key))
        .collect();
    if asked.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut own: BTreeSet<String> = lock_sessions(factory)
        .sessions
        .values()
        .filter(|live| !live.retired && live.columns.user_id.as_deref() == Some(user_id))
        .filter_map(|live| live.columns.visit_id.clone())
        .filter(|key| asked.contains(key.as_str()))
        .collect();
    let rows = facade
        .find(HTTP_SESSION)
        .map_err(Error::from)?
        .eq("userId", Value::string(user_id))
        .condition(moqui_db::sql::Condition::is_in(
            "visitId",
            asked.iter().copied().map(Value::string).collect(),
        ))
        .list()
        .map_err(Error::from)?;
    own.extend(
        rows.iter()
            .filter_map(|row| row.get("visitId").and_then(Value::as_str).map(str::to_string)),
    );
    Ok(own)
}

/// Revoke what a PASS frontend holds of the sessions of `user_id` that end, where they have a key in a visit's place: a
/// delegation issued in a visit is refused once the visit has its `thruDate` (`org/moqui/public/Account.js`), and here
/// there is none. Those issued in `ended`, or with none every one but the `kept` session's. A failure is logged.
fn end_delegations(facade: &EntityFacade, user_id: &str, ended: Option<&BTreeSet<String>>, kept: Option<&str>) {
    use moqui_db::sql::Condition;
    let keys: Option<Vec<Value>> = ended.map(|ended| {
        ended
            .iter()
            .filter(|key| is_session_key(key))
            .map(Value::string)
            .collect()
    });
    if keys.as_ref().is_some_and(Vec::is_empty) || !crate::entity::info::is_entity_defined(facade, DELEGATED_SESSION) {
        return;
    }
    let revoked = facade.find(DELEGATED_SESSION).and_then(|find| {
        let find = find
            .eq("userId", Value::string(user_id))
            .condition(Condition::is_null("revokedDate"));
        let find = match (keys, kept) {
            (Some(keys), _) => find.condition(Condition::is_in("visitId", keys)),
            (None, kept) => {
                let find = find.condition(Condition::like("visitId", Value::string(format!("{SESSION_KEY}%"))));
                match kept {
                    Some(kept) => find.condition(Condition::not_equals("visitId", Value::string(kept))),
                    None => find,
                }
            }
        };
        find.update_all([("revokedDate".to_string(), super::login::now_value())])
    });
    if let Err(err) = revoked {
        tracing::error!(user_id, error = %err, "the delegations of ended sessions were not revoked");
    }
}

fn end_sessions_using(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    user_id: &str,
    visit_ids: Option<&[String]>,
    delete: impl Fn(&EntityFacade, &str) -> Result<(), Error>,
) -> Result<usize, Error> {
    let current_visit = session_key();
    // the visits to end: the named ones of this user, or every open visit of the user
    let mut visits = facade
        .find(VISIT)
        .map_err(Error::from)?
        .eq("userId", Value::string(user_id));
    if let Some(ids) = visit_ids {
        let wanted: Vec<Value> = ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(Value::string)
            .collect();
        if wanted.is_empty() {
            return Ok(0);
        }
        visits = visits.condition(moqui_db::sql::Condition::is_in("visitId", wanted));
    } else {
        // every session of the user: their open visits, and below every session row that names the user, so an account
        // with years of ended visits does not read the sessions of each (a password change runs this, SEC-WEB-06)
        visits = visits.condition(moqui_db::sql::Condition::is_null("thruDate"));
    }
    let mut visit_set = BTreeSet::new();
    for visit in visits.list().map_err(Error::from)?.iter() {
        let mut visit = visit.clone();
        let Some(id) = visit.get("visitId").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        if current_visit.as_deref() == Some(id.as_str()) {
            continue;
        }
        if visit.get("thruDate").is_none_or(Value::is_null) {
            visit.set("thruDate", super::login::now_value());
            if let Err(error) = visit.update(facade) {
                tracing::error!(visit_id = %id, %error, "could not end visit; continuing");
            }
        }
        visit_set.insert(id);
    }
    if let Some(ids) = visit_ids {
        let mut keys = keys_of_user(factory, facade, user_id, ids.iter().map(String::as_str))?;
        keys.retain(|key| current_visit.as_deref() != Some(key.as_str()));
        visit_set.append(&mut keys);
    }
    let every = visit_ids.is_none();
    end_delegations(
        facade,
        user_id,
        (!every).then_some(&visit_set),
        current_visit.as_deref(),
    );
    // their browsers get no more pushes; a session that only timed out does not come here, and its browser keeps them
    crate::service::web_push::forget_sessions(
        facade,
        user_id,
        (!every).then_some(&visit_set),
        current_visit.as_deref(),
    );
    // the sessions: those this node holds live (an eventual flush may not have written them yet) and the rows
    let mut ids: BTreeSet<String> = lock_sessions(factory)
        .sessions
        .iter()
        .filter(|(_, live)| {
            !live.retired
                && (live
                    .columns
                    .visit_id
                    .as_deref()
                    .is_some_and(|visit| visit_set.contains(visit))
                    || (every && live.columns.user_id.as_deref() == Some(user_id)))
        })
        .map(|(id, _)| id.clone())
        .collect();
    let mut rows = Vec::new();
    for visit_id in &visit_set {
        rows.extend(
            facade
                .find(HTTP_SESSION)
                .map_err(Error::from)?
                .eq("visitId", Value::string(visit_id))
                .list()
                .map_err(Error::from)?
                .iter()
                .cloned(),
        );
    }
    if every {
        rows.extend(
            facade
                .find(HTTP_SESSION)
                .map_err(Error::from)?
                .eq("userId", Value::string(user_id))
                .list()
                .map_err(Error::from)?
                .iter()
                .cloned(),
        );
    }
    for row in &rows {
        // every session means the current visit's other ids too: one a re-authentication gave or left a moment ago
        let current =
            !every && current_visit.is_some() && row.get("visitId").and_then(Value::as_str) == current_visit.as_deref();
        if let (Some(id), false) = (row.get("sessionId").and_then(Value::as_str), current) {
            ids.insert(id.to_string());
        }
    }
    // the current session, by the id it has and, when another request of its browser moved it meanwhile, by its new one
    let bound = with_session(|session| session.bound_id.clone());
    let now_has = bound.as_deref().map(|id| current_id(factory, id));
    ids.retain(|id| Some(id) != bound.as_ref() && Some(id) != now_has.as_ref());
    if facade.sim_active() {
        // a try or a preview ends the visits in the sim's copy; the sessions, here and on the other servers, go on
        return Ok(ids.len());
    }
    let mut ended_ids = Vec::new();
    for id in &ids {
        // a flush of the session under way would write the row back after the delete
        let _claim = FlushClaim::wait(factory, id);
        if let Err(error) = delete(facade, id) {
            tracing::error!(session_id = %id, user_id = %user_id, %error, "could not end session; continuing");
            continue;
        }
        retire_old(factory, id);
        ended_ids.push(id);
    }
    // another server may hold one of them live, and would go on serving it (and write its row back); or one of these visits
    // whose row it has not written yet, which this one could not find
    if every {
        if !ended_ids.is_empty() {
            publish_session_end(facade, &ended_ids, None);
        }
    } else if !visit_set.is_empty() {
        let body = serde_json::json!({ "sessionIds": ended_ids, "ofVisits": visit_set });
        publish_session(facade, body);
    }
    Ok(ended_ids.len())
}

/// The browsers whose sessions a limit ended (`absolute-hours`, `max-per-user`) get no more pushes, as when their user ends
/// one ([`end_sessions_using`]); one that only sat idle does not come here. A visit that goes on in another session keeps
/// them: the two ids a re-authentication gives are sessions of one visit ([`renew_id`]).
fn end_pushes_of(factory: &ExecutionContextFactory, facade: &EntityFacade, ended: &[Columns]) {
    for columns in ended {
        let (Some(user_id), Some(visit_id)) = (&columns.user_id, &columns.visit_id) else {
            continue;
        };
        match visit_goes_on(factory, facade, visit_id) {
            Ok(true) => {}
            Ok(false) => {
                let visits = BTreeSet::from([visit_id.clone()]);
                crate::service::web_push::forget_sessions(facade, user_id, Some(&visits), None);
            }
            Err(err) => tracing::error!("the sessions of an ended session's visit were not read: {err}"),
        }
    }
}

/// Whether a session of the visit is there, on this server or in its row, but for an old id about to end ([`MOVING`]).
fn visit_goes_on(factory: &ExecutionContextFactory, facade: &EntityFacade, visit_id: &str) -> Result<bool, Error> {
    if lock_sessions(factory).sessions.values().any(|live| {
        !live.retired && live.columns.visit_id.as_deref() == Some(visit_id) && moving(&live.attributes).is_none()
    }) {
        return Ok(true);
    }
    let _authz = without_authz();
    let rows = facade
        .find(HTTP_SESSION)
        .map_err(Error::from)?
        .eq("visitId", Value::string(visit_id))
        .list()
        .map_err(Error::from)?;
    let moves = |row: &EntityValue| {
        row.get("attributes")
            .and_then(Value::as_str)
            .and_then(|text| parse_attributes(text).ok())
            .is_some_and(|attributes| moving(&attributes).is_some())
    };
    let goes_on = rows.iter().any(|row| !moves(row));
    Ok(goes_on)
}

/// Tell every server of the cluster (this one too) that the sessions `ids` ended, so none serves its live copy again. With
/// `moved_to` the session has that id now ([`Renewed`]).
fn publish_session_end(facade: &EntityFacade, ids: &[&String], moved_to: Option<(&str, Ending)>) {
    let body = match moved_to {
        Some((to, ending)) => {
            serde_json::json!({ "sessionIds": ids, "movedTo": to, "again": ending.again, "follows": ending.follows })
        }
        None => serde_json::json!({ "sessionIds": ids }),
    };
    publish_session(facade, body);
}

/// Tell every server that the session `id` ends soon, for the id `to` its user has now ([`MOVING`]): one that holds a copy
/// of it notes that there, so it ends in time whether or not the new id is used.
fn publish_session_moving(facade: &EntityFacade, id: &str, to: &str) {
    publish_session(facade, serde_json::json!({ "movingId": id, "movingTo": to }));
}

fn publish_session(facade: &EntityFacade, body: Json) {
    if facade.sim_active() {
        return;
    }
    let message = match crate::entity::uuid_v4() {
        Ok(message_id) => crate::notify::TopicMessage {
            origin_id: crate::notify::origin_id().to_string(),
            message_id,
            body,
        },
        Err(err) => {
            tracing::warn!("session end: not published to the cluster: {err}");
            return;
        }
    };
    if let Err(err) = crate::cluster::publish(facade, crate::notify::SESSION_END, &message) {
        tracing::warn!("session end: not published to the cluster: {}", err.message());
    }
}

/// Keeps the factory's `session-end` listener; dropped with the factory.
struct SessionEndListener {
    _subscription: crate::notify::Subscription,
}

/// Listen for sessions ended on any server ([`end_user_visit`]) and drop this factory's live copies of them. A message
/// this server published finds its sessions already retired, which changes nothing.
pub(crate) fn install_session_end(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    let listener: crate::notify::Listener = Arc::new(move |message| {
        let Some(factory) = weak.upgrade() else {
            return;
        };
        let text = |name: &str| message.body.get(name).and_then(Json::as_str);
        let flag = |name: &str| message.body.get(name).and_then(Json::as_bool).unwrap_or_default();
        if let (Some(id), Some(to)) = (text("movingId"), text("movingTo")) {
            let mut table = lock_sessions(&factory);
            if let Some(live) = table.sessions.get_mut(id).filter(|live| !live.retired) {
                if moving(&live.attributes).is_none_or(|(known, _)| known != to) {
                    set_moving(live, to, now_millis() + MOVING_MILLIS);
                }
            }
        }
        let ids = message.body.get("sessionIds").and_then(Json::as_array);
        let ending = Ending {
            at: now_millis(),
            again: flag("again"),
            follows: flag("follows"),
        };
        for id in ids.into_iter().flatten().filter_map(Json::as_str) {
            if let Some(to) = text("movedTo") {
                lock_sessions(&factory).note_renewed(id, to, ending);
            }
            if let Some(limit) = [BY_HOURS, BY_COUNT]
                .into_iter()
                .find(|limit| text("endedBy") == Some(*limit))
            {
                lock_sessions(&factory).note_limited(id, limit);
            }
            drop_live(&factory, id);
            crate::watch::session_ended(&factory, id, text("movedTo").filter(|_| ending.follows));
        }
        // the server that sent it ended its own
        if message.origin_id != crate::notify::origin_id() {
            for id in live_sessions_of(&factory, &message.body) {
                drop_live(&factory, &id);
                crate::watch::session_ended(&factory, &id, None);
                // its row may have been written after the other server looked for it
                let gone = factory.entity().map(|facade| delete_session_row(&facade, &id));
                if let Some(Err(err)) = gone {
                    tracing::error!(session_id = %id, error = %err, "the row of a session that ended was not deleted");
                }
            }
        }
    });
    match crate::notify::subscribe(crate::notify::SESSION_END, listener) {
        Ok(subscription) => {
            factory.extension(move |_| SessionEndListener {
                _subscription: subscription,
            });
        }
        Err(err) => tracing::error!("session end: the cluster topic was not subscribed: {}", err.message()),
    }
}

/// Forget the session bound to this thread, which was made for this request and is not to be sent: a cookieless
/// visitor's page marked `Cache-Control: public` (impl-shop F42), whose response must carry no cookie so a shared cache
/// can keep it. The session is never written, and the thread is left unbound, so the guard's drop stores nothing.
pub fn discard_bound_session() {
    let view = with_session(thread_view);
    let (Some(id), Some(factory)) = (view.bound_id, view.factory) else {
        return;
    };
    clear_bind();
    lock_sessions(&factory).sessions.remove(&id);
}

/// Stop serving the live copy of a session another server ended: it is retired as a rotated-away session is, so a
/// request with its cookie starts over and it is not flushed (which would write its deleted row back).
pub(crate) fn drop_live(factory: &ExecutionContextFactory, id: &str) {
    let _claim = FlushClaim::wait(factory, id);
    retire_old(factory, id);
}

/// Retire the live sessions whose `HttpSession` rows are gone: ended on another server, whose `session-end` this one
/// may have missed in a cluster delivery gap (plans/archive/High-Level-Review.md HL-018). Run when a peer's clear of every
/// entity cache says it may have lost messages ([`crate::cluster::recover_missed`]). Only a session that was written
/// or read is looked at (a new one has no row yet), with one `IN` query per [`RETIRE_CHUNK`] ids. Out: how many were
/// retired.
///
/// # Errors
///
/// When the rows cannot be read; the sessions of the chunks read before are retired.
pub(crate) fn retire_gone(factory: &ExecutionContextFactory) -> Result<usize, Error> {
    let Some(facade) = factory.entity() else {
        return Ok(0);
    };
    let ids: Vec<String> = lock_sessions(factory)
        .sessions
        .iter()
        .filter(|(_, live)| !live.retired && live.snapshot.is_some())
        .map(|(id, _)| id.clone())
        .collect();
    let mut retired = 0;
    for chunk in ids.chunks(RETIRE_CHUNK) {
        let condition = Condition::is_in("sessionId", chunk.iter().map(Value::string).collect());
        let statement = facade
            .with_entity(HTTP_SESSION, |entity, dialect, _| {
                sql_select(
                    entity,
                    dialect,
                    &[FieldRef::new("sessionId")],
                    Some(&condition),
                    &[],
                    LimitOffset::default(),
                )
            })
            .map_err(Error::from)?;
        let rows = with_session_sql(&facade, |conn| conn.query(&statement.sql, &statement.params))?;
        let present: BTreeSet<String> = rows.iter().filter_map(|row| opt_text(row, "sessionId")).collect();
        for id in chunk.iter().filter(|id| !present.contains(*id)) {
            drop_live(factory, id);
            crate::watch::session_ended(factory, id, None);
            retired += 1;
        }
    }
    Ok(retired)
}

/// Session ids [`retire_gone`] reads in one query.
const RETIRE_CHUNK: usize = 1000;

pub(crate) fn flush_after_logout() -> Result<(), Error> {
    flush_bound_if_guarantee()
}

/// The logged-in username. `Ok(None)` when nobody is logged in.
pub fn current_username() -> Result<Option<String>, Error> {
    Ok(with_session(|session| session.username.clone()))
}

pub fn current_user_id() -> Result<Option<String>, Error> {
    Ok(with_session(|session| session.user_id.clone()))
}

pub fn is_anonymous() -> Result<bool, Error> {
    Ok(with_session(|session| session.anonymous))
}

/// Store the client address on this session's visit. An empty address is left unchanged, and so is the address the
/// session last stored: only a request from a new address reads and writes the visit.
///
/// # Errors
///
/// Returns an error when the visit row cannot be read or updated.
pub fn remember_client_ip(address: &str) -> Result<(), Error> {
    let address = address.trim();
    if address.is_empty() {
        return Ok(());
    }
    let Some(visit_id) = visit_id()? else {
        return Ok(());
    };
    let Some(factory) = bound_factory() else {
        return Ok(());
    };
    let bound_id = with_session(|session| session.bound_id.clone());
    let known = |table: &SessionTable| {
        bound_id
            .as_ref()
            .and_then(|id| table.sessions.get(id))
            .is_some_and(|live| live.client_ip.as_deref() == Some(address))
    };
    if known(&lock_sessions(&factory)) {
        return Ok(());
    }
    let Some(facade) = factory.entity() else {
        return Ok(());
    };
    let _authz = without_authz();
    let Some(mut visit) = facade
        .find(VISIT)
        .map_err(Error::from)?
        .eq("visitId", Value::string(&visit_id))
        .one()
        .map_err(Error::from)?
    else {
        return Ok(());
    };
    if visit.get("clientIpAddress").and_then(Value::as_str) != Some(address) {
        visit.set("clientIpAddress", Value::string(address));
        visit.update(&facade).map_err(Error::from)?;
    }
    if let Some(id) = bound_id {
        if let Some(live) = lock_sessions(&factory).sessions.get_mut(&id) {
            live.client_ip = Some(address.to_string());
        }
    }
    Ok(())
}

/// Every session attribute as text. Maps and lists are JSON.
pub fn session_attributes() -> BTreeMap<String, String> {
    with_session(|session| {
        session
            .attributes
            .iter()
            .filter_map(|(key, value)| attribute_text(Some(value)).map(|text| (key.clone(), text)))
            .collect()
    })
}

/// Every session attribute as stored, maps and lists as they are.
pub fn session_attribute_values() -> BTreeMap<String, Json> {
    with_session(|session| session.attributes.clone())
}

/// Replace one session attribute with a JSON value, a map or list kept as one. `None` removes it.
pub fn set_session_attribute_json(name: &str, value: Option<Json>) {
    if is_of_the_sign_in(name) {
        return;
    }
    match value {
        Some(value) => with_session(|session| put_json(session, name, value)),
        None => set_session_attribute(name, None),
    }
}

/// The session attribute that marks a presenter's web session (plans/archive/Assist-Presenter.md §2.3): `content:<id>`
/// for the content tab, whose every request runs in the read fence, `call:<id>` for the call tab, and
/// `picture:<thru>:<id>` for the browser that takes a picture of a page as its user ([`picture_mark`]). Only
/// [`set_presenter_mark`] sets it: the attribute setters app code reaches leave it alone.
pub const PRESENTER_MARK: &str = "moqui.presenter";

/// The session attribute that says whose sign-in a web session goes on from while it is another user's: who used Login as,
/// or whoever else a service made this user of with no credential of theirs. [`note_signed_in_by`] alone sets it.
const SIGNED_IN_BY: &str = "moquiSignedInBy";

/// Whether the session attribute `name` is one that only the sign-in sets, which is logged where app code tries to.
fn is_of_the_sign_in(name: &str) -> bool {
    let is = [PRESENTER_MARK, SIGNED_IN_BY].contains(&name);
    if is {
        tracing::warn!("{name} is set only by a sign-in");
    }
    is
}

/// How long the web session of a picture may be used, from when its key was made: a turn to wait for and the page
/// in several looks take over a minute at the most (`moqui-host`'s `browser_worker/picture.rs`), and one whose browser or
/// server crashed leaves a session that ends by itself.
const PICTURE_MILLIS: i64 = 90_000;

/// The mark of the web session that takes the picture `id` of a page as its user (docs/ai/Assist.md, "Screenshots"): its
/// requests run in the read fence, with what the user turned off for agents withheld, and are refused past the time in it.
#[must_use]
pub fn picture_mark(id: &str) -> String {
    format!("picture:{}:{id}", now_millis() + PICTURE_MILLIS)
}

/// Whether `mark` is a [`picture_mark`].
pub(crate) fn is_picture(mark: &str) -> bool {
    mark.starts_with("picture:")
}

/// Whether `mark` is of a [`picture_mark`] past its time.
pub(crate) fn picture_over(mark: &str) -> bool {
    mark.strip_prefix("picture:").is_some_and(|rest| {
        let thru = rest.split(':').next().and_then(|thru| thru.parse::<i64>().ok());
        thru.is_none_or(|thru| thru <= now_millis())
    })
}

/// Whether a session with `mark` only reads: a presenter's content tab, and a picture of a page. Its screen requests run
/// in the read fence, and what checks the session cookie outside them refuses it.
#[must_use]
pub fn mark_only_reads(mark: &str) -> bool {
    mark.starts_with("content:") || is_picture(mark)
}

/// End the web sessions of `user_id` that have `mark`, as [`end_user_sessions`] ends them, and the sign-in key made for
/// it when it was not taken; how many sessions were ended.
///
/// # Errors
///
/// As [`end_user_sessions`], and when the sessions cannot be read.
pub fn end_marked_sessions(user_id: &str, mark: &str) -> Result<usize, Error> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| Error::new("no execution context"))?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let marked = |attributes: &BTreeMap<String, Json>| {
        attribute_text(attributes.get(PRESENTER_MARK)).is_some_and(|found| found == mark)
    };
    let mut visits: BTreeSet<String> = lock_sessions(&factory)
        .sessions
        .values()
        .filter(|live| marked(&live.attributes))
        .filter_map(|live| live.columns.visit_id.clone())
        .collect();
    let rows = {
        let _authz = without_authz();
        facade
            .find("moqui.security.UserLoginKey")
            .map_err(Error::from)?
            .eq("userId", Value::string(user_id))
            .eq("scope", Value::string(super::PRESENTER_KEY_SCOPE))
            .eq("description", Value::string(mark))
            .delete_all()
            .map_err(Error::from)?;
        facade
            .find(HTTP_SESSION)
            .map_err(Error::from)?
            .eq("userId", Value::string(user_id))
            .list()
            .map_err(Error::from)?
    };
    let text = |row: &EntityValue, field: &str| row.get(field).and_then(Value::as_str).map(str::to_string);
    visits.extend(
        rows.iter()
            .filter(|row| {
                text(row, "attributes").is_some_and(|text| parse_attributes(&text).is_ok_and(|found| marked(&found)))
            })
            .filter_map(|row| text(row, "visitId")),
    );
    if visits.is_empty() {
        return Ok(0);
    }
    end_user_sessions(user_id, Some(&visits.into_iter().collect::<Vec<_>>()))
}

/// Mark the bound web session as a presenter's ([`PRESENTER_MARK`]).
pub fn set_presenter_mark(mark: &str) {
    with_session(|session| put_json(session, PRESENTER_MARK, Json::String(mark.to_string())));
}

/// The bound web session's presenter mark, if it is a presenter's.
#[must_use]
pub fn presenter_mark() -> Option<String> {
    session_attribute(PRESENTER_MARK).filter(|mark| !mark.is_empty())
}

/// The presenter mark of the web session `session_id`, live on this node or else in its row: the sockets and streams
/// that check a session cookie outside the screen requests refuse a presenter's content tab, which only reads
/// (plans/archive/Assist-Presenter.md §2.3; a screen request of it runs in the read fence instead).
#[must_use]
pub fn presenter_mark_of(factory: &ExecutionContextFactory, session_id: &str) -> Option<String> {
    read_attributes(factory, session_id, presenter_mark_in)?
}

fn presenter_mark_in(attributes: &BTreeMap<String, Json>) -> Option<String> {
    attribute_text(attributes.get(PRESENTER_MARK)).filter(|mark| !mark.is_empty())
}

/// Whether the session with these attributes is its user's own, who signed in to it.
fn is_own_in(attributes: &BTreeMap<String, Json>) -> bool {
    presenter_mark_in(attributes).is_none() && !attributes.contains_key(SIGNED_IN_BY)
}

/// Whether the web session `session_id`, live on this node or else in its row, is its user's own: no presenter's, and of
/// nobody who signed in as them. False for one that is not there or has ended. What shows people to each other by an open
/// socket asks.
#[must_use]
pub fn session_is_own(factory: &ExecutionContextFactory, session_id: &str) -> bool {
    // one that ended is kept for a while, with its attributes
    live_session_user_id(factory, session_id) != Some(None)
        && read_attributes(factory, session_id, is_own_in).unwrap_or(false)
}

/// [`session_is_own`] of this context's session; true where there is no web session.
pub(crate) fn is_own() -> bool {
    with_session(|session| is_own_in(&session.attributes))
}

/// What `read` makes of the attributes of the web session `session_id`, or none for one that is not there.
fn read_attributes<T>(
    factory: &ExecutionContextFactory,
    session_id: &str,
    read: impl Fn(&BTreeMap<String, Json>) -> T,
) -> Option<T> {
    {
        let table = lock_sessions(factory);
        if let Some(live) = table.sessions.get(session_id) {
            return Some(read(&live.attributes));
        }
    }
    let facade = factory.entity()?;
    let _authz = without_authz();
    let rows = facade
        .find(HTTP_SESSION)
        .ok()?
        .eq("sessionId", Value::string(session_id))
        .list()
        .ok()?;
    let text = rows.iter().next()?.get("attributes").and_then(Value::as_str)?;
    Some(read(&parse_attributes(text).ok()?))
}

/// One session attribute as text. Maps and lists are returned as JSON.
pub fn session_attribute(name: &str) -> Option<String> {
    with_session(|session| attribute_text(session.attributes.get(name)))
}

/// Replace one session attribute. `None` removes it.
pub fn set_session_attribute(name: &str, value: Option<&str>) {
    if is_of_the_sign_in(name) {
        return;
    }
    with_session(|session| match value {
        Some(text) => put_json(session, name, Json::String(text.to_string())),
        None => {
            session.attributes.remove(name);
            if session.bound_id.is_some() {
                session.dirty_json.insert(name.to_string());
            }
        }
    });
}

/// Change one session attribute from its latest text: `update` gets the current text and returns
/// the new one, `None` to remove it.
///
/// For a bound web session the change is made on the live session, under the table lock, so
/// requests of the same session running at once each build on the other's change. This thread's
/// copy takes the result but is not marked changed, so its write-back at the end of the request
/// does not put an older value back.
pub fn update_session_attribute(name: &str, update: impl FnOnce(Option<String>) -> Option<String>) {
    if is_of_the_sign_in(name) {
        return;
    }
    let (bound, own) = with_session(|session| {
        let bound = session.bound_id.clone().zip(session.factory.clone());
        // A value this thread set and has not written back is the latest one.
        let own = session
            .dirty_json
            .contains(name)
            .then(|| attribute_text(session.attributes.get(name)));
        (bound, own)
    });
    let mut update = Some(update);
    let updated = bound.and_then(|(id, factory)| {
        let mut table = lock_sessions(&factory);
        let live = table.sessions.get_mut(&id).filter(|live| !live.retired)?;
        let current = own.unwrap_or_else(|| attribute_text(live.attributes.get(name)));
        let updated = update.take()?(current);
        match &updated {
            Some(text) => {
                live.attributes.insert(name.to_string(), Json::String(text.clone()));
            }
            None => {
                live.attributes.remove(name);
            }
        }
        live.dirty_json.insert(name.to_string());
        live.revision = next_revision();
        Some(updated)
    });
    match (updated, update) {
        (Some(updated), _) => with_session(|session| {
            match updated {
                Some(text) => {
                    session.attributes.insert(name.to_string(), Json::String(text));
                }
                None => {
                    session.attributes.remove(name);
                }
            }
            session.dirty_json.remove(name);
        }),
        // No live session to change: this thread's copy, written back when the request ends.
        (None, Some(update)) => set_session_attribute(name, update(session_attribute(name)).as_deref()),
        (None, None) => {}
    }
}

/// True when the attribute is a boolean true or the text `true` or `Y`.
pub fn session_attribute_flag(name: &str) -> bool {
    with_session(|session| match session.attributes.get(name) {
        Some(Json::Bool(flag)) => *flag,
        Some(Json::String(text)) => matches!(text.as_str(), "true" | "Y" | "y"),
        _ => false,
    })
}

fn attribute_text(value: Option<&Json>) -> Option<String> {
    match value {
        Some(Json::String(text)) => Some(text.clone()),
        Some(Json::Bool(true)) => Some("true".to_string()),
        Some(Json::Bool(false)) => Some("false".to_string()),
        Some(Json::Number(number)) => Some(number.to_string()),
        Some(Json::Null) | None => None,
        Some(other) => serde_json::to_string(other).ok(),
    }
}

/// The CSRF token when one is already stored. Does not create one.
pub fn peek_csrf_token() -> Option<String> {
    with_session(|session| session.csrf_token.clone())
}

/// CSRF token for this thread. A bound session uses `sessionToken`.
pub fn csrf_token() -> Result<String, Error> {
    let existing = with_session(|session| session.csrf_token.clone());
    if let Some(token) = existing {
        return Ok(token);
    }
    let token = random_hex(SESSION_TOKEN_BYTES)?;
    with_session(|session| {
        if session.csrf_token.is_none() {
            session.csrf_token = Some(token.clone());
            mark_column(session, Column::SessionToken);
        }
    });
    Ok(with_session(|session| session.csrf_token.clone().unwrap_or(token)))
}

/// The `moqui.server.Visit` of this session; `None` too where the server keeps none ([`session_key`]).
pub fn visit_id() -> Result<Option<String>, Error> {
    Ok(session_key().filter(|key| !is_session_key(key)))
}

/// What names this session where sessions are listed and ended, and in what is kept for it alone (a push subscription, a
/// delegation): its visit's id, or a key of its own ([`SESSION_KEY`]) where the server keeps no visits. `None` before a
/// session that goes on has either.
pub fn session_key() -> Option<String> {
    with_session(|session| session.visit_id.clone())
}

/// With this a session's `visitId` is a key made for the session alone, not a [`VISIT`]: with
/// `server-stats@visit-enabled` false no Visit is stored, and a session must still be told from another, listed and ended.
/// It says nothing of the client, and goes with the session.
pub(crate) const SESSION_KEY: &str = "session:";

pub(super) fn is_session_key(key: &str) -> bool {
    key.starts_with(SESSION_KEY)
}

fn new_session_key() -> Result<String, Error> {
    let id = crate::entity::uuid_v4()?;
    Ok(format!("{SESSION_KEY}{}", id.replace('-', "")))
}

pub fn visitor_id() -> Result<Option<String>, Error> {
    Ok(with_session(|session| session.visitor_id.clone()))
}

/// User id and visitor id of the entered context, for telemetry logs. `None` when no context is entered.
/// `None` too while the session is in use, by the work that logs or panics: a line is never the reason a borrow fails.
pub fn try_current_log_actor() -> Option<(Option<String>, Option<String>)> {
    ExecutionContext::try_current_session(|session| (session.user_id.clone(), session.visitor_id.clone()))
}

/// Run `work` with the session in use, for a test of [`try_current_log_actor`].
#[doc(hidden)]
pub fn with_session_in_use<R>(work: impl FnOnce() -> R) -> R {
    with_session(|_| work())
}

/// Who an HTTP log line is for. All three are absent when no context is entered or no session is bound. The username is
/// absent when nobody is logged in.
#[derive(Clone, Debug, Default)]
pub struct HttpLogIdentity {
    pub session_id: Option<String>,
    pub visitor_id: Option<String>,
    pub username: Option<String>,
}

/// The session id, visitor id, and username of the bound session, for HTTP telemetry.
pub fn http_log_identity() -> HttpLogIdentity {
    ExecutionContext::with_current(|ec| {
        let session = ec.session();
        if session.bound_id.is_none() {
            return HttpLogIdentity::default();
        }
        HttpLogIdentity {
            session_id: session.bound_id.clone(),
            visitor_id: session.visitor_id.clone(),
            username: session.username.clone(),
        }
    })
    .unwrap_or_default()
}

/// The user and visitor [`try_current_log_actor`] reads. The username stored with the user id is the same text.
#[doc(hidden)]
pub fn set_current_log_actor(user_id: &str, visitor_id: &str) {
    set_user(user_id, user_id);
    set_visit("log-visit", visitor_id);
}

pub fn locale() -> Result<Option<String>, Error> {
    Ok(with_session(|session| session.locale.clone()))
}

pub fn time_zone() -> Result<Option<String>, Error> {
    Ok(with_session(|session| session.time_zone.clone()))
}

pub fn flash_messages() -> Result<Vec<String>, Error> {
    Ok(with_session(|session| session.flash.clone()))
}

pub fn saved_parameters() -> Result<BTreeMap<String, String>, Error> {
    Ok(with_session(|session| session.saved.clone()))
}

pub fn error_parameters() -> Result<BTreeMap<String, String>, Error> {
    Ok(with_session(|session| session.errors.clone()))
}

pub fn screen_history() -> Result<Vec<String>, Error> {
    Ok(with_session(|session| session.screen_history.clone()))
}

pub fn set_locale(locale: Option<&str>) {
    with_session(|session| {
        session.locale = locale.map(str::to_string);
        mark_column(session, Column::Locale);
    });
}

pub fn set_time_zone(time_zone: Option<&str>) {
    with_session(|session| {
        session.time_zone = time_zone.map(str::to_string);
        mark_column(session, Column::TimeZone);
    });
}

#[cfg(test)]
pub fn add_flash_message(message: &str) {
    add_flash(&[(message.to_string(), "info".to_string())], &[], &[]);
}

/// What the next page shows: `messages`, each with its type as Java's `MessageInfo`, `errors`, kept apart from them, and
/// the validation errors, each beside its field. As many as the session has room for ([`kept::Messages`]).
pub fn add_flash(messages: &[(String, String)], errors: &[String], validation: &[BTreeMap<String, String>]) {
    with_session(|session| {
        let mut fields = match session.attributes.get(MESSAGE_VALIDATION) {
            Some(Json::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let of_fields = fields
            .iter()
            .filter_map(Json::as_object)
            .flat_map(serde_json::Map::values);
        let mut room = kept::Messages::beside(
            session
                .flash
                .iter()
                .chain(&session.flash_errors)
                .map(String::as_str)
                .chain(of_fields.filter_map(Json::as_str)),
        );
        // the errors first: they say why nothing was done
        for error in errors {
            session.flash_errors.extend(room.take(error));
        }
        for error in validation {
            let kept: Option<BTreeMap<String, String>> = error
                .iter()
                .map(|(name, text)| Some((name.clone(), room.take(text)?)))
                .collect();
            fields.extend(kept.as_ref().map(json_string_map));
        }
        let mut types = attributes_string_list(&session.attributes, MESSAGE_TYPES);
        types.resize(session.flash.len(), "info".to_string());
        for (message, kind) in messages {
            if let Some(message) = room.take(message) {
                session.flash.push(message);
                types.push(if kind.is_empty() { "info" } else { kind }.to_string());
            }
        }
        drop(room);
        if !messages.is_empty() {
            let encoded = json_string_list(&session.flash);
            put_json(session, MESSAGE_PUBLIC, encoded);
            put_json(session, MESSAGE_TYPES, json_string_list(&types));
        }
        if !errors.is_empty() {
            let encoded = json_string_list(&session.flash_errors);
            put_json(session, MESSAGE_ERROR, encoded);
        }
        if !validation.is_empty() {
            put_json(session, MESSAGE_VALIDATION, Json::Array(fields));
        }
    });
}

/// What the last response saved for this page: messages, errors and the parameters of a failed submit.
/// The session forgets them, so a page shows them once.
#[derive(Clone, Debug, Default)]
pub struct SavedForPage {
    pub messages: Vec<String>,
    /// The type of each of `messages`.
    pub message_types: Vec<String>,
    pub errors: Vec<String>,
    pub validation_errors: Vec<BTreeMap<String, String>>,
    pub error_parameters: BTreeMap<String, String>,
}

impl SavedForPage {
    pub(crate) fn is_empty(&self) -> bool {
        self.messages.is_empty()
            && self.errors.is_empty()
            && self.validation_errors.is_empty()
            && self.error_parameters.is_empty()
    }
}

pub fn take_saved_for_page() -> SavedForPage {
    with_session(|session| {
        let messages = std::mem::take(&mut session.flash);
        let mut message_types = attributes_string_list(&session.attributes, MESSAGE_TYPES);
        message_types.resize(messages.len(), "info".to_string());
        let validation_errors = match session.attributes.get(MESSAGE_VALIDATION) {
            Some(Json::Array(items)) => items
                .iter()
                .filter_map(|item| match item {
                    Json::Object(map) => Some(
                        map.iter()
                            .filter_map(|(key, value)| match value {
                                Json::String(text) => Some((key.clone(), text.clone())),
                                _ => None,
                            })
                            .collect(),
                    ),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let taken = SavedForPage {
            messages,
            message_types,
            errors: std::mem::take(&mut session.flash_errors),
            validation_errors,
            error_parameters: std::mem::take(&mut session.errors),
        };
        for key in [
            MESSAGE_PUBLIC,
            MESSAGE_ERROR,
            MESSAGE_TYPES,
            MESSAGE_VALIDATION,
            ERROR_PARAMETERS,
        ] {
            if session.attributes.remove(key).is_some() && session.bound_id.is_some() {
                session.dirty_json.insert(key.to_string());
            }
        }
        taken
    })
}

#[cfg(test)]
pub fn save_parameter(name: &str, value: &str) {
    save_parameters([(name.to_string(), Value::string(value))]);
}

/// Parameters a response saves for the next request, those a session keeps ([`kept::parameters`]).
pub fn save_parameters(parameters: impl IntoIterator<Item = (String, Value)>) {
    with_session(|session| {
        let room = kept::Room::of(session.user_id.is_some());
        let kept = kept::parameters(&session.saved, parameters, room, "the parameters of a response");
        if kept.is_empty() {
            return;
        }
        session.saved.extend(kept);
        let encoded = json_string_map(&session.saved);
        put_json(session, SAVED, encoded);
    });
}

#[cfg(test)]
pub fn set_error_parameter(name: &str, value: &str) {
    set_error_parameters([(name.to_string(), Value::string(value))]);
}

/// The parameters of a failed submit, for the form to show again, those a session keeps ([`kept::parameters`]).
pub fn set_error_parameters(parameters: impl IntoIterator<Item = (String, Value)>) {
    with_session(|session| {
        let room = kept::Room::of(session.user_id.is_some());
        let kept = kept::parameters(&session.errors, parameters, room, "the inputs of a failed form");
        if kept.is_empty() {
            return;
        }
        session.errors.extend(kept);
        let encoded = json_string_map(&session.errors);
        put_json(session, ERROR_PARAMETERS, encoded);
    });
}

pub fn push_screen_history(screen: &str) {
    // one too long for a URL to come back to is kept without its query, or not at all
    let screen = if screen.len() > kept::PAGE {
        screen.split('?').next().unwrap_or("")
    } else {
        screen
    };
    if screen.len() > kept::PAGE {
        return;
    }
    with_session(|session| {
        // Newest first, without repeats, and no more than 40.
        session.screen_history.retain(|existing| existing != screen);
        session.screen_history.insert(0, screen.to_string());
        session.screen_history.truncate(40);
        let encoded = json_string_list(&session.screen_history);
        put_json(session, SCREEN_HISTORY, encoded);
    });
}

/// The parameters a response saved for the next request, which the session forgets: Java's `WebFacadeImpl` takes
/// `moqui.saved.parameters` when a request starts and puts them under the request's own parameters.
pub fn take_saved_parameters() -> BTreeMap<String, String> {
    with_session(|session| {
        let taken = std::mem::take(&mut session.saved);
        if session.attributes.remove(SAVED).is_some() && session.bound_id.is_some() {
            session.dirty_json.insert(SAVED.to_string());
        }
        taken
    })
}

/// The failed-submit inputs the last response saved, which the session forgets: Java's `WebFacadeImpl` takes
/// `moqui.error.parameters` when the next request starts, whether or not that request renders the failed form. Messages
/// stay until a page asks for them ([`take_saved_for_page`]).
pub fn take_error_parameters() -> BTreeMap<String, String> {
    with_session(|session| {
        let taken = std::mem::take(&mut session.errors);
        if session.attributes.remove(ERROR_PARAMETERS).is_some() && session.bound_id.is_some() {
            session.dirty_json.insert(ERROR_PARAMETERS.to_string());
        }
        taken
    })
}

/// `WebFacade.saveScreenLastInfo`: the path and parameters a `screen-last` response goes back to, such as the page a user
/// asked for before signing in. They go back in a URL, so parameters past the length of one are left out, and a path past
/// it is not kept.
pub fn save_screen_last(path: &str, parameters: impl IntoIterator<Item = (String, Value)>) {
    if !kept::page_fits(path, &BTreeMap::new()) {
        tracing::info!("Not kept as the page to come back to, too long: {}", cut(path, 200));
        return;
    }
    let room = kept::Room::of(false);
    let mut kept = kept::parameters(&BTreeMap::new(), parameters, room, "the page to come back to");
    if !kept::page_fits(path, &kept) {
        tracing::info!(
            "The page to come back to is kept without its parameters, too long: {}",
            cut(path, 200)
        );
        kept.clear();
    }
    with_session(|session| {
        put_json(session, LAST_PATH, Json::String(path.to_string()));
        put_json(session, LAST_PARAMETERS, json_string_map(&kept));
    });
}

/// `getRemoveScreenLastPath`: the saved path, which the session forgets.
pub fn take_screen_last_path() -> Option<String> {
    with_session(|session| {
        let path = attribute_text(session.attributes.get(LAST_PATH));
        if session.attributes.remove(LAST_PATH).is_some() && session.bound_id.is_some() {
            session.dirty_json.insert(LAST_PATH.to_string());
        }
        path.filter(|text| !text.is_empty())
    })
}

/// `removeScreenLastParameters`: drop the saved parameters, first making them the saved parameters a `screen-last`
/// response carries when `to_saved`.
pub fn remove_screen_last_parameters(to_saved: bool) {
    with_session(|session| {
        if to_saved {
            session.saved = attributes_string_map(&session.attributes, LAST_PARAMETERS);
            let encoded = json_string_map(&session.saved);
            put_json(session, SAVED, encoded);
        }
        if session.attributes.remove(LAST_PARAMETERS).is_some() && session.bound_id.is_some() {
            session.dirty_json.insert(LAST_PARAMETERS.to_string());
        }
    });
}

/// A new login starts a new session view: the cached authorization data is dropped, and the CSRF token when the user is
/// another (one who signs in again keeps the token of the pages that are open, [`renew_id`]).
///
/// What narrows a user stays with them (user/withhold.rs), so a service that works as another user, or as none, and then
/// signs its caller in again does not widen the credential or the agent run it works for. A login again as the session's
/// user keeps it, and so does a login as a user who was signed in here before, or for whom the scope
/// ([`super::system`]) or the async work this context runs was made, whoever was signed in between. Any other login is
/// whole, and so is one with a credential, which first drops what is kept of others ([`forget_narrowed_callers`]).
pub fn set_user(user_id: &str, username: &str) {
    with_session(|session| {
        let narrowing = if session.user_id.as_deref() == Some(user_id) {
            session.authz.narrowing()
        } else {
            ExecutionContext::with_current(|ctx| ctx.spec_login(user_id));
            session.csrf_token = None;
            session.narrowed_callers = session.narrowed_callers();
            let mut callers = session.narrowed_callers.iter();
            callers
                .find(|(caller, _)| caller == user_id)
                .map(|(_, narrowing)| narrowing.clone())
                .unwrap_or_default()
        };
        session.user_id = Some(user_id.to_string());
        session.username = Some(username.to_string());
        session.anonymous = false;
        session.authz = AuthzCache::narrowed(narrowing);
        session.login_key_kind = None;
        session.login_key_id = None;
        session.device_key = None;
        session.scoped_key = None;
        session.app_password = None;
        session.narrow_scope = None;
        mark_column(session, Column::UserId);
    });
}

/// Drop what narrowed the users this context worked for before ([`Memory::narrowed_callers`]): a sign-in with a
/// credential of its own (a password, a key, an identity provider) starts whole, narrowed by that credential alone.
#[doc(hidden)]
pub fn forget_narrowed_callers() {
    with_session(|session| session.narrowed_callers.clear());
}

/// Note the kind of login key the user just signed in with ([`super::login::LoginKeyKind`]).
pub(crate) fn set_login_key_kind(kind: Option<super::login::LoginKeyKind>) {
    with_session(|session| session.login_key_kind = kind);
}

/// Note the stored key of the login key, of any kind, the user just signed in with (`ec.user.loginKeyId`).
pub(crate) fn set_login_key_id(hashed: Option<String>) {
    with_session(|session| session.login_key_id = hashed);
}

/// Note the stored key of the device's key the user just signed in with.
pub(crate) fn set_device_key(hashed: Option<String>) {
    with_session(|session| session.device_key = hashed);
}

/// Note the stored key of the key made for one service alone the user just signed in with.
pub(crate) fn set_scoped_key(hashed: Option<String>) {
    with_session(|session| session.scoped_key = hashed);
}

/// The stored key of the key made for one service alone this context's user signed in with in this request; `None`
/// for any other login.
pub(crate) fn scoped_key() -> Option<String> {
    with_session(|session| session.scoped_key.clone())
}

/// The stored key of the device's key this context's user signed in with in this request; `None` for any other login.
pub(crate) fn device_key() -> Option<String> {
    with_session(|session| session.device_key.clone())
}

/// The stored key of the login key this context's user signed in with in this request, the id of its `UserLoginKey` row
/// (`ec.user.loginKeyId`: a share's device, plans/archive/Location-Sharing.md §3.1); `None` for any other login.
pub fn login_key_id() -> Option<String> {
    with_session(|session| session.login_key_id.clone())
}

/// The kind of login key this context's user signed in with in this request; `None` for any other login.
pub fn login_key_kind() -> Option<super::login::LoginKeyKind> {
    with_session(|session| session.login_key_kind)
}

/// Note that this context's user just signed in by the app password `app_password_id` (empty where it is not known), or works
/// for a session that began with a narrow credential ([`super::login::internal_login_scoped`]).
pub(crate) fn set_app_password_login(app_password_id: &str) {
    with_session(|session| session.app_password = Some(app_password_id.to_string()));
}

/// The id of the app password this context's user signed in by, if they did, as [`login_key_id`] is of a login key.
pub fn app_password_id() -> Option<String> {
    with_session(|session| session.app_password.clone()).filter(|id| !id.is_empty())
}

/// Note the scope of the narrow credential this context's user just signed in with ([`narrow_scope`]).
/// A narrow sign-in also narrows the session by its scope ([`super::withhold::set_credential_floor`]), so the work it
/// starts carries the scope.
pub(crate) fn set_narrow_scope(scope: Option<&str>) {
    let scope = scope.filter(|scope| !scope.is_empty());
    with_session(|session| session.narrow_scope = scope.map(str::to_string));
    if let Some(scope) = scope {
        super::withhold::set_credential_floor(scope);
    }
}

/// The scope of the narrow credential this context's user signed in with in this request, if it signed in by one
/// ([`narrow_credential`]): the route an app password was taken for, or the service a key was made for.
#[must_use]
pub fn narrow_scope() -> Option<String> {
    with_session(|session| session.narrow_scope.clone())
}

/// Whether this context's user signed in, in this request, by a credential with a narrow scope (plans/archive/Sealed-Secrets.md
/// §3.6 "Credential scope"): an app password, an access token or a key made for one service. Such a sign-in is refused
/// the sealed permissions ([`super::signin_core::sealed_permission_allowed`]); a device's key and a login key of a
/// signed-in session are not narrow ([`super::signin_core::SCOPE_EXCEPTIONS`]).
pub fn narrow_credential() -> bool {
    with_session(|session| {
        session.app_password.is_some()
            || matches!(
                session.login_key_kind,
                Some(super::login::LoginKeyKind::Token | super::login::LoginKeyKind::Scoped)
            )
    })
}

pub(crate) fn set_anonymous(anonymous: bool) {
    with_session(|session| session.anonymous = anonymous);
}

/// The session's visit, or its key where none is kept ([`session_key`]), and its visitor.
pub(crate) fn set_visit<'a>(visit_id: &str, visitor_id: impl Into<Option<&'a str>>) {
    let visitor_id = visitor_id.into();
    with_session(|session| {
        session.visit_id = Some(visit_id.to_string());
        session.visitor_id = visitor_id.map(str::to_string);
        mark_column(session, Column::VisitId);
        mark_column(session, Column::VisitorId);
    });
}

/// Clears the user and the anonymous flag. Visit ids and screen state stay. The CSRF token and
/// cached authorization data go, so a later login cannot reuse them. What narrowed the user is kept for an internal login
/// of them ([`set_user`]).
pub fn clear_login() {
    ExecutionContext::with_current(ExecutionContext::end_spec_fixture);
    with_session(|session| {
        // under a device's request the web session's own user signs out; the request stays a device's, with no user
        if let Some(hold) = session.device.as_mut() {
            hold.user_id = None;
            hold.username = None;
            hold.anonymous = false;
        } else {
            for name in [SIGNED_IN, SIGNED_IN_BY] {
                if session.attributes.remove(name).is_some() && session.bound_id.is_some() {
                    session.dirty_json.insert(name.to_string());
                }
            }
        }
        session.narrowed_callers = session.narrowed_callers();
        session.user_id = None;
        session.username = None;
        session.anonymous = false;
        session.csrf_token = None;
        session.authz = AuthzCache::default();
        session.login_key_kind = None;
        session.login_key_id = None;
        session.device_key = None;
        session.scoped_key = None;
        session.app_password = None;
        session.narrow_scope = None;
        mark_column(session, Column::UserId);
    });
}

/// Make a shared device's display account this context's user for the request under way ([`super::device`]): the
/// user, the username and fresh authorization data, and nothing else. The bound web session keeps the identity it had
/// (none, for a device's browser): no column is marked, and [`thread_view`] stores the held identity, so no session
/// row, live session or socket ever carries the display account. [`leave_device`] ends it.
pub(crate) fn enter_device(user_id: &str, username: &str, scope: Arc<super::device::DeviceScope>) {
    with_session(|session| {
        let hold = match session.device.take() {
            // entered twice in one request: the session's own identity is the one first held
            Some(hold) => DeviceHold {
                scope: Some(scope),
                ..hold
            },
            None => DeviceHold {
                scope: Some(scope),
                user_id: session.user_id.clone(),
                username: session.username.clone(),
                anonymous: session.anonymous,
                kept: None,
            },
        };
        session.device = Some(hold);
        ExecutionContext::with_current(ExecutionContext::end_spec_fixture);
        session.user_id = Some(user_id.to_string());
        session.username = Some(username.to_string());
        session.anonymous = false;
        session.authz = AuthzCache::default();
    });
}

/// End [`enter_device`]: the context's user is the web session's own again.
pub(crate) fn leave_device() {
    with_session(|session| {
        if let Some(hold) = session.device.take() {
            session.user_id = hold.user_id;
            session.username = hold.username;
            session.anonymous = hold.anonymous;
            session.authz = AuthzCache::default();
        }
    });
}

/// What the device whose request this is may open, when the request is a shared device's.
pub(crate) fn device_scope() -> Option<Arc<super::device::DeviceScope>> {
    with_session(|session| session.device.as_ref().and_then(|hold| hold.scope.clone()))
}

/// Hold the web session's identity for this web request, before a key made for one service alone signs its user in
/// (`check_login_key`): the request runs as the key's user, and the session keeps its own user (none), token, locale
/// and time zone, as under a shared device's request ([`thread_view`] stores what is held). The login moves the session
/// to no new id and links it to no Visit (`identity_held`). The hold ends with the request ([`RequestSessionScope`]).
/// False, and nothing held, outside a web request or under a device's.
pub(crate) fn hold_for_scoped_key() -> bool {
    let in_request = REQUEST_SESSION.with(|slot| slot.borrow().is_some());
    if !in_request {
        return false;
    }
    let held = with_session(|session| {
        if session.device.is_some() {
            return false;
        }
        session.device = Some(DeviceHold {
            scope: None,
            user_id: session.user_id.clone(),
            username: session.username.clone(),
            anonymous: session.anonymous,
            kept: Some(KeptView {
                csrf_token: session.csrf_token.clone(),
                locale: session.locale.clone(),
                time_zone: session.time_zone.clone(),
                attributes: session.attributes.clone(),
            }),
        });
        true
    });
    if held {
        REQUEST_SESSION.with(|slot| {
            if let Some(request) = slot.borrow_mut().as_mut() {
                request.held = true;
            }
        });
    }
    held
}

/// End a scoped key's hold ([`hold_for_scoped_key`]), as [`leave_device`] ends a device's: the context's identity,
/// token, locale, time zone and attributes are the session's own again. A device's hold is left alone.
pub(crate) fn release_scoped_hold() {
    with_session(|session| {
        if !session.device.as_ref().is_some_and(|hold| hold.kept.is_some()) {
            return;
        }
        if let Some(hold) = session.device.take() {
            session.user_id = hold.user_id;
            session.username = hold.username;
            session.anonymous = hold.anonymous;
            session.authz = AuthzCache::default();
            session.login_key_kind = None;
            session.login_key_id = None;
            session.scoped_key = None;
            session.app_password = None;
            session.narrow_scope = None;
            if let Some(kept) = hold.kept {
                session.csrf_token = kept.csrf_token;
                session.locale = kept.locale;
                session.time_zone = kept.time_zone;
                session.attributes = kept.attributes;
            }
        }
    });
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.held = false;
        }
    });
}

/// Whether this request runs as a key's user the web session does not hold ([`hold_for_scoped_key`]).
pub(crate) fn identity_held() -> bool {
    with_session(|session| session.device.as_ref().is_some_and(|hold| hold.kept.is_some()))
}

/// The user the web session itself holds: under a device's or a scoped key's request, the one held, else the
/// context's.
pub fn stored_user_id() -> Option<String> {
    with_session(|session| match &session.device {
        Some(hold) => hold.user_id.clone(),
        None => session.user_id.clone(),
    })
}

/// Who is logged in on this context, with what a login changes beside the user, for [`restore_identity`].
pub struct Identity {
    user_id: Option<String>,
    username: Option<String>,
    anonymous: bool,
    locale: Option<String>,
    time_zone: Option<String>,
    csrf_token: Option<String>,
    authz: AuthzCache,
    narrowed_callers: Vec<(String, Narrowing)>,
    pre_authc: Option<Json>,
    pre_authc_username: Option<Json>,
    factor_required: Option<Json>,
    /// The key that began the session's login (`login.rs`), which a local login by another key leaves as it was.
    key_login: Option<Json>,
    signed_in: Option<Json>,
    signed_in_by: Option<Json>,
    /// The recent sign-in stamps (`login.rs` `SIGN_IN_STAMPS`), so a local login does not take or drop the session user's.
    stamps: [Option<Json>; super::login::SIGN_IN_STAMPS.len()],
    login_key_kind: Option<super::login::LoginKeyKind>,
    login_key_id: Option<String>,
    device_key: Option<String>,
    scoped_key: Option<String>,
    /// How the session's user signed in, as a local login round trip must not change it: an app password, and a narrow
    /// credential's scope ([`narrow_scope`]), whose sealed permissions the request keeps.
    app_password: Option<String>,
    narrow_scope: Option<String>,
}

pub fn identity() -> Identity {
    with_session(|session| Identity {
        user_id: session.user_id.clone(),
        username: session.username.clone(),
        anonymous: session.anonymous,
        locale: session.locale.clone(),
        time_zone: session.time_zone.clone(),
        csrf_token: session.csrf_token.clone(),
        authz: session.authz.clone(),
        narrowed_callers: session.narrowed_callers.clone(),
        pre_authc: session.attributes.get(super::pre_authc::PRE_AUTHC).cloned(),
        pre_authc_username: session.attributes.get(super::pre_authc::PRE_AUTHC_USERNAME).cloned(),
        factor_required: session.attributes.get(super::pre_authc::AUTHC_FACTOR_REQUIRED).cloned(),
        key_login: session.attributes.get(super::login::KEY_LOGIN).cloned(),
        signed_in: session.attributes.get(SIGNED_IN).cloned(),
        signed_in_by: session.attributes.get(SIGNED_IN_BY).cloned(),
        stamps: super::login::SIGN_IN_STAMPS.map(|name| session.attributes.get(name).cloned()),
        login_key_kind: session.login_key_kind,
        login_key_id: session.login_key_id.clone(),
        device_key: session.device_key.clone(),
        scoped_key: session.scoped_key.clone(),
        app_password: session.app_password.clone(),
        narrow_scope: session.narrow_scope.clone(),
    })
}

/// Put back an [`identity`], as Java's `logoutLocal` pops the user. The session id and visit stay as they are.
pub fn restore_identity(identity: &Identity) {
    with_session(|session| {
        session.user_id.clone_from(&identity.user_id);
        session.username.clone_from(&identity.username);
        session.anonymous = identity.anonymous;
        session.locale.clone_from(&identity.locale);
        session.time_zone.clone_from(&identity.time_zone);
        session.csrf_token.clone_from(&identity.csrf_token);
        session.authz = identity.authz.clone();
        session.narrowed_callers.clone_from(&identity.narrowed_callers);
        session.login_key_kind = identity.login_key_kind;
        session.login_key_id.clone_from(&identity.login_key_id);
        session.device_key.clone_from(&identity.device_key);
        session.scoped_key.clone_from(&identity.scoped_key);
        session.app_password.clone_from(&identity.app_password);
        session.narrow_scope.clone_from(&identity.narrow_scope);
        mark_column(session, Column::UserId);
        mark_column(session, Column::Locale);
        mark_column(session, Column::TimeZone);
        for (key, value) in [
            (super::pre_authc::PRE_AUTHC, &identity.pre_authc),
            (super::pre_authc::PRE_AUTHC_USERNAME, &identity.pre_authc_username),
            (super::pre_authc::AUTHC_FACTOR_REQUIRED, &identity.factor_required),
            (super::login::KEY_LOGIN, &identity.key_login),
            (SIGNED_IN, &identity.signed_in),
            (SIGNED_IN_BY, &identity.signed_in_by),
        ]
        .into_iter()
        .chain(super::login::SIGN_IN_STAMPS.into_iter().zip(&identity.stamps))
        {
            match value {
                Some(value) => put_json(session, key, value.clone()),
                None => {
                    if session.attributes.remove(key).is_some() && session.bound_id.is_some() {
                        session.dirty_json.insert(key.to_string());
                    }
                }
            }
        }
    });
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn reset_session() {
    with_session(|session| *session = Memory::default());
}

pub(crate) fn with_session<T>(body: impl FnOnce(&mut Memory) -> T) -> T {
    let mut pending = Some(body);
    let ran = ExecutionContext::with_current(|ec| pending.take().map(|run| run(&mut ec.session())));
    match ran.flatten() {
        Some(value) => value,
        None => match pending.take() {
            Some(run) => run(&mut Memory::default()),
            None => unreachable!("the session body runs once"),
        },
    }
}

fn lock_sessions(factory: &ExecutionContextFactory) -> MutexGuard<'_, SessionTable> {
    lock(&factory.sessions)
}

/// A new [`LiveSession::revision`]. Unique in the process, so a session put back under the same
/// id never matches a revision an older flush copied.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn random_hex(size: usize) -> Result<String, Error> {
    let mut bytes = vec![0_u8; size];
    getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("could not read random bytes: {err}")))?;
    Ok(hex_encode(&bytes))
}

fn presented_id(session_cookie: Option<&str>) -> Result<Option<String>, Error> {
    match session_cookie {
        Some(value) if !value.is_empty() => verify_session_cookie(value),
        _ => Ok(None),
    }
}

/// The session of a request that came with the id `presented`. For the web request `asked` an id that was replaced is told
/// from one that is unknown or ended ([`Renewed`]); with none a new session is made for either.
fn resolve_id(
    factory: &ExecutionContextFactory,
    presented: Option<&str>,
    asked: Option<Asked<'_>>,
) -> Result<Resolved, Error> {
    let mut replaced = None;
    if let Some(id) = presented {
        if adopt_presented(factory, id, pooled(factory))? {
            return Ok(Resolved::Own(id.to_string()));
        }
        let late = asked.and_then(|asked| lock_sessions(factory).late(id, asked));
        if let Some(late) = late {
            match late {
                Late::Follows(to) if adopt_presented(factory, &to, pooled(factory))? => {
                    return Ok(Resolved::Followed(to));
                }
                // a session that ended since, by a sign-out elsewhere, is nothing to come back to
                Late::Again(to) if adopt_presented(factory, &to, pooled(factory))? => return Ok(Resolved::Again),
                _ => replaced = Some(id.to_string()),
            }
        }
    }
    let id = random_hex(SESSION_ID_BYTES)?;
    let token = random_hex(SESSION_TOKEN_BYTES)?;
    let ended_by = presented.and_then(|id| {
        lock_sessions(factory)
            .limited
            .get(&id_hash(id))
            .map(|(limit, _)| *limit)
    });
    let attributes: BTreeMap<String, Json> = ended_by
        .map(|limit| (ENDED_BY.to_string(), Json::from(limit)))
        .into_iter()
        .collect();
    let live = LiveSession {
        columns: Columns {
            session_token: Some(token),
            ..Columns::default()
        },
        username: None,
        anonymous: false,
        dirty_columns: all_columns(),
        dirty_json: attributes.keys().cloned().collect(),
        attributes,
        snapshot: None,
        had_row: false,
        invalidated: false,
        retired: false,
        last_access: now_millis(),
        touch_mark: 0,
        touch: false,
        revision: next_revision(),
        client_ip: None,
    };
    lock_sessions(factory).put(id.clone(), live);
    Ok(Resolved::Made { id, replaced })
}

fn adopt_presented(factory: &ExecutionContextFactory, id: &str, pooled: bool) -> Result<bool, Error> {
    let timeout = session_timeout_millis(factory);
    let absolute = absolute_millis(factory);
    let now = now_millis();
    let mut expired = false;
    let mut stale = false;
    let mut over = None;
    let mut limited = None;
    let retired = {
        let mut table = lock_sessions(factory);
        match table.sessions.get(id) {
            Some(live) if live.retired => true,
            Some(live) if moving(&live.attributes).is_some_and(|(_, until)| until <= now) => {
                over = moving(&live.attributes);
                false
            }
            Some(live)
                if is_idle(live.last_access, now, timeout)
                    || is_spent(&live.columns, &live.attributes, now, absolute) =>
            {
                expired = true;
                let spent = is_spent(&live.columns, &live.attributes, now, absolute);
                limited = spent.then(|| live.columns.clone());
                table.sessions.remove(id);
                if spent {
                    table.note_limited(id, BY_HOURS);
                }
                false
            }
            // on a member of a pool, a copy that sat unused may be behind what another member wrote (pooled)
            Some(live) if pooled && now.saturating_sub(live.last_access) > REREAD_IDLE_MS => {
                stale = true;
                false
            }
            Some(_) => return Ok(true),
            None => false,
        }
    };
    if retired {
        return Ok(false);
    }
    if let Some((to, until)) = over {
        end_replaced(factory, &[id.to_string()], &to, moving_ending(until));
        return Ok(false);
    }
    let Some(facade) = factory.entity() else {
        return Ok(false);
    };
    if stale {
        // what this copy has not written yet goes first (merged by the row's revision), then the row is read again
        if let Err(err) = flush_id(factory, id) {
            tracing::warn!(
                "A session that came back to this member could not be written before it is read again: {err}"
            );
        }
        let _claim = FlushClaim::wait(factory, id);
        lock_sessions(factory).sessions.remove(id);
    }
    if expired {
        let _claim = FlushClaim::wait(factory, id);
        delete_session_row(&facade, id)?;
        end_pushes_of(factory, &facade, limited.as_slice());
        return Ok(false);
    }
    let Some(row) = read_row(&facade, id)? else {
        return Ok(false);
    };
    let stamp = row.get("lastUpdatedStamp").and_then(super::login::value_millis);
    let spent = row_spent(&row, now, absolute)?;
    if spent || stamp.is_some_and(|stamp| is_idle(stamp, now, timeout)) {
        delete_session_row(&facade, id)?;
        if spent {
            lock_sessions(factory).note_limited(id, BY_HOURS);
            end_pushes_of(factory, &facade, &[base_from_row(&row)?.columns]);
        }
        return Ok(false);
    }
    if let Some((to, until)) = moving(&attributes_from_row(&row)?).filter(|(_, until)| *until <= now) {
        end_replaced(factory, &[id.to_string()], &to, moving_ending(until));
        return Ok(false);
    }
    install_from_row(factory, id)?;
    Ok(true)
}

/// The `webroot` webapp's `session-config` `timeout` in minutes, 60 when unset. 0 or a negative value never expires.
fn session_timeout_millis(factory: &ExecutionContextFactory) -> Option<i64> {
    let minutes = factory
        .webapp_child_setting("webroot", "session-config", "timeout")
        .parse::<i64>()
        .unwrap_or(60);
    (minutes > 0).then(|| minutes.saturating_mul(60_000))
}

fn is_idle(last_access: i64, now: i64, timeout: Option<i64>) -> bool {
    timeout.is_some_and(|timeout| now.saturating_sub(last_access) > timeout)
}

/// When the session's user signed in, epoch millis: set by a sign-in ([`note_signed_in`]) and by nothing else, so a new
/// session id, a re-authentication and a renewed device key leave it. A PASS site sets it for the visitor of a delegation,
/// who is no user of its own (mr-pass `service/pass/Account.js`).
const SIGNED_IN: &str = "moquiSignedInAt";

/// The `webroot` webapp's `session-config` `absolute-hours` (a fraction is allowed): how long after its sign-in a session
/// ends however much it is used. None, the default, when it is empty, 0 or no number.
pub(crate) fn absolute_millis(factory: &ExecutionContextFactory) -> Option<i64> {
    let hours = factory
        .webapp_child_setting("webroot", "session-config", "absolute-hours")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|hours| hours.is_finite() && *hours > 0.0)?;
    #[allow(clippy::cast_possible_truncation)] // Hours past i64 milliseconds are no limit in use.
    let millis = (hours * 3_600_000.0).round() as i64;
    Some(millis)
}

/// Whether a session with a sign-in is past the absolute limit `absolute`. One that has a user and does not say since when
/// is: no sign-in leaves it so.
fn is_spent(columns: &Columns, attributes: &BTreeMap<String, Json>, now: i64, absolute: Option<i64>) -> bool {
    let Some(absolute) = absolute else {
        return false;
    };
    match attribute_text(attributes.get(SIGNED_IN)).and_then(|at| at.parse::<i64>().ok()) {
        Some(at) => now.saturating_sub(at) > absolute,
        None => columns.user_id.as_deref().is_some_and(|user_id| !user_id.is_empty()),
    }
}

/// [`is_spent`] of a session's row.
fn row_spent(row: &DbRow, now: i64, absolute: Option<i64>) -> Result<bool, Error> {
    if absolute.is_none() {
        return Ok(false);
    }
    let base = base_from_row(row)?;
    Ok(is_spent(&base.columns, &base.attributes, now, absolute))
}

/// Note when the session's user signed in, for the absolute limit ([`absolute_millis`]): `at` for a login key, which knows
/// ([`super::login`]), else now. A user the session holds already (`same_user`: a re-authentication, the login form once
/// more) and one the signed-in user becomes with no credential (`borrowed`: Login as) keep the time that is there. Not
/// under a scoped key's request, whose login is not the session's.
pub(crate) fn note_signed_in(same_user: bool, borrowed: bool) {
    if identity_held() || ((same_user || borrowed) && signed_in_at().is_some()) {
        return;
    }
    set_signed_in_at(now_millis());
}

/// Note whose sign-in this web session goes on from as `before` becomes `user_id` in it ([`SIGNED_IN_BY`]). `borrowed`: with
/// no credential of `user_id`. Going back to the one who signed in, and a sign-in of one's own, end it. Not under a
/// scoped key's request, whose login is not the session's, and not in the work of no web session.
pub(crate) fn note_signed_in_by(before: Option<&str>, user_id: &str, borrowed: bool) {
    if identity_held() || (borrowed && before == Some(user_id)) {
        return;
    }
    with_session(|session| {
        if session.bound_id.is_none() {
            return;
        }
        let by = attribute_text(session.attributes.get(SIGNED_IN_BY)).or_else(|| before.map(str::to_string));
        match by.filter(|by| borrowed && by != user_id) {
            Some(by) => put_json(session, SIGNED_IN_BY, Json::String(by)),
            None => {
                if session.attributes.remove(SIGNED_IN_BY).is_some() {
                    session.dirty_json.insert(SIGNED_IN_BY.to_string());
                }
            }
        }
    });
}

pub(crate) fn set_signed_in_at(at: i64) {
    set_session_attribute(SIGNED_IN, Some(&at.to_string()));
}

/// When this session's user signed in, epoch millis ([`SIGNED_IN`]).
pub(crate) fn signed_in_at() -> Option<i64> {
    session_attribute(SIGNED_IN).and_then(|at| at.parse().ok())
}

/// The `webroot` webapp's `session-config` `max-per-user`: the most web sessions one account may have. None, the default,
/// when it is empty or 0.
fn max_per_user(factory: &ExecutionContextFactory) -> Option<usize> {
    factory
        .webapp_child_setting("webroot", "session-config", "max-per-user")
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|max| *max > 0)
}

/// The attribute of a browser's session: the user who signed in to it on a page of this server. It is set in one place, at
/// the end of that request ([`end_over_max_per_user`]), so [`max_per_user`] counts what a sign-in made, and a session made
/// in any other way (for a program, an installed app, the server of a PASS site) is none without being listed.
pub(crate) const BROWSER_OF: &str = "moquiBrowserOf";

/// Whether the session with these attributes is a browser's of `user_id` ([`BROWSER_OF`]).
fn is_browser_of(attributes: &BTreeMap<String, Json>, user_id: &str) -> bool {
    attribute_text(attributes.get(BROWSER_OF)).as_deref() == Some(user_id)
}

/// Whether a session's user came by a key, an app password or a request header ([`super::login::KEY_LOGIN`],
/// [`super::login::HEADER_LOGIN`]).
fn by_program(attributes: &BTreeMap<String, Json>) -> bool {
    [super::login::KEY_LOGIN, super::login::HEADER_LOGIN]
        .iter()
        .any(|mark| attributes.contains_key(*mark))
}

/// Whether this web request is one of a page, a screen or its transition: not a script servlet's and not the service REST
/// API's, whose callers are programs.
pub(crate) fn note_page(page: bool) {
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.page = page;
        }
    });
}

/// A person signed in in this web request (a password, a second factor's code, an identity provider, the end of a forced
/// password change). On a page ([`note_page`]) that makes a browser session of theirs, which [`end_over_max_per_user`] sees
/// to at its end. Nothing outside a web request: a DAV, git or SSH client's password makes none.
pub(crate) fn note_person_signed_in() {
    note_browser_sign_in(true);
}

/// The sign-in of this web request is no browser's after all: an installed app's, which goes on by the key it asked for.
pub(crate) fn note_app_signed_in() {
    note_browser_sign_in(false);
}

fn note_browser_sign_in(signed_in: bool) {
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.signed_in = signed_in && request.page;
        }
    });
}

/// At the end of a web request in which a person signed in to a browser session its answer keeps: mark it as theirs
/// ([`BROWSER_OF`]), and keep them within [`max_per_user`]: their other browser sessions used longest ago end, as the user
/// would end them in the list of their sessions, until this one makes the limit. Any other request changes nothing: Login
/// as, which signs an administrator in as somebody, ends none of that user's. Sessions another server holds and has not
/// written yet are not seen; the next sign-in finds them. A failure is logged and the sign-in stands.
pub(crate) fn end_over_max_per_user() {
    if !REQUEST_SESSION.with(|slot| slot.borrow().as_ref().is_some_and(|request| request.signed_in)) {
        return;
    }
    let (factory, user_id) = with_session(|session| (session.factory.clone(), session.user_id.clone()));
    let (Some(factory), Some(user_id)) = (factory, user_id.filter(|id| !id.is_empty())) else {
        return;
    };
    set_session_attribute(BROWSER_OF, Some(&user_id));
    let user_id = user_id.as_str();
    let Some(max) = max_per_user(&factory) else {
        return;
    };
    let Some(facade) = factory.entity() else {
        return;
    };
    let _authz = without_authz();
    if let Err(err) = end_oldest_over(&factory, &facade, user_id, max) {
        tracing::error!(user_id = %user_id, error = %err, "the sessions of an account over session-config max-per-user were not ended");
    }
}

fn end_oldest_over(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    user_id: &str,
    max: usize,
) -> Result<(), Error> {
    // this session, and an id one of them had until its new id is used ([`renew_id`]), are no other session; that id ends
    // with its session
    let mut same = BTreeSet::new();
    let mut before: BTreeMap<String, String> = BTreeMap::new();
    let moved_from = |attributes: &BTreeMap<String, Json>| attribute_text(attributes.get(MOVED_FROM));
    with_session(|session| {
        same.extend(session.bound_id.clone());
        same.extend(moved_from(&session.attributes));
    });
    let mut others: BTreeMap<String, i64> = BTreeMap::new();
    let mut visits: BTreeMap<String, String> = BTreeMap::new();
    let current_visit = session_key();
    for row in facade
        .find(HTTP_SESSION)
        .map_err(Error::from)?
        .eq("userId", Value::string(user_id))
        .list()
        .map_err(Error::from)?
        .iter()
    {
        let attributes = row
            .get("attributes")
            .and_then(Value::as_str)
            .and_then(|text| parse_attributes(text).ok())
            .unwrap_or_default();
        if !is_browser_of(&attributes, user_id) {
            continue;
        }
        same.extend(moved_from(&attributes));
        if let Some(id) = row.get("sessionId").and_then(Value::as_str) {
            before.extend(moved_from(&attributes).map(|old| (id.to_string(), old)));
            let used = row.get("lastUpdatedStamp").and_then(super::login::value_millis);
            others.insert(id.to_string(), used.unwrap_or(0));
            visits.extend(
                row.get("visitId")
                    .and_then(Value::as_str)
                    .map(|visit| (id.to_string(), visit.to_string())),
            );
        }
    }
    for (id, live) in &lock_sessions(factory).sessions {
        if live.retired || !is_browser_of(&live.attributes, user_id) {
            others.remove(id);
        } else if live.columns.user_id.as_deref() == Some(user_id) {
            others.insert(id.clone(), live.last_access);
            visits.extend(live.columns.visit_id.clone().map(|visit| (id.clone(), visit)));
            same.extend(moved_from(&live.attributes));
            before.extend(moved_from(&live.attributes).map(|old| (id.clone(), old)));
        }
    }
    others.retain(|id, _| !same.contains(id));
    // this session is one of them
    let excess = (others.len() + 1).saturating_sub(max);
    let mut oldest: Vec<(i64, String)> = others.into_iter().map(|(id, used)| (used, id)).collect();
    oldest.sort_unstable();
    let mut ended = Vec::new();
    for (_, id) in oldest.into_iter().take(excess) {
        for id in before.remove(&id).into_iter().chain([id]) {
            let _claim = FlushClaim::wait(factory, &id);
            delete_session_row(facade, &id)?;
            retire_old(factory, &id);
            lock_sessions(factory).note_limited(&id, BY_COUNT);
            ended.push(id);
        }
    }
    if !ended.is_empty() {
        tracing::info!(user_id = %user_id, ended = ended.len(), "sessions ended: the account has more than session-config max-per-user");
        let columns: Vec<Columns> = ended
            .iter()
            .filter_map(|id| visits.remove(id))
            .filter(|visit| current_visit.as_ref() != Some(visit))
            .map(|visit| Columns {
                user_id: Some(user_id.to_string()),
                visit_id: Some(visit),
                ..Columns::default()
            })
            .collect();
        end_pushes_of(factory, facade, &columns);
        publish_session(facade, serde_json::json!({ "sessionIds": ended, "endedBy": BY_COUNT }));
    }
    Ok(())
}

/// Record a request on a bound session. `lastUpdatedStamp` is rewritten at most every quarter timeout.
fn touch_session(factory: &ExecutionContextFactory, id: &str) {
    if crate::watch::check::checking() {
        return;
    }
    let timeout = session_timeout_millis(factory);
    let now = now_millis();
    let mut table = lock_sessions(factory);
    let Some(live) = table.sessions.get_mut(id) else {
        return;
    };
    live.last_access = now;
    let Some(timeout) = timeout else {
        return;
    };
    if now.saturating_sub(live.touch_mark) > timeout / 4 {
        live.touch_mark = now;
        live.touch = true;
        live.revision = next_revision();
    }
}

/// Count use of the session `id` that came without a request, such as typing in a browser terminal whose socket is the
/// only traffic (plans/archive/Terminal-Fancy.md §5.2), so the session does not time out while its user works. Only a
/// session this node holds live is touched.
pub fn note_use(factory: &ExecutionContextFactory, id: &str) {
    touch_session(factory, id);
}

/// Keep the table within `session-config` `max`, in number and in the bytes that many stand for ([`SESSION_BYTES`],
/// counted when a tenth of them was added since the last count): drop the sessions used longest ago, down to nine
/// tenths of the cap. A dropped session reloads from its row, so a dirty one is written first and
/// dropped on the next pass. A failed write leaves the table over the cap until a later request.
fn evict_over_cap(factory: &ExecutionContextFactory, keep: &str) {
    for pass in 0..2 {
        let dirty = {
            let mut table = lock_sessions(factory);
            let Some(max) = table.max_live else {
                return;
            };
            let max_bytes = max.saturating_mul(SESSION_BYTES);
            if pass == 0 && table.sessions.len() <= max && table.grown <= max_bytes / 10 {
                return;
            }
            table.grown = 0;
            let mut oldest: Vec<(i64, String, usize)> = table
                .sessions
                .iter()
                .map(|(id, live)| (live.last_access, id.clone(), held(live)))
                .collect();
            let mut excess = match table.sessions.len() {
                count if count > max || pass > 0 => count.saturating_sub(max - max / 10),
                _ => 0,
            };
            let all: usize = oldest.iter().map(|(_, _, bytes)| bytes).sum();
            let mut excess_bytes = all.saturating_sub(max_bytes - max_bytes / 10);
            if excess_bytes > 0 {
                tracing::info!("The sessions in memory hold {all} bytes, past what session-config max stands for");
            }
            oldest.sort_unstable();
            let mut dirty = Vec::new();
            for (_, id, bytes) in oldest {
                if excess == 0 && excess_bytes == 0 {
                    break;
                }
                if id == keep {
                    continue;
                }
                excess = excess.saturating_sub(1);
                excess_bytes = excess_bytes.saturating_sub(bytes);
                if table.sessions.get(&id).is_some_and(needs_flush) {
                    dirty.push(id);
                } else {
                    table.sessions.remove(&id);
                }
            }
            dirty
        };
        if dirty.is_empty() {
            return;
        }
        for id in &dirty {
            if let Err(err) = flush_id(factory, id) {
                tracing::warn!("could not write session {id} before evicting it: {err}");
                return;
            }
        }
    }
}

/// Drop idle sessions and those past the absolute limit from memory and, at most once a minute, delete idle `HttpSession`
/// rows. The row of a session past the absolute limit goes with the copy a server holds, else when it is presented
/// ([`adopt_presented`]) or idle.
fn expire_idle(factory: &ExecutionContextFactory) -> Result<(), Error> {
    end_moving(factory);
    forget_renewed(factory);
    let timeout = session_timeout_millis(factory);
    let absolute = absolute_millis(factory);
    if timeout.is_none() && absolute.is_none() {
        return Ok(());
    }
    let now = now_millis();
    let listening = factory.webapp_scripts().has_listeners();
    let (purge, spent, limited, expired) = {
        let mut table = lock_sessions(factory);
        let mut expired = Vec::new();
        let mut spent = Vec::new();
        let mut limited = Vec::new();
        table.sessions.retain(|id, live| {
            let past = !live.retired && is_spent(&live.columns, &live.attributes, now, absolute);
            let ends = past || is_idle(live.last_access, now, timeout);
            if past {
                spent.push(id.clone());
                limited.push(live.columns.clone());
            }
            if ends {
                expired.push(id.clone());
            }
            !ends
        });
        for id in &spent {
            table.note_limited(id, BY_HOURS);
        }
        table.limited.retain(|_, (_, at)| now - *at < ENDED_BY_MILLIS);
        if listening {
            table.expired.extend(expired.iter().cloned());
        }
        let purge = now.saturating_sub(table.last_purge) > 60_000;
        if purge {
            table.last_purge = now;
        }
        (purge, spent, limited, expired)
    };
    for id in &expired {
        crate::watch::session_ended(factory, id, None);
    }
    let Some(facade) = factory.entity() else {
        return Ok(());
    };
    for id in &spent {
        let _claim = FlushClaim::wait(factory, id);
        if let Err(err) = delete_session_row(&facade, id) {
            tracing::error!("the row of a session past the absolute limit was not deleted: {err}");
        }
    }
    if !spent.is_empty() {
        end_pushes_of(factory, &facade, &limited);
        publish_session(&facade, serde_json::json!({ "sessionIds": spent, "endedBy": BY_HOURS }));
    }
    let Some(timeout) = timeout.filter(|_| purge) else {
        return Ok(());
    };
    let cutoff = super::login::stamp_value(now.saturating_sub(timeout));
    let condition = Condition::less("lastUpdatedStamp", cutoff.clone());
    let sql = facade
        .with_entity(HTTP_SESSION, |entity, dialect, _| {
            sql_delete(entity, dialect, Some(&condition)).map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    with_session_sql(&facade, |conn| {
        conn.execute(&sql, &[cutoff])?;
        Ok(())
    })?;
    cache::on_write(&facade, HTTP_SESSION, "delete", &BTreeMap::new()).map_err(Error::from)
}

/// `millis` pass for the ids that were replaced and those about to be, as if they had been renewed that much earlier.
#[cfg(test)]
pub(crate) fn pass_time_for_renewed(factory: &ExecutionContextFactory, millis: i64) {
    let mut table = lock_sessions(factory);
    for known in table.renewed.values_mut() {
        known.ended_at = known.ended_at.map(|at| at - millis);
        known.noted -= millis;
    }
    for live in table.sessions.values_mut() {
        if let Some((to, until)) = moving(&live.attributes) {
            set_moving(live, &to, until - millis);
        }
    }
}

/// Forget the ids that were replaced, once their session is not here any more ([`RENEWED_MILLIS`]): a session read from its
/// row says which it had.
fn forget_renewed(factory: &ExecutionContextFactory) {
    let past = now_millis() - RENEWED_MILLIS;
    let mut table = lock_sessions(factory);
    if table.renewed.values().all(|known| known.noted > past) {
        return;
    }
    let held: BTreeSet<String> = table
        .sessions
        .values()
        .filter(|live| !live.retired)
        .flat_map(|live| renewed_ids(&live.attributes))
        .collect();
    table
        .renewed
        .retain(|hash, known| known.noted > past || held.contains(hash));
}

/// The sessions that expired in memory since the last call, for the listeners' `sessionDestroyed`. A session that
/// was only in the database when it expired is deleted with no event.
pub(crate) fn take_expired(factory: &ExecutionContextFactory) -> Vec<String> {
    std::mem::take(&mut lock_sessions(factory).expired)
}

fn install_from_row(factory: &ExecutionContextFactory, id: &str) -> Result<(), Error> {
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let Some(row) = read_row(&facade, id)? else {
        return Err(Error::new("session row disappeared"));
    };
    let base = base_from_row(&row)?;
    let stamp = row.get("lastUpdatedStamp").and_then(super::login::value_millis);
    let username = base
        .columns
        .user_id
        .as_deref()
        .and_then(|user_id| username_for(&facade, user_id));
    let live = LiveSession {
        columns: base.columns.clone(),
        username,
        anonymous: false,
        attributes: base.attributes.clone(),
        dirty_columns: BTreeSet::new(),
        dirty_json: BTreeSet::new(),
        snapshot: Some(snapshot_from_base(&base)),
        had_row: false,
        invalidated: false,
        retired: false,
        // The request adopting it is an access, and eviction must not take it before the bind ends.
        last_access: now_millis(),
        touch_mark: stamp.unwrap_or(0),
        touch: false,
        revision: next_revision(),
        client_ip: None,
    };
    let mut table = lock_sessions(factory);
    if table.sessions.get(id).is_some_and(|existing| !existing.retired) {
        return Ok(());
    }
    table.put(id.to_string(), live);
    table.note_renewed_before(id);
    Ok(())
}

fn install_thread(factory: &Arc<ExecutionContextFactory>, id: &str) -> Result<(), Error> {
    let live = lock_sessions(factory)
        .sessions
        .get(id)
        .cloned()
        .ok_or_else(|| Error::new("session disappeared"))?;
    // Leave `authz` alone. A new context starts empty, and a login clears it in `set_user`.
    with_session(|session| {
        session.user_id = live.columns.user_id.clone();
        session.username = live.username.clone();
        session.visit_id = live.columns.visit_id.clone();
        session.visitor_id = live.columns.visitor_id.clone();
        session.locale = live.columns.locale.clone();
        session.time_zone = live.columns.time_zone.clone();
        session.csrf_token = live.columns.session_token.clone();
        session.anonymous = live.anonymous;
        session.attributes = live.attributes.clone();
        session.login_key_kind = None;
        session.login_key_id = None;
        session.device_key = None;
        session.scoped_key = None;
        session.app_password = None;
        session.narrow_scope = None;
        project_known(session);
        session.bound_id = Some(id.to_string());
        session.had_row = live.snapshot.is_some();
        session.factory = Some(Arc::clone(factory));
        session.dirty_columns.clear();
        session.dirty_json.clear();
    });
    Ok(())
}

/// The signed-in user's `UserAccount` as of this request: a logout elsewhere ends the login here, and the account's
/// locale and time zone replace the session's, so a change saved on the Account screen shows on the next request as in
/// Java, where each request reads the account again.
fn refresh_from_account() -> Result<(), Error> {
    let Some(user_id) = current_user_id()? else {
        return Ok(());
    };
    let Some(factory) = bound_factory() else {
        return Ok(());
    };
    let Some(facade) = factory.entity() else {
        return Ok(());
    };
    // Visit and account reads during bind run before a user is authorized.
    let _authz = without_authz();
    let Some(account) = facade
        .find(USER_ACCOUNT)
        .map_err(Error::from)?
        .eq("userId", Value::string(&user_id))
        .one()
        .map_err(Error::from)?
    else {
        // an account that is not there is closed, as `login::user_account_closed` has it
        clear_login();
        return Ok(());
    };
    let logged_out = account
        .get("hasLoggedOut")
        .and_then(Value::as_str)
        .is_some_and(|flag| flag == "Y");
    // a logout elsewhere, or an account disabled for good or past its end date (impl-admin F4, F6): the login ends here
    if logged_out || super::login::account_closed(&account, now_millis()) {
        clear_login();
        return Ok(());
    }
    // the address a sign-in is held to holds for the session it began (ASVS 8.2.4); the user's groups are the ones this
    // request's authorization reads and keeps
    let groups = || Ok(super::authz::current_user_groups()?.iter().cloned().collect());
    if !super::login::session_address_allowed(&facade, &account, &binding_address(), groups)? {
        clear_login();
        set_session_attribute(super::login::KEY_LOGIN, None);
        return Ok(());
    }
    // a login a key began ends with that key
    if !super::login::key_login_stands(&user_id)? {
        clear_login();
        set_session_attribute(super::login::KEY_LOGIN, None);
        return Ok(());
    }
    let text = |name: &str| {
        account
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let (locale, zone) = (text("locale"), text("timeZone"));
    // Only a change marks the columns, so an unchanged session row is not written back each request.
    if with_session(|session| session.locale != locale) {
        set_locale(locale.as_deref());
    }
    if with_session(|session| session.time_zone != zone) {
        set_time_zone(zone.as_deref());
    }
    Ok(())
}

/// The client's address of the work a session is bound for: the web request's, which its [`VisitRequest`] has before the
/// request is installed, else what the work gave ([`super::login::client_ip`]). Empty for the server's own.
fn binding_address() -> String {
    VISIT_REQUEST
        .with(|slot| slot.borrow().as_ref().map(|request| request.client_ip.clone()))
        .filter(|address| !address.is_empty())
        .unwrap_or_else(super::login::client_ip)
}

/// The client of the work a session is bound for, as a [`VISIT`] names it: its address and its user agent, empty where
/// there is none. For what is kept of a request whose visit may be taken back with it (a failed login's history row).
pub(super) fn request_client() -> [(&'static str, String); 2] {
    let agent = VISIT_REQUEST.with(|slot| slot.borrow().as_ref().map(|request| cut(&request.user_agent, 255)));
    [
        ("clientIpAddress", binding_address()),
        ("clientUserAgent", agent.unwrap_or_default()),
    ]
}

/// Whether the server stores what `server-stats@visit-enabled` or `@visitor-enabled` (`name`) turns off, as Java's
/// `UserFacadeImpl.initFromHttpRequest` reads them.
fn stats_enabled(factory: &ExecutionContextFactory, name: &str) -> bool {
    factory.conf_setting("server-stats", name) != "false"
}

/// Give the session its visitor and its visit, each unless the conf keeps none; with no visit it has a key of its own
/// ([`SESSION_KEY`]).
fn ensure_visit(factory: &ExecutionContextFactory, visitor_cookie: Option<&str>) -> Result<(), Error> {
    if NO_VISIT.with(std::cell::Cell::get) || visit_id()?.is_some() {
        return Ok(());
    }
    let visits = stats_enabled(factory, "visit-enabled");
    let visitors = stats_enabled(factory, "visitor-enabled");
    let key = session_key();
    if !visits && (!visitors || visitor_id()?.is_some()) {
        if key.is_none() {
            set_visit(&new_session_key()?, visitor_id()?.as_deref());
        }
        return Ok(());
    }
    let _authz = without_authz();
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let (visitor_id, visit_id) = in_cache_frame(&facade, VISIT, || {
        let visitor_id = visitors.then(|| resolve_visitor(&facade, visitor_cookie)).transpose()?;
        let visit_id = visits
            .then(|| create_visit(&facade, visitor_id.as_deref()))
            .transpose()?;
        Ok((visitor_id, visit_id))
    })?;
    let named = match visit_id.clone().or(key) {
        Some(named) => named,
        None => new_session_key()?,
    };
    set_visit(&named, visitor_id.as_deref());
    let new_visitor = visitor_id.filter(|id| visitor_cookie.map(str::trim) != Some(id.as_str()));
    let started = visit_id.is_some();
    note_started_visit(visit_id, new_visitor);
    if !started {
        return Ok(());
    }
    // Java defines first-hit-in-visit and never runs it; here it runs when a request starts a visit (Parity-Diffs P9-02)
    factory
        .webapp_scripts()
        .run_actions_logged("first-hit-in-visit", &BTreeMap::new());
    Ok(())
}

/// Run `body` in a transaction-cache frame of its own when no transaction is in place, so its writes go to the database
/// in one batch at its commit (plans/archive/TX-Cache.md F3); inside a transaction it is part of that one, as before.
pub(crate) fn in_cache_frame<T>(
    facade: &EntityFacade,
    entity: &str,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let tx = facade.transactions_for(entity).map_err(Error::from)?;
    if tx.in_transaction() {
        return body();
    }
    // The body's own error, kept whole: the transaction manager carries the entity layer's.
    let mut failed = None;
    let ran = tx.run(crate::transaction::TransactionAttribute::ForceCache, None, || {
        body().map_err(|err| {
            let carried = moqui_lib::error::Error::new(err.to_string());
            failed = Some(err);
            carried
        })
    });
    ran.map_err(|err| failed.take().unwrap_or_else(|| Error::from(err)))
}

fn resolve_visitor(facade: &EntityFacade, cookie: Option<&str>) -> Result<String, Error> {
    if let Some(id) = cookie.map(str::trim).filter(|id| !id.is_empty()) {
        let found = facade
            .find(VISITOR)
            .map_err(Error::from)?
            .eq("visitorId", Value::string(id))
            .one()
            .map_err(Error::from)?;
        if found.is_some() {
            return Ok(id.to_string());
        }
    }
    create_visitor(facade)
}

/// A new `moqui.server.Visitor` row. Returns its id.
pub(crate) fn create_visitor(facade: &EntityFacade) -> Result<String, Error> {
    let mut visitor = facade.make_value(VISITOR).map_err(Error::from)?;
    visitor.set("createdDate", super::login::now_value());
    visitor.set_sequenced_id_primary(facade).map_err(Error::from)?;
    let visitor_id = required_id(&visitor, "visitorId")?;
    visitor.create(facade).map_err(Error::from)?;
    Ok(visitor_id)
}

/// What a new `moqui.server.Visit` records of the web request that starts it, as Java's
/// `UserFacadeImpl.initFromHttpRequest`: the URL and referrer, the browser's user agent and locale, and the client address.
#[derive(Clone, Debug, Default)]
pub struct VisitRequest {
    pub url: String,
    pub referrer: String,
    pub user_agent: String,
    /// The first `Accept-Language` locale, `en_US` style; empty for the session's or the server's.
    pub locale: String,
    pub client_ip: String,
}

thread_local! {
    static VISIT_REQUEST: std::cell::RefCell<Option<VisitRequest>> = const { std::cell::RefCell::new(None) };
    static NO_VISIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static REQUEST_SESSION: std::cell::RefCell<Option<RequestSession>> = const { std::cell::RefCell::new(None) };
}

/// What one web request decided about its session: whether a screen declined one ([`decline_session`]) and the visit
/// the request started, which a decline takes back.
#[derive(Default)]
struct RequestSession {
    declined: bool,
    started: Option<StartedVisit>,
    /// The bind made the session for this request: the request brought no live session of its own.
    made: bool,
    /// A key made for one service alone signed this request in ([`note_scoped_login`]): its login is the request's
    /// alone, never the session's.
    scoped_login: bool,
    /// This request began a scoped key's hold ([`hold_for_scoped_key`]), which its scope ends.
    held: bool,
    /// How the session stands to the id the request came with ([`bind_request`]).
    standing: Standing,
    /// It is a page's ([`note_page`]).
    page: bool,
    /// A person signed in to a browser's session in this request ([`note_person_signed_in`]).
    signed_in: bool,
}

/// A `moqui.server.Visit` this request created, with the `moqui.server.Visitor` it created for it, if any.
struct StartedVisit {
    /// `None` where the server keeps no visits.
    visit_id: Option<String>,
    new_visitor: Option<String>,
}

/// One web request's session decisions, from [`RequestSessionScope::begin`] (before the bind, so the visit the bind
/// starts is known) until the scope drops. Outside a scope [`decline_session`] does nothing.
#[must_use = "dropping the scope forgets the request's session decisions"]
pub struct RequestSessionScope {
    previous: Option<RequestSession>,
}

impl RequestSessionScope {
    pub fn begin() -> Self {
        Self {
            previous: REQUEST_SESSION.with(|slot| slot.borrow_mut().replace(RequestSession::default())),
        }
    }
}

impl Drop for RequestSessionScope {
    fn drop(&mut self) {
        // a scoped key's hold is this request's alone: one it began ends with it, the session's identity put back
        let began = REQUEST_SESSION.with(|slot| slot.borrow().as_ref().is_some_and(|request| request.held));
        if began {
            release_scoped_hold();
        }
        let previous = self.previous.take();
        REQUEST_SESSION.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Decline a session for this web request (`ec.web.declineSession()`, impl-commerce F86;
/// docs/security/Attack-Surface-Web.md "Pages without a session"): the response carries no session or visitor cookie
/// and no session token. A request that came with no session of its own and has nobody signed in has its session
/// discarded unwritten and starts no Visit; a request that has a session keeps it, and is only sent nothing new.
/// Either way a Visit the request started is taken back, so no Visit records it as its `initialRequest`. Nothing
/// outside a web request.
pub fn decline_session() {
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.declined = true;
        }
    });
}

/// A key made for one service alone (`UserLoginKey.scope`: a git access token, a git, tasks or gateway key) signed this
/// web request in, with no session user before it, under [`hold_for_scoped_key`]: the request declines its session
/// ([`decline_session`]), so its response carries no session cookie or token, and the session, which never took the
/// login, is as the request found it (one made for the request, with nobody in it, is not kept). Each request carries
/// the key. Nothing outside a web request.
pub fn note_scoped_login() {
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.scoped_login = true;
            request.declined = true;
        }
    });
}

/// Whether a key made for one service alone signed this web request in ([`note_scoped_login`]).
pub fn scoped_login_noted() -> bool {
    REQUEST_SESSION.with(|slot| slot.borrow().as_ref().is_some_and(|request| request.scoped_login))
}

/// Whether a screen declined a session for this web request ([`decline_session`]).
pub fn session_declined() -> bool {
    REQUEST_SESSION.with(|slot| slot.borrow().as_ref().is_some_and(|request| request.declined))
}

/// Whether this web request's session was made for it at the bind, so nothing of an earlier request is in it (no session
/// cookie came, or the one that came named no live session). False outside a web request.
pub fn session_made_for_request() -> bool {
    REQUEST_SESSION.with(|slot| slot.borrow().as_ref().is_some_and(|request| request.made))
}

fn note_started_visit(visit_id: Option<String>, new_visitor: Option<String>) {
    REQUEST_SESSION.with(|slot| {
        if let Some(request) = slot.borrow_mut().as_mut() {
            request.started = Some(StartedVisit { visit_id, new_visitor });
        }
    });
}

/// Take back the Visit this request started, for a request that declined its session (F86): the session forgets it, so
/// a later request that keeps a session starts its own, and the Visit row, with the Visitor made for it, is deleted. A
/// Visit a login in this request started stays, as the login history names it. Call it while the session is bound. A
/// row that will not delete is logged and left.
pub fn take_back_request_visit() {
    let started = REQUEST_SESSION.with(|slot| slot.borrow_mut().as_mut().and_then(|request| request.started.take()));
    let Some(started) = started else {
        return;
    };
    if with_session(|session| session.user_id.is_some()) {
        return;
    }
    with_session(|session| {
        if started.visit_id.is_none() || session.visit_id == started.visit_id {
            session.visit_id = None;
            session.visitor_id = None;
            mark_column(session, Column::VisitId);
            mark_column(session, Column::VisitorId);
        }
    });
    let Some(facade) = bound_factory().and_then(|factory| factory.entity()) else {
        return;
    };
    let _authz = without_authz();
    // the Visit first, as it refers to its Visitor
    let rows = [
        (VISIT, "visitId", started.visit_id),
        (VISITOR, "visitorId", started.new_visitor),
    ];
    for (entity, field, id) in rows {
        let Some(id) = id else { continue };
        let deleted = facade.make_value(entity).and_then(|mut row| {
            row.set(field, Value::string(&id));
            row.delete(&facade)
        });
        if let Err(err) = deleted {
            tracing::error!("declined session: {entity} {id} was not deleted: {err}");
        }
    }
}

/// A request for a static file under a screen is content, not a visit: it starts no Visitor or Visit, at the bind or at a
/// login, from [`NoVisitGuard::set`] until the guard drops. A visit the session already has is kept.
#[must_use = "dropping the guard tracks visits again"]
pub struct NoVisitGuard {
    previous: bool,
}

impl NoVisitGuard {
    pub fn set(skip: bool) -> Self {
        Self {
            previous: NO_VISIT.with(|slot| slot.replace(skip)),
        }
    }
}

impl Drop for NoVisitGuard {
    fn drop(&mut self) {
        NO_VISIT.with(|slot| slot.set(self.previous));
    }
}

/// The request a visit started on this thread records, from [`VisitRequestGuard::set`] until the guard drops.
#[must_use = "dropping the guard forgets the request"]
pub struct VisitRequestGuard {
    previous: Option<VisitRequest>,
}

impl VisitRequestGuard {
    pub fn set(request: VisitRequest) -> Self {
        Self {
            previous: VISIT_REQUEST.with(|slot| slot.borrow_mut().replace(request)),
        }
    }
}

impl Drop for VisitRequestGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        VISIT_REQUEST.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Text cut to `max` characters, as Java's `substring(0, 255)` of the URL and user agent.
fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// `url` without the query parameters a hit row leaves out ([`crate::context::secret_parameter`]: passwords, login keys,
/// tokens, and the like), compared by their decoded names. The other parameters stay, in order, for debugging and audit.
fn without_secret_parameters(url: &str) -> String {
    let (before_fragment, fragment) = url
        .split_once('#')
        .map_or((url, None), |(rest, fragment)| (rest, Some(fragment)));
    let Some((path, query)) = before_fragment.split_once('?') else {
        return url.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|part| {
            let name = part.split_once('=').map_or(*part, |(name, _)| name);
            !part.is_empty() && !crate::context::secret_parameter(&crate::web::percent_decode(name))
        })
        .collect();
    let mut out = path.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// A new `moqui.server.Visit`, for `visitor_id` where visitors are kept, with the current user when one is logged in, the session, and, in a web
/// request, what Java's visit records of it (`initialRequest`, `initialReferrer`, `initialUserAgent`, `initialLocale`,
/// `webappName`, the client and server addresses). The two URLs keep their query parameters but credentials and other
/// secrets ([`without_secret_parameters`]). Returns its id.
pub(crate) fn create_visit(facade: &EntityFacade, visitor_id: Option<&str>) -> Result<String, Error> {
    let mut visit = facade.make_value(VISIT).map_err(Error::from)?;
    if let Some(visitor_id) = visitor_id {
        visit.set("visitorId", Value::string(visitor_id));
    }
    visit.set("fromDate", super::login::now_value());
    if let Some(user_id) = current_user_id()? {
        visit.set("userId", Value::string(user_id));
    }
    if let Some(session_id) = with_session(|session| session.bound_id.clone()) {
        visit.set("sessionId", Value::string(session_id));
    }
    if let Some(request) = VISIT_REQUEST.with(|slot| slot.borrow().clone()) {
        let locale = if request.locale.is_empty() {
            with_session(|session| session.locale.clone()).unwrap_or_else(crate::l10n::locale)
        } else {
            request.locale.clone()
        };
        let (server_ip, server_host) = crate::context::identity::server_address();
        for (name, value) in [
            ("webappName", "webroot".to_string()),
            ("initialLocale", locale),
            ("initialRequest", cut(&without_secret_parameters(&request.url), 255)),
            ("initialReferrer", without_secret_parameters(&request.referrer)),
            ("initialUserAgent", cut(&request.user_agent, 255)),
            ("clientIpAddress", request.client_ip.clone()),
            // Java's request.getRemoteHost(): the address, as no name is looked up
            ("clientHostName", request.client_ip.clone()),
            ("serverIpAddress", server_ip.clone()),
            ("serverHostName", server_host.clone()),
        ] {
            if !value.is_empty() {
                visit.set(name, Value::string(value));
            }
        }
    }
    visit.set_sequenced_id_primary(facade).map_err(Error::from)?;
    let visit_id = required_id(&visit, "visitId")?;
    visit.create(facade).map_err(Error::from)?;
    Ok(visit_id)
}

fn required_id(value: &EntityValue, field: &str) -> Result<String, Error> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .ok_or_else(|| Error::new(format!("{field} was not sequenced")))
}

fn without_authz() -> Option<crate::context::AuthzGuard> {
    ExecutionContext::with_current(|ctx| ctx.disable_authz())
}

fn username_for(facade: &EntityFacade, user_id: &str) -> Option<String> {
    let _authz = without_authz();
    let row = facade
        .find(USER_ACCOUNT)
        .ok()?
        .eq("userId", Value::string(user_id))
        .one()
        .ok()??;
    row.get("username")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn unbind_current() {
    let view = with_session(thread_view);
    let Some(id) = view.bound_id.clone() else {
        return;
    };
    let Some(factory) = view.factory.clone() else {
        clear_bind();
        return;
    };
    store_view(&mut lock_sessions(&factory), &id, &view);
    clear_bind();
}

/// Copy the thread's dirty fields to the live session. A session the table dropped meanwhile, by
/// expiry, eviction or a cleared map, comes back whole when the thread has changes to keep; one whose row is gone by the
/// time it is written had ended, and ends here too ([`flush_id`]).
fn store_view(table: &mut SessionTable, id: &str, view: &ThreadView) {
    // a page looking for changes changes nothing of the session, nor uses up what it gives once
    if crate::watch::check::checking() {
        return;
    }
    if let Some(live) = table.sessions.get_mut(id) {
        if !live.retired {
            apply_thread(live, view);
            let written = view.dirty_json.iter().filter_map(|name| view.attributes.get(name));
            table.grown += 2 * written.map(json_bytes).sum::<usize>();
        }
    } else if view_dirty(view) {
        let mut live = live_from_thread(view);
        live.dirty_columns = all_columns();
        live.dirty_json = live.attributes.keys().cloned().collect();
        live.had_row = view.had_row;
        table.put(id.to_string(), live);
    }
}

fn clear_bind() {
    with_session(|session| {
        session.bound_id = None;
        session.factory = None;
        session.login_key_kind = None;
        session.login_key_id = None;
        session.device_key = None;
        session.scoped_key = None;
        session.app_password = None;
        session.narrow_scope = None;
        session.dirty_columns.clear();
        session.dirty_json.clear();
    });
}

fn sync_bound(factory: &ExecutionContextFactory) {
    let view = with_session(thread_view);
    let Some(thread_factory) = &view.factory else {
        return;
    };
    if !std::ptr::eq(Arc::as_ptr(thread_factory), std::ptr::from_ref(factory)) {
        return;
    }
    let Some(id) = view.bound_id.clone() else {
        return;
    };
    store_view(&mut lock_sessions(factory), &id, &view);
    with_session(|session| {
        if session.bound_id.as_deref() == Some(id.as_str()) {
            session.dirty_columns.clear();
            session.dirty_json.clear();
        }
    });
}

fn flush_bound_if_guarantee() -> Result<(), Error> {
    flush_bound(pooled)
}

/// Flush the bound session in guarantee mode, or in eventual mode when its row is not written yet and `new_first` says
/// so for this node, or when its row does not name its user and it has a key in a visit's place ([`SESSION_KEY`]): with
/// no visit the row alone lists it and says whose it is where it is ended. A failure in eventual mode is logged and not
/// the request's: the session stays dirty, and the scheduled flush tries again.
fn flush_bound(new_first: impl FnOnce(&ExecutionContextFactory) -> bool) -> Result<(), Error> {
    let (factory, id, user_id, key) = with_session(|session| {
        (
            session.factory.clone(),
            session.bound_id.clone(),
            session.user_id.clone().filter(|_| !session.anonymous),
            session.visit_id.clone().filter(|key| is_session_key(key)),
        )
    });
    let (Some(factory), Some(id)) = (factory, id) else {
        return Ok(());
    };
    let (guarantee, unwritten, unlisted) = {
        let table = lock_sessions(&factory);
        let live = table.sessions.get(&id);
        let unwritten = live.is_none_or(|live| live.snapshot.is_none() && !live.retired);
        let names_both = |row: &Snapshot| row.columns.user_id == user_id && row.columns.visit_id == key;
        let unlisted = user_id.is_some()
            && key.is_some()
            && live.is_none_or(|live| !live.retired && !live.snapshot.as_ref().is_some_and(names_both));
        (table.mode == FlushMode::Guarantee, unwritten, unlisted)
    };
    if guarantee {
        sync_bound(&factory);
        return flush_id(&factory, &id);
    }
    if !unlisted && !(unwritten && new_first(&factory)) {
        return Ok(());
    }
    sync_bound(&factory);
    if let Err(err) = flush_id(&factory, &id) {
        tracing::warn!("A new session could not be written before its response; the scheduled flush will: {err}");
    }
    Ok(())
}

/// Write one live session. The SQL runs without the table lock: the dirty state is copied under
/// it, and the result is kept only when nothing changed the session meanwhile. A session written
/// to during the flush stays dirty for the next one.
fn flush_id(factory: &ExecutionContextFactory, id: &str) -> Result<(), Error> {
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _claim = FlushClaim::wait(factory, id);
    let mut force_sql = false;
    let mut row_seen = false;
    for _ in 0..MAX_FLUSH_ATTEMPTS {
        let Some(plan) = flush_plan(&lock_sessions(factory), id) else {
            return Ok(());
        };
        #[cfg(test)]
        tests::flush_hook(id)?;
        let base = load_base(&facade, id, &plan, force_sql)?;
        if !base.exists && (row_seen || plan.snapshot.is_some() || plan.had_row) {
            // The row was written and is gone: the session was ended elsewhere (another server's end#UserVisit), and
            // inserting it again would bring it back. Only a session never written gets a new row.
            retire_old(factory, id);
            return Ok(());
        }
        row_seen |= base.exists;
        let merged = overlay(&plan, &base);
        if !write_merged(&facade, id, &base, &merged, &plan.dirty_columns, &plan.dirty_json)? {
            force_sql = true;
            continue;
        }
        store_success(&mut lock_sessions(factory), id, &merged, plan.revision);
        cache::on_write(&facade, HTTP_SESSION, "update", &session_pk(id)).map_err(Error::from)?;
        return Ok(());
    }
    Err(Error::new(format!("HttpSession sessionRevision conflict for {id}")))
}

/// What a flush of `id` writes. `None` when the session is gone or has nothing to write.
fn flush_plan(table: &SessionTable, id: &str) -> Option<FlushPlan> {
    let live = table.sessions.get(id).filter(|live| needs_flush(live))?;
    Some(FlushPlan {
        revision: live.revision,
        columns: live.columns.clone(),
        attributes: live.attributes.clone(),
        dirty_columns: live.dirty_columns.clone(),
        dirty_json: live.dirty_json.clone(),
        snapshot: live.snapshot.clone(),
        had_row: live.had_row,
        invalidated: live.invalidated,
    })
}

/// One flush or row delete at a time for a session id. Waiting releases the table lock, so
/// requests carry on while another thread writes the row.
struct FlushClaim<'a> {
    factory: &'a ExecutionContextFactory,
    id: String,
}

impl<'a> FlushClaim<'a> {
    fn wait(factory: &'a ExecutionContextFactory, id: &str) -> Self {
        let mut table = lock_sessions(factory);
        let flushed = Arc::clone(&table.flushed);
        while table.flushing.contains(id) {
            table = wait(&flushed, table);
        }
        table.flushing.insert(id.to_string());
        Self {
            factory,
            id: id.to_string(),
        }
    }
}

impl Drop for FlushClaim<'_> {
    fn drop(&mut self) {
        let mut table = lock_sessions(self.factory);
        table.flushing.remove(&self.id);
        table.flushed.notify_all();
    }
}

/// Keep what a flush wrote. When the session changed after `revision` was copied, its dirty fields
/// stay for the next flush, which then starts from the row this one wrote.
fn store_success(table: &mut SessionTable, id: &str, merged: &Merged, revision: u64) {
    let Some(live) = table.sessions.get_mut(id) else {
        return;
    };
    let snapshot = Snapshot {
        revision: merged.revision,
        revision_value: Value::I64(merged.revision),
        columns: merged.columns.clone(),
        attributes: merged.attributes.clone(),
    };
    if live.revision != revision {
        if !live.invalidated {
            live.snapshot = Some(snapshot);
        }
        return;
    }
    live.columns = merged.columns.clone();
    live.attributes = merged.attributes.clone();
    live.snapshot = Some(snapshot);
    live.dirty_columns.clear();
    live.dirty_json.clear();
    live.invalidated = false;
    live.touch = false;
}

fn load_base(facade: &EntityFacade, id: &str, plan: &FlushPlan, force_sql: bool) -> Result<Base, Error> {
    if !force_sql && !plan.invalidated {
        if let Some(snapshot) = &plan.snapshot {
            return Ok(base_from_snapshot(snapshot));
        }
    }
    match read_row(facade, id)? {
        Some(row) => base_from_row(&row),
        None => Ok(Base {
            exists: false,
            revision: 0,
            revision_value: Value::I64(0),
            columns: Columns::default(),
            attributes: BTreeMap::new(),
        }),
    }
}

fn overlay(plan: &FlushPlan, base: &Base) -> Merged {
    let mut columns = base.columns.clone();
    copy_dirty_columns(&plan.dirty_columns, &plan.columns, &mut columns);
    let mut attributes = base.attributes.clone();
    for key in &plan.dirty_json {
        match plan.attributes.get(key) {
            Some(value) => {
                attributes.insert(key.clone(), value.clone());
            }
            None => {
                attributes.remove(key);
            }
        }
    }
    Merged {
        columns,
        attributes,
        revision: base.revision.saturating_add(1),
    }
}

fn write_merged(
    facade: &EntityFacade,
    id: &str,
    base: &Base,
    merged: &Merged,
    dirty_columns: &BTreeSet<Column>,
    dirty_json: &BTreeSet<String>,
) -> Result<bool, Error> {
    if !base.exists {
        insert_row(facade, id, merged)?;
        return Ok(true);
    }
    let (names, mut params) = update_assignments(merged, dirty_columns, dirty_json);
    params.push(Value::string(id));
    params.push(base.revision_value.clone());
    let sql = facade
        .with_entity(HTTP_SESSION, |entity, dialect, _| {
            let condition = Condition::and(vec![
                Condition::bound("sessionId", CompareOp::Equals),
                Condition::bound("sessionRevision", CompareOp::Equals),
            ]);
            sql_update(entity, dialect, &names, Some(&condition)).map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    let count = with_session_sql(facade, |conn| conn.execute(&sql, &params))?;
    Ok(count > 0)
}

fn update_assignments(
    merged: &Merged,
    dirty_columns: &BTreeSet<Column>,
    dirty_json: &BTreeSet<String>,
) -> (Vec<&'static str>, Vec<Value>) {
    let mut names = Vec::new();
    let mut params = Vec::new();
    for column in dirty_columns {
        names.push(column_name(*column));
        params.push(column_value(&merged.columns, *column));
    }
    if !dirty_json.is_empty() {
        names.push("attributes");
        params.push(Value::string(encode_attributes(&merged.attributes)));
    }
    names.push("sessionRevision");
    params.push(Value::I64(merged.revision));
    names.push("lastUpdatedStamp");
    params.push(super::login::now_value());
    (names, params)
}

fn insert_row(facade: &EntityFacade, id: &str, merged: &Merged) -> Result<(), Error> {
    let sql = facade
        .with_entity(HTTP_SESSION, |entity, dialect, _| {
            sql_insert(entity, dialect, INSERT_COLUMNS)
        })
        .map_err(Error::from)?;
    let params = insert_params(id, merged);
    with_session_sql(facade, |conn| {
        conn.execute(&sql, &params)?;
        Ok(())
    })
}

fn insert_params(id: &str, merged: &Merged) -> Vec<Value> {
    vec![
        Value::string(id),
        column_value(&merged.columns, Column::UserId),
        column_value(&merged.columns, Column::VisitId),
        column_value(&merged.columns, Column::VisitorId),
        column_value(&merged.columns, Column::Locale),
        column_value(&merged.columns, Column::TimeZone),
        column_value(&merged.columns, Column::SessionToken),
        Value::string(encode_attributes(&merged.attributes)),
        Value::I64(merged.revision),
        super::login::now_value(),
    ]
}

fn read_row(facade: &EntityFacade, id: &str) -> Result<Option<DbRow>, Error> {
    let fields: Vec<FieldRef> = ROW_FIELDS.iter().copied().map(FieldRef::new).collect();
    let condition = Condition::equals("sessionId", Value::string(id));
    let sql = facade
        .with_entity(HTTP_SESSION, |entity, dialect, _| {
            sql_select(entity, dialect, &fields, Some(&condition), &[], LimitOffset::default())
                .map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    let params = [Value::string(id)];
    let rows = with_session_sql(facade, |conn| conn.query(&sql, &params))?;
    Ok(rows.into_iter().next())
}

fn delete_session_row(facade: &EntityFacade, id: &str) -> Result<(), Error> {
    let condition = Condition::equals("sessionId", Value::string(id));
    let sql = facade
        .with_entity(HTTP_SESSION, |entity, dialect, _| {
            sql_delete(entity, dialect, Some(&condition)).map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    with_session_sql(facade, |conn| {
        conn.execute(&sql, &[Value::string(id)])?;
        Ok(())
    })?;
    cache::on_write(facade, HTTP_SESSION, "delete", &session_pk(id)).map_err(Error::from)
}

fn session_pk(id: &str) -> crate::entity::FieldMap {
    let mut keys = crate::entity::FieldMap::new();
    keys.insert(std::sync::Arc::from("sessionId"), Value::string(id));
    keys
}

fn with_session_sql<T>(
    facade: &EntityFacade,
    body: impl FnOnce(&mut dyn DbConnection) -> Result<T, moqui_lib::error::Error>,
) -> Result<T, Error> {
    let tx = facade.transactions_for(HTTP_SESSION)?;
    crate::entity::exec::with_reserve_tx(&tx, body).map_err(Error::from)
}

fn base_from_row(row: &DbRow) -> Result<Base, Error> {
    let (revision, revision_value) = revision_of(row.get("sessionRevision"));
    Ok(Base {
        exists: true,
        revision,
        revision_value,
        columns: Columns {
            user_id: opt_text(row, "userId"),
            visit_id: opt_text(row, "visitId"),
            visitor_id: opt_text(row, "visitorId"),
            locale: opt_text(row, "locale"),
            time_zone: opt_text(row, "timeZone"),
            session_token: opt_text(row, "sessionToken"),
        },
        attributes: attributes_from_row(row)?,
    })
}

fn attributes_from_row(row: &DbRow) -> Result<BTreeMap<String, Json>, Error> {
    let text = match row.get("attributes") {
        Some(Value::String(text)) if !text.is_empty() => text.as_str(),
        Some(Value::String(_)) | Some(Value::Null) | None => return Ok(BTreeMap::new()),
        Some(_) => return Err(Error::new("HttpSession attributes is not text")),
    };
    parse_attributes(text)
}

fn base_from_snapshot(snapshot: &Snapshot) -> Base {
    Base {
        exists: true,
        revision: snapshot.revision,
        revision_value: snapshot.revision_value.clone(),
        columns: snapshot.columns.clone(),
        attributes: snapshot.attributes.clone(),
    }
}

fn snapshot_from_base(base: &Base) -> Snapshot {
    Snapshot {
        revision: base.revision,
        revision_value: base.revision_value.clone(),
        columns: base.columns.clone(),
        attributes: base.attributes.clone(),
    }
}

fn revision_of(value: Option<&Value>) -> (i64, Value) {
    match value {
        Some(Value::I64(number)) => (*number, Value::I64(*number)),
        Some(Value::I32(number)) => (i64::from(*number), Value::I32(*number)),
        Some(Value::String(text)) => (text.parse().unwrap_or(0), Value::String(text.clone())),
        Some(other) => (0, other.clone()),
        None => (0, Value::Null),
    }
}

fn opt_text(row: &DbRow, name: &str) -> Option<String> {
    match row.get(name) {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    }
}

/// Put the session under `new_id` with a new token for a sign-in: a copy of the one at `old_id`, or when another request
/// moved that first ([`SessionTable::has_moved`]), one of what this request's `view` holds itself: its user when the
/// request signed them in, and of the attributes only those it wrote, which are returned. A session that ended otherwise
/// (a logout, an end elsewhere) is an error.
fn stage_rotated(
    factory: &ExecutionContextFactory,
    old_id: &str,
    new_id: &str,
    new_token: &str,
    sent: Option<&str>,
    mut view: ThreadView,
) -> Result<Option<BTreeMap<String, Json>>, Error> {
    let mut table = lock_sessions(factory);
    let (mut born, own) = match table.sessions.get(old_id) {
        Some(old) if !old.retired => (old.clone(), None),
        Some(_) if table.has_moved(old_id) => {
            // the sign-in's time beside what was written: Login as leaves the one there is ([`note_signed_in`])
            let signed_in = signed_in_here(&view);
            view.attributes.retain(|name, _| {
                view.dirty_json.contains(name) || (signed_in && [SIGNED_IN, SIGNED_IN_BY].contains(&name.as_str()))
            });
            if !signed_in {
                view.user_id = None;
                view.username = None;
            }
            (live_from_thread(&view), Some(view.attributes))
        }
        _ => return Err(Error::new("bound session is missing")),
    };
    if let Some(sent) = sent {
        add_renewed_id(&mut born.attributes, sent);
    }
    born.attributes.remove(MOVING);
    born.columns.session_token = Some(new_token.to_string());
    born.dirty_columns = all_columns();
    born.dirty_json = born.attributes.keys().cloned().collect();
    born.snapshot = None;
    born.had_row = false;
    born.invalidated = false;
    born.retired = false;
    born.revision = next_revision();
    table.put(new_id.to_string(), born);
    Ok(own)
}

/// Whether the request of `view` itself signed its user in, or out: not one it has from the session it was bound to.
fn signed_in_here(view: &ThreadView) -> bool {
    view.dirty_columns.contains(&Column::UserId)
}

fn retire_old(factory: &ExecutionContextFactory, old_id: &str) {
    let mut table = lock_sessions(factory);
    let Some(old) = table.sessions.get_mut(old_id) else {
        return;
    };
    old.dirty_columns.clear();
    old.dirty_json.clear();
    old.retired = true;
    old.revision = next_revision();
}

fn needs_flush(live: &LiveSession) -> bool {
    !live.retired && (live.touch || !live.dirty_columns.is_empty() || !live.dirty_json.is_empty())
}

fn bound_factory() -> Option<Arc<ExecutionContextFactory>> {
    let bound = with_session(|session| session.factory.clone());
    if bound.is_some() {
        return bound;
    }
    ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()))
}

fn thread_view(session: &mut Memory) -> ThreadView {
    // a device's request runs as its display account, which the web session never holds: what is stored is the
    // session's own identity, whatever asks for the view and whenever
    let (user_id, username, anonymous) = match &session.device {
        Some(hold) => (hold.user_id.clone(), hold.username.clone(), hold.anonymous),
        None => (session.user_id.clone(), session.username.clone(), session.anonymous),
    };
    // under a scoped key's request the session keeps its own token, locale and time zone too
    let kept = session.device.as_ref().and_then(|hold| hold.kept.clone());
    // and its attributes: what the request wrote to them (the mark of a header login) is that request's alone
    let mut dirty_json = session.dirty_json.clone();
    if kept.is_some() {
        dirty_json.clear();
    }
    let (csrf_token, locale, time_zone, attributes) = match kept {
        Some(kept) => (kept.csrf_token, kept.locale, kept.time_zone, kept.attributes),
        None => (
            session.csrf_token.clone(),
            session.locale.clone(),
            session.time_zone.clone(),
            session.attributes.clone(),
        ),
    };
    ThreadView {
        bound_id: session.bound_id.clone(),
        factory: session.factory.clone(),
        user_id,
        username,
        visit_id: session.visit_id.clone(),
        visitor_id: session.visitor_id.clone(),
        locale,
        time_zone,
        csrf_token,
        anonymous,
        attributes,
        dirty_columns: session.dirty_columns.clone(),
        dirty_json,
        had_row: session.had_row,
    }
}

fn apply_thread(live: &mut LiveSession, view: &ThreadView) {
    copy_dirty_columns(&view.dirty_columns, &view_columns(view), &mut live.columns);
    for key in &view.dirty_json {
        match view.attributes.get(key) {
            Some(value) => {
                live.attributes.insert(key.clone(), value.clone());
            }
            None => {
                live.attributes.remove(key);
            }
        }
    }
    live.dirty_columns.extend(&view.dirty_columns);
    live.dirty_json.extend(view.dirty_json.iter().cloned());
    live.username = view.username.clone();
    live.anonymous = view.anonymous;
    if view_dirty(view) {
        live.revision = next_revision();
    }
}

fn view_columns(view: &ThreadView) -> Columns {
    Columns {
        user_id: view.user_id.clone(),
        visit_id: view.visit_id.clone(),
        visitor_id: view.visitor_id.clone(),
        locale: view.locale.clone(),
        time_zone: view.time_zone.clone(),
        session_token: view.csrf_token.clone(),
    }
}

fn copy_dirty_columns(dirty: &BTreeSet<Column>, from: &Columns, into: &mut Columns) {
    if dirty.contains(&Column::UserId) {
        into.user_id = from.user_id.clone();
    }
    if dirty.contains(&Column::VisitId) {
        into.visit_id = from.visit_id.clone();
    }
    if dirty.contains(&Column::VisitorId) {
        into.visitor_id = from.visitor_id.clone();
    }
    if dirty.contains(&Column::Locale) {
        into.locale = from.locale.clone();
    }
    if dirty.contains(&Column::TimeZone) {
        into.time_zone = from.time_zone.clone();
    }
    if dirty.contains(&Column::SessionToken) {
        into.session_token = from.session_token.clone();
    }
}

fn live_from_thread(view: &ThreadView) -> LiveSession {
    LiveSession {
        columns: view_columns(view),
        username: view.username.clone(),
        anonymous: view.anonymous,
        attributes: view.attributes.clone(),
        dirty_columns: view.dirty_columns.clone(),
        dirty_json: view.dirty_json.clone(),
        snapshot: None,
        had_row: false,
        invalidated: false,
        retired: false,
        last_access: now_millis(),
        touch_mark: 0,
        touch: false,
        revision: next_revision(),
        client_ip: None,
    }
}

fn view_dirty(view: &ThreadView) -> bool {
    !view.dirty_columns.is_empty() || !view.dirty_json.is_empty()
}

fn all_columns() -> BTreeSet<Column> {
    BTreeSet::from([
        Column::UserId,
        Column::VisitId,
        Column::VisitorId,
        Column::Locale,
        Column::TimeZone,
        Column::SessionToken,
    ])
}

fn column_name(column: Column) -> &'static str {
    match column {
        Column::UserId => "userId",
        Column::VisitId => "visitId",
        Column::VisitorId => "visitorId",
        Column::Locale => "locale",
        Column::TimeZone => "timeZone",
        Column::SessionToken => "sessionToken",
    }
}

fn column_value(columns: &Columns, column: Column) -> Value {
    let text = match column {
        Column::UserId => &columns.user_id,
        Column::VisitId => &columns.visit_id,
        Column::VisitorId => &columns.visitor_id,
        Column::Locale => &columns.locale,
        Column::TimeZone => &columns.time_zone,
        Column::SessionToken => &columns.session_token,
    };
    match text {
        Some(value) => Value::string(value),
        None => Value::Null,
    }
}

fn mark_column(session: &mut Memory, column: Column) {
    if session.bound_id.is_some() {
        session.dirty_columns.insert(column);
    }
}

fn put_json(session: &mut Memory, key: &str, value: Json) {
    session.attributes.insert(key.to_string(), value);
    if session.bound_id.is_some() {
        session.dirty_json.insert(key.to_string());
    }
}

fn project_known(session: &mut Memory) {
    session.saved = attributes_string_map(&session.attributes, SAVED);
    session.errors = attributes_string_map(&session.attributes, ERROR_PARAMETERS);
    session.flash = attributes_string_list(&session.attributes, MESSAGE_PUBLIC);
    session.flash_errors = attributes_string_list(&session.attributes, MESSAGE_ERROR);
    session.screen_history = attributes_string_list(&session.attributes, SCREEN_HISTORY);
}

fn attributes_string_map(attributes: &BTreeMap<String, Json>, key: &str) -> BTreeMap<String, String> {
    let Some(Json::Object(map)) = attributes.get(key) else {
        return BTreeMap::new();
    };
    map.iter()
        .filter_map(|(name, value)| match value {
            Json::String(text) => Some((name.clone(), text.clone())),
            _ => None,
        })
        .collect()
}

fn attributes_string_list(attributes: &BTreeMap<String, Json>, key: &str) -> Vec<String> {
    let Some(Json::Array(list)) = attributes.get(key) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|value| match value {
            Json::String(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn json_string_map(map: &BTreeMap<String, String>) -> Json {
    Json::Object(
        map.iter()
            .map(|(key, value)| (key.clone(), Json::String(value.clone())))
            .collect(),
    )
}

fn json_string_list(list: &[String]) -> Json {
    Json::Array(list.iter().map(|text| Json::String(text.clone())).collect())
}

fn cookie_flags(https: bool, max_age: Option<u64>) -> String {
    let mut out = String::from("; HttpOnly; SameSite=Lax; Path=/");
    if let Some(age) = max_age {
        out.push_str(&format!("; Max-Age={age}"));
    }
    if https {
        out.push_str("; Secure");
    }
    out
}

/// A cookie's id, the generation of the key that signed it (none in a cookie from before the keyring) and its tag.
fn split_session_cookie(value: &str) -> Option<(&str, Option<u64>, &str)> {
    let (id, rest) = value.split_once('.')?;
    if !is_session_id(id) {
        return None;
    }
    let (generation, tag) = match rest.split_once('.') {
        Some((generation, tag)) => {
            if tag.contains('.') || generation.is_empty() || !generation.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            (Some(generation.parse().ok()?), tag)
        }
        None => (None, rest),
    };
    Some((id, generation, tag))
}

fn is_session_id(id: &str) -> bool {
    id.len() == SESSION_ID_BYTES * 2
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// The label of the session cookie's key under a keyring `session` version.
const SESSION_LABEL: &str = "moqui session cookie v2";

/// The session cookie's keys: the keyring's `session` versions, else the conf's cookie key ([`COOKIE_KEY`]), which
/// also verifies a cookie from before the keyring.
fn session_keys() -> Result<crate::seal::keyring::SigningKeys, Error> {
    crate::seal::keyring::signing_keys(crate::seal::keyring::SESSION, SESSION_LABEL, cookie_key)
}

/// A session id's tag under the signing key, and the generation it names.
fn sign_session(id: &str) -> Result<(Option<u64>, String), Error> {
    let keys = session_keys()?;
    let mut mac = SessionMac::new_from_slice(keys.signing_key())
        .map_err(|_| Error::new("the session cookie key cannot be used as an HMAC key"))?;
    mac.update(id.as_bytes());
    Ok((keys.generation(), URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())))
}

fn mac_matches(id: &str, generation: Option<u64>, tag: &[u8]) -> Result<bool, Error> {
    let keys = session_keys()?;
    let Some(key) = keys.verifying_key(generation) else {
        return Ok(false);
    };
    let mut mac = SessionMac::new_from_slice(key)
        .map_err(|_| Error::new("the session cookie key cannot be used as an HMAC key"))?;
    mac.update(id.as_bytes());
    // verify_slice compares the tag in constant time.
    Ok(mac.verify_slice(tag).is_ok())
}

/// A key for another signature, derived from the conf's session cookie key ([`COOKIE_KEY`]): HMAC-SHA256 of `label`
/// under it, so a value signed with it is never a valid session tag. The key of a purpose with no keyring (no seal), and
/// one that still verifies a value signed before the keyring ([`purpose_keys`]).
///
/// # Errors
///
/// Returns an error when the session cookie key is not set or not standard base64.
pub fn derived_cookie_key(label: &str) -> Result<Vec<u8>, Error> {
    let key = cookie_key()?;
    let mut mac = SessionMac::new_from_slice(&key)
        .map_err(|_| Error::new("the session cookie key cannot be used as an HMAC key"))?;
    mac.update(label.as_bytes());
    Ok(mac.finalize().into_bytes().to_vec())
}

/// A name for `text` from which only who has the server's key finds it again, however few texts there may be: 32 hex digits
/// of its HMAC-SHA256 under [`derived_cookie_key`] of `label`. It is the same on every server of an installation and after
/// a restart.
///
/// # Errors
///
/// As [`derived_cookie_key`].
pub fn keyed_name(label: &str, text: &str) -> Result<String, Error> {
    let mut mac = SessionMac::new_from_slice(&derived_cookie_key(label)?)
        .map_err(|_| Error::new("the session cookie key cannot be used as an HMAC key"))?;
    mac.update(text.as_bytes());
    let mut name = moqui_lib::codec::hex_encode(&mac.finalize().into_bytes());
    name.truncate(32);
    Ok(name)
}

/// The keys of a signing purpose of the keyring (plans/archive/Sealed-Secrets.md S2: `pass-handle`, `email-view`,
/// `server-grant`, `bounce-tag`, `mcp-state`) for `label`: signed under the active version, checked under each version
/// that still verifies. With no keyring (no seal) the one key [`derived_cookie_key`] gives for `label`, which also
/// verifies a value signed before the keyring while the purpose's first version does.
///
/// # Errors
///
/// A refused or sealed keyring, or with none a session cookie key that is not set.
pub fn purpose_keys(purpose: &str, label: &str) -> Result<crate::seal::keyring::SigningKeys, Error> {
    crate::seal::keyring::signing_keys(purpose, label, || {
        derived_cookie_key(label).map(zeroize::Zeroizing::new)
    })
}

/// The session cookie's HMAC key: the webroot webapp's `session-config` `cookie-key`, generated at the first start
/// (plans/archive/Conf-Paths.md §6.3).
pub const COOKIE_KEY: &str = "webapp-list/webapp[webroot]/session-config@cookie-key";

/// The key by its handle (plans/archive/Sealed-Secrets.md §3.1), decoded into a buffer that is cleared when dropped.
fn cookie_key() -> Result<zeroize::Zeroizing<Vec<u8>>, Error> {
    let raw = crate::context::conf_env::secret(COOKIE_KEY)
        .filter(|raw| !raw.trim().is_empty() && !raw.trim().ends_with("CHANGEME"))
        .ok_or_else(|| Error::new("the session cookie key (session-config cookie-key) is not set"))?;
    STANDARD
        .decode(raw.trim().as_bytes())
        .map(zeroize::Zeroizing::new)
        .map_err(|_| Error::new("the session cookie key (session-config cookie-key) is not standard base64"))
}

/// The `attributes` column, one compact JSON object.
fn encode_attributes(attributes: &BTreeMap<String, Json>) -> String {
    // A map with text keys always serializes.
    serde_json::to_string(attributes).unwrap_or_else(|_| "{}".to_string())
}

fn parse_attributes(text: &str) -> Result<BTreeMap<String, Json>, Error> {
    match serde_json::from_str::<Json>(text) {
        Ok(Json::Object(map)) => Ok(map.into_iter().collect()),
        Ok(_) => Err(Error::new("HttpSession attributes is not a JSON object")),
        Err(err) => Err(Error::new(format!("HttpSession attributes JSON is invalid: {err}"))),
    }
}

/// Process-wide lock for tests that set `webapp-list/webapp[webroot]/session-config@cookie-key` or other webapp properties.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn cookie_property_lock() -> MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    lock(&LOCK)
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
