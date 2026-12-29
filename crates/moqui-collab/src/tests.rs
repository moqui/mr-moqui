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

//! A co-edited wiki page on the real wiki services: two editors' clients (yrs documents standing in for the browser's
//! Yjs) join, edit at once and converge, a viewer may not change it, a save writes one version with its note, the room
//! closes when its editors leave, and a page changed outside co-editing is read again by the next join.

use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Doc, GetString, ReadTxn, StateVector, Transact, Update};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::watch::{record_key, Credential, Live, Part, TabKey};

#[path = "page_tests.rs"]
mod page;
#[path = "page_save_tests.rs"]
mod page_save;
#[path = "random_tests.rs"]
mod random;

fn setup() -> (ExecutionContext, EntityFacade) {
    setup_with_conf("")
}

fn setup_with_conf(conf: &str) -> (ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context_in(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn user(facade: &EntityFacade, user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value("moqui.security.UserAccount").unwrap();
    row.set("userId", Value::string(user_id));
    row.set("username", Value::string(user_id));
    row.set("userFullName", Value::string(format!("{user_id} Example")));
    row.create(facade).unwrap();
    // of the organization: an account in no group is one from outside, which an open wiki space is not open to
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string("STAFF"));
    member.set("userId", Value::string(user_id));
    member.set("fromDate", Value::I64(0));
    member.create(facade).unwrap();
}

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let out = moqui_core::service::sync(name, &parameters).unwrap_or_else(|err| panic!("{name}: {err}"));
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

fn page_text(space: &str, path: &str) -> String {
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfo",
        &[("wikiSpaceId", Value::string(space)), ("pagePath", Value::string(path))],
    );
    let location = to_plain_string(info.get("pageLocation").unwrap());
    ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory().resource().location_text(&location).unwrap()
    })
    .unwrap()
}

/// A browser's document: the server's update applied.
fn client(joined: &super::Joined) -> Doc {
    let doc = Doc::new();
    doc.transact_mut()
        .apply_update(Update::decode_v1(&joined.update).unwrap())
        .unwrap();
    doc
}

/// A paragraph typed at the end of a client's document; the update it sends.
fn type_paragraph(doc: &Doc, words: &str) -> Vec<u8> {
    let before = doc.transact().state_vector();
    let fragment = doc.get_or_insert_xml_fragment(super::markdown::FRAGMENT);
    {
        let mut txn = doc.transact_mut();
        let paragraph = fragment.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        paragraph.push_back(&mut txn, XmlTextPrelim::new(words));
    }
    doc.transact().encode_state_as_update_v1(&before)
}

/// The board settings of the default conf, which a test conf does not read.
const BOARD_CONF: &str = r#"<moqui-conf><board max-document-bytes="20971520" max-images="200" max-image-bytes="10485760" max-update-bytes="1048576"/></moqui-conf>"#;

/// The rooms and their events are the process's: these tests take turns with every other test that uses them.
fn serial() -> moqui_lib::sync::MutexGuard<'static, ()> {
    crate::test_serial()
}

#[test]
fn a_page_is_edited_together_saved_as_one_version_and_read_again_after_a_change_elsewhere() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("TEAM")),
            ("description", Value::string("Team")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("TEAM")),
            ("pageName", Value::string("Plan")),
            ("pageText", Value::string("# Plan\n\nFirst draft.\n")),
        ],
    );
    let page_id = to_plain_string(page.get("wikiPageId").unwrap());
    let key = format!("WikiPage:{page_id}");

    // alice and bob join; each client gets the page as the editor's structure
    let alice = super::join(&key, "alice", &[]).unwrap();
    assert!(alice.can_edit);
    assert_eq!(alice.user_name, "alice", "the name anyone may see");
    let alice_doc = client(&alice);
    assert_eq!(super::markdown::render(&alice_doc).unwrap(), "# Plan\n\nFirst draft.\n");
    let bob_vector = Doc::new().transact().state_vector().encode_v1();
    let bob = super::join(&key, "bob", &bob_vector).unwrap();
    let bob_doc = client(&bob);

    // both type at once; the server takes each update, and each client the other's: all converge
    let from_alice = type_paragraph(&alice_doc, "Alice's line.");
    let from_bob = type_paragraph(&bob_doc, "Bob's line.");
    super::apply(&key, "alice", &from_alice).unwrap();
    super::apply(&key, "bob", &from_bob).unwrap();
    alice_doc
        .transact_mut()
        .apply_update(Update::decode_v1(&from_bob).unwrap())
        .unwrap();
    bob_doc
        .transact_mut()
        .apply_update(Update::decode_v1(&from_alice).unwrap())
        .unwrap();
    let server = super::snapshot(&key).unwrap();
    assert_eq!(super::markdown::render(&alice_doc).unwrap(), server);
    assert_eq!(super::markdown::render(&bob_doc).unwrap(), server);
    assert!(
        server.contains("Alice's line.") && server.contains("Bob's line."),
        "{server}"
    );
    // who joined before these and was not yet told of others' updates gets both; one who has them, nothing
    let late = client(&alice);
    let missed = super::written_since(&key, &alice.state_vector).unwrap();
    late.transact_mut()
        .apply_update(Update::decode_v1(&missed).unwrap())
        .unwrap();
    assert_eq!(super::markdown::render(&late).unwrap(), server);
    let current = late.transact().state_vector().encode_v1();
    assert_eq!(super::written_since(&key, &current), None);
    // nothing is written to the page until a save
    assert_eq!(page_text("TEAM", "Plan"), "# Plan\n\nFirst draft.\n");

    // one who did not join, and an update that is not one, are refused
    assert_eq!(super::apply(&key, "carol", &from_alice).unwrap_err().code, 409);
    assert_eq!(super::apply(&key, "alice", b"not yjs").unwrap_err().code, 400);
    assert_eq!(super::join("Order:1", "alice", &[]).unwrap_err().code, 404);

    // alice saves: one version with her note, the text the document's
    let saved = super::save(&key, Some("Merged our lines")).unwrap();
    assert!(saved.is_some());
    let written = page_text("TEAM", "Plan");
    assert_eq!(written, server);
    let history = call(
        "org.moqui.resource.WikiServices.get#WikiPageHistory",
        &[("wikiPageId", Value::string(&page_id))],
    );
    assert!(format!("{history:?}").contains("Merged our lines"), "{history:?}");
    let events = super::take_events();
    assert!(
        matches!(
            events.as_slice(),
            [super::Event::Saved {
                version_name: Some(_),
                ..
            }]
        ),
        "{events:?}"
    );
    // a save with no change makes no version, and a saved document has no unsaved editor rows
    assert_eq!(super::save(&key, None).unwrap(), None);
    assert!(super::stored_editors(&key).unwrap().is_empty());

    // the state is stored; when both leave, the room closes
    let stored = call(
        "org.moqui.resource.CollabServices.get#CollabDocument",
        &[("documentKey", Value::string(&key))],
    );
    assert_eq!(stored.get("exists"), Some(&Value::Bool(true)));
    super::leave(&key);
    super::leave(&key);
    super::tick();
    assert!(!super::open_documents().contains(&key));

    // the page is changed outside co-editing; the next join reads it again
    call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("TEAM")),
            ("wikiPageId", Value::string(&page_id)),
            ("pageName", Value::string("Plan")),
            ("pageText", Value::string("# Plan\n\nRewritten in the text editor.\n")),
        ],
    );
    let again = super::join(&key, "bob", &[]).unwrap();
    assert_eq!(
        super::markdown::render(&client(&again)).unwrap(),
        "# Plan\n\nRewritten in the text editor.\n"
    );
    // the client's state vector gets only what it lacks: no block (the first byte counts them), though what is deleted is
    // told each time
    let caught_up = client(&again).transact().state_vector().encode_v1();
    let nothing = super::join(&key, "bob", &caught_up).unwrap();
    assert_eq!(nothing.update[0], 0, "{:?}", nothing.update);
    let _ = StateVector::decode_v1(&nothing.state_vector).unwrap();
    super::leave(&key);
    super::leave(&key);
    super::tick();

    // the space's home page (no path) saves in place, not as a move
    let home = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("TEAM")),
            ("pageName", Value::string("TEAM")),
            ("pageText", Value::string("Home.\n")),
        ],
    );
    let home_key = format!("WikiPage:{}", to_plain_string(home.get("wikiPageId").unwrap()));
    let joined = super::join(&home_key, "alice", &[]).unwrap();
    let home_doc = client(&joined);
    super::apply(&home_key, "alice", &type_paragraph(&home_doc, "More.")).unwrap();
    assert!(super::save(&home_key, Some("Home grows")).unwrap().is_some());
    assert_eq!(page_text("TEAM", ""), "Home.\n\nMore.\n");
    super::leave(&home_key);
    super::tick();
}

