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

use std::sync::Arc;

use super::*;
use crate::seal::{file, Keeper, Mode, SealConf};

/// A secret is past its age after one period of the policy or three, by its class (docs/security/Key-Policy.md), and one
/// that no age replaces never is; a policy of 0 days names nothing.
#[test]
fn a_kept_secret_is_past_its_age_by_its_class() {
    let now = 5000 * DAY_MILLIS;
    let kept: Vec<(String, i64)> = [
        "terminal@token-key",
        "ssh-server@host-key",
        "ssh-server@host-key-next",
        "chat@store-key-secret",
        "tls-key/erp.example.com",
        "calls/agent@token",
    ]
    .into_iter()
    .map(|name| (name.to_string(), now - 800 * DAY_MILLIS))
    .chain([("xmpp-server@dialback-secret".to_string(), now - 364 * DAY_MILLIS)])
    .collect();
    let names = |now: i64, policy: i64| -> Vec<String> {
        overdue(&[], &kept, now, policy)
            .into_iter()
            .map(|one| one.name)
            .collect()
    };
    assert_eq!(names(now, 365), ["terminal@token-key", "calls/agent@token"]);
    assert_eq!(
        names(now + 300 * DAY_MILLIS, 365),
        [
            "terminal@token-key",
            "ssh-server@host-key",
            "calls/agent@token",
            "xmpp-server@dialback-secret"
        ]
    );
    assert!(names(now, 0).is_empty());
}

/// v5.0.0-13.3.4 (docs/security/proofs/V13-Configuration.md): a key of the keyring past the policy is rotated by the daily
/// job's work, once, with an audit row; one that is not past it stays, and so does every key under a policy of 0. What was
/// signed under the version before still verifies.
#[test]
fn a_key_past_its_age_is_rotated_once_and_the_others_stay() {
    let dir = std::env::temp_dir().join(format!("moqui-key-age-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let keeper = Keeper::open(&file::path_in(&dir), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    let keeper = Arc::new(keeper);
    let facade = crate::testing::open();
    keyring::with_test_ring(Arc::clone(&keeper), facade.clone(), || {
        let ring = keyring::ring().expect("the test's ring");
        for purpose in [keyring::SESSION, keyring::MCP_STATE] {
            keyring::purpose_versions(&keeper, &facade, purpose).unwrap();
        }
        let old = jiff::Timestamp::from_millisecond(now_millis() - 400 * DAY_MILLIS).unwrap();
        let mut row = facade
            .find(keyring::ENTITY)
            .unwrap()
            .eq("secretKeyringId", Value::string("session.1"))
            .one()
            .unwrap()
            .unwrap();
        // an update leaves the stamp of the creation as it is
        row.delete(&facade).unwrap();
        row.set("createdDate", Value::Timestamp(old));
        row.create(&facade).unwrap();

        let run = |policy: i64| rotate_past(&ring, &facade, now_millis(), policy).unwrap();
        assert_eq!(run(0), (vec![], vec![]), "no policy");
        assert_eq!(run(500), (vec![], vec![]), "not past it yet");
        assert_eq!(run(365), (vec!["session".to_string()], vec![]));
        assert_eq!(run(365), (vec![], vec![]), "the new version is of today");

        let versions = keyring::purpose_versions(&keeper, &facade, keyring::SESSION).unwrap();
        let states: Vec<(&str, bool, bool)> = versions
            .iter()
            .map(|version| {
                (
                    version.key_id.as_str(),
                    version.is_active(),
                    version.is_usable(now_millis()),
                )
            })
            .collect();
        assert!(states.contains(&("session.2", true, true)), "{states:?}");
        assert!(states.contains(&("session.1", false, true)), "{states:?}");
        let audited = facade
            .find("moqui.entity.EntityAuditLog")
            .unwrap()
            .eq("changedEntityName", Value::string(keyring::ENTITY))
            .list()
            .unwrap();
        assert_eq!(audited.len(), 1);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A key that has sealed about as many values as one may is due whatever its age, and one that is no longer written under is
/// not, or it would be rotated each day.
#[test]
fn a_key_near_the_most_values_it_may_seal_is_due() {
    let line = |active: bool| serde_json::json!({"purpose": "field", "overdue": false, "nearLimit": true, "activeNearLimit": active, "versionList": []});
    assert_eq!(due(&[line(true)]), ["field"]);
    assert!(due(&[line(false)]).is_empty());
}

/// A purpose whose rotation waits for the members of a cluster is not rotated again by the next run.
#[test]
fn a_pending_rotation_is_left_to_the_members() {
    let line = |state: &str| serde_json::json!({"purpose": "field", "overdue": true, "versionList": [{"state": "active"}, {"state": state}]});
    assert_eq!(due(&[line(keyring::DECRYPT_ONLY)]), ["field"]);
    assert!(due(&[line(keyring::PENDING)]).is_empty());
}
