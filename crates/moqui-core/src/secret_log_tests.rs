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
use crate::entity::field_rw::decrypt_failed;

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
    // not the current log: a use of a secret handle by a test running beside this one would count in it
    let log = install_alone(&facade);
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

/// Each read the log writes a line for adds one to the decrypt counter by reader, which the decrypt-rate alert watches;
/// a hot-path read adds nothing to it (§3.12, S15).
#[test]
fn a_decrypt_adds_to_the_decrypt_counter_and_a_hot_path_read_does_not() {
    use crate::security_events::{DECRYPTS, NOTED};
    let (facade, log) = logged();
    NOTED.with(|noted| noted.borrow_mut().clear());
    assert_eq!(read(&facade, "loggedText"), "logged");
    for _ in 0..3 {
        assert_eq!(read(&facade, "countedText"), "counted");
    }
    log.flush();
    let noted = NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut()));
    assert_eq!(noted, vec![(DECRYPTS, "(none)".to_string())], "{noted:?}");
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

/// With the log's store down, a field marked audit="required" is not read; another is, and its line is kept for the
/// next write; once writes have failed [`MAX_ATTEMPTS`] times in a row the lines are counted as lost, and a gap row says
/// so when the store is back (§4 S13).
#[test]
fn with_the_store_down_a_required_read_fails_and_others_leave_a_gap() {
    let (facade, log) = logged();
    log.fail_writes(true);
    assert_eq!(read(&facade, "requiredText"), decrypt_failed());
    assert_eq!(read(&facade, "loggedText"), "logged");
    assert_eq!(read(&facade, "loggedText"), "logged");
    for _ in 0..MAX_ATTEMPTS {
        log.flush();
    }
    log.fail_writes(false);
    log.flush();
    let gaps = rows(&facade, "gap");
    assert_eq!(count(&gaps), 2, "two lines lost");
    assert_eq!(read(&facade, "requiredText"), "required");
    assert_eq!(rows(&facade, "decrypt").len(), 1, "the required read's own line");
}

/// A write that fails once keeps its lines for the next: nothing is lost and no gap is written. One write is told to fail, and
/// not all for a while: the writer writes every log when the test beside this one flushes its own.
#[test]
fn a_failed_write_keeps_its_lines_for_the_next() {
    let (facade, log) = logged();
    assert_eq!(read(&facade, "loggedText"), "logged");
    log.fail_one_write();
    log.flush();
    log.flush();
    assert_eq!(rows(&facade, "decrypt").len(), 1);
    assert!(rows(&facade, "gap").is_empty());
}

/// The reader's thread never writes the log: a read under the read fence (a READ tool, an agent's render) is logged by
/// the writer, and a required field is answered there with its line kept (batch 4 review).
#[test]
fn a_fenced_read_is_logged_and_a_required_field_is_answered() {
    let (facade, log) = logged();
    {
        let _fence = moqui_entity::entity::fence::enter("a READ tool");
        assert_eq!(read(&facade, "requiredText"), "required");
        assert_eq!(read(&facade, "loggedText"), "logged");
    }
    log.flush();
    let fields: Vec<String> = rows(&facade, "decrypt")
        .iter()
        .map(|row| text(row, "fieldName"))
        .collect();
    assert!(fields.contains(&"requiredText".to_string()), "{fields:?}");
    assert!(fields.contains(&"loggedText".to_string()), "{fields:?}");
}

/// A read in a sim preview is logged in the database, not in the sim's overlay that is thrown away.
#[test]
fn a_read_in_a_sim_is_logged_outside_it() {
    let (facade, log) = logged();
    facade.set_sim_active(true);
    let required = read(&facade, "requiredText");
    let logged = read(&facade, "loggedText");
    facade.set_sim_active(false);
    assert_eq!(required, "required");
    assert_eq!(logged, "logged");
    log.flush();
    assert_eq!(rows(&facade, "decrypt").len(), 2);
}

/// A required read inside the caller's own write transaction is logged in the writer's transaction, which commits
/// whether the caller's does or not: the line stays when the caller rolls back.
#[test]
fn a_required_read_in_a_callers_transaction_keeps_its_line_when_the_caller_rolls_back() {
    let (facade, log) = logged();
    let tx = facade.transactions_for(AUDITED).unwrap();
    let answer: Result<(), moqui_lib::error::Error> = tx.run(
        moqui_entity::transaction::TransactionAttribute::UseOrBegin,
        None,
        || {
            let mut row = facade.make_value(AUDITED).unwrap();
            row.set("auditedId", Value::string("A2"));
            row.set("loggedText", Value::string("in the caller's transaction"));
            row.create(&facade)?;
            assert_eq!(read(&facade, "requiredText"), "required");
            Err(moqui_lib::error::Error::new("rolled back"))
        },
    );
    assert!(answer.is_err());
    log.flush();
    let lines = rows(&facade, "decrypt");
    assert!(
        lines.iter().any(|row| text(row, "fieldName") == "requiredText"),
        "{}",
        lines.len()
    );
}

/// Rows past `seal@secret-access-retention-days` are deleted by the daily purge; newer ones stay.
#[test]
fn the_purge_deletes_rows_past_the_retention() {
    let (facade, log) = logged();
    assert_eq!(read(&facade, "loggedText"), "logged");
    log.flush();
    assert_eq!(rows(&facade, "decrypt").len(), 1);
    assert_eq!(purge(&facade, now_millis()).unwrap(), 0, "a row of today is kept");
    let later = now_millis() + i64::try_from(retention_days() + 1).unwrap() * 86_400_000;
    {
        let _failing = crate::testing::FailTable::new("secret_access_log");
        assert!(purge(&facade, later).is_err(), "a purge that could not delete says so");
    }
    assert_eq!(rows(&facade, "decrypt").len(), 1);
    assert_eq!(purge(&facade, later).unwrap(), 1);
    assert!(rows(&facade, "decrypt").is_empty());
}
