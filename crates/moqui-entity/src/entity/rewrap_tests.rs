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

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{old_format_count, rewrap_audit_copies, rewrap_entity, rewrap_entity_in_pages, V2OnlyStore};
use crate::entity::crypto::{encrypt, CryptConfig};
use crate::entity::exec::{execute_tx, query_tx};
use crate::entity::field_rw::DECRYPT_FAILED;
use crate::entity::EntityFacade;

const SECRET: &str = "moqui.test.TestSecret";

#[derive(Default)]
struct HeldMarks(Mutex<HashSet<String>>);

impl V2OnlyStore for HeldMarks {
    fn is_v2_only(&self, entity: &str) -> bool {
        self.0.lock().unwrap().contains(entity)
    }

    fn mark_v2_only(&self, entity: &str) -> Result<(), Error> {
        self.0.lock().unwrap().insert(entity.to_string());
        Ok(())
    }
}

fn legacy() -> CryptConfig {
    CryptConfig {
        pass: "rewrap-test-pass".to_string(),
        salt: "20201202".to_string(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
    }
}

fn facade_with_marks() -> (EntityFacade, Arc<HeldMarks>) {
    let facade = crate::testing::open();
    facade.set_crypt(legacy(), Vec::new());
    let marks = Arc::new(HeldMarks::default());
    facade.set_v2_only_store(marks.clone());
    (facade, marks)
}

/// A row as Moqui Java left it: the secret in Java's format, written past the facade.
fn put_java_row(facade: &EntityFacade, id: &str, secret: &str) {
    let mut foo = facade.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string(id));
    foo.create_or_update(facade).unwrap();
    let tx = facade.transactions_for(SECRET).unwrap();
    execute_tx(
        &tx,
        "INSERT INTO \"test_secret\" (\"foo_id\", \"secret_text\") VALUES (?, ?)",
        &[Value::string(id), Value::string(encrypt(secret, &legacy()).unwrap())],
    )
    .unwrap();
}

fn stored(facade: &EntityFacade, id: &str) -> String {
    let tx = facade.transactions_for(SECRET).unwrap();
    let rows = query_tx(
        &tx,
        "SELECT \"secret_text\" FROM \"test_secret\" WHERE \"foo_id\" = ?",
        &[Value::string(id)],
    )
    .unwrap();
    rows[0].columns[0].1.as_str().unwrap_or_default().to_string()
}

fn read(facade: &EntityFacade, id: &str) -> Option<String> {
    facade
        .find(SECRET)
        .unwrap()
        .eq("fooId", Value::string(id))
        .use_cache(false)
        .one()
        .unwrap()
        .and_then(|row| row.get("secretText").and_then(Value::as_str).map(str::to_string))
}

/// The rewrap moves every value in a format of Moqui Java to `v2`, page by page, with what a find reads unchanged;
/// the old-format count goes to zero and the entity is marked "v2 only"; a second run writes nothing, so a rewrap that
/// stopped is started again (§4 S1, a rewrap leaves no old rows and survives a restart midway).
#[test]
fn a_rewrap_moves_java_values_to_v2_marks_the_entity_and_runs_again_for_nothing() {
    let (facade, marks) = facade_with_marks();
    for (id, secret) in [("R1", "one"), ("R2", "two"), ("R3", "three")] {
        put_java_row(&facade, id, secret);
    }
    assert_eq!(old_format_count(&facade, SECRET).unwrap(), 3);
    // a stop after the first page: the first run's pages are the second's too
    let first = rewrap_entity_in_pages(&facade, SECRET, 2).unwrap();
    assert_eq!((first.rewrapped, first.skipped, first.old_format_left), (3, 0, 0));
    for (id, secret) in [("R1", "one"), ("R2", "two"), ("R3", "three")] {
        assert!(stored(&facade, id).starts_with("v2:"), "{}", stored(&facade, id));
        assert_eq!(read(&facade, id).as_deref(), Some(secret));
    }
    assert!(marks.is_v2_only(SECRET));
    let again = rewrap_entity(&facade, SECRET).unwrap();
    assert_eq!(again.rewrapped, 0);
}

/// Once an entity is marked "v2 only", a value in a format of Moqui Java put there by a writer of the database is
/// refused, never read as Java's ciphertext or as plaintext, and a rewrap leaves it as it is (§4 S1, a plaintext or an
/// old-format value put in place of a `v2` value is refused, also after a database writer inserts an old-format row).
#[test]
fn an_old_format_value_in_an_entity_marked_v2_only_is_refused() {
    let (facade, marks) = facade_with_marks();
    put_java_row(&facade, "R1", "one");
    assert_eq!(read(&facade, "R1").as_deref(), Some("one"), "read before the mark");
    marks.mark_v2_only(SECRET).unwrap();
    assert_eq!(read(&facade, "R1").as_deref(), Some(DECRYPT_FAILED));
    let tx = facade.transactions_for(SECRET).unwrap();
    execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string("planted plaintext"), Value::string("R1")],
    )
    .unwrap();
    facade.set_crypt_read_plain(true);
    assert_eq!(read(&facade, "R1").as_deref(), Some(DECRYPT_FAILED));
    let report = rewrap_entity(&facade, SECRET).unwrap();
    assert_eq!((report.rewrapped, report.skipped), (0, 1));
    assert_eq!(stored(&facade, "R1"), "planted plaintext");
}

