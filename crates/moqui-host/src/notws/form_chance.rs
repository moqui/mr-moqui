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

//! People at terminals and browsers fill in one form together, by chance, against the real room: the terminal's session and
//! the page's scripts are the real ones (testdata/form_chance.js). Every message, answer and moment of a lost connection comes when
//! chance has it. What a person types is a word nobody else types, so that after each run, when all is quiet, it can be told
//! that
//!
//! - all who fill the form in show the same;
//! - each word typed that nobody deleted, discarded or replaced is in the form or in the record;
//! - no word is there twice, and none that was deleted is back;
//! - no change went to the server as one's own that they did not make;
//! - nothing saved is undone by an older draft.
//!
//! A run is its seed: `CHANCE_FROM` and `CHANCE_SEEDS` say which and how many (`CHANCE_SECONDS` for how long at most), and
//! `CHANCE_WHO` who is there (`t` terminals, `b` browsers, `m` both; a few of each without it). With `CHANCE_STAYS=1` a page
//! whose save names no screen stays as it is, as after a background submit. With `CHANCE_LONG` one in so many texts typed is
//! a third of what a form shares, and in `CHANCE_BACK` of a hundred steps somebody outside takes a word out and puts it back.
//! `CHANCE_SCRIPTS` is the folder of the page's scripts, to compare those of another version. What is known to fail is in
//! plans/Remaining-Work.md. One that fails is made as short as it can be and told step by step.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use moqui_core::script::standalone::Standalone;
use moqui_core::watch::{read, Change, Credential, Focus, Form, Live, Origin, Part, Shared, SharedChange};
use moqui_tui::{
    Choice, ConfirmKind, Key, KeyPress, LinkCall, LinkError, Look, Mark, Overlay, Push, Reply, Request, ScreenLink,
    ScreenModel, Session, ShellInfo, TabAsk, TransitionOutcome, Watched, WATCH_TOPIC,
};
use tokio::sync::mpsc::Receiver;

use super::tests::Server;
use super::*;

const PATH: &str = "/apps/app/Task";
/// The form's fields: the long ones are of words, of the others each value is one that is typed once.
const FIELDS: [(&str, &str); 5] = [
    ("note", "long"),
    ("memo", "long"),
    ("name", "text"),
    ("day", "date YYYY-MM-DD"),
    ("pick", "choice"),
];
const LONGS: [&str; 2] = ["note", "memo"];

type Row = BTreeMap<String, String>;

/// Small random numbers from a seed.
struct Chance(u64);

impl Chance {
    fn of(seed: u64) -> Self {
        Self(seed.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d)
    }

    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 11) % most.max(1) as u64).unwrap()
    }

    fn one_in(&mut self, many: usize) -> bool {
        self.below(many) == 0
    }
}

/// The words of a text: a letter and digits, and of a very long one a tail.
fn words(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, ch) in text.char_indices().chain([(text.len(), ' ')]) {
        let begins = ch.is_ascii_lowercase() && ch != 'z';
        if let Some(from) = start.filter(|_| begins || !ch.is_ascii_alphanumeric()) {
            found.push(&text[from..at]);
            start = None;
        }
        if begins {
            start = Some(at);
        }
    }
    found
}

/// A value as the record has it: the empty places of a mask are nothing.
fn plain(value: &str) -> String {
    let any = value.chars().any(char::is_alphanumeric);
    if any { value } else { "" }.to_string()
}

fn shown_as(value: &Json) -> String {
    plain(value.as_str().unwrap_or_default())
}

/// A text without the long tails.
fn short(text: &str) -> String {
    let mut out = String::new();
    let mut tail = 0;
    for ch in text.chars() {
        tail = if ch == 'z' { tail + 1 } else { 0 };
        if tail < 4 {
            out.push(ch);
        }
    }
    out
}

/// A message without what is the same in all.
fn bare(message: &Json) -> String {
    let mut message = message.clone();
    if let Some(all) = message.as_object_mut() {
        if all.get("form").is_some_and(|form| form == "joined") {
            all.remove("fields");
        }
        for name in ["tab", "key", "peers", "kinds", "mark", "by", "join"] {
            all.remove(name);
        }
    }
    short(&message.to_string())
}

/// The frame as it is on the wire, its first name the first.
fn in_order(frame: &Json) -> String {
    let mut text = format!("{{\"form\":{}", frame["form"]);
    for (name, value) in frame.as_object().unwrap().iter().filter(|(name, _)| *name != "form") {
        write!(text, ",{}:{value}", json!(name)).unwrap();
    }
    text.push('}');
    text
}

/// The server the screens are read from and saved at.
struct Link {
    row: Mutex<Row>,
    about: String,
    /// What came with a save, and whether it is to be refused.
    posted: Mutex<Option<Row>>,
    refuse: Mutex<bool>,
    /// A save answers with the screen, which is then read again.
    goes_on: bool,
}

impl Link {
    fn row(&self) -> Row {
        lock(&self.row).clone()
    }

    fn text(&self) -> String {
        let row = self.row();
        let field = |name: &str, kind: &str, more: Json| {
            let mut w = json!({ "kind": kind, "value": row[name] });
            for (key, value) in more.as_object().into_iter().flatten() {
                w[key] = value.clone();
            }
            json!({ "t": "field", "id": format!("F.{name}"), "name": name, "title": name, "w": w })
        };
        json!({ "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Task"], "title": "Task" }, "c": [
            { "t": "form", "id": "F", "name": "F", "transitionUrl": "/apps/app/Task/update", "writes": true, "coEdit": self.about, "c": [
                field("note", "textArea", json!({ "editorType": "md" })), field("memo", "textArea", json!({})), field("name", "textLine", json!({})),
                field("day", "dateTime", json!({ "type": "date", "format": "yyyy-MM-dd" })),
                field("pick", "dropDown", json!({ "optionsUrl": "/picks", "serverSearch": true, "allowEmpty": true, "options": [{ "value": "P0", "label": "P0" }] })),
                { "t": "field", "id": "F.save", "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }] },
            { "t": "link", "id": "Next", "text": "Next", "url": "/apps/app/Other" }] })
        .to_string()
    }
}

/// The fields of the form in what a client sends.
fn of_form(fields: &BTreeMap<String, String>) -> Row {
    let mut posted = fields.clone();
    posted.retain(|name, _| FIELDS.iter().any(|(field, _)| field == name));
    let masked = posted.iter_mut().filter(|(name, _)| !LONGS.contains(&name.as_str()));
    masked.for_each(|(_, value)| *value = plain(value));
    posted
}

impl ScreenLink for Link {
    fn level(&self, _path: &str, _parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let text = self.text();
        let mut model = ScreenModel::from_json(&text).map_err(LinkError::Model)?;
        model.watched = Some(Box::new(Watched {
            mark: Mark::Watched,
            look: Look::of(&text),
        }));
        Ok(model)
    }

    fn transition(
        &self,
        _url: &str,
        _method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        *lock(&self.posted) = Some(of_form(fields));
        let mut outcome = TransitionOutcome::saved("Saved");
        if *lock(&self.refuse) {
            outcome = TransitionOutcome::invalid(Vec::new());
            outcome.messages.errors.push("Refused".to_string());
        } else if self.goes_on {
            outcome.screen_url = PATH.to_string();
        }
        Ok(outcome)
    }

    fn json(&self, _: &str, _: &str, _: &BTreeMap<String, String>) -> Result<Json, LinkError> {
        Ok(json!({ "recordList": [] }))
    }

    fn options(&self, _url: &str, parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        let found = parameters.get("term").filter(|term| term.starts_with('P'));
        let found = found.map(|term| Choice {
            value: term.clone(),
            label: term.clone(),
        });
        Ok(found.into_iter().collect())
    }

    fn shell(&self, _path: &str) -> Result<ShellInfo, LinkError> {
        Ok(ShellInfo {
            entity_watch: Some(true),
            ..ShellInfo::default()
        })
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        if tab.check {
            return Reply::Looked(Ok(Watched {
                mark: Mark::Watched,
                look: Look::of(&self.text()),
            }));
        }
        self.call(call)
    }
}

/// A request on its way to the server, then its answer on its way back.
enum Http {
    /// A page's save, with what it sent, and then whether it was saved.
    Save(Row, Option<bool>),
    /// A page reads its screen.
    Read(Option<Box<(Row, As)>>),
    Terminal(Box<Request>, Option<Box<(Reply, As)>>),
}

/// The record as it was after so many writes, and what the server knows of who read it then.
struct As {
    writes: usize,
    seen: read::Seen,
}

impl Http {
    fn is_served(&self) -> bool {
        match self {
            Self::Save(_, answer) => answer.is_some(),
            Self::Read(answer) => answer.is_some(),
            Self::Terminal(_, answer) => answer.is_some(),
        }
    }

