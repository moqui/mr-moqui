//! Idempotent metric rollups and per-signal retention, run by ordinary ServiceJobs.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use crate::context::ExecutionContextFactory;
use crate::entity::document::Document;
use crate::search::query::Query;
use crate::search::{SearchFacade, SearchRequest, SortField, Target};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// The most series one period's rollup has; what the others recorded in the period is left out of it.
const MAX_GROUPS: usize = 100_000;
/// The most rows one period's rollup reads; a period with more gets no rollup.
const MAX_ROLLUP_ROWS: usize = 2_000_000;
/// The rows one retention batch deletes (`telemetry@retention-batch-rows`).
const RETENTION_BATCH_ROWS: i64 = 5000;
/// How long one retention run deletes from one index (`telemetry@retention-max-minutes`).
const RETENTION_MAX_MINUTES: i64 = 30;

/// Delete each independent index/granularity even if one retention operation fails. A day-partitioned table first
/// drops the days wholly past retention, then deletes the rows left (the default partition and the cutoff's own day),
/// and has its partitions ahead made.
pub fn retain(factory: &ExecutionContextFactory) -> Result<Document, Error> {
    let facade = crate::search::installed(factory).ok_or_else(|| Error::new("search is not installed"))?;
    let _suppressed = super::suppress();
    let now = crate::user::now_millis();
    let mut deleted = 0_u64;
    let mut dropped = 0_u64;
    let mut failed = 0_i64;
    for index in crate::search::telemetry::TELEMETRY_INDEXES {
        facade.maintain_partitions(index);
    }
    // The rows past retention are deleted in batches, each its own transaction: one statement over a large table ran
    // past the statement timeout, was cancelled and deleted nothing, so the table grew without bound. A run deletes
    // for at most retention-max-minutes an index; the next run goes on.
    let batch = factory
        .conf_number::<i64>("telemetry", "retention-batch-rows", RETENTION_BATCH_ROWS)
        .clamp(1, 1_000_000) as usize;
    let budget = std::time::Duration::from_secs(
        factory
            .conf_number::<i64>("telemetry", "retention-max-minutes", RETENTION_MAX_MINUTES)
            .max(1) as u64
            * 60,
    );
    for (index, time, setting, default, granularity) in [
        ("otel_spans", "start", "span-retention-days", 7, None),
        ("otel_logs", "timestamp", "log-retention-days", 7, None),
        ("otel_errors", "last_seen", "error-retention-days", 90, None),
        ("monitor_annotations", "time", "annotation-retention-days", 730, None),
        ("browser_replays", "start", "replay-retention-days", 7, None),
        (
            "otel_metrics",
            "bucket_start",
            "minute-retention-days",
            7,
            Some("minute"),
        ),
        ("otel_metrics", "bucket_start", "hour-retention-days", 90, Some("hour")),
        ("otel_metrics", "bucket_start", "day-retention-days", 730, Some("day")),
    ] {
        let days = factory.conf_number::<i64>("telemetry", setting, default);
        if days <= 0 {
            continue;
        }
        let cutoff = now.saturating_sub(days.saturating_mul(DAY));
        match jiff::Timestamp::from_millisecond(cutoff)
            .map_err(|error| Error::new(error.to_string()))
            .and_then(|before| facade.drop_partitions_before(index, granularity, before))
        {
            Ok(count) => dropped += count,
            Err(error) => {
                failed += 1;
                tracing::error!(
                    index,
                    ?granularity,
                    "telemetry retention could not drop partitions: {error}"
                );
            }
        }
        let mut filters = vec![Query::range(time, None, Some(Value::I64(cutoff)))];
        if let Some(granularity) = granularity {
            filters.push(Query::eq("granularity", Value::string(granularity)));
        }
        match facade.delete_matching_in_batches(&Target::Index(index.to_string()), &Query::all(filters), batch, budget)
        {
            Ok(count) => deleted += count,
            Err(error) => {
                failed += 1;
                tracing::error!(index, ?granularity, "telemetry retention failed: {error}");
            }
        }
    }
    Ok(Document::from_iter([
        ("deleted".into(), Value::I64(deleted.min(i64::MAX as u64) as i64)),
        (
            "droppedPartitions".into(),
            Value::I64(dropped.min(i64::MAX as u64) as i64),
        ),
        ("failed".into(), Value::I64(failed)),
    ]))
}

