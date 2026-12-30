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

//! `SearchFacade`: data documents searched and aggregated through one backend.
//!
//! Callers pass a [`Query`] tree and named [`Agg`] trees. A backend compiles them: Postgres SQL in
//! [`postgres`], or Elastic JSON on the OpenSearch backend. The design is `plans/archive/SearchFacade.md`.
//!
//! The facade is installed per factory by the host ([`install`]) and found from the entered
//! execution context ([`current`]).

pub mod agg;
pub mod conf;
pub mod es_json;
pub mod feed;
pub mod fresh;
pub mod highlight;
pub mod hybrid;
pub mod limits;
pub mod mapping;
#[cfg(feature = "http")]
pub mod opensearch;
pub mod parse;
pub mod postgres;
pub mod query;
pub mod rank;
pub mod semantic;
pub mod telemetry;
pub mod time;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use indexmap::IndexMap;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::{read, write};

pub use agg::Agg;
pub use mapping::{DocumentMapping, FieldKind, FieldMapping};
pub use query::{Query, TextMatch};

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::document::{self, Document};
use crate::entity::EntityFacade;

/// The deepest result window, as Elastic's `index.max_result_window`.
pub const MAX_WINDOW: usize = 10_000;

/// Control fields a document carries that are not stored in its body.
pub const CONTROL_FIELDS: [&str; 4] = ["_index", "_type", "_id", "_timestamp"];

/// A document type and the time its documents' data was read.
type ReadGroup = (String, Option<jiff::Timestamp>);

/// What a search runs over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// These `DataDocument` ids.
    Documents(Vec<String>),
    /// Every document whose `indexName` is this.
    Index(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortField {
    /// A field name. A trailing `.keyword` names the unanalyzed value. `_score` and `_id` are the
    /// rank and the document id.
    pub field: String,
    pub descending: bool,
}

impl SortField {
    /// `-name` descending, `+name` or `name` ascending.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (descending, name) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        let name = name.trim();
        (!name.is_empty()).then(|| Self {
            field: name.to_string(),
            descending,
        })
    }
}

/// How text matches are ranked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rank {
    /// `ts_rank` over all the text, or OpenSearch's own score.
    #[default]
    Default,
    /// Cover density with the `searchWeight` field weights (`ts_rank_cd` on Postgres, field boosts
    /// on OpenSearch). Needs [`Capability::WeightedRank`].
    CoverDensity,
}

#[derive(Clone, Debug)]
pub struct SearchRequest {
    pub query: Query,
    pub sort: Vec<SortField>,
    pub offset: usize,
    pub limit: usize,
    /// Field names to return highlighted fragments for.
    pub highlight: Vec<String>,
    /// Read-your-writes: until this deadline, wait for this session's pending feed rows to be
    /// indexed and for a read replica to replay them; then run on the primary. `None` reads
    /// whatever the store has, which on a replica can be behind.
    pub fresh_by: Option<std::time::Instant>,
    pub rank: Rank,
    /// A trusted constraint the application adds, such as authorization: it must match too, it
    /// does not score or highlight, and it applies before ranking, paging, totals, and facets.
    pub filter: Option<Query>,
    /// How candidates are found: the query alone, or fused branches (`search::hybrid`).
    pub retrieval: Retrieval,
    /// Lexical keyset paging. Values correspond exactly to explicit sort fields.
    pub search_after: Option<Vec<Value>>,
    /// Skip the exact `COUNT(*)` query when the caller only needs the page hits (for example boundary lookups).
    pub skip_total: bool,
}

/// How a search finds its candidates.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Retrieval {
    /// The query, ranked by the backend. The total is exact.
    #[default]
    Lexical,
    /// Nearest neighbors of the text's embedding. Needs [`Capability::Semantic`]. The total is the
    /// candidate count, not the matching population.
    Semantic(hybrid::HybridOptions),
    /// Reciprocal rank fusion of the query, title prefix, fuzzy title, and semantic branches.
    /// Needs [`Capability::Hybrid`]. The total is exact over the non-semantic branches.
    Hybrid(hybrid::HybridOptions),
}

impl SearchRequest {
    /// The query and the trusted filter, both required.
    pub fn matching(&self) -> Query {
        match &self.filter {
            Some(filter) => Query::all(vec![self.query.clone(), filter.clone()]),
            None => self.query.clone(),
        }
    }
}

impl SearchRequest {
    pub fn new(query: Query) -> Self {
        Self {
            query,
            sort: Vec::new(),
            offset: 0,
            limit: 20,
            highlight: Vec::new(),
            fresh_by: None,
            rank: Rank::Default,
            filter: None,
            retrieval: Retrieval::Lexical,
            search_after: None,
            skip_total: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    /// The `DataDocument` id, such as `MantleParty`.
    pub document_id: String,
    /// The record id, primary key values joined with `::`.
    pub id: String,
    /// The physical store name, `mantle_party` for `MantleParty`.
    pub index: String,
    pub score: f64,
    pub body: Document,
    pub highlights: IndexMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchPage {
    pub hits: Vec<SearchHit>,
    /// Count of matching documents, not just this page; what it counts is `total_relation`.
    pub total: u64,
    pub total_relation: TotalRelation,
}

/// A search of a user's work as a `moqui.search` client event (docs/tools/Monitoring.md, Client events) and on its
/// span: the scope (the index, else the first document's), the bucket of the result count and whether the count is of
/// bounded candidates only, never the query. Not for a telemetry index, which the server's own screens search.
fn note_search(target: &Target, mappings: &[Arc<DocumentMapping>], page: &SearchPage) {
    if mappings.iter().any(|mapping| {
        telemetry::is_telemetry_index(&mapping.document_id) || telemetry::is_telemetry_index(&mapping.physical_name)
    }) {
        return;
    }
    let scope = match target {
        Target::Index(name) => name.clone(),
        Target::Documents(_) => mappings
            .first()
            .map(|mapping| {
                mapping
                    .index_name
                    .clone()
                    .unwrap_or_else(|| mapping.document_id.clone())
            })
            .unwrap_or_default(),
    };
    let bucket = crate::telemetry::client::results_bucket(page.total);
    let partial = page.total_relation != TotalRelation::Eq;
    crate::context::ExecutionContext::with_current(|ec| {
        if ec.top_span_recording() {
            ec.set_top_span_attribute("moqui.search.results", Value::string(bucket));
            ec.set_top_span_attribute("moqui.search.partial", Value::Bool(partial));
        }
        crate::telemetry::client::emit(
            ec.factory(),
            "moqui.search",
            &[
                ("moqui.search.scope", Value::String(scope)),
                ("moqui.search.results", Value::string(bucket)),
                ("moqui.search.partial", Value::Bool(partial)),
            ],
        );
    });
}

/// What [`SearchPage::total`] counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TotalRelation {
    /// Every document that matches. Lexical and hybrid searches.
    #[default]
    Eq,
    /// The bounded candidates a semantic search ranked.
    Candidates,
}

impl TotalRelation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Candidates => "candidates",
        }
    }
}

/// An opt-in search feature beyond the baseline query and aggregation trees. A backend lists the
/// ones it has; a request that needs one it lacks is an error naming it, never a quiet fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// `Query::Near`: terms in order within a number of other words.
    Proximity,
    /// `Query::Fuzzy`: typo recovery on a document's title.
    Fuzzy,
    /// `Query::Suggest`: title and word prefixes as someone types.
    Autocomplete,
    /// `Rank::CoverDensity`: field weights from `searchWeight` and cover-density ranking.
    WeightedRank,
    /// Accent folding in the text configuration.
    Accent,
    /// Embedding retrieval.
    Semantic,
    /// Fusing lexical, fuzzy, and semantic candidates.
    Hybrid,
}

