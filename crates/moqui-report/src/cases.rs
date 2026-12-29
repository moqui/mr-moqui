//! The cases business dataset (docs/tools/Monitoring.md, Cases; process mining with no table of its own). Its document
//! `MoquiCaseEvents` is the `statusId` rows of `moqui.entity.EntityAuditLog`, fed by the `MoquiCases` feed, whose receive
//! service here is the business dataset's indexer: `index#BusinessDataset` of the `cases` dataset rebuilds the feed's
//! document, and each batch is completed before it is indexed. Only the entities of `<telemetry><cases>` are kept, and
//! nothing with `enabled` false. For each change of a case it adds what the audit row does not say alone:
//!
//! | Field | From |
//! |---|---|
//! | `activity` | `fromStatusId→toStatusId` |
//! | `startDate`, `waitMs` | the case's change before, and the time since it |
//! | `allowed` | a `moqui.basic.StatusFlowTransition` from the old status to the new one (a first status is allowed) |
//! | `loop` | the case was in the new status before |
//! | `actorRole` | the primary user group of who made the change: never the user |
//! | `actorKey` | a keyed digest of who made the change, which only counts the people of a group ([`actor_key`]) |
//!
//! Who reads it is the business dataset's: admitted (`moqui.report.BusinessDataset`), under its registered scope policy.

use super::{fail, input, output, Error, ExecutionContext, Parameters, ServiceInfo, Value};
use moqui_core::entity::EntityFacade;
use moqui_lib::node::MNode;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};

/// The document the cases dataset reads.
pub const DOCUMENT: &str = "MoquiCaseEvents";
const AUDIT: &str = "moqui.entity.EntityAuditLog";
const RECEIVE: &str = "org.moqui.search.SearchServices.index#DataDocuments";
/// The group every user is in, which says nothing of a role.
const ALL_USERS: &str = "ALL_USERS";

/// One `statusId` change of a case, from its audit row.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub id: String,
    pub from: String,
    pub to: String,
    pub at: i64,
    pub user: String,
}

/// What the index adds to a change.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub id: String,
    pub activity: String,
    pub start: Option<i64>,
    pub wait_ms: Option<i64>,
    pub allowed: bool,
    pub looped: bool,
    pub actor_role: String,
    pub user: String,
}

/// The events of one case's changes, oldest first: each with its wait since the change before, whether the status
/// flow allows it, whether the case was in its new status before, and its actor's role by `role`.
pub fn case_events(
    history: &[Change],
    transitions: &BTreeSet<(String, String)>,
    role: &dyn Fn(&str) -> String,
) -> Vec<Event> {
    let mut changes = history.to_vec();
    changes.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut previous: Option<i64> = None;
    let mut out = Vec::with_capacity(changes.len());
    for change in &changes {
        if !change.from.is_empty() {
            seen.insert(change.from.clone());
        }
        out.push(Event {
            id: change.id.clone(),
            activity: format!("{}→{}", change.from, change.to),
            start: previous,
            wait_ms: previous.map(|start| (change.at - start).max(0)),
            allowed: change.from.is_empty() || transitions.contains(&(change.from.clone(), change.to.clone())),
            looped: seen.contains(&change.to),
            actor_role: if change.user.is_empty() {
                String::new()
            } else {
                role(&change.user)
            },
            user: change.user.clone(),
        });
        seen.insert(change.to.clone());
        previous = Some(change.at);
    }
    out
}

/// The case entities of the running conf, when the dataset is on: `<telemetry><cases enabled><case entity key>`.
pub fn case_entities(conf: &str) -> Option<BTreeSet<String>> {
    let root = MNode::parse_shared("cases-conf", conf).ok()?;
    let cases = root.first_named("telemetry")?.first_named("cases")?;
    if cases.attribute("enabled").is_none_or(|value| value.trim() != "true") {
        return None;
    }
    Some(
        cases
            .named_iter("case")
            .filter_map(|case| case.attribute("entity").map(|name| name.trim().to_string()))
            .filter(|name| !name.is_empty())
            .collect(),
    )
}

/// The purpose keys and the label of the key [`actor_key`] digests with.
const ACTOR_KEYS: &str = moqui_core::seal::keyring::SERVER_GRANT;
const ACTOR_LABEL: &str = "moqui case actor v1";

/// What the index has of who made a change: the HMAC-SHA256 of the user id, the same for each change of a person and not to
/// be told back to the user without the server's key. After that key is rotated, index the dataset again.
fn actor_key(key: &[u8], user: &str) -> Result<String, Error> {
    use hmac::{KeyInit as _, Mac as _};
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).map_err(fail)?;
    mac.update(user.as_bytes());
    Ok(moqui_lib::codec::hex_encode(&mac.finalize().into_bytes()[..16]))
}

