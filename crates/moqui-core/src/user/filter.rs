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

//! Entity filters from `ArtifactAuthzFilter` and `EntityFilter`, on finds and on writes. A set without a filter on an
//! entity may hold its records through those of another (`through.rs`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use moqui_db::model::{EntityDefinition, EntityModel, FilterParents, MemberEntity, Relationship};
use moqui_db::sql::{Condition, Exists, FieldRef};
use moqui_lib::object::{to_plain_string, Value};

use super::authz::{
    authz_enabled_for, context_entered, denied, entity_decision, generation, record_entity_failure, AuthInfo,
};
use super::login::entity_facade;
use crate::context::{conf_env, Error, ExecutionContext};
use crate::entity::{EntityFacade, EntityValue, FieldMap};
use moqui_entity::hooks::{OutsideWrite, WriteCheck, WriteFilters};

mod maps;
mod through;

pub(crate) use maps::note_entity_read;
use maps::Maps;
use through::Rules;

/// Add `EntityFilter` terms when a context is entered and entity authz is on.
///
/// `moqui.*` finds are unchanged. No matching filter returns `condition` as given.
/// A missing view alias with `allowMissingAlias` not `Y` fails closed (`1 = 0`). The view of a data document
/// (`DataDocument.{id}`), whose fields a person chose, needs no alias: each member is held to the filter by its own columns
/// ([`document_conditions`]). For a user held to their organizations it fails closed when it reads records no filter holds
/// ([`unheld_member`]).
pub fn apply_entity_filters(entity_name: &str, condition: Option<Condition>) -> Option<Condition> {
    apply_filters(&Target::Named(entity_name), condition)
}

/// [`apply_entity_filters`] for a view that is not in the entity model, such as a dynamic view. The view must be
/// complete, with its aliases, so a filter on a member entity finds the alias of its field.
pub(crate) fn apply_view_filters(view: &EntityDefinition, condition: Option<Condition>) -> Option<Condition> {
    apply_filters(&Target::Defined(view), condition)
}

/// The entity a find reads: one in the model by name, or a definition the caller holds.
enum Target<'a> {
    Named(&'a str),
    Defined(&'a EntityDefinition),
}

impl Target<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Named(name) => name,
            Self::Defined(entity) => &entity.full_name,
        }
    }

    fn with<T>(
        &self,
        facade: &EntityFacade,
        body: impl FnOnce(&EntityDefinition) -> Result<T, moqui_lib::error::Error>,
    ) -> Result<T, Error> {
        match self {
            Self::Named(name) => facade
                .with_entity(name, |entity, _, _| body(entity))
                .map_err(Error::from),
            Self::Defined(entity) => body(entity).map_err(Error::from),
        }
    }
}

/// Whether [`apply_entity_filters`] may change a find of `entity_name` now, evaluating the filters' expressions: a
/// context is entered, the entity is not a framework (`moqui.*`) entity, and entity authorization is on and not
/// disabled. False when it returns the condition as given, with no expression run.
pub fn entity_filters_apply(entity_name: &str) -> bool {
    context_entered()
        && !entity_name.starts_with("moqui.")
        && !ExecutionContext::with_current(|ctx| ctx.authz_disabled()).unwrap_or(true)
        && authz_enabled_for("AT_ENTITY")
}

/// The conf attribute that says how writes are held to the entity filters ([`WriteMode`]).
const WRITE_FILTERS: &str = "artifact-execution-facade/artifact-execution[AT_ENTITY]@write-filters";

/// The values of a filter the log lists for a write outside it.
const MAX_LISTED: usize = 20;

/// What a write outside the user's entity filters comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteMode {
    /// Writes are not held to the filters.
    Off,
    /// The write goes on, with a warning in the log.
    Log,
    /// The write fails: a row outside them is one that is not there, a row left outside them one the user is not authorized
    /// for.
    Refuse,
}

impl WriteMode {
    fn current() -> Self {
        match conf_env::setting(WRITE_FILTERS).as_str() {
            "" | "off" => Self::Off,
            "log" => Self::Log,
            _ => Self::Refuse,
        }
    }
}

/// The conditions a write of `entity_name` is held to: those [`apply_entity_filters`] adds to a find, by the record that
/// authorized the write's own frame, on top of the stack, but for the rows a filter lets all find ([`EmptyMeans`]).
/// `None` when no filter of that record names the entity or one that holds it, which is known without evaluating one,
/// when none applies, or when the conf leaves writes alone. Filters that cannot be computed close the write, as they do a
/// find.
pub(crate) fn write_filter(entity_name: &str) -> Option<WriteFilters> {
    if !entity_filters_apply(entity_name) {
        return None;
    }
    let info = ExecutionContext::with_current(|ec| ec.top_authz_info()).flatten()?;
    if !holds_writes(entity_name, &info) {
        return None;
    }
    let target = Target::Named(entity_name);
    let conditions = with_user_context(|| filter_conditions(&target, Purpose::Write)).unwrap_or_else(|err| {
        log_closed(&target, &err);
        vec![(String::new(), false_constraint())]
    });
    (!conditions.is_empty()).then(|| WriteFilters {
        conditions,
        refuse: WriteMode::current() == WriteMode::Refuse,
    })
}

/// Whether an `AT_ENTITY` frame for `action` would be allowed ([`entity_decision`]) and its write held to no
/// entity filter, so it may go without the stored row.
pub(crate) fn permitted_unfiltered(entity_name: &str, action: &str, requires_authz: bool) -> Result<bool, Error> {
    let (permitted, info) = entity_decision(entity_name, action, requires_authz)?;
    Ok(permitted && !(entity_filters_apply(entity_name) && holds_writes(entity_name, &info)))
}

/// Whether a filter set of the record that decided `info` has a filter on the entity, or on one that holds its records,
/// and writes are held to them. Sets that cannot be read hold the write: [`apply_filters`] then closes it, as it does a
/// find.
fn holds_writes(entity_name: &str, info: &AuthInfo) -> bool {
    let ids = authz_ids(info);
    if ids.is_empty() {
        return false;
    }
    let named = entity_facade().and_then(|facade| {
        let full_name = facade
            .with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))
            .map_err(Error::from)?;
        for id in ids {
            let sets = filter_sets(id)?;
            if facade.with_model(|model| sets.iter().any(|set| set.reaches(model, &full_name))) {
                return Ok(true);
            }
        }
        Ok(false)
    });
    named.unwrap_or(true) && WriteMode::current() != WriteMode::Off
}

