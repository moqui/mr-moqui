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

//! Data-feed touches of each transaction frame, and the `DataFeedPending` insert at commit. The feed and document
//! definitions it needs are read once and kept on the facade until one of them is written.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_db::json_field::JsonKey;
use moqui_db::sql::{
    insert, quote_column, quote_ident, quote_physical_ident, select, Condition, FieldRef, LimitOffset,
};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::{error_chain, with_load_slot, with_load_slot_read, FeedServiceNames};
use crate::driver::{DbConnection, DbRow};
use crate::entity::document::{self, field_path_to_list};
use crate::entity::facade::EntityFacade;
use crate::entity::FieldMap;
use crate::transaction::{TransactionManager, DEFAULT_TIMEOUT};

const SKIP_FEED_ENTITY: &str = "moqui.entity.SequenceValueItem";
const PENDING_ENTITY: &str = "moqui.entity.feed.DataFeedPending";
/// Most primary documents one related write may reach before the rest are left to a rebuild.
const MAX_RELATED_DOCS: usize = 10_000;
const REALTIME_PUSH: &str = "DTFDTP_RT_PUSH";
const SAVEPOINT: &str = "moqui_feed";
/// The least time a statement of the feed gets on a connection of its own, so that writes whose transaction ended near
/// its deadline are fed.
const LEAST_LIMIT: Duration = Duration::from_secs(1);
/// How long after a definition table was found missing the next commit looks for it again. A look is a round trip, and
/// two where the commit would have been one ([`Unanswered`]), so on a server without the tables not every commit makes it.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// How documents the feed missed are indexed again, for a log line.
const REPAIR: &str = "run the IndexDataFeedDocuments job for the feeds of their documents";

thread_local! {
    /// Data-feed touches of each open transaction frame on this thread, by frame token.
    pub(super) static TOUCHES: RefCell<HashMap<u64, Vec<Touch>>> = RefCell::new(HashMap::new());
}

pub(super) struct Touch {
    entity_name: String,
    operation: String,
    /// The written values. The feed reads keys from them, and a related delete walks back to the
    /// primary entity from them. `None` falls back to the Postgres `xmin` probe. Shared with the write's other hooks.
    fields: Option<Arc<FieldMap>>,
    /// For an update of a feed entity, the row as it was before, so an update that changes no document field is
    /// not fed (Java's `oldValues`). `None` feeds the update.
    old: Option<FieldMap>,
    /// The agent whose run made the write (the execution context's agent origin), for the agent triggers' loop guard.
    origin_agent: Option<String>,
    /// The write was made with the feed switched off (a load's `disableDataFeed`), so it was not to be fed.
    feed_off: bool,
}

impl Touch {
    /// A touch recorded without values, as one made before the feed configuration targeted the entity.
    #[cfg(test)]
    pub(super) fn without_values(entity_name: &str, operation: &str) -> Self {
        Self {
            entity_name: entity_name.to_string(),
            operation: operation.to_string(),
            fields: None,
            old: None,
            origin_agent: None,
            feed_off: false,
        }
    }

    #[cfg(test)]
    pub(super) fn keeps_fields(&self) -> bool {
        self.fields.is_some()
    }

    #[cfg(test)]
    pub(super) fn keeps_old(&self) -> bool {
        self.old.is_some()
    }
}

struct Agg {
    saw_write: bool,
    saw_delete: bool,
}

struct DocTarget {
    data_document_id: String,
    entity_name: String,
    primary: bool,
    primary_entity: String,
    /// Relationship steps from the primary entity to this one, `(entity, relationship)` each.
    paths: Vec<Vec<(String, String)>>,
    /// Java's `DocumentEntityInfo.fields`: this entity's document fields, and its key fields of the relationships
    /// the paths take from it. A write that sets none of them is not fed.
    fields: HashSet<String>,
    /// Java's `DocumentEntityInfo.conditions`: field and value of each document condition on this entity. A write
    /// with another value in such a field is not fed.
    conditions: Vec<(String, String)>,
}

/// Note a write for the data feed when it ran inside a transaction. Call it after the statement succeeded, so a
/// failed write leaves nothing. The data feed uses `fields` to find documents.
///
/// The frame's first touch registers dropping the frame's touches when it ends. The feed insert has taken them
/// before a commit; a rollback, or a frame with no feed insert, leaves nothing behind either.
pub(crate) fn note_touch(
    facade: &EntityFacade,
    entity_name: &str,
    operation: &str,
    fields: Option<&Arc<FieldMap>>,
    old: Option<FieldMap>,
) {
    let Some(tx) = facade.transactions_for(entity_name).ok() else {
        return;
    };
    let Some(frame) = tx.frame_token() else {
        // No transaction in place: the write committed on its own. Feed it now, as a frame's commit would.
        if !tx.in_transaction() && fields.is_some() && feed_keeps_values(facade, entity_name) {
            feed_committed(
                facade,
                vec![Touch {
                    entity_name: entity_name.to_string(),
                    operation: operation.to_string(),
                    fields: fields.cloned(),
                    old,
                    origin_agent: (crate::hooks::get().agent_id)(),
                    feed_off: false,
                }],
                DEFAULT_TIMEOUT,
            );
        }
        return;
    };
    if !TOUCHES.with(|touches| touches.borrow().contains_key(&frame))
        && (tx.on_commit(move || drop_frame_touches(frame)).is_err()
            || tx.on_rollback(move || drop_frame_touches(frame)).is_err())
    {
        return;
    }
    let keep_fields = feed_keeps_values(facade, entity_name);
    let touch = Touch {
        entity_name: entity_name.to_string(),
        operation: operation.to_string(),
        fields: fields.filter(|_| keep_fields).cloned(),
        old: old.filter(|_| keep_fields),
        origin_agent: keep_fields.then(|| (crate::hooks::get().agent_id)()).flatten(),
        feed_off: facade.flags().disable_data_feed,
    };
    TOUCHES.with(|touches| touches.borrow_mut().entry(frame).or_default().push(touch));
}

/// [`note_touch`] for the creates of `rows`, all of `entity_name`, that one call wrote (`EntityFacade::create_values`):
/// the frame's registration and whether the feed keeps the values decided once for them all, and where it keeps none
/// one touch for them all, as the commit reads a touch with no values only for its entity. Out of a transaction each
/// is fed as [`note_touch`] feeds it.
pub(crate) fn note_creates(facade: &EntityFacade, entity_name: &str, rows: &[Arc<FieldMap>]) {
    let Some(tx) = facade.transactions_for(entity_name).ok() else {
        return;
    };
    let Some(frame) = tx.frame_token() else {
        for row in rows {
            note_touch(facade, entity_name, "create", Some(row), None);
        }
        return;
    };
    if rows.is_empty()
        || !TOUCHES.with(|touches| touches.borrow().contains_key(&frame))
            && (tx.on_commit(move || drop_frame_touches(frame)).is_err()
                || tx.on_rollback(move || drop_frame_touches(frame)).is_err())
    {
        return;
    }
    let keep_fields = feed_keeps_values(facade, entity_name);
    let origin_agent = keep_fields.then(|| (crate::hooks::get().agent_id)()).flatten();
    let feed_off = facade.flags().disable_data_feed;
    let touch = |fields: Option<Arc<FieldMap>>| Touch {
        entity_name: entity_name.to_string(),
        operation: "create".to_string(),
        fields,
        old: None,
        origin_agent: origin_agent.clone(),
        feed_off,
    };
    TOUCHES.with(|touches| {
        let mut touches = touches.borrow_mut();
        let frame_touches = touches.entry(frame).or_default();
        if keep_fields {
            frame_touches.extend(rows.iter().map(|row| touch(Some(Arc::clone(row)))));
        } else {
            // with no values a touch says only that the entity was written, which the first says for them all
            frame_touches.push(touch(None));
        }
    });
}

