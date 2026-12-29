use super::*;
use crate::search::query::{FieldOp, Query};
use crate::telemetry::ingest::{Decoder, Signal};
use serde_json::json;

const CONF: &str = r#"<moqui-conf><telemetry><client level="interaction" max-string="64">
    <event name="moqui.form.submit" level="interaction" attributes="moqui.form.name,moqui.input.count,moqui.form.outcome"
           enums="moqui.form.outcome=ok|failed"/>
    <event name="app.crash" level="crash" attributes="exception.type"/>
    <event name="moqui.undo" level="interaction" attributes="moqui.undo.of" max-per-minute="2"/>
    <event name="moqui.telemetry.deletion_request" level="crash" attributes="moqui.deletion.id"/>
    <event name="moqui.form.abandon" level="interaction" attributes="moqui.form.name"/>
    <event name="browser.user_action.click" level="interaction" attributes="moqui.ui.control,moqui.screen.path"/>
</client><private-path path="/apps/village"/></telemetry></moqui-conf>"#;

const TOKEN: &str = "0f3c2a9e77aa4d1b9c2e";

fn registry() -> Registry {
    Registry::from_conf(CONF)
}

/// Log records, decoded as the receiver decodes them, each `(event name, attributes)`.
fn logs(records: &[(&str, serde_json::Value)]) -> Vec<Document> {
    let records: Vec<_> = records
        .iter()
        .map(|(name, attributes)| {
            json!({"timeUnixNano":"1000000000","eventName":name,"body":{"stringValue":""},"attributes":attributes})
        })
        .collect();
    let request = json!({"resourceLogs":[{"resource":{"attributes":[]},"scopeLogs":[{"logRecords":records}]}]});
    Decoder::default()
        .decode_value(Signal::Logs, &request, "key", "app")
        .documents
}

fn string(key: &str, value: &str) -> serde_json::Value {
    json!({"key":key,"value":{"stringValue":value}})
}

fn int(key: &str, value: i64) -> serde_json::Value {
    json!({"key":key,"value":{"intValue":value}})
}

fn admit_at(level: Level, origin: Origin, documents: &mut Vec<Document>) -> Admission {
    let rates = Rates::default();
    admit_documents(
        &registry(),
        crate::search::telemetry::LOGS,
        documents,
        &Sender {
            level,
            origin,
            key: "k",
        },
        &rates,
        &|_| false,
        0,
    )
}

fn attributes(document: &Document) -> &Document {
    match document.get("attributes") {
        Some(Value::Map(attributes)) => attributes,
        _ => panic!("no attributes"),
    }
}

#[test]
fn the_event_name_is_stored_from_the_field_and_else_from_the_otel_event_name_attribute() {
    let request = json!({"resourceLogs":[{"resource":{"attributes":[]},"scopeLogs":[{"logRecords":[
        {"timeUnixNano":"1000000000","eventName":"app.crash"},
        {"timeUnixNano":"1000000000","attributes":[string("otel.event.name", "device.anr")]},
        {"timeUnixNano":"1000000000","attributes":[string("event_name", "posed")]}
    ]}]}]});
    let documents = Decoder::default()
        .decode_value(Signal::Logs, &request, "key", "app")
        .documents;
    assert_eq!(documents[0].get("event_name"), Some(&Value::string("app.crash")));
    assert_eq!(documents[1].get("event_name"), Some(&Value::string("device.anr")));
    assert_eq!(
        documents[2].get("event_name"),
        None,
        "an attribute does not name an event"
    );
    let mapping = crate::search::telemetry::telemetry_mapping(crate::search::telemetry::LOGS).unwrap();
    assert!(mapping.root.fields.contains_key("event_name"), "event_name is indexed");
}

#[test]
fn an_undeclared_event_is_refused() {
    let mut documents = logs(&[
        ("moqui.made_up", json!([])),
        ("moqui.form.submit", json!([])),
        ("other.thing", json!([])),
    ]);
    let admission = admit_at(Level::Interaction, Origin::Key, &mut documents);
    assert_eq!(admission.refused.get("undeclared"), Some(&1), "in a declared namespace");
    assert_eq!(documents.len(), 2, "another namespace passes for an ingest key");
    let mut documents = logs(&[("other.thing", json!([]))]);
    let admission = admit_at(Level::Interaction, Origin::Browser, &mut documents);
    assert_eq!(
        admission.refused.get("undeclared"),
        Some(&1),
        "a browser's must be declared"
    );
    assert!(documents.is_empty());
}

