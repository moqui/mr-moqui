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

//! The crate's rules on the host, with a fake host (the outbox, the server's answers) and a fake phone (the provider,
//! `SmsManager`): the room keys, a provider row to `sim-in` items, the queue's feed and order, the import's cursor,
//! a send once and `uncertain` after a restart, the server's rows never posted back, and the page's answers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::json;

use super::*;
use crate::entry::{self, Ctx};
use crate::phone::{Addr, ImportPage, MmsConfig, MmsSend, Phone, Row, Started, TextSend, ThreadInfo};
use crate::state::{Cursor, Line, PartRef, Store};

#[test]
fn a_posted_answer_reads_its_status_and_json() {
    let posted = Posted {
        status: 200,
        content_type: "application/json".to_string(),
        body: br#"{"outcomeList":[]}"#.to_vec(),
    };
    assert!(posted.ok());
    assert_eq!(posted.json(), json!({ "outcomeList": [] }));
    let refused = Posted {
        status: 403,
        content_type: String::new(),
        body: b"not json".to_vec(),
    };
    assert!(!refused.ok());
    assert_eq!(refused.json(), Value::Null);
}

#[test]
fn without_the_host_the_crate_says_it_is_built_and_its_entry_points_answer() {
    let state = state(None);
    assert_eq!(state["built"], true);
    assert_eq!(state["held"], false);
    let args = json!({});
    for answer in [
        role_request(None, &args),
        sync_set(Some("a"), &args),
        import(Some("a"), &args),
        lines(None, &args),
        threads(None, &args),
        thread(None, &args),
        send(Some("a"), &args),
        read(None, &args),
        delete(None, &args),
    ] {
        assert_eq!(answer, Ok(json!({ "unavailable": true })));
    }
}

const ACCOUNT: &str = "acct-1";
const OWN: &str = "+15550009999";
const NOW: i64 = 1_765_000_000_000;
const DAY: i64 = 86_400_000;

/// A post the fake host had: its path and form.
type Post = (String, Vec<(String, String)>);

/// The outbox and the server, as the app would be.
#[derive(Default)]
struct FakeHost {
    dir: PathBuf,
    /// Operations queued: kind, payload, files.
    ops: Mutex<Vec<(String, Value, Vec<SimFile>)>>,
    /// How many of the queued operations the server took (no longer waiting).
    taken: AtomicUsize,
    full: Mutex<bool>,
    /// Posts made: path and form.
    posts: Mutex<Vec<Post>>,
    /// The server's answers by path, in turn (the last one again).
    answers: Mutex<HashMap<String, Vec<Posted>>>,
    blocked: Vec<String>,
    told: Mutex<Vec<String>>,
    /// An event id the outbox refuses an operation for (as moqui-client's check would).
    refuse_event: Mutex<Option<String>>,
    /// The page's files in the account's store, by name (taken once).
    files: Mutex<HashMap<String, Vec<u8>>>,
    /// The phone is registered with a push service.
    pushed: bool,
}

impl FakeHost {
    fn new(dir: PathBuf) -> Self {
        Self { dir, ..Self::default() }
    }

    fn answer(&self, path: &str, status: u16, body: &Value) {
        self.answers
            .lock()
            .unwrap()
            .entry(path.to_string())
            .or_default()
            .push(Posted {
                status,
                content_type: "application/json".to_string(),
                body: body.to_string().into_bytes(),
            });
    }

    fn ops_of(&self, kind: &str) -> Vec<Value> {
        self.ops
            .lock()
            .unwrap()
            .iter()
            .filter(|(of, _, _)| of == kind)
            .map(|(_, payload, _)| payload.clone())
            .collect()
    }

    fn posts_to(&self, path: &str) -> Vec<Vec<(String, String)>> {
        self.posts
            .lock()
            .unwrap()
            .iter()
            .filter(|(to, _)| to == path)
            .map(|(_, form)| form.clone())
            .collect()
    }
}

impl SimHost for FakeHost {
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }

    fn accounts(&self) -> Vec<String> {
        vec![ACCOUNT.to_string()]
    }

    fn queue_op(&self, account: &str, kind: &str, payload: &Value, files: &[SimFile]) -> Result<(), QueueError> {
        assert_eq!(account, ACCOUNT);
        if *self.full.lock().unwrap() {
            return Err(QueueError::Full);
        }
        if let Some(event) = self.refuse_event.lock().unwrap().as_deref() {
            if payload.to_string().contains(&format!("\"{event}\"")) {
                return Err(QueueError::Refused(format!("not a SIM item: {event}")));
            }
        }
        self.ops
            .lock()
            .unwrap()
            .push((kind.to_string(), payload.clone(), files.to_vec()));
        Ok(())
    }

    fn waiting_ops(&self, _account: &str, kind: &str) -> usize {
        self.ops_of(kind)
            .len()
            .saturating_sub(self.taken.load(Ordering::SeqCst))
    }

    fn post(&self, _account: &str, path: &str, form: &[(&str, &str)]) -> Result<Posted, String> {
        self.posts.lock().unwrap().push((
            path.to_string(),
            form.iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        ));
        let mut answers = self.answers.lock().unwrap();
        let listed = answers.get_mut(path).ok_or_else(|| format!("no answer for {path}"))?;
        if listed.len() > 1 {
            Ok(listed.remove(0))
        } else {
            listed.first().cloned().ok_or_else(|| format!("no answer for {path}"))
        }
    }

    fn tell_page(&self, what: &str, _json: &Value) {
        self.told.lock().unwrap().push(what.to_string());
    }

    fn keep_link(&self, _payload: &Value) -> Option<String> {
        Some("nonce".to_string())
    }

    fn screening(&self, number: &str) -> Screening {
        Screening {
            blocked: self.blocked.iter().any(|blocked| blocked == number),
            silence_unknown: false,
        }
    }

    fn refresh_screening(&self) {}

    fn file_bytes(&self, account: &str, name: &str) -> Option<Vec<u8>> {
        assert_eq!(account, ACCOUNT);
        self.files.lock().unwrap().get(name).cloned()
    }

    fn remove_file(&self, account: &str, name: &str) {
        assert_eq!(account, ACCOUNT);
        self.files.lock().unwrap().remove(name);
    }

    fn push_service(&self, _account: &str) -> bool {
        self.pushed
    }
}

/// The provider and `SmsManager`, as the Kotlin would be.
#[derive(Default)]
struct FakePhone {
    held: bool,
    threads: Vec<ThreadInfo>,
    /// A thread's rows (oldest first) and people, for the import and the thread's page.
    rows: HashMap<i64, (Vec<Addr>, Vec<Row>)>,
    parts: HashMap<i64, Vec<u8>>,
    config: MmsConfig,
    texts: Mutex<Vec<TextSend>>,
    mms: Mutex<Vec<MmsSend>>,
    next_row: AtomicUsize,
    scheduled: Mutex<Vec<(bool, bool)>>,
    /// The SIM reports no number of its own.
    no_number: bool,
    /// The default APK is installed beside this one.
    other_app: bool,
    /// Android's default apps settings opened.
    settings: AtomicUsize,
    /// Threads read (`mark_read`), and MMS fetched by hand (row, thread).
    read: Mutex<Vec<i64>>,
    downloads: Mutex<Vec<(i64, i64)>>,
    /// Threads read up to a date (`mark_read_until`), and how many rows each has unread past it.
    read_until: Mutex<Vec<(i64, i64)>>,
    unread_after: HashMap<i64, i64>,
}

impl Phone for FakePhone {
    fn role_held(&self) -> bool {
        self.held
    }

    fn role_request(&self) -> Result<(), String> {
        Ok(())
    }

