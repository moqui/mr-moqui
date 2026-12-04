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

//! One call log (plans/archive/Comms-Messaging2.md §3, One call log), pure: the phone's `CallLog.Calls` rows (the SIM's calls,
//! never sent to the server) merged with a page of the server's `find#Calls` (the provider number's calls and Moqui
//! calls), newest first, a page at a time by time.
//!
//! - **Paging** ([`merge`]): both sides give their rows before the page's `before` (the server by `beforeDate`), at most
//!   `limit` each. A side that gave `limit` rows may have more of the millisecond of its oldest (past its fetch), so the
//!   page keeps only rows newer than that and answers that millisecond plus one as the next `before`: those rows come
//!   again, all of them, in the next page. Of the rest it keeps the newest `limit` (and all of the oldest kept one's
//!   millisecond), the next `before` then that millisecond. None at the end of both logs.
//! - **People**: a call's key is `tel:` and its number (made E.164 by the phone; a provider call's number from the
//!   server's `otherNumberList`), so a provider call and a SIM call of one number are one person; else `user:` and the
//!   one other user of a Moqui call; else the call's own (`call:`, a group call). A number withheld is `private`.
//! - **Groups** ([`groups`]): calls in a row of one person are one row with their count and each call with its line.

use serde_json::{json, Value};

use crate::line::{Called, Line, Sim};

/// The most rows a page asks of each side.
pub const LIMIT_MAX: usize = 100;

/// The rows a page asks of each side when the page does not say.
pub const LIMIT_DEFAULT: usize = 30;

/// Where a call of the merged log came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The phone's `CallLog` (the SIM's calls).
    Phone,
    /// The server's `find#Calls` (the provider number's calls and Moqui calls).
    Server,
}

/// One call of the merged log.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub key: String,
    /// The other side's number (E.164 when the phone or the server made it so), or empty.
    pub number: String,
    /// The other user of a Moqui call, or empty.
    pub user_id: String,
    /// A name for the person: the phone's cached contact name, or the server's names; empty when none.
    pub name: String,
    /// When, ms since the epoch.
    pub time: i64,
    /// `in` or `out`.
    pub direction: &'static str,
    /// `answered`, `placed`, `missed`, `declined`, `blocked`, `voicemail`, `answeredElsewhere` or `ringing`.
    pub outcome: String,
    pub duration_seconds: i64,
    pub line: Option<Line>,
    pub source: Source,
    /// A missed call not seen yet (the phone's `NEW`, the server's `unseen`).
    pub unseen: bool,
    /// The server's call, for its link; empty for a phone call.
    pub call_session_id: String,
}

impl Call {
    fn to_json(&self) -> Value {
        json!({
            "time": self.time, "direction": self.direction, "outcome": self.outcome,
            "durationSeconds": self.duration_seconds, "line": self.line.as_ref().map(Line::to_json),
            "source": match self.source { Source::Phone => "phone", Source::Server => "server" },
            "unseen": self.unseen,
            "callSessionId": if self.call_session_id.is_empty() { Value::Null } else { json!(self.call_session_id) },
        })
    }
}

/// `number` as the log keys it: `+` and its digits when it starts with `+` (or `00`), else its digits; empty for none.
#[must_use]
pub fn plain_number(number: &str) -> String {
    let number = number.trim();
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return String::new();
    }
    if number.starts_with('+') {
        format!("+{digits}")
    } else if let Some(rest) = digits.strip_prefix("00").filter(|rest| !rest.is_empty()) {
        format!("+{rest}")
    } else {
        digits
    }
}

/// The key of a number (`tel:+1555...`), or `private` for none.
#[must_use]
pub fn number_key(number: &str) -> String {
    let plain = plain_number(number);
    if plain.is_empty() {
        "private".to_string()
    } else {
        format!("tel:{plain}")
    }
}

fn text(value: &Value, name: &str, max: usize) -> String {
    value
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(max)
        .collect()
}

fn strings(value: &Value, name: &str) -> Vec<String> {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|item| !item.is_empty())
                .map(|item| item.chars().take(64).collect())
                .collect()
        })
        .unwrap_or_default()
}

