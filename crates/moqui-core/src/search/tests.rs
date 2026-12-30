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

use super::*;

#[test]
fn document_type_buckets_work_beside_metrics_and_inside_other_buckets() {
    let source = serde_json::json!({"total":{"sum":{"field":"amount"}},"region":{"terms":{"field":"region"},"aggs":{"types":{"terms":{"field":"_document"},"aggs":{"amount":{"sum":{"field":"amount"}}}}}}});
    let aggs = Agg::map_from_value(&moqui_lib::json::from_json(&source)).unwrap();
    let compiled = compile_document_terms(&aggs);
    assert!(matches!(
        compiled["region"].sub_aggs().unwrap()["types"],
        Agg::Filter { .. }
    ));
    let response = serde_json::json!({"total":10,"region":{"buckets":[{"key":"A","doc_count":2,"types":{"doc_count":2,"amount":10}}]}});
    let Value::Map(mut response) = moqui_lib::json::from_json(&response) else {
        panic!("map")
    };
    restore_document_terms(&aggs, &mut response, "ReportParty");
    let response = moqui_lib::json::to_json(&Value::Map(response));
    let bucket = &response["region"]["buckets"][0]["types"]["buckets"][0];
    assert_eq!(bucket["key"], "ReportParty");
    assert_eq!(bucket["doc_count"], 2);
    assert_eq!(bucket["amount"], 10);
    assert_eq!(response["total"], 10);
}

#[test]
fn sort_fields_parse_signs() {
    assert_eq!(
        SortField::parse("-userAccounts.username.keyword"),
        Some(SortField {
            field: "userAccounts.username.keyword".into(),
            descending: true
        })
    );
    assert_eq!(SortField::parse("+pseudoId").map(|sort| sort.descending), Some(false));
    assert_eq!(SortField::parse("  "), None);
}

#[test]
fn empty_results_have_zero_metrics_and_no_buckets() {
    let aggs = Agg::map_from_value(&moqui_lib::json::from_json(
        &serde_json::from_str(
            r#"{"total":{"sum":{"field":"x"}},"P":{"filter":{"term":{"t":"A"}},"aggs":{"n":{"cardinality":{"field":"o"}}}},
                    "D":{"date_histogram":{"field":"d","unit":"day"}}}"#,
        )
        .unwrap(),
    ))
    .unwrap();
    let empty = agg_empty_results(&aggs);
    assert!(matches!(empty["total"], Value::Decimal(_)));
    let Value::Map(filter) = &empty["P"] else { panic!() };
    assert_eq!(filter.keys().next().map(String::as_str), Some("doc_count"));
    assert_eq!(filter["n"], Value::I64(0));
}

/// A semantic store holding the given pending bodies, recording what is stored and marked.
struct EmbedStore {
    pending: Vec<&'static str>,
    stored: Mutex<Vec<String>>,
    failed: Mutex<Vec<String>>,
    /// The stamp each call was made with: `search`, `pending`, `backlog`, `store` or `failed`, a colon, the stamp.
    stamps: Mutex<Vec<String>>,
    /// The queries and filters of each search, aggregation and delete.
    queries: Mutex<Vec<Query>>,
}