    fn role_settings(&self) -> Result<(), String> {
        self.settings.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn other_app_installed(&self) -> bool {
        self.other_app
    }

    fn lines(&self) -> Vec<Line> {
        vec![Line {
            sub_id: 1,
            slot: 0,
            carrier: "Carrier".to_string(),
            number: if self.no_number {
                String::new()
            } else {
                "5550009999".to_string()
            },
            e164: (!self.no_number).then(|| OWN.to_string()),
            country_iso: "US".to_string(),
            typed: None,
        }]
    }

    /// A US number of ten digits, as Android would make it.
    fn e164(&self, number: &str, _sub_id: Option<i64>) -> Option<String> {
        let digits: String = number.chars().filter(char::is_ascii_digit).collect();
        (digits.len() == 10).then(|| format!("+1{digits}"))
    }

    fn phone_name(&self) -> String {
        "Pixel".to_string()
    }

    fn threads(&self, _before: Option<i64>, limit: usize) -> Result<Vec<ThreadInfo>, String> {
        Ok(self.threads.iter().take(limit).cloned().collect())
    }

    fn messages(&self, thread_id: i64, _before: Option<i64>, limit: usize) -> Result<Vec<Row>, String> {
        let rows = self
            .rows
            .get(&thread_id)
            .map(|(_, rows)| rows.clone())
            .unwrap_or_default();
        Ok(rows.into_iter().rev().take(limit).rev().collect())
    }

    fn import_threads(&self) -> Result<Vec<i64>, String> {
        Ok(self.threads.iter().map(|thread| thread.thread_id).collect())
    }

    fn import_rows(&self, thread_id: i64, after: Option<&Cursor>, limit: usize) -> Result<ImportPage, String> {
        let (people, rows) = self.rows.get(&thread_id).cloned().unwrap_or_default();
        let later: Vec<Row> = rows
            .into_iter()
            .filter(|row| {
                after.is_none_or(|after| {
                    (row.date, row.kind.as_str(), row.id) > (after.date, after.kind.as_str(), after.id)
                })
            })
            .collect();
        let done = later.len() <= limit;
        Ok(ImportPage {
            recipients: people,
            rows: later.into_iter().take(limit).collect(),
            done,
        })
    }

    fn part_bytes(&self, part_id: i64) -> Option<Vec<u8>> {
        self.parts.get(&part_id).cloned()
    }

    fn scale_picture(&self, bytes: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
        Some(bytes[..max_bytes.min(bytes.len())].to_vec())
    }

    fn mms_config(&self, _sub_id: Option<i64>) -> MmsConfig {
        self.config
    }

    fn send_text(&self, send: &TextSend) -> Result<Started, String> {
        self.texts.lock().unwrap().push(send.clone());
        let row = 100 + self.next_row.fetch_add(1, Ordering::SeqCst) as i64;
        Ok(Started {
            kind: "sms".to_string(),
            row_id: row,
            date: NOW,
            thread_id: 7,
            parts: u32::try_from(send::sms_parts(&send.text)).unwrap(),
            error: None,
        })
    }

    fn send_mms(&self, send: &MmsSend) -> Result<Started, String> {
        self.mms.lock().unwrap().push(send.clone());
        let row = 500 + self.next_row.fetch_add(1, Ordering::SeqCst) as i64;
        Ok(Started {
            kind: "mms".to_string(),
            row_id: row,
            date: NOW,
            thread_id: 8,
            parts: 1,
            error: None,
        })
    }

    fn thread_of(&self, _numbers: &[String]) -> Option<i64> {
        Some(7)
    }

    fn mark_read(&self, thread_id: i64) -> Result<(), String> {
        self.read.lock().unwrap().push(thread_id);
        Ok(())
    }

    fn mark_read_until(&self, thread_id: i64, until: i64) -> Result<i64, String> {
        self.read_until.lock().unwrap().push((thread_id, until));
        Ok(self.unread_after.get(&thread_id).copied().unwrap_or(0))
    }

    fn download(&self, row_id: i64, thread_id: i64) -> Result<(), String> {
        self.downloads.lock().unwrap().push((row_id, thread_id));
        Ok(())
    }

    fn delete_thread(&self, _thread_id: i64) -> Result<(), String> {
        Ok(())
    }

    fn schedule(&self, expedited: bool, periodic: bool) {
        self.scheduled.lock().unwrap().push((expedited, periodic));
    }
}

/// A new directory of the client's for a test.
fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "sim-sms-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ctx<'a>(host: &'a FakeHost, phone: &'a FakePhone, store: &'a Store, session: &'a str) -> Ctx<'a> {
    Ctx {
        host,
        phone,
        store,
        session,
        now: NOW,
    }
}

fn addr(number: &str) -> Addr {
    Addr {
        raw: number.to_string(),
        e164: crate::keys::is_e164(number).then(|| number.to_string()),
    }
}

/// A received SMS of `from` in thread `thread`.
fn sms(id: i64, date: i64, thread: i64, from: &str, text: &str) -> Row {
    Row {
        kind: "sms".to_string(),
        id,
        date,
        thread_id: thread,
        sub_id: Some(1),
        status: "received".to_string(),
        sender: Some(addr(from)),
        text: text.to_string(),
        recipients: vec![addr(from)],
        ..Row::default()
    }
}

/// An open store with the sync on for [`ACCOUNT`] and the SIM's own number known.
fn synced(dir: &std::path::Path) -> Store {
    let store = Store::open(dir);
    store.with(|state| {
        state.sync_account = Some(ACCOUNT.to_string());
        state.lines = FakePhone::default().lines();
    });
    store
}

#[test]
fn the_room_keys_are_the_servers() {
    use crate::keys::*;
    assert!(is_e164("+15551234567") && is_e164("+4412345"));
    assert!(!is_e164("+0123456") && !is_e164("+1234") && !is_e164("15551234567") && !is_e164("+1555123456789012"));
    assert_eq!(
        person_key("(801) 555-0142", Some("+18015550142")).as_deref(),
        Some("+18015550142")
    );
    assert_eq!(person_key("+1 801-555-0142", None).as_deref(), Some("+18015550142"));
    assert_eq!(person_key("72345", None).as_deref(), Some("x:72345"));
    assert_eq!(person_key("AMAZON", None).as_deref(), Some("x:amazon"));
    assert_eq!(person_key("  -T-Mobile! ", None).as_deref(), Some("x:t-mobile"));
    assert_eq!(person_key("\u{20ac}\u{20ac}", None), None);
    assert!(is_named(&person_key(&"Long Sender Name ".repeat(9), None).unwrap()));
    let pair = ["+15550002222".to_string(), "+15550001111".to_string()];
    assert_eq!(group_key(&pair), "g:0e6a7e662ea405b9a42edd35a0841a99");
    // deduplicated and sorted, the SIM's own number left out
    let with_own = [
        "+15550001111".to_string(),
        OWN.to_string(),
        "x:amazon".to_string(),
        "+15550002222".to_string(),
        "+15550001111".to_string(),
    ];
    let room = room_of(&with_own, &[OWN.to_string()]).unwrap();
    assert_eq!(room.key, "g:d97c8dd71f196dfa74d90b02c4ea743b");
    assert_eq!(room.members, ["+15550001111", "+15550002222", "x:amazon"]);
    let one = room_of(&["+15550001111".to_string(), OWN.to_string()], &[OWN.to_string()]).unwrap();
    assert_eq!((one.key.as_str(), one.members.len()), ("+15550001111", 0));
    assert_eq!(room_of(&[OWN.to_string()], &[OWN.to_string()]), None);
    let crowd: Vec<String> = (0..21).map(|at| format!("+1555000{at:04}")).collect();
    assert_eq!(room_of(&crowd, &[]), None);
    assert!(is_group(&room_of(&crowd[..20], &[]).unwrap().key));
    assert_eq!(send_number("x:72345").as_deref(), Some("72345"));
    assert_eq!(send_number("x:amazon"), None);
}

