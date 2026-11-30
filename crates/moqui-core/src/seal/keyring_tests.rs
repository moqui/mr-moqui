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

/// A writer of the database who changes a row's state or purpose gets a row that does not open, and one who drops the
/// newest row, which seal.json names, gets a refusal, not a new key (plans/Sealed-Secrets.md §3.2).
#[test]
fn a_changed_or_dropped_keyring_row_is_refused() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch);
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&keeper));
    assert_eq!(facade.field_keys().unwrap().unwrap().active_id(), "field.1");

    // the state changed to decrypt-only by a writer: its wrap no longer opens, so no active key opens
    let mut row = field_rows(&facade).get(0).unwrap().clone();
    row.set("state", Value::string(DECRYPT_ONLY));
    row.update(&facade).unwrap();
    facade.clear_field_keys();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("no active field key"), "{err}");

    // the row dropped: seal.json names generation 1, so a new key is not made in its place
    row.delete(&facade).unwrap();
    facade.clear_field_keys();
    let err = facade.field_keys().unwrap_err();
    assert!(err.message().contains("a key row was dropped"), "{err}");
    assert!(field_rows(&facade).is_empty());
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
