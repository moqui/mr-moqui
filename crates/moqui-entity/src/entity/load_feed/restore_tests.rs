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

//! The import of a data snapshot over the in-memory driver, which has no foreign keys: the records that wait for one
//! another are in the tools component's `SnapshotImport.spec.js`, and another instance's keyring in moqui-core's
//! `entity/restore_tests.rs`.

use moqui_lib::object::{to_plain_string, Value};

use super::super::tests::{temp_dir, zip_of};
use super::super::{load_entity_data, LoadOptions, LoadSkipped};
use crate::entity::EntityFacade;

fn restore() -> LoadOptions {
    LoadOptions {
        restore: true,
        ..LoadOptions::default()
    }
}

fn xml(records: &str) -> Vec<u8> {
    format!("<entity-facade-xml>{records}</entity-facade-xml>").into_bytes()
}

fn field(facade: &EntityFacade, entity: &str, key: (&str, &str), name: &str) -> Option<String> {
    let row = facade.find(entity).unwrap().eq(key.0, Value::string(key.1)).one();
    row.unwrap().and_then(|row| row.get(name).map(to_plain_string))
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
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert!(
        loaded.failures[0].location.ends_with("snapshot.zip!s/cut.xml"),
        "{loaded:?}"
    );
    let of = |part: &str| reasons.iter().any(|reason| reason.contains(part));
    assert!(of("1 record of moqui.basic.Uom not loaded: [uomId=U2]"), "{reasons:?}");
    assert!(of("moqui.none.Such is not an entity"), "{reasons:?}");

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

/// The snapshot's number is stored when it is past the one here, whose ids are given out already, and the next id is
/// past both.
#[test]
fn a_sequence_of_a_snapshot_is_only_raised() {
    const SEQUENCE: &str = "moqui.entity.SequenceValueItem";
    let facade = crate::testing::open();
    let next = |name: &str| -> i64 {
        let id = crate::entity::sequence::sequenced_id_primary(&facade, name, None, None).unwrap();
        id.parse().unwrap()
    };
    let ahead = next("spec.Ahead");
    next("spec.Behind");
    let stored = |name: &str| field(&facade, SEQUENCE, ("seqName", name), "seqNum").unwrap();
    let kept = stored("spec.Ahead");
    let (dir, _guard) = temp_dir();
    let path = dir.join("sequences.xml");
    let rows = xml(
        r#"<moqui.entity.SequenceValueItem seqName="spec.Ahead" seqNum="100001"/>
        <moqui.entity.SequenceValueItem seqName="spec.Behind" seqNum="250000"/>
        <moqui.entity.SequenceValueItem seqName="spec.New" seqNum="300000"/>"#,
    );
    std::fs::write(&path, rows).unwrap();
    let loaded = load_entity_data(&facade, path.to_str().unwrap(), &restore()).unwrap();
    assert_eq!((loaded.records, loaded.failures.len()), (3, 0), "{loaded:?}");
    assert_eq!(stored("spec.Ahead"), kept);
    assert!(next("spec.Ahead") > ahead);
    assert_eq!(next("spec.Behind"), 250_001);
    assert_eq!(next("spec.New"), 300_001);
}

/// The job run the import is part of has the first id, as the export's run had in the instance it was taken from.
#[test]
fn the_import_keeps_the_row_of_its_own_job_run() {
    const RUN: &str = "moqui.service.job.ServiceJobRun";
    let facade = crate::testing::open();
    let mut own = facade.make_value(RUN).unwrap();
    own.set("jobRunId", Value::string("100000"));
    own.set("jobName", Value::string("Import"));
    own.create(&facade).unwrap();
    let (dir, _guard) = temp_dir();
    let path = dir.join("runs.xml");
    let rows = xml(r#"<moqui.service.job.ServiceJobRun jobRunId="100000" jobName="Export"/>
        <moqui.service.job.ServiceJobRun jobRunId="100001" jobName="Other"/>"#);
    std::fs::write(&path, rows).unwrap();
    let options = LoadOptions {
        job_run_id: Some("100000".to_string()),
        ..restore()
    };
    let loaded = load_entity_data(&facade, path.to_str().unwrap(), &options).unwrap();
    let name = |id: &str| field(&facade, RUN, ("jobRunId", id), "jobName");
    assert_eq!(
        (name("100000").as_deref(), name("100001").as_deref()),
        (Some("Import"), Some("Other"))
    );
    assert_eq!(loaded.records, 1, "{loaded:?}");
    assert_eq!(
        (loaded.skipped[0].entity_name.as_str(), loaded.skipped[0].records),
        (RUN, 1)
    );
}
