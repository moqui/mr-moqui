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
fn java_events_keep_each_precise_source_key_and_replay_without_journaling_payloads() {
    let (set, mut mapper) = frozen("java-events", "events", events::prepare());
    let stamp = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let user = Value::string(SCOPE);
    let source_rows = [
        (
            "user_password_history",
            "user_id",
            "from_date",
            "password",
            "userPasswordHistoryId",
        ),
        (
            "entity_sync_history",
            "entity_sync_id",
            "start_date",
            "error_message",
            "entitySyncHistoryId",
        ),
        (
            "system_message_error",
            "system_message_id",
            "error_date",
            "error_text",
            "systemMessageErrorId",
        ),
    ];
    let mut tables = Vec::new();
    for (name, owner, date, field, _) in source_rows {
        let mapping = set.mappings.iter().find(|m| m.name == name).unwrap();
        assert_eq!(mapping.table.key, [owner, date]);
        let rows = [1001, 1002].map(|us| {
            [
                (owner.to_owned(), user.clone()),
                (date.to_owned(), stamp(us)),
                (field.to_owned(), Value::string("private-test-data")),
                ("last_updated_stamp".to_owned(), stamp(9001)),
            ]
            .into_iter()
            .collect()
        });
        tables.push((mapping.table.clone(), rows.into()));
    }
    let mut source = MemorySource::new(tables);
    let file = File::new();
    let mut journal = file.open(&set, "resumed", true);
    let mut resumed = Sink::default();
    assert!(run(&set, &mut source, &mut journal, &mut mapper, &mut resumed, 1, interrupt).is_err());
    drop(journal);
    let mut journal = file.open(&set, "resumed", false);
    run(
        &set,
        &mut source,
        &mut journal,
        &mut mapper,
        &mut resumed,
        2,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(resumed.rows.len(), 6);
    assert_eq!(resumed.replays, 1);
    for (name, _, _, _, id) in source_rows {
        for us in [1001, 1002] {
            let key = journal.resolve(name, &[user.clone(), stamp(us)]).unwrap().unwrap();
            let identity = key[0].as_str().unwrap();
            assert!(identity.starts_with("JAVA_EV_") && identity.len() <= 40);
            // a rehearsal and the cutover give a row the same ID, so its hash input never changes
            if (name, us) == ("user_password_history", 1001) {
                assert_eq!(identity, "JAVA_EV_b3905b0f0d231a7e0ea57297ef68ff6f");
            }
            let row = &resumed.rows[&encode(&key).unwrap()];
            assert_eq!(row[id], key[0]);
            assert_eq!(row["lastUpdatedStamp"], stamp(9001));
            let payload = match name {
                "user_password_history" => "password",
                "entity_sync_history" => "errorMessage",
                _ => "errorText",
            };
            assert_eq!(row[payload], Value::string("private-test-data"));
        }
    }
    drop(journal);
    let mut second = file.open(&set, "clean", false);
    let mut clean = Sink::default();
    run(&set, &mut source, &mut second, &mut mapper, &mut clean, 1, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, resumed.rows);
    drop(second);
    let bytes = std::fs::read(&file.0).unwrap();
    let payload = b"private-test-data";
    assert!(!bytes.windows(payload.len()).any(|w| w == payload));
}

#[test]
fn redirects_keep_gaps_and_independent_keys_when_their_path_returns() {
    let (set, mut mapper) = frozen("java-aliases", "redirects", events::aliases());
    let table = &set.mappings[0].table;
    let stamp = |ms| Value::Timestamp(jiff::Timestamp::from_millisecond(ms).unwrap());
    let paths = [
        ("", 5, Value::Null, "/root"),
        ("/old", 10, stamp(20), "/first"),
        ("/old", 30, Value::Null, "/next"),
    ];
    let rows = paths.clone().map(|(alias, start, end, path)| {
        table
            .columns
            .iter()
            .cloned()
            .zip([Value::string(alias), stamp(start), end, Value::string(path), stamp(123)])
            .collect()
    });
    let mut source = MemorySource::new(vec![(table.clone(), rows.into())]);
    let file = File::new();
    let mut journal = file.open(&set, "aliases", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(sink.rows.len(), 3);
    for (alias, start, end, path) in paths {
        let key = journal
            .resolve(&table.name, &[Value::string(alias), stamp(start)])
            .unwrap()
            .unwrap();
        let row = &sink.rows[&encode(&key).unwrap()];
        assert_eq!(row["screenPathAliasId"], key[0]);
        assert_eq!(row["screenPath"], Value::string(path));
        assert_eq!(row["thruDate"], end);
    }
}

#[test]
fn scans_keep_their_time_entry_and_dimensions_keep_both_parts_of_the_scope() {
    let (set, mut mapper) = frozen("java-party-facts", "measurements", events::party_facts());
    let at = Value::Timestamp(jiff::Timestamp::from_microsecond(1234).unwrap());
    let owner = Value::string("A");
    let mut source = MemorySource::new(vec![
        (
            set.mappings[0].table.clone(),
            vec![[
                ("party_badge_id".into(), owner.clone()),
                ("scan_date".into(), at.clone()),
                ("time_entry_id".into(), Value::string("clock-in")),
            ]
            .into_iter()
            .collect()],
        ),
        (
            set.mappings[1].table.clone(),
            ["Height", "Width"]
                .map(|kind| {
                    [
                        ("party_id".into(), owner.clone()),
                        ("dimension_date".into(), at.clone()),
                        ("uom_dimension_type_id".into(), Value::string(kind)),
                        ("uom_id".into(), Value::string("LEN_cm")),
                        ("value".into(), Value::Decimal("120.25".parse().unwrap())),
                    ]
                    .into_iter()
                    .collect()
                })
                .into(),
        ),
    ]);
    let file = File::new();
    let mut journal = file.open(&set, "facts", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut journal, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(sink.rows.len(), 3);
    let scan = journal
        .resolve("party_badge_scan", &[owner.clone(), at.clone()])
        .unwrap()
        .unwrap();
    let row = &sink.rows[&encode(&scan).unwrap()];
    assert_eq!(row["partyBadgeScanId"], scan[0]);
    assert_eq!(row["timeEntryId"], Value::string("clock-in"));
    for kind in ["Height", "Width"] {
        let key = journal
            .resolve("party_dimension", &[owner.clone(), Value::string(kind), at.clone()])
            .unwrap()
            .unwrap();
        let row = &sink.rows[&encode(&key).unwrap()];
        assert_eq!(row["partyDimensionId"], key[0]);
        assert_eq!(row["uomDimensionTypeId"], Value::string(kind));
        assert_eq!(row["dimensionDate"], at);
        assert_eq!(row["value"], Value::Decimal("120.25".parse().unwrap()));
    }
}

#[test]
fn a_password_history_keeps_only_hashes_mrs_login_verifies() {
    for (kind, stored, kept) in [
        // no type is no type: the caller gives Java's
        ("", "abc", false),
        ("SHA-256", "abc", true),
        ("sha", "abc", true),
        ("argon2", "$argon2id$v=19$m=65536", true),
        ("", "$argon2id$v=19$m=65536", true),
        ("SHA-512", "abc", false),
        ("MD5", "abc", false),
    ] {
        assert_eq!(events::verifiable(kind, stored), kept, "{kind}");
    }
    let (set, mut mapper) = frozen("java-events", "hashes", events::prepare());
    let t = set
        .mappings
        .iter()
        .find(|m| m.name == "user_password_history")
        .unwrap()
        .table
        .clone();
    let rows = [
        "user_id=U1 from_date=1000 password=abc password_hash_type=SHA-256",
        "user_id=U1 from_date=2000 password=def password_hash_type=SHA-512",
    ];
    let mut tables: Vec<_> = set.mappings.iter().map(|m| (m.table.clone(), Vec::new())).collect();
    tables[0] = (t.clone(), rows.iter().map(|text| named(&t, text)).collect());
    let mut source = MemorySource::new(tables);
    let file = File::new();
    let mut j = file.open(&set, "hashes", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 8, |_| Ok(())).unwrap();
    assert_eq!(sink.rows.len(), 1);
    let stamp = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let key = encode(&[Value::string("U1"), stamp(2000)]).unwrap();
    let sql = "SELECT reason FROM outcome WHERE mapping='user_password_history' AND source_key=?";
    let why: String = j.conn.query_row(sql, [key], |r| r.get(0)).unwrap();
    assert_eq!(why, "password-hash-unverifiable");
}

#[test]
fn a_sites_sign_ins_get_ids_of_their_java_keys_and_never_read_the_password_used() {
    let (set, mut mapper) = frozen("java-logins", "logins", events::logins());
    let t = set.mappings[0].table.clone();
    assert_eq!(t.key, ["user_id", "from_date"]);
    assert!(!t.columns.iter().any(|c| c == "password_used"));
    let rows = [
        "user_id=U1 from_date=1000 thru_date=1500 visit_id=V1 successful_login=Y",
        "user_id=U1 from_date=2000 successful_login=N",
    ];
    let mut source = MemorySource::new(vec![(t.clone(), rows.iter().map(|text| named(&t, text)).collect())]);
    let file = File::new();
    let mut j = file.open(&set, "logins", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    let stamp = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let key = j
        .resolve("user_login_history", &[Value::string("U1"), stamp(1000)])
        .unwrap()
        .unwrap();
    assert!(key[0].as_str().unwrap().starts_with("JAVA_EV_"));
    let row = &sink.rows[&encode(&key).unwrap()];
    assert_eq!(row["userLoginHistoryId"], key[0]);
    assert_eq!(row["visitId"].as_str(), Some("V1"));
    assert_eq!(row["fromDate"], stamp(1000));
    assert_eq!(sink.rows.len(), 2);
}

#[test]
fn a_password_history_of_no_type_has_the_one_javas_conf_gave_it() {
    let (set, mut mapper) = frozen("java-events", "typeless", events::prepare());
    let mut tables: Vec<_> = set.mappings.iter().map(|m| (m.table.clone(), Vec::new())).collect();
    let t = tables[0].0.clone();
    tables[0].1 = vec![named(&t, "user_id=U1 from_date=1000 password=abc")];
    let file = File::new();
    let mut j = file.open(&set, "default", true);
    let mut sink = Sink::default();
    run(
        &set,
        &mut MemorySource::new(tables.clone()),
        &mut j,
        &mut mapper,
        &mut sink,
        8,
        |_| Ok(()),
    )
    .unwrap();
    let row = sink.rows.values().next().unwrap();
    assert_eq!(row["passwordHashType"].as_str(), Some("SHA-256"));
    // a source whose conf hashed with SHA-512, which MR's login does not verify
    let file = File::new();
    let mut j = file.open(&set, "configured", true);
    let mut sink = Sink::default();
    let mut source = Converting::new(MemorySource::new(tables), Zones::default()).with_password_hash_type("SHA-512");
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 8, |_| Ok(())).unwrap();
    assert!(sink.rows.is_empty());
    let why: String = j
        .conn
        .query_row(
            "SELECT reason FROM outcome WHERE mapping='user_password_history'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(why, "password-hash-unverifiable");
}
