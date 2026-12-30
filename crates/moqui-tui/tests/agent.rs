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

//! The agent mode: one command line in, one settled answer out, with elements found by id, number or label.

use std::collections::BTreeMap;

use moqui_tui::{
    gallery_link, AdminSetup, Agent, Choice, FakeLink, KeyScheme, LinkCall, MenuItem, ShellInfo, GALLERY_DETAIL_PATH,
    GALLERY_LIST_PATH,
};

const GEO_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/geo", "title": "Geo" },
  "c": [ { "t": "form", "id": "Geo", "name": "Geo", "transitionUrl": "/geo/save", "c": [
    { "t": "field", "id": "countryGeoId", "name": "countryGeoId", "title": "Country",
      "w": { "kind": "dropDown", "value": "USA", "options": [ { "value": "USA", "label": "USA" }, { "value": "CAN", "label": "Canada" } ] } },
    { "t": "field", "id": "state", "name": "stateProvinceGeoId", "title": "State",
      "w": { "kind": "dropDown", "value": "CA", "options": [ { "value": "CA", "label": "California" } ],
             "optionsUrl": "/states", "dependsOn": { "countryGeoId": "countryGeoId" } } },
    { "t": "field", "id": "city", "name": "city", "title": "City", "w": { "kind": "textLine", "value": "" } }
  ] } ]
}"#;

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

#[test]
fn an_answer_names_the_place_and_focus_and_ends_with_its_outcome() {
    let mut agent = Agent::open(gallery_link(), GALLERY_LIST_PATH, 100, 40);
    let answer = agent.run("look");
    assert!(answer.ok);
    let text = lines(&answer.text);
    assert_eq!(text[0], format!("path {GALLERY_LIST_PATH}"));
    assert!(text[1].starts_with("title "), "{}", answer.text);
    assert!(text[2].starts_with("focus "), "{}", answer.text);
    assert_eq!(text[3], "overlay none");
    assert_eq!(text.last(), Some(&"--- ok"));
    // The focused element is drawn in reverse video, so it is between [[ and ]].
    assert!(answer.text.contains("[["), "{}", answer.text);
}

/// An agent's keys are Classic whatever the user chose, so `key Right` follows a row; `--keys modern` changes that.
#[test]
fn an_agent_uses_classic_keys_unless_told() {
    let link = gallery_link();
    link.answer_shell(ShellInfo {
        key_scheme: Some(KeyScheme::Modern),
        ..ShellInfo::default()
    });
    let mut agent = Agent::open(link, GALLERY_LIST_PATH, 100, 40);
    assert_eq!(agent.session().key_scheme(), KeyScheme::Classic);
    assert!(agent.run("focus EnumList").ok);
    let answer = agent.run("key Right");
    assert!(answer.ok, "{}", answer.text);
    assert_eq!(agent.session().path(), GALLERY_DETAIL_PATH);
    agent.set_key_scheme(KeyScheme::Modern);
    assert_eq!(agent.session().key_scheme(), KeyScheme::Modern);
}

#[test]
fn a_download_is_handed_to_the_callers_policy_once_and_reports_success_or_failure() {
    let model = r#"{"v":1,"screen":{"path":"/exports"},"c":[{"t":"formList","id":"Files","name":"Files",
        "columns":[{"title":"Name"}],"rows":[],"exports":[{"kind":"csv","label":"CSV","url":"/exports/file"}]}]}"#;
    let link = FakeLink::from_json(&[model]).unwrap();
    link.answer_raw(
        "/exports/file",
        moqui_tui::RawBody {
            content_type: "text/csv".into(),
            file_name: "review.csv".into(),
            bytes: b"name\nFixture\n".to_vec(),
        },
    );
    let mut agent = Agent::open(link, "/exports", 100, 40);
    assert!(agent.run("key F10 Enter").ok);
    let mut saved = 0;
    assert!(agent.finish_downloads(|body| {
        saved += 1;
        assert_eq!(body.file_name, "review.csv");
        assert_eq!(body.bytes, b"name\nFixture\n");
        Ok("/downloads/review.csv".into())
    }));
    assert_eq!(saved, 1);
    assert!(agent.look().text.contains("Saved /downloads/review.csv"));
    assert!(!agent.finish_downloads(|_| panic!("the download is consumed once")));
    assert!(agent.run("key F10 Enter").ok);
    assert!(agent.finish_downloads(|_| Err("test destination is read only".into())));
    assert!(agent
        .look()
        .text
        .contains("Could not save the file: test destination is read only"));
}

