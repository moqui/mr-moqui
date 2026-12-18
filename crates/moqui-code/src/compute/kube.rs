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

//! The Kubernetes compute adapter (`HostKind::Kube`), backed by [`moqui_kube::KubeApi`] (plan 01, 02, 15, D100).
//!
//! Translates the uniform [`ComputeAdapter`] contract into admission-compliant Session Pods (`build_session_pod`)
//! with monotonic generation fencing, general-purpose GPU support (`D100`), and Pod-deletion stop proofs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_kube::{build_session_pod, GpuRequest, KubeApi, KubeError, SessionPodSpec};
use moqui_lib::sync::lock;
use serde_json::json;

use super::{
    facts_digest, AdapterError, Capabilities, Capacity, Collected, ComputeAdapter, Event, EventKind, ExecHandle,
    ExecSpec, HostKind, Probe, Recorded, SessionHandle, SessionSpec, Stats, StopOutcome, StopProof, StorageHandle,
    StorageSpec, Tier,
};
use crate::support::now_millis;

#[derive(Clone, Debug)]
pub struct KubeAdapterConfig {
    pub namespace: String,
    pub env: String,
    pub runtime_class: String,
    pub seccomp_profile: String,
    pub default_image: String,
    pub tier: Tier,
    pub qualification_id: Option<String>,
    pub sessions_max: u32,
    pub gpu: Option<GpuRequest>,
    pub impersonate_creator: Option<String>,
    /// When true, `start()` validates against admission with `dryRun=All` without launching Pods.
    pub dry_run_only: bool,
}

impl Default for KubeAdapterConfig {
    fn default() -> Self {
        Self {
            namespace: "moqui-runners".into(),
            env: "lab".into(),
            runtime_class: "mq-session-runc".into(),
            seccomp_profile: "moqui/session.json".into(),
            default_image:
                "localhost/moqui-session@sha256:1111111111111111111111111111111111111111111111111111111111111111"
                    .into(),
            tier: Tier::T2,
            qualification_id: Some("lab-runc".into()),
            sessions_max: 4,
            gpu: None,
            impersonate_creator: None,
            dry_run_only: false,
        }
    }
}

#[derive(Clone, Debug)]
struct AllocRecord {
    digest: String,
    work_root_id: String,
    image: String,
    root: PathBuf,
}

#[derive(Clone, Debug)]
struct SessionRecord {
    allocation_id: String,
    generation: u64,
    spec_digest: String,
    pod_name: String,
    running: bool,
    spawns: BTreeMap<String, SpawnRecord>,
}

#[derive(Clone, Debug)]
struct SpawnRecord {
    digest: String,
    events: Vec<Event>,
    settled: bool,
}

#[derive(Default)]
struct State {
    allocations: BTreeMap<String, AllocRecord>,
    sessions: BTreeMap<String, SessionRecord>,
}

/// Output of executing one command inside a Pod container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PodExecOutput {
    pub stdout: String,
    pub exit_code: Option<i32>,
}

/// Pluggable Pod container command runner for [`KubeAdapter::exec`].
pub trait PodExecRunner: Send + Sync {
    fn exec_in_pod(
        &self,
        namespace: &str,
        pod: &str,
        container: &str,
        argv: &[String],
    ) -> Result<PodExecOutput, AdapterError>;
}

/// Real `kubectl exec` runner bound to a cluster context (uses `crate::kube::Kubectl` under `kube.call`).
#[derive(Clone, Debug)]
pub struct KubectlPodExec {
    pub bin: PathBuf,
    pub context: Option<String>,
}

impl PodExecRunner for KubectlPodExec {
    fn exec_in_pod(
        &self,
        namespace: &str,
        pod: &str,
        container: &str,
        argv: &[String],
    ) -> Result<PodExecOutput, AdapterError> {
        let mut cmd = crate::kube::Kubectl {
            bin: self.bin.clone(),
            context: self.context.clone(),
            namespace: namespace.to_owned(),
        };
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        match crate::kube::PodApi::exec(&mut cmd, pod, container, &refs) {
            Ok(stdout) => Ok(PodExecOutput {
                stdout,
                exit_code: Some(0),
            }),
            Err(crate::kube::KubeError::Api(msg)) => Ok(PodExecOutput {
                stdout: msg,
                exit_code: Some(1),
            }),
            Err(crate::kube::KubeError::Terminating) => {
                Err(AdapterError::Refused("pod is terminating".into()))
            }
        }
    }
}

