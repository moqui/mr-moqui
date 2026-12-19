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

//! The embedding job and the `retrieval` option of `search#DataDocuments`, on a started server whose search store is
//! the embedded Postgres with `pgvector` and whose embedder is the development hash embedder: the seeded job row, the
//! backlog service, a run over every document type, and a search that asks for both kinds of retrieval and falls back
//! to the plain one when the request cannot use it. A build made without pgvector (`MOQUI_PGVECTOR=0`) skips it.
#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use crate::common;
use moqui_core::search;
use moqui_lib::object::{to_plain_string, Value};
use std::collections::BTreeMap;

const INDEX: &str = "embed_job";
const DOCUMENT: &str = "EmbedJobEnum";
const IDS: [&str; 4] = ["EJ_WALNUT", "EJ_OAK", "EJ_STEEL", "EJ_GLASS"];

fn call(name: &str, params: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let params = params
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    moqui_core::service::sync(name, &params).unwrap_or_else(|err| panic!("{name}: {err}"))
}

fn number(out: &BTreeMap<String, Value>, key: &str) -> i64 {
    to_plain_string(out.get(key).unwrap_or_else(|| panic!("{key} missing: {out:?}")))
        .parse()
        .unwrap_or_else(|_| panic!("{key} is not a number: {out:?}"))
}

fn found(params: &[(&str, Value)]) -> Vec<String> {
    let mut all = vec![("indexName", Value::string(INDEX))];
    all.extend(params.iter().cloned());
    let out = call("org.moqui.search.SearchServices.search#DataDocuments", &all);
    match out.get("documentList") {
        Some(Value::List(items)) => items
            .iter()
            .map(|item| match item {
                Value::Map(map) => to_plain_string(map.get("_id").expect("_id")),
                other => panic!("document: {other:?}"),
            })
            .collect(),
        other => panic!("documentList: {other:?}"),
    }
}

fn document_fixture() -> String {
    format!(
        r#"<entity-facade-xml type="seed">
      <moqui.basic.EnumerationType enumTypeId="EJ_MATERIAL" description="Embedding job rows"/>
      <moqui.basic.Enumeration enumId="EJ_WALNUT" enumTypeId="EJ_MATERIAL" enumCode="Walnut table" description="A dining table of solid walnut wood" sequenceNum="1"/>
      <moqui.basic.Enumeration enumId="EJ_OAK" enumTypeId="EJ_MATERIAL" enumCode="Oak bench" description="A garden bench of oak wood" sequenceNum="2"/>
      <moqui.basic.Enumeration enumId="EJ_STEEL" enumTypeId="EJ_MATERIAL" enumCode="Steel shelf" description="A warehouse shelf of welded steel" sequenceNum="3"/>
      <moqui.basic.Enumeration enumId="EJ_GLASS" enumTypeId="EJ_MATERIAL" enumCode="Glass lamp" description="A desk lamp with a glass shade" sequenceNum="4"/>
      <moqui.entity.document.DataDocument dataDocumentId="{DOCUMENT}" indexName="{INDEX}" primaryEntityName="moqui.basic.Enumeration" documentTitle="${{enumCode}}"/>
      <moqui.entity.document.DataDocumentField dataDocumentId="{DOCUMENT}" fieldSeqId="01" fieldPath="enumId" fieldType="keyword"/>
      <moqui.entity.document.DataDocumentField dataDocumentId="{DOCUMENT}" fieldSeqId="02" fieldPath="enumCode" fieldType="text" searchRole="title" sortable="Y"/>
      <moqui.entity.document.DataDocumentField dataDocumentId="{DOCUMENT}" fieldSeqId="03" fieldPath="enumTypeId" fieldType="keyword"/>
      <moqui.entity.document.DataDocumentField dataDocumentId="{DOCUMENT}" fieldSeqId="04" fieldPath="description" fieldType="text"/>
      <moqui.entity.document.DataDocumentField dataDocumentId="{DOCUMENT}" fieldSeqId="05" fieldPath="sequenceNum" fieldType="long"/>
      <moqui.entity.document.DataDocumentUserGroup dataDocumentId="{DOCUMENT}" userGroupId="ADMIN"/>
    </entity-facade-xml>"#
    )
}

