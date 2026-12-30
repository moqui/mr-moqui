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

//! A form filled in together: who gets which value, what a save takes away, and two members of a cluster.

use moqui_core::entity::EntityFacade;
use moqui_core::watch::{Change, Credential, Focus, Form, HashKey, Live, Origin, Part, Shared, SharedChange};

use super::*;

const KEY: u64 = 70;
const RECORD: u64 = 7;

struct Page {
    slot: Arc<Slot>,
    rx: tokio::sync::mpsc::Receiver<super::super::Push>,
    tab: String,
}

pub(super) struct Server {
    pub(super) factory: Arc<ExecutionContextFactory>,
    pub(super) facade: EntityFacade,
}

impl Server {
    pub(super) fn open() -> Self {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let facade = moqui_core::testing::open();
        assert!(facade
            .watches()
            .set_hash_key(HashKey::of_secret(b"one for the cluster")));
        factory.set_entity(facade.clone());
        Self { factory, facade }
    }

    /// A tab of `user` whose page lets them edit `fields`, each with how it is written.
    fn page(&self, user: &str, fields: &[(&str, &str)]) -> Page {
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: user.into(),
            session_id: "session".into(),
            topics: Mutex::default(),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: super::super::room::Latest::default(),
            voice: super::super::room::OfSlot::default(),
        });
        super::super::register(&slot);
        let page = Page {
            tab: format!("tab-{user}"),
            slot,
            rx,
        };
        self.load(&page, 1, fields);
        page
    }

    fn load(&self, page: &Page, load: u64, fields: &[(&str, &str)]) {
        self.load_about(page, load, fields, RECORD);
    }

    /// The page's screen is about the record `about`.
    fn load_about(&self, page: &Page, load: u64, fields: &[(&str, &str)], about: u64) {
        let watches = self.facade.watches();
        let key = TabKey {
            user: Arc::from(page.slot.user_id.as_str()),
            tab: Arc::from(page.tab.as_str()),
        };
        let focus = Focus {
            entity: Arc::from("test.Thing"),
            id: Arc::from("T1"),
            key: about,
            viewers: true,
            read: true,
        };
        let form = Form {
            key: KEY,
            record: RECORD,
            entity: Arc::from("test.Thing"),
            id: Arc::from("T1"),
            fields: fields
                .iter()
                .map(|(name, kind)| (Arc::from(*name), Arc::from(*kind)))
                .collect(),
        };
        let part = Part {
            key: key.clone(),
            credential: Credential::Session(Arc::from("session")),
            scope: Arc::from("s1"),
            load,
        };
        let forms = if fields.is_empty() {
            Vec::new()
        } else {
            vec![Arc::new(form)]
        };
        let seen = watches.seen_now(vec![(RECORD, 1), (about, 1)], vec![focus]);
        assert!(watches.register(part, seen.with_forms(forms)));
        let live = Live {
            visible: true,
            scopes: vec![(Arc::from("s1"), load)],
            up_to: load,
            ..Live::default()
        };
        watches.show(key, Credential::Session(Arc::from("session")), page.slot.id, live);
    }

    /// The page sends a frame.
    fn say(&self, page: &Page, kind: &str, more: Json) {
        let mut text = format!(
            "{{\"form\":\"{kind}\",\"tab\":\"{}\",\"key\":\"{}\"",
            page.tab,
            form_text(KEY)
        );
        for (name, value) in more.as_object().into_iter().flatten() {
            text.push_str(&format!(",\"{name}\":{value}"));
        }
        text.push('}');
        assert!(handle(&self.factory, &page.slot, &text), "{text}");
    }

    fn mark(&self, user: &str) -> String {
        form_text(self.facade.watches().mark_of(user, RECORD).unwrap())
    }
}

impl Page {
    /// The frames sent to the page, but who is there.
    fn told(&mut self) -> Vec<Json> {
        let mut all = self.all();
        all.retain(|frame| frame["form"] != "peers");
        all
    }

    fn all(&mut self) -> Vec<Json> {
        std::iter::from_fn(|| self.rx.try_recv().ok())
            .map(|push| serde_json::from_str(&push.text).unwrap())
            .collect()
    }
}