/// Whether a bulk write of `entity_name` that would read only the primary key reads whole rows for the data feed
/// (plans/archive/High-Level-Review.md HL-033): when it keeps the write's values, and not only because a definition table is
/// missing, which would read them for nothing.
pub(crate) fn feed_reads_rows(facade: &EntityFacade, entity_name: &str) -> bool {
    feed_keeps_values(facade, entity_name)
        && kept_feed_config(facade).is_none_or(|config| config.missing.is_none() || config.has_target(entity_name))
}

/// Whether the data feed keeps the values of a write of `entity_name` ([`note_touch`]).
fn feed_keeps_values(facade: &EntityFacade, entity_name: &str) -> bool {
    !facade.flags().disable_data_feed
        && entity_name != SKIP_FEED_ENTITY
        && entity_name != PENDING_ENTITY
        && feed_may_target(facade, entity_name)
}

/// False when the feed configuration, as last read and not older than the feed definitions, has no document on
/// `entity_name` (compared as [`insert_pending`] compares a touch's name): the commit then reads no values of the
/// write. True before the configuration is first read, after a definition was written since, or while a definition
/// table is missing, as the commit may find it.
fn feed_may_target(facade: &EntityFacade, entity_name: &str) -> bool {
    let generation = crate::entity::cache::feed_definition_generation(facade);
    with_load_slot_read(facade, |slot| {
        slot.feed_config.as_ref().is_none_or(|config| {
            config.generation != generation || config.missing.is_some() || config.has_target(entity_name)
        })
    })
}

/// The full name of `name` in the file model only. The feed resolves its names inside the commit hook, which holds the
/// transaction's connection: a name not in the model (an entity of a component taken out) would go on to a lookup as a
/// database-defined view, which suspends the transaction and borrows that connection again. Such a name is left out.
fn model_name(facade: &EntityFacade, name: &str) -> Option<String> {
    crate::entity::info::entity_full_name(facade, name)
}

/// Whether an update of `entity_name` should read the row first for the data feed: a known feed configuration has
/// a document on the entity. Before the configuration is first read, updates are fed without that check.
pub(crate) fn feed_wants_old(facade: &EntityFacade, entity_name: &str) -> bool {
    if facade.flags().disable_data_feed || facade.sim_active() {
        return false;
    }
    let Some(full_name) = model_name(facade, entity_name) else {
        return false;
    };
    with_load_slot_read(facade, |slot| {
        slot.feed_config
            .as_ref()
            .is_some_and(|config| config.has_target(&full_name))
    })
}

/// Java's `dataFeedCheckAndRegister` for one document: a create or update is fed when it sets or changes one of the
/// document's fields of this entity, and has no other value in a field a document condition names. A delete is
/// always fed.
fn touch_feeds(target: &DocTarget, touch: &Touch, fields: &FieldMap) -> bool {
    if touch.operation == "delete" {
        return true;
    }
    let text = |value: &Value| moqui_lib::object::to_plain_string(value);
    let changed = target.fields.iter().any(|name| {
        let Some(value) = fields.get(name.as_str()) else {
            return false;
        };
        match (&touch.old, touch.operation.as_str()) {
            (Some(old), "update") => old
                .get(name.as_str())
                .map_or(!value.is_null(), |before| text(before) != text(value)),
            _ => !value.is_null(),
        }
    });
    if !changed {
        return false;
    }
    // A field the write does not set is left to the document query.
    target.conditions.iter().all(|(name, wanted)| {
        fields
            .get(name.as_str())
            .filter(|value| !value.is_null())
            .is_none_or(|value| &text(value) == wanted)
    })
}

/// The transaction manager of the feed's database, the one with `DataFeedPending`. The entities of another group
/// (`content`) can be in a database of their own, and the feed and document definitions too, where a component moves
/// them to another group: each is read where it is ([`in_place`]).
fn feed_transactions(facade: &EntityFacade) -> Result<TransactionManager, Error> {
    facade.transactions_for(PENDING_ENTITY)
}

/// How [`insert_touches`] runs.
#[derive(Clone, Copy)]
struct Run {
    /// The writes are committed ([`feed_committed`]), so the connection is not their transaction's: no statement waits
    /// on it before the feed's, and the Postgres `xmin` probe cannot find the rows of a touch without values.
    committed: bool,
    /// The longest a statement on a reserve connection may take: what is left of the transaction's own timeout.
    limit: Duration,
}

