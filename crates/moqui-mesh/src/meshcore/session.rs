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

//! The companion protocol's exchange, with no I/O and no clock: commands go out one at a time, each answered by the
//! reply its kind expects or by an error, within a timeout (the document's 5 seconds by default); pushes and
//! replies nobody waits for come out as events. The caller passes the time in, writes what [`Session::poll_transmit`]
//! gives and feeds what it reads, so a thread, Tokio or Android's Bluetooth callbacks can all drive it.
//!
//! The protocol has no request ids. A reply that arrives after its command timed out cannot be told from the next
//! command's (both `Ok`), so after a timeout a probe of another kind goes out first, and every reply until its answer
//! comes out as an event (the radio answers in order): a late `Sent` never answers the next send, and a late message
//! is not lost. If the probe times out too, nothing is left to tell the replies apart: its own late answer could
//! answer a following command of its kind. [`Session::timeouts_in_a_row`] then reads 2, and the connection's driver
//! ends the link there; a caller driving a session itself should do the same.

use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use super::command::Command;
use super::consts::cmd;
use super::event::{Contact, ErrorCode, Event};
use super::frame::{encode_frame, Direction, FrameDecoder, FrameTooLong};

/// The document's timeout for one command.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// The most contacts a radio is believed to have: a companion radio holds some hundreds. As many as a helper lists
/// (`helper::proto`).
pub const MAX_CONTACTS: usize = 1024;
/// How long a whole contact list may take, however steadily its contacts come: the most of them on a slow link.
pub const CONTACTS_WITHIN: Duration = Duration::from_secs(180);

/// How frames are delimited on the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// Serial and TCP: `<`/`>`, a length and the payload.
    Stream,
    /// Bluetooth: one write or notification is one frame, sent and taken as is.
    Datagram,
}

/// What answered a command.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The one frame that answered it.
    Frame(Event),
    /// `GetContacts`: every contact, and the newest change time for the next `since`.
    Contacts { contacts: Vec<Contact>, newest: u32 },
}

/// Why a command got no answer it wanted.
#[derive(Clone, Debug, PartialEq)]
pub enum ExchangeError {
    /// The radio said no.
    Radio(ErrorCode),
    /// The radio's build leaves the command out.
    Disabled,
    /// No answer within the timeout.
    Timeout,
    /// The link went down before the answer, or was not up.
    NotConnected,
    /// The command does not fit in a frame.
    TooLong(usize),
    /// The radio lists more than [`MAX_CONTACTS`].
    TooManyContacts,
}

impl fmt::Display for ExchangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExchangeError::Radio(code) => write!(f, "the radio refused the command ({code:?})"),
            ExchangeError::Disabled => f.write_str("the radio's firmware build leaves this command out"),
            ExchangeError::Timeout => f.write_str("the radio did not answer in time"),
            ExchangeError::NotConnected => f.write_str("the radio is not connected"),
            ExchangeError::TooLong(len) => write!(f, "{}", FrameTooLong(*len)),
            ExchangeError::TooManyContacts => write!(f, "the radio lists more than {MAX_CONTACTS} contacts"),
        }
    }
}

impl std::error::Error for ExchangeError {}

/// What the caller gets back from [`Session::poll_output`]. `T` is the caller's own tag for a command.
#[derive(Debug)]
pub enum Output<T> {
    Reply {
        tag: T,
        result: Result<Reply, ExchangeError>,
    },
    Event(Event),
}

/// What a command's answer looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    Ok,
    /// A channel text: the firmware answers `Ok`, the document says `Sent`; either will do.
    OkOrSent,
    Sent,
    SelfInfo,
    DeviceInfo,
    Contacts,
    Contact,
    Message,
    CurrentTime,
    Battery,
    ChannelInfo,
    PrivateKey,
    Stats,
    TuningParams,
    ExportContact,
    CliReply,
    /// A raw command: the first reply that is not a push.
    Any,
}

impl Expect {
    fn of(command: &Command) -> Expect {
        match command {
            Command::AppStart { .. } => Expect::SelfInfo,
            Command::DeviceQuery { .. } => Expect::DeviceInfo,
            Command::GetContacts { .. } => Expect::Contacts,
            Command::GetContactByKey(_) => Expect::Contact,
            Command::SendText { .. } => Expect::Sent,
            Command::SendChannelText { .. } => Expect::OkOrSent,
            Command::SyncNextMessage => Expect::Message,
            Command::GetDeviceTime => Expect::CurrentTime,
            Command::GetBattery => Expect::Battery,
            Command::GetChannel(_) => Expect::ChannelInfo,
            Command::ExportPrivateKey => Expect::PrivateKey,
            Command::GetStats(_) => Expect::Stats,
            Command::GetTuningParams => Expect::TuningParams,
            Command::SendChannelData { .. }
            | Command::SetDeviceTime(_)
            | Command::SetChannel { .. }
            | Command::SetAdvertName(_)
            | Command::SetAdvertPosition { .. }
            | Command::SendSelfAdvert { .. }
            | Command::ResetPath(_)
            | Command::RemoveContact(_)
            | Command::AddUpdateContact(_)
            | Command::ImportPrivateKey(_) => Expect::Ok,
            Command::Raw(raw) => match raw.code {
                cmd::EXPORT_CONTACT => Expect::ExportContact,
                cmd::RUN_CLI_COMMAND => Expect::CliReply,
                _ => Expect::Any,
            },
        }
    }

