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
//! When what a user may see may be another now: their groups, what those may do, the entity filters or their active
//! organization changed. A list of a page is held with the filter it was found by, which counts only as long as it is the
//! one its user would get now, so their lists end there ([`super::Watches::rights_moved`]) and are made again as the page is
//! read again.
//!
//! An application's own rules (who works for an organization, which place someone sees) come to a filter by the records that
//! a page reads for them as it is made. Those are watched as its other records are: with one of them changed the tab is to
//! read the page again, and its lists say nothing more until then.

use std::cell::RefCell;
use std::sync::Arc;

use moqui_lib::object::to_plain_string;

use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::note::in_sim;

/// The preference that names the organization a user works in now.
const ACTIVE_ORGANIZATION: &str = "ACTIVE_ORGANIZATION";

/// Whose rights a record is of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Everyone,
    /// The one with its `userId`.
    ItsUser,
    /// So for one key of it, and of nobody for the others.
    Preference,
}

fn of(entity: &str) -> Option<Of> {
    Some(match entity {
        "moqui.security.UserGroupMember" => Of::ItsUser,
        "moqui.security.UserPreference" => Of::Preference,
        "moqui.security.UserGroup"
        | "moqui.security.UserGroupPermission"
        | "moqui.security.ArtifactAuthz"
        | "moqui.security.ArtifactGroupMember"
        | "moqui.security.ArtifactAuthzFilter"
        | "moqui.security.EntityFilterSet"
        | "moqui.security.EntityFilter" => Of::Everyone,
        _ => return None,
    })
}

/// The users whose rights moved, or none for everyone.
type Users = Option<Vec<Arc<str>>>;

thread_local! {
    /// The users the records written are of, from a write until the notice that its entity changed; none among them for one
    /// that is not known.
    static WHOSE: RefCell<Vec<Option<Arc<str>>>> = const { RefCell::new(Vec::new()) };
    /// Whose rights the transaction frames in place move when they commit.
    static MOVES: RefCell<Vec<(u64, Users)>> = const { RefCell::new(Vec::new()) };
}

/// A record of `entity` (its full name) with at least the key values in `values` was written, here or by another server. Whose
/// membership a record is does not change (`userId` is create-only).
pub(crate) fn note(entity: &str, values: &FieldMap) {
    let is_its = match of(entity) {
        Some(Of::ItsUser) => true,
        Some(Of::Preference) => values
            .get("preferenceKey")
            .is_some_and(|key| to_plain_string(key) == ACTIVE_ORGANIZATION),
        Some(Of::Everyone) | None => false,
    };
    if !is_its {
        return;
    }
    let user = values.get("userId").map(|user| Arc::from(to_plain_string(user)));
    WHOSE.with(|slot| slot.borrow_mut().push(user));
}

/// The notice that `entity` changed, after what is kept of rights elsewhere was told: with the commit of the transaction in
/// place, or now with none.
pub(crate) fn changed(facade: &EntityFacade, entity: &str) {
    let Some(of) = of(entity) else {
        return;
    };
    let whose = WHOSE.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    let users = match of {
        Of::Preference if whose.is_empty() => return,
        Of::Everyone => None,
        Of::ItsUser if whose.is_empty() => None,
        Of::ItsUser | Of::Preference => whose.into_iter().collect(),
    };
    if in_sim(entity) {
        return;
    }
    let tx = facade.transactions_for(entity).ok();
    let Some((tx, frame)) = tx.and_then(|tx| tx.frame_token().map(|frame| (tx, frame))) else {
        facade.watches().rights_moved(users.as_deref());
        return;
    };
    MOVES.with(|slot| slot.borrow_mut().push((frame, users.clone())));
    let watches = Arc::clone(facade.watches());
    // again when the others that keep rights were told, for a list found in between
    if let Err(err) = tx.on_commit(move || watches.rights_moved(users.as_deref())) {
        tracing::warn!("The lists of open pages were not told that rights changed: {err}");
        facade.watches().rights_moved(None);
    }
}

/// The frame committed: whose rights it moved have the new ones before anyone is told what else it wrote.
pub(crate) fn committed(facade: &EntityFacade, frame: u64) {
    for users in taken(frame) {
        facade.watches().rights_moved(users.as_deref());
    }
}

/// The frame rolled back.
pub(crate) fn rolled_back(frame: u64) {
    drop(taken(frame));
}

fn taken(frame: u64) -> Vec<Users> {
    MOVES.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_empty() {
            return Vec::new();
        }
        let (of_it, others) = std::mem::take(&mut *slot).into_iter().partition(|(of, _)| *of == frame);
        *slot = others;
        let of_it: Vec<(u64, Users)> = of_it;
        of_it.into_iter().map(|(_, users)| users).collect()
    })
}

/// Forget what frames that are gone would have moved.
pub(crate) fn clear() {
    WHOSE.with(|slot| slot.borrow_mut().clear());
    MOVES.with(|slot| slot.borrow_mut().clear());
}
