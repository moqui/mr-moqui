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

//! The secret store of S4 (plans/archive/Sealed-Secrets.md §3.1): SecretValue rows sealed under their name and generation, a
//! generated secret made once into its row, a boot with no seal that keeps nothing, and the names a script never gets.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moqui_lib::object::{to_plain_string, Value};

use super::*;
use crate::seal::{file, Keeper, Mode, SealConf};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-secrets-{}-{}",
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

fn opened(scratch: &Scratch, purpose: &str) -> Arc<Keeper> {
    let keeper = Keeper::open(&file::path_in(&scratch.0), SealConf::with_purpose(purpose)).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    Arc::new(keeper)
}

fn row(facade: &EntityFacade, name: &str) -> Option<crate::entity::EntityValue> {
    facade
        .find(ENTITY)
        .unwrap()
        .eq("secretName", Value::string(name))
        .one()
        .unwrap()
}

#[test]
fn a_secret_value_is_sealed_under_its_name_and_generation_and_a_moved_row_does_not_open() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    write_to(&keeper, Some(&facade), "ops-token", "the-ops-token-value").unwrap();
    assert_eq!(
        read_from(&keeper, &facade, "ops-token").unwrap().unwrap().as_str(),
        "the-ops-token-value"
    );
    let stored = row(&facade, "ops-token").unwrap();
    let sealed = to_plain_string(stored.get("sealedValue").unwrap());
    assert!(!sealed.contains("the-ops-token-value"));
    assert!(!sealed.contains(&encode(b"the-ops-token-value")));
    assert_eq!(generation_of(&stored), 1);
    write_to(&keeper, Some(&facade), "ops-token", "the-second-value").unwrap();
    assert_eq!(generation_of(&row(&facade, "ops-token").unwrap()), 2);

    // a database writer copies the sealed value to another name: it does not open there, and the others still read
    let mut moved = facade.make_value(ENTITY).unwrap();
    moved.set("secretName", Value::string("moved-token"));
    moved.set("generation", Value::I64(2));
    moved.set(
        "sealedValue",
        row(&facade, "ops-token").unwrap().get("sealedValue").unwrap().clone(),
    );
    moved.create(&facade).unwrap();
    let again = opened(&scratch, "dev");
    assert!(read_from(&again, &facade, "moved-token").unwrap().is_none());
    assert_eq!(
        read_from(&again, &facade, "ops-token").unwrap().unwrap().as_str(),
        "the-second-value"
    );
    // list names and generations, never a value; remove
    let listed = list_from(&again, Some(&facade)).unwrap();
    assert!(listed.contains(&Listed {
        name: "ops-token".to_string(),
        kind: "value",
        generation: 2,
        recorded: None,
        missing: false
    }));
    assert!(remove_from(&again, Some(&facade), "ops-token").unwrap());
    assert!(read_from(&again, &facade, "ops-token").unwrap().is_none());
    let left = |listed: Vec<Listed>| listed.iter().any(|one| one.name == "ops-token");
    assert!(!left(list_from(&again, Some(&facade)).unwrap()));
    assert!(ages(&again, &facade)
        .unwrap()
        .iter()
        .all(|(name, _)| name != "ops-token"));
    assert!(
        !remove_from(&again, Some(&facade), "ops-token").unwrap(),
        "removed once"
    );
}

