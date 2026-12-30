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
    saved: Mutex<Vec<(String, BTreeMap<String, String>)>>,
}

impl Server {
    fn text(&self) -> String {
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
