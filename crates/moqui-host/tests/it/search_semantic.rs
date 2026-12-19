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

//! Semantic storage and retrieval of the search store on Postgres with `pgvector`. The first test runs on embedded
//! Postgres, which has pgvector built in (`scripts/pg-payload.sh pgvector`); a build made without it
//! (`MOQUI_PGVECTOR=0`) checks its absence. The second runs the same checks on a server Postgres and is ignored unless
//! `PGVECTOR_URL` names one (`postgresql://host:port/database`, with `PGVECTOR_USER` and `PGVECTOR_PASSWORD`;
//! `?sslmode=disable` for a local server). The embedder is the development hash embedder, so these check storage,
//! the stale guard, the worker's queries and their indexes, the nearest-neighbor search and its filter, and what a
//! changed vector setup does to a table that has documents; they do not check meaning.

#![cfg(feature = "postgres")]

use std::sync::Arc;
use std::time::Duration;

use moqui_core::entity::document::Document;
use moqui_core::search::mapping::{DisplayFields, DocumentMapping, FieldKind, FieldMapping, ObjectMapping};
use moqui_core::search::postgres::PostgresBackend;
use moqui_core::search::semantic::{Embedder, HashEmbedder, SemanticConf};
use moqui_core::search::{Capability, Query, SearchBackend};
use moqui_core::transaction::{PoolConfig, TransactionAttribute, TransactionManager};
use moqui_lib::object::{to_plain_string, Value};

fn pool() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: 4,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    }
}

