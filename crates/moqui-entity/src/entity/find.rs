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

//! Entity find. The condition tree is `moqui_db`. A view uses `select_view`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use moqui_db::sql::{
    count_view, count_with, select_nearest, select_view_with, select_with, select_with_head, view_members_read,
    Condition, ConditionValues, LimitOffset, Lock, Nearest, OrderBy, SelectOptions, NEAREST_SCORE,
};
use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, Value};
use moqui_lib::sync::lock;

use super::cache::{self, FindLookup};
use super::exec::{after_statement, query_tx};
use super::facade::EntityFacade;
use super::field_rw;
use super::params::{is_selected, keep_selected, known_names, map_row, selected_columns, view_columns};
use super::sim_view;
use super::value::{EntityArtifact, EntityList, EntityValue};
use super::vector_field::{nearest_settings, query_nearest, NearestInput, NearestQuery, NEAREST_LIMIT, NEAREST_MOST};
use super::watch::{self, rows::RowWatch};
use crate::driver::DbRow;
use crate::transaction::TransactionManager;

mod bulk;

pub use bulk::{Purged, BULK_CHUNK};

/// Java's `ResultSet.TYPE_FORWARD_ONLY`, a find's iterator by default ([`EntityFind::result_set_type`]).
pub const TYPE_FORWARD_ONLY: i32 = 1003;
/// Java's `ResultSet.TYPE_SCROLL_INSENSITIVE`: an iterator that moves back and jumps.
pub const TYPE_SCROLL_INSENSITIVE: i32 = 1004;
/// Java's `ResultSet.TYPE_SCROLL_SENSITIVE`, a find for update's iterator; here as scroll insensitive.
pub const TYPE_SCROLL_SENSITIVE: i32 = 1005;

/// The SQL a find and its clones ran, in their order: it is read after the find was used up too.
#[derive(Clone, Default)]
pub struct QueryTexts(Arc<Mutex<Vec<String>>>);

impl QueryTexts {
    #[must_use]
    pub fn list(&self) -> Vec<String> {
        lock(&self.0).clone()
    }
}

/// A find builder. Methods consume `self` so conditions chain. A clone is the same find, for a count beside a list.
#[derive(Clone)]
pub struct EntityFind {
    pub(super) facade: EntityFacade,
    entity_name: String,
    pub(super) conditions: Vec<Condition>,
    order: Vec<OrderBy>,
    pub(super) limit: Option<i64>,
    pub(super) offset: Option<i64>,
    distinct: bool,
    /// The row lock: the stronger of [`Self::for_update`] and [`Self::for_no_key_update`].
    pub(super) lock: Lock,
    /// Which of the two lock calls are on; both on is refused when the find runs.
    lock_calls: LockCalls,
    skip_locked: bool,
    pub(super) having: Vec<Condition>,
    select_fields: Vec<String>,
    /// Set by `select_form_fields`: order only by a selected field, as a form-list's find does.
    form_order_only: bool,
    /// Set by `require_search_form_parameters`: a find with no search parameter returns nothing.
    pub(super) require_search_parameters: bool,
    /// Set by `search_form_map` when the input made at least one condition.
    pub(super) has_search_parameters: bool,
    /// `disableAuthz`: this find is not checked against the user's authorizations.
    disable_authz: bool,
    /// `useCache`: `None` follows the entity's `cache` attribute.
    pub(super) use_cache: Option<bool>,
    /// Java's scroll-insensitive result set type: the iterator can move back. See [`EntityListIterator`].
    scrollable: bool,
    /// Java's `resultSetType`: [`TYPE_FORWARD_ONLY`] unless set, or [`TYPE_SCROLL_SENSITIVE`] for update.
    result_set_type: i32,
    /// Java's `useClone`: read from a clone datasource of the entity's group when one is open.
    use_clone: bool,
    /// Set by [`Self::stored`]: the rows as the database has them.
    stored: bool,
    /// SQL actually executed by this find; clones retain its diagnostic history.
    query_texts: QueryTexts,
    /// Rows a bulk write reads in one query ([`Self::bulk_chunk`]); `None` is [`BULK_CHUNK`].
    bulk_chunk: Option<i64>,
    /// The conditions Java keeps in its `simpleAndMap`: a field value ([`Self::condition_field`]) or a map entry
    /// ([`Self::condition_from_map`]), by index into `conditions`. A later field value for the same field replaces
    /// one of these; every other condition is ANDed. A find one with the whole primary key leaves out a map's.
    simple: Vec<SimpleSlot>,
    /// Set by [`Self::generic_input`]: the entity of this find came from a request (entity REST, a Service REST entity
    /// resource, a generic tool), so `search_form_map` takes no condition at all on an encrypted field.
    pub(super) generic_input: bool,
    /// Set by [`Self::nearest`]: the find reads the rows nearest to a vector, nearest first.
    nearest: Option<NearestQuery>,
    /// What the maps the conditions were read from have that is no condition.
    pub(super) left_out: LeftOut,
}

/// What the maps a find's conditions were read from have that is no condition of it. A read goes on without them; a bulk
/// update or delete, which would take more rows than its caller meant, refuses (bulk.rs).
#[derive(Clone, Debug, Default)]
pub(super) struct LeftOut {
    /// Names of a caller's map that the entity does not have ([`EntityFind::leave_out_names`]).
    pub(super) names: Vec<String>,
    /// Conditions were read from the context or a search form's input ([`EntityFind::read_input`]).
    pub(super) input: bool,
    /// A json field that input has a value for.
    pub(super) json: Option<String>,
}

/// A condition of a find that Java keeps in its `simpleAndMap` ([`EntityFind::simple`]).
#[derive(Clone, Copy, Debug)]
struct SimpleSlot {
    /// Its index in [`EntityFind::conditions`].
    index: usize,
    /// It came from a map ([`EntityFind::condition_from_map`]), not a field value.
    from_map: bool,
}

/// The lock calls of a find that are on ([`EntityFind::for_update`], [`EntityFind::for_no_key_update`]).
#[derive(Clone, Copy, Debug, Default)]
struct LockCalls {
    update: bool,
    no_key: bool,
}

impl EntityFind {
    pub(crate) fn new(facade: EntityFacade, entity_name: String) -> Self {
        Self {
            facade,
            entity_name,
            conditions: Vec::new(),
            order: Vec::new(),
            limit: None,
            offset: None,
            distinct: false,
            lock: Lock::None,
            lock_calls: LockCalls::default(),
            skip_locked: false,
            having: Vec::new(),
            select_fields: Vec::new(),
            form_order_only: false,
            require_search_parameters: false,
            has_search_parameters: false,
            disable_authz: false,
            use_cache: None,
            scrollable: false,
            result_set_type: TYPE_FORWARD_ONLY,
            use_clone: false,
            stored: false,
            query_texts: QueryTexts::default(),
            bulk_chunk: None,
            simple: Vec::new(),
            generic_input: false,
            nearest: None,
            left_out: LeftOut::default(),
        }
    }

    pub fn query_texts(&self) -> QueryTexts {
        self.query_texts.clone()
    }

    fn record_query(&self, sql: &str) {
        lock(&self.query_texts.0).push(sql.to_string());
    }

    /// Java's `useClone(true)`: read from a clone of the entity's group (`{group}#clone1` and so on) when one is open,
    /// such as a read replica for reports. A find for update stays on the group itself.
    #[must_use]
    pub fn use_clone(mut self, on: bool) -> Self {
        self.use_clone = on;
        self
    }

    /// An iterator that can move back and jump, as Java's `resultSetType(TYPE_SCROLL_INSENSITIVE)`. It keeps the rows
    /// it reads.
    #[must_use]
    pub fn scrollable(mut self, on: bool) -> Self {
        self.scrollable = on;
        self.result_set_type = if on { TYPE_SCROLL_INSENSITIVE } else { TYPE_FORWARD_ONLY };
        self
    }

    /// Java's `resultSetType(type)`: [`TYPE_FORWARD_ONLY`] (the default) reads forward through the cursor holding a
    /// row or two; [`TYPE_SCROLL_INSENSITIVE`] and [`TYPE_SCROLL_SENSITIVE`] move back and jump, keeping the rows read.
    #[must_use]
    pub fn result_set_type(mut self, kind: i32) -> Self {
        self.result_set_type = kind;
        self.scrollable = kind != TYPE_FORWARD_ONLY;
        self
    }

    /// Java's `getResultSetType`.
    pub fn get_result_set_type(&self) -> i32 {
        self.result_set_type
    }

    /// `useCache(flag)`: true reads through the entity cache even for an entity whose `cache` is not `true` (but not one
    /// marked `never`), false reads the database, as Java's `EntityFind.useCache`.
    #[must_use]
    pub fn use_cache(mut self, flag: bool) -> Self {
        self.use_cache = Some(flag);
        self
    }

    /// Read the rows as the database has them: past the entity cache, and past the transaction cache, whose held writes
    /// of the entity are written first. For a path that carries an encrypted field as the text it is stored as
    /// ([`EntityValue::sealed_field`]: a backup, a partner's replica): a transaction-cache frame gives its rows opened, as
    /// it matches and sorts them in memory, and an opened value cannot be told from one that was never sealed. Nor does
    /// the frame keep the rows, so a cursor over a whole table holds none of it in memory. In a sim the rows are the
    /// sim's, each encrypted value sealed again, as the sim's own tables have it.
    #[must_use]
    pub fn stored(mut self) -> Self {
        self.stored = true;
        self.use_cache = Some(false);
        self
    }

    /// Run this find without the authorization check, as Java's `EntityFind.disableAuthz()`.
    #[must_use]
    pub fn disable_authz(mut self) -> Self {
        self.disable_authz = true;
        self
    }

    fn authz_guard(&self) -> Option<crate::hooks::Guard> {
        self.disable_authz
            .then(|| (crate::hooks::get().disable_authz)())
            .flatten()
    }

    /// The conditions added so far, for the tests in moqui-core.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    #[must_use]
    pub fn conditions(&self) -> &[Condition] {
        &self.conditions
    }

    pub fn entity_name(&self) -> &str {
        &self.entity_name
    }

    /// The facade the find reads through.
    pub fn facade(&self) -> &EntityFacade {
        &self.facade
    }

    /// Java's `condition(field, value)`: a second value for the same field replaces the first (and a map's), as Java's
    /// `simpleAndMap` keeps one value per field. A condition object on the field ([`Self::condition`]) is not replaced.
    pub fn eq(self, field: &str, value: Value) -> Self {
        self.condition_field(Condition::equals(field, value))
    }

    /// A full-text search of the field, by the database's `fts-style` (Rust only; scripts use the search facade).
    pub fn full_text(mut self, field: &str, value: Value) -> Self {
        self.conditions.push(Condition::full_text(field, value));
        self
    }

