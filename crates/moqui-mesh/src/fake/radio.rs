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

//! One fake radio's state and its answers to commands, as the companion firmware gives them (`MyMesh.cpp`
//! `handleCmdFrame`, v1.18.0): the frames it writes, its waiting-message queue, its contacts and channel slots. What
//! goes to other radios is returned as [`Action`]s, run by the mesh after the reply is written.

use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::FakeRadioConfig;
use crate::meshcore::consts::{push, resp, stats, MAX_GROUP_DATA_LENGTH, MAX_TEXT_LEN, PATH_LEN_NONE};
use crate::meshcore::{AdvertType, Command, Contact, ErrorCode, PublicKey, StatsKind, TextType};

/// Something a command sends to the rest of the mesh.
pub(super) enum Action {
    Direct {
        to: PublicKey,
        sent_at: u32,
        attempt: u8,
        text: String,
        flood: bool,
        ack: u32,
    },
    Channel {
        secret: [u8; 16],
        sent_at: u32,
        text: String,
    },
    Data {
        secret: [u8; 16],
        data_type: u16,
        payload: Vec<u8>,
    },
    Advert,
}

pub(super) struct State {
    pub config: FakeRadioConfig,
    pub private_key: [u8; 64],
    pub key: PublicKey,
    pub contacts: Vec<Contact>,
    pub channels: Vec<(String, [u8; 16])>,
    /// Seconds added to this machine's clock to give the radio's.
    pub clock_offset: i64,
    pub queue: VecDeque<Vec<u8>>,
    pub app_version: u8,
    pub lose_acks: u32,
    pub airtime_tx_ms: u64,
    pub airtime_rx_ms: u64,
    pub sent: u32,
    pub received: u32,
    pub started: SystemTime,
}

/// A fake private key from a seed. Not an Ed25519 key: the fake's public key is a hash of it, enough for export and
/// import to carry an identity to a replacement radio.
pub(super) fn private_key_from(seed: &[u8]) -> [u8; 64] {
    let first = Sha256::new()
        .chain_update(b"moqui fake radio private key")
        .chain_update(seed)
        .finalize();
    let second = Sha256::digest(first);
    let mut key = [0; 64];
    key[..32].copy_from_slice(&first);
    key[32..].copy_from_slice(&second);
    key
}

pub(super) fn public_key_of(private_key: &[u8; 64]) -> PublicKey {
    let digest = Sha256::new()
        .chain_update(b"moqui fake radio public key")
        .chain_update(private_key)
        .finalize();
    PublicKey(digest.into())
}

/// The acknowledgement code of a direct message, as the firmware computes it (`BaseChatMesh.cpp`
/// `composeMsgPacket`): the first 4 bytes of SHA-256 over the timestamp, the attempt, the text and the sender's key.
pub fn ack_code(sent_at: u32, attempt: u8, text: &str, sender: &PublicKey) -> u32 {
    let digest = Sha256::new()
        .chain_update(sent_at.to_le_bytes())
        .chain_update([attempt & 3])
        .chain_update(text.as_bytes())
        .chain_update(sender.0)
        .finalize();
    u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]])
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn err(code: ErrorCode) -> Vec<u8> {
    vec![resp::ERR, code.code().unwrap_or(0)]
}

fn ok() -> Vec<u8> {
    vec![resp::OK]
}

/// Text cut to `max` bytes on a character boundary.
fn cut(text: &str, max: usize) -> String {
    text.get(..text.floor_char_boundary(max))
        .unwrap_or_default()
        .to_string()
}

impl State {
    pub fn new(config: FakeRadioConfig) -> State {
        let private_key = private_key_from(config.name.as_bytes());
        let mut channels = vec![(String::new(), [0; 16]); usize::from(config.max_channels.max(1))];
        channels[0] = ("Public".to_string(), crate::meshcore::consts::PUBLIC_CHANNEL_SECRET);
        State {
            key: public_key_of(&private_key),
            private_key,
            contacts: Vec::new(),
            channels,
            clock_offset: 0,
            queue: VecDeque::new(),
            app_version: 0,
            lose_acks: 0,
            airtime_tx_ms: 0,
            airtime_rx_ms: 0,
            sent: 0,
            received: 0,
            started: SystemTime::now(),
            config,
        }
    }

    pub fn now(&self) -> u32 {
        u32::try_from(unix_now() + self.clock_offset).unwrap_or(0)
    }

