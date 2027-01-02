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

//! A page's text while several write it by several ways: the document's own save, a service or a text area that writes the
//! page, its file changed past the services, and a rename at the same time. Nothing anyone wrote is lost, and what nobody
//! changed stays in the file as it was.

use serde_json::json;

use super::page::{as_changes, take_updates, team_page, write_page, TEXT};
use super::*;
use crate::page::{self, PageEdit};

/// `update#WikiPage` of the page of `space`, with more parameters.
fn update(space: &str, page_id: &str, text: &str, more: &[(&str, &str)]) -> BTreeMap<String, Value> {
    let mut parameters = vec![
        ("wikiSpaceId", Value::string(space)),
        ("wikiPageId", Value::string(page_id)),
        ("pageName", Value::string("Plan")),
        ("pageText", Value::string(text)),
    ];
    parameters.extend(more.iter().map(|(name, value)| (*name, Value::string(*value))));
    call("org.moqui.resource.WikiServices.update#WikiPage", &parameters)
}

/// [`update`], which is refused: whether for what others wrote.
fn is_conflict(space: &str, page_id: &str, text: &str, more: (&str, &str)) -> bool {
    let named = [
        ("wikiSpaceId", space),
        ("wikiPageId", page_id),
        ("pageName", "Plan"),
        ("pageText", text),
        more,
    ];
    let parameters = named.map(|(name, value)| (name.to_string(), Value::string(value)));
    let service = "org.moqui.resource.WikiServices.update#WikiPage";
    let out = moqui_core::service::sync(service, &BTreeMap::from(parameters)).unwrap();
    ExecutionContext::with_current(|ec| {
        assert!(!ec.message().errors().is_empty(), "it is refused");
        ec.message().clear_errors();
    });
    out.get("conflict") == Some(&Value::Bool(true))
}

/// The page's file changed past the services, as by a git pull.
pub(super) fn write_outside(space: &str, path: &str, text: &str) {
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfo",
        &[("wikiSpaceId", Value::string(space)), ("pagePath", Value::string(path))],
    );
    let location = to_plain_string(info.get("pageLocation").unwrap());
    ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory().resource().write_bytes(&location, text.as_bytes()).unwrap();
    });
}

/// The save of a document no one has open any more, which an agent's edit held.
pub(super) fn end_hold(key: &str) {
    crate::lock(&crate::room_of(key).unwrap()).held_until = None;
    crate::tick();
    assert!(crate::room_of(key).is_none());
}

fn edited(key: &str, changes: serde_json::Value) -> String {
    match page::edit_page(key, "alice", &as_changes(&changes), None).unwrap() {
        PageEdit::Written { text, .. } => text,
        moved => panic!("{moved:?}"),
    }
}

/// Have `act` done when the code next comes by `place` ([`crate::meanwhile`]).
fn at_place(place: &'static str, act: impl FnOnce() + Send + 'static) {
    *crate::lock(&crate::MEANWHILE_FOR_TEST) = Some((place, Box::new(act)));
}

/// As [`setup`], on a database where a transaction sees what others committed since it began, and waits for the rows that they
/// hold.
fn shared_setup() -> (ExecutionContext, EntityFacade) {
    shared_setup_with_conf("")
}

fn shared_setup_with_conf(conf: &str) -> (ExecutionContext, EntityFacade) {
    let (context, _) = setup_with_conf(conf);
    let locked = [
        ("wiki_page", "wiki_page_id"),
        ("collab_document", "document_key"),
        ("db_resource_file", "resource_id"),
    ];
    let facade = moqui_core::testing::open_with_row_locks(&locked, 32);
    facade.assume_db_tables();
    context.factory().set_entity(facade.clone());
    (context, facade)
}

/// What someone else does, on a thread of their own.
fn elsewhere(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    user_id: &str,
    act: impl FnOnce() + Send,
) {
    std::thread::scope(|scope| {
        let there = scope.spawn(|| {
            let context = factory.new_context();
            let _entered = context.enter();
            login(user_id);
            act();
        });
        there.join().expect("it is done");
    });
}

/// Where the file of the page `path` is.
fn location_of(space: &str, path: &str) -> String {
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfo",
        &[("wikiSpaceId", Value::string(space)), ("pagePath", Value::string(path))],
    );
    to_plain_string(info.get("pageLocation").unwrap())
}

/// The version that a page's file is at, as a service sees it in its transaction.
fn version_of(location: &str) -> String {
    ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        let version = ec.factory().resource().current_version(location).unwrap();
        version.unwrap().version_name
    })
    .unwrap()
}

