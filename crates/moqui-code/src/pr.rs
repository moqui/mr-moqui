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

//! Pull request links and watches (plan 08 §8). A target is normalized to host, owner, repository and number, so
//! equivalent URLs give one link. A watch belongs to one thread and link, and only a top-level thread can hold one.
//! [`observe`] takes one host read (made by the SCM broker effect) and decides if the thread wakes.
//!
//! | Rule | Why |
//! |---|---|
//! | A link is never deleted; unlink sets `dismissedDate` | The link list and the change feed stay replayable |
//! | Unlink ends the watch in the same transaction | A late wake cannot reopen it |
//! | A batch link checks every target before it writes | A bad target writes nothing |
//! | The first read after arming only sets the baseline | Arming never wakes the thread |
//! | A wake needs a new fingerprint (head, state, checks) | The same revision and reason wake once, across retries |
//! | `until=checks` ends after passed checks, merge or close | `until=merged` ends after merge or close |
//! | A read with no change (HTTP 304) only moves `lastPollDate` | It keeps the baseline and makes no wake |

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};
use sha2::Digest as _;

use crate::change::{self, ChangeSpec};
use crate::shell::CONVERSATION;
use crate::support::{in_tx, int_of, json_of, json_text, millis_of, stamp, text_of};

pub(crate) const LINK: &str = "moqui.agent.code.AgentConversationLink";
pub(crate) const WATCH: &str = "moqui.agent.code.AgentPrWatch";
/// The most links one batch takes.
pub const BATCH_MAX: usize = 32;
/// The most links a list page gives.
pub const PAGE_MAX: i64 = 100;

/// A normalized pull request target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `smithy` (primary, D5), `gitlab`, `forgejo`, `bitbucket` or `github` (read-only external reference).
    pub host_kind: String,
    pub host: String,
    pub owner: String,
    pub repository: String,
    pub number: i64,
}

impl Target {
    /// The canonical web URL.
    #[must_use]
    pub fn url(&self) -> String {
        let path = match self.host_kind.as_str() {
            "smithy" => "mr",
            "gitlab" => "-/merge_requests",
            "forgejo" => "pulls",
            "bitbucket" => "pull-requests",
            _ => "pull",
        };
        format!(
            "https://{}/{}/{}/{path}/{}",
            self.host, self.owner, self.repository, self.number
        )
    }

    /// The short key, such as `owner/repo#12`.
    #[must_use]
    pub fn display_key(&self) -> String {
        format!("{}/{}#{}", self.owner, self.repository, self.number)
    }
}

/// Why a PR call did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrRefusal {
    /// The text is not a PR URL or `owner/repo#N`.
    BadTarget(String),
    /// The thread has no live link to the target.
    NotLinked,
    /// The thread is a subagent or delegated child.
    NotTopLevel,
    /// The thread does not exist.
    NoThread,
    /// More than [`BATCH_MAX`] targets.
    TooMany,
}

impl PrRefusal {
    /// The error code clients get.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::BadTarget(_) => "BadTarget",
            Self::NotLinked => "NotLinked",
            Self::NotTopLevel => "NotTopLevel",
            Self::NoThread => "NotFound",
            Self::TooMany => "TooMany",
        }
    }
}

fn host_kind(host: &str) -> &'static str {
    if host.contains("smithy") || host.contains("moqui") {
        "smithy"
    } else if host == "github.com" || host.starts_with("github.") {
        "github"
    } else if host.contains("gitlab") {
        "gitlab"
    } else if host.contains("bitbucket") {
        "bitbucket"
    } else {
        "forgejo"
    }
}