    /// This radio as another radio stores it after hearing its advert.
    pub fn as_contact(&self, heard_at: u32) -> Contact {
        let (lat_e6, lon_e6) = self.position_e6();
        Contact {
            key: self.key,
            kind: AdvertType::Chat,
            flags: 0,
            out_path_len: PATH_LEN_NONE,
            out_path: Vec::new(),
            name: self.config.name.clone(),
            last_advert: self.now(),
            lat_e6,
            lon_e6,
            last_modified: heard_at,
        }
    }

    fn position_e6(&self) -> (i32, i32) {
        self.config.position.map_or((0, 0), |(lat, lon)| {
            ((lat * 1e6).round() as i32, (lon * 1e6).round() as i32)
        })
    }

    /// A rough airtime for a packet of `bytes`, for the statistics.
    fn spend_airtime(&mut self, bytes: usize) {
        self.airtime_tx_ms += 200 + 4 * bytes as u64;
        self.sent += 1;
    }

    /// An advert heard from `heard`, as `BaseChatMesh.cpp` `onAdvertRecv` (156-200) and `MyMesh.cpp`
    /// `onDiscoveredContact` (358-367) handle it; the push to send the app.
    pub fn hear(&mut self, mut heard: Contact) -> Vec<u8> {
        let now = self.now();
        heard.last_modified = now;
        let auto_add = self.config.auto_add_contacts;
        let room = self.contacts.len() < usize::from(self.config.max_contacts);
        match self.contact_by_key(&heard.key) {
            Some(known) => {
                known.name = heard.name;
                known.kind = heard.kind;
                if heard.lat_e6 != 0 || heard.lon_e6 != 0 {
                    (known.lat_e6, known.lon_e6) = (heard.lat_e6, heard.lon_e6);
                }
                known.last_advert = heard.last_advert;
                known.last_modified = now;
                key_push(push::ADVERT, &heard.key)
            }
            None if auto_add && room => {
                heard.out_path_len = PATH_LEN_NONE;
                heard.out_path.clear();
                let push = key_push(push::ADVERT, &heard.key);
                self.contacts.push(heard);
                push
            }
            // Not stored: the whole contact goes to the app for it to add if it wants.
            None => [vec![push::NEW_ADVERT], heard.encode_body()].concat(),
        }
    }

    pub fn contact_by_key(&mut self, key: &PublicKey) -> Option<&mut Contact> {
        self.contacts.iter_mut().find(|c| c.key == *key)
    }

    /// Queues a received frame; full, it drops the oldest channel message, else the new frame (`MyMesh.cpp`
    /// `addToOfflineQueue`).
    pub fn enqueue(&mut self, frame: Vec<u8>) -> bool {
        self.received += 1;
        self.airtime_rx_ms += 200 + 4 * frame.len() as u64;
        if self.queue.len() >= self.config.queue_capacity {
            let is_channel = |f: &Vec<u8>| {
                matches!(
                    f.first(),
                    Some(&(resp::CHANNEL_MSG_RECV | resp::CHANNEL_MSG_RECV_V3 | resp::CHANNEL_DATA_RECV))
                )
            };
            let Some(oldest) = self.queue.iter().position(is_channel) else {
                return false;
            };
            self.queue.remove(oldest);
        }
        self.queue.push_back(frame);
        true
    }

    /// A direct message's frame as this radio queues it.
    pub fn direct_frame(&self, from: &PublicKey, sent_at: u32, text: &str, flood: bool) -> Vec<u8> {
        let mut frame = if self.app_version >= 3 {
            vec![resp::CONTACT_MSG_RECV_V3, self.config.snr_quarter_db as u8, 0, 0]
        } else {
            vec![resp::CONTACT_MSG_RECV]
        };
        frame.extend_from_slice(&from.prefix());
        frame.push(if flood { 0 } else { PATH_LEN_NONE });
        frame.push(TextType::Plain.code());
        frame.extend_from_slice(&sent_at.to_le_bytes());
        frame.extend_from_slice(text.as_bytes());
        frame
    }

