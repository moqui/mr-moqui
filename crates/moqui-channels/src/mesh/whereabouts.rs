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

//! The server's local addresses sent unasked to its users' app radios when they change (plans/archive/Chat-Mesh.md
//! §4.8, CM15): the mesh carries the pointer, the network the data, and the app checks its pin on use.
//!
//! - **What is watched**: the addresses the apps' LAN path announces (`client_lan`, the host's `lan/addresses.rs`), the
//!   `where` answer's text ([`moqui_core::service::mesh_admin::where_text`]), read at each refresh of the radio's session
//!   (every minute) and compared with the last; nothing is sent while none is published.
//! - **To whom**: the registered addresses linked through this radio's bridge that are an app's radio, the only radios
//!   that read the line: an address an app linked (`ChatAddress.appLinkedDate`, set when it asked for its command key at
//!   linking, given or not) or one that holds a command key (an app's, linked before that mark).
//! - **When** ([`due`]): an address is sent the text when it differs from what it was last told
//!   (`whereSentText`: or learned over IP when it linked), at most once in [`GAP_MS`] (`whereSentDate`). One never told
//!   anything (an app linked before the mark) takes the text as its start, unsent, at the first read after this
//!   process started; after a change this process saw, it is sent the new text. An address held by the gap, a radio not connected or a short budget
//!   is tried again at the next refresh, and so is one held by a link not trusted yet or a limit too small for a line.
//! - **How**: one direct message, `Here: <address>, ...` with as many whole addresses as the network's direct limit
//!   holds ([`line`]), at a command answer's priority within the radio's airtime budget (CM4, [`super::budget`]); only
//!   over a trusted link, as the asked `where` is answered (a TCP radio on another host could be anyone's).

use std::sync::Arc;

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::client_lan;
use moqui_core::service::mesh_admin::where_text;
use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::NodeKey;

use super::budget::Priority;
use super::now_millis;
use super::radio::{fingerprint, link_trusted, Session, REPLY_FLIGHT_WAIT};

const ADDRESS: &str = "moqui.chat.ChatAddress";
const ACCOUNT: &str = "moqui.security.UserAccount";
/// The least time between two unasked sends to one address, milliseconds.
pub const GAP_MS: i64 = 10 * 60_000;
/// What the line starts with, as the asked `where` is answered.
pub const PREFIX: &str = "Here: ";

/// What an app radio is due, from the text now and what it was last told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    /// Send it the text now.
    Send,
    /// Never told anything: the text now is its start, not sent.
    Start,
    /// Told something else less than [`GAP_MS`] ago: later.
    Wait,
    /// Told this already.
    Nothing,
}

/// What an app radio last told `last` (`last_ms` when sent unasked; none when it learned it over IP) is due at `now`,
/// with the addresses' text `current`; `changed`: this process saw the text change since it started, so one never
/// told anything is sent it rather than taking it as its start.
#[must_use]
pub fn due(current: &str, last: Option<&str>, last_ms: Option<i64>, now: i64, changed: bool) -> Due {
    match (last, last_ms) {
        (None, _) if changed => Due::Send,
        (None, _) => Due::Start,
        (Some(last), _) if last == current => Due::Nothing,
        (Some(_), Some(at)) if now.saturating_sub(at) < GAP_MS => Due::Wait,
        _ => Due::Send,
    }
}

/// The line of `addresses` within `max` bytes: `Here: a, b`, with the whole addresses that fit, in their order (the
/// most likely first); none when there is none, or not even the first fits.
#[must_use]
pub fn line(addresses: &[String], max: usize) -> Option<String> {
    let mut text = PREFIX.to_string();
    let mut taken = 0;
    for address in addresses
        .iter()
        .map(|address| address.trim())
        .filter(|address| !address.is_empty())
    {
        let joined = if taken == 0 {
            address.to_string()
        } else {
            format!(", {address}")
        };
        if text.len() + joined.len() > max {
            break;
        }
        text.push_str(&joined);
        taken += 1;
    }
    (taken > 0).then_some(text)
}

/// The watch of one radio's session: the text last read, and whether an address waits for a send.
#[derive(Default)]
pub struct Watch {
    seen: Option<String>,
    pending: bool,
    /// The text changed since this process first read it.
    changed: bool,
}

