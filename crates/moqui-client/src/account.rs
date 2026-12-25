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

//! The accounts of this device: a server and a user on it, each with its own device key (kept apart, in
//! [`crate::keys`]). The list and the current account are `accounts.json` in a directory the host gives, so they
//! survive a restart; the keys never go in it. Each account also keeps what its LAN path needs
//! (plans/archive/Chat-Mesh.md §4.8, [`crate::lan`]): the pin of its server's key and the local addresses to try when
//! the server's name cannot be reached; and its own mesh radio, when it has one (§4.7, [`crate::mesh`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::conf::DeviceMode;

/// One server and one user signed in on it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    /// Stable for the server and username ([`account_id`]): the key store's name and the page's storage scope.
    pub id: String,
    /// `https://host[:port][/path]`, no trailing slash ([`base_url`]).
    pub server: String,
    pub username: String,
    /// The user's `userId`, from the server's client config after sign-in.
    #[serde(default)]
    pub user_id: String,
    /// The user's name as the server shows it.
    #[serde(default)]
    pub display: String,
    /// The server's name, from its client config.
    #[serde(default)]
    pub server_name: String,
    /// `Personal` or `Shared`, chosen when the account is added and never lowered ([`Accounts::put`],
    /// [`Accounts::set_device_mode`]); none for an account from before MD4, which the host treats as `choose`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "device_mode_of"
    )]
    pub device_mode: Option<DeviceMode>,
    /// The SHA-256 of each key the server presents on a local address (hex), as its client config listed them last over
    /// the public name (the nodes behind one name may each have their own). Empty until then, and an account with none
    /// never uses a local address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// When each of `pins` was last named by the server over its public name (Unix seconds). One not named for
    /// [`PIN_DAYS`], or with no date, is not used ([`Account::good_pins`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pin_dates: BTreeMap<String, u64>,
    /// Local addresses the user entered (`host:port`, `host`), for a routed network with no multicast.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_addresses: Vec<String>,
    /// The local addresses the server announced in its client config.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_local: Vec<String>,
    /// The local addresses the server's radio said since then: of these only ones in the private ranges are tried
    /// ([`crate::lan`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mesh_local: Vec<String>,
    /// The local addresses that answered with the pinned key, the last first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remembered_local: Vec<String>,
    /// The account's own mesh radio, its path to the server when IP cannot reach it (plans/archive/Chat-Mesh.md §4.7,
    /// [`crate::mesh`]); none when the user set none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio: Option<RadioSetting>,
    /// How far the server's clock was ahead of this device's when it last answered, in milliseconds, to a minute
    /// ([`crate::lan::Routes::answered_at`]): whether a ring is late is told by the server's clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_offset_ms: Option<i64>,
}

/// How long a pin is good after the server last named it over its public name.
pub const PIN_DAYS: u64 = 30;

/// A day in seconds.
const DAY: u64 = 24 * 60 * 60;

impl Account {
    /// The pins good at `now` (Unix seconds): those the server named within [`PIN_DAYS`]. A date more than a day ahead
    /// of `now` is none, as this device's clock was wrong when it was kept or is now.
    #[must_use]
    pub fn good_pins(&self, now: u64) -> Vec<[u8; 32]> {
        self.pins
            .iter()
            .filter(|pin| {
                self.pin_dates.get(*pin).is_some_and(|named| {
                    *named <= now.saturating_add(DAY) && now.saturating_sub(*named) < PIN_DAYS * DAY
                })
            })
            .filter_map(|pin| moqui_lib::tls_pin::parse_hex(pin))
            .collect()
    }
}

/// How the app reaches the account's mesh radio, and how it uses it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RadioSetting {
    /// `serial` (a USB companion, by its device path) or `tcp` (a Wi-Fi companion on the local network); on a phone
    /// also `usb` (a USB companion through Android's USB host API) and `ble` (a Bluetooth companion), the host app's
    /// own links (plans/archive/Chat-Mesh.md §4.7, CM10).
    pub kind: String,
    /// The serial device (`/dev/ttyACM0`, `COM5`); for `usb` the device's vendor and product ids (`6790:29987`), for
    /// `ble` the radio's Bluetooth address.
    #[serde(default)]
    pub path: String,
    /// A USB or Bluetooth radio's name as the phone found it, for the dialog.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The Wi-Fi companion's host and port (5000 by default).
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_radio_port")]
    pub port: u16,
    /// Ask the radio for its waiting messages on a timer while the app runs (plans/archive/Chat-Mesh.md §4.7, decided
    /// 2026-12-01); off, they are read when the radio says some wait.
    #[serde(default = "default_true")]
    pub poll: bool,
    /// The timer's period, seconds.
    #[serde(default = "default_poll_seconds")]
    pub poll_seconds: u32,
    /// On a phone: the radio is kept, and polled, while the app is in the background, by a foreground service with
    /// its notification (off by default, plans/archive/Chat-Mesh.md §4.7); off, it is read only while the app is in
    /// front, and not polled.
    #[serde(default)]
    pub background: bool,
    /// Send this device's position as the radio's own advert position (plans/archive/Chat-Mesh.md §4.11, CM16): public
    /// to everyone on the mesh who hears it, so off by default. On a phone the position is its location share's while
    /// it sends one; on the desktop the one entered below ([`crate::mesh`] `own_position`).
    #[serde(default)]
    pub position_out: bool,
    /// The position entered by hand, millionths of a degree (MeshCore's unit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude_e6: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude_e6: Option<i32>,
}

