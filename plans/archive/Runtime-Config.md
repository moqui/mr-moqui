# Runtime Config: services and ports on and off while running

> Archived 2026-11-28: built, RC0 to RC11 (RC0 to RC10 in one run, then the RC11 follow-ups), each phase reviewed and
> committed. The live part is the guide [Run-Deploy](../../docs/Run-Deploy.md) (the listeners, Services and ports, the
> operator socket commands, `allMembers`) and the attack-surface pages under `docs/security/`. What it left by design
> or out of scope is in [Future-Plans](../Future-Plans.md#services-and-ports), and the checks not yet run are in
> [Testing-Needed](../Testing-Needed.md#services-and-ports).

Status 2026-11-28: RC0 to RC11 built, the plan complete: RC0 to RC10 in one run, then RC11, the follow-ups they left
(§4 "RC11 follow-ups", RC11-a to RC11-d). Its open points were decided with the user on 2026-11-27 (§6). The review's
corrections are in place below, and the implementation design is §8. Built: RC0 to RC10 (RC8-a, SMTP and the edge
conf tunnels; RC8-b, XMPP; RC8-c, call media, TURN and SIP; RC9, the services carried on the web listeners; RC10,
`allMembers` and the member listener summary, its As built in §3.6); RC11 (RC11-a, the control surface; RC11-b, edge
links already up; RC11-c, ICE-TCP and the all-in-one XMPP port; RC11-d, SIP's listeners opened by the retry).

Goal: an administrator turns services and ports on and off while the server runs, from a dialog on System Home, from
the terminal, or by editing the conf, and no listener setting waits for a restart. It serves two tasks: setting a
server up one service at a time, and an incident where some services go off for a while (HTTPS off with SSH left on,
or the reverse). With it the defaults shrink: a new server opens HTTPS (8443) and SSH (2222) and nothing else, and the
cluster port opens only when there is a cluster.

Sections: [1 Rules](#1-rules) · [2 What is there now](#2-what-is-there-now) · [3 Design](#3-design) ·
[4 Phases](#4-phases) · [5 Tests](#5-tests) · [6 Decisions](#6-decisions) · [7 Not in scope](#7-not-in-scope) ·
[8 Implementation design](#8-implementation-design)

## 1 Rules

- One mechanism. The dialog, System › Conf, `runtime/.env`, an environment name, SIGHUP and the operator socket all
  change the same conf settings, and one reconcile makes the listeners match the running conf. The dialog keeps no
  state of its own.
- A switch is a conf setting: an `enabled` attribute on the listener's own element with its default written there, and
  a port with its number written there (AGENTS.md, Conf settings). Turning a listener off never loses its port.
- Off means closed: the port is unbound and its connections end. A listener that cannot start says why on System Home
  and the others go on (AGENTS.md, Failure tolerance).
- No lockout by accident. Turning off the last way in is refused unless confirmed, and a way back that needs no
  listener always exists (§3.6).
- Every change is logged with who and why.

## 2 What is there now

| Area | Now | Where |
|---|---|---|
| Listener lifecycle | Each listener binds once in `boot_server_factory` or `http::listen` and is owned by `ServeProcess` until the process stops. No service or screen starts or stops one | `crates/moqui-host/src/lib.rs`, `crates/moqui-host/src/http.rs` |
| Live already | The HTTPS listener of a node with no certificate binds and closes on a watch (`standing_by`). Edge per-pairing ports (`EdgePort` rows) open and close within seconds (`watch_rows`, `reconcile`). Certificates in `runtime/cert` are re-read every 5 s | `http.rs`, `edge_link/tunnel.rs`, `tls.rs` |
| Stop handles | Each listener already has one: a shared watch for HTTP, HTTPS and gRPC; a watch sent on `Drop` for SSH, SMTP and TURN; an own runtime for XMPP and SIP; an `AtomicBool` for call media | `ssh/server.rs`, `smtp.rs`, `xmpp/mod.rs`, `sip/mod.rs`, `rtc/mod.rs` |
| Conf reload | The files are merged again and compared with the running conf by unit; a unit is `Live`, `Apply(Group)` or `Restart(reason)`. Hooks exist for Screens and WebProtection only. Triggers: System › Conf save, `reload#Conf`, SIGHUP, the dev watcher, a component load | `crates/moqui-core/src/context/conf_reload/mod.rs`, `conf_schema.rs` |
| Listener classes | `LISTENER` and `BOOT` are restart classes: the webroot ports, `ssh-server`, `smtp-server`, `xmpp-server`, `sip-server`, `media-server`, `turn-server`, `cluster-member` (`BOOT`); `edge` and `endpoint[path]` have restart reasons of their own. `https-listen-port` and `http-bind` fall under the webapp's `Live` default though they are read once at listen | `conf_schema.rs` (`CATALOG`) |
| One setting, set live | `set_value` (`factory.set_conf_value`) patches one attribute of the running conf, whatever its class, and keeps it in `runtime/.env` (a secret in the seal store) or as a process property. It runs no hook, checks no retired value and writes no audit line. The DKIM key and the specs' `setConf` use it; edge pairing uses `conf_env::keep_in_env`. Readers through `conf_env::setting` and the reload merge rank a process property, then the OS environment, then `.env`, so a value the environment names is not held by a `.env` write past the next reload | `conf_reload/mod.rs`, `conf_env.rs` |
| How "off" is written | Differently for each: `http-listen-port="off"`, an empty `port` (SSH, SMTP, SIP, media), an empty `domain` (XMPP), `ssh-server@enabled`, and nothing at all for the cluster port | `runtime/components/base/framework/conf/MoquiDefaultConf.xml` |
| Default open ports | HTTP 8080 on every address, HTTPS 8443 when `runtime/cert` has a pair (a dev instance makes one), cluster 8444 on every address, always. SSH is off (`port=""`, host 127.0.0.1) | `MoquiDefaultConf.xml`, `lib.rs` (`listen_address`), `tls.rs` (`plan`) |
| Port check | Before the database opens every port is bound and released. HTTP, HTTPS, cluster and SSH are required (a busy one stops the boot); the rest are skipped when busy | `crates/moqui-host/src/port_check.rs` |
| SSH access | Read once in `start`: password and public key always offered, keyboard-interactive (the login dialog) when `login-dialog` is true, which lets anyone reach the TUI sign-in. No setting turns password auth off or requires a key. Keys, passwords and the `SSH_*` permissions are checked per connection | `crates/moqui-host/src/ssh/server.rs` |
| Cluster port | Bound whenever the process serves, whatever the transport and with no other member; a start without it fails ("http server has no cluster listener"). Members are `moqui.server.ClusterMember` rows; a new one is noticed at the next heartbeat (60 s by default) or the next cache-invalidating write. No event fires on a new row | `lib.rs`, `cluster_edge/listen.rs`, `crates/moqui-core/src/cluster/mod.rs`, [archive/Cluster.md](Cluster.md) |
| System Home | The "Listeners and integrations" box lists `ec.factory.getStartupReport()` rows: what each listener did at startup. `StartupReport::record` replaces a row by name, so a later state can be recorded. Home has no write transition | `runtime/components/base/tools/screen/System/Home.xml`, `crates/moqui-core/src/startup.rs` |
| Conf screens | Conf › Edit saves a file and reloads (ADMIN and the sealed `CONF_EDIT`); Conf › Changes lists what waits for a restart; Protocols › Server configuration is read only; 41 `InstanceSetting` rows say `restartRequired="Y"` | `System/Conf/*.xml`, `crates/moqui-devkit/src/deploy/conf_edit.rs`, `framework/data/AdminConfigurationData.xml` |
| Ways in without a listener | The operator socket (seal commands only today; served by the seal gate, which the binary always runs) and SIGHUP (`systemctl reload`; its handler is registered inside `http::listen` and skipped when stdin is a terminal) | `crates/moqui-host/src/operator/`, `systemd/moqui.service` |
| Boot failures | A failed bind of SSH, the cluster port, HTTP or HTTPS stops the boot; gRPC, SMTP, call media, TURN, SIP and XMPP record a state and the boot goes on | `lib.rs`, `http.rs` (`fail`) |
| Closing | One `watch` stops every web loop. A listener's connections get `web-protection/connections@shutdown-timeout` (30 s) to finish. `/notws`, `/termws`, the call and XMPP websockets, SSE, A2A, MCP, the gateway and the edge and manage links close only on that process-wide signal | `http.rs` (`serve`), `notws.rs`, `termws.rs`, `llm/*` |
| Related plans | [Sealed-Secrets](../Sealed-Secrets.md) §3.9 "Less attack surface" and phase S12 (`moqui operator surface`, a test that every optional listener is off by default), §3.8 (refuse a public bind with no TLS), §3.12 and S15 (incident runbook) | not built |

## 3 Design

### 3.1 The listener registry and reconcile

A registry in `moqui-host` (`crates/moqui-host/src/listeners/`) holds one entry for each listener, in a fixed order.
Each entry answers two things:

- **wanted**: from the running conf (and, for two listeners, a signal: cluster membership, ACME), the settings it
  should run with, or none when it is off. The settings are one comparable struct for each listener, split into what
  needs a new bind (address, port, TLS files, protocol) and what applies in place (limits, access policy).
- **start** and **stop**: what `boot_server_factory` and `http::listen` do today, moved behind the entry.

`reconcile` compares wanted with running for every entry under one lock:

| Wanted against running | Action |
|---|---|
| Same | Nothing |
| Off, running | Stop: no new connections, 5 s for requests in flight (`LIVE_STOP_GRACE`; the process stop keeps `shutdown-timeout`), then its connections end; at once when the change asks for it (§3.6) |
| On, not running | Start. A failed bind is explained with the port check's holder text (`port_check::explain`); a separate bind and release first would only race the real one |
| Bind settings differ | Bind the new address first when it differs from the old, then stop the old; when the two overlap (the same port, a wildcard and a specific address) stop the old and bind again; a failed bind leaves the old one running, or binds it again |
| In-place settings differ | Swap them; new connections use them |

Each action records the listener's state with `startup::listener` (On, Off with the reason, Failed, Skipped), now with
the time and what caused it, so System Home shows the state now and not the state at startup. A failure is logged
naming the listener and reconcile goes on with the next entry. Skipped keeps its meaning (busy at the start check);
a listener that is on but lacks something it needs is Failed, naming what is missing.

Reconcile runs at boot, after a conf reload that changed a listener unit, after `set_value` on one, and when a signal
changes (a cluster member appears, ACME wants the listener). At boot it runs as four staged passes, since other boot
work sits between the listeners: `BeforeCluster` (SSH, whose fingerprint the member row carries), `ClusterPort` (after
`cluster::start`), `Comms` (call media, SIP, XMPP, SMTP) and `Web` (HTTP, HTTPS, gRPC, once `http::listen` has built
the router). Each pass is the same reconcile, so there is one code path. An entry is **live** once its phase is
built: until then a reconcile after boot leaves it alone, so its changes stay restart-class and listed in Conf ›
Changes; the flag and the attribute's conf class change in the same commit, and a test keeps them matched. The
registry sits behind an extension slot in `moqui-core`, as `web/protection_view.rs` does, so services in core and
devkit reach it without depending on the host. `ServeProcess` keeps owning the listeners; its `Drop` stops every
entry in today's order.

### 3.2 Conf shape

Every listener element gets `enabled` and a port with its number written in. One spelling of "off" replaces the
five there are now; the old spellings are retired and the boot refuses them by name (`refuse_retired`).

| Listener | Element | Switch | Default | Port default | Replaces |
|---|---|---|---|---|---|
| HTTP | `webapp[webroot]` | `http-listen-enabled` | false | `http-listen-port="8080"` | `http-listen-port="off"`, empty |
| HTTPS | `webapp[webroot]` | `https-listen-enabled` | true | `https-listen-port="8443"` | `https-listen-port="off"`, empty |
| gRPC | `webapp[webroot]` | `grpc-listen-enabled` | false | `grpc-listen-port="4317"` | `grpc-listen-port="off"` |
| SSH | `ssh-server` | `enabled` | true | `port="2222"`, `host="0.0.0.0"` | empty `port` |
| Cluster | `cluster-member` | `listen="auto"` (`auto`, `on`, `off`) | auto | `https-port="8444"` | always on |
| SMTP | `smtp-server` | `enabled` | false | `listen-port="2525"` | empty `listen-port` |
| XMPP | `xmpp-server` | `enabled` | false | `port="5222"`, `tls-port="5223"` | empty `domain` and ports |
| SIP | `sip-server` | `enabled` | false | `port="5060"`, `tls-port=""` | empty `port` |
| Call media | `media-server` | `enabled` | false | `port="10000"`, `tcp-port=""` | empty `port` |
| TURN | `media-server/turn-server` | `enabled` | false | `port="3478"`, `tls-port=""` | empty `port` |
| Edge tunnels | `edge` | by each port, as now | off | unchanged | unchanged |

The table gives the final defaults, which RC6 (the cluster) and RC7 (the rest) set. RC1 writes the switches and ports
with today's behavior: HTTP and gRPC on, SSH off on 127.0.0.1, the cluster port always on (§8.2). gRPC has a switch of
its own beside the services' `grpc-enabled`, because a service may be served over HTTPS with port 4317 closed (the dev
conf does so). SIP's and TURN's TLS ports are written empty, their usual numbers in the comment, because an
environment name cannot empty a written port and their TLS needs a certificate anyway; an empty plain port of SIP,
XMPP or TURN stays the way to leave that one transport off.

`webapp@https-enabled` keeps its meaning (the scheme of generated URLs) and is not the listener's switch. A listener
that is on but lacks something it needs (XMPP with no `domain`, SMTP with no `allowed-addresses`, SIP with call media
off) is recorded as Failed with what is missing, and the dialog asks for it. The written ports are unprivileged, as
8443 and 2222 are; the edge and all-in-one confs set SMTP's to 25, as they bind 443.

The retired spellings are refused by value: `http-listen-port`, `https-listen-port` and `grpc-listen-port` set to
`off` or empty, and an empty SSH `port`, SMTP `listen-port` or call media `port`. The CLI's and `moq`'s `-p off` and
`--https-port off` stay, as shorthand for the switch. `http-listen-port` no longer falls back to `http-port`. A
deployment that set a port without `enabled` (on, before) is warned at boot, naming the port, where it was set and the
switch, and the Off row on System Home says the same; it is not refused, since turning a listener off live writes
`enabled=false` and keeps the port.

The conf schema gets `Group::Listeners`. A listener's unit moves from `Restart(LISTENER)` or `BOOT` to
`Apply(Group::Listeners)` in the phase that makes it live, so Conf › Changes stops listing it as waiting; the host
registers one hook for the group that queues a reconcile. `https-listen-port` and `http-bind` get an explicit class.
`set_value` runs the hook of the group its attribute belongs to, once its lock is released, so a single setting set
from a service, the operator socket or a spec takes effect as a reload does; a change of several settings holds the
hook until the last. It refuses a retired value. Each attribute is added to the XSD and to the schema entry.

### 3.3 HTTP and HTTPS

`http::listen` binds each web listener through a loop like `standing_by`: wait until wanted, bind, serve until the
wanted settings change or the process stops, close, repeat. The router, guard, permits and TLS settings are built once
and shared, as now; only the socket comes and goes. The TLS material is built at boot whenever there is a web bind,
even with HTTPS off, so HTTPS can be turned on later; certificates already reload every 5 s, so they are not a bind
setting. Closing ends the listener's connections after the grace, including `/notws`, `/termws`, the call and XMPP
websockets, SSE, A2A, MCP, the gateway and the edge and manage links on that listener: each connection carries its
listener's close signal in the request's extensions, and those handlers wait on it instead of the process-wide one.
ACME's "wanted" becomes one input of the HTTPS entry, and `standing_by` goes. On an edge-role node the edge acceptor
is made only at boot, so HTTPS turned on live serves but takes edge links after a restart, and the answer says so.

A failed HTTP or HTTPS bind at boot no longer stops the boot (§6): it is a Failed row on System Home and in Needs
attention, and the port check treats both as optional. SSH follows in RC3 and the cluster port in RC6.

A production server with nothing in `runtime/cert` makes a self-signed certificate there on first start, as a dev
instance does, so 8443 answers at once. The certificate is told apart by its file name, serves any name that has no
certificate of its own, and is no longer used once one is installed or set up with ACME. System Home shows it under
Needs attention with a link to Certificates. A self-signed certificate does not count as one for an edge node's
pairing: that node still takes no links until it has a real certificate, as standby means today.

As built (RC7-a): `tls::ensure_self_signed` writes `runtime/cert/self-signed.crt` and `self-signed.key` (a new P-256
key, staged and renamed, mode 0600, never logged) when the directory has no certificate file of its own in any layout,
and again when it does not load, is gone or is within 30 days of its end; it names `localhost`, 127.0.0.1, ::1 and the
webroot webapp's `http-host` and `https-host` (not the machine's name, which a scanner would read), for a year (after the
RC7-b review: `localhost` and the loopback addresses alone, since it now answers probes by address). It runs
only while HTTPS's switch is on: `CertStore::switch`, which the HTTPS entry's `wanted` calls before it asks what the
store serves, makes it on the pass that finds the switch on (at boot or turned on live) or finds nothing to serve while
it is on, and starts the daily check then, which acts only while the switch stays on; `tls::material` makes nothing,
so the desktop node, a server behind a proxy and the test servers, with HTTPS off, write no key. A dev instance's
store is `CertStore::new`, with no self-signed certificate. A certificate file whose key is not there counts as one, so an
ACME certificate, whose key is held from its row only after the material is built, never causes a self-signed one; a
file that holds no PEM certificate (`dhparam.pem`) does not count. `pair_names` leaves the pair out, so it is no name's
own, is not in `certificate_expiries` (no expiry reading, gauge or alert), not in `pairs_in` (System › Certificates'
names, ACME's "a file is there") and not named in the S4 key-file warning. Only the HTTPS listener's store
(`CertStore::serving`; XMPP, TURN and SMTP keep `CertStore::new`) serves it, for every name and for a client that sends
none, while no other pair loads; `CertStore::serves` (`Nothing`, `SelfSigned`, `Certificates`) replaces `is_empty`.
HTTPS gets a third in-place mode, `HttpsMode::SelfSigned`, so a first start serves at once rather than stand by, and
the certificate watch asks a pass whenever what the store serves changes, so the self-signed one gives way to a pair
installed or written by ACME (its key held) within seconds and comes back if that pair goes. Its files are kept when it
gives way, unused and not renewed: it then answers again if the other certificate goes, rather than leave the listener
standing by, and the server never deletes files in `runtime/cert`; an operator may delete them. The edge link is given
the store only when it serves a certificate of its own at boot, and then through `CertStore::without_self_signed`, so
the pairing never resolves the self-signed one; its row adds that links are taken after a restart with another
certificate. gRPC's own port serves TLS only with a certificate of its own (h2c beside the self-signed one, as with
none), since a gRPC client checks what it is served. The port check plans HTTPS whenever it is on. `HttpsState` gets
`SelfSigned`, which `setup#AcmeName` accepts and the new `CertificateServices.get#SelfSignedCertificate` reads (no key
read) for the `selfSignedCertificate` warning of `get#SystemAttention`, linked to Certificates; `get#Certificates`
answers `selfSigned` (file, expiry, `inUse`: the listener serves it, `HttpsState::SelfSigned`, and no other pair loads
now), `httpsState`, `certificateFiles` and `ownCertificateLoads`, and serves a name with none of its own the self-signed
pair while it is in use (`matchKind` `selfSigned`); the screen marks it as self-signed, says whether it is in use, not
used (a certificate of its own loads) or not served (HTTPS not running), and says why the listener is not running:
switched off, failed, a certificate there that does not load, or none.

Turning HTTP on with a public bind and no proxy believed asks for a confirmation that names the risk (the dialog,
the terminal and the operator socket), then starts, and stays under Needs attention while it is so. Set in the conf
or the environment it starts with the same warning. Whether a boot refuses it is
[Sealed-Secrets](../Sealed-Secrets.md) §3.8's to decide.

### 3.4 SSH

Start, stop and a new port or host go through the registry. The edge SSH tunnel and the cluster's `transport="ssh"`
serve into the same intake, so turning SSH off while either is in use is refused by `set#Listener` and the operator
socket with the reason (or confirmed, §3.6); a conf reload that turns it off goes ahead and logs a warning naming
them. The intake (its counts and settings) lives as long as the server and each bind gets its own accept loop, so a
rebind keeps it. A start or rebind sets the fingerprint and address properties again and rewrites this member's row,
which carries them. A failed SSH bind at boot is a Failed row and the boot goes on (§6).

One attribute replaces `login-dialog`, read for each new connection:

| `ssh-server@access` | Connect | Methods offered |
|---|---|---|
| `open` (default) | Anyone; an unauthenticated client gets only the TUI sign-in dialog, within `max-dialog-sessions` | public key, keyboard-interactive, password |
| `login` | An account's password or one of its registered keys | public key, password |
| `key` | A registered key (`UserSshKey`) only | public key |

Under `key` an app password no longer opens SFTP. A change applies to new connections; sessions still at the sign-in
dialog end when the mode leaves `open`, and signed-in sessions stay (System › Terminal Sessions ends them). The limits
(`max-sessions*`, `max-dialog-sessions*`, `sftp-max-file`) and `git-password-auth`, `git-any-account` and
`dav-server@sftp-drives` move from the struct filled at start to settings read per connection. Four flags turn the
sub-services off one at a time, each checked when a channel asks for it: `tui-enabled`, `sftp-enabled`,
`git-enabled`, `shell-enabled` (all true; the `SSH_*` permissions still decide per user).

### 3.5 The cluster port

`cluster-member@listen`: `auto` (the default) opens the port only while a cluster is detected, `on` always, `off`
never (for `transport="ssh"` or `notify`). It and `lone-check-seconds` come in RC6, the first phase that reads them.

- **At start**: after `cluster::start` writes this member's row, live peers with the same key and certificate
  fingerprints (`has_live_peers`) mean a cluster; the port opens before the server reports ready.
- **Later**: the heartbeat's `refresh_peers` and the re-read in `current_peers` call a membership hook when the first
  peer appears; the host's reconcile opens the port. While a member is alone the heartbeat thread reads the member
  table every `cluster-member@lone-check-seconds` (15; a clock query and one read of the member table, the setting read on each pass), and at the
  heartbeat's own interval once it has a peer.
- **Closing**: under `auto` the port closes when the last peer's row is deleted as dead (10 windows).
- **The joiner's side**: its first posts to a member whose port is still closed fail and back off (`PEER_BACKOFF`);
  the peer is marked dirty and gets a clear-all on first contact, which the code does today for any new peer. The
  member that was alone sends to the joiner from its next write, since the joiner's port is already open.

`boot_server_factory` no longer requires the listener, `Server::cluster_address` answers an `Option`, and the port
check treats the cluster port as optional in every mode (a busy port, at boot or when it opens later, is a Failed row
on Home and a Needs attention item, and the boot goes on). Nothing may use a cluster port of 0 to mean "reached in
process only" any more (RC0 moved the Cluster row from `record_web_listeners`, now gone, to the cluster entry). The startup report says "off: no other member" for a lone member. A forged `ClusterMember` row
with copied fingerprints can make a member open the port; what it exposes is the mTLS handshake pinned to the shared
certificate, as today (SEC-CLU-89 in [Security-Review-Low](Security-Review-Low.md)).

As built (RC6): "a cluster is detected" (`moqui_core::cluster::cluster_detected`, beside `has_live_peers`; the code is
`cluster/membership.rs`) holds from a read of the member table that finds a live peer with this member's fingerprints
until one that finds no other member's row left (a row with no heartbeat is not counted, since no cleanup deletes it,
nor a row with this member's own base URL, a previous run of it, other than the shared `pg-notify:`); rows whose
heartbeats fell behind keep it as it was, so the port closes when the last peer's row is deleted, not when its heartbeat
first falls behind. Every read sets it: `start` (one read after the row is written, which leaves the fan-out's own list
for its first send, so a peer that joins in the 250 ms after a start is not missed), the heartbeat, a send's re-read,
and the short check. Reads are numbered as they begin and one applied after a later one is dropped. A read that fails,
and a row left out (other material, this member's own address), are logged once while they last. The hook is
`cluster::on_membership(factory, Fn(bool))`, kept on the cluster's factory state and called outside every lock when it
changes; the host installs it (`listeners::follow_cluster_membership`, a weak registry) before `cluster::start`, and it
only queues a pass (`Signal("cluster member")`). Joining (the flag false to true), a member clears its own entity caches
and retires sessions ended elsewhere (`recover_missed`, on a thread of its own): while it was alone the newcomer's
writes could not be told to it. The heartbeat thread wakes every `lone-check-seconds` (read on each pass; a value that
is not whole seconds of 1 or more is logged once and 15 taken) for a short check: under `auto` while alone, a clock
query and one read of the member table; then the resync, which sends a peer owed a clear of every entity cache (newly
seen, or one whose posts failed and whose backoff is over) its clear without waiting for a write or the heartbeat; with
nothing to do a wake reads nothing. Tests set the peer backoff (`cluster::set_peer_backoff`, hidden). The entry's bind
is a `SocketAddr` from the pass's reading of `listen`, `https-port` and `bind-address`; `listen` takes the XSD's three
values exactly (trimmed, as an `xs:token`; left out is `auto`), and anything else, or a port or address that is not one,
is Off naming it. Under `auto` a member peers reach elsewhere (`transport` `ssh` or `notify`, or a `base-url` that is not
`https://`) opens none. It binds the socket itself so a busy port is explained by the port check's text, and
`cluster_edge::listen` takes it; the start check looks at the port only under `on`, so a lone `auto` server is not
warned of a busy 8444 at every boot. Each start rewrites this member's row on a thread of its own
(`cluster::refresh_member`, one rewrite at a time, writing only what changed), so the default base URL, made from the
factory's running conf, names the port after a live `https-port` change; an explicit `https://` `base-url` naming
another port is said on the row and in the log (it waits for a restart). The bind stops with the registry's grace
(`begin_stop`, `released`, `finished` on `ClusterEdge`; `Now` aborts its loop), and its member-address reader ends with
it. The tests' servers run the port `on` unless a test names it (`tests/common` `TEST_CLUSTER_LISTEN`, set with
`TEST_LISTENERS_OFF` before every fixture boot, members and gates alike); `it/cluster_port.rs` runs `auto`.

### 3.6 Services, authorization and the ways back

`org.moqui.admin.ListenerServices` (Rust, beside the conf services):

- `get#Listeners`: for each registry entry its state, address, the settings behind it with where each value comes
  from (conf file, `.env`, the environment, a process property), the connections it holds, whether the caller's own
  request came over it, and what depends on it.
- `set#Listener`: name, `enabled`, optionally port, host and the listener's own settings (SSH `access`), a reason
  (required to turn off), `persist` (default true), `endNow` (turning off ends the connections at once, with no
  grace) and `allMembers`. It checks the port is free, writes each setting with `set_conf_value`, and reconcile
  applies it. A switch has no timer: a service turned off stays off until someone turns it on. When the change
  closes the connection the request came over, the answer is sent first and the change applies a second later.

Authorization: a new sealed permission `LISTENER_CONTROL`, granted to `ADMIN_ADV` as `CONF_EDIT` is, checked in Rust,
with a recent sign-in required (`RecentAuthServices.require#RecentAuth`; the terminal's "Confirm it is you"). It is
apart from `CONF_EDIT` so an incident responder can switch services without editing the whole conf.

Kept where: `persist` writes `runtime/.env` on this server, which the conf merge reads at the next start, and clears a
process property of the same name that would shadow it. A setting the OS environment names cannot be kept there: the
change is set as a process property, which outranks the environment in readers and in a reload, so it holds until the
restart, and the answer says so. The answer names, for each setting, where it is kept (`runtime/.env`, the process
until a restart, the seal store), what outranks it, and whether it applies now or at the next start. Listener readers
read the factory's running conf, not `conf_env::setting`, so two servers in one test process do not share a value.

Lockout: HTTPS, HTTP and SSH are the ways in. Turning off the last one that is on, or the one the caller is on while
no other is, is refused unless `confirmLockout` is sent, and the message names the ways back (public HTTP is
confirmed the same way, with `confirmPublicHttp`, §3.3):

- `moqui operator listeners` and `moqui operator listener <name> on|off [--now]` over the operator socket, which
  needs no network listener. `listeners` is the `moqui operator surface` of [Sealed-Secrets](../Sealed-Secrets.md) S12.
- Edit the conf or `runtime/.env` and reload (`systemctl reload`, SIGHUP), or restart.

As built (RC4): a way in counts only where clients reach it (SSH not on loopback; HTTP and HTTPS not on loopback, or on
it behind a proxy on this machine, a loopback entry of `trusted-proxies`), and the guard runs on the state after the change, so moving the last way in
to loopback is a lockout too (`http-bind` moves HTTP and HTTPS both). Only settings whose value changes are written, so a
change of SSH's `access` pins no switch into `.env`. The ways back are named from where the change is kept: a value in
`runtime/.env` outranks the conf files, and a process property outranks `.env` in a reload, so for those the message
names editing `.env` or a restart, never the conf alone. The operator socket's change has no lockout guard (it is the
way back) and needs no permission (the socket's access is the authorization); its peer's uid is on the audit line, and
refused attempts are audited too. Changes are serialized per factory, and a listener counts as on only while its row
runs and its switch is on, so a deferred turn-off in its second counts as off. `Cause::Request` carries the selectors
set, so a server started on an address releases the held HTTP settings as a set does (a held setting is written even at
the conf's value, as is one a live process property holds when the change is kept). A reason is one line of at most 500
characters. A no-op change is audited as unchanged and still asks for a pass, which retries a failed listener. A kept
browser-terminal session says the listener of the page attached to it now.

Audit: a line on `moqui.monitor.audit` (user, listener, from, to, reason, as conf saves and the recovery stop write)
and a `config` annotation on the Monitor charts, as Monitor › Settings writes.

Cluster: `allMembers` publishes the change on a cluster topic before applying it here; each member writes its own
`.env`, reconciles and logs. It is refused for the cluster listener itself. Each member writes a short listener
summary on its `ClusterMember` row at its heartbeat, and Home's members table shows it, so a member that missed the
change is visible.

As built (RC10): `Change::all_members` (`set#Listener`'s `allMembers`), in `moqui_core::listeners::members`. The member
the change is made on checks it as any change (`validate`, the port check, the guards) and, once they pass, publishes it
before `set_many_holding` keeps it, so a change refused there goes nowhere and a setting that then cannot be kept says
the change went out first. It travels on a new topic of the existing bus and fan-out, `listener-change`
(`notify::LISTENER_CHANGE`, in `TOPICS`, `cluster::publish`), so over the cluster port, the SSH channel or `NOTIFY`
alike, authenticated only as that transport is (docs/security/Attack-Surface-Cluster-Edge.md). It is handled in
`cluster::apply_remote`, on the factory whose fan-out the receiving facade is linked to, not by a subscriber of the
process-wide bus, so two members in one process each take only what reached them. The message (`MemberChange`) is the
checked settings as selectors and values, every one the change writes whatever the sending member had (`written`, its
switch or its service's first), the reason, the user, the member id (`from`), the public HTTP and dependents
confirmations (after review, not `confirmLockout`), `persist`, `endNow`, a change id and (after review) the time and an
HMAC. No setting a change writes is a secret (switches, ports, addresses, SSH's access,
the carried services' switches), which a test shows over every listener and service, and `allMembers` refuses one
anyway (`refused_for_all`). It is refused (`invalid`) for the cluster listener (`Cluster`, before `validate`, which
knows no such listener), from the operator socket (one server's way back; its peer's uid says nothing of the other
members), and, beyond the plan, for SSH turned off or moved while the cluster's transport is SSH (`transport="ssh"` or
an `ssh://` base URL), the cluster listener in effect. The answer adds `changeId` and `publishedTo` (the other members
live by their rows at the time, `live_member_count` less one; 0 with a note on a server in no cluster, which applies it
there only) and a note saying it was published, not that it was applied. A receiving member (`receive`) checks the
body's shape and bounds, skips one it made (its own id) or has seen (the newest 256 ids, the sender's included), and
applies the rest on a thread of its own so the sender is answered at once: only from a live member row (`from`, as
`web-ban` takes a ban), taken back field by field to a `Change` (`MemberChange::to_change`), whose settings must be the
message's and which `refused_for_all` refuses as the sender would, then made through `change()` as the new
`Actor::Member` (`alice on member 3f2a… (from the cluster)` on the audit line, the rows' cause, the recent changes and
the Monitor annotation's text). Its own lockout, public HTTP and dependents guards apply with the confirmations sent,
and refuse and audit otherwise; its port check does not, so a port it cannot bind is the pass's
Failed row, which the 30 s retry tries again ("reports Failed as usual"). It keeps the settings as `conf_reload::set`
does here: its own `runtime/.env`, or a process property until the restart where its OS environment names one. A
member's outcome, change or refusal, is logged with the change id and audited there; nothing goes back. A member of an
older version answers the unknown topic 404, which the sender takes as a refusal, not a down peer.

The summary (`members::summary_of`, `summary`): from `ListenerControl::listeners`, the switched listeners that are not
off, in `SWITCHES` order, `NAME STATE[ PORT]` (`on` with its bound port, `failed`, `skipped`), joined by `; `, `none on`
when all are off, at most 255 characters; time, cause, detail and connections do not change it. `ClusterMember` has
`listenerSummary` (`text-medium`); the heartbeat writes it in the update it makes anyway (`touch_member`), a rewrite
of the row (`refresh_member`) leaves the column alone and a rejoin writes it again; a start clears it, so a previous
run's row says nothing stale, and a process with no listeners writes none. System Home's members table has a Listeners
column (`HTTPS 8443 · SSH 2222 · SMTP Failed`, `Off` for `none on`, a dash before the first heartbeat), with words the
catalog already has. Tests: `listeners/members_tests.rs` (the message both ways and back to the same change for every
listener and service, its refusals, idempotence and the sender's own id, the refusals of `allMembers`, no secret, the
summary, a change in no cluster), `manage_tests` (a member's change meets the guards with the confirmations it carries
and skips the port check), `cluster/tests.rs` (the heartbeat writes the summary, a rejoin keeps it, a start clears it),
`it/cluster_listeners.rs` (two members: SSH on for all members on the first, on the second with its own port, its
`.env`, its row's cause and recent change naming the first member's user, and each row's summary after a heartbeat),
`AdminListeners.spec.js` (refused for the cluster listener; applied here and published to none under `moqui test`) and
`AdminOverview.spec.js` (the members table's Listeners column on Home's one render). Left as designed: the operator
socket has no `--all-members` (refused there). (Services and ports offering no "all members" control, and the summary
naming listeners and not the carried services, were done in RC11-a, §4.)

After review (RC10): the change is signed. `MemberChange` carries `issuedAt` and `signature`, an HMAC-SHA256 over a
context of its own and every other field, each length-prefixed (`signed_bytes`), under a key derived from the shared
`cluster-member@tls-key` with a label of its own (`signing_key`, as the SSH channel derives its keys); a member with no
cluster key refuses `allMembers` (`refused_unsigned`) rather than send it unsigned. `receive` checks the shape, the
sizes and that no field the audit line names holds a control character, then the signature in constant time, then the
age (refused past `MAX_AGE_MS`, 120 s, or more than `MAX_AHEAD_MS`, 60 s, ahead of its clock), then skips its own and
one seen (`decide`, which marks nothing); a refusal there is logged at the first and each power of two
(`count_and_log`), so under `notify`, where Postgres checks no privilege for `NOTIFY`, a database role can no longer
switch listeners. What passes waits on a bounded FIFO per factory (`Inbox`, `INBOX_MAX` 64, one worker drained in
order, a full queue drops and logs), so changes apply in the order they came and no flood starts threads. The worker
checks membership with `cluster::is_live_cluster_member` (live and of this member's material, `same_material`, so
another cluster on the same database is none; `publishedTo` counts with `live_cluster_member_count` the same way); a
read that fails is audited `membershipUnchecked` and leaves the id unseen, so the change can come again. `confirmLockout`
no longer travels: it answered the sending member's guard, so a receiving member refuses a change that would lock it
out whatever the message says, and the answer's note says that locking out every member takes a change on each.
`refused_for_all` also refuses, on both sides, an address other than none, every address or loopback (an address of
one machine would be kept in every member's `.env`, each rebind failing and kept on its old bind until the next restart
left it with no way in). `Actor::Member` has no user id: the Monitor annotation is made by no user of the receiving
member and names the claimed user in its text. The receiver logs where each setting is kept and the answer's notes
with its outcome, and audits a refusal before the change with the state it asks for. The summary column is written in
a write of its own at a start (cleared) and after a rejoin, and with the heartbeat's update otherwise; a member table
without it (no rights to add the column) is logged once and the heartbeat and start go on; Run-Deploy's upgrade step
says to add the column by hand there. The it test waits for the second member's recent change, set after its pass and
its row.

### 3.7 Screens

- **System Home**: the "Listeners and integrations" box gets a "Services and ports" button in its toolbar, shown to a
  holder of `LISTENER_CONTROL`. Its dialog lists each listener with its state, address and a Turn on or Turn off
  control; a row that needs more (a port, a host, SSH access, a reason) opens its form, and the turn-off form has
  "End connections now". The row the user is connected through is marked. Home stays usable by a view-only
  administrator: the button and its transitions are conditioned on the permission.
- **System › Conf › Services and ports**: the same list as a screen, included by the Home dialog so there is one
  definition (as `Conf/Logging.xml` includes `Monitor/Settings.xml`), plus each listener's own settings, the
  sub-service switches of §3.4 and §3.8, where each value comes from, and the recent changes.
- **Other screens**: Protocols › Server configuration links each row to the control and drops "After a restart" for
  switched listeners; the `InstanceSetting` rows lose `restartRequired` and their notes change; Conf › Changes no
  longer lists listener settings. Home's link table sends each listener name to the new screen (and its stale
  `ServiceJob` entry to `Operations/Jobs`).
- **Terminal**: plain XML widgets (`form-list`, `container-dialog`, links with `confirmation`), so the screens work in
  the TUI unchanged. With HTTPS off the SSH TUI is the admin's screen, and with SSH off the browser terminal is not
  needed for it.
- **Needs attention** (`get#SystemAttention`): a listener that failed after a live change, the self-signed
  certificate, HTTP open on a public address, and both HTTPS and SSH off.

As built (RC5): `System/Conf/ServicesPorts.xml` is the one definition; Home's dialog includes it with `share-scope`
(its names start with `services`, and it links no sibling screen) and takes in `setListener`, which is conditioned on
`LISTENER_CONTROL` as the controls are. A row offers Turn on (a link with a confirmation), Turn off… (reason, End
connections now, kept after a restart) and Change… (port, address, SSH's access; Turn on… for a listener with no port).
A refusal for want of a recent sign-in is the service's error and `X-Moqui-Reauth`, which the browser's form answers
with "Confirm it is you" and sends again. A guarded refusal, and a busy port, are not errors: the transition keeps what
was asked with the refusal in the session for one render (`listenerConfirm`) and opens Home's dialog, and the form comes
back at the top with exactly what was asked and the confirmation the answer named (the others already given carried
along), or for a busy port the port and address to change. Only what the user changed is sent: the Change form carries
each value it shows as a `*Was` field and the transition leaves out one left as it was, since `Plan::changed` still
writes a same-valued setting that is held or kept elsewhere. A guard's message asks for the confirmation in words, and
the screen names its checkbox (the operator socket its flag). Every response, an error's too, opens Home's dialog again.
The answer's message, each setting's note and the notes are messages. The recent changes are the last 20 that changed a
setting, kept in memory per server by `change()` (`listeners::recent`, `get#Listeners` `recentChanges`), from the services
and the operator socket; the audit log stays the record. `get#Listeners` also answers each switched row's port, host and
own settings with their selectors and values, and its sub-services (SSH's four switches) with where each comes from.
`get#Listeners` answers `reachable` for each way in and `plainPublic` for HTTP from the guards' own rules, and while
listeners run TURN (which call media starts, so the registry has no entry of it) as its startup report row. Needs
attention: a failed row whose cause is not `boot` is its own critical item; `plainPublic` a warning; no way in reachable
critical, only when a way in's row was changed while running (not a server started with none: the desktop node, a dev
instance on loopback, a node reached through its edge link); each, and the start's listener failures, link to Services
and ports. With HTTP off, the `Listening on` line names the HTTPS listener as a URL (before RC2 and since, it named
127.0.0.1:0), and the Dev AIDE warning names the web listeners turned on. Protocols › Server
configuration links the protocols on a switched listener (`get#ProtocolReadiness` `listenerName`) under System, and under
a mount only through its `servicesPorts` route (mr-boss has none, so its wrapper is unchanged); a setting that is not
restart-class says "While it runs". The `InstanceSetting` rows needed no change here: HTTP, HTTPS and gRPC have none,
SSH's lost `restartRequired` in RC3, and the others stay restart-class until RC8. Conf › Changes lists no live listener
setting as waiting for a restart, since they are `Apply(Listeners)`.

### 3.8 Services carried on a listener

Routes on the HTTP and HTTPS listeners are built once, so their switches wait for a restart: `endpoint[path]@enabled`
(`/notws`, `/termws`, and, once [Agent Code](../agent-code/README.md) P0 is merged, `/agentws` with its descriptor, whose
`enabled` also takes `dev`: on only on a dev instance), `dav-server@enabled`, the git server, `mcp@server-enabled`,
`a2a@enabled`, `gateway@enabled`, `channels@webhooks-enabled`, `xmpp-server@websocket-enabled`, and the OTLP receiver.
Each route stays mounted and checks its flag on each request, from state built from the conf and built again after a
reload; off answers 404 and ends its open sockets. The phase starts with an audit of every such switch (its reader and
its class) and ends with each `Live` and listed on Services and ports under its listener.

As built (RC9): the audit, before the phase, of every switch carried on the HTTP, HTTPS and gRPC listeners, and what
each is now (every route below was registered in `http::listen`, `crate::llm::routes`, `crate::xmpp::routes`,
`crate::channels::routes` or `crate::grpc_listen`):

| Switch | Routes | Read before | Class before | Mounted on its flag | Now |
|---|---|---|---|---|---|
| `endpoint[/notws]@enabled` | `/notws`, `/callws` | once in `http::listen` (`endpoint_enabled`), with the pages' property `webapp_notification_endpoint` and the co-editing, sheet and call subscriptions made only while on | `endpoint`: restart ("the HTTP routes are built when the server starts") | yes | `Apply(Routes)`, gated; the property follows the switch; the subscriptions are made always |
| `endpoint[/termws]@enabled` | `/termws` (`tui`) | once in `http::listen`, with `webapp_terminal_endpoint` | `endpoint`: restart | yes | `Apply(Routes)`, gated; the property follows |
| `endpoint[/agentws]@enabled` (`true`, `false`, `dev`) | `/agentws`, `/.well-known/moqui/agent-code` (`code`) | once in `http::listen` for the routes; on each call by the Agent Code services (`moqui_code::enabled_on`) | `endpoint`: restart | yes | `Apply(Routes)`, gated (`dev` on a dev instance only, as before); the services unchanged |
| `dav-server@enabled` | `/dav`, `/dav/`, `/dav/{*rest}`, `/.well-known/caldav`, `/.well-known/carddav` | on each request, in `moqui_dav::dav::answer_before_body`, after `OPTIONS` and the well-known redirects | live | no | `Apply(Routes)`, gated before anything; the inner check stays |
| none for git over HTTP | `/git/{*rest}` (`git`) | none: git over HTTP had no switch (SSH has `git-enabled`) | | no | a new `git-server@http-enabled`, `true`, `Apply(Routes)`, gated; `/ci/runner/{*rest}` kept no switch (`git-ci@enabled` is the CI engine's) until RC11-a, the next row |
| none for the CI runner REST (RC11-a) | `/ci/runner/{*rest}` (`git`) | none: mounted unconditionally (`git-ci@enabled` is the engine's: `true`, `false` or empty for while a pool is enabled) | | no | a new `git-ci@runner-enabled`, `true`, `Apply(Routes)`, gated (`carried::CI_RUNNER`, `ci-runner`) |
| `llm-facade/mcp@server-enabled` | `/mcp`, `/mcp/server-card`, `/mcp/setup`, `/.well-known/mcp.json`, `/.well-known/ai-catalog.json` (`llm`) | on each request, but from the LLM facade's conf, built once per factory (`moqui_llm::mcp::enabled`) | `llm-facade`: restart | no | `Apply(Routes)`, gated; `enabled` reads the running conf (the facade's own `enabled` is still read once) |
| `llm-facade/a2a@enabled` | `/a2a`, `/a2a/`, `/a2a/{*rest}`, `/.well-known/agent-card.json` | as MCP's | `llm-facade`'s content: restart | no | as MCP's (`a2a` is a unit of its own now) |
| `llm-facade/gateway@enabled` | `/llm/v1`, `/llm/v1/{*rest}` | as MCP's | `llm-facade`'s content: restart | no | as MCP's (`gateway` is a unit of its own now) |
| `channels@webhooks-enabled` | `/channels/{bridge}/webhook`, `/channels/{bridge}/media/{token}` | once in `channels::routes`, through the process-wide `conf_env::setting`, with its startup row; also by the edge link's offer, host list and setup | restart | yes | `Apply(Routes)`, gated; the row follows; the edge readers are left as they were (not a route) |
| `xmpp-server@websocket-enabled` | `/xmpp-websocket` (`xmpp`) | once in `xmpp::routes` (RC8-b kept it so) | restart | yes | `Apply(Routes)`, gated on the switch and a running node (an unknown path while either is off); read as the listener switches read (`true` in any case) |
| `telemetry/receiver@enabled` | `/v1/traces`, `/v1/logs`, `/v1/metrics`, `/v1/annotations`, `/v1/recovery`, and the gRPC services | on each request (`receiver_enabled`, through `conf_setting`, Monitor › Settings' override included) | `telemetry`'s content: restart | no | `Apply(Listeners)` (a gRPC entry selector), gated; `receiver` is a unit, its defaults now written in `MoquiDefaultConf.xml` |
| `telemetry/receiver@grpc-enabled` | the OTLP collector services on the HTTPS listener (HTTP/2) and on the gRPC listener's port (`grpc`) | once in `http::listen` (`web_routes`) and once in the gRPC entry (`OnceLock`) | `telemetry`'s content: restart | yes | `Apply(Listeners)`: `KeyFirst` reads both switches on each call (`UNIMPLEMENTED` while off, as tonic answers no such service); the HTTPS routes always carry them, reached while a gRPC service is on; the gRPC entry reads them at each pass and mounts the routes at each start, so its port opens or closes as they change when OTLP is the one service on it (after review) |
| `pass-authority@grpc-enabled`, `@grpc-insecure` | `moqui.pass.v1.PassAuthority` on the gRPC listener and over HTTPS (`edge`) | once, through the process-wide `conf_env::setting` | restart (`LISTENER`) | yes | left restart-class: read process-wide by the edge link's PASS service and the h2c safety rule, and not one of §3.8's switches |

Each route of a carried service is mounted always behind `http::carried::gated`, a `route_layer` (so a route's
method-not-allowed answer is gated too): each request reads its switch from the running conf
(`moqui_core::listeners::SubService::on`: `conf_flag` or `web::endpoint::endpoint_on` over the merged conf the factory
keeps, which a reload builds again; no parse), and while it is off hands the request to `dispatch_screen`, the
fallback, so it gets exactly the 404 an unknown path gets (status, type and page) and its handler reads no body. While
it is on the request carries the switch's turn-off signal (`TurnedOff`, a `watch` per switch per factory): the `Closing`
extractor merges it with the listener's closing (`closing_with`, a task that ends as the handler lets go), so `/notws`,
`/callws`, `/termws`, `/agentws`, `/xmpp-websocket`, MCP's approval wait and the A2A and gateway streams end on it
beside their listener's closing; a handler still working is dropped (503: work already on a worker, an MCP tool call,
keeps running, and a retry may run it again); and a response body that streams is cut
with an error (`UntilOff`), DAV and git downloads included (a cut upload's body ends as its connection does). The signal
fires once per turn off: from the hook of the new conf-reload group `Group::Routes` (the endpoint unit,
`dav-server@enabled`, `git-server@http-enabled`, the three `llm-facade` switches, `channels@webhooks-enabled`,
`xmpp-server@websocket-enabled`; an endpoint's `timeout` is live), from the `listeners` group's for the OTLP receiver's,
and from a request that finds a switch off first (an override of Monitor › Settings runs no hook). At the start
`http::carried::install` takes the switches in, sets what follows them (the pages' socket properties, the webhooks'
row) and tells core which services the host built. Auth, origin checks and rate limits are the handlers' own,
unchanged.

The services are `moqui_core::listeners::carried` (`SubService` moved there from `manage.rs`, with SSH's four, a
`name`, every listener that carries it, how its switch reads and the switch it is under: the LLM facade for MCP, A2A
and the gateway, the receiver for its gRPC). `get#Listeners` lists the web ones under HTTPS (OTLP over gRPC names gRPC
too) with `name`, `listeners`, `on`, `switchOn`, `under`, `underOn` and `built`; `set#Listener` takes `service` (the
operator socket's `Change` has the field, left none): with it the service's switch alone is written, a reason is
required to turn it off, a port, host, own setting or `endNow` is refused, the guards and the port check see the
listener as it is (so OTLP over gRPC turned on checks the gRPC port), and it is audited (`Listener HTTPS's dav
changed by ...`), annotated and kept among the recent changes (`service`) as a listener's change is. Services and ports
gives each carried service (SSH's too) a Turn on link or a Turn off… dialog with a reason; one not in this build has
none. Tests: `listeners/carried_tests.rs`, `manage_tests` (a service change, a service's row), `conf_schema_tests`,
`conf_reload/tests.rs`, the host's `http/carried_tests.rs` (the signal, the merged closing, a cut stream, a request
dropped), `monitor/grpc_tests.rs` (`UNIMPLEMENTED` while off), `it/carried_live.rs` (`/notws`, DAV, MCP and the OTLP
receiver off and on, the open socket ended at once, `/agentws` not found on a server that is no dev instance), the
specs `AdminListeners`, `ServicesPorts` and `AdminOverview` (the rows and controls on Home's one render). Not done: a
page already open keeps the socket it was rendered with until it reconnects. (The operator socket switching listeners
only, and the LLM protocols' startup rows saying what was on at the start, were done in RC11-a, §4.)

After review (RC9): a gRPC call over HTTP/2 on the HTTPS listener reaches the gRPC services only while one is on
(`WebApp::grpc_serves`, read for each call: OTLP over gRPC's switches, or the PASS authority as it started); while none
is, it is an ordinary request through the web protection, the Host check, the URI limit and the request log, to the
screens' 404, as before RC9 (`serve_tests`: counted by a rate limit, then 429). An off route drops the request's body
unread and takes out `Content-Length`, `Transfer-Encoding` and `Content-Type` before the screens see it (SEC-AI-88 kept:
a body declared over `max-body` gets the 404, not 413; over HTTP/1.1 hyper drains what has arrived and otherwise closes
the connection after the answer, so the body is never read as another request: `it/carried_live.rs`). A switch's turn is
taken in under the lock from a reading made there, so a request's reading from before a hook ran cannot turn it back.
The gate reads MCP's, A2A's and the gateway's switches under the LLM facade's `enabled` as the agent runtime started (as
their handlers do), and the host holds that state for core's rows (`carried::hold_under`), so an off facade shows the
three off and answers the screens' 404. A change of a service skips the listeners' lockout guard (no listener changes;
a server reached on loopback alone could not change one over SSH before); its own guard refuses, as a lockout until
`confirmLockout`, turning off SSH's terminal client or admin shell while the other is off and SSH is the only way in
clients reach (either alone is a way back: the shell runs `set#Listener`, the terminal client has Services and ports),
named in the audit line as `SSH's shell`, its ways back the operator socket's HTTPS and the setting's file.
The gRPC listener's bind no longer holds `otlp`: the OTLP receiver's routes are mounted at each start whatever its
switches say (`KeyFirst` reads them per call), so turning OTLP on or off opens or closes the port only when it is the one
service on it and never drops the PASS authority's clients; its row names OTLP when it was on at the start. A change of a
service whose switch is the listeners' group (the OTLP receiver's), kept with that group's hooks held, runs the routes
group's hooks itself, so its turn-off signal fires at once. `KeyFirst` keeps the switches rather than look them up per
call; XMPP over WebSocket's switch reads by element path, with no selector parse; an endpoint value that is no switch is
logged once by a lock-free hash of the pair (`web::endpoint::first_sight`). `set#Listener` takes `serviceValue`, one of a
service's `onValues`: Agent Code's socket turns on as `true` or `dev`, `dev` by default on a dev instance
(`onDefault`), and Services and ports offers both. Monitor › Settings first showed the receiver's `body-limit`,
`requests-per-minute` and `concurrent-requests` as from the conf, since `MoquiDefaultConf.xml` now writes them; the
regression run's fix (commit 99e15ffa9) reads a value only `MoquiDefaultConf.xml` sets as the default
(`conf_reload::view::Setters`), and one a later conf, `.env` or an environment name sets as from the conf.

### 3.9 Defaults

`MoquiDefaultConf.xml` opens HTTPS on 8443 and SSH on 2222 (every address, `access="open"`) and nothing else: HTTP
off, the cluster port `auto`, every optional listener off. So `MoquiProductionConf.xml` needs no listener line, and a
server is set up by turning on what it needs, in the conf beforehand or live. The services carried on a listener
(§3.4, §3.8) keep today's defaults: DAV, `/notws`, `/termws`, SFTP and git over SSH on, each still decided per user
by its permission; MCP, A2A, the gateway and webhooks off; `/agentws` `dev` (once Agent Code P0 is merged).

What follows the change: `MoquiDevConf.xml` drops the lines that become the default but keeps
`<ssh-server host="127.0.0.1"/>`, so a dev instance stays local; the desktop node's listen properties turn SSH off
and keep HTTP on; the topology confs whose nodes take plain HTTP from a load balancer or front node turn it on; `podman/` publishes 8443 and 2222 and its health
checks ask `https://127.0.0.1:8443/health`; `scripts/moq` port flags; `docs/Run-Deploy.md` (the ports table, the
firewall and cluster steps), `docs/security/Attack-Surface.md` and `Attack-Surface-Cluster-Edge.md`,
`docs/tools/Component-Deploy.md` (the classes); and the test fixtures that assume 8080 or 8444.

As built (RC7-b): `MoquiDefaultConf.xml` and the XSD write `http-listen-enabled` and `grpc-listen-enabled` false and
`ssh-server enabled="true" host="0.0.0.0"`; the test `the_default_conf_opens_only_https_and_ssh`
(`crates/moqui-devkit/src/runtime_conf_tests.rs`, Sealed-Secrets S12) reads the default conf and holds every
`SWITCHES` entry off but HTTPS and SSH, `cluster-member@listen` at `auto`, the edge conf tunnel ports empty and the two
gRPC services off. An empty `ssh-server@host` is still `127.0.0.1`. The confs: the dev conf keeps only
`<ssh-server host="127.0.0.1"/>` of its listener lines; the load-test conf drops `enabled` and keeps SSH on
`127.0.0.1` too (the demo data's users have known passwords); the dev-group conf drops its `ssh-server` line, all of
whose values are now the defaults; the demo conf and the demo component keep `enabled="false"`, which the component's
line now does on its own (the dev conf no longer sets the switch), so `moq test-all` and `moq accept` no longer pass
the demo `-D moqui_conf__ssh_server__enabled=false`. Per topology, HTTP is turned on only where a node takes plain HTTP
from a load balancer or front node: `local-cluster/MoquiLocalConf.xml` (members behind your own load balancer, which
reaches them on 8080, or on 8443 with `http_listen_enabled=false`). It stays off on the pooled members, the edge,
edge-cluster, front, full-stack, multi-domain, all-in-one and local-failover nodes (their traffic comes over edge links
or straight over HTTPS), and on the PASS server and the authority (HTTPS). The PASS authority keeps 4317 closed: its
PASS servers name the HTTPS port (`grpcs://boss.example.com:443`), and its comment says how to open the dedicated port.
Edge nodes keep their own SSH on (the edge confs say a tunnel port must not take 2222). The desktop node sets
`ssh_server__enabled=false` and `http_listen_enabled=true`. Test servers: `TEST_LISTENERS_OFF` turns SSH off,
`moqui test --serve` keeps HTTPS and SSH closed unless the user names a switch or port of each (a client suite that
needs SSH declares its switch in its server's properties), and the spawned servers of `server_restart.rs` and the CLI's
`skeleton.rs` turn it off. podman exposes and publishes 8443 and 2222 and checks `https://127.0.0.1:8443/health`
with `curl -k`.

After review: the local node and pooled member confs behind an edge or front node (`edge`, `front`, `full-stack`,
`multi-domain`, `local-failover` `MoquiLocalConf.xml`, `local-cluster/MoquiPooledConf.xml`) keep SSH on `127.0.0.1`,
since the edge SSH tunnel is served in process, so such a node opens no inbound port. The self-signed certificate is
made and renewed while HTTPS is on beside certificates of its own too (not while a certificate file is there and none
loads, for which the listener stands by), and answers a client that sends no name (a health check or monitor by IP
address) unless a `default` pair does, never a name with no certificate of its own once one loads; gRPC's own port gets
the store without it (`Material::grpc_config`); System › Certificates answers `noName` and says when it answers only
such clients, and `inUse` and Needs attention keep their meaning (it serves every name). SSH where clients reach it
with access `open` is a Needs attention warning (`get#Listeners` `openPublic`, `publicOpenSsh`), and two more boot
notices join the upgrade warning for one release: SSH made public by the new default (the deployment wrote neither its
switch nor its host), and `trusted-proxies` or `client-ip-header` set while HTTP is off and its switch never written.
SSH goes through web protection by client address (`guard::of`, published by `http::listen`, read at each accept):
refused at accept when denied or banned, each password login and login dialog sign-in or code request counted toward the
rate limits of a POST of the web sign-in form, and one refused for invalid credentials toward `auth-failure`'s ban;
these run unless `web-protection@enabled` is written `false` (`GuardConf::ssh`), never on a trusted proxy's address, and
no ban starts on a trusted address from the web either. The dialog keeps the username and password fixed once a code is
wanted. The self-signed certificate names `localhost` and the loopback addresses alone, and a read-only certificate
directory is tried once and logged once. Generated URLs follow the listeners while `https-enabled`
is false (`ExecutionContextFactory::webapp_link_https`): https at `https-host`, else `http-host`, on `https-port`, else
`https-listen-port`, while the HTTPS switch is on and plain HTTP off (its switch and its running row); a link made
outside a request with no scheme asked follows them too, while the redirect to https and the refusal of a writing
transition over http follow `https-enabled` alone, so a test server on plain HTTP is unchanged. `moqui test --serve` with
SSH named on binds `127.0.0.1` unless the host is named. mr-pass dials an `https://` backend's own port (443 when none)
for gRPC with no gRPC URL.

## 4 Phases

| Phase | Deliverable |
|---|---|
| RC0 | The registry and reconcile (§3.1) with every listener but the edge conf tunnels started through it at boot (four staged passes) and stopped through it at shutdown; states recorded with time and cause; the port check callable for one target. No change in behavior |
| RC1 | The conf shape (§3.2) with today's defaults: `enabled` and written ports, the retired values refused, the upgrade warning, `Group::Listeners`, `set_value` running a group's hook and keeping a value the environment names until the restart, XSD and schema entries, every reader of the old spellings. Listeners still restart-class |
| RC2 | HTTP, HTTPS and gRPC live (§3.3, without the self-signed certificate); a failed web bind at boot no longer stops it |
| RC3 | SSH live: start, stop, rebind, `access`, limits and sub-service flags (§3.4); a failed SSH bind at boot no longer stops it |
| RC4 | `ListenerServices`, `LISTENER_CONTROL`, recent sign-in, the lockout guard, the deferred apply, audit, and the operator socket commands (§3.6, this member only) |
| RC5 | The screens (§3.7): Home's dialog, Conf › Services and ports, Needs attention, the Protocols and `InstanceSetting` changes |
| RC6 | The cluster port on `auto` and `lone-check-seconds` (§3.5) |
| RC7 | The defaults (§3.9) and the self-signed certificate (§3.3): confs, podman, `moq`, docs, fixtures, and the test that every optional listener is off by default (Sealed-Secrets S12) |
| RC8 | SMTP, XMPP, SIP, call media, TURN and the edge conf tunnels live (TURN split out of call media and the conf tunnels out of `edge_link::start`; call media and SIP stop before they start again, as their engines are process-wide) |
| RC9 | Services carried on a listener (§3.8); built, its As built in §3.8 |
| RC10 | `allMembers` and the member listener summary (§3.6); built, its As built in §3.6 |
| RC11 | The follow-ups RC0 to RC10 left (§4 "RC11 follow-ups"): the operator socket and the all-members control for the carried services, the services in the member summary, a `/ci/runner/` switch, startup rows that follow the switches, edge links already up told of a change, and the SIP, ICE-TCP and all-in-one XMPP ports opened by the retry; built (RC11-a to RC11-d), each batch's As built in §4 "RC11 follow-ups" |

Order: RC0 to RC5 give the first usable slice (HTTP, HTTPS and SSH switched from Home and the terminal) with today's
defaults. RC6 and RC7 change the defaults and wait for it, since a server that opens only 8443 and 2222 needs the
switches to be set up. RC8 to RC10 can follow in any order.

As built (RC8-a): **SMTP** is live (`listeners/smtp.rs`). Its bind is `SmtpBind { host, port, lmtp, tls }`, `tls` the
STARTTLS certificate's files or, with none, the hostname `runtime/cert` is searched by: `tls::smtp_server_config` builds
its resolver when the listener binds, and a failure there is a failed start, so it is a bind setting (a hostname change
binds again only with STARTTLS from `runtime/cert`; internet mode turning STARTTLS's default on binds again too). The
protocol is a bind setting as §3.1 says, though a session reads it. Everything else of `smtp-server` is the in-place
`SmtpConfig`, kept in an `ArcSwap` and taken by each session as it starts (allowed addresses, hostname, internet mode,
authserv-id, the limits and timeouts, PROXY, `require-tls`, chunking, DSN, the internet limits and Rspamd); the
plus separator and what the listener trusts (authserv-id, spam fields) go to the backend with each lookup and message
(`Message::delimiters`, `options`) rather than being fixed in it at start. A stop ends the accept loop and lets the port
go at once, and tells the sessions, the front link's tunneled ones too, `421 4.3.2` at their next read after
`LIVE_STOP_GRACE` (at once for "end connections now" and the process stop); `held.rs` counts the loop and the sessions
for `released` and `finished`, shared with the edge tunnels. On but lacking what it needs (no allowed addresses outside
internet mode, an entry or protocol that is none, `require-tls` without `starttls`, a port that is not one) is the
registry's new `Wanted::Failed`: what runs stops, the row is Failed naming it, `last_error` is set, and the 30 s retry
asks again. A front node is Off (`FRONT_ONLY`), and a port busy at the start check Skipped at boot. The webroot
`http-host`, the hostname while `hostname` is empty, is read at each pass but is not a selector (it is `Live`). A build
without `inbound-smtp` has `listeners/smtp_off.rs`, live too, whose row says not built. With nothing running the entry's
`published` lets go of the address and the front link's tunnel taker (`smtp::now_off`); `smtp::running` is what the edge
node's offer (`base_offer`'s mail `listener` and `available`), its Hello's mail area (made at each Hello, as calls and sip
are) and core's `mailIn` echo check (the registry's SMTP row where the listeners are the registry's, else the switch)
read, so a change reaches a local node at its next offer (each wizard page reads it fresh) and its next link; a link
already up kept its Hello until RC11-b, which tells it within a Ping (§4 "RC11 follow-ups"). The `smtp-server` unit is
`Apply(Listeners)`, `arc-trusted-sealers` `Live`; its `InstanceSetting` rows lost `restartRequired`, so Protocols ›
Server configuration says "While it runs".

**The edge conf tunnels** are the live entry "Edge tunnels" (`listeners/edge.rs`), added at boot on a node whose role
takes links, in the web stage and stop phase (`edge_link::start` makes `tunnel::ConfTunnels`, which `WebContext` carries).
Its bind is the ports that are set, `(kind, address)` each, and its in-place settings the notes on the ports left off (a
port or host that is not one, an all-in-one node's port that is the server's own XMPP port). Each port is a `PortRun`
with its own accept stop, connection stop and counts: a start takes over each port whose kind and address did not change
(a `Weak` table on the entry, never a stopping one), and the old run's stop stops only the ports no newer run holds, so
turning one port on or off, or moving it, leaves the others' connections alone; a new port on an address an old one
holds overlaps, and then the old ports stop first. A node without the front set is Off, one that takes no links (no
certificate to pair with) too, and a busy port at the start check skips them all at boot, as before. The offer names the
ports that run (`tunnel::conf_port`, set by the start, cleared when off) instead of `EdgeConfig`'s fields, now gone, and
the Hello's xmpp area is made at each Hello. `edge@ssh-tunnel-port`, `ssh-tunnel-host`, `xmpp-port`, `xmpp-tls-port`
and `xmpp-host` are `Apply(Listeners)`; the rest of `edge` stays restart-class. The `EdgePort` rows' ports are unchanged
(`watch_rows`). Tests: `listeners/smtp_tests.rs`, `edge_tests.rs`, a registry test of `Wanted::Failed`,
`conf_schema_tests`, `it/smtp.rs` (on, in place, moved with "end connections now", off with the grace, Failed) and
`it/edge_web.rs` (ports on, off and moved, one taken over). The RC7 Certificates and Needs attention sentences got their
Spanish and Chinese rows in mr-l10n.

After review (RC8-a): `require-tls` is in force only on a bind that offers STARTTLS, so a bind kept after a certificate
that did not load refuses no mail with 530, and its row says so. The registry remembers the bind an overlapping
rebind could not take (`Slot::held_back`, for every entry, SSH's included): the retry, and any pass a person did not
ask for (`Pass::asked`, a `Cause::Request`), leaves the kept bind alone rather than close it to try again every 30 s,
and applies the change's in-place settings to it; another bind, or a person's request, tries again. A failed new-first
rebind, which never closed the old, is still retried. `Running::incomplete` lets a run say what of its bind did not
open: it is the entry's last error, and a pass that wants the same bind starts it again, the new run first
(`Slot::refill`), recording the row only when it changed. `Listener::stop_for` lets an overlapping rebind stop only
what the new bind does not take over. The edge tunnels use both: each port opens on its own, one that does not is
logged once per reason and named on the row, the start fails only when none opens, and the retry opens only the
missing ports; a port that collides with one before it in the set is left out and named; an overlapping move stops
only the old ports the new set does not keep. The entry is added first in the web stage, by the same
`edge::node_role_kind` the edge link starts with. The `EdgePort` rows' ports are served whatever the conf ports do and
bind again on a changed `edge@ssh-tunnel-host`, `edge@smtp-tunnel-host` (now `Live`) or `edge@xmpp-host` within
seconds. An SMTP bind that stops forgets its port as this node's own (`moqui_mail::auth::forget_own_listener`; the list
counts each bind). A front node's refusal is logged when the switch turns on, not at each pass. The build without
`inbound-smtp` logs a switch turned on while running too. `grace_of` and `host_overlaps` are the registry's, shared by
SSH, SMTP and the tunnels; the services' port pre-check takes SMTP's empty host as `127.0.0.1`, as it binds. Tests:
`listeners/tests.rs` (a kept bind a retry leaves alone, a partial run refilled, the shared rules, the tunnels' selectors
in `live_matches_the_conf_schema`), `held_tests.rs`, moqui-mail's `auth_tests.rs`, `it/smtp.rs` (the kept bind takes mail
with no 530 and a retry leaves it alone) and `it/edge_web.rs` (a busy port named while the others open, opened alone by
the retry; a connection on a port taken over stays open).

As built (RC8-b): **XMPP** is live (`listeners/xmpp.rs`; `listeners/xmpp_off.rs` in a build without `xmpp`, live too,
whose row says not built). Each start is a node (`xmpp::XmppNode`: its own runtime, its `moqui_xmpp::Server`, its
subscription to the chat pushes, its client ports' accept loops, one `Held` for the loops and every session, which now
counts several loops). The bind is `XmppBind { domain, rooms_domain, upload_domain, ports }`, each port its host and
number: the domain and the two service domains are what the sessions' JIDs, disco and room addresses are made of, so
they are not changed under running sessions; a change of any stops the node and starts another (new first when no
port overlaps, `host_overlaps` on each pair of ports), and the old node's sessions end with it. `domain` is a bind
setting rather than restart-class: XMPP off with no domain, then `domain` and `enabled` set, starts it; enabled with no
domain is `Wanted::Failed("no xmpp-server@domain")` (the protocol readiness's words), as is a client port that is not
one. The in-place `XmppLive` (upload base and size, resumption and FAST token times, `turn-enabled`, the routed limits,
the SCRAM decoy key read through `factory.secret` and kept out of `Debug`, the problems of numbers that are not, each
taking its default) goes to `Server::apply`: moqui-xmpp's `Server` keeps its `Config` behind a lock (`config()`), keeps
its own domain and service domains on an apply, and each `Session` takes a snapshot at its start, so an open session
keeps what it started with; the registry's routed limits are set in place. The webroot `https-port`, the upload base's
port while `upload@url` is empty, is read at each pass but is not a selector. A dedicated edge node is Off (its refusal
logged when the switch turns on), and a port busy at the start check Skipped at boot. Each client port opens on its own:
one that does not is named on the row and is `Running::incomplete`, and the refill pass's start takes the running node
over (a `Weak` to the last node, taken while its bind is the same and its stop has not begun) and opens only the missing
port; a run whose node a newer run holds stops nothing (`Arc::strong_count`). A new node fails only when none of the
ports set opens; with none set it serves the WebSocket and tunnels alone. A stop ends the accept loops (the ports are
let go at once), takes the node out of `XmppSlot` unless a newer node is there, and tells the sessions to end after
`LIVE_STOP_GRACE` (at once for "end connections now" and the process stop) through `Server::stop_sessions`: every
session, TCP, direct TLS, WebSocket and tunneled, is sent a `system-shutdown` stream error (its write given 2 s) and
ends as a closed stream does, and a detached one waiting for resumption ends too; a session that starts after it ends at
once. The node's drop stops it at once and drops the runtime, on the registry's plain thread; XMPP keeps
`StopPhase::BeforeFactory`, rank 0. `/xmpp-upload/` and (with `websocket-enabled` read as the router is built, its
meaning until RC9) `/xmpp-websocket` are always mounted and answer 404 while no node runs, the WebSocket before its
upgrade is checked; a WebSocket session is counted on the node that ran as it opened and still ends with its HTTP
listener's `Closing`. Readers follow the running node: `Server::xmpp_addresses`, `xmpp::client_ports` (the all-in-one
offer), `xmpp::running` and `serve_tunneled` (the edge probe and tunnels) read the slot, which a stop or `published`
off clears; the edge tunnels' all-in-one note about the server's own XMPP port reads the pass's conf
(`own_xmpp_clash` takes a setting reader); the services' pre-check binds XMPP's `host` (`conf_host`); the port check
at boot and ACME's names, the edge claims and setup read `xmpp_domain` from the conf at each use. On an all-in-one node a
tunnel port XMPP newly wants is held by the tunnels until their entry, later in the same pass, lets it go, so XMPP took
it at the 30 s retry until RC11-c, whose follow-up pass takes it at once (§4 "RC11 follow-ups"). The `xmpp-server`
unit stays restart-class with its attributes listed: `enabled`, `domain`, the service domains, ports, hosts, the
in-place settings, `scram-decoy-key` and `upload@url` and `max-bytes` are
`Apply(Listeners)`; `pep-max-bytes`, `block-max-jids`, `push-max-registrations` and `turn-per-hour` (read by
`XmppServices` at each call) `Live`; `websocket-enabled` and `s2s-port` restart. The five `protocol.xmpp.*` rows lost
`restartRequired`. Tests: `listeners/xmpp_tests.rs`, `held_tests.rs`, `conf_schema_tests`, moqui-xmpp's `conn_tests.rs`
and a session test of `apply`, and `it/xmpp_live.rs` (off with a 404 route, on without a domain Failed, on with it, a
client on the port, moved with "end connections now", off with the grace for TCP and WebSocket sessions).

After review (RC8-b): a client port that is not a port is left closed and named among the in-place problems, the
other opening; Failed only when no port that is set is one (or no domain). At boot XMPP is Skipped only when every port
it sets was busy at the start check (`port_check::busy_ports`, its warning says the other ports open); otherwise it
starts and the busy one is refilled by the retry. A stop ends what the node's `Held` counts and `stop_sessions` alone did
not reach: a direct TLS handshake and a STARTTLS one race `Server::stopping()` (now public), as do an all-in-one node's
domain sniff and the pipe of a connection routed to a paired node (`xmpp_to_pairing` takes the stop, `stopped(.., Some)`),
so an idle connection to 5223 holds no stop open. At the process stop each user's last session calls `DISCONNECT` as it
ends, and the stop waits for those calls (on the request workers' queue) within the phase's wait. The failed sign-ins
are counted in one guard per factory, `XmppSlot`'s, which each node's server shares (`Server::sharing_guard`), so a new
start, or a kept bind started again, unblocks no source. `XmppNode::open` binds through `edge::on_runtime`, the
registry's helper moved out of `listeners::worker` (which re-exports it), since `crate::xmpp` is built with the `xmpp`
feature alone, where the registry is not. `/xmpp-upload/` answers 404 to every method while off, `OPTIONS` included.
Reading a secret a listener's selectors name no longer makes it: `setting_row` reads
`ExecutionContextFactory::conf_value_unmade` (the seal's store read by the new `secrets::stored`, which makes nothing),
so viewing Services and ports with XMPP off no longer generates and stores the SCRAM decoy key; the decoy key is the only
secret among the registry entries' selectors. Tests: `manage_tests` (listing the rows makes no secret), xmpp's unit tests
(a bad port left closed, the boot's skip, a block kept across servers), moqui-xmpp's `conn_tests` (a handshake ends at
the stop), and `it/xmpp_live.rs` (`/xmpp-upload/` 404 while off; a busy `tls-port` at boot named, then opened by the retry
with a STARTTLS session left open; `resume-seconds` Applied on the same node; "end connections now" ends a WebSocket and
a TCP session at once).

As built (RC8-c): **call media**, **TURN** and **SIP** are live entries, in that order in the Comms stage, each with an
off stub for a build without its feature (`listeners/media_off.rs`, `turn_off.rs`, `sip_off.rs`, live too, whose rows
say not built); `listeners/comms.rs`, whose wrapped starts recorded their own rows, is gone, as is the TURN row call
media recorded (`extra_rows` is now no entry's). The engine of call media (the driver's command channel) and of SIP (the
engine's) is one per process, so both overlap always and stop before they start again; each static now holds the
starting node's generation and a stop clears it only while it is its own, and per factory `rtc::MediaSlot` and
`sip::SipSlot` hold what runs (`Server::rtc_address`, `sip_address`, the new `turn_address`; set by a start, cleared as a
stop begins, so SIP and TURN find no media in the pass that turns it off). Their stops run on a thread each after the
grace (`rtc::stop::GraceStop`; at once for "end connections now" and the process stop), so `released` and `finished`
both wait for the whole stop: the ports go with the calls, and a new start registers only after the old one's calls
ended. **Call media** (`listeners/media.rs`, `rtc::MediaNode`): its bind is `MediaConfig` (`port`, `host`, `tcp-port`,
`public-address`), with nothing in place; on but unable is Failed (a port that is not one, every address with no public
address), a front node Off, and the boot skips it only when its media port was busy (`port_check::PER_PORT_ONCE`; an
ICE-TCP port that does not bind is named on its row and was tried when call media started again, until RC11-c opened it
by the retry on the running node, §4 "RC11 follow-ups"). A stop leaves the slot,
registers the node draining at once (the register loop now wakes on a nudge, so `start#Call` places no new call on it),
keeps the calls through the grace, then waits up to 3 s for a SIP engine stopping in the same pass (`sip::wait_stopped`,
so SIP hangs up first), stops the driver, ICE-TCP and the registration (whose last act removes the row), clears the
advert while it is its own, and runs `expire#Calls`, which ends its calls as `CerMediaNodeLost` (participants told as at
any end). Its `dependents` name SIP while the engine runs; the services' dependents guard (`manage::dependents`) now takes
any listener's (`Turning <name> off ends what depends on it`), and the registry refreshes every row's dependents at the
end of a pass (`Inner::refresh_dependents`), since SIP starts after call media in it. The recording spool is swept only
at the process's first start, the SFU gauges registered once per factory (`SfuGaugesOf`). `/callws` and the call frames
on `/notws` stay mounted and unchecked: a call's media may be on another member, and a frame for a stopped node is
answered `noMedia`. **TURN** (`listeners/turn.rs`, `rtc::turn`) is its own listener: it needs call media, whose port is
its relay peer and whose row and advert alone carry its URLs to browsers and to XMPP's `get#IceServers`, so with call
media not running it is `Wanted::Failed` naming it. Its bind is `TurnBind` (ports, host, public host and realm, relay
range, the secret kept out of `Debug`, the node role's pairings), new first unless a port collides (each server's state
is its own); in place is `TurnLive` (the relay peers, including call media's port, so call media moved does not restart
it, the allocation and bandwidth caps, this host's own addresses), sent to the server's thread and applied by
moqui-rtc's new `Turn::set_policy`. Each listener opens on its own (`TurnNode::open_missing`, the server started with
none and told each with `In::Udp` and `In::Listen`, moqui-rtc's new `Turn::add_listener` giving it every username taken
so far), so a busy or invalid port is named and the retry opens it on the same server (`Running::incomplete`, a `Weak`
to the last server); the boot skips it only when every listener was busy (`all_busy`, the one port counted for UDP and
TCP). Its start puts it in `rtc::TurnSlot` (a `Weak`, its URLs), which the media node's registration and advert read and
the driver revokes legs through; its `published` tells the media node its URLs (`rtc::turn_changed`) after each pass,
which the node's first registration waits for (up to 2 s). A stop takes its URLs out at once, keeps its allocations
through the grace, then `TurnNode::shut` closes its listeners, connections and relays. The secret is read through
`factory.secret` only while TURN can start, as the edge Hello's pairing secret now is. **SIP** (`listeners/sip.rs`,
`sip::SipNode`): every setting it reads is taken by the user agent at its start, so its bind is the whole `SipSettings`
and nothing is in place; on with call media off is `Wanted::Failed("call media is off: …")`, and as call media turns on
or off in a pass it starts or fails in the same pass. moqui-sip's `Ua::start` now binds each listener on its own
(`Ua::failed`), failing only when none binds; one that did not (TLS with no certificate too) is named on the row and
was opened when the engine started again (no refill), until RC11-d opened it by the retry on the running engine (§4
"RC11 follow-ups"). A stop refuses new calls (503) and dials,
keeps its calls through the grace, then `Command::EndCalls` hangs each leg up and notes it `ended` to the voice services
(waited for up to 2 s), the registration's last act removes the `SipNode` row, and the user agent and runtime stop;
trunks are not unregistered, as at the process stop. `Listener::depends_on` lets "end connections now" asked of call
media end SIP's and TURN's at once in the same pass. Stop ranks before the factory: XMPP, SIP, call media, TURN. The
services' port pre-check binds call media's and SIP's hosts (127.0.0.1 when empty) and TURN's (call media's when empty).
The conf classes: `media-server`'s `enabled`, `port`, `host`, `tcp-port`, `public-address`, TURN's `enabled`, ports,
hosts, `public-host`, `relay-ports`, `auth-secret`, `allowed-peers`, `max-allocations`, `max-kbps`, `sip-server`'s ten
attributes, its eight flood caps and the `registrar` (no longer `Live`, as its engine reads it at start) are
`Apply(Listeners)`; `cascade-enabled`, TURN's `credential-hours` and `external-urls` and SIP's `edge-blocks-per-hour`
and `edge-alerts-per-hour` `Live`; an attribute the catalog does not name stays restart-class. The seventeen
`protocol.rtc.*`, `protocol.turn.*` and `protocol.sip.*` rows lost `restartRequired`. Left to RC11-b (§4 "RC11
follow-ups", built): an edge node's link already up kept its Hello, so its local node kept the edge node's media and SIP
rows until it linked again (as RC8-a left SMTP's mail area). Tests: `listeners/media_tests.rs`, `turn_tests.rs`, `sip_tests.rs`, `tests.rs` (the order and
ranks, `depends_on`, `all_busy`), `rtc/stop_tests.rs`, `rtc/turn_tests.rs` (the split, a listener opened later),
moqui-rtc's `turn/tests.rs`, moqui-sip's `ua_tests.rs`, `conf_schema_tests`, `manage_tests` (call media's dependents)
and `it/comms_live.rs` (call media on and moved with its call ended, off with the grace taking no new call; TURN on,
moved with its allocation's relay closed, Failed with call media off; SIP Failed until the pass that turns call media on,
the turn-off refused while SIP depends on it, SIP off with the grace).

After review (RC8-c): TURN's bind holds `public-host` as written and no address: a name is looked up only as a server
starts (`turn::public_ip_of`, call media's public address, `TurnLive::fallback_ip`, when it does not resolve), so a
lookup that answers another address, or none, at a pass starts no new server and a pass never waits on the resolver.
A stop draining is kept in `Draining` under its name and its `depends_on` names, so "end connections now" for call media
ends SIP's and TURN's stops at once also when it comes while they drain. moqui-sip's TCP listener is bound once and let go
before rsipstack takes it (`tcp_transport`), so a busy TCP port is named on SIP's row rather than shown as listening
(RC11-d dropped the probe: the user agent calls rsipstack's `serve_listener` itself, which answers the bind's error).
TURN's take-over counts its runs on the server (`TurnNode::hold`, `let_go`, `runs`) rather than reading its `Arc`'s
count, which the driver's revocations and `Server::turn_address` upgrade for a moment; a run dropped with no stop stops
its server there. XMPP's refill is left as it is: its node's only `Weak` is the entry's own, upgraded only in its start,
on the pass's thread under the registry's lock, and its slot holds the `Server`, not the node. `Listener::stop_margin`
(2 s by default) is 10 s for call media and SIP and 4 s for TURN, whose stops do their own work after the grace, so a
stop that runs as it should is not logged as one that did not finish. `GraceStop` runs its finish under `catch_unwind`, so
its done gate always opens, and a SIP stop is counted for call media's wait by a drop guard. The SFU gauges read nothing
once the driver ends. The SIP engine registers draining as its stop begins (`SipNode.draining`, `register#SipNode`
`draining`, `voiceNodes` leaves such a node out), so dials go elsewhere during its grace, and a live stop lets its trunks'
registrations go (moqui-sip's `Ua::unregister_trunks`, each loop's own REGISTER with Expires 0, waited for up to 2 s);
the process stop still leaves them to expire. A TURN server starts its search for relay ports at an offset of its own
and tries up to 2,048, as a new one beside an old one shares the range. SIP's Failed row says "call media is not
running". Tests: `listeners/tests.rs` (end-now during a drain), `turn_tests.rs`, `rtc/turn_tests.rs` (a name compared
as written), moqui-sip's `ua_tests.rs` (a busy TCP port, trunks unregistered), and `it/comms_live.rs` (a busy TURN
listener opened by the retry with its allocation kept; SIP draining and refusing a call with 503 in its grace, then
hanging the call up and unregistering its trunk).


### RC11 follow-ups

Decided with the user on 2026-11-28: the five open points RC0 to RC10 left, and three smaller ones from the RC8 and
RC9 notes. Four batches, each reviewed and committed on its own.

**RC11-a, the control surface.**
- The operator socket switches a carried service: `moqui operator listener NAME on|off --service S [--service-value V]`
  (the request's `service` and `service_value`; `value` is the secret's), into core's `Change`, which already checks a
  service change and refuses `allMembers` from the socket; a refusal is audited under `subject_of(name, service)`.
  `moqui operator listeners` prints each row's `subServiceList` under it (on or off, not in this build, off while its
  parent is off).
- Services and ports offers `allMembers`: `get#Listeners` answers `clusterMembers` (the other live members of this
  cluster, 0 on a lone server, null where the cluster never started), and while it is above 0 the turn-off, change and turn-on forms carry an "On every member of
  the cluster" check (the one-click Turn on links become small dialogs then); the kept confirmation carries it, and the
  published note shows through the answer's notes.
- The member summary names each built carried service whose own switch is not as shipped, `+name` or `-name` in
  `SUB_SERVICES` order after the listeners, one 255-character cap (`SubService::shipped_on`, with `Reading::Switch` given
  the shipped default it lacked: SSH's four on, the XMPP websocket off). Home shows them as "name On" or "name Off".
- `/ci/runner/` gets a switch of its own (Routes class, its default written in the conf, on as before), gated as git over
  HTTP is and listed on Services and ports.
- The startup rows of the agent protocols (MCP, A2A, the gateway) follow their switches as the webhooks row does.

As built (RC11-a): the operator socket's `Request` takes `service` and `service_value` (not `value`, the secret's) into
core's `Change`, `all_members` still false (`refused_before` refuses it from the socket); a refusal before `change` is
audited under `subject_of(name, service)` (`HTTPS's dav`), and `change` audits its own as before. The client takes
`--service NAME` and `--service-value V`, and `listeners` prints each row's `subServiceList` under it as `service NAME
on|off`, with `(not in this build)` for `built` false or `(off while SWITCH is off)` for a switch on under one that is
off, escaped with `text_of`; the usage and help name both flags. `get#Listeners` answers `clusterMembers`
(`listeners::other_members`: `live_cluster_member_count` less one while `cluster::instance_id` is some, so 0 on a lone
server, since every serving server runs `cluster::start`; null only where the cluster never started, as under `moqui
test`, or with no entity facade, and null and logged when the rows cannot be read). Services and ports keeps `allMembers`
in what `setListener` asks and in `listenerConfirm`, and the confirm form carries it hidden (its summary adds "On every
member of the cluster"); while `clusterMembers > 0` (`servicesCluster`, and each row's `inCluster` and `clusterText`,
"On every member of the cluster (N other live member(s))") Turn off…, Change…, the services' Turn off… and Turn on…
dialogs have the check, and the one-click Turn on links become dialogs (`TurnOn_${key}` with the new `TurnOnListener`
form; a service's Turn on uses `TurnOnService`, its value drop-down only for a service with several `onValues`), one-click
outside a cluster as before; Home has it through the include. `Reading::Switch` has `default` (SSH's four `true`, XMPP
over WebSocket `false`) and `SubService::shipped_on` reads a switch's or flag's default and an endpoint's default as it
reads here (`dev`: a dev instance). `summary_of(rows, turned)` puts `+name` or `-name` for each of `turned`, sorted into
`SUB_SERVICES` order, after the listener parts (`none on` a part of its own), one 255 cap; `summary` names the services
whose host said it built them (`built == Some(true)`, so a fake registry's summary is as before) and whose own switch
(`switched_on`, not `under_on`) is not `shipped_on`. Home's members table shows `none on` as Off and `+name`/`-name` as
"name On"/"name Off". `/ci/runner/` is `carried::CI_RUNNER` (`ci-runner`, `git-ci@runner-enabled`, `true` in
`MoquiDefaultConf.xml`, the XSD and `conf_schema` `Apply(Routes)`), the host's `Carried::CiRunner` (built with `git`),
mounted behind `carried::gated` as git over HTTP is, so it is listed on Services and ports, switchable by `set#Listener`
and the socket, and named in the summary when off; off, every runner call answers as an unknown path (the engine still
queues runs). The startup rows of MCP, A2A and the gateway follow their switches: `http::carried::follow` records them
through `startup_report::record_agent_protocol` (off naming its switch, or the LLM facade's as it started, which
`under_on` reads from `hold_under`) for a host that built them, at `install` and each turn; `record_agents` shares the
table and the wording and keeps the facade's own row restart-class. The OTLP receiver has no startup row. Tests:
`carried_tests` (each `shipped_on` against `MoquiDefaultConf.xml` read from the file, the CI runner listed),
`members_tests` (the services after the listeners in order, `none on; -dav`, the cap over both parts, a host's built
services not as shipped, DAV at its default and an unbuilt service not named, no other members in no cluster),
`manage_tests` (`ci-runner` among HTTPS's services), the host's `operator/client_tests` (the flags, the service lines),
`commands_tests` (the fields, a refused service change audited as `HTTPS's dav`), `usage_tests`,
`http/carried_tests` (A2A's row off, on and off again with its switch), `it/sealed_start.rs` (`dav` turned off with a
reason, refused without, and on over the socket, the row's `switchOn` following), `it/carried_live.rs` (`/ci/runner/`
the runner's answer, then the unknown path while off, then the runner's again), `ServicesPorts.spec.js` (a post with
`allMembers` applied here with "Not published to the cluster", a lockout's kept form carrying it; the actions with
`clusterMembers` 2 and null: the check, dialogs or one-click links, the kept confirmation), `AdminListeners.spec.js`
(`clusterMembers` null under `moqui test`) and `AdminOverview.spec.js` (`; -sftp; +mcp` as "sftp Off · mcp On", the CI
runner's row and control, no check outside a cluster, on Home's one render). The new screen strings have es and zh rows
in mr-l10n.

After review (RC11-a): a `service` present but blank is refused as `invalid` ("name the service: --service NAME") by
the socket's `listener` and by the client, since core reads a blank service as none and the socket's change, with no
lockout guard, would switch the whole listener; the socket checks the request's own fields (listener, service, state)
before it asks for the serving server, and `subject_of` names a service with no listener `(no listener)'s dav`. On
Change… the check reads "On every member of the cluster, turned on there too" (`clusterChangeText`), since a listener's
change writes its switch and a change for every member publishes every setting it validated, so a member where the
listener was off turns it on with the new values. `canChooseOn`, which the screen no longer read, is gone. Run-Deploy
says that `/agentws`'s shipped `dev` reads per instance (an explicit value is named on one kind of member, and a
turn-on for every member from a dev member writes `dev`, off on a production member); Pipelines says a download in
progress is cut while a runner request already on a worker completes; `ClusterMember.listenerSummary`'s description
names the service parts. Tests: `commands_tests` (a blank service refused, a service with no listener audited),
`client_tests`, `ServicesPorts.spec.js` (the Change… label) and `it/cluster_listeners.rs` (`clusterMembers` 1 on each
of two members).

**RC11-b, edge links already up.** The Ping answer gains `Hello hello = 3; string turn_secret = 4;` (additive, no
`LINK_VERSION` change). Each up connection's `LinkService` keeps the Hello it last told and TURN's generation (never the
secret); a Ping rebuilds `EdgeServer::hello` and, only on a difference, reads the pairing's SIP realm and TURN secret
and answers both. The local node checks the update names its edge node, keeps a Configure's SIP realm, updates its
status, and feeds `keep_media_node` through a `watch` of the edge's Hello, so the `CallMediaNode` and `SipNode` rows
follow media and SIP turned on or off within a Ping (15 s) rather than at the next link; the keeper idles while both are
off instead of ending. The secret travels only in a Hello answer or a Ping answer on the pinned up connection, and is
never logged.

As built (RC11-b): `PingReply` has `hello = 3` and `turn_secret = 4` (additive, `LINK_VERSION` unchanged; the
checked-in `moqui.edge.v1.rs` regenerated), and `HelloReply.turn_secret`'s comment names the Ping answer. On the edge
node each up connection's `LinkService` has `told: Mutex<Option<Told>>`, `Told { hello, turn_generation }`: the Hello as
`EdgeServer::hello` builds it, before the pairing's realm, and TURN's generation (`rtc::turn_generation`, the `TurnSlot`'s,
0 with no TURN or no `rtc`), never the secret. The Hello handler sets it once the pairing's realm and TURN salt were read
(`EdgeServer::pairing_extras`, shared with the Ping), and leaves it unset when that read failed, so the first Ping tells
the Hello again with them. A Ping builds `EdgeServer::told_now` (no database; the generation read before any secret) and
compares through the pure `changed`; only on a difference one worker job reads the realm and salt, and the answer
(`ping_reply`) carries the Hello with the realm (`with_realm`) and the pairing's TURN secret, and `told` is updated; a
read that fails is logged and nothing is told, so the next Ping tries again. No `std` lock is held across an await. On
the local node `UpLink::ping_with` answers `Pinged { rtt, members, update }`, the update an `EdgeUpdate { edge,
turn_secret }` with no `Debug`; nothing logs a `PingReply`. `Event::Ping` takes it only when `update_fits` (the link's
instance id and role, a compatible link version), else warns once per link; `take_update` puts a Configure's realm
(`Shared::sip_realm`) over it, sets `status.peer` (which `calls::linked_media_node`, `sip::linked_sip_node` and the
status screen read) and calls `MediaRows::update`. `MediaRows` is never swapped: it keeps a `watch::Sender<EdgeInfo>`, and
`update` keeps the TURN secret first (`set_peer_turn`, empty forgets it), then sends. `keep_media_node` takes the
`watch::Receiver`, a row writer (`write_rows` on a worker on a server, a closure in a test) and decides the rows
(`Rows::of`: media while the Hello has a media address, SIP while it also has a SIP address) at each turn, awaiting each
write, so writes land in order; it wakes on its timer, the realm's notify, the Hello's watch and the sender role, and
with both rows off it writes the removal once and idles on the watch and the role instead of ending. As before, the
first turn at a link writes even with both off (one removal, for a row an earlier link left), and a SIP removal is
written each turn while call media is on without SIP. A front pairing's link updates its status only: no rows and no
secret. `LocalLink::ping` builds its answer with `..Default::default()`. Tests: `accept_tests`
(`a_ping_tells_the_hello_only_when_it_or_turn_changed`: `changed` for nothing told, the same, media on and off and a TURN
restart; the realm not counted; an answer with nothing changed has no Hello and no secret; an old local node reads a new
answer, and a new one an old answer), `dial_tests` (`the_media_rows_follow_the_edge_nodes_hello_while_the_link_lasts`
with a fake writer: off at the link only the removal, on live rows each turn, SIP on later written and kept, a
Configure's realm kept over a Hello told again, off one removal and idle, on again; `a_ping_update_naming_another_node_is_ignored`:
another id, another role, an incompatible version refused, and one taken shows in the status with the Configure's realm)
and `it/edge_link.rs` (`a_link_already_up_follows_the_edge_nodes_call_media`: call media turned on and off with end-now
on one edge server, the link's status following on the same generation within a 500 ms Ping).

After review (RC11-b): `EdgeServer::turn_secret` answers a `Result`, and a secret that could not be read (the seal's
store) is no empty secret, which the local node would take as TURN off: the pure `retell` decides `Tell`, `Later` (a
realm, salt or secret read failed: nothing told, `told` kept, so the next Ping tries again; the Hello leaves `told`
unset) or `NotPaired`. `pairing_turn_salt` takes the up connection's pinned key and finds the pairing only while it is
active with that key, so a connection that outlived a revoke and a pairing again with another key, on a member that
missed the close, gets no secret: the edge node unregisters that connection's link (closing it) and refuses the call. A
failed read is logged once per connection until one succeeds, at debug once the edge node is stopping. `hello()` is the
pure `hello_with` over `Running`, read from the factory (role, SMTP, XMPP ports, the media and SIP adverts). On the local
node `take_update` holds `sip_realm` while it sets the status (and `note_configured` takes them in the same order,
`sip_realm` then status), so a Configure landing meanwhile stays in `status.peer`; its info line is only for new areas or
addresses (`offers_changed`), a restart or secret alone at debug. The row writer answers whether both rows were kept,
and the keeper idles with both off only once their removal was kept, else it writes it again every turn. The proto,
TURN, attack-surface and `offer.rs` comments say the secret goes with every Ping answer that tells the Hello again. Tests:
`accept_tests` (`the_hello_is_the_same_at_each_ping_while_nothing_changes`, read twice on a factory with media, TURN and
SIP adverts, and the areas in place; `a_ping_whose_reads_fail_tells_nothing_and_the_next_one_tries_again`, a TURN
restart told after a failed read and a failed secret, no active pairing for the key) and `dial_tests`
(`a_removal_not_kept_is_written_again`, `a_ping_update_keeps_the_new_turn_secret` through `MediaRows::update` to
`set_peer_turn`, `only_new_areas_or_addresses_are_news`).

**RC11-c, ICE-TCP and the all-in-one XMPP port.** Call media's ICE-TCP port that did not open is opened by the retry on
the running engine: `Sfu::set_tcp_candidates` and a driver `Command::Tcp`, sent on the engine's own channel, so calls that
join after it are offered TCP; the media node is taken over for the same settings (a run counter as TURN's, never
`strong_count`), never a second engine. A pass that leaves an entry failing on a port a later entry in the same pass let
go (an all-in-one node's edge tunnels and XMPP) asks for one more pass at once instead of the 30 s retry.

As built (RC11-c): moqui-rtc's `Sfu::set_tcp_candidates` sets the passive ICE-TCP addresses through `Arc::make_mut` on
the SFU's config, read at each `join`, so a leg that joins after it is offered them and the legs already there keep
theirs. The driver takes `Command::Tcp { addr, streams }`, which sets its `tcp` (where its TCP transmits go and what
`TcpIn` is taken for) and the SFU's candidates; it is no longer given ICE-TCP at its spawn (`driver::run` lost its `tcp`
parameter), so a start and a later pass open the port the same way. `rtc::Shared`, the media node's engine, keeps the
`MediaConfig` it was started for, its bound and public addresses, its own driver's `SyncSender` (never the process-wide
`media()` lookup, which in a process of several servers may hold another factory's node), the ICE-TCP `Streams` map,
the listener's bound address and a run counter. `Shared::open_missing` binds `media-server@tcp-port` while holding the
`threads` lock (none: the stop took them, so it gives up), starts `tcp::start` with the node's stop flag, keeps its
handle in `threads` for `finish` to join, then sends `Command::Tcp` on the node's own channel; a new node calls it
before its channel becomes the process's and before its registration thread starts, so the command comes before any
frame. `MediaNode` is now a run of the node, as `TurnRun` is of its server: `MediaNode::start` takes over the node in
`MediaSlot` when `Shared::takes_over` (the same config, not draining, not stopped; `begin_stop` leaves the slot first,
so a draining node is never found there) and opens what it lacks, refuses a node of other settings that runs (an `Err`,
never a second engine on the process's channel), else starts one; each run holds the node (`holding`, `runs`,
`let_go`), `begin_stop` returns at once while another run holds it, `end_now_handle` is none and `finished` true for a
run that did not stop, and its drop stops the node only when its stop stopped it or it was the last run (the counter,
not `Arc::strong_count`, since `MediaSlot` holds the `Arc`). `MediaRun::incomplete` names the ICE-TCP port that did not
open, so the registry keeps it as the last error (the row stays On; Needs attention reads only Failed rows) and its
retry refills: the start takes the node over, the old run's stop stops nothing, and the calls go on. The row says
"…, which the retry opens"; `CallMedia::log_failed` logs a reason once until it changes (the log moved out of
`MediaNode::start`, which logged at each try). The unit test that set the process's driver channel and the new one
take `rtc::CHANNEL_TESTS` in turn. **The follow-up pass**: `Inner::pass` notes, for an entry that acted, whether an
earlier entry of the pass was left failing (`failing`, as the retry reads a published row: live and Failed or Skipped,
or a last error while it runs) and this one let go (`lets_go`: `Stopped` or `Rebound`); at the pass's end, once its
stops finished, it sets `Inner::follow_up`, and `after_pass` (called where `retry_if_failing` was, by `Registry::run`
and the
worker) asks the worker for one pass of `Cause::Signal("follow-up")` at once, merged as any request, else the retry; the
follow-up's own end asks for the retry if something still fails. Neither a boot pass nor a pass that carries the
follow-up's cause asks for one, so two entries that take a port from each other ask for one pass each time and never
loop; none is asked while the registry is shutting down, and the worker drops a follow-up it has not begun once `join`
marked it ended (the process stop joins the worker first). A kept bind an overlapping rebind could not take is left
alone by the follow-up, as by the retry (it is not `asked`). Tests: moqui-rtc's
`a_leg_that_joins_after_new_tcp_candidates_is_offered_them` (a TCP-only leg that joined before stays unconnected, one
that joins after connects over TCP), `rtc/driver_tests`
(`a_tcp_command_told_later_takes_tcp_in_and_offers_the_candidate`),
`listeners/media_tests` (the row; `a_start_for_the_same_settings_takes_the_node_over_to_open_its_ice_tcp_port`: a busy
port in `incomplete`, the same node taken over and the port opened, the old run's stop stopping nothing, other settings
refused, the last run's stop letting the ports go), `listeners/tests.rs`
(`a_port_a_later_entry_lets_go_is_taken_by_one_follow_up_pass`,
`a_follow_up_pass_asks_for_no_other`, `the_process_stop_drops_a_follow_up_not_yet_begun`), `it/comms_live.rs`
(`a_busy_ice_tcp_port_is_opened_by_the_retry_with_the_call_kept`) and `it/xmpp_live.rs`
(`an_all_in_one_nodes_xmpp_takes_a_port_the_tunnels_let_go_in_the_next_pass`, which fails without the follow-up).

After review (RC11-c): the follow-up is decided at the pass's end, once its stops finished, in both orders: one entry
that acted let go (`Stopped` or `Rebound`) and any live entry is failing as published (`Inner::any_failing`, which the
retry reads too), so a later entry failing on a port an earlier one let go (an all-in-one node's tunnels when XMPP is
turned off on their port, since XMPP lets its listeners go as its stop runs) is asked for too. `Inner::follow_up` is
only
set to true there and taken by `after_pass` with a swap, so a pass on another thread between a worker pass and its
`after_pass` neither hides nor takes the request. A pass is kept from asking only when every cause is the follow-up's,
so a follow-up merged with a person's change, a reload or a set value asks as that request would, while a pure follow-up
still never asks. ICE-TCP's accept thread and its connections' threads have a stop of their own (`TcpThread`), which the
node's stop sets too; `open_missing` sends `Command::Tcp` with the threads held (the driver drains without them and
ends only after a stop that took them, so it waits only on a full queue) and keeps `threads.tcp` only once it was sent,
else stops and joins that thread, so a later pass tries again. `Shared.tcp` is cleared by `finish`. The once-per-reason
logs start over: call media's for a node it started rather than took over (`MediaNode::fresh`), TURN's and XMPP's when
their entry turns off (`published` with `Now::Off`; not at a failed start, which each retry makes afresh). Tests:
`listeners/tests.rs` (`an_earlier_entry_that_lets_go_starts_a_later_one_in_one_follow_up_pass`; in
`a_follow_up_pass_asks_for_no_other` a follow-up merged with a reload asks, and a pass that asks for none leaves one
asked before standing), `listeners/media_tests` (`fresh`, ICE-TCP closed with the last run) and `it/comms_live.rs` (a
leg that joins after the refill is answered with the ICE-TCP candidate on that port, `tcptype passive`, which fails when
`Command::Tcp` is not sent).

**RC11-d, SIP.** A SIP listener that did not open is opened by the retry on the running engine: moqui-sip's
`Ua::open_missing` serves a late UDP (`serve_connection`), TCP (`TcpListenerConnection::serve_listener`, which returns the
bind error, so the probe goes) or TLS (`accept_tls`) listener on the serving endpoint, adds it to `listens` and to the
ports the block inspector counts as accepted (SEC-COM-26's close of a connection that authenticates nothing); the host
refreshes the SIP address, the register addresses and the advert, and reads the TLS pair again, so a certificate added
later opens TLS. Calls and trunk registrations stay.

As built (RC11-d): moqui-sip's `Ua::open_missing(tls)` opens each listener set that is not open, each on its own, on the
serving endpoint, under an async `opening` lock (one at a time): UDP by `udp_transport`, then
`transport_layer.add_transport` (rsipstack's `listens`, which outbound UDP, the Via and `get_listen_addrs` read) and
`transport_layer.inner.serve_connection`, listed ahead of a TCP listener that opened before it (UDP listed, then TCP's
`del_transport` and `add_transport` again, so `listens` is never empty), as at the start, since rsipstack takes the
first listener for the Via, Record-Route and Contact of what it sends with no transport of its own (an INVITE over UDP);
TCP by `TcpListenerConnection::serve_listener` (given `layer.inner`), which binds (SO_REUSEADDR, as tokio's bind) and
answers the bind's error, then `add_transport`, so the probe-then-drop is gone (`free_port` still picks a port of 0
first, so the port is known); TLS by `tls_transport` and a spawned `accept_tls`, as before (not in `listens`, as
before). `UaConfig::udp` and `tcp` are kept (`udp_set`, `tcp_set`), and TLS comes with each call (its address,
certificate and key), so the host decides it. `Ua::start` builds the endpoint with no listener, serves it, then opens
them all through `open_missing` (one path; none open is still an error, the UA shut down): rsipstack's `serve_listens`
serves what `listens` holds once, as the endpoint starts, so `serve_endpoint` spawns the endpoint's `serve` and answers
once its first poll ran, which in 0.8.6 has claimed the transport events and served the (empty) `listens` before its
first wait, and no listener is ever served twice. `Inner.bound` and `Inner.failed` are behind locks (`Ua::bound`,
`Ua::failed`, `contact`); `failed` is the last try's. **Security:** the block inspector's `listen_ports`, which decides
`accepted` and so the SEC-COM-26 close of a connection that authenticates nothing (the connection caps,
`connection_opened`, hold on every stream connection whatever its port), is an `Arc<RwLock<Vec<u16>>>` shared with
`Inner`; a TCP listener's port is added before `serve_listener` binds it (taken out again when the bind fails), a TLS
listener's before `accept_tls` starts, so no connection on a late listener skips that close. On the host, `SipSlot`
holds `SipNow { generation, address, shared }` and `SipShared` the `SipSettings` it was started for, a run counter
(`runs`, `let_go`; `SipNode::holding`), the registration's `Addresses` (shared with the register thread, whose loop
registers again when their change count moves) and `dedicated`. `SipNode::start` takes over the engine in the slot when
`SipShared::takes_over` (the same settings, not stopping), else refuses one of other settings ("SIP runs already, on …,
with other settings"), else starts one; `SipShared::open_missing` holds `running` (none: an error, as its stop took it),
reads the TLS pair again through `tls_of` (shared with the start) unless TLS is open, runs `Ua::open_missing` on the
engine's runtime with `edge::on_runtime` (5 s), and then tells what is open (`SipShared::tell`, at every call, so a
listener that opened after a try gave up waiting is told by the next): the slot's address, and, when they changed
(`Addresses::set` answers whether they did: TLS later, or UDP and TCP after TLS alone; TCP beside UDP on one port
changes none), the registration's addresses and the advert (`sip_advert`). `SipNode::begin_stop` returns at once while
another run holds the engine, before it sets `stopping`, leaves the slot, counts `Stopping` or registers draining;
`end_now_handle` is none and `finished` true for a run that did not stop; its drop stops the engine only when its stop
stopped it or it was the last run. `SipRun::incomplete` names the listeners that did not open, so the registry keeps
them as the last error and its retry refills (the row says "…, which the retry opens"); `Sip::log_failed` logs a reason
once until it changes, and all again for an engine started rather than taken over (`SipNode::fresh`,
`Sip::newly_failing`). A listener that stays missing (TLS with no certificate) has the retry run every 30 s while SIP is
on: each takes the engine over, reads `runtime/cert` and opens nothing, its logs deduplicated and the row On with its
last error. `GraceStop::begun`, which only SIP's stop read, is gone. Tests: moqui-sip's `ua_tests`
(`a_listener_that_did_not_bind_opens_later_and_the_trunk_stays_registered`: a busy TCP port beside UDP, a trunk
registered over UDP, the port let go, `open_missing` leaves none failing, TCP answers the trunk's OPTIONS, no REGISTER
again; `listeners_opened_later_close_an_unauthenticated_connection`: SEC-COM-26 on a late TCP listener and on a TLS
listener given later, a client's handshake done, each closed at about the limit, which fails without its port in
`listen_ports`; `an_unauthenticated_tls_connection_is_closed_after_its_deadline`, the same on TLS opened at the start;
`a_udp_listener_opened_later_is_listed_ahead_of_tcp`), the host's `sip/tests`
(`a_listener_opened_later_is_registered_and_advertised_only_when_an_address_changes`), `listeners/sip_tests` (the row;
`a_reason_is_logged_once_until_it_changes_or_the_engine_is_new`;
`a_start_for_the_same_settings_takes_the_engine_over_to_open_a_listener`: the busy TCP port in `incomplete`, the same
engine taken over and the port opened, the old run's stop stopping nothing, other settings refused, the last run's stop
letting the ports go) and `it/comms_live.rs` (`a_busy_sip_tcp_port_is_opened_by_the_retry_on_the_same_engine`: the retry
`Applied`, TCP accepting, the same SIP address, the row clean, the `SipNode` row not draining, the trunk's registration
kept).

## 5 Tests

Listeners do not exist under `moqui test`, so their behavior is checked by Rust integration tests in
`crates/moqui-host/tests/it/` and the screens and services by regression specs; nothing here needs an acceptance test.

| What | Where |
|---|---|
| Reconcile: the action for each wanted-against-running case, a failed start leaving the others, the order | unit tests beside `listeners/` |
| Conf: the retired spellings refused, each listener attribute's class, `set_value` running the hook, every runtime conf still passing the schema | `conf_schema`, `conf_reload` and `runtime_conf_tests.rs` |
| HTTP on then off on a running server: connects, then refused; a port change binds the new before closing the old; a busy port leaves the old running | `tests/it/listener_control.rs` |
| SSH off and on; each `access` mode's offered methods; a dialog session ended when the mode leaves `open` | `tests/it/ssh.rs` |
| A lone member has no cluster port; it opens when a second member starts (a short `lone-check-seconds`) and the joiner's first messages arrive after the clear-all | `tests/it/cluster_notify.rs` |
| The self-signed certificate is made once, serves a name with none, and gives way to an installed one | `tests/it/acme.rs`, `tls_tests.rs` |
| `set#Listener`: a holder and a non-holder, the reason required, the lockout and public HTTP refusals and their confirmations, `endNow`, the audit line, a setting the environment names | `runtime/components/base/framework/test/AdminListeners.spec.js`, with a stub registry |
| Home's button and dialog for a holder, and their absence without the permission, on Home's one html render; Services and ports rendered once | `runtime/components/base/tools/test/AdminOverview.spec.js`, a new `ServicesPorts.spec.js` |
| Operator socket: `listeners` and `listener <name> on|off` | `operator/socket_tests.rs` |
| Fixtures that assume 8080 or 8444 by default | `port_check_tests.rs`, `startup_report_tests.rs`, `test_cmd/serve.rs`, `tests/common/mod.rs`, `AdminProtocols.spec.js`, `SystemAttention.spec.js` |

## 6 Decisions

| Question | Choice | Why |
|---|---|---|
| A new production server with no certificate | A self-signed certificate until one is installed or set up with ACME (decided with the user, Nov 27) | 8443 answers at first start, so setup and health checks need no HTTP port |
| SSH default access | `open`: public to the TUI sign-in (decided with the user, Nov 27) | Today's `login-dialog` behavior, and the only password route for an account with a second factor |
| What "cert required" means for SSH | A registered public key (`UserSshKey`) (decided with the user, Nov 27) | It exists; OpenSSH user certificates are not in scope |
| Where a switch is kept, and its reach | This server's `runtime/.env`, with an opt-in "all members" (decided with the user, Nov 27) | It survives a restart, and the dialog, the conf, SIGHUP and the socket stay one mechanism |
| SMTP's written port | 2525; the edge and all-in-one confs set 25 (decided with the user, Nov 27) | Unprivileged, as 8443 and 2222 are, so turning it on works without the right to bind a low port |
| Which carried services are on by default | Today's: DAV, `/notws`, `/termws`, SFTP and git over SSH on; MCP, A2A, the gateway and webhooks off (decided with the user, Nov 27) | Only the listener defaults change; each of these is already decided per user by a permission |
| A timer on a switch | None (decided with the user, Nov 27) | Off until a person turns it on is the safe direction in an incident, and the log says who and why |
| How a lone member notices a second | The member table read every `lone-check-seconds`, 15 by default (decided with the user, Nov 27) | No extra database connection on a quiet single server; a deployment that adds members often lowers it |
| HTTP on a public address with no TLS and no proxy believed | Confirm, then warn under Needs attention (decided with the user, Nov 27) | A server behind a load balancer the conf does not know still works; a boot-time refusal stays Sealed-Secrets §3.8's |
| Connections when a listener closes | 5 s for requests in flight, and "End connections now" on the turn-off form (decided with the user, Nov 27) | An incident does not wait, and no listener gets another setting |
| How "off" is written | An `enabled` attribute beside a written port; the old spellings refused | One spelling, and a switch that keeps the port |
| Rebuild the router or check a flag | Check a flag per request (§3.8) | The router, guard and permits stay as built; a flag read is cheap |
| A new permission or `CONF_EDIT` | `LISTENER_CONTROL`, sealed | A responder switches services without the right to edit the conf |
| Detecting a cluster | The member table, read more often while alone | [archive/Cluster.md](Cluster.md) rules out any discovery but the table; no extra database connection on a quiet single server |
| A listener that cannot bind at boot | A Failed row on System Home and in Needs attention, and the boot goes on, for HTTP, HTTPS, SSH and the cluster port as for the others; each changes in the phase that makes it live (decided with the user, Nov 27) | §1's failure tolerance; the operator socket and SIGHUP stay as ways back |
| How the work runs | RC0 to RC10 in one run, a commit per phase on master (decided with the user, Nov 27) | |
| gRPC's switch | `grpc-listen-enabled`, beside the services' own `grpc-enabled` | A service can be served over HTTPS with port 4317 closed |
| SIP's and TURN's TLS ports | Written empty, their numbers in the comment | An environment name cannot empty a written port; their TLS needs a certificate |
| A listener on but missing a setting | Failed, naming what is missing | Skipped already means busy at the start check |
| A port set without `enabled` (on, before) | A warning at boot and in the Off row, no refusal | A live turn-off writes `enabled=false` and keeps the port |
| A value the OS environment names | Set as a process property, held until the restart | A process property outranks the environment in readers and in a reload; `.env` would not |

## 7 Not in scope

- OpenSSH CA-signed user certificates.
- A timer that turns a service back on, and a Postgres NOTIFY for a faster cluster join (§6).
- HTTP/3, XMPP s2s, and any listener that does not exist today.
- Restarting a production server from the UI, and the settings that are restart-class for other reasons (datasources,
  keys, `instance@purpose`, worker pools).
- Background loops with no port (mail polling, the scheduler, telemetry export); Monitor › Settings and the recovery
  ladder cover the ones that can change today.
- The incident runbook itself ([Sealed-Secrets](../Sealed-Secrets.md) §3.12, S15), which will name these switches.

## 8 Implementation design

From the review of 2026-11-27, checked against the code. Line numbers drift; the names are what to search for.

### 8.1 The registry (RC0)

**Core slot**, `crates/moqui-core/src/listeners.rs`, per factory as `web/protection_view.rs` is (tests run several
servers in one process, so not process-wide):

- `trait ListenerControl: Send + Sync { fn listeners(&self) -> Vec<ListenerInfo>; fn reconcile(&self, ReconcileRequest, wait: Duration) -> Result<Vec<Outcome>, String>; fn reconcile_later(&self, ReconcileRequest, delay: Duration); }`
  with `install(factory, Arc<dyn ListenerControl>)` and `control(factory) -> Option<Arc<dyn ListenerControl>>`.
- `Cause { Boot, Shutdown, ConfReload, SetValue(String), Signal(&'static str), Request { user, reason } }`, shown
  with `Display`.
- `ListenerInfo { name, state: startup::State, since, cause, address, live, pending, last_error, connections, dependents, selectors }`.
- `ReconcileRequest { cause, end_now: Vec<String> }`; `Outcome { name, action (same, started, stopped, rebound, applied, held, failed), detail }`.
- `SWITCHES: [(report name, enabled selector, port selectors)]` (RC1), which the upgrade warning, the protocol facts,
  `test_cmd/serve.rs`, the services and the default-surface test read.
- Which listener a request or SSH session came over belongs to the request (`WebRequest.listener`, RC4), not to
  this trait.

**Host registry**, `crates/moqui-host/src/listeners/` (`mod.rs`, `entry.rs`, `worker.rs`, `control.rs`, an entry
file each for `ssh`, `cluster`, `comms`, `web`, and `tests.rs`), gated as `boot_server_factory` is:

- `trait Listener { type Bind: Clone + PartialEq + Debug + Send; type InPlace: Clone + PartialEq + Debug + Send; type Run: Running<Self::InPlace>; fn name; fn stage -> Stage; fn stop_phase -> StopPhase; fn live() -> bool { false }; fn fatal_at_boot() -> bool { false }; fn selectors() -> &'static [&'static str]; fn wanted(&Ctx) -> Wanted<Bind, InPlace>; fn start(&Ctx, &Bind, &InPlace) -> Result<Option<Run>, String>; fn overlaps(&old, &new) -> bool; fn dependents(&Ctx) -> Vec<String>; fn target(&Bind) -> Option<port_check::Target> }`.
  `start` answering `Ok(None)` means a wrapped start of today found it off and recorded why itself (RC0 wrappers only).
- `Wanted { On { bind, in_place }, Off(reason), Skipped(reason), NotYet }`; `NotYet` is a web entry before the router
  exists.
- `trait Running<P>: Send { fn state; fn address; fn apply(&mut self, &P) {}; fn begin_stop(&mut self, StopHow); fn finished(&mut self, wait) -> bool; fn connections -> Option<usize> }`,
  `StopHow { Process, Grace(Duration), Now }`; `begin_stop` never waits out the grace.
- A generic `Slot<L>` holds the wanted-against-running diff once, tested with fake listeners, behind an object-safe
  `Entry` trait.
- `Registry(Arc<Inner>)`: `entries: Mutex<Vec<Box<dyn Entry>>>` held for a whole pass (the one lock), a `snapshot` of
  `ListenerInfo` published after each action so readers never wait on a pass, `web: OnceLock<WebContext>`,
  `shutting_down`. Methods `run(Scope, Cause)`, `install_web`, `request` (returns a receiver of the outcomes),
  `stop(StopPhase)`, `close`, `address(name)`, `snapshot`.
- `Ctx { factory, boot: BootInputs { bind, runtime_dir, cluster_posts }, web: Option<&WebContext>, cause }`. Entries
  read settings with `conf_env::setting_on(factory, …)` in RC0 and the factory's running conf (`factory.conf_value`
  of the keyed selector) from RC1 on, never the process-wide `conf_env::setting`.

**Threads.** `run` is called only on a plain thread with no ExecutionContext entered: the boot thread, a
`spawn_blocking` thread inside `http::listen` for the web pass, or the `moqui-listeners` worker. A conf hook may fire on
a thread that holds a transaction, so hooks, signals and services only enqueue; the worker merges what is waiting into
one pass (causes merged, `end_now` joined, deferred requests held until due) and answers each request that asked.
Async binds go through `on_runtime(handle, future)` (spawn plus a std channel, as `edge::block_on`), never
`Handle::block_on`. A `Running` is dropped only on a plain thread: the Drops of `ClusterEdge` (it blocks), `XmppNode`
and `SipNode` (they drop their own runtimes) panic or stall on an async thread. `stop(StopPhase::Web)` sets
`shutting_down` under the lock first, so a reload during the drain cannot start HTTP again.

**Live flag.** Every entry's `live()` is false in RC0. Boot passes and shutdown stops act on every entry. Any other
pass skips a non-live entry: it computes `wanted` only to fill `ListenerInfo.pending` ("waits for a restart") and
starts and stops nothing. A test `live_matches_the_conf_schema` (from RC1) checks that an entry's selectors are all
`Apply(Group::Listeners)` exactly when it is live.

**Boot passes and Drop.** `Listeners::All(ports, bool)` becomes `Listeners::All(ports, ListenBind)` (the cluster port
when the bind is not `None`). After the request pool and pass sender (after the empty-database re-boot, so the registry
belongs to the final factory): `run(Stage(BeforeCluster))?` (SSH, fatal in RC0), today's cluster notify,
`cluster::start` and workers, `run(Stage(ClusterPort))?` (fatal in RC0), today's installs, `run(Stage(Comms))` (call
media with TURN, SIP, XMPP, SMTP; never fails). `http::listen` builds the web context, `install_web`, then
`spawn_blocking(run(Stage(Web)))`. `ServeProcess` replaces `sshd`, `cluster_edge`, `rtc`, `sip`, `xmpp` and `smtpd`
with `listeners: Option<Registry>`; its `Drop` keeps today's order: join the worker, `stop(Web)`,
`runtime.shutdown_timeout(5s)`, `stop(BeforeFactory)` (XMPP, SIP, call media), `factory.shutdown()`, pass sender, pdf,
`stop(AfterFactory)` (SMTP, SSH, cluster), the notify listener, then the rest.

**Startup rows.** `startup::Entry` gains `since` (the time `record` stamps) and `cause` (`set_cause`, which the
registry calls after each action, so today's recorders need no change). `to_value` adds them after `name`, `state` and
`detail`; consumers read only those three.

**Port check.** `port_check::check_one(&Target)` (the services' pre-check) and `explain(&Target, &io::Error)` (the
port, property, host and holder text, factored out of `check`). The process-wide `BUSY` list is read only for
`Cause::Boot`.

**RC0 entries.** SSH wraps `ssh::server::start`; the cluster entry wraps `cluster_edge::listen` (Off, "reached in
process only", when the bind is `None`); call media, SIP, XMPP and SMTP wrap today's starts (`Bind = ()`; `start_smtp`
moves into `comms.rs`); HTTP, HTTPS (standby included) and gRPC wrap today's binds in `http::listen`, from a
`WebContext` (the axum handle, `WebApp`, permits, the TLS acceptor, the process-wide shutdown receiver, limits, the
HTTPS plan). The edge conf tunnels stay inside `edge_link::start` until RC8.

### 8.2 The conf shape (RC1) and the defaults (RC6, RC7)

| Listener | Attributes | RC1 default | Later |
|---|---|---|---|
| HTTP | `webapp[webroot]@http-listen-enabled`, `@http-listen-port` | true, 8080 | RC7 false |
| HTTPS | `@https-listen-enabled`, `@https-listen-port` | true, 8443 | |
| gRPC | `@grpc-listen-enabled`, `@grpc-listen-port` | true, 4317 | RC7 false |
| SSH | `ssh-server@enabled`, `@port`, `@host` | false, 2222, 127.0.0.1 | RC7 true, 0.0.0.0 |
| Cluster | `cluster-member@https-port` (empty still means 8444) | 8444 | RC6 `listen="auto"`, `lone-check-seconds="15"` |
| SMTP | `smtp-server@enabled`, `@listen-port` | false, 2525 | |
| XMPP | `xmpp-server@enabled`, `@port`, `@tls-port` | false, 5222, 5223 | |
| SIP | `sip-server@enabled`, `@port`, `@tls-port` | false, 5060, empty | |
| Call media | `media-server@enabled`, `@port`, `@tcp-port` | false, 10000, empty | |
| TURN | `media-server/turn-server@enabled`, `@port`, `@tls-port` | false, 3478, empty | |

A switch is compared trimmed and case-insensitively with `true`. RC1's conf edits keep each server as it is: the dev
conf sets `http-listen-enabled="false" grpc-listen-enabled="false"` and `<ssh-server enabled="true"/>`; the load-test
and dev-group confs turn SSH on; the edge, edge-cluster, full-stack, multi-domain and all-in-one confs turn call media
and TURN on and list `smtp_server__enabled` and `sip_server__enabled` among their `.env` names; the basic-comms test
conf turns call media on at port 0. Test servers turn HTTPS off unless the test names it (`tests/common`
`TEST_LISTENERS_OFF`, `test_cmd/serve.rs`), since an Address bind no longer means no HTTPS; RC7 adds SSH there.

**Retired values.** `conf_env::RETIRED_VALUES: [(selector, values, replacement, hint)]` and
`retired_value(path, value)`, shared by `refuse_retired` (which runs on the merged conf, so environment names are
caught too) and `set_value`. RC3 adds `ssh-server@login-dialog` → `access` to `RETIRED_ATTRIBUTES` (true is `open`,
false is `login`). The XSD gets a digits-only type for a single port and digits-or-empty for a transport's port, and
`runtime_conf_tests` runs `refuse_retired` over every runtime conf.

**Upgrade warning.** At boot, after `refuse_retired`, for each `SWITCHES` entry: when it is off, a port selector was
set by the deployment (an override, or a conf file other than `MoquiDefaultConf.xml`) and `enabled` was not, log a
warning naming the port, its source and the switch, and keep it for the Off row. The boot overrides (name, source,
selector) are kept in a factory extension, which RC4's "where each value comes from" reads as well. The warning is
removed after one release.

**`set_value`.** `conf_reload::set(factory, selector, value, persist) -> SetOutcome { selector, env_name, previous,
before_kept, kept: DotEnv | SealStore | UntilRestart, outranked_by, class, problems }`; `set_value` stays as a wrapper
for `setConf`. With `persist`: when the OS environment names the attribute, a process property only (`UntilRestart`,
outranked by nothing until the restart, then by the environment); otherwise `.env`, clearing or setting a process
property of that name, and reporting a `-D` from the start as what outranks it at the next start. It refuses a retired
value. The `.env` value it reports as before is read from the file, not the table loaded at start. After `replace_conf`
it releases the `Applying` lock, then runs the hooks of the attribute's group (`conf_schema::attribute_class`, which
walks `CATALOG` as `diff.rs` does) unless the caller holds them for a change of several settings. Tests inject the
environment lookup rather than set environment variables.

**Readers.** Each family's readers move with its default and XSD change:

- Web: `listen_address` (a Property bind gives the port when enabled; an Address bind is unchanged), `tls::plan`,
  `planned_port` and `listen_port` (no `use_default_port`; HTTPS is required in the port check when enabled and a
  certificate exists or the instance is dev), `grpc_listen`, `port_check`, core `web/mod.rs` `local_web_ports`,
  `edge/ports.rs` (reserve both the set port and the usual one), the edge and ACME messages, `usage.rs` and its help,
  `scripts/moq` (`build.sh`, `test.sh`, `core.sh`), the desktop node's `listen_properties`.
- SSH and SMTP: `ssh/server.rs` listen targets, the Off reasons in `lib.rs`, `moqui-dav` (the SFTP link),
  `moqui-git` (`SshAddress`), the core cluster message, `smtp.rs` `listen_target_by`, `edge_link/offer.rs`,
  `edge/setup.rs`, `protocol_admin.rs` (the `enabled` attributes, targets gated on them), `ConfigurationProtocols.js`,
  mr-mantle `SmithyGit.js`.
- Comms: XMPP is on when enabled with a domain (enabled with none is Failed); `moqui_core::comms::xmpp_domain(factory)`
  answers None unless enabled and replaces the domain test in `xmpp_off.rs`, `http.rs`, `edge_link/tunnel.rs`,
  `probe.rs`, `acme/services.rs`, core `edge/claims.rs` and `service/edge.rs`; the screens and scripts that test the
  domain (`Maps/Browse.xml`, `EdgeNode/Pair/Discover.xml`, `Status.xml`, `LocationShares.js`, `XmppServices.xml`)
  test `enabled` too. SIP, call media and TURN settings and their `_off` stubs; their `listen_targets(conf)` read the
  merged conf, as SSH's and SMTP's do. `Calls.js`, `Voice.js`, `SipDevices.js` and the Voice texts.
- Data and docs: `protocol.*.enabled` `InstanceSetting` rows (restart-required until the listener is live), the XSD
  documentation, Run-Deploy's ports and settings tables with an upgrade note, the pre-production skill's upgrade
  list, Sealed-Secrets §3.9 ("until it is enabled"), mr-l10n strings that quote `media-server@port`.

**Test fixtures.** A one-off rewrite over `crates/moqui-host/tests/` puts an `…__enabled` "true" tuple beside each
`ssh_server__port`, `smtp_server__listen_port`, `media_server__port`, `turn_server__*`, `sip_server__*` and
`xmpp_server__domain` tuple, and turns `…_listen_port` "off" into `…_listen_enabled` "false"; the XMPP, SIP and TURN
tests set unwanted written ports to 0 by hand. RC6: members and the edge-cluster tests set `listen=on`, one test runs
`auto` with `lone_check_seconds=1`, the desktop sets `listen=off`. RC7: SSH off in `TEST_LISTENERS_OFF`, the spawned
servers of `server_restart.rs` and `skeleton.rs`, and each direct `start_server` caller checked.

**RC7.** The default conf and XSD defaults; a self-signed certificate (`tls::ensure_self_signed`, used for a name with
none of its own, given way to by an installed or ACME certificate, ignored by edge pairing and the expiry source,
under Needs attention); the dev conf keeps `<ssh-server host="127.0.0.1"/>`; the pass authority conf keeps 4317 if it
needs it; podman publishes 8443 and 2222 and checks `https://127.0.0.1:8443/health`; the desktop turns SSH off; the
docs of §3.9 plus `docs/Build-Test.md` and the V12 proof page; the test `the_default_conf_opens_only_https_and_ssh` in
`crates/moqui-devkit/src/runtime_conf_tests.rs` (Sealed-Secrets S12).

### 8.3 HTTP, HTTPS and gRPC live (RC2)

Binds: HTTP a `SocketAddr`; HTTPS `(SocketAddr, Serving | AcmeOnly)`, wanted when enabled and a certificate is there
or ACME wants it (a task turns changes of `acme.wanted()` into a `Signal("ACME")` request); gRPC `{ addr, tls, otlp,
pass }`, its routes built at each start. `tls::plan` splits into the material (built once) and the bind.
`serve(listener, tls, web, permits, stop, ended)`: `stop` yields the grace (`shutdown-timeout` for the process,
`LIVE_STOP_GRACE` or 0 for a live stop); after it `ended` fires and each connection task drops its connection, the
edge and manage links included. `Peer` gains the listener's name and its `closing` receiver, put into the request as
`OnListener`; `http::closing_of(&extensions, &state)` answers it, or the process-wide signal for a connection in
process, and the ten handlers that wait on `state.shutdown` use it. `Server::address()` reads the current address from
an `Addresses` extension; `https_address()` and a new `listener_address(name)` too.

### 8.4 SSH live (RC3)

`Bind { host, port }`, the host key read at each bind. `InPlace = SshLive { access, limits, git_password_auth,
git_any_account, sftp_drives, tui, sftp, git, shell }` in an `ArcSwap` on the intake; the session maxima become
atomics. Three russh configs are made at start, one per `access` (`{public key, keyboard-interactive, password}`,
`{public key, password}`, `{public key}`); a connection takes the one for the access it sees at accept, and the auth
handlers check it too (the cluster's key works in every mode). A `dialog_off` watch ends the sessions still at the
sign-in dialog when access leaves `open`. Each accept loop has its own `ended` signal; edge tunnel streams use the
intake's. A start or rebind sets `SSH_FINGERPRINT_PROPERTY` and `SSH_ADDRESS_PROPERTY` and calls a new
`moqui_core::cluster::refresh_member(factory)`.

As built (RC3): the configs are made at each bind rather than once at start, since the host key is read at each bind;
the intake keeps the newest bind's for tunnel streams. `open` with the terminal client off is served `login`'s config.
The tunnels' stop is opened and closed from the entry's `published` (a bind running, or not), so a rebind keeps them,
and follows the last bind's stop (grace or at once). An auth handler takes a method only when both the access mode at
accept and the mode now take it. An `access` that is no mode reads as `key`, and a flag that is neither true nor false
as off, each named on the row and in the log. `SourceSlots` (moqui-lib) takes new limits while held, for the
per-source shares. `set` refuses a renamed attribute as the boot does, and `RETIRED_ATTRIBUTES` carries a hint.
`dialog_off` follows whether the dialog is offered (`access` and `tui-enabled`). A connection signed in by a password,
an app password included, is given no new channel or request once the mode takes no password, and a password login is
checked against the mode again after its hash; System › Terminal Sessions ends terminal, command and host sessions, not
SSH connections, which end with their client, the 10 minute idle timeout or SSH's stop. A failed new bind applies the
change's in-place settings to what keeps running (registry-wide, `entry.rs`). The member row is rewritten on a thread
of its own, one rewrite at a time, off the pass. The intake, binds and tunnels are `ssh/intake.rs`.

### 8.5 How it is built

Each batch is implemented by one agent and reviewed by another before it is fixed and its phase committed; while
working only the batch's own tests run, and the regression suites run once at the end. Batches: RC0-A (the core slot,
the startup fields, the port check pieces, the registry with its unit tests, not wired), RC0-B (the SSH, cluster and
comms entries, the staged boot, `ServeProcess`), RC0-C (the web entries, `http::listen`); RC1-a (the core mechanism),
RC1-b (web), RC1-c (SSH and SMTP), RC1-d (XMPP, SIP, call media, TURN), RC1-e (the warning, `SWITCHES`, data, docs);
RC2; RC3; RC4-a (the services), RC4-b (the operator socket); RC5; RC6; RC7-a (the certificate), RC7-b (the defaults);
RC8-a (SMTP and the edge conf tunnels), RC8-b (XMPP), RC8-c (call media, TURN, SIP); RC9; RC10; RC11-a to RC11-d.
