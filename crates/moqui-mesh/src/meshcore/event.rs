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

//! Typed frames from the radio: replies and pushes. Layouts from `MyMesh.cpp` (companion v1.18.0), where the
//! protocol document is silent or differs; every multi-byte number is little-endian. A frame never panics the
//! decoder: an unknown code is [`Event::Unknown`] and a known one too short for its layout is [`Event::Malformed`].

use std::fmt;

use super::consts::{err, push, resp, stats, CHANNEL_SECRET_SIZE, MAX_PATH_SIZE, NAME_FIELD_SIZE, PATH_LEN_NONE};
use super::consts::{PREFIX_SIZE, PRV_KEY_SIZE, PUB_KEY_SIZE};

/// A radio's 32-byte public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey(pub [u8; PUB_KEY_SIZE]);

impl PublicKey {
    /// The 6 bytes a received direct message names its sender by.
    pub fn prefix(&self) -> [u8; PREFIX_SIZE] {
        let mut prefix = [0; PREFIX_SIZE];
        prefix.copy_from_slice(&self.0[..PREFIX_SIZE]);
        prefix
    }

    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// A key from 64 hex digits.
    pub fn from_hex(text: &str) -> Option<PublicKey> {
        let bytes = unhex(text)?;
        Some(PublicKey(bytes.try_into().ok()?))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.to_hex())
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Lower-case hex of some bytes.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Bytes from hex digits, either case; `None` for an odd length or a non-hex digit.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let digits: Option<Vec<u8>> = text.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    Some(digits?.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect())
}

/// What an advert says a node is (`AdvertDataHelpers.h` `ADV_TYPE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvertType {
    None,
    /// A companion: a person's radio.
    Chat,
    Repeater,
    Room,
    Sensor,
    Other(u8),
}

impl AdvertType {
    pub fn from_code(code: u8) -> AdvertType {
        match code {
            0 => AdvertType::None,
            1 => AdvertType::Chat,
            2 => AdvertType::Repeater,
            3 => AdvertType::Room,
            4 => AdvertType::Sensor,
            other => AdvertType::Other(other),
        }
    }

    pub fn code(self) -> u8 {
        match self {
            AdvertType::None => 0,
            AdvertType::Chat => 1,
            AdvertType::Repeater => 2,
            AdvertType::Room => 3,
            AdvertType::Sensor => 4,
            AdvertType::Other(code) => code,
        }
    }
}

/// The kind of a text message (`TxtDataHelpers.h` `TXT_TYPE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextType {
    Plain,
    /// A CLI command or reply between radios; no acknowledgement.
    CliData,
    /// A room server's relay of another author's post: the frame carries the author's 4-byte key prefix before the
    /// text, and the post's own time.
    SignedPlain,
    CliCommand,
    Other(u8),
}

impl TextType {
    pub fn from_code(code: u8) -> TextType {
        match code {
            0 => TextType::Plain,
            1 => TextType::CliData,
            2 => TextType::SignedPlain,
            3 => TextType::CliCommand,
            other => TextType::Other(other),
        }
    }

    pub fn code(self) -> u8 {
        match self {
            TextType::Plain => 0,
            TextType::CliData => 1,
            TextType::SignedPlain => 2,
            TextType::CliCommand => 3,
            TextType::Other(code) => code,
        }
    }
}

/// The code of an `ERR` frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    UnsupportedCommand,
    NotFound,
    /// A table or the send queue is full; usually worth a retry.
    TableFull,
    BadState,
    FileIo,
    IllegalArgument,
    /// An `ERR` frame with no code byte.
    Unspecified,
    Other(u8),
}

impl ErrorCode {
    pub fn from_code(code: Option<u8>) -> ErrorCode {
        match code {
            None => ErrorCode::Unspecified,
            Some(err::UNSUPPORTED_CMD) => ErrorCode::UnsupportedCommand,
            Some(err::NOT_FOUND) => ErrorCode::NotFound,
            Some(err::TABLE_FULL) => ErrorCode::TableFull,
            Some(err::BAD_STATE) => ErrorCode::BadState,
            Some(err::FILE_IO_ERROR) => ErrorCode::FileIo,
            Some(err::ILLEGAL_ARG) => ErrorCode::IllegalArgument,
            Some(other) => ErrorCode::Other(other),
        }
    }