/// The SIM line of a call log row's `PHONE_ACCOUNT_ID`: the SIM whose handle it is (or, on some phones, whose
/// subscription id it is); with one SIM and no account, that SIM; else none.
fn sim_line(account_id: &str, sims: &[Sim]) -> Option<Line> {
    let sim = sims
        .iter()
        .find(|sim| !account_id.is_empty() && (sim.handle == account_id || sim.sub_id.to_string() == account_id))
        .or_else(|| (account_id.is_empty() && sims.len() == 1).then(|| &sims[0]))?;
    Some(Line::Sim(sim.sub_id))
}

/// A row of the phone's call log (`SimCalls.log`: `{id, number, date, duration, type, accountId, new, name}`, `type`
/// one of `in`, `out`, `missed`, `rejected`, `blocked`, `voicemail`, `elsewhere`); none for one without a time.
#[must_use]
pub fn phone_call(row: &Value, sims: &[Sim]) -> Option<Call> {
    let time = row.get("date")?.as_i64()?;
    let number = plain_number(&text(row, "number", 40));
    let (direction, outcome) = match row.get("type").and_then(Value::as_str).unwrap_or("") {
        "out" => ("out", "placed"),
        "missed" => ("in", "missed"),
        "rejected" => ("in", "declined"),
        "blocked" => ("in", "blocked"),
        "voicemail" => ("in", "voicemail"),
        "elsewhere" => ("in", "answeredElsewhere"),
        _ => ("in", "answered"),
    };
    Some(Call {
        key: number_key(&number),
        number,
        user_id: String::new(),
        name: text(row, "name", 100),
        time,
        direction,
        outcome: outcome.to_string(),
        duration_seconds: row.get("duration").and_then(Value::as_i64).unwrap_or(0).max(0),
        line: sim_line(&text(row, "accountId", 128), sims),
        source: Source::Phone,
        unseen: outcome == "missed" && row.get("new").and_then(Value::as_bool) == Some(true),
        call_session_id: String::new(),
    })
}

/// A row of the server's `find#Calls` (`{callSessionId, outcome, role, kind, startedDate, durationSeconds, unseen,
/// otherUserIdList, otherNames, otherNumberList}`); none for one without a time. A phone call is on one of the user's
/// numbers (which one the server does not say); any other is a Moqui call.
#[must_use]
pub fn server_call(row: &Value) -> Option<Call> {
    let time = row.get("startedDate")?.as_i64()?;
    let call_session_id = text(row, "callSessionId", 64);
    let numbers = strings(row, "otherNumberList");
    let users = strings(row, "otherUserIdList");
    let number = numbers.first().map(|number| plain_number(number)).unwrap_or_default();
    let (key, user_id) = if !number.is_empty() {
        (number_key(&number), String::new())
    } else if users.len() == 1 {
        (format!("user:{}", users[0]), users[0].clone())
    } else {
        (format!("call:{call_session_id}"), String::new())
    };
    let phone = row.get("kind").and_then(Value::as_str) == Some("phone") || !number.is_empty();
    let outcome = text(row, "outcome", 20);
    Some(Call {
        key,
        number,
        user_id,
        name: strings(row, "otherNames").join(", "),
        time,
        direction: if row.get("role").and_then(Value::as_str) == Some("caller") {
            "out"
        } else {
            "in"
        },
        outcome: if outcome.is_empty() {
            "answered".to_string()
        } else {
            outcome
        },
        duration_seconds: row.get("durationSeconds").and_then(Value::as_i64).unwrap_or(0).max(0),
        line: Some(if phone { Line::Number(None) } else { Line::Moqui }),
        source: Source::Server,
        unseen: row.get("unseen").and_then(Value::as_bool) == Some(true),
        call_session_id,
    })
}

/// A page of the merged log.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// Newest first.
    pub calls: Vec<Call>,
    /// The next page's `before`: the oldest call kept; none at the end of both logs.
    pub before: Option<i64>,
}

