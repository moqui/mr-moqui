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

//! `type="vector"` entity fields (docs/data/Vector-Search.md): where their state is kept, the job that fills the ones
//! the framework fills, the write of the ones the application fills, and what a nearest find asks of them.
//!
//! A vector field is four columns beside the entity's table that no entity select or write names
//! ([`moqui_db::sql::VectorColumns`]). They are there only on Postgres with `pgvector`; without it the feature is
//! absent: every entry point here answers with an error that says why, and [`EntityFacade::vector_status`] lets a
//! screen hide what it would have offered.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use moqui_db::model::VectorField;
use moqui_db::sql::{
    count_pending_vectors, field_sql_type, select_pending_vectors, touch_vector, update_vector, vector_dialect,
    vector_type_query, Condition, PendingVectors, VectorWrite, VECTOR_STAMP_FIELD,
};
use moqui_lib::codec::fnv1a;
use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, to_plain_string, Value};

use super::exec::{execute_conn, execute_tx, query_conn, query_tx};
use super::facade::EntityFacade;
use super::value::EntityArtifact;
use super::vector::{pgvector_version, vector_literal, EmbeddingProfile, SharedEmbedder};
use crate::driver::DbConnection;
use crate::transaction::{TransactionAttribute, TransactionManager};

/// Rows the fill job reads in one call when the caller names no limit, and the most it takes.
pub const VECTOR_FILL_LIMIT: usize = 200;
pub const VECTOR_FILL_MOST: usize = 5000;
/// Texts sent to the embedder in one batch.
const FILL_BATCH: usize = 32;
/// The most rows a backlog count counts.
const BACKLOG_CAP: u64 = 1_000_000;
/// The stamp of a vector the application set as numbers: no model of the framework's made it.
pub const APPLICATION_STAMP: &str = "application";
/// The hash column of a row whose text the embedder failed on: the row waits no longer until it is written again.
const FAILED_HASH: &str = "failed";
/// How long a "not available" answer is kept before the database is asked again.
const RECHECK: Duration = Duration::from_secs(60);
/// The rows a nearest find returns when neither it nor the find names a limit, and the most it returns.
pub const NEAREST_LIMIT: usize = 10;
pub const NEAREST_MOST: usize = 1000;

/// What the facade knows of vector fields. In a slot, so the facade itself has no field for it.
#[derive(Default)]
pub(crate) struct VectorState {
    profiles: Vec<EmbeddingProfile>,
    embedders: HashMap<String, SharedEmbedder>,
    /// The `pgvector` version of each entity group's database that has the extension.
    support: HashMap<String, (u32, u32, u32)>,
    /// The fields whose columns are in place with their profile's type.
    ready: HashSet<(String, String)>,
    /// Why a field is not available, and when that was found.
    problems: HashMap<(String, String), (String, Instant)>,
}

/// What a nearest find compares with.
#[derive(Clone, Debug, PartialEq)]
pub enum NearestInput {
    /// Text the field's profile embeds as a query.
    Text(String),
    /// A vector of the profile's length.
    Vector(Vec<f32>),
}

/// The nearest part of an [`super::EntityFind`].
#[derive(Clone, Debug, PartialEq)]
pub struct NearestQuery {
    pub field: String,
    pub input: NearestInput,
    /// The most rows; the find's own limit when none, else [`NEAREST_LIMIT`].
    pub limit: Option<usize>,
    /// The least cosine similarity (1 is the same direction) a row may have.
    pub min_score: Option<f64>,
}

/// What an application sets a vector field of a row to.
#[derive(Clone, Debug, PartialEq)]
pub enum VectorInput {
    /// Text the field's profile embeds as a document.
    Text(String),
    Vector(Vec<f32>),
    /// No vector: the row is left out of nearest finds.
    Clear,
}

/// Whether a vector field can be used, for a screen that shows a "similar" action only when it can.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorStatus {
    pub available: bool,
    /// Why not, in a sentence; empty when available.
    pub reason: String,
    pub profile: String,
    pub dimensions: usize,
    pub framework_filled: bool,
    /// Whether text can be embedded for it (a nearest find by text, the fill job): an embedder is installed, and
    /// may have a text now.
    pub embeds_text: bool,
}