/// A name that a closed dialog's field and a list's find field share is not guessed: the find is not opened, and the
/// answer says the dialog is to be opened first. A button named with the `…` it is drawn with opens its dialog.
#[test]
fn a_name_a_dialog_field_shares_with_a_find_field_opens_neither() {
    let shared = DIALOG_FIND_JSON.replace(r#""title": "Description""#, r#""title": "Owner""#);
    let mut agent = Agent::open(FakeLink::from_json(&[shared.as_str()]).unwrap(), "/groups", 100, 30);
    let set = agent.set_field("Owner", "ann");
    assert!(!set.ok, "{}", set.text);
    assert!(set.text.contains("overlay none"), "the find stays closed: {}", set.text);
    assert!(set.text.contains("open it first with do \"New Group\""), "{}", set.text);
    // a find's pattern is a find's: it opens the find, whatever a dialog shares the name
    let mut finding = Agent::open(FakeLink::from_json(&[shared.as_str()]).unwrap(), "/groups", 100, 30);
    let pattern = finding.set_field("Owner", "ann%");
    assert!(pattern.ok && pattern.text.contains("overlay find"), "{}", pattern.text);
    let opened = agent.run("do New Group…");
    assert!(opened.ok, "{}", opened.text);
    assert!(agent.set_field("Owner", "ann").ok);
    assert_eq!(agent.session().buffer("NewGroup.description"), "ann");
}

/// The text of a list row (its id) names the row: `do` moves to it and opens it, as `find` and Enter do.
#[test]
fn a_rows_text_opens_the_row() {
    let mut agent = Agent::open(gallery_link(), GALLERY_LIST_PATH, 100, 40);
    let opened = agent.run("do ENUM_00");
    assert!(opened.ok, "{}", opened.text);
    assert_eq!(agent.session().path(), GALLERY_DETAIL_PATH);
    let mut agent = Agent::open(gallery_link(), GALLERY_LIST_PATH, 100, 40);
    let none = agent.run("do NOT_A_ROW_ANYWHERE");
    assert!(none.text.contains("no element named"), "{}", none.text);
    assert_eq!(agent.session().path(), GALLERY_LIST_PATH);
    assert!(
        none.text.contains("\noverlay none\n"),
        "the search is not left open: {}",
        none.text
    );
}

#[test]
fn elements_are_found_by_label_id_and_number() {
    let mut agent = Agent::open(gallery_link(), GALLERY_LIST_PATH, 100, 40);
    let listed = agent.run("elements");
    assert!(listed.ok);
    let line = listed
        .text
        .lines()
        .find(|line| line.contains("openDetail"))
        .unwrap_or_else(|| panic!("{}", listed.text));
    assert!(line.contains("link") && line.contains("Open detail"), "{line}");
    let number: String = line[2..].chars().take_while(char::is_ascii_digit).collect();

    let focused = agent.run(&format!("focus #{number}"));
    assert!(focused.ok, "{}", focused.text);
    assert!(focused.text.contains("focus link openDetail"), "{}", focused.text);
    assert!(agent.run("focus openDetail").ok);
    let done = agent.run("do open detail");
    assert!(done.ok, "{}", done.text);
    assert_eq!(agent.session().path(), GALLERY_DETAIL_PATH);
    assert!(done.text.starts_with(&format!("path {GALLERY_DETAIL_PATH}")));
}

#[test]
fn set_types_a_field_and_chooses_a_drop_down_the_way_a_person_does() {
    let link = FakeLink::from_json(&[GEO_JSON]).unwrap();
    link.answer_options(
        "/states",
        BTreeMap::from([("countryGeoId".to_string(), "CAN".to_string())]),
        vec![Choice {
            value: "ON".to_string(),
            label: "Ontario".to_string(),
        }],
    );
    let mut agent = Agent::open(link.clone(), "/geo", 100, 30);
    let city = agent.run("set City Ottawa East");
    assert!(city.ok, "{}", city.text);
    assert_eq!(agent.session().buffer("city"), "Ottawa East");
    // no value, or "", empties it
    assert!(agent.run("set City").ok);
    assert_eq!(agent.session().buffer("city"), "");
    assert!(agent.run("set City Ottawa East").ok);
    assert!(agent.run("set City \"\"").ok);
    assert_eq!(agent.session().buffer("city"), "");
    // \s types a space the trimmed command line would lose at its ends
    assert!(agent.run("focus City").ok);
    assert!(agent.run("type \\sA\\s").ok);
    assert_eq!(agent.session().buffer("city"), " A ");
    assert!(agent.run("set City Ottawa East").ok);
    // By label; the dependent state's options are asked for and settled before the answer.
    let country = agent.run("set Country Canada");
    assert!(country.ok, "{}", country.text);
    assert_eq!(agent.session().buffer("countryGeoId"), "CAN");
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Options { url, .. } if url == "/states")));
    // By value.
    let state = agent.run("set state ON");
    assert!(state.ok, "{}", state.text);
    assert_eq!(agent.session().buffer("state"), "ON");
    let elements = agent.run("elements");
    assert!(elements.text.contains("= \"ON\""), "{}", elements.text);
    assert!(elements.text.contains("[changed]"), "{}", elements.text);
    // A choice that is not there is an error, and the field keeps its value.
    let wrong = agent.run("set Country Atlantis");
    assert!(!wrong.ok);
    assert!(
        wrong
            .text
            .ends_with("--- error no choice of countryGeoId matches \"Atlantis\""),
        "{}",
        wrong.text
    );
    assert_eq!(agent.session().buffer("countryGeoId"), "CAN");
}

#[test]
fn a_palette_search_is_settled_before_the_answer() {
    let link = gallery_link();
    link.answer_shell(ShellInfo {
        menu: vec![MenuItem {
            title: "Gallery".to_string(),
            url: "/Gallery".to_string(),
            children: Vec::new(),
            disabled: false,
            group: String::new(),
        }],
        ..ShellInfo::default()
    });
    link.answer_json(
        "/shellSearch",
        BTreeMap::from([
            ("text".to_string(), "so-1".to_string()),
            ("limit".to_string(), "5".to_string()),
        ]),
        serde_json::json!({ "groups": [{ "label": "Orders", "rows": [{ "title": "SO-10023", "url": "/o?orderId=SO-10023" }] }] }),
    );
    let mut agent = Agent::open(link, GALLERY_LIST_PATH, 100, 40);
    assert!(agent.run("key Ctrl+K").ok);
    let typed = agent.run("type so-1");
    assert!(typed.text.contains("SO-10023"), "{}", typed.text);
    assert!(typed.text.contains("overlay palette \"so-1\""), "{}", typed.text);
}

#[test]
fn json_answers_parse_and_errors_leave_the_session() {
    let mut agent = Agent::open(gallery_link(), GALLERY_LIST_PATH, 100, 40);
    let answer = agent.run("look --json");
    let value: serde_json::Value = serde_json::from_str(&answer.text).unwrap();
    assert_eq!(value["ok"], serde_json::json!(true));
    assert_eq!(value["path"], serde_json::json!(GALLERY_LIST_PATH));
    assert!(value["elements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|element| element["id"] == "openDetail"));
    assert!(value["screen"].as_array().unwrap().len() > 3);

    let unknown = agent.run("dance");
    assert!(!unknown.ok);
    assert!(unknown.text.ends_with("--- error unknown command dance; try help"));
    let missing = agent.run("do Nowhere at all");
    assert!(!missing.ok);
    assert!(missing.text.contains("no element named"), "{}", missing.text);
    assert!(!agent.run("key NotAKey").ok);
    assert!(agent.run("help").text.contains("Keys on this screen:"));
    assert!(agent.run("size 160x50").ok);
    assert!(!agent.run("size big").ok);

    assert!(agent.run("close").ok);
    assert!(agent.closed());
    assert!(!agent.run("look").ok);
}

const CONFIRM_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/c", "title": "Confirm" },
  "c": [ { "t": "form", "id": "C", "name": "C", "transitionUrl": "/c/save", "c": [
    { "t": "field", "id": "C.note", "name": "note", "title": "Note", "w": { "kind": "textLine", "value": "" } },
    { "t": "field", "id": "C.go", "name": "go", "title": "Go", "w": { "kind": "submit", "text": "Go", "confirm": "Really?" } }
  ] } ]
}"#;

#[test]
fn a_confirm_is_answered_by_its_choice_and_empty_rows_are_counted() {
    let link = FakeLink::from_json(&[CONFIRM_JSON]).unwrap();
    link.answer_transition("/c/save", moqui_tui::TransitionOutcome::saved("Saved"));
    let mut agent = Agent::open(link.clone(), "/c", 100, 40);
    let asked = agent.run("do Go");
    assert!(
        asked
            .text
            .contains("overlay confirm \"Really?\", choices No|Yes, at \"No\""),
        "{}",
        asked.text
    );
    let wrong = agent.run("do Maybe");
    assert!(
        wrong.text.ends_with("--- error the confirm's choices are No, Yes"),
        "{}",
        wrong.text
    );
    let saved = agent.run("do yes");
    assert!(saved.ok, "{}", saved.text);
    assert!(saved.text.contains("message Saved"), "{}", saved.text);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Transition { url, .. } if url == "/c/save")));
    // The rows between the form and the key line are one counted line, not thirty empty ones.
    assert!(saved.text.contains("empty rows)"), "{}", saved.text);
    assert!(!saved.text.contains("\n\n\n"), "{}", saved.text);
}

