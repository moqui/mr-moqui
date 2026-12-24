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
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use moqui_lib::object::{to_plain_string, Value};
use moqui_vault::keys::Key32;
use moqui_vault::rng::OsRng;

use crate::seal::{file, Keeper, Mode, SealConf};

/// The keyring of S1 (plans/archive/Sealed-Secrets.md §3.1): the field data key made once as a keyring row, wrapped under the
/// keyring key with its id, purpose, state and generation; seal.json names the newest generation.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-keyring-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn opened(scratch: &Scratch) -> Arc<Keeper> {
    let keeper = Keeper::open(&file::path_in(&scratch.0), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    Arc::new(keeper)
}

fn field_rows(facade: &EntityFacade) -> crate::entity::EntityList {
    facade
        .find(ENTITY)
        .unwrap()
        .eq("purpose", Value::string(FIELD))
        .use_cache(false)
        .list()
        .unwrap()
}

/// With a seal, a field is written under the keyring's field key, made once as generation 1 and recorded in seal.json;
/// another facade on the same seal and database reads it, and the crypt pass's key is kept to decrypt only.
#[test]
fn the_field_key_is_a_keyring_row_made_once_and_recorded_in_the_seal() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
    held.set("fooId", Value::string("K1"));
    held.set("secretText", Value::string("under the keyring"));
    held.create(&facade).unwrap();

    let rows = field_rows(&facade);
    assert_eq!(rows.len(), 1);
    let row = rows.get(0).unwrap();
    assert_eq!(to_plain_string(row.get("secretKeyringId").unwrap()), "field.1");
    assert_eq!(to_plain_string(row.get("stateCode").unwrap()), ACTIVE);
    let keys = facade.field_keys().unwrap().unwrap();
    assert_eq!(keys.active_id(), "field.1");
    let seal = keeper.seal_file().unwrap();
    let keyring = seal.keyring.as_ref().unwrap();
    assert_eq!(keyring.generations.get(FIELD), Some(&1));

    facade.clear_field_keys();
    install(&facade, opened(&scratch));
    let read = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("K1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(
        read.get("secretText").and_then(Value::as_str),
        Some("under the keyring")
    );
    assert_eq!(field_rows(&facade).len(), 1);
}

fn put_secret(facade: &EntityFacade, id: &str, text: &str) {
    let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
    held.set("fooId", Value::string(id));
    held.set("secretText", Value::string(text));
    held.create(facade).unwrap();
}

fn read_secret(facade: &EntityFacade, id: &str) -> Option<String> {
    facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string(id))
        .use_cache(false)
        .one()
        .unwrap()
        .and_then(|row| row.get("secretText").map(to_plain_string))
}

/// A writer of the database who changes a row's state or purpose gets a row that does not open, and one who drops the
/// newest row, which seal.json names, gets a refusal while values written under it remain, not a new key
/// (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_changed_or_dropped_keyring_row_is_refused() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "D1", "kept under field.1");
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");

    // the state changed to decrypt-only by a writer: its wrap no longer opens, so no key opens while values remain
    let mut row = field_rows(&facade).get(0).unwrap().clone();
    row.set("stateCode", Value::string(DECRYPT_ONLY));
    row.update(&facade).unwrap();
    facade.clear_field_keys();
    changed();
    let err = facade.field_keys().unwrap_err();
    assert!(
        err.message().contains("no field key of the keyring that opens"),
        "{err}"
    );

    // the row dropped while a value written under it remains: refused, and no key is made in its place
    row.delete(&facade).unwrap();
    facade.clear_field_keys();
    changed();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("holds encrypted values"), "{err}");
    assert!(field_rows(&facade).is_empty());
}

/// A new or cleaned database under a kept seal (`./moq clean-dev` keeps seal.json) holds no key row and no value
/// written under one: the field key is made again above the generation recorded (never below it), the v2-only marks of
/// the database it replaced go, and the server goes on.
#[test]
fn a_clean_database_under_a_kept_seal_makes_the_field_key_again() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let first = crate::testing::open();
    install(&first, Arc::clone(&keeper));
    put_secret(&first, "C1", "in the first database");
    keeper.mark_v2_only("moqui.test.TestSecret").unwrap();
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(FIELD),
        Some(&1)
    );

    let clean = crate::testing::open();
    install(&clean, Arc::clone(&keeper));
    put_secret(&clean, "C2", "in the clean database");
    assert_eq!(read_secret(&clean, "C2").as_deref(), Some("in the clean database"));
    assert_eq!(field_rows(&clean).len(), 1);
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(FIELD),
        Some(&2)
    );
    assert_eq!(clean.field_keys().unwrap().unwrap().active_id(), "field.2");
    assert!(!keeper.is_v2_only("moqui.test.TestSecret"));
}

/// A row of the keyring as it is now, to put back later as a writer of the database would.
fn snapshot(facade: &EntityFacade, key_id: &str) -> crate::entity::EntityValue {
    facade
        .find(ENTITY)
        .unwrap()
        .eq("secretKeyringId", Value::string(key_id))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap()
}

fn rows_of(facade: &EntityFacade, purpose: &str) -> crate::entity::EntityList {
    facade
        .find(ENTITY)
        .unwrap()
        .eq("purpose", Value::string(purpose))
        .use_cache(false)
        .list()
        .unwrap()
}

/// A writer of the database who deletes a signing purpose's rows, so the server makes its key again, then puts back
/// the rows of a key refused in an emergency, gets nothing: the key is made above the generation recorded (which is
/// never lowered), the rows put back are older than it and verify nothing, and the key from the conf verifies nothing
/// after the reset (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_signing_purpose_reset_never_lowers_the_record_and_old_rows_put_back_verify_nothing() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Ok(zeroize::Zeroizing::new(vec![7_u8; 32]));
    let first = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert!(first.verifying_key(None).is_some());
    let leaked = snapshot(&facade, "session.1");
    rotate(&keeper, &facade, SESSION, true).unwrap();
    let leaked_two = snapshot(&facade, "session.2");
    rotate(&keeper, &facade, SESSION, true).unwrap();

    for row in rows_of(&facade, SESSION).iter() {
        row.clone().delete(&facade).unwrap();
    }
    changed();
    let reset = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(reset.generation(), Some(4));
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(SESSION),
        Some(&4)
    );

    leaked.create(&facade).unwrap();
    leaked_two.create(&facade).unwrap();
    changed();
    let after = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(after.generation(), Some(4));
    assert!(after.verifying_key(Some(1)).is_none());
    assert!(after.verifying_key(Some(2)).is_none());
    assert!(
        after.verifying_key(None).is_none(),
        "the key from the conf verifies nothing after a reset"
    );
}

