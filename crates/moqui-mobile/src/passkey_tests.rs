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

//! The Credential Manager provider's requests as the native half reads them (plans/archive/Autofill-Tools.md §3.12, §3.13):
//! a browser's origin taken only from a known browser, an app's origin made from its signer, the relying party checked
//! against either, WebAuthn's request JSON read and its response JSON in the desktop's shape.

use moqui_client::vault::host::HostItem;
use moqui_vault::fill::{ItemUri, Match};
use moqui_vault::passkey::{base64url, client_data, from_base64url};
use serde_json::{json, Value};

use super::{
    allowlist, apk_key_hash, app_associated, assertion_json, client_data_for, registration_json, Caller, CreateOptions,
    GetOptions, Origin, Refused, NOT_SUPPORTED, SECURITY,
};

const CHROME: &str = "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83";
const APP: &str = "aa11bb22cc33dd44ee55ff6600112233445566778899aabbccddeeff00112233";
const HASH: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn chrome(origin: &str) -> Caller {
    Caller::of(&json!({ "package": "com.android.chrome", "certificates": [CHROME], "origin": origin })).unwrap()
}

fn app() -> Caller {
    Caller::of(&json!({ "package": "com.bank.app", "certificates": [APP, CHROME] })).unwrap()
}

fn item(uris: &[&str]) -> HostItem {
    HostItem {
        vault_id: "v1".to_string(),
        item_id: "i1".to_string(),
        item_type: "login".to_string(),
        name: "Bank".to_string(),
        uris: uris.iter().map(|uri| ItemUri::new(*uri, Match::Domain)).collect(),
        shown: json!({}),
        has_code: false,
        shared: false,
        operational: false,
        revealed: false,
    }
}

#[test]
fn a_known_browsers_origin_is_taken_with_its_client_data_hash() {
    let caller = Caller::of(&json!({ "package": "com.android.chrome", "certificates": [CHROME],
                                      "origin": "https://Login.Bank.Example/", "clientDataHash": HASH.to_uppercase() }))
    .unwrap();
    assert_eq!(caller.origin(), "https://login.bank.example");
    assert_eq!(caller.default_rp_id().as_deref(), Some("login.bank.example"));
    assert_eq!(caller.client_data_hash.as_deref(), Some(HASH));
    let request = caller.fill_request();
    assert_eq!(
        request.site().as_deref(),
        Some("login.bank.example"),
        "its passwords are the site's"
    );
    assert_eq!(chrome("http://localhost:8080").origin(), "http://localhost:8080");
    for bad in [
        "javascript:alert(1)",
        "https://bank.example/login",
        "https://user@bank.example",
        "ftp://bank.example",
    ] {
        let refused = Caller::of(&json!({ "package": "com.android.chrome", "certificates": [CHROME], "origin": bad }));
        assert_eq!(refused.unwrap_err().dom, SECURITY, "{bad}");
    }
    let bad_hash = Caller::of(&json!({ "package": "com.android.chrome", "certificates": [CHROME],
                                        "origin": "https://bank.example", "clientDataHash": "abcd" }));
    assert!(bad_hash.is_err());
}

#[test]
fn an_unknown_browsers_claimed_origin_is_refused_not_taken_as_an_app() {
    // another app with Chrome's package name, or a browser not on the list, that set an origin
    for json in [
        json!({ "package": "com.android.chrome", "certificates": [APP], "origin": "https://bank.example" }),
        json!({ "package": "com.evil.browser", "certificates": [CHROME], "origin": "https://bank.example" }),
        // Android's getOrigin threw against the allowlist: the Kotlin says so
        json!({ "package": "com.evil.browser", "certificates": [APP], "originRefused": true }),
    ] {
        let refused = Caller::of(&json).unwrap_err();
        assert_eq!(refused.dom, SECURITY, "{json}");
    }
    for bad in [
        json!({ "package": "evil", "certificates": [APP] }),
        json!({ "package": "com.evil.app", "certificates": [] }),
        json!({ "package": "com.evil.app", "certificates": ["abcd"] }),
    ] {
        assert!(Caller::of(&bad).is_err(), "{bad}");
    }
}