impl Capability {
    pub fn name(self) -> &'static str {
        match self {
            Self::Proximity => "proximity",
            Self::Fuzzy => "fuzzy",
            Self::Autocomplete => "autocomplete",
            Self::WeightedRank => "weightedRank",
            Self::Accent => "accent",
            Self::Semantic => "semantic",
            Self::Hybrid => "hybrid",
        }
    }
}

/// The error for a request that needs `capability` on a backend without it.
pub fn capability_error(capability: Capability, backend: &str) -> Error {
    Error::new(format!(
        "the {backend} search backend does not have the {} capability",
        capability.name()
    ))
}

/// A read replica's state, for `/metrics`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReplicaStatus {
    /// Seconds since the last replayed transaction, `None` when the replica cannot be read.
    pub lag_seconds: Option<f64>,
    /// Reads that ran on the primary: a fresh read that timed out, or a replica error.
    pub primary_fallbacks: u64,
}

/// Write a telemetry batch, retrying what was not acknowledged. Returns how many were persisted. A document that still
/// fails is skipped: the first reason, with the count, goes to the telemetry worker
/// ([`crate::telemetry::note_write_error`]), which counts them failed and logs once per batch, rate-limited, so an
/// outage does not log every document.
fn retry_telemetry_batch(
    documents: &[(String, Document)],
    mut write: impl FnMut(&[(String, Document)]) -> Result<Vec<TelemetryItem>, Error>,
    mut wait: impl FnMut(std::time::Duration),
    index: &str,
) -> Result<usize, Error> {
    let mut pending = documents.to_vec();
    let mut accepted = 0;
    let mut failed = 0_usize;
    let mut first_error = None;
    for attempt in 0..3 {
        if attempt > 0 {
            wait(std::time::Duration::from_millis(if attempt == 1 { 100 } else { 500 }));
        }
        let outcomes = match write(&pending) {
            Ok(outcomes) if outcomes.len() == pending.len() => outcomes,
            Ok(_) => pending
                .iter()
                .map(|_| TelemetryItem::Retryable("invalid batch acknowledgement".into()))
                .collect(),
            Err(error) => pending
                .iter()
                .map(|_| TelemetryItem::Retryable(error.to_string()))
                .collect(),
        };
        let mut retry = Vec::new();
        for (document, outcome) in pending.into_iter().zip(outcomes) {
            match outcome {
                TelemetryItem::Accepted => accepted += 1,
                TelemetryItem::Retryable(_) if attempt < 2 => retry.push(document),
                TelemetryItem::Retryable(error) | TelemetryItem::Rejected(error) => {
                    failed += 1;
                    first_error.get_or_insert_with(|| format!("document {}: {error}", document.0));
                }
            }
        }
        if retry.is_empty() {
            break;
        }
        pending = retry;
    }
    if let Some(error) = first_error {
        crate::telemetry::note_write_error(&format!(
            "{failed} of {} {index} documents not persisted; first: {error}",
            documents.len()
        ));
    }
    Ok(accepted)
}

/// Per-input acknowledgement for local telemetry persistence. Positions always refer to the submitted batch.
#[derive(Debug)]
pub enum TelemetryItem {
    Accepted,
    Retryable(String),
    Rejected(String),
}

pub(crate) fn telemetry_record_error(error: &Error) -> bool {
    [
        "invalid input",
        "out of range",
        "cannot cast",
        "violates",
        "not JSON",
        "bulk index failed",
    ]
    .iter()
    .any(|reason| error.message().contains(reason))
}

/// One search store. The facade resolves targets and mappings; a backend compiles and runs.
pub trait SearchBackend: Send + Sync {
    fn name(&self) -> &'static str;
    /// Create the store for a document, or rebuild it when its stored shape changed.
    fn ensure_index(&self, mapping: &DocumentMapping) -> Result<(), Error>;
    fn index_exists(&self, mapping: &DocumentMapping) -> Result<bool, Error>;
    /// Insert or replace documents. Control fields are already removed from each body.
    fn index_documents(&self, mapping: &DocumentMapping, documents: &[(String, Document)]) -> Result<usize, Error>;
    /// Telemetry exporter writes may acknowledge durable indexing before a search refresh.
    /// Backends with committed read visibility keep their ordinary write semantics.
    fn index_telemetry_documents(
        &self,
        mapping: &DocumentMapping,
        documents: &[(String, Document)],
    ) -> Result<usize, Error> {
        self.index_documents(mapping, documents)
    }
    /// Input-position outcomes let telemetry retry a partial bulk write without replaying accepted records.
    fn index_telemetry_batch(
        &self,
        mapping: &DocumentMapping,
        documents: &[(String, Document)],
    ) -> Result<Vec<TelemetryItem>, Error> {
        match self.index_telemetry_documents(mapping, documents) {
            Ok(count) if count == documents.len() => Ok(documents.iter().map(|_| TelemetryItem::Accepted).collect()),
            Ok(_) => Err(Error::new("telemetry backend returned an incomplete acknowledgement")),
            Err(error) if telemetry_record_error(&error) => Ok(documents
                .iter()
                .map(
                    |document| match self.index_telemetry_documents(mapping, std::slice::from_ref(document)) {
                        Ok(1) => TelemetryItem::Accepted,
                        Ok(_) => TelemetryItem::Retryable("incomplete acknowledgement".into()),
                        Err(error) if telemetry_record_error(&error) => TelemetryItem::Rejected(error.to_string()),
                        Err(error) => TelemetryItem::Retryable(error.to_string()),
                    },
                )
                .collect()),
            Err(error) => Err(error),
        }
    }