/// An emergency rotation holds against a writer of the database who puts the refused version's row back as it was
/// while active: the new version binds until when the ones before it verify (now), so the row put back verifies nothing.
#[test]
fn an_old_active_row_put_back_after_an_emergency_rotation_verifies_nothing() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("none"));
    signing_keys_of(&keeper, &facade, PASS_HANDLE, "label", legacy).unwrap();
    let active_one = snapshot(&facade, "pass-handle.1");
    rotate(&keeper, &facade, PASS_HANDLE, true).unwrap();
    active_one.create_or_update(&facade).unwrap();
    changed();
    let keys = signing_keys_of(&keeper, &facade, PASS_HANDLE, "label", legacy).unwrap();
    assert_eq!(keys.generation(), Some(2));
    assert!(keys.verifying_key(Some(1)).is_none());
}

/// A rotation whose demote of the version before did not happen (here: the demoted row put back as active) leaves that
/// version only verifying as the new one allows, not active and not forever.
#[test]
fn an_active_version_below_the_newest_only_verifies_for_the_window_the_newest_binds() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("none"));
    signing_keys_of(&keeper, &facade, BOUNCE_TAG, "label", legacy).unwrap();
    let active_one = snapshot(&facade, "bounce-tag.1");
    rotate(&keeper, &facade, BOUNCE_TAG, false).unwrap();
    active_one.create_or_update(&facade).unwrap();
    changed();
    let versions = versions(&keeper, &facade, BOUNCE_TAG).unwrap();
    assert_eq!(versions[0].key_id, "bounce-tag.2");
    let one = versions.iter().find(|version| version.generation == 1).unwrap();
    assert_eq!(one.state, DECRYPT_ONLY);
    assert!(one
        .verify_until
        .is_some_and(|until| until <= versions[0].previous_until.unwrap()));
}

/// A junk row at the largest generation a row holds does not stop a rotation or a reset: rows that do not open push
/// no generation past the one recorded, and a generation past what a row holds is refused, not clamped.
#[test]
fn a_junk_row_at_the_largest_generation_does_not_stop_rotate_or_reset() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");
    let mut junk = facade.make_value(ENTITY).unwrap();
    junk.set("secretKeyringId", Value::string(format!("field.{}", i64::MAX).as_str()));
    junk.set("purpose", Value::string(FIELD));
    junk.set("generation", Value::I64(i64::MAX));
    junk.set("stateCode", Value::string(ACTIVE));
    junk.set("wrappedKey", Value::string("AAAA"));
    junk.create(&facade).unwrap();
    // and a junk row at the id the next rotation makes, which is replaced
    let mut squat = facade.make_value(ENTITY).unwrap();
    squat.set("secretKeyringId", Value::string("field.2"));
    squat.set("purpose", Value::string(FIELD));
    squat.set("generation", Value::I64(2));
    squat.set("stateCode", Value::string(DECRYPT_ONLY));
    squat.set("wrappedKey", Value::string("AAAA"));
    squat.create(&facade).unwrap();

    assert_eq!(rotate(&keeper, &facade, FIELD, false).unwrap().key_id, "field.2");
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
    assert_eq!(accept_reset(&keeper, &facade, FIELD).unwrap(), "field.3");
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(FIELD),
        Some(&3)
    );
    let keyring = keeper.keyring().unwrap();
    assert!(create_version(&keyring, &facade, FIELD, u64::MAX, None, None, true).is_err());
}

/// A rotation says the rewrap started only when the registered starter started one: the vault's machine access has no
/// rewrap job (its items move at their next use).
#[test]
fn rotate_reports_a_rewrap_only_when_one_started() {
    set_rewrap_starter(Arc::new(|_: &EntityFacade, purpose: &str| Ok(purpose == FIELD)));
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    facade.field_keys().unwrap();
    assert!(rotate(&keeper, &facade, FIELD, false).unwrap().rewrap_started);
    assert!(!rotate(&keeper, &facade, VAULT_MACHINE, false).unwrap().rewrap_started);
}

/// A rotation that stopped once its version was written leaves the version before it active: finishing it leaves that one
/// decrypting only and starts the rewrap, once.
#[test]
fn a_rotation_that_stopped_is_finished() {
    set_rewrap_starter(Arc::new(|_: &EntityFacade, purpose: &str| Ok(purpose == FIELD)));
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    facade.field_keys().unwrap();
    assert_eq!(finish(&keeper, &facade, FIELD).unwrap(), None, "one version");
    let first = || {
        let rows = field_rows(&facade);
        let row = rows.iter().find(|row| text(row, "secretKeyringId") == "field.1");
        row.expect("field.1").clone()
    };
    let before = first();
    rotate(&keeper, &facade, FIELD, false).unwrap();
    assert_eq!(finish(&keeper, &facade, FIELD).unwrap(), None, "a rotation that ended");
    // as it was when the new version had been written and nothing more
    first().delete(&facade).unwrap();
    before.clone().create(&facade).unwrap();
    assert_eq!(text(&first(), "stateCode"), ACTIVE);
    assert_eq!(finish(&keeper, &facade, FIELD).unwrap(), Some(true));
    assert_eq!(text(&first(), "stateCode"), DECRYPT_ONLY);
    assert_eq!(finish(&keeper, &facade, FIELD).unwrap(), None);
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
}

/// A row a writer of the database adds that does not open moves nothing: the active key stays, seal.json keeps its
/// generation, and once the row goes the server still opens (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_row_that_does_not_open_does_not_move_the_record() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");

    let mut junk = facade.make_value(ENTITY).unwrap();
    junk.set("secretKeyringId", Value::string("field.999"));
    junk.set("purpose", Value::string(FIELD));
    junk.set("generation", Value::I64(999));
    junk.set("stateCode", Value::string(ACTIVE));
    junk.set("wrappedKey", Value::string("AAAA"));
    junk.create(&facade).unwrap();
    facade.clear_field_keys();
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(FIELD),
        Some(&1)
    );

    junk.delete(&facade).unwrap();
    facade.clear_field_keys();
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");
}

/// The newest version that opens must be the active one: an older active row brought back beside a newer one that
/// only decrypts is refused, not used to write.
#[test]
fn the_newest_version_that_opens_must_be_active() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");

    let keyring = keeper.keyring().unwrap();
    let mut newer = facade.make_value(ENTITY).unwrap();
    newer.set("secretKeyringId", Value::string("field.2"));
    newer.set("purpose", Value::string(FIELD));
    newer.set("generation", Value::I64(2));
    newer.set("stateCode", Value::string(DECRYPT_ONLY));
    newer.set(
        "wrappedKey",
        Value::string(wrap_row(
            &keyring.key.write,
            "field.2",
            FIELD,
            DECRYPT_ONLY,
            2,
            Until::default(),
            &Key32::random(&mut OsRng),
        )),
    );
    newer.create(&facade).unwrap();
    facade.clear_field_keys();
    changed();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("not active"), "{err}");
}

