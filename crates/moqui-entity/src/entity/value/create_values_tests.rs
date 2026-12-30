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

//! [`EntityFacade::create_values`]: rows inserted several to a statement, each prepared as a create prepares it.

use std::sync::{Arc, Mutex};

use moqui_lib::object::Value;

use crate::entity::crypto::CryptConfig;
use crate::entity::exec::query_tx;
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;

const TEST: &str = "moqui.test.TestEntity";

fn row(facade: &EntityFacade, index: usize) -> EntityValue {
    let mut row = facade.make_value(TEST).unwrap();
    row.set("testId", Value::string(format!("C{index:03}")));
    // a number given as text is converted as a create converts it; every other row leaves the medium out
    row.set("testNumberInteger", Value::string(index.to_string()));
    if index.is_multiple_of(2) {
        row.set("testMedium", Value::string("even"));
    }
    row
}

fn inserts(tape: &Arc<Mutex<Vec<String>>>, from: usize) -> Vec<String> {
    tape.lock().unwrap()[from..]
        .iter()
        .filter(|sql| sql.starts_with("INSERT") && sql.contains("\"test_entity\""))
        .cloned()
        .collect()
}

/// 250 rows go in five statements of 100, 100, 30, 10 and 10 rows, each naming every column a row sets; the rows read
/// back with their fields converted, the medium null where a row set none, and the stamp a create sets.
#[test]
fn rows_go_several_to_a_statement_as_creates_would_write_them() {
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    let rows: Vec<EntityValue> = (0..250).map(|index| row(&facade, index)).collect();
    let from = tape.lock().unwrap().len();
    facade.create_values(TEST, rows).unwrap();
    let inserts = inserts(&tape, from);
    let counts: Vec<usize> = inserts.iter().map(|sql| sql.matches("(?").count()).collect();
    assert_eq!(counts, [100, 100, 30, 10, 10], "{inserts:?}");
    for sql in &inserts {
        assert!(sql.contains("\"test_medium\""), "{sql}");
        assert!(sql.contains("\"last_updated_stamp\""), "{sql}");
    }
    assert_eq!(facade.find(TEST).unwrap().count().unwrap(), 250);
    let odd = facade
        .find(TEST)
        .unwrap()
        .eq("testId", Value::string("C007"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(odd.get("testNumberInteger"), Some(&Value::I64(7)));
    assert!(odd.get("testMedium").is_none_or(Value::is_null), "{odd:?}");
    assert!(odd.get("lastUpdatedStamp").is_some_and(|stamp| !stamp.is_null()));
    let even = facade
        .find(TEST)
        .unwrap()
        .eq("testId", Value::string("C008"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(even.get("testMedium"), Some(&Value::string("even")));
}

/// An encrypted field is sealed in each row as a create seals it, and reads back in the clear.
#[test]
fn encrypted_fields_are_sealed_in_each_row() {
    let facade = crate::testing::open();
    facade.set_crypt(
        CryptConfig {
            pass: "MoquiDefaultPassword:CHANGEME".to_string(),
            salt: "20201202".to_string(),
            iterations: 10,
            algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
        },
        Vec::new(),
    );
    let entity = "moqui.database.DatabaseConnection";
    let rows: Vec<EntityValue> = ["H1", "H2", "H3"]
        .iter()
        .map(|id| {
            let mut row = facade.make_value(entity).unwrap();
            row.set("connectionId", Value::string(*id));
            row.set("password", Value::string(format!("secret of {id}")));
            row
        })
        .collect();
    facade.create_values(entity, rows).unwrap();
    let tx = facade.transactions_for(entity).unwrap();
    let stored = query_tx(
        &tx,
        "SELECT \"password\" FROM \"database_connection\" WHERE \"connection_id\" = ?",
        &[Value::string("H2")],
    )
    .unwrap();
    let stored = stored[0].columns[0].1.as_str().unwrap().to_string();
    assert!(stored.starts_with("v2:"), "{stored}");
    let read = facade
        .find(entity)
        .unwrap()
        .eq("connectionId", Value::string("H2"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(read.get("password").and_then(Value::as_str), Some("secret of H2"));
}

/// A value of another entity is refused, and nothing is written.
#[test]
fn a_value_of_another_entity_is_refused() {
    let facade = crate::testing::open();
    let mut other = facade.make_value("moqui.test.TestEntity").unwrap();
    other.set("testId", Value::string("X"));
    let err = facade
        .create_values("moqui.basic.Enumeration", vec![other])
        .unwrap_err();
    assert!(err.to_string().contains("is not a value of"), "{err}");
    assert_eq!(facade.find(TEST).unwrap().count().unwrap(), 0);
}

/// A row without its primary key fails the call before any statement goes out.
#[test]
fn a_row_without_its_key_fails_the_call() {
    let facade = crate::testing::open();
    let mut keyless = facade.make_value(TEST).unwrap();
    keyless.set("testMedium", Value::string("no key"));
    let rows = vec![row(&facade, 1), keyless];
    assert!(facade.create_values(TEST, rows).is_err());
    assert_eq!(facade.find(TEST).unwrap().count().unwrap(), 0);
}

/// A cached list and count of the entity are cleared by the rows as by their creates: the next cached find sees them.
#[test]
fn the_rows_clear_the_cached_finds() {
    let facade = crate::testing::open();
    let cached_list = || {
        facade
            .find(TEST)
            .unwrap()
            .eq("testMedium", Value::string("even"))
            .use_cache(true)
            .list()
            .unwrap()
            .len()
    };
    let cached_count = || facade.find(TEST).unwrap().use_cache(true).count().unwrap();
    assert_eq!((cached_list(), cached_count()), (0, 0));
    facade
        .create_values(TEST, (0..4).map(|index| row(&facade, index)))
        .unwrap();
    assert_eq!((cached_list(), cached_count()), (2, 4));
}

/// With no transaction, the rows of the statements before one that fails stay, and the cached finds see them.
#[test]
fn a_failed_statement_leaves_the_cached_finds_with_the_rows_before_it() {
    let facade = crate::testing::open();
    let count = |cached: bool| facade.find(TEST).unwrap().use_cache(cached).count().unwrap();
    assert_eq!((count(true), count(false)), (0, 0));
    let rows: Vec<EntityValue> = (0..43).map(|index| row(&facade, index)).collect();
    {
        // of the statements of 30, 10 and 3 rows the second fails
        let _fail = crate::testing::FailTable::after(1, "test_entity");
        assert!(facade.create_values(TEST, rows).is_err());
    }
    assert_eq!((count(true), count(false)), (30, 30));
}

/// In a transaction cache each row is held as its create would hold it, and written at the commit.
#[test]
fn a_transaction_cache_holds_each_row() {
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    let rows: Vec<EntityValue> = (0..3).map(|index| row(&facade, index)).collect();
    let tx = facade.transactions_for(TEST).unwrap();
    tx.run(TransactionAttribute::Cache, None, || {
        let from = tape.lock().unwrap().len();
        facade.create_values(TEST, rows)?;
        assert!(inserts(&tape, from).is_empty(), "held until the commit");
        assert_eq!(facade.find(TEST)?.count()?, 3);
        Ok(())
    })
    .unwrap();
    assert_eq!(facade.find(TEST).unwrap().count().unwrap(), 3);
}

/// With dummy foreign keys each row is created on its own, so a row whose related row is an earlier row of the call
/// finds it there: no dummy is made for it, and it is not written twice.
#[test]
fn with_dummy_foreign_keys_a_row_finds_an_earlier_row_of_the_call() {
    let facade = crate::testing::open();
    facade.set_disable_fk_create(false);
    let _scope = crate::entity::fk_scope(true, false);
    let entity = "moqui.basic.StatusType";
    let status_type = |id: &str, parent: Option<&str>| {
        let mut row = facade.make_value(entity).unwrap();
        row.set("statusTypeId", Value::string(id));
        row.set("description", Value::string(format!("type {id}")));
        if let Some(parent) = parent {
            row.set("parentTypeId", Value::string(parent));
        }
        row
    };
    let rows = vec![
        status_type("ST_PARENT", None),
        status_type("ST_CHILD", Some("ST_PARENT")),
    ];
    facade.create_values(entity, rows).unwrap();
    let parents = facade
        .find(entity)
        .unwrap()
        .eq("statusTypeId", Value::string("ST_PARENT"))
        .list()
        .unwrap();
    assert_eq!(parents.len(), 1, "{parents:?}");
    assert_eq!(
        parents.get(0).unwrap().get("description"),
        Some(&Value::string("type ST_PARENT"))
    );
}

/// Number text as the user's locale writes it is the number, as Java's `convertFromString` reads it with
/// `ec.l10n.parseNumber`: a create and an update of a form's grouped `60,000` store 60000, and text that is not a
/// number stays text (plans/ui-review-system-ai-integrations.md AI-UI-006).
#[test]
fn grouped_number_text_is_the_number_on_a_create_and_an_update() {
    let facade = crate::testing::open();
    let read = |facade: &EntityFacade| {
        facade
            .find(TEST)
            .unwrap()
            .eq("testId", Value::string("G1"))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap()
    };
    let mut row = facade.make_value(TEST).unwrap();
    row.set("testId", Value::string("G1"));
    row.set("testNumberInteger", Value::string("60,000"));
    row.set("testNumberDecimal", Value::string("1,234.50"));
    row.create(&facade).unwrap();
    let stored = read(&facade);
    assert_eq!(stored.get("testNumberInteger"), Some(&Value::I64(60_000)));
    assert_eq!(
        stored.get("testNumberDecimal"),
        Some(&Value::Decimal("1234.5".parse().unwrap()))
    );

    let mut row = read(&facade);
    row.set("testNumberInteger", Value::string("6,100"));
    row.update(&facade).unwrap();
    assert_eq!(read(&facade).get("testNumberInteger"), Some(&Value::I64(6_100)));

    assert_eq!(
        crate::hooks::basic_convert(&Value::string("abc"), "Long").value,
        Value::string("abc")
    );
    assert_eq!(
        crate::hooks::basic_convert(&Value::string("1,800.0"), "Long").value,
        Value::I64(1_800)
    );
}

#[test]
fn creation_stamps_are_insert_only_for_bulk_create_store_and_historical_rows() {
    const STATUS: &str = "moqui.resource.GitCommitStatus";
    let facade = crate::testing::open();
    let make = |id: &str| {
        let mut record = facade.make_value(STATUS).unwrap();
        record.set("commitStatusId", Value::string(id));
        record.set("stateCode", Value::string("started"));
        record
    };
    let read = |id: &str| {
        facade
            .find(STATUS)
            .unwrap()
            .eq("commitStatusId", Value::string(id))
            .one()
            .unwrap()
            .unwrap()
    };
    let mut history = make("unknown");
    history.set("createdDate", Value::Null);
    history.set("createdByUserId", Value::Null);
    let mut trusted = make("known");
    trusted.set("createdDate", Value::I64(123_000));
    trusted.set("createdByUserId", Value::string("original"));
    facade.create_values(STATUS, [make("bulk"), history, trusted]).unwrap();
    make("direct").create(&facade).unwrap();
    make("store").create_or_update(&facade).unwrap();
    for id in ["direct", "store", "bulk", "known", "unknown"] {
        let before = read(id);
        let stamp = |row: &EntityValue, name: &str| row.get(name).cloned().unwrap_or(Value::Null);
        let created = stamp(&before, "createdDate");
        let creator = stamp(&before, "createdByUserId");
        match id {
            "known" => {
                assert_eq!(
                    created,
                    moqui_lib::object::basic_convert(&Value::I64(123_000), "Timestamp").value
                );
                assert_eq!(creator, Value::string("original"));
            }
            "unknown" => assert!(created.is_null() && creator.is_null()),
            _ => {
                assert!(!created.is_null() && creator.is_null());
                assert_eq!(created, stamp(&before, "lastUpdatedStamp"));
            }
        }
        for (index, mut edit) in [make(id), before].into_iter().enumerate() {
            edit.set("createdDate", Value::I64(500_000));
            edit.set("createdByUserId", Value::string("replacement"));
            edit.set("stateCode", Value::string(index.to_string()));
            edit.create_or_update(&facade).unwrap();
            let after = read(id);
            assert_eq!(after.get("stateCode"), Some(&Value::string(index.to_string())));
            assert_eq!(stamp(&after, "createdDate"), created);
            assert_eq!(stamp(&after, "createdByUserId"), creator);
        }
    }
}

/// An import never invents who did a thing or when: the source's empty field is not the import's user or time.
#[test]
fn a_field_the_source_left_empty_gets_no_default_from_a_trusted_snapshot() {
    const ALIAS: &str = "moqui.screen.ScreenPathAlias";
    let facade = crate::testing::open();
    let create = |id: &str, given: bool| {
        let mut row = facade.make_value(ALIAS).unwrap();
        row.set("screenPathAliasId", Value::string(id));
        if given {
            row.set("fromDate", Value::Null);
        }
        facade.create_values(ALIAS, [row]).unwrap();
        let saved = facade.find(ALIAS).unwrap().eq("screenPathAliasId", Value::string(id));
        let saved = saved.use_cache(false).one().unwrap().unwrap();
        saved.get("fromDate").is_some_and(|date| !date.is_null())
    };
    assert!(create("ordinary", true), "an ordinary create fills an empty field");
    let _import = crate::entity::WriteSwitches {
        preserve_source_stamps: true,
        ..Default::default()
    }
    .enter();
    assert!(!create("imported", true));
    assert!(
        create("added", false),
        "a field the import does not know has its default"
    );
}

#[test]
fn only_a_deferred_snapshot_link_keeps_the_historical_stamp_on_update() {
    const STATUS: &str = "moqui.resource.GitCommitStatus";
    let facade = crate::testing::open();
    let read = |id: &str| {
        facade
            .find(STATUS)
            .unwrap()
            .eq("commitStatusId", Value::string(id))
            .one()
            .unwrap()
            .unwrap()
    };
    for (id, stamp) in [("known", Value::I64(123_000)), ("unknown", Value::Null)] {
        let guard = crate::entity::WriteSwitches {
            preserve_source_stamps: true,
            ..Default::default()
        }
        .enter();
        let mut record = facade.make_value(STATUS).unwrap();
        record.set("commitStatusId", Value::string(id));
        record.set("stateCode", Value::string("original"));
        record.set("lastUpdatedStamp", stamp);
        facade.create_values(STATUS, [record]).unwrap();
        let mut loaded = read(id);
        let before = loaded.get("lastUpdatedStamp").cloned();
        // an ordinary update in the import's scope advances the stamp; only the link's own update keeps it
        let mut other = facade.make_value(STATUS).unwrap();
        other.set("commitStatusId", Value::string(format!("{id}-other")));
        other.set("stateCode", Value::string("original"));
        other.set("lastUpdatedStamp", Value::I64(123_000));
        facade.create_values(STATUS, [other]).unwrap();
        let mut repaired = read(&format!("{id}-other"));
        let original = repaired.get("lastUpdatedStamp").cloned();
        repaired.set("stateCode", Value::string("repaired"));
        repaired.update(&facade).unwrap();
        assert_ne!(read(&format!("{id}-other")).get("lastUpdatedStamp").cloned(), original);
        let link = crate::entity::WriteSwitches {
            keep_update_stamps: true,
            ..Default::default()
        }
        .enter();
        loaded.set("stateCode", Value::string("linked"));
        loaded.update(&facade).unwrap();
        drop(link);
        drop(guard);
        let mut linked = read(id);
        assert_eq!(linked.get("stateCode"), Some(&Value::string("linked")));
        assert_eq!(linked.get("lastUpdatedStamp"), before.as_ref());
        linked.set("stateCode", Value::string("changed"));
        linked.update(&facade).unwrap();
        assert_ne!(read(id).get("lastUpdatedStamp"), before.as_ref());
    }
}
