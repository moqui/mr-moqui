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

//! A fake MeshCore companion radio and a small mesh of them (plans/archive/Chat-Mesh.md §5): each radio listens on TCP
//! and speaks the companion protocol as a Wi-Fi companion does, and the mesh passes direct messages (with their
//! acknowledgements, which can be delayed or lost), channel messages and datagrams, and adverts with positions
//! between its radios. No test needs hardware: this crate's tests, the server's adapter, the desktop app and an
//! Android emulator (over `adb reverse`) all talk to it. `cargo run -p moqui-mesh --features fake --example
//! fake-radio` runs one standalone.
//!
//! What it does not model: radio range and hops (every radio hears every other at zero hops), airtime limits,
//! signatures, room servers, and a real key pair (its public key is a hash of its private key).

pub mod helper;
mod radio;

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use crate::meshcore::consts::{push, PATH_LEN_NONE};
use crate::meshcore::{encode_frame, Contact, Direction, FrameDecoder, PublicKey};
pub use radio::ack_code;
use radio::{confirmed_push, key_push, Action, State};

/// How a fake radio starts.
#[derive(Clone, Debug)]
pub struct FakeRadioConfig {
    /// Its advert name; its key is derived from it, so two radios of one name share a key.
    pub name: String,
    /// The TCP port on 127.0.0.1; 0 takes a free one.
    pub port: u16,
    pub battery_mv: u16,
    /// The position its adverts carry, degrees.
    pub position: Option<(f64, f64)>,
    pub max_channels: u8,
    pub max_contacts: u16,
    /// Waiting messages kept for the app (16 in the default build, 256 in the Bluetooth and Wi-Fi builds).
    pub queue_capacity: usize,
    /// The suggested acknowledgement timeout its `Sent` frames give.
    pub ack_timeout_ms: u32,
    /// How long an acknowledgement takes to come back.
    pub ack_delay: Duration,
    /// Answers each direct message with `echo: <text>`.
    pub echo: bool,
    /// Allows private key export and import (the default builds do).
    pub key_export: bool,
    /// Adds a radio whose advert it hears as a new contact.
    pub auto_add_contacts: bool,
    /// The SNR it reports, in quarter dB.
    pub snr_quarter_db: i8,
    pub frequency_khz: u32,
    pub bandwidth_hz: u32,
    pub spreading_factor: u8,
    pub coding_rate: u8,
    pub tx_power_dbm: i8,
}

impl FakeRadioConfig {
    /// The defaults, with this name: the EU narrow preset of the firmware's defaults (869.618 MHz, 62.5 kHz, SF 8,
    /// CR 5), a full battery and the firmware's default queue.
    pub fn named(name: &str) -> Self {
        FakeRadioConfig {
            name: name.to_string(),
            port: 0,
            battery_mv: 4100,
            position: None,
            max_channels: 8,
            max_contacts: 350,
            queue_capacity: 16,
            ack_timeout_ms: 3000,
            ack_delay: Duration::ZERO,
            echo: false,
            key_export: true,
            auto_add_contacts: true,
            snr_quarter_db: 32,
            frequency_khz: 869_618,
            bandwidth_hz: 62_500,
            spreading_factor: 8,
            coding_rate: 5,
            tx_power_dbm: 20,
        }
    }
}

struct Radio {
    state: Mutex<State>,
    /// The app's connection, one at a time; a new one replaces the old, as on the firmware.
    client: Mutex<Option<(u64, TcpStream)>>,
    clients: AtomicU64,
    mesh: Weak<MeshShared>,
    addr: SocketAddr,
    stop: AtomicBool,
    /// Reads commands and answers none, as a hung radio.
    silent: AtomicBool,
}

struct MeshShared {
    radios: Mutex<Vec<Arc<Radio>>>,
}

impl Drop for MeshShared {
    fn drop(&mut self) {
        for radio in lock(&self.radios).iter() {
            radio.stop();
        }
    }
}

// The crate has no moqui-lib dependency (it builds for Android without the framework), so not moqui_lib::sync::lock:
// the same recovery from a poisoned lock, here.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `f` after `delay`, at once when there is none.
fn after(delay: Duration, f: impl FnOnce() + Send + 'static) {
    if delay.is_zero() {
        f();
    } else {
        thread::spawn(move || {
            thread::sleep(delay);
            f();
        });
    }
}