/// The login dialog's fields are elements while it is on top: `set` fills them, `do Log in` sends it, and the
/// password is never in an answer.
#[test]
fn the_login_dialog_is_filled_by_set_and_sent_by_do() {
    let link = gallery_link();
    link.require_login("secret-pw");
    link.require_code("123456", Vec::new());
    let mut agent = Agent::open(link.clone(), GALLERY_LIST_PATH, 100, 40);
    let listed = agent.run("elements");
    assert!(listed.text.contains("login.password"), "{}", listed.text);
    assert!(agent.run("set Username john").ok);
    let answer = agent.run("set Password secret-pw");
    assert!(answer.ok, "{}", answer.text);
    assert!(!answer.text.contains("secret-pw"), "{}", answer.text);
    let json = agent.run("elements --json");
    assert!(!json.text.contains("secret-pw"), "{}", json.text);
    assert!(json.text.contains("•••••••••"), "{}", json.text);
    // The right password wants the code: an error answer that says so, the dialog still open.
    let wanted = agent.run("do Log in");
    assert!(!wanted.ok, "{}", wanted.text);
    assert!(wanted.text.contains("Enter the code"), "{}", wanted.text);
    assert!(agent.run("set Code 123456").ok);
    let done = agent.run("do Log in");
    assert!(done.ok, "{}", done.text);
    assert!(done.text.contains("overlay none"), "{}", done.text);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Login { username, code, .. } if username == "john" && code == "123456")));
}

/// On a server with no accounts the dialog is "initial admin": its five fields and the ADMIN_ADV check are the
/// elements, `set` fills them by their labels (one of two words too), `do` on the check sets it, and `do Create and
/// log in` creates the account and logs in.
#[test]
fn the_setup_dialog_is_driven_by_set_and_do() {
    let link = gallery_link();
    link.require_login("old-pw");
    link.need_initial_admin(AdminSetup {
        min_length: 12,
        min_digits: 1,
        min_others: 1,
        secret_required: false,
    });
    let mut agent = Agent::open(link.clone(), GALLERY_LIST_PATH, 100, 40);
    let look = agent.run("look");
    assert!(look.text.contains("overlay initial admin"), "{}", look.text);
    let listed = agent.run("elements");
    assert!(listed.text.contains("login.fullName"), "{}", listed.text);
    assert!(listed.text.contains("login.joinAdvanced"), "{}", listed.text);
    for command in [
        "set Username ada",
        "set Password Secret-pass-1",
        "set Password again Secret-pass-1",
        "set Full name Ada Admin",
        "set Email ada@example.com",
    ] {
        let answer = agent.run(command);
        assert!(answer.ok, "{command}: {}", answer.text);
        assert!(!answer.text.contains("Secret-pass-1"), "{}", answer.text);
    }
    let check = agent.run("do login.joinAdvanced");
    assert!(check.ok, "{}", check.text);
    let done = agent.run("do Create and log in");
    assert!(done.ok, "{}", done.text);
    assert!(done.text.contains("overlay none"), "{}", done.text);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::CreateInitialAdmin(account)
        if account.username == "ada" && account.full_name == "Ada Admin" && account.join_advanced)));
}

/// A form whose transition writes, in a section-iterate entry (its domId ends `_1`), a find field with a from and a
/// thru part, a link that writes and one that does not.
const EDIT_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/edit", "title": "Edit" },
  "c": [
    { "t": "form", "id": "EditThing", "name": "EditThing", "domId": "EditThing_1", "writes": true, "transitionUrl": "/edit/save", "c": [
      { "t": "field", "id": "EditThing.description", "name": "description", "title": "Description", "w": { "kind": "textLine", "value": "Old" } },
      { "t": "field", "id": "EditThing.secret", "name": "secret", "title": "Secret", "w": { "kind": "password" } },
      { "t": "field", "id": "EditThing.when", "name": "when", "title": "When", "w": { "kind": "dateFind", "from": "", "thru": "" } },
      { "t": "field", "id": "EditThing.save", "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }
    ] },
    { "t": "form", "id": "Peek", "name": "Peek", "domId": "Peek", "transitionUrl": "/edit/peek", "c": [
      { "t": "field", "id": "Peek.note", "name": "note", "title": "Note", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "Peek.look", "name": "look", "title": "Look", "w": { "kind": "submit", "text": "Look" } }
    ] },
    { "t": "link", "id": "deleteIt", "text": "Delete", "url": "/edit/delete", "method": "post", "writes": true },
    { "t": "link", "id": "openOther", "text": "Other", "url": "/other" }
  ]
}"#;

/// What was typed in a password field is not in an answer, which may go in a log: the elements have its length.
#[test]
fn a_password_is_not_in_an_answer() {
    let link = FakeLink::from_json(&[EDIT_JSON]).unwrap();
    let mut agent = Agent::open(link, "/edit", 100, 30);
    for command in [
        "set Secret pine42",
        "elements",
        "elements --json",
        "look",
        "look --json",
    ] {
        let answer = agent.run(command).text;
        assert!(!answer.contains("pine42"), "{command}: {answer}");
    }
    let json: serde_json::Value = serde_json::from_str(&agent.run("elements --json").text).unwrap();
    let elements = json["elements"].as_array().unwrap();
    let secret = elements.iter().find(|element| element["id"] == "EditThing.secret");
    assert_eq!(secret.unwrap()["value"], "••••••");
    assert_eq!(secret.unwrap()["changed"], true);
}

