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

//! The crate's state file (`<client dir>/sim-sms/state.json`): what the crate keeps across starts, written whole (to a
//! file beside it, then renamed) after each change, so a send marked sending is on the disk before Android is asked to
//! send it.
//!
//! - the install's id (128 random bits made once; the bridge is found by it), the account the threads sync to, and
//!   whether the role was given (so its loss shows);
//! - the SIMs as last read (with a number the user typed for one that reports none), the import's place, the crate's
//!   own queue of texts for the server;
//! - whether a received MMS waits on mobile data for the user to download it;
//! - the server's deliveries being sent and answered, the provider rows written for them (never posted back), the
//!   MMS Message-IDs of the sends (for their receipts), and the page's own sends in flight.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How many provider rows written for the server, delivery ids answered and MMS ids are kept (the oldest go first).
const SERVER_ROWS_MAX: usize = 20_000;
const HANDLED_MAX: usize = 5_000;
const MMS_IDS_MAX: usize = 500;

/// A SIM of the phone, as the Kotlin reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Line {
    pub sub_id: i64,
    pub slot: i64,
    pub carrier: String,
    /// Its own number as Android reports it (empty when it reports none).
    pub number: String,
    /// That number in E.164 with the SIM's country, when it is one.
    pub e164: Option<String>,
    pub country_iso: String,
    /// For a SIM that reports no number: the one the user typed when the sync was turned on, in E.164 (kept across
    /// the SIMs read again).
    pub typed: Option<String>,
}

impl Line {
    /// Its own number in E.164: the one Android reports, else the one the user typed.
    #[must_use]
    pub fn own(&self) -> Option<String> {
        self.e164.clone().or_else(|| self.typed.clone())
    }
}

/// A part of an MMS in the provider (`content://mms/part/<partId>`), read when its text goes to the server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PartRef {
    pub part_id: i64,
    pub content_type: String,
    pub name: String,
    pub size: i64,
}

/// A text waiting in the crate's queue for the server: its room, a group's members, the `sim-in` item (its `files`
/// set when it goes) and the parts its files are read from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pending {
    pub room: String,
    pub members: Vec<String>,
    pub item: Value,
    pub parts: Vec<PartRef>,
    /// The import's (not a live text's).
    pub import: bool,
}

/// Where the import is: the threads it posts (by their last message, read when it started), the one it is in, and
/// the last row of that thread it queued.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Import {
    pub threads: Vec<i64>,
    /// The index in `threads` of the thread being read.
    pub at: usize,
    /// The last row queued of that thread: its date (ms), kind (`sms`, `mms`) and id.
    pub cursor: Option<Cursor>,
    /// Every thread read: what is queued is the rest.
    pub fetched_all: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Cursor {
    pub date: i64,
    pub kind: String,
    pub id: i64,
}

/// A send in flight: the server's delivery (`d:<id>`) or the page's own (`l:<n>`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sending {
    /// When it was marked sending (ms).
    pub at: i64,
    /// The process that sent it: one of another, still sending, was cut off (its answer is `uncertain`).
    pub session: String,
    /// The provider row written for it (`s:<_id>:<date>`, `m:<_id>:<date>`), once there is one.
    pub row: Option<String>,
    /// Its parts (an SMS's segments; 1 for an MMS) and those Android answered.
    pub parts: u32,
    pub answered: u32,
    /// Android's code of the first part that failed.
    pub failed: Option<i64>,
    /// The thread it went to.
    pub thread_id: Option<i64>,
}

/// The crate's state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub install_id: String,
    pub sync_account: Option<String>,
    pub role_given: bool,
    pub lines: Vec<Line>,
    pub import: Option<Import>,
    pub queue: Vec<Pending>,
    pub sending: BTreeMap<String, Sending>,
    /// Sends answered (by tag), with when: a delivery the server lists again before its answer reached it is not sent
    /// again.
    pub handled: BTreeMap<String, i64>,
    /// Provider rows written for the server's deliveries (their event ids), with when: never posted back.
    pub server_rows: BTreeMap<String, i64>,
    /// An MMS send's Message-ID → its tag, for its receipts.
    pub mms_ids: BTreeMap<String, String>,
    /// Answers for the server's deliveries (`sim-sent` payloads) the outbox had no room for yet.
    pub answers: Vec<Value>,
    /// The next number of a tag of the page's sends and of an MMS transaction.
    pub seq: u64,
    /// A received MMS is not downloaded by itself on mobile data (on Wi-Fi it is): it waits, with Download. Off by
    /// default ("Download MMS automatically on mobile data" on).
    pub mms_held_on_mobile_data: bool,
}