/// Another server's editor types `words` into its room, which it stores (a flush), and the update it relays here is
/// lost on the way.
fn another_server_types(facade: &EntityFacade, key: &str, words: &str) {
    another_server_stores(facade, key, |doc| {
        type_paragraph(doc, words);
    });
}

/// Another server stores the document as `change` makes it there, and the update it relays here is lost on the way.
fn another_server_stores(facade: &EntityFacade, key: &str, change: impl FnOnce(&Doc)) {
    // a stamp of its own, as another server's write has
    std::thread::sleep(std::time::Duration::from_millis(5));
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade
        .find(super::COLLAB_DOCUMENT)
        .unwrap()
        .eq("documentKey", Value::string(key))
        .one()
        .unwrap()
        .unwrap();
    let doc = Doc::new();
    doc.transact_mut()
        .apply_update(Update::decode_v1(&super::bytes_of(&row, "stateData")).unwrap())
        .unwrap();
    change(&doc);
    let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
    row.set("stateData", Value::Bytes(state));
    row.update(facade).unwrap();
}

/// The updates the rooms gave `key`'s clients since the last call.
fn updates_for(key: &str) -> Vec<Vec<u8>> {
    super::take_events()
        .into_iter()
        .filter_map(|event| match event {
            super::Event::Update { document_key, update } if document_key == key => Some(update),
            _ => None,
        })
        .collect()
}

