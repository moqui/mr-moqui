use super::*;

/// An id is its bytes, written as lowercase hex; uppercase is read, a wrong length or digit is not an id.
#[test]
fn a_hex_id_reads_and_writes_its_bytes() {
    let id = HexId::<8>::from_hex("00F067aa0ba902b7").unwrap();
    assert_eq!(id.0, [0x00, 0xf0, 0x67, 0xaa, 0x0b, 0xa9, 0x02, 0xb7]);
    assert_eq!(id.to_string(), "00f067aa0ba902b7");
    assert!(id == "00f067aa0ba902b7");
    assert!(HexId::<8>::from_hex("00f067aa0ba902b").is_none());
    assert!(HexId::<8>::from_hex("00f067aa0ba902bg").is_none());
    assert!(HexId::<16>::from_hex("4bf92f3577b34da6a3ce929d0e0e4736").is_some());
}

#[test]
fn w3c_context_validates_and_restores() {
    assert!(TraceContext::extract("00-00000000000000000000000000000000-0123456789abcdef-01", "").is_none());
    assert!(TraceContext::extract("00-0123456789abcdef0123456789abcdef-0000000000000000-01", "").is_none());
    for traceparent in [
        "01-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        "00-0123456789abcdef0123456789abcdef-0123456789abcdef",
        "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01-00",
        "00-0123456789abcdef0123456789abcdef-0123456789abcdef-1",
        "00-0123456789abcdef0123456789abcdeg-0123456789abcdef-01",
    ] {
        assert!(TraceContext::extract(traceparent, "").is_none(), "{traceparent}");
    }
    let unsampled = TraceContext::extract(" 00-0123456789abcdef0123456789abcdef-0123456789abcdef-02 ", "").unwrap();
    assert!(!unsampled.sampled);
    let context = TraceContext::extract(
        "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        "vendor=state",
    )
    .unwrap();
    let old = capture();
    {
        let _guard = attach(Some(context.clone()));
        assert_eq!(capture(), Some(context.clone()));
    }
    assert_eq!(capture(), old);
    assert_eq!(
        TraceContext::extract(&context.traceparent(), context.tracestate()),
        Some(context.clone())
    );
    // An overlong or header-splitting tracestate is vendor data: it is dropped and the trace is kept.
    for tracestate in [
        "vendor=".to_string() + &"x".repeat(600),
        "vendor=a\r\nX-Injected: 1".into(),
    ] {
        let kept = TraceContext::extract(&context.traceparent(), &tracestate).expect("the traceparent survives");
        assert_eq!((kept.trace_id, kept.span_id), (context.trace_id, context.span_id));
        assert_eq!(kept.tracestate(), "");
    }
}

#[test]
fn configuration_defaults_to_roots_and_warns_about_what_it_does_not_use() {
    assert_eq!(Config::from_conf("<moqui-conf/>").sample_ratio, 0.0);
    let config = Config::from_conf(
        r#"<moqui-conf><telemetry sample-ratio="all" interval-seconds="5"/><server-stats stats-skip-condition="true"/></moqui-conf>"#,
    );
    assert_eq!(config.sample_ratio, 0.0, "an unparsable ratio keeps the default");
    assert_eq!(config.interval, Duration::from_secs(5));
    for part in ["sample-ratio [all]", "interval-seconds is 5", "stats-skip-condition"] {
        assert!(
            config.warnings.iter().any(|warning| warning.contains(part)),
            "{part}: {:?}",
            config.warnings
        );
    }
    assert!(
        Config::from_conf(r#"<moqui-conf><telemetry sample-ratio="0.5" interval-seconds="60"/></moqui-conf>"#)
            .warnings
            .is_empty()
    );
}

#[test]
fn the_decision_cache_forgets_the_oldest_when_full_and_keeps_recent_entries() {
    let mut recent = Recent::default();
    let start = Instant::now();
    for at in 0..MAX_DECISIONS + 10 {
        recent.insert(
            &format!("trace-{at}"),
            at % 2 == 0,
            start + Duration::from_millis(at as u64),
        );
    }
    assert_eq!(recent.values.len(), MAX_DECISIONS);
    assert_eq!(recent.get("trace-0"), None, "the oldest goes first");
    assert_eq!(recent.get("trace-10"), Some(true));
    assert_eq!(recent.get(&format!("trace-{}", MAX_DECISIONS + 9)), Some(false));
    recent.insert("trace-10", false, start + Duration::from_millis(50_000));
    recent.expire(start + RECENT_AGE + Duration::from_millis(20));
    assert_eq!(recent.get("trace-12"), None, "expired");
    assert_eq!(recent.get("trace-30"), Some(true));
    assert_eq!(
        recent.get("trace-10"),
        Some(false),
        "a key inserted again keeps its newer value"
    );
}

#[test]
fn a_store_that_persists_part_of_a_batch_counts_the_rest_failed_with_one_log_line() {
    struct Partial;
    impl Exporter for Partial {
        fn export(&self, _: &str, documents: Vec<Document>) -> Result<usize, Error> {
            // As the search facade does after its retries: the first reason, once for the batch.
            note_write_error("2 of 3 otel_logs documents not persisted; first: document b: bad record");
            Ok(documents.len() - 2)
        }
    }
    struct Down;
    impl Exporter for Down {
        fn export(&self, _: &str, _: Vec<Document>) -> Result<usize, Error> {
            Err(Error::new("connection refused"))
        }
    }
    struct Panicking;
    impl Exporter for Panicking {
        fn export(&self, _: &str, _: Vec<Document>) -> Result<usize, Error> {
            panic!("exporter fixture panic")
        }
    }
    let (shared, _receiver) = admission_shared();
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        export_batch(
            &shared,
            &Partial,
            "otel_logs",
            vec![Document::default(); 3],
            true,
            &mut Recent::default(),
        );
    });
    let counters = |shared: &Shared| {
        let counters = &shared.counters;
        (
            counters.exported.load(Ordering::Relaxed),
            counters.dropped.load(Ordering::Relaxed),
            counters.failed.load(Ordering::Relaxed),
        )
    };
    assert_eq!(counters(&shared), (1, 2, 2));
    {
        let lines = lock(&lines);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("first: document b: bad record"), "{lines:?}");
    }
    // A store that is down, and an exporter that panics, cost their batch only; the worker goes on.
    export_batch(
        &shared,
        &Down,
        "otel_logs",
        vec![Document::default(); 4],
        true,
        &mut Recent::default(),
    );
    export_batch(
        &shared,
        &Panicking,
        "otel_spans",
        vec![Document::default(); 2],
        true,
        &mut Recent::default(),
    );
    assert_eq!(counters(&shared), (1, 8, 8));
}

#[test]
fn fingerprint_ignores_parameters_and_line_shifts() {
    assert_eq!(
        error_fingerprint("QueryError", "order 123 failed", "service(foo.js:12:2)"),
        error_fingerprint("QueryError", "order 988 failed", "service(foo.js:99:5)")
    );
    assert_ne!(
        error_fingerprint("QueryError", "order 123 failed", "service(foo.js:12:2)"),
        error_fingerprint("AccessError", "order 123 failed", "service(foo.js:12:2)")
    );
}

#[test]
fn error_groups_keep_source_and_service_boundaries_but_merge_instances() {
    let error = |source: &str, service: &str, instance: &str| {
        error_document(&Document::from_iter([
            ("source.name".into(), Value::string(source)),
            ("service.name".into(), Value::string(service)),
            ("service.instance.id".into(), Value::string(instance)),
            ("exception.type".into(), Value::string("QueryError")),
            ("exception.message".into(), Value::string("order 42 failed")),
        ]))
    };
    assert_eq!(
        text(&error("a", "service", "one"), "fingerprint"),
        text(&error("a", "service", "two"), "fingerprint")
    );
    assert_ne!(
        text(&error("a", "service", "one"), "fingerprint"),
        text(&error("b", "service", "one"), "fingerprint")
    );
    assert_ne!(
        text(&error("a", "service", "one"), "fingerprint"),
        text(&error("a", "other", "one"), "fingerprint")
    );
}

#[test]
fn sql_literals_are_redacted() {
    assert_eq!(
        redact_sql("SELECT * FROM x WHERE name='secret''value' AND amount=123.4"),
        "SELECT * FROM x WHERE name=? AND amount=?"
    );
    assert!(!redact_sql("SELECT $tag$private secret$tag$, $1 -- credentials\n /* hidden */ 1").contains("secret"));
    assert!(redact_sql("SELECT $tag$private secret$tag$, $1 -- credentials\n /* hidden */ 1").contains("$1"));
    assert!(!redact_sql("SELECT 1 -- private secret").contains("secret"));
    assert!(!redact_text("Authorization: Bearer password123 password='another secret'").contains("password123"));
    assert!(!redact_text("Authorization: Bearer password123 password='another secret'").contains("another secret"));
    // the whole value of an authorization, whatever its scheme, and only that line or quoted text
    assert_eq!(
        redact_text("Authorization: Basic dXNlcjpwYXNz\nAccept: text/plain"),
        "Authorization: \"[redacted]\"\nAccept: text/plain"
    );
    assert_eq!(
        redact_text(r#"{"authorization":"Digest username=x, response=y","status":401}"#),
        r#"{"authorization":"[redacted]","status":401}"#
    );
    assert_eq!(redact_text("token=abc next step"), "token=\"[redacted]\" next step");
    assert!(!sensitive_key("gen_ai.usage.input_tokens"));
    assert!(sensitive_key("access_token"));
}

#[test]
fn legacy_configuration_and_slow_threshold() {
    let config = Config::from_conf(
        r#"<moqui-conf><telemetry sample-ratio="0.2"><artifact type="AT_SERVICE" spans="true" metrics="true"/></telemetry><server-stats><artifact-stats type="AT_SERVICE" persist-hit="false" persist-bin="true"/></server-stats></moqui-conf>"#,
    );
    assert_eq!(config.sample_ratio, 0.2);
    assert_eq!(config.artifact_types["AT_SERVICE"], (true, true));
    let mut stats = RunningStats::default();
    for _ in 0..50 {
        assert!(!stats.record(0.1));
    }
    assert!(stats.record(1.1));
}

#[test]
fn json_ingest_keeps_valid_records_and_redacts_attributes() {
    let input = serde_json::json!({"resourceSpans":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"demo"}},{"key":"authorization","value":{"stringValue":"secret"}}]},"scopeSpans":[{"spans":[
        {"traceId":"0123456789abcdef0123456789abcdef","spanId":"0123456789abcdef","name":"demo","kind":2,"startTimeUnixNano":"1000000000","endTimeUnixNano":"1100000000","attributes":[{"key":"password","value":{"stringValue":"hidden"}},{"key":"safe","value":{"stringValue":"yes"}}]},
        {"traceId":"invalid","spanId":"invalid"}
    ]}]}]});
    let result = ingest::Decoder::default()
        .decode(
            ingest::Signal::Traces,
            "application/json",
            &serde_json::to_vec(&input).unwrap(),
            "authenticated",
        )
        .unwrap();
    assert_eq!(result.documents.len(), 1);
    assert_eq!(result.rejected, 1);
    let record = &result.documents[0];
    assert_eq!(text(record, "service.name"), "demo");
    assert_eq!(text(record, "source.name"), "authenticated");
    let Value::Map(attributes) = &record["attributes"] else {
        panic!("expected attributes")
    };
    assert_eq!(text(attributes, "safe"), "yes");
    assert!(!record.contains_key("password"));
    assert!(!record.contains_key("authorization"));
    assert_eq!(number(record, "duration_nano"), 100_000_000.0);
}

#[test]
fn cumulative_ingest_handles_resets_and_out_of_order_points() {
    let decoder = ingest::Decoder::default();
    let request = |start: &str, time: &str, value: i64| {
        serde_json::to_vec(&serde_json::json!({"resourceMetrics":[{"scopeMetrics":[{"metrics":[{"name":"jobs","sum":{"aggregationTemporality":2,"dataPoints":[{"startTimeUnixNano":start,"timeUnixNano":time,"asInt":value.to_string()}]}}]}]}]})).unwrap()
    };
    let first = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("1", "1000000000", 10),
            "source",
        )
        .unwrap();
    let second = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("1", "2000000000", 15),
            "source",
        )
        .unwrap();
    assert_eq!(number(&first.documents[0], "sum"), 10.0);
    assert_eq!(number(&second.documents[0], "sum"), 5.0);
    let reset = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("2", "3000000000", 2),
            "source",
        )
        .unwrap();
    assert_eq!(number(&reset.documents[0], "sum"), 2.0);
    let late = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("2", "2000000000", 3),
            "source",
        )
        .unwrap();
    assert!(late.documents.is_empty());
    assert_eq!(late.rejected, 1);
}

#[test]
fn old_cumulative_first_points_establish_a_visible_baseline() {
    let decoder = ingest::Decoder::default();
    let request = |time: &str, value: i64| {
        serde_json::to_vec(&serde_json::json!({"resourceMetrics":[{"scopeMetrics":[{"metrics":[{"name":"old-counter","sum":{"aggregationTemporality":2,"dataPoints":[{"startTimeUnixNano":"1","timeUnixNano":time,"asInt":value.to_string()}]}}]}]}]})).unwrap()
    };
    let first = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("120000000000", 1000),
            "source",
        )
        .unwrap();
    assert!(first.documents.is_empty());
    assert_eq!(first.rejected, 1);
    assert!(first.message.contains("baseline"));
    let next = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("121000000000", 1005),
            "source",
        )
        .unwrap();
    assert_eq!(next.documents.len(), 1);
    assert_eq!(number(&next.documents[0], "sum"), 5.0);
}

