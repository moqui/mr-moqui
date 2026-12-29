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

//! Eligible managed endpoints for one model. Resolve locality once, before computing affinity,
//! so the retry path cannot widen the set (plans/archive/Candle-Vulkan.md §7).

use crate::conf::{EndpointConf, ProtocolId, Secret};
use crate::registry::{Endpoint, Registry, Source, Target};
use crate::{flag_of, int_of, text_of};
use moqui_core::entity::EntityValue;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) const POOL: &str = "managed-helpers";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    pub endpoint: EndpointConf,
    priority: i64,
    weight: u32,
    load: u32,
    vision: bool,
}

fn count(json: &Json) -> u32 {
    json.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or_default()
}

pub(crate) fn populate(registry: &mut Registry, helpers: &[EntityValue], rows: &[EntityValue]) {
    let mut available = BTreeMap::new();
    let mut contained = None;
    for h in helpers {
        if flag_of(h, "disabled") == Some(true) || text_of(h, "state").as_deref() != Some("ready") {
            continue;
        }
        let Some(id) = text_of(h, "helperId").filter(|id| super::valid_id(id)) else {
            continue;
        };
        let Some(base) = text_of(h, "baseUrl").and_then(|url| super::address(&url).ok()) else {
            continue;
        };
        let Some(status) = text_of(h, "statusJson").and_then(|s| serde_json::from_str::<Json>(&s).ok()) else {
            continue;
        };
        if status["version"].as_u64() != Some(super::VERSION) || status["paired"] != true {
            continue;
        }
        let Some(key) = super::secrets::named(&super::key_name(&id, &base, "inference")) else {
            registry.problems.push(format!("ML helper {id} has no inference key"));
            continue;
        };
        let mut endpoint = EndpointConf::new(format!("helper-{id}"), ProtocolId::ChatCompletions, base);
        if registry.endpoints.contains_key(&endpoint.id) {
            registry
                .problems
                .push(format!("The endpoint id {} is already in use", endpoint.id));
            continue;
        }
        endpoint.helper_id = Some(id.clone());
        endpoint.helper_certificate = text_of(h, "tlsCertificate");
        if text_of(h, "appInstanceId").is_some() && endpoint.helper_certificate.is_none() {
            continue;
        }
        endpoint.local = flag_of(h, "isLocal") == Some(true);
        endpoint.api_key = Some(Secret(key.to_string()));
        endpoint.allow_private_network = true;
        endpoint.max_concurrent = Some(count(&status["maxConcurrent"]).max(1));
        let fresh = h
            .get("lastSeen")
            .and_then(crate::millis_of)
            .is_some_and(|t| (0..30_000).contains(&jiff::Timestamp::now().as_millisecond().saturating_sub(t)));
        if fresh {
            endpoint.helper_queue = status["queued"]
                .as_array()
                .map(|queues| queues.iter().fold(0u32, |n, q| n.saturating_add(count(&q["waiting"]))));
        }
        registry.managed.insert(
            endpoint.id.clone(),
            Endpoint {
                conf: endpoint.clone(),
                source: Source::Database,
            },
        );
        // A sample is only a short-lived hint. Capacity observed in this process is live.
        let load = if fresh { count(&status["inFlight"]) } else { 0 };
        if flag_of(h, "localRole") == Some(true) && endpoint.local {
            contained = Some((endpoint, load, status));
        } else {
            available.insert(id, (endpoint, load));
        }
    }
    if let Some((endpoint, load, status)) = contained {
        contain(registry, &endpoint, load, &status);
    }
    let mut modes = BTreeMap::new();
    let mut conflicted = std::collections::BTreeSet::new();
    for row in rows {
        let Some(mid) = text_of(row, "modelId") else { continue };
        let Some(model) = registry.models.get(&mid) else {
            continue;
        };
        if model.conf.endpoint != POOL {
            continue;
        }
        if flag_of(row, "available") != Some(true) || flag_of(row, "disabled") == Some(true) {
            continue;
        }
        let Some((endpoint, load)) = text_of(row, "helperId").and_then(|id| available.get(&id)) else {
            continue;
        };
        let Some(mode) = text_of(row, "mode") else { continue };
        if modes.insert(mid.clone(), mode.clone()).is_some_and(|old| old != mode) {
            conflicted.insert(mid.clone());
        }
        if mode != "chat" {
            registry.non_chat.insert(mid.clone());
        }
        let weight = int_of(row, "weight").unwrap_or(1).clamp(1, 1000) as u32;
        let priority = int_of(row, "priority").unwrap_or(1);
        registry.pools.entry(mid).or_default().push(Member {
            endpoint: endpoint.clone(),
            priority,
            load: *load,
            vision: flag_of(row, "vision") == Some(true),
            weight,
        });
    }
    for (mid, members) in &registry.pools {
        if let Some(model) = registry.models.get_mut(mid) {
            // Images can fail over only between helpers that can all process them.
            model.conf.behavior.vision = Some(members.iter().all(|m| m.vision));
        }
    }
    for mid in conflicted {
        registry.pools.remove(&mid);
        registry
            .problems
            .push(format!("ML helpers disagree on the mode of {mid}"));
    }
}