/// Normalize a PR URL, or `owner/repo#N` on `default_host`.
///
/// # Errors
///
/// [`PrRefusal::BadTarget`] for any other text.
pub fn parse_target(text: &str, default_host: &str) -> Result<Target, PrRefusal> {
    let bad = || PrRefusal::BadTarget(text.chars().take(200).collect());
    let text = text.trim();
    if let Some((repo, number)) = text.split_once('#') {
        if !text.contains("://") {
            let (owner, repository) = repo.split_once('/').ok_or_else(bad)?;
            let number: i64 = number.parse().map_err(|_| bad())?;
            let host = default_host.to_ascii_lowercase();
            return finish(host_kind(&host), host, owner, repository, number).ok_or_else(bad);
        }
    }
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .ok_or_else(bad)?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next().ok_or_else(bad)?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let parts: Vec<&str> = parts.collect();
    // find the MR/PR marker; Smithy uses `mr`, GitLab groups can nest so the repo is the part before it
    let marker = parts
        .iter()
        .position(|p| matches!(*p, "mr" | "pull" | "pulls" | "pull-requests" | "merge_requests"))
        .ok_or_else(bad)?;
    let number: i64 = parts.get(marker + 1).ok_or_else(bad)?.parse().map_err(|_| bad())?;
    let path: Vec<&str> = parts[..marker].iter().copied().filter(|p| *p != "-").collect();
    if path.len() < 2 {
        return Err(bad());
    }
    let kind = match parts[marker] {
        "mr" => "smithy",
        "merge_requests" => "gitlab",
        "pull-requests" => "bitbucket",
        "pulls" => "forgejo",
        _ => host_kind(&host),
    };
    let (owner, repository) = (path[..path.len() - 1].join("/"), path[path.len() - 1]);
    finish(kind, host, &owner, repository, number).ok_or_else(bad)
}

fn finish(kind: &str, host: String, owner: &str, repository: &str, number: i64) -> Option<Target> {
    let repository = repository.strip_suffix(".git").unwrap_or(repository);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c));
    if number <= 0 || !ok(owner) || !ok(repository) || host.is_empty() {
        return None;
    }
    // GitHub names do not depend on case
    let (owner, repository) = if kind == "github" {
        (owner.to_ascii_lowercase(), repository.to_ascii_lowercase())
    } else {
        (owner.to_string(), repository.to_string())
    };
    Some(Target {
        host_kind: kind.to_string(),
        host,
        owner,
        repository,
        number,
    })
}

/// One link with its watch, as `list_thread_pull_requests` gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Linked {
    pub link_seq: i64,
    pub target: Target,
    /// `open`, `closed`, `merged` or `unknown` (no read yet).
    pub state: String,
    pub watch: Option<Json>,
}

fn target_of(row: &EntityValue) -> Target {
    Target {
        host_kind: text_of(row, "hostKindEnumId").unwrap_or_default(),
        host: text_of(row, "host").unwrap_or_default(),
        owner: text_of(row, "owner").unwrap_or_default(),
        repository: text_of(row, "repository").unwrap_or_default(),
        number: int_of(row, "number").unwrap_or_default(),
    }
}

fn state_of(row: &EntityValue) -> String {
    json_of(row, "snapshotJson")["state"]
        .as_str()
        .unwrap_or("unknown")
        .to_string()
}

fn links(facade: &EntityFacade, thread_id: &str, for_update: bool) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(LINK)?
        .eq("conversationId", Value::string(thread_id))
        .eq("linkKindEnumId", Value::string("AgclPr"))
        .order_by("linkSeq", false)
        .for_update(for_update)
        .disable_authz()
        .list()?
        .into_values())
}

fn find_link(facade: &EntityFacade, thread_id: &str, target: &Target) -> Result<Option<EntityValue>, Error> {
    Ok(links(facade, thread_id, true)?
        .into_iter()
        .find(|row| target_of(row) == *target))
}

fn live_link(facade: &EntityFacade, thread_id: &str, target: &Target) -> Result<Option<EntityValue>, Error> {
    Ok(find_link(facade, thread_id, target)?.filter(|row| millis_of(row, "dismissedDate").is_none()))
}

fn thread_row(facade: &EntityFacade, thread_id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(thread_id))
        .disable_authz()
        .one()
}