/// A key for client events only sends what the registry declares: no other event, log record, span or metric.
#[test]
fn a_key_for_client_events_sends_declared_events_and_attempts_alone() {
    let mut documents = logs(&[
        ("app.crash", json!([])),
        ("other.thing", json!([])),
        ("", json!([])),
        (DELETION_REQUEST, json!([string(DELETION_ID, TOKEN)])),
    ]);
    let admission = admit_at(Level::Interaction, Origin::ClientKey, &mut documents);
    assert_eq!(admission.refused.get("undeclared"), Some(&2));
    assert_eq!(admission.deletions, [TOKEN], "and its deletion requests");
    assert_eq!(documents.len(), 2);

    let mut span = attempt("ok", &[]);
    span.insert("name".into(), Value::string("GET /orders"));
    for (index, records) in [
        (crate::search::telemetry::SPANS, vec![attempt("ok", &[]), span]),
        (crate::search::telemetry::METRICS, vec![Document::default(); 2]),
    ] {
        for (origin, refused) in [(Origin::Key, 0), (Origin::ClientKey, 1)] {
            let mut documents = records.clone();
            let sender = Sender {
                level: Level::Interaction,
                origin,
                key: "k",
            };
            let admission = admit_documents(
                &registry(),
                index,
                &mut documents,
                &sender,
                &Rates::default(),
                &|_| false,
                0,
            );
            let refused = if index == crate::search::telemetry::METRICS {
                refused * 2
            } else {
                refused
            };
            assert_eq!(admission.refused_total(), refused, "{index} {origin:?}");
            assert_eq!(documents.len() as u64, 2 - refused, "{index} {origin:?}");
        }
    }
}

#[test]
fn an_attribute_not_declared_for_its_event_is_dropped() {
    let mut documents = logs(&[(
        "moqui.form.submit",
        json!([string("moqui.form.name", "OrderForm"), string("customer.note", "hello")]),
    )]);
    let admission = admit_at(Level::Interaction, Origin::Key, &mut documents);
    assert_eq!(admission.attributes_dropped, 1);
    let kept = attributes(&documents[0]);
    assert!(kept.contains_key("moqui.form.name"));
    assert!(!kept.contains_key("customer.note"));
}

#[test]
fn an_enum_value_not_in_its_list_is_dropped() {
    let mut documents = logs(&[
        ("moqui.form.submit", json!([string("moqui.form.outcome", "ok")])),
        ("moqui.form.submit", json!([string("moqui.form.outcome", "maybe")])),
    ]);
    let admission = admit_at(Level::Interaction, Origin::Key, &mut documents);
    assert_eq!(admission.attributes_dropped, 1);
    assert!(attributes(&documents[0]).contains_key("moqui.form.outcome"));
    assert!(!attributes(&documents[1]).contains_key("moqui.form.outcome"));
}

#[test]
fn each_value_pattern_and_an_overlong_value_are_rejected() {
    for (value, reason) in [
        ("jane.doe@example.com", "email"),
        ("+1 (555) 123-4567", "phone"),
        ("555-123-4567", "phone"),
        ("4111 1111 1111 1111", "card"),
        ("4111111111111111", "card"),
        ("GB82 WEST 1234 5698 7654 32", "iban"),
        ("10.20.30.40", "ip"),
        ("2001:db8::8a2e:370:7334", "ip"),
        ("ref 123456789", "digits"),
        (&"x".repeat(65), "length"),
    ] {
        assert_eq!(super::super::rejected_value(value, 64), Some(reason), "{value}");
    }
    for value in [
        "OrderForm",
        "ok",
        "2-10",
        "/apps/order/detail",
        "2026-12-19",
        "v1.2.3",
        "rage",
    ] {
        assert_eq!(super::super::rejected_value(value, 64), None, "{value}");
    }
    assert_ne!(
        super::super::rejected_value("4111 1111 1111 1112", 64),
        Some("card"),
        "a number that fails Luhn is not a card"
    );
    let mut documents = logs(&[(
        "moqui.form.submit",
        json!([
            string("moqui.form.name", "jane.doe@example.com"),
            int("moqui.input.count", 3)
        ]),
    )]);
    let admission = admit_at(Level::Interaction, Origin::Key, &mut documents);
    assert_eq!(admission.attributes_dropped, 1);
    assert!(!attributes(&documents[0]).contains_key("moqui.form.name"));
    assert!(attributes(&documents[0]).contains_key("moqui.input.count"));
}