    /// [`Self::eq`] for a comparison already made, such as a script's `condition(field, value)`, whose null value is
    /// `IS NULL`: an equality or `IS NULL` on a plain field replaces the field value or map entry the find already has
    /// for that field. Any other condition is ANDed, as [`Self::condition`].
    pub fn condition_field(mut self, condition: Condition) -> Self {
        let replaced = plain_equality_field(&condition).and_then(|name| {
            self.simple
                .iter_mut()
                .find(|slot| plain_equality_field(&self.conditions[slot.index]) == Some(name))
        });
        match replaced {
            Some(slot) => {
                slot.from_map = false;
                self.conditions[slot.index] = condition;
            }
            None => self.push_simple(condition, false),
        }
        self
    }

    /// A condition object (`condition(EntityCondition)`, an `AND` list unrolled): ANDed with every condition the find
    /// has, as written, and never replaced. Java routes an `EQUALS` object to its `simpleAndMap`, where a later value for
    /// the field replaced it, so `makeCondition([partyId = me, partyId = theirs])` read only `theirs`; here a field
    /// equal to two values finds nothing (found while fixing SEC-BOS-97).
    pub fn condition(mut self, condition: Condition) -> Self {
        push_condition(&mut self.conditions, condition);
        self
    }

    /// One entry of a map such as the context (`condition(context)`, an `entity-find-one` with `auto-field-map`),
    /// which carries whatever the context holds: ANDed as [`Self::condition`], and replaced by a later field value for
    /// its field ([`Self::condition_field`], an `entity-find-one`'s `field-map`). A find one with the whole primary key
    /// leaves such an equality out, as Java's `oneInternal` leaves out every field of its simple map. An equality set on
    /// its own ([`Self::eq`], [`Self::condition`]) stays and filters the row (plans/archive/High-Level-Review.md, lane C
    /// note on `one()`).
    pub fn condition_from_map(mut self, condition: Condition) -> Self {
        self.push_simple(condition, true);
        self
    }

    /// A map given as the find's condition names `names`, which the entity does not have: neither fields nor keys of a
    /// json one. A read goes on without them, as a map may carry more than the conditions. A bulk update or delete
    /// refuses: with a mistyped name it would take every row.
    #[must_use]
    pub fn leave_out_names(mut self, names: impl IntoIterator<Item = String>) -> Self {
        self.left_out.names.extend(names);
        self
    }

    /// The conditions are what the context or a search form's input has for the entity's fields. That holds whatever a
    /// request or a script put there, so a name the entity does not have says nothing; a bulk update or delete refuses
    /// when no condition at all is left to narrow it, or when the input has a value for the json field `json`, which no
    /// condition compares as a whole.
    #[must_use]
    pub fn read_input(mut self, json: Option<String>) -> Self {
        self.left_out.input = true;
        self.left_out.json = self.left_out.json.or(json);
        self
    }

    /// Adds a field value or map entry: a plain equality is kept as a [`SimpleSlot`], anything else ANDed.
    fn push_simple(&mut self, condition: Condition, from_map: bool) {
        if plain_equality_field(&condition).is_some() {
            self.simple.push(SimpleSlot {
                index: self.conditions.len(),
                from_map,
            });
            self.conditions.push(condition);
        } else {
            push_condition(&mut self.conditions, condition);
        }
    }

    /// The entity of this find came from a request, not from the code that runs it: generic entity REST, a Service REST
    /// entity resource, a generic tool's `${aen}`. Its `search_form_map` then takes no condition on an encrypted field,
    /// where a screen's own search form may take an `equals` on one (plans/archive/Security-Review-Medium.md SEC-DAT-01).
    #[must_use]
    pub fn generic_input(mut self, generic: bool) -> Self {
        self.generic_input = generic;
        self
    }

    /// A find that returns nothing unless `search_form_map` made a condition from the input. Java's
    /// `requireSearchFormParameters`: a list screen with no search yet shows no rows.
    pub fn require_search_form_parameters(mut self, require: bool) -> Self {
        self.require_search_parameters = require;
        self
    }

    pub fn order_by(mut self, field: &str, descending: bool) -> Self {
        let entry = if descending {
            OrderBy::desc(field)
        } else {
            OrderBy::asc(field)
        };
        self.order.push(entry);
        self
    }

    /// An order-by entry as Java writes it: `-field`, `^field` for upper case, `field NULLS FIRST`.
    pub fn order_by_text(mut self, text: &str) -> Self {
        self.order.extend(OrderBy::parse(text));
        self
    }

    /// Order by the primary key, ascending, after the orders given before. So a read with no order of its own has the same
    /// rows in the same order each time, whatever index the database reads. A view has no key of its own: no change.
    pub fn order_by_key(mut self) -> Self {
        let (facade, name) = (&self.facade, &self.entity_name);
        let keys: Vec<OrderBy> = facade.with_model(|model| match model.entity(name) {
            Ok(entity) if !entity.is_view => pk_names(entity).map(OrderBy::asc).collect(),
            _ => Vec::new(),
        });
        self.order.extend(keys);
        self
    }

    pub fn order_by_entry(mut self, entry: OrderBy) -> Self {
        self.order.push(entry);
        self
    }

    /// `SELECT DISTINCT`. Not cached and not merged with held or sim rows.
    pub fn distinct(mut self, distinct: bool) -> Self {
        self.distinct = distinct;
        self
    }

    /// Lock the rows read until the transaction ends. The find fails outside a transaction. It
    /// reads from the database, not from the entity cache or the rows a transaction cache holds. `false` clears a lock
    /// this set, not one of [`Self::for_no_key_update`].
    pub fn for_update(self, lock: bool) -> Self {
        self.set_lock(Lock::Update, lock)
    }

    /// As [`Self::for_update`], with Postgres's weaker `FOR NO KEY UPDATE` (on other databases the for-update lock): it
    /// still serializes on the rows, but does not block another transaction's foreign key check on them, so an insert
    /// of a child row does not wait for it (`FOR KEY SHARE`). For a lock whose transaction changes no primary key or
    /// unique key column of the rows, such as an organization's `Party` row that serializes its postings. An MR Moqui
    /// addition. `false` clears a lock this set, not one of [`Self::for_update`].
    pub fn for_no_key_update(self, lock: bool) -> Self {
        self.set_lock(Lock::NoKeyUpdate, lock)
    }

    fn set_lock(mut self, mode: Lock, on: bool) -> Self {
        match mode {
            Lock::Update => self.lock_calls.update = on,
            Lock::NoKeyUpdate => self.lock_calls.no_key = on,
            Lock::None => {}
        }
        // the stronger of the modes that are on, whatever the order of the calls
        let mut lock = Lock::None;
        if self.lock_calls.no_key {
            lock = lock.stronger(Lock::NoKeyUpdate);
        }
        if self.lock_calls.update {
            lock = lock.stronger(Lock::Update);
        }
        self.lock = lock;
        let locking = self.lock.is_locking();
        // as Java's forUpdate: a locking find's iterator is scroll sensitive, else forward only
        self.result_set_type = if locking {
            TYPE_SCROLL_SENSITIVE
        } else {
            TYPE_FORWARD_ONLY
        };
        self.scrollable = locking;
        self
    }

    /// With [`Self::for_update`] or [`Self::for_no_key_update`]: leave out the rows another transaction holds instead of waiting for them, where the
    /// database has `SKIP LOCKED` (Postgres, MySQL 8, Oracle). Elsewhere the lock waits. For a worker claiming rows.
    pub fn skip_locked(mut self, skip: bool) -> Self {
        self.skip_locked = skip;
        self
    }

    /// A condition on an aggregate of a view-entity (`function` aliases). It goes in `HAVING`.
    pub fn having(mut self, condition: Condition) -> Self {
        self.having.push(condition);
        self
    }

    /// Read only these fields. A field the entity does not have is skipped with a warning when the
    /// find runs, as Java's `selectField`. The values returned have just these fields. On a
    /// view-entity only the members those fields read are joined, and with an aggregate alias the
    /// selected fields are the `GROUP BY`. As in Java, `field` may be a comma-separated list, and a
    /// field already selected is not added again.
    pub fn select_field(mut self, field: &str) -> Self {
        for name in field.split(',').map(str::trim).filter(|name| !name.is_empty()) {
            if !self.select_fields.iter().any(|known| known == name) {
                self.select_fields.push(name.to_string());
            }
        }
        self
    }