/// The page `limit` (1 to [`LIMIT_MAX`], else [`LIMIT_DEFAULT`]).
#[must_use]
pub fn limit_of(limit: Option<i64>) -> usize {
    limit
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| (1..=LIMIT_MAX).contains(limit))
        .unwrap_or(LIMIT_DEFAULT)
}

/// The merged page of the server's rows (`server`, its `find#Calls` page before `before`) and the phone's (`phone`,
/// its `CallLog` rows before the same time), each side at most `limit` rows: see the module's paging.
#[must_use]
pub fn merge(server: &[Value], phone: &[Value], sims: &[Sim], before: Option<i64>, limit: usize) -> Merged {
    let limit = limit.clamp(1, LIMIT_MAX);
    let earlier = |call: &Call| before.is_none_or(|before| call.time < before);
    let mut calls: Vec<Call> = server
        .iter()
        .take(LIMIT_MAX)
        .filter_map(server_call)
        .chain(phone.iter().take(LIMIT_MAX).filter_map(|row| phone_call(row, sims)))
        .filter(earlier)
        .collect();
    // newest first; of one millisecond the server's first, then as they came
    calls.sort_by_key(|call| std::cmp::Reverse(call.time));
    // the oldest millisecond of a side that was full: its rows of that millisecond may go on past its fetch
    let oldest = |rows: Vec<i64>| (rows.len() >= limit).then(|| rows.into_iter().min()).flatten();
    let server_times: Vec<i64> = calls
        .iter()
        .filter(|c| c.source == Source::Server)
        .map(|c| c.time)
        .collect();
    let phone_times: Vec<i64> = calls
        .iter()
        .filter(|c| c.source == Source::Phone)
        .map(|c| c.time)
        .collect();
    let bound = [oldest(server_times), oldest(phone_times)].into_iter().flatten().max();
    let newer = calls
        .iter()
        .filter(|call| bound.is_none_or(|bound| call.time > bound))
        .count();
    if newer > limit {
        // the newest limit, with all of the oldest kept one's millisecond (complete: it is newer than any bound)
        let at = calls[limit - 1].time;
        calls.retain(|call| call.time >= at);
        return Merged {
            calls,
            before: Some(at),
        };
    }
    match bound {
        None => Merged { calls, before: None },
        // a full side's oldest millisecond comes again, all of it, in the next page
        Some(bound) if newer > 0 => {
            calls.retain(|call| call.time > bound);
            Merged {
                calls,
                before: Some(bound + 1),
            }
        }
        // more rows of one millisecond than a page: kept as they came, the page moving on past them
        Some(bound) => {
            calls.retain(|call| call.time == bound);
            Merged {
                calls,
                before: Some(bound),
            }
        }
    }
}

/// What the line's default reads of the merged calls.
#[must_use]
pub fn called(calls: &[Call]) -> Vec<Called> {
    calls
        .iter()
        .map(|call| Called {
            key: call.key.clone(),
            line: call.line.clone(),
        })
        .collect()
}

/// The page's rows: calls in a row of one person as one, newest first, with `count` and each call (`calls`, with its
/// line). `private` calls group as well.
#[must_use]
pub fn groups(calls: &[Call]) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    let mut at = 0;
    while at < calls.len() {
        let first = &calls[at];
        let mut end = at + 1;
        while end < calls.len() && calls[end].key == first.key {
            end += 1;
        }
        let run = &calls[at..end];
        let name = run
            .iter()
            .map(|call| call.name.as_str())
            .find(|name| !name.is_empty())
            .unwrap_or("");
        rows.push(json!({
            "key": first.key, "number": first.number,
            "userId": if first.user_id.is_empty() { Value::Null } else { json!(first.user_id) },
            "name": name, "time": first.time, "direction": first.direction, "outcome": first.outcome,
            "durationSeconds": first.duration_seconds, "line": first.line.as_ref().map(Line::to_json),
            "unseen": run.iter().any(|call| call.unseen), "count": run.len(),
            "calls": run.iter().map(Call::to_json).collect::<Vec<_>>(),
        }));
        at = end;
    }
    rows
}