    pub fn code(self) -> Option<u8> {
        match self {
            ErrorCode::UnsupportedCommand => Some(err::UNSUPPORTED_CMD),
            ErrorCode::NotFound => Some(err::NOT_FOUND),
            ErrorCode::TableFull => Some(err::TABLE_FULL),
            ErrorCode::BadState => Some(err::BAD_STATE),
            ErrorCode::FileIo => Some(err::FILE_IO_ERROR),
            ErrorCode::IllegalArgument => Some(err::ILLEGAL_ARG),
            ErrorCode::Unspecified => None,
            ErrorCode::Other(code) => Some(code),
        }
    }
}

/// A contact as the radio stores it (`RESP_CODE_CONTACT`, `PUSH_CODE_NEW_ADVERT`).
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    pub key: PublicKey,
    pub kind: AdvertType,
    /// Bit 0 favourite; bits 1 to 4 telemetry and remote CLI permissions.
    pub flags: u8,
    /// The encoded out-path length, [`PATH_LEN_NONE`] when no route is known (sends flood).
    pub out_path_len: u8,
    /// The out-path's bytes (hop count times hash size of the encoded length).
    pub out_path: Vec<u8>,
    pub name: String,
    /// The last advert's time by the contact's own clock.
    pub last_advert: u32,
    /// The advertised position in degrees times 1e6; both zero when none was given.
    pub lat_e6: i32,
    pub lon_e6: i32,
    /// When the radio last changed this contact, by the radio's clock (the `since` of `GetContacts`).
    pub last_modified: u32,
}

impl Contact {
    /// The favourite flag (bit 0 of [`Contact::flags`]): a full contact table does not overwrite a favourite.
    pub const FAVOURITE: u8 = 1;

    /// A contact from the bytes [`Contact::encode_body`] writes (the body of `CMD_ADD_UPDATE_CONTACT` too).
    pub fn decode_body(body: &[u8]) -> Option<Contact> {
        contact(&mut Reader { rest: body })
    }

    /// The advertised position in degrees, if any.
    pub fn position(&self) -> Option<(f64, f64)> {
        if self.lat_e6 == 0 && self.lon_e6 == 0 {
            return None;
        }
        Some((f64::from(self.lat_e6) / 1e6, f64::from(self.lon_e6) / 1e6))
    }

    /// The hop count of the known route, `None` when the radio floods to it.
    pub fn hops(&self) -> Option<u8> {
        path_hops(self.out_path_len)
    }

    /// The frame's bytes after the code byte, as `RESP_CODE_CONTACT` writes them (the fake radio sends these).
    pub fn encode_body(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(147);
        out.extend_from_slice(&self.key.0);
        out.push(self.kind.code());
        out.push(self.flags);
        out.push(self.out_path_len);
        let mut path = [0; MAX_PATH_SIZE];
        let take = self.out_path.len().min(MAX_PATH_SIZE);
        path[..take].copy_from_slice(&self.out_path[..take]);
        out.extend_from_slice(&path);
        out.extend_from_slice(&padded_name(&self.name));
        out.extend_from_slice(&self.last_advert.to_le_bytes());
        out.extend_from_slice(&self.lat_e6.to_le_bytes());
        out.extend_from_slice(&self.lon_e6.to_le_bytes());
        out.extend_from_slice(&self.last_modified.to_le_bytes());
        out
    }
}

/// The hop count of an encoded path length (low 6 bits), `None` for [`PATH_LEN_NONE`].
pub fn path_hops(path_len: u8) -> Option<u8> {
    (path_len != PATH_LEN_NONE).then_some(path_len & 63)
}

