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

//! `moqui tui --server` (plans/archive/Screen-TUI-Impl.md 4.3): the HTTP link against a served runtime. A screen asks for the
//! login (401, not the browser's redirect to /Login), the login keeps a key and never the password, a transition posts
//! with the key alone and brings its message, and a key the server does not know is a login again.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "tui"))]

use std::collections::BTreeMap;

use moqui_host::tui_remote::HttpLink;
use moqui_tui::{LinkError, ScreenLink};

const USERS: &str = "/apps/system/Security/UserAccount/UserAccountList";

#[test]
fn the_remote_link_logs_in_with_a_key_and_reads_screens() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_properties(
        "tui_remote",
        None,
        &[
            ("instance@purpose", "dev"),
            ("webapp-list/webapp[webroot]@https-listen-port", "0"),
            ("webapp-list/webapp[webroot]@https-listen-enabled", "true"),
        ],
    );
    moqui_lib::env::set_property("MOQUI_INSTALLED_RUNTIME", gate.runtime.to_string_lossy());
    let server = format!("https://localhost:{}", gate.server.https_address().unwrap().port());
    let key_file = gate.runtime.join("tui-key.toml");
    let none = BTreeMap::new();

    let link = HttpLink::connect(&server, Some(key_file.clone())).unwrap();
    assert!(
        matches!(link.level(USERS, &none), Err(LinkError::Auth(_))),
        "a screen asks for the login"
    );
    assert!(link.login("john.doe", "wrong", "").is_err());
    link.login("john.doe", "moqui", "").unwrap();
    let stored = std::fs::read_to_string(&key_file).unwrap();
    assert!(stored.contains("loginKey") && !stored.contains("moqui\""), "{stored}");

    let model = link.level(USERS, &none).unwrap();
    assert!(model.screen.path.ends_with("UserAccountList"), "{}", model.screen.path);
    let shell = link.shell(USERS).unwrap();
    assert_eq!(shell.user, "john.doe");
    assert!(!shell.menu.is_empty(), "the drawer of the app");

    // A posted transition, with the key and no session token.
    let posted = link
        .transition(
            "/apps/system/Cache/CacheList/clearCache",
            "POST",
            &BTreeMap::from([("cacheName".to_string(), "l10n.message".to_string())]),
        )
        .unwrap();
    assert!(
        posted
            .messages
            .info
            .iter()
            .any(|text| text.contains("Cleared cache l10n.message")),
        "{posted:?}"
    );

    // A notification for john.doe comes over /notws, with the key.
    let (tx, rx) = std::sync::mpsc::channel();
    let subscription = link
        .subscribe(std::sync::Arc::new(move |push| {
            let _ = tx.send(push);
        }))
        .expect("the remote link pushes");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let pushed = loop {
        send_note(gate.server.factory(), "EX_JOHN_DOE", "TuiRemote", "For the terminal");
        if let Ok(push) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
            break push;
        }
        assert!(std::time::Instant::now() < deadline, "no push came");
    };
    assert_eq!(pushed.topic, "TuiRemote");
    assert_eq!(pushed.title, "For the terminal");
    drop(subscription);

    // The stored key serves the next run with no login.
    let again = HttpLink::connect(&server, Some(key_file.clone())).unwrap();
    assert!(again.level(USERS, &none).is_ok());
    // A key the server does not know is a login again.
    std::fs::write(&key_file, "user = \"john.doe\"\nloginKey = \"not-a-key\"\n").unwrap();
    let stale = HttpLink::connect(&server, Some(key_file)).unwrap();
    assert!(matches!(stale.level(USERS, &none), Err(LinkError::Auth(_))));

    // An account with a second factor: the code it wants, a wrong one, the right one; and a code sent in the session
    // the password started (a factor of another user is refused by name, so the pre-authentication held).
    add_code_user(gate.server.factory());
    let coded = HttpLink::connect(&server, None).unwrap();
    match coded.login("code.user", "moqui", "") {
        Err(LinkError::Code(ask)) => assert!(ask.text.starts_with("Enter the authentication code"), "{ask:?}"),
        other => panic!("a code is wanted: {other:?}"),
    }
    match coded.login("code.user", "moqui", "111111") {
        Err(LinkError::Code(ask)) => assert_eq!(ask.text, "Authentication code is not valid"),
        other => panic!("a wrong code: {other:?}"),
    }
    match coded.send_code("code.user", "moqui", "OTHER_FACTOR") {
        Err(LinkError::Remote(text)) => assert!(text.contains("OTHER_FACTOR"), "{text}"),
        other => panic!("another user's factor is refused: {other:?}"),
    }
    coded.login("code.user", "moqui", "246810").unwrap();
    // Logged in: a screen it may not view is refused, not a login again.
    assert!(!matches!(coded.level(USERS, &none), Err(LinkError::Auth(_))));

    sent_codes_sign_in(&gate, &server);
}

