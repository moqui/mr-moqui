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

//! A phone's radio on the app's own links (plans/Chat-Mesh.md §4.7, CM10), with a fake host in place of the Android
//! shell: its Bluetooth link a fake transport that hands a fake radio's frames over whole; the kinds the dialog
//! offers, the platform's question when a radio is added, and the radio kept, or closed, with the app in the
//! background.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_mesh::fake::{FakeMesh, FakeRadioConfig};
use moqui_mesh::link::{Framing, HostFeed, HostPort};
use moqui_mesh::meshcore::{encode_frame, Direction, FrameDecoder};
use moqui_mesh::MeshNetwork;
use serde_json::{json, Value};

use super::*;
use crate::account::{Account, RadioSetting};
use crate::conf::ClientConf;
use crate::keys::{FileKeyStore, Keys};

const ACCOUNT: &str = "phone";

/// A Bluetooth radio, played by a fake radio's TCP port: its stream frames handed over one at a time, as
/// notifications, and each write (one frame) framed back.
struct Ble {
    port: u16,
    stream: Mutex<Option<TcpStream>>,
}

impl HostPort for Ble {
    fn open(&self, feed: HostFeed) -> io::Result<()> {
        let stream = TcpStream::connect(("127.0.0.1", self.port))?;
        let mut reader = stream.try_clone()?;
        *self.stream.lock().unwrap() = Some(stream);
        std::thread::spawn(move || {
            let mut decoder = FrameDecoder::new(Direction::FromRadio);
            let mut buf = [0u8; 512];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if !decoder.push(&buf[..n]).iter().all(|frame| feed.data(frame)) {
                    return;
                }
            }
            feed.closed("out of range");
        });
        Ok(())
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        let frame = encode_frame(Direction::ToRadio, data).map_err(|e| io::Error::other(e.to_string()))?;
        match self.stream.lock().unwrap().as_mut() {
            Some(stream) => stream.write_all(&frame),
            None => Err(io::Error::other("not open")),
        }
    }

    fn close(&self) {
        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn describe(&self) -> String {
        format!("ble fake {}", self.port)
    }
}

/// The phone's side, faked: what it was asked, and whether it keeps a radio in the background.
#[derive(Default)]
struct Phone {
    prepared: Mutex<Vec<String>>,
    background: Mutex<Option<bool>>,
}

impl HostRadios for Phone {
    fn kinds(&self) -> Vec<String> {
        ["usb", "ble", "tcp"].map(str::to_string).to_vec()
    }

    fn devices(&self, kind: &str) -> Result<Vec<Value>, String> {
        Ok(vec![json!({ "address": format!("{kind}-1"), "name": "MeshCore-1" })])
    }

    fn prepare(&self, setting: &RadioSetting) -> Result<(), String> {
        self.prepared.lock().unwrap().push(setting.path.clone());
        if setting.path == "refused" {
            return Err("Bluetooth is not allowed".to_string());
        }
        Ok(())
    }

    fn connector(&self, setting: &RadioSetting) -> Option<HostConnector> {
        let port: u16 = setting.path.parse().ok()?;
        let ble = Arc::new(Ble {
            port,
            stream: Mutex::new(None),
        });
        Some(HostConnector::new(ble, Framing::Datagram))
    }

    fn keep_in_background(&self, wanted: bool) {
        *self.background.lock().unwrap() = Some(wanted);
    }
}

struct NoPages;

impl ClientHost for NoPages {
    fn page_account(&self, _page: &str) -> Option<String> {
        None
    }

    fn is_shell(&self, _page: &str) -> bool {
        false
    }

    fn notify_pages(&self, _account: &str, _event: &Value) {}

    fn socket_event(&self, _page: &str, _id: u64, _event: &Value) {}

    fn check_key(&self, _account: &Account) {}
}

struct App {
    client: Arc<Client>,
    phone: Arc<Phone>,
    dir: std::path::PathBuf,
}

