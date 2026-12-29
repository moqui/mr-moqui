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

//! The keys the database's rows are kept under, after a new root key (`rotate-root`, a rekey off the `dev` seal):
//! whoever held the old root key could open the keyring key and the `SecretValue` data key it wrapped, so the new seal
//! has new ones ([`super::bootstrap::rewrap`]), with the ones before it beside them ([`PreviousKeys`]) while rows are
//! still under those.
//!
//! The seal changes in one rename and no row with it, so a server that stops at any point opens both. Then, in steps
//! that each may be done again ([`settle`]):
//!
//! 1. every live member of the cluster holds the new keys (its heartbeat says so, [`acknowledge`]): until then the rows
//!    are written under the ones before, which every member opens; a lone server goes on at once;
//! 2. the database is marked as this root key's ([`keyring::mark_rows`]), so a server with an earlier seal makes no keys
//!    in it, the rows are written under the new keys, and each one there is moved to them in a transaction of its own;
//! 3. with no row left, every live member writing under the new ones and [`KEPT`] gone by, the ones before are dropped
//!    from `seal.json`, so a row put into the database under them opens nowhere.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use moqui_vault::keys::Key32;
use zeroize::Zeroizing;

use super::file::{self, PreviousKeys};
use super::{keyring, origin, secrets, Keeper};
use crate::context::{Error, ExecutionContextFactory};
use crate::entity::EntityFacade;

/// How long the keys before are kept once the rows are written under the new ones: a write that took its key just before
/// is moved by a later pass.
const KEPT: Duration = Duration::from_secs(10 * 60);

/// The time between two passes of [`start`].
const PASS: Duration = Duration::from_secs(60);

/// How often [`start`] names the members the new keys wait for.
const WARN_PASSES: u32 = 10;

/// The keys of a store's rows: the one they are written under, and the others a row may still be under.
pub struct RowKeys {
    pub write: Key32,
    also: Vec<Key32>,
}

impl RowKeys {
    /// `current`, with the keys `before` it, newest first, each with whether rows are written under the one after it.
    pub(super) fn new(current: Key32, before: Vec<(Key32, bool)>) -> Self {
        let waiting = before.iter().take_while(|(_, switched)| !switched).count();
        let mut keys: Vec<Key32> = std::iter::once(current)
            .chain(before.into_iter().map(|(key, _)| key))
            .collect();
        let write = keys.remove(waiting);
        RowKeys { write, also: keys }
    }

    /// The key of the rows written now, alone.
    pub(super) fn written(&self) -> Self {
        RowKeys {
            write: self.write.clone(),
            also: Vec::new(),
        }
    }

    /// Open what one of the keys sealed.
    pub(super) fn open(&self, parts: &[&[u8]], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        std::iter::once(&self.write)
            .chain(&self.also)
            .find_map(|key| moqui_vault::aead::open(key, parts, sealed).ok())
    }
}

/// How far the new keys are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// No key from before a new root key is left.
    Done,
    /// These live members do not hold the new keys: the rows are written under the ones before.
    Waiting(Vec<String>),
    /// The rows are written under the new keys; the ones before are still held for reading.
    Moving,
}

/// The start of a member's mark that it holds a root key's keys, and of its mark that it writes the rows under them:
/// rows of `keyring::ACK_ENTITY`, each with the root key's id after it.
const HELD: &str = "root.";
const MOVED: &str = "moved.";

fn held_mark(root_id: &str) -> String {
    format!("{HELD}{root_id}")
}

fn moved_mark(root_id: &str) -> String {
    format!("{MOVED}{root_id}")
}

impl Keeper {
    /// The root key's id, and while keys from before it are held, since when the rows are written under the new ones
    /// (none: not yet).
    fn settling(&self) -> Option<(String, Option<Option<i64>>)> {
        let inner = self.inner();
        let seal = inner
            .file
            .as_ref()
            .filter(|_| !inner.ephemeral && inner.root.is_some())?;
        let since = (!seal.previous.is_empty()).then(|| {
            seal.previous
                .iter()
                .map(|before| before.switched)
                .try_fold(i64::MIN, |latest, at| at.map(|at| latest.max(at)))
        });
        Some((seal.root_id.clone(), since))
    }

    /// Whether keys from before a new root key are held still.
    #[must_use]
    pub fn is_settling(&self) -> bool {
        matches!(self.settling(), Some((_, Some(_))))
    }

    /// Take the one place of [`start`]'s work for this seal: false when it runs already.
    fn begin_settling(&self) -> bool {
        !self.settling.swap(true, Ordering::SeqCst)
    }

    fn end_settling(&self) {
        self.settling.store(false, Ordering::SeqCst);
    }