impl SearchBackend for EmbedStore {
    fn name(&self) -> &'static str {
        "embed-test"
    }
    fn capabilities(&self) -> Vec<Capability> {
        vec![Capability::Semantic, Capability::Hybrid]
    }
    fn semantic_search(
        &self,
        _mappings: &[Arc<DocumentMapping>],
        _vector: &[f32],
        model: &str,
        _filter: Option<&Query>,
        _limit: usize,
    ) -> Result<Vec<SearchHit>, Error> {
        lock(&self.stamps).push(format!("search:{model}"));
        Ok(Vec::new())
    }
    fn ensure_index(&self, _mapping: &DocumentMapping) -> Result<(), Error> {
        Ok(())
    }
    fn index_exists(&self, _mapping: &DocumentMapping) -> Result<bool, Error> {
        Ok(true)
    }
    fn index_documents(&self, _mapping: &DocumentMapping, _documents: &[(String, Document)]) -> Result<usize, Error> {
        Ok(0)
    }
    fn delete_document(&self, _mapping: &DocumentMapping, _id: &str) -> Result<bool, Error> {
        Ok(false)
    }
    fn delete_matching(&self, _mapping: &DocumentMapping, filter: &Query) -> Result<u64, Error> {
        lock(&self.queries).push(filter.clone());
        Ok(0)
    }
    fn get_document(&self, _mapping: &DocumentMapping, _id: &str) -> Result<Option<Document>, Error> {
        Ok(None)
    }
    fn search(&self, _mappings: &[Arc<DocumentMapping>], request: &SearchRequest) -> Result<SearchPage, Error> {
        lock(&self.queries).push(request.query.clone());
        lock(&self.queries).extend(request.filter.clone());
        Ok(SearchPage::default())
    }
    fn aggregate(
        &self,
        _mapping: &DocumentMapping,
        filter: &Query,
        aggs: &IndexMap<String, Agg>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        lock(&self.queries).push(filter.clone());
        for agg in aggs.values().filter_map(Agg::sub_aggs).flat_map(IndexMap::values) {
            if let Agg::NamedFilters { filters, .. } = agg {
                lock(&self.queries).extend(filters.values().cloned());
            }
        }
        Ok(IndexMap::default())
    }
    fn drop_index(&self, _mapping: &DocumentMapping) -> Result<(), Error> {
        Ok(())
    }
    fn pending_embeddings(
        &self,
        _mapping: &DocumentMapping,
        model: &str,
        _limit: usize,
    ) -> Result<Vec<semantic::PendingEmbedding>, Error> {
        lock(&self.stamps).push(format!("pending:{model}"));
        Ok(self
            .pending
            .iter()
            .map(|text| semantic::PendingEmbedding {
                id: (*text).to_string(),
                seen: "t1".to_string(),
                body: Document::from_iter([("message".to_string(), Value::string(*text))]),
            })
            .collect())
    }
    fn store_embedding(
        &self,
        _mapping: &DocumentMapping,
        id: &str,
        _seen: &str,
        model: &str,
        _vector: &[f32],
    ) -> Result<bool, Error> {
        lock(&self.stored).push(id.to_string());
        lock(&self.stamps).push(format!("store:{model}"));
        Ok(true)
    }
    fn embedding_backlog(&self, _mapping: &DocumentMapping, model: &str) -> Result<u64, Error> {
        lock(&self.stamps).push(format!("backlog:{model}"));
        Ok(self.pending.len() as u64)
    }
    fn mark_embedding_failed(
        &self,
        _mapping: &DocumentMapping,
        id: &str,
        _seen: &str,
        model: &str,
    ) -> Result<bool, Error> {
        lock(&self.failed).push(id.to_string());
        lock(&self.stamps).push(format!("failed:{model}"));
        Ok(true)
    }
}

/// Fails a batch with `poison` in it, and gives `nan` and `short` bad vectors.
struct PickyModel;

impl semantic::Embedder for PickyModel {
    fn is_local(&self) -> bool {
        true
    }
    fn model(&self) -> &str {
        "picky"
    }
    fn dimensions(&self) -> usize {
        2
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        if texts.iter().any(|text| text.contains("poison")) {
            return Err(Error::new("the model cannot read poison"));
        }
        Ok(texts
            .iter()
            .map(|text| {
                if text.starts_with("nan") {
                    vec![f32::NAN, 0.0]
                } else if text.starts_with("short") {
                    vec![1.0]
                } else {
                    vec![1.0, 0.0]
                }
            })
            .collect())
    }
}

