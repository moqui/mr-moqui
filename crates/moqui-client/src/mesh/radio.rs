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

//! An account's radio while the app runs: the connection (moqui-mesh, with reconnect, opened by its network's driver,
//! [`super::driver`], and used through the network trait), and a thread that reads what the radio hears
//! (plans/archive/Chat-Mesh.md §4.7). The radio does not fetch its waiting messages by itself: the thread does
//! when the radio says some wait, and on a timer when the account's setting polls (on by default). What it hears:
//!
//! - from the server's radio: an answer to a line of the outbox (`~<ref> …`, the operation's `mesh` noted), a
//!   followed room's message (kept as a [`MESH_SERVER`] message of the room), the server's local addresses (`Here:
//!   ...`, sent unasked when they change: kept for the LAN path, CM15), or the radio's own answer (kept for the link,
//!   which waits on it);
//! - from the other person of a direct room (their key in the config's peers): kept as a [`MESH_PEER`] message, filed
//!   once IP returns;
//! - an acknowledgement of a send, handed to the sender waiting on it ([`RadioLink::wait_ack`]).
//!
//! Anything from another key is left alone (logged), and so is a message whose sender the radio does not tell from
//! another of its contacts ([`sender_of`]).

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_mesh::link::{Connector, Link, TcpConnector};
use moqui_mesh::{ConnectOptions, MeshEvent, MeshNetwork, NodeKey, SenderMatch};
use serde_json::{json, Value};

use super::line::{parse_server, ServerLine};
use super::MeshConfig;
use crate::account::RadioSetting;
use crate::app::{Client, ClientHost};
use crate::store::{MeshMessage, Store, MESH_PEER, MESH_SERVER};

/// How long the thread waits for an event before it looks at its timers.
const TICK: Duration = Duration::from_millis(250);
/// The server's own answers kept for a link to read.
const ANSWERS_KEPT: usize = 16;

/// What the thread learned, shared with the senders and the status.
#[derive(Default)]
struct Heard {
    /// Acknowledgement codes come in and not yet taken by their sender.
    acks: HashSet<u32>,
    /// The server radio's own answers (`Linked to …`), with when they came, the newest last.
    answers: VecDeque<(i64, String)>,
    /// When the server's radio was last heard, ms since the epoch.
    server_heard_ms: Option<i64>,
    /// When a line was last left out, as its sender's prefix begins the keys of two of the radio's contacts.
    shared_prefix_ms: Option<i64>,
    /// Why the radio's contacts were not read, so who sends to it is not known; none once they were.
    contacts_error: Option<String>,
    config: MeshConfig,
}

/// An account's open radio.
pub(crate) struct RadioLink {
    pub(crate) account: String,
    pub(crate) setting: RadioSetting,
    /// The radio, as its network's driver opened it.
    pub(crate) core: Box<dyn MeshNetwork>,
    heard: Mutex<Heard>,
    signal: Condvar,
    stop: AtomicBool,
    /// The radio's own advert position from this device (CM16, [`super::position`]).
    pub(crate) position: Mutex<super::position::State>,
}

fn now_ms() -> i64 {
    crate::store::now_ms()
}

/// Now, Unix seconds, as a line's sender timestamp.
pub(crate) fn now_secs() -> u32 {
    u32::try_from(now_ms() / 1000).unwrap_or(u32::MAX)
}

