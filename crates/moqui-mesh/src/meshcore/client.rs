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

//! [`MeshCore`]: the [`MeshNetwork`] trait over a companion radio's [`Connection`], with the contact cache that
//! resolves a 6-byte key prefix (plan §4.3: a prefix two keys share is refused). The radio itself names a sender, and
//! picks a send's recipient, by that prefix alone (`CMD_SEND_TXT_MSG` takes the first contact that matches), so a
//! contact whose key shares an admin's 48-bit prefix could read what is meant for the admin, or post as them. Both
//! ways are checked against the radio's contacts as they are now: the connection applies the radio's new-contact and
//! deleted-contact pushes to the cache, and each check first reads the contacts changed since the last read.

use std::time::Duration;

use sha2::{Digest, Sha256};

use super::command::{Command, DataRoute, StatsKind};
use super::connection::{Connection, LinkEvent, Merged};
use super::consts::{CHANNEL_SECRET_SIZE, MAX_GROUP_DATA_LENGTH, MAX_TEXT_LEN, PREFIX_SIZE};
use super::event::{
    AdvertType, Contact, ContactMessage, ErrorCode, Event, PublicKey, SecretKey, SelfInfo, Stats, TextType,
};
use super::session::{ExchangeError, Reply};
use crate::network::{
    AckModel, AirtimeSource, AuthorPrefix, ChannelRef, DirectSend, Identity, LinkStatus, MeshContact, MeshError,
    MeshEvent, MeshNetwork, NetworkId, NetworkTraits, NodeKey, NodeKind, PacketMark, PrivateKey, RadioSettings,
    RadioState, SenderMatch,
};

/// MeshCore's traits (CM0): 160 bytes of text in a direct message (two fewer from the fourth attempt, which carries
/// more of its own) and on a channel with the sender's name, which the sending radio puts in the text; an
/// acknowledgement for each direct message, the radio holding 8 at once; the private key exported and imported by
/// the default builds; positions in adverts; airtime estimated from the region preset, with the radio's own count
/// from protocol v8.
pub const TRAITS: NetworkTraits = NetworkTraits {
    direct_text_max: MAX_TEXT_LEN,
    direct_text_max_late: MAX_TEXT_LEN - 2,
    channel_text_max: MAX_TEXT_LEN,
    ack: AckModel::PerMessage { window: 8 },
    ack_wait: Duration::from_secs(15),
    channel_sender_in_text: true,
    custody: true,
    positions: true,
    airtime: AirtimeSource::PresetEstimate,
    signed_senders: false,
};

/// The secret of a hashtag channel: the first 16 bytes of SHA-256 of its name with its `#` (companion protocol
/// document, "Hashtag Channels"). Anyone who guesses the name reads it.
pub fn hashtag_secret(name: &str) -> [u8; CHANNEL_SECRET_SIZE] {
    let tagged = if name.starts_with('#') {
        name.to_string()
    } else {
        format!("#{name}")
    };
    let digest = Sha256::digest(tagged.as_bytes());
    let mut secret = [0; CHANNEL_SECRET_SIZE];
    secret.copy_from_slice(&digest[..CHANNEL_SECRET_SIZE]);
    secret
}

/// What a 6-byte prefix resolves to among the radio's contacts.
#[derive(Clone, Debug, PartialEq)]
pub enum PrefixMatch {
    One(Contact),
    None,
    /// Two or more contacts share it; the sender cannot be told (plan §4.3, §4.6 item 7).
    Ambiguous,
}

/// A MeshCore companion radio as a [`MeshNetwork`].
pub struct MeshCore {
    connection: Connection,
}