/// yrs may take a part of an update and stop at what does not fit. The update is refused, and the part is the room's: its
/// clients are told, and its writer is among those whose changes the next version has.
#[test]
fn the_part_of_a_refused_update_that_went_in_is_told_and_its_writers() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "dora");
    login("dora");
    let space = [
        ("wikiSpaceId", Value::string("PART")),
        ("description", Value::string("Part")),
    ];
    call("org.moqui.resource.WikiServices.create#WikiSpace", &space);
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("PART")),
            ("pageName", Value::string("Plan")),
            ("pageText", Value::string("First.\n\nLast.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let joined = super::join(&key, "dora", &[]).unwrap();
    let copy = Doc::with_client_id(77);
    copy.transact_mut()
        .apply_update(Update::decode_v1(&joined.update).unwrap())
        .unwrap();
    let state = copy.transact().state_vector();
    let fragment = copy.get_or_insert_xml_fragment(super::markdown::FRAGMENT);
    let write = |at: u32, words: &str| {
        let mut txn = copy.transact_mut();
        let paragraph = fragment.insert(&mut txn, at, XmlElementPrelim::empty("paragraph"));
        paragraph.push_back(&mut txn, XmlTextPrelim::new(words));
    };
    // a paragraph, its text and the 14 characters are 0, 1 and 2 to 15; the next paragraph's are 16, 17 and 18 on
    write(0, "Written first.");
    let end = fragment.len(&copy.transact());
    write(end, "Written last.");
    let mut update = copy.transact().encode_state_as_update_v1(&state);
    // the last characters are put under one of the first's, which holds nothing
    let within = |clock: u8| [0, 77, clock];
    let at = update.windows(3).position(|part| part == within(17)).unwrap();
    update[at..at + 3].copy_from_slice(&within(5));
    let _ = super::take_events();

    let refused = super::apply(&key, "dora", &update).unwrap_err();
    assert_eq!(refused.code, 400, "{}", refused.message);
    let told = updates_for(&key);
    assert_eq!(told.len(), 1, "{}", refused.message);
    let room = super::room_of(&key).unwrap();
    assert!(super::lock(&room).unsaved.contains("dora"));
    // one who had the document before shows with what was told what one who joins now does
    let held = |doc: &Doc| {
        doc.get_or_insert_xml_fragment(super::markdown::FRAGMENT)
            .get_string(&doc.transact())
    };
    let before = client(&joined);
    before
        .transact_mut()
        .apply_update(Update::decode_v1(&told[0]).unwrap())
        .unwrap();
    assert!(held(&before).contains("Written first."), "{}", held(&before));
    assert_eq!(held(&before), held(&client(&super::join(&key, "dora", &[]).unwrap())));
}

/// HL-018: an update relayed from another server that has the document open is lost, and that server stored it. The
/// next tick merges the stored state into the room here and gives its clients what they lack, once; a version saved
/// here before any tick has another lost edit too.
#[test]
fn an_update_lost_between_servers_is_merged_from_the_stored_state_and_saved() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "carol");
    login("carol");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("LOST")),
            ("description", Value::string("Lost")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("LOST")),
            ("pageName", Value::string("Plan")),
            ("pageText", Value::string("# Plan\n\nStart.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let joined = super::join(&key, "carol", &[]).unwrap();
    let carol_doc = client(&joined);
    super::tick();
    assert!(updates_for(&key).is_empty(), "nothing stored elsewhere yet");

    another_server_types(&facade, &key, "From the other server.");
    super::tick();
    let updates = updates_for(&key);
    assert_eq!(updates.len(), 1, "the room's clients get what it lacked");
    carol_doc
        .transact_mut()
        .apply_update(Update::decode_v1(&updates[0]).unwrap())
        .unwrap();
    assert!(super::markdown::render(&carol_doc)
        .unwrap()
        .contains("From the other server."));
    assert_eq!(
        super::snapshot(&key).unwrap(),
        super::markdown::render(&carol_doc).unwrap()
    );
    super::tick();
    assert!(updates_for(&key).is_empty(), "a row read once is not merged again");

    // another lost edit, saved before a tick reads it: the version has both
    another_server_types(&facade, &key, "Saved at once.");
    assert!(super::save(&key, Some("Both lines")).unwrap().is_some());
    let written = page_text("LOST", "Plan");
    assert!(
        written.contains("From the other server.") && written.contains("Saved at once."),
        "{written}"
    );
    let updates = updates_for(&key);
    assert_eq!(updates.len(), 1, "{updates:?}");
    carol_doc
        .transact_mut()
        .apply_update(Update::decode_v1(&updates[0]).unwrap())
        .unwrap();
    assert_eq!(super::markdown::render(&carol_doc).unwrap(), written);
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// SEC-TLS-118: a state stored before updates were checked, with shared types nested past the bound, is not opened: the
/// join reads the page's text again, and the next tick does not merge the row back in.
#[test]
fn a_stored_state_nested_past_the_bound_is_not_opened() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "dave");
    login("dave");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("DEEP")),
            ("description", Value::string("Deep")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("DEEP")),
            ("pageName", Value::string("Plan")),
            ("pageText", Value::string("# Plan\n\nStart.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    super::join(&key, "dave", &[]).unwrap();
    super::leave(&key);
    super::tick();
    let depth = |doc: &Doc| {
        let fragment = doc.get_or_insert_xml_fragment(super::markdown::FRAGMENT);
        let txn = doc.transact();
        let mut levels = 0;
        let mut next = fragment.get(&txn, fragment.len(&txn).saturating_sub(1));
        while let Some(yrs::XmlOut::Element(element)) = next {
            levels += 1;
            next = element.get(&txn, 0);
        }
        levels
    };
    {
        // as an older build would have stored it: 300 quotes, each in the one before
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut row = facade
            .find(super::COLLAB_DOCUMENT)
            .unwrap()
            .eq("documentKey", Value::string(&key))
            .one()
            .unwrap()
            .unwrap();
        let doc = Doc::new();
        doc.transact_mut()
            .apply_update(Update::decode_v1(&super::bytes_of(&row, "stateData")).unwrap())
            .unwrap();
        let fragment = doc.get_or_insert_xml_fragment(super::markdown::FRAGMENT);
        {
            let mut txn = doc.transact_mut();
            let mut parent = fragment.push_back(&mut txn, XmlElementPrelim::empty("blockquote"));
            for _ in 1..300 {
                parent = parent.push_back(&mut txn, XmlElementPrelim::empty("blockquote"));
            }
        }
        assert_eq!(depth(&doc), 300);
        row.set(
            "stateData",
            Value::Bytes(doc.transact().encode_state_as_update_v1(&StateVector::default())),
        );
        row.update(&facade).unwrap();
    }
    let joined = super::join(&key, "dave", &[]).unwrap();
    assert!(
        depth(&client(&joined)) <= super::nesting::MAX_TYPE_DEPTH,
        "the deep state is not opened"
    );
    super::tick();
    assert!(updates_for(&key).iter().all(|update| {
        let doc = client(&joined);
        doc.transact_mut()
            .apply_update(Update::decode_v1(update).unwrap())
            .unwrap();
        depth(&doc) <= super::nesting::MAX_TYPE_DEPTH
    }));
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// The Rust services register at the `moqui_collab::` locations the service file names, and at no other.
#[test]
fn the_services_register_at_the_locations_the_service_file_names() {
    let mut map = BTreeMap::new();
    crate::service::register(&mut map).unwrap();
    let registered: Vec<&str> = map.keys().copied().collect();
    let file = moqui_core::context::framework_dir().join("service/org/moqui/resource/CollabServices.xml");
    let text = std::fs::read_to_string(file).unwrap();
    let mut named: Vec<String> = text
        .split("location=\"")
        .skip(1)
        .filter_map(|rest| rest.split_once('"').map(|(location, _)| location.to_string()))
        .filter(|location| location.starts_with("moqui_collab::"))
        .collect();
    named.sort_unstable();
    named.dedup();
    assert_eq!(registered, named);
}

/// An update whose attribute value nests arrays far past any editor's, two bytes a level: yrs decoded a value by a
/// recursion once a level, so applying it overflowed the worker's stack and aborted the process. yrs at moqui's fork
/// (docs/Build-Test.md Forks) refuses a value nested deeper than 128, so the update is refused as not one, on a small
/// stack too (plans/archive/Security-Review-Medium.md SEC-TLS-95).
#[test]
fn an_update_nested_far_past_the_decode_limit_is_refused_on_a_small_stack() {
    use yrs::{Any, Xml};
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "deep");
    login("deep");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("DEEP")),
            ("description", Value::string("Deep")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("DEEP")),
            ("pageName", Value::string("Nested")),
            ("pageText", Value::string("Text.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let joined = super::join(&key, "deep", &[]).unwrap();
    let doc = client(&joined);
    // an attribute whose value is an array holding a marker string: [117 (array), 1 (length), 119 (string), 12, marker]
    let before = doc.transact().state_vector();
    {
        let fragment = doc.get_or_insert_xml_fragment(super::markdown::FRAGMENT);
        let mut txn = doc.transact_mut();
        let paragraph = fragment.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        paragraph.insert_attribute(&mut txn, "deep", Any::Array(vec![Any::from("NESTEDMARKER")].into()));
    }
    let plain = doc.transact().encode_state_as_update_v1(&before);
    let marker: Vec<u8> = [117, 1, 119, 12].iter().copied().chain(*b"NESTEDMARKER").collect();
    let at = plain
        .windows(marker.len())
        .position(|window| window == marker.as_slice())
        .expect("the attribute's value in the update");
    // the same update with the array nested 100,000 deep around the marker
    let mut nested = plain[..at].to_vec();
    for _ in 0..100_000 {
        nested.extend_from_slice(&[117, 1]);
    }
    nested.extend_from_slice(&marker[2..]);
    nested.extend_from_slice(&plain[at + marker.len()..]);
    // just past the limit is refused too, and the plain update is taken
    let mut past = plain[..at].to_vec();
    for _ in 0..129 {
        past.extend_from_slice(&[117, 1]);
    }
    past.extend_from_slice(&marker[2..]);
    past.extend_from_slice(&plain[at + marker.len()..]);
    // a quarter of a release worker's stack: yrs, built optimized and not incremental as a dependency from git, takes
    // about 2 KiB a level to read its 128 levels, so 256 KiB is not enough; 100,000 levels would need far more
    let sent = plain.clone();
    let applied = {
        let key = key.clone();
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                (
                    super::apply(&key, "deep", &nested).map_err(|refusal| refusal.code),
                    super::apply(&key, "deep", &past).map_err(|refusal| refusal.code),
                    super::apply(&key, "deep", &plain).map_err(|refusal| refusal.code),
                )
            })
            .unwrap()
            .join()
            .expect("no stack overflow")
    };
    assert_eq!((applied.0, applied.1), (Err(400), Err(400)));
    assert_eq!(applied.2.as_deref(), Ok(&sent[..]), "all of it was new");
    // the room is written and closed, as each test leaves the shared rooms
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// A state vector or an update of a few bytes that claims billions of clients or blocks: yrs reserved what was claimed
/// before reading it, which took gigabytes or failed to allocate, and a granted reservation of a hash map cost its size
/// in memory before the input ran out. yrs at moqui's fork reserves at most 1024 entries, so each is refused at the end
/// of its few bytes (plans/archive/Security-Review-Medium.md SEC-TLS-117).
#[test]
fn a_claimed_length_past_the_input_is_refused_at_its_end() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "claims");
    login("claims");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("CLAIMS")),
            ("description", Value::string("Claims")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("CLAIMS")),
            ("pageName", Value::string("Claimed")),
            ("pageText", Value::string("Text.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    // about 4 billion clients, each with a clock
    let vector = [0xff_u8, 0xff, 0xff, 0xff, 0x0f, 1];
    let refused = super::join(&key, "claims", &vector).unwrap_err();
    assert_eq!(refused.code, 400);
    assert!(refused.message.contains("end of buffer"), "{}", refused.message);
    super::join(&key, "claims", &[]).unwrap();
    // about 4 billion clients; one client with about 4 billion blocks
    for update in [
        [0xff_u8, 0xff, 0xff, 0xff, 0x0f, 0, 0, 0],
        [0x01, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0],
    ] {
        let refused = super::apply(&key, "claims", &update).unwrap_err();
        assert_eq!(refused.code, 400);
        assert!(refused.message.contains("end of buffer"), "{}", refused.message);
    }
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// SEC-TLS-111: a join whose state vector does not decode is no member, so the room still closes when it is left.
#[test]
fn a_refused_join_is_no_member() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "rejoin");
    login("rejoin");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("REJOIN")),
            ("description", Value::string("Rejoin")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("REJOIN")),
            ("pageName", Value::string("Kept")),
            ("pageText", Value::string("Text.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let bad = [0xff_u8; 11];
    assert_eq!(super::join(&key, "rejoin", &bad).unwrap_err().code, 400);
    super::tick();
    assert!(
        !super::open_documents().contains(&key),
        "the refused join left the room open"
    );
    let _ = super::take_events();
}

/// SEC-TLS-112: an editor's access is asked again by the tick once a minute old, and an answer the tick did not renew
/// is not used for an update.
#[test]
fn an_editors_access_is_asked_again_and_a_stale_answer_takes_no_update() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "recheck");
    login("recheck");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("RECHECK")),
            ("description", Value::string("Recheck")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("RECHECK")),
            ("pageName", Value::string("Kept")),
            ("pageText", Value::string("Text.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let joined = super::join(&key, "recheck", &[]).unwrap();
    let doc = client(&joined);
    super::age_grants(&key, super::ACCESS_STALE + std::time::Duration::from_secs(1));
    let typed = type_paragraph(&doc, "Late.");
    assert_eq!(super::apply(&key, "recheck", &typed).unwrap_err().code, 403);
    // the tick asks again: the editor may still change the page
    super::tick();
    super::apply(&key, "recheck", &typed).unwrap();
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// SEC-TLS-113: an update that would take the document's state past resource-facade@collab-max-state-bytes is refused.
#[test]
fn an_update_past_the_state_limit_is_refused() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "sizer");
    login("sizer");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("SIZER")),
            ("description", Value::string("Sizer")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("SIZER")),
            ("pageName", Value::string("Small")),
            ("pageText", Value::string("Text.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let joined = super::join(&key, "sizer", &[]).unwrap();
    let doc = client(&joined);
    let typed = type_paragraph(&doc, &"many words ".repeat(400));
    let setting = moqui_core::context::conf_env::env_name_of("resource-facade@collab-max-state-bytes");
    moqui_lib::env::set_property(&setting, "2048");
    let refused = super::apply(&key, "sizer", &typed);
    moqui_lib::env::clear_property(&setting);
    assert_eq!(refused.unwrap_err().code, 413);
    super::apply(&key, "sizer", &typed).unwrap();
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// SEC-TLS-112: a user who may no longer view the page is taken out at the tick's check (Revoked, then 409 on an
/// update), one who may view and not change is told (CanEdit false, then 403); a check that keeps failing takes the
/// member out once the answer is stale; and the answer goes with the user's last client.
#[test]
fn a_revoked_editor_is_dropped_and_a_lost_edit_is_told() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "revoked");
    login("revoked");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("REVOKE")),
            ("description", Value::string("Revoke")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("REVOKE")),
            ("pageName", Value::string("Kept")),
            ("pageText", Value::string("Text.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    // the wiki's answer as the test sets it, put back when the test ends, a panic included
    struct Answer;
    impl Drop for Answer {
        fn drop(&mut self) {
            *super::lock(&super::ACCESS_FOR_TEST) = None;
        }
    }
    let _answer = Answer;
    let set = |answer: Option<Result<(bool, bool), u16>>| *super::lock(&super::ACCESS_FOR_TEST) = answer;
    let joined = super::join(&key, "revoked", &[]).unwrap();
    let doc = client(&joined);
    let typed = type_paragraph(&doc, "Edit.");
    let _ = super::take_events();

    // view kept, edit lost
    set(Some(Ok((true, false))));
    super::age_grants(&key, super::ACCESS_RECHECK + std::time::Duration::from_secs(1));
    super::tick();
    assert!(super::take_events().iter().any(|event| matches!(event,
        super::Event::CanEdit { user_id, can_edit: false, .. } if user_id == "revoked")));
    assert_eq!(super::apply(&key, "revoked", &typed).unwrap_err().code, 403);

    // the check fails: kept until stale, then taken out
    set(Some(Err(500)));
    super::age_grants(&key, super::ACCESS_RECHECK + std::time::Duration::from_secs(1));
    super::tick();
    assert!(!super::take_events()
        .iter()
        .any(|event| matches!(event, super::Event::Revoked { .. })));
    super::age_grants(&key, super::ACCESS_STALE + std::time::Duration::from_secs(120));
    super::tick();
    assert!(super::take_events().iter().any(|event| matches!(event,
        super::Event::Revoked { user_id, .. } if user_id == "revoked")));
    assert_eq!(super::apply(&key, "revoked", &typed).unwrap_err().code, 409);

    // view lost: taken out at the check
    set(None);
    let again = super::join(&key, "revoked", &[]).unwrap();
    let _ = again;
    set(Some(Ok((false, false))));
    super::age_grants(&key, super::ACCESS_RECHECK + std::time::Duration::from_secs(1));
    super::tick();
    assert!(super::take_events().iter().any(|event| matches!(event,
        super::Event::Revoked { user_id, .. } if user_id == "revoked")));
    assert_eq!(super::apply(&key, "revoked", &typed).unwrap_err().code, 409);

    // the answer goes with the user's last client
    set(None);
    super::join(&key, "revoked", &[]).unwrap();
    super::leave_as(&key, Some("revoked"));
    assert_eq!(super::apply(&key, "revoked", &typed).unwrap_err().code, 409);
    super::leave(&key);
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

#[test]
fn board_versions_keep_the_scene_while_the_search_snapshot_has_its_words() {
    use serde_json::{json, Value as Json};
    let _serial = serial();
    let (ctx, facade) = setup_with_conf(BOARD_CONF);
    let _entered = ctx.enter();
    user(&facade, "artist");
    login("artist");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[("wikiSpaceId", Value::string("ARTS"))],
    );
    let scene = json!({"type":"excalidraw","version":2,"elements":[
        {"id":"label","type":"text","version":1,"versionNonce":7,"index":"a0","text":"Draft","x":1.5,"y":2}
    ],"appState":{"viewBackgroundColor":"#ffffff"},"files":{}});
    let saved = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("ARTS")),
            ("pageName", Value::string("Sketch")),
            ("wikiType", Value::string("excalidraw")),
            ("pageText", Value::string(scene.to_string())),
        ],
    );
    let id = to_plain_string(saved.get("wikiPageId").unwrap());
    let key = format!("WikiPage:{id}");
    let document = client(&super::join(&key, "artist", &[]).unwrap());
    assert_eq!(super::board::search_text(&document), "Draft");
    // An inline image is refused before it changes the server's document or clocks.
    // A concurrent valid edit can still be saved after that refusal.
    let invalid = Doc::new();
    let files = invalid.get_or_insert_map("files");
    yrs::Map::insert(
        &files,
        &mut invalid.transact_mut(),
        "inline",
        yrs::Any::from_json(r#"{"dataURL":"data:image/png;base64,AA=="}"#).unwrap(),
    );
    let bad = invalid.transact().encode_state_as_update_v1(&StateVector::default());
    assert_eq!(super::apply(&key, "artist", &bad).unwrap_err().code, 422);
    let rejected = super::room_of(&key).unwrap();
    let rejected = moqui_lib::sync::lock(&rejected);
    assert_eq!(super::board::render(&rejected.doc), super::board::render(&document));
    drop(rejected);
    let before = document.transact().state_vector();
    let mut edit = scene;
    edit["elements"][0]["version"] = json!(2);
    edit["elements"][0]["text"] = json!("Final <caption>");
    super::board::seed(&document, &edit.to_string()).unwrap();
    super::apply(&key, "artist", &document.transact().encode_state_as_update_v1(&before)).unwrap();
    let version = super::save(&key, Some("Meeting notes")).unwrap().unwrap();
    let text = page_text("ARTS", "Sketch");
    let saved: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(saved["elements"][0]["text"], "Final <caption>");
    assert_eq!(saved["elements"][0]["x"], 1.5);
    let persisted = super::stored(&key).unwrap().unwrap();
    assert_eq!(
        persisted.get("snapshotText").map(to_plain_string).as_deref(),
        Some("Final <caption>")
    );
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfoById",
        &[("wikiPageId", Value::string(&id))],
    );
    let location = super::text(&info, "pageLocation");
    assert!(location.ends_with("Sketch.excalidraw"));
    let stem = location.strip_suffix(".excalidraw").unwrap();
    let preview = ctx
        .factory()
        .resource()
        .location_text(&format!("{stem}/_attachments/_board-{version}.svg"))
        .unwrap();
    assert!(preview.contains("Final &lt;caption&gt;"), "{preview}");
    super::leave_as(&key, Some("artist"));
    super::tick();
}

