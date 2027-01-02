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

//! The web tabs' rules (plans/archive/Autofill-Tools.md §3.1 to §3.3), one test per rule of §3.2 where it is the host's:
//! the app's origins out of reach, where a tab goes, what an address is, the profile's folder, the window's layout,
//! what is kept on the computer, and the chrome's commands its webview's alone (a web tab's label in none).

use std::collections::BTreeMap;

use serde_json::json;
use tauri::ipc::RuntimeCapability;
use tauri::utils::acl::capability::CapabilityFile;
use tauri::utils::acl::manifest::Manifest;
use tauri::utils::acl::resolved::Resolved;
use tauri::utils::platform::Target;
use tauri::Url;

use super::guard::{address, profile_dir, request_allowed, tab_goes, TabGoes};
use super::*;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

/// §3.2 rule 3: a web tab reaches none of the app's origins, and not the node's loopback port, by any request.
#[test]
fn a_web_tab_reaches_none_of_the_app_s_origins() {
    let node = [18080, 8443];
    for (text, allowed) in [
        ("https://example.com/a?b#c", true),
        ("http://example.com/", true),
        ("wss://example.com/socket", true),
        ("data:text/plain,hi", true),
        ("blob:https://example.com/0c5f", true),
        ("about:blank", true),
        ("http://localhost:3000/", true),
        ("http://127.0.0.1:5173/", true),
        // the app's own names
        ("http://moqui-node.localhost/qapps", false),
        ("http://moqui-shell.localhost/", false),
        ("http://moqui-app.localhost/apps", false),
        ("http://tauri.localhost/chrome.html", false),
        ("http://MOQUI-NODE.LOCALHOST./qapps", false),
        ("ws://moqui-app.localhost/notws", false),
        // the node's loopback port on any loopback name or address
        ("http://127.0.0.1:18080/qapps", false),
        ("http://localhost:18080/rest/login", false),
        ("ws://127.0.0.1:18080/notws", false),
        ("http://127.0.0.2:18080/", false),
        ("http://[::1]:18080/", false),
        ("https://localhost:8443/qapps", false),
        ("http://[::ffff:127.0.0.1]:18080/", false),
        ("http://0.0.0.0:18080/", false),
        ("http://[::]:18080/", false),
        // the same port of another computer
        ("https://shop.example:8443/", true),
        ("http://192.168.1.10:18080/", true),
        // other schemes
        ("file:///etc/passwd", false),
        ("chrome://settings", false),
        ("devtools://devtools/inspector.html", false),
        ("about:settings", false),
    ] {
        assert_eq!(request_allowed(&url(text), &node), allowed, "{text}");
    }
    // the node in process with no listener on: loopback is the developer's own
    assert!(request_allowed(&url("http://127.0.0.1:18080/"), &[]));
}

/// A tab's main frame goes to the web; mail, phone and SIP links go to the app; anything else nowhere.
#[test]
fn a_tab_goes_to_the_web_and_hands_mail_and_phone_links_to_the_app() {
    for (text, goes) in [
        ("https://example.com/", TabGoes::Here),
        ("about:blank", TabGoes::Here),
        ("mailto:ann@example.com", TabGoes::App),
        ("tel:+15551234", TabGoes::App),
        ("sip:ann@example.com", TabGoes::App),
        ("http://moqui-node.localhost/qapps", TabGoes::Nowhere),
        ("http://127.0.0.1:18080/qapps", TabGoes::Nowhere),
        ("file:///tmp/a.html", TabGoes::Nowhere),
        ("javascript:alert(1)", TabGoes::Nowhere),
        ("data:text/html,<p>x</p>", TabGoes::Nowhere),
    ] {
        assert_eq!(tab_goes(&url(text), &[18080]), goes, "{text}");
    }
}

/// What the address line takes: an address, never a search sent somewhere.
#[test]
fn an_address_is_a_url_or_a_host_never_a_search() {
    for (text, want) in [
        ("example.com", Some("https://example.com/")),
        ("  example.com/a?b=1  ", Some("https://example.com/a?b=1")),
        ("https://example.com/x", Some("https://example.com/x")),
        ("HTTP://Example.com", Some("http://example.com/")),
        ("localhost:3000", Some("http://localhost:3000/")),
        ("127.0.0.1:8080/app", Some("http://127.0.0.1:8080/app")),
        ("sub.example.co.uk:8443", Some("https://sub.example.co.uk:8443/")),
        ("how to bake bread", None),
        ("bread", None),
        ("", None),
        ("javascript:alert(1)", None),
        ("file:///etc/passwd", None),
        ("ftp://example.com", None),
        ("about:blank", None),
    ] {
        assert_eq!(
            address(text).map(|url| url.to_string()),
            want.map(str::to_string),
            "{text}"
        );
    }
}

