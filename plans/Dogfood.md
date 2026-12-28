# Dogfood: the Moqui project's infrastructure on MR Moqui

Status, Dec 4, 2026: DG0 to DG8 and DG10 are built (Nov 13–14, 2026), and DG11 to DG14 (Dec 4), each with its **Built**
note in [§13](#13-phases), and DG9 G, the generic group server (Dec 4). Open: DG9 H, rehearsals on a staging instance
against real services, deferred Dec 4 to a Linux host (the user's call: not on the Mac this was built on), and DG9 C,
moqui.org's cutover checklist, both the user's. Written Nov 11, 2026 as research and
plan; reviewed against the code Dec 4, 2026. The decisions are in [§0](#0-decisions); the user made or confirmed most of
them on Nov 11, in two rounds (each row says so), and the rest are this plan's choices, each with its reason. The
questions are in [§16](#16-risks-and-open-questions). The page-by-page design of the app is `pass/plan/design-smithy.md`
(DG0), what is built of it is `pass/plan/implementation-smithy.md`, and the Dev AIDE's part is [design-dev-aide
§21](archive/design-dev-aide.md#21-dev-aide-with-a-group-server).

The Moqui project runs on other people's software today: GitHub for the repositories, Issues and pull requests, and
for the `moqui-site` repository that holds the web site; Discourse for forum.moqui.org; Google Groups for the mailing
lists; and almost no CI. This plan moves all of it to mr-moqui, at moqui.org, on our own software and on cloud
infrastructure we run (the provider is not chosen). It expands the user's notes of Nov 11, 2026:

1. **A git hosting app in mr-pass**, with groups and repositories, public and private, as GitHub and GitLab have. It
   is the landing app of moqui.org and it includes the forum's screens, so that a group, and perhaps a repository, has
   its forum.
2. **The `moqui` group** is the server's home group. Other groups host third-party open source components.
3. **The mailing lists** move to the forum of the `moqui` group, and Discourse's forum to the same place.
4. **GitHub becomes a mirror**: the repositories are pushed to it from the git server at moqui.org. Issues and pull
   requests move.
5. **CI** is built and run by us: builds and tests on a push and before a deploy, in an outside environment started
   through an API for containers.
6. **The web site** is no longer only an information site: it is the one place for the project.

Moqui's own needs come first, and the apps are general: a dev shop that runs Moqui uses them inside the company. That
is the **group server** of [Run-Deploy](../docs/Run-Deploy.md#dev-instances-with-a-dev-group-server), a production
instance that hosts a team's repositories, work items and LLM gateway for its dev instances. moqui.org is a public one.

Most of the hosting core is built already ([§2](#2-what-is-there-today)), so this is a plan of gaps
([§3](#3-gaps)), not of a new system.

Paths: `git/` is `crates/moqui-git/src/`, `host/` is `crates/moqui-host/src/`, `core/` is `crates/moqui-core/src/`,
`fw/` is `runtime/components/base/framework/`, `mantle/` is `runtime/components/addon/mr-mantle/`, `pass/` is
`runtime/components/addon/mr-pass/`, `boss/` is `runtime/components/addon/mr-boss/`. Every other path is relative to this
repository.

Contents: [0 decisions](#0-decisions) · [1 what moves](#1-what-moves) · [2 today](#2-what-is-there-today) ·
[3 gaps](#3-gaps) · [4 topology](#4-topology-and-deployment) · [5 Smithy](#5-smithy) ·
[6 forum and lists](#6-the-forum-and-the-mailing-lists) · [7 the site](#7-the-site) · [8 CI](#8-ci) ·
[9 GitHub](#9-github) · [10 contributor agreement](#10-the-contributor-agreement) · [11 Dev AIDE](#11-dev-aide) ·
[12 framework changes](#12-framework-changes) · [13 phases](#13-phases) · [14 tests and docs](#14-tests-and-docs) ·
[15 later](#15-later) · [16 open questions](#16-risks-and-open-questions)

---

## 0. Decisions

| # | Decision | Why |
| --- | --- | --- |
| D1 | moqui.org is one production instance, a cluster later, with mr-mantle, mr-pass and mr-boss: a **public group server**. Smithy's first version runs where the git data is, not as a remote PASS frontend. | A remote PASS host has no `/git` and no git rows. One server is the least to run, and Run-Deploy's group server is this shape already. |
| D2 | The app is **Smithy**, a PASS app in mr-pass. Its rules and entities are in mr-mantle (`mantle.smithy`), on the PASS pattern: registered in `PublicApps.js` and `Apps.js`, pages calling `pass.Facade.call#Operation`, public accounts with roles in data, and 404 for what a caller may not see. It needs Mantle, not BOSS. | Decided with the user, Nov 11, 2026 (the app and its name; "Forge" is overused). Public-facing apps go in mr-pass and internal ones in mr-boss (`boss/plan/impl-projects.md` §9.4). |
| D3 | The framework stays the git host. Anonymous read, repository paths, forks, push-to-review, push mirrors and the CI engine go in `moqui-git` and the framework. Smithy and Projects' Code share what is underneath, and neither depends on the other. | It is [design-dev-aide](archive/design-dev-aide.md#0-decisions) D7's rule. BOSS Projects' Code gets each of them too, and a dev shop with BOSS alone is served. |
| D4 | `repositoryId` stays the key. A unique `repositoryPath` (`moqui/mr-moqui`) is what URLs carry: `/git/<path>.git`, SSH `<path>.git`, and pages at `/<group>/<repo>` with `/-/` before a section (`/moqui/mr-moqui/-/issues/12`). The page URL itself clones. | Rows that name a repository keep their ids, and a rename or a transfer changes one field. `/-/` keeps a repository's name from colliding with a section's, as GitLab does. |
| D5 | Visibility is public, members or private, on a group and on a repository, and a repository is no wider than its group. Roles (Owner, Maintainer, Developer, Reporter, Guest) are membership rows on a group, inherited by its subgroups and repositories, or on one repository. One Mantle check gives a repository's rights from those rows and from project roles. | PASS roles live in data, never in user groups (`pass/plan/design-forum.md` §5.1). The git server and the pages must agree, so there is one check (`mantle.work.GitServices.check#GitRepositoryAuthz` today). |
| D6 | An issue is a Mantle work item: a task of the project linked to the repository or the group. Smithy shows the public projection of it (public items, outward messages). BOSS Projects, when it is loaded, is the maintainers' view of the same rows. An issue may be filed confidential: any account files one, and only the owners of the repository or the group read and edit it. | Decided with the user, Nov 11, 2026, confidential issues with it. The tracker, its links to commits, branches, tags and merge requests, and its import exist; a second tracker would repeat them. |
| D7 | Contributions come by a fork or by push-to-review: a push to `refs/for/<branch>` opens a merge request with no fork. "Merge request" is the one term. | Decided with the user, Nov 11, 2026. People from GitHub expect forks, and a third party wants its own copy. Push-to-review is the least work for one patch, and for an agent. The term is the framework's and Projects'. |
| D8 | The conversation of an issue or a merge request uses the forum's post engine: revisions, reactions, watch levels, mail with reply by email, the review queue, trust levels and the spam rules. Markdown becomes an authoring format beside rich text. | Confirmed by the user, Nov 11, 2026: reuse and share what the forum has. A public tracker needs all of the forum's moderation and mail, and `ForumPostRevision` has `sourceFormat` and `sourceText` already. How a topic belongs to a work item is the design's (question 3). |
| D9 | A site has one forum. A group has a category in it, and a repository may have a subcategory. Forum pages render inside the group's or the repository's shell, by a scope and a link base. A mailing list is a category in mailing-list mode. | Categories are a tree within one site already, and a parent is an access ceiling. One forum keeps one search, one account and one set of mail preferences. |
| D10 | CI is an engine in the framework. A pipeline is a file in the repository, `ci.xml` with an XSD. gitECA rules queue the runs. Results are `GitCommitStatus` rows. A job never runs on the server: it runs in a container or a VM that lasts for the job, started through an `InstanceHostType` driver. | The branch rules' `requiredStatusContexts` gate merges on statuses today, so nothing new gates. An XML file with an XSD gets the Dev AIDE's schema editing and `moqui check`. Code from a merge request is untrusted. |
| D11 | A repository that is a Moqui component and has no `ci.xml` gets a built-in pipeline: a runtime with the framework and the component's dependencies, `./moq test <component> --junit`, and the component's regression budget. | Every component is tested the same way ([Build-Test](../docs/Build-Test.md#the-two-suites)), so a third party's component and a dev shop's are checked with no file written. |
| D12 | The GitHub mirror is our own push client in `moqui-git`, over the pkt-line and pack writing code the server has. Every issue and pull request is imported, open and closed, and GitHub is then closed to new ones. | gitoxide has no push, and a `db` repository has no directory for a spawned `git`. The import was decided with the user, Nov 11, 2026: one searchable record, and an importer a dev shop moving in can use. |
| D13 | The contributor agreement (`AUTHORS.md`, [Contributions](../docs/dev/Contributions.md)) is a computed status of every merge request, which the branch rule requires. A setting of a group, off by default. | The check is done by hand with `gh` and `git log -S` today. A dev shop has no such rule. |
| D14 | Smithy never runs code and has no working tree. It does edit text: a file is edited on its page and saved as a commit, to the branch where the account may push, else as a merge request ([§5.7](#57-editing-a-file-on-its-page)). | Decided with the user, Nov 11, 2026: an edit on the fly with a commit is very useful. The commit goes through the hosting services and their checks, as a push does, so review and CI see it. What runs code is the Dev AIDE on a dev instance and a CI runner (design-dev-aide D22). |
| D15 | The site is Smithy. The home group's page is the landing page of moqui.org, the documentation is rendered from the repositories' `docs/` at a branch or a tag, and news is a forum category until the Publishing app. | The documentation is in the repositories now, and it is versioned with the code. One app, not a site to keep beside it. |
| D16 | moqui.org keeps its repositories as `db` repositories, in Postgres. | Decided with the user, Nov 11, 2026: the data stays in one place, so a backup, a restore and a copy of the instance are the database's. A cluster needs `db` too. |
| D17 | Every post needs an account with a confirmed email address: an issue, a comment, a merge request, a review, a forum post, a push, a message to a list. Nothing is posted for an address that is not an account's. | Decided with the user, Nov 11, 2026. It is the forum's rule for local registration already, and the first defence against spam. |
| D18 | Smithy has no moderation of its own. What a public account writes goes through one moderation layer, the forum's in Mantle today, by a target type and a scope that do not name the forum ([§6.4](#64-moderation-and-spam-one-layer)). What mail has in place joins it here; a wider framework for internal mail and chat is later and not this plan's. | Decided with the user, Nov 11, 2026: the forum's moderation is the start of a larger spam and moderation framework, so it is built to be shared now. |
| D19 | Servers and runners start on the standard Docker and Podman interfaces, with images built from the files in `podman/`. Kubernetes, AWS and other providers' APIs are later. | Decided with the user, Nov 11, 2026. Any machine with Docker or Podman will do, so the choice of provider does not shape the software. |

---

## 1. What moves

| Today | Lands in | The old place |
| --- | --- | --- |
| GitHub repositories of the `moqui` organization (the mr-* repositories of the [README](../README.md#applications), the Java ones, `moqui-site`) | Hosted repositories of the `moqui` group ([§5](#5-smithy)) | A push mirror, read only ([§9](#9-github)) |
| GitHub Issues | Work items of each repository's project, with their numbers ([§5.5](#55-issues)) | Closed to new issues, each with a link to its new place |
| GitHub pull requests | Merge requests, with their commits, reviews and line comments ([§5.6](#56-merge-requests-forks-and-push-to-review)) | A pull request template that points to moqui.org |
| GitHub Actions, where a repository still has a workflow | Pipelines ([§8](#8-ci)) | Removed |
| `moqui-site`, the web site | The `moqui` group's home, Docs and Releases ([§7](#7-the-site)) | Old URLs redirect |
| Discourse, forum.moqui.org | The site's forum, by the importer that is built ([§6](#6-the-forum-and-the-mailing-lists)) | Old URLs redirect (`ForumLegacyUrl`) |
| Google Groups mailing lists | Forum categories in mailing-list mode ([§6.3](#63-the-mailing-lists)) | Archived read only, with a last message that names the new address |
| `moqui-board@googlegroups.com`, where security reports go ([Attack-Surface](../docs/security/Attack-Surface.md)) | Confidential issues, and `security@moqui.org` ([§5.5](#55-issues)). moqui.org has no mail server today; DG9 gives it one | The docs name the new address |
| The contributor agreement check, by hand | A status of each merge request ([§10](#10-the-contributor-agreement)) | |

What is in each of these (the repositories and their sizes, the counts of issues and pull requests, the lists and
their members, the Discourse plugins in use, the site's pages and URLs) is DG0's inventory. This plan does not guess
them. DG0 named the tables (design-smithy §18.1, I1 to I5) and left them empty; they are filled in DG9 C.

---

## 2. What is there today

| Area | What exists | Where |
| --- | --- | --- |
| Git server | Clone, fetch and push over smart HTTP and the built-in SSH server (protocol v2, shallow clones, LFS), on gitoxide's objects and packs with a protocol layer of our own. Repositories are `local` (bare, on disk), `db` (rows, in the backup) or `remote` (a read-only mirror, fetched on a schedule). | `git/server/` (`upload.rs`, `receive.rs`, `pack_in.rs`, `pack_out.rs`, `pktline.rs`, `lfs.rs`), `host/git_http.rs`, `host/ssh/git.rs`, [Git-Hosting](../docs/interfaces/Git-Hosting.md) |
| Hosting | gitECA rules on pushes and fetches, branch rules (required approvals and status contexts, merge methods), merge requests with reviewers, merge by commit, squash, rebase or fast-forward, compare, archive, webhooks signed as GitHub signs them, and commit statuses in GitHub's shape for outside CI. | `git/hosting.rs`, `merge.rs`, `rules.rs`, `events.rs`, `git/service/hosting.rs`, `fw/entity/ResourceEntities.xml` (`GitRepository`, `GitMergeRequest`, `GitBranchRule`, `GitCommitStatus`, `GitWebhook`) |
| Access | A repository is an artifact, `AT_GIT_REPOSITORY`, with view, create, update and delete. Mantle's check gives the rights by project role. Keys are `UserSshKey` rows and tokens are login keys. | Git-Hosting "Access"; `mantle/service/mantle/work/GitServices.xml` |
| Code screens, internal | Repositories, Files, Commits, Branches, Tags, Activity, Settings, Compare, CommitDetail, merge requests with reviews and line comments, Git access. For internal users, and read only for a client. | `boss/screen/Projects/Code/`, `boss/plan/design-projects.md` §7 |
| Work items | Tasks, milestones, releases, labels (`WorkEffortCategory`), Requests. Commits, branches, tags and merge requests link to them by key, by `Task:` trailers and by `Fixes`. A CSV import with a GitHub preset. | mr-mantle `WorkEffort*`, `mantle/service/Work.gitecas.xml`, `WorkGit.secas.xml`; `boss/plan/design-projects.md` §5 |
| Forum | Categories, topics, tags, Q&A, polls, private conversations, trust levels, a review queue, watch levels, digests and mailing-list mode, reply by email, RSS, and a Discourse importer with redirects of the old URLs. Anonymous reading works without JavaScript. S1 to S3 are built. | `pass/screen/Forum/`, `mantle/service/mantle/forum/`, `pass/plan/design-forum.md`, `implementation-forum.md` |
| Public sites | A `public-site` in the conf binds a host to a site with a mount for each app. Public accounts register, are invited, and sign in with a second factor or through a provider (GitHub among them). | `core/screen/public_site.rs`, `pass/docs/Deployment.md`, `mantle/entity/public/PublicEntities.xml` |
| Mail | An SMTP listener that can take port 25 itself and check SPF, DKIM, DMARC and ARC; mailbox polling; email ECA rules; signed outbound delivery. | `host/smtp.rs`, [Mail-Inbound](../docs/interfaces/Mail-Inbound.md) |
| Containers | Services that create, start, stop and remove a container through the Docker Remote API, with `InstanceHost` and `InstanceHostType` rows that name a host type's services. A container image of the server. | `fw/service/org/moqui/dev/InstanceServices.xml`, `fw/entity/ServerEntities.xml`, `podman/` |
| Tests | `moqui test --workers N` runs specs in N processes, each with its own database, and writes JUnit. | [Build-Test](../docs/Build-Test.md) |
| Deploy | A component is fetched from git, previewed and deployed live, on one server or a cluster. | [Component-Deploy](../docs/tools/Component-Deploy.md) |
| Dev AIDE | Working trees through the `git` command, Publish, the task panel over a Mantle or a `moqui-rest` source, a shared mode. On Nov 11 it had no merge request, review or check screens, and a working tree did not know its hosted repository; since Nov 14, 2026 ([§11](#11-dev-aide), design-dev-aide P11 to P13) it has a connection to a group server, the hosted repository of a working tree, merge requests, review threads and checks in the Workspace, the agreement's warning and Sign, the `hosting` tool and worktrees for agents. | [design-dev-aide](archive/design-dev-aide.md), [Dev-AIDE](../docs/tools/Dev-AIDE.md) |
| Group server | A production instance with BOSS that hosts a team's repositories, work items and LLM gateway. | [Run-Deploy](../docs/Run-Deploy.md#dev-instances-with-a-dev-group-server) |

---

## 3. Gaps

What was missing on Nov 11, 2026, and where each gap stands on Dec 4. Most are closed by the phases of
[§13](#13-phases); what is open is marked **Open**.

**Framework** (each is an item of [§12](#12-framework-changes))

- A request with no credentials always got 401 (`git/server/mod.rs`), so a public repository could not be cloned
  anonymously. Closed: F1, DG1.
- A repository's address was one path segment, its `repositoryId` (`host/git_http.rs`), with no groups. Closed: F2
  and Smithy's groups, DG1.
- `SSH_GIT` is granted to ADMIN and BOSS's groups. A public account has only the automatic `ALL_USERS`, and a
  permission granted to `ALL_USERS` counts only with a membership row, so a public account could not use git over SSH.
  Closed: F3, `ssh-server@git-any-account`, DG2 (the grant itself is unchanged).
- No forks: a merge was between branches of one repository. Closed: F4, DG4.
- No push to another server. Closed: F6, push mirrors, DG8.
- No CI: statuses were posted by outside CI, and webhooks started it. Closed: F7 and F8, DG5.
- REST had the commit statuses only. Closed: F9 (Nov 14), merge requests, reviews, threads, pipelines and jobs in
  `moqui.rest.xml`. **Open**: REST for deployments (DG13).
- No ACME client: certificates came from outside, into `runtime/cert`. Closed: F10.
- **Open**: content blobs are in the database only, and build artifacts and caches with them (F11, when their size
  asks for it).
- **Open**: no code search (F12, later).

**Mantle**

- No group or repository membership other than project roles. Closed: DG1.
- No public projection of work items. Closed for the public: `mantle.work.PublicProjectionServices`, DG3. The Client
  portal that shares it (`boss/plan/impl-projects.md` §9) is still a plan.
- The forum's `PublicDiscussionLink` knew a product, an article and a case. Closed: issue (DG3), merge request and
  release (DG6, DG7).
- `List-Id` was one per site (`mantle/service/mantle/forum/DeliveryWorker.js`). Closed: a list's own, DG6.
- The forum's moderation knew a post, a topic and an account as targets. Closed: repository and group, DG6.
- A post that came by mail did not bring the gateway's spam verdict to review. Closed: DG6.
- No importer of an mbox, nor of GitHub's issues and pull requests. Closed: `importMbox` (DG6), the GitHub importer
  (DG8).
- **Open**: the Discourse importer was rehearsed on a made-up backup only (DG9 H).

**mr-pass**

- No app for code, and no Account screen for SSH keys and access tokens. Closed: Smithy (DG1 to DG7), Account › Git
  access (DG2).
- Forum pages built every link from the forum's own base (`pass/screen/Shared/View.js`). Closed: a scope and a link
  base, DG6.
- Members wrote rich text only. Closed: Markdown as an authoring format, DG3.
- No landing or documentation pages other than a Shop's. Closed: DG7.

**Dev AIDE**: [§11](#11-dev-aide), built.

**Operations** (**Open**, DG9): a provider, a server, backups off the machine, mail reputation for a new sending
domain, monitoring, and a restore that has been tried.

---

## 4. Topology and deployment

How moqui.org is deployed is not decided, and the work does not depend on it: whether it sits behind a front node or
an edge node ([Edge-Node2](archive/Edge-Node2.md)), on one node or a cluster with pools, is open (the user's direction, Nov 14,
2026). Everything here is generic framework and app functionality that works in every supported topology; what
follows sketches one node to fix scope, not a deployment. Decided with the user the same day, for clusters and pools:
`local` and `remote` repositories need storage every member mounts (`git-server shared-storage`, else refused); a host
that refuses framework routes still serves git, LFS and the CI runner paths; CI runner requests are limited per token,
not per address; the reserved first path segments are one framework list that the apps read.

**The public group server.** One production instance (Maximal) with mr-mantle, mr-pass and mr-boss:

```
 visitors, members   https://moqui.org      Smithy at /, Forum, Account      PASS public site
 git clients         https /git, ssh        hosted repositories              framework
 maintainers         https://moqui.org/qapps  BOSS Projects, System, Monitor  internal accounts
 dev instances       git, /rest, /llm       a group server, as Run-Deploy's
 runners             containers or VMs      started by the server, they call back over https
 GitHub              push mirror            from gitECA, queued
```

It is a new row of Run-Deploy's topology table and a section beside "Dev instances with a dev group server", written
when DG9 builds it. A cluster comes when one server is not enough: Enterprise, `db` repositories, and `/git` and SSH
on every member.

- **Repositories** are `db` repositories (D16): objects, refs and LFS files are rows and content blobs of the content
  database ([Run-Deploy](../docs/Run-Deploy.md#content-database)), with the issues, the forum, run logs and artifacts.
  A copy of the instance is a copy of its database. DG1 measures clone and push of mr-moqui's history against
  Git-Hosting's table, and what a fork costs.
- **Backups.** The database backup, sent off the machine, is all of it. The GitHub mirror is a second copy of the
  code, not of the issues. DG9 restores a backup to a second machine before cutover. Run logs, artifacts and caches
  have a retention time, so they do not grow the database without end.
- **Mail.** moqui.org has no mail server today. The server takes mail itself (`smtp-server@internet`) or through an edge
  node ([Edge-Node](archive/Edge-Node.md)), and signs what it sends. A list's mail at volume from a new domain needs its
  reputation built (question 11).
- **Certificates.** System › Certificates gets each name's certificate by ACME (F10, built with Edge-Node2's E15), or
  certbot writes into `runtime/cert`, which the server re-reads.
- **Runners.** On a machine other than the server's, always ([§8.4](#84-safety)).
- **The machines** run Docker or Podman, and nothing else is asked of a provider's API (D19). The server is the
  image `podman/build.sh` makes from `podman/Containerfile` (the Maximal package on Debian 13), run by the quadlet
  (`podman/quadlet/`) or a compose file, with one data volume; or the systemd unit with no container
  (`podman/README.md`). A runner host is a second machine with the Docker or Podman API open to the server only.
- **The provider** is then any that rents such machines. What it must still have: port 25 open with reverse DNS, IPv6,
  storage that can grow, and a place off the machine for backups. Kubernetes, AWS and others are later
  ([§15](#15-later)).

**A dev shop's group server** is the same software with other settings: registration closed or by invitation, every
group private or members-only, the agreement check off, runners on the shop's own Docker or Podman host, `local` or
`db` repositories as it likes, and no import. Staff
work in BOSS Projects; Smithy serves clients, partners and anyone without a BOSS account. A shop without BOSS runs
Smithy alone on Mantle.

---

## 5. Smithy

The detailed design, page by page as `pass/plan/design-forum.md` is, is `pass/plan/design-smithy.md`, written in DG0.
This section fixes its shape.

### 5.1 Groups, repositories and names

- A **group** has a path segment, a name, a description, an avatar, a visibility, and settings that its repositories
  inherit (the agreement, runner pools, quotas). A group may hold subgroups. A site has a **home group**, whose page is
  the site's home; on moqui.org it is `moqui`.
- A **personal namespace** is an account's handle (`PublicSiteProfile`), for its forks and its own repositories.
  Handles and group paths are one set of names.
- A **repository** in Smithy is a row beside the framework's `GitRepository`: its group or namespace, its slug, its
  visibility, what it has turned on (issues, merge requests, pipelines, a forum category, docs), the project its
  issues are in, and the repository it was forked from.
- **Records** (mr-mantle, `mantle.smithy`; the names are the design's to settle): `SmithyGroup`, `SmithyGroupParty`,
  `SmithyRepository`, `SmithyRepositoryParty`, and the import's run and map rows. Every row carries its `siteId`, as
  PASS rows do.
- **Who may create.** A site setting: operators only, by request and approval, or any verified account. Personal
  repositories and forks likewise. Question 8 asks what moqui.org starts with.
- **Quotas** per group and per account: repository size, LFS bytes, runner minutes. A site sets the defaults.
- **Rename and transfer** change `repositoryPath`, and the old path redirects (pages and git) until it is taken.

### 5.2 Access

| Who | Code | Issues and merge requests | Settings |
| --- | --- | --- | --- |
| Anyone, on a public repository | read, clone | read | |
| An account with a confirmed address, on a public repository | fork, push-to-review, propose an edit of a file | file (confidential too), comment, react, open a merge request | |
| Guest | read a members-only or private one | read | |
| Reporter | | label, assign, close, mark duplicate | |
| Developer | push a branch or a tag, fast-forward | review, approve | |
| Maintainer | force, delete a branch or tag, merge to a protected branch | merge, manage milestones and releases | branch rules, webhooks, mirrors, pipelines' secrets |
| Owner | | read and edit confidential issues | members, visibility, transfer, archive, delete |

- **Every write needs an account with a confirmed email address** (D17), signed in with a password and a second
  factor or through a provider whose address the site trusts. An account without one reads, and is asked to confirm.
- A members-only repository is read by every active member of the site, as GitLab's "internal" is; Guest matters for
  a private one only. On moqui.org a member is every registered account; on a dev shop's server, the people it
  invited. Confirmed by the user, Dec 4, 2026 (design-smithy §21 question 1); it is what DG1 built.
- The rows map to `AT_GIT_REPOSITORY`'s actions: view from Guest (or anyone, for a public repository), create and
  update from Developer, delete from Maintainer.
- One Mantle check answers for the git server, the REST API and the pages: the rights of the Smithy membership rows
  and those of project roles, whichever gives more. Branch rules narrow them further, as today.
- What a caller may not see is 404, on a page and in git.
- A sanction (a suspension, a silence) applies to everything the account may write in its scope, Smithy's
  conversations and the forum's alike ([§6.4](#64-moderation-and-spam-one-layer)).

### 5.3 URLs

Smithy may mount at `/`, as Forum and Shop may. Then:

| Path | What |
| --- | --- |
| `/` | the home group's page |
| `/explore` | groups, repositories, components |
| `/<group>` and `/<group>/<subgroup>` | a group |
| `/<group>/<repo>` | a repository, at its default branch |
| `/<group>/<repo>/-/tree/<ref>/<path>`, `/-/blob/…`, `/-/commits/<ref>`, `/-/commit/<id>`, `/-/compare/<a>...<b>` | code |
| `/<group>/<repo>/-/issues`, `/-/issues/<n>` | issues |
| `/<group>/<repo>/-/merge-requests`, `/-/merge-requests/<n>` | merge requests |
| `/<group>/<repo>/-/pipelines`, `/-/pipelines/<n>`, `/-/releases`, `/-/docs/<ref>/<path>`, `/-/forum` | the rest |
| `/<group>/-/issues`, `/-/forum`, `/-/members`, `/-/settings` | a group's sections |
| `/<group>/<repo>.git`, `/git/<group>/<repo>.git` | git |

A group's path may not be one of the reserved first segments (`mantle/service/mantle/public/PublicApps.js`
`reservedPaths`) nor another app's mount (`forum`, `account`, `members`).

### 5.4 Screens

| Screen | What |
| --- | --- |
| Home, GroupDetail | Overview (the group's landing text, pinned repositories, news, releases, activity), Repositories, Issues (across its repositories), Forum, Members, Settings |
| Explore | Groups, repositories and components, with a search |
| RepositoryDetail | Files (tree, README, file view, raw, download, blame, Edit), Commits, Branches, Tags, Issues, Merge requests, Pipelines, Releases, Docs, Forum, Settings |
| CommitDetail, Compare | As Projects' Code has them, with the checks of a commit |
| IssueDetail, NewIssue | [§5.5](#55-issues) |
| MergeRequestDetail | Overview (the conversation, reviewers, checks, the agreement), Commits, Changes (the diff with line comments), Checks |
| PipelineDetail | Jobs, a job's log as it runs, tests that failed, artifacts ([§8](#8-ci)) |
| Releases, ReleaseDetail | [§5.8](#58-releases-and-the-component-directory) |
| Settings | General, Members, Branch rules, Webhooks, Mirrors, Pipelines (pools, secrets, environments), Agreement, Forum, Archive |
| Account › Git access | SSH keys and access tokens, a card of the PASS Account hub |
| Import | GitHub ([§9](#9-github)), for an operator or a group's owner |

- Pages are PASS's: HTML with `.qvue` where a page needs it (the diff with line comments, the composer), at 390 px and
  on the desktop, and readable without JavaScript where they are public. No terminal form, as PASS has none.
- The reads are the framework's hosting services (`org.moqui.git.GitServices`, `GitReviewServices`), behind Mantle
  operations that apply the check of §5.2. The diff, tree and file widgets are the framework's (`m-diff-view`,
  `m-file-tree`, `m-code-editor` read only), which Projects' Code may adopt too.
- The planned Client portal's phase C5, shared repositories (`boss/plan/impl-projects.md` §9.3), uses these
  operations with a client's grant, not a second browser.

### 5.5 Issues

- A repository with issues on names its project (`WorkEffortGitRepository`, which exists). A group may keep one
  project for all of its repositories. An issue is a task of that project.
- **What the public sees**: an item whose visibility is public (`WevGeneral`), with its title, text, state, labels,
  milestone, assignees' handles, linked commits and merge requests, and the outward conversation. Never: Chatter
  notes, time, cost, estimates, allocations, internal members, or an item that is not public. A commit that names
  such an item shows it unnamed. It is the Client portal's rule ("Nothing internal leaves", impl-projects §9.2) with
  the public as the audience, and the two share their Mantle projections.
- **Confidential issues.** Any account files one, as it files any issue, by a mark on the form. Only the Owners of
  the repository or of its group read and edit it; it is in no list, search or feed for anyone else, and its number
  answers 404. The reporter keeps what they filed: their own text and the replies the owners address to them. It is
  how a security report is filed. An owner may make it public later, as it is or as a new issue.
- **`security@moqui.org`** files a confidential issue in the home group's tracker, as the account whose confirmed
  address sent it. Mail from an address that is no account's is not posted (D17): the sender gets one reply with a
  link that confirms the address and files the report, and until then it waits as a held item that the owners see in
  their review queue ([§6.4](#64-moderation-and-spam-one-layer)). A group may have such an address of its own.
- **Numbers.** A work item has its key (`PROJ-12`). An issue also has a number in its repository (`#12`), kept from
  GitHub for an imported one, so `#12` in old commits, comments and links still finds it. `Fixes #12` in a commit to a
  repository completes the item as `Fixes PROJ-12` does. Question 9.
- **Labels, milestones, releases** are Mantle's (`WorkEffortCategory` of type `WcatLabel`, milestones, releases).
- **States.** The public sees open and closed, with the reason. The project's status flow is the maintainers'.
- **The conversation** is forum posts (D8): Markdown or rich text, mentions, reactions, edits with history, and mail
  with reply by email. A topic of the forum becomes an issue (as `create#CaseFromTopic` makes a case), and an issue
  links its discussion.
- **Templates and forms** for a new issue are files of the repository, later.

### 5.6 Merge requests, forks and push-to-review

- **Merge requests** are the framework's (`GitMergeRequest`, reviewers, approvals, required checks, the merge
  methods). Smithy adds the public pages, the conversation (D8), and the agreement ([§10](#10-the-contributor-agreement)).
- **Forks** (F4). A fork is a repository in the forker's namespace, or in a group the forker may create in, that
  names its parent. It shares its parent's objects, so it costs its own refs and its own new objects. A merge request
  names a source repository. A fork of a private repository is no wider than its parent. Maintainers may push to a
  merge request's source branch when its author allows it, later.
- **Push-to-review** (F5). `git push origin HEAD:refs/for/main` from any account that may view opens a merge request
  to `main`, or updates the one of the same author and topic (`-o topic=…`, `-o title=…`). The commits are kept under
  `refs/merge-requests/<n>/head`, which a fetch may ask for by name. Nothing else in the repository is writable to
  that account.
- **Fetching a merge request**: `git fetch origin refs/merge-requests/12/head`, for a fork's and a pushed one alike,
  which is how the Dev AIDE checks one out ([§11](#11-dev-aide)).
- **Review agents.** A triggered agent ([LLM-A2A-Assist](archive/LLM-A2A-Assist.md)) may read a signed merge request and post
  a review as a comment. It runs nothing and writes no code.

### 5.7 Editing a file on its page

A file's page has Edit, for a text file under a size limit that is not kept in LFS (D14).

- **The editor** is the framework's code editor (`m-code-editor`), with a preview for Markdown. New file, Rename,
  Delete and Upload are the same flow.
- **Saving is a commit.** The dialog asks for the message and shows where it goes:
  - to the branch, when the account may push there and the branch rules allow a direct push;
  - to a new branch with a merge request, which is the default on a protected branch;
  - as a proposal, when the account may view and not push: the commit is kept under `refs/merge-requests/<n>/head`
    and the merge request opens, with no fork (F5).
- **The commit** is made by the hosting services (`commit#GitFiles`, which exists and checks the update right). Its
  author is the account, by its name and confirmed address; the committer is the server. It is recorded as any write
  is, so gitECA rules, pipelines, the agreement check and the mirror all follow.
- **A conflict.** The save names the blob it started from. When the file has changed since, the page shows both and
  asks.
- **One file a commit** in the first version. Editing many files, running them and seeing them live is the Dev AIDE's,
  on a dev instance.
- **What it is for**: a fix in the docs, a line in `AUTHORS.md` ([§10](#10-the-contributor-agreement)), a `ci.xml`
  setting, a small patch from someone who will never clone.

### 5.8 Releases and the component directory

- A **release** is Mantle's release with its tag, its published notes, and assets: files a pipeline uploaded for the
  tag (an instance archive from `./moq archive`, a container image's name), with their checksums. Downloads are public
  for a public repository.
- **The component directory.** A repository whose root has a `component.xml` is a Moqui component: Explore lists it
  with its name, version and dependencies, read at the default branch and at each release. A group serves an
  `addons.xml` of its components, so `./moq component-get <name>` takes a component from moqui.org as it takes one from
  a team's group server today ([Run-Deploy](../docs/Run-Deploy.md#dev-instances-with-a-dev-group-server)). Third
  parties' components are found here.

### 5.9 Search and abuse

- **Search** is one box over the public projections of each app (forum topics, issues, merge requests, docs,
  repositories), each keeping its own access rule, as design-forum §13.1 says of the shared search. Code search is
  later (F12).
- **Moderation** is not Smithy's own (D18): [§6.4](#64-moderation-and-spam-one-layer).
- **Repository abuse**: quotas, a report on a repository or a group, and Hide, which makes it 404 to all but its
  owners.
- **Rates.** Anonymous clones, archives, blame and large diffs are capped by client (`host/guard.rs`).

---

## 6. The forum and the mailing lists

### 6.1 The forum inside Smithy

- `pass/screen/Shared/View.js` takes a **scope** (a category and its subtree) and a **link base**, where it builds links
  from the forum's base now, and the route resolver knows `/-/forum` under a group or a repository. The page is the
  forum's own, inside Smithy's shell and navigation. `/forum` stays the whole site's forum.
- A group has a top category, made with it or linked later. A repository may have a subcategory. The category's
  visibility is no wider than the group's or the repository's.
- `PublicDiscussionLink` gains the source types issue, merge request and release: a release has its announcement
  topic, and a topic may be turned into an issue.
- **Markdown** is an authoring format of the composer, with fenced code blocks that are highlighted. It serves the
  forum and Smithy's conversations alike (D8).

### 6.2 Discourse

The importer is built (`mantle/service/mantle/forum/ForumImport.js`, design-forum §18.1). What is left is in
`pass/plan/implementation-forum.md`: a rehearsal on a real backup of forum.moqui.org, a decision for each plugin's
data, and what is not carried (edit history, category watch levels). DG6 built the rest of this section and did not
rehearse: the real backup and its import are DG9 H.

### 6.3 The mailing lists

- A list is a category in mailing-list mode with its own address (`ForumMailRoute`, which exists) and its own
  `List-Id`, `List-Post` and `List-Archive` (the `List-Id` is the site's today).
- **Archives.** An importer reads an mbox, threads it by `Message-ID`, `In-Reply-To` and `References`, and makes topics
  and posts with their dates. An author is an unclaimed profile by address, which the person claims by registering
  with that address verified. It is resumable and safe to run twice, with an import map as the Discourse importer's.
  How Google gives a group's archive to its owners is DG0's check.
- **Members.** Each member of a list is invited by mail, and one click confirms the address, makes the account and
  sets its mail mode to every post for that category. Nobody is subscribed without the click.
- **Posting by mail** needs the account (D17), as the forum requires today. Mail to a list from an address that is no
  account's is not posted: the sender gets one reply with the link that makes the account, and the message is held
  for that long.
- **Cutover** of a list: the archive imported, the members invited, a last message on the old list, the old list made
  read only.

### 6.4 Moderation and spam: one layer

The forum's moderation is the start of a spam and moderation framework that internal mail and chat will share later
(D18). This plan does not build that framework. It makes Smithy the layer's second user in a way that does not have
to be undone, and it joins what is in place.

**What is in place**

| Where | What | Shared? |
| --- | --- | --- |
| Forum (Mantle, `mantle.forum`) | One review queue (held first posts, flags, classifier results, pending accounts) with claims, decisions, appeals and an audit of every action; rules by word, pattern and link; sanctions; trust levels with limits; rate limits; an optional classifier service (`pass@classifier-service`); a file scanner (`pass@scanner-service`). design-forum §10.1 | The layer |
| BOSS Comms › Moderation | The same queue for internal moderators, over the same services (`boss/service/ironstone/comms/ModerationServices.xml`) | Yes, already |
| Mail | The gateway's spam verdict (Rspamd, or the listener's own call to it) puts a message in Junk; a user's Spam and Not spam move it; a mail rule may mark spam ([Mail-Inbound](../docs/interfaces/Mail-Inbound.md)). Filtering in moqui itself is [Edge-Node](archive/Edge-Node.md)'s late phase | A signal, joined here |
| Chat | A person's own block list (`XmppBlockedJid`). Rooms have no moderation ([Comms-Framework](archive/Comms-Framework.md)) | Nothing to join; left out |
| Shop reviews | A review's moderation is a status change with its reason in the audit log | Left as it is |

**The seams**, which Smithy uses and which keep the layer free of the forum's name:

- **A gate.** Every path that writes public content calls one service with who writes, the scope, the kind of content
  and its revision, and gets allow, hold for review, or refuse. It is the forum's shared post gate, which its pages,
  mail in and its API go through (design-forum §13.4); Smithy's operations call the same one. No Smithy write
  reaches a row another way.
- **A target** is a type and an id: post, topic and account today; repository and group are added, for a report and
  for Hide. An issue's and a merge request's conversation are posts (D8), so they are covered with nothing added. An
  issue's title and a repository's name and description are checked by the rules as a post's text is.
- **A scope** is a site and, within it, a category. A group's and a repository's conversations are in their category
  (D9), so a scope names them with no new field, and an owner moderates the scope they own.
- **Signals** come in through one shape, a source and a verdict with its reason: a rule, a flag, the classifier, the
  file scanner, a rate limit, and, new here, the mail gateway's verdict.
- **Reputation and sanctions** are a party's in a scope, not a forum member's: trust earned in the forum counts for
  an account's first issue, and a suspension covers both.
- **Names.** The services and rows keep their `Forum` names in this plan. Renaming them is the framework's work,
  later, and nothing here depends on the names.

**What this plan builds**

- The target types repository and group, with Report and Hide.
- The mail verdict as a signal: a post that comes by mail (a reply, a message to a list, `security@`) whose message
  the gateway marked as spam is held for review and not posted.
- The moderation pages of the forum inside a group's and a repository's shell, by the scope and link base of
  [§6.1](#61-the-forum-inside-smithy), for the owners who are public accounts. Internal moderators use BOSS Comms as
  now.
- The policy's limits by trust level extended to Smithy's kinds: issues, merge requests, forks, repositories and
  pipeline runs in a day.
- Held items shown to the owners of the scope, which is how a report by mail from an unconfirmed sender waits
  ([§5.5](#55-issues)).

**What it leaves** to the later framework: internal mail's Junk and its reports as review items, chat rooms, shared
reputation of senders across mail and posts, and filtering of mail inside moqui.

---

## 7. The site

- **Landing.** The home group's Overview: what Moqui is, how to start, the repositories that matter, the latest
  release, news, and what is happening. Its text is a page of a content repository, edited as any file is.
- **Docs.** A repository's Docs renders its `docs/` (Markdown, through `git://` locations and the Markdown renderer
  the framework has) at the default branch, with a picker of branches and tags, a table of contents from the tree, and
  search. mr-moqui's `docs/README.md` is its index. The documentation of the Java framework that the site has now is
  inventoried in DG0: what of it is kept, where it lives, and what each old URL redirects to
  (`https://moqui.org/m/docs/...` is linked from [Contributions](../docs/dev/Contributions.md) and from each
  `AUTHORS.md`).
- **Downloads** are the releases ([§5.8](#58-releases-and-the-component-directory)). mr-moqui's own files stay off this
  server: they are at the addresses of [`release-homes`](../docs/release-homes), and a release's notes link to them (one
  of them is 1 GB, and a release's asset here is held to 256 MiB).
- **News** is an announcements category of the home group's forum, with its RSS, shown on the landing page. The
  Publishing app (design-forum §13.3) replaces it later.
- **Other pages** (the license, the policy on AI, how to contribute, the board) are pages of the same content
  repository.
- **Redirects**: one table of old paths, of moqui.org and of forum.moqui.org, checked in DG7 against the inventory.

---

## 8. CI

### 8.1 Pipelines

A pipeline is defined in the repository, in `ci.xml` at its root, read at the commit it runs for. A sketch (the XSD,
`mr-git-ci.xsd` beside `mr-git-eca.xsd`, is F7's):

```xml
<ci>
    <pipeline name="check" on="push merge-request" branches="main release/*">
        <job name="framework" image="moqui-build" pool="linux" timeout-minutes="30">
            <cache key="cargo-${hash:Cargo.lock}" path="target"/>
            <step run="cargo lint"/>
            <step run="./moq test-framework --junit"/>
            <report junit="test-results/*.xml"/>
        </job>
    </pipeline>
    <pipeline name="nightly" on="schedule" cron="0 0 3 * * ?">
        <job name="acceptance" image="moqui-build" pool="linux" timeout-minutes="120">
            <step run="./moq accept-all --junit"/>
        </job>
    </pipeline>
</ci>
```

- **Events**: push, merge request (opened, a new head), tag, schedule, manual, and deploy ([§8.6](#86-deploys)).
- **A job** names an image, a runner pool and a time limit; it has steps (a command each), caches, artifacts, reports,
  service containers beside it (a database), and a matrix. Jobs of a pipeline run in parallel unless one `needs`
  another.
- **Statuses.** Each job writes a `GitCommitStatus` with the context `ci/<pipeline>/<job>`: pending when queued,
  then success, failure or error, with the run's page as its target. A branch rule requires contexts, as today.
- **The built-in pipeline** (D11) is what a Moqui component without a `ci.xml` runs: the framework at the version the
  component names, its dependencies by `component-get`, then `./moq test <component> --junit --workers N`. A spec over
  the regression budget fails it, as it does locally.
- **Outside CI** keeps working: the status REST and the webhooks are unchanged.

### 8.2 Records and the engine

- **Records** (framework, with the hosting rows): a pipeline run (repository, commit, ref, event, who, state, times),
  a job run (pool, image, state, exit, the log's blob, times), a step's result, artifacts and reports (content blobs),
  secrets (encrypted, scoped to protected branches, tags or an environment), environments, and runner pools.
- **Queueing.** The framework's gitECA rules queue runs on `post-receive` and on merge request events, as they
  refresh merge requests and send webhooks today (`fw/service/Git.gitecas.xml`). A job (ServiceJob) starts queued job
  runs up to each pool's limit, and another ends those past their time and removes what they left.
- **Pages.** Projects' Code and Smithy both show runs; System has the pools, the hosts and the queue.

### 8.3 Runners

1. The engine makes a **job token**: good once, for this job run, to read this repository at this commit and to post
   this run's log, results and artifacts. Nothing else.
2. It calls the pool's host type to **start** a container or a VM from the job's image, with the server's URL and the
   token in its environment and with the pool's limits (CPUs, memory, disk, time).
3. Inside, **`moqui ci-run`** (a subcommand of the binary, and a small static program for an image without Moqui)
   clones shallow at the commit, restores caches, runs the steps in order, sends log lines as they are written, and
   uploads the reports, the artifacts and the caches.
4. It posts the result. The engine writes the status, and calls the host type to **remove** the container.

- **Drivers** (D19). An `InstanceHostType` names its services, so a driver is a set of services and the engine does
  not change. The first is the standard container API: the Docker Engine API, which Podman serves on its socket too
  (`podman/README.md`: compose talks to the Podman API socket), over a Unix socket or TLS. On Nov 11 the services
  that existed spoke it over plain HTTP on loopback and started a server that stays. Built since: F8's run that ends
  (`start#RunDocker`, `inspect#RunDocker`, `remove#RunDocker` and the cleanup, DG5), with limits, over a socket, HTTP
  or TLS with a client certificate (plain HTTP to a host that is not local is refused), and the instances' own driver
  (`init#InstanceContainer` and the rest, Vault-Instances M1), both on Docker Engine API v1.40. Kubernetes, AWS and
  other providers' APIs are drivers for later. A **registered runner** is a long-lived machine that asks for jobs, for
  what a container cannot be: macOS and Windows. Registered runners are built (DG5); none runs on Windows or macOS
  yet. Since Nov 21, 2026 mr-moqui itself has a GitHub runner on Windows (`.github/workflows/windows.yml`: `cargo
  lint`, the `test_cmd::` tests and, since Nov 25, the Dev AIDE's `confine::`, `vcs::` and `git::` tests); macOS has
  none (design-dev-aide §19, "Platforms").
- **Images** come from the files in `podman/`. The server's image is the one `podman/build.sh` makes today. The
  runner's, `moqui-build`, is `podman/Containerfile.build` (built in DG5, `build.sh --build-image`), on the same
  Debian base: the pinned Rust toolchain (`rust-toolchain.toml`), the embedded Postgres payload, and optionally
  Chromium and OpenSearch. Whether a component's built-in pipeline (D11) can run in the server's image with the
  component added, needing the binary and not the toolchain, was DG5's check and was not made: it is DG13's. The
  engine does not build images in the first version; a pool lists the images it allows.
- **Logs** are content blobs, written as they arrive and tailed to the page over the notification socket. JUnit is
  parsed: a run's page and the merge request list the tests that failed, with their files and lines.
- **Caches** are keyed by the job's `key`, per repository and per protected or unprotected ref. `MOQ_SCCACHE=1` with
  a cache backend is the build's own.

### 8.4 Safety

- A runner is never the server, nor on its machine or its network.
- A run for a fork, for a pushed-to-review merge request, or for an account without Developer has **no secrets**, a
  read-only cache, and a pool of its own. The first run of a new contributor waits for a maintainer's "Approve and
  run".
- Containers run without root and without privilege, with no host socket, with limits, and with egress rules a pool
  sets.
- A secret is given only to a job on a protected branch or tag, or in an environment; it is masked in logs.
- A job token cannot push, and dies with the job.
- Runner minutes are a quota ([§5.1](#51-groups-repositories-and-names)); question 10 is the cost and the abuse of
  open CI.

### 8.5 mr-moqui's own pipelines

What a run needs is in [Build-Test](../docs/Build-Test.md): the toolchain, bash, the embedded Postgres archive, and
optionally Chromium and OpenSearch. Node is not needed.

| When | What runs |
| --- | --- |
| A push or a merge request to mr-moqui | `cargo lint`, `scripts/check-packages.sh`, `./moq test-framework` |
| A push or a merge request to a component | the built-in pipeline: `./moq test <component>` |
| A merge to main | `./moq test-all` |
| Nightly, and before a release | `./moq accept-all --junit` |
| A tag | the release's archives and image, uploaded as its assets |
| macOS and Windows | the checks of design-dev-aide §19 "Platforms", on registered runners (until then, Windows: `cargo lint`, `cargo test -p moqui-host --lib test_cmd::` and `cargo test -p dev-aide --lib -- confine:: vcs:: git::` on GitHub's `windows-latest`, `.github/workflows/windows.yml`) |

The suites' rules hold in CI as on a laptop: the regression suite on every change, acceptance only nightly and before
a release, budgets not raised.

### 8.6 Deploys

- An **environment** names a target instance (its URL and a token), the pipeline that must have passed for a commit,
  and who approves.
- A **deploy** event runs a pipeline for the commit to be deployed (the pre-deploy build and tests), then the deploy
  step: Component-Deploy's fetch, preview and deploy on the target, or a new archive or image for a framework change.
- **The gate**: an instance set to require it refuses to deploy a commit that has no passed run of the environment's
  pipeline.
- On moqui.org: a demo instance deploys main after every green merge; moqui.org itself deploys after a pass and a
  maintainer's approval.
- **Managed instances** (Vault-Instances M3, [§4.6](archive/Vault-Instances.md#46-deploys)): an environment that names an
  `InstanceEnvironment` deploys over the manager link to its instances, with no token or attestation, the gate checked
  by the manager, approval opening the deploy's lease (or the environment's machine access, for the demo), a backup
  first, a roll one instance at a time with drain, and rollback to recorded versions. A target not managed here keeps
  the attested call, its token an operational vault item ([Pipelines](../docs/interfaces/Pipelines.md#deployments)).

---

## 9. GitHub

- **Before cutover**, moqui.org mirrors GitHub: `remote` repositories fetched on a schedule, which exist. DG1 shows
  them publicly, read only, so the site is real before anything moves.
- **The push mirror** (F6). A repository has mirror rows: a URL, a credential, which refs, the last result. A gitECA
  rule on `post-receive` queues a push; it is retried with a back-off, and a failure tells the maintainers. The mirror
  is forced to match: nothing is pushed to GitHub by hand after cutover.
- **The importer** (Mantle, for an operator or a group's owner, through GitHub's API with a token):
  - issues: number, title, text (Markdown), state and reason, labels, milestone, assignees, comments, reactions,
    dates;
  - pull requests, as merge requests in their final state, with their commits fetched from `refs/pull/<n>/head` to
    `refs/merge-requests/<n>/head`, their reviews and their line comments (`CommunicationEventGitAnchor`);
  - people: an author is a placeholder account by GitHub login, which the person claims by signing in with GitHub
    (the provider is built); until then the name shows with a mark that it was imported;
  - numbers are kept, and an old GitHub URL of an issue or a pull request has its redirect;
  - it resumes, can be run again without duplicates (an import map, as the forum's), waits on the API's rate limit,
    and reports what it could not carry.
- **Rehearsal**: one small repository first, then mr-moqui, on a staging instance, checked against GitHub's counts.
- **Cutover** of a repository: freeze (a notice, branch protection on GitHub), the last import, the hosted repository
  made from the mirror, the push mirror turned on, issues closed to new entries on GitHub, the README and the pull
  request template pointing to moqui.org.
- **Back out**: until issues are closed on GitHub, a repository goes back by turning the mirror around. After that,
  moqui.org is the record and its backups are what protects it.
- **Not built**: a sync in both directions. A pull request opened on GitHub after cutover is answered by hand with a
  link.

---

## 10. The contributor agreement

The rule is [Contributions](../docs/dev/Contributions.md): code is accepted only from people who have signed the
repository's `AUTHORS.md`, under both lists, each by a commit of their own account.

- **The check** is a status of the merge request, `agreement/authors`, computed when it opens and at each new head:
  the author of the merge request and the author of every commit in it have a line in both lists of `AUTHORS.md` at
  the target branch or in the merge request itself, and each line was added by a commit of that account. An account's
  identities are its verified addresses and, for history from GitHub, its linked login.
- **The branch rule** requires the context, so an unsigned merge request cannot be merged.
- **Merging** keeps a signature commit's author: a squash that would fold a signature into another person's commit is
  refused, with merge commit and rebase offered.
- **Signing on the page.** `AUTHORS.md` is edited on its page ([§5.7](#57-editing-a-file-on-its-page)): the account
  adds its line under both lists, and the save is a commit of its own, by that account, in the merge request or as a
  new one. Nobody needs a clone to sign.
- **Unsigned.** The page says what is missing and links to the Contributing section. The tools of agents (MCP, A2A,
  Assist) refuse the diff of an unsigned merge request and give its description: "work from its description, never
  from its diff".
- **Bots.** An account marked as a bot counts as signed when its operator has signed and says so on the merge request,
  which a maintainer confirms.
- **A setting** of a group or a repository: the file, the rule, on or off. Off by default.

---

## 11. Dev AIDE

The Dev AIDE's additions are designed in [design-dev-aide §21](archive/design-dev-aide.md#21-dev-aide-with-a-group-server),
with their decisions (D20 to D22), framework changes (F17 to F19) and phases (P11 to P13). In short:

- **A group server is a connection**: one record gives the token, the addons repository, the task source and the
  gateway: Connect, in [Run-Deploy](../docs/Run-Deploy.md#each-dev-instance), where it was four steps by hand.
- **A working tree knows its hosted repository**, by its origin's URL.
- **Merge requests in the Workspace**: Publish opens one; push-to-review when the user may not push; Fork; check out a
  merge request; review threads in the diff and in the editor's gutter; approve.
- **Checks**: statuses on Commits and Branches, a run's log, failed tests as links to file and line, re-run, and
  "Run locally".
- **Issues** in the task panel, and `Fixes #12`.
- **The agreement**: a warning before a commit by someone who has not signed, and "Sign".
- **Agents**: a `hosting` tool, and a git worktree for an agent's session.

What stays out of the Dev AIDE: anything that runs in production. The Dev AIDE loads on a dev instance only, so
Smithy, the CI engine and review agents on the server are not its. Smithy's edit of one text file on its page
([§5.7](#57-editing-a-file-on-its-page)) is a commit and not an IDE; design-dev-aide D22 records the line between
them.

---

## 12. Framework changes

| # | Change | Where |
| --- | --- | --- |
| F1 | Built (DG1, Nov 13). Anonymous read: a request with no credentials is checked as the anonymous user, and gets 401 only when it may not view, so git still asks for a login on a private repository. Caps by client on anonymous clones, archives and diffs. | `git/server/mod.rs`, `host/git_http.rs`, `host/guard.rs` |
| F2 | Built (DG1, Nov 13). `GitRepository.repositoryPath`, unique, resolved over HTTP and SSH, with the old one-segment ids still found; clone URLs from it; on a public-site host, git requests at a page's URL (`…/info/refs`, `git-upload-pack`, `git-receive-pack`, `info/lfs`) go to the git handler; redirects after a rename. | `host/git_http.rs`, `host/ssh/git.rs`, `core/screen/public_site.rs`, `fw/entity/ResourceEntities.xml` |
| F3 | Built (DG2, Nov 13; `ssh-server@git-any-account`). Git over SSH by key for any account, when the conf says so, with the repository's check deciding the rest. Git access in PASS's Account app. | `host/ssh/server.rs`, `pass/screen/Account/` |
| F4 | Built (DG4, Nov 14). Forks: `forkOfRepositoryId`; objects shared with the parent (a `db` fork reads its network's rows, a `local` one its parent's objects); collection that keeps what any fork of the network reaches; `GitMergeRequest.sourceRepositoryId`, and merges across the two. | `git/db.rs`, `fs.rs`, `gc.rs`, `hosting.rs`, `merge.rs` |
| F5 | Built (DG4, Nov 14). Push-to-review: `refs/for/*` accepted from an account that may view, `refs/merge-requests/*` kept and fetched by name, push options for the title and the topic. The same for a commit made by the services, so a page's edit can be a proposal ([§5.7](#57-editing-a-file-on-its-page)). | `git/server/receive.rs`, `upload.rs`, `git/service/hosting.rs` |
| F6 | Built (DG8, Nov 14) as `push#GitMirror` and `push#GitRepositoryMirror` with `GitRepositoryMirror` rows: a push client over HTTPS, and over SSH on `russh`; mirror rows; a queue and retries. | `git/`, `fw/service/Git.gitecas.xml` |
| F7 | Built (DG5, Nov 14; [Pipelines](../docs/interfaces/Pipelines.md)). The CI engine: `ci.xml` and `mr-git-ci.xsd`, the records, the queue, job tokens, the runner's REST, logs and artifacts, `moqui ci-run`. | `git/`, `host/`, `fw/` |
| F8 | Built (DG5, Nov 14), except a runner on Windows or macOS. Runner drivers: host type services for a run that ends (start with limits and an environment, remove, clean up); the Docker Engine API on Docker and on Podman, over a socket or TLS; the `moqui-build` image in `podman/`; registered runners. | `fw/service/org/moqui/dev/InstanceServices.xml`, `fw/entity/ServerEntities.xml` |
| F9 | Built (Nov 14, with the Dev AIDE's P11), except deployments (DG13). REST for repositories, merge requests, reviews, threads and pipeline runs, in OpenAPI, for the Dev AIDE and for anyone's tools. | `runtime/components/base/tools/service/moqui.rest.xml` |
| F10 | Built (Nov 13, 2026, [Edge-Node2](archive/Edge-Node2.md#48-certificates-and-acme) E15): an ACME client used only from System › Certificates, for moqui.org and for a site's own host names (TLS-ALPN-01; HTTP-01 and wildcards not built). | `host/acme/`, `host/tls.rs` |
| F11 | A file system or S3-like store behind content blobs, for artifacts, caches and LFS. In [Remaining-Work](Remaining-Work.md#git-and-git-hosting) already. moqui.org keeps them in the database (D16), with retention, so this waits until their size asks for it. | `crates/moqui-entity/src/resource/blob.rs` |
| F12 | Later: code search over default branches. | |

F1 to F10 are built. F11 waits until the size of blobs asks for it, and F12 is later ([§15](#15-later)).

---

## 13. Phases

Each phase ends usable. "Done" for a phase is its rules' regression specs in the repositories it touched, their
suites within budget, and its **Built** note here; the acceptance test a phase names is written with it and run then
([§14](#14-tests-and-docs)).

| Phase | What | Repositories | Done when |
| --- | --- | --- | --- |
| DG0 | The inventories of §1; a real Discourse backup; how each list's archive is exported; `pass/plan/design-smithy.md`; the questions of §16 that block DG1 to DG4 answered | docs only | the design is reviewed, and each inventory is a table in it |
| DG1 | Public read: F1, F2; Smithy's groups, repositories, visibility and membership; Home, Explore, GroupDetail, the code pages; over `remote` mirrors of GitHub | mr-moqui, mr-mantle, mr-pass | a visitor browses and clones `moqui/mr-moqui` on a staging host with no login; a private repository is 404 in the browser and in git |
| DG2 | Accounts and push: F3, Git access, roles, creating groups and repositories by the site's policy, Settings, branch rules, webhooks, quotas | the same | a new account adds a key, makes a repository and pushes to it; a Reporter's push is refused |
| DG3 | Issues: the projections, the pages, numbers, labels, milestones, confidential issues, Markdown, the conversation with mail and reply by email | mr-mantle, mr-pass, mr-boss | an issue filed in Smithy is worked in Projects, answered by mail, and closed by a commit; nothing internal shows; a confidential issue is 404 to all but its owners and its reporter; an account with no confirmed address cannot post |
| DG4 | Merge requests: the pages with line comments, F4, F5, editing a file on its page, the agreement check | all | an outside account forks, pushes, is told to sign, signs on the page, and is merged; another pushes to `refs/for/main`; a third fixes a line of the docs on its page and the merge request opens |
| DG5 | CI: F7, F8 with the container driver on Docker and on Podman, the `moqui-build` image, the built-in pipeline, mr-moqui's pipelines, approvals, secrets, quotas | mr-moqui, then the apps' pages | a push runs `test-framework` in a container on another machine, and a red run blocks the merge |
| DG6 | The forum in Smithy and the lists: scope and link base, categories, `List-Id`, the mbox importer, the invitations; the moderation layer's part of [§6.4](#64-moderation-and-spam-one-layer) | mr-mantle, mr-pass | a list's archive and a real Discourse backup import on staging; a reply by mail to a list message is a post; mail the gateway marked as spam is held; a reported repository is hidden by its group's owner |
| DG7 | The site: landing, Docs, Releases, the component directory, search, redirects | mr-pass, mr-mantle | the old links of moqui.org and forum.moqui.org in the inventory land where they should; `component-get` takes a component from the staging host |
| DG8 | GitHub: F6 and the importer, rehearsed | mr-moqui, mr-mantle | every issue and pull request of one repository is on staging with its number, and its mirror on GitHub is current after each push |
| DG9 | Production and cutover, in three parts ([below](#dg9-the-group-server-rehearsals-and-cutover)): G, the public group server as generic docs, an example conf and a restore drill; H, rehearsals on a staging instance against real services; C, moqui.org's cutover checklist, which waits on the user's decisions | mr-moqui docs, operations | G: Run-Deploy has the public group server and a restore has been tried. H: each rehearsal's result is in Testing-Needed. C: GitHub's issues are closed to new entries, the mirrors run, and the old forum and lists are read only |
| DG10 | Deploy environments and the gate | mr-moqui | moqui.org deploys itself from a passed pipeline, with an approval |
| DG11 | The Forgejo-compatible API: merge acetousk's `smithy-forgejo-api` branches (Nov 23, 2026). Built Dec 4 | mr-pass, mr-mantle | `tea` signs in with an access token and lists, opens and merges a pull request on a Smithy root site; `SmithyApi` and the Smithy specs pass |
| DG12 | Smithy's page gaps: pinning, group avatars, a group's Releases, syntax highlighting, references in commit messages, attachments on an issue. Built Dec 4 | mr-pass, mr-mantle | each in its regression spec, one render per screen per mode |
| DG13 | The framework's gaps: REST for deployments, deploying a tag or a commit that is not the head, a group's environments, a private repository's fetch by the target, the per-node guards across a cluster, a runner for an image without `moqui`, D11's image check. Built Dec 4 (the static runner to Future-Plans) | mr-moqui, then mr-mantle and mr-pass | each in moqui-git's or moqui-devkit's tests, and Mantle's `SmithyDeployments` and `SmithyPipelines` |
| DG14 | Walks and checks: `SmithyAccessWalk`, `SmithyPipelineWalk`, `SmithySiteWalk`, `SmithyDeployWalk` with phone widths, the scope's moderation pages rendered, the confidential issue's open readers traced. Built Dec 4 | mr-pass, mr-mantle, mr-marble | each new acceptance spec passes alone; a leak found is fixed with its regression spec |

- DG3, DG5 and DG6 do not depend on each other, and DG8's importer needs DG3 and DG4.
- The open phases run in this order (DG11 to DG14 and DG9 G are built): DG9 H with the user; DG9 C when the user
  decides. The plan is archived
  after DG9 ([plans/README](README.md), "Archiving a document").
- The Dev AIDE's P11 follows DG2 and DG4, and P12 follows DG5. All of them were built Nov 13 and 14, 2026, P11 to P13
  on Nov 14 (design-dev-aide §21).
- DG1 alone is worth having: a public, read-only moqui.org over mirrors, before anything moves.
- F10 and F11 are taken up when DG9 and DG5 need them, not before.

**Open** (planned Dec 4, 2026, from the Built notes' "Not built" and "Not shown" lists below, checked against the
code; the user's answers of the same day: plan every group of leftovers now, and DG9 as the generic part and
rehearsals, with moqui.org's own cutover a checklist)

**DG11: the Forgejo-compatible API.** Built Dec 4, 2026 (the Built note below).

**DG12: Smithy's page gaps.** Built Dec 4, 2026 (the Built note below).

**DG13: the framework's gaps.** Built Dec 4, 2026 (the Built note below); its static runner is in
[Future-Plans](Future-Plans.md#git-hosting-and-ci).

**DG14: walks and checks.** Built Dec 4, 2026 (the Built note below).

#### DG9: the group server, rehearsals and cutover

The work stays general: it serves every topology ([§4](#4-topology-and-deployment)), and moqui.org is one site of it.

**G, generic, in the repositories.** Built Dec 4, 2026 (the Built note below).
- [Run-Deploy](../docs/Run-Deploy.md): a row for the public group server in the topology table, and a section beside
  "Dev instances with a dev group server": its conf (registration, the create policy, `ssh-server@git-any-account`,
  the anonymous caps, runner pools), its mail (lists, report addresses), backups and retention.
- An example conf of a public group server beside the other topologies'.
- A restore drill: a backup restored on a second instance, with its repositories (`db`), issues, forum and pipeline
  history checked; Run-Deploy gives the steps.
- [Contributions](../docs/dev/Contributions.md): the agreement status as the check for a repository hosted on
  Smithy, the `gh` commands for one still on GitHub.

**H, rehearsals on a staging instance.** Deferred Dec 4, 2026, to be done on a Linux host rather than the Mac DG0 to
DG14 were built on (the user's call). Each needs a real service, so each is the user's to run or to approve; each
result goes to [Testing-Needed](Testing-Needed.md). Start there with `scripts/restore-drill.sh`, then the rehearsals in
this order or as the services come.
- `./moq test-framework` in a container on a second machine (DG5).
- A deploy between two instances by the attested call over HTTP (DG10).
- The GitHub importer against the live API: one small repository, then mr-moqui, against GitHub's counts; a GitHub
  sign-in that claims a placeholder (DG8).
- Push mirrors to GitHub over HTTPS and SSH, kept current after each push (DG8).
- A real Discourse backup and a list's archive imported; mail through a real gateway, and its spam held (DG6).
- `component-get` from the staging host (DG7); a real push through Smithy's gate and LFS check (DG2).
- `tea` against the staging host: sign in with a token, list, open, review and merge a pull request (DG11).

**C, moqui.org's cutover checklist.** Nothing here is built; each waits on the user.
- The provider (any with Docker or Podman, D19), the mail server and `security@`, certificates (TLS-ALPN-01 today;
  HTTP-01 is in Future-Plans), monitoring, and backups off the machine.
- design-smithy §18's inventories I1 to I5, and questions 11, 13 and 14 of [§16](#16-risks-and-open-questions).
- The order: the forum, the lists one at a time, then each repository ([§9](#9-github)'s cutover); the README's links
  and the components' forum badges.
- **Cloudflare R2 for the release files**, at `downloads.moqui.org` (the user's choice, Dec 28, 2026;
  [Distribution](Distribution.md) DI1). It waits for nothing else here and can be done first. With it a release has a
  second address beside GitHub, and torrents. The code is built; nothing has been tried against R2 yet. In this order:
  1. **The account** is the Cloudflare account that has the `moqui.org` zone: R2 takes a domain of its own account only,
     so the zone stays at Cloudflare wherever moqui.org itself is served from. Subscribe to R2 there; the first 10 GB are
     free, about three releases, and so is all traffic.
  2. **The bucket**: Standard storage, and no jurisdiction, which cannot be changed later and changes the address the
     upload uses.
  3. **The domain**: the bucket's Settings › Custom Domains adds `downloads.moqui.org` and makes its DNS record. Leave
     the `r2.dev` address off. The domain takes TLS 1.0 until its own minimum is set to 1.2 (`wrangler` or the API; the
     zone's setting does not reach it).
  4. **The zone's rules for that host name.** A Cache Rule that bypasses the cache: Cloudflare caches no file over 512
     MB, and for a kind of file it caches may drop the range a request asks for, which torrents and resumed downloads
     need. A Configuration Rule with Browser Integrity Check off, which refuses some download tools and looks to be on in
     the zone now. Bot Fight Mode has to be off for the whole zone, as it takes no exception for one host name.
  5. **The token**: an R2 API token with Object Read & Write on that bucket alone, kept as
     [Build-Test](../docs/Build-Test.md#release-archives) has it. Its secret is shown once.
  6. **The line and the key**: upload a small file and read it back from the domain. Then commit
     `https://downloads.moqui.org/v<version>` as the first address of `release-homes`, and the release's public key in
     `release-signers` ([Release-Checks §7](Release-Checks.md#7-signing-keys)), before the next release candidate's tag:
     `--sign` reads both in the clone at the tag, and makes the torrents with the addresses listed there.
  7. **That candidate**: sign it, publish it on GitHub, upload it by Build-Test's loop, and run
     `./moq release-archives --check-homes --version <version>`, which checks both addresses. It asks for a part of each
     file, so it shows whether step 4's Cache Rule holds for the 1 GB one.
  8. **After a real release**, a bucket lock rule on its directory (`v0.1.0/`), so that a leaked token cannot replace the
     files. An upload of a file that is there then answers 409, not 412.

**Built**

- **DG0**, Nov 13, 2026: `pass/plan/design-smithy.md`, reviewed against this plan and the code and revised. Its
  inventories of the outside systems (§18) are empty named tables, filled before DG9. It reads "members" visibility
  as the site's active members, which is its open question 1.
- **DG1**, Nov 13, 2026: F1 and F2 ([Git-Hosting](../docs/interfaces/Git-Hosting.md) "No credentials" and
  "Repository paths"), `mantle.smithy` (groups, repositories, visibility, roles, the one check, the read
  operations) and Smithy's public pages (Home, Explore, a group, a repository's Files, Commits, Branches, Tags,
  a commit, Compare, raw). Differences: a path is unique without case (`repositoryPathKey`) and a one-segment path
  is only a repository's own id; a push is never anonymous whatever a record allows; anonymous git jobs have a
  share of the pool (`anonymous-max-concurrent`); an old path answers with the repository, not an HTTP redirect.
  Not built: blame and archive download (no framework service yet; built in DG2), syntax highlighting (DG12), the
  client walk (built in DG2, `SmithyWalk`). Not shown: mirrors of GitHub on a staging host (DG9 H); the checks are a
  real `git` client against the test servers.
- **DG2**, Nov 13, 2026: F3 (`ssh-server@git-any-account`, with shares of the SSH sessions by user and by
  source), and the framework services Smithy needs: `delete#GitRepository`, `get#GitRepositoryUsage`, the pack's
  size in the pre-receive context, the LFS upload check (`lfs-upload-check-service`), the lists of an account's
  keys and tokens, a verified address recorded at a trusted provider's sign-in, `get#GitBlame` and `get#GitArchive`
  with their limits. In Mantle the 37 operations of accounts and push (the create policy and group requests,
  personal namespaces, members and roles, visibility, rename and transfer with held paths, archive, delete, refs,
  branch rules, webhooks, quotas, keys and tokens) and the push gate; in PASS their pages, Git access in the
  Account app, Blame and the archive download. Differences: Smithy's operations answer only on a site that mounts
  it; an archive is for a signed-in account; a webhook's address is checked at delivery, not when stored; a group
  holds at most 1,000 repositories (a constant); an account with no password needs a sign-in in the last 15
  minutes to add a key or a token (not checked against a provider's sign-in). Fixed on the way: a repository opened
  inside a transaction cache frame is no longer kept open for other threads. Not built: group avatars on pages,
  pinning, the per-operation access walk and the phone-width spec (acceptance). Not shown: a real push through
  Smithy's gate and a real LFS upload through its check (the rules are tested with the framework's context, and
  the framework's own test refuses a real push by the pack's size).
- **DG3**, Nov 14, 2026: issues. A `SmithyIssue` is a number in its repository on a task of the tracker's project;
  the public projection (`mantle.work.PublicProjectionServices`), `#12` and `Fixes #12` scoped to the pushed
  repository, labels and milestones kept by repository; the gate (`ForumCore.gate`) that the forum's posts, mail
  in and every Smithy text go through; record topics (`ForumTopic.kind` `record`) for a conversation, with
  Owners-only posts and state lines; Markdown as an authoring format of the forum's composer and of Smithy. In
  PASS the Issues, issue, new issue, labels and milestones pages; in BOSS the number and the public conversation
  on a task. Differences: **a confidential issue's task is in a companion project of its repository whose only
  members are the Owners** (hiding it from each reader left about forty readers open; the hidden-item filter stays
  as a second layer); a milestone is not set on a confidential issue; issue and commit pages are not cached
  publicly; a key or a `Task:` trailer pushed to a Smithy repository links only that repository's issues, or a
  task whose project the pusher is on. Not built: attachments on an issue, a topic made an issue (DG6), reference
  links in commit messages on pages. Not shown or not traced: a hidden task in CalDAV and in follower
  notifications; universal search drops its hit and may still count it; the composer's changes in a browser.
- **DG4**, Nov 14, 2026: merge requests, forks, push-to-review, editing a file on its page, the agreement.
  Framework ([Git-Hosting](../docs/interfaces/Git-Hosting.md) "Forks", "Push to review", "Merge request refs",
  "Commits through Moqui", "Reachability", "The pre events of every write", "Error codes"): a fork network shares
  its objects (a `db` network's rows by the root's id, a `local` fork by alternates) and a read or a push reaches
  only what the refs a caller reads reach; `refs/for/<branch>` from an account that may view, kept at
  `refs/merge-requests/<n>/head`, with caps and hidden requests; merge requests across repositories;
  `commit#GitFiles` to a branch, a new branch or as a proposal; the pre events fire on every way a ref moves, with
  the new commits and a merge's method. Mantle: the 21 operations, the conversation as a record topic with line
  comments as posts, forks, the page edit's three destinations, and the agreement: a commit is an account's own
  when its address is the account's and the account brought it; one rule guards the default branch and each branch
  that requires a merge request, however a commit comes; a signature in a merge request counts when its change
  only adds signature lines. PASS: the merge request pages, Fork, Edit, the Agreement tab; BOSS reads threads of
  both shapes. Differences: forking a repository that is not public needs Developer, and such a fork is seen only
  by who sees its parent; a repository's own agreement setting wins over its group's (the group's Owner sees who
  opted out); signing one's own pushed-for-review request opens a second request; a merge into a branch no rule
  guards is not checked; the forum's "day" was a second, so daily limits never applied (fixed,
  `ForumCore.dayKey`). Acceptance: `SmithyContribution` (its commits come by page saves and the proposal service;
  a real `git push` to a fork and to `refs/for/` is in the framework's git-client tests only). Not built: a
  GitHub login recorded at sign-in (built in DG8, `SmithyGithubLink`), REST for these (built later on Nov 14, F9),
  the per-node sets and guards across a cluster (DG13).
- **DG5**, Nov 14, 2026: pipelines. Framework (F7, F8, [Pipelines](../docs/interfaces/Pipelines.md)): `ci.xml` with
  `mr-git-ci.xsd` and the built-in pipeline of a component; the records, the queue and its ServiceJobs, a
  `ci/<pipeline>/<job>` status for each job, job tokens that fetch their own commit alone, the runner REST and `moqui ci-run`
  (registered runners too); the `docker` host type over the Docker Engine API, on Docker and on Podman, by socket,
  HTTP or TLS with a client certificate, each job hardened; `moqui-build` (`podman/build.sh --build-image`); MR
  Moqui's own pipelines in `ci.xml` at the root; in a cluster, claims by one conditional statement under the pool's
  lease. Mantle: `check#Run` (the engine's run check: trust, owner, pool, runner minutes a month, the day's limit, a
  personal repository only with minutes an operator gave), `get#RunUrl`, and 18 operations of runs, jobs, logs,
  artifacts, secrets, environments and pipeline settings. PASS: Pipelines, a run with its jobs by stage, a job's log
  by page and tailed by the JobLog island, failed tests linked to their lines, artifacts, a merge request's Checks, a
  commit's runs, Settings › Pipelines. Differences: **an approval is for one head and its pusher**, until every
  account whose code runs has had a merge request merged by another account (decided with the user; it replaces
  "the approval covers later heads"), and an outside run is held to `outsideRunMaxJobs`; secrets and environments are
  a Maintainer's, and an environment's secrets go only to runs of protected refs or its `allowedRefs`, never a merge
  request's; untrusted runs read no protected cache and their pools never pull; artifacts stream from the engine
  (`send#RunArtifact`), and a file that can run script is an attachment; a log page is at most 256 KB; a hidden
  repository runs nothing and sends no webhook or mirror push (`check#Outbound`). Done when: a red run keeps the merge
  box closed in the engine's tests (the fake host type, real `git` pushes, the runner in the test's process) and
  Mantle's `SmithyPipelines` (a failed run's required context blocks the merge); one container on a real Docker or Podman socket is the opt-in
  `ci_docker` test. Not built: deploys (built in DG10), a runner for an image without `moqui` (DG13), Windows
  registered runners, the `SmithyPipeline` walk, the phone-width check of the pages. Not shown: `test-framework` in a
  container on another machine, which waits for DG9's runner host.
- **DG6**, Nov 14, 2026: the forum inside Smithy, the lists, and the moderation layer's part. Mantle: a group's or a
  repository's forum is a category its scope binds (`setScopeForum`), read by who views the group or repository; a
  list is a category in list mode with its own `List-Id`, `List-Post` and `List-Archive`; `importMbox` reads an
  archive from `pass@import-dir` (threads by `Message-ID` and `References`, authors as profiles with no account and
  no stored address, safe to run twice); `inviteListMembers`, with day limits by trust level; mail to a list from an
  address that is no account's is held, answered once and posted when the address is verified; a repository and a
  group are review targets (`reportSmithyTarget`, `hideSmithyTarget`); mail the gateway marked as spam is held; a
  group's report address files a confidential issue for an account and holds the message for its Owners otherwise;
  day limits for repositories, groups, forks and runs; `convertTopicToIssue`. Framework: `Authentication-Results`
  counts only from an authserv-id in `smtp-server@authserv-id` ([Mail-Inbound](../docs/interfaces/Mail-Inbound.md)), and
  one list of reserved paths (`ec.web.reservedPaths`). PASS: the forum's own screens inside a group's and a
  repository's shell, by a scope and a link base in `Shared/View.js`; Settings › Forum with the list, the import and
  the invitations; the scope's moderation, Report and Hide; the held report's and held mail's pages. Differences: a
  report on a repository or a group is decided by site staff or a moderator of the scope above who is no Owner of it,
  and reporters are named to staff only; a report sent to a report address is always a report; a topic becomes an
  issue only from the repository's own category or those above it; a fork of a hidden repository is hidden and a
  hidden one is not forked; only site owners link a category (never to a wider audience) and set a list's mode and
  address; a held report's link writes nothing and its page's form claims, so a mail scanner files nothing; the
  archive is named by file and checksum, not uploaded. Done when: Mantle's `MailingLists` (a small mbox imported
  once and again with nothing added, a list's own headers, mail from no account's address held and posted once
  verified, spam held), `SmithyModerationTargets` (a reported repository hidden, Not Found in git too),
  `SmithyHeldReports`; acceptance: `SmithyWalk`'s second feature (a group's forum at 390 px).
  Not built: the scope's moderation pages rendered in a spec, the phone width of the moderation and settings pages, a
  scope's forum on a remote PASS frontend. Not shown: a real list archive and a real Discourse backup imported on
  staging, and mail through a real gateway (rehearsals for DG9).
- **DG7**, Nov 14, 2026: the site. Mantle (`mantle.smithy.SmithySiteServices`): a group's landing from a Markdown page
  of a content repository; a repository's docs at a ref with contents, pages and search, bounded and cached; releases
  on Mantle's release by tag, with notes through the gate, an announcement in the news category, and assets with
  SHA-256; the component directory from `component.xml` at the default branch and at releases, and a group's
  `addons.xml`; one search over topics, issues, merge requests, docs and repositories, each by its own access rule;
  redirects by site owners (a CSV import too), resolved before Not Found. Framework: reserved sub-paths
  (`ec.web.reservedSubPaths`), so `/.well-known/security.txt` is a page again. PASS: the Overview with its landing,
  Explore's components, Search, Docs with a ref picker, Releases and a release, `addons.xml`, Site › Redirects.
  Differences: a release takes only a trusted, successful run of the tag's commit and references its artifacts
  rather than copying them; a non-public repository's release is not announced to a wider category; `addons.xml`
  lists public components, and their archives (and a visitor's archive of a public repository, at a branch or tag)
  open with no login; a redirect cannot shadow a live path or answer itself; Search's place is `?in=`, and docs
  search is the Search page; a redirect is not edited on the page (deleted and added, or imported). Done when: old
  paths through the resolver and the redirect rules (`SmithyRedirects`, PASS's `Smithy`), `SmithyComponents`,
  `SmithyDocs`, `SmithyReleases`, `SmithySearch`. Not built: the site's acceptance walks, the phone-width check in a
  browser, pinning on a page, a group's Releases page. Not shown: the inventory's old links of moqui.org and
  forum.moqui.org (I4 is filled before DG9), and `component-get` from a staging host.
- **DG8**, Nov 14, 2026: GitHub. Framework ([Git-Hosting](../docs/interfaces/Git-Hosting.md) "Push mirrors",
  "Fetching refs", "Outbound check", "Imported merge requests"): F6, `GitRepositoryMirror` rows kept with the delete
  right, pushed after each change over HTTPS (git's smart HTTP on the framework's client) or SSH with a pinned host
  key, forced to match, with `deleteRefs`, one push at a time across a cluster (a lease), a back-off from a minute to
  six hours, the outbound check and the webhooks' address rules; the credential encrypted, kept out of every error,
  given again for a new destination, and its giver's right checked at each push (a mirror whose giver lost it
  pauses); `fetch#GitRefs`, held to a push's rules with authorization on; `create#MergeRequest` imported (number,
  state, dates, author, no event; the importer counts as an author); the `sso-linked-service` hook after a real SSO
  sign-in. Mantle: the GitHub importer (`SmithyImportRun`, `SmithyImportMap`): labels, milestones, issues with their
  numbers, comments and reactions, pull requests as imported merge requests in their final state with reviews and
  line comments and their heads by `fetch#GitRefs`, in steps of a job that wait on the rate limit, resume from a
  cursor and make nothing twice; people as placeholders by GitHub id and login (`gh-<login>` when not free); old
  GitHub paths redirected for public repositories. A placeholder is claimed through `handle#SsoLinked`, by an
  OctGitHub flow whose endpoints are exactly GitHub's own (or a GitHub Enterprise host's), recorded as
  `SmithyGithubLink`, and again when a proven account's site membership becomes active. Mirrors in Smithy are a
  Maintainer's, stored as the Maintainer, with a failure told to the repository's Maintainers and Owners. PASS: Group
  Settings › Import, an import's page, the operator's list of imports, Repository Settings › Mirrors. Differences:
  imported merge requests start hidden until Smithy's row is written, and stay headless when the head never arrives;
  a private GitHub repository is refused into a wider target without `publishPrivate`; GitHub logins are matched by
  id first, so a recycled login claims nothing; the token is in no receipt, report or error; caps on imports and
  placeholders. Done when: on recorded API responses, `SmithyGithubImport` (numbers kept, a second run adds nothing,
  a resume after the rate limit's wait, a placeholder claimed through the hook); a push mirror over HTTPS to a local
  server, forced to match (moqui-git `mirror::`), and `SmithyMirrors`. Not built: a sync in both directions (§9).
  Not shown: the importer against GitHub's live API (never run against GitHub), an SSH mirror end to end, a real SSO
  sign-in round trip with GitHub, and a mirror on GitHub kept current; each is a rehearsal for DG9.
- **DG10**, Nov 14, 2026: deploy environments and the gate. Framework ([Pipelines](../docs/interfaces/Pipelines.md)
  "Deployments", [Component-Deploy](../docs/tools/Component-Deploy.md) "The gate"): a `GitCiEnvironment` names its
  target (`targetUrl`, https or http to a loopback IP literal), the secret the target issued (at least 32 characters,
  encrypted, never read back and never sent; a vault item since M3), `cloneUrl`, `requiredPipeline`,
  `approvalRequired`, `allowedRefs` and `dataTypes`; `request#GitDeployment` (a protected branch or one in
  `allowedRefs`, at its head) queues the required pipeline with the deploy event through the engine, so the run check
  decides; when the run passes and an approver
  (never the requester) has decided (`decide#GitDeployment`), the deploy step, claimed once, reads `component.xml` at
  the commit, asks the outbound check and posts a signed attestation (v2, HMAC-SHA256 over the repository URL,
  branch, commit, component, pipeline, run, environment, deployment, audience, data types and time) to the target's
  `deploy#AttestedComponent`; each move is the status `deploy/<environment>`. The target's `component-deploy`
  verifies the signature, its age, the audience (one of `public-urls`) and the `allow` entries (component, repository
  URL, branch), refuses a replay by one conditional claim under a cluster-wide lease, and with
  `require-passed-run` refuses an unattested deploy, update or load. Mantle: environments with a write-only token and
  data types, `findDeployments`, `getDeployment`, `requestDeploy` (Developer), `decideDeploy` (a Maintainer, never
  the requester), `cancelDeploy`, and a notice to Maintainers and Owners of a deployment that waits. PASS: Pipelines'
  Deployments tab, a deployment's page with Approve, Refuse and Cancel, and the target fields on Settings › Pipelines ›
  Environments. Differences: **an approved run does not approve its deployment**: `decide#GitDeployment` is the one
  approval step, and a branch named by `allowedRefs` alone waits for an approver whatever `approvalRequired` says;
  the gate's whole element is read once at start (restart class), since a reload must not turn it off; a bad
  signature and a server with no secret are one generic refusal, counted as a failed sign-in; addresses and the
  target's error text are a Maintainer's, and public statuses say only Deployed, failed, refused or cancelled; Smithy
  has no approver groups. With an eye to [Vault-Instances](archive/Vault-Instances.md) §4.6, the token was read in one
  place so it could become a vault item, and `decide#` stays the one approval step. Since M3 (Nov 20, 2026) the
  token is an operational vault item (`GitCiEnvironment.vaultId`), not an encrypted field, and an environment may
  name an `InstanceEnvironment` that deploys over the manager link ([§8.6](#86-deploys)). Fixed on the
  way: `component-deploy` was left out of the conf merge, so a runtime conf could not turn the gate on; and inside a
  transaction with the cache on, a held insert was not seen by the conditional update that moved it (the frame's rows
  are now written before such SQL). Done when: in moqui-git's tests a request runs its pipeline and the step posts an
  attestation that a fake loopback target verifies (approval, refusal, cancel, a failed pipeline, an unprotected
  branch waiting, the step claimed once by four threads, the token in no request, answer or row); in moqui-devkit's
  the gate refuses unattested, stale, forged, altered, replayed and wrong-audience deploys and takes a good one;
  Mantle's `SmithyDeployments`, PASS's `SmithyDeploy`. Not built (DG13 unless marked): an owner's environment (a
  repository's only); a private repository's fetch by the target; a tag or a commit that is not the branch's head;
  deploying the framework (a new archive or image; it is not deployable here; Future-Plans); the hosting REST for
  deployments. Not shown (DG9 H): a real deploy
  between two instances, `deploy#AttestedComponent` over HTTP through its REST resource (it is called as that
  resource calls it, with no user), and moqui.org's demo and production environments, rehearsals for DG9.
- **DG11**, Dec 4, 2026: the Forgejo-compatible API, acetousk's `smithy-forgejo-api` branches of Nov 23 merged in
  mr-pass and mr-mantle (the author has signed `AUTHORS.md` in mr-moqui, mr-pass and mr-mantle; no conflicts with the
  three weeks since). mr-pass: the `SmithyApi` filter (`script/SmithyApi.js`) on `/api/v1/*` answers where a site
  mounts Smithy at `/` and passes every other request to the framework; it signs out any session and signs in only
  `Authorization: token` or `Bearer` with an access token (`ec.user.loginUserKey(key, "git")`, a key of kind `token`);
  each route calls the Facade operations the pages call, and `Facade.js` `checkLoginKey` lets an access token call
  `SMITHY_API_OPERATIONS` only while the filter runs (`passSmithyApi`, cleared in `finally`); answers are `no-store`.
  Routes: the server, repositories, pull requests (list, get, `.diff`, create, edit, merge, commits, files, reviews,
  reviewers), issues, comments, labels, reactions, timeline, assignees, statuses, branches, git commits and contents,
  paged by `limit` and `page` with `X-Total-Count` and `Link` (design-smithy §4.5). mr-mantle: `pulls/<n>` is a
  compatibility form of `-/merge-requests/<n>`, the `html_url` the API gives. Fixed in the merge's review: a
  members-only repository answers `internal: true` (it compared with a code Smithy does not have). Differences: an
  access token, until now for git and the git REST, also writes issues, comments and merge requests through this API,
  with its account's rights (Attack-Surface-Apps-PASS); through a remote PASS frontend the authority refuses access
  tokens, so the API is local mode only. Done when: `SmithyApi` (sign-in and refusals, a private repository Not Found
  to a stranger and to nobody, members-only as internal, merge requests made, paged, filtered, read, diffed,
  commented and merged, a stranger's merge refused, the mount rule), with `ForumAccess`, `Smithy`, `SmithyAccess`,
  `SmithyPaths` and `SmithyGithubImport` for the changed `checkLoginKey` and compatibility forms. Not built:
  `pulls/{n}/update` (Smithy has no update of a branch from its target), labels on a merge request (Smithy's have
  none), a user search by part of a name, a repository made under `user/`, binary contents, remote mode; to
  Future-Plans with the rest when the plan is archived, unless cutover needs one. The review's two findings are in
  DG12. Not shown: `tea` itself against a staging host (DG9 H).
- **DG12**, Dec 4, 2026: Smithy's page gaps. mr-pass and mr-mantle: pinning on Repository Settings for an Owner of the
  group (`canPin`, `updateRepository`'s rule); a group's avatar, uploaded on Group Settings (staged as an avatar and
  scanned), served at `<group>/-/avatar` to who views the group (Forum's `getAttachment` asks `SmithyCore.js`
  `groupAvatarVisible`) and shown in the group's header and rows; a group's Releases (`findReleases` by group) as a tab;
  a commit's message with `#n`, `!n` and a task's key linked only to what `getCommit` lists for the caller (a key to a
  Reporter only, as `getIssue` gives it); one file with a new issue or a comment, staged on the conversation, or for a
  new issue by who may file one in the repository (`stageAttachment` with `repositoryId`, `SmithyScope.js`
  `issueUpload`, Not Found where issues are off), listed under the post and downloaded at `-/attachments/<id>/<name>`.
  DG11's review: the Forgejo API's links are `http://` with the port only for a plain-HTTP request (`baseOf`), and an
  anonymous request is held by the `pass-smithy-api-anonymous` rate limit. Differences: the Commits list's summaries are
  not linked (each is its commit's link); a key is not linked for a reader below Reporter; issues off is Not Found for a
  new issue's file, as for the issue. Done when: `Smithy`, `SmithyApi`, `SmithyReview`, `SmithyAccess`, `Media`,
  `SourceRules`, and mr-mantle's `SmithyRepositorySettings`, `SmithyIssueProjection`, `SmithyIssues`, `SmithyEdit` and
  `SmithyReleases`; `moqui lint --screens` with no parse failure. Syntax highlighting, the same day, in the browser with
  the vendored highlight.js (the user's choice over a Rust crate on the server): the framework's `moqui-highlight.js`
  highlights each `[data-code]` line of a block that names its file (`data-highlight-file`; `file` together, `lines`
  each alone, a line with word marks left), loading the library and its light and dark styles on first use, under CSP
  `script-src 'self'`; `m-code`'s pure helpers moved to `MoquiLib.js` (`moqui.code`) so both use one copy. Smithy's
  file, blame and diff pages (a commit's, a comparison's and a merge request's) mark their lines; without JavaScript
  they are plain. Checked: webroot's `WebrootVue.qvt.markdown` (the highlighter's page test and `m-code`'s helpers) and
  `MoquiLib`, mr-pass's `Smithy` and `SmithyReview`, moqui-core's qvt screen tests (but
  `bundled_screens_are_precompiled`, whose desktop bundle the merged Phase 6 left stale: it fails without this change
  too). Not built: an image shown inline in a post; more than one file a post from these forms. Not shown: the pages in
  a browser, and a real upload through the scanner (DG14's walks; the scanner's upload is DG9 H's, with a real
  scanner).
- **DG13**, Dec 4, 2026: the framework's gaps. mr-moqui: the hosting REST has `environments` and `deployments` (list,
  request, one by id, decide, cancel), a deployment answered only under its own repository's path, its writes asked of
  the keeping application (`deployment.request`, `.decide`, `.cancel`; Smithy names its own operations); the refused
  pushes for review are `GitReviewRefusal` rows counted on every member, and what a repository's refs reach is forgotten
  on every member at once (the cluster topic `git-reach`; the rows are `cache="never"`, so no invalidation told the
  peers), where the fork and delete checks were under the cluster lease already (Git-Hosting said one node's lock);
  `request#GitDeployment` takes an older commit of the branch and a tag (`refs/tags/...` along `branch`), each branch
  and tag protected or named by `allowedRefs`, and the deploy step mints a fetch token (`mqcd_`) beside the attestation,
  served as a job token's fetch is but with the commit's whole history, so the target is given the branch at the
  deployment's commit: a private repository deploys, and so does a tag's or an older commit; the target (moqui-devkit)
  fetches with it and stores it nowhere; an owner's environment (`ownerId`, the application's) serves a repository with
  none of the name. D11's check: the built-in pipeline stays on `moqui-build`, since the server's image has no `moq`,
  git or Node and a read-only tree (Pipelines, The built-in pipeline). mr-mantle and mr-pass: a top-level group's
  environments, its Owner's, on Group Settings › Pipelines and read only on its repositories', which deploy to them.
  Differences: a tag's or an older commit deploys only to a target that fetches from this server (no `cloneUrl`, no
  managed instances); the deploy token is sent beside the signed text, not in it; a repository's secret is scoped to its
  own environments only. Done when: moqui-git's REST, reach, shared, review, deploy (a tag deployed through its fetch
  token to a fake target that fetches with it; an owner's environment) and job fetch tests; moqui-devkit's deploy tests
  with the git feature (a one-time token kept nowhere); Mantle's `SmithyDeployments`, `SmithyDevAide` and
  `SmithyPipelines`; PASS's `SmithyReview`, `SmithyDeploy` and `Smithy`. Not built: the static `ci-run` for an image
  without `moqui`, moved to [Future-Plans](Future-Plans.md#git-hosting-and-ci) (the user's call, Dec 4); the Deploy
  form's choice of a tag in Smithy. To §15: Windows and macOS registered runners, deploying the framework from a
  pipeline, a sync with GitHub in both directions.
- **DG14**, Dec 4, 2026: walks and checks. mr-pass's acceptance suite: `SmithyAccessWalk` (every operation of the
  schema in a table with its need: a private repository or group answers an account with no role exactly as one that
  does not exist; signed out, every operation that needs more than any asks for a sign-in or is Not Found, and a
  members-only repository answers as one that does not exist while a site member reads it; a Reporter, a Developer, a
  Maintainer and an Owner of a private repository each read it and are served by no operation needing a higher role);
  the client walks `SmithyPipelineWalk` (a failed required check blocks the merge box and a passed one does not; the
  run, the job's stored log and the failed test linked to its line; 390 px) and `SmithySiteWalk` (a group's landing,
  Docs at a tag and at main, Releases, Search, `addons.xml`, a stored redirect and a path in another case; at 390 px
  the group's Owner's settings and the scope's moderation pages), on `SmithyWalkFixtures`; and `SmithyDeployWalk`
  (server side, through Smithy/Do and the pages: a Maintainer's environment, a Developer's request waiting for the
  pipeline, the Developer refused a decision, the Maintainer's refusal and the Developer's cancel, each asked again,
  and the list). Regression: `Smithy` renders each of the scope's moderation pages once (the queue, a review, a member,
  the log, Report and Hide). Found and fixed: an old path of the site's table under the Smithy mount was Not Found,
  since the name lookup's refusal marked the request's transaction for rollback and the table was then not read (the
  lookup is in a transaction of its own; `Smithy` checks it); an old path outside a host's conf mounts never reaches
  the site (pass `Deployment.md` says so). DG3's readers traced: a non-Owner holding a row on a confidential issue's
  task (a stale assignment, or one given before) saw it in Mantle's `get#MyTasks`, CalDAV's task list and Marble's My
  Tasks and Task Detail, and was told of it by the assignment notice and its reminders; a timesheet named it to an
  approver who is no Owner. Each now asks `get#HiddenTaskIds` or `check#TaskHidden` (a reminder is marked sent, a
  timesheet row keeps its hours without its name or project), and `check#TaskParty` refuses a non-Owner on it in
  `add#WorkEffortParty`, `replace#WorkEffortParty` (BOSS's reassign and field edit) and Marble's `addAssignment`
  (Mantle's `SmithyConfidential`, Marble's `MyAccountRecords`). Differences: the deploy walk plays the pipeline's pass
  and stops before the target, whose token opens only under a lease a vault member's client approves (the HTTP path
  is moqui-git's `ci_deploy_tests` against a loopback target, and DG9 H's rehearsal); the phone widths are checked
  inside the walks, not in a sweep. Done when: each new acceptance spec passed alone, with `SmithyWalk` again since
  its fixtures grew; the regression specs of what changed (Mantle's `SmithyConfidential`, `WorkMyTasks`,
  `WorkTimesheets`, `CalendarServices`, `WorkProjectServices`, `WorkProjectItems`, `PeopleChecklists`, `PeopleCases`,
  `MaintenanceManagedWork`, `SupportAssignment`; BOSS's `Tasks` and `WorkItemDetail`; Marble's `MyAccountRecords`;
  PASS's `Smithy`).
- **DG9 G**, Dec 4, 2026: the public group server, generic. [Run-Deploy](../docs/Run-Deploy.md#a-public-group-server)
  has it as a topology (its row, and a section beside the dev group server's: the site at the root, accounts, `db`
  repositories, git over SSH by key, runners and their pools and retention, mail, backups), with an example conf,
  [`conf/public-group/`](../runtime/conf/public-group/README.md) (`MoquiPublicGroupConf.xml`: Smithy at `/` with the
  Forum, Account and Members; `ssh-server` `git-any-account` and `access="key"`; `dav-server` `sftp-drives="false"`;
  the anonymous share of the git threads; the MTA in moqui with the listener turned on in `.env`; the nightly backup).
  A restore drill, `scripts/restore-drill.sh`: a scratch instance makes a `db` repository of two commits, an issue, a
  forum topic and a run with its log in the content database (mr-pass's `RestoreDrillSource`), `moqui save-db` dumps
  both databases, `moqui load-save` restores them into an empty second runtime, and `RestoreDrillCheck` reads it all
  back there through Smithy (skipped where nothing was restored). [Contributions](../docs/dev/Contributions.md):
  on Smithy the `agreement/authors` check is the answer, the `gh` commands stay for GitHub. Differences: the drill
  dumps with `save-db`, the same `pg_dump` format as the nightly job, since the job's service skips in a test process
  (it has no embedded cluster of its own); and a restore needs the source's keys, not only its dumps: the drill copies
  the test runtime's dev seal, and Run-Deploy now says to keep a production server's recovery bundle (`moqui operator
  export-seal`) and `.env` offline beside the backups, where it said `.env` alone. Done when: the drill passed (and
  its check, before its skip was added, failed on a fresh database); the conf parses, merges and passes the schema (moqui-devkit's `runtime_conf` tests).
  Not built: the drill of an incremental archive.

---

## 14. Tests and docs

**Tests**, by [the testing skill](../.agents/skills/testing/SKILL.md) and the two suites:

- Regression specs for each rule, in the component that has the rule: Mantle's for access, projections, numbers and
  the agreement; the framework's for anonymous read, paths, forks, push-to-review, the push client and the engine.
- One access spec for the app, `SmithyAccess`, as PASS's other apps have one: every operation against anonymous, a
  signed-in stranger, and each role, on a public, a members-only and a private repository.
- Git protocol tests with the real `git` client, as the hosting tests run it (askpass, credential helpers and global
  config off).
- The engine against a fake host type in regression; the container driver against a real Docker and a real Podman
  is an opt-in test.
- Importers against recorded fixtures (a small mbox, a recorded set of API responses); a run against the real
  services is a rehearsal by hand, on staging.
- Acceptance walks, written with their phase: an outside contribution end to end (DG4), a pipeline end to end (DG5).
  No sweep of Smithy's screens in regression.

**Docs** that change as phases are built (done, Dec 4, 2026, unless marked):

- [Run-Deploy](../docs/Run-Deploy.md): the public group server as a topology and a section, with a restore drill (done,
  DG9 G); the dev group section, whose "Not built" list shrinks.
- [Git-Hosting](../docs/interfaces/Git-Hosting.md): anonymous read, paths, forks, push-to-review, mirrors, and its
  Limits.
- A guide for pipelines and runners, [Pipelines](../docs/interfaces/Pipelines.md); [Build-Test](../docs/Build-Test.md)
  links to it.
- [Contributions](../docs/dev/Contributions.md): the check on Smithy beside the `gh` commands for GitHub (done, DG9 G);
  the Issue and Pull Request Guide's URL when the guide moves (**open**, DG9 C).
- `pass/docs/Deployment.md`: Smithy as an app; `pass/README.md`.
- The [README](../README.md)'s repository links, and the forum badges of the components' READMEs, at cutover
  (**open**, DG9 C).
- [Remaining-Work](Remaining-Work.md): each item built leaves it.

---

## 15. Later

- Runner and server drivers for Kubernetes, AWS and other providers' APIs (D19).
- The wider spam and moderation framework, with internal mail and chat in it
  ([§6.4](#64-moderation-and-spam-one-layer)).
- Code search (F12), and search inside a repository at a ref.
- Moqui as an identity provider, so a dev instance and other tools sign in with moqui.org. Run-Deploy lists it as not
  built.
- Passkeys for accounts.
- The Publishing app, in place of the announcements category.
- Security advisories: a confidential issue that is published with its fix.
- A merge queue; a preview instance for a merge request, started as a runner is.
- Registries: container images, and whatever a component's release needs beyond a file.
- Issue forms and merge request templates as files of a repository.
- Remote PASS frontends for Smithy, for sites that keep no business data on the public machine.
- Signed commits and tags shown as verified; SHA-256 repositories; partial clone.
- Federation between Smithy servers.
- Registered runners on Windows and macOS (a machine of that platform runs `moqui ci-run`; steps run with `sh -c`
  today), and the Dev AIDE's platform checks on them (DG13).
- Deploying the framework from a pipeline: a new archive or image to an environment (M3 deploys an image to managed
  instances by hand from System › Instances; DG13).
- A sync with GitHub in both directions, which [§9](#9-github) refused for the first version (DG13).

---

## 16. Risks and open questions

Each has what this plan proposes. An answer is added under its question with its date. Open on Dec 4, 2026: 11, 13
and 14, for DG9 C.

1. **The hosting provider.** Not chosen. Proposed: DG0 compares three by [§4](#4-topology-and-deployment)'s list and
   by price, and DG5's first driver is `docker` on a rented machine, so the choice does not hold up CI.
   - Answered Nov 11, 2026: start with the standard Docker and Podman interfaces, and build the images from the
     existing `podman/` files; Kubernetes, AWS and the like come over time, later (D19, [§4](#4-topology-and-deployment),
     [§8.3](#83-runners)). The provider is then any that rents a machine, and no comparison is needed first.
2. **`local` or `db` repositories on the first server.** `local` clones fastest and is the kind the docs name for
   code; `db` is in the database backup and is what a cluster needs. Proposed: `db`, so there is one thing to back up
   and no move later, after DG1 measures clone and push of mr-moqui's history against Git-Hosting's table.
   - Answered Nov 11, 2026: `db` repositories in Postgres for Moqui itself, partly to keep the data in one place for
     backup and for copying an instance (D16). DG1 still measures.
3. **D8 against Projects' Chatter.** An issue's outward conversation as forum posts, and its internal notes as
   Chatter: two kinds of message on one work item. Proposed: yes, as the Client portal separates the messages for the
   client from Chatter; DG0 checks that a forum topic can belong to a work item without a category of its own showing
   in the forum.
   - Answered Nov 11, 2026: yes, reuse and share what the forum has (D8, D18). What is left is the design's: where
     an issue's topic lives so that its scope is the repository's category and it does not show in the forum's lists.
4. **Posting by mail without an account.** Google Groups allows it; the forum requires a verified account. Proposed:
   every subscriber is an account, made by one click in the invitation; mail from an unknown address is answered once
   with that link, and held.
   - Answered Nov 11, 2026: every post needs an account with a confirmed email address, by mail as on the pages (D17,
     [§6.3](#63-the-mailing-lists)).
5. **A text edit in Smithy.** Fixing a typo in the docs from the page is common on GitHub. D14 says Smithy never edits
   code. Proposed: allow it as a commit to a new branch (or to `refs/for/`) that opens a merge request, through the
   hosting services' own write, for any file under a size: nothing runs, and review is where it is checked.
   - Answered Nov 11, 2026: yes, include it; an edit on the fly with a commit is very useful (D14,
     [§5.7](#57-editing-a-file-on-its-page)). It also commits to the branch itself where the account may push.
6. **The pipeline file.** `ci.xml` with an XSD is Moqui's way and gets the editor's help; YAML is what people know
   from elsewhere. Proposed: `ci.xml` only.
   - Settled Nov 13, 2026: taken as proposed (design-smithy §20), and built so in DG5.
7. **Security reports.** Today a Google Group. Proposed: a confidential issue ([§5.5](#55-issues)), and
   `security@moqui.org` as an address that files one from any sender, the one address that takes mail from a
   non-member.
   - Answered Nov 11, 2026: confidential issues, filed with an account as any issue is, and read and edited only by
     the owners of the project or group; and a `security@moqui.org` address, once moqui.org has a mail server, which
     it does not today (D6, [§5.5](#55-issues)). With D17 the address does not post for a sender without an account.
     Confirmed the same day: the reporter keeps seeing their own report and the owners' replies to them, and mail
     from an unconfirmed sender waits as a held item the owners can read.
8. **Who may create groups on moqui.org.** Proposed: personal repositories and forks for any verified account, with
   small quotas; a group by request, approved by an operator, for open source Moqui components.
   - Settled Nov 13, 2026: taken as proposed (design-smithy §20); DG2 built the create policy as a site setting.
9. **Issue numbers.** A number per repository beside the work item's key means two names for one item. Proposed: keep
   both; the number is what the public sees and the key what Projects shows, and each finds the item.
   - Settled Nov 13, 2026: taken as proposed (design-smithy §20, `#n` an issue and `!n` a merge request), built in
     DG3.
10. **Open CI's cost and abuse.** Anyone's merge request can ask for minutes. Proposed: approval for a first
    contribution, a pool without secrets for outside runs, quotas, and no runs at all for a personal repository
    without a quota an operator gave.
    - Settled in DG5 (Nov 14, 2026), with the user: as proposed, except that an approval is for one head and its
      pusher, until every account whose code runs has had a merge request merged by another account.
11. **Mail reputation.** A new domain that starts sending list mail at volume is throttled. Proposed: move the lists
    one at a time, smallest first, after the forum's own notifications have been sent from the domain for some weeks.
12. **One person, two accounts.** A maintainer is an internal account in BOSS and a member in Smithy. Whether an
    internal account signs in to a PASS site as itself is DG0's check of design-forum §5.1; the plan assumes a
    maintainer's role in Smithy comes from the same party.
    - Settled Nov 13, 2026 (design-smithy §20): a role is the party's, so a maintainer's internal and public accounts
      hold the same role.
13. **Trust in our own host.** A project hosted on its own software loses its tools when that software fails.
    Proposed: the GitHub mirror stays for the code, backups are restored on a schedule, and the runners and the
    server are on different machines.
14. **Everything in the database** (D16). Repositories, LFS files, run logs, artifacts and caches in Postgres make
    backup and copying simple and make the database large. Proposed: retention times for logs, artifacts and caches
    from the start, the size watched in Monitor, and F11 when it is needed.