#[test]
fn an_event_above_the_level_is_refused_and_off_stores_nothing() {
    let records = [
        ("moqui.form.submit", json!([])),
        ("app.crash", json!([string("exception.type", "Panic")])),
    ];
    let mut documents = logs(&records);
    let admission = admit_at(Level::Crash, Origin::Key, &mut documents);
    assert_eq!(admission.refused.get("level"), Some(&1));
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].get("event_name"), Some(&Value::string("app.crash")));

    let mut documents = logs(&records);
    let admission = admit_at(Level::Off, Origin::Browser, &mut documents);
    assert_eq!(admission.refused.get("level"), Some(&2));
    assert!(documents.is_empty(), "off keeps no client event");
    let mut spans = vec![attempt("ok", &[])];
    let rates = Rates::default();
    let sender = Sender {
        level: Level::Off,
        origin: Origin::Browser,
        key: "k",
    };
    admit_documents(
        &registry(),
        crate::search::telemetry::SPANS,
        &mut spans,
        &sender,
        &rates,
        &|_| false,
        0,
    );
    assert!(spans.is_empty(), "off keeps no attempt");
}

#[test]
fn an_event_has_no_body_and_an_attempt_no_span_events() {
    let mut documents = logs(&[("app.crash", json!([string("exception.type", "Panic")]))]);
    documents[0].insert("body".into(), Value::string("a note"));
    let admission = admit_at(Level::Crash, Origin::Key, &mut documents);
    assert_eq!(documents[0].get("body"), Some(&Value::Null));
    assert_eq!(admission.attributes_dropped, 1);
    let mut span = attempt("ok", &[string("moqui.screen.path", "/qapps/orders")]);
    span.insert("events".into(), Value::List(vec![Value::Map(Document::default())]));
    span.insert("exception.message".into(), Value::string("a note"));
    let mut spans = vec![span];
    let sender = Sender {
        level: Level::Interaction,
        origin: Origin::Browser,
        key: "k",
    };
    admit_documents(
        &registry(),
        crate::search::telemetry::SPANS,
        &mut spans,
        &sender,
        &Rates::default(),
        &|_| false,
        0,
    );
    assert_eq!(spans[0].get("events"), Some(&Value::List(Vec::new())));
    assert_eq!(spans[0].get("exception.message"), None);
}

#[test]
fn a_task_and_a_control_are_coded_names() {
    for name in [
        "FindOrder",
        "EditOrder.quantity_3",
        "boss:orders/save",
        "org.moqui.impl.UserServices.create#UserAccount",
        "_search",
        "x-form",
    ] {
        assert!(coded_name(name), "{name}");
    }
    for text in [
        "",
        "9lives",
        "Order 7",
        "DEMO_100000",
        "Q3 plan.pdf",
        "a4f81c0e52b97d36",
    ] {
        assert!(!coded_name(text), "{text}");
    }
    let mut documents = logs(&[(
        "moqui.form.submit",
        json!([string("moqui.form.name", "a note of mine")]),
    )]);
    assert_eq!(
        admit_at(Level::Interaction, Origin::Key, &mut documents).attributes_dropped,
        1
    );
}

#[test]
fn a_browser_session_has_a_few_deletion_requests_a_minute() {
    let requests: Vec<(&str, serde_json::Value)> = (0..6)
        .map(|at| {
            (
                DELETION_REQUEST,
                json!([string(DELETION_ID, &format!("deletion-token-{at:04}"))]),
            )
        })
        .collect();
    let mut documents = logs(&requests);
    let admission = admit_at(Level::Off, Origin::Browser, &mut documents);
    assert_eq!((admission.deletions.len(), documents.len()), (4, 4));
    assert_eq!(admission.refused.get("rate"), Some(&2));
    let mut documents = logs(&requests);
    assert_eq!(
        admit_at(Level::Off, Origin::Key, &mut documents).deletions.len(),
        6,
        "an ingest key is shared by an app's clients"
    );
}

#[test]
fn an_event_over_its_rate_is_refused() {
    let mut documents = logs(&[
        ("moqui.undo", json!([])),
        ("moqui.undo", json!([])),
        ("moqui.undo", json!([])),
    ]);
    let admission = admit_at(Level::Interaction, Origin::Key, &mut documents);
    assert_eq!(admission.refused.get("rate"), Some(&1));
    assert_eq!(documents.len(), 2);
}

#[test]
fn a_user_preference_lowers_the_level_but_cannot_raise_it() {
    assert_eq!(lowered(Level::Interaction, Some("crash"), true), Level::Crash);
    assert_eq!(
        lowered(Level::Error, Some("interaction"), true),
        Level::Error,
        "cannot raise"
    );
    assert_eq!(lowered(Level::Error, Some("off"), true), Level::Off);
    assert_eq!(lowered(Level::Error, Some("everything"), true), Level::Error);
    assert_eq!(lowered(Level::Error, None, true), Level::Error);
    assert_eq!(
        lowered(Level::Error, Some("crash"), false),
        Level::Error,
        "user-may-lower off"
    );
    assert_eq!(lowered(Level::Off, Some("interaction"), true), Level::Off);
}

