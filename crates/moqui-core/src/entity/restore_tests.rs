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

//! A full backup restored into a clean database under the same seal (plans/archive/Sealed-Secrets.md §3.10): the backup
//! carries the keyring's rows first, so the restore holds the keys before the values written under them, and reads
//! every encrypted field back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moqui_lib::object::Value;

use crate::entity::load_feed::{error_chain, load_entity_data, LoadOptions};
use crate::entity::{DataFileType, EntityDataWriter, EntityFacade};
use crate::seal::{file, Keeper, Mode, SealConf};
use crate::transaction::TransactionAttribute;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-restore-{}-{}",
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

fn read_secret(facade: &EntityFacade, id: &str) -> Option<String> {
    facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string(id))
        .use_cache(false)
        .one()
        .unwrap()
        .and_then(|row| row.get("secretText").and_then(Value::as_str).map(str::to_string))
}

#[test]
fn a_backup_restored_into_a_clean_database_under_the_same_seal_reads_every_encrypted_field() {
    let scratch = Scratch::new();
    let keeper = Keeper::open(&file::path_in(&scratch.0), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    let keeper = Arc::new(keeper);

    let facade = crate::testing::open();
    crate::seal::keyring::install(&facade, Arc::clone(&keeper));
    let mut foo = facade.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string("R1"));
    foo.create(&facade).unwrap();
    let mut secret = facade.make_value("moqui.test.TestSecret").unwrap();
    secret.set("fooId", Value::string("R1"));
    secret.set("secretText", Value::string("kept across the restore"));
    secret.create(&facade).unwrap();

    let mut writer = EntityDataWriter::new(&facade);
    writer
        .entity_name("moqui.test.TestSecret")
        .entity_name("moqui.test.Foo")
        .entity_name("moqui.security.SecretKeyring");
    writer.full(true);
    // as a service runs: in a transaction whose cache is on, which holds a row it wrote and answers a find with rows
    // it opened
    let tx = facade.transactions_for("moqui.test.TestSecret").unwrap();
    let (backup, _) = tx
        .run(TransactionAttribute::Cache, None, || {
            for (entity, fields) in [
                ("moqui.test.Foo", &[("fooId", "R2")][..]),
                (
                    "moqui.test.TestSecret",
                    &[("fooId", "R2"), ("secretText", "made in the backup's transaction")][..],
                ),
            ] {
                let mut row = facade.make_value(entity)?;
                for (name, value) in fields {
                    row.set(*name, Value::string(*value));
                }
                row.create(&facade)?;
            }
            assert_eq!(read_secret(&facade, "R1").as_deref(), Some("kept across the restore"));
            writer.text()
        })
        .unwrap();
    assert_eq!(writer.left_out(), None);
    let keyring_at = backup.find("SecretKeyring").expect("the keyring is in the backup");
    assert!(keyring_at < backup.find("TestSecret").unwrap(), "{backup}");
    assert!(!backup.contains("kept across the restore"), "{backup}");

    // a clean database under the same seal: the load brings the keyring before the value, which then opens
    let clean = crate::testing::open();
    crate::seal::keyring::install(&clean, Arc::clone(&keeper));
    let path = scratch.0.join("backup.xml");
    std::fs::write(&path, &backup).unwrap();
    load_entity_data(&clean, path.to_str().unwrap(), &LoadOptions::default()).unwrap();
    assert_eq!(read_secret(&clean, "R1").as_deref(), Some("kept across the restore"));
    assert_eq!(
        read_secret(&clean, "R2").as_deref(),
        Some("made in the backup's transaction")
    );

    // under another seal the same backup's value does not open, and the load refuses it by name rather than store
    // its ciphertext as text (the default store path, as a data file's records take)
    let other_scratch = Scratch::new();
    let other = Keeper::open(&file::path_in(&other_scratch.0), SealConf::with_purpose("dev")).unwrap();
    other.start(Mode::Unattended).unwrap();
    let foreign = crate::testing::open();
    crate::seal::keyring::install(&foreign, Arc::new(other));
    // its own key made first, outside the load (the test database takes one writer at a time)
    let mut foo = foreign.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string("R9"));
    foo.create(&foreign).unwrap();
    let mut own = foreign.make_value("moqui.test.TestSecret").unwrap();
    own.set("fooId", Value::string("R9"));
    own.set("secretText", Value::string("its own"));
    own.create(&foreign).unwrap();
    // with its keyring rows, which have the ids of this server's: refused before they are written, saying whose they are,
    // so the keys here open what they did, at once
    std::fs::write(&path, &backup).unwrap();
    let refused = load_entity_data(&foreign, path.to_str().unwrap(), &LoadOptions::default()).unwrap_err();
    let reason = error_chain(&refused);
    assert!(
        reason.contains("another instance's, or is from before a new root key") && !reason.contains("keyring-reset"),
        "{reason}"
    );
    assert_eq!(read_secret(&foreign, "R9").as_deref(), Some("its own"));
    // as a snapshot the records with no such value go in, and the others are named
    let restore = LoadOptions {
        restore: true,
        ..LoadOptions::default()
    };
    let loaded = load_entity_data(&foreign, path.to_str().unwrap(), &restore).unwrap();
    assert_eq!(loaded.records, 2, "{loaded:?}");
    let reasons: Vec<&str> = loaded.failures.iter().map(|failure| failure.reason.as_str()).collect();
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert!(
        reasons[0].contains("moqui.security.SecretKeyring not loaded: [secretKeyringId=field.1]")
            && reasons[0].contains("another instance's"),
        "{reasons:?}"
    );
    assert!(
        reasons[1].contains("2 records of moqui.test.TestSecret") && reasons[1].contains("secretText"),
        "{reasons:?}"
    );
    assert_eq!(read_secret(&foreign, "R9").as_deref(), Some("its own"));
    assert_eq!(read_secret(&foreign, "R1"), None);

    // a row of another seal that this database has already is no failure of its own snapshot, and a changed one is
    let mut kept = foreign.make_value("moqui.security.SecretKeyring").unwrap();
    kept.set("secretKeyringId", Value::string("field.other"));
    kept.set("purpose", Value::string("field"));
    kept.set("generation", Value::I64(1));
    kept.set("stateCode", Value::string("decrypt-only"));
    kept.set("wrappedKey", Value::string("a2VwdA=="));
    kept.create(&foreign).unwrap();
    let mut writer = EntityDataWriter::new(&foreign);
    writer.entity_name("moqui.security.SecretKeyring");
    writer.full(true);
    let (own, _) = writer.text().unwrap();
    assert!(own.contains("field.other"), "{own}");
    std::fs::write(&path, &own).unwrap();
    let loaded = load_entity_data(&foreign, path.to_str().unwrap(), &restore).unwrap();
    assert!(loaded.failures.is_empty(), "{loaded:?}");
    std::fs::write(&path, own.replace("a2VwdA==", "b3RoZXI=")).unwrap();
    let loaded = load_entity_data(&foreign, path.to_str().unwrap(), &restore).unwrap();
    assert_eq!(loaded.failures.len(), 1, "{loaded:?}");
    assert_eq!(read_secret(&foreign, "R9").as_deref(), Some("its own"));

    let only_value = backup
        .lines()
        .filter(|line| !line.contains("SecretKeyring"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&path, only_value).unwrap();
    let refused = load_entity_data(&foreign, path.to_str().unwrap(), &LoadOptions::default()).unwrap_err();
    assert!(
        error_chain(&refused).contains("secretText"),
        "{}",
        error_chain(&refused)
    );
    assert_eq!(read_secret(&foreign, "R1"), None);
}