fn embed_with(pending: Vec<&'static str>) -> (Result<usize, Error>, Vec<String>, Vec<String>) {
    let store = Arc::new(EmbedStore {
        pending,
        stored: Mutex::new(Vec::new()),
        failed: Mutex::new(Vec::new()),
        stamps: Mutex::new(Vec::new()),
        queries: Mutex::default(),
    });
    let facade = SearchFacade::new(Arc::clone(&store) as Arc<dyn SearchBackend>, crate::testing::open());
    facade.set_embedder(Some(Arc::new(PickyModel)));
    let result = facade.embed_pending(&Target::Documents(vec![telemetry::LOGS.to_string()]), 10);
    let stored = lock(&store.stored).clone();
    let failed = lock(&store.failed).clone();
    (result, stored, failed)
}

/// A data document definition written here or on a cluster peer (which counts in the same generation) makes the
/// search facade read its mappings again.
#[test]
fn a_definition_write_refreshes_the_cached_mappings() {
    let store = Arc::new(EmbedStore {
        pending: Vec::new(),
        stored: Mutex::new(Vec::new()),
        failed: Mutex::new(Vec::new()),
        stamps: Mutex::new(Vec::new()),
        queries: Mutex::default(),
    });
    let entity = crate::testing::open();
    let facade = SearchFacade::new(Arc::clone(&store) as Arc<dyn SearchBackend>, entity.clone());
    let first = facade.mapping(telemetry::LOGS).unwrap();
    assert!(Arc::ptr_eq(&first, &facade.mapping(telemetry::LOGS).unwrap()));
    let mut document = entity.make_value("moqui.entity.document.DataDocument").unwrap();
    document.set("dataDocumentId", Value::string("REFRESHED"));
    document.set("primaryEntityName", Value::string("moqui.basic.Enumeration"));
    document.create(&entity).unwrap();
    assert!(!Arc::ptr_eq(&first, &facade.mapping(telemetry::LOGS).unwrap()));
}

/// A query string (`{lucene: text}`) is read before the store gets it, in a query, in a filter and in the filters inside
/// an aggregation, so that it means the same on every store and is held to the clauses of a query string.
#[test]
fn a_query_string_is_read_wherever_a_query_is_taken() {
    let store = Arc::new(EmbedStore {
        pending: Vec::new(),
        stored: Mutex::default(),
        failed: Mutex::default(),
        stamps: Mutex::default(),
        queries: Mutex::default(),
    });
    let facade = SearchFacade::new(Arc::clone(&store) as Arc<dyn SearchBackend>, crate::testing::open());
    let target = Target::Documents(vec![telemetry::LOGS.to_string()]);
    let text = |text: &str| Query::Lucene(text.to_string());
    let mut request = SearchRequest::new(text("severity:ERROR"));
    request.filter = Some(text("severity:ERROR"));
    facade.search(&target, &request).unwrap();
    let aggs = Agg::map_from_value(&moqui_lib::json::from_json(&serde_json::json!({
        "service": {"terms": {"field": "source.id"}, "aggs": {
            "errors": {"filters": {"filters": {"bad": {"lucene": "severity:ERROR"}}}}
        }}
    })))
    .unwrap();
    facade.aggregate(&target, &text("severity:ERROR"), &aggs).unwrap();
    facade.delete_matching(&target, &text("severity:ERROR")).unwrap();
    let budget = std::time::Duration::from_secs(5);
    facade
        .delete_matching_in_batches(&target, &text("severity:ERROR"), 10, budget)
        .unwrap();
    let read = parse::parse_query_string("severity:ERROR").unwrap();
    assert_eq!(*lock(&store.queries), vec![read; 6]);
    assert!(
        facade.delete_matching(&target, &text("severity:(")).is_err(),
        "one that cannot be read deletes nothing"
    );
    assert_eq!(lock(&store.queries).len(), 6);
}

#[test]
fn a_document_the_model_fails_on_is_marked_and_the_rest_embed() {
    let (result, stored, failed) = embed_with(vec!["first", "poison", "nan", "short", "last"]);
    assert_eq!(result.unwrap(), 2);
    assert_eq!(stored, ["first", "last"]);
    assert_eq!(failed, ["poison", "nan", "short"]);

    // A model that fails on everything is the model's error, and nothing is marked.
    let (result, stored, failed) = embed_with(vec!["poison one", "poison two"]);
    assert!(result.unwrap_err().message().contains("cannot read poison"));
    assert!(stored.is_empty() && failed.is_empty());
}

