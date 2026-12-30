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

//! The Postgres search backend.
//!
//! One table per data document in the `search` schema: `doc_id` (the record id), `indexed_at`,
//! `body` (the nested document as `jsonb`), a typed column `f_<name>` for each root field, and a
//! generated `all_text` vector over every string and number in the body. Child arrays stay in
//! `body`. `search.document_index` records each table and the signature of the shape it was made
//! with, so a definition change rebuilds the table.
//!
//! DDL runs on a reserve connection, autocommit. Reads run on the caller's connection, inside its
//! transaction when one is open. Writes join the caller's transaction or begin their own.

pub mod agg;
pub mod compile;
mod partitions;

pub use partitions::PartitionReport;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use jiff::Timestamp;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use compile::{
    column, column_type, ident, literal, typed_param, Compiler, Located, Sql, TextSetup, NORM_TITLE, RANKED_TEXT,
};

use super::highlight::highlights;
use super::mapping::{DocumentMapping, FieldKind};
use super::query::Query;
use super::{lock, Agg, Capability, Rank, ReplicaStatus, SearchBackend, SearchHit, SearchPage, SearchRequest};
use crate::driver::{DbConnection, DbRow};
use crate::entity::document::Document;
use crate::transaction::{TransactionAttribute, TransactionManager};

pub const DEFAULT_SCHEMA: &str = "search";
/// How long a missing table is believed without looking again.
const ABSENT_TTL: Duration = Duration::from_secs(10);

pub struct PostgresBackend {
    tx: TransactionManager,
    /// A physical replica of the store for searches, aggregations, and `get_document`.
    read: Option<TransactionManager>,
    /// Reads that ran on the primary because a fresh read timed out or the replica failed.
    fallbacks: AtomicU64,
    schema: String,
    trigram: bool,
    /// The text configuration and title fold the tables are made with.
    text: TextSetup,
    /// True when `text` folds accents (`unaccent`).
    accent: bool,
    /// Embedding storage, when semantic search is enabled and `pgvector` is installed.
    vectors: Option<VectorStore>,
    /// The version of the `pgvector` extension in the database, read when [`Self::vectors`] is set: what a nearest
    /// neighbor query may ask of it ([`Self::semantic_settings`]).
    vector_version: (u32, u32, u32),
    /// Signature of each table known to exist.
    known: Mutex<HashMap<String, String>>,
    /// When each document id was last found to have no table. Trusted for [`ABSENT_TTL`], since
    /// another node may make the table.
    absent: Mutex<HashMap<String, Instant>>,
    /// One `ensure_index` at a time in this process; the advisory lock covers other processes.
    ensuring: Mutex<()>,
    /// Day partitions for the telemetry tables made from now on (`partition-telemetry`).
    partitioning: Option<partitions::Partitioning>,
    /// Whether each telemetry table, by document id, is partitioned, as last read.
    partitioned: Mutex<HashMap<String, bool>>,
    /// Telemetry tables whose partitions this process has kept ahead.
    maintained: Mutex<HashSet<String>>,
    /// A lock for each telemetry table, by document id, held while its days are made at its first use in this
    /// process, so its other writers wait for them and another table's do not.
    maintaining: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Telemetry tables warned about as not partitioned.
    warned: Mutex<HashSet<String>>,
}

/// How embeddings are stored: `halfvec` or `vector`, of `dimensions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorStore {
    pub representation: String,
    pub dimensions: usize,
}

impl VectorStore {
    fn column_type(&self) -> String {
        format!("{}({})", self.representation, self.dimensions)
    }
}

pub use crate::entity::vector::vector_literal;

/// The least `pgvector` with the `halfvec` type.
const HALFVEC_SINCE: (u32, u32, u32) = (0, 7, 0);
/// The least `pgvector` whose HNSW scan goes on past its first candidates until enough rows pass the filter
/// (`hnsw.iterative_scan`).
const ITERATIVE_SINCE: (u32, u32, u32) = (0, 8, 0);
/// The bounds of `hnsw.ef_search`, and its default.
const EF_SEARCH: (usize, usize) = (40, 1000);
/// The most documents [`SearchBackend::embedding_backlog`] counts for each of its two reasons.
const BACKLOG_CAP: u64 = 1_000_000;
/// A document that waits for an embedding because it was never embedded or was indexed again since: the vector, or
/// the mark of a failure, is of another body than the stored one. Written the same way in the index of the waiting
/// documents and in each statement that reads by it, so the planner takes the index.
const PENDING: &str = "embedding_indexed_at IS DISTINCT FROM indexed_at";
/// A document embedded, or marked failed, from the stored body under another stamp than the one bound twice between
/// these parts: `<` or `>` rather than `<>`, which the index of the stamps cannot answer.
const OTHER_STAMP_START: &str = "(embedding_model < ";
const OTHER_STAMP_MIDDLE: &str = " OR embedding_model > ";
const OTHER_STAMP_END: &str = ") AND embedding_indexed_at IS NOT DISTINCT FROM indexed_at";

/// The settings a nearest neighbor query of `k` rows runs under, each for its one statement: `hnsw.ef_search` at
/// least `k` (the index hands back no more candidates than that, 40 by default, so a larger page came back short),
/// and from pgvector 0.8 `hnsw.iterative_scan`, so a filter that drops candidates does not leave the page short.
pub fn semantic_settings(version: (u32, u32, u32), k: usize) -> Vec<(&'static str, String)> {
    let mut out = vec![("hnsw.ef_search", k.clamp(EF_SEARCH.0, EF_SEARCH.1).to_string())];
    if version >= ITERATIVE_SINCE {
        out.push(("hnsw.iterative_scan", "strict_order".to_string()));
    }
    out
}

/// A nearest-neighbor request: the query vector, the model its embeddings come from, a filter, and how many hits.
pub struct SemanticQuery<'a> {
    pub vector: &'a [f32],
    pub model: &'a str,
    pub filter: Option<&'a Query>,
    pub k: usize,
}

/// The nearest-neighbor statement: per document type, the closest `k` embedded with `model` that
/// match `filter`, cosine distance on the HNSW index, then the closest `k` of those.
///
/// # Errors
///
/// Returns an error when the filter does not compile against a document.
pub fn semantic_sql(
    schema: &str,
    text: &TextSetup,
    store: &VectorStore,
    mappings: &[Arc<DocumentMapping>],
    query: &SemanticQuery<'_>,
) -> Result<Sql, Error> {
    let &SemanticQuery {
        vector,
        model,
        filter,
        k,
    } = query;
    let cast = store.column_type();
    let literal_vector = vector_literal(vector);
    let mut parts = Vec::new();
    for mapping in mappings {
        let compiler = Compiler::with_text(mapping, text);
        let table = format!("{}.{}", ident(schema), ident(&mapping.physical_name));
        let mut part = Sql::new(format!(
            "(SELECT {} AS document_id, {} AS index_name, doc_id, body::text AS body, (1 - (embedding <=> ",
            literal(&mapping.document_id),
            literal(&mapping.physical_name)
        ));
        part.param(Value::string(&literal_vector)).push(&format!(
            "::{cast}))::float8 AS score FROM {table} WHERE embedding IS NOT NULL AND embedding_model = "
        ));
        part.param(Value::string(model));
        if let Some(filter) = filter {
            part.push(" AND ");
            part.append(compiler.where_sql(filter)?);
        }
        part.push(" ORDER BY embedding <=> ");
        part.param(Value::string(&literal_vector))
            .push(&format!("::{cast} LIMIT {k})"));
        parts.push(part);
    }
    let mut out = Sql::new("SELECT * FROM (");
    for (index, part) in parts.into_iter().enumerate() {
        if index > 0 {
            out.push(" UNION ALL ");
        }
        out.append(part);
    }
    out.push(&format!(
        ") AS s ORDER BY score DESC, document_id ASC, doc_id ASC LIMIT {k}"
    ));
    Ok(out)
}

/// Where one read runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Primary,
    Replica,
}

/// How often a fresh read asks the replica how far it has replayed.
const REPLAY_POLL: Duration = Duration::from_millis(20);

impl PostgresBackend {
    /// Open the store: create the schema, `pg_trgm` when it can, and the registry table.
    ///
    /// # Errors
    ///
    /// Returns an error when the schema or the registry cannot be created.
    pub fn open(tx: TransactionManager, schema: Option<&str>) -> Result<Self, Error> {
        let schema = schema.unwrap_or(DEFAULT_SCHEMA).to_string();
        let quoted = ident(&schema);
        let trigram = tx.with_reserve(|conn| {
            conn.execute(&format!("CREATE SCHEMA IF NOT EXISTS {quoted}"), &[])?;
            let trigram = match conn.execute("CREATE EXTENSION IF NOT EXISTS pg_trgm", &[]) {
                Ok(_) => true,
                Err(err) => {
                    tracing::warn!(error = %err, "pg_trgm is not available; contains searches will scan");
                    false
                }
            };
            conn.execute(
                &format!(
                    "CREATE TABLE IF NOT EXISTS {quoted}.document_index (document_id text PRIMARY KEY, \
                     index_name text, physical_name text NOT NULL, signature text NOT NULL, \
                     created_at timestamptz NOT NULL DEFAULT now())"
                ),
                &[],
            )?;
            Ok(trigram)
        })?;
        Ok(Self {
            tx,
            read: None,
            fallbacks: AtomicU64::new(0),
            schema,
            trigram,
            text: TextSetup::default(),
            accent: false,
            vectors: None,
            vector_version: (0, 0, 0),
            known: Mutex::new(HashMap::new()),
            absent: Mutex::new(HashMap::new()),
            ensuring: Mutex::new(()),
            partitioning: None,
            partitioned: Mutex::new(HashMap::new()),
            maintained: Mutex::new(HashSet::new()),
            maintaining: Mutex::new(HashMap::new()),
            warned: Mutex::new(HashSet::new()),
        })
    }