    /// A channel message's frame, for the slot with this secret, if this radio has one.
    pub fn channel_frame(&self, secret: &[u8; 16], sent_at: u32, text: &str) -> Option<Vec<u8>> {
        let index = self.slot_for(secret)?;
        let mut frame = if self.app_version >= 3 {
            vec![resp::CHANNEL_MSG_RECV_V3, self.config.snr_quarter_db as u8, 0, 0]
        } else {
            vec![resp::CHANNEL_MSG_RECV]
        };
        frame.extend_from_slice(&[index, 0, TextType::Plain.code()]);
        frame.extend_from_slice(&sent_at.to_le_bytes());
        frame.extend_from_slice(text.as_bytes());
        Some(frame)
    }

    pub fn data_frame(&self, secret: &[u8; 16], data_type: u16, payload: &[u8]) -> Option<Vec<u8>> {
        let index = self.slot_for(secret)?;
        let mut frame = vec![
            resp::CHANNEL_DATA_RECV,
            self.config.snr_quarter_db as u8,
            0,
            0,
            index,
            0,
        ];
        frame.extend_from_slice(&data_type.to_le_bytes());
        frame.push(payload.len() as u8);
        frame.extend_from_slice(payload);
        Some(frame)
    }

    fn slot_for(&self, secret: &[u8; 16]) -> Option<u8> {
        let index = self
            .channels
            .iter()
            .position(|(name, s)| !name.is_empty() && s == secret)?;
        u8::try_from(index).ok()
    }