    /// Whether `event` is this command's whole answer.
    fn answered_by(self, event: &Event) -> bool {
        match (self, event) {
            (Expect::Ok | Expect::OkOrSent, Event::Ok(_)) => true,
            (Expect::OkOrSent | Expect::Sent, Event::Sent { .. }) => true,
            (Expect::SelfInfo, Event::SelfInfo(_)) => true,
            (Expect::DeviceInfo, Event::DeviceInfo(_)) => true,
            (Expect::Contact, Event::Contact(_)) => true,
            (
                Expect::Message,
                Event::ContactMessage(_) | Event::ChannelMessage(_) | Event::ChannelData(_) | Event::NoMoreMessages,
            ) => true,
            (Expect::CurrentTime, Event::CurrentTime(_)) => true,
            (Expect::Battery, Event::Battery { .. }) => true,
            (Expect::ChannelInfo, Event::ChannelInfo { .. }) => true,
            (Expect::PrivateKey, Event::PrivateKey(_)) => true,
            (Expect::Stats, Event::Stats(_)) => true,
            (Expect::TuningParams, Event::TuningParams { .. }) => true,
            (Expect::ExportContact, Event::ExportContact(_)) => true,
            (Expect::CliReply, Event::CliReply(_)) => true,
            (Expect::Any, event) => !event.is_push(),
            _ => false,
        }
    }
}

/// A contact list as it comes.
struct Gathered {
    contacts: Vec<Contact>,
    /// When it must have come whole.
    until: Instant,
    /// More than [`MAX_CONTACTS`] came: the rest is read and not kept.
    over: bool,
}

struct InFlight<T> {
    /// `None` for the probe sent after a timeout.
    tag: Option<T>,
    code: u8,
    expect: Expect,
    deadline: Instant,
    /// `GetContacts` collects here between its start and end frames.
    contacts: Option<Gathered>,
}

/// One link's exchange. Create a new one, or call [`Session::disconnect`], when the link is opened again.
pub struct Session<T> {
    framing: Framing,
    decoder: FrameDecoder,
    timeout: Duration,
    queue: VecDeque<(Command, Option<T>)>,
    in_flight: Option<InFlight<T>>,
    transmit: VecDeque<Vec<u8>>,
    output: VecDeque<Output<T>>,
    timeouts_in_a_row: u32,
}

impl<T> Session<T> {
    pub fn new(framing: Framing) -> Self {
        Self::with_timeout(framing, DEFAULT_TIMEOUT)
    }

    pub fn with_timeout(framing: Framing, timeout: Duration) -> Self {
        Session {
            framing,
            decoder: FrameDecoder::new(Direction::FromRadio),
            timeout,
            queue: VecDeque::new(),
            in_flight: None,
            transmit: VecDeque::new(),
            output: VecDeque::new(),
            timeouts_in_a_row: 0,
        }
    }

    /// Queues a command; it is sent when the one before it is answered.
    pub fn submit(&mut self, command: Command, tag: T, now: Instant) {
        self.queue.push_back((command, Some(tag)));
        self.start_next(now);
    }