#[test]
fn a_provider_row_is_a_sim_in_item_and_an_mms_of_fifteen_files_is_two() {
    let store = synced(&scratch());
    let state = store.read();
    let received = sms(41, NOW - 1000, 7, "+15550001111", "hi there");
    let pending = queue::pending_of(&received, &received.recipients, &state, NOW, false);
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].item,
        json!({ "type": "message", "externalRoomId": "+15550001111", "externalEventId": format!("s:41:{}", NOW - 1000),
            "externalUserId": "+15550001111", "text": "hi there", "originDate": NOW - 1000, "subId": 1,
            "ownerEcho": false })
    );
    // the user's own, sent: an echo from the SIM's number; one not sent yet is none
    let mut sent = sms(42, NOW, 7, "+15550001111", "on my way");
    sent.outgoing = true;
    sent.status = "sent".to_string();
    sent.sender = None;
    let echo = &queue::pending_of(&sent, &sent.recipients, &state, NOW, false)[0].item;
    assert_eq!(
        (echo["ownerEcho"].clone(), echo["externalUserId"].clone()),
        (json!(true), json!(OWN))
    );
    // a SIM that reports no number of its own: the echo names no sender
    let mut unknown = state.clone();
    unknown.lines.clear();
    let echo = &queue::pending_of(&sent, &sent.recipients, &unknown, NOW, false)[0].item;
    assert_eq!(echo["externalUserId"], "");
    sent.status = "sending".to_string();
    assert!(queue::pending_of(&sent, &sent.recipients, &state, NOW, false).is_empty());

    // a group MMS of 15 pictures from one of its people
    let people = vec![addr("+15550001111"), addr("+15550002222")];
    let mms = Row {
        kind: "mms".to_string(),
        id: 9,
        date: NOW - DAY,
        thread_id: 8,
        status: "received".to_string(),
        sender: Some(addr("+15550002222")),
        text: "the photos".to_string(),
        parts: (0..16)
            .map(|at| PartRef {
                part_id: at,
                content_type: if at == 0 {
                    "application/smil".to_string()
                } else {
                    "image/jpeg".to_string()
                },
                name: format!("p{at}.jpg"),
                size: 10,
            })
            .collect(),
        recipients: people.clone(),
        ..Row::default()
    };
    let pending = queue::pending_of(&mms, &people, &state, NOW, false);
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].parts.len(), 10);
    assert_eq!(pending[0].item["externalUserId"], "+15550002222");
    assert_eq!(pending[0].room, "g:0e6a7e662ea405b9a42edd35a0841a99");
    assert_eq!(pending[0].item["externalEventId"], format!("m:9:{}", NOW - DAY));
    assert_eq!(pending[1].item["externalEventId"], format!("m:9:{}:2", NOW - DAY));
    assert_eq!(pending[1].parts.len(), 5);
    assert_eq!(pending[1].item["text"], "");
    // past 90 days its pictures stay on the phone
    let mut old = mms.clone();
    old.date = NOW - 91 * DAY;
    let pending = queue::pending_of(&old, &people, &state, NOW, true);
    assert_eq!(pending.len(), 1);
    assert!(pending[0].parts.is_empty());
    assert_eq!(pending[0].item["text"], "the photos\n[Picture]");
}

#[test]
fn the_queue_feeds_at_most_five_operations_of_one_room_each_in_order_within_the_limits() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let mut phone = FakePhone::default();
    for at in 0..30 {
        phone.parts.insert(at, vec![0u8; 100]);
    }
    let store = synced(&dir);
    let session = "s1";
    let ctx = ctx(&host, &phone, &store, session);
    let state = store.read();
    // a pair room's 120 texts, then a group's MMS of 12 pictures, then the pair room again
    let mut queued = Vec::new();
    for at in 0..120 {
        queued.extend(queue::pending_of(
            &sms(at, NOW - 10_000 + at, 7, "+15550001111", &"x".repeat(2000)),
            &[addr("+15550001111")],
            &state,
            NOW,
            false,
        ));
    }
    let people = vec![addr("+15550001111"), addr("+15550002222")];
    let mms = Row {
        kind: "mms".to_string(),
        id: 500,
        date: NOW,
        thread_id: 8,
        status: "received".to_string(),
        sender: Some(addr("+15550001111")),
        parts: (0..12)
            .map(|at| PartRef {
                part_id: at,
                content_type: "image/png".to_string(),
                name: String::new(),
                size: 100,
            })
            .collect(),
        ..Row::default()
    };
    queued.extend(queue::pending_of(&mms, &people, &state, NOW, false));
    queued.extend(queue::pending_of(
        &sms(900, NOW, 7, "+15550001111", "last"),
        &[addr("+15550001111")],
        &state,
        NOW,
        false,
    ));
    store.with(|state| state.queue = queued);
    queue::pump(&ctx);
    let ops = host.ops_of(SIM_IN);
    assert_eq!(ops.len(), SIM_IN_AT_ONCE, "no more than five wait in the outbox");
    for (payload, (_, _, files)) in ops.iter().zip(host.ops.lock().unwrap().iter()) {
        assert!(payload.to_string().len() <= 48 * 1024);
        assert!(files.len() <= 20);
        assert!(payload["items"].as_array().unwrap().len() <= 50);
        assert_eq!(payload["installId"].as_str().unwrap().len(), 32);
    }
    // the pair room first, in order
    let first: Vec<i64> = ops[0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["originDate"].as_i64().unwrap())
        .collect();
    assert!(first.windows(2).all(|pair| pair[0] < pair[1]));
    // the server takes them: the rest go
    host.taken.store(5, Ordering::SeqCst);
    queue::pump(&ctx);
    host.taken.store(10, Ordering::SeqCst);
    queue::pump(&ctx);
    let ops = host.ops_of(SIM_IN);
    assert!(store.read().queue.is_empty(), "{} left", store.read().queue.len());
    let rooms: Vec<&str> = ops
        .iter()
        .map(|op| op["items"][0]["externalRoomId"].as_str().unwrap())
        .collect();
    // every text of the pair room (with "last") before the group's
    let group_at = rooms.iter().position(|room| room.starts_with("g:")).unwrap();
    assert!(rooms[group_at + 1..].iter().all(|room| room.starts_with("g:")));
    let group_ops: Vec<&Value> = ops
        .iter()
        .filter(|op| op["items"][0]["externalRoomId"].as_str().unwrap().starts_with("g:"))
        .collect();
    // each group item names its members; the twelve pictures are 10 and 2
    for op in &group_ops {
        for item in op["items"].as_array().unwrap() {
            assert_eq!(item["members"], json!(["+15550001111", "+15550002222"]));
        }
    }
    let files: Vec<usize> = group_ops
        .iter()
        .flat_map(|op| {
            op["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["files"].as_array().map_or(0, Vec::len))
        })
        .collect();
    assert_eq!(files.iter().sum::<usize>(), 12);
    assert!(files.iter().all(|count| *count <= 10));
    let total: usize = ops.iter().map(|op| op["items"].as_array().unwrap().len()).sum();
    assert_eq!(total, 123);
}

#[test]
fn a_full_outbox_leaves_the_texts_in_the_queue() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    *host.full.lock().unwrap() = true;
    queue::live(&ctx, &sms(1, NOW, 7, "+15550001111", "hello"));
    assert_eq!(store.read().queue.len(), 1);
    *host.full.lock().unwrap() = false;
    queue::pump(&ctx);
    assert!(store.read().queue.is_empty());
    assert_eq!(host.ops_of(SIM_IN).len(), 1);
    // with the sync off nothing is queued
    store.with(|state| state.sync_account = None);
    queue::live(&ctx, &sms(2, NOW, 7, "+15550001111", "again"));
    assert!(store.read().queue.is_empty());
}

#[test]
fn the_import_posts_a_thread_whole_before_the_next_and_resumes_from_its_cursor() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.answer(
        "/qapps/simBridge",
        200,
        &json!({ "chatBridgeId": "B1", "importDone": true }),
    );
    let mut phone = FakePhone::default();
    // thread 7 (newest) of 250 texts, thread 8 of 3
    let seven: Vec<Row> = (0..250)
        .map(|at| sms(at, NOW - 500_000 + at, 7, "+15550001111", "a"))
        .collect();
    let eight: Vec<Row> = (0..3)
        .map(|at| sms(1000 + at, NOW - 900_000 + at, 8, "+15550002222", "b"))
        .collect();
    phone.rows.insert(7, (vec![addr("+15550001111")], seven));
    phone.rows.insert(8, (vec![addr("+15550002222")], eight));
    phone.threads = vec![
        ThreadInfo {
            thread_id: 7,
            ..ThreadInfo::default()
        },
        ThreadInfo {
            thread_id: 8,
            ..ThreadInfo::default()
        },
    ];
    let store = synced(&dir);
    {
        let ctx = ctx(&host, &phone, &store, "s1");
        assert_eq!(import::start(&ctx), Ok(2));
        // a live text of a thread the import has yet to reach is left to it
        queue::live(&ctx, &sms(2000, NOW, 8, "+15550002222", "live"));
        assert!(store.read().queue.is_empty());
        // one page in
        assert!(import::fetch(&ctx));
        let import = store.read().import.unwrap();
        assert_eq!(
            (import.at, import.cursor.as_ref().map(|cursor| cursor.id)),
            (0, Some(99))
        );
    }
    // a restart: the state file has the cursor
    let store = Store::open(&dir);
    let ctx = ctx(&host, &phone, &store, "s2");
    assert_eq!(store.read().queue.len(), 100);
    host.taken.store(usize::MAX / 2, Ordering::SeqCst);
    queue::pump(&ctx);
    let ops = host.ops_of(SIM_IN);
    let events: Vec<String> = ops
        .iter()
        .flat_map(|op| {
            op["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["externalEventId"].as_str().unwrap().to_string())
        })
        .collect();
    assert_eq!(events.len(), 253);
    // thread 7 whole, oldest first, then thread 8
    let ids: Vec<i64> = events
        .iter()
        .map(|event| event.split(':').nth(1).unwrap().parse().unwrap())
        .collect();
    assert_eq!(ids[..250], (0..250).collect::<Vec<i64>>()[..]);
    assert_eq!(ids[250..], [1000, 1001, 1002]);
    // importDone with the last
    assert_eq!(ops.last().unwrap()["importDone"], true);
    assert!(ops[..ops.len() - 1].iter().all(|op| op.get("importDone").is_none()));
    assert!(store.read().import.is_none());
    // a live text of a thread it reached goes after it
    queue::live(&ctx, &sms(2001, NOW, 8, "+15550002222", "after"));
    assert_eq!(host.ops_of(SIM_IN).len(), ops.len() + 1);
}

