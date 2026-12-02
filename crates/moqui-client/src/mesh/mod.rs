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

//! The account's own mesh radio, a path to its server when IP cannot reach it (plans/Chat-Mesh.md §4.7, CM9;
//! docs/ui/Desktop-Client.md "The mesh radio"; the line's text is [`line`]). Feature `mesh`; without it
//! `mesh_off.rs` answers that there is no radio.
//!
//! - **The radio** is an account's setting ([`crate::account::RadioSetting`]: a serial path or a TCP host and port),
//!   opened by [`apply`] on a thread of its own ([`radio`]), with reconnect, while the app runs.
//! - **Linking** ([`link`]), once and online: the server's radio and its user's follows come in the client config
//!   (`server.features.mesh`, [`config_seen`]); the app sends a link code from its radio (so the server knows the radio
//!   is the user's: a key alone is public), gets a command key over IP where the sign-in is strong enough, and keeps
//!   the server's radio and the people of its direct rooms as contacts of its radio.
//! - **Sending** ([`send`]): a chat send the flusher could not send over IP goes as a line to the server's radio, with
//!   the short form of its `clientRef`; it stays in the outbox and goes again over IP when it can, where the server
//!   answers it as the message the line posted. With no acknowledgement from the server's radio, a direct room's
//!   message goes to the other person's radio and is filed when IP returns ([`crate::sync::flush`]).
//! - **Receiving** ([`radio`]): the server's lines of the rooms the radio follows, and the other person's messages of
//!   a direct room, are kept in the store ([`crate::store::MeshMessage`]) and shown with the room's messages; a line
//!   of the server is replaced by its event at the next sync, a peer's message is filed once IP returns.
//! - **Status** ([`status`]): the radio connected, linked, its battery and when the server's radio was last heard,
//!   for the shell's "by mesh".
//! - **The radio's key** ([`link::keep_key`]): kept in the app's key store when the user chooses (plan §4.12), and
//!   given to a replacement radio.

pub mod line;
mod link;
mod radio;
mod send;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::account::RadioSetting;
use crate::app::{Client, ClientHost};
pub use link::{keep_key, link, restore_key};
pub(crate) use radio::RadioLink;
pub(crate) use send::sender;

/// The name the server's mesh part of the client config is kept under in the store.
pub(crate) const CONFIG_STATE: &str = "config";
/// The name of the command MAC's counter in the store.
pub(crate) const COUNTER_STATE: &str = "counter";
/// The network's limit of a direct message, bytes (CM0), when the server has not said.
pub const DIRECT_MAX: usize = 160;

/// The key store entry of an account's command key (plans/Chat-Mesh.md §4.6): an account id has no `.`.
pub(crate) fn command_key_entry(account: &str) -> String {
    format!("{account}.mesh-command")
}

/// The key store entry of an account's radio's private key, when the user keeps it here (§4.12).
pub(crate) fn radio_key_entry(account: &str) -> String {
    format!("{account}.mesh-radio")
}

/// The accounts' radios while the app runs.
#[derive(Default)]
pub struct Radios {
    links: Mutex<HashMap<String, Arc<RadioLink>>>,
    host: OnceLock<Arc<dyn ClientHost>>,
}

impl Radios {
    /// The open radio of an account.
    pub(crate) fn link_of(&self, account: &str) -> Option<Arc<RadioLink>> {
        moqui_lib::sync::lock(&self.links).get(account).cloned()
    }

    /// Close every radio (the client is shut down).
    pub fn stop_all(&self) {
        let links: Vec<Arc<RadioLink>> = moqui_lib::sync::lock(&self.links)
            .drain()
            .map(|(_, link)| link)
            .collect();
        for link in links {
            link.stop();
        }
    }

    fn host(&self) -> Option<Arc<dyn ClientHost>> {
        self.host.get().cloned()
    }
}