    /// Have the rows written under the new keys from `now`: false, and nothing changed, when `root_id`, which the
    /// members answered for, is no longer the root key's.
    fn switch_rows(&self, root_id: &str, now: i64) -> Result<bool, Error> {
        self.edit_previous(root_id, |previous| {
            for before in previous.iter_mut() {
                before.switched.get_or_insert(now);
            }
        })
    }

    /// Drop the keys from before that no row is under: false, and none dropped, when `root_id`, whose keys the rows were
    /// found under, is no longer the root key's, as those are then among the ones from before.
    fn drop_previous(&self, root_id: &str) -> Result<bool, Error> {
        self.edit_previous(root_id, |previous| previous.retain(|before| before.switched.is_none()))
    }

    /// Change the keys from before in `seal.json`, as every write of it, while its root key is `root_id`; whether it was.
    fn edit_previous(&self, root_id: &str, edit: impl FnOnce(&mut Vec<PreviousKeys>)) -> Result<bool, Error> {
        let mut inner = self.inner();
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let mut seal = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if seal.root_id != root_id {
            return Ok(false);
        }
        edit(&mut seal.previous);
        self.write(&inner, &mut seal)?;
        inner.file = Some(seal);
        Ok(true)
    }
}

/// One pass toward the new keys (the module's steps). Nothing where none from before is held, sealed, or in a
/// simulation.
///
/// # Errors
///
/// The cluster's members or the rows cannot be read, or `seal.json` cannot be written; the next pass goes on.
pub fn settle(keeper: &Keeper, facade: &EntityFacade) -> Result<Settled, Error> {
    if !keeper.is_settling() {
        return Ok(Settled::Done);
    }
    let peers = crate::cluster::live_peers(facade)?;
    settle_among(keeper, facade, &peers, false, crate::user::now_millis())
}

/// [`settle`] among `peers`, the other live members, at `now`; with `force` the new keys do not wait for them.
pub(super) fn settle_among(
    keeper: &Keeper,
    facade: &EntityFacade,
    peers: &[String],
    force: bool,
    now: i64,
) -> Result<Settled, Error> {
    let Some((root_id, Some(since))) = keeper.settling() else {
        return Ok(Settled::Done);
    };
    let waiting = |mark: &str| keyring::waiting_members(facade, mark, peers);
    if facade.sim_active() {
        return Ok(match since {
            Some(_) => Settled::Moving,
            None => Settled::Waiting(waiting(&held_mark(&root_id))),
        });
    }
    // rows under a newer root key's keys are not this seal's to move or to mark
    origin::check(keeper, facade)?;
    let since = match since {
        Some(since) => {
            // a database put back from before the new root key names the one before it again
            keyring::mark_rows(facade, &root_id)?;
            since
        }
        None => {
            let without = waiting(&held_mark(&root_id));
            if !without.is_empty() {
                if !force {
                    return Ok(Settled::Waiting(without));
                }
                tracing::warn!(
                    "Alert: the rows are written under the new root key's keys by force: {} read and make no key and \
                     no stored secret until restored from this server's recovery bundle",
                    without.join(", ")
                );
            }
            keyring::mark_rows(facade, &root_id)?;
            if !keeper.switch_rows(&root_id, now)? {
                return Err(replaced_meanwhile());
            }
            tracing::warn!("The keyring's keys and the stored secrets are written under the new root key's keys now");
            now
        }
    };
    let keyring = keeper.keyring()?;
    let moved = keyring::move_rows(&keyring.key, facade)?;
    let values = secrets::move_rows(&keeper.secret_value_key()?, facade)?;
    let (done, left) = (moved.0 + values.0, moved.1 + values.1);
    if done > 0 {
        tracing::info!("{done} rows of the keyring and of the stored secrets were moved to the new root key's keys");
    }
    let kept = i64::try_from(KEPT.as_millis()).unwrap_or(i64::MAX);
    if done == 0 && left == 0 && now.saturating_sub(since) >= kept && waiting(&moved_mark(&root_id)).is_empty() {
        if !keeper.drop_previous(&root_id)? {
            // the next pass looks at the rows again, for the root key there is now
            return Ok(Settled::Moving);
        }
        keyring::drop_marks(facade, |mark| {
            [HELD, MOVED]
                .iter()
                .any(|start| mark.strip_prefix(start).is_some_and(|id| id != root_id))
        });
        tracing::info!("The keys from before the new root key are dropped: export the recovery bundle again");
        return Ok(Settled::Done);
    }
    Ok(Settled::Moving)
}

