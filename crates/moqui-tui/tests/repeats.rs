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

//! What a section-iterate repeats has the number of its entry in its ID and nothing else (`FindIt~2`): an open dialog, what is
//! typed and the focus go with the entry's record all the same, and to no other.

use std::collections::BTreeMap;
use std::sync::Mutex;

use moqui_tui::{
    Choice, Key, KeyPress, LinkError, Overlay, ScreenLink, ScreenModel, Session, ShellInfo, TransitionOutcome,
};
use serde_json::{json, Value};

const PATH: &str = "/apps/app/Folders";

/// A page of folders, as Media's Libraries have them: each with a dialog to change it, one to disconnect it whose link says which,
/// one that loads its body, a note to type in and a link that acts at once.
#[derive(Default)]
struct Server {
    folders: Mutex<Vec<&'static str>>,
    /// Another page than that of the folders.
    nodes: Mutex<Vec<Value>>,
    saved: Mutex<Vec<(String, BTreeMap<String, String>)>>,
}

impl Server {
    fn text(&self) -> String {
        let nodes = self.nodes.lock().unwrap();
        if !nodes.is_empty() {
            let screen = json!({ "path": PATH, "pathList": ["apps", "app", "Folders"], "title": "Folders" });
            return json!({ "v": 1, "screen": screen, "c": *nodes }).to_string();
        }
        let folders = self.folders.lock().unwrap();
        let entry = |(at, folder): (usize, &&'static str)| {
            let id = |base: &str| {
                if at == 0 {
                    base.to_string()
                } else {
                    format!("{base}~{}", at + 1)
                }
            };
            let hidden = json!([{ "name": "libraryId", "value": "Home" }, { "name": "folderKey", "value": folder }]);
            let field = |form: &str, name: &str| json!({ "t": "field", "id": id(&format!("{form}.{name}")), "name": name, "title": name, "w": { "kind": "textLine", "value": "" } });
            let save = |form: &str| json!({ "t": "field", "id": id(&format!("{form}.save")), "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } });
            let form = |form: &str, name: &str| {
                json!({ "t": "form", "id": id(form), "name": form, "writes": true, "method": "post", "transitionUrl": format!("/{form}"),
                    "hidden": hidden, "c": [field(form, name), save(form)] })
            };
            let post = |link: &str| {
                let ask = if link == "Take" { "Take it out?" } else { "" };
                json!({ "t": "link", "id": id(link), "text": link, "method": "post", "writes": true, "confirm": ask,
                    "url": format!("/{link}?libraryId=Home&folderKey={folder}") })
            };
            vec![
                json!({ "t": "text", "id": id("name"), "text": folder }),
                json!({ "t": "dialog", "id": id("Change"), "button": "Change", "title": format!("Change {folder}"), "c": [form("Edit", "pattern")] }),
                json!({ "t": "dialog", "id": id("Remove"), "button": "Remove", "title": "Remove it", "c": [post("Disconnect")] }),
                json!({ "t": "dynamicDialog", "id": id("View"), "button": "View", "title": "View", "url": format!("/view?folderKey={folder}") }),
                form("Say", "note"),
                post("Keep"),
                post("Take"),
            ]
        };
        let entries: Vec<Value> = folders.iter().enumerate().flat_map(entry).collect();
        let row = |(at, folder): (usize, &&'static str)| {
            json!({ "id": at.to_string(), "cells": [folder, { "t": "link", "id": format!("Rows.drop.{at}"), "text": "Drop", "method": "post", "writes": true,
                "confirm": "Drop it?", "url": format!("/Drop?folderKey={folder}") }] })
        };
        let rows: Vec<Value> = folders.iter().enumerate().map(row).collect();
        json!({
            "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Folders"], "title": "Folders" },
            "c": [{ "t": "link", "id": "Top", "text": "Top", "url": "/apps/app/Other" },
                { "t": "section", "id": "Folders", "name": "Folders", "iterate": true, "c": entries },
                { "t": "formList", "id": "Rows", "name": "Rows", "columns": [{ "title": "Folder" }, { "title": "" }], "rows": rows }]
        })
        .to_string()
    }
}

impl ScreenLink for Server {
    fn level(&self, _path: &str, _parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        ScreenModel::from_json(&self.text()).map_err(LinkError::Model)
    }

