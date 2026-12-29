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

//! The account's mesh radio in a build without the `mesh` feature (plans/archive/Chat-Mesh.md §4.7; `mesh/mod.rs`): the
//! same calls, and no radio.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::account::RadioSetting;
use crate::app::{Client, ClientHost};
use crate::sync::flush::MeshSend;

/// The network's limit of a direct message, bytes.
pub const DIRECT_MAX: usize = 160;

const NOT_BUILT: &str = "This app is built without mesh radios";

/// No radios.
#[derive(Default)]
pub struct Radios {
    _none: (),
}

impl Radios {
    pub fn stop_all(&self) {}
}

pub(crate) fn sender<'a>(_client: &'a Client, _account: &str) -> Option<Box<dyn MeshSend + 'a>> {
    None
}

pub fn start(_client: &Arc<Client>, _host: &Arc<dyn ClientHost>) {}

pub fn apply(_client: &Arc<Client>, _account: &str) {}

/// # Errors
///
/// Always: there is no radio in this build.
pub fn set_radio(_client: &Arc<Client>, _account: &str, _setting: Option<RadioSetting>) -> Result<(), String> {
    Err(NOT_BUILT.to_string())
}

pub fn config_seen(_client: &Client, _account: &str, _mesh: &Value) {}

pub fn forget(_client: &Client, _account: &str) {}

pub fn signed_out(_client: &Client, _account: &str) -> bool {
    false
}

pub fn key_replaced(_client: &Client, _account: &str) {}

pub fn local_host(_host: &str) -> bool {
    false
}

pub fn ports() -> Vec<String> {
    Vec::new()
}

/// # Errors
///
/// Always: there is no radio in this build.
pub fn devices(_client: &Client, _kind: &str) -> Result<Value, String> {
    Err(NOT_BUILT.to_string())
}

pub fn foreground(_client: &Arc<Client>, _in_front: bool) {}

pub fn device_position(_client: &Client, _account: &str, _latitude: f64, _longitude: f64) {}

pub fn status(_client: &Client, _account: &str) -> Value {
    json!({ "available": false })
}

/// # Errors
///
/// Always: there is no radio in this build.
pub fn link(_client: &Arc<Client>, _host: &dyn ClientHost, _account: &str) -> Result<Value, String> {
    Err(NOT_BUILT.to_string())
}

/// # Errors
///
/// Always: there is no radio in this build.
pub fn keep_key(_client: &Client, _account: &str) -> Result<(), String> {
    Err(NOT_BUILT.to_string())
}

/// # Errors
///
/// Always: there is no radio in this build.
pub fn restore_key(_client: &Client, _account: &str, _radio_name: &str) -> Result<(), String> {
    Err(NOT_BUILT.to_string())
}
