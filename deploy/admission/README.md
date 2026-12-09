# deploy/admission

The runner admission policies (plan 02 §8.2, plan 01 §3) and the M19 and M21 checks (plan 09 §1.4). They run on the [kind lab](../lab/README.md).

| File | Use |
|---|---|
| `base.yaml` | The namespaces, ServiceAccounts, RBAC, RuntimeClasses and the parameter ConfigMap `moqui-admission-params`. |
| `runner-pods.yaml` | `moqui-runner-pods` (session and Job Pods) and `moqui-runner-jobs` (Job fields). |
| `nodes.yaml` | `moqui-node-pv` (M19 local PVs) and `moqui-node-labels` (qualification labels). |
| `fixtures/` | A good session Pod, a good verifier Pod, a Job with a bad Pod template and the M21 Job. |
| `check.sh` | Apply the policies, run the checks, clean up. |

```sh
deploy/lab/lab.sh up small
deploy/poc/poc.sh image          # M21 uses localhost/moqui-session:poc
deploy/admission/check.sh check  # one PASS or FAIL line per check
deploy/admission/check.sh clean
```

`check.sh` runs in a user scope capped at 1 GiB and 256 tasks (`ADMISSION_SCRIPT_MEMORY`, `ADMISSION_SCRIPT_TASKS`).

## Policies

| Policy | Scope | It refuses |
|---|---|---|
| `moqui-runner-pods` | Pods in namespaces labeled `moqui.org/runner-pool=true` | A wrong creator; a wrong role, env or session label; a wrong ServiceAccount; token automount; host namespaces; an unqualified RuntimeClass; `hostUsers` for a user-namespace class; a wrong fsGroup; no agent-ready selector or toleration; volumes other than PVC, generic ephemeral, emptyDir and approved Job token projections; a token mount outside `prepare`, `collect` and `launch-agent`; containers outside the role template; images not pinned to an allowed digest; a wrong UID; privilege, escalation, a writable root or kept capabilities; added capabilities other than `SETUID` and `SETGID` on the Job workload; host ports; no memory limit; a wrong seccomp profile; debug containers. |
| `moqui-runner-jobs` | Jobs in the same namespaces | A wrong creator, a non-Job role, `backoffLimit` other than 0, `podReplacementPolicy` other than `Failed`, token automount. |
| `moqui-node-pv` | All PersistentVolumes | An `mq-` PV from any identity other than the node agent. From the node agent: a PV for another node, a second node, another path or another name prefix, or a request with no node identity. |
| `moqui-node-labels` | Nodes and `nodes/status` | Any addition, change or removal of a `node-restriction.kubernetes.io/moqui-rc-*` or `moqui.org/qualification*` label by an identity other than the qualification controller. This includes cluster admins and Node CREATE. |

All policies use `failurePolicy: Fail`. The two runner bindings use `parameterNotFoundAction: Deny`, so a missing parameter object refuses every Pod and Job.

The parameters come from the environment settings in production. The lab values are in `base.yaml`.

## Measured on the lab (Kubernetes 1.35.8, kind)

| Item | Result |
|---|---|
| Pod and Job shape | 46 checks pass (67 in all). Pod Security `restricted` on `moqui-runners` refuses some variants first, so the host access variants run in `moqui-verify`. |
| Job controller Pods | The Job controller's Pod for a hostPath template gets a `FailedCreate` event from `moqui-runner-pods`. |
| M19 | 8 checks pass. The node name comes from the `authentication.kubernetes.io/node-name` user extra in a bound token. The lab impersonates it. |
| Node labels | 9 checks pass. A cluster admin cannot add, change or remove a qualification label. |
| M21 | Delete and evict each leave one created Pod and a Failed Job. |
| Fail closed | With no parameter ConfigMap, a good session Pod is refused. |

The API server refuses `hostNetwork` and `hostPID` when `hostUsers: false`, before the policy runs. The checks for those also set `hostUsers`.

`registry.k8s.io/pause` exits 0 on SIGTERM. A deleted pause Pod made the M21 Job Complete, not Failed. It still made no second Pod. The workload must exit non-zero on SIGTERM, and the trusted completion record decides success, not the Job status.
