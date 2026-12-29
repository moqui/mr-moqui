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

//! A companion radio on a link of its own threads (plans/archive/Chat-Mesh.md §4.1, §4.12): a driver thread owns the
//! [`Session`] and the link, a reader thread per link feeds it bytes (or, on Bluetooth, whole frames), and callers
//! on any thread send commands and read events, so a server thread, moqui-client's threads and the apps use it
//! alike. A lost link is opened again with backoff; at each connect the driver asks the device query and app start, sets the radio's clock if
//! asked, and drains waiting messages if asked. A radio that stops answering (its keepalive, or a command and the
//! probe after it) counts as lost. The driver also keeps the contact cache that resolves message prefixes current
//! with the radio's new-contact and deleted-contact pushes.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::command::Command;
use super::consts::resp;
use super::event::{Contact, DeviceInfo, Event, PublicKey, SelfInfo};
use super::session::{ExchangeError, Framing, Output, Reply, Session, DEFAULT_TIMEOUT, MAX_CONTACTS};
use crate::link::{Connector, Link};

/// A link must stay up this long before a loss starts the backoff over; a port that accepts and then fails (not a
/// radio, or a Wi-Fi radio another app took) is retried ever more slowly.
const STABLE_LINK: Duration = Duration::from_secs(30);

/// How a [`Connection`] behaves.
#[derive(Clone, Debug)]
pub struct ConnectOptions {
    /// Sent in the app start (the radio logs it).
    pub app_name: String,
    /// How long one command may wait for its answer.
    pub command_timeout: Duration,
    /// The first wait after a failed connect; it doubles up to `backoff_max`.
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// Fetch waiting messages at connect and on each "messages waiting" push; they come out as events. Off, the
    /// caller fetches them (`SyncNextMessage`) when it chooses (plan §4.7, polling).
    pub auto_sync: bool,
    /// Set the radio's clock from this machine's at connect (plan §4.2, the clock). The radio refuses to go back.
    pub set_clock: bool,
    /// Ask the radio's battery when nothing has passed for this long; no answer means the link is lost.
    pub keepalive: Option<Duration>,
    /// Events kept for a caller that does not read them; past it the oldest are dropped and counted
    /// ([`Status::dropped_events`]).
    pub event_capacity: usize,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        ConnectOptions {
            app_name: "moqui".to_string(),
            command_timeout: DEFAULT_TIMEOUT,
            backoff_min: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            auto_sync: true,
            set_clock: true,
            keepalive: Some(Duration::from_secs(60)),
            event_capacity: 1024,
        }
    }
}

/// What a [`Connection`] reports.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// The link is up and the radio answered its app start. The device info's Bluetooth PIN is left out.
    Connected {
        self_info: Box<SelfInfo>,
        device_info: Option<Box<DeviceInfo>>,
    },
    /// A link that was up went down; it is being opened again.
    Disconnected { reason: String },
    /// A push, a fetched message, or a reply nobody waited for.
    Event(Event),
}

/// The link's state as last seen, for health (plan §4.12).
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub link: String,
    pub connected: bool,
    pub self_info: Option<SelfInfo>,
    /// Without its Bluetooth PIN.
    pub device_info: Option<DeviceInfo>,
    pub last_frame: Option<Instant>,
    pub battery_mv: Option<u16>,
    pub last_error: Option<String>,
    /// Links opened since start.
    pub connects: u32,
    /// Events dropped because the caller did not read them.
    pub dropped_events: u64,
}

/// Reads of a link that wait for the driver; past this many the reader waits, and with it the radio.
const READ_AHEAD: usize = 64;

/// Deletions remembered for reads in progress; a read that outlives more is not merged.
const TOMBSTONES: usize = 256;
/// Contacts heard again and not yet re-read; past this many the next check reads them all.
const PENDING_MAX: usize = 64;

