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

//! In-process Kubernetes API client, admission-compliant Session/Job/Grant manifest builders (including D100
//! general-purpose GPU scheduling), and the leader-elected `moqui-capacity` controller (plan 01, 02, 10, IP-1.2).

pub mod capacity;
pub mod client;
pub mod manifests;

pub use capacity::{reconcile_once, CapacityConfig, ForeignPv, ReconcileReport};
pub use client::{
    HttpKubeClient, KubeApi, KubeConfig, KubeError, LeaseInfo, NodeCondition, NodeInfo, NodeTaint, PodSummary, PvInfo,
};
pub use manifests::{
    build_job_grant_secret, build_runner_job, build_session_pod, GpuRequest, JobGrantSecretSpec, JobRole,
    RunnerJobSpec, SessionPodSpec,
};

#[cfg(test)]
#[path = "kube_tests.rs"]
mod tests;
