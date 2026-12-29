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

//! What an agent of another program watches, one that calls the MCP server (`mcp/watch.rs`: Claude Code, Codex and others,
//! `moqui watch`, a client that polls for events). Nothing here can put a note before the next step of such an agent, so it
//! asks for the changes, and waits for them in calls of less than a minute. One that is not at work is started only where an
//! administrator set an address for that ([`super::endpoint`]).
//!
//! - **Whose it is:** the watch belongs to the connection, an OAuth grant, a login key or an app password, and ends with it.
//! - **What was told:** several agents at work on one machine share a connection, so none is told of a change in the place
//!   of another. Each holds its own place in the changes ([`Position`]) and gives it with the next call; the row keeps the
//!   last of them.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{AgentOrigin, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, wait_timeout_while};

use super::{on_row, WatchRow, WATCH};
use crate::gateway::Credential;
use crate::run::{now_millis, quietly, stamp};

/// How the id of a connection begins, by what it signs in with.
const BY_GRANT: &str = "grant:";
const BY_KEY: &str = "key:";
const BY_PASSWORD: &str = "app:";
/// The waits a user's agents may have at once, half of what the host lets a user hold open, and those of the server.
const WAITS_OF_USER: usize = 8;
const WAITS: usize = 64;
/// How long a wait looks at its rows no more, as another server may have written one.
const LOOK: Duration = Duration::from_secs(2);
/// How often a wait asks whether its client is still there.
const STOP: Duration = Duration::from_secs(1);
/// How long a watch lasts on after a client polled for it.
pub(crate) const POLLED: i64 = 3_600_000;

/// How an agent outside is connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Connection {
    pub user_id: String,
    /// The OAuth grant, the hash of the login key or the id of the app password.
    pub id: String,
    /// The scope of a credential that is not the account's own.
    pub scope: Option<String>,
}

/// The id of the connection of the OAuth grant `grant_id`, whose keys change each hour.
pub(crate) fn id_of_grant(grant_id: &str) -> String {
    format!("{BY_GRANT}{grant_id}")
}

/// The id of a connection by `credential`.
pub(crate) fn id_of(credential: &Credential) -> String {
    match credential {
        Credential::LoginKey(hash) => format!("{BY_KEY}{hash}"),
        Credential::AppPassword(id) => format!("{BY_PASSWORD}{id}"),
    }
}

/// Whether the connection `id` is by `credential`, as a change names what its writer signed in with: the hash of a login
/// key, or `app:` and the id of an app password.
pub(super) fn is_by(id: &str, credential: &str) -> bool {
    id.strip_prefix(BY_KEY) == Some(credential) || (id.starts_with(BY_PASSWORD) && id == credential)
}

/// The OAuth grant of the connection `id`, when it is by one.
pub(super) fn grant_of(id: &str) -> Option<&str> {
    id.strip_prefix(BY_GRANT)
}

/// Who a look at a watch of `connection` is made as, and the role groups that bound them; none when the connection has
/// ended or may not watch any more. Not whether this server serves MCP now: another of its cluster may, and a request where
/// it is off is refused anyway.
///
/// # Errors
///
/// When its credential or the server's agent cannot be read.
pub(super) fn origin(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    connection: &Connection,
) -> Result<Option<(AgentOrigin, Vec<String>)>, Error> {
    let user_id = connection.user_id.as_str();
    let Some(agent) = quietly(|| crate::mcp::tools::server_agent(factory, facade, user_id))? else {
        return Ok(None);
    };
    let stands = quietly(|| -> Result<bool, Error> {
        if let Some(grant_id) = grant_of(&connection.id) {
            // its keys have no `LlmApiClient`, as each lasts an hour
            return crate::mcp::oauth::grant_stands(facade, grant_id, user_id);
        }
        let (credential, holder) = if let Some(hash) = connection.id.strip_prefix(BY_KEY) {
            let holder = moqui_core::user::login_key_user_by_hash(hash)?;
            (Credential::LoginKey(hash.to_string()), holder)
        } else if let Some(id) = connection.id.strip_prefix(BY_PASSWORD) {
            let holder = moqui_core::user::app_password_user(id)?;
            (Credential::AppPassword(id.to_string()), holder)
        } else {
            return Ok(false);
        };
        if holder.as_deref() != Some(user_id) {
            return Ok(false);
        }
        // as a request is let in: the credential's client is enabled and allows the server's agent
        Ok(
            match crate::a2a::client_agents(facade, &credential, user_id, "mcp", false)? {
                Ok(agents) => agents.is_none_or(|agents| agents.is_empty() || agents.contains(&agent.agent_id)),
                Err(_) => false,
            },
        )
    })?;
    // a remote chat member reads what its turns are about, and has no turn here
    if !stands || quietly(|| crate::remote_member::member_writes(facade, user_id))?.is_some() {
        return Ok(None);
    }
    let roles = agent.role_groups();
    let origin = AgentOrigin {
        agent_id: agent.agent_id,
        run_id: None,
        withheld: None,
        floor_scope: connection.scope.clone(),
        mesh_session: None,
    };
    Ok(Some((origin, roles)))
}

