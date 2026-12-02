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

//! Typed commands, app to radio, and their payload bytes. Layouts from `MyMesh.cpp` `handleCmdFrame` (companion
//! v1.18.0); every multi-byte number is little-endian.

use std::fmt;

use super::consts::{cmd, stats, APP_PROTOCOL_VERSION, CHANNEL_SECRET_SIZE, NAME_FIELD_SIZE, PATH_LEN_NONE};
use super::event::{Contact, PublicKey, SecretKey, TextType};

/// Which of the radio's statistics `GetStats` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsKind {
    /// Battery, uptime, error flags, the send queue's length.
    Core,
    /// Noise floor, last RSSI and SNR, airtime sent and received.
    Radio,
    /// Packet counts.
    Packets,
}

/// How a channel datagram goes out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataRoute {
    Flood,
    /// An encoded path length (low 6 bits the hop count, the top 2 the hash size less one) and its path bytes.
    Direct {
        path_len: u8,
        path: Vec<u8>,
    },
}

/// A command to the radio. The ones the adapter and the apps use are typed; [`Command::Raw`] sends anything else.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `CMD_APP_START`; answered by `SelfInfo`, which carries the radio's key, name and radio parameters.
    AppStart {
        app_name: String,
    },
    /// `CMD_DEVICE_QUERY` with the protocol version the app speaks; answered by `DeviceInfo`. A version of 3 or more
    /// makes the radio queue messages in the v3 frames that carry SNR.
    DeviceQuery {
        app_version: u8,
    },
    /// `CMD_GET_CONTACTS`, with only those changed after `since` (the radio's clock) when given; answered by
    /// `ContactsStart`, a `Contact` each and `EndOfContacts`.
    GetContacts {
        since: Option<u32>,
    },
    GetContactByKey(PublicKey),
    /// `CMD_ADD_UPDATE_CONTACT`: adds a contact, or changes the one with its key (its flags, name and route), in the
    /// layout of a contact frame. The server's radio keeps every registered address so (plan CM0: a direct message
    /// from a key not in the contacts cannot be decrypted), marked a favourite so a full table does not overwrite it.
    AddUpdateContact(Box<Contact>),
    /// `CMD_SEND_TXT_MSG` to a contact by its key's first 6 bytes; answered by `Sent` with the expected
    /// acknowledgement and a suggested timeout. `attempt` (0 to 3) makes a resend's packet hash differ.
    SendText {
        kind: TextType,
        attempt: u8,
        timestamp: u32,
        to: [u8; 6],
        text: String,
    },
    /// `CMD_SEND_CHANNEL_TXT_MSG`: the radio prefixes its own name (`name: text`); answered by `Ok`.
    SendChannelText {
        channel: u8,
        timestamp: u32,
        text: String,
    },
    /// `CMD_SEND_CHANNEL_DATA`: a datagram of at most 165 bytes with an application type (0 is refused).
    SendChannelData {
        channel: u8,
        route: DataRoute,
        data_type: u16,
        payload: Vec<u8>,
    },
    /// `CMD_SYNC_NEXT_MESSAGE`: the next waiting message, or `NoMoreMessages`.
    SyncNextMessage,
    GetDeviceTime,
    /// `CMD_SET_DEVICE_TIME`, Unix seconds. The radio refuses a time before its own (`ERR_CODE_ILLEGAL_ARG`).
    SetDeviceTime(u32),
    /// `CMD_GET_BATT_AND_STORAGE`.
    GetBattery,
    GetChannel(u8),
    /// `CMD_SET_CHANNEL`: a slot's name (at most 32 bytes) and 16-byte secret. An empty name and a zero secret clear it.
    SetChannel {
        index: u8,
        name: String,
        secret: [u8; CHANNEL_SECRET_SIZE],
    },
    SetAdvertName(String),
    /// `CMD_SET_ADVERT_LATLON`, degrees times 1e6. Sent in adverts only when the radio's location policy says so.
    SetAdvertPosition {
        lat_e6: i32,
        lon_e6: i32,
    },
    /// `CMD_SEND_SELF_ADVERT`: by flood, or to the radios in range only (zero hop).
    SendSelfAdvert {
        flood: bool,
    },
    /// `CMD_RESET_PATH`: forget a contact's route so the next send floods.
    ResetPath(PublicKey),
    RemoveContact(PublicKey),
    /// `CMD_EXPORT_PRIVATE_KEY`; answered by `PrivateKey`, or `Disabled` on a build without it.
    ExportPrivateKey,
    /// `CMD_IMPORT_PRIVATE_KEY`, the 64 bytes an export gave.
    ImportPrivateKey(SecretKey),
    /// `CMD_GET_STATS`; the radio kind carries airtime.
    GetStats(StatsKind),
    /// `CMD_GET_TUNING_PARAMS`.
    GetTuningParams,
    /// Any other command: its code and the bytes after it.
    Raw(RawCommand),
}

