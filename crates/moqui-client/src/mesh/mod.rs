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

//! The account's own mesh radio, a path to its server when IP cannot reach it (plans/archive/Chat-Mesh.md §4.7, CM9;
//! docs/ui/Desktop-Client.md "The mesh radio"; the line's text is [`line`]). Feature `mesh`; without it
//! `mesh_off.rs` answers that there is no radio.
//!
//! - **The radio** is an account's setting ([`crate::account::RadioSetting`]: a serial path or a TCP host and port,
//!   and on a phone a USB device or a Bluetooth radio through the app's own links, [`HostRadios`]), opened by [`apply`]
//!   on a thread of its own ([`radio`]), with reconnect, while the app runs; on a phone only while the app is in front
//!   unless the radio is kept in the background ([`foreground`], CM10).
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
//!   given to a replacement radio, where its network's custody allows.
//! - **Its own position** ([`position`], CM16): the radio's advert position from this device, only when the user turns
//!   it on for the radio: a phone's location share's fixes ([`device_position`]), or the desktop's position entered.
//! - **Networks** ([`driver`], CM13): all of this works through moqui-mesh's `MeshNetwork` and its traits; a driver
//!   opens a radio of its network on the link the app chose. MeshCore is the one built in.

mod driver;
pub mod line;
mod link;
pub mod position;
mod radio;
mod send;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use moqui_mesh::link::HostConnector;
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

/// The key store entry of an account's command key (plans/archive/Chat-Mesh.md §4.6): an account id has no `.`.
pub(crate) fn command_key_entry(account: &str) -> String {
    format!("{account}.mesh-command")
}

/// The key store entry of an account's radio's private key, when the user keeps it here (§4.12).
pub(crate) fn radio_key_entry(account: &str) -> String {
    format!("{account}.mesh-radio")
}

/// What a host app does for radios on links of its own (plans/archive/Chat-Mesh.md §4.7, CM10): the Android app's USB
/// host and Bluetooth LE, whose device I/O is Kotlin's and whose codec and session are moqui-mesh's
/// ([`moqui_mesh::link::HostPort`]). A host with them is a phone: its radios poll only while kept in the background.
pub trait HostRadios: Send + Sync {
    /// The kinds of radio the dialog offers, in its order (`usb`, `ble`, `tcp`).
    fn kinds(&self) -> Vec<String>;

    /// The radios of one of its kinds there to choose, `[{address, name}]`: the USB devices attached, or the
    /// Bluetooth radios a short scan found (after asking its permissions).
    ///
    /// # Errors
    ///
    /// What stopped the look (a permission refused, Bluetooth off).
    fn devices(&self, kind: &str) -> Result<Vec<Value>, String>;

    /// What the platform asks before a radio of one of its kinds is saved: the USB device's permission, Bluetooth's
    /// permissions.
    ///
    /// # Errors
    ///
    /// The person refused, or the device is not there.
    fn prepare(&self, setting: &RadioSetting) -> Result<(), String>;

    /// The link of a radio of one of its kinds.
    fn connector(&self, setting: &RadioSetting) -> Option<HostConnector>;

    /// A radio is (or none is any more) kept while the app is in the background: the host holds what keeps the
    /// process for it (Android's foreground service of type connectedDevice), or lets it go.
    fn keep_in_background(&self, wanted: bool);
}

/// The accounts' radios while the app runs.
#[derive(Default)]
pub struct Radios {
    links: Mutex<HashMap<String, Arc<RadioLink>>>,
    host: OnceLock<Arc<dyn ClientHost>>,
    /// The host app's own links (a phone's), when it has them.
    host_radios: OnceLock<Arc<dyn HostRadios>>,
    /// The app is in the background (a phone's): only the radios kept in the background are open.
    in_background: AtomicBool,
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

    pub(crate) fn host_radios(&self) -> Option<Arc<dyn HostRadios>> {
        self.host_radios.get().cloned()
    }