#[test]
fn the_registry_reads_the_conf_and_the_default_conf_is_off() {
    let registry = registry();
    assert_eq!(registry.level, Level::Interaction);
    assert_eq!(
        registry.event("moqui.undo").and_then(|event| event.max_per_minute),
        Some(2)
    );
    assert!(registry.in_namespace("moqui.anything"));
    assert!(!registry.in_namespace("other.thing"));
    let shipped = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let shipped = Registry::from_conf(&shipped);
    assert_eq!(shipped.level, Level::Off, "client telemetry is off by default");
    assert!(shipped.warnings.is_empty(), "{:?}", shipped.warnings);
    for name in ["app.crash", "moqui.form.submit", "moqui.search", DELETION_REQUEST] {
        assert!(shipped.event(name).is_some(), "{name} is declared");
    }
}

/// An attempt span as the receiver decodes it.
fn attempt(outcome: &str, extra: &[serde_json::Value]) -> Document {
    let mut attributes = vec![
        string("moqui.attempt.task", "FindOrder"),
        string("moqui.attempt.outcome", outcome),
        string("moqui.attempt.reason", "network.offline"),
        int("moqui.input.count", 4),
    ];
    attributes.extend(extra.iter().cloned());
    let request = json!({"resourceSpans":[{"resource":{"attributes":[string("service.name", "shop"), string("service.version", "2")]},
        "scopeSpans":[{"spans":[{"traceId":"6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a","spanId":"1111111111111111","name":"moqui.attempt",
        "kind":1,"startTimeUnixNano":"1000000000","endTimeUnixNano":"1500000000","attributes":attributes}]}]}]});
    Decoder::default()
        .decode_value(Signal::Traces, &request, "key", "app")
        .documents
        .remove(0)
}

#[test]
fn an_attempt_span_keeps_only_its_declared_attributes_with_keyword_indexes() {
    let mut spans = vec![attempt(
        "ok",
        &[
            string("customer.name", "Jane"),
            string("moqui.attempt.revision", "jane@example.com"),
        ],
    )];
    let rates = Rates::default();
    let sender = Sender {
        level: Level::Interaction,
        origin: Origin::Key,
        key: "k",
    };
    let admission = admit_documents(
        &registry(),
        crate::search::telemetry::SPANS,
        &mut spans,
        &sender,
        &rates,
        &|_| false,
        0,
    );
    assert_eq!(admission.attributes_dropped, 2);
    let kept = attributes(&spans[0]);
    assert!(kept.contains_key("moqui.attempt.task") && kept.contains_key("moqui.input.count"));
    assert!(!kept.contains_key("customer.name") && !kept.contains_key("moqui.attempt.revision"));
    assert_eq!(spans[0].get("moqui.attempt.task"), Some(&Value::string("FindOrder")));
    let mut failed = vec![attempt("failed", &[])];
    let sender = Sender {
        level: Level::Error,
        origin: Origin::Key,
        key: "k",
    };
    admit_documents(
        &registry(),
        crate::search::telemetry::SPANS,
        &mut failed,
        &sender,
        &rates,
        &|_| false,
        0,
    );
    assert_eq!(failed.len(), 1, "a failed attempt is kept at error");
    let mut ok = vec![attempt("ok", &[])];
    admit_documents(
        &registry(),
        crate::search::telemetry::SPANS,
        &mut ok,
        &sender,
        &rates,
        &|_| false,
        0,
    );
    assert!(ok.is_empty(), "a finished attempt needs interaction");
}

/// A record of a private page is refused with a reason of its own, from an ingest key too; a page's click elsewhere keeps the
/// page it was on, and the page of a neighbour with a longer name is no private one.
#[test]
fn an_event_of_a_private_page_is_refused() {
    let click = |path: &str| ("browser.user_action.click", json!([string("moqui.screen.path", path)]));
    for origin in [Origin::Browser, Origin::Key, Origin::ClientKey] {
        let mut documents = logs(&[
            click("/qapps/village/Town"),
            click("/apps/villages"),
            click("/qapps/orders"),
            (
                "moqui.form.submit",
                json!([string("moqui.form.name", "/apps/village/Town")]),
            ),
        ]);
        let admission = admit_at(Level::Interaction, origin, &mut documents);
        assert_eq!(admission.refused.get("private"), Some(&2), "{origin:?}");
        let kept: Vec<_> = documents
            .iter()
            .map(|document| attributes(document).get("moqui.screen.path").cloned())
            .collect();
        assert_eq!(
            kept,
            [
                Some(Value::string("/apps/villages")),
                Some(Value::string("/qapps/orders"))
            ]
        );
    }
}