#[test]
fn cumulative_histogram_extremes_are_only_kept_for_fresh_intervals() {
    let decoder = ingest::Decoder::default();
    let request = |start: &str, time: &str, count: u64, sum: f64, min: f64, max: f64| {
        serde_json::to_vec(&serde_json::json!({"resourceMetrics":[{"scopeMetrics":[{"metrics":[{"name":"hist","histogram":{"aggregationTemporality":2,"dataPoints":[{"startTimeUnixNano":start,"timeUnixNano":time,"count":count.to_string(),"sum":sum,"min":min,"max":max,"explicitBounds":[10],"bucketCounts":[count.to_string(),"0"]}]}}]}]}]})).unwrap()
    };
    let first = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("1", "1000000000", 2, 4.0, 1.0, 3.0),
            "source",
        )
        .unwrap();
    assert_eq!(number(&first.documents[0], "min"), 1.0);
    let next = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("1", "2000000000", 3, 8.0, 1.0, 4.0),
            "source",
        )
        .unwrap();
    assert!(!next.documents[0].contains_key("min"));
    assert!(!next.documents[0].contains_key("max"));
    let reset = decoder
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &request("2", "3000000000", 1, 5.0, 5.0, 5.0),
            "source",
        )
        .unwrap();
    assert_eq!(number(&reset.documents[0], "min"), 5.0);
}

#[test]
fn a_rollup_at_its_limit_of_series_goes_on_with_those_it_has() {
    let point = |series: &str, start: i64| {
        Document::from_iter([
            ("series_fingerprint".into(), Value::string(series)),
            ("bucket_start".into(), Value::I64(start)),
            ("count".into(), Value::I64(1)),
            ("sum".into(), Value::F64(1.0)),
        ])
    };
    let input = vec![
        point("a", 0),
        point("b", 0),
        point("c", 60_000),
        point("a", 120_000),
        point("b", 120_000),
    ];
    let result = maintenance::rollup_limited(input, "hour", 3_600_000, 2).unwrap();
    let totals: Vec<(String, f64)> = result
        .iter()
        .map(|document| (text(document, "series_fingerprint"), number(document, "count")))
        .collect();
    assert_eq!(totals, [("a".to_string(), 2.0), ("b".to_string(), 2.0)]);
}

#[test]
fn histogram_rollups_preserve_totals_and_ids_on_retry() {
    let point = |start: i64, sum: f64, buckets: Vec<i64>| {
        Document::from_iter([
            ("series_fingerprint".into(), Value::string("series")),
            ("bucket_start".into(), Value::I64(start)),
            ("count".into(), Value::I64(2)),
            ("sum".into(), Value::F64(sum)),
            ("min".into(), Value::F64(sum / 4.0)),
            ("max".into(), Value::F64(sum / 2.0)),
            ("bounds".into(), Value::List(vec![Value::F64(0.1), Value::F64(1.0)])),
            (
                "buckets".into(),
                Value::List(buckets.into_iter().map(Value::I64).collect()),
            ),
        ])
    };
    let input = vec![point(60_000, 0.5, vec![1, 1, 0]), point(120_000, 1.0, vec![0, 1, 1])];
    let result = maintenance::rollup_documents(input.clone(), "hour", 3_600_000).unwrap();
    assert_eq!(
        result,
        maintenance::rollup_documents(input.clone(), "hour", 3_600_000).unwrap()
    );
    assert_eq!(result.len(), 1);
    assert_eq!(text(&result[0], "_id"), "series:hour:0");
    assert_eq!(number(&result[0], "count"), 4.0);
    assert_eq!(number(&result[0], "sum"), 1.5);
    let (bounds, counts) = maintenance::merge_histogram_buckets(&input).unwrap();
    assert_eq!(counts, vec![1, 2, 1]);
    assert_eq!(maintenance::histogram_percentile(&bounds, &counts, 0.5), Some(0.55));
    let mut incompatible = input.clone();
    incompatible[1].insert("bounds".into(), Value::List(vec![Value::F64(0.2), Value::F64(1.0)]));
    assert!(maintenance::merge_histogram_buckets(&incompatible).is_err());
    assert!(maintenance::rollup_documents(incompatible, "hour", 3_600_000).is_err());
}