/// A write of a row outside [`write_filter`]. A row as it is written goes on when each filter it is outside of admits it
/// ([`Filter::write_map`], [`EmptyMeans::Intake`]). Else the write is refused, as one the user is not authorized for, or only
/// logged, as the conf says; the log has what the filters ask and what the row has.
///
/// # Errors
///
/// Returns the refusal, which names the user and the entity and nothing of the row.
pub(crate) fn outside_write(write: &OutsideWrite<'_>) -> Result<(), Error> {
    let OutsideWrite {
        entity_name,
        operation,
        check,
        outside,
        row,
    } = *write;
    let mut outside = outside.to_vec();
    if check == WriteCheck::After {
        let admitted = with_user_context(|| admitted_as_written(entity_name, operation, &outside, row));
        outside.retain(|(id, _)| !admitted.contains(id));
        if outside.is_empty() {
            return Ok(());
        }
    }
    let refuse = WriteMode::current() == WriteMode::Refuse;
    let mut asked = BTreeSet::new();
    let mut fields = BTreeSet::new();
    for (_, condition) in &outside {
        condition_values(condition, &mut asked);
        crate::entity::cache::condition_fields(condition, &mut fields);
    }
    let filters = outside.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(",");
    let user = super::current_user_id().ok().flatten().unwrap_or_default();
    let stack = ExecutionContext::with_current(ExecutionContext::artifact_stack_names).unwrap_or_default();
    let check = check.as_str();
    let outcome = if refuse { "refused" } else { "allowed" };
    let asked = listed(&asked);
    let found = row
        .iter()
        .filter(|(name, _)| fields.contains(&***name))
        .map(|(name, value)| format!("{name}={}", to_plain_string(value)))
        .collect::<Vec<_>>()
        .join(",");
    tracing::warn!(
        "Write outside the entity filters, {outcome}: {operation} of {entity_name}, row {check}, filter [{filters}], \
         asked [{asked}], found [{found}], user [{user}], in [{stack}]"
    );
    if !refuse {
        return Ok(());
    }
    let info = ExecutionContext::with_current(|ec| ec.top_authz_info())
        .flatten()
        .unwrap_or_default();
    let action = if operation == "upsert" { "update" } else { operation };
    record_entity_failure(entity_name, action, &user);
    Err(denied("AT_ENTITY", entity_name, action, &info))
}

/// The first [`MAX_LISTED`] values and how many more there are: a filter that lists a user's rows by id may ask for thousands.
fn listed(values: &BTreeSet<String>) -> String {
    let first = values
        .iter()
        .take(MAX_LISTED)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",");
    match values.len().saturating_sub(MAX_LISTED) {
        0 => first,
        more => format!("{first} and {more} more"),
    }
}

/// The ids of the filters in `outside` that admit `row` as a write leaves it: by the write map, or for a create, as one
/// that names nobody yet ([`EmptyMeans::Intake`]). A write map that is empty, or that cannot be computed, admits nothing.
fn admitted_as_written(
    entity_name: &str,
    operation: &str,
    outside: &[&(String, Condition)],
    row: &FieldMap,
) -> BTreeSet<String> {
    let mut admitted = BTreeSet::new();
    let filters = entity_facade().and_then(|facade| {
        let filters = applicable_filters(&facade, &Target::Named(entity_name))?;
        Ok((facade, filters))
    });
    let (facade, filters) = match filters {
        Ok(found) => found,
        Err(err) => {
            note_closed(
                entity_name,
                &format!("could not read the write maps of {entity_name}: {err}"),
            );
            return admitted;
        }
    };
    let mut maps = Maps::default();
    for AppliedFilter { filter, .. } in filters.filters {
        if !outside.iter().any(|(id, _)| *id == filter.id) {
            continue;
        }
        if filter.empty_means == EmptyMeans::Intake && operation == "create" {
            let names_nobody = maps.of(&facade, &filter).map(|map| {
                let mut fields = BTreeSet::new();
                map_fields(map, &mut fields);
                let empty = |field: &String| row.get(field.as_str()).is_none_or(moqui_lib::object::is_empty);
                !fields.is_empty() && fields.iter().all(empty)
            });
            if names_nobody.unwrap_or(false) {
                admitted.insert(filter.id.clone());
                continue;
            }
        }
        if filter.write_map.is_empty() {
            continue;
        }
        match write_map_condition(&facade, entity_name, &filter) {
            Ok(Some(condition)) if crate::entity::cache::condition_matches(&condition, row) => {
                admitted.insert(filter.id.clone());
            }
            Ok(_) => {}
            Err(err) => {
                note_closed(
                    entity_name,
                    &format!("write map of filter {} failed closed: {err}", filter.id),
                );
            }
        }
    }
    admitted
}

fn write_map_condition(facade: &EntityFacade, entity_name: &str, filter: &Filter) -> Result<Option<Condition>, Error> {
    let map = maps::evaluate(facade, filter, &filter.write_map)?;
    let condition = Target::Named(entity_name).with(facade, |entity| {
        map_conditions(
            &facade.shared_model(),
            entity,
            &filter.entity_name,
            Relation::Direct,
            &map,
            (filter.join_or, &filter.comparison),
            false,
        )
    })?;
    Ok(condition.map(|condition| {
        crate::entity::cache::typed_condition(facade, entity_name, Some(&condition)).unwrap_or(condition)
    }))
}

/// The values the comparisons of a filter's condition ask for, as text.
fn condition_values(condition: &Condition, values: &mut BTreeSet<String>) {
    match condition {
        Condition::Equals(_, value) | Condition::NotEquals(_, value) => {
            values.insert(to_plain_string(value));
        }
        Condition::In(_, list) | Condition::NotIn(_, list) => values.extend(list.iter().map(to_plain_string)),
        Condition::And(parts) | Condition::Or(parts) => {
            for part in parts {
                condition_values(part, values);
            }
        }
        Condition::Not(inner) => condition_values(inner, values),
        Condition::Exists(exists) => condition_values(&exists.condition, values),
        _ => {}
    }
}

fn apply_filters(target: &Target<'_>, condition: Option<Condition>) -> Option<Condition> {
    if !entity_filters_apply(target.name()) {
        return condition;
    }
    match with_user_context(|| filter_conditions(target, Purpose::Find)) {
        Ok(extra) => combine(condition, extra.into_iter().map(|(_, extra)| extra).collect()),
        Err(err) => {
            log_closed(target, &err);
            combine(condition, vec![false_constraint()])
        }
    }
}

fn log_closed(target: &Target<'_>, err: &Error) {
    let name = target.name();
    note_closed(name, &format!("entity filter failed closed on {name}: {err}"));
}

/// The most reasons counted at a time; past it the counts start again.
const MAX_CLOSED: usize = 1_000;

/// Log that a filter which cannot be computed closed a find or a write: an error the first time for an entity and reason
/// since the authorization records changed, again at each tenfold with the count, and at debug level between, so a rule
/// that is wrong on a busy entity does not fill the log.
fn note_closed(entity_name: &str, message: &str) {
    static CLOSED: Mutex<(u64, BTreeMap<String, u64>)> = Mutex::new((0, BTreeMap::new()));
    let times = {
        let mut closed = moqui_lib::sync::lock(&CLOSED);
        let now = generation();
        if closed.0 != now || closed.1.len() >= MAX_CLOSED {
            *closed = (now, BTreeMap::new());
        }
        let times = closed.1.entry(format!("{entity_name}\u{1}{message}")).or_default();
        *times += 1;
        *times
    };
    // the entity and the reason in the message, which the console log shows without the fields
    if times == 1 {
        tracing::error!(entity = %entity_name, "{message}");
    } else if times.checked_ilog10().is_some_and(|power| 10_u64.pow(power) == times) {
        tracing::error!(entity = %entity_name, times, "{message} ({times} times)");
    } else {
        tracing::debug!(entity = %entity_name, times, "{message}");
    }
}

/// Run `body` with the `ec.user.context` values as its whole context, as Java pushes the user context to evaluate apply
/// conditions and filter maps. The context below is hidden: a name the user context lacks is not found, rather than
/// read from the screen or service that runs the find, where a preview's proposed text may have set it
/// (plans/archive/Security-Review-Low.md SEC-AI-102).
fn with_user_context<T>(body: impl FnOnce() -> T) -> T {
    let entries = ExecutionContext::with_current(|ec| ec.user_context().clone()).unwrap_or_default();
    let _frame = crate::script::IsolatedContext::push();
    for (name, value) in entries {
        if let Err(err) = crate::script::set_context_name(&name, value) {
            tracing::warn!(error = %err, name = %name, "could not add a user context value for the entity filters");
        }
    }
    // the filter's own expressions read the real ec, also while the static report's full check is on
    crate::script::with_real_ec(body)
}

