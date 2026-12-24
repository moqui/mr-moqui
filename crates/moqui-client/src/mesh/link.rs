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

//! "Link this radio" (plans/archive/Chat-Mesh.md §4.3, §4.6, §4.7), done once while the server can be reached over IP:
//!
//! 1. The server's mesh part of the client config: its radios, the user's addresses and follows, the direct rooms'
//!    people.
//! 2. Unless the radio's key is the user's already: a link code over IP (`/qapps/meshLinkCode`), which the server gives
//!    after a sign-in in the last five minutes (`reauthRequired` else: the shell asks the user and links again), sent from the radio
//!    to the server's radio as `link <code>`, after an advert so the server's radio has ours as a contact. The code
//!    goes from the radio because a key alone proves nothing: a radio's public key is in every advert it sends, and
//!    linking it over IP alone would let anyone claim another's radio (its messages posted as them, its owner locked
//!    out). So linking needs the server's radio in range once.
//! 3. The client config again, for the address now linked.
//! 4. A command key (`/qapps/meshCommandKey`, `create#CommandKey`), kept in the app's key store with its counter set
//!    back; it needs a strong sign-in in the last hour, so a refusal (`reauthRequired`) links without one, and admin
//!    commands from this radio need it.
//! 5. The server's radio and the direct rooms' people kept as contacts of the radio.
//!
//! Beside it, the radio's private key kept in the app's key store when the user chooses (§4.12), and given back to a
//! replacement radio.

use std::sync::Arc;
use std::time::Duration;

use moqui_mesh::{hex, unhex, MeshError, PrivateKey};
use serde_json::{json, Value};

use super::radio::RadioLink;
use super::send::send_acked;
use super::{command_key_entry, config_seen, radio_key_entry, MeshConfig, COUNTER_STATE};
use crate::app::{Client, ClientHost};
use crate::sync::flush::{form_body, ProxyTransport, Sent, Transport};

/// Why a radio's key does not cross its link.
const KEY_LINK: &str =
    "A radio's key goes only over USB or to a radio on this computer: anyone on a Wi-Fi radio's network could read it";

/// How long the radio may take to connect before a link gives up.
const CONNECT_WAIT: Duration = Duration::from_secs(15);
/// How long the server's radio may take to answer a link code.
const ANSWER_WAIT: Duration = Duration::from_secs(45);

fn json_of(sent: &Sent) -> Result<Value, String> {
    match sent {
        Sent::Answer(status, body) if (200..300).contains(status) => {
            serde_json::from_slice(body).map_err(|_| "The server's answer is not JSON".to_string())
        }
        Sent::Answer(status, _) => Err(format!("The server answered {status}")),
        Sent::Offline => Err("The server cannot be reached: link the radio while online".to_string()),
    }
}

/// The server's mesh part of its client config, kept.
fn read_config(client: &Client, transport: &dyn Transport, account: &str) -> Result<MeshConfig, String> {
    let config = json_of(&transport.get("/qapps/clientConfig"))?;
    let mesh = &config["server"]["features"]["mesh"];
    if !mesh.is_object() {
        return Err("This server has no mesh radio for this app".to_string());
    }
    config_seen(client, account, mesh);
    Ok(MeshConfig::of(mesh))
}

fn post(transport: &dyn Transport, path: &str, params: &[(&str, &str)]) -> Result<Value, String> {
    let params: Vec<(String, String)> = params
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    json_of(&transport.post(
        path,
        "application/x-www-form-urlencoded",
        form_body(&params).into_bytes(),
    ))
}