/// A row above the generation this seal records that does not open says the seal is an older one: no key is made over it,
/// with no value in the database too.
#[test]
fn a_key_newer_than_the_seal_knows_is_never_replaced() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    assert!(!purpose_versions(&keeper, &facade, SESSION).unwrap().is_empty());
    for row in facade.find(ENTITY).unwrap().use_cache(false).list().unwrap().iter() {
        row.clone().delete(&facade).unwrap();
    }
    let mut newer = facade.make_value(ENTITY).unwrap();
    newer.set("secretKeyringId", Value::string(format!("{SESSION}.2")));
    newer.set("purpose", Value::string(SESSION));
    newer.set("generation", Value::I64(2));
    newer.set("stateCode", Value::string(ACTIVE));
    newer.set("wrappedKey", Value::string("AAAA"));
    newer.create(&facade).unwrap();
    changed();
    let refused = purpose_versions(&keeper, &facade, SESSION).err().expect("refused");
    assert!(refused.message().contains("newest recovery bundle"), "{refused}");
    let rows = facade.find(ENTITY).unwrap().use_cache(false).list().unwrap();
    let kept: Vec<String> = rows.iter().map(|row| text(row, "wrappedKey")).collect();
    assert_eq!(kept, ["AAAA"]);
}

/// An operator who accepts the loss of the field keys gets a new key above every generation: values under the lost
/// key stay unreadable, new ones are written and read, and a held refusal is not given again.
#[test]
fn an_accepted_reset_makes_a_new_key_above_the_lost_ones() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "R1", "under the lost key");
    keeper.mark_v2_only("moqui.test.TestSecret").unwrap();
    for row in field_rows(&facade).iter() {
        row.clone().delete(&facade).unwrap();
    }
    facade.clear_field_keys();
    changed();
    assert!(facade.field_keys().is_err());
    // held: the same refusal, without reading the keyring again
    assert!(facade
        .field_keys()
        .unwrap_err()
        .message()
        .contains("holds encrypted values"));

    assert_eq!(accept_reset(&keeper, &facade, FIELD).unwrap(), "field.2");
    // the database under the seal changed: its marks go, so a rewrap may move old-format values again
    assert!(!keeper.is_v2_only("moqui.test.TestSecret"));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(FIELD),
        Some(&2)
    );
    assert_ne!(read_secret(&facade, "R1").as_deref(), Some("under the lost key"));
    put_secret(&facade, "R2", "under the new key");
    assert_eq!(read_secret(&facade, "R2").as_deref(), Some("under the new key"));
}

/// An accepted reset leaves the key rows that do not open as they are and takes the first id above them.
#[test]
fn an_accepted_reset_keeps_the_rows_of_another_seal() {
    let theirs = Scratch::new();
    let other = opened(&theirs);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&other));
    put_secret(&facade, "R1", "under the other seal");
    rotate(&other, &facade, FIELD, false).unwrap();
    let wrapped = || {
        let mut rows: Vec<(String, String)> = field_rows(&facade)
            .iter()
            .map(|row| (text(row, "secretKeyringId"), text(row, "wrappedKey")))
            .collect();
        rows.sort();
        rows
    };
    let kept = wrapped();
    assert_eq!(kept.len(), 2);

    let ours = Scratch::new();
    let keeper = opened(&ours);
    assert_eq!(accept_reset(&keeper, &facade, FIELD).unwrap(), "field.3");
    assert_eq!(wrapped()[..2], kept[..]);
    assert_eq!(purpose_versions(&keeper, &facade, FIELD).unwrap()[0].key_id, "field.3");
}

/// Sealed, the keys are dropped and an encrypt is refused; the bundle names the keyring, and a rekey keeps it open.
#[test]
fn sealed_keys_are_dropped_and_the_bundle_names_the_keyring() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert!(facade.field_keys().unwrap().is_some());
    let held = || {
        let cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.keys().any(|(path, _)| path == keeper.path())
    };
    purpose_versions(&keeper, &facade, SESSION).unwrap();
    assert!(held());
    let bundle: serde_json::Value = serde_json::from_str(&keeper.export_bundle().unwrap()).unwrap();
    let id = keeper.seal_file().unwrap().keyring.unwrap().id;
    assert_eq!(bundle["keyring_id"], serde_json::Value::String(id));
    keeper.seal();
    assert!(!held());
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("sealed"), "{err}");
}

/// A rotation of the field key (S2, §3.11): a new version above, active at once and recorded in seal.json; the version
/// before only decrypts, so a value written under it still reads, and the next value is written under the new one.
#[test]
fn a_rotated_field_key_writes_under_the_new_version_and_reads_the_old() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "F1", "under field.1");

    let rotated = rotate(&keeper, &facade, FIELD, false).unwrap();
    assert_eq!(rotated.key_id, "field.2");
    assert_eq!(rotated.previous, vec!["field.1".to_string()]);
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().generations.get(FIELD),
        Some(&2)
    );
    let states: Vec<(String, String)> = field_rows(&facade)
        .iter()
        .map(|row| {
            (
                to_plain_string(row.get("secretKeyringId").unwrap()),
                to_plain_string(row.get("stateCode").unwrap()),
            )
        })
        .collect();
    assert!(states.contains(&("field.1".into(), DECRYPT_ONLY.into())), "{states:?}");
    assert!(states.contains(&("field.2".into(), ACTIVE.into())), "{states:?}");

    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
    assert_eq!(read_secret(&facade, "F1").as_deref(), Some("under field.1"));
    put_secret(&facade, "F2", "under field.2");
    assert_eq!(read_secret(&facade, "F2").as_deref(), Some("under field.2"));
}

/// A field found by value after a rotation of the field key (S1, §3.2): a lookup computes the blind index under each
/// version held, so a row indexed under the version before and one indexed under the new one are both found, by equals
/// and by `in`, and still are once the rewrap has moved the older row to the new version.
#[test]
fn a_blind_index_finds_rows_under_the_previous_and_current_field_key() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    let put = |id: &str| {
        let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
        held.set("fooId", Value::string(id));
        held.set("lookupToken", Value::string("same token"));
        held.create(&facade).unwrap();
    };
    let found = |condition: &str| -> Vec<String> {
        let find = facade.find("moqui.test.TestSecret").unwrap().use_cache(false);
        let find = if condition == "in" {
            find.condition(moqui_db::sql::Condition::In(
                "lookupToken".into(),
                vec![Value::string("same token"), Value::string("another")],
            ))
        } else {
            find.eq("lookupToken", Value::string("same token"))
        };
        let mut ids: Vec<String> = find
            .list()
            .unwrap()
            .into_values()
            .iter()
            .map(|row| to_plain_string(row.get("fooId").unwrap()))
            .collect();
        ids.sort();
        ids
    };
    put("B1");
    rotate(&keeper, &facade, FIELD, false).unwrap();
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
    put("B2");
    let both = vec!["B1".to_string(), "B2".to_string()];
    assert_eq!(found("eq"), both, "under field.1 and field.2");
    assert_eq!(found("in"), both);

    let report = moqui_entity::entity::rewrap::rewrap_entity(&facade, "moqui.test.TestSecret").unwrap();
    assert_eq!(report.rewrapped, 1, "only the row under field.1 moves");
    assert_eq!(found("eq"), both, "after the rewrap");
    assert_eq!(found("in"), both);
}

