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

use super::{key_of, request_rule, url_encode, RequestRule, StartSpec};
use crate::browser_worker::overlay::secret_field;

/// plans/archive/Assist-Presenter.md §2.9: http and https go on to the proxy; other schemes are failed, data and blob
/// only as a page's own subresources; the sign-in once.
#[test]
fn requests_by_scheme_and_the_sign_in() {
    let sign_in = Some("https://moqui.example.com/presenter/signin");
    let cases = [
        ("https://moqui.example.com/qapps", "Document", RequestRule::Continue),
        ("http://example.org/x.js", "Script", RequestRule::Continue),
        (
            "https://moqui.example.com/presenter/signin",
            "Document",
            RequestRule::SignIn,
        ),
        (
            "https://moqui.example.com/presenter/signin",
            "XHR",
            RequestRule::Continue,
        ),
        ("data:image/png;base64,AAAA", "Image", RequestRule::Continue),
        ("blob:https://moqui.example.com/1234", "Media", RequestRule::Continue),
        (
            "data:text/html,<h1>hi</h1>",
            "Document",
            RequestRule::Fail("only http and https pages open"),
        ),
        (
            "file:///etc/passwd",
            "Document",
            RequestRule::Fail("only http and https pages open"),
        ),
        (
            "chrome://settings",
            "Document",
            RequestRule::Fail("only http and https pages open"),
        ),
        (
            "ftp://example.org/",
            "Other",
            RequestRule::Fail("only http and https pages open"),
        ),
    ];
    for (url, kind, expected) in cases {
        assert_eq!(request_rule(url, kind, sign_in), expected, "{url} {kind}");
    }
    assert_eq!(
        request_rule("https://moqui.example.com/presenter/signin", "Document", None),
        RequestRule::Continue
    );
}

#[test]
fn a_start_needs_a_session_and_http_origins_and_bounds_its_values() {
    let spec = StartSpec::from_message(&json!({
        "session": "S1", "size": {"width": 1080, "height": 1920, "scale": 2},
        "origins": ["https://localhost:8443/"], "certPins": ["abc+/=", "bad pin!"],
        "signIn": {"path": "/presenter/signin", "key": "k1"}, "home": "/qapps", "actPreviewMs": 99999,
    }))
    .unwrap();
    assert_eq!(spec.size.scale, 2);
    assert_eq!(spec.policy.origins, ["https://localhost:8443"]);
    assert_eq!(spec.cert_pins, ["abc+/="]);
    assert_eq!(spec.sign_in, Some(("/presenter/signin".to_string(), "k1".to_string())));
    assert_eq!(spec.home.as_deref(), Some("/qapps"));
    assert_eq!(spec.act_preview_ms, 5000);
    assert!(StartSpec::from_message(&json!({ "origins": ["https://a"] })).is_err());
    assert!(StartSpec::from_message(&json!({ "session": "S" })).is_err());
    assert!(StartSpec::from_message(&json!({ "session": "S", "origins": ["file:///"] })).is_err());
    assert!(StartSpec::from_message(
        &json!({ "session": "S", "origins": ["https://a"], "size": {"width": 9000, "height": 10} })
    )
    .is_err());
    let plain =
        StartSpec::from_message(&json!({ "session": "S", "origins": ["https://a"], "home": "http://evil" })).unwrap();
    assert_eq!(plain.home, None);
    assert_eq!(plain.act_preview_ms, 600);
}

#[test]
fn secret_fields_are_never_typed_into() {
    assert!(secret_field("password", "", ""));
    assert!(secret_field("text", "one-time-code", ""));
    assert!(secret_field("text", "section-billing cc-number", ""));
    assert!(secret_field("text", "", "user_password"));
    assert!(!secret_field("text", "username", "region"));
    assert!(!secret_field("search", "off", "q"));
}

#[test]
fn keys_and_form_bodies() {
    assert_eq!(key_of("enter"), Some(("Enter", "Enter", 13)));
    assert_eq!(key_of("Down"), Some(("ArrowDown", "ArrowDown", 40)));
    assert_eq!(key_of("F5"), None);
    assert_eq!(url_encode("a b+c/=~"), "a%20b%2Bc%2F%3D~");
}