/// The byte count of an encoded path length: hops times hash size (the top 2 bits plus one).
pub fn path_byte_len(path_len: u8) -> usize {
    if path_len == PATH_LEN_NONE {
        return 0;
    }
    usize::from(path_len & 63) * (usize::from(path_len >> 6) + 1)
}

fn padded_name(name: &str) -> [u8; NAME_FIELD_SIZE] {
    let mut field = [0; NAME_FIELD_SIZE];
    let bytes = super::command::truncate_utf8(name, NAME_FIELD_SIZE - 1);
    field[..bytes.len()].copy_from_slice(bytes);
    field
}

/// The radio's own identity and settings (`RESP_CODE_SELF_INFO`, the answer to `AppStart`).
#[derive(Clone, Debug, PartialEq)]
pub struct SelfInfo {
    pub kind: AdvertType,
    pub tx_power_dbm: i8,
    pub max_tx_power_dbm: i8,
    pub key: PublicKey,
    pub lat_e6: i32,
    pub lon_e6: i32,
    pub multi_acks: u8,
    pub advert_location_policy: u8,
    /// Base (bits 0-1), location (2-3) and environment (4-5) telemetry modes.
    pub telemetry_modes: u8,
    pub manual_add_contacts: u8,
    /// The region preset: frequency in kHz, bandwidth in Hz, spreading factor, coding rate.
    pub frequency_khz: u32,
    pub bandwidth_hz: u32,
    pub spreading_factor: u8,
    pub coding_rate: u8,
    pub name: String,
}

/// The firmware's build and limits (`RESP_CODE_DEVICE_INFO`, the answer to `DeviceQuery`). Its `Debug` leaves the
/// Bluetooth PIN out.
#[derive(Clone, PartialEq)]
pub struct DeviceInfo {
    /// The protocol level (`FIRMWARE_VER_CODE`, 14 in v1.18.0).
    pub firmware_code: u8,
    /// The rest is sent from level 3 up.
    pub max_contacts: Option<u16>,
    pub max_channels: Option<u8>,
    /// The Bluetooth pairing PIN; the radio sends it to any app that asks.
    pub ble_pin: Option<u32>,
    pub build_date: String,
    pub model: String,
    pub version: String,
    /// v9+: the radio repeats others' packets too.
    pub client_repeat: Option<bool>,
    /// v10+.
    pub path_hash_mode: Option<u8>,
}

impl fmt::Debug for DeviceInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceInfo")
            .field("firmware_code", &self.firmware_code)
            .field("max_contacts", &self.max_contacts)
            .field("max_channels", &self.max_channels)
            .field("ble_pin", &self.ble_pin.map(|_| "<redacted>"))
            .field("build_date", &self.build_date)
            .field("model", &self.model)
            .field("version", &self.version)
            .field("client_repeat", &self.client_repeat)
            .field("path_hash_mode", &self.path_hash_mode)
            .finish()
    }
}

/// A radio's 64-byte private key (export and import, plan §4.12). Its `Debug` does not print it, and its bytes are
/// zeroed when it is dropped.
#[derive(Clone, PartialEq, Eq, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
pub struct SecretKey(Box<[u8; PRV_KEY_SIZE]>);

impl SecretKey {
    pub fn new(bytes: [u8; PRV_KEY_SIZE]) -> Self {
        SecretKey(Box::new(bytes))
    }

    /// The key from `bytes`, copied straight into its own heap block (no copy of it left on the stack); `None` when
    /// they are not 64.
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != PRV_KEY_SIZE {
            return None;
        }
        let mut key = SecretKey(Box::new([0; PRV_KEY_SIZE]));
        key.0.copy_from_slice(bytes);
        Some(key)
    }

    pub fn expose(&self) -> &[u8; PRV_KEY_SIZE] {
        &self.0
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(<redacted>)")
    }
}