/// Settle before a rotation, so the key it makes is wrapped under the new root key's keys. An emergency one is refused
/// while a live member does not hold them, unless `force`d: whoever held the old root key would open the key it made.
/// With the members not read the rows stay under the keys they are under, forced or not, as one may not hold the new.
///
/// # Errors
///
/// An emergency rotation that would wrap its key under the keys from before.
pub(super) fn before_rotation(
    keeper: &Keeper,
    facade: &EntityFacade,
    peers: &Result<Vec<String>, Error>,
    name: &str,
    emergency: bool,
    force: bool,
) -> Result<(), Error> {
    if !keeper.is_settling() {
        return Ok(());
    }
    let settled = match peers {
        Ok(peers) => settle_among(keeper, facade, peers, emergency && force, crate::user::now_millis()),
        Err(err) => Err(Error::new(format!(
            "the cluster's live members could not be read, so the new root key's keys are not put to use. Repair \
             the member table (ClusterMember), without which no server starts either, and run this again: {}",
            err.message()
        ))),
    };
    match settled {
        Ok(Settled::Waiting(without)) if emergency => Err(Error::new(format!(
            "{} not hold the new root key, so a {name} key made now would still open with what the old one opened: \
             restore each from this server's recovery bundle first, or rotate --emergency --force, after which they \
             read no key until restored",
            named(&without)
        ))),
        Ok(Settled::Waiting(without)) => {
            tracing::warn!(
                "{} not hold the new root key: the {name} key made now is still wrapped under the keys from before it, \
                 until they do",
                named(&without)
            );
            Ok(())
        }
        Ok(_) => Ok(()),
        // the rows are written under the new keys already, and the next pass moves the rest
        Err(err) if matches!(keeper.settling(), Some((_, Some(Some(_))))) => {
            tracing::error!(error = %err, "not every row was moved to the new root key's keys");
            Ok(())
        }
        Err(err) if emergency => Err(err),
        Err(err) => {
            tracing::error!(error = %err, "the new root key's keys are not in use yet");
            Ok(())
        }
    }
}

fn replaced_meanwhile() -> Error {
    Error::new("the root key was replaced again while its keys were put to use: try again")
}

fn named(members: &[String]) -> String {
    let verb = if members.len() == 1 { "does" } else { "do" };
    format!("{} {verb}", members.join(", "))
}

/// Say in the database that `instance_id` holds the keys of this root key, and that it writes the rows under them, for
/// the members that wait for it: at a member's heartbeat.
pub(super) fn acknowledge(keeper: &Keeper, facade: &EntityFacade, instance_id: &str) {
    let Some((root_id, since)) = keeper.settling() else {
        return;
    };
    let moved = !matches!(since, Some(None));
    for (mark, holds) in [(held_mark(&root_id), true), (moved_mark(&root_id), moved)] {
        if holds
            && !keyring::acknowledged(facade, &mark)
                .iter()
                .any(|member| member == instance_id)
        {
            keyring::acknowledge_version(facade, &mark, instance_id);
        }
    }
}

/// Settle `factory`'s seal in the background until it is done: at a server's start, and after a new root key. Nothing
/// where no key from before is held. The members waited for are named in the log every ten minutes.
pub fn start(factory: &Arc<ExecutionContextFactory>) {
    let Some(keeper) = factory.seal_keeper().filter(|keeper| keeper.is_settling()) else {
        return;
    };
    if !keeper.begin_settling() {
        return;
    }
    let weak: Weak<ExecutionContextFactory> = Arc::downgrade(factory);
    let settling = Arc::clone(&keeper);
    let started = std::thread::Builder::new()
        .name("moqui-seal-settle".to_string())
        .spawn(move || {
            let mut passes: u32 = 0;
            while let Some(facade) = weak.upgrade().and_then(|factory| factory.entity()) {
                match settle(&settling, &facade) {
                    Ok(Settled::Done) => break,
                    Ok(Settled::Waiting(without)) if passes.is_multiple_of(WARN_PASSES) => tracing::warn!(
                        "Alert: {} not hold the new root key: the keyring's keys and the stored secrets stay under the \
                         keys from before it until each is restored from this server's recovery bundle",
                        named(&without)
                    ),
                    Ok(_) => {}
                    Err(err) => tracing::error!(error = %err, "the new root key's keys: the next pass goes on"),
                }
                drop(facade);
                passes = passes.wrapping_add(1);
                std::thread::sleep(PASS);
            }
            settling.end_settling();
        });
    if let Err(err) = started {
        keeper.end_settling();
        tracing::error!(error = %err, "the rows are not moved to the new root key's keys until the next start");
    }
}

#[cfg(test)]
#[path = "settle_tests.rs"]
mod tests;
