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

//! The autofill service's requests as the native half reads them (plans/archive/Autofill-Tools.md §3.12): a package Android
//! allows and its certificates, and a site taken only from a known browser; a save's password kept whole, apart from
//! its JSON, and the website or app a saved sign-in is for.

use serde_json::json;

use zeroize::Zeroizing;

use super::{left_out, open_vaults, save_uri, Request, Save};

const CHROME: &str = "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83";
const APP: &str = "aa11bb22cc33dd44ee55ff6600112233445566778899aabbccddeeff00112233";

#[test]
fn a_request_names_a_package_its_certificates_and_a_site_only_a_browser_gives() {
    let chrome = Request::of(
        &json!({ "package": "com.android.chrome", "certificates": [CHROME, "nope"],
                                      "webDomain": "Login.Bank.Example", "webScheme": "https" }),
    )
    .unwrap();
    assert_eq!(chrome.certificates.len(), 1, "a certificate that is not one is dropped");
    assert_eq!(chrome.site().as_deref(), Some("login.bank.example"));
    let app = Request::of(
        &json!({ "package": "com.evil.app", "certificates": [APP], "webDomain": "bank.example",
                                   "webScheme": "javascript" }),
    )
    .unwrap();
    assert_eq!(app.site(), None, "an app's web domain is not taken");
    assert_eq!(app.web_scheme, None);
    assert_eq!(app.connection(), None);
    // a known browser that says no scheme: its page's connection is not known, never taken as https
    for (scheme, connection) in [
        (json!("https"), "https"),
        (json!("http"), "http"),
        (json!(null), "unknown"),
    ] {
        let page = json!({ "package": "com.android.chrome", "certificates": [CHROME], "webDomain": "bank.example",
                           "webScheme": scheme });
        assert_eq!(Request::of(&page).unwrap().connection(), Some(connection));
    }
    for bad in [
        json!({ "package": "evil", "certificates": [APP] }),
        json!({ "package": "com.evil.app", "certificates": [] }),
        json!({ "package": "com.evil.app", "certificates": ["abcd"] }),
        json!({ "certificates": [APP] }),
    ] {
        assert_eq!(Request::of(&bad), None, "{bad}");
    }
    let many: Vec<&str> = std::iter::repeat_n(APP, 20).collect();
    let capped = Request::of(&json!({ "package": "com.big.app", "certificates": many })).unwrap();
    assert_eq!(capped.certificates.len(), 8);
}

#[test]
fn a_save_keeps_its_password_whole_and_cleans_the_rest() {
    let password = Save::password_of("p@ss\twörd".as_bytes().to_vec()).unwrap();
    let save = Save::of(" My\u{7} bank ", "ann\n@example.com", password).unwrap();
    assert_eq!(save.name, "My bank");
    assert_eq!(save.username, "ann@example.com");
    assert_eq!(
        save.password.as_str(),
        "p@ss\twörd",
        "a password is kept whole, a tab too"
    );
    assert!(Save::password_of(vec![0xff, 0xfe]).is_none(), "not UTF-8");
    // each refusal says why: none, too long, a cleared array (NULs) or a character an encoder replaced
    for (bad, reason) in [
        (String::new(), "no password"),
        ("x".repeat(1001), "longer than 1000"),
        ("\0\0\0\0".to_string(), "did not read whole"),
        ("pa\u{fffd}ss".to_string(), "did not read whole"),
    ] {
        let refused = Save::of("n", "u", Zeroizing::new(bad)).err().unwrap_or_default();
        assert!(refused.contains(reason), "{refused}");
    }
}