/// The radio's contacts as last read; [`super::MeshCore`] reads and fills it, the driver applies the radio's pushes.
///
/// The firmware sends the whole contact (`PUSH_CODE_NEW_ADVERT`) only for a node it did not store, and only the key
/// (`PUSH_CODE_ADVERT`) for one it stored, new by auto-add or known (`BaseChatMesh.cpp` 156-200). So a new-advert
/// push never enters the cache, an advert push marks its key to be read again, and a deletion push removes it.
#[derive(Clone, Debug, Default)]
pub(crate) struct ContactCache {
    pub contacts: HashMap<PublicKey, Contact>,
    /// Read in full since the link last came up.
    pub complete: bool,
    /// The newest last-modified time seen, for the next `GetContacts { since }`.
    pub newest: u32,
    /// The link the cache describes; a read from another link is not merged.
    link: u64,
    /// Deletions pushed so far, and the latest of them, numbered.
    deletions: u64,
    deleted: VecDeque<(u64, PublicKey)>,
    /// Keys heard in an advert since they were last read.
    pub pending: Vec<PublicKey>,
}

/// Where the cache stood when a read began.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReadMark {
    link: u64,
    deletions: u64,
}

impl ContactCache {
    /// A new link: a new radio, perhaps, or one whose contacts changed while no app listened.
    pub(crate) fn reset(&mut self, link: u64) {
        *self = ContactCache {
            link,
            deletions: self.deletions,
            ..ContactCache::default()
        };
    }

    pub fn mark(&self) -> ReadMark {
        ReadMark {
            link: self.link,
            deletions: self.deletions,
        }
    }

    pub(crate) fn delete(&mut self, key: PublicKey) {
        self.contacts.remove(&key);
        self.pending.retain(|k| *k != key);
        self.deletions += 1;
        self.deleted.push_back((self.deletions, key));
        if self.deleted.len() > TOMBSTONES {
            self.deleted.pop_front();
        }
    }

    pub(crate) fn heard(&mut self, key: PublicKey) {
        if self.pending.contains(&key) {
            return;
        }
        if self.pending.len() >= PENDING_MAX {
            self.pending.clear();
            self.complete = false;
        } else {
            self.pending.push(key);
        }
    }

    /// Adds what a read begun at `mark` gave. Nothing is merged when the link changed since, or when more deletions
    /// came than are remembered (then the next check reads all the contacts). A contact deleted while the read ran
    /// is not brought back, and the next check reads all the contacts, in case it was added again. Past
    /// [`MAX_CONTACTS`], as contacts come and go over a long time, the cache starts over with a read of them all.
    pub fn merge(&mut self, mark: ReadMark, contacts: Vec<Contact>, newest: u32) -> Merged {
        if mark.link != self.link {
            return Merged::OtherLink;
        }
        if self.deleted.front().is_some_and(|(n, _)| *n > mark.deletions + 1) {
            self.complete = false;
            return Merged::Forgotten;
        }
        let mut merged = Merged::Complete;
        for contact in contacts {
            let deleted_since = self
                .deleted
                .iter()
                .any(|(n, key)| *n > mark.deletions && *key == contact.key);
            if deleted_since {
                self.complete = false;
                merged = Merged::Partial;
                continue;
            }
            self.newest = self.newest.max(contact.last_modified);
            if self.contacts.len() >= MAX_CONTACTS && !self.contacts.contains_key(&contact.key) {
                self.contacts.clear();
                self.complete = false;
                return Merged::Forgotten;
            }
            self.contacts.insert(contact.key, contact);
        }
        self.newest = self.newest.max(newest);
        merged
    }

    /// Puts back keys taken for a read begun at `mark` that was not merged, if the link is the same: after a reconnect
    /// they are another link's.
    pub fn restore_pending(&mut self, mark: ReadMark, keys: Vec<PublicKey>) {
        if mark.link != self.link {
            return;
        }
        for key in keys {
            self.heard(key);
        }
    }
}

/// What [`ContactCache::merge`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Merged {
    /// All of the read is in the cache.
    Complete,
    /// Merged, but a contact deleted while the read ran was left out: the cache is marked incomplete.
    Partial,
    /// Not merged: the read was from another link.
    OtherLink,
    /// Not merged: more deletions came during the read than are remembered, or the cache was full; it is marked
    /// incomplete.
    Forgotten,
}