fn feed(facade: &EntityFacade, change_type: &str, thread_id: &str, payload: Json) -> Result<(), Error> {
    change::append(
        facade,
        &ChangeSpec {
            change_type: change_type.into(),
            conversation_id: Some(thread_id.into()),
            project_id: None,
            user_id: None,
            payload,
        },
    )?;
    Ok(())
}

fn link_payload(thread_id: &str, row: &EntityValue) -> Json {
    let target = target_of(row);
    json!({
        "threadId": thread_id,
        "linkSeq": int_of(row, "linkSeq"),
        "url": target.url(),
        "key": target.display_key(),
        "state": state_of(row),
        "dismissed": millis_of(row, "dismissedDate").is_some(),
    })
}

fn write_link(
    facade: &EntityFacade,
    thread_id: &str,
    target: &Target,
    source: &str,
    now: i64,
) -> Result<(i64, bool), Error> {
    if let Some(mut row) = find_link(facade, thread_id, target)? {
        let seq = int_of(&row, "linkSeq").unwrap_or_default();
        if millis_of(&row, "dismissedDate").is_none() {
            return Ok((seq, false));
        }
        row.set("dismissedDate", Value::Null);
        row.set("linkedDate", stamp(now));
        row.update(facade)?;
        feed(facade, "pr.link.updated", thread_id, link_payload(thread_id, &row))?;
        return Ok((seq, true));
    }
    let seq = links(facade, thread_id, false)?
        .iter()
        .filter_map(|row| int_of(row, "linkSeq"))
        .max()
        .unwrap_or_default()
        + 1;
    let mut row = facade.make_value(LINK)?;
    row.set("conversationId", Value::string(thread_id));
    row.set("linkSeq", Value::I64(seq));
    row.set("linkKindEnumId", Value::string("AgclPr"));
    row.set("sourceEnumId", Value::string(source));
    row.set("hostKindEnumId", Value::string(&target.host_kind));
    row.set("host", Value::string(&target.host));
    row.set("owner", Value::string(&target.owner));
    row.set("repository", Value::string(&target.repository));
    row.set("number", Value::I64(target.number));
    row.set("url", Value::string(target.url()));
    row.set("displayKey", Value::string(target.display_key()));
    row.set("linkedDate", stamp(now));
    row.create(facade)?;
    feed(facade, "pr.link.updated", thread_id, link_payload(thread_id, &row))?;
    Ok((seq, true))
}

/// Link each target to the thread. Every target is checked before the first write; an equivalent target gives the
/// link it already has. Returns each link number and whether this call made or revived it.
///
/// # Errors
///
/// A database error.
pub fn link(
    facade: &EntityFacade,
    thread_id: &str,
    targets: &[Target],
    source: &str,
    now: i64,
) -> Result<Result<Vec<(i64, bool)>, PrRefusal>, Error> {
    if targets.len() > BATCH_MAX {
        return Ok(Err(PrRefusal::TooMany));
    }
    in_tx(facade, LINK, || {
        if thread_row(facade, thread_id)?.is_none() {
            return Ok(Err(PrRefusal::NoThread));
        }
        let mut out = Vec::with_capacity(targets.len());
        for target in targets {
            out.push(write_link(facade, thread_id, target, source, now)?);
        }
        Ok(Ok(out))
    })
}

fn end_watch(facade: &EntityFacade, thread_id: &str, link_seq: i64, reason: &str, now: i64) -> Result<bool, Error> {
    let watch = facade
        .find(WATCH)?
        .eq("conversationId", Value::string(thread_id))
        .eq("linkSeq", Value::I64(link_seq))
        .for_update(true)
        .disable_authz()
        .one()?;
    let Some(mut watch) = watch.filter(|w| millis_of(w, "endedDate").is_none()) else {
        return Ok(false);
    };
    watch.set("endedDate", stamp(now));
    watch.set("endReason", Value::string(reason));
    watch.set("nextPollDate", Value::Null);
    watch.update(facade)?;
    feed(
        facade,
        "pr.watch.updated",
        thread_id,
        json!({"threadId": thread_id, "linkSeq": link_seq, "active": false, "endReason": reason}),
    )?;
    Ok(true)
}

