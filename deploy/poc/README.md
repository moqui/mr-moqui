# deploy/poc

The PoC session Pod (plan 11 §5.6 and §6.3, slice C). It runs on the [kind lab](../lab/README.md) with runc and trusted fixtures only.

| File | Use |
|---|---|
| `Containerfile` | The session image: `code-exec`, and `moqui-sh` as `bash`, `sh` and `zsh` in `/opt/moqui/shim`. |
| `poc.sh` | Build and load the image, run the H4 checks, delete the Pods. |

The Pod manifest comes from `moqui_code::kube::session_pod`. `moqui-kube manifest <conversation> <runId> <generation>` prints it.

```sh
cargo build -p moqui-code --bins
deploy/lab/lab.sh up small && deploy/lab/lab.sh smoke
deploy/poc/poc.sh image      # localhost/moqui-session:poc into the lab
deploy/poc/poc.sh check      # one PASS or FAIL line per check
deploy/poc/poc.sh clean
deploy/lab/lab.sh down
```

`poc.sh` runs in a user scope capped at 1 GiB and 256 tasks (`POC_SCRIPT_MEMORY`, `POC_SCRIPT_TASKS`).

## The Pod

| Container | UID | Runs | Mounts |
|---|---|---|---|
| `agent` | 1001 | the harness (a `sleep` stand-in in the PoC); `moqui-sh` first on PATH | workspace, exec socket |
| `work` | 1002 | `code-exec` | workspace, exec socket, `/tmp` |
| `runner` | 1003 | the stand-in for the runner control channel | exec socket |

Every container runs as non-root with a read-only root file system, no privilege escalation, all capabilities dropped and a memory cap. The Pod has no service account token, no service links, no host namespaces and a separate PID namespace per container.

## Checks

| Plan 11 §6.3 row | Check in `poc.sh check` |
|---|---|
| One Pod per conversation | Two conversations make two Pods. A second message reuses its Pod. A new attempt reuses the Pod and sets the attempt through `runner`. |
| Commands in `work` | `bash` and `sh` through the shim run as 1002. The spawn gets `code-exec`'s environment. Direct execution in `agent` stays 1001. |
| Edits in `agent` | `agent` reads a file that a spawn wrote in the checkout. A spawn from `/` is refused (exit 126). |
| Peers | `work` cannot spawn. `agent` cannot revoke. The old attempt is refused after a new one. |
| No credential (part of SEC-01, D86 inventory) | No `/var/run/secrets/kubernetes.io` in any container. The env names are printed. |
| Revoke | Revoke during a running tool call deletes the Pod and ends the call. The next message makes a Pod of generation 1. The unit tests in `kube_tests.rs` refuse a late event of the old generation. |

## Result on 2026-12-09

24 of 24 checks passed on the small profile (one node, Kubernetes 1.35.8, rootless Podman).

The D86 inventory found the `KUBERNETES_SERVICE_*` and `KUBERNETES_PORT*` variables in each container. Kubernetes sets them even with `enableServiceLinks: false`. No container has a token, so a call to the API server is anonymous. A NetworkPolicy that blocks the API server needs Cilium (the full profile) and is not proved here.

## Not proved here

- The real harness CLIs in `agent`, the broker, the model relay and the connector routes (H5, SEC-04, SEC-09, SEC-10).
- The Kata pod with an external runner (K1 target).
- The demo script in a Pod (§4.1 steps 1–8). It needs the CLIs and the fixture broker.
