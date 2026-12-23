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
use crate::entity::{EntityDataWriter, EntityFacade};
use crate::seal::{file, Keeper, Mode, SealConf};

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
    let (backup, _) = writer.text().unwrap();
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

/// A full backup says, as an error of its result, how many values of encrypted fields it is without and which: one in a
/// format of Moqui Java or in plain text, which a restore would lose. So also for the records written below another.
/// One that has them all, and a file that leaves encrypted fields out by rule, say nothing.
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
    let store = |id: &str, stored: &str| {
        facade
            .transactions_for(TOKEN)
            .unwrap()
            .with_reserve(|conn| {
                conn.execute(
                    "UPDATE \"email_server_access_token\" SET \"access_token\" = ? WHERE \"email_server_id\" = ?",
                    &[Value::string(stored), Value::string(id)],
                )
            })
            .unwrap();
    };
    let written = |entity: &str, full: bool| {
        context.message().clear_errors();
        let mut writer = EntityDataWriter::new(&facade);
        writer.entity_name(entity).dependent_levels(1).full(full);
        let (text, _) = writer.text().unwrap();
        (text, context.message().errors().join("\n"))
    };
    // the tokens by themselves, then each below its server
    for entity in [TOKEN, SERVER] {
        let (text, errors) = written(entity, true);
        assert_eq!((text.matches("v2:").count(), errors.as_str()), (3, ""), "{entity}");
    }
    store("S2", JAVA);
    store("S3", "never encrypted");
    for entity in [TOKEN, SERVER] {
        let (text, errors) = written(entity, true);
        assert_eq!(text.matches("v2:").count(), 1, "{entity}: {text}");
        assert!(!text.contains(JAVA) && !text.contains("never encrypted"), "{text}");
        for part in [
            "not complete",
            "2 values",
            "accessToken of moqui.basic.email.EmailServerAccessToken (2)",
            "rewrap",
        ] {
            assert!(errors.contains(part), "{entity}: {errors}");
        }
        assert_eq!(written(entity, false).1, "", "{entity}");
    }
}