impl Default for RadioSetting {
    fn default() -> Self {
        RadioSetting {
            kind: "tcp".to_string(),
            path: String::new(),
            name: String::new(),
            host: String::new(),
            port: default_radio_port(),
            poll: true,
            poll_seconds: default_poll_seconds(),
            background: false,
            position_out: false,
            latitude_e6: None,
            longitude_e6: None,
        }
    }
}

fn default_poll_seconds() -> u32 {
    30
}

fn default_radio_port() -> u16 {
    5000
}

fn default_true() -> bool {
    true
}

/// What `accounts.json` holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    current: Option<String>,
}

/// The accounts of this device and which one the windows show.
#[derive(Debug)]
pub struct Accounts {
    file: PathBuf,
    stored: Stored,
}

impl Accounts {
    /// The accounts kept in `dir`; none when there is no file yet, or it does not parse (logged).
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("accounts.json");
        let stored = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                tracing::error!("{} does not parse, starting with no accounts: {err}", file.display());
                Stored::default()
            }),
            Err(_) => Stored::default(),
        };
        Self { file, stored }
    }

    /// Write the list and the current account.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory or file cannot be written.
    pub fn save(&self) -> Result<(), Error> {
        let text = serde_json::to_string_pretty(&self.stored).map_err(|err| Error::new(err.to_string()))?;
        crate::files::write_private(&self.file, text.as_bytes())
            .map_err(|err| Error::new(format!("{}: {err}", self.file.display())))
    }

    pub fn list(&self) -> &[Account] {
        &self.stored.accounts
    }

    pub fn get(&self, id: &str) -> Option<&Account> {
        self.stored.accounts.iter().find(|account| account.id == id)
    }

    /// The account the windows show, if it is still in the list.
    pub fn current(&self) -> Option<&Account> {
        self.get(self.stored.current.as_deref()?)
    }

    /// Make `id` current; false when there is no such account.
    pub fn set_current(&mut self, id: &str) -> bool {
        let known = self.get(id).is_some();
        if known {
            self.stored.current = Some(id.to_string());
        }
        known
    }

    /// Add the account with its device mode, or replace the one with its id. A replaced account keeps a mode that
    /// keeps more ([`kept_mode`]): a personal account signed in again as shared stays personal. It keeps its LAN path
    /// (the pins, the addresses entered, announced and remembered) where the new one has none.
    pub fn put(&mut self, mut account: Account) {
        account.device_mode = account.device_mode.filter(|mode| *mode != DeviceMode::Choose);
        match self.stored.accounts.iter_mut().find(|kept| kept.id == account.id) {
            Some(kept) => {
                account.device_mode = kept_mode(kept.device_mode, account.device_mode);
                if account.pins.is_empty() {
                    account.pin_dates = std::mem::take(&mut kept.pin_dates);
                }
                for (new, old) in [
                    (&mut account.pins, &mut kept.pins),
                    (&mut account.local_addresses, &mut kept.local_addresses),
                    (&mut account.server_local, &mut kept.server_local),
                    (&mut account.mesh_local, &mut kept.mesh_local),
                    (&mut account.remembered_local, &mut kept.remembered_local),
                ] {
                    if new.is_empty() {
                        *new = std::mem::take(old);
                    }
                }
                if account.radio.is_none() {
                    account.radio = kept.radio.take();
                }
                account.clock_offset_ms = account.clock_offset_ms.or(kept.clock_offset_ms);
                *kept = account;
            }
            None => self.stored.accounts.push(account),
        }
    }

    /// Set the device mode of `id`, only raising it: an account with none takes either, a shared one may become
    /// personal, a personal one stays personal (a shared account is removed on sign-out, so it is never lowered back).
    /// `Choose` changes nothing. False when there is no such account or the mode was not changed.
    pub fn set_device_mode(&mut self, id: &str, mode: DeviceMode) -> bool {
        let Some(kept) = self.stored.accounts.iter_mut().find(|kept| kept.id == id) else {
            return false;
        };
        let wanted = Some(mode).filter(|mode| *mode != DeviceMode::Choose);
        let next = kept_mode(kept.device_mode, wanted);
        let changed = next != kept.device_mode;
        kept.device_mode = next;
        changed
    }

    /// Set the local addresses the user entered for `id` (blank ones dropped, each once); false when there is no such
    /// account.
    pub fn set_local_addresses(&mut self, id: &str, addresses: &[String]) -> bool {
        let Some(kept) = self.stored.accounts.iter_mut().find(|kept| kept.id == id) else {
            return false;
        };
        let mut entered: Vec<String> = Vec::new();
        for address in addresses
            .iter()
            .map(|address| address.trim())
            .filter(|address| !address.is_empty())
        {
            if !entered.iter().any(|known| known == address) {
                entered.push(address.to_string());
            }
        }
        kept.local_addresses = entered;
        true
    }

    /// Set the account's mesh radio (none: no radio); false when there is no such account.
    pub fn set_radio(&mut self, id: &str, radio: Option<RadioSetting>) -> bool {
        let Some(kept) = self.stored.accounts.iter_mut().find(|kept| kept.id == id) else {
            return false;
        };
        kept.radio = radio;
        true
    }

    /// The accounts on the server `base`, to change.
    pub(crate) fn on_server(&mut self, base: &str) -> impl Iterator<Item = &mut Account> {
        let base = base.to_string();
        self.stored
            .accounts
            .iter_mut()
            .filter(move |account| account.server == base)
    }

    /// Remove the account; when it was current, no account is.
    pub fn remove(&mut self, id: &str) {
        self.stored.accounts.retain(|account| account.id != id);
        if self.stored.current.as_deref() == Some(id) {
            self.stored.current = None;
        }
    }
}

