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

use std::collections::HashMap;
use std::str::FromStr;

use tauri::utils::url::UrlScope;

use super::*;

fn node() -> Url {
    Url::parse("http://127.0.0.1:18080/qapps").unwrap()
}

#[test]
fn the_capability_pattern_is_the_nodes_origin_alone() {
    let origin = node().origin().ascii_serialization();
    assert_eq!(origin, "http://127.0.0.1:18080");
    let pattern = UrlScope::from_str(&origin).unwrap();
    assert!(pattern.test(&Url::parse("http://127.0.0.1:18080/qapps/system?x=1#y").unwrap()));
    assert!(pattern.test(&Url::parse("http://127.0.0.1:18080/").unwrap()));
    assert!(!pattern.test(&Url::parse("http://127.0.0.1:18081/qapps").unwrap()));
    assert!(!pattern.test(&Url::parse("https://127.0.0.1:18080/qapps").unwrap()));
    assert!(!pattern.test(&Url::parse("http://localhost:18080/qapps").unwrap()));
    assert!(!pattern.test(&Url::parse("http://127.0.0.1:18080@example.org/qapps").unwrap()));
}

#[test]
fn the_permissions_name_the_commands_of_the_app_manifest() {
    for command in [
        "notify",
        "set_counts",
        "set_presence",
        "open_external",
        "desktop_print",
        "node_setup_secret",
        "secure_screen",
        "capture_sources",
        "capture_choose",
        "capture_overlay",
        "capture_ink",
        "capture_overlay_close",
        "capture_page",
        "call_state",
        "call_status",
    ] {
        let permission = format!("allow-{}", command.replace('_', "-"));
        assert!(PERMISSIONS.contains(&permission.as_str()), "{permission}");
    }
}

/// The vault's device memory takes no consent from the page: the bridge sends the action and minutes only (no
/// `gesture`, which a page's script could forge by calling the IPC itself); the app's own dialog asks the person.
#[test]
fn the_vault_memory_call_carries_no_consent_from_the_page() {
    let memory = SCRIPT
        .split("ask(\"vault_memory\"")
        .nth(1)
        .and_then(|rest| rest.split("})").next())
        .unwrap();
    assert!(memory.contains("action:") && memory.contains("minutes:"), "{memory}");
    assert!(!SCRIPT.contains("gesture"));
    assert!(!SCRIPT.contains("userActivation"));
}

#[test]
fn clip_drops_control_characters_and_cuts_at_a_character() {
    assert_eq!(clip("  New\tmail\n ", 50), "New mail");
    assert_eq!(clip("héllo wörld", 5), "héllo");
    assert_eq!(clip("ab   cd", 4), "ab");
    assert_eq!(clip("\u{0}\u{7}", 10), "");
}

#[test]
fn a_notification_link_is_on_the_node_or_none() {
    let node = node();
    assert_eq!(
        node_link("/qapps/comms/Inbox", Some(&node)).unwrap().as_str(),
        "http://127.0.0.1:18080/qapps/comms/Inbox"
    );
    assert_eq!(
        node_link("http://127.0.0.1:18080/qapps/x?a=1", Some(&node))
            .unwrap()
            .as_str(),
        "http://127.0.0.1:18080/qapps/x?a=1"
    );
    assert!(node_link("https://example.com/qapps", Some(&node)).is_none());
    assert!(node_link("http://127.0.0.1:18081/qapps", Some(&node)).is_none());
    assert!(node_link("javascript:alert(1)", Some(&node)).is_none());
    assert!(node_link("//example.com/x", Some(&node)).is_none());
    assert!(node_link("/qapps", None).is_none());
    assert!(node_link(&format!("/{}", "a".repeat(URL_MAX)), Some(&node)).is_none());
}

#[test]
fn only_web_and_call_and_mail_links_off_the_node_open_outside() {
    let node = node();
    for ok in [
        "https://example.com/a?b=c",
        "http://example.com",
        "mailto:a@example.com",
        "tel:+15551234",
        "sip:a@example.com",
    ] {
        assert!(external_url(ok, Some(&node)).is_ok(), "{ok}");
    }
    for refused in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,x",
        "x-apple.systempreferences:com.apple.preference",
        "ftp://example.com/",
        "smb://server/share",
        "http://127.0.0.1:18080/qapps",
        "not a url",
        "",
    ] {
        assert!(external_url(refused, Some(&node)).is_err(), "{refused}");
    }
    assert!(external_url("http://127.0.0.1:18080/qapps", None).is_ok());
    assert!(external_url(&format!("https://example.com/{}", "a".repeat(URL_MAX)), Some(&node)).is_err());
}

