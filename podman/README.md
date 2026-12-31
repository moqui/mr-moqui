# Podman and systemd

MR Moqui runs as one process. It can use the embedded Postgres it ships, and it terminates HTTPS itself from certificates in the runtime `cert/` directory (the old nginx-proxy file names still work). These files are the Podman image and four stacks, plus a systemd unit that runs the binary with no container. Choosing a deployment, its properties, upgrades and clusters are in [docs/Run-Deploy.md](../docs/Run-Deploy.md).

There is no nginx-proxy container. Nothing here publishes port 80 or 443. The server opens HTTPS on 8443 and SSH on 2222 and nothing else by default ([Run-Deploy, Ports](../docs/Run-Deploy.md#ports)), and the stacks publish those two, unprivileged ports a rootless Podman can bind. HTTPS answers from the first start with a self-signed certificate it makes in the data volume's `cert/` directory; put a certificate there (or set one up with ACME, System › Certificates) and set `moqui_conf__webapp_list__webapp__WEBROOT__https_enabled=true` and `moqui_conf__webapp_list__webapp__WEBROOT__https_port=8443`. SSH is the terminal client, SFTP and git (`ssh -p 2222 <user>@<host>`); turn it off with `moqui_conf__ssh_server__enabled=false` in the data volume's env file and drop its port line. Plain HTTP (8080) is off: behind a proxy that reaches the server over plain HTTP, set `moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=true` and `moqui_conf__webapp_list__webapp__WEBROOT__trusted_proxies`, and publish 8080.

## Image

The image is the Maximal package: embedded Postgres and the MySQL driver, no dev tools. Debian 13 supplies glibc (the binary needs 2.39 or newer, and no newer than Debian's 2.41: on a newer host, Ubuntu 26.04 for one, `podman/build.sh --in-build-image` builds it in the build image, and `build.sh` refuses a binary the base cannot start). Embedded Postgres brings its libraries. Chromium is not in the image. PDF stays unavailable until `screen-facade/pdf@chromium-path` points at one. The built-in engine's CPU helper, `moqui-ml-helper`, is beside the binary (both images), checked to start on the base as the binary is; the GPU helpers are not in the image ([Built-in models, The helper process](../docs/ai/Built-In-Models.md#the-helper-process)).

```sh
podman/build.sh            # ./moq build --release, then the image localhost/moqui:latest
podman/build.sh --nobuild  # image only, from an existing target/release/moqui
```

The image copies `runtime/components/base` and whatever is checked out under `runtime/components/addon` (no `.git` and no `target/`). Add components before building the image.

`podman/build.sh` uses `docker` when there is no `podman` on `PATH`.

### The build image

`moqui-build` (`Containerfile.build`) is the image pipeline jobs run in ([Pipelines](../docs/interfaces/Pipelines.md#images)): the same Debian base with the Rust toolchain `rust-toolchain.toml` pins, a C toolchain, git, bash, curl and the libraries embedded Postgres loads; the `moqui` binary, whose `moqui ci-run` is the job's runner; and an MR Moqui tree at `/opt/moqui` (what is tracked, no add-on components) for the built-in pipeline of a component repository.

```sh
podman/build.sh --build-image            # both images
podman/build.sh --only-build-image --nobuild --chromium --java
```

`--chromium` adds Chromium (PDF and the browser tests) and `--java` a Java runtime (for an OpenSearch that `./moq opensearch-download` gets in the job). `--desktop` adds what `./moq desktop build` needs on Linux (GTK 4's headers, patchelf and the Tauri CLI), so `./moq release-archives` builds the desktop app in it, as the `.deb` whose tree the host packs as a Flatpak ([Build-Test, Release archives](../docs/Build-Test.md#release-archives)). `podman/build.sh --run-in-build-image CMD...` runs a command in the image on this tree, with `target/build-image` as its target directory and the host's cargo registry and git dependencies, Postgres archives, CEF and embed caches shared, as `--in-build-image` builds. The image is tagged `localhost/moqui-build:latest` and with the binary's version. A job's container runs as uid 1000 with a read-only root, a volume at `/workspace` and a tmpfs at `/tmp`, so the image sets `HOME` and `CARGO_HOME` under `/workspace`.

### The image for agents

`moqui-agent` (`Containerfile.agent`) is what the Dev AIDE runs an agent's specs and commands in on a developer's machine
([Dev-AIDE, The container for agents](../docs/tools/Dev-AIDE.md#the-container-for-agents)): the host's own release with
the libraries embedded Postgres loads, the time zones with their old names, git, bash, ripgrep, jq and Node, and with
`--chromium` a Chromium. `--rust` adds what a build of the workspace with no network needs: a C and C++ toolchain, cmake, the
toolchain of `rust-toolchain.toml` with clippy and rustfmt, and the Postgres archive that a `moqui` embeds. Its labels `moqui.agent.chromium` and
`moqui.agent.rust` say what is in it. It holds no `moqui`: the server's own is mounted.

```sh
podman/build.sh --agent-image --chromium                    # with podman when it is on PATH, else docker
podman/build.sh --agent-image --chromium --engine docker
podman/build.sh --agent-image --chromium --rust             # agents build Rust too
```

## The server's container

The container starts as root so it can chown a new data volume, then drops to uid 1000 before the binary. The binary and the conf are root's and read-only to uid 1000; `/opt/moqui` is root's, group `moqui` and sticky, so the server adds files there but cannot replace the binary or the conf, and `components/` is uid 1000's. Embedded Postgres will not run as root. One volume, mounted at `/var/lib/moqui`, holds `db`, `log`, `cert`, `tmp`, `install`, `txlog`, and the generated secrets file. Those paths are symlinks into `/opt/moqui`, which is the runtime directory. A name in the volume that is itself a symlink is used as it is, and what it names must already be uid 1000's. An `env` file mounted read only keeps its owner; uid 1000 must be able to read it, and the server starts with it, but a setting changed in the app that is kept there cannot be saved.

The server starts sealed ([Run-Deploy, Sealed start](../docs/Run-Deploy.md#sealed-start)): a production container's
first start opens no port and waits on its operator socket for the seal to be made. The entrypoint makes that socket
as root, `/run/moqui-operator/moqui.sock` (`moqui operator bind`), and hands it to the server, so only root in the
container runs its commands; keep the recovery shares and the bundle off the host:

```sh
podman exec -it -u 0 <container> /opt/moqui/moqui operator init --method passphrase
podman exec -it -u 0 <container> /opt/moqui/moqui operator unseal    # after each restart
```

## Compose

`podman compose` needs a provider on `PATH`. On this layout that provider is Docker Compose, and it talks to the Podman API socket rather than to the `podman` command. Start the socket once per login (rootless):

```sh
systemctl --user start podman.socket
```

A system-wide Podman uses `sudo systemctl start podman.socket` instead. Each compose file sets the project name `moqui`, so run one stack at a time (two stacks would share the network and the `moqui-data` volume). Image names are fully qualified. There is no `container_name` and no `links`; containers reach each other by service name.

| File | Containers |
|---|---|
| `moqui-compose.yml` | moqui only. Embedded Postgres, search schema on that database. |
| `moqui-postgres-compose.yml` | moqui and Postgres 18. Search is the `search` schema on that server. |
| `moqui-postgres-opensearch-compose.yml` | moqui, Postgres 18, and OpenSearch 3.10.1. |
| `moqui-mysql-opensearch-compose.yml` | moqui, MySQL 9.5, and OpenSearch 3.10.1. |

```sh
cp podman/env.example podman/.env   # then set the passwords
podman compose -f podman/moqui-compose.yml up -d
podman exec moqui-moqui-1 curl -fsSk https://127.0.0.1:8443/health
```

`/health` answers `{"ready":true}` only for loopback and for addresses in `webapp-list/webapp[webroot]@status-ips` (default `127.0.0.1`). The check above runs inside the container, so it is loopback. A curl from the host to the published port is seen as the Podman bridge address and gets 404. Do not add that address to `status-ips`: every client of the published port may have it. Ask inside the container, or list the monitor's own address where the server sees it.

`podman/.env` supplies `MOQUI_DB_NAME`, `MOQUI_DB_USER`, `MOQUI_DB_PASSWORD`, and `MOQUI_DB_ROOT_PASSWORD`. The name and user default to `moqui`; the passwords have no default, and an external-database stack refuses to start until `MOQUI_DB_PASSWORD` and `MOQUI_DB_ROOT_PASSWORD` are set. The database ports are not published; each file has a commented `ports` line that publishes Postgres `5432` or MySQL `3306` on `127.0.0.1` when you need to reach it from the host. OpenSearch is not published.

`MOQUI_DB_ROOT_PASSWORD` is the database server's administrator's: Postgres's superuser `postgres`, or MySQL's `root`. MR Moqui signs in as `MOQUI_DB_USER`, which owns its database and has no other right ([The database's role](../docs/Run-Deploy.md#the-databases-role)). On Postgres `postgres-init.sh` makes that role, its database and the read-only role; on MySQL the image does. Both images do this only on the first start, with an empty volume. A changed name or password in `podman/.env` changes nothing in a volume that is there: change it in the database, or start with a new volume (`podman compose -f ... down -v` deletes the volumes of the stack, the server's data too). Remove the volume as well when the first start failed (`podman compose logs postgres` says why): the image does not run the script again.

An empty datasource `sslmode` means verified TLS. The database containers do not serve a certificate this client can verify, so the external stacks set `moqui_conf__entity_facade__datasource__TRANSACTIONAL__sslmode=disable` on the compose network. For a real server with TLS, set `verify-full` and the datasource's `sslrootcert` to its CA file.

OpenSearch's client checks certificates and has no setting for a private CA. The image's HTTPS certificate is self-signed, so these stacks turn the security plugin off and use `http://opensearch:9200` inside the compose network. `moqui_conf__search_facade__cluster__run=false` keeps the server from launching a copy under `runtime/opensearch`. OpenSearch runs as uid 1000 and refuses to start as root, so it cannot chown a new volume. Docker Compose, the usual `podman compose` provider, also drops Podman's `:U` volume flag, so the files do not use it. A one-shot `opensearch-init` container (Debian, as root) chowns the data volume to 1000 before OpenSearch starts. The host also needs the same sysctl Docker requires, or the OpenSearch process refuses to start:

```sh
sudo sysctl -w vm.max_map_count=262144
```

`bootstrap.memory_lock` is off. Rootless Podman usually cannot grant `IPC_LOCK`.

The first start creates the tables and, on an empty database, loads the seed, seed-initial and install data (`tools@empty-db-load`). To load more later, such as the data of a component added to the image, use a one-off container while the server is stopped (a second process cannot open an embedded data directory the server already holds):

```sh
podman compose -f podman/moqui-compose.yml run --rm moqui load types=seed,seed-initial,install
```

`compose run` goes through the entrypoint, so the load runs as uid 1000. `compose exec` does not: it is root unless you pass `-u moqui`.

Switching from the embedded stack to an external database does not move the embedded data. The external database starts empty. `moqui-data` still holds logs, certificates, and generated secrets.

## systemd, no container

`systemd/moqui.service` runs `/opt/moqui/moqui`. That directory is an unpacked `./moq archive` (or a checkout laid out the same way): the binary, `components/`, and `MoquiConf.xml`. The process notifies systemd when the listener is bound (`READY=1`) and when it is stopping (`STOPPING=1`), so the unit is `Type=notify`. An in-app restart execs the binary in the same PID and sends `RELOADING=1` instead, so the unit stays up. No `NOTIFY_SOCKET` means those messages are skipped, which is how `./moq run` behaves.

```sh
sudo systemd-sysusers systemd/moqui.sysusers
sudo install -d -o moqui -g moqui /opt/moqui
# unpack the archive into /opt/moqui, or copy a built runtime there
sudo cp systemd/moqui.service /etc/systemd/system/moqui.service
sudo systemctl daemon-reload
sudo systemctl enable --now moqui
```

`/etc/moqui/environment` is optional. Put `MOQUI_CONF` or `MOQUI_RUNTIME` there when they must exist before the process starts. The binary reads `/opt/moqui/.env` on its own after the conf merge, and a `MOQUI_CONF` line in that file does not choose the conf, so the unit does not load `.env` as its environment file.

For a database on the same machine, the examples in `systemd/drop-in/` add `After=` and `Wants=`. Copy one to `/etc/systemd/system/moqui.service.d/`. A remote database needs neither.

## Quadlet

`podman/quadlet/moqui-browser-worker.container` runs the Assist presenter's browser worker on its own, with Chromium's sandbox (all capabilities dropped but `SYS_CHROOT`, no new privileges, `chromium-seccomp.json`) and nothing of the server's; the node dials it with `calls/presenter@worker-urls` ([Assist, Presenter](../docs/ai/Assist.md#presenter-in-a-call)). It publishes the worker on this machine alone, as its socket is plain `ws://`; for a node elsewhere, publish it on an address of a private network. The server image has no Chromium, so the worker's own is made from it (the unit's comment has the command).

`podman/quadlet/moqui.container` is the single-container stack as a systemd service. `Notify=true` uses the same `READY=1` message, and `Pull=never` keeps it on the local image. The external stacks stay compose files, so the environment is written down once.

```sh
mkdir -p ~/.config/containers/systemd
cp podman/quadlet/moqui.container podman/quadlet/moqui-data.volume ~/.config/containers/systemd/
systemctl --user daemon-reload
systemctl --user start moqui.service
```

Rootless user services need a lingering user (`loginctl enable-linger`) if they should run without a login. A system-wide copy goes in `/etc/containers/systemd/` and is `systemctl start moqui.service` without `--user`.


The offline source check uses Chromium as user 1000 in a network-disabled container. Its seccomp profile permits
the namespace calls Chromium uses for its browser sandbox. The container drops capabilities except the chroot
capability used by the sandbox. `chromium-seccomp.json` is the Apache-2.0 profile published by Playwright v1.64.1.
[Upstream profile](https://github.com/microsoft/playwright/blob/v1.64.1/utils/docker/seccomp_profile.json)

## ML helper images

`podman/build-ml-helper.sh` builds a local helper-only image from a Linux download or build. It never pushes.
Set `ENGINE=docker` to use Docker. Supply a third argument to choose a different tag.

```sh
podman/build-ml-helper.sh vulkan target/release/moqui-ml-helper
podman/build-ml-helper.sh cuda target/release/moqui-ml-helper-cuda
```

In **System › Instances**, create an instance with image `MlHelperVulkan` (CPU or Vulkan) or `MlHelperCuda`.
Use a lower-case name with up to 32 letters, digits and internal hyphens. For LocalDocker publish a loopback
port. Otherwise the manager must resolve the instance name and reach port 8090 on its network. Provision
generates a TLS certificate for both names and stores the keys in the environment vault. A successful start
pairs the helper with this server. If that fails see the provisioning report and
[managed serve](../crates/moqui-ml-helper/README.md#managed-serve).

Leave the GPU field empty for CPU on the Vulkan image. Enter `nvidia:all` or `nvidia:0,1` for the NVIDIA
Container Toolkit on Docker or NVIDIA CDI on Podman. For Mesa drivers enter e.g. `render:128:105` to grant
`/dev/dri/renderD128` and supplementary group 105. Use the actual group on the engine host. For rootless Podman,
`render:128:105:keep-id` maps the engine user's render-node access to container UID 1000. The helper requires Landlock and seccomp with the engine's default
profile. Check the helper log and its reported devices after starting.

Keep both volumes when deploying or rolling back a digest. The private state and script cache live under
`/control`, model files and compiled kernels under `/models`. For a big local disk, choose host storage and
prepare `/mnt/moqui-models/INSTANCE` on that host, owned by container UID and GID 1000. The parent must
be controlled by the host administrator. The engine's health probe verifies the pinned TLS endpoint returns
401 without credentials. Helpers uses the server's separate sealed administrative credential for status.