#[test]
fn an_import_with_nothing_to_post_says_so_with_a_check_in() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.answer(
        "/qapps/simBridge",
        200,
        &json!({ "chatBridgeId": "B1", "importDone": true }),
    );
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    assert_eq!(import::start(&ctx), Ok(0));
    queue::pump(&ctx);
    let check_ins = host.posts_to("/qapps/simBridge");
    assert_eq!(check_ins.len(), 1);
    assert!(check_ins[0].contains(&("importDone".to_string(), "true".to_string())));
    assert!(check_ins[0]
        .iter()
        .any(|(name, value)| name == "lines" && value.contains(OWN)));
    assert!(store.read().import.is_none());
}

/// The server's outbox listing delivery 31 to a number, as `simOutbox` answers.
fn outbox_of_31(host: &FakeHost) {
    host.answer(
        "/qapps/simOutbox",
        200,
        &json!({ "chatBridgeId": "B1", "deliveryList": [{ "chatBridgeDeliveryId": "31", "externalRoomId": "+15550001111",
            "numbers": ["+15550001111"], "subId": 1, "text": "from the desktop", "files": [] }] }),
    );
}

#[test]
fn a_delivery_is_sent_once_and_its_row_never_comes_back() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    outbox_of_31(&host);
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    assert!(!send::take(&ctx));
    assert_eq!(phone.texts.lock().unwrap().len(), 1);
    assert_eq!(phone.texts.lock().unwrap()[0].number, "+15550001111");
    // marked sending: the next take, before the sent intent, sends nothing
    assert!(store.read().sending.contains_key("d:31"));
    send::take(&ctx);
    assert_eq!(phone.texts.lock().unwrap().len(), 1);
    // the sent intent: answered sent with its row
    assert_eq!(
        send::sent_part(&ctx, "d:31", 1, true, -1),
        json!({ "done": true, "ok": true, "known": true })
    );
    let answers = host.ops_of(SIM_SENT);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["status"], "sent");
    assert_eq!(answers[0]["chatBridgeDeliveryId"], "31");
    assert_eq!(answers[0]["externalEventId"], format!("s:100:{NOW}"));
    // the server lists it again before the answer reached it: not sent again
    send::take(&ctx);
    assert_eq!(phone.texts.lock().unwrap().len(), 1);
    // its provider row, set sent, is never the phone's text for the server
    let mut row = sms(100, NOW, 7, "+15550001111", "from the desktop");
    row.outgoing = true;
    row.status = "sent".to_string();
    queue::live(&ctx, &row);
    assert!(store.read().queue.is_empty());
    assert!(host.ops_of(SIM_IN).is_empty());
    // its delivery report, once
    send::delivered(&ctx, "d:31", true);
    send::delivered(&ctx, "d:31", true);
    assert_eq!(
        host.ops_of(SIM_SENT)
            .iter()
            .filter(|op| op["status"] == "delivered")
            .count(),
        1
    );
}

#[test]
fn a_send_cut_off_by_a_restart_is_uncertain_and_never_sent_again() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    outbox_of_31(&host);
    let phone = FakePhone::default();
    {
        let store = synced(&dir);
        let ctx = ctx(&host, &phone, &store, "first");
        send::take(&ctx);
        assert_eq!(phone.texts.lock().unwrap().len(), 1);
    }
    // the process died before the sent intent
    let store = Store::open(&dir);
    let ctx = ctx(&host, &phone, &store, "second");
    send::on_start(&ctx);
    let answers = host.ops_of(SIM_SENT);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["status"], "uncertain");
    send::take(&ctx);
    assert_eq!(
        phone.texts.lock().unwrap().len(),
        1,
        "an uncertain send is never sent again"
    );
    // a send of this process is not cut off by a second start of it
    send::on_start(&ctx);
    assert_eq!(host.ops_of(SIM_SENT).len(), 1);
}

#[test]
fn a_multipart_text_is_sent_when_each_part_is_and_failed_with_the_first_code() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    let long = "word ".repeat(70);
    let job = send::Job {
        tag: "d:40".to_string(),
        numbers: vec!["+15550001111".to_string()],
        text: long,
        ..send::Job::default()
    };
    assert!(send::send_marked(&ctx, &job, Some("40")).is_ok());
    assert_eq!(send::sent_part(&ctx, "d:40", 3, true, -1)["done"], false);
    assert_eq!(send::sent_part(&ctx, "d:40", 3, false, 4)["done"], false);
    assert_eq!(
        send::sent_part(&ctx, "d:40", 3, true, -1),
        json!({ "done": true, "ok": false, "known": true })
    );
    let answer = &host.ops_of(SIM_SENT)[0];
    assert_eq!(
        (answer["status"].clone(), answer["errorCode"].clone()),
        (json!("failed"), json!("4"))
    );
}

#[test]
fn a_group_or_a_picture_goes_as_an_mms_within_the_carriers_limits() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let phone = FakePhone {
        config: MmsConfig {
            max_message_size: 64 * 1024,
            recipient_limit: 3,
            sms_to_mms_text_threshold: 4,
            notify_wap_mmsc: true,
        },
        ..FakePhone::default()
    };
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    let group = send::Job {
        tag: "l:1".to_string(),
        numbers: vec!["+15550001111".to_string(), "x:72345".to_string()],
        text: "dinner?".to_string(),
        ..send::Job::default()
    };
    let started = send::send_out(&ctx, &group).unwrap();
    assert_eq!(started.kind, "mms");
    let sent = phone.mms.lock().unwrap()[0].clone();
    assert_eq!(sent.numbers, ["+15550001111", "72345"]);
    let pdu_bytes = std::fs::read(&sent.pdu_file).unwrap();
    let Ok(pdu::Pdu::SendReq(message)) = pdu::decode(&pdu_bytes) else {
        panic!("not an m-send-req");
    };
    assert_eq!(message.headers.to, ["+15550001111", "72345"]);
    assert_eq!(message.text(), "dinner?");
    // a picture over its share is scaled; another file over it is refused
    let picture = send::Job {
        tag: "l:2".to_string(),
        numbers: vec!["+15550001111".to_string()],
        files: vec![("image/png".to_string(), "big.png".to_string(), vec![7u8; 200_000])],
        ..send::Job::default()
    };
    send::send_out(&ctx, &picture).unwrap();
    let scaled = phone.mms.lock().unwrap()[1].clone();
    assert_eq!(scaled.parts[0].content_type, "image/jpeg");
    assert!(std::fs::metadata(&scaled.parts[0].file).unwrap().len() < 64 * 1024);
    let video = send::Job {
        files: vec![("video/mp4".to_string(), "v.mp4".to_string(), vec![0u8; 200_000])],
        ..picture.clone()
    };
    assert_eq!(send::send_out(&ctx, &video).unwrap_err(), "mediaTooLarge");
    // more people than the carrier takes; a named sender takes no reply; a long text is an MMS
    let crowd = send::Job {
        numbers: (0..4).map(|at| format!("+1555000111{at}")).collect(),
        text: "hi".to_string(),
        ..group.clone()
    };
    assert_eq!(send::send_out(&ctx, &crowd).unwrap_err(), "tooManyRecipients");
    let named = send::Job {
        numbers: vec!["x:amazon".to_string()],
        ..group.clone()
    };
    assert_eq!(send::send_out(&ctx, &named).unwrap_err(), "noReply");
    let long = send::Job {
        numbers: vec!["+15550001111".to_string()],
        text: "a".repeat(800),
        ..group
    };
    assert_eq!(send::send_out(&ctx, &long).unwrap().kind, "mms");
    assert_eq!(send::sms_parts(&"a".repeat(160)), 1);
    assert_eq!(send::sms_parts(&"a".repeat(161)), 2);
    assert_eq!(send::sms_parts(&"\u{e9}".repeat(70)), 1);
    assert_eq!(send::sms_parts(&"\u{e9}".repeat(71)), 2);
}