/// Dismiss the links of the thread that match `pick`, and end their watches, in one transaction. Returns how many
/// links it dismissed.
fn unlink_where(
    facade: &EntityFacade,
    thread_id: &str,
    now: i64,
    pick: impl Fn(&EntityValue) -> bool,
) -> Result<usize, Error> {
    in_tx(facade, LINK, || {
        let mut count = 0;
        for mut row in links(facade, thread_id, true)? {
            if millis_of(&row, "dismissedDate").is_some() || !pick(&row) {
                continue;
            }
            let seq = int_of(&row, "linkSeq").unwrap_or_default();
            end_watch(facade, thread_id, seq, "unlinked", now)?;
            row.set("dismissedDate", stamp(now));
            row.update(facade)?;
            feed(facade, "pr.link.updated", thread_id, link_payload(thread_id, &row))?;
            count += 1;
        }
        Ok(count)
    })
}

/// Dismiss the link to `target` and end its watch.
///
/// # Errors
///
/// A database error.
pub fn unlink(facade: &EntityFacade, thread_id: &str, target: &Target, now: i64) -> Result<usize, Error> {
    unlink_where(facade, thread_id, now, |row| target_of(row) == *target)
}

/// Dismiss the links whose last read state is in `states` (`open`, `closed`, `merged`, `unknown`).
///
/// # Errors
///
/// A database error.
pub fn unlink_states(facade: &EntityFacade, thread_id: &str, states: &[&str], now: i64) -> Result<usize, Error> {
    unlink_where(facade, thread_id, now, |row| states.contains(&state_of(row).as_str()))
}

fn watch_json(row: &EntityValue) -> Json {
    json!({
        "until": text_of(row, "untilEnumId"),
        "active": millis_of(row, "endedDate").is_none(),
        "wakes": int_of(row, "wakes").unwrap_or_default(),
        "awaitingBaseline": text_of(row, "awaitingBaseline").as_deref() == Some("Y"),
        "checksPending": text_of(row, "checksPending").as_deref() == Some("Y"),
        "endReason": text_of(row, "endReason"),
    })
}

/// The thread's live links in link order, after `after`, filtered by state when `states` is not empty.
///
/// # Errors
///
/// A database error.
pub fn list(
    facade: &EntityFacade,
    thread_id: &str,
    states: &[&str],
    after: i64,
    limit: i64,
) -> Result<(Vec<Linked>, Option<i64>), Error> {
    let limit = usize::try_from(limit.clamp(1, PAGE_MAX)).unwrap_or(1);
    let mut out = Vec::new();
    let mut next = None;
    for row in links(facade, thread_id, false)? {
        let seq = int_of(&row, "linkSeq").unwrap_or_default();
        let state = state_of(&row);
        if seq <= after || millis_of(&row, "dismissedDate").is_some() {
            continue;
        }
        if !states.is_empty() && !states.contains(&state.as_str()) {
            continue;
        }
        if out.len() == limit {
            next = out.last().map(|l: &Linked| l.link_seq);
            break;
        }
        let watch = facade
            .find(WATCH)?
            .eq("conversationId", Value::string(thread_id))
            .eq("linkSeq", Value::I64(seq))
            .disable_authz()
            .one()?
            .map(|w| watch_json(&w));
        out.push(Linked {
            link_seq: seq,
            target: target_of(&row),
            state,
            watch,
        });
    }
    Ok((out, next))
}

/// What a watch waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    Checks,
    Merged,
}

impl Until {
    fn enum_id(self) -> &'static str {
        match self {
            Self::Checks => "checks",
            Self::Merged => "merged",
        }
    }
}