    fn transition(
        &self,
        url: &str,
        _method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        self.saved.lock().unwrap().push((url.to_string(), fields.clone()));
        Ok(TransitionOutcome::saved("Saved"))
    }

    fn json(&self, _url: &str, _method: &str, _parameters: &BTreeMap<String, String>) -> Result<Value, LinkError> {
        Ok(json!({}))
    }

    fn options(&self, _url: &str, _parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        Ok(Vec::new())
    }

    fn shell(&self, _path: &str) -> Result<ShellInfo, LinkError> {
        Ok(ShellInfo::default())
    }
}

struct Ben {
    server: Server,
    session: Session,
}

impl Ben {
    fn new(folders: &[&'static str]) -> Self {
        let server = Server::default();
        *server.folders.lock().unwrap() = folders.to_vec();
        let mut session = Session::start(PATH);
        session.run_now(&server);
        Self { server, session }
    }

    fn at_page(nodes: Vec<Value>) -> Self {
        let server = Server::default();
        *server.nodes.lock().unwrap() = nodes;
        let mut session = Session::start(PATH);
        session.run_now(&server);
        Self { server, session }
    }

    /// The page is this now, and is read again.
    fn shows(&mut self, nodes: Vec<Value>) {
        *self.server.nodes.lock().unwrap() = nodes;
        self.press(Key::F(5));
    }

    /// What the last request posted under this name.
    fn posted(&self, name: &str) -> Option<String> {
        self.server.saved.lock().unwrap().last()?.1.get(name).cloned()
    }

    fn press(&mut self, key: Key) {
        self.session.press(&KeyPress::plain(key), &self.server);
    }

    /// Press the button or the link, or go to the field.
    fn at(&mut self, id: &str) {
        assert!(self.session.focus_key(id), "{id}");
    }

    fn typed(&mut self, id: &str, text: &str) {
        self.at(id);
        text.chars().for_each(|ch| self.press(Key::Char(ch)));
    }

    /// The page has these folders now, and is read again.
    fn reads(&mut self, folders: &[&'static str]) {
        *self.server.folders.lock().unwrap() = folders.to_vec();
        self.press(Key::F(5));
    }

    /// The folder that the last request was for: a form posts it, and a link has it in its address.
    fn sent(&self) -> Option<String> {
        let saved = self.server.saved.lock().unwrap();
        saved.last().map(|(url, fields)| {
            let of_link = url.split("folderKey=").nth(1).map(str::to_string);
            fields.get("folderKey").cloned().or(of_link).unwrap_or_default()
        })
    }
}

/// The dialog of the second entry, which is the first when another person took that away.
#[test]
fn an_open_dialog_goes_with_its_entry() {
    let mut ben = Ben::new(&["Music", "Films", "Books"]);
    ben.at("Change~2");
    ben.press(Key::Enter);
    assert_eq!(ben.session.dialogs_open(), ["Change~2"]);
    ben.typed("Edit.pattern~2", "Private");
    ben.reads(&["Films", "Books"]);
    assert_eq!(ben.session.dialogs_open(), ["Change"]);
    assert_eq!(
        (ben.session.buffer("Edit.pattern"), ben.session.buffer("Edit.pattern~2")),
        ("Private", "")
    );
    assert_eq!(ben.session.focus_id(), "Edit.pattern");
    ben.at("Edit.save");
    ben.press(Key::Enter);
    assert_eq!(ben.sent(), Some("Films".to_string()));
}

/// "Disconnect it" is for the folder that the dialog was opened for.
#[test]
fn a_link_in_an_open_dialog_is_for_its_entry() {
    let mut ben = Ben::new(&["Music", "Films", "Books"]);
    ben.at("Remove~2");
    ben.press(Key::Enter);
    ben.reads(&["Films", "Books"]);
    let open: Vec<String> = ben.session.dialogs_open().iter().map(ToString::to_string).collect();
    let link = open[0].replace("Remove", "Disconnect");
    ben.at(&link);
    ben.press(Key::Enter);
    assert_eq!(ben.sent(), Some("Films".to_string()), "{open:?}");
}

/// One whose link says which, and one that loads its body.
#[test]
fn a_dialog_is_known_by_its_link_and_its_body() {
    for dialog in ["Remove", "View"] {
        let mut ben = Ben::new(&["Music", "Films", "Books"]);
        ben.at(&format!("{dialog}~2"));
        ben.press(Key::Enter);
        ben.reads(&["Films", "Books"]);
        assert_eq!(ben.session.dialogs_open(), [dialog]);
        // and further down when one came
        ben.reads(&["Art", "Music", "Films", "Books"]);
        assert_eq!(ben.session.dialogs_open(), [format!("{dialog}~3")]);
    }
}

/// The entry is gone: so is its dialog, and what was typed is said. Also when another is the only one now, as it was.
#[test]
fn a_dialog_of_an_entry_that_is_gone_is_closed() {
    for (before, id, now) in [
        (vec!["Music", "Films", "Books"], "~2", vec!["Music", "Books"]),
        (vec!["Films"], "", vec!["Books"]),
    ] {
        let mut ben = Ben::new(&before);
        ben.at(&format!("Change{id}"));
        ben.press(Key::Enter);
        ben.typed(&format!("Edit.pattern{id}"), "Private");
        ben.reads(&now);
        assert_eq!(ben.session.dialogs_open(), Vec::<String>::new(), "{now:?}");
        assert!(ben.session.message().contains("Private"), "{}", ben.session.message());
        assert_eq!(ben.session.buffer(&format!("Edit.pattern{id}")), "");
        // and it is there again with its entry
        ben.reads(&before);
        assert_eq!(ben.session.buffer(&format!("Edit.pattern{id}")), "Private");
    }
}

/// What is typed in the entries themselves, and the link or the button the cursor is on.
#[test]
fn text_and_focus_go_with_their_entry() {
    let mut ben = Ben::new(&["Music", "Films", "Books"]);
    ben.typed("Say.note~2", "ours");
    ben.reads(&["Films", "Books"]);
    assert_eq!(
        (ben.session.buffer("Say.note"), ben.session.buffer("Say.note~2")),
        ("ours", "")
    );
    ben.at("Keep");
    ben.reads(&["Music", "Films", "Books"]);
    assert_eq!(ben.session.focus_id(), "Keep~2");
    // of one that is gone it is on none of another's
    ben.reads(&["Music", "Books"]);
    assert!(
        !ben.session.focus_id().starts_with("Keep"),
        "{}",
        ben.session.focus_id()
    );
    ben.press(Key::Enter);
    assert_eq!(ben.sent(), None);
}

/// Entries that nothing they send tells from each other: what is open is closed when they are not what they were.
#[test]
fn an_entry_that_cannot_be_told_from_another_is_not_taken_for_it() {
    let mut ben = Ben::new(&["Music", "Same", "Same"]);
    ben.at("Change~2");
    ben.press(Key::Enter);
    ben.typed("Edit.pattern~2", "Private");
    ben.reads(&["Music", "Same", "Same"]);
    assert_eq!(ben.session.dialogs_open(), ["Change~2"], "nothing changed");
    ben.reads(&["Same", "Same", "Books"]);
    assert_eq!(ben.session.dialogs_open(), Vec::<String>::new());
    assert!(ben.session.message().contains("Private"), "{}", ben.session.message());
}

/// A question that is open as the page comes is not answered for the entry, or the row, that has the place then.
#[test]
fn a_question_is_answered_for_its_entry_only() {
    for in_list in [false, true] {
        let mut ben = Ben::new(&["Music", "Films", "Books"]);
        // the answer to F5 comes while the question is open
        let ask = |ben: &mut Ben| {
            if in_list {
                ben.at("Rows");
                ben.press(Key::Down);
                ben.press(Key::F(10));
                "Drop".chars().for_each(|ch| ben.press(Key::Char(ch)));
            } else {
                ben.at("Take~2");
                ben.press(Key::Enter);
            }
            let asked = ben.session.top_overlay();
            assert!(matches!(asked, Some(Overlay::Confirm(_))), "{asked:?}");
        };
        ben.session.on_key(&KeyPress::plain(Key::F(5)));
        let requests = ben.session.take_requests();
        assert!(!requests.is_empty());
        ask(&mut ben);
        *ben.server.folders.lock().unwrap() = vec!["Films", "Books"];
        for request in requests {
            let reply = ben.server.answer(&request);
            ben.session.on_reply(request.id, reply);
        }
        assert!(ben.session.top_overlay().is_none());
        ben.press(Key::Char('y'));
        assert_eq!(ben.sent(), None);
        if !in_list {
            assert_eq!(ben.session.focus_id(), "Take");
        }
    }
}

/// An id as the server numbers it: `at` counts from 0.
fn numbered(base: &str, at: usize) -> String {
    if at == 0 {
        base.to_string()
    } else {
        format!("{base}~{}", at + 1)
    }
}

fn hidden(id: &str, name: &str, value: &str) -> Value {
    json!({ "t": "field", "id": id, "name": name, "title": "", "w": { "kind": "hidden", "value": value } })
}

fn text_line(id: &str) -> Value {
    json!({ "t": "field", "id": id, "name": "text", "title": "Text", "w": { "kind": "textLine", "value": "" } })
}

fn save(id: &str) -> Value {
    json!({ "t": "field", "id": id, "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } })
}

/// A dialog whose title and texts are the same in each entry, with what it is of in hidden fields, as a form-single has them:
/// `values` are those of the entry.
fn dialog(at: usize, values: &[(&str, &str)]) -> Value {
    let id = |name: &str| numbered(name, at);
    let mut fields: Vec<Value> = values
        .iter()
        .map(|(name, value)| hidden(&id(&format!("Form.{name}")), name, value))
        .collect();
    fields.push(hidden(&id("Form.what"), "what", "change"));
    fields.push(text_line(&id("Form.text")));
    fields.push(save(&id("Form.save")));
    json!({ "t": "dialog", "id": id("Change"), "button": "Change", "title": "Change", "c": [
        { "t": "form", "id": id("Form"), "name": "Form", "writes": true, "method": "post", "transitionUrl": "/act", "c": fields }] })
}

fn iterated(nodes: Vec<Value>) -> Value {
    json!({ "t": "section", "id": "Entries", "name": "Entries", "iterate": true, "c": nodes })
}

/// The values of each entry are in fields that are hidden: the dialog goes with them, and to no other.
#[test]
fn an_entry_is_known_by_its_hidden_fields() {
    let page = |items: &[&str]| {
        let entry = |(at, item): (usize, &&str)| dialog(at, &[("itemId", item)]);
        vec![iterated(items.iter().enumerate().map(entry).collect())]
    };
    for (now, open) in [
        // it moved to the end, one above it went, one came above it
        (vec!["Music", "Books", "Games", "Films"], Some("~4")),
        (vec!["Films", "Books", "Games"], Some("")),
        (vec!["Art", "Music", "Films", "Books", "Games"], Some("~3")),
        // another is in its place
        (vec!["Music", "New", "Books", "Games"], None),
        (vec!["Music", "Books", "Games"], None),
    ] {
        let mut ben = Ben::at_page(page(&["Music", "Films", "Books", "Games"]));
        ben.at("Change~2");
        ben.press(Key::Enter);
        ben.typed("Form.text~2", "Private");
        ben.shows(page(&now));
        let Some(number) = open else {
            assert_eq!(ben.session.dialogs_open(), Vec::<String>::new(), "{now:?}");
            assert!(ben.session.message().contains("Private"), "{}", ben.session.message());
            continue;
        };
        assert_eq!(ben.session.dialogs_open(), [format!("Change{number}")], "{now:?}");
        ben.at(&format!("Form.save{number}"));
        ben.press(Key::Enter);
        assert_eq!(
            (ben.posted("itemId"), ben.posted("text")),
            (Some("Films".to_string()), Some("Private".to_string())),
            "{now:?}"
        );
    }
}

/// An item is of an order and is one of it: another of the same order is not taken for it. Its state may be another.
#[test]
fn an_entry_is_known_by_all_that_it_posts() {
    type Entry = [(&'static str, &'static str); 3];
    let entry = |order, seq, status| [("orderId", order), ("seq", seq), ("statusId", status)];
    let page = |entries: &[Entry]| {
        let of = |(at, values): (usize, &Entry)| dialog(at, values);
        vec![iterated(entries.iter().enumerate().map(of).collect())]
    };
    let other = entry("O2", "1", "Placed");
    for (before, now, open) in [
        (
            vec![other, entry("O1", "1", "Placed")],
            vec![other, entry("O1", "2", "Placed")],
            None,
        ),
        (
            vec![other, entry("O1", "1", "Placed")],
            vec![entry("O1", "1", "Sent"), other],
            Some("Change"),
        ),
        // also when it is alone
        (vec![entry("O1", "1", "Placed")], vec![entry("O1", "2", "Placed")], None),
        (
            vec![entry("O1", "1", "Placed")],
            vec![entry("O1", "1", "Sent")],
            Some("Change"),
        ),
    ] {
        let mut ben = Ben::at_page(page(&before));
        ben.at(&numbered("Change", before.len() - 1));
        ben.press(Key::Enter);
        ben.shows(page(&now));
        assert_eq!(
            ben.session.dialogs_open(),
            open.into_iter().collect::<Vec<_>>(),
            "{now:?}"
        );
    }
}

/// A list in each entry, whose key fields say which row it is in that list alone: the row's editor is of its group.
#[test]
fn a_row_of_a_list_in_an_entry_stays_in_its_group() {
    type Group = (&'static str, &'static [&'static str]);
    let page = |groups: &[Group]| {
        let list = |(at, (group, items)): (usize, &Group)| {
            let id = numbered("Items", at);
            let row = |(row, seq): (usize, &&str)| {
                json!({ "id": row.to_string(), "hidden": [{ "name": "groupId", "value": group }, { "name": "seq", "value": seq }],
                    "cells": [seq, text_line(&format!("{id}.text.{row}")), save(&format!("{id}.save.{row}"))] })
            };
            let rows: Vec<Value> = items.iter().enumerate().map(row).collect();
            json!({ "t": "formList", "id": id, "name": "Items", "keyFields": ["seq"], "transitionUrl": "/item", "writes": true,
                "columns": [{ "title": "Seq" }, { "title": "Text" }, { "title": "" }], "rows": rows })
        };
        vec![iterated(groups.iter().enumerate().map(list).collect())]
    };
    let [a, b, c]: [Group; 3] = [("A", &["01", "02"]), ("B", &["01", "02"]), ("C", &["01", "02"])];
    for (now, is_there) in [(vec![b, c], true), (vec![a, c], false), (vec![c, a, b], true)] {
        let mut ben = Ben::at_page(page(&[a, b, c]));
        ben.at("Items~2");
        ben.press(Key::Enter);
        assert!(matches!(ben.session.top_overlay(), Some(Overlay::Row(id, 0)) if id == "Items~2"));
        ben.typed("Items~2.text.0", "ours");
        ben.shows(page(&now));
        if !is_there {
            assert!(ben.session.top_overlay().is_none(), "{:?}", ben.session.top_overlay());
            assert!(ben.session.message().contains("ours"), "{}", ben.session.message());
            // it is there again with its group
            ben.shows(page(&[a, b, c]));
            assert_eq!(ben.session.buffer("Items~2.text.0"), "ours");
            continue;
        }
        let Some(Overlay::Row(id, 0)) = ben.session.top_overlay() else {
            panic!("{:?}", ben.session.top_overlay());
        };
        let button = format!("{id}.save.0");
        ben.at(&button);
        ben.press(Key::Enter);
        let posted = ["groupId", "seq", "text"].map(|name| ben.posted(name).unwrap_or_default());
        assert_eq!(posted, ["B", "01", "ours"], "{now:?}");
    }
}

/// The cursor, what is marked and the focus of a list in an entry go with its group, whose list has another number then: the rows
/// of the next group have the same marks.
#[test]
fn the_cursor_and_the_marks_of_a_list_in_an_entry_go_with_its_group() {
    let page = |groups: &[&str]| {
        let list = |(at, group): (usize, &&str)| {
            let row = |seq: &str| {
                json!({ "id": seq, "selectId": seq, "hidden": [{ "name": "groupId", "value": group }, { "name": "seq", "value": seq }],
                    "cells": [seq] })
            };
            json!({ "t": "formList", "id": numbered("Items", at), "name": "Items", "keyFields": ["seq"],
                "rowSelection": { "idField": "seq", "parameter": "seqs", "listMode": "true" },
                "columns": [{ "title": "Seq" }], "rows": [row("01"), row("02")] })
        };
        vec![iterated(groups.iter().enumerate().map(list).collect())]
    };
    let marks = |ben: &Ben, id: &str| {
        ben.session
            .selected(id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect::<Vec<_>>()
    };
    for (now, place) in [
        (vec!["B", "C"], Some("Items")),
        (vec!["C", "A", "B"], Some("Items~3")),
        (vec!["A", "C"], None),
    ] {
        let mut ben = Ben::at_page(page(&["A", "B", "C"]));
        ben.at("Items~2");
        ben.press(Key::Down);
        ben.press(Key::Char(' '));
        assert_eq!(
            (ben.session.row_at("Items~2"), marks(&ben, "Items~2")),
            (1, vec!["02".to_string()])
        );
        ben.shows(page(&now));
        for id in ["Items", "Items~2", "Items~3"] {
            let is_its = place == Some(id);
            assert_eq!(marks(&ben, id).len(), usize::from(is_its), "{id} of {now:?}");
            assert_eq!(ben.session.row_at(id), usize::from(is_its), "{id} of {now:?}");
        }
        if let Some(place) = place {
            assert_eq!(ben.session.focus_id(), place);
        }
    }
}

/// Entries in a row of a list, each with a dialog: the row is the same one, and the dialog is its entry's.
#[test]
fn a_dialog_of_an_entry_in_a_row_stays_with_it() {
    let page = |items: &[&str]| {
        let mut cells = vec![json!("A")];
        cells.extend(
            items
                .iter()
                .enumerate()
                .map(|(at, item)| dialog(at, &[("itemId", item)])),
        );
        vec![
            json!({ "t": "formList", "id": "Groups", "name": "Groups", "keyFields": ["groupId"], "columns": [{ "title": "Group" }, { "title": "" }],
            "rows": [{ "id": "0", "hidden": [{ "name": "groupId", "value": "A" }], "cells": ["A", cells] }] }),
        ]
    };
    for (now, open) in [
        (vec!["Films", "Books"], Some("Change")),
        (vec!["Music", "Books"], None),
        (vec!["Music", "New", "Books"], None),
    ] {
        let mut ben = Ben::at_page(page(&["Music", "Films", "Books"]));
        ben.at("Groups");
        ben.press(Key::F(10));
        ben.press(Key::Down);
        ben.press(Key::Enter);
        assert_eq!(ben.session.dialogs_open(), ["Change~2"]);
        ben.typed("Form.text~2", "Private");
        ben.shows(page(&now));
        assert_eq!(
            ben.session.dialogs_open(),
            open.into_iter().collect::<Vec<_>>(),
            "{now:?}"
        );
        if open.is_some() {
            assert_eq!(ben.session.buffer("Form.text"), "Private");
        } else {
            assert_eq!(ben.session.buffer("Form.text~2"), "", "{now:?}");
            assert!(ben.session.message().contains("Private"), "{}", ben.session.message());
        }
    }
}

/// A link that does another thing once it was pressed has the focus still, and only that of its entry.
#[test]
fn the_focus_stays_on_a_link_that_says_another_thing() {
    let page = |folders: &[(&str, &str)]| {
        let link = |(at, (folder, paused)): (usize, &(&str, &str))| {
            let text = if *paused == "Y" { "Go on" } else { "Pause" };
            json!({ "t": "link", "id": numbered("Pause", at), "text": text, "method": "post", "writes": true, "url": format!("/pause?folderId={folder}&isPaused={paused}") })
        };
        let top = json!({ "t": "link", "id": "Top", "text": "Top", "url": "/apps/app/Other" });
        vec![top, iterated(folders.iter().enumerate().map(link).collect())]
    };
    let mut ben = Ben::at_page(page(&[("Music", "N"), ("Films", "N"), ("Books", "N")]));
    ben.at("Pause~2");
    ben.shows(page(&[("Films", "Y"), ("Books", "N")]));
    assert_eq!(ben.session.focus_id(), "Pause");
    ben.shows(page(&[("Books", "N"), ("Games", "N")]));
    assert_eq!(ben.session.focus_id(), "Top");
}
