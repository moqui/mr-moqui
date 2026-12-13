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

//! The companion protocol's numbers: command, response, push and error codes, text and advert types and the sizes
//! the firmware works to. Values from MeshCore's companion firmware v1.18.0 (`examples/companion_radio/MyMesh.cpp`,
//! `MyMesh.h`, `src/MeshCore.h`, `src/helpers/BaseSerialInterface.h`, `TxtDataHelpers.h`, `AdvertDataHelpers.h`,
//! MIT), read 2026-12-01; the protocol document (docs.meshcore.io/companion_protocol) has only some of them.

/// The largest frame either side sends (`BaseSerialInterface.h` `MAX_FRAME_SIZE`, 172 before region scoping added 4).
pub const MAX_FRAME_SIZE: usize = 176;
/// The marker of a frame from the app to the radio on serial and TCP.
pub const MARKER_TO_RADIO: u8 = b'<';
/// The marker of a frame from the radio to the app on serial and TCP.
pub const MARKER_FROM_RADIO: u8 = b'>';
/// The protocol version this codec asks for in `CMD_DEVICE_QUERY`: 3 and up gives the v3 message frames with SNR.
pub const APP_PROTOCOL_VERSION: u8 = 3;
/// The TCP port of a Wi-Fi companion unless its build says otherwise (`main.cpp` `TCP_PORT`).
pub const DEFAULT_TCP_PORT: u16 = 5000;
/// The serial speed of a USB companion (`main.cpp` `Serial.begin(115200)`); USB CDC ignores it.
pub const DEFAULT_BAUD: u32 = 115_200;

/// Size of a public key; a received direct message names its sender by the first [`PREFIX_SIZE`] bytes.
pub const PUB_KEY_SIZE: usize = 32;
/// Size of an exported private key (`MeshCore.h` `PRV_KEY_SIZE`).
pub const PRV_KEY_SIZE: usize = 64;
pub const PREFIX_SIZE: usize = 6;
/// A contact's stored out-path (`MeshCore.h` `MAX_PATH_SIZE`).
pub const MAX_PATH_SIZE: usize = 64;
/// A channel's secret; only 128-bit secrets are supported (`MyMesh.cpp` `CMD_SET_CHANNEL`).
pub const CHANNEL_SECRET_SIZE: usize = 16;
/// The name field of a contact or channel frame.
pub const NAME_FIELD_SIZE: usize = 32;
/// The most text bytes in one message: direct text whole, channel text including the `name: ` prefix the radio adds
/// (`BaseChatMesh.h` `MAX_TEXT_LEN`, 10 cipher blocks).
pub const MAX_TEXT_LEN: usize = 160;
/// The most bytes of a channel datagram (`MeshCore.h` `MAX_GROUP_DATA_LENGTH`).
pub const MAX_GROUP_DATA_LENGTH: usize = 165;
/// An out-path length meaning "not known, flood" in a contact, and "send by flood" in `CMD_SEND_CHANNEL_DATA`; in a
/// received message the same byte means the message came by a direct route.
pub const PATH_LEN_NONE: u8 = 0xFF;
/// The built-in public channel's secret (`MyMesh.cpp` `PUBLIC_GROUP_PSK`, base64 `izOH6cXN6mrJ5e26oRXNcg==`).
pub const PUBLIC_CHANNEL_SECRET: [u8; 16] = [
    0x8b, 0x33, 0x87, 0xe9, 0xc5, 0xcd, 0xea, 0x6a, 0xc9, 0xe5, 0xed, 0xba, 0xa1, 0x15, 0xcd, 0x72,
];

pub mod cmd {
    //! Commands, app to radio (`MyMesh.cpp` `CMD_*`).
    pub const APP_START: u8 = 1;
    pub const SEND_TXT_MSG: u8 = 2;
    pub const SEND_CHANNEL_TXT_MSG: u8 = 3;
    pub const GET_CONTACTS: u8 = 4;
    pub const GET_DEVICE_TIME: u8 = 5;
    pub const SET_DEVICE_TIME: u8 = 6;
    pub const SEND_SELF_ADVERT: u8 = 7;
    pub const SET_ADVERT_NAME: u8 = 8;
    pub const ADD_UPDATE_CONTACT: u8 = 9;
    pub const SYNC_NEXT_MESSAGE: u8 = 10;
    pub const SET_RADIO_PARAMS: u8 = 11;
    pub const SET_RADIO_TX_POWER: u8 = 12;
    pub const RESET_PATH: u8 = 13;
    pub const SET_ADVERT_LATLON: u8 = 14;
    pub const REMOVE_CONTACT: u8 = 15;
    pub const SHARE_CONTACT: u8 = 16;
    pub const EXPORT_CONTACT: u8 = 17;
    pub const IMPORT_CONTACT: u8 = 18;
    pub const REBOOT: u8 = 19;
    pub const GET_BATT_AND_STORAGE: u8 = 20;
    pub const SET_TUNING_PARAMS: u8 = 21;
    pub const DEVICE_QUERY: u8 = 22;
    pub const EXPORT_PRIVATE_KEY: u8 = 23;
    pub const IMPORT_PRIVATE_KEY: u8 = 24;
    pub const SEND_RAW_DATA: u8 = 25;
    pub const SEND_LOGIN: u8 = 26;
    pub const SEND_STATUS_REQ: u8 = 27;
    pub const HAS_CONNECTION: u8 = 28;
    pub const LOGOUT: u8 = 29;
    pub const GET_CONTACT_BY_KEY: u8 = 30;
    pub const GET_CHANNEL: u8 = 31;
    pub const SET_CHANNEL: u8 = 32;
    pub const SIGN_START: u8 = 33;
    pub const SIGN_DATA: u8 = 34;
    pub const SIGN_FINISH: u8 = 35;
    pub const SEND_TRACE_PATH: u8 = 36;
    pub const SET_DEVICE_PIN: u8 = 37;
    pub const SET_OTHER_PARAMS: u8 = 38;
    pub const SEND_TELEMETRY_REQ: u8 = 39;
    pub const GET_CUSTOM_VARS: u8 = 40;
    pub const SET_CUSTOM_VAR: u8 = 41;
    pub const GET_ADVERT_PATH: u8 = 42;
    pub const GET_TUNING_PARAMS: u8 = 43;
    pub const SEND_BINARY_REQ: u8 = 50;
    pub const FACTORY_RESET: u8 = 51;
    pub const SEND_PATH_DISCOVERY_REQ: u8 = 52;
    pub const SET_FLOOD_SCOPE_KEY: u8 = 54;
    pub const SEND_CONTROL_DATA: u8 = 55;
    pub const GET_STATS: u8 = 56;
    pub const SEND_ANON_REQ: u8 = 57;
    pub const SET_AUTOADD_CONFIG: u8 = 58;
    pub const GET_AUTOADD_CONFIG: u8 = 59;
    pub const GET_ALLOWED_REPEAT_FREQ: u8 = 60;
    pub const SET_PATH_HASH_MODE: u8 = 61;
    pub const SEND_CHANNEL_DATA: u8 = 62;
    pub const SET_DEFAULT_FLOOD_SCOPE: u8 = 63;
    pub const GET_DEFAULT_FLOOD_SCOPE: u8 = 64;
    pub const SEND_RAW_PACKET: u8 = 65;
    /// v14+: a line of the radio's own CLI (`get wifi.pwd` among them), with no authentication of its own.
    pub const RUN_CLI_COMMAND: u8 = 66;
}