/// Move each unpartitioned telemetry table (or only `index`) into day partitions, with `partition-telemetry` on. A
/// table that fails is logged and the others go on. Answers the tables moved, their rows, and the old tables kept for
/// the operator to drop.
pub fn partition_tables(factory: &ExecutionContextFactory, index: Option<&str>) -> Result<Document, Error> {
    let facade = crate::search::installed(factory).ok_or_else(|| Error::new("search is not installed"))?;
    let _suppressed = super::suppress();
    let mut moved = 0_i64;
    let mut rows = 0_u64;
    let mut kept = Vec::new();
    let mut failed = Vec::new();
    for name in crate::search::telemetry::TELEMETRY_INDEXES {
        if index.is_some_and(|wanted| wanted != *name) || crate::search::telemetry::partition_by(name).is_none() {
            continue;
        }
        match facade.partition_existing(name) {
            Ok(Some(report)) => {
                moved += 1;
                rows += report.rows;
                kept.push(Value::String(report.kept));
            }
            Ok(None) => {}
            Err(error) => {
                tracing::error!(index = name, "could not partition the telemetry table: {error}");
                failed.push(Value::String(format!("{name}: {error}")));
            }
        }
    }
    if let Some(wanted) = index {
        if crate::search::telemetry::partition_by(wanted).is_none() {
            return Err(Error::new(format!(
                "{wanted} is not a telemetry index that is partitioned by day"
            )));
        }
    }
    Ok(Document::from_iter([
        ("moved".into(), Value::I64(moved)),
        ("rows".into(), Value::I64(rows.min(i64::MAX as u64) as i64)),
        ("kept".into(), Value::List(kept)),
        ("failed".into(), Value::List(failed)),
    ]))
}

/// Replay completed periods with deterministic ids. Raw data is retained independently, so a
/// failed period can be retried without losing source evidence or doubling its counters.
pub fn rollup_metrics(factory: &ExecutionContextFactory) -> Result<Document, Error> {
    let facade = crate::search::installed(factory).ok_or_else(|| Error::new("search is not installed"))?;
    let _suppressed = super::suppress();
    let now = crate::user::now_millis();
    let over_rows = factory.extension(|_| Mutex::new(OverRows::default()));
    let mut written = 0_i64;
    let mut failed = 0_i64;
    for (source, target, width, max_periods) in [("minute", "hour", HOUR, 24), ("hour", "day", DAY, 7)] {
        let end = now.div_euclid(width) * width;
        let (latest, oldest) = match boundary(&facade, target, true)
            .and_then(|latest| boundary(&facade, source, false).map(|oldest| (latest, oldest)))
        {
            Ok(boundaries) => boundaries,
            Err(error) => {
                failed += 1;
                tracing::error!(source, target, "telemetry rollup boundary failed: {error}");
                continue;
            }
        };
        let Some(oldest) = oldest else {
            continue;
        };
        let mut cursor = latest
            .map_or(oldest, |latest| latest.saturating_sub(width))
            .div_euclid(width)
            * width;
        let first = oldest.div_euclid(width) * width;
        cursor = cursor.max(first);
        lock(&over_rows)
            .0
            .retain(|(of, start)| *of != source || *start >= first);
        let mut periods = 0;
        while cursor < end && periods < max_periods {
            if lock(&over_rows).0.contains(&(source, cursor)) {
                cursor += width;
                continue;
            }
            periods += 1;
            match read_period(&facade, source, cursor, cursor + width, target, width) {
                // its sums would be too low for every series: it gets none, and the periods after it go on
                Ok(None) => {
                    failed += 1;
                    lock(&over_rows).0.insert((source, cursor));
                    tracing::error!(
                        source,
                        target,
                        start = cursor,
                        "no telemetry rollup of a period with more than {MAX_ROLLUP_ROWS} rows; its detailed data stays \
                         until its age"
                    );
                }
                Ok(Some(documents)) => {
                    let mut complete = true;
                    for chunk in documents.chunks(256) {
                        match facade.index_entries("otel_metrics", chunk.to_vec()) {
                            Ok(count) if count == chunk.len() => written += count as i64,
                            Ok(count) => {
                                written += count as i64;
                                failed += 1;
                                complete = false;
                                tracing::error!(source, target, start = cursor, "partial telemetry rollup write");
                            }
                            Err(error) => {
                                failed += 1;
                                complete = false;
                                tracing::error!(
                                    source,
                                    target,
                                    start = cursor,
                                    "telemetry rollup write failed: {error}"
                                );
                            }
                        }
                    }
                    // Later periods depend on a complete watermark; independent chunks above still run.
                    if !complete {
                        break;
                    }
                }
                Err(error) => {
                    failed += 1;
                    tracing::error!(source, target, start = cursor, "telemetry rollup failed: {error}");
                    break;
                }
            }
            cursor += width;
        }
    }
    match rollup_client(&facade, now) {
        Ok(count) => written += count,
        Err(error) => {
            failed += 1;
            tracing::error!("client telemetry rollup failed: {error}");
        }
    }
    Ok(Document::from_iter([
        ("written".into(), Value::I64(written)),
        ("failed".into(), Value::I64(failed)),
    ]))
}

