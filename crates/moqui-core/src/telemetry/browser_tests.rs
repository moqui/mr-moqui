use super::*;
use crate::telemetry::ingest::Decoder;

fn identity() -> BrowserIdentity<'static> {
    BrowserIdentity {
        service_name: "moqui-browser",
        service_version: "0.1.0",
        user_id: "EX_JOHN_DOE",
        visit_id: "VISIT_1",
    }
}

#[test]
fn a_page_cannot_pose_as_a_server_another_user_or_another_service() {
    let mut request = json!({"resourceSpans":[{"resource":{"attributes":[
        {"key":"service.name","value":{"stringValue":"billing"}},
        {"key":"user.id","value":{"stringValue":"ADMIN"}},
        {"key":"service.version","value":{"stringValue":"9.9"}},
        {"key":"moqui.deletion.id","value":{"stringValue":"0123456789abcdef0123456789abcdef"}},
        {"key":"browser.platform","value":{"stringValue":"Linux"}}
    ]},"scopeSpans":[{"spans":[
        {"traceId":"6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a","spanId":"1111111111111111","name":"documentLoad","kind":1,
         "startTimeUnixNano":"1000000000","endTimeUnixNano":"2000000000",
         "attributes":[{"key":"user.id","value":{"stringValue":"ADMIN"}},{"key":"url.full","value":{"stringValue":"/apps/x"}}]},
        {"traceId":"6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a","spanId":"2222222222222222","name":"GET","kind":"SPAN_KIND_CLIENT",
         "startTimeUnixNano":"1000000000","endTimeUnixNano":"1500000000"},
        {"traceId":"6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a","spanId":"3333333333333333","name":"pretend server","kind":2,
         "startTimeUnixNano":"1000000000","endTimeUnixNano":"1500000000"}
    ]}]}]});
    assert_eq!(scrub(Signal::Traces, &mut request, &identity(), 100), 1);
    let decoded = Decoder::default().decode_value(Signal::Traces, &request, "browser", "browser");
    assert_eq!(decoded.rejected, 0);
    assert_eq!(decoded.documents.len(), 2);
    for document in &decoded.documents {
        assert_eq!(document.get("service.name"), Some(&Value::string("moqui-browser")));
        assert_eq!(document.get("service.version"), Some(&Value::string("0.1.0")));
        assert_eq!(document.get("user.id"), Some(&Value::string("EX_JOHN_DOE")));
        assert_eq!(document.get("moqui.visit.id"), Some(&Value::string("VISIT_1")));
        assert_ne!(document.get("kind"), Some(&Value::string("SERVER")));
        assert_eq!(
            document.get("moqui.deletion.id"),
            Some(&Value::string("0123456789abcdef0123456789abcdef")),
            "the page's own token"
        );
    }
    let resource = format!("{:?}", decoded.documents[0].get("resource"));
    assert!(resource.contains("browser.platform"), "{resource}");
    assert!(!resource.contains("billing"), "{resource}");
}

/// The messages of a request are kept beside an element that is none, at each level: a list with a gap in it.
#[test]
fn what_is_well_formed_is_kept_beside_what_is_no_message() {
    let log = |body: &str| json!({"timeUnixNano":"1000000000","severityNumber":17,"body":{"stringValue":body}});
    let mut request = json!({"resourceLogs":[
        null,
        {"scopeLogs":["none", {"logRecords":[log("a"), 7, log("b")]}]},
        [],
        {"scopeLogs":[{"logRecords":[log("c")]}]}
    ]});
    assert_eq!(
        scrub(Signal::Logs, &mut request, &identity(), 100),
        1,
        "one record is none"
    );
    let decoded = Decoder::default().decode_value(Signal::Logs, &request, "browser", "browser");
    let bodies: Vec<_> = decoded.documents.iter().map(|document| document.get("body")).collect();
    assert_eq!(
        bodies,
        ["a", "b", "c"].map(Value::string).iter().map(Some).collect::<Vec<_>>()
    );
    let user = Value::string("EX_JOHN_DOE");
    assert!(decoded
        .documents
        .iter()
        .all(|document| document.get("user.id") == Some(&user)));
}