/// An attempt and an abandoned form of a browser are taken only with the page they were on, which is not kept: a script from
/// before pages said so cannot tell of a private one. An ingest key's app has no pages and needs none.
#[test]
fn a_browsers_attempt_and_abandoned_form_need_their_page() {
    let page = |path: &str| string("moqui.screen.path", path);
    let abandoned = |attributes: serde_json::Value| ("moqui.form.abandon", attributes);
    let form = string("moqui.form.name", "EditOrder");
    let mut documents = logs(&[
        abandoned(json!([form.clone()])),
        abandoned(json!([form.clone(), page("/qapps/village/Map")])),
        abandoned(json!([form.clone(), page("/qapps/orders")])),
    ]);
    let admission = admit_at(Level::Interaction, Origin::Browser, &mut documents);
    assert_eq!(admission.refused.get("private"), Some(&2));
    assert_eq!(admission.attributes_dropped, 0, "the page is no attribute lost");
    assert_eq!(documents.len(), 1);
    assert!(attributes(&documents[0]).contains_key("moqui.form.name"));
    assert!(!attributes(&documents[0]).contains_key("moqui.screen.path"));
    assert_eq!(documents[0].get("moqui.screen.path"), None);
    assert_eq!(
        admit_at(Level::Interaction, Origin::Key, &mut logs(&[abandoned(json!([form]))])).refused_total(),
        0
    );

    for (origin, refused, kept) in [(Origin::Browser, 2, 1), (Origin::Key, 1, 2), (Origin::ClientKey, 1, 2)] {
        let mut spans = vec![
            attempt("ok", &[]),
            attempt("failed", &[page("/apps/village")]),
            attempt("ok", &[page("/qapps/orders")]),
        ];
        let sender = Sender {
            level: Level::Interaction,
            origin,
            key: "k",
        };
        let admission = admit_documents(
            &registry(),
            crate::search::telemetry::SPANS,
            &mut spans,
            &sender,
            &Rates::default(),
            &|_| false,
            0,
        );
        assert_eq!(admission.refused.get("private"), Some(&refused), "{origin:?}");
        assert_eq!(admission.attributes_dropped, 0);
        assert_eq!(spans.len(), kept);
        assert!(spans
            .iter()
            .all(|span| !attributes(span).contains_key("moqui.screen.path")));
    }
}

/// A store of documents that answers the queries [`delete_token`] makes: field eq and range, and bool all and none.
#[derive(Default)]
struct Held(Mutex<Vec<(String, Document)>>);