    /// Store embeddings when `conf` enables semantic search and the `pgvector` extension can be
    /// created; otherwise a warning, and no semantic capability. Enabling it adds the vector columns to the tables
    /// there are, keeping their documents ([`Self::vector_changes`]).
    ///
    /// The extension is updated to the version its files have when the database holds an older one (a newer
    /// embedded Postgres, a package update), where this role may: a role that may not is told so and the older one
    /// serves. `halfvec` needs pgvector 0.7.
    ///
    /// # Errors
    ///
    /// Returns an error when the conf is enabled with zero dimensions, or more than an index of the representation
    /// takes.
    pub fn with_semantic(mut self, conf: &crate::search::semantic::SemanticConf) -> Result<Self, Error> {
        if !conf.enabled {
            return Ok(self);
        }
        if conf.dimensions == 0 {
            return Err(Error::new("semantic search needs dimensions above 0"));
        }
        if let Some((_, most)) = crate::entity::vector::REPRESENTATIONS
            .iter()
            .find(|(representation, _)| *representation == conf.representation)
        {
            if conf.dimensions > *most {
                return Err(Error::new(format!(
                    "semantic search with {} dimensions: an index of {} takes at most {most}",
                    conf.dimensions, conf.representation
                )));
            }
        }
        let version = self.tx.with_reserve(|conn| {
            conn.execute("CREATE EXTENSION IF NOT EXISTS vector", &[])?;
            let read = |conn: &mut dyn DbConnection| -> Result<(String, String), Error> {
                let rows = conn.query(
                    "SELECT e.extversion AS installed, COALESCE(a.default_version, e.extversion) AS available \
                     FROM pg_extension e LEFT JOIN pg_available_extensions a ON a.name = e.extname \
                     WHERE e.extname = 'vector'",
                    &[],
                )?;
                let text = |name: &str| {
                    rows.first()
                        .and_then(|row| row.get(name))
                        .map(to_plain_string)
                        .unwrap_or_default()
                };
                Ok((text("installed"), text("available")))
            };
            let (installed, available) = read(conn)?;
            if installed == available {
                return Ok(installed);
            }
            match conn.execute("ALTER EXTENSION vector UPDATE", &[]) {
                Ok(_) => {
                    tracing::info!(from = %installed, to = %available, "pgvector was updated in the database");
                    Ok(read(conn)?.0)
                }
                Err(err) => {
                    tracing::warn!(error = %err, installed = %installed, available = %available,
                        "pgvector in the database is older than its files and could not be updated; \
                         ALTER EXTENSION vector UPDATE as its owner");
                    Ok(installed)
                }
            }
        });
        match version {
            Ok(text) => {
                let version = crate::entity::vector::pgvector_version(&text);
                if conf.representation == "halfvec" && version < HALFVEC_SINCE {
                    tracing::warn!(version = %text,
                        "pgvector is older than 0.7 and has no halfvec; semantic search is off (update pgvector, or \
                         set semantic representation=\"vector\")");
                } else {
                    self.vector_version = version;
                    self.vectors = Some(VectorStore {
                        representation: conf.representation.clone(),
                        dimensions: conf.dimensions,
                    });
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "pgvector is not available; semantic search is off");
            }
        }
        Ok(self)
    }

    /// The version of `pgvector` in the database, when embeddings are stored.
    pub fn vector_version(&self) -> Option<(u32, u32, u32)> {
        self.vectors.as_ref().map(|_| self.vector_version)
    }

    /// Use the text search configuration `config` (default `simple`), folding accents when
    /// `unaccent` is set: a copy of the configuration with `unaccent` before its word dictionaries,
    /// and a lower-and-unaccent function for titles, both in the store's schema. When the
    /// `unaccent` extension cannot be created, accents are not folded and a warning says so. A
    /// change of either rebuilds every table on its next `ensure_index`.
    ///
    /// # Errors
    ///
    /// Returns an error when `config` does not exist or the configuration cannot be made.
    pub fn with_analysis(mut self, config: Option<&str>, unaccent: bool) -> Result<Self, Error> {
        let base = config.unwrap_or(compile::TS_CONFIG).to_string();
        let quoted = ident(&self.schema);
        let schema = self.schema.clone();
        let setup = self.tx.with_reserve(|conn| {
            let found = conn.query("SELECT 1 FROM pg_ts_config WHERE cfgname = ?", &[Value::string(&base)])?;
            if found.is_empty() {
                return Err(Error::new(format!("text search configuration {base} does not exist")));
            }
            if !unaccent {
                return Ok((
                    TextSetup {
                        config: base.clone(),
                        fold: "lower".to_string(),
                    },
                    false,
                ));
            }
            if let Err(err) = conn.execute("CREATE EXTENSION IF NOT EXISTS unaccent", &[]) {
                tracing::warn!(error = %err, "unaccent is not available; search does not fold accents");
                return Ok((
                    TextSetup {
                        config: base.clone(),
                        fold: "lower".to_string(),
                    },
                    false,
                ));
            }
            let rows = conn.query(
                "SELECT n.nspname AS schema FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace \
                 WHERE e.extname = 'unaccent'",
                &[],
            )?;
            let ext_schema = rows
                .first()
                .and_then(|row| row.get("schema"))
                .map(to_plain_string)
                .unwrap_or_else(|| "public".to_string());
            let ext = ident(&ext_schema);
            let name = format!("moqui_unaccent_{}", base.replace(|ch: char| !ch.is_ascii_alphanumeric(), "_"));
            let exists = conn.query(
                "SELECT 1 FROM pg_ts_config c JOIN pg_namespace n ON n.oid = c.cfgnamespace \
                 WHERE c.cfgname = ? AND n.nspname = ?",
                &[Value::string(&name), Value::string(&schema)],
            )?;
            if exists.is_empty() {
                // The dictionaries the base configuration gives words, after unaccent.
                let dicts = conn.query(
                    "SELECT d.dictname AS dict FROM pg_ts_config c JOIN pg_ts_config_map m ON m.mapcfg = c.oid \
                     JOIN pg_ts_dict d ON d.oid = m.mapdict \
                     WHERE c.cfgname = ? AND m.maptokentype = (SELECT tokid FROM ts_token_type('default') WHERE alias = 'word') \
                     ORDER BY m.mapseqno",
                    &[Value::string(&base)],
                )?;
                let dicts: Vec<String> = dicts
                    .iter()
                    .filter_map(|row| row.get("dict").map(to_plain_string))
                    .collect();
                let dicts = if dicts.is_empty() { vec!["simple".to_string()] } else { dicts };
                conn.execute(
                    &format!("CREATE TEXT SEARCH CONFIGURATION {quoted}.{} (COPY = {})", ident(&name), ident(&base)),
                    &[],
                )?;
                conn.execute(
                    &format!(
                        "ALTER TEXT SEARCH CONFIGURATION {quoted}.{} ALTER MAPPING FOR hword, hword_part, word WITH {ext}.unaccent, {}",
                        ident(&name),
                        dicts.iter().map(|dict| ident(dict)).collect::<Vec<_>>().join(", ")
                    ),
                    &[],
                )?;
            }
            // unaccent() is only stable; a generated column needs an immutable function.
            conn.execute(
                &format!(
                    "CREATE OR REPLACE FUNCTION {quoted}.moqui_fold(text) RETURNS text LANGUAGE sql IMMUTABLE PARALLEL SAFE \
                     AS $$ SELECT lower({ext}.unaccent({}::regdictionary, $1)) $$",
                    literal(&format!("{ext_schema}.unaccent"))
                ),
                &[],
            )?;
            Ok((
                TextSetup {
                    config: format!("{schema}.{name}"),
                    fold: format!("{quoted}.moqui_fold"),
                },
                true,
            ))
        })?;
        self.text = setup.0;
        self.accent = setup.1;
        Ok(self)
    }

    /// The embedding storage of `mapping`'s table: none for a telemetry table, whose rows (logs, metrics, traces)
    /// are never embedded.
    fn vectors_for(&self, mapping: &DocumentMapping) -> Option<&VectorStore> {
        if super::telemetry::is_telemetry_index(&mapping.document_id)
            || super::telemetry::is_telemetry_index(&mapping.physical_name)
        {
            return None;
        }
        self.vectors.as_ref()
    }

    /// The signature of a table's own shape: the stored shape and everything a table derives from text setup. With
    /// `vectors` empty it is the whole signature of a table with no vector columns.
    fn shape_signature(&self, mapping: &DocumentMapping, vectors: &str) -> String {
        let text = format!(
            "{}|config={}|fold={}|trigram={}|vectors={vectors}",
            mapping.signature(),
            self.text.config,
            self.text.fold,
            self.trigram,
        );
        format!("{:016x}", moqui_lib::codec::fnv1a(text.as_bytes()))
    }

    /// The registry signature: [`Self::shape_signature`] of the table without its vector columns and, for a table
    /// with them, `+v` and a hash of the vector column's type. The two parts are apart so a change of the vector
    /// setup alone (semantic search turned on, another number of dimensions) is told from a change of the table's
    /// shape: the first changes the vector columns in place and keeps the documents ([`Self::vector_changes`]), the
    /// second rebuilds the table.
    fn signature(&self, mapping: &DocumentMapping) -> String {
        let base = self.shape_signature(mapping, "");
        match self.vectors_for(mapping) {
            None => base,
            Some(store) => format!(
                "{base}+v{:08x}",
                moqui_lib::codec::fnv1a(store.column_type().as_bytes()) & 0xffff_ffff
            ),
        }
    }

    /// The signature a table with today's vector columns was registered with before signatures had two parts: the
    /// one hash over the shape and the vector column type. Its table is kept as it is and registered again.
    #[doc(hidden)]
    #[must_use]
    pub fn legacy_signature(&self, mapping: &DocumentMapping) -> Option<String> {
        self.vectors
            .as_ref()
            .map(|store| self.shape_signature(mapping, &store.column_type()))
    }

    fn embedding_column(conn: &mut dyn DbConnection, table: &str) -> Result<Option<String>, Error> {
        Ok(conn
            .query(
                "SELECT format_type(a.atttypid, a.atttypmod) AS kind FROM pg_attribute a \
             WHERE a.attrelid = to_regclass(?) AND a.attname = 'embedding' AND NOT a.attisdropped",
                &[Value::string(table)],
            )?
            .first()
            .and_then(|row| row.get("kind"))
            .map(to_plain_string))
    }

    /// The vector columns of a table.
    fn vector_columns(store: &VectorStore) -> [String; 3] {
        [
            format!("embedding {}", store.column_type()),
            "embedding_model text".to_string(),
            "embedding_indexed_at timestamptz".to_string(),
        ]
    }

