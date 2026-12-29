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

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

#[test]
fn each_window_stays_on_its_origin() {
    // a path the shell forwards is the server's page, never shown on the shell's origin
    assert_eq!(
        goes(
            &url("http://moqui-shell.localhost/apps/Comms/Chat/attachment?id=1"),
            SHELL_ORIGIN
        ),
        Goes::AppWindow
    );
    assert_eq!(
        on_app_origin(&url("http://moqui-shell.localhost/qapps/Comms?x=1")).as_str(),
        "http://moqui-app.localhost/qapps/Comms?x=1"
    );
    // the shell
    assert_eq!(
        goes(&url("http://moqui-shell.localhost/?signIn=1"), SHELL_ORIGIN),
        Goes::Here
    );
    assert_eq!(
        goes(&url("http://moqui-app.localhost/qapps/Comms/Chat"), SHELL_ORIGIN),
        Goes::AppWindow
    );
    assert_eq!(goes(&url("https://www.example.com/"), SHELL_ORIGIN), Goes::Outside);
    assert_eq!(goes(&url("mailto:a@example.com"), SHELL_ORIGIN), Goes::Outside);
    assert_eq!(goes(&url("file:///etc/passwd"), SHELL_ORIGIN), Goes::Nowhere);
    // an app window: the server's pages; never the shell, whose origin has the shell's commands
    assert_eq!(
        goes(&url("http://moqui-app.localhost/qapps/Comms/Chat"), APP_ORIGIN),
        Goes::Here
    );
    assert_eq!(goes(&url("http://moqui-shell.localhost/"), APP_ORIGIN), Goes::Nowhere);
    assert_eq!(
        goes(&url("https://accounts.example.org/oauth"), APP_ORIGIN),
        Goes::Outside
    );
    assert_eq!(goes(&url("about:blank"), APP_ORIGIN), Goes::Here);
    // a page's own blob (an inline answer) stays; another origin's, and a data: document, go nowhere (SEC-CLI-03)
    assert_eq!(
        goes(&url("blob:http://moqui-app.localhost/0c5f4b9e"), APP_ORIGIN),
        Goes::Here
    );
    assert_eq!(
        goes(&url("blob:https://evil.example.com/0c5f4b9e"), APP_ORIGIN),
        Goes::Nowhere
    );
    assert_eq!(goes(&url("data:text/html,<p>x</p>"), APP_ORIGIN), Goes::Nowhere);
    // a node's loopback port is the web to a client
    assert_eq!(goes(&url("http://127.0.0.1:8080/qapps"), SHELL_ORIGIN), Goes::Outside);
}

#[test]
fn an_app_window_has_the_outbox_but_none_of_the_shells_commands() {
    for permission in ["allow-outbox-add", "allow-draft-put", "allow-file-save"] {
        assert!(APP_PERMISSIONS.contains(&permission), "{permission}");
        assert!(SHELL_PERMISSIONS.contains(&permission), "{permission}");
    }
    // but the ask for its account's sign-in, which the shell shows and the person answers
    let of_the_shell: Vec<&str> = APP_PERMISSIONS
        .into_iter()
        .filter(|permission| permission.starts_with("allow-client-"))
        .collect();
    assert_eq!(of_the_shell, ["allow-client-require-sign-in"]);
    // what a shared sign-out would delete is the shell's to ask
    assert!(!APP_PERMISSIONS.contains(&"allow-outbox-unsent"));
}

/// V5: the vault the app runs natively is the app windows' (Commons › Vault, the lease dialog), not the shell's.
#[test]
fn the_native_vault_is_an_app_windows_command() {
    for permission in ["allow-vault-call", "allow-vault-memory"] {
        assert!(APP_PERMISSIONS.contains(&permission), "{permission}");
        assert!(!SHELL_PERMISSIONS.contains(&permission), "{permission}");
    }
}

