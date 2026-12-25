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

//! Whether this server's `seal.json` is the one the database goes with, told from marks in the database (rows of
//! [`keyring::ACK_ENTITY`]), as the file cannot tell it of itself: one made under another root key has a valid MAC, and
//! so has one put back from before.
//!
//! - **Another root key.** The database names the root key its rows are under from the first key or stored secret on
//!   ([`FIRST_MARK`]; after a new root key [`keyring::mark_rows`]). A seal without that root key makes no key and
//!   writes no secret there, also where a row still opens with it: the rows of a seal an operator gave up stay. In a
//!   database that names none, one row that opens says it is this seal's. The root keys the file names before its own
//!   count as this seal's only where a row opens under what it holds for one of them, and a mark in a database with no
//!   key and no stored secret says nothing.
//!
//!   What this does not tell: a given-up seal whose file was changed, by whoever holds its root key, to name the
//!   database's root key before its own. Its rows that stayed open, so it passes; only without those rows would it not.
//! - **An earlier file of the same root key.** Each member's wraps of it are kept by a hash ([`WRAP_MARK`]). One that was
//!   replaced and is there again undid a `rekey`: it is told at each start, and not refused, since it opens with nothing
//!   newer than what it holds: an owner who has new recovery shares, or no shares, would be shut out by a refusal,
//!   while whoever opens it holds the root key already (only `rotate-root` ends that).

use sha2::Digest as _;

use super::file::SealFile;
use super::{keyring, secrets, Keeper};
use crate::context::Error;
use crate::entity::EntityFacade;

/// The mark that names the root key of the seal that wrote here first, or that an operator gave the database to
/// ([`take_over`]), while no new root key was made: with [`keyring::ROWS_HOLDER`] for the member.
const FIRST_MARK: &str = "made.";

/// The start of a member's mark of a wrap of the root key it started with, [`wrap_id`] after it.
const WRAP_MARK: &str = "seal.";

/// Whose the database's keys and stored secrets are.
enum Owner {
    /// This seal's.
    Ours,
    /// No one's yet: no key and no stored secret, whatever a mark says (one can come with another server's export).
    Nobody,
    /// Another root key's, by its id where the database names it.
    Another(Option<String>),
}

fn owner(keeper: &Keeper, facade: &EntityFacade) -> Result<Owner, Error> {
    let keyring = keeper.keyring()?;
    let (keys, key_opens) = keyring::opens_any(&keyring.key, facade)?;
    let (values, value_opens) = secrets::opens_any(&keeper.secret_value_key()?, facade)?;
    if keys + values == 0 {
        return Ok(Owner::Nobody);
    }
    // after a new root key only the seal that has it goes on, whatever still opens
    keyring::refuse_another_root(&keyring, facade)?;
    let marks = keyring::database_marks(facade)?;
    let roots = keyring.proven_roots(facade)?;
    let ours = marks.iter().any(|mark| roots.iter().any(|root| names(mark, root)));
    // a row that opens says it only where the database names no root key: those of a seal that was given up stay
    if ours || (marks.is_empty() && (key_opens || value_opens)) {
        return Ok(Owner::Ours);
    }
    Ok(Owner::Another(first_root(&marks)))
}

/// Whether `mark` names the root key `root`, from the first key on or after a new root key.
fn names(mark: &str, root: &str) -> bool {
    [FIRST_MARK, keyring::ROWS_MARK]
        .iter()
        .any(|start| mark.strip_prefix(start) == Some(root))
}

/// Refuse where the database's keys and stored secrets are another root key's.
///
/// # Errors
///
/// They are (a refusal, [`super::is_refusal`]), or the rows cannot be read.
pub(super) fn check(keeper: &Keeper, facade: &EntityFacade) -> Result<(), Error> {
    match owner(keeper, facade)? {
        Owner::Another(root) => Err(another(root.as_deref())),
        Owner::Ours | Owner::Nobody => Ok(()),
    }
}

/// [`check`], and name this seal's root key in a database that names none, or that has no key and no secret, before the
/// first is written there: another seal's server then writes nothing beside them.
///
/// # Errors
///
/// As [`check`], or the mark cannot be written.
pub(super) fn claim(keeper: &Keeper, facade: &EntityFacade) -> Result<(), Error> {
    let owner = owner(keeper, facade)?;
    if let Owner::Another(root) = owner {
        return Err(another(root.as_deref()));
    }
    // rows of a simulation go when it ends, and the mark with them
    if facade.sim_active() {
        return Ok(());
    }
    let marks = keyring::database_marks(facade)?;
    let named = match owner {
        Owner::Nobody => {
            let root = keeper.keyring()?.root;
            marks.iter().any(|mark| names(mark, &root))
        }
        _ => !marks.is_empty(),
    };
    if named {
        return Ok(());
    }
    keyring::mark_database(facade, &first_mark(keeper)?)
}

/// [`claim`] in a database with no key and no stored secret, whatever a mark there says; nothing in another.
///
/// # Errors
///
/// As [`claim`].
pub(super) fn claim_empty(keeper: &Keeper, facade: &EntityFacade) -> Result<(), Error> {
    match owner(keeper, facade)? {
        Owner::Nobody => claim(keeper, facade),
        Owner::Ours | Owner::Another(_) => Ok(()),
    }
}