type ReplySender = Sender<Result<Reply, ExchangeError>>;

enum Input {
    Request {
        command: Command,
        reply: ReplySender,
    },
    Bytes {
        link: u64,
        bytes: Vec<u8>,
    },
    ReadEnded {
        link: u64,
        reason: String,
    },
    /// The caller read the event queue down: fetch waiting messages again.
    ResumeSync,
    Shutdown,
}

/// How the event queue treats an event.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// A message: fetched from the radio, so gone from it; never dropped, bounded by pausing the fetch.
    Message,
    /// Acknowledgements, deletions, messages-waiting, contacts-full: dropped only past the ceiling, first.
    Kept,
    /// Connected and Disconnected: dropped only past the ceiling, and last.
    Link,
    /// Adverts, paths, logs and replies nobody waited for: the first to go when the queue is full.
    Droppable,
}

fn class(event: &LinkEvent) -> Class {
    match event {
        LinkEvent::Connected { .. } | LinkEvent::Disconnected { .. } => Class::Link,
        LinkEvent::Event(Event::ContactMessage(_) | Event::ChannelMessage(_) | Event::ChannelData(_)) => Class::Message,
        LinkEvent::Event(
            Event::SendConfirmed { .. } | Event::MessagesWaiting | Event::ContactDeleted(_) | Event::ContactsFull,
        ) => Class::Kept,
        LinkEvent::Event(_) => Class::Droppable,
    }
}

/// The caller's events in order, with the counts the bounds need.
#[derive(Default)]
pub(crate) struct Queue {
    events: VecDeque<LinkEvent>,
    /// Events that are not droppable: what pauses the fetch.
    kept_count: usize,
    /// One messages-waiting and one contacts-full at a time; a repeat adds nothing.
    waiting_queued: bool,
    full_queued: bool,
    /// Auto-sync stopped because the queue is backed up; a read that brings it down resumes it.
    sync_paused: bool,
}

impl Queue {
    /// Adds an event to a queue of `capacity`; the number of events dropped for it. Over the capacity the oldest
    /// droppable event goes (or this one, if it is droppable and none queued is); over four times the capacity the
    /// oldest acknowledgement or deletion goes, then the oldest link event. Messages never go. The scans run only
    /// when the queue is full.
    pub(crate) fn push(&mut self, event: LinkEvent, capacity: usize) -> u64 {
        let capacity = capacity.max(1);
        match &event {
            LinkEvent::Event(Event::MessagesWaiting) if self.waiting_queued => return 0,
            LinkEvent::Event(Event::ContactsFull) if self.full_queued => return 0,
            _ => {}
        }
        let mut dropped = 0;
        if self.events.len() >= capacity {
            if self.drop_first(Class::Droppable) {
                dropped += 1;
            } else if class(&event) == Class::Droppable {
                return 1;
            }
        }
        match &event {
            LinkEvent::Event(Event::MessagesWaiting) => self.waiting_queued = true,
            LinkEvent::Event(Event::ContactsFull) => self.full_queued = true,
            _ => {}
        }
        if class(&event) != Class::Droppable {
            self.kept_count += 1;
        }
        self.events.push_back(event);
        if self.events.len() > capacity * 4 && (self.drop_first(Class::Kept) || self.drop_first(Class::Link)) {
            dropped += 1;
        }
        dropped
    }

    pub(crate) fn pop_front(&mut self) -> Option<LinkEvent> {
        let event = self.events.pop_front()?;
        self.forget(&event);
        Some(event)
    }

    /// Removes the oldest event of a class; true when there was one.
    fn drop_first(&mut self, wanted: Class) -> bool {
        let Some(at) = self.events.iter().position(|e| class(e) == wanted) else {
            return false;
        };
        match self.events.remove(at) {
            Some(event) => {
                self.forget(&event);
                true
            }
            None => false,
        }
    }

