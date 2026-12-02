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

//! Positions on the mesh (plans/Chat-Mesh.md §4.11, CM8; docs/interfaces/Chat-Mesh.md#positions).
//!
//! - **In.** A MeshCore advert can carry its radio's position. An advert from a registered address (a person's own
//!   radio, linked to their user) is passed to `LocationServices.report#MeshPosition` as that user ([`advert`]): only a
//!   share of theirs that takes the mesh's positions (`LocationShare.takeMeshLocation`, the owner's choice) files it,
//!   under the share's own rules, marked as from the mesh with the advert's time. Only over a trusted link
//!   ([`super::radio::link_trusted`], as a verified sender's command): on an untrusted network anyone could take the radio
//!   over and inject a position for any registered address. Nothing is logged of a position.
//!   Other radios heard (repeaters, room servers, radios linked to no one) are kept with their positions in what the
//!   radio hears (`heardJson`, a linked radio's position left out: [`linked_keys`]), for the "Mesh radios" map layer (`MeshRadioServices.find#RadioFeatures`), which only a
//!   bridge administrator sees.
//! - **Out.** A person's position goes out on the mesh only when they turned that on (`ChatAddress.sendPosition`, off
//!   by default): a place they post goes with its coordinates only then ([`coordinates_allowed`]); otherwise as its
//!   label, or `[location]`. The server radio's own advert position is its setup's ([`super::custody`]), public to the
//!   mesh.

use moqui_core::entity::{Condition, EntityFacade};
use moqui_core::service::chat_bridge::DeliveryRequest;
use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::meshcore::{Command, Event, PublicKey, Reply};
use moqui_mesh::NodeKey;
use serde_json::json;

use super::radio::Session;

const ADDRESS: &str = "moqui.chat.ChatAddress";
const NETWORK: &str = "MnMeshCore";

/// The keys (hex) of every registered mesh address now; none when they cannot be read.
pub fn linked_keys(facade: &EntityFacade) -> std::collections::HashSet<String> {
    let rows = facade.find(ADDRESS).and_then(|find| {
        find.eq("networkEnumId", Value::string(NETWORK))
            .condition(Condition::is_null("thruDate"))
            .select_field("externalKey")
            .disable_authz()
            .list()
    });
    match rows {
        Ok(rows) => rows
            .values()
            .iter()
            .filter_map(|row| row.get("externalKey").map(to_plain_string))
            .map(|key| key.trim().to_ascii_lowercase())
            .collect(),
        Err(error) => {
            tracing::warn!("Mesh: the addresses were not read: {error}");
            std::collections::HashSet::new()
        }
    }
}

/// The user a key is a registered address of, if it is one now.
pub fn address_user(facade: &EntityFacade, key: &NodeKey) -> Option<String> {
    let row = facade.find(ADDRESS).and_then(|find| {
        find.eq("networkEnumId", Value::string(NETWORK))
            .eq("externalKey", Value::string(key.to_hex()))
            .condition(Condition::is_null("thruDate"))
            .disable_authz()
            .list()
    });
    match row {
        Ok(rows) => rows
            .values()
            .iter()
            .filter_map(|row| row.get("userId").map(to_plain_string))
            .find(|user| !user.is_empty()),
        Err(error) => {
            tracing::warn!("Mesh: the addresses were not read: {error}");
            None
        }
    }
}

/// An advert heard by the session's radio: a registered address's position filed for its user's shares that take it.
/// The radio stores a registered address (a favourite contact), so its advert comes by key alone and the contact is read
/// for its position and the advert's time; a node the radio did not store is no registered address.
pub fn advert(session: &Session, facade: &EntityFacade, key: &NodeKey) {
    if !super::radio::link_trusted(facade, &session.row.chat_bridge_id) {
        return;
    }
    let Some(user) = address_user(facade, key) else {
        return;
    };
    let Ok(public) = <[u8; 32]>::try_from(key.0.as_slice()) else {
        return;
    };
    let contact = match session.radio.core.request(Command::GetContactByKey(PublicKey(public))) {
        Ok(Reply::Frame(Event::Contact(contact))) => contact,
        Ok(_) => return,
        Err(error) => {
            tracing::debug!("Mesh: an address's advert was not read: {error}");
            return;
        }
    };
    let Some((latitude, longitude)) = contact.position() else {
        return;
    };
    let observed = (contact.last_advert != 0).then(|| i64::from(contact.last_advert) * 1000);
    let parameters = crate::groupme::parameters(&json!({
        "latitude": format!("{latitude:.6}"),
        "longitude": format!("{longitude:.6}"),
        "observedMillis": observed,
    }));
    let filed = moqui_core::user::as_user(&user, || {
        crate::call("org.moqui.maps.LocationServices.report#MeshPosition", parameters)
    });
    match filed {
        Some(Ok(out)) => tracing::debug!(
            "Mesh: an address's advert position: {}",
            out.get("reasonCode")
                .map(to_plain_string)
                .filter(|reason| !reason.is_empty())
                .unwrap_or_else(|| "taken".to_string())
        ),
        Some(Err(error)) => tracing::warn!("Mesh: an address's advert position was not filed: {error}"),
        None => tracing::warn!("Mesh: an address's user {user} was not found"),
    }
}

/// Whether a place in `request` goes out with its coordinates: only when its sender is a local user who turned on
/// sending their position on the mesh (an address of theirs with `sendPosition` Y). None of another network's person,
/// whom no switch of theirs covers here.
pub fn coordinates_allowed(request: &DeliveryRequest) -> bool {
    if request.location.is_none() {
        return false;
    }
    let Some(user) = request.sender_user_id.as_deref().filter(|user| !user.is_empty()) else {
        return false;
    };
    let Some(facade) = super::facade() else {
        return false;
    };
    let count = facade.find(ADDRESS).and_then(|find| {
        find.eq("userId", Value::string(user))
            .eq("networkEnumId", Value::string(NETWORK))
            .eq("sendPosition", Value::string("Y"))
            .condition(Condition::is_null("thruDate"))
            .disable_authz()
            .count()
    });
    match count {
        Ok(count) => count > 0,
        Err(error) => {
            tracing::warn!("Mesh: whether a sender sends their position was not read: {error}");
            false
        }
    }
}