/// What one run of the fill job did for one field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VectorFill {
    /// Rows read as waiting.
    pub read: usize,
    /// Rows given a new vector.
    pub embedded: usize,
    /// Rows written since they were embedded whose text did not change: only their mark moved.
    pub unchanged: usize,
    /// Rows with no text in their source fields: stored without a vector.
    pub empty: usize,
    /// Rows the embedder failed on, left without a vector until they are written again.
    pub failed: usize,
    /// Rows another write got to first; they wait for the next run.
    pub skipped: usize,
}

/// A vector field resolved for use: its definition, its profile, and the database's `pgvector`.
pub(crate) struct VectorTarget {
    pub field: VectorField,
    pub profile: EmbeddingProfile,
    pub embedder: Option<SharedEmbedder>,
    /// The profile has an embedder, whose model is outside this server, and no text goes to one now.
    pub outside_refused: bool,
    pub version: (u32, u32, u32),
}

impl VectorTarget {
    /// The embedder, or the error of a profile with none installed, or with none that may have a text now.
    pub fn embedder(&self) -> Result<&SharedEmbedder, Error> {
        self.embedder.as_ref().ok_or_else(|| {
            if self.outside_refused {
                return Error::new(format!(
                    "the model of embedding-profile {} is outside this server, and an account here is kept from such \
                     models, so no text is embedded by it (docs/ai/Guarded-Accounts.md)",
                    self.profile.name
                ));
            }
            Error::new(format!(
                "no embedder is installed for embedding-profile {}, so no text can be embedded for it \
                 (docs/data/Vector-Search.md)",
                self.profile.name
            ))
        })
    }

    /// The stamp of the vectors the profile's embedder makes; `None` with no embedder.
    pub fn stamp(&self) -> Option<String> {
        self.embedder
            .as_ref()
            .map(|embedder| self.source_stamp(embedder.as_ref()))
    }

    // A different source list or order changes the embedded text even on rows nobody has rewritten.
    fn source_stamp(&self, embedder: &dyn super::vector::Embedder) -> String {
        let stamp = self.profile.stamp(embedder);
        if self.field.framework_filled() {
            let sources = self.field.embed_from.join(",");
            format!("{stamp}:{:016x}", fnv1a(sources.as_bytes()))
        } else {
            stamp
        }
    }

    /// The vector of a query text, by the profile's query prefix or else the embedder's own way with a query.
    pub fn embed_query(&self, text: &str) -> Result<Vec<f32>, Error> {
        let embedder = self.embedder()?;
        let cut = cut_chars(text.trim(), self.profile.max_chars);
        let vectors = if self.profile.query_prefix.is_empty() {
            embedder.embed_query(&[cut])?
        } else {
            embedder.embed_quick(&[format!("{}{cut}", self.profile.query_prefix)])?
        };
        self.one_vector(vectors)
    }

    fn one_vector(&self, mut vectors: Vec<Vec<f32>>) -> Result<Vec<f32>, Error> {
        let vector = vectors
            .pop()
            .filter(|_| vectors.is_empty())
            .ok_or_else(|| Error::new("the embedder did not answer with one vector for one text"))?;
        self.check_length(&vector)?;
        Ok(vector)
    }

    pub fn check_length(&self, vector: &[f32]) -> Result<(), Error> {
        if vector.len() != self.profile.dimensions {
            return Err(Error::new(format!(
                "a vector of {} numbers does not fit embedding-profile {}, which has {} dimensions",
                vector.len(),
                self.profile.name,
                self.profile.dimensions
            )));
        }
        if vector.iter().any(|number| !number.is_finite()) {
            return Err(Error::new("a vector has a number that is not finite"));
        }
        Ok(())
    }
}

fn cut_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((at, _)) => text[..at].to_string(),
        None => text.to_string(),
    }
}

fn unavailable(entity: &str, field: &str, reason: &str) -> Error {
    Error::new(format!(
        "vector field {entity}.{field} is not available: {reason} (docs/data/Vector-Search.md)"
    ))
}

/// The installed `pgvector` version of the connection's database, if it has the extension.
fn read_pgvector(conn: &mut dyn DbConnection) -> Result<Option<(u32, u32, u32)>, Error> {
    let rows = query_conn(
        conn,
        "SELECT extversion FROM pg_extension WHERE extname = 'vector'",
        &[],
    )?;
    Ok(rows
        .first()
        .and_then(|row| row.columns.first())
        .map(|(_, value)| pgvector_version(&to_plain_string(value))))
}