    /// Answers one command frame: the reply frames, and what goes to the mesh.
    pub fn handle(&mut self, frame: &[u8]) -> (Vec<Vec<u8>>, Vec<Action>) {
        let Some(command) = Command::decode(frame) else {
            return (vec![err(ErrorCode::UnsupportedCommand)], vec![]);
        };
        let mut actions = Vec::new();
        let replies = match command {
            Command::AppStart { .. } => vec![self.self_info()],
            Command::DeviceQuery { app_version } => {
                self.app_version = app_version;
                vec![self.device_info()]
            }
            Command::GetContacts { since } => {
                let since = since.unwrap_or(0);
                let mut out = vec![[
                    vec![resp::CONTACTS_START],
                    (self.contacts.len() as u32).to_le_bytes().to_vec(),
                ]
                .concat()];
                let mut newest = 0;
                for contact in self.contacts.iter().filter(|c| c.last_modified > since) {
                    newest = newest.max(contact.last_modified);
                    out.push([vec![resp::CONTACT], contact.encode_body()].concat());
                }
                out.push([vec![resp::END_OF_CONTACTS], newest.to_le_bytes().to_vec()].concat());
                out
            }
            Command::GetContactByKey(key) => match self.contact_by_key(&key) {
                Some(contact) => vec![[vec![resp::CONTACT], contact.encode_body()].concat()],
                None => vec![err(ErrorCode::NotFound)],
            },
            Command::SendText {
                kind,
                attempt,
                timestamp,
                to,
                text,
            } => {
                let Some(contact) = self.contacts.iter().find(|c| c.key.prefix() == to) else {
                    return (vec![err(ErrorCode::NotFound)], actions);
                };
                if kind != TextType::Plain {
                    return (vec![err(ErrorCode::UnsupportedCommand)], actions);
                }
                if text.len() > MAX_TEXT_LEN {
                    // composeMsgPacket refuses it and the send fails as a full table.
                    return (vec![err(ErrorCode::TableFull)], actions);
                }
                let flood = contact.out_path_len == PATH_LEN_NONE;
                let to = contact.key;
                let ack = ack_code(timestamp, attempt, &text, &self.key);
                self.spend_airtime(text.len() + 30);
                actions.push(Action::Direct {
                    to,
                    sent_at: timestamp,
                    attempt,
                    text,
                    flood,
                    ack,
                });
                let mut sent = vec![resp::SENT, u8::from(flood)];
                sent.extend_from_slice(&ack.to_le_bytes());
                sent.extend_from_slice(&self.config.ack_timeout_ms.to_le_bytes());
                vec![sent]
            }
            Command::SendChannelText {
                channel,
                timestamp,
                text,
            } => match self.channels.get(usize::from(channel)) {
                Some((name, secret)) if !name.is_empty() => {
                    let full = cut(&format!("{}: {text}", self.config.name), MAX_TEXT_LEN);
                    actions.push(Action::Channel {
                        secret: *secret,
                        sent_at: timestamp,
                        text: full.clone(),
                    });
                    self.spend_airtime(full.len() + 20);
                    vec![ok()]
                }
                _ => vec![err(ErrorCode::NotFound)],
            },
            Command::SendChannelData {
                channel,
                data_type,
                payload,
                ..
            } => match self.channels.get(usize::from(channel)) {
                Some((name, secret)) if !name.is_empty() => {
                    if data_type == 0 || payload.len() > MAX_GROUP_DATA_LENGTH {
                        vec![err(ErrorCode::IllegalArgument)]
                    } else {
                        actions.push(Action::Data {
                            secret: *secret,
                            data_type,
                            payload: payload.clone(),
                        });
                        self.spend_airtime(payload.len() + 20);
                        vec![ok()]
                    }
                }
                _ => vec![err(ErrorCode::NotFound)],
            },
            Command::SyncNextMessage => vec![self.queue.pop_front().unwrap_or_else(|| vec![resp::NO_MORE_MESSAGES])],
            Command::GetDeviceTime => vec![[vec![resp::CURR_TIME], self.now().to_le_bytes().to_vec()].concat()],
            Command::SetDeviceTime(secs) => {
                if secs >= self.now() {
                    self.clock_offset = i64::from(secs) - unix_now();
                    vec![ok()]
                } else {
                    vec![err(ErrorCode::IllegalArgument)]
                }
            }
            Command::GetBattery => {
                let mut frame = vec![resp::BATT_AND_STORAGE];
                frame.extend_from_slice(&self.config.battery_mv.to_le_bytes());
                frame.extend_from_slice(&64u32.to_le_bytes());
                frame.extend_from_slice(&1024u32.to_le_bytes());
                vec![frame]
            }
            Command::GetChannel(index) => match self.channels.get(usize::from(index)) {
                Some((name, secret)) => {
                    let mut frame = vec![resp::CHANNEL_INFO, index];
                    let mut field = [0u8; 32];
                    let bytes = crate::meshcore::command::truncate_utf8(name, 31);
                    field[..bytes.len()].copy_from_slice(bytes);
                    frame.extend_from_slice(&field);
                    frame.extend_from_slice(secret);
                    vec![frame]
                }
                None => vec![err(ErrorCode::NotFound)],
            },
            Command::SetChannel { index, name, secret } => match self.channels.get_mut(usize::from(index)) {
                Some(slot) => {
                    *slot = (name, secret);
                    vec![ok()]
                }
                None => vec![err(ErrorCode::NotFound)],
            },
            Command::SetAdvertName(name) => {
                self.config.name = cut(&name, 31);
                vec![ok()]
            }
            Command::SetAdvertPosition { lat_e6, lon_e6 } => {
                if lat_e6.abs() > 90_000_000 || lon_e6.abs() > 180_000_000 {
                    vec![err(ErrorCode::IllegalArgument)]
                } else {
                    self.config.position = Some((f64::from(lat_e6) / 1e6, f64::from(lon_e6) / 1e6));
                    vec![ok()]
                }
            }
            Command::SendSelfAdvert { .. } => {
                self.spend_airtime(100);
                actions.push(Action::Advert);
                vec![ok()]
            }
            Command::ResetPath(key) => match self.contact_by_key(&key) {
                Some(contact) => {
                    contact.out_path_len = PATH_LEN_NONE;
                    contact.out_path.clear();
                    vec![ok()]
                }
                None => vec![err(ErrorCode::NotFound)],
            },
            Command::AddUpdateContact(mut contact) => {
                // as the firmware: a known key is changed in place, a new one added while there is room
                contact.last_modified = self.now();
                let room = self.contacts.len() < usize::from(self.config.max_contacts);
                match self.contacts.iter_mut().find(|c| c.key == contact.key) {
                    Some(known) => {
                        *known = *contact;
                        vec![ok()]
                    }
                    None if room => {
                        self.contacts.push(*contact);
                        vec![ok()]
                    }
                    None => vec![err(ErrorCode::TableFull)],
                }
            }
            Command::RemoveContact(key) => {
                let before = self.contacts.len();
                self.contacts.retain(|c| c.key != key);
                if self.contacts.len() < before {
                    vec![ok()]
                } else {
                    vec![err(ErrorCode::NotFound)]
                }
            }
            Command::ExportPrivateKey if self.config.key_export => {
                vec![[vec![resp::PRIVATE_KEY], self.private_key.to_vec()].concat()]
            }
            Command::ImportPrivateKey(key) if self.config.key_export => {
                self.private_key = *key.expose();
                self.key = public_key_of(&self.private_key);
                vec![ok()]
            }
            Command::ExportPrivateKey | Command::ImportPrivateKey(_) => vec![vec![resp::DISABLED]],
            Command::GetStats(kind) => vec![self.stats(kind)],
            Command::GetTuningParams => {
                vec![[
                    vec![resp::TUNING_PARAMS],
                    0u32.to_le_bytes().to_vec(),
                    1000u32.to_le_bytes().to_vec(),
                ]
                .concat()]
            }
            Command::Raw(_) => vec![err(ErrorCode::UnsupportedCommand)],
        };
        (replies, actions)
    }