#[test]
fn a_bootstrap_secret_goes_to_seal_json_and_seal_drops_the_opened_values() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    write_to(&keeper, Some(&facade), DATASOURCE_PASSWORD, "db-password-value").unwrap();
    assert!(row(&facade, DATASOURCE_PASSWORD).is_none());
    assert_eq!(
        keeper
            .bootstrap_secret(DATASOURCE_PASSWORD)
            .unwrap()
            .unwrap()
            .as_slice(),
        b"db-password-value"
    );
    let text = std::fs::read_to_string(file::path_in(&scratch.0)).unwrap();
    assert!(!text.contains("db-password-value"));
    // the spelling of a selector does not matter
    assert!(is_bootstrap("entity-facade/datasource[transactional]@password"));
    assert!(is_bootstrap("entity-facade@crypt-pass") && is_bootstrap(EDGE_MEMBER_KEY));
    // the embedded cluster's roles sign in before the database can be read; an operator may remove their passwords,
    // which the next start makes again, and not the superuser's
    assert!(is_bootstrap(EMBEDDED_APP_PASSWORD) && is_bootstrap(EMBEDDED_REPLICATION_PASSWORD));
    assert!(!guarded(EMBEDDED_APP_PASSWORD) && guarded(DATASOURCE_PASSWORD));
    assert!(!is_bootstrap("webapp-list/webapp[webroot]/session-config@cookie-key"));

    write_to(&keeper, Some(&facade), "opened-token", "opened").unwrap();
    assert!(read_from(&keeper, &facade, "opened-token").unwrap().is_some());
    keeper.seal();
    assert!(read_from(&keeper, &facade, "opened-token").is_err());
    assert!(lock(&keeper.secret_values).values.is_empty());
}

#[test]
fn a_generated_secret_is_made_once_into_its_row_and_answers_the_conf_reader() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><push><web vapid-key="CHANGEME"/></push><entity-facade crypt-pass="MoquiDefaultPassword:CHANGEME"/></moqui-conf>"#,
    );
    ctx.factory().set_entity(facade.clone());
    ctx.factory().set_seal_keeper(Arc::clone(&keeper));
    let made = ctx
        .factory()
        .secret("push/web@vapid-key")
        .unwrap()
        .expect("made at first use");
    assert_eq!(made.len(), 44);
    assert_eq!(ctx.factory().secret("push/web@vapid-key").unwrap().unwrap(), made);
    assert!(row(&facade, "push/web@vapid-key").is_some());
    // the shim of the readers that take a String
    assert_eq!(
        ctx.factory().conf_value("push/web@vapid-key").unwrap().value,
        made.as_str()
    );
    // a restart reads the row, and does not make another
    let restarted = opened(&scratch, "dev");
    assert_eq!(
        read_from(&restarted, &facade, "push/web@vapid-key").unwrap().unwrap(),
        made
    );
    // a value the conf leaves at CHANGEME but the schema does not mark generated is not made
    assert!(ctx.factory().secret("push/fcm@service-account").unwrap().is_none());
}

#[test]
fn a_boot_with_no_seal_keeps_nothing_and_names_operator_init() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "production");
    assert!(keeper.is_ephemeral());
    let facade = crate::testing::open();
    let err = write_to(&keeper, Some(&facade), "ops-token", "value").unwrap_err();
    assert!(err.to_string().contains("moqui operator init"), "{err}");
    // nothing is made under a memory-only root
    let err = bootstrap_or_make(&keeper, DATASOURCE_PASSWORD, random_secret).unwrap_err();
    assert!(err.to_string().contains("moqui operator init"), "{err}");
    // a generated session or signing key lives in this process's memory only: no row, no seal.json, no .env
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><git-server lfs-token-key="CHANGEME"/><entity-facade crypt-pass="MoquiDefaultPassword:CHANGEME"/></moqui-conf>"#,
    );
    ctx.factory().set_entity(facade.clone());
    ctx.factory().set_seal_keeper(Arc::clone(&keeper));
    let held = ctx.factory().secret("git-server@lfs-token-key").unwrap().unwrap();
    assert_eq!(ctx.factory().secret("git-server@lfs-token-key").unwrap().unwrap(), held);
    assert!(row(&facade, "git-server@lfs-token-key").is_none());
    assert!(!file::path_in(&scratch.0).exists() && !scratch.0.join(".env").exists());

    // the crypt pass is left unset: the first encrypt fails naming the remedy, and `moqui load` refuses the boot
    assert!(ctx.factory().secret(CRYPT_PASS).unwrap().is_none());
    assert!(unsealed_without_crypt_pass(ctx.factory()));
    let conf = conf_with_secrets(ctx.factory()).unwrap();
    let pass = conf
        .first_named("entity-facade")
        .unwrap()
        .attribute("crypt-pass")
        .unwrap();
    assert!(pass.starts_with(crate::entity::crypto::REFUSED_PASS_PREFIX));
    let config = crate::entity::crypto::CryptConfig {
        pass,
        salt: String::new(),
        iterations: 10,
        algorithm: String::new(),
    };
    let err = crate::entity::crypto::encrypt("a card number", &config).unwrap_err();
    assert!(err.to_string().contains("moqui operator init"), "{err}");
    // a crypt pass the conf or the environment gives is used as given
    let given = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><entity-facade crypt-pass="an-operator-given-pass"/></moqui-conf>"#,
    );
    given.factory().set_seal_keeper(Arc::clone(&keeper));
    assert!(!unsealed_without_crypt_pass(given.factory()));
    let conf = conf_with_secrets(given.factory()).unwrap();
    assert_eq!(
        conf.first_named("entity-facade")
            .unwrap()
            .attribute("crypt-pass")
            .unwrap(),
        "an-operator-given-pass"
    );
}