#[test]
fn the_embedding_job_fills_vectors_and_a_search_can_ask_for_both_kinds() {
    if !crate::common::own_process() {
        return;
    }
    if moqui_host::db::embedded::pgvector().is_none() {
        eprintln!("skipped: this build has no pgvector for embedded Postgres");
        return;
    }
    moqui_host::logging::install();
    let fixture = document_fixture();
    let gate = common::start_with_conf_properties(
        "search-embed-job",
        Some(&fixture),
        r#"<search-facade><semantic enabled="true" embedder="hash" dimensions="64"/></search-facade>"#,
        &[],
    );
    let factory = gate.server.factory();
    let facade = search::installed(factory).expect("search is installed");
    assert!(
        facade.capabilities().contains(&search::Capability::Semantic),
        "the embedded search store has pgvector, so semantic search is on"
    );

    let ec = factory.new_context();
    let _entered = ec.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _setup = ec.disable_authz();
    let entity = factory.entity().unwrap();

    // The job that fills vectors is seeded, and runs the service that needs no index name.
    let job = entity
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .eq("jobName", Value::string("embed_PendingDocuments_frequent"))
        .one()
        .unwrap()
        .expect("the embedding job is seeded");
    assert_eq!(
        to_plain_string(job.get("serviceName").unwrap()),
        "org.moqui.search.SearchServices.embed#PendingDocuments"
    );
    assert_eq!(to_plain_string(job.get("paused").unwrap()), "N");

    let ids = IDS.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    let docs = moqui_core::entity::document::documents_by_ids(&entity, DOCUMENT, &ids).unwrap();
    assert_eq!(docs.len(), IDS.len());
    assert_eq!(facade.index_documents(&docs).unwrap(), IDS.len());

    // Four documents wait; the service with no index covers every document type and leaves none.
    let before = call("org.moqui.search.SearchServices.get#EmbeddingBacklog", &[]);
    assert_eq!(to_plain_string(before.get("available").unwrap()), "true", "{before:?}");
    assert!(!to_plain_string(before.get("stamp").unwrap()).is_empty(), "{before:?}");
    assert!(number(&before, "pending") >= 4, "{before:?}");
    let one = call(
        "org.moqui.search.SearchServices.get#EmbeddingBacklog",
        &[("indexName", Value::string(INDEX))],
    );
    assert_eq!(number(&one, "pending"), 4, "{one:?}");

    let run = call("org.moqui.search.SearchServices.embed#PendingDocuments", &[]);
    assert!(number(&run, "embedded") >= 4, "{run:?}");
    assert_eq!(number(&run, "pending"), 0, "{run:?}");
    let after = call(
        "org.moqui.search.SearchServices.get#EmbeddingBacklog",
        &[("indexName", Value::string(INDEX))],
    );
    assert_eq!(number(&after, "pending"), 0, "{after:?}");
    let again = call(
        "org.moqui.search.SearchServices.embed#PendingDocuments",
        &[("indexName", Value::string(INDEX))],
    );
    assert_eq!(
        number(&again, "embedded"),
        0,
        "a second run has nothing to do: {again:?}"
    );

    // The plain search is what it was: words that are all in one document.
    let lexical = found(&[("queryString", Value::string("walnut"))]);
    assert_eq!(lexical, ["EJ_WALNUT"]);

    // Asking for both kinds finds the same document first and may add near ones after it.
    let hybrid = found(&[
        ("queryString", Value::string("walnut")),
        ("retrieval", Value::string("hybrid")),
    ]);
    assert_eq!(hybrid.first().map(String::as_str), Some("EJ_WALNUT"), "{hybrid:?}");
    assert!(
        hybrid.len() > 1,
        "the nearest-neighbor branch adds documents: {hybrid:?}"
    );

    // A query in query syntax, or a requested order, falls back to the plain search and its exact answer.
    let syntax = found(&[
        ("queryString", Value::string("description:walnut")),
        ("retrieval", Value::string("hybrid")),
    ]);
    assert_eq!(syntax, ["EJ_WALNUT"]);
    for query in ["wood -oak", "wood AND walnut", "wood NOT oak", "walnut OR steel"] {
        let lexical = found(&[("queryString", Value::string(query))]);
        let hybrid = found(&[
            ("queryString", Value::string(query)),
            ("retrieval", Value::string("hybrid")),
        ]);
        assert_eq!(hybrid, lexical, "{query}");
    }
    let page = call(
        "org.moqui.search.SearchServices.search#DataDocuments",
        &[
            ("indexName", Value::string(INDEX)),
            ("queryString", Value::string("walnut")),
            ("retrieval", Value::string("hybrid")),
            ("pageIndex", Value::I64(1)),
            ("pageSize", Value::I64(1)),
        ],
    );
    assert!(number(&page, "documentListCount") > 1);
    assert_eq!(number(&page, "documentListPageRangeLow"), 2);
    assert_eq!(number(&page, "documentListPageRangeHigh"), 2);
    let ordered = found(&[
        ("queryString", Value::string("wood")),
        ("retrieval", Value::string("hybrid")),
        ("orderByFields", Value::List(vec![Value::string("sequenceNum")])),
    ]);
    assert_eq!(ordered, ["EJ_WALNUT", "EJ_OAK"]);

    // Text to search by meaning can be given apart from the query.
    let apart = found(&[
        ("queryString", Value::string("description:walnut")),
        ("retrieval", Value::string("hybrid")),
        ("retrievalText", Value::string("walnut dining table")),
    ]);
    assert_eq!(apart.first().map(String::as_str), Some("EJ_WALNUT"), "{apart:?}");
}