    /// The fields a form-list shows and hides, for the find of its `entity-find`, as Java's
    /// `FormListRenderInfo.getListObject`: each name that is a field of the entity is selected, and an
    /// order-by field that is not selected is dropped, so a `DISTINCT` or an aggregate view groups by
    /// what the form shows.
    pub fn select_form_fields(mut self, fields: &str) -> Self {
        let names: Vec<String> = self
            .facade
            .with_entity(&self.entity_name, |entity, _, _| {
                Ok(fields
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty() && entity.can_read(name))
                    .map(str::to_string)
                    .collect())
            })
            .unwrap_or_default();
        for name in names {
            if !self.select_fields.contains(&name) {
                self.select_fields.push(name);
            }
        }
        self.form_order_only = true;
        self
    }

    /// The fields [`Self::select_field`] added, in order.
    pub fn selected_fields(&self) -> &[String] {
        &self.select_fields
    }

    /// True when the result depends on more than the conditions, order, and paging, so the entity
    /// cache and the held-row overlay, which key on those alone, must not answer. Java caches a distinct or
    /// select-field find of a cached entity by reading every field, so it answers with whole, non-distinct rows; this
    /// reads the database and returns what was asked for.
    fn bypasses_cache(&self) -> bool {
        self.distinct || self.lock.is_locking() || !self.having.is_empty() || !self.select_fields.is_empty()
    }

    /// What [`Self::bypasses_cache`] looks at, for a find in a transaction-cache frame ([`cache::before_selective_find`]).
    fn selective(&self) -> cache::Selective {
        cache::Selective {
            lock: self.lock.is_locking().then_some(cache::RowLock {
                mode: self.lock,
                skip_locked: self.skip_locked,
            }),
            fields: self.select_fields.clone(),
            aggregate: self.distinct || !self.having.is_empty(),
        }
    }

    pub fn limit(mut self, limit: i64) -> Self {
        self.limit = Some(limit);
        self
    }

    pub fn offset(mut self, offset: i64) -> Self {
        self.offset = Some(offset);
        self
    }

    /// The limit set by `limit` or a paginated `search_form_map`.
    pub fn limit_value(&self) -> Option<i64> {
        self.limit
    }

    /// The offset set by `offset` or a paginated `search_form_map`.
    pub fn offset_value(&self) -> Option<i64> {
        self.offset
    }

    /// The rows found. The find stays as it was, so it can run again, as Java's.
    pub fn list(&self) -> Result<EntityList, Error> {
        self.list_internal("list")
    }

    /// The entity cache's answer to [`Self::list`], or `None` when the find must run: a miss, or anything that could
    /// read the database or run a script (authorization filters that apply, a sim, a transaction cache frame, an
    /// entity defined at run time, a find the cache does not answer). The answer is authorized as `list`'s is.
    pub fn list_from_cache(&self) -> Result<Option<EntityList>, Error> {
        self.cached_list("list")
    }

    /// The entity cache's answer to [`Self::one`], or `None` when the find must run, as [`Self::list_from_cache`].
    pub fn one_from_cache(&self) -> Result<Option<Option<EntityValue>>, Error> {
        // the finds `one` answers without a query, or narrows first, run in full
        if !self.facade.with_model(|model| model.entity(&self.entity_name).is_ok())
            || self.conditions.is_empty()
            || self.has_empty_pk()
            || self.narrows_to_full_pk()
        {
            return Ok(None);
        }
        Ok(self
            .cached_list("one")?
            .map(|list| list.into_values().into_iter().next()))
    }

    /// [`Self::list_from_cache`], the hit authorized as `operation`. The cache is read before the artifact is pushed,
    /// so a miss pushes nothing and counts no hit; the find that runs then does.
    fn cached_list(&self, operation: &str) -> Result<Option<EntityList>, Error> {
        if self.bypasses_cache()
            || self.nearest.is_some()
            || (self.require_search_parameters && !self.has_search_parameters)
            || !self.facade.with_model(|model| model.entity(&self.entity_name).is_ok())
        {
            return Ok(None);
        }
        let _authz = self.authz_guard();
        let wanted = self.wants_list(operation);
        if authorization_filters() && (crate::hooks::get().entity_filters_apply)(&self.entity_name) {
            return Ok(None);
        }
        // with no filter that applies, the combined condition is the find's own, made once and moved into the lookup
        let lookup = self.lookup_unfiltered();
        let list = wanted.and_then(|_| self.held_list(lookup.condition.as_ref()));
        let ground = self.ground(lookup.condition.as_ref(), false);
        let Some(cached) = cache::shared_cache_hit(&self.facade, &lookup)? else {
            if let Some(ground) = ground {
                ground.not_made();
            }
            return Ok(None);
        };
        if let Some(ground) = ground {
            ground.rows(cached.iter().map(EntityValue::fields));
        }
        let _artifact = EntityArtifact::push(&self.facade, &self.entity_name, "view", operation)?;
        // not before it is known that the user may view the entity
        watch::read::show_list(list);
        watch::rows::note_rows(&self.facade, &self.entity_name, cached.iter().map(EntityValue::fields));
        Ok(Some(self.attach_l10n(cached)))
    }

    fn list_internal(&self, operation: &str) -> Result<EntityList, Error> {
        if self.require_search_parameters && !self.has_search_parameters {
            (crate::hooks::get().note_no_search_params)();
            return Ok(EntityList::new(Vec::new()));
        }
        if let Some(nearest) = &self.nearest {
            watch::grounds::lose("a nearest find");
            return self.nearest_internal(nearest, operation).map(|(list, _)| list);
        }
        // The view frame is what authorizes the read, and the filters come from its record.
        let _authz = self.authz_guard();
        let _artifact = EntityArtifact::push(&self.facade, &self.entity_name, "view", operation)?;
        cache::sim_check_find(&self.facade, &self.entity_name)?;
        let wanted = self.wants_list(operation);
        let condition = self.combined();
        watch::read::show_list(wanted.and_then(|_| self.held_list(condition.as_ref())));
        let ground = self.ground(condition.as_ref(), false);
        let list = self.read_list(condition)?;
        if let Some(ground) = ground {
            ground.rows(list.iter().map(EntityValue::fields));
        }
        Ok(list)
    }

    /// The rows that meet `condition`, from a cache or the database.
    fn read_list(&self, condition: Option<Condition>) -> Result<EntityList, Error> {
        let lookup = self.lookup(condition.as_ref());
        if let Some(schema) = self.sim_view_schema(false)? {
            let plan = self.plan(false, condition)?;
            let rows = cache::query_sim(&self.facade, &schema, &plan.sql, &plan.params)?;
            self.record_query(&plan.sql);
            let values = self.rows_to_values(&plan, rows)?;
            return Ok(self.attach_l10n(EntityList::new(values)));
        }
        let bypass = self.bypasses_cache();
        if let Some(cached) = self.before_query(&lookup)? {
            return Ok(self.attach_l10n(cached));
        }
        // As Java: a find on a table that does not exist finds nothing.
        if !self.facade.table_ready(&self.entity_name) {
            return Ok(EntityList::new(Vec::new()));
        }
        self.require_transaction_for_lock()?;
        let fence = self.store_fence(bypass, &lookup);
        let plan = self.plan(false, condition)?;
        let rows = query_tx(&plan.tx, &plan.sql, &plan.params)?;
        self.record_query(&plan.sql);
        after_statement(&self.facade, &plan.tx, false);
        cache::note_db_read(&plan.tx);
        let mut values = self.rows_to_values(&plan, rows)?;
        if let Some(frame) = self.read_frame(&plan.tx) {
            values = values.into_iter().map(|value| value.read_in(frame)).collect();
        }
        let list = EntityList::new(values);
        if self.stored {
            return Ok(self.attach_l10n(list));
        }
        if bypass {
            cache::after_selective_find(&self.facade, &lookup, &self.selective(), &list);
        }
        if let Some(fence) = fence {
            // The rows were read; a cache that cannot hold them only costs the next read.
            if let Err(err) = cache::after_find(&self.facade, &lookup, &fence, &list) {
                tracing::warn!(error = %err, "Could not cache the find of {}", self.entity_name);
            }
        }
        Ok(self.attach_l10n(list))
    }

    /// The rows of a list or iterator find that the entity cache, the transaction cache or a sim answers with no query;
    /// `None` for the database to answer, and always for [`Self::stored`] outside a sim.
    fn before_query(&self, lookup: &FindLookup) -> Result<Option<EntityList>, Error> {
        if self.stored && !cache::sim_session_open() {
            cache::flush_held_of(&self.facade, &self.entity_name)?;
            self.require_transaction_for_lock()?;
            return Ok(None);
        }
        let answered = if self.bypasses_cache() {
            self.require_transaction_for_lock()?;
            cache::before_selective_find(&self.facade, lookup, &self.selective())?
        } else {
            let answered = cache::before_find(&self.facade, lookup)?;
            if let Some(rows) = &answered {
                watch::rows::note_rows(&self.facade, &self.entity_name, rows.iter().map(EntityValue::fields));
            }
            answered
        };
        match answered {
            Some(rows) if self.stored => self.sealed_again(rows).map(Some),
            answered => Ok(answered),
        }
    }

    /// `rows` of a sim, which are opened, with each encrypted value sealed as a write of the row would. One that did not
    /// open stays as it is, so a path that carries ciphertext leaves it out.
    fn sealed_again(&self, rows: EntityList) -> Result<EntityList, Error> {
        let facade = self.facade.clone();
        self.facade.with_entity(&self.entity_name, |entity, _, _| {
            let name: Arc<str> = Arc::from(entity.full_name.as_str());
            let json = super::value::json_fields(entity);
            let mut out = Vec::with_capacity(rows.len());
            for row in rows.into_values() {
                let fields = row.into_fields();
                out.push(match field_rw::seal_stored(&facade, entity, fields.clone()) {
                    Ok(sealed) => {
                        let (stored, sealed) = field_rw::seal_read(&facade, entity, sealed)?;
                        sealed_value(&facade, &name, &json, stored, sealed, &[])
                    }
                    Err(_) => EntityValue::from_fields(Arc::clone(&name), fields).with_json(&json),
                });
            }
            Ok(EntityList::new(out))
        })
    }

    /// The store fence of this find, taken before its query (plans/archive/High-Level-Review.md HL-023); `None` when its result
    /// is not stored in the shared cache: it bypasses the cache, reads a replica ([`Self::use_clone`]), or is not cached.
    fn store_fence(&self, bypass: bool, lookup: &FindLookup) -> Option<cache::StoreFence> {
        if bypass || (self.use_clone && self.facade.reads_clone(&self.entity_name)) {
            return None;
        }
        cache::store_fence(&self.facade, lookup)
    }

    fn refuse_create_only(&self, verb: &str) -> Result<(), Error> {
        self.facade.with_entity(&self.entity_name, |entity, _, _| {
            if entity.create_only {
                return Err(Error::new(format!(
                    "Entity {} is create-only (immutable), cannot be {verb}.",
                    entity.full_name
                )));
            }
            Ok(())
        })
    }

    /// The row found, or `None`. The find stays as it was, so it can run again, as Java's.
    pub fn one(&self) -> Result<Option<EntityValue>, Error> {
        self.one_internal("one")
    }

    pub(crate) fn one_internal(&self, operation: &str) -> Result<Option<EntityValue>, Error> {
        // Java `oneInternal`: a find one with no condition, or with a primary key field set to null or empty, is null
        // without a query.
        if self.conditions.is_empty() || self.has_empty_pk() {
            // Still a `view` of the entity, authorized and counted as a hit.
            let _authz = self.authz_guard();
            let _artifact = EntityArtifact::push(&self.facade, &self.entity_name, "view", operation)?;
            return Ok(None);
        }
        let list = if self.narrows_to_full_pk() {
            let mut narrowed = self.clone();
            narrowed.narrow_to_full_pk();
            narrowed.list_internal(operation)?
        } else {
            self.list_internal(operation)?
        };
        // As Java `oneExtended`: the first row, more than one only traced. A find one with a partial key, such as
        // Mantle's `entity-find-one` of an OrderPart with only the customer in the context, takes the first match.
        if list.len() > 1 {
            tracing::trace!(entity = %self.entity_name, rows = list.len(), "found more than one result for find one");
        }
        Ok(list.into_values().into_iter().next())
    }

    /// A primary key field compared to null or an empty value, as Java's `hasEmptyPk`.
    fn has_empty_pk(&self) -> bool {
        self.facade
            .with_entity(&self.entity_name, |entity, _, _| {
                let is_pk = |name: &str| pk_names(entity).any(|pk| pk == name);
                Ok(self.conditions.iter().any(|condition| match condition {
                    Condition::Equals(field, value) => {
                        field.entity_alias.is_none() && is_pk(&field.name) && moqui_lib::object::is_empty(value)
                    }
                    Condition::IsNull(field) => field.entity_alias.is_none() && is_pk(&field.name),
                    _ => false,
                }))
            })
            .unwrap_or(false)
    }

    /// Java `oneInternal`: a find one whose field equalities hold the full primary key, with more besides (a
    /// `condition(context)` puts every field of the context in, nulls as `IS NULL`), finds by the primary key and
    /// leaves out the equalities on other fields that came from a map ([`Self::condition_from_map`]). Unlike Java, an
    /// equality set on its own stays: a caller that names `reportPending = Y` or an owner beside the key means it, and
    /// so does a second equality on a key field, ANDed as written. Other kinds of condition stay.
    fn narrow_to_full_pk(&mut self) {
        let pk_names: Vec<String> = match self.facade.with_entity(&self.entity_name, |entity, _, _| {
            Ok(pk_names(entity).map(str::to_string).collect())
        }) {
            Ok(names) => names,
            Err(_) => return,
        };
        // the narrowed find keeps no simple slots: their indexes are of the conditions before
        let simple = std::mem::take(&mut self.simple);
        let from_map = |index: usize| simple.iter().any(|slot| slot.index == index && slot.from_map);
        let mut kept: Vec<Condition> = Vec::new();
        for (index, condition) in std::mem::take(&mut self.conditions).into_iter().enumerate() {
            if let Condition::IsNull(field) = &condition {
                if field.entity_alias.is_none() && from_map(index) {
                    continue;
                }
            }
            let left_out = match &condition {
                Condition::Equals(field, _) => from_map(index) && !pk_names.contains(&field.name),
                _ => false,
            };
            if !left_out {
                kept.push(condition);
            }
        }
        self.conditions = kept;
    }

    /// Whether [`Self::narrow_to_full_pk`] changes this find: its field equalities hold the full primary key, with
    /// more besides.
    fn narrows_to_full_pk(&self) -> bool {
        // A null in the map is an `IS NULL` here; Java keeps it in the same simple map as the equalities.
        let equalities = self
            .conditions
            .iter()
            .filter(|condition| matches!(condition, Condition::Equals(..) | Condition::IsNull(..)))
            .count();
        // Most finds have no more equalities than key fields, and leave here without copying the key names.
        self.facade
            .with_entity(&self.entity_name, |entity, _, _| {
                let count = pk_names(entity).count();
                let has_full_pk = count > 0
                    && pk_names(entity).all(|name| self.conditions.iter().any(|condition| equals_on(condition, name)));
                Ok(has_full_pk && equalities > count)
            })
            .unwrap_or(false)
    }

    /// How many rows the find matches. The find stays as it was, as [`Self::list`].
    pub fn count(&self) -> Result<i64, Error> {
        if self.require_search_parameters && !self.has_search_parameters {
            return Ok(0);
        }
        let _authz = self.authz_guard();
        let _artifact = EntityArtifact::push(&self.facade, &self.entity_name, "view", "count")?;
        cache::sim_check_find(&self.facade, &self.entity_name)?;
        if let Some(schema) = self.sim_view_schema(true)? {
            watch::grounds::lose("a view in a simulation");
            let plan = self.plan(true, self.combined())?;
            let rows = cache::query_sim(&self.facade, &schema, &plan.sql, &plan.params)?;
            self.record_query(&plan.sql);
            return count_of(&rows);
        }
        let condition = self.combined();
        let ground = self.ground(condition.as_ref(), true);
        let count = self.read_count(condition)?;
        if let Some(ground) = ground {
            ground.count(count);
        }
        Ok(count)
    }

    /// How many rows meet `condition`, from a cache or the database.
    fn read_count(&self, condition: Option<Condition>) -> Result<i64, Error> {
        if self.blind_checked(condition.as_ref())? {
            return self.count_checked();
        }
        let lookup = self.lookup(condition.as_ref());
        let bypass = self.bypasses_cache();
        // A distinct or having count of rows the frame holds goes to the database once they are written there; any other
        // count, a for-update or select-field one too, counts the rows the overlay gives (plans/archive/TX-Cache.md G1).
        let held_count = if self.distinct || !self.having.is_empty() {
            cache::before_selective_count(&self.facade, &self.entity_name)?;
            None
        } else {
            cache::before_count(&self.facade, &lookup)?
        };
        if let Some(count) = held_count {
            return Ok(count);
        }
        if !self.facade.table_ready(&self.entity_name) {
            return Ok(0);
        }
        let fence = if bypass || (self.use_clone && self.facade.reads_clone(&self.entity_name)) {
            None
        } else {
            cache::store_count_fence(&self.facade, &lookup)
        };
        let plan = self.plan(true, condition)?;
        let rows = query_tx(&plan.tx, &plan.sql, &plan.params)?;
        self.record_query(&plan.sql);
        after_statement(&self.facade, &plan.tx, false);
        cache::note_db_read(&plan.tx);
        let count = count_of(&rows)?;
        if let Some(fence) = fence {
            if let Err(err) = cache::after_count(&self.facade, &lookup, &fence, count) {
                tracing::warn!(error = %err, "Could not cache the count of {}", self.entity_name);
            }
        }
        Ok(count)
    }

    /// Whether `condition` compares a field found by value through its blind index in a way every row must meet, so
    /// a row's decrypted value is checked against it ([`field_rw::BlindCheck`]).
    fn blind_checked(&self, condition: Option<&Condition>) -> Result<bool, Error> {
        if condition.is_none() {
            return Ok(false);
        }
        self.facade.with_entity(&self.entity_name, |entity, _, _| {
            if !field_rw::has_encrypted_name(entity) {
                return Ok(false);
            }
            let (_, checks) = field_rw::encrypt_condition(&self.facade, entity, condition.cloned())?;
            Ok(!checks.is_empty())
        })
    }

    /// A count by a blind index's value counts the rows a list answers, so a row whose decrypted value is not the one
    /// asked for (an index a writer of the database copied from another row) is not counted, as the list leaves it
    /// out (plans/archive/Sealed-Secrets.md §3.2). Such a count reads the rows; a lookup by value finds few. A distinct count
    /// of selected fields is refused, as a distinct find that reads an encrypted field is.
    fn count_checked(&self) -> Result<i64, Error> {
        let mut rows = self.clone();
        rows.limit = None;
        rows.offset = None;
        rows.order.clear();
        if !rows.distinct {
            rows.select_fields.clear();
        }
        let count = rows.list()?.len();
        Ok(i64::try_from(count).unwrap_or(i64::MAX))
    }

    /// A view the sim changed is read from the sim schema, once this copies the member rows the read needs there; see
    /// [`super::sim_view`]. `None` when production answers. The copy starts from production's answer to this find
    /// with every alias, its page widened to hold the rows the sim deleted, as Java's `copyWorkingSet`.
    fn sim_view_schema(&self, for_count: bool) -> Result<Option<String>, Error> {
        let Some(plan) = sim_view::plan_for(&self.facade, &self.entity_name)? else {
            return Ok(None);
        };
        let schema = plan.prepare(&self.facade, || {
            let mut production = self.clone();
            production.select_fields.clear();
            production.form_order_only = false;
            production.use_cache = Some(false);
            let slack = i64::try_from(cache::sim_deleted_count())
                .unwrap_or(i64::MAX)
                .saturating_add(1);
            production.limit = if for_count {
                None
            } else {
                self.limit
                    .map(|limit| limit.saturating_add(self.offset.unwrap_or(0)).saturating_add(slack))
            };
            production.offset = None;
            Ok(production.list()?.into_values())
        })?;
        plan.copy_named(&self.facade, self.combined().as_ref())?;
        Ok(Some(schema))
    }

    /// Open a cursor when this find has no transaction hold and no sim schema.
    ///
    /// A hold or a sim schema is merged in memory. The cursor stays closed, so an open stream is
    /// not asked to mix in rows that are not in the database yet. The cursor lives on the active
    /// transaction's enlisted connection: with no transaction in place the iterator begins one and
    /// commits it when it closes (plans/archive/High-Level-Review.md HL-003). Drop closes it. The iterator
    /// reads only in the transaction it opened in; once that one has ended, or while another is in
    /// place, it fails rather than read or close another transaction's cursor.
    ///
    /// Bounded memory depends on the driver ([`crate::driver::DbConnection::open_stream`]): Postgres
    /// fetches through a cursor and MySQL reads an active result, but the browser's SQLite reads the
    /// whole result when the stream opens, so there an early stop still pays for every row.
    pub fn iterator(self) -> Result<EntityListIterator, Error> {
        if self.require_search_parameters && !self.has_search_parameters {
            return Ok(EntityListIterator::memory(
                self.facade,
                self.entity_name,
                EntityList::new(Vec::new()),
            ));
        }
        cache::sim_check_find(&self.facade, &self.entity_name)?;
        // A view the sim changed is read from the sim schema, into memory.
        if sim_view::plan_for(&self.facade, &self.entity_name)?.is_some() {
            let facade = self.facade.clone();
            let entity_name = self.entity_name.clone();
            return Ok(EntityListIterator::memory(facade, entity_name, self.list()?));
        }
        let _authz = self.authz_guard();
        let _artifact = EntityArtifact::push(&self.facade, &self.entity_name, "view", "iterator")?;
        watch::grounds::lose("an iterator");
        let wanted = self.wants_list("list");
        let condition = self.combined();
        watch::read::show_list(wanted.and_then(|_| self.held_list(condition.as_ref())));
        let lookup = self.lookup(condition.as_ref());
        if let Some(cached) = self.before_query(&lookup)? {
            return Ok(EntityListIterator::memory(self.facade, self.entity_name, cached));
        }
        if !self.facade.table_ready(&self.entity_name) {
            return Ok(EntityListIterator::memory(
                self.facade,
                self.entity_name,
                EntityList::new(Vec::new()),
            ));
        }
        self.require_transaction_for_lock()?;
        let plan = self.plan(false, condition)?;
        // A stream opened on a connection borrowed for one call would go back to the pool open, and the next read
        // would borrow another: begin a transaction that holds the connection until the iterator closes.
        let scope = if plan.tx.in_transaction() {
            None
        } else {
            Some(plan.tx.scope(None)?)
        };
        plan.tx
            .with_own_connection(|conn| conn.open_stream(&plan.sql, &plan.params))?;
        self.record_query(&plan.sql);
        after_statement(&self.facade, &plan.tx, false);
        cache::note_db_read(&plan.tx);
        let token = plan.tx.frame_token();
        let read_frame = self.read_frame(&plan.tx);
        Ok(EntityListIterator::stream(
            self.facade,
            self.entity_name,
            plan.columns,
            (plan.hidden, plan.checks, plan.watch),
            StreamTx {
                tx: plan.tx,
                token,
                read_frame,
                scope,
            },
            self.scrollable,
        ))
    }

    fn require_transaction_for_lock(&self) -> Result<(), Error> {
        // XML Actions refuse both literal attributes; this catches both set by expressions or by code
        if self.lock_calls.update && self.lock_calls.no_key {
            return Err(Error::new(format!(
                "find of {} cannot be both for update and for no key update",
                self.entity_name
            )));
        }
        if self.lock.is_locking() && !self.facade.transactions_for(&self.entity_name)?.in_transaction() {
            return Err(Error::new(format!(
                "find of {} for update needs a transaction in place",
                self.entity_name
            )));
        }
        Ok(())
    }

    fn lookup(&self, condition: Option<&Condition>) -> FindLookup {
        FindLookup {
            filtered: !self.is_unfiltered(condition),
            entity_name: self.entity_name.clone(),
            use_cache: self.use_cache,
            condition: condition.cloned(),
            order: self.order.clone(),
            limit: self.limit,
            offset: self.offset,
        }
    }

    /// [`Self::lookup`] of [`Self::unfiltered`], which it makes and keeps instead of a second copy.
    fn lookup_unfiltered(&self) -> FindLookup {
        FindLookup {
            filtered: false,
            entity_name: self.entity_name.clone(),
            use_cache: self.use_cache,
            condition: self.unfiltered(),
            order: self.order.clone(),
            limit: self.limit,
            offset: self.offset,
        }
    }

    /// Whether `condition` is [`Self::unfiltered`], compared without making that.
    fn is_unfiltered(&self, condition: Option<&Condition>) -> bool {
        match (self.conditions.as_slice(), condition) {
            ([], None) => true,
            ([only], Some(condition)) => only == condition,
            (all, Some(Condition::And(list))) if all.len() > 1 => all == list.as_slice(),
            _ => false,
        }
    }

    /// The find's own conditions, before the user's authorization filters.
    fn unfiltered(&self) -> Option<Condition> {
        match self.conditions.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            all => Some(Condition::and(all.to_vec())),
        }
    }

    fn combined(&self) -> Option<Condition> {
        let condition = self.unfiltered();
        if !authorization_filters() {
            return condition;
        }
        (crate::hooks::get().entity_filters)(&self.entity_name, condition)
    }

    /// Whether this find's list is one to hold for the page of a tab (docs/logic/Entity-Watch.md), asked before the user's
    /// entity filter is made.
    fn wants_list(&self, operation: &str) -> Option<()> {
        let is_list = operation == "list" && self.nearest.is_none();
        let is_real = is_list && watch::read::on() && !watch::note::in_sim(&self.entity_name);
        let wanted = is_real && watch::read::wants_lists(&self.facade, &self.entity_name);
        wanted.then(watch::grounds::begin_filter)
    }

    /// Hold this find's list, before its query. `condition` is the one it runs with, the user's entity filter in it.
    fn held_list(&self, condition: Option<&Condition>) -> Option<watch::read::HeldList> {
        watch::read::list(&self.facade, self.listed(condition))
    }

    fn listed(&self, condition: Option<&Condition>) -> watch::read::Listed<'_> {
        let (own, filter) = split_filter(self.unfiltered(), condition);
        let named = self.order.iter().map(|order| &order.field);
        let order = named.filter(|field| field.expr.is_none() && field.entity_alias.is_none());
        let (is_of_groups, members) = self.of_view(condition).unwrap_or_default();
        let is_distinct = self.distinct || !self.having.is_empty() || is_of_groups;
        watch::read::Listed {
            name: &self.entity_name,
            own,
            filter,
            order: order.map(|field| field.name.as_str()).collect(),
            distinct: is_distinct.then(|| self.shown_fields()),
            members,
            // the snapshot of a transaction is behind too
            behind: self.reads_replica() || self.facade.snapshot_frame(&self.entity_name),
        }
    }

    /// The fields that the rows go by when equal ones are one: those selected, with none all, and those that groups are left out
    /// by.
    fn shown_fields(&self) -> Vec<String> {
        let mut names = self.select_fields.clone();
        if !names.is_empty() {
            for having in &self.having {
                having.visit_fields(&mut |field| names.push(field.name.clone()));
            }
        }
        names
    }

    /// Whether the rows of the find's view stand for groups, and the members it joins with `condition` as its whole one. None for
    /// what is no view, and for a find that fails.
    fn of_view(&self, condition: Option<&Condition>) -> Option<(bool, Option<BTreeSet<String>>)> {
        let of_view = self.facade.with_entity(&self.entity_name, |entity, dialect, model| {
            if !entity.is_view {
                return Ok(None);
            }
            let options = SelectOptions {
                distinct: self.distinct,
                having: (!self.having.is_empty()).then(|| Condition::And(self.having.clone())),
                fields: self
                    .select_fields
                    .iter()
                    .filter(|name| entity.can_read(name))
                    .cloned()
                    .collect(),
                ..SelectOptions::default()
            };
            let is_there = |entry: &&OrderBy| entry.field.entity_alias.is_some() || entity.can_read(&entry.field.name);
            let order: Vec<OrderBy> = self.order.iter().filter(is_there).cloned().collect();
            let members = view_members_read(entity, model, dialect, &FindValues, condition, &order, &options)?;
            Ok(Some((watch::groups(entity), Some(members.into_iter().collect()))))
        });
        of_view.ok().flatten()
    }

    fn reads_replica(&self) -> bool {
        let replica = self.use_clone && !self.lock.is_locking() && !watch::read::reads_primary();
        replica && self.facade.reads_clone(&self.entity_name)
    }

    /// Hold this find before its query, when the map of an entity filter makes it: the page rests on what it answers. `counts`
    /// is whether it counts the rows only.
    fn ground(&self, condition: Option<&Condition>, counts: bool) -> Option<watch::grounds::Asked> {
        if !watch::grounds::making() {
            return None;
        }
        if self.stored || !self.having.is_empty() {
            watch::grounds::lose("a find of stored values or with having");
            return None;
        }
        let again = watch::grounds::Again {
            selected: self.select_fields.clone(),
            order: self.order.clone(),
            limit: self.limit,
            offset: self.offset,
            distinct: self.distinct,
            counts,
        };
        watch::read::ground(&self.facade, self.listed(condition), again)
    }

    /// The transaction frame a query on `tx` reads in, for the values it gives, while pages are watched and from the database
    /// that is written.
    fn read_frame(&self, tx: &TransactionManager) -> Option<u64> {
        if !self.facade.watches().noting() || self.reads_replica() {
            return None;
        }
        tx.frame_token()
    }

    /// Read the rows nearest to a vector of the entity's `type="vector"` field `field` (docs/data/Vector-Search.md),
    /// nearest first, among the rows the find's conditions and the user's entity filters leave. [`Self::list`] then
    /// returns them in that order and [`Self::nearest_list`] returns them with their scores. Such a find reads its
    /// own entity's table: it is not for a view-entity, and it takes no order, offset, distinct, having or row lock,
    /// and is read as a list only (no count, iterator or one). It is never cached.
    #[must_use]
    pub fn nearest(mut self, query: NearestQuery) -> Self {
        self.nearest = Some(query);
        self
    }

    /// The nearest part of the find, when it has one.
    pub fn nearest_query(&self) -> Option<&NearestQuery> {
        self.nearest.as_ref()
    }

    /// The rows of a [`Self::nearest`] find with the score of each (its cosine similarity to the query: 1 for the
    /// same direction, 0 for none in common), in the same order.
    ///
    /// # Errors
    ///
    /// Returns an error when the find has no nearest part, when the vector field is not available (the message says
    /// why: no pgvector, another database, no such profile), and the errors of a list find.
    pub fn nearest_list(&self) -> Result<(EntityList, Vec<f64>), Error> {
        let Some(nearest) = &self.nearest else {
            return Err(Error::new(format!(
                "the find of {} has no nearest part; call nearest first",
                self.entity_name
            )));
        };
        if self.require_search_parameters && !self.has_search_parameters {
            (crate::hooks::get().note_no_search_params)();
            return Ok((EntityList::new(Vec::new()), Vec::new()));
        }
        self.nearest_internal(nearest, "list")
    }

    fn nearest_internal(&self, nearest: &NearestQuery, operation: &str) -> Result<(EntityList, Vec<f64>), Error> {
        let refused = if self.distinct {
            Some("distinct")
        } else if !self.having.is_empty() {
            Some("a having condition")
        } else if self.lock.is_locking() {
            Some("a row lock")
        } else if self.offset.is_some_and(|offset| offset > 0) {
            Some("an offset")
        } else if !self.order.is_empty() {
            Some("an order; its rows come nearest first")
        } else {
            None
        };
        if let Some(refused) = refused {
            return Err(Error::new(format!(
                "a nearest find of {} cannot have {refused}",
                self.entity_name
            )));
        }
        // The view frame is what authorizes the read, and the filters come from its record.
        let _authz = self.authz_guard();
        let _artifact = EntityArtifact::push(&self.facade, &self.entity_name, "view", operation)?;
        watch::read::not_followed(&self.facade, &self.entity_name);
        cache::sim_check_find(&self.facade, &self.entity_name)?;
        if self.facade.sim_active() {
            return Err(Error::new(format!(
                "a nearest find of {} cannot run in a simulation",
                self.entity_name
            )));
        }
        let target = self.facade.vector_target(&self.entity_name, &nearest.field)?;
        if !self.facade.table_ready(&self.entity_name) {
            return Ok((EntityList::new(Vec::new()), Vec::new()));
        }
        let vector = match &nearest.input {
            NearestInput::Vector(vector) => {
                target.check_length(vector)?;
                vector.clone()
            }
            NearestInput::Text(text) if text.trim().is_empty() => {
                return Ok((EntityList::new(Vec::new()), Vec::new()));
            }
            NearestInput::Text(text) => target.embed_query(text)?,
        };
        let literal = super::vector::vector_literal(&vector);
        let vector_type = target.profile.column_type();
        // a framework-filled field compares only the rows embedded by the model in use now
        let stamp = target.field.framework_filled().then(|| target.stamp()).flatten();
        let limit = nearest
            .limit
            .or_else(|| self.limit.and_then(|limit| usize::try_from(limit).ok()))
            .unwrap_or(NEAREST_LIMIT)
            .clamp(1, NEAREST_MOST);
        let condition = self.combined();
        cache::flush_held_parents(&self.facade, condition.as_ref())?;
        let plan = self
            .facade
            .with_read_group(&self.entity_name, false, |entity, dialect, model, tx| {
                let (condition, checks) = field_rw::encrypt_condition(&self.facade, entity, condition.clone())?;
                let select_fields = known_names(entity, &self.select_fields);
                // as a list find: a field a blind check compares, and the key an encrypted field is bound to
                let mut hidden: Vec<String> = Vec::new();
                if !select_fields.is_empty() {
                    for check in &checks {
                        if !select_fields.contains(&check.name) && !hidden.contains(&check.name) {
                            hidden.push(check.name.clone());
                        }
                    }
                    let with_checked: Vec<String> = select_fields.iter().chain(hidden.iter()).cloned().collect();
                    hidden.extend(field_rw::key_names_for(entity, &with_checked));
                }
                let all: Vec<String> = select_fields.iter().chain(hidden.iter()).cloned().collect();
                let (fields, columns) = selected_columns(entity, model, &all)?;
                let statement = select_nearest(
                    entity,
                    dialect,
                    &fields,
                    condition.as_ref(),
                    &Nearest {
                        field: &target.field,
                        vector_type: &vector_type,
                        literal: &literal,
                        stamp: stamp.as_deref(),
                        min_score: nearest.min_score,
                        limit,
                    },
                )?;
                Ok(ReadPlan {
                    sql: statement.sql,
                    params: statement.params,
                    columns: columns.into(),
                    hidden,
                    checks,
                    tx: tx.clone(),
                    watch: RowWatch::of(&self.facade, &self.entity_name),
                })
            })?;
        let settings = nearest_settings(target.version, limit);
        let mut rows = query_nearest(&plan.tx, &plan.sql, &plan.params, &settings)?;
        self.record_query(&plan.sql);
        after_statement(&self.facade, &plan.tx, false);
        cache::note_db_read(&plan.tx);
        // the score is no field of the entity: taken out of each row before the row becomes a value
        let mut scores = Vec::with_capacity(rows.len());
        for row in &mut rows {
            let score = match row.columns.iter().position(|(name, _)| name.as_ref() == NEAREST_SCORE) {
                Some(at) => {
                    let (_, value) = row.columns.remove(at);
                    moqui_lib::object::to_plain_string(&value).parse::<f64>().unwrap_or(0.0)
                }
                None => 0.0,
            };
            scores.push(score);
        }
        // a row a blind check drops would shift the scores, so each row is converted with its score beside it
        let mut values = Vec::with_capacity(rows.len());
        let mut kept = Vec::with_capacity(rows.len());
        for (row, score) in rows.into_iter().zip(scores) {
            if let Some(value) = self.rows_to_values(&plan, vec![row])?.pop() {
                values.push(value);
                kept.push(score);
            }
        }
        Ok((self.attach_l10n(EntityList::new(values)), kept))
    }

    /// `condition` is [`Self::combined`], which the caller has made already.
    fn plan(&self, count_only: bool, condition: Option<Condition>) -> Result<ReadPlan, Error> {
        if self.nearest.is_some() {
            return Err(Error::new(format!(
                "a nearest find of {} is read as a list: it has no count, one or iterator",
                self.entity_name
            )));
        }
        let page = LimitOffset {
            limit: self.limit,
            offset: self.offset,
        };
        let having = match self.having.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            all => Some(Condition::and(all.to_vec())),
        };
        let use_clone = self.use_clone && !self.lock.is_locking() && !watch::read::reads_primary();
        if use_clone && self.facade.reads_clone(&self.entity_name) {
            watch::read::from_replica();
        }
        let mut row_watch = if count_only {
            None
        } else {
            RowWatch::of(&self.facade, &self.entity_name)
        };
        // In a transaction-cache frame, a view, and a distinct or having find of an entity the frame holds rows of, read
        // the frame's held rows through shadowed tables (or have them written first).
        let aggregate = (self.distinct || !self.having.is_empty()) && !self.lock.is_locking();
        let shadows = cache::read_shadows(&self.facade, &self.entity_name, condition.as_ref(), aggregate)?;
        self.facade
            .with_read_group(&self.entity_name, use_clone, |entity, dialect, model, tx| {
                let (condition, checks) = field_rw::encrypt_condition(&self.facade, entity, condition.clone())?;
                // an encrypted field has a random nonce, so an order or a group by it means nothing (§3.2)
                if let Some(entry) = self.order.iter().find(|entry| {
                    entry.field.entity_alias.is_none() && field_rw::is_encrypted_name(entity, &entry.field.name)
                }) {
                    return Err(Error::new(format!(
                        "field {} of {} is encrypted, and a find cannot order by it (plans/archive/Sealed-Secrets.md §3.2)",
                        entry.field.name, entity.full_name
                    )));
                }
                let select_fields = known_names(entity, &self.select_fields);
                // An encrypted field selected is read with the primary key its v2 value is bound to, which the find
                // drops again after the decrypt (plans/archive/Sealed-Secrets.md §3.2). A distinct or aggregate find would
                // count rows apart by that key, so it cannot read an encrypted field.
                // A field a blind check compares on the row is read too, when the find selects fields without it.
                let mut checked: Vec<String> = Vec::new();
                if !count_only && !select_fields.is_empty() {
                    for check in &checks {
                        if !select_fields.contains(&check.name) && !checked.contains(&check.name) {
                            checked.push(check.name.clone());
                        }
                    }
                }
                let hidden = if count_only {
                    Vec::new()
                } else {
                    let with_checked: Vec<String> = select_fields.iter().chain(checked.iter()).cloned().collect();
                    checked
                        .iter()
                        .cloned()
                        .chain(field_rw::key_names_for(entity, &with_checked))
                        .collect::<Vec<_>>()
                };
                let reads_encrypted = !hidden.is_empty()
                    || (select_fields.is_empty() && field_rw::has_encrypted_name(entity));
                if reads_encrypted && (self.distinct || having.is_some() || has_aggregate(entity)) {
                    return Err(Error::new(format!(
                        "a distinct or aggregate find of {} cannot read an encrypted field (plans/archive/Sealed-Secrets.md §3.2): \
                         select the fields it groups by",
                        entity.full_name
                    )));
                }
                let select_fields: Vec<String> = select_fields.into_iter().chain(hidden.iter().cloned()).collect();
                let mut options = SelectOptions {
                    distinct: self.distinct,
                    lock: self.lock,
                    skip_locked: self.skip_locked,
                    having: having.clone(),
                    fields: select_fields.clone(),
                    shadows: shadows.clone(),
                };
                // Java's `orderBy` skips a name that is not a field of the entity, such as a default
                // order a screen names for a column its entity does not have.
                let mut order: Vec<OrderBy> = Vec::with_capacity(self.order.len());
                for entry in &self.order {
                    if (entry.field.entity_alias.is_some() || entity.can_read(&entry.field.name))
                        && (!self.form_order_only || is_selected(entity, &select_fields, &entry.field.name)?)
                    {
                        order.push(entry.clone());
                    }
                }
                // The keys of the records the rows show, for the tab that shows them (docs/logic/Entity-Watch.md), dropped as the
                // key of an encrypted field is. After the order, which goes by the fields the find itself selects.
                let (mut select_fields, mut hidden) = (select_fields, hidden);
                if let Some(watch) = row_watch.as_mut().filter(|_| !select_fields.is_empty()) {
                    let add = !self.distinct && having.is_none() && !has_aggregate(entity);
                    let more = watch.more_fields(entity, &select_fields, add, || {
                        view_members_read(entity, model, dialect, &FindValues, condition.as_ref(), &order, &options)
                    })?;
                    select_fields.extend(more.iter().cloned());
                    hidden.extend(more);
                    options.fields.clone_from(&select_fields);
                }
                let (statement, columns) = if entity.is_view {
                    let statement = if count_only {
                        count_view(entity, model, dialect, &FindValues, condition.as_ref(), &options)?
                    } else {
                        select_view_with(
                            entity,
                            model,
                            dialect,
                            &FindValues,
                            condition.as_ref(),
                            &order,
                            page,
                            &options,
                        )?
                    };
                    let columns = if count_only {
                        Vec::new()
                    } else {
                        let mut columns = view_columns(entity);
                        keep_selected(entity, &select_fields, &mut columns)?;
                        columns
                    };
                    (statement, columns)
                } else if count_only {
                    (count_with(entity, dialect, condition.as_ref(), &options)?, Vec::new())
                } else if select_fields.is_empty() && !options.distinct {
                    // Every field: the columns and the select list are the entity's, rendered once.
                    let shape = super::sql_cache::read_shape(&self.facade, entity, dialect)?;
                    let statement = match lone_pk_equals(entity, condition.as_ref(), &order, page, &options) {
                        Some(pk) => moqui_db::sql::Statement {
                            sql: shape
                                .select_pk(|| {
                                    let head = &shape.head;
                                    Ok(select_with_head(
                                        head,
                                        entity,
                                        dialect,
                                        condition.as_ref(),
                                        &order,
                                        page,
                                        &options,
                                    )?
                                    .sql)
                                })?
                                .to_string(),
                            params: vec![pk],
                        },
                        None => {
                            select_with_head(&shape.head, entity, dialect, condition.as_ref(), &order, page, &options)?
                        }
                    };
                    return Ok(ReadPlan {
                        sql: statement.sql,
                        params: statement.params,
                        columns: Arc::clone(&shape.columns),
                        hidden: Vec::new(),
                        checks,
                        tx: tx.clone(),
                        watch: row_watch.take(),
                    });
                } else {
                    let (fields, columns) = selected_columns(entity, model, &select_fields)?;
                    let statement = select_with(entity, dialect, &fields, condition.as_ref(), &order, page, &options)?;
                    (statement, columns)
                };
                Ok(ReadPlan {
                    sql: statement.sql,
                    params: statement.params,
                    columns: columns.into(),
                    hidden,
                    checks,
                    tx: tx.clone(),
                    watch: row_watch.take(),
                })
            })
    }

    fn rows_to_values(&self, plan: &ReadPlan, rows: Vec<DbRow>) -> Result<Vec<EntityValue>, Error> {
        let facade = self.facade.clone();
        self.facade.with_entity(&self.entity_name, |entity, _, _| {
            let mut values = Vec::with_capacity(rows.len());
            let name: Arc<str> = Arc::from(entity.full_name.as_str());
            let json = super::value::json_fields(entity);
            let mut watch = plan.watch.clone();
            for row in rows {
                let mapped = map_row(&plan.columns, row);
                if let Some(watch) = &mut watch {
                    watch.note(&mapped);
                }
                // a `v2` value stays as stored until its field is read (plans/archive/Sealed-Secrets.md §3.5)
                let (stored, sealed) = field_rw::seal_read(&facade, entity, mapped)?;
                if !plan
                    .checks
                    .iter()
                    .all(|check| check.holds_sealed(&facade, &entity.full_name, &stored, &sealed))
                {
                    blind_mismatch(entity);
                    continue;
                }
                values.push(sealed_value(&facade, &name, &json, stored, sealed, &plan.hidden));
            }
            Ok(values)
        })
    }

    /// Each value reads its localized fields in the locale of the time it is read. The list cache keeps the stored row.
    fn attach_l10n(&self, list: EntityList) -> EntityList {
        let Some(targets) = find_l10n(&self.facade, &self.entity_name) else {
            return list;
        };
        EntityList::new(
            list.into_values()
                .into_iter()
                .map(|value| value.with_l10n(Some(&targets)))
                .collect(),
        )
    }
}

