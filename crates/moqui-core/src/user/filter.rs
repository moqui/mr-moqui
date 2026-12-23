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

//! Entity filters from `ArtifactAuthzFilter` and `EntityFilter`, on finds and on writes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use moqui_db::model::{EntityDefinition, MemberEntity};
use moqui_db::sql::Condition;
use moqui_lib::object::{to_plain_string, Value};

use super::authz::{
    authz_enabled_for, context_entered, denied, entity_decision, generation, record_entity_failure, AuthInfo,
};
use super::login::entity_facade;
use crate::context::{conf_env, Error, ExecutionContext};
use crate::entity::{EntityFacade, EntityValue, FieldMap};
use moqui_entity::hooks::{OutsideWrite, WriteCheck, WriteFilters};

/// Add `EntityFilter` terms when a context is entered and entity authz is on.
///
/// `moqui.*` finds are unchanged. No matching filter returns `condition` as given.
/// A missing view alias with `allowMissingAlias` not `Y` fails closed (`1 = 0`).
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
/// authorized the write's own frame, on top of the stack. `None` when no filter of that record names the entity, which
/// is known without evaluating one, when none applies, or when the conf leaves writes alone. Filters that cannot be
/// computed close the write, as they do a find.
pub(crate) fn write_filter(entity_name: &str) -> Option<WriteFilters> {
    if !entity_filters_apply(entity_name) {
        return None;
    }
    let info = ExecutionContext::with_current(|ec| ec.top_authz_info()).flatten()?;
    if !holds_writes(entity_name, &info) {
        return None;
    }
    let target = Target::Named(entity_name);
    let conditions = with_user_context(|| filter_conditions(&target)).unwrap_or_else(|err| {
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

/// Whether a filter set of the record that decided `info` has a filter on the entity, and writes are held to them. Sets
/// that cannot be read hold the write: [`apply_filters`] then closes it, as it does a find.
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
            if filter_sets(id)?
                .iter()
                .any(|set| set.by_entity.contains_key(&full_name))
            {
                return Ok(true);
            }
        }
        Ok(false)
    });
    named.unwrap_or(true) && WriteMode::current() != WriteMode::Off
}

/// A write of a row outside [`write_filter`]. A row as it is written goes on when the write map of each filter it is
/// outside of admits it ([`Filter::write_map`]). Else the write is refused, as one the user is not authorized for, or only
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
        let admitted = with_user_context(|| admitted_by_write_maps(entity_name, &outside, row));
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
    let asked = asked.into_iter().collect::<Vec<_>>().join(",");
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

/// The ids of the filters in `outside` whose write map admits `row`. A write map that is empty, or that cannot be
/// computed, admits nothing.
fn admitted_by_write_maps(entity_name: &str, outside: &[&(String, Condition)], row: &FieldMap) -> BTreeSet<String> {
    let mut admitted = BTreeSet::new();
    let filters = entity_facade().and_then(|facade| {
        let filters = applicable_filters(&facade, &Target::Named(entity_name))?;
        Ok((facade, filters))
    });
    let (facade, filters) = match filters {
        Ok(found) => found,
        Err(err) => {
            tracing::error!(entity = %entity_name, error = %err, "could not read the write maps of {entity_name}: {err}");
            return admitted;
        }
    };
    for (_, filter) in filters {
        if filter.write_map.is_empty() || !outside.iter().any(|(id, _)| *id == filter.id) {
            continue;
        }
        match write_map_condition(&facade, entity_name, &filter) {
            Ok(Some(condition)) if crate::entity::cache::condition_matches(&condition, row) => {
                admitted.insert(filter.id.clone());
            }
            Ok(_) => {}
            Err(err) => {
                tracing::error!(entity = %entity_name, error = %err, "write map of filter {} failed closed: {err}", filter.id);
            }
        }
    }
    admitted
}

