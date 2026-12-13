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

//! A fake mesh helper of mr-moqui's own (plans/archive/Chat-Mesh.md §4.9, CM11b): the helper's side of
//! [`crate::helper::proto`] over in-memory pipes, started in place of the helper's process ([`Spawn`]), so the
//! driver over a helper is tested with no helper installed and no radio. It answers each command as
//! docs/interfaces/Mesh-Helper.md says a helper does, from what the test set ([`FakeHelperConfig`]); the test sends
//! the radio's events itself ([`FakeHelper::emit`]), ends the process ([`FakeHelper::end`]) and reads the commands
//! that came ([`FakeHelper::commands`]). Nothing here is the real helper's: it is written from the protocol alone.

use std::io::{self, BufReader, PipeWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::helper::network::{HelperChild, HelperProcess, Spawn};
use crate::helper::proto::{
    self, contacts_lines, read_line, write_line, Accepted, Channels, Command, ErrorCode, FromHelper, HelperHello,
    IdentityReply, Limits, Outcome, ReadLine, Request, Status, MAX_TEXT, PROTOCOL_VERSION,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What becomes of a direct send that wants an acknowledgement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FakeDelivery {
    Delivered,
    Relayed,
    Failed(String),
    /// None yet: the test says it ([`FakeHelper::deliver`]).
    Held,
}

/// How the fake helper answers.
#[derive(Clone, Debug)]
pub struct FakeHelperConfig {
    /// The network it says it drives.
    pub network: String,
    /// The protocol version it says it agreed on.
    pub protocol: u32,
    /// Answers the hello with an `error` of code `version` and ends, as a helper whose versions do not meet ours.
    pub version_error: bool,
    /// The radio's identity; with `link_up` it comes in the hello.
    pub identity: proto::Identity,
    pub link_up: bool,
    pub contacts: Vec<proto::Contact>,
    pub channels: Vec<proto::Channel>,
    pub region: Option<String>,
    pub preset: Option<String>,
    pub firmware: Option<String>,
    pub metrics: Option<proto::Metrics>,
    pub limits: Limits,
    pub delivery: FakeDelivery,
    /// Answers each send `busy`, as a radio with its queue full.
    pub busy: bool,
    /// Reads each command after the hello and answers none, as a helper that hangs.
    pub mute: bool,
    /// Stops reading its input after the hello until it is killed, as a helper stuck with its input pipe full.
    pub deaf: bool,
}

impl FakeHelperConfig {
    /// A radio running Meshtastic at `!0a0b0c0d` named `name`, on the US preset LONG_FAST, its link up, with the
    /// primary channel and the helper's limits.
    pub fn meshtastic(name: &str, public_key: &str) -> FakeHelperConfig {
        FakeHelperConfig {
            network: "meshtastic".to_string(),
            protocol: PROTOCOL_VERSION,
            version_error: false,
            identity: proto::Identity {
                address: "!0a0b0c0d".to_string(),
                name: name.to_string(),
                short_name: None,
                public_key: Some(public_key.to_string()),
            },
            link_up: true,
            contacts: Vec::new(),
            channels: vec![proto::Channel {
                index: 0,
                name: "LongFast".to_string(),
                role: Some("primary".to_string()),
            }],
            region: Some("US".to_string()),
            preset: Some("LONG_FAST".to_string()),
            firmware: Some("2.8.3".to_string()),
            metrics: None,
            limits: Limits {
                direct_text_max: Some(200),
                channel_text_max: Some(200),
                in_flight: Some(8),
            },
            delivery: FakeDelivery::Delivered,
            busy: false,
            mute: false,
            deaf: false,
        }
    }
}

#[derive(Default)]
struct Shared {
    config: Option<FakeHelperConfig>,
    /// The running process's output; `None` once it ended.
    out: Option<Arc<Mutex<Option<PipeWriter>>>>,
    commands: Vec<Command>,
    spawns: u32,
    next_packet: u32,
}

/// A fake helper: each [`Spawn::spawn`] starts a fake process of it. Clones share it.
#[derive(Clone)]
pub struct FakeHelper {
    shared: Arc<Mutex<Shared>>,
}

impl FakeHelper {
    pub fn new(config: FakeHelperConfig) -> FakeHelper {
        FakeHelper {
            shared: Arc::new(Mutex::new(Shared {
                config: Some(config),
                next_packet: 1000,
                ..Shared::default()
            })),
        }
    }

    /// Changes how it answers from now on.
    pub fn configure(&self, change: impl FnOnce(&mut FakeHelperConfig)) {
        if let Some(config) = lock(&self.shared).config.as_mut() {
            change(config);
        }
    }

    /// The commands the running and the ended processes took, the hellos included, in order.
    pub fn commands(&self) -> Vec<Command> {
        lock(&self.shared).commands.clone()
    }

    /// How many times it was started.
    pub fn spawns(&self) -> u32 {
        lock(&self.shared).spawns
    }

    /// Writes `line` as the running process (an event of the radio); false when none runs.
    pub fn emit(&self, line: &FromHelper) -> bool {
        let out = lock(&self.shared).out.clone();
        out.is_some_and(|out| write_out(&out, line))
    }

    /// The delivery of the send of command id `id`.
    pub fn deliver(&self, id: u64, outcome: Outcome, reason: Option<&str>) -> bool {
        self.emit(&FromHelper::Delivery(proto::Delivery {
            id,
            outcome,
            reason: reason.map(str::to_string),
        }))
    }

    /// Ends the running process, as a helper that exits (its output closes).
    pub fn end(&self) {
        let out = lock(&self.shared).out.take();
        if let Some(out) = out {
            lock(&out).take();
        }
    }
}

fn write_out(out: &Mutex<Option<PipeWriter>>, line: &FromHelper) -> bool {
    let Ok(text) = line.encode() else { return false };
    lock(out)
        .as_mut()
        .is_some_and(|writer| write_line(writer, &text).is_ok())
}

struct FakeChild(Option<JoinHandle<()>>, Arc<AtomicBool>);

impl HelperChild for FakeChild {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        self.0.as_ref().is_none_or(JoinHandle::is_finished).then_some(Some(0))
    }

    /// Its input closed ends it; a deaf one, that reads no input, ends on its kill mark.
    fn kill(&mut self) {
        self.1.store(true, Ordering::SeqCst);
    }
}

impl Spawn for FakeHelper {
    fn spawn(&self, _args: &[String]) -> io::Result<HelperProcess> {
        let (stdin_read, stdin_write) = io::pipe()?;
        let (out_read, out_write) = io::pipe()?;
        let (err_read, mut err_write) = io::pipe()?;
        let out = Arc::new(Mutex::new(Some(out_write)));
        {
            let mut shared = lock(&self.shared);
            shared.spawns += 1;
            shared.out = Some(Arc::clone(&out));
        }
        let fake = self.clone();
        let killed = Arc::new(AtomicBool::new(false));
        let kill_mark = Arc::clone(&killed);
        let handle = std::thread::Builder::new()
            .name("moqui-mesh-fake-helper".to_string())
            .spawn(move || {
                let _ = writeln!(err_write, "fake helper started");
                let mut input = BufReader::new(stdin_read);
                let mut hello = false;
                while let Ok(ReadLine::Line(line)) = read_line(&mut input) {
                    let Ok(request) = Request::decode(&line) else { continue };
                    lock(&fake.shared).commands.push(request.command.clone());
                    let (mute, deaf) = lock(&fake.shared)
                        .config
                        .as_ref()
                        .map_or((false, false), |config| (config.mute, config.deaf));
                    if hello && mute {
                        continue;
                    }
                    if !fake.answer(&out, request, &mut hello) {
                        break;
                    }
                    if hello && deaf {
                        // its input is never read again: whoever writes to it fills the pipe
                        while !killed.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        break;
                    }
                }
                let _ = writeln!(err_write, "fake helper ended");
                lock(&out).take();
            })?;
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: Some(Box::new(err_read)),
            child: Box::new(FakeChild(Some(handle), kill_mark)),
        })
    }

    fn program(&self) -> String {
        "fake-helper".to_string()
    }
}