/// A signing purpose's keys (S2): signed under the active version with its generation; after a rotation the version
/// before still verifies for the purpose's lifetime, and after an emergency rotation it verifies nothing. A key from
/// before the keyring (`legacy`) verifies while the first version does.
#[test]
fn a_rotated_signing_key_verifies_until_its_lifetime_and_not_after_an_emergency() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Ok(zeroize::Zeroizing::new(vec![9_u8; 32]));
    let first = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(first.generation(), Some(1));
    assert!(
        first.verifying_key(None).is_some(),
        "the key from before the keyring verifies"
    );
    let signed_first = first.signing_key().to_vec();

    rotate(&keeper, &facade, SESSION, false).unwrap();
    let second = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(second.generation(), Some(2));
    assert_ne!(second.signing_key(), signed_first.as_slice());
    assert_eq!(second.verifying_key(Some(1)), Some(signed_first.as_slice()));
    assert!(second.verifying_key(None).is_some());

    rotate(&keeper, &facade, SESSION, true).unwrap();
    let third = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(third.generation(), Some(3));
    assert!(third.verifying_key(Some(1)).is_none());
    assert!(third.verifying_key(Some(2)).is_none());
    assert!(
        third.verifying_key(None).is_none(),
        "nothing from before the keyring after an emergency"
    );
}

/// Two rotations in a row keep the first version verifying for its lifetime (a session made before both stays good).
#[test]
fn two_rotations_in_a_row_keep_the_first_version_verifying() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("no conf key"));
    let first = signing_keys_of(&keeper, &facade, PASS_HANDLE, "label", legacy).unwrap();
    let key = first.signing_key().to_vec();
    rotate(&keeper, &facade, PASS_HANDLE, false).unwrap();
    rotate(&keeper, &facade, PASS_HANDLE, false).unwrap();
    let now = signing_keys_of(&keeper, &facade, PASS_HANDLE, "label", legacy).unwrap();
    assert_eq!(now.generation(), Some(3));
    assert_eq!(now.verifying_key(Some(1)), Some(key.as_slice()));
}

/// A purpose the keyring does not know is refused; `rotate all` rotates each purpose the database holds and no other.
#[test]
fn rotate_all_rotates_each_purpose_held_and_an_unknown_one_is_refused() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert!(rotate(&keeper, &facade, "nonesuch", false)
        .unwrap_err()
        .message()
        .contains("no purpose"));
    facade.field_keys().unwrap();
    signing_keys_of(&keeper, &facade, SESSION, "label", || Err(Error::new("none"))).unwrap();
    let rotated: Vec<String> = rotate_all(&keeper, &facade, false)
        .unwrap()
        .into_iter()
        .map(|done| done.unwrap().key_id)
        .collect();
    assert_eq!(rotated, vec!["field.2".to_string(), "session.2".to_string()]);
    let inventory = inventory(&keeper, &facade).unwrap();
    assert_eq!(inventory.len(), 4);
    assert!(inventory.iter().all(|row| row.get("wrappedKey").is_none()));
}

/// A writer of the database who pushes a signing version's verify time on does not keep it verifying: the time is in
/// its wrap's associated data, so the row no longer opens.
#[test]
fn a_verify_time_changed_in_the_database_does_not_open() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("none"));
    signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    rotate(&keeper, &facade, SESSION, false).unwrap();
    assert!(signing_keys_of(&keeper, &facade, SESSION, "label", legacy)
        .unwrap()
        .verifying_key(Some(1))
        .is_some());
    let mut row = facade
        .find(ENTITY)
        .unwrap()
        .eq("secretKeyringId", Value::string("session.1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    row.set("verifyUntilMillis", Value::I64(i64::MAX));
    row.update(&facade).unwrap();
    changed();
    let keys = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert!(keys.verifying_key(Some(1)).is_none());
}

/// A seal drops the facade's field keys at once, not at the next use of an encrypted field (§3.5).
#[test]
fn a_seal_drops_the_field_keys_at_once() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    let keys = facade.field_keys().unwrap().unwrap();
    let held = Arc::downgrade(&keys);
    drop(keys);
    assert!(held.upgrade().is_some(), "the facade holds its keys while unsealed");
    keeper.seal();
    assert!(held.upgrade().is_none(), "the seal dropped them, which clears them");
}

/// The keyring is read in a transaction of its own: a first use of a field key in a transaction that can only be rolled
/// back, which refuses reads, still loads the keys.
#[test]
fn the_keyring_is_read_apart_from_a_transaction_that_only_rolls_back() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "K1", "kept");
    facade.clear_field_keys();
    let tx = facade.transactions_for(ENTITY).unwrap();
    let mut active = None;
    let ended = tx.run(TransactionAttribute::ForceNew, None, || {
        tx.set_rollback_only("the work of this transaction is given up")?;
        active = facade.field_keys()?.map(|keys| keys.active_id().to_string());
        Ok(())
    });
    assert!(ended.is_err(), "rolled back");
    assert_eq!(active.as_deref(), Some("field.1"));
    assert_eq!(read_secret(&facade, "K1").as_deref(), Some("kept"));
}

/// A key refused in an emergency stays refused after the next normal rotation: the floor the emergency set (the new
/// version) is carried forward, so the refused version's row put back as it was while active verifies nothing, though
/// the newest version's window for the ones before it is open again (plans/archive/Sealed-Secrets.md §3.11).
#[test]
fn a_key_refused_in_an_emergency_stays_refused_after_the_next_rotation() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("none"));
    signing_keys_of(&keeper, &facade, SERVER_GRANT, "label", legacy).unwrap();
    rotate(&keeper, &facade, SERVER_GRANT, false).unwrap();
    let compromised = snapshot(&facade, "server-grant.2");
    rotate(&keeper, &facade, SERVER_GRANT, true).unwrap();
    rotate(&keeper, &facade, SERVER_GRANT, false).unwrap();
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().floors.get(SERVER_GRANT),
        Some(&3)
    );

    compromised.create_or_update(&facade).unwrap();
    changed();
    let keys = signing_keys_of(&keeper, &facade, SERVER_GRANT, "label", legacy).unwrap();
    assert_eq!(keys.generation(), Some(4));
    assert!(
        keys.verifying_key(Some(3)).is_some(),
        "the version before still verifies"
    );
    assert!(
        keys.verifying_key(Some(2)).is_none(),
        "the refused version stays refused"
    );
    assert!(keys.verifying_key(Some(1)).is_none());
}