/// What a filter's condition is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Find,
    Write,
}

/// The condition of each filter that applies to `target` now, with its `entityFilterId`, and those of the rows held
/// through the marks of their entity.
fn filter_conditions(target: &Target<'_>, purpose: Purpose) -> Result<Vec<(String, Condition)>, Error> {
    let facade = entity_facade()?;
    let applicable = applicable_filters(&facade, target)?;
    if applicable.sets.is_empty() && !applicable.of_member {
        return Ok(Vec::new());
    }
    target.with(&facade, |entity| {
        Ok(conditions_of(&facade, entity, &applicable, purpose))
    })?
}

fn conditions_of(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    applicable: &Applicable,
    purpose: Purpose,
) -> Result<Vec<(String, Condition)>, Error> {
    let model = facade.shared_model();
    if applicable.of_member && entity.full_name.starts_with(DOCUMENT_PREFIX) {
        let scoped = applicable.scoped_entities(&model, entity);
        if let Some(name) = unheld_member(facade, entity, &scoped)? {
            return Err(Error::new(format!(
                "no filter holds the records of {name} to the user's organizations"
            )));
        }
    }
    let filtered = applicable.filtered_entities(&model, entity);
    let mut extra = Vec::new();
    // A set often gives several members of a view the same map (an order's header, parts and items), and a map may read
    // the database, so each expression runs once for the find.
    let mut maps = Maps::default();
    for AppliedFilter {
        allow_missing, filter, ..
    } in &applicable.filters
    {
        if filter.entity_name.is_empty() || filter.filter_map.is_empty() {
            continue;
        }
        // Only a filter on this entity, or on a member of this view, is here ([`FilterSet::on`]), as in Java: the map of a
        // filter on another entity does not run, and an error in it does not close this find.
        // An error evaluating the map closes the find even with `allowMissingAlias`: as in Java, that setting only
        // excuses a missing alias in the conditions, never a broken filter, which would otherwise stop filtering.
        let map = MapOf::new(&model, filter, maps.of(facade, filter)?, purpose)?;
        if let Some(condition) = conditions_for(entity, &map, *allow_missing, &filtered)? {
            extra.push((filter.id.clone(), condition));
        }
    }
    let sets = applicable.sets();
    let mut rules = Rules {
        facade,
        model: Arc::clone(&model),
        purpose,
        maps: &mut maps,
    };
    if entity.is_view {
        extra.extend(rules.of_members(&sets, entity, &filtered)?);
    } else {
        extra.extend(rules.of_rows(&sets, entity)?);
    }
    Ok(extra)
}

fn entities_of<'a>(filters: impl Iterator<Item = &'a AppliedFilter>) -> BTreeSet<&'a str> {
    filters
        .filter(|applied| !applied.filter.filter_map.is_empty())
        .map(|applied| applied.filter.entity_name.as_str())
        .collect()
}

/// The entity in data document `id` whose records no filter holds to the organizations of the user in place, so a find on
/// its view reads nothing; `None` when each is held, or the user is not held to organizations.
///
/// # Errors
///
/// The document has no view, or a filter's apply condition fails.
pub(crate) fn document_unheld_entity(id: &str) -> Result<Option<String>, Error> {
    let view = format!("{DOCUMENT_PREFIX}{id}");
    if !entity_filters_apply(&view) {
        return Ok(None);
    }
    let facade = entity_facade()?;
    let target = Target::Named(&view);
    let applicable = with_user_context(|| applicable_filters(&facade, &target))?;
    if !applicable.of_member {
        return Ok(None);
    }
    let model = facade.shared_model();
    target.with(&facade, |view| {
        unheld_member(&facade, view, &applicable.scoped_entities(&model, view))
    })
}

/// The member of a data document's view whose records no filter by organization (`scoped`) holds. A member is held by a
/// filter on its entity, or as a record's own: the one record another member names by its key (a type, a product, a party),
/// or a part of another member's record (its key holds that record's key). The entity the document starts from may be a part
/// too, of a filtered record the document reads (an entry of a transaction); an entity of the framework has no organization.
///
/// The key of a party holds nothing but the party ([`is_party`]): most parties are shared by every organization, and what is
/// kept by a party's key is not (an employee's tax setup, a reminder of a task, a vote). Only the party's own person or
/// organization, a record the party's definition names as its one, is held with it.
fn unheld_member(
    facade: &EntityFacade,
    view: &EntityDefinition,
    scoped: &BTreeSet<&str>,
) -> Result<Option<String>, moqui_lib::error::Error> {
    // whether the join holds each key field of `whole` in a key field of `part`: (field of whole, field of part)
    let part_of = |whole: &str, part: &str, joined: &[(&str, &str)]| -> Result<bool, moqui_lib::error::Error> {
        let part_key = key_fields(facade, part)?;
        let within = key_fields(facade, whole)?.iter().all(|field| {
            joined
                .iter()
                .any(|(of_whole, of_part)| of_whole == field && part_key.iter().any(|key| key == of_part))
        });
        Ok(within && (!is_party(facade, whole)? || names_one(facade, whole, part)?))
    };
    for member in &view.member_entities {
        if scoped.contains(member.entity_name.as_str()) {
            continue;
        }
        let from = member.join_from_alias.as_deref().and_then(|alias| view.member(alias));
        let held = if let Some(from) = from {
            let joined: Vec<(&str, &str)> = join_fields(member).collect();
            let one = key_fields(facade, &member.entity_name)?
                .iter()
                .all(|field| joined.iter().any(|(_, related)| related == field));
            (one && !kept_by_party(facade, &member.entity_name)?)
                || part_of(&from.entity_name, &member.entity_name, &joined)?
        } else {
            let mut held = member.entity_name.starts_with("moqui.");
            for whole in &view.member_entities {
                if held {
                    break;
                }
                if whole.join_from_alias.as_deref() == Some(member.entity_alias.as_str())
                    && scoped.contains(whole.entity_name.as_str())
                {
                    let joined: Vec<(&str, &str)> = join_fields(whole).map(|(from, to)| (to, from)).collect();
                    held = part_of(&whole.entity_name, &member.entity_name, &joined)?;
                }
            }
            held
        };
        if !held {
            return Ok(Some(member.entity_name.clone()));
        }
    }
    Ok(None)
}

fn key_fields(facade: &EntityFacade, name: &str) -> Result<Vec<String>, moqui_lib::error::Error> {
    facade.with_entity(name, |entity, _, _| {
        Ok(entity.pk_field_names().into_iter().map(str::to_string).collect())
    })
}