impl FakeHelper {
    /// Answers one command; false to end.
    fn answer(&self, out: &Mutex<Option<PipeWriter>>, request: Request, hello: &mut bool) -> bool {
        let Some(config) = lock(&self.shared).config.clone() else {
            return false;
        };
        let id = request.id;
        let error = |code: ErrorCode, message: &str| FromHelper::error(Some(id), code, message);
        if !*hello && !matches!(request.command, Command::Hello(_)) {
            return write_out(out, &error(ErrorCode::BadRequest, "hello first"));
        }
        let accepted = |packet: Option<u32>| FromHelper::Accepted(Accepted { id, packet_id: packet });
        match request.command {
            Command::Hello(_) => {
                if config.version_error {
                    write_out(out, &error(ErrorCode::Version, "no version both speak"));
                    return false;
                }
                *hello = true;
                write_out(
                    out,
                    &FromHelper::Hello(HelperHello {
                        id,
                        protocol: config.protocol,
                        helper: "fake-helper".to_string(),
                        helper_version: "0.0.1".to_string(),
                        network: config.network.clone(),
                        identity: config.link_up.then(|| config.identity.clone()),
                        limits: Some(config.limits.clone()),
                    }),
                )
            }
            Command::GetIdentity => write_out(
                out,
                &FromHelper::Identity(IdentityReply {
                    id,
                    identity: config.identity.clone(),
                }),
            ),
            Command::GetStatus => write_out(
                out,
                &FromHelper::Status(Status {
                    id,
                    connected: config.link_up,
                    metrics: config.metrics.clone(),
                    firmware: config.firmware.clone(),
                    region: config.region.clone(),
                    preset: config.preset.clone(),
                }),
            ),
            Command::ListContacts => contacts_lines(id, config.contacts.clone())
                .iter()
                .all(|line| write_out(out, line)),
            Command::ListChannels => write_out(
                out,
                &FromHelper::Channels(Channels {
                    id,
                    channels: config.channels.clone(),
                }),
            ),
            Command::SendDirect(send) => {
                let max = config.limits.direct_text_max.unwrap_or(200) as usize;
                if !config.link_up {
                    return write_out(out, &error(ErrorCode::NotConnected, "the radio is not connected"));
                }
                if send.text.len() > max.min(MAX_TEXT) {
                    return write_out(out, &error(ErrorCode::TooLong, "over the limit"));
                }
                if !config.contacts.iter().any(|contact| contact.address == send.to) {
                    return write_out(out, &error(ErrorCode::UnknownNode, "no such node"));
                }
                if config.busy {
                    return write_out(out, &error(ErrorCode::Busy, "the radio's queue is full"));
                }
                let packet = {
                    let mut shared = lock(&self.shared);
                    shared.next_packet += 1;
                    shared.next_packet
                };
                if !write_out(out, &accepted(Some(packet))) {
                    return false;
                }
                if !send.want_ack {
                    return true;
                }
                let delivery = |outcome: Outcome, reason: Option<&str>| {
                    FromHelper::Delivery(proto::Delivery {
                        id,
                        outcome,
                        reason: reason.map(str::to_string),
                    })
                };
                match &config.delivery {
                    FakeDelivery::Delivered => write_out(out, &delivery(Outcome::Delivered, None)),
                    FakeDelivery::Relayed => write_out(out, &delivery(Outcome::Relayed, None)),
                    FakeDelivery::Failed(reason) => write_out(out, &delivery(Outcome::Failed, Some(reason))),
                    FakeDelivery::Held => true,
                }
            }
            Command::SendChannel(send) => {
                let known = match &send.channel {
                    proto::ChannelRef::Index(index) => config.channels.iter().any(|channel| channel.index == *index),
                    proto::ChannelRef::Name(name) => config.channels.iter().any(|channel| &channel.name == name),
                };
                if !known {
                    return write_out(out, &error(ErrorCode::UnknownChannel, "no such channel"));
                }
                let max = config.limits.channel_text_max.unwrap_or(200) as usize;
                if send.text.len() > max {
                    return write_out(out, &error(ErrorCode::TooLong, "over the limit"));
                }
                write_out(out, &accepted(None))
            }
            Command::SetName(_) | Command::SetPosition(_) => write_out(out, &accepted(None)),
            Command::Shutdown => {
                write_out(out, &accepted(None));
                false
            }
            Command::Unknown { .. } => write_out(out, &error(ErrorCode::Unsupported, "not offered")),
        }
    }
}
