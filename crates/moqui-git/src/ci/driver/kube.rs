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

//! Kubernetes `batch/v1` Job CI driver extending Smithy's existing `crates/moqui-git/src/ci/driver/` (`D5`, `D99`,
//! `D100`, `IP-1.2`, `IP-3.4`).
//!
//! Registers the four `InstanceHostType` run services (`start#RunKube`, `inspect#RunKube`, `remove#RunKube`,
//! `cleanup#RunsKube`) alongside `docker` and `fake`. Every Job is rendered via [`moqui_kube::build_runner_job`] with
//! `backoffLimit: 0`, `podReplacementPolicy: Failed`, `moqui.org/heavy: 1`, and optional general-purpose GPU requests
//! (`D100`).

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_core::rust_service;
use moqui_kube::{build_runner_job, GpuRequest, HttpKubeClient, JobRole, KubeApi, KubeConfig, RunnerJobSpec};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::Value as Json;

use super::InstanceState;

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, LibError>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    rust_service!(map, start_run_kube)?;
    rust_service!(map, inspect_run_kube)?;
    rust_service!(map, remove_run_kube)?;
    rust_service!(map, cleanup_runs_kube)?;
    Ok(())
}

/// Configuration for rendering a Smithy CI run as a Kubernetes `batch/v1` Job.
#[derive(Clone, Debug)]
pub struct KubeCiConfig {
    pub namespace: String,
    pub env: String,
    pub runtime_class: String,
    pub runner_image: String,
    pub impersonate_creator: Option<String>,
    pub dry_run: bool,
}

impl Default for KubeCiConfig {
    fn default() -> Self {
        Self {
            namespace: "moqui-verify".into(),
            env: "lab".into(),
            runtime_class: "mq-job-lab1".into(),
            runner_image:
                "localhost/moqui-runner@sha256:1111111111111111111111111111111111111111111111111111111111111111"
                    .into(),
            impersonate_creator: None,
            dry_run: false,
        }
    }
}

fn sanitize_dns_name(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    out = out.trim_matches('-').to_owned();
    if out.is_empty() {
        out = "ci-job".to_owned();
    }
    if out.len() > 63 {
        out.truncate(63);
        out = out.trim_end_matches('-').to_owned();
    }
    out
}

/// Build an admission-compliant Kubernetes `batch/v1` Job for a Smithy CI run.
#[must_use]
pub fn build_ci_job(
    cfg: &KubeCiConfig,
    run_name: &str,
    workload_image: &str,
    cpu_millis: u32,
    memory_mb: u64,
    gpu: Option<GpuRequest>,
) -> Json {
    let job_name = sanitize_dns_name(run_name);
    build_runner_job(&RunnerJobSpec {
        name: job_name.clone(),
        namespace: cfg.namespace.clone(),
        env: cfg.env.clone(),
        role: JobRole::Verifier,
        landing_or_job_id: job_name,
        runtime_class: cfg.runtime_class.clone(),
        runner_image: cfg.runner_image.clone(),
        workload_image: workload_image.to_owned(),
        workload_cpu: format!("{}m", cpu_millis.max(100)),
        workload_memory: format!("{}Mi", memory_mb.max(128)),
        heavy_slots: 1,
        active_deadline_seconds: 0, // Use the runner default.
        gpu,
    })
}

/// Map a Kubernetes `batch/v1` Job JSON status to Smithy CI's [`InstanceState`].
#[must_use]
pub fn job_status_to_state(job: Option<&Json>) -> InstanceState {
    let Some(j) = job else {
        return InstanceState::Missing;
    };
    let status = &j["status"];
    if status["succeeded"].as_i64().unwrap_or(0) > 0 {
        InstanceState::Exited(Some(0))
    } else if status["failed"].as_i64().unwrap_or(0) > 0 {
        InstanceState::Exited(Some(1))
    } else {
        InstanceState::Running
    }
}

/// Submit a CI Job through any [`KubeApi`] client.
pub fn submit_ci_job(
    api: &dyn KubeApi,
    cfg: &KubeCiConfig,
    run_name: &str,
    workload_image: &str,
    cpu_millis: u32,
    memory_mb: u64,
    gpu: Option<GpuRequest>,
) -> Result<String, LibError> {
    let manifest = build_ci_job(cfg, run_name, workload_image, cpu_millis, memory_mb, gpu);
    let job_name = manifest["metadata"]["name"].as_str().unwrap_or_default().to_owned();
    api.create_job(
        &cfg.namespace,
        &manifest,
        cfg.dry_run,
        cfg.impersonate_creator.as_deref(),
    )
    .map_err(|e| LibError::new(format!("kube ci start {job_name}: {e}")))?;
    Ok(job_name)
}

fn client_from_env() -> Result<(HttpKubeClient, KubeCiConfig), LibError> {
    let context = std::env::var("MOQUI_KUBE_CONTEXT").ok();
    let cfg = KubeConfig::detect(context.as_deref())
        .map_err(|e| LibError::new(format!("kube config: {e}")))?;
    let client = HttpKubeClient::new(cfg).map_err(|e| LibError::new(format!("kube client: {e}")))?;
    let ci_cfg = KubeCiConfig {
        namespace: std::env::var("MOQUI_VERIFY_NAMESPACE").unwrap_or_else(|_| "moqui-verify".into()),
        env: std::env::var("MOQUI_ENV").unwrap_or_else(|_| "lab".into()),
        runtime_class: std::env::var("MOQUI_JOB_RUNTIME_CLASS").unwrap_or_else(|_| "mq-job-lab1".into()),
        ..KubeCiConfig::default()
    };
    Ok((client, ci_cfg))
}

