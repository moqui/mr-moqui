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

use super::*;

#[test]
fn a_request_names_its_kinds_and_its_reason() {
    let ask = Ask::of(
        &json!({"command": "end-links", "kinds": ["sessions", "issuedAccess"], "dry_run": true, "reason": " a restore "}),
    )
    .unwrap();
    assert_eq!(
        ask,
        Ask {
            kinds: vec!["sessions".to_string(), "issuedAccess".to_string()],
            dry_run: true,
            reason: "a restore".to_string()
        }
    );
    let ends = Ask::of(&json!({"kinds": ["issuedAccess"], "reason": "a restore"})).unwrap();
    assert!(!ends.dry_run, "a run ends unless it asks to count");
    let no_reason = Ask::of(&json!({"kinds": ["issuedAccess"]})).unwrap_err().to_string();
    assert!(no_reason.contains("--reason"), "{no_reason}");
    let no_kind = Ask::of(&json!({"kinds": [], "reason": "a restore"})).unwrap_err();
    assert!(no_kind.to_string().contains("kinds"));
}

/// With no server, the database is opened only when it is there and stopped, by one command at a time, and none is made.
#[test]
fn only_a_stopped_database_that_is_there_is_worked_on_by_one_command_at_a_time() {
    let cluster = std::env::temp_dir().join(format!("moqui-end-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cluster);
    let data = cluster.join("data");
    let refusal = || stopped_cluster(&cluster).unwrap_err().to_string();
    assert!(refusal().contains("there is no database in"));
    assert!(!cluster.exists(), "no directory was made for one");

    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("PG_VERSION"), "18\n").unwrap();
    std::fs::write(data.join("postmaster.pid"), "1\n").unwrap();
    assert!(refusal().contains("is in use"));

    std::fs::remove_file(data.join("postmaster.pid")).unwrap();
    let held = stopped_cluster(&cluster).unwrap();
    assert!(refusal().contains("another command or a start works on"));
    drop(held);
    assert!(stopped_cluster(&cluster).is_ok());
    let _ = std::fs::remove_dir_all(cluster);
}