impl MeshCore {
    pub fn new(connection: Connection) -> Self {
        MeshCore { connection }
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Sends any command; for what the trait does not cover.
    pub fn request(&self, command: Command) -> Result<Reply, MeshError> {
        self.connection.request(command).map_err(mesh_error)
    }

    /// The radio's own identity and settings as of its last app start.
    pub fn self_info(&self) -> Option<SelfInfo> {
        self.connection.status().self_info
    }

    /// Reads all the radio's contacts, and keeps them for [`MeshCore::resolve_prefix`].
    pub fn refresh_contacts(&self) -> Result<Vec<Contact>, MeshError> {
        // A read that spans a reconnect (perhaps to another radio), or outlives more deletions than are remembered,
        // is read again.
        let mut last = Merged::OtherLink;
        for _ in 0..3 {
            let mark = self.connection.contact_cache().mark();
            let (contacts, newest) = self.read_contacts(None)?;
            let mut cache = self.connection.contact_cache();
            last = cache.merge(mark, contacts.clone(), newest);
            match last {
                Merged::Complete => {
                    cache.complete = true;
                    return Ok(contacts);
                }
                // A contact deleted during the read was left out, and is left out of the answer too; the cache stays
                // incomplete, for the next check.
                Merged::Partial => {
                    let mut contacts = contacts;
                    contacts.retain(|c| cache.contacts.contains_key(&c.key));
                    return Ok(contacts);
                }
                Merged::OtherLink | Merged::Forgotten => {}
            }
        }
        Err(not_merged(last))
    }

    /// Brings the cache up to the radio's contacts: all of them once per link; then those changed since the newest
    /// seen (from a second before it, as the radio's `since` is strict and a contact may be added in that second),
    /// and each contact the radio pushed an advert for, read by its key (so a contact the radio stamped with a time
    /// before the newest is not missed). The cache only grows from a read: a contact deleted without the radio's push
    /// stays, which can only make a prefix ambiguous, never resolve it to the wrong contact.
    fn sync_contacts(&self) -> Result<(), MeshError> {
        for _ in 0..3 {
            let (complete, newest, mark, pending) = {
                let mut cache = self.connection.contact_cache();
                (
                    cache.complete,
                    cache.newest,
                    cache.mark(),
                    std::mem::take(&mut cache.pending),
                )
            };
            if !complete {
                return self.refresh_contacts().map(|_| ());
            }
            let (contacts, newest) = match self.read_changed(newest, &pending) {
                Ok(read) => read,
                Err(e) => {
                    // Not read: the next check reads all the contacts, the pushed keys among them.
                    let mut cache = self.connection.contact_cache();
                    cache.complete = false;
                    cache.restore_pending(mark, pending);
                    return Err(e);
                }
            };
            let mut cache = self.connection.contact_cache();
            match cache.merge(mark, contacts, newest) {
                Merged::Complete | Merged::Partial => return Ok(()),
                // The cache is marked incomplete; the keys wait for the read of all that comes next.
                Merged::Forgotten => cache.restore_pending(mark, pending),
                // Another link's cache: these keys were another radio's.
                Merged::OtherLink => {}
            }
        }
        Err(MeshError::NotConnected)
    }

    /// The contacts changed since `newest`, and those of `keys`.
    fn read_changed(&self, newest: u32, keys: &[PublicKey]) -> Result<(Vec<Contact>, u32), MeshError> {
        let (mut contacts, newest) = self.read_contacts(Some(newest.saturating_sub(1)))?;
        for key in keys {
            match self.request(Command::GetContactByKey(*key)) {
                Ok(Reply::Frame(Event::Contact(contact))) => contacts.push(contact),
                // Gone already; its deletion push says so.
                Err(MeshError::UnknownNode) => {}
                Ok(other) => return Err(unexpected_reply(&other)),
                Err(e) => return Err(e),
            }
        }
        Ok((contacts, newest))
    }

    fn read_contacts(&self, since: Option<u32>) -> Result<(Vec<Contact>, u32), MeshError> {
        match self.request(Command::GetContacts { since })? {
            Reply::Contacts { contacts, newest } => Ok((contacts, newest)),
            Reply::Frame(other) => Err(unexpected(&other)),
        }
    }

    /// The contact a received message's prefix names, checked against the radio's contacts as they are now.
    pub fn resolve_prefix(&self, prefix: &[u8; PREFIX_SIZE]) -> Result<PrefixMatch, MeshError> {
        self.sync_contacts()?;
        let cache = self.connection.contact_cache();
        let mut found = cache.contacts.values().filter(|c| c.key.0.starts_with(prefix));
        Ok(match (found.next(), found.next()) {
            (Some(one), None) => PrefixMatch::One(one.clone()),
            (None, _) => PrefixMatch::None,
            (Some(_), Some(_)) => PrefixMatch::Ambiguous,
        })
    }

    /// Makes `key` a favourite contact of the radio, named `name` when it is new (plan §4.3: the server's radio holds
    /// every registered address, CM0). A known contact keeps its route and name and gains the favourite flag; one that
    /// has it already is not written again. True when the radio was changed.
    pub fn keep_contact(&self, key: &NodeKey, name: &str) -> Result<bool, MeshError> {
        let key = public_key(key)?;
        let known = match self.request(Command::GetContactByKey(key)) {
            Ok(Reply::Frame(Event::Contact(contact))) => Some(contact),
            Err(MeshError::UnknownNode) => None,
            Ok(other) => return Err(unexpected_reply(&other)),
            Err(e) => return Err(e),
        };
        let contact = match known {
            Some(contact) if contact.flags & Contact::FAVOURITE != 0 => return Ok(false),
            Some(mut contact) => {
                contact.flags |= Contact::FAVOURITE;
                contact
            }
            None => Contact {
                key,
                kind: AdvertType::Chat,
                flags: Contact::FAVOURITE,
                out_path_len: super::consts::PATH_LEN_NONE,
                out_path: Vec::new(),
                name: name.to_string(),
                last_advert: 0,
                lat_e6: 0,
                lon_e6: 0,
                last_modified: 0,
            },
        };
        self.ok(Command::AddUpdateContact(Box::new(contact)))?;
        // read again at the next check, so a prefix it shares with another is seen
        self.connection.contact_cache().heard(key);
        Ok(true)
    }

    /// Exports the radio's private key (plan §4.12), where its build allows.
    pub fn export_private_key(&self) -> Result<SecretKey, MeshError> {
        match self.request(Command::ExportPrivateKey)? {
            Reply::Frame(Event::PrivateKey(key)) => Ok(key),
            Reply::Frame(other) => Err(unexpected(&other)),
            Reply::Contacts { .. } => Err(MeshError::Refused("unexpected contact list".to_string())),
        }
    }

    /// Gives a replacement radio the key an export gave. The firmware takes it at once (`MyMesh.cpp`, its contacts'
    /// shared secrets made again); the radio's self info is then read again, so [`MeshNetwork::identity`] gives the key
    /// it has now. A self info that does not come is left to the next connect, and the import still stands.
    pub fn import_private_key(&self, key: SecretKey) -> Result<(), MeshError> {
        self.request(Command::ImportPrivateKey(key))?;
        if let Ok(Reply::Frame(Event::SelfInfo(info))) = self.request(Command::AppStart {
            app_name: "moqui".to_string(),
        }) {
            self.connection.update_status(|s| s.self_info = Some(*info));
        }
        Ok(())
    }

    /// A channel message on slot `channel`; the radio sends `our name: text`.
    pub fn send_channel(&self, channel: u8, text: &str, sent_at: u32) -> Result<(), MeshError> {
        // The radio sends `name: text` within its limit and cuts the rest silently; refuse instead.
        let name_len = self.connection.status().self_info.map_or(0, |i| i.name.len());
        let max = MAX_TEXT_LEN.saturating_sub(name_len + 2);
        if text.len() > max {
            return Err(MeshError::TooLong { len: text.len(), max });
        }
        self.ok(Command::SendChannelText {
            channel,
            timestamp: sent_at,
            text: text.to_string(),
        })
    }

    /// A channel datagram on slot `channel` with its data type.
    pub fn send_data(&self, channel: u8, data_type: u16, payload: &[u8]) -> Result<(), MeshError> {
        if payload.len() > MAX_GROUP_DATA_LENGTH {
            return Err(MeshError::TooLong {
                len: payload.len(),
                max: MAX_GROUP_DATA_LENGTH,
            });
        }
        self.ok(Command::SendChannelData {
            channel,
            route: DataRoute::Flood,
            data_type,
            payload: payload.to_vec(),
        })
    }

    /// Sets a channel slot's name and secret.
    pub fn set_channel(&self, index: u8, name: &str, secret: [u8; CHANNEL_SECRET_SIZE]) -> Result<(), MeshError> {
        self.request(Command::SetChannel {
            index,
            name: name.to_string(),
            secret,
        })
        .map(|_| ())
    }

    /// Sets the position the radio advertises.
    pub fn set_position(&self, lat: f64, lon: f64) -> Result<(), MeshError> {
        let lat_e6 = (lat * 1e6).round() as i32;
        let lon_e6 = (lon * 1e6).round() as i32;
        self.request(Command::SetAdvertPosition { lat_e6, lon_e6 })?;
        self.connection.update_status(|s| {
            if let Some(info) = s.self_info.as_mut() {
                (info.lat_e6, info.lon_e6) = (lat_e6, lon_e6);
            }
        });
        Ok(())
    }

    fn ok(&self, command: Command) -> Result<(), MeshError> {
        self.request(command).map(|_| ())
    }
}

/// Why a read of the contacts could not be kept.
fn not_merged(merged: Merged) -> MeshError {
    match merged {
        Merged::Forgotten => MeshError::Refused("the radio's contacts changed faster than they could be read".into()),
        _ => MeshError::NotConnected,
    }
}

fn unexpected_reply(reply: &Reply) -> MeshError {
    MeshError::Refused(format!("unexpected answer {reply:?}"))
}

fn mesh_error(error: ExchangeError) -> MeshError {
    match error {
        ExchangeError::NotConnected => MeshError::NotConnected,
        ExchangeError::Timeout => MeshError::Timeout,
        ExchangeError::Disabled | ExchangeError::Radio(ErrorCode::UnsupportedCommand) => MeshError::Unsupported,
        ExchangeError::Radio(ErrorCode::NotFound) => MeshError::UnknownNode,
        ExchangeError::Radio(code) => MeshError::Refused(format!("{code:?}")),
        ExchangeError::TooLong(len) => MeshError::TooLong {
            len,
            max: super::consts::MAX_FRAME_SIZE,
        },
        ExchangeError::TooManyContacts => MeshError::Refused(error.to_string()),
    }
}

fn unexpected(event: &Event) -> MeshError {
    MeshError::Refused(format!("unexpected answer {event:?}"))
}

fn node_kind(kind: AdvertType) -> NodeKind {
    match kind {
        AdvertType::Chat => NodeKind::Person,
        AdvertType::Repeater => NodeKind::Repeater,
        AdvertType::Room => NodeKind::Room,
        AdvertType::Sensor => NodeKind::Sensor,
        AdvertType::None | AdvertType::Other(_) => NodeKind::Unknown,
    }
}

/// A contact in the trait's terms.
pub fn mesh_contact(contact: &Contact) -> MeshContact {
    MeshContact {
        key: NodeKey(contact.key.0.to_vec()),
        name: contact.name.clone(),
        kind: node_kind(contact.kind),
        hops: contact.hops(),
        last_heard: (contact.last_modified != 0).then_some(contact.last_modified),
        position: contact.position(),
    }
}

fn identity(info: &SelfInfo) -> Identity {
    Identity {
        key: NodeKey(info.key.0.to_vec()),
        name: info.name.clone(),
    }
}

/// An event in the trait's terms; `None` for what the trait does not carry (replies nobody waited for, raw logs).
pub fn mesh_event(event: LinkEvent) -> Option<MeshEvent> {
    let event = match event {
        LinkEvent::Connected { self_info, .. } => {
            return Some(MeshEvent::Connected {
                identity: identity(&self_info),
            })
        }
        LinkEvent::Disconnected { reason } => return Some(MeshEvent::Disconnected { reason }),
        LinkEvent::Event(event) => event,
    };
    Some(match event {
        // Only plain text is a direct message from its sender; CLI traffic between radios is not chat.
        Event::ContactMessage(m) if m.kind == TextType::Plain => MeshEvent::Direct {
            from: NodeKey(m.from.to_vec()),
            // the radios authenticate the sender; its prefix is resolved among the contacts (resolve_sender)
            sender_key: None,
            sent_at: m.sender_timestamp,
            mark: PacketMark::SenderTime,
            text: m.text,
            hops: super::event::path_hops(m.path_len),
            snr: m.snr,
        },
        // A room server relaying another author's post (`BaseChatMesh.cpp` 290-295).
        Event::ContactMessage(ContactMessage {
            from,
            path_len,
            kind: TextType::SignedPlain,
            sender_timestamp,
            author_prefix: Some(author),
            text,
            snr,
        }) => MeshEvent::RoomPost {
            room: NodeKey(from.to_vec()),
            author: AuthorPrefix(author.to_vec()),
            posted_at: sender_timestamp,
            text,
            hops: super::event::path_hops(path_len),
            snr,
        },
        Event::ChannelMessage(m) => MeshEvent::Channel {
            channel: ChannelRef::Slot(m.channel),
            // the sender's name is in the text, as its radio put it
            from: None,
            sent_at: m.sender_timestamp,
            mark: PacketMark::SenderTime,
            text: m.text,
            hops: super::event::path_hops(m.path_len),
            snr: m.snr,
        },
        Event::ChannelData(d) => MeshEvent::Data {
            channel: ChannelRef::Slot(d.channel),
            app: u32::from(d.data_type),
            payload: d.payload,
            hops: super::event::path_hops(d.path_len),
            snr: Some(d.snr),
        },
        Event::SendConfirmed { ack, round_trip_ms } => MeshEvent::Acknowledged {
            ack,
            round_trip: Duration::from_millis(u64::from(round_trip_ms)),
        },
        Event::Advert(key) => MeshEvent::Advert {
            key: NodeKey(key.0.to_vec()),
            not_stored: None,
        },
        // The firmware sends the whole contact only for a node it did not store (`BaseChatMesh.cpp` 156-182).
        Event::NewAdvert(contact) => MeshEvent::Advert {
            key: NodeKey(contact.key.0.to_vec()),
            not_stored: Some(mesh_contact(&contact)),
        },
        Event::PathUpdated(key) => MeshEvent::PathUpdated {
            key: NodeKey(key.0.to_vec()),
        },
        Event::MessagesWaiting => MeshEvent::MessagesWaiting,
        Event::ContactsFull => MeshEvent::ContactsFull,
        _ => return None,
    })
}

fn public_key(key: &NodeKey) -> Result<PublicKey, MeshError> {
    Ok(PublicKey(
        key.0.as_slice().try_into().map_err(|_| MeshError::UnknownNode)?,
    ))
}

impl MeshNetwork for MeshCore {
    fn network(&self) -> NetworkId {
        NetworkId::MeshCore
    }

