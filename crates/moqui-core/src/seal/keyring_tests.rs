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

/// The keyring of S1 (plans/Sealed-Secrets.md §3.1): the field data key made once as a keyring row, wrapped under the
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
    assert_eq!(to_plain_string(row.get("keyId").unwrap()), "field.1");
    assert_eq!(to_plain_string(row.get("state").unwrap()), ACTIVE);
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
/// (plans/Sealed-Secrets.md §3.2).
#[test]
fn a_changed_or_dropped_keyring_row_is_refused() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    put_secret(&facade, "D1", "kept under field.1");
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");

    // the state changed to decrypt-only by a writer: its wrap no longer opens, so the newest that opens is older than
    // the record
    let mut row = field_rows(&facade).get(0).unwrap().clone();
    row.set("state", Value::string(DECRYPT_ONLY));
    row.update(&facade).unwrap();
    facade.clear_field_keys();
    changed();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("a key row was dropped"), "{err}");

    // the row dropped while a value written under it remains: refused, and no key is made in its place
    row.delete(&facade).unwrap();
    facade.clear_field_keys();
    changed();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("holds encrypted values"), "{err}");
    assert!(field_rows(&facade).is_empty());
}

/// A new or cleaned database under a kept seal (`./moq clean-dev` keeps seal.json) holds no key row and no value
/// written under one: the field key is made again and recorded, and the server goes on.
#[test]
fn a_clean_database_under_a_kept_seal_makes_the_field_key_again() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let first = crate::testing::open();
    install(&first, Arc::clone(&keeper));
    put_secret(&first, "C1", "in the first database");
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
        Some(&1)
    );
}

/// A row a writer of the database adds that does not open moves nothing: the active key stays, seal.json keeps its
/// generation, and once the row goes the server still opens (plans/Sealed-Secrets.md §3.2).
#[test]
fn a_row_that_does_not_open_does_not_move_the_record() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");

    let mut junk = facade.make_value(ENTITY).unwrap();
    junk.set("keyId", Value::string("field.999"));
    junk.set("purpose", Value::string(FIELD));
    junk.set("generation", Value::I64(999));
    junk.set("state", Value::string(ACTIVE));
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
    newer.set("keyId", Value::string("field.2"));
    newer.set("purpose", Value::string(FIELD));
    newer.set("generation", Value::I64(2));
    newer.set("state", Value::string(DECRYPT_ONLY));
    newer.set(
        "wrappedKey",
        Value::string(wrap_row(
            &keyring.key,
            "field.2",
            FIELD,
            DECRYPT_ONLY,
            2,
            None,
            &Key32::random(&mut OsRng),
        )),
    );
    newer.create(&facade).unwrap();
    facade.clear_field_keys();
    changed();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("not active"), "{err}");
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

/// Sealed, the keys are dropped and an encrypt is refused; the bundle names the keyring, and a rekey keeps it open.
#[test]
fn sealed_keys_are_dropped_and_the_bundle_names_the_keyring() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert!(facade.field_keys().unwrap().is_some());
    let bundle: serde_json::Value = serde_json::from_str(&keeper.export_bundle().unwrap()).unwrap();
    let id = keeper.seal_file().unwrap().keyring.unwrap().id;
    assert_eq!(bundle["keyring_id"], serde_json::Value::String(id));
    keeper.seal();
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
                to_plain_string(row.get("keyId").unwrap()),
                to_plain_string(row.get("state").unwrap()),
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
    let inventory = inventory(&facade).unwrap();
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
        .eq("keyId", Value::string("session.1"))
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