/// §3.2 rule 1 and §9 item 4: a web profile's folder is a direct child of the runtime's cache folder.
#[test]
fn a_web_profile_is_a_folder_of_its_own_beside_the_app_s() {
    assert_eq!(profile_dir("node"), "web-node");
    assert_eq!(profile_dir("100042"), "web-100042");
    for id in ["../x", "a/b", "a\\b", "ann@example.com", ""] {
        let dir = profile_dir(id);
        assert!(
            dir.starts_with("web-") && !dir.contains(['/', '\\', '.', '@']),
            "{id}: {dir}"
        );
    }
}

/// The strip is always there, the address line only over a website (§3.3); Home is covered by the tab in front, never
/// hidden, or a column beside a website when asked and there is room; the chrome over the window for its menu, the page
/// hidden under it.
#[test]
fn a_window_lays_out_the_strip_home_and_the_tab_in_front() {
    let area = |x: f64, y: f64, width: f64, height: f64| Area { x, y, width, height };
    let window = area(0.0, 0.0, 1200.0, 800.0);
    let under = |top: f64| area(0.0, top, 1200.0, 800.0 - top);
    for (front, panel, top) in [
        (None, false, STRIP_HEIGHT),
        (None, true, STRIP_HEIGHT),
        (Some(Kind::Page), false, STRIP_HEIGHT),
        // the side panel is a website's: a page of the app has the window
        (Some(Kind::Page), true, STRIP_HEIGHT),
        (Some(Kind::Web), false, CHROME_HEIGHT),
    ] {
        let placed = layout(1200.0, 800.0, front, panel, false);
        assert_eq!(placed.chrome, area(0.0, 0.0, 1200.0, top), "{front:?} {panel}");
        assert_eq!(placed.app, under(top), "{front:?} {panel}");
        assert_eq!(placed.page, front.map(|_| under(top)), "{front:?} {panel}");
        assert!(!placed.column, "{front:?} {panel}");
    }
    let column = layout(1200.0, 800.0, Some(Kind::Web), true, false);
    assert!(column.column);
    assert_eq!(
        column.app,
        area(800.0, CHROME_HEIGHT, PANEL_WIDTH, 800.0 - CHROME_HEIGHT)
    );
    assert_eq!(
        column.page,
        Some(area(0.0, CHROME_HEIGHT, 800.0, 800.0 - CHROME_HEIGHT))
    );
    // no room for the column: the page takes the window
    let narrow = layout(PANEL_WIDTH + PAGE_MIN_WIDTH - 1.0, 600.0, Some(Kind::Web), true, false);
    assert!(!narrow.column);
    assert_eq!(narrow.page.unwrap().width, PANEL_WIDTH + PAGE_MIN_WIDTH - 1.0);
    // the menu: the chrome over the window, the page hidden, Home where it was
    let menu = layout(1200.0, 800.0, Some(Kind::Web), true, true);
    assert_eq!((menu.chrome, menu.page, menu.app), (window, None, column.app));
    let menu = layout(1200.0, 800.0, None, false, true);
    assert_eq!((menu.chrome, menu.page, menu.app), (window, None, under(STRIP_HEIGHT)));
}

/// A new tab of `window`, in front.
fn add(windows: &mut Windows, window: &str, kind: Kind) -> u32 {
    let id = windows.next_id();
    let tabs = windows.of_mut(window);
    tabs.front = Some(id);
    tabs.tabs.push(Tab {
        id,
        kind,
        label: format!("{kind:?}-{id}"),
        url: String::new(),
        title: String::new(),
        private: false,
        profile: "node".to_string(),
        loading: false,
        failed: None,
        zoom: 1.0,
        refused: Vec::new(),
        find: None,
    });
    id
}