#[test]
fn a_dirty_room_cannot_recreate_a_deleted_document() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "retired");
    login("retired");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("REMOVE")),
            ("description", Value::string("Removed room")),
        ],
    );
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("REMOVE")),
            ("pageName", Value::string("Sketch")),
            ("pageText", Value::string("Before")),
        ],
    );
    let page_id = to_plain_string(&page["wikiPageId"]);
    let key = format!("WikiPage:{page_id}");
    let joined = super::join(&key, "retired", &[]).unwrap();
    super::apply(&key, "retired", &type_paragraph(&client(&joined), "Unflushed")).unwrap();
    let room = super::room_of(&key).unwrap();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(super::COLLAB_DOCUMENT)
        .unwrap()
        .eq("documentKey", Value::string(&key))
        .delete_all()
        .unwrap();
    // The deleting transaction has dropped the document. A worker that had
    // retained the room before the next tick must not insert its snapshot again.
    assert!(super::flush(&key, &room).is_err());
    super::tick();
    assert!(super::room_of(&key).is_none());
    assert!(super::stored(&key).unwrap().is_none());
    assert!(super::take_events().iter().any(|event| matches!(event, super::Event::Revoked {document_key,user_id} if document_key == &key && user_id == "retired")));
}

/// A meeting member's frames are answered from the room's grant, with no grant service call per frame: asked at the
/// join and by the tick every 10 seconds, or at the next tick once the call changed (`recheck_meeting`, the
/// `collab-recheck` topic), which tells a lost edit right and drops a member who lost the board.
#[test]
fn a_meeting_grant_is_answered_in_memory_and_asked_again_when_the_call_changes() {
    use serde_json::json;
    use std::sync::atomic::Ordering;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "convener");
    login("convener");
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[("wikiSpaceId", Value::string("MEET"))],
    );
    let scene = json!({"type":"excalidraw","version":2,"elements":[
        {"id":"note","type":"text","version":1,"versionNonce":3,"index":"a0","text":"Agenda"}
    ],"appState":{},"files":{}});
    let saved = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("MEET")),
            ("pageName", Value::string("Board")),
            ("wikiType", Value::string("excalidraw")),
            ("pageText", Value::string(scene.to_string())),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(saved.get("wikiPageId").unwrap()));
    struct Answer;
    impl Drop for Answer {
        fn drop(&mut self) {
            *super::lock(&super::meeting::MEETING_GRANT_FOR_TEST) = None;
        }
    }
    let _answer = Answer;
    let set = |answer: Result<(bool, bool), u16>| *super::lock(&super::meeting::MEETING_GRANT_FOR_TEST) = Some(answer);
    let asked = || super::meeting::MEETING_GRANTS_ASKED.load(Ordering::SeqCst);
    set(Ok((true, true)));
    let meeting = super::Meeting {
        call_id: "MEETCALL".into(),
        leg_id: "LEG1".into(),
        user_id: "convener".into(),
        credential: None,
    };
    let actor = meeting.key();
    let before = asked();
    let joined = super::join_scoped(&key, "convener", &[], Some(meeting)).unwrap();
    assert!(joined.can_edit);
    assert_eq!(asked(), before + 1, "the join asks once");

    // frames and an update go by the grant in memory; a tick within 10 seconds asks nothing
    let document = client(&joined);
    assert!(super::meeting_allows(&key, &actor, false));
    assert!(super::meeting_allows(&key, &actor, true));
    // answered, and a member's leave taken, while the room is held over an update
    let room = super::room_of(&key).unwrap();
    let held = super::lock(&room);
    let (tell, told) = std::sync::mpsc::channel();
    let (doc, who) = (key.clone(), actor.clone());
    std::thread::spawn(move || {
        let allows = super::meeting_allows(&doc, &who, true);
        super::follows(&doc, true);
        super::follows(&doc, false);
        super::leave_as(&doc, Some("nobody"));
        let _ = tell.send(allows);
    });
    assert_eq!(told.recv_timeout(std::time::Duration::from_secs(5)), Ok(true));
    super::lock(&held.present).members += 1;
    drop(held);
    assert!(
        !super::meeting_allows(&key, "\0meeting/OTHER/LEG1", false),
        "no grant, no frames"
    );
    let before_edit = document.transact().state_vector();
    let mut edit = scene.clone();
    edit["elements"][0]["version"] = json!(2);
    edit["elements"][0]["text"] = json!("Agenda, revised");
    super::board::seed(&document, &edit.to_string()).unwrap();
    super::apply(
        &key,
        &actor,
        &document.transact().encode_state_as_update_v1(&before_edit),
    )
    .unwrap();
    super::tick();
    super::recheck_meeting("ANOTHERCALL");
    super::tick();
    assert_eq!(asked(), before + 1, "no grant call per frame or per tick");
    let _ = super::take_events();

    // a stale grant allows nothing; the tick past 10 seconds asks again
    super::age_grants(&key, super::ACCESS_STALE + std::time::Duration::from_secs(1));
    assert!(!super::meeting_allows(&key, &actor, false));
    super::tick();
    assert_eq!(asked(), before + 2);
    assert!(super::meeting_allows(&key, &actor, false));

    // the call changed: drawing turned off, told at the next tick
    set(Ok((true, false)));
    super::recheck_meeting("MEETCALL");
    super::tick();
    assert_eq!(asked(), before + 3);
    assert!(super::take_events().iter().any(|event| matches!(event,
        super::Event::CanEdit { user_id, can_edit: false, .. } if *user_id == actor)));
    assert!(super::meeting_allows(&key, &actor, false));
    assert!(!super::meeting_allows(&key, &actor, true));
    assert_eq!(super::apply(&key, &actor, &[0, 0]).unwrap_err().code, 403);

    // the leg left: dropped at the next tick
    set(Ok((false, false)));
    super::recheck_meeting("MEETCALL");
    super::tick();
    assert!(super::take_events().iter().any(|event| matches!(event,
        super::Event::Revoked { user_id, .. } if *user_id == actor)));
    assert!(!super::meeting_allows(&key, &actor, false));
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// A board page in a space of its own, and its document key.
fn board_page(space: &str, scene: &serde_json::Value) -> String {
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[("wikiSpaceId", Value::string(space))],
    );
    let saved = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string(space)),
            ("pageName", Value::string("Board")),
            ("wikiType", Value::string("excalidraw")),
            ("pageText", Value::string(scene.to_string())),
        ],
    );
    format!("WikiPage:{}", to_plain_string(saved.get("wikiPageId").unwrap()))
}

