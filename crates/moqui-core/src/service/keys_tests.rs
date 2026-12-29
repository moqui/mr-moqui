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

const DAY: i64 = 24 * 60 * 60 * 1000;

fn row(key_id: &str, purpose: &str, generation: u64, state: &str, created: &str, writes: u64) -> serde_json::Value {
    let millis = created.parse::<jiff::Timestamp>().unwrap().as_millisecond();
    json!({"keyId": key_id, "purpose": purpose, "generation": generation, "state": state,
        "createdDate": created, "createdMillis": millis, "verifyUntilMillis": null, "writeCount": writes})
}

/// The Keys screen's line of each purpose (plans/archive/Sealed-Secrets.md §3.11): an active version past the rotation policy
/// is warned of, and so is an encryption version with a quarter of the nonce limit of values sealed under it; a
/// signing purpose shows no write count; a purpose with no version yet says so.
#[test]
fn a_key_past_its_policy_or_near_the_nonce_limit_is_warned_of() {
    let now = "2026-12-01T00:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let rows = vec![
        row(
            "field.1",
            keyring::FIELD,
            1,
            keyring::DECRYPT_ONLY,
            "2025-01-01T00:00:00Z",
            WRITE_WARNING + 1,
        ),
        row(
            "field.2",
            keyring::FIELD,
            2,
            keyring::ACTIVE,
            "2026-11-01T00:00:00Z",
            10,
        ),
        row(
            "session.1",
            keyring::SESSION,
            1,
            keyring::ACTIVE,
            "2025-06-01T00:00:00Z",
            0,
        ),
    ];
    let report = purpose_report(&rows, now, 365);
    let line = |name: &str| report.iter().find(|line| line["purpose"] == name).unwrap().clone();

    let field = line(keyring::FIELD);
    assert_eq!(field["activeKeyId"], "field.2");
    assert_eq!(field["ageDays"], 30);
    assert_eq!(field["overdue"], false);
    assert_eq!(field["nearLimit"], true, "{field}");
    assert_eq!(field["activeNearLimit"], false, "the version written under has 10");
    assert!(field["warning"].as_str().unwrap().contains("nonce limit"));
    assert_eq!(field["versionList"].as_array().unwrap().len(), 2);

    let session = line(keyring::SESSION);
    assert_eq!(session["overdue"], true, "{session}");
    assert!(session["warning"].as_str().unwrap().contains("past the policy"));
    assert!(session["versionList"][0]["writeCount"].is_null());
    assert_eq!(session["lifetimeDays"], 30);

    assert_eq!(line(keyring::MCP_STATE)["made"], false);
    // a policy of 0 warns of no age
    assert_eq!(purpose_report(&rows, now + 1000 * DAY, 0)[2]["overdue"], false);
}

/// The conf's secret attributes by kind: generated keys the screen lists as rotated by hand, and the credentials issued
/// elsewhere that an emergency names.
#[test]
fn the_conf_secrets_are_listed_by_kind() {
    let generated = conf_secrets(Secret::Generated);
    assert!(
        generated.iter().any(|name| name == "ssh-server@host-key"),
        "{generated:?}"
    );
    assert!(
        generated.iter().any(|name| name == "chat@store-key-secret"),
        "{generated:?}"
    );
    let external = conf_secrets(Secret::Kept);
    assert!(
        external
            .iter()
            .any(|name| name == "component-deploy@attestation-secret"),
        "{external:?}"
    );
    assert!(!external.iter().any(|name| generated.contains(name)));
}

/// A rotation needs the sealed KEY_ROTATE: a caller without it is refused before anything is read.
#[test]
fn a_rotation_needs_the_sealed_permission() {
    let facade = crate::testing::open();
    let parameters = BTreeMap::from([("purpose".to_string(), Value::string("session"))]);
    let err = rotate_key(&parameters, &facade).unwrap_err();
    assert!(err.message().contains(ROTATE_PERMISSION), "{err}");
}

/// A key rolled outside the keyring (a DKIM roll) needs the sealed KEY_ROTATE as `rotate#Key` does; a caller that
/// disabled authorization (a job, a setup) answers for it.
#[test]
fn a_rotation_outside_the_keyring_needs_the_sealed_permission_unless_authorization_is_off() {
    let ctx = crate::context::ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let err = rotation_allowed().unwrap_err();
    assert!(err.message().contains(ROTATE_PERMISSION), "{err}");
    let _authz = ctx.disable_authz();
    assert!(rotation_allowed().unwrap());
}

/// An emergency ends every session only when it refuses the key sessions are signed under: of all keys, or of the
/// session key; one of a bounce tag's or a field key alone leaves them.
#[test]
fn only_an_emergency_of_the_session_key_or_of_all_ends_every_session() {
    assert!(emergency_ends_sessions("all"));
    assert!(emergency_ends_sessions(keyring::SESSION));
    for purpose in [
        keyring::BOUNCE_TAG,
        keyring::FIELD,
        keyring::XMPP_UPLOAD,
        keyring::PASS_HANDLE,
    ] {
        assert!(!emergency_ends_sessions(purpose), "{purpose}");
    }
}

/// A rotation, and a rotation that failed, leave an audit row that names the key and what happened, with no value.
#[test]
fn a_rotation_and_a_failed_one_leave_an_audit_row() {
    let facade = crate::testing::open();
    audit_rotation(
        &facade,
        "bounce-tag",
        "rotated to bounce-tag.3 in an emergency by moqui operator (uid 0)",
    );
    audit_rotation(
        &facade,
        "all",
        "rotation failed: field: sealed by moqui operator (uid 0)",
    );
    let rows = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.entity.EntityAuditLog")
            .unwrap()
            .eq("changedEntityName", Value::string(keyring::ENTITY))
            .use_cache(false)
            .list()
            .unwrap()
    };
    let summaries: Vec<String> = rows
        .iter()
        .map(|row| {
            row.get("newValueText")
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        })
        .collect();
    assert!(
        summaries.iter().any(|text| text.starts_with("rotated to bounce-tag.3")),
        "{summaries:?}"
    );
    assert!(
        summaries.iter().any(|text| text.starts_with("rotation failed")),
        "{summaries:?}"
    );
}