    fn traits(&self) -> NetworkTraits {
        TRAITS
    }

    fn link_status(&self) -> LinkStatus {
        let status = self.connection.status();
        LinkStatus {
            connected: status.connected,
            link: status.link,
            connects: status.connects,
            last_frame: status.last_frame,
            battery_mv: status.battery_mv,
            last_error: status.last_error,
        }
    }

    /// A direct message names its sender by the first 6 bytes of its key: a prefix two contacts share is refused.
    fn resolve_sender(&self, from: &NodeKey) -> Result<SenderMatch, MeshError> {
        let Ok(prefix) = <[u8; PREFIX_SIZE]>::try_from(from.0.as_slice()) else {
            return Ok(SenderMatch::None);
        };
        Ok(match self.resolve_prefix(&prefix)? {
            PrefixMatch::One(contact) => SenderMatch::One {
                key: NodeKey(contact.key.0.to_vec()),
                name: contact.name,
            },
            PrefixMatch::None => SenderMatch::None,
            PrefixMatch::Ambiguous => SenderMatch::Ambiguous,
        })
    }

    fn keep_contact(&self, key: &NodeKey, name: &str) -> Result<(), MeshError> {
        MeshCore::keep_contact(self, key, name).map(|_| ())
    }

    fn set_position(&self, lat: f64, lon: f64) -> Result<(), MeshError> {
        MeshCore::set_position(self, lat, lon)
    }