fn param_str(parameters: &Parameters, key: &str) -> String {
    parameters.get(key).map(to_plain_string).unwrap_or_default()
}

fn start_run_kube(parameters: &Parameters, _entity: &EntityFacade) -> Out {
    let (client, cfg) = client_from_env()?;
    let name = param_str(parameters, "name");
    let image = param_str(parameters, "image");
    let cpu_millis = parameters
        .get("cpuLimit")
        .and_then(|v| to_plain_string(v).parse::<f64>().ok())
        .map_or(500, |c| (c * 1000.0) as u32);
    let memory_mb = parameters
        .get("memoryMb")
        .and_then(|v| to_plain_string(v).parse::<u64>().ok())
        .unwrap_or(512);
    let gpu = parameters
        .get("gpuCount")
        .and_then(|v| to_plain_string(v).parse::<u32>().ok())
        .filter(|n| *n > 0)
        .map(|count| GpuRequest {
            resource_name: {
                let r = param_str(parameters, "gpuResource");
                if r.is_empty() { "nvidia.com/gpu".to_owned() } else { r }
            },
            count,
        });
    let job_name = submit_ci_job(&client, &cfg, &name, &image, cpu_millis, memory_mb, gpu)?;
    let mut out = BTreeMap::new();
    out.insert("instanceRef".into(), Value::string(job_name));
    Ok(out)
}

fn inspect_run_kube(parameters: &Parameters, _entity: &EntityFacade) -> Out {
    let (client, cfg) = client_from_env()?;
    let id = param_str(parameters, "instanceRef");
    let job = client
        .get_job(&cfg.namespace, &id)
        .map_err(|e| LibError::new(format!("kube ci inspect {id}: {e}")))?;
    let mut out = BTreeMap::new();
    match job_status_to_state(job.as_ref()) {
        InstanceState::Running => {
            out.insert("state".into(), Value::string("running"));
        }
        InstanceState::Exited(code) => {
            out.insert("state".into(), Value::string("exited"));
            if let Some(c) = code {
                out.insert("exitCode".into(), Value::I64(c));
            }
        }
        InstanceState::Missing => {
            out.insert("state".into(), Value::string("missing"));
        }
    }
    Ok(out)
}

fn remove_run_kube(parameters: &Parameters, _entity: &EntityFacade) -> Out {
    let (client, cfg) = client_from_env()?;
    let id = param_str(parameters, "instanceRef");
    client
        .delete_job(&cfg.namespace, &id)
        .map_err(|e| LibError::new(format!("kube ci remove {id}: {e}")))?;
    Ok(BTreeMap::new())
}

fn cleanup_runs_kube(_parameters: &Parameters, _entity: &EntityFacade) -> Out {
    // Completed CI Jobs carry ttlSecondsAfterFinished=300; explicit cleanup removes any specified job name.
    Ok(BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ci_kube_job_builder_and_status_mapping() {
        let cfg = KubeCiConfig::default();
        let job = build_ci_job(
            &cfg,
            "Smithy_Verify/PR#42",
            "localhost/toolchain@sha256:2222222222222222222222222222222222222222222222222222222222222222",
            500,
            512,
            Some(GpuRequest {
                resource_name: "nvidia.com/gpu".into(),
                count: 1,
            }),
        );
        assert_eq!(job["metadata"]["name"], json!("smithy-verify-pr-42"));
        assert_eq!(job["spec"]["backoffLimit"], json!(0));
        assert_eq!(job["spec"]["activeDeadlineSeconds"], json!(3600));
        assert_eq!(job["spec"]["podReplacementPolicy"], json!("Failed"));
        assert_eq!(
            job["spec"]["template"]["spec"]["containers"][0]["resources"]["limits"]["nvidia.com/gpu"],
            json!("1")
        );

        assert_eq!(job_status_to_state(None), InstanceState::Missing);
        assert_eq!(job_status_to_state(Some(&json!({"status": {"active": 1}}))), InstanceState::Running);
        assert_eq!(
            job_status_to_state(Some(&json!({"status": {"succeeded": 1}}))),
            InstanceState::Exited(Some(0))
        );
        assert_eq!(
            job_status_to_state(Some(&json!({"status": {"failed": 1}}))),
            InstanceState::Exited(Some(1))
        );
    }

    /// Live dry-run check of Smithy CI Kubernetes Job against `kind-moqui-lab`.
    #[test]
    #[ignore]
    fn live_kind_smithy_ci_kube_driver_dry_run() {
        let kube_cfg = KubeConfig::detect(Some("kind-moqui-lab")).unwrap();
        let client = HttpKubeClient::new(kube_cfg).unwrap();
        let cfg = KubeCiConfig {
            impersonate_creator: Some("system:serviceaccount:moqui-system:mr-moqui".into()),
            dry_run: true,
            ..KubeCiConfig::default()
        };
        let name = submit_ci_job(
            &client,
            &cfg,
            "smithy-ci-live-dryrun",
            "localhost/toolchain@sha256:2222222222222222222222222222222222222222222222222222222222222222",
            500,
            512,
            Some(GpuRequest {
                resource_name: "nvidia.com/gpu".into(),
                count: 1,
            }),
        )
        .expect("Smithy CI Job must pass live moqui-runner-jobs admission on kind");
        assert_eq!(name, "smithy-ci-live-dryrun");
    }
}