/// An equality of the plain field `name` to a value that is not empty.
fn equals_on(condition: &Condition, name: &str) -> bool {
    match condition {
        Condition::Equals(field, value) => {
            field.entity_alias.is_none() && field.name == name && !moqui_lib::object::is_empty(value)
        }
        _ => false,
    }
}

/// The field of an equality or `IS NULL` on a plain field (no member alias or expression).
fn plain_equality_field(condition: &Condition) -> Option<&str> {
    match condition {
        Condition::Equals(field, _) | Condition::IsNull(field)
            if field.entity_alias.is_none() && field.expr.is_none() =>
        {
            Some(field.name.as_str())
        }
        _ => None,
    }
}

/// ANDs `condition` after the others, as written; an `AND` list is unrolled. Nothing is replaced: only
/// [`EntityFind::condition_field`] replaces, and only a field value or map entry.
pub(super) fn push_condition(conditions: &mut Vec<Condition>, condition: Condition) {
    match condition {
        Condition::And(list) => {
            for item in list {
                push_condition(conditions, item);
            }
        }
        other => conditions.push(other),
    }
}

/// What a view's `entity-condition` and SQL expressions read: the time now, `${}` expansion in
/// the script runtime, and conversion of definition text, a timestamp in the session time zone as Java's
/// `convertFieldString` reads an `econdition` value.
pub(crate) struct FindValues;

