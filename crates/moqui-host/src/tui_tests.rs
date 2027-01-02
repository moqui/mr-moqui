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

use super::*;

#[test]
fn a_navigation_attachment_keeps_the_screen_and_saves_the_original_bytes() {
    struct DownloadTransport;
    impl Transport for DownloadTransport {
        fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
            let refused = ask.parameters.get("refused").is_some_and(|value| value == "Y");
            Ok(RenderOutput {
                status: if refused { 403 } else { 200 },
                headers: vec![
                    ("Content-Type".into(), "application/octet-stream".into()),
                    (
                        "Content-Disposition".into(),
                        "attachment; filename=\"revision.bin\"".into(),
                    ),
                ],
                body: if refused {
                    b"Forbidden".to_vec()
                } else if ask.parameters.contains_key("json") {
                    br#"{"screenUrl":"/not-a-screen-redirect"}"#.to_vec()
                } else {
                    vec![0, 255, 1, 128]
                },
            })
        }

        fn login(&self, _username: &str, _password: &str, _code: &str) -> Result<(), LinkError> {
            Ok(())
        }

        fn user(&self) -> Option<String> {
            Some("fixture".into())
        }
    }

    let link = Arc::new(Link::over(DownloadTransport));
    let model = ScreenModel::from_json(
        r#"{"v":1,"screen":{"path":"/apps/app/Files","pathList":["apps","app","Files"]},
            "c":[{"t":"link","id":"download","text":"Download","url":"/apps/app/Files/raw"}]}"#,
    )
    .unwrap();
    let mut session = moqui_tui::Session::new(model.clone());
    session.navigate("/apps/app/Files/raw?ref=abc123", true);
    session.run_now(&link);
    assert_eq!(session.model(), &model);
    assert!(!session.nav().has_history());
    assert_eq!(session.focus_id(), "download");
    assert!(!session.message_is_error());
    assert_eq!(
        session.take_downloads(),
        [RawBody {
            content_type: "application/octet-stream".into(),
            file_name: "revision.bin".into(),
            bytes: vec![0, 255, 1, 128],
        }]
    );
    session.navigate("/apps/app/Files/raw?json=Y", true);
    session.run_now(&link);
    assert_eq!(
        session.take_downloads()[0].bytes,
        br#"{"screenUrl":"/not-a-screen-redirect"}"#
    );
    assert_eq!(
        session.model(),
        &model,
        "an attached JSON file is not parsed as navigation metadata"
    );
    session.navigate("/apps/app/Files/raw?refused=Y", true);
    session.run_now(&link);
    assert!(session.take_downloads().is_empty());
    assert!(session.message_is_error());
    assert!(session.message().contains("403"));
    assert_eq!(session.model(), &model);
}

/// A quick create kind that needs a record is kept, marked, for the session to offer only on a screen with a record
/// (round 2: the terminal sends the screen's context record, as the browser's + does).
#[test]
fn quick_create_keeps_record_required_kinds_marked() {
    let data = serde_json::json!({"apps": [{"title": "Commons", "path": "/qapps/Commons", "providers": {
        "quickCreate": [
            {"label": "Task", "url": "/qapps/Commons/QuickCreate?kind=task", "requiresRecord": false},
            {"label": "Activity", "url": "/qapps/Commons/QuickCreate?kind=activity", "requiresRecord": true},
            {"label": "Note", "url": "/qapps/Commons/QuickCreate?kind=note"}
        ],
        "paletteActions": [{"label": "Find", "url": "/qapps/Commons/Find", "requiresRecord": true}]
    }}]});
    let mut shell = ShellInfo::default();
    shell_values(&data, "", &mut shell);
    let choices: Vec<(&str, bool)> = shell
        .quick_create
        .iter()
        .map(|action| (action.label.as_str(), action.requires_record))
        .collect();
    assert_eq!(choices, [("Task", false), ("Activity", true), ("Note", false)]);
    assert!(
        !shell.actions[0].requires_record,
        "only a quick create kind needs a record"
    );
}