/// plans/archive/Autofill-Tools.md §3.9: the call controls hear of the main window's call only; an app window rings and opens
/// its calls in the main window, so its server page tells the host of none.
#[test]
fn only_the_shell_tells_the_host_of_its_call() {
    for permission in crate::tools::call::PAGE_PERMISSIONS {
        assert!(SHELL_PERMISSIONS.contains(&permission), "{permission}");
        assert!(!APP_PERMISSIONS.contains(&permission), "{permission}");
    }
}

/// plans/archive/Maps-Offline.md §2.4: the offline map packages are the shell's, whose pages are the app's own code; an app
/// window's server page has none of their commands.
#[test]
fn the_map_packages_commands_are_the_shells_only() {
    for command in ["list", "download", "cancel", "delete", "status"] {
        let permission = format!("allow-packages-{command}");
        assert!(SHELL_PERMISSIONS.contains(&permission.as_str()), "{permission}");
        assert!(!APP_PERMISSIONS.contains(&permission.as_str()), "{permission}");
    }
}

/// plans/archive/Machine-Learning.md §2.10: speech on the device is the shell's, whose pages are the app's own code; an
/// app window's server page has none of its commands (a model download is the person's choice in the shell).
#[test]
fn the_speech_commands_are_the_shells_only() {
    for command in ["transcribe", "speak", "models"] {
        let permission = format!("allow-speech-{command}");
        assert!(SHELL_PERMISSIONS.contains(&permission.as_str()), "{permission}");
        assert!(!APP_PERMISSIONS.contains(&permission.as_str()), "{permission}");
    }
}

/// An account with one comms app.
fn of(comms_root: &str) -> [String; 1] {
    [comms_root.to_string()]
}

#[test]
fn the_comms_screens_the_shell_bundles_are_shown_there_and_the_rest_in_an_app_window() {
    for path in [
        "/qapps/BasicComms/Chat",
        "/qapps/BasicComms/Chat?chatRoomId=R1&eventSeq=4",
        "/qapps/BasicComms/Inbox",
        "/qapps/BasicComms/Inbox/Mail?thread=email:T1",
        "/qapps/BasicComms/Inbox/Compose?to=a%40example.com&subject=Hi",
        "/apps/BasicComms/Chat/",
        "/apps/BasicComms/Chat.qvue",
        "/apps/BasicComms/Inbox/Compose.qvt?mode=dock",
        "/qapps/BasicComms/Inbox/Mail.qjs",
        // a call (the call store's link, a notification's) and the Dialer (a tel: or sip: link): the shell's, which holds
        // the crypto device of an encrypted call
        "/qapps/BasicComms/Calls/Call?callSessionId=C1",
        "/apps/BasicComms/Calls/Call.qvue?callSessionId=C1",
        "/qapps/BasicComms/Calls/Dialer?number=1",
        // My devices: the shell's, which holds the account's crypto device
        "/qapps/BasicComms/Settings/Devices",
    ] {
        assert!(shown_in_shell(path, &of("/qapps/BasicComms")), "{path}");
    }
    // an app that mounts them under its own root (BOSS's Comms): there, not under BasicComms
    assert!(shown_in_shell("/qapps/Comms/Inbox/Compose?to=x", &of("/qapps/Comms")));
    assert!(shown_in_shell("/qapps/Comms/Chat", &of("/qapps/Comms/")));
    assert!(!shown_in_shell("/qapps/BasicComms/Chat", &of("/qapps/Comms")));
    assert!(shown_in_shell(
        "/qapps/Comms/Calls/Call?callSessionId=C1",
        &of("/qapps/Comms")
    ));
    for path in [
        "/qapps/BasicComms",
        // Calls' other screens: the server's pages, in an app window
        "/qapps/BasicComms/Calls",
        "/qapps/BasicComms/Calls/History",
        "/qapps/BasicComms/Calls/Voicemail",
        "/qapps/BasicComms/Calls/Recordings",
        // the other Settings, and My devices' own transitions
        "/qapps/BasicComms/Settings/Chat",
        "/qapps/BasicComms/Settings/Devices/devices",
        "/qapps/BasicComms/Calls/Call/callState?callSessionId=C1",
        "/qapps/BasicComms/Panel/Dialer",
        "/qapps/BasicComms/Inbox/MessageDetail?emailMessageId=1",
        "/qapps/BasicComms/Chat/attachment?chatAttachmentId=1",
        "/qapps/BasicComms/Settings",
        "/qapps/BasicCommsX/Chat",
        "/qapps/Other/Chat",
        "/BasicComms/Chat",
        "",
    ] {
        assert!(!shown_in_shell(path, &of("/qapps/BasicComms")), "{path}");
    }
    assert!(!shown_in_shell("/qapps/BasicComms/Chat", &of("")));
    // a person with several comms apps: a link under any of them, and under no other
    let several = ["/qapps/Comms".to_string(), "/qapps/HomeComms".to_string()];
    assert!(shown_in_shell("/qapps/HomeComms/Chat?chatRoomId=R1", &several));
    assert!(shown_in_shell("/qapps/Comms/Inbox/Mail", &several));
    assert!(!shown_in_shell("/qapps/BasicComms/Chat", &several));
}