    /// Atomically add a nonnegative counter while retaining the earliest/latest observation.
    /// A backend must not implement this with a read-modify-write pair.
    fn upsert_counter(
        &self,
        _mapping: &DocumentMapping,
        _id: &str,
        _document: &Document,
        _counter: &str,
    ) -> Result<(), Error> {
        Err(Error::new(
            "this search backend does not support atomic counter upserts",
        ))
    }
    /// Index documents whose data was read at `read_at`. A stored document read later is kept, so two deliveries
    /// of one record that finish out of order leave the newer read. Without `read_at` this is `index_documents`.
    fn index_documents_at(
        &self,
        mapping: &DocumentMapping,
        documents: &[(String, Document)],
        read_at: Option<jiff::Timestamp>,
    ) -> Result<usize, Error> {
        let _ = read_at;
        self.index_documents(mapping, documents)
    }
    /// Have a search find what was written before this call. A backend whose searches find each write once it is answered
    /// has nothing to do.
    fn refresh(&self, _mapping: &DocumentMapping) -> Result<(), Error> {
        Ok(())
    }
    fn delete_document(&self, mapping: &DocumentMapping, id: &str) -> Result<bool, Error>;
    fn delete_matching(&self, mapping: &DocumentMapping, filter: &Query) -> Result<u64, Error>;
    /// Delete at most about `limit` documents that match `filter`, in a transaction of their own, answering how many:
    /// fewer than `limit` says none is left. A backend that deletes by query in the store deletes them all.
    fn delete_matching_limit(&self, mapping: &DocumentMapping, filter: &Query, _limit: usize) -> Result<u64, Error> {
        self.delete_matching(mapping, filter)
    }
    /// Drop the time partitions of `mapping` (of `granularity`'s, for metrics) that hold only rows before `before`,
    /// answering how many. A backend or table without them has none, and retention deletes rows instead.
    fn drop_partitions_before(
        &self,
        _mapping: &DocumentMapping,
        _granularity: Option<&str>,
        _before: jiff::Timestamp,
    ) -> Result<u64, Error> {
        Ok(0)
    }
    /// Make the time partitions ahead that `mapping`'s table will need. Failures are the backend's to log.
    fn maintain_partitions(&self, _mapping: &DocumentMapping) {}
    /// Move an existing table of `mapping` into time partitions. `None` when there is nothing to move.
    fn partition_existing(&self, _mapping: &DocumentMapping) -> Result<Option<postgres::PartitionReport>, Error> {
        Err(Error::new(format!(
            "the {} search backend has no table partitions",
            self.name()
        )))
    }
    fn get_document(&self, mapping: &DocumentMapping, id: &str) -> Result<Option<Document>, Error>;
    /// `mappings` are the stores that exist for the target.
    fn search(&self, mappings: &[Arc<DocumentMapping>], request: &SearchRequest) -> Result<SearchPage, Error>;
    fn aggregate(
        &self,
        mapping: &DocumentMapping,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
    ) -> Result<moqui_lib::object::ValueMap, Error>;
    /// Execute against the union of these already-authorized stores before calculating
    /// metrics. Backends must never approximate this by merging local percentiles/top-Ns.
    fn aggregate_many(
        &self,
        mappings: &[Arc<DocumentMapping>],
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        fresh_by: Option<std::time::Instant>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        let _ = (mappings, filter, aggs, fresh_by);
        Err(Error::new(
            "this backend does not support combined-population aggregations",
        ))
    }
    fn drop_index(&self, mapping: &DocumentMapping) -> Result<(), Error>;
    /// [`Self::aggregate`] for read-your-writes, as [`SearchRequest::fresh_by`] describes. A backend
    /// with no read replica reads its one store.
    fn aggregate_fresh(
        &self,
        mapping: &DocumentMapping,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        _fresh_by: Option<std::time::Instant>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        self.aggregate(mapping, filter, aggs)
    }
    /// Replica lag and how many reads fell back to the primary, when reads go to a replica.
    fn replica_status(&self) -> Option<ReplicaStatus> {
        None
    }
    /// The opt-in features this backend has.
    fn capabilities(&self) -> Vec<Capability> {
        Vec::new()
    }
    /// Nearest neighbors of `vector` among documents whose embedding carries the stamp `model` (what made it:
    /// `semantic::SemanticSettings::stamp`) that match `filter`, closest first, at most `k` over all of `mappings`.
    /// The score is cosine similarity.
    fn semantic_search(
        &self,
        _mappings: &[Arc<DocumentMapping>],
        _vector: &[f32],
        _model: &str,
        _filter: Option<&Query>,
        _k: usize,
    ) -> Result<Vec<SearchHit>, Error> {
        Err(capability_error(Capability::Semantic, self.name()))
    }
    /// Documents with no embedding stamped `model`, or one older than the stored body, at most `limit`.
    fn pending_embeddings(
        &self,
        _mapping: &DocumentMapping,
        _model: &str,
        _limit: usize,
    ) -> Result<Vec<semantic::PendingEmbedding>, Error> {
        Ok(Vec::new())
    }
    /// Store an embedding made from the body indexed at `seen`. False, and nothing stored, when
    /// the document was indexed again since, so a stale vector never replaces a newer body's.
    fn store_embedding(
        &self,
        _mapping: &DocumentMapping,
        _id: &str,
        _seen: &str,
        _model: &str,
        _vector: &[f32],
    ) -> Result<bool, Error> {
        Err(capability_error(Capability::Semantic, self.name()))
    }
    /// Record that `model` could not embed the body indexed at `seen`, so the document is not
    /// pending again until it is indexed again, and it has no vector. False when it was indexed
    /// again since.
    fn mark_embedding_failed(
        &self,
        _mapping: &DocumentMapping,
        _id: &str,
        _seen: &str,
        _model: &str,
    ) -> Result<bool, Error> {
        Err(capability_error(Capability::Semantic, self.name()))
    }
    /// How many documents of `mapping` wait for an embedding stamped `model` ([`Self::pending_embeddings`] with no
    /// limit, counted). 0 for a backend, or a document type, that stores no vectors.
    fn embedding_backlog(&self, _mapping: &DocumentMapping, _model: &str) -> Result<u64, Error> {
        Ok(0)
    }
    /// True when this backend is an Elastic-compatible server the `/search` and `/dashboard` proxies (`ProxyServlet.js`) can reach.
    fn has_elastic_api(&self) -> bool {
        false
    }
}

pub struct SearchFacade {
    backend: Arc<dyn SearchBackend>,
    entity: EntityFacade,
    mappings: Mutex<HashMap<String, Arc<DocumentMapping>>>,
    ensured: Mutex<HashSet<String>>,
    /// The data document definition generation `mappings` and `ensured` were filled under. A definition written here or
    /// on a cluster peer changes it, and the next use reads the definitions again.
    generation: AtomicU64,
    /// The local embedding model, when one is installed.
    embedder: RwLock<Option<semantic::SharedEmbedder>>,
    /// How the text that is embedded is made: the prefixes of the embedding model and the character limit
    /// (`semantic query-prefix`, `document-prefix`, `max-chars`).
    semantic: RwLock<semantic::SemanticSettings>,
    /// The vectors of the texts [`Self::rank_texts`] ranked.
    text_vectors: Mutex<rank::VectorCache>,
}

impl SearchFacade {
    pub fn new(backend: Arc<dyn SearchBackend>, entity: EntityFacade) -> Self {
        Self {
            backend,
            entity,
            mappings: Mutex::new(HashMap::new()),
            ensured: Mutex::new(HashSet::new()),
            generation: AtomicU64::new(0),
            embedder: RwLock::new(None),
            semantic: RwLock::new(semantic::SemanticSettings::default()),
            text_vectors: Mutex::new(rank::VectorCache::default()),
        }
    }

    /// Forget the mappings and the indexes ensured when a data document definition changed since they were made.
    fn follow_definitions(&self) {
        let now = crate::entity::cache::feed_definition_generation(&self.entity);
        if self.generation.swap(now, Ordering::AcqRel) != now {
            lock(&self.mappings).clear();
            lock(&self.ensured).clear();
        }
    }

    /// Install (or remove) the embedding model semantic search and the embedding worker use.
    pub fn set_embedder(&self, embedder: Option<semantic::SharedEmbedder>) {
        *write(&self.embedder) = embedder;
    }

    /// The embedder, when a text may go to it now: one outside this server only where the conf allows it, and never while
    /// there is a guarded account ([`crate::user::outside_embedding_refused`]). With none a search goes by words, and the
    /// embedding worker leaves the documents waiting.
    pub fn embedder(&self) -> Option<semantic::SharedEmbedder> {
        self.installed_embedder()
            .filter(|model| model.is_local() || !crate::user::outside_embedding_refused(&self.entity))
    }

    /// The embedder the conf installed, for a caller that keeps it and asks at each use whether it may have a text, as the
    /// vector fields of the entities do.
    pub fn installed_embedder(&self) -> Option<semantic::SharedEmbedder> {
        let model = read(&self.embedder).clone()?;
        (model.is_local() || read(&self.semantic).allow_remote).then_some(model)
    }

    /// Set the text put before a query, and before a document, when it is embedded: the instructions the model was
    /// trained with (`semantic query-prefix` and `document-prefix`). The character limit stays as it is.
    pub fn set_prefixes(&self, query: &str, document: &str) {
        let mut settings = write(&self.semantic);
        settings.query_prefix = query.to_string();
        settings.document_prefix = document.to_string();
    }

    /// Set how the text that is embedded is made (`search-facade semantic`: the prefixes and `max-chars`). A change
    /// of the document prefix or the limit changes [`Self::embedding_stamp`], so the stored documents are embedded
    /// again by [`Self::embed_pending`].
    pub fn set_semantic(&self, settings: semantic::SemanticSettings) {
        *write(&self.semantic) = settings;
    }