/// Whether the entity's records are the organizations themselves, with the people and companies they deal with (the owner of
/// a party is a party), or the one record of a party its definition names: its person or its organization.
fn is_party(facade: &EntityFacade, name: &str) -> Result<bool, moqui_lib::error::Error> {
    if owns_its_kind(facade, name)? {
        return Ok(true);
    }
    for whole in keyed_by(facade, name)? {
        if owns_its_kind(facade, &whole)? && names_one(facade, &whole, name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn owns_its_kind(facade: &EntityFacade, name: &str) -> Result<bool, moqui_lib::error::Error> {
    facade.with_entity(name, |entity, _, _| {
        Ok(entity
            .relationships
            .iter()
            .any(|owner| to_one(owner) && owner.title.as_deref() == Some("Owner") && owner.related == entity.full_name))
    })
}

/// Whether a record of the entity is kept by a party's key: its own key holds the key of a party it relates to, and the
/// party's definition does not name it as its one record.
fn kept_by_party(facade: &EntityFacade, name: &str) -> Result<bool, moqui_lib::error::Error> {
    let mut kept = false;
    for whole in keyed_by(facade, name)? {
        if is_party(facade, &whole)? {
            if names_one(facade, &whole, name)? {
                return Ok(false);
            }
            kept = true;
        }
    }
    Ok(kept)
}

/// The other entities whose key is in this one's own key, as its relationships state.
fn keyed_by(facade: &EntityFacade, name: &str) -> Result<BTreeSet<String>, moqui_lib::error::Error> {
    facade.with_entity(name, |entity, _, _| {
        Ok(entity
            .relationships
            .iter()
            .filter(|one| to_one(one) && one.related != entity.full_name && by_key(entity, one))
            .map(|one| one.related.clone())
            .collect())
    })
}

/// Whether the definition of `whole` names `part` as its one record, by its key.
fn names_one(facade: &EntityFacade, whole: &str, part: &str) -> Result<bool, moqui_lib::error::Error> {
    facade.with_entity(whole, |entity, _, _| {
        Ok(entity
            .relationships
            .iter()
            .any(|one| to_one(one) && one.related == part && by_key(entity, one)))
    })
}

/// Whether the relationship's fields on the entity are all in the entity's key.
fn by_key(entity: &EntityDefinition, relationship: &Relationship) -> bool {
    let key = entity.pk_field_names();
    !relationship.key_pairs.is_empty()
        && relationship
            .key_pairs
            .iter()
            .all(|(field, _)| key.contains(&field.as_str()))
}

/// A relationship to one record that the entity's own definition states, not the reverse of another entity's.
fn to_one(relationship: &Relationship) -> bool {
    !relationship.is_auto_reverse && relationship.relationship_type.starts_with("one")
}

/// A member's join, as (field of the member it is joined from, field of its own).
fn join_fields(member: &MemberEntity) -> impl Iterator<Item = (&str, &str)> {
    member.key_map.iter().map(|key| {
        let from = key.field_name.as_str();
        (from, key.related.as_deref().unwrap_or(from))
    })
}

/// `ec.artifactExecution.getFindFiltersForUser(entityName)`: the `EntityFilter` records that apply to a find on
/// `entity_name` now, each with the `entityFilterSetId` of the set it is in, which may be one the applying set includes.
/// Empty when authz is off, nothing authorized the current artifact by a record, or the entity is a framework (`moqui.*`)
/// entity, and without the filters of a parent the entity is held through.
pub fn find_filters_for_user(entity_name: &str) -> Result<Vec<EntityValue>, Error> {
    if entity_name.starts_with("moqui.") || ExecutionContext::with_current(|ctx| ctx.authz_disabled()).unwrap_or(true) {
        return Ok(Vec::new());
    }
    let facade = entity_facade()?;
    let applicable = with_user_context(|| applicable_filters(&facade, &Target::Named(entity_name)))?;
    Ok(applicable
        .filters
        .into_iter()
        .map(|applied| applied.filter.record.clone())
        .collect())
}

/// The filters on a find's entity, or on a member of it when it is a view, in every filter set the authorizing record names
/// whose apply conditions pass, those sets, and whether one of them holds the user to their organizations
/// (`organizationScope` Member), with a filter on the entity or without.
#[derive(Default)]
struct Applicable {
    filters: Vec<AppliedFilter>,
    /// The sets with filters, each by its place among those of its record.
    sets: Vec<(Arc<[FilterSet]>, usize)>,
    of_member: bool,
}

impl Applicable {
    fn sets(&self) -> Vec<&FilterSet> {
        self.sets.iter().map(|(sets, at)| &sets[*at]).collect()
    }

    /// The entities a filter of this find holds, of `entity` and its members: a view's member may be filtered through another
    /// that is (`filter-through`).
    fn filtered_entities<'a>(&'a self, model: &EntityModel, entity: &'a EntityDefinition) -> BTreeSet<&'a str> {
        let mut filtered = entities_of(self.filters.iter());
        filtered.extend(held_members(model, entity, &self.sets()));
        filtered
    }

    /// The entities a filter by organization holds, of a set whose `organizationScope` says it is one: a document's members
    /// among them are held. A filter of another set, or one marked `someRecordsOnly`, keeps back some kinds of record and
    /// lets the others of every organization through.
    fn scoped_entities<'a>(&'a self, model: &EntityModel, view: &'a EntityDefinition) -> BTreeSet<&'a str> {
        let mut scoped = entities_of(self.filters.iter().filter(|applied| applied.by_organization));
        let mut sets = self.sets();
        sets.retain(|set| set.by_organization);
        scoped.extend(held_members(model, view, &sets));
        scoped
    }
}

/// The entities of a view's members that one of `sets` holds through their marks.
fn held_members<'a>(model: &EntityModel, view: &'a EntityDefinition, sets: &[&FilterSet]) -> Vec<&'a str> {
    let marked = |name: &str| {
        model
            .entity(name)
            .is_ok_and(|entity| entity.filter_parents != FilterParents::None)
    };
    view.member_entities
        .iter()
        .map(|member| member.entity_name.as_str())
        .filter(|name| marked(name) && sets.iter().any(|set| set.holds(model, name)))
        .collect()
}

/// An `EntityFilter` record with its set's `allowMissingAlias`, and whether it holds the entity's records by organization: the
/// set's `organizationScope` says so, and the filter is not for some of the records only (`someRecordsOnly`).
struct AppliedFilter {
    allow_missing: bool,
    by_organization: bool,
    filter: Arc<Filter>,
}

/// The filters that apply to `target`. The apply conditions of every set are evaluated, so one that fails closes each find of
/// the record.
fn applicable_filters(facade: &EntityFacade, target: &Target<'_>) -> Result<Applicable, Error> {
    // The filters come from the record that authorized this find, the frame on top of the stack.
    // A find that was not authorized by a record, or was inherited from no record, has none.
    // In a session narrowed by what the user turned off for agents, the record that authorized the frame without the
    // narrowing gives its filters too (user/withhold.rs): the filters are all applied, so the narrowing only adds to
    // them, and a withheld filtered record never leaves the find to an unfiltered one.
    let Some(info) = ExecutionContext::with_current(|ec| ec.top_authz_info()).flatten() else {
        return Ok(Applicable::default());
    };
    let mut applicable = Applicable::default();
    for authz_id in authz_ids(&info) {
        let sets = filter_sets(authz_id)?;
        for (at, set) in sets.iter().enumerate() {
            if !condition_passes(&set.authz_apply_cond)? || !condition_passes(&set.set_apply_cond)? {
                continue;
            }
            applicable.of_member |= set.of_member;
            if set.filters.is_empty() {
                continue;
            }
            applicable.sets.push((Arc::clone(&sets), at));
            let found = target.with(facade, |entity| Ok(set.on(entity)))?;
            applicable.filters.extend(found.into_iter().map(|at| {
                let filter = Arc::clone(&set.filters[at]);
                AppliedFilter {
                    allow_missing: set.allow_missing,
                    by_organization: set.by_organization && !filter.some_records_only,
                    filter,
                }
            }));
        }
    }
    Ok(applicable)
}

/// The records whose filter sets hold what a frame does: the one that decided it, and in a narrowed session the one that
/// decided it without the narrowing.
fn authz_ids(info: &AuthInfo) -> Vec<&str> {
    let shadow = info.unnarrowed.as_deref().and_then(|shadow| shadow.aacv.as_ref());
    let mut ids: Vec<&str> = Vec::with_capacity(2);
    for check in info.aacv.iter().chain(shadow) {
        if !ids.contains(&check.artifact_authz_id.as_str()) {
            ids.push(&check.artifact_authz_id);
        }
    }
    ids
}

/// A filter set an `ArtifactAuthzFilter` names: the apply conditions, which are evaluated for each find, and the set's
/// `EntityFilter` records.
struct FilterSet {
    authz_apply_cond: String,
    set_apply_cond: String,
    allow_missing: bool,
    by_organization: bool,
    of_member: bool,
    filters: Vec<Arc<Filter>>,
    /// Where in `filters` those of each entity are: a set has filters on hundreds of entities, and a find or a write
    /// looks at those of its own.
    by_entity: HashMap<String, Vec<usize>>,
}

impl FilterSet {
    /// The filters that apply to a find on `entity`, those on the same entity or on a member of the view, in the order of
    /// the set's records.
    fn on(&self, entity: &EntityDefinition) -> Vec<usize> {
        let members = entity.member_entities.iter().filter(|_| entity.is_view);
        let names = std::iter::once(&entity.full_name).chain(members.map(|member| &member.entity_name));
        let mut found: Vec<usize> = names
            .filter_map(|name| self.by_entity.get(name))
            .flatten()
            .copied()
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// One `EntityFilter` record.
struct Filter {
    id: String,
    entity_name: String,
    /// The rows of the entity the user finds, and may change and delete.
    filter_map: String,
    /// The rows the user may write besides those: a row a create or an update leaves that `filter_map` does not match is
    /// admitted when it matches this. For a filter that lists the rows by id, where a new one cannot be.
    write_map: String,
    join_or: bool,
    comparison: String,
    empty_means: EmptyMeans,
    /// The permission whose holder finds and writes a row where every field the map names is empty.
    empty_permission_id: String,
    /// Whether the filter holds back some kinds of the entity's records only, so does not hold them by organization.
    some_records_only: bool,
    /// Whether a map of the filter read the database when it was evaluated, so its answer is kept ([`maps`]).
    reads: AtomicBool,
    record: EntityValue,
}

/// `EntityFilter.emptyMeans`: a row where every field the filter's map names is empty, for a user the filter holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmptyMeans {
    /// It is outside the filter, unless the map itself admits it.
    Nobody,
    /// All find it. A write of it is outside the filter.
    Shared,
    /// It is outside the filter, but one may be created, for others to take up.
    Intake,
}

impl EmptyMeans {
    fn read(record: &EntityValue) -> Self {
        match text(record, "emptyMeans").as_str() {
            "" => Self::Nobody,
            "shared" => Self::Shared,
            "intake" => Self::Intake,
            other => {
                let id = text(record, "entityFilterId");
                tracing::error!("emptyMeans {other} of filter {id} is neither shared nor intake, and is not used");
                Self::Nobody
            }
        }
    }
}

impl Filter {
    fn read(record: EntityValue) -> Self {
        Self {
            id: text(&record, "entityFilterId"),
            entity_name: text(&record, "entityName"),
            filter_map: text(&record, "filterMap"),
            write_map: text(&record, "writeMap"),
            join_or: text(&record, "joinOr") == "Y",
            comparison: text(&record, "comparisonEnumId"),
            empty_means: EmptyMeans::read(&record),
            empty_permission_id: text(&record, "emptyPermissionId"),
            some_records_only: text(&record, "someRecordsOnly") == "Y",
            reads: AtomicBool::new(false),
            record,
        }
    }
}

/// The filter sets of each `artifactAuthzId`, read once for an authorization generation. A write to a filter table
/// moves the generation, as a write to the other authorization tables does.
#[derive(Default)]
struct FilterSetCache {
    by_authz: Mutex<GenerationSets>,
}

#[derive(Default)]
struct GenerationSets {
    generation: u64,
    sets: HashMap<String, Arc<[FilterSet]>>,
}

/// The filter sets of `authz_id`, from the cache of this factory. Sets read while the generation moved are returned
/// but not kept.
fn filter_sets(authz_id: &str) -> Result<Arc<[FilterSet]>, Error> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| Error::new("no execution context"))?;
    let cache = factory.extension(|_| FilterSetCache::default());
    let loaded_at = generation();
    {
        let guard = moqui_lib::sync::lock(&cache.by_authz);
        if guard.generation == loaded_at {
            if let Some(found) = guard.sets.get(authz_id) {
                return Ok(Arc::clone(found));
            }
        }
    }
    let sets: Arc<[FilterSet]> = read_filter_sets(authz_id)?.into();
    let mut guard = moqui_lib::sync::lock(&cache.by_authz);
    if generation() == loaded_at {
        if guard.generation != loaded_at {
            *guard = GenerationSets {
                generation: loaded_at,
                sets: HashMap::new(),
            };
        }
        guard.sets.insert(authz_id.to_string(), Arc::clone(&sets));
    }
    Ok(sets)
}

