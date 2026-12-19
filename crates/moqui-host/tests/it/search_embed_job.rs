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
    let fixture = format!(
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
    );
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
