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

//! A page changed by agents and by services while people edit it: what each change of a call does, all or none; an edit that
//! reaches the editors and never writes over theirs; a page written by `update#WikiPage` with what others wrote in it; one
//! changed outside while another server has it open; and the agents that are shown at a page.

use serde_json::{json, Value as Json};

use super::*;
use crate::agents::{self, Working};
use crate::page::{self, PageEdit};

pub(super) const TEXT: &str =
    "# Plan\n\nIntro.\n\n## Tasks\n\n- one\n- two\n\n## Notes\n\nNone.\n\n## Tasks\n\n- three\n";

pub(super) fn revision(text: &str, name: &str) -> String {
    let parts = page::named(text);
    parts.into_iter().find(|part| part.name == name).unwrap().revision
}

fn made(changes: Json) -> String {
    let changes: Vec<Json> = changes.as_array().unwrap().clone();
    crate::markdown::normal(&page::changed(TEXT, &changes).unwrap().unwrap())
}

#[test]
fn the_changes_of_a_call_are_made_in_order_or_none_is() {
    let names: Vec<String> = page::named(TEXT).into_iter().map(|part| part.name).collect();
    assert_eq!(names, ["", "Plan", "Tasks", "Notes", "Tasks (2)"]);
    assert_eq!(
        made(json!([
            {"find": "- one", "replace": "- [x] one"},
            {"insert": "- four", "section": "Tasks (2)"},
            {"insert": "First words.", "section": "## Notes", "at": "start"},
        ])),
        "# Plan\n\nIntro.\n\n## Tasks\n\n- \\[x\\] one\n- two\n\n## Notes\n\nFirst words.\n\nNone.\n\n## Tasks\n\n- three\n- four\n"
            .replace("\\[x\\]", "[x]")
    );
    let (tasks, notes) = (revision(TEXT, "Tasks"), revision(TEXT, "Notes"));
    // the revisions are of the page as it was read, whatever the call changed before
    assert_eq!(
        made(json!([
            {"insert": "- more", "section": "Tasks"},
            {"section": "Tasks", "text": "## Tasks\n\nNothing left.", "revision": tasks},
            {"section": "Notes", "delete": true, "revision": notes},
            {"insert": "The end."},
        ])),
        "# Plan\n\nIntro.\n\n## Tasks\n\nNothing left.\n\n## Tasks\n\n- three\n\nThe end.\n"
    );
    // like-named sections, named as they were read whatever the call did with those before
    let (first, second) = (revision(TEXT, "Tasks"), revision(TEXT, "Tasks (2)"));
    for rest in [
        json!([{"section": "Tasks", "delete": true, "revision": first}, {"section": "Tasks (2)", "text": "- new", "revision": second}]),
        json!([{"section": "Tasks (2)", "text": "- new", "revision": second}, {"section": "Tasks", "delete": true, "revision": first}]),
    ] {
        assert_eq!(
            made(rest),
            "# Plan\n\nIntro.\n\n## Notes\n\nNone.\n\n## Tasks\n\n- new\n"
        );
    }
    assert_eq!(
        made(json!([
            {"section": "Tasks", "find": "## Tasks", "replace": "## Jobs"},
            {"section": "Tasks", "text": "- a job", "revision": first},
            {"insert": "## Tasks\n\n- put in", "at": "start"},
            {"section": "Tasks (2)", "insert": "- four"},
        ])),
        "## Tasks\n\n- put in\n\n# Plan\n\nIntro.\n\n## Jobs\n\n- a job\n\n## Notes\n\nNone.\n\n## Tasks\n\n- three\n- four\n"
    );
    assert_eq!(
        made(json!([
            {"section": "Tasks", "delete": true, "revision": first},
            {"section": "Tasks (2)", "delete": true, "revision": second},
        ])),
        "# Plan\n\nIntro.\n\n## Notes\n\nNone.\n"
    );
    let moved = |changes: Json| {
        let changes: Vec<Json> = changes.as_array().unwrap().clone();
        let moved = page::changed(TEXT, &changes).unwrap().unwrap_err();
        moved.into_iter().map(|one| one.change).collect::<Vec<_>>()
    };
    assert_eq!(moved(json!([{"insert": "x"}, {"find": "gone", "replace": ""}])), [2]);
    assert_eq!(
        moved(json!([{"section": "Tasks", "text": "x", "revision": notes}])),
        [1]
    );
    assert_eq!(moved(json!([{"section": "Ideas", "insert": "x"}])), [1]);
    // an empty section is no section where text is found or put in, and else what is before the first heading
    assert_eq!(
        made(json!([{"insert": "The end.", "section": ""}, {"find": "Intro.", "replace": "Begin.", "section": " "}])),
        made(json!([{"insert": "The end."}, {"find": "Intro.", "replace": "Begin."}]))
    );
    let top = json!([{"section": "", "text": "Before it all.", "revision": revision(TEXT, "")}]);
    assert_eq!(made(top), format!("Before it all.\n\n{TEXT}"));
    for wrong in [
        json!([{"find": "Tasks", "replace": "Jobs"}]),
        json!([{"section": "Tasks", "text": "x"}]),
        json!([{"text": "x", "revision": tasks}]),
        json!([{"find": "one"}]),
        json!([{"section": "Tasks"}]),
        json!([{"insert": "x", "delete": true, "section": "Tasks", "revision": tasks}]),
    ] {
        let changes: Vec<Json> = wrong.as_array().unwrap().clone();
        assert_eq!(page::changed(TEXT, &changes).unwrap_err().code, 400, "{wrong}");
    }
}

