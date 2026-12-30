# Conf reload and component deploy

A running server can take changes to its conf files without a restart, where what reads the setting allows it, and
names the rest as waiting for a restart. System › Conf shows the merged conf with the file each value came from, and
edits a conf file. A running server can also load a component placed in a component directory, without a
restart. The design and status are in [plans/archive/Component-Deploy.md](../../plans/archive/Component-Deploy.md).

The code: `crates/moqui-core/src/context/conf_reload/` (the catalog, the diff, the apply and the view),
`crates/moqui-devkit/src/deploy/` (the component load and the services), and `crates/moqui-host/src/http.rs` (SIGHUP
and the web protection hook). Services: `org.moqui.dev.ComponentServices`. Screens: System › Conf (its Settings,
Edit and Changes tabs) and System › Components. The switches, ports and addresses of HTTP, HTTPS, gRPC, SSH and the
cluster port apply while the server runs (class apply), so Changes applies them and does not list them as waiting for a
restart; Conf › Services and ports switches them. So do the switches of the services carried on the web listeners (the
sockets, DAV, git over HTTP, MCP, A2A, the LLM gateway, the webhooks, XMPP over WebSocket, the OTLP receiver): their
routes read them on each request, and the `routes` group's hook ends what one turned off held open. A server opens HTTPS and SSH and nothing else by default, so setting
one up is turning on what it needs, here or by its switch in `runtime/.env`
([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).

## Reloading the conf

A reload merges the conf again from the files, as boot does: `MoquiDefaultConf.xml`, each component's
`MoquiConf.xml` in component order, then the runtime conf on top
([Run-Deploy](../Run-Deploy.md#runtime-directory-and-conf)). It compares the result with the running conf. A
setting that a later component or the runtime conf overrides therefore shows no change.

There are four ways to reload:

- **System › Conf › Changes.** The tab shows every change between the files and the running conf, with its class and
  what applying it would do. **Apply Changes** reloads. Under **Waiting for a Restart**, **Restart Now** restarts the
  server (`restart#Server`) where it can: a dev instance, a user with `DEV_AIDE` or in `ADMIN`, and a server that can
  restart itself (`./moq run`, or `moqui` as a server).
- **SIGHUP.** `systemctl reload moqui` sends it; the unit in `systemd/` has the `ExecReload` line. The report goes to
  the log, on the `moqui.monitor.audit` target. SIGHUP reloads only when stdin is not a terminal. Under `./moq run` in
  a terminal it ends the server, as before.
- **The dev file watcher.** On a dev instance, a saved `MoquiConf.xml` or runtime conf reloads by itself. The report is
  in the reload log. A `component.xml` change still takes a restart.
- **System › Conf › Edit.** Saving a conf file reloads ([Viewing and editing the conf](#viewing-and-editing-the-conf)).
- **The services.** `preview#ConfReload` changes nothing. `reload#Conf` applies. `get#PendingRestart` lists what the
  last reload left waiting. Each needs the `ADMIN` group.

Reloads are applied one at a time, so a save, the file watcher and SIGHUP never replace the running conf at once.

## Viewing and editing the conf

**Settings** (System › Conf, the first tab) shows the merged conf as a tree. The conf is merged again from the files,
as a reload does, with each value's file and line recorded (`moqui_lib::node::with_merge_sources`, which only this
merge turns on). The files are listed in merge order at the top. Each element shows:

- its key, such as `webapp[webroot]`;
- its class chip: live, apply or restart, with the reason as the chip's tooltip;
- the files and lines it came from: the element's own file first, then each file merged into it;
- its attributes. An attribute set by a later file than the element's own shows that file. An attribute whose class
  differs from the element's shows its class. Each shows its environment name (with a copy button), and one an
  environment name set shows which name and from where (`-D`, the environment or `runtime/.env`).
- "not running yet" on a value the files hold that the running conf does not: one waiting for a restart, or one not
  reloaded yet;
- the default conf's comments above the element: two lines, and all of them when clicked.

Secrets are masked as `••••••`: an attribute the conf schema marks secret (`entity-facade@crypt-pass`,
`push/fcm@service-account`) or whose name reads as one (`password`, `api-key`), here and in a reload's report. Search keeps the elements whose name, key or an
attribute matches. The terminal shows the same tree. Viewing needs the `ADMIN` group (`get#ConfView`).

**Edit** changes one conf file at a time. Choose the file, or open it from a source on Settings, which goes to its
line. Reading and saving need the sealed `CONF_EDIT` permission, which `ADMIN_ADV` has, and saving a sign-in in the last five
minutes ([Recent sign-in](../security/Recent-Auth.md)): the page asks and saves what was typed; the terminal's form has the
password for it. The editor is the framework's XML code editor:

- completion comes from `mr-moqui-conf.xsd`;
- the gutter marks each element's class: **L** live (in effect when saved), **A** apply (built again when saved) and
  **R** restart (waits for a restart). Its tooltip names the attributes whose class differs, such as a `webapp`'s
  `http-port`;
- the default conf's comments show above the elements of the file that merge into an element they describe: two
  lines, and all of them when clicked;
- the lint (`check#ConfFile`) marks parse errors, schema warnings and, on its line, each change that would wait for a
  restart.

**Review and save** shows the diff, and every change the reload would make with its class. A change another file
holds that is not running yet is listed too, because the reload applies it with this one. Saving (`save#ConfFile`)
writes the file whole, through a file beside it renamed over it, and logs the user on `moqui.monitor.audit`. It then
reloads: what can be live is in effect at once, and what waits for a restart is named, with a link to Changes and
Restart Now.

A save is refused when:

- the file is the default conf: a framework update replaces it, so override its settings in the runtime conf;
- the server cannot write the file;
- the file changed on disk since it was read: read it again;
- the text does not parse, its root is not `moqui-conf`, or the files do not merge with it.

The services name a file by its place in the merge (`fileIndex`), never by a path. In the terminal, and as a form in
the browser, Edit is `EditTui`: a text editor with Save and reload. In the terminal the text is the `code` component
([TUI](../ui/TUI.md#components)): the problems are marked in its gutter and checked again (`check#ConfFile`) once the
typing stops, and Ctrl+S saves.

## What changes live

Each part of the conf has a class:

| Class | Meaning |
|---|---|
| live | Read on each use: in effect once the conf is replaced |
| apply | Built from the conf: built again after the reload |
| restart | Read once at boot: waits for a restart |

A change that waits for a restart is kept out of the running conf. What the server runs on stays consistent with what
was set up at boot. Every later reload lists the change again until a restart.

An element added or removed whole waits for a restart when anything in it needs one. For example, a new `webapp` with
an `http-port` waits whole.

| Conf | Class |
|---|---|
| `screen-facade`: render modes, `screen` mounts (`subscreens-item`), its settings | apply |
| `webapp`: `root-screen`, `token-route`, servlets, filters, listeners, the request and login actions, `before-shutdown` | apply |
| `webapp`: `web-protection` rules (rate limits, bans, rules); the guard keeps its clients and their connections | apply |
| `webapp`: `web-protection` `connections` and `requests` (listener limits) | restart |
| `webapp`: `error-screen`, `public-site`, `response-header`, `session-config` timeout, absolute-hours and max-per-user, host and CORS attributes | live |
| `webapp`: the listeners' switches, ports and addresses (`http-listen-enabled`, `http-listen-port`, `https-listen-enabled`, `https-listen-port`, `http-bind`, `grpc-listen-enabled`, `grpc-listen-port`, `grpc-listen-bind`); the listener registry starts, stops or binds each again | apply |
| `webapp`: the ports of generated URLs (`http-port`, `https-port`), `https-enabled`, `trusted-proxies`, `client-ip-header`, `transfer-workers`, `after-startup`, session `flush` and `max` | restart |
| the switches of the services carried on the web listeners: `webapp`'s `endpoint` `enabled` (`/notws`, `/termws`, `/agentws`, an endpoint added whole), `dav-server@enabled`, `git-server@http-enabled`, `llm-facade/mcp@server-enabled`, `llm-facade/a2a@enabled`, `llm-facade/gateway@enabled`, `channels@webhooks-enabled`, `xmpp-server@websocket-enabled`; each route reads its switch on each request, and the `routes` hook ends the open sockets and streams of one turned off | apply |
| `telemetry/receiver`: `enabled` and `grpc-enabled`, read on each request, and by the gRPC listener, which opens its port while a service is on | apply |
| `webapp`: an `endpoint`'s `timeout`, read as each socket opens | live |
| `cache-list`: a new `cache` | apply |
| `cache-list`: a changed or removed `cache` | restart |
| `resource-facade`: `template-renderer` | apply |
| `resource-facade`: `resource-reference` | restart |
| `artifact-execution-facade`, `user-facade`, `telemetry/private-path`, `screen-facade/pdf`, `service-file`, `report`, `terminal`, `email-client`, `dav-server`, `git-server` request settings, `dev-aide`, `smtp-server@arc-trusted-sealers`, `edge@smtp-tunnel-host`, `xmpp-server`'s caps (`pep-max-bytes`, `block-max-jids`, `push-max-registrations`, `turn-per-hour`) and the rest of `xmpp-server/upload`, `media-server@cascade-enabled`, `media-server/turn-server`'s `credential-hours` and `external-urls`, `sip-server/limits`' `edge-blocks-per-hour` and `edge-alerts-per-hour` | live |
| `ssh-server`: `enabled`, `port`, `host`, `access`, the session limits, `sftp-max-file`, `git-password-auth`, `git-any-account` and the four sub-service flags; `cluster-member`: `listen`, `https-port`, `bind-address`; `smtp-server` but `arc-trusted-sealers`; `edge`: `ssh-tunnel-port`, `ssh-tunnel-host`, `xmpp-port`, `xmpp-tls-port`, `xmpp-host`; `xmpp-server`: `enabled`, `domain`, `rooms-domain`, `upload-domain`, the ports and hosts, the `s2s-*` settings and `dialback-secret` (a change starts it again), `resume-seconds`, `fast-token-days`, `turn-enabled`, `routed-rate`, `routed-burst`, `scram-decoy-key`, `upload@url`, `upload@max-bytes`; `media-server`: `enabled`, `port`, `host`, `tcp-port`, `public-address` (a change starts it again); `media-server/turn-server`: `enabled`, `port`, `tls-port`, `tls443-host`, `host`, `public-host`, `relay-ports`, `auth-secret` (a change starts a new server), `allowed-peers`, `max-allocations`, `max-kbps` (in place); `sip-server`: `enabled`, the ports and hosts, `tls-ca-file`, `rtp-ports`, `rtp-host`, `public-address`, `domain`, the flood caps of `limits` and the `registrar` (a change starts the engine again) | apply |
| `cluster-member`: `lone-check-seconds` | live |
| `tools`, the rest of `telemetry`, `logging`, `transaction-facade`, `entity-facade`, `database-list`, `search-facade`, the rest of `llm-facade`, `service-facade` pools and `service-type`, `ssh-server`'s other settings (`public-host`, `public-port`, `sftp-root`), the rest of `cluster-member`, the rest of `edge`, `pass-authority`'s `grpc-enabled` and `grpc-insecure`, `dev-reload`, `component-list` | restart |
| a component's own element, which the catalog does not know (basic-comms' `comms` is known; mr-pass's `pass` is not) | live |

Monitor › Settings changes log levels and telemetry rates for a while
([Monitoring](Monitoring.md#changing-settings-for-a-while)).

### Settings from the environment

A reload merges the files again with the environment's names applied, as the boot does, so an attribute an environment
name sets keeps that value. A name added to `runtime/.env` while the server runs is applied by the next reload, in its
attribute's class. A conf that still has a `default-property` or a `${` in an attribute is refused whole, naming each
(see [Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).

## Loading a component

A component placed in a component directory loads at the next start, or without one on a running server when it has no
Rust code. How it comes there decides who loads it and where:

| The component comes by | Loaded without a restart by |
|---|---|
| Dev AIDE › Repositories, **Create component** and **Create site component** | Itself, with **Load it now** (the default); the full Dev AIDE tier is enough ([Dev-AIDE](Dev-AIDE.md#new-components)) |
| Dev AIDE › Repositories, **Get** and **Clone** | **Load** in Found, not loaded, there or on System › Components |
| `./moq component-create`, `./moq component-get`, a git clone, a copy | The same **Load** |
| **Deploy from Git** on System › Components | **Deploy** ([Deploying from git](#deploying-from-git)) |
| An attested deploy, or a deploy over the manager link | The deploy ([The gate](#the-gate), [A deploy over the link](#a-deploy-over-the-link)) |

On a dev instance the file watcher notices a component put in `runtime/components/addon`, `dev` or `test`: once its
files have stayed as they are for a few seconds, the log and Dev AIDE's reload log say that it was found and is not
loaded. It is not loaded by itself, as a load makes tables and loads data.

**Found in a Component Directory** on System › Components lists the components that discovery finds, as boot finds them, and that are not
loaded, and those whose `component.xml` could not be read (a clone still being written), which hide no other. **Preview**
shows what loading one would do:

- Why it cannot be loaded, if it cannot (`refusals`):
  - one of its XML files does not parse, or the conf does not merge with it;
  - an entity change the table check cannot make: a primary key field added, or a field's type changed.
- Why it cannot be loaded before a restart (`restartReasons`), so **At the next start** and **With a restart now** are
  offered and **Now** is not:
  - it has Rust code, which needs `./moq build` and a restart;
  - the loaded components no longer match the directories;
  - the server is in a cluster, whose other members would not have it: put it in place on each and restart each. For a
    component deployed from git this is a refusal, as the others have no copy of it.
- The components it depends on that are found and not loaded (`loadsFirst`). A load loads each of them first, in order,
  with its seed, seed-initial and install data whatever types are chosen, and a record of its own; the first that fails
  ends the load. A component whose dependency is in no component directory is not found. A component deployed from git
  is refused until what it depends on is loaded.
- The conf changes its `MoquiConf.xml` makes, each with its class ([What changes live](#what-changes-live)).
- Its new entities and the ones it extends.
- Its data files by the type they declare. Files that declare no type load with any choice.

**Load** loads it now, in this order:

1. **Entities.** The tables of its new and extended entities are made against the new entity model, before the model
   is swapped in. No request reads a column before it exists. A failed step leaves the model and the components as
   they were.
2. **Registration.** The component is registered, so `component://` locations in it resolve.
3. **Conf.** The conf is merged again and what can be live is applied. A change that needs a restart waits for it.
4. **Files.** Its services, ECA rules, REST APIs, screens, templates and skills go through the reload pipeline, as a
   dev reload does, and the report definitions are read again. A problem in one of its files is reported with the file.
5. **Data.** The data types chosen, by default seed, seed-initial and install. Each file loads in its own transaction;
   one that fails is reported and the rest go on. The entity ECA rules and data feeds run as usual. The search indexes
   of new documents are built after.

A dev instance's artifact index then has all of its files, and Dev AIDE no longer asks for the restart it noted for it.

**At the next start** records the component instead, one with Rust code too. The next start loads it as boot loads every component, then
loads its data. **With a restart now**, shown only where the server can restart for this user (as Restart Now on
System › Conf), records it the same way and restarts the server at once.

**Load Data** on a row of **Loaded** loads the data files of the types named (`seed` by default) of a loaded component
again, each file in its own transaction. A rerun is safe: a record that is there is updated.

`moqui.server.DeployedComponent` keeps each loaded component, with its data types and its state, and
`DeployedComponentHistory` keeps each load. **Remove** leaves a deployed component out at the next start: its directory
moves to `.removed/` beside it. What it loaded stays until the restart, and its tables and data stay after. A working
clone with changes that are not committed, or commits not pushed, is not removed at first: the screen lists the changes
and asks again with **Remove Anyway**, which moves the clone aside with its changes. The access token kept for its fetches
is deleted, so a later deploy from the same repository asks for it again.

The services are `scan#Components`, `preview#ComponentLoad`, `load#Component` (`mode` now, restart or restart-now,
`dataTypes`), `load#ComponentData` (`componentName`, `dataTypes`) and `remove#Component` (`confirmDirty`; out `dirty`
with the changes when it did not remove a working clone). Each needs the `ADMIN` group, and loading data of a type other
than seed, seed-initial and install (demo data, whose accounts and grants are examples) needs `COMPONENT_DEPLOY` as well.
A person is asked for a sign-in in the last five minutes ([Recent sign-in](../security/Recent-Auth.md)) to load, load data,
deploy, update or remove, not to preview, so none of these is done with an API key: a pipeline uses
[an attested deploy](#the-gate). The command line (`moqui load`) and a start have no such checks.
On a production instance demo data also needs `confirmDemoData`: without it these services name the demo accounts and load
nothing ([Run-Deploy](../Run-Deploy.md#data-and-the-first-start)).

Dev AIDE's Repositories page lists the same components in **Found, not loaded** (`get#FoundComponents`), with **Load** or
**At Next Start**, which run `load#Component`, for a user in `ADMIN`. Its Create component and Create site component load
what they make themselves, with `load` of `create#Component` and `create#SiteComponent`: the files are this server's own
template, so the full Dev AIDE tier is enough and no recent sign-in is asked. Under `require-passed-run` they load
nothing, as `load#Component` does not.

## Deploying from git

**Deploy from Git** on System › Components fetches a branch of a git URL and keeps it one of three ways, chosen per
component:

| Storage | Repository | The files the server loads |
|---|---|---|
| Database (the default) | a `db` GitRepository, `component-<name>`, that imports the branch | written to `runtime/components/addon/<name>` |
| Bare repository on disk | a `remote` GitRepository mirror in `runtime/git/component-<name>` | written to `runtime/components/addon/<name>` |
| Working clone | a normal clone made by the `git` command, which must be installed | the clone, in a component directory (`component` unless named) |

A developer can edit and commit in a working clone. The written files of the other two are output: an update replaces
them.

**Fetch and Preview** fetches the branch and writes its files to a directory of their own beside where they go
(`.staging-<name>-<random>`, which the component's row names), where discovery does not see them. A deploy puts in place the
files of the commit it checked. A preview, a deploy, an update, a removal and a discard of one component run one at a
time across the cluster: one that finds another under way waits ten seconds and is then refused, and so is an update when
the component is at another commit than the one it was compared with. Directories that a fetch left are deleted at the
start once they are a day old. A fetch by the `git` command (the clone storage) ends when an https server says nothing for
15 minutes, or when an ssh connection is gone for two. It shows the same preview a load shows. A staged component then has
three actions:

- **Deploy** moves the files into place and loads the component, as Load does.
- **At Next Start** moves them into place for the next start.
- **Deploy and Restart**, where the server can restart for this user, moves them into place for the next start and
  restarts the server.
- **Discard** drops them.

If the load fails, the files go back to where they were staged.

A component deployed from git has two more actions:

- **Check for Update** fetches the branch again and lists the files that changed between the deployed commit and the
  head.
- **Update** puts the new files in place and keeps the old ones in `.previous/`. A working clone is fast-forwarded
  instead, and is refused when it has changes of its own or has diverged from the branch. The update then:
  1. relinks the entities when an entity file changed;
  2. applies the conf when its `MoquiConf.xml` changed;
  3. reloads the changed files;
  4. loads the changed data files (`seed` unless other types are named).
- **Update and Restart**, where the server can restart for this user, updates and then restarts the server, for the
  changes that wait for a restart.

Deploying runs the component's code and loads its data, which may include security data. So it needs:

- the sealed `COMPONENT_DEPLOY` permission, seeded on `ADMIN_ADV`, which only a holder can grant;
- on a production instance, also `moqui_conf__component_deploy__enabled=true`. Without it, deploy is refused with no detail.

The URL must be `https://` or `ssh://` (or `user@host:path`). A local path and `file://` are refused. On a production
instance, a host at a loopback, private or link-local address is refused too. Sim mode and the remote call fence stop
a fetch, as they stop every fetch. The access token is kept encrypted on the GitRepository and the
`DeployedComponent` row. A working clone sends the token as an HTTP header and never writes it into the clone's conf.

On a production instance the server looks up the name of an `ssh://` host itself and connects to the address it checked, so an
alias of `~/.ssh/config`, or a name that only a jump host knows, is refused with that reason: give the host's own name or
address. The host key is looked up under the name in the `known_hosts` of the server's user (`[host]:port` when the port is
not 22). The operator's own `ssh` command for git (`GIT_SSH_COMMAND`, `core.sshCommand` or `GIT_SSH`), one with a deploy
key for example, is kept and gets `-o` options at its end, so it must take OpenSSH's. A `url.<base>.insteadOf` rule of the
machine's git configuration does not send a fetch elsewhere. The remotes of [git repositories](../interfaces/Git-Hosting.md)
are fetched the same way.

A working clone follows a redirect of the URL, as a renamed repository has, but each address on the way is checked as the
first is, and the token is not sent to another host: give the new URL when the repository moved to one. The other two
storages follow none, and their error says where the URL redirects to, to store that one. Files kept in Git LFS stay as their pointers in every storage.

The services are `preview#ComponentDeploy` (`url`, `branch`, `storage`, `directory`, `username`, `accessToken`),
`deploy#Component` (`mode` now, restart or restart-now), `discard#ComponentDeploy`, `preview#ComponentUpdate` and
`update#Component` (`mode` now or restart-now), and for a source server's deployment `deploy#AttestedComponent`
(`attestation`, `signature`; out `componentName`, `commitId`, `deployStatus`, `deploymentId`, `report`),
below.

### Refusals and faults

The load and deploy services record what stopped them by its kind
([The status of an answer with errors](../logic/Services.md#the-status-of-an-answer-with-errors)), as the git services
do ([Git-Hosting, Error codes](../interfaces/Git-Hosting.md#error-codes)). The error is made with its kind where it is
decided (`deploy::refused`), and a report that failed keeps the kind of what failed it (`LoadReport::failure`, not in
its JSON).

- **A refusal, a 400 a client does not retry.** `BadRequest`: a URL that is not deployed from, a name no deploy takes,
  a directory that is not a component directory, an attestation that is not accepted, is too old, is addressed to
  another server or is not one. `NotFound`: a component that is not found, not loaded, not staged or not deployed from
  git. `Conflict`: a component loaded or deployed already, a directory that exists, the gate and
  `component-deploy@enabled`, sim mode, a clone asked to move other than by a fast-forward, an
  attestation no newer than the last one or of another repository, branch or commit, and a refusal of the preview.
  `NotFound` too: a repository or branch the git remote does not have. `Unprocessable`: a branch that holds no
  component, and a build with no git.
- **An authorization refusal, a 403.** `Unauthorized`: a user without the `COMPONENT_DEPLOY` permission, and a git
  remote that asks for a token none was given for, or refuses the one given.
- **A fault, a 500 a client may try again.** A file or directory that could not be moved or written, a database error,
  the `git` command failing or missing, entities or a conf that could not be applied, a `DeployedComponent` row
  that names a directory not the component's own, and a fetch that failed otherwise (a connection, a broken pack).

An error another crate made keeps its kind (`deploy::caught`): a fetch's is `moqui-git`'s, which reads it from gix's
error. The texts are as before, and so are a preview's `refusals` and a report's `problems`.

## The gate

A server can be kept to commits that passed a pipeline on the server that hosts their repository (a source server's
deployment, [Pipelines](../interfaces/Pipelines.md#deployments)). In its conf:

```xml
<component-deploy require-passed-run="true" attestation-secret=""
        max-age-seconds="300" public-urls="https://demo.example.com">
    <allow component="site" repository-url="https://git.example.com/git/site.git" branch="main"/>
</component-deploy>
```

and a secret of at least 32 characters (`openssl rand -hex 32`),
`moqui_conf__component_deploy__attestation_secret=...`, in the server's environment (`/etc/moqui/environment` of the
package) or kept by `moqui operator secret put`. A server whose seal is not `dev` ignores a secret in `runtime/.env`. Give the same secret to the source server as its environment's
token, an item of the environment's operational vault (`GitCiEnvironment:<environmentId>:targetToken`, an API key whose
`secret` field holds it; [Pipelines](../interfaces/Pipelines.md#deployments)), with this server's base URL (one of
`public-urls`) as the environment's `targetUrl`. A server the source manages needs none of this: it is deployed to over
the manager link ([A deploy over the link](#a-deploy-over-the-link)).

- **Read once at start.** The whole element, its secret and its `allow` entries are read when the server starts; a
  conf reload or a live override (Monitor › Settings) changes none of it until the next start, and the conf reload
  says it waits for a restart. Changing the secret is a restart.
- **`allow`** (several): the components an attested deploy may bring, each from one repository URL (as the source
  sends it: its environment's `cloneUrl`, else the repository's public clone URL; compared without the case of the
  scheme and host or a trailing slash) and one branch. An attestation of any other component, URL or branch is
  refused, and with no entry none is taken. A component deployed from git already is updated only from its own row's
  URL and branch too.
- **`public-urls`**: this server's public base URLs, separated by spaces or commas. An attestation names the URL the
  source posted to (`audience`), which must be one of them, so an attestation for one target is not taken by another
  that shares the secret. Empty: the webroot webapp's URL when `webapp-list/webapp[webroot]@http-host` is set; with neither, every
  attestation is refused.
- **Attested deploys.** `deploy#AttestedComponent` (REST `POST /rest/s1/moqui/components/deploy`, no session) takes
  `attestation`, a JSON text that names the target it is for, a repository URL, a branch, a commit, a component, the
  pipeline and run that passed, the environment, the source's deployment, the data types to load and when it was
  signed, and `signature`, its HMAC-SHA256 under the secret (the format is in
  [Pipelines](../interfaces/Pipelines.md#deployments)). It verifies the signature over the text as sent; a signature
  that does not verify, and any attestation on a server with no secret, gets one answer ("the attestation is not
  accepted", so a caller does not learn whether a secret is set) and counts as a failed sign-in for web protection.
  Then that the text is no older than `max-age-seconds` (and not ahead of the clock), that it is addressed to this
  server, and that an `allow` entry names its component, URL and branch. Then, holding the component's lock across
  the cluster (a `NamedLock` in the `GitLease` scope with key `component-deploy:<name>`), it claims the attestation: one conditional update of the
  component's `DeployedComponentAttestation`, which holds only when the component took no attestation issued at or
  after it, so none is replayed and none rolls back to an older attested commit. The record is apart from the
  `DeployedComponent` row, so a discarded or removed component keeps it. Then it fetches the branch from the URL,
  with the database storage, and deploys the component while the branch's head is still that commit; a component
  deployed from that URL and branch already is updated to it (up to date when it is there). With `fetchToken` (the
  source's token for this deploy, sent beside the attestation and not signed with it; plans/Dogfood.md DG13) the
  branch is fetched with it, a first deploy's and an update's alike (an update into a scratch repository it imports
  from), and the token is stored nowhere: not on the GitRepository and not on the `DeployedComponent` row. The source
  gives the branch at the attested commit with it, so a private repository deploys, and so does a tag's or an older
  commit, which arrives as the branch's head. The data types are the
  attestation's (the environment's `dataTypes`, signed; empty for the defaults Deploy and Update use); no request
  parameter widens them. The attestation is the authority: no user signs in, the attestation stands for
  `COMPONENT_DEPLOY` for that component at that commit only, and on a production instance
  `moqui_conf__component_deploy__enabled=true` is still needed. Each is audited (`moqui.monitor.audit`, with the source's
  deployment, environment, pipeline and run) and kept in `DeployedComponentHistory`; the record names the commit put
  in place (`deployedCommitId`).
- **`require-passed-run="true"`.** `deploy#Component` and `update#Component` refuse to put a commit in place unless the
  request is an attested one for that component and commit, so **Deploy**, **Update** and their restart forms on
  System › Components are refused, whoever asks; `load#Component` (a directory, which has no commit) is refused too.
  Fetch and preview still work. A start writes a component kept in the database only at the commit an attested deploy
  put in place (never an empty commit, the repository's head; a component deployed before the gate was on is deployed
  again through its environment), and another cluster member applies a deploy or update only at the commit the
  component's last attestation names.

What it does not cover: whoever edits the conf (`CONF_EDIT`) or the runtime's files turns it off or puts a component in
a component directory for the next start; whoever writes the database (Tools' SQL with Allow Changes, Data Load, an
entity editor) can change the rows a start reads; it keeps the server's own deploy services to attested commits, not
its file system or database. See [Attack-Surface](../security/Attack-Surface-Tools.md#component-deploy-and-conf-reload).

## A deploy over the link

A managed instance (plans/archive/Vault-Instances.md §4.6, M3; [Run-Deploy](../Run-Deploy.md)) is deployed to by its manager
over the manager link, not by an attestation posted to its REST:

- **No attestation secret.** The manager sends the link's `deploy-component` command with the commit (the repository
  URL, branch, commit, component and data types, in the attestation's JSON shape) and no signature. The link's pinned
  keys name the caller, so the instance needs no `attestation-secret`, no `allow` entry and no `public-urls`; the
  manager checked the passed run itself. The manager sends it from Rust only, once a deploy passed its gate, lease and
  approval: `call#InstanceCommand` takes a `deploy-component` only signed (an attested one). The instance runs it as
  the link's one identity, not as a service: no request reaches it. On a production instance it needs no `component-deploy@enabled` either, since the link stands for both
  the permission and the switch. Everything else is as for an attested deploy: the component's lock across the cluster,
  the claim (newer than the last the component took), the database storage, the data types, the audit and the record a
  start writes from under `require-passed-run`.
- **To a commit, not only the head, for a rollback only.** A deploy marked a rollback (`"rollback": true`) names the
  commit an instance action recorded before a deploy: a component kept in the database (or a bare repository) is
  updated to that commit, which may be older than its branch's head; one kept as a working clone moves only by a
  fast-forward to its branch's head, and refuses. Any other deploy goes to the branch's head only, as an attested one.
- **The manager's side.** The deploy step is `org.moqui.dev.InstanceServices` (crates/moqui-instance `deploy.rs`): a
  `GitDeployment` of an environment that names the `InstanceEnvironment`, or a deploy by hand on System › Instances (an
  instance's or an environment's Deploy; Roll back on a done deploy action).
  - **The gate** is tied to what is deployed: a component of a repository a CI environment linked to this
    `InstanceEnvironment` deploys (`repositoryId`, required), from that CI environment's `cloneUrl`, at a commit its
    pipeline passed; an image at the source repository and revision its `InstanceImage` records (`sourceRepositoryId`,
    `sourceRevision`, written by the pipeline that built it), never a commit a caller names. A major version of
    Postgres, MySQL or OpenSearch is refused: that upgrade is the kind's own procedure. An image is deployed by its
    name and tag as the row and the action show them, with no digest compared: what the registry has under that tag when
    the host pulls it is what runs. A new `imageName` on the row empties the two, as they were of the old one. An `imageName` with a digest (`name@sha256:...`) names the bytes.
  - **Approval.** What it opens of the vault (a host's client key, a registry login, a replaced container's secret
    files, a database's admin login for its backup) is leased, and approving the deploy is opening that lease, unless
    the environment has machine access; a deploy's lease is never approved by its requester. With an approver group,
    a deploy by hand that opens nothing waits for another member's `approve#InstanceDeploy` (Approve on the action),
    unless the environment is `singlePersonDeploy`. The action says what each instance becomes, and only that runs: when
    an image's row or the environment's instances were changed since, the deploy fails and is asked for again. The
    caller is checked (INSTANCE_ADMIN and the group) before any authorization is turned off.
  - **The roll.** A change that touches a database backs it up first (the database kind's `backup#DatabaseInstance`,
    into the server's `-backups` volume, as `file.partial` renamed once whole, at most `manage@backup-wait-seconds`).
    Then one instance at a time: a cluster member is drained over the link, waited for until it reports itself drained
    and `manage@drain-wait-seconds` more for its requests, changed, waited for until it reports healthy and unsealed
    (`manage@deploy-wait-seconds`), and undrained; a single instance is changed in place, and behind a terminate host
    the edge node's offline page covers the gap. A new image is a new container under the instance's name with the
    same volumes, settings and secret files, the old one stopped and set aside under another name until the new one is
    up: when the new one is not made, does not start or does not come up, it goes and the old one takes its name back
    and starts. The lease is open only around the steps that read from it (the replacement, its pull and checks, the
    backup). Each change is an `InstanceAction` with the image digest and image row, component commits and schema hash
    before and after, its lease and its deployment, and posts its annotation to Monitor (service, instance, version,
    revision).
- **Rollback** goes back to the image digest and component commits an action recorded before it (pulling the digest
  with the registry login of the image it was, when the host no longer has it), and is refused when the instance's
  schema hash, read from its link now and recorded then, is not the same, or was not known (an mr-moqui instance
  reports it over its link, and the manager keeps it at each link and status): a schema change is not rolled back
  (restore the backup the deploy made instead). The instance action `rollback` (`IatRollback`) is the rollback of the
  instance's last deploy, and waits for another member as any deploy by hand does; Monitor's recovery runs it on its
  approved decision, or alone where the environment allows automatic recovery. A rollout paused in Monitor (the environment's `rolloutPausedDate`) stops a
  roll before its next instance; a new container reports its image's version (`telemetry@service-version`) for
  Monitor's Releases.

## Clusters and containers

A component deployed with the **database** storage reaches every member of a cluster. Its repository is in the shared
database. Deploy and Update publish on the `component-deploy` cluster topic, and each other member then works from the
shared repository:

- it writes the commit's files to its own `runtime/components/addon`;
- it loads the component, or applies the update, as the deploying member did;
- it does not load the data, which is in the shared database already.

A member started later finds the component the same way. So does a new container whose filesystem is fresh. At start,
a component kept in the database whose directory is missing is written out from its repository at the deployed
commit, and the factory starts again once to load it. A component removed on another member has its files here moved
aside the same way.

These are refused while the server has live cluster members, because the other members would not have the files:

- the bare and working-clone storages;
- a load from a local directory.

Restart each member instead, with the component in place on each.

Removing a component live is not supported: **Remove** takes effect at the next start.