/// A full backup says how many values of encrypted fields it is without and which: one in a format of Moqui Java or in
/// plain text, which a restore would lose. So also for the records written below another, in a transaction with a cache
/// and with none, in each file type. One that has them all, and a file that leaves encrypted fields out by rule, say
/// nothing. A value it has is the text the row holds, not one sealed again.
#[test]
fn a_full_backup_says_which_encrypted_values_it_is_without() {
    const JAVA: &str = "00112233445566778899aabbccddeeff";
    const SERVER: &str = "moqui.basic.email.EmailServer";
    const TOKEN: &str = "moqui.basic.email.EmailServerAccessToken";
    let scratch = Scratch::new();
    let keeper = Keeper::open(&file::path_in(&scratch.0), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    let facade = crate::testing::open();
    crate::seal::keyring::install(&facade, Arc::new(keeper));
    let context = crate::context::ExecutionContextFactory::test_context();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let _authz = context.disable_authz();
    for id in ["S1", "S2", "S3"] {
        let mut server = facade.make_value(SERVER).unwrap();
        server.set("emailServerId", Value::string(id));
        server.create(&facade).unwrap();
        let mut token = facade.make_value(TOKEN).unwrap();
        token.set("emailServerId", Value::string(id));
        token.set("accessToken", Value::string("the plain token"));
        token.create(&facade).unwrap();
    }
    let tx = facade.transactions_for(TOKEN).unwrap();
    let store = |id: &str, stored: &str| {
        tx.with_reserve(|conn| {
            conn.execute(
                "UPDATE \"email_server_access_token\" SET \"access_token\" = ? WHERE \"email_server_id\" = ?",
                &[Value::string(stored), Value::string(id)],
            )
        })
        .unwrap();
    };
    let stored: Vec<String> = facade
        .find(TOKEN)
        .unwrap()
        .stored()
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| row.sealed_field("accessToken").unwrap().stored.to_string())
        .collect();
    assert_eq!(stored.len(), 3);
    let written = |entity: &str, file_type: DataFileType, full: bool, cache: TransactionAttribute| {
        let mut writer = EntityDataWriter::new(&facade);
        writer
            .entity_name(entity)
            .dependent_levels(1)
            .file_type(file_type)
            .full(full);
        let (text, _) = tx.run(cache, None, || writer.text()).unwrap();
        (text, writer.left_out().unwrap_or_default().to_string())
    };
    // the tokens by themselves, then each below its server, which a CSV does not write
    let cases = || {
        use TransactionAttribute::{Cache, UseOrBegin};
        [
            (TOKEN, DataFileType::Xml, UseOrBegin),
            (TOKEN, DataFileType::Xml, Cache),
            (TOKEN, DataFileType::Json, Cache),
            (TOKEN, DataFileType::Csv, Cache),
            (SERVER, DataFileType::Xml, UseOrBegin),
            (SERVER, DataFileType::Xml, Cache),
            (SERVER, DataFileType::Json, Cache),
        ]
    };
    for (entity, file_type, cache) in cases() {
        let (text, left_out) = written(entity, file_type, true, cache);
        assert!(stored.iter().all(|value| text.contains(value)), "{entity}: {text}");
        assert_eq!(left_out, "", "{entity}");
    }
    store("S2", JAVA);
    store("S3", "never encrypted");
    for (entity, file_type, cache) in cases() {
        let (text, left_out) = written(entity, file_type, true, cache);
        assert_eq!(text.matches("v2:").count(), 1, "{entity}: {text}");
        assert!(!text.contains(JAVA) && !text.contains("never encrypted"), "{text}");
        for part in [
            "not complete",
            "2 values",
            "accessToken of moqui.basic.email.EmailServerAccessToken (2)",
            "rewrap",
        ] {
            assert!(left_out.contains(part), "{entity}: {left_out}");
        }
        assert_eq!(written(entity, file_type, false, cache).1, "", "{entity}");
    }
}