#[cfg(feature = "telemetry")]
mod enabled {
    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<Vec<(String, Document)>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, Error> {
            let count = documents.len();
            lock(&self.0).extend(documents.into_iter().map(|document| (index.to_string(), document)));
            Ok(count)
        }
    }

    fn telemetry(sample_ratio: f64) -> (Telemetry, Arc<Memory>) {
        let telemetry = Telemetry::from_conf(
            // every root stored, as these tests count them; the volume rules have their own tests
            &format!("<moqui-conf><telemetry sample-ratio=\"{sample_ratio}\" root-sample-ratio=\"1\"/></moqui-conf>"),
            Resource::default(),
        );
        let memory = Arc::new(Memory::default());
        telemetry.set_exporter(memory.clone());
        (telemetry, memory)
    }

    #[test]
    fn received_metrics_show_on_the_prometheus_text() {
        let (telemetry, _memory) = telemetry(0.0);
        let decoded = super::ingest::Decoder::default()
            .decode(
                super::ingest::Signal::Metrics,
                "application/json",
                br#"{"resourceMetrics":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"edge-app"}}]},
                    "scopeMetrics":[{"metrics":[{"name":"queue.depth","gauge":{"dataPoints":[{"timeUnixNano":"1000000000","asDouble":4}]}}]}]}]}"#,
                "edge",
            )
            .unwrap();
        telemetry.try_ingest(decoded.index, decoded.documents).unwrap();
        let text = telemetry.prometheus_text().unwrap();
        assert!(
            text.contains("queue_depth{service_name=\"edge-app\",source=\"edge\"} 4\n"),
            "{text}"
        );
    }

    #[test]
    fn statement_children_keep_a_local_parents_decision_but_not_a_callers_flag() {
        let (telemetry, _memory) = telemetry(0.0);
        let sampled = telemetry.start_sampled_root("frame", SpanKind::Internal);
        let parent = sampled.context().unwrap();
        assert!(parent.local && parent.sampled);
        let child = telemetry.start_child_span("sql", SpanKind::Client, parent);
        assert!(child.context().unwrap().sampled, "a sampled frame keeps its statements");
        let unsampled = telemetry.start_span("frame", SpanKind::Internal, None);
        let child = telemetry.start_child_span("sql", SpanKind::Client, unsampled.context().unwrap());
        assert!(!child.context().unwrap().sampled);
        let caller = TraceContext::extract("00-0123456789abcdef0123456789abcdef-0123456789abcdef-01", "").unwrap();
        assert!(!caller.local);
        let child = telemetry.start_child_span("sql", SpanKind::Client, caller);
        assert!(
            !child.context().unwrap().sampled,
            "a caller's sampled flag does not turn on tracing"
        );
    }

    #[test]
    fn sdk_tree_log_correlation_and_delta_metrics() {
        let (telemetry, memory) = telemetry(1.0);
        let root = telemetry.start_span("request", SpanKind::Server, None);
        let context = root.context().unwrap();
        {
            let _guard = attach(Some(context.clone()));
            let child = telemetry.start_span("service", SpanKind::Internal, None);
            assert_eq!(child.context().unwrap().trace_id, context.trace_id);
            {
                let _guard = attach(child.context());
                telemetry.record_log(LogRecord::new(17, "ERROR", "correlated"));
            }
            child.finish();
        }
        root.finish();
        telemetry.record_duration("http.server.request.duration", 0.1, Document::default());
        telemetry.record_duration("http.server.request.duration", 0.2, Document::default());
        telemetry.flush();
        let first = lock(&memory.0).clone();
        let spans: Vec<_> = first.iter().filter(|(index, _)| index == "otel_spans").collect();
        assert_eq!(spans.len(), 2);
        let child = spans
            .iter()
            .find(|(_, document)| text(document, "name") == "service")
            .unwrap();
        assert_eq!(text(&child.1, "parent_span_id"), context.span_id.to_string());
        assert!(first
            .iter()
            .any(|(index, document)| index == "otel_logs" && context.trace_id == text(document, "trace_id")));
        let metrics: Vec<_> = first.iter().filter(|(index, _)| index == "otel_metrics").collect();
        assert_eq!(metrics.len(), 1, "{first:?}");
        assert_eq!(number(&metrics[0].1, "count"), 2.0);
        assert!((number(&metrics[0].1, "sum") - 0.3).abs() < 0.000001);
        telemetry.flush();
        assert_eq!(
            lock(&memory.0)
                .iter()
                .filter(|(index, _)| index == "otel_metrics")
                .count(),
            1
        );
    }

    #[test]
    fn unsampled_request_is_retained_and_error_promotes_children() {
        let (telemetry, memory) = telemetry(0.0);
        let root = telemetry.start_span("normal", SpanKind::Server, None);
        let child = telemetry.start_span("discarded", SpanKind::Internal, root.context());
        child.finish();
        root.finish();
        let root = telemetry.start_span("failed", SpanKind::Server, None);
        let mut child = telemetry.start_span("error", SpanKind::Internal, root.context());
        child.set_error("failure 42");
        child.finish();
        root.finish();
        telemetry.flush();
        let entries = lock(&memory.0);
        let spans: Vec<_> = entries
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| text(document, "name"))
            .collect();
        assert_eq!(spans.len(), 3);
        assert!(!spans.contains(&"discarded".to_string()));
        assert!(spans.contains(&"error".to_string()));
        assert_eq!(entries.iter().filter(|(index, _)| index == "otel_errors").count(), 1);
    }

    #[test]
    fn failed_export_does_not_fail_recording() {
        struct Failing;
        impl Exporter for Failing {
            fn export(&self, _: &str, _: Vec<Document>) -> Result<usize, Error> {
                Err(Error::new("offline"))
            }
        }
        let telemetry = Telemetry::from_conf(
            r#"<moqui-conf><telemetry root-sample-ratio="1"/></moqui-conf>"#,
            Resource::default(),
        );
        telemetry.set_exporter(Arc::new(Failing));
        telemetry
            .start_span("business succeeded", SpanKind::Server, None)
            .finish();
        telemetry.flush();
        assert!(telemetry.counters().failed > 0);
        assert!(telemetry.counters().dropped > 0);
    }

    #[test]
    fn suppressed_artifact_and_descendants_emit_nothing_but_request_survives() {
        let (telemetry, memory) = telemetry(1.0);
        let request = telemetry.start_span("request", SpanKind::Server, None);
        let mut artifact = telemetry.start_span("private", SpanKind::Internal, request.context());
        artifact.suppress();
        {
            let _suppressed = suppress();
            telemetry
                .start_span("child", SpanKind::Internal, artifact.context())
                .finish();
            telemetry.record_duration("moqui.artifact.duration", 0.1, Document::default());
            telemetry.record_log(LogRecord::new(9, "INFO", "suppressed"));
        }
        artifact.finish();
        request.finish();
        telemetry.flush();
        let documents = lock(&memory.0);
        assert_eq!(documents.len(), 1, "{documents:?}");
        assert_eq!(text(&documents[0].1, "name"), "request");
    }

    #[test]
    fn disabled_configuration_starts_no_workers_or_providers() {
        let telemetry = Telemetry::from_conf(
            "<moqui-conf><telemetry enabled=\"false\"/></moqui-conf>",
            Resource::default(),
        );
        assert!(telemetry.sdk.is_none());
        assert!(lock(&telemetry.worker).is_none());
        assert!(telemetry
            .start_span("disabled", SpanKind::Server, None)
            .context()
            .is_none());
        telemetry.flush();
        assert_eq!(telemetry.counters().queued, 0);
    }

    #[test]
    fn binding_the_cluster_identity_updates_all_signal_resources() {
        let (telemetry, memory) = telemetry(1.0);
        telemetry.set_instance_id("cluster-instance".to_string());
        telemetry.start_span("identified", SpanKind::Server, None).finish();
        telemetry.record_log(LogRecord::new(9, "INFO", "identified"));
        telemetry.record_duration("http.server.request.duration", 0.1, Document::default());
        telemetry.flush();
        assert_eq!(telemetry.resource().instance_id, "cluster-instance");
        for (_, document) in lock(&memory.0).iter() {
            assert_eq!(text(document, "service.instance.id"), "cluster-instance");
            assert_eq!(document.get("moqui.identity.uncertain"), Some(&Value::Bool(false)));
        }
    }

    #[test]
    fn oversized_ingest_batches_are_rejected_without_entering_the_queue() {
        let (telemetry, _) = telemetry(1.0);
        assert!(telemetry
            .try_ingest("otel_logs", vec![Document::default(); MAX_QUEUE + 1])
            .is_err());
        assert_eq!(telemetry.counters().queued, 0);
        assert_eq!(telemetry.counters().dropped, (MAX_QUEUE + 1) as u64);
        assert_eq!(telemetry.shared.queued_records.load(Ordering::Relaxed), 0);
        assert_eq!(telemetry.shared.queued_bytes.load(Ordering::Relaxed), 0);
    }

    /// The totals of received metrics on `/metrics` hold what the queue took: a refused batch is sent again.
    #[test]
    fn received_totals_count_the_points_the_queue_took() {
        let (telemetry, _) = telemetry(1.0);
        let point: Document = [
            ("series_fingerprint", Value::string("jobs")),
            ("name", Value::string("jobs")),
            ("aggregation", Value::string("sum")),
            ("sum", Value::F64(2.0)),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
        telemetry.try_ingest("otel_metrics", vec![point.clone()]).unwrap();
        assert!(telemetry
            .try_ingest("otel_metrics", vec![point; MAX_QUEUE + 1])
            .is_err());
        let received = lock(&telemetry.shared.received);
        assert_eq!(received.series().map(|series| series.value).collect::<Vec<_>>(), [2.0]);
    }

    #[test]
    fn shutdown_exports_final_sdk_batches_without_an_explicit_flush() {
        let (telemetry, memory) = telemetry(1.0);
        telemetry.start_span("last request", SpanKind::Server, None).finish();
        telemetry.record_log(LogRecord::new(9, "INFO", "last log"));
        telemetry.record_duration("http.server.request.duration", 0.25, Document::default());
        telemetry.shutdown();
        let documents = lock(&memory.0);
        for index in ["otel_spans", "otel_logs", "otel_metrics"] {
            assert!(
                documents.iter().any(|(stored, _)| stored == index),
                "missing {index}: {documents:?}"
            );
        }
        assert!(lock(&telemetry.worker).is_none());
    }

    #[test]
    fn simultaneous_factory_access_shares_one_provider() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let factory = Arc::clone(&factory);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    for_factory(&factory)
                })
            })
            .collect();
        let providers: Vec<_> = threads.into_iter().map(|thread| thread.join().unwrap()).collect();
        assert!(providers.iter().all(|provider| Arc::ptr_eq(&providers[0], provider)));
    }

    #[test]
    fn suppressed_sdk_spans_do_not_exhaust_raw_queue_reservations() {
        let (telemetry, memory) = telemetry(0.0);
        for _ in 0..MAX_QUEUE + 32 {
            let mut span = telemetry.start_span("suppressed", SpanKind::Internal, None);
            span.suppress();
            span.finish();
        }
        telemetry
            .start_span("root after suppression", SpanKind::Server, None)
            .finish();
        telemetry.flush();
        assert_eq!(telemetry.shared.queued_records.load(Ordering::Relaxed), 0);
        assert_eq!(telemetry.shared.queued_bytes.load(Ordering::Relaxed), 0);
        assert_eq!(telemetry.counters().dropped, 0);
        let spans: Vec<_> = lock(&memory.0)
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .cloned()
            .collect();
        assert_eq!(spans.len(), 1);
        assert_eq!(text(&spans[0].1, "name"), "root after suppression");
    }

    #[test]
    fn moving_owned_attributes_preserves_credential_redaction() {
        let (telemetry, memory) = telemetry(1.0);
        let mut root = telemetry.start_span("privacy", SpanKind::Server, None);
        root.set_attribute("safe", Value::string("password=private-span-value"));
        root.finish();
        telemetry.record_duration(
            "privacy.duration",
            0.1,
            Document::from_iter([(
                "moqui.artifact.name".into(),
                Value::string("password=private-label-value"),
            )]),
        );
        telemetry.record_log(LogRecord::new(9, "INFO", "password=private-log-value"));
        telemetry.flush();
        let rendered = format!("{:?}", lock(&memory.0));
        for secret in ["private-span-value", "private-label-value", "private-log-value"] {
            assert!(!rendered.contains(secret), "{secret}");
        }
        assert!(rendered.contains("redacted"));
    }

    #[test]
    fn protobuf_and_json_have_the_same_span_shape() {
        use opentelemetry_proto::tonic::{
            collector::trace::v1::ExportTraceServiceRequest,
            trace::v1::{ResourceSpans, ScopeSpans, Span as ProtoSpan},
        };
        use prost::Message;
        let request = ExportTraceServiceRequest {
            resource_spans: vec![ResourceSpans {
                scope_spans: vec![ScopeSpans {
                    spans: vec![ProtoSpan {
                        trace_id: vec![1; 16],
                        span_id: vec![2; 8],
                        name: "protobuf".into(),
                        kind: 2,
                        start_time_unix_nano: 1_000_000_000,
                        end_time_unix_nano: 1_100_000_000,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        let decoder = ingest::Decoder::default();
        let protobuf = decoder
            .decode(
                ingest::Signal::Traces,
                "application/x-protobuf",
                &request.encode_to_vec(),
                "source",
            )
            .unwrap();
        let json = decoder
            .decode(
                ingest::Signal::Traces,
                "application/json",
                &serde_json::to_vec(&request).unwrap(),
                "source",
            )
            .unwrap();
        assert_eq!(protobuf.documents, json.documents);
        assert_eq!(protobuf.documents.len(), 1);
    }

    #[test]
    fn an_incoming_sampled_flag_keeps_the_trace_but_not_the_decision() {
        for (ratio, flag, sampled) in [(0.0, "01", false), (1.0, "00", true)] {
            let (telemetry, memory) = telemetry(ratio);
            let parent = TraceContext::extract(
                &format!("00-0123456789abcdef0123456789abcdef-0123456789abcdef-{flag}"),
                "",
            )
            .unwrap();
            let span = telemetry.start_span("request", SpanKind::Server, Some(parent.clone()));
            let context = span.context().unwrap();
            assert_eq!(context.trace_id, parent.trace_id);
            assert_eq!(context.sampled, sampled, "ratio {ratio}, flag {flag}");
            span.finish();
            telemetry.flush();
            let entries = lock(&memory.0);
            let root = entries.iter().find(|(index, _)| index == "otel_spans").unwrap();
            assert_eq!(text(&root.1, "parent_span_id"), parent.span_id.to_string());
            assert_eq!(root.1.get("sampled"), Some(&Value::Bool(sampled)));
            drop(entries);
            telemetry.shutdown();
        }
    }

    #[test]
    fn an_error_that_ends_after_its_unsampled_root_is_kept() {
        let (telemetry, memory) = telemetry(0.0);
        let root = telemetry.start_span("request", SpanKind::Server, None);
        let late = telemetry.start_span("late success", SpanKind::Internal, root.context());
        let mut failed = telemetry.start_span("late failure", SpanKind::Internal, root.context());
        root.finish();
        telemetry.flush();
        late.finish();
        failed.set_error("queued work failed");
        failed.finish();
        telemetry.flush();
        let entries = lock(&memory.0);
        let names: Vec<_> = entries
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| text(document, "name"))
            .collect();
        assert!(names.contains(&"request".to_string()), "{names:?}");
        assert!(names.contains(&"late failure".to_string()), "{names:?}");
        assert!(!names.contains(&"late success".to_string()), "{names:?}");
        drop(entries);
        telemetry.shutdown();
    }

    fn entered(ratio: &str) -> (crate::context::ExecutionContext, Arc<Telemetry>, Arc<Memory>) {
        let context = crate::context::ExecutionContextFactory::test_context_with_conf(&format!(
            "<moqui-conf><telemetry sample-ratio=\"{ratio}\"/></moqui-conf>"
        ));
        let telemetry = for_factory(context.factory());
        let memory = Arc::new(Memory::default());
        telemetry.set_exporter(memory.clone());
        (context, telemetry, memory)
    }

    /// The runtime gauges (plans/archive/Tools-Fancy.md B3) are registered once however often the host asks, and the
    /// filesystem gauges are one series per mount point when the conf allows the attribute.
    #[test]
    fn the_runtime_gauges_are_registered_once() {
        let context = crate::context::ExecutionContextFactory::test_context_with_conf(
            r#"<moqui-conf><telemetry sample-ratio="1">
                <metric name="system.filesystem.utilization" attributes="system.filesystem.mountpoint"/>
                </telemetry></moqui-conf>"#,
        );
        let telemetry = for_factory(context.factory());
        telemetry.set_exporter(Arc::new(Memory::default()));
        assert_eq!(telemetry.gauge_count(), 0);
        super::super::register_runtime_gauges(context.factory());
        let registered = telemetry.gauge_count();
        assert!(registered >= 19, "{registered}");
        super::super::register_runtime_gauges(context.factory());
        assert_eq!(telemetry.gauge_count(), registered);
        let text = telemetry.prometheus_text().expect("the SDK collects");
        for name in [
            "moqui_service_pool_active",
            "moqui_service_pool_queued",
            "moqui_request_pool_busy",
            "moqui_request_queue_depth",
        ] {
            let lines = text
                .lines()
                .filter(|line| *line == format!("# TYPE {name} gauge"))
                .count();
            assert_eq!(lines, 1, "{name}\n{text}");
        }
        // what Linux reports; elsewhere a reading that is missing records nothing
        if cfg!(target_os = "linux") {
            for name in [
                "system_cpu_load_average_1m",
                "system_cpu_load_average_5m",
                "moqui_system_cpu_load_utilization",
                "process_memory_usage",
                "moqui_process_memory_utilization",
                "system_linux_memory_available",
                "process_thread_count",
                "process_unix_file_descriptor_count",
            ] {
                assert!(text.contains(&format!("# TYPE {name}")), "{name}\n{text}");
            }
        }
        if cfg!(unix) {
            assert!(
                text.contains("system_filesystem_utilization{system_filesystem_mountpoint=\"/"),
                "{text}"
            );
        }
        telemetry.shutdown();
    }

    /// An error is marked on the frames it was added under, not on frames popped after it, and the request counts
    /// once in its error group however many of its spans carry it.
    #[test]
    fn one_failing_request_adds_one_to_its_error_group() {
        let (context, telemetry, memory) = entered("1");
        {
            let _entered = context.enter();
            let mut root = telemetry.start_span("request", SpanKind::Server, None);
            {
                let _trace = attach(root.context());
                context.push("AT_SERVICE", "outer", "view");
                context.push("AT_SERVICE", "failing", "view");
                context.message().add_error("order 42 could not be shipped");
                context.pop().unwrap();
                context.push("AT_SERVICE", "later sibling", "view");
                context.pop().unwrap();
                context.pop().unwrap();
            }
            root.set_error("order 42 could not be shipped");
            root.finish();
        }
        telemetry.flush();
        let entries = lock(&memory.0);
        let status = |name: &str| {
            entries
                .iter()
                .find(|(index, document)| index == "otel_spans" && text(document, "name") == name)
                .map(|(_, document)| text(document, "status_code"))
                .unwrap_or_else(|| panic!("no span {name}: {entries:?}"))
        };
        assert_eq!(status("failing"), "ERROR");
        assert_eq!(status("outer"), "ERROR");
        assert_ne!(status("later sibling"), "ERROR");
        assert_eq!(
            entries.iter().filter(|(index, _)| index == "otel_errors").count(),
            1,
            "{entries:?}"
        );
        drop(entries);
        telemetry.shutdown();
    }

    /// A client's crash, ANR and page error are grouped into `otel_errors` as a server's errors are: by their type
    /// (an ANR, which has none, by its event name), with the client's source.
    #[test]
    fn client_crashes_anrs_and_page_errors_are_grouped_as_errors() {
        let (telemetry, memory) = telemetry(0.0);
        let decoded = super::ingest::Decoder::default()
            .decode(
                super::ingest::Signal::Logs,
                "application/json",
                br#"{"resourceLogs":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"shell"}}]},
                    "scopeLogs":[{"logRecords":[
                    {"timeUnixNano":"1000000000","eventName":"app.crash","attributes":[{"key":"exception.type","value":{"stringValue":"java.lang.IllegalStateException"}}]},
                    {"timeUnixNano":"1000000000","eventName":"app.crash","attributes":[{"key":"exception.type","value":{"stringValue":"java.lang.IllegalStateException"}}]},
                    {"timeUnixNano":"1000000000","eventName":"device.anr","attributes":[{"key":"thread.name","value":{"stringValue":"main"}}]},
                    {"timeUnixNano":"1000000000","eventName":"moqui.undo","attributes":[{"key":"moqui.undo.of","value":{"stringValue":"archive"}}]},
                    {"timeUnixNano":"1000000000","body":{"stringValue":"x is undefined"},"attributes":[{"key":"exception.type","value":{"stringValue":"TypeError"}},{"key":"exception.message","value":{"stringValue":"x is undefined"}}]}
                    ]}]}]}"#,
                "app",
            )
            .unwrap();
        telemetry.try_ingest(decoded.index, decoded.documents).unwrap();
        telemetry.flush();
        let entries = lock(&memory.0);
        let kinds: Vec<String> = entries
            .iter()
            .filter(|(index, _)| index == "otel_errors")
            .map(|(_, document)| text(document, "exception.type"))
            .collect();
        assert_eq!(kinds.len(), 4, "{entries:?}");
        let fingerprints: std::collections::HashSet<String> = entries
            .iter()
            .filter(|(index, _)| index == "otel_errors")
            .map(|(_, document)| text(document, "fingerprint"))
            .collect();
        assert_eq!(
            fingerprints.len(),
            3,
            "two crashes of one type are one group: {kinds:?}"
        );
        for kind in ["java.lang.IllegalStateException", "device.anr", "TypeError"] {
            assert!(kinds.iter().any(|seen| seen == kind), "{kind}: {kinds:?}");
        }
        drop(entries);
        telemetry.shutdown();
    }

    /// A validation error is written as a `moqui.form.validation` event when its frame ends, with its form (the
    /// service), field and rule and never its message; with the level below `interaction` nothing is written, nor in a
    /// request for a private path.
    #[test]
    fn a_validation_error_is_a_form_validation_event_with_its_field_and_rule() {
        let written = |level: &str, path: &str| {
            let context = crate::context::ExecutionContextFactory::test_context_with_conf(&format!(
                r#"<moqui-conf><telemetry sample-ratio="1"><client level="{level}">
                <event name="moqui.form.validation" level="interaction"
                       attributes="moqui.form.name,moqui.form.field,moqui.validation.rule"/>
                </client><private-path path="/apps/village"/></telemetry></moqui-conf>"#
            ));
            let facade = crate::testing::open();
            context.factory().set_entity(facade.clone());
            let telemetry = for_factory(context.factory());
            let memory = Arc::new(Memory::default());
            telemetry.set_exporter(memory.clone());
            {
                let _entered = context.enter();
                let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
                account.set("userId", Value::string("someone"));
                account.set("username", Value::string("someone"));
                account.create(&facade).unwrap();
                crate::user::internal_login_user("someone").unwrap();
                let _web = crate::web::install(Default::default());
                let request = crate::web::WebRequest::new("POST", path);
                crate::web::set_request(Arc::new(request), Default::default());
                context.push("AT_SERVICE", "orders.place#Order", "view");
                context.message().add_validation_error_rule(
                    "",
                    "quantity",
                    "orders.place#Order",
                    "number-range",
                    "Quantity 4711 is more than the 10 in stock",
                );
                context.pop().unwrap();
            }
            telemetry.flush();
            let entries = lock(&memory.0);
            let events: Vec<Document> = entries
                .iter()
                .filter(|(index, document)| {
                    index == "otel_logs" && text(document, "event_name") == "moqui.form.validation"
                })
                .map(|(_, document)| document.clone())
                .collect();
            drop(entries);
            telemetry.shutdown();
            events
        };
        let events = written("interaction", "/apps/orders/place");
        assert_eq!(events.len(), 1, "{events:?}");
        let attributes = match events[0].get("attributes") {
            Some(Value::Map(attributes)) => attributes.clone(),
            other => panic!("no attributes: {other:?}"),
        };
        assert_eq!(
            attributes.get("moqui.form.name"),
            Some(&Value::string("orders.place#Order"))
        );
        assert_eq!(attributes.get("moqui.form.field"), Some(&Value::string("quantity")));
        assert_eq!(
            attributes.get("moqui.validation.rule"),
            Some(&Value::string("number-range"))
        );
        let all = format!("{:?}", events[0]);
        assert!(
            !all.contains("4711") && !all.contains("stock"),
            "the message is not written: {all}"
        );
        assert!(written("error", "/apps/orders/place").is_empty());
        assert!(written("interaction", "/qapps/village/place").is_empty());
    }

    /// An untracked frame (a REST path, a screen's always-actions) has no span or metric of its own, and what runs
    /// under it is a child of its parent. A `track-artifact-hit="false"` screen hides its whole subtree.
    #[test]
    fn untracked_frames_keep_their_children_and_a_suppressed_screen_hides_its_subtree() {
        let (context, telemetry, memory) = entered("1");
        let root_id;
        {
            let _entered = context.enter();
            let root = telemetry.start_span("request", SpanKind::Server, None);
            root_id = root.context().unwrap().span_id;
            {
                let _trace = attach(root.context());
                context.push("AT_REST_PATH", "/moqui/basic/echo", "create");
                context.untrack_hit();
                context.push("AT_SERVICE", "echo.ping#Rest", "create");
                context.pop().unwrap();
                context.pop().unwrap();
                context.push("AT_XML_SCREEN", "component://webroot/screen/webroot/sso.xml", "view");
                context.suppress_descendant_telemetry();
                context.push("AT_SERVICE", "hidden.service", "view");
                context.pop().unwrap();
                context.pop().unwrap();
                context.push("AT_SERVICE", "after.screen", "view");
                context.pop().unwrap();
            }
            root.finish();
        }
        telemetry.flush();
        let entries = lock(&memory.0);
        let spans: Vec<_> = entries
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| (text(document, "name"), text(document, "parent_span_id")))
            .collect();
        let parent = |name: &str| {
            spans
                .iter()
                .find(|(span, _)| span == name)
                .map(|(_, parent)| parent.clone())
        };
        assert_eq!(parent("echo.ping#Rest"), Some(root_id.to_string()), "{spans:?}");
        assert_eq!(parent("after.screen"), Some(root_id.to_string()), "{spans:?}");
        for hidden in [
            "/moqui/basic/echo",
            "component://webroot/screen/webroot/sso.xml",
            "hidden.service",
        ] {
            assert_eq!(parent(hidden), None, "{hidden}: {spans:?}");
        }
        let measured: Vec<_> = entries
            .iter()
            .filter(|(index, document)| index == "otel_metrics" && text(document, "name") == "moqui.artifact.duration")
            .map(|(_, document)| text(document, "moqui.artifact.name"))
            .collect();
        assert!(measured.contains(&"echo.ping#Rest".to_string()), "{measured:?}");
        assert!(!measured.contains(&"hidden.service".to_string()), "{measured:?}");
        assert!(!measured.contains(&"/moqui/basic/echo".to_string()), "{measured:?}");
        drop(entries);
        telemetry.shutdown();
    }
}

#[test]
fn malformed_metrics_are_partial_rejections_and_missing_statistics_stay_unknown() {
    let point = serde_json::json!({"timeUnixNano":"1000000000","asDouble":3.0});
    let mut bad_number = point.clone();
    bad_number["asDouble"] = serde_json::json!("NaN");
    let mut missing = point.clone();
    missing.as_object_mut().unwrap().remove("asDouble");
    let mut overflow = point.clone();
    overflow["timeUnixNano"] = serde_json::json!("18446744073709551615");
    let histogram =
        serde_json::json!({"timeUnixNano":"1000000000","count":"2","bucketCounts":["1","1"],"explicitBounds":[1]});
    let mut bad_count = histogram.clone();
    bad_count["count"] = serde_json::json!("-1");
    let mut mismatch = histogram.clone();
    mismatch["count"] = serde_json::json!("3");
    let mut bad_bound = histogram.clone();
    bad_bound["explicitBounds"] = serde_json::json!(["Infinity"]);
    let input = serde_json::json!({"resourceMetrics":[{"scopeMetrics":[{"metrics":[
        {"name":"valid-and-invalid","gauge":{"dataPoints":[point,bad_number,missing,overflow]}},
        {"name":"missing-histogram-sum","histogram":{"aggregationTemporality":1,"dataPoints":[histogram,bad_count,mismatch,bad_bound]}}
    ]}]}]});
    let result = ingest::Decoder::default()
        .decode(
            ingest::Signal::Metrics,
            "application/json",
            &serde_json::to_vec(&input).unwrap(),
            "source",
        )
        .unwrap();
    assert_eq!(result.documents.len(), 2);
    assert_eq!(result.rejected, 6);
    assert_eq!(number(&result.documents[0], "sum"), 3.0);
    assert!(!result.documents[1].contains_key("sum"));
    assert!(!result.documents[1].contains_key("min"));
    assert!(!result.documents[1].contains_key("max"));
}

#[test]
fn authenticated_source_ids_override_claims_and_isolate_counter_baselines() {
    let input = |time, value| {
        serde_json::to_vec(&serde_json::json!({"resourceMetrics":[{"resource":{"attributes":[{"key":"source.id","value":{"stringValue":"forged"}}]},"scopeMetrics":[{"metrics":[{"name":"scope-counter","sum":{"aggregationTemporality":2,"dataPoints":[{"startTimeUnixNano":"1","timeUnixNano":time,"asInt":value,"attributes":[{"key":"source.id","value":{"stringValue":"forged-again"}}]}]}}]}]}]})).unwrap()
    };
    let decoder = ingest::Decoder::default();
    let first = decoder
        .decode_scoped(
            ingest::Signal::Metrics,
            "application/json",
            &input("1000000000", 10),
            "key-a",
            "same-label",
        )
        .unwrap();
    let other = decoder
        .decode_scoped(
            ingest::Signal::Metrics,
            "application/json",
            &input("2000000000", 20),
            "key-b",
            "same-label",
        )
        .unwrap();
    assert_eq!(text(&first.documents[0], "source.id"), "key-a");
    assert_eq!(text(&other.documents[0], "source.id"), "key-b");
    assert_eq!(text(&other.documents[0], "source.name"), "same-label");
    assert_eq!(number(&other.documents[0], "sum"), 20.0);
    assert_ne!(
        text(&first.documents[0], "series_fingerprint"),
        text(&other.documents[0], "series_fingerprint")
    );
    for key in ["resource", "attributes"] {
        let Value::Map(values) = &other.documents[0][key] else {
            panic!("expected attribute map")
        };
        assert!(!values.contains_key("source.id"));
    }
}

#[test]
fn rollups_do_not_manufacture_missing_sum_or_interval_extremes() {
    let point = |bucket, extra: bool| {
        let mut document = Document::from_iter([
            ("series_fingerprint".into(), Value::string("missing-stat")),
            ("bucket_start".into(), Value::I64(bucket)),
            ("count".into(), Value::I64(1)),
            ("bounds".into(), Value::List(vec![Value::F64(1.0)])),
            ("buckets".into(), Value::List(vec![Value::I64(1), Value::I64(0)])),
        ]);
        if extra {
            for field in ["sum", "min", "max"] {
                document.insert(field.into(), Value::F64(1.0));
            }
        }
        document
    };
    let merged = maintenance::rollup_documents(vec![point(0, true), point(60_000, false)], "hour", 3_600_000).unwrap();
    assert_eq!(number(&merged[0], "count"), 2.0);
    for key in ["sum", "min", "max"] {
        assert!(!merged[0].contains_key(key));
    }
}

#[test]
fn arbitrary_attributes_remain_in_payload_without_colliding_with_typed_resource_columns() {
    let input = serde_json::json!({"resourceLogs":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"resource-service"}},{"key":"service.name.conflict","value":{"stringValue":"opaque"}}]},"scopeLogs":[{"logRecords":[{"timeUnixNano":"1000000000","body":{"stringValue":"fixture"},"attributes":[{"key":"service","value":{"stringValue":"logged-service"}},{"key":"safe","value":{"stringValue":"opaque"}}]}]}]}]});
    let decoded = ingest::Decoder::default()
        .decode(
            ingest::Signal::Logs,
            "application/json",
            &serde_json::to_vec(&input).unwrap(),
            "source",
        )
        .unwrap();
    let document = &decoded.documents[0];
    assert_eq!(text(document, "service.name"), "resource-service");
    assert!(!document.contains_key("service"));
    assert!(!document.contains_key("service.name.conflict"));
    let Value::Map(attributes) = &document["attributes"] else {
        panic!("attributes")
    };
    assert_eq!(text(attributes, "service"), "logged-service");
}