    fn own_position(&self) -> Option<(i32, i32)> {
        self.self_info().map(|info| (info.lat_e6, info.lon_e6))
    }

    fn export_private_key(&self) -> Result<PrivateKey, MeshError> {
        MeshCore::export_private_key(self).map(|key| PrivateKey::from_slice(key.expose()))
    }

    /// Refused before the radio is asked when it is not a MeshCore key (64 bytes).
    fn import_private_key(&self, key: PrivateKey) -> Result<(), MeshError> {
        let key = SecretKey::from_slice(key.expose()).ok_or(MeshError::InvalidKey)?;
        MeshCore::import_private_key(self, key)
    }

    fn identity(&self) -> Option<Identity> {
        self.connection.status().self_info.as_ref().map(identity)
    }

    fn is_connected(&self) -> bool {
        self.connection.is_connected()
    }

    fn contacts(&self) -> Result<Vec<MeshContact>, MeshError> {
        Ok(self.refresh_contacts()?.iter().map(mesh_contact).collect())
    }

    /// Refused unless `to` is a full key and the only contact with its prefix right now, since the radio sends to
    /// the first contact matching the prefix. A contact added between this check and the send is not caught.
    fn send_direct(&self, to: &NodeKey, text: &str, sent_at: u32, attempt: u8) -> Result<DirectSend, MeshError> {
        if text.is_empty() {
            return Err(MeshError::Empty);
        }
        if text.len() > MAX_TEXT_LEN {
            return Err(MeshError::TooLong {
                len: text.len(),
                max: MAX_TEXT_LEN,
            });
        }
        let key = public_key(to)?;
        match self.resolve_prefix(&key.prefix())? {
            PrefixMatch::One(contact) if contact.key == key => {}
            PrefixMatch::One(_) | PrefixMatch::None => return Err(MeshError::UnknownNode),
            PrefixMatch::Ambiguous => return Err(MeshError::AmbiguousNode),
        }
        let command = Command::SendText {
            kind: TextType::Plain,
            attempt,
            timestamp: sent_at,
            to: key.prefix(),
            text: text.to_string(),
        };
        match self.request(command)? {
            Reply::Frame(Event::Sent {
                flood,
                expected_ack,
                timeout_ms,
            }) => Ok(DirectSend {
                ack: expected_ack,
                flood,
                timeout: Duration::from_millis(u64::from(timeout_ms)),
            }),
            Reply::Frame(other) => Err(unexpected(&other)),
            Reply::Contacts { .. } => Err(MeshError::Refused("unexpected contact list".to_string())),
        }
    }