/// Records each text it is given, by the call it came in.
#[derive(Default)]
struct KindModel {
    seen: Mutex<Vec<String>>,
}

impl KindModel {
    fn note(&self, call: &str, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        let mut seen = lock(&self.seen);
        Ok(texts
            .iter()
            .map(|text| {
                seen.push(format!("{call}:{text}"));
                vec![1.0, 0.0]
            })
            .collect())
    }
}

impl semantic::Embedder for KindModel {
    fn is_local(&self) -> bool {
        true
    }
    fn model(&self) -> &str {
        "kind"
    }
    fn dimensions(&self) -> usize {
        2
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.note("embed", texts)
    }
    fn embed_for_site_index(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.note("index", texts)
    }
    fn embed_quick(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.note("quick", texts)
    }
    fn embed_query(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.note("query", texts)
    }
}

/// [`KindModel`], outside this server.
struct AwayModel(KindModel);

impl semantic::Embedder for AwayModel {
    fn is_local(&self) -> bool {
        false
    }
    fn model(&self) -> &str {
        "away"
    }
    fn dimensions(&self) -> usize {
        2
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.0.note("embed", texts)
    }
}

/// While there is a guarded account no document and no query goes to a model outside this server, though the conf allows one:
/// the documents wait. The conf's embedder stays installed for when it may be used, and a local one goes on.
#[test]
fn no_document_is_embedded_outside_while_an_account_is_guarded() {
    let entity = crate::testing::open();
    let store = Arc::new(EmbedStore {
        pending: vec!["a saved record"],
        stored: Mutex::new(Vec::new()),
        failed: Mutex::new(Vec::new()),
        stamps: Mutex::new(Vec::new()),
        queries: Mutex::default(),
    });
    let away = Arc::new(AwayModel(KindModel::default()));
    let facade = SearchFacade::new(Arc::clone(&store) as Arc<dyn SearchBackend>, entity.clone());
    facade.set_semantic(semantic::SemanticSettings {
        allow_remote: true,
        ..semantic::SemanticSettings::default()
    });
    facade.set_embedder(Some(Arc::clone(&away) as semantic::SharedEmbedder));
    let target = Target::Documents(vec![telemetry::LOGS.to_string()]);
    let count = || lock(&away.0.seen).len();
    assert_eq!(facade.embed_pending(&target, 10).unwrap(), 1);
    assert_eq!(count(), 1);

    let row = |name: &str, fields: &[(&str, &str)]| {
        let mut value = entity.make_value(name).unwrap();
        for (field, text) in fields {
            value.set(*field, Value::string(*text));
        }
        if name != "moqui.security.UserAccount" {
            value.set("fromDate", crate::user::stamp_value(0));
        }
        value.create(&entity).unwrap();
    };
    row("moqui.security.UserAccount", &[("userId", "sam"), ("username", "sam")]);
    row(
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "CHILDREN"),
            ("userPermissionId", crate::user::GUARDED_ACCOUNT),
        ],
    );
    row(
        "moqui.security.UserGroupMember",
        &[("userGroupId", "CHILDREN"), ("userId", "sam")],
    );
    assert!(facade.embedder().is_none());
    assert!(facade.installed_embedder().is_some());
    let _ = facade.embed_pending(&target, 10);
    assert_eq!(count(), 1, "nothing more was sent");
    assert!(lock(&store.failed).is_empty(), "nor marked failed");

    let near = Arc::new(KindModel::default());
    facade.set_embedder(Some(Arc::clone(&near) as semantic::SharedEmbedder));
    assert_eq!(facade.embed_pending(&target, 10).unwrap(), 1);
    assert_eq!(lock(&near.seen).len(), 1);
}