/// A service that read the page's version, and waited for the page while another wrote one, has what that wrote and not what it
/// read before: its transaction keeps the rows it reads.
#[test]
fn a_save_that_waited_for_another_reads_the_file_that_one_wrote() {
    let _serial = serial();
    let (context, facade) = shared_setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("WAITED", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    crate::tick();
    let location = location_of("WAITED", "Plan");
    let factory = std::sync::Arc::clone(context.factory());
    let tx = facade.transactions_for("moqui.resource.wiki.WikiPage").unwrap();
    let in_one = |act: &dyn Fn(&str)| {
        tx.run(moqui_core::transaction::TransactionAttribute::ForceCache, None, || {
            act(&version_of(&location));
            Ok(())
        })
    };
    let by_carl = TEXT.replace("Intro.", "Another intro.");
    in_one(&|_| {
        elsewhere(&factory, "bob", || {
            update("WAITED", &page_id, &by_carl, &[]);
        });
        update(
            "WAITED",
            &page_id,
            &TEXT.replace("None.", "None yet."),
            &[("baseText", TEXT)],
        );
    })
    .unwrap();
    let written = page_text("WAITED", "Plan");
    for part in ["Another intro.", "From bob.", "None yet."] {
        assert_eq!(written.matches(part).count(), 1, "{part} in {written}");
    }
    assert_eq!(
        page::read_page_text(&key, "alice").unwrap().text,
        written,
        "the document says the same"
    );

    // and one that says which version its text is of is told, as it was not that any more once it had the page
    let _ = in_one(&|version| {
        elsewhere(&factory, "bob", || {
            update(
                "WAITED",
                &page_id,
                &written.replace("Another intro.", "A third intro."),
                &[],
            );
        });
        assert!(is_conflict("WAITED", &page_id, TEXT, ("baseVersionName", version)));
    });
    assert_eq!(
        page_text("WAITED", "Plan"),
        written.replace("Another intro.", "A third intro.")
    );
    crate::leave_as(&key, Some("bob"));
    crate::tick();
}

/// The last who edits has left, and while that is saved a service adds a section to the document that is still open.
#[test]
fn what_is_added_while_the_last_save_is_made_is_saved_too() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, _) = team_page("LASTSAVE", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    crate::leave_as(&key, Some("bob"));
    {
        let key = key.clone();
        at_place("saving", move || {
            assert!(crate::append(&key, "alice", "## Captured\n\nAdded meanwhile.").unwrap());
        });
    }
    crate::tick();
    assert!(crate::room_of(&key).is_some(), "it is not in the page yet");
    crate::tick();
    assert!(crate::room_of(&key).is_none());
    let written = page_text("LASTSAVE", "Plan");
    assert!(
        written.contains("From bob.") && written.contains("Added meanwhile."),
        "{written}"
    );
    assert!(crate::stored_editors(&key).unwrap().is_empty());
}

/// A version is made just when an agent's edit begins, whose transaction keeps the rows it reads.
#[test]
fn an_edit_that_begins_while_a_version_is_made_is_made_on_that() {
    let _serial = serial();
    let (context, facade) = shared_setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("BEGINS", TEXT);
    edited(&key, json!([{"find": "- one", "replace": "- one, done"}]));
    end_hold(&key);
    let first = page_text("BEGINS", "Plan");
    let factory = std::sync::Arc::clone(context.factory());
    let theirs = first.replace("Intro.", "Another intro.");
    {
        let (page_id, theirs) = (page_id.clone(), theirs.clone());
        at_place("editing", move || {
            elsewhere(&factory, "bob", || {
                update("BEGINS", &page_id, &theirs, &[]);
            });
        });
    }
    let tx = facade.transactions_for("moqui.resource.wiki.WikiPage").unwrap();
    let text = tx
        .run(moqui_core::transaction::TransactionAttribute::ForceCache, None, || {
            Ok(edited(&key, json!([{"find": "- two", "replace": "- two, done"}])))
        })
        .unwrap();
    assert_eq!(text, theirs.replace("- two", "- two, done"));
    end_hold(&key);
    assert_eq!(page_text("BEGINS", "Plan"), text);
}