impl EntityFacade {
    fn vectors<R>(&self, body: impl FnOnce(&VectorState) -> R) -> R {
        self.with_slot_read(VectorState::default, body)
    }

    fn vectors_mut<R>(&self, body: impl FnOnce(&mut VectorState) -> R) -> R {
        self.with_slot(VectorState::default, body)
    }

    /// The conf's `embedding-profile` elements ([`super::vector::profiles_from_conf`]). Set when the facade opens; a
    /// changed profile takes a restart, since it can change a column's type.
    pub fn set_embedding_profiles(&self, profiles: Vec<EmbeddingProfile>) {
        self.vectors_mut(|state| {
            state.profiles = profiles;
            state.ready.clear();
            state.problems.clear();
        });
    }

    pub fn embedding_profiles(&self) -> Vec<EmbeddingProfile> {
        self.vectors(|state| state.profiles.clone())
    }

    pub fn embedding_profile(&self, name: &str) -> Option<EmbeddingProfile> {
        self.vectors(|state| state.profiles.iter().find(|profile| profile.name == name).cloned())
    }

    /// Install the embedder of a profile. The texts of entity rows go only to a local embedder unless the profile says
    /// `allow-remote="true"`.
    ///
    /// # Errors
    ///
    /// Returns an error for a profile the conf does not have, an embedder of another length than the profile's, or an
    /// embedder that is not local for a profile that does not allow one.
    pub fn install_vector_embedder(&self, profile: &str, embedder: SharedEmbedder) -> Result<(), Error> {
        let found = self
            .embedding_profile(profile)
            .ok_or_else(|| Error::new(format!("embedding-profile {profile} is not in the conf")))?;
        if embedder.dimensions() != found.dimensions {
            return Err(Error::new(format!(
                "embedding-profile {profile} has {} dimensions and its embedder {} has {}; set dimensions to the \
                 model's, or shorten=\"true\" for a model trained to be cut",
                found.dimensions,
                embedder.model(),
                embedder.dimensions()
            )));
        }
        if !embedder.is_local() && !found.allow_remote {
            return Err(Error::new(format!(
                "embedding-profile {profile}: its embedder {} is not local, and the text of entity rows goes to a \
                 remote model only when the profile says allow-remote=\"true\"",
                embedder.model()
            )));
        }
        self.vectors_mut(|state| {
            state.embedders.insert(profile.to_string(), embedder);
        });
        Ok(())
    }

    /// The embedder of a profile that may have a text now, and whether the one installed may not: a model outside this
    /// server while the framework keeps every text from such models.
    fn embedder_now(&self, profile: &str) -> (Option<SharedEmbedder>, bool) {
        let installed = self.vectors(|state| state.embedders.get(profile).cloned());
        let refused = installed
            .as_ref()
            .is_some_and(|embedder| !embedder.is_local() && (crate::hooks::get().outside_embedding_refused)(self));
        (installed.filter(|_| !refused), refused)
    }

    /// Every vector field of the model: entity name and field name, in the entities' order.
    pub fn vector_fields(&self) -> Vec<(String, String)> {
        self.with_model(|model| {
            let mut out = Vec::new();
            for entity in model.entities() {
                for vector in &entity.vectors {
                    out.push((entity.full_name.clone(), vector.name.clone()));
                }
            }
            out.sort();
            out
        })
    }

