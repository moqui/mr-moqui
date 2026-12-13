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

use std::io::Read;

use moqui_mesh::link::Connector;

use super::*;

/// A device "opened" as Kotlin's would be: its feed kept under a new connection number, which the test then feeds as
/// `Native.meshData` and `Native.meshClosed` do.
struct Opened {
    conn: Mutex<Option<i64>>,
}

impl HostPort for Opened {
    fn open(&self, feed: HostFeed) -> io::Result<()> {
        let conn = NEXT_CONN.fetch_add(1, Ordering::SeqCst);
        feeds(|feeds| feeds.insert(conn, feed));
        *self.conn.lock().unwrap() = Some(conn);
        Ok(())
    }

    fn write(&self, _data: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn close(&self) {}

    fn describe(&self) -> String {
        "opened".to_string()
    }
}

fn opened(framing: Framing) -> (i64, moqui_mesh::link::Link) {
    let port = Arc::new(Opened { conn: Mutex::new(None) });
    let link = HostConnector::new(port.clone(), framing).connect().unwrap();
    let conn = port.conn.lock().unwrap().unwrap();
    (conn, link)
}

#[test]
fn a_notification_goes_to_its_connection_whole() {
    let (conn, mut link) = opened(Framing::Datagram);
    let frame: Vec<u8> = (0..176u8).collect();
    data(conn, &frame);
    // another connection's late callback goes nowhere
    data(conn + 1_000, &[0x83]);
    let mut buf = [0u8; 1024];
    assert_eq!(link.reader.read(&mut buf).unwrap(), 176);
    assert_eq!(&buf[..176], frame.as_slice());
}

#[test]
fn a_device_lost_ends_its_link_with_the_reason() {
    let (conn, mut link) = opened(Framing::Stream);
    data(conn, &[b'>', 1, 0, 0x83]);
    closed(conn, "the USB device was unplugged");
    let mut buf = [0u8; 16];
    assert_eq!(
        link.reader.read(&mut buf).unwrap(),
        4,
        "what came before the loss is read first"
    );
    let err = link.reader.read(&mut buf).unwrap_err();
    assert_eq!(err.to_string(), "the USB device was unplugged");
    // and the connection is gone: more data for it is dropped
    data(conn, &[1]);
    assert!(feeds(|feeds| !feeds.contains_key(&conn)));
}

#[test]
fn usb_is_a_stream_and_bluetooth_frames_and_wi_fi_is_the_clients() {
    assert_eq!(framing_of("usb"), Some(Framing::Stream));
    assert_eq!(framing_of("ble"), Some(Framing::Datagram));
    assert_eq!(framing_of("tcp"), None);
    let radios = PhoneRadios;
    assert_eq!(radios.kinds(), ["usb", "ble", "tcp"]);
    let wifi = RadioSetting::default();
    assert!(
        radios.connector(&wifi).is_none(),
        "a Wi-Fi radio is moqui-client's own TCP link"
    );
    assert!(radios.prepare(&wifi).is_ok(), "nothing to ask for a Wi-Fi radio");
    assert!(radios.devices("tcp").is_err());
}

#[test]
fn a_device_that_does_not_open_keeps_no_connection() {
    let port = Arc::new(PhonePort::new("ble", "C0:FF:EE:00:11:22"));
    let err = HostConnector::new(port.clone(), Framing::Datagram)
        .connect()
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::NotConnected);
    assert_eq!(port.conn(), None);
    assert!(
        port.write(&[0x16, 0x03]).is_err(),
        "nothing is written to a device not open"
    );
}