/// The file of a folder on disk stays written when the save that wrote it fails: that text is the document's own.
#[test]
fn a_save_that_failed_after_the_file_was_written_is_not_taken_for_an_outside_change() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    // in the runtime directory of the tests
    let folder = "runtime://collab-on-disk";
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string("ONDISK")),
            ("description", Value::string("On disk")),
            ("rootPageDirectory", Value::string(folder)),
        ],
    );
    let page = write_page("ONDISK", None, TEXT);
    let page_id = to_plain_string(page.get("wikiPageId").unwrap());
    let key = format!("WikiPage:{page_id}");
    let alice = client(&crate::join(&key, "alice", &[]).unwrap());
    crate::apply(&key, "alice", &type_paragraph(&alice, "One.")).unwrap();
    at_place("stored", || {
        ExecutionContext::with_current(|ec| ec.message().add_error("The database is gone"));
    });
    assert!(crate::save(&key, None).is_err());
    assert!(page_text("ONDISK", "Plan").contains("One."), "the file is written");
    // the same paragraph goes on
    crate::markdown::rewrite(
        &alice,
        &crate::markdown::render(&alice).unwrap().replace("One.", "One two."),
    );
    let update = alice.transact().encode_state_as_update_v1(&yrs::StateVector::default());
    crate::apply(&key, "alice", &update).unwrap();
    crate::save(&key, None).unwrap();
    let written = page_text("ONDISK", "Plan");
    assert_eq!(written.matches("One").count(), 1, "{written}");
    assert!(written.contains("One two."), "{written}");
    crate::leave_as(&key, Some("alice"));
    crate::tick();
}

#[test]
fn a_text_area_that_saves_again_keeps_what_its_first_save_took_in_of_others() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("AREA", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();

    let first = TEXT.replace("Intro.", "Intro, longer.");
    let saved = update("AREA", &page_id, &first, &[]);
    let merged = saved.get("mergedText").map(to_plain_string).unwrap_or_default();
    assert_eq!(merged, page_text("AREA", "Plan"), "it is told what was written");
    assert!(
        merged.contains("Intro, longer.") && merged.contains("From bob."),
        "{merged}"
    );
    // it was typed in meanwhile, so it goes on from its own text
    let second = first.replace("None.", "None yet.");
    let saved = update("AREA", &page_id, &second, &[("baseText", &first)]);
    let written = page_text("AREA", "Plan");
    assert!(
        written.contains("None yet.") && written.contains("From bob."),
        "{written}"
    );
    assert_eq!(saved.get("mergedText").map(to_plain_string), Some(written.clone()));
    // from the text it was told, it takes out what it takes out
    let third = written.replace("From bob.\n", "");
    let saved = update("AREA", &page_id, &third, &[("baseText", &written)]);
    assert_eq!(page_text("AREA", "Plan"), third);
    assert!(
        saved.get("mergedText").is_none_or(moqui_lib::object::is_empty),
        "{saved:?}"
    );
    crate::leave_as(&key, Some("bob"));
    crate::tick();
}

#[test]
fn a_page_written_while_its_document_is_about_to_be_saved_is_not_written_over() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("RACE", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    // the document is written out, and before it has the page someone else saves that
    let meanwhile = {
        let page_id = page_id.clone();
        move || {
            write_page("RACE", Some(&page_id), &TEXT.replace("Intro.", "A better intro."));
        }
    };
    at_place("saving", meanwhile);
    crate::save(&key, None).unwrap();
    let written = page_text("RACE", "Plan");
    assert!(
        written.contains("From bob.") && written.contains("A better intro."),
        "{written}"
    );
    assert_eq!(crate::snapshot(&key).unwrap(), written, "the document says the same");
    take_updates(&key, &bob);
    assert_eq!(crate::markdown::render(&bob).unwrap(), written, "bob sees it");
    assert!(crate::stored_editors(&key).unwrap().is_empty());
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    assert_eq!(page_text("RACE", "Plan"), written);
}