    /// The name of one of the indexes of a table's vector columns: short and of the table's name by hash, since an
    /// index name is cut at 63 bytes.
    fn vector_index_name(mapping: &DocumentMapping, kind: &str) -> String {
        format!(
            "emb_{kind}_{:016x}",
            moqui_lib::codec::fnv1a(mapping.physical_name.as_bytes())
        )
    }

    /// The indexes of a table's vector columns, each made only when it is not there: the HNSW index of the
    /// embedded documents (partial: a document not yet embedded is not in it), the index of the documents waiting
    /// for an embedding, and the index of the stamps, by which the documents of an earlier stamp are found. The last
    /// two keep [`SearchBackend::pending_embeddings`] from reading the whole table each time the embedding job asks.
    fn vector_indexes(mapping: &DocumentMapping, table: &str, store: &VectorStore) -> Vec<String> {
        vec![
            format!(
                "CREATE INDEX IF NOT EXISTS {} ON {table} USING hnsw (embedding {}_cosine_ops) WHERE embedding IS NOT NULL",
                ident(&Self::vector_index_name(mapping, "hnsw")),
                store.representation
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {} ON {table} (indexed_at) WHERE {PENDING}",
                ident(&Self::vector_index_name(mapping, "wait")),
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {} ON {table} (embedding_model)",
                ident(&Self::vector_index_name(mapping, "model")),
            ),
        ]
    }

