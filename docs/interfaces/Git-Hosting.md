# Git hosting

MR Moqui hosts the `moqui.resource.GitRepository` repositories of [Revision-Management](../data/Revision-Management.md) for the
git command line and any git client: clone, fetch and push over HTTPS (smart HTTP) and over the built-in SSH server,
shallow clones for CI, branches and tags, and Git LFS. A push or a mirror fetch runs **gitECA rules**, the git
counterpart of email ECA rules, and Mantle uses them to tie commits, branches and tags to projects and tasks. gitoxide
has no server side; the protocol is ours (`crates/moqui-git/src/server/`) over gitoxide's objects and
packs. The CI engine that runs a repository's pipelines for its pushes and merge requests is in
[Pipelines](Pipelines.md).

## Clone URLs

| | URL |
|---|---|
| HTTPS | `https://<host>/git/<path>.git` (`.git` is optional) |
| HTTPS, on a public-site host | `https://<host>/<path>` or `https://<host>/<path>.git`: the page's URL |
| SSH, while the SSH server is on (`ssh-server@enabled`) | `ssh://<username>@<host>:<ssh-server@port>/<path>.git`, or `<username>@<host>:<path>.git` on port 22 |

`<path>` is the repository's `repositoryPath` (`moqui/mr-moqui`), or its `repositoryId`, which always works too and is
the only address of a repository with no path. `org.moqui.git.GitServices.get#GitCloneUrls` gives the HTTPS and SSH
URLs with the path (and the path itself, `repositoryPath`), from `git-server@public-url` (else the webapp host and port
properties), and `ssh-server@public-host` and `ssh-server@public-port` (else, on a node paired with an edge node, the host and port
of the edge node's SSH tunnel to it; else the webapp host and `ssh-server@port`). The SSH username is the Moqui username.
Behind a front or edge node: [Behind a front or edge node, and in a pool](#behind-a-front-or-edge-node-and-in-a-pool).

### Repository paths

`repositoryId` stays the key of every row that names a repository; the path is what URLs carry, so a rename or a move
changes one field.

- **A path** is one to eight segments of letters, digits, `.`, `_` and `-`, at most 255 characters. No segment starts
  with `.` or `-` (so never `.` or `..`, and never the `-` that comes before a section in a page's URL) or ends in
  `.git` or `.lock`. A request whose path is not one names no repository, and is answered as one that is not there.
- **Case.** Paths that differ only in case are one path. `repositoryPath` is kept as it was written, for URLs and
  pages; `repositoryPathKey`, the path in lower case, is what is unique and what a request is looked up by, so
  `git clone https://host/moqui/PopCommerce` finds `moqui/popcommerce`, and no repository can take `Moqui/mr-moqui`
  beside `moqui/mr-moqui`. Ids are exact.
- **`set#GitRepositoryPath(repositoryId, repositoryPath)`** sets it, or clears it with an empty path, and is the only
  writer of the two fields (the Git Repositories tools screen does not write them; a data file that sets
  `repositoryPath` sets `repositoryPathKey`, its lower case, too). It needs the update right. Refused: a path that is
  not one, another repository's path in any case, and a path of one segment other than the repository's own id.
  `find#GitRepositories` gives each `repositoryPath` and searches it; webhook payloads carry it as `full_name` (its
  last segment as `name`) and in `clone_url`.
- **One segment is an id's.** A request of one segment is first the repository with exactly that id. As no repository
  has a one-segment path other than its own id, no path can stand in front of an id, of a repository there now or
  made later (a drive's `DRIVE_<driveId>`, say). An application's paths have two or more segments.
- **Looking a path up**, over HTTP, SSH and LFS alike: for one segment, the repository with exactly that id; else the
  repository whose `repositoryPathKey` is the path in lower case; else the repository that had that path before
  (`moqui.resource.GitRepositoryPathRedirect`, by `oldPathKey`). Each is one indexed read per request, with no cache,
  so a rename shows on every node at once.
- **After a rename** the old path still reaches the repository: `set#GitRepositoryPath` keeps it as a redirect row
  (`oldPathKey`, `oldPath`, `repositoryId`, `createdDate`). The server answers a request at an old path with the
  repository itself, not an HTTP redirect: git follows a redirect only on its first request, and SSH has none. The
  repository's own rights decide, so an old path of a repository the caller may not view answers as a path that names
  nothing. **A redirect ends when another repository takes the old path**: the path is that repository's from then
  on, and clones that still use it reach the new repository. Rows are not removed by time.
- **No namespaces here.** The framework knows paths, not groups or owners: any user with the update right on a
  repository may give it any free path, under any first segment, and a path is free the moment its repository leaves
  it. Who may rename or move a repository, which first segments an account may use, and whether or when a path that
  was left may be taken again are the application's rules (Mantle's and Smithy's), checked before it calls the
  service.
- **A request under `/git/`** is split at the first `.git/`; without `.git`, before `/info/refs`, `/git-upload-pack`,
  `/git-receive-pack` or `/info/lfs/`.
- **At a page's URL.** On a host of a `<public-site>` route (mr-pass's sites), a request is git's, and is served as
  the same request under `/git/`, when its path is `<path>/info/refs` with `?service=git-upload-pack` or
  `git-receive-pack` (a GET), `<path>/git-upload-pack` or `<path>/git-receive-pack` (a POST), or has
  `<path>.git/info/lfs/` (git-lfs adds the `.git`), where `<path>` is a path as above (with or without `.git`) whose
  first segment is not `git` or another framework route (`apps`, `rest`, `Login` and the rest). So
  `git clone https://moqui.org/moqui/mr-moqui` works, and every other request of the host is the site's page. A
  repository that is not there is answered as under `/git/` (401 or 404), not with the site's page. On any other
  host these paths are not git. A page request pays three suffix tests for this. Web protection checks such a request
  by the path it came with, and its path rules again by the `/git/...` path it is served at, so a rule that denies
  `/git/**` stops it too.
- **Ids that git URLs no longer reach.** An id is reached by its own name only when it is a path of one segment. A
  repository whose id has another character (a space, `+`, `@`, `:`, a letter outside ASCII), starts with `-` or
  `.`, or ends in `.git` or `.lock` is not reached by a git URL any more (before, any id without a `/` that did not
  start with `.` was). Give it a path of two or more segments; the `get#Git*` services and `git://` locations still
  take its id.

The kinds of repository behave as they do for `git://` locations:

- **`local`**: a bare repository on disk, the one for code. Clones reuse the deltas of its packs.
- **`db`**: objects in `GitObject` rows, kept with the database backup, compressed and as deltas of each other as a
  pack holds them; a clone copies them into its pack as they are ([Storage](#storage-of-db-repositories)). Large files
  are best kept in [Git LFS](#large-files-git-lfs).
- **`remote`**: a read-only mirror; it can be cloned and fetched, a push is refused. A fetch of the mirror takes every
  branch and tag, or those its `fetchRefPattern` names, and drops the ones the remote dropped. Its default branch is the
  remote's until its row names another. It follows no redirect: the error says where the `remoteUrl`
  redirects to, to store that one. An ssh remote is read as a component's is
  ([Component-Deploy](../tools/Component-Deploy.md#deploying-from-git)). With a `fetchDepth` it keeps only the last commits
  of each branch and tag ([Mirrors with a depth](#mirrors-with-a-depth)). Lists of them are kept as
  [mirror sets](#mirror-sets).

A repository is created on the Git Repositories tools screen (System, Resources), by
`mantle.work.GitServices.create#ProjectRepository` from a project's Repositories tab, or as a `GitRepository` row.
A project's members get rights in the repositories linked to it, so an existing repository is linked to a project
(`add#ProjectRepository`) by a person who manages the project and may also change the repository's settings (its delete
right), or who administers repositories (`GIT_REPOSITORY_ADMIN`).
An empty repository can be cloned; the first push to one whose row names no branch makes `main` (or `master`, or the
first branch pushed) its default branch.

## Logging in

- **HTTPS**: HTTP Basic with the username and the password, or an **access token** or an **app password** (docs/interfaces/Sync.md)
  as the password, which accounts with a second factor need (the password alone cannot complete a login there). `Authorization: Bearer <token>` and
  an `api_key` header work too. Credentials are taken only over HTTPS (the HTTPS listener, `webapp-list/webapp[webroot]@https-listen-enabled`, or
  `X-Forwarded-Proto: https` behind the proxy that `webapp-list/webapp[webroot]@client-ip-header` names), from a client on this machine
  (behind that proxy, the client it names, never the proxy's own loopback address), or with `git-server`
  `allow-http="true"`. A request with no credentials is served what anyone may view ([Access](#access)) and gets 401 for
  everything else, so git asks for them; over a transport that takes no credentials it gets 403 "use HTTPS" instead,
  with no challenge, so git does not send them in clear.
- **SSH**: a key (`moqui.security.UserSshKey`, matched by its SHA-256 fingerprint) or the password. The user needs the
  `SSH_GIT` permission (granted to ADMIN; grant it to the groups of developers). A user whose only SSH permission is
  `SSH_GIT` logs in by key unless `ssh-server` `git-password-auth="true"`. `git -c protocol.version=2` sends `GIT_PROTOCOL`,
  which the server reads from the channel's `env`.
- **SSH for any account**: with `ssh-server` `git-any-account="true"` (off by default) an account that logs in by key
  uses git over SSH without `SSH_GIT`: a public site's accounts, which are in no group and so can hold no
  permission. Nothing else changes: each repository's own check ([Access](#access)) decides what the account
  clones and pushes, so one it may not view is "not found"; a password login still needs `SSH_GIT` and
  `git-password-auth`; the shell still needs `SSH_SHELL` and the SFTP root `SSH_SFTP`. (SFTP to the drives an
  account may open is `dav-server` `sftp-drives`, on by default and apart from this.) An account adds its key with
  `create#UserSshKey`, so "who may add a key" is who may sign in.
- **SSH sessions.** At most `ssh-server` `max-sessions` (8) connections are logged in at once; of those one user
  logged in by key or password holds at most `max-sessions-per-user` (4) and one address (an IPv6 /64)
  `max-sessions-per-source` (4), so one account, or one host, cannot hold them all; 0 is no share. Connections let
  in for the login dialog with no user hold at most `max-dialog-sessions` (4), 2 of them from one address. A git command
  holds its connection only while it runs. A server that takes git over SSH from the public raises `max-sessions`
  to what it should serve at once (hundreds), keeps `max-sessions-per-user` small, and raises
  `max-sessions-per-source` where many users come from one address (an office, a CI provider); the git pool
  (`git-server` `max-concurrent`) still bounds the work done at once.

- **An installed app** (a dev instance's Dev AIDE connecting to its group server,
  [Dev-AIDE](../tools/Dev-AIDE.md#group-servers); the desktop and mobile apps) gets a login key without a pasted token:
  it opens `/sso/appLogin` in the browser with a PKCE challenge, a state and its redirect URI; the browser signs in (at
  an identity provider, or with no `authFlowId` at this server's own login; a browser signed in already stays signed in
  and enters the account's password, and its second factor, again on the confirmation, or, with no password here, signs
  out and in again from it); the user confirms (the form answers only the sign-in it was shown for, not one another
  start put in its place), on a page that names the port the code goes to and says the app's name is the app's own word;
  the code goes to the redirect URI and the app takes it at `/sso/appToken` with its verifier for the key
  (`service/sso_app.rs`). The pages are never shown in a frame (`frame-ancestors 'none'`, `X-Frame-Options: DENY`). A
  redirect URI is one of `webapp-list/webapp[webroot]@app-redirect-uris` exactly, or any loopback one by its IP literal
  (RFC 8252 §7.3, §8.3: `http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...`, any port; not `localhost`) unless
  `webapp-list/webapp[webroot]@app-loopback-redirect` is false. It is on by default: any program on the user's computer
  may listen on a loopback port, which is why the confirmation names the port and the code is good only with the app's
  PKCE verifier; a server whose users never connect an installed app may turn it off. A shared dev server that is not on
  loopback is listed in `webapp-list/webapp[webroot]@app-redirect-uris`, or its users paste a token.
- **A key for one service.** `create#UserScopedKey` makes a key of the current user that opens one service alone
  (`UserLoginKey.scope`): `gateway`, the LLM gateway; `git`, git over HTTP and the REST resources that declare
  `key-scope="git"` (the `git` resource and the `hosting` reads: `offer`, `repository`, `mergeRequests`, `agreement`);
  `tasks`, the REST resources that declare `key-scope="tasks"` (Mantle's `my/tasks` and a repository's `issues`: the
  user's tasks read, a repository's issues read and filed, since a scope is a resource's, every method of it). Every
  other login (the web, any other REST resource, a socket) refuses it, and it is in the user's device list. A REST
  resource names the scopes it takes (`key-scope`, for it and the resources below it; `mr-rest-api.xsd`), so an
  application declares its own routes. A client that is let go ends what it held with `revoke#UserHeldKey` (the key
  itself, the user's own only); a request a scoped key signed in ends that key alone. A key made on a device
  (`UserLoginKey.madeByLoginKey`) goes on when the device signs out, as it may be another machine's; signing the device
  out in the device list names it. The REST has both as
  `hosting/gatewayKey` (made only with the account's key) and `hosting/keyRevoke` (POST; it takes every scope). The Dev
  AIDE's Connect keeps a `git`, a `tasks` and a `gateway` key, never the account's but for a Smithy server's installed
  app key ([Dev-AIDE](../tools/Dev-AIDE.md#group-servers); plans/archive/design-dev-aide.md question 18).

An account page adds and removes SSH keys and creates and revokes access tokens through
`org.moqui.impl.UserServices` (My Account, Git Access of mr-marble; BOSS's Git Access): `create#UserSshKey`,
`delete#UserSshKey`, `create#UserAccessToken` (a `UserLoginKey` with a description and `scope` `git`: git over HTTP and the
[REST](#rest) under `git/` and `hosting/` take it, every other login refuses it; good for 90 days or `expireDays`, at most
366; the token is shown once) and `revoke#UserAccessToken`, and lists them with `find#UserSshKeys` (each `sshKeyId`, `description`, `keyType`,
`fingerprint`, `fromDate`, `thruDate`; when a key was last used is not kept) and `find#UserAccessTokens` (each
`tokenId`, `description`, `fromDate`, `thruDate`). Both list the current user's rows only, the ones in date unless
`includeEnded`, and never a public key, a token or a token's stored hash: `tokenId` is a digest of that hash, which
`revoke#UserAccessToken` takes.

## Access

Each repository is an artifact of type `AT_GIT_REPOSITORY`, named by its `repositoryId`, in the usual ArtifactGroup
and ArtifactAuthz rows:

| Action | Allows |
|---|---|
| `AUTHZA_VIEW` | clone, fetch, the `get#Git*` and `find#Git*` services, trial merges, reviews of merge requests, a push to `refs/for/<branch>` and a proposal of `commit#GitFiles` ([Push to review](#push-to-review)) |
| `AUTHZA_CREATE` | push a new branch or tag, `create#GitRef` |
| `AUTHZA_UPDATE` | push a fast-forward, `commit#GitFiles` to a branch, `merge#GitRefs`, `merge#MergeRequest`, a merge request from a branch of the repository into another repository of its fork network, the whole push log and commits by id that no ref reaches ([Reachability](#reachability)) |
| `AUTHZA_DELETE` | force a push (a branch that does not fast-forward, a moved tag), delete a branch or tag, the repository's settings, branch rules and webhooks, archive, `set#MergeRequestHidden`, `detach#MergeRequestSource` |

Posting a commit status needs any of create, update or delete (a push right); a context a hosting application
reserves (`git-server` `reserved-status-contexts`, none by default) is posted with authorization disabled only
([Commit statuses](#commit-statuses)).

The seed data has the `GitRepositories` group (every repository, `.*`) with ALWAYS ALL for ADMIN. Mantle adds an
ALLOW ALL for ALL_USERS on it whose `authzServiceName` is `mantle.work.GitServices.check#GitRepositoryAuthz`, by the
user's party's current roles on the projects a repository is linked to: an internal member may view, create and update;
a lead (`ProjectManager`, `Manager`, `ProgrammerLead`, `SysArchitect`) also deletes; a client contact (`Customer`,
`CustomerBillTo`, `ClientManager`, `ClientBilling`) only views, and only when the project shares its repositories
(`WorkEffortSetting` `WstShareRepositories` Y). A user who may not view a repository gets 404 as if it were not there;
one who may view and not push is answered, and each ref they push is refused (`permission denied`) but
`refs/for/<branch>` ([Push to review](#push-to-review)); with `git-server` `review-push="false"`, and for a drive's
viewer, such a push gets 403 as before.

A repository's rights are its own records' (`crate::user::authorize_own`): an inheritable authorization of the screen or
service that asks (an app root's ALLOW for its users) is not taken, so the code screens and services grant no more than
a clone does. The server
refuses to serve at all when `<artifact-execution type="AT_GIT_REPOSITORY" authz-enabled="true"/>` is not in the conf,
as every check would pass then. Reading and writing `git://` locations is not checked against this type.

### No credentials

An HTTP request with no credentials (no `Authorization`, `api_key` or `login_key` header) is not refused before the
repository is looked at: it is checked as no user, against the same records.

- **What is asked.** With no user the only group is `ALL_USERS`, so only its `ArtifactAuthz` records apply. One with an
  `authzServiceName` has its service called as for a user, with `userId` empty, `authzActionEnumId`,
  `artifactTypeEnumId` (`AT_GIT_REPOSITORY`) and `artifactName` (the `repositoryId`); the `authzTypeEnumId` it answers
  takes the place of the record's (`AUTHZT_ALLOW` to grant, `AUTHZT_NONE` to say nothing, `AUTHZT_DENY`). The service
  runs with authorization off and no user, so it needs no `authenticate` attribute. This is how an application makes a
  repository public: Mantle's `check#GitRepositoryAuthz`, on the ALLOW ALL record for `ALL_USERS` above, answers
  `AUTHZT_ALLOW` for `AUTHZA_VIEW` on a public repository whoever asks. The framework's own data grants `ALL_USERS`
  nothing, so without such a record no request without credentials views anything. A drive's rule is by member, so it
  gives no user nothing.
- **What is served.** A repository the request may view: `info/refs` and `git-upload-pack` (clone, fetch), and LFS
  downloads (the batch answers actions with no token; each download is checked the same way).
- **What is not.** Everything else is `401` with `WWW-Authenticate: Basic` (LFS: `LFS-Authenticate` too), so git asks
  for a login and sends the request again: a repository the request may not view, a path that names none or is not a
  path, and every write and every answer that names users, even on a public repository: `git-receive-pack`, an LFS
  upload, verify, and every locks request (listing them too). The server refuses a push with no user itself, before
  any record is asked, so a record that lets everyone do everything still lets nobody push without a login. The answer
  is the same for a repository that is there and one that is not, status, headers and body alike, so it says nothing
  of what exists. With credentials the answers are as before: 404 for a repository the user may not view, 403 for a
  push the user may not make.
- **Not a failure.** A 401 for no credentials is not an `auth-failure` event (git sends every first request without
  credentials), and records no `ArtifactAuthzFailure`. Credentials that are wrong are both, as before.
- **A header that is not credentials** is not "no credentials". An `Authorization` header that is neither Bearer nor
  Basic that decodes to `user:password` (another scheme, an empty one), an empty `api_key`, and an LFS token that is
  not good are answered 401 and count as an `auth-failure`, on a public repository too. The anonymous rate limit below
  goes by the headers alone, so a made-up header buys nothing: it reads nothing and counts toward the ban. Such a
  header, and any credentials over plain HTTP (403), are answered by the host before the request takes a worker of
  the git pool (`moqui_git::server::early_refusal`), so they keep no signed-in clone or runner call waiting.
- **Caps, by client.** With web protection's per-client parts on ([Run and Deploy](../Run-Deploy.md#behind-a-proxy-or-load-balancer)),
  the `git-anonymous` rate limit counts each client's git requests that carry no credentials: 120 a minute sustained,
  240 at once (a clone is three or more requests), under `/git/` and at a page's URL; past it the answer is 429 with
  `Retry-After`. It is a `<rate-limit>` with `anonymous="true"`, which counts only requests with no `Authorization`,
  `api_key` or `login_key` header; the headers are not checked there, and a session cookie is not looked at (git has
  none). A component changes it by its name (`<rate-limit name="git-anonymous" requests="..."/>`, or
  `enabled="false"`). A signed-in client is not counted by it.
- **Caps, in all.** Requests with no credentials run at most `git-server` `anonymous-max-concurrent` git jobs at once
  (half of `max-concurrent` when it is empty, at least 1: 2 of the default 4), so they cannot hold the whole git pool
  and signed-in users always have workers left. One more is `503` with `Retry-After: 5`. Only a request that is about
  to be served counts: one that is answered 401, as every signed-in client's first request is, takes no slot. The same
  number of comparisons run at once for an application's visitors ([Refs, compare and merge](#refs-compare-and-merge)).
- SSH always has a user: the SSH server logs one in before git runs.

The default branch cannot be deleted. Only `refs/heads/`, `refs/tags/` and `refs/for/` can be pushed. Branch rules
([below](#branch-rules)) protect refs further, and an [archived](#archive) repository takes no push.

A repository that holds a drive (`ResourceDrive.repositoryId`, the `DRIVE_<driveId>` repositories of version-controlled
drives) also takes the drive's own rule (`FileServices.get#DriveAccess`), for users with no `AT_GIT_REPOSITORY` grant: view
fetches, edit pushes new refs and fast-forwards on a drive that is not read only, manage forces a push or deletes a ref. The
`get#Git*` services follow it, so Files' drive settings show the clone addresses to every member.

## Protocol

- **Fetch**: protocol v2 (`ls-refs`, `fetch`) and v0/v1 (`multi_ack_detailed`, `no-done`, `side-band-64k`), stateful
  over SSH and stateless over HTTP; `shallow`, `deepen`, `deepen-relative` (`--deepen`), `deepen-since`
  (`--shallow-since`), `deepen-not` (`--shallow-exclude`) and `--unshallow`; `include-tag`; a want by id of a commit
  a branch, a tag or a merge request's head reaches (`git fetch --depth=1 origin <sha>`), and of nothing else the
  store has ([Reachability](#reachability)). The advertisement is the branches and tags; the head of a merge request
  is listed by protocol v2 for a prefix that names it ([Merge request refs](#merge-request-refs)). No partial clone
  (`filter`) yet.
- **Push**: v0/v1 (v2 has no push), `report-status`, `side-band-64k`, `atomic`, `delete-refs`, `push-options`. The
  pack is indexed into a quarantine directory, completed from the repository when it is thin, and every object it
  refers to must be in it or the repository, a parent commit and a ref's new value among the commits the
  repository's refs reach ([Reachability](#reachability)); only an accepted push moves it in (a `local` repository keeps the pack in
  `objects/pack`, a `db` one writes each object as a row). Each ref is then moved by compare-and-set: a ref another
  push moved first is refused with `stale info`. A quarantine (or a gc, copy or import scratch directory) that a
  killed process left is removed at start and by `gc#GitRepositories` once nothing in it changed for an hour and its
  process is not
  running here (with no `/proc` to see processes, the age alone decides).
- **A power cut.** What a repository on the disk (`local`, `remote`) is given is forced onto the disk before the push, write or
  fetch is answered, in git's order: the pack or the loose objects, then the refs. So a push that was answered is there after a
  power cut, and a ref is where it was or where it was moved, never at an object that is not there. A push waits for the disk
  about seven times: 2 ms in all on a fast SSD, about 25 ms on a busy, slower one. More than 32 files at once are forced with
  everything else of their file system (`syncfs`, on Linux). A `db` repository has its database's own guarantee. On Windows
  neither the names in a directory nor a pack, which is read only, can be forced.
- Clones and pushes run on a pool of their own (`git-server` `max-concurrent`, 4, and `git-server` `max-queued` waiting), not on the
  request workers of the screens, and are exempt from `webapp-list/webapp[webroot]/web-protection/requests@request-timeout`; `git-server` `idle-timeout` (120 seconds) of
  silence in a request body ends it. Limits: `git-server` `max-request` (64 MB) for a fetch request, `git-server` `max-push-size` (2 GB),
  each counted as sent and, for a `Content-Encoding: gzip` body, as inflated, and over SSH for a push's whole input and for
  each round of a fetch (the want phase and each flush of haves in v0, each command in v2), as each HTTP request is
  (more is refused, not cut short); `git-server` `fetch-max-lines` (1,000,000 want, have, shallow, deepen and argument lines,
  each capability on a want line counted as one) in `fetch-max-request-bytes` (64 MB) of a fetch request (a round over SSH),
  else `GitFetchRequestTooLarge`; `git-server` `max-object-size` (512 MB) for one pushed object, `max-delta-depth` (4095, the deepest git writes) deltas
  from a pushed object to a whole one (`GitDeltaTooDeep`); `git-server` `pack-threads` (2) compress and index one pack.

## gitECA rules

A `*.gitecas.xml` file in a component's `service` directory (schema `framework/xsd/mr-git-eca.xsd`):

```xml
<gitecas>
    <giteca rule-name="NoWip" event="pre-receive">
        <condition><expression>newCommits.some(c => c.summary.startsWith('WIP'))</expression></condition>
        <actions><message error="true">WIP commits are not accepted</message></actions>
    </giteca>
    <giteca rule-name="ProtectMain" event="pre-ref-update" ref-pattern="refs/heads/main">
        <condition><expression>changeType == 'force'</expression></condition>
        <actions><message error="true">main cannot be forced</message></actions>
    </giteca>
    <giteca rule-name="LinkCommitTasks" event="commit">
        <actions><service-call name="mantle.work.GitServices.link#CommitReferences" in-map="context"/></actions>
    </giteca>
</gitecas>
```

| Event | Runs | An error |
|---|---|---|
| `pre-receive` | once per push, or other change of refs ([every write](#the-pre-events-of-every-write)), before any ref changes, with `newCommits` | refuses the change |
| `pre-ref-update` | once per ref of the change, before it changes, with that ref's `newCommits` | refuses that ref (every ref of an `atomic` push, and of a write through a service) |
| `ref-update` | once per ref that changed, with `newCommitIds` (the commits it gained) | is recorded |
| `commit` | once per commit new to the repository, oldest first, with the ref it came on | is recorded |
| `tag` | once per tag created | is recorded |
| `post-receive` | once per change, after the others | is recorded |

| Attribute | |
|---|---|
| `source` | `push`, `fetch` (of a `remote` mirror), `import`, `write` (a commit through `git://` or `commit#GitFiles`, such as a wiki save, and a ref written by `create#GitRef`, `delete#GitRef` or a merge); `push,fetch,import` when empty, so a rule that must hold for every way a branch moves says `source="push,fetch,import,write"` |
| `repository-pattern`, `ref-pattern` | regular expressions the whole repositoryId, or ref name (`refs/heads/main`), must match |
| `ref-type` | `branch` or `tag` |
| `default-branch-only` | the repository's default branch only (a commit event: a commit that came on it) |
| `priority`, `id`, `run-on-error` | as for service ECA rules: lower first; a later rule with the same id replaces this one; run even after a rule of the same change failed |
| `transaction-timeout` | how many seconds the rule's transaction may take (60), for a rule after the change that goes through all its commits |

The context of every event has `repositoryId`, `source`, `transport` (`http`, `ssh`, `internal`), `userId`, `updateId`,
`agentId` (after the change: the agent that made it in the user's name, whose work the rules then are:
`ec.user.agentAtWork`), `pushOptions` and `refUpdates` (each `refName`, `refType`, `shortName`, `oldId`, `newId`,
`changeType` of `create`, `update` (a fast-forward), `force` or `delete`, `isDefaultBranch`, and `forReview` with
`targetBranch` for a push to `refs/for/<branch>`); a per-ref event those fields of its ref; a commit event `commit`
(`commitId`, `shortId`, `summary`, `body`, `message`, `trailers` by name, the author and committer and their dates,
`parentIds`, `moquiUserId`); a tag event `tag` (`tagName`, `targetId`, `commitId`, `annotated`, and an annotated tag's
`message` and tagger). `org.moqui.GitServices.process#GitEca` is the interface.

### The pre events of every write

`pre-receive` and then `pre-ref-update` run before a ref is written, for every way one is, each with its `source`. A
rule's error stops the write, and its message is what the caller gets: a `remote:` line and the ref's reason for a
push, the service's error (`declined: <the message>`) for a service, the error of the resource write, the import or
the fetch.

| A branch moves by | `source`, `transport` | Refs of the event | A refusal |
|---|---|---|---|
| a push (HTTP, SSH), also to `refs/for/<branch>` | `push`; `http` or `ssh` | each ref of the push | that ref, or the push |
| `commit#GitFiles` to `branch` or `newBranch` (also with `bypassBranchRules`) | `write`; `internal` | the branch | the service's error; nothing is stored |
| `commit#GitFiles` with `asProposal` | `push`; `internal` | `refs/for/<branch>` (`forReview` true) | the service's error; nothing is stored |
| `merge#MergeRequest`, `merge#GitRefs` (merge commit, fast-forward, squash, rebase) | `write`; `internal` | the target branch | the service's error; nothing is stored, and the merge request stays open |
| `create#GitRef`, `delete#GitRef`, the source branch `merge#MergeRequest` deletes | `write`; `internal` | the branch or tag | the service's error (a kept source branch is a message) |
| a write through a `git://` location or a git drive (a wiki save, a file upload, a restore) | `write`; `internal` | the repository's branch | the write's error |
| `import#GitRepository` | `import`; `internal` | the repository's branch | the import's error; the branch stays |
| `fetch#GitRepository` of a `remote` mirror | `fetch`; `internal` | each branch and tag the fetch would create, move or delete | the refused refs stay as they were and the others move; the fetch ends in an error naming them (`lastFetchError`) |

Not events: `fork#GitRepository` (the new repository's refs are its source's, commits that are in the source
already), the head ref of a merge request (`refs/merge-requests/<n>/head`, moved by the merge request services;
the commits reach a branch only by a merge, which is one), and the server's own `export#GitRepository` to a
directory.

What a pre rule sees, beside the fields of every event (no `updateId`: nothing is recorded yet):

- `userId`: the calling user (the pusher; the user of the service call or resource write; empty for a fetch by a job).
- `refUpdates`, and in `pre-ref-update` its ref's `refName`, `refType`, `shortName`, `oldId`, `newId`, `changeType`,
  `isDefaultBranch`, `forReview`, `targetBranch`.
- `newCommitIds` and `newCommits`: the commits the ref would gain, oldest first, those its new id reaches and its old
  id does not; for a ref that is new, those no branch or tag reached before, so a branch made at a commit the
  repository has gains none. In `pre-receive` they are those of every ref of the change, each once. Each of
  `newCommits` is a map as a commit event's `commit` (`commitId`, `authorName`, `authorEmail`, `committerName`,
  `committerEmail`, `summary`, `message`, `trailers`, `parentIds`, `moquiUserId`, ...). They are read from the
  change's own objects (a push's quarantine, a merge's or a commit's objects before they are stored).
- `newCommitsTruncated`: true when there are more than `git-server` `eca-max-commits` (10,000) of them, of which the
  oldest are listed, or when they could not be read. A rule that must see every commit refuses when it is true.
- `forReview`, and `packBytes` (0 but for a push and a proposal, whose `packBytes` is the bytes of its files).
- For a merge by a service: `isMerge` true, `mergeMethodEnumId` (`GmmMerge`, `GmmFastForward`, `GmmSquash`,
  `GmmRebase`), `mergeSourceCommitId` (the source's head) and, for `merge#MergeRequest`, `mergeRequestId`; false and
  empty otherwise. The new commits of a merge are what it brings to the target: the source's commits and the merge
  commit (by the merging user), a fast-forward's source commits, a rebase's copies of them, and for a squash its one commit alone, whose author is the merge request's author (the merging
  user for `merge#GitRefs`): a rule that asks about the squashed commits' authors reads them from
  `mergeSourceCommitId`.

So a rule that keeps out commits by authors with no agreement on file:

```xml
<giteca rule-name="Agreement" event="pre-ref-update" source="push,fetch,import,write" ref-type="branch">
    <actions><service-call name="my.AgreementServices.check#Commits" in-map="context"/></actions>
</giteca>
```

**A quota by pre-receive.** The pre events of a push also have `packBytes`: the bytes of the pack the push sent, as
it is kept in quarantine (a thin pack completed from the repository), so what the push would add to a `local`
repository and close to what it adds to a `db` one; and `forReview`, true when a ref of the push is
`refs/for/<branch>` (that ref's `refName` is `refs/for/<branch>`, its `targetBranch` the branch), so a rule decides
who may push for review and how much, beside the server's own caps ([Push to review](#push-to-review)). It is 0 for a push that only deletes and for a write through
Moqui. With `userId`, `refUpdates` and [`get#GitRepositoryUsage`](#usage-and-delete) a rule refuses a push that
would pass a limit, and its message is what the client sees:

```xml
<giteca rule-name="PushQuota" event="pre-receive">
    <actions><service-call name="mantle.smithy.SmithyGitServices.check#Push" in-map="context"/></actions>
</giteca>
```

A push is bounded before any rule runs by `git-server` `max-push-size`. LFS uploads do not pass pre-receive: see
[Large files](#large-files-git-lfs).

The pre events of a push run in the push, against its quarantined objects: their messages, and the reasons of a
refusal, show on the client as `remote:` lines. The post events run after the change, on a job of the git pool, from its
`moqui.resource.GitUpdate` row (with a `GitUpdateRef` per ref), each rule in a transaction of its own; one that fails
is logged and recorded on the row (`ecaStatus` failed, `lastError`, `attemptCount`; `find#GitUpdates` answers it as `ecaError`), and the others still run. The updates of one
repository run one at a time, in order. Every push is recorded, accepted or not, so the rows are also its push log
(the tools screen of the repository lists them, and runs a done or failed one again). A change's commit events stop at
`git-server` `eca-max-commits` (10,000) new commits. The `process_PendingGitUpdates_frequent` job runs what is left pending (a
full pool, a restart), runs again what still runs 30 minutes after its run began (`claimedDate`), and
finishes a push a restart cut short. Rules run with authorization off: they are a component's own code.

The framework has rules of its own (`framework/service/Git.gitecas.xml`, ids `FrameworkRefreshMergeRequests` and
`FrameworkWebhookPush`, on every source, run even after another rule failed): merge requests follow their branches, and
webhooks get pushes and tags ([Hosting through Moqui](#hosting-through-moqui)). `FrameworkQueuePipelineRuns`
(post-receive, the sources `push` and `write`) queues the pipelines of the branches and tags that moved
([Pipelines](Pipelines.md#events)).

## Hosting through Moqui

The services of `org.moqui.git.GitServices` (Rust: `crates/moqui-git/src/service/hosting.rs` over
`resource/git/hosting.rs`, `merge.rs` and `rules.rs`) and `org.moqui.git.GitReviewServices` serve the code screens of
an application (IronStone Projects' Code). Each checks the repository's rights as the git server does; the rows they
keep (`GitCommitStatus`, `GitWebhook`, `GitBranchRule`, `GitMergeRequest`, `GitMergeRequestReviewer`) are `moqui.*`
entities that entity filters do not reach, so a screen reads them only through these services. All of it is
Mantle-free: Mantle links merge requests to work items and comments to lines.

### Browsing

| Service | |
|---|---|
| `find#GitRepositories` | the repositories the user may view, paged, by id list, text and kind; archived ones only with `includeArchived` or `archivedOnly`; each with its open merge requests |
| `find#GitUpdates` | a repository's push log, newest first: every push (refused ones too), mirror fetch, import and write, its refs and the state of its gitECA rules |
| `get#GitUpdateEventContexts` | the contexts the gitECA rules of an event had, or would have had, from a change of the push log, built as the events build them (one for pre-receive and post-receive, one a ref, a tag created or a new commit; at most 50 contexts and 200 commits): for trying a rule's condition against a recorded push (the Dev AIDE's ECA view); only the commits the caller reads by id are listed, from tips the caller reads, and a ref the change did not make (a refused push's) lists none, what is left out marking the list short (`newCommitsTruncated`, `truncated`) |
| `get#GitTree` | a directory at a revision, directories first, each entry with its size (a file in LFS: its content's) and last commit, from the path index of the branch the revision names (or of the commit); without last commits while the index of a long history is [still being built](#limits-of-comparisons-and-the-path-index), and never with `withLastCommit` false, for a caller that only looks for an entry |
| `get#GitRefs`, `get#GitLog`, `get#GitCommit`, `get#GitCommitDiff`, `get#GitBlob` | as before ([Revision-Management](../data/Revision-Management.md)); `get#GitBlob` reads a file of at most `git-server` `blob-max-bytes` (16 MiB, an LFS file's content counted) and answers a larger one's `size` and `tooLarge` only (a `git://` location streams it, as a screen's raw download does); a commit's diff diffs its first `commit-max-diff-files` (300) files and lists the rest with `tooLarge`; a `get#GitLog` page with a `path` compares at most `log-max-commits` (10,000) commits at it and ends there, with `hasMore` when it found any |
| `get#GitBlame` | for each line of a file at a revision, the commit that last changed it ([below](#blame-and-archive)) |
| `get#GitArchive` | a tree at a revision as a zip or tar.gz file to serve ([below](#blame-and-archive)) |
| `get#GitCommitRefs` | the branches and tags that contain a commit ([below](#reachability)) |
| `get#GitCommitPushers` | who brought commits to the repository ([below](#reachability)) |

**Revisions.** A revision these services take is empty or `HEAD` (the repository's branch), a branch or tag name, a
full ref name (`refs/heads/`, `refs/tags/`, `refs/merge-requests/<n>/head`), a full commit id or a unique start of one
(at least 4 hex digits), each read as [Reachability](#reachability) says. Any of these may end in parent steps, as
git reads them: `~N` is the first parent N times (`~` once), `^N` the Nth parent (`^` the first, `^0` the commit
itself), chained as `main~2^2~1`. A step past a root commit, or to a parent a commit does not have, names nothing;
steps through more than 10,000 commits in all are refused. `^{tree}`, `@{...}`, `:path` and ranges are not read.

### Blame and archive

`get#GitBlame(repositoryId, revision, path, withLines)` answers `commitId` (the commit the revision names),
`lineCount` and `hunkList`: runs of lines that one commit last changed, in line order, each `startLine` (from 1),
`lineCount`, `commitId`, `shortId`, `summary`, `authorName`, `authorEmail`, `authorDate`, and with `withLines` its
`lines`. A commit passes the lines it did not change to the parent that has them (the first parent whose file is the
same takes them all; a merge passes each parent its lines) and keeps the rest. Renames are not followed: a file is
blamed as far back as it has its path. Nothing is answered for a revision that names nothing or a path that is not a
file there. A binary file and a file kept in Git LFS are refused.

A blame is refused past any of its `git-server` limits, which bound what one costs:

| Attribute | Default | Bounds |
|---|---|---|
| `blame-max-bytes` | 1 MiB | the file, and each older version compared with it |
| `blame-max-lines` | 50,000 | the same, in lines |
| `blame-max-commits` | 10,000 | the commits read; one reached again is counted again |
| `blame-max-diffs` | 2,000 | the comparisons of two versions; each parent of a merge is one |
| `blame-max-seconds` | 10 | the whole blame; each comparison is cut off at it, and the blame refused, not answered worse |

Within them a blame of a large file with a long history is still seconds of one service thread. An older version
past the byte or line limit shares no lines: the commit after it keeps them.

`get#GitArchive(repositoryId, revision, format, path)` gives the tree at a revision (or one directory of it) as
`zip` (the default) or `tar.gz`, every entry under one directory named for the repository and the commit
(`mr-moqui-0123456789/`), and answers `archiveLocation`, `fileName`, `contentType`, `archiveSize`, `contentBytes`,
`fileCount`, `commitId` and `skippedList`. Entries carry the commit's time; executable files stay executable; a
submodule is its empty directory; files kept in LFS are archived with their content.

- **`archiveLocation`** is the absolute path of a file under `runtime/tmp/git-archive` on the node that answered.
  There is one file for each (repository, commit, path, format), named by a digest of those, written beside its
  name and renamed into place: every caller that asks for that archive is given the same file, whole. Serve it
  (`ec.web.sendResourceResponse(archiveLocation, false, fileName)`); never delete, move or write it. It is kept six
  hours from its last use (a call that reuses it marks it used) and removed by a later call or at start, as is what
  a writer that died left.
- **Names are not trusted.** A tree is what someone pushed. An entry whose name is empty, `.`, `..`, `.git` in any
  case, has `/`, `\` or NUL, or is not UTF-8, and a name twice in one directory, refuses the archive: unpacked, such
  a name could write outside the archive's directory or over another entry. git's own clients make none of them.
- **Links.** A link is a link entry with its target as it is stored; the server never follows it. It is kept only
  when the target is relative and, by its `..` segments, stays inside the archive. One with an absolute target, a
  `\`, or a target that climbs out is left out and its path listed in `skippedList`: no archive from here holds a
  link that points outside what was unpacked.
- **Bounds**, refused before anything is written: `git-server` `archive-max-bytes` (256 MiB) of content;
  `archive-max-files` (50,000) entries, counting files, links, submodules and every tree read, so a tree that names
  one subtree many times is not read without end; 64 directories deep (the walk uses no stack, whatever the
  depth); `archive-max-concurrent` (2) archives measured and written at once on a node, one more being refused; and
  `archive-max-disk-bytes` (2 GiB) of archive files kept, a new archive that would pass it being refused until
  older ones are removed. An LFS file and a large object of a `db` repository are read a window at a time; a large
  file of a `local` repository is held whole while it is written, within `archive-max-bytes`.

Both services need view, and are the application's to offer or not to a visitor with no account: a page that does
puts its route under a rate limit of its own, as the `git-anonymous` limit counts git requests only.

### Reachability

A repository's store may hold objects its readers may not read: a fork network keeps one set of objects
([Forks](#forks)), and the head of a merge request pushed for review is kept in its target before anyone has looked
at it. So that an object is in the store never decides a read.

**Who reads a commit by its id.**

| Caller | Reads by id |
|---|---|
| anyone who may view | a commit that a branch, a tag, or the head of a merge request that is not hidden (`refs/merge-requests/<n>/head`) reaches |
| a user with the update right, where every commit of the store was once a reader's to read (below) | also any other commit of its store (a deleted or forced branch's, which the commit pages and links of who works in the repository show) |
| a user with the update right, anywhere else | as anyone: the store has commits that were never a reader's |
| a service called with authorization disabled | as a user with the update right; with `includeHidden`, a hidden head's commits too |
| the git protocol (a fetch by id), a `git://` location's version, a checkout of a network's repository | only what the refs reach, whoever asks |
| a CI job's token ([Pipelines](Pipelines.md#job-tokens)) | its job's commit and nothing else: one the head of its run's merge request reaches (a hidden one's too), or for another run what anyone who may view reads; a commit its ref has left only where the second row holds |

Any other id is answered as one that names nothing.

**Where the commits the refs have left are still read.** The second row holds only for a repository that is in no
fork network, none of whose merge requests is hidden or ever was, on a server without `review-start-hidden`. A fork
network's store is other repositories' too. A store that has held a hidden merge request has commits nobody was to
read: the heads it had before its current one, and its head once it is closed and its ref released; so from the
first hidden merge request on (`GitRepository.reviewHiddenDate`, set by `set#MergeRequestHidden` and by a merge
request that starts hidden, and never cleared by the framework) only the refs decide, for everyone. The row is read
when the question is asked, not as the node had it when it opened the repository, so the first fork made on another
node, or the first merge request hidden there, counts at once.

- **Where.** Every revision a service takes (`get#GitCommit`, `get#GitCommitDiff`, `get#GitBlob`, `get#GitTree`,
  `get#GitLog`, `get#GitCompare`, `get#GitBlame`, `get#GitArchive`, `get#GitCommitStatuses`, `get#GitCommitRefs`,
  `get#GitCommitPushers`, `create#GitRef`, `merge#GitRefs`, `create#GitCommitStatus`) that is an object id or the
  start of one, and each id of `get#GitCommitStatuses`' `commitIdList`; a name (a branch, a tag, `refs/merge-requests/<n>/head`) is the ref itself. The start of an id is
  looked up among the commits the refs reach, so neither its answer nor "names more than one commit" says anything
  of the rest of the store. A version of a `git://` location named by a commit id (read, or restored:
  `restore_version`) and a checkout of a revision are of such commits too. A fetch that wants an object by id
  (`git fetch origin <sha>`): what a ref it may read names, or a commit one reaches, else `not our ref`.
- **What a push names.** A push names objects it does not bring: the new value of a ref, the parents of its
  commits, the targets of its tags, the entries of its trees, and the bases its thin pack's deltas are made from.
  Each must be the pusher's to read, else the push is refused (`missing necessary objects`), so nobody makes a
  branch or a tag of an object they only know the id of, builds on one, or reads a file back through a tree entry
  or a delta:
  - a commit (a ref's value, a parent, a tag's target, also a parent the client says is where its shallow history
    is cut, which must be there): one the readable refs reach;
  - a tag object (a ref's value, a tag's target): one a readable tag names, itself or through other tag objects (an
    annotated tag given a second name);
  - a tree, a blob or a delta's base (and a ref's value that is one, for a user with a push right): a file or
    directory of a commit the pusher reads, which for a user with a push right is what any readable ref points to
    or a commit the push builds on, and for a user who may only push for review is the branch the push is for, the
    heads of the user's own open pushes for review, or a commit the push builds on; or the object a readable ref
    names. These are the objects a git client leaves out of a push; the files of older commits it sends again. The
    walk reads the trees of those commits until what was named is found, at most 1,000,000 trees for a user with a
    push right and `review-max-trees` (20,000) for one without.
  - **One answer.** An id the store does not have and an id that is another's are refused in the same words, with
    the same report and the same row in the push log, whatever the ref's name and the user's rights: as a ref's
    value, as a parent, as a tree's entry and as the base of a thin pack's delta. A fetch acknowledges a `have` only
    for a commit the readable refs reach. So neither a push nor a fetch tells which ids a store holds.
- **The push log.** `find#GitUpdates` gives a user without the update right no `remoteAddress`, no object id that
  no readable ref reaches now (the old value of a forced or deleted branch, a replaced head), no row of a push
  to `refs/for/` whose head is not read (a hidden merge request's), no `ecaError`, and of each ref's `result` only
  `ok`, `pending` or `refused` (the text of a refusal names objects and says what a rule checks). Its
  `updateListCount` is then the rows given up to this page, one more while rows may follow, not the size of the
  log. `get#GitUpdateEventContexts` is for a user with the update right only, as the whole log is: a context holds
  the user, the push options and object ids. It lists only the commits that user reads by id (`get#GitCommit`'s rule: not a hidden merge request's, nor another fork's of a shared store), so it says no more about the store than those reads do.
- **Hidden.** `GitReviewServices.set#MergeRequestHidden(mergeRequestId, hidden)` (with authorization disabled, else
  the delete right) sets `GitMergeRequest.hiddenDate` while an application holds a merge request's text: its head is
  then fetched by nobody, by name or by id, its commits are not read by id, and `get#MergeRequest`,
  `get#MergeRequestDiff` and `find#MergeRequests` (`includeHidden`) answer for it only with authorization disabled,
  as the application decides who sees it. `update#MergeRequest`, `set#MergeRequestReviewers`,
  `submit#MergeRequestReview`, `close#MergeRequest`, `reopen#MergeRequest` and `get#MergeRequestApprovals` answer
  for it to its author and with authorization disabled, and to anyone else as for a merge request that is not
  there. It does not merge while hidden, and the repository's webhooks are sent nothing of it
  ([Webhooks](#webhooks)). A read service takes `includeHidden`, honoured with authorization disabled only, to read
  a hidden head's commits for those viewers; `create#GitCommitStatus` and `get#GitCommitStatuses` take it too, so
  the application writes and reads a check of a hidden head (an agreement check made while it is held).
- **Cost.** The commits each repository's refs reach are kept in memory on the node that is asked, as a set
  (about 50 bytes a commit), for at most 128 repositories (one more lets go of the set used longest ago). When the
  refs changed, the new values are walked back to the commits already known: a push that moves a branch forward,
  or adds one, costs its new commits and nothing else. Only a ref whose old value no commit of the set has as a
  parent after that (a branch deleted before it was merged, a forced one) makes the set again: one read of the
  history's commits, a batch of rows at a time. A hit is answered from the set for two seconds without reading
  the refs; a miss reads them first, so a commit pushed a moment ago is found. The first read by id, fetch by id or
  push of a repository on a node after a start pays one read of its history; a clone and a fetch of branches and
  tags ask nothing. `git-server` `reach-max-commits` (1,000,000) bounds a repository's set: in a larger history the
  commits past it are not read by id (by a ref's name they are), a warning is logged, and each change of the refs
  walks to the bound again.
- **`get#GitCommitRefs(repositoryId, commitId, limit)`** answers the branches and tags that contain a commit (it is
  their head or an ancestor of it): `refList`, each `refName`, `refType`, `shortName` and `isDefaultBranch`, the
  default branch first. At most `limit` refs (50; 500 at most) are asked, and at most `git-server`
  `contains-max-commits` (200,000) commits are read in one call, each once; `truncated` says that either ran out.
- **`get#GitCommitPushers(repositoryId, commitIdList)`** answers who brought commits (at most 500 ids) to the
  repository, for the commits the caller reads by id: `pusherList`, each `commitId`, `userId`, `username`,
  `updateId` and `pushDate`, from `moqui.resource.GitCommitPush` by its key. A row is the user of the first push or
  write (a `GitUpdate` with a user) whose refs reached the commit, written with the change's events, for at most
  `eca-max-commits` commits a change (a `GitUpdate` that brought more has `pushersLeftOut`). A commit that came by a mirror fetch or an import, or before this was kept,
  has none.

### Refs, compare and merge

`create#GitRef` makes a branch, or a tag (annotated by the current user when given a message), at a revision;
`delete#GitRef` deletes one. `get#GitCompare(base, head, headRepositoryId, withDiffs, checkMergeable)` (`head` a
revision of `headRepositoryId`, another repository of the fork network that the user may view too, when it is given: a
fork's branch against its parent's) answers as GitHub's compare: the
merge base, the commits in head and not in base (oldest first, at most 250), ahead and behind, the files changed from
the merge base to head with their line counts, and with `withDiffs` each file's diff (at most 300 files) as the
`moqui-diff` html and as hunks of numbered lines (`oldNo`, `newNo`) for a review to anchor to. With `diffLineLimit` a
file's hunks hold only that many lines from `diffLineOffset` (counted without the hunks' headers; past the end, the last
such window), a hunk cut at its start has `skippedLines`, and the file has `diffLineCount` and `diffLineOffset`: a page
of a large file asks for its part, and the rest of the file's lines are never made into values (`get#GitCommitDiff`
takes the same two, and gives such a file its hunks in place of `unifiedDiff` and `html`; with `withHtml` false it
gives no `html`, and with `maxDiffBytes` no more `unifiedDiff` text than that in all, the files past it `diffOmitted`). With `withFiles` false it
answers the commits, ahead and behind alone, which costs neither the trees nor the files' lines: what a list of branches
needs. With `forVisitor` true the comparison is counted as one for a visitor who is not signed in: at most
`git-server` `anonymous-max-concurrent` of them run at once on a node (counted apart from the clones), and one that finds
no place within 2 seconds is refused with `GitBusy`, so a page shows without it. `get#MergeRequestDiff` takes it too.

#### Limits of comparisons and the path index

A tree can name one directory in many places, so what a comparison reads is not bounded by what was pushed. Every
comparison of two trees goes through one walk (`crates/moqui-git/src/diff.rs` `TreeWalk`), which reads only the
directories that differ and stops at its limits:

| What | Limits | Past them |
|---|---|---|
| `get#GitCommit`, `get#GitCommitDiff`, `get#GitCompare` | 200,000 files, 200,000 trees read, 32 MB of paths, 64 directories deep, 30 seconds | the files found, with `filesTruncated` true |
| the lines of a commit's or comparison's files | 300 files diffed, 3,000 counted, 10 seconds | the other files are listed without them |
| the commits of a comparison | 30 seconds | refused: a comparison that knows only some of them would be wrong |
| a merge or trial merge, a component's deploy | 500,000 files, 1,000,000 trees, 64 MB of paths, 64 directories deep, on each side | refused |

For scale: the whole Linux kernel is about 90,000 files in 6,000 directories, and LLVM about 170,000 files.

The path index (`index.rs`) holds the commits of a branch's first-parent line with the files each changed: the last
commit of each entry of a directory, a file's history and a `git://` location's modified date come from it. The default
branch has one, made on first use and extended with the new commits of a push; another branch or a commit has only its
own commits, up to where it joins the default branch's line. Those who ask for one index share one build, at most two are
built at once on a node (100 milliseconds of work wait for no turn), and a caller waits a limited time: 5 seconds for a
directory's list, 20 for a date or last change by location, which are answered without it past that; 120 for a file's
history or a log, refused past that. A build keeps what it read and the next call goes on from there, so the index of a
very large repository is ready after a few views. One holds at most 200,000 commits and about 200 MB, and is built for at
most 5 minutes in all; older history is not in it. The indexes kept are at most 256, of about 256 MB in all.

`merge#GitRefs(source, target, method, message)` merges a revision into a branch as the current user, by gix-merge
(gix's `merge` feature: git's `merge-ort` rules, renames followed, both sides' changes to one file merged by lines):

| `method` | Makes |
|---|---|
| `GmmMerge` (default) | a merge commit, its parents the target and the source, also when a fast-forward was possible |
| `GmmFastForward` | the target moved to the source; refused when the target has commits the source lacks |
| `GmmSquash` | one commit on the target with the merged tree, its author the merge request's author when merged from one |
| `GmmRebase` | each commit of the source not in the target replayed on it, oldest first, keeping its author and message (a merge commit of the source is not replayed; a commit whose changes the target has is dropped) |

A merge is refused on a conflict, listing the paths (`conflictPaths`); `checkOnly` is a trial merge that changes
nothing. The merged objects are made apart from the repository and written only when the target moves.

Every ref written through Moqui (`create#GitRef`, `delete#GitRef`, `merge#GitRefs`, `merge#MergeRequest`) moves under
the repository's lock as a push does: the branch rules, the pre events of [gitECA rules](#the-pre-events-of-every-write) of source
`write` (an error refuses it, and is the service's error; a merge's say that it is one, with its method and merge
request), a `GitUpdate` in the push log, and the post events after it (so Mantle's link rules and
the framework's own rules follow).

### Commits through Moqui

`commit#GitFiles(repositoryId, message, ...)` makes one commit of files as the current user, for a page that edits a
file: no clone, no working tree. Where the commit goes:

| | Needs | Does |
|---|---|---|
| nothing, or `branch` | update | a commit on the default branch, or on `branch` |
| `newBranch` | create | makes `newBranch` at the head of `branch` (the default branch when empty) and commits there; the application then opens the merge request |
| `asProposal` | view | no branch: the commit, made on the head of `branch`, is the head of the user's merge request into it, opened or updated as by a push to `refs/for/<branch>` ([Push to review](#push-to-review)); `mergeRequestId`, `topic`, `title`, `description` and `draft` are that merge request's |

- **Files.** `fileMap` is path to text or bytes; `removePaths` the paths deleted; `renameMap` old path to new (a file
  or a directory), with edits of the renamed file under its new path in the same commit. `fileLocationMap`, path to
  a resource location whose bytes are the content (a staged upload), is read as the server, so it is taken with
  authorization disabled only. A file the branch's `.gitattributes` keep in LFS is stored there, for a user who may
  push.
- **The edit's base.** `expectedBlobIds` is path to the blob the edit began from (`get#GitTree`'s `objectId`; empty
  text for "no file there"). When the path has another blob at the branch's head nothing is committed, and the
  answer is not an error: `conflict` true, `errorCode` `GitFileChanged` and `conflictList`, each `path` with
  `expectedBlobId` and `currentBlobId`, so the page shows the text that is there beside the user's.
- **The author** is the current user, as the committer is. With `authorName` and `authorEmail`, which are taken
  with authorization disabled only (the application gives an account's display name and confirmed address; a
  caller does not say who a commit is by), the author is that and the committer is the server (`git-server`
  `committer-name` and `committer-email`, else `Moqui <moqui@localhost>`). Either way the message gets the
  `Moqui-User-Id` trailer.
- **As a push.** A branch moves through the same checks: the [branch rules](#branch-rules) (a protected branch
  refuses, `GitProtectedBranch`), the pre events of gitECA rules of source `write`, the push log, and the post events
  after it (a wiki save through a `git://` location is not this service and is not checked against the rules). An
  application's own write to a protected branch (release notes) passes the rules with `bypassBranchRules`, honoured
  with authorization disabled only. A new branch's name must be one git takes (`GitBadRefName`), as every ref a
  service writes.
- **A proposal** is a push for review made by a service: the same caps, and the pre events of gitECA rules of
  source `push` (transport `internal`) with the ref `refs/for/<branch>`, `forReview` and `packBytes` (the bytes of
  the files), so a rule that gates pushes for review gates proposals; it is in the push log as that push.
- **Nothing is stored before it may be.** The blobs, trees and commit of a `commit#GitFiles` call are made in
  memory over the store, as a push's objects wait in quarantine, and written only once the change may be made: for
  a proposal after its pre events passed, under the repository's lock and into a repository that is not archived
  or being deleted then; for a branch as the ref is written. A refused proposal leaves no object, and counts as a
  refused push for review (`review-max-refused`).
- **Out**: `commitId` (empty when nothing changed), `refName` (the branch, or the merge request's head ref), and for
  a proposal `mergeRequestId`, `mergeRequestNum` and `mergeRequestCreated`.

### Error codes

A service error has no code of its own in the message facade, so a refusal an application must tell from the others
starts with one, then `: ` and the text for a person (`GitProtectedBranch: protected branch: main changes through a
merge request`). Match the start of the error; the text after it may change.

| Code | From | When |
|---|---|---|
| `GitProtectedBranch` | `commit#GitFiles`, `create#GitRef`, `delete#GitRef`, `merge#GitRefs`, `merge#MergeRequest`, a push | the branch rules refuse the change |
| `GitProtectedPath` | `merge#MergeRequest` | it changes a protected path of the target's rules with no approval of its head by the rule's approver group, or with no group by a maintainer of the repository |
| `GitRefExists` | `create#GitRef`, `commit#GitFiles` (`newBranch`) | the branch or tag is there |
| `GitBadRefName` | `commit#GitFiles` (`newBranch`), the ref writes | not a name git takes for a branch or tag |
| `GitDefaultBranch` | `delete#GitRef` | the default branch cannot be deleted |
| `GitArchived` | every write, `create#MergeRequest`, `fork#GitRepository` | the repository is archived (or being deleted) |
| `GitNoSuchRef` | `delete#GitRef`, `commit#GitFiles`, `create#MergeRequest`, `merge#MergeRequest`, a push to `refs/for/` | no such branch or tag |
| `GitStaleRef` | the ref writes, `merge#MergeRequest` and an approval by `submit#MergeRequestReview` (`expectedHeadCommitId`) | the ref moved since it was read; the merge request's head is not the expected one |
| `GitHeadRequired` | an approval by `submit#MergeRequestReview` | it names no `expectedHeadCommitId`, the commit its reviewer read |
| `GitFileChanged` | `commit#GitFiles` | `errorCode`, with no error: a path's blob is not the expected one |
| `GitReservedContext` | `create#GitCommitStatus` | a context the system keeps |
| `GitHasForks` | `delete#GitRepository` | other repositories were forked from it |
| `GitRepositoryExists` | `fork#GitRepository` | the new id is in use |
| `GitNotInNetwork` | `create#MergeRequest`, `get#GitCompare` | the two repositories are not forks of one |
| `GitBusy` | `get#GitCompare`, `get#MergeRequestDiff` (`forVisitor`) | as many comparisons for visitors as `anonymous-max-concurrent` are running |
| `GitMergeRequestExists`, `GitNumberTaken` | `create#MergeRequest` | one is open for the source and target; the number given is in use |
| `GitReviewPushTooLarge`, `GitReviewQuota` | a push to `refs/for/`, `commit#GitFiles` (`asProposal`) | over the caps for a user with no push right |
| `GitReviewRefusals` | a push to `refs/for/`, `commit#GitFiles` (`asProposal`) | too many of the account's pushes for review and proposals were refused this hour (`review-max-refused`) |
| `GitReviewPushTooWide` | a push to `refs/for/` | it builds on more commits of the repository than `review-max-built-on` |
| `GitFetchRequestTooLarge` | a fetch or clone | more want, have or argument lines than the server takes (`fetch-max-lines`, `fetch-max-request-bytes`) |
| `GitDeltaTooDeep` | a push, a fetch | a pushed or fetched object is a chain of more deltas than `max-delta-depth` (`review-max-delta-depth` for a push for review) |
| `GitPushRequestTooLarge` | a push | more commands, shallow lines or push options than the server takes (`push-max-commands`, `review-max-commands`) |
| `GitNeedsSharedStorage` | a write, `init#GitRepository`, `fetch#GitRepository`, `fork#GitRepository` | a new `local` or `remote` repository on a cluster member without `git-server` `shared-storage` ([shared storage](#shared-storage-in-a-cluster)) |
| `GitLeaseBusy` | a push, a write, `fork#GitRepository`, `delete#GitRepository` | another cluster member writes the repository past `shared-lock-wait-seconds` |
| `GitKeptByApplication` | the writes of the [REST](#rest) | the application that keeps the repository takes this change through its own REST |
| `KeyInUse` | `UserServices.create#UserSshKey` | the key is an account's already |

Over git the same texts are a ref's reason (`! [remote rejected] main -> main (GitProtectedBranch: protected branch:
...)`) or a `remote:` line.

A refusal the provider makes carries its kind, so a service that records it answers 400, which a client does not
retry ([The status of an answer with errors](../logic/Services.md#the-status-of-an-answer-with-errors)):
`BadRequest` for an ambiguous start of an id, a bad path or location, a path that is not a directory, a revision
expression where a ref's own name is wanted (a pipeline's or a deployment's `refName`); `NotFound` for a missing
repository, revision, branch or file, or a repository or branch missing from a source the caller named (an import's
source, a deploy's URL); `Unauthorized` for such a source that asks for a token none was given for or refuses the one
given; `Conflict` for a write to a
read-only mirror or an archived repository, a mirror that has not been fetched yet, a file already there, a path that
is a directory where a file goes or a file where a directory goes, a directory that is not empty, and a branch that
moved during an export; `Unprocessable` for a file that cannot be blamed or a tree too large to archive. A blame that
runs out of time, an archive refused while others are being made or for want of disk, an I/O or storage failure, and
configuration (a repository row or the conf; a branch, the repository or the token refused at the repository's own
`remoteUrl`, a mirror's fetch included) are faults, a 500 a client may try again. A fetch tells these apart by gix's
error (`fs::fetch_error_kind`).

### Branch rules

A `GitBranchRule` protects refs of a repository: `refPattern` (one that starts with `refs/` is matched against the full
ref name, any other against a branch's name; `*` is any run of characters), `allowForcePush`,
`allowDelete` (the branch may be deleted: by who has the delete right and may push to it, so with `pushUserGroupId` by
its members, whatever `requireMergeRequest` says; a merge request's source branch, once merged, by whoever merges it),
`requireMergeRequest`, `requiredApprovals`, `dismissStaleApprovals` (a new head of the source sets its approvals back
to requested), `excludePusherApprovals` (off by default: the approval of a user who pushed commits the merge would bring
counts only once another reviewer whose approval counts has approved a head that holds these commits; use it with
`dismissStaleApprovals`, without which an approval of an earlier head still counts for commits pushed after it; who pushed
a commit is `GitCommitPush`'s user, or read from the change itself where that note is not whole; nobody pushed one of a
mirror or an import), `requiredStatusContexts`, `allowedMergeMethods` and `pushUserGroupId` (only its members push directly,
and only they merge a merge request while no rule of the ref asks for an approval; with `requiredApprovals` 1 or more
anyone with the update right merges one that has its approvals).
`protectedPaths` (comma separated path patterns, `*` any run of characters, `/` too) and `pathApproverGroupId` lock
files: a merge request that changes a file one names, from its merge base to its head, merges only with an approval of
its current head by a member of that group. With no group who maintains the repository approves it: a user with the
delete right on it, the right that changes the branch rules, decided as that user now. The approval is a counted one, so
never its author's, and one of an older head never counts for it, whatever `dismissStaleApprovals` says. The refusal
names the files and who approves (`GitProtectedPath: merge request !3 cannot merge yet: test/journeys/Sales/Lead.txt
needs an approval of the head from a member of the group the branch rule names`, or `from a maintainer of the
repository`); `get#MergeRequestApprovals` answers it as `protectedPathRefusal`, and `get#MergeRequest` lists it in
`missingList` (also as `protectedPathReason`, with `protectedPathList` and `protectedPathGroupSet`, for an application
that says it in words of its own). The files are compared twice: the merge request's, and what the merge would write on
the target, whatever its method. The lock is of merge requests: a member of `pushUserGroupId`, with neither that nor
`requireMergeRequest` anyone with the update right, `merge#GitRefs` and `commit#GitFiles` by such a user, and a write
through `git://` change these files with no approval, so set `requireMergeRequest` beside it, and a `pushUserGroupId`
only of people who may (`store#GitBranchRule` says so when `requireMergeRequest` is off). Give the group only the
people who approve such a change: no agent, CI or bot account; and name one where such an account has the delete
right.

Which groups a rule names is told to who maintains the repository (the delete right) and to a call with authorization
disabled: `pushUserGroupId` and `pathApproverGroupId` of a rule in `get#GitBranchRules`, `protectedPathGroupId` in
`get#MergeRequestApprovals` and `get#MergeRequest`, whose `protectedPathReason` then has the group's description. Anyone
else who may view the repository gets these empty and is told that a group is set: `pushGroupSet` and
`pathApproverGroupSet` of a rule, `protectedPathGroupSet`. The text of a refusal names no group, whoever is refused: the
push log keeps it. `store#GitBranchRule` leaves `pushUserGroupId`, `protectedPaths` and `pathApproverGroupId` of a rule as
they are when a call does not name them; an empty value takes them out.

The git server enforces the rules before a pushed ref moves (the refusal shows on the client, `protected branch: main changes
through a merge request`), and so do the ref services: they are built in, not a gitECA rule a component could remove.
Every rule that names a ref applies. A write through `git://` (a wiki save, release notes) by a user with the update
right passes and is logged. `store#`, `delete#GitBranchRule` and `get#GitBranchRules` (what the rules of a ref ask
together, and whether the user may push to it directly, `mayPushDirectly`, or merge into it, `mayMerge`).

### Archive

`archive#GitRepository` (delete right) sets `archivedDate`: the repository is read only (pushes are refused with 403,
ref writes, merges and `git://` writes with an error), its open merge requests are closed, and `find#GitRepositories`
leaves it out unless asked. `unarchive#GitRepository` makes it writable again. `update#GitRepository` changes the
description, the default branch, the default merge method (`defaultMergeMethodEnumId`, `GmmMerge` or `GmmSquash`) and
whether [pipelines](Pipelines.md#trust-and-approval) run (`pipelinesEnabled`).

### Usage and delete

`get#GitRepositoryUsage(repositoryId, repositoryIdList)` answers what repositories store now, for an application's
quotas, so it reads no content-group rows itself: `usageList`, in the order asked, each `repositoryId`,
`repositoryKind`, `storedBytes`, `objectCount`, `lfsBytes` and `lfsObjectCount`, with `totalStoredBytes` and
`totalLfsBytes`. A repository the user may not view, or that is not there, is left out; at most 1000 ids. A caller
with authorization off (a gitECA rule's actions, the LFS upload check) is answered for every repository that is
there, so a quota can count a namespace's repositories whoever pushes. It is for an application's own quota code,
not a visitor's route: each `db` repository asked costs a grouped read of its object rows, each `local` or `remote`
one a walk of its directory.

- `db`: `storedBytes` is the object rows as they are stored (compressed, deltas as deltas) plus the content blobs of
  its large objects, and `objectCount` its rows, from one grouped query. For a fork these are the objects it added
  (what its pushes and writes stored first); what it shares counts to the network's root ([Forks](#forks)). It is current right after a push. It falls
  when `gc#GitRepositories` deletes and repacks, so a quota should allow for what a collection has not yet let go.
- `local` and `remote`: `storedBytes` is the files of the repository's directory (packs and loose objects, with the
  few files beside them, without the LFS objects in `lfs/`), read when asked, so it is current after a push too;
  `objectCount` is empty.
- `lfsBytes` is the sizes of the LFS objects uploaded to the repository, wherever they are kept. The same content in two
  repositories is counted in each, also where it is stored once.
- `GitRepository.storedBytes` and `objectCount` are not these: they are what `gc#GitRepositories` recorded at its last
  run of a `db` repository.

`delete#GitRepository(repositoryId)` (delete right) removes a repository and everything the framework keeps of it:
its refs and objects (the rows of a `db` kind, the directory of a `local` or `remote` kind), its LFS objects and
locks, its push log, commit statuses, webhooks, branch rules, merge requests and their reviewers, its pipeline runs
with their jobs, logs and uploads, its CI secrets, environments and schedules ([Pipelines](Pipelines.md#records); a
job still running is stopped: its container removed, its token dead), the redirects of paths it had, and its row. It
cannot be undone.

- **Who.** The delete right is also what forces a push and changes a repository's settings, so an application
  that lets fewer users delete (an Owner, a typed path to confirm) checks its own rule and offers its own service,
  not this one. Called with authorization off it deletes for any caller.
- **In order.** The repository is first marked as going: its `archivedDate` is set in a transaction that commits
  at once. Every push and write reads the row again, under the repository's lock, before it stores anything (on
  every node, whatever it has open), so from then nothing is written to it. The rows are then deleted in the
  service's transaction. Once that commits the directory is removed and the rows of the id are deleted a second
  time, for what a push that was already storing when the mark was set left behind. A rollback keeps the rows and
  the directory and sets the mark back. When the caller's own transaction already holds the repository's row (it
  wrote it before calling), the mark cannot be committed and is skipped; the second pass still runs.
- **The directory** is removed only when all of this holds, read from the disk with links and `..` followed, not
  from how the path is written: it is under the runtime directory and is not that directory; it looks like a bare
  repository (a `HEAD` file and an `objects` directory); and no other repository's row names it, a directory in
  it, or a directory it is in. Otherwise it stays and is named in `directoryKept`: a `localPath` can name anything,
  a developer's own clone too.
- **Left**: the content blobs of its large and LFS objects in the database (`gc#ContentBlobs` collects them when nothing else has
  them), and webhook deliveries already queued.
- **Refused**: a repository that holds a drive (delete the drive), one another component's row still refers to
  by a foreign key, and one other repositories were forked from (`GitHasForks`: [Forks](#forks)). The application
  removes its own rows first (Mantle's project links, a Smithy repository) and decides whether a repository with
  open merge requests or release assets may go: the framework asks nothing of that.
- After it the id and its paths name nothing, for git and for the services; a path it had is free at once.
- The node that deleted it forgets it at once (the open repository, its cached objects and path indexes), so an id
  used again starts empty there. In a cluster a git request reads the repository's row each time, so every node
  answers "not found" at once; another node that had the repository open may still answer a `get#Git*` service as
  for an empty repository, and keeps its cached objects, until it restarts. Use a new id for a new repository, never
  a deleted one's.

### Commit statuses

Outside CI posts the result of a check of a commit, in GitHub's status shape:

```
POST /rest/s1/moqui/git/{repositoryId}/commits/{commitId}/statuses
Authorization: Bearer <access token>
{"state": "success", "target_url": "https://ci.example.com/run/7", "description": "Build", "context": "ci/build"}
```

The commit is a branch, a tag, or an id the caller reads ([Reachability](#reachability)): an id no readable ref
reaches is answered as a commit that is not there, by `create#GitCommitStatus` (which needs a push right) and by
`get#GitCommitStatuses` (which leaves it out of `commitIdList`'s answer), so a status says nothing of a commit its
asker may not read and is not attached to a hidden merge request's head by a user. Both take `includeHidden`,
honoured with authorization disabled only: the application writes and reads the checks of a hidden head.

**Reserved contexts.** A hosting application that writes checks of its own (a contributor agreement check) or runs
the framework's [pipelines](Pipelines.md#statuses) and [deployments](Pipelines.md#deployments) names their prefixes in
`git-server` `reserved-status-contexts` (`agreement/,ci/,deploy/`): such a context is then refused from a user, whatever their rights (`GitReservedContext`), and
written with authorization disabled only, so a branch rule that requires it cannot be met by someone who may push
posting it themselves. None is reserved by default: an outside CI posts `ci/...` with a user's token, as above.

**The engine's statuses.** The CI engine writes each job's status (`ci/<pipeline>/<job>`) through this service, with
authorization disabled and `includeHidden`, so a service ECA rule on `create#GitCommitStatus` sees the engine's
checks as it sees an outside CI's, a hidden head's among them.

### Webhooks

A `GitWebhook` of a repository (delete right: `store#`, `delete#`, `find#GitWebhooks`) calls an outside URL on its
events: `push` (a branch changed), `tag`, `merge_request` (opened, updated, ready, reviewed, synchronize, closed,
reopened, merged), all when none is named. The body is JSON (`event`, `ref`, `before`, `after`, `created`, `deleted`,
`forced`, `repository`, `pusher`, `commits` with the last 20 and `total_commits`; a merge request's `action` and
`merge_request`); the headers `X-Moqui-Event`, `X-Moqui-Delivery` and, with a secret (kept encrypted),
`X-Hub-Signature-256: sha256=<the HMAC-SHA256 of the body>`, as GitHub signs, so CI servers that check GitHub's
signature check it unchanged. Each delivery is a SystemMessage of type `GitWebhook` sent at once
(`send#GitWebhookDelivery`); a status that is not 2xx, or no answer in 10 seconds, leaves it to
`retry#GitWebhookDeliveries` (the `retry_GitWebhookDeliveries_frequent` job, each minute), which tries again after 1, 2,
4 ... minutes and gives up after 8 failures; one pass starts sends for `git-server` `queue-pass-seconds` (300), starts at least `queue-pass-gap-seconds` (300) after the last pass on the node, and
leaves the rest for the next run. A repository has at most `max-webhooks` (20) webhooks: `store#GitWebhook` refuses one
more. `find#GitWebhookDeliveries` is the delivery log, each attempt's error kept
(`SystemMessageError`); `test#GitWebhook` sends a `ping` now. A webhook URL that names, or resolves to, a loopback,
private or link-local address is refused unless `git-server` `webhook-private-network="true"` (a CI server on the same
network), which still refuses a link-local one and a host off `resource-facade@outbound-hosts`. A webhook URL is https, plain http only with that setting, and has no user or password in it: `store#GitWebhook`
(through `check#GitWebhookUrl`) and each delivery refuse one, as a push mirror's URL is refused. Pushes and tags are queued by the framework's post-receive rule (`framework/service/Git.gitecas.xml`), merge
request events by the review services. An event is signed with the webhook's secret, so who may queue one is who may
change the repository: `queue#GitWebhookEvent` and `queue#MergeRequestEvent` need the update right on the repository,
or authorization disabled (as the review services, the framework's rules and an application call them; the review
services queue their own events for a user who may only view, such as a reviewer's comment).

What a webhook is sent of work offered for review: a push to `refs/for/<branch>` is no `push` event (those are of
branches and tags), so a webhook hears of it through its merge request's events only, whose `merge_request` has
`id`, `number`, `title`, `description`, `state`, `draft`, `source_branch`, `target_branch`, `source_repository`,
`pushed_for_review`, `head_ref`, `head_sha`, `base_sha`, `merge_commit_sha` and `author`. Of a hidden merge request
([Reachability](#reachability)) nothing is sent, whatever happens to it; when an open one is shown the webhooks get
`opened` (`queue#MergeRequestEvent` itself still runs for a hidden one, so an application's service ECA rules on it
do, and the framework's own, which queues its [pipeline runs](Pipelines.md#events), hidden with it). A body's `<` and
`>` are sent as the JSON escapes `\u003c` and `\u003e`.

### Push mirrors

A repository has at most `git-server` `max-mirrors` (10) push mirrors (`moqui.resource.GitRepositoryMirror`,
plans/Dogfood.md F6; `store#GitRepositoryMirror` refuses one more), each kept
by `org.moqui.git.GitServices` with the delete right on the repository, as its webhooks and branch rules are (or
authorization disabled):

| Service | |
|---|---|
| `store#GitRepositoryMirror` | `repositoryId*`, `mirrorId` (none: a new one), `url`, `username`, `credential`, `hostKeyFingerprint`, `refPattern`, `deleteRefs`, `enabled`, `clearRefPattern`, `clearCredential` → `mirrorId`. An empty or null value keeps the one stored; `clearRefPattern` empties the patterns and `clearCredential` the username and credential |
| `find#GitRepositoryMirrors` | `repositoryId*` → `mirrorList`: each row with `hasCredential`, never the credential |
| `delete#GitRepositoryMirror` | `mirrorId*` → `deleted` |
| `push#GitRepositoryMirror` | `mirrorId*` → `queued`: a push now, whatever the back-off; while one runs on any member, an error starting `GitMirrorBusy: ` |
| `run#GitRepositoryMirrors` | `mirrorId` → `pushedIds`, `failedIds`: the queue (`run_GitRepositoryMirrors_frequent`, each minute), with authorization disabled only; a pass of the due mirrors starts pushes for `queue-pass-seconds` (300), the rest waiting for the next run, and starts at least `queue-pass-gap-seconds` (300) after the last pass on the node (a push's own mirror is pushed at once) |

- **Where.** `url` is `https://host/owner/repo.git` with no user or password in it (refused), the credential apart:
  `username` and a password or token in `credential` (GitHub: any user, such as `x-access-token`, and a token with
  write access), sent as basic authorization. Or an SSH URL (`git@github.com:owner/repo.git`,
  `ssh://git@host:port/owner/repo.git`) with `hostKeyFingerprint` (`SHA256:...`, required) and a private key or a
  password in `credential`. The credential is kept encrypted and is never in a log, an error, `lastError` or a URL
  (nor is a `Basic` header value). It goes only where it was given for: any change of the URL (another path on the
  same host too, where the same token reaches the editor's own repositories), of `username`, or of
  `hostKeyFingerprint` needs the credential again in the same call, or `clearCredential`.
- **Whose.** The credential rides on the delete right of who gave it (`credentialUserId`, set when the mirror is made
  and each time a credential is given): a push of a mirror whose giver no longer has that right, or whose account is
  closed (disabled for good or past its end date; a lock after failed sign-ins is not), pauses it (`enabled`
  N, `lastResult` `paused`, `lastError` says why) without using the credential, until an administrator gives the
  credential again and enables it. A mirror stored with authorization disabled (`storedAuthzDisabled` Y, the
  application's) is not held to it.
- **What.** `refPattern`: comma-separated patterns of branches and tags (`refs/heads/*`, `main`, `refs/tags/v*`,
  `main:mirror`), every branch and tag when empty; a pattern of other refs (a merge request's head, the framework's
  `refs/moqui-*`) is refused. A push forces each ref the patterns cover to the local value; with `deleteRefs` Y the
  refs of the mirror the patterns cover that are gone here are deleted there, but for a repository with a ref that cannot be
  read, or with no branch and tag while its record has a head: such a push fails with an error and deletes nothing. It is a
  mirror: nothing is pushed to it by hand.
- **When.** The framework's post-receive rule (`queue#GitRepositoryMirrorPushes`, after each push, fetch, import or
  write) marks each enabled mirror due (`nextAttemptDate` now) and starts its push on the service pool; a new or
  re-enabled mirror is due at once. A failure counts (`attemptCount`), is kept (`lastResult`, `lastError`) and puts the
  next try off by 1 minute, doubling to 6 hours; a later change still pushes at once. A success clears them. One push
  of a mirror runs at a time across a cluster (a `NamedLock` in the `GitLease` scope with key `git-mirror:<mirrorId>`): a push asked for while one runs
  is pushed by that one before it lets go, with the refs as they are then. A push (up to 30 minutes) checks its lease
  right before it records its outcome, so one that lost it to another member records nothing.
- **Told.** The first failure after a success is a notification (topic `GitMirrorFailure`, kept and shown) to the user
  who gave the credential (`credentialUserId`); an application that wants a repository's owners told subscribes them or
  reads the rows. A pause is one on the same topic, with `paused` in its message, to that user and to who can undo it:
  the owner of the repository's drive and its members with the manage permission, or the `ADMIN` group when the
  repository is not a drive's or its drive has neither.
- **Out.** Each push asks the [outbound check](#outbound-check) (`kind` `push-mirror`); a refusal is the push's
  `not pushed: <message>` error. The address rules are the webhooks': no loopback, private or link-local address (by
  name or written out), and no plain `http://`, unless `git-server` `webhook-private-network="true"`; no redirect is
  followed. An SSH push connects to an address the name resolved to in the one check that all its addresses are
  public, not to the name again (the host key is pinned). HTTPS is git's smart HTTP (`GET info/refs?service=git-receive-pack`, then `POST git-receive-pack`, the
  request written to a file under `runtime/tmp` and sent from it), with 60 seconds to read the refs (at most 32 MiB)
  and 30 minutes for the push, its report at most 1 MiB. Over SSH the same: the refs at most 32 MiB, the report at
  most 1 MiB, 30 minutes for the whole command (each read at most 120 seconds), and at most 64 KiB of its stderr kept.
  Refused in sim mode.

### Mirror sets

A component lists git repositories worth having a copy of in `git-mirrors.xml` at its root
(`mr-git-mirrors.xsd`). Each list is a **mirror set**: the System application shows those of every component (System,
Resources, Mirror Sets), and adding one makes a `remote` repository of each entry. The framework's file has what MR Moqui is
built from: its own repositories and forks, the sources of its crates and browser libraries, PostgreSQL, Chromium, the Rust and
Node.js toolchains and others. It mirrors source repositories, not package registries: `cargo` and `npm` still download from
theirs.

```xml
<git-mirrors xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-git-mirrors.xsd">
    <mirror-set name="postgres" title="PostgreSQL" fetch-interval-minutes="10080" description="The database and its vector extension.">
        <repository url="https://github.com/postgres/postgres"/>
        <repository url="https://github.com/pgvector/pgvector"/>
    </mirror-set>
</git-mirrors>
```

The lists that come from lock files are written by `./moq mirror-sets` ([Build-Test](../Build-Test.md#mirror-sets)). A file that does not
parse is logged and named on the screen, and the others are used.

The set's options are chosen when it is added and can be changed later. An entry's `depth`, `refs`, `wait-seconds` and
`fetch-interval-minutes` are what they start with:

| Option | |
|---|---|
| Refresh every | How often each repository is fetched again; never: once only |
| Wait between fetches | Seconds from the end of one fetch to the start of the next (10), for refreshes too |
| Depth | The last commits kept of each branch and tag; the full history when empty. A `repository` of the file with a `depth` or `refs` has those, whatever the set's |
| Branches and tags | Patterns as a push mirror's (`main`, `refs/tags/v*`), and `HEAD` for the remote's default branch; all when empty |
| Directory | Where the clones go, as `<directory>/<host>/<owner>/<name>.git`: `runtime/git`, or an absolute path under a root of `git-server@repository-roots`, such as a larger disk. It stays as it was when the set was added |
| Keep free | No fetch starts while the disk of the clones has less free (20 GB); the set says so |

- **The fetches** are the `fetch_AllGitRepositories_frequent` job's, every 5 minutes, and one starts when a set is added. Each
  pass fetches the mirrors people made first, then the sets', one at a time across all sets and taking turns between them,
  those never fetched first. It starts fetches for `git-server` `queue-pass-seconds` (300) and leaves the rest due, for the
  pass that starts within a minute of its end, so a long list goes on after a restart. What a fetch cut short left (a pack
  half written, or not whole after a power cut) is removed by the repository's next. A failed fetch is tried again after 15
  minutes, then after twice as long each time, up to the interval.
- **What one repository is in.** A URL that two sets name is one repository, in both. One that a person mirrored before is
  in the set and stays as they made it.
- **Their ids and paths.** `MIRROR_<number>`, and `mirror/<host>/<owner>/<name>`, so a machine takes its clones from here with
  one line for each host:

  ```bash
  git config --global url."https://git.example.com/git/mirror/github.com/".insteadOf "https://github.com/"
  ```

- **Who sees them.** Administrators. To let a user group clone them, give it `view` on the artifact group
  `GitMirrorSetRepositories`. `find#GitRepositories`, and the lists built on it, leave them out unless asked
  (`includeMirrorSets`, `mirrorSetId`).
- **No rules run.** A fetch of a set's repository raises no gitECA events: the commits of thousands of strangers are no work of
  the users here. A mirror made by hand raises them.
- **Following the file.** Each day `sync#MirrorSets` adds the repositories a set's file gained and marks those it lost, which stay
  and are still fetched. To leave one repository out of a set, archive it: one that is deleted is made again.
- **Removing a set** keeps its repositories as mirrors like any other, or deletes them when asked: never one a person made, and
  one that another set has goes to that set. A clone outside the runtime directory stays on the disk, and a set added again
  over its old directory takes the clones up, so they outlive the database.

`org.moqui.git.GitMirrorSetServices` (`MirrorSets.js`), each for a holder of `GIT_REPOSITORY_ADMIN`:

| Service | |
|---|---|
| `find#MirrorSets` | → `mirrorSetList`, `problemList`: every set, those in use with their options and counts |
| `get#MirrorSet` | `mirrorSetId`, or `componentName` and `setName` → `mirrorSet`, `repositoryList` |
| `store#MirrorSet` | The same, with the options → `mirrorSetId`, `addedCount`, `problemList`: add a set or change its options. An option left out is the file's, or stays; 0 (for the patterns `*`) is none |
| `fetch#MirrorSet`, `pause#MirrorSet` | `mirrorSetId`: fetch each repository now, at the set's pace; stop the fetches or let them go on (`paused`) |
| `sync#MirrorSets` | The daily job → `addedCount`, `droppedCount` |
| `delete#MirrorSet` | `mirrorSetId`, `deleteRepositories` → `deletedCount`, `keptCount`, `directoryKeptList` |

A first fetch larger than `git-server` `remote-fetch-max-bytes` (8 GiB) or longer than `remote-fetch-max-seconds` (7200) ends
with an error: raise them for it, or give the set, or that repository alone in the set's file, a depth, and
`refs="HEAD"` when its branches have little in common. One whose server sends
nothing for 5 minutes ends too. The log has what was under a fetch that failed.

#### Mirrors with a depth

A mirror whose `fetchDepth` is N keeps the last N commits of each branch and tag, as `git fetch --depth N` does, and is kept at N
by each fetch. A clone of it is shallow too, over every protocol version. When the mirror's history was cut anew since a clone was
made, that clone fetches with `git fetch --update-shallow`. Another depth is taken with the next fetch, and none makes the
history whole. A lower one, or a pattern that names fewer branches, frees no disk until the clone is deleted and fetched again,
as mirrors are not collected. A repository with a depth has no push mirrors, since other servers refuse history with a cut.

### Fetching refs

`GitServices.fetch#GitRefs` (`repositoryId*`, `remoteUrl*`, `username`, `password`, `refMap*`: remote ref → local
ref) → `fetched` (the local refs written, or already at the remote's value), `problems` brings named refs of another
server into a repository of any store, over the same smart HTTP client and address rules as a push mirror: one
`git-upload-pack` request with the tips of the refs a reader reads (branches, tags, merge request heads that are not
hidden; up to 256) as haves, one pack back. GitHub's importer fetches `refs/pull/<n>/head` to
`refs/merge-requests/<n>/head` this way. It needs the delete right on the repository (as a push mirror), or
authorization disabled, and asks the [outbound check](#outbound-check) first (`kind` `fetch`; a refusal is the error
`not fetched: <message>`).

- Local refs only under `refs/merge-requests/`, `refs/heads/` and `refs/tags/`; any other (`refs/moqui-*` among
  them), a remote ref that is not there or that the remote did not send, and a branch or tag a rule refused are
  `problems`, and the rest is fetched.
- The objects come in as a push's: into quarantine, each within `max-object-size`, checked to be whole, accepted under
  the repository's lock and lease. With authorization on the [reachability](#reachability) rules hold as for a push:
  a ref's new value the pack did not bring must be the caller's (an id the store holds that is not, such as a hidden
  merge request's head, is asked of the remote as one the store does not hold, and is a problem when the remote does
  not send it), and what the pack builds on and names outside itself (parents, tree entries, a thin pack's delta
  bases) must be what the caller reads, else the fetch fails and writes nothing. With authorization disabled (the
  application's importer) they do not hold it back. LFS objects are not fetched (a file in LFS comes as its pointer).
- A branch or tag moves as a push's does: the [branch rules](#branch-rules) (with authorization on), its pre events,
  then a `GitUpdate` and the post events of the rules that take `source` `fetch` (webhooks, push mirrors; no
  pipeline). A merge request's ref moves with no event, as the review services move it: with authorization disabled
  any, and with it on only the first head of an [imported](#imported-merge-requests) merge request (no head yet, no
  ref), which then records it as its `headCommitId`; any other is refused, since a head moved under a merge request
  would carry its approvals to another commit.
- The password is sent as basic authorization, never logged, and taken out of every error and problem.

### Outbound check

What a repository sends out of the server, its webhook deliveries and its push mirror's pushes, waits on the
application when `git-server` `outbound-check-service` names a service (interface `check#GitOutbound`; none by
default). It is asked, with authorization off, before a push's or an event's deliveries are queued (once, when the
repository has webhooks that take it), before a push mirror pushes, before `fetch#GitRefs` reaches another server and
before a deployment calls its environment's target ([Pipelines](Pipelines.md#deployments)), with `repositoryId`, `kind`
(`webhook`, `push-mirror`, `fetch` or `deploy`) and `event` (for a deployment, its environment). `allowed` false (or `N`) holds them: no delivery is queued, and the push mirror records
`not pushed: <message>` as its `lastPushMirrorError`. A service that fails holds them too. An application that hides a
repository from all but its owners (or suspends one) answers false for it, as its run check (`git-ci`
`run-check-service`, [Pipelines](Pipelines.md)) refuses its runs; deliveries queued before it was hidden are still
sent, and a `test#GitWebhook` ping by an owner is sent. The service is asked of each push, so it should be a cheap
read.

### Merge requests

`org.moqui.git.GitReviewServices` keeps a merge request into a target branch of a repository
(`moqui.resource.GitMergeRequest`, numbered per repository from 1, statuses `GmrDraft`, `GmrOpen`, `GmrMerged`,
`GmrClosed`): of a source branch of the same repository, of a branch of another repository of its fork network
(`sourceRepositoryId`, [Forks](#forks)), or of commits pushed for review with no branch (`pushedForReview`,
[Push to review](#push-to-review)); and its reviewers (`GitMergeRequestReviewer`: `GmrrRequested`, `GmrrApproved`, `GmrrChangesRequested`,
`GmrrCommented`, each with the head it was given on):

| Service | |
|---|---|
| `create#MergeRequest` | of a branch of the repository by a user who may push; with `sourceRepositoryId`, of a fork's branch by a user who may view the target and has the update right on the fork; one open request per source and target; head, merge base and mergeability read now. With authorization disabled only: `mergeRequestNum`, a free number (an import). Imported (`imported`, with authorization disabled or the delete right): see below |
| `update#MergeRequest` | title, description, target (a branch of the repository, else `GitNoSuchRef`), draft (marked ready), merge method, delete the source after; by the author or a user with update |
| `set#MergeRequestReviewers` | replace, add or remove reviewers (not the author) |
| `submit#MergeRequestReview` | approve, request changes or comment, at the current head; only a user who may push (update) approves, a viewer comments or requests changes; the author does not approve their own; an approval names the head its reviewer read (`expectedHeadCommitId`, the `headCommitId` that `get#MergeRequest` answered): without it it is refused (`GitHeadRequired`), and once the head is another too (`GitStaleRef`) |
| `close#`, `reopen#MergeRequest` | |
| `merge#MergeRequest` | by its method (given, its own, else the repository's default) once the target's branch rules are met: the approvals (of the current head when stale ones are dismissed; only those of users who may push now count, each decided as its reviewer, and none of a closed account), the required checks successful on the head, a method they allow; update right (an application with roles of its own checks them before it calls). What merges is the head the approvals and checks were counted for, by its id: a source that moves meanwhile is not merged, nor is a branch or tag named as that id. With `expectedHeadCommitId` (the head the caller showed) a merge request whose head is another now is refused with `GitStaleRef` before anything is written. The target moves as every ref a service writes does, so a [pre rule](#the-pre-events-of-every-write) sees the merge's commits and its refusal is the error. It writes the target only; the source branch is deleted when asked (`deleteSourceBranch`): one of the same repository when its branch rules allow, one of another repository (a fork) only when the calling user holds the delete right there, with authorization disabled too, unless the call has authorization disabled and `forceDeleteSourceBranch` |
| `get#MergeRequest` | the request, its reviewers, the head's checks, the target's rules and what keeps it from merging now (`missingList`), and what the user may do |
| `find#MergeRequests` | of the repositories the user may view: by repository, status, author, reviewer, waiting for a user's review, target, title |
| `get#MergeRequestApprovals` | the approvals that count toward the branch rules, as `merge#MergeRequest` counts them |
| `get#MergeRequestDiff` | its commits and diffs as `get#GitCompare` gives them |

#### Imported merge requests

`create#MergeRequest` with `imported` true brings a merge request of another server (a GitHub pull request) in the
state it has there, by the application (authorization disabled) or the repository's administrator (the delete right):
`statusId` (`GmrOpen`, `GmrDraft`, `GmrMerged` or `GmrClosed`), `createdDate`, `mergedDate`, `closedDate`,
`authorUserId` (another account, such as a placeholder of an imported author), and `mergeRequestNum` as given
(`GitNumberTaken` when taken). Its head is set (`refs/merge-requests/<n>/head`) when `headCommitId` (with
`pushedForReview`, after [`fetch#GitRefs`](#fetching-refs)) is in the store, or the source branch is there; it is
compared with the target when the target branch is there; otherwise it is kept with no head (a target or a source that
is gone is no refusal). An administrator's `headCommitId` must be a commit of the repository they read (one that is
not there is refused alike); an administrator imports one with no head and then fetches its first head into its ref
with `fetch#GitRefs`. The importer is kept (`importedByUserId`) and counts as an author: their approval is refused and
not counted. Nothing fires: no `queue#MergeRequestEvent`, so no webhook, no pipeline run and no
application handler of it; it does not start hidden unless `hidden` is given.

#### Merge request refs

Every merge request has its head at `refs/merge-requests/<mergeRequestNum>/head` of its repository, set when it is
opened and at each new head: a branch's, a fork's (whose objects the repository does not have are copied to it then)
and a pushed one's alike. The ref is the merge request's: no push writes it, it makes no `GitUpdate` and runs no
rule, and `get#GitRefs` does not list it.

- **Fetched by name**: `git fetch origin refs/merge-requests/12/head`, by anyone who may view the repository, which
  is how a reviewer or a tool checks one out. The refs are not in the advertisement, so a clone and `git ls-remote`
  do not see them; protocol v2 (git's default) lists one for a prefix that names it. A v0 client fetches the head
  by its id (`headCommitId`).
- **Hidden** ones are not fetched ([Reachability](#reachability)).
- A merge request from a fork or pushed for review is compared and merged from this ref, in its repository, so a
  merge never reads another repository. One of a branch of the same repository follows the branch, as before (it
  is unchecked while the branch is gone).
- The ref of a merged merge request stays, so its commits are still read and fetched. One closed without merging
  keeps its ref for `git-server` `review-ref-retention-days` (30; 0 for ever): `gc#GitRepositories` then deletes it,
  so what was pushed for review and refused does not stay in the repository, and a later collection lets go of the
  objects. A reopened one of a branch gets its ref back; one pushed for review is pushed again. While it is
  hidden the ref of a closed one is there and not fetched, and once it is released its commits are read by nobody
  ([Reachability](#reachability)). A fork's closed merge requests are released by the fork's own turn of the run.
- **Pipelines** of a merge request run at this ref's commit, in its repository: a job's token fetches the head from
  here, a fork's and a pushed one's too ([Pipelines](Pipelines.md#events)).
- **Merge requests from before these refs.** One that has no ref gets it when it is next read or refreshed
  (`sync#MergeRequestHead`): an open one from its source branch, a merged one (and a closed one within the
  retention time) from its recorded `headCommitId` while that commit is in the store, so `get#MergeRequestDiff`
  and the checks of its head still answer.

`refresh#MergeRequests`, the framework's ref-update rule (`Git.gitecas.xml`; it, `sync#MergeRequest` and
`check#MergeRequest` take a call with authorization disabled only), keeps them current on every change of a
branch, from any source, in the branch's repository and for the merge requests of other repositories of the network
whose source it is (`sync#MergeRequest`): a source's new head is recorded (its approvals dismissed when the target's rules say so;
webhooks get `synchronize`), each request of the branch is checked for mergeability again (`GmaMergeable`,
`GmaConflict` with the paths, `GmaUnchecked` while a branch is gone), and a request whose head the target holds is
merged (as when it was merged by a push).

### Forks

`GitServices.fork#GitRepository(sourceRepositoryId, repositoryId, description)` makes a fork: a new repository of
the source's kind (`local` or `db`; a `remote` mirror is not forked), with the source's branches and tags as they
are now as its own refs, its default branch, and its LFS objects (rows; the content is stored once). It needs view
of the source and checks nothing else: who may fork, into which id and `repositoryPath`, how many forks an account
has and who sees the fork are the application's, checked before the call and set after it.

- **The network.** `GitRepository.forkOfRepositoryId` names the parent; `forkNetworkId` is the root of the fork
  network, on every fork and on the root itself once it has one (a repository with no fork has neither). A fork of
  a fork is in the same network.
- **`db`: one set of rows.** The objects of a network are the `GitObject` rows of the root's id; a fork has refs of
  its own (`GitRef`) and no object rows. A repository's own rows are therefore its network's from the moment it is
  first forked, with no row changed and nothing to migrate, and an object is stored once however many forks have
  it. What a fork's pushes and writes add is marked with it (`GitObject.addedRepositoryId`), which is what
  [`get#GitRepositoryUsage`](#usage-and-delete) counts as the fork's.
- **`local`: the parent's directory.** A fork's bare repository names its parent's `objects` directory in
  `objects/info/alternates`, by a path relative to its own `objects` so the two move together, and keeps its new
  objects in its own directory (`runtime/git/<repositoryId>`, or the `localPath` an application gives with
  authorization disabled). Both must be on the node's disk; moving one of them, or deleting the parent's directory
  by hand, breaks the fork.
- **Reads.** What a repository answers is decided by its refs, not by its store ([Reachability](#reachability)): a
  private fork's commits are not read or fetched through its parent or a sibling, by id or otherwise, and the
  parent's later commits are not read through the fork.
- **Merge requests.** `create#MergeRequest` with `sourceRepositoryId` opens one from a fork's branch into a branch
  of another repository of the network, by a user who may view the target and has the update right on the fork
  (the branch is followed from then on, so only who may write there offers it); its head is kept in the target
  ([Merge request refs](#merge-request-refs)), so opening it is what shows those commits to the target's readers,
  and with `review-start-hidden` it starts hidden as a push for review does. A push to the fork's branch moves it
  while the author still has the update right on the fork. It stops following and keeps its head
  (`sourceDetachedDate`) when the author has lost that right or their account is closed, when the fork's owner detaches it
  (`detach#MergeRequestSource`: the delete right on the fork, or the author), and when the fork is deleted (so a
  repository made later with its id feeds nothing). The LFS objects of the files it adds become the target's too,
  through the target's upload check (`lfs-upload-check-service`), so the merged files read as their content and the
  target's quota holds. `get#GitCompare` with `headRepositoryId` compares before one is opened.
- **Collection.** `gc#GitRepositories` collects a `db` network with its root: the run keeps what the refs of every
  repository of the network reach (and their changes in progress and of the reflog window), and passes over the
  forks themselves. A `local` parent's run walks each fork's refs through the fork's own store, so what a fork's
  own commits reach in the parent's directory stays (a branch the parent deleted and a fork built on); a fork's run
  packs only what its own directory holds. A network one of whose repositories cannot be opened is not collected.
- **Delete.** A fork is deleted alone: its refs and rows go (its own pipeline runs with them; the runs of its merge
  requests into other repositories are theirs, and stay); a `db` fork's object rows stay in the network as
  nobody's (they count in no repository's usage) until a collection lets go of those no ref reaches, and a `local`
  fork's directory goes with it (what a merge request brought to another repository was copied there). A repository
  others were forked from is not deleted (`GitHasForks`): delete its forks first, or archive it. The objects are not
  made the forks' own. The forks are looked for once the repository is marked as going, and a fork is not made of a
  repository that is archived or going, so one node does not fork what it is deleting.

### Push to review

`git push origin HEAD:refs/for/main` opens a merge request into `main` with no branch and no fork, from any account
that may view the repository (`git-server` `review-push`, on by default):

```
$ git push origin HEAD:refs/for/main
remote: merge request !12 opened for main (100042)
remote:   https://moqui.org/moqui/mr-moqui/-/merge-requests/12
 * [new reference]   HEAD -> refs/for/main
```

- **What it does.** The pushed commits are stored, and `propose#MergeRequest` gives them to the open merge request
  of the same author, target branch and topic (the one with no topic when the push names none) as its new head, as
  a push to a source branch does; when there is none it opens one. Its head is
  `refs/merge-requests/<n>/head` ([Merge request refs](#merge-request-refs)), `pushedForReview` is Y, `sourceRef`
  that ref and `reviewTopic` the topic. No ref named `refs/for/...` is ever made.
- **Push options**: `-o topic=<name>` (another merge request for the same branch), `-o title=<text>`,
  `-o description=<text>`, `-o draft`. With no title a new merge request has its first commit's summary, and that
  commit's message body as its text.
- `-o moqui-agent`, on any push, says that an agent made it: the rules then run as an agent's work, which may do less than
  the user's own and never more. Dev AIDE's agents push with it. A push by an app password or an access token starts its
  rules with that credential's limits too: they have no sealed permission but its own (`GitUpdate.narrowScope`).
- **Nothing else.** A user with no push right is refused every other ref of the push (`permission denied`), and
  uploads no LFS objects. A branch that is not there (`GitNoSuchRef`), and a push that brings nothing the branch does
  not have, are refused.
- **Caps**, for a user with no push right (a user who may push is not capped: they could push a branch): the pack
  of one push is at most `git-server` `review-max-push-bytes` (50 MiB, `GitReviewPushTooLarge`), counted as its
  objects inflate when that is more (a `db` repository stores a large object inflated), and no more than
  that is read from such a user's connection, over HTTP and SSH alike; one object is at most `review-max-object-size`
  (32 MiB) and a delta chain at most `review-max-delta-depth` (250) deep; the packs of an account's pushes for review
  in the last day, over every repository, are at most `review-max-account-bytes` (200 MiB, `GitReviewQuota`); 0 is
  no cap. `GitUpdate.packBytes` and `reviewPush` keep what was counted. A pre-receive rule sees `forReview`, the
  ref's `targetBranch`, `userId` and `packBytes`, and refuses by the application's own rules (a confirmed address,
  a limit a day); its message is the client's.
- **The server's work** for a user with no push right is kept small, as each push costs it the checks of
  [what a push names](#reachability) whatever becomes of it: the push's commands, shallow lines and push options
  are at most `review-max-commands` (8) each, in `review-max-request-bytes` (64 KiB) together
  (`GitPushRequestTooLarge`; `push-max-commands`, 100,000, and `push-max-request-bytes`, 16 MiB, for a user who may
  push); it builds on at most `review-max-built-on` (8) commits of the repository (`GitReviewPushTooWide`); at most
  `review-max-trees` (20,000) trees are read to find the files it names and does not bring; and after
  `review-max-refused` (30; 0 for no cap) of an account's pushes for review and proposals were refused in an hour
  the next are refused before their pack is read (`GitReviewRefusals`), until the hour is over.
- **The answer** names the merge request by number and id, and its page when `git-server` `merge-request-url` is set
  (`/{repositoryPath}/-/merge-requests/{mergeRequestNum}`; also `{repositoryId}` and `{mergeRequestId}`). A full URL
  (`https://...`) is taken as given, so an application can name its pages on another host or under a mount; anything
  else is a path after the public URL.
- **Events.** The push is in the push log under `refs/for/<branch>`, and its commit, ref-update and post-receive
  events run as any push's (the ref is of type `other`). The merge request's own events are the same as for one
  opened by the service: `create#MergeRequest` runs, so the service ECA rules on it do, and webhooks get `opened`,
  then `synchronize` for each later push.
- **Through a service**: `commit#GitFiles` with `asProposal` ([Commits through Moqui](#commits-through-moqui)), and
  `propose#MergeRequest` itself, which is called with authorization disabled only and trusts that `headCommitId` is
  the caller's own commit.
- **Held text.** An application that holds what a new account sends sets `git-server` `review-start-hidden`: a
  merge request opened by a push for review or a proposal then starts hidden ([Reachability](#reachability)), so
  its commits are never read before the application has looked, and the application shows it
  (`set#MergeRequestHidden` with `hidden` false) from its handler of the `opened` event, at once or when a
  moderator lets it through. Without the setting the application may hide one from that handler instead.

### REST

The framework's REST for hosting is in the `moqui` root resource (`tools/service/moqui.rest.xml`), in OpenAPI at
`/rest/service.swagger/moqui.json` (plans/Dogfood.md F9, plans/archive/design-dev-aide.md F18). Every path is open to a
signed-in user (`MOQUI_API_GIT`, `MOQUI_API_HOSTING` in `ToolsSecurityData.xml`) and the services under it check the
repository's rights as they do without REST, so an access token (a login key) reaches what its account may; a
repository the caller may not view answers as one that is not there. Merge requests and pipeline runs are named by
their numbers in the repository (`!3`, run 12); the services behind them are `org.moqui.git.GitRestServices`, which
call `GitServices`, `GitReviewServices` and `GitCiServices`. The user groups of a branch rule are answered as
[Branch rules](#branch-rules) says: to who maintains the repository, and to others that one is set.

| Path under `/rest/s1/moqui` | Methods | Service |
|---|---|---|
| `git/{repositoryId}` | GET | `get#Repository`: path, default branch, archived, fork of, the caller's rights (`access`), clone URLs, the default branch's rules and push to review (`mergeRequests`), who keeps it (`keptBy`), the agreement for the caller |
| `git/{repositoryId}/cloneUrls`, `/branchRules`, `/tree`, `/compare` | GET | `get#GitCloneUrls`, `get#GitBranchRules`, `get#GitTree`, `get#GitCompare` |
| `git/{repositoryId}/blob` | GET | `get#Blob`: `get#GitBlob`, a file that is not text as `base64` |
| `git/{repositoryId}/refs` | GET, POST, DELETE | `get#GitRefs`; `create#Ref`, `delete#Ref` |
| `git/{repositoryId}/commits`, `/commits/{commitId}`, `/commits/{commitId}/diff`, `/commits/{commitId}/refs` | GET | `get#GitLog`, `get#GitCommit`, `get#GitCommitDiff`, `get#GitCommitRefs` |
| `git/{repositoryId}/commits/{commitId}/statuses` | GET, POST | `get#GitCommitStatuses`; `create#CommitStatus` ([commit statuses](#commit-statuses)) |
| `git/{repositoryId}/agreement` | GET | `get#AuthorSigned` |
| `git/{repositoryId}/writeCheck` | GET | `verify#Write`: what the application that keeps the repository says of an `operation`, before a client offers the control |
| `git/{repositoryId}/mergeRequests` | GET, POST | `find#MergeRequests` (`filter`: `mine`, `review`, `open`, `all`); `create#MergeRequest` |
| `git/{repositoryId}/mergeRequests/{mergeRequestNum}` | GET, PATCH | `get#MergeRequest`, `update#MergeRequest` |
| `.../mergeRequests/{n}/close`, `/reopen`, `/reviews`, `/merge` | POST | `close#MergeRequest`, `reopen#MergeRequest`, `submit#MergeRequestReview` (a body with `decision` `approve` needs `expectedHeadCommitId`), `merge#MergeRequest` |
| `.../mergeRequests/{n}/reviewers` | PUT | `set#MergeRequestReviewers` |
| `.../mergeRequests/{n}/diff`, `/approvals` | GET | `get#MergeRequestDiff`, `get#MergeRequestApprovals` |
| `git/{repositoryId}/pipelines/...`, `/jobs/...`, `/artifacts/...`, `/environments`, `/deployments/...` | | [Pipelines](Pipelines.md#rest) |
| `hosting/offer` | GET, with no credentials too | `get#HostingOffer`: what the server offers a client |
| `hosting/repository` | GET `url` | `resolve#RepositoryUrl`: the repository a clone, SSH or page URL names, as `get#Repository` |
| `hosting/mergeRequests` | GET | `find#MergeRequests` across the repositories the caller may view |
| `hosting/agreement` | GET | `get#AuthorSigned` |
| `hosting/gatewayKey`, `hosting/keyRevoke` | POST | `create#UserScopedKey` (a key for the LLM gateway, git or tasks alone: `scope`), `revoke#UserHeldKey` |
| `.../mergeRequests/{n}/threads` | GET, POST | `find#ReviewThreads` (`path`), `create#ReviewComment` (a new thread on a line, or a reply: `threadId`) |
| `.../mergeRequests/{n}/threads/{threadId}/resolve` | POST | `resolve#ReviewThread` (`resolved`, true by default) |

**Threads.** Line comments and review threads are an application's (Mantle's `get#ReviewThreads`,
`create#ReviewComment`, `resolve#ReviewThread`, and Smithy's posts with anchors): the framework keeps the merge request,
its reviewers, their reviews and its merge. Its REST reaches the threads through `git-server` `review-thread-service`
(interface `handle#GitReviewThread`: operation `find`, `comment` or `resolve`), called as the caller once the merge
request's gates passed, a write once the keeper allows `mergeRequest.comment` or `mergeRequest.resolveThread`; with no
service there are none (`threadsAvailable` false) and a comment is refused. The REST passes the path's merge request
and the caller's `threadId`; the service refuses a thread of another merge request as one that is not there. The offer's `rest.reviewThreads` says
which. A repository an application keeps is commented through the application's REST (Smithy's `comments`).

**The gates of the REST.** A caller who may not view a repository is told it is not there before the keeping
application is asked, so no keeper of a private repository is named. A merge request the application holds hidden
(`hiddenDate`) is not there for anyone but its author, in the same words as a number that is not there, and a
framework service's `No merge request <id>` is said as `No merge request !<n> in <repository>`. The keeper's check
allows only an explicit `allowed` true. One page of `find#MergeRequests` is at most `git-server`
`merge-requests-max-page` (100); one that names no repository (`hosting/mergeRequests`) looks in the first
`merge-requests-max-repositories` (500) repositories the caller may view, by id, and a caller who sees more names them
(`repositoryId`, `repositoryIdList`).

**What the server offers** (`get#HostingOffer`), to a caller with or without credentials: `baseUrl`; `user` (`signedIn`,
`username`: whether the caller's credentials were good); `git` (`httpsBase`, `httpsUrlTemplate` and `sshUrlTemplate`
with `${name}`, as a `myaddons.xml` location takes them, `sshHost`, `sshPort`, `pushToReview`, `mergeRequestRefs`);
`rest` (the paths above and the OpenAPI document); `signIn` (an installed app's sign-in: `appLogin`, `appToken`,
`appProviders`, `loopbackRedirect`, `keyRevoke`; [Logging in](#logging-in)); `gateway` (`enabled`, `url`: the LLM
gateway, `keyPath`: where a key for it alone is made, `requireClient`: whether the key needs an `LlmApiClient`,
docs/ai/Gateway.md); `agreement` (`path`, `decided`); `forks`; `pages` (a repository's pages for a person: none
here). `git-server` `offer-service` (interface `add#GitHostingOffer`, with the offer and the user, authorization off)
returns the offer as the application has it: its REST (`application`: `name`, `restBase`, and `pages`, the templates of
a repository's pages it keeps: `file` with `{repositoryPath}` or `{repositoryId}`, `{ref}`, `{file}` and `{line}`,
`commit` with `{commitId}`, `branch` with `{branch}`, absolute URLs on the server's own address, which the Dev AIDE's
"Open on the server" fills), the same templates in `pages` for the repositories this server's hosting keeps where the
application has pages for them (IronStone Projects' Code: `ironstone.projects.CodeServices.add#HostingOffer`, which
calls Mantle's first), its task source (`tasks`: `kind`, `path`, and a task app's paths), whether it makes forks, and
so on. With no application's pages, a client shows no "Open on the server".
It is asked for callers with no credentials too, so it gives no one's data.

**An application that keeps a repository.** A hosting application with rules of its own (Smithy's roles, confirmed
addresses, gate and conversation) names `git-server` `rest-write-check-service` (interface `check#GitRestWrite`; none by
default). It is asked, with authorization off, before each write on a repository through this REST, with `repositoryId`,
`operation` (`ref.create`, `ref.delete`, `commitStatus.create`, `mergeRequest.create`, `mergeRequest.update`,
`mergeRequest.close`, `mergeRequest.reopen`, `mergeRequest.reviewers`, `mergeRequest.review`, `mergeRequest.merge`,
`pipeline.run`, `pipeline.rerun`, `pipeline.cancel`, `pipeline.approve`, `job.retry`, `deployment.request`,
`deployment.decide`, `deployment.cancel`), `userId` and `mergeRequestId`,
and answers `allowed`, `message`, `application` and `restUrl` (its own REST for the repository). `allowed` false (or
`N`) refuses the write with `GitKeptByApplication: <message> (use <restUrl>)`; a service that fails refuses too. It is
also asked with `operation` `read` by `get#Repository` and `resolve#RepositoryUrl`, whose `keptBy` then names the
application and its REST, so a client goes there for that repository (the Dev AIDE does,
[Dev-AIDE](../tools/Dev-AIDE.md#group-servers)), and with `deployment.approver`, which is no write, whether it takes a
deployment's decision from the account `userId`, an approver by the framework's rule
([Pipelines](Pipelines.md#deployments)). An application answers allowed for the writes it lets through this REST
(it may run its own checks first), and false for the rest. Reads are not asked: the repository's authorization service
already decides who reads.

**The contributor agreement.** `get#AuthorSigned` answers whether an author (`authorUserId` or `authorEmail`, the
caller when both are empty) has signed a repository's agreement (docs/dev/Contributions.md), from `git-server`
`agreement-check-service` (interface `check#GitAuthorSigned`: `known`, `required`, `signed`, `message`, `signUrl`).
With none, or one that does not decide the repository, `known` is false, with the application that keeps it and its
REST, where a client asks next.

## Projects and tasks

In Mantle (`mantle.work.GitServices`, the rules of `mr-mantle/service/Work.gitecas.xml`, and the screens of
mr-marble), a project's Repositories tab links repositories to it (`WorkEffortGitRepository`), or makes a new one.
In a repository linked to a project:

| | Links |
|---|---|
| A task ID of the project as a word of a commit message (`PROJ-100023`) | the commit to the task (`WorkEffortGitCommit`). A word is looked up, so `UTF-8` never matches |
| A `Task: <workEffortId>` trailer | the commit to that task, in any project |
| A time after a task ID (`PROJ-100023 @2h`, `@1h30`, `@90m`) | where the project's organization has commits log time (`ProjectPolicy.commitTime`, off as shipped): the hours on the task, on the day the commit was written, once, when a push first brings it. Only for who pushed it when its author's and its committer's addresses are that of their account, who is told of it (topic `CommitTimeLogged`), and by the rules of any time entry of theirs; a merge, a revert and git's own squash message log none |
| A word before a task ID, or before several (`Fixes PROJ-12, PROJ-13`) | gives the tasks the word's status when the commit reaches the default branch. The words and their statuses are those of the organization of the task's project (`WorkCommitWord`, set in BOSS's Settings › Code); without any, `Fix`, `Close` and `Resolve` in each form complete and resolve the task (`WeComplete`, `WerCompleted`): only commits made after the repository was linked, only for who pushed it when they may change the task and its status flow has the move for them, and not where the project or its organization turned it off (`WstKeywordComplete`). A commit does so once, also after a rebase, and a revert does not, nor a word that the text denies (`don't fix PROJ-12`). Who pushed is told what was not done (topic `CommitCommandRefused`). A push or merge by an agent (`agentId`) changes no task: the user it works for is told |
| A branch named `PROJ-100023` or `PROJ-100023-login-fix` (its last path segment, or the part of it before a `-`) | the branch to the task (`WorkEffortGitRef`) |
| A tag named `<workEffortId>` or `<workEffortId>/<anything>`: `PROJ/v1.2.0`, `PROJ-MS-01/rc1`, `PROJ-100023/review` | the tag to that project, milestone or task; an annotated tag's message is read for task IDs as a commit's is |
| A tag named as a release's version, or `v` and the version (`1.4.0`, `v1.4.0`) | the tag to that release (`WetRelease` named so) of a linked project |
| A merge request whose source branch is named for a task, or whose title or description names one | the merge request to the task (`WorkEffortGitMergeRequest`); `Closes PROJ-12` there (a word that completes), or the project's `WstMergeRequestMoves`, completes it when the merge request merges |

Who merged is who called `merge#MergeRequest`, or who made the change (`GitUpdate`) that moved the target from a commit without
the merge request's head to one with it (`mergeUpdateId`), whichever change's event finds it merged. When that is not known, or they
may not sign in when the rules run, the merge changes no task. A change that merged it (a push, which shows nobody its page) completes
a task that the merge request names only when those who named it there, its author and who last changed that text, may change the
task too. Only a change that names no user, as a mirror's fetch does, is
nobody's.

Deleting a branch or tag ends its links (`thruDate`). The rules run on pushes, mirror fetches (so a repository hosted
elsewhere and mirrored here links too), imports and commits made through Moqui. Merge requests follow the rules of
`mr-mantle/service/WorkGit.secas.xml`, after the framework's review services: opened and edited ones link their
tasks (`link#MergeRequestItems`), an opened or ready one moves them to In Review when the project's
`WstMergeRequestMoves` is Y (`move#MergeRequestItemsToReview`), a merged one completes them (`complete#MergeRequestItems`) by the rights of who merged it, reviewers and authors are told (topics `MergeRequestReview`,
`MergeRequestUpdate`), and a failed check tells the commit's author (`CommitStatusFailed`). `create#TaskBranch` makes a
task's branch by the project's `WstBranchPattern`; review comments on a line are `CommunicationEvent`s with a
`CommunicationEventGitAnchor` (`create#ReviewComment`, `resolve#ReviewThread`, `get#ReviewThreads`). A task's Source tab links commits,
branches and tags by hand; its summary shows them, and the project summary the repositories and tags.
`Project/GitCommit` shows a commit: its message, people, parents, linked tasks, and each changed file's diff.

## Shared storage in a cluster

A `db` repository is rows of the database every cluster member shares, so it needs nothing in a cluster or behind a
front or edge node that balances requests over the members of a pool (git over HTTP carries no session cookie and goes
round robin; SSH goes by the client's address). A `local` or `remote` repository is a directory, of one node unless
`runtime/git` (and every `localPath`) is on storage every member mounts, which the conf says with `git-server`
`shared-storage="true"` (`git-server@shared-storage`).

A node is a cluster member when another member's heartbeat is live in `moqui.server.ClusterMember`, or it is set up to
be one (`cluster-member@base-url`, `cluster-member@transport`); once seen to be one it stays one until it restarts, though every
peer's heartbeat lapse, and an answer that could not be read is not kept. A thread with no context reads this and the
conf through the provider's own factory. On a member **without** shared storage:

- a new `local` or `remote` repository is refused (`GitNeedsSharedStorage`): the first write or `init#GitRepository`
  of one whose directory is not there yet, a mirror's first `fetch#GitRepository`, and a fork of a `local`
  repository. Use kind `db`, or set up shared storage;
- the ones it has are named at start, each in a warning, and keep working as they did (the node starts; failure
  tolerance): requests that reach another member for them fail there, and two members' copies would differ, so move
  them to `db` or to shared storage.

**With** shared storage every writer of an on-disk repository (a push, a ref write, a merge, a `git://` write,
`commit#GitFiles`, an import, a fetch of a mirror, the merge request heads, the steps of `gc#GitRepositories` that
rewrite it) takes the repository's lease, `moqui.server.NamedLock` with scope `GitLease` and key `repository:<repositoryId>`, and then the lock of
its own process (the lease first, so no writer holds the lock while it waits on another member), so two members never
write the same directory at once: one waits for the other, at most `shared-lock-wait-seconds` (120; then
`GitLeaseBusy`). A lease is one conditional `UPDATE` committed at once, renewed while held (scheduled by one thread of
the process, each renewal on a thread of its own, so one renewal the database holds does not lose the others; on
Postgres the renewal's clock read and update each wait at most a sixth of the lease's time, while on MySQL, whose
client cannot change an open connection's read timeout, they wait up to the datasource's `read-timeout` (600 s by
default) and the renewer marks the lease lost once it goes stale meanwhile; a lease let go within its first renewal
interval costs none; a lease marked lost is renewed no more, and its row is kept until it lapses at its time, so a write
that passed its check just before the loss has the rest of the lease's time as its margin)
and taken over once it lapses (60 seconds after a member that held it stopped); its times are the database's clock
(read by the statement its dialect takes, every 30 seconds; a read that fails keeps the offset last read, is warned of
and is tried again at the next use), so the members' clocks do not matter. Its holder
id is the process and 128 random bits. A lease is fenced: one whose renewal found another holder, or that went
unrenewed for nearly its time (a lost database connection, a long pause), is lost, and a writer checks its lease right
before what must happen under it (a ref update, a push's objects taken from quarantine, gc's deletes), renewing it on
the condition that the row still names it and has not lapsed; a writer that lost it stops with `GitLeaseLost` and
writes nothing. A lease taken again on its thread shares the first take, and the last of them let go releases it, on
whatever thread; a take again of one that was lost takes the lease anew in the database. A mirror's fetch stages the
remote's refs and checks its lease again right before its refs move, after the long network read. `fetch#AllGitRepositories` runs on one member at a time (`fetch-due`), and the pushes of a repository
to its push mirror take turns across the members (`push-mirror:<repositoryId>`).

What a member keeps in memory of an on-disk repository is checked against the disk on use rather than told of other
members' writes: gix reads the loose refs and `packed-refs` (by its modification time) at each read and looks for a new
pack on a miss, a branch's path index is brought to the head read then, and the commits the refs reach are read again
within two seconds. The `GitRepository` row of an open repository is forgotten when another member's write of it
reaches this one as the cluster's entity cache invalidation.

For every kind, a fork holds its source's lease until the fork's transaction ends, and `delete#GitRepository` marks
the repository going and looks for forks under it, so a fork on one member and a delete on another never leave a fork
whose source is gone (`GitHasForks`).

## Storage of db repositories

The `GitObject`, `GitRef` and `GitLfsObject` rows, and the content blobs, are in the content database
([Run-Deploy](../Run-Deploy.md#content-database)); a repository on disk has `GitLfsObject` rows too, and their
content [in its directory](#where-large-files-are). The `GitRepository` row and the rest of the hosting rows (updates,
merge requests, branch rules, LFS locks) are with the business rows, so a repository row and its objects are read with
queries of their own.

A `GitObject` row holds an object as a pack does (`storage`):

| `storage` | `objectData` |
|---|---|
| `zlib` | the zlib stream of the content |
| `delta` | the zlib stream of git delta instructions that make the content from `deltaBaseId`, an object of the same repository, at most `git-server` `db-delta-depth` (50) deltas from a whole one |
| `blob` | nothing: an object over `git-server` `db-large-object` bytes (8 MiB) is the [content blob](#content-blobs) `blobId` |
| empty | the content itself, as rows written before this format were; still read, and compressed by the next collection |

A push keeps the deltas the client sent, and its entries' compressed bytes, as they are (a commit or tag, and a delta
deeper than the limit, is stored whole); a large object is inflated into its content blob as the pack is read. A clone
or fetch copies the rows into its pack: a delta as `OFS_DELTA` when its base is in the pack (or `REF_DELTA` without
`ofs-delta`), as a delta against an object the client has in a thin pack, and applied otherwise; a content blob is
compressed into the pack a window at a time. Reads go a batch of rows at a time, a delta chain a level of bases per
query, and each object is checked against its id as it is decoded; `git-server` `db-cache-bytes` (64 MiB) of decoded objects
are kept for all repositories. `import#GitRepository` and `export#GitRepository` go through a pack as a push does.
`git-server` `db-write-format="raw"` writes rows in the old form, for a database an older version also reads.

`gc#GitRepositories` (the `gc_GitRepositories_daily` job, 03:30) collects each `db` repository, holding its lease
(`gcLeaseOwner`) so only one run rewrites its rows:

1. It marks what the refs reach, and what may still be needed: the tips of a change whose gitECA events have not run
   or whose pushers are read from them (`pushersLeftOut`), the old and new ids of the changes of the last `git-server` `gc-reflog-days`
   (30) days (a force push can be undone), and every row written or referenced again in the last `git-server` `gc-prune-days` (14) days. A ref that reaches a missing object stops
   the run: a damaged repository is never swept (`fsck#GitRepository` names what is wrong).
2. It deletes the other rows, deepest delta first, each only while it is still that old: a push that reuses an old
   object while the run goes refreshes its stamp, and keeps it.
3. It repacks while its time (`timeoutMinutes`, 60) lasts: the versions of each path, newest first, the newest whole
   and each older one a delta of a newer one when that saves a quarter of its bytes; rows of the old form compressed;
   chains deeper than the limit made shorter. Each new delta is applied and checked against the object's id first.
4. It lets go of the LFS objects no kept pointer names, uploaded before the cutoff, and records `objectCount`,
   `storedBytes`, `lastGcDate` and `lastGcResult` on the repository's state (`GitRepositoryState`). `dryRun` counts and changes nothing.

The same job repacks each `local` repository on disk, where each push leaves a pack and each `git://` write loose
objects, as `git repack -a -d` does. One with one pack and fewer than 100 loose objects is passed over. Under the
repository's writer lock it reads the refs and the roots above and lists its packs and loose objects; then, without the
lock, it writes what those roots reach into one new pack (packed deltas copied as they are) and moves it in, pack before
index, both forced onto the disk before what they take the place of is deleted. An unreachable object written in the
last `gc-prune-days` is kept loose with what it reaches; an object in a pack is as old as its pack (git's rule: git has
no time for each packed object), so one that is kept is written loose with its pack's time and ages from there. Under
the lock again it deletes only the packs and loose objects it listed (an index before its pack; one that cannot be
deleted is logged and the rest go on): a push or write since then stays, and a ref that moved onto an object it would
delete stops the deletes. A pack with a `.keep` file is left alone. The open repository is then forgotten, so the next
use opens the packs as they are. Its LFS objects are collected [by the same marks](#where-large-files-are).

The tools screen of a `db` repository shows its storage and runs a collection (a dry run by default) and the check.

Measured on embedded Postgres (debug build, `cargo test -p moqui-host --test it -- --ignored git_storage
--nocapture`):

| | Objects | Content | git's pack | Stored, imported | After a collection | Clone |
|---|---|---|---|---|---|---|
| mr-mantle's history | 13,435 | 195 MiB | 8.25 MiB | 8.37 MiB (1.02x) | 7.88 MiB (0.96x) | 3 to 5 s |
| mr-moqui's history | 11,404 | 160 MiB | 10.3 MiB | 25.6 MiB | 10.4 MiB (1.01x) | 2 to 3 s |
| 1000 `git://` saves of a 50 KB page | about 3,000 | about 49 MiB | | 2.72 MiB | 0.30 MiB | |

Before this format the rows held the content (the Content column). A 1 GiB file is stored as it is read (55 MiB/s)
and sent at about 270 MiB/s, the process's peak memory rising about 180 MiB; a 64 KiB range of it takes about 50 ms.

## Content blobs

Large content is a `moqui.resource.ContentBlob`, by the SHA-256 of its bytes, in `ContentBlobChunk` rows of
`resource-facade` `blob-chunk-size` (1 MiB) written a chunk per transaction: Git LFS objects of `db` repositories, their large objects, and
`dbresource://` files over 64 KiB. (An LFS object of a repository on disk is [a file](#where-large-files-are).) The same bytes are stored once; two uploads of them at once, or a crash halfway
(`ContentBlobUpload`), leave one blob and no stray chunks. A row refers to a blob by a relationship to `ContentBlob`,
and `gc#ContentBlobs` (`org.moqui.resource.ResourceServices`, the `gc_ContentBlobs_daily` job, 04:30) deletes the blobs no
row refers to and that were not written or referenced again in the last `resource-facade` `blob-gc-prune-days` (14) days.

File responses stream (`sendResourceResponse`, a screen's static files): a file over 256 KiB is read a window at a time
as the client takes it, on a thread of its own (at most `webapp` `transfer-workers`, 4, reading the database at once, fewer when the content pool cannot hold them), so
a slow download holds no request worker; a client that goes away is read no further, and a window still waiting for a
thread is not read. One `Range` of a GET is answered with `ETag` (a git file's blob id, a content blob's or a small
DbResource file's SHA-256) and `If-Range` (by strong comparison: a weak tag, such as a file on disk has, never
satisfies it), reading only the bytes it names from a file on disk, a content blob (a DbResource file over 64 KiB, a
`db` repository's object over 8 MiB) and a Git LFS object, at the branch head or at a `location#versionName`; a
`local` repository's object that is not in LFS (deflated in its object store) and a smaller `db` object are read whole
first. `ec.resource.getContentAddress` names what a reader pins a revision by (an LFS object's oid, a git object's id,
a content blob's SHA-256) with the strong tag its content is sent with, and `ec.web.sendPinnedResourceResponse`
(`web::send_pinned_response`) serves one `location#versionName` while it is still that content (else 409), with the
tag as its `ETag` and `Cache-Control: private` for `resource-facade` `pinned-max-age` (a day), for a reader that asks
for many ranges (a map archive). Only text types are
compressed. An upload is read as it arrives: a
file part over 256 KiB goes to a file in `runtime/tmp/upload`, and from there to its storage (a content blob, a git
object) as it is read; `webapp-list/webapp[webroot]/web-protection/requests@max-upload` (2 GiB) bounds it and `webapp-list/webapp[webroot]/web-protection/requests@upload-idle-timeout` (60 seconds) of silence
ends it.

## Large files (Git LFS)

git-lfs clients push and fetch large files at `/git/<path>.git/info/lfs` (the Batch API with the basic
transfer, and the locks API): `git lfs install`, `git lfs track "*.psd"`, then push and clone as usual. Over SSH,
git-lfs runs `git-lfs-authenticate`, which gives it that HTTPS endpoint and a token for an hour (`git-lfs-transfer` is
refused, so it does). An object's content is in the database or on disk, [as the repository is](#where-large-files-are), but a
repository has an object (`moqui.resource.GitLfsObject`) only once it was uploaded to it: knowing an oid does not reach
another repository's file. Uploads need the push rights of the repository, downloads view (with no credentials, on a
repository anyone may view: [No credentials](#no-credentials)); a lock needs push rights (and listing locks a
login),
and force unlocking another user's lock `delete`. The batch's actions carry a token signed with `git-server@lfs-token-key`
(generated and kept with the other secrets; `git-server@lfs-token-key-previous` still reads while it is changed) that says who the user
is, for 15 minutes, and each request is authorized again. Objects are at most `git-server` `lfs-max-object-size` (5 GiB).
A repository has at most `lfs-max-locks` locks (1000; one more is 409), and a locks or locks/verify page is at most
`lfs-locks-max-page` (100) whatever `limit` asks. An archived repository, or one being deleted, takes no object and no
lock, as it takes no push.

**A quota for uploads.** An LFS upload is not a push, so no pre-receive rule sees it. `git-server`
`lfs-upload-check-service` names a service (none by default; the interface is
`org.moqui.git.GitServices.check#GitLfsUpload`) that is asked before objects new to a repository are accepted, with
`repositoryId`, `userId`, `uploadBytes`, `objectCount`, `objectList` (each `oid` and `size`) and `stored`:

- by the batch API, once for a batch, with every object the batch would add (one already in the repository, and one
  over `lfs-max-object-size`, is not counted);
- by each upload, with that object, so a client that skips the batch is checked too;
- by a write of an LFS-tracked file through Moqui (a `git://` location, `commit#GitFiles`), with that file.

It runs as the user with authorization off, whatever errors the caller had before. An error it adds refuses the
request with 403 and the error's text (`upload declined: ...`), which git-lfs shows; for a batch the whole batch is
refused; a write through Moqui fails with it. A service that fails refuses as well. With a service named, an upload
needs a `Content-Length` (411 without), as git-lfs sends.

Uploads that run at once are each within a limit when they ask and can be past it together, so the service is asked a
second time once an object is the repository's, with `stored` true and `uploadBytes` 0 (the object is in what
`get#GitRepositoryUsage` counts by then); a refusal then takes the object back and answers 403. What a repository
keeps therefore never passes what the service allows, however many uploads run at once, and a service that adds
`uploadBytes` to the usage needs no change for it. The bound while uploads are in flight: each may hold up to
`lfs-max-object-size` of content not yet counted, and a refused upload's content in the database stays, as no
repository's, until `gc#ContentBlobs`; a file on disk is removed at once.

Moqui itself writes LFS files through `git://` locations: a file the `.gitattributes` of the branch head keep in LFS
(`filter=lfs`) is stored as an LFS object of the repository, and committed as its pointer; a read gives the
content, streamed for a response, and its size is the content's. A `.gitattributes` over 1 MiB, or with more than 10,000
lines on `filter`, is not read, as git leaves out one that is too large for it, and the log says so. A file already in
LFS still reads as its content, by its pointer; one written then is kept as an ordinary git object, and a page's commit of
it is not refused as kept in LFS. `setup#GitLfs(repositoryId, patterns)` adds the patterns to `.gitattributes` (images,
video, audio, PDFs, archives and PMTiles map archives when empty), and refuses when the file would then be past those
limits; a content repository gets them when it is made (`init#GitRepository` with `contentRepository`, the tools
screen's Content option, and the Content option of a project's new repository). A web site's images and their variants
(`convert#Image` writes an image and its sizes in one commit) can so live in a `db` repository, with their history, in
the database.

### Where large files are

**Have the directories of the repositories on disk in your backup before you upgrade a server to a version with this.** From
its first start on, new large files of a `local` repository go to the disk, into `runtime/git` or a directory of `git-server`
`repository-roots`, and no backup of the database holds them. Those that are in the database move to the disk each night, and leave
the database from 14 days after their move. A server that is taken back to the older version answers 404 for the new files, and
for the moved ones once they left the database.

| Repository | The content of an LFS object | Stored once for |
|---|---|---|
| `db` | The [content blob](#content-blobs) of its SHA-256 | the server |
| `local` | The file `lfs/objects/aa/bb/<oid>` in the repository's directory, the layout git-lfs has itself | the repository, and its forks on the same disk (a second name of one file) |

`GitLfsObject.storageKind` says it for each object: `disk`, or empty for the database. The row says it and not the
repository's kind, as a repository on disk may have objects of both while they are moved. `git-server`
`lfs-local-storage="db"` writes new content of repositories on disk to the database as before; what is on disk is still
read there.

- **Written whole or not at all.** Content goes to a temporary name in `lfs/objects`, is checked against its oid and size,
  forced onto the disk, and then renamed. An upload that fails, or is refused, takes its file away. A file that a stopped
  server left is removed by the collection after a day.
- **Room.** An object that would leave the disk fewer than `git-server` `lfs-disk-reserve-bytes` (1 GiB; 0: no such limit) free
  is refused before it is written. git-lfs is answered 507, and a write through Moqui, in Files too, fails with the words of
  the disk's error; the files before it are kept, and those that fit go on.
- **Missing or damaged.** A file that is gone, or has another size, is read from the database's copy while there is one, and the log
  says so. With none it is an error that says so when it is read (404 for it in
  a batch); lists still show it, and other files are read. The next upload of the same content puts it there again, or with
  `lfs-local-storage="db"` into the database: git-lfs is asked for it by the batch. One damaged without a change of its size is found by the check below; remove that
  file, and `git lfs push --all` from a clone that has it brings it back.
- **Collection.** `gc#GitRepositories` removes the objects of a repository on disk as it does for one in the database: those
  that no pointer names in what the refs reach (branches, tags, merge requests, forks) or in what the collection of git objects
  keeps (the reflog window, changes in progress, objects written lately, `.keep` packs), neither uploaded nor asked for by an
  upload in the last `gc-prune-days` (14) days. Each few are removed in the repository's turn, which pushes, writes
  and uploads take too, on every member of a cluster, after the refs are read again. A `dryRun` gives `lfsDeletedCount` and
  `lfsDeletedBytes` of what would go. A file deleted from a drive in git stays in the history of its branch, and so does its
  large file.
- **Check.** `moqui operator git-lfs check [REPOSITORY]` (`check#GitLfsObjects`) reads each object of either kind and names those
  that are missing, damaged or could not be read, those that a file names and nobody uploaded, and counts what the next
  collection removes. The service names them to who has the delete right on the repository; others with the update right get
  the numbers.
  `--sizes` does not read the content. Run it after a restore.
  Only this check and git-lfs at the client compare the content with its id. A file that was damaged and kept its size is read
  as it is, also while the database still has a good copy: the copy is read for a file that is missing or of another size.
- **Backup.** The database's backup has the rows and no file of a repository on disk, neither its git objects nor its large
  files. Back up `runtime/git` (and each of `git-server` `repository-roots`) by your own means, after the database each
  time: a file with no row yet is no harm, a row with no file is a missing object. No `moqui` command copies the large files
  of a repository: `export#GitRepository` and `import#GitRepository` carry git's objects only.
- **What was in the database.** A repository on disk had its large files in the database until this was built, and goes on
  reading them there. The job `move_GitLfsObjects_daily` (05:15) moves them, or `moqui operator git-lfs move` does at once
  (`--dry-run` counts them): one object at a time, written, checked, forced onto the disk and read back before its row says
  `disk`, so it may be broken off and run again. The database's copy is deleted by `gc#ContentBlobs` when nothing refers to
  it, `resource-facade` `blob-gc-prune-days` (14) days later at the earliest, and only after each file that took its place was
  read whole that night and is what its oid says. One that is missing or damaged is made anew from the copy, which then stays
  another 14 days, and the log says so. It runs by default, so that one backup of a
  repository's directory has all of the repository; pause the job, or set `lfs-local-storage="db"`, to leave them.
- **Room for the move.** It needs as much room on the repositories' disk as the large files in the database have bytes
  (`moqui operator git-lfs move --dry-run` counts them), beside what it leaves free: a tenth of the disk, at most 100 GB, and twice
  that when `runtime/db` is on the same disk, as the database needs room of its own and is not smaller until weeks later; never less
  than twice `lfs-disk-reserve-bytes`. `git-server` `lfs-move-reserve-bytes` sets another number of bytes. Where that is
  reached the move stops with a notice in the log and in its result. What was not moved is whole in the database, is read from
  there, and moves when there is room.
- **In a cluster** the directory is on [shared storage](#shared-storage-in-a-cluster), and so are its large files.

### When a disk is not there

A server may start before the disk of its repositories is mounted, or on a restore that is not through, and a disk may go away
while the server runs. What the database has of a
repository on disk (its head, its stored bytes, its updates, its large files, that it is a fork) says that it had content:

- It is refused (503 to git) while its directory is missing or empty. None is made in its place, and none that was moved
  away is written to. A repository of which nothing is recorded is empty, and its directory is made at its first use.
- An open repository is looked at each time it is asked for. When its directory is no longer the one that was opened, it is
  opened anew by these rules, and a request that is under way ends with an error: neither says that the repository is
  empty. A fork is refused while its parent's directory is away. Once the disk is back all goes on, without a restart.
- A wiki page, a chat file and a voicemail are not deleted while their storage cannot say whether the file is there, and a page
  stays in the search index.
- `gc#GitRepositories` collects nothing of it, neither git objects nor large files, and nothing of the repositories in its fork
  network. The same holds for one whose head's commit is not there, whose refs cannot be read, or that is empty in the place
  of one that was not.
- When two or more repositories under `runtime/git`, or under one of `git-server` `repository-roots`, are missing at once, the
  directory itself is taken to be missing: nothing in it is collected, no large file is moved to it, and no new repository
  is made in it.

The log has a line that begins with `Alert:`, and the nightly job fails, which the notice `ServiceJobError` tells its
subscribers. Mount the disk, or restore the directory from the backup; nothing else is to be done. For a repository whose
content is lost for good, delete it, or make an empty one in its place with `git init --bare` and push to it.

One case looks like this and is none: git itself changed the history in the directory (`git filter-repo`, or a `git reset` or
`git update-ref` with a prune after it), so the commit that the record has as the head is gone. The repository is read and
pushed to as before, but it is not collected, and the error names the missing commit. Push a change to its default branch, or write a
file of it through Moqui: that records the head it has now, and the next collection runs.

## Behind a front or edge node, and in a pool

The same in every topology: one node, a cluster behind a load balancer, a local node behind a front or edge node
([Run-Deploy](../Run-Deploy.md#a-local-server-with-an-edge-node)), several local nodes on one edge node, a pool of
cluster members an edge node balances, and an edge cluster.

- **What is forwarded.** A host in `terminate` mode ends its TLS on the edge node, which sends each request down the
  local node's link as HTTP/2, with the bodies streamed both ways: a clone, a push, an LFS object and a CI upload are
  never held whole on the edge node. The edge node bounds the member taking the request, each gap in a request body as
  it goes down (`<edge forward-idle-seconds>`, 120) and the wait for the answer's head once the body is all sent
  (`forward-head-seconds`, 3600), so an LFS PUT answered only once its object is stored is not cut off. The edge
  node's own `request-timeout` does not apply to a request it forwards (it cannot tell git at a public site's page URL,
  having no site rows); the local node applies its own, with git's exemption. A host in
  `passthrough` mode ends its TLS on the local node: the edge node pipes the connection's bytes. Git at a page's URL
  on a public-site host is rewritten to its `/git/` path on the local node, as without an edge node; the edge node
  sees the request as any other.
- **The client's address** arrives from the edge node: `X-Moqui-Edge-Client` on the link's down connection, which
  the local node believes only there (a client's own is removed), or a PROXY v2 header on a passthrough or SSH
  tunnel. The local node's web protection, its anonymous limits, the push log and the access checks see the client,
  not the edge node. Credentials are taken as over HTTPS when the edge node took the request over TLS.
- **The URLs.** `git-server` `public-url` (`git-server@public-url`) names the public URL clients use, the host on the edge
  node (`https://code.example.com`), not the local node's own address; with it empty, the request's own host is used (a
  proxy's `X-Forwarded-Host`, `-Port` and `-Proto` only from a proxy that `client-ip-header` and `trusted-proxies` believe),
  which is the same behind a terminate host. Git LFS over
  SSH needs `public-url`: an SSH session says nothing of the web address, so `git-lfs-authenticate` is refused with a sentence
  that names the setting while it is empty. Leave `ssh-server@public-host` and `ssh-server@public-port` empty behind an edge node:
  the clone URLs then name the edge node's SSH tunnel to this node, as its offer says (its public name, and the
  pairing's own SSH port, an `EdgePort` row, else `edge@ssh-tunnel-port` while it is the one active pairing). With a
  front pairing and an edge pairing (edge members behind a front, which bind no tunnel ports) they name the front's.
  Set them when clients reach SSH another way. `<git-ci server-url>` is for runners: [Pipelines](Pipelines.md#behind-a-front-or-edge-node-and-in-a-pool).
- **A host that refuses the framework's routes** (`root-screen` `framework-routes="refuse"`, a site of its own) still
  serves `/git/` (smart HTTP and LFS), git at its pages' URLs when it is a public site's host, and `/ci/runner/`, each
  behind its own authentication and the web protection's checks; every other route of the host is Not Found there
  (`moqui_core::web::reserved`, which scripts read as `ec.web.reservedPaths`).
- **The SSH tunnel.** The edge node pipes each connection to its SSH tunnel port down the link to the local node's
  SSH server (`ssh-server@enabled` there, on by default), which needs no open port of its own: the local node confs keep it
  on `127.0.0.1` (`runtime/conf/edge/MoquiLocalConf.xml` and the others). `edge@ssh-tunnel-port` goes to the one active pairing, or
  a pairing's own port (System › Edge Clients › Ports); it opens, closes and moves while the edge node runs, and its offer
  names it while it runs (plans/archive/Runtime-Config.md RC8). At most `<edge ssh-tunnels>` (256) connections per port at
  once. A client that a pairing's shared ban names is refused on that pairing's tunnel ports as on its hosts.
- **Web protection.** The edge node applies its own rules before a request goes down, and the local node applies its
  rules to the client's address after. A ban the local node starts (a client failing to log in) is told up to the
  edge node, which refuses that client for that pairing's hosts and tunnel ports. CI runner requests, and a job's
  fetch, with a token found good are counted per token ([Pipelines](Pipelines.md#behind-a-front-or-edge-node-and-in-a-pool)).
- **In a pool or a cluster** (a load balancer, or an edge node's pool, which sends an LFS request or an SSH
  connection to any member and after a failover to another): every member has the same `ssh-server@host-key`, or clients
  are told the host key changed, and the same `git-server@lfs-token-key`, or a member refuses the tokens another issued
  ([Run-Deploy](../Run-Deploy.md#requirements)). A member whose SSH host key differs from a live member's warns at
  startup. `db` repositories are in the shared database. `local` and `remote` repositories are allowed in a cluster
  only with the conf setting that says `runtime/git` is on storage every member mounts; without it they are refused.

## Limits

- `git-any-account` is one switch for the server: it cannot be on for one host or one repository. An account that
  may view nothing still logs in over SSH (to the terminal client, as every account does). The session shares are
  per node.
- Blame follows no renames and reads no `.gitattributes`; it holds a service thread for up to `blame-max-seconds`.
  An archive is built whole before it is served and is a file on one node; names that differ only in case are not
  refused, and unpack over each other on a file system that ignores case. Neither is capped by client: the page
  that offers them rate limits its route.
- A push or write that had read the repository's row and was storing when `delete#GitRepository` marked it can
  leave rows after the delete's second pass, on another node; they are of an id that names nothing, and go when
  the delete is run on a repository made with that id, which is one more reason not to reuse ids.
- `packBytes` is the pack's size, not what a `db` repository's rows will take (close: the rows keep the pack's
  compressed entries). `delete#GitRepository` on MySQL deletes a `db` repository's objects a delta depth at a time.
- Usage of a `local` repository walks its directory on each call; ask for many of them rarely.
- Anonymous read is over HTTP only, and is fetch and LFS download only; the `get#Git*` services and an application's
  pages decide for themselves what a visitor with no account sees (they ask the same check).
- A repository's id must itself be a path of one segment to be reached by a git URL
  ([Repository paths](#repository-paths)); one that is not needs a `repositoryPath`.
- Paths have no owners in the framework: the application decides who may rename and when a left path may be taken.
- `anonymous-max-concurrent` is per node, as the git pool is, and is read when the node first serves such a request.
- A merge reads no `.gitattributes` (no merge drivers, every file merged as text unless it is binary); revisions
  are names and ids with parent steps (`main~1`, `main^2`), not git's other expressions ([Revisions](#browsing)).
- Forks: a `remote` mirror is not forked, an archived repository is not forked, and a fork is of its parent's
  kind. A parent with forks is not deleted, and its objects are never made a fork's own. A `local` fork needs its
  parent's directory where it was relative to its own; git itself does not follow a relative alternate of an
  alternate, so a fork of a `local` fork is read by the server and not by `git` run in its directory. A `db`
  fork's LFS rows are not swept by a collection. A detached merge request is not attached again. The fork and
  delete checks are under the repository's cluster lease (`shared.rs` `repository_lease`), so two members do not
  fork and delete one repository at once.
- The read services that take a revision also take `includeHidden`, honoured with authorization disabled only:
  `get#GitLog`, `get#GitCommit`, `get#GitCommitDiff`, `get#GitBlob`, `get#GitTree`, `get#GitCompare` and
  `merge#GitRefs`; blame and archive do not.
- Reachability: what a push may name is the files of the commits it builds on and of the ref values it may read,
  not of their history, as a git client sends; a client that leaves out an object only an older commit has is
  refused, and so is a push for review that names a file more than `review-max-trees` trees into a very large
  branch. A tag object is named only when a readable tag names it. The set of reached commits is kept per node; after
  `set#MergeRequestHidden`, a collection that released commits or a delete, the member tells the others once its
  transaction commits (cluster topic `git-reach`), and each forgets its set; one that missed the message (its
  transport was down) answers from its set for two seconds at most. A repository that has held a
  hidden merge request no longer answers a user with the update right for the commits a deleted or forced branch
  left (`reviewHiddenDate`; an administrator who knows its store holds nothing held may clear the field). A commit
  pushed for review is in the store for the moment between its push and its merge request's row, so a server
  that holds such text sets `review-start-hidden`, with which no commit is read by id but through a ref.
- Push to review: a v0 client does not see `refs/merge-requests/*` by name. The caps count packs as sent, per node's
  clock, and a push refused after its pack came in still counted nothing toward the bytes; it counts as a refusal
  (`review-max-refused`). The `GitReview` counter in `moqui.server.BucketCounter` commits at once. All members count
  the refusal for the UTC hour even after a restart. Expired counters are removed by cleanup. A user who may
  push is not limited by these, but for `push-max-commands` and `push-max-request-bytes`. A push recorded and cut
  short by a restart is logged as not made, though its merge request may have its head. `review-push` is one switch
  for the server. A proposal of `commit#GitFiles` is always made on the branch's head, replacing the merge request's
  earlier head rather than adding to it.
- `get#GitCommitPushers` knows the first user whose change brought a commit to the repository, not who wrote it;
  a commit a fork already had is the user's who brought it to this repository (opened the merge request, or pushed).
- Error codes are a prefix of the error text ([Error codes](#error-codes)); refusals with no code in the table have
  none.
- The framework's rules make a `GitUpdate` of every `git://` write (a wiki save), to keep merge requests and webhooks
  current.

- A push mirror pushes over SSH only, deletes no ref on the mirror, and sends no LFS objects.
- A push made directly to a `local` repository's directory on the host runs no gitECA rules.
- `gc#GitRepositories` repacks a `local` repository into one pack without delta compression of its own: deltas the
  pushes sent are kept, and objects written through Moqui are packed whole (run `git gc --aggressive` in the
  directory for more).
- `local` and `remote` repositories are on one node's disk: in a cluster send `/git` and SSH to that node, or share
  the directory, which has their LFS objects too. `db` repositories and content blobs are in the database, for every node.
- A `remote` mirror does not fetch the LFS objects of the repository it mirrors.
- SHA-1 only; no partial clone, signed pushes (`push-cert`), `report-status-v2`, the dumb HTTP protocol, or LFS
  transfer adapters other than basic.