fn read_filter_sets(authz_id: &str) -> Result<Vec<FilterSet>, Error> {
    let facade = entity_facade()?;
    let _guard =
        ExecutionContext::with_current(|ctx| ctx.disable_authz()).ok_or_else(|| Error::new("no execution context"))?;
    let authz_filters = facade
        .find("moqui.security.ArtifactAuthzFilter")?
        .eq("artifactAuthzId", Value::string(authz_id))
        .list()?;
    let mut out = Vec::new();
    for authz_filter in authz_filters.values() {
        let set_id = text(authz_filter, "entityFilterSetId");
        let Some(set) = facade
            .find("moqui.security.EntityFilterSet")?
            .eq("entityFilterSetId", Value::string(&set_id))
            .one()?
        else {
            continue;
        };
        let filters: Vec<_> = filter_records(&facade, &set)?
            .into_iter()
            .map(|record| Arc::new(Filter::read(record)))
            .collect();
        let mut by_entity: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, filter) in filters.iter().enumerate() {
            by_entity.entry(filter.entity_name.clone()).or_default().push(at);
        }
        let scope = text(&set, "organizationScope");
        out.push(FilterSet {
            by_entity,
            authz_apply_cond: text(authz_filter, "applyCond"),
            set_apply_cond: text(&set, "applyCond"),
            allow_missing: text(&set, "allowMissingAlias") == "Y",
            by_organization: matches!(scope.as_str(), "Active" | "Member"),
            of_member: scope == "Member",
            filters,
        });
    }
    Ok(out)
}

/// The `EntityFilter` records of `set`, then those of the set it includes (`includeFilterSetId`), and of the one that
/// includes in turn, on the entities no record before them holds. One that is `someRecordsOnly` does not hold its entity,
/// so the included ones count beside it.
fn filter_records(facade: &EntityFacade, set: &EntityValue) -> Result<Vec<EntityValue>, Error> {
    let of_set = |set_id: &str| -> Result<Vec<EntityValue>, Error> {
        let records = facade
            .find("moqui.security.EntityFilter")?
            .eq("entityFilterSetId", Value::string(set_id))
            .list()?;
        Ok(records.into_values())
    };
    let mut set_ids = vec![text(set, "entityFilterSetId")];
    let mut records = of_set(&set_ids[0])?;
    let mut include = text(set, "includeFilterSetId");
    while !include.is_empty() {
        if set_ids.contains(&include) {
            return Err(Error::new(format!("filter set {include} includes itself")));
        }
        let Some(included) = facade
            .find("moqui.security.EntityFilterSet")?
            .eq("entityFilterSetId", Value::string(&include))
            .one()?
        else {
            return Err(Error::new(format!(
                "filter set {} includes {include}, and there is no such set",
                set_ids.join(", ")
            )));
        };
        let named: BTreeSet<String> = records
            .iter()
            .filter(|record| text(record, "someRecordsOnly") != "Y")
            .map(|record| text(record, "entityName"))
            .collect();
        let mut more = of_set(&include)?;
        more.retain(|record| !named.contains(&text(record, "entityName")));
        records.extend(more);
        set_ids.push(include);
        include = text(&included, "includeFilterSetId");
    }
    Ok(records)
}