impl RadioLink {
    /// The radio of `setting` opened for `account`, with its thread.
    pub(crate) fn open(
        client: &Arc<Client>,
        host: Arc<dyn ClientHost>,
        account: &str,
        setting: RadioSetting,
    ) -> Result<Arc<Self>, String> {
        let options = ConnectOptions {
            app_name: "moqui-app".to_string(),
            // the thread fetches, when the radio says some wait and on its timer (plan §4.7, polling)
            auto_sync: false,
            ..ConnectOptions::default()
        };
        let driver = super::driver::of_setting(&setting);
        let connector: Box<dyn Connector> = match setting.kind.as_str() {
            #[cfg(feature = "mesh-serial")]
            "serial" => Box::new(moqui_mesh::link::SerialConnector::new(
                setting.path.trim(),
                driver.serial_baud(),
            )),
            "tcp" => Box::new(LocalTcp {
                host: setting.host.trim().to_string(),
                port: setting.port,
            }),
            // a phone's USB device or Bluetooth radio, on the app's own link (CM10)
            other => match client.mesh.host_radios().and_then(|radios| radios.connector(&setting)) {
                Some(connector) => Box::new(connector),
                None => return Err(format!("No radio of kind {other}")),
            },
        };
        let link = Arc::new(RadioLink {
            account: account.to_string(),
            setting,
            core: driver.open(connector, options),
            heard: Mutex::new(Heard {
                config: super::config_of(client, account),
                ..Heard::default()
            }),
            signal: Condvar::new(),
            stop: AtomicBool::new(false),
            position: Mutex::new(super::position::State::default()),
        });
        let running = Arc::clone(&link);
        let client = Arc::clone(client);
        std::thread::Builder::new()
            .name(format!("mesh-radio {account}"))
            .spawn(move || {
                let ran =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&client, host.as_ref(), &running)));
                if ran.is_err() {
                    tracing::error!(
                        "The mesh radio thread of {} panicked; the radio is closed",
                        running.account
                    );
                }
            })
            .map_err(|err| err.to_string())?;
        Ok(link)
    }

    /// Stop the thread; the radio's connection closes when the last holder lets it go.
    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.signal.notify_all();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// The radio's key (hex), once it has answered.
    pub(crate) fn own_key(&self) -> Option<String> {
        self.core.identity().map(|identity| identity.key.to_hex())
    }

    /// The server's mesh config as the radio knows it.
    pub(crate) fn config(&self) -> MeshConfig {
        moqui_lib::sync::lock(&self.heard).config.clone()
    }

    /// The server's config changed: kept, and the contacts brought up to it.
    pub(crate) fn config_changed(&self, config: MeshConfig) {
        moqui_lib::sync::lock(&self.heard).config = config;
        if self.core.is_connected() {
            self.keep_contacts();
        }
    }

    /// Note a tag the server gave for a room.
    pub(crate) fn learn_tag(&self, tag: i64, chat_room_id: &str) {
        let Some(own) = self.own_key() else { return };
        moqui_lib::sync::lock(&self.heard)
            .config
            .learn_tag(&own, tag, chat_room_id);
    }

    /// The server's radio and the direct rooms' people as favourite contacts of the radio: a direct message from a
    /// key that is not a contact cannot be read (CM0), and a send needs the contact. Each one apart.
    pub(crate) fn keep_contacts(&self) {
        let config = self.config();
        let radios = config.radios.iter().map(|(key, name)| (key.clone(), name.clone()));
        let peers = config
            .peers
            .iter()
            .flat_map(|peer| peer.keys.iter().map(|key| (key.clone(), peer.name.clone())));
        for (key, name) in radios.chain(peers) {
            let Some(node) = NodeKey::from_hex(&key) else { continue };
            if let Err(err) = self.core.keep_contact(&node, &name) {
                tracing::info!("Mesh radio of {}: {name} not kept as a contact: {err}", self.account);
            }
        }
    }

    /// Wait up to `timeout` for the acknowledgement `ack` of a send; true when it came.
    pub(crate) fn wait_ack(&self, ack: u32, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        let mut heard = moqui_lib::sync::lock(&self.heard);
        loop {
            if heard.acks.remove(&ack) {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || self.stopped() {
                return false;
            }
            heard = moqui_lib::sync::wait_timeout(&self.signal, heard, left).0;
        }
    }

    /// Wait up to `timeout` for an answer of the server's radio that came after `after_ms`; the first such.
    pub(crate) fn wait_answer(&self, after_ms: i64, timeout: Duration) -> Option<String> {
        let until = Instant::now() + timeout;
        let mut heard = moqui_lib::sync::lock(&self.heard);
        loop {
            if let Some((_, text)) = heard.answers.iter().find(|(at, _)| *at >= after_ms) {
                return Some(text.clone());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || self.stopped() {
                return None;
            }
            heard = moqui_lib::sync::wait_timeout(&self.signal, heard, left).0;
        }
    }

    /// The radio as the shell shows it ([`super::status`]).
    pub(crate) fn status(&self, config: &MeshConfig) -> Value {
        let connection = self.core.link_status();
        let own = self.own_key();
        let address = own.as_deref().and_then(|key| config.address(key));
        let heard = moqui_lib::sync::lock(&self.heard);
        let follows: serde_json::Map<String, Value> = own
            .as_deref()
            .map(|own| {
                heard
                    .config
                    .follows
                    .iter()
                    .filter(|follow| follow.key == own)
                    .map(|follow| (follow.chat_room_id.clone(), json!(follow.tag)))
                    .collect()
            })
            .unwrap_or_default();
        let peer_rooms: Vec<&str> = config
            .peers
            .iter()
            .filter(|peer| !peer.encrypted)
            .map(|peer| peer.chat_room_id.as_str())
            .collect();
        json!({
            "connected": connection.connected,
            "link": connection.link,
            "radioName": self.core.identity().map(|identity| identity.name),
            "radioKey": own.as_deref().map(fingerprint),
            "linked": address.is_some(),
            "chatAddressId": address.map(|address| address.chat_address_id.clone()),
            "serverRadio": config.radios.first().map(|(_, name)| name.clone()),
            "batteryMv": connection.battery_mv,
            "serverHeardMs": heard.server_heard_ms,
            "lastError": connection.last_error,
            "sharedPrefixMs": heard.shared_prefix_ms,
            "contactsError": heard.contacts_error,
            "poll": self.setting.poll,
            "directMax": config.direct_max,
            "follows": follows,
            "peerRooms": peer_rooms,
        })
    }

    fn note(&self, change: impl FnOnce(&mut Heard)) {
        change(&mut moqui_lib::sync::lock(&self.heard));
        self.signal.notify_all();
    }
}

/// A Wi-Fi radio reached only at local addresses: each connect resolves its host and connects to the loopback and
/// private addresses it gives, never another (a name that answers otherwise in between is not followed).
pub(crate) struct LocalTcp {
    pub(crate) host: String,
    pub(crate) port: u16,
}

impl Connector for LocalTcp {
    fn connect(&mut self) -> std::io::Result<Link> {
        use std::net::ToSocketAddrs;
        let addresses: Vec<std::net::SocketAddr> = (self.host.as_str(), self.port)
            .to_socket_addrs()?
            .filter(|address| super::local_ip(&address.ip()))
            .collect();
        if addresses.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{} is not on the local network", self.host),
            ));
        }
        TcpConnector::connect_to(&addresses, Duration::from_secs(5))
    }

    fn describe(&self) -> String {
        format!("tcp {}:{}", self.host, self.port)
    }
}