impl Radio {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.drop_client();
        // Wake the accept loop so it sees the stop.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
    }

    fn drop_client(&self) {
        if let Some((_, stream)) = lock(&self.client).take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// Writes frames to the app, if one is connected; a failed write drops it.
    fn send(&self, frames: &[Vec<u8>]) {
        let mut client = lock(&self.client);
        let Some((_, stream)) = client.as_mut() else { return };
        for frame in frames {
            let written = encode_frame(Direction::FromRadio, frame)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
                .and_then(|bytes| stream.write_all(&bytes));
            if written.is_err() {
                *client = None;
                return;
            }
        }
    }

    fn mesh(&self) -> Option<Arc<MeshShared>> {
        self.mesh.upgrade()
    }

    /// The other radios on the mesh.
    fn others(self: &Arc<Self>) -> Vec<Arc<Radio>> {
        let Some(mesh) = self.mesh() else { return Vec::new() };
        let radios = lock(&mesh.radios);
        radios.iter().filter(|r| !Arc::ptr_eq(r, self)).cloned().collect()
    }

    fn find(&self, key: &PublicKey) -> Option<Arc<Radio>> {
        let mesh = self.mesh()?;
        let radios = lock(&mesh.radios);
        radios.iter().find(|r| r.state().key == *key).cloned()
    }

    /// Queues a received frame and tells the app.
    fn receive(&self, frame: Vec<u8>) {
        let queued = self.state().enqueue(frame);
        if queued {
            self.send(&[vec![push::MSG_WAITING]]);
        }
    }

    fn serve(self: Arc<Self>, listener: TcpListener) {
        for stream in listener.incoming() {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            let Ok(stream) = stream else { continue };
            let _ = stream.set_nodelay(true);
            let Ok(reader) = stream.try_clone() else { continue };
            let id = self.clients.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some((_, old)) = lock(&self.client).replace((id, stream)) {
                let _ = old.shutdown(Shutdown::Both);
            }
            let radio = Arc::clone(&self);
            thread::spawn(move || radio.serve_client(id, reader));
        }
    }

    fn serve_client(self: Arc<Self>, id: u64, mut reader: TcpStream) {
        let mut decoder = FrameDecoder::new(Direction::ToRadio);
        let mut buf = [0u8; 512];
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            for frame in decoder.push(buf.get(..n).unwrap_or_default()) {
                if self.silent.load(Ordering::Relaxed) {
                    continue;
                }
                let (replies, actions) = self.state().handle(&frame);
                self.send(&replies);
                for action in actions {
                    self.act(action);
                }
            }
        }
        let mut client = lock(&self.client);
        if client.as_ref().is_some_and(|(current, _)| *current == id) {
            *client = None;
        }
    }

    /// Carries a command's effect to the other radios.
    fn act(self: &Arc<Self>, action: Action) {
        match action {
            Action::Direct {
                to,
                sent_at,
                attempt,
                text,
                flood,
                ack,
            } => self.deliver_direct(to, sent_at, attempt, &text, flood, ack),
            Action::Channel { secret, sent_at, text } => {
                for other in self.others() {
                    let frame = other.state().channel_frame(&secret, sent_at, &text);
                    if let Some(frame) = frame {
                        other.receive(frame);
                    }
                }
            }
            Action::Data {
                secret,
                data_type,
                payload,
            } => {
                for other in self.others() {
                    let frame = other.state().data_frame(&secret, data_type, &payload);
                    if let Some(frame) = frame {
                        other.receive(frame);
                    }
                }
            }
            Action::Advert => {
                for other in self.others() {
                    let heard = self.state().as_contact(0);
                    let push = other.state().hear(heard);
                    other.send(&[push]);
                }
            }
        }
    }

    /// A direct message to `to`: queued there if that radio knows us (else it cannot decrypt it and drops it), then
    /// acknowledged back unless the acknowledgement is to be lost. The first acknowledgement of a flooded message
    /// also gives us a route, as a returned path does.
    fn deliver_direct(self: &Arc<Self>, to: PublicKey, sent_at: u32, attempt: u8, text: &str, flood: bool, ack: u32) {
        let Some(target) = self.find(&to) else { return };
        let from = self.state().key;
        let (accepted, echo) = {
            let mut state = target.state();
            let now = state.now();
            match state.contact_by_key(&from) {
                Some(contact) => {
                    contact.last_modified = now;
                    let frame = state.direct_frame(&from, sent_at, text, flood);
                    (state.enqueue(frame), state.config.echo)
                }
                None => (false, false),
            }
        };
        if !accepted {
            return;
        }
        target.send(&[vec![push::MSG_WAITING]]);
        let (lost, delay) = {
            let mut state = self.state();
            let lost = state.lose_acks > 0;
            state.lose_acks = state.lose_acks.saturating_sub(1);
            (lost, state.config.ack_delay)
        };
        if !lost {
            let sender = Arc::clone(self);
            let started = Instant::now();
            after(delay, move || sender.confirm(ack, started.elapsed(), &to, flood));
        }
        if echo && !text.starts_with("echo: ") {
            let reply = format!("echo: {text}");
            let (now, reply_ack) = {
                let state = target.state();
                (state.now(), ack_code(state.now(), attempt, &reply, &state.key))
            };
            target.deliver_direct(from, now, 0, &reply, false, reply_ack);
        }
    }

    /// The acknowledgement arrived: push it, and learn the route if the message flooded.
    fn confirm(&self, ack: u32, round_trip: Duration, to: &PublicKey, flood: bool) {
        let path_learned = {
            let mut state = self.state();
            match state.contact_by_key(to) {
                Some(contact) if flood && contact.out_path_len == PATH_LEN_NONE => {
                    contact.out_path_len = 0;
                    true
                }
                _ => false,
            }
        };
        let mut frames = vec![confirmed_push(ack, round_trip)];
        if path_learned {
            frames.push(key_push(push::PATH_UPDATED, to));
        }
        self.send(&frames);
    }
}

