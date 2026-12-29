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

use super::{
    first_old_value, old_format_audit_count, old_format_count, rewrap_all, rewrap_audit_copies, rewrap_entity,
    rewrap_entity_in_pages, OldValue, V2OnlyStore,
};
use crate::entity::crypto::{encrypt, CryptConfig};
use crate::entity::exec::{execute_tx, query_tx};
use crate::entity::field_rw::decrypt_failed;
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

/// A facade a migration runs on: it reads Java's formats (`crypt-read-java`).
fn facade_with_marks() -> (EntityFacade, Arc<HeldMarks>) {
    let facade = crate::testing::open();
    facade.set_crypt(legacy(), Vec::new());
    facade.set_crypt_read_java(true);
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
    assert_eq!(read(&facade, "R1").as_deref(), Some(decrypt_failed()));
    let tx = facade.transactions_for(SECRET).unwrap();
    execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string("planted plaintext"), Value::string("R1")],
    )
    .unwrap();
    facade.set_crypt_read_plain(true);
    assert_eq!(read(&facade, "R1").as_deref(), Some(decrypt_failed()));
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
    facade.set_crypt_read_java(true);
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

/// The stored text of `id`'s secret replaced past the facade, as a database moved from Moqui Java holds it.
fn put_stored(facade: &EntityFacade, id: &str, text: &str) {
    let tx = facade.transactions_for(SECRET).unwrap();
    execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string(text), Value::string(id)],
    )
    .unwrap();
}

/// By default (`crypt-read-java` off) a value in any format of Moqui Java is refused: it reads as the failed placeholder,
/// never as nothing, a write that carries the placeholder is refused, a write of another field and a rewrap leave the
/// value as it is stored, and it is found again once a migration turns the setting on (ASVS 11.3.1 to 11.3.3). A `v2`
/// value beside it reads all along. It does not show the start's error, which `java_formats.rs` of moqui-host does.
#[test]
fn a_java_value_is_refused_by_default_and_kept_until_a_migration_reads_it() {
    use base64::engine::general_purpose::URL_SAFE;
    use base64::Engine;
    let (facade, marks) = facade_with_marks();
    facade.set_crypt_read_java(false);
    let mut des = legacy();
    des.salt = "SkcorIuqom".to_string();
    des.algorithm = "PBEWithMD5AndDES".to_string();
    facade.set_crypt(legacy(), vec![des.clone()]);
    let aes = encrypt("one", &legacy()).unwrap();
    let hex: String = URL_SAFE
        .decode(&aes[1..])
        .unwrap()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let forms = [
        ("J1", aes, "one"),
        ("J2", encrypt("two", &des).unwrap(), "two"),
        ("J3", hex, "one"),
    ];
    for (id, stored, _) in &forms {
        put_java_row(&facade, id, "placeholder");
        put_stored(&facade, id, stored);
    }
    put_java_row(&facade, "V1", "placeholder");
    let mut current = facade.make_value(SECRET).unwrap();
    current.set("fooId", Value::string("V1"));
    current.set("secretText", Value::string("written here"));
    current.update(&facade).unwrap();

    for (id, was, _) in &forms {
        assert_eq!(read(&facade, id).as_deref(), Some(decrypt_failed()), "{id}");
        // the placeholder written back: nothing changed, so an update writes nothing; put in another row it is refused
        let mut back = facade.make_value(SECRET).unwrap();
        back.set("fooId", Value::string(*id));
        back.set("secretText", Value::string(decrypt_failed()));
        back.update(&facade).unwrap();
        assert_eq!(&stored(&facade, id), was, "{id}");
        back.set("fooId", Value::string("V1"));
        let err = back.update(&facade).unwrap_err();
        assert!(err.message().contains("prevent data loss"), "{err}");
        // another field of the row is written, and the refused one stays
        let mut row = facade.make_value(SECRET).unwrap();
        row.set("fooId", Value::string(*id));
        row.set("lookupToken", Value::string("found-by-this"));
        row.update(&facade).unwrap();
        assert_eq!(&stored(&facade, id), was, "{id}");
    }
    assert_eq!(read(&facade, "V1").as_deref(), Some("written here"));

    // a rewrap with the setting off (a key rotation's) moves none of them and marks nothing, also while plain text is
    // read: a hex value may be Java's ciphertext, and sealing it as text would lose it
    facade.set_crypt_read_plain(true);
    let report = rewrap_entity(&facade, SECRET).unwrap();
    assert_eq!((report.rewrapped, report.skipped, report.old_format_left), (0, 3, 3));
    facade.set_crypt_read_plain(false);
    assert!(!marks.is_v2_only(SECRET));
    for (id, was, _) in &forms {
        assert_eq!(&stored(&facade, id), was, "{id}");
    }

    // the migration: on, each reads; the rewrap moves them; off again, each still reads
    facade.set_crypt_read_java(true);
    for (id, _, plain) in &forms {
        assert_eq!(read(&facade, id).as_deref(), Some(*plain), "{id}");
    }
    let report = rewrap_entity(&facade, SECRET).unwrap();
    assert_eq!((report.rewrapped, report.skipped, report.old_format_left), (3, 0, 0));
    facade.set_crypt_read_java(false);
    for (id, _, plain) in &forms {
        assert_eq!(read(&facade, id).as_deref(), Some(*plain), "{id}");
    }
    assert!(marks.is_v2_only(SECRET));
}

