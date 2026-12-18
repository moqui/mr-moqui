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

//! `HTTPRoute` weights for stateless canaries (plan 16 §4.2, §3.1). Only the targeted path prefixes split between
//! the colors. Every other path stays on blue. The route carries the rollout ID and step as labels, so a repeat of an
//! interrupted transition writes the same object.

use serde_json::{json, Value};

use super::cohort::BUCKETS;

/// The colors' backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backends {
    pub blue: String,
    pub green: String,
    pub port: u16,
}

/// What one route write intends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteIntent<'a> {
    pub name: &'a str,
    pub namespace: &'a str,
    pub gateway: &'a str,
    pub host: &'a str,
    pub rollout_id: &'a str,
    pub step: usize,
    /// Path prefixes under the canary. Empty means no split.
    pub targeted: &'a [String],
    /// Green weight in basis points.
    pub green_bp: u32,
}

fn backend(name: &str, port: u16, weight: u32) -> Value {
    json!({ "name": name, "port": port, "weight": weight })
}

/// The `HTTPRoute` object. A green weight of 0 still lists green with weight 0, so the abort write is one patch.
#[must_use]
pub fn http_route(intent: &RouteIntent, backends: &Backends) -> Value {
    let green = intent.green_bp.min(BUCKETS);
    let mut paths: Vec<&String> = intent.targeted.iter().collect();
    paths.sort();
    paths.dedup();
    let mut rules: Vec<Value> = paths
        .into_iter()
        .map(|path| {
            json!({
                "matches": [{ "path": { "type": "PathPrefix", "value": path } }],
                "backendRefs": [
                    backend(&backends.blue, backends.port, BUCKETS - green),
                    backend(&backends.green, backends.port, green),
                ],
            })
        })
        .collect();
    rules.push(json!({
        "matches": [{ "path": { "type": "PathPrefix", "value": "/" } }],
        "backendRefs": [backend(&backends.blue, backends.port, 1)],
    }));
    json!({
        "apiVersion": "gateway.networking.k8s.io/v1",
        "kind": "HTTPRoute",
        "metadata": {
            "name": intent.name,
            "namespace": intent.namespace,
            "labels": {
                "app.kubernetes.io/managed-by": "moqui-rollout",
                "moqui.rollout/id": intent.rollout_id,
                "moqui.rollout/step": intent.step.to_string(),
            },
        },
        "spec": {
            "parentRefs": [{ "name": intent.gateway }],
            "hostnames": [intent.host],
            "rules": rules,
        },
    })
}

/// The green weight that a route sends to a path, in basis points of the route's total weight.
#[must_use]
pub fn green_share(route: &Value, path: &str, green: &str) -> u32 {
    let rules = route["spec"]["rules"].as_array().cloned().unwrap_or_default();
    // the longest matching prefix decides, as in the Gateway API
    let best = rules
        .iter()
        .filter_map(|rule| {
            let prefix = rule["matches"][0]["path"]["value"].as_str()?;
            let hit =
                path == prefix || prefix == "/" || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'));
            hit.then_some((prefix.len(), rule))
        })
        .max_by_key(|(len, _)| *len);
    let Some((_, rule)) = best else {
        return 0;
    };
    let refs = rule["backendRefs"].as_array().cloned().unwrap_or_default();
    let weight = |r: &Value| r["weight"].as_u64().unwrap_or(1);
    let total: u64 = refs.iter().map(weight).sum();
    let to_green: u64 = refs.iter().filter(|r| r["name"] == green).map(weight).sum();
    if total == 0 {
        return 0;
    }
    u32::try_from(to_green * u64::from(BUCKETS) / total).unwrap_or(BUCKETS)
}

/// Did the controller accept the route at its current generation? The bake window starts only then (§3.1).
#[must_use]
pub fn reconciled(observed: &Value) -> bool {
    let Some(generation) = observed["metadata"]["generation"].as_i64() else {
        return false;
    };
    let parents = observed["status"]["parents"].as_array().cloned().unwrap_or_default();
    !parents.is_empty()
        && parents.iter().all(|parent| {
            parent["conditions"].as_array().is_some_and(|conditions| {
                conditions.iter().any(|c| {
                    c["type"] == "Accepted"
                        && c["status"] == "True"
                        && c["observedGeneration"].as_i64().is_some_and(|g| g >= generation)
                })
            })
        })
}
