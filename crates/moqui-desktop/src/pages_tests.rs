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

//! Where a node page's new windows open, and what Home shows for a page in a tab.

use super::*;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

#[test]
fn a_new_window_of_a_page_is_a_tab_a_window_a_popup_or_none() {
    let node = url("http://moqui-node.localhost/qapps");
    for (text, sized, wanted) in [
        ("http://moqui-node.localhost/qapps/system", false, Opens::Tab),
        (
            "http://moqui-node.localhost/qapps/Terminal?session=1",
            true,
            Opens::Window,
        ),
        // the page writes to these: a sign-in elsewhere, a print
        ("about:blank", true, Opens::Popup),
        ("blob:http://moqui-node.localhost/1b2c", false, Opens::Popup),
        ("blob:https://example.com/1b2c", false, Opens::Elsewhere),
        ("https://example.com/", true, Opens::Elsewhere),
        ("http://moqui-node.localhost:8080/", false, Opens::Elsewhere),
        ("http://tauri.localhost/chrome.html", false, Opens::Elsewhere),
        ("mailto:a@example.com", false, Opens::Elsewhere),
        ("file:///etc/hosts", false, Opens::Elsewhere),
    ] {
        assert_eq!(opens(&url(text), Some(&node), sized), wanted, "{text}");
    }
    assert_eq!(opens(&node, None, false), Opens::Elsewhere, "before the node answers");
}

#[test]
fn home_shows_a_page_of_the_apps_only() {
    let node = url("http://127.0.0.1:18080/qapps");
    for path in ["/qapps/BasicComms/Calls/Call?callSessionId=1", "/apps/system"] {
        assert_eq!(
            home_link(path, &node).unwrap().as_str(),
            format!("http://127.0.0.1:18080{path}")
        );
    }
    for path in [
        "",
        "/",
        "/Login",
        "/qapps/../rest/s1/x",
        "/qapps/..\\x",
        "//example.com/qapps/",
        "https://example.com/qapps/x",
        "http://127.0.0.1:18080/qapps/x",
        "/qapps/a\nb",
        "javascript:alert(1)",
    ] {
        assert!(home_link(path, &node).is_err(), "{path:?}");
    }
}

#[test]
fn home_and_the_page_tabs_are_the_node_s_pages() {
    for (label, node) in [
        ("main", true),
        ("page-1", true),
        ("web-1", false),
        ("chrome", false),
        ("remote-1", false),
    ] {
        assert_eq!(is_node_page(label), node, "{label}");
    }
}