/// Stored vectors carry a stamp of the model and of the settings that change a document's vector, and a search
/// compares only with vectors of the same stamp. A query goes to the embedder as a query, unless the conf has a query
/// prefix: then the prefix is the model's instruction and the text goes as it is.
#[test]
fn documents_and_queries_are_embedded_under_one_stamp() {
    let store = Arc::new(EmbedStore {
        pending: vec!["a long saved record"],
        stored: Mutex::new(Vec::new()),
        failed: Mutex::new(Vec::new()),
        stamps: Mutex::new(Vec::new()),
        queries: Mutex::default(),
    });
    let model = Arc::new(KindModel::default());
    let facade = SearchFacade::new(Arc::clone(&store) as Arc<dyn SearchBackend>, crate::testing::open());
    facade.set_embedder(Some(Arc::clone(&model) as semantic::SharedEmbedder));
    let target = Target::Documents(vec![telemetry::LOGS.to_string()]);
    let search = |text: &str| {
        let mut request = SearchRequest::new(Query::MatchAll);
        request.retrieval = Retrieval::Semantic(hybrid::HybridOptions {
            text: text.to_string(),
            ..hybrid::HybridOptions::default()
        });
        facade.search(&target, &request).unwrap();
    };

    // The defaults: the stamp is the model's name, as vectors stored before the stamp had.
    assert_eq!(facade.embedding_stamp().as_deref(), Some("kind"));
    assert_eq!(
        facade.embedding_backlog(&target).unwrap(),
        [(telemetry::LOGS.to_string(), 1)]
    );
    assert_eq!(facade.embed_pending(&target, 10).unwrap(), 1);
    search("payroll");
    assert_eq!(
        std::mem::take(&mut *lock(&store.stamps)),
        ["backlog:kind", "pending:kind", "store:kind", "search:kind"]
    );
    assert_eq!(
        std::mem::take(&mut *lock(&model.seen)),
        ["index:a long saved record", "query:payroll"]
    );

    // A document prefix and a shorter limit make other vectors, so another stamp; the query prefix does not.
    facade.set_semantic(semantic::SemanticSettings {
        allow_remote: false,
        query_prefix: "Query: ".to_string(),
        document_prefix: "passage: ".to_string(),
        max_chars: 6,
    });
    let stamp = facade.embedding_stamp().unwrap();
    assert!(
        stamp.starts_with("kind#") && stamp.len() == "kind#".len() + 8,
        "{stamp}"
    );
    assert_eq!(facade.embed_pending(&target, 10).unwrap(), 1);
    search("payroll");
    assert_eq!(
        std::mem::take(&mut *lock(&store.stamps)),
        [
            format!("pending:{stamp}"),
            format!("store:{stamp}"),
            format!("search:{stamp}")
        ]
    );
    assert_eq!(
        std::mem::take(&mut *lock(&model.seen)),
        ["index:passage: a long", "quick:Query: payroll"]
    );
    facade.set_semantic(semantic::SemanticSettings {
        query_prefix: String::new(),
        ..facade.semantic_settings()
    });
    assert_eq!(facade.embedding_stamp().unwrap(), stamp);

    // One invalid document definition does not strand a healthy type behind it.
    let mixed = Target::Documents(vec!["missing-document".into(), telemetry::LOGS.into()]);
    assert_eq!(facade.embed_pending(&mixed, 10).unwrap(), 1);
    assert_eq!(facade.embedding_backlog(&mixed).unwrap(), [(telemetry::LOGS.into(), 1)]);

    // The older call sets the prefixes and leaves the limit.
    facade.set_prefixes("", "");
    assert_eq!(facade.semantic_settings().max_chars, 6);
    assert_ne!(facade.embedding_stamp().unwrap(), stamp);
}