/// A find of stored rows in a transaction with a cache sees what the transaction holds and has not written, of the
/// entity and of a view's members, and gives each encrypted value as the database has it. Any other find there answers
/// from memory, opened, which is why a path that carries ciphertext asks for stored rows. A sim needs a real
/// database: moqui-host's `a_find_of_stored_rows_is_sealed_in_a_sim`.
#[test]
fn a_find_of_stored_rows_sees_held_writes_and_opens_nothing() {
    const SECRET: &str = "moqui.test.TestSecret";
    let scratch = Scratch::new();
    let keeper = Keeper::open(&file::path_in(&scratch.0), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    let facade = crate::testing::open();
    crate::seal::keyring::install(&facade, Arc::new(keeper));
    let mut foo = facade.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string("H1"));
    foo.create(&facade).unwrap();
    let write = |text: &str| {
        let mut secret = facade.make_value(SECRET)?;
        secret.set("fooId", Value::string("H1"));
        secret.set("secretText", Value::string(text));
        secret.create_or_update(&facade).map(|_| ())
    };
    // it makes the field key too: this database shows a transaction only what was there when it began
    write("before").unwrap();
    let sealed_in = |find: crate::entity::EntityFind| {
        let row = find.list()?.into_values().pop().unwrap();
        let sealed = row.sealed_field("secretText").map(|sealed| sealed.stored.to_string());
        let read = row.get("secretText").and_then(Value::as_str).map(str::to_string);
        Ok::<_, moqui_lib::error::Error>((sealed, read))
    };
    let tx = facade.transactions_for(SECRET).unwrap();
    let held = tx
        .run(TransactionAttribute::Cache, None, || {
            write("held")?;
            let ordinary = sealed_in(facade.find(SECRET)?)?;
            assert_eq!(ordinary, (None, Some("held".to_string())), "opened, from memory");
            let (sealed, read) = sealed_in(facade.find(SECRET)?.stored())?;
            assert_eq!(read.as_deref(), Some("held"));
            Ok::<_, moqui_lib::error::Error>(sealed.expect("as stored"))
        })
        .unwrap();
    assert!(held.starts_with("v2:"), "{held}");
    let after = sealed_in(facade.find(SECRET).unwrap()).unwrap();
    assert_eq!(after.0.as_deref(), Some(held.as_str()), "the text the row holds");

    // a view, whose member the transaction holds a write of
    let of_view = tx
        .run(TransactionAttribute::Cache, None, || {
            write("held again")?;
            sealed_in(facade.find("moqui.test.FooAndSecret")?.stored())
        })
        .unwrap();
    assert!(of_view.0.is_some_and(|sealed| sealed.starts_with("v2:")));
    assert_eq!(of_view.1.as_deref(), Some("held again"));
}
