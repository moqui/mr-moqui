# deploy

Kubernetes deploy inputs for MR Moqui and its kind lab. Single-host and Podman deploys are in [podman/](../podman/README.md) and [docs/Run-Deploy.md](../docs/Run-Deploy.md).

| Path | What |
|---|---|
| `helm/moqui/versions.yaml` | Pins: version, SPDX license, owner, allowed use and digest of each artifact |
| `lab/` | The kind lab and its smoke test ([lab/README.md](lab/README.md)) |

## Pins and licenses

Each pin in `helm/moqui/versions.yaml` names its license as an SPDX expression. The allowed licenses are `[licenses].allow` in [deny.toml](../deny.toml), the same list as the Rust graph.

A license outside that list needs an entry in `exceptions` of the same file:

- The exception names the exact license and the uses it allows: `lab`, `build` or `production`.
- A lab exception never covers production.
- An exception covers named artifacts only, never a whole distribution or image without a package list.

A pin has a `sha256:` digest, or `status: pending` until its digest is locked.

```sh
scripts/check-versions.py              # the file; a pending digest is a warning
scripts/check-versions.py --release    # also fails on a pending digest
scripts/check-versions.py --self-test  # each bad fixture fails, the good one passes
```

CI runs these and `cargo deny check bans licenses sources` in the `deps` job of [ci.xml](../ci.xml).