impl ConditionValues for FindValues {
    /// Java's `ec.user.nowTimestamp`, so a date filter follows the effective time.
    fn now(&self) -> Value {
        basic_convert(&Value::I64(crate::hooks::now_effective_millis()), "Timestamp").value
    }

    fn expand(&self, text: &str) -> Result<String, Error> {
        crate::hooks::expand(text).map_err(|err| Error::new(err.message()))
    }

    fn convert(&self, text: &str, java_type: &str) -> Result<Value, Error> {
        if text.is_empty() || text == "null" {
            return Ok(Value::Null);
        }
        Ok(crate::hooks::basic_convert(&Value::string(text), java_type).value)
    }
}

/// The localized fields of `entity_name`, built once per entity and then shared. A raw read sees the stored values
/// and does not fill the cache.
fn find_l10n(facade: &EntityFacade, entity_name: &str) -> Option<Arc<field_rw::L10nTargets>> {
    if field_rw::raw_read() {
        return None;
    }
    // Read before the definition, so a view built again meanwhile is not kept under the older count.
    let generation = super::derived::generation(facade);
    let known = facade.with_slot_read(L10nCache::default, |cache| cache.get(entity_name, generation));
    if let Some(known) = known {
        return known;
    }
    let built = facade
        .with_entity(entity_name, |entity, _, _| Ok(field_rw::l10n_targets(facade, entity)))
        .ok()
        .flatten();
    facade.with_slot(L10nCache::default, |cache| {
        cache.insert(entity_name, generation, built.clone())
    });
    built
}