/// The shell of a screen is its suite's (docs/ui/Qvt-Client.md, "Suites"): its apps and those of none, and its own tray and
/// counts. An app of none is in the suite the user came from; without one, in their only one.
#[test]
fn the_shell_is_that_of_the_suite_of_the_screen_shown() {
    let app = |name: &str, suite: Option<&str>| {
        serde_json::json!({"name": name, "title": name, "path": format!("/qapps/{name}"), "suite": suite, "providers": {
            "quickCreate": [{"label": name, "url": format!("/qapps/{name}/New")}],
            "keymaps": [{"scope": "", "keys": [{"keys": "g x", "label": name, "url": format!("/qapps/{name}")}]}]}})
    };
    let data = serde_json::json!({
        "apps": [app("Work", Some("business")), app("House", Some("home")), app("Maps", None)],
        "shell": {"trayToday": "/qapps/Work/Today", "trayChat": "/qapps/Work/Chat"}, "counts": {"today": 3},
        "suites": {"home": {"shell": {"trayToday": "/qapps/House/Today", "trayChat": null}, "counts": {"today": 1}}}
    });
    assert_eq!(suite_at(&data, "/apps/House/List?a=1", "business"), "home");
    assert_eq!(suite_at(&data, "/apps/Maps", "home"), "home");
    assert_eq!(suite_at(&data, "/apps/Maps", ""), "");
    let one = serde_json::json!({"apps": [app("House", Some("home")), app("Maps", None)]});
    assert_eq!(suite_at(&one, "/", "business"), "home");
    let shown = |suite: &str| {
        let mut shell = ShellInfo::default();
        shell_values(&data, suite, &mut shell);
        let creates: Vec<String> = shell.quick_create.iter().map(|action| action.label.clone()).collect();
        assert_eq!(shell.keymap.len(), creates.len());
        (
            creates.join(","),
            shell.other_apps.join(","),
            shell.tray.len(),
            shell.counts["today"],
            shell.suite,
        )
    };
    let text = |text: &str| text.to_string();
    assert_eq!(shown("home"), (text("House,Maps"), text("Work"), 1, 1, text("home")));
    assert_eq!(shown("business"), (text("Work,Maps"), text("House"), 2, 3, text("")));
    assert_eq!(shown(""), (text("Work,House,Maps"), text(""), 2, 3, text("")));
}

