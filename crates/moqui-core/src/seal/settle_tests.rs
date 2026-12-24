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

//! After a new root key the rows of the keyring and of the stored secrets move to its keys, and everything stays
//! readable at each step.

use super::*;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;

use moqui_lib::object::{to_plain_string, Value};

use crate::seal::keyring::{ACK_ENTITY, ENTITY, FIELD, SESSION};
use crate::seal::rotate::RotateRoot;
use crate::seal::{Init, MethodKind, SealConf, UnsealInput};

const PEER: &str = "m2";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-settle-{}-{}",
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

/// A server with a value of an encrypted field, a session key and a stored secret, and its recovery shares.
struct Server {
    scratch: Scratch,
    keeper: Arc<Keeper>,
    facade: EntityFacade,
    shares: Vec<Zeroizing<String>>,
}

impl Server {
    fn new() -> Self {
        let scratch = Scratch::new();
        let keeper = scratch.keeper();
        let issued = keeper
            .init(Init {
                method: MethodKind::Shamir,
                passphrase: None,
            })
            .unwrap();
        let facade = crate::testing::open();
        keyring::install(&facade, Arc::clone(&keeper));
        let server = Self {
            scratch,
            keeper,
            facade,
            shares: issued.recovery_shares,
        };
        server.put("before");
        session_key(&server.keeper, &server.facade);
        secrets::write_to(&server.keeper, Some(&server.facade), "spec-token", "kept").unwrap();
        server
    }

    fn shares(&self) -> Vec<Zeroizing<String>> {
        self.shares[..3].to_vec()
    }

    fn new_root(&self) {
        self.keeper
            .rotate_root(RotateRoot {
                shares: self.shares(),
                passphrase: None,
            })
            .unwrap();
    }

    fn put(&self, id: &str) {
        let mut row = self.facade.make_value("moqui.test.TestSecret").unwrap();
        row.set("fooId", Value::string(id));
        row.set("secretText", Value::string(id));
        row.create_or_update(&self.facade).unwrap();
    }

    /// A keeper of the same seal opened anew, as after a restart.
    fn restarted(&self) -> Arc<Keeper> {
        let keeper = self.scratch.keeper();
        unseal(&keeper, &self.shares);
        keeper
    }

    /// Everything written reads back, by `keeper`.
    fn reads_all(&self, keeper: &Arc<Keeper>, ids: &[&str]) {
        keyring::install(&self.facade, Arc::clone(keeper));
        self.facade.clear_field_keys();
        for id in ids {
            let row = self
                .facade
                .find("moqui.test.TestSecret")
                .unwrap()
                .eq("fooId", Value::string(*id))
                .use_cache(false)
                .one()
                .unwrap()
                .unwrap();
            assert_eq!(row.get("secretText").map(to_plain_string).as_deref(), Some(*id));
        }
        assert_eq!(
            secrets::row_value(keeper, &self.facade, "spec-token")
                .unwrap()
                .unwrap()
                .as_str(),
            "kept"
        );
        session_key(keeper, &self.facade);
        keyring::install(&self.facade, Arc::clone(&self.keeper));
        self.facade.clear_field_keys();
    }

    /// Whether each row of the keyring opens with the key rows are written under now alone.
    fn all_moved(&self) -> bool {
        let written = RowKeys {
            write: self.keeper.keyring().unwrap().key.write,
            also: Vec::new(),
        };
        [FIELD, SESSION].iter().all(|purpose| {
            let rows = self
                .facade
                .find(ENTITY)
                .unwrap()
                .eq("purpose", Value::string(*purpose))
                .use_cache(false)
                .list()
                .unwrap();
            keyring::opened_with(&written, &self.facade, purpose) == rows.iter().count()
        })
    }

    fn settle(&self, peers: &[String], now: i64) -> Settled {
        settle_among(&self.keeper, &self.facade, peers, false, now).unwrap()
    }
}

fn session_key(keeper: &Arc<Keeper>, facade: &EntityFacade) {
    let none = || Err(Error::new("no conf key"));
    keyring::signing_keys_of(keeper, facade, SESSION, "label", none).unwrap();
}