/// The localized fields of each entity a find read. `None` means the entity was checked and has none.
type L10nCache = super::derived::ByDefinition<Option<Arc<field_rw::L10nTargets>>>;

/// The number a count query returned.
fn count_of(rows: &[DbRow]) -> Result<i64, Error> {
    let value = rows
        .first()
        .and_then(|row| row.columns.first())
        .map(|(_, value)| value.clone())
        .unwrap_or(Value::Null);
    match basic_convert(&value, "Long").value {
        Value::I64(number) => Ok(number),
        other => Err(Error::new(format!("count returned {other:?}"))),
    }
}

/// The primary key field names, or for a view the aliases of member primary keys, as `pk_field_names` without the
/// list.
fn pk_names(entity: &moqui_db::model::EntityDefinition) -> impl Iterator<Item = &str> + '_ {
    let view = entity.is_view;
    let aliases = entity
        .aliases
        .iter()
        .filter(move |alias| view && alias.is_pk)
        .map(|alias| alias.name.as_str());
    let fields = entity
        .fields
        .iter()
        .filter(move |field| !view && field.is_pk)
        .map(|field| field.name.as_str());
    aliases.chain(fields)
}

/// The key of a find of every column by the single primary key, with no order or page, as the condition binds it. The
/// find's SQL does not change with the key.
fn lone_pk_equals(
    entity: &moqui_db::model::EntityDefinition,
    condition: Option<&Condition>,
    order: &[OrderBy],
    page: LimitOffset,
    options: &SelectOptions,
) -> Option<Value> {
    if !order.is_empty() || page.is_set() || options.distinct || options.lock.is_locking() || options.having.is_some() {
        return None;
    }
    let mut keys = entity.fields.iter().filter(|field| field.is_pk);
    let (Some(key), None) = (keys.next(), keys.next()) else {
        return None;
    };
    match condition {
        Some(Condition::Equals(field, value))
            if field.entity_alias.is_none() && field.expr.is_none() && field.name == key.name && !value.is_null() =>
        {
            Some(moqui_db::sql::typed_value(Some(&key.java_type), value.clone()))
        }
        _ => None,
    }
}

