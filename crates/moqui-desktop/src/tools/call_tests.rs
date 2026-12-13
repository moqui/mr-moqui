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

//! The call controls (plans/archive/Autofill-Tools.md §3.9): the call the page tells, the key's action, the scripts the host
//! runs in the page, and the mini window's commands, which are its webview's alone.

use std::collections::BTreeMap;

use tauri::ipc::RuntimeCapability;
use tauri::utils::acl::capability::CapabilityFile;
use tauri::utils::acl::manifest::Manifest;
use tauri::utils::acl::resolved::Resolved;
use tauri::utils::platform::Target;

use super::*;

#[test]
fn the_page_tells_its_call_joined_its_kind_held_and_left() {
    let mut live = None;
    assert_eq!(told(&mut live, "C1", "joined", Some("Ann")), Ok(true));
    assert_eq!(told(&mut live, "C1", "video", None), Ok(true));
    let call = live.clone().unwrap();
    assert_eq!(
        (call.call_session_id.as_str(), call.name.as_str(), call.video),
        ("C1", "Ann", true)
    );
    // another call's state is not this one's, but its joined makes it the live one
    assert_eq!(told(&mut live, "C2", "left", None), Ok(false));
    assert_eq!(told(&mut live, "C2", "held", None), Ok(false));
    assert_eq!(live.as_ref().unwrap().call_session_id, "C1");
    assert_eq!(told(&mut live, "C1", "held", None), Ok(true));
    assert!(live.as_ref().unwrap().held);
    // joined again (back from hold) keeps the name it had when none comes
    assert_eq!(told(&mut live, "C1", "joined", None), Ok(true));
    assert!(!live.as_ref().unwrap().held);
    assert_eq!(live.as_ref().unwrap().name, "Ann");
    // the mobile app's screen states are nothing here; a state the host does not know is refused
    assert_eq!(told(&mut live, "C1", "screen", None), Ok(false));
    assert!(told(&mut live, "C1", "ringing", None).is_err());
    assert!(told(&mut live, "", "joined", None).is_err());
    assert_eq!(told(&mut live, "C1", "left", None), Ok(true));
    assert_eq!(live, None);
    // a name is clipped
    told(&mut live, "C3", "joined", Some(&"x".repeat(500))).unwrap();
    assert!(live.as_ref().unwrap().name.chars().count() <= 201);
}

#[test]
fn the_page_tells_its_microphone_and_speaker_for_the_live_call_only() {
    let mut live = None;
    let given = Status {
        muted: true,
        push_to_talk: false,
        talking: false,
        speaker: Some("Bob".to_string()),
        since: Some(1_700_000_000_000.0),
    };
    assert!(!status(&mut live, "C1", &given), "no call");
    told(&mut live, "C1", "joined", Some("Bob")).unwrap();
    assert!(!status(&mut live, "C2", &given), "another call");
    assert!(status(&mut live, "C1", &given));
    assert!(!status(&mut live, "C1", &given), "nothing changed");
    let call = live.clone().unwrap();
    assert!(call.muted);
    assert_eq!((call.speaker.as_str(), call.since), ("Bob", 1_700_000_000_000));
    // no speaker named keeps the one there; a time that is no time is not taken
    let talking = Status {
        push_to_talk: true,
        talking: true,
        since: Some(f64::NAN),
        ..Status::default()
    };
    assert!(status(&mut live, "C1", &talking));
    let call = live.unwrap();
    assert!(call.push_to_talk && call.talking && !call.muted);
    assert_eq!((call.speaker.as_str(), call.since), ("Bob", 1_700_000_000_000));
    // the page's JSON: anything not of its kind is false or none
    let read =
        Status::from_json(&json!({ "muted": "yes", "pushToTalk": true, "talking": 1, "speaker": 7, "since": 5 }));
    assert!(!read.muted && read.push_to_talk && !read.talking);
    assert_eq!((read.speaker, read.since), (None, Some(5.0)));
    let shown = live_json(Some(&Live {
        call_session_id: "C1".to_string(),
        push_to_talk: true,
        ..Live::default()
    }));
    assert_eq!(
        (shown["callSessionId"].as_str(), shown["pushToTalk"].as_bool()),
        (Some("C1"), Some(true))
    );
    assert_eq!(live_json(None), Value::Null);
}

#[test]
fn the_key_mutes_or_talks_while_held_and_does_nothing_without_a_call_or_on_hold() {
    let live = |push_to_talk: bool, held: bool| Live {
        call_session_id: "C1".to_string(),
        push_to_talk,
        held,
        ..Live::default()
    };
    for (call, pressed, action) in [
        (None, true, None),
        (Some(live(false, false)), true, Some("toggle")),
        (Some(live(false, false)), false, None),
        (Some(live(true, false)), true, Some("talk-down")),
        (Some(live(true, false)), false, Some("talk-up")),
        (Some(live(false, true)), true, None),
        (Some(live(true, true)), true, None),
    ] {
        assert_eq!(key_action(call.as_ref(), pressed), action, "{call:?} {pressed}");
    }
}

#[test]
fn the_host_asks_the_page_only_for_the_call_actions_it_knows() {
    for action in ACTIONS {
        let script = act_script(action).unwrap();
        assert!(
            script.ends_with(&format!("moqui.call.hostAction(\"{action}\")")),
            "{script}"
        );
    }
    for other in ["", "show", "close", "mute\")+alert(1", "leaveAll"] {
        assert_eq!(act_script(other), None, "{other}");
    }
}

#[test]
fn the_mini_window_s_commands_are_its_webview_s_alone() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/gen/schemas/acl-manifests.json");
    let acl: BTreeMap<String, Manifest> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let CapabilityFile::Capability(capability) = capability().build() else {
        panic!("one capability");
    };
    assert!(capability.windows.is_empty());
    let resolved = Resolved::resolve(
        &acl,
        [(capability.identifier.clone(), capability)].into(),
        Target::current(),
    )
    .unwrap();
    let mut commands: Vec<&str> = resolved.allowed_commands.keys().map(String::as_str).collect();
    commands.sort_unstable();
    assert_eq!(commands, ["call_mini_act", "call_mini_state"]);
    for grants in resolved.allowed_commands.values() {
        for grant in grants {
            assert!(grant.webviews.iter().any(|w| w.matches(MINI)));
            for other in ["main", "remote-1", "web-1", "viewer"] {
                assert!(!grant.webviews.iter().any(|w| w.matches(other)), "{other}");
            }
        }
    }
}

#[test]
fn the_mini_window_stays_on_its_own_page() {
    let base = Url::parse("http://tauri.localhost/").unwrap();
    let at = |text: &str| Url::parse(text).unwrap();
    assert!(stays(&at("http://tauri.localhost/call.html"), &base));
    for other in [
        "http://tauri.localhost/viewer.html",
        "http://moqui-node.localhost/call.html",
        "https://example.com/call.html",
    ] {
        assert!(!stays(&at(other), &base), "{other}");
    }
}