/// A server's mesh part of its client config (`server.features.mesh`), as the radio uses it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MeshConfig {
    /// The server's radios: key (hex) and name.
    pub(crate) radios: Vec<(String, String)>,
    /// The user's registered addresses.
    pub(crate) addresses: Vec<Address>,
    /// The follows of the user's addresses.
    pub(crate) follows: Vec<Follow>,
    /// The direct rooms whose other member has a registered radio.
    pub(crate) peers: Vec<Peer>,
    pub(crate) direct_max: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Address {
    pub(crate) chat_address_id: String,
    pub(crate) key: String,
    pub(crate) has_command_key: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Follow {
    /// The address's key (hex).
    pub(crate) key: String,
    pub(crate) tag: i64,
    pub(crate) chat_room_id: String,
    pub(crate) room_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Peer {
    pub(crate) chat_room_id: String,
    pub(crate) name: String,
    pub(crate) encrypted: bool,
    pub(crate) keys: Vec<String>,
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

/// A key as the server gives it: hex, lower case.
fn key_of(value: &Value) -> String {
    text(value).trim().to_ascii_lowercase()
}

impl MeshConfig {
    /// The config's `server.features.mesh` object; the default (no radio, nothing linked) for anything else.
    pub(crate) fn of(mesh: &Value) -> Self {
        let list = |name: &str| mesh[name].as_array().cloned().unwrap_or_default();
        MeshConfig {
            radios: list("radios")
                .iter()
                .map(|radio| (key_of(&radio["key"]), text(&radio["name"])))
                .filter(|(key, _)| !key.is_empty())
                .collect(),
            addresses: list("addresses")
                .iter()
                .map(|address| Address {
                    chat_address_id: text(&address["chatAddressId"]),
                    key: key_of(&address["key"]),
                    has_command_key: address["hasCommandKey"].as_bool() == Some(true),
                })
                .collect(),
            follows: list("follows")
                .iter()
                .filter_map(|follow| {
                    Some(Follow {
                        key: key_of(&follow["key"]),
                        tag: follow["tag"].as_i64()?,
                        chat_room_id: text(&follow["chatRoomId"]),
                        room_name: text(&follow["roomName"]),
                    })
                })
                .collect(),
            peers: list("peers")
                .iter()
                .map(|peer| Peer {
                    chat_room_id: text(&peer["chatRoomId"]),
                    name: text(&peer["name"]),
                    encrypted: peer["encrypted"].as_bool() == Some(true),
                    keys: peer["keys"].as_array().into_iter().flatten().map(key_of).collect(),
                })
                .collect(),
            direct_max: mesh["directMax"]
                .as_u64()
                .and_then(|max| usize::try_from(max).ok())
                .filter(|max| *max > 0)
                .unwrap_or(DIRECT_MAX),
        }
    }

    /// The address of the radio whose key is `key`, when it is the user's.
    pub(crate) fn address(&self, key: &str) -> Option<&Address> {
        self.addresses.iter().find(|address| address.key == key)
    }

    /// The tag of a room among the follows of the radio `key`.
    pub(crate) fn tag_of(&self, key: &str, chat_room_id: &str) -> Option<i64> {
        self.follows
            .iter()
            .find(|follow| follow.key == key && follow.chat_room_id == chat_room_id)
            .map(|follow| follow.tag)
    }

    /// The room of a tag among the follows of the radio `key`.
    pub(crate) fn room_of(&self, key: &str, tag: i64) -> Option<&Follow> {
        self.follows
            .iter()
            .find(|follow| follow.key == key && follow.tag == tag)
    }

    /// Note a tag the server gave for a room (an answer to a line naming the room by its id).
    pub(crate) fn learn_tag(&mut self, key: &str, tag: i64, chat_room_id: &str) {
        self.follows
            .retain(|follow| !(follow.key == key && (follow.tag == tag || follow.chat_room_id == chat_room_id)));
        self.follows.push(Follow {
            key: key.to_string(),
            tag,
            chat_room_id: chat_room_id.to_string(),
            room_name: String::new(),
        });
    }

    /// The server's radio whose key starts with `prefix` (hex), when one alone does.
    pub(crate) fn server_radio(&self, prefix: &str) -> Option<&(String, String)> {
        let mut found = self.radios.iter().filter(|(key, _)| key.starts_with(prefix));
        match (found.next(), found.next()) {
            (Some(one), None) => Some(one),
            _ => None,
        }
    }

    /// The direct room and the key of the peer whose key starts with `prefix` (hex), when one alone does.
    pub(crate) fn peer(&self, prefix: &str) -> Option<(&Peer, &str)> {
        let mut found = self
            .peers
            .iter()
            .flat_map(|peer| peer.keys.iter().map(move |key| (peer, key.as_str())))
            .filter(|(_, key)| key.starts_with(prefix));
        match (found.next(), found.next()) {
            (Some(one), None) => Some(one),
            _ => None,
        }
    }
}

/// The server's mesh part of the account's kept client config.
pub(crate) fn config_of(client: &Client, account: &str) -> MeshConfig {
    client
        .with_store(account, |store| store.mesh_state(CONFIG_STATE))
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map(|mesh| MeshConfig::of(&mesh))
        .unwrap_or_default()
}

/// Start the accounts' radios, with the host told of what they hear.
pub fn start(client: &Arc<Client>, host: &Arc<dyn ClientHost>) {
    let _ = client.mesh.host.set(Arc::clone(host));
    let ids: Vec<String> = moqui_lib::sync::lock(client.accounts())
        .list()
        .iter()
        .filter(|account| account.radio.is_some())
        .map(|account| account.id.clone())
        .collect();
    for id in ids {
        apply(client, &id);
    }
}

/// Open, open again, or close the radio of an account by its setting.
pub fn apply(client: &Arc<Client>, account: &str) {
    let setting = moqui_lib::sync::lock(client.accounts())
        .get(account)
        .and_then(|account| account.radio.clone());
    let old = moqui_lib::sync::lock(&client.mesh.links).remove(account);
    if let Some(old) = old {
        old.stop();
    }
    let (Some(setting), Some(host)) = (setting, client.mesh.host()) else {
        return;
    };
    // a radio is the account's while it is signed in here: none for an account signed out
    if client.keys().get(account).is_none() {
        return;
    }
    match RadioLink::open(client, host, account, setting) {
        Ok(link) => {
            moqui_lib::sync::lock(&client.mesh.links).insert(account.to_string(), link);
        }
        Err(err) => tracing::warn!("The mesh radio of {account} was not opened: {err}"),
    }
}

/// Set an account's radio (none: no radio), save the accounts and open it.
///
/// # Errors
///
/// Returns an error for an account not here, a setting with no path or host, or accounts that cannot be saved.
pub fn set_radio(client: &Arc<Client>, account: &str, setting: Option<RadioSetting>) -> Result<(), String> {
    if let Some(setting) = &setting {
        match setting.kind.as_str() {
            "serial" if !setting.path.trim().is_empty() => {}
            "tcp" if !setting.host.trim().is_empty() && setting.port > 0 => {
                // a Wi-Fi radio has no password or encryption: anyone on its network can use it, so only a local one
                // (plans/Chat-Mesh.md §4.2, as the server's radios)
                if !local_host(setting.host.trim()) {
                    return Err(
                        "A Wi-Fi radio is reached only on the local network: a private or loopback address, \
                        or a local name (.local, .lan, .home.arpa, .internal, or one with no dot)"
                            .to_string(),
                    );
                }
            }
            _ => return Err("A radio needs its serial port, or its host and port".to_string()),
        }
    }
    {
        let mut accounts = moqui_lib::sync::lock(client.accounts());
        if !accounts.set_radio(account, setting) {
            return Err("The account is not on this device".to_string());
        }
        accounts.save().map_err(|err| err.to_string())?;
    }
    apply(client, account);
    Ok(())
}

/// A client config's `server.features.mesh` seen for an account: kept, and the radio's contacts brought up to it. A
/// config with none (a server with no radio, or a request not by the device's key) changes nothing.
pub fn config_seen(client: &Client, account: &str, mesh: &Value) {
    if !mesh.is_object() {
        return;
    }
    let kept = client.with_store(account, |store| {
        store.set_mesh_state(CONFIG_STATE, Some(&mesh.to_string()))
    });
    if let Some(Err(err)) = kept {
        tracing::warn!("The mesh config of {account} was not kept: {err}");
    }
    if let Some(link) = client.mesh.link_of(account) {
        link.config_changed(MeshConfig::of(mesh));
    }
}

/// Whether `host` is a loopback or private address, or a name on the local network (`localhost`, `.local`, `.lan`,
/// `.home.arpa`, `.internal`, or one with no dot), as the server keeps its radios (docs/interfaces/Chat-Mesh.md,
/// "TCP is local only"). A name is checked again by what it resolves to at each connect ([`radio::LocalTcp`]).
pub fn local_host(host: &str) -> bool {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return local_ip(&ip);
    }
    !host.is_empty()
        && (host == "localhost"
            || !host.contains('.')
            || [".local", ".lan", ".home.arpa", ".internal"]
                .iter()
                .any(|suffix| host.ends_with(suffix)))
}

/// A loopback, private, link-local or unique-local address.
pub(crate) fn local_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_private())
        }
    }
}