/// A find's own condition and the user's entity filter, of `combined`, which the hook made of both: `own` and the filter in an
/// `And`, or the filter alone where there is no other. Anything else counts whole as the filter, which says less.
fn split_filter(own: Option<Condition>, combined: Option<&Condition>) -> (Option<Condition>, Option<Condition>) {
    match (own, combined) {
        (own, None) => (own, None),
        (Some(own), Some(combined)) if own == *combined => (Some(own), None),
        (Some(own), Some(Condition::And(parts))) if parts.len() == 2 && parts[0] == own => {
            (Some(own), Some(parts[1].clone()))
        }
        (_, Some(combined)) => (None, Some(combined.clone())),
    }
}

fn authorization_filters() -> bool {
    crate::hooks::entered() && !(crate::hooks::get().authz_disabled)()
}

struct ReadPlan {
    sql: String,
    params: Vec<Value>,
    /// Field name and Java type of each column, shared by the finds of an entity that read every field.
    columns: Arc<[(Arc<str>, String)]>,
    /// Columns read only to decrypt an encrypted field selected (its primary key), dropped from each row after.
    hidden: Vec<String>,
    /// The values a row found by a blind index must hold ([`field_rw::BlindCheck`]).
    checks: Vec<field_rw::BlindCheck>,
    tx: TransactionManager,
    /// What is noted of the rows for the tab that shows them ([`super::watch`]).
    watch: Option<RowWatch>,
}

/// A row a blind index found whose decrypted value is not the one asked for: a database writer copied an index from
/// another row, or two values share an HMAC. The find leaves it out.
fn blind_mismatch(entity: &moqui_db::model::EntityDefinition) {
    tracing::error!(
        "a row of {} found by a blind index does not hold the value asked for; left out (plans/archive/Sealed-Secrets.md §3.2)",
        entity.full_name
    );
}

/// A row a find read as the value it answers: without the columns it read only to decrypt or check, each `v2` value
/// left as stored ([`field_rw::seal_read`]) and opened when its field is read.
fn sealed_value(
    facade: &EntityFacade,
    name: &Arc<str>,
    json: &super::value::JsonFields,
    stored: super::value::FieldMap,
    mut sealed: Vec<field_rw::SealedRead>,
    hidden: &[String],
) -> EntityValue {
    sealed.retain(|read| !hidden.iter().any(|column| *column == *read.name));
    EntityValue::from_fields(Arc::clone(name), drop_hidden(stored, hidden))
        .with_json(json)
        .with_sealed(facade, sealed)
}

/// `values` without the columns a find read only to decrypt ([`ReadPlan::hidden`]).
fn drop_hidden(mut values: super::value::FieldMap, hidden: &[String]) -> super::value::FieldMap {
    for name in hidden {
        values.remove(name.as_str());
    }
    values
}

/// Whether a view has an aggregate alias, whose find groups by every other column it reads.
fn has_aggregate(entity: &moqui_db::model::EntityDefinition) -> bool {
    entity.is_view && entity.aliases.iter().any(moqui_db::model::FieldAlias::aggregates)
}

/// Java's `EntityListIterator`: a cursor over a find's rows, read from the database as it moves. `next_value` moves
/// forward. With [`EntityFind::scrollable`] (Java's scroll-insensitive result set) it keeps the rows read, so
/// `previous_value`, `absolute`, `relative` and `get_partial_list` can go anywhere; otherwise it only moves forward and
/// holds no more than two rows, so a large export streams. Rows from the cache or the overlay are in memory and scroll.
/// The transaction a stream reads in: the frame it opened in, and the scope it began when none was in place.
struct StreamTx {
    tx: TransactionManager,
    token: Option<u64>,
    /// See [`EntityFind::read_frame`].
    read_frame: Option<u64>,
    scope: Option<crate::transaction::TxScope>,
}

pub struct EntityListIterator {
    facade: EntityFacade,
    entity_name: String,
    columns: Arc<[(Arc<str>, String)]>,
    /// See [`ReadPlan::hidden`].
    hidden: Vec<String>,
    /// See [`ReadPlan::checks`].
    checks: Vec<field_rw::BlindCheck>,
    /// See [`ReadPlan::watch`].
    watch: Option<RowWatch>,
    tx: Option<StreamTx>,
    open: bool,
    /// In memory: every row.
    memory: Option<Vec<EntityValue>>,
    /// The localized fields each row returned reads.
    l10n: Option<Arc<field_rw::L10nTargets>>,
    /// For each row read from the stream.
    json: super::value::JsonFields,
    scrollable: bool,
    /// A scrollable stream's rows read so far, by index.
    seen: Vec<EntityValue>,
    /// A forward-only stream's last rows read, by index.
    window: std::collections::VecDeque<(usize, EntityValue)>,
    /// Rows read from the stream so far.
    consumed: usize,
    /// The current row's index: -1 before the first; at or past the end after the last.
    current: i64,
    fetch_size: Option<usize>,
}

impl EntityListIterator {
    fn stream(
        facade: EntityFacade,
        entity_name: String,
        columns: Arc<[(Arc<str>, String)]>,
        (hidden, checks, watch): (Vec<String>, Vec<field_rw::BlindCheck>, Option<RowWatch>),
        tx: StreamTx,
        scrollable: bool,
    ) -> Self {
        let l10n = find_l10n(&facade, &entity_name);
        let json = facade.with_entity(&entity_name, |entity, _, _| Ok(super::value::json_fields(entity)));
        Self {
            facade,
            entity_name,
            columns,
            hidden,
            checks,
            watch,
            tx: Some(tx),
            open: true,
            memory: None,
            l10n,
            json: json.unwrap_or_default(),
            scrollable,
            seen: Vec::new(),
            window: std::collections::VecDeque::new(),
            consumed: 0,
            current: -1,
            fetch_size: None,
        }
    }

    /// An iterator over rows already read, as one a hold or a cached find gives: for a caller whose database would not
    /// run its other statements beside an open cursor (MySQL's open result).
    pub fn of_list(facade: EntityFacade, entity_name: String, list: EntityList) -> Self {
        Self::memory(facade, entity_name, list)
    }

    fn memory(facade: EntityFacade, entity_name: String, list: EntityList) -> Self {
        let l10n = find_l10n(&facade, &entity_name);
        Self {
            facade,
            entity_name,
            columns: Arc::new([]),
            hidden: Vec::new(),
            checks: Vec::new(),
            watch: None,
            tx: None,
            open: false,
            memory: Some(list.into_values()),
            l10n,
            json: None,
            scrollable: true,
            seen: Vec::new(),
            window: std::collections::VecDeque::new(),
            consumed: 0,
            current: -1,
            fetch_size: None,
        }
    }