#[test]
fn a_refused_delivery_is_answered_failed_and_an_mms_receipt_finds_its_send() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.answer(
        "/qapps/simOutbox",
        200,
        &json!({ "deliveryList": [{ "chatBridgeDeliveryId": 32, "numbers": ["x:amazon"], "text": "no", "files": [] }] }),
    );
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    send::take(&ctx);
    let answer = &host.ops_of(SIM_SENT)[0];
    assert_eq!(
        (answer["status"].clone(), answer["errorCode"].clone()),
        (json!("failed"), json!("noReply"))
    );
    // an MMS send's m-send-conf keeps its Message-ID; its m-delivery-ind is the delivery's receipt
    let job = send::Job {
        tag: "d:33".to_string(),
        numbers: vec!["+15550001111".to_string(), "+15550002222".to_string()],
        text: "all".to_string(),
        ..send::Job::default()
    };
    send::send_marked(&ctx, &job, Some("33")).unwrap();
    let mut conf = vec![0x8C, 0x81, 0x98, b'T', 0, 0x8D, 0x92, 0x92, 0x80, 0x8B];
    conf.extend(b"mid-1\0");
    let answered = send::mms_sent(&ctx, "d:33", true, -1, Some(&conf));
    assert_eq!(
        (answered["ok"].clone(), answered["messageId"].clone()),
        (json!(true), json!("mid-1"))
    );
    assert_eq!(send::tag_of_message(&ctx, "mid-1").as_deref(), Some("d:33"));
    let sent = host
        .ops_of(SIM_SENT)
        .into_iter()
        .find(|op| op["chatBridgeDeliveryId"] == "33")
        .unwrap();
    assert_eq!(sent["externalEventId"], format!("m:500:{NOW}"));
}

#[test]
fn the_pages_threads_messages_and_send_have_their_shapes() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let mut phone = FakePhone {
        threads: vec![
            ThreadInfo {
                thread_id: 7,
                recipients: vec![addr("+15550001111")],
                snippet: "hi".to_string(),
                date: NOW,
                unread_count: 2,
                sub_id: Some(1),
                outgoing: false,
            },
            ThreadInfo {
                thread_id: 8,
                recipients: vec![addr("+15550001111"), addr("+15550002222"), addr(OWN)],
                ..ThreadInfo::default()
            },
        ],
        ..FakePhone::default()
    };
    let mut picture = sms(3, NOW, 7, "+15550001111", "look");
    picture.kind = "mms".to_string();
    picture.parts = vec![
        PartRef {
            part_id: 1,
            content_type: "image/png".to_string(),
            name: "a.png".to_string(),
            size: 3,
        },
        PartRef {
            part_id: 2,
            content_type: "image/jpeg".to_string(),
            name: "huge.jpg".to_string(),
            size: 5_000_000,
        },
    ];
    phone.parts.insert(1, vec![1, 2, 3]);
    phone.rows.insert(
        7,
        (
            vec![addr("+15550001111")],
            vec![sms(2, NOW - 5, 7, "+15550001111", "hi"), picture],
        ),
    );
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    let listed = entry::threads_in(&ctx, &json!({ "limit": 200 })).unwrap();
    assert_eq!(
        listed["threads"][0],
        json!({ "threadId": 7, "key": "+15550001111", "numbers": ["+15550001111"], "snippet": "hi", "date": NOW,
            "unreadCount": 2, "subId": 1, "outgoing": false, "blocked": false })
    );
    assert_eq!(listed["threads"][1]["key"], "g:0e6a7e662ea405b9a42edd35a0841a99");
    assert_eq!(listed["threads"][1]["numbers"], json!(["+15550001111", "+15550002222"]));
    let page = entry::thread_in(&ctx, &json!({ "threadId": "sim:7", "limit": 50 })).unwrap();
    assert_eq!(page["more"], false);
    let messages = page["messages"].as_array().unwrap();
    assert_eq!(messages[0]["id"], "s:2");
    assert_eq!(messages[0]["sender"], "+15550001111");
    assert_eq!(messages[0]["status"], "received");
    assert_eq!(messages[1]["files"][0]["dataUrl"], "data:image/png;base64,AQID");
    assert_eq!(messages[1]["files"][1]["dataUrl"], Value::Null);
    assert!(entry::thread_in(&ctx, &json!({})).is_err());
    // to the page a refusal is an answer
    assert_eq!(
        entry::refused(entry::thread_in(&ctx, &json!({}))).unwrap()["reasonCode"],
        "noThread"
    );
    let sent = entry::send_in(
        &ctx,
        &json!({ "threadId": null, "numbers": ["+15550001111"], "text": "yo" }),
    );
    assert_eq!(sent, json!({ "id": "l:1", "threadId": 7 }));
    assert_eq!(
        entry::send_in(&ctx, &json!({ "numbers": [], "text": "yo" })),
        json!({ "reasonCode": "noNumber" })
    );
    assert_eq!(
        entry::send_in(&ctx, &json!({ "numbers": ["+15550001111"], "text": " " })),
        json!({ "reasonCode": "empty" })
    );
    assert!(host.told.lock().unwrap().iter().any(|what| what == "simChanged"));
}

#[test]
fn the_state_says_when_the_role_was_lost_and_a_blocked_sender_is_not_notified() {
    let dir = scratch();
    let mut host = FakeHost::new(dir.clone());
    host.blocked = vec!["+15550006666".to_string()];
    let held = FakePhone {
        held: true,
        ..FakePhone::default()
    };
    let store = Store::open(&dir);
    assert_eq!(store.read().install_id.len(), 32);
    assert_eq!(entry::state_of(&ctx(&host, &held, &store, "s"))["lost"], false);
    let lost = FakePhone::default();
    let state = entry::state_of(&ctx(&host, &lost, &store, "s"));
    assert_eq!(
        (state["held"].clone(), state["lost"].clone()),
        (json!(false), json!(true))
    );
    let ctx = ctx(&host, &lost, &store, "s");
    assert_eq!(
        entry::received_in(&ctx, &sms(1, NOW, 7, "+15550006666", "spam"))["notify"],
        false
    );
    assert_eq!(
        entry::received_in(&ctx, &sms(2, NOW, 9, "+15550001111", "hey"))["notify"],
        true
    );
    // an MMS announced and not fetched yet: its sender says whether it is, before its files are
    for (from, blocked) in [("+15550006666", true), ("+15550001111", false)] {
        let mut announced = sms(3, NOW, 7, from, "");
        announced.kind = "mms".to_string();
        announced.status = "downloading".to_string();
        assert_eq!(entry::received_in(&ctx, &announced)["blocked"], blocked, "{from}");
    }
    // the install id lasts across opens
    let id = store.read().install_id;
    assert_eq!(Store::open(&dir).read().install_id, id);
}