#[test]
fn a_page_changed_outside_while_it_is_edited_has_both() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, _) = team_page("PULLED", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    crate::tick();
    write_outside("PULLED", "Plan", &TEXT.replace("Intro.", "A pulled intro."));
    // an agent reads it as it is now, and its edit leaves both
    let read = page::read_page_text(&key, "alice").unwrap().text;
    assert!(read.contains("A pulled intro.") && read.contains("From bob."), "{read}");
    let text = edited(&key, json!([{"find": "- two", "replace": "- two, done"}]));
    assert!(text.contains("A pulled intro.") && text.contains("From bob."), "{text}");
    take_updates(&key, &bob);
    assert_eq!(crate::markdown::render(&bob).unwrap(), text, "bob sees it");

    // changed again, and nothing but the save looks at the file; both changed one line: both are there
    crate::apply(&key, "bob", &type_paragraph(&bob, "Bob's end.")).unwrap();
    edited(&key, json!([{"find": "None", "replace": "None, by an agent"}]));
    write_outside(
        "PULLED",
        "Plan",
        &TEXT
            .replace("Intro.", "A pulled intro.")
            .replace("None.", "None, pulled."),
    );
    crate::save(&key, None).unwrap();
    let written = page_text("PULLED", "Plan");
    for part in [
        "A pulled intro.",
        "From bob.",
        "Bob's end.",
        "- two, done",
        "None, pulled.",
        "None, by an agent.",
    ] {
        assert!(written.contains(part), "{part} in {written}");
    }
    crate::leave_as(&key, Some("bob"));
    crate::tick();

    // with changes stored and no one in it: at the next join
    edited(&key, json!([{"find": "- three", "replace": "- three, stored"}]));
    crate::lock(crate::rooms()).clear();
    write_outside(
        "PULLED",
        "Plan",
        &written.replace("A pulled intro.", "Pulled once more."),
    );
    let joined = client(&crate::join(&key, "bob", &[]).unwrap());
    let text = crate::markdown::render(&joined).unwrap();
    assert!(
        text.contains("- three, stored") && text.contains("Pulled once more."),
        "{text}"
    );
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    let written = page_text("PULLED", "Plan");
    assert!(
        written.contains("- three, stored") && written.contains("Pulled once more."),
        "{written}"
    );
}

#[test]
fn a_page_renamed_while_its_document_is_open_keeps_its_new_name() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, page_id) = team_page("RENAMED", TEXT);
    edited(&key, json!([{"insert": "By an agent."}]));
    call(
        "org.moqui.resource.WikiServices.move#WikiPage",
        &[
            ("wikiPageId", Value::string(&page_id)),
            ("toPageName", Value::string("Roadmap")),
        ],
    );
    end_hold(&key);
    assert!(page_text("RENAMED", "Roadmap").contains("By an agent."));
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfoById",
        &[("wikiPageId", Value::string(&page_id))],
    );
    assert_eq!(info.get("pagePath").map(to_plain_string).as_deref(), Some("Roadmap"));
}

/// What a page may have that the document has no word for, or writes otherwise.
const WRITTEN: &str = "---\ntitle: The plan\ntags: [a, b]\n---\n\nPlan\n====\n\nSoft wrapped,\non two lines, see [the list](/list \"All of it\") and [ref].\n\n\
    <p>first line\nsecond *line*</p>\n\n<!-- a comment\n\n- of two parts -->\n\n| a | b |\n| :--- | ---: |\n| 1 | 2 |\n\n\
    [ref]: https://example.com/x \"The title\"\n\n* one\n* two\n\n## Notes\n\nNone.\n\n\n    indented code\n";

#[test]
fn an_edit_of_one_part_leaves_the_rest_of_the_file_as_it_was() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, page_id) = team_page("AS_WAS", WRITTEN);
    assert_eq!(page_text("AS_WAS", "Plan"), WRITTEN);
    edited(&key, json!([{"find": "None.", "replace": "Some."}]));
    end_hold(&key);
    let expected = WRITTEN.replace("None.", "Some.");
    assert_eq!(page_text("AS_WAS", "Plan"), expected);
    // within a table and a list too
    edited(
        &key,
        json!([{"find": "| 1 | 2 |", "replace": "| 1 | 3 |"}, {"insert": "New.", "section": "Plan", "at": "start"}]),
    );
    // and by a service that writes the page while the edit is in no version
    update("AS_WAS", &page_id, &expected.replace("Some.", "Some more."), &[]);
    end_hold(&key);
    assert_eq!(
        page_text("AS_WAS", "Plan"),
        expected
            .replace("Some.", "Some more.")
            .replace("| 1 | 2 |", "| 1 | 3 |")
            .replace("====\n\n", "====\n\nNew.\n\n")
    );
}

