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

//! A radio's custody (plans/archive/Chat-Mesh.md §4.12, CM8; docs/interfaces/Chat-Mesh.md#custody): its private key,
//! kept so a replacement radio takes its identity, and the position its own advert carries.
//!
//! - **The key.** A radio's identity is its private key: a dead radio otherwise means new addresses everywhere (each
//!   person's radio knows the server's radio by its key). An administrator asks for it (`MeshRadioServices
//!   keep#RadioKey`: offered, never done by itself); the node holding the radio reads it (its network's key export,
//!   [`moqui_mesh::NetworkTraits::custody`]: MeshCore's default builds; another build answers "disabled", said as
//!   such), seals it under the keyring's `mesh-radio-key`
//!   purpose bound to the radio's id ([`seal`]) and keeps it on the radio's row (`keySealed`, with the public key it
//!   belongs to). `give#RadioKey` gives it to the radio attached now (a replacement, through key import), whose identity
//!   is then the old one, so every registered address and every person's radio still knows it. The key is never
//!   logged, shown or answered: only [`PrivateKey`] holds it, whose `Debug` does not print it, and the outcomes name
//!   none of it. With no keyring (a server with no seal) nothing is kept.
//! - **Only over a link that cannot be read.** The key crosses the link to the radio in the clear: a request is done
//!   only for a radio on serial (USB) or on TCP at a loopback address literal ([`link_safe`]), never on another host,
//!   whatever its trust setting, since anyone on that network could read it off the wire. A request is done only within
//!   [`REQUEST_LIFE_MS`] of being made, and only for the radio the administrator saw (`expectKey`, its key as its row last
//!   said): one attached later, or swapped in meanwhile, is refused. A key kept of another radio is not overwritten by
//!   keeping this one's: it is deleted first (`forget#RadioKey`).
//! - **A rotation** of `mesh-radio-key` leaves the key sealed under the version before, which still decrypts: it is
//!   sealed again under the active one at the session's next refresh ([`refresh`]).
//! - **The advert's position** (§4.11): what an administrator set (`set#RadioPosition`, `advertLatitude` and
//!   `advertLongitude`) is set on the radio when it differs from what the radio says it advertises, at the session's
//!   refresh; it is public to every radio that hears the advert. Nothing sends an advert for it: the radio's own
//!   schedule does.

use moqui_core::entity::EntityFacade;
use moqui_core::seal::keyring::{open_value, seal_value, MESH_RADIO_KEY};
use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::{MeshError, PrivateKey};
use serde_json::Value as Json;

use super::now_millis;
use super::radio::{fingerprint, RadioRow, Reach, Session};

const RADIO: &str = "moqui.chat.MeshRadio";
/// The label of the radio key's HKDF of a `mesh-radio-key` version.
const LABEL: &str = "mesh-radio-key";
/// What a sealed key is bound to, besides the radio's id: so it opens only as this field of that row.
const BOUND: &[u8] = b"moqui.chat.MeshRadio.keySealed";
/// How long an administrator's request of the key stands: one older is refused, not done.
pub const REQUEST_LIFE_MS: i64 = 2 * 60_000;
/// The refusal of a request on a network whose radios keep their key ([`moqui_mesh::NetworkTraits::custody`] false).
pub const NOT_OFFERED: &str =
    "Not offered: this radio's network keeps its key in the radio (a radio running Meshtastic does not give its private \
    key to the server), so a replacement takes a new address and its people link it again";
/// The refusal of a request over a link that could be read.
pub const UNSAFE_LINK: &str =
    "Not done: this radio is on a network link, which is not encrypted, so its key would cross \
    the network. Attach it by USB, or on this machine (a loopback address), to keep or give its key";