#[test]
fn the_sync_turns_on_with_a_check_in_and_the_import_and_off_with_the_queue_gone() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.answer(
        "/qapps/simBridge",
        200,
        &json!({ "chatBridgeId": "B1", "created": true, "importDone": false }),
    );
    host.answer("/qapps/simOutbox", 200, &json!({ "deliveryList": [] }));
    let mut phone = FakePhone {
        threads: vec![ThreadInfo {
            thread_id: 7,
            ..ThreadInfo::default()
        }],
        ..FakePhone::default()
    };
    phone.rows.insert(
        7,
        (vec![addr("+15550001111")], vec![sms(1, NOW, 7, "+15550001111", "a")]),
    );
    let store = Store::open(&dir);
    let ctx = ctx(&host, &phone, &store, "s");
    assert_eq!(
        entry::sync_set_in(&ctx, Some("other"), &json!({ "on": true }))["state"],
        "refused"
    );
    let on = entry::sync_set_in(&ctx, Some(ACCOUNT), &json!({ "on": true }));
    assert_eq!(on, json!({ "state": "on", "chatBridgeId": "B1", "importing": true }));
    assert_eq!(store.read().sync_account.as_deref(), Some(ACCOUNT));
    assert_eq!(host.ops_of(SIM_IN).len(), 1);
    assert!(phone.scheduled.lock().unwrap().contains(&(true, true)));
    let form = &host.posts_to("/qapps/simBridge")[0];
    assert!(form.contains(&("phoneName".to_string(), "Pixel".to_string())));
    let lines: Value = serde_json::from_str(&form.iter().find(|(name, _)| name == "lines").unwrap().1).unwrap();
    assert_eq!(
        lines,
        json!([{ "subId": 1, "number": OWN, "carrier": "Carrier", "countryIso": "us" }])
    );
    // off: nothing more goes
    host.answer("/qapps/simBridge", 200, &json!({ "chatBridgeId": "B1" }));
    let off = entry::sync_set_in(&ctx, None, &json!({ "on": false, "deleteRooms": true }));
    assert_eq!(off, json!({ "state": "off", "told": true }));
    assert!(host
        .posts_to("/qapps/simBridge")
        .last()
        .unwrap()
        .contains(&("deleteRooms".to_string(), "true".to_string())));
    assert_eq!(store.read().sync_account, None);
    // the server says the sync is off: unavailable
    host.answers.lock().unwrap().clear();
    host.answer("/qapps/simBridge", 200, &json!({ "reasonCode": "syncOff" }));
    assert_eq!(
        entry::sync_set_in(&ctx, Some(ACCOUNT), &json!({ "on": true }))["state"],
        "unavailable"
    );
}

#[test]
fn a_fetched_mms_is_handed_to_the_kotlin_as_its_parts() {
    let dir = scratch();
    let mut bytes = vec![0x8C, 0x84, 0x98, b'T', b'9', 0, 0x8D, 0x92, 0x8B];
    bytes.extend(b"mid-9\0");
    bytes.extend([0x89, 0x0E, 0x80]);
    bytes.extend(b"+15551234567\0");
    bytes.extend([0x84, 0xA3, 0x02]);
    // text/plain "hey", image/gif
    bytes.extend([0x01, 0x03, 0x83]);
    bytes.extend(b"hey");
    bytes.extend([0x01, 0x02, 0x9D, 0x47, 0x49]);
    let answer = entry::downloaded_into(&bytes, Some(&dir), 5);
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["from"], "+15551234567");
    assert_eq!(answer["text"], "hey");
    assert_eq!(answer["parts"][0]["text"], "hey");
    let file = answer["parts"][1]["file"].as_str().unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"GI");
    let same_moment = entry::downloaded_into(&bytes, Some(&dir), 5);
    assert_ne!(same_moment["parts"][1]["file"], answer["parts"][1]["file"]);
    let failed = [0x8C, 0x84, 0x98, b'T', 0, 0x8D, 0x92, 0x99, 0xC1];
    assert_eq!(entry::downloaded_into(&failed, Some(&dir), 6)["ok"], false);
    assert_eq!(entry::downloaded_into(&[1, 2, 3], Some(&dir), 7)["ok"], false);
    assert_eq!(notify_resp("T9", true)[..2], [0x8C, 0x83]);
    assert_eq!(acknowledge("T9")[..2], [0x8C, 0x85]);
}

#[test]
fn a_delivery_whose_mark_is_not_written_is_not_sent_and_waits_for_a_later_take() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    outbox_of_31(&host);
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    // the disk refuses the state file (a directory where its next copy is written)
    let blocker = dir.join("sim-sms").join("state.json.next");
    std::fs::create_dir_all(&blocker).unwrap();
    assert!(send::take(&ctx), "tried again later");
    assert!(phone.texts.lock().unwrap().is_empty(), "sent with no mark on the disk");
    assert!(store.read().sending.is_empty() && store.read().handled.is_empty());
    let page = send::Job {
        tag: "l:9".to_string(),
        numbers: vec!["+15550001111".to_string()],
        text: "hi".to_string(),
        ..send::Job::default()
    };
    assert_eq!(send::send_marked(&ctx, &page, None).unwrap_err(), send::NOT_KEPT);
    // the disk takes it again: the delivery goes, once
    std::fs::remove_dir(&blocker).unwrap();
    assert!(!send::take(&ctx));
    assert_eq!(phone.texts.lock().unwrap().len(), 1);
    assert!(Store::open(&dir).read().sending.contains_key("d:31"));
}

#[test]
fn an_item_the_server_would_refuse_is_left_out_alone_and_a_lost_date_is_now() {
    let store = synced(&scratch());
    let state = store.read();
    // a row of a restored backup with no date: kept, at the time it is seen
    let undated = sms(5, 0, 7, "+15550001111", "old");
    let pending = queue::pending_of(&undated, &undated.recipients, &state, NOW, true);
    assert_eq!(pending[0].item["originDate"], NOW);
    assert_eq!(pending[0].item["externalEventId"], "s:5:0");
    assert_eq!(queue::refusal(&pending[0]), None);
    // the server's rules, each alone
    let good = pending[0].clone();
    let refused = |change: &dyn Fn(&mut state::Pending)| {
        let mut bad = good.clone();
        change(&mut bad);
        queue::refusal(&bad)
    };
    assert_eq!(
        refused(&|bad| bad.item["externalUserId"] = json!("+15550002222")),
        Some("badSender")
    );
    assert_eq!(
        refused(&|bad| bad.item["externalUserId"] = json!("")),
        Some("badSender")
    );
    assert_eq!(
        refused(&|bad| bad.item["externalEventId"] = json!("s:5:")),
        Some("badEvent")
    );
    assert_eq!(refused(&|bad| bad.item["originDate"] = json!(0)), Some("badDate"));
    assert_eq!(
        refused(&|bad| bad.item["text"] = json!("x".repeat(65_537))),
        Some("malformed")
    );
    assert_eq!(refused(&|bad| bad.item["text"] = json!(" ")), Some("empty"));
    assert_eq!(
        refused(&|bad| bad.members = vec!["+15550001111".to_string(), "+15550002222".to_string()]),
        Some("badMembers")
    );
    let mut echo = good.clone();
    echo.item["ownerEcho"] = json!(true);
    echo.item["externalUserId"] = json!("");
    assert_eq!(queue::refusal(&echo), None);
    let mut group = good.clone();
    group.room = "g:0e6a7e662ea405b9a42edd35a0841a99".to_string();
    group.item["externalRoomId"] = json!(group.room);
    group.members = vec!["+15550001111".to_string(), "+15550002222".to_string()];
    assert_eq!(queue::refusal(&group), None);
    group.members.pop();
    assert_eq!(queue::refusal(&group), Some("badMembers"));
}

#[test]
fn an_operation_the_outbox_refuses_goes_again_one_text_at_a_time_so_only_the_bad_one_is_dropped() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.taken.store(usize::MAX / 2, Ordering::SeqCst);
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    let state = store.read();
    let mut queued = Vec::new();
    for at in 0..4 {
        queued.extend(queue::pending_of(
            &sms(at, NOW - 100 + at, 7, "+15550001111", "t"),
            &[addr("+15550001111")],
            &state,
            NOW,
            false,
        ));
    }
    store.with(|state| state.queue = queued);
    *host.refuse_event.lock().unwrap() = Some(format!("s:2:{}", NOW - 98));
    queue::pump(&ctx);
    let events: Vec<String> = host
        .ops_of(SIM_IN)
        .iter()
        .flat_map(|op| {
            op["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["externalEventId"].as_str().unwrap().to_string())
        })
        .collect();
    assert_eq!(
        events,
        [
            format!("s:0:{}", NOW - 100),
            format!("s:1:{}", NOW - 99),
            format!("s:3:{}", NOW - 97)
        ]
    );
    assert!(store.read().queue.is_empty());
}

