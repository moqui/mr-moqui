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

//! The PoC session pod (plan 11 §5.6, §6.3): one Pod per conversation, three roles, revoke by delete.
//!
//! | Container | UID | Runs | Mounts |
//! |---|---|---|---|
//! | `agent` | 1001 | the harness; `moqui-sh` is first on PATH | workspace, exec socket |
//! | `work` | 1002 | `code-exec` | workspace, exec socket, `/tmp` |
//! | `runner` | 1003 | the PoC stand-in for the runner control channel | exec socket |
//!
//! 1. [`Sessions::ensure`] returns the Pod of a conversation. It makes the Pod when there is none, and sets the
//!    active attempt when the run changes.
//! 2. [`Sessions::revoke`] deletes the Pod and moves the conversation to the next generation.
//! 3. [`Sessions::accepts`] refuses a late event that names an old generation.
//!
//! [`Kubectl`] is the cluster binding. Tests use a fake [`PodApi`].

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use sha2::Digest as _;

/// `kube::MAX_OUTPUT`: the stdout bytes of one kubectl call (seed `kube/kubectl-output-bytes`).
pub const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

pub const AGENT_UID: i64 = 1001;
pub const WORK_UID: i64 = 1002;
pub const RUNNER_UID: i64 = 1003;
/// The group that owns the workspace, so `agent` and `work` both write it.
pub const WORKSPACE_GID: i64 = 2000;

pub const SOCKET_DIR: &str = "/run/moqui";
pub const SOCKET: &str = "/run/moqui/exec.sock";
pub const WORKSPACE: &str = "/workspace";
pub const SHIM_DIR: &str = "/opt/moqui/shim";

const GENERATION: &str = "moqui.org/generation";
const ATTEMPT: &str = "moqui.org/attempt";

/// What a session Pod needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    pub conversation_id: String,
    pub run_id: String,
    pub generation: u64,
    pub image: String,
}

/// The Pod name of a conversation: a DNS label from a hash, so the ID does not leak into the cluster.
#[must_use]
pub fn pod_name(conversation_id: &str) -> String {
    let hash = moqui_lib::codec::hex_encode(&sha2::Sha256::digest(conversation_id.as_bytes()));
    format!("moqui-session-{}", &hash[..20])
}

fn locked_down(uid: i64) -> Value {
    json!({
        "runAsUser": uid,
        "runAsGroup": uid,
        "runAsNonRoot": true,
        "allowPrivilegeEscalation": false,
        "readOnlyRootFilesystem": true,
        "capabilities": { "drop": ["ALL"] },
    })
}

/// The session Pod manifest.
#[must_use]
pub fn session_pod(spec: &SessionSpec) -> Value {
    let workspace = json!({ "name": "workspace", "mountPath": WORKSPACE });
    let socket = json!({ "name": "exec-sock", "mountPath": SOCKET_DIR });
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": pod_name(&spec.conversation_id),
            "labels": { "app.kubernetes.io/name": "moqui-session" },
            "annotations": {
                GENERATION: spec.generation.to_string(),
                ATTEMPT: spec.run_id,
            },
        },
        "spec": {
            "restartPolicy": "Never",
            "automountServiceAccountToken": false,
            "enableServiceLinks": false,
            "shareProcessNamespace": false,
            "hostNetwork": false,
            "hostPID": false,
            "hostIPC": false,
            "terminationGracePeriodSeconds": 2,
            "securityContext": {
                "runAsNonRoot": true,
                "fsGroup": WORKSPACE_GID,
                "seccompProfile": { "type": "RuntimeDefault" },
            },
            "volumes": [
                { "name": "workspace", "emptyDir": { "sizeLimit": "1Gi" } },
                { "name": "exec-sock", "emptyDir": { "medium": "Memory", "sizeLimit": "1Mi" } },
                { "name": "work-tmp", "emptyDir": { "sizeLimit": "256Mi" } },
            ],
            "containers": [
                {
                    "name": "agent",
                    "image": spec.image,
                    "command": ["sleep", "infinity"],
                    "workingDir": WORKSPACE,
                    "env": [
                        { "name": "PATH", "value": format!("{SHIM_DIR}:/usr/bin:/bin") },
                        { "name": "SHELL", "value": format!("{SHIM_DIR}/bash") },
                        { "name": "MOQUI_EXEC_SOCK", "value": SOCKET },
                        { "name": "MOQUI_RUN_ID", "value": spec.run_id },
                    ],
                    "volumeMounts": [workspace, socket],
                    "securityContext": locked_down(AGENT_UID),
                    "resources": { "limits": { "cpu": "500m", "memory": "256Mi" } },
                },
                {
                    "name": "work",
                    "image": spec.image,
                    "command": ["code-exec"],
                    "env": [
                        { "name": "CODE_EXEC_SOCK", "value": SOCKET },
                        { "name": "CODE_EXEC_ROOT", "value": WORKSPACE },
                        { "name": "CODE_EXEC_TASK_UIDS", "value": AGENT_UID.to_string() },
                        { "name": "CODE_EXEC_CONTROL_UIDS", "value": RUNNER_UID.to_string() },
                        { "name": "CODE_EXEC_RUN_ID", "value": spec.run_id },
                    ],
                    "volumeMounts": [workspace, socket, { "name": "work-tmp", "mountPath": "/tmp" }],
                    "securityContext": locked_down(WORK_UID),
                    "resources": { "limits": { "cpu": "1", "memory": "512Mi" } },
                },
                {
                    "name": "runner",
                    "image": spec.image,
                    "command": ["sleep", "infinity"],
                    "volumeMounts": [socket],
                    "securityContext": locked_down(RUNNER_UID),
                    "resources": { "limits": { "cpu": "100m", "memory": "64Mi" } },
                },
            ],
        },
    })
}