    fn is_save(&self) -> bool {
        match self {
            Self::Save(..) => true,
            Self::Read(_) => false,
            Self::Terminal(request, _) => matches!(request.call, LinkCall::Transition { .. }),
        }
    }
}

enum Client {
    Terminal(Box<Session>),
    Page(usize),
}

/// What a person sees now.
#[derive(Clone, Debug, Default)]
struct Seen {
    fields: Row,
    notice: bool,
    /// The page is to be looked at again, though nothing was told.
    looks: bool,
    /// The fields asked about, with the user's text and the other's.
    asks: Vec<(String, String, String)>,
}

/// A save as it was sent.
struct Posted {
    row: Row,
    /// The words that were in the person's form until then.
    had: BTreeSet<String>,
    /// Its place among what became of each short field, of one who fills the form in with others.
    turns: BTreeMap<&'static str, usize>,
}

struct Person {
    letter: char,
    user: String,
    tab: String,
    client: Client,
    /// The socket, while there is a connection, and those the server does not know to be gone.
    socket: Option<(Arc<Slot>, Receiver<super::super::Push>)>,
    gone: Vec<u64>,
    inbox: VecDeque<Json>,
    outbox: VecDeque<String>,
    http: VecDeque<Http>,
    /// The part of the page, and the load of it, that the server knows of.
    part: (String, u64),
    open: bool,
    /// They fill the form in with the others, and are in the room as they know it.
    wanted: bool,
    joined: bool,
    seen: Seen,
    /// The writes to the record the page knows of, and whether one since was another's.
    looked: usize,
    behind: bool,
    /// The number of the join they sent last: an answer to an earlier one is not heard.
    join: Json,
    /// The drafts the person was in; of one that is gone they may bring back what they had.
    drafts: BTreeSet<String>,
    /// The words that were in the person's form.
    had: BTreeSet<String>,
    posted: Vec<Posted>,
    /// The longer texts they chose when they were asked.
    chosen: Vec<String>,
    /// What their form showed when they left.
    left_with: Vec<Row>,
    /// How often a terminal was told of a change: it looks less often then.
    news: u64,
    /// The screens a terminal read, and those it had when it looked last: a look at an older one is nothing.
    screens: usize,
    looks: usize,
    /// Which of their pages this is.
    visit: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// It is to be in the form or the record.
    Lives,
    /// It was deleted, and is not to come back.
    Gone,
    /// It may be there or not.
    Free,
}

struct Word {
    field: &'static str,
    by: usize,
    fate: Fate,
    /// Who deleted it.
    deleted: BTreeSet<usize>,
    /// The others had it from the record, and the one who typed it puts it there once more.
    twice: bool,
}

/// A value of a short field that someone set there.
struct Act {
    value: String,
    by: usize,
    dropped: bool,
    /// It was in the record.
    saved: bool,
}

/// What became of the values of a short field, in the order of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Turn {
    Set(String),
    /// By whom, on which of their pages, and whether they were in the room.
    Saved(String, usize, usize, bool),
    /// By one who fills the form in alone: it may stay, or not.
    Alone(String),
    /// The draft was gone: who comes back first brings theirs.
    Anew,
}

struct World<'a> {
    server: &'a Server,
    js: &'a Standalone,
    link: Arc<Link>,
    key: u64,
    people: Vec<Person>,
    words: BTreeMap<String, Word>,
    acts: BTreeMap<&'static str, Vec<Act>>,
    turns: BTreeMap<&'static str, Vec<Turn>>,
    writes: usize,
    /// The record as it was after each.
    rows: Vec<Row>,
    clock: u64,
    count: usize,
    log: Vec<String>,
    faults: Vec<String>,
    /// One text in so many is a very long one, and in so many of a hundred steps somebody outside takes a word out and puts it back.
    long: usize,
    back: usize,
}

fn start_of_all() -> Row {
    [
        ("note", "x0000 x0001 x0002"),
        ("memo", ""),
        ("name", "x0003"),
        ("day", ""),
        ("pick", "P0"),
    ]
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .into()
}

impl<'a> World<'a> {
    fn new(server: &'a Server, js: &'a Standalone, key: u64, who: &[bool], goes_on: bool) -> Self {
        let row = start_of_all();
        let word = |word: &str| {
            let about = Word {
                field: "note",
                by: usize::MAX,
                fate: Fate::Lives,
                deleted: BTreeSet::new(),
                twice: false,
            };
            (word.to_string(), about)
        };
        let mut world = Self {
            server,
            js,
            key,
            people: Vec::new(),
            words: words(&row["note"]).into_iter().map(word).collect(),
            acts: BTreeMap::new(),
            turns: BTreeMap::new(),
            writes: 0,
            rows: vec![row.clone()],
            clock: 1_700_000_000_000,
            count: 0,
            log: Vec::new(),
            faults: Vec::new(),
            long: usize::try_from(number("CHANCE_LONG", 300)).unwrap(),
            back: usize::try_from(number("CHANCE_BACK", 0)).unwrap(),
            link: Arc::new(Link {
                about: format!("{} test.Thing T1", form_text(key)),
                row: Mutex::new(row),
                posted: Mutex::default(),
                refuse: Mutex::default(),
                goes_on,
            }),
        };
        for (at, terminal) in who.iter().enumerate() {
            world.arrive(at, *terminal);
        }
        world
    }

    fn call(&self, name: &str, no: usize, what: &Json) -> Json {
        let text = self.js.text(&format!("call({}, {no}, {what})", json!(name)));
        let text = text.unwrap_or_else(|err| panic!("{err}\n{}", self.log.join("\n")));
        serde_json::from_str(&text).unwrap()
    }

    /// Have the person's page, which is one, do something.
    fn page(&self, at: usize, op: &str, what: &Json) -> Json {
        let Client::Page(no) = self.people[at].client else {
            return Json::Null;
        };
        self.call("time", no, &json!(self.clock));
        self.call("op", no, &json!({ "op": op, "what": what }))
    }

    fn say(&mut self, at: usize, what: &str) {
        self.log.push(format!("  {} {what}", self.people[at].letter));
    }

    fn fault(&mut self, what: String) {
        self.log.push(format!("  !! {what}"));
        self.faults.push(what);
    }

    // ---- the people ----

    /// The person opens the page, or the terminal's screen, in a tab of its own.
    fn arrive(&mut self, at: usize, terminal: bool) {
        let letter = char::from(b'a' + u8::try_from(at).unwrap());
        self.count += 1;
        // a page's number is of one run only as long as the page is there
        let no = self.count;
        let client = if terminal {
            let mut session = Session::start(PATH);
            session.set_frames(true);
            Client::Terminal(Box::new(session))
        } else {
            self.call("time", no, &json!(self.clock));
            self.call("open", no, &json!({ "about": self.link.about, "row": self.link.row() }));
            Client::Page(no)
        };
        let person = Person {
            letter,
            user: format!("user-{}-{letter}", self.key),
            tab: String::new(),
            client,
            socket: None,
            gone: Vec::new(),
            inbox: VecDeque::new(),
            outbox: VecDeque::new(),
            http: VecDeque::new(),
            part: (String::new(), 0),
            open: true,
            wanted: false,
            joined: false,
            seen: Seen::default(),
            looked: self.writes,
            behind: false,
            join: Json::Null,
            drafts: BTreeSet::new(),
            had: BTreeSet::new(),
            posted: Vec::new(),
            chosen: Vec::new(),
            left_with: Vec::new(),
            news: 0,
            screens: 0,
            looks: 0,
            visit: no,
        };
        if at < self.people.len() {
            self.people[at] = person;
        } else {
            self.people.push(person);
        }
        self.connect(at);
        self.look_at(at);
        while !self.people[at].http.is_empty() {
            self.serve(at, false);
            self.answer(at);
        }
        if let Client::Page(no) = self.people[at].client {
            let tab = self.call("shown", no, &json!({ "still": true }))["tab"].clone();
            self.people[at].tab = tab.as_str().unwrap().to_string();
            let read = self.as_now();
            self.read(at, read, ("s1".to_string(), 1));
        }
    }

    fn as_now(&self) -> As {
        let focus = Focus {
            entity: Arc::from("test.Thing"),
            id: Arc::from("T1"),
            key: self.key,
            viewers: true,
            read: true,
        };
        As {
            writes: self.writes,
            seen: self.server.facade.watches().seen_now(vec![(self.key, 1)], vec![focus]),
        }
    }