#[test]
fn downloads_come_from_the_node_or_the_page() {
    let node = node();
    let allowed = |url: &str| download_allowed(&Url::parse(url).unwrap(), Some(&node));
    assert!(allowed("http://127.0.0.1:18080/fop/apps/x.pdf"));
    assert!(allowed(
        "blob:http://127.0.0.1:18080/0c5f4b9e-1c1d-4d6a-9a43-4c1a8f1b2f00"
    ));
    assert!(allowed("data:text/csv,a,b"));
    assert!(!allowed("blob:http://127.0.0.1:18081/0c5f4b9e"));
    assert!(!allowed("https://example.com/x.zip"));
    assert!(!allowed("file:///tmp/x"));
    assert!(!download_allowed(
        &Url::parse("http://127.0.0.1:18080/x").unwrap(),
        None
    ));
}

#[test]
fn the_total_counts_whole_numbers_above_zero() {
    let counts: HashMap<String, f64> = [
        ("chat", 3.0),
        ("mail", 2.7),
        ("calls", -1.0),
        ("todo", f64::NAN),
        ("x", f64::INFINITY),
        ("y", 0.5),
    ]
    .into_iter()
    .map(|(key, count)| (key.to_string(), count))
    .collect();
    assert_eq!(count_total(&counts), 5);
    assert_eq!(count_total(&HashMap::new()), 0);
    let huge: HashMap<String, f64> = [("a".to_string(), 1e30), ("b".to_string(), 1e30)].into_iter().collect();
    assert_eq!(count_total(&huge), u64::MAX);
}

#[test]
fn the_tray_shows_the_total_and_presence() {
    assert_eq!(badge(0), None);
    assert_eq!(badge(7).as_deref(), Some("7"));
    assert_eq!(badge(100).as_deref(), Some("99+"));
    assert_eq!(tooltip(0, None), "MR Moqui");
    assert_eq!(tooltip(3, None), "MR Moqui · 3 new");
    assert_eq!(tooltip(3, presence_label("dnd")), "MR Moqui · Do not disturb · 3 new");
    assert_eq!(tooltip(0, presence_label("away")), "MR Moqui · Away");
    assert_eq!(presence_label("invisible"), None);
    assert_eq!(presence_label("<b>"), None);
}

#[test]
fn the_capability_resolves_against_the_built_acl_to_the_bridge_commands_only() {
    use std::collections::BTreeMap;
    use tauri::ipc::RuntimeCapability;
    use tauri::utils::acl::capability::CapabilityFile;
    use tauri::utils::acl::manifest::Manifest;
    use tauri::utils::acl::resolved::Resolved;
    use tauri::utils::platform::Target;

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/gen/schemas/acl-manifests.json");
    let acl: BTreeMap<String, Manifest> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let CapabilityFile::Capability(capability) = capability("http://127.0.0.1:18080").build() else {
        panic!("one capability");
    };
    let resolved = Resolved::resolve(
        &acl,
        [(capability.identifier.clone(), capability)].into(),
        Target::current(),
    )
    .unwrap();
    assert!(resolved.has_app_acl);
    let mut commands: Vec<&str> = resolved.allowed_commands.keys().map(String::as_str).collect();
    commands.sort_unstable();
    assert_eq!(
        commands,
        [
            "call_state",
            "call_status",
            "capture_choose",
            "capture_ink",
            "capture_overlay",
            "capture_overlay_close",
            "capture_page",
            "capture_sources",
            "desktop_print",
            "node_setup_secret",
            "notify",
            "notify_clear",
            "open_external",
            "plugin:notification|is_permission_granted",
            "secure_screen",
            "set_counts",
            "set_presence"
        ]
    );
    assert!(resolved.denied_commands.is_empty());
}

/// A page of the node in a tab has the commands about itself, and none of what there is one of (the notifications, the
/// counts, the presence, the calls) nor the setup secret, which are Home's; the sockets come with the node in process.
#[test]
fn a_page_in_a_tab_resolves_to_the_commands_about_itself() {
    use std::collections::BTreeMap;
    use tauri::utils::acl::manifest::Manifest;
    use tauri::utils::acl::resolved::Resolved;
    use tauri::utils::platform::Target;
    use tauri::{ipc::RuntimeCapability, utils::acl::capability::CapabilityFile};

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/gen/schemas/acl-manifests.json");
    let acl: BTreeMap<String, Manifest> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let own = [
        "capture_choose",
        "capture_ink",
        "capture_overlay",
        "capture_overlay_close",
        "capture_page",
        "capture_sources",
        "desktop_print",
        "open_external",
        "open_in_shell",
        "plugin:notification|is_permission_granted",
        "secure_screen",
    ];
    for (origin, sockets) in [
        ("http://127.0.0.1:18080", &[][..]),
        (
            crate::node::scheme::NODE_ORIGIN,
            &["socket_close", "socket_open", "socket_send"][..],
        ),
    ] {
        let CapabilityFile::Capability(capability) = crate::pages::capability(origin).build() else {
            panic!("one capability");
        };
        let resolved = Resolved::resolve(
            &acl,
            [(capability.identifier.clone(), capability)].into(),
            Target::current(),
        )
        .unwrap();
        let mut commands: Vec<&str> = resolved.allowed_commands.keys().map(String::as_str).collect();
        commands.sort_unstable();
        let mut wanted = [&own[..], sockets].concat();
        wanted.sort_unstable();
        assert_eq!(commands, wanted, "{origin}");
    }
}