/// An operator gave up what is under another seal's keys (`moqui operator keyring-reset PURPOSE --accept`): the database
/// is this seal's from now on. Nothing after a new root key, whose mark stays.
pub(super) fn take_over(keeper: &Keeper, facade: &EntityFacade) -> Result<(), Error> {
    let marks = keyring::database_marks(facade)?;
    if facade.sim_active() || marks.iter().any(|mark| mark.starts_with(keyring::ROWS_MARK)) {
        return Ok(());
    }
    keyring::mark_database(facade, &first_mark(keeper)?)?;
    // that the stored secrets were another seal's is not remembered over it
    moqui_lib::sync::lock(&keeper.secret_values).clear();
    Ok(())
}

fn first_mark(keeper: &Keeper) -> Result<String, Error> {
    let seal = keeper
        .seal_file()
        .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
    Ok(format!("{FIRST_MARK}{}", seal.written_root()))
}

/// The root key [`FIRST_MARK`] names among the database's `marks`. Two first servers with a seal each may both have named
/// theirs: the earliest is it, for each of them.
fn first_root(marks: &[String]) -> Option<String> {
    marks
        .iter()
        .find_map(|mark| mark.strip_prefix(FIRST_MARK).map(str::to_string))
}

fn another(root: Option<&str>) -> Error {
    keyring::refused(format!(
        "this server's seal is not the one the database's keys and stored secrets go with{}: no key is made and no \
         secret is written there. Put that seal back from its recovery bundle: move \
         db/seal.json aside, then `moqui operator init --from FILE` (with the server stopped), start the server, and \
         `moqui operator unseal --recovery`. Where that seal is lost, or the database is a copy to be used under this \
         one, give up what is under its keys: `moqui operator keyring-reset all --accept`, which works with the server \
         stopped too",
        root.map(|root| format!(" (root key {root})")).unwrap_or_default()
    ))
}

/// Names one wrap of the root key: a hash of the unseal method's part of the file and of the recovery shares' hashes,
/// which `rekey`, `rotate-root` and new shares each make anew and no other write changes.
fn wrap_id(seal: &SealFile) -> Result<String, Error> {
    let shares = seal.recovery.as_ref().map(|recovery| &recovery.share_hashes);
    let text = serde_json::to_string(&(&seal.method, shares))
        .map_err(|err| Error::new(format!("seal.json does not serialize: {err}")))?;
    let mut digest = sha2::Sha256::new();
    digest.update(b"moqui-seal wrap id\0");
    digest.update(text.as_bytes());
    Ok(digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// What a member's `seal.json` is to the ones it had before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrap {
    /// The one it had, or the first.
    Known,
    /// One not seen on this member before: a `rekey`, a new root key or new shares, or a restored bundle.
    New,
    /// One that was replaced here and is back.
    Earlier,
}

/// Keep this member's wrap of the root key in the database, and tell an earlier one put back: an alert, at each start.
///
/// # Errors
///
/// No seal, or the marks cannot be read or written.
pub(super) fn note_wrap(keeper: &Keeper, facade: &EntityFacade, instance_id: &str) -> Result<Wrap, Error> {
    let seal = keeper
        .seal_file()
        .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
    let mark = format!("{WRAP_MARK}{}", wrap_id(&seal)?);
    let marks = keyring::member_marks(facade, instance_id, WRAP_MARK)?;
    let wrap = match marks.iter().position(|(held, _)| *held == mark) {
        Some(0) => Wrap::Known,
        Some(_) => Wrap::Earlier,
        None => Wrap::New,
    };
    match (wrap, marks.first()) {
        (Wrap::New, newest) => {
            // after the one before it, whatever this host's clock says
            let after = newest.map_or(i64::MIN, |(_, at)| at.saturating_add(1));
            keyring::put_member_mark(facade, &mark, instance_id, after)?;
        }
        (Wrap::Earlier, _) => {
            tracing::error!(
                "Alert: this server's seal.json (method {}, generation {}) is one that was replaced here before and was \
                 put back: the rekey since is undone, and what opened the root key then opens it again. Put the newer \
                 file back, or wrap the root key anew (moqui operator rekey), and where the earlier method or \
                 passphrase is no longer trusted make a new root key (moqui operator rotate-root)",
                seal.method_kind(),
                seal.generation
            );
            crate::security_events::note(
                crate::security_events::EARLIER_SEAL,
                &format!(
                    "seal.json is an earlier one, method {}, generation {}",
                    seal.method_kind(),
                    seal.generation
                ),
            );
        }
        (Wrap::Known, _) => {}
    }
    Ok(wrap)
}

/// A member's step at its heartbeat: once for each `seal.json` this process has ([`wrap_id`]), name the database this
/// seal's and keep the wrap. What cannot be done is logged, and done at a later one.
pub(super) fn beat(keeper: &Keeper, facade: &EntityFacade, instance_id: &str) {
    let Some(wrap) = keeper.seal_file().and_then(|seal| wrap_id(&seal).ok()) else {
        return;
    };
    if keeper.told_wrap().as_deref() == Some(wrap.as_str()) {
        return;
    }
    let told = claim(keeper, facade).and_then(|()| note_wrap(keeper, facade, instance_id));
    match told {
        Ok(_) => keeper.tell_wrap(wrap),
        // said already as an alert, by the refusal itself
        Err(err) if super::is_refusal(&err) => keeper.tell_wrap(wrap),
        Err(err) => tracing::warn!(error = %err, "whether this seal.json is the newest was not checked"),
    }
}

#[cfg(test)]
#[path = "origin_tests.rs"]
mod tests;