/// A client's change to a board: `edit` seeded over what it has, the update it sends.
fn board_edit(doc: &Doc, edit: &serde_json::Value) -> Vec<u8> {
    let before = doc.transact().state_vector();
    super::board::seed(doc, &edit.to_string()).unwrap();
    doc.transact().encode_state_as_update_v1(&before)
}

fn room_render(key: &str) -> String {
    super::board::render(&super::lock(&super::room_of(key).unwrap()).doc)
}

/// SEC-TLS-113: a board update past board@max-update-bytes, or one that takes the document past
/// board@max-document-bytes, is refused (413); an update that is not one leaves the room as it was, and the next good
/// update is taken.
#[test]
fn a_board_holds_its_update_and_document_limits_and_survives_a_malformed_update() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "limiter");
    login("limiter");
    let scene = json!({"type":"excalidraw","elements":[{"id":"a","type":"text","text":"Start","index":"a0","version":1}],"files":{}});
    let key = board_page("LIMITS", &scene);
    let document = client(&super::join(&key, "limiter", &[]).unwrap());
    let before = room_render(&key);
    assert_eq!(
        super::apply(&key, "limiter", &[0xff, 0x01, 0x02]).unwrap_err().code,
        400
    );
    assert_eq!(room_render(&key), before, "the malformed update changed nothing");
    let big = json!({"type":"excalidraw","elements":[
        {"id":"b","type":"text","text":"x".repeat(3000),"index":"a1","version":1}
    ]});
    let large = board_edit(&document, &big);
    let limited = |selector: &str| {
        let setting = moqui_core::context::conf_env::env_name_of(selector);
        moqui_lib::env::set_property(&setting, "1024");
        let refused = super::apply(&key, "limiter", &large);
        moqui_lib::env::clear_property(&setting);
        refused.unwrap_err().code
    };
    assert_eq!(limited("board@max-update-bytes"), 413);
    assert_eq!(limited("board@max-document-bytes"), 413);
    super::apply(&key, "limiter", &large).unwrap();
    assert!(
        super::snapshot(&key).unwrap().contains("xxx"),
        "the next good update is taken"
    );
    super::leave_as(&key, Some("limiter"));
    super::tick();
    let _ = super::take_events();
}

/// Board updates that each wait for one the server never got show nothing, and are kept for when it comes: they count
/// against board@max-document-bytes too, are written with the board, and their editor is among its writers.
#[test]
fn board_updates_that_wait_for_another_count_against_the_documents_limit() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "waiter");
    login("waiter");
    let key = board_page("WAITING", &json!({"type":"excalidraw","elements":[],"files":{}}));
    let document = client(&super::join(&key, "waiter", &[]).unwrap());
    let mut drawn = (0..12).map(|n| {
        // each value of one setting takes the place of the one before it, so it waits for that
        let background = format!("{}{n}", "x".repeat(1000));
        let scene = json!({"type":"excalidraw","elements":[],"appState":{"viewBackgroundColor":background}});
        board_edit(&document, &scene)
    });
    let _never_sent = drawn.next();
    let before = room_render(&key);
    let setting = moqui_core::context::conf_env::env_name_of("board@max-document-bytes");
    moqui_lib::env::set_property(&setting, "8192");
    let codes: Vec<u16> = drawn
        .map(|update| super::apply(&key, "waiter", &update).map_or_else(|refusal| refusal.code, |_| 200))
        .collect();
    moqui_lib::env::clear_property(&setting);
    assert_eq!((codes[0], codes[codes.len() - 1]), (200, 413), "{codes:?}");
    assert_eq!(room_render(&key), before, "nothing of them shows");
    let room = super::room_of(&key).unwrap();
    {
        let room = super::lock(&room);
        assert!(room.dirty.is_some() && room.unsaved.contains("waiter"));
    }
    super::leave_as(&key, Some("waiter"));
    super::tick();
    let _ = super::take_events();
}

/// A client that joins again and sends all it has, which the document holds, changes nothing: no byte more is counted, the
/// room is not to be written for it, and it makes no one a writer of the next version.
#[test]
fn an_update_the_board_holds_already_counts_for_nothing() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "again");
    login("again");
    let key = board_page("AGAIN", &json!({"type":"excalidraw","elements":[],"files":{}}));
    let document = client(&super::join(&key, "again", &[]).unwrap());
    let scene =
        json!({"type":"excalidraw","elements":[{"id":"a","type":"text","text":"Once","index":"a0","version":1}]});
    assert!(!super::apply(&key, "again", &board_edit(&document, &scene))
        .unwrap()
        .is_empty());
    let room = super::room_of(&key).unwrap();
    let counted = {
        let mut room = super::lock(&room);
        room.unsaved.clear();
        room.dirty = None;
        room.state_bytes
    };
    let whole = document.transact().encode_state_as_update_v1(&StateVector::default());
    assert!(super::apply(&key, "again", &whole).unwrap().is_empty());
    {
        let room = super::lock(&room);
        assert!(room.unsaved.is_empty() && room.dirty.is_none());
        assert_eq!(room.state_bytes, counted);
    }
    // the same of one that waits for another: it counts once, and one more that waits counts too
    let drawn = ["one", "two", "six"].map(|background| {
        let scene = json!({"type":"excalidraw","elements":[],"appState":{"viewBackgroundColor":background}});
        board_edit(&document, &scene)
    });
    let counts = |update: &[u8]| {
        assert!(super::apply(&key, "again", update).unwrap().is_empty());
        let mut room = super::lock(&room);
        let marked = (
            room.dirty.take().is_some(),
            !std::mem::take(&mut room.unsaved).is_empty(),
        );
        assert_eq!(marked.0, marked.1);
        marked.0
    };
    assert_eq!(
        [1, 1, 2, 2, 1].map(|at| counts(&drawn[at])),
        [true, false, true, false, false]
    );
    super::lock(&room).touched();
    super::leave_as(&key, Some("again"));
    super::tick();
    let _ = super::take_events();
}