/// The part of a live Pod that [`Sessions`] reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PodInfo {
    pub generation: u64,
    pub attempt: String,
    /// The Pod has a deletion timestamp.
    pub terminating: bool,
}

impl PodInfo {
    /// Read a Pod object from the API.
    #[must_use]
    pub fn from_pod(pod: &Value) -> Self {
        let notes = &pod["metadata"]["annotations"];
        Self {
            generation: notes[GENERATION].as_str().and_then(|g| g.parse().ok()).unwrap_or(0),
            attempt: notes[ATTEMPT].as_str().unwrap_or_default().to_owned(),
            terminating: !pod["metadata"]["deletionTimestamp"].is_null(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum KubeError {
    /// The Pod is being deleted. Call again after it is gone.
    Terminating,
    /// The API call failed.
    Api(String),
}

/// The Pod calls that [`Sessions`] makes.
pub trait PodApi {
    /// The Pod, or `None` when it does not exist.
    ///
    /// # Errors
    ///
    /// The API call failed.
    fn get(&mut self, name: &str) -> Result<Option<PodInfo>, KubeError>;
    /// # Errors
    ///
    /// The API call failed.
    fn create(&mut self, manifest: &Value) -> Result<(), KubeError>;
    /// Delete without waiting. A missing Pod is not an error.
    ///
    /// # Errors
    ///
    /// The API call failed.
    fn delete(&mut self, name: &str) -> Result<(), KubeError>;
    /// Set the annotation of the active attempt.
    ///
    /// # Errors
    ///
    /// The API call failed.
    fn annotate_attempt(&mut self, name: &str, run_id: &str) -> Result<(), KubeError>;
    /// Run `argv` in one container and return its stdout.
    ///
    /// # Errors
    ///
    /// The API call failed, or the command failed.
    fn exec(&mut self, name: &str, container: &str, argv: &[&str]) -> Result<String, KubeError>;
}

/// The Pod of a conversation, for one generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub pod: String,
    pub generation: u64,
    /// The Pod is new.
    pub created: bool,
}

/// One Pod per conversation.
pub struct Sessions<A: PodApi> {
    pub api: A,
    pub image: String,
    generations: HashMap<String, u64>,
}

impl<A: PodApi> Sessions<A> {
    pub fn new(api: A, image: String) -> Self {
        Self {
            api,
            image,
            generations: HashMap::new(),
        }
    }

    /// The current generation of a conversation. 0 before its first Pod.
    #[must_use]
    pub fn generation(&self, conversation_id: &str) -> u64 {
        self.generations.get(conversation_id).copied().unwrap_or(0)
    }

    /// Start counting from a stored generation, such as after a restart.
    pub fn restore(&mut self, conversation_id: &str, generation: u64) {
        let current = self.generations.entry(conversation_id.to_owned()).or_insert(0);
        *current = (*current).max(generation);
    }

    /// The Pod of the conversation for `run_id`. A new Pod gets the current generation. A live Pod of another
    /// attempt gets the new attempt through the runner container.
    ///
    /// # Errors
    ///
    /// The old Pod is still being deleted, or an API call failed.
    pub fn ensure(&mut self, conversation_id: &str, run_id: &str) -> Result<Lease, KubeError> {
        let pod = pod_name(conversation_id);
        match self.api.get(&pod)? {
            Some(info) if info.terminating => Err(KubeError::Terminating),
            Some(info) if info.generation < self.generation(conversation_id) => {
                // A Pod from before a revoke that the delete did not reach yet.
                self.api.delete(&pod)?;
                Err(KubeError::Terminating)
            }
            Some(info) => {
                self.restore(conversation_id, info.generation);
                if info.attempt != run_id {
                    self.api.exec(&pod, "runner", &["code-exec", "attempt", run_id])?;
                    self.api.annotate_attempt(&pod, run_id)?;
                }
                Ok(Lease {
                    pod,
                    generation: info.generation,
                    created: false,
                })
            }
            None => {
                let generation = self.generation(conversation_id);
                self.generations.insert(conversation_id.to_owned(), generation);
                let spec = SessionSpec {
                    conversation_id: conversation_id.to_owned(),
                    run_id: run_id.to_owned(),
                    generation,
                    image: self.image.clone(),
                };
                self.api.create(&session_pod(&spec))?;
                Ok(Lease {
                    pod,
                    generation,
                    created: true,
                })
            }
        }
    }

    /// Revoke the conversation: delete its Pod and move to the next generation. Returns the new generation.
    ///
    /// # Errors
    ///
    /// The delete failed. The generation moves on anyway, so late events are refused.
    pub fn revoke(&mut self, conversation_id: &str) -> Result<u64, KubeError> {
        let next = self.generation(conversation_id) + 1;
        self.generations.insert(conversation_id.to_owned(), next);
        self.api.delete(&pod_name(conversation_id))?;
        Ok(next)
    }

    /// Whether an event from `generation` may change the conversation.
    #[must_use]
    pub fn accepts(&self, conversation_id: &str, generation: u64) -> bool {
        generation == self.generation(conversation_id)
    }
}

/// [`PodApi`] through the kubectl binary.
pub struct Kubectl {
    pub bin: PathBuf,
    pub context: Option<String>,
    pub namespace: String,
}

impl Kubectl {
    fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<(bool, String, String), KubeError> {
        // limit: kube.call (one kubectl per call; stdout capped at MAX_OUTPUT)
        let mut command = Command::new(&self.bin);
        if let Some(context) = &self.context {
            command.arg("--context").arg(context);
        }
        command
            .arg("--namespace")
            .arg(&self.namespace)
            .args(args)
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|err| KubeError::Api(format!("kubectl: {err}")))?;
        if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(bytes).map_err(|err| KubeError::Api(err.to_string()))?;
        }
        let mut stderr = child.stderr.take();
        // limit: kube.call (stderr reader of the kubectl above, capped at MAX_OUTPUT)
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.take(MAX_OUTPUT).read_to_string(&mut text);
            }
            text
        });
        let mut out = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            pipe.take(MAX_OUTPUT)
                .read_to_end(&mut out)
                .map_err(|err| KubeError::Api(err.to_string()))?;
        }
        let status = child.wait().map_err(|err| KubeError::Api(err.to_string()))?;
        let err = errors.join().unwrap_or_default();
        Ok((status.success(), String::from_utf8_lossy(&out).into_owned(), err))
    }

    fn ok(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<String, KubeError> {
        match self.run(args, stdin)? {
            (true, out, _) => Ok(out),
            (false, _, err) => Err(KubeError::Api(err.trim().to_owned())),
        }
    }
}

