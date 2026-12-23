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

//! The import of a data snapshot over the in-memory driver, which has no foreign keys: the look-ups run when an entity is
//! marked as one whose records waited. The whole import on Postgres, its foreign keys, sequences and histories among it, is the tools
//! component's `SnapshotImport.spec.js`, and another instance's keyring moqui-core's `entity/restore_tests.rs`.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::object::{to_plain_string, Value};

use super::super::tests::{temp_dir, zip_of};
use super::super::{load_entity_data, LoadOptions, LoadResult, LoadSkipped};
use super::{Held, Record, Restore};
use crate::entity::sensitive::{snapshot_keeps_row, snapshot_left_out, SNAPSHOT_KEPT_ENTITY_KEYS};
use crate::entity::EntityFacade;

const STATUS_TYPE: &str = "moqui.basic.StatusType";

fn restore() -> LoadOptions {
    LoadOptions {
        restore: true,
        ..LoadOptions::default()
    }
}

fn xml(records: &str) -> Vec<u8> {
    format!("<entity-facade-xml>{records}</entity-facade-xml>").into_bytes()
}

/// The import of a snapshot of one file with `records`.
fn import(facade: &EntityFacade, records: &str) -> LoadResult {
    let (dir, _guard) = temp_dir();
    let path = dir.join("snapshot.xml");
    std::fs::write(&path, xml(records)).unwrap();
    load_entity_data(facade, path.to_str().unwrap(), &restore()).unwrap()
}

fn field(facade: &EntityFacade, entity: &str, key: (&str, &str), name: &str) -> Option<String> {
    let row = facade.find(entity).unwrap().eq(key.0, Value::string(key.1)).one();
    row.unwrap().and_then(|row| row.get(name).map(to_plain_string))
}

/// Status types, each with its parent, written by a restore that looks up their foreign keys and keeps at most `most`
/// bytes of waiting records.
fn import_status_types(facade: &EntityFacade, rows: &[(String, Option<String>)], text: &str, most: usize) -> Restore {
    let mut restoring = Restore {
        waiting_most: most,
        ..Restore::default()
    };
    restoring.linked.insert(STATUS_TYPE.to_string());
    for (id, parent) in rows {
        let mut fields = BTreeMap::new();
        fields.insert(Arc::from("statusTypeId"), Value::string(id));
        fields.insert(Arc::from("description"), Value::string(text));
        if let Some(parent) = parent {
            fields.insert(Arc::from("parentTypeId"), Value::string(parent));
        }
        let record = Record {
            entity: STATUS_TYPE.to_string(),
            fields,
            children: Vec::new(),
        };
        restoring.add(facade, &restore(), Held { record, csv: false });
    }
    restoring.finish(facade, &restore());
    restoring
}