/// Opt-in model measurements. Each size starts a fresh helper and database.
#[cfg(feature = "ml")]
mod qwen {
    use super::*;
    use crate::vector_field::{embed, near, COMPONENT, DATA, ENTITIES, SERVICES};
    use moqui_core::entity::vector_field::{NearestInput, NearestQuery, VectorInput};
    use std::time::Instant;

    #[test]
    #[ignore = "needs local Qwen3 embedding weights, ML helper and pgvector"]
    fn qwen_search_1024() {
        measure(1024);
    }
    #[test]
    #[ignore = "needs local Qwen3 embedding weights, ML helper and pgvector"]
    fn qwen_search_512() {
        measure(512);
    }
    #[test]
    #[ignore = "needs local Qwen3 embedding weights, ML helper and pgvector"]
    fn qwen_search_256() {
        measure(256);
    }

    fn measure(dim: usize) {
        if !common::own_process() {
            return;
        }
        let helper = moqui_llm::local::remote::built_helper().expect("build moqui-ml-helper");
        let models = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/models")
            .canonicalize()
            .unwrap();
        let files = [
            ("components/addon/vector-test/component.xml", COMPONENT),
            ("components/addon/vector-test/entity/VectorTestEntities.xml", ENTITIES),
            ("components/addon/vector-test/service/vectest/VecServices.xml", SERVICES),
        ];
        let conf = format!(
            r#"
            <llm-facade enabled="true"><model id="localVector" endpoint="local" name="qwen3-embedding-0.6b"/>
                <bind feature="embed" model="localVector"/></llm-facade>
            <search-facade><semantic enabled="true" embedder="llm" dimensions="{dim}" shorten="{shorten}"/></search-facade>
            <entity-facade>
                <embedding-profile name="default" dimensions="{dim}"/>
                <embedding-profile name="small" dimensions="{dim}"/>
            </entity-facade>"#,
            shorten = dim < 1024
        );
        let fixture = document_fixture().replace("</entity-facade-xml>", DATA.split_once('>').unwrap().1);
        let gate = common::start_with_conf_files(
            &format!("qwen-{dim}"),
            Some(&fixture),
            &conf,
            &[
                ("moqui_conf__ml__models_location", models.to_str().unwrap()),
                ("moqui_conf__ml__helper", helper.to_str().unwrap()),
            ],
            &files,
        );
        let factory = gate.server.factory();
        let ec = factory.new_context();
        let _entered = ec.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let _setup = ec.disable_authz();
        let entity = factory.entity().unwrap();
        let facade = search::installed(factory).unwrap();
        let model = facade.embedder().expect("local model");
        assert!(model.is_local());
        let stamp = facade.embedding_stamp().unwrap();
        assert!(stamp.contains("qwen3-embedding-0.6b"), "{stamp}");
        let text = ["A seat for the backyard".to_owned()];
        let document = model.embed(&text).unwrap().remove(0);
        let query = model.embed_query(&text).unwrap().remove(0);
        assert_eq!(document.len(), dim);
        assert_eq!(query.len(), dim);
        assert_ne!(document, query);
        let status = moqui_llm::local::engine::active()
            .unwrap()
            .engine()
            .status()
            .expect("ML helper status");
        println!("QWEN loaded={:?}", status.loaded);
        assert!(status.loaded.iter().any(|m| m.id == "qwen3-embedding-0.6b"));
        let ids = IDS.map(str::to_owned);
        let docs = moqui_core::entity::document::documents_by_ids(&entity, DOCUMENT, &ids).unwrap();
        assert_eq!(facade.index_documents(&docs).unwrap(), IDS.len());
        let target = search::Target::Documents(vec![DOCUMENT.into()]);
        let start = Instant::now();
        let n = facade.embed_pending(&target, 10).unwrap();
        println!("QWEN dim={dim} stamp={stamp} documents={n} fill={:?}", start.elapsed());
        assert_eq!(n, 4);
        assert!(facade.embedding_backlog(&target).unwrap().is_empty());
        let start = Instant::now();
        let filled = embed();
        println!("QWEN entities={filled:?} fill={:?}", start.elapsed());
        assert_eq!(number(&filled, "embedded"), 4);
        assert_eq!(number(&filled, "pending"), 0);
        let mut correct = 0;
        for (words, id) in [
            ("seating for the backyard", "OAK"),
            ("lighting for my study", "GLASS"),
            ("industrial storage rack", "STEEL"),
            ("walnut", "WALNUT"),
        ] {
            let lexical = found(&[("queryString", Value::string(words))]);
            let start = Instant::now();
            let hybrid = found(&[
                ("queryString", Value::string(words)),
                ("retrieval", Value::string("hybrid")),
            ]);
            let elapsed = start.elapsed();
            let nearest = near(&entity, words).0;
            println!("QWEN {words:?} expected={id} lexical={lexical:?} hybrid={hybrid:?} latency={elapsed:?} nearest={nearest:?}");
            if hybrid.first() == Some(&format!("EJ_{id}")) {
                correct += 1;
            }
            assert!(hybrid.contains(&format!("EJ_{id}")));
            assert_eq!(nearest.len(), 4);
        }
        assert!(correct >= 2);
        let note = "vectest.VecNote";
        let query = NearestQuery {
            field: "custom".into(),
            input: NearestInput::Vector(document.clone()),
            limit: Some(1),
            min_score: None,
        };
        assert!(entity
            .set_vector(
                note,
                &[("noteId".into(), Value::string("OAK"))],
                "custom",
                &VectorInput::Vector(document)
            )
            .unwrap());
        let (rows, scores) = entity
            .find(note)
            .unwrap()
            .eq("kind", Value::string("wood"))
            .nearest(query)
            .nearest_list()
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(scores[0] > 0.999);

        // A stopped helper must leave the work retryable and ordinary writes usable.
        moqui_llm::local::engine::stop();
        let update = |title| {
            let mut row = entity.make_value(note).unwrap();
            row.set("noteId", Value::string("OAK"));
            row.set("title", Value::string(title));
            row.update(&entity).unwrap();
        };
        update("A new title after shutdown");
        let result = entity.embed_pending_vectors(note, "embedding", 10);
        println!("QWEN stopped helper fill={result:?}");
        assert!(result.is_err() || result.unwrap().failed > 0);
        update("A normal write after a failed fill");
        assert!(entity.vector_backlog(note, "embedding").unwrap() > 0);
        // Use an uncached query. A cached query vector remains useful during a model outage.
        assert_eq!(
            found(&[
                ("queryString", Value::string("warehouse")),
                ("retrieval", Value::string("hybrid"))
            ]),
            ["EJ_STEEL"]
        );
    }
}