impl State {
    /// The SIMs' own numbers in E.164, reported or typed (a group's key leaves them out).
    #[must_use]
    pub fn own_numbers(&self) -> Vec<String> {
        self.lines.iter().filter_map(Line::own).collect()
    }

    /// The own number of SIM `sub_id`, else of any SIM.
    #[must_use]
    pub fn own_number(&self, sub_id: Option<i64>) -> Option<String> {
        sub_id
            .and_then(|sub| self.lines.iter().find(|line| line.sub_id == sub))
            .and_then(Line::own)
            .or_else(|| self.own_numbers().into_iter().next())
    }

    /// The next number of a tag.
    pub fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// A provider row written for the server: never posted back.
    pub fn keep_server_row(&mut self, event: &str, now: i64) {
        self.server_rows.insert(event.to_string(), now);
        trim_oldest(&mut self.server_rows, SERVER_ROWS_MAX);
    }

    /// A send answered.
    pub fn keep_handled(&mut self, tag: &str, now: i64) {
        self.handled.insert(tag.to_string(), now);
        trim_oldest(&mut self.handled, HANDLED_MAX);
    }

    /// An MMS send's Message-ID.
    pub fn keep_mms_id(&mut self, message_id: &str, tag: &str) {
        self.mms_ids.insert(message_id.to_string(), tag.to_string());
        while self.mms_ids.len() > MMS_IDS_MAX {
            let first = self.mms_ids.keys().next().cloned().unwrap_or_default();
            self.mms_ids.remove(&first);
        }
    }
}

/// Drop the oldest entries of `map` (by their value, a time) past `max`.
fn trim_oldest(map: &mut BTreeMap<String, i64>, max: usize) {
    if map.len() <= max {
        return;
    }
    let mut by_age: Vec<(i64, String)> = map.iter().map(|(key, at)| (*at, key.clone())).collect();
    by_age.sort();
    for (_, key) in by_age.into_iter().take(map.len() - max) {
        map.remove(&key);
    }
}

/// 32 lowercase hex digits of 128 random bits.
fn new_install_id() -> String {
    let mut bytes = [0u8; 16];
    if let Err(err) = getrandom::fill(&mut bytes) {
        log::error!("SIM texts: no random bits for the install's id: {err}");
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The state file and the state, behind one lock; and the locks of the feed of the outbox and of the take (one of
/// each at a time).
pub struct Store {
    path: PathBuf,
    state: Mutex<State>,
    pub(crate) pumping: Mutex<()>,
    pub(crate) taking: Mutex<()>,
    /// A take was asked for while one ran: it goes round once more.
    pub(crate) take_again: AtomicBool,
}

impl Store {
    /// The state under `dir` (the client's directory): read, or new (with a new install id) when there is none or it
    /// does not read.
    #[must_use]
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("sim-sms").join("state.json");
        let mut state = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<State>(&bytes).unwrap_or_else(|err| {
                log::error!("SIM texts: the state file does not read ({err}); a new one");
                State::default()
            }),
            Err(_) => State::default(),
        };
        let fresh = state.install_id.len() != 32;
        if fresh {
            state.install_id = new_install_id();
        }
        let store = Self {
            path,
            state: Mutex::new(state),
            pumping: Mutex::new(()),
            taking: Mutex::new(()),
            take_again: AtomicBool::new(false),
        };
        if fresh {
            store.with(|_| ());
        }
        store
    }

    /// `work` on the state, which is then written.
    pub fn with<T>(&self, work: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let done = work(&mut state);
        if let Err(err) = self.write(&state) {
            log::error!("SIM texts: the state file was not written: {err}");
        }
        done
    }

    /// `work` on the state, which must then be written: when the file is not written, the state is put back as it was
    /// and the write's error answered, so nothing may go on as if the change were kept (a send marked sending).
    ///
    /// # Errors
    ///
    /// The state file was not written.
    pub fn try_with<T>(&self, work: impl FnOnce(&mut State) -> T) -> Result<T, String> {
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = state.clone();
        let done = work(&mut state);
        match self.write(&state) {
            Ok(()) => Ok(done),
            Err(err) => {
                *state = before;
                log::error!("SIM texts: the state file was not written: {err}");
                Err(err.to_string())
            }
        }
    }

    /// A copy of the state, nothing written.
    #[must_use]
    pub fn read(&self) -> State {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn write(&self, state: &State) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec(state).map_err(std::io::Error::other)?;
        let next = self.path.with_extension("json.next");
        {
            use std::io::Write;
            let mut file = std::fs::File::create(&next)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        std::fs::rename(&next, &self.path)
    }

    /// The directory of the crate's files (the MMS parts handed to the Kotlin).
    #[must_use]
    pub fn dir(&self) -> PathBuf {
        self.path.parent().map_or_else(PathBuf::new, Path::to_path_buf)
    }
}