impl PodApi for Kubectl {
    fn get(&mut self, name: &str) -> Result<Option<PodInfo>, KubeError> {
        match self.run(&["get", "pod", name, "-o", "json"], None)? {
            (true, out, _) => {
                let pod: Value = serde_json::from_str(&out).map_err(|err| KubeError::Api(err.to_string()))?;
                Ok(Some(PodInfo::from_pod(&pod)))
            }
            (false, _, err) if err.contains("NotFound") => Ok(None),
            (false, _, err) => Err(KubeError::Api(err.trim().to_owned())),
        }
    }

    fn create(&mut self, manifest: &Value) -> Result<(), KubeError> {
        let body = serde_json::to_vec(manifest).map_err(|err| KubeError::Api(err.to_string()))?;
        self.ok(&["create", "-f", "-"], Some(&body)).map(drop)
    }

    fn delete(&mut self, name: &str) -> Result<(), KubeError> {
        self.ok(&["delete", "pod", name, "--wait=false", "--ignore-not-found"], None)
            .map(drop)
    }

    fn annotate_attempt(&mut self, name: &str, run_id: &str) -> Result<(), KubeError> {
        self.ok(
            &["annotate", "pod", name, "--overwrite", &format!("{ATTEMPT}={run_id}")],
            None,
        )
        .map(drop)
    }

    fn exec(&mut self, name: &str, container: &str, argv: &[&str]) -> Result<String, KubeError> {
        let mut args = vec!["exec", name, "-c", container, "--"];
        args.extend_from_slice(argv);
        self.ok(&args, None)
    }
}

#[cfg(test)]
#[path = "kube_tests.rs"]
mod tests;