    /// Move to the next row and return it; `None` past the last.
    pub fn next_value(&mut self) -> Result<Option<EntityValue>, Error> {
        let index = usize::try_from(self.current + 1).unwrap_or(0);
        let row = self.row_at(index)?;
        self.current = i64::try_from(index).unwrap_or(i64::MAX);
        row.map(|row| self.emit(row)).transpose()
    }

    /// Java's `hasNext`: whether a row follows the current one. A forward-only stream reads it ahead.
    pub fn has_next(&mut self) -> Result<bool, Error> {
        let index = usize::try_from(self.current + 1).unwrap_or(0);
        Ok(self.row_at(index)?.is_some())
    }

    /// Java's `previous`: move to the row before the current one and return it; `None` before the first.
    ///
    /// # Errors
    ///
    /// A forward-only stream cannot move back.
    pub fn previous_value(&mut self) -> Result<Option<EntityValue>, Error> {
        if self.current <= 0 {
            self.current = -1;
            return Ok(None);
        }
        let index = usize::try_from(self.current - 1).unwrap_or(0);
        let row = self.row_at(index)?;
        self.current = i64::try_from(index).unwrap_or(0);
        row.map(|row| self.emit(row)).transpose()
    }

    /// Java's `absolute`, 1-based as JDBC: row `n` from the start, or from the end when negative; 0 is before the first.
    /// True when the cursor is on a row.
    pub fn absolute(&mut self, row: i64) -> Result<bool, Error> {
        if row == 0 {
            self.current = -1;
            return Ok(false);
        }
        let index = if row > 0 {
            row - 1
        } else {
            let total = i64::try_from(self.total()?).unwrap_or(i64::MAX);
            total + row
        };
        if index < 0 {
            self.current = -1;
            return Ok(false);
        }
        let found = self.row_at(usize::try_from(index).unwrap_or(usize::MAX))?.is_some();
        self.current = index;
        Ok(found)
    }

    /// Java's `relative`: move `rows` from the current row. True when the cursor is on a row.
    pub fn relative(&mut self, rows: i64) -> Result<bool, Error> {
        let target = self.current.saturating_add(rows);
        if target < 0 {
            self.current = -1;
            return Ok(false);
        }
        self.absolute(target + 1)
    }

    /// Java's `currentIndex`: the current row, 1-based; 0 before the first.
    pub fn current_index(&self) -> i64 {
        self.current + 1
    }

    /// Java's `first`: move to the first row; false when there is none. A forward-only stream moves there only before
    /// it has read past it.
    pub fn first(&mut self) -> Result<bool, Error> {
        self.absolute(1)
    }

    /// Java's `last`: move to the last row; false when there is none.
    ///
    /// # Errors
    ///
    /// A forward-only stream cannot know its last row without reading past it.
    pub fn last(&mut self) -> Result<bool, Error> {
        self.absolute(-1)
    }

    /// Java's `beforeFirst`: `next` gives the first row again.
    ///
    /// # Errors
    ///
    /// A forward-only stream that has read a row cannot move back.
    pub fn before_first(&mut self) -> Result<(), Error> {
        if self.memory.is_none() && !self.scrollable && self.consumed > 0 {
            return Err(self.forward_only());
        }
        self.current = -1;
        Ok(())
    }

    /// Java's `afterLast`: `previous` gives the last row.
    ///
    /// # Errors
    ///
    /// A forward-only stream cannot move back from there.
    pub fn after_last(&mut self) -> Result<(), Error> {
        let total = self.total()?;
        self.current = i64::try_from(total).unwrap_or(i64::MAX);
        Ok(())
    }

    /// Java's `hasPrevious`: whether a row comes before the current one.
    pub fn has_previous(&self) -> bool {
        self.current > 0
    }

    /// Java's `currentEntityValue`: the row the cursor is on; `None` before the first or after the last.
    pub fn current_value(&mut self) -> Result<Option<EntityValue>, Error> {
        let Ok(index) = usize::try_from(self.current) else {
            return Ok(None);
        };
        let row = self.row_at(index)?;
        row.map(|row| self.emit(row)).transpose()
    }

    /// Java's `setFetchSize`: a hint for how many rows a read brings. Kept; the stream reads by its own batches.
    pub fn set_fetch_size(&mut self, rows: usize) {
        self.fetch_size = Some(rows);
    }

    /// Java's `getPartialList`: up to `limit` rows from row `offset` (1-based; 0 is 1).
    pub fn get_partial_list(&mut self, offset: i64, limit: usize) -> Result<EntityList, Error> {
        let mut out = Vec::new();
        if limit == 0 || !self.absolute(offset.max(1))? {
            return Ok(EntityList::new(out));
        }
        let index = usize::try_from(self.current).unwrap_or(0);
        if let Some(row) = self.row_at(index)? {
            out.push(self.emit(row)?);
        }
        while out.len() < limit {
            match self.next_value()? {
                Some(row) => out.push(row),
                None => break,
            }
        }
        Ok(EntityList::new(out))
    }

    /// Java's `getCompleteList`: every row, from the first when the cursor can go back, else from here on.
    pub fn get_complete_list(&mut self) -> Result<EntityList, Error> {
        if self.memory.is_some() || self.scrollable {
            self.current = -1;
        }
        let mut out = Vec::new();
        while let Some(row) = self.next_value()? {
            out.push(row);
        }
        Ok(EntityList::new(out))
    }

    /// Java's `writeXmlText` and `writeXmlTextMaster`: each row as its XML element (with dependents to `levels`, or the
    /// `master` definition), from the first when the cursor can go back, else from here on; the text and how many
    /// records it holds. A dependent is read beside the cursor ([`EntityFacade::streams_beside_queries`]).
    pub fn write_xml_text(&mut self, prefix: &str, levels: i64, master: Option<&str>) -> Result<(String, u64), Error> {
        if self.memory.is_some() || self.scrollable {
            self.current = -1;
        }
        let (mut text, mut count) = (String::new(), 0);
        while let Some(row) = self.next_value()? {
            let (xml, records) =
                super::query_rest::xml_text(&self.facade, &self.entity_name, row.fields(), levels, master, prefix)?;
            text.push_str(&xml);
            count += records;
        }
        Ok((text, count))
    }

    /// Every row, reading the stream to its end. Only for a cursor that keeps its rows.
    fn total(&mut self) -> Result<usize, Error> {
        if let Some(rows) = &self.memory {
            return Ok(rows.len());
        }
        if !self.scrollable {
            return Err(self.forward_only());
        }
        while self.open {
            if let Some(row) = self.read_raw()? {
                self.seen.push(row);
            }
        }
        Ok(self.seen.len())
    }

    /// The row at `index`, reading the stream as far as it needs.
    fn row_at(&mut self, index: usize) -> Result<Option<EntityValue>, Error> {
        if let Some(rows) = &self.memory {
            return Ok(rows.get(index).cloned());
        }
        if self.scrollable {
            while self.seen.len() <= index && self.open {
                if let Some(row) = self.read_raw()? {
                    self.seen.push(row);
                }
            }
            return Ok(self.seen.get(index).cloned());
        }
        if let Some((_, row)) = self.window.iter().find(|(at, _)| *at == index) {
            return Ok(Some(row.clone()));
        }
        if index < self.consumed {
            return Err(self.forward_only());
        }
        while self.consumed <= index {
            let at = self.consumed;
            match self.read_raw()? {
                Some(row) => {
                    self.window.push_back((at, row));
                    if self.window.len() > 2 {
                        self.window.pop_front();
                    }
                }
                None => return Ok(None),
            }
        }
        Ok(self.window.back().map(|(_, row)| row.clone()))
    }

    fn forward_only(&self) -> Error {
        Error::new(format!(
            "the iterator of {} reads forward only; make the find scrollable to move back",
            self.entity_name
        ))
    }

    /// The next database row, decrypted; `None` at the end, which closes the stream.
    fn read_raw(&mut self) -> Result<Option<EntityValue>, Error> {
        if !self.open {
            return Ok(None);
        }
        let Some(stream) = self.tx.as_ref() else {
            return Ok(None);
        };
        let tx = stream.tx.clone();
        if tx.frame_token() != stream.token {
            self.close()?;
            return Err(Error::new(format!(
                "the iterator of {} was opened in a transaction that has ended or is not the one in place",
                self.entity_name
            )));
        }
        loop {
            let row = tx.with_own_connection(|conn| conn.next_row())?;
            let Some(row) = row else {
                self.close()?;
                return Ok(None);
            };
            let mapped = map_row(&self.columns, row);
            if let Some(watch) = &mut self.watch {
                watch.note(&mapped);
            }
            let facade = self.facade.clone();
            let hook = facade.clone();
            let checks = &self.checks;
            let read = facade.with_entity(&self.entity_name, |entity, _, _| {
                let (stored, sealed) = field_rw::seal_read(&hook, entity, mapped)?;
                if checks
                    .iter()
                    .all(|check| check.holds_sealed(&hook, &entity.full_name, &stored, &sealed))
                {
                    Ok(Some((stored, sealed)))
                } else {
                    blind_mismatch(entity);
                    Ok(None)
                }
            })?;
            // a row left out is not counted: the iterator's index is of the rows it answers
            let Some((stored, sealed)) = read else {
                continue;
            };
            self.consumed += 1;
            let name: Arc<str> = Arc::from(self.entity_name.as_str());
            let value = sealed_value(&self.facade, &name, &self.json, stored, sealed, &self.hidden);
            let frame = self.tx.as_ref().and_then(|stream| stream.read_frame);
            return Ok(Some(match frame {
                Some(frame) => value.read_in(frame),
                None => value,
            }));
        }
    }

    /// A row as the caller gets it, reading its localized fields when they are read.
    fn emit(&self, row: EntityValue) -> Result<EntityValue, Error> {
        Ok(row.with_l10n(self.l10n.as_ref()))
    }

    /// Close the stream, and commit the transaction the iterator began. A stream whose transaction has ended or is not
    /// the one in place is not closed here: its cursor went with its connection, and the one in place belongs to another
    /// iterator.
    pub fn close(&mut self) -> Result<(), Error> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        let Some(stream) = self.tx.as_mut() else {
            return Ok(());
        };
        let closed = if stream.tx.frame_token() == stream.token {
            stream.tx.with_connection(|conn| conn.close_stream())
        } else {
            Ok(())
        };
        match stream.scope.take() {
            Some(scope) if closed.is_ok() => scope.commit(),
            // Dropped, the scope rolls back.
            _ => closed,
        }
    }
}

impl Drop for EntityListIterator {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // The scope's own drop rolls back the transaction the iterator began.
            self.open = false;
            return;
        }
        if let Err(err) = self.close() {
            tracing::warn!(error = %err, entity = %self.entity_name, "could not close an entity iterator");
        }
    }
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