/// Two members that make the cluster TLS pair at once keep one pair: the second finds the first's rows and takes both,
/// never one half of each.
#[cfg(feature = "cluster-tls")]
#[test]
fn a_generated_pair_is_made_in_one_transaction_and_a_lost_race_takes_the_winners_pair() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    let first = make(CLUSTER_CERT, Made::ClusterPair).unwrap();
    assert!(create_rows(&keeper, &facade, &first).unwrap().is_some());
    // the second member's pair finds the rows there and writes neither half
    let second = make(CLUSTER_KEY, Made::ClusterPair).unwrap();
    assert!(create_rows(&keeper, &facade, &second).unwrap().is_none());
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><cluster-member tls-cert="CHANGEME" tls-key="CHANGEME"/></moqui-conf>"#,
    );
    ctx.factory().set_entity(facade.clone());
    ctx.factory().set_seal_keeper(Arc::clone(&keeper));
    assert_eq!(ctx.factory().secret(CLUSTER_CERT).unwrap().unwrap(), first[0].1);
    assert_eq!(ctx.factory().secret(CLUSTER_KEY).unwrap().unwrap(), first[1].1);
}

/// A database an operator gave to another seal (`keyring-reset`) still holds the pair of the one before, which the start
/// needs: it is made again. A secret an operator put stays as it is, for the seal it is of. A seal the database was not
/// given to replaces nothing.
#[cfg(feature = "cluster-tls")]
#[test]
fn the_cluster_pair_of_a_seal_that_was_given_up_is_made_again() {
    let (first_dir, second_dir) = (Scratch::new(), Scratch::new());
    let facade = crate::testing::open();
    let conf = r#"<moqui-conf><cluster-member tls-cert="CHANGEME" tls-key="CHANGEME"/></moqui-conf>"#;
    let secret = |keeper: &Arc<Keeper>, name: &str| {
        let ctx = ExecutionContextFactory::test_context_with_conf(conf);
        ctx.factory().set_entity(facade.clone());
        ctx.factory().set_seal_keeper(Arc::clone(keeper));
        ctx.factory().secret(name).ok().flatten()
    };
    let first = opened(&first_dir, "dev");
    let before = secret(&first, CLUSTER_CERT).unwrap();
    write_to(&first, Some(&facade), "ops-token", "x").unwrap();
    let sealed = field(&row(&facade, "ops-token").unwrap(), "sealedValue");

    let second = opened(&second_dir, "dev");
    assert!(secret(&second, CLUSTER_CERT).is_none());
    assert_eq!(secret(&first, CLUSTER_CERT).unwrap(), before);
    crate::seal::keyring::accept_reset(&second, &facade, "field").unwrap();
    let after = secret(&second, CLUSTER_CERT).expect("made again");
    assert_ne!(after, before);
    assert!(secret(&second, CLUSTER_KEY).is_some());
    assert_eq!(field(&row(&facade, "ops-token").unwrap(), "sealedValue"), sealed);
}