/// HTML of several lines with an indent, as tables of it are written: such a page is edited, saved and changed outside as any.
#[test]
fn a_page_with_indented_html_is_edited_by_every_way_and_keeps_it() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let mut text =
        "# Plan\n\nOne.\n\n<table>\n\n  <tr>\n    <td>x</td>\n  </tr>\n\n</table>\n\n1)  two\n\n   <!-- of\n   two lines -->\n\nThree.\n"
            .to_string();
    let (key, page_id) = team_page("HTMLPAGE", &text);
    edited(&key, json!([{"find": "One.", "replace": "One, by an agent."}]));
    // while that is in no version yet
    update("HTMLPAGE", &page_id, &text.replace("two\n", "two, by a service\n"), &[]);
    text = text
        .replace("One.", "One, by an agent.")
        .replace("two\n", "two, by a service\n");
    assert_eq!(page_text("HTMLPAGE", "Plan"), text);
    edited(&key, json!([{"find": "by an agent", "replace": "by an agent again"}]));
    write_outside("HTMLPAGE", "Plan", &text.replace("Three.", "Three, pulled."));
    text = text
        .replace("by an agent", "by an agent again")
        .replace("Three.", "Three, pulled.");
    end_hold(&key);
    assert_eq!(page_text("HTMLPAGE", "Plan"), text);
}

/// Who saves a page and reads it at once reads what they saved, though the open document takes it in a moment later.
#[test]
fn a_page_read_right_after_a_save_has_what_was_saved() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("READ", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    update("READ", &page_id, &TEXT.replace("Intro.", "Saved intro."), &[]);
    let read = page::read_page_text(&key, "alice").unwrap().text;
    assert!(read.contains("Saved intro.") && read.contains("From bob."), "{read}");
    // and written back with another line changed, it has all of it once
    update("READ", &page_id, &read.replace("None.", "None yet."), &[]);
    let written = page_text("READ", "Plan");
    for part in ["Saved intro.", "None yet.", "From bob."] {
        assert_eq!(written.matches(part).count(), 1, "{part} in {written}");
    }
    crate::leave_as(&key, Some("bob"));
    crate::tick();
}

/// Text that is taken out of a page goes out of the editors of everyone who has it open: by a save of the page, and by another
/// server, whose editor took it out there. What a room has itself is told to nobody, though it is read again from its row.
#[test]
fn what_others_take_out_of_a_page_goes_out_of_every_editor() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("GONE", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::tick();
    let _ = crate::take_events();
    let told = |what: &str| {
        crate::tick();
        let updates = updates_for(&key);
        assert_eq!(updates.len(), 1, "{what}");
        bob.transact_mut()
            .apply_update(Update::decode_v1(&updates[0]).unwrap())
            .unwrap();
        // read from the row once more, as one that another server wrote
        crate::lock(&crate::room_of(&key).unwrap()).stamp = None;
        crate::tick();
        assert!(updates_for(&key).is_empty(), "{what}: told once");
    };

    let saved = TEXT.replace("Intro.\n\n", "");
    update("GONE", &page_id, &saved, &[]);
    told("a save");
    assert_eq!(crate::markdown::render(&bob).unwrap(), saved);

    another_server_stores(&facade, &key, |doc| {
        let fragment = doc.get_or_insert_xml_fragment(crate::markdown::FRAGMENT);
        fragment.remove_range(&mut doc.transact_mut(), 0, 1);
    });
    told("another server");
    let left = saved.replace("# Plan\n\n", "");
    assert_eq!(crate::markdown::render(&bob).unwrap(), left);
    // and what is typed after it is in the same document
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    assert_eq!(crate::snapshot(&key).unwrap(), crate::markdown::render(&bob).unwrap());
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    let _ = crate::take_events();
}

/// What others stored is in the room once a write has merged it, so the editors have it though the write itself fails, and
/// before the edit that the write was for.
#[test]
fn what_a_failed_write_merged_reaches_the_editors() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, _) = team_page("FAILS", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    let room = crate::room_of(&key).unwrap();
    let _ = crate::take_events();
    // of the rows of who wrote, which come after the document's
    let refused = || moqui_core::testing::FailTable::new("collab_document_editor");
    let shown = |doc: &Doc| crate::markdown::render(doc).unwrap();

    another_server_types(&facade, &key, "Stored there.");
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    let failing = refused();
    assert!(crate::flush(&key, &room).is_err());
    drop(failing);
    take_updates(&key, &bob);
    assert!(shown(&bob).contains("Stored there."), "{}", shown(&bob));
    assert_eq!(shown(&bob), crate::snapshot(&key).unwrap());
    crate::flush(&key, &room).unwrap();
    assert!(updates_for(&key).is_empty(), "told once");

    another_server_types(&facade, &key, "Stored later.");
    let failing = refused();
    let text = edited(&key, json!([{"find": "Stored later.", "replace": "Read and changed."}]));
    drop(failing);
    assert!(crate::lock(&room).dirty.is_some(), "it is not stored yet");
    let updates = updates_for(&key);
    assert_eq!(updates.len(), 2, "what was stored, and the edit of it");
    for update in updates {
        bob.transact_mut()
            .apply_update(Update::decode_v1(&update).unwrap())
            .unwrap();
    }
    assert_eq!(shown(&bob), text);
    assert!(text.contains("Read and changed."), "{text}");
    crate::flush(&key, &room).unwrap();
    assert!(updates_for(&key).is_empty());
    crate::leave_as(&key, Some("bob"));
    end_hold(&key);
    let _ = crate::take_events();
}