    /// The `pgvector` version of a group's database, read with `conn` the first time and kept. With `create`, the
    /// extension is created when the database offers it and does not have it yet (the table check); `None` when it
    /// cannot be had.
    pub(crate) fn pgvector_of_group(
        &self,
        conn: &mut dyn DbConnection,
        group: &str,
        create: bool,
    ) -> Option<(u32, u32, u32)> {
        if let Some(version) = self.vectors(|state| state.support.get(group).copied()) {
            return Some(version);
        }
        let mut version = match read_pgvector(conn) {
            Ok(version) => version,
            Err(err) => {
                tracing::warn!(error = %err, "Could not read the pgvector extension of entity group {group}");
                return None;
            }
        };
        if version.is_none() && create {
            let offered = query_conn(conn, "SELECT 1 FROM pg_available_extensions WHERE name = 'vector'", &[])
                .is_ok_and(|rows| !rows.is_empty());
            if offered {
                match execute_conn(conn, "CREATE EXTENSION IF NOT EXISTS vector", &[]) {
                    Ok(_) => {
                        tracing::info!("Created the pgvector extension in the database of entity group {group}");
                        version = read_pgvector(conn).ok().flatten();
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "Could not create the pgvector extension in the database of entity group {group}");
                    }
                }
            }
        }
        if let Some(version) = version {
            self.vectors_mut(|state| {
                state.support.insert(group.to_string(), version);
            });
        }
        version
    }

    pub(crate) fn vector_ready(&self, entity: &str, field: &str) {
        self.vectors_mut(|state| {
            let key = (entity.to_string(), field.to_string());
            state.problems.remove(&key);
            state.ready.insert(key);
        });
    }

    pub(crate) fn vector_problem(&self, entity: &str, field: &str, reason: String) {
        self.vectors_mut(|state| {
            let key = (entity.to_string(), field.to_string());
            state.ready.remove(&key);
            state.problems.insert(key, (reason, Instant::now()));
        });
    }

    /// Whether the field can be used, and why not.
    pub fn vector_status(&self, entity: &str, field: &str) -> VectorStatus {
        let definition = self.with_entity(entity, |definition, _, _| {
            Ok(definition
                .vector(field)
                .cloned()
                .map(|vector| (definition.full_name.clone(), vector)))
        });
        let Ok(Some((full_name, vector))) = definition else {
            return VectorStatus {
                available: false,
                reason: format!("{entity} has no vector field {field}"),
                profile: String::new(),
                dimensions: 0,
                framework_filled: false,
                embeds_text: false,
            };
        };
        let profile = self.embedding_profile(&vector.profile);
        let embeds_text = self.embedder_now(&vector.profile).0.is_some();
        let outcome = self.vector_target(&full_name, field);
        VectorStatus {
            available: outcome.is_ok(),
            reason: outcome.err().map(|err| err.message().to_string()).unwrap_or_default(),
            dimensions: profile.as_ref().map_or(0, |profile| profile.dimensions),
            profile: vector.profile.clone(),
            framework_filled: vector.framework_filled(),
            embeds_text,
        }
    }

    /// The field resolved for use.
    ///
    /// # Errors
    ///
    /// Returns an error that says why the field is not available: no such field, a database other than Postgres, no
    /// `pgvector` extension, a profile the conf does not have, or columns that are not there with the profile's type.
    pub(crate) fn vector_target(&self, entity: &str, field: &str) -> Result<VectorTarget, Error> {
        if self.sim_active() {
            return Err(Error::new(format!(
                "Vector operations on {entity}.{field} cannot run in a simulation"
            )));
        }
        let (full_name, vector, dialect_name, group) = self.with_entity(entity, |definition, dialect, _| {
            if definition.is_view {
                return Err(Error::new(format!(
                    "{} is a view-entity; a vector field is read on its own entity",
                    definition.full_name
                )));
            }
            let vector = definition
                .vector(field)
                .cloned()
                .ok_or_else(|| Error::new(format!("{} has no vector field {field}", definition.full_name)))?;
            let supported = vector_dialect(dialect);
            if supported {
                moqui_db::sql::VectorColumns::of(&vector, dialect).check(definition, dialect)?;
            }
            Ok((
                definition.full_name.clone(),
                vector,
                (!supported).then(|| dialect.name.clone()),
                definition.group.clone(),
            ))
        })?;
        if let Some(dialect_name) = dialect_name {
            return Err(unavailable(
                &full_name,
                field,
                &format!("its database is {dialect_name}, and vector fields need Postgres with the pgvector extension"),
            ));
        }
        let profile = self.embedding_profile(&vector.profile).ok_or_else(|| {
            unavailable(
                &full_name,
                field,
                &format!("embedding-profile {} is not in the conf", vector.profile),
            )
        })?;
        let group = group.unwrap_or_else(|| self.inner.default_group.clone());
        let key = (full_name.clone(), field.to_string());
        let (ready, problem, version) = self.vectors(|state| {
            (
                state.ready.contains(&key),
                state
                    .problems
                    .get(&key)
                    .filter(|(_, at)| at.elapsed() < RECHECK)
                    .map(|(reason, _)| reason.clone()),
                state.support.get(&group).copied(),
            )
        });
        if let Some(reason) = problem {
            return Err(unavailable(&full_name, field, &reason));
        }
        let version = match (ready, version) {
            (true, Some(version)) => version,
            // The table check did not run for it (the datasource adds nothing at runtime), or it found the feature
            // absent a while ago: look at the database as it is.
            _ => {
                // the table check, where the datasource has one, adds the columns
                let _ = self.table_ready(&full_name);
                if let (true, Some(version)) =
                    self.vectors(|state| (state.ready.contains(&key), state.support.get(&group).copied()))
                {
                    version
                } else {
                    match self.probe_vector(&full_name, &vector, &profile, &group) {
                        Ok(version) => {
                            self.vector_ready(&full_name, field);
                            version
                        }
                        Err(reason) => {
                            self.vector_problem(&full_name, field, reason.clone());
                            return Err(unavailable(&full_name, field, &reason));
                        }
                    }
                }
            }
        };
        let (embedder, outside_refused) = self.embedder_now(&vector.profile);
        Ok(VectorTarget {
            field: vector,
            profile,
            embedder,
            outside_refused,
            version,
        })
    }

    /// Read whether the database has the extension and the field's column with the profile's type.
    fn probe_vector(
        &self,
        entity: &str,
        vector: &VectorField,
        profile: &EmbeddingProfile,
        group: &str,
    ) -> Result<(u32, u32, u32), String> {
        let found = self.with_group(entity, |definition, dialect, _, tx| {
            let query = vector_type_query(definition, vector, dialect, None);
            tx.with_connection(|conn| {
                let version = self.pgvector_of_group(conn, group, false);
                let column = query_conn(conn, &query.sql, &query.params)?
                    .first()
                    .and_then(|row| row.columns.first())
                    .map(|(_, value)| to_plain_string(value));
                Ok((version, column))
            })
        });
        match found {
            Err(err) => Err(format!("its database could not be read: {}", err.message())),
            Ok((None, _)) => Err(format!(
                "the database of entity group {group} has no pgvector extension"
            )),
            Ok((Some(_), None)) => Err("its columns are not in the table; the table check adds them".to_string()),
            Ok((Some(version), Some(column))) if column == profile.column_type() => Ok(version),
            Ok((Some(_), Some(column))) => Err(format!(
                "its column is {column} and embedding-profile {} says {}; check ownership and migrate incompatible application vectors explicitly",
                profile.name,
                profile.column_type()
            )),
        }
    }

    /// How many rows of a framework-filled field wait for the job, counted up to a million.
    ///
    /// # Errors
    ///
    /// Returns the error of a field that is not available or that the application fills.
    pub fn vector_backlog(&self, entity: &str, field: &str) -> Result<u64, Error> {
        let target = self.vector_target(entity, field)?;
        let stamp = target.stamp();
        self.with_group(entity, |definition, dialect, _, tx| {
            if !target.field.framework_filled() {
                return Err(Error::new(format!(
                    "{}.{field} has no embed-from: the application sets its vectors, and no row waits for the framework",
                    definition.full_name
                )));
            }
            let mut total = 0;
            let mut reasons = vec![PendingVectors::Changed];
            if let Some(stamp) = stamp.as_deref() {
                reasons.push(PendingVectors::OtherStamp(stamp));
            }
            for which in reasons {
                let count = count_pending_vectors(definition, &target.field, dialect, which, BACKLOG_CAP);
                let rows = query_tx(tx, &count.sql, &count.params)?;
                total += rows
                    .first()
                    .and_then(|row| row.columns.first())
                    .and_then(|(_, value)| to_plain_string(value).parse::<u64>().ok())
                    .unwrap_or(0);
            }
            Ok(total)
        })
    }

    /// Embed up to `limit` waiting rows of a framework-filled field: rows never embedded or written since, then rows
    /// embedded under another model. The row's own fields, stamp, audit log and caches are not touched.
    ///
    /// # Errors
    ///
    /// Returns the error of a field that is not available, that the application fills, or that has no embedder, and
    /// the embedder's error when its model is not answering (the rows still wait).
    pub fn embed_pending_vectors(&self, entity: &str, field: &str, limit: usize) -> Result<VectorFill, Error> {
        let target = self.vector_target(entity, field)?;
        let embedder = target.embedder()?.clone();
        let stamp = target.source_stamp(embedder.as_ref());
        let limit = if limit == 0 {
            VECTOR_FILL_LIMIT
        } else {
            limit.min(VECTOR_FILL_MOST)
        };
        let vector_type = target.profile.column_type();
        // The rows are read and the rows that need no model are written; then the model works with no entity
        // definition or connection held; then each batch's vectors are written.
        let (mut fill, waiting) = self.with_group(entity, |definition, dialect, _, tx| {
            if !target.field.framework_filled() {
                return Err(Error::new(format!(
                    "{}.{field} has no embed-from: the application sets its vectors",
                    definition.full_name
                )));
            }
            let keys: Vec<String> = definition
                .fields
                .iter()
                .filter(|key| key.is_pk)
                .map(|key| key.name.clone())
                .collect();
            let mut rows = {
                let select =
                    select_pending_vectors(definition, &target.field, dialect, PendingVectors::Changed, limit)?;
                query_tx(tx, &select.sql, &select.params)?
            };
            if rows.len() < limit {
                let select = select_pending_vectors(
                    definition,
                    &target.field,
                    dialect,
                    PendingVectors::OtherStamp(&stamp),
                    limit - rows.len(),
                )?;
                rows.extend(query_tx(tx, &select.sql, &select.params)?);
            }
            let mut fill = VectorFill {
                read: rows.len(),
                ..VectorFill::default()
            };
            // (key, the row's stamp, text hash, text): the rows that need the model
            let mut waiting = Vec::new();
            // The writes of the rows that need no model, and whether each is an empty text (else unchanged text).
            // Every group of writes commits in a transaction of its own (`write_apart`), so no row of the table is
            // held locked while the model works or while the caller's transaction stays open.
            let mut plain: Vec<(moqui_db::sql::Statement, bool)> = Vec::new();
            for row in &rows {
                let key: Vec<(String, Value)> = keys
                    .iter()
                    .map(|name| (name.clone(), row.get(name).cloned().unwrap_or(Value::Null)))
                    .collect();
                let at = row.get(VECTOR_STAMP_FIELD).cloned().unwrap_or(Value::Null);
                let text = cut_chars(
                    target
                        .field
                        .embed_from
                        .iter()
                        .filter_map(|source| row.get(source))
                        .map(to_plain_string)
                        .map(|part| part.trim().to_string())
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                        .as_str(),
                    target.profile.max_chars,
                );
                let stored_stamp = row.get("vectorModel").map(to_plain_string).unwrap_or_default();
                let stored_hash = row.get("vectorHash").map(to_plain_string).unwrap_or_default();
                if text.is_empty() {
                    let write = VectorWrite {
                        literal: None,
                        vector_type: &vector_type,
                        stamp: Some(&stamp),
                        hash: None,
                        at,
                        guard: true,
                        scope: None,
                    };
                    plain.push((update_vector(definition, &target.field, dialect, &key, &write)?, true));
                    continue;
                }
                let hash = format!("{:016x}", fnv1a(text.as_bytes()));
                if stored_stamp == stamp && stored_hash == hash {
                    plain.push((touch_vector(definition, &target.field, dialect, &key, &at)?, false));
                    continue;
                }
                waiting.push((key, at, hash, text));
            }
            for group in plain.chunks(FILL_BATCH) {
                let wrote = write_apart(tx, group.iter().map(|(statement, _)| statement))?;
                for ((_, empty), wrote) in group.iter().zip(wrote) {
                    if *empty {
                        count(&mut fill, wrote, |fill| &mut fill.empty);
                    } else {
                        count(&mut fill, wrote, |fill| &mut fill.unchanged);
                    }
                }
            }
            Ok((fill, waiting))
        })?;
        {
            for batch in waiting.chunks(FILL_BATCH) {
                let texts: Vec<String> = batch
                    .iter()
                    .map(|(_, _, _, text)| format!("{}{text}", target.profile.document_prefix))
                    .collect();
                let vectors: Vec<Option<Vec<f32>>> = match embedder.embed_for_site_index(&texts) {
                    Ok(vectors) if vectors.len() == texts.len() => vectors.into_iter().map(Some).collect(),
                    Ok(vectors) => {
                        return Err(Error::new(format!(
                            "the embedder of embedding-profile {} answered {} vectors for {} texts",
                            target.profile.name,
                            vectors.len(),
                            texts.len()
                        )))
                    }
                    Err(err) if !embedder.retries_each(&err) => return Err(err),
                    // one text the model fails on does not hold up the others: each alone
                    Err(_) => {
                        let mut each = Vec::with_capacity(texts.len());
                        for text in &texts {
                            match embedder.embed_for_site_index(std::slice::from_ref(text)) {
                                Ok(mut vectors) if vectors.len() == 1 => each.push(vectors.pop()),
                                Ok(_) => each.push(None),
                                Err(err) if !embedder.retries_each(&err) => return Err(err),
                                Err(err) => {
                                    tracing::warn!(error = %err, "Could not embed a row of {entity} for its field {field}");
                                    each.push(None);
                                }
                            }
                        }
                        each
                    }
                };
                let wrote = self.with_group(entity, |definition, dialect, _, tx| {
                    let mut updates = Vec::with_capacity(batch.len());
                    for ((key, at, hash, _), vector) in batch.iter().zip(vectors) {
                        let literal = match vector {
                            Some(vector) => {
                                target.check_length(&vector)?;
                                Some(vector_literal(&vector))
                            }
                            None => None,
                        };
                        let write = VectorWrite {
                            literal: literal.as_deref(),
                            vector_type: &vector_type,
                            stamp: Some(&stamp),
                            hash: Some(if literal.is_some() { hash.as_str() } else { FAILED_HASH }),
                            at: at.clone(),
                            guard: true,
                            scope: None,
                        };
                        updates.push((
                            update_vector(definition, &target.field, dialect, key, &write)?,
                            literal.is_some(),
                        ));
                    }
                    let wrote = write_apart(tx, updates.iter().map(|(statement, _)| statement))?;
                    Ok(updates
                        .iter()
                        .map(|(_, embedded)| *embedded)
                        .zip(wrote)
                        .collect::<Vec<(bool, u64)>>())
                })?;
                for (embedded, wrote) in wrote {
                    if embedded {
                        count(&mut fill, wrote, |fill| &mut fill.embedded);
                    } else {
                        count(&mut fill, wrote, |fill| &mut fill.failed);
                    }
                }
            }
        }
        Ok(fill)
    }

    /// Set, or clear, the vector of one row of a field the application fills. `key` is the row's primary key by field
    /// name. True when the row was there.
    ///
    /// # Errors
    ///
    /// Returns the error of a field that is not available or that the framework fills, a key that is not the whole
    /// primary key, a vector of another length than the profile's, and for text the error of a profile with no
    /// embedder. The caller needs update authorization on the entity.
    pub fn set_vector(
        &self,
        entity: &str,
        key: &[(String, Value)],
        field: &str,
        input: &VectorInput,
    ) -> Result<bool, Error> {
        // As for a find, authorize the full name even when a script uses the short name.
        let full_name = self.with_entity(entity, |definition, _, _| {
            let wanted: Vec<&str> = definition
                .fields
                .iter()
                .filter(|field| field.is_pk)
                .map(|field| field.name.as_str())
                .collect();
            if wanted.is_empty()
                || wanted.len() != key.len()
                || !wanted.iter().all(|name| key.iter().any(|(given, _)| given == name))
            {
                return Err(Error::new(format!(
                    "a vector of {} is set by its whole primary key: {}",
                    definition.full_name,
                    wanted.join(", ")
                )));
            }
            Ok(definition.full_name.clone())
        })?;
        let entity = full_name.as_str();
        let _artifact = EntityArtifact::push(self, entity, "update", "setVector")?;
        let target = self.vector_target(entity, field)?;
        if target.field.framework_filled() {
            return Err(Error::new(format!(
                "{entity}.{field} has embed-from: the framework fills it from those fields, and it is not set by hand"
            )));
        }
        // Apply the update artifact's row scope in the UPDATE itself, including clears.
        let scope = if crate::hooks::entered() && !(crate::hooks::get().authz_disabled)() {
            // what the user finds, and of those what they may write
            let found = (crate::hooks::get().entity_filters)(entity, None);
            match self.write_filter(entity).filter(|filter| filter.refuses()) {
                Some(filter) => Some(filter.held_to(found.unwrap_or_else(|| Condition::and(Vec::new())))),
                None => found,
            }
        } else {
            None
        };
        let (literal, stamp, hash) = match input {
            VectorInput::Clear => (None, None, None),
            VectorInput::Vector(vector) => {
                target.check_length(vector)?;
                (Some(vector_literal(vector)), Some(APPLICATION_STAMP.to_string()), None)
            }
            VectorInput::Text(text) => {
                let embedder = target.embedder()?;
                let cut = cut_chars(text.trim(), target.profile.max_chars);
                if cut.is_empty() {
                    (None, None, None)
                } else {
                    let vectors = embedder.embed(&[format!("{}{cut}", target.profile.document_prefix)])?;
                    let vector = target.one_vector(vectors)?;
                    (
                        Some(vector_literal(&vector)),
                        Some(target.profile.stamp(embedder.as_ref())),
                        Some(format!("{:016x}", fnv1a(cut.as_bytes()))),
                    )
                }
            }
        };
        let vector_type = target.profile.column_type();
        super::cache::flush_held_parents(self, scope.as_ref())?;
        self.with_group(entity, |definition, dialect, _, tx| {
            let write = VectorWrite {
                literal: literal.as_deref(),
                vector_type: &vector_type,
                stamp: stamp.as_deref(),
                hash: hash.as_deref(),
                at: now_stamp(tx),
                guard: false,
                scope: scope.as_ref(),
            };
            let update = update_vector(definition, &target.field, dialect, key, &write)?;
            Ok(execute_tx(tx, &update.sql, &update.params)? > 0)
        })
    }

    /// The SQL type of the embedded-at column of an entity's vector fields: its `lastUpdatedStamp`'s.
    pub(crate) fn vector_stamp_type(
        definition: &moqui_db::model::EntityDefinition,
        dialect: &moqui_db::dialect::Dialect,
        model: &moqui_db::model::EntityModel,
    ) -> String {
        definition
            .field(VECTOR_STAMP_FIELD)
            .and_then(|stamp| field_sql_type(model, dialect, stamp).ok())
            .unwrap_or_else(|| "TIMESTAMPTZ".to_string())
    }
}

