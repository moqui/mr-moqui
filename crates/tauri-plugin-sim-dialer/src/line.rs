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

//! The line a call goes on (plans/archive/Comms-Messaging2.md §3, The Dialer and the line), pure: the lines the Dialer offers
//! (each SIM, each of the user's numbers on the provider, and a Moqui call only when the person picked is a user: chat
//! never links a typed number to a user) and the default among them, worked out from the merged call log and kept
//! nowhere: the line of the latest call with that person, else of the user's latest call, else the first SIM.
//!
//! A line as JSON: `{kind: "sim", subId}`, `{kind: "number", number}` (one of the user's numbers; `number` null for a
//! server call that did not say which) or `{kind: "moqui"}`.

use serde_json::{json, Value};

/// One SIM of the phone, as `SimCalls.lines` reads it (`TelecomManager.getCallCapablePhoneAccounts` and the
/// subscriptions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sim {
    /// The subscription id (`SubscriptionManager`).
    pub sub_id: i64,
    /// The slot, from 1 (shown as "SIM 1").
    pub slot: i64,
    /// The carrier's name, or empty.
    pub carrier: String,
    /// The SIM's own number when it reports one, or empty.
    pub number: String,
    /// The SIM's country (ISO 3166 alpha-2, lowercase), or empty.
    pub country_iso: String,
    /// Its `PhoneAccountHandle`'s id, which the call log's `PHONE_ACCOUNT_ID` names.
    pub handle: String,
}

impl Sim {
    /// A SIM of `SimCalls.lines`' JSON; none for one without a subscription id.
    #[must_use]
    pub fn of(value: &Value) -> Option<Self> {
        let text = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(64)
                .collect::<String>()
        };
        Some(Self {
            sub_id: value.get("subId")?.as_i64()?,
            slot: value.get("slot").and_then(Value::as_i64).unwrap_or(0),
            carrier: text("carrier"),
            number: text("number"),
            country_iso: text("countryIso"),
            handle: text("handle"),
        })
    }

    /// The SIMs of a JSON array, by slot.
    #[must_use]
    pub fn list_of(value: &Value) -> Vec<Self> {
        let mut sims: Vec<Self> = value
            .as_array()
            .map(|list| list.iter().filter_map(Self::of).collect())
            .unwrap_or_default();
        sims.sort_by_key(|sim| (sim.slot, sim.sub_id));
        sims
    }

    /// As the page sees it (`sim_lines`).
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "subId": self.sub_id, "slot": self.slot, "carrier": self.carrier, "number": self.number,
            "countryIso": self.country_iso, "handle": self.handle })
    }
}

/// A line a call goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A SIM, by its subscription id.
    Sim(i64),
    /// One of the user's numbers on the provider (`place#PhoneCall`); `None` for a server call that did not say which.
    Number(Option<String>),
    /// A Moqui call to a user.
    Moqui,
}

impl Line {
    /// The line of its JSON; none for one that is not one.
    #[must_use]
    pub fn of(value: &Value) -> Option<Self> {
        match value.get("kind")?.as_str()? {
            "sim" => value.get("subId")?.as_i64().map(Line::Sim),
            "number" => match value.get("number") {
                None | Some(Value::Null) => Some(Line::Number(None)),
                Some(Value::String(number)) if !number.is_empty() && number.len() <= 32 => {
                    Some(Line::Number(Some(number.clone())))
                }
                Some(_) => None,
            },
            "moqui" => Some(Line::Moqui),
            _ => None,
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Line::Sim(sub_id) => json!({ "kind": "sim", "subId": sub_id }),
            Line::Number(number) => json!({ "kind": "number", "number": number }),
            Line::Moqui => json!({ "kind": "moqui" }),
        }
    }

    /// The offered line this one is: itself, or for a number not said, the first of the user's numbers offered.
    fn among(&self, offered: &[Line]) -> Option<Line> {
        match self {
            Line::Number(None) => offered
                .iter()
                .find(|line| matches!(line, Line::Number(Some(_))))
                .cloned(),
            line => offered.contains(line).then(|| line.clone()),
        }
    }
}

/// The lines the Dialer offers: each SIM (by slot), each of the user's numbers (`callerIdList`), and a Moqui call only
/// when the person picked is a user (`picked_user`); never one for a typed number.
#[must_use]
pub fn offered(sims: &[Sim], numbers: &[String], picked_user: Option<&str>) -> Vec<Line> {
    let mut lines: Vec<Line> = sims.iter().map(|sim| Line::Sim(sim.sub_id)).collect();
    for number in numbers {
        let line = Line::Number(Some(number.clone()));
        if !number.is_empty() && !lines.contains(&line) {
            lines.push(line);
        }
    }
    if picked_user.is_some_and(|user| !user.is_empty()) {
        lines.push(Line::Moqui);
    }
    lines
}

/// A call of the merged log as the default reads it: its person's key and its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Called {
    pub key: String,
    pub line: Option<Line>,
}

/// The default line among `offered` for a call to the person known by any of `keys` (`tel:+1...`, `user:...`), from the
/// merged log `log` (newest first): the line of the latest call with that person, else of the user's latest call whose
/// line is offered, else the first SIM, else the first line offered; none when nothing is offered.
#[must_use]
pub fn default_line(log: &[Called], keys: &[String], offered: &[Line]) -> Option<Line> {
    let person = log
        .iter()
        .filter(|called| keys.contains(&called.key))
        .find_map(|called| called.line.as_ref().and_then(|line| line.among(offered)));
    person
        .or_else(|| {
            log.iter()
                .find_map(|called| called.line.as_ref().and_then(|line| line.among(offered)))
        })
        .or_else(|| offered.iter().find(|line| matches!(line, Line::Sim(_))).cloned())
        .or_else(|| offered.first().cloned())
}