#[cfg(feature = "telemetry")]
#[test]
fn sdk_processors_expose_every_record_to_the_core_queue_and_account_for_overload() {
    struct Blocking {
        entered: std::sync::mpsc::SyncSender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        first: AtomicBool,
        records: AtomicU64,
    }
    impl Exporter for Blocking {
        fn export(&self, _: &str, documents: Vec<Document>) -> Result<usize, Error> {
            if !self.first.swap(true, Ordering::Relaxed) {
                self.entered.send(()).unwrap();
                lock(&self.release).recv_timeout(Duration::from_secs(20)).unwrap();
            }
            self.records.fetch_add(documents.len() as u64, Ordering::Relaxed);
            Ok(documents.len())
        }
    }
    let telemetry = Telemetry::from_conf(
        "<moqui-conf><telemetry sample-ratio=\"0\" root-sample-ratio=\"1\"/></moqui-conf>",
        Resource::default(),
    );
    let (entered, waiting) = std::sync::mpsc::sync_channel(1);
    let (release, blocked) = std::sync::mpsc::channel();
    let exporter = Arc::new(Blocking {
        entered,
        release: Mutex::new(blocked),
        first: AtomicBool::new(false),
        records: AtomicU64::new(0),
    });
    telemetry.set_exporter(exporter.clone());
    telemetry.start_span("first root", SpanKind::Server, None).finish();
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(telemetry.counters().queued, 1, "SDK completion enqueues synchronously");
    let started = Instant::now();
    for at in 0..MAX_QUEUE + 32 {
        if at % 2 == 0 {
            telemetry.start_span("burst root", SpanKind::Server, None).finish();
        } else {
            telemetry.record_log(LogRecord::new(9, "INFO", "burst log"));
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "transport must not block span/log producers"
    );
    let counters = telemetry.counters();
    assert!(counters.queued <= (MAX_QUEUE + 1) as u64);
    assert!(counters.dropped >= 32);
    assert_eq!(
        counters.queued + counters.dropped,
        (MAX_QUEUE + 33) as u64,
        "reserved root capacity can reject ordinary logs earlier; every SDK record is accounted for"
    );
    release.send(()).unwrap();
    telemetry.shutdown();
    assert_eq!(exporter.records.load(Ordering::Relaxed), counters.queued);
    assert_eq!(telemetry.counters().dropped, counters.dropped);
}

fn admission_shared() -> (Shared, mpsc::Receiver<Command>) {
    let (sender, receiver) = mpsc::sync_channel(MAX_QUEUE);
    (
        Shared {
            sender,
            counters: Arc::default(),
            queued_records: AtomicUsize::new(0),
            queued_bytes: AtomicUsize::new(0),
            config: Config::from_conf("<moqui-conf><telemetry/></moqui-conf>"),
            live: arc_swap::ArcSwap::from_pointee(Config::from_conf("<moqui-conf><telemetry/></moqui-conf>")),
            resource: Mutex::new(Resource::default()),
            stopped: AtomicBool::new(false),
            drained: AtomicBool::new(false),
            warned_legacy: AtomicBool::new(false),
            gauges_registered: AtomicBool::new(false),
            exporter_set: AtomicBool::new(false),
            slow: Default::default(),
            received: Mutex::default(),
            operations: operation::Registry::default(),
        },
        receiver,
    )
}

fn admission_root(job: bool) -> Document {
    Document::from_iter(if job {
        vec![("moqui.job.root".into(), Value::Bool(true))]
    } else {
        vec![("kind".into(), Value::string("SERVER"))]
    })
}

#[test]
fn queue_reserves_capacity_for_local_roots_and_bounds_total_records_and_bytes() {
    let (shared, _receiver) = admission_shared();
    shared
        .try_enqueue(
            "otel_logs",
            vec![Document::default(); MAX_QUEUE - ROOT_RESERVED_RECORDS],
            true,
        )
        .unwrap();
    assert!(shared
        .try_enqueue("otel_logs", vec![Document::default()], true)
        .is_err());
    assert!(
        shared
            .try_enqueue("otel_spans", vec![admission_root(false)], false)
            .is_err(),
        "received roots use ordinary capacity"
    );
    shared
        .try_enqueue("otel_spans", vec![admission_root(true); ROOT_RESERVED_RECORDS], true)
        .unwrap();
    assert_eq!(shared.queued_records.load(Ordering::Relaxed), MAX_QUEUE);
    assert!(shared
        .try_enqueue("otel_spans", vec![admission_root(false)], true)
        .is_err());
    assert_eq!(shared.counters.dropped.load(Ordering::Relaxed), 3);
    assert!(shared.queued_bytes.load(Ordering::Relaxed) <= MAX_BUFFER_BYTES);

    let (shared, _receiver) = admission_shared();
    shared
        .queued_bytes
        .store(MAX_BUFFER_BYTES - ROOT_RESERVED_BYTES, Ordering::Relaxed);
    assert!(shared
        .try_enqueue("otel_logs", vec![Document::default()], true)
        .is_err());
    assert_eq!(
        shared.queued_records.load(Ordering::Relaxed),
        0,
        "failed byte reservation releases record capacity"
    );
    shared
        .try_enqueue("otel_spans", vec![admission_root(false)], true)
        .unwrap();
    shared.queued_bytes.store(MAX_BUFFER_BYTES, Ordering::Relaxed);
    assert!(shared
        .try_enqueue("otel_spans", vec![admission_root(false)], true)
        .is_err());
    assert_eq!(shared.queued_records.load(Ordering::Relaxed), 1);
}

/// Children promoted with their root that the full export queue refuses are counted on the root (MON-UI-003); the
/// refused child of another trace is not.
#[test]
fn a_root_admitted_counts_its_children_the_full_queue_refused() {
    let in_trace = |trace: &str, parent: &str| {
        Document::from_iter([
            ("trace_id".into(), Value::string(trace)),
            ("parent_span_id".into(), Value::string(parent)),
        ])
    };
    let mut ready = vec![in_trace("a", "1"); MAX_QUEUE];
    ready.push(in_trace("b", "2"));
    let mut root = admission_root(false);
    root.extend(in_trace("a", ""));
    ready.push(root);
    let (mut count, mut bytes) = (0, 0);
    let dropped = admit_spans(&mut ready, &Capacity::default(), &mut count, &mut bytes);
    // the root first, then the children up to the ordinary records: the rest of trace a, and b's child
    assert_eq!(dropped, MAX_QUEUE - (MAX_QUEUE - ROOT_RESERVED_RECORDS - 1) + 1);
    let root = ready
        .iter()
        .find(|document| mandatory_root(document))
        .expect("the root is admitted");
    let Some(Value::Map(attributes)) = root.get("attributes") else {
        panic!("the root has attributes: {root:?}")
    };
    assert_eq!(number(attributes, "moqui.trace.dropped_spans"), (dropped - 1) as f64);
}

#[test]
fn mixed_normalized_spans_preserve_completion_order_and_promoted_children_cannot_drop_root() {
    let (shared, receiver) = admission_shared();
    let child = Document::from_iter([("name".into(), Value::string("error child"))]);
    shared
        .try_enqueue(
            "otel_spans",
            vec![
                child.clone(),
                admission_root(false),
                child.clone(),
                admission_root(true),
            ],
            true,
        )
        .unwrap();
    for expected in [false, true, false, true] {
        let Command::Documents(_, documents, _, _, _) = receiver.try_recv().unwrap() else {
            panic!("documents")
        };
        assert_eq!(documents.len(), 1);
        assert_eq!(
            mandatory_root(&documents[0]),
            expected,
            "child evidence must precede root tail decision"
        );
    }
    let mut ready = vec![child.clone(); MAX_QUEUE];
    ready.push(admission_root(false));
    let (mut count, mut bytes) = (0, 0);
    let dropped = admit_ready(&mut ready, true, &Capacity::default(), &mut count, &mut bytes, |_| {});
    assert!(dropped > 0);
    assert_eq!(ready.iter().filter(|document| mandatory_root(document)).count(), 1);
    assert_eq!(ready.len(), count);
    assert!(count <= MAX_QUEUE && bytes <= MAX_BUFFER_BYTES);
    assert_eq!(dropped + ready.len(), MAX_QUEUE + 1);
    let mut ready = vec![child, admission_root(true)];
    let (mut count, mut bytes) = (0, MAX_BUFFER_BYTES - ROOT_RESERVED_BYTES);
    assert_eq!(
        admit_ready(&mut ready, true, &Capacity::default(), &mut count, &mut bytes, |_| {}),
        1
    );
    assert_eq!(ready.len(), 1);
    assert!(
        mandatory_root(&ready[0]),
        "byte-limited promotion retains root rather than rejecting the whole batch"
    );
}

#[cfg(feature = "telemetry")]
#[test]
fn raw_sdk_server_and_job_roots_use_reserve_without_reordering_error_evidence() {
    use opentelemetry::{
        trace::{SpanContext, SpanId, TraceFlags, TraceId, TraceState},
        KeyValue,
    };
    use opentelemetry_sdk::trace::SpanData;
    let span = |kind, job, name: &'static str| SpanData {
        span_context: SpanContext::new(
            TraceId::from_bytes([1; 16]),
            SpanId::from_bytes([2; 8]),
            TraceFlags::SAMPLED,
            false,
            TraceState::default(),
        ),
        parent_span_id: SpanId::INVALID,
        parent_span_is_remote: false,
        span_kind: kind,
        name: name.into(),
        start_time: SystemTime::UNIX_EPOCH,
        end_time: SystemTime::UNIX_EPOCH,
        attributes: if job {
            vec![KeyValue::new("moqui.job.root", true)]
        } else {
            Vec::new()
        },
        dropped_attributes_count: 0,
        events: Default::default(),
        links: Default::default(),
        status: opentelemetry::trace::Status::Unset,
        instrumentation_scope: Default::default(),
    };
    use opentelemetry::trace::SpanKind::{Internal, Server};
    assert_eq!(
        sdk::ExportBatch::Spans(vec![span(Server, false, "server")]).uniform_root_priority(),
        Some(true)
    );
    assert_eq!(
        sdk::ExportBatch::Spans(vec![span(Internal, true, "job")]).uniform_root_priority(),
        Some(true)
    );
    assert_eq!(
        sdk::ExportBatch::Spans(vec![span(Internal, false, "child")]).uniform_root_priority(),
        Some(false)
    );
    let mut string_job = span(Internal, false, "string job");
    string_job.attributes.push(KeyValue::new("moqui.job.root", "true"));
    assert_eq!(
        sdk::ExportBatch::Spans(vec![string_job]).uniform_root_priority(),
        Some(true)
    );
    let (shared, receiver) = admission_shared();
    shared.enqueue_sdk(sdk::ExportBatch::Spans(vec![
        span(Internal, false, "error-child"),
        span(Server, false, "server"),
        span(Internal, false, "later-child"),
        span(Internal, true, "job"),
    ]));
    for expected in ["error-child", "server", "later-child", "job"] {
        let Command::Sdk(sdk::ExportBatch::Spans(spans), _) = receiver.try_recv().unwrap() else {
            panic!("SDK spans")
        };
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].name, expected);
    }
    let (shared, _receiver) = admission_shared();
    shared
        .try_enqueue(
            "otel_logs",
            vec![Document::default(); MAX_QUEUE - ROOT_RESERVED_RECORDS],
            true,
        )
        .unwrap();
    shared.enqueue_sdk(sdk::ExportBatch::Spans(vec![
        span(Internal, false, "rejected child"),
        span(Server, false, "server"),
        span(Internal, true, "job"),
    ]));
    assert_eq!(shared.counters.dropped.load(Ordering::Relaxed), 1);
    assert_eq!(
        shared.queued_records.load(Ordering::Relaxed),
        MAX_QUEUE - ROOT_RESERVED_RECORDS + 2
    );
}