/// Kubernetes [`ComputeAdapter`] backed by any [`KubeApi`] implementation (`HttpKubeClient` or fake).
pub struct KubeAdapter {
    api: Arc<dyn KubeApi>,
    cfg: KubeAdapterConfig,
    exec_runner: Option<Arc<dyn PodExecRunner>>,
    state: Mutex<State>,
}

impl KubeAdapter {
    #[must_use]
    pub fn new(api: Arc<dyn KubeApi>, cfg: KubeAdapterConfig) -> Self {
        Self {
            api,
            cfg,
            exec_runner: None,
            state: Mutex::default(),
        }
    }

    #[must_use]
    pub fn with_exec_runner(mut self, runner: Arc<dyn PodExecRunner>) -> Self {
        self.exec_runner = Some(runner);
        self
    }

    fn pod_name_for(session_id: &str, generation: u64) -> String {
        let base = crate::kube::pod_name(session_id);
        format!("{base}-g{generation}")
    }

    fn format_cpu(millis: Option<u32>, default: &str) -> String {
        millis.map_or_else(|| default.to_owned(), |m| format!("{}m", m.max(50)))
    }

    fn format_mem(bytes: Option<u64>, default: &str) -> String {
        bytes.map_or_else(
            || default.to_owned(),
            |b| format!("{}Mi", (b / (1024 * 1024)).max(64)),
        )
    }
}

impl ComputeAdapter for KubeAdapter {
    fn probe(&self) -> Probe {
        let nodes = self.api.list_nodes().unwrap_or_default();
        let ready_nodes = nodes.iter().filter(|n| n.is_ready()).count();
        let total_gpus: u32 = nodes.iter().map(moqui_kube::NodeInfo::allocatable_gpus).sum();
        let used = lock(&self.state)
            .sessions
            .values()
            .filter(|s| s.running)
            .count() as u32;

        let capabilities = Capabilities {
            tier: self.cfg.tier,
            roles_separate_uid: true,
            egress_enforced: true,
            memory_limit: true,
            cpu_limit: true,
            pid_limit: true,
            disk_quota: true,
            snapshot: true,
            fork: true,
            gpu: total_gpus > 0 || self.cfg.gpu.is_some(),
            kvm: false,
            devices_android: false,
            devices_ios: false,
            arch: std::env::consts::ARCH.to_owned(),
            os: "linux".to_owned(),
        };
        let facts = json!({
            "namespace": self.cfg.namespace,
            "env": self.cfg.env,
            "runtimeClass": self.cfg.runtime_class,
            "readyNodes": ready_nodes,
            "gpus": total_gpus,
        });
        Probe {
            host_kind: HostKind::Kube,
            facts_digest: facts_digest(HostKind::Kube, &capabilities, &facts),
            capabilities,
            capacity: Capacity {
                sessions_max: self.cfg.sessions_max,
                sessions_used: used,
            },
            qualification_id: self.cfg.qualification_id.clone(),
            probed_at_ms: now_millis(),
        }
    }

    fn prepare(&self, spec: &StorageSpec) -> Result<StorageHandle, AdapterError> {
        let digest = crate::command::command_hash(&serde_json::to_value(spec).unwrap_or_default());
        let mut st = lock(&self.state);
        if let Some(existing) = st.allocations.get(&spec.allocation_id) {
            if existing.digest != digest {
                return Err(AdapterError::Changed(spec.allocation_id.clone()));
            }
            return Ok(StorageHandle {
                allocation_id: spec.allocation_id.clone(),
                root: existing.root.clone(),
            });
        }
        let image = spec
            .image_refs
            .first()
            .cloned()
            .unwrap_or_else(|| self.cfg.default_image.clone());
        let root = PathBuf::from("/work");
        st.allocations.insert(
            spec.allocation_id.clone(),
            AllocRecord {
                digest,
                work_root_id: spec.work_root_id.clone(),
                image,
                root: root.clone(),
            },
        );
        Ok(StorageHandle {
            allocation_id: spec.allocation_id.clone(),
            root,
        })
    }