#[test]
fn writes_are_marked_and_browser_values_go_in_by_dom_id_and_name() {
    let link = FakeLink::from_json(&[EDIT_JSON]).unwrap();
    let mut agent = Agent::open(link, "/edit", 100, 30);
    let plain = agent.run("elements");
    assert!(!plain.text.contains("[needs approval]"), "{}", plain.text);
    agent.set_marks_writes(true);
    let listed = agent.run("elements");
    let line = |id: &str| {
        listed
            .text
            .lines()
            .find(|line| line.contains(id))
            .unwrap_or_else(|| panic!("{id}: {}", listed.text))
            .to_string()
    };
    assert!(line("EditThing.save").ends_with("[needs approval]"), "{}", listed.text);
    assert!(line("deleteIt").ends_with("[needs approval]"), "{}", listed.text);
    assert!(!line("Peek.look").contains("[needs approval]"), "{}", listed.text);
    assert!(!line("openOther").contains("[needs approval]"), "{}", listed.text);
    let look = agent.run("look");
    assert!(look.text.contains("[needs approval] Save, Delete"), "{}", look.text);
    let json: serde_json::Value = serde_json::from_str(&agent.run("elements --json").text).unwrap();
    let writes: Vec<&str> = json["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|element| element["writes"] == serde_json::json!(true))
        .map(|element| element["id"].as_str().unwrap())
        .collect();
    assert_eq!(writes, ["EditThing.save", "deleteIt"]);

    // the browser's values, by the form's qvt id and the names it posts; a password and an unknown name are not taken
    let before = agent.snapshot();
    let ignored = agent
        .set_values(
            "EditThing_1",
            &BTreeMap::from([
                ("description".to_string(), "New".to_string()),
                ("when_from".to_string(), "2026-10-01".to_string()),
                ("secret".to_string(), "pw".to_string()),
                ("nothing".to_string(), "x".to_string()),
            ]),
        )
        .unwrap();
    assert_eq!(ignored, ["nothing", "secret"]);
    assert_eq!(agent.session().buffer("EditThing.description"), "New");
    assert_eq!(agent.session().buffer("EditThing.when#from"), "2026-10-01");
    assert!(agent.set_values("NoSuchForm", &BTreeMap::new()).is_err());
    assert_eq!(
        agent.unsaved(),
        BTreeMap::from([(
            "EditThing_1".to_string(),
            BTreeMap::from([
                ("description".to_string(), "New".to_string()),
                ("when_from".to_string(), "2026-10-01".to_string())
            ])
        )])
    );
    assert_eq!(
        agent.original_value("EditThing_1", "description").as_deref(),
        Some("Old")
    );

    // what the page does to follow: a fill per changed value, naming the form, its occurrence and the field
    let events = agent.follow(&before);
    let fills: Vec<&serde_json::Value> = events
        .iter()
        .filter(|(kind, _)| kind == "ui.fill")
        .map(|(_, payload)| payload)
        .collect();
    assert_eq!(fills.len(), 2, "{events:?}");
    let description = fills.iter().find(|fill| fill["field"] == "description").unwrap();
    assert_eq!(description["form"], "EditThing");
    assert_eq!(description["domId"], "EditThing_1");
    assert_eq!(description["occurrence"], 0);
    assert_eq!(description["scope"], "page");
    assert_eq!(description["value"], "New");
    assert_eq!(description["label"], "Description");
    assert_eq!(description["tuiId"], "EditThing.description");
    assert_eq!(description["part"], serde_json::Value::Null);
    let when = fills.iter().find(|fill| fill["field"] == "when_from").unwrap();
    assert_eq!(when["part"], "from");
    // the focus moved on the last set, not by a command
    let moved = agent.snapshot();
    assert!(agent.run("focus Note").ok);
    let focus = agent.follow(&moved);
    assert_eq!(focus.len(), 1, "{focus:?}");
    assert_eq!(focus[0].0, "ui.focus");
    assert_eq!(focus[0].1["tuiId"], "Peek.note");
    assert_eq!(focus[0].1["form"], "Peek");
    // a navigation is one event, and the edits it kept follow with it
    let here = agent.snapshot();
    agent.run("go /edit?x=1");
    let navigated = agent.follow(&here);
    assert_eq!(navigated[0].0, "ui.navigate", "{navigated:?}");
    assert_eq!(navigated[0].1["parameters"]["x"], "1");
}

#[test]
fn the_address_of_a_page_can_be_gone_to_again() {
    let link = FakeLink::from_json(&[EDIT_JSON]).unwrap();
    let mut agent = Agent::open(link, "/edit", 100, 30);
    // a value with a space and a & in it, as a search has
    let there = agent.run("go /edit?x=two words %26 more");
    assert_eq!(
        lines(&there.text)[0],
        "path /edit?x=two+words+%26+more",
        "{}",
        there.text
    );
    let again = agent.run("go /edit?x=two+words+%26+more");
    assert_eq!(lines(&again.text)[0], lines(&there.text)[0], "{}", again.text);
}

#[test]
fn a_name_that_finds_no_element_answers_the_nearest() {
    let link = FakeLink::from_json(&[EDIT_JSON]).unwrap();
    let mut agent = Agent::open(link, "/edit", 100, 30);
    let missing = agent.run("do Svae");
    assert!(!missing.ok);
    assert!(
        missing
            .text
            .ends_with("--- error no element named \"Svae\"; did you mean: Save (button)?"),
        "{}",
        missing.text
    );
    let far = agent.run("do Quantity");
    assert!(
        far.text.ends_with("no element named \"Quantity\"; see elements"),
        "{}",
        far.text
    );
    let set = agent.run("set Descripton Thing");
    assert!(set.text.contains("did you mean: Description (text)"), "{}", set.text);
    // a button as the screen draws it names the button
    for drawn in ["do < Save >", "do [Save]"] {
        let pressed = agent.run(drawn);
        assert!(!pressed.text.contains("no element named"), "{drawn}: {}", pressed.text);
    }
}

/// A dialog with a form, and a list with find fields (one a text find that begins).
const DIALOG_FIND_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/groups", "title": "Groups" },
  "c": [
    { "t": "dialog", "id": "NewGroupDialog", "title": "New Group", "button": "New Group", "c": [
      { "t": "form", "id": "NewGroup", "name": "NewGroup", "transitionUrl": "/groups/create", "c": [
        { "t": "field", "id": "NewGroup.description", "name": "description", "title": "Description",
          "w": { "kind": "textLine", "value": "" } },
        { "t": "field", "id": "NewGroup.go", "name": "go", "title": "Create", "w": { "kind": "submit", "text": "Create" } }
      ]}
    ]},
    { "t": "formList", "id": "Groups", "name": "Groups",
      "columns": [{ "title": "Group" }],
      "rows": [ { "id": "G1", "cells": ["G1"] } ],
      "paging": { "index": 0, "size": 10, "count": 1 },
      "headerFields": [
        { "t": "field", "id": "Groups.groupName", "name": "groupName", "title": "Group Name",
          "w": { "kind": "textFind", "value": "", "op": "begins", "not": false, "ic": true } },
        { "t": "field", "id": "Groups.owner", "name": "owner", "title": "Owner",
          "w": { "kind": "textFind", "value": "", "op": "contains", "not": false, "ic": true } },
        { "t": "field", "id": "Groups.find", "name": "find", "title": "Find", "w": { "kind": "submit", "text": "Find" } }
      ] }
  ]
}"#;

#[test]
fn a_field_out_of_reach_says_how_to_reach_it_and_a_find_filters_with_its_operator() {
    let link = FakeLink::from_json(&[DIALOG_FIND_JSON]).unwrap();
    let mut agent = Agent::open(link.clone(), "/groups", 100, 40);
    // the name and the value apart: a value with spaces is not read as part of the name
    let closed = agent.set_field("Description", "Agent eval hand-off");
    assert!(!closed.ok);
    assert!(
        closed.text.contains(
            "--- error Description is a field of the dialog \"New Group\", which is closed; open it first with do \"New Group\""
        ),
        "{}",
        closed.text
    );
    // the text command says the same of its leading words, not of the label and part of the value
    let typed = agent.run("set Description Agent eval hand-off");
    assert!(
        typed
            .text
            .contains("Description is a field of the dialog \"New Group\""),
        "{}",
        typed.text
    );
    assert!(agent.run("elements").text.contains("[find: do Find]"));

    assert!(agent.run("do New Group").ok);
    let set = agent.set_field("Description", "Agent eval hand-off");
    assert!(set.ok, "{}", set.text);
    assert_eq!(agent.session().buffer("NewGroup.description"), "Agent eval hand-off");
    assert!(agent.run("key Esc").ok);

    // a find field set while its find is closed opens the find; a value written as data takes it (`ann%` begins)
    let opened = agent.set_field("Owner", "ann%");
    assert!(opened.ok, "{}", opened.text);
    assert!(opened.text.contains("overlay find"), "{}", opened.text);
    assert!(agent.set_field("Group Name", "adm").ok);
    let found = agent.run("do Find");
    assert!(found.ok, "{}", found.text);
    let (path, parameters) = link
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            LinkCall::Level { path, parameters } => Some((path, parameters)),
            _ => None,
        })
        .next_back()
        .expect("the list again");
    assert_eq!(path, "/groups");
    assert_eq!(parameters.get("groupName").map(String::as_str), Some("adm"));
    assert_eq!(
        parameters.get("groupName_op").map(String::as_str),
        Some("begins"),
        "the field's own operator"
    );
    assert_eq!(
        parameters.get("owner").map(String::as_str),
        Some("ann"),
        "{parameters:?}"
    );
    assert_eq!(
        parameters.get("owner_op").map(String::as_str),
        Some("begins"),
        "{parameters:?}"
    );
}