#[test]
fn a_comms_screen_is_kept_for_the_shell_also_signed_out_and_the_rest_opens_in_an_app_window() {
    let compose = "/qapps/BasicComms/Inbox/Compose?to=a%40example.com";
    // signed in: kept and the shell poked to take it now
    assert_eq!(
        page_goes(compose, &of("/qapps/BasicComms"), true),
        PageGoes::Shell { poke: true }
    );
    // signed out (or no account): kept for the shell that mounts after the sign-in, not lost
    assert_eq!(
        page_goes(compose, &of("/qapps/BasicComms"), false),
        PageGoes::Shell { poke: false }
    );
    // a tel: link's Dialer and a ringing call's notification: the shell's too
    assert_eq!(
        page_goes(
            "/qapps/BasicComms/Calls/Dialer?number=1",
            &of("/qapps/BasicComms"),
            true
        ),
        PageGoes::Shell { poke: true }
    );
    assert_eq!(
        page_goes(
            "/qapps/BasicComms/Calls/Call?callSessionId=C1",
            &of("/qapps/BasicComms"),
            false
        ),
        PageGoes::Shell { poke: false }
    );
    assert_eq!(
        page_goes("/qapps/BasicComms/Calls/History", &of("/qapps/BasicComms"), true),
        PageGoes::AppWindow
    );
    assert_eq!(page_goes(compose, &of("/qapps/Comms"), true), PageGoes::AppWindow);
    assert_eq!(SHELL_POKE, "window.moquiShell && window.moquiShell.poke()");
}

#[test]
fn an_app_window_may_have_the_shell_show_a_comms_screen_of_its_own_current_account_only() {
    let room = "/qapps/Comms/Chat?chatRoomId=R1";
    assert_eq!(
        shell_path_for(room, &of("/qapps/Comms"), Some("a1"), Some("a1")),
        Ok(())
    );
    // the shell (no app window of an account), another account's window, or no account current: refused
    assert!(shell_path_for(room, &of("/qapps/Comms"), None, Some("a1")).is_err());
    let other = shell_path_for(room, &of("/qapps/Comms"), Some("a2"), Some("a1")).unwrap_err();
    assert!(other.contains("switch to it"), "{other}");
    assert!(shell_path_for(room, &of("/qapps/Comms"), Some("a1"), None).is_err());
    // an encrypted call of the window's (m-call's Open in the app's Calls)
    assert_eq!(
        shell_path_for(
            "/qapps/Comms/Calls/Call?callSessionId=C1",
            &of("/qapps/Comms"),
            Some("a1"),
            Some("a1")
        ),
        Ok(())
    );
    // not a screen the shell shows, or under another comms app than the window's account's
    assert!(shell_path_for("/qapps/Comms/Settings", &of("/qapps/Comms"), Some("a1"), Some("a1")).is_err());
    assert!(shell_path_for("/qapps/system/Users", &of("/qapps/Comms"), Some("a1"), Some("a1")).is_err());
    assert!(shell_path_for("/qapps/BasicComms/Chat", &of("/qapps/Comms"), Some("a1"), Some("a1")).is_err());
    assert!(shell_path_for(
        "https://elsewhere.example.com/qapps/Comms/Chat",
        &of("/qapps/Comms"),
        Some("a1"),
        Some("a1")
    )
    .is_err());
}

