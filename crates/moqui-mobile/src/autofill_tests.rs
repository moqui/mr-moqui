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

//! The autofill service's requests as the native half reads them (plans/Autofill-Tools.md §3.12): a package Android
//! allows and its certificates, and a site taken only from a known browser.

use serde_json::json;

use super::Request;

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
