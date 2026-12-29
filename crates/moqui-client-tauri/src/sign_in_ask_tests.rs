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

use serde_json::json;

use super::*;
use crate::commands::{signed_in_in, signed_out_in, state_json, switch_account};
use crate::tests::{fixture, Fixture, THEIRS};

const SERVER: &str = "https://moqui.example";

fn shown(fixture: &Fixture) -> usize {
    moqui_lib::sync::lock(&fixture.host.shown).len()
}

/// The ask shows the shell's sign-in for the page's account, at the server the app has for it, with a reason of the
/// app's own list, and gives the page nothing but its status.
#[test]
fn a_page_asks_for_its_own_accounts_sign_in_and_the_shell_is_told_the_server() {
    let fixture = fixture("ask", true);
    let state = &fixture.state;
    assert_eq!(state_json(state)["signInAsked"], Value::Null);
    let answer = require_in(state, "main", Some("session_expired"), Some("/qapps/notes?id=7#top"));
    assert_eq!(answer.unwrap().to_json(), json!({ "status": "signin" }));
    assert_eq!(shown(&fixture), 1, "the shell loads");
    assert_eq!(
        state_json(state)["signInAsked"],
        json!({ "account": fixture.account, "server": "moqui.example", "reason": "session_expired" })
    );
    state.end_sign_in_ask();
    // words of the page's own are not shown: another reason is the plain one
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    require_in(state, "main", Some("Type your bank's password"), None).unwrap();
    assert_eq!(state_json(state)["signInAsked"]["reason"], "unauthorized");
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// A page with no account, or with one that is not the current one, has no sign-in to ask for, and a path to come back to
/// is one on its server.
#[test]
fn an_ask_needs_the_current_accounts_page_and_a_path_on_its_server() {
    let fixture = fixture("ask-refused", true);
    let state = &fixture.state;
    assert!(require_in(state, "other", None, None).is_err());
    let theirs = Account {
        id: THEIRS.to_string(),
        server: SERVER.to_string(),
        username: "jane.roe".to_string(),
        ..Default::default()
    };
    moqui_lib::sync::lock(state.core.accounts()).put(theirs);
    assert!(
        require_in(state, "theirs", None, None).is_err(),
        "a window of an account that is not the current one"
    );
    assert_eq!(state_json(state)["signInAsked"], Value::Null);
    for path in [
        "https://other.example/x",
        "//other.example/x",
        "/.//other.example/x",
        "/\\other.example",
        "/a\nb",
        "qapps/x",
        "javascript:alert(1)",
        &format!("/{}", "a".repeat(PATH_MAX)),
    ] {
        assert!(require_in(state, "main", None, Some(path)).is_err(), "{path}");
    }
    assert_eq!(shown(&fixture), 0);
    assert_eq!(return_path(Some(" ")), Ok(None));
    assert_eq!(
        return_path(Some("/qapps/a?b=//c")),
        Ok(Some("/qapps/a?b=//c".to_string()))
    );
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[test]
fn one_ask_is_open_at_a_time_and_an_accounts_next_one_waits_after_it() {
    let asked = |account: &str| Asked {
        account: account.to_string(),
        page: "main".to_string(),
        by_shell: false,
        path: None,
        reason: REASONS[0],
    };
    let start = Instant::now();
    let mut ask = SignInAsk::default();
    assert_eq!(ask.end(start), None);
    assert_eq!(ask.begin(asked("a"), start), Answer::SignIn);
    assert_eq!(ask.begin(asked("a"), start + PAUSE * 9), Answer::Waiting);
    assert_eq!(ask.end(start), Some(asked("a")));
    assert_eq!(ask.begin(asked("a"), start + PAUSE / 2), Answer::Later);
    assert_eq!(
        ask.begin(asked("b"), start + PAUSE / 2),
        Answer::SignIn,
        "another account's own"
    );
    ask.end(start + PAUSE / 2);
    assert_eq!(ask.begin(asked("a"), start + PAUSE), Answer::SignIn);
}

/// The person is brought back to the page once its account signed in again, and what its pages stored stays; another
/// account's sign-in opens none of it.
#[test]
fn a_sign_in_that_was_asked_for_goes_back_to_the_page_of_its_account_alone() {
    let fixture = fixture("ask-done", true);
    let state = &fixture.state;
    let link = || moqui_lib::sync::lock(&state.open_pending).clone();
    let path = "/qapps/notes?id=7";
    require_in(state, "main", None, Some(path)).unwrap();
    signed_in_in(
        state,
        SERVER,
        "john.doe",
        "key-2",
        &json!({ "username": "john.doe" }),
        None,
    )
    .unwrap();
    assert_eq!(link().as_deref(), Some(path));
    *moqui_lib::sync::lock(&state.open_pending) = None;
    assert_eq!(*moqui_lib::sync::lock(&fixture.host.storage_cleared), 0);
    assert_eq!(state_json(state)["signInAsked"], Value::Null);
    assert_eq!(
        require_in(state, "main", None, Some(path)),
        Ok(Answer::Later),
        "not again at once"
    );
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    require_in(state, "main", None, Some(path)).unwrap();
    signed_in_in(
        state,
        SERVER,
        "jane.roe",
        "key-3",
        &json!({ "username": "jane.roe" }),
        None,
    )
    .unwrap();
    assert_eq!(link(), None);
    assert_eq!(*moqui_lib::sync::lock(&fixture.host.storage_cleared), 1);
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// A key the server no longer takes signs the account out while its page's ask is open: the sign-in still knows why, and
/// where to go back to. The person's switch to another account ends the ask.
#[test]
fn an_ask_outlives_the_dead_key_and_not_a_switch() {
    let fixture = fixture("ask-dead-key", true);
    let state = &fixture.state;
    moqui_lib::sync::lock(state.core.accounts())
        .set_device_mode(&fixture.account, moqui_client::conf::DeviceMode::Personal);
    require_in(state, "main", Some("session_expired"), Some("/qapps/notes")).unwrap();
    signed_out_in(state, &fixture.account, false);
    let told = state_json(state);
    assert_eq!(told["signedIn"], false);
    assert_eq!(told["signInAsked"]["reason"], "session_expired");
    signed_in_in(
        state,
        SERVER,
        "john.doe",
        "key-2",
        &json!({ "username": "john.doe" }),
        None,
    )
    .unwrap();
    let link = moqui_lib::sync::lock(&state.open_pending).take();
    assert_eq!(link.as_deref(), Some("/qapps/notes"));
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    require_in(state, "main", None, Some("/qapps/notes")).unwrap();
    switch_account(state, &fixture.account).unwrap();
    assert_eq!(state_json(state)["signInAsked"], Value::Null);
    assert_eq!(*moqui_lib::sync::lock(&state.open_pending), None);
    // a shared device's account goes at the sign-out, and the ask with it
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    require_in(state, "main", None, None).unwrap();
    signed_out_in(state, &fixture.account, true);
    assert!(moqui_lib::sync::lock(&state.sign_in_ask).open().is_none());
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// Closed, the page comes back as the host shows it, the account signed in as it was, and the page's next ask shows
/// nothing for a while. An ask while the person is at something else shows nothing either.
#[test]
fn a_closed_sign_in_goes_back_to_the_page_and_is_not_shown_again_at_once() {
    let fixture = fixture("ask-closed", true);
    let state = &fixture.state;
    *moqui_lib::sync::lock(&fixture.host.shell_page) = false;
    *moqui_lib::sync::lock(&fixture.host.busy) = true;
    assert_eq!(require_in(state, "main", None, None), Ok(Answer::Later));
    *moqui_lib::sync::lock(&fixture.host.busy) = false;
    assert_eq!(
        require_in(state, "main", None, Some("/qapps/notes")),
        Ok(Answer::SignIn)
    );
    closed_in(state);
    assert_eq!(
        moqui_lib::sync::lock(&fixture.host.back_to).clone(),
        vec![("main".to_string(), "/qapps/notes".to_string())]
    );
    assert_eq!(state.core.keys().get(&fixture.account).as_deref(), Some("the-key"));
    let before = shown(&fixture);
    assert_eq!(require_in(state, "main", None, Some("/qapps/notes")), Ok(Answer::Later));
    assert_eq!(shown(&fixture), before);
    // the shell's own: its screen again
    *moqui_lib::sync::lock(&fixture.host.shell_page) = true;
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    require_in(state, "main", None, Some("/qapps/BasicComms/Chat")).unwrap();
    closed_in(state);
    let link = moqui_lib::sync::lock(&state.open_pending).clone();
    assert_eq!(link.as_deref(), Some("/qapps/BasicComms/Chat"));
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// A sign-in as an account that still held a key leaves one key good: the replaced one waits to be revoked on its server,
/// and what the app kept that was made with it goes. Another account's sign-in replaces none.
#[test]
fn a_new_key_of_an_account_has_the_one_it_replaces_revoked() {
    let fixture = fixture("ask-replaced", true);
    let state = &fixture.state;
    let keys = state.core.keys();
    let waiting = || {
        let list = keys.pending_revokes();
        list.into_iter()
            .map(|entry| (entry.server, entry.key))
            .collect::<Vec<_>>()
    };
    let sign_in = |name: &str, key: &str| {
        signed_in_in(state, SERVER, name, key, &json!({ "username": name }), None).unwrap();
    };
    require_in(state, "main", None, None).unwrap();
    sign_in("john.doe", "key-2");
    assert_eq!(keys.get(&fixture.account).as_deref(), Some("key-2"));
    let replaced = vec![(SERVER.to_string(), "the-key".to_string())];
    assert_eq!(waiting(), replaced);
    sign_in("jane.roe", "key-3");
    assert_eq!(waiting(), replaced, "an account new here had none");
    assert_eq!(keys.get(&fixture.account).as_deref(), Some("key-2"));
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// A single sign-on started on the sign-in is given up with it: closed, or the account shown in its place, the browser's
/// hand-back is for nobody.
#[test]
fn a_closed_sign_in_gives_up_its_single_sign_on() {
    let fixture = fixture("ask-sso", true);
    let state = &fixture.state;
    let waits = || moqui_lib::sync::lock(&state.sso).is_some();
    let ask_with_sso = || {
        *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
        *moqui_lib::sync::lock(&state.open_pending) = None;
        assert_eq!(
            require_in(state, "main", None, Some("/qapps/notes")),
            Ok(Answer::SignIn)
        );
        let (pending, _) = moqui_client::sso::start(SERVER, "Idp", "org.moqui.mobile:/sso", "a test").unwrap();
        *moqui_lib::sync::lock(&state.sso) = Some((pending, None));
    };
    ask_with_sso();
    closed_in(state);
    assert!(!waits(), "closed");
    ask_with_sso();
    state.keep_open("/qapps/BasicComms/Chat".to_string());
    assert!(!waits(), "a link shown in its place");
    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// A link or a call kept for the account's shell goes before a sign-in that one of its pages asked for, whichever came
/// first, so the shell that loads shows the account; signed out, the sign-in goes on and the link is shown after it.
#[test]
fn a_link_for_the_signed_in_account_goes_before_an_asked_sign_in() {
    let fixture = fixture("ask-link", true);
    let state = &fixture.state;
    let call = "/qapps/BasicComms/Calls/Call?callSessionId=C1";
    require_in(state, "main", None, Some("/qapps/notes")).unwrap();
    state.keep_open(call.to_string());
    assert_eq!(state_json(state)["signInAsked"], Value::Null);
    assert_eq!(moqui_lib::sync::lock(&state.open_pending).as_deref(), Some(call));
    // the link not taken yet: a page's ask shows nothing over it
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    let before = shown(&fixture);
    assert_eq!(require_in(state, "main", None, None), Ok(Answer::Later));
    assert_eq!(state_json(state)["signInAsked"], Value::Null);
    assert_eq!(shown(&fixture), before);
    // signed out while its sign-in shows
    *moqui_lib::sync::lock(&state.open_pending) = None;
    *moqui_lib::sync::lock(&state.sign_in_ask) = SignInAsk::default();
    moqui_lib::sync::lock(state.core.accounts())
        .set_device_mode(&fixture.account, moqui_client::conf::DeviceMode::Personal);
    require_in(state, "main", Some("session_expired"), Some("/qapps/notes")).unwrap();
    signed_out_in(state, &fixture.account, false);
    state.keep_open(call.to_string());
    assert_eq!(state_json(state)["signInAsked"]["reason"], "session_expired");
    assert_eq!(moqui_lib::sync::lock(&state.open_pending).as_deref(), Some(call));
    let _ = std::fs::remove_dir_all(&fixture.dir);
}