/// `moqui operator secret rm` keeps the passes the fields and the connection depend on, and a new crypt pass needs
/// `--force` and keeps the old one as `crypt-pass-old`.
#[test]
fn the_crypt_pass_is_replaced_only_by_force_and_the_guarded_passes_are_not_removed() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    let old = keeper.bootstrap_secret(CRYPT_PASS).unwrap().expect("made at init");
    assert!(operator_put(&keeper, Some(&facade), CRYPT_PASS, "a-new-pass", false).is_err());
    operator_put(&keeper, Some(&facade), CRYPT_PASS, "a-new-pass", true).unwrap();
    assert_eq!(
        keeper.bootstrap_secret(CRYPT_PASS).unwrap().unwrap().as_slice(),
        b"a-new-pass"
    );
    assert_eq!(keeper.bootstrap_secret(CRYPT_PASS_OLD).unwrap().unwrap(), old);
    for name in [CRYPT_PASS, CRYPT_PASS_OLD, DATASOURCE_PASSWORD] {
        assert!(operator_remove(&keeper, Some(&facade), name).is_err(), "{name}");
    }
    write_to(&keeper, Some(&facade), "ops-token", "x").unwrap();
    assert_eq!(
        operator_remove(&keeper, Some(&facade), "ops-token").unwrap(),
        (true, None)
    );
}

/// A member whose seal is not the cluster's (it made its own against a shared database) is refused when it reads the
/// store, rather than making secrets of its own beside the cluster's.
#[test]
fn a_seal_under_which_no_stored_secret_opens_is_refused_with_an_alert() {
    let first_dir = Scratch::new();
    let second_dir = Scratch::new();
    let facade = crate::testing::open();
    let first = opened(&first_dir, "dev");
    write_to(&first, Some(&facade), "ops-token", "x").unwrap();
    let second = opened(&second_dir, "dev");
    let err = read_from(&second, &facade, "ops-token").unwrap_err();
    assert!(err.to_string().contains("not the one"), "{err}");
    // the callers of the next second get the same, and the rows are read again after it
    row(&facade, "ops-token").unwrap().delete(&facade).unwrap();
    let again = read_from(&second, &facade, "ops-token").unwrap_err();
    assert_eq!(again.to_string(), err.to_string());
    assert!(!lock(&second.secret_values).due());
    lock(&second.secret_values).retry_at = None;
    assert!(read_from(&second, &facade, "ops-token").unwrap().is_none());
}

/// The keeper of another member of the cluster: the same seal in a runtime of its own.
fn member_of(scratch: &Scratch, member: &Scratch) -> Arc<Keeper> {
    let own = file::path_in(&member.0);
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::copy(file::path_in(&scratch.0), own).unwrap();
    opened(member, "dev")
}

/// The row `backup` as a restored database has it.
fn restore(facade: &EntityFacade, backup: &crate::entity::EntityValue) {
    let mut row = facade.make_value(ENTITY).unwrap();
    for name in ["secretName", "generation", "sealedValue"] {
        row.set(name, backup.get(name).unwrap().clone());
    }
    row.update(facade).unwrap();
}

