//! Running totals of the metrics this server received (OTLP and scrape targets), for the Prometheus text on `/metrics`.
//! Received points are deltas once decoded, so a sum or histogram series adds them up since start and a gauge keeps its
//! last value. An exponential histogram series merges its deltas into one exponential histogram at scale 0 or coarser,
//! which `/metrics` writes as classic power-of-two buckets ([`super::exponential::Histogram::classic`]); its sum is known
//! only while every point carried one (OTLP's sum is optional), and once one did not, `_sum` is left out rather than
//! written short of the observations `_count` holds. Series are keyed
//! by the decoder's fingerprint and bounded; a series past the bound is counted, not kept.
use std::collections::{BTreeMap, HashMap};

use moqui_lib::object::{to_plain_string, Value};

use super::exponential::Histogram;
use crate::entity::document::Document;

/// Received series kept for `/metrics`.
pub const MAX_SERIES: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Counter,
    UpDown,
    Gauge,
    Histogram,
}

#[derive(Clone, Debug)]
pub struct Series {
    pub name: String,
    pub unit: String,
    pub kind: Kind,
    /// Attributes (as label names), then `service_name`, `service_instance_id` and `source` (which win over an attribute of that name).
    pub labels: BTreeMap<String, String>,
    pub value: f64,
    pub count: u64,
    pub bounds: Vec<f64>,
    pub buckets: Vec<u64>,
    /// An exponential histogram's population since start (its kind is [`Kind::Histogram`], with no bounds or buckets).
    pub(super) exponential: Option<Histogram>,
}

#[derive(Default)]
pub struct Received {
    pub series: HashMap<String, Series>,
    /// Series not kept because [`MAX_SERIES`] were held, and points whose shape changed (counted once each).
    pub overflow: u64,
}

fn text(document: &Document, key: &str) -> String {
    document.get(key).map(to_plain_string).unwrap_or_default()
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .map(to_plain_string)
        .and_then(|text| text.parse::<f64>().ok())
        .filter(|value| value.is_finite())
}

fn list(document: &Document, key: &str) -> Vec<f64> {
    match document.get(key) {
        Some(Value::List(values)) => values.iter().filter_map(|value| number(Some(value))).collect(),
        _ => Vec::new(),
    }
}