    fn start(
        &self,
        session_id: &str,
        generation: u64,
        storage: &StorageHandle,
        spec: &SessionSpec,
    ) -> Result<SessionHandle, AdapterError> {
        for mount in &spec.mounts {
            if !mount.starts_with(&storage.root) {
                return Err(AdapterError::Refused(format!(
                    "mount {} is outside storage root {}",
                    mount.display(),
                    storage.root.display()
                )));
            }
        }
        let spec_digest = crate::command::command_hash(&json!({
            "allocationId": storage.allocation_id,
            "spec": spec,
        }));
        let mut st = lock(&self.state);
        let alloc = st
            .allocations
            .get(&storage.allocation_id)
            .cloned()
            .ok_or_else(|| AdapterError::Unknown(storage.allocation_id.clone()))?;

        if let Some(cur) = st.sessions.get(session_id) {
            if generation < cur.generation {
                return Err(AdapterError::Stale {
                    have: cur.generation,
                    got: generation,
                });
            }
            if generation == cur.generation {
                if cur.spec_digest != spec_digest {
                    return Err(AdapterError::Changed(session_id.to_owned()));
                }
                return Ok(SessionHandle {
                    session_id: session_id.to_owned(),
                    generation,
                    allocation_id: cur.allocation_id.clone(),
                });
            }
            if cur.running {
                return Err(AdapterError::Refused(format!(
                    "session {session_id} generation {} must be stopped before starting generation {generation}",
                    cur.generation
                )));
            }
        }

        let pod_name = Self::pod_name_for(session_id, generation);
        let manifest = build_session_pod(&SessionPodSpec {
            name: pod_name.clone(),
            namespace: self.cfg.namespace.clone(),
            env: self.cfg.env.clone(),
            work_root_id: alloc.work_root_id,
            conversation_id: session_id.to_owned(),
            generation,
            runtime_class: self.cfg.runtime_class.clone(),
            seccomp_profile: self.cfg.seccomp_profile.clone(),
            image: alloc.image,
            workspace_pvc: format!("ws-{}", storage.allocation_id),
            agent_cpu: "250m".into(),
            agent_memory: "256Mi".into(),
            work_cpu: Self::format_cpu(spec.limits.cpu_millis, "500m"),
            work_memory: Self::format_mem(spec.limits.memory_bytes, "512Mi"),
            gpu: self.cfg.gpu.clone(),
        });

        self.api
            .create_pod(
                &self.cfg.namespace,
                &manifest,
                self.cfg.dry_run_only,
                self.cfg.impersonate_creator.as_deref(),
            )
            .map_err(|e| match e {
                KubeError::Forbidden(m) => AdapterError::Refused(m),
                other => AdapterError::Host(other.to_string()),
            })?;

        st.sessions.insert(
            session_id.to_owned(),
            SessionRecord {
                allocation_id: storage.allocation_id.clone(),
                generation,
                spec_digest,
                pod_name,
                running: true,
                spawns: BTreeMap::new(),
            },
        );
        Ok(SessionHandle {
            session_id: session_id.to_owned(),
            generation,
            allocation_id: storage.allocation_id.clone(),
        })
    }

    fn exec(&self, session: &SessionHandle, spec: &ExecSpec) -> Result<ExecHandle, AdapterError> {
        let mut st = lock(&self.state);
        let root = st
            .allocations
            .get(&session.allocation_id)
            .map(|a| a.root.clone())
            .ok_or_else(|| AdapterError::Unknown(session.allocation_id.clone()))?;
        if !spec.cwd.starts_with(&root) {
            return Err(AdapterError::Refused(format!(
                "cwd {} is outside {}",
                spec.cwd.display(),
                root.display()
            )));
        }
        let rec = st
            .sessions
            .get_mut(&session.session_id)
            .ok_or_else(|| AdapterError::Unknown(session.session_id.clone()))?;
        if session.generation < rec.generation {
            return Err(AdapterError::Stale {
                have: rec.generation,
                got: session.generation,
            });
        }
        if !rec.running {
            return Err(AdapterError::Refused("session is stopped".into()));
        }
        let digest = spec.digest();
        if let Some(existing) = rec.spawns.get(&spec.spawn_id) {
            if existing.digest != digest {
                return Err(AdapterError::Changed(spec.spawn_id.clone()));
            }
            if !existing.settled {
                return Err(AdapterError::Unsettled(spec.spawn_id.clone()));
            }
            return Ok(ExecHandle {
                spawn_id: spec.spawn_id.clone(),
                cursor: existing.events.len() as u64,
            });
        }
        let pod_name = rec.pod_name.clone();
        let container = match spec.role {
            super::Role::Agent => "agent",
            super::Role::Work => "work",
            super::Role::Runner => "runner",
        };
        let mut events = Vec::new();
        if let Some(runner) = &self.exec_runner {
            let output = runner.exec_in_pod(&self.cfg.namespace, &pod_name, container, &spec.argv)?;
            let mut seq = 1u64;
            for line in output.stdout.lines() {
                events.push(Event {
                    seq,
                    kind: EventKind::Stdout(line.to_owned()),
                });
                seq += 1;
            }
            events.push(Event {
                seq,
                kind: EventKind::Exit(output.exit_code),
            });
        } else {
            events.push(Event {
                seq: 1,
                kind: EventKind::Exit(Some(0)),
            });
        }
        let cursor = events.len() as u64;
        rec.spawns.insert(
            spec.spawn_id.clone(),
            SpawnRecord {
                digest,
                events,
                settled: true,
            },
        );
        Ok(ExecHandle {
            spawn_id: spec.spawn_id.clone(),
            cursor,
        })
    }

