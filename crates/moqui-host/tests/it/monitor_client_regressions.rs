//! Client regressions on a real seeded PostgreSQL server, from synthetic attempts and client events of apps that send
//! no release marker (docs/tools/Monitoring.md, Regressions and incidents): a completion drop from one version to the
//! next opens one regression with the task's subject and one client incident, a task with too few attempts gives no
//! verdict, a crash rise and a zero-result rise open their own, good data resolves the completion regression, and
//! the drop coming back reopens the incident.
#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "telemetry"))]
use crate::common;
use moqui_core::entity::document::Document;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

fn document(value: Json) -> Document {
    match moqui_lib::json::from_json(&value) {
        Value::Map(map) => map.into_iter().collect(),
        _ => unreachable!(),
    }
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

fn detect() -> Json {
    let pass = call("org.moqui.monitor.MonitorServices.detect#Regressions", json!({}));
    assert_eq!(pass["failed"], json!([]), "{pass}");
    pass
}

/// `count` attempts at `task` of one app version from `from`, a minute apart, by 30 users in turn; the first `ok` of
/// them end ok, the others failed. Each ok one takes 1.2 s.
fn attempts(service: &str, version: &str, task: &str, from: i64, count: usize, ok: usize) -> Vec<Document> {
    (0..count)
        .map(|index| {
            let at = from + index as i64 * MINUTE;
            let outcome = if index < ok { "ok" } else { "failed" };
            document(json!({
                "_id": format!("{service}-{version}-{task}-{at}"),
                "trace_id": format!("{:032x}", at as u128 * 7 + task.len() as u128),
                "span_id": format!("{:016x}", at as u64 + task.len() as u64),
                "name": "moqui.attempt",
                "kind": "INTERNAL",
                "start": at,
                "duration_nano": 1_200_000_000_i64,
                "status_code": if outcome == "ok" { "OK" } else { "ERROR" },
                "service.name": service,
                "service.version": version,
                "user.id": format!("user-{}", index % 30),
                "moqui.attempt.task": task,
                "moqui.attempt.outcome": outcome,
                "moqui.attempt.reason": if outcome == "ok" { "" } else { "no_route" },
            }))
        })
        .collect()
}

/// `count` client events of one version from `from`, a minute apart, by `users` users in turn.
fn events(
    service: &str,
    version: &str,
    event: &str,
    from: i64,
    count: usize,
    users: usize,
    extra: Json,
) -> Vec<Document> {
    (0..count)
        .map(|index| {
            let at = from + index as i64 * MINUTE;
            let mut body = json!({
                "_id": format!("{service}-{version}-{event}-{at}-{index}"),
                "timestamp": at,
                "severity_number": 9,
                "event_name": event,
                "service.name": service,
                "service.version": version,
                "user.id": format!("user-{}", index % users),
            });
            for (key, value) in extra.as_object().into_iter().flatten() {
                body[key] = value.clone();
            }
            document(body)
        })
        .collect()
}

fn regressions(service: &str) -> Vec<Json> {
    call(
        "org.moqui.monitor.MonitorServices.list#Regressions",
        json!({"serviceName": service}),
    )["regressions"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn incidents(service: &str) -> Vec<Json> {
    call(
        "org.moqui.monitor.MonitorServices.list#Incidents",
        json!({"serviceName": service, "statusId": "all"}),
    )["incidents"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn client_regressions_open_resolve_and_reopen_client_incidents() {
    if !common::own_process() {
        return;
    }
    let gate = common::start_with_files(
        "monitor-client-regressions",
        None,
        &[],
        &[
            (
                "components/addon/client-regression-fixture/component.xml",
                r#"<component name="client-regression-fixture"/>"#,
            ),
            (
                "components/addon/client-regression-fixture/MoquiConf.xml",
                r#"<moqui-conf><telemetry><client level="interaction"/><regressions client-window-hours="2" resolve-minutes="600"/></telemetry></moqui-conf>"#,
            ),
        ],
    );
    let factory = gate.server.factory();
    let search = moqui_core::search::installed(factory).unwrap();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    // half past an hour, so each two-hour window touches three whole clock hours, all of them with records
    let now = jiff::Timestamp::now().as_millisecond().div_euclid(HOUR) * HOUR - 30 * MINUTE;
    context.set_effective_time(Some(now));
    // 2.0 is first seen two hours ago; 1.0 three days ago, and in the two hours before 2.0
    let released = now - 2 * HOUR;
    let before = released - 2 * HOUR;

    let mut spans = Vec::new();
    let mut logs = Vec::new();
    // shop-app: FindRoute completes 95% in 1.0 and 60% in 2.0; Lookup drops too, on too few attempts
    spans.extend(attempts("shop-app", "1.0", "FindRoute", now - 72 * HOUR, 1, 1));
    spans.extend(attempts("shop-app", "1.0", "FindRoute", before, 120, 114));
    spans.extend(attempts("shop-app", "2.0", "FindRoute", released + MINUTE, 120, 72));
    spans.extend(attempts("shop-app", "1.0", "Lookup", before + 30 * 1000, 40, 40));
    spans.extend(attempts(
        "shop-app",
        "2.0",
        "Lookup",
        released + MINUTE + 30 * 1000,
        40,
        5,
    ));
    // crashy-app: 2 crashes from 2 of 30 users before, 24 from 8 users after
    for (version, from) in [("1.0", before), ("2.0", released + MINUTE)] {
        logs.extend(events(
            "crashy-app",
            version,
            "app.widget.click",
            from,
            120,
            30,
            json!({}),
        ));
    }
    logs.extend(events(
        "crashy-app",
        "1.0",
        "app.widget.click",
        now - 72 * HOUR,
        1,
        1,
        json!({}),
    ));
    logs.extend(events(
        "crashy-app",
        "1.0",
        "app.crash",
        before + 5 * MINUTE,
        2,
        2,
        json!({}),
    ));
    logs.extend(events(
        "crashy-app",
        "2.0",
        "app.crash",
        released + 5 * MINUTE,
        24,
        8,
        json!({}),
    ));
    // search-svc: 5% of orders searches find nothing before, 40% after; notes has too few searches
    logs.extend(events(
        "search-svc",
        "1.0",
        "moqui.search",
        now - 72 * HOUR,
        1,
        1,
        json!({"moqui.search.scope": "orders", "moqui.search.results": "2-10"}),
    ));
    for (version, from, zero) in [("1.0", before, 5), ("2.0", released + MINUTE, 40)] {
        let mut searches = events(
            "search-svc",
            version,
            "moqui.search",
            from,
            120,
            30,
            json!({"moqui.search.scope": "orders", "moqui.search.results": "2-10"}),
        );
        for search in searches.iter_mut().take(zero) {
            search.insert("moqui.search.results".into(), Value::string("0"));
        }
        logs.extend(searches);
        logs.extend(events(
            "search-svc",
            version,
            "moqui.search",
            from + 30 * 1000,
            10,
            5,
            json!({"moqui.search.scope": "notes", "moqui.search.results": if version == "1.0" { "1" } else { "0" }}),
        ));
    }
    search.index_entries("otel_spans", spans).unwrap();
    search.index_entries("otel_logs", logs).unwrap();

    // with the client level off nothing is compared, not even what was sent before
    factory
        .set_conf_value("telemetry/client@level", Some("off"), false)
        .unwrap();
    let off = detect();
    assert_eq!(
        (off["regressions"].as_i64(), off["compared"].as_i64()),
        (Some(0), Some(0)),
        "{off}"
    );
    factory.set_conf_value("telemetry/client@level", None, false).unwrap();
    let pass = detect();
    assert_eq!(pass["regressions"], 3, "{pass}");
    assert_eq!(pass["incidents"], 3, "{pass}");

    // shop-app: one regression, completion of FindRoute against 1.0, none for Lookup's few attempts
    let shop = regressions("shop-app");
    assert_eq!(shop.len(), 1, "{shop:?}");
    let regression = &shop[0];
    assert_eq!(
        (regression["metric"].as_str(), regression["subject"].as_str()),
        (Some("completion"), Some("shop-app:FindRoute")),
        "{regression}"
    );
    assert_eq!(
        (
            regression["baselineVersion"].as_str(),
            regression["candidateVersion"].as_str()
        ),
        (Some("1.0"), Some("2.0")),
        "{regression}"
    );
    assert_eq!(regression["dataQuality"], "good", "{regression}");
    let shop_incidents = incidents("shop-app");
    assert_eq!(shop_incidents.len(), 1, "{shop_incidents:?}");
    assert_eq!(shop_incidents[0]["source"], "client", "{shop_incidents:?}");
    assert_eq!(shop_incidents[0]["incidentId"], regression["incidentId"]);
    let incident_id = regression["incidentId"].clone();
    let detail = call(
        "org.moqui.monitor.MonitorServices.get#Incident",
        json!({"incidentId": incident_id}),
    );
    assert!(
        detail["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "trace" && row["summary"].as_str().is_some_and(|text| text.contains("no_route"))),
        "{detail}"
    );

    let crashy = regressions("crashy-app");
    assert_eq!(crashy.len(), 1, "{crashy:?}");
    assert_eq!(
        (crashy[0]["metric"].as_str(), crashy[0]["subject"].as_str()),
        (Some("crash_rate"), Some("crashy-app:app.crash")),
        "{crashy:?}"
    );
    let searches = regressions("search-svc");
    assert_eq!(searches.len(), 1, "{searches:?}");
    assert_eq!(
        (searches[0]["metric"].as_str(), searches[0]["subject"].as_str()),
        (Some("zero_result_rate"), Some("search-svc:moqui.search/orders")),
        "{searches:?}"
    );
    assert_eq!(incidents("search-svc")[0]["source"], "client");

    // A second pass finds the same regressions: nothing new.
    let again = detect();
    assert_eq!(
        (again["regressions"].as_i64(), again["incidents"].as_i64()),
        (Some(0), Some(0)),
        "{again}"
    );

    // Three hours on, 2.0 completes FindRoute as 1.0 did: the regression resolves and the incident is watched.
    let later = now + 3 * HOUR;
    let recovered = later - 2 * HOUR + MINUTE;
    let mut good = attempts("shop-app", "2.0", "FindRoute", recovered, 120, 114);
    good.extend(attempts("shop-app", "2.0", "Lookup", recovered + 30 * 1000, 40, 40));
    search.index_entries("otel_spans", good).unwrap();
    context.set_effective_time(Some(later));
    let settled = detect();
    assert_eq!(settled["resolved"], 1, "{settled}");
    let status = |id: &Json| {
        call(
            "org.moqui.monitor.MonitorServices.get#Incident",
            json!({"incidentId": id}),
        )["incident"]["statusId"]
            .clone()
    };
    assert_eq!(status(&incident_id), "MicMonitoring");
    assert_eq!(regressions("shop-app")[0]["statusId"], "MrgResolved");

    // Three hours more, the drop is back: a regression opens again and the same incident reopens.
    let back = later + 3 * HOUR;
    let mut bad = attempts("shop-app", "2.0", "FindRoute", back - 2 * HOUR + MINUTE, 120, 72);
    bad.extend(attempts(
        "shop-app",
        "2.0",
        "Lookup",
        back - 2 * HOUR + MINUTE + 30 * 1000,
        40,
        40,
    ));
    search.index_entries("otel_spans", bad).unwrap();
    context.set_effective_time(Some(back));
    let reopened = detect();
    assert_eq!(
        (reopened["regressions"].as_i64(), reopened["incidents"].as_i64()),
        (Some(1), Some(0)),
        "{reopened}"
    );
    let shop = regressions("shop-app");
    assert_eq!(
        shop.iter()
            .filter(|row| row["statusId"] == "MrgOpen" && row["subject"] == "shop-app:FindRoute")
            .count(),
        1,
        "{shop:?}"
    );
    assert_eq!(status(&incident_id), "MicReopened");
    assert_eq!(incidents("shop-app").len(), 1);
}