/// A request in OTLP's other spelling is kept as the same records.
#[test]
fn a_request_in_either_spelling_is_kept_with_the_servers_attributes() {
    let token = "0123456789abcdef0123456789abcdef";
    let camel = json!({"resourceSpans":[{"resource":{"attributes":[
        {"key":"service.name","value":{"stringValue":"shop"}},
        {"key":"moqui.deletion.id","value":{"stringValue":token}}
    ]},"scopeSpans":[{"spans":[
        {"traceId":"6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a","spanId":"1111111111111111","name":"GET","kind":3,
         "startTimeUnixNano":"1000000000","endTimeUnixNano":"2000000000",
         "attributes":[{"key":"user.id","value":{"stringValue":"other"}},{"key":"url.path","value":{"stringValue":"/apps/x"}}]}
    ]}]}]});
    let snake = json!({"resource_spans":[{"resource":{"attributes":[
        {"key":"service.name","value":{"string_value":"shop"}},
        {"key":"moqui.deletion.id","value":{"string_value":token}}
    ]},"scope_spans":[{"spans":[
        {"trace_id":"6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a","span_id":"1111111111111111","name":"GET","kind":3,
         "start_time_unix_nano":"1000000000","end_time_unix_nano":"2000000000",
         "attributes":[{"key":"user.id","value":{"string_value":"other"}},{"key":"url.path","value":{"string_value":"/apps/x"}}]}
    ]}]}]});
    let kept = |mut request: Json| {
        assert_eq!(scrub(Signal::Traces, &mut request, &identity(), 100), 0);
        let decoded = Decoder::default().decode_value(Signal::Traces, &request, "browser", "browser");
        assert_eq!(decoded.documents.len(), 1);
        decoded.documents[0].clone()
    };
    let document = kept(snake);
    assert_eq!(document, kept(camel));
    assert_eq!(document.get("service.name"), Some(&Value::string("moqui-browser")));
    assert_eq!(document.get("user.id"), Some(&Value::string("EX_JOHN_DOE")));
    assert_eq!(document.get("moqui.deletion.id"), Some(&Value::string(token)));
    assert_eq!(document.get("url.path"), Some(&Value::string("/apps/x")));
}

#[test]
fn a_batch_keeps_at_most_its_record_limit() {
    let log = |body: &str| json!({"timeUnixNano":"1000000000","severityNumber":17,"body":{"stringValue":body}});
    let other = |body: &str| json!({"time_unix_nano":"1000000000","severity_number":17,"body":{"string_value":body}});
    for mut request in [
        json!({"resourceLogs":[{"scopeLogs":[{"logRecords":[log("a"),log("b"),log("c")]}]}]}),
        json!({"resource_logs":[{"scope_logs":[{"log_records":[other("a"),other("b"),other("c")]}]}]}),
    ] {
        assert_eq!(scrub(Signal::Logs, &mut request, &identity(), 2), 1);
        let decoded = Decoder::default().decode_value(Signal::Logs, &request, "browser", "browser");
        assert_eq!(decoded.documents.len(), 2);
        assert_eq!(decoded.documents[0].get("user.id"), Some(&Value::string("EX_JOHN_DOE")));
    }
}

fn village() -> PrivatePaths {
    PrivatePaths::from_conf(r#"<moqui-conf><telemetry><private-path path="/apps/village"/></telemetry></moqui-conf>"#)
}

/// A page's spans that name a private path are dropped, with the others of their trace; those of a neighbour with a longer
/// name are kept. So it is when the page writes the request in OTLP's other spelling.
#[test]
fn a_span_that_names_a_private_path_takes_its_trace_along() {
    let span = |trace: char, span: char, name: &str, path: &str| {
        json!({"traceId":trace.to_string().repeat(32),"spanId":span.to_string().repeat(16),"name":name,"kind":1,
            "startTimeUnixNano":"1000000000","endTimeUnixNano":"2000000000",
            "attributes":[{"key":"url.path","value":{"stringValue":path}}]})
    };
    let spans = json!([
        span('a', '1', "navigation", "/qapps/village/Town"),
        span('a', '2', "GET", "/apps/orders/list"),
        span('b', '3', "navigation", "/qapps/villages"),
        span('c', '4', "GET", "/menuData/qapps/village"),
        span('d', '5', "GET /apps/village.qvt", "")
    ]);
    for request in [
        json!({"resourceSpans":[{"scopeSpans":[{"spans":spans}]}]}),
        json!({"resource_spans":[{"scope_spans":[{"spans":spans}]}]}),
    ] {
        let mut documents = Decoder::default()
            .decode_value(Signal::Traces, &request, "browser", "browser")
            .documents;
        assert_eq!(documents.len(), 5);
        assert_eq!(drop_private("otel_spans", &mut documents, &PrivatePaths::default()), 0);
        assert_eq!(drop_private("otel_spans", &mut documents, &village()), 4);
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0].get("url.path"), Some(&Value::string("/qapps/villages")));
    }
}

/// An error whose stack or message names a private path is dropped, whatever page it says it is of, and so is a click there;
/// the other records of the batch stay, also those of the same trace.
#[test]
fn an_error_or_event_that_names_a_private_path_is_dropped() {
    let log = |body: &str, key: &str, value: &str| {
        json!({"timeUnixNano":"1000000000","severityNumber":17,"traceId":"a".repeat(32),"body":{"stringValue":body},
            "attributes":[{"key":key,"value":{"stringValue":value}}]})
    };
    let request = json!({"resourceLogs":[{"scopeLogs":[{"logRecords":[
        log("x is null", "exception.stacktrace", "at walk (https://town.example/qapps/village/town.mjs:12:5)"),
        log("GET /apps/village/Town/hud failed", "url.path", "/qapps/orders"),
        log("", "moqui.screen.path", "/qapps/village/Map"),
        log("y is null", "exception.stacktrace", "at open (https://town.example/js/WebrootVue.qvt.js:1:2)")
    ]}]}]});
    let mut documents = Decoder::default()
        .decode_value(Signal::Logs, &request, "browser", "browser")
        .documents;
    assert_eq!(drop_private("otel_logs", &mut documents, &village()), 3);
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].get("body"), Some(&Value::string("y is null")));
}