/// A version whose window had ended at a rotation verifies nothing when put back afterwards: the rotation's floor is
/// the oldest version still verifying then.
#[test]
fn a_version_whose_window_ended_verifies_nothing_when_put_back() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("none"));
    signing_keys_of(&keeper, &facade, BOUNCE_TAG, "label", legacy).unwrap();
    let active_one = snapshot(&facade, "bounce-tag.1");
    rotate(&keeper, &facade, BOUNCE_TAG, false).unwrap();
    // generation 1's window ends (as it would after the purpose's lifetime)
    let keyring = keeper.keyring().unwrap();
    let one = read_versions(&keyring.key, &facade, BOUNCE_TAG)
        .unwrap()
        .opened
        .into_iter()
        .find(|version| version.generation == 1)
        .unwrap();
    demote_version(&keyring.key, &facade, BOUNCE_TAG, &one, Some(now_millis() - 1)).unwrap();
    changed();
    rotate(&keeper, &facade, BOUNCE_TAG, false).unwrap();
    assert_eq!(
        keeper.seal_file().unwrap().keyring.unwrap().floors.get(BOUNCE_TAG),
        Some(&2)
    );

    active_one.create_or_update(&facade).unwrap();
    changed();
    let keys = signing_keys_of(&keeper, &facade, BOUNCE_TAG, "label", legacy).unwrap();
    assert_eq!(keys.generation(), Some(3));
    assert!(keys.verifying_key(Some(2)).is_some());
    assert!(keys.verifying_key(Some(1)).is_none());
}

/// Two members of a cluster, each with its own seal.json of the same keyring: the one that did not make a signing
/// purpose's first version lets the key from the conf verify as the maker does, and takes the floor of an emergency
/// rotation the other made from the newest row, so a refused version put back verifies nothing there either.
#[test]
fn a_member_that_did_not_make_a_version_follows_its_floor_and_the_conf_key_rule() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    // the keyring made, then the other member's seal.json as a copy of it (a cluster member started from the bundle)
    keeper.keyring().unwrap();
    let other_dir = Scratch::new();
    let target = file::path_in(&other_dir.0);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(file::path_in(&scratch.0), &target).unwrap();
    let other = opened(&other_dir);
    let facade = crate::testing::open();
    let legacy = || Ok(zeroize::Zeroizing::new(vec![9_u8; 32]));

    let made = signing_keys_of(&keeper, &facade, EMAIL_VIEW, "label", legacy).unwrap();
    assert!(made.verifying_key(None).is_some());
    let read = signing_keys_of(&other, &facade, EMAIL_VIEW, "label", legacy).unwrap();
    assert_eq!(read.generation(), Some(1));
    assert!(
        read.verifying_key(None).is_some(),
        "the conf key verifies on the member that did not make the version"
    );

    let refused = snapshot(&facade, "email-view.1");
    rotate(&keeper, &facade, EMAIL_VIEW, true).unwrap();
    changed();
    let after = signing_keys_of(&other, &facade, EMAIL_VIEW, "label", legacy).unwrap();
    assert_eq!(after.generation(), Some(2));
    assert!(after.verifying_key(Some(1)).is_none());
    assert!(after.verifying_key(None).is_none());
    assert_eq!(
        other.seal_file().unwrap().keyring.unwrap().floors.get(EMAIL_VIEW),
        Some(&2),
        "the floor read from the newest row is kept in this member's seal.json"
    );
    refused.create_or_update(&facade).unwrap();
    changed();
    let put_back = signing_keys_of(&other, &facade, EMAIL_VIEW, "label", legacy).unwrap();
    assert!(put_back.verifying_key(Some(1)).is_none());
}

/// Every signing purpose of the keyring (plans/archive/Sealed-Secrets.md §4 S14): a value signed under the version before a
/// rotation verifies until the purpose's lifetime ends, and after an emergency rotation it verifies nothing.
#[test]
fn every_signing_purpose_verifies_its_previous_version_until_an_emergency() {
    use hmac::{Hmac, KeyInit, Mac};
    let sign = |key: &[u8]| {
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).unwrap();
        mac.update(b"a value");
        mac.finalize().into_bytes().to_vec()
    };
    let verifies = |keys: &SigningKeys, signature: &[u8]| {
        keys.verifying().any(|(_, key)| {
            let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).unwrap();
            mac.update(b"a value");
            mac.verify_slice(signature).is_ok()
        })
    };
    let legacy = || Err(Error::new("none"));
    for def in PURPOSES.iter().filter(|def| def.kind != Kind::Encryption) {
        let scratch = Scratch::new();
        let keeper = opened(&scratch);
        let facade = crate::testing::open();
        let first = signing_keys_of(&keeper, &facade, def.name, "label", legacy).unwrap();
        let signed = sign(first.signing_key());
        rotate(&keeper, &facade, def.name, false).unwrap();
        let after = signing_keys_of(&keeper, &facade, def.name, "label", legacy).unwrap();
        assert_eq!(after.generation(), Some(2), "{}", def.name);
        assert!(verifies(&after, &signed), "{}: the previous version verifies", def.name);
        rotate(&keeper, &facade, def.name, true).unwrap();
        let refused = signing_keys_of(&keeper, &facade, def.name, "label", legacy).unwrap();
        assert!(
            !verifies(&refused, &signed),
            "{}: nothing before an emergency verifies",
            def.name
        );
    }
}

/// An emergency rotation of an encryption purpose leaves every value it sealed readable: the versions before only
/// decrypt (plans/archive/Sealed-Secrets.md §4 S14).
#[test]
fn an_emergency_rotation_of_the_field_key_leaves_every_row_readable() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "E1", "under the first version");
    rotate(&keeper, &facade, FIELD, true).unwrap();
    put_secret(&facade, "E2", "under the second version");
    assert_eq!(read_secret(&facade, "E1").as_deref(), Some("under the first version"));
    assert_eq!(read_secret(&facade, "E2").as_deref(), Some("under the second version"));
}

/// A backup made before a rotation, restored with the recovery bundle of its time (its seal.json), reads every value
/// (plans/archive/Sealed-Secrets.md §4 S14): the key rows are in the backup and the bundle opens them, and the value is
/// restored as the ciphertext it was stored as.
#[test]
fn a_backup_made_before_a_rotation_restores_and_reads() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "B1", "in the backup");
    // the backup and the bundle of its time
    let key_rows: Vec<crate::entity::EntityValue> = facade
        .find(ENTITY)
        .unwrap()
        .use_cache(false)
        .list()
        .unwrap()
        .iter()
        .cloned()
        .collect();
    let stored = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("B1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap()
        .sealed_field("secretText")
        .unwrap()
        .stored
        .to_string();
    assert!(stored.starts_with("v2:"), "{stored}");
    let bundle = Scratch::new();
    let target = file::path_in(&bundle.0);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(file::path_in(&scratch.0), &target).unwrap();
    rotate(&keeper, &facade, FIELD, false).unwrap();
    put_secret(&facade, "B2", "after the backup");

    let restored = crate::testing::open();
    install(&restored, opened(&bundle));
    for row in &key_rows {
        row.clone().create(&restored).unwrap();
    }
    put_secret(&restored, "B1", &stored);
    assert_eq!(read_secret(&restored, "B1").as_deref(), Some("in the backup"));
}

