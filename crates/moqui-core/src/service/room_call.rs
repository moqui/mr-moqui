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

//! `org.moqui.call.CallServices.publish#RoomCall`: the members of a chat room hear that its call began or ended, or how
//! many people are in it. The state is read and sent by `send#RoomCall` (`Calls.js`) once the change is committed, on
//! one thread, so the last push says how it is now. In a room of more than [`SMALL_ROOM`] members the changes of two
//! seconds are one push ([`super::sends`]), as each goes to every member.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};

use super::sends::Sends;
use crate::context::ExecutionContextFactory;
use crate::entity::{Condition, EntityFacade};

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, publish_room_call)
}

/// The most members of a room each of whose changes is pushed by itself.
const SMALL_ROOM: i64 = 30;

/// `publish#RoomCall`: have `send#RoomCall` tell the members of `chatRoomId` of its call, after the commit.
fn publish_room_call(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let room = parameters.get("chatRoomId").map(to_plain_string).unwrap_or_default();
    if !room.is_empty() {
        let members = facade
            .find("moqui.chat.ChatRoomMember")?
            .eq("chatRoomId", Value::string(&room))
            .condition(Condition::is_null("leftDate"))
            .disable_authz()
            .count()?;
        super::sends::request_after_commit(facade, sends, vec![room], members > SMALL_ROOM, "roomCall")?;
    }
    Ok(BTreeMap::new())
}

/// The factory's sends, a room each.
fn sends(factory: &ExecutionContextFactory) -> Arc<Sends> {
    struct RoomCallSends(Arc<Sends>);
    let kept = factory.extension(|_| RoomCallSends(Arc::new(Sends::new("moqui-room-calls", send_room_call))));
    Arc::clone(&kept.0)
}

/// Run `send#RoomCall` for one room, in an execution context of its own with authorization disabled, as internal work.
/// A failure is logged; the next change of the call tells the room again.
fn send_room_call(factory: &Arc<ExecutionContextFactory>, room: &str) {
    let _cleanup = super::pool::WorkCleanup::new(Some(Arc::clone(factory)));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let parameters = BTreeMap::from([("chatRoomId".to_string(), Value::string(room))]);
        super::sync("org.moqui.call.CallServices.send#RoomCall", &parameters)
    }));
    match outcome {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => tracing::error!("Could not tell chat room {room} of its call: {err}"),
        Err(payload) => tracing::error!(
            "Telling chat room {room} of its call panicked: {}",
            super::pool::panic_text(payload.as_ref())
        ),
    }
}