    fn reset_route(&self, to: &NodeKey) -> Result<(), MeshError> {
        self.ok(Command::ResetPath(public_key(to)?))
    }

    /// A channel by its slot; MeshCore has no named groups.
    fn send_channel(&self, channel: &ChannelRef, text: &str, sent_at: u32) -> Result<(), MeshError> {
        match channel {
            ChannelRef::Slot(slot) => MeshCore::send_channel(self, *slot, text, sent_at),
            ChannelRef::Group(_) => Err(MeshError::Unsupported),
        }
    }

    /// A data type is 16 bits on MeshCore.
    fn send_data(&self, channel: &ChannelRef, app: u32, payload: &[u8]) -> Result<(), MeshError> {
        let ChannelRef::Slot(slot) = channel else {
            return Err(MeshError::Unsupported);
        };
        let data_type = u16::try_from(app).map_err(|_| MeshError::Unsupported)?;
        MeshCore::send_data(self, *slot, data_type, payload)
    }

    fn next_event(&self, wait: Duration) -> Option<MeshEvent> {
        let until = std::time::Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            let event = self.connection.next_event(left)?;
            if let Some(event) = mesh_event(event) {
                return Some(event);
            }
        }
    }

    fn fetch_waiting(&self) -> Result<Vec<MeshEvent>, MeshError> {
        let mut out = Vec::new();
        loop {
            match self.request(Command::SyncNextMessage)? {
                Reply::Frame(Event::NoMoreMessages) => return Ok(out),
                Reply::Frame(event) => out.extend(mesh_event(LinkEvent::Event(event))),
                Reply::Contacts { .. } => return Ok(out),
            }
        }
    }

