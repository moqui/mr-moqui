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
    (
        count(ENTITY).try_into().unwrap(),
        count("moqui.security.SecretValue").try_into().unwrap(),
        marks,
    )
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