/// Read the rows again, as [`REFRESH`] has a server do.
fn read_again(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Option<String>, Error> {
    lock(&keeper.secret_values).clear();
    Ok(read_from(keeper, facade, name)?.map(|value| value.to_string()))
}

/// What `moqui operator secret accept` does once the operator agreed to what it lists.
fn accept(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<(Vec<String>, Vec<String>), Error> {
    let listed: Vec<_> = waiting(keeper, facade, name)?
        .into_iter()
        .map(|one| (one.name, one.held))
        .collect();
    let done = operator_accept(keeper, facade, &listed)?;
    assert_eq!(done.warning, None);
    Ok((done.taken, done.failed))
}

fn recorded(keeper: &Keeper, name: &str) -> Option<u64> {
    keeper.seal_file().unwrap().secret_generations.get(name).copied()
}

/// `seal.json` names the newest generation of each stored secret, on the member that put it and on the others as they
/// read it; a database of an earlier time is taken by an operator, once for the whole cluster, or by another put.
#[test]
fn a_stored_secret_of_an_earlier_generation_waits_for_an_operator_to_take_it() {
    let (scratch, member_dir) = (Scratch::new(), Scratch::new());
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    write_to(&keeper, Some(&facade), "ops-token", "the first").unwrap();
    write_to(&keeper, Some(&facade), "other-token", "another").unwrap();
    let member = member_of(&scratch, &member_dir);
    let backup = row(&facade, "ops-token").unwrap();
    write_to(&keeper, Some(&facade), "ops-token", "the second").unwrap();
    assert_eq!(recorded(&keeper, "ops-token"), Some(2));
    assert_eq!(recorded(&member, "ops-token"), Some(1));
    assert_eq!(
        read_again(&member, &facade, "ops-token").unwrap().as_deref(),
        Some("the second")
    );
    assert_eq!(recorded(&member, "ops-token"), Some(2));
    // a restart names it still
    assert_eq!(recorded(&opened(&scratch, "dev"), "ops-token"), Some(2));
    // nothing waits: accept has nothing to do
    assert!(accept(&keeper, &facade, "ops-token").is_err());
    assert_eq!(accept(&keeper, &facade, "all").unwrap(), (vec![], vec![]));

    // the database is restored from the backup
    restore(&facade, &backup);
    for server in [&keeper, &member] {
        let waits = read_again(server, &facade, "ops-token").unwrap_err().to_string();
        assert!(waits.contains("moqui operator secret accept ops-token"), "{waits}");
        assert!(row_value(server, &facade, "ops-token").is_err());
        assert_eq!(
            read_again(server, &facade, "other-token").unwrap().as_deref(),
            Some("another"),
            "the others serve"
        );
    }
    let listed = list_from(&keeper, Some(&facade)).unwrap();
    let one = listed.iter().find(|one| one.name == "ops-token").unwrap();
    assert_eq!((one.generation, one.recorded), (1, Some(2)));

    let waits = waiting(&member, &facade, "all").unwrap();
    assert_eq!(waits.len(), 1);
    assert_eq!((waits[0].held, waits[0].recorded, waits[0].removed), (1, 2, false));
    assert!(waits[0].written.ends_with(" UTC"), "{waits:?}");
    // only as it was listed
    let changed = operator_accept(&member, &facade, &[("ops-token".to_string(), 7)]).unwrap();
    assert!(
        changed.taken.is_empty() && changed.failed[0].contains("changed since it was listed"),
        "{changed:?}"
    );
    let (taken, failed) = accept(&member, &facade, "all").unwrap();
    assert_eq!((taken, failed), (vec!["ops-token".to_string()], vec![]));
    for server in [&keeper, &member] {
        assert_eq!(
            read_again(server, &facade, "ops-token").unwrap().as_deref(),
            Some("the first")
        );
        assert_eq!(recorded(server, "ops-token"), Some(3));
    }
    // or the secret is put again
    restore(&facade, &backup);
    assert!(read_again(&keeper, &facade, "ops-token").is_err());
    write_to(&keeper, Some(&facade), "ops-token", "the third").unwrap();
    assert_eq!(
        read_from(&keeper, &facade, "ops-token").unwrap().unwrap().as_str(),
        "the third"
    );
    assert_eq!(generation_of(&row(&facade, "ops-token").unwrap()), 4);
}

/// A removed secret stays removed on every member, whichever row a restored backup brings, until it is put again.
#[test]
fn a_removed_secret_stays_removed_on_every_member() {
    let (scratch, member_dir) = (Scratch::new(), Scratch::new());
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    write_to(&keeper, Some(&facade), "ops-token", "the first").unwrap();
    let member = member_of(&scratch, &member_dir);
    let backup = row(&facade, "ops-token").unwrap();
    assert!(remove_from(&keeper, Some(&facade), "ops-token").unwrap());
    assert!(read_again(&member, &facade, "ops-token").unwrap().is_none());
    restore(&facade, &backup);
    for server in [&keeper, &member] {
        assert!(read_again(server, &facade, "ops-token").is_err());
    }
    write_to(&member, Some(&facade), "ops-token", "the second").unwrap();
    assert_eq!(
        read_again(&keeper, &facade, "ops-token").unwrap().as_deref(),
        Some("the second")
    );
    // a backup from after the removal: what waits is the removal, and taken it is one again
    assert!(remove_from(&keeper, Some(&facade), "ops-token").unwrap());
    let removal = row(&facade, "ops-token").unwrap();
    write_to(&keeper, Some(&facade), "ops-token", "the third").unwrap();
    restore(&facade, &removal);
    assert!(waiting(&keeper, &facade, "ops-token").unwrap()[0].removed);
    assert_eq!(accept(&keeper, &facade, "ops-token").unwrap().0, ["ops-token"]);
    assert!(read_again(&keeper, &facade, "ops-token").unwrap().is_none());
}

/// A secret that is put, removed or accepted while `seal.json` cannot be written is so in the database, and the
/// operator is told; the next read records it.
#[cfg(unix)]
#[test]
fn an_operator_is_told_when_seal_json_could_not_record_a_secret() {
    use std::os::unix::fs::PermissionsExt as _;
    if rustix::process::geteuid().is_root() {
        return; // root writes in any directory
    }
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    let put = |value: &str| operator_put(&keeper, Some(&facade), "ops-token", value, false).unwrap();
    assert_eq!(put("the first"), None);
    let db = file::path_in(&scratch.0).parent().unwrap().to_path_buf();
    let mode = |mode| std::fs::set_permissions(&db, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let warning = put("the second");
    mode(0o700);
    assert!(warning.unwrap().contains("runtime/db"));
    assert_eq!(recorded(&keeper, "ops-token"), Some(1));
    assert_eq!(
        read_again(&keeper, &facade, "ops-token").unwrap().as_deref(),
        Some("the second")
    );
    assert_eq!(recorded(&keeper, "ops-token"), Some(2));
    let backup = row(&facade, "ops-token").unwrap();
    mode(0o500);
    let (removed, warning) = operator_remove(&keeper, Some(&facade), "ops-token").unwrap();
    mode(0o700);
    assert!(removed && warning.unwrap().contains("runtime/db"));
    assert!(read_again(&keeper, &facade, "ops-token").unwrap().is_none());
    restore(&facade, &backup);
    mode(0o500);
    let done = operator_accept(&keeper, &facade, &[("ops-token".to_string(), 2)]).unwrap();
    mode(0o700);
    assert_eq!(done.taken, ["ops-token"]);
    assert!(done.warning.unwrap().contains("runtime/db"));
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the second"));
}

/// A clean database under a kept seal has its generated secrets made again, above the generation the seal names.
#[test]
fn a_generated_secret_is_made_again_above_the_generation_the_seal_names() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let name = "push/web@vapid-key";
    let first = crate::testing::open();
    let made = row_or_create(&keeper, &first, name, || random_secret().unwrap()).unwrap();
    let clean = crate::testing::open();
    let listed = list_from(&keeper, Some(&clean)).unwrap();
    let gone = listed.iter().find(|one| one.name == name).unwrap();
    assert!(gone.missing && gone.generation == 1, "recorded, and no row");
    let again = row_or_create(&keeper, &clean, name, || random_secret().unwrap()).unwrap();
    assert_ne!(made, again);
    assert_eq!(generation_of(&row(&clean, name).unwrap()), 2);
    assert_eq!(recorded(&keeper, name), Some(2));
    assert_eq!(row_or_create(&keeper, &clean, name, || unreachable!()).unwrap(), again);
    // one that was removed is made again too
    assert!(remove_from(&keeper, Some(&clean), name).unwrap());
    row_or_create(&keeper, &clean, name, || random_secret().unwrap()).unwrap();
    assert_eq!(generation_of(&row(&clean, name).unwrap()), 4);
    // the database from before is kept as it is, for an operator to take
    assert!(row_or_create(&keeper, &first, name, || random_secret().unwrap()).is_err());
    assert_eq!(accept(&keeper, &first, name).unwrap().0, [name]);
    assert_eq!(row_or_create(&keeper, &first, name, || unreachable!()).unwrap(), made);
}

/// A key made after the rows were read into memory is there for the next reader, as a pairing's keys are.
#[test]
fn a_secret_made_after_the_rows_were_read_is_read_at_once() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    write_to(&keeper, Some(&facade), "ops-token", "one").unwrap();
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("one"));
    let made = row_or_create(&keeper, &facade, "helper-key", || random_secret().unwrap()).unwrap();
    assert_eq!(value(&keeper, &facade, "helper-key").as_deref(), Some(made.as_str()));
}

