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

//! A radio's clock, set from this server's only while that is sure (plans/archive/Chat-Mesh.md §4.2, CM15): a radio's
//! clock never goes back, so one set from a server with no NTP since it started would stay wrong. The session opens its
//! connection without the connection's own clock setting ([`moqui_mesh::ConnectOptions::set_clock`] off) and sets the
//! clock itself at each connect, and at its refresh once that is allowed: when the server's clock is synchronized, or
//! its state cannot be read ([`moqui_core::service::clock_sync`]), or an administrator turned on "set the radio's
//! clock anyway" for the radio (`MeshRadio.clockAnyway`). A network whose radios keep their own clock (a radio running
//! Meshtastic, [`super::drivers::Driver::takes_clock`]) is not set at all.

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::service::clock_sync::{self, ClockSync};
use moqui_lib::object::{to_plain_string, Value};

use super::now_millis;
use super::radio::Session;

const RADIO: &str = "moqui.chat.MeshRadio";

/// Whether an administrator set radio `radio_id`'s clock anyway (false when the row cannot be read).
pub fn anyway(facade: &EntityFacade, radio_id: &str) -> bool {
    facade
        .find(RADIO)
        .and_then(|find| find.eq("meshRadioId", Value::string(radio_id)).disable_authz().one())
        .ok()
        .flatten()
        .and_then(|row| row.get("clockAnyway").map(to_plain_string))
        .is_some_and(|flag| flag.trim() == "Y")
}

/// The current factory's clock state (unknown outside a context).
pub fn state() -> ClockSync {
    ExecutionContext::with_current(|ec| clock_sync::current(ec.factory())).unwrap_or(ClockSync::Unknown)
}

/// Whether radio `radio_id`'s clock may be set from this server's now.
pub fn allowed(facade: &EntityFacade, radio_id: &str) -> bool {
    let state = state();
    // the row is read only when it decides
    clock_sync::radio_clock_allowed(state, state.unsure() && anyway(facade, radio_id))
}

/// The session's radio, connected and its clock not set on this connection: set now when allowed. A refusal (the
/// radio's clock ahead of this one's, which it never takes back) is logged once a connection.
pub fn step(session: &mut Session, facade: &EntityFacade) {
    // a network whose radios keep their own clock (Meshtastic) is never set from here
    if session.clock_set || !session.radio.is_connected() || !session.radio.driver.takes_clock() {
        return;
    }
    if !allowed(facade, &session.row.mesh_radio_id) {
        if !session.clock_held {
            session.clock_held = true;
            tracing::warn!(
                "Mesh radio of bridge {}: its clock is not set: this server's clock is not synchronized",
                session.row.chat_bridge_id
            );
        }
        return;
    }
    session.clock_set = true;
    let secs = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
    if let Err(error) = session.radio.core.set_clock(secs) {
        tracing::info!(
            "Mesh radio of bridge {}: its clock was not set: {error}",
            session.row.chat_bridge_id
        );
    }
}