    /// The person has the screen as it was `read`. The server knows that the tab shows the form, and lets its user edit it.
    fn read(&mut self, at: usize, read: As, part: (String, u64)) {
        self.people[at].looked = read.writes;
        self.people[at].behind = read.writes < self.writes;
        let watches = self.server.facade.watches();
        self.people[at].part = part;
        // what one who left took out of their own form since goes with that form
        if !self.people[at].wanted {
            for word in self.words.values_mut().filter(|word| word.deleted.contains(&at)) {
                word.fate = Fate::Free;
            }
        }
        let (scope, load) = &self.people[at].part;
        let fields = FIELDS.iter().map(|(name, kind)| (Arc::from(*name), Arc::from(*kind)));
        let form = Form {
            key: self.key,
            record: self.key,
            entity: Arc::from("test.Thing"),
            id: Arc::from("T1"),
            fields: fields.collect(),
        };
        let part = Part {
            key: self.tab(at),
            credential: Credential::Session(Arc::from("session")),
            scope: Arc::from(scope.as_str()),
            load: *load,
        };
        watches.register(part, read.seen.with_forms(vec![Arc::new(form)]));
        self.show(at);
    }

    fn tab(&self, at: usize) -> TabKey {
        let person = &self.people[at];
        TabKey {
            user: Arc::from(person.user.as_str()),
            tab: Arc::from(person.tab.as_str()),
        }
    }

    fn show(&self, at: usize) {
        let person = &self.people[at];
        let Some((slot, _)) = &person.socket else { return };
        let live = Live {
            visible: true,
            scopes: vec![(Arc::from(person.part.0.as_str()), person.part.1)],
            up_to: person.part.1,
            ..Live::default()
        };
        let watches = self.server.facade.watches();
        let credential = Credential::Session(Arc::from("session"));
        watches.show(self.tab(at), credential, slot.id, live);
    }

    fn connect(&mut self, at: usize) {
        let (tx, rx) = tokio::sync::mpsc::channel(1024);
        let person = &mut self.people[at];
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: person.user.clone(),
            session_id: "session".into(),
            topics: Mutex::default(),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        super::super::register(&slot);
        person.socket = Some((slot, rx));
    }

    /// The connection is gone, with what was on its way.
    fn lose(&mut self, at: usize) {
        let person = &mut self.people[at];
        person.inbox.clear();
        person.outbox.clear();
        person.joined = false;
        if let Some((slot, _)) = person.socket.take() {
            person.gone.push(slot.id);
        }
        self.page(at, "down", &Json::Null);
    }

    /// The server knows of the connections that are gone.
    fn gone(&mut self, at: usize) {
        for id in std::mem::take(&mut self.people[at].gone) {
            super::super::unregister(id);
            socket_closed(&self.server.factory, id);
        }
        self.collect();
    }

    /// What the server sent is on its way to each.
    fn collect(&mut self) {
        for person in &mut self.people {
            if let Some((_, rx)) = &mut person.socket {
                while let Ok(push) = rx.try_recv() {
                    person.inbox.push_back(serde_json::from_str(&push.text).unwrap());
                }
            }
        }
    }

    /// Something happened at the person's: what they see now, and what goes out.
    fn look_at(&mut self, at: usize) {
        let mut posts = Vec::new();
        let person = &mut self.people[at];
        let (seen, frames) = if let Client::Terminal(session) = &mut person.client {
            session.on_time(Instant::now());
            for request in session.take_requests() {
                if let Some(tab) = &request.tab {
                    let parts: Vec<&str> = tab.header.split(';').collect();
                    person.tab = parts[0].to_string();
                    if tab.check {
                        person.looks = person.screens;
                    }
                }
                if let LinkCall::Transition { fields, .. } = &request.call {
                    posts.push(of_form(fields));
                }
                person.http.push_back(Http::Terminal(Box::new(request), None));
            }
            let value = |(name, _): &(&str, &str)| {
                let shown = session.buffer(&format!("F.{name}"));
                (name.to_string(), shown.to_string())
            };
            let asks = match session.top_overlay() {
                Some(Overlay::Confirm(confirm)) => match &confirm.kind {
                    ConfirmKind::Changed(field) => {
                        let name = field.key.trim_start_matches("F.").to_string();
                        vec![(name, field.mine.clone(), field.theirs.clone())]
                    }
                    other => panic!("{other:?}"),
                },
                _ => Vec::new(),
            };
            let seen = Seen {
                fields: FIELDS.iter().map(value).collect(),
                notice: session.changed_notice().is_some(),
                looks: false,
                asks,
            };
            (seen, session.take_frames())
        } else {
            self.page_seen(at)
        };
        for row in posts {
            self.posts(at, row);
        }
        for frame in frames.iter().filter(|frame| frame["form"] == "set") {
            self.is_own(at, frame);
        }
        let person = &mut self.people[at];
        for (_, text) in seen.fields.iter().filter(|(name, _)| LONGS.contains(&name.as_str())) {
            person.had.extend(words(text).into_iter().map(str::to_string));
        }
        let changed = seen.fields != person.seen.fields || seen.asks != person.seen.asks;
        person.seen = seen;
        for frame in frames.iter().filter(|frame| frame.get("form").is_some()) {
            if frame["form"] == "join" || frame["form"] == "leave" {
                person.joined = false;
            }
            if frame["form"] == "join" {
                person.join = frame["no"].clone();
            }
            // without a connection a page sends nothing, and a terminal's link drops it
            if person.socket.is_some() {
                person.outbox.push_back(in_order(frame));
            }
        }
        if changed {
            let fields = person.seen.fields.iter();
            let shows: Vec<String> = fields.map(|(name, value)| format!("{name}={}", short(value))).collect();
            let asks = &person.seen.asks;
            let asked = if asks.is_empty() {
                String::new()
            } else {
                short(&format!(" asked {asks:?}"))
            };
            let line = format!("  {}      {}{asked}", person.letter, shows.join(" | "));
            self.log.push(line);
        }
    }

    /// Whether the value of a short field that the person sends is the last they set there, or saved.
    fn is_own(&mut self, at: usize, message: &Json) {
        let Some((name, _)) = FIELDS[2..].iter().find(|(name, _)| message["field"] == *name) else {
            return;
        };
        let value = shown_as(&message["value"]);
        let acts = self.acts.get(name).map(Vec::as_slice).unwrap_or_default();
        let last = acts.iter().rev().find(|act| act.by == at && !act.dropped);
        let person = &self.people[at];
        let saved =
            person.posted.last().is_some_and(|posted| posted.row[*name] == value) || self.link.row()[*name] == value;
        let left_with = person.left_with.iter().any(|row| row[*name] == value);
        if !saved && !left_with && last.is_none_or(|act| act.value != value) {
            let letter = person.letter;
            self.fault(format!("{letter} sent {name} {value} as their own"));
        }
    }

    fn page_seen(&self, at: usize) -> (Seen, Vec<Json>) {
        let Client::Page(no) = self.people[at].client else {
            return Default::default();
        };
        let shown = self.call("shown", no, &Json::Null);
        assert_eq!(
            shown["lost"],
            json!([]),
            "what was typed has no field\n{}",
            self.log.join("\n")
        );
        let text = |value: &Json| value.as_str().unwrap_or_default().to_string();
        let fields = shown["fields"].as_object().unwrap().iter();
        let asks = shown["asks"].as_array().unwrap().iter();
        let asks = asks.map(|one| (text(&one["name"]), text(&one["mine"]), text(&one["theirs"])));
        let seen = Seen {
            fields: fields.map(|(name, value)| (name.clone(), text(value))).collect(),
            notice: shown["notice"] == true,
            looks: shown["looks"] == true,
            asks: asks.collect(),
        };
        (seen, shown["frames"].as_array().unwrap().clone())
    }