    fn forget(&mut self, event: &LinkEvent) {
        if class(event) != Class::Droppable {
            self.kept_count -= 1;
        }
        match event {
            LinkEvent::Event(Event::MessagesWaiting) => self.waiting_queued = false,
            LinkEvent::Event(Event::ContactsFull) => self.full_queued = false,
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.events.len()
    }

    /// Events that are not droppable.
    #[cfg(test)]
    pub(crate) fn kept_len(&self) -> usize {
        self.kept_count
    }

    /// The slots the queue holds memory for.
    #[cfg(test)]
    pub(crate) fn allocated(&self) -> usize {
        self.events.capacity()
    }
}

/// The events for the caller, bounded since the radio fills it ([`Queue::push`]). Messages are never dropped:
/// auto-sync stops while more than half the capacity is events that are not droppable, leaving messages on the radio.
/// Each drop is counted in [`Status::dropped_events`].
struct EventQueue {
    queue: Mutex<Queue>,
    ready: Condvar,
    capacity: usize,
    wake: Sender<Input>,
}

impl EventQueue {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds an event; the number of events dropped for it.
    fn push(&self, event: LinkEvent) -> u64 {
        let dropped = self.lock().push(event, self.capacity);
        self.ready.notify_one();
        dropped
    }

    /// Stops auto-sync if events that are not droppable fill over half the capacity; true when it did.
    fn pause_sync_if_backed_up(&self) -> bool {
        let mut queue = self.lock();
        queue.sync_paused = queue.kept_count > self.capacity / 2;
        queue.sync_paused
    }

    fn pop(&self, wait: Duration) -> Option<LinkEvent> {
        let queue = self.lock();
        let (mut queue, _) = self
            .ready
            .wait_timeout_while(queue, wait, |q| q.events.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        let event = queue.pop_front();
        if queue.sync_paused && queue.kept_count <= self.capacity / 2 {
            queue.sync_paused = false;
            let _ = self.wake.send(Input::ResumeSync);
        }
        event
    }
}

/// A radio on its own threads. Dropping it closes the link and stops them.
pub struct Connection {
    input: Sender<Input>,
    events: Arc<EventQueue>,
    status: Arc<Mutex<Status>>,
    contacts: Arc<Mutex<ContactCache>>,
    driver: Option<JoinHandle<()>>,
}

impl Connection {
    /// Starts the driver; it connects at once and again after each loss.
    pub fn start(connector: impl Connector, options: ConnectOptions) -> Connection {
        let (input, input_rx) = mpsc::channel();
        let events = Arc::new(EventQueue {
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            capacity: options.event_capacity,
            wake: input.clone(),
        });
        let status = Arc::new(Mutex::new(Status {
            link: connector.describe(),
            ..Status::default()
        }));
        let contacts = Arc::new(Mutex::new(ContactCache::default()));
        let driver = Driver {
            connector: Box::new(connector),
            options,
            input_rx,
            input_tx: input.clone(),
            events: Arc::clone(&events),
            status: Arc::clone(&status),
            contacts: Arc::clone(&contacts),
            link_id: 0,
        };
        let name = format!("mesh {}", driver.connector.describe());
        let watched = Arc::clone(&status);
        let handle = thread::Builder::new().name(name).spawn(move || {
            // A panic ends this radio's connection alone (Practices-Rust §8); callers then get NotConnected.
            if catch_unwind(AssertUnwindSafe(|| driver.run())).is_err() {
                tracing::error!("the mesh radio's driver panicked; the connection is closed");
                let mut status = watched.lock().unwrap_or_else(PoisonError::into_inner);
                status.connected = false;
                status.last_error = Some("the connection's driver failed".to_string());
            }
        });
        let driver = match handle {
            Ok(handle) => Some(handle),
            Err(e) => {
                tracing::error!("starting the mesh radio's thread failed: {e}");
                None
            }
        };
        Connection {
            input,
            events,
            status,
            contacts,
            driver,
        }
    }