/// A store that fails to delete from one index.
struct FailsOn(&'static str, Held);

impl Store for FailsOn {
    fn delete(&self, index: &str, filter: &Query) -> Result<u64, Error> {
        if index == self.0 {
            return Err(Error::new("the statement timed out"));
        }
        self.1.delete(index, filter)
    }

    fn deletion_requests(&self, since: i64) -> Result<Vec<Document>, Error> {
        self.1.deletion_requests(since)
    }
}

fn matches(query: &Query, document: &Document) -> bool {
    match query {
        Query::MatchAll => true,
        Query::Field(field) => {
            let value = document.get(&field.name);
            let number = |value: Option<&Value>| match value {
                Some(Value::I64(number)) => Some(*number),
                _ => None,
            };
            let positive = match field.op {
                FieldOp::Eq => value == Some(&field.value),
                FieldOp::In => value.is_some_and(|value| field.values.contains(value)),
                FieldOp::Range => {
                    let at = number(value);
                    at.is_some_and(|at| {
                        number(field.gte.as_ref()).is_none_or(|gte| at >= gte)
                            && number(field.lt.as_ref()).is_none_or(|lt| at < lt)
                    })
                }
                FieldOp::Exists => value.is_some(),
                _ => panic!("not used"),
            };
            positive != field.negate
        }
        Query::Bool { all, any, none, .. } => {
            all.iter().all(|query| matches(query, document))
                && (any.is_empty() || any.iter().any(|query| matches(query, document)))
                && !none.iter().any(|query| matches(query, document))
        }
        _ => panic!("not used"),
    }
}

impl Store for Held {
    fn delete(&self, index: &str, filter: &Query) -> Result<u64, Error> {
        let mut held = lock(&self.0);
        let before = held.len();
        held.retain(|(at, document)| at != index || !matches(filter, document));
        Ok((before - held.len()) as u64)
    }

    fn deletion_requests(&self, since: i64) -> Result<Vec<Document>, Error> {
        Ok(lock(&self.0)
            .iter()
            .filter(|(_, document)| {
                document.get("event_name") == Some(&Value::string(DELETION_REQUEST))
                    && matches!(document.get("timestamp"), Some(Value::I64(at)) if *at >= since)
            })
            .map(|(_, document)| document.clone())
            .collect())
    }
}

#[test]
fn a_deletion_request_deletes_its_records_and_refuses_later_batches_with_its_token() {
    let now = 30 * DAY;
    let with_token = |documents: Vec<Document>, timestamp: i64| -> Vec<Document> {
        documents
            .into_iter()
            .map(|mut document| {
                document.insert("timestamp".into(), Value::I64(timestamp));
                document
            })
            .collect()
    };
    let token = string(DELETION_ID, TOKEN);
    let held = Held::default();
    for document in with_token(
        logs(&[
            ("app.crash", json!([token.clone()])),
            ("app.crash", json!([string(DELETION_ID, "another-token-0001")])),
        ]),
        now - DAY,
    ) {
        lock(&held.0).push((crate::search::telemetry::LOGS.into(), document));
    }
    let mut span = attempt("ok", std::slice::from_ref(&token));
    span.insert("start".into(), Value::I64(now - DAY));
    lock(&held.0).push((crate::search::telemetry::SPANS.into(), span));

    let mut batch = with_token(
        logs(&[
            (DELETION_REQUEST, json!([token.clone()])),
            ("app.crash", json!([token.clone()])),
        ]),
        now,
    );
    let tokens = DeletionTokens::default();
    let rates = Rates::default();
    let sender = Sender {
        level: Level::Interaction,
        origin: Origin::Browser,
        key: "k",
    };
    let admission = admit_documents(
        &registry(),
        crate::search::telemetry::LOGS,
        &mut batch,
        &sender,
        &rates,
        &|token| tokens.denied(token, now),
        now,
    );
    assert_eq!(admission.deletions, vec![TOKEN.to_string()]);
    assert_eq!(
        admission.refused.get("deleted"),
        Some(&1),
        "the same batch's records go too"
    );
    assert_eq!(batch.len(), 1, "the request itself is kept");
    tokens.deny(TOKEN, now + TOKEN_DAYS * DAY);
    assert_eq!(
        delete_tokens(&held, &admission.deletions, now).unwrap(),
        2,
        "its log record and its span"
    );
    lock(&held.0).push((crate::search::telemetry::LOGS.into(), batch.remove(0)));
    assert_eq!(
        lock(&held.0).len(),
        2,
        "the other token's record and the request are left"
    );

    let mut later = logs(&[("app.crash", json!([token.clone()]))]);
    let admission = admit_documents(
        &registry(),
        crate::search::telemetry::LOGS,
        &mut later,
        &sender,
        &rates,
        &|token| tokens.denied(token, now + DAY),
        now + DAY,
    );
    assert_eq!(admission.refused.get("deleted"), Some(&1));
    assert!(later.is_empty());
    assert!(!tokens.denied(TOKEN, now + TOKEN_DAYS * DAY + 1), "for seven days");

    let restarted = DeletionTokens::default();
    load_tokens(&restarted, &held, now + DAY);
    assert!(
        restarted.denied(TOKEN, now + DAY),
        "a restarted server reads the requests back"
    );
}

/// A request that was not wholly carried out is refused, so its sender asks again; the indexes that work are deleted from.
#[test]
fn a_deletion_request_that_failed_is_refused() {
    use crate::search::telemetry::{LOGS, SPANS};
    let now = 30 * DAY;
    let token = [string(DELETION_ID, TOKEN)];
    let sent = || {
        let held = Held::default();
        let mut crash = logs(&[("app.crash", json!(token))]).remove(0);
        crash.insert("timestamp".into(), Value::I64(now - DAY));
        lock(&held.0).push((LOGS.into(), crash));
        held
    };
    // answers the requests kept, those refused as failed and the records left
    let ask = |store: Option<&dyn Store>| {
        let mut batch = logs(&[(DELETION_REQUEST, json!(token))]);
        let mut admission = Admission {
            deletions: vec![TOKEN.to_string()],
            ..Admission::default()
        };
        carry_out(store, &mut batch, &mut admission, now);
        (batch.len(), admission.refused.get("failed").copied())
    };
    let store = sent();
    assert_eq!((ask(Some(&store)), lock(&store.0).len()), ((1, None), 0));
    for index in [LOGS, SPANS] {
        let store = FailsOn(index, sent());
        assert_eq!(ask(Some(&store)), (0, Some(1)), "{index}");
        assert_eq!(lock(&store.1 .0).len(), usize::from(index == LOGS), "{index}");
    }
    assert_eq!(ask(None), (0, Some(1)), "nothing to delete from");
}

/// A sender may give its token once, on its resource, and then every record is of it, browser tracing included.
#[test]
fn a_token_of_the_resource_is_that_of_each_record() {
    let request = json!({"resourceLogs":[{"resource":{"attributes":[string(DELETION_ID, TOKEN)]},"scopeLogs":[{"logRecords":[
        {"timeUnixNano":"1000000000","body":{"stringValue":"a page's error"}},
        {"timeUnixNano":"1000000000","eventName":"app.crash"}
    ]}]}]});
    let decode = || {
        Decoder::default()
            .decode_value(Signal::Logs, &request, "browser", "browser")
            .documents
    };
    let mut documents = decode();
    assert_eq!(
        admit_at(Level::Interaction, Origin::Browser, &mut documents).refused_total(),
        0
    );
    for document in &documents {
        assert_eq!(document.get(DELETION_ID), Some(&Value::string(TOKEN)), "indexed");
    }
    let mut documents = decode();
    let sender = Sender {
        level: Level::Interaction,
        origin: Origin::Browser,
        key: "k",
    };
    let admission = admit_documents(
        &registry(),
        crate::search::telemetry::LOGS,
        &mut documents,
        &sender,
        &Rates::default(),
        &|token| token == TOKEN,
        0,
    );
    assert_eq!(admission.refused.get("deleted"), Some(&2));
}

/// A person's deletion takes what their pages sent and the server's events of their work, from every browser, and
/// nobody else's records nor the server's own.
#[test]
fn a_persons_deletion_takes_what_their_pages_sent() {
    use crate::search::telemetry::{LOGS, REPLAYS, SPANS};
    let held = Held::default();
    let add = |index: &str, name: &str, fields: &[(&str, &str)]| {
        let mut document = Document::from_iter([("is".to_string(), Value::string(name))]);
        for (key, value) in fields {
            document.insert((*key).to_string(), Value::string(*value));
        }
        lock(&held.0).push((index.to_string(), document));
    };
    let (ada, bob) = (("user.id", "ada"), ("user.id", "bob"));
    let page = ("source.id", "browser");
    add(
        LOGS,
        "a page's event",
        &[ada, page, (DELETION_ID, "token-of-one-browser")],
    );
    add(
        LOGS,
        "another browser's",
        &[ada, page, (DELETION_ID, "token-of-another-one")],
    );
    add(LOGS, "the server's event", &[ada, ("scope_name", SERVER_SCOPE)]);
    add(SPANS, "a page load", &[ada, page]);
    add(REPLAYS, "a replay", &[ada]);
    add(LOGS, "the server's log", &[ada]);
    add(LOGS, "the request", &[ada, page, ("event_name", DELETION_REQUEST)]);
    add(SPANS, "a request's span", &[ada]);
    add(LOGS, "Bob's event", &[bob, page]);
    add(REPLAYS, "Bob's replay", &[bob]);
    assert_eq!(delete_person(&held, "ada").unwrap(), 5);
    let left: Vec<_> = lock(&held.0)
        .iter()
        .map(|(_, document)| text_of(document, "is").to_string())
        .collect();
    assert_eq!(
        left,
        [
            "the server's log",
            "the request",
            "a request's span",
            "Bob's event",
            "Bob's replay"
        ]
    );
    assert!(delete_person(&held, "").is_err(), "nobody is not everybody");
}

#[test]
fn the_hourly_rollup_counts_client_events_and_attempts() {
    let mut events = logs(&[
        ("app.crash", json!([])),
        ("app.crash", json!([])),
        ("moqui.undo", json!([])),
    ]);
    for event in &mut events {
        event.insert("service.name".into(), Value::string("shop"));
        event.insert("user.id".into(), Value::string("ada"));
    }
    let spans = vec![attempt("ok", &[]), attempt("ok", &[]), attempt("failed", &[])];
    let rollups = crate::telemetry::maintenance::client_rollups(&events, &spans, 3_600_000, 3_600_000);
    let find = |name: &str, key: &str, value: &str| {
        rollups
            .iter()
            .find(|document| {
                document.get("name") == Some(&Value::string(name)) && document.get(key) == Some(&Value::string(value))
            })
            .unwrap_or_else(|| panic!("{name} {key}={value} in {rollups:?}"))
    };
    let crashes = find("moqui.client.events", "event_name", "app.crash");
    assert_eq!(crashes.get("count"), Some(&Value::I64(2)));
    assert_eq!(crashes.get("granularity"), Some(&Value::string("hour")));
    let people = |document: &Document| attributes(document).get("moqui.people").cloned();
    assert_eq!(people(crashes), Some(Value::I64(1)), "two crashes of one person");
    assert_eq!(
        find("moqui.attempt.count", "moqui.attempt.outcome", "ok").get("count"),
        Some(&Value::I64(2))
    );
    assert_eq!(
        find("moqui.attempt.count", "moqui.attempt.outcome", "failed").get("count"),
        Some(&Value::I64(1))
    );
    let cost = find("moqui.attempt.cost_ms", "moqui.attempt.outcome", "ok");
    assert_eq!(people(cost), Some(Value::I64(0)), "no user is nobody");
    // a day has the most people of any of its hours
    let mut next = crashes.clone();
    next.insert("bucket_start".into(), Value::I64(7_200_000));
    if let Some(Value::Map(attributes)) = next.get_mut("attributes") {
        attributes.insert("moqui.people".into(), Value::I64(4));
    }
    let day = crate::telemetry::maintenance::rollup_documents(vec![crashes.clone(), next], "day", 86_400_000).unwrap();
    assert_eq!((day.len(), people(&day[0])), (1, Some(Value::I64(4))));
    assert_eq!(cost.get("aggregation"), Some(&Value::string("histogram")));
    assert_eq!(cost.get("sum"), Some(&Value::F64(1000.0)));
    let inputs = find("moqui.attempt.inputs", "moqui.attempt.outcome", "ok");
    assert_eq!(inputs.get("sum"), Some(&Value::F64(8.0)));
    assert_eq!(
        find("moqui.attempt.count", "moqui.attempt.task", "FindOrder").get("service.name"),
        Some(&Value::string("shop"))
    );
    // a rollup done again has the same ids
    let again = crate::telemetry::maintenance::client_rollups(&events, &spans, 3_600_000, 3_600_000);
    let ids = |documents: &[Document]| {
        documents
            .iter()
            .map(|document| document.get("_id").cloned())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&rollups), ids(&again));
}

