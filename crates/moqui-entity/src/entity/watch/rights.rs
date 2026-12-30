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
//! organization changed. A page is read by the filters its user had, which count only as long as they are the ones the user
//! would get now. So it is told nothing more from then on ([`super::Watches::rights_moved`]) but that it is to be read again.
//!
//! An application's own rules (who works for an organization, which place someone sees) come to a filter by the records its map
//! reads: those are followed apart ([`super::grounds`]). Of an entity whose records are not watched only that something of it
//! changed is known, and is noted here.

use std::cell::RefCell;
use std::sync::Arc;

use moqui_lib::object::to_plain_string;

use super::super::cache;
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

/// What a transaction may move.
#[derive(Clone)]
enum Move {
    /// The rights of these users, or with none of everyone.
    Rights(Option<Vec<Arc<str>>>),
    /// What filters were made of the entity with this number.
    Grounds(u32),
}

impl Move {
    fn apply(&self, facade: &EntityFacade) {
        match self {
            Self::Rights(users) => facade.watches().rights_moved(users.as_deref()),
            Self::Grounds(entity) => facade.watches().doubt_all(*entity),
        }
    }
}

thread_local! {
    /// The users the records written are of, from a write until the notice that its entity changed; none among them for one
    /// that is not known.
    static WHOSE: RefCell<Vec<Option<Arc<str>>>> = const { RefCell::new(Vec::new()) };
    /// What the transaction frames in place move when they commit.
    static MOVES: RefCell<Vec<(u64, Move)>> = const { RefCell::new(Vec::new()) };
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
    let of = of(entity);
    let watches = facade.watches();
    if of.is_none() && !watches.has_grounds(entity) {
        return;
    }
    let whose = WHOSE.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    if in_sim(entity) {
        return;
    }
    let mut moves = Vec::new();
    match of {
        Some(Of::Preference) if whose.is_empty() => {}
        Some(Of::Everyone) => moves.push(Move::Rights(None)),
        Some(Of::ItsUser) if whose.is_empty() => moves.push(Move::Rights(None)),
        Some(Of::ItsUser | Of::Preference) => moves.push(Move::Rights(whose.into_iter().collect())),
        None => {}
    }
    // of one whose records are watched the rows written say which
    if watches.has_grounds(entity) && !matches!(cache::watch_plan(facade, entity), Ok(Some(_))) {
        moves.push(Move::Grounds(watches.number(entity)));
    }
    let tx = facade.transactions_for(entity).ok();
    let in_place = tx.and_then(|tx| tx.frame_token().map(|frame| (tx, frame)));
    for moved in moves {
        let Some((tx, frame)) = &in_place else {
            moved.apply(facade);
            continue;
        };
        MOVES.with(|slot| slot.borrow_mut().push((*frame, moved.clone())));
        let own = facade.clone();
        // again when the others that keep rights were told, for a page read in between
        if let Err(err) = tx.on_commit(move || moved.apply(&own)) {
            tracing::warn!("The open pages were not told that rights changed: {err}");
            facade.watches().rights_moved(None);
        }
    }
}

/// The frame committed: what it moved is so before anyone is told what else it wrote.
pub(crate) fn committed(facade: &EntityFacade, frame: u64) {
    for moved in taken(frame) {
        moved.apply(facade);
    }
}

/// The frame rolled back.
pub(crate) fn rolled_back(frame: u64) {
    drop(taken(frame));
}

fn taken(frame: u64) -> Vec<Move> {
    MOVES.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_empty() {
            return Vec::new();
        }
        let (of_it, others): (Vec<_>, Vec<_>) =
            std::mem::take(&mut *slot).into_iter().partition(|(of, _)| *of == frame);
        *slot = others;
        of_it.into_iter().map(|(_, moved)| moved).collect()
    })
}

/// Forget what frames that are gone would have moved.
pub(crate) fn clear() {
    WHOSE.with(|slot| slot.borrow_mut().clear());
    MOVES.with(|slot| slot.borrow_mut().clear());
}