/// Run the fill job's statements in one transaction of their own, committed before this returns, whatever
/// transaction the caller is in: the rows they write stay locked only for these statements. The rows each wrote.
fn write_apart<'a>(
    tx: &TransactionManager,
    statements: impl Iterator<Item = &'a moqui_db::sql::Statement>,
) -> Result<Vec<u64>, Error> {
    tx.run(TransactionAttribute::ForceNew, None, || {
        statements
            .map(|statement| execute_tx(tx, &statement.sql, &statement.params))
            .collect()
    })
}

fn count(fill: &mut VectorFill, wrote: u64, which: impl FnOnce(&mut VectorFill) -> &mut usize) {
    if wrote > 0 {
        *which(fill) += 1;
    } else {
        fill.skipped += 1;
    }
}

/// When the transaction in place began, else now, as a row's `lastUpdatedStamp` is made.
fn now_stamp(tx: &TransactionManager) -> Value {
    let millis = tx.start_time_millis().filter(|millis| *millis > 0).unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .unwrap_or(0)
    });
    basic_convert(&Value::I64(millis), "Timestamp").value
}

/// The settings a nearest find of `limit` rows runs under, each for its one statement, as the search store's
/// (`hnsw.ef_search` at least the page, and from pgvector 0.8 an iterative scan so a filter does not leave it short).
pub(crate) fn nearest_settings(version: (u32, u32, u32), limit: usize) -> Vec<(&'static str, String)> {
    let mut out = vec![("hnsw.ef_search", limit.clamp(40, 1000).to_string())];
    if version >= (0, 8, 0) {
        out.push(("hnsw.iterative_scan", "strict_order".to_string()));
    }
    out
}

/// Run a nearest select with its settings in force for the statement alone.
pub(crate) fn query_nearest(
    tx: &TransactionManager,
    sql: &str,
    params: &[Value],
    settings: &[(&'static str, String)],
) -> Result<Vec<crate::driver::DbRow>, Error> {
    tx.run(TransactionAttribute::UseOrBegin, None, || {
        tx.with_connection(|conn| {
            for (name, value) in settings {
                // a name and a value this code made, never a caller's text
                execute_conn(conn, &format!("SET LOCAL {name} = '{value}'"), &[])?;
            }
            let rows = query_conn(conn, sql, params)?;
            for (name, _) in settings {
                execute_conn(conn, &format!("SET LOCAL {name} TO DEFAULT"), &[])?;
            }
            Ok(rows)
        })
    })
}

#[cfg(test)]
#[path = "vector_field_tests.rs"]
mod tests;