fn unseal(keeper: &Keeper, shares: &[Zeroizing<String>]) {
    for share in &shares[..3] {
        keeper
            .unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert!(keeper.is_unsealed());
}

fn kept() -> i64 {
    i64::try_from(KEPT.as_millis()).unwrap()
}

/// A lone server writes its rows under the new keys at once and moves the ones it has; after a time the keys before are
/// dropped. Everything reads back at each step, by this server and by one started anew.
#[test]
fn after_a_new_root_key_the_rows_move_to_its_keys_and_stay_readable() {
    let server = Server::new();
    let before = server.keeper.keyring().unwrap().key.write;
    let id = server.keeper.keyring().unwrap().id;
    server.new_root();
    assert!(server.keeper.is_settling());
    // stopped before the first step: the next start opens them, and writes on
    server.reads_all(&server.restarted(), &["before"]);
    server.put("between");

    assert_eq!(server.settle(&[], 1_000), Settled::Moving);
    let after = server.keeper.keyring().unwrap();
    assert_ne!(after.key.write.as_bytes(), before.as_bytes());
    assert_eq!(after.id, id);
    assert!(server.all_moved());
    server.put("after");
    server.reads_all(&server.restarted(), &["before", "between", "after"]);

    assert_eq!(server.settle(&[], 1_000 + kept() - 1), Settled::Moving);
    assert_eq!(server.settle(&[], 1_000 + kept()), Settled::Done);
    assert!(!server.keeper.is_settling());
    assert_eq!(settle(&server.keeper, &server.facade).unwrap(), Settled::Done);
    server.reads_all(&server.restarted(), &["before", "between", "after"]);
}

/// A root key replaced again before any row was moved keeps every key a row may be under.
#[test]
fn a_root_key_replaced_twice_before_the_rows_moved_still_opens_them() {
    let server = Server::new();
    server.new_root();
    server.new_root();
    assert_eq!(server.keeper.seal_file().unwrap().previous.len(), 2);
    server.reads_all(&server.restarted(), &["before"]);
    assert_eq!(server.settle(&[], 1_000), Settled::Moving);
    // and once more with the rows moved, but the keys before still held
    server.new_root();
    server.put("again");
    assert_eq!(server.settle(&[], 2_000), Settled::Moving);
    assert!(server.all_moved());
    assert_eq!(server.settle(&[], 2_000 + kept()), Settled::Done);
    server.reads_all(&server.restarted(), &["before", "again"]);
}

/// What was found for one root key says nothing for the next: when the root key was replaced since, the rows are not
/// switched and no key is dropped, and a later pass finishes for the root key there is.
#[test]
fn a_root_key_replaced_during_a_pass_keeps_every_key_a_row_is_under() {
    let server = Server::new();
    server.new_root();
    let first = server.keeper.status().root_id;
    server.new_root();
    assert!(!server.keeper.switch_rows(&first, 1_000).unwrap());
    let previous = server.keeper.seal_file().unwrap().previous;
    assert!(previous.len() == 2 && previous.iter().all(|before| before.switched.is_none()));

    assert_eq!(server.settle(&[], 1_000), Settled::Moving);
    let second = server.keeper.status().root_id;
    server.put("moved");
    server.new_root();
    assert!(!server.keeper.drop_previous(&second).unwrap());
    // for the root key there is now, the keys the rows are under stay too: its own are not in use yet
    assert!(server.keeper.drop_previous(&server.keeper.status().root_id).unwrap());
    assert_eq!(server.keeper.seal_file().unwrap().previous.len(), 1);
    server.reads_all(&server.restarted(), &["before", "moved"]);

    assert_eq!(server.settle(&[], 2_000), Settled::Moving);
    assert_eq!(server.settle(&[], 2_000 + kept()), Settled::Done);
    server.reads_all(&server.restarted(), &["before", "moved"]);
}

/// On a cluster the rows stay under the keys every live member opens until each has the new ones: a member restored from
/// the new recovery bundle says so at its heartbeat, reads and writes on, and both drop the keys before.
#[test]
fn the_new_keys_wait_for_every_live_member() {
    let server = Server::new();
    let before = server.keeper.keyring().unwrap().key.write;
    let peers = [PEER.to_string()];
    let live = ["m1".to_string(), PEER.to_string()];
    server.new_root();
    keyring::cluster_beat(&server.keeper, &server.facade, "m1", &live);
    assert_eq!(server.settle(&peers, 1_000), Settled::Waiting(peers.to_vec()));
    assert_eq!(server.keeper.keyring().unwrap().key.write.as_bytes(), before.as_bytes());

    let other = Scratch::new();
    let member = other.keeper();
    member.restore(&server.keeper.export_bundle().unwrap()).unwrap();
    unseal(&member, &server.shares);
    keyring::cluster_beat(&member, &server.facade, PEER, &live);
    assert_eq!(server.settle(&peers, 1_000), Settled::Moving);
    server.reads_all(&member, &["before"]);
    assert!(server.all_moved());

    // the other member still writes under the keys before: they are held until it says it does not
    assert_eq!(server.settle(&peers, 1_000 + kept()), Settled::Moving);
    keyring::cluster_beat(&server.keeper, &server.facade, "m1", &live);
    let own = ["m1".to_string()];
    assert_eq!(
        settle_among(&member, &server.facade, &own, false, 1_000).unwrap(),
        Settled::Moving
    );
    keyring::cluster_beat(&member, &server.facade, PEER, &live);
    assert_eq!(server.settle(&peers, 1_000 + kept()), Settled::Done);
    assert_eq!(
        settle_among(&member, &server.facade, &own, false, 1_000 + kept()).unwrap(),
        Settled::Done
    );
    server.reads_all(&member, &["before"]);
}

/// A key rotated right after a new root key is wrapped under its keys. On a cluster an emergency rotation names the
/// members that do not have them yet, and is made with `--force`.
#[test]
fn a_rotation_after_a_new_root_key_is_made_under_its_keys() {
    let server = Server::new();
    server.new_root();
    let rotated = keyring::rotate_among(&server.keeper, &server.facade, FIELD, true, false, &[]).unwrap();
    assert_eq!(rotated.key_id, "field.2");
    assert!(server.all_moved());
    server.put("rotated");
    server.reads_all(&server.restarted(), &["before", "rotated"]);

    server.new_root();
    let peers = [PEER.to_string()];
    let refused = keyring::rotate_among(&server.keeper, &server.facade, FIELD, true, false, &peers).unwrap_err();
    assert!(
        refused.message().contains(PEER) && refused.message().contains("recovery bundle"),
        "{refused}"
    );
    keyring::rotate_among(&server.keeper, &server.facade, FIELD, true, true, &peers).unwrap();
    assert!(server.all_moved());
    server.reads_all(&server.restarted(), &["before", "rotated"]);
}

/// The marks of a root key replaced since are gone once the rows are settled.
#[test]
fn a_settled_seal_leaves_only_its_own_root_keys_marks() {
    let server = Server::new();
    let live = ["m1".to_string()];
    keyring::cluster_beat(&server.keeper, &server.facade, "m1", &live);
    server.new_root();
    keyring::cluster_beat(&server.keeper, &server.facade, "m1", &live);
    server.settle(&[], 1_000);
    assert_eq!(server.settle(&[], 1_000 + kept()), Settled::Done);
    let root_id = server.keeper.status().root_id;
    let marks: Vec<String> = server
        .facade
        .find(ACK_ENTITY)
        .unwrap()
        .use_cache(false)
        .list()
        .unwrap()
        .iter()
        .filter_map(|row| row.get("secretKeyringId").map(to_plain_string))
        .filter(|id| id.starts_with(HELD) || id.starts_with(MOVED))
        .collect();
    assert!(
        !marks.is_empty() && marks.iter().all(|mark| mark.contains(&root_id)),
        "{marks:?}"
    );
}