/// The review's Cancel event form: a scope radio, a Notify check whose label is only its option, and the submit.
const CANCEL_EVENT_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/event", "title": "Event" },
  "c": [ { "t": "form", "id": "EventCancel", "name": "EventCancel", "transitionUrl": "/event/cancel", "c": [
    { "t": "field", "id": "EventCancel.scope", "name": "scope", "title": "It repeats: which events are cancelled?",
      "w": { "kind": "radio", "value": "this", "options": [ { "value": "this", "label": "This event" },
             { "value": "following", "label": "This and following" } ] } },
    { "t": "field", "id": "EventCancel.notify", "name": "notify", "title": "",
      "w": { "kind": "check", "value": "Y", "options": [ { "value": "Y", "label": "Tell the attendees it is cancelled" } ] } },
    { "t": "field", "id": "EventCancel.submitButton", "name": "submitButton", "title": "Submit Button",
      "w": { "kind": "submit", "text": "Cancel event" } },
    { "t": "field", "id": "EventCancel.note", "name": "note", "title": "Note to the attendees",
      "w": { "kind": "textLine", "value": "" } },
    { "t": "field", "id": "EventCancel.reason", "name": "reason", "title": "Reason for the note",
      "w": { "kind": "textLine", "value": "" } }
  ] } ]
}"#;

#[test]
fn a_name_is_whole_words_of_one_label_and_a_choice_is_never_pressed() {
    let link = FakeLink::from_json(&[CANCEL_EVENT_JSON]).unwrap();
    let mut agent = Agent::open(link.clone(), "/event", 100, 30);
    let posted = |link: &FakeLink| {
        link.calls()
            .iter()
            .any(|call| matches!(call, LinkCall::Transition { url, .. } if url == "/event/cancel"))
    };
    // `No` is part of the word Note, not a word of any label: it names nothing, and nothing is sent.
    let no = agent.run("do No");
    assert!(!no.ok, "{}", no.text);
    assert!(no.text.contains("no element named \"No\""), "{}", no.text);
    assert!(!posted(&link));
    // A check or radio named whole is a choice to set, not a control to press. The check has no title, so its one
    // option's text names it.
    let notify = agent.run("do Tell the attendees it is cancelled");
    assert!(!notify.ok, "{}", notify.text);
    assert!(notify.text.contains("is a choice"), "{}", notify.text);
    assert!(!posted(&link));
    // Words held by two labels name neither.
    let note = agent.run("focus note");
    assert!(!note.ok, "{}", note.text);
    assert!(note.text.contains("names more than one element"), "{}", note.text);
    assert!(agent.run("focus Reason").ok);
    // The submit button goes by its text, not its title.
    let listed = agent.run("elements");
    assert!(
        listed
            .text
            .lines()
            .any(|line| line.contains("EventCancel.submitButton") && line.contains("Cancel event")),
        "{}",
        listed.text
    );
    assert!(!posted(&link));
    assert!(agent.run("do Cancel event").ok);
    assert!(posted(&link));
}

#[test]
fn find_searches_the_screen_even_from_a_focused_text_field() {
    let link = FakeLink::from_json(&[CANCEL_EVENT_JSON]).unwrap();
    let mut agent = Agent::open(link, "/event", 100, 30);
    let focused = agent.run("focus Note to the attendees");
    // The cursor cell is part of the reversed field, not a gap that splits it in two.
    assert!(focused.text.contains(": [[[ _____"), "{}", focused.text);
    assert!(!focused.text.contains("]] [["), "{}", focused.text);
    let found = agent.run("find Reason");
    assert!(found.ok, "{}", found.text);
    assert_eq!(agent.session().buffer("EventCancel.note"), "");
}

/// A find form posted to the screen itself (`transition="."`: a url, not a writing transition) and a form that saves.
const FIND_AND_SAVE_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/things", "title": "Things" },
  "c": [
    { "t": "form", "id": "FindThings", "name": "FindThings", "transitionUrl": "/things", "writes": false, "c": [
      { "t": "field", "id": "FindThings.text", "name": "text", "title": "Search", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "FindThings.go", "name": "go", "title": "Go", "w": { "kind": "submit", "text": "Find things" } }
    ] },
    { "t": "form", "id": "NewThing", "name": "NewThing", "transitionUrl": "/things/create", "writes": true, "c": [
      { "t": "field", "id": "NewThing.name", "name": "name", "title": "Name", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "NewThing.go", "name": "go", "title": "Go", "w": { "kind": "submit", "text": "Create thing" } }
    ] }
  ]
}"#;

#[test]
fn a_find_form_that_writes_nothing_does_not_say_saved() {
    let link = FakeLink::from_json(&[FIND_AND_SAVE_JSON]).unwrap();
    let empty = || moqui_tui::TransitionOutcome {
        screen_url: String::new(),
        messages: Default::default(),
        parameters: BTreeMap::new(),
    };
    link.answer_transition("/things", empty());
    link.answer_transition("/things/create", empty());
    let mut agent = Agent::open(link, "/things", 100, 30);
    assert!(agent.run("set Search acme").ok);
    let found = agent.run("do Find things");
    assert!(found.ok, "{}", found.text);
    assert_ne!(agent.session().message(), "Saved");
    assert!(agent.run("set Name Widget").ok);
    assert!(agent.run("do Create thing").ok);
    assert_eq!(agent.session().message(), "Saved");
}

#[test]
fn the_key_line_offers_find_only_on_a_list_with_find_fields() {
    let plain = r#"{"v":1,"screen":{"path":"/plain"},"c":[{"t":"formList","id":"Rows","name":"Rows",
        "columns":[{"title":"Name"}],"rows":[{"id":"R1","cells":["One"]}]}]}"#;
    let mut agent = Agent::open(FakeLink::from_json(&[plain]).unwrap(), "/plain", 100, 30);
    let look = agent.run("focus Rows");
    assert!(look.text.contains("focus list Rows"), "{}", look.text);
    assert!(!look.text.contains("f=Find"), "{}", look.text);
    let mut agent = Agent::open(FakeLink::from_json(&[DIALOG_FIND_JSON]).unwrap(), "/groups", 100, 30);
    let look = agent.run("focus Groups");
    assert!(look.text.contains("f=Find"), "{}", look.text);
}