#[test]
fn telemetry_retries_only_unacknowledged_items_with_stable_ids() {
    let documents = ["accepted", "transient", "poison"].map(|id| (id.into(), Document::default()));
    let mut calls = Vec::new();
    let mut waits = Vec::new();
    let _ = crate::telemetry::take_write_error();
    // A document that is not persisted is not logged here, one line each; the worker logs the batch once.
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let persisted = tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
        retry_telemetry_batch(
            &documents,
            |batch| {
                calls.push(batch.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>());
                Ok(batch
                    .iter()
                    .map(|(id, _)| match (id.as_str(), calls.len()) {
                        ("poison", _) => TelemetryItem::Rejected("bad record".into()),
                        ("transient", 1) => TelemetryItem::Retryable("offline".into()),
                        _ => TelemetryItem::Accepted,
                    })
                    .collect())
            },
            |delay| waits.push(delay.as_millis()),
            "otel_logs",
        )
    })
    .unwrap();
    assert_eq!(persisted, 2);
    assert_eq!(calls, vec![vec!["accepted", "transient", "poison"], vec!["transient"]]);
    assert_eq!(waits, [100]);
    assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    assert_eq!(
        crate::telemetry::take_write_error().as_deref(),
        Some("1 of 3 otel_logs documents not persisted; first: document poison: bad record")
    );
}

#[test]
fn ambiguous_telemetry_writes_are_idempotent_and_retries_are_capped() {
    let documents = [("stable-id".into(), Document::default())];
    let mut stored = std::collections::HashSet::new();
    let mut calls = 0;
    let persisted = retry_telemetry_batch(
        &documents,
        |batch| {
            calls += 1;
            stored.extend(batch.iter().map(|(id, _)| id.clone()));
            if calls < 3 {
                Err(Error::new("response lost after commit"))
            } else {
                Ok(vec![TelemetryItem::Accepted])
            }
        },
        |_| {},
        "otel_logs",
    )
    .unwrap();
    assert_eq!((persisted, stored.len(), calls), (1, 1, 3));
    calls = 0;
    let mut waits = Vec::new();
    assert_eq!(
        retry_telemetry_batch(
            &documents,
            |_| {
                calls += 1;
                Err(Error::new("offline"))
            },
            |delay| waits.push(delay.as_millis()),
            "otel_logs"
        )
        .unwrap(),
        0
    );
    assert_eq!(calls, 3);
    assert_eq!(waits, [100, 500]);
}

#[test]
fn attribute_pairs_keep_scalar_arrays_literal_dotted_keys_and_original_values() {
    let original = moqui_lib::json::from_json(
        &serde_json::json!({"tenant.id":"one","tags":["blue",2,false,null,{"nested":true}],"ignored":{"secret":"x"}}),
    );
    let mut body = Document::from_iter([("attributes".into(), original.clone())]);
    telemetry::prepare_attributes(&mut body);
    assert_eq!(body["attributes"], original);
    let Value::List(pairs) = &body[telemetry::ATTRIBUTE_VALUES] else {
        panic!()
    };
    assert_eq!(pairs.len(), 4);
    let mapping = telemetry::telemetry_mapping("otel_logs").unwrap();
    let dangerous_key = "x');DROP TABLE telemetry;--";
    let query = Query::eq(format!("attributes.{dangerous_key}"), Value::string("x' OR TRUE"));
    let sql = postgres::compile::Compiler::new(&mapping).where_sql(&query).unwrap();
    assert!(!sql.text.contains(dangerous_key));
    assert!(sql.params.contains(&Value::string(dangerous_key)));
    assert!(sql.params.contains(&Value::string("x' OR TRUE")));
    for text in [
        "attributes.tenant.id:one",
        "attributes.tags:bl*",
        "attributes.tags:*",
        "NOT attributes.tags:missing",
    ] {
        let query = parse::parse_query_string(text).unwrap();
        let sql = postgres::compile::Compiler::new(&mapping).where_sql(&query).unwrap();
        assert!(sql.text.contains("jsonb_array_elements"), "{sql:?}");
        assert!(
            sql.params
                .iter()
                .any(|value| value == &Value::string(if text.contains("tenant") { "tenant.id" } else { "tags" })),
            "{sql:?}"
        );
        // the OpenSearch backend is behind http, which the browser build leaves out
        #[cfg(feature = "http")]
        assert!(opensearch::query_json(&mapping, &query).to_string().contains("nested"));
    }
}

