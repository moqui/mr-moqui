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

//! The agents at work on a page: whom they work for, and the section each works on. An agent that edits a page is shown to
//! those who have it open like any other editor, for a while after its last edit; one that says which section it works on
//! ([`Working`]) is shown there for longer, so that others, people or agents, leave it to them. It stops nobody.
//!
//! They are rows (`moqui.resource.CollabDocumentAgent`), as an agent has no socket that could say when it left, and the
//! others may be on any server.

use moqui_core::entity::EntityValue;

use super::*;

const AGENT: &str = "moqui.resource.CollabDocumentAgent";
/// How long an agent is shown at a page after an edit.
const SEEN_FOR: i64 = 2 * MINUTE;
/// How long a section is an agent's that names no time, and at most.
const TAKEN_FOR: i64 = 15;
const TAKEN_MOST: i64 = 120;
const MINUTE: i64 = 60_000;
/// Rows of those that left are deleted by the next one's, this long after.
const HOUR: i64 = 60 * MINUTE;

/// What an agent says of the section it works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Working {
    /// Its heading; empty when it is done with the one it had.
    pub section: String,
    pub minutes: Option<i64>,
}

impl Working {
    /// Refuse a section that `text` does not have.
    pub(crate) fn check(&self, text: &str) -> Result<(), Refusal> {
        if self.section.trim().is_empty() || page::section_name(text, &self.section).is_some() {
            return Ok(());
        }
        Err(Refusal::new(
            400,
            format!("there is no section {} to work on", self.section.trim()),
        ))
    }
}

/// An agent at a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentHere {
    pub document_key: String,
    /// Its own among those at the page.
    pub agent_key: String,
    pub user_id: String,
    /// What the agent is called.
    pub agent: String,
    /// The section it works on, or that its last edit was of.
    pub section: String,
    /// It said that it works on that section.
    pub taken: bool,
    /// It edited the page a short while ago.
    pub edits: bool,
    /// Until when it is shown, in epoch milliseconds.
    pub until: i64,
}

impl AgentHere {
    fn of(row: &EntityValue) -> Self {
        let text = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
        Self {
            document_key: text("documentKey"),
            agent_key: text("agentKey"),
            user_id: text("userId"),
            agent: text("agentName"),
            section: text("sectionHeading"),
            taken: !text("takenMinutes").is_empty(),
            edits: millis(row, "lastEditDate") + SEEN_FOR > now_millis(),
            until: millis(row, "thruDate"),
        }
    }
}

fn millis(row: &EntityValue, name: &str) -> i64 {
    match row.get(name) {
        Some(Value::Timestamp(at)) => at.as_millisecond(),
        _ => 0,
    }
}

fn now_millis() -> i64 {
    match now_value() {
        Value::Timestamp(at) => at.as_millisecond(),
        _ => 0,
    }
}

fn instant(at: i64) -> Value {
    jiff::Timestamp::from_millisecond(at).map_or(Value::Null, Value::Timestamp)
}

/// The agent this thread works for: what tells it from the others at a page, and what it is called. None for a person's own
/// request.
fn identity(facade: &moqui_core::entity::EntityFacade) -> Result<Option<(String, String)>, Error> {
    let Some(origin) = ExecutionContext::with_current(ExecutionContext::agent_origin).flatten() else {
        return Ok(None);
    };
    let one = |entity: &str, field: &str, id: &str| -> Result<Option<EntityValue>, Error> {
        Ok(facade.find(entity)?.eq(field, Value::string(id)).one()?)
    };
    let text = |row: &EntityValue, name: &str| row.get(name).map(to_plain_string).filter(|text| !text.is_empty());
    let run = match &origin.run_id {
        Some(run_id) => one("moqui.agent.AgentRun", "agentRunId", run_id)?,
        None => None,
    };
    // an agent outside makes a conversation for each call: it is known by what it signed in with, and its own name
    let client = run.as_ref().and_then(|run| text(run, "triggerRef"));
    if let Some(client) = client
        .as_deref()
        .and_then(|name| name.strip_prefix(moqui_core::watch::OUTSIDE_CLIENT))
    {
        let by = signed_in_with(facade, moqui_core::watch::signed_in_by().as_deref())?;
        return Ok(Some((
            text_hash(&format!("{by}|{client}"))[..16].to_string(),
            client.to_string(),
        )));
    }
    let name = one("moqui.agent.AgentDefinition", "agentId", &origin.agent_id)?.and_then(|row| text(&row, "agentName"));
    let of = run
        .as_ref()
        .and_then(|run| text(run, "conversationId"))
        .unwrap_or(origin.agent_id);
    Ok(Some((
        text_hash(&of)[..16].to_string(),
        name.unwrap_or_else(|| "Assist".to_string()),
    )))
}

/// What the agent of another program that signed in with `key` is known by for as long as it is connected: an OAuth client gets
/// another key each hour, all of one grant.
pub(crate) fn signed_in_with(facade: &moqui_core::entity::EntityFacade, key: Option<&str>) -> Result<String, Error> {
    let Some(key) = key else {
        return Ok(String::new());
    };
    let grant = facade
        .find("moqui.agent.AgentMcpOAuthGrant")?
        .eq("loginKey", Value::string(key))
        .select_field("mcpOAuthGrantId")
        .list()?;
    let grant = grant
        .iter()
        .find_map(|row| row.get("mcpOAuthGrantId").map(to_plain_string));
    Ok(grant.map_or_else(|| key.to_string(), |id| format!("grant:{id}")))
}