/// A script's `System.getProperty` answers no name the store keeps (SEC-SCR-03 extended to SecretValue names).
#[test]
fn a_name_the_store_keeps_is_a_secret_name() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open();
    assert!(!is_secret_name("secrets-test-relay-token"));
    write_to(&keeper, Some(&facade), "secrets-test-relay-token", "value").unwrap();
    assert!(is_secret_name("secrets-test-relay-token") && is_secret_name("Secrets-Test-Relay-Token"));
    assert!(is_secret_name("tls-key/example.com") && is_secret_name(EDGE_MEMBER_KEY));
    assert!(!is_secret_name("secrets-test-plain-setting"));
}

/// The rows are due: [`REFRESH`] is over.
fn due(keeper: &Keeper) {
    let mut cache = lock(&keeper.secret_values);
    cache.loaded_at = Instant::now().checked_sub(LATE);
    cache.retry_at = None;
}

fn value(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Option<String> {
    let value = read_from(keeper, facade, name).unwrap();
    value.map(|value| value.to_string())
}

/// `body` in a transaction whose connection is the last one of the pool of `connections` ordinary ones.
fn with_every_connection_held(facade: &EntityFacade, connections: u32, body: &dyn Fn()) {
    let tx = facade.transactions_for(ENTITY).unwrap();
    tx.run(TransactionAttribute::ForceNew, None, || {
        assert!(row(facade, "ops-token").is_some(), "a connection is taken");
        match connections {
            1 => body(),
            more => with_every_connection_held(facade, more - 1, body),
        }
        Ok(())
    })
    .unwrap();
}

/// What a transaction sees and nobody else does is not kept for the other threads, nor recorded: the row it found
/// before another one was put, in a transaction cache and in a snapshot, and one that it wrote and rolls back.
#[test]
fn the_secrets_kept_for_the_process_are_read_apart_from_the_callers_transaction() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    for (facade, attribute) in [
        (crate::testing::open(), TransactionAttribute::ForceCache),
        (crate::testing::open_snapshot_reads(), TransactionAttribute::ForceNew),
    ] {
        write_to(&keeper, Some(&facade), "ops-token", "the first").unwrap();
        let tx = facade.transactions_for(ENTITY).unwrap();
        tx.run(attribute, None, || {
            let rows = facade.find(ENTITY)?.list()?;
            assert_eq!(rows.len(), 1);
            assert!(row(&facade, "ops-token").is_some());
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    write_to(&keeper, Some(&facade), "ops-token", "the second").unwrap();
                    write_to(&keeper, Some(&facade), "new-token", "a new one").unwrap();
                });
            });
            for (name, now) in [("ops-token", "the second"), ("new-token", "a new one")] {
                assert_eq!(read_again(&keeper, &facade, name).unwrap().as_deref(), Some(now));
                assert_eq!(row_value(&keeper, &facade, name).unwrap().unwrap().as_str(), now);
            }
            Ok(())
        })
        .unwrap();
        assert!(remove_from(&keeper, Some(&facade), "new-token").unwrap());
    }

    let facade = crate::testing::open();
    write_to(&keeper, Some(&facade), "ops-token", "the third").unwrap();
    let named = recorded(&keeper, "ops-token").unwrap();
    let tx = facade.transactions_for(ENTITY).unwrap();
    let ended = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut loaded = row(&facade, "ops-token").unwrap();
        let sealed = seal_value(
            &keeper.secret_value_key().unwrap().write,
            "ops-token",
            named + 5,
            Some("loaded"),
        );
        loaded.set("generation", Value::I64(i64::try_from(named).unwrap() + 5));
        loaded.set("sealedValue", Value::string(sealed));
        loaded.update(&facade)?;
        assert_eq!(
            read_again(&keeper, &facade, "ops-token").unwrap().as_deref(),
            Some("the third")
        );
        assert_eq!(
            row_value(&keeper, &facade, "ops-token").unwrap().unwrap().as_str(),
            "the third"
        );
        tx.set_rollback_only("the load is given up")
    });
    assert!(ended.is_err(), "rolled back");
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the third"));
    assert_eq!(recorded(&keeper, "ops-token"), Some(named));
}

