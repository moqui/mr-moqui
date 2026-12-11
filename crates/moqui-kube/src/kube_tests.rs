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

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::capacity::{reconcile_once, CapacityConfig, HEAVY_RESOURCE, POOL_LABEL, UNAVAILABLE_TAINT_KEY};
use crate::client::{KubeApi, KubeConfig, KubeError, LeaseInfo, NodeCondition, NodeInfo, NodeTaint, PodSummary, PvInfo};
use crate::manifests::{
    build_job_grant_secret, build_runner_job, build_session_pod, GpuRequest, JobGrantSecretSpec, JobRole,
    RunnerJobSpec, SessionPodSpec,
};

#[derive(Default)]
struct FakeCluster {
    nodes: Mutex<Vec<NodeInfo>>,
    lease: Mutex<Option<LeaseInfo>>,
    pvs: Mutex<Vec<PvInfo>>,
    rev: Mutex<u64>,
}

impl FakeCluster {
    fn next_rv(&self) -> String {
        let mut r = self.rev.lock().unwrap();
        *r += 1;
        r.to_string()
    }
}

impl KubeApi for FakeCluster {
    fn list_nodes(&self) -> Result<Vec<NodeInfo>, KubeError> {
        Ok(self.nodes.lock().unwrap().clone())
    }

    fn get_node(&self, name: &str) -> Result<Option<NodeInfo>, KubeError> {
        Ok(self.nodes.lock().unwrap().iter().find(|n| n.name == name).cloned())
    }

    fn patch_node_status_capacity(&self, name: &str, resource: &str, quantity: &str) -> Result<(), KubeError> {
        let mut nodes = self.nodes.lock().unwrap();
        let node = nodes
            .iter_mut()
            .find(|n| n.name == name)
            .ok_or_else(|| KubeError::NotFound(name.into()))?;
        node.capacity.insert(resource.into(), quantity.into());
        node.allocatable.insert(resource.into(), quantity.into());
        Ok(())
    }

    fn patch_node_taints(&self, name: &str, taints: &[NodeTaint]) -> Result<(), KubeError> {
        let mut nodes = self.nodes.lock().unwrap();
        let node = nodes
            .iter_mut()
            .find(|n| n.name == name)
            .ok_or_else(|| KubeError::NotFound(name.into()))?;
        node.taints = taints.to_vec();
        Ok(())
    }

    fn patch_node_label(&self, name: &str, key: &str, value: Option<&str>) -> Result<(), KubeError> {
        let mut nodes = self.nodes.lock().unwrap();
        let node = nodes
            .iter_mut()
            .find(|n| n.name == name)
            .ok_or_else(|| KubeError::NotFound(name.into()))?;
        match value {
            Some(v) => {
                node.labels.insert(key.into(), v.into());
            }
            None => {
                node.labels.remove(key);
            }
        }
        Ok(())
    }

    fn get_lease(&self, _ns: &str, _name: &str) -> Result<Option<LeaseInfo>, KubeError> {
        Ok(self.lease.lock().unwrap().clone())
    }

    fn create_lease(&self, lease: &LeaseInfo) -> Result<LeaseInfo, KubeError> {
        let mut slot = self.lease.lock().unwrap();
        if slot.is_some() {
            return Err(KubeError::Conflict("lease exists".into()));
        }
        let mut stored = lease.clone();
        stored.resource_version = self.next_rv();
        *slot = Some(stored.clone());
        Ok(stored)
    }

    fn replace_lease(&self, lease: &LeaseInfo) -> Result<LeaseInfo, KubeError> {
        let mut slot = self.lease.lock().unwrap();
        let Some(cur) = slot.as_ref() else {
            return Err(KubeError::NotFound("lease missing".into()));
        };
        if cur.resource_version != lease.resource_version {
            return Err(KubeError::Conflict("stale resourceVersion".into()));
        }
        let mut stored = lease.clone();
        stored.resource_version = self.next_rv();
        *slot = Some(stored.clone());
        Ok(stored)
    }

    fn list_pvs(&self) -> Result<Vec<PvInfo>, KubeError> {
        Ok(self.pvs.lock().unwrap().clone())
    }