/// One waits for a document that another holds, and no other document waits with it.
#[test]
fn a_document_that_is_closed_while_it_is_busy_holds_no_other() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, page_id) = team_page("BUSY", TEXT);
    crate::join(&key, "alice", &[]).unwrap();
    crate::leave_as(&key, Some("alice"));
    let room = crate::room_of(&key).unwrap();
    let busy = crate::lock(&room);
    // a service that writes the page while it stays busy is told to try again, and writes nothing
    let mine = TEXT.replace("- one", "- mine");
    assert!(!is_conflict("BUSY", &page_id, &mine, ("baseText", TEXT)));
    assert_eq!(page_text("BUSY", "Plan"), TEXT);
    std::thread::scope(|scope| {
        let closing = scope.spawn(|| crate::close_room(&key, &room, crate::Room::left));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let free = crate::rooms().try_lock().is_ok();
        drop(busy);
        assert!(closing.join().unwrap());
        assert!(free, "the others are not held");
    });
    assert!(crate::room_of(&key).is_none());
}

/// A service writes a page, with what is typed in it, while its open document waits to be stored, which it is after that; and who
/// types meanwhile waits for neither.
#[test]
fn a_page_is_written_while_its_document_waits_to_be_stored() {
    let _serial = serial();
    let (context, facade) = shared_setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("WAITS", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    let room = crate::room_of(&key).unwrap();
    let factory = std::sync::Arc::clone(context.factory());
    let tx = facade.transactions_for(crate::COLLAB_DOCUMENT).unwrap();
    let mine = TEXT.replace("- one", "- mine");
    std::thread::scope(|scope| {
        let storing = tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            let page = facade.find("moqui.resource.wiki.WikiPage")?;
            page.eq("wikiPageId", Value::string(&page_id)).for_update(true).one()?;
            let storing = scope.spawn(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                crate::flush(&key, &room)
            });
            std::thread::sleep(std::time::Duration::from_millis(200));
            crate::apply(&key, "bob", &type_paragraph(&bob, "And more.")).unwrap();
            update("WAITS", &page_id, &mine, &[("baseText", TEXT)]);
            Ok::<_, moqui_lib::error::Error>(storing)
        });
        storing.unwrap().join().unwrap().unwrap();
    });
    let written = page_text("WAITS", "Plan");
    for text in ["- mine", "From bob.", "And more."] {
        assert!(written.contains(text), "{text} is in {written}");
    }
    crate::tick();
    assert!(crate::lock(&room).dirty.is_none(), "it is stored");
    let shown = crate::snapshot(&key).unwrap();
    assert!(shown.contains("- mine") && shown.contains("And more."), "{shown}");
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    let _ = crate::take_events();
}

/// An edit of a page that nobody has open is made, also when the tick comes while it waits for its turn.
#[test]
fn an_edit_of_a_page_that_nobody_has_open_is_made_over_a_tick() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, _) = team_page("UNOPENED", TEXT);
    at_place("edit loaded", crate::tick);
    let text = edited(&key, serde_json::json!([{"find": "- one", "replace": "- mine"}]));
    assert!(text.contains("- mine"), "{text}");
    end_hold(&key);
    assert!(page_text("UNOPENED", "Plan").contains("- mine"));
}

/// A caller asks its user about what others wrote, and tries again after anything else.
#[test]
fn a_save_is_a_conflict_only_for_what_others_wrote() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (_, page_id) = team_page("CONFLICT", TEXT);
    let (mine, before) = (TEXT.replace("- one", "- mine"), TEXT.replace("- one", "- it was"));
    assert!(is_conflict("CONFLICT", &page_id, &mine, ("baseText", &before)));
    assert_eq!(page_text("CONFLICT", "Plan"), TEXT);
    let location = location_of("CONFLICT", "Plan");
    ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory()
            .resource()
            .write_bytes(&location, &[0xff, 0xfe, 0x41])
            .unwrap();
    });
    assert!(!is_conflict("CONFLICT", &page_id, &mine, ("baseText", &before)));
}