/// Whether the link to a radio cannot be read by another machine: serial, or TCP to a loopback address literal (a name,
/// even localhost, may resolve elsewhere). A trusted network is not enough: the key would cross it in the clear.
pub fn link_safe(reach: Option<&Reach>) -> bool {
    match reach {
        Some(Reach::Serial(_)) => true,
        Some(Reach::Tcp(host, _)) => host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

/// A key sealed for radio `radio_id`: `<keyId>:<ciphertext>`, or `None` with no keyring.
///
/// # Errors
///
/// The keyring's refusal (sealed, no active version).
pub fn seal(radio_id: &str, key: &PrivateKey) -> Result<Option<String>, String> {
    seal_value(MESH_RADIO_KEY, LABEL, &[BOUND, radio_id.as_bytes()], key.expose()).map_err(|error| error.to_string())
}

/// The key sealed for radio `radio_id`, and whether it is under the active version; `None` with no keyring.
///
/// # Errors
///
/// The keyring's refusal, a version it no longer holds, or a value that does not open as this radio's (changed, or
/// copied from another row).
pub fn open(radio_id: &str, sealed: &str) -> Result<Option<(PrivateKey, bool)>, String> {
    let Some((bytes, active)) =
        open_value(MESH_RADIO_KEY, LABEL, &[BOUND, radio_id.as_bytes()], sealed).map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    // straight from the opened (zeroed on drop) bytes into the key's own block, refused by the radio when it is not
    // its network's
    if bytes.is_empty() {
        return Err("the kept key is not a radio's private key".to_string());
    }
    let key = PrivateKey::from_slice(&bytes);
    Ok(Some((key, active)))
}

/// Whether a sealed key names the active `mesh-radio-key` version (its key id, before the colon); true with no keyring
/// or when the keyring cannot say, so nothing is opened for it.
fn under_active(sealed: &str) -> bool {
    let id = sealed.trim().rsplit_once(':').map_or("", |(id, _)| id);
    match moqui_core::seal::keyring::sealing_keys(MESH_RADIO_KEY, LABEL) {
        Ok(Some(keys)) => keys.first().is_none_or(|(active, _)| active == id),
        Ok(None) | Err(_) => true,
    }
}

/// What the session keeps of the custody work between steps.
#[derive(Default)]
pub struct Care {
    /// The advert position last set on the radio, or that it refused, so a refusal is not tried every minute.
    position_tried: Option<(Option<(i32, i32)>, u32)>,
}

fn field(row: &moqui_core::entity::EntityValue, name: &str) -> Option<String> {
    row.get(name)
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn read_row(facade: &EntityFacade, radio_id: &str) -> Option<moqui_core::entity::EntityValue> {
    facade
        .find(RADIO)
        .and_then(|find| find.eq("meshRadioId", Value::string(radio_id)).disable_authz().one())
        .ok()
        .flatten()
}

/// An administrator's request of the key (`keyRequestJson`: keep or give), done and cleared, its outcome in
/// `keyResultText`. Run with the test sends, every few seconds. Refused, not done: a request older than
/// [`REQUEST_LIFE_MS`], one over a link that could be read ([`link_safe`]: the row's as it is now and the session's
/// own), one while the row names another link than the session holds, and one for another radio than the one attached
/// (`expectKey`).
pub fn step(session: &Session, facade: &EntityFacade) {
    let radio_id = session.row.mesh_radio_id.clone();
    let Some(row) = read_row(facade, &radio_id) else {
        return;
    };
    let Some(asked) = field(&row, "keyRequestJson") else {
        return;
    };
    let request = serde_json::from_str::<Json>(&asked).unwrap_or_default();
    let op = request.get("op").and_then(Json::as_str).unwrap_or_default();
    let at = request.get("at").and_then(Json::as_i64).unwrap_or(0);
    let expect = request.get("expectKey").and_then(Json::as_str).unwrap_or_default();
    let current = session.radio.core.identity().map(|identity| identity.key.to_hex());
    let mut fields = if now_millis().saturating_sub(at) > REQUEST_LIFE_MS {
        result("Not done: the request expired before the radio was reached; ask again")
    } else if !link_safe(RadioRow::of(&row).reach.as_ref()) || !link_safe(session.row.reach.as_ref()) {
        // the row's link as it is now, and the link this session holds: both must be one no other machine can read
        result(UNSAFE_LINK)
    } else if RadioRow::of(&row).reach != session.row.reach {
        // the row was changed (to USB, say) while this session still holds the old link: not over that one
        result("Not done: the radio's connection was changed and is being opened again; ask again once it is connected")
    } else if !session.radio.is_connected() {
        result("Not done: the radio is not connected")
    } else if current.as_deref() != Some(expect) {
        result("Not done: another radio is attached than the one you asked about; look again and ask again")
    } else {
        match op {
            "keep" => keep(session, &row),
            "give" => give(session, &row),
            _ => result("Not done: an unknown request"),
        }
    };
    fields.push(("keyRequestJson".to_string(), Value::Null));
    // written only while the request read is still the row's: a delete of the kept key meanwhile (forget#RadioKey,
    // which clears the request) or a new request is not undone by this one's outcome
    let written = facade.find(RADIO).and_then(|find| {
        find.eq("meshRadioId", Value::string(&radio_id))
            .eq("keyRequestJson", Value::string(&asked))
            .disable_authz()
            .update_all(fields)
    });
    match written {
        Ok(0) => tracing::info!(
            "Mesh radio {radio_id}: a key request was withdrawn while it was done; its outcome is not kept"
        ),
        Ok(_) => {}
        Err(error) => tracing::warn!("Mesh radio {radio_id}: a key request's outcome was not written: {error}"),
    }
}

fn result(text: impl Into<String>) -> Vec<(String, Value)> {
    vec![("keyResultText".to_string(), Value::string(text.into()))]
}

/// The radio's key read and sealed onto its row; never over a kept key of another radio.
fn keep(session: &Session, row: &moqui_core::entity::EntityValue) -> Vec<(String, Value)> {
    let radio = &session.radio;
    if !radio.traits().custody {
        return result(NOT_OFFERED);
    }
    let Some(identity) = radio.core.identity() else {
        return result("Not read: the radio has not said who it is yet");
    };
    if field(row, "keySealed").is_some() && field(row, "keyPublicKey") != Some(identity.key.to_hex()) {
        return result("Not kept: the key of another radio is kept; delete the kept key first");
    }
    let key = match radio.core.export_private_key() {
        Ok(key) => key,
        Err(MeshError::Unsupported) => {
            return result("Not kept: this radio's firmware does not give its key (only its default builds do)")
        }
        Err(error) => return result(format!("Not read: {error}")),
    };
    match seal(&session.row.mesh_radio_id, &key) {
        Ok(Some(sealed)) => {
            tracing::info!(
                "Mesh radio {}: its private key is kept, sealed (key {})",
                session.row.mesh_radio_id,
                fingerprint(&identity.key)
            );
            vec![
                ("keySealed".to_string(), Value::string(sealed)),
                ("keyPublicKey".to_string(), Value::string(identity.key.to_hex())),
                ("keyKeptDate".to_string(), moqui_core::user::stamp_value(now_millis())),
                (
                    "keyResultText".to_string(),
                    Value::string(format!("Kept, sealed: the key of {}", fingerprint(&identity.key))),
                ),
            ]
        }
        Ok(None) => result("Not kept: this server has no keyring (it is not sealed), so it keeps no radio's key"),
        Err(error) => result(format!("Not kept: {error}")),
    }
}

/// The kept key given to the radio attached now (a replacement), whose identity is then the kept one.
fn give(session: &Session, row: &moqui_core::entity::EntityValue) -> Vec<(String, Value)> {
    let radio = &session.radio;
    if !radio.traits().custody {
        return result(NOT_OFFERED);
    }
    let Some(sealed) = field(row, "keySealed") else {
        return result("Nothing to give: no key of this radio is kept");
    };
    let kept_public = field(row, "keyPublicKey");
    let current = radio.core.identity().map(|identity| identity.key.to_hex());
    if current.is_some() && current == kept_public {
        return result("Not given: the radio has that key already");
    }
    let key = match open(&session.row.mesh_radio_id, &sealed) {
        Ok(Some((key, _))) => key,
        Ok(None) => return result("Not given: this server has no keyring now"),
        Err(error) => return result(format!("Not given: the kept key does not open: {error}")),
    };
    match radio.core.import_private_key(key) {
        Ok(()) => {}
        Err(MeshError::InvalidKey) => {
            return result("Not given: the kept key is not a key of this radio's network; nothing was sent to it")
        }
        Err(MeshError::Unsupported) => {
            return result("Not given: this radio's firmware does not take a key (only its default builds do)")
        }
        Err(error) => return result(format!("Not given: {error}")),
    }
    let now = radio.core.identity();
    // its registered addresses as favourite contacts again: a replacement has none of them
    session.keep_addresses();
    let mut fields = vec![("keyGivenDate".to_string(), moqui_core::user::stamp_value(now_millis()))];
    if let Some(identity) = &now {
        tracing::info!(
            "Mesh radio {}: the kept key was given to the radio attached, now {}",
            session.row.mesh_radio_id,
            fingerprint(&identity.key)
        );
        fields.push(("publicKey".to_string(), Value::string(identity.key.to_hex())));
        fields.push(("radioName".to_string(), Value::string(&identity.name)));
        fields.push((
            "keyResultText".to_string(),
            Value::string(format!("Given: the radio is now {}", fingerprint(&identity.key))),
        ));
    } else {
        fields.extend(result(
            "Given: the radio takes the kept key; it says so at its next connect",
        ));
    }
    fields
}

/// At the session's refresh: a kept key under an earlier `mesh-radio-key` version sealed again under the active one,
/// and the advert position an administrator set put on the radio when it differs.
pub fn refresh(session: &mut Session, facade: &EntityFacade) {
    let radio_id = session.row.mesh_radio_id.clone();
    let Some(row) = read_row(facade, &radio_id) else {
        return;
    };
    // opened only when it is under an earlier version than the active one, so the key is not held each minute
    if let Some(sealed) = field(&row, "keySealed").filter(|sealed| !under_active(sealed)) {
        match open(&radio_id, &sealed) {
            Ok(Some((key, false))) => match seal(&radio_id, &key) {
                // only over the value read: a key kept, given or deleted meanwhile is not put back
                Ok(Some(again)) => {
                    let swapped = facade.find(RADIO).and_then(|find| {
                        find.eq("meshRadioId", Value::string(&radio_id))
                            .eq("keySealed", Value::string(&sealed))
                            .disable_authz()
                            .update_all(vec![("keySealed".to_string(), Value::string(again))])
                    });
                    if let Err(error) = swapped {
                        tracing::warn!("Mesh radio {radio_id}: its kept key was not sealed again: {error}");
                    }
                }
                Ok(None) => {}
                Err(error) => tracing::warn!("Mesh radio {radio_id}: its kept key was not sealed again: {error}"),
            },
            Ok(_) => {}
            Err(error) => tracing::warn!("Mesh radio {radio_id}: its kept key does not open: {error}"),
        }
    }
    if session.radio.is_connected() {
        set_position(session, &row);
    }
}

fn degrees_e6(row: &moqui_core::entity::EntityValue, name: &str) -> Option<i32> {
    let degrees = field(row, name)?
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())?;
    // within the ranges the service checked; i32 holds ±180e6
    Some((degrees * 1e6).round() as i32)
}

/// The position the row asks the radio's advert to carry, set on the radio when it says another (none: 0, 0).
fn set_position(session: &mut Session, row: &moqui_core::entity::EntityValue) {
    let wanted = degrees_e6(row, "advertLatitude").zip(degrees_e6(row, "advertLongitude"));
    if !session.radio.traits().positions {
        return;
    }
    let Some(has) = session.radio.core.advert_position() else {
        return;
    };
    if has == wanted {
        return;
    }
    let link = session.radio.core.link_status().connects;
    if session
        .care
        .position_tried
        .as_ref()
        .is_some_and(|(tried, on)| *tried == wanted && *on == link)
    {
        return;
    }
    session.care.position_tried = Some((wanted, link));
    let (lat, lon) = wanted.map_or((0.0, 0.0), |(lat, lon)| (f64::from(lat) / 1e6, f64::from(lon) / 1e6));
    match session.radio.core.set_position(lat, lon) {
        Ok(()) => tracing::info!(
            "Mesh radio {}: its advert's position is set as its setup says",
            session.row.mesh_radio_id
        ),
        Err(error) => tracing::warn!(
            "Mesh radio {}: its advert's position was not set: {error}",
            session.row.mesh_radio_id
        ),
    }
}