/// A page in a team's space that everyone edits, and its key.
pub(super) fn team_page(space: &str, text: &str) -> (String, String) {
    call(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", Value::string(space)),
            ("description", Value::string(space)),
        ],
    );
    let page = write_page(space, None, text);
    let page_id = to_plain_string(page.get("wikiPageId").unwrap());
    (format!("WikiPage:{page_id}"), page_id)
}

pub(super) fn write_page(space: &str, page_id: Option<&str>, text: &str) -> BTreeMap<String, Value> {
    let mut parameters = vec![
        ("wikiSpaceId", Value::string(space)),
        ("pageName", Value::string("Plan")),
        ("pageText", Value::string(text)),
    ];
    parameters.extend(page_id.map(|id| ("wikiPageId", Value::string(id))));
    call("org.moqui.resource.WikiServices.update#WikiPage", &parameters)
}

pub(super) fn as_changes(changes: &Json) -> Vec<Json> {
    changes.as_array().unwrap().clone()
}

/// What the room's clients were sent since it was last asked, taken into `doc`.
pub(super) fn take_updates(key: &str, doc: &Doc) {
    for update in updates_for(key) {
        doc.transact_mut()
            .apply_update(Update::decode_v1(&update).unwrap())
            .unwrap();
    }
}

#[test]
fn an_edit_reaches_the_editors_is_stored_at_once_and_never_writes_over_theirs() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("AGENTS", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    let read = page::read_page_text(&key, "alice").unwrap();
    assert!(read.can_edit && read.markdown);
    assert_eq!(read.text, TEXT);

    // bob writes in a section after alice's agent read it: nothing of its call is written, and it is told what is there
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    let last = revision(TEXT, "Tasks (2)");
    let changes = json!([{"insert": "By an agent.", "section": "Notes"}, {"section": "Tasks (2)", "text": "x", "revision": last}]);
    let edit = page::edit_page(&key, "alice", &as_changes(&changes), None).unwrap();
    let PageEdit::Moved { text, moved } = edit else {
        panic!("{edit:?}")
    };
    assert_eq!((moved.len(), moved[0].change), (1, 2));
    assert!(text.contains("From bob.") && !text.contains("By an agent."), "{text}");
    assert!(updates_for(&key).is_empty());

    let edit = |changes: Json| {
        moqui_core::screen::agent_tools::as_agent(|| page::edit_page(&key, "alice", &as_changes(&changes), None))
    };
    let done =
        edit(json!([{"insert": "By an agent.", "section": "Notes"}, {"find": "- two", "replace": "- two, done"}]))
            .unwrap();
    let PageEdit::Written {
        text, changed, before, ..
    } = done
    else {
        panic!("{done:?}")
    };
    assert_eq!(changed, ["Tasks", "Notes"]);
    take_updates(&key, &bob);
    assert_eq!(crate::markdown::render(&bob).unwrap(), text);
    assert!(text.contains("From bob.") && text.contains("- two, done\n"), "{text}");
    // another server that opens it now has all of it
    let row = crate::stored(&key).unwrap().unwrap();
    assert_eq!(
        row.get("snapshotText").map(to_plain_string).as_deref(),
        Some(text.as_str())
    );
    assert_eq!(
        crate::stored_editors(&key).unwrap(),
        ["assist:alice".to_string(), "bob".to_string()].into()
    );
    // taken back, but not what bob wrote since
    let before = before.unwrap();
    crate::apply(&key, "bob", &type_paragraph(&bob, "Later.")).unwrap();
    let (back, left) = page::take_back(&key, "alice", &before, &text).unwrap();
    let PageEdit::Written { text: back, .. } = back else {
        panic!("{back:?}")
    };
    assert!(
        left.is_empty() && back.contains("- two\n") && !back.contains("By an agent."),
        "{left:?} {back}"
    );
    assert!(back.contains("From bob.") && back.contains("Later."), "{back}");
    let preview = page::preview_page(&key, "alice", &as_changes(&json!([{"insert": "Not written."}])), None).unwrap();
    assert!(matches!(preview, PageEdit::Written { text, .. } if text.contains("Not written.")));
    assert!(!crate::snapshot(&key).unwrap().contains("Not written."));
    // a section it cannot work on is told before anyone is asked, and one that the changes make is there
    let try_on = |section: &str| {
        let working = Working {
            section: section.into(),
            minutes: None,
        };
        let changes = as_changes(&json!([{"insert": "## Ideas\n\nOne."}]));
        page::preview_page(&key, "alice", &changes, Some(&working))
    };
    assert_eq!(try_on("Next steps").unwrap_err().code, 400);
    assert!(try_on("Ideas").is_ok());
    let again =
        edit(json!([{"insert": "By an agent.", "section": "Notes"}, {"find": "- two", "replace": "- two, done"}]))
            .unwrap();
    let PageEdit::Written { text, .. } = again else {
        panic!("{again:?}")
    };
    take_updates(&key, &bob);
    // nothing to change is no change, also where someone just pressed Enter or a space
    {
        let fragment = bob.get_or_insert_xml_fragment(crate::markdown::FRAGMENT);
        let before = bob.transact().state_vector();
        fragment.insert(&mut bob.transact_mut(), 2, XmlElementPrelim::empty("paragraph"));
        let typed = bob.transact().encode_state_as_update_v1(&before);
        crate::apply(&key, "bob", &typed).unwrap();
    }
    let same = edit(json!([{"find": "- two, done", "replace": "- two, done"}])).unwrap();
    assert!(matches!(same, PageEdit::Written { changed, .. } if changed.is_empty()));
    assert!(updates_for(&key).is_empty());

    // it stays open for a minute after the last one has left, and is one version of all
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    assert_eq!(page_text("AGENTS", "Plan"), TEXT);
    crate::lock(&crate::room_of(&key).unwrap()).held_until = None;
    crate::tick();
    assert!(crate::room_of(&key).is_none());
    assert_eq!(page_text("AGENTS", "Plan"), text);
    let history = call(
        "org.moqui.resource.WikiServices.get#WikiPageHistory",
        &[("wikiPageId", Value::string(&page_id))],
    );
    assert!(
        format!("{history:?}").contains("Assist for alice Example"),
        "{history:?}"
    );
    let _ = crate::take_events();

    // of a tool that reads or previews, and of another page's, no edit
    use moqui_core::entity::fence;
    let _read = fence::enter("a test");
    let now = page::read_page_text(&key, "alice").unwrap().text;
    assert_eq!(crate::markdown::normal(&now), text, "but for bob's empty line");
    assert!(page::edit_page(&key, "alice", &as_changes(&json!([{"insert": "x"}])), None).is_err());
}

