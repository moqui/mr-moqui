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

//! The phone's own mesh radio (plans/archive/Chat-Mesh.md §4.7, CM10): an account's radio on USB (Android's USB host
//! API with usb-serial-for-android: CDC-ACM, CP210x, CH340) or Bluetooth LE (the Nordic UART service), whose device I/O
//! is Kotlin's (`gen/android/.../MeshRadio.kt`) and whose codec, session and everything after are moqui-client's mesh,
//! as on the desktop; a Wi-Fi radio is moqui-client's own TCP link, local addresses only. [`PhoneRadios`] is the
//! client's [`HostRadios`]: the dialog's kinds, the devices to choose, the platform's questions when a radio is added,
//! each radio's link ([`PhonePort`], one open device a connection number) and the foreground service that keeps a
//! radio while the app is in the background.
//!
//! The JNI surface, kept small: Rust calls `MeshRadio.open`, `write` and `close` for a link, `devices`, `prepare` and
//! `keepInBackground` for the dialog and the service; Kotlin calls `Native.meshData` (bytes from USB, or one whole
//! Bluetooth notification), `Native.meshClosed` (the device lost) and `Native.meshForeground` (the activity started or
//! stopped). A device's open returns once it is connected (Bluetooth: its MTU asked, its notifications on), so there
//! is no separate connected event.

// The entry points and the platform's calls are Android's; the routing is tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use moqui_client::account::RadioSetting;
use moqui_client::mesh::HostRadios;
use moqui_mesh::link::{Framing, HostConnector, HostFeed, HostPort};
use serde_json::Value;

/// The open devices' feeds, by connection number.
static FEEDS: Mutex<Option<HashMap<i64, HostFeed>>> = Mutex::new(None);

/// The next connection number; each open of a device has its own, so a late callback of a closed one goes nowhere.
static NEXT_CONN: AtomicI64 = AtomicI64::new(1);

/// The kinds of radio the phone offers, in the dialog's order.
const KINDS: [&str; 3] = ["usb", "ble", "tcp"];

/// How a kind's frames come: USB is a serial stream, Bluetooth one frame per write and notification.
pub(crate) fn framing_of(kind: &str) -> Option<Framing> {
    match kind {
        "usb" => Some(Framing::Stream),
        "ble" => Some(Framing::Datagram),
        _ => None,
    }
}

fn feeds<T>(work: impl FnOnce(&mut HashMap<i64, HostFeed>) -> T) -> T {
    work(moqui_lib::sync::lock(&FEEDS).get_or_insert_with(HashMap::new))
}

/// Bytes or a frame Kotlin read from the device of `conn` (`Native.meshData`); dropped for a connection not open.
pub(crate) fn data(conn: i64, bytes: &[u8]) {
    let feed = feeds(|feeds| feeds.get(&conn).cloned());
    if let Some(feed) = feed {
        if !feed.data(bytes) {
            feeds(|feeds| feeds.remove(&conn));
        }
    }
}

/// Kotlin lost the device of `conn` (`Native.meshClosed`): unplugged, out of range, its permission taken away.
pub(crate) fn closed(conn: i64, reason: &str) {
    if let Some(feed) = feeds(|feeds| feeds.remove(&conn)) {
        feed.closed(reason);
    }
}

/// One radio's device, opened by Kotlin with a new connection number each time.
pub(crate) struct PhonePort {
    kind: String,
    address: String,
    conn: Mutex<Option<i64>>,
}

impl PhonePort {
    pub(crate) fn new(kind: &str, address: &str) -> Self {
        PhonePort {
            kind: kind.to_string(),
            address: address.to_string(),
            conn: Mutex::new(None),
        }
    }

    fn conn(&self) -> Option<i64> {
        *moqui_lib::sync::lock(&self.conn)
    }
}

impl HostPort for PhonePort {
    fn open(&self, feed: HostFeed) -> io::Result<()> {
        let conn = NEXT_CONN.fetch_add(1, Ordering::SeqCst);
        feeds(|feeds| feeds.insert(conn, feed));
        *moqui_lib::sync::lock(&self.conn) = Some(conn);
        match platform::open(conn, &self.kind, &self.address) {
            Ok(()) => Ok(()),
            Err(err) => {
                feeds(|feeds| feeds.remove(&conn));
                *moqui_lib::sync::lock(&self.conn) = None;
                Err(io::Error::new(io::ErrorKind::NotConnected, err))
            }
        }
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        let Some(conn) = self.conn() else {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "the radio is not open"));
        };
        platform::write(conn, data).map_err(io::Error::other)
    }

    fn close(&self) {
        let Some(conn) = moqui_lib::sync::lock(&self.conn).take() else {
            return;
        };
        feeds(|feeds| feeds.remove(&conn));
        platform::close(conn);
    }

    fn describe(&self) -> String {
        format!("{} {}", self.kind, self.address)
    }
}

/// The phone's radio links for moqui-client's mesh.
pub(crate) struct PhoneRadios;

