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

//! A site's permission requests decided by the answers kept, the answers kept and forgotten, the keys the chrome takes
//! from a tab, and a site's name shown in both forms (plans/archive/Autofill-Tools.md §3.1, §3.4).

use serde_json::json;
use tauri_runtime_cef::WebKey;

use super::super::store;
use super::*;

const SITE: &str = "https://maps.example";

#[test]
fn a_request_is_decided_by_the_answers_kept_for_its_site_and_kinds() {
    let mut kept = Vec::new();
    let location = [Some("location")];
    assert_eq!(decide(&kept, SITE, &location), Decided::Ask);
    store::remember(&mut kept, SITE, "location", store::ALLOW, 1);
    assert_eq!(decide(&kept, SITE, &location), Decided::Allow);
    // another site, another kind: asked
    assert_eq!(decide(&kept, "https://maps.example.evil.net", &location), Decided::Ask);
    assert_eq!(decide(&kept, SITE, &[Some("camera")]), Decided::Ask);
    // camera and microphone together: allowed only when both are; refused when one is blocked
    let both = [Some("camera"), Some("microphone")];
    store::remember(&mut kept, SITE, "camera", store::ALLOW, 2);
    assert_eq!(decide(&kept, SITE, &both), Decided::Ask);
    store::remember(&mut kept, SITE, "microphone", store::BLOCK, 3);
    assert_eq!(decide(&kept, SITE, &both), Decided::Refuse);
    // a kind no site is asked for (notifications), or no origin: refused without asking
    assert_eq!(
        decide(&kept, SITE, &[kind_name(PermissionKind::Notifications)]),
        Decided::Refuse
    );
    assert_eq!(decide(&kept, "", &location), Decided::Refuse);
    assert_eq!(decide(&kept, SITE, &[]), Decided::Refuse);
}

#[test]
fn an_answer_is_kept_once_and_forgetting_an_allow_takes_it_back_later() {
    let mut kept = Vec::new();
    store::remember(&mut kept, SITE, "location", store::BLOCK, 1);
    store::remember(&mut kept, SITE, "location", store::ALLOW, 2);
    assert_eq!(kept.len(), 1, "one answer per site and kind");
    assert_eq!(store::remembered(&kept, SITE, "location"), Some(store::ALLOW));
    store::remember(&mut kept, SITE, "camera", store::BLOCK, 3);
    // an answer forgotten waits as a reset for Chromium's grant or block to be taken back
    store::forget(&mut kept, SITE, "camera");
    store::forget(&mut kept, SITE, "location");
    assert_eq!(store::remembered(&kept, SITE, "camera"), None);
    assert_eq!(store::remembered(&kept, SITE, "location"), None);
    assert_eq!(decide(&kept, SITE, &[Some("location")]), Decided::Ask);
    let mut resets = store::take_resets(&mut kept);
    resets.sort();
    assert_eq!(
        resets,
        [
            (SITE.to_string(), "camera".to_string()),
            (SITE.to_string(), "location".to_string())
        ]
    );
    assert!(kept.is_empty());
    for at in 0..(store::PERMISSIONS_MAX + 10) {
        store::remember(
            &mut kept,
            &format!("https://s{at}.example"),
            "location",
            store::BLOCK,
            at as u64,
        );
    }
    assert_eq!(kept.len(), store::PERMISSIONS_MAX);
    assert_eq!(
        kept[0]["origin"],
        json!(format!("https://s{}.example", store::PERMISSIONS_MAX + 9))
    );
}

#[test]
fn the_askable_kinds_have_names_both_ways() {
    for (kind, name) in ASKABLE {
        assert_eq!(kind_name(kind), Some(name));
        assert_eq!(kind_of(name), Some(kind));
    }
    assert_eq!(kind_name(PermissionKind::DisplayCapture), None);
    assert_eq!(kind_of("notifications"), None);
}

fn key(code: i32, primary: bool, shift: bool, alt: bool, down: bool) -> WebKey {
    WebKey {
        key_code: code,
        shift,
        control: primary && !cfg!(target_os = "macos"),
        alt,
        command: primary && cfg!(target_os = "macos"),
        down,
    }
}

/// The chrome's keys are taken from a tab before its page sees them; every other key is the page's.
#[test]
fn the_chrome_takes_only_its_own_keys_from_a_tab() {
    assert_eq!(key_action(&key(70, true, false, false, true)), Some("find"));
    assert_eq!(key_action(&key(76, true, false, false, true)), Some("address"));
    assert_eq!(key_action(&key(84, true, false, false, true)), Some("new-tab"));
    assert_eq!(key_action(&key(87, true, false, false, true)), Some("close-tab"));
    for page in [
        key(70, false, false, false, true), // F typed
        key(70, true, false, false, false), // its release
        key(70, true, true, false, true),   // with Shift
        key(70, true, false, true, true),   // with Alt (the app's global keys use it)
        key(65, true, false, false, true),  // select all
        key(27, false, false, false, true), // Escape, with no find open
    ] {
        assert_eq!(key_action(&page), None, "{page:?}");
    }
}

#[test]
fn a_site_is_named_in_both_forms() {
    assert_eq!(
        site_names("https://xn--bcher-kva.example"),
        json!({ "ascii": "xn--bcher-kva.example", "unicode": "bücher.example" })
    );
    assert_eq!(
        site_names("https://example.com:8443"),
        json!({ "ascii": "example.com", "unicode": "example.com" })
    );
}