#[test]
fn an_apps_origin_is_made_from_its_current_signer_and_its_own_hash_is_ignored() {
    let caller = Caller::of(&json!({ "package": "com.bank.app", "certificates": [APP, CHROME],
                                      "clientDataHash": HASH }))
    .unwrap();
    let expected = format!(
        "android:apk-key-hash:{}",
        base64url(&moqui_vault::text::unhex(APP).unwrap())
    );
    assert_eq!(caller.origin, Origin::App(expected.clone()));
    assert_eq!(apk_key_hash(APP).as_deref(), Some(expected.as_str()));
    assert!(!expected.contains('=') && !expected.contains('+') && !expected.contains('/'));
    assert_eq!(caller.client_data_hash, None, "an app's hash could name any origin");
    assert_eq!(caller.default_rp_id(), None);
    // its client data is made here, with its own origin, and the hash is of that
    let (json, hash) = client_data_for(&caller, "webauthn.get", "Y2hhbGxlbmdl");
    assert!(json.contains(&format!("\"origin\":\"{expected}\"")));
    assert_eq!(
        hash,
        moqui_vault::text::hex(&client_data("webauthn.get", "Y2hhbGxlbmdl", &expected).1)
    );
    // a browser's hash is what is signed
    let browser = Caller::of(&json!({ "package": "com.android.chrome", "certificates": [CHROME],
                                       "origin": "https://bank.example", "clientDataHash": HASH }))
    .unwrap();
    assert_eq!(client_data_for(&browser, "webauthn.get", "Y2hhbGxlbmdl").1, HASH);
    assert_eq!(app().fill_request().site(), None);
    assert_eq!(app().save_request()["webDomain"], Value::Null);
    // a passkey made for the app keeps the app (its current signer) among its websites; a page's keeps none
    assert_eq!(app().app_uri(), moqui_vault::fill::app::app_uri("com.bank.app", APP));
    assert_eq!(chrome("https://bank.example").app_uri(), None);
}

#[test]
fn a_relying_party_the_origin_may_not_use_is_refused() {
    let items: Vec<HostItem> = Vec::new();
    let page = chrome("https://login.bank.example");
    assert!(page.rp_allowed("login.bank.example", &items).is_ok());
    assert!(page.rp_allowed("bank.example", &items).is_ok(), "a parent domain");
    for rp in ["evil.example", "other.bank.example", "example", "co.uk"] {
        assert_eq!(page.rp_allowed(rp, &items).unwrap_err().dom, SECURITY, "{rp}");
    }
    assert!(chrome("http://localhost:8080").rp_allowed("localhost", &items).is_ok());
    assert!(
        chrome("http://bank.example")
            .rp_allowed("bank.example", &items)
            .is_err(),
        "http but localhost"
    );
}

#[test]
fn an_app_may_use_a_relying_party_only_when_an_item_names_both() {
    let app_uri = moqui_vault::fill::app::app_uri("com.bank.app", APP).unwrap();
    let caller = app();
    assert!(
        caller.rp_allowed("bank.example", &[]).is_err(),
        "no Digital Asset Links fetch: refused"
    );
    let both = item(&["https://login.bank.example", &app_uri]);
    assert!(caller.rp_allowed("bank.example", std::slice::from_ref(&both)).is_ok());
    assert!(app_associated(
        "com.bank.app",
        &[APP.to_string()],
        "login.bank.example",
        std::slice::from_ref(&both)
    ));
    // the app alone, the site alone, another site, another signer, another app
    assert!(caller.rp_allowed("bank.example", &[item(&[&app_uri])]).is_err());
    assert!(caller
        .rp_allowed("bank.example", &[item(&["https://bank.example"])])
        .is_err());
    assert!(caller.rp_allowed("evil.example", std::slice::from_ref(&both)).is_err());
    assert!(!app_associated(
        "com.bank.app",
        &[CHROME.to_string()],
        "bank.example",
        std::slice::from_ref(&both)
    ));
    assert!(!app_associated(
        "com.evil.app",
        &[APP.to_string()],
        "bank.example",
        std::slice::from_ref(&both)
    ));
    let mut hidden = both.clone();
    hidden.operational = true;
    assert!(
        caller.rp_allowed("bank.example", &[hidden]).is_err(),
        "an operational item's URIs are not read"
    );
}