/// A service that writes a board (an old version restored) is refused while the board is open or has changes in no version yet,
/// as the open one would write over it; one that writes what is there already is not, nor the save of the board itself.
#[test]
fn a_board_is_not_written_by_another_while_it_is_open() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "restorer");
    login("restorer");
    let scene = |text: &str, version: i64| json!({"type":"excalidraw","elements":[{"id":"a","type":"text","text":text,"index":"a0","version":version}],"files":{}});
    let key = board_page("RESTORE", &scene("Old", 1));
    let page_id = key.strip_prefix("WikiPage:").unwrap();
    let first = page_text("RESTORE", "Board");
    let write = |text: &str| {
        let parameters = [
            ("wikiSpaceId", "RESTORE"),
            ("wikiPageId", page_id),
            ("pageName", "Board"),
            ("pageText", text),
        ];
        let parameters = parameters
            .map(|(name, value)| (name.to_string(), Value::string(value)))
            .into();
        let options = moqui_core::service::call::CallOptions {
            disable_authz: true,
            ..Default::default()
        };
        let name = "org.moqui.resource.WikiServices.update#WikiPage";
        let out = moqui_core::service::call::sync_with(name, &parameters, &options).unwrap();
        ExecutionContext::with_current(|ec| {
            let said = ec.message().errors().join("; ");
            ec.message().clear_errors();
            (
                said,
                out.get("conflict")
                    .is_some_and(|conflict| to_plain_string(conflict) == "true"),
            )
        })
        .unwrap()
    };
    let written = (String::new(), false);
    let refused = |(said, conflict): (String, bool)| said.contains("whiteboard is open") && conflict;
    // nobody can close it: it is to be opened and saved
    let left = |(said, conflict): (String, bool)| said.contains("Open it and save it") && conflict;

    let document = client(&super::join(&key, "restorer", &[]).unwrap());
    assert!(
        refused(write(&scene("Restored", 9).to_string())),
        "nothing drawn, but open"
    );
    assert_eq!(write(&first), written, "what is there already");
    super::apply(&key, "restorer", &board_edit(&document, &scene("New", 2))).unwrap();
    assert!(super::save(&key, None).unwrap().is_some(), "its own save");
    assert!(page_text("RESTORE", "Board").contains("New"));
    // drawn on again, and left on a server that has not made its version yet
    super::apply(&key, "restorer", &board_edit(&document, &scene("Newer", 3))).unwrap();
    super::flush(&key, &super::room_of(&key).unwrap()).unwrap();
    let room = super::lock(super::rooms()).remove(&key).unwrap();
    assert!(left(write(&first)));
    super::lock(super::rooms()).insert(key.clone(), room);
    super::leave_as(&key, Some("restorer"));
    super::tick();
    assert!(super::room_of(&key).is_none());
    assert!(page_text("RESTORE", "Board").contains("Newer"));
    assert_eq!(write(&first), written);
    assert_eq!(page_text("RESTORE", "Board"), first);
    let _ = super::take_events();
}

/// A board room that closes with every change in a version has its row's state cleared, and the next join seeds the
/// board from the saved scene: its edit is there, and its deleted element stays deleted though a client that still
/// holds it sends it again.
#[test]
fn a_closed_board_is_seeded_again_from_its_saved_scene() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "compactor");
    login("compactor");
    let scene = json!({"type":"excalidraw","elements":[
        {"id":"keep","type":"text","text":"Keep","index":"a0","version":1,"versionNonce":1},
        {"id":"drop","type":"text","text":"Drop","index":"a1","version":1,"versionNonce":1}
    ],"files":{}});
    let key = board_page("COMPACT", &scene);
    let document = client(&super::join(&key, "compactor", &[]).unwrap());
    let edit = json!({"type":"excalidraw","elements":[
        {"id":"keep","type":"text","text":"Kept","index":"a0","version":2,"versionNonce":1},
        {"id":"drop","type":"text","text":"Drop","index":"a1","version":2,"versionNonce":1,"isDeleted":true}
    ]});
    super::apply(&key, "compactor", &board_edit(&document, &edit)).unwrap();
    super::leave_as(&key, Some("compactor"));
    super::tick();
    assert!(super::room_of(&key).is_none(), "the room closed");
    let row = super::stored(&key).unwrap().unwrap();
    assert!(super::bytes_of(&row, "stateData").is_empty(), "its state was cleared");
    let again = client(&super::join(&key, "compactor", &[]).unwrap());
    assert_eq!(super::board::search_text(&again), "Kept");
    let stale = Doc::new();
    super::board::seed(&stale, &scene.to_string()).unwrap();
    let everything = stale.transact().encode_state_as_update_v1(&StateVector::default());
    super::apply(&key, "compactor", &everything).unwrap();
    assert_eq!(super::snapshot(&key).unwrap(), "Kept");
    super::leave_as(&key, Some("compactor"));
    super::tick();
    let _ = super::take_events();
}

/// A room's space changed (a member left its chat room, the room was archived): the editors of its boards open here are
/// asked again at the next tick, not a minute later (`recheck_space`). A board whose last editor can no longer save it
/// still closes when its last member leaves, its state kept in the row for the next save.
#[test]
fn a_space_recheck_asks_its_editors_again_and_a_board_closes_when_no_editor_can_save_it() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "roomowner");
    login("roomowner");
    let scene = json!({"type":"excalidraw","elements":[{"id":"a","type":"text","text":"Start","index":"a0","version":1}],"files":{}});
    let key = board_page("ROOMBRD", &scene);
    struct Answer;
    impl Drop for Answer {
        fn drop(&mut self) {
            *super::lock(&super::ACCESS_FOR_TEST) = None;
        }
    }
    let _answer = Answer;
    let set = |answer: Option<Result<(bool, bool), u16>>| *super::lock(&super::ACCESS_FOR_TEST) = answer;
    set(Some(Ok((true, true))));
    // an editor with no account here: no version can be saved as them
    let joined = super::join(&key, "departed", &[]).unwrap();
    let doc = client(&joined);
    let mut edit = scene.clone();
    edit["elements"][0]["version"] = json!(2);
    edit["elements"][0]["text"] = json!("Changed");
    super::apply(&key, "departed", &board_edit(&doc, &edit)).unwrap();
    super::tick();
    let _ = super::take_events();

    // another space's change asks nothing; this one's tells the lost edit right at once
    set(Some(Ok((true, false))));
    super::recheck_space("OTHERBRD");
    super::tick();
    assert!(!super::take_events()
        .iter()
        .any(|event| matches!(event, super::Event::CanEdit { .. })));
    super::recheck_space("ROOMBRD");
    super::tick();
    assert!(super::take_events().iter().any(|event| matches!(event,
        super::Event::CanEdit { user_id, can_edit: false, .. } if user_id == "departed")));

    // the last member leaves: the save as them fails, the room closes anyway, and the change waits in the row
    super::leave_as(&key, Some("departed"));
    super::tick();
    assert!(super::room_of(&key).is_none(), "a room no editor can save still closes");
    super::stored(&key).unwrap().expect("the state is kept");
    // the unsaved editor is a CollabDocumentEditor row of the document (D2), read back through the join
    assert!(super::stored_editors(&key).unwrap().contains("departed"));
    set(None);
    super::join(&key, "roomowner", &[]).unwrap();
    assert!(room_render(&key).contains("Changed"), "the next join has the change");
    super::leave(&key);
    super::tick();
    let _ = super::take_events();
}

