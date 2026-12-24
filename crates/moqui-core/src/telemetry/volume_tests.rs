use std::time::{Duration, Instant};

use moqui_lib::object::Value;

use super::*;
use crate::entity::document::Document;

fn span(id: &str, parent: &str, name: &str, kind: &str, nanos: i64, error: bool) -> Document {
    let mut document = Document::default();
    document.insert("span_id".into(), Value::string(id));
    document.insert("parent_span_id".into(), Value::string(parent));
    document.insert("name".into(), Value::string(name));
    document.insert("kind".into(), Value::string(kind));
    document.insert("duration_nano".into(), Value::I64(nanos));
    document.insert(
        "status_code".into(),
        Value::string(if error { "ERROR" } else { "UNSET" }),
    );
    document
}

fn ids(spans: &[Document]) -> Vec<String> {
    spans
        .iter()
        .map(|span| span.get("span_id").and_then(Value::as_str).unwrap_or("").to_string())
        .collect()
}

#[test]
fn a_root_key_counts_names_made_from_ids_as_one() {
    let mut first = span("a", "", "ASYNC_QUEUE_1000541", "INTERNAL", 1, false);
    let second = span("b", "", "ASYNC_QUEUE_1000542", "INTERNAL", 1, false);
    assert_eq!(root_key(&first, Reason::Error), root_key(&second, Reason::Error));
    assert_ne!(root_key(&first, Reason::Error), root_key(&first, Reason::Slow));
    first.insert("http.route".into(), Value::string("/rest/s1/order/123"));
    assert_eq!(
        root_key(&first, Reason::Slow),
        "slow|INTERNAL|ASYNC_QUEUE_#|/rest/s#/order/#"
    );
}

#[test]
fn a_root_key_keeps_a_full_trace_once_an_interval() {
    let mut full = FullTraces::default();
    let start = Instant::now();
    let interval = Duration::from_secs(3600);
    let later = start + Duration::from_secs(30);
    assert!(
        full.due("error|INTERNAL|job", start, interval, 0),
        "the first trace is kept whole"
    );
    assert!(!full.due("error|INTERNAL|job", later, interval, 0));
    assert!(
        full.due("slow|INTERNAL|job", later, interval, 0),
        "another key has its own"
    );
    assert!(
        full.due("error|INTERNAL|job", start + interval, interval, 0),
        "a new interval keeps one again"
    );
    // zero keeps every trace whole
    assert!(full.due("error|INTERNAL|job", start, Duration::ZERO, 0));
    assert!(full.due("error|INTERNAL|job", start, Duration::ZERO, 0));
}

#[test]
fn full_traces_are_bounded_an_hour_across_keys() {
    let mut full = FullTraces::default();
    let start = Instant::now();
    let interval = Duration::from_secs(3600);
    assert!(full.due("a", start, interval, 2));
    assert!(full.due("b", start, interval, 2));
    assert!(
        !full.due("c", start + Duration::from_secs(60), interval, 2),
        "two an hour"
    );
    assert!(
        full.due("c", start + interval, interval, 2),
        "an hour on, there is room again"
    );
    assert!(
        !full.due("c", start + interval, interval, 2),
        "c's own interval holds as well"
    );
    // zero has no bound
    for key in 0..100 {
        assert!(full.due(&key.to_string(), start, Duration::ZERO, 0));
    }
}

#[test]
fn a_full_key_map_forgets_expired_keys_and_refuses_new_keys_when_still_full() {
    let mut full = FullTraces::default();
    let start = Instant::now();
    let interval = Duration::from_secs(60);
    for key in 0..MAX_KEYS {
        assert!(full.due(&key.to_string(), start, interval, 0));
    }
    assert!(
        !full.due("new", start + Duration::from_secs(1), interval, 0),
        "full, a new key keeps no full trace"
    );
    assert!(
        full.due("new", start + interval, interval, 0),
        "past the interval the old keys are forgotten"
    );
    assert_eq!(full.last.len(), 1);
}

#[test]
fn only_fast_successful_statements_are_fast() {
    let slow = Duration::from_millis(10);
    assert!(fast_statement(&span("a", "r", "sql", "CLIENT", 100_000, false), slow));
    assert!(
        !fast_statement(&span("a", "r", "sql", "CLIENT", 20_000_000, false), slow),
        "slow"
    );
    assert!(
        !fast_statement(&span("a", "r", "sql", "CLIENT", 100_000, true), slow),
        "failed"
    );
    assert!(
        !fast_statement(&span("a", "r", "find", "INTERNAL", 100_000, false), slow),
        "not a statement"
    );
    assert!(
        !fast_statement(&span("a", "r", "sql", "CLIENT", 100_000, false), Duration::ZERO),
        "zero keeps all"
    );
}