#[test]
fn a_form_whose_transition_sends_a_file_is_a_download_and_the_screen_stays() {
    let model = r#"{"v":1,"screen":{"path":"/report","title":"Report"},"c":[
        {"t":"form","id":"Export","name":"Export","transitionUrl":"/report/DocumentExport.json","writes":false,"c":[
          {"t":"field","id":"Export.go","name":"go","title":"Submit Button","w":{"kind":"submit","text":"Download"}}]}]}"#;
    let link = FakeLink::from_json(&[model]).unwrap();
    link.answer_raw(
        "/report/DocumentExport.json",
        moqui_tui::RawBody {
            content_type: "application/json".into(),
            file_name: "Report.json".into(),
            bytes: b"[\n]\n".to_vec(),
        },
    );
    let mut agent = Agent::open(link, "/report", 100, 30);
    let done = agent.run("do Download");
    assert!(done.ok, "{}", done.text);
    assert_eq!(agent.session().path(), "/report");
    let mut names = Vec::new();
    assert!(agent.finish_downloads(|body| {
        names.push(body.file_name.clone());
        Ok(format!("/downloads/{}", body.file_name))
    }));
    assert_eq!(names, ["Report.json"]);
}

/// A code editor's check after typing is a wait for typing to stop, which the agent fires before it answers, so the
/// answer already shows the problems the check found.
#[test]
fn a_code_editors_check_runs_before_the_agent_answers() {
    let model = r#"{"v":1,"screen":{"path":"/edit"},"c":[{"t":"component","id":"Ed","name":"code","base":"/edit",
        "props":{"text":"<a/>","language":"xml","check":"check"}}]}"#;
    let link = FakeLink::from_json(&[model]).unwrap();
    let mut agent = Agent::open(link.clone(), "/edit", 100, 30);
    assert!(agent.run("focus Ed").ok);
    assert!(agent.run("type x").ok);
    let checked = link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Json { url, .. } if url.ends_with("check")));
    assert!(checked, "{:?}", link.calls());
}

/// A check whose title is a blank (`title=" "`) and whose text is its one option (mr-boss Stages, TypesAndReasons) is
/// listed by that text, and found by it.
#[test]
fn a_check_with_a_blank_title_is_named_by_its_one_option() {
    let model = r#"{"v":1,"screen":{"path":"/stages"},"c":[{"t":"form","id":"Stages","name":"Stages","transitionUrl":"/stages/save","c":[
        {"t":"field","id":"Stages.closed","name":"closed","title":" ",
         "w":{"kind":"check","value":"","options":[{"value":"Y","label":"Closes the opportunity"}]}}]}]}"#;
    let mut agent = Agent::open(FakeLink::from_json(&[model]).unwrap(), "/stages", 100, 30);
    let listed = agent.run("elements");
    let line = listed
        .text
        .lines()
        .find(|line| line.contains("Stages.closed"))
        .unwrap_or_else(|| panic!("{}", listed.text));
    assert!(line.contains("Closes the opportunity"), "{line}");
    assert!(agent.run("focus closes the opportunity").ok, "{}", listed.text);
}

/// A subscreen tab is no element, but its title names it: `do` opens it (a tab past the ninth has no key), and `find`
/// says how it opens.
#[test]
fn do_and_find_name_a_tab_by_its_title() {
    let titles = [
        "Overview",
        "Cases",
        "Orders",
        "Returns",
        "Quotes",
        "Invoices",
        "Payments",
        "Shipments",
        "Contacts",
        "Files",
        "History",
    ];
    let items: Vec<String> = titles
        .iter()
        .enumerate()
        .map(|(at, title)| {
            format!(
                r#"{{"title":"{title}","url":"/c/{title}"{}}}"#,
                if at == 0 { r#","active":true"# } else { "" }
            )
        })
        .collect();
    let screen = format!(
        r#"{{"v":1,"screen":{{"path":"/c/Overview","title":"Overview"}},"c":[
            {{"t":"subscreens","id":"Tabs","kind":"tab","items":[{}],"c":[{{"t":"text","id":"t","text":"Body"}}]}}]}}"#,
        items.join(",")
    );
    let history = r#"{"v":1,"screen":{"path":"/c/History","title":"History"},"c":[]}"#;
    let link = FakeLink::from_json(&[screen.as_str(), history]).unwrap();
    let mut agent = Agent::open(link.clone(), "/c/Overview", 120, 40);
    let found = agent.run("find History");
    assert!(found.ok, "{}", found.text);
    assert!(
        found.text.contains("Found the tab \"History\": Ctrl+PgDn reaches it"),
        "{}",
        found.text
    );
    let answer = agent.run("do History");
    assert!(answer.ok, "{}", answer.text);
    assert!(
        link.calls()
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/c/History")),
        "{:?}",
        link.calls()
    );
}

#[test]
fn a_name_both_a_closed_dialog_and_a_list_find_have_names_both() {
    // the user list's Username find and its Create dialog's Username: filtering is what was asked
    let json = DIALOG_FIND_JSON.replace(
        r#"{ "t": "field", "id": "NewGroup.description", "name": "description", "title": "Description","#,
        r#"{ "t": "field", "id": "NewGroup.groupName", "name": "groupName", "title": "Group Name",
          "w": { "kind": "textLine", "value": "" } },
        { "t": "field", "id": "NewGroup.description", "name": "description", "title": "Description","#,
    );
    assert_ne!(json, DIALOG_FIND_JSON, "the fixture took the dialog's second field");
    let link = FakeLink::from_json(&[json.as_str()]).unwrap();
    let mut agent = Agent::open(link.clone(), "/groups", 100, 40);
    let set = agent.set_field("Group Name", "AGENT");
    assert!(
        set.text
            .contains("Group Name is a find field of the list Groups (to filter: do Find")
            && set.text.contains("and a field of the dialog \"New Group\""),
        "both places are named: {}",
        set.text
    );
}

const ORDERS_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/Orders", "title": "Orders" },
  "c": [ { "t": "formList", "id": "Orders", "name": "Orders", "columns": [{ "title": "Order" }],
    "paging": { "index": 0, "size": 2, "count": 2 },
    "rows": [ { "id": "O1", "cells": [ { "t": "link", "id": "o1", "text": "O1", "url": "/apps/app/Order?orderId=O1" } ] },
              { "id": "O2", "cells": [ { "t": "link", "id": "o2", "text": "O2", "url": "/apps/app/Order?orderId=O2" } ] } ] } ]
}"#;

const ORDER_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/Order", "title": "Order" },
  "c": [ { "t": "link", "id": "hold", "text": "Hold", "url": "/apps/app/Order/Hold", "shortcut": "h" } ]
}"#;