    fn get_pod(&self, _ns: &str, _name: &str) -> Result<Option<PodSummary>, KubeError> {
        Ok(None)
    }
    fn list_pods(&self, _ns: &str, _sel: Option<&str>) -> Result<Vec<PodSummary>, KubeError> {
        Ok(Vec::new())
    }
    fn create_pod(
        &self,
        ns: &str,
        manifest: &Value,
        _dry: bool,
        _imp: Option<&str>,
    ) -> Result<PodSummary, KubeError> {
        Ok(PodSummary {
            name: manifest["metadata"]["name"].as_str().unwrap_or_default().into(),
            namespace: ns.into(),
            uid: "uid-1".into(),
            phase: "Pending".into(),
            node_name: None,
            terminating: false,
            annotations: BTreeMap::new(),
        })
    }
    fn delete_pod(&self, _ns: &str, _name: &str) -> Result<(), KubeError> {
        Ok(())
    }
    fn create_job(&self, _ns: &str, m: &Value, _dry: bool, _imp: Option<&str>) -> Result<Value, KubeError> {
        Ok(m.clone())
    }
    fn get_job(&self, _ns: &str, _name: &str) -> Result<Option<Value>, KubeError> {
        Ok(None)
    }
    fn delete_job(&self, _ns: &str, _name: &str) -> Result<(), KubeError> {
        Ok(())
    }
    fn create_secret(&self, _ns: &str, m: &Value) -> Result<Value, KubeError> {
        Ok(m.clone())
    }
    fn get_secret(&self, _ns: &str, _name: &str) -> Result<Option<Value>, KubeError> {
        Ok(None)
    }
    fn delete_secret(&self, _ns: &str, _name: &str) -> Result<(), KubeError> {
        Ok(())
    }
}

fn ready_node(name: &str, uid: &str, pool: &str, gpus: u32) -> NodeInfo {
    let mut labels = BTreeMap::new();
    labels.insert(POOL_LABEL.into(), pool.into());
    let mut allocatable = BTreeMap::new();
    if gpus > 0 {
        allocatable.insert("nvidia.com/gpu".into(), gpus.to_string());
    }
    NodeInfo {
        name: name.into(),
        uid: uid.into(),
        labels,
        taints: Vec::new(),
        conditions: vec![NodeCondition {
            kind: "Ready".into(),
            status: "True".into(),
        }],
        capacity: allocatable.clone(),
        allocatable,
    }
}

#[test]
fn capacity_leader_election_heavy_taints_gpu_and_foreign_pvs() {
    let cluster = FakeCluster::default();
    let mut sick = ready_node("worker-b", "uid-b", "verify", 0);
    sick.conditions.push(NodeCondition {
        kind: "MemoryPressure".into(),
        status: "True".into(),
    });
    *cluster.nodes.lock().unwrap() = vec![
        ready_node("sys-a", "uid-sys", "system", 0),
        ready_node("worker-a", "uid-a", "runners", 2),
        sick,
    ];
    *cluster.pvs.lock().unwrap() = vec![
        PvInfo {
            name: "mq-worker-a-ws1".into(),
            local_path: Some("/var/lib/moqui/pv/mq-worker-a-ws1".into()),
            affinity_nodes: vec!["worker-a".into()],
        },
        PvInfo {
            name: "mq-ghost-node-ws2".into(),
            local_path: Some("/var/lib/moqui/pv/mq-ghost-node-ws2".into()),
            affinity_nodes: vec!["ghost-node".into()],
        },
    ];

    let cfg_a = CapacityConfig {
        holder_identity: "cap-a".into(),
        ..CapacityConfig::default()
    };
    let cfg_b = CapacityConfig {
        holder_identity: "cap-b".into(),
        ..CapacityConfig::default()
    };

    // cap-a acquires leadership and reconciles.
    let rep = reconcile_once(&cluster, &cfg_a, 1_000_000).unwrap();
    assert!(rep.is_leader);
    assert_eq!(rep.nodes_seen, 3);
    assert_eq!(rep.heavy_advertised, vec!["worker-a", "worker-b"]);
    assert_eq!(rep.taints_added, vec!["worker-b"]);
    assert_eq!(rep.gpu_nodes.get("worker-a"), Some(&2));
    assert_eq!(rep.node_uids.get("worker-a").map(String::as_str), Some("uid-a"));
    assert_eq!(rep.foreign_pvs.len(), 1);
    assert_eq!(rep.foreign_pvs[0].pv_name, "mq-ghost-node-ws2");

    // System node never gets moqui.org/heavy advertised.
    let sys = cluster.get_node("sys-a").unwrap().unwrap();
    assert!(!sys.capacity.contains_key(HEAVY_RESOURCE));

    // cap-b cannot take over while lease is fresh.
    let standby = reconcile_once(&cluster, &cfg_b, 1_005_000).unwrap();
    assert!(!standby.is_leader);

    // Once worker-b recovers and lease expires, cap-b takes over and removes the taint.
    {
        let mut nodes = cluster.nodes.lock().unwrap();
        nodes[2].conditions.retain(|c| c.kind != "MemoryPressure");
    }
    let failover = reconcile_once(&cluster, &cfg_b, 1_020_000).unwrap();
    assert!(failover.is_leader);
    assert!(failover.heavy_advertised.is_empty());
    assert_eq!(failover.taints_removed, vec!["worker-b"]);
    assert!(!cluster
        .get_node("worker-b")
        .unwrap()
        .unwrap()
        .has_taint(UNAVAILABLE_TAINT_KEY, "NoSchedule"));
}