#[test]
fn query_suffixes_round_trip_and_preserve_group_weights_and_capabilities() {
    for text in [
        "body:timout~",
        "(body:timeout OR body:failure)^4",
        "body:timout~^2",
        "(first OR second^2)^3",
    ] {
        let query = parse::parse_query_string(text).unwrap();
        assert_eq!(Query::from_value(&query.to_value()).unwrap(), query);
        let mapping = telemetry::telemetry_mapping("otel_logs").unwrap();
        assert!(postgres::compile::Compiler::new(&mapping).where_sql(&query).is_ok());
        if text.contains('~') {
            assert!(query.capabilities().contains(&Capability::Fuzzy));
        }
        // the OpenSearch backend is behind http, which the browser build leaves out
        #[cfg(feature = "http")]
        {
            let json = opensearch::query_json(&mapping, &query).to_string();
            if text.contains('~') {
                assert!(json.contains("AUTO"));
            }
            if text.contains('^') {
                assert!(json.contains("boost"));
            }
        }
    }
}

/// Counts what it is asked for the caller and for the index, and refuses the caller's when `held`, as the LLM embedder
/// does for a run that keeps to local models.
#[derive(Default)]
struct CountingModel {
    held: bool,
    callers: std::sync::atomic::AtomicUsize,
    index: std::sync::atomic::AtomicUsize,
}

impl semantic::Embedder for CountingModel {
    fn model(&self) -> &str {
        "counting"
    }
    fn dimensions(&self) -> usize {
        2
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.callers.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.held {
            return Err(Error::new("the model is not local"));
        }
        Ok(texts.iter().map(|_| vec![1.0, 0.0]).collect())
    }
    fn embed_for_site_index(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.index.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(texts.iter().map(|_| vec![1.0, 0.0]).collect())
    }
}

/// Every text of a caller's goes by the embedder's checked call, and only pending documents by the index's. Where the
/// embedder may not have the text, a hybrid search goes by its words and the others say so.
#[test]
fn only_the_sites_index_is_embedded_without_the_callers_rule() {
    for held in [false, true] {
        let model = Arc::new(CountingModel {
            held,
            ..CountingModel::default()
        });
        let asked = || {
            let count = |of: &std::sync::atomic::AtomicUsize| of.swap(0, std::sync::atomic::Ordering::SeqCst);
            (count(&model.callers), count(&model.index))
        };
        let store = Arc::new(EmbedStore {
            pending: vec!["a saved record"],
            stored: Mutex::new(Vec::new()),
            failed: Mutex::new(Vec::new()),
            stamps: Mutex::new(Vec::new()),
            queries: Mutex::default(),
        });
        let facade = SearchFacade::new(store as Arc<dyn SearchBackend>, crate::testing::open());
        facade.set_embedder(Some(Arc::clone(&model) as semantic::SharedEmbedder));
        let target = Target::Documents(vec![telemetry::LOGS.to_string()]);
        assert_eq!(facade.embed_pending(&target, 10).unwrap(), 0);
        assert_eq!(asked(), (0, 0));
        facade.set_semantic(semantic::SemanticSettings {
            allow_remote: true,
            ..Default::default()
        });
        let by = |retrieval: fn(hybrid::HybridOptions) -> Retrieval| {
            let mut request = SearchRequest::new(Query::MatchAll);
            request.retrieval = retrieval(hybrid::HybridOptions {
                text: "payroll".to_string(),
                ..hybrid::HybridOptions::default()
            });
            facade.search(&target, &request)
        };
        assert!(by(Retrieval::Hybrid).is_ok(), "by words at least");
        assert_eq!(asked(), (1, 0));
        assert_eq!(by(Retrieval::Semantic).is_err(), held);
        assert_eq!(asked(), (1, 0));
        let ranked = facade.rank_texts("payroll", &["SECRET payroll row".to_string()], 5);
        assert_eq!(ranked.is_err(), held);
        assert_eq!(asked(), (if held { 1 } else { 2 }, 0));
        assert_eq!(facade.embed_pending(&target, 10).unwrap(), 1);
        assert_eq!(asked(), (0, 1));
    }
}