fn kinds(frames: &[Json]) -> Vec<&str> {
    frames.iter().filter_map(|frame| frame["form"].as_str()).collect()
}

const NAME: (&str, &str) = ("name", "text");
const PAY: (&str, &str) = ("pay", "number");

/// A value goes to those in the room whose own page lets them edit its field, written the same way, and is taken from no
/// other. Who has the form open and is not in the room is told of it, and gets nothing else.
#[test]
fn a_value_goes_to_those_who_may_edit_its_field() {
    let server = Server::open();
    let mut ada = server.page("ada", &[NAME, PAY]);
    let mut bob = server.page("bob", &[NAME]);
    let mut cy = server.page("cy", &[NAME, PAY]);
    let mut dee = server.page("dee", &[NAME, ("pay", "text")]);
    let mut eve = server.page("eve", &[]);
    server.say(&ada, "join", json!({}));
    let joined = ada.told();
    assert_eq!(kinds(&joined), ["joined"]);
    assert_eq!(
        (&joined[0]["fields"], &joined[0]["mark"]),
        (&json!({ "name": "text", "pay": "number" }), &json!(server.mark("ada")))
    );
    for page in [&mut bob, &mut cy] {
        let told = page.told();
        assert_eq!(kinds(&told), ["open"]);
        assert_eq!(told[0]["peers"], json!([server.mark("ada")]));
    }
    server.say(&eve, "join", json!({}));
    assert_eq!(eve.told()[0]["why"], "unknown", "her page has no such form to edit");
    server.say(&bob, "join", json!({}));
    server.say(&dee, "join", json!({}));
    let (_, _, _) = (ada.all(), bob.all(), dee.all());

    server.say(&ada, "set", json!({ "field": "pay", "value": "12.5", "no": 1 }));
    server.say(&ada, "set", json!({ "field": "name", "value": "Lin", "no": 2 }));
    server.say(&ada, "focus", json!({ "field": "pay" }));
    let acks = ada.told();
    assert_eq!(kinds(&acks), ["ack", "ack"]);
    assert_eq!((&acks[1]["no"], acks[0]["version"].is_string()), (&json!(2), true));
    let told = bob.all();
    let set: Vec<&Json> = told.iter().filter(|frame| frame["form"] == "set").collect();
    assert_eq!(set.len(), 1);
    assert_eq!(
        (&set[0]["field"], &set[0]["value"], &set[0]["by"]),
        (&json!("name"), &json!("Lin"), &json!(server.mark("ada")))
    );
    let peers = &told.last().unwrap()["peers"];
    assert_eq!(peers[0], json!([server.mark("ada"), ""]), "nor in which field she is");
    assert_eq!(kinds(&dee.told()), ["set"], "her page writes a number another way");
    assert!(cy.told().is_empty(), "not in the room");

    server.say(&bob, "set", json!({ "field": "pay", "value": "1", "no": 1 }));
    server.say(
        &bob,
        "set",
        json!({ "field": "name", "value": { "not": "plain" }, "no": 2 }),
    );
    assert!(bob.told().iter().all(|frame| frame["refused"] == true));
    assert!(ada.told().is_empty());
    server.say(&cy, "set", json!({ "field": "name", "value": "from outside" }));
    assert_eq!(cy.told()[0]["why"], "gone");
    server.say(&cy, "join", json!({}));
    let joined = cy.told();
    let values = &joined[0]["values"];
    assert_eq!((&values["pay"][0], &values["name"][0]), (&json!("12.5"), &json!("Lin")));
}

