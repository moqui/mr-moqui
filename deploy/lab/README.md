# deploy/lab

A kind cluster for Kubernetes fixtures. It runs on Podman. The pins for kind, kubectl and the node image come from [versions.yaml](../helm/moqui/versions.yaml).

| Profile | File | Use |
|---|---|---|
| `small` | `kind-small.yaml` | One node. The smoke test on a shared development host. |
| `full` | `kind-traffic.yaml` | One control plane and three workers in three zones, with Cilium replacing kube-proxy. Use a dedicated test host. |

```sh
deploy/lab/lab.sh up small   # make the cluster
deploy/lab/lab.sh smoke      # nodes Ready, one restricted Pod Ready
deploy/lab/lab.sh down       # delete it
```

kind and kubectl run from `PATH` when they are the pinned versions, else through `mise exec`.

## Limits

The lab must not starve the host.

| Limit | Default | Setting |
|---|---|---|
| Memory the script and its tools may use | 1 GiB | `LAB_SCRIPT_MEMORY` |
| Processes the script may start | 256 | `LAB_SCRIPT_TASKS` |
| Free memory that `up` requires | 8 GiB | `LAB_MIN_FREE_GIB` |
| CPUs per node container | 2 | `LAB_CPUS` |
| Memory per node container | 3g | `LAB_MEMORY` |

The script starts itself again in a `systemd-run --user --scope` with the first two limits. `up` caps each node container with `podman update` right after it is created.

## Node image

No `kindest/node` image is published for the Kubernetes pin 1.35.11. `kind build node-image` fails on rootless Podman. The lab uses the newest published 1.35 image, 1.35.8, by digest. `smoke` prints the difference. Build the 1.35.11 image on a rootful Podman or Docker host, then set its digest in `versions.yaml`.

The node image holds systemd and Debian packages under GPL and LGPL. Its `kind-node-image` exception allows lab use only.

## What the small profile does not prove

Traffic, zones, load balancer IPs, faults and capacity need the full profile or a real cell.