    pub fn semantic_settings(&self) -> semantic::SemanticSettings {
        read(&self.semantic).clone()
    }

    /// The stamp stored beside the vectors made now, and the one a query is compared under: the installed embedder's
    /// signature with the facade's document prefix and character limit. `None` with no embedder.
    pub fn embedding_stamp(&self) -> Option<String> {
        let embedder = self.embedder()?;
        Some(read(&self.semantic).stamp(&*embedder))
    }

    /// The vector of the words of a search, by the query prefix or the embedder's own way with a query.
    fn query_vector(&self, embedder: &dyn semantic::Embedder, query: &str) -> Result<Vec<f32>, Error> {
        let prefix = read(&self.semantic).query_prefix.clone();
        hybrid::QueryEmbedder {
            embedder,
            stamp: "",
            prefix: &prefix,
        }
        .vector(query)
    }

    /// `texts` (at most [`rank::MAX_TEXTS`]) ranked against `query` by meaning and words, best first, at most `limit`: the
    /// semantic find of a page. The query and each text are cut to [`rank::MAX_CHARS`] characters. The texts' vectors are kept in
    /// memory, so a call with an empty query embeds the texts for the calls after it and ranks none.
    ///
    /// # Errors
    ///
    /// Returns an error when no embedder is installed, there are too many texts, or the model fails.
    pub fn rank_texts(&self, query: &str, texts: &[String], limit: usize) -> Result<Vec<rank::RankedText>, Error> {
        let embedder = self.embedder().ok_or_else(|| {
            Error::new("no embedding model is installed: search-facade semantic needs enabled=\"true\" and an embedder")
        })?;
        if texts.len() > rank::MAX_TEXTS {
            return Err(Error::new(format!(
                "{} texts is more than the {} one call ranks",
                texts.len(),
                rank::MAX_TEXTS
            )));
        }
        let texts: Vec<String> = texts.iter().map(|text| rank::clip(text)).collect();
        let document_prefix = read(&self.semantic).document_prefix.clone();
        let vectors = rank::VectorCache::vectors(&self.text_vectors, &*embedder, &document_prefix, &texts)?;
        let query = rank::clip(query.trim());
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let query_vector = self.query_vector(&*embedder, &query)?;
        Ok(rank::rank(&query, &query_vector, &texts, &vectors, limit))
    }

    /// Embed documents of `target` that have no current embedding, at most `batch` per document
    /// type. Returns how many were stored. Nothing when no embedder is installed or the backend
    /// has no semantic search.
    ///
    /// A document is current when its vector carries [`Self::embedding_stamp`] and was made from the body that is
    /// stored now. The text is made with the facade's document prefix and character limit
    /// ([`Self::set_semantic`]), which are in the stamp: a change of either, or of the model, makes every document
    /// pending again, and meanwhile a search compares only the vectors already made the new way.
    ///
    /// A document the model fails on, or gets a vector of the wrong length or with a non-finite
    /// value for, is logged and marked failed while others of its batch embed, so it does not
    /// stop the documents behind it. It is tried again when it is indexed again.
    ///
    /// # Errors
    ///
    /// Returns an error when the model fails on every document of a batch, or a store write fails.
    pub fn embed_pending(&self, target: &Target, batch: usize) -> Result<usize, Error> {
        let Some(embedder) = self.embedder() else {
            return Ok(0);
        };
        if !self.backend.capabilities().contains(&Capability::Semantic) {
            return Ok(0);
        }
        let settings = self.semantic_settings();
        let stamp = settings.stamp(&*embedder);
        let mut stored = 0;
        self.for_embedding_targets(target, |mapping| {
            let pending = self.backend.pending_embeddings(mapping, &stamp, batch)?;
            if pending.is_empty() {
                return Ok(());
            }
            let texts: Vec<String> = pending
                .iter()
                .map(|item| {
                    let text = semantic::embedding_text(mapping, &item.body, settings.max_chars);
                    format!("{}{text}", settings.document_prefix)
                })
                .collect();
            let results = embed_each(&*embedder, &texts)?;
            // No document of the batch embedded: the model is failing, not a document.
            if !results.iter().any(Result::is_ok) {
                let reason = results.into_iter().find_map(Result::err).unwrap_or_default();
                return Err(Error::new(format!(
                    "embedding {} failed: {reason}",
                    mapping.document_id
                )));
            }
            for (item, result) in pending.iter().zip(results) {
                match result {
                    Ok(vector) => {
                        if self
                            .backend
                            .store_embedding(mapping, &item.id, &item.seen, &stamp, &vector)?
                        {
                            stored += 1;
                        }
                    }
                    Err(reason) => {
                        tracing::warn!(document = %mapping.document_id, id = %item.id, error = %reason,
                            "embedding failed; the document is skipped until it is indexed again");
                        self.backend
                            .mark_embedding_failed(mapping, &item.id, &item.seen, &stamp)?;
                    }
                }
            }
            Ok(())
        })?;
        Ok(stored)
    }

    // A broken index must not starve every type after it. Surface a total failure to the job runner.
    fn for_embedding_targets(
        &self,
        target: &Target,
        mut visit: impl FnMut(&DocumentMapping) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut succeeded = false;
        let mut failure = None;
        for id in self.target_documents(target)? {
            let result = self.mapping(&id).and_then(|mapping| {
                if !self.backend.index_exists(&mapping)? {
                    return Ok(false);
                }
                visit(&mapping)?;
                Ok(true)
            });
            match result {
                Ok(visited) => succeeded |= visited,
                Err(error) => {
                    tracing::error!(document = %id, %error, "Cannot process document embeddings");
                    failure = Some(error);
                }
            }
        }
        if !succeeded {
            if let Some(error) = failure {
                return Err(error);
            }
        }
        Ok(())
    }

