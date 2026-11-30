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
use moqui_lib::object::to_plain_string;

use crate::entity::crypto::CryptConfig;
use crate::entity::field_rw::DECRYPT_FAILED;

const AUDITED: &str = "moqui.test.TestAuditedSecret";

fn logged() -> (EntityFacade, Arc<SecretLog>) {
    let facade = crate::testing::open();
    facade.set_crypt(
        CryptConfig {
            pass: "secret-log-pass".to_string(),
            salt: "20201202".to_string(),
            iterations: 10,
            algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
        },
        Vec::new(),
    );
    let mut row = facade.make_value(AUDITED).unwrap();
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
    let log = install(&facade);
    (facade, log)
}

fn read(facade: &EntityFacade, field: &str) -> String {
    facade
        .find(AUDITED)
        .unwrap()
        .eq("auditedId", Value::string("A1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap()
        .get(field)
        .map(to_plain_string)
        .unwrap_or_default()
}

/// The rows of `kind` in the log.
fn rows(facade: &EntityFacade, kind: &str) -> Vec<crate::entity::EntityValue> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(ENTITY)
        .unwrap()
        .eq("accessKind", Value::string(kind))
        .use_cache(false)
        .list()
        .unwrap()
        .into_values()
}

fn text(row: &crate::entity::EntityValue, field: &str) -> String {
    row.get(field).map(to_plain_string).unwrap_or_default()
}

fn count(rows: &[crate::entity::EntityValue]) -> i64 {
    rows.iter()
        .map(|row| text(row, "accessCount").parse::<i64>().unwrap_or(0))
        .sum()
}

/// A read writes one line with the record and the key version and never the value; a field marked audit-hmac carries
/// an HMAC of it (§4 S13).
#[test]
fn a_decrypt_writes_one_line_with_no_value() {
    let (facade, log) = logged();
    assert_eq!(read(&facade, "loggedText"), "logged");
    assert_eq!(read(&facade, "tokenText"), "a long random token");
    log.flush();
    let lines = rows(&facade, "decrypt");
    assert_eq!(lines.len(), 2);
    let logged = lines.iter().find(|row| text(row, "fieldName") == "loggedText").unwrap();
    assert_eq!(text(logged, "entityName"), AUDITED);
    assert_eq!(text(logged, "pkText"), "A1");
    assert!(!text(logged, "keyId").is_empty());
    assert!(text(logged, "valueHmac").is_empty());
    let token = lines.iter().find(|row| text(row, "fieldName") == "tokenText").unwrap();
    assert!(!text(token, "valueHmac").is_empty());
    for line in &lines {
        let all: String = line.fields().values().map(to_plain_string).collect();
        assert!(!all.contains("logged") || text(line, "fieldName") == "loggedText");
        assert!(!all.contains("a long random token"), "{all}");
    }
}

/// A field read on a hot path is counted per minute and caller, not a line each; a use of a secret handle is counted
/// the same way (§4 S13).
#[test]
fn a_hot_path_field_and_a_handle_are_counted() {
    let (facade, log) = logged();
    for _ in 0..3 {
        assert_eq!(read(&facade, "countedText"), "counted");
    }
    log.count("use", "", "edge@link-key");
    log.count("use", "", "edge@link-key");
    log.flush();
    assert!(rows(&facade, "decrypt").is_empty());
    let counted = rows(&facade, "decrypt-count");
    assert_eq!(count(&counted), 3);
    assert!(counted.iter().all(|row| text(row, "fieldName") == "countedText"));
    let used = rows(&facade, "use");
    assert_eq!(count(&used), 2);
    assert!(used.iter().all(|row| text(row, "fieldName") == "edge@link-key"));
}

/// With the log's store down, a field marked audit="required" is not read; another is, and once the store is back a
/// gap row counts the lines lost (§4 S13).
#[test]
fn with_the_store_down_a_required_read_fails_and_others_leave_a_gap() {
    let (facade, log) = logged();
    log.fail_writes(true);
    assert_eq!(read(&facade, "requiredText"), DECRYPT_FAILED);
    assert_eq!(read(&facade, "loggedText"), "logged");
    assert_eq!(read(&facade, "loggedText"), "logged");
    log.flush();
    log.fail_writes(false);
    log.flush();
    let gaps = rows(&facade, "gap");
    assert_eq!(count(&gaps), 2, "two lines lost");
    assert_eq!(read(&facade, "requiredText"), "required");
    assert_eq!(rows(&facade, "decrypt").len(), 1, "the required read's own line");
}
