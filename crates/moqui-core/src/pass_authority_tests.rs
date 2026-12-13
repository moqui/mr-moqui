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

#[test]
fn an_envelope_round_trips_and_a_missing_status_is_its_kinds() {
    let error = PassError {
        code: "Unprocessable".to_string(),
        message: "Invalid request fields".to_string(),
        field_errors: vec![FieldError {
            field: "title".to_string(),
            message: "required".to_string(),
        }],
        correlation_id: "abc".to_string(),
        status: 422,
    };
    assert_eq!(PassError::from_json(&error.to_json()), error);
    let bare = PassError::from_json(&serde_json::json!({"code": "Tarpit", "message": "Too many requests"}));
    assert_eq!(bare.status, 429);
    assert!(bare.field_errors.is_empty());
    // no code is the authority being unavailable; a status out of range is the kind's
    let odd = PassError::from_json(&serde_json::json!({"status": 200}));
    assert_eq!((odd.code.as_str(), odd.status), ("Unavailable", 503));
}

#[test]
fn each_kind_has_the_rest_apis_status() {
    for (code, status) in [
        ("AuthenticationRequired", 401),
        ("Unauthorized", 403),
        ("NotFound", 404),
        ("Conflict", 409),
        ("Unprocessable", 422),
        ("Tarpit", 429),
        ("Unavailable", 503),
        ("Anything", 503),
    ] {
        assert_eq!(status_of(code), status, "{code}");
    }
}

#[test]
fn a_reply_for_a_script_has_a_result_or_an_error_and_the_handle() {
    let ok = Reply {
        result: Ok(serde_json::json!({"site": {"siteId": "S"}})),
        session_handle: "h.mac".to_string(),
    };
    assert_eq!(
        reply_json(&ok),
        serde_json::json!({"result": {"site": {"siteId": "S"}}, "sessionHandle": "h.mac"})
    );
    let refused = Reply::error(PassError::unavailable("local node offline"));
    let json = reply_json(&refused);
    assert_eq!(json["error"]["code"], "Unavailable");
    assert_eq!(json["error"]["status"], 503);
    assert!(json.get("result").is_none());
}

#[test]
fn with_no_sender_installed_a_call_is_not_built() {
    // the framework's own tests install none, as Lite and Dev do not
    let Err(err) = sender() else {
        panic!("no sender is installed in moqui-core's tests")
    };
    assert_eq!(err.message(), NOT_BUILT);
}

/// A ranged download's range as the authority answered it, checked again against the file (Shop F88): a part, the
/// whole file, or outside it, with the status and `Content-Range` the frontend answers.
#[test]
fn a_download_range_is_checked_against_the_file() {
    use serde_json::json;
    assert_eq!(Ranged::of(&serde_json::Value::Null, 10), Ranged::Whole);
    let part = Ranged::of(&json!({"start": 2, "end": 5}), 10);
    assert_eq!(
        part,
        Ranged::Part {
            start: 2,
            end: 5,
            complete: 10
        }
    );
    assert_eq!(
        (part.status(), part.content_range().as_deref()),
        (206, Some("bytes 2-5/10"))
    );
    // an end past the file is cut to its last byte
    assert_eq!(
        Ranged::of(&json!({"start": 8, "end": 99}), 10)
            .content_range()
            .as_deref(),
        Some("bytes 8-9/10")
    );
    for outside in [
        json!({"unsatisfiable": true, "size": 10}),
        json!({"start": 10, "end": 12}),
        json!({"start": 5, "end": 4}),
        json!({"start": "2"}),
    ] {
        let ranged = Ranged::of(&outside, 10);
        assert_eq!(ranged, Ranged::Unsatisfiable { complete: 10 }, "{outside}");
        assert_eq!(
            (ranged.status(), ranged.content_range().as_deref()),
            (416, Some("bytes */10"))
        );
    }
    assert_eq!((Ranged::Whole.status(), Ranged::Whole.content_range()), (200, None));
}

/// A download's `Cache-Control` is one of two exact values (Shop F118, F55): a public image's for any download, a theme
/// asset's immutable one only for the theme asset download; anything else, however close, is none (`no-store`).
#[test]
fn a_download_cache_control_is_an_exact_value() {
    let image = "getShopProductImage";
    assert_eq!(
        download_cache_control(image, PUBLIC_IMAGE_CACHE),
        Some(PUBLIC_IMAGE_CACHE)
    );
    assert_eq!(
        download_cache_control(THEME_ASSET_OPERATION, THEME_ASSET_CACHE),
        Some(THEME_ASSET_CACHE)
    );
    assert_eq!(
        download_cache_control(THEME_ASSET_OPERATION, PUBLIC_IMAGE_CACHE),
        Some(PUBLIC_IMAGE_CACHE)
    );
    // the immutable value only for a theme asset
    assert_eq!(download_cache_control(image, THEME_ASSET_CACHE), None);
    assert_eq!(download_cache_control("getAttachment", THEME_ASSET_CACHE), None);
    for other in [
        "",
        "no-store",
        "public, max-age=31536000",
        "public, max-age=31536000, immutable ",
        "Public, max-age=31536000, immutable",
        "public, max-age=31536000, immutable, s-maxage=1",
        "public, max-age=600",
        "private, max-age=60",
    ] {
        assert_eq!(download_cache_control(THEME_ASSET_OPERATION, other), None, "{other}");
        assert_eq!(download_cache_control(image, other), None, "{other}");
    }
}

/// A PASS handle is signed under the keyring's `pass-handle` key (plans/archive/Sealed-Secrets.md S2): one signed before a
/// rotation still verifies for the purpose's lifetime, and after an emergency rotation it does not.
#[test]
fn a_handle_signed_before_a_rotation_verifies_until_an_emergency() {
    let _lock = crate::user::session::cookie_property_lock();
    let dir = std::env::temp_dir().join(format!("moqui-pass-handle-ring-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let keeper = crate::seal::Keeper::open(
        &crate::seal::file::path_in(&dir),
        crate::seal::SealConf::with_purpose("dev"),
    )
    .unwrap();
    keeper.start(crate::seal::Mode::Unattended).unwrap();
    let keeper = std::sync::Arc::new(keeper);
    let facade = crate::testing::open();
    crate::seal::keyring::with_test_ring(std::sync::Arc::clone(&keeper), facade.clone(), || {
        let id = "ab".repeat(16);
        let handle = sign_handle(&id).unwrap();
        assert_eq!(verify_handle(&handle).as_deref(), Some(id.as_str()));
        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::PASS_HANDLE, false).unwrap();
        assert_ne!(sign_handle(&id).unwrap(), handle);
        assert_eq!(verify_handle(&handle).as_deref(), Some(id.as_str()));
        crate::seal::keyring::rotate(&keeper, &facade, crate::seal::keyring::PASS_HANDLE, true).unwrap();
        assert_eq!(verify_handle(&handle), None);
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// A PASS client is a machine peer of the sign-in core (plans/archive/Sealed-Secrets.md §3.6): a credential that is not a
/// registered client's is refused and counted for the client's address, never toward an account.
#[test]
fn a_client_that_is_not_registered_is_refused_and_counted_for_its_address() {
    crate::web::take_auth_failure();
    assert!(super::check_client("pass1", "").is_err());
    assert!(crate::web::take_auth_failure());
}