    /// Tells the host whether a radio open now is kept in the background.
    fn keep_background(&self) {
        let Some(radios) = self.host_radios() else { return };
        let wanted = moqui_lib::sync::lock(&self.links)
            .values()
            .any(|link| link.setting.background);
        radios.keep_in_background(wanted);
    }
}

/// The host app's own radio links (a phone's USB host and Bluetooth, CM10), set once before [`start`].
pub fn set_host_radios(client: &Client, radios: Arc<dyn HostRadios>) {
    if client.mesh.host_radios.set(radios).is_err() {
        tracing::warn!("The host's mesh radio links were already set");
    }
}

/// The kinds of radio this app offers, in the dialog's order.
fn kinds(client: &Client) -> Vec<String> {
    match client.mesh.host_radios() {
        Some(radios) => radios.kinds(),
        None if cfg!(feature = "mesh-serial") => vec!["serial".to_string(), "tcp".to_string()],
        None => vec!["tcp".to_string()],
    }
}

/// The app came to the front or went to the back (a phone's activity started or stopped, plans/archive/Chat-Mesh.md
/// §4.7): in the back only the radios kept in the background stay open; in front every account's radio opens again.
pub fn foreground(client: &Arc<Client>, in_front: bool) {
    client.mesh.in_background.store(!in_front, Ordering::SeqCst);
    if in_front {
        let ids: Vec<String> = moqui_lib::sync::lock(client.accounts())
            .list()
            .iter()
            .filter(|account| account.radio.is_some())
            .map(|account| account.id.clone())
            .collect();
        for id in ids {
            if client.mesh.link_of(&id).is_none() {
                apply(client, &id);
            }
        }
    } else {
        let closed: Vec<Arc<RadioLink>> = {
            let mut links = moqui_lib::sync::lock(&client.mesh.links);
            let ids: Vec<String> = links
                .iter()
                .filter(|(_, link)| !link.setting.background)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| links.remove(id)).collect()
        };
        for link in closed {
            link.stop();
        }
    }
    client.mesh.keep_background();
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
    let opened = match (setting, client.mesh.host()) {
        // a radio is the account's while it is signed in here: none for an account signed out; and on a phone in the
        // background only one kept there
        (Some(setting), Some(host))
            if client.keys().get(account).is_some()
                && (setting.background || !client.mesh.in_background.load(Ordering::SeqCst)) =>
        {
            RadioLink::open(client, host, account, setting).map(Some)
        }
        _ => Ok(None),
    };
    match opened {
        Ok(Some(link)) => {
            moqui_lib::sync::lock(&client.mesh.links).insert(account.to_string(), link);
        }
        Ok(None) => {}
        Err(err) => tracing::warn!("The mesh radio of {account} was not opened: {err}"),
    }
    client.mesh.keep_background();
}