/// A set of fake radios that hear one another.
pub struct FakeMesh {
    shared: Arc<MeshShared>,
}

impl Default for FakeMesh {
    fn default() -> Self {
        FakeMesh::new()
    }
}

impl FakeMesh {
    pub fn new() -> Self {
        FakeMesh {
            shared: Arc::new(MeshShared {
                radios: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Starts a radio on the mesh, listening on 127.0.0.1.
    pub fn add(&self, config: FakeRadioConfig) -> io::Result<FakeRadio> {
        let listener = TcpListener::bind(("127.0.0.1", config.port))?;
        let addr = listener.local_addr()?;
        let radio = Arc::new(Radio {
            state: Mutex::new(State::new(config)),
            client: Mutex::new(None),
            clients: AtomicU64::new(0),
            mesh: Arc::downgrade(&self.shared),
            addr,
            stop: AtomicBool::new(false),
            silent: AtomicBool::new(false),
        });
        lock(&self.shared.radios).push(Arc::clone(&radio));
        let serving = Arc::clone(&radio);
        thread::Builder::new()
            .name(format!("fake radio {addr}"))
            .spawn(move || serving.serve(listener))?;
        Ok(FakeRadio {
            radio,
            _mesh: Arc::clone(&self.shared),
        })
    }

    /// Makes each radio a contact of the other, as after hearing each other's adverts.
    pub fn introduce(&self, a: &FakeRadio, b: &FakeRadio) {
        a.add_contact(b.contact());
        b.add_contact(a.contact());
    }

    /// Makes every radio a contact of every other.
    pub fn introduce_all(&self) {
        let radios: Vec<FakeRadio> = lock(&self.shared.radios)
            .iter()
            .map(|radio| FakeRadio {
                radio: Arc::clone(radio),
                _mesh: Arc::clone(&self.shared),
            })
            .collect();
        for (i, a) in radios.iter().enumerate() {
            for b in radios.iter().skip(i + 1) {
                self.introduce(a, b);
            }
        }
    }
}

/// A handle on one fake radio, for tests to script it. The mesh stays up while a handle or the [`FakeMesh`] lives.
#[derive(Clone)]
pub struct FakeRadio {
    radio: Arc<Radio>,
    _mesh: Arc<MeshShared>,
}

impl FakeRadio {
    /// A radio on a mesh of its own.
    pub fn standalone(config: FakeRadioConfig) -> io::Result<FakeRadio> {
        FakeMesh::new().add(config)
    }

    /// The address an app connects to.
    pub fn addr(&self) -> SocketAddr {
        self.radio.addr
    }

    pub fn port(&self) -> u16 {
        self.radio.addr.port()
    }

    pub fn public_key(&self) -> PublicKey {
        self.radio.state().key
    }

    pub fn name(&self) -> String {
        self.radio.state().config.name.clone()
    }

    /// This radio as another stores it after hearing its advert.
    pub fn contact(&self) -> Contact {
        self.radio.state().as_contact(0)
    }

    /// Adds or replaces a contact, as if its advert had been heard.
    pub fn add_contact(&self, mut contact: Contact) {
        let mut state = self.radio.state();
        if contact.last_modified == 0 {
            contact.last_modified = state.now();
        }
        state.contacts.retain(|c| c.key != contact.key);
        state.contacts.push(contact);
    }

    pub fn contacts(&self) -> Vec<Contact> {
        self.radio.state().contacts.clone()
    }

    /// Queues a direct message as if heard from `from`, and tells the app.
    pub fn queue_direct_from(&self, from: &PublicKey, sent_at: u32, text: &str) {
        let frame = self.radio.state().direct_frame(from, sent_at, text, true);
        self.radio.receive(frame);
    }

    /// Queues a direct message as if heard from `from` without telling the app, as when its "messages waiting" push is
    /// lost: only an app that asks for the waiting messages gets it (the apps' polling, plans/archive/Chat-Mesh.md
    /// §4.7).
    pub fn queue_direct_quietly(&self, from: &PublicKey, sent_at: u32, text: &str) {
        let mut state = self.radio.state();
        let frame = state.direct_frame(from, sent_at, text, true);
        state.enqueue(frame);
    }

    /// Queues a channel message on the slot with `secret`, as if heard; false when this radio has no such slot.
    pub fn queue_channel_message(&self, secret: &[u8; 16], sent_at: u32, text: &str) -> bool {
        let frame = self.radio.state().channel_frame(secret, sent_at, text);
        match frame {
            Some(frame) => {
                self.radio.receive(frame);
                true
            }
            None => false,
        }
    }

    /// Messages waiting for the app.
    pub fn waiting(&self) -> usize {
        self.radio.state().queue.len()
    }

    pub fn set_battery_mv(&self, millivolts: u16) {
        self.radio.state().config.battery_mv = millivolts;
    }

    /// The next `count` direct sends from this radio get no acknowledgement.
    pub fn lose_next_acks(&self, count: u32) {
        self.radio.state().lose_acks = count;
    }

    pub fn set_ack_delay(&self, delay: Duration) {
        self.radio.state().config.ack_delay = delay;
    }

    pub fn set_echo(&self, echo: bool) {
        self.radio.state().config.echo = echo;
    }

    pub fn set_position(&self, lat: f64, lon: f64) {
        self.radio.state().config.position = Some((lat, lon));
    }

    /// Sets a channel slot, as the app's `SetChannel` does.
    pub fn set_channel(&self, index: u8, name: &str, secret: [u8; 16]) {
        if let Some(slot) = self.radio.state().channels.get_mut(usize::from(index)) {
            *slot = (name.to_string(), secret);
        }
    }

    /// The name of a channel slot, empty when it is not set.
    pub fn channel_name(&self, index: u8) -> String {
        self.radio
            .state()
            .channels
            .get(usize::from(index))
            .map(|(name, _)| name.clone())
            .unwrap_or_default()
    }

    /// Sends this radio's advert to the mesh, as its button or its timer would.
    pub fn advertise(&self) {
        self.radio.act(Action::Advert);
    }

    /// Sends a direct message from this radio, as its own app would; its acknowledgement goes to its app.
    pub fn send_direct(&self, to: &PublicKey, text: &str) {
        let (sent_at, ack, flood) = {
            let mut state = self.radio.state();
            let now = state.now();
            let ack = ack_code(now, 0, text, &state.key);
            let flood = state.contact_by_key(to).is_none_or(|c| c.out_path_len == PATH_LEN_NONE);
            (now, ack, flood)
        };
        self.radio.deliver_direct(*to, sent_at, 0, text, flood, ack);
    }

    /// Sends a channel message from this radio on its slot `index`.
    pub fn send_channel(&self, index: u8, text: &str) {
        let action = {
            let state = self.radio.state();
            let Some((name, secret)) = state.channels.get(usize::from(index)) else {
                return;
            };
            if name.is_empty() {
                return;
            }
            Action::Channel {
                secret: *secret,
                sent_at: state.now(),
                text: format!("{}: {text}", state.config.name),
            }
        };
        self.radio.act(action);
    }

    pub fn private_key(&self) -> [u8; 64] {
        self.radio.state().private_key
    }

    /// The radio's clock, Unix seconds.
    pub fn clock(&self) -> u32 {
        self.radio.state().now()
    }

    /// Whether an app is connected.
    pub fn has_client(&self) -> bool {
        lock(&self.radio.client).is_some()
    }

    /// Closes the app's connection, as a radio reset or a dropped Wi-Fi link would.
    pub fn drop_client(&self) {
        self.radio.drop_client();
    }

    /// Takes the radio off the mesh for good, as one that died: its app's link closes, it takes no other, and no radio
    /// reaches it (a replacement given its key is then the one a message to that key finds).
    pub fn power_off(&self) {
        if let Some(mesh) = self.radio.mesh() {
            lock(&mesh.radios).retain(|radio| !Arc::ptr_eq(radio, &self.radio));
        }
        self.radio.stop();
    }

    /// Stops answering commands (the link stays open), as a hung radio; or answers again.
    pub fn set_silent(&self, silent: bool) {
        self.radio.silent.store(silent, Ordering::Relaxed);
    }

    /// Hears an advert from `contact` (any key, so a test can make one share another's prefix), as the firmware does:
    /// a known contact is updated, a new one is added when the radio adds contacts by itself, and both are pushed by
    /// key alone; a new one it does not add is pushed whole, as a new advert, and not stored.
    pub fn hear_advert(&self, contact: Contact) {
        let push = self.radio.state().hear(contact);
        self.radio.send(&[push]);
    }

    /// Removes a contact as the radio does when it overwrites the oldest, with its push.
    pub fn delete_contact(&self, key: &PublicKey) {
        self.radio.state().contacts.retain(|c| c.key != *key);
        self.radio.send(&[key_push(push::CONTACT_DELETED, key)]);
    }
}
