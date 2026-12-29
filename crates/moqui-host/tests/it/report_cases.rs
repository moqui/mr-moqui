//! The cases business dataset on a real seeded PostgreSQL server (docs/tools/Monitoring.md, Cases): its steward's
//! index#BusinessDataset reads the statusId audit rows of the configured case entity alone, each with its activity,
//! wait, flow check, loop and the actor's group (never the user), and a query of it shows the groups of the changes of 5
//! or more people and suppresses the smaller ones.
#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]
use crate::common;
use moqui_core::search::{Query, SearchRequest, Target};
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

const MINUTE: i64 = 60_000;

/// Six people, one for each case.
fn people() -> String {
    let rows: String = (1..=6)
        .map(|at| {
            format!(
                r#"<moqui.security.UserAccount userId="CASE_USER_{at}" username="case.user.{at}" disabled="N"/>
                <moqui.security.UserGroupMember userId="CASE_USER_{at}" userGroupId="ADMIN" fromDate="0"/>"#
            )
        })
        .collect();
    format!(r#"<entity-facade-xml type="seed">{rows}</entity-facade-xml>"#)
}

fn call(service: &str, parameters: Json) -> Json {
    let Value::Map(map) = moqui_lib::json::from_json(&parameters) else {
        unreachable!()
    };
    let parameters: BTreeMap<String, Value> = map.into_iter().collect();
    let out = moqui_core::service::sync(service, &parameters).unwrap_or_else(|error| panic!("{service}: {error}"));
    let errors = moqui_core::context::ExecutionContext::with_current(|ctx| ctx.message().errors().to_vec());
    assert_eq!(errors, Some(Vec::new()), "{service}");
    moqui_lib::json::to_json(&Value::Map(out.into_iter().collect()))
}

#[test]
fn the_cases_dataset_indexes_status_changes_with_wait_loop_flow_and_role() {
    if !common::own_process() {
        return;
    }
    let gate = common::start_with_files(
        "report-cases",
        Some(&people()),
        &[],
        &[
            (
                "components/addon/cases-fixture/component.xml",
                r#"<component name="cases-fixture"/>"#,
            ),
            (
                "components/addon/cases-fixture/MoquiConf.xml",
                r#"<moqui-conf><telemetry><cases enabled="true"><case entity="test.Case" key="caseId"/></cases></telemetry></moqui-conf>"#,
            ),
        ],
    );
    let factory = gate.server.factory();
    let entity = factory.entity().unwrap();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let start = jiff::Timestamp::now().as_millisecond() - 60 * MINUTE;

    // six cases opened, resolved and opened again (the regression flow allows both); the first is then dismissed and
    // resolved from dismissed, which no flow allows; a change of another entity is not a case
    let mut rows = Vec::new();
    for case in 1..=6 {
        rows.push((format!("c{case}"), "test.Case", "", "MrgOpen", start));
        rows.push((
            format!("c{case}"),
            "test.Case",
            "MrgOpen",
            "MrgResolved",
            start + 10 * MINUTE,
        ));
        rows.push((
            format!("c{case}"),
            "test.Case",
            "MrgResolved",
            "MrgOpen",
            start + 30 * MINUTE,
        ));
    }
    rows.push(("c1".into(), "test.Case", "MrgOpen", "MrgDismissed", start + 40 * MINUTE));
    rows.push((
        "c1".into(),
        "test.Case",
        "MrgDismissed",
        "MrgResolved",
        start + 45 * MINUTE,
    ));
    rows.push(("x1".into(), "test.Other", "MrgOpen", "MrgResolved", start + 10 * MINUTE));
    {
        let _authz = context.disable_authz();
        for (index, (case, kind, from, to, at)) in rows.iter().enumerate() {
            let mut row = entity.make_value("moqui.entity.EntityAuditLog").unwrap();
            row.set("auditHistorySeqId", Value::string(format!("CASE{index:03}")));
            row.set("changedEntityName", Value::string(*kind));
            row.set("changedFieldName", Value::string("statusId"));
            row.set("pkPrimaryValue", Value::string(case));
            if !from.is_empty() {
                row.set("oldValueText", Value::string(*from));
            }
            row.set("newValueText", Value::string(*to));
            row.set(
                "changedDate",
                Value::Timestamp(jiff::Timestamp::from_millisecond(*at).unwrap()),
            );
            // each case is its own person's, and all six are opened again by one
            let user = match (*from, case.strip_prefix('c')) {
                ("MrgResolved", _) | (_, None) => "EX_JOHN_DOE".to_string(),
                (_, Some(number)) => format!("CASE_USER_{number}"),
            };
            row.set("changedByUserId", Value::string(user));
            row.create(&entity).unwrap();
        }
    }

    // the steward (ADMIN) builds the index
    let built = call(
        "org.moqui.report.ReportServices.index#BusinessDataset",
        json!({"datasetId": "cases"}),
    );
    assert!(built["documentsIndexed"].as_i64().unwrap() >= 20, "{built}");
    let search = moqui_core::search::current().unwrap();
    let mut request = SearchRequest::new(Query::MatchAll);
    request.limit = 100;
    let page = search
        .search(&Target::Documents(vec!["MoquiCaseEvents".into()]), &request)
        .unwrap();
    let docs: Vec<&moqui_core::entity::document::Document> = page.hits.iter().map(|hit| &hit.body).collect();
    let text = |doc: &moqui_core::entity::document::Document, name: &str| {
        doc.get(name).map(to_plain_string).unwrap_or_default()
    };
    assert_eq!(docs.len(), 20, "{built} {docs:?}");
    assert!(docs.iter().all(|doc| text(doc, "caseType") == "test.Case"), "{docs:?}");
    // never the user: not as a field, not as a value
    for doc in &docs {
        assert!(
            doc.values().all(|value| {
                let value = to_plain_string(value);
                value != "EX_JOHN_DOE" && !value.starts_with("CASE_USER")
            }),
            "{doc:?}"
        );
        assert_eq!(text(doc, "actorKey").len(), 32, "a digest of who it was: {doc:?}");
        assert_eq!(text(doc, "actorRole"), "ADMIN", "{doc:?}");
    }
    let find = |case: &str, activity: &str| {
        docs.iter()
            .find(|doc| text(doc, "caseId") == case && text(doc, "activity") == activity)
            .unwrap_or_else(|| panic!("no {case} {activity} in {docs:?}"))
    };
    let resolved = find("c2", "MrgOpen→MrgResolved");
    assert_eq!(
        (
            text(resolved, "waitMs"),
            text(resolved, "allowed"),
            text(resolved, "loop")
        ),
        ((10 * MINUTE).to_string(), "true".into(), "false".into())
    );
    let reopened = find("c2", "MrgResolved→MrgOpen");
    assert_eq!(
        (text(reopened, "allowed"), text(reopened, "loop")),
        ("true".into(), "true".into())
    );
    let illegal = find("c1", "MrgDismissed→MrgResolved");
    assert_eq!(
        (text(illegal, "allowed"), text(illegal, "loop"), text(illegal, "waitMs")),
        ("false".into(), "true".into(), (5 * MINUTE).to_string())
    );

    // a query by activity: the changes of six people are told; those of one person are not, though they are six too
    let result = moqui_report::execute_query(
        &context,
        &json!({"datasetId": "cases", "from": "now-1d", "thru": "now+1h",
            "aggregations": [{"id": "activity", "type": "terms", "role": "split-rows", "params": {"field": "activity", "size": 20}}]}),
    )
    .unwrap();
    let fields = result["frames"][0]["fields"].as_array().unwrap();
    let column = |name: &str| {
        fields
            .iter()
            .find(|field| field["name"] == name)
            .unwrap_or_else(|| panic!("no {name} in {result}"))["values"]
            .as_array()
            .unwrap()
            .clone()
    };
    let counts: BTreeMap<String, Json> = column("activity")
        .iter()
        .zip(column("count"))
        .map(|(activity, count)| (activity.as_str().unwrap_or_default().to_string(), count))
        .collect();
    assert_eq!(counts["→MrgOpen"], 6, "{result}");
    assert_eq!(counts["MrgOpen→MrgResolved"], 6, "{result}");
    assert_eq!(counts["MrgResolved→MrgOpen"], Json::Null, "{result}");
    assert_eq!(counts["MrgDismissed→MrgResolved"], Json::Null, "{result}");
    assert!(
        result["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|notice| notice["code"] == "small_groups_suppressed" && notice["groups"] == 3),
        "{result}"
    );
    // no group for each person, whose key would say who; and its changes are not listed
    assert!(moqui_report::execute_query(
        &context,
        &json!({"datasetId": "cases", "from": "now-1d", "thru": "now+1h",
            "aggregations": [{"id": "who", "type": "terms", "role": "split-rows", "params": {"field": "actorKey"}}]})
    )
    .is_err());
    assert!(moqui_report::execute_query(
        &context,
        &json!({"datasetId": "cases", "mode": "documents", "from": "now-1d", "thru": "now+1h"})
    )
    .is_err());
}
