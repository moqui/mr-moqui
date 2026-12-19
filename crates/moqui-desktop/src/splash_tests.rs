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

use super::{base_for, first_start_of, is_splash, url_on};
use tauri::Url;

#[test]
fn the_splash_is_on_the_bundles_pages_or_the_dev_server() {
    assert_eq!(
        url_on(&base_for(None), None, false).as_str(),
        "http://tauri.localhost/index.html"
    );
    let dev: Url = "http://127.0.0.1:1430".parse().unwrap();
    assert_eq!(
        url_on(&base_for(Some(&dev)), None, false).as_str(),
        "http://127.0.0.1:1430/index.html"
    );
}

#[test]
fn the_splash_carries_the_message() {
    let message = "The node ended (exit status: 1).\n\nno conf & 100% #broken?";
    let failed = url_on(&base_for(None), Some(message), true);
    assert_eq!(failed.path(), "/index.html");
    assert_eq!(failed.fragment(), None);
    let shown: Vec<_> = failed.query_pairs().collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, "failed");
    assert_eq!(shown[0].1, message);
}

#[test]
fn the_splash_says_that_a_new_runtimes_database_is_set_up() {
    assert_eq!(
        url_on(&base_for(None), None, true).as_str(),
        "http://tauri.localhost/index.html?first=1"
    );
    let runtime = std::env::temp_dir().join(format!("moqui-desktop-first-{}", std::process::id()));
    assert!(first_start_of(&runtime), "no node started on it");
    std::fs::create_dir_all(runtime.join("db")).unwrap();
    assert!(first_start_of(&runtime), "its database directory alone");
    std::fs::write(runtime.join("db").join("instance_id"), "x").unwrap();
    assert!(!first_start_of(&runtime));
    let _ = std::fs::remove_dir_all(&runtime);
}

#[test]
fn the_apps_pages_and_the_node_stay_in_the_window() {
    let dev: Url = "http://127.0.0.1:1430/".parse().unwrap();
    let bundled = base_for(None);
    let node: Url = "http://127.0.0.1:51234/qapps".parse().unwrap();
    let external =
        |url: &str, node: Option<&Url>, app: &Url| crate::node_goes(&url.parse().unwrap(), node, app) != crate::NodeGoes::Here;
    assert!(
        !external("http://127.0.0.1:1430/index.html?failed=x", None, &dev),
        "the dev server's splash"
    );
    assert!(!external("http://127.0.0.1:1430/index.html", Some(&node), &dev));
    assert!(
        !external("http://tauri.localhost/index.html", None, &bundled),
        "the bundle's splash"
    );
    assert!(
        external("http://127.0.0.1:1430/index.html", None, &bundled),
        "a dev server port in a bundle"
    );
    assert!(
        !external("http://127.0.0.1:51234/qapps/x", Some(&node), &dev),
        "the node"
    );
    assert!(
        external("http://127.0.0.1:51235/", Some(&node), &dev),
        "another loopback port"
    );
    assert!(external("https://example.com/", Some(&node), &dev));
    assert!(external("mailto:a@example.com", Some(&node), &dev));
}

#[test]
fn only_the_app_s_own_pages_are_the_splash() {
    let base = Url::parse("http://127.0.0.1:1430/").unwrap();
    let at = |text: &str| Url::parse(text).unwrap();
    assert!(is_splash(&at("http://127.0.0.1:1430/index.html?failed=x"), &base));
    assert!(is_splash(&at("http://tauri.localhost/index.html"), &base));
    assert!(!is_splash(&at("http://moqui-node.localhost/qapps"), &base));
    assert!(!is_splash(&at("http://moqui-shell.localhost/"), &base));
    assert!(!is_splash(&at("http://127.0.0.1:8080/qapps"), &base));
}

/// SEC-CLI-03: the node's window goes to the app's pages, the node's origin, `about:blank` and their own blobs; the web
/// and the OS's links open outside; any other scheme, a blob of another origin among them, goes nowhere.
#[test]
fn the_nodes_window_goes_nowhere_but_its_own_pages_and_the_web() {
    use crate::NodeGoes::{Here, Nowhere, Outside};
    let app: Url = "http://tauri.localhost/".parse().unwrap();
    let node: Url = "http://127.0.0.1:51234/qapps".parse().unwrap();
    let goes = |url: &str| crate::node_goes(&url.parse().unwrap(), Some(&node), &app);
    assert_eq!(goes("http://127.0.0.1:51234/qapps/x"), Here);
    assert_eq!(goes("about:blank"), Here);
    assert_eq!(goes("blob:http://127.0.0.1:51234/0c5f4b9e-1c1d-4d6a"), Here, "an inline answer the node's page made");
    assert_eq!(goes("https://example.com/"), Outside);
    assert_eq!(goes("sip:alice@example.com"), Outside);
    for nowhere in [
        "blob:https://evil.example.com/0c5f4b9e",
        "data:text/html,<p>x</p>",
        "file:///etc/passwd",
        "chrome://settings",
        "about:srcdoc",
        "javascript:alert(1)",
    ] {
        assert_eq!(goes(nowhere), Nowhere, "{nowhere}");
    }
}
