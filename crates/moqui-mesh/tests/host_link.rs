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

//! The connection over a host's link (plans/archive/Chat-Mesh.md §4.7, CM10), as the Android app runs it: a fake
//! transport in place of Kotlin's USB host and Bluetooth LE, in front of a fake radio. Over "Bluetooth" every write the
//! connection makes must be one whole frame, and every frame the radio sends is fed as one notification; over "USB" the
//! bytes pass through in small pieces. Both carry a direct message each way with its acknowledgement, and a lost device
//! is opened again.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_mesh::fake::{FakeMesh, FakeRadio, FakeRadioConfig};
use moqui_mesh::link::{Framing, HostConnector, HostFeed, HostPort};
use moqui_mesh::meshcore::consts::MAX_FRAME_SIZE;
use moqui_mesh::meshcore::{encode_frame, ConnectOptions, Connection, Direction, FrameDecoder, MeshCore};
use moqui_mesh::{MeshEvent, MeshNetwork, NodeKey};

const WAIT: Duration = Duration::from_secs(3);

/// The fake transport: the device is a fake radio's TCP port. As Bluetooth it unwraps the radio's stream frames into
/// notifications and wraps each write, which must be a whole frame, back; as USB it passes the bytes through in
/// pieces of at most `piece` bytes.
struct Bridge {
    radio_port: u16,
    framing: Framing,
    piece: usize,
    stream: Mutex<Option<TcpStream>>,
    /// Every write the connection made, as the host got it.
    writes: Mutex<Vec<Vec<u8>>>,
    opens: Mutex<u32>,
}

impl Bridge {
    fn new(radio: &FakeRadio, framing: Framing) -> Arc<Bridge> {
        Arc::new(Bridge {
            radio_port: radio.port(),
            framing,
            piece: 3,
            stream: Mutex::new(None),
            writes: Mutex::new(Vec::new()),
            opens: Mutex::new(0),
        })
    }

    /// The device goes away (unplugged, out of range): the host closes it.
    fn lose(&self) {
        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

impl HostPort for Bridge {
    fn open(&self, feed: HostFeed) -> io::Result<()> {
        let stream = TcpStream::connect(("127.0.0.1", self.radio_port))?;
        let mut reader = stream.try_clone()?;
        *self.stream.lock().unwrap() = Some(stream);
        *self.opens.lock().unwrap() += 1;
        let (framing, piece) = (self.framing, self.piece);
        // the host's reading thread, as Kotlin's GATT callback or USB reader
        std::thread::spawn(move || {
            let mut decoder = FrameDecoder::new(Direction::FromRadio);
            let mut buf = [0u8; 512];
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        feed.closed("the device went away");
                        return;
                    }
                    Ok(n) => n,
                };
                let fed = match framing {
                    Framing::Datagram => decoder.push(&buf[..n]).iter().all(|frame| feed.data(frame)),
                    Framing::Stream => buf[..n].chunks(piece).all(|chunk| feed.data(chunk)),
                };
                if !fed {
                    return;
                }
            }
        });
        Ok(())
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        self.writes.lock().unwrap().push(data.to_vec());
        let bytes = match self.framing {
            Framing::Datagram => {
                assert!(data.len() <= MAX_FRAME_SIZE, "a Bluetooth write is one frame");
                encode_frame(Direction::ToRadio, data).expect("a frame")
            }
            Framing::Stream => data.to_vec(),
        };
        let mut held = self.stream.lock().unwrap();
        let stream = held.as_mut().ok_or_else(|| io::Error::other("not open"))?;
        for chunk in bytes.chunks(self.piece) {
            stream.write_all(chunk)?;
        }
        Ok(())
    }

    fn close(&self) {
        self.lose();
    }

    fn describe(&self) -> String {
        format!("fake {:?}", self.framing)
    }
}

fn connect(bridge: &Arc<Bridge>) -> MeshCore {
    let options = ConnectOptions {
        command_timeout: Duration::from_secs(1),
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        keepalive: None,
        ..ConnectOptions::default()
    };
    let port: Arc<dyn HostPort> = bridge.clone();
    let core = MeshCore::new(Connection::start(HostConnector::new(port, bridge.framing), options));
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    core
}