/// A direct message (`RESP_CODE_CONTACT_MSG_RECV`, or `_V3` with SNR once the app asked for version 3).
#[derive(Clone, Debug, PartialEq)]
pub struct ContactMessage {
    /// The sender's key's first 6 bytes; resolve it through the contacts, and refuse a prefix two keys share. For
    /// [`TextType::SignedPlain`] the sender is a room server relaying another author's post.
    pub from: [u8; PREFIX_SIZE],
    /// The encoded path length it came by flood, [`PATH_LEN_NONE`] when it came by a direct route.
    pub path_len: u8,
    pub kind: TextType,
    /// The time the sender stamped on it, by the sender's clock (plan §4.6 item 6); for a room server's relayed post,
    /// the original post's time.
    pub sender_timestamp: u32,
    /// For [`TextType::SignedPlain`], the 4 bytes before the text: the prefix of the post's author, whom the room
    /// server (the sender) relays (`BaseChatMesh.cpp` 290-295). Not a sender authenticated to us.
    pub author_prefix: Option<[u8; 4]>,
    pub text: String,
    /// Signal to noise of the last hop in dB, in v3 frames.
    pub snr: Option<f32>,
}

/// A channel message (`RESP_CODE_CHANNEL_MSG_RECV`, or `_V3`). The text starts `sender: `, written by the sender's
/// radio; nothing verifies it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelMessage {
    pub channel: u8,
    pub path_len: u8,
    pub kind: TextType,
    pub sender_timestamp: u32,
    pub text: String,
    pub snr: Option<f32>,
}

impl ChannelMessage {
    /// The claimed sender's name and the text after `name: `, when the text has that form.
    pub fn sender_and_text(&self) -> Option<(&str, &str)> {
        self.text.split_once(": ")
    }
}

/// A channel datagram (`RESP_CODE_CHANNEL_DATA_RECV`).
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelData {
    pub channel: u8,
    pub path_len: u8,
    pub data_type: u16,
    pub payload: Vec<u8>,
    pub snr: f32,
}

/// The radio's statistics (`RESP_CODE_STATS`).
#[derive(Clone, Debug, PartialEq)]
pub enum Stats {
    Core {
        battery_mv: u16,
        uptime_secs: u32,
        error_flags: u16,
        queue_len: u8,
    },
    /// Airtime is the firmware's own count, in seconds since boot.
    Radio {
        noise_floor: i16,
        last_rssi: i8,
        last_snr: f32,
        tx_air_secs: u32,
        rx_air_secs: u32,
    },
    Packets {
        received: u32,
        sent: u32,
        sent_flood: u32,
        sent_direct: u32,
        received_flood: u32,
        received_direct: u32,
        receive_errors: u32,
    },
    Other {
        kind: u8,
        body: Vec<u8>,
    },
}

/// One frame from the radio.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    // Replies.
    /// `RESP_CODE_OK`, with a value some commands add.
    Ok(Option<u32>),
    Err(ErrorCode),
    /// `RESP_CODE_DISABLED`: the build leaves the command out (key export and import).
    Disabled,
    ContactsStart {
        total: u32,
    },
    Contact(Contact),
    /// The newest `last_modified` sent, for the next `GetContacts { since }`.
    EndOfContacts {
        newest: u32,
    },
    SelfInfo(Box<SelfInfo>),
    /// The answer to a direct send: whether it went by flood, the acknowledgement code to wait for and how long to
    /// wait for it.
    Sent {
        flood: bool,
        expected_ack: u32,
        timeout_ms: u32,
    },
    ContactMessage(ContactMessage),
    ChannelMessage(ChannelMessage),
    ChannelData(ChannelData),
    CurrentTime(u32),
    NoMoreMessages,
    /// A contact or the radio itself as a raw advert packet, for sharing.
    ExportContact(Vec<u8>),
    Battery {
        millivolts: u16,
        used_kb: Option<u32>,
        total_kb: Option<u32>,
    },
    DeviceInfo(Box<DeviceInfo>),
    PrivateKey(SecretKey),
    ChannelInfo {
        index: u8,
        name: String,
        secret: [u8; CHANNEL_SECRET_SIZE],
    },
    Stats(Stats),
    TuningParams {
        rx_delay_base_milli: u32,
        airtime_factor_milli: u32,
    },
    CliReply(String),
    // Pushes.
    /// A known contact's advert was heard again.
    Advert(PublicKey),
    /// A new contact was heard (added when the radio adds contacts by itself).
    NewAdvert(Contact),
    PathUpdated(PublicKey),
    /// A direct message was acknowledged: the code from `Sent`, and the round trip in milliseconds.
    SendConfirmed {
        ack: u32,
        round_trip_ms: u32,
    },
    /// Messages are waiting; fetch them with `SyncNextMessage`.
    MessagesWaiting,
    /// A raw packet the radio heard (only when packet logging is on).
    LogRxData {
        snr: f32,
        rssi: i8,
        raw: Vec<u8>,
    },
    ContactDeleted(PublicKey),
    ContactsFull,
    /// A known code this codec does not take apart, or a code it does not know.
    Unknown {
        code: u8,
        body: Vec<u8>,
    },
    /// A known code whose frame is too short for its layout (a private key frame's body left out).
    Malformed {
        code: u8,
        body: Vec<u8>,
    },
}