    /// Sends a command and waits for its answer. A command sent while the link is down fails at once with
    /// [`ExchangeError::NotConnected`]; otherwise the answer comes within the command timeout.
    pub fn request(&self, command: Command) -> Result<Reply, ExchangeError> {
        self.submit(command).recv().unwrap_or(Err(ExchangeError::NotConnected))
    }

    /// Sends a command; its answer comes on the receiver.
    pub fn submit(&self, command: Command) -> Receiver<Result<Reply, ExchangeError>> {
        let (reply, rx) = mpsc::channel();
        if let Err(mpsc::SendError(Input::Request { reply, .. })) = self.input.send(Input::Request { command, reply }) {
            let _ = reply.send(Err(ExchangeError::NotConnected));
        }
        rx
    }

    /// The next event, waiting up to `wait`.
    pub fn next_event(&self, wait: Duration) -> Option<LinkEvent> {
        self.events.pop(wait)
    }

    /// The next event if one is there.
    pub fn try_event(&self) -> Option<LinkEvent> {
        self.events.pop(Duration::ZERO)
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn is_connected(&self) -> bool {
        self.status.lock().unwrap_or_else(PoisonError::into_inner).connected
    }

    /// Changes the status, for what a caller learned (a new name).
    pub(crate) fn update_status(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner));
    }

    pub(crate) fn contact_cache(&self) -> MutexGuard<'_, ContactCache> {
        self.contacts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Shutdown);
        if let Some(driver) = self.driver.take() {
            let _ = driver.join();
        }
    }
}

/// The driver's own commands.
enum Tag {
    Caller(ReplySender),
    DeviceQuery,
    AppStart,
    Clock,
    Sync,
    Keepalive,
}

/// Why a link ended.
enum End {
    Shutdown,
    Lost(String),
}

struct Driver {
    connector: Box<dyn Connector>,
    options: ConnectOptions,
    input_rx: Receiver<Input>,
    input_tx: Sender<Input>,
    events: Arc<EventQueue>,
    status: Arc<Mutex<Status>>,
    contacts: Arc<Mutex<ContactCache>>,
    link_id: u64,
}

/// One open link's state.
struct Live {
    writer: Box<dyn Write + Send>,
    closer: Box<dyn FnMut() + Send>,
    id: u64,
    /// One for each read of the link not taken yet ([`READ_AHEAD`]); the reader ends when this is dropped.
    reads: Receiver<()>,
    session: Session<Tag>,
    /// Bytes in any pieces (serial, TCP), or one whole frame per read (Bluetooth).
    framing: Framing,
    device_info: Option<DeviceInfo>,
    /// When the app start was answered.
    connected_at: Option<Instant>,
    syncing: bool,
    last_activity: Instant,
}

/// The device info without its Bluetooth PIN, for the status and events.
fn without_pin(info: &DeviceInfo) -> DeviceInfo {
    DeviceInfo {
        ble_pin: None,
        ..info.clone()
    }
}

impl Driver {
    fn run(mut self) {
        let mut backoff = self.options.backoff_min;
        let mut failures = 0u32;
        loop {
            let link = match self.connector.connect() {
                Ok(link) => link,
                Err(e) => {
                    failures += 1;
                    let message = format!("connect failed: {e}");
                    self.log_failure(failures, &message);
                    self.update(|s| s.last_error = Some(message));
                    if self.wait_disconnected(backoff) {
                        return;
                    }
                    backoff = (backoff * 2).min(self.options.backoff_max);
                    continue;
                }
            };
            let (end, stable) = self.serve(link);
            let End::Lost(reason) = end else { return };
            if stable {
                backoff = self.options.backoff_min;
                failures = 0;
                tracing::warn!("mesh radio {}: link lost: {reason}", self.connector.describe());
            } else {
                failures += 1;
                self.log_failure(failures, &format!("link failed: {reason}"));
            }
            if self.wait_disconnected(backoff) {
                return;
            }
            if !stable {
                backoff = (backoff * 2).min(self.options.backoff_max);
            }
        }
    }