/// The elements of the board `key` by id, as [`super::read_board`] tells them.
fn board_elements(key: &str, user_id: &str) -> BTreeMap<String, serde_json::Value> {
    let (scene, _) = super::read_board(key, user_id, None).unwrap();
    let scene: serde_json::Value = serde_json::from_str(&scene).unwrap();
    scene["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|el| (el["id"].as_str().unwrap().to_string(), el.clone()))
        .collect()
}

fn written(edit: super::BoardEdit) -> Vec<serde_json::Value> {
    match edit {
        super::BoardEdit::Written(elements) => elements,
        super::BoardEdit::ChangedSince(ids) => panic!("changed since: {ids:?}"),
    }
}

/// Two people draw on a board while a tool changes it: each client gets the tool's elements, above the others, and the
/// tool's change of an element that one of them changed since it read the board writes nothing. What a board may not hold
/// is refused whole, a link too, and so is a user who may not change it.
#[test]
fn a_tool_s_edit_of_a_board_reaches_its_editors_and_never_writes_over_theirs() {
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    for id in ["ana", "ben", "eve"] {
        user(&facade, id);
    }
    login("ana");
    let scene = json!({"type":"excalidraw","elements":[
        {"id":"a","type":"rectangle","x":0,"index":"a0","version":3,"versionNonce":7},
        {"id":"b","type":"rectangle","x":50,"index":"a1","version":1,"versionNonce":1}
    ],"files":{}});
    let key = board_page("TOOLED", &scene);
    let (ana, ben) = (
        client(&super::join(&key, "ana", &[]).unwrap()),
        client(&super::join(&key, "ben", &[]).unwrap()),
    );
    let read = board_elements(&key, "ana");
    let _ = super::take_events();

    // ben moves b after the tool read the board
    let moved = json!({"type":"excalidraw","elements":[{"id":"b","type":"rectangle","x":90,"index":"a1","version":2,"versionNonce":5}]});
    let moved = board_edit(&ben, &moved);
    super::apply(&key, "ben", &moved).unwrap();
    let mut a = read["a"].clone();
    a["x"] = json!(10);
    let mut b = read["b"].clone();
    b["x"] = json!(20);
    let new = json!({"id":"n","type":"text","text":"New","x":5,"link":"https://example.com/n"});
    let refused = super::edit_board(&key, "ana", &[a.clone(), b, new.clone()], None).unwrap();
    assert_eq!(refused, super::BoardEdit::ChangedSince(vec!["b".to_string()]));
    let taken = json!({"id":"a","type":"text","text":"Mine"});
    assert_eq!(
        super::edit_board(&key, "ana", &[taken], None).unwrap(),
        super::BoardEdit::ChangedSince(vec!["a".to_string()]),
        "an id the board has is no new element"
    );
    assert_eq!(updates_for(&key).len(), 0, "a refused edit sends nothing");
    assert!(!board_elements(&key, "ana").contains_key("n"));

    let wrote = written(super::edit_board(&key, "ana", &[a, new], None).unwrap());
    assert_eq!((&wrote[0]["version"], &wrote[0]["index"]), (&json!(4), &json!("a0")));
    assert_eq!((&wrote[1]["version"], &wrote[1]["index"]), (&json!(1), &json!("a2")));
    let sent = updates_for(&key);
    assert_eq!(sent.len(), 1);
    ana.transact_mut()
        .apply_update(Update::decode_v1(&moved).unwrap())
        .unwrap();
    for doc in [&ana, &ben] {
        doc.transact_mut()
            .apply_update(Update::decode_v1(&sent[0]).unwrap())
            .unwrap();
        assert_eq!(super::board::render(doc), room_render(&key));
    }
    let now = board_elements(&key, "ana");
    assert_eq!(
        (now["a"]["x"].as_f64(), now["b"]["x"].as_f64()),
        (Some(10.0), Some(90.0))
    );
    assert_eq!(now["n"]["text"], "New");

    let before = room_render(&key);
    for (bad, code) in [
        (json!({"id":"p","type":"iframe"}), 422),
        (json!({"id":"p","type":"rectangle","link":"javascript:alert(1)"}), 422),
        (
            json!({"id":"p","type":"rectangle","customData":{"generationData":{"html":"<b>"}}}),
            422,
        ),
        (json!({"id":"p","type":"text","text":"x".repeat(1 << 20)}), 413),
    ] {
        let fine = json!({"id":"fine","type":"ellipse"});
        let refused = super::edit_board(&key, "ana", &[fine, bad], None).unwrap_err();
        assert_eq!(refused.code, code, "{}", refused.message);
    }
    struct Answer;
    impl Drop for Answer {
        fn drop(&mut self) {
            *super::lock(&super::ACCESS_FOR_TEST) = None;
        }
    }
    let answer = Answer;
    *super::lock(&super::ACCESS_FOR_TEST) = Some(Ok((true, false)));
    let shape = json!({"id":"e","type":"ellipse"});
    assert_eq!(
        super::edit_board(&key, "eve", std::slice::from_ref(&shape), None)
            .unwrap_err()
            .code,
        403
    );
    *super::lock(&super::ACCESS_FOR_TEST) = Some(Ok((false, false)));
    assert_eq!(super::edit_board(&key, "eve", &[shape], None).unwrap_err().code, 404);
    assert_eq!(super::read_board(&key, "eve", None).unwrap_err().code, 404);
    drop(answer);
    assert_eq!(room_render(&key), before, "a refused edit changes nothing");
    super::leave_as(&key, Some("ana"));
    super::leave_as(&key, Some("ben"));
}

/// A board nobody has open: reading it writes nothing, and a group of a tool's edits, within the fence of the board, is
/// one version, whose note names Assist for the user. Its state is in its row before that.
#[test]
fn a_tool_s_edits_of_a_closed_board_are_one_version_that_names_assist() {
    use moqui_core::entity::fence;
    use serde_json::json;
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "ana");
    login("ana");
    let scene = json!({"type":"excalidraw","elements":[],"files":{}});
    let key = board_page("CLOSED", &scene);
    let page_id = key.strip_prefix("WikiPage:").unwrap().to_string();
    {
        let _read = fence::enter("a read");
        assert!(board_elements(&key, "ana").is_empty());
        assert!(
            super::edit_board(&key, "ana", &[json!({"id":"x","type":"ellipse"})], None)
                .unwrap_err()
                .message
                .contains("a change of an open document")
        );
    }
    assert!(
        super::stored(&key).unwrap().is_none() && super::room_of(&key).is_none(),
        "a read keeps nothing"
    );

    let edit = |id: &str| {
        let tool = fence::enter_document("a tool", fence::Document::new("wikiPageId", &page_id));
        let changes = fence::live_changes();
        let shape = json!({"id":id,"type":"text","text":id});
        let edited = moqui_core::screen::agent_tools::as_agent(|| super::edit_board(&key, "ana", &[shape], None));
        written(edited.unwrap());
        assert_eq!(fence::live_changes(), changes + 1);
        assert_eq!(tool.violations(), vec![]);
    };
    edit("one");
    super::lock(&super::room_of(&key).unwrap()).changed_at -= super::FLUSH_AFTER;
    super::tick();
    assert!(super::room_of(&key).is_some(), "it waits for the next call");
    assert!(
        super::stored_editors(&key).unwrap().contains("assist:ana"),
        "its state is kept meanwhile"
    );
    edit("two");
    super::tick();
    assert!(
        page_text("CLOSED", "Board").contains("\"elements\":[]"),
        "no version yet"
    );
    super::lock(&super::room_of(&key).unwrap()).held_until = Some(std::time::Instant::now());
    super::tick();
    assert!(super::room_of(&key).is_none(), "saved and closed");
    let saved = page_text("CLOSED", "Board");
    assert!(saved.contains("one") && saved.contains("two"));
    let history = call(
        "org.moqui.resource.WikiServices.get#WikiPageHistory",
        &[("wikiPageId", Value::string(&page_id))],
    );
    let Some(Value::List(versions)) = history.get("versionList") else {
        panic!("no versions")
    };
    let notes: Vec<String> = versions
        .iter()
        .map(|version| match version {
            Value::Map(version) => version.get("note").map(to_plain_string).unwrap_or_default(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(
        notes.contains(&"Edited by Assist for ana Example".to_string()),
        "{notes:?}"
    );
    assert_eq!(super::editor_name("ana"), "ana Example");

    // a board of a call: the call's grant is what is asked, the version is the host's and its note says who drew
    user(&facade, "host");
    let meeting = super::Meeting {
        call_id: "CALL".to_string(),
        leg_id: "LEG".to_string(),
        user_id: "host".to_string(),
        credential: None,
    };
    let grant = |answer| *super::lock(&super::meeting::MEETING_GRANT_FOR_TEST) = answer;
    grant(Some(Ok((true, false))));
    let shape = || [json!({"id":"call","type":"ellipse"})];
    let refused = super::edit_board(&key, "ana", &shape(), Some(&meeting));
    grant(Some(Ok((true, true))));
    let drawn = moqui_core::screen::agent_tools::as_agent(|| super::edit_board(&key, "ana", &shape(), Some(&meeting)));
    grant(None);
    assert_eq!(refused.unwrap_err().code, 403);
    written(drawn.unwrap());
    let room = super::room_of(&key).unwrap();
    assert!(super::lock(&room).unsaved.contains("host"));
    assert!(super::lock(&room).meeting_names.contains("Assist for ana Example"));
    let _ = super::take_events();
}

/// The version is made when the last who edits leaves, and those who show the page are told whose save it was.
#[test]
fn what_was_written_is_saved_when_the_last_who_edits_leaves_though_others_still_follow() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    call("org.moqui.resource.WikiServices.ensure#UserNotesSpace", &[]);
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("NOTES_alice")),
            ("pageName", Value::string("Followed")),
            ("pageText", Value::string("Before.\n")),
        ],
    );
    let key = format!("WikiPage:{}", to_plain_string(page.get("wikiPageId").unwrap()));
    let editor = client(&super::join(&key, "alice", &[]).unwrap());
    super::join(&key, "alice", &[]).unwrap();
    super::follows(&key, true);
    super::apply(&key, "alice", &type_paragraph(&editor, "Written.")).unwrap();
    super::tick();
    assert!(!page_text("NOTES_alice", "Followed").contains("Written."));
    let watches = facade.watches();
    let id = [("wikiPageId".into(), page.get("wikiPageId").unwrap().clone())].into();
    let record = record_key(&facade, "moqui.resource.wiki.WikiPage", &id)
        .unwrap()
        .unwrap();
    let tab = TabKey {
        user: "alice".into(),
        tab: "tab".into(),
    };
    let part = Part {
        key: tab.clone(),
        credential: Credential::Session("s".into()),
        scope: "page".into(),
        load: 1,
    };
    assert!(watches.register(part, watches.seen_now(vec![(record, 1)], Vec::new())));
    let live = Live {
        visible: true,
        scopes: vec![("page".into(), 1)],
        up_to: 1,
        ..Live::default()
    };
    watches.show(tab, Credential::Session("s".into()), 1, live);
    super::leave_as(&key, Some("alice"));
    super::tick();
    assert!(page_text("NOTES_alice", "Followed").contains("Written."));
    let news = watches.take_news();
    let part = &news[0].scopes[0];
    assert!(!part.changed && !part.own, "{part:?}");
    assert_eq!(part.documents, [std::sync::Arc::from(key.as_str())]);
    let saves = || {
        let saved = |event: &super::Event| matches!(event, super::Event::Saved { .. });
        super::take_events().iter().filter(|event| saved(event)).count()
    };
    assert_eq!(saves(), 1);
    super::tick();
    assert_eq!(saves(), 0, "once");
    assert!(super::room_of(&key).is_some(), "it is open for the one who follows");
    super::follows(&key, false);
    super::leave_as(&key, Some("alice"));
    super::tick();
    assert!(super::room_of(&key).is_none());
}