#[test]
fn kept_spans_bring_their_parents_and_the_rest_are_counted() {
    // root r > service s > transaction t > statements q1 (failed), q2; root r > other o > q3
    let spans = vec![
        span("q1", "t", "sql", "CLIENT", 1, true),
        span("q2", "t", "sql", "CLIENT", 1, false),
        span("t", "s", "transaction", "INTERNAL", 1, false),
        span("s", "r", "service", "INTERNAL", 1, false),
        span("q3", "o", "sql", "CLIENT", 1, false),
        span("o", "r", "other", "INTERNAL", 1, false),
    ];
    let (kept, omitted) = keep_with_parents(spans.clone(), super::super::has_exception, 0);
    assert_eq!(ids(&kept), ["q1", "t", "s"]);
    assert_eq!(omitted, 3);
    let slow = Duration::from_millis(10);
    let (kept, omitted) = keep_with_parents(spans, |span| !fast_statement(span, slow), 0);
    assert_eq!(
        ids(&kept),
        ["q1", "t", "s", "o"],
        "fast statements are left out, frames stay"
    );
    assert_eq!(omitted, 2);
}

#[test]
fn root_sampling_is_decided_from_the_trace_id() {
    let id = "0123456789abcdef0123456789abcdef";
    assert!(trace_sampled(id, 1.0));
    assert!(!trace_sampled(id, 0.0));
    assert_eq!(trace_sampled(id, 0.5), trace_sampled(id, 0.5), "one answer for a trace");
    assert!(trace_sampled("not hex", 0.01), "an id that does not read is kept");
    let kept = (0..10_000u64)
        .filter(|n| {
            trace_sampled(
                &format!("{:016x}{:016x}", n.wrapping_mul(0x9e37_79b9_7f4a_7c15), n),
                0.01,
            )
        })
        .count();
    assert!((50..150).contains(&kept), "about 1 in 100: {kept}");
}

#[test]
fn joined_roots_of_a_minute_are_bounded_and_the_next_minute_has_its_own() {
    let mut roots = JoinedRoots::default();
    let start = Instant::now();
    let stored = |roots: &mut JoinedRoots, at: Instant| (0..500).filter(|_| roots.take(at)).count();
    assert_eq!(stored(&mut roots, start), 120);
    assert_eq!(stored(&mut roots, start + Duration::from_secs(59)), 0);
    assert_eq!(stored(&mut roots, start + Duration::from_secs(60)), 120);
}

#[test]
fn counts_add_up_on_the_roots_attributes() {
    let mut root = span("r", "", "GET", "SERVER", 1, false);
    add_count(&mut root, OMITTED_SPANS, 0);
    assert!(root.get("attributes").is_none(), "nothing left out adds nothing");
    add_count(&mut root, OMITTED_SPANS, 3);
    add_count(&mut root, OMITTED_SPANS, 4);
    let Some(Value::Map(attributes)) = root.get("attributes") else {
        panic!("attributes");
    };
    assert_eq!(attributes.get(OMITTED_SPANS), Some(&Value::I64(7)));
}

#[test]
fn a_bounded_trace_keeps_its_failed_spans_then_its_slowest() {
    // root r > a (5 ms) > a1 (4 ms); r > b (9 ms); r > c (1 ms, failed); r > d (2 ms)
    let spans = vec![
        span("a1", "a", "find", "INTERNAL", 4_000_000, false),
        span("a", "r", "service a", "INTERNAL", 5_000_000, false),
        span("b", "r", "service b", "INTERNAL", 9_000_000, false),
        span("c", "r", "service c", "INTERNAL", 1_000_000, true),
        span("d", "r", "service d", "INTERNAL", 2_000_000, false),
    ];
    let (kept, omitted) = keep_with_parents(spans.clone(), |_| true, 3);
    // c (failed), b (slowest), a (next); a1 would pass the bound
    assert_eq!(ids(&kept), ["a", "b", "c"]);
    assert_eq!(omitted, 2);
    // b not wanted: c, then a, then a1 under the kept a; d would pass the bound
    let (kept, _) = keep_with_parents(spans.clone(), |span| text_of(span) != "b", 3);
    assert_eq!(ids(&kept), ["a1", "a", "c"]);
    let (kept, omitted) = keep_with_parents(spans, |_| true, 0);
    assert_eq!((kept.len(), omitted), (5, 0), "zero has no bound");
}

fn text_of(span: &Document) -> &str {
    span.get("span_id").and_then(Value::as_str).unwrap_or("")
}