/// Someone who writes a page in an editor of their own, as in a terminal: what others changed meanwhile stays, what both changed
/// is refused with nothing written, or theirs when they say so, and one who may only read writes nothing.
#[test]
fn a_page_made_anew_elsewhere_keeps_what_others_wrote_meanwhile() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "ann", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, _) = team_page("ELSE", TEXT);
    let only_edited = || {
        call(
            "org.moqui.resource.CollabServices.get#CollabPage",
            &[("documentKey", Value::string(&key)), ("onlyEdited", Value::Bool(true))],
        )
    };
    // the page has no more to say than its file while nobody writes it
    assert!(only_edited().get("text").is_none_or(Value::is_null));
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    let live = only_edited();
    let text = to_plain_string(live.get("text").unwrap());
    assert!(text.contains("From bob."), "{text}");
    assert_eq!(live.get("editorIdList"), Some(&Value::List(vec![Value::string("bob")])));

    let write = |section: Option<&str>, from: &str, to: &str, mine: bool| {
        page::put_together(
            &key,
            "alice",
            page::Rewrite {
                section,
                from,
                to,
                mine,
            },
        )
    };
    let written = |edit: Result<(PageEdit, Vec<String>), crate::Refusal>| match edit.unwrap().0 {
        PageEdit::Written { text, .. } => text,
        moved => panic!("{moved:?}"),
    };
    // bob's words, which are in no version, are in what alice's was made of: they stay as bob changes them
    let mine = text.replace("- one", "- one by alice");
    crate::apply(&key, "bob", &type_paragraph(&bob, "Later.")).unwrap();
    let now = written(write(None, &text, &mine, false));
    for words in ["- one by alice\n", "From bob.", "Later."] {
        assert!(now.contains(words), "{words}: {now}");
    }
    // one section, while another is changed; and one that is not there any more
    let part = |text: &str, name: &str| {
        let parts = page::named(text);
        let at = parts.iter().find(|part| part.name == name).unwrap();
        text[at.start..at.end].to_string()
    };
    let notes = part(&now, "Notes");
    let more = written(write(
        Some("Notes"),
        &notes,
        &format!("{notes}\n\nMore notes.\n"),
        false,
    ));
    assert_eq!(more.replace("More notes.\n\n", ""), now);
    let (gone, _) = write(Some("Notes"), &notes.replace("Notes", "Nowhere"), "x", false).unwrap();
    assert!(matches!(gone, PageEdit::Moved { .. }), "{gone:?}");
    // the same line by both: refused with who and what, and nothing is written
    let theirs = more.replace("- two", "- two by bob");
    let bobs = page::Rewrite {
        section: None,
        from: &more,
        to: &theirs,
        mine: false,
    };
    page::put_together(&key, "bob", bobs).unwrap();
    let mine = more
        .replace("- two", "- two by alice")
        .replace("More notes.", "Much more notes.");
    let (refused, lines) = write(None, &more, &mine, false).unwrap();
    let PageEdit::Moved { text: kept, moved } = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(lines, ["- two by bob"]);
    // alice has changes in no version herself, so whose these lines are is not certain
    let someone = "Someone changed the same lines of this page.";
    assert_eq!(moved[0].why, someone);
    assert!(kept.contains("- two by bob") && !kept.contains("Much more"), "{kept}");
    assert_eq!(page::read_page_text(&key, "alice").unwrap().text, kept);
    let over = written(write(None, &more, &mine, true));
    assert!(
        over.contains("- two by alice\n") && over.contains("Much more notes.") && over.contains("From bob."),
        "{over}"
    );

    // who it was is said where it is certain: bob alone has changes in no version, and these are of the same lines
    crate::save(&key, None).unwrap();
    let why = |from: &str, to: &str| match write(None, from, to, false).unwrap().0 {
        PageEdit::Moved { moved, .. } => moved[0].why.clone(),
        written => panic!("{written:?}"),
    };
    let edited = |who: &str, from: &str, to: &str| {
        let made = page::Rewrite {
            section: None,
            from,
            to,
            mine: false,
        };
        written(page::put_together(&key, who, made))
    };
    let bobs = edited("bob", &over, &over.replace("- one by alice", "- one by bob"));
    let mine = over.replace("- one by alice", "- one by me");
    let named = why(&over, &mine);
    assert!(
        named.starts_with("bob") && named.ends_with(" changed the same lines of this page."),
        "{named}"
    );
    // his are in a version, and ann's are of other lines
    crate::save(&key, None).unwrap();
    edited("ann", &bobs, &bobs.replace("Later.", "Later, by ann."));
    assert_eq!(why(&over, &mine), someone);

    // one who may only read
    let before = page::read_page_text(&key, "alice").unwrap().text;
    *crate::lock(&crate::ACCESS_FOR_TEST) = Some(Ok((true, false)));
    let refused = write(None, &before, "Mine.", true).unwrap_err();
    assert_eq!(refused.code, 403);
    *crate::lock(&crate::ACCESS_FOR_TEST) = None;
    assert_eq!(page::read_page_text(&key, "alice").unwrap().text, before);
}