/// A command the codec does not type. Its `Debug` leaves out the body of a key import, which is a private key.
#[derive(Clone, PartialEq)]
pub struct RawCommand {
    pub code: u8,
    pub body: Vec<u8>,
}

impl fmt::Debug for RawCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = f.debug_struct("RawCommand");
        out.field("code", &self.code);
        if self.code == cmd::IMPORT_PRIVATE_KEY {
            out.field("body", &format_args!("<{} bytes redacted>", self.body.len()));
        } else {
            out.field("body", &self.body);
        }
        out.finish()
    }
}

impl Command {
    /// The command's code, its payload's first byte.
    pub fn code(&self) -> u8 {
        match self {
            Command::AppStart { .. } => cmd::APP_START,
            Command::DeviceQuery { .. } => cmd::DEVICE_QUERY,
            Command::GetContacts { .. } => cmd::GET_CONTACTS,
            Command::GetContactByKey(_) => cmd::GET_CONTACT_BY_KEY,
            Command::AddUpdateContact(_) => cmd::ADD_UPDATE_CONTACT,
            Command::SendText { .. } => cmd::SEND_TXT_MSG,
            Command::SendChannelText { .. } => cmd::SEND_CHANNEL_TXT_MSG,
            Command::SendChannelData { .. } => cmd::SEND_CHANNEL_DATA,
            Command::SyncNextMessage => cmd::SYNC_NEXT_MESSAGE,
            Command::GetDeviceTime => cmd::GET_DEVICE_TIME,
            Command::SetDeviceTime(_) => cmd::SET_DEVICE_TIME,
            Command::GetBattery => cmd::GET_BATT_AND_STORAGE,
            Command::GetChannel(_) => cmd::GET_CHANNEL,
            Command::SetChannel { .. } => cmd::SET_CHANNEL,
            Command::SetAdvertName(_) => cmd::SET_ADVERT_NAME,
            Command::SetAdvertPosition { .. } => cmd::SET_ADVERT_LATLON,
            Command::SendSelfAdvert { .. } => cmd::SEND_SELF_ADVERT,
            Command::ResetPath(_) => cmd::RESET_PATH,
            Command::RemoveContact(_) => cmd::REMOVE_CONTACT,
            Command::ExportPrivateKey => cmd::EXPORT_PRIVATE_KEY,
            Command::ImportPrivateKey(_) => cmd::IMPORT_PRIVATE_KEY,
            Command::GetStats(_) => cmd::GET_STATS,
            Command::GetTuningParams => cmd::GET_TUNING_PARAMS,
            Command::Raw(raw) => raw.code,
        }
    }

    /// The device query this codec sends at connect.
    pub fn device_query() -> Command {
        Command::DeviceQuery {
            app_version: APP_PROTOCOL_VERSION,
        }
    }