/// A board of alice's with the text "Old", open before on a server that ended: its state is stored. Out: its key, and the scene
/// with a text.
fn board_left_open(space: &str) -> (String, impl Fn(&str) -> serde_json::Value) {
    login("alice");
    let scene = |text: &str| {
        serde_json::json!({"type": "excalidraw", "files": {},
            "elements": [{"id": "a", "type": "text", "text": text, "index": "a0", "version": 1}]})
    };
    let key = super::board_page(space, &scene("Old"));
    crate::join(&key, "alice", &[]).unwrap();
    crate::lock(crate::rooms()).remove(&key).unwrap();
    (key, scene)
}

/// What the file of the page `page_id` has.
fn file_of(page_id: &str) -> String {
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfo",
        &[("wikiPageId", Value::string(page_id))],
    );
    let location = to_plain_string(info.get("pageLocation").unwrap());
    crate::file_now(&location).unwrap().0
}

fn wait_until_listed(key: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while crate::room_of(key).is_none() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(crate::room_of(key).is_some(), "it is loaded before the commit");
}

/// Who opens a board while an old version of it is being restored gets the one restored, also when they come once it was looked
/// whether the board is open, and nobody has the drawing from before, which their next save would write over it.
#[test]
fn a_board_opened_while_it_is_written_has_what_is_written() {
    let _serial = serial();
    let (context, facade) = shared_setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    let (key, scene) = board_left_open("WHILE");
    let page_id = key.strip_prefix("WikiPage:").unwrap();
    let factory = std::sync::Arc::clone(context.factory());
    let tx = facade.transactions_for(crate::COLLAB_DOCUMENT).unwrap();
    std::thread::scope(|scope| {
        let restored = tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            call(
                "org.moqui.resource.WikiServices.update#WikiPage",
                &[
                    ("wikiSpaceId", Value::string("WHILE")),
                    ("wikiPageId", Value::string(page_id)),
                    ("pageName", Value::string("Board")),
                    ("pageText", Value::string(scene("Restored").to_string())),
                ],
            );
            let joining = scope.spawn(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                login("bob");
                crate::join(&key, "bob", &[]).map(|_| ())
            });
            wait_until_listed(&key);
            Ok::<_, moqui_lib::error::Error>(joining)
        });
        restored.unwrap().join().unwrap().unwrap();
    });
    assert!(super::room_render(&key).contains("Restored"));
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    let _ = crate::take_events();
}

/// A save of a board that nobody has open here, begun while an old version is being restored, does not take the one that another
/// is just opening before that is known to be the page's: it would write the drawing from before over the one restored.
#[test]
fn a_board_saved_while_another_opens_it_keeps_what_is_written() {
    let _serial = serial();
    let (context, facade) = shared_setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    let (key, scene) = board_left_open("BESIDE");
    let page_id = key.strip_prefix("WikiPage:").unwrap();
    let factory = std::sync::Arc::clone(context.factory());
    let tx = facade.transactions_for(crate::COLLAB_DOCUMENT).unwrap();
    let (read, is_read) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let restored = tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            call(
                "org.moqui.resource.WikiServices.update#WikiPage",
                &[
                    ("wikiSpaceId", Value::string("BESIDE")),
                    ("wikiPageId", Value::string(page_id)),
                    ("pageName", Value::string("Board")),
                    ("pageText", Value::string(scene("Restored").to_string())),
                ],
            );
            let opened = key.clone();
            at_place("loading", move || {
                read.send(()).unwrap();
                wait_until_listed(&opened);
            });
            let saving = scope.spawn(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                login("alice");
                crate::save(&key, None).map(|_| ())
            });
            is_read
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the save has read the board");
            let joining = scope.spawn(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                login("bob");
                crate::join(&key, "bob", &[]).map(|_| ())
            });
            wait_until_listed(&key);
            // the save finds it listed before the commit, which nothing here can see
            std::thread::sleep(std::time::Duration::from_millis(200));
            Ok::<_, moqui_lib::error::Error>([saving, joining])
        });
        for done in restored.unwrap() {
            done.join().unwrap().unwrap();
        }
    });
    let written = file_of(page_id);
    assert!(written.contains("Restored"), "{written}");
    assert!(super::room_render(&key).contains("Restored"));
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    let _ = crate::take_events();
}