/// A section edited elsewhere is found again by its heading and what is under it, not by its number among those alike; when that
/// tells no one section, nothing is written. Marks of direction, which a terminal does not show, are no change.
#[test]
fn a_section_is_found_again_by_what_it_says() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let text = "# Minutes\n\n### Items\n\n- call \u{202A}+1 555\u{202C}\n- b\n\n### Empty\n";
    let (key, _) = team_page("AGAIN", text);
    let write = |section: &str, from: &str, to: &str| {
        let made = page::Rewrite {
            section: Some(section),
            from,
            to,
            mine: false,
        };
        page::put_together(&key, "alice", made).unwrap().0
    };
    let written = |edit: PageEdit| match edit {
        PageEdit::Written { text, .. } => text,
        moved => panic!("{moved:?}"),
    };
    let gone = |edit: PageEdit| match edit {
        PageEdit::Moved { moved, .. } => {
            assert!(moved[0].why.starts_with("Someone took this section out"), "{moved:?}")
        }
        written => panic!("{written:?}"),
    };
    // one of the same heading is put in before it, and is the first now
    let put_in = json!([{"insert": "### Items\n\n- x", "section": "Minutes"}]);
    page::edit_page(&key, "alice", &as_changes(&put_in), None).unwrap();
    let from = "### Items\n\n- call +1 555\n- b\n";
    let now = written(write(
        "Items",
        from,
        &from.replace("- b", "- b\n- c").replace("555", "556"),
    ));
    assert!(
        now.contains("### Items\n\n- x\n\n### Items\n\n- call +1 556\n- b\n- c\n"),
        "{now}"
    );
    // none has a line of it, two have as many, and an empty one is found while there is one
    gone(write("Items", "### Items\n\n- other\n", "### Items\n\n- mine\n"));
    let now = written(write("Items", "### Items\n\n- x\n", "### Items\n\n- x\n- b\n"));
    gone(write("Items", "### Items\n\n- b\n", "### Items\n\n- mine\n"));
    assert_eq!(page::read_page_text(&key, "alice").unwrap().text, now);
    let now = written(write("Empty", "### Empty\n", "### Empty\n\nMine.\n"));
    assert!(now.ends_with("### Empty\n\nMine.\n"), "{now}");
    let another = json!([{"insert": "### Empty", "section": "Minutes"}, {"find": "Mine.", "replace": ""}]);
    page::edit_page(&key, "alice", &as_changes(&another), None).unwrap();
    gone(write("Empty", "### Empty\n", "### Empty\n\nMine.\n"));
}