/// A store of `rows` documents that deletes at most a batch a call, recording each batch asked for.
struct BatchStore {
    rows: Mutex<u64>,
    batches: Mutex<Vec<usize>>,
}

impl SearchBackend for BatchStore {
    fn name(&self) -> &'static str {
        "batch-test"
    }
    fn capabilities(&self) -> Vec<Capability> {
        Vec::new()
    }
    fn ensure_index(&self, _mapping: &DocumentMapping) -> Result<(), Error> {
        Ok(())
    }
    fn index_exists(&self, _mapping: &DocumentMapping) -> Result<bool, Error> {
        Ok(true)
    }
    fn index_documents(&self, _mapping: &DocumentMapping, _documents: &[(String, Document)]) -> Result<usize, Error> {
        Ok(0)
    }
    fn delete_document(&self, _mapping: &DocumentMapping, _id: &str) -> Result<bool, Error> {
        Ok(false)
    }
    fn delete_matching(&self, _mapping: &DocumentMapping, _filter: &Query) -> Result<u64, Error> {
        Ok(std::mem::take(&mut *lock(&self.rows)))
    }
    fn delete_matching_limit(&self, _mapping: &DocumentMapping, _filter: &Query, limit: usize) -> Result<u64, Error> {
        lock(&self.batches).push(limit);
        let mut rows = lock(&self.rows);
        let deleted = (*rows).min(limit as u64);
        *rows -= deleted;
        Ok(deleted)
    }
    fn get_document(&self, _mapping: &DocumentMapping, _id: &str) -> Result<Option<Document>, Error> {
        Ok(None)
    }
    fn search(&self, _mappings: &[Arc<DocumentMapping>], _request: &SearchRequest) -> Result<SearchPage, Error> {
        Ok(SearchPage::default())
    }
    fn aggregate(
        &self,
        _mapping: &DocumentMapping,
        _filter: &Query,
        _aggs: &IndexMap<String, Agg>,
    ) -> Result<moqui_lib::object::ValueMap, Error> {
        Ok(IndexMap::default())
    }
    fn drop_index(&self, _mapping: &DocumentMapping) -> Result<(), Error> {
        Ok(())
    }
}

/// Retention deletes in batches until one finds fewer than a batch, and stops once its time is up.
#[test]
fn a_batched_delete_runs_until_a_short_batch_or_its_budget() {
    let delete = |rows: u64, batch: usize, budget: std::time::Duration| {
        let store = Arc::new(BatchStore {
            rows: Mutex::new(rows),
            batches: Mutex::new(Vec::new()),
        });
        let facade = SearchFacade::new(Arc::clone(&store) as Arc<dyn SearchBackend>, crate::testing::open());
        let deleted = facade
            .delete_matching_in_batches(
                &Target::Index(telemetry::SPANS.to_string()),
                &Query::all(Vec::new()),
                batch,
                budget,
            )
            .unwrap();
        let batches = lock(&store.batches).len();
        let left = *lock(&store.rows);
        (deleted, batches, left)
    };
    let hour = std::time::Duration::from_secs(3600);
    assert_eq!(delete(12, 5, hour), (12, 3, 0), "5, 5 and a short 2");
    assert_eq!(
        delete(10, 5, hour),
        (10, 3, 0),
        "5, 5 and an empty one that says none is left"
    );
    assert_eq!(
        delete(12, 5, std::time::Duration::ZERO),
        (5, 1, 7),
        "past its budget the rest wait"
    );
    assert_eq!(delete(3, 0, hour), (3, 4, 0), "a batch of at least one");
}