/// Arm (or re-arm) the watch on the thread's link to `target`. The link is made when it is missing. A watch keeps its
/// counters when it is armed again, so it survives pushes and retries.
///
/// # Errors
///
/// A database error.
pub fn watch(
    facade: &EntityFacade,
    thread_id: &str,
    target: &Target,
    until: Until,
    now: i64,
) -> Result<Result<i64, PrRefusal>, Error> {
    in_tx(facade, LINK, || {
        let Some(thread) = thread_row(facade, thread_id)? else {
            return Ok(Err(PrRefusal::NoThread));
        };
        if text_of(&thread, "parentConversationId").is_some() {
            return Ok(Err(PrRefusal::NotTopLevel));
        }
        let (seq, _) = write_link(facade, thread_id, target, "agent", now)?;
        let found = facade
            .find(WATCH)?
            .eq("conversationId", Value::string(thread_id))
            .eq("linkSeq", Value::I64(seq))
            .for_update(true)
            .disable_authz()
            .one()?;
        let mut row = match found {
            Some(row) => row,
            None => {
                let mut row = facade.make_value(WATCH)?;
                row.set("conversationId", Value::string(thread_id));
                row.set("linkSeq", Value::I64(seq));
                row.set("wakes", Value::I64(0));
                row.set("commentOnlyWakes", Value::I64(0));
                row.set("failedReads", Value::I64(0));
                row.create(facade)?;
                row
            }
        };
        let fresh = millis_of(&row, "endedDate").is_some() || text_of(&row, "fingerprint").is_none();
        row.set("untilEnumId", Value::string(until.enum_id()));
        row.set("endedDate", Value::Null);
        row.set("endReason", Value::Null);
        if fresh {
            row.set("awaitingBaseline", Value::string("Y"));
        }
        row.set("nextPollDate", stamp(now));
        row.update(facade)?;
        let mut payload = watch_json(&row);
        payload["threadId"] = json!(thread_id);
        payload["linkSeq"] = json!(seq);
        feed(facade, "pr.watch.updated", thread_id, payload)?;
        Ok(Ok(seq))
    })
}

/// End the watch on the thread's link to `target`. The link stays.
///
/// # Errors
///
/// A database error.
pub fn unwatch(
    facade: &EntityFacade,
    thread_id: &str,
    target: &Target,
    now: i64,
) -> Result<Result<bool, PrRefusal>, Error> {
    in_tx(facade, LINK, || {
        let Some(row) = live_link(facade, thread_id, target)? else {
            return Ok(Err(PrRefusal::NotLinked));
        };
        let seq = int_of(&row, "linkSeq").unwrap_or_default();
        Ok(Ok(end_watch(facade, thread_id, seq, "stopped", now)?))
    })
}

/// End every active watch of the thread (settle, archive or stop). The links stay. Returns how many ended.
///
/// # Errors
///
/// A database error.
pub fn end_all(facade: &EntityFacade, thread_id: &str, reason: &str, now: i64) -> Result<usize, Error> {
    in_tx(facade, LINK, || {
        let mut count = 0;
        for row in links(facade, thread_id, false)? {
            let seq = int_of(&row, "linkSeq").unwrap_or_default();
            if end_watch(facade, thread_id, seq, reason, now)? {
                count += 1;
            }
        }
        Ok(count)
    })
}

/// True while the thread has an active watch, which holds auto-settle.
///
/// # Errors
///
/// A database error.
pub fn holds_settle(facade: &EntityFacade, thread_id: &str) -> Result<bool, Error> {
    Ok(facade
        .find(WATCH)?
        .eq("conversationId", Value::string(thread_id))
        .condition(Condition::is_null("endedDate"))
        .limit(1)
        .disable_authz()
        .one()?
        .is_some())
}

/// The state of the checks in one host read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    None,
    Pending,
    Passed,
    Failed,
}

/// One host read of a PR, from the SCM broker effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub head_sha: String,
    /// `open`, `closed` or `merged`.
    pub state: String,
    pub checks: Checks,
    pub title: String,
}

/// Why a thread wakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    ChecksFailed,
    ChecksPassed,
    Merged,
    Closed,
}