#[test]
fn typing_that_goes_on_is_stored_all_the_same() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, _) = team_page("TYPED", TEXT);
    let alice = client(&crate::join(&key, "alice", &[]).unwrap());
    crate::apply(&key, "alice", &type_paragraph(&alice, "Goes on.")).unwrap();
    let stored = || {
        let row = crate::stored(&key).unwrap().unwrap();
        row.get("snapshotText")
            .map(to_plain_string)
            .unwrap_or_default()
            .contains("Goes on.")
    };
    crate::tick();
    assert!(!stored(), "it is quiet for no moment yet");
    let room = crate::room_of(&key).unwrap();
    let since = crate::lock(&room).dirty.unwrap() - crate::FLUSH_LATEST;
    crate::lock(&room).dirty = Some(since);
    crate::tick();
    assert!(stored());
    assert!(crate::lock(&room).dirty.is_none());
    crate::leave_as(&key, Some("alice"));
    crate::tick();
}

#[test]
fn a_page_written_while_others_edit_it_has_what_both_wrote_or_is_refused() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    let (key, page_id) = team_page("WRITTEN", TEXT);
    let bob = client(&crate::join(&key, "bob", &[]).unwrap());
    crate::apply(&key, "bob", &type_paragraph(&bob, "From bob.")).unwrap();
    let _ = crate::take_events();

    // a service writes the page from the text of its last version
    write_page("WRITTEN", Some(&page_id), &TEXT.replace("Intro.", "A better intro."));
    let written = page_text("WRITTEN", "Plan");
    assert!(
        written.contains("A better intro.") && written.contains("From bob."),
        "{written}"
    );
    crate::tick();
    take_updates(&key, &bob);
    assert_eq!(crate::markdown::render(&bob).unwrap(), written, "bob sees it");
    let _ = crate::take_events();

    // the same lines: refused with the name of who wrote there, and nothing is changed
    crate::apply(&key, "bob", &type_paragraph(&bob, "And more.")).unwrap();
    moqui_core::screen::agent_tools::as_agent(|| {
        let changes = json!([{"find": "From bob.", "replace": "From bob, by an agent of alice."}]);
        page::edit_page(&key, "alice", &as_changes(&changes), None)
    })
    .unwrap();
    let parameters: BTreeMap<String, Value> = [
        ("wikiSpaceId", Value::string("WRITTEN")),
        ("wikiPageId", Value::string(&page_id)),
        ("pageName", Value::string("Plan")),
        ("pageText", Value::string(written.replace("From bob.", "Not from bob."))),
    ]
    .map(|(name, value)| (name.to_string(), value))
    .into();
    let _ = moqui_core::service::sync("org.moqui.resource.WikiServices.update#WikiPage", &parameters);
    let said = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    });
    let said = said.unwrap();
    assert!(said.contains("bob") && said.contains("changed the same part"), "{said}");
    assert_eq!(page_text("WRITTEN", "Plan"), written);
    crate::save(&key, None).unwrap();
    let saved = page_text("WRITTEN", "Plan");
    assert!(
        saved.contains("And more.") && saved.contains("by an agent of alice"),
        "{saved}"
    );

    // with no change of anyone's open, the text is written as it is given
    let exact = "# Plan\n\n* one\n* two\n";
    write_page("WRITTEN", Some(&page_id), exact);
    assert_eq!(page_text("WRITTEN", "Plan"), exact);
    crate::tick();
    let now = crate::snapshot(&key).unwrap();
    assert_eq!(now, "# Plan\n\n- one\n- two\n", "and those who have it open see it");
    crate::leave_as(&key, Some("bob"));
    crate::tick();
    assert_eq!(page_text("WRITTEN", "Plan"), exact, "with no version of the same text");
}