#[test]
fn a_blocked_senders_thread_is_marked_and_each_message_names_its_sim() {
    let dir = scratch();
    let mut host = FakeHost::new(dir.clone());
    host.blocked = vec!["+15550006666".to_string()];
    let mut phone = FakePhone {
        threads: vec![
            ThreadInfo {
                thread_id: 7,
                recipients: vec![addr("+15550006666")],
                ..ThreadInfo::default()
            },
            ThreadInfo {
                thread_id: 8,
                recipients: vec![addr("+15550001111")],
                ..ThreadInfo::default()
            },
            // a group with a blocked number is not the blocked number's thread
            ThreadInfo {
                thread_id: 9,
                recipients: vec![addr("+15550006666"), addr("+15550001111")],
                ..ThreadInfo::default()
            },
        ],
        ..FakePhone::default()
    };
    let mut second = sms(2, NOW, 8, "+15550001111", "on the other SIM");
    second.sub_id = Some(2);
    phone.rows.insert(
        8,
        (
            vec![addr("+15550001111")],
            vec![sms(1, NOW - 5, 8, "+15550001111", "on the first SIM"), second],
        ),
    );
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s1");
    let listed = entry::threads_in(&ctx, &json!({})).unwrap();
    let blocked: Vec<(i64, bool)> = listed["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|thread| (thread["threadId"].as_i64().unwrap(), thread["blocked"] == true))
        .collect();
    assert_eq!(blocked, [(7, true), (8, false), (9, false)]);
    let page = entry::thread_in(&ctx, &json!({ "threadId": 8 })).unwrap();
    let subs: Vec<Value> = page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["subId"].clone())
        .collect();
    assert_eq!(subs, [json!(1), json!(2)]);
}

#[test]
fn a_number_typed_for_a_sim_that_reports_none_is_its_own_in_groups_and_the_check_in() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.answer(
        "/qapps/simBridge",
        200,
        &json!({ "chatBridgeId": "B1", "created": true, "importDone": true }),
    );
    host.answer("/qapps/simOutbox", 200, &json!({ "deliveryList": [] }));
    let phone = FakePhone {
        no_number: true,
        threads: vec![ThreadInfo {
            thread_id: 8,
            recipients: vec![addr("+15550001111"), addr("+15550002222"), addr(OWN)],
            ..ThreadInfo::default()
        }],
        ..FakePhone::default()
    };
    let store = Store::open(&dir);
    store.with(|state| state.lines = phone.lines());
    let ctx = ctx(&host, &phone, &store, "s");
    assert_eq!(
        entry::state_of(&ctx)["noNumber"],
        json!([1]),
        "asked for when the sync is turned on"
    );
    // no number: the user's own shows among the people
    assert_eq!(
        entry::threads_in(&ctx, &json!({})).unwrap()["threads"][0]["numbers"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    // what is no number is refused, and nothing is kept
    let bad = entry::sync_set_in(&ctx, Some(ACCOUNT), &json!({ "on": true, "numbers": { "1": "55" } }));
    assert_eq!(bad["state"], "refused");
    assert_eq!(store.read().sync_account, None);
    let on = entry::sync_set_in(
        &ctx,
        Some(ACCOUNT),
        &json!({ "on": true, "numbers": { "1": "(555) 000-9999" } }),
    );
    assert_eq!(on["state"], "on");
    assert_eq!(store.read().own_numbers(), [OWN]);
    // the check-in names it and says the phone has no push service
    let form = host.posts_to("/qapps/simBridge").last().unwrap().clone();
    let lines: Value = serde_json::from_str(&form.iter().find(|(name, _)| name == "lines").unwrap().1).unwrap();
    assert_eq!(lines[0]["number"], OWN);
    assert!(form.contains(&("pushService".to_string(), "false".to_string())));
    // a group leaves it out, and the SIMs read again keep it
    assert_eq!(
        entry::threads_in(&ctx, &json!({})).unwrap()["threads"][0]["numbers"],
        json!(["+15550001111", "+15550002222"])
    );
    entry::check_in(&ctx, ACCOUNT, None).unwrap();
    assert_eq!(store.read().lines[0].typed.as_deref(), Some(OWN));
    assert_eq!(entry::state_of(&ctx)["noNumber"], json!([]), "asked once");
    assert_eq!(store.read().own_number(Some(1)).as_deref(), Some(OWN));
}

#[test]
fn a_send_with_files_takes_them_from_the_store_and_goes_as_an_mms() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    host.files.lock().unwrap().insert("f-1".to_string(), vec![7u8; 1000]);
    let phone = FakePhone {
        config: MmsConfig {
            max_message_size: 300 * 1024,
            ..MmsConfig::default()
        },
        ..FakePhone::default()
    };
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s");
    let args = json!({ "threadId": 7, "numbers": ["+15550001111"], "text": "look", "subId": 1,
        "files": [{ "file": "f-1", "name": "dog.jpg", "contentType": "image/jpeg" }] });
    let files = entry::files_of(&ctx, Some(ACCOUNT), &args).unwrap();
    assert_eq!(
        files,
        [("image/jpeg".to_string(), "dog.jpg".to_string(), vec![7u8; 1000])]
    );
    // a refusal (no number) removes the store's copy: the page keeps its file and saves it again with its next try
    let refused = json!({ "numbers": [], "text": "look", "files": [{ "file": "f-1", "name": "dog.jpg", "contentType": "image/jpeg" }] });
    assert_eq!(
        entry::send_files(&ctx, Some(ACCOUNT), &refused),
        json!({ "reasonCode": "noNumber" })
    );
    assert!(!host.files.lock().unwrap().contains_key("f-1"));
    host.files.lock().unwrap().insert("f-1".to_string(), vec![7u8; 1000]);
    let sent = entry::send_files(&ctx, Some(ACCOUNT), &args);
    assert_eq!(sent["threadId"], 8);
    let mms = phone.mms.lock().unwrap().clone();
    assert_eq!(mms.len(), 1);
    assert_eq!(mms[0].sub_id, Some(1));
    assert_eq!(mms[0].parts[0].content_type, "image/jpeg");
    assert!(phone.texts.lock().unwrap().is_empty());
    // removed once sent: the same name again, a list too long or no account is noFile
    assert_eq!(entry::files_of(&ctx, Some(ACCOUNT), &args), Err("noFile".to_string()));
    let many = json!({ "files": vec![json!({ "file": "f-1" }); entry::FILES_MAX + 1] });
    assert_eq!(entry::files_of(&ctx, Some(ACCOUNT), &many), Err("noFile".to_string()));
    assert_eq!(entry::files_of(&ctx, None, &args), Err("noFile".to_string()));
    assert_eq!(entry::files_of(&ctx, None, &json!({ "text": "hi" })), Ok(Vec::new()));
    // a file over the carrier's limit that is no picture is refused
    host.files
        .lock()
        .unwrap()
        .insert("f-2".to_string(), vec![1u8; 400 * 1024]);
    let video = json!({ "numbers": ["+15550001111"], "text": "",
        "files": [{ "file": "f-2", "name": "a.mp4", "contentType": "video/mp4" }] });
    assert_eq!(
        entry::send_files(&ctx, Some(ACCOUNT), &video),
        json!({ "reasonCode": "mediaTooLarge" })
    );
    assert!(
        !host.files.lock().unwrap().contains_key("f-2"),
        "the store's copy goes after a refusal too"
    );
}