fn text(row: &moqui_core::entity::EntityValue, name: &str) -> String {
    row.get(name)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn millis(value: Option<&Value>) -> Option<i64> {
    value.and_then(moqui_core::user::value_millis)
}

/// A user's primary group: of their memberships in force now, the earliest, by group id between equals; the group of
/// every user is no role.
fn primary_group(entity: &EntityFacade, user: &str, now: i64) -> Result<String, Error> {
    let rows = entity
        .find("moqui.security.UserGroupMember")?
        .eq("userId", Value::string(user))
        .list()?;
    let mut groups: Vec<(i64, String)> = rows
        .values()
        .iter()
        .filter(|row| millis(row.get("fromDate")).is_none_or(|from| from <= now))
        .filter(|row| millis(row.get("thruDate")).is_none_or(|thru| thru > now))
        .map(|row| (millis(row.get("fromDate")).unwrap_or(0), text(row, "userGroupId")))
        .filter(|(_, group)| !group.is_empty() && group != ALL_USERS)
        .collect();
    groups.sort();
    Ok(groups.into_iter().next().map(|(_, group)| group).unwrap_or_default())
}

/// `receive#CaseEvents`, the `MoquiCases` feed's receive service: the documents of the configured case entities,
/// each completed from its case's whole status history, are indexed; the others, and all with the dataset off, are
/// dropped.
pub fn receive_case_events(
    ec: &ExecutionContext,
    _: &ServiceInfo<'_>,
    params: &Parameters,
) -> Result<Parameters, Error> {
    let options = input(params);
    let Some(entities) = case_entities(&ec.factory().conf_text()) else {
        return Ok(output(
            json!({"documentsIndexed": 0, "skipped": "the cases dataset is off"}),
        ));
    };
    // the framework's own read of the audit log, the flows and the memberships, called by the feed for the steward
    let _authz = ec.disable_authz();
    let entity = ec.factory().entity().ok_or_else(|| fail("no entity facade"))?;
    let search = moqui_core::search::current()?;
    search.ensure_index(DOCUMENT)?;
    let documents: Vec<serde_json::Map<String, Json>> = options["documentList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|document| document.as_object().cloned())
        .filter(|document| {
            document["caseType"]
                .as_str()
                .is_some_and(|name| entities.contains(name))
        })
        .collect();
    if documents.is_empty() {
        return Ok(output(json!({"documentsIndexed": 0})));
    }
    let transitions: BTreeSet<(String, String)> = entity
        .find("moqui.basic.StatusFlowTransition")?
        .list()?
        .values()
        .iter()
        .map(|row| (text(row, "statusId"), text(row, "toStatusId")))
        .collect();
    let now = ec.effective_time().unwrap_or_else(moqui_core::user::now_millis);
    let mut roles: BTreeMap<String, String> = BTreeMap::new();
    let mut events: BTreeMap<String, Event> = BTreeMap::new();
    let cases: BTreeSet<(String, String)> = documents
        .iter()
        .map(|document| {
            (
                document["caseType"].as_str().unwrap_or_default().to_string(),
                document["caseId"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    for (case_type, case_id) in &cases {
        let history: Vec<Change> = entity
            .find(AUDIT)?
            .eq("changedEntityName", Value::string(case_type))
            .eq("changedFieldName", Value::string("statusId"))
            .eq("pkPrimaryValue", Value::string(case_id))
            .list()?
            .values()
            .iter()
            .map(|row| Change {
                id: text(row, "auditHistorySeqId"),
                from: text(row, "oldValueText"),
                to: text(row, "newValueText"),
                at: millis(row.get("changedDate")).unwrap_or(0),
                user: text(row, "changedByUserId"),
            })
            .collect();
        for user in history.iter().map(|change| change.user.clone()) {
            if !user.is_empty() && !roles.contains_key(&user) {
                let role = primary_group(&entity, &user, now)?;
                roles.insert(user, role);
            }
        }
        let role = |user: &str| roles.get(user).cloned().unwrap_or_default();
        for event in case_events(&history, &transitions, &role) {
            events.insert(event.id.clone(), event);
        }
    }
    // with no key nobody is counted, so every group of the dataset is a small one: better than a digest anybody can make
    let keys = moqui_core::user::purpose_keys(ACTOR_KEYS, ACTOR_LABEL)
        .map_err(|error| tracing::error!(%error, "no key for the actors of the cases: their groups count nobody"))
        .ok();
    let stamp = |at: Option<i64>| at.map_or(Json::Null, Json::from);
    let completed: Vec<Json> = documents
        .into_iter()
        .map(|mut document| {
            let id = document["auditHistorySeqId"].as_str().unwrap_or_default().to_string();
            if let Some(event) = events.get(&id) {
                document.insert("activity".into(), json!(event.activity));
                document.insert("startDate".into(), stamp(event.start));
                document.insert("waitMs".into(), stamp(event.wait_ms));
                document.insert("allowed".into(), json!(event.allowed));
                document.insert("loop".into(), json!(event.looped));
                document.insert("actorRole".into(), json!(event.actor_role));
                let actor = keys
                    .as_ref()
                    .filter(|_| !event.user.is_empty())
                    .and_then(|keys| actor_key(keys.signing_key(), &event.user).ok());
                document.insert("actorKey".into(), actor.map_or(Json::Null, Json::from));
            }
            Json::Object(document)
        })
        .collect();
    let mut parameters = Parameters::new();
    for key in ["dataFeedId", "feedStamp"] {
        if let Some(value) = params.get(key) {
            parameters.insert(key.into(), value.clone());
        }
    }
    parameters.insert(
        "documentList".into(),
        moqui_lib::json::from_json(&Json::Array(completed)),
    );
    moqui_core::service::call::sync_checked(RECEIVE, &parameters, &moqui_core::service::call::CallOptions::default())
        .map_err(fail)
}

#[cfg(test)]
#[path = "cases_tests.rs"]
mod tests;