/// A page changed outside (a file copied, a git pull) with no change open: the document stays the one another server has open,
/// so its text is there once when the two meet.
#[test]
fn a_page_changed_outside_is_the_same_document_on_every_server() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, _) = team_page("OUTSIDE", TEXT);
    // another server's reader has the document of the first text
    let there = client(&crate::join(&key, "alice", &[]).unwrap());
    crate::leave_as(&key, Some("alice"));
    crate::tick();
    let info = call(
        "org.moqui.resource.WikiServices.get#WikiPageInfo",
        &[
            ("wikiSpaceId", Value::string("OUTSIDE")),
            ("pagePath", Value::string("Plan")),
        ],
    );
    let location = to_plain_string(info.get("pageLocation").unwrap());
    let outside = TEXT.replace("Intro.", "Another intro.");
    ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory()
            .resource()
            .write_bytes(&location, outside.as_bytes())
            .unwrap();
    });
    assert_eq!(
        page::read_page_text(&key, "alice").unwrap().text,
        outside,
        "read, and nothing written"
    );
    let here = crate::join(&key, "alice", &[]).unwrap();
    there
        .transact_mut()
        .apply_update(Update::decode_v1(&here.update).unwrap())
        .unwrap();
    assert_eq!(crate::markdown::render(&there).unwrap(), outside);
    crate::leave_as(&key, Some("alice"));
    crate::tick();
}