    /// The first failure in a row is a warning; the rest are debug, so a radio that is away does not fill the log.
    fn log_failure(&self, failures: u32, message: &str) {
        if failures == 1 {
            tracing::warn!("mesh radio {}: {message}", self.connector.describe());
        } else {
            tracing::debug!(
                "mesh radio {}: {message} ({failures} in a row)",
                self.connector.describe()
            );
        }
    }

    /// Waits out a backoff, refusing requests; true when asked to shut down.
    fn wait_disconnected(&mut self, backoff: Duration) -> bool {
        let until = Instant::now() + backoff;
        loop {
            let now = Instant::now();
            if now >= until {
                return false;
            }
            match self.input_rx.recv_timeout(until - now) {
                Ok(Input::Request { reply, .. }) => {
                    let _ = reply.send(Err(ExchangeError::NotConnected));
                }
                Ok(Input::Shutdown) | Err(RecvTimeoutError::Disconnected) => return true,
                Ok(Input::Bytes { .. } | Input::ReadEnded { .. } | Input::ResumeSync)
                | Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Serves one link until it ends; true with it when it had been up for [`STABLE_LINK`].
    fn serve(&mut self, link: Link) -> (End, bool) {
        self.link_id += 1;
        let Link {
            reader,
            writer,
            closer,
            framing,
        } = link;
        let id = self.link_id;
        let tx = self.input_tx.clone();
        let (ahead, reads) = mpsc::sync_channel(READ_AHEAD);
        let spawned = thread::Builder::new()
            .name(format!("mesh read {}", self.connector.describe()))
            .spawn(move || read_loop(id, reader, &ahead, &tx));
        if let Err(e) = spawned {
            return (End::Lost(format!("starting the reader failed: {e}")), false);
        }
        let now = Instant::now();
        let mut live = Live {
            writer,
            closer,
            id,
            reads,
            session: Session::with_timeout(framing, self.options.command_timeout),
            framing,
            device_info: None,
            connected_at: None,
            syncing: false,
            last_activity: now,
        };
        self.update(|s| {
            s.connects += 1;
            s.last_error = None;
        });
        // A new link may be a new radio, or one whose contacts changed while no app listened.
        self.contacts().reset(id);
        live.session.submit(Command::device_query(), Tag::DeviceQuery, now);
        live.session.submit(
            Command::AppStart {
                app_name: self.options.app_name.clone(),
            },
            Tag::AppStart,
            now,
        );
        let end = self.pump(&mut live);
        (live.closer)();
        live.session.disconnect();
        // Callers still waiting get their answer or NotConnected; events after the loss are not reported.
        while let Some(output) = live.session.poll_output() {
            if let Output::Reply {
                tag: Tag::Caller(reply),
                result,
            } = output
            {
                let _ = reply.send(result);
            }
        }
        let reason = match &end {
            End::Shutdown => "shut down".to_string(),
            End::Lost(reason) => reason.clone(),
        };
        self.update(|s| {
            s.connected = false;
            s.last_error = Some(reason.clone());
        });
        if live.connected_at.is_some() {
            self.emit(LinkEvent::Disconnected { reason });
        }
        let stable = live.connected_at.is_some_and(|at| at.elapsed() >= STABLE_LINK);
        (end, stable)
    }

    fn pump(&mut self, live: &mut Live) -> End {
        loop {
            // A dispatched output may queue a command (a fetch, the clock), so write and dispatch until both are dry.
            loop {
                while let Some(bytes) = live.session.poll_transmit() {
                    // zeroed once written (or not): a key's import frame carries the private key
                    let bytes = zeroize::Zeroizing::new(bytes);
                    if let Err(e) = live.writer.write_all(&bytes).and_then(|()| live.writer.flush()) {
                        return End::Lost(format!("write failed: {e}"));
                    }
                    live.last_activity = Instant::now();
                }
                let Some(output) = live.session.poll_output() else {
                    break;
                };
                if let Err(end) = self.dispatch(live, output) {
                    return end;
                }
            }
            let now = Instant::now();
            // The keepalive is due only while nothing is in flight; a busy session wakes for its own deadline.
            let keepalive_at = match self.options.keepalive {
                Some(keepalive) if live.connected_at.is_some() && !live.session.is_busy() => {
                    Some(live.last_activity + keepalive)
                }
                _ => None,
            };
            let wake = match (live.session.poll_timeout(), keepalive_at) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => now + Duration::from_secs(3600),
            };
            match self.input_rx.recv_timeout(wake.saturating_duration_since(now)) {
                Ok(Input::Request { command, reply }) => {
                    live.session.submit(command, Tag::Caller(reply), Instant::now())
                }
                Ok(Input::Bytes { link, bytes }) if link == live.id => {
                    let _ = live.reads.try_recv();
                    let now = Instant::now();
                    live.last_activity = now;
                    self.update(|s| s.last_frame = Some(now));
                    match live.framing {
                        Framing::Stream => live.session.handle_bytes(&bytes, now),
                        Framing::Datagram => live.session.handle_frame(&bytes, now),
                    }
                }
                Ok(Input::ReadEnded { link, reason }) if link == live.id => return End::Lost(reason),
                Ok(Input::ResumeSync) => {
                    if live.connected_at.is_some() && self.options.auto_sync && !live.syncing {
                        self.fetch_next(live, Instant::now());
                    }
                }
                Ok(Input::Bytes { .. } | Input::ReadEnded { .. }) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Input::Shutdown) | Err(RecvTimeoutError::Disconnected) => return End::Shutdown,
            }
            let now = Instant::now();
            live.session.handle_timeout(now);
            // A command and the probe after it both unanswered: the radio is not there.
            if live.session.timeouts_in_a_row() >= 2 {
                return End::Lost("the radio answered neither a command nor the probe after it".to_string());
            }
            if keepalive_at.is_some_and(|at| now >= at) && !live.session.is_busy() {
                live.session.submit(Command::GetBattery, Tag::Keepalive, now);
            }
        }
    }

    /// Hands one output on; an `Err` ends the link.
    fn dispatch(&mut self, live: &mut Live, output: Output<Tag>) -> Result<(), End> {
        let now = Instant::now();
        match output {
            Output::Event(event) => {
                match &event {
                    Event::MessagesWaiting if self.options.auto_sync => {
                        // Fetched here (after the app start if it is not done yet); the caller sees the messages.
                        if live.connected_at.is_some() && !live.syncing {
                            self.fetch_next(live, now);
                        }
                        return Ok(());
                    }
                    // A key export's answer after it timed out: it goes to no one, and never to the event queue.
                    Event::PrivateKey(_)
                    | Event::Malformed {
                        code: resp::PRIVATE_KEY,
                        ..
                    } => {
                        tracing::warn!(
                            "mesh radio {}: dropped a late private key frame",
                            self.connector.describe()
                        );
                        return Ok(());
                    }
                    Event::Battery { millivolts, .. } => {
                        let millivolts = *millivolts;
                        self.update(|s| s.battery_mv = Some(millivolts));
                    }
                    Event::Advert(key) => self.contacts().heard(*key),
                    Event::ContactDeleted(key) => self.contacts().delete(*key),
                    _ => {}
                }
                self.emit(LinkEvent::Event(event));
            }
            Output::Reply {
                tag: Tag::Caller(reply),
                result,
            } => {
                match &result {
                    Ok(Reply::Frame(Event::Battery { millivolts, .. })) => {
                        let millivolts = *millivolts;
                        self.update(|s| s.battery_mv = Some(millivolts));
                    }
                    Ok(Reply::Frame(Event::SelfInfo(info))) => {
                        let info = (**info).clone();
                        self.update(|s| s.self_info = Some(info));
                    }
                    _ => {}
                }
                let _ = reply.send(result);
            }
            Output::Reply {
                tag: Tag::DeviceQuery,
                result,
            } => match result {
                Ok(Reply::Frame(Event::DeviceInfo(info))) => live.device_info = Some(without_pin(&info)),
                // An old firmware may not answer the query; the app start decides.
                Ok(other) => tracing::debug!("device query answered with {other:?}"),
                Err(e) => tracing::debug!("device query failed: {e}"),
            },
            Output::Reply {
                tag: Tag::AppStart,
                result,
            } => match result {
                Ok(Reply::Frame(Event::SelfInfo(info))) => {
                    live.connected_at = Some(now);
                    let device_info = live.device_info.clone();
                    self.update(|s| {
                        s.connected = true;
                        s.self_info = Some((*info).clone());
                        s.device_info = device_info.clone();
                    });
                    self.emit(LinkEvent::Connected {
                        self_info: info,
                        device_info: device_info.map(Box::new),
                    });
                    if self.options.set_clock {
                        live.session.submit(Command::SetDeviceTime(unix_now()), Tag::Clock, now);
                    }
                    if self.options.auto_sync {
                        self.fetch_next(live, now);
                    }
                }
                Ok(other) => return Err(End::Lost(format!("app start answered with {other:?}"))),
                Err(e) => return Err(End::Lost(format!("app start failed: {e}"))),
            },
            // The radio refuses a clock behind its own; nothing to do about it here.
            Output::Reply {
                tag: Tag::Clock,
                result,
            } => {
                if let Err(e) = result {
                    tracing::debug!("setting the radio's clock: {e}");
                }
            }
            Output::Reply { tag: Tag::Sync, result } => match result {
                Ok(Reply::Frame(Event::NoMoreMessages)) => live.syncing = false,
                Ok(Reply::Frame(message)) => {
                    self.emit(LinkEvent::Event(message));
                    self.fetch_next(live, now);
                }
                Ok(Reply::Contacts { .. }) => live.syncing = false,
                Err(e) => {
                    live.syncing = false;
                    tracing::debug!("fetching waiting messages: {e}");
                }
            },
            Output::Reply {
                tag: Tag::Keepalive,
                result,
            } => match result {
                Ok(Reply::Frame(Event::Battery { millivolts, .. })) => self.update(|s| s.battery_mv = Some(millivolts)),
                Err(ExchangeError::Timeout) => {
                    return Err(End::Lost("the radio stopped answering its keepalive".to_string()))
                }
                _ => {}
            },
        }
        Ok(())
    }

    /// Fetches the next waiting message, unless the caller is behind on its events: then the messages wait on the
    /// radio, and the caller's next read resumes the fetch.
    fn fetch_next(&self, live: &mut Live, now: Instant) {
        live.syncing = !self.events.pause_sync_if_backed_up();
        if live.syncing {
            live.session.submit(Command::SyncNextMessage, Tag::Sync, now);
        }
    }

    fn emit(&self, event: LinkEvent) {
        let dropped = self.events.push(event);
        if dropped > 0 {
            self.update(|s| s.dropped_events += dropped);
        }
    }

    fn contacts(&self) -> MutexGuard<'_, ContactCache> {
        self.contacts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

fn read_loop(link: u64, mut reader: Box<dyn Read + Send>, ahead: &SyncSender<()>, tx: &Sender<Input>) {
    let mut buf = [0u8; 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => {
                let _ = tx.send(Input::ReadEnded {
                    link,
                    reason: "the radio closed the link".to_string(),
                });
                return;
            }
            Ok(n) => {
                let bytes = buf.get(..n).unwrap_or_default().to_vec();
                if ahead.send(()).is_err() || tx.send(Input::Bytes { link, bytes }).is_err() {
                    return;
                }
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => {}
            Err(e) => {
                let _ = tx.send(Input::ReadEnded {
                    link,
                    reason: format!("read failed: {e}"),
                });
                return;
            }
        }
    }
}

/// This machine's clock in Unix seconds, for the radio's clock at connect.
fn unix_now() -> u32 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    u32::try_from(secs).unwrap_or(u32::MAX)
}