#[cfg(all(unix, feature = "embedded-postgres"))]
#[test]
fn embeddings_are_stored_guarded_and_searched_on_embedded_postgres() {
    use moqui_core::driver::DbDriver;
    use moqui_host::db::embedded::EmbeddedCluster;

    let _shared = crate::common::shared();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let cluster_dir =
        std::path::PathBuf::from("/tmp").join(format!("moqui-pg-semantic-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&cluster_dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&cluster_dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let tx = TransactionManager::new(driver, pool()).unwrap();
    let available = column(
        &tx,
        "SELECT default_version FROM pg_available_extensions WHERE name = 'vector'",
        &[],
    );
    println!("embedded PostgreSQL offers pgvector {available:?}");
    if let Some((_, version)) = moqui_host::db::embedded::pgvector() {
        assert_eq!(available, [version]);
        let installed = checks(&tx, "search_semantic");
        assert_eq!(
            format!("{}.{}.{}", installed.0, installed.1, installed.2),
            version,
            "the database has the pgvector this build carries"
        );
    } else {
        assert!(available.is_empty(), "a fresh install without the extension");
    }
    drop(tx);
    drop(cluster);
    let _ = std::fs::remove_dir_all(&cluster_dir);
}

#[test]
#[ignore = "needs pgvector: PGVECTOR_URL=postgresql://127.0.0.1:5432/db?sslmode=disable cargo test -p moqui-host --test it -- search_semantic --ignored"]
fn embeddings_are_stored_guarded_and_searched() {
    let url = std::env::var("PGVECTOR_URL").expect("set PGVECTOR_URL");
    let parsed = moqui_core::search::conf::parse_postgres_url(&url).unwrap();
    let user = std::env::var("PGVECTOR_USER").unwrap_or_else(|_| "postgres".into());
    let password = std::env::var("PGVECTOR_PASSWORD").ok();
    let driver = moqui_host::db::entity_db::postgres_server_driver(
        &user,
        password.as_deref(),
        &parsed.database,
        &parsed.host,
        parsed.port,
        parsed
            .tls
            .then(|| moqui_host::db::pg_tls::TlsOptions::new(parsed.tls_verify, &parsed.tls_root_cert))
            .as_ref(),
    )
    .unwrap();
    let tx = TransactionManager::new(Arc::new(driver), pool()).unwrap();
    checks(&tx, &format!("search_semantic_{}", std::process::id()));
}

/// The first column of each row of a statement.
fn column(tx: &TransactionManager, sql: &str, params: &[Value]) -> Vec<String> {
    tx.run(TransactionAttribute::UseOrBegin, None, || {
        tx.with_connection(|connection| connection.query(sql, params))
    })
    .unwrap()
    .iter()
    .map(|row| {
        row.columns
            .first()
            .map(|(_, value)| to_plain_string(value))
            .unwrap_or_default()
    })
    .collect()
}

fn mapping(id: &str, physical: &str) -> DocumentMapping {
    let mut root = ObjectMapping::default();
    for (name, kind) in [
        ("itemId", FieldKind::Keyword),
        ("group", FieldKind::Keyword),
        ("title", FieldKind::Text),
    ] {
        root.fields.insert(name.into(), FieldMapping { kind, sortable: false });
    }
    let mut display = DisplayFields::default();
    display.roles.insert("title".into(), "title".into());
    DocumentMapping {
        document_id: id.into(),
        index_name: None,
        physical_name: physical.into(),
        root,
        manual_mapping_service: None,
        display,
    }
}

fn item(id: &str, group: &str, title: &str) -> (String, Document) {
    let mut body = Document::default();
    body.insert("itemId".into(), Value::string(id));
    body.insert("group".into(), Value::string(group));
    body.insert("title".into(), Value::string(title));
    (id.to_string(), body)
}

/// The embedding worker's round by hand: read what waits under `stamp`, embed, store. How many it stored.
fn embed_all(backend: &PostgresBackend, mapping: &DocumentMapping, embedder: &HashEmbedder, stamp: &str) -> usize {
    let pending = backend.pending_embeddings(mapping, stamp, 1000).unwrap();
    let texts: Vec<String> = pending
        .iter()
        .map(|item| moqui_core::search::semantic::embedding_text(mapping, &item.body, 2000))
        .collect();
    let vectors = embedder.embed(&texts).unwrap();
    for (item, vector) in pending.iter().zip(vectors) {
        assert!(backend
            .store_embedding(mapping, &item.id, &item.seen, stamp, &vector)
            .unwrap());
    }
    pending.len()
}

/// Every check, in the schema `schema` of the database `tx` reaches; the pgvector version found there.
#[allow(clippy::too_many_lines)]
fn checks(tx: &TransactionManager, schema: &str) -> (u32, u32, u32) {
    let open = |dimensions: Option<usize>, representation: &str| -> PostgresBackend {
        let backend = PostgresBackend::open(tx.clone(), Some(schema)).unwrap();
        match dimensions {
            None => backend,
            Some(dimensions) => backend
                .with_semantic(&SemanticConf {
                    enabled: true,
                    dimensions,
                    representation: representation.into(),
                    ..SemanticConf::default()
                })
                .unwrap(),
        }
    };
    let table = |mapping: &DocumentMapping| format!("\"{schema}\".\"{}\"", mapping.physical_name);
    let column_type = |mapping: &DocumentMapping| {
        column(
            tx,
            "SELECT format_type(a.atttypid, a.atttypmod) FROM pg_attribute a \
             WHERE a.attrelid = to_regclass(?) AND a.attname = 'embedding' AND NOT a.attisdropped",
            &[Value::string(table(mapping))],
        )
    };
    let indexes = |mapping: &DocumentMapping| {
        column(
            tx,
            "SELECT indexname FROM pg_indexes WHERE schemaname = ? AND tablename = ? AND indexname LIKE 'emb\\_%' \
             ORDER BY indexname",
            &[Value::string(schema), Value::string(&mapping.physical_name)],
        )
    };
    let kinds = |names: &[String]| -> Vec<String> {
        names
            .iter()
            .map(|name| name.split('_').nth(1).unwrap_or_default().to_string())
            .collect()
    };

    let backend = open(Some(64), "halfvec");
    assert!(
        backend.capabilities().contains(&Capability::Semantic),
        "pgvector is installed"
    );
    let version = backend.vector_version().expect("the version of the installed pgvector");
    assert!(version >= (0, 7, 0), "halfvec needs pgvector 0.7: {version:?}");
    let embedder = HashEmbedder::new(64);
    let stamp = embedder.model();

    let items = mapping("TestSemanticItem", "test_semantic_item");
    backend.ensure_index(&items).unwrap();
    assert_eq!(column_type(&items), ["halfvec(64)"]);
    assert_eq!(kinds(&indexes(&items)), ["hnsw", "model", "wait"]);
    backend
        .index_documents(
            &items,
            &[
                item("A", "x", "water pump"),
                item("B", "x", "garden hose"),
                item("C", "y", "water heater"),
            ],
        )
        .unwrap();

    // The worker: every document waits, then none.
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 3);
    assert_eq!(embed_all(&backend, &items, &embedder, stamp), 3);
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 0);
    assert!(backend.pending_embeddings(&items, stamp, 100).unwrap().is_empty());

    // Nearest neighbors, and the filter.
    let mappings = vec![Arc::new(items.clone())];
    let vector = embedder.embed(&["water pump".to_string()]).unwrap().remove(0);
    let hits = backend.semantic_search(&mappings, &vector, stamp, None, 2).unwrap();
    assert_eq!(hits[0].id, "A");
    assert_eq!(hits.len(), 2);
    let filter = Query::eq("itemId", Value::string("C"));
    let hits = backend
        .semantic_search(&mappings, &vector, stamp, Some(&filter), 10)
        .unwrap();
    assert_eq!(hits.iter().map(|hit| hit.id.as_str()).collect::<Vec<_>>(), vec!["C"]);
    // Vectors of another stamp (another model, prefix or text limit) are not compared with.
    assert!(backend
        .semantic_search(&mappings, &vector, "another-model", None, 10)
        .unwrap()
        .is_empty());

    // Under another stamp every document waits again, by the second of the worker's two queries.
    assert_eq!(backend.embedding_backlog(&items, "another-model").unwrap(), 3);
    assert_eq!(
        backend.pending_embeddings(&items, "another-model", 2).unwrap().len(),
        2,
        "the limit holds across both queries"
    );

    // The stale guard: a body indexed again after the worker read it keeps the worker's vector out.
    let stale = backend
        .pending_embeddings(&items, "another-model", 1)
        .unwrap()
        .remove(0);
    std::thread::sleep(Duration::from_millis(5));
    backend
        .index_documents(&items, &[item(&stale.id, "x", "changed title")])
        .unwrap();
    assert!(!backend
        .store_embedding(&items, &stale.id, &stale.seen, "another-model", &vector)
        .unwrap());
    // The re-indexed document waits again for the current stamp; one the model failed on does not, until it changes.
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 1);
    let waiting = backend.pending_embeddings(&items, stamp, 10).unwrap().remove(0);
    assert!(backend
        .mark_embedding_failed(&items, &waiting.id, &waiting.seen, stamp)
        .unwrap());
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 0);
    std::thread::sleep(Duration::from_millis(5));
    backend
        .index_documents(&items, &[item(&waiting.id, "x", "changed again")])
        .unwrap();
    assert_eq!(embed_all(&backend, &items, &embedder, stamp), 1);

    // More hits than the index looks at by default (40), and a filter that keeps one document in ten: the search
    // still answers its full count.
    let many = mapping("TestSemanticMany", "test_semantic_many");
    backend.ensure_index(&many).unwrap();
    let documents: Vec<(String, Document)> = (0..600)
        .map(|n| {
            item(
                &format!("M{n:04}"),
                &format!("g{}", n % 10),
                &format!("part number {n} of the water pump series {}", n % 7),
            )
        })
        .collect();
    backend.index_documents(&many, &documents).unwrap();
    assert_eq!(embed_all(&backend, &many, &embedder, stamp), 600);
    let many_mappings = vec![Arc::new(many.clone())];
    let hits = backend
        .semantic_search(&many_mappings, &vector, stamp, None, 150)
        .unwrap();
    assert_eq!(hits.len(), 150);
    assert!(
        hits.windows(2).all(|pair| pair[0].score >= pair[1].score),
        "closest first"
    );
    let group = Query::eq("group", Value::string("g3"));
    let hits = backend
        .semantic_search(&many_mappings, &vector, stamp, Some(&group), 50)
        .unwrap();
    assert_eq!(hits.len(), 50, "a filtered search finds its full count");
    backend.drop_index(&many).unwrap();
    drop(backend);

    // Another vector size: the documents stay, the column changes, and every document waits for its new vector.
    let backend = open(Some(32), "halfvec");
    assert!(backend.index_exists(&items).unwrap());
    assert!(
        backend.get_document(&items, "A").unwrap().is_some(),
        "documents are kept"
    );
    assert_eq!(column_type(&items), ["halfvec(32)"]);
    assert_eq!(kinds(&indexes(&items)), ["hnsw", "model", "wait"]);
    let small = HashEmbedder::new(32);
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 3);
    assert_eq!(embed_all(&backend, &items, &small, stamp), 3);
    drop(backend);

    // Semantic search off: the table and its vectors stay as they are, and a document written meanwhile waits when
    // it is on again; the others keep their vectors.
    let backend = open(None, "halfvec");
    assert!(!backend.capabilities().contains(&Capability::Semantic));
    backend.ensure_index(&items).unwrap();
    assert_eq!(column_type(&items), ["halfvec(32)"]);
    std::thread::sleep(Duration::from_millis(5));
    backend
        .index_documents(&items, &[item("B", "x", "garden hose, 20 m")])
        .unwrap();
    drop(backend);
    let backend = open(Some(32), "halfvec");
    assert!(backend.index_exists(&items).unwrap());
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 1);
    assert_eq!(embed_all(&backend, &items, &small, stamp), 1);

    // A table registered before the vector setup was kept apart from the rest of its signature: it is as it should
    // be, and gets the worker's two indexes it did not have.
    let legacy = backend.legacy_signature(&items).unwrap();
    for name in indexes(&items) {
        if !name.starts_with("emb_hnsw_") {
            column(tx, &format!("DROP INDEX \"{schema}\".\"{name}\""), &[]);
        }
    }
    column(
        tx,
        &format!("UPDATE \"{schema}\".document_index SET signature = ? WHERE document_id = ?"),
        &[Value::string(&legacy), Value::string(&items.document_id)],
    );
    drop(backend);
    let backend = open(Some(32), "halfvec");
    assert!(backend.index_exists(&items).unwrap());
    assert_eq!(kinds(&indexes(&items)), ["hnsw", "model", "wait"]);
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 0, "vectors are kept");
    assert_ne!(
        column(
            tx,
            &format!("SELECT signature FROM \"{schema}\".document_index WHERE document_id = ?"),
            &[Value::string(&items.document_id)],
        ),
        std::slice::from_ref(&legacy)
    );
    drop(backend);

    // Upgrade directly from the legacy signature to a different representation, with no intervening write.
    column(
        tx,
        &format!("UPDATE \"{schema}\".document_index SET signature = ? WHERE document_id = ?"),
        &[Value::string(&legacy), Value::string(&items.document_id)],
    );
    let backend = open(Some(32), "vector");
    assert!(backend.index_exists(&items).unwrap());
    assert!(backend.get_document(&items, "A").unwrap().is_some());
    assert_eq!(column_type(&items), ["vector(32)"]);
    assert_eq!(backend.embedding_backlog(&items, stamp).unwrap(), 3);
    assert_eq!(embed_all(&backend, &items, &small, stamp), 3);
    let vector = small.embed(&["water heater".to_string()]).unwrap().remove(0);
    let hits = backend.semantic_search(&mappings, &vector, stamp, None, 1).unwrap();
    assert_eq!(hits[0].id, "C");

    // A dataset that changed ordinary fields still reports its existing index as built.
    // Checking it must neither clear the old rows nor register the new shape as up to date.
    let mut changed = items.clone();
    changed.root.fields.insert(
        "extra".into(),
        FieldMapping {
            kind: FieldKind::Keyword,
            sortable: false,
        },
    );
    assert!(backend.index_exists(&changed).unwrap());
    assert!(backend.get_document(&items, "A").unwrap().is_some());
    backend.ensure_index(&changed).unwrap();
    assert!(backend.get_document(&changed, "A").unwrap().is_none());
    backend.drop_index(&items).unwrap();
    version
}
