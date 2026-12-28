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
use moqui_core::watch::{Credential, Focus, Form, HashKey, Live, Part};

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
    const NOTE: (&str, &str) = ("note", "long");
    let server = Server::open();
    let (mut ada, mut bob) = (server.page("ada", &[NAME, NOTE]), server.page("bob", &[NAME, NOTE]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    let draft = ada.told()[0]["draft"].clone();
    server.say(
        &bob,
        "set",
        json!({ "field": "note", "from": "One", "edit": [[0, 0, "his "]], "no": 1 }),
    );
    server.say(
        &ada,
        "set",
        json!({ "field": "note", "from": "One", "edit": [[3, 0, " mine"]], "no": 7 }),
    );
    server.say(&ada, "set", json!({ "field": "name", "value": "Lin", "no": 8 }));
    server.say(
        &ada,
        "set",
        json!({ "field": "note", "from": "never", "edit": [[90, 9, "x"]], "no": 9 }),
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
    server.say(
        &bob,
        "saved",
        json!({ "ok": true, "fields": { "note": note, "name": name } }),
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
        json!({ "note": 7, "name": 8 }),
        "not the one that was refused"
    );
    assert_eq!((&joined["draft"], &joined["had"]), (&draft, &json!(7)));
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

/// What two type into one longer text at once is all kept, also by two members of a cluster; who sent a change is told the
/// text when it is not only theirs, and one whose text is not known is told the one there is.
#[test]
fn changes_of_a_longer_text_are_merged() {
    let server = Server::open();
    let long = ("note", "long");
    let (mut ada, mut bob) = (server.page("ada", &[long]), server.page("bob", &[long, NAME]));
    server.say(&ada, "join", json!({}));
    server.say(&bob, "join", json!({}));
    let (_, _) = (ada.all(), bob.all());
    let from = "one two";
    let edit = |page: &Page, edit: Json, more: Json| {
        let mut body = json!({ "field": "note", "edit": [edit], "no": 1 });
        for (name, value) in more.as_object().unwrap() {
            body[name] = value.clone();
        }
        server.say(page, "set", body);
    };
    edit(&ada, json!([0, 3, "ONE"]), json!({ "from": from }));
    edit(&bob, json!([7, 0, " three"]), json!({ "from": from }));
    let told = ada.told();
    assert_eq!(kinds(&told), ["ack", "set"]);
    assert_eq!(told[0].get("value"), None, "as the page has it");
    assert_eq!(told[1]["value"], "ONE two three");
    let told = bob.told();
    assert_eq!(kinds(&told), ["set", "ack"]);
    assert_eq!(told[1]["value"], "ONE two three");
    assert_eq!(told[1]["version"], ada_version(&server, &ada, &mut bob));

    edit(&bob, json!([0, 0, "x"]), json!({ "base": "99-9" }));
    let told = bob.told();
    assert_eq!(
        (&told[0]["refused"], &told[0]["value"]),
        (&json!(true), &json!("ONE two three."))
    );
    for bad in [json!([0, 0]), json!([-1, 0, "x"]), json!("x"), Json::Null] {
        edit(&bob, bad, json!({ "from": from }));
        assert_eq!(bob.told()[0]["refused"], true);
    }
    server.say(&bob, "set", json!({ "field": "note", "value": "all of it", "no": 1 }));
    assert_eq!(bob.told()[0]["refused"], true, "only as a change");
}

/// Ada types a full stop at the end; the version of the text before it, as Bob is told the change.
fn ada_version(server: &Server, ada: &Page, bob: &mut Page) -> Json {
    let before = {
        let rooms = rooms(&server.factory);
        let rooms = lock(&rooms.rooms);
        let version = rooms[&KEY].draft.entries().next().unwrap().1.version;
        json!(version.to_string())
    };
    server.say(
        ada,
        "set",
        json!({ "field": "note", "edit": [[13, 0, "."]], "base": before, "no": 2 }),
    );
    assert_eq!(bob.told()[0]["value"], "ONE two three.");
    before
}

/// Two members of a cluster share a draft: the tabs of one hear of a room of the other, and get its draft first.
#[test]
fn members_of_a_cluster_share_a_draft() {
    let (one, two) = (Server::open(), Server::open());
    let sent: Arc<Mutex<Vec<Json>>> = Arc::default();
    let heard = Arc::clone(&sent);
    let _tap = notify::subscribe(
        FORM_DRAFT,
        Arc::new(move |message| lock(&heard).push(message.body.clone())),
    )
    .unwrap();
    for server in [&one, &two] {
        cluster::with_tabs_for_test(&server.factory);
    }
    // what one said goes to the other, as from another process
    let pass = |from: &str, to: &Server| {
        // taken first: what is heard may be answered, which is sent too
        let bodies = std::mem::take(&mut *lock(&sent));
        for mut body in bodies {
            body["from"] = json!(from);
            if let Some(body) = body.as_object_mut() {
                body.remove("target");
            }
            let message = TopicMessage {
                origin_id: from.into(),
                message_id: "m".into(),
                body,
            };
            hear(&to.factory, &to.facade, &message);
        }
    };
    let long = ("note", "long");
    let (mut ada, mut bob) = (one.page("ada", &[NAME, PAY, long]), two.page("bob", &[NAME, long]));
    one.say(&ada, "join", json!({}));
    one.say(&ada, "set", json!({ "field": "name", "value": "from one" }));
    one.say(
        &ada,
        "set",
        json!({ "field": "note", "edit": [[0, 0, "A"]], "from": "text", "no": 1 }),
    );
    pass("one", &two);
    let told = bob.told();
    assert_eq!(
        (kinds(&told), &told[0]["peers"]),
        (vec!["open"], &json!([one.mark("ada")]))
    );
    two.say(&bob, "join", json!({}));
    assert!(bob.told().is_empty(), "the draft is asked for first");
    pass("two", &one);
    pass("one", &two);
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
    let said = lock(&sent).clone();
    pass("two", &one);
    *lock(&sent) = said;
    pass("one", &two);
    let last = |page: &mut Page| page.told().last().unwrap()["value"].clone();
    assert_eq!((last(&mut ada), last(&mut bob)), (json!("atextB"), json!("atextB")));
    two.say(&bob, "set", json!({ "field": "name", "value": "from two" }));
    pass("two", &one);
    let told = ada.told();
    assert_eq!(
        (kinds(&told), &told[0]["value"], &told[0]["by"]),
        (vec!["set"], &json!("from two"), &json!(two.mark("bob")))
    );
    let version = told[0]["version"].clone();
    one.say(&ada, "saved", json!({ "ok": true, "fields": { "name": version } }));
    pass("one", &two);
    let told = bob.told();
    assert_eq!(told.last().unwrap()["fields"], json!({ "name": version }));
    two.say(&bob, "leave", json!({}));
    pass("two", &one);
    assert_eq!(ada.all().last().unwrap()["peers"], json!([]));
}