/// A code the server sends (`MAIL_FACTOR`) signs in where it was asked for: in the terminal over HTTP, in the Desktop
/// and Mobile apps' sign-in (`moqui_lib::remote_login` on a client that keeps no cookies), and in the SSH sign-in
/// dialog, which has no web session. A sign-in that opens a session of its own beside it is asked for the code again.
fn sent_codes_sign_in(gate: &crate::common::Gate, server: &str) {
    use moqui_lib::remote_login::{send_code, sign_in, SignIn};
    let factory = gate.server.factory();
    let mailed = |code: &str| crate::common::know_sent_code(factory, "MAIL_USER", code);
    let (user, password) = ("mail.user", "moqui");
    crate::common::add_mail_user(factory);

    let terminal = HttpLink::connect(server, None).unwrap();
    terminal.send_code(user, password, "MAIL_FACTOR").unwrap();
    mailed("135790");
    match terminal.login(user, password, "000000") {
        Err(LinkError::Code(ask)) => assert_eq!(ask.text, "Authentication code is not valid"),
        other => panic!("a wrong code: {other:?}"),
    }
    terminal.login(user, password, "135790").unwrap();

    let app = moqui_lib::dev_ca::builder(false).unwrap().build().unwrap();
    send_code(&app, server, user, password, "MAIL_FACTOR").unwrap();
    mailed("246801");
    let (status, beside) = moqui_lib::remote_login::post_form(
        &app,
        &format!("{server}/rest/login"),
        &[("username", user), ("password", password), ("code", "246801")],
        &[],
    )
    .unwrap();
    assert!(
        status < 400 && beside["secondFactorRequired"] == true && beside["loggedIn"] != true,
        "a session of its own: {beside}"
    );
    let signed = sign_in(&app, server, user, password, "246801", Some("Laptop")).unwrap();
    assert!(matches!(signed, SignIn::Key(_)), "{signed:?}");

    // a terminal client from before codes belonged to a session: it names no session, but its cookies are kept
    let older = moqui_lib::dev_ca::builder(false)
        .unwrap()
        .cookie_store(true)
        .build()
        .unwrap();
    send_code(&older, server, user, password, "MAIL_FACTOR").unwrap();
    mailed("864209");
    let form = [("username", user), ("password", password), ("code", "864209")];
    let (_, signed) = moqui_lib::remote_login::post_form(&older, &format!("{server}/rest/login"), &form, &[]).unwrap();
    assert_eq!(signed["loggedIn"], true, "{signed}");

    let dialog = moqui_host::tui::HostLink::new(factory).from_address("192.0.2.7");
    dialog.send_code(user, password, "MAIL_FACTOR").unwrap();
    mailed("357913");
    let beside = moqui_host::tui::HostLink::new(factory).from_address("192.0.2.7");
    assert!(matches!(
        beside.login(user, password, "357913"),
        Err(LinkError::Code(_))
    ));
    dialog.login(user, password, "357913").unwrap();
}

/// `code.user`, john.doe's password and a single-use code `246810`; `OTHER_FACTOR` is john.doe's.
fn add_code_user(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>) {
    use moqui_lib::object::Value;
    let ctx = factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let facade = factory.entity().unwrap();
    crate::common::add_user_like_john(&facade, "CODE_USER", "code.user");
    for (factor_id, user_id, kind, option) in [
        (
            "CODE_USER_1",
            "CODE_USER",
            "UafSingleUse",
            moqui_core::user::single_use_hash("246810").unwrap(),
        ),
        (
            "OTHER_FACTOR",
            "EX_JOHN_DOE",
            "UafEmail",
            "john.doe@example.com".to_string(),
        ),
    ] {
        let mut factor = facade.make_value("moqui.security.UserAuthcFactor").unwrap();
        factor.set("factorId", Value::string(factor_id));
        factor.set("userId", Value::string(user_id));
        factor.set("factorTypeEnumId", Value::string(kind));
        factor.set("factorOption", Value::string(option));
        factor.set("fromDate", Value::I64(0));
        factor.create(&facade).unwrap();
    }
}

fn send_note(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    user_id: &str,
    topic: &str,
    title: &str,
) {
    let ctx = factory.new_context();
    let entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut note = moqui_core::notify::NotificationMessage::new();
    note.topic(topic)
        .user_id(user_id)
        .title(title)
        .persist(false)
        .message_json("{\"n\":1}")
        .send()
        .unwrap();
    drop(entered);
}
