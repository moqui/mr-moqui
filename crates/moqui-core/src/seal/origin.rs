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
//!   writes no secret there. In a database that names none, one row that opens says it is this seal's.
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
    /// No one's yet: no row and no mark.
    Nobody,
    /// Another root key's, by its id where the database names it.
    Another(Option<String>),
}

fn owner(keeper: &Keeper, facade: &EntityFacade) -> Result<Owner, Error> {
    let keyring = keeper.keyring()?;
    // after a new root key only the seal that has it goes on, whatever still opens
    keyring::refuse_another_root(&keyring.roots, facade)?;
    if keyring::rows_marked(facade)? {
        return Ok(Owner::Ours);
    }
    let named = first_root(facade)?;
    if named.as_ref().is_some_and(|root| keyring.roots.contains(root)) {
        return Ok(Owner::Ours);
    }
    let (keys, opens) = keyring::opens_any(&keyring.key, facade)?;
    if opens {
        return Ok(Owner::Ours);
    }
    let (values, opens) = secrets::opens_any(&keeper.secret_value_key()?, facade)?;
    if opens {
        return Ok(Owner::Ours);
    }
    if named.is_none() && keys + values == 0 {
        return Ok(Owner::Nobody);
    }
    Ok(Owner::Another(named))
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

/// [`check`], and name this seal's root key in a database that names none, before the first key or secret is written
/// there: another seal's server then writes nothing beside them.
///
/// # Errors
///
/// As [`check`], or the mark cannot be written.
pub(super) fn claim(keeper: &Keeper, facade: &EntityFacade) -> Result<(), Error> {
    match owner(keeper, facade)? {
        Owner::Another(root) => Err(another(root.as_deref())),
        // rows of a simulation go when it ends, and the mark with them
        _ if facade.sim_active() || keyring::rows_marked(facade)? || first_root(facade)?.is_some() => Ok(()),
        Owner::Ours | Owner::Nobody => keyring::mark_database(facade, &first_mark(keeper)?),
    }
}

/// An operator gave up what is under another seal's keys (`moqui operator keyring-reset PURPOSE --accept`): the database
/// is this seal's from now on. Nothing after a new root key, whose mark stays.
pub(super) fn take_over(keeper: &Keeper, facade: &EntityFacade) -> Result<(), Error> {
    if facade.sim_active() || keyring::rows_marked(facade)? {
        return Ok(());
    }
    keyring::mark_database(facade, &first_mark(keeper)?)
}

fn first_mark(keeper: &Keeper) -> Result<String, Error> {
    let seal = keeper
        .seal_file()
        .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
    Ok(format!("{FIRST_MARK}{}", seal.written_root()))
}

/// The root key [`FIRST_MARK`] names. Two first servers with a seal each may both have named theirs: the earliest is
/// it, for each of them.
fn first_root(facade: &EntityFacade) -> Result<Option<String>, Error> {
    Ok(keyring::database_marks(facade)?
        .iter()
        .find_map(|mark| mark.strip_prefix(FIRST_MARK).map(str::to_string)))
}

fn another(root: Option<&str>) -> Error {
    keyring::refused(format!(
        "this server's seal is not the one the database's keys and stored secrets were made under{}: none of them opens \
         with it, so no key is made and no secret is written there. Restore that seal from its recovery bundle (moqui \
         operator init --from, on a clean runtime). Where the database is a copy, to be used under this seal, or that \
         seal is lost, give up what is under its keys: moqui operator keyring-reset PURPOSE --accept, for each purpose \
         the log names",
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
