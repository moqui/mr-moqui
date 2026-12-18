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

//! The leader-elected `moqui-capacity` controller (plan 01 §3.1, §6.1; plan 10 §3; IP-1.2).
//!
//! Responsibilities:
//! 1. Acquire / renew a `coordination.k8s.io/v1` `Lease` in shared `moqui-system` before any mutation.
//! 2. Advertise `moqui.org/heavy` extended resource capacity on eligible runner/verify/homelab nodes.
//! 3. Apply/remove `moqui.org/agent-unavailable:NoSchedule` taint when a node is `NotReady` or under pressure.
//! 4. Never touch qualification labels (`node-restriction.kubernetes.io/moqui-rc-*`, `moqui.org/qualification*`).
//! 5. Report live Node UIDs (for node UID fencing), general-purpose GPU inventory (D100), and foreign local PVs
//!    (`MoquiStorageForeign`).

use std::collections::{BTreeMap, BTreeSet};

use crate::client::{KubeApi, KubeError, LeaseInfo, NodeInfo, NodeTaint};

pub const HEAVY_RESOURCE: &str = "moqui.org/heavy";
pub const UNAVAILABLE_TAINT_KEY: &str = "moqui.org/agent-unavailable";
pub const POOL_LABEL: &str = "moqui.org/pool";

#[derive(Clone, Debug)]
pub struct CapacityConfig {
    pub namespace: String,
    pub lease_name: String,
    pub holder_identity: String,
    pub lease_duration_secs: i64,
    pub heavy_slots: u32,
    pub advertise_unlabeled_nodes: bool,
}

