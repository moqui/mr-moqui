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

//! Answers read from the database that a transaction keeps, so a check made for each of many rows reads once: whether
//! the record a row is held by meets its condition ([`super::parents`]), and the lists of ids the user's entity filters
//! read. An answer goes when the transaction writes an entity it was read from, and with the transaction.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::super::facade::EntityFacade;
use super::super::watch::grounds;

/// Answers one transaction keeps; past it they go, and it starts again.
const KEPT_MAX: usize = 256;

struct Kept {
    /// The full names of the entities the answer was read from.
    entities: Vec<String>,
    answer: Value,
    /// What a page that goes by the answer rests on, where that was followed ([`grounds`]).
    rest: Option<Arc<grounds::Rest>>,
}

thread_local! {
    /// By frame token, then by the key of the question.
    static KEPT: RefCell<HashMap<u64, HashMap<String, Kept>>> = RefCell::new(HashMap::new());
}

/// The transaction of `entity_name`'s database that keeps answers now: none without a transaction, and none in a
/// simulation, whose writes end before the transaction does.
fn keeping(facade: &EntityFacade, entity_name: &str) -> Option<(u64, crate::transaction::TransactionManager)> {
    if facade.sim_active() {
        return None;
    }
    let tx = facade.transactions_for(entity_name).ok()?;
    Some((tx.frame_token()?, tx))
}

/// `take` on the answer the transaction of `entity_name`'s database keeps under `key`, the entities it was read from and what a
/// page that goes by it rests on, where that was followed.
pub fn kept_answer<T>(
    facade: &EntityFacade,
    entity_name: &str,
    key: &str,
    take: impl FnOnce(&Value, &[String], Option<&Arc<grounds::Rest>>) -> T,
) -> Option<T> {
    if KEPT.with(|slot| slot.borrow().is_empty()) {
        return None;
    }
    let (token, _) = keeping(facade, entity_name)?;
    KEPT.with(|slot| {
        let frames = slot.borrow();
        let kept = frames.get(&token)?.get(key)?;
        Some(take(&kept.answer, &kept.entities, kept.rest.as_ref()))
    })
}

/// Keep `answer` under `key` for the transaction of `entity_name`'s database, until it writes one of `entities` (full
/// names; a view stands for the entities under it), with what a page that goes by it rests on (`rest`). Nothing is kept without
/// a transaction.
pub fn keep_answer(
    facade: &EntityFacade,
    entity_name: &str,
    key: String,
    entities: Vec<String>,
    answer: Value,
    rest: Option<Arc<grounds::Rest>>,
) {
    let Some((token, tx)) = keeping(facade, entity_name) else {
        return;
    };
    let entities = facade.with_model(|model| {
        let mut under = Vec::with_capacity(entities.len());
        for name in entities {
            match model.entity(&name) {
                Ok(entity) if entity.is_view => under.extend(super::tx::base_entities(model, entity, 0)),
                // what a write names, whatever name the reader used
                Ok(entity) => under.push(entity.full_name.clone()),
                Err(_) => under.push(name),
            }
        }
        under.sort_unstable();
        under.dedup();
        under
    });
    if !KEPT.with(|slot| slot.borrow().contains_key(&token)) {
        let hooked = tx
            .on_commit(move || forget_frame(token))
            .and_then(|()| tx.on_rollback(move || forget_frame(token)));
        if let Err(err) = hooked {
            tracing::warn!(error = %err, "Could not keep an answer read from {entity_name} for its transaction");
            return;
        }
    }
    KEPT.with(|slot| {
        let mut frames = slot.borrow_mut();
        let answers = frames.entry(token).or_default();
        if answers.len() >= KEPT_MAX {
            answers.clear();
        }
        answers.insert(key, Kept { entities, answer, rest });
    });
}

fn forget_frame(token: u64) {
    KEPT.with(|slot| slot.borrow_mut().remove(&token));
}

/// The thread wrote `full_name`, or with `None` any entity: every answer read from it goes, a suspended transaction's
/// too, as the write may be committed before that one goes on.
pub(super) fn forget_answers(full_name: Option<&str>) {
    KEPT.with(|slot| {
        let mut frames = slot.borrow_mut();
        for answers in frames.values_mut() {
            match full_name {
                Some(full_name) => answers.retain(|_, kept| !kept.entities.iter().any(|entity| entity == full_name)),
                None => answers.clear(),
            }
        }
    });
}