    /// The person's form was sent.
    fn posts(&mut self, at: usize, row: Row) {
        let person = &self.people[at];
        // of what others set, as far as the person heard
        let is_heard = |(name, _): &&(&'static str, &str)| {
            let on_way = |one: &Json| one["form"] == "joined" || (one["form"] == "set" && one["field"] == *name);
            person.joined && person.socket.is_some() && !person.inbox.iter().any(on_way)
        };
        let turns = |(name, _): &(&'static str, &str)| (*name, self.turns.get(name).map_or(0, Vec::len));
        let turns = FIELDS[2..].iter().filter(is_heard).map(turns).collect();
        let had = person.had.clone();
        self.people[at].posted.push(Posted { row, had, turns });
    }

    // ---- what is on its way ----

    /// The person's next message comes to the server.
    fn deliver_out(&mut self, at: usize) {
        let Some(text) = self.people[at].outbox.pop_front() else {
            return;
        };
        let Some(slot) = self.people[at].socket.as_ref().map(|(slot, _)| Arc::clone(slot)) else {
            return;
        };
        let message: Json = serde_json::from_str(&text).unwrap();
        let kind = message["form"].as_str().unwrap().to_string();
        let field = message["field"].as_str().unwrap_or_default().to_string();
        let mut before = self.kept();
        before.extend(self.draft());
        if kind == "record" || kind == "saved" {
            let shown = self.server.facade.watches().form_of(&self.tab(at), slot.id, self.key);
            let loads = shown.map(|shown| shown.current).unwrap_or_default();
            self.say(at, &format!("showed the record as it is with load {loads:?}"));
        }
        let taken = handle(&self.server.factory, &slot, &text);
        assert!(taken || text.len() > MAX_FRAME, "{}", short(&text));
        if kind != "focus" {
            self.say(at, &format!("-> {}", bare(&message)));
        }
        if kind == "set" && taken {
            let after = self.draft();
            self.judge(at, &field, &message, before.get(&field), after.get(&field));
        }
        self.collect();
    }

    /// Whether the change of a field that came from the person is one they made.
    fn judge(&mut self, at: usize, field: &str, message: &Json, before: Option<&String>, after: Option<&String>) {
        let Some((name, _)) = FIELDS.iter().find(|(name, _)| *name == field) else {
            return;
        };
        let person = &self.people[at];
        let posted: Vec<&String> = person
            .posted
            .iter()
            .filter_map(|posted| posted.row.get(*name))
            .collect();
        if !LONGS.contains(name) {
            let value = shown_as(&message["value"]);
            let acts = self.acts.get(name).map(Vec::as_slice).unwrap_or_default();
            // one they saved has its place where it was saved
            let last = acts.iter().rev().find(|act| act.by == at && !act.dropped);
            let saved = last.is_some_and(|act| act.value == value && act.saved);
            if after == Some(&value) {
                let turn = if saved { Turn::Alone(value) } else { Turn::Set(value) };
                self.turns.entry(name).or_default().push(turn);
            }
            return;
        }
        let from = message["line"][0][1].as_str().map(str::to_string);
        let Some(after) = after.filter(|after| Some(*after) != before) else {
            return;
        };
        let before = before.cloned().or(from).unwrap_or_default();
        let (was, is) = (words(&before), words(after));
        let mut wrong = Vec::new();
        for word in is.iter().filter(|word| !was.contains(word)) {
            let typed = self.words.get(*word).is_some_and(|word| word.by == at);
            let had = person.drafts.len() > 1 && person.had.contains(*word);
            let texts = posted
                .iter()
                .map(|text| text.as_str())
                .chain(person.chosen.iter().map(String::as_str));
            let texts = texts.chain(self.rows.iter().map(|row| row[*name].as_str()));
            if !typed && !had && !texts.into_iter().any(|text| words(text).contains(word)) {
                wrong.push(format!("{} put {word} in {field}, which is not theirs", person.letter));
            }
        }
        for word in was.iter().filter(|word| !is.contains(word)) {
            let about = self.words.get(*word);
            let deleted = about.is_none_or(|word| word.deleted.contains(&at) || word.fate != Fate::Lives);
            if !deleted && posted.is_empty() && person.chosen.is_empty() {
                wrong.push(format!(
                    "{} took {word} out of {field}, and did not delete it",
                    person.letter
                ));
            }
        }
        for one in wrong {
            self.fault(one);
        }
    }

    /// The next message from the server comes to the person.
    fn deliver_in(&mut self, at: usize) {
        let Some(message) = self.people[at].inbox.pop_front() else {
            return;
        };
        if message["form"] != "peers" {
            self.say(at, &format!("<- {}", bare(&message)));
        }
        let person = &mut self.people[at];
        if message["form"] == "joined" {
            let draft = message["draft"].as_str().unwrap_or_default().to_string();
            person.drafts.insert(draft);
            person.joined = person.wanted && message["join"] == person.join;
        } else if message["form"] == "left" {
            person.joined = false;
        }
        self.tell(at, message);
    }

    fn tell(&mut self, at: usize, message: Json) {
        if let Client::Terminal(session) = &mut self.people[at].client {
            session.on_push(&Push {
                topic: WATCH_TOPIC.to_string(),
                message,
                frame: true,
                ..Push::default()
            });
        } else {
            self.page(at, "hear", &message);
        }
        self.look_at(at);
    }

    /// Time passes at the person's.
    fn pass(&mut self, at: usize, millis: u64) {
        self.clock += millis;
        if let Client::Terminal(session) = &mut self.people[at].client {
            session.on_time(Instant::now() + Duration::from_millis(millis));
        }
        self.pages_pass();
        self.look_at(at);
    }

    /// The pages have one clock.
    fn pages_pass(&mut self) {
        for one in 0..self.people.len() {
            if self.people[one].open && matches!(self.people[one].client, Client::Page(_)) {
                self.page(one, "", &Json::Null);
                self.look_at(one);
            }
        }
    }

    /// The oldest request comes to the server, which answers it.
    fn serve(&mut self, at: usize, refuse: bool) {
        // what they said of a save before they asked for the screen came first
        let reads = self.people[at]
            .http
            .iter()
            .find(|http| !http.is_served())
            .is_some_and(|http| !http.is_save());
        let says = self.people[at]
            .outbox
            .iter()
            .rposition(|text| text.contains("\"form\":\"saved\"") || text.contains("\"saved\":"));
        for _ in 0..says.filter(|_| reads).map_or(0, |last| last + 1) {
            self.deliver_out(at);
        }
        let link = Arc::clone(&self.link);
        let read = self.as_now();
        let Some(http) = self.people[at].http.iter_mut().find(|http| !http.is_served()) else {
            return;
        };
        let mut posted = None;
        match http {
            Http::Save(row, answer) => {
                *answer = Some(!refuse);
                posted = Some(row.clone());
            }
            Http::Read(answer) => *answer = Some(Box::new((link.row(), read))),
            Http::Terminal(request, answer) => {
                *lock(&link.refuse) = refuse;
                let reply = match &request.tab {
                    Some(tab) => link.call_at(&request.call, tab),
                    None => link.call(&request.call),
                };
                *answer = Some(Box::new((reply, read)));
                posted = lock(&link.posted).take();
            }
        }
        if let Some(row) = posted {
            let how = if refuse {
                "'s save is refused:"
            } else {
                "'s save is made:"
            };
            self.say(at, &format!("{how} {}", short(&json!(row).to_string())));
            if !refuse {
                self.write(at, &row);
            }
        }
    }

    /// Somebody who has no page open saves the note without one of its words, and then with it again: when the others took that in,
    /// or before.
    fn puts_back(&mut self, chance: &mut Chance) {
        let all = self.link.row()["note"].clone();
        let mut left: Vec<&str> = all.split_whitespace().collect();
        if left.is_empty() {
            return;
        }
        let out = left.remove(chance.below(left.len()));
        let left = left.join(" ");
        self.saves_outside(&left);
        words(out).into_iter().for_each(|word| self.free(word));
        if chance.one_in(2) {
            self.quiet();
        }
        if self.link.row()["note"] != left {
            return;
        }
        self.saves_outside(&all);
        for word in words(out) {
            // who saves before they saw it again takes it out for good
            for person in &mut self.people {
                let note = person.seen.fields.get("note");
                if note.is_none_or(|note| !words(note).contains(&word)) {
                    person.had.remove(word);
                    for posted in &mut person.posted {
                        posted.had.remove(word);
                    }
                }
            }
            // one that somebody took out may be so in their form still
            if let Some(word) = self.words.get_mut(word).filter(|word| word.deleted.is_empty()) {
                word.fate = Fate::Lives;
            }
        }
    }

    fn saves_outside(&mut self, note: &str) {
        self.log
            .push(format!("  somebody outside saves the note: {}", short(note)));
        let mut row = self.link.row();
        row.insert("note".to_string(), note.to_string());
        self.stores(&row, Origin::default(), None);
    }

    /// The record is this, which the servers tell each other.
    fn stores(&mut self, row: &Row, origin: Origin, at: Option<usize>) {
        self.writes += 1;
        *lock(&self.link.row) = row.clone();
        self.rows.push(row.clone());
        let change = SharedChange {
            keys: vec![self.key],
            change: Arc::new(Change {
                origin,
                ..Change::default()
            }),
            ..SharedChange::default()
        };
        let shared = Shared {
            changes: vec![change],
            ..Shared::default()
        };
        self.server.facade.watches().receive(&self.server.facade, &shared);
        for (other, person) in self.people.iter_mut().enumerate() {
            person.behind = person.behind || Some(other) != at;
        }
    }

    /// The record is what the person saved.
    fn write(&mut self, at: usize, posted: &Row) {
        let before = self.link.row();
        let origin = Origin {
            user: Some(self.tab(at).user),
            tab: Some(self.tab(at).tab),
            ..Origin::default()
        };
        self.stores(posted, origin, Some(at));
        for (name, acts) in &mut self.acts {
            let own = acts.iter_mut().filter(|act| act.by == at && act.value == posted[*name]);
            own.for_each(|act| act.saved = true);
        }
        let person = &self.people[at];
        let sent = person.posted.iter().rev().find(|one| one.row == *posted);
        let had = sent.map(|one| one.had.clone()).unwrap_or_default();
        let (joined, visit) = (person.joined && person.socket.is_some(), person.visit);
        let places = sent.map(|one| one.turns.clone()).unwrap_or_default();
        for (name, _) in &FIELDS[2..] {
            if posted[*name] != before[*name] && !places.contains_key(name) {
                self.turns
                    .entry(name)
                    .or_default()
                    .push(Turn::Alone(posted[*name].clone()));
            }
        }
        for (name, place) in places {
            let turns = self.turns.entry(name).or_default();
            // one that was in the draft, or that the record had, has its place already
            if posted[name] == before[name] || turns.contains(&Turn::Set(posted[name].clone())) {
                continue;
            }
            turns.insert(place, Turn::Saved(posted[name].clone(), at, visit, joined));
            // the places of other saves on their way are those of what stood there
            for one in self.people.iter_mut().flat_map(|person| &mut person.posted) {
                if let Some(at) = one.turns.get_mut(name) {
                    *at += usize::from(*at > place);
                }
            }
        }
        // what one who left took out of their own form since is known to nobody when another saves over that
        let out: Vec<usize> = (0..self.people.len())
            .filter(|one| *one != at && !self.people[*one].wanted)
            .collect();
        for word in self
            .words
            .values_mut()
            .filter(|word| out.iter().any(|one| word.deleted.contains(one)))
        {
            word.fate = Fate::Free;
        }
        // who saves over what they never saw does not know it, nor does who fills the form in alone
        for name in LONGS {
            for word in words(&before[name]) {
                if !words(&posted[name]).contains(&word) && !(joined && had.contains(word)) {
                    self.free(word);
                }
            }
            for word in words(&posted[name]) {
                if self.words.get(word).is_some_and(|word| word.fate == Fate::Gone) {
                    self.free(word);
                }
            }
        }
    }

    fn free(&mut self, word: &str) {
        if let Some(word) = self.words.get_mut(word) {
            word.fate = Fate::Free;
        }
    }

    /// Which draft the server has.
    fn draft_id(&self) -> Option<String> {
        let held = rooms(&self.server.factory);
        let rooms = lock(&held.rooms);
        rooms.get(&self.key).map(|room| room.began.to_string())
    }

    /// The words in the draft, the forms that are open, and the record.
    fn somewhere(&self) -> BTreeSet<String> {
        let (row, draft) = (self.link.row(), self.draft());
        let open = self.people.iter().filter(|person| person.open);
        let texts = open.map(|person| &person.seen.fields).chain([&row, &draft]);
        let mut found = BTreeSet::new();
        for text in texts.flat_map(|fields| LONGS.iter().filter_map(|name| fields.get(*name))) {
            found.extend(words(text).into_iter().map(str::to_string));
        }
        found
    }

    /// The unsaved values of the draft.
    fn draft(&self) -> Row {
        let held = rooms(&self.server.factory);
        let held = lock(&held.rooms);
        let unsaved = held.get(&self.key).into_iter().flat_map(|room| room.draft.unsaved());
        unsaved
            .map(|(field, value, _)| (field.to_string(), shown_as(value)))
            .collect()
    }

    /// The values of the draft that were saved.
    fn kept(&self) -> Row {
        let held = rooms(&self.server.factory);
        let held = lock(&held.rooms);
        let of = |room: &Room| {
            let saved = room.draft.entries().filter(|(_, entry)| entry.value.is_none());
            let values = saved.filter_map(|(field, entry)| {
                Some((field.to_string(), shown_as(&json!(room.saved_value(field, entry)?))))
            });
            values.collect()
        };
        held.get(&self.key).map(of).unwrap_or_default()
    }

    /// The oldest answer comes to the person.
    fn answer(&mut self, at: usize) {
        let Some(place) = self.people[at].http.iter().position(Http::is_served) else {
            return;
        };
        match self.people[at].http.remove(place) {
            Some(Http::Save(_, Some(ok))) => {
                self.say(at, "hears of the save");
                self.page(
                    at,
                    "answered",
                    &json!({ "ok": ok, "screen": self.link.goes_on, "stays": number("CHANCE_STAYS", 0) > 0 }),
                );
                if ok && self.link.goes_on {
                    self.people[at].http.push_back(Http::Read(None));
                } else if ok && !self.people[at].behind && !self.people[at].seen.notice {
                    let passed = self.page(at, "mine", &json!(self.link.row()))["passed"] == true;
                    if !passed {
                        self.people[at].looked = self.writes;
                    }
                }
            }
            Some(Http::Read(Some(answer))) => {
                let (row, read) = *answer;
                self.say(at, "reads the screen");
                self.page(at, "read", &json!(row));
                let load = self.people[at].part.1 + 1;
                self.read(at, read, ("s1".to_string(), load));
            }
            Some(Http::Terminal(request, Some(answer))) => {
                let (reply, read) = *answer;
                let screen = matches!(&reply, Reply::Level(Ok(_)));
                let person = &mut self.people[at];
                person.screens += usize::from(screen);
                let is_read = screen || (matches!(&reply, Reply::Looked(Ok(_))) && person.looks == person.screens);
                if screen {
                    self.say(at, "reads the screen");
                } else if matches!(&reply, Reply::Transition(Ok(_))) {
                    self.say(at, "hears of the save");
                }
                let header = request.tab.as_ref().map(|tab| tab.header.clone()).unwrap_or_default();
                if let Client::Terminal(session) = &mut self.people[at].client {
                    session.on_reply(request.id, reply);
                }
                let mut parts = header.split(';').skip(2);
                let part = (
                    parts.next().unwrap_or_default().to_string(),
                    parts.next().unwrap_or_default(),
                );
                if let Ok(load) = part.1.parse() {
                    let looked = (self.people[at].looked, self.people[at].behind);
                    self.read(at, read, (part.0, load));
                    if !is_read {
                        (self.people[at].looked, self.people[at].behind) = looked;
                    }
                }
            }
            _ => {}
        }
        self.look_at(at);
    }

    // ---- what a person does ----

    fn types(&mut self, at: usize, field: &str, value: &str) {
        if let Client::Terminal(session) = &mut self.people[at].client {
            session.set_buffer(&format!("F.{field}"), value.to_string());
        } else {
            self.page(at, "type", &json!({ field: value }));
        }
        self.look_at(at);
    }

    /// Words are put in a longer text, or taken out of it, or both in one place.
    fn edits(&mut self, at: usize, name: &'static str, chance: &mut Chance, long: bool) {
        let text = self.people[at].seen.fields[name].clone();
        // words that were put in the place of one are together
        let there: Vec<&str> = text.split_whitespace().collect();
        // where they are in the text
        let mut place = 0;
        let mut ends = Vec::new();
        for word in &there {
            let start = text[place..].find(word).unwrap() + place;
            place = start + word.len();
            ends.push((start, place));
        }
        let (what, many) = (chance.below(10), 1 + chance.below(3));
        let mut from = chance.below(there.len() + 1);
        let mut out = 0;
        if what >= 6 && !there.is_empty() {
            from = from.min(there.len() - 1);
            out = many.min(there.len() - from);
        }
        let mut put = String::new();
        if what < 8 || out == 0 {
            // as long as any other, so none is a part of one
            put = format!("{}{:04}", self.people[at].letter, self.count);
            self.count += 1;
            if long {
                put.push_str(&"z".repeat(22_000));
            }
            let word = Word {
                field: name,
                by: at,
                fate: Fate::Lives,
                deleted: BTreeSet::new(),
                twice: false,
            };
            self.words.insert(put.clone(), word);
        }
        let new = if out > 0 {
            let (start, end) = (ends[from].0, ends[from + out - 1].1);
            let mut rest = &text[end..];
            if put.is_empty() {
                rest = rest.strip_prefix(' ').unwrap_or(rest);
            }
            format!("{}{put}{rest}", &text[..start])
        } else if from < there.len() {
            format!("{}{put} {}", &text[..ends[from].0], &text[ends[from].0..])
        } else if text.is_empty() {
            format!("{put} ")
        } else {
            format!("{text}{}{put}", if text.ends_with(' ') { "" } else { " " })
        };
        // of a draft that is gone the others may still have it, and nobody knows that it was taken out
        let drafts = &self.people[at].drafts;
        let is_known = drafts.is_empty() || self.draft_id().is_some_and(|draft| drafts.contains(&draft));
        for word in there.iter().skip(from).take(out).flat_map(|run| words(run)) {
            // a word that is taken out while a save with it is on its way comes back with that: who saved it has it as theirs
            // until they hear of both, and the others see it in the record
            let is_sent = |person: &Person| {
                let sent = |http: &Http| matches!(http, Http::Save(row, _) if words(&row[name]).contains(&word));
                let posted = |posted: &Posted| words(&posted.row[name]).contains(&word);
                person
                    .http
                    .iter()
                    .any(|http| http.is_save() && (sent(http) || person.posted.iter().any(posted)))
            };
            let is_known = is_known && !self.people.iter().any(is_sent);
            if let Some(word) = self.words.get_mut(word) {
                word.deleted.insert(at);
                if word.fate == Fate::Lives {
                    word.fate = if is_known { Fate::Gone } else { Fate::Free };
                }
            }
        }
        self.say(at, &format!("types in {name}: {}", short(&new)));
        self.types(at, name, &new);
        // who has their own again as the record is has nothing in it, and gets the others' when they join
        let person = &self.people[at];
        if !person.wanted && self.rows[person.looked][name] == new {
            for word in self.words.values_mut().filter(|word| word.deleted.contains(&at)) {
                word.fate = Fate::Free;
            }
        }
    }

    fn sets(&mut self, at: usize, name: &'static str) {
        let no = self.count;
        self.count += 1;
        let value = match name {
            "name" => format!("{}{no:04}", self.people[at].letter),
            "pick" => format!("P{no}"),
            _ => format!("{:04}-{:02}-{:02}", 2000 + no / 300, 1 + no % 12, 1 + no / 12 % 25),
        };
        self.say(at, &format!("sets {name}: {value}"));
        self.act(at, name, &value);
        self.types(at, name, &value);
    }

    fn act(&mut self, at: usize, name: &'static str, value: &str) {
        let act = Act {
            value: value.to_string(),
            by: at,
            dropped: false,
            saved: false,
        };
        self.acts.entry(name).or_default().push(act);
    }

    /// The person is asked whose value a field, or each of some, is to have.
    fn chooses(&mut self, at: usize, chance: &mut Chance) {
        let mut choices = serde_json::Map::new();
        for (field, own, theirs) in self.people[at].seen.asks.clone() {
            let Some((name, _)) = FIELDS.iter().find(|(name, _)| *name == field) else {
                panic!("{field}");
            };
            let mine = chance.one_in(2);
            let (kept, left) = if mine { (&own, &theirs) } else { (&theirs, &own) };
            let whose = if mine { "their own" } else { "the other's" };
            self.say(at, &format!("keeps {whose} {name}: {}", short(kept)));
            if LONGS.contains(name) {
                if !mine {
                    // what they had put with the others before is there still
                    for word in self.words.values_mut().filter(|word| word.deleted.contains(&at)) {
                        word.fate = Fate::Free;
                    }
                }
                let draft = self.draft().remove(*name).unwrap_or_default();
                for word in words(kept)
                    .into_iter()
                    .filter(|word| mine && draft.contains(*word) && !left.contains(*word))
                {
                    if let Some(word) = self.words.get_mut(word) {
                        word.twice = true;
                    }
                }
                self.people[at].chosen.push(kept.clone());
                let kept = words(kept);
                for word in words(left).into_iter().filter(|word| !kept.contains(word)) {
                    self.free(word);
                }
                for word in kept {
                    if self.words.get(word).is_some_and(|word| word.fate == Fate::Gone) {
                        self.free(word);
                    }
                }
            } else {
                self.drops(at, Some(name));
                self.act(at, name, &plain(kept));
                if !mine && self.draft().get(*name).is_some_and(|value| *value == plain(kept)) {
                    self.turns.entry(name).or_default().push(Turn::Set(plain(kept)));
                }
            }
            choices.insert(field, json!(if mine { "mine" } else { "theirs" }));
        }
        if let Client::Terminal(session) = &mut self.people[at].client {
            let mine = choices.values().any(|choice| choice == "mine");
            session.on_key(&KeyPress::plain(Key::Right));
            if mine {
                session.on_key(&KeyPress::plain(Key::Left));
            }
            session.on_key(&KeyPress::plain(Key::Enter));
        } else {
            self.page(at, "choose", &Json::Object(choices));
        }
        self.look_at(at);
    }

    /// The person gives up what they typed that is not with the others, or saved.
    fn drops(&mut self, at: usize, of: Option<&str>) {
        for (name, acts) in &mut self.acts {
            if of.is_none_or(|of| of == *name) {
                let own = acts.iter_mut().filter(|act| act.by == at);
                own.for_each(|act| act.dropped = true);
            }
        }
        if of.is_some() {
            return;
        }
        let (row, draft) = (self.link.row(), self.draft());
        for (text, word) in &mut self.words {
            let is_in = |fields: &Row| {
                fields
                    .get(word.field)
                    .is_some_and(|now| words(now).contains(&text.as_str()))
            };
            let there = if draft.contains_key(word.field) {
                is_in(&draft)
            } else {
                is_in(&row)
            };
            if (word.by == at && !there) || (word.deleted.contains(&at) && there) {
                word.fate = Fate::Free;
            }
        }
    }

    /// The draft is gone: what only it had is, and who deleted what is known by those who did.
    fn draft_is_gone(&mut self) {
        let there = self.somewhere();
        for (text, word) in &mut self.words {
            if there.contains(text) != (word.fate == Fate::Lives) {
                word.fate = Fate::Free;
            }
        }
        for (name, _) in &FIELDS[2..] {
            self.turns.entry(name).or_default().push(Turn::Anew);
        }
    }

    fn joins(&mut self, at: usize, join: bool) {
        self.say(at, if join { "joins" } else { "leaves" });
        self.people[at].wanted = join;
        if !join {
            // what the others put in their form is theirs from then on
            let shown = self.people[at].seen.fields.clone();
            self.people[at].left_with.push(shown);
            // what was taken out since they pressed Save is known to nobody else yet
            let saves = self.people[at].http.iter().filter(|http| http.is_save()).count();
            let posted = &self.people[at].posted;
            let on_way: Vec<_> = posted
                .iter()
                .rev()
                .take(saves)
                .flat_map(|one| one.row.values())
                .collect();
            for (text, word) in &mut self.words {
                if word.deleted.contains(&at) && on_way.iter().any(|value| value.contains(text.as_str())) {
                    word.fate = Fate::Free;
                }
            }
        }
        if let Client::Terminal(session) = &mut self.people[at].client {
            session.on_key(&KeyPress::with_alt(Key::Char('e')));
        } else {
            self.page(at, if join { "join" } else { "leave" }, &Json::Null);
        }
        self.look_at(at);
    }

    fn saves(&mut self, at: usize) {
        if self.people[at].http.iter().any(Http::is_save) {
            return;
        }
        self.say(at, "presses Save");
        if let Client::Terminal(session) = &mut self.people[at].client {
            session.focus_key("F.save");
            session.on_key(&KeyPress::plain(Key::Enter));
            // a screen that changed is read first
            if matches!(session.top_overlay(), Some(Overlay::Confirm(confirm)) if confirm.kind == ConfirmKind::Stale) {
                session.on_key(&KeyPress::plain(Key::Left));
                session.on_key(&KeyPress::plain(Key::Right));
                session.on_key(&KeyPress::plain(Key::Enter));
            }
        } else if let Some(post) = self.page(at, "save", &Json::Null)["post"].as_object() {
            let text = |value: &Json| value.as_str().unwrap_or_default().to_string();
            let row = of_form(&post.iter().map(|(name, value)| (name.clone(), text(value))).collect());
            self.posts(at, row.clone());
            self.people[at].http.push_back(Http::Save(row, None));
        }
        self.look_at(at);
    }

    /// The person is told that the record was changed.
    fn told_of_change(&mut self, at: usize) {
        let person = &self.people[at];
        let is_told = person.looked != self.writes && person.socket.is_some();
        if !is_told && !person.seen.looks {
            return;
        }
        let what = if is_told {
            "is told of the change"
        } else {
            "looks again"
        };
        self.say(at, what);
        let (row, read) = (self.link.row(), self.as_now());
        let person = &mut self.people[at];
        if let Client::Terminal(session) = &mut person.client {
            let (scope, load) = &person.part;
            let one = json!({ "scope": scope, "load": load, "changed": person.behind, "own": !person.behind, "lapsed": false,
                "documents": [], "records": [{ "entity": "test.Thing", "id": "T1", "by": "user" }] });
            session.on_push(&Push {
                topic: WATCH_TOPIC.to_string(),
                message: json!({ "watch": "news", "tab": person.tab, "number": self.count, "scopes": [one] }),
                frame: true,
                ..Push::default()
            });
            person.news += 1;
            let later = Duration::from_secs(61 * person.news);
            session.on_time(Instant::now() + later);
            self.look_at(at);
        } else {
            self.page(at, "look", &json!(row));
            let load = self.people[at].part.1 + 1;
            self.read(at, read, ("s1".to_string(), load));
            self.look_at(at);
        }
    }

    /// The changes the person was told of are put in their form.
    fn applies(&mut self, at: usize) {
        self.say(at, "reads the changes");
        if let Client::Terminal(session) = &mut self.people[at].client {
            session.on_key(&KeyPress::plain(Key::F(5)));
        } else {
            self.page(at, "apply", &Json::Null);
        }
        self.look_at(at);
    }

    /// The person closes the page. What they sent before is sent.
    fn closes(&mut self, at: usize) {
        self.say(at, "closes the page");
        while self.people[at]
            .http
            .iter()
            .any(|http| http.is_save() && !http.is_served())
        {
            self.serve(at, false);
        }
        self.people[at].http.clear();
        self.people[at].open = false;
        self.lose(at);
        self.gone(at);
        self.drops(at, None);
        if let Client::Page(no) = self.people[at].client {
            self.call("close", no, &Json::Null);
        }
        self.people[at].seen = Seen::default();
        // words that are nowhere went with the page
        let there = self.somewhere();
        for (text, word) in &mut self.words {
            if word.fate == Fate::Lives && !there.contains(text) {
                word.fate = Fate::Free;
            }
        }
    }

    fn step(&mut self, seed: u64) {
        let mut chance = Chance::of(seed);
        chance.below(7);
        let at = chance.below(self.people.len());
        self.clock += 10;
        self.pages_pass();
        if !self.people[at].open {
            if chance.one_in(3) {
                let terminal = matches!(self.people[at].client, Client::Terminal(_));
                self.say(at, "opens the page");
                self.arrive(at, terminal);
            }
            return;
        }
        let up = self.people[at].socket.is_some();
        let op = chance.below(100);
        if !self.people[at].seen.asks.is_empty() {
            // the question is over all else until it is answered
            match op {
                0..=21 => {
                    self.chooses(at, &mut chance);
                    return;
                }
                22..=67 | 79..=93 | 96..=98 => {}
                _ => return,
            }
        }
        if op >= 100 - self.back {
            self.puts_back(&mut chance);
            return;
        }
        match op {
            0..=15 => {
                let name = LONGS[usize::from(chance.one_in(4))];
                let long = chance.one_in(self.long);
                self.edits(at, name, &mut chance, long);
            }
            16..=21 => {
                let (name, _) = FIELDS[2 + chance.below(3)];
                self.sets(at, name);
            }
            22..=38 => (0..=chance.below(4)).for_each(|_| self.deliver_out(at)),
            39..=55 => (0..=chance.below(4)).for_each(|_| self.deliver_in(at)),
            56..=67 => {
                let millis = [250, 400, 1600, 5000, 25_000][chance.below(5)];
                self.say(at, &format!("waits {millis}"));
                self.pass(at, millis);
            }
            68..=74 => {
                let join = !self.people[at].wanted;
                if join || chance.one_in(3) {
                    self.joins(at, join);
                }
            }
            75..=78 => self.saves(at),
            79..=82 => self.serve(at, chance.one_in(8)),
            83..=87 => self.answer(at),
            88..=89 if up => {
                self.say(at, "loses the connection");
                // some of what was on its way came through
                let sent = chance.below(self.people[at].outbox.len() + 1);
                (0..sent).for_each(|_| self.deliver_out(at));
                let heard = chance.below(self.people[at].inbox.len() + 1);
                (0..heard).for_each(|_| self.deliver_in(at));
                self.lose(at);
                if chance.one_in(2) {
                    self.gone(at);
                }
            }
            88..=92 if !up => self.comes_back(at, chance.one_in(4)),
            90..=93 => self.told_of_change(at),
            94..=95 if self.people[at].seen.notice => self.applies(at),
            96 if chance.one_in(3) => self.closes(at),
            97 => self.lapses(),
            98 if chance.one_in(4) => self.restarts(),
            _ => {}
        }
    }

    /// There is a connection again. The server may know that the old one is gone only after that.
    fn comes_back(&mut self, at: usize, late: bool) {
        self.say(at, "is connected again");
        if !late {
            self.gone(at);
        }
        self.connect(at);
        self.show(at);
        if matches!(self.people[at].client, Client::Terminal(_)) {
            self.tell(at, json!({ "watch": "open" }));
        } else {
            self.page(at, "up", &Json::Null);
            self.look_at(at);
        }
        self.gone(at);
    }

    /// Nobody is in the room for a while, and the draft is gone.
    fn lapses(&mut self) {
        let held = rooms(&self.server.factory);
        let mut held = lock(&held.rooms);
        if held.get(&self.key).is_some_and(|room| !room.anyone()) {
            held.remove(&self.key);
            drop(held);
            self.log.push("  the draft lapses".to_string());
            self.draft_is_gone();
        }
    }

    fn restarts(&mut self) {
        self.log.push("  the server is started again".to_string());
        for at in 0..self.people.len() {
            if self.people[at].socket.is_some() {
                self.lose(at);
                self.look_at(at);
            }
            self.gone(at);
        }
        let held = rooms(&self.server.factory);
        let gone = lock(&held.rooms).remove(&self.key);
        if gone.is_some() {
            self.draft_is_gone();
        }
    }

    // ---- when all is done ----

    fn all(&self) -> Vec<usize> {
        (0..self.people.len()).filter(|at| self.people[*at].open).collect()
    }

    /// All that is on its way arrives, and everyone looks at what they are told.
    fn quiet(&mut self) {
        let mut chance = Chance::of(self.count as u64);
        for _ in 0..40 {
            let before = self.log.len();
            for at in self.all() {
                if self.people[at].socket.is_none() {
                    self.comes_back(at, false);
                }
                for _ in 0..3 {
                    while !self.people[at].seen.asks.is_empty() {
                        self.chooses(at, &mut chance);
                    }
                    while !self.people[at].outbox.is_empty() {
                        self.deliver_out(at);
                    }
                    while !self.people[at].inbox.is_empty() {
                        self.deliver_in(at);
                    }
                    while !self.people[at].http.is_empty() {
                        self.serve(at, false);
                        self.answer(at);
                    }
                    self.pass(at, 1600);
                }
                self.told_of_change(at);
                if self.people[at].seen.notice {
                    self.applies(at);
                }
            }
            if self.log.len() == before {
                // what waits longer, as one who asks again to be let in
                for at in self.all() {
                    // the times a terminal was told of a change it was later there than now
                    let later = 61_000 * (self.people[at].news + 1);
                    self.pass(at, later);
                }
                // a terminal looks again at times
                let looks = |http: &Http| matches!(http, Http::Terminal(request, _) if request.tab.as_ref().is_some_and(|tab| tab.check));
                let still = |person: &Person| {
                    !(person.http.iter().all(looks) && person.inbox.is_empty() && person.outbox.is_empty())
                };
                if self.log.len() == before && !self.people.iter().any(still) {
                    return;
                }
            }
        }
        self.fault("it is never quiet".to_string());
    }

    fn end(&mut self) {
        self.log.push("  -- all come to rest".to_string());
        // a text too long to share is taken out by who sees it
        let long: Vec<String> = self.words.keys().filter(|word| word.contains("zz")).cloned().collect();
        long.iter().for_each(|word| self.free(word));
        loop {
            let mut any = false;
            for at in self.all() {
                for name in LONGS {
                    let text = self.people[at].seen.fields[name].clone();
                    if text.contains("zz") {
                        let new = long.iter().fold(text, |text, word| text.replace(word, ""));
                        self.types(at, name, &new);
                        any = true;
                    }
                }
            }
            self.quiet();
            if !any || !self.faults.is_empty() {
                break;
            }
        }
        for at in self.all() {
            if !self.people[at].wanted {
                self.joins(at, true);
                self.quiet();
            }
        }
        self.quiet();
        if !self.all().is_empty() && self.faults.is_empty() {
            self.check();
            if self.faults.is_empty() {
                self.saved_by_all();
            }
        }
    }

    fn check(&mut self) {
        let all = self.all();
        for at in &all {
            if !self.people[*at].joined {
                self.fault(format!("{} is not in the room", self.people[*at].letter));
                return;
            }
        }
        let row = self.link.row();
        for (name, _) in FIELDS {
            let texts: Vec<String> = all
                .iter()
                .map(|at| plain(&self.people[*at].seen.fields[name]))
                .collect();
            if texts.iter().any(|text| *text != texts[0]) {
                self.fault(short(&format!("{name} is not the same for all: {texts:?}")));
            } else if LONGS.contains(&name) {
                self.check_words(name, &texts[0], &row[name]);
            } else {
                self.check_value(name, &texts[0], &row[name]);
            }
        }
    }

    fn check_words(&mut self, name: &'static str, text: &str, saved: &str) {
        let there = words(text);
        let mut found = Vec::new();
        for (at, word) in there.iter().enumerate() {
            if there[..at].contains(word) && !self.words.get(*word).is_some_and(|word| word.twice) {
                found.push(format!("{word} is twice in {name}: {text}"));
            }
        }
        for (word, about) in self.words.iter().filter(|(_, about)| about.field == name) {
            let word = word.as_str();
            let is = there.contains(&word);
            if about.fate == Fate::Lives && !is {
                let why = if words(saved).contains(&word) {
                    "undone, though it is saved"
                } else {
                    "lost"
                };
                found.push(format!("{word} of {name} is {why}: {text} (saved: {saved})"));
            }
            if about.fate == Fate::Gone && is {
                found.push(format!(
                    "{word} of {name} was deleted and is back: {text} (saved: {saved})"
                ));
            }
        }
        for one in found {
            self.fault(short(&one));
        }
    }

    fn check_value(&mut self, name: &'static str, value: &str, saved: &str) {
        let turns = self.turns.get(name).cloned().unwrap_or_default();
        let is = |turn: &Turn, value: &str| matches!(turn, Turn::Set(one) | Turn::Saved(one, ..) | Turn::Alone(one) if one == value);
        let mut found = Vec::new();
        for at in 0..self.people.len() {
            let acts = self.acts.get(name).map(Vec::as_slice).unwrap_or_default();
            let act = acts.iter().rev().find(|act| act.by == at && !act.dropped);
            let Some(act) = act.filter(|act| act.value != value && !act.saved) else {
                continue;
            };
            if !turns.iter().any(|turn| is(turn, &act.value)) {
                let letter = self.people[at].letter;
                found.push(format!(
                    "{name} {} of {letter} is lost: {value} (saved: {saved})",
                    act.value
                ));
            }
        }
        let after = turns.iter().rposition(|turn| is(turn, value)).map_or(0, |at| at + 1);
        for turn in turns[after..].iter().filter(|turn| !is(turn, value)) {
            match turn {
                Turn::Saved(one, at, visit, joined) => {
                    let person = &self.people[*at];
                    if *joined || (person.open && person.visit == *visit) {
                        found.push(format!("{name} {one} was saved, and {value} is older"));
                    }
                }
                Turn::Set(one) if !turns[after..].contains(&Turn::Anew) => {
                    found.push(format!("{name} {one} is the last that was set, and not {value}"));
                }
                _ => {}
            }
        }
        for one in found {
            self.fault(one);
        }
    }

    /// One of them saves: then the record has all that the form shows, and nobody has anything that is not saved.
    fn saved_by_all(&mut self) {
        let all = self.all();
        let shown = of_form(&self.people[all[0]].seen.fields);
        self.log.push("  -- one of them saves".to_string());
        self.saves(all[self.count % all.len()]);
        self.quiet();
        let row = self.link.row();
        if row != shown {
            self.fault(short(&format!("saved is {row:?}, and the form was {shown:?}")));
        }
        if !self.draft().is_empty() {
            self.fault(short(&format!("the draft still has what is saved: {:?}", self.draft())));
        }
        for at in all {
            let seen = of_form(&self.people[at].seen.fields);
            if seen != row {
                let letter = self.people[at].letter;
                self.fault(short(&format!(
                    "{letter} shows after a save of all {seen:?} and not {row:?}"
                )));
            }
        }
    }
}

struct Runs<'a> {
    server: &'a Server,
    js: &'a Standalone,
    who: String,
    keys: u64,
}