#[test]
fn histogram_percentiles_respect_nonpositive_first_bucket_bounds() {
    assert_eq!(
        maintenance::histogram_percentile(&[-2.0, 2.0], &[10, 0, 0], 0.5),
        Some(-2.0)
    );
    assert_eq!(
        maintenance::histogram_percentile(&[0.0, 2.0], &[10, 0, 0], 0.5),
        Some(0.0)
    );
    assert_eq!(maintenance::histogram_percentile(&[2.0], &[10, 0], 0.5), Some(1.0));
}

#[test]
fn histogram_merging_keeps_exact_large_counts_and_rejects_overflow() {
    let point = |buckets: Vec<Value>| {
        Document::from_iter([
            ("bounds".into(), Value::List(vec![Value::F64(1.0)])),
            ("buckets".into(), Value::List(buckets)),
        ])
    };
    let precise = 9_007_199_254_740_993_i64;
    let documents = vec![
        point(vec![Value::I64(precise), Value::I64(0)]),
        point(vec![Value::I64(1), Value::I64(0)]),
    ];
    assert_eq!(
        maintenance::merge_histogram_buckets(&documents).unwrap().1,
        vec![precise as u64 + 1, 0]
    );
    let overflow = vec![point(vec![Value::String(u64::MAX.to_string()), Value::I64(1)])];
    assert!(maintenance::merge_histogram_buckets(&overflow)
        .unwrap_err()
        .message()
        .contains("overflows"));
    let across = vec![point(vec![Value::I64(i64::MAX), Value::I64(0)]); 3];
    assert!(maintenance::merge_histogram_buckets(&across).is_err());
    for invalid in [Value::I64(-1), Value::F64(1.5), Value::String("not-a-count".into())] {
        assert!(maintenance::merge_histogram_buckets(&[point(vec![invalid, Value::I64(0)])]).is_err());
    }
    assert_eq!(maintenance::histogram_percentile(&[1.0], &[u64::MAX, 1], 0.5), None);
    assert_eq!(
        maintenance::histogram_percentile(&[-1e308, 1e308], &[0, 1, 0], 0.5),
        Some(0.0)
    );
}

#[test]
fn flush_barrier_waits_for_full_queue_capacity_and_bounds_its_deadline() {
    let (queue, receiver) = std::sync::mpsc::sync_channel(1);
    queue.send(super::Command::Stop).unwrap();
    assert!(!super::flush_barrier(&queue, std::time::Duration::from_millis(2)));
    let worker = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(matches!(receiver.recv().unwrap(), super::Command::Stop));
        let super::Command::Flush(reply) = receiver.recv().unwrap() else {
            panic!("expected flush");
        };
        reply.send(()).unwrap();
    });
    assert!(super::flush_barrier(&queue, std::time::Duration::from_secs(1)));
    worker.join().unwrap();
    assert!(!super::flush_barrier(&queue, std::time::Duration::from_millis(2)));
}

#[test]
fn capacity_sampling_and_metric_attributes_come_from_the_conf_and_bad_values_keep_defaults() {
    let defaults = Config::from_conf("<moqui-conf><telemetry/></moqui-conf>");
    assert_eq!(defaults.capacity, Capacity::default());
    assert_eq!(
        defaults.capacity.ordinary(),
        (
            MAX_QUEUE - ROOT_RESERVED_RECORDS,
            MAX_BUFFER_BYTES - ROOT_RESERVED_BYTES
        ),
        "the default reserve is unchanged"
    );
    let config = Config::from_conf(
        r#"<moqui-conf><telemetry sample-ratio="0.1" queue-records="256" queue-bytes="2097152" tail-traces="8"
            tail-trace-spans="4"><artifact type="AT_SERVICE" sample-ratio="0.5"/><artifact type="AT_REST_PATH" sample-ratio="2"/>
            <artifact type="AT_XML_SCREEN" sample-ratio="some"/>
            <metric name="http.server.request.duration" attributes=" http.route , http.request.method"/>
            <metric name="moqui.artifact.duration" attributes=""/></telemetry></moqui-conf>"#,
    );
    assert_eq!(
        config.capacity,
        Capacity {
            queue_records: 256,
            queue_bytes: 2097152,
            tail_traces: 8,
            tail_trace_spans: 4
        }
    );
    assert_eq!(config.artifact_sample_ratio("AT_SERVICE"), 0.5);
    assert_eq!(config.artifact_sample_ratio("AT_REST_PATH"), 1.0, "clamped");
    assert_eq!(
        config.artifact_sample_ratio("AT_XML_SCREEN"),
        0.1,
        "unparsable falls back"
    );
    assert_eq!(config.artifact_sample_ratio("AT_ENTITY"), 0.1);
    assert_eq!(
        config.metric_attributes["http.server.request.duration"],
        vec!["http.route".to_string(), "http.request.method".to_string()]
    );
    assert!(config.metric_attributes["moqui.artifact.duration"].is_empty());
    assert!(
        config
            .warnings
            .iter()
            .any(|warning| warning.contains("AT_XML_SCREEN sample-ratio [some]")),
        "{:?}",
        config.warnings
    );
    let bad = Config::from_conf(
        r#"<moqui-conf><telemetry queue-records="10" queue-bytes="lots" tail-traces="0"/></moqui-conf>"#,
    );
    assert_eq!(bad.capacity, Capacity::default());
    for part in ["queue-records [10]", "queue-bytes [lots]", "tail-traces [0]"] {
        assert!(
            bad.warnings.iter().any(|warning| warning.contains(part)),
            "{part}: {:?}",
            bad.warnings
        );
    }
}

