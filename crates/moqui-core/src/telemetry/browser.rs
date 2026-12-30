//! Browser RUM (plans/archive/Monitoring.md, Later: Browser RUM): what a signed-in page sends is OTLP/JSON, but the
//! page is not trusted the way an ingest key's sender is. Before it is decoded the resource attributes are replaced
//! with the server's (the browser service name and the session's user and visit), attributes that name a user, visit,
//! source or service are dropped from every record, and only CLIENT and INTERNAL spans are kept, so a page cannot pose
//! as a server or as another user. The host's transition authenticates the session and its CSRF token. Once decoded, the
//! records that name a private path are dropped ([`drop_private`]).

use std::collections::HashSet;

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::ingest::{field, field_mut, Signal};
use super::private_path::PrivatePaths;
use crate::entity::document::Document;

/// The `source.id` of what pages send.
pub const SOURCE: &str = "browser";

/// Who sent the batch, from the session, never from the page.
pub struct BrowserIdentity<'a> {
    pub service_name: &'a str,
    /// The server's own `service.version`: a page is of the release that served it.
    pub service_version: &'a str,
    pub user_id: &'a str,
    pub visit_id: &'a str,
}

/// The resource attributes a page may set: the browser, the SDK, the page's own session and the token its records are
/// deleted by; every other is the server's.
fn page_resource_attribute(key: &str) -> bool {
    key.starts_with("browser.")
        || key.starts_with("telemetry.sdk.")
        || key.starts_with("os.")
        || key == "user_agent.original"
        || key == "session.id"
        || key == super::client::DELETION_ID
}

/// Record attributes a page may not set: those the server sets, or that pose as another user or source.
fn reserved_record_attribute(key: &str) -> bool {
    key == "user.id"
        || key.starts_with("moqui.visit")
        || key.starts_with("moqui.user")
        || key.starts_with("moqui.artifact")
        || key.starts_with("source.")
        || key.starts_with("service.")
}

fn kind_allowed(kind: &Json) -> bool {
    match kind {
        Json::Null => true,
        Json::Number(number) => matches!(number.as_u64(), Some(0 | 1 | 3)),
        Json::String(text) => matches!(
            text.as_str(),
            "0" | "1" | "3" | "SPAN_KIND_UNSPECIFIED" | "SPAN_KIND_INTERNAL" | "SPAN_KIND_CLIENT"
        ),
        _ => false,
    }
}

fn keep_attributes(record: &mut Json, keep: impl Fn(&str) -> bool) {
    if let Some(Json::Array(items)) = field_mut(record, "attributes") {
        items.retain(|item| field(item, "key").as_str().is_some_and(&keep));
    }
}

fn string_attribute(key: &str, value: &str) -> Json {
    json!({"key": key, "value": {"stringValue": value}})
}

/// Make a page's OTLP/JSON export request one the server can index as its own: answers the records refused (spans of
/// another kind; at most `max_records` are kept). The request is changed in place. Each part is found by the names the
/// decoder reads it by ([`field`]), so what is cleaned is what is kept.
pub fn scrub(signal: Signal, request: &mut Json, identity: &BrowserIdentity<'_>, max_records: usize) -> u64 {
    let (resources, scopes, records) = match signal {
        Signal::Traces => ("resourceSpans", "scopeSpans", "spans"),
        Signal::Logs => ("resourceLogs", "scopeLogs", "logRecords"),
        Signal::Metrics => ("resourceMetrics", "scopeMetrics", "metrics"),
    };
    let mut refused = 0_u64;
    let mut kept = 0_usize;
    let Some(Json::Array(resource_list)) = field_mut(request, resources) else {
        return 0;
    };
    // an element that is no message is left out at each level, as the decoder has nothing to read in it
    resource_list.retain(Json::is_object);
    for resource in resource_list.iter_mut() {
        // the server's come first: a record keeps a limited number of attributes
        let mut attributes = vec![string_attribute("service.name", identity.service_name)];
        if !identity.service_version.is_empty() {
            attributes.push(string_attribute("service.version", identity.service_version));
        }
        attributes.push(string_attribute("moqui.source", SOURCE));
        if !identity.user_id.is_empty() {
            attributes.push(string_attribute("user.id", identity.user_id));
        }
        if !identity.visit_id.is_empty() {
            attributes.push(string_attribute("moqui.visit.id", identity.visit_id));
        }
        let page: Vec<Json> = field(field(resource, "resource"), "attributes")
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        let key = field(item, "key").as_str().unwrap_or_default();
                        page_resource_attribute(key)
                            && (key != super::client::DELETION_ID
                                || field(field(item, "value"), "stringValue")
                                    .as_str()
                                    .is_some_and(super::client::valid_token))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        attributes.extend(page);
        resource["resource"] = json!({"attributes": attributes});
        let Some(Json::Array(scope_list)) = field_mut(resource, scopes) else {
            continue;
        };
        scope_list.retain(Json::is_object);
        for scope in scope_list.iter_mut() {
            let Some(Json::Array(record_list)) = field_mut(scope, records) else {
                continue;
            };
            let before = record_list.len();
            record_list.retain(|record| {
                record.is_object()
                    && (matches!(signal, Signal::Logs | Signal::Metrics) || kind_allowed(field(record, "kind")))
            });
            refused += (before - record_list.len()) as u64;
            if kept + record_list.len() > max_records {
                let room = max_records.saturating_sub(kept);
                refused += (record_list.len() - room) as u64;
                record_list.truncate(room);
            }
            kept += record_list.len();
            for record in record_list.iter_mut() {
                keep_attributes(record, |key| !reserved_record_attribute(key));
                if let Some(Json::Array(events)) = field_mut(record, "events") {
                    for event in events.iter_mut() {
                        keep_attributes(event, |key| !reserved_record_attribute(key));
                    }
                }
            }
        }
    }
    refused
}

/// Take out the decoded records of `index` that name a private path in any text, and with a span the others of its trace
/// that the page sent along: what was done on the way to such a page or back says that somebody was there. The page sends
/// none of these by itself (js/WebrootRum.js), but one that was loaded before a path became private does. Answers how
/// many were taken out.
pub fn drop_private(index: &str, documents: &mut Vec<Document>, private: &PrivatePaths) -> u64 {
    if private.is_empty() {
        return 0;
    }
    let trace_of = |document: &Document| document.get("trace_id").and_then(Value::as_str).map(str::to_string);
    let before = documents.len();
    let mut traces = HashSet::new();
    documents.retain(|document| {
        let is_private = document.values().any(|value| private.named_in(value));
        if is_private && index == crate::search::telemetry::SPANS {
            traces.extend(trace_of(document));
        }
        !is_private
    });
    if !traces.is_empty() {
        documents.retain(|document| trace_of(document).is_none_or(|trace| !traces.contains(&trace)));
    }
    (before - documents.len()) as u64
}

#[cfg(test)]
#[path = "browser_tests.rs"]
mod tests;
