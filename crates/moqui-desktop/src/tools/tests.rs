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

//! The app's tools (plans/Autofill-Tools.md §3.7): the quick viewer's commands are its webview's alone, and its window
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
