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
    *crate::lock(&crate::MEANWHILE_FOR_TEST) = Some(Box::new(meanwhile));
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

/// One waits for a document that another holds, and no other document waits with it.
#[test]
fn a_document_that_is_closed_while_it_is_busy_holds_no_other() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, _) = team_page("BUSY", TEXT);
    crate::join(&key, "alice", &[]).unwrap();
    crate::leave_as(&key, Some("alice"));
    let room = crate::room_of(&key).unwrap();
    let busy = crate::lock(&room);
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