    fn radio_state(&self) -> Result<RadioState, MeshError> {
        let battery_mv = match self.request(Command::GetBattery)? {
            Reply::Frame(Event::Battery { millivolts, .. }) => Some(millivolts),
            _ => None,
        };
        let mut heard: Vec<MeshContact> = self.refresh_contacts()?.iter().map(mesh_contact).collect();
        heard.sort_by_key(|c| std::cmp::Reverse(c.last_heard));
        // Older firmware has no statistics; the adapter then estimates airtime itself (plan §4.4).
        let (airtime_tx_secs, airtime_rx_secs) = match self.request(Command::GetStats(StatsKind::Radio)) {
            Ok(Reply::Frame(Event::Stats(Stats::Radio {
                tx_air_secs,
                rx_air_secs,
                ..
            }))) => (Some(tx_air_secs), Some(rx_air_secs)),
            _ => (None, None),
        };
        Ok(RadioState {
            connected: self.is_connected(),
            battery_mv,
            heard,
            airtime_tx_secs,
            airtime_rx_secs,
        })
    }

    fn radio_settings(&self) -> Result<RadioSettings, MeshError> {
        // The app start answers with the region preset; ask again for the current values.
        let info = match self.request(Command::AppStart {
            app_name: "moqui".to_string(),
        })? {
            Reply::Frame(Event::SelfInfo(info)) => info,
            Reply::Frame(other) => return Err(unexpected(&other)),
            Reply::Contacts { .. } => return Err(MeshError::Refused("unexpected contact list".to_string())),
        };
        let clock = match self.request(Command::GetDeviceTime)? {
            Reply::Frame(Event::CurrentTime(secs)) => Some(secs),
            _ => None,
        };
        Ok(RadioSettings {
            name: info.name,
            clock,
            frequency_khz: info.frequency_khz,
            bandwidth_hz: info.bandwidth_hz,
            spreading_factor: info.spreading_factor,
            coding_rate: info.coding_rate,
            tx_power_dbm: info.tx_power_dbm,
        })
    }

    fn set_clock(&self, unix_secs: u32) -> Result<(), MeshError> {
        self.ok(Command::SetDeviceTime(unix_secs))
    }

    fn set_name(&self, name: &str) -> Result<(), MeshError> {
        self.ok(Command::SetAdvertName(name.to_string()))?;
        // The channel limit counts the name the radio prefixes; it stores what fits its 31 bytes.
        let stored = String::from_utf8_lossy(super::command::truncate_utf8(name, 31)).into_owned();
        self.connection.update_status(|s| {
            if let Some(info) = s.self_info.as_mut() {
                info.name = stored;
            }
        });
        Ok(())
    }

    fn send_advert(&self, flood: bool) -> Result<(), MeshError> {
        self.ok(Command::SendSelfAdvert { flood })
    }
}