impl HostRadios for PhoneRadios {
    fn kinds(&self) -> Vec<String> {
        KINDS.map(str::to_string).to_vec()
    }

    fn devices(&self, kind: &str) -> Result<Vec<Value>, String> {
        if framing_of(kind).is_none() {
            return Err(format!("No {kind} radios to look for"));
        }
        let found: Value = serde_json::from_str(&platform::devices(kind)?).map_err(|err| err.to_string())?;
        if let Some(error) = found["error"].as_str() {
            return Err(error.to_string());
        }
        Ok(found["devices"].as_array().cloned().unwrap_or_default())
    }

    fn prepare(&self, setting: &RadioSetting) -> Result<(), String> {
        if framing_of(&setting.kind).is_none() {
            return Ok(());
        }
        platform::prepare(&setting.kind, setting.path.trim())
    }

    fn connector(&self, setting: &RadioSetting) -> Option<HostConnector> {
        let framing = framing_of(&setting.kind)?;
        let port = PhonePort::new(&setting.kind, setting.path.trim());
        Some(HostConnector::new(Arc::new(port), framing))
    }

    fn keep_in_background(&self, wanted: bool) {
        platform::keep_in_background(wanted);
    }
}

/// The thread that tells the radios of the activity's starts and stops, in the order they came.
static FOREGROUND: Mutex<Option<std::sync::mpsc::Sender<bool>>> = Mutex::new(None);

/// The app's activity started or stopped (`Native.meshForeground`, `MainActivity.onStart`/`onStop`): only the radios
/// kept in the background stay open while it is stopped. Handled on a thread of its own, one change after another, never
/// on the activity's.
pub(crate) fn foreground(in_front: bool) {
    let mut held = moqui_lib::sync::lock(&FOREGROUND);
    if let Some(tx) = held.as_ref() {
        if tx.send(in_front).is_ok() {
            return;
        }
    }
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let started = std::thread::Builder::new()
        .name("mesh-foreground".to_string())
        .spawn(move || {
            while let Ok(mut in_front) = rx.recv() {
                // only the latest of changes that came together matters
                while let Ok(later) = rx.try_recv() {
                    in_front = later;
                }
                if let Some(core) = crate::native::current_core() {
                    moqui_client::mesh::foreground(&core, in_front);
                }
            }
        });
    match started {
        Ok(_) => {
            let _ = tx.send(in_front);
            *held = Some(tx);
        }
        Err(err) => log::warn!("Mesh radio: the app's start or stop was not told: {err}"),
    }
}

#[cfg(target_os = "android")]
mod platform {
    pub(super) use crate::android::{
        mesh_close as close, mesh_devices as devices, mesh_keep_in_background as keep_in_background, mesh_open as open,
        mesh_prepare as prepare, mesh_write as write,
    };
}

/// On the desktop (the crate's tests) there is no device to open.
#[cfg(not(target_os = "android"))]
mod platform {
    const NONE: &str = "Only on Android";

    pub(super) fn open(_conn: i64, _kind: &str, _address: &str) -> Result<(), String> {
        Err(NONE.to_string())
    }

    pub(super) fn write(_conn: i64, _data: &[u8]) -> Result<(), String> {
        Err(NONE.to_string())
    }

    pub(super) fn close(_conn: i64) {}

    pub(super) fn devices(_kind: &str) -> Result<String, String> {
        Err(NONE.to_string())
    }

    pub(super) fn prepare(_kind: &str, _address: &str) -> Result<(), String> {
        Err(NONE.to_string())
    }

    pub(super) fn keep_in_background(_wanted: bool) {}
}

#[cfg(target_os = "android")]
mod entries {
    //! `org.moqui.mobile.Native`'s mesh radio methods, on Kotlin's threads (a USB reader, Bluetooth's callbacks, the
    //! activity's); each is short and never waits on the radio.

    use jni::errors::LogErrorAndDefault;
    use jni::objects::{JByteArray, JClass, JString};
    use jni::sys::{jboolean, jlong};
    use jni::EnvUnowned;

    /// `Native.meshData(conn, data)`: bytes from USB, or one Bluetooth notification.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_mobile_Native_meshData<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        conn: jlong,
        data: JByteArray<'caller>,
    ) {
        env.with_env(|env| -> Result<(), jni::errors::Error> {
            let data = env.convert_byte_array(&data)?;
            super::data(conn, &data);
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `Native.meshClosed(conn, reason)`: the device of `conn` was lost.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_mobile_Native_meshClosed<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        conn: jlong,
        reason: JString<'caller>,
    ) {
        env.with_env(|env| -> Result<(), jni::errors::Error> {
            super::closed(conn, &reason.try_to_string(env)?);
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }

    /// `Native.meshForeground(inFront)`: the activity started or stopped.
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_mobile_Native_meshForeground<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        in_front: jboolean,
    ) {
        env.with_env(|_env| -> Result<(), jni::errors::Error> {
            super::foreground(in_front);
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
    }
}

#[cfg(test)]
#[path = "radio_tests.rs"]
mod tests;