/// With every connection of the pool held, and while another thread reads the rows, the values in memory are answered
/// at once, and read again soon after; the first read of a process is on the caller's connection, for that call alone.
#[test]
fn the_secrets_in_memory_are_used_while_the_rows_cannot_be_read() {
    let scratch = Scratch::new();
    let keeper = opened(&scratch, "dev");
    let facade = crate::testing::open_with_row_locks(&[], 4);
    let member_dir = Scratch::new();
    write_to(&keeper, Some(&facade), "ops-token", "the first").unwrap();
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the first"));
    let member = member_of(&scratch, &member_dir);
    write_to(&member, Some(&facade), "ops-token", "the second").unwrap();

    due(&keeper);
    lock(&keeper.secret_values).reading = true;
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the first"));
    lock(&keeper.secret_values).reading = false;

    let other = opened(&scratch, "dev");
    with_every_connection_held(&facade, 2, &|| {
        let began = Instant::now();
        assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the first"));
        assert!(!lock(&keeper.secret_values).due(), "not tried again at once");
        assert!(lock(&keeper.secret_values).late, "logged");
        // the first read of this one
        assert_eq!(value(&other, &facade, "ops-token").as_deref(), Some("the second"));
        assert_eq!(
            row_value(&other, &facade, "ops-token").unwrap().unwrap().as_str(),
            "the second"
        );
        assert!(lock(&other.secret_values).loaded_at.is_none(), "not kept");
        assert_eq!(recorded(&other, "ops-token"), Some(1), "nor recorded");
        assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    });
    lock(&keeper.secret_values).retry_at = None;
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the second"));
    // of two puts at once the later generation stays, whichever thread is here last
    let earlier = Zeroizing::new("the first".to_string());
    keep(&keeper, &facade, "ops-token", 1, Some(earlier));
    assert_eq!(value(&keeper, &facade, "ops-token").as_deref(), Some("the second"));
    assert_eq!(recorded(&keeper, "ops-token"), Some(2));
    assert!(!lock(&keeper.secret_values).late);
}
