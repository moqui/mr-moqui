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

//! The server's record of a device memory (`org.moqui.security.VaultServices`, `/rest/s1/vault/deviceMemories`): made
//! when the user asks the device to remember the key, read before the device opens the key from memory and while a
//! session opened from it is open, and ended when the device forgets it. The record holds the server's half of the
//! memory's key (`memorySecret`), which the server hands out only while the record is live: one taken off the user's
//! list, past its time, for a replaced personal key, or asked for with a device key the server no longer takes is a
//! memory that cannot open again. The secret is kept in this process only while the key is made, and zeroed after.

use moqui_lib::error::Error;
use moqui_vault::keys::Key32;
use moqui_vault::text::unhex;
use serde_json::{json, Value};
use zeroize::Zeroizing;

/// What the server said, or why it did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerError {
    /// 401: the server no longer takes the account's device key (signed out elsewhere, revoked, run out).
    Revoked,
    /// The server could not be reached.
    Unreachable(String),
    /// The server refused, with its reason.
    Refused(String),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Revoked => f.write_str("the server no longer takes this device's key"),
            Self::Unreachable(why) => write!(f, "the server could not be reached: {why}"),
            Self::Refused(why) => write!(f, "the server refused: {why}"),
        }
    }
}

/// A memory the server recorded: when it ends (epoch millis, perhaps sooner than asked: its
/// `vault@device-memory-max-hours`) and its secret, cleared on drop.
pub struct Registered {
    pub until: i64,
    pub secret: Key32,
}

/// The server's side of device memory, for an account.
pub trait MemoryServer {
    /// Record the memory `memory_id` of this device, named `device_name`, of the personal key `personal_key_id`, for
    /// `minutes`.
    ///
    /// # Errors
    ///
    /// Returns why it was not recorded.
    fn register(
        &self,
        memory_id: &str,
        personal_key_id: &str,
        device_name: &str,
        minutes: u32,
    ) -> Result<Registered, ServerError>;

    /// The memory's secret while the record is live; none once it is not.
    ///
    /// # Errors
    ///
    /// [`ServerError::Revoked`] when the device key is no longer taken, else why the server did not answer.
    fn check(&self, memory_id: &str) -> Result<Option<Key32>, ServerError>;

    /// End the memory on the server.
    ///
    /// # Errors
    ///
    /// Returns why it did not.
    fn forget(&self, memory_id: &str) -> Result<(), ServerError>;
}

/// The vault REST of the account's server, with its device key.
pub struct RestMemoryServer<'a> {
    /// The server's base url.
    pub server: &'a str,
    pub key: &'a str,
}

/// The secret of a server's answer, which is then scrubbed from it.
pub(crate) fn secret_of(answer: &mut Value) -> Result<Key32, ServerError> {
    let text = Zeroizing::new(answer["memorySecret"].as_str().unwrap_or("").to_string());
    moqui_vault::ops::shapes::scrub(answer);
    let bytes = Zeroizing::new(
        unhex(&text).map_err(|_| ServerError::Refused("the server's memory secret is not hex".to_string()))?,
    );
    Key32::from_slice(&bytes)
        .map_err(|_| ServerError::Refused("the server's memory secret is not 32 bytes".to_string()))
}

impl RestMemoryServer<'_> {
    fn url(&self, memory_id: Option<&str>) -> String {
        let base = format!("{}/rest/s1/vault/deviceMemories", self.server.trim_end_matches('/'));
        match memory_id {
            Some(id) => format!(
                "{base}/{}",
                url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>()
            ),
            None => base,
        }
    }

    fn send(&self, request: reqwest::blocking::RequestBuilder) -> Result<Value, ServerError> {
        send_keyed(request, self.key)
    }

    fn client() -> Result<reqwest::blocking::Client, ServerError> {
        client()
    }
}

/// The app's HTTP client for a vault request.
pub(crate) fn client() -> Result<reqwest::blocking::Client, ServerError> {
    crate::http::client().map_err(|err: Error| ServerError::Unreachable(err.to_string()))
}

/// Send a vault request with the account's device key: its JSON answer, [`ServerError::Revoked`] on a 401, the
/// server's reason on another error.
pub(crate) fn send_keyed(request: reqwest::blocking::RequestBuilder, key: &str) -> Result<Value, ServerError> {
    let response = request
        .header("Accept", "application/json")
        .header("login_key", key)
        .send()
        .map_err(|err| ServerError::Unreachable(crate::http::transport(err)))?;
    let status = response.status().as_u16();
    if status == 401 {
        return Err(ServerError::Revoked);
    }
    let text = Zeroizing::new(response.text().unwrap_or_default());
    let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    answer_of(status, body)
}

/// A vault REST answer by its status: the body, or the server's reason (`errors`) for an error.
pub fn answer_of(status: u16, body: Value) -> Result<Value, ServerError> {
    if status == 401 {
        return Err(ServerError::Revoked);
    }
    if status >= 400 {
        let reason = body["errors"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(ServerError::Refused(reason));
    }
    Ok(body)
}

impl MemoryServer for RestMemoryServer<'_> {
    fn register(
        &self,
        memory_id: &str,
        personal_key_id: &str,
        device_name: &str,
        minutes: u32,
    ) -> Result<Registered, ServerError> {
        let body = json!({ "deviceMemoryId": memory_id, "personalKeyId": personal_key_id, "deviceName": device_name,
                           "minutes": minutes });
        let request = Self::client()?
            .post(self.url(None))
            .header("Content-Type", "application/json")
            .body(body.to_string());
        let mut answer = self.send(request)?;
        let until = answer["thruStamp"]
            .as_i64()
            .ok_or_else(|| ServerError::Refused("the server did not say when the memory ends".to_string()))?;
        Ok(Registered {
            until,
            secret: secret_of(&mut answer)?,
        })
    }

    fn check(&self, memory_id: &str) -> Result<Option<Key32>, ServerError> {
        let mut answer = self.send(Self::client()?.get(self.url(Some(memory_id))))?;
        if answer["live"].as_bool() != Some(true) {
            return Ok(None);
        }
        secret_of(&mut answer).map(Some)
    }

    fn forget(&self, memory_id: &str) -> Result<(), ServerError> {
        self.send(Self::client()?.delete(self.url(Some(memory_id)))).map(|_| ())
    }
}