/// Each window has its own tabs and its own one in front; an id is one tab's in the whole app. A tab that closes in
/// front leaves its place to the one before it, else the next, else Home.
#[test]
fn the_tabs_of_two_windows_stay_apart() {
    let mut windows = Windows::default();
    let first = add(&mut windows, MAIN, Kind::Page);
    let other = add(&mut windows, "win-1", Kind::Web);
    let second = add(&mut windows, MAIN, Kind::Web);
    let third = add(&mut windows, MAIN, Kind::Page);
    assert_eq!(windows.all().count(), 4);
    assert_eq!(windows.window_of(other).as_deref(), Some("win-1"));
    assert_eq!(windows.window_of(third).as_deref(), Some(MAIN));
    assert_eq!(windows.window_of(99), None);
    assert_eq!(windows.of("win-1").and_then(Tabs::in_front).unwrap().id, other);

    windows.of_mut(MAIN).remove(other);
    assert_eq!(
        windows.all().count(),
        4,
        "another window's tab is not this one's to close"
    );
    windows.of_mut(MAIN).remove(third);
    assert_eq!(windows.of(MAIN).unwrap().front, Some(second));
    windows.of_mut(MAIN).remove(first);
    assert_eq!(
        windows.of(MAIN).unwrap().front,
        Some(second),
        "one that was not in front"
    );
    windows.of_mut(MAIN).remove(second);
    assert_eq!(windows.of(MAIN).unwrap().front, None, "Home");
    assert_eq!(windows.of("win-1").unwrap().front, Some(other));

    // a tab moved to a new window: in front there, and gone here; a window's only tab stays where it is
    let mut windows = Windows::default();
    assert!(!windows.movable(MAIN), "Home stays in the main window");
    let first = add(&mut windows, MAIN, Kind::Page);
    let second = add(&mut windows, MAIN, Kind::Web);
    assert!(windows.transfer(second, "win-2"));
    assert_eq!(windows.window_of(second).as_deref(), Some("win-2"));
    assert_eq!(windows.of("win-2").and_then(Tabs::in_front).unwrap().id, second);
    assert_eq!(windows.of(MAIN).and_then(Tabs::in_front).unwrap().id, first);
    assert!(!windows.movable("win-2") && !windows.transfer(second, "win-3"));
    assert!(windows.transfer(first, "win-3") && windows.of(MAIN).unwrap().front.is_none());
    assert!(!windows.transfer(99, "win-3"));
}

/// A tab dragged to a place, and the tab in front moved by a key: at an end it stays, and Home has no place to go.
#[test]
fn a_tab_moves_among_its_window_s_tabs() {
    let mut windows = Windows::default();
    let ids: Vec<u32> = (0..3).map(|_| add(&mut windows, MAIN, Kind::Page)).collect();
    let order = |tabs: &Tabs| -> Vec<usize> {
        tabs.tabs
            .iter()
            .map(|tab| ids.iter().position(|id| *id == tab.id).unwrap())
            .collect()
    };
    let tabs = windows.of_mut(MAIN);
    for (id, to, wanted) in [
        (ids[0], 3, [1, 2, 0]),
        (ids[0], 0, [0, 1, 2]),
        (ids[0], 2, [1, 0, 2]),
        (ids[0], 1, [1, 0, 2]), // before itself
        (ids[0], 2, [1, 0, 2]), // and after
        (ids[1], 99, [0, 2, 1]),
        (99, 0, [0, 2, 1]),
    ] {
        tabs.place(id, to);
        assert_eq!(order(tabs), wanted, "{id} to {to}");
    }
    tabs.front = Some(ids[2]);
    for (next, wanted) in [
        (true, [0, 1, 2]),
        (true, [0, 1, 2]),
        (false, [0, 2, 1]),
        (false, [2, 0, 1]),
        (false, [2, 0, 1]),
    ] {
        tabs.shift(next);
        assert_eq!(order(tabs), wanted);
    }
    tabs.front = None;
    tabs.shift(true);
    assert_eq!(order(tabs), [2, 0, 1], "Home");
}