/// Two pages of a window may each ask for its screen protection: it stays while either does.
#[test]
fn a_window_is_protected_while_one_of_its_pages_asks() {
    let mut secured = HashMap::new();
    hold(secured.entry("main".to_string()).or_default(), "viewOnce", true);
    hold(secured.entry("page-1".to_string()).or_default(), "viewOnce", true);
    hold(secured.entry("main".to_string()).or_default(), "viewOnce", false);
    assert!(!holds(&secured, "main"));
    assert!(holds(&secured, "page-1"), "one page's release is not another's");
    assert!(!holds(&secured, "page-2"));
}

/// The app's capabilities name webviews, not windows: Tauri grants a command when either label matches, so a child
/// webview in the main window or an app window (a web tab, `web-<n>`) gets none of their commands
/// (plans/archive/Autofill-Tools.md §3.2 rule 2).
#[test]
fn a_child_webview_of_an_app_window_resolves_to_no_command() {
    use std::collections::BTreeMap;
    use tauri::ipc::RuntimeCapability;
    use tauri::utils::acl::capability::{Capability, CapabilityFile};
    use tauri::utils::acl::manifest::Manifest;
    use tauri::utils::acl::resolved::Resolved;
    use tauri::utils::platform::Target;

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/gen/schemas/acl-manifests.json");
    let acl: BTreeMap<String, Manifest> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let one = |file: CapabilityFile| -> Capability {
        let CapabilityFile::Capability(capability) = file else {
            panic!("one capability");
        };
        capability
    };
    let splash = concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities/splash.json");
    let splash = one(std::fs::read_to_string(splash).unwrap().parse().unwrap());
    let mut capabilities = vec![
        ("main", one(capability("http://127.0.0.1:18080").build())),
        ("main", one(capability(crate::node::scheme::NODE_ORIGIN).build())),
        ("main", splash),
        (
            "page-3",
            one(crate::pages::capability("http://127.0.0.1:18080").build()),
        ),
        (
            "page-3",
            one(crate::pages::capability(crate::node::scheme::NODE_ORIGIN).build()),
        ),
    ];
    for (_, builder) in crate::client::windows::capabilities() {
        let capability = one(builder.build());
        let label = if capability.identifier == "client-shell" {
            "main"
        } else {
            "remote-3"
        };
        capabilities.push((label, capability));
    }
    for (label, capability) in capabilities {
        let identifier = capability.identifier.clone();
        assert!(capability.windows.is_empty(), "{identifier} names a window");
        let resolved = Resolved::resolve(&acl, [(identifier.clone(), capability)].into(), Target::current()).unwrap();
        assert!(!resolved.allowed_commands.is_empty(), "{identifier}");
        for (command, grants) in &resolved.allowed_commands {
            for grant in grants {
                assert!(grant.windows.is_empty(), "{identifier} {command} names a window");
                assert!(
                    grant.webviews.iter().any(|w| w.matches(label)),
                    "{identifier} {command} {label}"
                );
                for web in ["web-1", "web-main", "main-web-1"] {
                    assert!(
                        !grant.webviews.iter().any(|w| w.matches(web)),
                        "{identifier} {command} {web}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_camera_and_microphone_are_only_for_the_app_s_own_pages() {
    let node = Url::parse("http://127.0.0.1:43210/qapps").unwrap();
    let shell = Url::parse("http://moqui-shell.localhost/").unwrap();
    let at = |text: &str| Url::parse(text).unwrap();
    assert!(media_allowed(
        &at("http://127.0.0.1:43210/qapps/BasicComms/Call"),
        Some(&node),
        None
    ));
    assert!(!media_allowed(&at("http://127.0.0.1:43211/"), Some(&node), None));
    assert!(!media_allowed(&at("https://example.com/"), Some(&node), Some(&shell)));
    assert!(media_allowed(
        &at("http://moqui-shell.localhost/chat"),
        Some(&node),
        Some(&shell)
    ));
    assert!(
        !media_allowed(&at("http://moqui-shell.localhost/chat"), Some(&node), None),
        "not a client"
    );
    assert!(!media_allowed(&at("data:text/html,x"), Some(&node), Some(&shell)));
    assert!(
        !media_allowed(&at("http://127.0.0.1:43210/"), None, None),
        "no node yet"
    );
    // a client of a server: its node is the app windows' origin, and the shell's calls (Calls/Call, bundled) have them too
    let app = crate::client::app_origin();
    let client_shell = crate::client::shell_origin();
    for page in [
        "http://moqui-shell.localhost/",
        "http://moqui-app.localhost/qapps/BasicComms/Calls/Call?callSessionId=C1",
    ] {
        assert!(media_allowed(&at(page), Some(&app), Some(&client_shell)), "{page}");
    }
    assert!(!media_allowed(
        &at("http://moqui-other.localhost/"),
        Some(&app),
        Some(&client_shell)
    ));
    assert!(!media_allowed(
        &at("https://moqui-shell.localhost/"),
        Some(&app),
        Some(&client_shell)
    ));
}

#[test]
fn a_comms_root_is_an_app_path_only() {
    assert!(comms_root_valid("/qapps/Comms"));
    assert!(comms_root_valid("/qapps/BasicComms"));
    assert!(comms_root_valid("/qapps/my-apps/Comms_2"));
    for bad in [
        "",
        "/qapps/",
        "/apps/Comms",
        "https://example.com/qapps/x",
        "/qapps/../x",
        "/qapps/a//b",
        "/qapps/a?b",
    ] {
        assert!(!comms_root_valid(bad), "{bad}");
    }
}

#[test]
fn the_main_window_is_told_whether_the_user_sees_it() {
    assert_eq!(focus_script(true), "window.__moquiWindowFocused = true;");
    assert_eq!(focus_script(false), "window.__moquiWindowFocused = false;");
    assert!(SCRIPT.contains("windowSeen: () =>") && SCRIPT.contains("window.__moquiWindowFocused"));
}

// plans/archive/Comms-Messaging.md §7.5: a room's tag of an account is one notification, replaced and removed by it; another
// account's room of the same id is another (a review finding)
#[test]
fn a_tag_is_one_notification_id_per_account() {
    let a = Some("chat.example.com-0123456789ab");
    let b = Some("chat.example.org-ba9876543210");
    let room = tag_id(a, Some("chat-100")).unwrap();
    assert_eq!(tag_id(a, Some(" chat-100 ")), Some(room));
    assert_ne!(tag_id(a, Some("chat-101")), Some(room));
    assert_ne!(tag_id(b, Some("chat-100")), Some(room));
    assert!(room >= 1000);
    assert_eq!(tag_id(a, Some("")), None);
    assert_eq!(tag_id(None, None), None);
    // a node's pages (configurations 1 and 2) may clear their notifications too
    assert!(PERMISSIONS.contains(&"allow-notify-clear"));
    // with the message a room was read up to (the phone keeps a newer message's; the desktop takes it too)
    assert!(SCRIPT.contains("notifyClear: (tag, upTo) => invoke(\"notify_clear\", { tag: String(tag || \"\"), upTo:"));
}

/// SEC-CLI-117: a window's screen protection is held while any reason holds it, and let go when the last one goes.
#[test]
fn the_screen_protection_is_held_while_any_reason_holds_it() {
    let mut reasons = std::collections::BTreeSet::new();
    assert!(hold(&mut reasons, "viewOnce", true));
    assert!(hold(&mut reasons, "room:R1", true));
    assert!(hold(&mut reasons, "viewOnce", false), "the room still holds it");
    assert!(!hold(&mut reasons, "room:R1", false));
    assert!(!hold(&mut reasons, "room:R1", false), "letting go twice is no error");
}

/// A picture of the page for Assist is of a place in it, or of all that shows: what is no such place is refused, not sent on.
#[test]
fn a_picture_of_the_page_takes_a_place_in_it() {
    use serde_json::json;
    assert_eq!(
        super::page_clip(&json!({ "x": 10.5, "y": 0, "width": 300, "height": 200, "scale": 9 })),
        Some(json!({ "x": 10.5, "y": 0.0, "width": 300.0, "height": 200.0, "scale": 1 }))
    );
    for bad in [
        json!({ "x": 0, "y": 0, "width": 0, "height": 10 }),
        json!({ "x": -1, "y": 0, "width": 10, "height": 10 }),
        json!({ "x": 0, "y": 0, "width": 99999, "height": 10 }),
        json!({ "x": "0", "y": 0, "width": 10, "height": 10 }),
        json!([]),
    ] {
        assert_eq!(super::page_clip(&bad), None, "{bad}");
    }
}