fn condition_passes(expression: &str) -> Result<bool, Error> {
    if expression.is_empty() {
        return Ok(true);
    }
    crate::script::eval_condition(expression)
}

/// A filter's map as it is evaluated, and how its entries are joined and compared.
struct MapOf<'m> {
    model: &'m Arc<EntityModel>,
    entity_name: &'m str,
    map: &'m BTreeMap<String, Value>,
    join_or: bool,
    comparison: &'m str,
    /// Whether a row where every field the map names is empty is admitted beside those it matches.
    empties: bool,
}

impl<'m> MapOf<'m> {
    fn new(
        model: &'m Arc<EntityModel>,
        filter: &'m Filter,
        map: &'m BTreeMap<String, Value>,
        purpose: Purpose,
    ) -> Result<Self, Error> {
        let mut empties = filter.empty_means == EmptyMeans::Shared && purpose == Purpose::Find;
        if !empties && !filter.empty_permission_id.is_empty() {
            empties = super::has_permission(&filter.empty_permission_id)?;
        }
        Ok(Self {
            model,
            entity_name: &filter.entity_name,
            map,
            join_or: filter.join_or,
            comparison: &filter.comparison,
            empties,
        })
    }

    fn fields(&self) -> BTreeSet<String> {
        let mut fields = BTreeSet::new();
        map_fields(self.map, &mut fields);
        fields
    }

