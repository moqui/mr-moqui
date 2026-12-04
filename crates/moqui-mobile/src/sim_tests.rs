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

const NOW: i64 = 1_800_000_000_000;

#[test]
fn a_plugin_posts_only_to_the_sims_own_transitions() {
    for path in [
        "/qapps/simBridge",
        "/qapps/simIn",
        "/qapps/simOutbox",
        "/qapps/simFile",
        "/qapps/simSent",
        "/qapps/phoneScreening",
    ] {
        assert!(plugin_path(path), "{path}");
    }
    for path in [
        "/qapps/sim",
        "/qapps/sim/../registerClientPush",
        "/qapps/simIn?x=1",
        "/qapps/registerClientPush",
        "/apps/BasicComms/Chat/send",
        "https://other.example.com/qapps/simIn",
    ] {
        assert!(!plugin_path(path), "{path}");
    }
}

#[test]
fn the_page_is_told_a_plugins_word_by_its_name_only() {
    assert_eq!(
        tell_script("simCall", &json!({ "state": "active" })).unwrap(),
        "window.moquiSimReady && window.moqui && moqui.sim && typeof moqui.sim.told === \"function\" \
         ? moqui.sim.told(\"simCall\", {\"state\":\"active\"}) \
         : (window.moquiSimTold = window.moquiSimTold || []).push([\"simCall\", {\"state\":\"active\"}])"
    );
    for what in [
        "",
        "sim-call",
        "a\");alert(1);(\"",
        "simCallsimCallsimCallsimCallsimCall",
    ] {
        assert_eq!(tell_script(what, &json!({})), None, "{what}");
    }
}

#[test]
fn a_compose_handed_over_is_taken_once_within_its_time() {
    let mut links = SimLinks::default();
    let payload = json!({ "numbers": ["+1 (555) 123-4567", "72345"], "text": "On my way", "extra": 1 });
    let nonce = links.make(&payload, NOW).unwrap();
    assert_eq!(
        links.take(&nonce, NOW + 1_000),
        Some(json!({ "numbers": ["+15551234567", "72345"], "text": "On my way" }))
    );
    assert_eq!(links.take(&nonce, NOW + 1_000), None, "once");
    let late = links.make(&payload, NOW).unwrap();
    assert_eq!(links.take(&late, NOW + LINK_MS), None, "too old");
    assert_eq!(links.take("made-up", NOW), None);
    // not a compose: no numbers, a number the app does not take, too many, a text that is not one
    for bad in [
        json!({ "text": "hi" }),
        json!({ "numbers": [] }),
        json!({ "numbers": ["555,1234"] }),
        json!({ "numbers": ["+15551234567"], "text": 5 }),
        json!({ "numbers": (0..21).map(|at| format!("+1555000{at:04}")).collect::<Vec<_>>() }),
        json!({ "numbers": ["+15551234567"], "text": "x".repeat(4001) }),
        json!({ "numbers": ["+15551234567"], "files": ["../../etc/passwd"] }),
        json!({ "files": [] }),
        json!({ "numbers": [], "files": vec!["0123456789abcdef0123456789abcdef"; 11] }),
        json!({ "numbers": ["+15551234567"], "files": "0123456789abcdef0123456789abcdef" }),
    ] {
        assert!(links.make(&bad, NOW).is_err(), "{bad}");
    }
    // a picture shared with no number: the files alone, for the thread the user picks
    let shared = json!({ "numbers": [], "files": ["0123456789ABCDEF0123456789abcdef"] });
    let nonce = links.make(&shared, NOW).unwrap();
    assert_eq!(
        links.take(&nonce, NOW),
        Some(json!({ "numbers": [], "text": "", "files": ["0123456789abcdef0123456789abcdef"] }))
    );
}

#[test]
fn a_sim_link_names_only_its_nonce_and_opens_the_accounts_chat() {
    let url = tauri::Url::parse("org.moqui.mobile:/sim?nonce=abc").unwrap();
    assert!(is_sim_link(&url));
    assert_eq!(nonce_of(&url).as_deref(), Some("abc"));
    let other = tauri::Url::parse("org.moqui.mobile:/dial?nonce=abc").unwrap();
    assert_eq!(nonce_of(&other), None);
    assert_eq!(nonce_of(&tauri::Url::parse("org.moqui.mobile:/sim").unwrap()), None);
    let compose = json!({ "numbers": ["+15551234567", "+15550001111"], "text": "Hi & bye" });
    assert_eq!(
        compose_path("/qapps/BasicComms/", &compose).as_deref(),
        Some("/qapps/BasicComms/Chat?simTo=%2B15551234567%2C%2B15550001111&simText=Hi+%26+bye")
    );
    assert_eq!(
        compose_path("/qapps/BasicComms", &json!({ "numbers": ["+15551234567"] })).as_deref(),
        Some("/qapps/BasicComms/Chat?simTo=%2B15551234567")
    );
    assert_eq!(compose_path("/qapps/BasicComms", &json!({})), None);
    assert_eq!(
        compose_path(
            "/qapps/BasicComms",
            &json!({ "numbers": [], "files": ["0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210"] })
        )
        .as_deref(),
        Some("/qapps/BasicComms/Chat?simFiles=0123456789abcdef0123456789abcdef%2Cfedcba9876543210fedcba9876543210")
    );
}

#[test]
fn each_command_answers_by_what_the_build_has() {
    let args = json!({});
    let state = state(Some("a"));
    if SMS_BUILT || DIALER_BUILT {
        assert_eq!(state["sms"]["built"], SMS_BUILT);
        assert_eq!(state["dialer"]["built"], DIALER_BUILT);
    } else {
        assert_eq!(state, unavailable());
    }
    for answer in [
        sync_set(Some("a"), &args),
        import(Some("a"), &args),
        threads(None, &args),
        thread(None, &args),
        send(Some("a"), &args),
        read(None, &args),
        delete(None, &args),
        dial(Some("a"), &args),
        call_log(Some("a"), &args),
        lines(None, &args),
        role_request(None, &json!({ "role": "sms" })),
        role_request(None, &json!({ "role": "dialer" })),
        role_request(None, &json!({ "role": "dialer", "settings": true })),
    ] {
        let answer = answer.unwrap();
        assert!(answer.is_object(), "{answer}");
    }
    if !SMS_BUILT {
        assert_eq!(threads(None, &args).unwrap(), unavailable());
    }
    if !DIALER_BUILT {
        assert_eq!(dial(None, &args).unwrap(), unavailable());
    }
    assert!(role_request(None, &json!({ "role": "carrier" })).is_err());
    assert!(role_request(None, &json!({ "role": "carrier", "settings": true })).is_err());
    // the Blocked list's copy asked for again answers the state as it is (no host here: nothing fetched)
    assert_eq!(state_with(Some("a"), &json!({ "refreshScreening": true })), state);
    // a push of another kind is dropped, never handed on
    plugin_push("a", "chat", "{}");
    plugin_push("a", "simSend", "not json");
}