    /// What brings the vector columns of an existing table to the current setup, keeping its documents: nothing
    /// when the table needs none (and columns it has stay, unused); the helper indexes when the `embedding` column
    /// already has the wanted type; else the three columns dropped, with their indexes, and made again, so every
    /// document waits for an embedding.
    fn vector_changes(
        &self,
        conn: &mut dyn DbConnection,
        mapping: &DocumentMapping,
        table: &str,
    ) -> Result<Vec<String>, Error> {
        let Some(store) = self.vectors_for(mapping) else {
            return Ok(Vec::new());
        };
        let have = Self::embedding_column(conn, table)?;
        let want = store.column_type();
        let mut out = Vec::new();
        // the type may come back with its schema before it
        let same = have
            .as_deref()
            .is_some_and(|have| have == want || have.ends_with(&format!(".{want}")));
        if same {
            out.push(format!(
                "ALTER TABLE {table} ADD COLUMN IF NOT EXISTS embedding_model text, \
                 ADD COLUMN IF NOT EXISTS embedding_indexed_at timestamptz"
            ));
            let indexed = !conn
                .query(
                    "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid JOIN pg_am m ON m.oid = c.relam \
                     JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY (i.indkey) \
                     WHERE i.indrelid = to_regclass(?) AND m.amname = 'hnsw' AND a.attname = 'embedding' LIMIT 1",
                    &[Value::string(table)],
                )?
                .is_empty();
            let mut indexes = Self::vector_indexes(mapping, table, store);
            if indexed {
                // an index made before the indexes had names serves as it is
                indexes.remove(0);
            }
            out.extend(indexes);
            return Ok(out);
        }
        if have.is_some() {
            out.push(format!(
                "ALTER TABLE {table} DROP COLUMN IF EXISTS embedding, DROP COLUMN IF EXISTS embedding_model, \
                 DROP COLUMN IF EXISTS embedding_indexed_at"
            ));
        }
        out.push(format!(
            "ALTER TABLE {table} {}",
            Self::vector_columns(store)
                .iter()
                .map(|column| format!("ADD COLUMN {column}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out.extend(Self::vector_indexes(mapping, table, store));
        Ok(out)
    }

    /// The settings a nearest neighbor query of `k` rows runs under ([`semantic_settings`]).
    fn semantic_settings(&self, k: usize) -> Vec<(&'static str, String)> {
        semantic_settings(self.vector_version, k)
    }

    /// Run searches, aggregations, and `get_document` on `read`, a physical replica of this store
    /// (`read-url`). Index and schema writes, the registry, and reads inside a transaction on the
    /// primary stay on the primary.
    #[must_use]
    pub fn with_read_replica(mut self, read: TransactionManager) -> Self {
        self.read = Some(read);
        self
    }

    /// Where a read runs. With no replica, or inside a transaction on the primary, the primary.
    /// Otherwise the replica; for read-your-writes (`fresh_by`) only once it has replayed the
    /// primary's WAL position as of now, which covers each commit the caller already waited for.
    /// A read that cannot be fresh by the deadline runs on the primary.
    fn read_route(&self, fresh_by: Option<Instant>) -> Route {
        let Some(read) = &self.read else {
            return Route::Primary;
        };
        if self.tx.in_transaction() {
            return Route::Primary;
        }
        let Some(deadline) = fresh_by else {
            return Route::Replica;
        };
        let lsn = match self
            .tx
            .with_connection(|conn| conn.query("SELECT pg_current_wal_lsn()::text AS lsn", &[]))
        {
            Ok(rows) => rows.first().and_then(|row| row.get("lsn")).map(to_plain_string),
            Err(err) => {
                tracing::warn!(error = %err, "could not read the primary WAL position; the read runs on the primary");
                None
            }
        };
        let Some(lsn) = lsn else {
            self.fallbacks.fetch_add(1, Ordering::Relaxed);
            return Route::Primary;
        };
        // A read-url that is not in recovery has no replay position; it is as current as it gets.
        let check = "SELECT COALESCE(pg_last_wal_replay_lsn() >= ?::pg_lsn, true) AS caught_up";
        loop {
            match read.with_connection(|conn| conn.query(check, &[Value::string(&lsn)])) {
                Ok(rows) if rows.first().and_then(|row| row.get("caught_up")) == Some(&Value::Bool(true)) => {
                    return Route::Replica;
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "the search replica cannot be read; the read runs on the primary");
                    break;
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(REPLAY_POLL);
        }
        self.fallbacks.fetch_add(1, Ordering::Relaxed);
        Route::Primary
    }

    /// Run a read where `route` says. A replica error, such as a statement cancelled for replay,
    /// runs it again on the primary.
    fn query_on(&self, route: Route, sql: &Sql) -> Result<Vec<DbRow>, Error> {
        self.query_on_with(route, sql, &[])
    }

    /// [`Self::query_on`] with `settings` in force for the statement alone.
    fn query_on_with(&self, route: Route, sql: &Sql, settings: &[(&'static str, String)]) -> Result<Vec<DbRow>, Error> {
        match (route, &self.read) {
            (Route::Replica, Some(read)) => {
                tracing::debug!(sql = %sql.text, "search query on the replica");
                match bounded_query(read, sql, settings) {
                    Ok(rows) => Ok(rows),
                    Err(err) => {
                        tracing::warn!(error = %err, "search query failed on the replica; running it on the primary");
                        self.fallbacks.fetch_add(1, Ordering::Relaxed);
                        self.query_with(sql, settings)
                    }
                }
            }
            _ => self.query_with(sql, settings),
        }
    }

    pub fn schema(&self) -> &str {
        &self.schema
    }

    fn table(&self, mapping: &DocumentMapping) -> String {
        format!("{}.{}", ident(&self.schema), ident(&mapping.physical_name))
    }

    fn query(&self, sql: &Sql) -> Result<Vec<DbRow>, Error> {
        self.query_with(sql, &[])
    }

    fn query_with(&self, sql: &Sql, settings: &[(&'static str, String)]) -> Result<Vec<DbRow>, Error> {
        tracing::debug!(sql = %sql.text, "search query");
        bounded_query(&self.tx, sql, settings)
    }

    /// The signature the table of `document_id` was made with, `None` when there is no table (also when the registry
    /// still names one that is gone, which the next write makes again). A
    /// missing table is remembered for [`ABSENT_TTL`], so a search over a type that was never
    /// indexed does not take a reserve connection each time.
    fn registered(&self, document_id: &str) -> Result<Option<String>, Error> {
        if let Some(signature) = lock(&self.known).get(document_id) {
            return Ok(Some(signature.clone()));
        }
        if lock(&self.absent)
            .get(document_id)
            .is_some_and(|at| at.elapsed() < ABSENT_TTL)
        {
            return Ok(None);
        }
        let mut sql = Sql::new(format!(
            "SELECT signature, to_regclass(format('%I.%I', {}, physical_name))::text AS existing \
             FROM {}.document_index WHERE document_id = ",
            literal(&self.schema),
            ident(&self.schema)
        ));
        sql.param(Value::string(document_id));
        let rows = self.tx.with_reserve(|conn| conn.query(&sql.text, &sql.params))?;
        let found = rows
            .first()
            .filter(|row| row.get("existing").is_some_and(|value| !value.is_null()))
            .and_then(|row| row.get("signature"))
            .map(to_plain_string);
        match &found {
            Some(signature) => {
                lock(&self.absent).remove(document_id);
                lock(&self.known).insert(document_id.to_string(), signature.clone());
            }
            None => {
                lock(&self.absent).insert(document_id.to_string(), Instant::now());
            }
        }
        Ok(found)
    }

    fn create_statements(&self, mapping: &DocumentMapping) -> Vec<String> {
        let table = self.table(mapping);
        let split = self.new_split(mapping);
        let mut out = self.create_statements_for(mapping, &table, split);
        if let Some(split) = split {
            out.extend(self.default_partitions(mapping, &table, split));
        }
        out
    }

    /// The indexes of the typed column of the root field `name`.
    fn column_indexes(&self, table: &str, name: &str, kind: FieldKind) -> Vec<String> {
        let col = column(name);
        match kind {
            FieldKind::Text => {
                let config = literal(&self.text.config);
                let mut out = vec![format!(
                    "CREATE INDEX ON {table} USING gin (to_tsvector({config}, {col}))"
                )];
                if self.trigram {
                    out.push(format!("CREATE INDEX ON {table} USING gin ({col} gin_trgm_ops)"));
                }
                out
            }
            FieldKind::Keyword | FieldKind::Date | FieldKind::Long | FieldKind::Double => {
                vec![format!("CREATE INDEX ON {table} ({col})")]
            }
            FieldKind::Boolean | FieldKind::Binary => Vec::new(),
        }
    }

    /// A telemetry table whose mapping only gained root fields gets their typed columns and indexes, keeping its rows:
    /// the statements, or None when a column it has is gone or changed type, or nothing was added, so the change is
    /// not additive. Rows written before the change have the new columns empty.
    fn telemetry_additions(
        &self,
        conn: &mut dyn DbConnection,
        mapping: &DocumentMapping,
        table: &str,
    ) -> Result<Option<Vec<String>>, Error> {
        let rows = conn.query(
            "SELECT column_name, data_type FROM information_schema.columns WHERE table_schema = ? AND table_name = ?",
            &[Value::string(&self.schema), Value::string(&mapping.physical_name)],
        )?;
        let have: HashMap<String, String> = rows
            .iter()
            .filter_map(|row| {
                let name = to_plain_string(row.get("column_name")?);
                let kind = to_plain_string(row.get("data_type")?);
                name.starts_with("f_").then_some((name, kind))
            })
            .collect();
        let mut statements = Vec::new();
        let mut kept = 0;
        for (name, field) in &mapping.root.fields {
            let Some(sql_type) = column_type(field.kind) else {
                continue;
            };
            let catalog_type = match sql_type {
                "timestamptz" => "timestamp with time zone",
                other => other,
            };
            match have.get(&format!("f_{name}")) {
                Some(kind) if kind == catalog_type => kept += 1,
                Some(_) => return Ok(None),
                None => {
                    statements.push(format!("ALTER TABLE {table} ADD COLUMN {} {sql_type}", column(name)));
                    statements.extend(self.column_indexes(table, name, field.kind));
                }
            }
        }
        Ok((kept == have.len() && !statements.is_empty()).then_some(statements))
    }

    /// The table of `mapping` named `table`; with `split`, partitioned, its key `doc_id` and the split columns.
    fn create_statements_for(
        &self,
        mapping: &DocumentMapping,
        table: &str,
        split: Option<partitions::Split>,
    ) -> Vec<String> {
        let table = table.to_string();
        let config = literal(&self.text.config);
        let keys = split.map(|split| split.key_columns()).unwrap_or_default();
        let mut columns = vec![
            if split.is_some() { "doc_id text NOT NULL" } else { "doc_id text PRIMARY KEY" }.to_string(),
            "indexed_at timestamptz NOT NULL".to_string(),
            "body jsonb NOT NULL".to_string(),
            format!(
                "all_text tsvector GENERATED ALWAYS AS (jsonb_to_tsvector({config}, body, '[\"string\",\"numeric\"]')) STORED"
            ),
        ];
        let is_metrics = mapping.document_id == crate::search::telemetry::METRICS;
        let mut indexes = vec![format!("CREATE INDEX ON {table} (indexed_at)")];
        if !is_metrics {
            indexes.insert(0, format!("CREATE INDEX ON {table} USING gin (all_text)"));
        } else {
            // Supports rollup_metrics boundary() and period scans without full-table timeouts.
            indexes.push(format!(
                "CREATE INDEX ON {table} ({}, {})",
                column("granularity"),
                column("bucket_start")
            ));
        }
        for (name, field) in &mapping.root.fields {
            let Some(sql_type) = column_type(field.kind) else {
                continue;
            };
            let col = column(name);
            if keys.contains(&name.as_str()) {
                columns.push(format!("{col} {sql_type} NOT NULL"));
            } else {
                columns.push(format!("{col} {sql_type}"));
            }
            indexes.extend(self.column_indexes(&table, name, field.kind));
        }
        let compiler = Compiler::with_text(mapping, &self.text);
        if let Some(title) = compiler.title_field() {
            // The folded title for fuzzy (trigram nearest neighbor) and autocomplete (prefix).
            columns.push(format!(
                "{NORM_TITLE} text GENERATED ALWAYS AS ({}({})) STORED",
                self.text.fold,
                column(title)
            ));
            indexes.push(format!("CREATE INDEX ON {table} ({NORM_TITLE} text_pattern_ops)"));
            if self.trigram {
                indexes.push(format!(
                    "CREATE INDEX ON {table} USING gist ({NORM_TITLE} gist_trgm_ops)"
                ));
            }
        }
        if let Some(store) = self.vectors_for(mapping) {
            columns.extend(Self::vector_columns(store));
            indexes.extend(Self::vector_indexes(mapping, &table, store));
        }
        if !mapping.display.weights.is_empty() {
            // Weighted fields at their weight, then all the text at D, for cover-density ranking.
            let mut parts: Vec<String> = mapping
                .display
                .weights
                .iter()
                .filter(|(name, _)| mapping.root.fields.contains_key(*name))
                .map(|(name, weight)| {
                    format!(
                        "setweight(to_tsvector({config}, coalesce({}, '')), '{weight}')",
                        column(name)
                    )
                })
                .collect();
            parts.push(format!(
                "setweight(jsonb_to_tsvector({config}, body, '[\"string\",\"numeric\"]'), 'D')"
            ));
            columns.push(format!(
                "{RANKED_TEXT} tsvector GENERATED ALWAYS AS ({}) STORED",
                parts.join(" || ")
            ));
        }
        let partition = match split {
            Some(split) => {
                columns.push(format!("PRIMARY KEY ({})", split.conflict_target()));
                format!(
                    " PARTITION BY {} ({})",
                    if split.list.is_some() { "LIST" } else { "RANGE" },
                    column(split.list.unwrap_or(split.day))
                )
            }
            None => String::new(),
        };
        let mut out = vec![format!("CREATE TABLE {table} ({}){partition}", columns.join(", "))];
        out.extend(indexes);
        out
    }
}

/// Run `sql` within the search's time limit, with each of `settings` (a name and a value this code made, never a
/// caller's text) in force for the statement alone: set in the statement's transaction before it and put back to its
/// default after it, as the time limit is.
fn bounded_query(tx: &TransactionManager, sql: &Sql, settings: &[(&'static str, String)]) -> Result<Vec<DbRow>, Error> {
    let set = |connection: &mut dyn DbConnection| -> Result<(), Error> {
        for (name, value) in settings {
            connection.execute(&format!("SET LOCAL {name} = {}", literal(value)), &[])?;
        }
        Ok(())
    };
    match super::limits::remaining()? {
        // no report's budget: the search's own time limit, or the transaction's when that is shorter, set for this
        // statement in the transaction it runs in, and the earlier value put back after it (SEC-DAT-84); a contains or
        // wildcard word on all fields is served by no index
        None => {
            let timeout = super::limits::search_timeout();
            tx.run(TransactionAttribute::UseOrBegin, Some(timeout), || {
                tx.with_connection(|connection| {
                    let earlier = connection
                        .query("SELECT setting FROM pg_settings WHERE name = 'statement_timeout'", &[])?
                        .first()
                        .and_then(|row| row.columns.first())
                        .map(|(_, value)| to_plain_string(value))
                        .and_then(|value| value.trim().parse::<u128>().ok());
                    let ours = timeout.as_millis().max(1);
                    let armed = earlier
                        .filter(|earlier| *earlier > 0)
                        .map_or(ours, |earlier| earlier.min(ours));
                    connection.execute(&format!("SET LOCAL statement_timeout = '{armed}'"), &[])?;
                    set(connection)?;
                    let rows = connection.query(&sql.text, &sql.params)?;
                    for (name, _) in settings {
                        connection.execute(&format!("SET LOCAL {name} TO DEFAULT"), &[])?;
                    }
                    match earlier {
                        Some(earlier) => {
                            connection.execute(&format!("SET LOCAL statement_timeout = '{earlier}'"), &[])?
                        }
                        None => connection.execute("SET LOCAL statement_timeout TO DEFAULT", &[])?,
                    };
                    Ok(rows)
                })
            })
        }
        Some(timeout) => tx.run(TransactionAttribute::ForceNew, Some(timeout), || {
            tx.with_connection(|connection| {
                connection.execute(
                    &format!("SET LOCAL statement_timeout = '{}'", timeout.as_millis().max(1)),
                    &[],
                )?;
                set(connection)?;
                connection.query(&sql.text, &sql.params)
            })
        }),
    }
}

/// Bind parameters in one statement. The protocol counts them in 16 bits, and the client takes no more than `i16::MAX`.
const MAX_INSERT_PARAMS: usize = 32_767;
/// Documents in one `INSERT`, below the parameter limit.
const MAX_INSERT_ROWS: usize = 1000;

/// A typed column of a document table: the root field it holds, its kind, and the cast its insert parameter takes.
struct InsertColumn<'a> {
    name: &'a str,
    kind: FieldKind,
    cast: &'static str,
}

/// The typed columns of a mapping's table, in table order.
fn insert_columns(mapping: &DocumentMapping) -> Vec<InsertColumn<'_>> {
    mapping
        .root
        .fields
        .iter()
        .filter(|(_, field)| column_type(field.kind).is_some())
        .map(|(name, field)| InsertColumn {
            name,
            kind: field.kind,
            cast: match field.kind {
                FieldKind::Long => "::bigint",
                FieldKind::Double => "::numeric",
                FieldKind::Date => "::timestamptz",
                FieldKind::Boolean => "::boolean",
                _ => "",
            },
        })
        .collect()
}

/// One `INSERT ... ON CONFLICT` of `rows` documents, on the key `conflict` (`doc_id`, or a partitioned table's key).
/// With `if_newer`, a stored row read later than the one given is kept.
fn insert_sql(table: &str, conflict: &str, columns: &[InsertColumn<'_>], rows: usize, if_newer: bool) -> String {
    let mut statement = format!("INSERT INTO {table} (doc_id, indexed_at, body");
    for item in columns {
        statement.push_str(", ");
        statement.push_str(&column(item.name));
    }
    let mut row = String::from("(?, ?::timestamptz, ?::jsonb");
    for item in columns {
        row.push_str(", ?");
        row.push_str(item.cast);
    }
    row.push(')');
    statement.push_str(") VALUES ");
    for index in 0..rows {
        if index > 0 {
            statement.push_str(", ");
        }
        statement.push_str(&row);
    }
    statement.push_str(&format!(
        " ON CONFLICT ({conflict}) DO UPDATE SET indexed_at = EXCLUDED.indexed_at, body = EXCLUDED.body"
    ));
    for item in columns {
        let col = column(item.name);
        // A key column is the same in the row it conflicts with.
        if conflict.split(", ").any(|key| key == col) {
            continue;
        }
        statement.push_str(&format!(", {col} = EXCLUDED.{col}"));
    }
    if if_newer {
        statement.push_str(&format!(" WHERE {table}.indexed_at <= EXCLUDED.indexed_at"));
    }
    statement
}

/// The parameters of one document's row, in the order of [`insert_sql`].
fn push_insert_params(
    mapping: &DocumentMapping,
    columns: &[InsertColumn<'_>],
    id: &str,
    at: Timestamp,
    body: &Document,
    out: &mut Vec<Value>,
) -> Result<(), Error> {
    // A date in a child element is stored only in the body, which the queries cast to timestamptz.
    let mut body = body.clone();
    mapping.root.type_dates(&mut body);
    let body = &body;
    let json = serde_json::to_string(&body_json_map(body))
        .map_err(|err| Error::new(format!("document {id} is not JSON: {err}")))?;
    out.extend([Value::string(id), Value::Timestamp(at), Value::String(json)]);
    for item in columns {
        let value = match body.get(item.name) {
            None | Some(Value::Null) | Some(Value::List(_)) | Some(Value::Map(_)) => None,
            Some(value) => typed_param(item.kind, value),
        };
        out.push(match value {
            // A long column takes a whole number; numeric text like 3.0 would not cast.
            Some((Value::Decimal(decimal), _)) if item.cast == "::bigint" => {
                Value::String(decimal.trunc().normalize().to_string())
            }
            Some((value, _)) => value,
            None => Value::Null,
        });
    }
    Ok(())
}

/// 13 hex digits of epoch millis then 12 random ones, so rows sort by arrival and ids do not collide.
pub(crate) fn generated_doc_id() -> String {
    let mut bytes = [0_u8; 6];
    if getrandom::fill(&mut bytes).is_err() {
        bytes = u64::from(std::process::id()).to_le_bytes()[..6]
            .try_into()
            .unwrap_or([0; 6]);
    }
    let mut id = format!("{:013x}", Timestamp::now().as_millisecond());
    for byte in bytes {
        id.push_str(&format!("{byte:02x}"));
    }
    id
}

impl PostgresBackend {
    fn ensure_mapping(&self, mapping: &DocumentMapping, rebuild: bool) -> Result<(), Error> {
        let signature = self.signature(mapping);
        if self.registered(&mapping.document_id)?.as_deref() == Some(signature.as_str()) {
            self.maintain(mapping, true);
            return Ok(());
        }
        // Feed workers index documents of one type at once; only one makes the table.
        let _ensuring = lock(&self.ensuring);
        lock(&self.known).remove(&mapping.document_id);
        lock(&self.absent).remove(&mapping.document_id);
        let current = self.registered(&mapping.document_id)?;
        if current.as_deref() == Some(signature.as_str()) {
            self.maintain(mapping, true);
            return Ok(());
        }
        let table = self.table(mapping);
        let registry = format!("{}.document_index", ident(&self.schema));
        let statements = self.create_statements(mapping);
        let base = self.shape_signature(mapping, "");
        let advisory = format!("{}.{}", self.schema, mapping.physical_name);
        let register = format!(
            "INSERT INTO {registry} (document_id, index_name, physical_name, signature) VALUES (?, ?, ?, ?) \
             ON CONFLICT (document_id) DO UPDATE SET index_name = EXCLUDED.index_name, \
             physical_name = EXCLUDED.physical_name, signature = EXCLUDED.signature, created_at = now()"
        );
        let register_params = [
            Value::string(&mapping.document_id),
            mapping.index_name.clone().map_or(Value::Null, Value::String),
            Value::string(&mapping.physical_name),
            Value::string(&signature),
        ];
        // Only cache the requested shape when the stored table actually has it.
        let current_shape = self.tx.with_reserve(|conn| {
            ddl_transaction(conn, &table, |conn| {
                // Another process may be making it: wait for it, then look again.
                conn.query("SELECT pg_advisory_xact_lock(hashtext(?))", &[Value::string(&advisory)])?;
                let rows = conn.query(
                    &format!("SELECT signature FROM {registry} WHERE document_id = ?"),
                    &[Value::string(&mapping.document_id)],
                )?;
                let have = rows.first().and_then(|row| row.get("signature")).map(to_plain_string);
                let exists = conn
                    .query("SELECT to_regclass(?)::text AS existing", &[Value::string(&table)])?
                    .first()
                    .and_then(|row| row.get("existing"))
                    .is_some_and(|value| !value.is_null());
                if exists && have.as_deref() == Some(signature.as_str()) {
                    return Ok(true);
                }
                let telemetry = super::telemetry::is_telemetry_index(&mapping.document_id)
                    || super::telemetry::is_telemetry_index(&mapping.physical_name);
                // The old signature hashed the *previous* vector type. Recover that type from the database,
                // even when this startup changed dimensions or disabled semantic search.
                let same_shape = have.as_deref().is_some_and(|old| old == base || old.starts_with(&format!("{base}+v")));
                let old_vectors = if exists && have.is_some() && !same_shape {
                    Self::embedding_column(conn, &table)?.is_some_and(|kind| {
                        let kind = kind.rsplit('.').next().unwrap_or(&kind);
                        have.as_deref() == Some(self.shape_signature(mapping, kind).as_str())
                    })
                } else { false };
                if exists && (old_vectors || (same_shape && !telemetry)) {
                    // Only the vector setup changed (semantic search turned on or off, another vector type): the
                    // documents stay, and those whose vector is gone are embedded again.
                    let changes = self.vector_changes(conn, mapping, &table)?;
                    for statement in &changes {
                        conn.execute(statement, &[])?;
                    }
                    conn.execute(&register, &register_params)?;
                    tracing::info!(document = %mapping.document_id, statements = changes.len(),
                        "the vector columns of the search table follow the semantic setup; its documents are kept");
                    return Ok(true);
                }
                if !rebuild {
                    // An unrelated field change leaves a built, stale index. The dataset reports
                    // that it needs rebuilding. Never drop its documents from an existence check.
                    return Ok(false);
                }
                if telemetry {
                    if exists {
                        // Telemetry history is never dropped: a mapping that only gained fields gets their columns.
                        if let Some(additions) = self.telemetry_additions(conn, mapping, &table)? {
                            for statement in &additions {
                                conn.execute(statement, &[])?;
                            }
                            conn.execute(&register, &register_params)?;
                            tracing::info!(document = %mapping.document_id, columns = additions.len(), "telemetry index gained fields");
                            return Ok(true);
                        }
                    }
                    if exists {
                        return Err(Error::new(format!(
                            "telemetry index {} mapping changed; existing history is preserved. Apply an explicit non-destructive schema migration and update the search registry before retrying",
                            mapping.document_id
                        )));
                    }
                    if !rows.is_empty() {
                        tracing::warn!(
                            document = %mapping.document_id,
                            table,
                            "telemetry table missing for registered search index; recreating table"
                        );
                    }
                }
                if current.is_some() {
                    tracing::warn!(
                        document = %mapping.document_id,
                        "search store shape changed; the table is rebuilt and must be reindexed"
                    );
                }
                conn.execute(&format!("DROP TABLE IF EXISTS {table}"), &[])?;
                for statement in &statements {
                    conn.execute(statement, &[])?;
                }
                conn.execute(&register, &register_params)?;
                Ok(true)
            })
        })?;
        if !current_shape {
            return Ok(());
        }
        lock(&self.known).insert(mapping.document_id.clone(), signature);
        self.forget_partitioning(mapping);
        self.maintain(mapping, true);
        Ok(())
    }
}

impl SearchBackend for PostgresBackend {
    fn upsert_counter(
        &self,
        mapping: &DocumentMapping,
        id: &str,
        document: &Document,
        counter: &str,
    ) -> Result<(), Error> {
        let table = self.table(mapping);
        let columns = insert_columns(mapping);
        let mut params = Vec::new();
        push_insert_params(mapping, &columns, id, Timestamp::now(), document, &mut params)?;
        let mut statement = insert_sql(&table, &self.conflict_target(mapping), &columns, 1, false);
        let counter_column = column(counter);
        let key = literal(counter);
        let increment = format!("COALESCE({table}.{counter_column},0) + COALESCE(EXCLUDED.{counter_column},0)");
        let body = format!("jsonb_set(EXCLUDED.body, ARRAY[{key}], to_jsonb({increment}))");
        let body = if mapping.root.fields.contains_key("first_seen") {
            format!("jsonb_set(jsonb_set({body}, ARRAY['first_seen'], to_jsonb(LEAST({table}.{}, EXCLUDED.{}))), ARRAY['last_seen'], to_jsonb(GREATEST({table}.{}, EXCLUDED.{})))",column("first_seen"),column("first_seen"),column("last_seen"),column("last_seen"))
        } else {
            body
        };
        statement = statement.replace("body = EXCLUDED.body", &format!("body = {body}"));
        statement = statement.replace(
            &format!("{counter_column} = EXCLUDED.{counter_column}"),
            &format!("{counter_column} = {increment}"),
        );
        if mapping.root.fields.contains_key("first_seen") {
            let col = column("first_seen");
            statement = statement.replace(
                &format!("{col} = EXCLUDED.{col}"),
                &format!("{col} = LEAST({table}.{col}, EXCLUDED.{col})"),
            );
            let col = column("last_seen");
            statement = statement.replace(
                &format!("{col} = EXCLUDED.{col}"),
                &format!("{col} = GREATEST({table}.{col}, EXCLUDED.{col})"),
            );
        }
        self.tx.run(TransactionAttribute::UseOrBegin, None, || {
            self.tx
                .with_connection(|connection| connection.execute(&statement, &params))
        })?;
        Ok(())
    }
    fn name(&self) -> &'static str {
        "postgres"
    }

    fn capabilities(&self) -> Vec<Capability> {
        let mut out = vec![
            Capability::Proximity,
            Capability::Autocomplete,
            Capability::WeightedRank,
            Capability::Hybrid,
        ];
        if self.trigram {
            out.push(Capability::Fuzzy);
        }
        if self.accent {
            out.push(Capability::Accent);
        }
        if self.vectors.is_some() {
            out.push(Capability::Semantic);
        }
        out
    }

    fn semantic_search(
        &self,
        mappings: &[Arc<DocumentMapping>],
        vector: &[f32],
        model: &str,
        filter: Option<&Query>,
        k: usize,
    ) -> Result<Vec<SearchHit>, Error> {
        let store = self
            .vectors
            .as_ref()
            .ok_or_else(|| super::capability_error(Capability::Semantic, "postgres"))?;
        let query = SemanticQuery {
            vector,
            model,
            filter,
            k,
        };
        // a telemetry table has no vectors: it adds no hits
        let embedded: Vec<Arc<DocumentMapping>> = mappings
            .iter()
            .filter(|mapping| self.vectors_for(mapping).is_some())
            .cloned()
            .collect();
        if embedded.is_empty() || k == 0 {
            return Ok(Vec::new());
        }
        let sql = semantic_sql(&self.schema, &self.text, store, &embedded, &query)?;
        let rows = self.query_on_with(self.read_route(None), &sql, &self.semantic_settings(k))?;
        rows.iter()
            .map(|row| {
                Ok(SearchHit {
                    document_id: row.get("document_id").map(to_plain_string).unwrap_or_default(),
                    id: row.get("doc_id").map(to_plain_string).unwrap_or_default(),
                    index: row.get("index_name").map(to_plain_string).unwrap_or_default(),
                    score: row
                        .get("score")
                        .map(|value| to_plain_string(value).parse::<f64>().unwrap_or(0.0))
                        .unwrap_or(0.0),
                    body: parse_body(row.get("body"))?,
                    highlights: IndexMap::new(),
                })
            })
            .collect()
    }

    fn pending_embeddings(
        &self,
        mapping: &DocumentMapping,
        model: &str,
        limit: usize,
    ) -> Result<Vec<crate::search::semantic::PendingEmbedding>, Error> {
        if self.vectors_for(mapping).is_none() || limit == 0 {
            return Ok(Vec::new());
        }
        let read = |rows: Vec<DbRow>| -> Result<Vec<crate::search::semantic::PendingEmbedding>, Error> {
            rows.iter()
                .map(|row| {
                    Ok(crate::search::semantic::PendingEmbedding {
                        id: row.get("doc_id").map(to_plain_string).unwrap_or_default(),
                        seen: row.get("seen").map(to_plain_string).unwrap_or_default(),
                        body: parse_body(row.get("body"))?,
                    })
                })
                .collect()
        };
        let table = self.table(mapping);
        // Never embedded, or indexed again since: by the index of the waiting documents. A row marked failed has
        // the stamp and the index time and no vector: not pending until it is indexed again.
        let waiting = Sql::new(format!(
            "SELECT doc_id, indexed_at::text AS seen, body::text AS body FROM {table} WHERE {PENDING} \
             ORDER BY indexed_at LIMIT {limit}"
        ));
        let mut out = read(self.query(&waiting)?)?;
        if out.len() < limit {
            // Embedded, or failed, under another stamp (another model, prefix or limit): by the index of the stamps.
            let rest = limit - out.len();
            let mut other = Sql::new(format!(
                "SELECT doc_id, indexed_at::text AS seen, body::text AS body FROM {table} WHERE {OTHER_STAMP_START}"
            ));
            other.param(Value::string(model));
            other.push(OTHER_STAMP_MIDDLE);
            other.param(Value::string(model));
            other.push(&format!("{OTHER_STAMP_END} ORDER BY indexed_at LIMIT {rest}"));
            out.extend(read(self.query(&other)?)?);
        }
        Ok(out)
    }

    fn embedding_backlog(&self, mapping: &DocumentMapping, model: &str) -> Result<u64, Error> {
        if self.vectors_for(mapping).is_none() {
            return Ok(0);
        }
        let table = self.table(mapping);
        let mut sql = Sql::new(format!(
            "SELECT (SELECT count(*) FROM (SELECT 1 FROM {table} WHERE {PENDING} LIMIT {BACKLOG_CAP}) AS w) + \
             (SELECT count(*) FROM (SELECT 1 FROM {table} WHERE {OTHER_STAMP_START}"
        ));
        sql.param(Value::string(model));
        sql.push(OTHER_STAMP_MIDDLE);
        sql.param(Value::string(model));
        sql.push(&format!("{OTHER_STAMP_END} LIMIT {BACKLOG_CAP}) AS o) AS waiting"));
        let rows = self.query(&sql)?;
        Ok(rows
            .first()
            .and_then(|row| row.get("waiting"))
            .map(|value| to_plain_string(value).parse::<u64>().unwrap_or(0))
            .unwrap_or(0))
    }

    fn store_embedding(
        &self,
        mapping: &DocumentMapping,
        id: &str,
        seen: &str,
        model: &str,
        vector: &[f32],
    ) -> Result<bool, Error> {
        let store = self
            .vectors_for(mapping)
            .ok_or_else(|| super::capability_error(Capability::Semantic, "postgres"))?;
        if vector.len() != store.dimensions {
            return Err(Error::new(format!(
                "an embedding of {} dimensions does not fit the search store's {}",
                vector.len(),
                store.dimensions
            )));
        }
        let statement = format!(
            "UPDATE {} SET embedding = ?::{}, embedding_model = ?, embedding_indexed_at = indexed_at \
             WHERE doc_id = ? AND indexed_at = ?::timestamptz",
            self.table(mapping),
            store.column_type()
        );
        let params = [
            Value::String(vector_literal(vector)),
            Value::string(model),
            Value::string(id),
            Value::string(seen),
        ];
        let count = self.tx.run(TransactionAttribute::UseOrBegin, None, || {
            self.tx.with_connection(|conn| conn.execute(&statement, &params))
        })?;
        Ok(count > 0)
    }

    fn mark_embedding_failed(
        &self,
        mapping: &DocumentMapping,
        id: &str,
        seen: &str,
        model: &str,
    ) -> Result<bool, Error> {
        if self.vectors_for(mapping).is_none() {
            return Err(super::capability_error(Capability::Semantic, "postgres"));
        }
        let statement = format!(
            "UPDATE {} SET embedding = NULL, embedding_model = ?, embedding_indexed_at = indexed_at \
             WHERE doc_id = ? AND indexed_at = ?::timestamptz",
            self.table(mapping)
        );
        let params = [Value::string(model), Value::string(id), Value::string(seen)];
        let count = self.tx.run(TransactionAttribute::UseOrBegin, None, || {
            self.tx.with_connection(|conn| conn.execute(&statement, &params))
        })?;
        Ok(count > 0)
    }

    fn ensure_index(&self, mapping: &DocumentMapping) -> Result<(), Error> {
        self.ensure_mapping(mapping, true)
    }

    fn index_exists(&self, mapping: &DocumentMapping) -> Result<bool, Error> {
        let Some(stored_shape) = self.registered(&mapping.document_id)? else {
            return Ok(false);
        };
        if self.vectors_for(mapping).is_none() {
            return Ok(true);
        }
        let expected_shape = self.signature(mapping);
        if stored_shape != expected_shape {
            // The first read or fill after a restart may precede every write. Never rebuild a table on a read.
            self.ensure_mapping(mapping, false)?;
        }
        Ok(true)
    }

    fn index_documents(&self, mapping: &DocumentMapping, documents: &[(String, Document)]) -> Result<usize, Error> {
        self.index_documents_at(mapping, documents, None)
    }

    /// `indexed_at` is the read time when there is one, and a row read later than this one is not replaced.
    fn index_documents_at(
        &self,
        mapping: &DocumentMapping,
        documents: &[(String, Document)],
        read_at: Option<Timestamp>,
    ) -> Result<usize, Error> {
        if documents.is_empty() {
            return Ok(0);
        }
        let table = self.table(mapping);
        let columns = insert_columns(mapping);
        let now = read_at.unwrap_or_else(Timestamp::now);
        // One statement holds a row once, so a document given twice is written as its last copy, as one statement per
        // document would leave it.
        let mut latest: IndexMap<&str, &Document> = IndexMap::with_capacity(documents.len());
        let mut generated = Vec::new();
        for (given, body) in documents {
            if given.is_empty() {
                // A log entry has no id: a time-ordered one is made here, as OpenSearch makes its own.
                generated.push((generated_doc_id(), body));
            } else {
                latest.insert(given.as_str(), body);
            }
        }
        let rows: Vec<(&str, &Document)> = latest
            .into_iter()
            .chain(generated.iter().map(|(id, body)| (id.as_str(), *body)))
            .collect();
        let per_row = 3 + columns.len();
        let chunk_rows = (MAX_INSERT_PARAMS / per_row).clamp(1, MAX_INSERT_ROWS);
        let mut chunks = Vec::new();
        for chunk in rows.chunks(chunk_rows) {
            let mut params = Vec::with_capacity(chunk.len() * per_row);
            for (id, body) in chunk {
                push_insert_params(mapping, &columns, id, now, body, &mut params)?;
            }
            chunks.push((chunk.len(), params));
        }
        let write = || {
            let conflict = self.conflict_target(mapping);
            self.tx.run(TransactionAttribute::UseOrBegin, None, || {
                self.tx.with_connection(|conn| {
                    for (rows, params) in &chunks {
                        conn.execute(
                            &insert_sql(&table, &conflict, &columns, *rows, read_at.is_some()),
                            params,
                        )?;
                    }
                    Ok(())
                })
            })
        };
        match write() {
            // The table was partitioned since its key was read (partition#TelemetryTables swaps it in place).
            Err(error)
                if error.message().contains("no unique or exclusion constraint matching")
                    && !self.tx.in_transaction() =>
            {
                self.forget_partitioning(mapping);
                write()?;
            }
            other => other?,
        }
        Ok(documents.len())
    }

    fn index_telemetry_batch(
        &self,
        mapping: &DocumentMapping,
        documents: &[(String, Document)],
    ) -> Result<Vec<super::TelemetryItem>, Error> {
        let columns = insert_columns(mapping);
        let now = Timestamp::now();
        let mut outcomes: Vec<_> = documents.iter().map(|_| super::TelemetryItem::Accepted).collect();
        let mut valid = Vec::new();
        let mut positions = Vec::new();
        let keys = partitions::Split::of(mapping)
            .filter(|_| self.is_partitioned(mapping))
            .map(|split| split.key_columns())
            .unwrap_or_default();
        for (position, document) in documents.iter().enumerate() {
            if let Some(key) = keys
                .iter()
                .find(|key| document.1.get(**key).is_none_or(|value| matches!(value, Value::Null)))
            {
                outcomes[position] = super::TelemetryItem::Rejected(format!("a partitioned record needs {key}"));
                continue;
            }
            match push_insert_params(mapping, &columns, &document.0, now, &document.1, &mut Vec::new()) {
                Ok(()) => {
                    valid.push(document.clone());
                    positions.push(position);
                }
                Err(error) => outcomes[position] = super::TelemetryItem::Rejected(error.to_string()),
            }
        }
        if valid.is_empty() {
            return Ok(outcomes);
        }
        match self.index_documents(mapping, &valid) {
            Ok(_) => {}
            Err(error) if super::telemetry_record_error(&error) => {
                for (position, document) in positions.into_iter().zip(&valid) {
                    outcomes[position] = match self.index_documents(mapping, std::slice::from_ref(document)) {
                        Ok(_) => super::TelemetryItem::Accepted,
                        Err(error) if super::telemetry_record_error(&error) => {
                            super::TelemetryItem::Rejected(error.to_string())
                        }
                        Err(error) => super::TelemetryItem::Retryable(error.to_string()),
                    };
                }
            }
            Err(error) => {
                for position in positions {
                    outcomes[position] = super::TelemetryItem::Retryable(error.to_string());
                }
            }
        }
        Ok(outcomes)
    }

    fn delete_document(&self, mapping: &DocumentMapping, id: &str) -> Result<bool, Error> {
        let table = self.table(mapping);
        let count = self.tx.run(TransactionAttribute::UseOrBegin, None, || {
            self.tx.with_connection(|conn| {
                conn.execute(&format!("DELETE FROM {table} WHERE doc_id = ?"), &[Value::string(id)])
            })
        })?;
        Ok(count > 0)
    }

    fn delete_matching(&self, mapping: &DocumentMapping, filter: &Query) -> Result<u64, Error> {
        let compiler = Compiler::with_text(mapping, &self.text);
        let mut sql = Sql::new(format!("DELETE FROM {} WHERE ", self.table(mapping)));
        sql.append(compiler.where_sql(filter)?);
        self.tx.run(TransactionAttribute::UseOrBegin, None, || {
            self.tx.with_connection(|conn| conn.execute(&sql.text, &sql.params))
        })
    }

    /// Use the whole primary key. Two partitions may have matching rows with the same document id,
    /// and deleting both for a single selected id would exceed the batch limit. The transaction is its own, in one of the
    /// caller's too: what a batch deleted stays deleted when a later one, or the caller, fails.
    fn delete_matching_limit(&self, mapping: &DocumentMapping, filter: &Query, limit: usize) -> Result<u64, Error> {
        let compiler = Compiler::with_text(mapping, &self.text);
        let table = self.table(mapping);
        let key = partitions::Split::of(mapping)
            .filter(|_| self.is_partitioned(mapping))
            .map(|split| split.conflict_target())
            .unwrap_or_else(|| "doc_id".to_owned());
        let mut sql = Sql::new(format!(
            "DELETE FROM {table} WHERE ({key}) IN (SELECT {key} FROM {table} WHERE "
        ));
        sql.append(compiler.where_sql(filter)?);
        sql.push(&format!(" LIMIT {}) AND ", limit.max(1)));
        sql.append(compiler.where_sql(filter)?);
        self.tx.run(TransactionAttribute::ForceNew, None, || {
            self.tx.with_connection(|conn| conn.execute(&sql.text, &sql.params))
        })
    }

    fn drop_partitions_before(
        &self,
        mapping: &DocumentMapping,
        granularity: Option<&str>,
        before: Timestamp,
    ) -> Result<u64, Error> {
        self.drop_days_before(mapping, granularity, before)
    }

    fn maintain_partitions(&self, mapping: &DocumentMapping) {
        self.maintain(mapping, false);
    }

    fn partition_existing(&self, mapping: &DocumentMapping) -> Result<Option<PartitionReport>, Error> {
        self.move_into_partitions(mapping)
    }

    fn get_document(&self, mapping: &DocumentMapping, id: &str) -> Result<Option<Document>, Error> {
        let mut sql = Sql::new(format!(
            "SELECT body::text AS body FROM {} WHERE doc_id = ",
            self.table(mapping)
        ));
        sql.param(Value::string(id));
        let rows = self.query_on(self.read_route(None), &sql)?;
        rows.first().map(|row| parse_body(row.get("body"))).transpose()
    }

    fn search(&self, mappings: &[Arc<DocumentMapping>], request: &SearchRequest) -> Result<SearchPage, Error> {
        let plan = search_sql(&self.schema, &self.text, mappings, request)?;
        let route = self.read_route(request.fresh_by);
        let (counted_total, total_relation) = if request.skip_total {
            (0, super::TotalRelation::Candidates)
        } else {
            let count = self
                .query_on(route, &plan.count)?
                .first()
                .and_then(|row| row.get("total"))
                .map(|value| to_plain_string(value).parse::<u64>().unwrap_or(0))
                .unwrap_or(0);
            (count, super::TotalRelation::Eq)
        };
        let mut hits = Vec::new();
        if request.limit > 0 && (request.skip_total || counted_total > 0) {
            for row in self.query_on(route, &plan.select)? {
                let mut body = parse_body(row.get("body"))?;
                if request.sort.last().is_some_and(|s| s.field == "__cursor") {
                    for (index, sort) in request.sort.iter().enumerate().filter(|(_, s)| s.field != "__cursor") {
                        if !body.contains_key(&sort.field) {
                            if let Some(value) = row.get(&format!("s{index}")) {
                                body.insert(sort.field.clone(), value.clone());
                            }
                        }
                    }
                }
                let highlights = if request.highlight.is_empty() {
                    IndexMap::new()
                } else {
                    highlights(&request.query, &request.highlight, &body)
                };
                hits.push(SearchHit {
                    document_id: row.get("document_id").map(to_plain_string).unwrap_or_default(),
                    id: row.get("doc_id").map(to_plain_string).unwrap_or_default(),
                    index: row.get("index_name").map(to_plain_string).unwrap_or_default(),
                    score: row
                        .get("score")
                        .map(|value| to_plain_string(value).parse::<f64>().unwrap_or(0.0))
                        .unwrap_or(0.0),
                    body,
                    highlights,
                });
            }
        }
        let total = if request.skip_total {
            u64::try_from(hits.len()).unwrap_or(u64::MAX)
        } else {
            counted_total
        };
        Ok(SearchPage {
            hits,
            total,
            total_relation,
        })
    }

    fn aggregate(
        &self,
        mapping: &DocumentMapping,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        self.aggregate_fresh(mapping, filter, aggs, None)
    }

    fn aggregate_fresh(
        &self,
        mapping: &DocumentMapping,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        fresh_by: Option<Instant>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        let table = self.table(mapping);
        let route = self.read_route(fresh_by);
        let mut run = |sql: &Sql| self.query_on(route, sql);
        let mut result = agg::aggregate(&table, mapping, &self.text, filter, aggs, &mut run)?;
        super::agg::fill_other_buckets(self, mapping, filter, aggs, &mut result)?;
        Ok(result)
    }

    fn aggregate_many(
        &self,
        mappings: &[Arc<DocumentMapping>],
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        fresh_by: Option<Instant>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        let mapping = super::mapping::combined_mapping(mappings)?;
        let mut population = Sql::new("");
        for (index, source) in mappings.iter().enumerate() {
            if index > 0 {
                population.push(" UNION ALL ");
            }
            population.push(&format!(
                "SELECT doc_id, indexed_at, body, {}::text AS __document, all_text, ",
                literal(&source.document_id)
            ));
            population.push(if !source.display.weights.is_empty() {
                RANKED_TEXT
            } else {
                "all_text"
            });
            population.push(&format!(" AS {RANKED_TEXT}, "));
            population.push(if Compiler::with_text(source, &self.text).title_field().is_some() {
                NORM_TITLE
            } else {
                "NULL::text"
            });
            population.push(&format!(" AS {NORM_TITLE}"));
            for (name, field) in &mapping.root.fields {
                if let Some(kind) = column_type(field.kind) {
                    let column = column(name);
                    population.push(", ");
                    if source
                        .root
                        .fields
                        .get(name)
                        .is_some_and(|field| column_type(field.kind).is_some())
                    {
                        population.push(&format!("{column}::{kind}"));
                    } else {
                        population.push(&format!("NULL::{kind}"));
                    }
                    population.push(&format!(" AS {column}"));
                }
            }
            population.push(&format!(" FROM {} WHERE ", self.table(source)));
            population.append(Compiler::with_text(source, &self.text).where_sql(filter)?);
        }
        let route = self.read_route(fresh_by);
        let mut run = |sql: &Sql| {
            let mut combined = Sql::new("WITH moqui_population AS MATERIALIZED (");
            combined.append(population.clone());
            combined.push(") ");
            combined.append(sql.clone());
            self.query_on(route, &combined)
        };
        let mut result = agg::aggregate_population(
            "moqui_population",
            &mapping,
            &self.text,
            &Query::MatchAll,
            aggs,
            Some(mappings),
            &mut run,
        )?;
        let mut again =
            |filter: &Query, aggs: &IndexMap<String, Agg>| self.aggregate_many(mappings, filter, aggs, fresh_by);
        super::agg::fill_other_buckets_with(&mut again, filter, aggs, &mut result)?;
        Ok(result)
    }

    fn replica_status(&self) -> Option<ReplicaStatus> {
        let read = self.read.as_ref()?;
        let lag_seconds = read
            .with_connection(|conn| {
                conn.query(
                    "SELECT EXTRACT(EPOCH FROM (now() - pg_last_xact_replay_timestamp()))::float8 AS lag",
                    &[],
                )
            })
            .ok()
            .and_then(|rows| rows.first().and_then(|row| row.get("lag")).cloned())
            .and_then(|value| to_plain_string(&value).parse::<f64>().ok());
        Some(ReplicaStatus {
            lag_seconds,
            primary_fallbacks: self.fallbacks.load(Ordering::Relaxed),
        })
    }

    fn drop_index(&self, mapping: &DocumentMapping) -> Result<(), Error> {
        let table = self.table(mapping);
        let registry = format!("{}.document_index", ident(&self.schema));
        self.tx.with_reserve(|conn| {
            ddl_transaction(conn, &table, |conn| {
                conn.execute(&format!("DROP TABLE IF EXISTS {table}"), &[])?;
                conn.execute(
                    &format!("DELETE FROM {registry} WHERE document_id = ?"),
                    &[Value::string(&mapping.document_id)],
                )?;
                Ok(())
            })
        })?;
        lock(&self.known).remove(&mapping.document_id);
        lock(&self.absent).remove(&mapping.document_id);
        Ok(())
    }
}

/// How long table DDL on a reserve connection waits for a lock. The reserve connection is not the
/// caller's, so a lock the caller's own open transaction holds on the table would otherwise be
/// waited for without end.
const DDL_LOCK_TIMEOUT: &str = "5s";

/// Run `work` in a transaction on a reserve connection, with [`DDL_LOCK_TIMEOUT`]. A lock wait that
/// runs out is an error that names the table.
fn ddl_transaction<T>(
    conn: &mut dyn DbConnection,
    table: &str,
    work: impl FnOnce(&mut dyn DbConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    conn.begin()?;
    let result = conn
        .execute(&format!("SET LOCAL lock_timeout = '{DDL_LOCK_TIMEOUT}'"), &[])
        .and_then(|_| work(conn));
    match result {
        Ok(value) => conn.commit().map(|()| value),
        Err(err) => {
            let _ = conn.rollback();
            if err.message().contains("lock timeout") {
                Err(Error::new(format!(
                    "search table {table} stayed locked for {DDL_LOCK_TIMEOUT}; a transaction that has written to it, \
                     perhaps the caller's own, must end before the table is made or dropped"
                ))
                .with_source(err))
            } else {
                Err(err)
            }
        }
    }
}

/// The page statement and the count statement for a search.
pub struct SearchPlan {
    pub select: Sql,
    pub count: Sql,
}

/// Build the search statements. One document is one `SELECT`; several are a `UNION ALL`.
///
/// # Errors
///
/// Returns an error for a sort on a text field that is not sortable, or a value that does not fit
/// its field.
pub fn search_sql(
    schema: &str,
    text: &TextSetup,
    mappings: &[Arc<DocumentMapping>],
    request: &SearchRequest,
) -> Result<SearchPlan, Error> {
    // The kind of each sort key, from the first document that has the field.
    let mut sort_kinds: Vec<Option<FieldKind>> = Vec::new();
    for sort in &request.sort {
        let mut kind = None;
        for mapping in mappings {
            match sort.field.as_str() {
                "_score" | "_id" | "__cursor" => break,
                _ => {}
            }
            let compiler = Compiler::new(mapping);
            if let Located::Field { field, .. } = compiler.locate_root(&sort.field) {
                if !field.can_sort() {
                    return Err(Error::new(format!(
                        "{} is a text field that is not sortable",
                        sort.field
                    )));
                }
                kind = match kind {
                    None => Some(field.kind),
                    Some(existing) if existing == field.kind => Some(existing),
                    Some(_) => Some(FieldKind::Keyword),
                };
            }
        }
        sort_kinds.push(kind);
    }

    let mut parts = Vec::new();
    let mut counts = Vec::new();
    for mapping in mappings {
        let compiler = Compiler::with_text(mapping, text);
        let table = format!("{}.{}", ident(schema), ident(&mapping.physical_name));
        // The trusted filter narrows the rows; only the query scores.
        let where_sql = compiler.where_sql(&request.matching())?;
        let mut part = Sql::new(format!(
            "SELECT {} AS document_id, {} AS index_name, doc_id, body::text AS body, ",
            literal(&mapping.document_id),
            literal(&mapping.physical_name)
        ));
        part.push("(");
        if crate::search::query::has_score_extensions(&request.query) {
            part.append(compiler.score_sql(&request.query, request.rank)?);
        } else {
            match compiler.rank_query(&request.query) {
                // Cover density over the weighted vector when the document has weights, else all text.
                Some(rank) => {
                    let function = if request.rank == Rank::CoverDensity {
                        "ts_rank_cd"
                    } else {
                        "ts_rank"
                    };
                    part.push(&format!(
                        "{function}({}, ",
                        compiler.rank_vector(&request.query, request.rank)
                    ));
                    part.append(rank);
                    part.push(")");
                }
                None => {
                    part.push("0");
                }
            }
            for extra in compiler.extra_score(&request.query) {
                part.push(" + ");
                part.append(extra);
            }
        }
        part.push(")::float8 AS score");
        for (index, (sort, kind)) in request.sort.iter().zip(&sort_kinds).enumerate() {
            let expr = if sort.field == "__cursor" {
                format!("{} || ':' || doc_id", literal(&mapping.document_id))
            } else {
                sort_expr(&compiler, sort.field.as_str(), sort.descending, *kind)
            };
            part.push(&format!(", {expr} AS s{index}"));
        }
        part.push(&format!(" FROM {table} WHERE "));
        part.append(where_sql.clone());
        parts.push(part);

        let mut count = Sql::new(format!("(SELECT count(*) FROM {table} WHERE "));
        count.append(where_sql);
        count.push(")");
        counts.push(count);
    }

    let mut order = Vec::new();
    for (index, sort) in request.sort.iter().enumerate() {
        let direction = if sort.descending { "DESC" } else { "ASC" };
        order.push(format!("s{index} {direction} NULLS LAST"));
    }
    if request.sort.is_empty() {
        order.push("score DESC".to_string());
    }
    order.push("document_id ASC".to_string());
    order.push("doc_id ASC".to_string());

    let mut select = if parts.len() == 1 {
        parts.pop().unwrap_or_default()
    } else {
        let mut union = Sql::new("SELECT * FROM (");
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                union.push(" UNION ALL ");
            }
            union.append(part);
        }
        union.push(") AS u");
        union
    };
    if let Some(after) = &request.search_after {
        let mut cursor = Sql::new("SELECT * FROM (");
        cursor.append(select);
        cursor.push(") AS cursor_page WHERE (");
        for index in 0..request.sort.len() {
            if index > 0 {
                cursor.push(" OR ");
            }
            cursor.push("(");
            for prior in 0..index {
                if prior > 0 {
                    cursor.push(" AND ");
                }
                cursor.push(&format!("s{prior} = "));
                cursor.param(cursor_value(&after[prior], sort_kinds[prior]));
            }
            if index > 0 {
                cursor.push(" AND ");
            }
            cursor.push(&format!(
                "s{index} {} ",
                if request.sort[index].descending { "<" } else { ">" }
            ));
            cursor.param(cursor_value(&after[index], sort_kinds[index]));
            cursor.push(")");
        }
        cursor.push(")");
        select = cursor;
    }
    select.push(&format!(
        " ORDER BY {} LIMIT {} OFFSET {}",
        order.join(", "),
        request.limit,
        request.offset
    ));

    let mut count = Sql::new("SELECT ");
    for (index, part) in counts.into_iter().enumerate() {
        if index > 0 {
            count.push(" + ");
        }
        count.append(part);
    }
    count.push(" AS total");
    Ok(SearchPlan { select, count })
}

fn cursor_value(value: &Value, kind: Option<FieldKind>) -> Value {
    if kind == Some(FieldKind::Date) {
        compile::parse_date_bound(value)
            .map(Value::Timestamp)
            .unwrap_or_else(|| value.clone())
    } else if kind == Some(FieldKind::Long) {
        to_plain_string(value)
            .parse::<i64>()
            .map(Value::I64)
            .unwrap_or_else(|_| value.clone())
    } else {
        value.clone()
    }
}

fn sort_expr(compiler: &Compiler<'_>, field: &str, descending: bool, kind: Option<FieldKind>) -> String {
    let null_of = |kind: Option<FieldKind>| match kind.and_then(column_type) {
        Some(sql_type) => format!("NULL::{sql_type}"),
        None => "NULL::text".to_string(),
    };
    match field {
        "_score" => return "score".to_string(),
        "_id" => return "doc_id".to_string(),
        _ => {}
    }
    match compiler.locate_root(field) {
        Located::Missing => null_of(kind),
        Located::Field {
            arrays,
            expr,
            field: found,
        } => {
            let expr = if kind.is_some_and(|kind| kind != found.kind) {
                format!("({expr})::text")
            } else {
                expr
            };
            if arrays.is_empty() {
                expr
            } else {
                // A child array sorts by its smallest value ascending and its largest descending.
                let function = if descending { "max" } else { "min" };
                let from = arrays
                    .iter()
                    .map(|(var, source)| format!("{source} AS {var}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("(SELECT {function}({expr}) FROM {from})")
            }
        }
    }
}

fn parse_body(value: Option<&Value>) -> Result<Document, Error> {
    let text = value.map(to_plain_string).unwrap_or_default();
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| Error::new(format!("stored document is not JSON: {err}")))?;
    match moqui_lib::json::from_json(&json) {
        Value::Map(map) => Ok(map),
        _ => Err(Error::new("stored document is not an object")),
    }
}

/// JSON for a document body. Timestamps are ISO-8601 UTC, dates are `yyyy-MM-dd`, decimals
/// stay exact.
pub fn body_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Timestamp(at) => serde_json::Value::String(at.to_string()),
        Value::Date(date) => serde_json::Value::String(date.to_string()),
        Value::Time(time) => serde_json::Value::String(time.to_string()),
        Value::List(items) => serde_json::Value::Array(items.iter().map(body_json).collect()),
        Value::Map(entries) => body_json_map(entries),
        other => moqui_lib::json::to_json(other),
    }
}

/// [`body_json`] of a document's fields, without wrapping them in a [`Value::Map`].
pub fn body_json_map(entries: &Document) -> serde_json::Value {
    serde_json::Value::Object(
        moqui_lib::object::data_entries(entries)
            .filter(|(_, item)| !item.is_null())
            .map(|(key, item)| (key.clone(), body_json(item)))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
