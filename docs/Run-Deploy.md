# Run and Deploy

This guide covers running MR Moqui on your machine and deploying it on a server, in a container or as a cluster. It
also covers connecting instances to each other: PASS servers to a BOSS server, and developers' instances to a team's
group server. The first sections give the steps for the common cases; the sections after them have the detail. Building
and the build packages are in [Build-Test](Build-Test.md).

- [Quick start](#quick-start): develop on your machine, run one production server, deploy a single binary, run the
  ML helper on a GPU machine, run in a container
- [Everyday commands](#everyday-commands)
- [Choose a topology](#choose-a-topology)
- [Production checklist](#production-checklist)
- Detail:
  - setup: [Runtime directory and conf](#runtime-directory-and-conf), [Command line](#command-line),
    [Data and the first start](#data-and-the-first-start), [Database and search](#database-and-search),
    [HTTPS, ports and proxies](#https-ports-and-proxies);
  - deployments: [One production server](#one-production-server), [Cluster](#cluster),
    [PASS servers with a BOSS server or cluster](#pass-servers-with-a-boss-server-or-cluster),
    [Dev instances with a dev group server](#dev-instances-with-a-dev-group-server),
    [A public group server](#a-public-group-server),
    [A local server with an edge node](#a-local-server-with-an-edge-node), [An all-in-one node](#an-all-in-one-node),
    [Managed instances](#managed-instances);
  - reference: [Components](#components), [Moving from Moqui Java](#moving-from-moqui-java),
    [Directory layout](#directory-layout).

## Quick start

### Develop on your machine

You need Rust 1.99 or newer (`rustc --version`; quickjs-oxide declares 1.99, and `rust-toolchain.toml` pins 1.100.0),
git and bash, on Linux, macOS, or Windows. On Windows, install the MSVC toolchain (`x86_64-pc-windows-msvc`), Visual
Studio Build Tools with the "Desktop development with C++" workload, and Git for Windows, then use `moq.cmd` instead
of `./moq` (the binary is `target\release\moqui.exe`). The first build that needs it downloads NASM 3.02 to
`%USERPROFILE%\.moqui\nasm`; set `MOQUI_NASM` to an existing directory or `nasm.exe` to skip that download. A
`cargo build` that does not go through `moq` still needs NASM on `PATH`, and for a dev build or `cargo test`,
`CARGO_PROFILE_DEV_SPLIT_DEBUGINFO=packed`. NASM may no longer be needed at all: [Windows](Build-Test.md#windows).

```sh
git clone https://github.com/moqui/mr-moqui.git
cd mr-moqui
./moq component-get apps   # optional: mr-marble (Marble ERP), mr-boss, mr-pass, mr-home and mr-three (IronStone), with mr-mantle
./moq load                 # builds the Maximal package the first time, then loads every data type, demo included
./moq trust-dev-cert       # trust the shared dev CA for this user
./moq run                  # serves https://localhost:8443; ctrl-c stops it
```

Open `https://localhost:8443` and log in as `john.doe` with the password `moqui`.

- **The first build** downloads the embedded Postgres archive once (`scripts/pg-payload.sh strip`).
- **The dev conf** (`runtime/conf/MoquiDevConf.xml`) loads every data type into an empty database on the first start,
  so a plain `./moq run` gets the same data. `./moq load` is for loading again later.
- **On this machine only.** The dev conf serves HTTPS on `127.0.0.1`, as it does SSH: the demo data's users have known
  passwords, and Dev AIDE runs code as the server. The Android emulator and a phone over USB reach it with
  `adb reverse tcp:8443 tcp:8443`, as `https://localhost:8443`. For a phone or another machine on the network, a dev
  server in a container whose port is published, or, on Linux, a container on this machine that calls the dev server
  (it does not come in by loopback), set `moqui_conf__webapp_list__webapp__WEBROOT__http_bind=0.0.0.0` (every address,
  or one address of this machine) in `runtime/.env`; an empty value is not applied. Change the demo
  users' passwords or disable them first: the server warns at each start while a dev instance is reachable from other
  machines.
- **To update**, `./moq git-pull` pulls every repository, and `./moq run` builds before it starts.

### Run one production server

On a build machine with the same OS and CPU as the server, build the Maximal package into an archive, leaving out the
local database and secrets:

```sh
./moq archive --release --no-data   # mr-moqui-YYYYMMDD.zip, which expands to mr-moqui-YYYYMMDD/
```

On the server:

1. Make the `moqui` user and unpack the archive at `/opt/moqui`. The archive directory is a runtime directory with the
   binary in it. The `systemd/` files here and in step 4 come from a checkout.

   ```sh
   sudo systemd-sysusers systemd/moqui.sysusers   # makes the moqui user
   unzip mr-moqui-20261029.zip
   sudo install -d -o moqui -g moqui /opt/moqui
   sudo cp -a mr-moqui-20261029/. /opt/moqui/ && sudo chown -R moqui:moqui /opt/moqui
   sudo chown -R root:root /opt/moqui/moqui* /opt/moqui/MoquiConf.xml /opt/moqui/conf   # read-only to the server
   ```

2. Put the certificate for your host in `/opt/moqui/cert/`, for example certbot's `cert/erp.example.com/fullchain.pem`
   and `privkey.pem` ([certificates](#certificates)), or set a name up with ACME once the server runs. A key file
   there works and is named in a warning; once unsealed, `moqui operator secret put tls-key/<name> --file <key>` keeps
   it in the database instead ([where secrets live](#where-secrets-live)). With none there, the first start makes a
   self-signed certificate so that 8443 answers at once (browsers warn of it); it gives way to yours.
3. Write the host's settings to `/opt/moqui/.env`. Secrets do not go there: the server makes its own into `seal.json`
   and the database ([where secrets live](#where-secrets-live)).
   `webapp-list/webapp[webroot]@https-port` is the port clients use; leave it out when they reach the server on 443.
   `moqui_conf__user_facade__login__initial_admin_enabled=true` turns on the form that creates the first administrator (step 5); it is off unless set.

   ```sh
   sudo -u moqui tee /opt/moqui/.env > /dev/null <<'EOF'
   moqui_conf__webapp_list__webapp__WEBROOT__http_host=erp.example.com
   moqui_conf__webapp_list__webapp__WEBROOT__https_enabled=true
   moqui_conf__webapp_list__webapp__WEBROOT__https_port=8443
   moqui_conf__user_facade__login__initial_admin_enabled=true
   EOF
   sudo chmod 600 /opt/moqui/.env
   ```

4. Install the unit and start it, then make its seal. A production server starts sealed: it opens no port until it is
   unsealed, and waits on its operator socket for `moqui operator init` ([sealed start](#sealed-start)). With a TPM,
   `tpm` unseals it again at each reboot; write down the recovery shares `init` prints, one per holder.

   ```sh
   sudo cp systemd/moqui.service systemd/moqui-operator.socket /etc/systemd/system/
   sudo systemctl daemon-reload && sudo systemctl enable --now moqui-operator.socket moqui
   sudo /opt/moqui/moqui operator init --method tpm
   sudo /opt/moqui/moqui operator export-seal /root/moqui-seal-bundle.json   # once it serves; with the offline backups
   ```

5. The first start creates the tables and loads the seed, seed-initial and install data. Open
   `https://erp.example.com:8443/Login` and create the first administrator with **Create Initial Admin Account**. The
   form is there only while nobody has an account. From any machine but the server itself it also asks for the setup
   secret, which the server writes to its log at startup (`moqui.log`, the line that begins "No user account exists
   yet"). Check **Also join Administrators - Advanced** only if this account needs the advanced tools
   ([the first administrator](#the-first-administrator)). Then take `moqui_conf__user_facade__login__initial_admin_enabled=true` out of `.env`.
6. Keep the recovery bundle from step 4 with the database's backups, and export it again after a secret is put: it
   holds `seal.json`, whose bootstrap secrets include `entity-facade@crypt-pass`, the key of the encrypted fields.

Upgrades, backups, binding port 443 and the rest are in [One production server](#one-production-server).

### Deploy a single binary

A binary built with the production runtime in it ([Built-in runtime files](#built-in-runtime-files)) is the whole
deployment: no archive to unpack, and an upgrade is a new binary. On the build machine:

```sh
./moq archive --binary --embed-opensearch   # moqui-YYYYMMDD.gz, moqui-YYYYMMDD.sha256, moqui-YYYYMMDD-ml-helper.gz
```

`--binary` builds with `--embed production` (every base and add-on component in `runtime/components`, less tests and
plans); `--embed-opensearch` and `--embed-chromium` add those programs when the server has none of its own. The
built-in engine's helper (local models) is a program of its own, gzipped beside the binary for a package with the
engine; it goes beside `moqui`. On the
server, as in [Run one production server](#run-one-production-server) with the binary in place of the archive:

```sh
sudo install -d -o moqui -g moqui /opt/moqui /etc/moqui
gunzip -c moqui-20261114.gz | sudo install -o root -g root -m 755 /dev/stdin /opt/moqui/moqui
gunzip -c moqui-20261114-ml-helper.gz | sudo install -o root -g root -m 755 /dev/stdin /opt/moqui/moqui-ml-helper
sudo install -o moqui -g moqui -m 644 moqui-20261114.sha256 /opt/moqui/embedded.sha256
sudo tee /etc/moqui/environment > /dev/null <<'EOF'
MOQUI_RUNTIME=/opt/moqui
MOQUI_CONF=conf/MoquiProductionConf.xml
EOF
```

`MOQUI_RUNTIME` makes `/opt/moqui` the runtime though it has no `components/` yet, and `MOQUI_CONF` picks the
production conf built in (the binary alone otherwise runs the dev conf, on this machine only). The first start unpacks
Postgres, and OpenSearch when it is used, into `/opt/moqui/install/`, and reads every other file from the binary. With
`embedded.sha256` there it checks the binary against it first and does not start when a part differs; where settings
come from the environment, set `MOQUI_EMBEDDED_SHA256_RUNTIME` and the others instead (`moqui embedded checksum --env`
prints them). Put an edited conf or a changed file on disk and it is used in place of the built-in one.

### Run the ML helper on a GPU machine

The built-in engine's helper is also a download of its own ([Build-Test, The ML
helpers](Build-Test.md#the-ml-helpers)): `moqui-ml-helper-<version>-<os>-<arch>-<kind>.tar.gz` (`.zip` on Windows),
`vulkan` (Linux and Windows: the CPU and a GPU through Vulkan), `metal` (macOS) or `cuda` (NVIDIA), each with its
`.sha256`. It serves local models in OpenAI's API to a server, or any client, on another machine ([Ml-Helper,
Standalone](interfaces/Ml-Helper.md#standalone)). The same release's `vulkan` helper also goes beside a server's
`moqui` built without `glslc`, as `moqui-ml-helper`, and its `cuda` one beside any, as `moqui-ml-helper-cuda` (a
helper of another build is used with a warning, one of another protocol refused: [Built-in models, The helper
process](ai/Built-In-Models.md#the-helper-process)). On the GPU machine:

```sh
sha256sum -c moqui-ml-helper-0.1.0-linux-x86_64-vulkan.tar.gz.sha256    # macOS: shasum -a 256 -c
tar -xzf moqui-ml-helper-0.1.0-linux-x86_64-vulkan.tar.gz && cd moqui-ml-helper-0.1.0-linux-x86_64-vulkan
openssl rand -hex 32 > keys.txt && chmod 600 keys.txt                    # one key a line, one for each server
# helper.toml: models-location, the [[model]]s to offer, listen = "0.0.0.0:8090", keys = "keys.txt", tls-cert, tls-key
./moqui-ml-helper pull qwen3-4b-q4_k_m --config helper.toml
./moqui-ml-helper list --config helper.toml
./moqui-ml-helper serve --config helper.toml
```

The download's `README.txt` says the same, with what the helper needs installed (the Vulkan loader and the GPU's
driver; for CUDA the driver and the toolkit's runtime libraries) and its `THIRD-PARTY-NOTICES.txt` the licences of
what it links. Off loopback it serves only with keys, and on Linux only under Landlock and seccomp (on macOS and
Windows with `--allow-unconfined`); give it TLS or put a reverse proxy in front of it. The server names it as an
endpoint of the `chat-completions` protocol ([Ml-Helper, A server on a remote
helper](interfaces/Ml-Helper.md#a-server-on-a-remote-helper)).

### Run in a container

```sh
podman/build.sh                                    # ./moq build --release, then the image localhost/moqui:latest
cp podman/env.example podman/.env                  # then change the passwords
systemctl --user start podman.socket
podman compose -f podman/moqui-compose.yml up -d   # one container, embedded Postgres
podman exec moqui-moqui-1 curl -fsSk https://127.0.0.1:8443/health
```

The image runs the production conf, so the first start loads the seed, seed-initial and install data. The stacks
publish HTTPS (8443) and SSH (2222), the two listeners a server opens by default ([ports](#ports)). Three more
stacks (Postgres; Postgres and OpenSearch; MySQL and OpenSearch), the data volume and Quadlet are in
[podman/README.md](../podman/README.md).

## Everyday commands

`./moq` runs the tasks that were Gradle tasks in Moqui Java. `./moq help <task>` describes one, and a task name matches
by the prefix of each part (`./moq r-p` is `run-production`).

| Task | `./moq` | Moqui Java |
|---|---|---|
| Run the dev server | `./moq run` | `./gradlew run` |
| Run on another port | `./moq run -p 8081` | `java -jar moqui.war port=8081` |
| Run with the production conf | `./moq run-production` | `./gradlew runProduction` |
| Set a conf attribute for one run | `./moq run -D moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres` | `-Dmoqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres` |
| Load every data type | `./moq load` | `./gradlew load` |
| Load some types | `./moq load seed seed-initial install` | `./gradlew load -Ptypes=seed,seed-initial,install` |
| Load one component's data | `./moq load seed components=mr-mantle` | `java -jar moqui.war load components=...` |
| Load one file | `./moq load -l runtime/components/addon/mr-mantle/data/20-install/GeographyEurope.xml` | `java -jar moqui.war load location=...` |
| Start over with an empty database | `./moq clean-db && ./moq load` | `./gradlew cleanDb load` |
| Load once, then save a snapshot | `./moq load-save` | `./gradlew loadSave` |
| Save a snapshot / restore it | `./moq save-db before-upgrade`, `./moq reload-save before-upgrade` | `./gradlew reloadSave` |
| Pull every repository | `./moq git-pull` | `./gradlew gitPullAll` |
| Status of every repository | `./moq git-status` | `./gradlew gitStatusAll` |
| Get a component and its dependencies | `./moq component-get mr-boss` | `./gradlew getComponent -Pcomponent=...` |
| Run a component's specs | `./moq test mr-mantle` | `./gradlew runtime:component:mantle-usl:test` |
| Run client specs against a server | `./moq test-client framework -p 8443` | |
| Run a load script against a server | `./moq test-load mr-marble --script OrderToCash` | |
| Archive the runtime with the binary | `./moq archive --release` | `./gradlew addRuntime` |
| Remove obsolete cargo artifacts | `./moq clean` | |
| Reset the local instance, keep the current build and remove obsolete cargo artifacts | `./moq clean-dev` | |
| Reset the local instance and remove build output | `./moq clean-all` | `./gradlew cleanAll` |
| Remove the desktop or Android app's build output, keeping the server's | `./moq clean-desktop`, `./moq clean-mobile` | |
| Show the binary's package and features | `target/release/moqui version` (`target\release\moqui.exe version` on Windows) | |

## Choose a topology

| Topology | Use it for | Conf | Package | Database | Section |
|---|---|---|---|---|---|
| One dev instance | Developing on your machine | `conf/` (`MoquiDevConf.xml`) | Maximal with the dev tools (the default) | Embedded Postgres | [Quick start](#develop-on-your-machine) |
| One production server | One business or one site | `conf/` (`MoquiProductionConf.xml`) | Maximal (`--release`) | Embedded Postgres, or an external server | [One production server](#one-production-server) |
| One server, several sites by host name | Separate sites on sub-domains or related domains, each host with its own root screen | `conf/` (`MoquiSitesConf.xml`) | Maximal (`--release`) | As one production server | [Several sites by host name](#several-sites-by-host-name) |
| Cluster | More capacity, or a member that can fail | [`conf/local-cluster/`](../runtime/conf/local-cluster/README.md) | Enterprise (`--enterprise`) | One external Postgres for all members | [Cluster](#cluster) |
| PASS servers with a BOSS server or cluster | Public sites (forum, members) with no business data on the public machines | [`conf/pass/`](../runtime/conf/pass/README.md) | PASS: any server package, Lite is the smallest. BOSS: Maximal or Enterprise | Each PASS server its own; BOSS its own | [PASS](#pass-servers-with-a-boss-server-or-cluster) |
| Dev instances with a dev group server | A team: shared repositories, tasks and models | [`conf/dev-group/`](../runtime/conf/dev-group/README.md) | Laptops: Dev. Group server: Maximal or Enterprise | Each its own | [Dev group](#dev-instances-with-a-dev-group-server) |
| A public group server | An open-source project's or a community's git hosting, issues, merge requests, pipelines, forum and lists, open to the public; a dev group server too | [`conf/public-group/`](../runtime/conf/public-group/README.md) | Maximal with mr-boss and mr-pass; Enterprise as a cluster. Runners on another machine | Embedded Postgres, or an external server; repositories are rows of the content database | [Public group server](#a-public-group-server) |
| Public demo server | The apps for anyone to try with the `john.doe` login | `conf/` (`MoquiDemoConf.xml`) | Maximal (`--release`) | Embedded Postgres, restored on a schedule | [Public demo server](#public-demo-server) |
| A local server with an edge node | A server in the office, behind a firewall or a changing address, with a public presence: web access, mail, chat webhooks, public sites | [`conf/edge/`](../runtime/conf/edge/README.md) | Local: Maximal or Enterprise. Edge node: Maximal | Each its own; the edge node keeps only the link's queue and copies | [A local server with an edge node](#a-local-server-with-an-edge-node) |
| An all-in-one node | A public server, with its own users, apps and data, that is also the edge node of one local node (a desktop or office node), so no second cloud instance is needed | [`conf/all-in-one/`](../runtime/conf/all-in-one/README.md) | Server: Maximal. Local: Maximal or Enterprise | Each its own; the server also keeps the local node's queue and copies | [An all-in-one node](#an-all-in-one-node) |
| Several local nodes on one edge node | Branch offices, or the separate organizations of one group, each with its own data and domains behind one edge node | [`conf/multi-domain/`](../runtime/conf/multi-domain/README.md) | Local: Maximal or Enterprise. Edge node: Maximal | Each local node its own; the edge node keeps each one's queue and copies | [Several local nodes on one edge node](#several-local-nodes-on-one-edge-node) |
| A local cluster with an edge node | More capacity, or a member that can fail, with a public presence and no load balancer of your own: the edge node pools and balances the members | [`conf/local-cluster/`](../runtime/conf/local-cluster/README.md) (`MoquiPooledConf.xml`) | Members: Enterprise (`--enterprise`). Edge node: Maximal | One external Postgres for all members; the edge node keeps the pairing's queue and copies | [A local cluster with an edge node](#a-local-cluster-with-an-edge-node) |
| A local node with a standby | A second machine, started by hand or by your own automation when the first one dies, that takes over at the edge node | [`conf/local-failover/`](../runtime/conf/local-failover/README.md) | Both: Maximal or Enterprise. Edge node: Maximal | The same external database, a promoted replica, or the last backup restored | [A local node with a standby](#a-local-node-with-a-standby) |
| An edge cluster | An edge node that can fail, or more capacity at the edge: several edge nodes on one database, each local node linked to every one | [`conf/edge-cluster/`](../runtime/conf/edge-cluster/README.md) | Edge members: Maximal with an external database, or Enterprise. Local: Maximal or Enterprise | One external Postgres for the edge members; each local node its own | [An edge cluster](#an-edge-cluster) |
| A front node before a local cluster | Load balancing and web protection for a local cluster, with none of an edge node's comms | [`conf/front/`](../runtime/conf/front/README.md) | Front: Maximal. Members: Enterprise (`--enterprise`) | The front its own (pairings, names, certificates); one external Postgres for the members | [A front node](#a-front-node) |
| Full stack | A higher-volume shop or other public site on mr-pass: a front node, an edge cluster serving the sites and comms, a local cluster with the data and the PASS authority | [`conf/full-stack/`](../runtime/conf/full-stack/README.md) | Front: Maximal. Edge members: Maximal with an external database, or Enterprise. Local members: Enterprise | The front its own; one external Postgres for the edge members, another for the local members | [Full stack](#full-stack) |
| The desktop app | A node on a person's own computer, in a window with a tray, paired with an edge or all-in-one node | In the app; its edge or all-in-one node as above | Maximal, in the app | Embedded Postgres in the app data directory | [moqui-desktop](../crates/moqui-desktop/README.md) |

The conf is the runtime conf each node runs, under `runtime/`. A topology's directory has a conf for each kind of node,
whose comments say what each setting does, and a README with its diagram, the `.env` names each node needs and the
commands ([runtime/conf](../runtime/conf/README.md)). The sections below keep what each topology is, its steps and
what is not built ([Edge-Node2 §3](../plans/archive/Edge-Node2.md#3-topologies)).

## Production checklist

- **Package**: Maximal for embedded Postgres, or Enterprise for an external database. Debug, and the default `--release`
  build of Maximal, carry the dev tools (the file watcher, Dev AIDE): they open only on a dev instance, and the server
  warns at start when it finds them on a production one. A production image leaves them out: `./moq build --enterprise`,
  or Maximal without them (`cargo build --profile release --no-default-features -F maximal -p moqui`, with `cargo
  build --release -p moqui-ml-helper` for the built-in engine's helper beside it)
  ([Packaging](Build-Test.md#packages), SEC-OUT-14). `podman/build.sh` builds the default `--release`, with the dev
  tools: for a production image build Maximal without them first, as above, and then run `podman/build.sh --nobuild`,
  which packs `target/release/moqui` as it is (SEC-OUT-90).
- **Purpose**: `instance@purpose` is `production` everywhere except in the dev conf. An archive's `MoquiConf.xml` is
  the production conf.
- **Seal**: the server starts sealed and opens its listeners only once unsealed: `moqui operator init` with `tpm` (or
  `passphrase`, `shamir`), the recovery shares with their holders, the recovery bundle with the offline backups
  ([sealed start](#sealed-start)). The `dev` seal is refused on a production instance.
- **Secrets**: none in `runtime/.env`. The server makes its secrets into `seal.json` and the `SecretValue` table, and
  an operator puts the others with `moqui operator secret put` ([where secrets live](#where-secrets-live)). Without
  the recovery bundle (`seal.json`) the encrypted fields cannot be read.
- **Data**: no demo data, so no `john.doe` with password `moqui` ([first start](#data-and-the-first-start)).
- **Passwords and sign-in codes**: a new password is refused when it is common or breached, or has a name of the person,
  the server or the organization in it. Put your own words (products, sites, projects) in
  `user-facade/password@refuse-words`. `user-facade/login@phone-codes` `false` takes no codes by text message, and
  `user-facade/login@email-codes` `false` none by email
  ([passwords and sign-in codes](#passwords-and-sign-in-codes)).
- **HTTPS**: a certificate in `runtime/cert`, or a proxy in front with `webapp-list/webapp[webroot]@trusted-proxies` set
  ([HTTPS](#https-ports-and-proxies)). Until one is there HTTPS serves a self-signed certificate, which the System
  home lists under Needs attention ([certificates](#certificates)).
- **Ports**: a server opens HTTPS (8443) and SSH (2222) on every address and nothing else; open those two, or only
  HTTPS with SSH firewalled to the administrators' addresses (or `ssh-server@enabled` false, or `ssh-server@access`
  `key`). Plain HTTP (8080) is off; turn it on only behind a proxy that speaks plain HTTP to the server, with
  `webapp-list/webapp[webroot]@trusted-proxies` set, and firewall it to the proxy.
  `webapp-list/webapp[webroot]@http-bind` sets the address of both HTTP and HTTPS, so `127.0.0.1` suits only a
  server behind a proxy on the same machine. The cluster listener (8444) opens only while another cluster member is
  live in the database (`cluster-member@listen="auto"`), on every address; firewall it to the members, or set
  `cluster-member@listen="off"` on a server that is never one ([ports](#ports)).
- **Backups**: run the embedded database's backup job, or back up the external database
  ([backups](#backups)).
- **Disk and memory**: the thresholds at which the System home warns are `resource-watch`'s; copy the disk, memory
  and CPU alert rules so someone is told ([resource watch](#resource-watch)).
- **Listeners**: plain HTTP, the dedicated gRPC port, inbound SMTP, XMPP, SIP, call media, TURN, A2A, MCP and the LLM
  gateway are off by default; SSH is on, with `access="open"`. Turn on only the ones that are used, and SSH off where
  no one uses it ([optional services](#optional-services)).
- **Malware scan**: off until `resource-facade/malware-scan@address` names a clamd you run. Turn it on where files come from
  people outside, by public shares, PASS or mail ([malware scan](#malware-scan)).
- **Response headers**: over https the server sends `Strict-Transport-Security` with `includeSubDomains`, so a browser that has
  seen it uses only https for every host below this one, for a year: where one of them has http alone, set the header without
  it first. The `Content-Security-Policy` takes scripts from this server only: add the host of a script your own pages load
  from elsewhere (a tag manager, a chat widget) to `script-src`. Both are `response-header` elements of the webroot webapp,
  `screen-secure` and `screen-render`.
- **CORS**: leave `webapp-list/webapp[webroot]@allow-origins` empty. The dev conf names `localhost,127.0.0.1` (this machine on any port);
  `*` is never sent with credentials.
- **Lock-down**: the full list is in [Attack-Surface.md, Heavy lock-down](security/Attack-Surface.md#heavy-lock-down).

---

## Runtime directory and conf

The runtime directory holds everything that varies per instance: components, conf, certificates, the database, logs
and secrets ([runtime/README.md](../runtime/README.md)). The binary takes the first of:

1. `MOQUI_RUNTIME`;
2. `runtime` in the working directory, when it has a `components/base/` directory;
3. the working directory itself, when it has a `components/base/` directory: an unpacked archive, or `/opt/moqui`,
   started in its own directory (`cd /opt/moqui && ./moqui`; the systemd unit and the container set that directory);
4. a new `runtime` in the working directory.

The runtime is never found from where the binary is, so one binary runs several instances, each started in its own
directory. Run a command such as `moqui load` from the instance's directory, or with `MOQUI_RUNTIME`; from anywhere
else it finds no runtime and makes a new one there. A runtime reads the files built into the binary that it does not
have (the framework, tools, webroot and conf files, and with a production build every component; below), so a lone
binary starts in an empty directory.

### Built-in runtime files

The binary carries a copy of part of the runtime (`crates/moqui-embedded`), at one of three levels chosen when it is
built (`./moq build --embed <level>`, [Embedded runtime and programs](Build-Test.md#embedded-runtime-and-programs)):

| Level | What is built in |
| --- | --- |
| `framework` (the default) | The framework and tools components less their `test/` and `hemp/`, a webroot stub listed in `crates/moqui-embedded/webroot-files.txt` (the REST, login, error and html `/apps` screens, the html render mode's style sheet and scripts with Tom Select and SortableJS; no fonts, icons, `/qapps` or web client libraries), and the runtime's `conf/` with every example and starter conf |
| `production` | The framework level with the whole webroot (the web client) and every other component of the base and add-on sets, each less its top-level `test/`, `plan/` and `plans/`, and the framework and tools components' `hemp/`: the file set of `./moq archive` |
| `all` | The production level with each component's `test/`, `plan/` and `plans/`, and the dev and test sets: `./moq archive --with-tests --with-dev` |

A component's `hemp/` is its requirements and designs ([Dev AIDE](tools/Dev-AIDE.md#the-menu)). It documents what the
component does, and applications may read it, so every `./moq archive`, the production binary and the desktop app carry
it. No page or route serves its files; Dev AIDE, which shows them, loads on a dev instance only.

Neither the binary nor `./moq archive` takes the names `crates/moqui-embedded/archive-excludes.txt` lists (`.git`, a
component crate's `target/`, `__pycache__`, editor backups); the binary also leaves out dot files. It uses the copy
three ways:

- **Files read in place.** Each built-in file that is not on disk is read from the binary, in any runtime; a file on
  disk is used in its place. The framework component is the one `MOQUI_FRAMEWORK` names, tools and webroot are in
  `components/base`, the other components in their sets under `components/`, and the confs in `conf/`, so `--conf
  conf/MoquiProductionConf.xml` and the topology confs work with the binary alone. Without a runtime the server and
  `moqui load` make only its directories (`components/base/framework`, `tools`, `webroot`, a directory for each other
  built-in component, and the database and log directories when they are used). At the framework level, with a
  placeholder page at `/` in place of the web client and the built-in sets' manifest `components/components.xml`, it
  boots, loads the seed data, answers `/rest` (with the tools `moqui` API), `/Login`, `/status` and the html `/apps`
  (System, Tools, Dashboards), and runs `moqui tui`; links to fonts, icons and the web client are broken until the
  full webroot is installed. At the production level it is the whole instance ([Deploy a single
  binary](#deploy-a-single-binary)). Every built-in component loads, as one on disk would. A file written to a
  built-in location (an edit in System, a component put in `components/addon`) lands on disk and is used from then on.
- **Startup comparison.** After the factory boots, the server and `moqui load` compare the components on disk with the
  copies and log `N framework, tools and webroot files are not on disk and are read from this binary` when there are
  some, and `N … files differ from the ones built into this binary`, then one line per file: changed (with the first
  line that differs) or added on disk (the framework level's webroot copy is a subset). For the framework, tools and
  webroot these are warnings, since a changed file may no longer fit the binary's code; for the other components
  (production and all) they are information, and a component on disk in a built-in set that the binary does not have
  is one line. A file the binary has compiled in (`template/XmlActions.js` and three others) is marked as ignored,
  since its disk copy is never read. `moqui embedded diff [<set>/<path>]` prints the diffs (`conf/<path>` and
  `components/<set>/<component>/<path>` too), `moqui embedded list` the built-in files and `moqui embedded info` the
  level, sets and programs.
- **Extract.** `moqui embedded extract` writes each built-in file that is not on disk into the runtime `moqui` uses,
  and `moqui embedded extract <dir>` into another; files already there are never replaced. Then the runtime reads
  none from the binary, and its files can be edited or put in git.

**Programs.** Postgres (the `embedded-postgres` feature of the Lite and Maximal packages), OpenSearch (`--embed-opensearch`)
and Chromium (`--embed-chromium`) can be built in as their archives. Each is unpacked into the install directory,
`<MOQUI_INSTALL>/<program>/<version>` (default `install/` in the runtime, which `./moq archive` leaves out), the first
time it is needed, and runs as its own process; unlike the runtime files they are then ordinary files on disk, so
this is packaging and delivery only. `moqui embedded unpack [postgres|opensearch|chromium|all]` unpacks them ahead of
the first start (a container image). OpenSearch starts when the search backend is `opensearch`, the cluster is local
and not running, and `runtime/opensearch` has no install of its own; its config (seeded from the install on the first
start), data and logs stay in `runtime/opensearch`. That OpenSearch is the `opensearch-min` distribution, without the
security plugin: it listens on loopback with no sign-in, so any local user or process of the host reads, rewrites and
deletes every search index on port 9200, past the server's own authorization. On a host shared with other users keep
the default Postgres search backend, or run an OpenSearch with the security plugin of your own and give the server its
credentials (`search-facade/cluster@user` and `@password`, from `.env`). Chromium is used for PDF and the browser tests after
`screen-facade/pdf@chromium-path` and `runtime/chromium`, before an installed one.

**Checksums.** `moqui embedded checksum` prints the SHA-256 of each part built in, in `sha256sum` format: `runtime`
(the packed runtime files as built), and `postgres`, `opensearch` and `chromium` (each the `sha256sum` of the archive
file the build embedded); `--env` prints them as `MOQUI_EMBEDDED_SHA256_<PART>=<hex>`. Before it starts, the server
and `moqui load` check the parts named in the file `moqui_embedded_checksums` names (a property, environment
variable or `.env` entry; it must be there), else in `<runtime>/embedded.sha256` when that is there, and in the
`MOQUI_EMBEDDED_SHA256_*` variables, which take the place of the file's lines. A part that differs, or one named that
the binary does not have, is logged as an error with both checksums, and the start is refused. Lines for other files
(the `.gz` that `./moq archive --binary` writes) are skipped, so the same file serves `sha256sum -c
--ignore-missing`. With none given nothing is checked.

Keep the runtime path short. The embedded Postgres socket, `<runtime>/db/embedded/.s.PGSQL.5432`, must be under 108
bytes, or the start fails with "postgres socket path is N bytes".

The conf is merged in this order:

1. `components/base/framework/conf/MoquiDefaultConf.xml`;
2. each component's `MoquiConf.xml`, in component order;
3. the runtime conf, on top.

Of an element that a conf has one of, a file's first is read: a second `screen-facade`, `webapp-list` or `session-config` in
the same place of the same file does nothing, with all that is in it. The start logs a warning with the file and the line of
each. An element with a key (a `webapp`, a `screen`, a `tool-factory`) and a component's own settings element may be there
more than once; each is merged.

The runtime conf is the first of these that is found:

1. the file `MOQUI_CONF` names, relative to the runtime directory or absolute (`./moq run -c FILE` and `moqui --conf
   FILE` set it);
2. `<runtime>/MoquiConf.xml`;
3. `<runtime>/conf/MoquiDevConf.xml`.

`./moq run` uses the dev conf where there is no `<runtime>/MoquiConf.xml`, and `./moq run-production` uses `conf/MoquiProductionConf.xml`. The confs of the other
topologies are in a directory each under `conf/`, as `-c conf/edge/MoquiEdgeConf.xml`
([Choose a topology](#choose-a-topology)). A running server takes
a changed conf file without a restart where what reads the setting allows it (System › Conf, `systemctl reload moqui`
or SIGHUP, and the file watcher on a dev instance), and lists the rest as waiting for a restart
([Component-Deploy](tools/Component-Deploy.md)). Conf merges add components but never remove one. To leave a component out, keep it out of `runtime/components/addon`. The example dev
component is the exception: `example_disabled=true` leaves it out. The demo dev component is off until
`demo_disabled=false` or a conf names it ([Public demo server](#public-demo-server)). The commands that only read a
project (`moqui check`, `refs`, `lsp`, `lint`, `types`, `autodoc`) take these two from the environment alone, not from
`runtime/.env`.

### Settings and the environment

Every setting is an attribute of an element of the merged conf, with its default written in `MoquiDefaultConf.xml`
(or, for a component's own settings, the component's `MoquiConf.xml`: basic-comms' `comms`, mr-pass's `pass`). A conf
file sets one by its element: `<ssh-server enabled="false"/>` in the runtime conf. Docs, scripts and System › Conf name a
setting by its path, a selector: `ssh-server@port`, `webapp-list/webapp[webroot]@http-port` (a keyed element's key in
brackets).

Any attribute can also be set from the environment, over every conf file, by a name built from the same path:

```sh
moqui_conf__ssh_server__enabled=false                          # ssh-server@enabled
moqui_conf__ssh_server__port=2200                              # ssh-server@port
moqui_conf__webapp_list__webapp__WEBROOT__http_port=8091       # webapp-list/webapp[webroot]@http-port
moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres
```

The name is `moqui_conf__`, then each element from the root with `__` between them, a keyed element's key value after
it (in capitals by convention, so it stands out), and the attribute last. Case does not matter, nor punctuation within
a segment (`http_port`, `HTTP_PORT` and `http-port` are one name). A name is looked up in this order, and the first
that is set wins over every conf file:

1. a `-D name=value` on the command line (`./moq -D` sets it as an environment variable);
2. the process environment;
3. `runtime/.env`.

A default given at the start has the first segment `moqui_conf_default` in place of `moqui_conf`, as a process property or
an environment variable: over the conf files, and under all three. The desktop app gives its listeners such defaults, and
`--https-port N` gives the port of the URLs (`https-port`) one, so that a public port kept in `runtime/.env` holds. `-p N`
sets `http-port` as a `-D` does, over all three: it always has, starts rely on it, and the address a deployment gives its
clients is an https one.

An empty value is not applied, so it cannot clear a setting; to clear one, set the attribute empty in the runtime conf.
A name for an element or attribute the conf does not have adds it, with a warning when its element is in the files
(most often a misspelled name). `moqui conf env [text]` lists every attribute with its name and value (secrets masked)
and where it was set, and System › Conf shows each attribute's name and what set it. The boot logs each name it applied.

`runtime/.env` holds `KEY=value` lines. Blank lines and `#` comments are ignored, a matching pair of quotes is
stripped, and `$` is not expanded. It is read before the conf merge, but cannot select `MOQUI_CONF`. An archive made
with `--no-data` leaves it out, so it is the place for per-host settings that should survive an upgrade. It holds no
secret.

When a secret attribute is still `CHANGEME`, its value is generated where the server keeps its secrets, never in
`runtime/.env` ([where secrets live](#where-secrets-live)): `entity-facade@crypt-pass` into `seal.json` at the first
start, and on first use `webapp-list/webapp[webroot]/session-config@cookie-key`, `ssh-server@host-key`,
`git-server@lfs-token-key`, the pair `cluster-member@tls-cert` and `cluster-member@tls-key` (made together),
`edge@link-key`, `acme@account-key`, `push/web@vapid-key` and the other keys the default conf leaves at `CHANGEME` into
the `SecretValue` table. `mail-delivery/dkim@key` (empty by default) is made there too, the first time a server needs
it. A value the conf files or the process environment give wins over the store. One in `runtime/.env`, which the
server's own user can write, is ignored once the runtime has a seal other than the `dev` seal, with an error logged;
before the seal, and under the `dev` seal (whose own file holds its root key: a dev checkout's, a test run's), it is
still read, with a warning. `moqui test` and `moqui test-client` give their runtimes the `dev` seal whatever their
purpose, so a test server on a production purpose keeps its crypt pass in its scratch runtime's seal, and a test
snapshot (`runtime/save/test-*`) keeps that `seal.json` beside its dump; one with none is made again. A secret is never logged, is masked wherever the conf is shown, and is null to a script's
`ec.factory.getConfValue` and `System.getProperty`.

A conf attribute holds its value as written: `${...}` is not expanded, and a conf that still has a `${` in an
attribute, or a `default-property` element, refuses to start, naming each attribute and the environment name that
sets it. Process properties remain for what is not configuration: the state the server sets as it runs, the switches
of a test run, and the `${}` of a `component.xml` (`example_disabled`).

**Upgrading from properties.** Settings were once `default-property` entries with flat names (`entity_ds_crypt_pass`,
`webapp_http_port`), referenced as `${name}` from attributes. Those names are no longer read, in the environment, in
`runtime/.env` or in a conf file. Move each to its attribute's name (`moqui conf env` lists them); in particular copy
the old secrets to their new names before the first start, or a new one is generated: `entity_ds_crypt_pass` to
`moqui_conf__entity_facade__crypt_pass` (without it encrypted fields can no longer be read: `./moq clean-db` and
`./moq load` for a dev runtime), the session cookie key, `ssh_host_key` (else the SSH host key changes) and the edge link
key (else each local node must pair again).

The gRPC listener's port and address moved to the webroot webapp, beside the HTTP and HTTPS ports, since the OTLP
receiver and the PASS authority share one listener: `pass-authority@grpc-host` and `telemetry/receiver@grpc-bind` are
now `webapp-list/webapp[webroot]@grpc-listen-bind`, and `pass-authority@grpc-port` and `telemetry/receiver@grpc-port`
are `webapp-list/webapp[webroot]@grpc-listen-port` (`moqui_conf__webapp_list__webapp__WEBROOT__grpc_listen_port`). The
boot refuses a conf file or an environment name that still sets an old one, naming its replacement. The listener
ports are separate from the ports of generated URLs: `http-listen-port` and `https-listen-port` are what the server
binds, `http-port` and `https-port` what its URLs say. The options `-p N` and `--https-port N` set both.

**Upgrading a start with `--https-port N`.** The option used to set the listener alone; N is now also the port of the
URLs and of the redirect to https, over an `https-port` in a conf file. When clients use another port (443 behind a proxy
or a port redirect) and only a conf file names it, or nothing does, name it in `runtime/.env`, the environment or a `-D`
(`moqui_conf__webapp_list__webapp__WEBROOT__https_port=443`): those win over the option, so a server whose `.env` names
8443 there and that is started with another port needs the new one there too.

**Upgrading to the listener switches** ([plan](../plans/archive/Runtime-Config.md), §3.2). Each listener has a switch,
`enabled` beside its ports, and its ports are written in `MoquiDefaultConf.xml`: on the webroot webapp
`https-listen-enabled` (8443), on, and `http-listen-enabled` (8080) and `grpc-listen-enabled` (4317), off;
`ssh-server@enabled` (2222), on; and, all off, `smtp-server@enabled` (2525), `xmpp-server@enabled` (5222 and 5223),
`sip-server@enabled` (5060), `media-server@enabled` (10000) and `media-server/turn-server@enabled` (3478). What changed:

- A port alone, or XMPP's domain alone, no longer turns a listener on: set its switch (`moqui_conf__smtp_server__enabled=true`).
- The old ways to turn one off are refused at the boot, naming the switch to set instead: `off` or an empty port for
  HTTP, HTTPS and gRPC, and an empty port for SSH, SMTP and call media. An empty plain port of XMPP, SIP or TURN is
  still that one transport off beside the other.
- `http-listen-port` no longer follows `http-port`: it is 8080 unless set.
- XMPP switched on listens on 5222 and 5223 unless they are written empty (`<xmpp-server port="" tls-port=""/>`, as a
  local node behind an edge node does, whose clients come through the edge node's ports).
- For one release, when the deployment set a port (or XMPP's domain) of a listener whose switch is off, in `.env`, the
  environment, a `-D` or a conf file of its own, and did not set the switch, the boot logs a warning naming the
  setting, where it was set and the switch to set, and that listener's row on System Home says it. Setting the switch
  either way ends it.

**Upgrading to the limits of exports and REST lists.** An xlsx export of a screen has at most
`screen-facade@xlsx-max-cells` cells (2,000,000); a deployment that exports more sets it higher, or exports CSV. A REST
request whose body is a JSON list has at most 1000 elements; a program that sends more splits them over several requests.

**Upgrading to the new defaults** ([plan](../plans/archive/Runtime-Config.md), §3.9). A server opens HTTPS (8443) and SSH
(2222) and nothing else, so a new server is set up by turning on what it needs, in the conf beforehand or while it
runs. What changed from the defaults before:

- **Plain HTTP is off** (`http-listen-enabled` false). Behind a reverse proxy or load balancer that reaches the server
  over plain HTTP, set `moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=true` (with
  `webapp-list/webapp[webroot]@trusted-proxies` naming it); `conf/local-cluster/MoquiLocalConf.xml` does, for its load
  balancer. A health check or monitor that asked `http://...:8080/health` asks `https://...:8443/health` instead
  (`curl -k`: a probe by IP address sends no name and gets the self-signed certificate, beside a certificate of
  its own too). A deployment that set `http-listen-port` without the switch
  is warned at the boot, as above, and so for one release is one that set `trusted-proxies` or `client-ip-header`
  while HTTP is off and its switch was never written: a proxy that spoke plain HTTP to the old default reaches nothing.
- **The dedicated gRPC port is off** (`grpc-listen-enabled` false). The OTLP receiver and the PASS authority answer gRPC
  over HTTP/2 on the HTTPS port; a client of port 4317 names the HTTPS port instead, or set
  `moqui_conf__webapp_list__webapp__WEBROOT__grpc_listen_enabled=true`.
- **SSH is on, on every address** (`ssh-server@enabled` true, `host` `0.0.0.0`, port 2222), with `access="open"`: anyone
  may connect, and one with no key or password gets only the sign-in dialog. Firewall 2222 to who needs it, set
  `ssh-server@access` to `login` or `key`, or `moqui_conf__ssh_server__enabled=false` to keep it off. The dev conf keeps
  a dev instance's on `127.0.0.1`, as do the local node confs behind an edge or front node (their SSH tunnel is served
  in process); the desktop node turns it off. A deployment that wrote `ssh-server@enabled="false"` keeps it off. While
  SSH is open to the network with access `open`, System Home's Needs attention says so, and for one release a boot whose
  SSH the default conf made public logs a warning. SSH password logins and the login dialog's sign-ins and code requests
  count toward web protection's `login` rate limit and `auth-failure` ban by client address, and a banned address is
  refused at SSH's accept, unless `web-protection@enabled` is written `false`; unlike the web's per-client checks these
  do not wait for `trusted-proxies`, and a trusted proxy's address is never limited or banned.
- **A dev instance serves on this machine only**: the dev conf sets `webapp-list/webapp[webroot]@http-bind` to `127.0.0.1`. One that a
  phone, another machine, a container's published port or, on Linux, a container on the same machine reaches, a shared
  dev-aide server among them, sets
  `moqui_conf__webapp_list__webapp__WEBROOT__http_bind=0.0.0.0` or an address of its own; a dev instance kept local is
  not announced by DNS-SD (`client-lan@discovery` `dev`). The load test conf (`MoquiLoadTestConf.xml`) serves on this
  machine only as well, and the same setting opens it to a load from another machine or a container.
- **Generated URLs follow the listeners** while `https-enabled` is false: https on the HTTPS listener's port while plain
  HTTP is off ([listen ports and URL ports](#listen-ports-and-url-ports)).

**The web listeners apply live** ([plan](../plans/archive/Runtime-Config.md), §3.3). The webroot webapp's
`http-listen-enabled`, `http-listen-port`, `http-bind`, `https-listen-enabled`, `https-listen-port`,
`grpc-listen-enabled`, `grpc-listen-port` and `grpc-listen-bind` take effect while the server runs, from System › Conf,
`systemctl reload moqui` (SIGHUP) or a setting a service sets, and Conf › Changes no longer lists them as waiting for a
restart. A listener turned off takes no new connection at once, closes its sockets (`/notws`, `/termws`, the call and
XMPP sockets, event streams, the edge and manager links on it) and gives its requests in flight 5 seconds before their
connections end, or none when it is turned off with "end connections now", which also cuts short a grace already
running; the process stop keeps `web-protection/connections@shutdown-timeout`. A new port or address binds
before the old one closes (on the same port, the old one closes first); one that cannot bind keeps the listener where
it was, and its row on System Home says so, and a Failed one is tried again every 30 seconds; a change that lets a
port go (a listener stopped or bound elsewhere) while another listener fails, before or after it in the same pass, asks
for one more pass at once, and only one, rather than wait for the retry. A web port that cannot bind at the start is a
Failed row there, and
the server starts without it: the HTTP and HTTPS ports are no longer
required by the start's port check (a server started on an address it was given, as `moqui test --serve` is, still
refuses to start without it). An instance that is not a dev one with no
certificate makes a self-signed one when HTTPS is on, at its start or when it is turned on, so HTTPS serves at once, and
serves a certificate added or set up with ACME in its place, without a restart ([certificates](#certificates)); with no
certificate at all HTTPS binds while ACME wants it. The TLS settings are made at the start even with HTTPS off, so it can be turned on later. An edge node takes edge links on HTTPS turned on after the
start only after a restart. The OTLP receiver's switches open and close the gRPC listener as below; the PASS
authority's (`pass-authority@grpc-enabled`) still waits for a restart.

**The services carried on the web listeners apply live** ([plan](../plans/archive/Runtime-Config.md), §3.8). Their routes are
mounted always and each request reads its switch from the running conf, so a change from System › Conf, Services and
ports, `runtime/.env` and SIGHUP, or a setting a service sets, takes effect at the next request, and Conf › Changes does
not list them as waiting for a restart:

| Switch | Routes | Default |
|---|---|---|
| `webapp-list/webapp[webroot]/endpoint[/notws]@enabled` | `/notws`, `/callws` | `true` |
| `webapp-list/webapp[webroot]/endpoint[/termws]@enabled` | `/termws` | `true` |
| `webapp-list/webapp[webroot]/endpoint[/agentws]@enabled` | `/agentws`, `/.well-known/moqui/agent-code` (and the Agent Code services) | `dev`: on a dev instance only |
| `dav-server@enabled` | `/dav`, `/.well-known/caldav`, `/.well-known/carddav` | `true` |
| `git-server@http-enabled` | `/git/` (smart HTTP, Git LFS) | `true` |
| `git-ci@runner-enabled` | `/ci/runner/`, the CI runner REST ([Pipelines](interfaces/Pipelines.md#the-runner-rest)) | `true` |
| `llm-facade/mcp@server-enabled` | `/mcp`, `/mcp/server-card`, `/mcp/setup`, `/.well-known/mcp.json`, `/.well-known/ai-catalog.json` | `false` |
| `llm-facade/a2a@enabled` | `/a2a`, `/.well-known/agent-card.json` | `false` |
| `llm-facade/gateway@enabled` | `/llm/v1` | `false` |
| `channels@webhooks-enabled` | `/channels/{chatBridgeId}/webhook`, `/channels/{chatBridgeId}/media/{token}` | `false` |
| `xmpp-server@websocket-enabled` | `/xmpp-websocket`, while XMPP runs | `false` |
| `telemetry/receiver@enabled` | `/v1/traces`, `/v1/logs`, `/v1/metrics`, `/v1/annotations`, `/v1/recovery`, and the gRPC services | `true` |
| `telemetry/receiver@grpc-enabled` | the OTLP collector services over gRPC, on the HTTPS listener and the gRPC listener's port | `false` |

A switch that is off answers its paths as the server answers a path it does not know (the screens' 404, with no body
read; a gRPC call on the HTTPS listener while no gRPC service is on is an ordinary request to the screens' 404, and one
to the OTLP services on the gRPC listener's port `UNIMPLEMENTED`), whatever the method, so an off service says nothing
of itself. Turned off, its open sockets end at once (`/notws` and `/callws`, `/termws`, `/agentws`, `/xmpp-websocket`), a
request still in progress is dropped (answered 503), and a response that streams (a DAV or git download, an A2A or
gateway event stream) is cut; a switch turned on serves the next request. Work already handed to a worker is not
stopped: an MCP tool call running as its switch turns off keeps running, its client gets 503, and a retry may run it
again. MCP, A2A and the gateway are under `llm-facade@enabled` too, which is read once, as the agent runtime starts. The
gRPC listener's port opens while its own switch and one of its services are on: `telemetry/receiver@grpc-enabled` opens
and closes it when OTLP is the only service on it, and never drops the PASS authority's clients. Services and ports turns
Agent Code's socket on, or on for a dev instance only (`dev`, the choice it offers first on a dev instance). Pages render the notification socket and the browser terminal by the switches as they are when the page
loads. Monitor › Settings may override `telemetry/receiver@enabled` for a while, which the next request reads. The
startup report's integration rows of the webhooks, the MCP server, A2A and the gateway follow their switches, so System
Home says what is on now (the LLM facade's own row says what started). What else a switch turns on stays as it was: an
edge node's link offers the webhooks as it links.

**The SSH server applies live** ([plan](../plans/archive/Runtime-Config.md), §3.4). `ssh-server@enabled`, `port` and `host`
start, stop and bind it again while the server runs, as the web listeners do: its old socket's sessions end 5 seconds
later (at once with "end connections now"), the host key is read again at each bind, and the start or new bind
rewrites this member's cluster row, which carries its address and host key. A port that cannot bind, at the start or
later, is a Failed row on System Home and the server goes on (with `cluster-member@transport="ssh"` the cluster's start
still needs it). Turning SSH off also ends the sessions of the edge node's SSH tunnel and of the cluster's SSH
transport; a conf reload that does so logs which. `access`, the session limits (`max-sessions`,
`max-sessions-per-user`, `max-sessions-per-source`, `max-dialog-sessions`, `max-dialog-sessions-per-source`),
`sftp-max-file`, `git-password-auth`, `git-any-account`, `dav-server@sftp-drives` and the four sub-service flags apply
to the next connection, login or channel, with no new bind. `sftp-root` waits for a restart.

| `ssh-server@access` | Who connects | Methods offered |
|---|---|---|
| `open` (default) | Anyone; a client with no key or password gets only the terminal client's sign-in dialog, within `max-dialog-sessions` | public key, keyboard-interactive, password |
| `login` | An account's password or one of its registered keys | public key, password |
| `key` | A registered key (`UserSshKey`) alone: no password, and no app password, so SFTP by app password is off too | public key |

The cluster's own key logs in under each mode. A change applies to new connections. The sessions still at the sign-in
dialog end when it is no longer offered (the mode leaves `open`, or `tui-enabled` turns false). Signed-in sessions stay:
one signed in by a key goes on as before; one signed in by a password (an app password too) opens no new channel once
the mode no longer takes passwords, and what already runs on its channels (an apps session, a shell, an SFTP transfer)
goes on. An apps, command or host session can be ended on System › Terminal Sessions; an SSH connection itself (SFTP,
git, an exec) ends when its client closes it, after 10 minutes with no traffic, or when SSH is turned off or moved,
5 seconds later or at once with "end connections now". `tui-enabled`, `sftp-enabled`, `git-enabled` and
`shell-enabled` (all `true`) turn the terminal client (`apps`, `agent-apps`, the sign-in dialog), SFTP, git over SSH
and the admin shell off for everyone, each checked when a channel asks for it; the `SSH_*` permissions still decide per
user. `ssh-server@login-dialog` is retired: a conf that sets it is
refused at boot, naming `access` (`true` was `open`, `false` was `login`).

SSH refuses a peer that knows only old algorithms: key exchange by `diffie-hellman-group14` or group exchange, or AES-CTR
with a MAC that is not encrypt-then-MAC. That holds for the clients of this server and for the SFTP servers MR Moqui
calls. OpenSSH from 6.5 (2014) and PuTTY from 0.68 (2017) connect.

**The SMTP listener applies live** ([plan](../plans/archive/Runtime-Config.md), RC8). `smtp-server@enabled` starts and stops it
while the server runs, and a new `listen-port`, `listen-host`, `protocol` (smtp or lmtp) or STARTTLS certificate
(`starttls`, `tls-cert-file` and `tls-key-file`, or the `runtime/cert` one found by `hostname`) binds it again, new port
first. Turned off or moved, it takes no new connection at once and tells its open sessions `421` 5 seconds later (at
once with "end connections now"). The rest of `smtp-server` (`allowed-addresses`, `hostname`, `internet`,
`authserv-id`, the limits and timeouts, `proxy-protocol`, `proxy-addresses`, `plus-separator`, `spam-headers`, `chunking`, `dsn` and the
internet mode's limits and Rspamd URL) applies to the next session; a session keeps the settings it started with. On but
missing what it needs (no `allowed-addresses` outside internet mode, `proxy-protocol` with no proxy named, a `protocol` that is neither, `require-tls` without
`starttls`) it is a Failed row naming it, and a front node never runs it. A STARTTLS certificate that does not load
keeps the bind that runs, whose row says so, and `require-tls` is not in force on a bind that offers no STARTTLS. A new
bind that could take the old one's place only after it closed (the same port) and then failed is not tried again by the
30-second retry, which would close the kept one each time, but by another change or a request from Services and ports;
this holds for SSH and every listener alike. On an edge node, its offer and the next link's Hello say whether it takes
mail as the listener is now, and a link already up is told within a Ping (15 s).

**The XMPP server applies live** ([plan](../plans/archive/Runtime-Config.md), RC8; [XMPP](interfaces/XMPP.md#settings)).
`xmpp-server@enabled` starts and stops it while the server runs. Its `domain`, `rooms-domain`, `upload-domain`,
`port`, `host`, `tls-port` and `tls-host` are what a start of it is made for: a change of any stops it and starts it
again (new ports first), its client ports close at once, and its sessions, over TCP, direct TLS, `/xmpp-websocket` and
an edge node's tunnels, are told `system-shutdown` 5 seconds later (at once with "end connections now"). A new domain
gives its users new addresses (`username@<domain>`), so their apps must be set up again, and behind an edge node the
wizard's Apply must run again. On with no domain it is a Failed row naming it, and setting the domain starts it. A client
port that does not bind is named on the row while the other serves, and the 30-second retry opens it on the same start,
its sessions undisturbed; a source blocked for failed sign-ins stays blocked across a new start. `resume-seconds`,
`fast-token-days`, `turn-enabled`, `routed-rate`, `routed-burst`, `scram-decoy-key` and `upload@url` and `max-bytes`
apply to the next session. `/xmpp-upload/` and `/xmpp-websocket` are always mounted and answer 404 while XMPP is off,
an upload's `OPTIONS` too; `/xmpp-websocket` serves while `websocket-enabled` is true, read on each request (above). A
client port that is not a port is left closed and named, and at the start XMPP is skipped only when every port it sets
is busy. On an edge node the offer names its own XMPP ports (all-in-one) as they run, and the conf tunnel ports skip
the server's own XMPP port by the running conf: a port XMPP newly takes from the tunnels is let go by them later in
the same pass, which then asks for one more pass at once, where XMPP opens it, and a port XMPP lets go as it is turned
off or moved is taken by the tunnels the same way.

**Call media, TURN and the SIP engine apply live** ([plan](../plans/archive/Runtime-Config.md), RC8; [WebRTC](interfaces/WebRTC.md),
[TURN](interfaces/TURN.md), [SIP](interfaces/SIP.md)). `media-server@enabled`, `media-server/turn-server@enabled` and
`sip-server@enabled` start and stop each while the server runs; TURN and the SIP engine need call media, so with it off
each is a Failed row naming it, and the pass that turns call media on starts them too. Call media's and the SIP
engine's engines are one per process, so a change of any of their settings stops the running one before the new one
starts: call media's `port`, `host`, `tcp-port` and `public-address`, and every `sip-server` setting (its ports and
hosts, `tls-ca-file`, `rtp-ports`, `rtp-host`, `public-address`, `domain`, `limits` and `registrar`), which its user
agent takes at its start; `stun-server` is read at each Jingle call's start, with no restart. Turned off or changed,
call media takes no new call at once (its node drains), keeps its
calls for 5 seconds (none with "end connections now" and at the process stop), then lets its ports go, removes its node
and ends its calls as a lost media node's, so their participants see the call end; the SIP engine registers draining
(no new call is routed to it), refuses a call that still comes (503), hangs its calls up 5 seconds later and tells the
voice services each ended, lets its trunks' registrations go when it is turned off or changed while the server runs
(the process stop leaves them to expire), then lets its ports go. Turning call media off while the SIP engine runs is
refused by Services and ports and the operator socket unless confirmed (the dependents confirmation), and "end
connections now" for call media ends the SIP engine's and TURN's at once too, also while their stops drain. TURN's
`port`, `tls-port`, `tls443-host`, `host`, `public-host`, `relay-ports` and `auth-secret` start a new TURN server: beside
the old one when no port of the two collides (a new `port`), the media node registering the new URLs at once; else the
old one stops first, its URLs gone at once and its relays ended 5 seconds later (at once with "end connections now"),
and the new one starts then, so for about those 5 seconds the server gives no TURN URL. `public-host` is compared as
written and looked up as a server starts. Its `allowed-peers`, `max-allocations` and `max-kbps` (and call
media moved to another port, its relay peer) apply to the running server, for new permissions and allocations;
`credential-hours` and `external-urls` are read each time ICE servers are asked for. TURN's listeners, call media's
ICE-TCP port and the SIP engine's listeners each open on their own: one that does not is named on the row and opened
by the 30-second retry, TURN's on the same server, call media's ICE-TCP port on the same media node (its calls go on,
and the legs that join from then on are offered it), and the SIP engine's on the same engine (its calls and trunk
registrations go on; TLS's certificate is read at each try, so one added later opens it, and a TLS port with none has
the retry try it every 30 seconds while SIP is on); at the start each is skipped only when all its ports are busy (call
media when its media port is). `/callws` and the call frames on
`/notws` stay mounted whatever this node's call media does, since a call's media may be on another member: with it
off, a frame for it is answered `noMedia`. On an
edge node the offer and the next link's Hello carry the media node and SIP engine as they run, and a link already up is
told within a Ping (15 s): its local node writes or removes the edge node's media and SIP rows then, and takes TURN's
secret again after a new `auth-secret`.

**The edge node's conf tunnel ports apply live** (RC8). `edge@ssh-tunnel-port`, `edge@xmpp-port` and
`edge@xmpp-tls-port`, with `edge@ssh-tunnel-host` and `edge@xmpp-host`, are the "Edge tunnels" row on System Home and in
Services and ports, which lists the ports that run. Each port is a switch of its own (set to open it, empty to close it)
and binds on its own: opening, closing or moving one leaves the others' connections alone (a port moved onto an
address an old one holds closes that one first), and one closed takes no new connection at once and ends its tunnels 5
seconds later. A port that does not bind is named on the row while the others open, and the 30-second retry opens it
once it can, leaving the others as they are. A port that is not one, a host that is not an address, or a port another
of the three takes already is named on the row and left closed. The offer names the ports that run. The ports of one
pairing each (`EdgePort` rows, System › Edge Clients › Ports) open and close as before, and bind again on
`edge@ssh-tunnel-host`, `edge@smtp-tunnel-host` or `edge@xmpp-host` within seconds of a change of it.

**Listeners switched from a screen** ([plan](../plans/archive/Runtime-Config.md), §3.7). System › Conf › Services and ports,
also a dialog on System Home's Listeners and integrations box, is the first way: it lists each listener with its state,
address, connections and the settings behind it with where each comes from, the services carried on a listener and
their switches (SSH's, and the web listeners' routes above), and the changes people made since the start. A holder of
`LISTENER_CONTROL` turns one on or off there (turning one off asks a reason and offers "End connections now"), moves it,
or sets SSH's access, and turns a carried service on or off (turning one off asks a reason), after "Confirm it is you"
when the last sign-in is older than five minutes. A change a guard refuses (the last way in, plain HTTP in public, what depends on SSH or call media) comes
back as its form with the refusal and the confirmation it needs, and a busy port as its form to choose another. System
Home's Needs attention lists a listener that failed after a change, plain HTTP on a public address with no proxy, and no
way in over the network left by a change while running (a server started with none, such as the desktop node, is not
listed), each linked there. The screen calls the service below.

**Listeners switched from a service** ([plan](../plans/archive/Runtime-Config.md), §3.6). `org.moqui.admin.ListenerServices`
changes the same settings as the conf, `runtime/.env` and SIGHUP, and the listener registry applies them.
`get#Listeners` (the `ADMIN` group) lists each listener with its state, address, connections, what depends on it,
whether the caller's own request came over it, and the settings behind it with where each value comes from: a conf file
and line, `runtime/.env`, the environment, a `-D`, or set while running and not kept; and the last 20 changes people
made on this server since it started (from the services and the operator socket; the audit log keeps them all). `set#Listener` turns one on or off
and can move it (`port`, `host`) or set SSH's `access`; with `service` (a name of the listener's `subServiceList`:
`notws`, `termws`, `agentws`, `dav`, `git-http`, `mcp`, `a2a`, `gateway`, `webhooks`, `xmpp-websocket`, `otlp`,
`otlp-grpc`, and SSH's `tui`, `sftp`, `git`, `shell`) it turns that service on or off in the listener's place: its switch
alone, a reason to turn it off, no port, host, access or `endNow`, audited as `Listener HTTPS's dav changed by ...`;
`serviceValue` picks what turns it on (`true`, or `dev` for Agent Code's socket; `dev` by default on a dev instance). It
needs no lockout confirmation, since no listener changes, but for one case: turning off SSH's `tui` or `shell` while the
other is off and SSH is the only way in clients reach leaves no administrator a way in, and asks for `confirmLockout`. It needs the `ADMIN` group, the sealed `LISTENER_CONTROL`
permission (seeded on `ADMIN_ADV`; apart from `CONF_EDIT`, so an incident responder switches services without editing
the conf) and a sign-in within the last five minutes ("Confirm it is you"). Turning a listener off needs a reason (one
line, at most 500 characters). Only
the settings whose value changes are written: in `runtime/.env`, or with `persist` false as process properties until
the process ends; a setting the OS environment names cannot be kept in `.env`, so this process holds it until a restart
and the answer says so. A port a listener it affects would bind must be free. Unless confirmed, it refuses a change
that leaves no way in over the network: none of HTTPS, HTTP and SSH on at an address clients reach (SSH on loopback is
none, nor is HTTP or HTTPS on loopback unless `trusted-proxies` names a loopback address for a proxy on this machine), so turning off the last one,
or moving it to loopback, is refused (`confirmLockout`); turning plain HTTP on at a public address (`http-bind` empty or
not loopback) while `trusted-proxies` is empty (`confirmPublicHttp`); and turning SSH off while the edge node's SSH
tunnel or the cluster's SSH transport uses it (`confirmDependents`). `http-bind` is HTTP's and HTTPS's both, so moving
one moves the other. `endNow` ends a listener's connections at once instead of after 5 seconds, except those of the
listener the request came over. A change that affects that listener is answered first and applied a second later. A
switch has no timer: a listener turned off stays off until someone turns it on. Each change is logged on
`moqui.monitor.audit` (who, the listener, from, to, the reason, `endNow`, `persist`), and so is each refusal, and the
change as a `config` annotation on the Monitor charts.

**A change on every member of a cluster** ([plan](../plans/archive/Runtime-Config.md), §3.6). `set#Listener` with `allMembers`
is checked on the member it is made on as any change is (the permission, the recent sign-in, the values, the port check,
the guards), and a change refused there goes nowhere. Once it passes it is published on the cluster topic
`listener-change`, over whatever transport the cluster uses, before it is kept and applied there. The message carries
the settings the change writes as selectors and values (switches, ports, addresses, SSH's access, a carried service's
switch: never a secret), the reason, the user, the member's id, the public HTTP and dependents confirmations given,
`persist`, `endNow`, a change id and the time it was made, and is signed with an HMAC under a key derived from the
cluster's shared `cluster-member@tls-key`, so only a holder of the cluster material makes one a member takes. Each other
member takes it only with a good signature, made within the last two minutes by its clock (a minute ahead allowed for
clocks that differ), from a live member of its own cluster by its row (the same session key and certificate
fingerprints, so not another cluster's on the same database), and each change once, in the order they come (at most 64
wait; more are dropped and logged). It applies it as a change of itself: it keeps the settings in its own
`runtime/.env` (or until its restart, where its environment names one), its own registry applies them, and its own
guards apply. A change that would leave a member no way in over the network is refused there always: `confirmLockout`
answered the guard of the member it was made on and does not travel, so locking out every member takes a change on
each. Plain HTTP in public, or a listener off under what depends on it, is refused unless the change carries that
confirmation. A port a member cannot bind is a Failed listener there, which its 30-second retry tries again, not a
refusal. Each member logs and audits the change or its refusal (`Listener SSH changed by alice on member 3f2a… (from
the cluster): ...`, the user being the other member's claim), and what one member does never stops the others. The
answer says the change was published and to how many other members of this cluster it went (`publishedTo`,
`changeId`), not whether they applied it: a member of an older version, which does not know the topic, refuses the
message and keeps its listeners, and one that joins later does not get it. `allMembers` is refused for the cluster
listener, for SSH turned off or moved while the cluster's transport is SSH (either would cut the members off from each
other and from the topic), for an address other than none, every address (`0.0.0.0`, `::`) or loopback (one machine's
address, which every other member would keep and fail to bind, and boot with at its next start), from the operator
socket, which is one server's way back, and on a member with no cluster key to sign with. Services and ports offers it
on a member with other members live (`get#Listeners` answers `clusterMembers`, the others live now: 0 on a lone
server, null only where the cluster never started, as under `moqui test`, or its rows cannot be read): each turn-off,
change and turn-on form, of a listener or of a carried service, has "On every member of the
cluster" with that count, and Turn on is then a small dialog with the check, an optional reason and "Keep it after a
restart" rather than a one-click link; a change a guard refused is asked for every member again when it is confirmed.
A listener's change writes its switch with its port, address or access, so on Change… the check reads "On every member
of the cluster, turned on there too": a member where that listener was off turns it on, with the new values.
The answer's notes say whether it was published. On a server in no cluster it applies there only and says so.

Each member writes what its switched listeners are doing on its `ClusterMember` row with its heartbeat
(`listenerSummary`, from its registry, every `service-facade@scheduled-job-check-time`, 60 seconds; for example `HTTPS
on 8443; SSH on 2222; SMTP failed`, or `none on`), then each carried service its build has whose own switch is not as
the framework ships it, `+name` turned on or `-name` turned off (`HTTPS on 8443; SSH on 2222; -sftp; +mcp`, or
`none on; -dav`; 255 characters at most), and System Home's members table shows it as the Listeners column
(`HTTPS 8443 · SSH 2222 · sftp Off · mcp On`), so a member that missed a change made for all members stands out.
`/agentws` ships `dev`, which reads per instance (on a dev instance, off on any other), so in a cluster of dev and
production members an explicit `true` or `false` is named on one kind of member and not the other, and a turn-on for
every member made from a dev member writes `dev`, which stays off on a production member.

**The ways back** to a server with no way in over the network. First the operator socket, on the server itself, which
needs no listener: `moqui operator listeners` lists them with the services carried on each,
on or off (`service mcp off (off while llm-facade@enabled is off)`, `(not in this build)`), and `moqui operator listener
<name> on|off [--reason TEXT] [--now] [--port N] [--host H] [--access open|login|key] [--no-persist]` switches one as
`set#Listener` does, for root and the socket's group, with no lockout guard (the socket is itself a way back) and the
public HTTP and dependents confirmations as `--confirm-public-http` and `--confirm-dependents`; turning one off needs
`--reason`, and the audit log names the socket's peer. With `--service S` (`moqui operator listener HTTPS off --service
dav --reason "incident 12"`) it switches a service carried on the listener instead, its switch alone, with no `--port`,
`--host`, `--access` or `--now`; `--service-value V` picks what turns it on (`dev` for `agentws`). A change for every
member of the cluster is made from a signed-in session, never from the socket. Then the files: a listener turned off
from a service with `persist` keeps `enabled=false` in `runtime/.env`, which outranks the conf files, so edit or remove
its line there (`moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled`, `moqui_conf__ssh_server__enabled`)
and run `systemctl reload moqui` (SIGHUP), or restart; editing the conf alone does not bring it back. A change kept as
a process property (`persist` false, or a switch the OS environment names) outranks `.env` and the conf files in a
reload too, so only the operator socket or a restart undoes it. The refusal of a lockout says which applies.

The settings most deployments set or should know. Their defaults are in `MoquiDefaultConf.xml`.

| Setting | Default | What it does |
|---|---|---|
| `instance@purpose` | `production` (`dev` in the dev conf) | `production`, `dev` or `test`. Only `dev` loads the dev components (Dev AIDE, the example component); the Desktop app's tray item Developer tools sets it for its node. A start on a database made with another purpose finds their seed data missing (the first record of each one's first seed file): a `dev` start loads their seed, seed-initial and install data then; any other start only names them, for System › Components › Load Data |
| `entity-facade@sync-account-identity` | `false` | Whether an entity sync may change who an account here is (its username, email address, external id, end date, disabled flag and the rest), for a replica that follows its source's accounts: whoever controls the source then decides who signs in here. Off, an account here keeps its own (the log names it) and the rest of the sync is stored; a new account is taken either way, and a password never is. Turned on later, it does not send again what changed before: turn it on before the first sync, or clear the sync's `lastSuccessfulSyncTime` |
| `instance@default-locale`, `instance@default-time-zone`, `entity-facade@database-time-zone` | `en_US`, `UTC`, `UTC` | The system's defaults, set only here (System › Configuration; a restart applies them): the locale of a person who has chosen none and whose browser names none, and of a job, phone prompt or other work with no person; the zone of a person who has chosen none, and of the server's own work, ServiceJob crons included (never the machine's zone). Times are stored in the database zone |
| `webapp-list/webapp[webroot]@http-host` | empty: the request's host | The host in generated URLs |
| `webapp-list/webapp[webroot]@http-bind` | empty: every address (`127.0.0.1` in the dev conf) | The address the HTTP and HTTPS listeners bind; `127.0.0.1` keeps them on the machine, `0.0.0.0` opens them over a conf that does |
| `webapp-list/webapp[webroot]@http-port` | empty: 8080 | The HTTP port in generated URLs |
| `webapp-list/webapp[webroot]@http-listen-enabled`, `webapp-list/webapp[webroot]@http-listen-port` | `false`, `8080` | The HTTP listener: on while the switch is true, on its port, which no longer follows `http-port`; turn it on behind a proxy that speaks plain HTTP. A numeric `-p` sets the port and `http-port` and turns it on; `-p off` turns it off |
| `webapp-list/webapp[webroot]@https-listen-enabled`, `webapp-list/webapp[webroot]@https-listen-port` | `true`, `8443` | The HTTPS listener (`--https-port N` sets the port, gives `https-port` a default and turns it on, `--https-port off` turns it off) |
| `webapp-list/webapp[webroot]@https-port` | empty: 443 | The HTTPS port in generated URLs and redirects |
| `webapp-list/webapp[webroot]@https-enabled` | `false` | `true` makes generated URLs https |
| `webapp-list/webapp[webroot]@grpc-listen-enabled`, `webapp-list/webapp[webroot]@grpc-listen-port` | `false`, `4317` | The dedicated gRPC listener for the OTLP receiver and the PASS authority, opened while the switch is true and one of them is on; gRPC over HTTP/2 on the HTTPS listener works either way. The port was `pass-authority@grpc-port` and `telemetry/receiver@grpc-port` |
| `webapp-list/webapp[webroot]@grpc-listen-bind` | empty: `http-bind`'s | The address the gRPC listener binds. Was `pass-authority@grpc-host` and `telemetry/receiver@grpc-bind` |
| `webapp-list/webapp[webroot]@allow-origins` | empty (`localhost,127.0.0.1` in the dev conf) | Other origins allowed for CORS; `*` allows any origin without credentials |
| `webapp-list/webapp[webroot]@trusted-proxies` | empty | Address ranges of the proxies in front ([proxies](#behind-a-proxy-or-load-balancer)) |
| `webapp-list/webapp[webroot]@client-ip-header` | empty | The header those proxies put the client address in |
| `webapp-list/webapp[webroot]@status-ips` | `127.0.0.1` | Addresses, besides loopback, that `/health`, `/metrics` and `/status` answer; a pattern such as `10.0.0.*` too. Monitors only: never the address of a proxy or a container bridge, which all of its clients come from |
| `webapp-list/webapp[webroot]@static-types-append` | empty | More types of file (`csv,zip`) served from beside a screen than those a page loads; any other type there is a 404 ([Attack-Surface-Routes](security/Attack-Surface-Routes.md#static-files-under-a-screen)) |
| `webapp-list/webapp[webroot]@leave-notice` | `false` | `true` asks before a link in the browser client goes to another site, naming its host |
| `webapp-list/webapp[webroot]@show-version` | `true` | `false` takes the version of MR Moqui out of the account menu and of what the browser and desktop clients are given |
| `webapp-list/webapp[webroot]@csp-append` | empty | Directives added to every Content-Security-Policy, such as `report-uri https://reports.example.com/csp`, where browsers then report what the policy refused, each report with the page's address |
| `client-pages@oldest-client` | empty | The oldest version of the mobile and desktop apps this server takes, such as `0.2.0`; empty takes every one. An older app is refused on every request but its sign-out (426), shows that it must be updated, and keeps its data, drafts and unsent work until it is ([Desktop-Client](ui/Desktop-Client.md#an-app-too-old-for-the-server)). It goes by the version the app says of itself, so it is no access check: a changed app can say another. Set it once everyone who uses the server can get the newer version |
| `client-lan@enabled` | `true` | The apps' LAN path: on the HTTPS listener a client offering the ALPN `moqui-lan/1` gets the certificate of `edge@link-key`, whose pin and the local addresses `/qapps/clientConfig` gives a signed-in app, so the desktop and mobile apps reach this server on the LAN when its name cannot be reached ([Desktop-Client](ui/Desktop-Client.md#reaching-the-server-on-the-lan)); `false` keeps them on the name. Any client that offers this ALPN gets the certificate, before it signs in, and the certificate names the product and stays the same as long as the key does: set `false` on a server that no app reaches on a local network, such as one on the internet alone. Read when HTTPS starts |
| `client-lan@discovery` | `dev` | The DNS-SD responder for `_moqui._tcp` (this server's name and its link key's fingerprint): `dev` on a dev instance whose web listeners other machines reach (`http-bind` not loopback), `true` on for any purpose, `false` off; any other value, empty included, is off with an error in the log. The apps also try the addresses they remember and those announced or entered, which need no multicast. Read when HTTPS starts |
| `client-lan@addresses` | empty | Local addresses the client config announces to the apps (a request signed in by a device key): host or host:port (the HTTPS listen port when none), comma or space separated, for a routed site network or a name on its DNS. The host's own interface addresses follow (loopback, link-local and container or VM bridges left out) only when this is set or `client-lan@discovery` is on; with neither, none is announced. The nodes behind one name may present different `edge@link-key`s (the client config lists every member's pin) or share one |
| `service-facade@scheduled-job-check-time` | `60` | Seconds between job checks; `0` runs no scheduled jobs. A job whose scheduled time comes while it still runs starts once more at the first check after it ends |
| `terminal@command-line`, `terminal@host-sessions` | `dev` | The browser terminal's `moqui>` command line, and programs on the server's operating system: `dev` on a dev instance, `true` on for any purpose, `false` off; any other value, empty included, is off with an error in the log ([Terminal](ui/Terminal.md#conf)) |
| `terminal@remote` | `false` | `true` lets those be reached from other machines, over HTTPS with a recent sign-in; `moqui_conf__terminal__remote=true` in `runtime/.env` is the lightest way ([Terminal](ui/Terminal.md#who-may-open-what-and-from-where)) |
| `terminal@recording`, `recording-days`, `recording-max-mb` | `offer`, `30`, `256` | Recording what a session shows: offered to its owner, `always` on every host session, or `off`; kept 30 days, each stopping at 256 MB ([Terminal](ui/Terminal.md#recording)) |
| `terminal@run-as`, `terminal@run-as-sudo`, `terminal@run-as-exec` | `server`, `sudo`, empty | Host sessions as the server's OS user, or with `person` as each user's own OS account through sudo, on Linux, once the server is set up for it; `run-as-exec` is the binary sudo runs as root, empty for the server's own, which only root may be able to change (below; [Terminal](ui/Terminal.md#os-accounts)) |
| `terminal@token-key` | generated | The key of a host session's `MOQUI_TERMINAL_TOKEN`, generated and kept with the other secrets ([Terminal](ui/Terminal.md#driving-a-session)) |
| `screen-facade@xlsx-max-cells` | `2000000` | The cells an xlsx export of a screen may have in all its sheets, each 100 bytes of a text counted as one more; past it the export fails with an error that says so; 0 is no limit but the format's rows ([Screen-Output](ui/Screen-Output.md#rows)) |
| `screen-facade/pdf@chromium-path` | empty | The Chromium for PDF and the browser tests; empty looks in `runtime/chromium`, then for an installed Chromium, Google Chrome or Microsoft Edge (the PATH and the OS's install locations) |
| `load-runner@targets`, `load-runner@max-runs`, `load-runner@max-users` | empty, `1`, `1000` | Load runs from Tools: the URL prefixes a run may reach besides this server and loopback (any URL on a dev instance; plain http to another machine only when listed), the loads at once, and the users a run |
| `maps@external-requests`, `maps@import-max-bytes`, `maps@max-features` | `true`, `536870912` (512 MiB), `5000` | Maps ([plan](../plans/archive/Maps.md#42-metadata-and-effective-settings)): `false` stops the server's outside map requests (a geocoder, a Geo data download) and its handing a browser a profile with outside URLs; the largest Geo data download or file and what it may unzip to; the most features one overlay or viewport query returns (`0`: record layers off) |
| `location@max-share-hours`, `location@trail-max-days`, `location@min-interval-seconds`, `location@approximate-interval-seconds`, `location@max-active-shares`, `location@max-audience`, `location@link-max-views-per-minute`, `location@link-max-failed-tries`, `location@allow-ongoing`, `location@ongoing-reminder-days` | `24`, `30`, `5`, `60`, `20`, `50`, `30`, `10`, `false`, `30` | Shared live location ([Maps, Live location](tools/Maps.md#live-location)): the longest a share runs from its start or last extension; the longest a kept trail stays after its share ends; the shortest time between two positions a share takes (a sooner one is answered 429), and an approximate share's; the most shares a person has on at once; the most people, contacts and links a share has; the most reads a minute of a guest link's page; the wrong secrets after which a guest link is refused; whether a share may run until its owner stops it (its end moved forward within max-share-hours); how often, in days, the owner of an ongoing share is reminded of it |
| `ssh-server@enabled`, `ssh-server@port`, `ssh-server@host` | `true`, `2222`, `0.0.0.0` (`127.0.0.1` in the dev conf) | The SSH server (SFTP, git, the apps in a terminal), on while its switch is true; applies while the server runs |
| `ssh-server@access` | `open` | Who may connect over SSH: `open` (anyone, to the sign-in dialog), `login` (a password or a key), `key` (a registered key alone); applies to new connections |
| `ssh-server@tui-enabled`, `ssh-server@sftp-enabled`, `ssh-server@git-enabled`, `ssh-server@shell-enabled` | `true` | The SSH server's terminal client, SFTP, git and admin shell, each off for everyone when false; applies to the next channel |
| `smtp-server@enabled`, `smtp-server@listen-port`, `smtp-server@listen-host` | `false`, `2525`, `127.0.0.1` | The SMTP listener for hosted and shared mail accounts ([Mail-Inbound](interfaces/Mail-Inbound.md)), on while its switch is true; applies while the server runs |
| `media-server@enabled`, `media-server@port`, `media-server@host`, `media-server@public-address` | `false`, `10000`, `127.0.0.1`, empty | Call media ([WebRTC](interfaces/WebRTC.md)), on while its switch is true; the public address is what browsers are told, for a server behind 1:1 NAT; applies while the server runs (a change starts it again, ending its calls) |
| `calls@ring-seconds` | `45` | How long a call rings before it is missed |
| `board@max-document-bytes`, `board@max-update-bytes` | 20 MB, 1 MB | Boards (wiki and meeting whiteboards): the largest scene a board holds, and the largest single co-editing update a client sends |
| `board@max-total-image-bytes` | `209715200` | Maximum total board image bytes (200 MiB). Saving a board prunes unused images after a grace period |
| `webapp-list/webapp[webroot]@socket-updates-per-minute` | `1200` | Collaboration document updates per socket per minute |
| `webapp-list/webapp[webroot]@socket-awareness-per-minute` | `600` | Collaboration awareness messages per socket per minute |
| `board@max-images`, `board@max-image-bytes` | `200`, 10 MB | The images one board may hold, and the largest one |
| `calls@guest-joins-per-minute` | `20` | The most guests who join by one call link in a minute, whatever their client |
| `chat@server-name`, `chat@to-device-retention-days` | `localhost`, `30` | The server name in the Matrix user IDs of browsers' crypto devices (set it before the first device: a change makes every device new), and how long a to-device message waits for a device that does not take it ([Chat keys](interfaces/Chat-Keys.md)) |
| `chat@store-key-secret` | generated | The platform secret each crypto device's browser-store key is derived under (HMAC of user, device and revision), so no table holds the keys. A new value makes every browser's store unreadable: each makes a new device and reads older messages from the key backup ([Chat keys](interfaces/Chat-Keys.md)) |
| `media-server@cascade-enabled` | `false` | Cascading media nodes ([WebRTC](interfaces/WebRTC.md#cascading-media-nodes)): a leg's media goes to the media node of its own socket, which relays to the call's node over both nodes' `media-server@port`; set it on every node |
| `calls/captions@enabled`, `calls/captions@store` | `false`, `false` | Live captions in calls ([WebRTC, Captions](interfaces/WebRTC.md#captions)): off unless `true`; the provider is the model bound to the `transcribe-live` feature, else to `transcribe` (an endpoint model or one on the built-in engine's `local` endpoint); `true` keeps each caption as a `CallTranscript` |
| `calls/captions@chunk-seconds`, `calls/captions@queue`, `calls/captions@workers`, `calls/captions@timeout-seconds`, `calls/captions@language` | `5`, `6`, `2`, `20`, empty | The longest chunk of speech sent, the chunks that wait (past this the oldest is dropped), how many of a call's go at once (all calls on a node together use at most half the service pool), how long one may take, and the language (empty lets the model tell) |
| `media-server/turn-server@enabled`, `media-server/turn-server@port`, `media-server/turn-server@tls-port`, `media-server/turn-server@tls443-host`, `media-server/turn-server@public-host`, `media-server/turn-server@auth-secret`, `media-server/turn-server@external-urls`, ... | `false`, `3478`, empty (5349 by convention), empty; the secret generated | The embedded TURN server, on while its switch is true and call media runs (an empty port leaves that transport closed), or coturn instead ([TURN](interfaces/TURN.md)); applies while the server runs |
| `calls/recording@enabled`, `calls/recording@ack-required`, `calls/recording@policy-revision` | `false`, `false`, `1` | Call recording by a call's host, with a notice to every leg, and whether each leg must acknowledge it ([Call recording](interfaces/Call-Recording.md)) |
| `calls/recording@retention-days` | `90` | Recordings are deleted this long after they start; `0` keeps them |
| `calls/transcript@ack-required`, `calls/transcript@prompt-audio`, `calls/transcript@prompt-text` | `false`, empty, empty | A transcript the hosts keep of a call ([Call recording, Transcripts](interfaces/Call-Recording.md#transcripts)): whether each leg must acknowledge its notice (nothing is kept until every current leg has; a phone presses 1), and what a phone hears after the transcript tone |
| `calls/assist@prompt-audio`, `calls/assist@prompt-text` | empty, "Assist is listening: the hosts, and the members they choose, can ask it by name" | What a phone leg hears after the Assist tones when Assist starts listening in its call, or when it joins while Assist listens ([Call recording, The notice and consent](interfaces/Call-Recording.md#the-notice-and-consent)); empty both: the tones alone |
| `calls/assist@follow-seconds` | 20 | Where a host lets Assist talk in a call: how long after the last word it goes on listening to who called it by name ([Assist](ai/Assist.md#talking-in-a-call)) |
| `calls/transcript@max-file-mb`, `calls/transcript@workers`, `calls/transcript@file-job-days` | `256`, `1`, `7` | The most of a file or recording segment speech to text reads into memory at once (a larger WAV or Ogg Opus goes through the media helper, cut to fit, else is refused); the recordings transcribed at once, and as many files; and how long a file's transcript, made and not saved, is kept for its requester |
| `llm-facade/constitution@compact-below-tokens` | `49152` | A model whose context window is under this gets the Constitution's rule titles in its prompt and reads a rule with the `rule` tool ([Constitution](ai/Constitution.md#agent-runs)); `0` always writes the whole text |
| `llm-facade/limits@max-steps`, `llm-facade/limits@user-max-steps`, `llm-facade/limits@max-run-seconds`, `llm-facade/limits@user-daily-tokens`, `llm-facade/limits@user-daily-cost` | `100`, `400`, `1800`, `10000000`, `20` | An agent run's turns (its steps, and a standard model's tool calls) when its agent sets none; the most a user's Turns allowed may give their drawer and terminal runs (0 none); a run's working seconds; a user's tokens a day and their calls' cost a day at the models' prices, when no `LlmQuota` row applies (0 none). A drawer or terminal run at a limit asks whether to go on ([Assist, Turns and the window](ai/Assist.md#turns-and-the-window)) |
| `llm-facade/limits@worker-answer-remind-hours`, `llm-facade/limits@worker-answer-days` | `24`, `7` | When a user is reminded of the answer of a local worker that waits for their decision, and when the time to decide is over and its manager is told only that it is done (0: never) ([Assist, Workers](ai/Assist.md#workers)) |
| `llm-facade/agent-watch@enabled`, `@quiet-seconds`, `@longest-quiet-seconds`, `@hours`, `@max-hours`, `@max-per-user`, `@wakes-per-hour`, `@wakes-per-day`, `@wakes-unattended` | `true`, `5`, `60`, `24`, `168`, `50`, `6`, `24`, `20` | What agents watch for changes ([Assist](ai/Assist.md#watching-for-changes)): how long nothing else may come before a change is told, and at most; how long a watch lasts that says nothing, and at most; how many one user's agents may have; how many turns changes may start in a conversation in an hour, and in a row with no word of its user; and how often in an hour and in a day an agent of another program is woken at one endpoint ([MCP](ai/MCP.md#being-woken)) (`0` never) |
| `llm-facade/retention@private-days` | `7` | A conversation its user made private is deleted this long after its last message, or after it was made private when that is later ([Assist](ai/Assist.md#private-conversations)); `0` keeps it as any other |
| `llm-facade/outside-answers@enabled`, `@sources-service`, `@brief`, `@remote-origin`, `@user-per-minute`, `@user-daily`, `@site-daily`, `@max-concurrent` | `false`, empty, empty, empty, `3`, `20`, `300`, `2` | Questions of people from outside, answered by the model bound to `outside-answer` from the articles a component's service finds ([Outside answers](ai/Outside-Answers.md)). Empty `remote-origin` asks only a model inside your network; a limit of `0` allows nothing |
| `llm-facade/self-audit@days` | `365` | A self audit is deleted this long after it started, its findings and reports with it; `0` keeps them ([Self audit](ai/Self-Audit.md)) |
| `llm-facade/self-audit@issue-url`, `@security-address` | the project's issues, its private list | Where a person files the reports of a self audit; the server sends nothing there |
| `llm-facade/retention@conversation-days`, `llm-facade/retention@run-days` | `365`, `90` | Agent conversations are deleted this long after their last message, and runs with no conversation this long after they ended, with what they wrote (`clean#AgentData`, daily; [Assist](ai/Assist.md#post-archive)); `0` keeps them |
| `calls/recording@queue-frames`, `calls/recording@segment-mb`, `calls/recording@segment-minutes`, `calls/recording@max-mb` | `4096`, `64`, `30`, `2048` | The recorder's queue, when a file is cut into the next segment, and where a recording stops |
| `calls/recording@prompt-audio`, `calls/captions@prompt-audio` | empty | WAV files a phone leg hears after the recording and captions tones ([SIP, Notices](interfaces/SIP.md#notices)) |
| `calls/agent@url`, `calls/agent@token`, `calls/agent@token-file` | empty | The agent bridge of voice agents in calls ([Call-Agent](interfaces/Call-Agent.md)): `local:` for the built-in speech worker (options as a query, `local:?hear=barge`), or an external worker's `ws://` URL and its bearer token (a secret) or a file with it |
| `calls/agent@local-legs` | `1` | The most voice agent legs on the built-in speech worker (`local:`) one node runs at once; a further one is refused `busy` ([Call-Agent](interfaces/Call-Agent.md#the-built-in-worker)) |
| `calls/agent@services` | empty | A comma list of the services an agent user's `moqui.call.agentService` preference may name; empty asks no agent to join a call ([Call-Agent](interfaces/Call-Agent.md)) |
| `calls/agent@event-services` | empty | A comma list of the services an app's agent may name for its events (`join#AgentLeg` `eventService`), besides those of `calls/agent@services`; another is refused ([Call-Agent](interfaces/Call-Agent.md)) |
| `calls/presenter@enabled` | `false` | Whether a call's host may add Assist as a presenter ([Assist, Presenter](ai/Assist.md#presenter-in-a-call)) |
| `calls/presenter@worker-urls`, `calls/presenter@token`, `calls/presenter@token-file` | empty | The browser workers this node dials (`ws://` URLs, comma separated) and their bearer token (a secret) or a file with it; empty starts a child worker on this machine, for development |
| `calls/presenter@server-url`, `calls/presenter@max-sessions` | empty, `2` | The origin the worker's browser opens this server at, also for Assist's [screenshots](ai/Assist.md#screenshots) with the presenter off (empty: this server's own port on `localhost`, HTTPS unless that listener is off; set it behind a proxy that ends TLS); the sessions a child worker runs at once |
| `calls/presenter@act-preview-ms`, `@idle-minutes`, `@max-minutes`, `@no-host-minutes`, `@failure-limit` | `600`, `30`, `240`, `5`, `3` | The pointer's moment before an act; the stops of an idle, long, hostless or failing presenter |
| `calls/presenter@external-allow`, `calls/presenter@external-block` | empty | With external sites on (not built yet), the only domains reachable, and the domains refused |
| `calls/presenter@mcp-hold-minutes` | `5` | An MCP client's hold on a presenter (the `present` tool, [MCP](ai/MCP.md#discovery-and-the-tools)) is let go after this long with no call of it, so the call's queue goes on |
| `sip-server@enabled`, `sip-server@port`, `sip-server@host`, `sip-server@tls-port`, `sip-server@tls-host`, `sip-server@rtp-ports`, `sip-server@rtp-host`, `sip-server@public-address`, `sip-server@tls-ca-file` | `false`, `5060`, `127.0.0.1`, empty (5061 by convention), `sip-server@host`, `20000-20999`, `sip-server@host`, empty, the system bundle | Phone calls over SIP trunks ([SIP](interfaces/SIP.md)), on while its switch is true and only beside call media; an empty port leaves that transport closed; the public address is what trunks are told in Contact and SDP; applies while the server runs (a change starts the engine again, ending its calls) |
| `sip-server@md5-digest` | `true` | Whether phones and trunks that know only the MD5 digest sign in, after SHA-256, which is offered first; false where all of yours know SHA-256 ([SIP, Registrar](interfaces/SIP.md#registrar)) |
| `sip-server@stun-server` | empty | A STUN server (`host` or `host:port`, 3478 by default) that gives a Jingle call's media a server-reflexive candidate behind a NAT ([SIP, Calls by Jingle](interfaces/SIP.md#calls-by-jingle-jmp-not-yet-verified)); none when empty; read at each call |
| `channels@webhooks-enabled`, `channels@webhook-max-bytes` | `false`, `262144` | The chat bridges' routes a provider calls: `POST /channels/{chatBridgeId}/webhook` (its body at most this many bytes) and `GET /channels/{chatBridgeId}/media/{token}` ([SMS](interfaces/SMS.md)); the switch applies while the server runs |
| `chat@groupme-self-service` | `true` | Whether users connect their own GroupMe account in Settings, Chat ([GroupMe](interfaces/GroupMe.md#connect)); `false` leaves it to an administrator (System, Chat Bridges) |
| `chat@imessage-self-service` | `true` | Whether users connect their own Mac's iMessage (BlueBubbles Server) in Settings, Chat ([iMessage](interfaces/iMessage.md#connect)); `false` leaves it to an administrator (System, Chat Bridges) |
| `chat@sim-sync` | `true` | Whether users sync their phone's SIM texts to the server as rooms (the phone APK's "Texts on the server", [SIM](interfaces/SIM.md)); `false` refuses the phone's check-in and its texts |
| `chat@sim-send-wait-hours` | `72` | A text sent from another device into a synced SIM room that the phone has not sent in this many hours fails (`phoneUnreachable`), and the user may send it again ([SIM](interfaces/SIM.md#out)) |
| `chat@jmp-self-service` | `true` | Whether users connect the texts of their own JMP number in Settings, Chat ([SMS, JMP](interfaces/SMS.md#jmp)); `false` leaves it to an administrator |
| `chat@jmp-client-node-max` | `50` | The JMP numbers whose JID is on another server (`sms-jmp-client`) one node signs in to at once ([SMS, JMP](interfaces/SMS.md#jmp)) |
| `chat@jmp-sip-hosts` | `auth.bandwidth.com` | The host names, comma separated, that a SIP account answered over a JID on another server (`sms-jmp-client`) may be at, one of them or a name under it, to become the number's trunk ([SIP, JMP](interfaces/SIP.md#jmp-not-yet-verified)); a voice administrator adds a trunk at any other host |
| `chat/mesh@tcp-public-hosts` | `false` | Whether a mesh radio's TCP host may be any address; `false` keeps it to loopback and private addresses, as a TCP companion radio has no authentication and anyone on its network can use it ([Chat-Mesh](interfaces/Chat-Mesh.md#radios)) |
| `chat/mesh@admin-commands` | `off` | Commands from a bridged sender, a registered mesh address ([Chat-Commands, Admin over a mesh](tools/Chat-Commands.md#admin-over-a-mesh)): `off` none, `registered` the registered commands only, `admin` also the command line's commands and `assist` inside an unlocked admin session (said in the log at start); any other value is `off`, logged as an error |
| `chat/mesh@admin-session-minutes`, `chat/mesh@confirm-seconds` | `10`, `60` | How long an admin session a registered address unlocked lasts, and how long a changing command over a mesh waits for its confirmation number |
| `chat/mesh@helper-command` | `moqui-gpl-helper` | The program that drives a radio running Meshtastic, by default `moqui-gpl-helper` beside the server's own executable, else on the `PATH`; any other value is used as it is, a name on the `PATH` or a path (a program alone: no arguments are read from it): moqui-gpl-helper, GPL-3.0, installed separately and started as a process, never linked ([optional services](#optional-services), [Chat-Mesh](interfaces/Chat-Mesh.md#a-radio-running-meshtastic)) |
| `chat@link-previews-per-day` | `500` | The messages and edits of one sender a day whose links the server reads for previews; past it a message goes without them (0: no limit) |
| `chat@groupme-node-max` | `50` | The most GroupMe bridges one node holds the push connections of; the others go to other nodes ([GroupMe](interfaces/GroupMe.md#how-it-works)) |
| `channels@public-url`, `channels@media-key`, `channels@media-minutes` | empty, generated, `60` | The https base a provider reaches this server at, for the files of an MMS that goes out (none without it), the key their addresses are signed with, and how long one works |
| `channels/edge-limits@webhooks-per-minute`, `channels/edge-limits@webhooks-per-client-minute`, `channels/edge-limits@unverified-max-bytes`, `channels/edge-limits@unverified-waiting` | `600`, `120`, `32768`, `500` | On an edge node, for a bridge whose provider signs with a secret it does not hold (the local node checks them): the webhooks a minute it queues for the bridge and from one client address, the largest body, and how many of the bridge's may wait; past them 413 or 429 |
| `sip-server/limits@request-rate`, `sip-server/limits@request-burst`, `sip-server/limits@max-transactions`, `sip-server/limits@max-connections`, `sip-server/limits@max-connections-per-source`, `sip-server/limits@max-connections-per-unknown-source`, `sip-server/limits@max-unknown-connections`, `sip-server/limits@unauthenticated-seconds` | `20`, `100`, `2000`, `500`, `100`, `10`, `250`, `30` | The SIP listener's flood caps: new requests a second per source and at once, the transactions past which new requests are dropped, TCP and TLS connections at once, from one source, and from one with no trunk's address, phone's binding or authenticated connection; an accepted connection on which nothing authenticated is closed after the seconds unless it is a trunk's ([SIP, Settings](interfaces/SIP.md#settings)) |
| `sip-server/registrar@enabled`, `sip-server@domain` | `false`, empty | The registrar for desk and soft phones, off even with the SIP listeners on; the realm and domain phones register to (`sip-server@public-address`, else `moqui`, when empty) ([SIP, Registrar](interfaces/SIP.md#registrar)) |
| `xmpp-server@enabled`, `xmpp-server@domain`, `xmpp-server@rooms-domain`, `xmpp-server@upload-domain` | `false`, empty, `rooms.<domain>`, `upload.<domain>` | XMPP for local users ([XMPP](interfaces/XMPP.md)): on while its switch is true, for its domain (switched on with no domain it fails); users are `user@<domain>`, rooms `room@rooms.<domain>`; applies while the server runs (a new domain starts it again) |
| `xmpp-server@port`, `xmpp-server@host`, `xmpp-server@tls-port`, `xmpp-server@tls-host`, `xmpp-server@websocket-enabled` | `5222`, `0.0.0.0`, `5223`, `xmpp-server@host`, `false` | The XMPP client listeners while XMPP is on: STARTTLS and direct TLS, each closed while written empty, applied while the server runs; `/xmpp-websocket` on the web listeners while `true` (read on each request) |
| `xmpp-server/upload@url`, `xmpp-server/upload@max-bytes`, `xmpp-server/upload@secret` | `https://<domain>` (with `webapp-list/webapp[webroot]@https-port`), `20971520`, generated | The HTTPS base of upload URLs (`/xmpp-upload/`), the largest upload, and the secret the URLs of chat files sent to XMPP clients are derived with |
| `xmpp-server@resume-seconds`, `xmpp-server@fast-token-days` | `300`, `14` | How long a dropped session waits for stream resumption, and how long a FAST token lasts |
| `xmpp-server/upload@seconds` | `300` | The longest a PUT to an upload slot may take |
| `xmpp-server@turn-enabled`, `xmpp-server@turn-per-hour` | `false`, `30` | External services (XEP-0215): TURN credentials for XMPP apps' calls, never to an external user, at most so many a user an hour |
| `xmpp-server@routed-rate`, `xmpp-server@routed-burst` | `20`, `200` | The stanzas one user may send another user's sessions (Jingle, a PEP notification, a stanza to a full JID) a second and at once; past them, or past the target's queue, the sender gets `resource-constraint` and the target's session goes on |
| `xmpp-server@scram-decoy-key` | generated | Derives the SCRAM salts of names that are no user's, so they stay the same across restarts and nodes |
| `xmpp-server@s2s-enabled`, `xmpp-server@s2s-port`, `xmpp-server@s2s-host`, `xmpp-server@dialback-secret` | `false`, `5269`, `xmpp-server@host`, generated | Federation, server to server (C3b, [XMPP, Federation](interfaces/XMPP.md#federation)): other servers' streams on the s2s port while its switch is on, dialback keyed by the secret; a change starts the XMPP server again |
| `xmpp-server@s2s-rate`, `xmpp-server@s2s-burst`, `xmpp-server@s2s-max-domains`, `xmpp-server@s2s-idle-seconds` | `50`, `500`, `1000`, `600` | Stanzas a remote domain sends a second and at once, remote domains with an outbound stream at once, and the idle close |
| `xmpp-server@s2s-through-edge` | `false` | Federate through the edge node this node is paired with: no s2s port or stream here, the stanzas on the edge queue ([XMPP](interfaces/XMPP.md#federation-behind-an-edge-node)) |
| `xmpp-server@s2s-require-valid-certs`, `xmpp-server@s2s-ca-file`, `xmpp-server@s2s-allow-internal`, `xmpp-server@s2s-hosts` | `false`, empty, `false`, empty | Only certificates that prove a domain (no dialback); extra CAs for peers; outbound to internal addresses (never link-local or metadata); `domain=host:port` before SRV records |
| `calls@forward-max-hops`, `calls@forward-ring-seconds` | `5`, `30` | The most forwards one phone call takes (a user's rules, a ring group's fallback; 1 to 10), and how long a forward to an outside number rings before the call goes on (10 to 120) ([SIP, Call handling](interfaces/SIP.md#call-handling)) |
| `calls/queue@tick-seconds`, `calls@transfer-ring-seconds` | `5`, `30` | How often the SIP engine checks each call waiting in a queue (offers, the wait limit, the caller's place; 1 to 30), and how long a blind transfer's target rings before the caller goes to their voicemail (10 to 120) ([SIP, Queues](interfaces/SIP.md#queues), [Transfer and merge](interfaces/SIP.md#transfer-and-merge)) |
| `calls@hold-music-location`, `calls/queue@prompt-location` | empty | Hold music for calls on hold and in queues without their own (WAV or Ogg Opus, looped; empty: a tone pattern; use only audio you may use), and a folder of `0.wav` to `9.wav` that speaks a queue caller's place (empty: pips) ([SIP, Queues](interfaces/SIP.md#queues)) |
| `sip-server/registrar@min-expires`, `sip-server/registrar@max-expires`, `sip-server/registrar@default-expires`, `sip-server/registrar@nat-expires` | `60`, `3600`, `600`, `60` | A phone binding's expiry in seconds: its bounds, when the phone asks none, and behind a NAT without Outbound ([SIP, Registrar](interfaces/SIP.md#registrar)) |
| `voicemail@max-seconds`, `voicemail@max-messages`, `voicemail@trash-days` | `120`, `500`, `30` | The longest voicemail message (10 to 600), the most a box holds (0 is no limit), and how long a deleted one waits in the trash before it and its audio go (0 keeps them) ([Voicemail](interfaces/Voicemail.md)) |
| `voicemail@prompt-location` | empty | A folder (any resource location) with the recorded speech played after the voicemail tones: `greeting.wav`, `enter-box.wav`, `enter-pin.wav`, `pin-refused.wav`, `menu.wav`, `no-messages.wav`, `mailbox-full.wav`, `goodbye.wav`; empty plays tones only ([Voicemail, Prompts](interfaces/Voicemail.md#prompts)) |
| `voicemail@pin-min-digits` | `6` | The fewest digits a new voicemail PIN has (4 to 12); four fall to the box's limit of failed tries in weeks ([Voicemail](interfaces/Voicemail.md#phone-access)) |
| `voicemail@transcribe`, `voicemail@transcribe-language` | `false`, empty | `true` sends each voicemail to the speech provider (the model bound to `transcribe`) for its transcript, by the deployment's recording and transcription policy; the language as an ISO 639-1 code |
| `instance@node-role` | empty | `front_edge` makes this an edge node, which takes links from paired local nodes on its HTTPS listener and has both option sets, the front (web access, ports, balancing) and the edge (delegate, queue, replicate, mail, chat, calls, SIP, PASS) ([Edge node](#a-local-server-with-an-edge-node)); `front` has the front set alone and `edge` the edge set alone, for a front node and the edge nodes behind it ([A front node](#a-front-node), [Full stack](#full-stack)); `all-in-one` makes a full server that also takes local nodes' links, routing each item by its owner ([All-in-one node](#an-all-in-one-node)). Another value is logged and means a normal node |
| `instance@host-app` | empty | The app that hosts this node and shows it in its own window: `desktop`, which the desktop app sets. The window is a way in, so turning listeners off or moving them to loopback asks for no confirmation of a lockout, and the System home suggests an edge node while the node has none |
| `edge@link-key` | generated | The key an edge node's links use, and the key every node presents to the apps on its LAN path (`client-lan`); generated on every node. Local nodes and the apps pin it, so a new one means each local node must pair again and each app learns the new pin over the public name, where the list it gets no longer has the old one. To end a key that got out, set a new one and restart the node; an app that stays off the public name stops taking the old key 30 days after its last client config |
| `edge/node@url`, `edge/node@key`, `edge/node@pin` | empty | On a local node, its edge node: the address, this node's private key (a secret) and the pin of the edge node's link key. Pairing writes the address and the pin to `runtime/.env` and keeps the key [with the other secrets](#where-secrets-live), in the database, and unpairing removes them; they are not generated |
| `edge/node@calls-enabled` | empty (on) | On a paired local node, whether new calls have their media on the edge node's media node; `false` keeps its media row as draining, so new calls use this node's own media nodes and calls already on the edge node go on. The wizard's Apply writes it and unpairing removes it ([Edge node](#a-local-server-with-an-edge-node)) |
| `edge/node@sip-enabled` | empty (on) | On a paired local node, whether its trunks and phones go through the edge node's SIP engine; `false` sends the replicated sets `voiceTrunks` and `voiceFallbacks` empty, so the edge node registers no trunk and answers no number from a fallback, and keeps its `SipNode` row but gives it no new call. The wizard's Apply writes it and unpairing removes it ([SIP](interfaces/SIP.md#behind-an-edge-node)) |
| `edge@ssh-tunnel-port`, `edge@ssh-tunnel-host` | empty | On an edge node, a port whose connections go to the SSH server of the one paired local node (refused with several, and while it is away), and the address it listens on (empty for every one); applies while the server runs. With several local nodes each gets a port of its own: a `moqui.edge.EdgePort` row (System › Edge Clients › Ports), on `edge@ssh-tunnel-host` |
| `edge@smtp-tunnel-host` | empty | On a front node, the address an `EdgePort` row of kind `smtp` listens on (empty for every one): port 25 passed to an edge cluster's members with a PROXY header naming the client ([Mail-Inbound](interfaces/Mail-Inbound.md), plans/archive/Edge-Node2.md §4.7) |
| `edge@xmpp-s2s-port`, `edge@xmpp-s2s-host` | empty | On an edge node, the XMPP federation port (5269) of its paired nodes' domains and the address it listens on; its paired nodes set `xmpp-server@s2s-through-edge` ([XMPP, Federation behind an edge node](interfaces/XMPP.md#federation-behind-an-edge-node)) |
| `edge@xmpp-port`, `edge@xmpp-tls-port`, `edge@xmpp-host` | empty | On an edge node, the ports for every local node's XMPP domain, STARTTLS (5222) and direct TLS (5223), and the address they listen on (empty for every one): each connection goes to the node whose domain it names; applies while the server runs. A node's own pair of ports is an `EdgePort` row each |
| `edge@call-legs-per-pairing` | 200 | On an edge node, the most call legs of one local node on its media node at once; 0 for no cap |
| `edge@offline-page` | empty | On an edge node, the location of the page a terminate host shows while its node's link is down; empty for the built-in one |
| `edge@public-addresses` | empty | On an edge node, its public IPv4 and IPv6 addresses, comma-separated, which it offers its local nodes for their A and AAAA records; empty, and the wizard expects the addresses of its MX host name |
| `mail-delivery@mta` | `moqui` in `conf/edge/MoquiEdgeConf.xml`, else empty | On an edge node, what delivers the local node's mail out: `moqui` (to each domain's MX), or empty or `postfix` (relayed to the MTA beside it, E5a) |
| `mail-delivery@relay-host`, `mail-delivery@relay-port` | `127.0.0.1`, `10025` | On an edge node with `moqui_conf__mail_delivery__mta=postfix`, the MTA beside it that mail the local node sends is relayed to (Postfix's relay port) |
| `mail-delivery@bounce-domain` | empty | On an edge node, the domain of the envelope sender of mail it sends out, `bounce+<item>.<tag>@` it, whose bounces the listener takes back to the message; empty sends from the message's own sender |
| `smtp-server@internet`, `smtp-server@rspamd-url` | empty | `true` runs the SMTP listener in internet mode (port 25; `true` in `conf/edge/MoquiEdgeConf.xml`), with Rspamd's HTTP API for its spam verdict when the URL is set; its hourly limits per client address and per sender are `smtp-server` `internet-messages-per-hour` and `internet-bytes-per-hour` (1000, 1 GiB) ([Mail-Inbound](interfaces/Mail-Inbound.md#mail-in)) |
| `mail-delivery/dkim@key`, `mail-delivery/dkim@key-next`, `mail-delivery/dkim@selector`, `mail-delivery/dkim@domains` | generated, empty, `moqui`, empty | The node's DKIM key (base64 PKCS#8, or PEM; RSA-3072 made into the seal's store the first time a server needs it), the key being rolled in (`roll#DkimKey`), the selector (a rolled key carries its own), and the domains signed for (empty: the hosted accounts' domains). `get#DkimRecord` gives the TXT record, longer than the 255 characters one DNS string holds: most DNS hosts split it themselves, and where yours does not, enter it as several quoted strings. A send by SMTP is signed only when the key is set or the send goes to this node's own listener |
| `smtp-server@arc-trusted-sealers` | empty | Domains whose passing ARC seal overrides a DMARC reject or quarantine on port 25, when the sealer recorded `dmarc=pass` for the From domain; empty for no ARC exception |
| `mail-delivery@retry-seconds`, `mail-delivery@days` | `300`, `5` | On an edge node with the MTA in moqui, the first wait before a delivery is tried again (doubled each time, to 4 hours), and when a message not delivered goes back as a bounce |
| `mail-delivery@mx-require-tls` | empty | On an edge node with the MTA in moqui, the recipient domains (comma-separated, `*` for every one) whose MX gets mail only over STARTTLS with a certificate valid for the host, as under an MTA-STS `enforce` policy whatever the domain publishes: an MX with no STARTTLS or a failed handshake or certificate is tried again later and the message bounces after `mail-delivery@days`, never sent in clear text. Empty: STARTTLS when offered, with any certificate, else clear text ([Mail-Inbound](interfaces/Mail-Inbound.md#mail-out)) |
| `mail-delivery@mx-override`, `mail-delivery@dns-offline` | empty | Testing and staging only: `domain=host:port` pairs (`*` for any) used in place of the MX, and `true` for no DNS query |
| `logging@level`, `logging@dir` | `info`, `runtime://log` | The console level, and the directory of `moqui.log` and `moqui-error.log` |
| `logging@request-log` | `false` | `true` logs one line per HTTP request (`moqui_host::request_log`): method, redacted path, status, time, user, client address and route, no query and no headers; for tracing a client's failing calls |
| `logging@client-address` | `true` | `false` writes `hidden` for each IP address in a log line and in a stored request trace but loopback's, for a server that is to keep none of its clients' there (a public demo); an operator needs them to see who signed in, failed to or was refused |
| `logging@personal-data` | `true` | `false` masks mail addresses (all but the domain) and phone, card, account and identity numbers (all but the last two digits) in a log line and in the root span of a request trace. It goes by their shape: another number of nine digits or more is masked too, but not a time in milliseconds, and names stay. Support then finds a person's lines by user id |
| `server-stats@visit-enabled` | `true` | `false` keeps no `moqui.server.Visit`, the row of a session's browser and address. A session is still listed while it lives, as "Device not recorded", and can be ended; the lists show none that ended, the sign-in history does not say where a successful sign-in came from (it names the session by a key of its own, `UserLoginHistory.sessionKey`), and there is no [notice of a new device](security/Attack-Surface-Admin.md#the-new-device-notice) |
| `server-stats@visitor-enabled` | `true` | `false` makes no `moqui.server.Visitor` and no `moqui.visitor` cookie, which knows a browser again for a year |
| `server-stats@visit-ip-info-on-login` | `true` | A sign-in calls `org.moqui.impl.ServerServices.get#VisitClientIpData` for the place of its visit's address. The framework's own service asks nobody; a component's of the same name may ask another party, which `false` turns off |
| `resource-facade@outbound-hosts` | empty | The hosts the server may call when a user or a stored row gives the address (a link's preview, a webhook, a browser's push service, a remote, a script's `rest()` that has not asked for the private network with `allowInternal()`, a mail server, a git remote): `api.example.com`, `api.example.com:8443`, `*.example.com`, or a URL and the paths below it, apart by commas or white space. It holds on a production instance, and also for a row or setting that allows the private network. With a list, put on it every such host, those inside your network too. Empty is no list, only the refusal of internal addresses ([Attack-Surface-Outbound](security/Attack-Surface-Outbound.md#the-internal-address-guard)) |
| `resource-facade@outbound-max-uri-length`, `outbound-max-header-bytes` | `16384`, `65536` | The longest URL, and the most bytes of headers, of a request to another server; a longer one fails here, and its error says so. `0` is no limit |
| `resource-facade@outbound-max-connections` | `512` | The requests to other servers open at once in a server, each until its answer is read (a model's streamed one too); one more waits up to its connect timeout, 10 seconds, then fails. `0` is no limit |
| `resource-facade/malware-scan@address` | empty | The clamd that scans the files people and other systems give the server, `host:port` or the path of its Unix socket; empty scans nothing ([Malware scan](#malware-scan)). This and the next three are read at each file |
| `resource-facade/malware-scan@timeout-seconds` | `60` | The longest the scan of one file takes; with no answer by then the file is refused |
| `resource-facade/malware-scan@max-bytes` | `104857600` | The largest file sent to the scanner (100 MiB), no more than clamd's own `StreamMaxLength` |
| `resource-facade/malware-scan@over-size` | `refuse` | What becomes of a file over `max-bytes`: `refuse`, or `allow`, which lets it through unscanned and names it in the log |
| `resource-facade/uploads@refuse-archive-links` | `false` | `true` refuses a zip, tar or gzipped tar that holds a symbolic or hard link, that cannot be read, or that unpacks to over 1 GB (with the others of its request), as it arrives by a form, WebDAV, SFTP or PASS, or is given to a service as text or Base64 |
| `resource-facade/uploads@remove-image-metadata` | `false` | `true` takes the place, device, author and time out of a JPEG, PNG or WebP as it arrives; one it cannot be taken out of, or of over 128 MB, is refused, and other kinds of files are kept as they came ([Attack-Surface-Files](security/Attack-Surface-Files.md#what-is-asked-of-a-file-as-it-arrives)) |
| `resource-facade/uploads@image-max-pixels` | empty | The most pixels, width times height, of a JPEG, PNG, GIF, WebP, BMP, TIFF, HEIC or AVIF as it arrives, read from its header; one of more, or whose size cannot be read, is refused. Empty is no limit: a phone may take photos of 200 million. `64000000` is the most the server makes a thumbnail of. With anything but a whole number no picture is taken |
| `resource-facade/uploads@personal-drive-max-bytes`, `personal-drive-max-files` | empty | The most each user's own drive (My files) holds, also when the drive's own limits are higher; empty is the drive's alone. Whole numbers: with anything else (`10g`) those drives take nothing more, and the log says why |
| `resource-facade/upload-parts@max-bytes` | `53687091200` | The largest file a page may send in parts (50 GB; [Uploads in parts](data/Uploads.md)). A form's upload stops at `max-upload` |
| `resource-facade/upload-parts@part-bytes`, `min-part-bytes` | `8388608`, `262144` | The most bytes of one part, below the 25 MB an app sends in a request and the body limit of a proxy in front, and the fewest of any but the last |
| `resource-facade/upload-parts@max-open`, `max-open-bytes` | `50`, `107374182400` | How many uploads a user may have unfinished, and their sizes together (100 GB): the room they may take beside the drives' quotas |
| `resource-facade/upload-parts@expire-hours` | `72` | How long an upload is kept after its last part before the hourly `clean_Uploads_hourly` removes it with its parts |
| `resource-facade/upload-parts@group-files`, `group-wait-minutes` | `5000`, `30` | On a drive kept in git: the most files sent together that are one commit, and the minutes without a part after which the hourly job commits those that are there, without one that is paused or was interrupted |
| `resource-facade/parsers@apart` | `true` | An Office file, workbook, mail, archive, SQLite file or picture is read by a process of its own, started for it and ended with it, held to a time and 1.5 GB and on Linux to no file of the server and no connection. A container needs that memory beside the server's. `false` reads them in the server's process ([Attack-Surface-Files](security/Attack-Surface-Files.md#the-process-that-reads-a-file)) |
| `entity-facade@csv-formula-guard` | `false` | `true` puts a `'` before a cell that a spreadsheet would run as a formula in the CSV of entities' rows that a browser is given (Tools › Data › Export, entity REST); the file then loads back with the mark |
| `resource-facade@trash-days` | `30` | How long a `dbresource://` file or folder a user deleted waits in its trash (the root's or a drive's) before `purge_ResourceTrash_daily` deletes it for good (0 keeps it until emptied) ([Revision-Management](data/Revision-Management.md#trash)) |
| `resource-facade@script-heap-cap-mib` | `64` | Each thread's script runtime's heap cap in MiB (1 to 65536), read once; a script past it fails with `out of memory`. `moqui.script.heap_peak` ([Monitoring](tools/Monitoring.md)) gives each ServiceJob run's peak |
| `resource-facade@script-recheck` | `false` | `true` has a production server check its script files' modified times as a development one does, so a deploy of script files only needs no restart |
| `search-facade@backend` | `postgres` | `postgres` or `opensearch` ([search](#search)) |
| `example_disabled` (a property its `component.xml` reads) | `false` | `true` leaves out the example component and its gallery on a dev instance |
| `demo_disabled` (a property its `component.xml` reads) | `true` | `false` loads the demo lock-down on a dev instance; a demo server names the component in its conf instead |
| `llm-facade/endpoint[default]@url`, `llm-facade/endpoint[default]@api-key`, `llm-facade/model[default]@name` | `https://api.openai.com`, empty, empty | The default model endpoint for Assist and the LLM services (the dev conf points it at `http://127.0.0.1:1234`) |
| `llm-facade/endpoint[local]` | protocol `local`, no URL | The built-in engine ([Built-in models](ai/Built-In-Models.md#the-engine-in-the-facade)): a model on it (its `name` a catalog model's id, such as `qwen3-embedding-0.6b`) is answered in the server's process and bound to features as any other; none is by default. A name of `fake` or `fake:…` is the fake engine of the tests; any other answers `notBuiltIn` without the `ml` build feature (Lite), and `notDownloaded` until its files are in `ml@models-location` |
| `ml@enabled`, `ml@device`, `ml@isolation` | `true`, `auto`, `in-process` | The built-in engine ([Built-in models](ai/Built-In-Models.md#the-engine-and-its-settings)), read at boot: `false` answers `notBuiltIn` for every local model; the device is `cpu`, `metal`, `cuda`, `vulkan` or `auto` (the best GPU the helper has, else the CPU); `worker` isolation is later |
| `ml@models-location`, `ml@model-roots` | `models`, empty | The model store (relative to the runtime: `runtime/models/<id>/`, as `hf download --local-dir` lays it out) and a comma list of other directories a model may be added from by hand. Writable by the server's account alone, as `runtime/db` is, and on no volume another machine or user writes: the weights decide the models' answers, and its `.kernels` holds candle's Vulkan pipelines, which the GPU runs, and the probe record that decides whether an integrated GPU is used ([Built-in models, The store](ai/Built-In-Models.md#the-store)); several servers do not share one |
| `ml@download` | `ask` | How catalog models arrive: `ask` (an administrator runs `moqui models fetch <id>`), `auto` (fetched in the background at first use; calls answer `notDownloaded` until done) or `never` (air-gapped: copy the files in) |
| `ml@download-endpoint` | `https://huggingface.co` | Where the catalog's Hugging Face files are asked for: another https address is a mirror with the same paths ([Built-in models, A mirror](ai/Built-In-Models.md#a-mirror)); one that does not read makes `ml@download` `never`. On a production server with `resource-facade@outbound-hosts`, put it on that list with each host it redirects to |
| `ml@threads`, `ml@max-concurrent`, `ml@max-memory-mb`, `ml@idle-unload-minutes`, `ml@parked-mb` | `0`, `4`, `0`, `120`, `8192` | Compute threads (0: candle's own count, `RAYON_NUM_THREADS` else the physical or performance cores, when that leaves at least two logical cores free, else half the logical cores; a number set here works best at candle's count or a divisor of it; candle's element-wise operations run on threads of its own, sized by `CANDLE_NUM_THREADS` else `RAYON_NUM_THREADS` else the physical cores, so to leave cores free set both in the server's environment), session threads, what loaded models may hold in all (0: no cap beyond the free memory, against which every load is checked), how long a model with no caller stays loaded, and the RAM in MiB a Qwen4 model may park conversations in when neither its catalog entry nor its Set up page sets one ([Built-in models](ai/Built-In-Models.md#the-engine-and-its-settings)) |
| `ml@call-timeout-seconds` | `120` | How long a call to a built-in model may take when it brings no deadline of its own, its prompt included (at least 10). A prompt that fills a 128k context can need several minutes ([Long prompts](ai/Built-In-Models.md#long-prompts)); a standalone or managed helper has the same setting in its own file |
| `media@enabled`, `media@helper-command` | `true`, `moqui-gpl-helper` | Media processing ([Media-Helper](interfaces/Media-Helper.md#the-servers-side)): video and audio probed, thumbnailed and transcoded by `moqui-gpl-helper media`, a separate GPL-3.0 program that links FFmpeg ([optional services](#optional-services)). Read at each job. The program is found as `chat/mesh@helper-command`'s is: beside the server's own executable, else on the `PATH`; any other value is used as it is (a program alone). With `enabled` on and no helper answering, the readiness check `media.helper` names it under Needs attention; without the `media` build feature (Lite), without a helper, or with `enabled` false, `org.moqui.media.MediaServices` answers `notAvailable` |
| `media@require-sandbox` | `false` | `true` converts nothing unless the kernel holds the helper: Landlock to its own directory, seccomp from new sockets (Linux on a 64-bit machine, a kernel from 5.13 on with Landlock enabled). The readiness check `media.helper` then says what is missing. Off, it is a warning in the helper's log ([Media-Helper](interfaces/Media-Helper.md)). For a server that converts files of people it does not know, turn it on; on macOS and Windows that means no media processing |
| `media@workers`, `media@threads`, `media@queue` | `2`, `0`, `32` | The helpers (each a long-running process, one job at a time), the threads a job may use (0: FFmpeg's own count), and the jobs that may wait for a helper (past it a job is refused `busy`; one user's take at most half of the places, and so do those with no user signed in together, and the rest of theirs wait beside the queue, each as long as its caller waits: ten minutes for a chat file's length, waveform and poster, which at most a quarter of `tools@worker-pool-max` make for one user at a time, and half of it for all; those of one user that wait, for a helper or for what another request makes, are three quarters of `tools@request-pool-max` at most; a server that stops waits for none that wait) |
| `media@job-timeout-seconds`, `media@memory-limit-mb`, `media@max-input-mb` | `1800`, `4096`, `4096` | A job's time limit (also its longest wait in the queue; a job with no progress for a minute is stuck), a helper's memory limit (set on itself where the system enforces one, Linux; elsewhere the server reads its resident memory and ends it past the limit), and the most of a source that is copied into the job's directory under `runtime/tmp/media/w<N>`, the one directory that helper may reach. A probe, a thumbnail, a waveform and a transcode copy nothing: the helper asks the server for the parts it reads, so a source may be of any size, and the time limit bounds the work; only a call recording's files, and any source for a helper older than the server, are copied ([Sources in windows](interfaces/Media-Helper.md#sources-in-windows)). What a job writes may be four times its source (counted as `media@max-input-mb` at most) and 1 GiB (or a preset's own `max-output-mb`), and it ends when less than 64 MiB of the disk are free. Past a limit, or on a crash, the helper is ended, its job failed, and it starts again |
| `media@hwaccel`, `media@web-format` | `none`, `webm` | The hardware video the helper may use (`none`, `auto`, or a comma list of `vaapi`, `cuda`, `videotoolbox`), and what `web-video` and `web-audio` are made as: `webm` (VP9 and Opus, MP3 for audio; royalty-free, what the shipped helper makes) or `mp4` (H.264 and AAC, M4A), taken only from a helper built with them |
| `media@variant-location`, `media@variant-days` | `runtime://tmp/media-variant`, `30` | Where variants and thumbnails are kept (by a hash of the source's location and version and of what was made, so a new version gets a new one) and for how long from when each was made (`expire_MediaVariants_daily`) |
| `media@conversions`, `media@conversion-idle-minutes` | `1`, `10` | The films whose picture is made anew at once into one that a browser plays, for people who wait to play them ([What a player waits for](interfaces/Media-Helper.md#what-a-player-waits-for)): always fewer than `media@workers` where those are 2 or more, so raise both on a server with processors to spare, as one conversion uses several (`media@threads`). One that no player asked for in so many minutes is broken off. What is made is kept under `media@variant-location` for `media@variant-days`, and may be as large as its film |
| `media@variants-at-upload`, `media@stream-sessions` | `false`, `4` | A drive file's `web-video` or `web-audio` variant made at upload, when a browser may not play it, rather than at its first play (asynchronously; plans/archive/Media.md M3), and the streaming sessions at once (M10) |
| `media/derived-pictures@location`, `media/derived-pictures@max-mb` | `runtime://tmp/derived-picture`, `5120` | The store of the pictures that a page of photos, videos or covers shows ([Derived pictures](interfaces/Media-Helper.md#derived-pictures)): a folder of the server's disk, or one that several servers mount and then share, and the most it takes, at least 256. Past it the pictures not used for longest go, so the disk needs that room for it and no more; without a common folder each server has a store of its own of that size. 5 GB hold the small pictures of some 150,000 photos, or the small and medium ones of some 24,000. It needs no backup and may be deleted at any time, also while the server runs: what is asked for is made again. Where `runtime/tmp` does not outlive a container, name a folder on a volume. Needs no media helper, but for a video's poster |
| `media/plain-copies@location`, `media/plain-copies@max-mb` | `runtime://tmp/media-plain`, `20480` | The copies of videos and sound without their metadata, for who may play a file and not see where it was made ([A copy without metadata](interfaces/Media-Helper.md#a-copy-without-metadata)): a folder of the server's disk, or one that several servers mount, and the most they take together. Each copy is as large as its file, so the disk needs that room, and while one is made twice its size more. Past the limit those not played for longest go and are made again when asked for. A file over the limit gets no copy, and with `0` none does: only who may see the place plays it. Needs the media helper; no backup |
| `media/books@max-bytes`, `@max-members`, `@max-text-bytes`, `@max-file-bytes`, `@max-ratio`, `@max-search-bytes` | `2147483648`, `20000`, `16777216`, `67108864`, `200`, `67108864` | What an e-book may be for a reader ([Books](interfaces/Books.md)): the file, the files in it, a page or style sheet unpacked, a picture or font unpacked, how many times its packed size a member of over 1 MB may be, and what one call of the search unpacks (the next goes on). Apart from `resource-facade/document-reader`, which reads a book's text for search and Assist. Read at each call |
| `media/books@timeout-seconds`, `media/books@max-concurrent`, `media/books@max-per-user` | `30`, `4`, `2` | The longest that a call reads (at most 300), and the calls at work at a time on this server and of one user; a few more wait up to ten seconds, and the next is `busy` |
| `media/preset[name]` | none | An admin's own preset (plans/archive/Media.md §2.2): `name`, `container`, `video-codec`, `audio-codec`, `options` (`name=value` pairs apart by spaces), `filter`, and `max-output-mb` (the most a job of it writes, for one that makes files larger than their source; 0, the default, is four times the source and 1 GiB; a source whose output passed the limit is answered so for 6 hours, also when the limit was raised since): FFmpeg's own options set in the conf only, never from a request; a request names it by its name. It is sent in each helper's hello, held to the codecs the helper was built with and to the job's directories |
| `llm-facade@default-model`, `llm-facade/endpoint[anthropic]@api-key` | `default`, empty | The model of every feature whose `bind` names none (Assist, titles, summaries, classify, AI fields in the default conf), and in the dev conf the Claude API key of its `claude-haiku` model (Claude Haiku 5.5); `moqui_conf__llm_facade__default_model=claude-haiku` with `moqui_conf__llm_facade__endpoint__ANTHROPIC__api_key` in `runtime/.env` puts the dev instance's features on Claude. The startup report's LLM line names the model Assist is on |

The database settings are in [Database and search](#database-and-search), and the cluster settings in
[Cluster](#cluster).

### Host sessions as people's own accounts

On a shared Linux dev server, `terminal@run-as="person"` runs each user's host sessions as their own OS account
([Terminal](ui/Terminal.md#os-accounts)). It needs root once:

1. `moqui term-exec --print-setup`, run as the server's OS user, prints a sudoers line and a `run-as.conf`.
2. The binary sudo runs as root must be one only root can change, the file and every directory above it: whoever
   could replace it would have root through the sudoers line, and `term-exec` refuses to run otherwise. The usual
   `/opt/moqui` is the `moqui` user's, so `--print-setup` then prints the lines that install a copy at
   `/usr/local/libexec/moqui/moqui` and name it in `run-as-exec`. Install the copy again at each upgrade, with the
   server's binary: with a copy of another version host sessions end as they start (`term-exec: --run-as needs …`).
3. Install the sudoers line with `visudo -f /etc/sudoers.d/moqui-term`: the server's user may run only
   `<moqui> term-exec --run-as *` as root, with no password and `!use_pty`.
4. Write `/etc/moqui/run-as.conf`, owned by root and writable by no one else: the `group` whose members may be used,
   any `account` named one by one, and the `server` account, which never is.
5. Set `<terminal run-as="person"/>` (with `run-as-exec` when step 2 made a copy), and on System › Terminal Sessions
   map each user to their OS account.

The server then starts `sudo -n -- <moqui> term-exec --run-as <account> --spec-file <path>`; `term-exec` checks the account against the
file as root, gives it the pty, drops to it for the program and ends it when the session ends. A user with no account
is refused host sessions.

### Resource watch

The server reads what the machine and its own process have left: the CPU load, memory, the filesystems it writes to
(the runtime directory, its `db`, `log`, `tmp`, `txlog` and `opensearch` directories where they are mounted apart, and
the system temp directory), open files and swap. Each reading has a level, `ok`, `warning` or `critical`, from the
conf's `resource-watch` element:

| Reading | Attributes | Warning | Critical |
| --- | --- | --- | --- |
| A filesystem's space used | `disk-warning`, `disk-critical`, `disk-free-critical` | 80 % | 90 %, or under `disk-free-critical` bytes left (1 GiB) on a filesystem larger than that |
| A filesystem's file entries (inodes) used | `inodes-warning`, `inodes-critical` | 80 % | 90 % |
| The server's memory, of the memory it may use | `memory-warning`, `memory-critical` | 80 % | 90 % |
| The machine's memory still available | `memory-available-warning`, `memory-available-critical` | 10 % left | 5 % left |
| The 5-minute load, of the processors | `cpu-load-warning`, `cpu-load-critical` | 80 % | 100 % |
| Open files, of the soft limit | `open-files-warning`, `open-files-critical` | 80 % | 95 % |
| Swap in use | `swap-warning`, `swap-critical` | 50 % | none |
| The days until a certificate the HTTPS listener serves expires | `certificate-days-warning`, `certificate-days-critical` | 30 days left | 7 days left |

```xml
<resource-watch disk-warning="70" disk-critical="85" swap-warning=""/>
```

An empty value turns that level off; an attribute left out keeps its default, and a conf reload applies a change. The
memory the server may use is its container's or service unit's limit (the cgroup's `memory.max`) when one is set
below the machine's memory, else the machine's. [Entity Watch](logic/Entity-Watch.md#settings), which tells open browser tabs of
changed records, takes at most about 1% of it.

The levels are in the status map (`ec.factory.getStatusMap()`, its `Resources`), which the System app shows, and the
attention list of the System home names every reading that is not `ok`
(`moqui.tools.SystemHomeServices.get#SystemAttention`, beside the readiness checks that are not ready, which System ›
Operations › Health lists in full). With telemetry on, the readings are also recorded each minute
as gauges ([Monitoring](tools/Monitoring.md)), and four alert rule templates in the System folder of Dashboards ›
Alerts (low disk space, high memory use, high CPU load, a certificate expiring) send a notification once an
administrator saves a copy with its contact points. The certificates are those in `runtime/cert`, read again as the
readings are, so a renewed one is seen without a restart; the self-signed one is not among them, since the server
renews it itself. Linux reports every reading; macOS the filesystems only; Windows none, and a reading that is not
reported has no level.

## Command line

`moqui` with no command starts the server. `moqui help` lists the commands, and `moqui help <command>` describes one.

| Command | What it does |
|---|---|
| `moqui [options]` | Start the server in the foreground |
| `moqui serve [options]` | Start it in the background. It returns once the server is listening and prints the address and process id; logs go only to the files. Stop it with SIGTERM |
| `moqui load [name=value ...]` | Load data files into the configured database, then exit |
| `moqui save-db <cluster-dir> <dump-file>` | `pg_dump` of an embedded cluster, usually `runtime/db/embedded`. A server may start or stop while it runs: the last of them to end stops the postmaster, and the server has the settings it was started with (a command's: 200 connections, no `pg_stat_statements`) until it starts again with no other process using it, and warns where they are not its own. At a terminal it asks for the passphrase or recovery shares of a seal that does not open by itself ([Sealed start](#sealed-start)) |
| `moqui load-save <cluster-dir> <dump-file>` | `pg_restore` into an embedded cluster; stop the server first. It asks for the seal as `save-db` does |
| `moqui tui [--path P] [--user U]` | The apps in this terminal, on this runtime; `--server URL` reaches a running server instead ([TUI](ui/TUI.md)) |
| `moqui test`, `moqui test-client` | Component specs ([Testing](Build-Test.md#component-specs), [JS-Test-Client](dev/JS-Test-Client.md)) |
| `moqui test-load` | A component's load script against a running server ([Load-Runner](tools/Load-Runner.md)) |
| `moqui lint`, `check`, `refs`, `types`, `lsp` | Checks and tools for developers |
| `moqui version` | The version, package and features of this binary |

Server options:

| Option | What it does |
|---|---|
| `-p N`, `--port N`, `--http-port N` | Open the HTTP listener on N (`http-listen-port`, with `http-listen-enabled` true) and use N in generated HTTP URLs. Pass `off` to close only the listener (`http-listen-enabled` false). |
| `--https-port N` | Open the HTTPS listener on N (`webapp-list/webapp[webroot]@https-listen-port`, with `https-listen-enabled` true) and use N in generated HTTPS URLs and the redirect to https (`https-port`, over the conf files), or `off` to close it. An `https-port` in `runtime/.env`, the environment or a `-D` wins: behind a proxy or a port redirect, name the port clients use there (`moqui_conf__webapp_list__webapp__WEBROOT__https_port=443`) |
| `-c FILE`, `--conf FILE` | The runtime conf, as `MOQUI_CONF` does |
| `--no-run-es` | Do not start the OpenSearch in `runtime/opensearch` (`moqui_conf__search_facade__cluster__run=false`) |
| `-D name=value` | Set a property for this run; repeatable |

The Java forms `port=N` and `conf=FILE` also work.

`./moq run`, `run-production`, `load` and the other tasks that run the binary pass the arguments after their own
options to it, so `./moq run lint --screens` is `moqui lint --screens` with the dev conf. Their package flags (`--lite`,
`--debug`, `--release`, `--enterprise`) pick the binary, and no flag means the Maximal package (the same as `--release`). They build first unless
given `--nobuild`.

`moqui load` arguments are `name=value` pairs. `./moq load` also takes bare words as data types.

| Argument | What it does |
|---|---|
| `types=a,b` | Data types to load. Omitted: seed, seed-initial and install. Empty or `all`: every type |
| `components=a,b` | Load only these components' data files |
| `location=FILE` | Load only this file |
| `timeout=SECONDS` | Transaction timeout of each file (default 600; each file is one transaction) |
| `raw=true` | For an empty database: no entity ECA rules, audit log, foreign keys or data feed |
| `disableEntityEca`, `disableAuditLog`, `disableFkCreate`, `disableDataFeed` | Each of those alone (`=true`) |
| `confirmDemoData=true` | On an instance whose purpose is production: load demo data after all. Without it a load that has demo data (`all` has) names the demo accounts, whose passwords are published, and loads nothing |

## Data and the first start

When a server starts on a database with no `moqui.basic.Enumeration` rows, it loads the data types in
`tools@empty-db-load` (default `seed,seed-initial,install`; `all` in the dev conf). It then starts its factory again,
and the log has:

```
Found 0 Enumeration records, loading empty-db-load data types (seed,seed-initial,install)
Data loaded into empty DB, re-initializing ExecutionContextFactory
```

Demo data has accounts whose passwords are published with the program (`john.doe` with `moqui`). On an instance whose
`instance@purpose` is production it loads only when that is confirmed, after a warning that names those accounts: with the
box on Tools › Data › Load and on System › Components, `confirmDemoData` of the services and of the scripts' data loader, and
`confirmDemoData=true` of `moqui load`. A first start has nobody to ask: it leaves the demo data out and says so in the
log. A server made to be a demo sets `tools@demo-data-confirmed` to `true`, as `conf/MoquiDemoConf.xml` does.

Every start checks the tables. A datasource's `startup-add-missing` (default `true`) creates missing tables and adds
missing columns and indexes. Columns are never dropped or changed.

While the only accounts are the seeded ones nobody logs in as (`_NA_` and the agents' chat users) and
`user-facade/login@initial-admin-enabled` is `true`, the login page shows **Create Initial Admin Account**
([the first administrator](#the-first-administrator)). Once any person has an account, the form is gone and the
service refuses the call. A request from the server's own machine (a loopback peer, straight to the listener, with no
proxy's forwarding header) creates it as is; from any other address, or through an edge node, the form asks for the one-time setup secret the
server writes to its startup log while no account exists, and a restart makes a new one. On a machine other people
sign in to, `user-facade/login@initial-admin-local` `in-process` makes only a request of the server's own process this
machine's (the Desktop app's node sets it), and a starter that hands the secret to its own client sets it as
`user-facade/login@initial-admin-secret` (a secret of the conf, through its environment name), which the log then does not
show.
Two requests at once make one account: the create takes a row lock and asks again.

| Type | What it holds |
|---|---|
| `seed` | What the code needs: enumerations, status flows, security groups, jobs |
| `seed-initial` | Starting rows a deployment may change |
| `install` | Setup for a new instance |
| `demo` | Demo data and users (`john.doe`); not for production, which [asks first](#data-and-the-first-start) |
| others | Components add their own, such as `test` |

To load more on a server that already has data, stop it and run `moqui load types=...` (or `./moq load-production
...`). On embedded Postgres a second process cannot open the data directory while the server holds it.

By default an entity's create-or-update is one statement that inserts or updates (`INSERT ... ON CONFLICT (pk) DO
UPDATE`, on MySQL `ON DUPLICATE KEY UPDATE`) where nothing depends on which it does: no create or update ECA rule, no
audit-logged, create-only or defaulted field, no optimistic lock, and the user may both create and update the entity.
Otherwise it is UPDATE first, then INSERT. `-D create-or-update=true` switches to Moqui Java's read-first form
(SELECT, then INSERT or UPDATE). Where the row is looked for first, the INSERT does nothing when another transaction
has created the row since (`ON CONFLICT DO NOTHING`, on MySQL `ON DUPLICATE KEY UPDATE`), and that row is then updated.
Either way, concurrent calls for one new key do not fail on it
([Parity-Diffs](../plans/Parity-Diffs.md#atomic-create-or-update-2026-10-30)).

### The first administrator

`user-facade/login@initial-admin-enabled` is `false` in the default conf and `true` in the dev conf (and on the Desktop app's node). On a
server, set it for the setup, usually as a line in `.env` (`moqui_conf__user_facade__login__initial_admin_enabled=true`), restart, and take it out once
the account is made. While it is off and no account exists, the login page and the startup log say how to turn it on,
and the service refuses the call.

The account the form makes is in the `ADMIN` group. With **Also join Administrators - Advanced** checked it is in
`ADMIN_ADV` too: login as another user, the SQL runner, the SSH admin shell and host terminal, conf editing, component
deploy, load testing and hosted instances. These run code or reach data outside the apps, so leave it off unless the
account needs them; a system may have no member at all. `ADMIN_ADV` is a privileged group: only a member can add a
member. With no member, the operator adds one with a data load, with the server stopped on embedded Postgres (the
`userId` is on System › Security › User Account). Choose an unused literal `userGroupMemberId` for this period.
Keep the same id when reloading the file. Give a later membership its own id and start date.

```sh
cat > adv.xml <<'EOF'
<entity-facade-xml type="install">
    <moqui.security.UserGroupMember userGroupMemberId="OpsAdvanced01" userGroupId="ADMIN_ADV" userId="100000" fromDate="2026-11-17 00:00:00"/>
</entity-facade-xml>
EOF
moqui load location=$PWD/adv.xml
```

### Passwords and sign-in codes

These are attributes of `user-facade` in the runtime conf, or of the environment as `moqui_conf__user_facade__...`
([settings](#settings-and-the-environment)). None of them stops a sign-in with a password that was set before.

| Setting | Default | What it does |
|---|---|---|
| `password@min-length` | 8 | The fewest characters of a new password |
| `password@min-digits`, `password@min-others` | 0 | Digits, and characters that are no letter or digit, a new password must have |
| `password@screen` | `true` | Refuses a new password that is common or breached, or has a name of the account, the server's domain or the organization in it |
| `password@refuse-words` | empty | More words a new password may not contain, comma separated |
| `password@refuse-words-service` | empty | A service that answers the organization's names as the list `words`; mr-mantle sets its own |
| `password@sign-in-codes` | `false` | Whether somebody who helps a user with no mailbox can have a [sign-in code](security/Sign-In-Pathways.md#a-sign-in-code-from-somebody-who-helps) made for them; an application with households sets it |
| `login@sent-code-minutes` | 10 | How long a code sent by email or text message is good for; 10 is the most |
| `login@sent-codes-per-hour` | 10 | How many codes one account may have sent in an hour, to all its addresses and phones, besides one each half minute for each |
| `login@authenticator-drift-steps` | 1 | 1 also takes an authenticator app's code of the 30 seconds before and after, so a phone's clock may be a little off; 0 takes the present code only |
| `login@phone-codes` | `true` | Whether a text message to a phone may be a second factor |
| `login@email-codes` | `true` | Whether a code sent by email may be a second factor, stand in for one that is owed, or confirm an account with no password. Before you set `false`, have people set up an authenticator: an account that owes a second factor and has no other cannot sign in until it is [recovered](security/Factor-Recovery.md), and Admin's Readiness counts those |
| `factor-recovery@customer-wait-hours` | 72 | Hours a PASS site's customer waits for the code that replaces a lost second factor, while notices let the owner cancel; 24 at least |
| `factor-recovery@staff-code-minutes` | 60 | Minutes the code is good for that an administrator hands to a person they verified; 5 to 1440 |
| `factor-recovery@customer-enabled` | `true` | Whether customers may start one themselves; `false` leaves it to an administrator, as a second factor required of `ALL_USERS` does |
| `factor-recovery@approver-scope-service` | | A component's service that says which administrators reach an account, where it limits them to organizations (Mantle's); `moqui operator` recovers a factor only where none does |

What each rule refuses, and which second factor a sign-in asks for, is in
[Sign-in pathways](security/Sign-In-Pathways.md#what-a-new-password-may-not-be). How a lost one is replaced is in
[Recovering a lost second factor](security/Factor-Recovery.md): it needs a mail server that sends, a From address on the
email templates `FACTOR_RECOVERY_LINK`, `_NOTICE`, `_CODE` and `_DONE` (Admin's Readiness says what is missing; until then
sites offer it to no customer), a `webHostName` or link base URL for the notices' Cancel link, and two administrators where
accounts hold sealed permissions.

### Account notices

The owner of an account is told of suspicious sign-in attempts, of changed sign-in details and of credentials that end soon, in
the application and by mail ([Account-Notices](security/Account-Notices.md)). It is on. For the mails give the email template
`ACCOUNT_NOTICE` a From address and a mail server that sends, and a `webHostName` where the server's own link base URL is not
the address people use; Admin's Readiness says when they cannot be sent. The attributes of `user-facade/account-notices`:

| Setting | Default | What it does |
|---|---|---|
| `enabled` | `true` | `false` tells nothing of these; the notices of a sign-in from a new device and of a used sign-in code stay |
| `attempt-hours` | 24 | The hours in which one mail of a kind of attempt goes to an account; more are counted and told together after them |
| `failures-before` | 3 | How many failed attempts before a sign-in are told of |
| `change-minutes` | 15 | The minutes in which one mail of a kind of change goes to an account |
| `prior-address-days` | 30 | The days after a changed email address in which the one before it is told of other changes too, up to 179; `0` tells it of the change of the address alone |
| `address-mails-per-day` | 8 | The most of these mails in a day to one address: over all accounts for one an account was given in the last 30 days, else from the account itself; no limit for an address its owner verified or proved as a second factor |
| `lock-mails-per-hour` | 500 | The most mails of locked accounts the server sends in an hour; more go out as the hour has room, and are told in the application at once. `0` sends none |
| `reminder-days` | `30,7,1` | How many days before a password, printed code, access token, SSH key or program's key ends its owner is reminded; empty for never |
| `site-service` | | A component's service that answers the site of a customer's account (Mantle's, for PASS), for the mails and for *Account* in the account menu of an account from outside |

Two jobs belong to it: `account_notices` (every 5 minutes: what waited, and failed mails again) and `account_expiry_reminders`
(daily). Attempts are read from the sign-in history (`login@history-store`).

### Session limits

How long a sign-in lasts and how many an account may have at once. All but the last are attributes of
`webapp-list/webapp[webroot]/session-config` (in the environment `moqui_conf__webapp_list__webapp__WEBROOT__session_config__...`);
a change of the conf file holds from the next reload, for the sessions that are open too.

| Setting | Default | What it does |
|---|---|---|
| `session-config@timeout` | 60 | Minutes with no request (and nothing typed in a terminal) after which a session ends; 0 never |
| `session-config@absolute-hours` | empty: none | Hours after its sign-in at which a session ends however much it is used; a fraction is allowed |
| `session-config@max-per-user` | empty: none | The most browser sessions one account may have; a sign-in over it ends those used longest ago |
| `session-config@max` | 10000 | The most sessions in memory, and 16 KiB for each of them the most they hold together; past either, those used longest ago stay in their rows alone until they are used again. 0: no cap |
| `user-facade/login-key@device-expire-hours` | 2160 | How long an installed app stays signed in with no use; the app renews it before it runs out |

At a limit the session ends on every server of the cluster: the next request is answered as one of nobody, so a page goes to the
sign-in page and comes back after it, an open socket or stream closes at its next check, and what a form held and had not sent is
lost. Its browser gets no notifications while closed until the next sign-in there, where one that ended for want of use still
does. The sign-in page says so once, to a browser whose session `absolute-hours` or `max-per-user` ended in the last day; one
that ended for want of use is not told apart from an old cookie.

**What the absolute limit counts from**: the sign-in itself (a password with its second factor, an identity provider, a key). A
new session id, confirming who you are for a guarded action, the sign-in page once more in the same browser and Login as leave it
where it is; signing out and in again starts it anew. An installed app's key keeps the time of the sign-in that made it through
every renewal, so the app asks for a sign-in when the limit passes, as a browser does; a login key a session made for its own
account ends with that sign-in too. On a PASS site the visitor's delegation ends twelve hours after the sign-in, or at this
limit when it is less, and the site's own session at the limit of the server it runs on. A key made for one service, an access
token, an app password, the MCP server's OAuth connection and an SSH connection are credentials with an end of their own, not
sessions, and keep it.

**Why these defaults.** An hour without use is what NIST SP 800-63B (revision 4) suggests as the most for a sign-in with two
factors (AAL2), and is enough for a screen left open over a break. There is no absolute limit by default because a day of work in
an ERP is long and a session that ends in the middle of it loses what was typed; that departs from the same document, which
suggests a new sign-in after at most 24 hours at AAL2 and 12 at AAL3 (30 days at AAL1). What stands in its place: actions that
matter ask who you are again when the sign-in is older than five minutes ([Recent sign-in](security/Recent-Auth.md)), a password
change and "sign out everywhere" end every other session, and a disabled account's sessions end at their next request. An
installed app keeps its sign-in for 90 days of no use because it is one person's own device, listed under their Devices and ended
there. Where accounts sign in with two factors, or the data asks for it, set `absolute-hours` to 24 or 12, and `timeout` to 15 for
AAL3.

**Several sessions at once** are allowed, with no limit by default: a person has a computer, a phone and a second browser. Each is
in the account's own list of sessions and devices, where they end it, and an administrator with the right to ends an account's.
`max-per-user` counts the sessions a person's sign-in on a page of this server made, a visitor's on a PASS site it serves too,
and only such a sign-in ends one. Not counted are an app's sign-in, which is a device; a program's key or password (with each
web request, or of a git, SSH or WebDAV client); a sign-in at a REST service, as the server of a PASS site elsewhere asks for
its visitor; and an administrator's Login as. A session another server of the cluster made in the last seconds may not be
counted until the next sign-in. SSH connections and terminals have limits of their own (`ssh-server@max-sessions-per-user`,
`terminal@max-sessions-per-user`).

**With an identity provider**, this server's session and the provider's are two: the limits above end this server's, and the
provider then decides whether to ask again or to answer from its own session. An OpenID provider can be asked for a sign-in no
older than some minutes (`OidcFlow.maxSignInMinutes`, empty by default;
[How strong a sign-in at a provider was](security/Sign-In-Pathways.md#how-strong-a-sign-in-at-a-provider-was)). Signing out here goes to the provider's sign-out
page when it has one; signing out there does not end a session here, which goes on to its own limits.

## Database and search

### Embedded Postgres

With the transactional datasource's `database-conf-name` `embedded` (the default; empty and Moqui Java's `h2` are the
same), the server runs its own Postgres. Every package but Enterprise
embeds it.

- **Data**: `runtime/db/embedded`, with two databases: `moqui` for the entities and `moqui_content` for the stored
  files ([Content database](#content-database)).
- **Binaries**: unpacked from the moqui binary on the first start, into `runtime/install/postgres` or under
  `MOQUI_INSTALL`.
- **Connections**: on Unix there is no TCP port. The server connects through a socket in the data directory, so
  nothing else on the network reaches the database.
- **Roles**: the server signs in as `moqui_app`, which owns the two databases and is no superuser. The superuser
  (`postgres`) signs in only while the cluster starts, or to make a missing database; `moqui_replication` takes physical
  backups. The start makes the roles, and their passwords are in `seal.json` ([Where secrets
  live](#where-secrets-live)). A statement in the SQL runner is `moqui_app`'s, so it makes no database or role and
  changes no server setting ([Roles of the embedded cluster](security/Attack-Surface-Data.md#roles-of-the-embedded-cluster)).
- **A cluster of an earlier build**, whose tables are the superuser's, is not converted: the start refuses it, says so,
  and changes nothing in it. Before replacing the binary, save it with that build's `moqui save-db`; then move
  `runtime/db/embedded` away and restore the dump with `moqui load-save`, or load the data anew.

### Logs that grow

Four jobs keep the largest logs in bounds. The first two keep everything until someone with `ADMIN_OPERATION_MANAGE` sets
their parameters (System, Jobs), and the others run once they are no longer paused:

- `purge_Visit_daily` removes visits older than `daysToKeep` that no order, payment, login or other record refers to.
- `purge_EntityAuditLog_daily` removes audit log rows older than `daysToKeep`, of the entities in `entityNames` only.
  Applications read the audit log as data (a document's status history, who submitted it, the stock at a date), so name only
  entities whose history nothing needs. `mantle.order.OrderItem` is not one: a cancelled order is copied with the amounts its
  lines had, and once they are purged the discounts and charges under its lines are copied at 0.
- `purge_AccessRecords_daily`, which ships paused, removes sign-ins and refused uses after 365 days and authorization changes
  and vault events after 1095. Each period is a parameter, and 0 keeps everything; each account's last own sign-in stays.
- `purge_EventRecords_daily`, which ships paused too, removes calls and the runs of entity syncs and data loads after 365 days, and
  resolved incidents, looks at others' conversations and deployments after 1095. A call with a recording, transcript or
  voicemail stays until that is gone.
- `purge_OldContent_daily` ships paused and with 0 days of each kind, which keep everything. Once set, it removes voicemail and mail past
  their days (mail from the outside mail server as well) and moves files of people's own and shared drives that nobody changed for
  as long to the drive's trash. What a record names and what is shared is kept
  ([Data classes](security/Data-Classes.md#how-long-each-is-kept)). Try it on a copy first: removed mail does not come back.

On Postgres a DBA may instead partition a log table by time, with a key in the database wider than the model's
(`PRIMARY KEY (audit_history_seq_id, changed_date)`), and drop old partitions: the table check, finds, updates and deletes by
the model's key work on it. Make the partitioned table before the first start, or move the rows of an existing one. The
schema comparison then shows the key as changed, a find by id alone reads the index of every partition, and a unique index
must have the date in it.

### External Postgres or MySQL

An external Postgres is version 15 or later: a unique index with `nulls-equal` needs it (`NULLS NOT DISTINCT`). Dates and
times are `TIMESTAMPTZ` columns, written and read in UTC. Ids have the `C` collation; other text follows the database's
locale, and when an operating system upgrade changes that locale's sort rules, `REINDEX DATABASE` rebuilds its indexes.

Set the transactional datasource's attributes, by their names in `runtime/.env` or the environment, or on the
`datasource` element in the runtime conf ([Settings and the environment](#settings-and-the-environment)). There are
examples in `runtime/conf/MoquiDevConf.xml`. Use `mysql8` for MySQL 8 and `mysql` for MariaDB (which has no
`LATERAL`) and MySQL 5.7. Both create `utf8mb4` tables, so any character (an emoji) can be stored; create the database
with `CHARACTER SET utf8mb4`. A database made before, with 3-byte `utf8` tables, needs a fresh load or each table
converted by hand (`ALTER TABLE ... CONVERT TO CHARACTER SET utf8mb4`). Loading every data type into each was checked
([MySQL-Issues](../plans/archive/MySQL-Issues.md)).

```sh
moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres
moqui_conf__entity_facade__datasource__TRANSACTIONAL__host=db.internal
moqui_conf__entity_facade__datasource__TRANSACTIONAL__user=moqui
moqui_conf__entity_facade__datasource__TRANSACTIONAL__password=...
```

| Attribute of `entity-facade/datasource[transactional]` | Example | What it does |
|---|---|---|
| `database-conf-name` | `postgres` | `postgres`, `mysql` or `mysql8`; `embedded` (the default) is embedded Postgres |
| `host` | `db.internal` | Default `127.0.0.1` |
| `port` | | Empty is 5432 or 3306 |
| `database` | `moqui` | |
| `schema-name` | | Empty for the default schema |
| `user`, `password` | `moqui`, ... | |
| `sslmode` | | Empty is verified TLS. `verify-full` checks the authority and the name, `verify-ca` the authority only and needs `sslrootcert` (it trusts that file alone, as libpq does; without it the connection is refused), `require` encrypts without checking, and `disable` turns TLS off (for a local dev server only) |
| `sslrootcert` | `/etc/moqui/db-ca.pem` | A PEM file of the authorities to trust instead of the public ones |
| `sslcert`, `sslkey` | `/etc/moqui/db-client.pem`, `/etc/moqui/db-client.key` | PEM files of a certificate this server shows a Postgres server (its chain after it) and of its key, read at the start; keep the key file readable by the server's user alone (one that root owns may be readable by its group too), or the start logs a warning. With `sslmode` `disable` they are an error, since a certificate is shown only over TLS |

With `sslcert` and `sslkey` the server signs in by certificate in place of an unchanging password: in Postgres's
`pg_hba.conf` a line such as `hostssl moqui moqui 10.0.0.0/8 cert` takes a certificate of `ssl_ca_file`'s authority whose
common name is the role, and `password` stays empty. The search database's url takes the same as parameters
(`?sslrootcert=...&sslcert=...&sslkey=...`). A renewed certificate is used from the next start.

On MySQL (`mysql`, `mysql8`) the same `sslmode` and `sslrootcert` apply, and `sslcert` is refused. A conf connection with
no `sslmode` (`database-conf` `jdbc-uri` style) is `verify-full` to a server off loopback and plain to `127.0.0.1`,
`localhost` or `::1`. A MySQL server with no TLS needs `sslmode=disable`, a database extract from it too
(`jdbc_extract`).

`entity-facade@crypt-pass`, made into `seal.json` by `moqui operator init`, is the key of encrypted fields; it moves
with the database in the recovery bundle. The datasource's `password` is a bootstrap secret too, read before the
database opens: give it in the process environment (`moqui_conf__entity_facade__datasource__transactional__password`,
the unit's `Environment=` or a systemd credential) for the first start, then, once unsealed, keep it with `moqui
operator secret put entity-facade/datasource[transactional]@password` (read at the next start) and drop it from the
environment. A datasource's own `inline-jdbc` with `xa-properties` or a `jdbc-uri`,
as a conf from Moqui Java has it, replaces these attributes.

The content datasource has the same attributes ([Content database](#content-database)).

#### The database's role

Give the server a role that owns its database and is nothing more. On Postgres, as an administrator:

```sql
CREATE ROLE moqui LOGIN PASSWORD '...' NOSUPERUSER NOCREATEDB NOCREATEROLE;
CREATE DATABASE moqui OWNER moqui;
-- the content database, when the content datasource has a server or a database of its own
CREATE DATABASE moqui_content OWNER moqui;
-- optional: the Tools app's activity and settings screens show every session of the server
GRANT pg_monitor TO moqui;
-- then in each of the two databases, where they are wanted: extensions that only a superuser makes
\connect moqui
CREATE EXTENSION IF NOT EXISTS vector;
-- counts once the server has it in shared_preload_libraries; the grant is for Reset on Database, Queries
CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
GRANT EXECUTE ON FUNCTION pg_stat_statements_reset TO moqui;
```

The Postgres stacks of `podman/` make the role and its database this way (`podman/postgres-init.sh`), on the first start
of an empty volume.

- The owner makes the tables, the schema that `schema-name` names, and the trusted extensions `pg_trgm` and `unaccent`
  itself. In a database it does not own it needs `GRANT CONNECT, CREATE, TEMPORARY ON DATABASE` and `GRANT USAGE, CREATE
  ON SCHEMA public`.
- Never `SUPERUSER`, `pg_read_server_files`, `pg_write_server_files` or `pg_execute_server_program`: a hole in a query
  is then the database server's host. At start the server warns when the role of a datasource, or of the search
  store's `url`, is a superuser, and goes on.
- `moqui_sql_reader` is optional: a read-only run of the SQL runner takes it when it is there. On a superuser's
  connection such a run is refused without it. Make it before the server's first start, as the tables are made later
  and only the default privileges reach those:

  ```sql
  CREATE ROLE moqui_sql_reader NOLOGIN;
  GRANT moqui_sql_reader TO moqui WITH INHERIT FALSE, SET TRUE;  -- without the options before Postgres 16
  -- in each of the two databases, for what the role makes there from now on
  ALTER DEFAULT PRIVILEGES FOR ROLE moqui GRANT SELECT ON TABLES TO moqui_sql_reader;
  ALTER DEFAULT PRIVILEGES FOR ROLE moqui GRANT SELECT ON SEQUENCES TO moqui_sql_reader;
  ALTER DEFAULT PRIVILEGES FOR ROLE moqui GRANT USAGE ON SCHEMAS TO moqui_sql_reader;
  ```

  In a database that has tables, also `GRANT USAGE ON SCHEMA` and `GRANT SELECT ON ALL TABLES IN SCHEMA` for each of its
  schemas (`public`, `search`).
- Backups and replication of an external server, and the roles they need, are the deployer's.

On MySQL and MariaDB the account is the deployer's too, and the server does not check it: `GRANT ALL PRIVILEGES ON
moqui.* TO 'moqui'@'...'` and the same for the content database, with no global privilege (`FILE`, `SUPER`, `PROCESS`,
`CREATE USER`) and no `GRANT OPTION`. Without `PROCESS` the activity screen shows the account's own sessions.

Each connection to an external database sets the datasource's transaction isolation level for its session: the
`inline-jdbc` `isolation-level`, else the database's `default-isolation-level`, `ReadCommitted` for Postgres and MySQL
in `MoquiDefaultConf.xml`, as Moqui Java does. `None` leaves the server's default (InnoDB's is `REPEATABLE READ`). The
code assumes READ COMMITTED: at REPEATABLE READ or SERIALIZABLE, Postgres fails an `ON CONFLICT` insert whose
conflicting row the transaction's snapshot does not see, and MySQL takes gap locks that two creates of one missing row
can deadlock on. On Postgres a level other than `ReadCommitted` is logged as a warning at startup; the embedded database
does not set it and runs at READ COMMITTED.

### Content database

The stored bytes of files are in a database of their own, apart from the busy business rows. This is the `content`
entity group:

- `DbResource`, `DbResourceFile` and `DbResourceFileHistory`, behind `dbresource://`;
- the content blobs (`ContentBlob*`), which hold every file over 64 KiB;
- the objects, refs and LFS objects of `db` git repositories (`GitObject`, `GitRef`, `GitLfsObject`; a repository on disk
  has rows of the last too, and the content in its directory).

Mail attachments, chat files, call recordings, voicemail, drives, wiki pages and other content files are all
`dbresource://` files, so they are all in it. The rows that point at a file keep only its location.

Only the resource implementations (`dbresource://`, the blob store, git) read and write these entities. Code everywhere
else uses `ec.resource`. No foreign key or view-entity crosses between the content database and the main one.

| `entity-facade/datasource[content]@database-conf-name` | Where the content database is |
|---|---|
| empty, embedded transactional database (default) | the database its `database` names (`moqui_content`) in the embedded cluster |
| empty, external transactional database | the transactional database itself, with no second database |
| `postgres`, `mysql` or `mysql8` | its `database` on that server |

For a server of its own, set its `host`, `port`, `user`, `password`, `sslmode`, `sslrootcert`, `sslcert` and `sslkey`
(`moqui_conf__entity_facade__datasource__CONTENT__host` and the rest). Each one left empty takes the transactional
datasource's. So setting only `moqui_conf__entity_facade__datasource__CONTENT__database_conf_name=postgres` puts the
content in a `moqui_content` database on the transactional server, which must exist. Its `schema-name` names a schema,
as the transactional one's does.

One transaction spans both databases, as Moqui Java's transaction spans every datasource, but without two-phase commit:

- **Commit order**: the content database commits first, then the transactional one. A failure between the two commits
  leaves a file that no row names (a blob of it goes in the blob cleanup), never a row naming a file that is not
  there.
- **Rollback**: a rollback, or an error in either database, rolls back both.
- **The edge case**: a file deleted in a transaction whose transactional commit then fails stays deleted.

Each transaction can hold a connection to each database, so the content pool is the size of the transactional one (90).
Its 82 ordinary connections (8 are reserve) hold the request and service workers' (16 + 22) × 2, one agent worker and a
connection for each streamed download reading a window at once (the `webroot` webapp's `transfer-workers`, 4): 81.
On an external Postgres the content shares the transactional database and its pool, so the server sees about 90
connections, within its default `max_connections` of 100 with a few left for other clients. When
the content shares an external transactional database, that pool holds the same 71. The embedded cluster makes room for
both pools. Startup refuses a pool too small for the workers, and warns about one too small for the downloads' reads,
which then read fewer at once.

**The agent runs that work at once** on a server are `llm-facade/limits@max-concurrent-runs`, 8, on the shipped pools, the dev
conf's too: a manager and its three workers, twice. A run holds no connection while its model answers, so the pools keep none for
each; a smaller pool serves as many as leave one ordinary connection when every request, service and agent worker and every
download read holds one (`pool-maxsize` less the reserve, less 38 and 5 with the shipped workers: 39), and the log says at the start
when that is fewer than the conf asks for. A run past them waits in line. A cluster of servers shares the content database as it shares the
transactional one, so it needs both external.

### Search

Search runs on Postgres by default: tables in the `search` schema of the entity database, or a dedicated embedded
cluster when the entity database is not Postgres. OpenSearch is optional:

- set `moqui_conf__search_facade__backend=opensearch`, and `search-facade/cluster@url` (default `http://127.0.0.1:9200`), plus
  `search-facade/cluster@user`, `search-facade/cluster@password` and `search-facade/cluster@index-prefix` as needed;
- `./moq opensearch-download` installs OpenSearch in `runtime/opensearch`;
- the server starts that install and stops it on shutdown when `search-facade/cluster@url` is on this host, nothing answers
  there, and there is no pid file. `moqui_conf__search_facade__cluster__run=false` (or `--no-run-es`) turns that off;
- `./moq opensearch-start` and `opensearch-stop` run it as a daemon with a pid file.

### Object stores

An application's services can keep files in a directory of the server or an S3 bucket by a named profile
(`org.moqui.storage.ObjectStoreServices`). None ships; add one in the instance's conf, with the keys from the environment or
a sealed setting:

```xml
<resource-facade>
    <object-store name="media" url="s3://example-media?region=eu-central-1" prefix="moqui/"/>
    <object-store name="scans" url="file:///srv/moqui/scans"/>
</resource-facade>
```

- An S3-compatible server is `endpoint`, on a private address only with `allow-private-network="true"`.
- A bucket needs a lifecycle rule that aborts incomplete multipart uploads after some days: an upload nobody completes or
  aborts is stored, and paid for, until then. A `file:` store removes such uploads after 7 days.
- A cluster's `file:` store is a directory that all its members share.
- Neither is in the backups below: back the directory or the bucket up by its own means.

### Folders of the server

Files can stay in a folder of the server, or on a share mounted there, and be used as a drive's
([Revision-Management, Folders of the server](data/Revision-Management.md#folders-of-the-server)). Each folder is a named
element of the instance's conf; none ships:

```xml
<resource-facade>
    <disk-root name="video" path="/srv/video"/>
    <disk-root name="photos" path="/mnt/nas/photos" read-only="false"/>
</resource-facade>
```

- From the environment: `moqui_conf__resource_facade__disk_root__photos__path=/mnt/nas/photos` and
  `moqui_conf__resource_facade__disk_root__photos__read_only=false`.
- `name` (letters, digits, `-` and `_`, at most 63) is what drives keep, so it stays the same when the folder moves; `path` is
  absolute; `read-only` is true unless it is set to `false`.
- The server's own user reads the folder, and writes it where it is not read only. A container mounts it as a volume.
- An administrator then makes a drive on it (`FileServices.create#Drive`, `storage` `disk`, `rootLocation`
  `disk://photos/family`). Everyone the drive is shared with reads what is there, so name the folder meant, never `/` or a home.
- A single drive can be made on a directory by its path instead, with no conf (Commons › Files › Drives, **Add a directory**;
  `DATABASE_ADMIN`).
- In a cluster each member needs the folder, the same files at the path its own conf has. A member without it answers "This
  storage is not available here".
- It is not in the backups below: back it up by its own means.

### Snapshots

`./moq save-db [name]` writes the embedded database to `runtime/save/<name>/moqui.dump`, and the content database beside
it to `moqui_content.dump`. It also writes the OpenSearch data when there is any. `./moq reload-save [name]` empties the
database and restores that save. `./moq load-save -n <name> [types]` resets the instance data as `clean-dev` does,
leaving the cargo artifacts alone, then loads and saves. Stop the server before a restore. These work on the embedded database only; an external database has its own tools.

### Backups

The job `backup_EmbeddedDatabase_daily` backs up the embedded clusters while the server runs. It is paused in the seed
data; set it running on System › Operations › Jobs, or with `moqui_conf__database_backup__scheduled=true`, which each boot applies
(`false` pauses it). It runs daily at 02:00 and keeps 7 daily, 5 weekly and 12 monthly archives, and every yearly one,
in `runtime/db/backup`, or the directory in `database-backup@dir`. `database-backup@cron` sets the job's cron expression at
each boot, such as `moqui_conf__database_backup__cron="0 0 5 * * ?"` for 05:00 in the instance's time zone; the Jobs
screen does not edit this seed job's schedule.

- **Failure alerts**: set the secret `database-backup@alert-webhook` to a public HTTPS URL to receive a JSON POST
  with `event` set to `backup_failed`, the `backupErrors` count and a `mirrorFailed` flag. Empty disables delivery.
  The sender follows no redirects and waits up to five seconds for a 2xx response. Diagnostics stay on the server.

- **Telemetry rows left out**: a dump keeps the definitions of the bulk telemetry tables (`search.otel_spans*`,
  `otel_logs*`, `otel_metrics*`, `browser_replays*`) and none of their rows, as they are kept only days and can be most of
  the database. `database-backup@exclude-table-data` sets other `pg_dump --exclude-table-data` patterns, comma-separated,
  or `none` to dump every row. A physical backup copies every table.

- **Modes**: `backupMode=dump`, the default, writes a `pg_dump` file of each database: `moqui-<stamp>-d.dump` and
  `moqui_content-<stamp>-d.dump`, with the same stamp. `incremental` takes `pg_basebackup` fulls and block
  incrementals of the whole cluster, both databases in one copy. Each incremental is taken from the generation's full;
  with `chainIncrementals=true` it is taken from the archive before it, which holds only a day's changed blocks.
- **Sealed dumps**: with `database-backup@recipient` set to an age recipient (`age1...`, from `age-keygen`, or
  `age1pq1...`, the hybrid post-quantum MLKEM768-X25519 recipient that `age-keygen -pq` of age 1.3 and later makes),
  each dump is sealed to it as `pg_dump` writes it, `moqui-<stamp>-d.dump.age`, and only the sealed bytes reach the disk: a backup
  directory that another system copies holds no plain copy of the database. A recipient that does not parse fails the
  backup. A physical backup is not sealed. `moqui save-db <cluster> <file>.dump.age --recipient age1...` seals the same
  way. Keep the identity off the server and apart from the backups: without it they do not restore. A dump sealed to
  an `age1...` recipient is read by whoever breaks X25519 while the dump is still kept; prefer `age1pq1...` for
  backups kept for years (it needs age 1.3 or later to restore by hand). An encrypted
  mirror seals such a dump again, to its own recipient, so its copy needs both identities; with this set, leave
  `mirrorEncrypt` off.
- **Mirror**: set `systemMessageRemoteId` (the seed job's is `EmbeddedDbBackup`) and on that remote `sendUrl`, the
  user, and a password or key. A remote marked `disabled` receives nothing. A mirror host on this machine or the
  private network (a LAN backup server) needs the remote's `allowPrivateNetwork` set to `Y`; empty is `N` on a
  production instance, and a link-local or metadata address is refused always. The seed `EmbeddedDbBackup` remote is
  not changed from System › Integrations, so set it with a data file of your runtime component, loaded with
  `moqui load` (`<moqui.service.message.SystemMessageRemote systemMessageRemoteId="EmbeddedDbBackup"
  sendUrl="backup.lan" username="backup" allowPrivateNetwork="Y"/>`), or in Tools › Data as an administrator. The remote directory or key prefix is its message type's `sendPath`. Only the archives
  the remote lacks are sent; a promotion is a rename there, and an archive the ladder drops is deleted there. An
  incremental whose parent a promotion renamed is sent again (over plain SFTP only its `moqui-backup.txt`), so every
  copy names its parent as it is now called. A run that cannot read the backup directory says so as an error and deletes
  nothing on the remote. With `incremental` and `chainIncrementals`, a night sends one
  incremental. Two job parameters shape it:
  - `mirrorTransport`: `sftp` or `s3`. Empty picks `s3` for a `sendUrl` of `s3://<bucket>`, else `sftp`. For S3 add
    `?region=<region>` (default `us-east-1`) and, for a store other than AWS (MinIO, R2, B2),
    `&endpoint=https://<host>`; the username is the access key, the password the secret key. An `http://` endpoint is
    taken only on an instance that is not production, for this machine or a store on the private network.
  - `mirrorEncrypt`: `true` seals each archive to `mirrorRecipient`, an [age](https://age-encryption.org) recipient
    (`age1...`, from `age-keygen`, or the hybrid post-quantum `age1pq1...`, from `age-keygen -pq`), before it leaves
    the server, which holds no key that reads it; keep the identity (`AGE-SECRET-KEY-1...`, or
    `AGE-SECRET-KEY-PQ-1...`) off the server. Off by default.

  | | plain | encrypted |
  |---|---|---|
  | `sftp` | files and directories as they are | `<name>.age`, `<name>.tar.gz.age` |
  | `s3` | `<name>`, `<name>.tar.gz` | `<name>.age`, `<name>.tar.gz.age` |

  A `.tar.gz` holds the backup directory's contents at the top. Changing `mirrorEncrypt` sends every archive again in
  the new form and leaves the old-form objects alone.
- **Restore**: restore a dump with `moqui load-save` while the server is stopped. On a runtime whose seal does not open by
  itself run it at a terminal, where it asks for the passphrase or the recovery shares ([Sealed start](#sealed-start)), as
  `moqui save-db` does; a scheduled one needs an automatic method. What it makes is `moqui_app`'s,
  whoever owned it in the dump. A dump has no grants and no `pg_stat_statements`: the cluster gives its read-only role
  what a restore makes, and the next start makes the extension. On another Postgres `pg_restore --no-owner` takes the
  dump as [the role that owns the database](#the-databases-role). `load-save` also restores the content dump
  of the same name beside it (`moqui_content-<stamp>-d.dump` for `moqui-<stamp>-d.dump`). A sealed dump takes
  `--identity <file>` (or `-` for stdin), the identity of its recipient; each sealed dump is decrypted whole into an
  owner-only file under `runtime/db` before anything is restored, and that file is deleted after. A physical backup is put
  together with `pg_combinebackup`: the full, then each incremental in order up to the one restored (each names its
  parent in `moqui-backup.txt`). An encrypted archive is decrypted first: `age -d -i key.txt <name>.age > <name>`, or for a directory
  `mkdir <name> && age -d -i key.txt <name>.tar.gz.age | tar xz -C <name>` (`tar xz` alone for a plain `.tar.gz`).
  A restore brings back what was revoked since the backup (sessions, keys, app passwords, links, disabled accounts): after
  one, before the server is opened, run `moqui operator end-links --keys --apps --phones --reason TEXT` and disable again
  the accounts closed since. With no option it ends sessions, links, codes and invitations only, and a key, app password
  or phone that was ended since the backup goes on working. The options cost people new keys, app passwords and phone
  registrations ([ending what was given out](#ending-what-was-given-out) says which). On a copy made for a test server
  add `--agents --jobs` too, which pauses both.
- **Not included**: `.env` and the field-encryption key are not in the archive. Keep them with the backup. Nor are git
  repositories on disk (kind `local` and `remote`, in `runtime/git` or a directory of `git-server` `repository-roots`), with
  their large files (`lfs/objects` in each): back up these directories by your own means, after the database each time, and
  restore both. Then `moqui operator git-lfs check` names each large file that is missing or damaged
  ([Git-Hosting, Where large files are](interfaces/Git-Hosting.md#where-large-files-are)). A server that starts without the disk
  of its repositories refuses them, collects nothing of them, and logs an alert
  ([When a disk is not there](interfaces/Git-Hosting.md#when-a-disk-is-not-there)).

The details are in [plans/archive/PostgresBackup.md](../plans/archive/PostgresBackup.md). The job does not back up an
external database. `org.moqui.admin.BackupServices` reads the job's runs and the archive directory for an application's
backup screen (IronStone Admin › Data › Backups): coverage as the runs recorded it, the archives as names and sizes, and
a backup asked for now with the job's own parameters ([Attack-Surface](security/Attack-Surface-Admin.md)).

## Shared runtime (~/.mr-moqui)

On macOS and Linux, `moqui install` installs the running binary and its embedded files under
`~/.mr-moqui`. Add that directory to PATH and run `moqui --installed` from any directory. The
installation has the same layout as an unpacked runtime archive. One directory holds its binary,
configuration, components, and instance data. Set `MOQUI_SHARED_RUNTIME` to another absolute
directory or to `off` to disable it.

`moqui install --from DIR` copies a runtime or unpacked archive, including its top-level
`MoquiConf.xml`. With no instance conf the usual development conf applies. Conflicting files are
listed before installation; use `--force` to replace them. A symbolic link in the source is left
out with a warning. Each install writes `.install-manifest`, the definition files it installed,
and the next install removes the ones its source no longer has (a file changed since it was
installed is listed as a conflict first). Instance data is never removed. `.install-version`
records the binary; a `moqui --installed` run by another binary logs a warning at boot.

`--with-data` also copies instance data and secrets, and refuses while the source's server or
embedded Postgres is running (a live `postmaster.pid`). The machine's own identity in a cluster
or an edge link (`db/instance_id`, `db/edge_member_key`) is left out and made new; `.env` and the
certificate keys are copied, with a warning, so the copy has the source's secrets and TLS
identities. The dev CA signing key stays on the original machine.

### Where runtime files come from

- **`moqui --installed`** (the first argument): `~/.mr-moqui` *is* the runtime, used exclusively.
  Files come from that directory, then from the binary for any it does not have. Nothing is read
  from the working directory or `MOQUI_RUNTIME`. This is by design for production systems and
  desktop installs, so there is one place the runtime's files come from. The boot logs
  `Runtime: installed at <dir> (moqui install); files come from here and the binary`.
- **Without `--installed`**: the runtime is the one found from the starting directory or set by
  `MOQUI_RUNTIME`. Its files on disk come first, then the files built into the binary, then the
  `components/` and `conf/` of `~/.mr-moqui` for what neither has (a shared add-on component; the
  dev CA in `~/.mr-moqui/cert/dev-ca` is read the same way, after the runtime's own). A stale
  shared copy never overrides the runtime or a newer binary. The boot logs `Runtime: <dir>;
  missing files from the binary, then <~/.mr-moqui>` when the shared directory is there.

The database, log, instance conf, environment and server identities always belong to the
runtime itself. `moqui embedded diff` shows the files that differ from the binary, naming the
local or the shared runtime. `moqui install` and `moqui --installed` run on macOS and Linux. On Windows the same
directory (`%USERPROFILE%\.mr-moqui`) holds the shared dev CA that `moq.cmd trust-dev-cert` establishes; a checkout
otherwise keeps its own runtime.

## HTTPS, ports and proxies

### Ports

A server opens HTTPS (8443) and SSH (2222) and nothing else by default ([plan](../plans/archive/Runtime-Config.md), §3.9):
each other listener is turned on by its switch, in the conf beforehand or while it runs (System › Conf › Services and
ports, `moqui operator listener`). A firewall in front opens 8443, and 2222 to whoever uses SSH.

| Port | Listener | Default | Properties |
|---|---|---|---|
| 8080 | HTTP | Off (`http-listen-enabled` false); on, every address. For a proxy or load balancer that speaks plain HTTP to the server | `webapp-list/webapp[webroot]@http-listen-enabled`, `webapp-list/webapp[webroot]@http-listen-port`, `webapp-list/webapp[webroot]@http-bind` |
| 8443 | HTTPS, certificates from `runtime/cert`; HTTP/2 or HTTP/1.1 by ALPN, and gRPC over HTTP/2 when a gRPC service is on | On, every address (on 127.0.0.1 in the dev conf): dev makes its own certificate, any other instance a self-signed one until a certificate is installed or set up with ACME | `webapp-list/webapp[webroot]@https-listen-enabled`, `webapp-list/webapp[webroot]@https-listen-port`, `webapp-list/webapp[webroot]@http2` |
| 4317 | Dedicated gRPC | Off (`grpc-listen-enabled` false): the gRPC services answer on the HTTPS port; on, opened while a gRPC service is enabled | Webroot `grpc-listen-enabled`, `grpc-listen-port`, `grpc-listen-bind` |
| 8444 | Cluster: TLS with the cluster certificate, client certificate required; gRPC on HTTP/2, or HTTP/1.1 | `auto`: open only while another member with the same session key and cluster certificate is live in the member table, every address | `cluster-member@listen` (`auto`, `on`, `off`), `cluster-member@https-port`, `cluster-member@bind-address`, `cluster-member@protocol` |
| 2222 (`ssh-server@port`) | SSH: SFTP, git, admin shell, the apps (`ssh -p 2222 john.doe@localhost` in dev) | On, every address, `ssh-server@access` `open`; on 127.0.0.1 in the dev conf; off on the desktop node, and on 127.0.0.1 once turned on | `ssh-server@enabled`, `ssh-server@port`, `ssh-server@host`, `ssh-server@access` |
| 2525 (`smtp-server@listen-port`) | Inbound SMTP behind a mail gateway ([Mail-Inbound](interfaces/Mail-Inbound.md)) | Off (`smtp-server@enabled`); Maximal and Enterprise only | `smtp-server@enabled`, `smtp-server@listen-port`, `smtp-server@listen-host` |
| 10000 (`media-server@port`, UDP) | Call media: every browser leg of a call through the SFU ([WebRTC](interfaces/WebRTC.md)); with `media-server@cascade-enabled`, the relay links between the media nodes of a call too, so the nodes must reach each other's | Off (`media-server@enabled`); Maximal, Enterprise and Debug only | `media-server@enabled`, `media-server@port`, `media-server@host`, `media-server@public-address`, `media-server@cascade-enabled` |
| `media-server@tcp-port` (TCP) | ICE-TCP, for browsers that cannot reach the UDP media port ([TURN](interfaces/TURN.md)) | Off (empty) | `media-server@tcp-port` |
| 3478 (`media-server/turn-server@port`, UDP and TCP), `media-server/turn-server@tls-port` (5349 by convention), 443 on `media-server/turn-server@tls443-host`; `media-server/turn-server@relay-ports` (UDP) | The embedded TURN server and its relays ([TURN](interfaces/TURN.md)) | Off (`media-server/turn-server@enabled`) | `media-server/turn-server@enabled`, `media-server/turn-server@port`, `media-server/turn-server@tls-port`, `media-server/turn-server@tls443-host`, `media-server/turn-server@host`, `media-server/turn-server@relay-ports` |
| 5060 (`sip-server@port`, UDP and TCP), `sip-server@tls-port`; `sip-server@rtp-ports` (UDP) | SIP trunks, desk and soft phones (the registrar, with `sip-server/registrar@enabled`; `sip-server@tls-port` 5061 and `_sips._tcp` for remote phones), and the RTP of phone legs ([SIP](interfaces/SIP.md)) | Off (`sip-server@enabled`); Maximal, Enterprise and Debug only | `sip-server@enabled`, `sip-server@port`, `sip-server@host`, `sip-server@tls-port`, `sip-server@tls-host`, `sip-server@rtp-ports`, `sip-server@rtp-host`, `sip-server@public-address` |
| `xmpp-server@s2s-port` (5269) | XMPP federation, other servers' streams with STARTTLS ([XMPP, Federation](interfaces/XMPP.md#federation)) | Off (`xmpp-server@s2s-enabled`, while XMPP is on); Maximal, Enterprise and Debug only | `xmpp-server@s2s-enabled`, `xmpp-server@s2s-port`, `xmpp-server@s2s-host` |
| `edge@xmpp-s2s-port` (5269) | On an edge node, XMPP federation for its paired nodes' domains ([XMPP](interfaces/XMPP.md#federation-behind-an-edge-node)) | Off (empty) | `edge@xmpp-s2s-port`, `edge@xmpp-s2s-host` |
| `xmpp-server@port` (5222), `xmpp-server@tls-port` (5223) | XMPP clients, STARTTLS and direct TLS with ALPN `xmpp-client` ([XMPP](interfaces/XMPP.md)); the WebSocket is on the HTTP listener (`/xmpp-websocket`) | Off (`xmpp-server@enabled`); Maximal, Enterprise and Debug only | `xmpp-server@enabled`, `xmpp-server@domain`, `xmpp-server@port`, `xmpp-server@host`, `xmpp-server@tls-port`, `xmpp-server@tls-host` |

XMPP clients find the server by DNS: `_xmpp-client._tcp.<domain>` (5222, STARTTLS) and `_xmpps-client._tcp.<domain>`
(5223, direct TLS, XEP-0368), both at the host's name; the certificates in `runtime/cert` must cover the domain,
`rooms.<domain>` and `upload.<domain>` (a wildcard of the domain does). With federation on, `_xmpp-server._tcp.<domain>`
names the host and `xmpp-server@s2s-port` (5269), and other servers check the certificate for the domain (a public CA's,
for SASL EXTERNAL; without one they fall back to dialback, which `s2s-require-valid-certs` on their side refuses).

`/health` answers `{"ready":true}` to loopback and to the addresses in `webapp-list/webapp[webroot]@status-ips`, and 404 to everyone else.
Through a reverse proxy whose client-ip header is believed, the client it names must be in `webapp-list/webapp[webroot]@status-ips` too:
list a monitor that probes through the proxy, or have it probe the port directly.
While no believed `client-ip-header` names its client, a request a proxy passed on (one with an `X-Forwarded-For`,
`Forwarded` or like header) is answered 404, wherever the proxy is: set the header, and list the monitor, for `/health` or
`/metrics` through that proxy. Never list the address of a proxy, or of a container network's bridge: every client behind
it has that address, and a proxy or a port mapping that adds no header does not show that it passed a request on.
`/status` is answered by the same rule.

The gRPC listener (webroot `grpc-listen-port`, default 4317, at `grpc-listen-bind` or the web bind address) and the edge tunnel
ports (`edge@ssh-tunnel-port`, `edge@xmpp-port`, `edge@xmpp-tls-port`) also open only when they are configured, and each
opens and closes while the server runs.
A test (`the_default_conf_opens_only_https_and_ssh`, `crates/moqui-devkit/src/runtime_conf_tests.rs`) keeps the
default conf so.

Before the database opens, a start checks every port it will bind, over TCP or UDP as the listener uses it, and logs
`Ports checked free: …`; a busy port is a warning naming the process that holds it, and the start goes on. HTTP, HTTPS,
SSH and the cluster port try a busy port anyway when they open: their row says it failed, naming the holder, and it is
tried again every 30 seconds. One of the other listeners with a busy port is left out. When the server is ready it logs
one report: the instance purpose, every listener and its address (or why it is off, failed or skipped; a member alone
under `cluster-member@listen="auto"` says "off: no other member" for its cluster port), every integration, the tool
factories, and what the build leaves out. The report is a warning when something that was configured did not start.
The instance purpose also has a line of its own once the properties are set (`Instance purpose dev (from the conf),
node role all`).

### TLS versions and key exchange

The HTTPS listener speaks TLS 1.3 and TLS 1.2, and in TLS 1.3 prefers the hybrid post-quantum key exchange
X25519MLKEM768 (rustls's `prefer-post-quantum`), as the framework's own TLS clients and other listeners do: a
recorded session then needs both X25519 and ML-KEM-768 broken to be read later. TLS 1.2 has no hybrid key exchange;
`moqui_conf__webapp_list__webapp__WEBROOT__tls12=false` refuses it, on TURN's and XMPP's TLS too, once no client
needs it. It does not change the SMTP listener's STARTTLS, which other mail servers use, nor the edge and manager links,
whose two ends are this program and settle on TLS 1.3.

### HTTP/2

The HTTPS listener offers HTTP/2 and HTTP/1.1 by ALPN, so browsers and other clients that speak HTTP/2 use it; the
plain HTTP listener is HTTP/1.1 only. `moqui_conf__webapp_list__webapp__WEBROOT__http2=false` keeps HTTPS to HTTP/1.1.

- **WebSockets** (`/notws`, `/callws`, `/termws`, `/xmpp-websocket`) open on an HTTP/2 connection by extended CONNECT
  (RFC 8441), or on a connection of their own over HTTP/1.1, as the client chooses.
- **gRPC.** When the OTLP/gRPC receiver or the PASS authority's gRPC is on, the HTTPS listener takes their calls over
  HTTP/2 too, so a client uses the HTTPS port; the dedicated port, 4317, is off unless `grpc-listen-enabled` is true.
- **Limits.** One HTTP/2 connection carries at most `webapp-list/webapp[webroot]/web-protection/connections@http2-max-streams` (100) requests at once. One with no
  request for `webapp-list/webapp[webroot]/web-protection/connections@header-timeout` (30 seconds) is closed with a GOAWAY, as an idle HTTP/1.1 connection is closed,
  and so is a client's connection when web protection refuses that client.
- **Slow readers.** A connection whose client takes nothing of a response for `webapp-list/webapp[webroot]/web-protection/connections@write-timeout` (60 seconds) is
  closed, a WebSocket's included; a download that keeps moving is not. A WebSocket keeps its connection's place in
  `webapp-list/webapp[webroot]/web-protection/connections@max` and web protection's `max-per-client` until it closes.
- **Behind a proxy**, HTTP/2 is between the client and the proxy; the proxy may reach the server over HTTP/1.1 or, on
  the HTTPS port, over HTTP/2 (gRPC through a proxy needs HTTP/2 to the server).

### Certificates

Certificates are looked up by the requested domain in `runtime/cert` (git-ignored), in any of these layouts:

- nginx-proxy's `<domain>.crt` and `<domain>.key` (`dhparam.pem` files are ignored);
- certbot's or acme-companion's `<domain>/fullchain.pem` and `privkey.pem`;
- mkcert's `<domain>.pem` and `<domain>-key.pem`.

A subdomain falls back one label up only: first to `_wildcard.<parent>` (mkcert), then to `<parent>` (nginx-proxy).
After that, `default` serves any other name. A domain with no certificate gets a refused handshake. The files are read
again within seconds of a change, so a renewal needs no restart.

In dev (`moqui_conf__instance__purpose=dev`), an empty certificate directory gets two leaves with one key. `localhost`
names only `localhost` and is served when the client asks for that name. `default` also names 127.0.0.1 and ::1 and is
served when the client sends no name, as for `https://127.0.0.1:8443`. gRPC clients built on BoringSSL (grpcio, so
the Python, Ruby, PHP and C++ OTLP exporters) refuse an address under the intermediate's IP constraints, so point them
at `https://localhost:8443`. The server sends a leaf with its constrained signing intermediate. The public root is
`cert/dev-ca/ca.crt`. An issuer made before 2026-11-25 lacks the authority key identifier that Python's strict
verification wants: `moqui dev-cert --rotate`, then `./moq trust-dev-cert`.
Run `./moq trust-dev-cert` once per user (`moq.cmd trust-dev-cert` on Windows) to establish the shared issuer and
trust the root in the macOS login keychain, the Windows current-user root store, or Linux browser NSS stores
(`~/.pki/nssdb` for Chromium and Chrome, their snap and Flatpak stores, and Firefox's profiles). Firefox on macOS
and Windows keeps its own store. A system-store client on Linux can use
`curl --cacert runtime/cert/dev-ca/ca.crt https://localhost:8443/health` or `--system` trust.
Use `--untrust` at the same scope to remove trust; with the shared root gone, it removes every root named
`MR Moqui development root`. On Windows, `--system` writes the local-machine root store and needs an elevated
shell, and adding a root asks for confirmation. Clients that take a CA file still use `runtime/cert/dev-ca/ca.crt`.
The host's own clients (`moqui tui --server`, the devtools commands) trust the dev root only for loopback names,
and only a `ca.crt` the current user owns that no other user can write.

The root is valid ten years and its key is dropped once it signs the intermediate; the intermediate, whose key stays in
`~/.mr-moqui/cert/dev-ca/signer`, is valid two years. `moqui dev-cert --rotate` makes a new root and intermediate and
new leaves; run `./moq trust-dev-cert` again to trust the new root (it removes the old one). Managed leaves renew within
30 days of expiry, at boot and once a day while a dev server runs. A dev server that finds the self-signed pair of a
build before the dev CA in `cert/localhost.*` and `cert/default.*` moves it aside into `cert/replaced-<time>` and issues
managed leaves, at its start and at the daily check, once there is a shared CA (`./moq trust-dev-cert`). Any other
unmanaged `localhost` or `default` identity, and an older pair while there is no shared CA, keeps being served, and
`./moq trust-dev-cert` stops naming the fix: `moqui dev-cert --replace` (`./moq moqui dev-cert --replace` in a checkout)
moves the pair aside the same way and issues a managed leaf. The two leaves share one key, `cert/localhost.key` and
`cert/default.key`, files of mode 0600 like the self-signed one's and never a secret of the seal: the intermediate's key
is a file too and can sign another leaf for the same names, and a dev seal's key is in `.env`. Removing `runtime/cert`
resets the leaves, and so does a lost key, such as after `./moq clean-dev`: the next start issues new ones.

**The self-signed certificate** ([plan](../plans/archive/Runtime-Config.md), §3.3). Outside dev, with HTTPS switched on, the
server makes a self-signed one in `runtime/cert`, `self-signed.crt` and `self-signed.key` (a
new P-256 key, mode 0600), at the start or when HTTPS is turned on while it runs; with HTTPS off it makes none. It
names `localhost`, 127.0.0.1 and ::1 alone (no name the server serves, nor the machine's own: a scan of the address
learns none, so an origin behind a CDN or an edge node stays unlinked to its domain),
is valid a year, and is made again within 30 days of its end, and again if its files are deleted, by a check once a day
while HTTPS stays on. The HTTPS listener serves it at once, for every name and for a client that sends none, so setup
and health checks need no HTTP port; browsers warn of it, and the System home lists it under Needs attention with a
link to Certificates. Put a certificate in `runtime/cert`, or set a name up with ACME (below), and it gives way within
seconds, without a restart: each name then gets its own certificate and a name with none gets a refused handshake, as
before, while a client that sends no name (a health check or monitor that connects by IP address, `curl -k
https://127.0.0.1:8443/health`) still gets the self-signed one, unless a `default` pair is there for it, and so is
shown none of the names of your certificates. It stays, renewed while HTTPS is on, and serves every name again if the
other certificate goes; one deleted is made again. A certificate directory that takes no write (a read-only mount of a
Kubernetes secret) gets none: that is logged once, and a client that sends no name is refused there unless a `default`
pair answers it. A server behind a proxy that ends TLS sets `webapp-list/webapp[webroot]@https-listen-enabled` to `false`,
and so makes none. Two production instances on one host now both try 8443: the second gets a Failed HTTPS row on
System Home until its `https-listen-port` is changed or its HTTPS turned off. It is not made while a certificate file is there and none loads (an ACME certificate
before its key is held from its row, a broken file): the listener stands by for that one. It is never served by XMPP,
TURN or SMTP or on gRPC's own port (plain h2c beside it as with no certificate, and only a certificate of its own over
TLS there), it is not in the certificate expiry readings and alert, and an edge node does not pair with it: an edge node whose only
certificate is the self-signed one takes no links until it restarts with another. With no certificate at all (the
self-signed one could not be written, or a certificate there does not load) the HTTPS listener does not start until a
name is set up with ACME or a certificate is added (seen within seconds, without a restart); HTTPS switched on
(`webapp-list/webapp[webroot]@https-listen-enabled`, the default) with no certificate does not fail the start.

**System › Certificates** lists the names this node answers (its own host, its sites' hosts, the SMTP host, the XMPP
domain, an edge node's terminate hosts, the files in `runtime/cert`) and the certificate each is served: its issuer,
its expiry and its file. A name with none gets the self-signed certificate while it is in use, marked as such, and no
HTTPS once a certificate is there; the screen says whether the self-signed one is in use, or answers only clients that
send no name.

**From ACME.** Set up with ACME, on that screen, gets a name's certificate from an ACME authority: Let's Encrypt
(`acme@directory-url`), its staging directory for a first try, or any other authority's directory URL. Nothing is ever
asked for a name nobody set up there.

- **The challenge** is TLS-ALPN-01 on the HTTPS listener: the authority connects to the name on port 443, so 443 must
  reach the listener (a port forward to 8443, the systemd drop-in below, or an edge node). No port 80 is needed.
  Set up first checks that the name's DNS has an address and that 443 there reaches this node; a router that cannot
  connect to its own public address fails the check, and the screen offers to order without it. The check takes up
  to about 20 seconds, and the screen waits for it.
- **The first certificate.** A node that serves the self-signed certificate answers the challenges with it running,
  and serves the name's own certificate in its place once the order has written it. A node with no certificate at all
  starts its HTTPS listener when a name is set up (on any member of its cluster), and for the length of a check. Until
  a certificate is there it answers only the challenges of names set up and refuses every other handshake, and serves
  once one is there. An edge node that started with no certificate but the self-signed one, or with HTTPS off, takes
  no links either: restart it once it has one.
- **Behind an edge node.** For a passthrough host the challenge goes down the tunnel untouched, so the local node sets
  the name up on its own Certificates screen and gets its own certificate. For a terminate host the edge node sets it
  up on its own screen.
- **Files.** The certificate is written as `runtime/cert/<name>/fullchain.pem` and `privkey.pem` (certbot's layout),
  with a `.moqui-acme` marker; a `<name>/` directory another tool wrote is never written over. Another file pair for
  the name (`<name>.crt`) is served before it.
- **Renewal.** The `renew_AcmeCertificates_daily` job, paused until a name is set up, renews each name set up there
  when a third of its certificate's life is left. A failure shows on the screen and on the System home with the
  expiry. Stop renewing and Remove are on the screen.
- **Cluster.** One member orders a name at a time (a lock row whose 15-minute lease is by each member's clock, so the
  clocks must agree); the challenge and the certificate are rows, the key encrypted, so any member answers the
  challenge and every member writes its certificate file and holds its key within a minute. The key is served from
  its encrypted row and never written to `runtime/cert` (a `privkey.pem` an earlier build wrote is removed).
- **Account.** The account key is derived from `acme@account-key`, a secret generated into the `SecretValue` table on
  first use, which the members of a cluster share in their database. For a company's own authority,
  `acme@directory-ca` names the root its HTTPS is checked against.
- **Not built:** HTTP-01 (port 80), DNS-01 and so wildcard names.

### Listen ports and URL ports

`webapp-list/webapp[webroot]@https-listen-port` is the port the server binds. `webapp-list/webapp[webroot]@https-port` is the port clients see in generated URLs
and https redirects; empty is 443, as in Moqui Java. To make generated URLs use https, set `moqui_conf__webapp_list__webapp__WEBROOT__https_enabled=true`.
Left false, the URLs follow the listeners ([plan](../plans/archive/Runtime-Config.md), §3.9): while plain HTTP is off and HTTPS
on, as by default, an http:// URL would reach nothing, so the URLs (in mail, notifications, a render with no request)
are https at `https-host` (else `http-host`) on `https-port`, else the HTTPS listener's own port (8443); only
`https-enabled` makes the server redirect a page asked for over http by GET, and refuse anything else over http (a
transition, a REST call, a write) with 403, so a program with the wrong scheme fails at once. Script servlets (the PASS
and Smithy APIs) and paths with a filter are held to it too, but for a request from the server's own machine that comes
by no proxy that names a client ([Web-Scripts](interfaces/Web-Scripts.md)).

| Clients reach the server | Set |
|---|---|
| Directly on 8443 | `moqui_conf__webapp_list__webapp__WEBROOT__https_enabled=true`, `moqui_conf__webapp_list__webapp__WEBROOT__https_port=8443` |
| On 443, through a port redirect or a proxy | `moqui_conf__webapp_list__webapp__WEBROOT__https_enabled=true`; leave `webapp-list/webapp[webroot]@https-port` empty, or with `--https-port N` in the start command set `moqui_conf__webapp_list__webapp__WEBROOT__https_port=443` |
| On 443, which the server binds itself | `moqui_conf__webapp_list__webapp__WEBROOT__https_enabled=true`, `moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port=443`, and the capability to bind it (below) |

A firewall redirect from 443 to 8443 (nftables or iptables) keeps the server unprivileged. To bind 443 directly under
systemd, add a drop-in `/etc/systemd/system/moqui.service.d/https-443.conf`:

```ini
[Service]
AmbientCapabilities=CAP_NET_BIND_SERVICE
Environment=moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port=443
```

### Behind a proxy or load balancer

The server terminates HTTPS itself, so a proxy is optional. A proxy or load balancer in front needs these settings:

- It reaches the server on HTTPS (8443), or over plain HTTP on 8080, which is off by default:
  `moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=true` turns it on (a firewall keeps 8080 to the proxy,
  or `http-bind` `127.0.0.1` for a proxy on the same machine, which moves HTTPS there too). Plain HTTP on a public
  address with `trusted-proxies` empty is listed under Needs attention.
- `webapp-list/webapp[webroot]@trusted-proxies` lists the proxies' address ranges (`10.0.0.0/8`, `fd00::/8`, or single addresses). Only
  those peers are believed for `X-Forwarded-Proto` and the client address header. The client address is then the
  rightmost address that is not a trusted proxy, whether a proxy replaces the header, extends its line or adds a line of
  its own (several lines are one list in their order). When there is no address at that place (`unknown`, say, or text
  that is not ASCII), the request counts as the client `0.0.0.0`, never as the proxy or this machine: all such requests
  share one client's limits, and the log says so at most once a minute.
- `webapp-list/webapp[webroot]@client-ip-header` names the header: `X-Forwarded-For`, `X-Real-IP`, `CF-Connecting-IP` or
  `CloudFront-Viewer-Address`.
- Each trusted proxy must set or replace `X-Forwarded-Proto`, `X-Forwarded-Host` and `X-Forwarded-Port` (or append its
  own value to each, as it appends to the client address header), never pass a client's on alone. The server reads each
  from the hop it reads the client address from (the value at that hop's place when the header has as many values,
  else the last), so a value a client sent ahead of the proxy's is not taken; a proxy that forwards a client's header
  untouched lets the client choose the scheme or host its request counts as (SEC-WEB-91).
- Setting `webapp-list/webapp[webroot]@trusted-proxies` also turns on the per-client web protection: rate limits, connection limits and
  bans by client address. Without a proxy, `moqui_conf__webapp_list__webapp__WEBROOT__web_protection__enabled=true` turns it on.
  A production server that takes HTTPS or HTTP from the network with neither set says so at its start and under Needs
  attention; `false` written there is a decision (a load balancer that limits, say) and is not nagged about. Before
  turning it on, check on System › Security › Web Protection that the server sees each client's own address: a rootless
  container's port forwarding, or a proxy not named here, shows it one address for everyone, who then share one limit.
- A `rate-limit` or a client, path or user-agent rule with `host="shop.example.com"` (or `*.example.com`) applies only
  to that site, on top of the rules without `host`, so one site can be stricter than the others.
- A ban is shared with the other cluster members and up the edge link: a ban a local node starts (a sign-in that
  keeps failing) is told to its edge node, which refuses that client for that node's host names only. An edge node
  tells the nodes behind it nothing, as its bans may come from another pairing's visitors. System › Security › Web
  Protection lists what each rule refused and the bans held now, and lifts one.
- Leave `webapp-list/webapp[webroot]@https-port` empty when the proxy serves 443. A server started with `--https-port N`
  needs `moqui_conf__webapp_list__webapp__WEBROOT__https_port=443`, as the option gives N there.

## One production server

### From an archive

`./moq archive` writes a zip, or with `--tgz` a gzipped tar. It expands to one directory, which is a runtime directory
with the binary in it.

- **What goes in**: the package's binary; `runtime/conf/MoquiProductionConf.xml` as `MoquiConf.xml` (`--conf FILE` puts
  in another, such as `conf/edge/MoquiEdgeConf.xml`); `README.txt`; and all of `runtime/` except `log/`, `tmp/`, `save/` and `install/`.
- **`--no-data`** is for a fresh instance or an upgrade: of `runtime/` only `components/`, `conf/` and the downloaded
  programs (OpenSearch without its data, Chromium) go in. Every other entry is the instance's data and stays out: the
  database, `.env`, `cert/`, the hosted repositories (`git/`), the terminal recordings (`terminal/`), `models/`, `sftp/`,
  `import/`, `export/`, and any directory a setting names there. It names what it left out, and `--with-dir NAME` puts
  one of them in, such as a directory of the site's own. A `.env` or `.env.*` file deeper in is left out too, and the
  files of `conf/` that the repository does not have go in and are named. Without `--no-data` the embedded database goes
  in as files, so stop the server first.
- **`--no-downloads`** leaves out what was downloaded into the runtime: OpenSearch, Chromium and the local models.
- **The seal** (`db/seal.json`) goes in only with the embedded database whose keys it keeps, whatever its method: with
  no database in the archive (an external one, none made yet, or `--no-data`) it is left out, and the archive's first
  start makes its own ([sealed start](#sealed-start)): `moqui operator init`, or `moqui load` or `moqui` at a terminal.
- **Platform**: the binary runs on the OS and CPU it was built for, so build on the server's platform.
- **By hand**: copy the binary into a runtime directory with a `MoquiConf.xml` in it, or set
  `MOQUI_CONF=conf/MoquiProductionConf.xml`. From a checkout, `./moq run-production` does the same.

`systemd/moqui.service` runs `/opt/moqui/moqui` as the `moqui` user.

- The file system is read-only to it (`ProtectSystem=strict`) but `/opt/moqui` and `/opt/moqui/components`
  (`ReadWritePaths`): the database, logs, certificates, `.env` and deployed components. The binary, `MoquiConf.xml`
  and `conf/` are read-only inside it as well (`ReadOnlyPaths`), so a compromised server cannot change what runs at
  its next start, and root owns them. A conf edit is made as root and reloaded with `systemctl reload moqui`; a
  server that writes elsewhere under `/opt/moqui` needs a drop-in that adds the path to `ReadWritePaths`.

- It is `Type=notify`: the server reports when the listener is bound and when it stops. An in-app restart runs the
  binary again in the same process and reports a reload, so the unit stays up.
- `/etc/moqui/environment` is optional, for variables that must exist before the process starts (`MOQUI_CONF`,
  `MOQUI_RUNTIME`). The server reads `/opt/moqui/.env` itself.
- For a database on the same machine, `systemd/drop-in/` has `After=` and `Wants=` drop-ins for Postgres and MySQL.

### Sealed start

A server keeps its keys the way HashiCorp Vault does ([Sealed-Secrets](../plans/archive/Sealed-Secrets.md) §3.3): it starts
**sealed**, opens no HTTP, SSH, cluster or other listener and starts no job until it is **unsealed**, and its root key
is then in memory only. While sealed it answers only on its operator socket. `runtime/db/seal.json` holds the root key
wrapped by the unseal method and by the recovery key, the bootstrap secrets and the `SecretValue` data key, each
wrapped, and nothing usable alone ([where secrets live](#where-secrets-live)).

**The operator socket** is root's: where it is and who may use it come from nothing the server's user can write (not
the conf, `runtime/.env` or the environment), so a child of the server can neither replace it nor read what an operator
enters there. Root and the socket's group run every command. The server's own user, and so every child and job of the
server, may do no more than `status`, and the socket's file mode keeps it from connecting at all. Reach it at the console, or through the host's own sshd running `moqui operator`.

- **Under systemd**, `systemd/moqui-operator.socket` makes `/run/moqui-operator/moqui.sock` (the directory root's, mode
  0755; the socket root's, group `moqui-operator`, mode 0660) and hands it to the service. `systemd/moqui.sysusers`
  makes the group; add operators to it, never the `moqui` user.
- **In a container**, the entrypoint, still root, makes the same socket with `moqui operator bind
  /run/moqui-operator/moqui.sock [--group NAME] -- <command>` before it drops to the server's user, and the server takes
  it over. With no group, only root (`podman exec -u 0`) runs operator commands.
- **Anywhere else** (a development machine, macOS), the server binds `seal@socket`, default `runtime/db/operator.sock`,
  itself, mode 0600, and logs that it is not a protection boundary: its own user could replace it.

`moqui operator` reaches `/run/moqui-operator/moqui.sock` (always, when run as root), or `runtime/db/operator.sock` for
another user when that one is not there, or `--socket PATH`; it reads no conf for it.

**What is recorded.** Each command that changes the seal, a key or a stored secret, or gives one out (`init` with
`--from` and `--take-shares`, `unseal`, `seal`, `rekey`, `recovery-shares`, `rotate-root`, `export-seal`, `secret put`, `rm` and `accept`,
`keyring-reset`, `rotate`, `retire`, `ssh-host-key next` and `switch`), is a line of the audit log (`moqui.monitor.audit`) with the user id
of who ran it and how it ended, never a value, nor a name or a method that was refused; while the server serves it is a row of `EntityAuditLog` too, as a key
rotation is. A `seal` is logged as asked for, then drops the keys, and only then writes its row, which it waits three
seconds for. With no server running the line goes to the runtime's log files, or where
the runtime is another user's (root at a runtime of `moqui`) to the system's log, facility `authpriv` (`journalctl -t moqui`).

**With no server running**, `moqui operator` works on the files of the runtime in the working directory itself: the
commands that need only `seal.json` (`status`, `init`, `init --from`, `rekey`, `rotate-root`, `export-seal`) run in its
own process, under the seal file's lock, with the conf merged as a boot merges it; it says so ("No server answers on
...: working on .../db/seal.json itself"). The others (`unseal`, `seal`, `init --take-shares`, `secret`, `rotate`,
the listeners) act on a running server and say that they need one, but `end-links`, `git-lfs`, `secret accept` and `keyring-reset`, which work on
the stopped server's database ([below](#ending-what-was-given-out)). When a server answers, the command goes to it,
which holds the seal; `--files` asks for the files and is refused then, as it is when a server answers on a socket the
client does not send to by itself (`seal@socket`, or for root `runtime/db/operator.sock`). A write on the files is
refused to a user other than the owner of `runtime/db`, so root never leaves a `seal.json` the server cannot read.
Work on the files opens that runtime: the seal's method, and the command or the address it uses, are those its
`seal.json` and conf name. Do it only in a runtime you trust, not in a copy that somebody else gave you.

**At a terminal**, a `moqui` whose standard input and error are a terminal asks there for what the seal needs instead
of stopping: `moqui load` and the other commands that boot a runtime ask for the passphrase or the recovery shares,
offer to make the production seal of a runtime with the `dev` seal (or, for a server, with none) and show its recovery
shares once; a server waiting sealed asks on its terminal while its socket still takes an operator's `unseal`. A
passphrase seal that its recovery shares opened gets a new passphrase from the server only, which offers it there: a
command opens the seal for itself, perhaps beside the server that holds it, and leaves its file as it is (`moqui operator
rekey --method passphrase --recovery` sets one). A service, a detached `moqui serve` and a run with no terminal ask nothing.

**Why it stopped.** A boot that stops at the seal, or a server that waits there, logs the reason with every file it
read by its full path (`seal.json` and what it holds, never a key; the operator's seal marker; the lock; each conf file
merged), the instance's purpose and the file or environment name that set it, how this boot opens a seal, and the
commands that go on from there.

```sh
moqui operator status                    # sealed, unsealing or unsealed; the method; the recovery shares
moqui operator init --method tpm         # make the root key, seal.json and the recovery shares (printed once)
moqui operator unseal                    # a passphrase or one share, echo off; an automatic method needs nothing
moqui operator unseal --recovery         # one recovery share, which opens any method's seal
moqui operator seal                      # drop every key from memory now and close the listeners
moqui operator rekey --method shamir     # wrap the root key under another method, with the recovery shares
moqui operator rekey --method passphrase # off the dev seal: a new root key and the recovery shares (no server needed)
moqui operator recovery-shares           # new recovery shares in place of lost ones, once unsealed (shown, then kept)
moqui operator rotate-root               # a new root key, and new keys under it, in one rename, with the recovery shares
moqui operator export-seal FILE          # the recovery bundle: seal.json and the database identity, mode 0600
moqui operator init --from FILE          # restore a bundle on a clean runtime, then unseal --recovery
moqui operator secret put NAME           # keep a secret (echo off, stdin, or --file PATH); never printed
moqui operator secret list               # the kept secrets' names, kinds and generations
moqui operator secret rm NAME
moqui operator secret accept all         # after a restored backup: use the stored secrets the database holds (listed first)
moqui operator listeners                 # each listener: state, address, since when and why, connections
moqui operator factor-recovery           # recoveries of a lost second factor that wait for a second administrator
moqui operator factor-recovery start ada --verified in-person --note "..."   # the only administrator's own: prints a code
moqui operator surface                   # the role report: build, listeners, integrations, key files, privileged accounts
moqui operator listener HTTPS on         # the way back to a server with every listener off (--reason to turn one off)
moqui operator listener HTTPS on --service dav   # a service carried on a listener (the names listeners prints)
moqui operator end-links --reason TEXT   # end every session, link, code and invitation (--dry-run counts them)
moqui operator git-lfs check             # the large files of git repositories: missing, damaged, not needed (after a restore)
moqui operator git-lfs move              # large files of repositories on disk out of the database (--dry-run counts them)
```

**The role report** (`moqui operator surface`, Sealed-Secrets §3.9): for the serving node, the build's package and
features and what it leaves out, each listener as `listeners` prints it, each integration and its state, each key file
on disk (TLS keys in `runtime/cert`, `db/edge_member_key` and loose `*-private-key.pem` files in `runtime/conf`
or `runtime/classes`), the names of secrets `runtime/.env` still sets (never a value),
and the accounts in privileged groups. Compare it with what the node's role needs; a manager reads the same report
over its link (`surface-report`).

**Upgrading registered CI runners.** `moqui ci-run poll` holds its operating system account for itself and refuses to
start beside another runner of that account: give each runner an account of its own, or start them with
`--keep-processes` ([Pipelines](interfaces/Pipelines.md)).

**Upgrading shipment printing.** Configure [desktop printers](../crates/moqui-desktop/README.md#direct-shipment-printing)
on each workstation. Browser users can keep using network printers and document downloads. The old QZ Tray
signing route has been removed. Upgrading leaves any `qz-private-key.pem` in place. Once no other deployment
needs the corresponding certificate, retire its trust on the workstations and remove the key using your
key-retirement procedure. The shell ignores the old printer preferences. A seed reload can leave obsolete
`qz.*` entries in the generic administrative preference lists. Retire any user and group overrides before
removing their `UserPreferenceKey` enumeration rows.

**Methods** (`seal@method`, or `init --method`):

| Method | Unattended reboot | For |
|---|---|---|
| `tpm` | Yes: `systemd-creds` with the TPM2 (`/usr/bin/systemd-creds`, or `seal@systemd-creds-command`, an absolute path), bound to the TPM's PCR 7, the Secure Boot state (below); it protects the key on a copied disk, and with Secure Boot on, from a system of another signer started on the same host; against someone who holds the whole host, set a firmware password too, or use another method | A home or office server; the default for BOSS |
| `passphrase` | No: Argon2id at m=256 MiB, t=3; a production instance refuses less | A laptop, or the highest care |
| `shamir` | No: `seal@threshold` of `seal@shares` operators each enter a share | Separation of duties |
| `kms` | Yes: a cloud KMS key wraps the root key, and unwraps it at each start (below) | A cloud host; the default for an edge node in the cloud |
| `transit` | Yes: an OpenBao or Vault Transit key wraps it (below) | Where an OpenBao or Vault runs already; a managed instance, whose manager keeps its transit key |
| `dev` | Yes: the key is in `seal.json` itself, so its recovery bundle carries the root key in the clear | Development and tests only; a production server waits with it for `rekey` off it (below), and other commands refuse it |

**`tpm` and Secure Boot.** The TPM opens the root key only while its PCR 7 is as it was when the seal was made: Secure
Boot on or off, its keys and its allow and deny lists, and the authority that signed what was booted. So a system
that another authority signed, or none, or one started with Secure Boot turned off, does not get the key. An install
medium of the same distribution can be signed by the same authority, and get it: set a firmware password, so nobody
starts the host from other media. With Secure Boot off when the seal is made the binding says only that: turn it on
first. A virtual machine, or a host whose firmware measures no boot, has nothing in PCR 7: the key is then bound to its
TPM alone. An update of MR Moqui, or of the kernel by the same signer, does not change it. These do, and the next start
then waits sealed with
`STATUS=sealed: auto-unseal failed`: turning Secure Boot on or off, enrolling or removing one of its keys, an update of
its deny list (`dbx`, which `fwupd` installs too) or of the boot loader's (SBAT), a boot loader or a kernel signed by
another key, and some firmware updates. **Before such a change have the threshold of recovery shares at
hand**, and someone at the console or on ssh. After it run `moqui operator unseal --recovery`, then
`moqui operator rekey --method tpm`, which binds the root key to the new state (`rotate-root` on a `tpm` seal binds its new
root key so too). The same status comes when the server does not reach the TPM (its user's access to `/dev/tpmrm0`, the
`libtss2` libraries, a TPM that does not answer in time): the reason has what `systemd-creds` said. A manager link key kept
with
`manage@key-store="systemd-creds"` is bound the same way: remove `runtime/db/manage_link_key` and pair again.

What `systemd-creds` made is read before it is kept: a credential whose header does not state a key of the TPM2 and
PCR 7 alone is refused, by `init`, `rekey`, `rotate-root` and the manager link, also from a program of your own
(`seal@systemd-creds-command`). From systemd 256 on, a `systemd-creds` that is not run by root hands the work to the system's
credentials service and does not pass the key and the PCRs on; that service chooses them, and may ask for an authorization
that a system user does not get. The packaged unit runs the server as the user `moqui`, so on such a systemd the `tpm`
method may be refused: use `kms`, `transit`, `passphrase` or `shamir` there, and `manage@key-store="file"` for the link key.
Decryption by such a user goes to that service too, so **an upgrade of the host to systemd 256 or later can leave a `tpm`
seal that opened before closed at the next start**. Have the threshold of recovery shares at hand before that upgrade, or
rekey to another method first; after it run `moqui operator unseal --recovery`, then `moqui operator rekey --method METHOD`
with one of the others.

**`kms` and `transit`.** No cloud SDK: each is a few HTTPS calls (S11). `seal.json` keeps only the wrapped root key;
where it is sent and whose credential goes with it are `seal` attributes read from the conf files only (an environment
name or `runtime/.env` that sets one is ignored, with an error logged), so a writer of `seal.json` or `.env` cannot send
the server's credential elsewhere. A credential is never written in the conf: `seal@kms-credentials` and
`seal@transit-token` name a file of root's (an absolute path; mode 0400 or 0440 with the server's group, in a directory
of root's: one the server's own user owns, or that its group may write or others may read, is refused), or
`systemd:NAME`, the unit's `LoadCredential=`/`LoadCredentialEncrypted=` credential `NAME`, looked up only when the
method reads it; `kms-credentials` empty uses the host's own identity. `kms-endpoint`, an Azure key URL and
`transit-url` must be https (a loopback address excepted); the metadata addresses stay http, and Azure's sign-in
endpoint is https as its client secret goes there. `transit-ca-file` replaces the system's authorities for the Vault's
HTTPS.

| Provider | Settings | Calls | Credentials |
|---|---|---|---|
| AWS KMS (`kms-provider="aws"`) | `kms-key` (key id, ARN or alias), `kms-region` | `TrentService.Encrypt` and `Decrypt`, signed with SigV4, encryption context `moqui-seal=root-key` | The instance role by IMDSv2; or a file `{"access_key_id", "secret_access_key", "session_token"}`. The role needs `kms:Encrypt` and `kms:Decrypt` on the key |
| GCP Cloud KMS (`kms-provider="gcp"`) | `kms-key` (`projects/P/locations/L/keyRings/R/cryptoKeys/K`) | `:encrypt` and `:decrypt`, additional authenticated data `moqui-seal root-key` | The metadata server's token of the VM's service account; or a service account's JSON key file. It needs `roles/cloudkms.cryptoKeyEncrypterDecrypter` |
| Azure Key Vault (`kms-provider="azure"`) | `kms-key` (`https://VAULT.vault.azure.net/keys/NAME`) | `wrapkey` and `unwrapkey`, RSA-OAEP-256 (an RSA key); the key version the wrap used is kept, and taken only when it is a version of the conf's key. RSA-OAEP is a public-key wrap, so anyone could make a blob that unwraps to a root key of their choosing: the wrapped key is signed with the key (`sign`, RS256) and the signature checked (`verify`) before each unwrap | The managed identity by IMDS; or a file `{"tenant_id", "client_id", "client_secret"}` for the client credentials grant. It needs the key's wrap, unwrap, sign and verify permissions |
| OpenBao or Vault Transit (`method="transit"`) | `transit-url`, `transit-key`, `transit-mount` (`transit`), `transit-namespace`, `transit-ca-file` | `POST /v1/<mount>/encrypt/<key>` and `/decrypt/<key>` with `X-Vault-Token` | `transit-token`: a token whose policy allows `update` on those two paths |

`kms-endpoint` and `kms-token-endpoint` replace the provider's API and token addresses (a private endpoint). A failed
call at a start leaves the server sealed with `STATUS=sealed: auto-unseal failed` and the reason in `moqui operator
status`; the recovery shares open it, and `moqui operator unseal` tries the method again. Move a server to `kms` or
`transit` with `moqui operator rekey --method kms` (or `transit`) once the settings are in the conf.

```xml
<seal method="kms" kms-provider="aws" kms-key="alias/moqui-seal" kms-region="eu-west-1"/>
<seal method="transit" transit-url="https://bao.example:8200" transit-key="moqui-erp" transit-token="systemd:bao-token"/>
```

The method is fixed at init: `seal.json` records it, and a conf, `.env` or environment that names another is ignored
and logged, so whoever can write those files cannot move the server to the `dev` seal. Only `rekey` changes it.
`seal@socket`, `seal@shares`, `seal@threshold`, `seal@systemd-creds-command`, `seal@unseal-max-delay-seconds` and the
`kms-*` and `transit-*` settings are read from the conf files only: an environment name or `runtime/.env` that sets one
is ignored, with an error logged, and the conf files' value used. For the seal's own rules (the `dev` seal made at a first start, and refused on a production instance)
`instance@purpose` is the conf files' when an environment name or `runtime/.env` would lower it: one that sets `dev`
over a production conf is ignored there, with an error logged, while the components still load by the merged purpose. A
process property (`-D`, as `./moq run -D` and the Desktop app's node pass it) stands, and so does an outside
`production`. A dev instance sets its purpose in a conf file, as `runtime/conf/MoquiDevConf.xml` does. The `tpm` program is never taken
from `seal.json`, so a restored bundle cannot name a program to run.

**The file's MAC.** Outside the wrapped values, `seal.json` is plain text: its method and the method's settings (a
passphrase's Argon2 cost among them), its generation, zone, `v2_only` list and the generations of the keyring and the
stored secrets. Each write the
server makes sets `mac`, an HMAC-SHA256 of the rest of the file under a key derived from the root key, and each unseal
checks it once the root key is unwrapped: a file edited by anything but the server is refused ("changed outside the
keeper"), by the method and by the recovery shares alike; put back the file the server wrote, or restore the recovery
bundle. A running server checks it too each time it reads the file again before a write, so an edit made while it runs
is refused then, with an alert in the log, and the server goes on with the keys it holds; `rotate-root` refuses such a
file, and one with no MAC. A change of the method is `moqui operator rekey`, never an edit of the file. A seal written before the MAC gets one at its first unseal: the `dev` seal at its next start; any other seal
only when its recovery shares open it (`moqui operator unseal --recovery`), since its own method is refused while it
has none. A recovery bundle carries the MAC.

**A whole other file.** A `seal.json` put back from before, or one made under another root key, has a valid MAC of its own.
The database tells them (`moqui.security.SecretKeyringAck`, `crates/moqui-core/src/seal/origin.rs`):

- *Another root key.* The first key or stored secret names the database's root key. A server whose seal does not have it
  makes no key and writes no stored secret there, and says so; in a database from before this, one row that opens says it is
  this seal's. A seal that was given up (below) is refused so too, though its rows stay and open with it; whoever holds its
  root key could still change its file to pass, so where that key is no longer trusted remove its rows. What the file says of root keys before its own counts only where a row opens under what it holds for them,
  and a name in a database with no key and no stored secret counts for nothing. A server refused so may not start at all.
  The way back is the database's own seal: with the server stopped move `db/seal.json` aside,
  `moqui operator init --from FILE` with its recovery bundle, start, and `moqui operator unseal --recovery`. Where
  that seal is lost, or the database is a copy to be used under this one, `moqui operator keyring-reset all --accept`
  gives the database to this seal, with the values under the other's keys lost to it. It works with the server stopped too,
  and names the stored secrets to put again; the cluster's certificate is made again by itself (after a `rotate-root` no
  command does: see [Where secrets live](#where-secrets-live)). The embedded database does not open under another seal at
  all, as its superuser's password is in `seal.json` too: there the seal's own bundle is the only way, or a dump loaded into
  a new database.
- *An earlier file of the same root key*, from before a `rekey` or new recovery shares: it opens as it did then, and
  each start logs an alert and the security event `earlier_seal`. It is not refused: new recovery shares do not open the
  earlier file, so a refusal would shut out an owner who has only those, and whoever opens it holds the root key, which a
  `rekey` keeps. Put the newer file back, or `moqui operator rekey`, after which there is no more alert; when the
  earlier passphrase or method is known to someone else, `rotate-root`. Each member of a cluster is told of its own files
  alone, by its `instance@id` or `db/instance_id`. The generations and floors of the keyring, and the generations of the stored
  secrets, that an earlier file has lower are raised again from the newest rows as they are first read.

A lost `seal.json` is made again from a recovery bundle and the recovery shares; the shares alone open nothing, as the root key
they open is inside the file. An older bundle, or an older copy of the file, of the same root key does too (with the alert until
the `rekey` that follows a restore). Keep `db/` writable by the server's user alone.

**Zones** (`seal@zone`, plans/archive/Sealed-Secrets.md §1, S6): `inner` for BOSS (the system of record), `outer` for PASS or
an edge node, `all-in-one` (the default) for both in one process. The zone is recorded in `seal.json` at init and fixed
there, as the method is: a conf that names another later is ignored and logged, and a node moves to another zone only
with a seal of its own. Each node's seal makes its own keyring, so a value of one node's database does not open on
another, and an outer node refuses a recovery bundle (`init --from`) of an inner or all-in-one seal, as an inner node
refuses an outer one: an outer node never holds the root key or keyring of the system of record. `seal@zone` is read
from the conf files only.

**The first start with no `seal.json`.** A dev or test instance makes the `dev` seal by itself, so `./moq run` and the
tests start as before. A production instance waits sealed for `moqui operator init`, unless `seal@method` names an
automatic method (`tpm`, `kms`, `transit`): then it makes its seal and starts, and holds the recovery shares in memory, logging an error
until `moqui operator init --take-shares` reads them once (they are lost if the server stops or is sealed first).
Where they are lost, or a holder left, `moqui operator recovery-shares` makes a new set on the unsealed server, as `rekey`
and `rotate-root` ask for the old one: by the current passphrase, by the shares that unseal a `shamir` seal, or for an
automatic method as root (not as a member of the operator group alone, as the shares open the seal by themselves). The
command shows the new shares first and asks whether they are written down: without a `yes` nothing changes and the old
ones still open the seal. With it the old set opens only the recovery bundles made before, so export a new one and destroy
those. The root key stays, so an old bundle together with old shares still gives it away: `moqui operator rotate-root` is
what ends both. The set is that of one `seal.json`: a member of a cluster started from another one's bundle has the same
shares as that one, so run it on each member. An instance paired with a manager refuses it: its manager gives the shares
to the holders, and the instance makes a new set when the recovery group of its environment changes there, or when none
ever went to them ([Managed instances](#managed-instances)).
`moqui load` and other commands that boot a runtime open its seal with no operator: an automatic method, or on a
production runtime with no seal yet a root key in memory only, never a seal of their own; a `passphrase` or `shamir`
seal they open only at a terminal, which asks for its passphrase or recovery shares (with no terminal, they stop and
say why). `moqui save-db` and `load-save`, which read the embedded cluster's passwords from the seal, ask there too, before
they write or restore anything; where the seal stays closed they go on with a `pgpass` file in the cluster's directory, or stop
where it has none. Standard input is the terminal then, so give a sealed dump's identity as a file, not piped to
`--identity -`. An answer that opens a seal which `moqui operator seal` had closed takes its mark away, as `unseal` does: the
next start opens by itself where it can, so seal it again when it is to stay sealed. `moqui operator init` with no server running makes the seal on the files. A server on a host with no Unix
socket (Windows) does not start in production without its `seal.json`.

**Recovery shares** (3 of 5 by default, `seal@threshold` of `seal@shares`) are made at init for every method but
`dev`, printed once and never stored on the server: give each to a different holder. They unseal when the TPM or the
passphrase is lost, and they authorize `rekey` and `rotate-root`; a `passphrase` seal's current passphrase authorizes
`rekey` too (`moqui operator rekey --method M` asks for it; `--recovery` asks for the shares instead), a wrong one counted
as at `unseal`. `rekey` keeps the root key and the recovery shares;
`rotate-root` makes a new root key and, under it, a new key for the keyring's rows and one for the stored secrets,
seals the bootstrap secrets again, and switches `seal.json` in one rename (a crash before it leaves the old root in
use); it keeps the recovery shares. The server then writes those rows under the new keys and moves the ones it has, each
in a transaction of its own; `seal.json` keeps the keys before beside the new ones for ten minutes after the server
began to write under the new ones, and until it finds no row left to move and every live member of a cluster writes
under them too, so a stop at any point leaves a seal and a database that open, and the next start goes on. With no
server running the next start does all of it. The recovery bundle from before opens no row that was moved: export the
new one at once (`export-seal`), as until then `seal.json` is the only copy of the keys. Every member of a cluster runs
a build that knows these keys before a `rotate-root`: an earlier one takes a `seal.json` that holds the keys before for
a changed file and refuses it. The keyring's own keys stay the same until `rotate`: after a process compromise
run `rotate-root` first, then `rotate all --emergency`, whose new keys nothing the old root key opened can open. A cluster member unseals on its own with its own `seal.json`; a new member is unsealed the first time
with a copy of the bundle and the recovery shares, then rekeyed to its own method.

**Off the `dev` seal.** A runtime first started as a dev or test instance has the `dev` seal, whose file holds its root
key, and no recovery shares. Started as production, the server does not open it: it waits sealed, saying "a dev seal on
a production instance", and `moqui operator rekey --method passphrase` (or another method, or `init --method M`, which
over the dev seal is the same rekey) makes its production seal, with nothing to enter but the new method's input: a new
root key with new keys under it as `rotate-root` makes them, the bootstrap secrets moved onto it, and the recovery
shares made and printed once; a bundle from before opens the database no longer, so export the new one at once. It needs no server: with none running it works on the files. The keyring's own keys and
the stored secrets predate it, as whoever read the dev seal's file could have opened them: once the server serves,
`moqui operator rotate all --emergency` makes new keys (every session ends). `moqui
load` and the other commands that boot a runtime refuse such a runtime until then, unless run at a terminal, where they offer to make it.
`save-db` and `load-save` never make it: a standby takes the first machine's seal from its recovery bundle, which goes on
a runtime with no seal only.
An archive of a development runtime (`./moq archive`) carries its `dev` seal only with its embedded database; on a
production host its first `moqui load` or `moqui` at a terminal then asks for the production seal's passphrase. On a cluster, rekey one member off the dev seal,
then restore the others from its recovery bundle. The desktop app does this itself when its Developer tools go off, and
gives a seal its recovery shares opened a new passphrase (its
[README](../crates/moqui-desktop/README.md#node-modes-and-lifecycle)).

**`rotate-root` on a cluster.** Every member's `seal.json` holds the same root key, each wrapped under its own method,
so `rotate-root` is refused on a member while the cluster has other live members (it names them), and also when it
cannot tell: while the server does not serve yet, or when the members cannot be read (`--force` goes on). To rotate a
cluster's root: run `rotate-root` on one member with the others stopped (or `rotate-root --force` on it, which rotates
its root alone), export its recovery bundle, and on each other member restore that bundle on a clean runtime
(`init --from`), `unseal --recovery` and `rekey` to that member's own method. While a live member has not been restored,
the keyring's rows and the stored secrets stay under the keys before, which every member opens, and the log names it
every ten minutes; `rotate --emergency` is refused until then, as what it made would still open with the old root's
keys, and with `--force` too it does not wait: the members not restored read no key until they are. A server that still has
the seal from before, live or started later, does not take the rows it cannot open for lost ones: the database names the
root key its rows are under, and that server refuses to use the keyring, to make a key and to write a stored secret,
naming the recovery bundle. It does not start where the cluster's certificate is a stored secret, as by default, and names
the same cause. With a member table that cannot be read a rotation leaves the rows under the keys before, and an
emergency one is refused, with `--force` too: repair the table first, as no server starts without it. A coordinated
rotation across live members, each rewrapping the new root under its own method and acknowledging before every member
switches, is not built (plans/archive/Sealed-Secrets.md §3.3).

**Unseal attempts.** One runs at a time. After a wrong passphrase or share the next attempt waits one second, then
twice as long after each one more, up to `seal@unseal-max-delay-seconds` (300), and an alert is logged. A wrong share
is refused when it is entered: `seal.json` keeps a salted hash of each.

**systemd.** The unit is `Type=notify`. A server waiting for a passphrase or shares sends `READY=1` with
`STATUS=sealed` once its socket is open, so `TimeoutStartSec` does not end it; an automatic method's server is ready
once unsealed and listening. A failed automatic unseal leaves it sealed and ready with `STATUS=sealed: auto-unseal
failed`, for the recovery shares. `seal` stops the listeners, the jobs and the embedded Postgres and says
`STATUS=sealed` (not stopping), and the process waits sealed for `unseal`, even with an automatic method: the file
`db/sealed-by-operator` keeps a restart, or a reboot, sealed until `unseal` too. The keys go at once, the field keys
and the entity list caches with them; the requests, jobs and background work that were running then have
`seal@drain-seconds` (30 by default, read from the conf files only) to end once the listeners and jobs stop. Work
still running then holds what it decrypted, so the process ends with status 75, and the unit's `Restart=on-failure`
starts it again, sealed by that file. A signal while sealed, or after the unseal and before the listener opens, ends
the process. The unit takes the socket from `moqui-operator.socket` and sets `LimitCORE=0`; the server also turns core
dumps off itself, and on Linux makes itself not dumpable (`PR_SET_DUMPABLE=0`, so another process of its user cannot
read its memory; a server in the environment variable `MOQUI_AGENT_RUN`, which Dev AIDE gives an agent's command in a container, leaves that out with a warning, but for a `production` one, which takes it for an error) and locks the root key's page out of swap (`mlock`; a `LimitMEMLOCK` too low for it is logged). So does each
other `moqui` command that opens a seal (`moqui load`, `save-db`, `load-save`, and `moqui operator`, which reads passphrases and
shares), before it reads the seal or asks. The
server logs an error when it runs as root, since every child of it would be root too.

#### Ending what was given out

A restored or copied database takes the links, codes and sessions it held when the backup was made. `moqui operator
end-links` ends them for every account at once. What it ends by default, what each option adds and what it leaves is in
[Credentials](security/Credentials.md#ending-access), and it prints the last itself. Count first, then run it:

```sh
moqui operator end-links --dry-run --reason "restored the backup of Monday"
moqui operator end-links --keys --apps --phones --reason "restored the backup of Monday"
```

After a restore give the three options: the backup brings back every key, app password and device that was ended since it
was made. Each ends them for everybody, also those that were never revoked, so tell people before:

| Option | Ends | What it costs |
|---|---|---|
| none | Sessions, sign-ins on PASS sites, links, codes, invitations, open replacements of a lost second factor | Everybody signs in again in the browser; links that were sent are sent again; a replacement is asked for again |
| `--keys` | Login and device keys with MCP connections, SSH keys, ingest keys, CI tokens | The desktop and mobile apps sign in again, scripts and agents need new keys, SSH and git users add their key again, a monitored server is silent until it has a new ingest key, and CI runners are registered again |
| `--apps` | App passwords, XMPP sign-in tokens | Mail, calendar, contacts and chat programs need a new app password |
| `--phones` | SIP phones, mesh radios, shared devices | Desk phones are set up again and ring nobody until then, radios are linked again, and shared screens and kiosks are registered again |
| `--agents`, `--jobs` | Pauses agents, and every service job | Nothing runs on its own until it is resumed: for a copy or an incident, not for a restored server that goes on working |

- **On a running server** it goes over the operator socket and runs there.
- **With the server stopped**, as after `moqui load-save`, run it in the runtime's directory as the user who owns
  `runtime/db`. It starts what it needs in its own process: no listener, no job, no search, and nothing is sent out. The
  seal must open: by itself, or with the passphrase or shares given at the terminal. Opening a seal that an operator had
  closed takes its mark away, so the next start opens by itself where it can: when the server is to stay sealed, seal it
  again after the command and the start (`moqui operator seal`). On the embedded database a server
  that is started meanwhile refuses to start and says why; start it again when the command has ended.
- **It never opens a database that is in use.** The embedded database must be stopped with its server. A database of its own
  server (Postgres or MySQL) is refused while anything else is connected to it as the same user, or while a server has
  said within the last three minutes that it lives.
- **A kind that fails** is named, its other rows and the other kinds go on, and the exit status is 1: the log says of each
  row that stayed what was wrong. Run it again. `auditRow` among the names is the record of the run on the audit log, which
  could not be written: keep what the command printed.

#### Memory encryption

While the server is unsealed its keys, and the data it works on, are plain in memory. The server keeps them from core
dumps, from other processes of its user and, for the root key, from swap (above); it does not encrypt memory, and
nothing in it checks whether the host does. That is a choice of the host, for a server whose hardware or hypervisor
others can reach:

- **A confidential virtual machine**, AMD SEV-SNP or Intel TDX, as the cloud providers offer it: the hypervisor's owner
  cannot read the guest's memory. In the guest, `dmesg | grep -i "memory encryption"` names what is active.
- **Memory encryption of the whole machine**, AMD SME or TSME, or Intel TME, turned on in the firmware: it protects
  against someone who takes the memory modules. The kernel's log names SME; TSME and TME are seen in the firmware's
  setup.
- **Swap** off, or on an encrypted volume: only the root key's page is kept out of it.

#### Where secrets live

No secret is in `runtime/.env` or the runtime directory ([Sealed-Secrets](../plans/archive/Sealed-Secrets.md) §3.1, S4):

| What | Where | Kept by |
|---|---|---|
| Bootstrap secrets, needed before the database opens: `entity-facade@crypt-pass` and `@crypt-pass-old`, each datasource's `password` (the embedded Postgres superuser's is the transactional datasource's), the embedded cluster's other roles' (`embedded-app-password`, `embedded-replication-password`, and `search-cluster-...` for a search cluster of its own), a cluster member's own edge key (`edge-member-key`) | `seal.json`, sealed under a key derived from the root key | `init` makes the crypt pass, the first start the embedded passwords and the edge key; an operator puts the others |
| Every other secret: the generated keys (`session-config@cookie-key`, `ssh-server@host-key`, `git-server@lfs-token-key`, the cluster TLS pair, `edge@link-key`, `acme@account-key`, `push/web@vapid-key`, the DKIM key, ...), what pairing and the edge setup write, and what an operator puts | the `moqui.security.SecretValue` table, AES-256-GCM under the SecretValue data key with the name and generation as associated data; `seal.json` names the newest generation of each | Made on first use; shared by every member of a cluster through the database; a row put back to an earlier generation is refused (below) |
| The keyring's data keys (the encrypted entity fields' key first) | `moqui.security.SecretKeyring` rows, each wrapped under the keyring key, which `seal.json` keeps under the root key, with the newest generation of each purpose | Made on first use; a row dropped or put back is refused (below) |
| ACME certificates' keys | their `AcmeCertificate` row, encrypted | Served from memory; only `fullchain.pem` is written |
| An operator's own TLS key | the secret `tls-key/<name>` beside `runtime/cert/<name>.crt` | `moqui operator secret put tls-key/<name> --file <key>`; a key file still serves, and is named in a warning |

`moqui operator secret put NAME` keeps a secret by name, once unsealed: a conf selector the conf leaves empty or at
`CHANGEME` (a value the conf files or the process environment give wins over it), or a name of its own such as
`tls-key/<name>`. A bootstrap secret goes to `seal.json`, so export the recovery bundle again after it, and is read at
the next start; another goes to `SecretValue` once the database is open, and is read by this server at once and by the
other members of a cluster within 30 seconds (each reads the rows again then; one with no database connection free uses
the values it has until it can, with a warning in its log after 90 seconds). A new `entity-facade@crypt-pass` needs
`--force`, and the pass it replaces becomes `entity-facade@crypt-pass-old`; `secret rm` refuses a crypt pass or a
datasource password. Putting a secret removes a line an earlier build kept for it in `runtime/.env`. The value is read with the terminal's
echo off, from standard input (a whole PEM piped in), or with `--file`, and is never printed: `secret list` gives names,
kinds and generations only. A script's `System.getProperty` answers no name the store keeps. Admin's write-only fields
(connections, OAuth providers) keep their own encrypted rows. Code reads a secret by its handle
(`ExecutionContextFactory::secret`, `conf_env::secret`), a value cleared when dropped: the chat store and channels
media keys, the VAPID key, the DKIM key, the ACME seed, the edge link key, the cluster TLS pair, the TURN secret, the
FCM service account, the terminal token key and `component-deploy@attestation-secret` (so one an operator puts is
what attested deploys check) among them. A new DKIM key is made only by a running server and kept in its store, never
in `runtime/.env`.

`seal.json` also names the newest generation of each stored secret, and each member of a cluster records it as it reads
the secret. A row of an earlier generation is not used: the log has an alert, `secret list` marks it, and what needs the
secret fails with an error naming it. That is what a database restored from a backup looks like for each secret that was
put, removed or made again since the backup. If you restored it, run `moqui operator secret accept all` (or give one
name). It lists each such secret with the generation the database holds and its date, the one `seal.json` names, and
whether it is a removal, and asks (`--yes` does not). With a `yes` each is used as the database holds it, for every member
of the cluster; run it on one member, and on another too if that one still names a secret. A secret that was changed since
the backup because it had leaked comes back as it was: put a new one again. With the server stopped it works on the database itself, for a server that
does not start as the restored database holds an earlier cluster certificate. If nobody restored the database, do not
accept: someone wrote to it. Put each secret named again (`moqui operator secret put NAME`), or for a generated one
remove it (`secret rm`), and the server makes a new one at its next use (where the server does not start for the
cluster's certificate, accept it, start, and remove `cluster-member@tls-cert` and `cluster-member@tls-key`). A removed secret leaves a row with no value, so
that every member refuses the one from before. A generated secret whose row is gone, as in a cleaned database under a
kept seal, is made again with a warning. One that `seal.json` names and the database has no row of is in the log once, and
`secret list` has it as missing: put it again, or restore the database. When `seal.json` could not record a secret that was
put, removed or accepted, the command warns of it: that is done in the database, and recorded when the server reads it again.

A cluster member that does not start as its `seal.json` names a later `cluster-member@tls-cert` or `cluster-member@tls-key`
than the database holds: where the database was restored, run the accept on a member that is live, over its socket. On the
stopped one the command is refused while another member lives, so stop that one for it. Where nobody restored it, remove
both on the live member (`moqui operator secret rm cluster-member@tls-cert`, and the `tls-key`) and restart the members: the
first makes a new pair. A failover of the database to a standby that was behind looks like a restore too: the secrets
changed in the moments it lacks wait. Accept takes the ones from before; put again those whose newer value you have.

The keyring holds a versioned key for each purpose: `field` (the encrypted entity fields), `vault-machine` (the
vault items under machine access), `mesh-radio-key` (the mesh radios' kept private keys,
[Chat-Mesh, Custody](interfaces/Chat-Mesh.md#custody)), and the signing keys `session`, `pass-handle`, `email-view`, `server-grant`,
`bounce-tag`, `mcp-state`, `lfs-token` (Git LFS tokens), `channels-media` (the addresses a chat bridge's network
fetches files at) and `xmpp-upload` (the XMPP download addresses of chat files), each made at its first use. `moqui
operator rotate PURPOSE` (or `all`, each purpose the database holds) adds a version, active at once: the one before
only decrypts (an encryption key, until the rewrap job moves its values; machine access seals an item again at its
next use, and a radio's kept key within a minute) or only verifies for the purpose's lifetime (a signing key: 30 days for a session, a year for an email's view
key), and `--emergency` makes it verify nothing from then on and lists the credentials to change at their providers;
an emergency of `session` (or of `all`) also ends every session and the SSH connections signed in by a password, and one of `xmpp-upload` revokes the XMPP download
addresses of chat files made with the refused key (each is made again at the file's next send). Each rotation, and
each that failed, writes an audit row with no value, from the operator socket as from the Keys screen. A key refused in an emergency, or one whose window had ended at a rotation, stays refused after
later rotations: `seal.json` keeps each signing purpose's floor. `moqui operator retire KEY_ID` (`field.1`) destroys a
replaced version by deleting its row. It refuses while a value of the database is under it (naming where), while a
signing key still verifies, and within a day of the rotation; it does not see a value in a table no component defines
any more, which nothing could read afterwards.

On a member of a cluster with other live members a rotation is **pending** first: the new version decrypts and
verifies on each member that loaded it, and nothing is written or signed under it yet. Each member's heartbeat loads
it and records the load (`moqui.security.SecretKeyringAck`), and the heartbeat that sees every live member's load makes
it active, the one before only decrypting or verifying, and tells every member to read the keyring again
(`keyring-reload`). `rotate` answers which members it waits for; a second rotation of the purpose waits for it; after
ten minutes each heartbeat names the members that have not loaded it, and the Keys screen shows them; `moqui operator
rotate PURPOSE --force` makes it active without them (a member that has not loaded it reads the keyring at its next
heartbeat, and writes under the version before until then, which every member still decrypts). An emergency rotation
does not wait: it is active at once, and every member takes the notice at once and stops verifying the refused
version; a member that missed the notice reads the keyring at its next heartbeat or at a cluster recovery. A version
made active after waiting lets the one before verify for the purpose's lifetime from then, so what the one before
signed while it was active stays good. **Every member must run this build before a rotation:** a member on an earlier
build refuses every keyring use while a version is pending and never loads it, so a rotation that would wait is refused
while a live member has not marked at its heartbeat that its build knows a pending rotation (it names the members);
upgrade them first, or `--force`, which makes the new version active at once. With no seal, these keys come from the conf as before (`session-config@cookie-key`,
`entity-facade@crypt-pass`, `git-server@lfs-token-key` and its `-previous`, `channels@media-key`,
`xmpp-server/upload@secret`), and with a keyring those still verify or decrypt what was signed or written under them
before it, while the purpose's first version does.

The SSH host key is rolled in two steps, since an SSH server offers one key of an algorithm: `moqui operator
ssh-host-key next` makes the coming key and shows its fingerprint, to add to the clients' `known_hosts` first; `moqui
operator ssh-host-key switch` then makes it the host key, which the SSH listener takes at its next bind (`moqui
operator listener ssh off`, then `on`, or a restart); `ssh-host-key status` shows both as the listener reads them and
makes no key. The roll works on the seal's store: while the conf files or the environment
(`moqui_conf__ssh_server__host_key`) give the host key, the listener serves that one, so `next` and `switch` are refused
until it is removed there. A cluster member's peers read its fingerprint from its member row, which it writes again at
its bind.

System › Security › Keys shows the inventory: each purpose's versions, the age of the active one (warned of past
`seal@key-rotation-days`, 365 by default), the values sealed under each version of an encryption key (warned of at a
quarter of the nonce limit), the conf's other generated keys, which are replaced by hand, and the credentials issued
elsewhere. Rotate and Emergency there need the sealed `KEY_ROTATE` (seeded on `ADMIN_ADV`) and a recent sign-in, and
write an audit row with no value. System › Operations › Health warns of the same, and of a secret in the server's own store past
the time its class has ([Key policy](security/Key-Policy.md#when-each-is-replaced)). With `seal@rotate-due-keys` set to `true`
(it ships `false`) a daily job rotates each keyring key past its age or near the nonce limit and tells the administrators. `component-deploy@attestation-secret-previous` takes attestations under the secret
before while the source changes to the new one; empty it once the source has. The keys the keyring does not hold yet
(the TURN secret, the chat store key, the edge link keys, the cluster's TLS pair) are rotated by hand as the key
inventory in docs/security/Attack-Surface-Data.md says. The DKIM key is rolled under a second selector:
`org.moqui.mail.EmailServices.roll#DkimKey` with `action` `next` makes the coming key under the conf's selector and the
day (`moqui20261201`) and answers its record, to publish at `<nextSelector>._domainkey.<domain>` for each domain it
signs for; `status` says which domains DNS answers it for, and `switch` makes it the key once every one does (`force`
switches anyway, and is needed when no domain signs here, so DNS cannot be checked; a coming key that names no
selector is never switched to). `next` and `switch` need the sealed `KEY_ROTATE` and a recent sign-in, as a rotation on
the Keys screen does, and each, done or refused, writes an audit row. Keep the previous selector's record published
for a week or so, for mail signed before the switch.

`seal.json` names the newest generation of each keyring purpose, so a database whose key rows were dropped or put back
to older ones is refused. A database that holds no key row and no encrypted value (a new one, or `./moq clean-dev`,
which keeps the seal) has its keys made again, with a warning; no key row above the generation `seal.json` names is ever
replaced so, as it says that this `seal.json` is an older one. One that lost its key rows but holds encrypted values is
refused until the `SecretKeyring` rows come back from a backup (with the database's own backup they do), or an
operator accepts the loss: `moqui operator keyring-reset field --accept` makes a new key above every generation, and
the values under the lost key read as `_DECRYPT_FAILED_` and a random part. It replaces no key row that does not open, so
the seal those rows are of, restored from its recovery bundle, still reads the values under them; once the database is this
seal's it makes no key and writes no secret there any more. A database copied from
another server, to be used under this one's seal, is taken so, with `all` for each purpose whose keys none opens, and with the
server stopped where it does not start. That too is refused where the rows are
under another root key than the seal's (a `seal.json` from before a `rotate-root`): restore the seal from its newest
recovery bundle, so make the bundle again after each `rotate-root`. With no seal and no bundle of that root key left, no
command makes the rows readable or gives them up: restore the database's backup from before the `rotate-root`, which the
seal from before opens. A secret that reads so is not used: the
message, connection, mail server or payment file that needs it stops with an error naming the record, until the secret
is set again. An identification, card or account number is shown as not readable, and a tax form, a wage statement or a
person's pay calculation that needs one, or a tax profile, that does not open is refused until it is entered again.

The embedded Postgres passwords of `moqui_app` and `moqui_replication` are handed to the cluster's tools in their
environment (`PGPASSWORD`) only while they run (`moqui save-db` and `load-save` read them from the runtime's seal too),
and initdb reads the superuser's from a new owner-only file that is removed once it ran, or failed; no `pgpass` is kept.
A start gives the two roles the passwords in `seal.json`, so one that is lost or replaced there needs nothing in the
database. A `pgpass`, `pgpass-app` or `pgpass-replication` that a boot with no seal left, or a `db/edge_member_key`, is
moved into `seal.json` at the next start; a `pgpass` that holds another value than the seal's is kept, and named in an
error. A member's own edge key is not in the recovery bundle: a member restored from a bundle makes its own. A runtime from before has its
other secrets in `runtime/.env`: under the `dev` seal, or before a seal is made, they are still read, each named in a
warning; under any other seal they are ignored, each named in an error, since the server's own user can write `.env`.
No migration moves them; put each with `moqui operator secret put` and remove its line, or start a new runtime.

The members of a cluster share the `SecretValue` rows through their database, and each needs the same bootstrap
secrets and SecretValue data key in its own `seal.json`: start a new member from the first one's recovery bundle
(`moqui operator init --from`, then `rekey` to its own method), never with a seal of its own: a member whose seal opens
none of the database's `SecretValue` rows refuses to read them, with an alert. `init` makes the crypt pass and the
SecretValue data key, so the bundle exported right after it carries them; export it again once the first member serves,
for the embedded cluster's password. Copying `.env` between members carries no secret now.

A boot with no seal (`moqui tui` or a tool on a production runtime before `moqui operator init`) holds its root key in
memory only and keeps nothing: the crypt pass is unset unless the conf files or the environment give
one, so the first encrypted field written or read fails with an error naming `moqui operator init`; a session or
signing key it makes lives in that process only, logged as an error; and `secret put` is refused. `moqui load` refuses
such a runtime outright, unless the environment gives the crypt pass. Run the server and make the seal first.

The desktop app's node is not opened by an operator: the app runs it as the person's own user, which the operator socket
gives `status` only. The app opens its seal instead (`moqui_host::parent_seal`): a production node's first start makes a
passphrase seal with a passphrase the app generates and keeps in the OS wallet, and shows the recovery shares once;
later starts answer from the wallet, and the person is asked only when it cannot. See the desktop app's
[README](../crates/moqui-desktop/README.md#node-modes-and-lifecycle).

**Backup and restore.** A database backup is useless without the matching `seal.json`. Write the recovery bundle at
init and after each `rekey`, `rotate-root` and bootstrap-secret change, and keep it with the offline backups, apart
from the shares. `export-seal` writes a file, new or in place of an earlier one, and takes no link, pipe or `/dev/stdout`;
what an export that was stopped left beside it (`.moqui-export-...`) goes with the next. After a `rotate-root` (or the rekey off the `dev` seal) the earlier bundle no longer opens the
database, only a backup made before it, which in turn opens with no later bundle (the recovery shares are the same):
keep that bundle as long as the backup. To restore on a clean host: start the new server (it waits for init), `moqui operator init --from
bundle.json`, `moqui operator unseal --recovery` with the threshold of shares, then `moqui operator rekey --method tpm`
for the new host's TPM. The old host's TPM is not needed. `init --from` says when the bundle was made and for which
database, and warns, going on, where the conf here names another: the seal opens no other database's keys. Where the bundle, or the `seal.json` kept, is newer than the
database backup, the stored secrets changed between the two wait for `moqui operator secret accept all`
([where secrets live](#where-secrets-live)).

### Podman and Quadlet

`podman/build.sh` builds the Maximal package and the image `localhost/moqui:latest`, with whatever components are in
`runtime/components/addon`. The image is Debian 13, so the binary must not need a newer glibc than its 2.41: one built
on a newer host (Ubuntu 26.04) does not start there, and `build.sh` refuses it; `podman/build.sh --in-build-image`
builds it in the build image instead. One volume at `/var/lib/moqui` holds the database, logs, certificates and
generated secrets.
There are compose stacks for embedded Postgres, an external Postgres, Postgres with OpenSearch, and MySQL with
OpenSearch, and `podman/quadlet/` runs the single container as a systemd service. Each publishes HTTPS (8443) and SSH
(2222), and the image's health check asks `https://127.0.0.1:8443/health`. Everything is in
[podman/README.md](../podman/README.md).

A container's settings are mostly environment names, and these `seal` attributes are not taken from them (nor from the
volume's env file): `socket`, `shares`, `threshold`, `zone`, `systemd-creds-command`, `unseal-max-delay-seconds`,
`drain-seconds`, and all of `kms-*` and `transit-*`. A name that sets one is ignored with an error in the log, and an
`instance@purpose` that lowers the conf files' does not count for the seal ([Sealed start](#sealed-start)). Set them in a
conf file: a copy of the image's `/opt/moqui/MoquiConf.xml` with the `seal` element, root's and mounted read only, which
`MOQUI_CONF` names. `seal@method` is taken from the environment as well.

On a dev instance `podman/build.sh --agent-image --chromium` makes the image that Dev Assist's specs run in
([Dev-AIDE, The container for agents](tools/Dev-AIDE.md#the-container-for-agents)): make it on the server's own machine, and again
after an upgrade of its system. With `--rust` (1 GB more) agents also [build Rust](tools/Dev-AIDE.md#builds-of-rust) there, which takes up to 16 GB of
memory for each build and some 20 GB of the container engine's disk for each of two build slots; make it again after a change of
`rust-toolchain.toml`. Without it the specs run on the machine itself, and those of a worktree with changes ask
first. On a shared dev server it is used once an administrator sets `dev-aide@agent-container` to `true`.

### Upgrading

**The `tpm` method is bound to the Secure Boot state** (PCR 7) in a seal, and in a manager link key, made since late
December 2026, and one that `systemd-creds` did not bind so is refused when it is made, which the packaged unit on systemd
256 or later may meet. One made before keeps what `systemd-creds` bound it to, and this upgrade does not change whether it
opens: bind it with `moqui operator rekey --method tpm` and the recovery shares, and read first what then needs the shares
([Sealed start](#sealed-start)). An upgrade of the host's own systemd to 256 or later may close it, whenever it was made:
have the recovery shares at hand before that one.

**`seal.json` names the stored secrets' generations** since late December 2026 (`secret_generations`, recorded as the
server reads each secret). An earlier build does not know the field, takes the file for a changed one and refuses it: put
the new build on every member of a cluster, keep the recovery bundle of before the upgrade in case you go back, and
export it again after.

A Constitution document customized before the revision of Nov 28, 2026 (`runtime/conf/Constitution.json`, or an
organization's) keeps its old rule ids and holds on every rule; reset or edit it to take the groups and levels
([Constitution](ai/Constitution.md#which-document-applies)).

**Demo data on a production instance** loads only when it is confirmed ([Data and the first
start](#data-and-the-first-start)). A demo server with a conf of its own sets `tools@demo-data-confirmed="true"`: without it a
first start on an empty database leaves the demo data out, and `moqui load types=all` loads nothing. A script that loads
all types there adds `confirmDemoData=true`. Development and test instances load it as before.

**Monitor asks for https** in two more places since January 2027. A scrape target with a bearer token and an `http` address
(other than this machine's own) fails, and Monitor › Checks shows why: give it an `https` address and its token again, or
delete the target and make it again without the token. A recovery adapter's status URL with `http` is not polled unless the
adapter allows private addresses: its actions then end at their deadline, and the log says why. Correct it in Monitor ›
Recovery.

**Accounts, approvals and generic writes** ask more since December 2026:

- On their own account a user changes their name, locale, time zone, currency, username and email address. The end date, the
  allowed addresses, a password change asked for and any other field take `ADMIN_IDENTITY_MANAGE`, on one's own account too.
  Letting one's own account sign in from more addresses, or loosening the sign-in rules of a group one is in, takes another
  administrator or a member of `ADMIN`.
- A mailed reset password, a code sent for a sign-in and a registration's link end when an administrator disables the account
  or it passes to another email address; whoever still needs one asks again. An account that was enabled or disabled by hand
  is no longer opened or closed by a registration for its address.
- An approval of a merge request names the commit its reviewer read: `expectedHeadCommitId`, the `headCommitId` that
  `get#MergeRequest` answered, by service and REST. One without it is refused (`GitHeadRequired`), so a client or script that
  approves has to send it.
- More tables that carry a sign-in or a right (sessions, keys, tokens, shares, invitations, members, approvals, work done as a
  user; `generic-access` on the entity) are written by their own services only: Tools › Data › Load, the generic REST, the
  entity tools and an ETL refuse their rows. `moqui load`, the loads at a start and those of a component take them as
  before. An entity sync leaves such entities out, also those that a name pattern includes, and its log names them; an
  account that the replica has keeps its own sign-in fields (username, address, end date, flags) while the rest is
  stored. A replica that has to follow the changes of its source's accounts sets
  `entity-facade@sync-account-identity="true"`. Update both servers of a sync together: an older source still sends such
  rows, and the replica then refuses that sync. A row that names one of a left-out entity which is not on the replica (an
  order its `SystemMessageRemote`, a message its `EmailServer`) still fails the sync: make those there first, or leave
  the entity that names them out of the sync.
- The user groups of a repository's branch rule are answered, by service and REST, to who maintains the repository (the delete
  right): `pushUserGroupId` and `pathApproverGroupId` of `get#GitBranchRules`, and `protectedPathGroupId` of a merge request
  and its approvals. A client of anyone else reads that a group is set: `pushGroupSet`, `pathApproverGroupSet`,
  `protectedPathGroupSet`. A refusal says that a rule names a group, not which. `store#GitBranchRule` leaves the push group of a
  rule as it is when a call does not name `pushUserGroupId`; to take it out, pass it empty
  ([Branch rules](interfaces/Git-Hosting.md#branch-rules)).
- The user group that approves the deployments of an environment (`approverGroupId` of `find#CiEnvironments`, by service and
  REST) is answered to who maintains the repository (the delete right). A client of anyone else reads that a group is set:
  `approverGroupSet`. The refusal of a decision says that an environment names a group, not which
  ([Deployments](interfaces/Pipelines.md#deployments)).
- Client telemetry (`telemetry/client`, off by default) and browser tracing (`telemetry/browser`) have a setting of one's own,
  Reports of errors and use in the account menu, whose `off` ends both for the person and deletes what was sent before. Load
  `runtime/components/base/webroot/data/WebrootSecurityData.xml`, which lets every user open its page. The server's client events
  (`moqui.search`, `moqui.form.validation`, `moqui.export`) no longer go to `telemetry@otlp-endpoint`; what a collector got before
  stays with whoever runs it, whatever a user chooses. `telemetry.client.level` is now set by the person alone, or
  for a user group. The client datasets and `cases` leave out groups of fewer than 5 *people*, not records, so a dashboard may
  show less, and what an app sends without a user fills no group: the Client experience dashboard has no panel of crashes any more,
  which are in Monitor › Errors. With `telemetry/cases` on, load
  `runtime/components/base/framework/data/ReportSetupData.xml` and index the `cases` dataset again: until then every group of it is left
  out. Make a new ingest key, marked for client events only, for a key that is built into an app
  ([Client events](tools/Monitoring.md#client-events)).
- `org.moqui.llm.ModelGatewayServices.call#Model` and `check#ModelReadiness` ask no gateway any more: `ec.llm` answers, for the user the
  script runs as, whose quota and log it counts in. Take `apiKey`, `gatewayBaseUrl` and `temperature` out of the calls, and
  `client-url` out of `llm-facade/gateway` in the conf. The alias has to be bound in this server; one of another server's gateway
  takes an endpoint and a model for it. A call reasons at the level `reasoning` gives, else at the level of the feature's binding,
  or at `low` for an alias of a model: give `none` where the call needs no reasoning. A temperature is the model's own setting.
  `parsed` comes only with a `responseSchema`, and `usage` has `inputTokens`, `cachedInputTokens`, `outputTokens` and `cost`
  ([From a service's script](ai/Gateway.md#from-a-services-script)). `/llm/v1` is as before.
- The vault module's calls for a large file are other ones: `stream_encrypt_start`, `_update` and `_finish`, and the same for
  `stream_decrypt`, in place of `stream_header_new`, `stream_encrypt_chunk` and `stream_decrypt_chunk`; `stream_decrypt_range` reads
  a part. The format is the same ([Chunked streaming cipher](security/Vaults.md#chunked-streaming-cipher)).
- In the mobile and desktop apps `moquiDesktop.requireSignIn` answers `{ status }` alone: `signin`, `waiting` or
  `later`, where it was `shell` with the reason and the path. Its `reason` is one of three and no text of the page's.
  `moquiShell.requireSignIn`, the event `moqui:require-sign-in` and the browser storage key
  `moqui.shell.pendingSignIn` are gone ([A page that asks for a
  sign-in](ui/Mobile-Client.md#a-page-that-asks-for-a-sign-in)).
- An Android app that compiles in `android-libs/moqui-report` gives its issue service's public key itself, in its
  manifest or its `IssueReport.Config`: the library has none any more, and without one it sends no reports and says so
  ([The reporter's key](../android-libs/README.md#the-reporters-key)).
- A new or changed username has no characters that are not seen (a zero width space, a direction mark), nor a tab or the end of a
  line. An account that has one signs in as before; System › Home counts those accounts, for an administrator to rename.
- A system message remote that is `disabled` is not polled over SFTP either: a job that polls one ends with an error
  until a test of the connection passes or an administrator enables it.
- On an edge node the first start gives the copies of its paired nodes' mail accounts their new, indexed address
  (`EdgeReplicaValue.mailAddress`), which takes a while with very many. The records held back as conflicts now count
  toward `replica-max-rows`.
- A dataset's fields and conditions of a data document made before keep no mark that the dataset added them, so the dataset
  no longer changes or removes them: edit those in Tools › Data Document.
- An iMessage bridge whose webhook address is http is given no webhook, unless the address is private and the bridge allows
  http there (`lanHttp`); its messages then come with the catch-up alone. Give it an https address
  ([iMessage](interfaces/iMessage.md)).

#### What an existing installation loads and looks for first

A new database needs nothing of this. For a database made before December 2026, read it before step 1 of
[the steps](#the-steps) and do the loads after step 4, with the server stopped and the new version in place. What each
load brings, and what people notice, is in the upgrade notes of the components:
[mr-mantle](../runtime/components/addon/mr-mantle/docs/Upgrading.md),
[mr-boss](../runtime/components/addon/mr-boss/docs/Upgrading.md) and
[mr-marble](../runtime/components/addon/mr-marble/docs/Upgrading.md). Try it on a copy of the data first.

**Before the upgrade, look for:**

| What | Why | More |
|---|---|---|
| Git repositories on disk (kind `local`): is `runtime/git`, and each directory of `git-server` `repository-roots`, in the backup? | **Have them there before the upgrade.** New large files (Git LFS) go into these directories from the first start on, and no backup of the database holds them. Those in the database move there each night, and leave the database from 14 days after their move. Going back to the older version gives 404 for the new files | [Where large files are](interfaces/Git-Hosting.md#where-large-files-are), and how much room the disk needs |
| An embedded database of an earlier build | The new version does not start on it and changes nothing in it. Save it with the old build's `moqui save-db` before the binary is replaced | [Embedded Postgres](#embedded-postgres) |
| Records without an organization: badges, tracking codes, message templates, campaigns, contact lists, segments, sales opportunities, groups of stores | Users limited to their organizations no longer find them. Give each its organization | mr-mantle: [settings and marketing](../runtime/components/addon/mr-mantle/docs/Upgrading.md#organization-filters-settings-marketing-messages-plans-and-facilities-december-2026), [sales, messages and stores](../runtime/components/addon/mr-mantle/docs/Upgrading.md#the-organization-filters-cover-the-parts-of-sales-marketing-message-and-store-records-december-2026) |
| Customer service settings without an organization: policies, request types, routes, rules, knowledge sources | The same, and the services use none that names no organization | mr-mantle: [requests and customer service](../runtime/components/addon/mr-mantle/docs/Upgrading.md#the-organization-filters-cover-the-parts-of-a-request-and-customer-services-settings-december-2026) |
| Public sites | Each needs an owner organization, given after the upgrade by an administrator with no limit. Until then only that administrator and the site's named Owners administer it | mr-mantle: [public sites](../runtime/components/addon/mr-mantle/docs/Upgrading.md#a-public-site-belongs-to-an-organization-december-2026) |
| Who gives the bundles of payroll, treasury, human resources and cases, and Marble's Work and Setup | From then on only an access administrator does. Look also at who is in Marble's Setup | mr-boss: [bundles](../runtime/components/addon/mr-boss/docs/Upgrading.md#bundles-only-an-access-administrator-gives-december-2026); mr-marble: [Work](../runtime/components/addon/mr-marble/docs/Upgrading.md#marbleerpwork-is-given-by-an-access-administrator-december-2026), [Setup](../runtime/components/addon/mr-marble/docs/Upgrading.md#marbleerpsetup-makes-people-staff-december-2026) |
| Deals with an expected close, in a database made before December 28, 2026 | The column changes from a time to a day by hand, with the server stopped. Until then deals are missing from the last day of a period, or show a day early | mr-mantle: [the expected close](../runtime/components/addon/mr-mantle/docs/Upgrading.md#the-day-a-deal-is-expected-to-close-december-2026) |
| The installation's own changes to filter sets, groups, grants and jobs | The loads write the shipped rows again. Note the changes, and make them again afterwards | each component's notes |
| The installation's own filters, views, reports, screens and services | A filter that lists records by id needs a `writeMap`. A page that reads the parts of a record directly finds less. A service that writes past the caller's filters checks the caller first | step 5 of [the steps](#the-steps); [Practices-App-Dev](dev/Practices-App-Dev.md) |
| The installation's own programs that post to the pages of an app | A page tells a refusal in words; its code is in the field `reasonCodes` of the JSON answer. REST is as before | mr-mantle: [refusals](../runtime/components/addon/mr-mantle/docs/Upgrading.md#a-page-tells-a-refusal-in-words-december-2026) |

**Load, in this order.** Files are named by their place in a checkout; on a server installed as above, `runtime/` is
its directory, so a location begins with `components/`.

1. An embedded database that was saved: move `runtime/db/embedded` away and restore the dump with `moqui load-save`.
2. The seed data: `moqui load types=seed`. On an external database whose user may not alter tables, add the new columns
   that step 5 of the steps names before this.
3. The framework's own setup, `runtime/components/base/framework/data/MoquiSetupData.xml`: the jobs, the notice topics and the mail
   templates added since the instance was made, such as the job that follows the files of git mirror sets and the notices about
   one's own sign-in. It writes the others as shipped, with the pause of each job, so note those of the installation first.
4. The files of `runtime/components/addon/mr-mantle/data/15-seed-initial/` that say who sees and does what, each with
   `moqui load location=...`: `Access.xml`, `Accounting.xml`, `AreaFilters.xml`, `ContactSync.xml`, `InventoryAndWorkDocuments.xml`,
   `Notifications.xml`, `Operations.xml`, `OrganizationFilters.xml`, `Payroll.xml`, `People.xml`, `Purchasing.xml`,
   `SalesDocumentsAndReports.xml`, `ServicesAndJobs.xml` (with the job that gives the weeks of before their organization) and
   `SupportCases.xml`. Then `runtime/components/addon/mr-mantle/data/20-install/TaxForms.xml`: until it is loaded, the taxpayer
   numbers of a new W-2 or 1099 statement are stored unencrypted ([Tax forms](../runtime/components/addon/mr-mantle/docs/Upgrading.md#the-taxpayer-numbers-of-a-w-2-and-a-1099-december-2026)).
5. With MR BOSS, every `Boss*.xml` of `runtime/components/addon/mr-boss/data/`, in the order of their names, so that
   `BossSetupZRoleRegistry.xml` is the last:

   ```sh
   for file in components/mr-boss/data/Boss*.xml; do moqui load location="$file" || break; done
   ```
6. With MR Marble, in `runtime/components/addon/mr-marble/data/`: `ZmeMarbleErpSetupData.xml`,
   `ZmeMarbleErpSetupGroupsData.xml`, `ZmeMarbleErpSetupPermissionData.xml`, `ZmeMarbleErpSetupReportsData.xml`,
   `ZmeMarbleListPresetsData.xml` and `ZmeMarbleListPresetsWorkData.xml`.
7. With MR L10n, each language in use: `moqui load types=es` for Spanish, `moqui load types=zh` for Simplified Chinese. Until then the
   new and changed texts show in English.
8. The installation's own changes, made again.

**After the start:**

- With MR Marble, delete the rows that its filter set had before ([Marble's organization filters are
  Mantle's](../runtime/components/addon/mr-marble/docs/Upgrading.md#marbles-organization-filters-are-mantles-dec-23-2026)).
- Give the public sites their organizations.
- Sign in as a user limited to one organization, open the lists they work in and make a record. The log names each write
  that the filters refuse; step 5 says how to let such writes go on while a filter is corrected.

#### The steps

1. Back up. For embedded Postgres, the backup job's latest archive, or a dump taken with the server stopped:

   ```sh
   sudo systemctl stop moqui
   sudo -u moqui mkdir -p /opt/moqui/save
   sudo -u moqui /opt/moqui/moqui save-db /opt/moqui/db/embedded /opt/moqui/save/before-upgrade.dump
   ```

   For an external database, use its own backup.
2. On the build machine, run `./moq git-pull`, then `./moq archive --release --no-data`.
3. On the server, remove the old `moqui` binary and `components/`, so files deleted upstream do not linger, and unpack
   the new archive over `/opt/moqui`:

   ```sh
   sudo rm -rf /opt/moqui/moqui /opt/moqui/components
   sudo cp -a mr-moqui-20261105/. /opt/moqui/ && sudo chown -R moqui:moqui /opt/moqui
   sudo chown -R root:root /opt/moqui/moqui* /opt/moqui/MoquiConf.xml /opt/moqui/conf
   ```

   `db/`, `.env`, `cert/` and `log/` are not in the archive, so they stay. `MoquiConf.xml` is replaced, which is why
   per-host settings belong in `.env`.
4. Where host sessions run as people's own accounts (`terminal@run-as="person"`) by a root-owned copy of the binary
   (`terminal@run-as-exec`), install that copy again from the new one
   ([Host sessions as people's own accounts](#host-sessions-as-peoples-own-accounts)).
5. Start the server: `sudo systemctl start moqui`. The table check adds new tables and columns (`startup-add-missing`,
   which needs the database user's right to alter tables; without it, add each new column by hand before the upgrade:
   since the Runtime-Config release, `cluster_member.listener_summary`, `VARCHAR(255)`, `ClusterMember.listenerSummary`,
   without which a member logs once that its listener summary is not written and goes on; since December 2026,
   `git_repository.trusted_remote_url`, `TEXT` on Postgres and `VARCHAR(255)` on MySQL, `GitRepository.trustedRemoteUrl`,
   without which no repository row is written, and `entity_filter.some_records_only`, `CHAR(1)`, `EntityFilter.someRecordsOnly`,
   `entity_filter.write_map`, `TEXT`, `EntityFilter.writeMap`, `entity_filter.empty_means`, `VARCHAR(40)`,
   `EntityFilter.emptyMeans`, `entity_filter.empty_permission_id`, `VARCHAR(63)`, `EntityFilter.emptyPermissionId`, and
   `entity_filter_set.include_filter_set_id`, `VARCHAR(40)`, `EntityFilterSet.includeFilterSetId`, without any one of which
   every find of a user with entity filters fails, on an edge node `edge_replica_value.mail_address`, `TEXT`, and
   `edge_replica_value.mail_address_bidx`, `VARCHAR(255)`, `EdgeReplicaValue.mailAddress`, without which no paired node's
   records are taken, and `instance_rotation.waits_for`, `TEXT`, `InstanceRotation.waitsFor`,
   without which no managed credential is rotated, `service_job_lock.lease_generation`, `NUMERIC(20,0)` on Postgres and
   `DECIMAL(20,0)` on MySQL, `ServiceJobLock.leaseGeneration`, without which no scheduled job runs, and `status_flow.managed_by`,
   `VARCHAR(63)`, `StatusFlow.managedBy`, without which the seed data of the status flows is not written). These are the columns
   of the framework whose lack stops something, not all that are new: for all, with those of the components, start the new version
   on a copy of the database whose user may alter tables, and take the statements from its log. New seed data is not
   loaded on its own. To load it, stop the server, run `cd /opt/moqui && sudo -u moqui ./moqui load types=seed`, and start it
   again. Leave out `seed-initial`, whose rows the deployment may have changed since.

   A development instance that had Dev AIDE before its workers (December 2026) loads their rules once, by their file, after that
   seed load: `./moqui load location=runtime/components/dev/dev-aide/data/DevAideWorkerData.xml`. Until then they have no tool, so
   Dev Assist's `dev-explore` and `dev-review` find nothing.

   A `filterMap` or `writeMap` of the installation's own closes its entity when it has a key that begins with `_` and is not
   `_comp`, `_join`, `_list` or `_exists` with its `_on`, `_where` and `_not`; before, such a key was passed over. The log says
   `entity filter failed closed` with the entity and the key.

   Since December 2026 a write outside the entity filters of the user's grant is refused. Load the filters that say what a
   user may create, which the upgrade notes of mr-mantle and mr-marble name, before the start. A person who may not write a
   record sees `User ... is not authorized for AT_ENTITY [the record's entity] action create` (or `update`), or that the value
   does not exist. The log has a warning that starts `Write outside the entity filters, refused:` and names the record, the
   filter, what it asks, what the record has, and the user. If work that should go on is stopped, set this in the
   deployment's `MoquiConf.xml` and restart; such a write then goes on, with the same warning:

   ```xml
   <artifact-execution-facade>
       <artifact-execution type="AT_ENTITY" write-filters="log"/>
   </artifact-execution-facade>
   ```

   In the environment it is `moqui_conf__artifact_execution_facade__artifact_execution__AT_ENTITY__write_filters=log`. The
   default is `refuse`; `off` does not check writes. No data changes with the setting. An entity filter of the installation's
   own that lists records by their ids needs a `writeMap` saying what a user may create, or each new record is refused
   ([Practices-App-Dev](dev/Practices-App-Dev.md), Entity filters hold writes too).

   The framework's `GIT_REPOSITORY_ADMIN` and `WIKI_ANY_HTML` (Big-Reviews1 2.2) are such seed rows: on a database made
   before them ADMIN holds neither until that seed load, so until then no one makes or repoints a drive's or a wiki
   space's mirror or allows any HTML in a space.

   Since Big-Reviews1 2.6 an internal note on an invoice, payment or order two of the organizations share is its writer's
   organization's. The filters that hold it, the `NoteWriter` rows of Mantle's `data/10-seed/01OrganizationFilterSets.xml`
   and of Marble's `data/ZmeMarbleErpSetupPermissionData.xml`, are seed data, so the seed load above adds them. Notes
   written before keep the record's visibility. Also since then, a REST client or user that is not a system administrator
   makes a payment from one of the organizations (`create#Payment`, `create#InvoicePayment`, `create#RefundPayment`,
   `add#OrderPartPayment`) only Proposed or Promised, and only for an organization it works for; an incoming payment
   received may still be recorded Delivered. Such a payment moves on by the reviewed services: a draft
   (`create#PaymentDraft`) by `preview#PaymentState` and `change#PaymentState`, a bill's payment by a payment run or
   `preview#Settlement` and `apply#Settlement`, and a refund by `preview#PaymentRefund` and `refund#ReviewedPayment`.

   A repository mirror whose `remoteUrl` is not https or http (`file://`, ssh, `git@host:path`, a path; BOSS Code mirrors
   from `create#Mirror` and `saveMirror`, drive and wiki mirrors take them) has no `trustedRemoteUrl` on a database made
   before December 2026, so `fetch#AllGitRepositories` skips it, logging an error once per repository and URL, until a
   holder of `GIT_REPOSITORY_ADMIN` (after that seed load) saves its URL again: System › Resource › Git Repositories, the
   mirror's settings in BOSS, or the drive's or space's settings ([Attack-Surface-Git](security/Attack-Surface-Git.md)).

   For the record registry update, rename `user_recent_record.record_entity` to `record_entity_name`,
   keeping its primary key position. The home screen protocol still calls the parameter `recordEntity`.
   For a BOSS database, rename `resource_trash.attachment_record_entity` and
   `attachment_record_id` to `record_entity_name` and `record_id` before starting the new framework.
   Verify that each identifier fits 40 characters and resolves to its registered parent before narrowing it.
   Keep the existing `attachment_row_json` for specialized restores.

   Since late December 2026 a sign-in provider's default group is given only by the sign-in that makes an account or first
   links it, never again because the account has no group: one whose memberships were ended signs in with no groups, and so
   does one that lost its last mapped role. Where everybody of a provider should keep a group, map a role to it, or add
   the memberships by hand ([Sign-In-Pathways](security/Sign-In-Pathways.md#which-groups-a-sign-in-at-a-provider-gives)).

   Also since then `media@require-sandbox` (`false`) refuses media conversion where the kernel does not hold the media
   helper; the default goes on with a warning, as before. The setting needs a `moqui-gpl-helper` of the same release.

   The check never changes a column's type or a table's key, so the changes of December 2026 are made by hand on a
   database made before them. On Postgres:

   ```sql
   ALTER TABLE git_deployment ALTER COLUMN fetch_token_hash TYPE TEXT;
   DROP TABLE terminal_os_account; DROP TABLE terminal_session_share;
   ```

   On MySQL, the same with `MODIFY COLUMN fetch_token_hash VARCHAR(255)`, and `business_dataset`'s `field_seq_ids` and
   `condition_seq_ids` and, on an edge node, `edge_replica_conflict`'s `item_key` to `TEXT` (Postgres keeps every text field as
   `TEXT` already).

   The two terminal tables are made again at the next start, keyed by the user's id; name the OS accounts again
   ([Terminal](ui/Terminal.md#os-accounts)).

   Later in December 2026 (plans/archive/Data-Model-Review.md, the third round of faults), on Postgres: the git object ids
   wide enough for SHA-256 (the `git_*` tables are in the content database), the SMS day counts' key, and the login
   history keyed by an id of its own, its rows kept:

   ```sql
   -- content database
   ALTER TABLE git_repository ALTER COLUMN head_commit_id TYPE TEXT;
   ALTER TABLE git_object ALTER COLUMN object_id TYPE TEXT, ALTER COLUMN delta_base_id TYPE TEXT;
   ALTER TABLE git_ref ALTER COLUMN object_id TYPE TEXT;
   ALTER TABLE git_commit_push ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE git_update_ref ALTER COLUMN old_object_id TYPE TEXT, ALTER COLUMN new_object_id TYPE TEXT;
   ALTER TABLE git_commit_status ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE git_merge_request ALTER COLUMN head_commit_id TYPE TEXT, ALTER COLUMN base_commit_id TYPE TEXT,
       ALTER COLUMN merge_commit_id TYPE TEXT;
   ALTER TABLE git_merge_request_reviewer ALTER COLUMN reviewed_commit_id TYPE TEXT;
   ALTER TABLE git_pipeline_run ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE git_ci_environment ALTER COLUMN last_commit_id TYPE TEXT;
   ALTER TABLE git_deployment ALTER COLUMN commit_id TYPE TEXT;
   -- main database
   ALTER TABLE deployed_component ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE deployed_component_attestation ALTER COLUMN commit_id TYPE TEXT, ALTER COLUMN deployed_commit_id TYPE TEXT;
   ALTER TABLE deployed_component_history ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE smithy_repository ALTER COLUMN component_commit_id TYPE TEXT;
   ALTER TABLE smithy_merge_request ALTER COLUMN agreement_commit_id TYPE TEXT;
   ALTER TABLE smithy_agreement_signature ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE smithy_run_approval ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE work_effort_git_commit ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE work_effort_git_ref ALTER COLUMN object_id TYPE TEXT;
   ALTER TABLE communication_event_git_anchor ALTER COLUMN commit_id TYPE TEXT;
   ALTER TABLE sms_send_count ALTER COLUMN counter_key TYPE VARCHAR(255);
   -- the login history: moved aside before the start, which makes the table again, and copied back after it
   ALTER TABLE user_login_history RENAME TO user_login_history_old;
   ```

   After the start:

   ```sql
   INSERT INTO user_login_history (user_login_history_id, user_id, from_date, thru_date, visit_id, successful_login)
   SELECT 'ULH' || row_number() OVER (ORDER BY from_date), user_id, from_date, thru_date, visit_id, successful_login
     FROM user_login_history_old;
   DROP TABLE user_login_history_old;
   ```

   On MySQL the same columns, each with `MODIFY COLUMN ... VARCHAR(255)`. Three things are no longer read, and are left as
   they are: a repository's old push mirror (`git_repository.push_mirror_remote_id`; give it a push mirror on its
   screen instead, which `GitRepositoryMirror` keeps), an email rule's `matched_count` (the counts start again in
   `email_rule_use`), and an XMPP block of a JID of this server (`xmpp_blocked_jid` rows of the server's domain: block
   the person again, from the XMPP app or in chat, which keep one list now).

   From mid December 2026 the system's default locale and time zone are only the conf's `instance@default-locale` and
   `instance@default-time-zone` (System › Configuration). A ServiceJob cron, a job's times and the other work of the
   server with no person are read in `instance@default-time-zone` (`UTC` unless the conf names another), no longer in
   the machine's zone: to keep crons at the machine's local hours, set `moqui_conf__instance__default_time_zone` (or
   `default-time-zone` on the `instance` element) to the machine's zone. The instance preferences Default locale and
   Default time zone are gone; their rows are not read, and are removed by hand (any database):

   ```sql
   DELETE FROM instance_preference WHERE setting_key IN ('instance.defaultLocale', 'instance.defaultTimeZone');
   DELETE FROM instance_setting WHERE setting_key IN ('instance.defaultLocale', 'instance.defaultTimeZone');
   ```

   Since Big-Reviews1 4.1 (December 2026) the times MR Moqui added to the conf name their unit, with no alias:
   `web-protection/ban@seconds` is `window-seconds` and `ban@duration` is `duration-seconds`; under `llm-facade`,
   `endpoint@connect-timeout`, `a2a/push@timeout`, `a2a@blocking-wait`, `mcp@call-timeout`, `mcp@approval-wait` and
   `gateway@timeout` each end in `-seconds`; and `dev-aide@git-network-timeout` is `git-network-timeout-seconds`. Later
   in December `dev-aide@git-read-timeout` became `git-read-timeout-seconds` and `git-write-timeout` became
   `git-write-timeout-seconds` in the same way. The values carry over. A conf file or an environment name
   (`moqui_conf__llm_facade__mcp__approval_wait`) that still sets an old name is refused at boot, naming the new one:
   rename it in a component's `MoquiConf.xml`, `runtime/conf` and `.env`.

   Since Big-Reviews1 4.2 (mid December 2026) `AgentConversation.searchText` and `AgentSkill.body` are `text-very-long`,
   no longer `text-fts`, and a `like` on any field is SQL `LIKE`. On Postgres the generated full-text columns and their
   GIN indexes stay on a database made before, unread, and the schema compare lists the columns as extra; on MySQL the
   FULLTEXT indexes stay. Drop them by hand when convenient (each a rewrite of a small table):

   ```sql
   -- Postgres
   ALTER TABLE agent_conversation DROP COLUMN search_text_tsv;
   ALTER TABLE agent_skill DROP COLUMN body_tsv;
   ```

   On MySQL, `SHOW INDEX FROM agent_conversation` and `agent_skill` name the FULLTEXT indexes to `DROP INDEX`.

   Since Big-Reviews1 4.3 and 4.4 (late December 2026) six form defaults follow what nearly every screen writes, which
   differs from Moqui Java ([Parity-Diffs](../plans/Parity-Diffs.md#form-defaults-big-reviews1-43-and-44-2026-12-17)).
   A component's own screens that relied on the old defaults change with no edit: a `form-list` with no `transition`
   draws no row form (write `skip-form="false"` for one), find fields go in the Find Options dialog (write
   `header-dialog="false"` for the header row), a `dynamic-options` is a server search from no letters (write
   `server-search="false"` for options loaded once, or `min-length="1"`), a find field's `drop-down` offers an empty
   choice, and a column showing a currency or a number format is right-aligned. Opening a server-search picker no
   longer chooses its first row, and a hand-written `.qvue` `m-drop-down` with `server-search` searches from no letters
   unless it passes `:server-min-length`. `moqui lint --report-defaults` lists each site of the components where the old
   answer and the new differ, for writing the old value where it should stay.

   The data model review's second batch (late December 2026) renames and moves fields of the framework's own entities
   (the retry, lease, expiry, hash and JSON names, running state moved to companion rows such as `VoiceTrunkState`,
   `MeshRadioState`, `EmailAccountSync` and `UserLoginKeyUse`, and `enabled`/`active` inverted to `disabled`). The
   table check only adds the new columns beside the old ones: an old `enabled` stays unread, and the new `disabled` is
   empty, so every row that was off turns on. There is no conversion: a database made before this batch, all of them
   development, test or demo databases (plans/archive/Data-Model-Review.md R28), is cleaned and loaded again. An edge node and
   its central server, and a mail edge node and the server it reports to, are upgraded in lockstep: the replicated
   `voiceTrunks` and `voiceFallbacks` sets and the full-mailbox mark (`EmailAccountSync.quotaFullDate`) carry the new
   names.

   Since late December 2026 the statuses of an agent evaluation's results (`AgentExperimentResult`) are `AerPending`,
   `AerRunning`, `AerScored` and `AerFailed`, no longer `Evr*`: Mantle's event registrations have `EvrPending` too, and
   whichever data loaded last took the row. There is no conversion. On a database made before, the old rows stay; an
   evaluation's past results keep their old status. To move them, load the seed data first (so the `Aer*` status items
   exist), then:

   ```sql
   UPDATE agent_experiment_result SET status_id = 'Aer' || substr(status_id, 4)
       WHERE status_id IN ('EvrPending', 'EvrRunning', 'EvrScored', 'EvrFailed');
   DELETE FROM status_flow_transition WHERE status_id IN ('EvrRunning', 'EvrScored', 'EvrFailed')
       OR to_status_id IN ('EvrRunning', 'EvrScored', 'EvrFailed');
   DELETE FROM status_item WHERE status_type_id = 'AgentExperimentResult'
       AND status_id IN ('EvrRunning', 'EvrScored', 'EvrFailed');
   UPDATE status_item SET status_type_id = 'EventRegistration' WHERE status_id = 'EvrPending';
   ```

   `EvrPending` is kept, not deleted, since event registrations may refer to it; with Mantle, loading its seed data
   again gives the row its own description back.

   Since late December 2026 an app whose voice agent names a service for its events (`eventService` of
   `join#AgentLeg`) lists it in `calls/agent@event-services`, or the agent does not join
   ([Call-Agent](interfaces/Call-Agent.md)). Where an edge or all-in-one node carries a paired node's calls, the service is
   also a `delegate` element of `edge` in the conf of both nodes, with an `EDGE_DELEGATE` member that grants it to
   `_EDGE_`. Load the seed data again on both nodes, also with no such app: it grants `_EDGE_` the end of an agent's leg
   (`EdgeSetupData.xml`).

   Hold music and prompt folders that a paired node's conf names (`calls@hold-music-location`,
   `calls/queue@prompt-location`) are set alike in the edge node's, which plays only what its own conf names and the
   paired node's uploads.

   Since late December 2026 the pages where a person changes their own password offer, ticked, to end their login keys,
   app passwords, connected AI clients and mesh radios too: a person who wants to keep them unticks it. SSH keys and
   desk phones stay either way. A caller of `update#Password` or of REST that leaves `endCredentials` out still ends none.

A deploy marker for the dashboards can be posted from the upgrade script ([Monitoring](tools/Monitoring.md#deploy-markers-and-annotations)).

### Optional services

| Service | How |
|---|---|
| PDF | Chromium: `./moq chromium-download` into `runtime/chromium`, or `screen-facade/pdf@chromium-path`. The server starts without it, and PDF is unavailable |
| OpenSearch | [Search](#search) |
| A malware scan of uploads and mail | A clamd of ClamAV that you install and run ([Malware scan](#malware-scan)); the server ships and downloads none |
| Outbound mail | SMTP through a `moqui.basic.email.EmailServer` record; every package has it |
| Local models on a GPU | The built-in engine's default helper, `moqui-ml-helper`, comes beside `moqui` in every package with the engine (archives, `--binary`'s `-ml-helper.gz`, the images, the desktop app): the CPU, Metal on a Mac, and a GPU through candle's Vulkan (AMD, Intel, NVIDIA) where it was built with `glslc`, which `./moq build` warns of when it is missing. The CUDA helper is optional and installed beside it: `moqui-ml-helper-cuda` (NVIDIA, candle's CUDA), built with `./moq build --ml-helper cuda` where the GPU and its toolkit are ([Build-Test, The ML helpers](Build-Test.md#the-ml-helpers)), or taken from its download; a server built without `glslc` takes the `vulkan` download's helper in place of its own, and a GPU in another machine serves it through the helper's download there ([Run the ML helper on a GPU machine](#run-the-ml-helper-on-a-gpu-machine)); what each needs installed to run is in [Built-in models, The helper process](ai/Built-In-Models.md#the-helper-process). `ml@helper` `auto` takes the CUDA helper when its GPU works, else the default helper, whose `ml@device` `auto` takes a discrete Vulkan GPU, else an integrated one that beat the CPU in its probe, else the CPU |
| Inbound mail | IMAP polling, or the SMTP listener behind a gateway ([Mail-Inbound](interfaces/Mail-Inbound.md)); Maximal and Enterprise |
| A radio running Meshtastic | `moqui-gpl-helper`, a separate program under the GPL-3.0 that the server starts as a process (nothing of it is linked): on the machine whose node holds the radio. The archives (`--binary`'s `-gpl-helper.gz`) and the desktop app carry it beside `moqui` with its source offer, and a server built with `./moq build` has it there already ([Build-Test, The GPL helper](Build-Test.md#the-gpl-helper)); one packaged with `--no-gpl-helper`, or from a container image, gets it with `cargo install --git https://github.com/moqui/mr-gpl-helper` (onto the `PATH`), or by copying a `moqui-gpl-helper` binary beside `moqui`. The server looks beside its own executable first, then on the `PATH`; `chat/mesh@helper-command` names another path. Without it the radio's row says it needs moqui-gpl-helper installed, and the other radios go on ([Chat-Mesh](interfaces/Chat-Mesh.md#a-radio-running-meshtastic)). Meshtastic® is a registered trademark of Meshtastic LLC. Meshtastic software components are released under various licenses, see GitHub for details. No warranty is provided - use at your own risk |
| Media processing (video and audio previews, posters, playback variants) | `moqui-gpl-helper media`, the same separate GPL-3.0 program with its `media` subcommand, which links FFmpeg (LGPL-3.0 as shipped; nothing of it is linked into moqui): in Maximal and Enterprise (the `media` build feature; not Lite). `./moq build` builds its FFmpeg and the helper with media beside `moqui` ([Build-Test, The GPL helper](Build-Test.md#the-gpl-helper)); the archives and the desktop app carry it built with media; otherwise install it as for the mesh, built with `--features media` against `scripts/build-ffmpeg.sh`'s FFmpeg. Found by `media@helper-command` as the mesh's is. Without it the media services answer `notAvailable` and everything else works; with `media@enabled` on, the readiness check under Needs attention says so, and System › Monitor › Media shows what the helper said (its versions, codecs and hardware, jobs and failures) ([Media-Helper](interfaces/Media-Helper.md#the-servers-side)) |
| SSH | On by default, on every address at `ssh-server@port` (2222) with `ssh-server@access` `open` ([TUI](ui/TUI.md), [Sync](interfaces/Sync.md), [Git-Hosting](interfaces/Git-Hosting.md)); `moqui_conf__ssh_server__enabled=false` turns it off, `moqui_conf__ssh_server__host=127.0.0.1` keeps it on the machine |
| Plain HTTP | Off by default: `moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=true` (on `http-listen-port`, 8080) behind a proxy or load balancer that speaks plain HTTP to the server, with `webapp-list/webapp[webroot]@trusted-proxies` naming it ([behind a proxy](#behind-a-proxy-or-load-balancer)) |
| The dedicated gRPC port | Off by default: the OTLP receiver and the PASS authority answer gRPC over HTTP/2 on the HTTPS port; `moqui_conf__webapp_list__webapp__WEBROOT__grpc_listen_enabled=true` opens 4317 too |

### Malware scan

The server has no scanner of its own. It asks a [ClamAV](https://docs.clamav.net/) `clamd` that you install, run and keep up to
date, and sends it each file by clamd's `INSTREAM` command; nothing of ClamAV comes with the server. With
`resource-facade/malware-scan@address` empty, as shipped, no file is scanned. With an address:

- A file is scanned as it comes in, before it is stored: uploads of every application and of public shares, WebDAV, SFTP,
  chat files and the media of bridged numbers, PASS, git pushes, git LFS and mirrors, CI artifacts, and mail. The list, and what is not
  scanned, is in [Attack-Surface-Files](security/Attack-Surface-Files.md#the-malware-scan).
- A file in which something is found is refused; its sender is told that and no more. What was found, with the file's name, the
  way it came, who gave it and their address, is a line of the log and a row of `moqui.security.MalwareFinding`, which holders
  of `ADMIN_ACCESS_VIEW` read ([Logs](security/Logs.md)).
- While the scanner does not answer, every file is refused ("Try again later", HTTP 503; for a text saved as a file it is the
  form's error, HTTP 400), and mail waits on its server. The System home lists it under Needs attention.
- `max-scans` (8) files are scanned at a time, and one user or address has at most half of them; the others wait. The files of one
  request have `timeout-seconds` (60) together, the wait included, and are refused as above when it is over. A mail with a file
  that outlasts the scanner is taken in the third sync, with a text in the file's place.
- Mail with a bad attachment is delivered with a short text in the attachment's place
  ([Mail-Inbound](interfaces/Mail-Inbound.md#the-malware-scan)).

End-to-end encrypted files (the vault, encrypted chats and mail) are unreadable to the server, so to a scanner too: scan on the
devices.

In a container beside the server, with the port on this machine only (about 4 GB of memory for the signatures; the first
start downloads them):

```sh
podman volume create clamav-db
podman run -d --name clamav -p 127.0.0.1:3310:3310 -v clamav-db:/var/lib/clamav docker.io/clamav/clamav:1.4
```

```xml
<resource-facade><malware-scan address="127.0.0.1:3310"/></resource-facade>
```

From a package (`clamav-daemon` on Debian and Ubuntu, `clamd` on Fedora) clamd listens on a Unix socket named by
`LocalSocket` in its `clamd.conf`, `/run/clamav/clamd.ctl` on Debian: put that path in `address`, and the server's user in the
group that `LocalSocketGroup` names.

- clamd asks for no password and its TCP is not encrypted: use the Unix socket, loopback or a private network of the containers,
  never an address others reach.
- In `clamd.conf`, set `MaxScanTime` (milliseconds) under `timeout-seconds`, and `AlertExceedsMax yes`, whatever `max-bytes` is.
  clamd stops a scan itself after `MaxScanTime`, which as shipped may be longer than the 60 seconds the server waits: a file
  that takes it longer, which can be made on purpose, is then refused as one that could not be checked, and a mail with it is
  read again ([Mail-Inbound](interfaces/Mail-Inbound.md#the-malware-scan)). Without `AlertExceedsMax` a file past that time or
  clamd's other limits (`MaxFileSize`, `MaxScanSize`) is called clean, unread or read in part. `AlertEncrypted yes` refuses
  archives with a password, which no scanner reads.
- `max-bytes` stays at or under clamd's `StreamMaxLength` (both are 100 MB as shipped): clamd hangs up on a larger file, which
  may then be refused as one that could not be checked, even with `over-size="allow"`. For larger files raise clamd's
  `StreamMaxLength`, `MaxFileSize` and `MaxScanSize` together with it. `over-size="allow"` lets larger files through unscanned: anyone
  can make a bad file larger.
- `max-scans` stays under clamd's `MaxThreads` (10 as shipped), which all servers that use the clamd share: raise both together,
  for each server its part. A larger `max-bytes` may need a larger `timeout-seconds` and `MaxScanTime`.
- To try it, upload the [EICAR test file](https://www.eicar.org/download-anti-malware-testfile/): it is refused.

## Several sites by host name

One server can answer several host names with a different root screen for each, as Moqui Java does: separate sites
on sub-domains or related domains, such as a forum and a shop beside the business's own apps. It is not the default:
every host gets `webroot.xml`, the apps on paths under it, until a `root-screen` names another root for a host.
`conf/MoquiSitesConf.xml` is a working example (it uses mr-pass for the two public hosts).

```xml
<webapp name="webroot">
    <root-screen host="forum\.example\.org" location="component://mr-pass/screen/Pass.xml" framework-routes="refuse"/>
    <root-screen host="(www\.)?example\.com" location="component://example-site/screen/ExampleSite.xml" framework-routes="include"/>
</webapp>
```

- **Host.** A regular expression matched against the whole `Host` header, without its port, in lower case. The first
  that matches wins; `.*` (`webroot.xml`, in MoquiDefaultConf.xml) is the fallback.
- **The root screen** is a thin wrapper: a home page and the pages of its site, or one app at its root. Files beside it
  (`ExampleSite/` beside `ExampleSite.xml`) are served as `webroot/` is for `webroot.xml`. The shared `/js`, `/css`,
  `/libs` and `/images` come from `webroot.xml` when the wrapper's directory has no such file, and so do the error
  screens.
- **`framework-routes`** says what else the host gets. A conf whose `root-screen` patterns cannot be read (a pattern
  that is not a valid regex) refuses the framework's routes on every host until it is fixed:

  | Value | The host serves |
  |---|---|
  | not set | The root's own screens and the shared static files. The token routes, the servlets and the sockets answer as on every host (Moqui Java's behaviour) |
  | `include` | The root's own screens first, then `webroot.xml`'s for a first path name the root does not have: the shell (`/qapps`), sign-in, the apps, `/rest`, the PWA files and Web Push |
  | `refuse` | The root's own screens and the shared static files only. `/Login`, `/apps`, `/qapps`, `/rest`, the token routes, the servlets, the sockets, `/dav`, `/health`, `/metrics` and the gRPC services of the HTTPS listener are Not Found there, so nobody signs in to the framework on the host. Git and CI runners are the exception, each behind its own authentication and web protection: `/git/` (smart HTTP and LFS), git at a public site's page URL on a host that is also a `public-site`'s, and `/ci/runner/`. Use it for a public site |

- **Links.** A link made in a request to such a host keeps that host, with the webapp's scheme and port: only a host a
  `root-screen` pattern names counts, as a plain host name, never another `Host` header. On a `refuse` host it is
  `webapp-list/webapp[webroot]@http-host`'s, as a link made outside a request (mail, a report, a job) always is: such links are often to the
  apps, which that host does not serve.
- **Sessions.** The session cookie is tied to its host, with no cookie domain: a person signs in to each host. Over
  https it is `__Host-moqui.session`, which no other host of the domain and no plain-http page can set or shadow; a
  browser that still holds a `moqui.session` cookie from an older server signs in once again. On a dev instance the
  port it listens on follows the name (`__Host-moqui.session.8443`): a browser keeps one set of cookies for every port
  of a host, so two dev servers on localhost would otherwise sign each other's users out. A
  deployment's own sites share accounts through SSO; mr-pass's Account does that for PASS sites. A server that is the
  sign-in provider for its own other hosts is later work.
- **Per origin.** Each host is its own origin: CORS, the service worker, the PWA manifest and Web Push subscriptions
  are each host's.
- **Public sites.** An mr-pass host has its `public-site` (the site id and the app at `/`) and a `root-screen` naming
  the same `Pass.xml` with `framework-routes="refuse"`. The site id is bound by the conf, never by a request
  ([mr-pass Deployment](../runtime/components/addon/mr-pass/docs/Deployment.md)).
- **Each host** needs a DNS record and a certificate for its name ([Certificates](#certificates)). Behind an edge node
  each is an `EdgeHost` of the pairing, added on the local node's System › Edge Node, passthrough or terminate
  ([A local server with an edge node](#a-local-server-with-an-edge-node)).

## Public demo server

A server where anyone can try the apps with the `john.doe` / `moqui` login. It runs on the production purpose with
`conf/MoquiDemoConf.xml`, which loads the demo component (`runtime/components/dev/demo`) and loads all data, demo users
included, on the first start:

```sh
./moq load --release -c conf/MoquiDemoConf.xml
./moq save-db --release demo                    # the database to go back to
./moq run-production --release -c conf/MoquiDemoConf.xml
```

The component keeps the apps writable and takes away running code or SQL, bulk import and export, the file manager,
writes in Tools and System, SSH, WebDAV, MCP, A2A, the LLM gateway, mail to other hosts, and changes that would lock
visitors out of the shared login ([its README](../runtime/components/dev/demo/README.md)). Restore the saved database on
a schedule with `./moq reload-save --release demo`, with the server stopped. Do not run a demo as `moqui_conf__instance__purpose=dev`:
the Dev AIDE loads there. The project's own demo server, with its container, its nightly reset and mr-pass's Shop on a host of
its own, is in [`runtime/conf/demo-server`](../runtime/conf/demo-server/README.md).

## A local server with an edge node

An edge node is a small server in the cloud in front of a local server, which dials out to it and keeps one link
open ([plan](../plans/archive/Edge-Node.md)). The local server needs no open port, port forward or fixed address. Through
the edge node go: the local node's apps and its SSH server, mail (with the MTA in moqui on port 25, or Postfix and
Rspamd beside the edge node), chat providers' webhooks and MMS files, and mr-pass's public sites, which call the local
node as their PASS authority, the media of calls, with TURN, whose recordings come back to the local node, XMPP
clients through its tunnel ports, and phone calls (SIP trunks and outside phones), with a voicemail fallback while the
local node is away.

```
 visitors, mail servers, chat and phone providers
    |  443, 25, 3478, 10000 (UDP), 5060/5061, 5222/5223, edge@ssh-tunnel-port
 edge node      conf/edge/MoquiEdgeConf.xml    base components and mr-pass; the link's queue and copies
    ^  the local node dials 443 and keeps one link open
 local node     conf/edge/MoquiLocalConf.xml   the apps and the data, in the office or at home
```

The confs, the `.env` names each node needs and the commands are in
[runtime/conf/edge](../runtime/conf/edge/README.md); each conf's comments say what each setting does. The edge node
runs the Maximal package, or Enterprise with an external database (both have the link), with the base components and
mr-pass (`./moq component-get edge`). Its HTTPS listener needs a WebPKI certificate ([Certificates](#certificates)),
which local nodes check when they pair, and no TLS-terminating proxy in front: the link needs ALPN and client
certificates end to end. If a proxy is in front of it, name it in `webapp-list/webapp[webroot]@trusted-proxies`; on an edge node a
client-IP header with no trusted proxies is ignored.

The browser terminal goes through too, in both web access modes: a client of the edge node is another machine to the
local node, so a dev local node's command line and shells need `moqui_conf__terminal__remote=true` and a recent sign-in there, and a
dropped link resumes each terminal by the count of what it drew ([Terminal](ui/Terminal.md#the-desktop-and-mobile-apps-and-phones)).

**Attach a local node in one sitting.**
1. Set up the edge node from its README: its `.env`, a certificate, and a start with `conf/edge/MoquiEdgeConf.xml`. In
   its System › Edge Clients › Clients, make a pairing code. Clients also lists the paired nodes, pings and revokes
   them, and shows the edge node's link key fingerprint; Domains has their host names and what each claims, and Ports
   their tunnel ports.
2. On the local node, in System › Edge Node, choose **Pair with an edge node**. Pairing writes `edge/node@url`,
   `edge/node@pin` and `edge/node@id` to `runtime/.env`, keeps `edge/node@key` as a secret in the database, and brings the
   link up; unpairing removes them.
   The wizard's steps:
   1. **Edge node.** Its address and the pairing code.
   2. **Connect.** Check its name and link key fingerprint against Edge Clients. Next pairs and waits for the link.
   3. **Discover.** What the edge node offers, as a form with each area on or off and this node's choices filled in:
      host names (public DNS names, passthrough or terminate), mail domains and which mail goes out through the edge
      node, chat bridges, PASS sites, XMPP, calls and phones.
   4. **Apply.** The whole setup is checked first, and nothing changes when any of it is not right. The edge node's
      part goes first: it takes only this node's names, and refuses a name another node holds and its own names. Then
      this node's part, listed in [`MoquiLocalConf.xml`](../runtime/conf/edge/MoquiLocalConf.xml)'s comments; the host
      or server each mail row had is kept (`edgePriorSmtpHost`, `edgePriorServerId`), and unpairing puts it back.
      Every replicated set is sent whole again. An area turned off is left as it is. Then the DNS records to set, each
      looked up live (Check again looks again).
   5. **Test.** Next of Apply runs it. Each area a pass, fail or not-checked line, with round trips on the queue and no outside mail or
      provider: the link, mail in (the edge node takes mail for a hosted account's address), mail out (the system's
      and the accounts' servers are on `edge:`, and the edge node can send: its DKIM key, or its Postfix relay
      answering), the webhooks, PASS, XMPP, calls and phones (the last three as their guides say). Test again runs it again; Continue anyway goes on with a failure; Finish shows the status.
3. Set each chat provider's webhook URL to `<the edge node's address>/channels/<chatBridgeId>/webhook`.

The status screen shows what is set up, with Set up again, which opens the wizard at Discover. Edge Clients › Domains
shows what each node's setup sent. The offer is read fresh each time; a page waits at most 3 s for it, and says when the edge
node is not answering. The area names in the edge node's Hello are
read at its start, so restart it after changing its chat or PASS settings; its mail and XMPP areas are as its SMTP
listener and conf tunnel ports are, which turn on and off while it runs: a link already up is told within a Ping
(15 s). A name the operator adds by
hand on Edge Clients is not checked against the edge node's own names.

**Web access.** Point each host name's DNS at the edge node; in the office's DNS the same name can point at the local
node. A name is **passthrough**, the default (the edge node sends the connection down the link before any TLS, and the
local node ends the TLS with its own certificate, so the edge node sees no content; over plain HTTP it sends a GET
or HEAD with no key or session token to https and refuses anything else with 403), or **terminate** (the edge node
ends the TLS, runs its web protection, and shows an offline page while the link is down). The apps, `/notws` and the
other sockets, DAV and git over HTTPS work in both, and the local node's logs and web protection see the client's
address.

**Each area**, with its settings in the confs' comments and its detail in its guide:

| Area | Guide |
|---|---|
| Mail in and out, the DNS to publish, Postfix and Rspamd beside the edge node | [Mail-Inbound](interfaces/Mail-Inbound.md#the-edge-node-as-the-gateway) |
| Chat webhooks and MMS | [SMS](interfaces/SMS.md), [Chat-Bridges](interfaces/Chat-Bridges.md) |
| PASS sites, with the local node as their authority | mr-pass [docs/Deployment.md](../runtime/components/addon/mr-pass/docs/Deployment.md), An edge node as the PASS server |
| Calls: the media node and TURN; recordings | [WebRTC](interfaces/WebRTC.md#the-edge-node-as-media-node), [TURN](interfaces/TURN.md#on-an-edge-node), [Call-Recording](interfaces/Call-Recording.md) |
| Phones: trunks, outside phones, the fallback while the local node is away | [SIP](interfaces/SIP.md#behind-an-edge-node), [Voicemail](interfaces/Voicemail.md#while-the-local-node-is-away) |
| XMPP clients through the tunnel ports | [XMPP](interfaces/XMPP.md#behind-an-edge-node) |
| SSH through the tunnel port | [`MoquiEdgeConf.xml`](../runtime/conf/edge/MoquiEdgeConf.xml)'s comments; [Attack-Surface](security/Attack-Surface-Cluster-Edge.md#edge-node), SSH tunnel port |
| Git hosting and CI: the URLs, the SSH tunnel's clone URLs, uploads, refusing hosts, runners' tokens | [Git-Hosting](interfaces/Git-Hosting.md#behind-a-front-or-edge-node-and-in-a-pool), [Pipelines](interfaces/Pipelines.md#behind-a-front-or-edge-node-and-in-a-pool) |
| Work over the link: delegated services, the queue, replicated sets | the `<edge>` element in `MoquiEdgeConf.xml` and `MoquiDefaultConf.xml`; [plan](../plans/archive/Edge-Node.md) §5.2 |

System › Edge Node shows the outbox and the replicated sets, with Pause and Resync; Edge Clients shows each node's
queue and sets. The edge node's database holds the queue, and its conf sets the backup job running
(`database-backup@scheduled`).

**A cluster or a standby behind it.** Every member of a local cluster links on its own, and the edge node pools and
balances them ([A local cluster with an edge node](#a-local-cluster-with-an-edge-node)). A second machine started
when the first one dies takes over the pairing ([A local node with a standby](#a-local-node-with-a-standby)).

**Several edge nodes.** The edge node can be a cluster, each local node linked to every member ([An edge
cluster](#an-edge-cluster)).

**Not built** ([Edge-Node2](../plans/archive/Edge-Node2.md#22-not-built)): a PASS read cache on the edge node, and monitoring
over the link.

## An all-in-one node

A full server, with its own users, apps, data, mail domains, chat bridges, calls and XMPP domain, can also be the edge
node of one local node, such as a desktop node ([plan](../plans/archive/Edge-Node.md#10-all-in-one-node-e12) §10). The local
node pairs and runs the wizard as with a dedicated edge node (above), and sees no difference.

```
 visitors, mail servers, chat and phone providers
    |  443, 25, 3478, 10000 (UDP), 5060/5061, 5222/5223 (its own XMPP), the local node's XMPP tunnel ports
 all-in-one node   conf/all-in-one/MoquiAllInOneConf.xml   its own apps and data; the local node's queue and copies
    ^  the local node dials 443 and keeps one link open
 local node        conf/edge/MoquiLocalConf.xml            the apps and the data
```

- **Conf.** Run `conf/all-in-one/MoquiAllInOneConf.xml` (`moqui_conf__instance__node_role=all-in-one`) with the server's full runtime, on
  the Maximal package. The `.env` names and the commands are in
  [runtime/conf/all-in-one](../runtime/conf/all-in-one/README.md). It needs what an edge node needs: a WebPKI
  certificate on the HTTPS listener, `edge@public-addresses`, and the edge node's mail, calls and SIP properties in
  `.env`. It takes the link and never dials an edge node itself. Its conf sets the backup job running: the queue is in
  the server's database.
- **Each item has one owner.** The server's own host names, mail accounts, chat bridges, numbers, calls and XMPP
  domain are served here as on a normal node; the local node's `EdgeHost` names, recipients, bridges, numbers and calls
  go over the link. A mail domain may be split by address.
- **Claims both sides make.** The server's own items win. The wizard's Configure refuses the local node's bridges,
  XMPP domain, SIP domain, numbers and a mail domain the server holds whole (its `mail-delivery@bounce-domain`). A
  replicated record that claims a server's item is not applied: System › Edge Clients › Domains lists it under Replica conflicts,
  with Check again. The server's own setup refuses an address, bridge or number the local node holds. An address both
  sides hold gets 451 at `RCPT TO`, and a bridge both hold gets 409 at its webhook; each is logged.
- **XMPP.** The server's XMPP server keeps `xmpp-server@port` and `xmpp-server@tls-port`. Give the local node's domain tunnel ports
  of their own, such as `moqui_conf__edge__xmpp_port=5242` and `moqui_conf__edge__xmpp_tls_port=5243`, named in that domain's SRV records. A
  tunnel port the same as the server's own is off, with an error logged.
- **PASS.** With only the server's own sites, mr-pass keeps its local authority (`pass@backend-url` empty). To serve
  the local node's sites too, set `moqui_conf__pass__backend_url=edge:`: a site the local node's Configure names goes
  down the link to it, and every other site is the server's own and runs in local mode. The server's own sites are
  its `public-site` bindings, which no local node may name (mr-pass `docs/Deployment.md`).
- **Limits.** One paired node. Its load shares the server's CPU, bandwidth and media ports. The queue is in the
  server's database, so the server's backups cover it. Unpairing leaves the server's own services as they were.

A clustered all-in-one server takes links on every member, as an edge cluster does ([An edge
cluster](#an-edge-cluster)). Several paired nodes: [Several local nodes on one edge node](#several-local-nodes-on-one-edge-node).

## Several local nodes on one edge node

One edge node can serve several local nodes, each on its own database with its own domains: branch offices, or the
separate organizations of one group ([plan](../plans/archive/Edge-Node2.md#41-domains-on-one-edge-node) §4.1). Each local node
pairs and runs the wizard as it would alone; each is a pairing on the edge node, and the edge node routes each name,
address, number, bridge, domain and site to the pairing that owns it.

```
 visitors, mail servers, chat and phone providers
    |  443, 25, 3478, 10000 (UDP), 5060/5061, 5222/5223, a tunnel port per local node for SSH
 edge node      conf/multi-domain/MoquiEdgeConf.xml    the links' queues and copies, one pairing per local node
    ^  each local node dials 443 and keeps its own link open
 local node A   conf/multi-domain/MoquiLocalConf.xml   its apps and data, with its own domains
 local node B   conf/multi-domain/MoquiLocalConf.xml   its apps and data, with its own domains
```

The confs, the `.env` names and the commands are in [runtime/conf/multi-domain](../runtime/conf/multi-domain/README.md).

1. Set up the edge node as for one local node, from `conf/multi-domain/MoquiEdgeConf.xml`.
2. For each local node: make a pairing code on the edge node (System › Edge Clients › Clients), and pair and run the
   wizard on the local node. Give each local node its own `xmpp-server@domain` and `sip-server@domain` first.
3. Check Edge Clients › Domains: each local node's host names, mail domains, XMPP domain, SIP realm and numbers, chat
   bridges and PASS sites, and any record refused because another node claimed its item.
4. For SSH, give each local node a tunnel port of its own on Edge Clients › Ports.

- **The first claim holds.** A host name, XMPP domain, SIP realm or PASS site another local node named first is refused
  in the wizard's Apply ("another node has this name"), and on Edge Clients › Domains for a host name added by hand.
  A replicated mail address or number another local node holds is kept as a replica conflict, shown on Domains with
  Check again; an address two nodes both have gets 451 at `RCPT TO` until one lets it go. Chat bridge ids may be the
  same on two nodes: a webhook goes by the request's host name first.
- **Each area by its owner.** Web access by host name; mail in by the recipient's address, the most specific match
  first; chat webhooks by the bridge within the host name; PASS by the site a local node's setup names; XMPP by the
  domain a client names, on one pair of ports; SIP by the number dialled and the phone's realm; calls by the room's
  node, with a TURN secret per pairing; delegated calls and the queue by the owner of the item. A call with no owner is
  refused while more than one local node is paired.
- **Limits per local node.** The queue's size cap holds for each local node alone, and a local node's own cap is set
  on Edge Clients › Clients (Queue cap). Mail delivery gives each local node with mail due an even share of its
  sessions. Call legs have a cap per local node (`edge@call-legs-per-pairing`).
- **Isolation.** Reasonable, not multi-tenant: one operator runs the edge node, and the local nodes belong to one
  organization or to related ones. Shared: the edge node's addresses and mail reputation, its DKIM key (published in
  each domain), its media and TURN ports, web protection's counts, CPU and bandwidth. Revoking a local node ends its
  link and its TURN access.

**Not built** ([Edge-Node2](../plans/archive/Edge-Node2.md#22-not-built)): an operator per local node with a view of its own.
A local node may be a cluster: its members are one pairing ([A local cluster with an edge
node](#a-local-cluster-with-an-edge-node)).

## A local cluster with an edge node

An edge node can be the load balancer of a local cluster ([plan](../plans/archive/Edge-Node2.md#44-pools-load-balancing)
§4.4). The cluster pairs once; every member then links on its own with the pairing's key, and the edge node pools the
members linked for the pairing and balances its names over the live ones. The members need no load balancer of your
own, and no open port, port forward or fixed address.

```
 visitors, mail servers, chat and phone providers
    |  443, 25, ...
 edge node     conf/edge/MoquiEdgeConf.xml                      pools the pairing's members; its queue and copies
    ^  each member dials 443 and keeps its own link open
 member 1   member 2   member 3     conf/local-cluster/MoquiPooledConf.xml; 8444 between members only
    +----------+----------+
       shared Postgres
```

The confs, the `.env` names and the commands are in [runtime/conf/local-cluster](../runtime/conf/local-cluster/README.md).
The cluster itself is as in [Cluster](#cluster): one external database, the same secrets, a distinct instance id.

1. Set up the edge node as for one local node. Start the first member, and pair it and run the wizard (System › Edge
   Node) as for one local node.
2. Copy its whole `.env`, with what pairing wrote, to each other member, add that member's own `cluster-member@base-url`,
   and start it from the first one's recovery bundle, as in [Cluster](#cluster) (Steps, 2). Never copy `runtime/db`: each member keeps its own instance id and member key there.
3. Check System › Edge Clients › Clients on the edge node: each member under Members, linked and live.

- **Joining.** While a member is linked, a new one is admitted only when a linked member's cluster lists it as live:
  a member joins the cluster first, then links. Anything else with the key, such as a staging copy on another
  database, is refused "join the cluster first" and shown under Members. With none linked the key admits, which is
  how a pool starts and how it comes back after every member was down. Each member's own key is pinned for its id; a
  member made again with a new key is refused until its key is forgotten (Members, Forget key).
- **Members.** Clients shows each member: linked and live in its cluster; live but not linked, a fault to look at;
  linked with a stale heartbeat; on another version than most of the pool; stopped; refused. Each member's own System
  › Edge Node shows its cluster as its links tell the edge node.
- **Draining and rolling upgrades.** Drain a member before stopping or upgrading it, on its own System › Edge Node or
  on the edge node's Members: it finishes what it has, gets no new work, and its `/health` answers 503. A member also
  says when it is starting or stopping. Drain, stop, upgrade, start, resume, one member at a time.
- **Work from the pool**, replication and shared bans: [Cluster, What is shared and what is
  not](#what-is-shared-and-what-is-not), With an edge node.
- **Git hosting and CI** behind the edge node and in the pool (the URLs to set, the SSH tunnel, the shared SSH host
  key and LFS key): [Git-Hosting](interfaces/Git-Hosting.md#behind-a-front-or-edge-node-and-in-a-pool),
  [Pipelines](interfaces/Pipelines.md#behind-a-front-or-edge-node-and-in-a-pool).
- **Drain the last live member** only to take the pairing offline: its names get the offline page, or a refused
  connection, until it resumes.

**Balancing.** The edge node spreads a pairing's work over its members that are linked and live, each kind its own way:

| Traffic | To the member |
|---|---|
| A terminate host's requests | Of the session cookie (`__Host-moqui.session` over https, else `moqui.session`, or the host's own, set on Edge Clients › Domains), by rendezvous hashing over the live members, so a browser stays on one member and every edge node picks the same; with no cookie, in turn. A WebSocket as its opening request |
| A passthrough host's connections, SSH and XMPP tunnels | Of the client's address, an IPv6 address by its /64 |
| PASS authority calls | Of the session handle while a sign-in is in progress, else the one with the fewest calls in flight |
| Delegated calls | Of the call's conversation (its call session, else its phone call), so one call's events reach one member |
| Call signaling | The member whose socket bound the leg |

A member whose requests fail or time out three times in a row is set aside for 30 seconds, then tried again; with every
member set aside they are all tried. A request that fails before any byte of an answer goes once more to another
member when it is a GET or HEAD with no body, or when it was never sent; nothing else is sent twice. A member that
stops moves only its own clients, and they stay signed in: sessions are rows in the pool's database. The defaults are
the `<edge>` element's `sticky-cookie`, `set-aside-failures` and `set-aside-seconds`. A forwarded request waits for its
answer while its body keeps moving, a gap of `forward-idle-seconds` (120) at most, and then `forward-head-seconds`
(3600) once it is all sent, so an upload answered once it is stored (Git LFS, CI artifacts) is not cut off. A GET or
HEAD with no body waits `forward-first-byte-seconds` (30) for its answer's head, so one held by a hung member goes to
another and the hung one is set aside; a first-byte timeout that goes to no other member (there is none, or it was the
second try) is not counted against the member, and any other request with no body (a POST) is never sent again and
waits `forward-head-seconds`. The edge node's own `request-timeout` does not apply to a request it forwards;
the member's does. System › Edge Clients › Balancing shows each member's requests in flight and in all and whether it
is set aside (`get#EdgeBalancing`), and the `moqui.edgelink.requests`, `retries` and `set_asides` counters name the
pairing and the member.

## A local node with a standby

A local node paired with an edge node can have a hot standby: a second machine, started when the first one dies, that
takes its place at the edge node ([plan](../plans/archive/Edge-Node2.md#45-failover-to-a-standby) §4.5). Nothing starts it by
itself: a person does, or automation the operator adds, such as a monitor of the first machine.

```
 visitors, mail servers, chat and phone providers
    |  443, 25, ...
 edge node        conf/edge/MoquiEdgeConf.xml                 holds the queue and mail while no machine is linked
    ^  one machine at a time dials 443
 first machine    conf/local-failover/MoquiLocalConf.xml      the apps and the data
 standby          conf/local-failover/MoquiLocalConf.xml      started when the first machine dies
```

The conf, the `.env` names and the commands are in
[runtime/conf/local-failover](../runtime/conf/local-failover/README.md).

- **The standby** has the same runtime and `.env` (the settings, with the edge node's address and pin) and an instance id
  and member key of its own (never copy `runtime/db`). The secrets are not in `.env`: the crypt pass, and the keys that open
  those in the database, the pairing's key among them, come with the first machine's recovery bundle (`moqui operator init
  --from FILE`). A standby restored from it waits [sealed](#sealed-start) for the first machine's recovery shares (`moqui
  operator unseal --recovery`), unless `moqui operator rekey --method ... --recovery` gave it a method of its own before,
  which needs the shares and no server. Automation that starts it needs an automatic method (`tpm`, `kms`, `transit`).
  Its data is one of: the same external database; a replica that is promoted before it starts; or the last backup
  restored (`moqui load-save`), mirrored off the first machine ([Backups](#backups)). `load-save` opens the seal by an
  automatic method, or asks at a terminal for the passphrase or the first machine's recovery shares; automation that restores
  a backup needs an automatic method.
- **Taking over.** With none of the pairing's members linked, the edge node admits the standby: it gets every name of
  the pairing, replication starts with full sends, and the queue delivers. The takeover is noted on the pairing
  (System › Edge Clients › Clients, Takeovers) and sent as a notification to the edge node's administrators. To have
  a new node wait for an administrator's approval instead, set New nodes to Held for approval there; Approve is then
  on its row under Members.
- **After a restore from a backup**, the standby lacks what was delivered since. On Clients use Deliver again with
  the backup's time: the edge node keeps delivered items for the queue's retention period (`queue-retention-days`),
  and the receipts make an item the standby already has do nothing.
- **The first machine coming back** is refused while the standby has the pairing, and after it too, until the
  operator lets it link again on Takeovers, so the two never trade the link with two copies of the data. Make it the
  new standby, or a member of the standby's cluster on the same database.
- **While no machine is linked** the edge node holds what it holds for any local node that is away: the queue for its
  retention period, mail for the replicated recipients, the voicemail fallback and the offline page.

## An edge cluster

Several edge nodes can share one external database and take links, for an edge node that can fail or more capacity at
the edge ([plan](../plans/archive/Edge-Node2.md#46-a-cluster-of-edge-nodes) §4.6). Each local node pairs once, with any member;
every member's answer lists the cluster's live members with their link addresses, and the local node links to each,
takes requests and items from each, and keeps the list in `runtime/db/edge_members`, so a restart finds a member when
the one it paired with is gone.

```
 visitors, mail servers, chat and phone providers
    |  443, 25, ...                                      an A, MX and SRV record for each member
 edge 1     edge 2     conf/edge-cluster/MoquiEdgeConf.xml; 8444 between members only
    +----------+       shared Postgres: the queue, pairings, host names, copies
    ^  each local node dials every member
 local node    conf/edge/MoquiLocalConf.xml (or each member of a local cluster, conf/local-cluster/MoquiPooledConf.xml)
```

The conf, the `.env` names, the DNS records and the commands are in
[runtime/conf/edge-cluster](../runtime/conf/edge-cluster/README.md). The members are a cluster as in
[Cluster](#cluster): one external database, the same `.env` and secrets, a distinct instance id each.

1. Start the first member and make its seal, as in [Cluster](#cluster) (Steps, 1): that makes its secrets, among them
   `edge@link-key`, the one link key every member presents and every local node pins. They are [sealed](#where-secrets-live), not in `.env`.
2. Copy its `.env`, for the settings, to each other member and start that from the first one's recovery bundle, as in
   [Cluster](#cluster) (Steps, 2). Give each member its own `cluster-member@base-url` and
   `edge@link-url` (its own public `https` address, where local nodes dial it), and its own mail, media and SIP
   addresses.
3. Check System › Edge Clients › Edge cluster on any member: each member live, with its link address. It warns of a
   live member with no usable address while there is more than one.
4. Pair each local node as with one edge node. Its System › Edge Node lists a link to each edge member, its state and
   round trip, and which one carries its work up.

- **Work down** (requests, delegated calls, queue delivery, PASS) comes from each member, each item claimed by lease in
  the shared database, so it is applied once. **Work up** (the local node's outbox, replication, its call and SIP
  rows) goes over one link at a time and moves when that link ends.
- **By area.** Web, webhooks, PASS pages and tunnels: any member. Mail in: any member, each building its recipients
  from the shared copies and again when any member applies a change; mail out: any member claims a delivery row
  ([Mail-Inbound](interfaces/Mail-Inbound.md)). Calls: each member is a media node with its own public address and
  TURN, and the local node keeps a media node row, a SIP node row and a TURN secret for each member it links to; a
  call's legs are all on one member ([WebRTC](interfaces/WebRTC.md), [TURN](interfaces/TURN.md)). SIP: every member
  loads every trunk and one registers them at a time, by a lock row (Edge cluster shows which); a phone's binding names
  the member it registered with, and it rings only for calls whose media is on that member; the registrar's nonces are
  per member, so a phone that reaches another member is challenged again ([SIP](interfaces/SIP.md)).
- **Stopping a member** leaves the others serving its names: DNS sends visitors to each member's address, so a client
  of the stopped one retries another record, and each local node's other links carry its work.
- **A clustered all-in-one server** takes links on every member the same way: `moqui_conf__instance__node_role=all-in-one` on each, on one
  external database.

**Before the cluster** a front node can face visitors and mail servers: [Full stack](#full-stack). **Not built**:
cascading call media between edge members (so a phone on one member rings for a call whose media is on another).

## A front node

A front node has the front option set alone (`moqui_conf__instance__node_role=front`, [plan](../plans/archive/Edge-Node2.md#47-a-front-node) §4.7):
web access by host name, terminate or passthrough; load balancing over a pairing's members, sticky by the session
cookie, with health and set-aside; web protection with rules per host; TLS and certificates; TCP ports; the offline
page. It has none of the edge set (no mail, call media, TURN, SIP, XMPP server, queue, delegated calls, replication or
mr-pass) and starts none of it even with its ports set. Its database holds its pairings, host names, ports and
certificates, and no business data. It dials no other node: the nodes behind it pair with it and dial it.

Before a local cluster it is the cluster's load balancer and web protection, with none of the edge node's comms: the
cluster keeps its own mail, chat, calls and phones, or has none. Before an edge cluster it is the [full stack](#full-stack).

```
 visitors (and mail servers, with an smtp port)
    |  443 (25, ...)
 front node     conf/front/MoquiFrontConf.xml          pairings, names, certificates; no data
    ^  each member dials 443 and keeps its own link open
 member 1   member 2   member 3     conf/front/MoquiLocalConf.xml; 8444 between members only
    +----------+----------+
       shared Postgres
```

The confs, the `.env` names, the DNS and the commands are in [runtime/conf/front](../runtime/conf/front/README.md).

1. Start the front node, with a certificate for its own name. Start the first member of the cluster.
2. Make a pairing code on the front (System › Edge Clients › Clients) and pair the first member with it (System › Edge
   Node; the Pair screen shows the role, front, before the code is spent). Run the wizard: host names and XMPP.
3. Copy that member's `.env` to each other member, with its own `cluster-member@base-url`, and start it from the first one's
   recovery bundle, as in [Cluster](#cluster) (Steps, 2).

- **The front pairing.** Pairing with a node whose role is `front` writes `edge/front-node@url`, `edge/front-node@pin`
  and `edge/front-node@id`, and keeps `edge/front-node@key` as a secret in the database: a pairing of its own beside any edge pairing (`edge_node_*`). It carries web
  access and ports only: no queue, delegated calls, replication, call or SIP rows. System › Edge Node shows it, and
  Unpair (or Unpair front, beside an edge pairing) ends it.
- **The pool, balancing, admission, draining and shared bans** are as with an edge node
  ([A local cluster with an edge node](#a-local-cluster-with-an-edge-node)). A ban a member starts is told up the link,
  and the front refuses that client for the pairing's names.
- **Mail in** through the front: port 25 as a TCP port of kind SMTP for the pairing (System › Edge Clients › Ports),
  each connection passed to a live member's SMTP listener with a PROXY header naming the client, the listener in
  internet mode on every member ([Mail-Inbound](interfaces/Mail-Inbound.md)); this path to a local cluster has no test
  yet (an edge cluster's has). Mail out is the cluster's own server.
- **Not through a front:** call media, TURN and SIP. A local cluster's calls use its own media nodes at addresses of
  their own ([WebRTC, Cluster](interfaces/WebRTC.md#cluster)).
- **Your own load balancer** in place of a front node stays supported ([Cluster](#cluster)). Before an edge cluster it
  must pass TLS through with a PROXY header, since the links need ALPN and client certificates end to end.
- **Two front nodes** are a cluster of front nodes: one external database and one `.env`, each with its own
  `edge@link-url`, and each node behind them links to every member, as with an [edge cluster](#an-edge-cluster). The
  names' address records name each front member.

## Full stack

A front node before an edge cluster, before a local cluster ([plan](../plans/archive/Edge-Node2.md#3-topologies) §3, §4.7): for
a higher-volume shop or other public site on mr-pass. The front faces visitors and mail servers; the edge cluster serves
the mr-pass sites, the mail edge, chat webhooks, calls and SIP, and the queue of its local nodes; the local cluster
holds the apps and the data and is the sites' PASS authority. Any one node below the front can stop and the site stays
up.

```
 visitors, mail servers, chat providers                calls, TURN, SIP trunks and phones
    |  443, 25                                              |  each edge member's own address
 front node      conf/full-stack/MoquiFrontConf.xml          |
    ^  each edge member dials the front: one pairing        |
 edge 1   edge 2   conf/full-stack/MoquiEdgeConf.xml       <-+   shared Postgres
    ^  each local member links to every edge member, at its link name through the front
 local 1  local 2  conf/full-stack/MoquiLocalConf.xml            shared Postgres; the PASS authority
```

The confs, the `.env` names per tier, the DNS and the order to pair are in
[runtime/conf/full-stack](../runtime/conf/full-stack/README.md). Each cluster is as in [Cluster](#cluster); the edge
cluster as in [An edge cluster](#an-edge-cluster).

1. Start the front node. Start the edge cluster and give its own name (`webapp-list/webapp[webroot]@http-host`, at the members' own
   addresses) a certificate (below). Pair one edge member with the front (System › Edge Node, Pair with a
   front node) and copy the `front_node_*` lines to every edge member. On the front, add port 25 of kind SMTP for the
   edge cluster's pairing (Edge Clients › Ports).
2. Start the local cluster, pair one local member with the edge cluster at the edge cluster's own name, run the wizard
   (host names, mail, chat, calls, phones, PASS), and copy its `.env` to the other local members, which start from its
   recovery bundle as in [Cluster](#cluster) (Steps, 2).
3. Create the sites on the authority with the hosts the edge members' `public-site` bindings name.

- **The edge members' role.** `front_edge` (the conf's default): the members forward their local nodes' names, which
  they give the front, and a local node has one pairing. `edge`: the members forward no web access and bind no tunnel
  port, so each local node pairs with the front too (a second pairing, the same Pair flow) for its names, XMPP domain
  and ports, and with the edge cluster for the rest.
- **What the edge members give the front.** Their sites' hosts and chat address's host as terminate hosts, so the
  front sees the session cookie and keeps a browser on one edge member; with `front_edge`, every name of their local
  nodes in its mode. A name another pairing of the front holds is refused and given again after a minute.
- **The local nodes' links through the front.** Each edge member names its `edge@link-url` in its Hello; the front
  keeps the host as that member's link name (Edge Clients › Domains) and passes its connections through untouched to
  that member alone, picked by the server name before the link's ALPN. A local node dials each edge member there, so
  the edge members need no inbound port for links. A link name is never balanced: while its member is not linked it is
  refused. The front is then a single point for the links as well as the web: while it is down the local nodes'
  queue, delegated calls and replication stop too. Set an edge member's `edge@link-url` to a name at its own address
  instead (443 open on it) to keep the links up without the front.
- **The edge members' first certificate.** An edge member with no certificate, or only the self-signed one it makes
  for want of one, starts no link server (no EdgeServer, no relay down), and an ACME standby listener takes no links,
  so a link name's first certificate cannot come through the front. Give the edge cluster's own name (`webapp-list/webapp[webroot]@http-host`, its System app, with address records at the
  members' own addresses) a certificate first: System › Certificates with ACME at a member, which answers the
  challenge on its own 443, or a copied one in `runtime/cert`. The `AcmeCertificate` rows are shared, so every member
  writes it. Pair the local nodes there, or at a link name once its certificate is set up the same way.
- **Mail.** The MX of each domain names the front; its port 25 passes each connection to a live edge member's SMTP
  listener with a PROXY header, and the member makes every check as for a direct connection. Mail out leaves from each
  edge member's own address, so reverse DNS and SPF name the edge members. Set `edge@mx-host` on every edge member to
  the front's name, and `edge@mail-addresses` on each to its own addresses (its `edge@public-addresses` stays the
  front's, for the host names' A and AAAA records): the wizard then checks the MX at the front's name and an SPF record
  with an `ip4:` or `ip6:` for every live member's mail addresses, which it suggests, since `v=spf1 mx` would authorize
  the front. STARTTLS ends on the member, so the MX name's certificate goes on every member
  ([Mail-Inbound](interfaces/Mail-Inbound.md)).
- **Not through the front:** call media, TURN and SIP are at each edge member's own address, with their own records
  ([WebRTC](interfaces/WebRTC.md), [TURN](interfaces/TURN.md), [SIP](interfaces/SIP.md)).
- **Web protection** on every tier: the front's first, by the visitor's address; each edge member's and each local
  member's by the client its link names. A ban goes up only the links of the node that started it and is not told
  on: a local member's ban reaches its edge members (and the front only by its own front pairing, with `edge`
  members); an edge member's reaches the front, which refuses that client for the edge cluster's names.
- **PASS.** The sites are on the edge members (`moqui_conf__pass__backend_url=edge:`), each host the root of mr-pass's `Pass.xml`;
  every edge member calls the local cluster as the authority down its own link (mr-pass's `docs/Deployment.md`, Full
  stack).

## Cluster

Several members share one database and run behind a load balancer. Members find each other in the
`moqui.server.ClusterMember` table, with heartbeats on the database clock; there is no Hazelcast or Redis. Over gRPC on
TLS with client certificates they send each other entity cache clears, notifications, co-editing updates, session ends
and call signaling.
Sessions are rows in the shared database, so any member can serve any request.

```
                   clients
                      | https
               load balancer             webapp-list/webapp[webroot]@trusted-proxies on each member
           +----------+----------+
       member 1   member 2   member 3    conf/local-cluster/MoquiLocalConf.xml; 8080 from the load balancer, 8444 between members only
           +----------+----------+
              shared Postgres            database-conf-name=postgres
```

Every member runs `conf/local-cluster/MoquiLocalConf.xml`; the `.env` names and the commands are in
[runtime/conf/local-cluster](../runtime/conf/local-cluster/README.md), and the conf's comments say what each setting
does. An edge node can take the load balancer's place: [A local cluster with an edge
node](#a-local-cluster-with-an-edge-node).

### Requirements

- **One external database.** Postgres, or MySQL with the default transport. The Enterprise package has no embedded
  Postgres, so a member cannot start on a database of its own by mistake. The content database shares it unless
  the content datasource's `database-conf-name` names another ([Content database](#content-database)).
- **The same secrets on every member**: `webapp-list/webapp[webroot]/session-config@cookie-key`, `cluster-member@tls-cert`, `cluster-member@tls-key` and
  `moqui_conf__entity_facade__crypt_pass`. Startup fails when a live member has a different session key or certificate, with
  "webapp-list/webapp[webroot]/session-config@cookie-key does not match a live cluster member" or "cluster-member@tls-cert does not match a live cluster member".
  For git hosting, `ssh-server@host-key` and `git-server@lfs-token-key` too: behind a load balancer or an edge node's pool a client's
  SSH connections and LFS requests reach any member, and another one after a failover, so a member with its own host
  key is a changed host to git clients and one with its own LFS key refuses the others' tokens. A member whose SSH
  host key differs from a live member's warns at startup; no member row shows the LFS key. The first member makes them all
  and keeps them [sealed](#where-secrets-live), in its `runtime/db/seal.json` and the shared database and not in `.env`: a
  member started from its recovery bundle has the same ([Git-Hosting](interfaces/Git-Hosting.md#behind-a-front-or-edge-node-and-in-a-pool)).
- **A distinct instance id**: each member keeps its own in `runtime/db/instance_id` (or `instance@id`). It is not in
  `.env`, so copying `.env` between members is safe.

### Steps

1. Start the first member with `conf/local-cluster/MoquiLocalConf.xml` and the shared database settings in `.env`. It waits
   [sealed](#sealed-start) for `moqui operator init --method ...`, which makes its secrets and prints the recovery shares
   once: keep them, each other member needs them. Once it serves, write its recovery bundle:
   `moqui operator export-seal FILE`.
2. On each other member, before its first start: copy the first one's `.env`, which has the settings and none of those
   secrets, and restore the bundle with `moqui operator init --from FILE`. Start it, `moqui operator unseal --recovery` with the
   first member's recovery shares, then `moqui operator rekey --method ...` for a way of its own to unseal. Never copy `runtime/db`: each
   member keeps its own instance id there.
3. Set `moqui_conf__cluster_member__base_url=https://<this member's private address>:8444` on each member. Empty is
   `https://127.0.0.1:8444`, which logs an error once other members are live.
4. Open port 8444 between the members only. A member opens it only while another is live
   (`cluster-member@listen="auto"`): the first member alone has none, a member that starts into the cluster opens it
   before it reports ready, and one alone opens it within `cluster-member@lone-check-seconds` (15) of a second
   member's start, reading the member table that often while alone. When it notices the newcomer it clears its own
   entity caches, since the newcomer's writes could not be told to it before. The newcomer's messages to it fail until
   its port is open; the newcomer then backs off for 5 seconds and sends it a clear of every entity cache within
   `lone-check-seconds` after that (or with its next message), so a value the first member cached between noticing
   the newcomer and opening its port may be stale until then. The port closes once the last other member's row is
   deleted as dead (ten liveness windows). `cluster-member@listen="on"` keeps it open from the start; `off` never
   opens it. A member on `cluster-member@transport` `ssh` or `notify`, whose peers do not use the port, opens none
   under `auto`; set `off` to say so.
5. The conf writes each session change before the response (`<session-config flush="guarantee"/>`), for a load
   balancer that does not keep a client on one member. With sticky sessions it can go.
6. Set `webapp-list/webapp[webroot]@trusted-proxies` and `webapp-list/webapp[webroot]@client-ip-header` for the load balancer, then start the other members.
   The conf turns the plain HTTP listener on (8080, off in the default conf) for the load balancer: open 8080 to it
   only. A load balancer that reaches the members over HTTPS (8443, with a certificate on each) needs no HTTP: set
   `moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=false`. Each member's SSH (2222) is on too; a load
   balancer that sends SSH to the members forwards 2222, and otherwise firewall it to the administrators.
7. Check the cluster with `SELECT instance_id, cluster_base_url, heartbeat FROM cluster_member;` on the shared database.

### Transports

`cluster-member@transport` sets how peers reach this member: its cluster port at `cluster-member@base-url` (the default: TLS with the
cluster certificate), Postgres `LISTEN`/`NOTIFY` (`notify`, for members that cannot connect to each other), or its SSH
server (`ssh`). On the cluster port `cluster-member@protocol` picks gRPC on HTTP/2 (the default) or HTTP/1.1 only (`rest`).
Members on different settings, or of different builds, still reach each other: the HTTP/1.1 POST is always there. The
values are in the conf's comments. With `notify` a form is filled in together only by users on one member, as what they type
is not sent through the database, and an open page is not told of a new row on another member where only the database can say whether its user may see it
([Entity-Watch](logic/Entity-Watch.md#in-a-cluster)).

### What is shared and what is not

- **Shared**: scheduled jobs take a lock row, so each job runs on one member at a time. Content blobs, `db` git
  repositories, sessions and the LLM quotas are in the database.
- **Not shared**:
  - `local` and `remote` git repositories are on disk under `runtime/git`. In a cluster they are allowed only with
    the conf setting that says `runtime/git` is on storage every member mounts, and refused without it; else use
    `db` repositories ([Git-Hosting](interfaces/Git-Hosting.md#behind-a-front-or-edge-node-and-in-a-pool)).
  - Files on disk are each member's own: the SFTP root (`runtime://sftp`), and any setting that names a directory,
    such as `pass@media-root`. Share the directory between the members.
  - The LLM gateway's requests-per-minute and the web protection's limits are counted on each member separately. A
    ban is shared: one a member starts is told to the others on the cluster topic `web-ban` and holds there too, and
    a member takes it only from a live member of its cluster. System › Security › Web Protection shows one member's
    counts and every ban it holds, and lifts a ban on every member.
- **With an edge node** (plans/archive/Edge-Node2.md §4.4): each member's outbox is one queue for the pool (any linked member
  sends an item, the items of a key in order, each once) and an item from the edge node is applied once whichever
  member it reaches. One member sends replication and keeps the edge node's call media and SIP rows: the one holding
  the `EdgeSender` lease in `NamedLock` (claimed while its link is up, taken over 30 seconds after it stops renewing, let go
  when it stops). The others send it their change notes on the cluster topic `edge-replica-note`; a new sender sends
  each replicated set whole.

**Not built**: a screen listing the members of a cluster that no edge node pools (with one, the edge node's Edge
Clients › Clients and each member's System › Edge Node list them).

## PASS servers with a BOSS server or cluster

IronStone PASS (`mr-pass`) serves public sites: Forum, Account, Members and Sites. A PASS server can run without Mantle
or BOSS. It then calls an **authority** for every read and write: a BOSS server, or cluster, holding Mantle and the
business database. The public machines keep only sessions and their own conf.

```
 visitors --https--> PASS server forum.example.com --+
                     base components and mr-pass     |  https: /rest/s1/pass/v1/sites/*
                     its own small database          +------> authority boss.example.com
 visitors --https--> PASS server shop.example.com ---+        mr-boss and mr-mantle (mr-pass for local sites)
                                                               business database, jobs, mail, media
                                                               one server or a cluster
```

A PASS server runs `conf/pass/MoquiPassConf.xml` and the authority `conf/pass/MoquiAuthorityConf.xml`; the `.env` names
and the commands are in [runtime/conf/pass](../runtime/conf/pass/README.md), and the confs' comments say what each
setting does. Change their example names (the host, site id, client id and callback) to yours.

In local mode, mr-pass runs in the same runtime as Mantle and makes in-process calls; that is the default when
`pass@backend-url` is not set. Provisioning, mail, media, workers and imports are in mr-pass
[docs/Deployment.md](../runtime/components/addon/mr-pass/docs/Deployment.md). This section covers the remote layout.

The remote calls go over REST, which every package has and which is Lite's default, or over gRPC where the package has
it (Maximal, Enterprise): direct to the authority's gRPC listener, or from an
[edge node](#a-local-server-with-an-edge-node) to its local node over the edge link (`moqui_conf__pass__backend_url=edge:`).
`pass@backend-transport` chooses (`rest`, `grpc`, or empty for automatic); the settings are in Deployment.md. With an
edge node as the PASS server, the local node's Edge Node wizard writes the client properties for it.

### The authority

1. Run a BOSS server: `./moq component-get mr-boss`, which brings mr-mantle. It can be one server or a
   [cluster](#cluster). Use Maximal or Enterprise: forum thumbnails need `image`, and sign-in providers need `sso`.
   The site readiness check reports what is missing. The PASS jobs are in Mantle's data (`15-seed-initial/Communications.xml`) and run
   here. Add mr-pass only if this server also serves sites itself.
2. Register each PASS deployment: in the conf its sites and exact SSO callback (`pass-authority/client[<id>]@sites`, `@callback`), its secret with `moqui operator secret put pass-authority/client[<id>]@secret`, best as its digest,
   `sha256:<hex>` (`printf %s "$SECRET" | sha256sum`), so the authority does not hold the secret it checks (S6); the PASS
   node keeps the secret itself (`pass@client-secret`). The conf turns on gRPC for PASS
   clients (`pass-authority@grpc-enabled`); the HTTPS listener takes the same calls over [HTTP/2](#http2), so no other
   port needs to be open.
3. Create the sites and bind their hosts and mounts with `mantle.public.SiteServices.create#Site` and `store#Mounts`
   (Deployment.md, Provisioning).
4. Put the PASS servers' addresses in the conf's `client-rule`, which exempts them from web protection, or all their
   visitors count as one client.

### A PASS server

1. Make a checkout that has no Mantle. mr-pass declares no `depends-on`, and a conf cannot remove a component that is
   in `runtime/components/addon`:

   ```sh
   git clone https://github.com/moqui/mr-moqui.git pass && cd pass
   ./moq component-get mr-pass
   ```

2. Build it with any server package. PASS calls the authority for images and sign-in, so Lite, the smallest, is
   enough: `./moq archive --lite --no-data --conf conf/pass/MoquiPassConf.xml`.
3. Set the authority's origin, the client id and the public site's host and mounts in the conf; they must match the
   ones bound at the authority. Put the secret with `moqui operator secret put pass@client-secret` (a value in `.env`
   is still read, with a warning, since the server's own user can write that file).
4. Embedded Postgres is enough. The PASS server stores framework tables and sessions, and the sessions hold each
   visitor's delegation from the authority.
5. Put the certificate for the public host in `cert/`. Behind a proxy, set `webapp-list/webapp[webroot]@trusted-proxies` and
   `webapp-list/webapp[webroot]@client-ip-header`. Each call to the authority carries the visitor's address, and the authority's sign-in rate
   limits count by it.
6. Check:
   - the site answers at its host;
   - logged in as an operator on the authority, `https://boss.example.com/rest/s1/pass/v1/sites/<siteId>/readiness`
     reports the media, mail, SSO, host and mount checks;
   - Deployment.md, Reproducing the remote check, runs the two-runtime test.

### Scaling

- **More PASS servers**: the authority takes any number of client IDs. A client ID has one SSO callback, so give each
  hostname that offers SSO its own client ID.
- **More PASS nodes for one hostname**: each PASS server can have its own database, or several nodes of one server can
  share a Postgres as their own [cluster](#cluster). That cluster is separate from the authority's.
- **The authority as a cluster**: delegations, SSO handoffs and rate-limit counts are rows, so any member can check
  them. The second factor and the SSO front channel use the authority's web session, so set `flush="guarantee"` or keep
  a client on one member. `pass@media-root` and `pass@import-dir` must name storage that every member can read.
- **Latency**: each public page makes at least two calls to the authority, and nothing is cached. Keep the PASS servers
  close to it.

**Not built**:
- a readiness screen: the check is the REST route and `check#Readiness` only, and it does not look at the PASS server's
  own conf;
- a cache of public pages;
- realtime push to a remote PASS server (the stream polls);
- more than one authority for one deployment, which is by design;
- the Commerce, Blog and other PASS apps;
- SAML sign-in.

## Dev instances with a dev group server

Each developer runs a dev instance on their own machine. The team shares a **group server**, a production instance
with IronStone BOSS. It hosts the components' repositories, the Projects work items, and the LLM gateway with the
team's model keys. Developers who do not run a server, often business users who extend screens and entities, work on a
**shared dev-aide server**. That is a separate dev instance that uses the group server as a laptop does.

```
 laptop      ./moq run, dev, 127.0.0.1 ---+   git over https or ssh, /llm, /rest/s1/mantle/my/tasks
 laptop      ./moq run, dev, 127.0.0.1 ---+--------> group server team.example.com, production purpose
 shared dev-aide server, dev, https ------+          mr-boss, mr-mantle: Projects, git hosting, LLM gateway
   moqui_conf__dev_aide__shared=true                 one server or a cluster
```

The group server runs production purpose because it holds the team's real data. A dev instance loads Dev AIDE, which
gives its users code execution as the server's OS user, and the dev conf turns off the tarpits. It serves HTTPS and SSH
on `127.0.0.1` alone, and allows other origins of this machine only.

The group server runs `conf/dev-group/MoquiGroupConf.xml`; the dev instances and the shared dev-aide server keep the
dev conf, with a few properties in their `.env`. Those names and the commands are in
[runtime/conf/dev-group](../runtime/conf/dev-group/README.md), and the conf's comments say what each setting does.

### The group server

1. Run BOSS: `./moq component-get mr-boss` (which brings mr-mantle), on Maximal, or on Enterprise as a
   [cluster](#cluster), with `conf/dev-group/MoquiGroupConf.xml`. Set it up as in
   [One production server](#one-production-server).
2. **Git hosting** ([Git-Hosting](interfaces/Git-Hosting.md)):
   - HTTPS clones work as soon as HTTPS does: `https://team.example.com/git/<repositoryId>.git`.
   - The SSH server runs on every address, on 2222 (22 is usually the system's sshd), as it does by default.
   - Grant `SSH_GIT` to the developers' group. Seed data grants it to ADMIN only.
   - Create repositories from a project's Repositories tab, or on the Git Repositories screen (System, Resource
     Finder). On a cluster, make them `db` repositories.
   - Commit trailers such as `Task: PROJ-12` and branch names link commits to Projects work items through Mantle's
     gitECA rules.
3. **LLM gateway** ([Gateway](ai/Gateway.md)), which the conf turns on with the alias `default`:
   - add the aliases developers call (System › LLM › Gateway › Aliases, or the conf);
   - grant `LlmGatewayUse` to the developers' group;
   - for each developer's key, add an `LlmApiClient` row with the `gateway` scope (System › LLM › Gateway). Its
     `allowedAliases`, `dailyTokens` and `dailyCost` limit that key.
4. Optionally, turn on MCP (`moqui_conf__llm_facade__mcp__server_enabled=true` in `runtime/.env`, or `llm-facade/mcp@server-enabled` in the conf) for coding agents. `/mcp/setup` gives a client config to paste
   ([MCP](ai/MCP.md)).

### Each dev instance

1. **Connect.** In Dev AIDE (`/qapps/dev`) › Settings › Group servers, give the group server's address
   (`https://team.example.com`) and Connect. The browser opens the group server's sign-in, as the desktop app's does:
   sign in there (with its identity provider, or its own login) and confirm. The dev instance gets a login key of
   your account, kept encrypted and sent only to that server ([Logging in](interfaces/Git-Hosting.md#logging-in); the
   redirect is the dev instance's own loopback address by its IP literal, `https://127.0.0.1:8443/...` even when the
   page is at `localhost`, so you may be asked to sign in to the dev instance at `127.0.0.1` once). A browser signed
   in to the group server already stays signed in there and enters its password again on the confirmation. A server
   without the sign-in takes an access token pasted from its Git access page (Projects › Code › Git access, or Commons
   › Settings › Account) instead.
2. **Confirm what Connect sets**, each a checkbox, from what the server offers
   (`/rest/s1/moqui/hosting/offer`):
   - the repository entry in `myaddons.xml` (not in git) for the server's git URL, and optionally as the
     `default-repository` when the file names none; then `./moq component-get acme-site`. The repository ids (or
     paths) on the group server are the component names. A repository of the same name that you wrote is not replaced:
     give the server's another name;
   - the task source (`moqui-rest`) with your token: Tasks lists your work items, and commits carry the current
     task's trailer;
   - the LLM gateway's lines in `runtime/.env` (`llm-facade/endpoint[default]@url`, the alias as `llm-facade/model[default]@name`, and as
     `llm-facade/endpoint[default]@api-key` a key the server makes for its gateway alone, never your account's key), applied at the next
     start. The lines you had before are kept and put back by Remove. The gateway needs `LlmGatewayUse`; the key,
     made for the gateway alone, is its own client, so its `require-client` asks no `LlmApiClient` row of it
     ([Gateway](ai/Gateway.md));
   - git's credential for the server's host: git's own helper (the default), or the token of the connection.

   For git over SSH, add your public key on the server's Git access screen instead. Settings › Group servers shows each
   connection's state, Check, Sign in again and Remove, which takes back what Connect set and nothing else: a
   `myaddons.xml` repository only as Connect wrote it, the `.env` lines only while they are as it wrote them (yours put
   back), and the keys it was given ended on the server (the gateway's, and the sign-in's; a pasted token stays, as it
   may serve elsewhere).
3. **The Workspace** then knows the hosted repository of each working tree whose remote is the server's (a Merge
   requests tab with Review: the changes in the merge view with the server's threads, a reply, resolve, a comment on a
   line and a review; open threads in the editor's gutter on a checked-out merge request; Propose in place of Push for
   a repository you may only view, Fork where the server makes forks, Publish to a publish branch opening a merge
   request; check chips on Commits and Branches with the runs, a job's log, its failed tests as links and Re-run; the
   contributor agreement's warning and Sign). Checking out a merge request runs its code here (the file watcher
   reloads it): read it first. Merging stays on the server's page. For a pre-commit hook or a coding agent in a
   terminal, `moqui check --agreement` asks the server the same (`MOQUI_GROUP_SERVER`, `MOQUI_GROUP_TOKEN`).
4. **Binding.** Leave `webapp-list/webapp[webroot]@http-bind` as the dev conf has it, `127.0.0.1`. Dev AIDE gives its users code
   execution, so a laptop's server should not be reachable from the network.

The same by hand, as before Connect: a `myaddons.xml` repository (`<repository name="team"><location type="git"
url="https://team.example.com/git/${name}.git"/></repository>`), the default LLM endpoint's three lines in `runtime/.env` (`moqui_conf__llm_facade__endpoint__DEFAULT__url`,
`moqui_conf__llm_facade__endpoint__DEFAULT__api_key` and `moqui_conf__llm_facade__model__DEFAULT__name`), a
`moqui-rest` task source with the token in Dev AIDE › Tasks, and the token in a git credential helper.

### The shared dev-aide server

1. Run a dev instance (`./moq run`, or `MOQUI_CONF=conf/MoquiDevConf.xml`) with the components the users extend, and
   set `moqui_conf__dev_aide__shared=true`.
2. Give it a certificate, open it with `moqui_conf__webapp_list__webapp__WEBROOT__http_bind=0.0.0.0` (or the address its users reach; the dev
   conf keeps it on `127.0.0.1`, and an empty value would not replace that), and leave plain HTTP off (as the dev conf
   does). Set `webapp-list/webapp[webroot]@allow-origins` to the server's own origin, such as `https://dev.example.com`, in place of the
   dev conf's `localhost,127.0.0.1`. Disable the demo data's users or change their passwords before you open it.
3. Put its users in `DEV_AIDE_EXTENDERS`, who may write site components and publish them, or `DEV_AIDE_USERS`, who may
   do everything.
4. Network git (fetch, pull, push, clone) is off on a shared server until an admin turns it on in Dev AIDE › Settings,
   with a deploy token or per-user tokens from the group server. Each user connects to the group server as
   themselves (Settings › Group servers); a shared server's address is not loopback, so the group server lists its
   `/qapps/dev/Settings/serverSignedIn` URL in `webapp-list/webapp[webroot]@app-redirect-uris`, or its users paste a token. Connect's
   `myaddons.xml` and `.env` items are not offered on a shared server.
5. Commits carry the logged-in user as author. A save checks the file on disk by its hash, so a save over another
   user's change offers Compare instead of overwriting it.

### What is not shared

A shared dev database is not supported. Every serving process joins the cluster of its database, so dev instances
with their own generated secrets refuse to start on one. If they did start, one developer's entity changes would alter
everyone's schema, and any instance could run the team's jobs. Each dev instance keeps its own embedded Postgres. To
hand a database to someone else, send a `./moq save-db` save and the matching `moqui_conf__entity_facade__crypt_pass`.

**Not built**:
- Moqui is not an identity provider, so a dev instance's own users do not log in through the group server (Connect
  only gets the dev instance a key of the user's account there). Point both at one external OIDC provider, or keep
  separate accounts.
- OAuth or OIDC tokens for MCP and A2A; they take login keys and app passwords.

## A public group server

An open-source project or a community hosts its own code where its members talk: Smithy, mr-pass's git hosting app, at
the root of a host, with public, members-only and private repositories, issues, merge requests, pipelines, releases,
docs and a component directory; the Forum and its mailing lists beside it; BOSS Projects for the maintainers, whose
issues are Projects work items; and the same server as the dev group server of its developers' dev instances
([above](#dev-instances-with-a-dev-group-server)). It is one production instance, and a cluster only when one is not
enough.

```
 visitors, members   https://code.example.org        Smithy at /, Forum, Account     the public site
 git clients         https, ssh (keys only)          hosted db repositories          framework
 maintainers         https://code.example.org/qapps  BOSS Projects, System           internal accounts
 dev instances       git, /rest, /llm                as a dev group server
 runners             another machine's Docker or Podman API, calling back over https
 mail                port 25                         lists, replies, security reports
```

It runs `conf/public-group/MoquiPublicGroupConf.xml`, whose comments say what each setting does; the `.env` names and
the commands are in [runtime/conf/public-group](../runtime/conf/public-group/README.md). Smithy's pages, rules and
site settings are mr-pass's [Deployment, Smithy app](../runtime/components/addon/mr-pass/docs/Deployment.md#smithy-app).

A dev shop's group server is the same software with other answers: registration closed or by invitation, every group
private or members-only, the agreement check off, runners on the shop's own host, and no import. Its staff work in BOSS
Projects; Smithy serves its clients and partners.

### The server

1. Run BOSS and PASS: `./moq component-get mr-boss mr-pass` (which brings mr-mantle), on Maximal, with
   `conf/public-group/MoquiPublicGroupConf.xml`. Set it up as in [One production server](#one-production-server),
   with its certificate by ACME (System › Certificates) or in `cert/`.
2. **The site.** Create the site and store its mounts at the authority, which is this instance
   (`mantle.public.SiteServices.create#Site` and `store#Mounts`: Smithy at `/`, Forum at `/forum`, Account at `/account`,
   as the conf's `public-site` names them). Smithy at the root makes a repository's page URL its clone address too, and
   takes every path no other mount takes, so the site's table of old paths answers a move's old addresses.
3. **Accounts.** Registration, sign-in and the confirmed address every write needs are the Account app's settings;
   configure the outbound mail first, since an account confirms its address by mail. The site's owners set who may
   create groups, repositories and forks, the default quotas and the runner minutes on `/-/site`.
4. **Git.** Repositories made on Smithy's pages are `db` repositories: their objects, refs and LFS files are rows and
   blobs of the content database, so a copy of the database is a copy of the code. HTTPS clones work as soon as HTTPS
   does. The conf opens git over SSH to every account by its key (`ssh-server@git-any-account`), lets only a registered
   key log in (`ssh-server@access` `key`) and gives a public account's key no SFTP drives (`dav-server@sftp-drives`); the
   anonymous clones of public repositories have a share of the git threads (`git-server@anonymous-max-concurrent`).
   On a cluster, every member serves `/git` and SSH.
5. **Pipelines** ([Pipelines](interfaces/Pipelines.md)): runners always on a machine other than the server's, an
   `InstanceHost` for each with its Docker or Podman API open to the server only, the `moqui-build` image there, and
   `git-ci@server-url` the address they call back. Make the runner pools (System, or
   `org.moqui.git.GitCiServices.store#RunnerPool`): a trusted one for a project's own branches and an untrusted one for
   outside runs, which get no secrets. A run's log, artifacts and caches are kept `git-ci@log-retention-days`,
   `artifact-retention-days` and `cache-retention-days`, then the daily `expire#RunData` removes them.
6. **Mail.** The server takes mail from the internet on port 25 and delivers its own (the MTA in moqui, DKIM-signed;
   [Mail-Inbound](interfaces/Mail-Inbound.md)), or an edge node does it for it ([A local server with an edge
   node](#a-local-server-with-an-edge-node)). The forum's lists, a reply by mail and a group's security report address
   are mr-pass's [Mail, accounts, and media](../runtime/components/addon/mr-pass/docs/Deployment.md#mail-accounts-and-media).
   A list's mail at volume from a new domain needs the domain's reputation built first.
7. **Backups.** The database is the whole instance: the repositories, issues, forum, run logs and artifacts are in it.
   The nightly job dumps both databases ([Backups](#backups)); seal them to an age recipient
   (`database-backup@recipient`) and send them off the machine with the job's mirror. Keep the seal's recovery bundle
   (`moqui operator export-seal`) and `.env` offline, apart from the backups: the encrypted fields and stored secrets of
   a restored database read only with them. Try a restore before you need one ([A restore drill](#a-restore-drill)).

### A restore drill

`scripts/restore-drill.sh` dumps one instance's databases as the nightly job does, restores the dumps into a second,
empty runtime and checks there that what the first one had is read back:

```sh
./moq build
scripts/restore-drill.sh                     # mr-pass's RestoreDrillSource, then RestoreDrillCheck
KEEP=1 scripts/restore-drill.sh              # keep the dumps and the second runtime to look at
```

1. The source, a fresh scratch instance kept after its run, runs `RestoreDrillSource` (mr-pass's acceptance suite): a
   Smithy site with a `db` repository of two commits, an issue, a topic in its group's forum and a pipeline run whose
   job log is stored in the content database. `moqui save-db` then dumps its `moqui` database and the content database
   beside it, in the custom format the nightly job writes (the job's own service skips in a test process, which has no
   embedded cluster of its own). Its seal (`db/seal.json`) and `.env` are kept with the dumps.
2. The second runtime has the same components and conf, the source's seal and `.env`, and no database. `moqui
   load-save` makes its cluster and restores both dumps.
3. `RestoreDrillCheck` runs on it with `--db existing` and reads the repository's commits and files, the issue, the
   topic and the run's log through Smithy's operations. Where nothing was restored (a run of the whole acceptance
   suite) it is skipped.

What the drill shows besides the data: a restored database reads its encrypted fields and stored secrets only with the
keys of the instance it came from. A test runtime's dev seal is a file, which the drill copies; a production server's
are in its seal, so keep the recovery bundle (`moqui operator export-seal FILE`, [Sealed start](#sealed-start)) offline
beside the backups. On a real server, by hand: put the bundle on the second machine's clean runtime (`moqui operator
init --from FILE`), with the dumps (and the age identity, for sealed ones), and with its server stopped, at a terminal,
`moqui load-save runtime/db/embedded <moqui-...dump>` (it asks for the passphrase or the recovery shares, as the start after
it does; `--identity <file>` for a sealed dump; the content dump of the same name beside it is restored too), run
`moqui operator end-links --keys --apps --phones --agents --jobs --reason "restore drill"`, start it, and open the
repositories, an issue, the forum and a pipeline's log. Search on Postgres, the default, is in the dumps; an OpenSearch index ([Search](#search)) is not, so
index the data again on the second instance. The options cost nobody anything in a drill, as the second instance is a
copy; after a real restore take the first three, which end the keys, app passwords and phones that work again and make
people set theirs up anew ([Ending what was given out](#ending-what-was-given-out)). Another component's drill names its
own specs:
`scripts/restore-drill.sh <component> <source-spec> <check-spec>`.

**Not built**: code search, and a file system or S3-like store behind the content blobs (F12 and F11 of
[Dogfood](../plans/Dogfood.md#12-framework-changes)); a restore of an incremental archive in the drill (only the dumps).

## Managed instances

### Provisioning an ML helper

The Linux host must support Landlock ABI 4 or later and allow the helper to install its seccomp
filter. The managed transfer worker requires Landlock even for a loopback test.

In **System › Instances** choose an environment and its Docker or Podman host. A request to
provision an ML helper, including one required as a dependency, needs both INSTANCE_ADMIN and
ML_MODEL_ADMIN and the environment's approval. Automatic pairing is part of that provision.
Managing the helper from **LLM and Agents** also requires AgentAdmin. Provision the
`ml-helper` kind with a verified image digest. The seed image names are
`ghcr.io/moqui/moqui-ml-helper:vulkan` and `ghcr.io/moqui/moqui-ml-helper:cuda`.
These are build and registry targets. Check that the chosen image is available on the host or in
your registry before using it. The Vulkan image also serves CPU models.

- Leave the GPU field empty for CPU. On Docker, `nvidia:0,1` requests two specific devices or
  `nvidia:all` requests all. Podman needs corresponding CDI devices. Install and test the host's
  GPU runtime separately. The build host's CUDA toolkit alone cannot provide container devices.
- For a Vulkan render node use e.g. `render:128:105` for `/dev/dri/renderD128` with supplementary
  group 105. Substitute the actual device and group. A rootless Podman host may require the
  `:keep-id` suffix for the container user namespace. Confirm the device inside the helper with
  **Refresh**. Do not disable confinement to work around a device permission error.
- Keep the models and control volumes across replacements. The host store option uses the
  instance's directory under `/mnt/moqui-models`. Prepare it for the container user (1000:1000).
  Keep administration state separate from model files.

The instance receives its TLS and bootstrap secrets from the environment. Provision attempts
[pairing](interfaces/Ml-Helper.md#pairing-with-a-managing-server) over HTTPS. Check the instance
action report for recovery instructions if the instance started but the handover failed. Go to
**Helpers** to select models and set locality. The container health check needs no management key.
Check the authenticated status and run Try before putting a new copy into a pool.

For upgrades, disable the helper for new requests, let active calls finish, then use the usual
instance deployment by digest. Retain the previous digest and volumes for rollback. Refresh, check
the API version, load a model and re-enable the helper. Roll back if status or inference fails.

### Instance management

A server can provision and run other instances, MR Moqui, Postgres, MySQL and OpenSearch, on Docker and Podman hosts,
with every credential in an operational vault ([Vaults](security/Vaults.md#operational-vaults)). This is System ›
Instances, the services of `org.moqui.dev.InstanceServices` (Rust, `crates/moqui-instance`, in the Enterprise and
Maximal builds) and the container driver CI's runs use too (`moqui_lib::docker`). Every service needs the sealed
`INSTANCE_ADMIN` (`ADMIN_ADV`). The plan is [Vault-Instances](../plans/archive/Vault-Instances.md) §4; built so far are M1,
the manager link (M2, [below](#the-manager-link)), Monitor for managed instances (M4: the fleet screen, each
instance's identity and ingest key, scrape targets, alert rules and the `instance` recovery adapter,
[Monitoring](tools/Monitoring.md#managed-instances)) and deploys (M3: an instance's or an environment's Deploy and Roll
back, and a pipeline's deployment to an environment,
[Component-Deploy](tools/Component-Deploy.md#a-deploy-over-the-link)), rotation (M5, [below](#rotation)) and a managed
instance's sealed start (M6, [below](#managed-sealed-start)).

**The rows.** System › Instances has a tab for each:

| Tab | What it holds |
| --- | --- |
| Environments | Production, staging or demo: its operational vault (where its items are and where a provision deposits what it makes), its approver group, required pipeline, machine access, unseal policy, transport and lease time limit |
| Hosts | A Docker or Podman host: `unix` (a socket's path), `https` with `tlsCaCert` and `tlsClientCert`, or `http` to this machine only. The client key is the `tls-key-pair` item `InstanceHost:<id>:tlsClientKey` (field `privateKey`) of the host's vault, the environment's when the host names none. A runner host for CI names the environment whose machine access opens its key (`environmentId`) |
| Images | An image of a kind. MR Moqui's own is `podman/build.sh`'s `localhost/moqui:latest`, with one data volume, `/var/lib/moqui`. A registry login is the `registry-login` item `InstanceImage:<id>:registry`, its `registry` field the image's `registryLocation`, which is the registry `imageName` pulls from |
| Database hosts | A database server not managed here, of kind `postgres` or `mysql`; its admin login is the `database-credential` item `DatabaseHost:<id>:admin`, whose `host` and `port` fields are the row's |
| Kinds | `mr-moqui`, `postgres`, `mysql`, `opensearch` (seed data, `framework/data/InstanceTypeData.xml`): each one's settings, volumes, health check, the vault items it needs and what it depends on |
| Fleet | Each environment's instances as Monitor sees them: kind, version, health, seal and link, cluster, last deploy, open incidents, items past their rotation age ([Monitoring](tools/Monitoring.md#managed-instances)) |
| Instances | Each instance's kind, environment, host, desired state and what its host last said |
| Rotation | An environment's operational items with their age, rotation age and whether each is due; Rotate, Rotate due and Rotate all ([Rotation](#rotation)) |

No row holds a secret. An instance's page shows its secret bindings (the item's binding and type, the file it is given
as, and when it was deposited), never a value.

**Who changes an environment.** The first set-up is any INSTANCE_ADMIN's. Once an environment names an approver group,
only the group's members change it, make an instance in it, or change a cluster, host, image or database host that its
instances use. A change that lets more happen with fewer people needs two of them: another or no approver group, recovery
group, vault, required pipeline or unseal method, a longer lease time limit or none, or single-person deploys, machine access, automatic recovery or an
automatic unseal turned on. It waits, whole, under *Changes waiting for approval* on the Environments tab, and nothing is
changed until another member approves it (`approve#InstanceEnvironmentChange`); any member cancels it. In a group with no
other member who has an open account and holds INSTANCE_ADMIN there is nobody to ask, and the change is made at once. Each
of these fields' changes, and the transport's, is in the audit log.

An approver group is taken only when it exists and has a member with an open account who holds INSTANCE_ADMIN
(`noApprover`), and a recovery group only with a member who has an open account (`noHolder`). When the last such member of
an approver group leaves later, nobody could act in the environment or correct it: a member of `ADMIN` who holds
INSTANCE_ADMIN then names another approver group (*Approver group* in the list) and changes nothing else
(`approverGroupOnly`), which is kept as an `InstanceEnvironmentChange` with who, what and why, and is a warning in the log.

**Making an instance.** *New instance* (`create#AppInstance`) takes an image, an environment, a host, a container name,
and the dependencies the kind takes: a database (another instance of the environment, or a database host) and search
(an OpenSearch instance). It writes the instance's rows from its kind: settings, volumes and health check, with the
names filled in (`${instanceName}`, `${databaseHost}` and the others of `kinds::PLACEHOLDERS`; nothing else is
expanded), and its secret bindings (`AppInstance:<id>:admin`, `:dbPassword`, `:ingestKey`). It makes nothing on a
host. A database instance is on the same host as the instances that use it: they reach it on its network.

**Databases over TLS.** A managed MR Moqui instance is a production one, whose datasource takes only verified TLS, so a
Postgres or MySQL instance serves TLS too. Its provision makes a key pair: an ECDSA P-256 key, deposited as the item
`AppInstance:<id>:tls` and given as the file `tls.key`, and a certificate it signs itself for the instance's name on the
network. The certificate is public, so it is on the instance's row (`tlsCertificate`), not in the vault, and is given as
`tls.crt`; the kind's command (its `Cmd` host config) turns TLS on with the two. An instance whose database is a
managed instance gets that certificate as `db-ca.crt`, named by its datasource's `sslrootcert`: it trusts it alone and
checks the server's name against it (`verify-full`), and a deploy needs no lease for it. The one-shot clients that sign
in with the admin login (a provision's database, a backup, a rotation) do the same, for Postgres and MySQL, and are given
no login for a server whose row has no certificate. A database host (not managed
here) is reached as before, by verified TLS against the public authorities or its own `sslrootcert`. To rotate the key,
follow its binding's by-hand steps on the instance page.

**Provisioning** (`provision#AppInstance`, the instance page's Provision):

1. The page previews what will be made: containers, volumes, networks, the databases and users, the items deposited,
   host names, and the lease it needs, with where each login goes: a host's client key (`to docker host
   host:2376`), a registry login (`to registry.example.com`, by the Docker host that pulls), a database host's admin
   login (`to db.example.com:5432`),
   or the admin login of a database instance made before (with the image and the Docker host of the client container
   that uses it).
2. A provision that opens items runs only under a lease of them that an approver opened, or under its environment's
   machine access; without either it is refused, and the refusal is an action row. Provision asks for the lease and the
   page goes to the lease dialog (System › Vaults › Lease); once an approver opens it, the provision runs on the server
   that asked. With machine access (the environment's *Machine access* on, and the items given in System › Vaults), it
   runs at once under a lease approved by "machine", for the environment the instance's own row names. A provision
   that opens no item (a local socket, public images, its database made with it) needs no lease. One action runs under
   a lease at a time. An environment that names an approver group takes its actions only from that group's members.
3. **A login goes only where its item says.** The operation the lease names, which the server signs and the approver
   reads, lists each item with its destination; a value that goes into a container (a one-shot database client, an
   instance's secret file) with the image and the Docker host too, by the host's row and address, and so is each other
   container the operation makes. A client container runs the image the server's own container runs, by its digest as
   the Docker host tells it (while the host has not told it, by the image's name). A list longer than a lease's 255
   characters ends with `and N more (sha256 …)`, the digest of the whole list. At its use the item's own destination is
   checked against the row: a
   database host's admin login (`database-credential`) must name the row's host and port, a registry login
   (`registry-login`) the image's `registryLocation`, and the image's own name must pull from that registry (the login
   goes to the registry `imageName` names). A row changed after the approval, or an item of another server, is refused
   (`destinationMismatch`, `registryMismatch`) before the login is sent. Under machine access nobody reads the
   operation, so the environment keeps where each such value went: when it would go to another Docker host (row or
   address; a registry login goes to the one that pulls) or into a container of another image repository, that operation
   asks a lease, once, as in an environment without machine access, and the log names what changed. Of the credentials
   due for a [rotation](#rotation) only those that use that login wait for it. A new tag or digest of the same repository
   goes on by itself. Giving machine access again does the same as that lease.
4. Dependencies are made first. For each instance, the credentials its kind makes (a database's admin password, an
   MR Moqui instance's database password and ingest key) are made by the server and deposited into the environment's
   vault, wrapped to its deposit key: the server writes them and cannot read them back, and a member takes them in
   when they next open the vault. The database password's item records the address the instance's container uses.
5. **Its database and user.** On a database instance they are made from inside the instances' network: a one-shot
   client container of the server's own image, on its host and network, reads the admin login and the statements
   from secret files and runs them; no login crosses another network, and the server publishes no port for the
   manager. On a database host the manager connects over TLS that checks the server's certificate and name
   (`verify-full`), and the drivers never send a password in clear text over a connection without TLS. A Postgres user
   is made with a SCRAM-SHA-256 verifier, so the password itself is in no statement or server log (MySQL takes
   `CREATE USER ... IDENTIFIED BY`, its password letters and digits). A user or database that is there already is
   refused and named (`databaseExists`): reusing one would leave the vault's item wrong or give a new user a database
   that holds data. Names are plain identifiers.
6. Then its network (one per environment, `moqui-<environment>`, with a hash after it when another environment's id makes
   the same name; one the host has for another environment is refused), volumes and container, started and checked. A
   published port (`hostPort`) is bound to the host's loopback only; a proxy on the host reaches it.
7. **Secrets are files.** No secret goes into a container's environment, labels or command, where `docker inspect` and
   `/proc/*/environ` show them: the driver refuses such a container before anything is sent. A secret is the file
   `/run/secrets/<name>`, 0400 and owned by the kind's user, put into the created container before it starts on Docker
   and a Podman secret on Podman, and the image reads it through its `*_FILE` setting (`POSTGRES_PASSWORD_FILE`,
   `MYSQL_ROOT_PASSWORD_FILE`). OpenSearch reads no such setting: its entrypoint is wrapped to read its admin password
   from the file, so the OpenSearch process has it in its own environment, as the image requires, and `docker inspect`
   does not. A new MR Moqui instance gets two files: its one-time pairing token, `moqui-pairing-token`, made after
   its image is pulled (it works for 15 minutes; the instance's row keeps its SHA-256), and its Monitor ingest key,
   `moqui-ingest-key`, which its telemetry export reads (`telemetry@otlp-headers-file`). Its database password reaches
   it in the bootstrap bundle over the manager link (M2), not as a file.
8. **All or nothing.** A volume that is there already (an earlier instance's data, with its own credentials) is refused
   before anything is made (`volumeKept`), and so is a credential's item that is in the vault already (`depositKept`). When a step fails, what the provision made is undone, last first: its
   containers and volumes removed, a database and user it made on a server made before dropped, its deposits withdrawn
   (still wrapped to the deposit key, so no member had taken them in), and the instance's desired state is what it was
   (a removed one stays removed). Then the provision can run again. The action
   row records what was made and undone, never a value, with its lease or machine access; the lease ends with the
   provision.

**Start, stop, restart and remove** run the host type's services (`InstanceHostType`'s start, stop and remove
services, only of `org.moqui.dev.InstanceServices`), under a lease when the host's client key is a vault item. Remove
removes the container and, only when asked, its volumes, which hold its data; its row and its vault items stay. A
removal that failed part way is asked for again: it goes on when the container is gone already. Its volumes, and any
copy of them, hold its link key and its database's password, so a removal ends its link for good (the manager forgets
the link key and the proof key it pinned: a container that shows them again is a stranger, with no link and no unseal
by transit), and the database user its provision made is locked on its server (`NOLOGIN`, `ACCOUNT LOCK`; its database
stays): at once with the environment's machine access, else once an approver opens the lease of the server's admin
login, which the removal asks for and does not wait for. *Lock database user* on the removed instance's page asks again.

**After a removal**, what it kept is for recovery by hand: read the volumes on the host (a sealed one opens with its
recovery shares), and to use the database elsewhere, unlock the user on the server (`LOGIN`, `ACCOUNT UNLOCK`) with a new
password. A provision takes none of it. For a running instance again, make a new one with an id and a name of its own; or
to provision the same row, first take away what is left of the removed one, which the provision names: its volumes on the
host (`volumeKept`), its items in the vault (`depositKept`), and its database and user on their server
(`databaseExists`). The new container makes a new link key and pairs with its own token.

**The reconcile job** (`reconcile_AppInstances`, every five minutes) writes what each host says of each instance (its
state, health and image digest) beside its desired state, and changes nothing on a host. An instance on a host reached
with a client key is observed during an action, under its lease, until the manager link reports its state.

**CI runner hosts.** The run services of a CI job reach a host through the same rows, and a CI run is unattended: a
runner host reached over https with a client certificate names its environment (`InstanceHost.environmentId`), and each
CI call opens the client key under that environment's machine access, a lease approved by "machine" that ends when the
call has its client ([Vaults, Machine access](security/Vaults.md#machine-access)). A host with no environment, or an
environment not given the key, is refused (`machineAccessMissing`); a runner host on a `unix` socket needs neither.

**Tests.** `cargo test -p moqui-instance` runs the rules against the fake engine on Docker and on Podman. Against a real
engine, opt in: `MOQUI_CI_DOCKER_SOCKET=$HOME/.docker/run/docker.sock cargo test -p moqui-instance docker_real --
--ignored` provisions a Postgres instance whose health check signs in with its password file and a second instance
whose database and user the one-shot makes on it, rotates that user's password and the first's admin password
([Rotation](#rotation)), then removes both.

### The manager link

A managed MR Moqui instance dials its manager and keeps one connection open: the manager's HTTPS port, ALPN
`moqui-manage/1`, gRPC on HTTP/2 (`crates/moqui-host/src/manage_link/`, `proto/manage.proto`; the `manage` feature, in
every package; the manager's end needs `instances` too). The instance opens no port for it, and it dials while sealed.

- **Keys.** Each end has a link key, `runtime/db/manage_link_key` (32 bytes, mode 0600), from which its TLS key and the
  hybrid (MLKEM768-X25519) key of its bootstrap bundle are made; the other end pins it by SHA-256 of its public key.
  A key not pinned is
  refused, on either end. The key must work while the instance is sealed, so it is not under the root key: without a
  TPM it is a usable key on disk, which the plan names as the limit of the link key (§4.4). On a host with a TPM2,
  `moqui_conf__manage__key_store=systemd-creds` keeps it as a `systemd-creds` credential bound to the host (the seal's
  `tpm` helper and `seal@systemd-creds-command`); it opens on no other host, nor on this one after a change of its
  Secure Boot state ([Sealed start](#sealed-start)), and is then removed and the instance paired again.
- **The manager's address.** `manage@link-url` on the manager is what its instances dial: its HTTPS listener. An edge
  node's own HTTPS listener takes no manager links. A provision sets `moqui_conf__manage__url` and
  `moqui_conf__manage__pin` (the manager's fingerprint) in a new MR Moqui instance's settings; neither is a secret.
- **A manager behind a firewall** (§4.4) is reached through its own edge node, by a passthrough host name of the
  manager's node, so the manager opens no inbound port. Set `manage@link-url` to `https://<that name>`: the edge node
  passes the connection on before any TLS, whatever ALPN it offers, and on the manager's end of the tunnel a ClientHello
  that offers `moqui-manage/1` goes to the manager link (`edge_link/down.rs`), with the instance's address from the
  tunnel's PROXY header, so a new address is still told apart; anything else is the node's web, as before.
- **Pairing.** A provision gives the new container its one-time token as the file `/run/secrets/moqui-pairing-token`
  (`manage@token-file`), never in its environment, labels or command. It works once, within 15 minutes, for that
  instance only: the manager finds the row by the token's SHA-256, checks it in constant time, clears it, and pins the
  instance's link key and bundle key on the row (`linkKeyHash`, `linkBundleKey` on `AppInstancePairing`). An instance the manager did
  not make (an existing server being adopted) pairs with a code made on its page in System › Instances (*Make a pairing
  code*, `create#InstancePairingCode`), shown once with the manager's address and link key fingerprint; on the instance
  `org.moqui.dev.InstanceLinkServices.pair#Manager` (`url`, `pin`, `code`, INSTANCE_ADMIN) pairs and dials. What the
  instance pinned is `runtime/db/manage_link.json` (mode 0600, no secret).
- **Approvers.** At pairing the instance takes and pins the signing keys (the Ed25519 halves of the personal keys) of
  its environment's approver group, version 1; it uses them to check its recovery holders' keys (below). A changed set
  reaches it only signed by an approver it pinned, over the instance's id and its link key fingerprint (so a signed set
  does not replay to another manager's instance of the same id), the new version and every key
  (`update#InstanceApprovers`, `moqui_vault::approvers`); a set the manager signed itself is refused. Any one pinned
  approver can replace the whole set. An environment with no approver group, or none of whose members has a personal
  key, pins an empty set, which no one can change: the pairing logs a warning, and the instance pairs again once the
  environment has approvers. A manager that is compromised at pairing can give a set of its own choice; one compromised
  later cannot change the pinned set (§4.9).
- **Sealed.** While the instance is sealed it makes only the sealed calls, and the manager answers no other: Hello and
  its status, the bootstrap bundle on a first start, and unseal, by transit or by recovery shares sealed to it
  ([Managed sealed start](#managed-sealed-start)). Once unsealed it sends an event (started, unsealed) and opens the
  stream the manager's commands come down; a seal closes that stream, and the manager then answers a status from what
  the instance last said.
- **"Unsealed" as the manager takes it.** The instance's own claim is not enough. Every command but status and seal
  runs only on a link whose "unsealed" the manager took: it unsealed the instance on that link by transit, or the
  instance proved on it that it holds its root key, by a signature over the link's generation and a challenge of the
  manager's with an Ed25519 key derived from the root key (`moqui_core::seal::unsealed_proof_seed`), whose public half
  the manager pinned (`AppInstanceSeal.unsealProofKey`). A claim with neither is taken as sealed, and the command is refused
  ("taken as sealed"). The manager pins that key from the root key it unwraps at a transit unseal (`unsealProofTrust`
  transit); for an environment whose method it does not unseal (tpm, passphrase, shamir) it takes the key the instance
  gives on its first unsealed link (first-use: nothing the manager holds checks that first one, so whoever held a new
  instance's link key before its first unseal could pin a key of its own, and the instance's own proofs would then fail,
  which shows; `forget#InstanceUnsealProofKey` lets the next proof pin again after a rotate-root under such a method).
  `get#InstanceLink` shows it (`unsealVerified`, `unsealProofTrust`).
- **How much a link may ask.** An instance's connections and calls from one address are at most 600 a minute (it sends its
  status four times a minute), with at most 16 at once; past that each is refused until the minute ends. Its version,
  health and the other texts of its status are kept to 128 characters.
- **A link from a new address.** A link of an instance from another address than its live link's, or than its last
  link's within `manage@address-change-wait-seconds` (300) of that link going down, is refused and told to the
  administrators (topic `InstanceLinkAddress`), until an operator confirms the move on the instance's page (*Allow a new
  address*, `confirm#InstanceLinkAddress`) or the wait passes; pairing again confirms it too. A confirmation that no
  link uses ends after `manage@address-confirm-hours` (24; 0: when it is used). The last address, the link's state, the
  member that holds it and the confirmation are on the instance's row (`AppInstancePairing.linkAddress` and
  `linkMoveDate`, `AppInstanceObserved.linkState` and `linkMember`), so the rule and a confirmation hold on every cluster
  member and over a restart of the manager; an instance that comes back from its usual address, has just paired or never
  linked is taken at once. When a cluster member stopped without closing its links, the others take them as down since
  its last heartbeat once it is no longer live, so an instance that moved meanwhile is taken after the same wait. A holder of a stolen link
  key gets no command from a claim of unsealed; under the automatic unseal policy it still gets the root key by
  transit from the instance's own address, or after the wait, until the instance is revoked (the limit of the link key,
  §4.4), and that unseal from a new address raises Monitor's alert.
- **The bootstrap bundle.** A provision holds a new instance's bootstrap secrets (its database password, as
  `entity-facade/datasource[transactional]@password`) in the manager's memory, never in a row, until the instance takes
  them over its link, HPKE-sealed to the bundle key it pinned, with its id as associated data; a manager restart or the
  token's 15 minutes end them, and the instance then needs its secrets put by `call#InstanceCommand` (put-secret) or
  `moqui operator secret put`. The instance keeps them in `seal.json` with the seal's bootstrap API (Sealed-Secrets S4),
  never in `.env`: its gate starts the dialer before it waits, keeps the bundle in memory while sealed, and once
  unsealed puts it in the seal before the boot reads the datasource password (waiting up to
  `manage@bootstrap-wait-seconds`, 120, on a first start).
- **Commands** (`call#InstanceCommand`): status (version, seal state, schema hash, live cluster members, health), seal,
  restart, drain and undrain, put-secret (`moqui operator secret put`'s rules), deploy-component (Component-Deploy's
  deploy: with no signature the manager's own, the pinned link standing for the permission, so the instance needs no
  attestation secret; M3's deploys and rollbacks send it), export-seal (the recovery
  bundle, wrapped values only) and surface-report (the role report of `moqui operator surface`, as JSON). On the manager each is checked
  against the instance's environment and the caller: INSTANCE_ADMIN, and a member of the environment's approver group
  when it names one. On the instance they run as the link's one identity, which runs only these commands: a command it
  does not know is refused, and nothing on the link runs an arbitrary service.
- **SSH, the other transport.** An environment's transport is link, SSH or both (`InstanceEnvironment.transportEnumId`;
  both is the link, and SSH while it is down). Over SSH the manager runs `moqui operator status`, `seal` and
  `secret put` (the value on standard input) by the instance's SSH admin shell or its host's sshd (`sshAddress`,
  `sshUser` on the instance's row), with its host key pinned (`sshHostKey`, one known_hosts key; an unknown one is
  refused). ssh reads no conf file (`-F /dev/null`) and no known host but the pinned one, takes the user by `-l` and
  the host after `--`; a user, host or host key that is not a plain name, host name or address, or one key line, is
  refused before it runs. The key is the
  `ssh-key` item `AppInstance:<id>:sshKey`, used under a lease (`leaseId`) or the environment's machine access and
  written for the one call to a file of mode 0600 that is removed after. The other commands are the link's.
- **Revoke** (`revoke#InstanceLink`, the page's Revoke) unpins the instance's link key, clears a pairing token or code not
  yet used, and closes its link on whichever cluster member of the manager holds it, once the revoke commits; it pairs
  again only with a new code. Pairing again closes the old key's link the same way. A member that missed the notice reads
  the pinned key at the link's Hello, at each heartbeat and other call of the instance, and before each command to it,
  and closes a link of any other key.
- **What the bundle keeps.** Only bootstrap secrets, and never a crypt pass other than the one the instance keeps
  already; each refused one is logged as an error and named, and the first start goes on without it. On an instance
  with no seal (its root key in memory only) the bundle cannot be kept, said as an error.

The instance's page in System › Instances shows the link: linked or not, its generation, the address it came from, its
last status, its pinned key, when it paired and took its bundle, and this manager's own key fingerprint. Tests:
`cargo test -p moqui-host --lib manage_link`, `cargo test -p moqui-host --test it -- manage_link` (a real manager and the
instance's dialer in one process) and `cargo test -p moqui-instance link`.

### Managed sealed start

A managed instance's seal (plans/archive/Vault-Instances.md §4.5, M6; [Sealed start](#sealed-start) is the seal itself).

- **The method.** A provision sets `moqui_conf__seal__method` on a new MR Moqui container from its environment's
  `unsealMethod`: `transit` (the manager's, the default for a container) or `tpm`, each automatic, so the first start
  makes its seal by itself; `passphrase` and `shamir` leave it waiting sealed for `moqui operator init` on its socket.
  A passphrase for it is a vault item an operator uses under a lease; shares are never typed into the manager.
- **Transit by the manager.** The manager keeps one hybrid (MLKEM768-X25519) transit key per instance whose environment's method is
  transit, in its own keyring (`SecretValue` `instance-transit/<id>`, a platform secret: an unattended unseal needs
  it), and gives the public half in the link's Hello. The key is made once, when no row holds it, and only read after:
  a row that does not open, or a manager with no seal of its own, is an error, never a new key. At init the instance
  wraps its root key to it (HPKE, its id as associated data: `seal.json` records `backend: moqui-manager` and the wrap),
  so the manager sees no root key then. At each start the instance sends the wrap with a key it made for that one
  unseal; while its link key is pinned (a revoke unpins it) the manager unwraps it with that instance's transit key and
  seals the root key to that key. The manager sees the root key during the unwrap, as every transit seal does. A seal.json
  whose transit is OpenBao's, or a `seal@transit-url`, stays the core's transit; an environment whose method is not
  transit gets no transit key, and its Unseal is refused.
- **Only the instance's own root key.** HPKE base mode names no sender, so whoever holds the link key can wrap a key of
  their own to the public transit key. The manager therefore takes only the root key whose unsealed-proof key is the one
  it pinned: the first is pinned at the instance's first start (its first unseal within the pairing window, which the
  instance makes right after init, on that link), or, later, with a member's approval; after it, an unseal whose root
  key gives another proof key is refused, recorded (`IasRefused`) and told to the administrators (topic
  `InstanceUnsealRefused`; asked again and again, at most once an hour), and the pinned key stays. A rotate-root's new key reaches the manager signed by the old one
  (`RotateProof`, with the new transit wrap, which must open to it); when the instance restarted between and lost the
  old key, an operator forgets the pinned one (`forget#InstanceUnsealProofKey`) and the next unseal pins the new one with
  a member's approval. Re-pairing clears the pinned key, the link's signing key and the share set.
- **The unseal policy** (`InstanceEnvironment.unsealPolicyEnumId`): `IupAutomatic` answers while the link key is pinned;
  `IupApproval` holds each unseal for a member's approval: an unseal `InstanceAction` waits, the approver group hears of
  it (topic `InstanceUnsealApproval`), and Approve on the action of the instance's page (`approve#InstanceUnseal`,
  INSTANCE_ADMIN and the approver group) lets the instance's next unseal through, once, on the link generation and from
  the address that asked, within 15 minutes. It approves the ask the page shows: when the instance asked again since,
  on another link, the page shows that one to approve. Every unseal is an `InstanceAction` (at most 30 an hour of each outcome) and a Monitor unseal
  (`moqui.instance.unseals`), told apart when it comes from an address the instance never unsealed from
  (`moqui.instance.new_address`, the shipped alert rule). The policy is a rule the manager keeps: a compromised manager
  holds the transit keys whatever it says (§4.9).
- **While sealed.** When the transit unseal fails (the manager out of reach, or holding the unseal for an approval) the
  instance stays sealed and ready (`STATUS=sealed: auto-unseal failed`), tries again on each status of its link, and
  takes recovery shares: it makes a key for this unseal, with a time it stops being taken (an hour, then a new key),
  signs both with its link key, and offers it over the link (`SealedShares`); a holder runs `moqui vault --server
  <manager> --user <them> seal-share <appInstanceId> --vault <their personal vault>`, which takes the share they filed
  and checks the key's signature against the link key fingerprint filed with it (never one the manager hands over then:
  a key the manager makes in the instance's name is refused) and its time, and seals the share to it. The manager keeps
  the ciphertext in rows (`InstanceSealedShare`, so any member of a manager cluster answers) until the instance takes
  it, unseals or its link ends; only that unseal opens it. A share of another split is refused on entry and leaves the
  shares entered before it. A holder can also enter a share at the instance's own
  operator socket (`moqui operator unseal --recovery`), the way when the manager is gone; `rekey` then moves the
  instance to another method.
- **Recovery shares to holders.** The environment names its holders (`recoveryUserGroupId`). After an automatic first
  start the instance takes each holder's public keys over the link with the key checks of them by the environment's
  approvers, and takes a key only with a check signed by an approver it pinned at pairing; a key without one is refused,
  so the manager cannot put a key of its own in a holder's place. It seals each share to one holder (one each, and one
  key each, so no place holds two) and sends it as a delivery signed with its link key; only on a link the manager takes
  as unsealed. The holder runs `moqui vault --server <manager> --user <them> shares --vault <their personal vault>`: the
  delivery is checked against the instance's link key as the manager pinned it and against the link key fingerprint the
  instance sealed with the share, which the manager cannot read or change: a delivery for which the manager names another
  key is refused. The share is filed as a `recovery-share` item ("Recovery share 2 of 5, <instance>") with that
  fingerprint, the holder's own anchor of the instance from then on, and a confirmation over both, signed with their key,
  goes back, which the instance checks itself. An instance that pairs again has a new link key, so it sends its holders a
  new set. The held shares
  stay on the operator socket (`init --take-shares`) until every share is confirmed; init is complete then. The instance
  logs the unconfirmed ones, and `get#InstanceLink` lists each share with its holder and whether it is confirmed. When
  fewer holders have a checked key than there are shares, nothing is sent and the shares wait on the socket, printed.
  Where no set ever went to the holders and the instance holds no shares (it was restarted or sealed before, or an
  operator took them), it makes a new split for the holders on its next link, or within minutes: shares an operator
  wrote down then stop opening its seal. A
  set the manager refuses for good is dropped and a new one made for the current holders. When a holder is replaced (no
  longer among the checked holders), the instance makes a new split, sends it, and keeps it in its seal only once the
  manager took its deliveries: then the old shares stop opening its seal, and any still held on the socket are dropped
  (`init --take-shares` says that the holders have them). The manager chooses the holders among the
  users an approver checked; that the holders are the right people rests on the approvers' checks (§4.9).
- **First-use proof keys.** For an environment whose method is tpm, passphrase or shamir the manager cannot derive the
  instance's proof key: the key the instance gives on its first unsealed link is held as pending, the administrators
  are told (topic `InstanceUnsealRefused`), and its claims are not taken until an operator confirms it
  (`confirm#InstanceUnsealProofKey`). Until a link is taken as unsealed, its status reports `sealState` `unverified`,
  which a deploy (M3) and a rotation (M5) read as not up, and Monitor keeps the instance sealed.
- **The recovery bundle.** Each time a link the manager takes as unsealed serves commands, the manager runs export-seal
  over it and, when it is a seal bundle (at most 1 MiB) and not the one deposited last (`sealBundleHash`), deposits it
  (wrapped values only) as a `note` item of the environment's operational vault (`AppInstance:<id>:sealBundle:<time>`,
  `sealBundleDate` on the row): the first time, and after a rekey or rotate-root; `store#InstanceSealBundle` does the
  same on demand. The manager does not read it back without a lease, though it could unwrap the root key
  in it with the transit key (§4.9).
- **The limits** (plans/archive/Vault-Instances.md §4.4, §4.9). The link key works while sealed, so without a TPM it is a usable
  key on disk; under the automatic policy a stolen disk with the link key and `seal.json` gets the root key from the
  manager until someone revokes the instance (`revoke#InstanceLink`, after which transit refuses it): production uses
  the approval policy or a TPM-bound link key (`manage@key-store`). A compromised manager sees each instance's root key
  at its next transit unseal, can unwrap the root key in any recovery bundle it reads, and with a backup reads every
  row, whatever the policy. A manager compromised when an instance pairs can give it approvers of its own choice and
  then get its shares; the holders' confirmations show a holder who received nothing. The manager seals with tpm, kms,
  passphrase or shamir, never by transit to an instance it manages.

Tests: `cargo test -p moqui-vault managed`, `cargo test -p moqui-instance transit`, `cargo test -p moqui-host --lib
manage_link`, `cargo test -p moqui-host --test it manage_link`; the acceptance test `ManagedSealedStart` is
`cargo test -p moqui-host --test it managed_sealed_start -- --ignored` (a restart unseals by transit; with the manager
out of reach the instance stays sealed and the link-down alert's gauge fires; shares, at the socket and relayed, unseal
it).

### Rotation

The manager changes a managed credential at its source, then on each instance that uses it, then in the vault
([Vault-Instances](../plans/archive/Vault-Instances.md) §4.7; `crates/moqui-instance/src/rotate/`). Rotating opens the item and
what changes it (a database's admin login, a host's client key, an instance's SSH key), so it runs under a lease an
approver opens or the environment's machine access, as a provision does.

**What the manager rotates.** A kind's secret whose `InstanceKindSecret.rotateService` is
`org.moqui.dev.InstanceServices.rotate#Credential`:

| Credential | Its source | Who uses it |
| --- | --- | --- |
| An MR Moqui instance's database password (`AppInstance:<id>:dbPassword`) | Its database: `ALTER ROLE ... PASSWORD` with a SCRAM-SHA-256 verifier (the password is in no statement or server log), or MySQL `ALTER USER ... IDENTIFIED BY`, run as the database's leased admin login from a one-shot client on the database's network, or over verified TLS to a database host | The instance, as `entity-facade/datasource[transactional]@password` |
| A Postgres or MySQL instance's admin password (`AppInstance:<id>:admin`) | The database itself, signed in as the admin with the value it replaces (MySQL: `root@%` and `root@localhost`) | The manager only. The container's `/run/secrets` file keeps the value it was made with, which the image reads only to make an empty data directory |
| An OpenSearch instance's admin password (`AppInstance:<id>:admin`) | Its security API, `PUT _plugins/_security/api/account` with the current and the new password, from a one-shot of its image on its network (the login in a netrc file, never the command) | Each MR Moqui instance whose search it is, as `search-cluster-password` |

**The order**, for each credential (an `InstanceAction`, `IatRotate`, on the instance whose secret it is):

1. Before anything changes: no other rotation of the item runs or waits for its lease (one at a time, on any cluster
   member: its `InstanceRotation` row's claim, `rotationRunning`); the vault's deposit key is checked; each instance
   that uses the credential must be up and unsealed on its link (as the manager takes it, [The manager
   link](#the-manager-link): a bare claim reads `unverified` and is not up; a new value goes only to an instance the manager
   would deploy to); and the value it holds now could go back where the new one goes (a MySQL password with a quote or
   a backslash, or an OpenSearch one a netrc file cannot hold, is changed by hand). Otherwise nothing is changed.
2. A new value is made and **staged before the source changes**: the item's body opened under the lease with only the
   rotated field changed (its other fields, notes, tags and URIs stay), deposited as a `VaultItemPending` row, a new
   item key wrapped to the vault's deposit key, so the manager writes it with no lease and cannot read it back, and the
   new value is never only in the manager's memory.
3. The value is set at the source, as the table says. The value it replaces, read from the lease, signs the change in
   where the source needs it.
4. The value is put on each instance that uses it (`moqui operator secret put` over its link from the manager's own
   Rust path, never a service's parameter; over SSH on standard input) and the instance is restarted (over its link;
   over SSH, its container through its host).
5. The check: the source takes the new value (a sign-in as the user or admin with it), and each instance comes back up
   and unsealed within `manage@deploy-wait-seconds` (600).
6. The staged value becomes the item's next revision (`VeItemRotated`), only from the revision the rotation read
   (another write meanwhile refuses it, `itemChanged`). The revision before stays in `VaultItemHistory`, with its
   wrapped key and body as they were: the way back, which a member opens in their client. A member takes the new
   revision in before a lease names the item again (System › Vaults, the vault's *Take in*, below), and an environment's
   machine access to the item is marked stale and given again ([Vaults](security/Vaults.md#machine-access)). Staging
   and the new revision each move the vault's revision, so a member removal computed before the rotation is refused.

When a step after the source fails (an instance refuses the value or does not come back, the source does not take it,
the item was written meanwhile), the old value is put back at the source and on each instance that took the new one,
which is restarted, the item is not changed, and the staged value is dropped. **When the old value cannot be put back
everywhere** (the source refuses the change back, an instance the old value), the staged value is kept
(`keptDate`, a `VeItemUpdated` event): the source may hold it, and a member with the reveal role opens it
(`list#VaultItemHistory`'s `pendingList`, then `reveal#VaultItem` with its `pendingId`) and sets it in the vault. This
matters most for a database's admin password, which no one else holds: the value is not lost. A manager that stops
mid-rotation leaves its staged value pending with no `keptDate`, and its claim until the lease's time (or four hours)
passes. Each step and each put-back is in the action's report, never a value. One credential that fails is reported
and the rest of the rotation goes on. A database's users are rotated before its admin login in one rotation, since
their change signs in with the admin login the lease holds.

**When.**

- **At the policy age.** An operational item is due past its rotation age: its own (`VaultItem.rotationDays`, set by a
  manager of the vault with `set#VaultItemRotation`), else its type's (`VaultItemType.rotationDays`: 90 days for a
  database credential and a login, 180 for a registry login, 365 for an API key, an SSH key and a TLS key pair), from
  when its value last changed at its source (`rotatedDate`: made, deposited, rotated, or written with `rotated`). An
  item written before rotation ages has none: each start gives such items the time of the start, so after an upgrade
  their age counts from it, and the job does not find every older item due at once. The job
  `rotate_DueInstanceCredentials` (daily, `rotate#DueCredentials`) rotates each environment's due items that the
  manager rotates and a member has taken in: at once under its machine access, else it asks one lease of them, and not
  again while a rotation waits for its lease. Under machine access, when the Docker host or image repository of a login
  changed since the last use ([above](#provisioning)), only the credentials that use that login (a database server's
  admin login and its users) wait, and the others are rotated: the job asks a lease for them and tells the
  administrators (topic `InstanceRotationWaiting`). While they wait the log has a warning each night, and after
  `manage@rotate-retry-days` the job asks and tells again. Approve that lease, or, when
  it has ended by its time limit, press Rotate for one of them on System › Instances › Rotation and approve that one;
  the login's new place is kept then and the rest go on at the next run. An item whose last rotation failed within
  `manage@rotate-retry-days` (7) is held back and told to the administrators (topic `InstanceRotationFailed`), once for
  each failure, with a warning in the log each night, instead of being tried each night. The `ADMIN` group is told of both unless a member turns the topic off. Run by a person (authorization on), it rotates only the environments whose approver group
  they are in. The fleet
  screen's *Items past rotation* column and the gauge `moqui.instance.items_past_rotation` (the shipped alert rule
  `instance-item-past-rotation`) count the due items.
- **By hand from a page.** An instance's page has Rotate on each secret binding, and System › Instances › Rotation
  lists an environment's items with their age, rotation age and whether each is due, with Rotate, Rotate due and
  Rotate all (`request#InstanceRotation`; under machine access it runs at once, else it goes to the lease dialog). The
  list shows each item's name and binding (never a value) to INSTANCE_ADMIN in the environment's approver group,
  whether or not they are a member of its vault: metadata the instance pages show too.
- **On removing a member** from an operational vault: the removal's answer (`remove#VaultMember`, `rotationOffer`)
  lists the vault's items, which the manager can rotate and what to do by hand for the rest, since a removed member may
  have kept values ([Vaults](security/Vaults.md)). Rotate them with `request#InstanceRotation` (`bindingList`) or on
  the Rotation tab.
- **After an incident** (Sealed-Secrets §3.12): Rotate all on the Rotation tab (`all`), every item of the environment
  that has a rotate service, and the list says what to do by hand for the others.

**Taking new values in.** A rotation's new revision, like a provision's credentials, is wrapped to the deposit key.
A vault's page in System › Vaults offers *Take in* when it has such items: in the browser's vault worker (as the lease
dialog loads it, with integrity hashes) the member's key passphrase opens their personal key and the vault key, each
item's key is rewrapped from the deposit key to the vault key (`deposit_adopt`), and only that wrapped key goes back
(`take#VaultDeposit`, a member who may write; the body stays as it is).

**What the manager cannot change** shows as due with what to do by hand: the kind's `rotateByHand` (an ingest key: a
new key in Monitor › Sources, then a deploy of the instance's image so its new container has the file), or by what the
binding is (a host's client key, a registry token, a database host's admin login, an SSH key). Change it at its source,
then write the new value to the item in your vault client with `rotated` (`update#VaultItem`, its event says so),
which starts its age again; taking a deposit in or editing notes does not.

**Limits.** The OpenSearch image's demo configuration serves a self-signed certificate, so the one-shot that changes
its admin password does not verify it. The call stays on the environment's own network, but a container on that
network with `NET_RAW` (Docker's default capability set has it) can spoof ARP and read the old and new admin passwords
in transit; give the environment's network only the instances that belong on it, or drop `NET_RAW` from them. The
OpenSearch path is checked against the fake engine only, not a real OpenSearch, and the security plugin may refuse a
reserved admin's change through the account API: the action then says so (403), and the admin is changed with the
plugin's own tools by hand. Over SSH an instance is restarted through its container's host; one with no container this
manager made is restarted by hand.

Tests: `cargo test -p moqui-instance rotate` (the fake engine and a fake of the instances' link), and the opt-in real
engine test of [Managed instances](#managed-instances).

## Components

Components live in `runtime/components/addon`, and dev-only ones in `runtime/components/dev`. Each is its own git repository.
`addons.xml` lists the known components and repositories. A `myaddons.xml` beside it, which is not in git, adds or
overrides `repository`, `component` and `component-set` elements. It can set `default="a,b"` (what `component-get` gets
with no names) and `default-repository` on its root.

| Task | What it does |
|---|---|
| `./moq component-get <name...>` | Get components and the components they depend on (`depends-on` in `component.xml`); a `component-set` name gets the components of the set (`apps`: mr-marble, mr-boss, mr-pass, mr-home and mr-three) |
| `./moq component-depends` | Get missing dependencies of what is in `runtime/components/addon` |
| `./moq component-create <name>` | Make a component from the component template, `runtime/components/dev/template`: an entity, services, a REST API, screens, data and specs; `--rest` or `--screens` for one part, `--kind` for another kind, `--depends` for what it uses |
| `./moq component-zip [name...]` | Zip components |
| `./moq git <args>`, `git-status`, `git-pull` | Run git in the root repository and every component repository |

A `myaddons.xml` repository can name a server's `addons.xml`, such as the one a group of a hosting server serves of its
public components with their clone addresses (`B/<group>/-/addons.xml` on an MR PASS server):
`<repository name="team"><location type="addons" url="https://team.example.com/B/acme/-/addons.xml"/></repository>`.
The get tasks fetch it once per run (https; http only to a loopback address; or a `file:` URL) and look components and
repositories up in it after `myaddons.xml` and `addons.xml`, so `./moq component-get acme-site` clones from the
server's own git location, and a name `addons.xml` defines (`mr-mantle`, `apps`, `github`) stays the official one. A
component name is letters, digits, `-` and `_`, never a path. Its root's `default` and `default-repository` are not used. One that cannot be read, or is
not https, is skipped with a warning. A repository entry with only the `addons` location leaves the others to the
served file's repository of the same name; one with a `git` location of its own uses that.

The get tasks take `-t git|current|release|binary` and `-r <repository>`. `--dev` puts the named components in
`runtime/components/dev`. A component with a `Cargo.toml` is linked into the binary on the next build
([Native-Components](dev/Native-Components.md)). A new component loads at the next start, or on a running server with
Load on System › Components or Dev AIDE › Repositories, with its data and what it depends on, when it has no Rust code
([Component-Deploy](tools/Component-Deploy.md#loading-a-component)). A component or a git mirror that a production server
fetches over ssh needs a host that the server itself can look up: not an alias of `~/.ssh/config`, nor a name that only a
jump host knows ([Component-Deploy](tools/Component-Deploy.md#deploying-from-git)). A component deployed that way is updated, moved aside and removed
only in its own directory under a directory named `components` (`runtime/components/addon/<name>` by default): a conf
whose `component-dir` is not named `components` (Moqui Java's `runtime/component`) has its deploys and removals refused
(plans/archive/Security-Review-Low.md SEC-TLS-104).

## Moving from Moqui Java

| Moqui Java | MR Moqui |
|---|---|
| `java -jar moqui.war` | `moqui`, or `./moq run` from a checkout |
| `java -jar moqui.war load types=...` | `moqui load types=...`, or `./moq load ...` |
| `./gradlew addRuntime`, moqui-plus-runtime.war | `./moq archive`: a directory with the binary, not a WAR |
| `MoquiInit.properties`, `-Dmoqui.runtime`, `-Dmoqui.conf` | `MOQUI_RUNTIME`, `MOQUI_CONF`, or `--conf` |
| H2 by default | Embedded Postgres by default; a `database-conf-name` of `h2` also means embedded |
| JDBC driver jars in `runtime/lib` | Built in: Postgres in every package, MySQL in Maximal and Enterprise |
| Tomcat, Elastic Beanstalk with a WAR | One process: the binary serves HTTP and HTTPS itself |
| Docker Compose with nginx-proxy | Podman stacks, and no proxy container ([podman/README.md](../podman/README.md)) |
| OpenSearch or ElasticSearch for Mantle and the apps | Optional; search is on Postgres by default. `no-run-es` still works |
| Hazelcast for a cluster | The shared database and HTTPS between members |
| `JAVA_TOOL_OPTIONS` heap sizing | No JVM, so no heap to size |

Component and data changes for a Java deployment are in [Moqui-Java-Migration.md](dev/Moqui-Java-Migration.md). A Java
database is not upgraded in place: it is frozen, rehearsed with `./moq import-rehearsal` and imported into a clean target
([Moving a Moqui Java database](dev/Moqui-Java-Migration.md#moving-a-moqui-java-database)), with the write cutoff and the
recovery of [The cutover](dev/Moqui-Java-Migration.md#the-cutover).

## Directory layout

```
mr-moqui/
  moq                 the task script (bash 3.2 or newer); moq.cmd launches it from PowerShell or cmd
  addons.xml          known components and repositories; myaddons.xml (not in git) adds to it
  crates/             the Rust workspace: moqui (the binary), moqui-host, moqui-core, moqui-lib, moqui-llm, moqui-db,
                      moqui-tui, moqui-browser
  runtime/            the runtime directory (runtime/README.md)
    components/       the component sets; components.xml lists those that load, in order
      base/           framework, tools, webroot, basic-comms
      addon/          components from ./moq component-get or System > Components (not in git)
      dev/            components that load only on a dev instance: dev-aide, example, demo (off until a conf names
                      it); template for component-create
      test/           test-only add-on components, loaded on a dev or test instance (not in git)
    conf/             MoquiDevConf.xml, MoquiProductionConf.xml, MoquiDemoConf.xml, MoquiLimitTestConf.xml,
                      MoquiLoadTestConf.xml; a directory of confs per topology: edge/, all-in-one/, pass/, dev-group/, local-cluster/
    cert/ db/ log/ .env   per-instance files (not in git)
  podman/             the image, compose stacks and Quadlet units
  systemd/            the unit, sysusers file and drop-ins
  scripts/            pg-payload.sh, check-packages.sh, wasm-build.sh
  docs/               reference guides
  plans/              designs, status and reviews
  target/             build output: target/release/moqui, target/lite/moqui, ... (moqui.exe on Windows)
```