/// The radio connected and its key, waiting a little for it.
fn connected_key(link: &RadioLink) -> Result<String, String> {
    let until = std::time::Instant::now() + CONNECT_WAIT;
    loop {
        if link.core.is_connected() {
            if let Some(key) = link.own_key() {
                return Ok(key);
            }
        }
        if std::time::Instant::now() >= until {
            return Err("The radio is not connected".to_string());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Link the account's radio to its user on the server; see the module notes. On this thread (it waits on the radio
/// and the server): `{linked, chatAddressId, commandKey (kept, reauthRequired or why not), serverRadio}`, or
/// `{linked: false, reasonCode: reauthRequired}` when the user must first confirm who they are.
///
/// # Errors
///
/// Returns why it did not link: no radio, not connected, the server not reached, no mesh on the server, the code
/// refused or not answered.
pub fn link(client: &Arc<Client>, host: &dyn ClientHost, account: &str) -> Result<Value, String> {
    let (kept, key) = client.account(account).ok_or("The account is not on this device")?;
    let key = key.ok_or("Sign in to link the radio")?;
    link_by(client, account, &ProxyTransport::new(host, client, &kept, &key))
}

/// [`link`] with the server reached by `transport`.
pub(crate) fn link_by(client: &Client, account: &str, transport: &dyn Transport) -> Result<Value, String> {
    let link = client.mesh.link_of(account).ok_or("Set this account's radio first")?;
    let own = connected_key(&link)?;
    let mut config = read_config(client, transport, account)?;
    let Some((server_key, server_name)) = config.radios.first().cloned() else {
        return Err("The server has no mesh radio".to_string());
    };
    if config.address(&own).is_none() {
        let code = post(transport, "/qapps/meshLinkCode", &[])?;
        if code["reasonCode"] == "reauthRequired" {
            return Ok(json!({ "linked": false, "reasonCode": "reauthRequired" }));
        }
        let code = code["linkCode"]
            .as_str()
            .filter(|code| !code.is_empty())
            .ok_or_else(|| {
                let reason = code["reason"].as_str().filter(|reason| !reason.is_empty());
                reason.unwrap_or("No link code was made").to_string()
            })?
            .to_string();
        link.keep_contacts();
        // the server's radio reads a direct message only from a contact: it adds ours from our advert
        if let Err(err) = link.core.send_advert(true) {
            tracing::info!("Mesh radio of {account}: no advert sent before linking: {err}");
        }
        let asked = crate::store::now_ms();
        if !send_acked(&link, &server_key, &format!("link {code}"), super::radio::now_secs()) {
            return Err(format!(
                "The server's radio ({server_name}) did not take the code: is it in range?"
            ));
        }
        let answer = link
            .wait_answer(asked, ANSWER_WAIT)
            .ok_or_else(|| format!("The server's radio ({server_name}) did not answer: is it in range?"))?;
        // `Linked to Ann…`, or `This radio is linked to Ann already`; another account's, or a bad code, is refused
        let linked = answer.starts_with("Linked to")
            || (answer.starts_with("This radio is linked to") && !answer.contains("another account"));
        if !linked {
            return Err(answer);
        }
        config = read_config(client, transport, account)?;
    }
    let address = config
        .address(&own)
        .cloned()
        .ok_or("Linked, but the server does not list the radio yet: try again")?;
    link.keep_contacts();
    let command_key = match post(
        transport,
        "/qapps/meshCommandKey",
        &[("chatAddressId", &address.chat_address_id)],
    ) {
        Ok(answer) => match answer["commandKey"].as_str().filter(|key| !key.is_empty()) {
            Some(key) => {
                client
                    .keys()
                    .set(&command_key_entry(account), key)
                    .map_err(|err| format!("The command key was not kept: {err}"))?;
                // the server counts again from a new key
                let reset = client.with_store(account, |store| store.set_mesh_state(COUNTER_STATE, Some("0")));
                if let Some(Err(err)) = reset {
                    tracing::warn!("The mesh command counter of {account} was not set back: {err}");
                }
                "kept".to_string()
            }
            None => answer["reasonCode"].as_str().unwrap_or("refused").to_string(),
        },
        Err(err) => {
            tracing::info!("Mesh radio of {account}: no command key: {err}");
            "refused".to_string()
        }
    };
    Ok(
        json!({ "linked": true, "chatAddressId": address.chat_address_id, "commandKey": command_key,
        "serverRadio": server_name }),
    )
}

/// Keep the radio's private key in the app's key store (plan §4.12: offered, not forced), so a replacement radio
/// keeps the address.
///
/// # Errors
///
/// Returns why not: no radio, its firmware does not export keys, the key store refused.
pub fn keep_key(client: &Client, account: &str) -> Result<(), String> {
    let link = client.mesh.link_of(account).ok_or("Set this account's radio first")?;
    if !super::key_link(&link.setting) {
        return Err(KEY_LINK.to_string());
    }
    let key = link.core.export_private_key().map_err(|err| err.to_string())?;
    client
        .keys()
        .set(&radio_key_entry(account), &hex(key.expose()))
        .map_err(|err| err.to_string())
}

/// Give the radio the private key kept here (a replacement radio takes the old one's address), once the user
/// confirmed it by the name of the radio attached now (`radio_name`).
///
/// # Errors
///
/// Returns why not: no radio, a key that may not cross its link, another radio than the one named, no key kept, the
/// radio refused it.
pub fn restore_key(client: &Client, account: &str, radio_name: &str) -> Result<(), String> {
    let link = client.mesh.link_of(account).ok_or("Set this account's radio first")?;
    if !super::key_link(&link.setting) {
        return Err(KEY_LINK.to_string());
    }
    let attached = link.core.identity().map(|identity| identity.name).unwrap_or_default();
    if attached.is_empty() || attached != radio_name {
        return Err(format!(
            "The radio attached is {attached}, not {radio_name}: nothing was given"
        ));
    }
    let kept = client
        .keys()
        .get(&radio_key_entry(account))
        .ok_or("No radio key is kept on this device")?;
    // the radio's network refuses a key that is not one of its own
    let bytes = unhex(&kept)
        .filter(|bytes| !bytes.is_empty())
        .ok_or("The kept radio key is not a key")?;
    link.core
        .import_private_key(PrivateKey::from_slice(&bytes))
        .map_err(|err| match err {
            MeshError::InvalidKey => "The kept radio key is not a key of this radio's network".to_string(),
            err => err.to_string(),
        })
}