/// F4: the go-to chords of the apps' keymaps (`g o`) with their app and scope; a key of another form, or with no screen
/// and no action, is the browser's alone.
#[test]
fn the_shell_data_brings_the_apps_go_to_chords() {
    let data = serde_json::json!({"apps": [{"name": "marble", "title": "Marble", "path": "/qapps/marble", "providers": {
        "keymaps": [
            {"scope": "", "keys": [
                {"keys": "g o", "label": "Orders", "url": "/qapps/marble/Order/FindOrder"},
                {"keys": "ctrl+k", "label": "Search", "action": "palette"},
                {"keys": "c", "label": "Create", "action": "quickCreate"},
                {"keys": "g x", "label": "Nothing"}
            ]},
            {"scope": "marble", "keys": [{"keys": "G P", "label": "Search", "action": "palette"}]}
        ]
    }}]});
    let mut shell = ShellInfo::default();
    shell_values(&data, "", &mut shell);
    let keys: Vec<(char, &str, &str, &str, &str)> = shell
        .keymap
        .iter()
        .map(|key| {
            (
                key.key,
                key.label.as_str(),
                key.url.as_str(),
                key.app.as_str(),
                key.scope.as_str(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        [
            ('o', "Orders", "/qapps/marble/Order/FindOrder", "marble", ""),
            ('p', "Search", "", "marble", "marble")
        ]
    );
}

#[test]
fn a_redirect_location_keeps_what_follows_its_host() {
    assert_eq!(
        local_path("https://erp.example.com/qapps/Order?id=1"),
        "/qapps/Order?id=1"
    );
    assert_eq!(local_path("https://erp.example.com"), "/");
    assert_eq!(local_path("/qapps/Order"), "/qapps/Order");
    // followed, the browser shell's address is the screen under /apps (a record link's resolver answers one)
    assert_eq!(
        redirect_path("/qapps/marble/HumanRes?id=1"),
        "/apps/marble/HumanRes?id=1"
    );
    assert_eq!(redirect_path("/apps/marble/Order"), "/apps/marble/Order");
}

#[test]
fn a_relative_url_drops_the_last_segment_before_dot_dot() {
    assert_eq!(resolve_url("/apps/gallery/List", "../Detail"), "/apps/Detail");
    assert_eq!(
        resolve_url("/apps/gallery/Wizard/Options", "../Contact?contactId=1"),
        "/apps/gallery/Contact?contactId=1"
    );
    assert_eq!(
        resolve_url("/apps/gallery/List", "/apps/gallery/Detail?enumId=A"),
        "/apps/gallery/Detail?enumId=A"
    );
    assert_eq!(
        resolve_url("/apps/gallery/List?pageIndex=1", "detail"),
        "/apps/gallery/detail"
    );
    assert_eq!(resolve_url("/apps/gallery/List", "./Detail"), "/apps/gallery/Detail");
}

#[test]
fn a_failed_request_shows_its_message_without_the_script_location() {
    let thrown =
        "Error: Picklist not found\n    at requirePicklists (component://app/Picklists.js:56:73)\n    at <eval>";
    assert_eq!(
        link_error(Error::new(thrown)),
        LinkError::Remote("Error: Picklist not found".into())
    );
    assert_eq!(
        link_error(Error::of_kind(ErrorKind::AuthenticationRequired, thrown)),
        LinkError::Auth("Authentication required".into())
    );
}

#[test]
fn a_page_the_user_does_not_have_is_refused_in_plain_words() {
    let output = RenderOutput {
        status: 403,
        headers: Vec::new(),
        body: br#"{"errorCode": 403, "errors": "User GUS is not authorized for AT_XML_SCREEN"}"#.to_vec(),
    };
    assert_eq!(model_from(&output).err(), Some(LinkError::Remote(NOT_YOUR_PAGE.into())));
}

/// A page that fails says why, as the browser does, and not the JSON of its answer. One that says nothing in words is as it came,
/// and so is every other request: Assist reads the code in the text of those.
#[test]
fn a_page_that_is_refused_says_why_in_words() {
    let output = |status: u16, body: &str| RenderOutput {
        status,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    };
    let said = |status: u16, body: &str| model_from(&output(status, body)).err();
    let remote = |text: &str| Some(LinkError::Remote(text.into()));
    let busy = r#"{"errorCode": 429, "errors": "Too many requests, try again in a minute"}"#;
    assert_eq!(said(429, busy), remote("Too many requests, try again in a minute"));
    assert_eq!(
        said(
            400,
            r#"{"errorCode": 400, "errors": ["Choose an order", "Choose a day"]}"#
        ),
        remote("Choose an order; Choose a day")
    );
    assert_eq!(said(502, "Bad gateway"), remote("HTTP 502: Bad gateway"));
    assert_eq!(
        said(500, r#"{"errorCode": 500}"#),
        remote(r#"HTTP 500: {"errorCode": 500}"#)
    );
    assert!(matches!(said(401, busy), Some(LinkError::Auth(_))));
    assert_eq!(
        check_status(&output(429, busy)).err(),
        remote(&format!("HTTP 429: {busy}"))
    );
}

/// A link's transition that answers nothing (`type="none"`) did its work: the screen shown loads again. The transition is not
/// asked for as a screen, which a transition of method post refuses.
#[test]
fn a_transition_that_answers_nothing_stays_on_the_screen() {
    let output = |status: u16, kind: &str, body: &str| RenderOutput {
        status,
        headers: vec![("Content-Type".into(), kind.into())],
        body: body.as_bytes().to_vec(),
    };
    let fields = BTreeMap::from([("id".to_string(), "1".to_string())]);
    let outcome = |output: &RenderOutput| transition_outcome("/apps/x/markRead", &fields, output).unwrap();
    for (status, kind) in [(200, "text/html"), (204, "")] {
        let none = outcome(&output(status, kind, ""));
        assert_eq!(none.screen_url, "", "{status}");
        assert_eq!(none.messages, Messages::default());
    }
    // what its actions said is shown
    let said = outcome(&output(
        200,
        "application/json",
        r#"{"messageInfos":[{"message":"Marked as read","type":"success"}],"messages":"Marked as read"}"#,
    ));
    assert_eq!(
        (said.screen_url.as_str(), &said.messages.info[..]),
        ("", &["Marked as read".to_string()][..])
    );
    // a screen in its answer is that screen, with what was posted
    assert_eq!(
        outcome(&output(200, "text/html", "<p>x</p>")).screen_url,
        "/apps/x/markRead?id=1"
    );
}

#[test]
fn a_refusal_of_a_field_keeps_its_line_and_names_its_field() {
    let refused = outcome_from(&RenderOutput {
        status: 400,
        headers: Vec::new(),
        body:
            br#"{"errors":"Write a title\nIt is closed","fieldRefusals":[{"field":"title","message":"Write a title"}]}"#
                .to_vec(),
    })
    .unwrap();
    assert_eq!(refused.messages.errors, ["Write a title\nIt is closed"]);
    let named: Vec<(&str, &str)> = refused
        .messages
        .field_refusals
        .iter()
        .map(|one| (one.field.as_str(), one.message.as_str()))
        .collect();
    assert_eq!(named, [("title", "Write a title")]);
}

#[test]
fn a_failed_transition_is_never_a_navigation_and_keeps_its_errors() {
    let output = |status: u16, body: &str| RenderOutput {
        status,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    };
    let failed = outcome_from(&output(
        500,
        r#"{"errorCode":500,"errors":"Party is locked","screenUrl":"/x"}"#,
    ))
    .unwrap();
    assert!(failed.screen_url.is_empty());
    assert_eq!(failed.messages.errors, ["Party is locked"]);
    assert!(matches!(outcome_from(&output(401, "{}")), Err(LinkError::Auth(_))));
    let saved = outcome_from(&output(200, r#"{"messages":"Saved","screenUrl":"/y"}"#)).unwrap();
    assert_eq!(saved.messages.info, ["Saved"]);
    assert_eq!(saved.screen_url, "/y");
    let repost = screen_repost("/apps/x?a=%C3%A9&b=100%", &BTreeMap::new());
    assert_eq!(repost.parameters.get("a").map(String::as_str), Some("é"));
    assert_eq!(repost.parameters.get("b").map(String::as_str), Some("100%"));
}

/// BOSS ACC-UI-028: a transition's answer carries its messages twice, each in `messageInfos` with its type and all of them
/// joined in `messages` (`send_json_response` adds it), so the history kept each message once from the first and
/// once more from the second. Each message is in the history once; a warning typed `danger` stays an error.
#[test]
fn a_transitions_messages_are_each_kept_once() {
    let output = |body: &str| RenderOutput {
        status: 200,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    };
    let batch = outcome_from(&output(
        r#"{"screenUrl":"/Accounting/1099","messageInfos":[
            {"message":"Created 3 1099 forms","type":"info"},
            {"message":"Vendor ACME has no tax id","type":"warning"},
            {"message":"Vendor Zeta is not a 1099 vendor","type":"danger"}],
            "messages":"Created 3 1099 forms\nVendor ACME has no tax id\nVendor Zeta is not a 1099 vendor"}"#,
    ))
    .unwrap();
    assert_eq!(
        batch.messages.info,
        ["Created 3 1099 forms", "Vendor ACME has no tax id"]
    );
    assert_eq!(batch.messages.errors, ["Vendor Zeta is not a 1099 vendor"]);
    // the errors are not in `messageInfos`: they are kept from `errors`
    let refused = outcome_from(&output(
        r#"{"messageInfos":[{"message":"Checked 2 vendors","type":"info"}],"messages":"Checked 2 vendors",
            "errors":"Vendor ACME is locked"}"#,
    ))
    .unwrap();
    assert_eq!(refused.messages.info, ["Checked 2 vendors"]);
    assert_eq!(refused.messages.errors, ["Vendor ACME is locked"]);
}

/// The menu data's `disableLink` reaches the drawer: the item is kept, marked disabled, so the terminal shows it dimmed
/// and not as a link (it used to be a live link there).
#[test]
fn a_disabled_menu_entry_is_kept_and_marked() {
    let menu = serde_json::json!([{ "name": "Tools", "title": "Tools", "path": "/Tools", "subscreens": [
        { "name": "Open", "title": "Open", "path": "/Tools/Open" },
        { "name": "Load", "title": "Load testing", "path": "/Tools/Load", "disableLink": true }
    ]}]);
    let item = menu_item(&menu[0]).unwrap();
    assert!(!item.disabled);
    let children: Vec<(&str, bool)> = item
        .children
        .iter()
        .map(|child| (child.title.as_str(), child.disabled))
        .collect();
    assert_eq!(children, [("Open", false), ("Load testing", true)]);
}

/// A parent level names the page it is loaded for in `X-Moqui-Page-Path` (percent-encoded, visible ASCII alone), and
/// does not become the base of relative urls; the leaf names none.
#[test]
fn a_parent_level_names_its_page_and_leaves_the_base_at_the_leaf() {
    struct Recording(Arc<Mutex<Vec<(String, String)>>>);
    impl Transport for Recording {
        fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
            let path = ask.path.trim_end_matches(".tui").to_string();
            lock(&self.0).push((ask.path, ask.page));
            let body = serde_json::json!({ "v": 1, "screen": { "path": path, "pathList": [] }, "c": [] });
            Ok(RenderOutput {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: body.to_string().into_bytes(),
            })
        }

        fn login(&self, _username: &str, _password: &str, _code: &str) -> Result<(), LinkError> {
            Ok(())
        }

        fn user(&self) -> Option<String> {
            Some("fixture".into())
        }
    }

    let asked = Arc::new(Mutex::new(Vec::new()));
    let link = Link::over(Recording(Arc::clone(&asked)));
    let none = BTreeMap::new();
    assert!(matches!(
        link.navigation("/apps/People/Employees/Grievances", &none),
        Reply::Level(Ok(_))
    ));
    let parent = link.parent("/apps/People/Employees.tui", "/apps/People/Employees/Grievances", &none);
    assert!(matches!(parent, Reply::Level(Ok(ref model)) if model.screen.path == "/apps/People/Employees"));
    assert_eq!(
        *lock(&asked),
        [
            ("/apps/People/Employees/Grievances".to_string(), String::new()),
            (
                "/apps/People/Employees.tui".to_string(),
                "/apps/People/Employees/Grievances".to_string()
            ),
        ]
    );
    assert_eq!(link.resolve("Detail"), "/apps/People/Employees/Detail");
    assert_eq!(
        page_path_header("/apps/x/Leave Requests+é"),
        "/apps/x/Leave%20Requests%2B%C3%A9"
    );
}

/// What a screen's answer says it was opened for goes with what is asked from there, but for what the request names
/// itself (docs/ui/Qvt-Client.md, "Page parameters"), and with nothing asked by the next user.
#[test]
fn a_screens_page_parameters_go_with_what_is_asked_from_it() {
    struct Opened(Arc<Mutex<Vec<(String, String)>>>);
    impl Transport for Opened {
        fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
            let body = serde_json::json!({ "v": 1, "screen": { "path": ask.path, "pathList": [] }, "c": [] });
            let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
            if ask.path.starts_with("/apps/house") {
                let told = "houseId=H%202&roomId=".to_string();
                headers.push((moqui_core::screen::PAGE_PARAMETERS_HEADER.to_string(), told));
            }
            lock(&self.0).push((ask.path, ask.page_parameters));
            Ok(RenderOutput {
                status: 200,
                headers,
                body: body.to_string().into_bytes(),
            })
        }

        fn login(&self, _username: &str, _password: &str, _code: &str) -> Result<(), LinkError> {
            Ok(())
        }

        fn user(&self) -> Option<String> {
            Some("fixture".into())
        }
    }

    let asked = Arc::new(Mutex::new(Vec::new()));
    let link = Link::over(Opened(Arc::clone(&asked)));
    let none = BTreeMap::new();
    let own = BTreeMap::from([("houseId".to_string(), "H1".to_string())]);
    link.navigation("/apps/house/Find", &none);
    link.transition("save", "", &none).unwrap();
    link.transition("save", "", &own).unwrap();
    link.navigation("/apps/other", &none);
    link.login("bob", "secret", "").unwrap();
    link.navigation("/apps/other", &none);
    let sent: Vec<String> = lock(&asked).iter().map(|(_, sent)| sent.clone()).collect();
    assert_eq!(sent, ["", "houseId=H+2", "", "houseId=H+2", ""]);
}

/// Where an app's offers follow what a screen is opened for, the shell data is asked for that, and a screen opened for something else
/// says that it is to be asked again.
#[test]
fn the_shell_data_is_asked_again_for_a_screen_opened_for_something_else() {
    struct Opened(Arc<Mutex<Vec<String>>>);
    impl Transport for Opened {
        fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
            let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
            let body = if ask.path == "/shellData" {
                lock(&self.0).push(ask.page_parameters);
                serde_json::json!({ "apps": [{ "name": "house", "followsPage": true }] })
            } else if ask.path.starts_with("/menuData") {
                serde_json::json!([])
            } else {
                headers.push((
                    moqui_core::screen::PAGE_PARAMETERS_HEADER.to_string(),
                    format!("houseId={}", ask.parameters["houseId"]),
                ));
                serde_json::json!({ "v": 1, "screen": { "path": ask.path, "pathList": [] }, "c": [] })
            };
            Ok(RenderOutput {
                status: 200,
                headers,
                body: body.to_string().into_bytes(),
            })
        }

        fn login(&self, _username: &str, _password: &str, _code: &str) -> Result<(), LinkError> {
            Ok(())
        }

        fn user(&self) -> Option<String> {
            Some("fixture".into())
        }
    }

    let asked = Arc::new(Mutex::new(Vec::new()));
    let link = Link::over(Opened(Arc::clone(&asked)));
    let open = |house: &str| {
        let parameters = BTreeMap::from([("houseId".to_string(), house.to_string())]);
        link.level("/apps/house", &parameters).unwrap().shell_again
    };
    assert!(!open("H1"), "not asked yet");
    link.shell("/apps/house").unwrap();
    assert!(!open("H1"));
    assert!(open("H2"));
    link.shell("/apps/house").unwrap();
    assert!(!open("H2"));
    assert_eq!(*lock(&asked), ["houseId=H1", "houseId=H2"]);
}

/// One request a [`Transport`] got: its path, method, parameters and whether it asked for JSON.
type Asked = (String, String, BTreeMap<String, String>, bool);

/// Over HTTP the setup asks `initialAdminNeeded` for its rules and token, and posts the account for JSON with that
/// token; a server with accounts hands out none, and nothing is posted. The service's refusal is the error.
#[test]
fn the_first_administrator_is_posted_with_the_token_initial_admin_needed_hands_out() {
    struct Setup {
        needed: bool,
        asked: Arc<Mutex<Vec<Asked>>>,
    }
    impl Transport for Setup {
        fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
            let body = if ask.path == "/Login/initialAdminNeeded" {
                if self.needed {
                    serde_json::json!({
                        "needed": true, "minLength": 12, "minDigits": 1, "minOthers": 1, "sessionToken": "tok"
                    })
                } else {
                    serde_json::json!({"needed": false})
                }
            } else if ask
                .parameters
                .get("newPassword")
                .is_some_and(|password| password == "short")
            {
                serde_json::json!({"errors": "Password must have at least 12 characters"})
            } else {
                serde_json::json!({"screenUrl": "/Login"})
            };
            lock(&self.asked).push((ask.path, ask.method, ask.parameters, ask.json));
            Ok(RenderOutput {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: body.to_string().into_bytes(),
            })
        }

        fn login(&self, _username: &str, _password: &str, _code: &str) -> Result<(), LinkError> {
            Ok(())
        }

        fn user(&self) -> Option<String> {
            None
        }
    }

    let account = |password: &str| AdminAccount {
        username: "admin".into(),
        password: password.into(),
        verify: password.into(),
        full_name: "Ada Admin".into(),
        email: "ada@example.com".into(),
        setup_secret: String::new(),
        join_advanced: false,
    };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let link = Link::over(Setup {
        needed: true,
        asked: Arc::clone(&asked),
    });
    assert_eq!(
        link.initial_admin(),
        Ok(Some(AdminSetup {
            min_length: 12,
            min_digits: 1,
            min_others: 1,
            secret_required: false
        }))
    );
    assert_eq!(link.create_initial_admin(&account("Secret-pass-1")), Ok(()));
    let posted = lock(&asked).last().cloned().expect("the account is posted");
    assert_eq!(
        (posted.0.as_str(), posted.1.as_str(), posted.3),
        ("/Login/createInitialAdminAccount", "POST", true)
    );
    assert_eq!(posted.2.get("moquiSessionToken").map(String::as_str), Some("tok"));
    assert_eq!(
        posted.2.get("newPasswordVerify").map(String::as_str),
        Some("Secret-pass-1")
    );
    assert_eq!(posted.2.get("userFullName").map(String::as_str), Some("Ada Admin"));
    assert_eq!(
        link.create_initial_admin(&account("short")),
        Err(LinkError::Remote("Password must have at least 12 characters".into()))
    );

    let asked = Arc::new(Mutex::new(Vec::new()));
    let link = Link::over(Setup {
        needed: false,
        asked: Arc::clone(&asked),
    });
    assert_eq!(link.initial_admin(), Ok(None));
    assert!(matches!(
        link.create_initial_admin(&account("Secret-pass-1")),
        Err(LinkError::Remote(_))
    ));
    assert!(
        lock(&asked)
            .iter()
            .all(|(path, ..)| path == "/Login/initialAdminNeeded"),
        "nothing is posted"
    );
}