impl Event {
    /// Whether the radio sent this on its own, not as a reply (every code from 0x80 up).
    pub fn is_push(&self) -> bool {
        matches!(
            self,
            Event::Advert(_)
                | Event::NewAdvert(_)
                | Event::PathUpdated(_)
                | Event::SendConfirmed { .. }
                | Event::MessagesWaiting
                | Event::LogRxData { .. }
                | Event::ContactDeleted(_)
                | Event::ContactsFull
        ) || matches!(self, Event::Unknown { code, .. } | Event::Malformed { code, .. } if *code >= 0x80)
    }

    /// Decodes one frame's payload (code first). Never panics.
    pub fn decode(frame: &[u8]) -> Event {
        let Some((&code, body)) = frame.split_first() else {
            return Event::Malformed {
                code: 0,
                body: Vec::new(),
            };
        };
        decode_body(code, body).unwrap_or_else(|| Event::Malformed {
            code,
            // A short key frame still holds key bytes: kept out of the event, which may be logged.
            body: if code == resp::PRIVATE_KEY {
                Vec::new()
            } else {
                body.to_vec()
            },
        })
    }
}

/// A cursor over a frame's body.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.rest.split_at_checked(n)?;
        self.rest = tail;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }

    fn i8(&mut self) -> Option<i8> {
        Some(self.u8()? as i8)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.array()?))
    }

    fn key(&mut self) -> Option<PublicKey> {
        Some(PublicKey(self.array()?))
    }

    /// A zero-padded text field of `n` bytes.
    fn padded_text(&mut self, n: usize) -> Option<String> {
        Some(text_until_nul(self.bytes(n)?))
    }

    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.rest)
    }

    fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }
}

/// Text up to the first zero byte, invalid UTF-8 replaced (the radio cuts text on a byte count, not a character).
fn text_until_nul(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).into_owned()
}

fn snr(byte: u8) -> f32 {
    f32::from(byte as i8) / 4.0
}