impl Drop for App {
    fn drop(&mut self) {
        self.client.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn phone_app(name: &str) -> App {
    let dir = std::env::temp_dir().join(format!("moqui-client-phone-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir.join("keys"))), "file");
    let client = Arc::new(Client::new(&dir, keys, Box::new(ClientConf::default)).unwrap());
    {
        let mut accounts = client.accounts().lock().unwrap();
        accounts.put(Account {
            id: ACCOUNT.to_string(),
            server: "https://server.invalid".to_string(),
            username: "john.doe".to_string(),
            ..Default::default()
        });
        accounts.save().unwrap();
    }
    client.keys().set(ACCOUNT, "test-device-key").unwrap();
    let phone = Arc::new(Phone::default());
    set_host_radios(&client, phone.clone());
    let host: Arc<dyn ClientHost> = Arc::new(NoPages);
    start(&client, &host);
    App { client, phone, dir }
}

fn ble(port: u16, background: bool) -> RadioSetting {
    RadioSetting {
        kind: "ble".to_string(),
        path: port.to_string(),
        name: "MeshCore-1".to_string(),
        background,
        ..RadioSetting::default()
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited too long for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn connected(app: &App) -> bool {
    status(&app.client, ACCOUNT)["connected"] == json!(true)
}

#[test]
fn a_bluetooth_radio_connects_over_the_apps_link() {
    let mesh = FakeMesh::new();
    let radio = mesh.add(FakeRadioConfig::named("Pocket")).unwrap();
    let app = phone_app("ble");

    let before = status(&app.client, ACCOUNT);
    assert_eq!(before["kinds"], json!(["usb", "ble", "tcp"]));
    assert_eq!(before["backgroundService"], json!(true));
    assert_eq!(
        devices(&app.client, "ble").unwrap()["devices"][0]["name"],
        json!("MeshCore-1")
    );
    assert!(
        devices(&app.client, "tcp").is_err(),
        "a Wi-Fi radio is typed in, not looked for"
    );

    set_radio(&app.client, ACCOUNT, Some(ble(radio.port(), false))).unwrap();
    assert_eq!(*app.phone.prepared.lock().unwrap(), vec![radio.port().to_string()]);
    wait_for("the radio over Bluetooth", || connected(&app));
    let link = app.client.mesh.link_of(ACCOUNT).unwrap();
    assert_eq!(link.core.identity().map(|i| i.name), Some("Pocket".to_string()));
    assert_eq!(*app.phone.background.lock().unwrap(), Some(false));
}

#[test]
fn a_radio_the_platform_refuses_or_does_not_offer_is_not_saved() {
    let app = phone_app("refused");
    let refused = RadioSetting {
        path: "refused".to_string(),
        ..ble(1, false)
    };
    assert_eq!(
        set_radio(&app.client, ACCOUNT, Some(refused)),
        Err("Bluetooth is not allowed".to_string())
    );
    let serial = RadioSetting {
        kind: "serial".to_string(),
        path: "/dev/ttyACM0".to_string(),
        ..RadioSetting::default()
    };
    assert!(
        set_radio(&app.client, ACCOUNT, Some(serial)).is_err(),
        "a phone has no serial ports"
    );
    let kept = app
        .client
        .accounts()
        .lock()
        .unwrap()
        .get(ACCOUNT)
        .unwrap()
        .radio
        .clone();
    assert_eq!(kept, None);
}

#[test]
fn in_the_background_only_a_radio_kept_there_stays_open() {
    let mesh = FakeMesh::new();
    let radio = mesh.add(FakeRadioConfig::named("Pocket")).unwrap();
    let app = phone_app("background");
    set_radio(&app.client, ACCOUNT, Some(ble(radio.port(), false))).unwrap();
    wait_for("the radio", || connected(&app));

    // the app went to the back: the radio closes, and nothing keeps the process for it
    foreground(&app.client, false);
    assert!(app.client.mesh.link_of(ACCOUNT).is_none());
    assert_eq!(*app.phone.background.lock().unwrap(), Some(false));
    // back in front: open again
    foreground(&app.client, true);
    wait_for("the radio again", || connected(&app));

    // kept in the background: the host holds its service, and the radio stays open in the back
    set_radio(&app.client, ACCOUNT, Some(ble(radio.port(), true))).unwrap();
    assert_eq!(*app.phone.background.lock().unwrap(), Some(true));
    foreground(&app.client, false);
    assert!(app.client.mesh.link_of(ACCOUNT).is_some());
    wait_for("the radio in the background", || connected(&app));
    assert_eq!(*app.phone.background.lock().unwrap(), Some(true));

    // removed: the service goes
    set_radio(&app.client, ACCOUNT, None).unwrap();
    assert_eq!(*app.phone.background.lock().unwrap(), Some(false));
}