    /// The condition on the rows `relation` says; `None` when the map asks nothing.
    fn condition(
        &self,
        entity: &EntityDefinition,
        relation: Relation<'_>,
        allow_missing: bool,
    ) -> Result<Option<Condition>, moqui_lib::error::Error> {
        let how = (self.join_or, self.comparison);
        let matched = map_conditions(
            self.model,
            entity,
            self.entity_name,
            relation,
            self.map,
            how,
            allow_missing,
        )?;
        if !self.empties || self.fields().is_empty() {
            return Ok(matched);
        }
        let mut empty = Vec::new();
        for field in self.fields() {
            let names = relation.names(entity, self.entity_name, &field);
            if names.is_empty() {
                // a field the find has no name for cannot be seen to be empty
                return Ok(matched);
            }
            empty.extend(names.into_iter().map(Condition::is_null));
        }
        Ok(matched.map(|matched| Condition::or(vec![Condition::and(empty), matched])))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Relation<'a> {
    Direct,
    /// A member of the view, every member of the filter's entity at once.
    Member,
    /// One member of the view, by its entity alias, when the view has several of the filter's entity
    /// ([`conditions_for`]).
    OneMember(&'a str),
    /// One member of the view, by its entity alias and its own columns, whatever aliases the view has.
    Columns(&'a str),
    None,
}

impl Relation<'_> {
    /// What a find of `entity` calls `field` of the filter's entity.
    fn names(self, entity: &EntityDefinition, filter_entity: &str, field: &str) -> Vec<FieldRef> {
        match self {
            Self::Direct => vec![FieldRef::new(field)],
            Self::Member => member_aliases(entity, filter_entity, field, None),
            Self::OneMember(member) => member_aliases(entity, filter_entity, field, Some(member)),
            Self::Columns(member) => vec![FieldRef::aliased(member, field)],
            Self::None => Vec::new(),
        }
    }
}

/// Whether a member of a view is filtered through another (`filter-through`): the named member is a required member of
/// another entity, and a filter of this find (`filtered`) applies to that entity.
fn filtered_through(entity: &EntityDefinition, member: &MemberEntity, filtered: &BTreeSet<&str>) -> bool {
    member
        .filter_through
        .as_deref()
        .and_then(|alias| entity.member(alias))
        .is_some_and(|through| {
            !through.join_optional
                && through.entity_alias != member.entity_alias
                && through.entity_name != member.entity_name
                && filtered.contains(through.entity_name.as_str())
        })
}

fn conditions_for(
    entity: &EntityDefinition,
    map: &MapOf<'_>,
    allow_missing: bool,
    filtered: &BTreeSet<&str>,
) -> Result<Option<Condition>, moqui_lib::error::Error> {
    let filter_entity = map.entity_name;
    let relation = if entity.full_name == filter_entity {
        Relation::Direct
    } else if entity.is_view
        && entity
            .member_entities
            .iter()
            .any(|member| member.entity_name == filter_entity)
    {
        Relation::Member
    } else {
        Relation::None
    };
    if relation == Relation::None {
        return Ok(None);
    }
    if relation == Relation::Member && entity.full_name.starts_with(DOCUMENT_PREFIX) {
        return document_conditions(entity, map);
    }
    // A view with several members of the filter's entity (two parties of an invoice): each member is held to the
    // whole map on its own and the members' conditions are ANDed, so `(a null or a = me) and (b null or b = me)`. Each
    // field expanded to every member's alias inside the map's own joins would make `(a null and b null) or (a = me
    // and b = me)`, and hide a row with one public party and one of the caller's own (SEC-DAT-11).
    if relation == Relation::Member {
        let fields = map.fields();
        let mut members: Vec<&MemberEntity> = Vec::new();
        let mut through = false;
        for member in &entity.member_entities {
            let alias = member.entity_alias.as_str();
            if member.entity_name != filter_entity || members.iter().any(|known| known.entity_alias == alias) {
                continue;
            }
            // a member filtered through another is held to that member's filter instead
            if filtered_through(entity, member, filtered) {
                through = true;
                continue;
            }
            if fields
                .iter()
                .any(|field| !member_aliases(entity, filter_entity, field, Some(alias)).is_empty())
            {
                members.push(member);
            }
        }
        if through && members.is_empty() {
            return Ok(None);
        }
        if !members.is_empty() {
            let mut parts = Vec::new();
            for member in members {
                if let Some(held) = map.condition(entity, Relation::OneMember(&member.entity_alias), allow_missing)? {
                    // a sub-select or an aggregate gives no row to tell a member that is not there by
                    let told = !member.sub_select.is_on() && !names_aggregate(entity, &held);
                    parts.push(if told { or_no_member(member, held) } else { held });
                }
            }
            return Ok(join_conditions(parts, false));
        }
    }
    map.condition(entity, relation, allow_missing)
}

/// Whether `condition` is on an alias of the view that is computed over several rows.
fn names_aggregate(view: &EntityDefinition, condition: &Condition) -> bool {
    let mut found = false;
    condition.visit_fields(&mut |field: &FieldRef| {
        found |= field.entity_alias.is_none()
            && view
                .alias(&field.name)
                .is_some_and(|alias| alias.function.is_some() || alias.aggregates());
    });
    found
}

/// `held` of the rows of `member`, or no row of it where the view may have none.
fn or_no_member(member: &MemberEntity, held: Condition) -> Condition {
    match member.key_map.first().filter(|_| member.join_optional) {
        // a joined row always has a value in the column it is joined by
        Some(key) => {
            let joined_by = key.related.as_deref().unwrap_or(&key.field_name);
            let none = Condition::is_null(FieldRef::aliased(member.entity_alias.as_str(), joined_by));
            Condition::or(vec![none, held])
        }
        None => held,
    }
}

/// The name of a data document's view: `DataDocument.{dataDocumentId}`.
const DOCUMENT_PREFIX: &str = "DataDocument.";

/// A filter on a data document's view: each member of the filter's entity is held to the map by the member's own columns,
/// whether the document has the fields or not (and not by an alias, which may be an aggregate). A record that has none of an
/// optional member's records stays.
fn document_conditions(
    entity: &EntityDefinition,
    map: &MapOf<'_>,
) -> Result<Option<Condition>, moqui_lib::error::Error> {
    let mut parts = Vec::new();
    for member in &entity.member_entities {
        if member.entity_name != map.entity_name {
            continue;
        }
        if let Some(held) = map.condition(entity, Relation::Columns(&member.entity_alias), false)? {
            parts.push(or_no_member(member, held));
        }
    }
    Ok(join_conditions(parts, false))
}

/// The fields a filter map names, in its `_list` maps too, and those a record of its `_exists` names the row by.
fn map_fields(map: &BTreeMap<String, Value>, fields: &mut BTreeSet<String>) {
    for (field, value) in map {
        if field == "_list" {
            if let Value::List(items) = value {
                for item in items {
                    if let Value::Map(entries) = item {
                        let inner: BTreeMap<String, Value> = entries
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect();
                        map_fields(&inner, fields);
                    }
                }
            }
        } else if let ("_on", Value::Map(keys)) = (field.as_str(), value) {
            fields.extend(keys.iter().map(|(key, _)| key.clone()));
        } else if !field.starts_with('_') {
            fields.insert(field.clone());
        }
    }
}

/// The condition of one filter map, as Java's `makeCondition(Map)`: `_comp` is the comparison for this map's fields,
/// `_join` (`or` or `and`) joins them, and `_list` holds more maps, each its own condition in that join. `_exists` names an
/// entity one of whose records names the row ([`naming_record`]), or with `_not` one none of whose records does.
fn map_conditions(
    model: &Arc<EntityModel>,
    entity: &EntityDefinition,
    filter_entity: &str,
    relation: Relation<'_>,
    map: &BTreeMap<String, Value>,
    (join_or, comparison): (bool, &str),
    allow_missing: bool,
) -> Result<Option<Condition>, moqui_lib::error::Error> {
    check_keys(map)?;
    let comparison = match map.get("_comp").map(to_plain_string) {
        Some(operator) => comparison_enum(&operator)?,
        None => comparison.to_string(),
    };
    let join_or = match map.get("_join").map(|join| to_plain_string(join).to_ascii_lowercase()) {
        Some(join) => join == "or",
        None => join_or,
    };
    let mut parts = Vec::new();
    if let Some(Value::List(items)) = map.get("_list") {
        for item in items {
            let Value::Map(entries) = item else {
                continue;
            };
            let inner: BTreeMap<String, Value> = entries
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            if let Some(condition) = map_conditions(
                model,
                entity,
                filter_entity,
                relation,
                &inner,
                (false, ""),
                allow_missing,
            )? {
                parts.push(condition);
            }
        }
    }
    if let Some(name) = map.get("_exists") {
        let named = naming_record(model, entity, filter_entity, relation, map, name, allow_missing)?;
        if matches!(map.get("_not"), Some(Value::Bool(true))) {
            parts.extend(named.into_iter().map(|named| Condition::Not(Box::new(named))));
        } else {
            parts.extend(named);
        }
    }
    for (field, value) in map {
        if field.starts_with('_') {
            continue;
        }
        for name in names_of(entity, filter_entity, relation, field, allow_missing)? {
            parts.push(value_condition(&name, value, &comparison)?);
        }
    }
    Ok(join_conditions(parts, join_or))
}

/// Refuse a map with a key of its own that means nothing, or one without what it goes with: such a map would ask for less
/// than it says.
fn check_keys(map: &BTreeMap<String, Value>) -> Result<(), moqui_lib::error::Error> {
    let wrong = |what: String| Err(moqui_lib::error::Error::new(format!("a filter map {what}")));
    for (key, value) in map.iter().filter(|(key, _)| key.starts_with('_')) {
        match key.as_str() {
            "_comp" | "_join" => {}
            "_list" => match value {
                Value::List(items) if items.iter().all(|item| matches!(item, Value::Map(_))) => {}
                _ => return wrong("has a _list that is no list of maps".to_string()),
            },
            "_exists" => {
                for part in ["_on", "_where"] {
                    if !matches!(map.get(part), Some(Value::Map(_))) {
                        return wrong(format!("has _exists and no map {part} with it"));
                    }
                }
            }
            "_on" | "_where" | "_not" if !map.contains_key("_exists") => {
                return wrong(format!("has {key} and no _exists"));
            }
            "_on" | "_where" => {}
            "_not" if matches!(value, Value::Bool(_)) => {}
            "_not" => return wrong("has a _not that is neither true nor false".to_string()),
            other => return wrong(format!("has the key {other}, which is none it may have")),
        }
    }
    Ok(())
}

/// What a find of `entity` calls `field` of the filter's entity; none when the set allows a view without an alias for it.
fn names_of(
    entity: &EntityDefinition,
    filter_entity: &str,
    relation: Relation<'_>,
    field: &str,
    allow_missing: bool,
) -> Result<Vec<FieldRef>, moqui_lib::error::Error> {
    let names = relation.names(entity, filter_entity, field);
    // a field this member has no alias for, where another member has one, is that member's
    let anothers =
        || matches!(relation, Relation::OneMember(_)) && !member_aliases(entity, filter_entity, field, None).is_empty();
    if names.is_empty() && !anothers() {
        if !allow_missing {
            return Err(moqui_lib::error::Error::new(format!(
                "authorized data filter is missing an alias for {field} on {}",
                entity.full_name
            )));
        }
        note_missing_alias(entity, filter_entity, field);
    }
    Ok(names)
}

/// The condition of a filter map with `_exists`: a record of that entity names the row, by the fields `_on` gives (a field of
/// the row to the record's own), and matches the map `_where`. The rows a person has a part in are held so, by the
/// records of the part, with no list of their ids.
fn naming_record(
    model: &Arc<EntityModel>,
    entity: &EntityDefinition,
    filter_entity: &str,
    relation: Relation<'_>,
    map: &BTreeMap<String, Value>,
    name: &Value,
    allow_missing: bool,
) -> Result<Vec<Condition>, moqui_lib::error::Error> {
    let part = |key: &str| -> BTreeMap<String, Value> {
        let Some(Value::Map(entries)) = map.get(key) else {
            return BTreeMap::new();
        };
        entries
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    let name = to_plain_string(name);
    let naming = model.entity(&name)?;
    let on = part("_on");
    if naming.is_view || on.is_empty() {
        return Err(moqui_lib::error::Error::new(format!(
            "a filter map's _exists names an entity that is no view, and _on the fields its records name the row by: {name}"
        )));
    }
    // what the find calls each field: several names when it reads several records of the filter's entity
    let mut keys = Vec::with_capacity(on.len());
    for (field, related) in &on {
        let names = names_of(entity, filter_entity, relation, field, allow_missing)?;
        if names.is_empty() {
            return Ok(Vec::new());
        }
        keys.push((names, to_plain_string(related)));
    }
    let rows = keys.iter().map(|(names, _)| names.len()).min().unwrap_or(0);
    if keys.iter().any(|(names, _)| names.len() != rows) {
        return Err(moqui_lib::error::Error::new(format!(
            "authorized data filter has more names for one key of {filter_entity} than for another on {}",
            entity.full_name
        )));
    }
    let condition = map_conditions(
        model,
        naming,
        &naming.full_name,
        Relation::Direct,
        &part("_where"),
        (false, ""),
        false,
    )?;
    let condition = single(condition.into_iter().collect());
    let named = (0..rows).map(|row| {
        let keys = keys
            .iter()
            .map(|(names, related)| (names[row].clone(), related.clone()));
        Exists::new(
            Arc::clone(model),
            naming.full_name.as_str(),
            keys.collect(),
            condition.clone(),
        )
        .into()
    });
    Ok(named.collect())
}

/// A filter term an `allowMissingAlias` set left out of a find, because the view has no alias for its field: that find
/// reads the rows the term would have kept out (SEC-DAT-11). Logged as a warning the first time for each view and field,
/// so a view that needs an alias is found, and at debug level after that, so a busy view does not fill the log.
fn note_missing_alias(entity: &EntityDefinition, filter_entity: &str, field: &str) {
    static NOTED: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    let key = format!("{}\u{1}{filter_entity}\u{1}{field}", entity.full_name);
    let first = moqui_lib::sync::lock(NOTED.get_or_init(Mutex::default)).insert(key);
    if first {
        tracing::warn!(
            "A find on {} is not filtered by {field} of {filter_entity}: the view has no alias for it and the filter set \
             allows a missing alias (allowMissingAlias)",
            entity.full_name
        );
    } else {
        tracing::debug!(
            "A find on {} is not filtered by {field} of {filter_entity} (allowMissingAlias)",
            entity.full_name
        );
    }
}

/// The `ENTCO_` id of a `_comp` operator, by symbol or name as Java's `ComparisonOperator` reads them.
fn comparison_enum(operator: &str) -> Result<String, moqui_lib::error::Error> {
    Ok(match operator.trim().to_ascii_lowercase().as_str() {
        "=" | "==" | "equals" => "ENTCO_EQUALS",
        "!=" | "<>" | "not-equals" | "not_equals" => "ENTCO_NOT_EQUALS",
        "<" | "less" | "less-than" => "ENTCO_LESS",
        ">" | "greater" | "greater-than" => "ENTCO_GREATER",
        "<=" | "less-equals" | "less-than-equal-to" => "ENTCO_LESS_EQ",
        ">=" | "greater-equals" | "greater-than-equal-to" => "ENTCO_GREATER_EQ",
        "in" => "ENTCO_IN",
        "not-in" | "not_in" => "ENTCO_NOT_IN",
        "between" => "ENTCO_BETWEEN",
        "not-between" => "ENTCO_NOT_BETWEEN",
        "like" => "ENTCO_LIKE",
        "not-like" | "not_like" => "ENTCO_NOT_LIKE",
        "is-null" => "ENTCO_IS_NULL",
        "is-not-null" => "ENTCO_IS_NOT_NULL",
        other => {
            return Err(moqui_lib::error::Error::new(format!(
                "unknown filter comparison _comp {other}"
            )));
        }
    }
    .to_string())
}

/// View aliases that read `field` of the member entity `member_name`, of the one member with entity alias `only` when
/// it is given. `aliases` already holds what each `alias-all` expands to. An aggregate of the field (a count of a key) is
/// no value of a row to compare, so it is given only where nothing else reads the field: as the alias where a sub-select
/// computes it, and else as the member's own column, so the aggregate is of the records the filter lets through.
fn member_aliases(entity: &EntityDefinition, member_name: &str, field: &str, only: Option<&str>) -> Vec<FieldRef> {
    let (mut names, mut aggregates) = (Vec::new(), Vec::new());
    for alias in &entity.aliases {
        let Some(entity_alias) = alias.entity_alias.as_deref() else {
            continue;
        };
        if only.is_some_and(|only| only != entity_alias) {
            continue;
        }
        let Some(member) = entity.member(entity_alias) else {
            continue;
        };
        if member.entity_name != member_name || alias.field_name() != field {
            continue;
        }
        if alias.function.is_none() && !alias.aggregates() {
            names.push(FieldRef::new(alias.name.as_str()));
        } else if alias.aggregates() && !member.sub_select.is_on() {
            let column = FieldRef::aliased(entity_alias, field);
            if !aggregates.contains(&column) {
                aggregates.push(column);
            }
        } else {
            aggregates.push(FieldRef::new(alias.name.as_str()));
        }
    }
    if names.is_empty() {
        aggregates
    } else {
        names
    }
}

/// One filter entry. With no comparison a list is `IN` and anything else is equality, as Java
/// does; an enum id such as `ENTCO_LESS` picks the operator.
fn value_condition(field: &FieldRef, value: &Value, comparison: &str) -> Result<Condition, moqui_lib::error::Error> {
    let list = |value: &Value| match value {
        Value::List(items) => items.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    };
    let condition = match comparison {
        "" if matches!(value, Value::List(_)) => Condition::is_in(field.clone(), list(value)),
        "" | "ENTCO_EQUALS" if value.is_null() => Condition::is_null(field.clone()),
        "" | "ENTCO_EQUALS" => Condition::equals(field.clone(), value.clone()),
        "ENTCO_NOT_EQUALS" if value.is_null() => Condition::is_not_null(field.clone()),
        "ENTCO_NOT_EQUALS" => Condition::not_equals(field.clone(), value.clone()),
        "ENTCO_LESS" => Condition::less(field.clone(), value.clone()),
        "ENTCO_GREATER" => Condition::greater(field.clone(), value.clone()),
        "ENTCO_LESS_EQ" => Condition::less_equal(field.clone(), value.clone()),
        "ENTCO_GREATER_EQ" => Condition::greater_equal(field.clone(), value.clone()),
        "ENTCO_IN" => Condition::is_in(field.clone(), list(value)),
        "ENTCO_NOT_IN" => Condition::not_in(field.clone(), list(value)),
        "ENTCO_BETWEEN" | "ENTCO_NOT_BETWEEN" => {
            let mut bounds = list(value).into_iter();
            let (Some(low), Some(high)) = (bounds.next(), bounds.next()) else {
                return Err(moqui_lib::error::Error::new(format!(
                    "filter on {} needs a low and a high value for between",
                    field.name
                )));
            };
            let between = Condition::between(field.clone(), low, high);
            if comparison == "ENTCO_NOT_BETWEEN" {
                Condition::negate(between)
            } else {
                between
            }
        }
        "ENTCO_LIKE" => Condition::like(field.clone(), value.clone()),
        "ENTCO_NOT_LIKE" => Condition::not_like(field.clone(), value.clone()),
        "ENTCO_IS_NULL" => Condition::is_null(field.clone()),
        "ENTCO_IS_NOT_NULL" => Condition::is_not_null(field.clone()),
        other => {
            return Err(moqui_lib::error::Error::new(format!(
                "unknown filter comparison {other} on {}",
                field.name
            )));
        }
    };
    Ok(condition)
}

fn join_conditions(parts: Vec<Condition>, join_or: bool) -> Option<Condition> {
    match parts.len() {
        0 => None,
        1 => parts.into_iter().next(),
        _ if join_or => Some(Condition::or(parts)),
        _ => Some(Condition::and(parts)),
    }
}

fn combine(incoming: Option<Condition>, extra: Vec<Condition>) -> Option<Condition> {
    if extra.is_empty() {
        return incoming;
    }
    let filters = single(extra);
    match incoming {
        None => Some(filters),
        Some(condition) => Some(Condition::and(vec![condition, filters])),
    }
}

fn single(mut parts: Vec<Condition>) -> Condition {
    if parts.len() == 1 {
        return parts.remove(0);
    }
    Condition::and(parts)
}

fn false_constraint() -> Condition {
    Condition::is_in("_entityFilter", Vec::new())
}

fn text(row: &EntityValue, field: &str) -> String {
    match row.get(field) {
        Some(Value::String(value)) => value.clone(),
        Some(other) if !other.is_null() => moqui_lib::object::to_plain_string(other),
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