#[test]
fn manifests_satisfy_admission_structure_and_d100_gpu() {
    let pod = build_session_pod(&SessionPodSpec {
        name: "session-test".into(),
        namespace: "moqui-runners".into(),
        env: "lab".into(),
        work_root_id: "w1".into(),
        conversation_id: "c1".into(),
        generation: 1,
        runtime_class: "mq-session-runc".into(),
        seccomp_profile: "moqui/session.json".into(),
        image: "localhost/moqui-session@sha256:1111111111111111111111111111111111111111111111111111111111111111"
            .into(),
        workspace_pvc: "ws-w1".into(),
        agent_cpu: "250m".into(),
        agent_memory: "512Mi".into(),
        work_cpu: "500m".into(),
        work_memory: "1Gi".into(),
        gpu: Some(GpuRequest {
            resource_name: "nvidia.com/gpu".into(),
            count: 1,
        }),
    });
    assert_eq!(pod["spec"]["automountServiceAccountToken"], json!(false));
    assert_eq!(pod["spec"]["hostUsers"], json!(false));
    assert_eq!(pod["spec"]["securityContext"]["fsGroup"], json!(1003));
    assert_eq!(pod["spec"]["containers"][1]["resources"]["limits"]["nvidia.com/gpu"], json!("1"));

    let job = build_runner_job(&RunnerJobSpec {
        name: "verify-l1".into(),
        namespace: "moqui-verify".into(),
        env: "lab".into(),
        role: JobRole::Verifier,
        landing_or_job_id: "l1".into(),
        runtime_class: "mq-job-lab1".into(),
        runner_image:
            "localhost/moqui-runner@sha256:1111111111111111111111111111111111111111111111111111111111111111".into(),
        workload_image:
            "localhost/toolchain@sha256:2222222222222222222222222222222222222222222222222222222222222222".into(),
        workload_cpu: "500m".into(),
        workload_memory: "512Mi".into(),
        heavy_slots: 1,
        gpu: Some(GpuRequest {
            resource_name: "nvidia.com/gpu".into(),
            count: 1,
        }),
        active_deadline_seconds: 3600,
    });
    assert_eq!(job["spec"]["backoffLimit"], json!(0));
    assert_eq!(job["spec"]["activeDeadlineSeconds"], json!(3600));
    assert_eq!(job["spec"]["ttlSecondsAfterFinished"], json!(300));
    assert_eq!(job["spec"]["podReplacementPolicy"], json!("Failed"));
    assert_eq!(
        job["spec"]["template"]["spec"]["containers"][0]["resources"]["limits"]["moqui.org/heavy"],
        json!("1")
    );
    assert_eq!(
        job["spec"]["template"]["spec"]["containers"][0]["resources"]["limits"]["nvidia.com/gpu"],
        json!("1")
    );

    let mut entries = BTreeMap::new();
    entries.insert("job-input".into(), "sealed-token".into());
    let secret = build_job_grant_secret(&JobGrantSecretSpec {
        name: "grant-l1".into(),
        namespace: "moqui-verify".into(),
        job_id: "l1".into(),
        pod_uid: "pod-uid-1".into(),
        entries,
    });
    assert_eq!(secret["kind"], json!("Secret"));
    assert_eq!(secret["metadata"]["annotations"]["moqui.org/pod-uid"], json!("pod-uid-1"));
}

#[test]
fn kubeconfig_parser_reads_kind_style_yaml() {
    use base64::Engine as _;
    let ca_b64 = base64::engine::general_purpose::STANDARD.encode(b"CA-PEM");
    let cert_b64 = base64::engine::general_purpose::STANDARD.encode(b"CERT-PEM");
    let key_b64 = base64::engine::general_purpose::STANDARD.encode(b"KEY-PEM");
    let yaml = format!(
        r#"
apiVersion: v1
kind: Config
current-context: kind-moqui-lab
clusters:
- cluster:
    certificate-authority-data: {ca_b64}
    server: https://127.0.0.1:41234
  name: kind-moqui-lab
contexts:
- context:
    cluster: kind-moqui-lab
    user: kind-moqui-lab
  name: kind-moqui-lab
users:
- name: kind-moqui-lab
  user:
    client-certificate-data: {cert_b64}
    client-key-data: {key_b64}
"#
    );
    let cfg = KubeConfig::from_kubeconfig_yaml(&yaml, None).unwrap();
    assert_eq!(cfg.server, "https://127.0.0.1:41234");
    assert_eq!(cfg.ca_pem, b"CA-PEM");
    assert_eq!(cfg.client_cert_pem.as_deref(), Some(&b"CERT-PEM"[..]));
    assert_eq!(cfg.client_key_pem.as_deref(), Some(&b"KEY-PEM"[..]));
}

