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

//! A condition on the record a key of a row names (`Condition::Exists`), judged for a row in memory: a write's values,
//! or a row the transaction holds. The record is read by the fields that name it with its condition, as the database would
//! read it in a find, through what the transaction holds of it.

use moqui_db::sql::{Condition, Exists};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::kept::{keep_answer, kept_answer};
use super::{known, write_condition, write_value};
use crate::entity::RustOnlyEntityHits;

/// Whether a row of these fields meets `condition`, reading the records it names where the condition asks for one.
///
/// # Errors
///
/// Such a read failed.
pub(crate) fn meets(facade: &EntityFacade, condition: &Condition, fields: &FieldMap) -> Result<bool, Error> {
    Ok(told(facade, condition, fields)? == Some(true))
}

/// [`meets`] as SQL tells it, `None` for neither ([`super::known`]).
fn told(facade: &EntityFacade, condition: &Condition, fields: &FieldMap) -> Result<Option<bool>, Error> {
    // the first part that settles it is the last one read
    let parts = |list: &[Condition], settles: bool| -> Result<Option<bool>, Error> {
        let mut all = Some(!settles);
        for child in list {
            match told(facade, child, fields)? {
                Some(matched) if matched == settles => return Ok(Some(settles)),
                None => all = None,
                Some(_) => {}
            }
        }
        Ok(all)
    };
    match condition {
        Condition::Exists(exists) => named_record_meets(facade, exists, fields).map(Some),
        Condition::And(list) => parts(list, false),
        Condition::Or(list) => parts(list, true),
        Condition::Not(inner) if !inner.exists_entities().is_empty() => {
            Ok(told(facade, inner, fields)?.map(|matched| !matched))
        }
        other => Ok(known(other, fields)),
    }
}

/// Whether the record the row's key names is there and meets its condition. A yes is kept for the transaction
/// ([`super::kept`]), so the parts of one record read it once. A no is not: it refuses the write.
fn named_record_meets(facade: &EntityFacade, exists: &Exists, fields: &FieldMap) -> Result<bool, Error> {
    let mut keys = Vec::with_capacity(exists.keys.len());
    for (field, related) in &exists.keys {
        match fields.get(field.name.as_str()) {
            Some(value) if !moqui_lib::object::is_empty(value) => keys.push((related.as_str(), value.clone())),
            _ => return Ok(false),
        }
    }
    let mut question = format!("exists:{}(", exists.entity_name);
    for (field, value) in &keys {
        question.push_str(field);
        question.push('=');
        write_value(value, &mut question);
        question.push(',');
    }
    write_condition(&exists.condition, &mut question);
    if kept_answer(facade, &exists.entity_name, &question, |_, _, _| ()).is_some() {
        return Ok(true);
    }
    let _hits = RustOnlyEntityHits::enter(RustOnlyEntityHits::WRITE_FILTER);
    let mut find = facade.find(&exists.entity_name)?.use_cache(false).disable_authz();
    for (field, _) in &keys {
        find = find.select_field(field);
    }
    for (field, value) in keys {
        find = find.eq(field, value);
    }
    if find.condition(exists.condition.clone()).limit(1).list()?.is_empty() {
        return Ok(false);
    }
    let mut entities = exists.condition.exists_entities();
    entities.push(exists.entity_name.clone());
    keep_answer(facade, &exists.entity_name, question, entities, Value::Bool(true), None);
    Ok(true)
}

/// `condition` without what it asks of other records: every row that meets `condition` meets this too. `None` when
/// nothing is left of it.
pub(super) fn of_the_row_alone(condition: &Condition) -> Option<Condition> {
    match condition {
        Condition::Exists(_) => None,
        Condition::And(list) => {
            let kept: Vec<Condition> = list.iter().filter_map(of_the_row_alone).collect();
            (!kept.is_empty()).then_some(Condition::And(kept))
        }
        Condition::Or(list) => {
            let kept: Option<Vec<Condition>> = list.iter().map(of_the_row_alone).collect();
            kept.map(Condition::Or)
        }
        other => other.exists_entities().is_empty().then(|| other.clone()),
    }
}