/// Send the chat models of the `local` endpoint that the local helper in a container serves to it. The rest, and all of
/// them once it is off or offline, stay with the server's own helper process, which knows the modes, revisions and query
/// forms the API does not carry.
fn contain(registry: &mut Registry, endpoint: &EndpointConf, load: u32, status: &Json) {
    let served: BTreeMap<&str, bool> = status["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["mode"] == "chat")
        .filter_map(|model| Some((model["id"].as_str()?, model["vision"] == true)))
        .collect();
    let endpoints = &registry.endpoints;
    for (id, model) in &mut registry.models {
        let on_local = endpoints
            .get(&model.conf.endpoint)
            .is_some_and(|endpoint| endpoint.conf.protocol == ProtocolId::Local);
        let Some(vision) = served.get(model.conf.name.as_str()).filter(|_| on_local) else {
            continue;
        };
        // The helper gives its scripts their own options at each effort, as the model's levels do in process.
        if !model.conf.reasoning.is_empty() {
            model.conf.reasoning = super::efforts();
        }
        model.conf.behavior.vision = Some(*vision);
        model.conf.behavior.prompt_cache_key = Some(true);
        registry.contained.insert(
            id.clone(),
            Member {
                endpoint: endpoint.clone(),
                priority: 1,
                weight: 1,
                load,
                vision: *vision,
            },
        );
    }
}

fn score(member: &Member, key: &str) -> f64 {
    let hash = Sha256::digest(format!("{key}\0{}", member.endpoint.id));
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&hash[..8]);
    let uniform = (u64::from_be_bytes(bytes) as f64 + 1.0) / (u64::MAX as f64 + 1.0);
    -uniform.ln() / f64::from(member.weight)
}

/// Weighted rendezvous hashing for the preferred member. Spares are ordered by utilization.
/// Targets with no pool use their normal endpoint without allocation.
pub(crate) fn ordered(target: &Target, key: Option<&str>) -> Vec<EndpointConf> {
    let mut members = target.endpoint.members.clone();
    let rank = |m: &Member| {
        let cap = m
            .endpoint
            .max_concurrent
            .unwrap_or(u32::MAX)
            .min(target.model.behavior.max_concurrency.unwrap_or(u32::MAX))
            .max(1);
        let load = m.load.max(crate::provider::in_flight(&m.endpoint.id));
        (load >= cap, m.priority, u64::from(load) * 1_000_000 / u64::from(cap))
    };
    members.sort_by_cached_key(|m| (rank(m), m.endpoint.id.clone()));
    if let (Some(first), Some(key)) = (members.first(), key.filter(|k| !k.is_empty())) {
        let (full, priority, _) = rank(first);
        if !full {
            let preferred = members
                .iter()
                .enumerate()
                .filter(|(_, m)| {
                    let (busy, p, _) = rank(m);
                    !busy && p == priority
                })
                .min_by(|(_, a), (_, b)| score(a, key).total_cmp(&score(b, key)))
                .map(|(i, _)| i);
            if let Some(i) = preferred {
                members[..=i].rotate_right(1);
            }
        }
    }
    members.into_iter().map(|m| m.endpoint).collect()
}

#[cfg(test)]
#[path = "pool_tests.rs"]
pub(crate) mod tests;