/// A page edited on two servers of a cluster: no version is made while someone edits it on either, and the one after is of
/// both and names both.
#[test]
fn a_page_edited_on_two_servers_is_one_version_made_when_the_last_has_left() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let space = [
        ("wikiSpaceId", Value::string("PAIR")),
        ("description", Value::string("Pair")),
    ];
    call("org.moqui.resource.WikiServices.create#WikiSpace", &space);
    let page = [
        ("wikiSpaceId", Value::string("PAIR")),
        ("pageName", Value::string("Two")),
        ("pageText", Value::string("Before.\n")),
    ];
    let page = call("org.moqui.resource.WikiServices.update#WikiPage", &page);
    let page_id = page.get("wikiPageId").unwrap().clone();
    let key = format!("WikiPage:{}", to_plain_string(&page_id));
    let elsewhere = [key.clone()].into();
    let write = |user_id: &str, words: &str| {
        let editor = client(&super::join(&key, user_id, &[]).unwrap());
        super::apply(&key, user_id, &type_paragraph(&editor, words)).unwrap();
    };

    // alice's server: bob edits on the other one, whether she only looks on or has left
    write("alice", "From alice.");
    super::follows(&key, true);
    super::tick_beside(&elsewhere);
    super::follows(&key, false);
    super::leave_as(&key, Some("alice"));
    super::tick_beside(&elsewhere);
    assert_eq!(page_text("PAIR", "Two"), "Before.\n");
    let room = super::room_of(&key).expect("open until bob has left too");
    super::flush(&key, &room).unwrap();
    assert_eq!(super::stored_editors(&key).unwrap(), ["alice".to_string()].into());

    // bob's, which does not know of her
    super::lock(&room).unsaved.clear();
    write("bob", "From bob.");
    super::flush(&key, &room).unwrap();
    assert_eq!(super::stored_editors(&key).unwrap().len(), 2, "hers is kept");
    super::leave_as(&key, Some("bob"));
    super::tick();
    assert!(super::room_of(&key).is_none());
    let text = page_text("PAIR", "Two");
    assert!(text.contains("From alice.") && text.contains("From bob."), "{text}");
    assert!(super::stored_editors(&key).unwrap().is_empty());
    let versions = facade
        .find("moqui.resource.wiki.WikiPageHistory")
        .unwrap()
        .eq("wikiPageId", page_id)
        .order_by("historySeqId", true)
        .list()
        .unwrap();
    assert_eq!(versions.values().len(), 2, "the page made, and one of what both wrote");
    let note = versions.values()[0].get("versionNote").map(to_plain_string);
    assert_eq!(note.as_deref(), Some("Edited together by alice Example, bob Example"));
}

/// plans/archive/Autofill-Tools.md §3.10: a capture appended to a page open in the co-editor goes into the document, reaches
/// its clients and the next save, and so is not written over; a page not open here is left to the caller; a user who
/// may not change the page is refused.
#[test]
fn a_capture_appended_to_an_open_page_reaches_its_editors_and_the_next_save() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    // alice's private notes space: bob may not change it
    call("org.moqui.resource.WikiServices.ensure#UserNotesSpace", &[]);
    let page = call(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", Value::string("NOTES_alice")),
            ("pageName", Value::string("Reading")),
            ("pageText", Value::string("# Reading\n\nMy notes.\n")),
        ],
    );
    let page_id = to_plain_string(page.get("wikiPageId").unwrap());
    let key = format!("WikiPage:{page_id}");
    let _ = super::take_events();

    // not open: the caller writes the page
    assert!(!super::append(&key, "alice", "A line.").unwrap());

    // open, with an edit of alice's not saved yet: the capture goes into the document, after it
    let alice = super::join(&key, "alice", &[]).unwrap();
    let alice_doc = client(&alice);
    super::apply(&key, "alice", &type_paragraph(&alice_doc, "Typed before.")).unwrap();
    let _ = updates_for(&key);
    let capture = "### An article\n\n[An article](https://example.com/a)\n\nIts **point**.\n";
    assert!(super::append(&key, "alice", capture).unwrap());
    let sent = updates_for(&key);
    assert_eq!(sent.len(), 1, "one update for the room's clients");
    alice_doc
        .transact_mut()
        .apply_update(Update::decode_v1(&sent[0]).unwrap())
        .unwrap();
    let server = super::snapshot(&key).unwrap();
    assert_eq!(super::markdown::render(&alice_doc).unwrap(), server);
    assert!(
        server.contains("Typed before.") && server.contains("Its **point**."),
        "{server}"
    );
    assert!(server.find("Typed before.") < server.find("An article"), "{server}");
    super::save(&key, Some("With a capture")).unwrap();
    assert!(page_text("NOTES_alice", "Reading").contains("Its **point**."));

    // an agent's read and a preview change no open page, and neither saves it
    use moqui_core::entity::fence;
    for guard in [fence::enter as fn(&'static str) -> fence::FenceGuard, fence::enter_sim] {
        let guard = guard("a test");
        for refused in [
            super::append(&key, "alice", "Fenced.").unwrap_err(),
            super::apply(&key, "alice", &type_paragraph(&alice_doc, "Fenced.")).unwrap_err(),
            super::save(&key, None).unwrap_err(),
        ] {
            assert!(refused.message.contains("a change of an open document"), "{refused:?}");
        }
        assert_eq!(guard.violations().len(), 3);
    }
    // a tool of another page neither; the page's own tool writes and saves it
    {
        let _tool = fence::enter_document("a tool", fence::Document::new("wikiPageId", "ANOTHER"));
        assert!(super::append(&key, "alice", "Fenced.").is_err());
    }
    assert!(!super::snapshot(&key).unwrap().contains("Fenced."));
    {
        let tool = fence::enter_document("a tool", fence::Document::new("wikiPageId", &page_id));
        assert!(super::append(&key, "alice", "By the tool.").unwrap());
        assert!(super::save(&key, Some("By the tool")).unwrap().is_some());
        assert_eq!(tool.violations(), vec![]);
    }
    assert!(page_text("NOTES_alice", "Reading").contains("By the tool."));

    // bob may not change alice's page
    let refused = super::append(&key, "bob", "Bob's capture.").unwrap_err();
    assert_eq!(refused.code, 403);
    assert!(super::append("Order:1", "alice", "x").is_err());
    // closed, not just left: a later test's board of the same page id would otherwise find this text room open
    super::leave(&key);
    super::tick();
}