/// A call made for a session names its tab with each of its requests and brings what the server says of the answer; a look
/// at a part asks the same way as its load did, follows its redirect, and brings no model.
#[test]
fn a_call_of_a_session_names_its_tab_and_a_look_brings_what_is_shown() {
    type Seen = Vec<(String, String, Option<TabAsk>)>;
    struct Watching(Arc<Mutex<Seen>>);
    impl Transport for Watching {
        fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
            let path = ask.path.trim_end_matches(".tui").to_string();
            lock(&self.0).push((path.clone(), ask.page, tab_ask()));
            let (status, mark) = match path.rsplit('/').next() {
                Some("Moved") => (302, None),
                Some("Writes") => (200, Some("refused")),
                Some("Theirs") => (403, None),
                Some("Gone") => (404, None),
                Some("Once") => (200, Some("once")),
                _ => (200, Some("1")),
            };
            let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
            headers.extend(mark.map(|mark| (moqui_core::watch::WATCHED_HEADER.to_string(), mark.to_string())));
            if status == 302 {
                headers.push(("Location".to_string(), "/apps/x/List".to_string()));
            }
            let body = serde_json::json!({ "v": 1, "screen": { "path": path, "pathList": [] },
                "c": [{ "t": "text", "id": "a", "text": "Fence" }] });
            Ok(RenderOutput {
                status,
                headers,
                body: body.to_string().into_bytes(),
            })
        }

        fn login(&self, _username: &str, _password: &str, _code: &str) -> Result<(), LinkError> {
            Ok(())
        }

        fn user(&self) -> Option<String> {
            Some("fixture".into())
        }
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let link = Link::over(Watching(Arc::clone(&seen)));
    let tab = |check: bool| TabAsk {
        live: false,
        header: "tab1;;s1;1".to_string(),
        check,
    };
    let level = |path: &str| LinkCall::Level {
        path: path.to_string(),
        parameters: BTreeMap::new(),
    };
    let Reply::Level(Ok(model)) = link.call_at(&level("/apps/x/List"), &tab(false)) else {
        panic!("a level");
    };
    let shown = model.watched.expect("what the server says of it");
    assert_eq!(shown.mark, Mark::Watched);
    let look = |call: &LinkCall| match link.call_at(call, &tab(true)) {
        Reply::Looked(Ok(watched)) => watched,
        other => panic!("{other:?}"),
    };
    let again = look(&level("/apps/x/Moved"));
    assert!(
        again.look.unwrap().alike(shown.look.as_ref().unwrap()),
        "the same screen"
    );
    let parent = LinkCall::Parent {
        path: "/apps/x".to_string(),
        page: "/apps/x/List".to_string(),
        parameters: BTreeMap::new(),
    };
    assert_eq!(look(&parent).mark, Mark::Watched);
    assert_eq!(look(&level("/apps/x/Writes")).mark, Mark::Refused);
    let once = look(&level("/apps/x/Once"));
    assert!(once.mark == Mark::Once && once.look.is_none());
    // one the user does not have, and one that is no more, are told from an answer that does not come
    let refused = |path: &str| match link.call_at(&level(path), &tab(true)) {
        Reply::Looked(Err(LinkError::Refused { text, gone })) => (text, gone),
        other => panic!("{other:?}"),
    };
    assert_eq!(refused("/apps/x/Theirs"), (NOT_YOUR_PAGE.to_string(), false));
    assert!(refused("/apps/x/Gone").1);
    let asked = lock(&seen).drain(..).collect::<Seen>();
    let paths: Vec<&str> = asked.iter().map(|(path, _, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/apps/x/List",
            "/apps/x/Moved",
            "/apps/x/List",
            "/apps/x",
            "/apps/x/Writes",
            "/apps/x/Once",
            "/apps/x/Theirs",
            "/apps/x/Gone"
        ]
    );
    assert_eq!(asked[3].1, "/apps/x/List");
    assert!(asked
        .iter()
        .all(|(_, _, tab)| tab.as_ref().is_some_and(|tab| tab.header == "tab1;;s1;1")));
    // of a body whose text others write it brings the body too, but of one that cannot be looked at
    let body = |path: &str| {
        let (url, parameters) = (path.to_string(), BTreeMap::new());
        let live = TabAsk {
            live: true,
            ..tab(true)
        };
        match link.call_at(&LinkCall::Fragment { url, parameters }, &live) {
            Reply::Fragment(Ok(model)) => (model.c.len(), model.watched.map(|watched| watched.mark)),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(body("/apps/x/Moved"), (1, Some(Mark::Watched)));
    assert_eq!(body("/apps/x/Writes"), (0, Some(Mark::Refused)));
    lock(&seen).clear();
    // a call of no session says nothing, and asks for nothing
    let Reply::Level(Ok(model)) = link.call(&level("/apps/x/List")) else {
        panic!("a level");
    };
    assert!(model.watched.is_none() && lock(&seen)[0].2.is_none());
}

/// What comes on a socket: a message of Entity Watch is the session's own, never a notification.
#[test]
fn a_word_of_entity_watch_is_no_notification() {
    let push = socket_push(&serde_json::json!({ "watch": "news", "tab": "t", "scopes": [] }));
    assert_eq!((push.topic.as_str(), push.frame), (WATCH_TOPIC, true));
    let push = socket_push(&serde_json::json!({ "form": "set", "tab": "t", "key": "k", "field": "topic" }));
    assert_eq!((push.topic.as_str(), push.frame), (WATCH_TOPIC, true));
    let note = socket_push(&serde_json::json!({ "topic": "Note", "watch": "x", "message": {}, "title": "Hello" }));
    assert_eq!(
        (note.topic.as_str(), note.title.as_str(), note.frame),
        ("Note", "Hello", false)
    );
}