#[test]
fn an_agent_is_shown_at_the_page_it_works_on() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    user(&facade, "alice");
    login("alice");
    let (key, page_id) = team_page("SHOWN", TEXT);
    let origin = |agent: &str| {
        let origin = moqui_core::context::AgentOrigin {
            agent_id: agent.into(),
            run_id: None,
            withheld: None,
            floor_scope: None,
            mesh_session: None,
        };
        ExecutionContext::with_current(|ec| ec.set_agent_origin(Some(origin)));
    };
    let edit = |changes: Json, working: Option<&str>| {
        let working = working.map(|section| Working {
            section: section.into(),
            minutes: None,
        });
        page::edit_page(&key, "alice", &as_changes(&changes), working.as_ref())
    };
    let here = || agents::at([key.as_str()]).unwrap().remove(&key).unwrap_or_default();
    edit(json!([{"insert": "By alice.", "section": "Notes"}]), None).unwrap();
    assert_eq!(here(), [], "a person's own");

    origin("DEV");
    edit(json!([{"insert": "By an agent.", "section": "Notes"}]), None).unwrap();
    let one = here().remove(0);
    assert_eq!(
        (one.agent.as_str(), one.section.as_str(), one.taken),
        ("Assist", "Notes", false)
    );
    assert!(one.edits);
    // an agent of another program has no screen whose tool it calls, and its change is not alice's own all the same
    assert!(crate::stored_editors(&key).unwrap().contains("assist:alice"));
    assert_eq!(agents::own_key().unwrap(), Some(one.agent_key.clone()));
    let id = [("wikiPageId".into(), Value::string(&page_id))].into();
    let record = record_key(&facade, "moqui.resource.wiki.WikiPage", &id)
        .unwrap()
        .unwrap();
    let there = facade.watches().watchers_of(record);
    assert_eq!(there.len(), 1);
    assert!(there[0].editing && there[0].key.user.starts_with(&format!("agent:{}:", one.agent_key)));

    // a section it takes stays its own while it edits elsewhere, until it is done with it
    assert_eq!(edit(json!([]), Some("Ideas")).unwrap_err().code, 400);
    edit(json!([]), Some("## Tasks")).unwrap();
    edit(json!([{"insert": "More.", "section": "Notes"}]), None).unwrap();
    let held = here().remove(0);
    assert_eq!((held.section.as_str(), held.taken), ("Tasks", true));
    assert!(held.until > one.until + 600_000, "for a quarter of an hour");
    origin("OTHER");
    edit(json!([{"insert": "- by another", "section": "Tasks"}]), None).unwrap();
    assert_eq!(here().len(), 2, "it stops nobody");
    // one that only says where it works edits nothing
    origin("THIRD");
    edit(json!([]), Some("Notes")).unwrap();
    assert_eq!(here().iter().filter(|one| !one.edits).count(), 1);
    edit(json!([]), Some("")).unwrap();
    origin("DEV");
    edit(json!([]), Some("")).unwrap();
    assert_eq!(here().len(), 1);

    // what it takes out is told, and it is shown for that too
    let text = page::read_page_text(&key, "alice").unwrap().text;
    let gone = json!([{"section": "Notes", "delete": true, "revision": revision(&text, "Notes")}]);
    match edit(gone, None).unwrap() {
        PageEdit::Written { changed, removed, .. } => {
            assert_eq!((changed.len(), removed), (0, vec!["Notes".to_string()]));
        }
        moved => panic!("{moved:?}"),
    }
    assert_eq!(here().len(), 2);
    crate::lock(crate::rooms()).clear();
}

/// An agent of another program that signed in by OAuth gets another key each hour, and is the same one.
#[test]
fn an_agent_with_a_new_key_of_its_grant_is_the_same_one() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let mut grant = facade.make_value("moqui.agent.AgentMcpOAuthGrant").unwrap();
    grant.set("mcpOAuthGrantId", Value::string("GRANT_1"));
    grant.set("loginKey", Value::string("key-1"));
    grant.create(&facade).unwrap();
    let known_by = |key: &str| agents::signed_in_with(&facade, Some(key)).unwrap();
    let before = known_by("key-1");
    grant.set("loginKey", Value::string("key-2"));
    grant.update(&facade).unwrap();
    assert_eq!(known_by("key-2"), before);
    assert_eq!(known_by("a key of no grant"), "a key of no grant");
}
