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

//! The app's tools (plans/archive/Autofill-Tools.md §3.7): the quick viewer's commands are its webview's alone, and its window
//! stays on its own page.

use std::collections::BTreeMap;

use tauri::ipc::RuntimeCapability;
use tauri::utils::acl::capability::CapabilityFile;
use tauri::utils::acl::manifest::Manifest;
use tauri::utils::acl::resolved::Resolved;
use tauri::utils::platform::Target;
use tauri::Url;

use super::viewer::{capability, stays, PERMISSIONS, VIEWER};

#[test]
fn the_viewer_s_commands_are_its_webview_s_alone() {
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
    let mut expected: Vec<String> = PERMISSIONS
        .iter()
        .map(|permission| permission.trim_start_matches("allow-").replace('-', "_"))
        .collect();
    expected.sort_unstable();
    assert_eq!(commands, expected);
    for grants in resolved.allowed_commands.values() {
        for grant in grants {
            assert!(grant.webviews.iter().any(|w| w.matches(VIEWER)));
            for other in ["main", "remote-1", "web-1", "viewer-2"] {
                assert!(!grant.webviews.iter().any(|w| w.matches(other)), "{other}");
            }
        }
    }
}

/// No other page of the app's own, and no page of the web, may call the viewer's commands from its window.
#[test]
fn the_viewer_stays_on_its_own_page() {
    let base = Url::parse("http://tauri.localhost/").unwrap();
    let at = |text: &str| Url::parse(text).unwrap();
    assert!(stays(&at("http://tauri.localhost/viewer.html"), &base));
    assert!(stays(&at("http://tauri.localhost/viewer.html?x=1#y"), &base));
    for other in [
        "http://tauri.localhost/index.html",
        "http://tauri.localhost/overlay.html",
        "http://moqui-node.localhost/viewer.html",
        "https://example.com/viewer.html",
    ] {
        assert!(!stays(&at(other), &base), "{other}");
    }
}

/// §3.7: the viewer lists the sign-ins for the site of the tab in front first, in the order the rules ranked them,
/// marked; the others follow in their order, each once.
#[test]
fn the_viewer_lists_the_tab_s_site_first() {
    use moqui_client::vault::host::HostItem;
    let item = |id: &str| HostItem {
        vault_id: "v".to_string(),
        item_id: id.to_string(),
        item_type: "login".to_string(),
        name: id.to_string(),
        uris: Vec::new(),
        shown: serde_json::json!({}),
        has_code: false,
        shared: false,
        operational: false,
        revealed: false,
    };
    let found = vec![item("a"), item("b"), item("c"), item("d")];
    let for_site = [("v".to_string(), "c".to_string()), ("v".to_string(), "b".to_string())];
    let listed = super::viewer::site_first(found, &for_site);
    let ids: Vec<(&str, bool)> = listed
        .iter()
        .map(|item| {
            (
                item["itemId"].as_str().unwrap(),
                item["site"] == serde_json::json!(true),
            )
        })
        .collect();
    assert_eq!(ids, [("c", true), ("b", true), ("a", false), ("d", false)]);
    assert!(super::viewer::site_first(vec![item("a")], &[])
        .iter()
        .all(|item| item["site"].is_null()));
}

/// Open point 8: the user's keys are modifiers and a key the plugin reads, two modifiers at least (one not Shift) or
/// a function key, so none is a key people type; a key kept that is not valid falls back to its default.
#[test]
fn a_chosen_key_is_never_one_people_type() {
    use super::keys::{valid, CALL, FILL, QUICK_ACCESS};
    for key in [
        QUICK_ACCESS,
        CALL,
        FILL,
        "CmdOrCtrl+Shift+K",
        "Ctrl+Alt+P",
        "F9",
        "Shift+F12",
        "Alt+F2",
    ] {
        assert_eq!(valid(key), Ok(()), "{key}");
    }
    for key in [
        "",
        "K",
        "Shift+K",
        "CmdOrCtrl+K",
        "Shift+Shift+K",
        "Hyper+Alt+K",
        "CmdOrCtrl+Alt+",
        "F25",
        "Ctrl+Alt+Nope",
    ] {
        assert!(valid(key).is_err(), "{key}");
    }
    let kept = crate::browser::store::Keys::from_json(&serde_json::json!({ "call": "K", "fill": "Ctrl+Alt+P" }));
    assert_eq!(kept.call, CALL, "an invalid key is its default");
    assert_eq!(kept.fill, "Ctrl+Alt+P");
    assert_eq!(kept.quick_access, QUICK_ACCESS);
    let settings = crate::browser::store::Settings::from_json(&serde_json::json!({ "linksInTabs": false }));
    assert_eq!(settings.keys, crate::browser::store::Keys::default());
    assert_eq!(
        crate::browser::store::Settings::from_json(&settings.to_json()),
        settings,
        "the settings read back as written"
    );
}