/// Of two saves at once of a board that nobody has open, the later one does not write the drawing it found over an old version
/// that was restored once the first was done and had closed the board.
#[test]
fn a_board_restored_between_two_saves_keeps_what_is_written() {
    let _serial = serial();
    let (context, facade) = shared_setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    let (key, scene) = board_left_open("TWICE");
    let page_id = key.strip_prefix("WikiPage:").unwrap().to_string();
    let restored = scene("Restored").to_string();
    let factory = std::sync::Arc::clone(context.factory());
    let (board, page) = (key.clone(), page_id.clone());
    at_place("found", move || {
        elsewhere(&factory, "bob", || {
            crate::save(&board, None).unwrap();
            assert!(crate::room_of(&board).is_none(), "nobody has it open");
            call(
                "org.moqui.resource.WikiServices.update#WikiPage",
                &[
                    ("wikiSpaceId", Value::string("TWICE")),
                    ("wikiPageId", Value::string(&page)),
                    ("pageName", Value::string("Board")),
                    ("pageText", Value::string(&restored)),
                ],
            );
        });
    });
    login("alice");
    crate::save(&key, None).unwrap();
    let written = file_of(&page_id);
    assert!(written.contains("Restored"), "{written}");
    let _ = crate::take_events();
}

/// A board is not closed by one who has just saved it while another's save of it writes: it could be restored then, and the save
/// would write over that.
#[test]
fn a_board_is_open_while_it_is_saved() {
    let _serial = serial();
    let (context, facade) = shared_setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    user(&facade, "alice");
    let (key, _) = board_left_open("KEPT");
    let (board, said) = (key.clone(), std::sync::Arc::new(std::sync::Mutex::new(None)));
    let closed = std::sync::Arc::clone(&said);
    at_place("saving", move || {
        let room = crate::room_of(&board).unwrap();
        // the first save leaves nobody's change unsaved
        crate::lock(&room).unsaved.clear();
        *crate::lock(&closed) = Some(crate::close_room(&board, &room, |_| true));
    });
    crate::save(&key, None).unwrap();
    assert_eq!(*crate::lock(&said), Some(false));
    assert!(crate::room_of(&key).is_none(), "it closes once it is saved");
    let _ = crate::take_events();
}

/// A meeting's board is saved with the meeting's note as it ends, also when the one that was open as the save began closes before
/// its turn with changes that are in no version yet, or has only those of editors at another server.
#[test]
fn a_meetings_board_that_closes_as_the_meeting_ends_is_saved_all_the_same() {
    let _serial = serial();
    let (context, facade) = setup_with_conf(BOARD_CONF);
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    let (key, scene) = board_left_open("MEETING");
    let page_id = key.strip_prefix("WikiPage:").unwrap();
    {
        let _authz = context.disable_authz();
        for (entity, name, value) in [
            ("moqui.call.CallSession", "startedByUserId", "alice"),
            ("moqui.call.CallBoard", "wikiPageId", page_id),
        ] {
            let mut row = facade.make_value(entity).unwrap();
            row.set("callSessionId", Value::string("ENDS"));
            row.set(name, Value::string(value));
            row.create(&facade).unwrap();
        }
    }
    let ends = || {
        let parameters =
            [("callSessionId", "ENDS"), ("wikiPageId", page_id)].map(|(name, id)| (name, Value::string(id)));
        let out = call("org.moqui.resource.CollabServices.save#MeetingBoard", &parameters);
        out.get("versionName")
            .is_some_and(|version| !moqui_lib::object::is_empty(version))
    };
    let draws = |text: &str| {
        let bob = client(&crate::join(&key, "bob", &[]).unwrap());
        crate::apply(&key, "bob", &super::board_edit(&bob, &scene(text))).unwrap();
        crate::flush(&key, &crate::room_of(&key).unwrap()).unwrap();
    };
    draws("Drawn");
    let board = key.clone();
    // as one who opens it closes it, when it is not what the page has
    at_place("found", move || {
        let room = crate::lock(crate::rooms()).remove(&board).unwrap().room;
        crate::lock(&room).closed = true;
    });
    assert!(ends(), "it is saved");
    assert!(file_of(page_id).contains("Drawn"), "{}", file_of(page_id));
    assert!(crate::stored_editors(&key).unwrap().is_empty());
    assert!(!ends(), "nothing is left to save");

    draws("Elsewhere");
    crate::lock(&crate::room_of(&key).unwrap()).unsaved.clear();
    assert!(ends(), "what others drew at another server is saved");
    assert!(file_of(page_id).contains("Elsewhere"), "{}", file_of(page_id));
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    let _ = crate::take_events();
}