/// The agent at work on this thread edited the page of `key`, now `text`, for `user_id`, and by that the parts `changed`, or
/// says which section it works on. Nothing for a person's own request.
pub(crate) fn note(
    key: &str,
    user_id: &str,
    text: &str,
    changed: Option<&[String]>,
    working: Option<&Working>,
) -> Result<(), Refusal> {
    if let Some(working) = working {
        working.check(text)?;
    }
    if changed.is_none() && working.is_none() {
        return Ok(());
    }
    let first = changed.and_then(|changed| changed.first());
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some((agent_key, name)) = identity(&facade)? else {
        return Ok(());
    };
    let now = now_millis();
    let tx = facade.transactions_for(AGENT).map_err(Error::from)?;
    let (section, shown, edits, told) = tx
        .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            let find = facade.find(AGENT)?.eq("documentKey", Value::string(key));
            let known = find.eq("agentKey", Value::string(&agent_key)).for_update(true).one()?;
            let creating = known.is_none();
            let mut row = match known {
                Some(row) => row,
                None => {
                    let mut row = facade.make_value(AGENT)?;
                    row.set("documentKey", Value::string(key));
                    row.set("agentKey", Value::string(&agent_key));
                    row
                }
            };
            let had = Some(AgentHere::of(&row)).filter(|had| had.taken && had.until > now);
            let held = row
                .get("takenMinutes")
                .map(to_plain_string)
                .and_then(|text| text.parse().ok());
            let (section, minutes) = match working {
                Some(working) if working.section.trim().is_empty() => (first.cloned(), None),
                Some(working) => (
                    page::section_name(text, &working.section),
                    Some(working.minutes.unwrap_or(TAKEN_FOR).clamp(1, TAKEN_MOST)),
                ),
                // the section it said stays its own, for as long again
                None => match &had {
                    Some(had) => (Some(had.section.clone()), held),
                    None => (first.cloned(), None),
                },
            };
            let span = minutes.map_or(SEEN_FOR, |minutes: i64| minutes * MINUTE);
            // one that is done and wrote nothing is gone at once
            let until = if minutes.is_none() && changed.is_none() {
                now
            } else {
                now + span
            };
            for old in facade.find(AGENT)?.eq("documentKey", Value::string(key)).list()?.iter() {
                if millis(old, "thruDate") < now - HOUR {
                    old.delete(&facade)?;
                }
            }
            let told = minutes.is_some() && had.map(|had| had.section) != section;
            for (field, value) in [
                ("userId", Value::string(user_id)),
                ("agentName", Value::string(name.chars().take(60).collect::<String>())),
                (
                    "sectionHeading",
                    section.map_or(Value::Null, |name| {
                        Value::string(name.chars().take(250).collect::<String>())
                    }),
                ),
                ("takenMinutes", minutes.map_or(Value::Null, Value::I64)),
                (
                    "lastEditDate",
                    if changed.is_none() {
                        row.get("lastEditDate").cloned().unwrap_or(Value::Null)
                    } else {
                        instant(now)
                    },
                ),
                ("thruDate", instant(until)),
            ] {
                row.set(field, value);
            }
            if creating {
                row.create(&facade)?;
            } else {
                row.update(&facade)?;
            }
            let edits = millis(&row, "lastEditDate") + SEEN_FOR - now;
            Ok((
                AgentHere::of(&row).section,
                until - now,
                edits.clamp(0, until - now),
                told,
            ))
        })
        .map_err(Error::from)?;
    let part = &text_hash(&section)[..8];
    moqui_core::watch::agent_at(&facade, key, (&agent_key, part), (shown, edits));
    if told {
        tell_watches(key, user_id);
    }
    Ok(())
}

/// The agents at the pages of `keys` now, by the page, in the order of their keys.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn at<'a>(keys: impl IntoIterator<Item = &'a str>) -> Result<BTreeMap<String, Vec<AgentHere>>, Error> {
    let mut out: BTreeMap<String, Vec<AgentHere>> = BTreeMap::new();
    let keys: Vec<Value> = keys
        .into_iter()
        .filter(|key| key.starts_with("WikiPage:"))
        .map(Value::string)
        .collect();
    if keys.is_empty() {
        return Ok(out);
    }
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let now = now_millis();
    for chunk in keys.chunks(REFRESH_CHUNK) {
        let rows = facade
            .find(AGENT)?
            .condition(Condition::is_in("documentKey", chunk.to_vec()))
            .list()?;
        for row in rows.iter() {
            let one = AgentHere::of(row);
            if one.until > now {
                out.entry(one.document_key.clone()).or_default().push(one);
            }
        }
    }
    for list in out.values_mut() {
        list.sort_by(|a, b| a.agent_key.cmp(&b.agent_key));
    }
    Ok(out)
}

/// The agent key of the agent this thread works for, by which it finds itself among those of [`at`].
///
/// # Errors
///
/// When its run cannot be read.
pub fn own_key() -> Result<Option<String>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    Ok(identity(&entity()?)?.map(|(key, _)| key))
}