/// Live integration test against the running `kind-moqui-lab` test cluster (`cargo test -p moqui-kube -- --ignored`).
#[test]
#[ignore]
fn live_kind_moqui_kube_and_capacity() {
    use crate::client::HttpKubeClient;
    let cfg = KubeConfig::detect(Some("kind-moqui-lab")).expect("detect kind-moqui-lab kubeconfig");
    let api = HttpKubeClient::new(cfg).expect("build HttpKubeClient");

    // 1. Live Node UID read and capacity reconcile (acquires/renews a test Lease + advertises moqui.org/heavy).
    let cap_cfg = CapacityConfig {
        namespace: "moqui-system".into(),
        lease_name: "moqui-capacity-live-test".into(),
        holder_identity: "moqui-capacity-live-test".into(),
        lease_duration_secs: 15,
        heavy_slots: 1,
        advertise_unlabeled_nodes: true,
    };
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let report = reconcile_once(&api, &cap_cfg, now_ms).expect("reconcile_once against kind");
    assert!(report.is_leader, "expected to acquire Lease in moqui-system");
    assert!(report.nodes_seen >= 1, "expected at least 1 kind node");
    let (node_name, node_uid) = report.node_uids.iter().next().expect("node UID");
    assert!(!node_uid.is_empty(), "node {node_name} has empty UID");
    let live_node = api.get_node(node_name).unwrap().unwrap();
    assert_eq!(
        live_node.capacity.get(HEAVY_RESOURCE).map(String::as_str),
        Some("1"),
        "expected moqui.org/heavy=1 advertised on {node_name}"
    );

    // 2. AgentJobGrant Secret create / get / delete lifecycle in moqui-verify.
    let mut entries = BTreeMap::new();
    entries.insert("job-input".into(), "live-test-sealed-grant".into());
    let secret = build_job_grant_secret(&JobGrantSecretSpec {
        name: "live-test-grant".into(),
        namespace: "moqui-verify".into(),
        job_id: "live-j1".into(),
        pod_uid: "00000000-0000-0000-0000-000000000001".into(),
        entries,
    });
    api.delete_secret("moqui-verify", "live-test-grant").unwrap();
    api.create_secret("moqui-verify", &secret).expect("create grant secret");
    assert!(api.get_secret("moqui-verify", "live-test-grant").unwrap().is_some());
    api.delete_secret("moqui-verify", "live-test-grant").unwrap();

    // 3. Dry-run ValidatingAdmissionPolicy verification of build_session_pod (with D100 GPU) & build_runner_job
    //    impersonating system:serviceaccount:moqui-system:mr-moqui!
    let creator = Some("system:serviceaccount:moqui-system:mr-moqui");
    let session = build_session_pod(&SessionPodSpec {
        name: "live-session-dryrun".into(),
        namespace: "moqui-runners".into(),
        env: "lab".into(),
        work_root_id: "w1".into(),
        conversation_id: "c1".into(),
        generation: 1,
        runtime_class: "mq-session-runc".into(),
        seccomp_profile: "moqui/session.json".into(),
        image: "localhost/moqui-session@sha256:1111111111111111111111111111111111111111111111111111111111111111"
            .into(),
        workspace_pvc: "ws-w1".into(),
        agent_cpu: "250m".into(),
        agent_memory: "256Mi".into(),
        work_cpu: "500m".into(),
        work_memory: "512Mi".into(),
        gpu: Some(GpuRequest {
            resource_name: "nvidia.com/gpu".into(),
            count: 1,
        }),
    });
    api.create_pod("moqui-runners", &session, true, creator)
        .expect("session Pod with D100 GPU must pass live moqui-runner-pods + quota admission");

    let job = build_runner_job(&RunnerJobSpec {
        name: "live-verify-dryrun".into(),
        namespace: "moqui-verify".into(),
        env: "lab".into(),
        role: JobRole::Verifier,
        landing_or_job_id: "l1".into(),
        runtime_class: "mq-job-lab1".into(),
        runner_image:
            "localhost/moqui-runner@sha256:1111111111111111111111111111111111111111111111111111111111111111".into(),
        workload_image:
            "localhost/toolchain@sha256:2222222222222222222222222222222222222222222222222222222222222222".into(),
        workload_cpu: "500m".into(),
        workload_memory: "512Mi".into(),
        heavy_slots: 1,
        gpu: Some(GpuRequest {
            resource_name: "nvidia.com/gpu".into(),
            count: 1,
        }),
        active_deadline_seconds: 3600,
    });
    api.create_job("moqui-verify", &job, true, creator)
        .expect("runner Job with moqui.org/heavy + D100 GPU must pass live moqui-runner-jobs admission");
}