    fn self_info(&self) -> Vec<u8> {
        let c = &self.config;
        let (lat_e6, lon_e6) = self.position_e6();
        let mut frame = vec![
            resp::SELF_INFO,
            AdvertType::Chat.code(),
            c.tx_power_dbm as u8,
            c.tx_power_dbm as u8,
        ];
        frame.extend_from_slice(&self.key.0);
        frame.extend_from_slice(&lat_e6.to_le_bytes());
        frame.extend_from_slice(&lon_e6.to_le_bytes());
        frame.push(0); // multi acks
        frame.push(u8::from(c.position.is_some())); // advert location policy
        frame.push(0); // telemetry modes
        frame.push(u8::from(!c.auto_add_contacts));
        frame.extend_from_slice(&c.frequency_khz.to_le_bytes());
        frame.extend_from_slice(&c.bandwidth_hz.to_le_bytes());
        frame.push(c.spreading_factor);
        frame.push(c.coding_rate);
        frame.extend_from_slice(c.name.as_bytes());
        frame
    }

    fn device_info(&self) -> Vec<u8> {
        let fixed = |text: &str, len: usize| {
            let mut field = vec![0u8; len];
            let bytes = crate::meshcore::command::truncate_utf8(text, len - 1);
            field[..bytes.len()].copy_from_slice(bytes);
            field
        };
        let mut frame = vec![
            resp::DEVICE_INFO,
            14,
            (self.config.max_contacts / 2) as u8,
            self.config.max_channels,
        ];
        frame.extend_from_slice(&0u32.to_le_bytes()); // BLE PIN: none on a TCP radio
        frame.extend(fixed("1 Dec 2026", 12));
        frame.extend(fixed("moqui fake radio", 40));
        frame.extend(fixed("v1.18.0-fake", 20));
        frame.push(0); // client repeat
        frame.push(0); // path hash mode
        frame
    }

    fn stats(&self, kind: StatsKind) -> Vec<u8> {
        let mut frame = vec![resp::STATS];
        match kind {
            StatsKind::Core => {
                frame.push(stats::CORE);
                frame.extend_from_slice(&self.config.battery_mv.to_le_bytes());
                let uptime = self.started.elapsed().map_or(0, |d| d.as_secs() as u32);
                frame.extend_from_slice(&uptime.to_le_bytes());
                frame.extend_from_slice(&0u16.to_le_bytes());
                frame.push(0);
            }
            StatsKind::Radio => {
                frame.push(stats::RADIO);
                frame.extend_from_slice(&(-112i16).to_le_bytes());
                frame.push(-60i8 as u8);
                frame.push(self.config.snr_quarter_db as u8);
                frame.extend_from_slice(&((self.airtime_tx_ms / 1000) as u32).to_le_bytes());
                frame.extend_from_slice(&((self.airtime_rx_ms / 1000) as u32).to_le_bytes());
            }
            StatsKind::Packets => {
                frame.push(stats::PACKETS);
                for value in [self.received, self.sent, self.sent, 0, self.received, 0, 0] {
                    frame.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        frame
    }
}

/// A push frame carrying a key.
pub(super) fn key_push(code: u8, key: &PublicKey) -> Vec<u8> {
    [vec![code], key.0.to_vec()].concat()
}

/// The acknowledgement push: the code and the round trip in milliseconds.
pub(super) fn confirmed_push(ack: u32, round_trip: Duration) -> Vec<u8> {
    let millis = u32::try_from(round_trip.as_millis()).unwrap_or(u32::MAX);
    [
        vec![push::SEND_CONFIRMED],
        ack.to_le_bytes().to_vec(),
        millis.to_le_bytes().to_vec(),
    ]
    .concat()
}
