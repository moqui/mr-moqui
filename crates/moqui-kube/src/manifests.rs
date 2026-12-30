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

//! Admission-compliant Kubernetes manifests for Session Pods, Verifier/Heavy/Seed/Staging Jobs, and `AgentJobGrant`
//! Secrets (plan 01, 02 §8.2, 10, D100).

use std::collections::BTreeMap;

use serde_json::{json, Value};

/// General-purpose GPU request (D100): attached via device plugin / CDI (never `privileged` or `hostPath`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuRequest {
    /// e.g. `"nvidia.com/gpu"` or `"amd.com/gpu"`.
    pub resource_name: String,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPodSpec {
    pub name: String,
    pub namespace: String,
    pub env: String,
    pub work_root_id: String,
    pub conversation_id: String,
    pub generation: u64,
    pub runtime_class: String,
    pub seccomp_profile: String,
    /// Must be pinned by `@sha256:...` digest.
    pub image: String,
    pub workspace_pvc: String,
    pub agent_cpu: String,
    pub agent_memory: String,
    pub work_cpu: String,
    pub work_memory: String,
    /// Optional general-purpose GPU attached to `work` (D100).
    pub gpu: Option<GpuRequest>,
}

/// Build a session Pod manifest that satisfies `ValidatingAdmissionPolicy/moqui-runner-pods`.
#[must_use]
pub fn build_session_pod(spec: &SessionPodSpec) -> Value {
    let mut work_limits = serde_json::Map::new();
    work_limits.insert("cpu".into(), Value::from(spec.work_cpu.as_str()));
    work_limits.insert("memory".into(), Value::from(spec.work_memory.as_str()));
    work_limits.insert("ephemeral-storage".into(), Value::from("1Gi"));

    let mut work_requests = work_limits.clone();
    if let Some(gpu) = &spec.gpu {
        let count = gpu.count.to_string();
        work_limits.insert(gpu.resource_name.clone(), Value::from(count.as_str()));
        work_requests.insert(gpu.resource_name.clone(), Value::from(count));
    }

    let ready_label = format!("moqui.org/agent-ready.{}", spec.env);
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": spec.name,
            "namespace": spec.namespace,
            "labels": {
                "moqui.org/role": "session",
                "moqui.org/env": spec.env,
                "moqui.org/work-root": spec.work_root_id,
                "moqui.org/conversation": spec.conversation_id,
                "moqui.org/generation": spec.generation.to_string(),
            }
        },
        "spec": {
            "serviceAccountName": "code-runner",
            "automountServiceAccountToken": false,
            "enableServiceLinks": false,
            "hostNetwork": false,
            "hostPID": false,
            "hostIPC": false,
            "shareProcessNamespace": false,
            "runtimeClassName": spec.runtime_class,
            "hostUsers": false,
            "priorityClassName": "moqui-session",
            "restartPolicy": "Never",
            "nodeSelector": {
                ready_label: "true"
            },
            "tolerations": [
                { "key": "moqui.org/agent", "operator": "Exists", "effect": "NoSchedule" }
            ],
            "securityContext": {
                "fsGroup": 1003,
                "runAsNonRoot": true,
                "seccompProfile": {
                    "type": "Localhost",
                    "localhostProfile": spec.seccomp_profile
                }
            },
            "containers": [
                {
                    "name": "agent",
                    "image": spec.image,
                    "securityContext": {
                        "runAsUser": 1001,
                        "allowPrivilegeEscalation": false,
                        "readOnlyRootFilesystem": true,
                        "capabilities": { "drop": ["ALL"] }
                    },
                    "resources": {
                        "requests": {
                            "cpu": spec.agent_cpu,
                            "memory": spec.agent_memory,
                            "ephemeral-storage": "512Mi"
                        },
                        "limits": {
                            "cpu": spec.agent_cpu,
                            "memory": spec.agent_memory,
                            "ephemeral-storage": "512Mi"
                        }
                    },
                    "volumeMounts": [
                        { "name": "workspace", "mountPath": "/work" },
                        { "name": "home", "mountPath": "/home/agent" }
                    ]
                },
                {
                    "name": "work",
                    "image": spec.image,
                    "securityContext": {
                        "runAsUser": 1002,
                        "allowPrivilegeEscalation": false,
                        "readOnlyRootFilesystem": true,
                        "capabilities": { "drop": ["ALL"] }
                    },
                    "resources": {
                        "requests": Value::Object(work_requests),
                        "limits": Value::Object(work_limits)
                    },
                    "volumeMounts": [
                        { "name": "workspace", "mountPath": "/work" },
                        { "name": "tmp", "mountPath": "/tmp" }
                    ]
                }
            ],
            "volumes": [
                { "name": "workspace", "persistentVolumeClaim": { "claimName": spec.workspace_pvc } },
                { "name": "home", "emptyDir": { "sizeLimit": "64Mi" } },
                {
                    "name": "tmp",
                    "ephemeral": {
                        "volumeClaimTemplate": {
                            "spec": {
                                "accessModes": ["ReadWriteOnce"],
                                "resources": { "requests": { "storage": "1Gi" } }
                            }
                        }
                    }
                }
            ]
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobRole {
    SeedBuild,
    Staging,
    Verifier,
    Heavy,
}

impl JobRole {
    #[must_use]
    pub fn as_label(self) -> &'static str {
        match self {
            Self::SeedBuild => "seed-build",
            Self::Staging => "staging",
            Self::Verifier => "verifier",
            Self::Heavy => "heavy",
        }
    }

    #[must_use]
    pub fn service_account(self) -> &'static str {
        match self {
            Self::Heavy => "code-heavy",
            Self::SeedBuild | Self::Staging | Self::Verifier => "code-verify",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerJobSpec {
    pub name: String,
    pub namespace: String,
    pub env: String,
    pub role: JobRole,
    pub landing_or_job_id: String,
    pub runtime_class: String,
    /// Digest-pinned trusted runner image (prepare/launcher-install/launch-agent/collect).
    pub runner_image: String,
    /// Digest-pinned workload toolchain image.
    pub workload_image: String,
    pub workload_cpu: String,
    pub workload_memory: String,
    /// Extended resource `moqui.org/heavy` slots (default 1; 0 omits the extended resource).
    pub heavy_slots: u32,
    /// Optional general-purpose GPU attached to `workload` (D100).
    pub gpu: Option<GpuRequest>,
    /// Hard wall-clock deadline enforced by Kubernetes (`activeDeadlineSeconds`, default 3600s, max 14400s).
    /// Prevents hung processes (for example a JVM stuck on a non-daemon thread) from holding heavy/GPU slots forever.
    pub active_deadline_seconds: u64,
}

/// Build a `batch/v1` Job manifest that satisfies `moqui-runner-jobs` (M21: `backoffLimit: 0`,
/// `podReplacementPolicy: Failed`, `1 <= activeDeadlineSeconds <= 14400`) and `moqui-runner-pods`.
#[must_use]
pub fn build_runner_job(spec: &RunnerJobSpec) -> Value {
    let active_deadline = match spec.active_deadline_seconds {
        0 => 3600,
        secs => secs.min(14400),
    };
    let mut wl_limits = serde_json::Map::new();
    wl_limits.insert("cpu".into(), Value::from(spec.workload_cpu.as_str()));
    wl_limits.insert("memory".into(), Value::from(spec.workload_memory.as_str()));
    wl_limits.insert("ephemeral-storage".into(), Value::from("1Gi"));
    if spec.heavy_slots > 0 {
        wl_limits.insert("moqui.org/heavy".into(), Value::from(spec.heavy_slots.to_string()));
    }
    if let Some(gpu) = &spec.gpu {
        wl_limits.insert(gpu.resource_name.clone(), Value::from(gpu.count.to_string()));
    }
    let wl_requests = wl_limits.clone();

    let helper_resources = json!({
        "requests": { "cpu": "50m", "memory": "64Mi", "ephemeral-storage": "64Mi" },
        "limits": { "cpu": "50m", "memory": "64Mi", "ephemeral-storage": "64Mi" }
    });
    let helper_sec = json!({
        "runAsUser": 1000,
        "allowPrivilegeEscalation": false,
        "readOnlyRootFilesystem": true,
        "capabilities": { "drop": ["ALL"] }
    });
    let ready_label = format!("moqui.org/agent-ready.{}", spec.env);

    json!({
        "apiVersion": "batch/v1",
        "kind": "Job",
        "metadata": {
            "name": spec.name,
            "namespace": spec.namespace,
            "labels": {
                "moqui.org/role": spec.role.as_label(),
                "moqui.org/env": spec.env,
                "moqui.org/job": spec.landing_or_job_id,
            }
        },
        "spec": {
            "backoffLimit": 0,
            "activeDeadlineSeconds": active_deadline,
            "podReplacementPolicy": "Failed",
            "ttlSecondsAfterFinished": 300,
            "template": {
                "metadata": {
                    "labels": {
                        "moqui.org/role": spec.role.as_label(),
                        "moqui.org/env": spec.env,
                        "moqui.org/job": spec.landing_or_job_id,
                    }
                },
                "spec": {
                    "serviceAccountName": spec.role.service_account(),
                    "automountServiceAccountToken": false,
                    "enableServiceLinks": false,
                    "runtimeClassName": spec.runtime_class,
                    "hostUsers": false,
                    "restartPolicy": "Never",
                    "terminationGracePeriodSeconds": 15,
                    "nodeSelector": {
                        ready_label: "true"
                    },
                    "tolerations": [
                        { "key": "moqui.org/agent", "operator": "Exists", "effect": "NoSchedule" }
                    ],
                    "priorityClassName": "moqui-build-batch",
                    "securityContext": {
                        "fsGroup": 1003,
                        "fsGroupChangePolicy": "OnRootMismatch",
                        "supplementalGroups": [1000],
                        "seccompProfile": { "type": "RuntimeDefault" }
                    },
                    "initContainers": [
                        {
                            "name": "prepare",
                            "image": spec.runner_image,
                            "securityContext": helper_sec,
                            "resources": helper_resources,
                            "volumeMounts": [
                                { "name": "input-token", "mountPath": "/var/run/moqui/input", "readOnly": true },
                                { "name": "launch-secret", "mountPath": "/launch" }
                            ]
                        },
                        {
                            "name": "launcher-install",
                            "image": spec.runner_image,
                            "securityContext": helper_sec,
                            "resources": helper_resources,
                            "volumeMounts": [
                                { "name": "launcher-bin", "mountPath": "/out" }
                            ]
                        },
                        {
                            "name": "launch-agent",
                            "image": spec.runner_image,
                            "restartPolicy": "Always",
                            "securityContext": helper_sec,
                            "resources": helper_resources,
                            "volumeMounts": [
                                { "name": "launch-token", "mountPath": "/var/run/moqui/launch", "readOnly": true },
                                { "name": "launch-secret", "mountPath": "/launch" },
                                { "name": "launch-socket", "mountPath": "/run" }
                            ]
                        }
                    ],
                    "containers": [
                        {
                            "name": "workload",
                            "image": spec.workload_image,
                            "command": ["/moqui/bin/moqui-launch"],
                            "securityContext": {
                                "runAsUser": 0,
                                "allowPrivilegeEscalation": false,
                                "readOnlyRootFilesystem": true,
                                "capabilities": { "drop": ["ALL"], "add": ["SETUID", "SETGID"] }
                            },
                            "resources": {
                                "requests": Value::Object(wl_requests),
                                "limits": Value::Object(wl_limits)
                            },
                            "volumeMounts": [
                                { "name": "launcher-bin", "mountPath": "/moqui/bin", "readOnly": true },
                                { "name": "launch-socket", "mountPath": "/run", "readOnly": true }
                            ]
                        },
                        {
                            "name": "collect",
                            "image": spec.runner_image,
                            "securityContext": helper_sec,
                            "resources": helper_resources,
                            "volumeMounts": [
                                { "name": "output-token", "mountPath": "/var/run/moqui/output", "readOnly": true }
                            ]
                        }
                    ],
                    "volumes": [
                        { "name": "launcher-bin", "emptyDir": { "medium": "Memory", "sizeLimit": "64Mi" } },
                        { "name": "launch-secret", "emptyDir": { "medium": "Memory", "sizeLimit": "1Mi" } },
                        { "name": "launch-socket", "emptyDir": { "medium": "Memory", "sizeLimit": "1Mi" } },
                        {
                            "name": "input-token",
                            "projected": {
                                "sources": [{
                                    "serviceAccountToken": {
                                        "audience": "moqui-job-input",
                                        "expirationSeconds": 600,
                                        "path": "token"
                                    }
                                }]
                            }
                        },
                        {
                            "name": "launch-token",
                            "projected": {
                                "sources": [{
                                    "serviceAccountToken": {
                                        "audience": "moqui-launch",
                                        "expirationSeconds": 600,
                                        "path": "token"
                                    }
                                }]
                            }
                        },
                        {
                            "name": "output-token",
                            "projected": {
                                "sources": [{
                                    "serviceAccountToken": {
                                        "audience": "moqui-job-output",
                                        "expirationSeconds": 600,
                                        "path": "token"
                                    }
                                }]
                            }
                        }
                    ]
                }
            }
        }
    })
}

/// Sealed single-use grant Secret for a Job (plan 10 §3.3 step 12). Never mounted into `workload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobGrantSecretSpec {
    pub name: String,
    pub namespace: String,
    pub job_id: String,
    pub pod_uid: String,
    pub entries: BTreeMap<String, String>,
}

#[must_use]
pub fn build_job_grant_secret(spec: &JobGrantSecretSpec) -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "metadata": {
            "name": spec.name,
            "namespace": spec.namespace,
            "labels": {
                "moqui.org/kind": "agent-job-grant",
                "moqui.org/job": spec.job_id,
            },
            "annotations": {
                "moqui.org/pod-uid": spec.pod_uid,
            }
        },
        "type": "Opaque",
        "stringData": spec.entries,
    })
}