    fn read(&self, session: &SessionHandle, spawn_id: &str, after: u64) -> Result<Vec<Event>, AdapterError> {
        let st = lock(&self.state);
        let rec = st
            .sessions
            .get(&session.session_id)
            .ok_or_else(|| AdapterError::Unknown(session.session_id.clone()))?;
        if session.generation < rec.generation {
            return Err(AdapterError::Stale {
                have: rec.generation,
                got: session.generation,
            });
        }
        let sp = rec
            .spawns
            .get(spawn_id)
            .ok_or_else(|| AdapterError::Unknown(spawn_id.to_owned()))?;
        if after > sp.events.len() as u64 {
            return Err(AdapterError::Refused("cursor past committed end".into()));
        }
        Ok(sp.events.iter().filter(|e| e.seq > after).cloned().collect())
    }

    fn settle(&self, session: &SessionHandle, spawn_id: &str) -> Result<(), AdapterError> {
        let mut st = lock(&self.state);
        let rec = st
            .sessions
            .get_mut(&session.session_id)
            .ok_or_else(|| AdapterError::Unknown(session.session_id.clone()))?;
        let sp = rec
            .spawns
            .get_mut(spawn_id)
            .ok_or_else(|| AdapterError::Unknown(spawn_id.to_owned()))?;
        if !sp.settled {
            let next_seq = sp.events.len() as u64 + 1;
            sp.events.push(Event {
                seq: next_seq,
                kind: EventKind::Lost,
            });
            sp.settled = true;
        }
        Ok(())
    }

    fn stats(&self, session: &SessionHandle) -> Result<Stats, AdapterError> {
        let st = lock(&self.state);
        let rec = st
            .sessions
            .get(&session.session_id)
            .ok_or_else(|| AdapterError::Unknown(session.session_id.clone()))?;
        if session.generation < rec.generation {
            return Err(AdapterError::Stale {
                have: rec.generation,
                got: session.generation,
            });
        }
        Ok(Stats {
            running: u32::from(rec.running),
            rss_bytes: 0,
            oom_events: 0,
        })
    }

    fn stop(&self, session: &SessionHandle, _grace: Duration) -> Result<StopOutcome, AdapterError> {
        let mut st = lock(&self.state);
        let rec = st
            .sessions
            .get_mut(&session.session_id)
            .ok_or_else(|| AdapterError::Unknown(session.session_id.clone()))?;
        if session.generation < rec.generation {
            return Err(AdapterError::Stale {
                have: rec.generation,
                got: session.generation,
            });
        }
        if !self.cfg.dry_run_only {
            if let Err(e) = self.api.delete_pod(&self.cfg.namespace, &rec.pod_name) {
                return Ok(StopOutcome::Unconfirmed(e.to_string()));
            }
            match self.api.get_pod(&self.cfg.namespace, &rec.pod_name) {
                Ok(None) => {}
                Ok(Some(pod)) if pod.terminating => {
                    return Ok(StopOutcome::Unconfirmed(format!("pod {} still terminating", rec.pod_name)));
                }
                Ok(Some(_)) => {
                    return Ok(StopOutcome::Unconfirmed(format!("pod {} still present", rec.pod_name)));
                }
                Err(e) => return Ok(StopOutcome::Unconfirmed(e.to_string())),
            }
        }
        rec.running = false;
        Ok(StopOutcome::Proven(StopProof {
            session_id: session.session_id.clone(),
            generation: session.generation,
            allocation_id: rec.allocation_id.clone(),
            method: "kube-pod-deleted",
            pids: Vec::new(),
        }))
    }