/// The client rollup metrics (telemetry/client.rs, C5.3): hour documents that outlive the 7-day client events and
/// attempts, by service, version and event or task, outcome and reason.
pub const CLIENT_EVENTS: &str = "moqui.client.events";
pub const ATTEMPT_COUNT: &str = "moqui.attempt.count";
pub const ATTEMPT_COST: &str = "moqui.attempt.cost_ms";
pub const ATTEMPT_INPUTS: &str = "moqui.attempt.inputs";
/// Bucket bounds of an attempt's time, in milliseconds, and of its inputs.
const COST_BOUNDS: &[f64] = &[
    100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10_000.0, 30_000.0, 60_000.0, 120_000.0, 300_000.0,
];
/// The tasks of one period's rollup with a series of their own, the most frequent; the attempts at others are `other`.
const MAX_TASKS: usize = 500;
const INPUT_BOUNDS: &[f64] = &[0.0, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0];
/// The attribute of a client rollup with the people (distinct `user.id`) its records are of, which cannot be counted once
/// the records are gone. A record with no user counts as nobody. A day has the most of any of its hours, the least that
/// it can be.
pub const PEOPLE: &str = "moqui.people";

/// Roll the completed hours since the last client rollup (at most the last 24) up from `otel_logs` events and
/// `otel_spans` attempts. Each hour's documents have fixed ids, so an hour done again replaces itself.
fn rollup_client(facade: &SearchFacade, now: i64) -> Result<i64, Error> {
    let end = now.div_euclid(HOUR) * HOUR;
    let mut latest = SearchRequest::new(Query::all(vec![
        Query::eq("granularity", Value::string("hour")),
        Query::is_in("name", vec![Value::string(CLIENT_EVENTS), Value::string(ATTEMPT_COUNT)]),
    ]));
    latest.limit = 1;
    latest.sort.push(SortField {
        field: "bucket_start".into(),
        descending: true,
    });
    let last = facade
        .search(&Target::Index("otel_metrics".into()), &latest)?
        .hits
        .first()
        .map(|hit| bucket_time(&hit.body))
        .transpose()?;
    // the last hour done is done again, for the records that came after it
    let mut cursor = last.unwrap_or(end - 24 * HOUR).max(end - 24 * HOUR);
    let mut written = 0;
    // most servers collect none (level off): two searches then, and not two for each hour
    if !any_since(facade, crate::search::telemetry::LOGS, client_logs(cursor, end))?
        && !any_since(facade, crate::search::telemetry::SPANS, client_attempts(cursor, end))?
    {
        return Ok(0);
    }
    while cursor < end {
        let logs = scan(
            facade,
            crate::search::telemetry::LOGS,
            client_logs(cursor, cursor + HOUR),
            "timestamp",
        )?;
        let spans = scan(
            facade,
            crate::search::telemetry::SPANS,
            client_attempts(cursor, cursor + HOUR),
            "start",
        )?;
        let documents = client_rollups(&logs, &spans, cursor, HOUR);
        if !documents.is_empty() {
            written += facade.index_entries("otel_metrics", documents)? as i64;
        }
        cursor += HOUR;
    }
    Ok(written)
}

/// The client events of a period.
fn client_logs(from: i64, thru: i64) -> Query {
    Query::all(vec![
        Query::exists("event_name"),
        Query::range("timestamp", Some(Value::I64(from)), Some(Value::I64(thru))),
    ])
}

/// The attempts that began in a period.
fn client_attempts(from: i64, thru: i64) -> Query {
    Query::all(vec![
        Query::eq("name", Value::string(super::client::ATTEMPT)),
        Query::range("start", Some(Value::I64(from)), Some(Value::I64(thru))),
    ])
}