/// A save takes away what it saved, and leaves what was typed after it; the save of one who left, or who said nothing more,
/// is not waited for. Who comes back is told which fields are saved, as a draft that knows nothing of them is a new one.
#[test]
fn a_save_ends_what_it_saved() {
    let server = Server::open();
    let (mut ada, mut bob) = (server.page("ada", &[NAME, PAY]), server.page("bob", &[NAME]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    server.say(&ada, "set", json!({ "field": "name", "value": "one" }));
    let told = bob.told();
    let version = told.last().unwrap()["version"].clone();
    server.say(&bob, "saving", json!({}));
    server.say(&ada, "set", json!({ "field": "name", "value": "two" }));
    let _ = ada.all();
    server.say(
        &bob,
        "saved",
        json!({ "ok": true, "fields": { "name": version, "pay": "99-0" } }),
    );
    let told = ada.told();
    assert_eq!(
        (&told[0]["ok"], &told[0]["fields"]),
        (&json!(true), &json!({ "name": version }))
    );
    let _ = bob.all();
    server.say(&bob, "join", json!({}));
    let told = bob.told();
    assert_eq!(
        (&told[0]["values"]["name"][0], &told[0]["saved"]),
        (&json!("two"), &json!([]))
    );
    let version = &told[0]["values"]["name"][1];
    server.say(&ada, "saved", json!({ "ok": true, "fields": { "name": version } }));
    server.say(&bob, "join", json!({}));
    let told = bob.all();
    let joined = told.iter().find(|frame| frame["form"] == "joined").unwrap();
    assert_eq!((&joined["values"], &joined["saved"]), (&json!({}), &json!(["name"])));

    let _ = ada.all();
    server.say(&bob, "saving", json!({}));
    assert_eq!(kinds(&ada.told()), ["saving"]);
    socket_closed(&server.factory, bob.slot.id);
    let told = ada.told();
    assert_eq!((kinds(&told), &told[0]["ok"]), (vec!["saved"], &json!(false)));
}

/// Who comes back is told which of their changes arrived, which draft it is, and what was saved meanwhile with its version,
/// in which what they typed since is put.
#[test]
fn who_comes_back_is_told_what_was_saved() {
    let server = Server::open();
    let (mut ada, mut bob) = (server.page("ada", &[NAME, NOTE]), server.page("bob", &[NAME, NOTE]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    let draft = ada.told()[0]["draft"].clone();
    server.say(
        &bob,
        "set",
        json!({ "field": "note", "line": [["", "One"], [1, [[0, 0, "his "]]]], "no": 1 }),
    );
    server.say(
        &ada,
        "set",
        json!({ "field": "note", "line": [["", "One"], [7, [[3, 0, " mine"]], "p"]], "shows": 0, "load": 1, "no": 7 }),
    );
    server.say(&ada, "set", json!({ "field": "name", "value": "Lin", "no": 8 }));
    server.say(
        &ada,
        "set",
        json!({ "field": "note", "line": [["", "never"], [9, [[90, 9, "x"]]]], "no": 9 }),
    );
    socket_closed(&server.factory, ada.slot.id);
    let _ = ada.all();
    let version = |told: &[Json], field: &str| {
        let sets = told
            .iter()
            .rev()
            .filter(|frame| frame["form"] == "set" && frame["field"] == field);
        sets.map(|frame| frame["version"].clone()).next().unwrap()
    };
    let told = bob.told();
    let (note, name) = (version(&told, "note"), version(&told, "name"));
    let clock = |version: &Json| {
        version
            .as_str()
            .unwrap()
            .split('-')
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    assert!(
        clock(&note) > draft.as_str().unwrap().parse().unwrap(),
        "later than all of a draft before it"
    );
    server.say(&bob, "saved", json!({ "ok": true, "fields": { "name": name } }));
    server.say(
        &bob,
        "set",
        json!({ "field": "note", "line": [[note, "his One mine", "p"]], "saved": 1, "load": 1, "no": 3 }),
    );
    server.say(&bob, "set", json!({ "field": "name", "value": "Lee", "no": 2 }));
    server.say(&ada, "join", json!({}));
    let told = ada.told();
    let joined = &told[0];
    assert_eq!(joined["kept"], json!({ "note": ["his One mine", note] }));
    assert_eq!(
        (&joined["saved"], &joined["values"]["name"][0]),
        (&json!(["note"]), &json!("Lee"))
    );
    assert_eq!(
        joined["arrived"],
        json!({ "name": 8 }),
        "of a longer text the line says it"
    );
    assert_eq!(joined["draft"], draft);
    server.say(
        &ada,
        "set",
        json!({ "field": "note", "base": note, "edit": [[12, 0, " more"]], "no": 10 }),
    );
    assert_eq!(bob.told().last().unwrap()["value"], "his One mine more");
}

/// A field written in a way that a page's script does not know, as it was open over an update, is not shared with it.
#[test]
fn a_page_shares_the_fields_it_can_write() {
    let server = Server::open();
    let day = ("day", "date YYYY-MM-DD");
    let (mut old, mut new) = (server.page("ada", &[NAME, day]), server.page("bob", &[NAME, day]));
    server.say(&old, "join", json!({}));
    server.say(&new, "join", json!({ "kinds": ["text", "date"] }));
    assert_eq!(old.told()[0]["fields"], json!({ "name": "text" }));
    assert_eq!(
        new.told()[1]["fields"],
        json!({ "name": "text", "day": "date YYYY-MM-DD" })
    );
    server.say(&new, "set", json!({ "field": "day", "value": "2026-01-05" }));
    server.say(&old, "join", json!({}));
    let told = old.told();
    assert_eq!(told.last().unwrap()["values"], json!({}));
}

/// Who fills in the form of a part of an order is known by the mark they have among the people at the order, which is what the
/// page is told of.
#[test]
fn the_marks_are_those_of_the_record_the_page_is_about() {
    let server = Server::open();
    let (ada, mut bob) = (server.page("ada", &[NAME]), server.page("bob", &[NAME]));
    for page in [&ada, &bob] {
        server.load_about(page, 2, &[NAME], 9);
        server.say(page, "join", json!({}));
    }
    let peers = bob.all().into_iter().rfind(|frame| frame["form"] == "peers").unwrap();
    let at_order = form_text(server.facade.watches().mark_of("ada", 9).unwrap());
    assert!(peers["peers"].to_string().contains(&at_order), "{peers}");
    assert!(!peers["peers"].to_string().contains(&server.mark("ada")), "{peers}");
}

/// A tab is out of the room once its page no longer shows the form, or no longer lets its user edit it.
#[test]
fn a_tab_whose_page_has_no_such_form_is_out() {
    let server = Server::open();
    let (mut ada, mut bob) = (server.page("ada", &[NAME]), server.page("bob", &[NAME]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    let (_, _) = (ada.all(), bob.all());
    server.load(&bob, 2, &[]);
    server.say(&ada, "set", json!({ "field": "name", "value": "after" }));
    let told = bob.told();
    assert_eq!((kinds(&told), &told[0]["why"]), (vec!["left"], &json!("lapsed")));
    server.say(&bob, "set", json!({ "field": "name", "value": "still here" }));
    assert_eq!(bob.told()[0]["why"], "gone");
    let told = ada.all();
    assert_eq!(told.last().unwrap()["peers"], json!([]));
}

const NOTE: (&str, &str) = ("note", "long");

/// A page sends its longer text by the texts that is made of.
fn note(server: &Server, page: &Page, line: Json, more: Json) {
    let mut body = json!({ "field": "note", "line": line, "load": 1, "no": 1 });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    server.say(page, "set", body);
}

/// What two type into one longer text at once is all kept; who sent a change is told the text when it is not only theirs, and one
/// who made it in a version that is not known sends the texts it is made of.
#[test]
fn changes_of_a_longer_text_are_merged() {
    let server = Server::open();
    let (mut ada, mut bob) = (server.page("ada", &[NOTE]), server.page("bob", &[NOTE, NAME]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    let (_, _) = (ada.all(), bob.all());
    let shows = json!({ "shows": 0 });
    note(
        &server,
        &ada,
        json!([["", "one two"], [1, [[0, 3, "ONE"]]]]),
        shows.clone(),
    );
    note(&server, &bob, json!([["", "one two"], [1, [[7, 0, " three"]]]]), shows);
    let told = ada.told();
    assert_eq!(kinds(&told), ["ack", "set"]);
    assert_eq!((told[0].get("value"), &told[0]["shown"]), (None, &json!(true)));
    assert_eq!(told[1]["value"], "ONE two three");
    let told = bob.told();
    assert_eq!(kinds(&told), ["set", "ack"]);
    assert_eq!(told[1]["value"], "ONE two three");

    let edit = |page: &Page, base: &Json, edit: Json| {
        server.say(
            page,
            "set",
            json!({ "field": "note", "base": base, "edit": [edit], "load": 1, "no": 2 }),
        );
    };
    edit(&ada, &told[1]["version"], json!([13, 0, "."]));
    assert_eq!(bob.told()[0]["value"], "ONE two three.");
    edit(&bob, &json!("99-9"), json!([0, 0, "x"]));
    let told = bob.told();
    assert_eq!((&told[0]["again"], told[0].get("value")), (&json!(true), None));
    // what a page of another time sends, and what is none, is refused
    for bad in [
        json!([]),
        json!("one two"),
        json!([["", "one two"], [3, [[0, 0]]]]),
        json!([["", "one two"], [3, [[-1, 0, "x"]]]]),
        json!([["", [[0, 0, "x"]]]]),
        json!([["name", "one two"]]),
        Json::Null,
    ] {
        note(&server, &bob, bad, json!({}));
        assert_eq!(bob.told()[0]["refused"], true);
    }
    // neither is one that comes to too much in a few bytes, nor one beside a record that the room could not have
    let long = "word ".repeat(13_000);
    let line = |many: usize| -> Vec<Json> { (0..many).map(|no| json!([no + 1, [[0, 0, ""]]])).collect() };
    let of_long = |many: usize| json!([vec![json!(["", long])], line(many)].concat());
    note(&server, &bob, of_long(5), json!({ "no": 6 }));
    note(
        &server,
        &bob,
        json!([["", "one two"]]),
        json!({ "shows": format!("{long}{long}"), "no": 7 }),
    );
    assert!(bob.told().iter().all(|frame| frame["refused"] == true));
    server.say(
        &bob,
        "set",
        json!({ "field": "note", "from": "one two", "edit": [[0, 0, "x"]], "no": 1 }),
    );
    server.say(&bob, "set", json!({ "field": "note", "value": "all of it", "no": 1 }));
    assert!(bob.told().iter().all(|frame| frame["refused"] == true));
    assert!(ada.told().iter().all(|frame| frame["form"] == "ack"));
}

/// What a page says the record has holds only when that page was read since the record was saved by another, and what it saved
/// itself when nobody saved since.
#[test]
fn a_page_older_than_the_record_does_not_say_what_that_has() {
    let server = Server::open();
    let (mut ada, mut bob) = (server.page("ada", &[NOTE]), server.page("bob", &[NOTE]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    note(
        &server,
        &ada,
        json!([["", "one"], [1, [[3, 0, " two"]]]]),
        json!({ "shows": 0 }),
    );
    let (_, _) = (ada.all(), bob.all());
    note(
        &server,
        &bob,
        json!([["", "zero one"]]),
        json!({ "shows": 0, "load": 0 }),
    );
    let told = bob.told();
    assert_eq!(
        (&told[0]["shown"], &told[0]["value"]),
        (&json!(false), &json!("one two"))
    );
    let own = json!([["", "one"], [1, [[3, 0, " two"]], "p"]]);
    note(&server, &ada, own.clone(), json!({ "saved": 0 }));
    assert_eq!(kinds(&ada.told()), ["ack"]);
    note(&server, &ada, own, json!({ "saved": 1 }));
    assert_eq!(kinds(&ada.told()), ["ack", "saved"]);
    let told = bob.told();
    assert_eq!((kinds(&told), &told[0]["own"]), (vec!["saved"], &json!(false)));

    // nor what the page had read before its own save, which came first
    let origin = Origin {
        user: Some(Arc::from("bob")),
        tab: Some(Arc::from(bob.tab.as_str())),
        ..Origin::default()
    };
    let change = Arc::new(Change {
        origin,
        ..Change::default()
    });
    let change = SharedChange {
        change,
        keys: vec![RECORD],
        ..SharedChange::default()
    };
    let shared = Shared {
        changes: vec![change],
        ..Shared::default()
    };
    server.facade.watches().receive(&server.facade, &shared);
    let line = json!([["", "one"], [2, [[3, 0, " six"]], "p"]]);
    note(&server, &bob, line.clone(), json!({ "shows": 0 }));
    let told = bob.told();
    assert_eq!((&told[0]["shown"], told.len()), (&json!(false), 1), "{told:?}");
    // with its save it is known what the record has
    let more = json!({ "no": 3, "shows": 1, "saved": 1 });
    note(&server, &bob, line, more);
    assert_eq!(bob.told()[0]["shown"], json!(true));
}

/// Two members of a cluster, and what each said that the other did not hear yet.
struct Cluster {
    servers: [Server; 2],
    sent: Arc<Mutex<Vec<Json>>>,
    _tap: notify::Subscription,
    /// The topic is that of the process: another cluster would hear of this one.
    _alone: moqui_lib::sync::MutexGuard<'static, ()>,
}

impl Cluster {
    fn open() -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = lock(&ALONE);
        let sent: Arc<Mutex<Vec<Json>>> = Arc::default();
        let heard = Arc::clone(&sent);
        let tap = notify::subscribe(
            FORM_DRAFT,
            Arc::new(move |message| lock(&heard).push(message.body.clone())),
        );
        let servers = [Server::open(), Server::open()];
        for server in &servers {
            cluster::with_tabs_for_test(&server.factory);
        }
        Self {
            servers,
            sent,
            _tap: tap.unwrap(),
            _alone: alone,
        }
    }

    /// What the member `from` said goes to the other, as from another process.
    fn pass(&self, from: usize) {
        let to = &self.servers[1 - from];
        // taken first: what is heard may be answered, which is sent too
        let bodies = std::mem::take(&mut *lock(&self.sent));
        for mut body in bodies {
            body["from"] = json!(["one", "two"][from]);
            if let Some(body) = body.as_object_mut() {
                body.remove("target");
            }
            let message = TopicMessage {
                origin_id: "other".into(),
                message_id: "m".into(),
                body,
            };
            hear(&to.factory, &to.facade, &message);
        }
    }
}

/// Two members of a cluster share a draft: the tabs of one hear of a room of the other, and get its draft first.
#[test]
fn members_of_a_cluster_share_a_draft() {
    let cluster = Cluster::open();
    let [one, two] = &cluster.servers;
    let pass = |from: usize| cluster.pass(from);
    let (mut ada, mut bob) = (one.page("ada", &[NAME, PAY, NOTE]), two.page("bob", &[NAME, NOTE]));
    one.say(&ada, "join", json!({}));
    one.say(&ada, "set", json!({ "field": "name", "value": "from one" }));
    one.say(
        &ada,
        "set",
        json!({ "field": "note", "line": [["", "text"], [1, [[0, 0, "A"]]]], "no": 1 }),
    );
    pass(0);
    let told = bob.told();
    assert_eq!(
        (kinds(&told), &told[0]["peers"]),
        (vec!["open"], &json!([one.mark("ada")]))
    );
    two.say(&bob, "join", json!({}));
    assert!(bob.told().is_empty(), "the draft is asked for first");
    pass(1);
    pass(0);
    let told = bob.told();
    assert_eq!(
        (kinds(&told), &told[0]["values"]["name"][0]),
        (vec!["joined"], &json!("from one"))
    );
    assert_eq!(told[0]["values"]["note"][0], "Atext");
    let _ = ada.all();
    // both change the text before either hears of the other
    let base = &told[0]["values"]["note"][1];
    two.say(
        &bob,
        "set",
        json!({ "field": "note", "edit": [[5, 0, "B"]], "base": base, "no": 1 }),
    );
    one.say(
        &ada,
        "set",
        json!({ "field": "note", "edit": [[0, 1, "a"]], "base": base, "no": 2 }),
    );
    // each hears the other's change after its own: all that was said is given to both, who know their own by its sender
    let said = lock(&cluster.sent).clone();
    pass(1);
    *lock(&cluster.sent) = said;
    pass(0);
    let last = |page: &mut Page| page.told().last().unwrap()["value"].clone();
    assert_eq!((last(&mut ada), last(&mut bob)), (json!("atextB"), json!("atextB")));
    two.say(&bob, "set", json!({ "field": "name", "value": "from two" }));
    pass(1);
    let told = ada.told();
    assert_eq!(
        (kinds(&told), &told[0]["value"], &told[0]["by"]),
        (vec!["set"], &json!("from two"), &json!(two.mark("bob")))
    );
    let version = told[0]["version"].clone();
    one.say(&ada, "saved", json!({ "ok": true, "fields": { "name": version } }));
    pass(0);
    let told = bob.told();
    assert_eq!(told.last().unwrap()["fields"], json!({ "name": version }));
    two.say(&bob, "leave", json!({}));
    pass(1);
    assert_eq!(ada.all().last().unwrap()["peers"], json!([]));
}

/// A page that comes with a text of the other member, whose draft is not here yet, sends it again when that was asked for.
#[test]
fn a_text_of_the_other_member_is_asked_for_first() {
    let cluster = Cluster::open();
    let [_, two] = &cluster.servers;
    let mut moved = two.page("ada", &[NOTE]);
    two.say(&moved, "join", json!({}));
    let _ = moved.all();
    // the version is one of a member of another number
    let line = json!([["5-7", "one two"], [6, [[7, 0, " three"]]]]);
    note(two, &moved, line.clone(), json!({ "no": 6 }));
    let told = moved.told();
    assert_eq!((kinds(&told), &told[0]["field"]), (vec!["busy"], &json!("note")));
    assert!(lock(&cluster.sent).iter().any(|body| body["op"] == "ask"));
    note(two, &moved, line, json!({ "no": 6 }));
    assert_eq!(moved.told()[0]["form"], "ack");
}

/// A longer text has the words of each once on both members of a cluster: also of a page that goes from one to the other with a
/// change that was not answered, of a text saved outside that pages at both read, and of what a member that comes later
/// takes over with what is known of the pages' texts. What one learns of the record the other knows.
#[test]
fn a_longer_text_has_each_word_once_on_both_members() {
    let cluster = Cluster::open();
    let [one, two] = &cluster.servers;
    let (mut ada, mut bob) = (one.page("ada", &[NOTE]), two.page("bob", &[NOTE]));
    one.say(&ada, "join", json!({}));
    let mine = json!([["", "one"], [5, [[3, 0, " two"]]]]);
    note(one, &ada, mine.clone(), json!({ "shows": 0, "no": 5 }));
    assert_eq!(kinds(&ada.told()), ["joined", "ack"]);

    // the other member did not hear of that, and gets the whole of it
    lock(&cluster.sent).retain(|body| body["op"] == "peers");
    cluster.pass(0);
    two.say(&bob, "join", json!({}));
    cluster.pass(1);
    cluster.pass(0);
    assert_eq!(bob.told().last().unwrap()["values"]["note"][0], "one two");
    let mut moved = two.page("ada", &[NOTE]);
    two.say(&moved, "join", json!({}));
    let more = json!([["", "one"], [5, [[3, 0, " two"]]], [6, [[7, 0, " three"]]]]);
    note(two, &moved, more, json!({ "no": 6 }));
    assert_eq!(moved.told().last().unwrap().get("value"), None);
    assert_eq!(bob.told().last().unwrap()["value"], "one two three");
    cluster.pass(1);

    // another saved, and a page at each member read that
    let outside = json!([["", "zero one"]]);
    note(one, &ada, outside.clone(), json!({ "shows": 0, "no": 7 }));
    assert_eq!(ada.told().last().unwrap()["value"], "zero one two three");
    cluster.pass(0);
    note(two, &bob, outside, json!({ "shows": 0, "no": 1 }));
    let told = bob.told();
    let last = told.last().unwrap();
    assert_eq!(
        (&last["value"], &last["shown"]),
        (&json!("zero one two three"), &json!(true))
    );

    // it is saved by one: the record of both has it
    let _ = (ada.all(), bob.all());
    let all = json!([[last["version"], "zero one two three", "p"]]);
    note(two, &bob, all, json!({ "saved": 1, "no": 2 }));
    assert_eq!(kinds(&bob.told()), ["ack", "saved"]);
    cluster.pass(1);
    let told = ada.told();
    assert_eq!(told.last().unwrap()["form"], "saved");
    assert_eq!(told.last().unwrap()["fields"].as_object().unwrap().len(), 1);
    one.say(&ada, "leave", json!({}));
    one.say(&ada, "join", json!({}));
    cluster.pass(0);
    cluster.pass(1);
    let joined = ada.told();
    let joined = joined.iter().find(|frame| frame["form"] == "joined").unwrap();
    assert_eq!(
        (&joined["saved"], &joined["kept"]["note"][0]),
        (&json!(["note"]), &json!("zero one two three"))
    );
}