#[test]
fn a_saved_sign_in_is_for_a_known_browsers_site_or_the_app_itself() {
    let request = |package: &str, certificate: &str, domain: Option<&str>, scheme: Option<&str>| {
        Request::of(
            &json!({ "package": package, "certificates": [certificate], "webDomain": domain,
                             "webScheme": scheme }),
        )
        .unwrap()
    };
    assert_eq!(
        save_uri(&request(
            "com.android.chrome",
            CHROME,
            Some("Login.Bank.Example"),
            Some("https")
        ))
        .as_deref(),
        Ok("https://login.bank.example")
    );
    assert_eq!(
        save_uri(&request(
            "com.android.chrome",
            CHROME,
            Some("intranet.example"),
            Some("http")
        ))
        .as_deref(),
        Ok("http://intranet.example")
    );
    // a browser that does not say the scheme: the site is not taken for an https one
    assert_eq!(
        save_uri(&request("com.android.chrome", CHROME, Some("bank.example"), None)).as_deref(),
        Ok("")
    );
    // a browser that names no site, or a site that is not a host name: never saved for the browser
    assert!(save_uri(&request("com.android.chrome", CHROME, None, None)).is_err());
    assert!(save_uri(&request(
        "com.android.chrome",
        CHROME,
        Some("bank.example/evil path"),
        None
    ))
    .is_err());
    // an app's own form is saved for the app, by its signature
    let app = format!("androidapp://com.example.app#sha256={APP}");
    assert_eq!(
        save_uri(&request("com.example.app", APP, None, None)).as_deref(),
        Ok(app.as_str())
    );
    // a page in an app that is no known browser (one that says it is Chrome too): not saved for the app
    for package in ["com.example.browser", "com.android.chrome"] {
        let refused = save_uri(&request(package, APP, Some("bank.example"), Some("https"))).unwrap_err();
        assert!(
            refused.starts_with("Not saved.") && refused.ends_with("in your vault instead."),
            "{refused}"
        );
    }
}

#[test]
fn only_an_apps_own_form_adds_the_app_to_a_sign_in() {
    let request = |package: &str, certificate: &str, domain: Option<&str>, web: Option<bool>| {
        Request::of(&json!({ "package": package, "certificates": [certificate], "webDomain": domain, "web": web }))
            .unwrap()
    };
    assert_eq!(request("com.example.app", APP, None, None).not_the_apps(), None);
    assert_eq!(request("com.example.app", APP, None, Some(false)).not_the_apps(), None);
    // a web page, its site named or not; and a known browser with nothing said of its page
    for of_a_page in [
        request("com.example.browser", APP, Some("bank.example"), None),
        request("com.example.browser", APP, None, Some(true)),
        request("com.android.chrome", CHROME, None, None),
    ] {
        assert!(
            of_a_page.not_added().is_some_and(|why| why.contains("your vault")),
            "{of_a_page:?}"
        );
    }
}

#[test]
fn the_open_vaults_are_where_a_new_sign_in_goes() {
    let status = json!({ "open": true, "vaults": [
        { "vaultId": "v1", "name": "Personal", "open": true, "opensWith": "personal" },
        { "vaultId": "v2", "name": "Family", "open": false, "opensWith": "password" } ] });
    assert_eq!(
        open_vaults(&status),
        vec![json!({ "vaultId": "v1", "name": "Personal" })]
    );
    assert!(open_vaults(&json!({ "open": false })).is_empty());
}

/// Items left out as older copies are told with their vault's name, and nothing is said when none is.
#[test]
fn the_items_left_out_are_told_by_vault() {
    let status = json!({ "vaults": [{ "name": "Home", "leftOut": "1 of its items" }, { "name": "", "leftOut": "2 of its items" },
                                    { "name": "Work", "leftOut": null }] });
    assert_eq!(left_out(&status), json!("Home: 1 of its items\n2 of its items"));
    assert!(left_out(&json!({ "vaults": [{ "name": "Work", "leftOut": null }] })).is_null());
}

#[test]
fn an_app_is_saved_with_its_current_signer_and_matched_by_any_of_its_history() {
    // AutofillFields.certificates hands a rotated app's history newest first
    let old = "00".repeat(32);
    let request = Request::of(&json!({ "package": "com.example.app", "certificates": [APP, old] })).unwrap();
    assert_eq!(
        save_uri(&request).unwrap(),
        format!("androidapp://com.example.app#sha256={APP}"),
        "pinned to the current key, never a retired one"
    );
    for uri in [
        format!("androidapp://com.example.app#sha256={APP}"),
        format!("androidapp://com.example.app#sha256={old}"),
    ] {
        let item = moqui_vault::fill::ItemUri::new(uri, moqui_vault::fill::Match::Domain);
        assert!(moqui_vault::fill::app::app_matches(
            &item,
            &request.package,
            &request.certificates
        ));
    }
}