#[test]
fn an_mms_not_fetched_waits_on_mobile_data_when_asked_and_is_fetched_by_hand() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let phone = FakePhone {
        other_app: true,
        ..FakePhone::default()
    };
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s");
    // on by default
    assert_eq!(entry::state_of(&ctx)["mmsMobileData"], true);
    assert_eq!(
        entry::read_in(&ctx, &json!({ "mmsMobileData": false })).unwrap(),
        json!({ "mmsMobileData": false })
    );
    assert!(store.read().mms_held_on_mobile_data);
    let state = entry::state_of(&ctx);
    assert_eq!(state["mmsMobileData"], false);
    assert_eq!(state["otherAppInstalled"], true);
    // kept across a start
    assert!(Store::open(&dir).read().mms_held_on_mobile_data);
    // Download or Retry: the MMS of the thread fetched by hand
    assert_eq!(
        entry::read_in(&ctx, &json!({ "threadId": "sim:7", "download": "m:12" })).unwrap(),
        json!({ "download": "started" })
    );
    assert_eq!(*phone.downloads.lock().unwrap(), [(12, 7)]);
    assert!(entry::read_in(&ctx, &json!({ "threadId": 7, "download": "s:3" })).is_err());
    assert!(entry::read_in(&ctx, &json!({ "download": "m:12" })).is_err());
    assert!(phone.read.lock().unwrap().is_empty());
    // a notification not fetched is notified but goes to the server only once fetched
    let mut waiting = sms(5, NOW, 7, "+15550001111", "A picture message to download");
    waiting.kind = "mms".to_string();
    waiting.status = "notDownloaded".to_string();
    assert_eq!(entry::received_in(&ctx, &waiting)["notify"], true);
    assert!(store.read().queue.is_empty() && host.ops_of(SIM_IN).is_empty());
    let mut failed = waiting.clone();
    failed.status = "downloadFailed".to_string();
    entry::received_in(&ctx, &failed);
    assert!(host.ops_of(SIM_IN).is_empty());
    entry::received_in(&ctx, &sms(6, NOW, 7, "+15550001111", "a text"));
    assert_eq!(host.ops_of(SIM_IN).len(), 1);
}

#[test]
fn a_clear_from_the_server_reads_the_thread_of_its_room_up_to_its_date_and_settings_open_for_the_role() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let read_at = NOW - 60_000;
    let phone = FakePhone {
        threads: vec![
            ThreadInfo {
                thread_id: 7,
                recipients: vec![addr("+15550001111")],
                unread_count: 1,
                ..ThreadInfo::default()
            },
            ThreadInfo {
                thread_id: 8,
                recipients: vec![addr("+15550001111"), addr("+15550002222"), addr(OWN)],
                unread_count: 3,
                ..ThreadInfo::default()
            },
        ],
        ..FakePhone::default()
    };
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s");
    assert!(entry::clear_in(
        &ctx,
        &json!({ "simRoom": "g:0e6a7e662ea405b9a42edd35a0841a99", "simReadDate": read_at })
    ));
    assert!(entry::clear_in(
        &ctx,
        &json!({ "simRoom": "+15550001111", "simReadDate": read_at })
    ));
    // up to the newest text read there, never the whole thread: a newer text (a code) stays unread and notified
    assert_eq!(*phone.read_until.lock().unwrap(), [(8, read_at), (7, read_at)]);
    assert!(phone.read.lock().unwrap().is_empty());
    assert!(!entry::clear_in(
        &ctx,
        &json!({ "simRoom": "+15550003333", "simReadDate": read_at })
    ));
    assert!(!entry::clear_in(&ctx, &json!({ "chatRoomId": "R1" })));
    assert!(
        !entry::clear_in(&ctx, &json!({ "simRoom": "+15550001111" })),
        "no date: nothing read"
    );
    assert_eq!(phone.read_until.lock().unwrap().len(), 2);
    assert!(host.told.lock().unwrap().iter().any(|what| what == "simChanged"));
    // the last sign-out's Change: Android's default apps settings, with no role dialog
    assert_eq!(
        entry::role_request_in(&ctx, &json!({ "role": "sms", "settings": true })).unwrap(),
        json!({ "state": "settings" })
    );
    assert_eq!(phone.settings.load(Ordering::SeqCst), 1);
}
#[test]
fn a_picture_shared_into_a_compose_is_kept_by_its_id_and_sent_once() {
    let dir = scratch();
    let host = FakeHost::new(dir.clone());
    let phone = FakePhone::default();
    let store = synced(&dir);
    let ctx = ctx(&host, &phone, &store, "s");
    // the Kotlin's copy of a SEND's EXTRA_STREAM, outside the crate's directory
    let copied = dir.join("cache-copy");
    std::fs::write(&copied, [9u8; 64]).unwrap();
    let thumb = "data:image/jpeg;base64,AAAA";
    let payload = share::compose_in(
        &store,
        &json!({ "numbers": [], "text": "",
            "files": [{ "path": copied.to_string_lossy(), "name": "cat.jpg", "contentType": "image/jpeg", "thumb": thumb },
                { "path": dir.join("gone").to_string_lossy(), "name": "x.jpg", "contentType": "image/jpeg" }] }),
    );
    let ids = payload["files"].as_array().unwrap();
    assert_eq!(ids.len(), 1, "a file that is not there is left out: {payload}");
    assert!(!copied.exists(), "moved, not copied");
    let id = ids[0].as_str().unwrap();
    // the composer's preview: the picture's thumbnail and name
    assert_eq!(
        entry::thread_in(&ctx, &json!({ "shared": [id, "0123456789abcdef0123456789abcdef"] })).unwrap(),
        json!({ "shared": [{ "id": id, "name": "cat.jpg", "contentType": "image/jpeg", "thumb": thumb }] })
    );
    // a refused send leaves it; a send taken removes it
    let refused = json!({ "numbers": [], "text": "", "files": [{ "shared": id }] });
    assert_eq!(
        entry::send_files(&ctx, None, &refused),
        json!({ "reasonCode": "noNumber" })
    );
    let args = json!({ "numbers": ["+15550001111"], "text": "", "files": [{ "shared": id }] });
    // a second send of it while one goes (the composer shown again) is refused, and the first goes on
    assert!(share::claim(&[id.to_string()]));
    assert_eq!(entry::send_files(&ctx, None, &args), json!({ "reasonCode": "sending" }));
    // refused as `sending`, a picked file's store copy goes all the same, and the other send's hold stays
    host.files.lock().unwrap().insert("f-9".to_string(), vec![1u8; 10]);
    let with_store = json!({ "numbers": ["+15550001111"], "text": "",
        "files": [{ "shared": id }, { "file": "f-9", "name": "b.jpg", "contentType": "image/jpeg" }] });
    assert_eq!(
        entry::send_files(&ctx, Some(ACCOUNT), &with_store),
        json!({ "reasonCode": "sending" })
    );
    assert!(!host.files.lock().unwrap().contains_key("f-9"));
    assert!(!share::claim(&[id.to_string()]), "still held by the other send");
    share::release(&[id.to_string()]);
    let files = entry::files_of(&ctx, None, &args).unwrap();
    assert_eq!(
        files,
        [("image/jpeg".to_string(), "cat.jpg".to_string(), vec![9u8; 64])]
    );
    assert_eq!(entry::send_files(&ctx, None, &args)["threadId"], 8);
    assert_eq!(entry::files_of(&ctx, None, &args), Err("noFile".to_string()));
    let bad = json!({ "files": [{ "shared": "../state.json" }] });
    assert_eq!(entry::files_of(&ctx, None, &bad), Err("noFile".to_string()));
}

#[test]
fn the_shared_files_keep_within_their_cap_and_go_after_a_day() {
    let dir = scratch();
    let store = synced(&dir);
    let big = dir.join("big");
    std::fs::write(&big, vec![0u8; usize::try_from(share::SHARED_MAX_BYTES).unwrap() - 10]).unwrap();
    let small = dir.join("small");
    std::fs::write(&small, [1u8; 64]).unwrap();
    let payload = share::compose_in(
        &store,
        &json!({ "numbers": ["+15550001111"], "files": [{ "path": big.to_string_lossy() }, { "path": small.to_string_lossy() }] }),
    );
    assert_eq!(
        payload["files"].as_array().map(Vec::len),
        Some(1),
        "past the cap: left out"
    );
    assert!(small.exists(), "the one left out stays for the Kotlin to remove");
    // a later share makes room by removing the oldest
    let later = share::compose_in(
        &store,
        &json!({ "numbers": ["+15550001111"], "files": [{ "path": small.to_string_lossy() }] }),
    );
    assert_eq!(later["files"].as_array().map(Vec::len), Some(1), "room made: {later}");
    assert!(!small.exists());
    let first = payload["files"][0].as_str().unwrap();
    assert!(share::read(&store, first).is_none(), "the oldest removed");
    // a day old: swept
    let shared = dir.join("sim-sms").join("shared");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
    for entry in std::fs::read_dir(&shared).unwrap().flatten() {
        std::fs::File::options()
            .write(true)
            .open(entry.path())
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    share::sweep(&store);
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0);
}