fn text(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .filter(|value| !matches!(value, Value::Null))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// An app's radio linked through the bridge, to its user's open account.
struct AppRadio {
    chat_address_id: String,
    key: NodeKey,
    last: Option<String>,
    last_ms: Option<i64>,
}

/// The app radios of the session's bridge and network.
fn app_radios(session: &Session, facade: &EntityFacade) -> Vec<AppRadio> {
    let rows = facade.find(ADDRESS).and_then(|find| {
        find.eq("chatBridgeId", Value::string(&session.row.chat_bridge_id))
            .eq("networkEnumId", Value::string(session.radio.driver.network_enum()))
            .condition(Condition::is_null("thruDate"))
            .disable_authz()
            .list()
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(
                "Mesh radio of bridge {}: the app radios were not read: {error}",
                session.row.chat_bridge_id
            );
            return Vec::new();
        }
    };
    rows.values()
        .iter()
        .filter(|row| text(row, "appLinkedDate").is_some() || text(row, "commandKey").is_some())
        .filter(|row| {
            // an open account's only
            let user = text(row, "userId").unwrap_or_default();
            facade
                .find(ACCOUNT)
                .and_then(|find| find.eq("userId", Value::string(&user)).disable_authz().one())
                .ok()
                .flatten()
                .is_some_and(|account| text(&account, "disabled").as_deref() != Some("Y"))
        })
        .filter_map(|row| {
            Some(AppRadio {
                chat_address_id: text(row, "chatAddressId")?,
                key: NodeKey::from_hex(&text(row, "externalKey")?)?,
                last: text(row, "whereSentText"),
                last_ms: row.get("whereSentDate").and_then(moqui_core::user::value_millis),
            })
        })
        .collect()
}

fn note(facade: &EntityFacade, address_id: &str, fields: Vec<(&str, Value)>) {
    let written = facade.find(ADDRESS).and_then(|find| {
        find.eq("chatAddressId", Value::string(address_id))
            .disable_authz()
            .update_all(fields.into_iter().map(|(name, value)| (name.to_string(), value)))
    });
    if let Err(error) = written {
        tracing::warn!("Mesh address {address_id}: what it was told of the server's addresses was not kept: {error}");
    }
}

/// One unasked line to `key`, at a command answer's priority within the budget: whether it went.
fn send(session: &Session, key: &NodeKey, line: &str) -> bool {
    let radio = &session.radio;
    let need = i64::try_from(radio.direct_airtime(line).as_millis()).unwrap_or(i64::MAX);
    let Ok(_hold) = radio.meter.reserve(Priority::Command, radio.meter.now(), need) else {
        return false;
    };
    match radio.send_direct(key, line, 0, REPLY_FLIGHT_WAIT) {
        Ok(_) => true,
        Err(error) => {
            tracing::info!(
                "Mesh radio of bridge {}: the server's addresses did not go to {}: {error}",
                session.row.chat_bridge_id,
                fingerprint(key)
            );
            false
        }
    }
}

/// The session's refresh: the addresses read and, when they changed or an address waits, sent to the app radios due.
pub fn step(session: &mut Session, facade: &EntityFacade) {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return;
    };
    let addresses = client_lan::published(&factory)
        .map(|(_, addresses)| addresses)
        .unwrap_or_default();
    if addresses.is_empty() {
        return;
    }
    let current = where_text(&factory);
    if session.watch.seen.as_deref() == Some(current.as_str()) && !session.watch.pending {
        return;
    }
    if let Some(earlier) = session.watch.seen.replace(current.clone()) {
        session.watch.changed |= earlier != current;
    }
    // held back (not connected, a link not trusted yet, a limit too small for a line): looked at again each refresh
    session.watch.pending = true;
    if !session.radio.is_connected() || !link_trusted(facade, &session.row.chat_bridge_id) {
        return;
    }
    let Some(line) = line(&addresses, session.radio.traits().direct_text_max) else {
        return;
    };
    session.watch.pending = false;
    let now = now_millis();
    let changed = session.watch.changed;
    for app in app_radios(session, facade) {
        match due(&current, app.last.as_deref(), app.last_ms, now, changed) {
            Due::Nothing => {}
            Due::Start => note(
                facade,
                &app.chat_address_id,
                vec![("whereSentText", Value::string(&current))],
            ),
            Due::Wait => session.watch.pending = true,
            Due::Send => {
                if send(session, &app.key, &line) {
                    note(
                        facade,
                        &app.chat_address_id,
                        vec![
                            ("whereSentText", Value::string(&current)),
                            ("whereSentDate", moqui_core::user::stamp_value(now)),
                        ],
                    );
                } else {
                    session.watch.pending = true;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "whereabouts_tests.rs"]
mod tests;