/// D8: the history keeps the newest first, at most its limit, a reload once; a bookmark toggles; the settings default
/// to links in the system browser and tabs available.
#[test]
fn what_the_tabs_keep_stays_small_and_on_the_computer() {
    let mut history = Vec::new();
    store::visited(&mut history, "https://a.example/", "A", 1);
    store::visited(&mut history, "https://b.example/", "B", 2);
    store::visited(&mut history, "https://b.example/", "B again", 3);
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[0],
        json!({ "url": "https://b.example/", "title": "B again", "at": 3 })
    );
    for at in 0..(store::HISTORY_MAX as u64 + 10) {
        store::visited(&mut history, &format!("https://x.example/{at}"), "", at);
    }
    assert_eq!(history.len(), store::HISTORY_MAX);
    let mut marks = Vec::new();
    assert!(store::toggled(&mut marks, "https://a.example/", "A"));
    assert!(store::toggled(&mut marks, "https://b.example/", "B"));
    assert!(!store::toggled(&mut marks, "https://a.example/", "A"));
    assert_eq!(marks, vec![json!({ "url": "https://b.example/", "title": "B" })]);

    let dir = std::env::temp_dir().join(format!(
        "moqui-browser-{}-{}",
        std::process::id(),
        moqui_client::vault::now_ms()
    ));
    assert_eq!(store::settings(&dir), store::Settings::default());
    assert!(!store::Settings::default().links_in_tabs && !store::Settings::default().websites);
    let off = store::Settings {
        links_in_tabs: true,
        websites: true,
        keys: store::Keys {
            fill: "Ctrl+Alt+P".to_string(),
            ..store::Keys::default()
        },
    };
    store::save_settings(&dir, &off);
    assert_eq!(store::settings(&dir), off);
    let mut waiting = Vec::new();
    for (tab, profile, address, title, at) in [
        ("web-1", "web-node", "https://a.example/", "a.example", 5),
        ("web-2", "web-client", "https://c.example/", "Gamma", 5),
        ("web-1", "web-node", "https://a.example/", "Alpha", 6),
        ("web-1", "web-node", "https://b.example/", "Beta", 7),
    ] {
        store::note_visit(
            &mut waiting,
            store::Visit {
                tab: tab.to_string(),
                profile: profile.to_string(),
                url: address.to_string(),
                title: title.to_string(),
                at,
            },
        );
    }
    assert_eq!(waiting.len(), 3, "a page's title is not a visit of its own");
    store::record_visits(&dir, waiting);
    assert_eq!(store::history(&dir, "web-node", "", 10).len(), 2);
    assert_eq!(store::history(&dir, "web-client", "", 10)[0]["title"], json!("Gamma"));
    assert_eq!(store::history(&dir, "web-node", "alp", 10).len(), 1);
    assert_eq!(store::history(&dir, "web-node", "", 1).len(), 1);
    assert!(
        store::history(&dir, "web-other", "", 10).is_empty(),
        "another profile's"
    );
    store::clear_history(&dir, "web-node");
    assert!(store::history(&dir, "web-node", "", 10).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Websites in tabs are the user's choice, off until then. Settings of before that choice give it to the people who used
/// website tabs, once, and to no one who had turned them off.
#[test]
fn websites_stay_on_for_the_people_who_used_them_only() {
    let page = json!([{ "url": "https://a.example/", "title": "A" }]);
    for (name, settings, kept, on) in [
        ("a new user", Value::Null, None, false),
        (
            "one who never opened a site",
            json!({ "linksInTabs": false, "tabsOff": false }),
            None,
            false,
        ),
        ("links in tabs", json!({ "linksInTabs": true }), None, true),
        ("a history", Value::Null, Some("history.json"), true),
        (
            "a bookmark",
            json!({ "linksInTabs": false }),
            Some("bookmarks.json"),
            true,
        ),
        (
            "turned off",
            json!({ "linksInTabs": true, "tabsOff": true }),
            Some("history.json"),
            false,
        ),
        (
            "chosen already",
            json!({ "websites": false, "linksInTabs": true }),
            Some("history.json"),
            false,
        ),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "moqui-websites-{}-{}",
            std::process::id(),
            name.replace(' ', "-")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("web-node")).unwrap();
        if !settings.is_null() {
            std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
        }
        std::fs::write(dir.join("web-node").join("history.json"), "[]").unwrap();
        if let Some(file) = kept {
            std::fs::write(dir.join("web-node").join(file), page.to_string()).unwrap();
        }
        store::migrate(&dir);
        let after = store::settings(&dir);
        assert_eq!(after.websites, on, "{name}");
        assert_eq!(after.links_in_tabs, settings["linksInTabs"] == json!(true), "{name}");
        // once: what they choose later stays, whatever they browsed
        store::save_settings(
            &dir,
            &store::Settings {
                websites: false,
                ..after
            },
        );
        store::migrate(&dir);
        assert!(!store::settings(&dir).websites, "{name}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// §3.2 rule 2 and D2: the chrome's commands are its webview's alone; a web tab's label resolves to none of the app's
/// own pages' capabilities.
#[test]
fn the_chrome_s_commands_are_its_own_and_a_web_tab_has_none() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/gen/schemas/acl-manifests.json");
    let acl: BTreeMap<String, Manifest> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut capabilities = BTreeMap::new();
    for builder in [
        chrome::capability(),
        crate::tools::viewer::capability(),
        crate::tools::call::capability(),
    ] {
        let CapabilityFile::Capability(capability) = builder.build() else {
            panic!("one capability");
        };
        assert!(capability.windows.is_empty(), "{}", capability.identifier);
        capabilities.insert(capability.identifier.clone(), capability);
    }
    let resolved = Resolved::resolve(&acl, capabilities, Target::current()).unwrap();
    let mut chrome_commands: Vec<&str> = resolved
        .allowed_commands
        .iter()
        .filter(|(_, grants)| {
            grants
                .iter()
                .any(|grant| grant.webviews.iter().any(|w| w.matches(&chrome::label_in(MAIN))))
        })
        .map(|(command, _)| command.as_str())
        .collect();
    chrome_commands.sort_unstable();
    let mut expected: Vec<String> = chrome::PERMISSIONS
        .iter()
        .map(|permission| permission.trim_start_matches("allow-").replace('-', "_"))
        .collect();
    expected.sort_unstable();
    assert_eq!(chrome_commands, expected);
    // another window's chrome has the same ones
    for (command, grants) in &resolved.allowed_commands {
        let has = |label: &str| {
            grants
                .iter()
                .any(|grant| grant.webviews.iter().any(|w| w.matches(label)))
        };
        assert_eq!(
            has(&chrome::label_in(MAIN)),
            has(&chrome::label_in("win-2")),
            "{command}"
        );
    }
    // the app's own pages' commands reach no web tab, nor the main window's page (which has the bridge's)
    for grants in resolved.allowed_commands.values() {
        for grant in grants {
            for other in ["web-1", "web-12", "main", "page-1", "remote-1", "win-2"] {
                assert!(!grant.webviews.iter().any(|w| w.matches(other)), "{other}");
            }
        }
    }
}

/// The chrome stays on its own page; the app's page hears it is a column, and a count's tray tab, as data.
#[test]
fn the_chrome_stays_home_and_the_app_hears_its_column() {
    let base = url("http://tauri.localhost/");
    assert!(chrome::stays(&url("http://tauri.localhost/chrome.html"), &base));
    for other in [
        "http://tauri.localhost/index.html",
        "https://example.com/chrome.html",
        "http://moqui-node.localhost/chrome.html",
    ] {
        assert!(!chrome::stays(&url(other), &base), "{other}");
    }
    assert!(column_script(true).contains("column: true"));
    assert!(column_script(false).contains("column: false"));
    // a tab's key is data in the script, never code
    assert!(tray_script("chat\")+alert(1)//").contains(r#"tab: "chat\")+alert(1)//""#));
}

/// A command runs on the main thread when it is not async, inside CEF's message pump, where a getter of a webview or
/// a window (its URL, its focus, its size) waits on the thread that would answer it: the app hangs. Every command of
/// the tools and the browser checks its caller's URL or asks a window, so each is async.
#[test]
fn the_tools_and_browser_commands_run_off_the_main_thread() {
    let dir = env!("CARGO_MANIFEST_DIR");
    for file in ["src/browser/chrome.rs", "src/tools/viewer.rs", "src/tools/call.rs"] {
        let text = std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
        let mut commands = 0;
        for (at, _) in text.match_indices("#[tauri::command]") {
            commands += 1;
            let signature = text[at..].lines().nth(1).unwrap_or("");
            assert!(signature.contains("async fn"), "{file}: {signature}");
        }
        assert!(commands > 0, "{file}");
    }
}

/// §3.6: the frames come from Chromium's tree, main first; the frame filled is the focused one with fields, else the
/// one with a password; a site added to an item is its origin; the field a script focuses is data, never code.
#[test]
fn the_fill_reads_the_frames_picks_one_and_names_the_site() {
    let tree = json!({ "frameTree": {
        "frame": { "id": "top", "loaderId": "L1", "url": "https://shop.example/login" },
        "childFrames": [
            { "frame": { "id": "ads", "loaderId": "L2", "url": "https://ads.example/x" } },
            { "frame": { "id": "auth", "loaderId": "L3", "url": "https://auth.shop.example/frame" },
              "childFrames": [ { "frame": { "id": "deep", "loaderId": "L4", "url": "about:blank" } } ] }
        ] } });
    let read = fill::frames(&tree);
    let ids: Vec<&str> = read.iter().map(|frame| frame.id.as_str()).collect();
    assert_eq!(ids, ["top", "ads", "auth", "deep"]);
    assert_eq!(read[2].loader, "L3");

    let found = |user: bool, pass: bool, focused: bool| fill::Found {
        user,
        pass,
        otp: false,
        focused,
        tokens: Vec::new(),
        fresh: 0,
        origin: String::new(),
    };
    assert_eq!(fill::pick(&[]), None);
    assert_eq!(fill::pick(&[(0, found(false, false, true))]), None, "no field");
    assert_eq!(
        fill::pick(&[(0, found(true, false, false)), (2, found(true, true, false))]),
        Some(2),
        "the password's frame"
    );
    assert_eq!(
        fill::pick(&[(0, found(true, true, false)), (2, found(true, false, true))]),
        Some(2),
        "the focused frame"
    );
    assert_eq!(fill::pick(&[(3, found(true, false, false))]), Some(3));

    assert_eq!(
        fill::origin_of("https://Shop.Example:443/login?x=1"),
        Some("https://shop.example".to_string())
    );
    assert_eq!(
        fill::origin_of("http://192.168.1.1:8080/"),
        Some("http://192.168.1.1:8080".to_string())
    );
    assert_eq!(fill::origin_of("about:blank"), None);
    assert_eq!(fill::origin_of("file:///x.html"), None);

    // a frame is a site's when its document is, as Chromium says: not a sandboxed one, nor one of no address
    assert!(fill::own_origin(
        "https://auth.shop.example/frame",
        "https://auth.shop.example"
    ));
    assert!(fill::own_origin("http://192.168.1.1:8080/a", "http://192.168.1.1:8080"));
    for (address, origin) in [
        ("https://shop.example/user-content/1", "null"),
        ("https://shop.example/", ""),
        ("https://shop.example/", "https://auth.shop.example"),
        ("about:srcdoc", "https://shop.example"),
    ] {
        assert!(!fill::own_origin(address, origin), "{address} {origin}");
    }

    // the value and the field's name are JSON text in the script, and the field is found in the script that sets it
    let script = fill::put_script(fill::Field::Kept("pass"), "a \"quoted\" value");
    assert!(script.contains(r#"const field = () => f["pass"];"#), "{script}");
    assert!(script.contains(r#"const value = "a \"quoted\" value";"#), "{script}");
    // the find script keeps its fields in the isolated world and answers only what it found
    assert!(fill::FIND_SCRIPT.contains("window.__moquiFill = { user, pass, otp, named, fresh }"));
    assert!(!fill::FIND_SCRIPT.contains("value ="), "it reads no value of the page");
    assert!(fill::FIND_SCRIPT.contains(".filter(shown).filter(drawn)"));
}

/// §3.10: a link keeps the page's title (its marks escaped) and address; a page named is `SPACE/path`, else today's
/// note; the page handed to quick create is data in the script, never code.
#[test]
fn a_capture_names_its_page_and_hands_the_page_as_data() {
    assert_eq!(
        capture::link_markdown("A *bold* [title]", "https://example.com/a b"),
        "[A \\*bold\\* \\[title\\]](https://example.com/a%20b)\n"
    );
    assert_eq!(
        capture::link_markdown("", "https://example.com/"),
        "[https://example.com/](https://example.com/)\n"
    );
    assert_eq!(
        capture::link_markdown("<img src=x onerror=alert(1)>", "https://e.example/"),
        "[\\<img src=x onerror=alert(1)\\>](https://e.example/)\n"
    );
    for (text, want) in [
        ("", None),
        ("  ", None),
        ("NOTES", None),
        ("TEAM/Reading", Some(("TEAM", "Reading"))),
        ("/TEAM/Projects/Launch/", Some(("TEAM", "Projects/Launch"))),
        ("TEAM/", None),
    ] {
        assert_eq!(
            capture::destination(text),
            want.map(|(space, path)| (space.to_string(), path.to_string())),
            "{text}"
        );
    }
    for (name, what) in [
        ("selection", Some(capture::What::Selection)),
        ("article", Some(capture::What::Article)),
        ("link", Some(capture::What::Link)),
        ("page", None),
    ] {
        assert_eq!(capture::What::parse(name), what, "{name}");
    }
    let script = capture::context_script("https://e.example/", "\"); alert(1); (\"", &"x".repeat(9000), "task");
    assert!(script.contains(r#""title":"\"); alert(1); (\"""#), "{script}");
    assert!(script.matches('x').count() <= 4000 + 10);
    assert!(script.starts_with("window.dispatchEvent(new CustomEvent(\"moqui-page-context\""));
}

/// §3.8, D10: a form's tokens filled from an identity, a contact or a card, each only from its own type; a month with
/// its 0, a card's expiry as MM/YY; a select's option chosen by data, never by code.
#[test]
fn a_form_s_tokens_take_an_item_s_fields_of_its_type() {
    let person = |name: &str| -> Option<String> {
        match name {
            "fullName" => Some("Ada King Lovelace".to_string()),
            "email" => Some("ada@example.com".to_string()),
            "phone" => Some("+44 20 7946 0000".to_string()),
            "organization" => Some("Analytical".to_string()),
            "address1" => Some("12 St James's Square".to_string()),
            "address2" => Some("Flat 2".to_string()),
            "city" => Some("London".to_string()),
            "region" => None,
            "postalCode" => Some("SW1Y 4JH".to_string()),
            "country" => Some("GB".to_string()),
            _ => None,
        }
    };
    let card = |name: &str| -> Option<String> {
        match name {
            "cardholder" => Some("A K LOVELACE".to_string()),
            "brand" => Some("Visa".to_string()),
            "number" => Some("4111 1111 1111 1111".to_string()),
            "expMonth" => Some("3".to_string()),
            "expYear" => Some("2031".to_string()),
            "code" => Some("123".to_string()),
            _ => None,
        }
    };
    for (item_type, token, want) in [
        ("identity", "name", Some("Ada King Lovelace")),
        ("identity", "given-name", Some("Ada")),
        ("identity", "family-name", Some("King Lovelace")),
        ("contact", "email", Some("ada@example.com")),
        ("contact", "tel", Some("+44 20 7946 0000")),
        ("contact", "organization", Some("Analytical")),
        ("identity", "street-address", Some("12 St James's Square\nFlat 2")),
        ("identity", "address-line2", Some("Flat 2")),
        ("identity", "address-level2", Some("London")),
        ("identity", "address-level1", None),
        ("identity", "postal-code", Some("SW1Y 4JH")),
        ("identity", "country", Some("GB")),
        // a person's item fills no card field, nor a card a person's
        ("identity", "cc-number", None),
        ("card", "name", None),
        ("login", "email", None),
    ] {
        assert_eq!(
            fill::token_value(item_type, token, &person).as_deref(),
            want,
            "{item_type} {token}"
        );
    }
    for (token, want) in [
        ("cc-name", Some("A K LOVELACE")),
        ("cc-type", Some("Visa")),
        ("cc-number", Some("4111111111111111")),
        ("cc-exp-month", Some("03")),
        ("cc-exp-year", Some("2031")),
        ("cc-exp", Some("03/31")),
        ("cc-csc", Some("123")),
        ("email", None),
    ] {
        assert_eq!(fill::token_value("card", token, &card).as_deref(), want, "card {token}");
    }
    let script = fill::put_script(fill::Field::Named("country"), "GB");
    assert!(
        script.contains(r#"const value = "GB"; const field = () => f.named && f.named["country"];"#),
        "{script}"
    );
}

/// A fake of the server's REST that answers one body and keeps what it was asked.
struct FakeRest {
    answer: serde_json::Value,
    asked: std::sync::Mutex<Vec<(String, String, Option<serde_json::Value>)>>,
}

impl moqui_client::vault::host::VaultRest for FakeRest {
    fn send(
        &self,
        _method: &str,
        path: &str,
        _body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, moqui_client::vault::server::ServerError> {
        Err(moqui_client::vault::server::ServerError::Refused(format!(
            "no vault request {path} here"
        )))
    }

    fn send_rest(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, moqui_client::vault::server::ServerError> {
        self.asked
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.cloned()));
        Ok(self.answer.clone())
    }
}

/// §3.8, "Fill from a contact": the apps' records are asked of the server's fill sources by a POST (the search's words
/// out of the request line); a record fills by the vault's token table, its country by its code for `country` and by
/// its name for `country-name`, and no card field; the picker sees a label and a line of each, never its address.
#[test]
fn a_contact_of_the_apps_fills_by_the_same_tokens() {
    let mary = json!({ "partyId": "PC_MARY", "label": "Mary Doe · Elm Co", "fullName": "Mary Ann Doe", "organization": "Elm Co",
        "email": "mary@example.com", "phone": "+1 555 010-0161", "address1": "12 Elm Street", "address2": "#4",
        "city": "Springfield", "region": "IL", "postalCode": "62701", "country": "United States", "countryCode": "US",
        "sourceId": "commons.contacts", "isSelf": false });
    for (token, want) in [
        ("name", Some("Mary Ann Doe")),
        ("given-name", Some("Mary")),
        ("family-name", Some("Ann Doe")),
        ("organization", Some("Elm Co")),
        ("email", Some("mary@example.com")),
        ("tel", Some("+1 555 010-0161")),
        ("street-address", Some("12 Elm Street\n#4")),
        ("address-level2", Some("Springfield")),
        ("address-level1", Some("IL")),
        ("postal-code", Some("62701")),
        ("country", Some("US")),
        ("country-name", Some("United States")),
        ("cc-number", None),
        ("cc-name", None),
    ] {
        assert_eq!(fill::record_token_value(&mary, token).as_deref(), want, "{token}");
    }
    // a record with a country's name alone gives it to both
    let named = json!({ "partyId": "P", "country": "Canada", "fullName": "  " });
    assert_eq!(fill::record_token_value(&named, "country").as_deref(), Some("Canada"));
    assert_eq!(fill::record_token_value(&named, "name"), None);

    let rest = FakeRest {
        answer: json!({ "recordList": [
            { "partyId": null, "isSelf": true, "label": "Ada Self", "fullName": "Ada Self", "email": "ada@example.com" },
            mary,
            { "label": "no id, not the user's own" },
            "not a record"
        ] }),
        asked: std::sync::Mutex::new(Vec::new()),
    };
    let records = fill::fill_sources(&rest, &json!({ "text": "mary", "limit": 10 })).unwrap();
    assert_eq!(records.len(), 2);
    let asked = rest.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        vec![(
            "POST".to_string(),
            "moqui/fill/sources".to_string(),
            Some(json!({ "text": "mary", "limit": 10 }))
        )]
    );
    let rows: Vec<serde_json::Value> = records.iter().map(fill::contact_row).collect();
    assert_eq!(
        rows[0],
        json!({ "partyId": null, "self": true, "label": "Ada Self", "detail": "ada@example.com" })
    );
    assert_eq!(
        rows[1],
        json!({ "partyId": "PC_MARY", "self": false, "label": "Mary Doe · Elm Co",
                "detail": "mary@example.com · +1 555 010-0161 · Springfield" })
    );
    assert!(!rows[1].to_string().contains("Elm Street"));
}

/// §3.7: a code from a text is typed only as texts carry one, 4 to 8 digits; anything else the server might answer is
/// not offered.
#[test]
fn a_code_from_a_text_is_digits_only() {
    for code in ["4821", "663344", "12345678"] {
        assert!(super::fill::is_code(code), "{code}");
    }
    for not in ["", "123", "123456789", "12 34", "abcd", "1234\n", "١٢٣٤"] {
        assert!(!super::fill::is_code(not), "{not:?}");
    }
}

/// §3.4: a frame of another site keeps only its card fields from a scan: no sign-in, no code, no person's details.
#[test]
fn a_frame_of_another_site_is_read_for_a_card_alone() {
    let found = fill::Found {
        user: true,
        pass: true,
        otp: true,
        focused: true,
        origin: "https://pay.example".to_string(),
        tokens: vec![
            "email".to_string(),
            "cc-number".to_string(),
            "cc-exp".to_string(),
            "name".to_string(),
        ],
        fresh: 2,
    };
    let card = found.card_only();
    assert!(!card.user && !card.pass && !card.otp && card.fresh == 0 && card.focused);
    assert_eq!(card.tokens, ["cc-number", "cc-exp"]);
    assert!(card.card() && !card.profile());
}

/// §3.10: a share is the page's title, its address and the selection quoted; the images kept are those the page
/// loaded, found in every frame's resources; a text handed to Assist is cut at a character's end.
#[test]
fn a_share_and_the_page_s_images_and_text_are_what_the_page_has() {
    assert_eq!(
        capture::share_text("https://example.com/a", " A page ", "one\ntwo"),
        "A page\nhttps://example.com/a\n\n> one\n> two\n"
    );
    assert_eq!(
        capture::share_text("https://example.com/a", "", ""),
        "https://example.com/a"
    );
    let tree = json!({ "frame": { "id": "F1" }, "resources": [
            { "url": "https://example.com/a.png", "mimeType": "image/PNG" },
            { "url": "https://example.com/s.js", "mimeType": "text/javascript" } ],
        "childFrames": [{ "frame": { "id": "F2" }, "resources": [{ "url": "https://cdn.example/b.jpg", "mimeType": "image/jpeg" }] }] });
    assert_eq!(
        capture::resources(&tree),
        [
            (
                "F1".to_string(),
                "image/png".to_string(),
                "https://example.com/a.png".to_string()
            ),
            (
                "F1".to_string(),
                "text/javascript".to_string(),
                "https://example.com/s.js".to_string()
            ),
            (
                "F2".to_string(),
                "image/jpeg".to_string(),
                "https://cdn.example/b.jpg".to_string()
            ),
        ]
    );
    assert_eq!(capture::clip_bytes("ééé", 3), "é");
    assert_eq!(capture::clip_bytes("abc", 10), "abc");
    let script = capture::assist_script("https://example.com/", "T", "text");
    assert!(script.starts_with("window.dispatchEvent(new CustomEvent(\"moqui-assist-context\""));
}