/// Whether `index` has a record that matches `filter`.
fn any_since(facade: &SearchFacade, index: &str, filter: Query) -> Result<bool, Error> {
    let mut request = SearchRequest::new(filter);
    request.limit = 1;
    request.skip_total = true;
    Ok(!facade.search(&Target::Index(index.into()), &request)?.hits.is_empty())
}

/// Every record of `index` that matches `filter`, in pages by `time` (at most 200,000).
fn scan(facade: &SearchFacade, index: &str, filter: Query, time: &str) -> Result<Vec<Document>, Error> {
    let mut request = SearchRequest::new(filter);
    request.limit = 1000;
    request.sort = vec![
        SortField {
            field: time.into(),
            descending: false,
        },
        SortField {
            field: "__cursor".into(),
            descending: false,
        },
    ];
    let mut out = Vec::new();
    loop {
        let page = facade.search(&Target::Index(index.into()), &request)?;
        let complete = page.hits.len() < request.limit;
        if let Some(last) = page.hits.last() {
            request.search_after = Some(vec![
                last.body.get(time).cloned().unwrap_or(Value::Null),
                Value::string(format!("{}:{}", last.document_id, last.id)),
            ]);
        }
        out.extend(page.hits.into_iter().map(|hit| hit.body));
        if complete || out.len() >= 200_000 {
            break;
        }
    }
    Ok(out)
}