    /// The payload: code and body, not yet framed. Text longer than a frame holds is cut by the framing's check, not
    /// here; the sender fits text first (plan §4.3).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![self.code()];
        match self {
            Command::AppStart { app_name } => {
                out.extend_from_slice(&[0; 7]); // reserved
                out.extend_from_slice(app_name.as_bytes());
            }
            Command::DeviceQuery { app_version } => out.push(*app_version),
            Command::GetContacts { since } => {
                if let Some(since) = since {
                    out.extend_from_slice(&since.to_le_bytes());
                }
            }
            Command::GetContactByKey(key) | Command::ResetPath(key) | Command::RemoveContact(key) => {
                out.extend_from_slice(&key.0)
            }
            Command::AddUpdateContact(contact) => out.extend_from_slice(&contact.encode_body()),
            Command::SendText {
                kind,
                attempt,
                timestamp,
                to,
                text,
            } => {
                out.push(kind.code());
                out.push(*attempt);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.extend_from_slice(to);
                out.extend_from_slice(text.as_bytes());
            }
            Command::SendChannelText {
                channel,
                timestamp,
                text,
            } => {
                out.push(TextType::Plain.code());
                out.push(*channel);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.extend_from_slice(text.as_bytes());
            }
            Command::SendChannelData {
                channel,
                route,
                data_type,
                payload,
            } => {
                out.push(*channel);
                match route {
                    DataRoute::Flood => out.push(PATH_LEN_NONE),
                    DataRoute::Direct { path_len, path } => {
                        out.push(*path_len);
                        out.extend_from_slice(path);
                    }
                }
                out.extend_from_slice(&data_type.to_le_bytes());
                out.extend_from_slice(payload);
            }
            Command::SyncNextMessage
            | Command::GetDeviceTime
            | Command::GetBattery
            | Command::ExportPrivateKey
            | Command::GetTuningParams => {}
            Command::SetDeviceTime(secs) => out.extend_from_slice(&secs.to_le_bytes()),
            Command::GetChannel(index) => out.push(*index),
            Command::SetChannel { index, name, secret } => {
                out.push(*index);
                out.extend_from_slice(&name_field(name));
                out.extend_from_slice(secret);
            }
            Command::SetAdvertName(name) => out.extend_from_slice(truncate_utf8(name, NAME_FIELD_SIZE - 1)),
            Command::SetAdvertPosition { lat_e6, lon_e6 } => {
                out.extend_from_slice(&lat_e6.to_le_bytes());
                out.extend_from_slice(&lon_e6.to_le_bytes());
            }
            Command::SendSelfAdvert { flood } => out.push(u8::from(*flood)),
            Command::ImportPrivateKey(key) => out.extend_from_slice(key.expose()),
            Command::GetStats(kind) => out.push(match kind {
                StatsKind::Core => stats::CORE,
                StatsKind::Radio => stats::RADIO,
                StatsKind::Packets => stats::PACKETS,
            }),
            Command::Raw(raw) => out.extend_from_slice(&raw.body),
        }
        out
    }
}

impl Command {
    /// Any command by its code and body.
    pub fn raw(code: u8, body: Vec<u8>) -> Command {
        Command::Raw(RawCommand { code, body })
    }

    /// A command from its payload, as a radio reads it (the fake radio). A typed command too short for its layout
    /// comes back as [`Command::Raw`], which a radio answers as the firmware does a bad length: unsupported.
    pub fn decode(frame: &[u8]) -> Option<Command> {
        let (&code, body) = frame.split_first()?;
        Some(decode_body(code, body).unwrap_or_else(|| Command::raw(code, body.to_vec())))
    }
}