/// What the connection watches now, the oldest first.
pub(crate) fn of_connection(facade: &EntityFacade, connection: &Connection) -> Result<Vec<WatchRow>, Error> {
    let rows = facade
        .find(WATCH)?
        .eq("callerId", Value::string(&connection.id))
        .eq("userId", Value::string(&connection.user_id))
        .condition(Condition::is_null("endedDate"))
        .order_by("agentWatchId", false)
        .disable_authz()
        .list()?;
    Ok(rows.values().iter().map(WatchRow::of).collect())
}

/// A client's place in the changes of what it watches: for each watch the last change it was told, written as
/// `100012.3 100013.0`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Position(pub BTreeMap<String, i64>);

impl Position {
    pub(crate) fn at(watch_id: &str, seq: i64) -> Self {
        Self(BTreeMap::from([(watch_id.to_string(), seq)]))
    }

    /// None for a text that is none, or names more watches than a user may have.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut places = BTreeMap::new();
        for word in text.split([' ', ',']).filter(|word| !word.is_empty()) {
            let (watch_id, seq) = word.rsplit_once('.')?;
            if watch_id.is_empty() || watch_id.len() > 40 || places.len() >= 1_000 {
                return None;
            }
            places.insert(watch_id.to_string(), seq.parse().ok().filter(|seq| *seq >= 0)?);
        }
        (!places.is_empty()).then_some(Self(places))
    }
}

impl std::fmt::Display for Position {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words: Vec<String> = self.0.iter().map(|(id, seq)| format!("{id}.{seq}")).collect();
        out.write_str(&words.join(" "))
    }
}

/// The watches of the connection that `position` names, each as it is now; none of one that is not there or not theirs.
pub(crate) fn named(
    facade: &EntityFacade,
    connection: &Connection,
    position: &Position,
) -> Result<BTreeMap<String, Option<WatchRow>>, Error> {
    let rows = facade
        .find(WATCH)?
        .eq("callerId", Value::string(&connection.id))
        .eq("userId", Value::string(&connection.user_id))
        .condition(Condition::is_in(
            "agentWatchId",
            position.0.keys().map(Value::string).collect::<Vec<_>>(),
        ))
        .disable_authz()
        .list()?;
    let mut found: BTreeMap<String, Option<WatchRow>> = position.0.keys().map(|id| (id.clone(), None)).collect();
    for row in rows.values() {
        let watch = WatchRow::of(row);
        found.insert(watch.watch_id.clone(), Some(watch));
    }
    Ok(found)
}

/// How often something came to a watch of an agent outside on this server.
static CAME: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

/// Something came to a watch of an agent outside: those who wait look at theirs.
pub(super) fn came() {
    *lock(&CAME.0) += 1;
    CAME.1.notify_all();
}

/// One wait, counted for its user and the server until it is over.
pub(crate) struct Waiting(String);

static WAITING: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

impl Waiting {
    /// None when the user or the server has as many as may be.
    pub(crate) fn begin(user_id: &str) -> Option<Self> {
        let mut waiting = lock(&WAITING);
        let waiting = waiting.get_or_insert_with(HashMap::new);
        let mine = waiting.get(user_id).copied().unwrap_or(0);
        if mine >= WAITS_OF_USER || waiting.values().sum::<usize>() >= WAITS {
            return None;
        }
        waiting.insert(user_id.to_string(), mine + 1);
        Some(Self(user_id.to_string()))
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(waiting) = lock(&WAITING).as_mut() {
            match waiting.get_mut(&self.0) {
                Some(mine) if *mine > 1 => *mine -= 1,
                _ => {
                    waiting.remove(&self.0);
                }
            }
        }
    }
}

/// Wait until something came after `position`, `until` that time and while not `stop`: what the position names as it is then,
/// and whether something came. A watch that ended or is gone counts as that, as the client is to hear of it.
///
/// # Errors
///
/// When the watches cannot be read.
pub(crate) fn wait(
    facade: &EntityFacade,
    connection: &Connection,
    position: &Position,
    until: Instant,
    stop: crate::a2a::Stop<'_>,
) -> Result<(BTreeMap<String, Option<WatchRow>>, bool), Error> {
    loop {
        // before the rows are read, so that what comes meanwhile is looked for
        let seen = *lock(&CAME.0);
        let looked = Instant::now();
        let found = quietly(|| named(facade, connection, position))?;
        let news = found.iter().any(|(id, watch)| {
            let told = position.0.get(id).copied().unwrap_or(0);
            watch
                .as_ref()
                .is_none_or(|watch| watch.ended.is_some() || watch.change_seq > told)
        });
        if news || Instant::now() >= until {
            return Ok((found, news));
        }
        while looked.elapsed() < LOOK && Instant::now() < until {
            if stop() {
                return Ok((found, false));
            }
            let left = until.saturating_duration_since(Instant::now()).min(STOP);
            let (_guard, timed_out) = wait_timeout_while(&CAME.1, lock(&CAME.0), left, |came| *came == seen);
            if !timed_out.timed_out() {
                break;
            }
        }
    }
}

/// A client polled for `watch`, so it lasts on: one that a poll began goes when its client stops.
pub(crate) fn polled(facade: &EntityFacade, watch: &WatchRow) -> Result<(), Error> {
    if watch.expires > now_millis() + POLLED / 2 {
        return Ok(());
    }
    on_row(facade, &watch.watch_id, |row, present| {
        row.set("expireDate", stamp(present.expires.max(now_millis() + POLLED)));
        row.update(facade)
    })?;
    Ok(())
}