/// Round 2 (plans/archive/MR-Upgrade-Framework.md): `help` lists the screen's own keys and, on a record opened from a list, `[ ]`
/// with where it is; `elements` gives an element's key; `key ]` opens the next record of the list.
#[test]
fn help_and_elements_give_the_screens_keys_and_brackets_walk_the_list() {
    let link = FakeLink::from_json(&[ORDERS_JSON, ORDER_JSON]).unwrap();
    let mut agent = Agent::open(link, "/apps/app/Orders", 100, 30);
    assert!(agent.run("do O1").ok);
    let help = agent.run("help").text;
    assert!(help.contains("This screen's own keys:"), "{help}");
    assert!(
        help.lines()
            .any(|line| line.contains("Hold") && line.trim_end().ends_with('h')),
        "{help}"
    );
    assert!(help.contains("[ ]  (1 of 2)"), "{help}");
    let elements = agent.run("elements").text;
    assert!(
        elements
            .lines()
            .any(|line| line.contains("hold") && line.contains("[key h]")),
        "{elements}"
    );
    let json = agent.run("elements --json").text;
    assert!(json.contains(r#""key":"h""#), "{json}");
    assert!(agent.run("key ]").ok);
    let help = agent.run("help").text;
    assert!(help.contains("[ ]  (2 of 2)"), "{help}");
}

const CASED_KEYS_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/Cased", "title": "Cased" },
  "c": [ { "t": "link", "id": "lower", "text": "Lines", "url": "/apps/app/Lines", "shortcut": "l" },
         { "t": "link", "id": "upper", "text": "Labels", "url": "/apps/app/Labels", "shortcut": "L" } ]
}"#;

/// Round 2 terminal fixes: `key L` and `key Shift+L` press a capital screen key as `type L` does, and `key l` the
/// small one; a chord with Ctrl ignores the letter's case.
#[test]
fn key_presses_a_capital_screen_key() {
    let went = |chord: &str| {
        let link = FakeLink::from_json(&[CASED_KEYS_JSON]).unwrap();
        let mut agent = Agent::open(link.clone(), "/apps/app/Cased", 100, 30);
        let answer = agent.run(&format!("key {chord}"));
        assert!(answer.ok, "{}", answer.text);
        link.calls().into_iter().find_map(|call| match call {
            LinkCall::Level { path, .. } if path != "/apps/app/Cased" => Some(path),
            _ => None,
        })
    };
    assert_eq!(went("L").as_deref(), Some("/apps/app/Labels"));
    assert_eq!(went("Shift+L").as_deref(), Some("/apps/app/Labels"));
    assert_eq!(went("shift+l").as_deref(), Some("/apps/app/Labels"));
    assert_eq!(went("l").as_deref(), Some("/apps/app/Lines"));
    let ctrl = moqui_tui::KeyPress::parse("Ctrl+K").unwrap();
    assert_eq!(ctrl, moqui_tui::KeyPress::with_ctrl(moqui_tui::Key::Char('k')));
}

/// Round 2 terminal fixes: `set` on a radio chooses its option by value or label, as the arrow keys do; an option it
/// does not have is refused with the ones it has.
#[test]
fn set_chooses_a_radios_option_by_value_or_label() {
    let link = FakeLink::from_json(&[CANCEL_EVENT_JSON]).unwrap();
    let mut agent = Agent::open(link, "/event", 100, 30);
    let by_label = agent.run("set EventCancel.scope this and following");
    assert!(by_label.ok, "{}", by_label.text);
    assert_eq!(agent.session().buffer("EventCancel.scope"), "following");
    let by_value = agent.run("set EventCancel.scope this");
    assert!(by_value.ok, "{}", by_value.text);
    assert_eq!(agent.session().buffer("EventCancel.scope"), "this");
    let none = agent.run("set EventCancel.scope never");
    assert!(!none.ok, "{}", none.text);
    assert!(none.text.contains("This event, This and following"), "{}", none.text);
    assert_eq!(agent.session().buffer("EventCancel.scope"), "this");
}

const ROW_DROP_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/items", "title": "Items" },
  "c": [ { "t": "formList", "id": "Items", "name": "Items", "transitionUrl": "/items/update",
    "columns": [{ "title": "Item" }, { "title": "Type" }, { "title": "" }],
    "rows": [ { "id": "R1", "cells": [ "Item one",
        { "t": "field", "id": "Items.type.R1", "name": "itemTypeEnumId", "title": "Type",
          "w": { "kind": "dropDown", "value": "ItemFee", "options": [ { "value": "ItemFee", "label": "Fee" }, { "value": "ItemTax", "label": "Tax" } ] } },
        { "t": "field", "id": "Items.tags.R1", "name": "tags", "title": "Tags",
          "w": { "kind": "dropDown", "value": "", "multiple": true,
                 "options": [ { "value": "FY", "label": "Fiscal Year" }, { "value": "FBW", "label": "Fiscal Bi-Week" }, { "value": "Q", "label": "Quarter" } ] } },
        { "t": "field", "id": "Items.update.R1", "name": "update", "title": "Update", "w": { "kind": "submit", "text": "Update" } } ],
      "hidden": [{ "name": "itemId", "value": "R1" }] } ] } ]
}"#;

/// Round 2 terminal fixes: `set` on a drop-down in the row editor chooses and closes its list, leaving the row editor; a
/// multiple one takes its choices by label or value, separated by commas (it chose the wrong one and left its list open).
#[test]
fn set_on_the_row_editors_drop_down_closes_its_list() {
    let link = FakeLink::from_json(&[ROW_DROP_JSON]).unwrap();
    let mut agent = Agent::open(link, "/items", 100, 30);
    assert!(agent.run("focus Items").ok);
    let edit = agent.run("key e");
    assert!(edit.text.contains("overlay row editor"), "{}", edit.text);
    let set = agent.run("set Type Tax");
    assert!(set.ok, "{}", set.text);
    assert_eq!(agent.session().buffer("Items.type.R1"), "ItemTax");
    assert!(set.text.contains("overlay row editor"), "{}", set.text);
    let many = agent.run("set Tags Fiscal Year, Q");
    assert!(many.ok, "{}", many.text);
    assert_eq!(agent.session().buffer("Items.tags.R1"), "FY,Q");
    assert!(many.text.contains("overlay row editor"), "{}", many.text);
    let none = agent.run("set Tags Monthly");
    assert!(!none.ok && none.text.contains("overlay row editor"), "{}", none.text);
    assert_eq!(agent.session().buffer("Items.tags.R1"), "FY,Q");
}

const PLACED_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/Product", "title": "Product" },
  "focus": "P.price",
  "c": [
    { "t": "link", "id": "hold", "text": "Hold", "url": "/apps/app/Hold", "shortcut": "h" },
    { "t": "form", "id": "P", "name": "NewSalesPrice", "transitionUrl": "/apps/app/Product/storePrice", "c": [
      { "t": "field", "id": "P.price", "name": "price", "title": "New price", "w": { "kind": "textLine", "value": "" } }
    ] }
  ]
}"#;