fn wait_for(core: &MeshCore, wanted: impl Fn(&MeshEvent) -> bool) -> MeshEvent {
    let until = Instant::now() + WAIT;
    while let Some(event) = core.next_event(until.saturating_duration_since(Instant::now())) {
        if wanted(&event) {
            return event;
        }
    }
    panic!("no matching event within {WAIT:?}");
}

/// A direct message each way between a phone's radio on `framing` and another on TCP, acknowledged.
fn exchange(framing: Framing) -> Arc<Bridge> {
    let mesh = FakeMesh::new();
    let phone = mesh.add(FakeRadioConfig::named("Phone")).unwrap();
    let other = mesh.add(FakeRadioConfig::named("Other")).unwrap();
    mesh.introduce(&phone, &other);
    let bridge = Bridge::new(&phone, framing);
    let ours = connect(&bridge);
    assert_eq!(ours.identity().map(|i| i.name), Some("Phone".to_string()));
    let theirs = MeshCore::new(Connection::start(
        moqui_mesh::link::TcpConnector::new("127.0.0.1", other.port()),
        ConnectOptions {
            keepalive: None,
            ..ConnectOptions::default()
        },
    ));
    wait_for(&theirs, |e| matches!(e, MeshEvent::Connected { .. }));

    // 160 bytes of text: the phone's send is a frame near the largest
    let text = "m".repeat(160);
    let other_key = NodeKey(other.public_key().0.to_vec());
    let sent = ours.send_direct(&other_key, &text, 1_764_600_000, 0).unwrap();
    let ack = wait_for(&ours, |e| matches!(e, MeshEvent::Acknowledged { .. }));
    assert!(matches!(ack, MeshEvent::Acknowledged { ack, .. } if ack == sent.ack));
    let got = wait_for(&theirs, |e| matches!(e, MeshEvent::Direct { .. }));
    assert!(matches!(got, MeshEvent::Direct { ref text, .. } if text.len() == 160));

    // and back: the radio's message frame of 16 + 160 bytes comes to the phone as one notification
    theirs
        .send_direct(&NodeKey(phone.public_key().0.to_vec()), &text, 1_764_600_001, 0)
        .unwrap();
    let got = wait_for(&ours, |e| matches!(e, MeshEvent::Direct { .. }));
    assert!(matches!(got, MeshEvent::Direct { ref text, sent_at: 1_764_600_001, .. } if text.len() == 160));
    bridge
}

#[test]
fn over_bluetooth_each_write_and_notification_is_one_frame() {
    let bridge = exchange(Framing::Datagram);
    let writes = bridge.writes.lock().unwrap();
    assert!(!writes.is_empty());
    for write in writes.iter() {
        assert_ne!(
            write.first(),
            Some(&b'<'),
            "a Bluetooth write carries no stream framing"
        );
        assert!(write.len() <= MAX_FRAME_SIZE);
    }
    assert!(
        writes.iter().any(|w| w.len() > 160),
        "the 160-byte text went as one write"
    );
}

#[test]
fn over_usb_the_bytes_pass_through_in_pieces() {
    let bridge = exchange(Framing::Stream);
    let writes = bridge.writes.lock().unwrap();
    assert!(
        writes.iter().all(|w| w.first() == Some(&b'<')),
        "a USB write is a framed command"
    );
}

#[test]
fn a_device_lost_is_opened_again() {
    let mesh = FakeMesh::new();
    let phone = mesh.add(FakeRadioConfig::named("Phone")).unwrap();
    let bridge = Bridge::new(&phone, Framing::Datagram);
    let ours = connect(&bridge);
    bridge.lose();
    wait_for(&ours, |e| matches!(e, MeshEvent::Disconnected { .. }));
    wait_for(&ours, |e| matches!(e, MeshEvent::Connected { .. }));
    assert_eq!(*bridge.opens.lock().unwrap(), 2);
}