#[test]
fn only_app_windows_open_a_screen_in_the_shell_and_leave_it_the_crypto_device() {
    assert!(APP_PERMISSIONS.contains(&"allow-desktop-print"));
    assert!(!SHELL_PERMISSIONS.contains(&"allow-desktop-print"));
    assert!(APP_PERMISSIONS.contains(&"allow-open-in-shell"));
    assert!(!SHELL_PERMISSIONS.contains(&"allow-open-in-shell"));
    let script = app_window_script("a1", &["gone".to_string()]).unwrap();
    assert!(script.starts_with("window.__moquiStorageScope = \"a1\";\nwindow.__moquiClearScopes = [\"gone\"];\nwindow.__moquiCryptoInShell = true;\n"));
    assert!(script.ends_with(crate::bridge::SCRIPT));
    let shell = shell_script("MR Moqui desktop on \"desk\"");
    assert!(shell.starts_with("window.__moquiDeviceName = \"MR Moqui desktop on \\\"desk\\\"\";\n"));
    assert!(!shell.contains("__moquiCryptoInShell = true"));
}

/// SEC-CLI-81: each account's app windows have a browser profile of their own, a folder directly under Chromium's
/// (Chromium makes no profile in a nested one: plans/archive/Autofill-Tools.md §9 item 4) named by the account id; at a start
/// the profiles of accounts no longer here go, their web tabs' profiles and browsing with them, and the old nested
/// folder; the others, the node's, and anything that is not a folder, stay.
#[test]
fn each_accounts_app_windows_have_a_browser_profile_of_their_own() {
    assert_eq!(
        profile_dir("host.example-0123456789ab"),
        PathBuf::from("account-host.example-0123456789ab")
    );
    assert!(profile_dir("..-0123456789ab").is_relative());
    assert_eq!(profile_dir("..-0123456789ab").components().count(), 1);
    let source = include_str!("windows.rs");
    let open = source.find("pub(crate) fn open_remote(").expect("open_remote");
    assert!(
        source[open..].contains(".data_directory(profile_dir(&account.id))"),
        "an app window opens in the shared profile"
    );

    let root = std::env::temp_dir().join(format!("moqui-desktop-profiles-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    assert!(old_profiles(&root, &[]).is_empty(), "no folder yet");
    let (kept_id, gone_id) = ("kept.example-aaaaaaaaaaaa", "gone.example-bbbbbbbbbbbb");
    for dir in [
        profile_dir(kept_id),
        profile_dir(gone_id),
        PathBuf::from(crate::browser::guard::profile_dir(kept_id)),
        PathBuf::from(crate::browser::guard::profile_dir(gone_id)),
        PathBuf::from("web-node"),
        PathBuf::from("accounts/old-cccccccccccc"),
        PathBuf::from("Default"),
    ] {
        std::fs::create_dir_all(root.join(dir).join("Local Storage")).unwrap();
    }
    std::fs::write(root.join("account-a-file"), b"not a profile").unwrap();
    let kept = vec![kept_id.to_string()];
    assert_eq!(
        old_profiles(&root, &kept),
        vec![
            root.join(profile_dir(gone_id)),
            root.join("accounts"),
            root.join(crate::browser::guard::profile_dir(gone_id)),
        ]
    );
    // the web tabs' history, bookmarks and site answers of a removed account; the node's stay
    let browsing = root.join("browser");
    for dir in [kept_id, gone_id, "node"] {
        std::fs::create_dir_all(browsing.join(dir)).unwrap();
    }
    std::fs::write(browsing.join("settings.json"), b"{}").unwrap();
    assert_eq!(old_browser_folders(&browsing, &kept), vec![browsing.join(gone_id)]);
    let _ = std::fs::remove_dir_all(&root);
}

/// SEC-CLI-07: the shell's commands are taken from the main window only with the nonce of the shell page's current
/// load: the window hands it over as the load finishes and takes it away as the next begins, the shell's host checks
/// it, and the bridge sends every shell command (`client_*`) with it.
#[test]
fn the_shells_commands_carry_the_nonce_of_its_current_load() {
    let source = include_str!("windows.rs");
    let shell = &source[source.find("pub(crate) fn shell_window(").expect("shell_window")..];
    let shell = &shell[..shell.find("\n}\n").expect("shell_window's end")];
    assert!(
        shell.contains("load.started(payload.url())"),
        "a load's start keeps the last nonce"
    );
    assert!(
        shell.contains("load.finished(payload.url())") && shell.contains("window.eval(nonce_script(&nonce))"),
        "the shell's page is not handed its load's nonce"
    );
    let check = &source[source.find("fn is_shell_page(").expect("is_shell_page")..];
    assert!(
        check[..check.find("\n    }\n").unwrap()].contains("self.load.is_shell(webview.url().ok().as_ref(), nonce)"),
        "the desktop's shell host does not check the nonce"
    );
    let bridge = include_str!("../bridge.js");
    let unchecked: Vec<&str> = bridge
        .match_indices("\"client_")
        // the ask for a sign-in is the app windows' too, and is made for each by the way it sends (below)
        .filter(|(at, _)| {
            !bridge[..*at].ends_with("shellAsk(") && !bridge[*at..].starts_with("\"client_require_sign_in\"")
        })
        .map(|(at, _)| &bridge[at..at + bridge[at..].find(',').unwrap_or(20).min(40)])
        .collect();
    assert!(unchecked.is_empty(), "shell commands sent with no nonce: {unchecked:?}");
    assert!(bridge.matches("shellAsk(\"client_").count() >= 12);
    let (windows, shell) = bridge
        .rsplit_once("window.moquiDesktop = Object.freeze(Object.assign({}, pageCommands")
        .unwrap();
    assert!(shell.contains("requireSignIn: signInAsk(shellAsk)"));
    assert!(windows.contains("requireSignIn: signInAsk(ask)") && !windows.contains("signInClosed"));
}

/// The main window has the web tabs' webviews beside the shell's, and Tauri's `get_webview_window` finds no window with
/// more than one: what the client does for the shell's page finds its webview, or its window, by itself.
#[test]
fn the_shells_page_is_found_with_web_tabs_beside_it() {
    let (windows, client) = (include_str!("windows.rs"), include_str!("mod.rs"));
    for (source, start, finds) in [
        (windows, "fn may_show_sign_in(", ".get_window(page)"),
        (windows, "fn clear_http_cache(", ".get_webview(super::SHELL_WINDOW)"),
        (windows, "pub(crate) fn notify_pages(", ".get_webview(&label)"),
        (client, "fn socket_event(", ".get_webview(page)"),
    ] {
        let body = &source[source.find(start).expect(start)..];
        let end = if start.starts_with("pub") { "\n}\n" } else { "\n    }\n" };
        let body = &body[..body.find(end).expect(start)];
        assert!(body.contains(finds) && !body.contains("get_webview_window("), "{start}");
    }
}

/// The runtime marks a window's own document under the name the client's scheme reads, and takes off a copy a page
/// sent.
#[test]
fn the_runtime_marks_a_windows_own_document_under_the_name_the_scheme_reads() {
    let runtime = include_str!("../../patches/tauri-runtime-cef/src/cef_impl/request_handler.rs");
    let name = moqui_client_tauri::scheme::MAIN_FRAME_HEADER;
    assert!(runtime.contains(&format!("const MAIN_FRAME_HEADER: &str = \"{name}\";")));
    let taken_off = runtime.find("headers.remove(MAIN_FRAME_HEADER);");
    let set = runtime.find("headers.insert(MAIN_FRAME_HEADER, HeaderValue::from_static(\"1\"));");
    assert!(taken_off.is_some() && taken_off < set);
}