/// Whether the radio's link is one its private key may cross: serial, or TCP to this machine written as a loopback
/// address (the server's rule for its radios' keys, CM8): another host's network could read it.
pub(crate) fn key_link(setting: &RadioSetting) -> bool {
    match setting.kind.as_str() {
        "serial" => true,
        "tcp" => setting
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        _ => false,
    }
}

/// An account signed out here: its radio closed and its command key forgotten (the radio's own key, if kept, stays
/// with the account). True when the radio was linked to the user, who is told to unlink it if they no longer use it.
pub fn signed_out(client: &Client, account: &str) -> bool {
    let link = moqui_lib::sync::lock(&client.mesh.links).remove(account);
    let linked = link.as_ref().is_some_and(|link| {
        let config = link.config();
        link.own_key().is_some_and(|key| config.address(&key).is_some())
    });
    if let Some(link) = link {
        link.stop();
    }
    if let Err(err) = client.keys().delete(&command_key_entry(account)) {
        tracing::warn!("The mesh command key of {account} was not removed from the key store: {err}");
    }
    linked
}

/// An account removed here: its radio closed and its mesh secrets forgotten.
pub fn forget(client: &Client, account: &str) {
    if let Some(link) = moqui_lib::sync::lock(&client.mesh.links).remove(account) {
        link.stop();
    }
    for entry in [command_key_entry(account), radio_key_entry(account)] {
        if let Err(err) = client.keys().delete(&entry) {
            tracing::warn!("The mesh key {entry} was not removed from the key store: {err}");
        }
    }
}

/// The serial ports this computer lists, for the radio's setting.
pub fn ports() -> Vec<String> {
    moqui_mesh::link::available_ports()
}

/// The radio of an account as the shell shows it: `{available, configured, setting, connected, link, radioName,
/// radioKey, linked, chatAddressId, commandKey, keyKept, batteryMv, serverHeardMs, lastError, directMax, follows
/// {chatRoomId: tag}, peerRooms}`.
pub fn status(client: &Client, account: &str) -> Value {
    let setting = moqui_lib::sync::lock(client.accounts())
        .get(account)
        .and_then(|account| account.radio.clone());
    let config = config_of(client, account);
    let key_kept = client.keys().get(&radio_key_entry(account)).is_some();
    let command_key = client.keys().get(&command_key_entry(account)).is_some();
    let Some(link) = client.mesh.link_of(account) else {
        return json!({ "available": true, "configured": setting.is_some(), "setting": setting, "connected": false,
            "keyKept": key_kept, "commandKey": command_key, "directMax": config.direct_max });
    };
    let mut status = link.status(&config);
    status["available"] = json!(true);
    status["configured"] = json!(true);
    status["setting"] = json!(setting);
    status["keyKept"] = json!(key_kept);
    status["commandKey"] = json!(command_key);
    status
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