/// A row changed between the rewrap's read and its write is left to the writer that changed it: the rewrap writes a
/// row only if its stored values are still the ones read (§4 S1, a rewrap does not overwrite a concurrent update).
#[test]
fn a_rewrap_does_not_overwrite_a_row_changed_meanwhile() {
    let (facade, _) = facade_with_marks();
    put_java_row(&facade, "R1", "one");
    let keys = facade.field_keys().unwrap().unwrap();
    let pk = vec!["fooId".to_string()];
    let fields = vec!["secretText".to_string(), "lookupToken".to_string()];
    let selected: Vec<String> = pk.iter().chain(fields.iter()).cloned().collect();
    let page = super::read_page(&facade, SECRET, &pk, &fields, &selected, None, 10).unwrap();
    let row = page.into_iter().next().unwrap();
    let set = super::moved_row(&facade, &keys, SECRET, &pk, &fields, &[], &row, false)
        .unwrap()
        .unwrap();
    // another writer stores a new secret meanwhile
    let mut held = facade.make_value(SECRET).unwrap();
    held.set("fooId", Value::string("R1"));
    held.set("secretText", Value::string("newer"));
    held.update(&facade).unwrap();
    let (written, lost) = super::write_page(&facade, SECRET, &pk, vec![(row, set)]).unwrap();
    assert_eq!((written, lost), (0, 1));
    assert_eq!(read(&facade, "R1").as_deref(), Some("newer"));
}

/// An audit copy in a format of Moqui Java, or one bound to the live row's key, is moved to `v2` bound to its own
/// audit row, and opens there (§4 S1, a rewrap leaves no old rows, audit-log values included).
#[test]
fn the_audit_copies_are_rewrapped_to_their_own_audit_row() {
    use crate::entity::field_rw::{open_audit_copy, AuditSide};
    let (facade, _) = facade_with_marks();
    let mut audit = facade.make_value("moqui.entity.EntityAuditLog").unwrap();
    audit.set("auditHistorySeqId", Value::string("A1"));
    audit.set("changedEntityName", Value::string(SECRET));
    audit.set("changedFieldName", Value::string("secretText"));
    audit.set("pkPrimaryValue", Value::string("R1"));
    audit.set("oldValueText", Value::string(encrypt("before", &legacy()).unwrap()));
    audit.set("newValueText", Value::string("_ENCRYPTED_VALUE_NOT_KEPT_:5000"));
    audit.create(&facade).unwrap();
    let report = rewrap_audit_copies(&facade, 10).unwrap();
    assert_eq!((report.rewrapped, report.skipped), (1, 0));
    let row = facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("auditHistorySeqId", Value::string("A1"))
        .one()
        .unwrap()
        .unwrap();
    let old = row.get("oldValueText").and_then(Value::as_str).unwrap();
    assert!(old.starts_with("v2:"), "{old}");
    let opened = open_audit_copy(&facade, SECRET, "secretText", "A1", AuditSide::Old, &[], old).unwrap();
    assert_eq!(opened, "before");
    assert_eq!(
        row.get("newValueText").and_then(Value::as_str),
        Some("_ENCRYPTED_VALUE_NOT_KEPT_:5000")
    );
    let again = rewrap_audit_copies(&facade, 10).unwrap();
    assert_eq!(again.rewrapped, 0);
}

/// Each row of a page is written under a savepoint of its own, released after its write, so one failed write is rolled
/// back alone and does not take the page's other rows with it (on Postgres a failed statement aborts the transaction).
#[test]
fn each_row_of_a_page_is_written_under_its_own_savepoint() {
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    facade.set_crypt(legacy(), Vec::new());
    facade.set_v2_only_store(Arc::new(HeldMarks::default()));
    for (id, secret) in [("S1", "one"), ("S2", "two")] {
        put_java_row(&facade, id, secret);
    }
    tape.lock().unwrap().clear();
    let report = rewrap_entity(&facade, SECRET).unwrap();
    assert_eq!(report.rewrapped, 2);
    let tape = tape.lock().unwrap().clone();
    let writes: Vec<usize> = tape
        .iter()
        .enumerate()
        .filter(|(_, sql)| sql.starts_with("UPDATE \"test_secret\""))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(writes.len(), 2, "{tape:#?}");
    for at in writes {
        assert_eq!(tape[at - 1], "SAVEPOINT moqui_rewrap_row", "{tape:#?}");
        assert_eq!(tape[at + 1], "RELEASE SAVEPOINT moqui_rewrap_row", "{tape:#?}");
    }
}