fn decode_body(code: u8, body: &[u8]) -> Option<Event> {
    let mut r = Reader { rest: body };
    let event = match code {
        resp::OK => Event::Ok(r.u32()),
        resp::ERR => Event::Err(ErrorCode::from_code(r.u8())),
        resp::DISABLED => Event::Disabled,
        resp::CONTACTS_START => Event::ContactsStart { total: r.u32()? },
        resp::CONTACT => Event::Contact(contact(&mut r)?),
        resp::END_OF_CONTACTS => Event::EndOfContacts {
            newest: r.u32().unwrap_or(0),
        },
        resp::SELF_INFO => Event::SelfInfo(Box::new(self_info(&mut r)?)),
        resp::SENT => Event::Sent {
            flood: r.u8()? != 0,
            expected_ack: r.u32()?,
            timeout_ms: r.u32()?,
        },
        resp::CONTACT_MSG_RECV => Event::ContactMessage(contact_message(&mut r, None)?),
        resp::CONTACT_MSG_RECV_V3 => {
            let snr = snr(r.u8()?);
            r.bytes(2)?; // reserved
            Event::ContactMessage(contact_message(&mut r, Some(snr))?)
        }
        resp::CHANNEL_MSG_RECV => Event::ChannelMessage(channel_message(&mut r, None)?),
        resp::CHANNEL_MSG_RECV_V3 => {
            let snr = snr(r.u8()?);
            r.bytes(2)?;
            Event::ChannelMessage(channel_message(&mut r, Some(snr))?)
        }
        resp::CHANNEL_DATA_RECV => {
            let snr = snr(r.u8()?);
            r.bytes(2)?;
            let channel = r.u8()?;
            let path_len = r.u8()?;
            let data_type = r.u16()?;
            let len = r.u8()?;
            let payload = r.bytes(usize::from(len))?.to_vec();
            Event::ChannelData(ChannelData {
                channel,
                path_len,
                data_type,
                payload,
                snr,
            })
        }
        resp::CURR_TIME => Event::CurrentTime(r.u32()?),
        resp::NO_MORE_MESSAGES => Event::NoMoreMessages,
        resp::EXPORT_CONTACT => Event::ExportContact(r.rest().to_vec()),
        resp::BATT_AND_STORAGE => Event::Battery {
            millivolts: r.u16()?,
            used_kb: r.u32(),
            total_kb: r.u32(),
        },
        resp::DEVICE_INFO => Event::DeviceInfo(Box::new(device_info(&mut r)?)),
        // straight into the key's own block, with no copy of it on the stack
        resp::PRIVATE_KEY => Event::PrivateKey(SecretKey::from_slice(r.bytes(PRV_KEY_SIZE)?)?),
        resp::CHANNEL_INFO => Event::ChannelInfo {
            index: r.u8()?,
            name: r.padded_text(NAME_FIELD_SIZE)?,
            secret: r.array()?,
        },
        resp::STATS => Event::Stats(stats_body(&mut r)?),
        resp::TUNING_PARAMS => Event::TuningParams {
            rx_delay_base_milli: r.u32()?,
            airtime_factor_milli: r.u32()?,
        },
        resp::CLI_REPLY => Event::CliReply(String::from_utf8_lossy(r.rest()).into_owned()),
        push::ADVERT => Event::Advert(r.key()?),
        push::NEW_ADVERT => Event::NewAdvert(contact(&mut r)?),
        push::PATH_UPDATED => Event::PathUpdated(r.key()?),
        push::SEND_CONFIRMED => Event::SendConfirmed {
            ack: r.u32()?,
            round_trip_ms: r.u32().unwrap_or(0),
        },
        push::MSG_WAITING => Event::MessagesWaiting,
        push::LOG_RX_DATA => Event::LogRxData {
            snr: snr(r.u8()?),
            rssi: r.i8()?,
            raw: r.rest().to_vec(),
        },
        push::CONTACT_DELETED => Event::ContactDeleted(r.key()?),
        push::CONTACTS_FULL => Event::ContactsFull,
        _ => Event::Unknown {
            code,
            body: body.to_vec(),
        },
    };
    Some(event)
}

fn contact(r: &mut Reader<'_>) -> Option<Contact> {
    let key = r.key()?;
    let kind = AdvertType::from_code(r.u8()?);
    let flags = r.u8()?;
    let out_path_len = r.u8()?;
    let path_field = r.bytes(MAX_PATH_SIZE)?;
    let out_path = path_field
        .get(..path_byte_len(out_path_len).min(MAX_PATH_SIZE))
        .unwrap_or_default()
        .to_vec();
    let name = r.padded_text(NAME_FIELD_SIZE)?;
    let last_advert = r.u32()?;
    // Position and last-modified were added later; a short frame leaves them zero.
    let lat_e6 = r.i32().unwrap_or(0);
    let lon_e6 = r.i32().unwrap_or(0);
    let last_modified = r.u32().unwrap_or(0);
    Some(Contact {
        key,
        kind,
        flags,
        out_path_len,
        out_path,
        name,
        last_advert,
        lat_e6,
        lon_e6,
        last_modified,
    })
}