impl Runs<'_> {
    /// The run of a seed with these of its steps: what was wrong, and what happened.
    fn run(&mut self, seed: u64, steps: &[u64]) -> (Vec<String>, Vec<String>) {
        let mut chance = Chance::of(seed);
        let many = 2 + [0, 0, 0, 1, 2][chance.below(5)];
        let mixed = chance.below(2);
        let who = (0..many).map(|at| match self.who.as_str() {
            "t" => true,
            "b" => false,
            _ => (mixed + at).is_multiple_of(2),
        });
        let who: Vec<bool> = who.collect();
        self.keys += 1;
        let mut world = World::new(self.server, self.js, 10_000 + self.keys, &who, chance.one_in(2));
        for step in steps {
            world.step(*step);
            if !world.faults.is_empty() {
                break;
            }
        }
        if world.faults.is_empty() {
            world.end();
        }
        for at in world.all() {
            world.lose(at);
            world.gone(at);
            if let Client::Page(no) = world.people[at].client {
                world.call("close", no, &Json::Null);
            }
        }
        lock(&rooms(&self.server.factory).rooms).remove(&world.key);
        (world.faults, world.log)
    }

    /// The least of the steps with which it still goes wrong.
    fn shortest(&mut self, seed: u64, mut steps: Vec<u64>) -> Vec<u64> {
        let sort = |faults: &[String]| faults.first().map(|fault| sort_of(fault));
        let same = sort(&self.run(seed, &steps).0);
        let mut size = steps.len() / 2;
        while size > 0 {
            let mut from = 0;
            while from < steps.len() {
                let mut fewer = steps.clone();
                fewer.drain(from..(from + size).min(steps.len()));
                if sort(&self.run(seed, &fewer).0) != same {
                    from += size;
                } else {
                    steps = fewer;
                }
            }
            size /= 2;
        }
        steps
    }

    /// So many runs from one seed on. Answers what failed.
    fn range(&mut self, from: u64, many: u64, until: Instant) -> Option<String> {
        let length = number("CHANCE_STEPS", 80);
        let steps_of = |seed: u64| (0..length).map(|step| seed * 100_003 + step).collect::<Vec<_>>();
        let mut sorts: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        let mut done = 0;
        for seed in from..from + many {
            if Instant::now() > until {
                break;
            }
            let (faults, _) = self.run(seed, &steps_of(seed));
            done += 1;
            if let Some(fault) = faults.first() {
                sorts.entry(sort_of(fault)).or_default().push(seed);
            }
        }
        println!("{}: {done} runs from {from}", self.who);
        let failed: usize = sorts.values().map(Vec::len).sum();
        let mut told = format!("{}: {failed} of {done} runs failed\n", self.who);
        for (sort, seeds) in &sorts {
            writeln!(told, "{} of: {sort}: {:?}", seeds.len(), &seeds[..seeds.len().min(12)]).unwrap();
        }
        for seeds in sorts.values().take(usize::try_from(number("CHANCE_SHOW", 1)).unwrap()) {
            let shortest = seeds
                .iter()
                .take(4)
                .map(|seed| (*seed, self.shortest(*seed, steps_of(*seed))));
            if let Some((seed, steps)) = shortest.min_by_key(|(_, steps)| steps.len()) {
                let (faults, log) = self.run(seed, &steps);
                writeln!(
                    told,
                    "seed {seed}, {} steps: {}\n{}",
                    steps.len(),
                    faults.join("; "),
                    log.join("\n")
                )
                .unwrap();
            }
        }
        (failed > 0).then_some(told)
    }
}