fn write_map_condition(facade: &EntityFacade, entity_name: &str, filter: &Filter) -> Result<Option<Condition>, Error> {
    let map = crate::script::eval_map(&filter.write_map)?;
    let condition = Target::Named(entity_name).with(facade, |entity| {
        map_conditions(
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
        _ => {}
    }
}

fn apply_filters(target: &Target<'_>, condition: Option<Condition>) -> Option<Condition> {
    if !entity_filters_apply(target.name()) {
        return condition;
    }
    match with_user_context(|| filter_conditions(target)) {
        Ok(extra) => combine(condition, extra.into_iter().map(|(_, extra)| extra).collect()),
        Err(err) => {
            log_closed(target, &err);
            combine(condition, vec![false_constraint()])
        }
    }
}

fn log_closed(target: &Target<'_>, err: &Error) {
    // the entity and the reason in the message, which the console log shows without the fields
    tracing::error!(entity = %target.name(), error = %err, "entity filter failed closed on {}: {err}", target.name());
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

/// The condition of each filter that applies to `target` now, with its `entityFilterId`.
fn filter_conditions(target: &Target<'_>) -> Result<Vec<(String, Condition)>, Error> {
    let facade = entity_facade()?;
    let filters = applicable_filters(&facade, target)?;
    // the entities a filter of this find names, for a view member filtered through another member (`filter-through`)
    let filtered: BTreeSet<&str> = filters
        .iter()
        .filter(|(_, filter)| !filter.filter_map.is_empty())
        .map(|(_, filter)| filter.entity_name.as_str())
        .collect();
    let mut extra = Vec::new();
    // A set often gives several members of a view the same map (an order's header, parts and items), and a map may read
    // the database, so each expression runs once for the find.
    let mut maps = HashMap::new();
    for (allow_missing, filter) in &filters {
        if let Some(condition) = one_filter(&facade, target, filter, *allow_missing, &filtered, &mut maps)? {
            extra.push((filter.id.clone(), condition));
        }
    }
    Ok(extra)
}

/// `ec.artifactExecution.getFindFiltersForUser(entityName)`: the `EntityFilter` records that apply to a find on
/// `entity_name` now, each with its `entityFilterSetId`. Empty when authz is off, nothing authorized the current
/// artifact by a record, or the entity is a framework (`moqui.*`) entity.
pub fn find_filters_for_user(entity_name: &str) -> Result<Vec<EntityValue>, Error> {
    if entity_name.starts_with("moqui.") || ExecutionContext::with_current(|ctx| ctx.authz_disabled()).unwrap_or(true) {
        return Ok(Vec::new());
    }
    let facade = entity_facade()?;
    let filters = with_user_context(|| applicable_filters(&facade, &Target::Named(entity_name)))?;
    Ok(filters.into_iter().map(|(_, filter)| filter.record.clone()).collect())
}

/// The filters on `target`, or on a member of it when it is a view, in every filter set the authorizing record names whose
/// apply conditions pass, each with its set's `allowMissingAlias`. The apply conditions of every set are evaluated, so
/// one that fails closes each find of the record.
fn applicable_filters(facade: &EntityFacade, target: &Target<'_>) -> Result<Vec<(bool, Arc<Filter>)>, Error> {
    // The filters come from the record that authorized this find, the frame on top of the stack.
    // A find that was not authorized by a record, or was inherited from no record, has none.
    // In a session narrowed by what the user turned off for agents, the record that authorized the frame without the
    // narrowing gives its filters too (user/withhold.rs): the filters are all applied, so the narrowing only adds to
    // them, and a withheld filtered record never leaves the find to an unfiltered one.
    let Some(info) = ExecutionContext::with_current(|ec| ec.top_authz_info()).flatten() else {
        return Ok(Vec::new());
    };
    let mut applicable = Vec::new();
    for authz_id in authz_ids(&info) {
        for set in filter_sets(authz_id)?.iter() {
            if !condition_passes(&set.authz_apply_cond)? || !condition_passes(&set.set_apply_cond)? {
                continue;
            }
            if set.filters.is_empty() {
                continue;
            }
            let found = target.with(facade, |entity| Ok(set.on(entity)))?;
            applicable.extend(
                found
                    .into_iter()
                    .map(|at| (set.allow_missing, Arc::clone(&set.filters[at]))),
            );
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
    record: EntityValue,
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
        let filters = facade
            .find("moqui.security.EntityFilter")?
            .eq("entityFilterSetId", Value::string(&set_id))
            .list()?;
        let filters: Vec<_> = filters
            .into_values()
            .into_iter()
            .map(|record| Arc::new(Filter::read(record)))
            .collect();
        let mut by_entity: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, filter) in filters.iter().enumerate() {
            by_entity.entry(filter.entity_name.clone()).or_default().push(at);
        }
        out.push(FilterSet {
            by_entity,
            authz_apply_cond: text(authz_filter, "applyCond"),
            set_apply_cond: text(&set, "applyCond"),
            allow_missing: text(&set, "allowMissingAlias") == "Y",
            filters,
        });
    }
    Ok(out)
}

fn condition_passes(expression: &str) -> Result<bool, Error> {
    if expression.is_empty() {
        return Ok(true);
    }
    crate::script::eval_condition(expression)
}

fn one_filter(
    facade: &EntityFacade,
    target: &Target<'_>,
    filter: &Filter,
    allow_missing: bool,
    filtered: &BTreeSet<&str>,
    maps: &mut HashMap<String, BTreeMap<String, Value>>,
) -> Result<Option<Condition>, Error> {
    let expression = &filter.filter_map;
    if filter.entity_name.is_empty() || expression.is_empty() {
        return Ok(None);
    }
    // Only a filter on this entity, or on a member of this view, is here ([`FilterSet::on`]), as in Java: the map of a
    // filter on another entity does not run, and an error in it does not close this find.
    // An error evaluating the map closes the find even with `allowMissingAlias`: as in Java, that setting only
    // excuses a missing alias in the conditions, never a broken filter, which would otherwise stop filtering.
    if !maps.contains_key(expression) {
        let map = crate::script::eval_map(expression)?;
        maps.insert(expression.clone(), map);
    }
    let map = &maps[expression];
    target.with(facade, |entity| {
        conditions_for(
            entity,
            &filter.entity_name,
            map,
            (filter.join_or, &filter.comparison),
            allow_missing,
            filtered,
        )
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Relation<'a> {
    Direct,
    /// A member of the view, every member of the filter's entity at once.
    Member,
    /// One member of the view, by its entity alias, when the view has several of the filter's entity
    /// ([`conditions_for`]).
    OneMember(&'a str),
    None,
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
    filter_entity: &str,
    map: &BTreeMap<String, Value>,
    (join_or, comparison): (bool, &str),
    allow_missing: bool,
    filtered: &BTreeSet<&str>,
) -> Result<Option<Condition>, moqui_lib::error::Error> {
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
    // A view with several members of the filter's entity (two parties of an invoice): each member is held to the
    // whole map on its own and the members' conditions are ANDed, so `(a null or a = me) and (b null or b = me)`. Each
    // field expanded to every member's alias inside the map's own joins would make `(a null and b null) or (a = me
    // and b = me)`, and hide a row with one public party and one of the caller's own (SEC-DAT-11).
    if relation == Relation::Member {
        let mut fields = BTreeSet::new();
        map_fields(map, &mut fields);
        let mut members: Vec<&str> = Vec::new();
        let mut through = false;
        for member in &entity.member_entities {
            let alias = member.entity_alias.as_str();
            if member.entity_name != filter_entity || members.contains(&alias) {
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
                members.push(alias);
            }
        }
        if through && members.is_empty() {
            return Ok(None);
        }
        if members.len() > 1 || through {
            let mut parts = Vec::new();
            for member in members {
                if let Some(condition) = map_conditions(
                    entity,
                    filter_entity,
                    Relation::OneMember(member),
                    map,
                    (join_or, comparison),
                    allow_missing,
                )? {
                    parts.push(condition);
                }
            }
            return Ok(join_conditions(parts, false));
        }
    }
    map_conditions(
        entity,
        filter_entity,
        relation,
        map,
        (join_or, comparison),
        allow_missing,
    )
}

/// The fields a filter map names, in its `_list` maps too.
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
        } else if !field.starts_with('_') {
            fields.insert(field.clone());
        }
    }
}

/// The condition of one filter map, as Java's `makeCondition(Map)`: `_comp` is the comparison for this map's fields,
/// `_join` (`or` or `and`) joins them, and `_list` holds more maps, each its own condition in that join.
fn map_conditions(
    entity: &EntityDefinition,
    filter_entity: &str,
    relation: Relation<'_>,
    map: &BTreeMap<String, Value>,
    (join_or, comparison): (bool, &str),
    allow_missing: bool,
) -> Result<Option<Condition>, moqui_lib::error::Error> {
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
            if let Some(condition) =
                map_conditions(entity, filter_entity, relation, &inner, (false, ""), allow_missing)?
            {
                parts.push(condition);
            }
        }
    }
    for (field, value) in map {
        if field.starts_with('_') {
            continue;
        }
        let names = match relation {
            Relation::Direct => vec![field.clone()],
            Relation::Member => member_aliases(entity, filter_entity, field, None),
            Relation::OneMember(member) => member_aliases(entity, filter_entity, field, Some(member)),
            Relation::None => Vec::new(),
        };
        // a field this member has no alias for, where another member has one, is that member's
        if names.is_empty()
            && matches!(relation, Relation::OneMember(_))
            && !member_aliases(entity, filter_entity, field, None).is_empty()
        {
            continue;
        }
        if names.is_empty() {
            if allow_missing {
                note_missing_alias(entity, filter_entity, field);
                continue;
            }
            return Err(moqui_lib::error::Error::new(format!(
                "authorized data filter is missing an alias for {field} on {}",
                entity.full_name
            )));
        }
        for name in names {
            parts.push(value_condition(&name, value, &comparison)?);
        }
    }
    Ok(join_conditions(parts, join_or))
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
/// it is given. `aliases` already holds what each `alias-all` expands to.
fn member_aliases(entity: &EntityDefinition, member_name: &str, field: &str, only: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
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
        if member.entity_name != member_name {
            continue;
        }
        let source = alias.field.as_deref().unwrap_or(alias.name.as_str());
        if source == field {
            names.push(alias.name.clone());
        }
    }
    names
}

/// One filter entry. With no comparison a list is `IN` and anything else is equality, as Java
/// does; an enum id such as `ENTCO_LESS` picks the operator.
fn value_condition(field: &str, value: &Value, comparison: &str) -> Result<Condition, moqui_lib::error::Error> {
    let list = |value: &Value| match value {
        Value::List(items) => items.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    };
    let condition = match comparison {
        "" if matches!(value, Value::List(_)) => Condition::is_in(field, list(value)),
        "" | "ENTCO_EQUALS" if value.is_null() => Condition::is_null(field),
        "" | "ENTCO_EQUALS" => Condition::equals(field, value.clone()),
        "ENTCO_NOT_EQUALS" if value.is_null() => Condition::is_not_null(field),
        "ENTCO_NOT_EQUALS" => Condition::not_equals(field, value.clone()),
        "ENTCO_LESS" => Condition::less(field, value.clone()),
        "ENTCO_GREATER" => Condition::greater(field, value.clone()),
        "ENTCO_LESS_EQ" => Condition::less_equal(field, value.clone()),
        "ENTCO_GREATER_EQ" => Condition::greater_equal(field, value.clone()),
        "ENTCO_IN" => Condition::is_in(field, list(value)),
        "ENTCO_NOT_IN" => Condition::not_in(field, list(value)),
        "ENTCO_BETWEEN" | "ENTCO_NOT_BETWEEN" => {
            let mut bounds = list(value).into_iter();
            let (Some(low), Some(high)) = (bounds.next(), bounds.next()) else {
                return Err(moqui_lib::error::Error::new(format!(
                    "filter on {field} needs a low and a high value for between"
                )));
            };
            let between = Condition::between(field, low, high);
            if comparison == "ENTCO_NOT_BETWEEN" {
                Condition::negate(between)
            } else {
                between
            }
        }
        "ENTCO_LIKE" => Condition::like(field, value.clone()),
        "ENTCO_NOT_LIKE" => Condition::not_like(field, value.clone()),
        "ENTCO_IS_NULL" => Condition::is_null(field),
        "ENTCO_IS_NOT_NULL" => Condition::is_not_null(field),
        other => {
            return Err(moqui_lib::error::Error::new(format!(
                "unknown filter comparison {other} on {field}"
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