/// The mode an account keeps when `wanted` comes for it: never lowered from personal, as personal keeps more data;
/// none (not chosen) takes what comes.
pub fn kept_mode(current: Option<DeviceMode>, wanted: Option<DeviceMode>) -> Option<DeviceMode> {
    match (current, wanted) {
        (Some(DeviceMode::Personal), _) | (_, Some(DeviceMode::Personal)) => Some(DeviceMode::Personal),
        (Some(DeviceMode::Shared), _) | (_, Some(DeviceMode::Shared)) => Some(DeviceMode::Shared),
        _ => None,
    }
}

/// `deviceMode` of `accounts.json`: `personal` or `shared`; anything else (`choose`, a mode of a newer client, a value
/// that is not text) is none, logged, rather than the whole file failing to parse, which would lose the accounts on the
/// next save.
fn device_mode_of<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<DeviceMode>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value.as_str().map(DeviceMode::parse) {
        Some(Some(DeviceMode::Choose)) => None,
        Some(Some(mode)) => Some(mode),
        _ if value.is_null() => None,
        _ => {
            tracing::warn!("accounts.json deviceMode {value} is not known, taken as not chosen");
            None
        }
    })
}

/// `https://host[:port][/path]` from what the user typed, refusing plain http: the password and then the key would
/// cross the network in the clear. A debug build also takes `http://` to this machine (`localhost`, `127.0.0.1`,
/// `[::1]`), for a development server (`adb reverse`); a release build does not, as any app of the phone, or any user of
/// the computer, may listen on a loopback port and so be handed the password (plans/archive/Security-Review.md SEC-CLI-109).
///
/// # Errors
///
/// Returns an error for a url that does not parse, a scheme other than http(s), or `http://` that is not to this
/// machine in a debug build.
pub fn base_url(server: &str) -> Result<String, Error> {
    base_url_with(server, cfg!(debug_assertions))
}

/// [`base_url`], taking `http://` to this machine when `loopback_http`.
///
/// # Errors
///
/// As [`base_url`].
pub fn base_url_with(server: &str, loopback_http: bool) -> Result<String, Error> {
    let typed = server.trim();
    let with_scheme = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = reqwest::Url::parse(&with_scheme).map_err(|err| Error::new(format!("{typed}: {err}")))?;
    let Some(host) = url.host_str().filter(|host| !host.is_empty()) else {
        return Err(Error::new(format!("{typed}: no host")));
    };
    match url.scheme() {
        "https" => {}
        "http" if loopback_http && matches!(host, "localhost" | "127.0.0.1" | "[::1]") => {}
        "http" if loopback_http => {
            return Err(Error::new(format!(
                "{typed}: plain http sends the password over the network; use https, or http to this machine"
            )))
        }
        "http" => {
            return Err(Error::new(format!(
                "{typed}: plain http sends the password in the clear; use https"
            )))
        }
        other => return Err(Error::new(format!("{typed}: {other} is not http or https"))),
    }
    let port = url.port().map(|port| format!(":{port}")).unwrap_or_default();
    Ok(format!(
        "{}://{host}{port}{}",
        url.scheme(),
        url.path().trim_end_matches('/')
    ))
}

/// The id of a server's account: the host for a reader, and a hash of the base url and username so two users, or two
/// servers on one host, do not share one. Letters, digits, `.` and `-` only, as a key store and a storage key take.
pub fn account_id(base: &str, username: &str) -> String {
    let host: String = reqwest::Url::parse(base)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let digest = Sha256::digest(format!("{base}\n{username}").as_bytes());
    format!("{host}-{}", &moqui_lib::codec::hex_encode(&digest)[..12])
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