#[test]
fn an_items_word_for_an_app_holds_only_in_its_own_vault() {
    let app_uri = moqui_vault::fill::app::app_uri("com.bank.app", APP).unwrap();
    let caller = app();
    let both = item(&["https://bank.example", &app_uri]);
    let mut other_vault = item(&["https://shop.example"]);
    other_vault.vault_id = "v2".to_string();
    let items = vec![both, other_vault];
    assert!(caller.rp_allowed_in("bank.example", &items, "v1").is_ok());
    assert_eq!(
        caller.rp_allowed_in("bank.example", &items, "v2").unwrap_err().dom,
        SECURITY,
        "v1's item does not let the app use v2's passkeys"
    );
    // the passkey item itself naming the app, in its own vault
    let mut passkey = item(&["https://bank.example", &app_uri]);
    passkey.vault_id = "v3".to_string();
    passkey.item_type = "passkey".to_string();
    assert!(caller.rp_allowed_in("bank.example", &[passkey], "v3").is_ok());
    // a browser's page needs no item, in any vault
    assert!(chrome("https://bank.example")
        .rp_allowed_in("bank.example", &[], "v9")
        .is_ok());
}

#[test]
fn the_allowlist_is_the_known_browsers_in_googles_format() {
    let list: Value = serde_json::from_str(&allowlist()).unwrap();
    let apps = list["apps"].as_array().unwrap();
    assert_eq!(apps.len(), moqui_vault::fill::app::KNOWN_BROWSERS.len());
    let chrome = apps
        .iter()
        .find(|app| app["info"]["package_name"] == json!("com.android.chrome"))
        .unwrap();
    assert_eq!(chrome["type"], json!("android"));
    assert_eq!(
        chrome["info"]["signatures"],
        json!([{ "build": "release", "cert_fingerprint_sha256": CHROME }])
    );
}

#[test]
fn a_sign_in_request_is_read_with_its_relying_party_challenge_and_allow_list() {
    let id = base64url(&[7_u8; 16]);
    let padded = format!("{id}==");
    let options = GetOptions::of(
        &json!({ "challenge": "Y2hhbGxlbmdlLWJ5dGVz", "rpId": "Bank.Example", "userVerification": "required",
                 "allowCredentials": [{ "id": padded, "type": "public-key" }, { "id": "!!" }] })
        .to_string(),
        Some("other.example"),
    )
    .unwrap();
    assert_eq!(options.rp_id, "bank.example");
    assert_eq!(options.challenge, "Y2hhbGxlbmdlLWJ5dGVz");
    assert_eq!(options.allow, [id], "canonical base64url; one that is not dropped");
    let defaulted = GetOptions::of(&json!({ "challenge": "AAAA" }).to_string(), Some("bank.example")).unwrap();
    assert_eq!(defaulted.rp_id, "bank.example");
    assert!(
        GetOptions::of(&json!({ "challenge": "AAAA" }).to_string(), None).is_err(),
        "an app names it"
    );
    assert!(
        GetOptions::of(&json!({ "rpId": "bank.example" }).to_string(), None).is_err(),
        "no challenge"
    );
    assert!(GetOptions::of("not json", None).is_err());
}