    /// How many documents of each document type of `target` wait for an embedding ([`Self::embed_pending`] would
    /// make): the backlog of the embedding job. Empty when no embedder is installed or the backend has no semantic
    /// search; a type with no index, or with nothing waiting, is left out.
    ///
    /// # Errors
    ///
    /// Returns an error when a count fails.
    pub fn embedding_backlog(&self, target: &Target) -> Result<Vec<(String, u64)>, Error> {
        let Some(stamp) = self.embedding_stamp() else {
            return Ok(Vec::new());
        };
        if !self.backend.capabilities().contains(&Capability::Semantic) {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        self.for_embedding_targets(target, |mapping| {
            let waiting = self.backend.embedding_backlog(mapping, &stamp)?;
            if waiting > 0 {
                out.push((mapping.document_id.clone(), waiting));
            }
            Ok(())
        })?;
        Ok(out)
    }

    pub fn backend(&self) -> &dyn SearchBackend {
        self.backend.as_ref()
    }

    pub fn entity(&self) -> &EntityFacade {
        &self.entity
    }

    /// The stored shape of a document, from its `DataDocument` definition.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition does not resolve.
    pub fn mapping(&self, data_document_id: &str) -> Result<Arc<DocumentMapping>, Error> {
        self.follow_definitions();
        if let Some(found) = lock(&self.mappings).get(data_document_id) {
            return Ok(Arc::clone(found));
        }
        if let Some(mapping) = telemetry::telemetry_mapping(data_document_id) {
            let mapping = Arc::new(mapping);
            lock(&self.mappings).insert(data_document_id.to_string(), Arc::clone(&mapping));
            return Ok(mapping);
        }
        let info = document::document_info(&self.entity, data_document_id)?;
        let mapping = Arc::new(DocumentMapping::from_info(&info));
        lock(&self.mappings).insert(data_document_id.to_string(), Arc::clone(&mapping));
        Ok(mapping)
    }

    /// Forget cached definitions and mappings, so the next call reads `DataDocument` again.
    pub fn clear_definitions(&self) {
        lock(&self.mappings).clear();
        lock(&self.ensured).clear();
        document::clear_document_cache(&self.entity);
    }

    /// Document ids for a target. An index with no documents is empty.
    ///
    /// # Errors
    ///
    /// Returns an error when the `DataDocument` table cannot be read.
    pub fn target_documents(&self, target: &Target) -> Result<Vec<String>, Error> {
        match target {
            Target::Documents(ids) => Ok(ids.clone()),
            Target::Index(name) if telemetry::is_telemetry_index(name) => Ok(vec![name.clone()]),
            Target::Index(name) => document::documents_in_index(&self.entity, name),
        }
    }

    /// Every document type with an index name, as one target: what the embedding job goes through when it is given
    /// no index or type. Telemetry indexes are not among them (they have no vectors).
    ///
    /// # Errors
    ///
    /// Returns an error when the document definitions cannot be read.
    pub fn every_document(&self) -> Result<Target, Error> {
        document::indexed_documents(&self.entity).map(Target::Documents)
    }

    /// The opt-in features available: the backend's, less semantic search when no embedder is
    /// installed.
    pub fn capabilities(&self) -> Vec<Capability> {
        let mut out = self.backend.capabilities();
        if self.embedder().is_none() {
            out.retain(|capability| *capability != Capability::Semantic);
        }
        out
    }

    /// An error naming the first of `needs` the backend does not have.
    fn require(&self, needs: &[Capability]) -> Result<(), Error> {
        if needs.is_empty() {
            return Ok(());
        }
        let have = self.capabilities();
        match needs.iter().find(|need| !have.contains(need)) {
            Some(missing) => Err(capability_error(*missing, self.backend.name())),
            None => Ok(()),
        }
    }

    /// Flat framework-owned documents share the same stores on both backends. Caller-supplied
    /// ids make interval rollups idempotent; otherwise the backend generates an id.
    pub fn index_entries(&self, index: &str, entries: Vec<Document>) -> Result<usize, Error> {
        self.index_entries_inner(index, entries, false)
    }

    /// Queue-worker telemetry ingestion. OpenSearch acknowledges a bulk write before its
    /// normal index refresh; stable ids keep retries idempotent. Other backends retain
    /// committed visibility. Use `index_entries` when the caller needs searchable writes.
    pub fn index_entries_deferred_refresh(&self, index: &str, entries: Vec<Document>) -> Result<usize, Error> {
        self.index_entries_inner(index, entries, true)
    }

    fn index_entries_inner(&self, index: &str, entries: Vec<Document>, deferred_refresh: bool) -> Result<usize, Error> {
        if !telemetry::is_telemetry_index(index) {
            return Err(Error::new(format!("unknown telemetry index {index}")));
        }
        if entries.is_empty() {
            return Ok(0);
        }
        let mapping = self.ensure_cached(index)?;
        let documents: Vec<_> = entries
            .into_iter()
            .map(|mut body| {
                if mapping.root.children.contains_key(telemetry::ATTRIBUTE_VALUES) {
                    telemetry::prepare_attributes(&mut body);
                }
                let id = body
                    .shift_remove("_id")
                    .map(|v| moqui_lib::object::to_plain_string(&v))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(postgres::generated_doc_id);
                (id, body)
            })
            .collect();
        if !deferred_refresh {
            return match self.backend.index_documents(&mapping, &documents) {
                Ok(count) => Ok(count),
                Err(error) if telemetry_record_error(&error) => {
                    let mut indexed = 0;
                    for document in &documents {
                        match self.backend.index_documents(&mapping, std::slice::from_ref(document)) {
                            Ok(count) => indexed += count,
                            Err(error) => {
                                tracing::error!(index, id = %document.0, %error, "telemetry document rejected; continuing")
                            }
                        }
                    }
                    Ok(indexed)
                }
                Err(error) => Err(error),
            };
        }
        retry_telemetry_batch(
            &documents,
            |batch| self.backend.index_telemetry_batch(&mapping, batch),
            std::thread::sleep,
            index,
        )
    }

    pub fn upsert_counter(&self, index: &str, id: &str, document: &Document, counter: &str) -> Result<(), Error> {
        if !telemetry::is_telemetry_index(index) || id.is_empty() {
            return Err(Error::new("atomic counters require a telemetry index and id"));
        }
        let mapping = self.ensure_cached(index)?;
        if mapping
            .root
            .fields
            .get(counter)
            .is_none_or(|f| f.kind != FieldKind::Long)
        {
            return Err(Error::new("counter must be a mapped integer field"));
        }
        let count = document
            .get(counter)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_else(|| "0".into())
            .parse::<i64>()
            .map_err(|_| Error::new("counter increment must be a whole number"))?;
        if count < 0 {
            return Err(Error::new("counter increment must be nonnegative"));
        }
        self.backend.upsert_counter(&mapping, id, document, counter)
    }

    /// `ensure_index`: create or rebuild the store from the current definition.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition does not resolve or the store cannot be made.
    pub fn ensure_index(&self, data_document_id: &str) -> Result<(), Error> {
        not_fenced()?;
        lock(&self.ensured).remove(data_document_id);
        lock(&self.mappings).remove(data_document_id);
        document::clear_document_cache(&self.entity);
        self.ensure_cached(data_document_id).map(|_| ())
    }

    fn ensure_cached(&self, data_document_id: &str) -> Result<Arc<DocumentMapping>, Error> {
        let mapping = self.mapping(data_document_id)?;
        if lock(&self.ensured).contains(data_document_id) {
            return Ok(mapping);
        }
        self.backend.ensure_index(&mapping)?;
        lock(&self.ensured).insert(data_document_id.to_string());
        Ok(mapping)
    }

    /// Index documents as `EntityDataDocument` builds them. Each names its document in `_type`
    /// and its record in `_id`. Control fields are not stored in the body.
    ///
    /// # Errors
    ///
    /// Returns an error when a document has no `_type` or `_id`, or the store write fails.
    pub fn index_documents(&self, documents: &[Document]) -> Result<usize, Error> {
        not_fenced()?;
        // By type, and by the time the document's data was read (`_timestamp`, set when a document is assembled).
        let mut grouped: IndexMap<ReadGroup, Vec<(String, Document)>> = IndexMap::default();
        for doc in documents {
            let doc_type = control_text(doc, "_type").ok_or_else(|| Error::new("a document to index has no _type"))?;
            let id = control_text(doc, "_id").ok_or_else(|| Error::new(format!("a {doc_type} document has no _id")))?;
            let read_at = control_text(doc, "_timestamp").and_then(|text| text.parse::<jiff::Timestamp>().ok());
            let mut body = doc.clone();
            for name in CONTROL_FIELDS {
                body.shift_remove(name);
            }
            grouped.entry((doc_type, read_at)).or_default().push((id, body));
        }
        let mut count = 0;
        for ((doc_type, read_at), docs) in grouped {
            let mapping = self.ensure_cached(&doc_type)?;
            count += self.backend.index_documents_at(&mapping, &docs, read_at)?;
        }
        Ok(count)
    }

    /// Remove one document. False when it was not there.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition does not resolve or the store write fails.
    pub fn delete_document(&self, data_document_id: &str, id: &str) -> Result<bool, Error> {
        not_fenced()?;
        let mapping = self.mapping(data_document_id)?;
        if !self.backend.index_exists(&mapping)? {
            return Ok(false);
        }
        self.backend.delete_document(&mapping, id)
    }

    /// Have a search or a delete by query of `index` find what was written before this call, telemetry's deferred writes
    /// ([`Self::index_entries_deferred_refresh`]) included.
    ///
    /// # Errors
    ///
    /// Returns an error when the store refuses.
    pub fn refresh(&self, index: &str) -> Result<(), Error> {
        let mapping = self.mapping(index)?;
        if self.backend.index_exists(&mapping)? {
            self.backend.refresh(&mapping)?;
        }
        Ok(())
    }

    /// Remove every document of the target that matches `filter`. Returns how many.
    ///
    /// # Errors
    ///
    /// Returns an error when the filter does not compile or the store write fails.
    pub fn delete_matching(&self, target: &Target, filter: &Query) -> Result<u64, Error> {
        not_fenced()?;
        let filter = &filter.normalized()?;
        let mut count = 0;
        for id in self.target_documents(target)? {
            let mapping = self.mapping(&id)?;
            if self.backend.index_exists(&mapping)? {
                count += self.backend.delete_matching(&mapping, filter)?;
            }
        }
        Ok(count)
    }

    /// [`Self::delete_matching`] in batches of `batch` documents, each committed on its own, so a large delete never
    /// holds one long statement or transaction (a store's statement timeout would cancel it and keep every row). Stops
    /// when a batch finds fewer than `batch`, or once `budget` has passed: the rest are left for the next call.
    ///
    /// # Errors
    ///
    /// Returns an error when the filter does not compile or a batch fails; the batches before it stay deleted.
    pub fn delete_matching_in_batches(
        &self,
        target: &Target,
        filter: &Query,
        batch: usize,
        budget: std::time::Duration,
    ) -> Result<u64, Error> {
        not_fenced()?;
        let filter = &filter.normalized()?;
        let batch = batch.max(1);
        let started = std::time::Instant::now();
        let mut count = 0;
        for id in self.target_documents(target)? {
            let mapping = self.mapping(&id)?;
            if !self.backend.index_exists(&mapping)? {
                continue;
            }
            loop {
                let deleted = self.backend.delete_matching_limit(&mapping, filter, batch)?;
                count += deleted;
                if deleted < batch as u64 || started.elapsed() >= budget {
                    break;
                }
            }
        }
        Ok(count)
    }

    /// Drop the whole time partitions of a telemetry index before `before` (`granularity`'s, for metrics), as
    /// retention does before it deletes the rest. Answers how many; none when the store has no partitions.
    ///
    /// # Errors
    ///
    /// Returns an error when the partitions cannot be listed.
    pub fn drop_partitions_before(
        &self,
        index: &str,
        granularity: Option<&str>,
        before: jiff::Timestamp,
    ) -> Result<u64, Error> {
        let mapping = self.mapping(index)?;
        if !self.backend.index_exists(&mapping)? {
            return Ok(0);
        }
        self.backend.drop_partitions_before(&mapping, granularity, before)
    }

    /// Make the time partitions ahead for a telemetry index whose store exists.
    pub fn maintain_partitions(&self, index: &str) {
        match self.mapping(index) {
            Ok(mapping) if self.backend.index_exists(&mapping).unwrap_or(false) => {
                self.backend.maintain_partitions(&mapping);
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, index, "no mapping to keep partitions for"),
        }
    }

    /// Move a telemetry index's existing table into day partitions (`partition-telemetry`).
    ///
    /// # Errors
    ///
    /// Returns an error when partitioning is off, the index cannot be partitioned, or the move fails.
    pub fn partition_existing(&self, index: &str) -> Result<Option<postgres::PartitionReport>, Error> {
        let mapping = self.mapping(index)?;
        self.backend.partition_existing(&mapping)
    }

    /// The stored body of one document, without control fields.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition does not resolve or the read fails.
    pub fn get_document(&self, data_document_id: &str, id: &str) -> Result<Option<Document>, Error> {
        let mapping = self.mapping(data_document_id)?;
        if !self.backend.index_exists(&mapping)? {
            return Ok(None);
        }
        let mut body = self.backend.get_document(&mapping, id)?;
        if telemetry::is_telemetry_index(data_document_id) {
            if let Some(body) = &mut body {
                body.shift_remove(telemetry::ATTRIBUTE_VALUES);
            }
        }
        Ok(body)
    }

    /// True when at least one document of the target has a store.
    ///
    /// # Errors
    ///
    /// Returns an error when the definitions or the store cannot be read.
    pub fn target_exists(&self, target: &Target) -> Result<bool, Error> {
        for id in self.target_documents(target)? {
            if self.backend.index_exists(&*self.mapping(&id)?)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Search. Documents with no store yet are skipped, so a target with none is an empty page.
    ///
    /// # Errors
    ///
    /// Returns an error when the query does not compile against the documents, or the read fails.
    pub fn search(&self, target: &Target, request: &SearchRequest) -> Result<SearchPage, Error> {
        let mut normalized = request.clone();
        normalized.query = request.query.normalized()?;
        normalized.filter = request.filter.as_ref().map(Query::normalized).transpose()?;
        let request = &normalized;
        if let Some(after) = &request.search_after {
            if request.offset != 0
                || after.len() != request.sort.len()
                || request.sort.last().is_none_or(|s| s.field != "__cursor")
                || !matches!(request.retrieval, Retrieval::Lexical)
            {
                return Err(Error::new(
                    "cursor paging requires lexical search, zero offset, and explicit sort ending in __cursor",
                ));
            }
        }
        if request.limit > MAX_WINDOW || request.offset.saturating_add(request.limit) > MAX_WINDOW {
            return Err(Error::new(format!(
                "a search page must end within the first {MAX_WINDOW} results"
            )));
        }
        let mut mappings = Vec::new();
        for id in self.target_documents(target)? {
            let mapping = self.mapping(&id)?;
            if self.backend.index_exists(&mapping)? {
                mappings.push(mapping);
            }
        }
        if mappings.is_empty() {
            return Ok(SearchPage::default());
        }
        let mut needs = request.matching().capabilities();
        if request.rank == Rank::CoverDensity {
            needs.push(Capability::WeightedRank);
        }
        match &request.retrieval {
            Retrieval::Lexical => {}
            Retrieval::Hybrid(_) => needs.push(Capability::Hybrid),
            Retrieval::Semantic(_) => needs.push(Capability::Semantic),
        }
        self.require(&needs)?;
        if let Some(deadline) = request.fresh_by {
            fresh::wait_for_pending(deadline)?;
        }
        let mut page = match &request.retrieval {
            Retrieval::Lexical => self.backend.search(&mappings, request),
            Retrieval::Hybrid(options) => {
                let embedder = self.embedder();
                let settings = self.semantic_settings();
                let stamp = embedder.as_deref().map(|embedder| settings.stamp(embedder));
                let with = embedder
                    .as_deref()
                    .zip(stamp.as_deref())
                    .map(|(embedder, stamp)| hybrid::QueryEmbedder {
                        embedder,
                        stamp,
                        prefix: &settings.query_prefix,
                    });
                hybrid::search(&*self.backend, &mappings, request, options, with.as_ref())
            }
            Retrieval::Semantic(options) => {
                let embedder = self
                    .embedder()
                    .ok_or_else(|| capability_error(Capability::Semantic, self.backend.name()))?;
                let settings = self.semantic_settings();
                let stamp = settings.stamp(&*embedder);
                let with = hybrid::QueryEmbedder {
                    embedder: &*embedder,
                    stamp: &stamp,
                    prefix: &settings.query_prefix,
                };
                hybrid::semantic_search(&*self.backend, &mappings, request, options, &with)
            }
        }?;
        for hit in &mut page.hits {
            if telemetry::is_telemetry_index(&hit.document_id) {
                hit.body.shift_remove(telemetry::ATTRIBUTE_VALUES);
            }
        }
        note_search(target, &mappings, &page);
        Ok(page)
    }

    /// Aggregate over the target's document types: one type on its own index, several as one combined
    /// query. `filter` is the top-level constraint and does not score. A type without an index adds nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when a tree does not compile, or a result is over the bucket budget
    /// ([`limits::is_too_many_groups`]).
    pub fn aggregate(
        &self,
        target: &Target,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        self.aggregate_fresh(target, filter, aggs, None)
    }

    /// [`Self::aggregate`] with read-your-writes until `fresh_by`, as [`SearchRequest::fresh_by`].
    ///
    /// # Errors
    ///
    /// Returns an error when the target is not one document, or a tree does not compile.
    pub fn aggregate_fresh(
        &self,
        target: &Target,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        fresh_by: Option<std::time::Instant>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        let filter = &filter.normalized()?;
        let aggs = &agg::normalized(aggs)?;
        let ids = self.target_documents(target)?;
        if let Some(results) = self.document_facets(&ids, filter, aggs, fresh_by)? {
            return Ok(results);
        }
        let [id] = ids.as_slice() else {
            self.require(&filter.capabilities())?;
            if let Some(deadline) = fresh_by {
                fresh::wait_for_pending(deadline)?;
            }
            let mut mappings = Vec::new();
            for id in ids {
                let mapping = self.mapping(&id)?;
                if self.backend.index_exists(&mapping)? {
                    mappings.push(mapping);
                }
            }
            if mappings.is_empty() {
                return Ok(agg_empty_results(aggs));
            }
            return self.backend.aggregate_many(&mappings, filter, aggs, fresh_by);
        };
        let mapping = self.mapping(id)?;
        if !self.backend.index_exists(&mapping)? {
            return Ok(agg_empty_results(aggs));
        }
        self.require(&filter.capabilities())?;
        if let Some(deadline) = fresh_by {
            fresh::wait_for_pending(deadline)?;
        }
        self.aggregate_mapping(&mapping, filter, aggs, fresh_by)
    }

    fn aggregate_mapping(
        &self,
        mapping: &DocumentMapping,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        fresh_by: Option<std::time::Instant>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        let compiled = compile_document_terms(aggs);
        let mut result = self.backend.aggregate_fresh(mapping, filter, &compiled, fresh_by)?;
        restore_document_terms(aggs, &mut result, &mapping.document_id);
        Ok(result)
    }

    /// When every aggregation is a `terms` on `_document` with no sub-aggregations, the count of
    /// each document type matching `filter`, from exact search totals, so it works over any number
    /// of types on either backend. `None` for any other tree.
    fn document_facets(
        &self,
        ids: &[String],
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
        fresh_by: Option<std::time::Instant>,
    ) -> Result<Option<moqui_lib::object::ValueMap>, Error> {
        let facets: Vec<(&String, &agg::Terms)> = aggs
            .iter()
            .filter_map(|(name, agg)| match agg {
                Agg::Terms(terms) if terms.field == query::DOCUMENT_FIELD && terms.aggs.is_empty() => {
                    Some((name, terms))
                }
                _ => None,
            })
            .collect();
        if facets.is_empty() || facets.len() != aggs.len() {
            return Ok(None);
        }
        self.require(&filter.capabilities())?;
        if let Some(deadline) = fresh_by {
            fresh::wait_for_pending(deadline)?;
        }
        let mut counts: Vec<(String, u64)> = Vec::new();
        for id in ids {
            let mapping = self.mapping(id)?;
            if !self.backend.index_exists(&mapping)? {
                continue;
            }
            let mut request = SearchRequest::new(filter.clone());
            request.limit = 0;
            request.fresh_by = fresh_by;
            let total = self.backend.search(&[mapping], &request)?.total;
            if total > 0 {
                counts.push((id.clone(), total));
            }
        }
        let mut out = IndexMap::default();
        for (name, terms) in facets {
            let mut buckets = counts.clone();
            match &terms.order {
                agg::TermsOrder::Key { descending } => {
                    buckets.sort_by(|a, b| a.0.cmp(&b.0));
                    if *descending {
                        buckets.reverse();
                    }
                }
                agg::TermsOrder::Count { descending } => {
                    buckets.sort_by(|a, b| a.0.cmp(&b.0));
                    buckets.sort_by(|a, b| if *descending { b.1.cmp(&a.1) } else { a.1.cmp(&b.1) });
                }
                agg::TermsOrder::Metric { name, .. } => {
                    return Err(Error::new(format!(
                        "terms on {} has no metric {name} to order by",
                        query::DOCUMENT_FIELD
                    )));
                }
            }
            buckets.truncate(terms.size);
            let list = buckets
                .into_iter()
                .map(|(id, count)| {
                    let mut bucket = IndexMap::default();
                    bucket.insert("key".to_string(), Value::String(id.clone()));
                    bucket.insert("key_display".to_string(), Value::String(id));
                    bucket.insert(
                        "doc_count".to_string(),
                        Value::I64(i64::try_from(count).unwrap_or(i64::MAX)),
                    );
                    Value::Map(bucket)
                })
                .collect();
            let mut result = IndexMap::default();
            result.insert("buckets".to_string(), Value::List(list));
            out.insert(name.clone(), Value::Map(result));
        }
        Ok(Some(out))
    }

    /// Drop a document's store. The next index call makes it again.
    ///
    /// # Errors
    ///
    /// Returns an error when the definition does not resolve or the drop fails.
    pub fn drop_index(&self, data_document_id: &str) -> Result<(), Error> {
        not_fenced()?;
        let mapping = self.mapping(data_document_id)?;
        lock(&self.ensured).remove(data_document_id);
        self.backend.drop_index(&mapping)
    }
}

/// A document type is an identity supplied by the facade, never a body field. Each
/// per-type store has exactly one possible type bucket; a filter retains the parent's
/// row constraint and computes its metrics before the facade merges the stores.
fn compile_document_terms(aggs: &IndexMap<String, Agg>) -> IndexMap<String, Agg> {
    fn children(agg: &mut Agg) -> Option<&mut IndexMap<String, Agg>> {
        match agg {
            Agg::Filter { aggs, .. } | Agg::NamedFilters { aggs, .. } | Agg::Histogram { aggs, .. } => Some(aggs),
            Agg::Terms(terms) => Some(&mut terms.aggs),
            Agg::DateHistogram(histogram) => Some(&mut histogram.aggs),
            _ => None,
        }
    }
    let mut compiled = aggs.clone();
    for agg in compiled.values_mut() {
        if let Agg::Terms(terms) = agg {
            if terms.field == query::DOCUMENT_FIELD {
                *agg = Agg::Filter {
                    query: Query::MatchAll,
                    aggs: compile_document_terms(&terms.aggs),
                };
                continue;
            }
        }
        if let Some(nested) = children(agg) {
            *nested = compile_document_terms(nested);
        }
    }
    compiled
}

fn restore_document_terms(aggs: &IndexMap<String, Agg>, results: &mut moqui_lib::object::ValueMap, document_id: &str) {
    for (name, agg) in aggs {
        let Some(value) = results.get_mut(name) else { continue };
        if let Agg::Terms(terms) = agg {
            if terms.field == query::DOCUMENT_FIELD {
                let mut buckets = Vec::new();
                if let Value::Map(mut bucket) = std::mem::replace(value, Value::Null) {
                    let count = bucket
                        .get("doc_count")
                        .map(moqui_lib::object::to_plain_string)
                        .and_then(|value| value.parse::<u64>().ok())
                        .unwrap_or(0);
                    if count > 0 && count >= terms.min_doc_count && terms.size > 0 {
                        restore_document_terms(&terms.aggs, &mut bucket, document_id);
                        bucket.insert("key".into(), Value::string(document_id));
                        bucket.insert("key_display".into(), Value::string(document_id));
                        buckets.push(Value::Map(bucket));
                    }
                }
                *value = Value::Map(IndexMap::from_iter([("buckets".into(), Value::List(buckets))]));
                continue;
            }
        }
        if let Some(nested) = agg.sub_aggs() {
            if let Value::Map(map) = value {
                if matches!(agg, Agg::Filter { .. }) {
                    restore_document_terms(nested, map, document_id);
                } else if let Some(Value::List(buckets)) = map.get_mut("buckets") {
                    for bucket in buckets {
                        if let Value::Map(map) = bucket {
                            restore_document_terms(nested, map, document_id);
                        }
                    }
                }
            }
        }
    }
}

/// Results for a store that does not exist yet: empty buckets and zero metrics.
pub fn agg_empty_results(aggs: &IndexMap<String, Agg>) -> moqui_lib::object::ValueMap {
    let mut out = IndexMap::default();
    for (name, agg) in aggs {
        out.insert(name.clone(), agg_empty(agg));
    }
    out
}

/// The result of one aggregation over no documents.
pub fn agg_empty(agg: &Agg) -> Value {
    match agg {
        Agg::TopHits { .. } => Value::List(Vec::new()),
        Agg::HistogramMerge { bounds } => Value::Map(IndexMap::from_iter([
            (
                "bounds".into(),
                Value::List(bounds.iter().copied().map(Value::F64).collect()),
            ),
            ("buckets".into(), Value::List(vec![Value::I64(0); bounds.len() + 1])),
        ])),
        Agg::Metric { kind, .. } => {
            if matches!(kind, agg::Metric::ValueCount) {
                Value::I64(0)
            } else {
                Value::Null
            }
        }
        Agg::Sum { .. } => Value::Decimal(Default::default()),
        Agg::Extreme { .. } => Value::Null,
        Agg::CountDistinct { .. } => Value::I64(0),
        Agg::Filter { aggs, .. } => {
            let mut map = agg_empty_results(aggs);
            map.insert("doc_count".to_string(), Value::I64(0));
            map.move_index(map.len() - 1, 0);
            Value::Map(map)
        }
        Agg::DateHistogram(_) | Agg::Terms(_) | Agg::Histogram { .. } | Agg::NamedFilters { .. } => {
            let mut map = IndexMap::default();
            map.insert("buckets".to_string(), Value::List(Vec::new()));
            Value::Map(map)
        }
    }
}

/// One vector or the reason there is none, for each text of the index. A batch the model fails is embedded
/// again a text at a time, to find the texts it fails on, unless the embedder says its server is not
/// answering ([`semantic::Embedder::retries_each`]): then, and as soon as a text's retry says so, the
/// batch fails as a whole rather than costing a timeout a text. A vector of the wrong length or with
/// a non-finite value is a failure, since the store would refuse it.
///
/// # Errors
///
/// Returns the model's error for a batch of one text, or for a batch its server did not answer.
fn embed_each(embedder: &dyn semantic::Embedder, texts: &[String]) -> Result<Vec<Result<Vec<f32>, String>>, Error> {
    let vectors: Vec<Result<Vec<f32>, String>> = match embedder.embed_for_site_index(texts) {
        Ok(vectors) => vectors.into_iter().map(Ok).collect(),
        Err(err) if texts.len() <= 1 || !embedder.retries_each(&err) => return Err(err),
        Err(_) => {
            let mut each = Vec::with_capacity(texts.len());
            for text in texts {
                match embedder.embed_for_site_index(std::slice::from_ref(text)) {
                    Ok(mut one) => each.push(one.pop().ok_or_else(|| "the model returned no vector".to_string())),
                    Err(err) if !embedder.retries_each(&err) => return Err(err),
                    Err(err) => each.push(Err(err.message().to_string())),
                }
            }
            each
        }
    };
    let dimensions = embedder.dimensions();
    Ok(vectors
        .into_iter()
        .map(|vector| match vector {
            Ok(vector) if vector.len() != dimensions => {
                Err(format!("the vector has {} dimensions, not {dimensions}", vector.len()))
            }
            Ok(vector) if !vector.iter().all(|value| value.is_finite()) => {
                Err("the vector has a value that is not finite".to_string())
            }
            other => other,
        })
        .collect())
}

fn control_text(doc: &Document, name: &str) -> Option<String> {
    match doc.get(name) {
        None | Some(Value::Null) => None,
        Some(value) => Some(moqui_lib::object::to_plain_string(value)).filter(|text| !text.is_empty()),
    }
}

pub(crate) use moqui_lib::sync::lock;

#[derive(Default)]
struct Slot {
    facade: RwLock<Option<Arc<SearchFacade>>>,
}

/// Install the search facade on a factory. Feed receive and `ec.search` use it from then on.
pub fn install(factory: &ExecutionContextFactory, facade: SearchFacade) {
    let slot = factory.extension(|_| Slot::default());
    *write(&slot.facade) = Some(Arc::new(facade));
}

/// The facade installed on a factory.
pub fn installed(factory: &ExecutionContextFactory) -> Option<Arc<SearchFacade>> {
    let slot = factory.extension(|_| Slot::default());
    let found = read(&slot.facade).clone();
    found
}

/// The facade for the entered execution context.
///
/// # Errors
///
/// Returns an error when no context is entered or no search backend is configured.
pub fn current() -> Result<Arc<SearchFacade>, Error> {
    ExecutionContext::with_current(|ec| installed(ec.factory()))
        .ok_or_else(|| Error::new("no execution context is entered"))?
        .ok_or_else(|| Error::new("search is not configured"))
}

/// Java's `ElasticFacadeImpl` start, run by each factory: every DataFeed with `indexOnStartEmpty` Y that has a
/// document with no store yet gets an `IndexDataFeedDocuments` job for the feed. Runs in the entered context, with
/// authorization disabled as Java's finds. Nothing happens when search is not installed. A failure is logged, as Java
/// does, and does not stop the start.
pub fn index_feeds_on_start_empty() {
    let Ok(search) = current() else {
        return;
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let outcome = (|| -> Result<(), Error> {
        let entity = search.entity();
        let feeds = entity
            .find("moqui.entity.feed.DataFeed")?
            .eq("indexOnStartEmpty", Value::string("Y"))
            .list()?;
        for feed in feeds.values() {
            let Some(feed_id) = feed.get("dataFeedId").map(moqui_lib::object::to_plain_string) else {
                continue;
            };
            let details = entity
                .find("moqui.entity.feed.DataFeedDocumentDetail")?
                .eq("dataFeedId", Value::string(&feed_id))
                .list()?;
            let mut missing = Vec::new();
            for detail in details.values() {
                let Some(document_id) = detail.get("dataDocumentId").map(moqui_lib::object::to_plain_string) else {
                    continue;
                };
                if !search.backend.index_exists(&*search.mapping(&document_id)?)? {
                    missing.push(document_id);
                }
            }
            if !missing.is_empty() {
                let mut parameters = std::collections::BTreeMap::new();
                parameters.insert("dataFeedId".to_string(), Value::string(&feed_id));
                let job_run_id = crate::service::run_job_now("IndexDataFeedDocuments", &parameters)?;
                tracing::info!(
                    "Found index does not exist for DataFeed {feed_id} ({}), started job {job_run_id} to index",
                    missing.join(", ")
                );
            }
        }
        Ok(())
    })();
    if let Err(err) = outcome {
        tracing::error!("Error checking or indexing for all DataFeed with indexOnStartEmpty=Y: {err}");
    }
}

/// A search index is no part of the database's transaction, nor of a sim's copy: it is not written from what only reads.
fn not_fenced() -> Result<(), Error> {
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, "the search index")?;
    Ok(())
}

#[cfg(test)]
mod tests;