    /// Bytes to write to the link: framed for [`Framing::Stream`], one frame each for [`Framing::Datagram`].
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        self.transmit.pop_front()
    }

    /// Replies and events, in the order they happened.
    pub fn poll_output(&mut self) -> Option<Output<T>> {
        self.output.pop_front()
    }

    /// When [`Session::handle_timeout`] next has work: the command in flight's deadline.
    pub fn poll_timeout(&self) -> Option<Instant> {
        self.in_flight.as_ref().map(|f| f.deadline)
    }

    /// Whether a command is in flight or queued.
    pub fn is_busy(&self) -> bool {
        self.in_flight.is_some() || !self.queue.is_empty()
    }

    /// Timeouts since a command was last answered, the probe's included: a radio that has stopped answering.
    pub fn timeouts_in_a_row(&self) -> u32 {
        self.timeouts_in_a_row
    }

    /// Bytes read from a stream link (serial, TCP), in any pieces.
    pub fn handle_bytes(&mut self, bytes: &[u8], now: Instant) {
        for frame in self.decoder.push(bytes) {
            self.handle_frame(&frame, now);
        }
    }

    /// One whole frame (a Bluetooth notification, or a frame the stream decoder produced).
    pub fn handle_frame(&mut self, frame: &[u8], now: Instant) {
        let event = Event::decode(frame);
        if event.is_push() {
            self.output.push_back(Output::Event(event));
            return;
        }
        let timeout = self.timeout;
        let Some(flight) = self.in_flight.as_mut() else {
            self.output.push_back(Output::Event(event));
            return;
        };
        if flight.expect == Expect::Contacts {
            match event {
                Event::ContactsStart { .. } => {
                    let until = now + CONTACTS_WITHIN;
                    flight.contacts = Some(Gathered {
                        contacts: Vec::new(),
                        until,
                        over: false,
                    });
                    flight.deadline = (now + timeout).min(until);
                    return;
                }
                // A contact frame keeps a long list alive, within CONTACTS_WITHIN: the timeout runs from the last one.
                // A contact or end frame before the start frame is a late answer to another command and is passed on.
                Event::Contact(contact) if flight.contacts.is_some() => {
                    if let Some(list) = flight.contacts.as_mut() {
                        list.over = list.over || list.contacts.len() >= MAX_CONTACTS;
                        if !list.over {
                            list.contacts.push(contact);
                        }
                        flight.deadline = (now + timeout).min(list.until);
                    }
                    return;
                }
                Event::EndOfContacts { newest } if flight.contacts.is_some() => {
                    let answer = match flight.contacts.take() {
                        Some(list) if list.over => Err(ExchangeError::TooManyContacts),
                        list => Ok(Reply::Contacts {
                            contacts: list.map(|list| list.contacts).unwrap_or_default(),
                            newest,
                        }),
                    };
                    self.finish(answer, now);
                    return;
                }
                other => return self.answer_or_pass(other, now),
            }
        }
        self.answer_or_pass(event, now)
    }

    fn answer_or_pass(&mut self, event: Event, now: Instant) {
        let Some(flight) = self.in_flight.as_ref() else {
            self.output.push_back(Output::Event(event));
            return;
        };
        let probe = flight.tag.is_none();
        match event {
            // While the probe is out, an error is the late answer of the command that timed out.
            Event::Err(code) if !probe => self.finish(Err(ExchangeError::Radio(code)), now),
            Event::Disabled if !probe => self.finish(Err(ExchangeError::Disabled), now),
            event if flight.expect.answered_by(&event) => self.finish(Ok(Reply::Frame(event)), now),
            event => self.output.push_back(Output::Event(event)),
        }
    }

    /// Fails the command in flight if its deadline has passed, and sends the next. After a command times out its
    /// answer may still come, and would answer the next command, so a probe goes first (a time or battery query,
    /// whichever the late command was not) and every reply before the probe's answer comes out as an event.
    pub fn handle_timeout(&mut self, now: Instant) {
        let Some(flight) = self.in_flight.as_ref() else { return };
        if now < flight.deadline {
            return;
        }
        self.timeouts_in_a_row += 1;
        if flight.tag.is_some() {
            let probe = if flight.code == cmd::GET_DEVICE_TIME {
                Command::GetBattery
            } else {
                Command::GetDeviceTime
            };
            self.queue.push_front((probe, None));
        }
        self.finish(Err(ExchangeError::Timeout), now);
    }

    /// The link went down: every command in flight or queued fails with [`ExchangeError::NotConnected`], and a
    /// partial frame is dropped.
    pub fn disconnect(&mut self) {
        let in_flight = self.in_flight.take().and_then(|f| f.tag);
        let queued: Vec<T> = self.queue.drain(..).filter_map(|(_, tag)| tag).collect();
        for tag in in_flight.into_iter().chain(queued) {
            self.output.push_back(Output::Reply {
                tag,
                result: Err(ExchangeError::NotConnected),
            });
        }
        // frames never written: zeroed, as a written one is (a key's import)
        for mut bytes in self.transmit.drain(..) {
            zeroize::Zeroize::zeroize(&mut bytes);
        }
        self.decoder.reset();
        self.timeouts_in_a_row = 0;
    }

    fn finish(&mut self, result: Result<Reply, ExchangeError>, now: Instant) {
        if result.as_ref().is_ok() {
            self.timeouts_in_a_row = 0;
        }
        if let Some(InFlight { tag: Some(tag), .. }) = self.in_flight.take() {
            self.output.push_back(Output::Reply { tag, result });
        }
        self.start_next(now);
    }

    fn start_next(&mut self, now: Instant) {
        while self.in_flight.is_none() {
            let Some((command, tag)) = self.queue.pop_front() else {
                return;
            };
            // zeroed when dropped: a key's import carries the private key (the framed copy the caller writes is zeroed
            // by it, Connection::pump)
            let payload = zeroize::Zeroizing::new(command.encode());
            let bytes = match self.framing {
                Framing::Stream => encode_frame(Direction::ToRadio, &payload),
                Framing::Datagram => {
                    if payload.len() > super::consts::MAX_FRAME_SIZE {
                        Err(FrameTooLong(payload.len()))
                    } else {
                        Ok(payload.to_vec())
                    }
                }
            };
            match (bytes, tag) {
                (Ok(bytes), tag) => {
                    self.transmit.push_back(bytes);
                    self.in_flight = Some(InFlight {
                        tag,
                        code: command.code(),
                        expect: Expect::of(&command),
                        deadline: now + self.timeout,
                        contacts: None,
                    });
                }
                (Err(FrameTooLong(len)), Some(tag)) => self.output.push_back(Output::Reply {
                    tag,
                    result: Err(ExchangeError::TooLong(len)),
                }),
                (Err(_), None) => {}
            }
        }
    }
}