#[test]
fn a_new_passkeys_request_needs_es256_and_a_user_handle() {
    let handle = base64url(b"user-1");
    let request = |params: Value, user: Value| {
        json!({ "challenge": "Y2hhbGxlbmdl", "rp": { "id": "bank.example", "name": "Bank" }, "user": user,
                "pubKeyCredParams": params, "excludeCredentials": [{ "id": base64url(&[1_u8; 16]) }],
                "extensions": { "credProps": true } })
        .to_string()
    };
    let user = json!({ "id": handle, "name": "ann@bank.example", "displayName": "Ann\u{7}" });
    let options = CreateOptions::of(
        &request(
            json!([{ "type": "public-key", "alg": -8 }, { "type": "public-key", "alg": -7 }]),
            user.clone(),
        ),
        None,
    )
    .unwrap();
    assert_eq!(options.rp_id, "bank.example");
    assert_eq!(options.user_handle, handle);
    assert_eq!(
        (options.user_name.as_str(), options.user_display_name.as_str()),
        ("ann@bank.example", "Ann")
    );
    assert_eq!(options.exclude, [base64url(&[1_u8; 16])]);
    assert!(options.cred_props);
    let rsa = CreateOptions::of(
        &request(json!([{ "type": "public-key", "alg": -257 }]), user.clone()),
        None,
    );
    assert_eq!(rsa.unwrap_err().dom, NOT_SUPPORTED);
    let es256 = json!([{ "type": "public-key", "alg": -7 }]);
    for bad_user in [
        json!({ "name": "ann" }),
        json!({ "id": base64url(&[1_u8; 65]), "name": "ann" }),
    ] {
        assert!(
            CreateOptions::of(&request(es256.clone(), bad_user.clone()), None).is_err(),
            "{bad_user}"
        );
    }
}

#[test]
fn a_refusal_names_its_webauthn_error() {
    let refused = Caller::of(&json!({ "package": "com.evil.browser", "certificates": [APP], "originRefused": true }))
        .unwrap_err();
    assert_eq!(refused.to_json()["domError"], json!(SECURITY));
    assert!(refused.to_json()["error"].as_str().unwrap().contains("not a browser"));
    assert_eq!(Refused::from("locked".to_string()).dom, super::NOT_ALLOWED);
}

#[test]
fn the_responses_have_the_desktops_webauthn_shape() {
    let made = json!({ "credential_id": "Y3JlZA", "attestation_object": "YXR0", "authenticator_data": "YXV0aA",
                       "public_key": "Y29zZQ", "public_key_spki": "c3BraQ", "itemId": "i-1", "vaultId": "v1" });
    let (client_json, _) = client_data("webauthn.create", "Y2hhbGxlbmdl", "https://bank.example");
    let registration = registration_json(&made, &client_json, true);
    assert_eq!(registration["id"], json!("Y3JlZA"));
    assert_eq!(registration["rawId"], json!("Y3JlZA"));
    assert_eq!(registration["type"], json!("public-key"));
    assert_eq!(registration["authenticatorAttachment"], json!("platform"));
    let response = &registration["response"];
    assert_eq!(
        from_base64url(response["clientDataJSON"].as_str().unwrap()).unwrap(),
        client_json.as_bytes()
    );
    assert_eq!(response["attestationObject"], json!("YXR0"));
    assert_eq!(response["authenticatorData"], json!("YXV0aA"));
    assert_eq!(
        response["publicKey"],
        json!("c3BraQ"),
        "the SPKI, as getPublicKey() gives"
    );
    assert_eq!(response["publicKeyAlgorithm"], json!(-7));
    assert_eq!(
        registration["clientExtensionResults"],
        json!({ "credProps": { "rk": true } })
    );
    assert_eq!(
        registration_json(&made, &client_json, false)["clientExtensionResults"],
        json!({})
    );
    assert!(registration.get("itemId").is_none(), "nothing of the vault's own");
    let signed = json!({ "credential_id": "Y3JlZA", "authenticator_data": "YXV0aA", "signature": "c2ln",
                         "user_handle": "dXNlcg" });
    let assertion = assertion_json(&signed, &client_json);
    assert_eq!(assertion["id"], json!("Y3JlZA"));
    assert_eq!(assertion["type"], json!("public-key"));
    let response = &assertion["response"];
    assert_eq!(response["authenticatorData"], json!("YXV0aA"));
    assert_eq!(response["signature"], json!("c2ln"));
    assert_eq!(response["userHandle"], json!("dXNlcg"));
    assert!(response["clientDataJSON"].is_string());
    assert_eq!(assertion["clientExtensionResults"], json!({}));
}