#[test]
fn a_configured_queue_bounds_admission_with_its_own_root_reserve() {
    let (shared, _receiver) = admission_shared();
    let shared = Shared {
        config: Config::from_conf(r#"<moqui-conf><telemetry queue-records="64"/></moqui-conf>"#),
        ..shared
    };
    shared
        .try_enqueue("otel_logs", vec![Document::default(); 60], true)
        .unwrap();
    assert!(
        shared
            .try_enqueue("otel_logs", vec![Document::default()], true)
            .is_err(),
        "60 of 64 are ordinary"
    );
    shared
        .try_enqueue("otel_spans", vec![admission_root(false); 4], true)
        .unwrap();
    assert!(shared
        .try_enqueue("otel_spans", vec![admission_root(true)], true)
        .is_err());
    assert_eq!(shared.queued_records.load(Ordering::Relaxed), 64);
}

#[cfg(feature = "telemetry")]
mod configured {
    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<Vec<(String, Document)>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, Error> {
            let count = documents.len();
            lock(&self.0).extend(documents.into_iter().map(|document| (index.to_string(), document)));
            Ok(count)
        }
    }

    fn telemetry(telemetry: &str) -> (Telemetry, Arc<Memory>) {
        let telemetry = Telemetry::from_conf(&format!("<moqui-conf>{telemetry}</moqui-conf>"), Resource::default());
        let memory = Arc::new(Memory::default());
        telemetry.set_exporter(memory.clone());
        (telemetry, memory)
    }

    fn span_names(memory: &Memory) -> Vec<String> {
        lock(&memory.0)
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| text(document, "name"))
            .collect()
    }

    #[test]
    fn an_artifact_type_ratio_keeps_its_spans_apart_from_the_global_ratio() {
        let (telemetry, memory) =
            telemetry(r#"<telemetry sample-ratio="0"><artifact type="AT_SERVICE" sample-ratio="1"/></telemetry>"#);
        let root = telemetry.start_span("request", SpanKind::Server, None);
        {
            let _guard = attach(root.context());
            let service = telemetry.start_artifact_span("AT_SERVICE", "kept.service", SpanKind::Internal);
            assert!(service.context().unwrap().sampled);
            let screen = telemetry.start_artifact_span("AT_XML_SCREEN", "unkept.screen", SpanKind::Internal);
            assert!(!screen.context().unwrap().sampled);
            screen.finish();
            service.finish();
        }
        root.finish();
        telemetry.flush();
        let names = span_names(&memory);
        assert!(names.contains(&"kept.service".to_string()), "{names:?}");
        assert!(!names.contains(&"unkept.screen".to_string()), "{names:?}");
        telemetry.shutdown();
    }

    #[test]
    fn a_configured_tail_buffer_drops_the_spans_of_traces_past_its_bound() {
        for (conf, dropped) in [("<telemetry/>", 0), (r#"<telemetry tail-traces="1"/>"#, 1)] {
            let (telemetry, _memory) = telemetry(conf);
            let first = telemetry.start_span("first", SpanKind::Server, None);
            let second = telemetry.start_span("second", SpanKind::Server, None);
            // on another thread, where the roots are not open: the children wait in the export's tail buffer, as work a
            // request queued does (on the roots' thread they would wait there instead, and never reach it)
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    telemetry
                        .start_span("first.child", SpanKind::Internal, first.context())
                        .finish();
                    telemetry
                        .start_span("second.child", SpanKind::Internal, second.context())
                        .finish();
                });
            });
            first.finish();
            second.finish();
            telemetry.flush();
            assert_eq!(telemetry.counters().dropped, dropped, "{conf}");
            telemetry.shutdown();
        }
    }

    /// Spans of work on another thread wait in the export's tail buffer, as a request's work on the pool threads does.
    /// Full, it makes room for a failed span by dropping the latest ordinary one, so a long trace that ends in a
    /// failed call and its failed parent keeps both, and the kept root counts the spans the trace lost: those dropped
    /// there and those its own thread's tail held when the thread did not keep the trace (MON-UI-003).
    #[test]
    fn a_full_export_tail_keeps_the_failed_spans_and_the_root_counts_the_dropped() {
        let (telemetry, memory) = telemetry(r#"<telemetry tail-trace-spans="4"/>"#);
        let root = telemetry.start_span("service", SpanKind::Server, None);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..6 {
                    telemetry
                        .start_span("call", SpanKind::Internal, root.context())
                        .finish();
                }
                let mut parent = telemetry.start_span("request", SpanKind::Internal, root.context());
                let mut child = telemetry.start_span("http", SpanKind::Client, parent.context());
                child.set_error("connection refused");
                child.finish();
                parent.set_error("connection refused");
                parent.finish();
            });
        });
        // on the root's thread: it waits in the thread's tail, which the thread drops as nothing failed there
        telemetry
            .start_span("frame", SpanKind::Internal, root.context())
            .finish();
        root.finish();
        telemetry.flush();
        let spans: Vec<Document> = lock(&memory.0)
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| document.clone())
            .collect();
        let names: Vec<String> = spans.iter().map(|span| text(span, "name")).collect();
        assert!(names.contains(&"http".to_string()), "{names:?}");
        assert!(names.contains(&"request".to_string()), "{names:?}");
        assert_eq!(names.iter().filter(|name| *name == "call").count(), 2, "{names:?}");
        // two calls past the bound and two that made room for the errors, and the frame
        let service = spans
            .iter()
            .find(|span| text(span, "name") == "service")
            .expect("the root is kept");
        let Some(Value::Map(attributes)) = service.get("attributes") else {
            panic!("the root has attributes: {service:?}")
        };
        assert_eq!(number(attributes, "moqui.trace.dropped_spans"), 5.0, "{attributes:?}");
        assert!(!attributes.contains_key("moqui.trace.unkept_spans"), "{attributes:?}");
        assert_eq!(telemetry.counters().dropped, 4);
        telemetry.shutdown();
    }

    /// An unsampled span under a root open on its thread waits there as a record (plans/archive/Profiling2.md R60): a
    /// trace that is not kept exports nothing of it, and one kept by an error below exports every span with the ids and
    /// parents it had, a grandchild's parent its child.
    #[test]
    fn spans_under_an_open_root_wait_and_go_out_only_with_a_kept_trace() {
        let (telemetry, memory) = telemetry(r#"<telemetry root-sample-ratio="1"/>"#);
        let quiet = telemetry.start_span("quiet", SpanKind::Server, None);
        telemetry
            .start_span("quiet.child", SpanKind::Internal, quiet.context())
            .finish();
        quiet.finish();
        let root = telemetry.start_span("failed", SpanKind::Server, None);
        let child = telemetry.start_span("child", SpanKind::Internal, root.context());
        let mut grandchild = telemetry.start_span("grandchild", SpanKind::Client, child.context());
        let (child_id, grandchild_id) = (child.context().unwrap().span_id, grandchild.context().unwrap().span_id);
        grandchild.set_error("failure 7");
        grandchild.finish();
        child.finish();
        let root_id = root.context().unwrap().span_id;
        root.finish();
        telemetry.flush();
        let spans: Vec<Document> = lock(&memory.0)
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| document.clone())
            .collect();
        let names: Vec<String> = spans.iter().map(|span| text(span, "name")).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(!names.contains(&"quiet.child".to_string()), "{names:?}");
        // the trace not kept, its request root is stored with no count of dropped spans (MON-UI-003)
        let quiet = spans
            .iter()
            .find(|span| text(span, "name") == "quiet")
            .expect("a request root is stored");
        let Some(Value::Map(attributes)) = quiet.get("attributes") else {
            panic!("the root has attributes: {quiet:?}")
        };
        assert!(!attributes.contains_key("moqui.trace.dropped_spans"), "{attributes:?}");
        assert!(!attributes.contains_key("moqui.trace.unkept_spans"), "{attributes:?}");
        let by_name = |name: &str| spans.iter().find(|span| text(span, "name") == name).unwrap();
        let hex = |id: &super::HexId<8>| id.0.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        assert_eq!(text(by_name("child"), "span_id"), hex(&child_id));
        assert_eq!(text(by_name("child"), "parent_span_id"), hex(&root_id));
        assert_eq!(text(by_name("grandchild"), "span_id"), hex(&grandchild_id));
        assert_eq!(text(by_name("grandchild"), "parent_span_id"), hex(&child_id));
        assert_eq!(text(by_name("grandchild"), "status_code"), "ERROR");
        assert_eq!(text(by_name("child"), "trace_id"), text(by_name("failed"), "trace_id"));
        telemetry.shutdown();
    }

    /// The spans waiting under a root open on its thread are at most tail-trace-spans, the most the export's tail
    /// buffer keeps of a trace: a long call (an import's hundreds of thousands of entity frames) held a record of every
    /// one until it ended (plans/archive/Maps.md §6.3). A full tail makes room for a failed span; a kept trace counts the rest
    /// as dropped.
    #[test]
    fn spans_waiting_under_an_open_root_are_bounded() {
        let (telemetry, memory) = telemetry(r#"<telemetry tail-trace-spans="4"/>"#);
        let root = telemetry.start_span("long", SpanKind::Server, None);
        let trace = root.context().unwrap().trace_id.0;
        for _ in 0..1000 {
            telemetry
                .start_span("frame", SpanKind::Internal, root.context())
                .finish();
        }
        assert_eq!(super::sdk::waiting_spans(&trace), 4);
        let mut failed = telemetry.start_span("failed", SpanKind::Internal, root.context());
        failed.set_error("failure 9");
        failed.finish();
        assert_eq!(super::sdk::waiting_spans(&trace), 4);
        root.finish();
        telemetry.flush();
        let names = span_names(&memory);
        assert_eq!(names.iter().filter(|name| *name == "frame").count(), 3, "{names:?}");
        assert!(names.contains(&"failed".to_string()), "{names:?}");
        assert!(names.contains(&"long".to_string()), "{names:?}");
        assert_eq!(telemetry.counters().dropped, 997);
        // the kept root says how many of its spans were dropped (MON-UI-003)
        let long = lock(&memory.0)
            .iter()
            .find(|(index, document)| index == "otel_spans" && text(document, "name") == "long")
            .map(|(_, document)| document.clone())
            .expect("the root is kept");
        let Some(Value::Map(attributes)) = long.get("attributes") else {
            panic!("the root has attributes: {long:?}")
        };
        assert_eq!(number(attributes, "moqui.trace.dropped_spans"), 997.0, "{attributes:?}");
        telemetry.shutdown();
    }

    /// A slow artifact hit (`moqui.artifact.slow` over a second) is important too: it takes an ordinary span's place.
    #[test]
    fn a_slow_hit_takes_a_place_in_a_full_tail() {
        let (telemetry, memory) = telemetry(r#"<telemetry tail-trace-spans="2"/>"#);
        let root = telemetry.start_span("long", SpanKind::Server, None);
        let trace = root.context().unwrap().trace_id.0;
        for _ in 0..2 {
            telemetry
                .start_span("frame", SpanKind::Internal, root.context())
                .finish();
        }
        let mut slow = telemetry.start_span("slow", SpanKind::Internal, root.context());
        slow.set_attribute("moqui.artifact.slow", Value::Bool(true));
        std::thread::sleep(std::time::Duration::from_millis(1050));
        slow.finish();
        assert_eq!(super::sdk::waiting_spans(&trace), 2);
        root.finish();
        telemetry.flush();
        let names = span_names(&memory);
        assert!(names.contains(&"slow".to_string()), "{names:?}");
        assert_eq!(names.iter().filter(|name| *name == "frame").count(), 1, "{names:?}");
        telemetry.shutdown();
    }

    /// A tail full of failed spans drops the next one, counted, and the trace is kept with those it holds.
    #[test]
    fn a_tail_of_important_spans_drops_the_newcomer() {
        let (telemetry, memory) = telemetry(r#"<telemetry tail-trace-spans="2"/>"#);
        let root = telemetry.start_span("failing", SpanKind::Server, None);
        let trace = root.context().unwrap().trace_id.0;
        for name in ["first", "second", "third"] {
            let mut failed = telemetry.start_span(name, SpanKind::Internal, root.context());
            failed.set_error("failure 3");
            failed.finish();
        }
        assert_eq!(super::sdk::waiting_spans(&trace), 2);
        root.finish();
        telemetry.flush();
        let names = span_names(&memory);
        assert!(
            names.contains(&"first".to_string()) && names.contains(&"second".to_string()),
            "{names:?}"
        );
        assert!(!names.contains(&"third".to_string()), "{names:?}");
        assert!(names.contains(&"failing".to_string()), "{names:?}");
        assert_eq!(telemetry.counters().dropped, 1);
        telemetry.shutdown();
    }

    /// Two roots open on one thread each have their own bound.
    #[test]
    fn nested_roots_on_a_thread_each_have_their_own_bound() {
        let (telemetry, _memory) = telemetry(r#"<telemetry tail-trace-spans="3"/>"#);
        let outer = telemetry.start_span("outer", SpanKind::Server, None);
        let inner = telemetry.start_span("inner", SpanKind::Server, None);
        let (outer_trace, inner_trace) = (outer.context().unwrap().trace_id.0, inner.context().unwrap().trace_id.0);
        assert_ne!(outer_trace, inner_trace);
        for _ in 0..10 {
            telemetry
                .start_span("outer.frame", SpanKind::Internal, outer.context())
                .finish();
            telemetry
                .start_span("inner.frame", SpanKind::Internal, inner.context())
                .finish();
        }
        assert_eq!(super::sdk::waiting_spans(&outer_trace), 3);
        assert_eq!(super::sdk::waiting_spans(&inner_trace), 3);
        inner.finish();
        assert_eq!(super::sdk::waiting_spans(&inner_trace), 0);
        assert_eq!(super::sdk::waiting_spans(&outer_trace), 3);
        outer.finish();
        telemetry.shutdown();
    }

    /// A kept tail goes out failed spans first: when the export's buffer for the trace has less room than the tail
    /// holds (spans of the trace from another thread took some), it drops ordinary spans, and the error that keeps the
    /// trace reaches it.
    #[test]
    fn a_kept_tail_goes_out_important_spans_first() {
        let (telemetry, memory) = telemetry(r#"<telemetry tail-trace-spans="3"/>"#);
        let root = telemetry.start_span("caught", SpanKind::Server, None);
        // on another thread, where the root is not open: two of the export's three places for the trace
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..2 {
                    telemetry
                        .start_span("queued", SpanKind::Internal, root.context())
                        .finish();
                }
            });
        });
        for _ in 0..3 {
            telemetry
                .start_span("frame", SpanKind::Internal, root.context())
                .finish();
        }
        let mut failed = telemetry.start_span("failed", SpanKind::Internal, root.context());
        failed.set_error("failure 5");
        failed.finish();
        root.finish();
        telemetry.flush();
        let names = span_names(&memory);
        assert!(names.contains(&"failed".to_string()), "{names:?}");
        assert!(names.contains(&"caught".to_string()), "{names:?}");
        assert!(!names.contains(&"frame".to_string()), "{names:?}");
        telemetry.shutdown();
    }

    #[test]
    fn prometheus_text_has_cumulative_instruments_with_per_instrument_attributes() {
        let (telemetry, _memory) = telemetry(
            r#"<telemetry><metric name="http.server.request.duration" attributes="http.route"/>
                <metric name="moqui.test.count" attributes="moqui.tenant"/></telemetry>"#,
        );
        let attributes = |pairs: &[(&str, &str)]| {
            Document::from_iter(
                pairs
                    .iter()
                    .map(|(key, value)| (key.to_string(), Value::string(*value))),
            )
        };
        let request = attributes(&[("http.route", "/apps"), ("http.request.method", "GET")]);
        telemetry.record_duration("http.server.request.duration", 0.02, request.clone());
        telemetry.record_duration("http.server.request.duration", 3.0, request);
        telemetry.record_duration(
            "db.client.operation.duration",
            0.001,
            attributes(&[("db.system.name", "postgresql"), ("moqui.tenant", "dropped")]),
        );
        telemetry.add_counter(
            "moqui.test.count",
            2,
            attributes(&[("moqui.tenant", "a\"b"), ("outcome", "dropped")]),
        );
        telemetry.observe_gauge("moqui.test.gauge", || Some(3.5));
        let text = telemetry.prometheus_text().expect("the SDK collects");
        for line in [
            "# TYPE http_server_request_duration_seconds histogram",
            "http_server_request_duration_seconds_bucket{http_route=\"/apps\",le=\"0.005\"} 0",
            "http_server_request_duration_seconds_bucket{http_route=\"/apps\",le=\"0.025\"} 1",
            "http_server_request_duration_seconds_bucket{http_route=\"/apps\",le=\"+Inf\"} 2",
            "http_server_request_duration_seconds_sum{http_route=\"/apps\"} 3.02",
            "http_server_request_duration_seconds_count{http_route=\"/apps\"} 2",
            "db_client_operation_duration_seconds_count{db_system_name=\"postgresql\"} 1",
            "# TYPE moqui_test_count_total counter",
            "moqui_test_count_total{moqui_tenant=\"a\\\"b\"} 2",
            "# TYPE moqui_test_gauge gauge",
            "moqui_test_gauge 3.5",
            "# TYPE target_info gauge",
        ] {
            assert!(text.lines().any(|candidate| candidate == line), "{line}\n{text}");
        }
        assert!(!text.contains("http_request_method"), "{text}");
        // A minute collection does not reset a scrape's totals.
        telemetry.flush();
        telemetry.add_counter("moqui.test.count", 1, attributes(&[("moqui.tenant", "a\"b")]));
        let text = telemetry.prometheus_text().unwrap();
        assert!(
            text.contains("moqui_test_count_total{moqui_tenant=\"a\\\"b\"} 3\n"),
            "{text}"
        );
        telemetry.shutdown();
        assert!(
            telemetry.prometheus_text().is_none(),
            "a stopped reader answers nothing"
        );
    }

    #[test]
    fn disabled_telemetry_has_no_prometheus_text() {
        let (telemetry, _memory) = telemetry(r#"<telemetry enabled="false"/>"#);
        assert!(telemetry.prometheus_text().is_none());
    }
}

#[test]
fn slow_root_ms_comes_from_the_conf_and_a_bad_value_keeps_the_default() {
    assert_eq!(Config::from_conf("<moqui-conf/>").slow_root, Duration::from_secs(1));
    let config = Config::from_conf(r#"<moqui-conf><telemetry slow-root-ms="250"/></moqui-conf>"#);
    assert_eq!(config.slow_root, Duration::from_millis(250));
    let config = Config::from_conf(r#"<moqui-conf><telemetry slow-root-ms="soon"/></moqui-conf>"#);
    assert_eq!(config.slow_root, Duration::from_secs(1));
    assert!(
        config.warnings.iter().any(|warning| warning.contains("slow-root-ms")),
        "{:?}",
        config.warnings
    );
}

/// The live config of Monitor › Settings (plans/archive/Monitor-Settings.md): an override changes what the decisions read, and
/// a revert to the on-disk config restores it.
#[cfg(feature = "telemetry")]
mod live {
    use super::*;
    use crate::live_settings::{telemetry_config, Override};
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Memory(Mutex<Vec<(String, Document)>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, Error> {
            let count = documents.len();
            lock(&self.0).extend(documents.into_iter().map(|document| (index.to_string(), document)));
            Ok(count)
        }
    }

    fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, Override> {
        pairs
            .iter()
            .map(|(key, value)| {
                let made = Override {
                    key: key.to_string(),
                    value: value.to_string(),
                    expires_at: i64::MAX,
                    set_by: "test".into(),
                    set_at: 0,
                    reason: "test".into(),
                };
                (key.to_string(), made)
            })
            .collect()
    }

    fn span_names(memory: &Memory) -> Vec<String> {
        lock(&memory.0)
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .filter_map(|(_, document)| document.get("name").and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn a_sample_ratio_override_keeps_children_until_it_is_reverted() {
        let telemetry = Telemetry::from_conf(
            r#"<moqui-conf><telemetry sample-ratio="0" root-sample-ratio="1"/></moqui-conf>"#,
            Resource::default(),
        );
        let memory = Arc::new(Memory::default());
        telemetry.set_exporter(memory.clone());
        let disk = telemetry.config().clone();

        telemetry.set_live(telemetry_config(&disk, &overrides(&[("telemetry@sample-ratio", "1")])));
        assert_eq!(telemetry.live_config().sample_ratio, 1.0);
        assert_eq!(telemetry.config().sample_ratio, 0.0, "the on-disk config stays");
        let root = telemetry.start_span("live-root", SpanKind::Server, None);
        telemetry
            .start_span("live-kept", SpanKind::Internal, root.context())
            .finish();
        root.finish();

        telemetry.set_live(telemetry_config(&disk, &BTreeMap::new()));
        let root = telemetry.start_span("disk-root", SpanKind::Server, None);
        telemetry
            .start_span("disk-dropped", SpanKind::Internal, root.context())
            .finish();
        root.finish();
        telemetry.flush();

        let names = span_names(&memory);
        assert!(names.contains(&"live-kept".to_string()), "{names:?}");
        assert!(names.contains(&"disk-root".to_string()), "{names:?}");
        assert!(!names.contains(&"disk-dropped".to_string()), "{names:?}");
        telemetry.shutdown();
    }

    #[test]
    fn artifact_overrides_change_the_ratio_and_stop_spans() {
        let telemetry = Telemetry::from_conf(
            r#"<moqui-conf><telemetry sample-ratio="0"/></moqui-conf>"#,
            Resource::default(),
        );
        let disk = telemetry.config().clone();
        telemetry.set_live(telemetry_config(
            &disk,
            &overrides(&[
                ("telemetry/artifact[AT_SERVICE]@sample-ratio", "1"),
                ("telemetry/artifact[AT_SERVICE]@spans", "false"),
                ("telemetry/artifact[AT_ENTITY]@metrics", "true"),
            ]),
        ));
        assert_eq!(telemetry.live_config().artifact_sample_ratio("AT_SERVICE"), 1.0);
        assert_eq!(telemetry.artifact_enabled("AT_SERVICE"), (false, true));
        // AT_ENTITY is off by default; turning its metrics on leaves its spans off.
        assert_eq!(telemetry.artifact_enabled("AT_ENTITY"), (false, true));
        telemetry.set_live(telemetry_config(&disk, &BTreeMap::new()));
        assert_eq!(telemetry.live_config().artifact_sample_ratio("AT_SERVICE"), 0.0);
        assert_eq!(telemetry.artifact_enabled("AT_SERVICE"), (true, true));
        assert_eq!(telemetry.artifact_enabled("AT_ENTITY"), (false, false));
        telemetry.shutdown();
    }

    #[test]
    fn a_metric_attributes_override_changes_the_kept_attributes() {
        let telemetry = Telemetry::from_conf("<moqui-conf/>", Resource::default());
        let disk = telemetry.config().clone();
        let sdk = telemetry.sdk.as_ref().expect("telemetry is on");
        let kept = || {
            let mut attributes = Document::default();
            attributes.insert("http.request.method".into(), Value::string("GET"));
            attributes.insert("http.route".into(), Value::string("/x"));
            let mut keys: Vec<String> = sdk
                .metric_attributes("http.server.request.duration", attributes)
                .into_iter()
                .map(|pair| pair.key.to_string())
                .collect();
            keys.sort();
            keys
        };
        let global = kept();
        assert!(global.contains(&"http.request.method".to_string()), "{global:?}");
        telemetry.set_live(telemetry_config(
            &disk,
            &overrides(&[(
                "telemetry/metric[http.server.request.duration]@attributes",
                "http.route",
            )]),
        ));
        assert_eq!(kept(), ["http.route"]);
        telemetry.set_live(telemetry_config(&disk, &BTreeMap::new()));
        assert_eq!(kept(), global);
        telemetry.shutdown();
    }

    /// An artifact's metric attributes are made once and kept by the thread, and made again after the attribute lists
    /// change.
    #[test]
    fn kept_artifact_attributes_follow_an_attributes_override() {
        let telemetry = Telemetry::from_conf("<moqui-conf/>", Resource::default());
        let disk = telemetry.config().clone();
        let sdk = telemetry.sdk.as_ref().expect("telemetry is on");
        let made = std::cell::Cell::new(0);
        let kept = || {
            let mut keys: Vec<String> = sdk
                .artifact_attributes(0, 42, "moqui.artifact.duration", &|| {
                    made.set(made.get() + 1);
                    let mut attributes = Document::default();
                    attributes.insert("moqui.artifact.type".into(), Value::string("AT_SERVICE"));
                    attributes.insert("moqui.artifact.name".into(), Value::string("a.b.c#D"));
                    attributes
                })
                .iter()
                .map(|pair| pair.key.to_string())
                .collect();
            keys.sort();
            keys
        };
        let global = kept();
        assert_eq!(global, ["moqui.artifact.name", "moqui.artifact.type"]);
        assert_eq!(kept(), global);
        assert_eq!(made.get(), 1, "made once");
        telemetry.set_live(telemetry_config(
            &disk,
            &overrides(&[(
                "telemetry/metric[moqui.artifact.duration]@attributes",
                "moqui.artifact.type",
            )]),
        ));
        assert_eq!(kept(), ["moqui.artifact.type"]);
        telemetry.set_live(telemetry_config(&disk, &BTreeMap::new()));
        assert_eq!(kept(), global);
        telemetry.shutdown();
    }

    /// A runtime's attribute override makes its own artifact attributes again and not another runtime's: the memo of
    /// each thread was cleared by any runtime's change, so a test whose neighbour changed its lists saw its own made twice.
    #[test]
    fn an_attributes_override_leaves_another_runtimes_kept_attributes() {
        let ours = Telemetry::from_conf("<moqui-conf/>", Resource::default());
        let other = Telemetry::from_conf("<moqui-conf/>", Resource::default());
        let sdk = ours.sdk.as_ref().expect("telemetry is on");
        let made = std::cell::Cell::new(0);
        let kept = || {
            sdk.artifact_attributes(0, 43, "moqui.artifact.duration", &|| {
                made.set(made.get() + 1);
                let mut attributes = Document::default();
                attributes.insert("moqui.artifact.type".into(), Value::string("AT_SERVICE"));
                attributes
            })
            .len()
        };
        assert_eq!(kept(), 1);
        let disk = other.config().clone();
        other.set_live(telemetry_config(
            &disk,
            &overrides(&[(
                "telemetry/metric[moqui.artifact.duration]@attributes",
                "moqui.artifact.name",
            )]),
        ));
        assert_eq!(kept(), 1);
        assert_eq!(made.get(), 1, "the other runtime's change made ours again");
        ours.shutdown();
        other.shutdown();
    }

    #[test]
    fn an_operations_override_is_resolved_again() {
        let telemetry = Telemetry::from_conf("<moqui-conf/>", Resource::default());
        let disk = telemetry.config().clone();
        assert!(telemetry.operation("app.Orders.place#Order", None, None).is_some());
        telemetry.set_live(telemetry_config(
            &disk,
            &overrides(&[("telemetry/operations@record", "none")]),
        ));
        assert!(telemetry.operation("app.Orders.place#Order", None, None).is_none());
        telemetry.shutdown();
    }
}

#[test]
fn the_volume_settings_come_from_the_conf_and_bad_values_keep_the_defaults() {
    let defaults = Config::from_conf("<moqui-conf><telemetry/></moqui-conf>");
    assert_eq!(defaults.root_sample_ratio, 0.01);
    assert_eq!(defaults.visit_root_sample_ratio, 0.1);
    assert_eq!(defaults.kept_trace_interval, Duration::from_secs(3600));
    assert_eq!(defaults.kept_traces_per_hour, 4);
    assert_eq!(defaults.kept_trace_spans, 32);
    assert_eq!(defaults.slow_statement, Duration::from_millis(10));
    let config = Config::from_conf(
        r#"<moqui-conf><telemetry root-sample-ratio="0.5" visit-root-sample-ratio="0.25"
            kept-trace-interval-seconds="0" slow-statement-ms="0" kept-traces-per-hour="0"
            kept-trace-spans="100"/></moqui-conf>"#,
    );
    assert_eq!(config.kept_traces_per_hour, 0);
    assert_eq!(config.kept_trace_spans, 100);
    assert_eq!(config.root_sample_ratio, 0.5);
    assert_eq!(config.visit_root_sample_ratio, 0.25);
    assert_eq!(config.kept_trace_interval, Duration::ZERO);
    assert_eq!(config.slow_statement, Duration::ZERO);
    let config = Config::from_conf(
        r#"<moqui-conf><telemetry root-sample-ratio="most" kept-trace-interval-seconds="-1"
            slow-statement-ms="fast" kept-trace-spans="all"/></moqui-conf>"#,
    );
    assert_eq!(config.root_sample_ratio, 0.01);
    assert_eq!(config.kept_trace_interval, Duration::from_secs(3600));
    assert_eq!(config.slow_statement, Duration::from_millis(10));
    assert_eq!(config.kept_trace_spans, 32);
    for name in [
        "root-sample-ratio",
        "kept-trace-interval-seconds",
        "slow-statement-ms",
        "kept-trace-spans",
    ] {
        assert!(
            config.warnings.iter().any(|warning| warning.contains(name)),
            "{name}: {:?}",
            config.warnings
        );
    }
}

/// The volume rules (volume.rs) as the export applies them to the spans this server records.
#[cfg(feature = "telemetry")]
mod volume_rules {
    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<Vec<(String, Document)>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, Error> {
            let count = documents.len();
            lock(&self.0).extend(documents.into_iter().map(|document| (index.to_string(), document)));
            Ok(count)
        }
    }

    fn telemetry(attributes: &str) -> (Telemetry, Arc<Memory>) {
        let telemetry = Telemetry::from_conf(
            &format!("<moqui-conf><telemetry sample-ratio=\"0\" {attributes}/></moqui-conf>"),
            Resource::default(),
        );
        let memory = Arc::new(Memory::default());
        telemetry.set_exporter(memory.clone());
        (telemetry, memory)
    }

    fn spans(memory: &Memory) -> Vec<Document> {
        lock(&memory.0)
            .iter()
            .filter(|(index, _)| index == "otel_spans")
            .map(|(_, document)| document.clone())
            .collect()
    }

    fn names(memory: &Memory) -> Vec<String> {
        spans(memory).iter().map(|span| text(span, "name")).collect()
    }

    fn attribute(span: &Document, key: &str) -> f64 {
        match span.get("attributes") {
            Some(Value::Map(attributes)) => number(attributes, key),
            _ => 0.0,
        }
    }

    /// A queued call that fails on every pass: a job root with a service frame, one failed and `statements` fast
    /// statements under it.
    fn failing_run(telemetry: &Telemetry, name: &str, statements: usize) {
        let mut root = telemetry.start_span(name, SpanKind::Internal, None);
        root.set_attribute("moqui.job.root", Value::Bool(true));
        root.set_attribute("moqui.job.name", Value::string(name));
        let mut service = telemetry.start_span("consume#Message", SpanKind::Internal, root.context());
        for _ in 0..statements {
            telemetry
                .start_child_span("sql", SpanKind::Client, service.context().unwrap())
                .finish();
        }
        let mut failed = telemetry.start_child_span("sql", SpanKind::Client, service.context().unwrap());
        failed.set_error("foreign key refused the delete");
        failed.finish();
        service.set_error("message already consumed");
        service.finish();
        root.set_error("message already consumed");
        root.finish();
    }

    #[test]
    fn fast_successful_roots_are_sampled_but_failed_and_visit_roots_are_stored() {
        let (telemetry, memory) = telemetry(r#"root-sample-ratio="0" visit-root-sample-ratio="1""#);
        telemetry.start_span("GET", SpanKind::Server, None).finish();
        let mut job = telemetry.start_span("poll_every_minute", SpanKind::Internal, None);
        job.set_attribute("moqui.job.root", Value::Bool(true));
        job.finish();
        let mut visit = telemetry.start_span("visit page", SpanKind::Server, None);
        visit.set_attribute("moqui.visit.id", Value::string("100001"));
        visit.finish();
        let mut failed = telemetry.start_span("failed request", SpanKind::Server, None);
        failed.set_error("boom");
        failed.finish();
        let mut http = telemetry.start_span("unavailable", SpanKind::Server, None);
        http.set_attribute("http.response.status_code", Value::I64(503));
        http.finish();
        let mut synthetic = telemetry.start_span("probe", SpanKind::Server, None);
        synthetic.set_attribute("moqui.synthetic.check", Value::Bool(true));
        synthetic.finish();
        telemetry.flush();
        let names = names(&memory);
        assert_eq!(
            names,
            ["visit page", "failed request", "unavailable", "probe"],
            "{names:?}"
        );
        telemetry.shutdown();
    }

    #[test]
    fn request_totals_still_include_every_unsampled_request() {
        let (telemetry, memory) = telemetry(r#"root-sample-ratio="0""#);
        for _ in 0..12 {
            telemetry.start_span("ok", SpanKind::Server, None).finish();
            telemetry.record_duration("http.server.request.duration", 0.02, Document::default());
        }
        telemetry.flush();
        assert!(spans(&memory).is_empty());
        let count: f64 = lock(&memory.0)
            .iter()
            .filter(|(index, doc)| index == "otel_metrics" && text(doc, "name") == "http.server.request.duration")
            .map(|(_, doc)| number(doc, "count"))
            .sum();
        assert_eq!(count, 12.0);
        telemetry.shutdown();
    }

    #[test]
    fn a_request_that_joins_a_callers_trace_is_stored() {
        let (telemetry, memory) = telemetry(r#"root-sample-ratio="0""#);
        let caller = TraceContext::extract("00-ffffffffffffffff0123456789abcdef-0123456789abcdef-01", "").unwrap();
        telemetry.start_span("joined", SpanKind::Server, Some(caller)).finish();
        telemetry.start_span("alone", SpanKind::Server, None).finish();
        telemetry.flush();
        assert_eq!(names(&memory), ["joined"]);
        telemetry.shutdown();
    }

    #[test]
    fn a_visit_ratio_samples_visit_roots_apart() {
        let (telemetry, memory) = telemetry(r#"root-sample-ratio="1" visit-root-sample-ratio="0""#);
        telemetry.start_span("GET", SpanKind::Server, None).finish();
        let mut visit = telemetry.start_span("visit page", SpanKind::Server, None);
        visit.set_attribute("moqui.visit.id", Value::string("100001"));
        visit.finish();
        telemetry.flush();
        assert_eq!(names(&memory), ["GET"]);
        telemetry.shutdown();
    }

    #[test]
    fn a_repeated_failure_keeps_one_whole_trace_an_interval_and_its_failed_spans_after() {
        let (telemetry, memory) = telemetry("");
        // the job names differ only in digits, as a queued call's do: one root key
        failing_run(&telemetry, "ASYNC_QUEUE_1000541", 20);
        failing_run(&telemetry, "ASYNC_QUEUE_1000542", 20);
        failing_run(&telemetry, "ASYNC_QUEUE_1000543", 20);
        telemetry.flush();
        let spans = spans(&memory);
        let traces: Vec<Vec<&Document>> = ["ASYNC_QUEUE_1000541", "ASYNC_QUEUE_1000542", "ASYNC_QUEUE_1000543"]
            .iter()
            .map(|name| {
                let root = spans.iter().find(|span| text(span, "name") == *name).expect(name);
                let trace = text(root, "trace_id");
                spans.iter().filter(|span| text(span, "trace_id") == trace).collect()
            })
            .collect();
        // the first: root, service frame and the failed statement; its 20 fast statements are left out and counted
        let first: Vec<String> = traces[0].iter().map(|span| text(span, "name")).collect();
        assert_eq!(first.len(), 3, "{first:?}");
        let root = traces[0]
            .iter()
            .find(|span| text(span, "name") == "ASYNC_QUEUE_1000541")
            .unwrap();
        assert_eq!(attribute(root, "moqui.trace.omitted_spans"), 20.0);
        // the later ones keep the same: their failed spans with their parents, the rest counted
        for trace in &traces[1..] {
            assert_eq!(trace.len(), 3, "{trace:?}");
            assert!(trace.iter().all(|span| text(span, "status_code") == "ERROR"));
        }
        assert_eq!(spans.len(), 9);
        telemetry.shutdown();
    }

    #[test]
    fn past_its_full_trace_a_failed_trace_keeps_only_its_failed_spans() {
        let (telemetry, memory) = telemetry(r#"slow-statement-ms="0""#);
        let run = |name: &str| {
            let mut root = telemetry.start_span(name, SpanKind::Internal, None);
            root.set_attribute("moqui.job.root", Value::Bool(true));
            let frame = telemetry.start_span("ok frame", SpanKind::Internal, root.context());
            telemetry
                .start_child_span("sql", SpanKind::Client, frame.context().unwrap())
                .finish();
            frame.finish();
            let mut failed = telemetry.start_span("failed frame", SpanKind::Internal, root.context());
            failed.set_error("boom");
            failed.finish();
            root.finish();
        };
        run("job_1");
        run("job_2");
        telemetry.flush();
        let names = names(&memory);
        // the first whole (every statement, as slow-statement-ms is 0); the second its root and failed frame
        assert_eq!(names.iter().filter(|name| *name == "ok frame").count(), 1, "{names:?}");
        assert_eq!(names.iter().filter(|name| *name == "sql").count(), 1, "{names:?}");
        assert_eq!(
            names.iter().filter(|name| *name == "failed frame").count(),
            2,
            "{names:?}"
        );
        let second = spans(&memory)
            .into_iter()
            .find(|span| text(span, "name") == "job_2")
            .unwrap();
        assert_eq!(attribute(&second, "moqui.trace.omitted_spans"), 2.0);
        telemetry.shutdown();
    }

    #[test]
    fn a_kept_trace_stores_at_most_its_bound_of_spans_and_an_hour_at_most_its_bound_of_traces() {
        let (telemetry, memory) = telemetry(r#"kept-trace-spans="4" kept-traces-per-hour="1" slow-statement-ms="0""#);
        let run = |name: &str| {
            let mut root = telemetry.start_span(name, SpanKind::Internal, None);
            root.set_attribute("moqui.job.root", Value::Bool(true));
            for _ in 0..10 {
                telemetry
                    .start_span("frame", SpanKind::Internal, root.context())
                    .finish();
            }
            let mut failed = telemetry.start_span("failed frame", SpanKind::Internal, root.context());
            failed.set_error("boom");
            failed.finish();
            root.finish();
        };
        run("first_job");
        run("second_job");
        telemetry.flush();
        let names = names(&memory);
        // the first: its failed frame and 3 more, 4 in all; the second, of another root, past the hour's one full
        // trace: its failed frame only
        assert_eq!(
            names.iter().filter(|name| *name == "failed frame").count(),
            2,
            "{names:?}"
        );
        assert_eq!(names.iter().filter(|name| *name == "frame").count(), 3, "{names:?}");
        let omitted = |name: &str| {
            let root = spans(&memory)
                .into_iter()
                .find(|span| text(span, "name") == name)
                .unwrap();
            attribute(&root, "moqui.trace.omitted_spans")
        };
        assert_eq!(omitted("first_job"), 7.0);
        assert_eq!(omitted("second_job"), 10.0);
        telemetry.shutdown();
    }

    #[test]
    fn zero_settings_keep_every_failed_trace_whole() {
        let (telemetry, memory) = telemetry(
            r#"kept-trace-interval-seconds="0" slow-statement-ms="0" kept-traces-per-hour="0" kept-trace-spans="0""#,
        );
        failing_run(&telemetry, "ASYNC_QUEUE_1", 5);
        failing_run(&telemetry, "ASYNC_QUEUE_2", 5);
        telemetry.flush();
        // root, frame, 5 statements and the failed one, twice
        assert_eq!(spans(&memory).len(), 16);
        telemetry.shutdown();
    }

    #[test]
    fn a_head_sampled_trace_keeps_its_fast_statements() {
        let (telemetry, memory) = telemetry("");
        let sampled = telemetry.start_sampled_root("check", SpanKind::Internal);
        for _ in 0..3 {
            telemetry
                .start_child_span("sql", SpanKind::Client, sampled.context().unwrap())
                .finish();
        }
        sampled.finish();
        telemetry.flush();
        assert_eq!(names(&memory), ["sql", "sql", "sql", "check"]);
        telemetry.shutdown();
    }
}
