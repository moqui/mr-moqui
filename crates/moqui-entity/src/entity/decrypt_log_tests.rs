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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use moqui_db::model::FieldAudit;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{DecryptLog, DecryptRead};
use crate::entity::crypto::CryptConfig;
use crate::entity::field_rw::decrypt_failed;
use crate::entity::EntityFacade;

/// One read as the log was told it: the entity, field, record, key version, mode and HMAC.
type Told = (String, String, String, String, FieldAudit, Option<String>);

/// What the log was told.
#[derive(Default)]
struct Kept {
    reads: Mutex<Vec<Told>>,
    down: AtomicBool,
}

impl DecryptLog for Kept {
    fn record(&self, read: &DecryptRead<'_>) -> Result<(), Error> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::new("down"));
        }
        self.reads.lock().unwrap().push((
            read.entity.to_string(),
            read.field.to_string(),
            read.pk.join(","),
            read.key_id.to_string(),
            read.audit,
            read.value_hmac.clone(),
        ));
        Ok(())
    }
}

const ENTITY: &str = "moqui.test.TestAuditedSecret";

fn held() -> (EntityFacade, Arc<Kept>) {
    let facade = crate::testing::open();
    facade.set_crypt(
        CryptConfig {
            pass: "decrypt-log-pass".to_string(),
            salt: "20201202".to_string(),
            iterations: 10,
            algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
        },
        Vec::new(),
    );
    let mut row = facade.make_value(ENTITY).unwrap();
    row.set("auditedId", Value::string("A1"));
    for (field, text) in [
        ("loggedText", "logged"),
        ("requiredText", "required"),
        ("countedText", "counted"),
        ("tokenText", "a long random token"),
    ] {
        row.set(field, Value::string(text));
    }
    row.create(&facade).unwrap();
    let kept = Arc::new(Kept::default());
    facade.set_decrypt_log(kept.clone());
    (facade, kept)
}

fn read(facade: &EntityFacade, field: &str) -> String {
    let row = facade
        .find(ENTITY)
        .unwrap()
        .eq("auditedId", Value::string("A1"))
        .one()
        .unwrap()
        .unwrap();
    row.get(field).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// Each read of an encrypted field tells the log the entity, the field, the record and the key version, never the
/// value; a field marked `audit-hmac` an HMAC of it, any other none (§3.10, §4 S13).
#[test]
fn a_read_tells_the_log_its_record_and_key_never_the_value() {
    let (facade, kept) = held();
    assert_eq!(read(&facade, "loggedText"), "logged");
    assert_eq!(read(&facade, "tokenText"), "a long random token");
    let reads = kept.reads.lock().unwrap().clone();
    assert_eq!(reads.len(), 2, "{reads:?}");
    let (entity, field, pk, key_id, audit, hmac) = &reads[0];
    assert_eq!(
        (entity.as_str(), field.as_str(), pk.as_str()),
        (ENTITY, "loggedText", "A1")
    );
    assert!(key_id.starts_with('p'), "{key_id}");
    assert_eq!(*audit, FieldAudit::Log);
    assert!(hmac.is_none());
    let token_hmac = reads[1].5.clone().expect("an HMAC for an audit-hmac field");
    assert!(!token_hmac.contains("a long random token"), "{token_hmac}");
    assert!(token_hmac.starts_with(&format!("{key_id}:")), "{token_hmac}");
}

/// A find that reads no encrypted field tells the log nothing; two reads of one cached row are two lines.
#[test]
fn only_a_read_of_the_field_is_logged_and_each_read_is_one() {
    let (facade, kept) = held();
    let first = facade
        .find(ENTITY)
        .unwrap()
        .eq("auditedId", Value::string("A1"))
        .use_cache(true)
        .one()
        .unwrap()
        .unwrap();
    assert!(kept.reads.lock().unwrap().is_empty());
    let second = facade
        .find(ENTITY)
        .unwrap()
        .eq("auditedId", Value::string("A1"))
        .use_cache(true)
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(first.get("loggedText").and_then(Value::as_str), Some("logged"));
    assert_eq!(second.get("loggedText").and_then(Value::as_str), Some("logged"));
    assert_eq!(kept.reads.lock().unwrap().len(), 2);
}

/// With the log down, a field marked `audit="required"` is not read; any other is, and the log counts its gap
/// (the framework's log, `secret_log`); a counted field is told as counted.
#[test]
fn a_required_field_is_not_read_without_its_line() {
    let (facade, kept) = held();
    assert_eq!(read(&facade, "countedText"), "counted");
    assert_eq!(kept.reads.lock().unwrap()[0].4, FieldAudit::Count);
    kept.down.store(true, Ordering::SeqCst);
    assert_eq!(read(&facade, "requiredText"), decrypt_failed());
    assert_eq!(read(&facade, "loggedText"), "logged");
    kept.down.store(false, Ordering::SeqCst);
    assert_eq!(read(&facade, "requiredText"), "required");
}