impl Wake {
    /// The wake reason clients see.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::ChecksFailed => "checks-failed",
            Self::ChecksPassed => "checks-passed",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

fn fingerprint(read: &Read) -> String {
    let checks = match read.checks {
        Checks::None => "none",
        Checks::Pending => "pending",
        Checks::Passed => "passed",
        Checks::Failed => "failed",
    };
    let text = format!("{}\n{}\n{checks}", read.head_sha, read.state);
    moqui_lib::codec::hex_encode(&sha2::Sha256::digest(text.as_bytes()))
}

/// Apply one host read to the watch on link `link_seq`. `None` = no read change (HTTP 304). Returns the wake, if the
/// thread must wake. An ended watch never wakes.
///
/// # Errors
///
/// A database error.
pub fn observe(
    facade: &EntityFacade,
    thread_id: &str,
    link_seq: i64,
    read: Option<&Read>,
    now: i64,
) -> Result<Option<Wake>, Error> {
    in_tx(facade, LINK, || {
        let watch = facade
            .find(WATCH)?
            .eq("conversationId", Value::string(thread_id))
            .eq("linkSeq", Value::I64(link_seq))
            .for_update(true)
            .disable_authz()
            .one()?;
        let Some(mut watch) = watch.filter(|w| millis_of(w, "endedDate").is_none()) else {
            return Ok(None);
        };
        watch.set("lastPollDate", stamp(now));
        watch.set("failedReads", Value::I64(0));
        let Some(read) = read else {
            watch.update(facade)?;
            return Ok(None);
        };
        let link = facade
            .find(LINK)?
            .eq("conversationId", Value::string(thread_id))
            .eq("linkSeq", Value::I64(link_seq))
            .for_update(true)
            .disable_authz()
            .one()?;
        if let Some(mut link) = link {
            link.set(
                "snapshotJson",
                Value::string(json_text(&json!({"state": read.state, "headSha": read.head_sha}))),
            );
            link.set("title", Value::string(&read.title));
            link.set("syncedDate", stamp(now));
            link.update(facade)?;
        }
        let print = fingerprint(read);
        let baseline = text_of(&watch, "awaitingBaseline").as_deref() == Some("Y");
        let same = text_of(&watch, "fingerprint").as_deref() == Some(print.as_str());
        watch.set("fingerprint", Value::string(&print));
        watch.set("awaitingBaseline", Value::string("N"));
        let pending = read.checks == Checks::Pending;
        if pending && text_of(&watch, "checksPending").as_deref() != Some("Y") {
            watch.set("checksAwaitedSince", stamp(now));
        }
        watch.set("checksPending", Value::string(if pending { "Y" } else { "N" }));
        let until = text_of(&watch, "untilEnumId").unwrap_or_default();
        let wake = if baseline || same {
            None
        } else {
            match (read.state.as_str(), read.checks) {
                ("merged", _) => Some(Wake::Merged),
                ("closed", _) => Some(Wake::Closed),
                (_, Checks::Failed) => Some(Wake::ChecksFailed),
                (_, Checks::Passed) if until == "checks" => Some(Wake::ChecksPassed),
                _ => None,
            }
        };
        let Some(wake) = wake else {
            watch.update(facade)?;
            return Ok(None);
        };
        watch.set("wakes", Value::I64(int_of(&watch, "wakes").unwrap_or_default() + 1));
        let ends = matches!(wake, Wake::Merged | Wake::Closed) || (wake == Wake::ChecksPassed && until == "checks");
        watch.update(facade)?;
        feed(
            facade,
            "background.updated",
            thread_id,
            json!({"threadId": thread_id, "linkSeq": link_seq, "kind": "pr-watch", "reason": wake.reason()}),
        )?;
        if ends {
            end_watch(facade, thread_id, link_seq, wake.reason(), now)?;
        }
        Ok(Some(wake))
    })
}

#[cfg(test)]
#[path = "pr_tests.rs"]
mod tests;