/// Set an account's radio (none: no radio), save the accounts and open it.
///
/// # Errors
///
/// Returns an error for an account not here, a setting with no path or host, or accounts that cannot be saved.
pub fn set_radio(client: &Arc<Client>, account: &str, setting: Option<RadioSetting>) -> Result<(), String> {
    if let Some(setting) = &setting {
        let offered = kinds(client).contains(&setting.kind);
        match setting.kind.as_str() {
            _ if !offered => return Err(format!("This app has no {} radios", setting.kind)),
            "serial" if !setting.path.trim().is_empty() => {}
            // the phone's own links: a USB device or a Bluetooth radio, with what the platform asks first (the USB
            // permission, Bluetooth's permissions) asked now that the radio is added
            "usb" | "ble" if !setting.path.trim().is_empty() => match client.mesh.host_radios() {
                Some(radios) => radios.prepare(setting)?,
                None => return Err(format!("This app has no {} radios", setting.kind)),
            },
            "tcp" if !setting.host.trim().is_empty() && setting.port > 0 => {
                // a Wi-Fi radio has no password or encryption: anyone on its network can use it, so only a local one
                // (plans/archive/Chat-Mesh.md §4.2, as the server's radios)
                if !local_host(setting.host.trim()) {
                    return Err(
                        "A Wi-Fi radio is reached only on the local network: a private or loopback address, \
                        or a local name (.local, .lan, .home.arpa, .internal, or one with no dot)"
                            .to_string(),
                    );
                }
                // asked now that the radio is added, as the phone's other radios' permissions are
                crate::local_network::person_connects(setting.host.trim()).map_err(|err| err.to_string())?;
            }
            _ => return Err("A radio needs its port or device, or its host and port".to_string()),
        }
    }
    if let Some(setting) = &setting {
        // a position the radio advertises: in range, and on the desktop entered (a phone's comes from its share)
        let entered = setting.latitude_e6.zip(setting.longitude_e6);
        let in_range =
            entered.is_none_or(|(lat, lon)| lat.unsigned_abs() <= 90_000_000 && lon.unsigned_abs() <= 180_000_000);
        if !in_range {
            return Err("A position is a latitude from -90 to 90 and a longitude from -180 to 180".to_string());
        }
        if setting.position_out && entered.is_none() && client.mesh.host_radios().is_none() {
            return Err("Enter the position the radio is to advertise".to_string());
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

/// A fix of this device's location (a phone's location share, the feed its service hands Rust): kept for the account's
/// radio's own advert position when the user turned that on for it (CM16, [`position`]); dropped otherwise.
pub fn device_position(client: &Client, account: &str, latitude: f64, longitude: f64) {
    let Some(link) = client.mesh.link_of(account) else {
        return;
    };
    if !link.setting.position_out || !latitude.is_finite() || !longitude.is_finite() {
        return;
    }
    // millionths of a degree, MeshCore's unit; a value out of range is left out by the position's own check
    let e6 = |degrees: f64| (degrees * 1e6).round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    moqui_lib::sync::lock(&link.position).fix = Some((e6(latitude), e6(longitude)));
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

/// Whether the radio's link is one its private key may cross: serial or a phone's USB, or TCP to this machine written as
/// a loopback address (the server's rule for its radios' keys, CM8): another host's network could read it, and so
/// could a Bluetooth link whose pairing was not a secure one.
pub(crate) fn key_link(setting: &RadioSetting) -> bool {
    match setting.kind.as_str() {
        "serial" | "usb" => true,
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
    client.mesh.keep_background();
    key_replaced(client, account);
    linked
}

/// The device key of an account ends on its server, signed out or replaced by a new sign-in's: the command key made with it
/// ends there too, and is forgotten here. The radio stays linked.
pub fn key_replaced(client: &Client, account: &str) {
    if let Err(err) = client.keys().delete(&command_key_entry(account)) {
        tracing::warn!("The mesh command key of {account} was not removed from the key store: {err}");
    }
}

/// An account removed here: its radio closed and its mesh secrets forgotten.
pub fn forget(client: &Client, account: &str) {
    if let Some(link) = moqui_lib::sync::lock(&client.mesh.links).remove(account) {
        link.stop();
    }
    client.mesh.keep_background();
    for entry in [command_key_entry(account), radio_key_entry(account)] {
        if let Err(err) = client.keys().delete(&entry) {
            tracing::warn!("The mesh key {entry} was not removed from the key store: {err}");
        }
    }
}

/// The serial ports this computer lists, for the radio's setting (none in a build without `mesh-serial`).
pub fn ports() -> Vec<String> {
    #[cfg(feature = "mesh-serial")]
    return moqui_mesh::link::available_ports();
    #[cfg(not(feature = "mesh-serial"))]
    Vec::new()
}

/// The radios of `kind` there to choose, `{devices: [{address, name}]}`: the serial ports, or the host's USB devices
/// and Bluetooth radios (a phone's, CM10).
///
/// # Errors
///
/// A kind this app does not offer, or what stopped the host's look (a permission refused, Bluetooth off).
pub fn devices(client: &Client, kind: &str) -> Result<Value, String> {
    let devices = match (kind, client.mesh.host_radios()) {
        ("serial", None) => ports()
            .into_iter()
            .map(|port| json!({ "address": port, "name": port }))
            .collect(),
        (kind, Some(radios)) if kind != "tcp" && radios.kinds().iter().any(|k| k == kind) => radios.devices(kind)?,
        (kind, _) => return Err(format!("This app has no {kind} radios to look for")),
    };
    Ok(json!({ "devices": devices }))
}

/// How recently the server's radio must have been heard for the server to count as up while IP cannot reach it.
pub const SERVER_HEARD_RECENTLY_MS: i64 = 10 * 60_000;

/// Which path is down while the app is offline (plans/archive/Chat-Mesh.md §4.8, CM15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Down {
    /// IP fails, but the server's radio was heard within [`SERVER_HEARD_RECENTLY_MS`]: the server is up, the network
    /// to it is down.
    Network,
    /// IP fails and the account's radio, connected and linked, has not heard the server's radio lately: the server
    /// itself is likely down (or out of range).
    Server,
}

impl Down {
    /// `network` or `server`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Down::Network => "network",
            Down::Server => "server",
        }
    }
}

/// Which path is down: none while IP reaches the server (`ip_reached`, the public name or a local address), or while
/// there is no linked radio connected to tell by (`radio_up`); else the network when the server's radio was heard
/// within [`SERVER_HEARD_RECENTLY_MS`] of `now_ms`, the server when it was not.
#[must_use]
pub fn path_down(ip_reached: bool, radio_up: bool, server_heard_ms: Option<i64>, now_ms: i64) -> Option<Down> {
    if ip_reached || !radio_up {
        return None;
    }
    match server_heard_ms {
        Some(heard) if now_ms.saturating_sub(heard) <= SERVER_HEARD_RECENTLY_MS => Some(Down::Network),
        _ => Some(Down::Server),
    }
}

/// The radio of an account as the shell shows it: `{available, configured, setting, connected, link, radioName,
/// radioKey, linked, chatAddressId, commandKey, keyKept, batteryMv, serverHeardMs, lastError, directMax, follows
/// {chatRoomId: tag}, peerRooms, sharedPrefixMs, contactsError, down}`; `sharedPrefixMs` when a line was last left out
/// because its sender's prefix begins the keys of two of the radio's contacts, `contactsError` why the contacts are not
/// read, `down` ([`path_down`]) `network` or `server` while IP fails, else null.
pub fn status(client: &Client, account: &str) -> Value {
    let setting = moqui_lib::sync::lock(client.accounts())
        .get(account)
        .and_then(|account| account.radio.clone());
    let config = config_of(client, account);
    let key_kept = client.keys().get(&radio_key_entry(account)).is_some();
    let command_key = client.keys().get(&command_key_entry(account)).is_some();
    let kinds = kinds(client);
    // a phone keeps a radio in the background only with its foreground service, and polls only then
    let background_service = client.mesh.host_radios().is_some();
    let Some(link) = client.mesh.link_of(account) else {
        return json!({ "available": true, "configured": setting.is_some(), "setting": setting, "connected": false,
            "keyKept": key_kept, "commandKey": command_key, "directMax": config.direct_max, "kinds": kinds,
            "backgroundService": background_service });
    };
    let mut status = link.status(&config);
    status["available"] = json!(true);
    status["kinds"] = json!(kinds);
    status["backgroundService"] = json!(background_service);
    status["configured"] = json!(true);
    status["setting"] = json!(setting);
    status["keyKept"] = json!(key_kept);
    status["commandKey"] = json!(command_key);
    let radio_up = status["connected"].as_bool() == Some(true) && status["linked"].as_bool() == Some(true);
    let down = path_down(
        client.path_of(account) != crate::lan::Path::Offline,
        radio_up,
        status["serverHeardMs"].as_i64(),
        crate::store::now_ms(),
    );
    status["down"] = json!(down.map(Down::as_str));
    status
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "host_tests.rs"]
mod host_tests;