/// The values sealed under a version are added to its row's write count, which the inventory shows (the Keys screen's
/// warning before the nonce limit, plans/archive/Sealed-Secrets.md §6): only the counts of this keyring's own key, not those of a
/// key of the same id in another keyring of the process, which stay for that keyring's flush.
#[test]
fn write_counts_are_added_to_their_own_key_rows_only() {
    use crate::entity::crypto::{key_tag, restore_write_counts, WriteCount};
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "W1", "one");
    let field = purpose_versions(&keeper, &facade, FIELD).unwrap();
    let own = key_tag(&field[0].key);
    let foreign = [7u8; 8];
    assert_ne!(own, foreign);
    restore_write_counts(vec![
        WriteCount {
            key_id: "field.1".to_string(),
            tag: own,
            count: 5,
        },
        WriteCount {
            key_id: "field.1".to_string(),
            tag: foreign,
            count: 1_000_000,
        },
    ]);
    flush_write_counts(&keeper, &facade);
    // a second flush at once adds too: each add locks the row
    restore_write_counts(vec![WriteCount {
        key_id: "field.1".to_string(),
        tag: own,
        count: 3,
    }]);
    flush_write_counts(&keeper, &facade);
    let rows = inventory(&keeper, &facade).unwrap();
    let row = rows.iter().find(|row| row["keyId"] == "field.1").unwrap();
    let written = row["writeCount"].as_u64().unwrap();
    assert!((8..1_000_000).contains(&written), "{row}");
}

/// An emergency rotation of `xmpp-upload` revokes the chat file addresses derived from the refused key (a holder of that
/// key could compute them); a normal rotation keeps them, and an upload slot's random token stays either way.
#[test]
fn an_emergency_of_the_upload_key_revokes_the_file_addresses_derived_from_it() {
    const UPLOAD: &str = "moqui.xmpp.XmppUpload";
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    let upload = |id: &str, attachment: Option<&str>| {
        let mut row = facade.make_value(UPLOAD).unwrap();
        row.set("xmppUploadId", Value::string(id));
        row.set("tokenHash", Value::string(format!("hash-{id}")));
        if let Some(attachment) = attachment {
            row.set("chatAttachmentId", Value::string(attachment));
        }
        row.create(&facade).unwrap();
    };
    upload("XU_FILE", Some("CA1"));
    upload("XU_SLOT", None);
    let held = || -> Vec<String> {
        let mut ids: Vec<String> = facade
            .find(UPLOAD)
            .unwrap()
            .use_cache(false)
            .list()
            .unwrap()
            .iter()
            .map(|row| text(row, "xmppUploadId"))
            .filter(|id| id.starts_with("XU_"))
            .collect();
        ids.sort();
        ids
    };
    rotate(&keeper, &facade, XMPP_UPLOAD, false).unwrap();
    assert_eq!(held(), vec!["XU_FILE".to_string(), "XU_SLOT".to_string()]);
    rotate(&keeper, &facade, XMPP_UPLOAD, true).unwrap();
    assert_eq!(held(), vec!["XU_SLOT".to_string()]);
}

fn state_of(facade: &EntityFacade, key_id: &str) -> String {
    facade
        .find(ENTITY)
        .unwrap()
        .eq("secretKeyringId", Value::string(key_id))
        .use_cache(false)
        .one()
        .unwrap()
        .map(|row| to_plain_string(row.get("stateCode").unwrap()))
        .unwrap_or_default()
}

/// A rotation on a member of a cluster (§3.4) is pending until every live member has loaded it: values are still
/// written under the version before, a second rotation is refused, and once the last member's heartbeat loads it, it
/// becomes active, the one before only decrypts, and the loads are dropped.
#[test]
fn a_cluster_rotation_is_pending_until_every_live_member_loaded_it() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "P1", "under field.1");
    let live = ["m1".to_string(), "m2".to_string()];
    acknowledge_version(&facade, PROTOCOL_MARK, "m2");

    let rotated = rotate_among(&keeper, &facade, FIELD, false, false, &live[1..]).unwrap();
    assert!(rotated.pending);
    assert_eq!(rotated.key_id, "field.2");
    assert_eq!(rotated.waiting_for, vec!["m2".to_string()]);
    assert_eq!(state_of(&facade, "field.1"), ACTIVE);
    assert_eq!(state_of(&facade, "field.2"), PENDING);
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");
    let err = rotate_among(&keeper, &facade, FIELD, false, false, &live[1..]).unwrap_err();
    assert!(err.message().contains("pending"), "{err}");

    // this member's heartbeat loads it; the other member has not yet
    cluster_beat(&keeper, &facade, "m1", &live);
    assert_eq!(state_of(&facade, "field.2"), PENDING);
    assert_eq!(acknowledged(&facade, "field.2"), vec!["m1".to_string()]);

    // the other member's heartbeat loads it: every live member has, so it is active
    cluster_beat(&keeper, &facade, "m2", &live);
    assert_eq!(state_of(&facade, "field.2"), ACTIVE);
    assert_eq!(state_of(&facade, "field.1"), DECRYPT_ONLY);
    assert!(acknowledged(&facade, "field.2").is_empty());
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
    assert_eq!(read_secret(&facade, "P1").as_deref(), Some("under field.1"));
    put_secret(&facade, "P2", "under field.2");
    assert_eq!(read_secret(&facade, "P2").as_deref(), Some("under field.2"));
}

/// A signing version promoted after waiting longer than its purpose's lifetime still lets the version before it verify
/// for a lifetime from the promotion (what that version signed while it was active stays good), and a second promotion
/// of it does nothing: no reload, no rewrap, no second rotation event.
#[test]
fn a_late_promotion_keeps_the_version_before_verifying_and_a_second_one_does_nothing() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Err(Error::new("no conf key"));
    let first = signing_keys_of(&keeper, &facade, PASS_HANDLE, "label", legacy).unwrap();
    assert_eq!(first.generation(), Some(1));
    let signed_first = first.signing_key().to_vec();

    // a rotation begun a day ago, its bound on version 1 long past, still pending
    let keyring = keeper.keyring().unwrap();
    let begun = now_millis() - 24 * 3_600_000;
    assert!(create_version_in(&keyring, &facade, PASS_HANDLE, 2, Some(begun), Some(1), true, PENDING).unwrap());
    keeper.note_keyring_generation(PASS_HANDLE, 2).unwrap();
    let read = read_versions(&keyring.key, &facade, PASS_HANDLE).unwrap();
    let pending = read
        .opened
        .iter()
        .find(|version| version.generation == 2)
        .cloned()
        .unwrap();

    let promoted = promote(&keeper, &facade, PASS_HANDLE, &pending, &read.opened).unwrap();
    assert_eq!(promoted, Promoted::Now(vec!["pass-handle.1".to_string()]));
    changed();
    forget_cached(&keeper);
    let now = signing_keys_of(&keeper, &facade, PASS_HANDLE, "label", legacy).unwrap();
    assert_eq!(now.generation(), Some(2));
    assert_eq!(
        now.verifying_key(Some(1)),
        Some(signed_first.as_slice()),
        "version 1 verifies for a lifetime from the promotion"
    );

    let again = promote(&keeper, &facade, PASS_HANDLE, &pending, &read.opened).unwrap();
    assert_eq!(again, Promoted::Not);
}