#[test]
fn a_snapshot_loads_past_what_it_cannot_load_and_names_it() {
    const UOM: &str = "moqui.basic.Uom";
    let connection = xml(
        r#"<moqui.database.DatabaseConnection connectionId="C1" host="db.example.invalid"/>
        <moqui.database.DatabaseConnection connectionId="C2"/>"#,
    );
    let uoms = xml(r#"<moqui.basic.Uom uomId="U1" description="one"/>
        <moqui.basic.Uom uomId="U2" fractionDigits="many"/>
        <moqui.none.Such suchId="S1"/>
        <create-moqui.server.HttpSession sessionId="H2"/>
        <update-moqui.basic.Uom uomId="U1" description="by a service"/>
        <moqui.basic.Uom uomId="U3" description="three"/>"#);
    let cut = b"<entity-facade-xml><moqui.basic.Uom uomId=\"U4\" description=\"four\"/><moqui.basic.Uom ".to_vec();
    let sessions = xml(r#"<moqui.server.HttpSession sessionId="H1"/>"#);
    let last = xml(r#"<moqui.basic.EnumerationType enumTypeId="T1" description="last"/>"#);
    let (dir, _guard) = temp_dir();
    let path = dir.join("snapshot.zip");
    let entries: [(&str, &[u8]); 5] = [
        ("s/connection.xml", &connection),
        ("s/uom.xml", &uoms),
        ("s/cut.xml", &cut),
        ("s/session.xml", &sessions),
        ("s/last.xml", &last),
    ];
    std::fs::write(&path, zip_of(&entries, zip::CompressionMethod::Stored)).unwrap();

    let facade = crate::testing::open();
    let loaded = load_entity_data(&facade, path.to_str().unwrap(), &restore()).unwrap();
    assert_eq!(loaded.records, 4, "{loaded:?}");
    for (id, description) in [("U1", "one"), ("U3", "three"), ("U4", "four")] {
        assert_eq!(
            field(&facade, UOM, ("uomId", id), "description").as_deref(),
            Some(description)
        );
    }
    let kind = field(
        &facade,
        "moqui.basic.EnumerationType",
        ("enumTypeId", "T1"),
        "description",
    );
    assert_eq!(kind.as_deref(), Some("last"));
    assert_eq!(field(&facade, UOM, ("uomId", "U2"), "uomId"), None);

    let reasons: Vec<&str> = loaded.failures.iter().map(|failure| failure.reason.as_str()).collect();
    assert_eq!(reasons.len(), 5, "{reasons:?}");
    assert!(
        loaded.failures[0].location.ends_with("snapshot.zip!s/cut.xml"),
        "{loaded:?}"
    );
    let of = |part: &str| reasons.iter().any(|reason| reason.contains(part));
    assert!(of("1 record of moqui.basic.Uom not loaded: [uomId=U2]"), "{reasons:?}");
    assert!(of("moqui.none.Such is not an entity"), "{reasons:?}");
    // U1 is as its record has it
    assert!(
        of("1 element of the service update#moqui.basic.Uom not run"),
        "{reasons:?}"
    );
    assert!(
        of("1 element of the service create#moqui.server.HttpSession not run"),
        "{reasons:?}"
    );

    let rule = |entity_name: &str, records: u64, reason: &str| LoadSkipped {
        entity_name: entity_name.to_string(),
        records,
        reason: reason.to_string(),
    };
    let expected = vec![
        rule("moqui.database.DatabaseConnection", 2, "only its own services write it"),
        rule(
            "moqui.server.HttpSession",
            1,
            "it is the running state of the instance the snapshot was taken from",
        ),
    ];
    assert_eq!(loaded.skipped, expected);

    // any other load of the same file is one transaction that fails, as before
    let other = crate::testing::open();
    assert!(load_entity_data(&other, path.to_str().unwrap(), &LoadOptions::default()).is_err());
    assert_eq!(field(&other, UOM, ("uomId", "U1"), "uomId"), None);
}

/// The lists name entities there are; nothing loaded has a left-out record in its key, so no row fails for its owner.
#[test]
fn the_rules_name_entities_and_leave_out_the_children_of_what_is_left_out() {
    let facade = crate::testing::open();
    let names: Vec<String> = facade.with_model(|model| {
        let entities = model.entities().iter().filter(|entity| !entity.is_view);
        entities.map(|entity| entity.full_name.clone()).collect()
    });
    // the audit of the dev-aide component, whose definitions this test has not
    for key in SNAPSHOT_KEPT_ENTITY_KEYS.iter().filter(|key| **key != "devaideaudit") {
        let there = |name: &String| {
            name.rsplit('.')
                .next()
                .is_some_and(|simple| simple.eq_ignore_ascii_case(key))
        };
        assert!(names.iter().any(there), "no entity {key}");
    }
    for name in [
        "moqui.entity.EntityAuditLog",
        "moqui.security.UserLoginHistory",
        "moqui.security.SecretAccessLog",
    ] {
        assert!(snapshot_keeps_row(&facade, name), "{name}");
    }
    assert!(!snapshot_keeps_row(&facade, STATUS_TYPE));
    let mut orphans = Vec::new();
    for name in names.iter().filter(|name| snapshot_left_out(&facade, name).is_none()) {
        let owners = facade.with_entity(name, |entity, _, model| {
            let mut owners = Vec::new();
            for relationship in &entity.relationships {
                let related = model.entity(&relationship.related)?;
                let own_keys: Vec<&str> = if relationship.key_map.is_empty() {
                    related.pk_field_names()
                } else {
                    relationship.key_map.iter().map(|key| key.field_name.as_str()).collect()
                };
                let pks = entity.pk_field_names();
                if relationship.relationship_type == "one"
                    && !relationship.is_auto_reverse
                    && own_keys.iter().all(|key| pks.contains(key))
                {
                    owners.push(related.full_name.clone());
                }
            }
            Ok(owners)
        });
        for owner in owners.unwrap() {
            if snapshot_left_out(&facade, &owner).is_some() {
                orphans.push(format!("{name} of {owner}"));
            }
        }
    }
    assert!(orphans.is_empty(), "{orphans:?}");
}

/// A chain of parents in an order in which nearly every record comes before its own: each is read once, and tried once
/// more when its parent is in.
#[test]
fn records_that_wait_for_one_another_are_each_tried_twice_at_most() {
    const LENGTH: usize = 700;
    let facade = crate::testing::open();
    let rows: Vec<(String, Option<String>)> = (0..LENGTH)
        // 211 has no factor in common with the length, so this is every one of them once
        .map(|at| at * 211 % LENGTH)
        .map(|at| (format!("C{at}"), at.checked_sub(1).map(|parent| format!("C{parent}"))))
        .collect();
    let restoring = import_status_types(&facade, &rows, "c", super::WAITING_BYTES);
    let count = facade.find(STATUS_TYPE).unwrap().count().unwrap();
    assert_eq!((restoring.records, count), (700, 700));
    assert!(restoring.failed.is_empty());
    assert!(
        restoring.tries <= 2 * LENGTH,
        "{} tries of {LENGTH} records",
        restoring.tries
    );
}

/// Past the most it may hold a record that would wait fails, and says why; the others go on waiting.
#[test]
fn the_records_that_wait_have_a_bound_in_bytes() {
    let facade = crate::testing::open();
    let mut rows: Vec<(String, Option<String>)> =
        (0..20).map(|at| (format!("W{at}"), Some("LATE".to_string()))).collect();
    rows.push(("LATE".to_string(), None));
    // each about 10 kB, so five of them wait
    let restoring = import_status_types(&facade, &rows, &"x".repeat(10_000), 55_000);
    assert_eq!(restoring.records, 6);
    let result = restoring.result(Vec::new());
    assert_eq!((result.failures.len(), result.failures[0].records), (1, 15));
    let reason = &result.failures[0].reason;
    assert!(
        reason.starts_with("15 records of moqui.basic.StatusType not loaded: [statusTypeId=W5]"),
        "{reason}"
    );
    assert!(
        reason.contains("the most an import keeps: import the snapshot again"),
        "{reason}"
    );
}

/// A record that is refused takes the ones nested in it along: all are counted, and the one at fault is named.
#[test]
fn a_nested_record_that_fails_is_named_and_the_others_with_it_counted() {
    let facade = crate::testing::open();
    let mut records = r#"<moqui.basic.EnumerationType enumTypeId="T1" description="parent">"#.to_string();
    for at in 0..30 {
        let number = if at == 17 { "many".to_string() } else { at.to_string() };
        records.push_str(&format!(r#"<enums enumId="E{at}" sequenceNum="{number}"/>"#));
    }
    records
        .push_str(r#"</moqui.basic.EnumerationType><moqui.basic.EnumerationType enumTypeId="T2" description="next"/>"#);
    let loaded = import(&facade, &records);
    assert_eq!((loaded.records, loaded.failures.len()), (1, 1), "{loaded:?}");
    assert_eq!(loaded.failures[0].records, 31);
    let reason = &loaded.failures[0].reason;
    assert!(reason
        .starts_with("1 record of moqui.basic.EnumerationType, with the 30 nested in it, not loaded: [enumTypeId=T1]"));
    assert!(reason.contains("moqui.basic.Enumeration [enumId=E17]"), "{reason}");
}

/// Only the first records of an entity are logged, and only so many reasons are told: the failure says which it is.
#[test]
fn a_failure_says_what_the_server_log_has_of_the_rest() {
    let mut restoring = Restore::default();
    for at in 0..12 {
        restoring.fail("moqui.basic.Uom", &format!("[uomId=U{at}]"), 0, &format!("reason {at}"));
    }
    for at in 0..120 {
        restoring.fail(
            "moqui.basic.Enumeration",
            &format!("[enumId=E{at}]"),
            0,
            &format!("reason {at}"),
        );
    }
    let result = restoring.result(Vec::new());
    let reason = |at: usize| result.failures[at].reason.as_str();
    assert!(
        reason(1).ends_with("and 7 more for other reasons (in the server log)"),
        "{}",
        reason(1)
    );
    assert!(reason(0).ends_with("and 115 more for other reasons (the server log has the first 100 records)"));
}

/// The ids this process reserved before the import are below the snapshot's number: the next one is past it. (That a
/// number is never lowered is `SnapshotImport.spec.js`: this driver keeps the higher of two by itself.)
#[test]
fn the_ids_reserved_before_a_sequence_of_a_snapshot_are_dropped() {
    let facade = crate::testing::open();
    let next = |name: &str| -> i64 {
        let id = crate::entity::sequence::sequenced_id_primary(&facade, name, None, None).unwrap();
        id.parse().unwrap()
    };
    next("spec.Behind");
    let rows = r#"<moqui.entity.SequenceValueItem seqName="spec.Behind" seqNum="250000"/>
        <moqui.basic.EnumerationType enumTypeId="T1"><moqui.entity.SequenceValueItem seqName="spec.New" seqNum="300000"/>
        </moqui.basic.EnumerationType>"#;
    let loaded = import(&facade, rows);
    assert_eq!((loaded.records, loaded.failures.len()), (3, 0), "{loaded:?}");
    assert_eq!(next("spec.Behind"), 250_001);
    assert_eq!(next("spec.New"), 300_001);
}