/// Round 2 terminal fixes, after review: `type` is characters as typed, so in the field a focus-field placed it types
/// a screen key's letter; `key` there presses the screen key.
#[test]
fn type_in_a_placed_field_types_and_key_presses_the_screen_key() {
    let held = |link: &FakeLink| {
        link.calls()
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/apps/app/Hold"))
    };
    let link = FakeLink::from_json(&[PLACED_JSON]).unwrap();
    let mut agent = Agent::open(link.clone(), "/apps/app/Product", 100, 30);
    assert!(agent.run("type h").ok);
    assert_eq!(agent.session().buffer("P.price"), "h");
    assert!(!held(&link));
    let link = FakeLink::from_json(&[PLACED_JSON]).unwrap();
    let mut agent = Agent::open(link.clone(), "/apps/app/Product", 100, 30);
    assert!(agent.run("key h").ok);
    assert!(held(&link));
}

/// A number card's link is named by the card's title, so cards that show the same count (Gallery's Landing has two at
/// 35) are told apart and found by what they count; a card with no title is named by its value.
#[test]
fn a_number_card_is_named_by_its_title() {
    let cards = r#"{"v":1,"screen":{"path":"/cards","title":"Cards"},"c":[{"t":"dashboard","id":"D","c":[
        {"t":"numberCard","id":"Open","title":"Open orders","value":"35","url":"/orders?status=open"},
        {"t":"numberCard","id":"Late","title":"Late orders","value":"35","url":"/orders?status=late"},
        {"t":"numberCard","id":"Bare","value":"7","url":"/bare"}]}]}"#;
    let mut agent = Agent::open(FakeLink::from_json(&[cards]).unwrap(), "/cards", 120, 40);
    let listed = agent.run("elements");
    assert!(listed.ok, "{}", listed.text);
    for (id, label) in [("Open", "Open orders"), ("Late", "Late orders"), ("Bare", "7")] {
        let line = listed
            .text
            .lines()
            .find(|line| line.contains(&format!(" {id} ")) || line.ends_with(&format!(" {id}")))
            .unwrap_or_else(|| panic!("{id}: {}", listed.text));
        assert!(line.contains(label), "{line}");
    }
    let focused = agent.run("focus late orders");
    assert!(focused.ok, "{}", focused.text);
    assert!(focused.text.contains("focus link Late"), "{}", focused.text);
}

/// A writable editor of 200 lines beside a file tree, as the Dev AIDE's Workspace has them.
fn workspace() -> (Agent<FakeLink>, FakeLink) {
    let text: Vec<String> = (1..=200)
        .map(|n| {
            if n == 150 {
                "## Remaining".to_string()
            } else {
                format!("line {n}")
            }
        })
        .collect();
    let model = serde_json::json!({"v": 1, "screen": {"path": "/work", "title": "Work"}, "c": [
        {"t": "tree", "id": "Files", "url": "/work/files", "openPath": "", "parameters": {}},
        {"t": "component", "id": "Ed", "name": "code", "base": "/work", "props": {"text": text.join("\n"), "language": "md"}}
    ]});
    let file = serde_json::json!({"v": 1, "screen": {"path": "/work/open", "title": "Open"}, "c": []});
    let link = FakeLink::from_json(&[&model.to_string(), &file.to_string()]).unwrap();
    let nodes = |node: &str, answer: serde_json::Value| {
        let parameters = BTreeMap::from([
            ("treeNodeId".to_string(), node.to_string()),
            ("treeOpenPath".to_string(), String::new()),
        ]);
        link.answer_json("/work/files", parameters, answer);
    };
    let leaf = |path: &str, text: &str| serde_json::json!({"id": path, "text": text, "children": false, "a_attr": {"urlText": format!("/work/open?path={path}")}});
    nodes(
        "#",
        serde_json::json!([
            {"id": "docs", "text": "docs/", "children": true},
            {"id": "plans", "text": "M plans/", "children": true},
            leaf("README.md", "README.md")
        ]),
    );
    nodes("docs", serde_json::json!([leaf("docs/Notes.md", "Notes.md")]));
    nodes(
        "plans",
        serde_json::json!([
            leaf("plans/Notes.md", "Notes.md"),
            {"id": "plans/old", "text": "old/", "children": true}
        ]),
    );
    nodes("plans/old", serde_json::json!([leaf("plans/old/Done.md", "Done.md")]));
    let agent = Agent::open(link.clone(), "/work", 100, 30);
    (agent, link)
}

#[test]
fn find_reaches_an_editors_text_below_the_fold_and_do_never_writes_in_it() {
    let (mut agent, _) = workspace();
    let opened = agent.look();
    assert!(!opened.text.contains("Remaining"), "{}", opened.text);
    let before = agent.session().component_state("Ed").map(|state| state.local.clone());

    let pressed = agent.run("do Ed");
    assert!(pressed.ok, "{}", pressed.text);
    assert_eq!(agent.session().focus_id(), "Ed");
    assert_eq!(
        agent.session().component_state("Ed").map(|state| state.local.clone()),
        before,
        "the text as it was"
    );

    agent.run("focus Files");
    let found = agent.run("find ## remaining");
    assert!(found.ok, "{}", found.text);
    assert_eq!(agent.session().focus_id(), "Ed");
    assert!(
        found.text.contains("150") && found.text.contains("Remaining"),
        "{}",
        found.text
    );
    assert!(found.text.contains("line 151"), "with what follows it: {}", found.text);
    let paged = agent.run("key PageDown");
    assert!(paged.text.contains("line 175"), "{}", paged.text);

    // the next match, then around to the first; and what is nowhere says so
    assert!(agent.run("find line 19").ok);
    assert!(agent.look().text.contains("line 190"), "{}", agent.look().text);
    assert!(!agent.run("find no such text").ok);
}

#[test]
fn a_trees_rows_are_named_by_path_or_text() {
    let (mut agent, _) = workspace();
    let listed = agent.run("elements");
    assert!(listed.text.contains("▸ M plans/ (plans)"), "{}", listed.text);

    let opened = agent.run("do plans/");
    assert!(
        opened.ok && opened.text.contains("Notes.md") && opened.text.contains("old/"),
        "{}",
        opened.text
    );
    assert!(agent.run("do ▸ docs/").ok);
    // the name of a file in two folders is not guessed
    let both = agent.run("do Notes.md");
    assert!(
        both.text
            .ends_with("names more than one row of a tree: docs/Notes.md, plans/Notes.md; write the row's path"),
        "{}",
        both.text
    );
    assert_eq!(agent.session().path(), "/work");

    // a path opens the folders on its way
    let file = agent.run("do plans/old/Done.md");
    assert!(file.ok, "{}", file.text);
    assert_eq!(agent.session().path(), "/work/open");
    assert_eq!(agent.session().parameters()["path"], "plans/old/Done.md");

    let (mut agent, _) = workspace();
    let missing = agent.run("do nowhere/File.md");
    assert!(missing.text.contains("no element named"), "{}", missing.text);
}