/// A key's first 8 bytes in groups of 4 hex digits, as the server shows a fingerprint.
pub(crate) fn fingerprint(key: &str) -> String {
    key.chars()
        .take(16)
        .collect::<Vec<_>>()
        .chunks(4)
        .map(|chunk| chunk.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The thread: events as they come, the waiting messages when the radio says so or the timer is due.
fn run(client: &Client, host: &dyn ClientHost, link: &RadioLink) {
    let mut last_fetch: Option<Instant> = None;
    let poll = Duration::from_secs(u64::from(link.setting.poll_seconds.max(1)));
    // a phone polls only with its foreground service, the radio kept in the background (plans/archive/Chat-Mesh.md
    // §4.7, decided 2026-12-01); otherwise its radio is read when it says messages wait
    let polls = link.setting.poll && (client.mesh.host_radios().is_none() || link.setting.background);
    while !link.stopped() && !client.is_stopped() {
        let mut fetch = false;
        match link.core.next_event(TICK) {
            Some(MeshEvent::Acknowledged { ack, .. }) => link.note(|heard| {
                heard.acks.insert(ack);
            }),
            Some(MeshEvent::MessagesWaiting) => fetch = true,
            Some(MeshEvent::Connected { .. }) => {
                link.keep_contacts();
                fetch = true;
            }
            Some(MeshEvent::Direct {
                from,
                sender_key,
                sent_at,
                text,
                ..
            }) => heard(client, host, link, (&from, sender_key.as_ref()), sent_at, &text),
            Some(_) | None => {}
        }
        // the radio's own advert position, where the user turned it on (CM16)
        if link.core.is_connected() {
            super::position::step(client, link, now_ms());
        }
        let due = polls && last_fetch.is_none_or(|at| at.elapsed() >= poll);
        if (fetch || due) && link.core.is_connected() {
            last_fetch = Some(Instant::now());
            match link.core.fetch_waiting() {
                Ok(events) => {
                    for event in events {
                        if let MeshEvent::Direct {
                            from,
                            sender_key,
                            sent_at,
                            text,
                            ..
                        } = event
                        {
                            heard(client, host, link, (&from, sender_key.as_ref()), sent_at, &text);
                        }
                    }
                }
                Err(err) => tracing::debug!("Mesh radio of {}: waiting messages not read: {err}", link.account),
            }
        }
    }
}

/// The key (hex) of a direct message's sender, by which it is the server's radio's or a peer's: the one the network
/// authenticated, else the one contact of the radio `from` is the prefix of, as the server resolves it. A prefix that
/// is no contact's stands for itself; none when it is two contacts', or the radio does not say.
fn sender_of(link: &RadioLink, from: &NodeKey, sender_key: Option<&NodeKey>) -> Option<String> {
    if let Some(key) = sender_key {
        return Some(key.to_hex());
    }
    let mut resolved = link.core.resolve_sender(from);
    if resolved.is_err() {
        resolved = link.core.resolve_sender(from);
    }
    let contacts_error = resolved.as_ref().err().map(ToString::to_string);
    let is_shared = matches!(resolved, Ok(SenderMatch::Ambiguous));
    link.note(|heard| {
        heard.contacts_error = contacts_error;
        if is_shared {
            heard.shared_prefix_ms = Some(now_ms());
        }
    });
    match resolved {
        Ok(SenderMatch::One { key, .. }) => Some(key.to_hex()),
        Ok(SenderMatch::None) => Some(from.to_hex()),
        Ok(SenderMatch::Ambiguous) => {
            tracing::warn!(
                "Mesh radio of {}: a message from {}, which begins the keys of two of its contacts, is left out",
                link.account,
                from.to_hex()
            );
            None
        }
        Err(err) => {
            tracing::warn!(
                "Mesh radio of {}: a message is left out, as who sent it was not read: {err}",
                link.account
            );
            None
        }
    }
}

/// A direct message the radio heard, from the key whose prefix is `from` (or `sender_key`, where the network gives it).
fn heard(
    client: &Client,
    host: &dyn ClientHost,
    link: &RadioLink,
    (from, sender_key): (&NodeKey, Option<&NodeKey>),
    sent_at: u32,
    text: &str,
) {
    let Some(prefix) = sender_of(link, from, sender_key) else {
        return;
    };
    let config = link.config();
    let own = link.own_key().unwrap_or_default();
    let changed = if let Some((server_key, _)) = config.server_radio(&prefix) {
        link.note(|heard| heard.server_heard_ms = Some(now_ms()));
        from_server(client, link, &config, &own, server_key, sent_at, text)
    } else if let Some((peer, key)) = config.peer(&prefix) {
        if peer.encrypted {
            // as sending leaves it out: nothing in an end-to-end encrypted room comes past its encryption
            tracing::info!(
                "Mesh radio of {}: a message from {prefix} is left out, as its room is end-to-end encrypted",
                link.account
            );
            return;
        }
        // the other app's message carries its reference first (`~<ref> text`); a person's own app's does not
        let (reference, text) = match text.strip_prefix('~').and_then(|rest| rest.split_once(' ')) {
            Some((reference, rest))
                if reference.len() == super::line::REF_LEN && reference.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                (Some(reference.to_ascii_lowercase()), rest)
            }
            _ => (None, text),
        };
        let message = MeshMessage {
            id: 0,
            chat_room_id: peer.chat_room_id.clone(),
            source: MESH_PEER.to_string(),
            sender_key: key.to_string(),
            sender_name: peer.name.clone(),
            sent_at: i64::from(sent_at),
            text: text.to_string(),
            heard_ms: now_ms(),
            reference,
        };
        keep(client, link, &message)
    } else {
        tracing::info!(
            "Mesh radio of {}: a message from {prefix}, not the server's radio or a peer's",
            link.account
        );
        false
    };
    if changed {
        host.notify_pages(&link.account, &json!({ "kind": "changed" }));
    }
}

fn keep(client: &Client, link: &RadioLink, message: &MeshMessage) -> bool {
    match client.with_store(&link.account, |store| store.mesh_keep(message)) {
        Some(Ok(added)) => added,
        Some(Err(err)) => {
            tracing::warn!("Mesh radio of {}: a message heard was not kept: {err}", link.account);
            false
        }
        None => false,
    }
}

/// A line of the server's radio; whether the store changed.
fn from_server(
    client: &Client,
    link: &RadioLink,
    config: &MeshConfig,
    own: &str,
    server_key: &str,
    sent_at: u32,
    text: &str,
) -> bool {
    match parse_server(text) {
        ServerLine::Posted {
            reference,
            event_seq,
            tag,
        } => {
            let noted = client
                .with_store(&link.account, |store| {
                    note_op(
                        store,
                        &reference,
                        json!({ "state": "acked", "eventSeq": event_seq, "tag": tag }),
                    )
                })
                .flatten();
            if let (Some(room), Some(tag)) = (&noted, tag) {
                link.learn_tag(tag, room);
            }
            noted.is_some()
        }
        ServerLine::Refused { reference, reason } => client
            .with_store(&link.account, |store| {
                note_op(store, &reference, json!({ "state": "refused", "reason": reason }))
            })
            .flatten()
            .is_some(),
        ServerLine::Room { tag, sender, text } => {
            let Some(follow) = config.room_of(own, tag) else {
                tracing::info!(
                    "Mesh radio of {}: a line of room {tag}, which it does not know",
                    link.account
                );
                return false;
            };
            let sender = if sender.is_empty() && tag == 0 {
                follow.room_name.clone()
            } else {
                sender
            };
            let message = MeshMessage {
                id: 0,
                chat_room_id: follow.chat_room_id.clone(),
                source: MESH_SERVER.to_string(),
                sender_key: server_key.to_string(),
                sender_name: sender,
                sent_at: i64::from(sent_at),
                text,
                heard_ms: now_ms(),
                reference: None,
            };
            keep(client, link, &message)
        }
        // the server's local addresses (§4.8, CM15), asked or unasked: the LAN path tries them next, its pin checked
        ServerLine::Where(addresses) => {
            if !client.addresses_heard(&link.account, &addresses) {
                tracing::info!(
                    "Mesh radio of {}: the server's addresses came, but the account has no pin to check them by",
                    link.account
                );
            }
            false
        }
        ServerLine::Other(text) => {
            link.note(|heard| {
                heard.answers.push_back((now_ms(), text));
                while heard.answers.len() > ANSWERS_KEPT {
                    heard.answers.pop_front();
                }
            });
            false
        }
    }
}

/// The outbox operation whose line carried `reference` (the short form of its `clientRef`): its payload's `mesh`
/// changed by `change`, made when the answer came before the send's own note (an acknowledgement lost, or the
/// answer quicker than the flusher); the room it is of.
pub(crate) fn note_op(store: &Store, reference: &str, change: Value) -> Option<String> {
    for op in store.outbox_list() {
        if op.kind != crate::sync::outbox::CHAT_SEND || super::line::short_ref(&op.id) != reference {
            continue;
        }
        let mut payload: Value = serde_json::from_str(&op.payload).unwrap_or_default();
        if !payload["mesh"].is_object() {
            payload["mesh"] = json!({ "ref": reference });
        }
        if let (Some(mesh), Some(change)) = (payload["mesh"].as_object_mut(), change.as_object()) {
            for (name, value) in change {
                mesh.insert(name.clone(), value.clone());
            }
        }
        if let Err(err) = store.outbox_set_payload(&op.id, &payload.to_string()) {
            tracing::warn!("Outbox {}: the mesh's answer was not kept: {err}", op.id);
        }
        return payload["chatRoomId"].as_str().map(str::to_string);
    }
    None
}
