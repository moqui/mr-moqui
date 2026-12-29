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

//! A `seal.json` of another root key, and an earlier one of the same root key put back, are told from the one the
//! database goes with, and neither shuts out whoever may open it.

use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::seal::keyring::{ACK_ENTITY, ENTITY, FIELD, SESSION};
use crate::seal::rotate::{Rekey, RekeyAuth, RotateRoot};
use crate::seal::{file, Init, MethodKind, SealConf, UnsealInput};

const PASSPHRASE: &str = "correct horse battery";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-origin-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn keeper(&self) -> Arc<Keeper> {
        Arc::new(Keeper::open(&file::path_in(&self.0), SealConf::with_purpose("test")).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A server's seal, opened by a passphrase, with its recovery shares.
struct Server {
    scratch: Scratch,
    keeper: Arc<Keeper>,
    shares: Vec<Zeroizing<String>>,
}

impl Server {
    fn new() -> Self {
        let scratch = Scratch::new();
        let keeper = scratch.keeper();
        let issued = keeper
            .init(Init {
                method: MethodKind::Passphrase,
                passphrase: Some(PASSPHRASE.to_string().into()),
            })
            .unwrap();
        Self {
            scratch,
            keeper,
            shares: issued.recovery_shares,
        }
    }

    fn rekey(&mut self, passphrase: &str) {
        self.keeper
            .rekey(Rekey {
                auth: RekeyAuth::RecoveryShares(self.shares[..3].to_vec()),
                method: MethodKind::Passphrase,
                passphrase: Some(passphrase.to_string().into()),
            })
            .unwrap();
    }

    /// The server started again with `text` for its seal.json, opened by `passphrase`.
    fn restarted_with(&mut self, text: &str, passphrase: &str) {
        std::fs::write(file::path_in(&self.scratch.0), text).unwrap();
        self.keeper = self.scratch.keeper();
        self.keeper
            .unseal(UnsealInput::Passphrase(passphrase.to_string().into()))
            .unwrap();
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.keeper.path()).unwrap()
    }

    fn sign(&self, facade: &EntityFacade) -> Result<(), Error> {
        let none = || Err(Error::new("no conf key"));
        // read for this database, not the one asked before
        keyring::forget_cached(&self.keeper);
        keyring::signing_keys_of(&self.keeper, facade, SESSION, "label", none).map(|_| ())
    }

    fn write(&self, facade: &EntityFacade, name: &str) -> Result<(), Error> {
        secrets::write_to(&self.keeper, Some(facade), name, "kept")
    }

    fn note(&self, facade: &EntityFacade, member: &str) -> Wrap {
        note_wrap(&self.keeper, facade, member).unwrap()
    }
}

/// How many rows each of the keyring and the stored secrets has, and the database's own marks.
fn state(facade: &EntityFacade) -> (i64, i64, Vec<String>) {
    let count = |entity: &str| facade.find(entity).unwrap().use_cache(false).count().unwrap();
    let marks = keyring::database_marks(facade).unwrap();
    (count(ENTITY), count("moqui.security.SecretValue"), marks)
}

fn mark_of(server: &Server) -> Vec<String> {
    vec![format!("{FIRST_MARK}{}", server.keeper.status().root_id)]
}

/// The first key or secret names the database's root key. A whole seal.json of another root key, though it opens by itself
/// and has recorded keys of its own elsewhere, then makes no key and writes no secret there, whether the
/// database names its root key or its rows say so.
#[test]
fn a_seal_of_another_root_key_writes_nothing_in_the_database() {
    let (own, other) = (Server::new(), Server::new());
    let (facade, elsewhere) = (crate::testing::open(), crate::testing::open());
    assert!(state(&facade).2.is_empty(), "a new database is no one's");
    own.write(&facade, "first").unwrap();
    own.sign(&facade).unwrap();
    other.sign(&elsewhere).unwrap();
    let before = state(&facade);
    assert_eq!(before.2, mark_of(&own));

    for marked in [true, false] {
        if !marked {
            facade.find(ACK_ENTITY).unwrap().delete_all().unwrap();
        }
        let written = other.write(&facade, "second").expect_err("a new secret");
        let signed = other.sign(&facade).expect_err("a signing key");
        let cause = keyring::earlier_seal(&other.keeper, &facade).expect("a cause");
        for refused in [&written, &signed, &cause] {
            assert!(crate::seal::is_refusal(refused), "{refused}");
            assert!(refused.message().contains("recovery bundle"), "{refused}");
            assert!(refused.message().contains("keyring-reset"), "{refused}");
        }
        assert_eq!((state(&facade).0, state(&facade).1), (before.0, before.1), "{marked}");
        // the database's own seal goes on, and names it again
        own.sign(&facade).unwrap();
        own.write(&facade, "first").unwrap();
        assert!(keyring::earlier_seal(&own.keeper, &facade).is_none());
        assert_eq!(state(&facade), before);
    }
}

/// The way on where the database's own seal is lost, or the database is a copy: an operator gives up what is under its
/// keys, and the database is this seal's.
#[test]
fn an_operator_gives_the_database_to_this_seal() {
    let (own, other) = (Server::new(), Server::new());
    let facade = crate::testing::open();
    own.sign(&facade).unwrap();
    assert!(other.write(&facade, "second").is_err());
    keyring::accept_reset(&other.keeper, &facade, SESSION).unwrap();
    assert_eq!(state(&facade).2, mark_of(&other));
    other.sign(&facade).unwrap();
    other.write(&facade, "second").unwrap();
    keyring::accept_reset(&other.keeper, &facade, FIELD).unwrap();
}

/// The same for every purpose at once, which is what a server that does not start needs: also where only a stored secret is
/// there, whose name is given. After a new root key it is refused, and nothing is changed.
#[test]
fn an_operator_gives_the_whole_database_to_this_seal() {
    let (own, other) = (Server::new(), Server::new());
    let facade = crate::testing::open();
    own.write(&facade, "first").unwrap();
    let (made, unopened) = keyring::accept_reset_all(&other.keeper, &facade).unwrap();
    assert_eq!((made.len(), unopened), (0, vec!["first".to_string()]));
    other.write(&facade, "second").unwrap();

    let facade = crate::testing::open();
    own.sign(&facade).unwrap();
    let (made, unopened) = keyring::accept_reset_all(&other.keeper, &facade).unwrap();
    assert_eq!((made.len(), unopened.len()), (1, 0));
    assert_eq!(state(&facade).2, mark_of(&other));
    other.sign(&facade).unwrap();
    // nothing of its own is given up
    assert!(keyring::accept_reset_all(&other.keeper, &facade).unwrap().0.is_empty());

    let facade = crate::testing::open();
    own.sign(&facade).unwrap();
    keyring::mark_rows(&facade, &own.keeper.status().root_id).unwrap();
    let before = state(&facade);
    assert!(keyring::accept_reset_all(&other.keeper, &facade).is_err());
    assert_eq!(state(&facade), before);
}

/// A new root key takes the first one's place among the marks, and its own server goes on through it.
#[test]
fn a_new_root_key_replaces_the_first_mark() {
    let own = Server::new();
    let facade = crate::testing::open();
    own.write(&facade, "first").unwrap();
    own.keeper
        .rotate_root(RotateRoot {
            shares: own.shares[..3].to_vec(),
            passphrase: Some(PASSPHRASE.to_string().into()),
        })
        .unwrap();
    // before the rows are written under the new keys, the mark is the root key's they are under
    facade.find(ACK_ENTITY).unwrap().delete_all().unwrap();
    let old = own.keeper.seal_file().unwrap().written_root().to_string();
    assert_ne!(old, own.keeper.status().root_id);
    own.write(&facade, "second").unwrap();
    assert_eq!(state(&facade).2, vec![format!("{FIRST_MARK}{old}")]);
    crate::seal::settle::settle_among(&own.keeper, &facade, &[], false, 1_000).unwrap();
    own.write(&facade, "third").unwrap();
    assert_eq!(state(&facade).2, vec![format!("rows.{}", own.keeper.status().root_id)]);
}

/// A seal.json put back from before a rekey is told at each start, and opens as it did: nobody who could open it is shut
/// out. A rekey from it is a new file, a member of its own or a database from before the rekey knows of none.
#[test]
fn an_earlier_file_put_back_is_told_and_still_opens() {
    let mut own = Server::new();
    let (facade, backup) = (crate::testing::open(), crate::testing::open());
    own.write(&facade, "first").unwrap();
    assert_eq!(own.note(&facade, "m1"), Wrap::New);
    assert_eq!(own.note(&facade, "m1"), Wrap::Known);
    let earlier = own.text();
    own.rekey("another long passphrase");
    assert_eq!(own.note(&facade, "m1"), Wrap::New);
    let newer = own.text();
    // another write of the file is no new wrap
    own.sign(&facade).unwrap();
    assert_ne!(own.text(), newer);
    assert_eq!(own.note(&facade, "m1"), Wrap::Known);

    own.restarted_with(&earlier, PASSPHRASE);
    for _start in 0..2 {
        assert_eq!(own.note(&facade, "m1"), Wrap::Earlier);
    }
    assert!(secrets::row_value(&own.keeper, &facade, "first").unwrap().is_some());
    own.write(&facade, "second").unwrap();
    assert_eq!(own.note(&facade, "m2"), Wrap::New, "each member has its own file");
    assert_eq!(own.note(&backup, "m1"), Wrap::New, "a database of another time");

    // the newer file put back is the member's own again, and so is a rekey from the earlier one
    own.restarted_with(&newer, "another long passphrase");
    assert_eq!(own.note(&facade, "m1"), Wrap::Known);
    own.restarted_with(&earlier, PASSPHRASE);
    own.rekey("a third long passphrase");
    assert_eq!(own.note(&facade, "m1"), Wrap::New);
    assert_eq!(own.note(&facade, "m1"), Wrap::Known);
}

/// The heartbeat looks once at each seal.json, and names a database from before the marks.
#[test]
fn the_heartbeat_names_the_database_and_keeps_the_wrap() {
    let mut own = Server::new();
    let facade = crate::testing::open();
    own.write(&facade, "first").unwrap();
    facade.find(ACK_ENTITY).unwrap().delete_all().unwrap();
    let live = ["m1".to_string()];
    let wraps = |own: &Server| {
        keyring::cluster_beat(&own.keeper, &facade, "m1", &live);
        keyring::member_marks(&facade, "m1", WRAP_MARK).unwrap().len()
    };
    assert_eq!((wraps(&own), wraps(&own)), (1, 1));
    assert_eq!(state(&facade).2, mark_of(&own));
    own.rekey("another long passphrase");
    assert_eq!(wraps(&own), 2);
}

/// `server`'s own file that also names `root` among the root keys before it, with keys of its own there: its MAC is
/// valid, as whoever makes the file holds its root key.
fn naming(server: &mut Server, root: &str, switched: Option<i64>) {
    let mut seal = server.keeper.seal_file().unwrap();
    seal.previous.push(file::PreviousKeys {
        root_id: root.to_string(),
        keyring: seal.keyring.as_ref().map(|keyring| keyring.key.clone()),
        secret_value_key: seal.secret_value_key.clone(),
        switched,
    });
    let mac = seal.mac_for(server.keeper.inner().root.as_ref().unwrap()).unwrap();
    seal.mac = Some(mac);
    server.restarted_with(&seal.to_text().unwrap(), PASSPHRASE);
}

/// A file under another root key that only names the database's among those before its own is no more that database's:
/// it writes and marks nothing there, whichever mark names the root key, and the database's own seal goes on.
#[test]
fn a_file_that_only_names_the_databases_root_key_writes_nothing() {
    for (rotated, switched) in [(false, None), (false, Some(1)), (true, None), (true, Some(1))] {
        let (own, mut other) = (Server::new(), Server::new());
        let facade = crate::testing::open();
        own.write(&facade, "first").unwrap();
        own.sign(&facade).unwrap();
        let root = own.keeper.status().root_id;
        if rotated {
            keyring::mark_rows(&facade, &root).unwrap();
        }
        let before = state(&facade);
        naming(&mut other, &root, switched);

        assert!(other.write(&facade, "second").is_err(), "{rotated} {switched:?}");
        assert!(other.sign(&facade).is_err(), "{rotated} {switched:?}");
        assert!(keyring::accept_reset(&other.keeper, &facade, SESSION).is_err() == rotated);
        if rotated {
            let settled = crate::seal::settle::settle_among(&other.keeper, &facade, &[], false, 1_000);
            assert!(settled.is_err() || switched.is_some(), "{settled:?}");
            assert_eq!(state(&facade), before);
            own.write(&facade, "third").unwrap();
            own.sign(&facade).unwrap();
        }
    }
    // the pass that moves the rows after a new root key marks nothing either
    let (own, mut other) = (Server::new(), Server::new());
    let facade = crate::testing::open();
    own.write(&facade, "first").unwrap();
    naming(&mut other, &own.keeper.status().root_id, None);
    assert!(crate::seal::settle::settle_among(&other.keeper, &facade, &[], false, 1_000).is_err());
    assert_eq!(state(&facade).2, mark_of(&own));
    own.write(&facade, "second").unwrap();
}

/// The file from before a new root key, made to name that one: once the rows are moved to the new keys none opens under
/// what the file has for it, so it does not prove it.
#[test]
fn a_file_from_before_a_new_root_key_does_not_prove_that_one() {
    let mut own = Server::new();
    let facade = crate::testing::open();
    own.write(&facade, "first").unwrap();
    let earlier = own.text();
    own.keeper
        .rotate_root(RotateRoot {
            shares: own.shares[..3].to_vec(),
            passphrase: Some(PASSPHRASE.to_string().into()),
        })
        .unwrap();
    crate::seal::settle::settle_among(&own.keeper, &facade, &[], false, 1_000).unwrap();
    let newer = own.keeper.status().root_id;
    own.write(&facade, "second").unwrap();
    let before = state(&facade);
    own.restarted_with(&earlier, PASSPHRASE);
    assert!(own.write(&facade, "third").is_err());
    naming(&mut own, &newer, Some(1));
    assert!(own.write(&facade, "third").is_err());
    assert_eq!(state(&facade), before);
}

/// A mark that came into a database with no key and no stored secret (loaded from another server's export) says nothing:
/// the first key or secret names this seal's root key in its place.
#[test]
fn a_mark_with_no_key_and_no_secret_is_no_ones() {
    for start in [FIRST_MARK, "rows."] {
        let own = Server::new();
        let facade = crate::testing::open();
        keyring::mark_database(&facade, &format!("{start}another")).unwrap();
        assert!(keyring::earlier_seal(&own.keeper, &facade).is_none(), "{start}");
        own.sign(&facade).unwrap();
        own.write(&facade, "first").unwrap();
        assert_eq!(state(&facade).2, mark_of(&own), "{start}");
    }
}

fn new_root(server: &Server) {
    server
        .keeper
        .rotate_root(RotateRoot {
            shares: server.shares[..3].to_vec(),
            passphrase: Some(PASSPHRASE.to_string().into()),
        })
        .unwrap();
}

/// The database names a new root key before the first row is moved to its keys. Stopped there, and with one more new root
/// key made, the owner's file names it with keys that open no row, beside the one whose keys open them all.
#[test]
fn two_new_root_keys_with_no_row_moved_between_do_not_shut_the_owner_out() {
    for switched in [false, true] {
        let own = Server::new();
        let facade = crate::testing::open();
        own.write(&facade, "first").unwrap();
        own.sign(&facade).unwrap();
        new_root(&own);
        keyring::mark_rows(&facade, &own.keeper.status().root_id).unwrap();
        if switched {
            let mut seal = own.keeper.seal_file().unwrap();
            seal.previous[0].switched = Some(1);
            seal.mac = Some(seal.mac_for(own.keeper.inner().root.as_ref().unwrap()).unwrap());
            std::fs::write(own.keeper.path(), seal.to_text().unwrap()).unwrap();
        }
        new_root(&own);
        own.write(&facade, "second").unwrap();
        crate::seal::settle::settle_among(&own.keeper, &facade, &[], false, 2_000).unwrap();
        assert_eq!(state(&facade).2, vec![format!("rows.{}", own.keeper.status().root_id)]);
        assert!(secrets::row_value(&own.keeper, &facade, "first").unwrap().is_some());
        own.sign(&facade).unwrap();
    }
}

/// The rows of a seal that was given up stay and open under it, and it is not the database's any more for that: it writes
/// nothing over what the new one has, also after that one's own new root key.
#[test]
fn a_seal_that_was_given_up_writes_nothing_though_its_rows_open() {
    let (own, other) = (Server::new(), Server::new());
    let facade = crate::testing::open();
    own.write(&facade, "first").unwrap();
    own.write(&facade, "shared").unwrap();
    own.sign(&facade).unwrap();
    keyring::accept_reset_all(&other.keeper, &facade).unwrap();
    other.write(&facade, "shared").unwrap();
    other.sign(&facade).unwrap();
    for rotated in [false, true] {
        if rotated {
            new_root(&other);
            crate::seal::settle::settle_among(&other.keeper, &facade, &[], false, 1_000).unwrap();
        }
        let before = state(&facade);
        assert!(own.write(&facade, "shared").is_err(), "{rotated}");
        assert!(own.write(&facade, "third").is_err(), "{rotated}");
        assert!(keyring::earlier_seal(&own.keeper, &facade).is_some(), "{rotated}");
        assert_eq!(state(&facade), before);
        assert!(secrets::row_value(&other.keeper, &facade, "shared").unwrap().is_some());
        // what is its own it still reads
        assert!(secrets::row_value(&own.keeper, &facade, "first").unwrap().is_some());
    }
}

/// `keyring-reset` of one purpose where no key and no secret is: a mark of another's rows does not stay beside its key.
#[test]
fn a_reset_in_an_empty_database_replaces_a_foreign_mark() {
    let own = Server::new();
    let facade = crate::testing::open();
    keyring::mark_database(&facade, "rows.another").unwrap();
    keyring::accept_reset(&own.keeper, &facade, SESSION).unwrap();
    assert_eq!(state(&facade).2, mark_of(&own));
    own.write(&facade, "first").unwrap();
}

/// A database put back from before a new root key, while the keys from before are still held: its rows are moved, and it
/// names the new root key again, so the file from before is not taken for its own.
#[test]
fn a_database_from_before_a_new_root_key_names_it_again() {
    let mut own = Server::new();
    let (facade, backup) = (crate::testing::open(), crate::testing::open());
    own.write(&facade, "first").unwrap();
    own.write(&backup, "first").unwrap();
    let earlier = own.text();
    new_root(&own);
    let newer = format!("rows.{}", own.keeper.status().root_id);
    for database in [&facade, &backup] {
        crate::seal::settle::settle_among(&own.keeper, database, &[], false, 1_000).unwrap();
        assert_eq!(state(database).2, vec![newer.clone()]);
        own.write(database, "second").unwrap();
    }
    own.restarted_with(&earlier, PASSPHRASE);
    assert!(own.write(&backup, "third").is_err());
}