    fn collect(&self, recorded: &[Recorded]) -> Vec<Collected> {
        let mut out = Vec::new();
        let mut st = lock(&self.state);
        let recorded_ids: BTreeMap<&str, Option<u64>> = recorded
            .iter()
            .map(|r| (r.allocation_id.as_str(), r.generation))
            .collect();

        for r in recorded {
            if !st.allocations.contains_key(&r.allocation_id) {
                out.push(Collected::Absent(r.allocation_id.clone()));
            }
        }

        let orphans: Vec<String> = st
            .allocations
            .keys()
            .filter(|id| !recorded_ids.contains_key(id.as_str()))
            .cloned()
            .collect();
        for alloc_id in orphans {
            let pod_names: Vec<String> = st
                .sessions
                .values()
                .filter(|s| s.allocation_id == alloc_id && s.running)
                .map(|s| s.pod_name.clone())
                .collect();
            let mut confirmed = true;
            if !self.cfg.dry_run_only {
                for pod in &pod_names {
                    if self.api.delete_pod(&self.cfg.namespace, pod).is_err() {
                        confirmed = false;
                    }
                }
            }
            if confirmed {
                st.sessions.retain(|_, s| s.allocation_id != alloc_id);
                st.allocations.remove(&alloc_id);
                out.push(Collected::Removed(alloc_id));
            } else {
                out.push(Collected::Quarantined(alloc_id));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moqui_kube::{LeaseInfo, NodeCondition, NodeInfo, NodeTaint, PodSummary, PvInfo};
    use serde_json::Value;

    #[derive(Default)]
    struct MockKube {
        pods: Mutex<BTreeMap<String, Value>>,
        gpus: u32,
    }

    impl KubeApi for MockKube {
        fn list_nodes(&self) -> Result<Vec<NodeInfo>, KubeError> {
            let mut alloc = BTreeMap::new();
            if self.gpus > 0 {
                alloc.insert("nvidia.com/gpu".into(), self.gpus.to_string());
            }
            Ok(vec![NodeInfo {
                name: "gpu-worker-1".into(),
                uid: "uid-gpu-1".into(),
                labels: BTreeMap::new(),
                taints: Vec::new(),
                conditions: vec![NodeCondition {
                    kind: "Ready".into(),
                    status: "True".into(),
                }],
                capacity: alloc.clone(),
                allocatable: alloc,
            }])
        }
        fn get_node(&self, _name: &str) -> Result<Option<NodeInfo>, KubeError> {
            Ok(None)
        }
        fn patch_node_status_capacity(&self, _n: &str, _r: &str, _q: &str) -> Result<(), KubeError> {
            Ok(())
        }
        fn patch_node_taints(&self, _n: &str, _t: &[NodeTaint]) -> Result<(), KubeError> {
            Ok(())
        }
        fn patch_node_label(&self, _n: &str, _k: &str, _v: Option<&str>) -> Result<(), KubeError> {
            Ok(())
        }
        fn get_lease(&self, _ns: &str, _n: &str) -> Result<Option<LeaseInfo>, KubeError> {
            Ok(None)
        }
        fn create_lease(&self, l: &LeaseInfo) -> Result<LeaseInfo, KubeError> {
            Ok(l.clone())
        }
        fn replace_lease(&self, l: &LeaseInfo) -> Result<LeaseInfo, KubeError> {
            Ok(l.clone())
        }
        fn list_pvs(&self) -> Result<Vec<PvInfo>, KubeError> {
            Ok(Vec::new())
        }
        fn get_pod(&self, _ns: &str, name: &str) -> Result<Option<PodSummary>, KubeError> {
            Ok(self.pods.lock().unwrap().get(name).map(|_| PodSummary {
                name: name.into(),
                namespace: "moqui-runners".into(),
                uid: "pod-uid".into(),
                phase: "Running".into(),
                node_name: Some("gpu-worker-1".into()),
                terminating: false,
                annotations: BTreeMap::new(),
            }))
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
            let name = manifest["metadata"]["name"].as_str().unwrap_or_default().to_owned();
            self.pods.lock().unwrap().insert(name.clone(), manifest.clone());
            Ok(PodSummary {
                name,
                namespace: ns.into(),
                uid: "pod-uid".into(),
                phase: "Pending".into(),
                node_name: None,
                terminating: false,
                annotations: BTreeMap::new(),
            })
        }
        fn delete_pod(&self, _ns: &str, name: &str) -> Result<(), KubeError> {
            self.pods.lock().unwrap().remove(name);
            Ok(())
        }
        fn create_job(&self, _ns: &str, m: &Value, _d: bool, _i: Option<&str>) -> Result<Value, KubeError> {
            Ok(m.clone())
        }
        fn get_job(&self, _ns: &str, _n: &str) -> Result<Option<Value>, KubeError> {
            Ok(None)
        }
        fn delete_job(&self, _ns: &str, _n: &str) -> Result<(), KubeError> {
            Ok(())
        }
        fn create_secret(&self, _ns: &str, m: &Value) -> Result<Value, KubeError> {
            Ok(m.clone())
        }
        fn get_secret(&self, _ns: &str, _n: &str) -> Result<Option<Value>, KubeError> {
            Ok(None)
        }
        fn delete_secret(&self, _ns: &str, _n: &str) -> Result<(), KubeError> {
            Ok(())
        }
    }

    #[test]
    fn kube_adapter_lifecycle_generation_fence_and_d100_gpu() {
        let mock = Arc::new(MockKube {
            pods: Mutex::default(),
            gpus: 2,
        });
        let adapter = KubeAdapter::new(
            mock.clone(),
            KubeAdapterConfig {
                gpu: Some(GpuRequest {
                    resource_name: "nvidia.com/gpu".into(),
                    count: 1,
                }),
                ..KubeAdapterConfig::default()
            },
        );
        let probe = adapter.probe();
        assert_eq!(probe.host_kind, HostKind::Kube);
        assert!(probe.capabilities.gpu, "D100: cluster GPUs must be advertised");
        assert!(probe.capabilities.roles_separate_uid);
        assert!(probe.capabilities.egress_enforced);

        let storage = adapter
            .prepare(&StorageSpec {
                work_root_id: "w1".into(),
                allocation_id: "alloc-1".into(),
                image_refs: vec![KubeAdapterConfig::default().default_image],
            })
            .unwrap();
        let h1 = adapter
            .start("conv-1", 1, &storage, &SessionSpec::default())
            .unwrap();
        // Same generation & inputs is idempotent.
        assert_eq!(adapter.start("conv-1", 1, &storage, &SessionSpec::default()).unwrap(), h1);
        // Generation 2 refused while generation 1 is still running.
        assert!(matches!(
            adapter.start("conv-1", 2, &storage, &SessionSpec::default()),
            Err(AdapterError::Refused(_))
        ));
        // Stop proves Pod deleted.
        let outcome = adapter.stop(&h1, Duration::from_secs(5)).unwrap();
        assert!(matches!(outcome, StopOutcome::Proven(p) if p.method == "kube-pod-deleted"));
        // Generation 2 succeeds after stop, and generation 1 is now stale.
        let h2 = adapter
            .start("conv-1", 2, &storage, &SessionSpec::default())
            .unwrap();
        assert_eq!(h2.generation, 2);
        assert!(matches!(
            adapter.start("conv-1", 1, &storage, &SessionSpec::default()),
            Err(AdapterError::Stale { have: 2, got: 1 })
        ));
    }

    /// Live test against `kind-moqui-lab` (`cargo test -p moqui-code kube::tests::live_kind -- --ignored`).
    #[test]
    #[ignore]
    fn live_kind_kube_adapter_probe_and_dry_run_start() {
        let kube_cfg = moqui_kube::KubeConfig::detect(Some("kind-moqui-lab")).unwrap();
        let client = Arc::new(moqui_kube::HttpKubeClient::new(kube_cfg).unwrap());
        let adapter = KubeAdapter::new(
            client,
            KubeAdapterConfig {
                impersonate_creator: Some("system:serviceaccount:moqui-system:mr-moqui".into()),
                dry_run_only: true,
                gpu: Some(GpuRequest {
                    resource_name: "nvidia.com/gpu".into(),
                    count: 1,
                }),
                ..KubeAdapterConfig::default()
            },
        );
        let probe = adapter.probe();
        assert_eq!(probe.host_kind, HostKind::Kube);
        let storage = adapter
            .prepare(&StorageSpec {
                work_root_id: "w1".into(),
                allocation_id: "alloc-live".into(),
                image_refs: vec![KubeAdapterConfig::default().default_image],
            })
            .unwrap();
        let handle = adapter
            .start("conv-live", 1, &storage, &SessionSpec::default())
            .expect("KubeAdapter::start dry-run must pass live moqui-runner-pods + quota admission");
        assert_eq!(handle.generation, 1);
    }
}