/// The server's own client events keep only their declared attributes, with values that pass the client rules, and
/// are not written above the level or when undeclared: a search's query or a field's message cannot ride along.
#[test]
fn a_server_event_keeps_its_declared_attributes_and_respects_the_level() {
    let registry = Registry::from_conf(
        r#"<moqui-conf><telemetry><client level="interaction">
        <event name="moqui.search" level="interaction" attributes="moqui.search.scope,moqui.search.results,moqui.search.partial"
               enums="moqui.search.results=0|1|2-10|11-100|&gt;100"/>
        </client></telemetry></moqui-conf>"#,
    );
    let attributes = [
        ("moqui.search.scope", Value::string("mantle_party")),
        ("moqui.search.results", Value::string(results_bucket(42))),
        ("moqui.search.partial", Value::Bool(false)),
        ("moqui.search.query", Value::string("jane")),
    ];
    let kept = server_event(&registry, Level::Interaction, "moqui.search", &attributes).expect("declared");
    assert_eq!(kept.get("moqui.search.results"), Some(&Value::string("11-100")));
    assert_eq!(kept.get("moqui.search.scope"), Some(&Value::string("mantle_party")));
    assert_eq!(kept.get("moqui.search.partial"), Some(&Value::Bool(false)));
    assert_eq!(kept.get("otel.event.name"), Some(&Value::string("moqui.search")));
    assert!(!kept.contains_key("moqui.search.query"), "{kept:?}");
    // a value that is a person's data is dropped as a client's is
    let mailed = server_event(
        &registry,
        Level::Interaction,
        "moqui.search",
        &[("moqui.search.scope", Value::string("jane@example.com"))],
    )
    .unwrap();
    assert!(!mailed.contains_key("moqui.search.scope"));
    assert!(server_event(&registry, Level::Error, "moqui.search", &attributes).is_none());
    assert!(server_event(&registry, Level::Interaction, "moqui.other", &attributes).is_none());
    let buckets: Vec<_> = [0, 1, 2, 10, 11, 100, 101].into_iter().map(results_bucket).collect();
    assert_eq!(buckets, ["0", "1", "2-10", "2-10", "11-100", "11-100", ">100"]);
}