/// One client rollup series: its dimensions, the values of its records and the users they are of.
type Series = (Vec<(&'static str, String)>, Vec<f64>, HashSet<String>);

/// The client rollup documents of one period from its client events and attempt spans: `moqui.client.events` (a
/// count by service, version and event name), and by service, version, task, outcome and reason
/// `moqui.attempt.count`, `moqui.attempt.cost_ms` (a histogram of the attempts' times) and `moqui.attempt.inputs` (of
/// their input counts), each with how many people its records are of ([`PEOPLE`]).
pub fn client_rollups(logs: &[Document], spans: &[Document], bucket: i64, width: i64) -> Vec<Document> {
    let attribute = |document: &Document, key: &str| -> Option<Value> {
        document.get(key).cloned().or_else(|| match document.get("attributes") {
            Some(Value::Map(attributes)) => attributes.get(key).cloned(),
            _ => None,
        })
    };
    let text = |document: &Document, key: &str| {
        attribute(document, key)
            .map(|value| moqui_lib::object::to_plain_string(&value))
            .unwrap_or_default()
    };
    // series key -> (dimensions, values)
    let mut series: BTreeMap<(String, String), Series> = BTreeMap::new();
    let mut add = |name: &'static str, dimensions: Vec<(&'static str, String)>, value: f64, user: String| {
        let key = dimensions
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let item = series
            .entry((name.to_string(), key))
            .or_insert_with(|| (dimensions, Vec::new(), HashSet::new()));
        item.1.push(value);
        if !user.is_empty() {
            item.2.insert(user);
        }
    };
    for log in logs {
        let event = text(log, "event_name");
        if event.is_empty() {
            continue;
        }
        add(
            CLIENT_EVENTS,
            vec![
                ("service.name", text(log, "service.name")),
                ("service.version", text(log, "service.version")),
                ("event_name", event),
            ],
            1.0,
            text(log, "user.id"),
        );
    }
    let mut tasks: BTreeMap<String, usize> = BTreeMap::new();
    for span in spans {
        *tasks.entry(text(span, "moqui.attempt.task")).or_default() += 1;
    }
    let mut tasks: Vec<(String, usize)> = tasks.into_iter().collect();
    // the name decides between tasks of the same count, so the hour done again has the same series
    tasks.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let kept: HashSet<String> = tasks.into_iter().take(MAX_TASKS).map(|(task, _)| task).collect();
    for span in spans {
        let task = text(span, "moqui.attempt.task");
        let task = if kept.contains(&task) { task } else { "other".into() };
        let dimensions = vec![
            ("service.name", text(span, "service.name")),
            ("service.version", text(span, "service.version")),
            ("moqui.attempt.task", task),
            ("moqui.attempt.outcome", text(span, "moqui.attempt.outcome")),
            ("moqui.attempt.reason", text(span, "moqui.attempt.reason")),
        ];
        let user = text(span, "user.id");
        add(ATTEMPT_COUNT, dimensions.clone(), 1.0, user.clone());
        let nanos = super::number(span, "duration_nano");
        add(
            ATTEMPT_COST,
            dimensions.clone(),
            (nanos / 1_000_000.0).max(0.0),
            user.clone(),
        );
        let inputs = attribute(span, "moqui.input.count")
            .and_then(|value| moqui_lib::object::to_plain_string(&value).parse::<f64>().ok())
            .filter(|count| count.is_finite() && *count >= 0.0);
        if let Some(inputs) = inputs {
            add(ATTEMPT_INPUTS, dimensions, inputs, user);
        }
    }
    series
        .into_iter()
        .map(|((name, key), (dimensions, values, users))| {
            use sha2::Digest as _;
            let fingerprint = moqui_lib::codec::hex_encode(&sha2::Sha256::digest(format!("{name}\n{key}").as_bytes()));
            let mut document = Document::default();
            document.insert("_id".into(), Value::string(format!("{fingerprint}:hour:{bucket}")));
            document.insert("name".into(), Value::string(&name));
            document.insert("series_fingerprint".into(), Value::String(fingerprint));
            document.insert("bucket_start".into(), Value::I64(bucket));
            document.insert("bucket_end".into(), Value::I64(bucket + width));
            document.insert("granularity".into(), Value::string("hour"));
            document.insert("source.name".into(), Value::string("rollup"));
            document.insert("source.id".into(), Value::string("rollup"));
            let count = values.len() as i64;
            let sum: f64 = values.iter().sum();
            document.insert("count".into(), Value::I64(count));
            document.insert("sum".into(), Value::F64(sum));
            let bounds = match name.as_str() {
                ATTEMPT_COST => Some(COST_BOUNDS),
                ATTEMPT_INPUTS => Some(INPUT_BOUNDS),
                _ => None,
            };
            match bounds {
                Some(bounds) => {
                    document.insert("aggregation".into(), Value::string("histogram"));
                    document.insert(
                        "unit".into(),
                        Value::string(if name == ATTEMPT_COST { "ms" } else { "1" }),
                    );
                    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
                    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    document.insert("min".into(), Value::F64(min));
                    document.insert("max".into(), Value::F64(max));
                    let mut buckets = vec![0_i64; bounds.len() + 1];
                    for value in &values {
                        let index = bounds.iter().position(|bound| value <= bound).unwrap_or(bounds.len());
                        buckets[index] += 1;
                    }
                    document.insert(
                        "bounds".into(),
                        Value::List(bounds.iter().copied().map(Value::F64).collect()),
                    );
                    document.insert(
                        "buckets".into(),
                        Value::List(buckets.into_iter().map(Value::I64).collect()),
                    );
                }
                None => {
                    document.insert("aggregation".into(), Value::string("sum"));
                    document.insert("unit".into(), Value::string("1"));
                    document.insert("monotonic".into(), Value::Bool(true));
                    document.insert("bounds".into(), Value::List(Vec::new()));
                    document.insert("buckets".into(), Value::List(Vec::new()));
                }
            }
            let mut attributes = Document::default();
            for (key, value) in dimensions {
                if !value.is_empty() {
                    document.insert(key.into(), Value::string(&value));
                    attributes.insert(key.into(), Value::String(value));
                }
            }
            attributes.insert(PEOPLE.into(), Value::I64(users.len() as i64));
            document.insert("attributes".into(), Value::Map(attributes));
            document
        })
        .collect()
}

/// The newest or oldest period of the server's own metrics. The client rollups' are left out: they are written for the hours
/// up to now whether or not the server's were, so they do not say how far those are done.
fn boundary(facade: &SearchFacade, granularity: &str, descending: bool) -> Result<Option<i64>, Error> {
    let client = [CLIENT_EVENTS, ATTEMPT_COUNT, ATTEMPT_COST, ATTEMPT_INPUTS]
        .map(Value::string)
        .to_vec();
    let mut query = SearchRequest::new(Query::all(vec![
        Query::eq("granularity", Value::string(granularity)),
        Query::exclude(Query::is_in("name", client)),
    ]));
    query.limit = 1;
    query.skip_total = true;
    query.sort.push(SortField {
        field: "bucket_start".into(),
        descending,
    });
    facade
        .search(&Target::Index("otel_metrics".into()), &query)?
        .hits
        .first()
        .map(|hit| bucket_time(&hit.body))
        .transpose()
}

/// The periods found with more than [`MAX_ROLLUP_ROWS`] rows, by granularity and start, so a later run passes over them
/// without reading them again. Kept no longer than the detailed data of a period is.
#[derive(Default)]
struct OverRows(BTreeSet<(&'static str, i64)>);

fn read_period(
    facade: &SearchFacade,
    granularity: &str,
    start: i64,
    end: i64,
    target: &str,
    width: i64,
) -> Result<Option<Vec<Document>>, Error> {
    let mut request = SearchRequest::new(Query::all(vec![
        Query::eq("granularity", Value::string(granularity)),
        Query::range("bucket_start", Some(Value::I64(start)), Some(Value::I64(end))),
    ]));
    request.limit = 1000;
    request.skip_total = true;
    request.sort = vec![
        SortField {
            field: "bucket_start".into(),
            descending: false,
        },
        SortField {
            field: "__cursor".into(),
            descending: false,
        },
    ];
    let mut aggregate = RollupAccumulator::holding(MAX_GROUPS);
    let mut rows = 0;
    loop {
        let page = facade.search(&Target::Index("otel_metrics".into()), &request)?;
        if page.hits.is_empty() {
            break;
        }
        rows += page.hits.len();
        if rows > MAX_ROLLUP_ROWS {
            return Ok(None);
        }
        if let Some(last) = page.hits.last() {
            request.search_after = Some(vec![
                last.body.get("bucket_start").cloned().unwrap_or(Value::Null),
                Value::string(format!("{}:{}", last.document_id, last.id)),
            ]);
        }
        let complete = page.hits.len() < request.limit;
        for hit in page.hits {
            if let Err(error) = aggregate.push(hit.body, target, width) {
                tracing::error!(id = %hit.id, "telemetry rollup record skipped: {error}");
            }
        }
        if complete {
            break;
        }
    }
    aggregate.log_left_out(granularity, target, start);
    Ok(Some(aggregate.groups.into_values().collect()))
}

/// Histogram boundaries must match exactly; mismatched series are rejected rather than merged
/// into a misleading percentile. The caller retains the raw period for a corrected retry. At most [`MAX_GROUPS`] series.
pub fn rollup_documents(documents: Vec<Document>, granularity: &str, width: i64) -> Result<Vec<Document>, Error> {
    rollup_limited(documents, granularity, width, MAX_GROUPS)
}

/// [`rollup_documents`] of the first `max_groups` series.
pub(super) fn rollup_limited(
    documents: Vec<Document>,
    granularity: &str,
    width: i64,
    max_groups: usize,
) -> Result<Vec<Document>, Error> {
    let mut aggregate = RollupAccumulator::holding(max_groups);
    for document in documents {
        aggregate.push(document, granularity, width)?;
    }
    Ok(aggregate.groups.into_values().collect())
}

struct RollupAccumulator {
    groups: BTreeMap<String, Document>,
    bad: HashSet<String>,
    max_groups: usize,
    /// The series past `max_groups`, by a hash of their keys, and how many of them each source sent.
    left_out: HashSet<u64>,
    left_out_by_source: BTreeMap<String, usize>,
}

impl RollupAccumulator {
    fn holding(max_groups: usize) -> Self {
        Self {
            groups: BTreeMap::new(),
            bad: HashSet::new(),
            max_groups,
            left_out: HashSet::new(),
            left_out_by_source: BTreeMap::new(),
        }
    }

    /// Say how many series the rollup of the period from `start` is without, and which sources sent the most of them.
    fn log_left_out(&self, source: &str, target: &str, start: i64) {
        if self.left_out.is_empty() {
            return;
        }
        let mut senders: Vec<(&String, &usize)> = self.left_out_by_source.iter().collect();
        senders.sort_by(|left, right| right.1.cmp(left.1));
        let most: Vec<String> = senders
            .iter()
            .take(5)
            .map(|(name, count)| format!("{name}: {count}"))
            .collect();
        tracing::error!(
            source,
            target,
            start,
            "telemetry rollup holds {} series and leaves out {} more, the most from {}",
            self.max_groups,
            self.left_out.len(),
            most.join(", ")
        );
    }

    fn push(&mut self, mut document: Document, granularity: &str, width: i64) -> Result<(), Error> {
        let bucket = bucket_time(&document)?.div_euclid(width) * width;
        let series = super::text(&document, "series_fingerprint");
        if series.is_empty() {
            return Err(Error::new("metric has no series fingerprint"));
        }
        let key = format!("{series}:{granularity}:{bucket}");
        if self.bad.contains(&key) {
            return Ok(());
        }
        // a new series past the limit is left out whole; those begun before it go on
        if self.groups.len() + self.bad.len() >= self.max_groups && !self.groups.contains_key(&key) {
            use std::hash::BuildHasher as _;
            if self
                .left_out
                .insert(foldhash::fast::FixedState::default().hash_one(&key))
            {
                let sender = super::text(&document, "source.name");
                *self.left_out_by_source.entry(sender).or_default() += 1;
            }
            return Ok(());
        }
        if super::text(&document, "aggregation") == "exponential_histogram" {
            let normalized = (|| {
                if matches!(
                    super::text(&document, "aggregation_temporality").as_str(),
                    "2" | "AGGREGATION_TEMPORALITY_CUMULATIVE"
                ) {
                    return Err(Error::new(
                        "raw cumulative exponential histogram cannot be rolled up without interval data",
                    ));
                }
                let point = document
                    .get("exponential_histogram")
                    .ok_or_else(|| Error::new("exponential histogram population missing"))?;
                let histogram = super::exponential::Histogram::parse(&moqui_lib::json::to_json(point))?;
                histogram.store(&mut document);
                Ok(())
            })();
            if let Err(error) = normalized {
                self.groups.remove(&key);
                self.bad.insert(key);
                return Err(error);
            }
        }
        if let Some(group) = self.groups.get_mut(&key) {
            if let Err(error) = merge(group, &document) {
                self.groups.remove(&key);
                self.bad.insert(key);
                return Err(error);
            }
        } else {
            let mut group = document;
            group.insert("_id".into(), Value::string(&key));
            group.insert("granularity".into(), Value::string(granularity));
            group.insert("bucket_start".into(), Value::I64(bucket));
            group.insert("bucket_end".into(), Value::I64(bucket + width));
            self.groups.insert(key, group);
        }
        Ok(())
    }
}

fn metric_time(document: &Document, key: &str) -> Option<i64> {
    document
        .get(key)
        .and_then(crate::search::postgres::compile::parse_date_bound)
        .map(|time| time.as_millisecond())
}
fn bucket_time(document: &Document) -> Result<i64, Error> {
    metric_time(document, "bucket_start").ok_or_else(|| Error::new("metric bucket_start is missing or invalid"))
}

/// A value of a document's `attributes`.
fn attribute<'a>(document: &'a Document, key: &str) -> Option<&'a Value> {
    match document.get("attributes") {
        Some(Value::Map(attributes)) => attributes.get(key),
        _ => None,
    }
}

fn merge(group: &mut Document, document: &Document) -> Result<(), Error> {
    if group.get("aggregation") != document.get("aggregation") {
        return Err(Error::new("cannot merge different metric aggregations"));
    }
    if super::text(group, "aggregation") == "exponential_histogram" {
        let point = |document: &Document| {
            let value = document
                .get("exponential_histogram")
                .ok_or_else(|| Error::new("exponential histogram population missing"))?;
            super::exponential::Histogram::parse(&moqui_lib::json::to_json(value))
        };
        point(group)?.merge(&point(document)?)?.store(group);
        return Ok(());
    }
    if metric_time(document, "last_time") >= metric_time(group, "last_time") {
        for key in ["last", "last_time"] {
            if let Some(value) = document.get(key) {
                group.insert(key.into(), value.clone());
            }
        }
    }
    let number = |value: &Value| {
        moqui_lib::object::to_plain_string(value)
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
    };
    let integer = |value: &Value| {
        moqui_lib::object::to_plain_string(value)
            .parse::<i64>()
            .ok()
            .filter(|number| *number >= 0)
    };
    if let Some(people) = attribute(document, PEOPLE).and_then(integer) {
        let most = attribute(group, PEOPLE)
            .and_then(integer)
            .map_or(people, |of| of.max(people));
        if let Some(Value::Map(attributes)) = group.get_mut("attributes") {
            attributes.insert(PEOPLE.into(), Value::I64(most));
        }
    }
    let count = group
        .get("count")
        .and_then(integer)
        .zip(document.get("count").and_then(integer))
        .and_then(|(old, new)| old.checked_add(new))
        .ok_or_else(|| Error::new("invalid or overflowing metric count"))?;
    group.insert("count".into(), Value::I64(count));
    for (key, minimum) in [("sum", None), ("min", Some(true)), ("max", Some(false))] {
        if let Some((old, new)) = group.get(key).and_then(number).zip(document.get(key).and_then(number)) {
            let merged = match minimum {
                None => old + new,
                Some(true) => old.min(new),
                Some(false) => old.max(new),
            };
            if !merged.is_finite() {
                return Err(Error::new("non-finite metric aggregate"));
            }
            group.insert(key.into(), Value::F64(merged));
        } else {
            // An absent interval statistic cannot be reconstructed from the other intervals.
            group.shift_remove(key);
        }
    }
    if group.get("bounds") != document.get("bounds") {
        return Err(Error::new("cannot merge metric histogram boundaries"));
    }
    if let Some(Value::List(incoming)) = document.get("buckets") {
        if let Some(Value::List(buckets)) = group.get_mut("buckets") {
            if buckets.len() != incoming.len() {
                return Err(Error::new("cannot merge metric histogram bucket counts"));
            }
            for (bucket, incoming) in buckets.iter_mut().zip(incoming) {
                let value = integer(bucket)
                    .zip(integer(incoming))
                    .and_then(|(old, new)| old.checked_add(new))
                    .ok_or_else(|| Error::new("invalid or overflowing histogram bucket"))?;
                *bucket = Value::I64(value);
            }
        }
    }
    Ok(())
}

/// Merge explicit histogram buckets across compatible series and periods.
pub fn merge_histogram_buckets(documents: &[Document]) -> Result<(Vec<f64>, Vec<u64>), Error> {
    let mut bounds = None;
    let mut counts = Vec::<u64>::new();
    let mut total = 0_u64;
    for document in documents {
        let Some(Value::List(bound_values)) = document.get("bounds") else {
            return Err(Error::new("histogram bounds are missing"));
        };
        let Some(Value::List(count_values)) = document.get("buckets") else {
            return Err(Error::new("histogram buckets are missing"));
        };
        let incoming_bounds = bound_values
            .iter()
            .map(|value| {
                moqui_lib::object::to_plain_string(value)
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| Error::new("invalid histogram boundary"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let incoming_counts = count_values
            .iter()
            .map(|value| {
                let text = match value {
                    Value::I32(value) => value.to_string(),
                    Value::I64(value) => value.to_string(),
                    Value::Decimal(value) => value.normalize().to_string(),
                    Value::String(value) => value.clone(),
                    _ => return Err(Error::new("histogram bucket counts require exact nonnegative integers")),
                };
                text.parse::<u64>()
                    .map_err(|_| Error::new("histogram bucket counts require exact nonnegative integers"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if incoming_counts.len() != incoming_bounds.len() + 1
            || incoming_bounds.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::new("invalid histogram boundaries or bucket count"));
        }
        for count in &incoming_counts {
            total = total
                .checked_add(*count)
                .ok_or_else(|| Error::new("histogram observation total overflows u64"))?;
        }
        if let Some(bounds) = &bounds {
            if bounds != &incoming_bounds {
                return Err(Error::new("cannot merge different histogram boundaries"));
            }
        } else {
            counts = vec![0; incoming_counts.len()];
            bounds = Some(incoming_bounds);
        }
        for (count, incoming) in counts.iter_mut().zip(incoming_counts) {
            *count = count
                .checked_add(incoming)
                .ok_or_else(|| Error::new("histogram bucket count overflows u64"))?;
        }
    }
    Ok((bounds.unwrap_or_default(), counts))
}

/// Linear interpolation within a bucket; the unbounded last bucket reports its lower bound.
pub fn histogram_percentile(bounds: &[f64], counts: &[u64], quantile: f64) -> Option<f64> {
    if counts.len() != bounds.len() + 1
        || !quantile.is_finite()
        || !(0.0..=1.0).contains(&quantile)
        || bounds.iter().any(|bound| !bound.is_finite())
        || bounds.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return None;
    }
    let total = counts
        .iter()
        .try_fold(0_u64, |total, count| total.checked_add(*count))?;
    if total == 0 {
        return None;
    }
    let target = quantile * total as f64;
    let mut previous = 0_u64;
    for (index, count) in counts.iter().copied().enumerate() {
        let next = previous.checked_add(count)?;
        if count > 0 && next as f64 >= target {
            let lower = index
                .checked_sub(1)
                .and_then(|index| bounds.get(index))
                .copied()
                .unwrap_or_else(|| bounds.first().copied().unwrap_or(0.0).min(0.0));
            let upper = bounds.get(index).copied().unwrap_or(lower);
            let fraction = ((target - previous as f64) / count as f64).clamp(0.0, 1.0);
            let value = lower * (1.0 - fraction) + upper * fraction;
            return value.is_finite().then_some(value);
        }
        previous = next;
    }
    bounds.last().copied()
}