pub mod resp {
    //! Replies, radio to app (`MyMesh.cpp` `RESP_CODE_*`).
    pub const OK: u8 = 0;
    pub const ERR: u8 = 1;
    pub const CONTACTS_START: u8 = 2;
    pub const CONTACT: u8 = 3;
    pub const END_OF_CONTACTS: u8 = 4;
    pub const SELF_INFO: u8 = 5;
    pub const SENT: u8 = 6;
    pub const CONTACT_MSG_RECV: u8 = 7;
    pub const CHANNEL_MSG_RECV: u8 = 8;
    pub const CURR_TIME: u8 = 9;
    pub const NO_MORE_MESSAGES: u8 = 10;
    pub const EXPORT_CONTACT: u8 = 11;
    pub const BATT_AND_STORAGE: u8 = 12;
    pub const DEVICE_INFO: u8 = 13;
    pub const PRIVATE_KEY: u8 = 14;
    pub const DISABLED: u8 = 15;
    pub const CONTACT_MSG_RECV_V3: u8 = 16;
    pub const CHANNEL_MSG_RECV_V3: u8 = 17;
    pub const CHANNEL_INFO: u8 = 18;
    pub const SIGN_START: u8 = 19;
    pub const SIGNATURE: u8 = 20;
    pub const CUSTOM_VARS: u8 = 21;
    pub const ADVERT_PATH: u8 = 22;
    pub const TUNING_PARAMS: u8 = 23;
    pub const STATS: u8 = 24;
    pub const AUTOADD_CONFIG: u8 = 25;
    pub const ALLOWED_REPEAT_FREQ: u8 = 26;
    pub const CHANNEL_DATA_RECV: u8 = 27;
    pub const DEFAULT_FLOOD_SCOPE: u8 = 28;
    pub const CLI_REPLY: u8 = 29;
}

pub mod push {
    //! Frames the radio sends at any time (`MyMesh.cpp` `PUSH_CODE_*`): every code from 0x80 up.
    pub const ADVERT: u8 = 0x80;
    pub const PATH_UPDATED: u8 = 0x81;
    pub const SEND_CONFIRMED: u8 = 0x82;
    pub const MSG_WAITING: u8 = 0x83;
    pub const RAW_DATA: u8 = 0x84;
    pub const LOGIN_SUCCESS: u8 = 0x85;
    pub const LOGIN_FAIL: u8 = 0x86;
    pub const STATUS_RESPONSE: u8 = 0x87;
    pub const LOG_RX_DATA: u8 = 0x88;
    pub const TRACE_DATA: u8 = 0x89;
    pub const NEW_ADVERT: u8 = 0x8A;
    pub const TELEMETRY_RESPONSE: u8 = 0x8B;
    pub const BINARY_RESPONSE: u8 = 0x8C;
    pub const PATH_DISCOVERY_RESPONSE: u8 = 0x8D;
    pub const CONTROL_DATA: u8 = 0x8E;
    pub const CONTACT_DELETED: u8 = 0x8F;
    pub const CONTACTS_FULL: u8 = 0x90;
}

pub mod err {
    //! The code in an `ERR` frame (`MyMesh.cpp` `ERR_CODE_*`).
    pub const UNSUPPORTED_CMD: u8 = 1;
    pub const NOT_FOUND: u8 = 2;
    pub const TABLE_FULL: u8 = 3;
    pub const BAD_STATE: u8 = 4;
    pub const FILE_IO_ERROR: u8 = 5;
    pub const ILLEGAL_ARG: u8 = 6;
}

pub mod stats {
    //! The second byte of `CMD_GET_STATS` and `RESP_CODE_STATS`.
    pub const CORE: u8 = 0;
    pub const RADIO: u8 = 1;
    pub const PACKETS: u8 = 2;
}