/// A Prometheus label name, `[a-zA-Z_][a-zA-Z0-9_]*`.
fn label_name(key: &str) -> String {
    let mut out: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

impl Received {
    /// Add the points of decoded `otel_metrics` documents. A point that cannot be added (an exponential histogram that
    /// does not parse or overflows, a histogram whose shape changed) is counted in [`Self::overflow`].
    pub fn record(&mut self, documents: &[Document]) {
        for document in documents {
            let aggregation = text(document, "aggregation");
            let kind = match (aggregation.as_str(), document.get("monotonic")) {
                ("sum", Some(Value::Bool(false))) => Kind::UpDown,
                ("sum", _) => Kind::Counter,
                ("gauge", _) => Kind::Gauge,
                ("histogram" | "exponential_histogram", _) => Kind::Histogram,
                _ => continue,
            };
            // scale 0 at the finest, so the bounds written are powers of two and stay the same from scrape to scrape
            let exponential = (aggregation == "exponential_histogram").then(|| {
                let point = document.get("exponential_histogram").map(moqui_lib::json::to_json);
                let mut histogram = Histogram::parse(&point.unwrap_or_default())?;
                histogram.coarsen(0)?;
                Ok::<_, moqui_lib::error::Error>(histogram)
            });
            let exponential = match exponential.transpose() {
                Ok(exponential) => exponential,
                Err(_) => {
                    self.overflow += 1;
                    continue;
                }
            };
            let key = text(document, "series_fingerprint");
            let name = text(document, "name");
            if key.is_empty() || name.is_empty() {
                continue;
            }
            let bounds = list(document, "bounds");
            let buckets: Vec<u64> = list(document, "buckets")
                .into_iter()
                .map(|value| value.max(0.0) as u64)
                .collect();
            if !self.series.contains_key(&key) {
                if self.series.len() >= MAX_SERIES {
                    self.overflow += 1;
                    continue;
                }
                let mut labels = BTreeMap::new();
                if let Some(Value::Map(attributes)) = document.get("attributes") {
                    for (key, value) in attributes {
                        labels.insert(label_name(key), to_plain_string(value));
                    }
                }
                for (label, field) in [
                    ("service_name", "service.name"),
                    ("service_instance_id", "service.instance.id"),
                    ("source", "source.name"),
                ] {
                    let value = text(document, field);
                    if !value.is_empty() {
                        labels.insert(label.into(), value);
                    }
                }
                self.series.insert(
                    key.clone(),
                    Series {
                        name,
                        unit: text(document, "unit"),
                        kind: kind.clone(),
                        labels,
                        value: 0.0,
                        count: 0,
                        buckets: vec![0; buckets.len()],
                        bounds: bounds.clone(),
                        exponential: None,
                    },
                );
            }
            let Some(series) = self.series.get_mut(&key) else {
                continue;
            };
            match kind {
                Kind::Gauge => {
                    if let Some(value) = number(document.get("last")).or_else(|| number(document.get("sum"))) {
                        series.value = value;
                    }
                }
                Kind::Counter | Kind::UpDown => series.value += number(document.get("sum")).unwrap_or(0.0),
                Kind::Histogram if exponential.is_some() || series.exponential.is_some() => {
                    // a classic point to an exponential series or the other way is a changed shape
                    let merged = match (&series.exponential, exponential) {
                        (_, None) => None,
                        (None, Some(point)) if series.count == 0 && series.bounds.is_empty() => Some(point),
                        (None, Some(_)) => None,
                        (Some(total), Some(point)) => total.merge(&point).ok(),
                    };
                    match merged {
                        Some(merged) => series.exponential = Some(merged),
                        None => self.overflow += 1,
                    }
                }
                Kind::Histogram => {
                    if bounds != series.bounds || buckets.len() != series.buckets.len() {
                        self.overflow += 1;
                        continue;
                    }
                    series.value += number(document.get("sum")).unwrap_or(0.0);
                    series.count += number(document.get("count")).unwrap_or(0.0) as u64;
                    for (total, add) in series.buckets.iter_mut().zip(&buckets) {
                        *total += add;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moqui_lib::object::Value;

    fn document(pairs: &[(&str, Value)]) -> Document {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect()
    }

    #[test]
    fn sums_add_up_gauges_keep_the_last_and_histograms_merge() {
        let mut received = Received::default();
        let base = |fingerprint: &str, aggregation: &str| {
            vec![
                ("series_fingerprint", Value::string(fingerprint)),
                ("name", Value::string("jobs")),
                ("aggregation", Value::string(aggregation)),
                ("service.name", Value::string("worker")),
                ("source.name", Value::string("edge")),
            ]
        };
        for sum in [3.0, 4.0] {
            let mut pairs = base("c", "sum");
            pairs.push(("monotonic", Value::Bool(true)));
            pairs.push(("sum", Value::F64(sum)));
            received.record(&[document(&pairs)]);
        }
        for last in [7.0, 2.0] {
            let mut pairs = base("g", "gauge");
            pairs.push(("last", Value::F64(last)));
            received.record(&[document(&pairs)]);
        }
        for _ in 0..2 {
            let mut pairs = base("h", "histogram");
            pairs.extend([
                ("sum", Value::F64(1.5)),
                ("count", Value::I64(3)),
                ("bounds", Value::List(vec![Value::F64(1.0)])),
                ("buckets", Value::List(vec![Value::I64(2), Value::I64(1)])),
            ]);
            received.record(&[document(&pairs)]);
        }
        assert_eq!(received.series["c"].value, 7.0);
        assert_eq!(received.series["c"].kind, Kind::Counter);
        assert_eq!(received.series["g"].value, 2.0);
        assert_eq!(received.series["h"].count, 6);
        assert_eq!(received.series["h"].buckets, [4, 2]);
        assert_eq!(received.series["c"].labels["service_name"], "worker");
        assert_eq!(received.series["c"].labels["source"], "edge");
    }

    /// An exponential histogram's deltas merge at scale 0 whatever their own scale, and its classic buckets are
    /// cumulative: the negative buckets and the zero count are in every bound above them.
    #[test]
    fn exponential_deltas_merge_across_a_scale_change() {
        let mut received = Received::default();
        let point = |histogram: serde_json::Value| {
            document(&[
                ("series_fingerprint", Value::string("e")),
                ("name", Value::string("rpc.duration")),
                ("aggregation", Value::string("exponential_histogram")),
                ("exponential_histogram", moqui_lib::json::from_json(&histogram)),
            ])
        };
        // (1, 2] in two buckets at scale 1, then (2, 4] and [-2, -1) at scale 0
        received.record(&[point(serde_json::json!({"scale":1,"count":4,"zeroCount":1,"sum":5.0,
            "positive":{"offset":0,"bucketCounts":[1,2]}}))]);
        received.record(&[point(serde_json::json!({"scale":0,"count":6,"sum":7.0,
            "positive":{"offset":1,"bucketCounts":[4]},"negative":{"offset":0,"bucketCounts":[2]}}))]);
        let series = &received.series["e"];
        assert_eq!(series.kind, Kind::Histogram);
        let histogram = series.exponential.as_ref().unwrap();
        assert_eq!((histogram.count(), histogram.sum()), (10, Some(12.0)));
        assert_eq!(histogram.classic().unwrap(), [(-1.0, 2), (0.0, 3), (2.0, 6), (4.0, 10)]);
        // a classic point to the exponential series is a changed shape, and one that does not parse is counted too
        let mut classic = point(serde_json::json!({}));
        classic.insert("aggregation".into(), Value::string("histogram"));
        received.record(&[classic, point(serde_json::json!({"count":1}))]);
        assert_eq!(received.overflow, 2);
        assert_eq!(received.series["e"].exponential.as_ref().unwrap().count(), 10);
        // a point with no sum leaves the series' sum unknown from then on
        received.record(&[point(serde_json::json!({"count":1,"zeroCount":1}))]);
        let histogram = received.series["e"].exponential.as_ref().unwrap();
        assert_eq!((histogram.count(), histogram.sum()), (11, None));
    }

    #[test]
    fn series_past_the_bound_are_counted_not_kept() {
        let mut received = Received::default();
        let documents: Vec<Document> = (0..MAX_SERIES + 3)
            .map(|n| {
                document(&[
                    ("series_fingerprint", Value::string(n.to_string())),
                    ("name", Value::string("g")),
                    ("aggregation", Value::string("gauge")),
                    ("last", Value::F64(1.0)),
                ])
            })
            .collect();
        received.record(&documents);
        assert_eq!(received.series.len(), MAX_SERIES);
        assert_eq!(received.overflow, 3);
    }
}