/// `--force` makes a pending rotation active without the members that have not loaded it; an emergency rotation during
/// one is active at once and leaves the pending version only decrypting, never made active later.
#[test]
fn a_forced_or_emergency_rotation_does_not_wait_for_the_members() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "Q1", "under field.1");
    let peers = ["m2".to_string()];
    acknowledge_version(&facade, PROTOCOL_MARK, "m2");

    rotate_among(&keeper, &facade, FIELD, false, false, &peers).unwrap();
    let forced = rotate_among(&keeper, &facade, FIELD, false, true, &peers).unwrap();
    assert!(!forced.pending);
    assert_eq!(forced.key_id, "field.2");
    assert_eq!(forced.previous, vec!["field.1".to_string()]);
    assert_eq!(state_of(&facade, "field.2"), ACTIVE);
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");

    rotate_among(&keeper, &facade, FIELD, false, false, &peers).unwrap();
    assert_eq!(state_of(&facade, "field.3"), PENDING);
    let emergency = rotate_among(&keeper, &facade, FIELD, true, false, &peers).unwrap();
    assert!(!emergency.pending);
    assert_eq!(emergency.key_id, "field.4");
    assert_eq!(state_of(&facade, "field.3"), DECRYPT_ONLY);
    assert_eq!(state_of(&facade, "field.4"), ACTIVE);
    cluster_beat(&keeper, &facade, "m1", &["m1".to_string()]);
    assert_eq!(
        state_of(&facade, "field.4"),
        ACTIVE,
        "no pending version is left to be made active"
    );
    assert_eq!(read_secret(&facade, "Q1").as_deref(), Some("under field.1"));
}

/// A rotation that would wait is refused while a live member has not marked that its build knows a pending rotation
/// (an older build during a rolling upgrade would refuse every keyring use and never load it); `--force`, active at
/// once, goes ahead, and a member's heartbeat marks it.
#[test]
fn a_rotation_does_not_wait_on_a_member_whose_build_does_not_know_a_pending_one() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    let peers = ["old-build".to_string()];

    let err = rotate_among(&keeper, &facade, FIELD, false, false, &peers).unwrap_err();
    assert!(err.message().contains("old-build"), "{err}");
    assert_eq!(state_of(&facade, "field.2"), "", "nothing was made");

    let forced = rotate_among(&keeper, &facade, FIELD, false, true, &peers).unwrap();
    assert!(!forced.pending);
    assert_eq!(state_of(&facade, forced.key_id.as_str()), ACTIVE);

    // the member's heartbeat on this build marks it; then a rotation waits for it
    cluster_beat(&keeper, &facade, "old-build", &["old-build".to_string()]);
    let rotated = rotate_among(&keeper, &facade, FIELD, false, false, &peers).unwrap();
    assert!(rotated.pending);
}

/// Another member's emergency rotation (§3.4): its notice (`keyring-reload`, as the cluster carries it) has this member
/// read the keyring again at once, so the refused version stops verifying here.
#[test]
fn an_emergency_notice_stops_the_refused_version_verifying_here_at_once() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    let legacy = || Ok(zeroize::Zeroizing::new(vec![9_u8; 32]));
    let first = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(first.generation(), Some(1));

    // the other member's emergency rotation, written to the database without telling this process
    let keyring = keeper.keyring().unwrap();
    let read = read_versions(&keyring.key, &facade, SESSION).unwrap();
    let now = now_millis();
    assert!(create_version_in(&keyring, &facade, SESSION, 2, Some(now), Some(2), true, ACTIVE).unwrap());
    for version in &read.opened {
        demote_version(&keyring.key, &facade, SESSION, version, Some(now)).unwrap();
    }
    // (without the notice this process would verify version 1 until it reads the keyring again, up to RELOAD; not
    // asserted, as another test's change in this process reads it again too)
    let notice = crate::cluster::prepare_message(serde_json::json!({"purpose": SESSION})).unwrap();
    crate::cluster::apply_remote(&facade, crate::notify::KEYRING_RELOAD, &notice).unwrap();
    let fresh = signing_keys_of(&keeper, &facade, SESSION, "label", legacy).unwrap();
    assert_eq!(fresh.generation(), Some(2));
    assert!(fresh.verifying_key(Some(1)).is_none());
}

/// A member whose held field key is behind the keyring (another member made a new version active and its notice did
/// not come) reads the keyring again at its next heartbeat, before it writes more under the version before.
#[test]
fn a_member_behind_on_the_keyring_reads_it_again_at_its_heartbeat() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");
    let live = ["m1".to_string()];
    cluster_beat(&keeper, &facade, "m1", &live);

    let keyring = keeper.keyring().unwrap();
    let read = read_versions(&keyring.key, &facade, FIELD).unwrap();
    assert!(create_version_in(&keyring, &facade, FIELD, 2, None, None, true, ACTIVE).unwrap());
    for version in &read.opened {
        demote_version(&keyring.key, &facade, FIELD, version, None).unwrap();
    }
    keeper.note_keyring_generation(FIELD, 2).unwrap();
    // (the held key is field.1 until the keyring is read again; not asserted, as another test's change in this process
    // reads it again too)

    cluster_beat(&keeper, &facade, "m1", &live);
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.2");
}