fn decode_body(code: u8, body: &[u8]) -> Option<Command> {
    let u32_at = |at: usize| -> Option<u32> { Some(u32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?)) };
    let key_at = |at: usize| -> Option<PublicKey> { Some(PublicKey(body.get(at..at + 32)?.try_into().ok()?)) };
    let text_from = |at: usize| String::from_utf8_lossy(body.get(at..).unwrap_or_default()).into_owned();
    let command = match code {
        cmd::APP_START if body.len() >= 7 => Command::AppStart { app_name: text_from(7) },
        cmd::DEVICE_QUERY => Command::DeviceQuery {
            app_version: *body.first()?,
        },
        cmd::GET_CONTACTS => Command::GetContacts { since: u32_at(0) },
        cmd::GET_CONTACT_BY_KEY => Command::GetContactByKey(key_at(0)?),
        cmd::ADD_UPDATE_CONTACT => Command::AddUpdateContact(Box::new(Contact::decode_body(body)?)),
        cmd::SEND_TXT_MSG => Command::SendText {
            kind: TextType::from_code(*body.first()?),
            attempt: *body.get(1)?,
            timestamp: u32_at(2)?,
            to: body.get(6..12)?.try_into().ok()?,
            text: text_from(12),
        },
        cmd::SEND_CHANNEL_TXT_MSG => Command::SendChannelText {
            channel: *body.get(1)?,
            timestamp: u32_at(2)?,
            text: text_from(6),
        },
        cmd::SEND_CHANNEL_DATA => {
            let channel = *body.first()?;
            let path_len = *body.get(1)?;
            let (route, at) = if path_len == PATH_LEN_NONE {
                (DataRoute::Flood, 2)
            } else {
                let end = 2 + super::event::path_byte_len(path_len);
                (
                    DataRoute::Direct {
                        path_len,
                        path: body.get(2..end)?.to_vec(),
                    },
                    end,
                )
            };
            let data_type = u16::from_le_bytes(body.get(at..at + 2)?.try_into().ok()?);
            Command::SendChannelData {
                channel,
                route,
                data_type,
                payload: body.get(at + 2..)?.to_vec(),
            }
        }
        cmd::SYNC_NEXT_MESSAGE => Command::SyncNextMessage,
        cmd::GET_DEVICE_TIME => Command::GetDeviceTime,
        cmd::SET_DEVICE_TIME => Command::SetDeviceTime(u32_at(0)?),
        cmd::GET_BATT_AND_STORAGE => Command::GetBattery,
        cmd::GET_CHANNEL => Command::GetChannel(*body.first()?),
        cmd::SET_CHANNEL => {
            let name_field = body.get(1..1 + NAME_FIELD_SIZE)?;
            let end = name_field.iter().position(|&b| b == 0).unwrap_or(NAME_FIELD_SIZE);
            Command::SetChannel {
                index: *body.first()?,
                name: String::from_utf8_lossy(name_field.get(..end).unwrap_or_default()).into_owned(),
                secret: body
                    .get(1 + NAME_FIELD_SIZE..1 + NAME_FIELD_SIZE + CHANNEL_SECRET_SIZE)?
                    .try_into()
                    .ok()?,
            }
        }
        cmd::SET_ADVERT_NAME if !body.is_empty() => Command::SetAdvertName(text_from(0)),
        cmd::SET_ADVERT_LATLON => Command::SetAdvertPosition {
            lat_e6: u32_at(0)? as i32,
            lon_e6: u32_at(4)? as i32,
        },
        cmd::SEND_SELF_ADVERT => Command::SendSelfAdvert {
            flood: body.first() == Some(&1),
        },
        cmd::RESET_PATH => Command::ResetPath(key_at(0)?),
        cmd::REMOVE_CONTACT => Command::RemoveContact(key_at(0)?),
        cmd::EXPORT_PRIVATE_KEY => Command::ExportPrivateKey,
        cmd::IMPORT_PRIVATE_KEY => Command::ImportPrivateKey(SecretKey::new(body.get(..64)?.try_into().ok()?)),
        cmd::GET_STATS => Command::GetStats(match *body.first()? {
            stats::CORE => StatsKind::Core,
            stats::RADIO => StatsKind::Radio,
            stats::PACKETS => StatsKind::Packets,
            _ => return None,
        }),
        cmd::GET_TUNING_PARAMS => Command::GetTuningParams,
        _ => return None,
    };
    Some(command)
}

/// A name as the 32-byte, zero-padded field of a channel frame, cut on a character boundary so it keeps a zero end.
fn name_field(name: &str) -> [u8; NAME_FIELD_SIZE] {
    let mut field = [0; NAME_FIELD_SIZE];
    let bytes = truncate_utf8(name, NAME_FIELD_SIZE - 1);
    field[..bytes.len()].copy_from_slice(bytes);
    field
}

/// The longest prefix of `text` of at most `max` bytes that ends on a character boundary.
pub(crate) fn truncate_utf8(text: &str, max: usize) -> &[u8] {
    text.get(..text.floor_char_boundary(max)).unwrap_or_default().as_bytes()
}