fn self_info(r: &mut Reader<'_>) -> Option<SelfInfo> {
    Some(SelfInfo {
        kind: AdvertType::from_code(r.u8()?),
        tx_power_dbm: r.i8()?,
        max_tx_power_dbm: r.i8()?,
        key: r.key()?,
        lat_e6: r.i32()?,
        lon_e6: r.i32()?,
        multi_acks: r.u8()?,
        advert_location_policy: r.u8()?,
        telemetry_modes: r.u8()?,
        manual_add_contacts: r.u8()?,
        frequency_khz: r.u32()?,
        bandwidth_hz: r.u32()?,
        spreading_factor: r.u8()?,
        coding_rate: r.u8()?,
        name: text_until_nul(r.rest()),
    })
}

fn device_info(r: &mut Reader<'_>) -> Option<DeviceInfo> {
    let firmware_code = r.u8()?;
    let mut info = DeviceInfo {
        firmware_code,
        max_contacts: None,
        max_channels: None,
        ble_pin: None,
        build_date: String::new(),
        model: String::new(),
        version: String::new(),
        client_repeat: None,
        path_hash_mode: None,
    };
    if firmware_code < 3 || r.is_empty() {
        return Some(info);
    }
    info.max_contacts = Some(u16::from(r.u8()?) * 2);
    info.max_channels = Some(r.u8()?);
    info.ble_pin = Some(r.u32()?);
    info.build_date = r.padded_text(12)?;
    info.model = r.padded_text(40)?;
    info.version = r.padded_text(20)?;
    info.client_repeat = r.u8().map(|b| b != 0);
    info.path_hash_mode = r.u8();
    Some(info)
}

fn contact_message(r: &mut Reader<'_>, snr: Option<f32>) -> Option<ContactMessage> {
    let from = r.array()?;
    let path_len = r.u8()?;
    let kind = TextType::from_code(r.u8()?);
    let sender_timestamp = r.u32()?;
    let author_prefix = if kind == TextType::SignedPlain {
        Some(r.array()?)
    } else {
        None
    };
    let text = String::from_utf8_lossy(r.rest()).into_owned();
    Some(ContactMessage {
        from,
        path_len,
        kind,
        sender_timestamp,
        author_prefix,
        text,
        snr,
    })
}

fn channel_message(r: &mut Reader<'_>, snr: Option<f32>) -> Option<ChannelMessage> {
    Some(ChannelMessage {
        channel: r.u8()?,
        path_len: r.u8()?,
        kind: TextType::from_code(r.u8()?),
        sender_timestamp: r.u32()?,
        text: String::from_utf8_lossy(r.rest()).into_owned(),
        snr,
    })
}

fn stats_body(r: &mut Reader<'_>) -> Option<Stats> {
    let kind = r.u8()?;
    let parsed = match kind {
        stats::CORE => Stats::Core {
            battery_mv: r.u16()?,
            uptime_secs: r.u32()?,
            error_flags: r.u16()?,
            queue_len: r.u8()?,
        },
        stats::RADIO => Stats::Radio {
            noise_floor: i16::from_le_bytes(r.array()?),
            last_rssi: r.i8()?,
            last_snr: snr(r.u8()?),
            tx_air_secs: r.u32()?,
            rx_air_secs: r.u32()?,
        },
        stats::PACKETS => Stats::Packets {
            received: r.u32()?,
            sent: r.u32()?,
            sent_flood: r.u32()?,
            sent_direct: r.u32()?,
            received_flood: r.u32()?,
            received_direct: r.u32()?,
            receive_errors: r.u32()?,
        },
        other => Stats::Other {
            kind: other,
            body: r.rest().to_vec(),
        },
    };
    Some(parsed)
}