/// A value sealed under `mesh-radio-key` (a radio's kept private key, plans/archive/Chat-Mesh.md §4.12) opens only as
/// it was sealed: with its associated data, its label and its key id, unchanged; and with a radio's key kept, a lost
/// `mesh-radio-key` row is refused rather than made again, as the field key's is.
#[test]
fn a_sealed_value_opens_only_as_sealed_and_a_lost_mesh_radio_key_is_refused_while_one_is_kept() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    with_test_ring(Arc::clone(&keeper), facade.clone(), || {
        let ad: [&[u8]; 2] = [b"moqui.chat.MeshRadio.keySealed", b"MR1"];
        let sealed = seal_value(MESH_RADIO_KEY, "mesh-radio-key", &ad, b"a radio's key")
            .unwrap()
            .unwrap();
        let (value, active) = open_value(MESH_RADIO_KEY, "mesh-radio-key", &ad, &sealed)
            .unwrap()
            .unwrap();
        assert_eq!(value.as_slice(), b"a radio's key");
        assert!(active);
        // another row's associated data, or another label: refused
        let other: [&[u8]; 2] = [b"moqui.chat.MeshRadio.keySealed", b"MR2"];
        assert!(open_value(MESH_RADIO_KEY, "mesh-radio-key", &other, &sealed).is_err());
        assert!(open_value(MESH_RADIO_KEY, "another label", &ad, &sealed).is_err());
        // a changed ciphertext, a key id the keyring holds no version of, no key id at all: refused
        let (key_id, body) = sealed.rsplit_once(':').unwrap();
        let mut bytes = crate::seal::decode(body).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let tampered = format!("{key_id}:{}", crate::seal::encode(&bytes));
        assert!(open_value(MESH_RADIO_KEY, "mesh-radio-key", &ad, &tampered).is_err());
        let unknown = format!("mesh-radio-key.9:{body}");
        assert!(open_value(MESH_RADIO_KEY, "mesh-radio-key", &ad, &unknown).is_err());
        assert!(open_value(MESH_RADIO_KEY, "mesh-radio-key", &ad, body).is_err());

        // a radio's key kept; its key rows lost: refused, not made again over it
        let mut radio = facade.make_value("moqui.chat.MeshRadio").unwrap();
        radio.set("meshRadioId", Value::string("MR1"));
        radio.set("keySealed", Value::string(&sealed));
        radio.create(&facade).unwrap();
        for row in facade
            .find(ENTITY)
            .unwrap()
            .eq("purpose", Value::string(MESH_RADIO_KEY))
            .use_cache(false)
            .list()
            .unwrap()
            .iter()
        {
            row.clone().delete(&facade).unwrap();
        }
        changed();
        let refused = seal_value(MESH_RADIO_KEY, "mesh-radio-key", &ad, b"x").unwrap_err();
        assert!(refused.message().contains("holds encrypted values"), "{refused}");
    });
}

/// v5.0.0-11.1.1, the last phase of a key: `retire` deletes a replaced version's row once nothing needs it, and what is
/// under the new version still reads. Refused while the database holds a value under it (a live one or a copy in the
/// audit log), for an active key, for a signing key that still verifies and within a day of the rotation. Not shown: a
/// backup from before still holds the key.
#[test]
fn a_replaced_key_is_destroyed_only_once_nothing_needs_it() {
    const NOW: std::time::Duration = std::time::Duration::ZERO;
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    let refused = |key_id: &str, wait, why: &str| {
        let err = retire_after(&keeper, &facade, key_id, wait).unwrap_err();
        assert!(err.message().contains(why), "{key_id}: {err}");
    };
    put_secret(&facade, "R1", "moved by the rewrap");
    refused("field.1", NOW, "is active");
    refused("field.7", NOW, "holds no key");
    refused("nothing.1", NOW, "nothing");

    rotate(&keeper, &facade, FIELD, false).unwrap();
    refused("field.1", NOW, "a value of moqui.test.TestSecret.secretText");
    moqui_entity::entity::rewrap::rewrap_entity(&facade, "moqui.test.TestSecret").unwrap();
    let day = retire(&keeper, &facade, "field.1").unwrap_err();
    assert!(day.message().contains("less than 24 hours ago"), "{day}");
    retire_after(&keeper, &facade, "field.1", NOW).unwrap();
    assert_eq!(field_rows(&facade).len(), 1, "the row and its wrapped key are gone");
    assert_eq!(facade.field_keys().unwrap().unwrap().ids(), ["field.2"]);
    assert_eq!(read_secret(&facade, "R1").as_deref(), Some("moved by the rewrap"));
    let next = rotate(&keeper, &facade, FIELD, false).unwrap();
    assert_eq!(next.key_id, "field.3", "its id is not used again");
    moqui_entity::entity::rewrap::rewrap_entity(&facade, "moqui.test.TestSecret").unwrap();
    let mut copy = facade.make_value("moqui.entity.EntityAuditLog").unwrap();
    copy.set("auditHistorySeqId", Value::string("R1"));
    copy.set("oldValueText", Value::string("v2:field.2:a copy"));
    copy.create(&facade).unwrap();
    refused("field.2", NOW, "EntityAuditLog.oldValueText");

    // a signing key: while it verifies, and once an emergency ended that
    purpose_versions(&keeper, &facade, SESSION).unwrap();
    rotate(&keeper, &facade, SESSION, false).unwrap();
    refused("session.1", NOW, "still verifies");
    rotate(&keeper, &facade, SESSION, true).unwrap();
    retire_after(&keeper, &facade, "session.1", NOW).unwrap();
    assert_eq!(state_of(&facade, "session.3"), ACTIVE);
}

/// The other encryption purposes: a radio's kept key names its version, and a vault item under machine access, which
/// names none, counts as under the old one until it opens under the new.
#[test]
fn a_radios_key_or_a_vault_items_machine_access_keeps_its_key_version() {
    const NOW: std::time::Duration = std::time::Duration::ZERO;
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    with_test_ring(Arc::clone(&keeper), facade.clone(), || {
        let mut radio = facade.make_value("moqui.chat.MeshRadio").unwrap();
        radio.set("meshRadioId", Value::string("MR1"));
        let sealed = || Value::string(seal_value(MESH_RADIO_KEY, "x", &[b"MR1"], b"key").unwrap().unwrap());
        radio.set("keySealed", sealed());
        radio.create(&facade).unwrap();
        rotate(&keeper, &facade, MESH_RADIO_KEY, false).unwrap();
        let held = retire_after(&keeper, &facade, "mesh-radio-key.1", NOW).unwrap_err();
        assert!(held.message().contains("moqui.chat.MeshRadio"), "{held}");
        radio.set("keySealed", sealed());
        radio.update(&facade).unwrap();
        retire_after(&keeper, &facade, "mesh-radio-key.1", NOW).unwrap();

        let machine = || sealing_keys(VAULT_MACHINE, VAULT_MACHINE).unwrap().unwrap().remove(0).1;
        let item = |key: &Key32| {
            let sealed = moqui_vault::machine::seal(key, "E1", "V1", "I1", &Key32::random(&mut OsRng), &mut OsRng);
            Value::string(moqui_vault::text::hex(&sealed))
        };
        let mut access = facade.make_value(MACHINE_ACCESS).unwrap();
        for (name, value) in [("environmentId", "E1"), ("vaultId", "V1"), ("vaultItemId", "I1")] {
            access.set(name, Value::string(value));
        }
        access.set("sealedItemKey", item(&machine()));
        access.create(&facade).unwrap();
        rotate(&keeper, &facade, VAULT_MACHINE, false).unwrap();
        let held = retire_after(&keeper, &facade, "vault-machine.1", NOW).unwrap_err();
        assert!(held.message().contains(MACHINE_ACCESS), "{held}");
        access.set("sealedItemKey", item(&machine()));
        access.update(&facade).unwrap();
        retire_after(&keeper, &facade, "vault-machine.1", NOW).unwrap();
    });
}