fn number(name: &str, other: u64) -> u64 {
    let given = std::env::var(name).ok();
    given.and_then(|text| text.parse().ok()).unwrap_or(other)
}

/// What sort of a fault it is: its words without those of the run.
fn sort_of(fault: &str) -> String {
    let words = fault.split(' ');
    let said = words.filter(|word| word.len() > 1 && word.chars().all(|ch| ch.is_ascii_lowercase() || ch == ','));
    said.take(6).collect::<Vec<_>>().join(" ")
}

#[test]
fn what_people_type_stays_by_chance() {
    let server = Server::open();
    let js = Standalone::start(512 * 1024 * 1024, || false);
    js.run(include_str!("testdata/form_chance.js")).unwrap();
    let scripts = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/webroot/screen/webroot/js"
    );
    let scripts = std::env::var("CHANCE_SCRIPTS").unwrap_or_else(|_| scripts.to_string());
    let source = |name: &str| std::fs::read_to_string(format!("{scripts}/{name}.js")).unwrap();
    let sources = ["MoquiLib", "WebrootWatch", "WebrootTogether"].map(source);
    js.text(&format!("call(\"sources\", {})", json!(sources))).unwrap();
    let mut runs = Runs {
        server: &server,
        js: &js,
        who: String::new(),
        keys: 0,
    };
    let until = Instant::now() + Duration::from_secs(number("CHANCE_SECONDS", 240));
    let many = |some: u64| number("CHANCE_SEEDS", some);
    let ranges = match std::env::var("CHANCE_WHO") {
        Ok(who) => vec![(who, many(100))],
        Err(_) => [("t", 100), ("b", 20), ("m", 20)]
            .map(|(who, some)| (who.to_string(), many(some)))
            .to_vec(),
    };
    let told: Vec<String> = ranges
        .into_iter()
        .filter_map(|(who, many)| {
            runs.who = who;
            runs.range(number("CHANCE_FROM", 1), many, until)
        })
        .collect();
    assert!(told.is_empty(), "{}", told.join("\n"));
}