/// `body` in a transaction of its own on a reserve connection, each statement of it bounded by `limit`: a reserve
/// connection has no frame whose deadline would end one that waits for a lock.
fn reserve_within<T>(
    tx: &TransactionManager,
    limit: Duration,
    body: impl FnOnce(&mut dyn DbConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    crate::entity::exec::with_reserve_tx(tx, |conn| {
        conn.set_statement_timeout(Some(limit))?;
        let result = body(conn);
        // Postgres ends it with the transaction. A session setting (MySQL) must not stay on the reserve connection.
        let cleared = conn.set_statement_timeout(None);
        let value = result?;
        cleared?;
        Ok(value)
    })
}

/// `read` in the database `entity_name` is in: on `conn` for the feed's, else on a reserve connection of its own, where
/// the rows of a linked frame are committed already. With `fresh`, on a reserve connection in either case.
fn in_place<T>(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    entity_name: &str,
    run: Run,
    fresh: bool,
    read: impl FnOnce(&mut dyn DbConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    let own = facade.transactions_for(entity_name)?;
    if !fresh && feed_transactions(facade)?.shares_stack(&own) {
        read(conn)
    } else {
        reserve_within(&own, run.limit, read)
    }
}

/// Feed writes that are committed already: one made with no transaction in place, which committed as it ran, or those
/// of a frame on another database than the feed's ([`register_feed_insert`]). Their `DataFeedPending` rows are inserted
/// in a transaction of their own on a reserve connection of the feed's database, and handed to the feed receive once
/// that commits, as a frame's commit does. Without this such a write reached no document: one whose related record
/// changed in an autocommit write (an order part's status set outside a transaction) kept the value an earlier
/// delivery read, with no pending row left to correct it. A failure, or a statement that takes longer than `limit`, is
/// logged and the writes stand, as at a commit.
fn feed_committed(facade: &EntityFacade, touches: Vec<Touch>, limit: Duration) {
    let written: std::collections::BTreeSet<String> = touches
        .iter()
        .filter(|touch| feed_keeps_values(facade, &touch.entity_name))
        .map(|touch| touch.entity_name.clone())
        .collect();
    // with a definition table missing, a look for it is worth a connection only when it is due
    let nothing_due = kept_feed_config(facade)
        .is_some_and(|config| config.stands() && !written.iter().any(|entity_name| config.has_target(entity_name)));
    if written.is_empty() || nothing_due {
        return;
    }
    let run = Run {
        committed: true,
        limit: limit.max(LEAST_LIMIT),
    };
    let inserted = feed_transactions(facade)
        .and_then(|tx| reserve_within(&tx, run.limit, |conn| insert_touches(facade, conn, touches, run)));
    match inserted {
        Ok(ids) => {
            if let Err(err) = (crate::hooks::get().schedule_feed_receive)(facade, ids) {
                tracing::warn!(error = %err, "data feed receive was not scheduled; pending rows stay");
            }
        }
        Err(err) => tracing::error!(
            "Data feed pending rows of writes already committed, of {}, were not recorded; {REPAIR}: {}",
            written.into_iter().collect::<Vec<_>>().join(", "),
            error_chain(&err)
        ),
    }
}

fn drop_frame_touches(frame: u64) {
    TOUCHES.with(|touches| touches.borrow_mut().remove(&frame));
}

/// Forget the touches of every frame on this thread. Only for a thread with no transaction frame left.
pub(in crate::entity) fn clear_frame_touches() {
    TOUCHES.with(|touches| touches.borrow_mut().clear());
}

/// Register the hooks for the open frame: before commit, insert `DataFeedPending` on the
/// enlisted connection; after commit, hand the inserted rows to the feed receive. The touches
/// drop themselves at rollback (see [`note_touch`]).
///
/// A frame on another database than the feed's has no table to insert in: its touches are taken at the commit and fed
/// once it and the frames linked with it are committed ([`feed_committed`]).
pub fn register_feed_insert(facade: &EntityFacade, tx: &TransactionManager) -> Result<(), Error> {
    let frame = tx.frame_token();
    if !feed_transactions(facade)?.shares_stack(tx) {
        let deadline = Instant::now() + tx.time_remaining().unwrap_or(DEFAULT_TIMEOUT);
        let taken = Arc::new(std::sync::Mutex::new(Vec::new()));
        let touches = Arc::clone(&taken);
        tx.on_feed_insert(move |_| {
            *lock(&touches) = take_frame_touches(frame);
            Ok(())
        })?;
        let facade = facade.clone();
        return tx.on_commit(move || {
            let touches = std::mem::take(&mut *lock(&taken));
            feed_committed(&facade, touches, deadline.saturating_duration_since(Instant::now()));
        });
    }
    let inserted = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let insert_facade = facade.clone();
    let insert_ids = std::sync::Arc::clone(&inserted);
    // As in Java's `EntityDataFeed`, a feed that fails is logged and the business transaction still commits. Every
    // statement runs in its own savepoint, so only a savepoint that cannot be rolled back stops the commit.
    tx.on_feed_insert(move |conn| match insert_pending(&insert_facade, conn, frame) {
        Ok(ids) => {
            lock(&insert_ids).extend(ids);
            Ok(())
        }
        Err(err) if is_unusable(&err) => Err(err),
        Err(err) => {
            tracing::error!(
                "Data feed pending rows were not recorded, the transaction commits without them; {REPAIR}: {}",
                error_chain(&err)
            );
            Ok(())
        }
    })?;
    let commit_facade = facade.clone();
    tx.on_commit(move || {
        let ids = std::mem::take(&mut *lock(&inserted));
        if let Err(err) = (crate::hooks::get().schedule_feed_receive)(&commit_facade, ids) {
            tracing::warn!(error = %err, "data feed receive was not scheduled; pending rows stay");
        }
    })
}

/// Insert `DataFeedPending` rows for this frame's writes. Returns the inserted row ids.
pub(super) fn insert_pending(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    frame: Option<u64>,
) -> Result<Vec<String>, Error> {
    let left = feed_transactions(facade)?.time_remaining().unwrap_or(DEFAULT_TIMEOUT);
    let run = Run {
        committed: false,
        limit: left.max(LEAST_LIMIT),
    };
    insert_touches(facade, conn, take_frame_touches(frame), run)
}

/// [`insert_pending`] for these touches, on a connection of the feed's database.
fn insert_touches(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    touches: Vec<Touch>,
    run: Run,
) -> Result<Vec<String>, Error> {
    if facade.sim_active() || facade.flags().disable_data_feed {
        return Ok(Vec::new());
    }
    let aggs = aggregate_touches(&touches);
    if aggs.is_empty() {
        return Ok(Vec::new());
    }
    // The transaction cache's commit batch may still be unanswered on `conn`. It is waited for before the feed's first
    // read, so a failure of it is the transaction's, passed on, never logged as the feed's and committed past. The
    // pending rows alone (a write of a document's primary entity, the configuration known) go out behind it, in their
    // savepoint, and their one wait answers both ([`probe_behind`] with `behind`).
    let mut batch = Unanswered(!run.committed);
    // A frame that wrote a feed definition reads its own uncommitted rows, which no other frame may see.
    let own_definitions = aggs.keys().any(|entity_name| {
        model_name(facade, entity_name).is_some_and(|name| crate::entity::cache::is_feed_definition(&name))
    });
    let config = feed_config(facade, conn, &mut batch, own_definitions, run)?;
    let targets = &config.targets;
    if !aggs
        .keys()
        .any(|entity_name| targets.iter().any(|target| &target.entity_name == entity_name))
    {
        return Ok(Vec::new());
    }
    let insert_sql = pending_insert_sql(facade)?;
    // When the rows were made, so the drain can tell rows that keep failing from new ones.
    let stamp = Value::Timestamp(jiff::Timestamp::now());
    let mut inserted = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    // Writes that carry their values: the document id is found from them, and the last write to
    // a document decides between index and delete.
    let mut resolved: indexmap::IndexMap<(String, String), (String, &'static str)> = indexmap::IndexMap::new();
    // the agent that made every write of a document's record, else none (the agent triggers' loop guard)
    let mut origins: HashMap<(String, String), Option<String>> = HashMap::new();
    let mut note_origin = |key: &(String, String), origin: &Option<String>| {
        origins
            .entry(key.clone())
            .and_modify(|known| {
                if known != origin {
                    *known = None;
                }
            })
            .or_insert_with(|| origin.clone());
    };
    for touch in &touches {
        let Some(fields) = touch.fields.as_deref() else {
            continue;
        };
        for hit in targets.iter().filter(|target| target.entity_name == touch.entity_name) {
            if !touch_feeds(hit, touch, fields) {
                continue;
            }
            if hit.primary {
                let Some(id) = pk_text(facade, &touch.entity_name, fields) else {
                    continue;
                };
                let operation = if touch.operation == "delete" { "delete" } else { "index" };
                let key = (hit.data_document_id.clone(), id);
                note_origin(&key, &touch.origin_agent);
                resolved.shift_remove(&key);
                resolved.insert(key, (hit.primary_entity.clone(), operation));
            } else {
                batch.wait(conn)?;
                let row = if touch.operation == "delete" {
                    fields.clone()
                } else {
                    reread(facade, conn, &touch.entity_name, fields, run)?.unwrap_or_else(|| fields.clone())
                };
                for path in &hit.paths {
                    for id in walk_to_primary(facade, conn, path, vec![row.clone()], run)? {
                        let key = (hit.data_document_id.clone(), id);
                        note_origin(&key, &touch.origin_agent);
                        if !resolved.contains_key(&key) {
                            resolved.insert(key, (hit.primary_entity.clone(), "index"));
                        }
                    }
                }
            }
        }
    }
    for ((document_id, id), (entity_name, operation)) in &resolved {
        let row_id = crate::entity::uuid_v4()?;
        let origin = origins
            .get(&(document_id.clone(), id.clone()))
            .cloned()
            .flatten()
            .map_or(Value::Null, Value::String);
        let params = vec![
            Value::string(&row_id),
            Value::string(document_id),
            Value::string(entity_name),
            Value::string(id),
            Value::string(*operation),
            origin,
            stamp.clone(),
        ];
        rows.push(params);
        inserted.push(row_id);
    }
    // Writes recorded without values, which only the Postgres xmin probe can key.
    let legacy: HashSet<&str> = touches
        .iter()
        .filter(|touch| touch.fields.is_none())
        .map(|touch| touch.entity_name.as_str())
        .collect();
    let mut seen = HashSet::new();
    for (entity_name, agg) in &aggs {
        if !legacy.contains(entity_name.as_str()) {
            continue;
        }
        let hits: Vec<&DocTarget> = targets
            .iter()
            .filter(|target| &target.entity_name == entity_name)
            .collect();
        if hits.is_empty() {
            continue;
        }
        if run.committed {
            // no values were kept, as no document had the entity when it was written, or the feed was off
            if touches
                .iter()
                .any(|touch| &touch.entity_name == entity_name && touch.fields.is_none() && !touch.feed_off)
            {
                tracing::warn!(
                    entity = %entity_name,
                    documents = ?hits.iter().map(|hit| hit.data_document_id.as_str()).collect::<Vec<_>>(),
                    "writes made before these data documents were defined, and committed after, are not indexed; {REPAIR}"
                );
            }
            continue;
        }
        batch.wait(conn)?;
        let Some(keys) = primary_keys(facade, conn, entity_name)? else {
            continue;
        };
        let pk_names: Vec<String> = facade.with_entity(entity_name, |entity, _, _| {
            Ok(entity.pk_field_names().into_iter().map(str::to_string).collect())
        })?;
        let pk_types = document::pk_java_types(facade, entity_name, &pk_names)?;
        for key in keys {
            // The touched row as it is now, for a document it is not the primary entity of: the documents' ids are its
            // primary rows' keys, walked to as for a write with values, not this row's own key.
            let mut touched: Option<Option<FieldMap>> = None;
            for hit in &hits {
                if !hit.primary {
                    let row = match &touched {
                        Some(row) => row.clone(),
                        None => {
                            let mut fields = FieldMap::default();
                            for ((name, java_type), part) in pk_names.iter().zip(&pk_types).zip(key.split("::")) {
                                fields.insert(
                                    std::sync::Arc::from(name.as_str()),
                                    document::id_part_value(part, java_type),
                                );
                            }
                            let row = reread(facade, conn, entity_name, &fields, run)?;
                            touched = Some(row.clone());
                            row
                        }
                    };
                    // a row gone since leaves its documents to the writes of their primary entities
                    let Some(row) = row else {
                        continue;
                    };
                    for path in &hit.paths {
                        for id in walk_to_primary(facade, conn, path, vec![row.clone()], run)? {
                            let dedup = (
                                hit.data_document_id.clone(),
                                hit.primary_entity.clone(),
                                id.clone(),
                                "index".to_string(),
                            );
                            if !seen.insert(dedup) {
                                continue;
                            }
                            let row_id = crate::entity::uuid_v4()?;
                            rows.push(vec![
                                Value::string(&row_id),
                                Value::string(&hit.data_document_id),
                                Value::string(&hit.primary_entity),
                                Value::string(&id),
                                Value::string("index"),
                                legacy_origin(&touches, entity_name).map_or(Value::Null, Value::String),
                                stamp.clone(),
                            ]);
                            inserted.push(row_id);
                        }
                    }
                    continue;
                }
                let operation = if agg.saw_write {
                    "index"
                } else if hit.primary {
                    "delete"
                } else {
                    "index"
                };
                let dedup = (
                    hit.data_document_id.clone(),
                    entity_name.clone(),
                    key.clone(),
                    operation.to_string(),
                );
                if !seen.insert(dedup) {
                    continue;
                }
                let row_id = crate::entity::uuid_v4()?;
                let params = vec![
                    Value::string(&row_id),
                    Value::string(&hit.data_document_id),
                    Value::string(entity_name),
                    Value::string(&key),
                    Value::string(operation),
                    legacy_origin(&touches, entity_name).map_or(Value::Null, Value::String),
                    stamp.clone(),
                ];
                rows.push(params);
                inserted.push(row_id);
            }
        }
    }
    insert_rows(conn, &insert_sql, rows, batch.0)?;
    Ok(inserted)
}

/// Whether statements sent before the feed (the transaction cache's batch) may still be unanswered on the connection.
struct Unanswered(bool);

impl Unanswered {
    /// Wait for them, once; a failure of theirs is the transaction's ([`earlier_failure`]).
    fn wait(&mut self, conn: &mut dyn DbConnection) -> Result<(), Error> {
        if std::mem::replace(&mut self.0, false) {
            conn.finish_deferred().map_err(earlier_failure)?;
        }
        Ok(())
    }
}

/// The pending rows in one savepoint, sent without waiting so the driver may join them into multi-row inserts, and one
/// wait (plans/archive/TX-Cache.md F5): a savepoint per row was three waited round trips a row. A missing table inserts none.
fn insert_rows(conn: &mut dyn DbConnection, sql: &str, rows: Vec<Vec<Value>>, behind: bool) -> Result<(), Error> {
    if rows.is_empty() {
        return Ok(());
    }
    probe_behind(conn, (), behind, |conn| {
        for (index, params) in rows.into_iter().enumerate() {
            conn.execute_deferred_row(sql, params, u64::try_from(index).unwrap_or(u64::MAX))?;
        }
        conn.finish_deferred()
    })
}

/// The agent that made every value-less write of `entity_name` in the frame, else `None`.
fn legacy_origin(touches: &[Touch], entity_name: &str) -> Option<String> {
    let mut origins = touches
        .iter()
        .filter(|touch| touch.entity_name == entity_name && touch.fields.is_none())
        .map(|touch| touch.origin_agent.as_deref());
    let first = origins.next()??;
    origins.all(|origin| origin == Some(first)).then(|| first.to_string())
}

/// Primary key values joined with `::` as a document's `_id` has them ([`document::id_part_text`]: a timestamp is its
/// epoch millis), or `None` when one is missing.
fn pk_text(facade: &EntityFacade, entity_name: &str, fields: &FieldMap) -> Option<String> {
    let names = facade
        .with_entity(entity_name, |entity, _, _| {
            Ok(entity
                .pk_field_names()
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>())
        })
        .ok()?;
    let mut parts = Vec::with_capacity(names.len());
    for name in &names {
        let text = key_part_text(fields.get(name.as_str())?)?;
        if text.is_empty() {
            return None;
        }
        parts.push(text);
    }
    (!parts.is_empty()).then(|| parts.join("::"))
}

/// One primary key value in a pending row's `primaryKey`: the text of a document's `_id`, so the delivery finds the
/// document it assembled for the record; `None` for a value that is no key text (null, bytes, a list, a map).
fn key_part_text(value: &Value) -> Option<String> {
    scalar_text(value).map(|_| document::id_part_text(value))
}

/// Every field of the row with these primary key values, read on the enlisted connection.
fn reread(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    entity_name: &str,
    fields: &FieldMap,
    run: Run,
) -> Result<Option<FieldMap>, Error> {
    let (names, pk_names) = facade.with_entity(entity_name, |entity, _, _| {
        Ok((
            entity.fields.iter().map(|field| field.name.clone()).collect::<Vec<_>>(),
            entity
                .pk_field_names()
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        ))
    })?;
    let mut conds = Vec::new();
    for name in &pk_names {
        match fields.get(name.as_str()) {
            Some(value) if !value.is_null() => {
                conds.push(Condition::equals(FieldRef::new(name.clone()), value.clone()))
            }
            _ => return Ok(None),
        }
    }
    let rows = select_rows(facade, conn, entity_name, &names, Condition::and(conds), run)?;
    Ok(rows.into_iter().next())
}

fn select_rows(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    entity_name: &str,
    names: &[String],
    condition: Condition,
    run: Run,
) -> Result<Vec<FieldMap>, Error> {
    let columns: Vec<&str> = names.iter().map(String::as_str).collect();
    let (sql, params) = select_sql(facade, entity_name, &columns, Some(condition))?;
    let rows = in_place(facade, conn, entity_name, run, false, |conn| {
        probe_query(conn, &sql, &params)
    })?;
    Ok(rows
        .iter()
        .map(|row| {
            names
                .iter()
                .map(|name| {
                    (
                        Arc::from(name.as_str()),
                        cell_value(row, name).cloned().unwrap_or(Value::Null),
                    )
                })
                .collect()
        })
        .collect())
}

/// Walk relationship steps back from rows of the last entity to the primary entity's ids.
/// How many related keys one query of [`walk_to_primary`] looks up.
const RELATED_BATCH: usize = 200;

fn walk_to_primary(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    path: &[(String, String)],
    rows: Vec<FieldMap>,
    run: Run,
) -> Result<Vec<String>, Error> {
    let mut rows = rows;
    for (parent, relationship) in path.iter().rev() {
        let (_, pairs) = crate::entity::query_rest::relationship_pairs(facade, parent, relationship)?;
        let names = facade.with_entity(parent, |entity, _, _| {
            Ok(entity.fields.iter().map(|field| field.name.clone()).collect::<Vec<_>>())
        })?;
        // The distinct keys of the parent rows, looked up up to 200 at a time.
        let mut keys: Vec<Vec<Value>> = Vec::new();
        let mut seen = HashSet::new();
        for row in &rows {
            let key: Option<Vec<Value>> = pairs
                .iter()
                .map(|(_, related)| row.get(related.as_str()).filter(|value| !value.is_null()).cloned())
                .collect();
            let Some(key) = key.filter(|key| !key.is_empty()) else {
                continue;
            };
            if seen.insert(format!("{key:?}")) {
                keys.push(key);
            }
        }
        let mut next = Vec::new();
        for batch in keys.chunks(RELATED_BATCH) {
            let condition = if pairs.len() == 1 {
                Condition::is_in(
                    FieldRef::new(pairs[0].0.clone()),
                    batch.iter().map(|key| key[0].clone()).collect(),
                )
            } else {
                Condition::or(
                    batch
                        .iter()
                        .map(|key| {
                            Condition::and(
                                pairs
                                    .iter()
                                    .zip(key)
                                    .map(|((field, _), value)| {
                                        Condition::equals(FieldRef::new(field.clone()), value.clone())
                                    })
                                    .collect(),
                            )
                        })
                        .collect(),
                )
            };
            next.extend(select_rows(facade, conn, parent, &names, condition, run)?);
            if next.len() > MAX_RELATED_DOCS {
                tracing::warn!(
                    entity = %parent,
                    limit = MAX_RELATED_DOCS,
                    "a related write reaches too many documents; rebuild the feed to index the rest"
                );
                next.truncate(MAX_RELATED_DOCS);
                break;
            }
        }
        rows = next;
    }
    let primary = path.first().map(|(entity, _)| entity.clone()).unwrap_or_default();
    let mut ids = Vec::new();
    let mut known = HashSet::new();
    for row in &rows {
        if let Some(id) = pk_text(facade, &primary, row) {
            if known.insert(id.clone()) {
                ids.push(id);
            }
        }
    }
    Ok(ids)
}

fn aggregate_touches(touches: &[Touch]) -> HashMap<String, Agg> {
    let mut aggs = HashMap::new();
    for touch in touches {
        if touch.entity_name == SKIP_FEED_ENTITY {
            continue;
        }
        let agg = aggs.entry(touch.entity_name.clone()).or_insert(Agg {
            saw_write: false,
            saw_delete: false,
        });
        match touch.operation.as_str() {
            "create" | "update" => agg.saw_write = true,
            "delete" => agg.saw_delete = true,
            _ => {}
        }
    }
    aggs.retain(|_, agg| agg.saw_write || agg.saw_delete);
    aggs
}

/// Take this frame's touches, so a `force-new` commit takes only its own.
fn take_frame_touches(frame: Option<u64>) -> Vec<Touch> {
    let Some(frame) = frame else {
        return Vec::new();
    };
    TOUCHES
        .with(|touches| touches.borrow_mut().remove(&frame))
        .unwrap_or_default()
}

fn remember_feed_services(facade: &EntityFacade, services: &[FeedServiceNames]) {
    if services.is_empty() {
        return;
    }
    with_load_slot(facade, |slot| {
        for service in services {
            slot.feed_services.insert(service.data_feed_id.clone(), service.clone());
        }
    });
}

/// The real-time feeds and the document targets they index, read once per feed definition generation (see
/// [`crate::entity::cache::feed_definition_generation`]) and kept on the facade.
pub(super) struct FeedConfig {
    generation: u64,
    targets: Vec<DocTarget>,
    /// A definition entity whose table was not there. The targets are then only what the other tables gave, and stand
    /// until the table is found ([`feed_config`]).
    missing: Option<Missing>,
}

/// A definition entity with no table, and when it was last looked for.
struct Missing {
    entity: &'static str,
    looked: std::sync::Mutex<Instant>,
}

impl FeedConfig {
    fn has_target(&self, entity_name: &str) -> bool {
        self.targets.iter().any(|target| target.entity_name == entity_name)
    }

    /// Whether a commit takes it as it is: no definition table is missing, or one was looked for a moment ago.
    fn stands(&self) -> bool {
        self.missing
            .as_ref()
            .is_none_or(|missing| lock(&missing.looked).elapsed() < LOOK_AGAIN)
    }
}

/// Let the next commit look for a missing definition table, as [`LOOK_AGAIN`] after the last look does.
#[cfg(test)]
pub(super) fn look_again_now(facade: &EntityFacade) {
    if let Some(missing) = kept_feed_config(facade)
        .as_ref()
        .and_then(|config| config.missing.as_ref())
    {
        *lock(&missing.looked) -= LOOK_AGAIN;
    }
}

/// The feed configuration as last read, when no definition was written since, a definition table missing or not.
fn kept_feed_config(facade: &EntityFacade) -> Option<Arc<FeedConfig>> {
    let generation = crate::entity::cache::feed_definition_generation(facade);
    with_load_slot_read(facade, |slot| slot.feed_config.clone()).filter(|config| config.generation == generation)
}

/// The feed configuration, from the facade when no definition was written since it was read. Otherwise the definitions
/// are read, once `batch` is answered, and kept, but by a frame with `own_definitions`, which reads its own uncommitted
/// ones.
///
/// While a definition table is missing, the first commit in each [`LOOK_AGAIN`] asks the catalog for it, with no failed
/// statement, and reads the definitions again once it is there: another process may have made it, which moves no
/// generation here. The other commits wait for nothing.
fn feed_config(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    batch: &mut Unanswered,
    own_definitions: bool,
    run: Run,
) -> Result<Arc<FeedConfig>, Error> {
    let generation = crate::entity::cache::feed_definition_generation(facade);
    let kept = kept_feed_config(facade).filter(|_| !own_definitions);
    if let Some(config) = kept.as_ref().filter(|config| config.stands()) {
        return Ok(Arc::clone(config));
    }
    batch.wait(conn)?;
    // A frame that reads one snapshot sees the definitions as they were at its first statement, which may be before the
    // last write of one: they are read in a transaction that begins now, so what is kept is of this generation.
    let fresh = !own_definitions && !run.committed && facade.snapshot_frame(PENDING_ENTITY);
    if let Some((config, missing)) = kept
        .as_ref()
        .and_then(|config| Some((config, config.missing.as_ref()?)))
    {
        *lock(&missing.looked) = Instant::now();
        let (dialect, table) = facade.with_entity(missing.entity, |entity, dialect, _| {
            Ok((dialect.clone(), entity.table_name.clone()))
        })?;
        let found = in_place(facade, conn, missing.entity, run, fresh, |conn| {
            crate::entity::meta::table_exists_conn(conn, &dialect, &table)
        })?;
        if !found {
            return Ok(Arc::clone(config));
        }
    }
    let mut definitions = Definitions {
        facade,
        conn,
        run,
        fresh,
        missing: None,
    };
    let feed_rows = definitions.rows(
        "moqui.entity.feed.DataFeed",
        &["dataFeedId", "feedReceiveServiceName", "feedDeleteServiceName"],
        Some(Condition::equals("dataFeedTypeEnumId", Value::string(REALTIME_PUSH))),
    )?;
    let mut services = Vec::new();
    for row in &feed_rows {
        let data_feed_id = cell_string(row, "dataFeedId");
        if data_feed_id.is_empty() {
            continue;
        }
        services.push(FeedServiceNames {
            data_feed_id,
            receive_service: cell_string(row, "feedReceiveServiceName"),
            delete_service: cell_string(row, "feedDeleteServiceName"),
        });
    }
    let targets = if services.is_empty() {
        Vec::new()
    } else {
        let feed_ids: Vec<String> = services.iter().map(|service| service.data_feed_id.clone()).collect();
        feed_targets(&mut definitions, &feed_ids)?
    };
    remember_feed_services(facade, &services);
    let config = Arc::new(FeedConfig {
        generation,
        targets,
        missing: definitions.missing.map(|entity| Missing {
            entity,
            looked: std::sync::Mutex::new(Instant::now()),
        }),
    });
    if !own_definitions {
        let missing = |config: &FeedConfig| config.missing.as_ref().map(|missing| missing.entity);
        let known = with_load_slot(facade, |slot| {
            let kept = slot.feed_config.as_ref();
            let known = kept.is_some_and(|kept| kept.generation == generation && missing(kept) == missing(&config));
            if kept.is_none_or(|kept| kept.generation <= generation) {
                slot.feed_config = Some(Arc::clone(&config));
            }
            known
        });
        if let Some(entity) = missing(&config).filter(|_| !known) {
            tracing::warn!(
                entity,
                "a data feed definition entity has no table, so writes may not be indexed; later commits look for it again"
            );
        }
    }
    Ok(config)
}

/// The reads of the feed and document definitions for one [`FeedConfig`].
struct Definitions<'a> {
    facade: &'a EntityFacade,
    conn: &'a mut dyn DbConnection,
    run: Run,
    fresh: bool,
    /// The first definition entity found to have no table.
    missing: Option<&'static str>,
}

impl Definitions<'_> {
    /// The rows of a definition entity, read in the database it is in; none when it has no table, which is noted.
    fn rows(
        &mut self,
        entity_name: &'static str,
        columns: &[&str],
        condition: Option<Condition>,
    ) -> Result<Vec<DbRow>, Error> {
        let (sql, params) = select_sql(self.facade, entity_name, columns, condition)?;
        let rows = in_place(self.facade, self.conn, entity_name, self.run, self.fresh, |conn| {
            probe_behind(conn, None, true, |conn| conn.query(&sql, &params).map(Some))
        })?;
        if rows.is_none() {
            self.missing.get_or_insert(entity_name);
        }
        Ok(rows.unwrap_or_default())
    }
}

fn feed_targets(definitions: &mut Definitions<'_>, feed_ids: &[String]) -> Result<Vec<DocTarget>, Error> {
    let facade = definitions.facade;
    let links = definitions.rows(
        "moqui.entity.feed.DataFeedDocument",
        &["dataFeedId", "dataDocumentId"],
        None,
    )?;
    let documents = definitions.rows(
        "moqui.entity.document.DataDocument",
        &["dataDocumentId", "primaryEntityName"],
        None,
    )?;
    let fields = definitions.rows(
        "moqui.entity.document.DataDocumentField",
        &["dataDocumentId", "fieldPath", "fieldNameAlias"],
        None,
    )?;
    let condition_rows = definitions.rows(
        "moqui.entity.document.DataDocumentCondition",
        &["dataDocumentId", "fieldNameAlias", "fieldValue"],
        None,
    )?;
    let mut paths: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for row in &fields {
        let document = cell_string(row, "dataDocumentId");
        let path = cell_string(row, "fieldPath");
        if document.is_empty() || path.is_empty() || path.contains('(') {
            continue;
        }
        paths
            .entry(document)
            .or_default()
            .push((path, cell_string(row, "fieldNameAlias")));
    }
    let mut conditions: HashMap<(String, String), String> = HashMap::new();
    for row in &condition_rows {
        conditions.insert(
            (cell_string(row, "dataDocumentId"), cell_string(row, "fieldNameAlias")),
            cell_string(row, "fieldValue"),
        );
    }
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for link in &links {
        let feed_id = cell_string(link, "dataFeedId");
        if !feed_ids.iter().any(|id| id == &feed_id) {
            continue;
        }
        let document_id = cell_string(link, "dataDocumentId");
        let Some(primary) = documents.iter().find_map(|row| {
            if cell_string(row, "dataDocumentId") == document_id {
                let name = cell_string(row, "primaryEntityName");
                if name.is_empty() {
                    None
                } else {
                    Some(name)
                }
            } else {
                None
            }
        }) else {
            continue;
        };
        let Some(primary_full) = model_name(facade, &primary) else {
            tracing::warn!(entity = %primary, document = %document_id, "data document primary entity is not defined");
            continue;
        };
        let document_paths: Vec<(String, String)> = paths.get(&document_id).cloned().unwrap_or_default();
        let field_paths: Vec<String> = document_paths.iter().map(|(path, _)| path.clone()).collect();
        push_target(
            &mut targets,
            &mut seen,
            &document_id,
            &primary_full,
            &primary_full,
            None,
        );
        for (name, steps) in related_entities(facade, &primary_full, &field_paths) {
            push_target(&mut targets, &mut seen, &document_id, &name, &primary_full, Some(steps));
        }
        for (entity_name, names, entity_conditions) in
            document_fields(facade, &primary_full, &document_id, &document_paths, &conditions)
        {
            if let Some(target) = targets
                .iter_mut()
                .find(|target| target.data_document_id == document_id && target.entity_name == entity_name)
            {
                target.fields.extend(names);
                target.conditions.extend(entity_conditions);
            }
        }
    }
    Ok(targets)
}

/// An entity of a document, its fields, and the conditions on them.
type EntityFields = (String, HashSet<String>, Vec<(String, String)>);

/// Java's `getDataDocumentEntityInfo`: walking each field path from the primary entity, the fields of each entity
/// that make its documents change (the field at the end of a path, and the key fields of each relationship taken
/// from an entity), and the conditions on those fields, by the alias of the document field.
fn document_fields(
    facade: &EntityFacade,
    primary: &str,
    document_id: &str,
    paths: &[(String, String)],
    conditions: &HashMap<(String, String), String>,
) -> Vec<EntityFields> {
    let mut out: Vec<EntityFields> = Vec::new();
    let mut add = |entity: &str, field: &str, condition: Option<(String, String)>| {
        let index = match out.iter().position(|(name, _, _)| name == entity) {
            Some(index) => index,
            None => {
                out.push((entity.to_string(), HashSet::new(), Vec::new()));
                out.len() - 1
            }
        };
        out[index].1.insert(field.to_string());
        if let Some(condition) = condition {
            out[index].2.push(condition);
        }
    };
    for (path, alias) in paths {
        let parts = field_path_to_list(path);
        let Some((field, relationships)) = parts.split_last() else {
            continue;
        };
        let mut current = primary.to_string();
        let mut reached = true;
        for rel_name in relationships {
            let step = facade
                .with_entity(&current, |entity, _, _| {
                    Ok(entity
                        .relationship(rel_name)
                        .map(|rel| (rel.related.clone(), rel.key_pairs.clone())))
                })
                .ok()
                .flatten();
            let Some((related, pairs)) = step else {
                reached = false;
                break;
            };
            for (key, _) in &pairs {
                add(&current, key, None);
            }
            let Some(full) = model_name(facade, &related) else {
                reached = false;
                break;
            };
            current = full;
        }
        if reached {
            // a key of a json field changes with its field, and a condition on it is left to the document's own find
            let json = JsonKey::split(field).map(|(field, _)| field);
            let condition = (!alias.is_empty() && json.is_none())
                .then(|| conditions.get(&(document_id.to_string(), alias.clone())))
                .flatten()
                .map(|value| (field.clone(), value.clone()));
            add(&current, json.unwrap_or(field), condition);
        }
    }
    out
}

/// Add a target, or add a path to an existing one. `steps` is `None` for the primary entity.
fn push_target(
    targets: &mut Vec<DocTarget>,
    seen: &mut HashSet<(String, String)>,
    document_id: &str,
    entity_name: &str,
    primary_entity: &str,
    steps: Option<Vec<(String, String)>>,
) {
    if seen.insert((document_id.to_string(), entity_name.to_string())) {
        targets.push(DocTarget {
            data_document_id: document_id.to_string(),
            entity_name: entity_name.to_string(),
            primary: steps.is_none(),
            primary_entity: primary_entity.to_string(),
            paths: steps.into_iter().collect(),
            fields: HashSet::new(),
            conditions: Vec::new(),
        });
    } else if let Some(steps) = steps {
        if let Some(target) = targets
            .iter_mut()
            .find(|target| target.data_document_id == document_id && target.entity_name == entity_name)
        {
            if !target.paths.contains(&steps) {
                target.paths.push(steps);
            }
        }
    }
}

/// Each entity on a field path below the primary, with the `(entity, relationship)` steps that
/// reach it.
fn related_entities(facade: &EntityFacade, primary: &str, paths: &[String]) -> Vec<(String, Vec<(String, String)>)> {
    let mut names: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for path in paths {
        let parts = field_path_to_list(path);
        // The relationships, before the field.
        let Some((_, relationships)) = parts
            .split_last()
            .filter(|(_, relationships)| !relationships.is_empty())
        else {
            continue;
        };
        let mut current = primary.to_string();
        let mut steps: Vec<(String, String)> = Vec::new();
        for rel_name in relationships {
            let next = facade
                .with_entity(&current, |entity, _, _| {
                    Ok(entity.relationship(rel_name).map(|rel| rel.related.clone()))
                })
                .ok()
                .flatten();
            let Some(next) = next else {
                break;
            };
            let Some(full) = model_name(facade, &next) else {
                break;
            };
            steps.push((current.clone(), rel_name.clone()));
            let entry = (full.clone(), steps.clone());
            if !names.contains(&entry) {
                names.push(entry);
            }
            current = full;
        }
    }
    names
}

fn primary_keys(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    entity_name: &str,
) -> Result<Option<Vec<String>>, Error> {
    let (sql, pk_names) = match xmin_query(facade, entity_name)? {
        Some(query) => query,
        None => {
            tracing::warn!(entity = %entity_name, "data feed primary keys need postgres xmin");
            return Ok(Some(Vec::new()));
        }
    };
    let rows = probe_query(conn, &sql, &[])?;
    let mut keys = Vec::new();
    for row in &rows {
        let mut parts = Vec::new();
        let mut complete = true;
        for name in &pk_names {
            match cell_value(row, name)
                .and_then(key_part_text)
                .filter(|text| !text.is_empty())
            {
                Some(text) => parts.push(text),
                None => complete = false,
            }
        }
        if complete && !parts.is_empty() {
            keys.push(parts.join("::"));
        }
    }
    Ok(Some(keys))
}

fn xmin_query(facade: &EntityFacade, entity_name: &str) -> Result<Option<(String, Vec<String>)>, Error> {
    facade.with_entity(entity_name, |entity, dialect, _| {
        if entity.is_view || !dialect.name.to_ascii_lowercase().starts_with("postgres") {
            return Ok(None);
        }
        // Not a view, so its primary key names are those of its primary key fields.
        let pk_fields: Vec<_> = entity.fields.iter().filter(|field| field.is_pk).collect();
        if pk_fields.is_empty() {
            return Ok(None);
        }
        let names: Vec<String> = pk_fields.iter().map(|field| field.name.clone()).collect();
        let columns = pk_fields
            .iter()
            .map(|field| {
                format!(
                    "{} AS {}",
                    quote_column(dialect, &field.column_name),
                    quote_ident(dialect, &field.name)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {columns} FROM {} WHERE xmin::text = txid_current()::text",
            quote_physical_ident(dialect, &entity.table_name)
        );
        Ok(Some((sql, names)))
    })
}

fn pending_insert_sql(facade: &EntityFacade) -> Result<String, Error> {
    facade.with_entity("moqui.entity.feed.DataFeedPending", |entity, dialect, _| {
        insert(
            entity,
            dialect,
            &[
                "dataFeedPendingId",
                "dataDocumentId",
                "entityName",
                "primaryKey",
                "operation",
                "originAgentId",
                "lastUpdatedStamp",
            ],
        )
    })
}

fn select_sql(
    facade: &EntityFacade,
    entity_name: &str,
    columns: &[&str],
    condition: Option<Condition>,
) -> Result<(String, Vec<Value>), Error> {
    facade.with_entity(entity_name, |entity, dialect, _| {
        let fields: Vec<FieldRef> = columns.iter().copied().map(FieldRef::new).collect();
        let statement = select(
            entity,
            dialect,
            &fields,
            condition.as_ref(),
            &[],
            LimitOffset::default(),
        )?;
        Ok((statement.sql, statement.params))
    })
}

/// A read in its own savepoint, which goes out behind what is unanswered (the previous probe's release): a savepoint
/// that waited for that release was a round trip of its own for every read after the first, 20 of place#Order's 66
/// (plans/archive/Profiling2.md R54). A failure of an earlier statement comes out of the read, as [`earlier_failure`].
pub(super) fn probe_query(conn: &mut dyn DbConnection, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
    probe_behind(conn, Vec::new(), true, |conn| conn.query(sql, params))
}

/// A savepoint that could not be rolled back: the transaction is unusable and must not commit.
#[derive(Debug)]
struct Unusable(Error);

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for Unusable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

fn unusable(undo: Error) -> Error {
    Error::new(format!(
        "could not roll back savepoint {SAVEPOINT}, the transaction is unusable: {undo}"
    ))
    .with_source(Unusable(undo))
}

/// A failure of the transaction's statements before the feed's: the transaction cannot commit.
fn earlier_failure(err: Error) -> Error {
    Error::new(format!("the transaction's writes before the data feed failed: {err}")).with_source(Unusable(err))
}

fn is_unusable(err: &Error) -> bool {
    let mut current = Some(err as &dyn std::error::Error);
    while let Some(item) = current {
        if item.is::<Unusable>() {
            return true;
        }
        current = item.source();
    }
    false
}

/// Runs `run` inside a savepoint. A missing table gives `missing`, once the savepoint is rolled back; if that rollback
/// fails the transaction is unusable, so that error is returned. With `behind`, the savepoint goes out behind
/// statements still unanswered ([`DbConnection::savepoint_behind`]). A failure of theirs then comes out of `run`, and the rollback to the savepoint
/// fails (the transaction failed before it was made): that is the error, naming their failure.
fn probe_behind<T>(
    conn: &mut dyn DbConnection,
    missing: T,
    behind: bool,
    run: impl FnOnce(&mut dyn DbConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    if behind {
        conn.savepoint_behind(SAVEPOINT).map_err(unusable)?;
    } else {
        conn.savepoint(SAVEPOINT).map_err(unusable)?;
    }
    match run(conn) {
        Ok(value) => {
            conn.release_savepoint(SAVEPOINT).map_err(unusable)?;
            Ok(value)
        }
        Err(err) => {
            let undone = conn
                .rollback_to_savepoint(SAVEPOINT)
                .and_then(|()| conn.release_savepoint(SAVEPOINT));
            match undone {
                Err(undo) if behind => {
                    tracing::debug!("Could not roll back savepoint {SAVEPOINT} after a failed probe: {undo}");
                    Err(earlier_failure(err))
                }
                Err(undo) => {
                    tracing::warn!("Could not roll back savepoint {SAVEPOINT} after a failed probe: {err}");
                    Err(unusable(undo))
                }
                Ok(()) if relation_missing(&err) => Ok(missing),
                Ok(()) => Err(err),
            }
        }
    }
}

fn relation_missing(err: &Error) -> bool {
    let text = error_chain(err).to_ascii_lowercase();
    let missing = text.contains("does not exist")
        || text.contains("doesn't exist")
        || text.contains("unknown table")
        || text.contains("42p01");
    missing && (text.contains("relation") || text.contains("table") || text.contains("42p01"))
}

fn cell_value<'a>(row: &'a DbRow, name: &str) -> Option<&'a Value> {
    row.columns
        .iter()
        .find(|(column, _)| column.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn cell_string(row: &DbRow, name: &str) -> String {
    match cell_value(row, name) {
        Some(value) => scalar_text(value).unwrap_or_default(),
        None => String::new(),
    }
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::I32(number) => Some(number.to_string()),
        Value::I64(number) => Some(number.to_string()),
        Value::F64(number) => Some(number.to_string()),
        Value::Decimal(number) => Some(number.to_string()),
        Value::Timestamp(timestamp) => Some(timestamp.to_string()),
        Value::Date(date) => Some(date.to_string()),
        Value::Time(time) => Some(time.to_string()),
        Value::Bytes(_) | Value::List(_) | Value::Map(_) | Value::Object(_) => None,
    }
}

#[cfg(test)]
mod filter_tests {
    use std::collections::HashSet;

    use crate::entity::FieldMap;

    use moqui_lib::object::Value;

    use super::{touch_feeds, DocTarget, Touch};

    fn map(pairs: &[(&str, &str)]) -> FieldMap {
        pairs
            .iter()
            .map(|(name, value)| ((*name).into(), Value::string(*value)))
            .collect()
    }

    /// Java's `dataFeedCheckAndRegister`: fed only when a document field is set or changed and no document condition
    /// is contradicted.
    #[test]
    fn a_write_is_fed_only_when_a_document_field_changes_and_the_conditions_hold() {
        let target = DocTarget {
            data_document_id: "D".to_string(),
            entity_name: "E".to_string(),
            primary: true,
            primary_entity: "E".to_string(),
            paths: Vec::new(),
            fields: HashSet::from(["name".to_string(), "kind".to_string()]),
            conditions: vec![("kind".to_string(), "Good".to_string())],
        };
        let touch = |operation: &str, fields: FieldMap, old: Option<FieldMap>| Touch {
            entity_name: "E".to_string(),
            operation: operation.to_string(),
            fields: Some(std::sync::Arc::new(fields)),
            old,
            origin_agent: None,
            feed_off: false,
        };
        let feeds = |touch: &Touch| touch_feeds(&target, touch, touch.fields.as_ref().unwrap());
        assert!(feeds(&touch("create", map(&[("id", "1"), ("name", "a")]), None)));
        assert!(!feeds(&touch("create", map(&[("id", "1"), ("other", "x")]), None)));
        assert!(!feeds(&touch("create", map(&[("name", "a"), ("kind", "Bad")]), None)));
        let before = map(&[("id", "1"), ("name", "a"), ("other", "x")]);
        assert!(!feeds(&touch(
            "update",
            map(&[("id", "1"), ("name", "a"), ("other", "y")]),
            Some(before.clone())
        )));
        assert!(feeds(&touch(
            "update",
            map(&[("id", "1"), ("name", "b")]),
            Some(before)
        )));
        assert!(feeds(&touch("update", map(&[("id", "1"), ("name", "a")]), None)));
        assert!(feeds(&touch("delete", map(&[("id", "1")]), None)));
    }
}