/// What the start of a server looks for: the first value in a format of Moqui Java, or in plain text and said to be, in
/// an entity or in the audit log; not a copy too long to keep, a `v2` value, or an entity marked "v2 only".
#[test]
fn the_first_old_value_is_found_with_what_it_is() {
    let (facade, marks) = facade_with_marks();
    assert_eq!(first_old_value(&facade).unwrap(), None);
    let old = |audit_copy, java| {
        Some(OldValue {
            entity: SECRET.to_string(),
            field: "secretText".to_string(),
            audit_copy,
            java,
        })
    };
    let audit = |id: &str, before: &str, after: &str| {
        let mut audit = facade.make_value("moqui.entity.EntityAuditLog").unwrap();
        audit.set("auditHistorySeqId", Value::string(id));
        audit.set("changedEntityName", Value::string(SECRET));
        audit.set("changedFieldName", Value::string("secretText"));
        audit.set("pkPrimaryValue", Value::string("R1"));
        audit.set("oldValueText", Value::string(before));
        audit.set("newValueText", Value::string(after));
        audit.create(&facade).unwrap();
    };
    audit(
        "A1",
        "_ENCRYPTED_VALUE_NOT_KEPT_:6000",
        "_ENCRYPTED_VALUE_NOT_KEPT_:5000",
    );
    assert_eq!(first_old_value(&facade).unwrap(), None);
    audit(
        "A2",
        "_ENCRYPTED_VALUE_NOT_KEPT_:6000",
        &encrypt("after", &legacy()).unwrap(),
    );
    assert_eq!(old_format_audit_count(&facade).unwrap(), 1);
    assert_eq!(first_old_value(&facade).unwrap(), old(true, true));

    put_java_row(&facade, "R1", "one");
    assert_eq!(first_old_value(&facade).unwrap(), old(false, true));
    let tx = facade.transactions_for(SECRET).unwrap();
    execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string("never encrypted"), Value::string("R1")],
    )
    .unwrap();
    assert_eq!(first_old_value(&facade).unwrap(), old(false, false));
    marks.mark_v2_only(SECRET).unwrap();
    assert_eq!(first_old_value(&facade).unwrap(), old(true, true));

    marks.0.lock().unwrap().clear();
    execute_tx(&tx, "DELETE FROM \"test_secret\"", &[]).unwrap();
    let _ = rewrap_all(&facade, "");
    assert_eq!(old_format_audit_count(&facade).unwrap(), 0);
    assert_eq!(first_old_value(&facade).unwrap(), None);
}