impl Default for CapacityConfig {
    fn default() -> Self {
        Self {
            namespace: "moqui-system".into(),
            lease_name: "moqui-capacity-leader".into(),
            holder_identity: "moqui-capacity-0".into(),
            lease_duration_secs: 15,
            heavy_slots: 1,
            advertise_unlabeled_nodes: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignPv {
    pub pv_name: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub is_leader: bool,
    pub nodes_seen: usize,
    pub heavy_advertised: Vec<String>,
    pub taints_added: Vec<String>,
    pub taints_removed: Vec<String>,
    pub foreign_pvs: Vec<ForeignPv>,
    pub gpu_nodes: BTreeMap<String, u32>,
    pub node_uids: BTreeMap<String, String>,
}

/// Acquire or renew the leader-election `Lease`. Returns `true` iff `holder_identity` holds leadership.
pub fn acquire_or_renew_lease(api: &dyn KubeApi, cfg: &CapacityConfig, now_ms: i64) -> Result<bool, KubeError> {
    let duration_ms = cfg.lease_duration_secs.max(1) * 1_000;
    match api.get_lease(&cfg.namespace, &cfg.lease_name)? {
        None => {
            let lease = LeaseInfo {
                name: cfg.lease_name.clone(),
                namespace: cfg.namespace.clone(),
                resource_version: String::new(),
                holder_identity: Some(cfg.holder_identity.clone()),
                lease_duration_seconds: cfg.lease_duration_secs,
                renew_time_ms: now_ms,
                lease_transitions: 0,
            };
            match api.create_lease(&lease) {
                Ok(_) => Ok(true),
                Err(KubeError::Conflict(_)) => Ok(false),
                Err(e) => Err(e),
            }
        }
        Some(mut current) => {
            let same_holder = current.holder_identity.as_deref() == Some(cfg.holder_identity.as_str());
            let expired = current.renew_time_ms.saturating_add(duration_ms) <= now_ms
                || current.holder_identity.as_deref().unwrap_or_default().is_empty();
            if !same_holder && !expired {
                return Ok(false);
            }
            if !same_holder {
                current.lease_transitions += 1;
                current.holder_identity = Some(cfg.holder_identity.clone());
            }
            current.lease_duration_seconds = cfg.lease_duration_secs;
            current.renew_time_ms = now_ms;
            match api.replace_lease(&current) {
                Ok(_) => Ok(true),
                Err(KubeError::Conflict(_)) => Ok(false),
                Err(e) => Err(e),
            }
        }
    }
}

fn node_eligible_for_heavy(node: &NodeInfo, advertise_unlabeled: bool) -> bool {
    match node.labels.get(POOL_LABEL).map(String::as_str) {
        Some("runners" | "verify" | "homelab") => true,
        Some(_) => false,
        None => advertise_unlabeled,
    }
}

/// Run one reconcile pass of `moqui-capacity`.
pub fn reconcile_once(api: &dyn KubeApi, cfg: &CapacityConfig, now_ms: i64) -> Result<ReconcileReport, KubeError> {
    let mut report = ReconcileReport::default();
    if !acquire_or_renew_lease(api, cfg, now_ms)? {
        return Ok(report);
    }
    report.is_leader = true;

    let nodes = api.list_nodes()?;
    report.nodes_seen = nodes.len();
    let mut known_nodes = BTreeSet::new();
    let want_heavy = cfg.heavy_slots.to_string();

    for node in &nodes {
        known_nodes.insert(node.name.clone());
        report.node_uids.insert(node.name.clone(), node.uid.clone());
        let gpus = node.allocatable_gpus();
        if gpus > 0 {
            report.gpu_nodes.insert(node.name.clone(), gpus);
        }

        // 1. Advertise `moqui.org/heavy` on eligible pools.
        if node_eligible_for_heavy(node, cfg.advertise_unlabeled_nodes) && cfg.heavy_slots > 0 {
            let current = node.capacity.get(HEAVY_RESOURCE).map(String::as_str);
            if current != Some(want_heavy.as_str()) {
                api.patch_node_status_capacity(&node.name, HEAVY_RESOURCE, &want_heavy)?;
                report.heavy_advertised.push(node.name.clone());
            }
        }

        // 2. Manage `moqui.org/agent-unavailable:NoSchedule` taint on NotReady or pressure.
        let unhealthy = !node.is_ready() || node.has_pressure();
        let has_taint = node.has_taint(UNAVAILABLE_TAINT_KEY, "NoSchedule");
        if unhealthy && !has_taint {
            let mut next = node.taints.clone();
            next.push(NodeTaint {
                key: UNAVAILABLE_TAINT_KEY.into(),
                value: Some("unhealthy".into()),
                effect: "NoSchedule".into(),
            });
            api.patch_node_taints(&node.name, &next)?;
            report.taints_added.push(node.name.clone());
        } else if !unhealthy && has_taint {
            let next: Vec<NodeTaint> = node
                .taints
                .iter()
                .filter(|t| !(t.key == UNAVAILABLE_TAINT_KEY && t.effect == "NoSchedule"))
                .cloned()
                .collect();
            api.patch_node_taints(&node.name, &next)?;
            report.taints_removed.push(node.name.clone());
        }
    }

    // 3. Detect `MoquiStorageForeign` local PVs (`mq-<node>-*`).
    for pv in api.list_pvs()? {
        if !pv.name.starts_with("mq-") {
            continue;
        }
        let expected_path = format!("/var/lib/moqui/pv/{}", pv.name);
        if pv.local_path.as_deref() != Some(expected_path.as_str()) {
            report.foreign_pvs.push(ForeignPv {
                pv_name: pv.name,
                reason: "local path outside /var/lib/moqui/pv/<name>".into(),
            });
            continue;
        }
        if pv.affinity_nodes.len() != 1 {
            report.foreign_pvs.push(ForeignPv {
                pv_name: pv.name,
                reason: "node affinity does not pin a single node".into(),
            });
            continue;
        }
        let target_node = &pv.affinity_nodes[0];
        let expected_prefix = format!("mq-{target_node}-");
        if !pv.name.starts_with(&expected_prefix) {
            report.foreign_pvs.push(ForeignPv {
                pv_name: pv.name,
                reason: format!("PV name prefix disagrees with affinity node {target_node}"),
            });
        } else if !known_nodes.contains(target_node) {
            report.foreign_pvs.push(ForeignPv {
                pv_name: pv.name,
                reason: format!("PV affinity node {target_node} does not exist in cluster"),
            });
        }
    }

    Ok(report)
}
