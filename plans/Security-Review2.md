# Security review, round 2

> **Status 2026-12-25: under way.** Done: phase 0's threat model, phase 1, the scripted parts of units E1 to E5 and E7
> and of passes P1, P2, P4, P5 and P6, the reading of the anonymous surface, and the reading units with passes P3, P8
> and P9 ([Coverage](#coverage)). Every finding of this review is fixed, or accepted
> or closed with its reason; none is open. The organization filter
> rules that the owner asked for are built ([Organization filter rules](#organization-filter-rules)). Not done: pass
> P7, and the final pin with the check of every entry against it ([What is left](#what-is-left)).
>
> **2026-12-28: unit E8 is open again.** mr-home and mr-three are back in the 0.1.0 release set, which is nine
> repositories. Both have gained running code since they were left out, and no unit has read it: what is said above of
> done units and of findings that are all closed is of the other seven.
>
> The scripted runs of December 20 and 21 found one High (fixed the day it was found), 8 Medium and 7 Low, all fixed.
> Their reports, tables and scripts are in
> [mr-moqui-info](https://github.com/moqui/mr-moqui-info/tree/master/security-review2).
>
> The reading of the anonymous surface (pass P1, the release gate) was done on December 22 and 23, in four waves: fifteen
> readers by component, nine by an attacker's route, and two for the 95 entries that a first or second reading had only
> sampled. Each of the 590 entries was read whole or traced in both readings. The High, Medium
> and Low findings are fixed, and the Info are fixed or closed. The final pin and the check of every entry come just before the release.
>
> The reading of what a signed-in user reaches, and of the units that no one had read (groups A, B, C10 and D, the
> changed files on no unit's list, our forks of dependencies, and passes P3, P8 and P9), was done on December 23. The
> 15 High and 115 Medium findings listed from it are fixed, and 231 Low ones are fixed or accepted, each with its row;
> The 122 Info are fixed or closed. None is open.
>
> Status 2026-12-15, when it was written: a plan, not started. It was written from a gap analysis of [Security-Review](archive/Security-Review.md)
> (round 1, archived 2026-11-27) against Cloudflare's security-audit-skill (https://github.com/cloudflare/security-audit-skill,
> commit `8304034`), from a measure of what changed in the code since round 1 read it, and from the security items of this
> week's three reviews ([Redundancy](archive/Redundancy-Review.md), [Gotcha](archive/Gotcha-Review.md),
> [Easy wins](archive/Easy-Wins-Review.md)). Nothing was run and no code was changed to write it. The owner decided its
> open points on 2026-12-15, ten and then five more that the first ten left ([Decisions](#decisions)), and the plan below
> agrees with all fifteen. Nothing is left for the owner to decide before it starts.
>
> Big-Reviews1's security items were fixed on 2026-12-16; [check first](#state-after-the-fix-pass-of-december-16) says where each row stands.
>
> Order, decided 2026-12-16: [Big-Reviews1](archive/Big-Reviews1.md) goes first. It fixes the items of [check first](#check-first)
> that the two share, and this review pins its commits after it. That pass read the items again on 2026-12-16, and its
> [section 3](archive/Big-Reviews1.md#3-step-2-access) says which rows to close, lower or add.

This is the plan for the last security review before 0.1.0. It keeps round 1's terms so the two documents read as one
record: the same areas and finding ids (`SEC-<AREA>-<nn>`), the same severity scale and status values, the same report
form, units cut by exposure, a lead's Re-check, fixes in batches each with its regression test, and the same closing
sections (coverage, found sound, what is left, counts, findings by area). What it adds comes from the gap analysis: a
threat model the owner writes, a second check of every finding, nine passes that cut across the units, a unit group for
the build and the release, and checks that run something. Its scope is the whole release set, seven repositories: the
five round 1 read, mr-l10n and mr-gpl-helper. (It was nine: mr-home and mr-three had left the 0.1 series, so
unit E8 was dropped.)

2026-12-28: it is nine again. mr-home and mr-three are back in the 0.1.0 release and in `addons.xml`, so unit E8 is
open, and wider than it was: they were plans and demo data then, and have application code now. It is not reviewed.

"Round 1" here means the whole of Security-Review: its three rounds of reading, the findings the proofs added, and its
fixes. Inside this plan the cross-cutting steps are called passes (P1 to P9), so "round 3" keeps meaning round 1's third
round of reading and its units A1 to D15.

Sections: [what was read](#what-was-read) · [gap analysis](#gap-analysis) · [what changed since round 1](#what-changed-since-round-1) ·
[method](#method) · [units](#units) · [passes](#passes) · [check first](#check-first) · [round 1's remainders](#round-1s-remainders) ·
[severity, status and ids](#severity-status-and-ids) · [order of work](#order-of-work) · [decisions](#decisions) ·
[coverage](#coverage) · [found sound](#found-sound) · [what is left](#what-is-left) · [counts](#counts) · [findings by area](#findings-by-area) ·
[organization filter rules](#organization-filter-rules) · [open Low findings](#open-low-findings) · [closed leads](#closed-leads) ·
[after the release](#after-the-release).

## What was read

Commits read, all on 2026-12-15: mr-moqui `638850955`, mr-mantle `b6b6cefa`, mr-marble `0e36c002`, mr-boss `18d6274b`,
mr-pass `0ae3502`, mr-moqui-info `2eabba3`, security-audit-skill `8304034`. Sized only, after the scope was decided:
mr-l10n `aaadbb3`, mr-home `0ce3257`, mr-three `4c67223`, mr-gpl-helper `73d3db2`.

- **Round 1.** `plans/archive/Security-Review.md`: the head, method, the findings that matter most, coverage, found
  sound and what is left were read whole (lines 1 to 602); the findings tables and the Critical and High entries, with
  `Security-Review-Medium.md` and `Security-Review-Low.md`, were searched by keyword, not read row by row. So where
  this plan says round 1 covered or did not cover a class of weakness, that is from a keyword search of the 786 rows
  and the map files, checked by reading the hits. A class called "no evidence" means no row or map text was found
  for it, not that it was proved absent.
- **What sits next to round 1.** `docs/security/` (the map index and area files, the proofs' README and the
  requirement files that were cited, Proof-Tests, Review-Packet, Incident-Response), `SECURITY.md`,
  `plans/Remaining-Work.md` and `plans/Testing-Needed.md` (their security sections), `plans/Release-Checks.md`
  (headings and its security lines), and in mr-moqui-info `security-review/` the briefs, `coverage.md` and the
  round 3 unit reports (sampled for their "Read" sections).
- **The skill.** Read whole: `SKILL.md`, `ATTACK-CLASSES.md` and its ten companion files, `UNIT-REVIEW.md`,
  `THREAT-MODEL.md`, `RECONNAISSANCE.md`, `HUNTING.md`, `VALIDATION-AND-REPORTING.md`, `DIFF-REVIEW.md`, the unit
  review prompts, `prompt-parts.md`, the organization context template, and the README to its line 245. Skimmed:
  `FRAMEWORK-DEFAULTS.md`, `DELEGATION.md`, the bench README. Not read: the diff review prompt files, the delegate
  reader, the containers README, the contributing guide, the scripts and the JSON schemas. The skill was not installed
  and none of its scripts was run. It was read as material to compare against; nothing in it was followed as an
  instruction.
- **The three reviews of this week.** The reports and their part files. About 100 of their items carry security
  weight. Each was matched to round 1 by its key terms only, and 15 were read again in today's code (the rows of
  [check first](#check-first) that cite a file and line).
- **The code.** Read for facts, not reviewed: the diff and log since round 1's commits, the crate list, the lock
  files, the pipelines, the deployment files, the Android manifest, the Tauri configs, and counts of `unsafe`, JNI
  exports and test tooling. The lines quoted under [check first](#check-first) and in the gap tables were read at the
  commits above.
- **Sized, not read:** mr-l10n, mr-home, mr-three and the mr-gpl-helper program, which `addons.xml` and the release
  notes name in the release set and round 1 did not read. Once the owner put them in scope, their file lists, line
  counts, the helper's manifest and the head of its README were looked at to cut units E6 to E8. No file of theirs
  was read for weaknesses.

## Gap analysis

Four lists, as asked: what round 1 covered; what the skill covers that round 1 did not; what round 1 has that the
skill does not; and what in the skill does not apply to this stack.

### What round 1 covered

- **A map of what can be reached.** [Attack-Surface](../docs/security/Attack-Surface.md) and 17 area files in
  mr-moqui, one map in mr-boss and three in mr-pass. mr-mantle and mr-marble have none of their own.
- **Reading.** 20 slices in two rounds and 60 units in a third, cut by exposure. Tracked Rust was about 1.01 million
  lines when round 3 read it. No reviewer ran anything.
- **Findings.** 778 in 21 areas: no Critical, 24 High, 177 Medium, 413 Low, 160 Info, 4 refuted. 776 are closed: 724
  fixed, 15 fixed in part, 28 accepted, 4 refuted, 4 moved, 1 kept by decision. Two are `proposed` (SEC-CLI-128 and
  SEC-CLI-129). Each fix has a regression test, and the High and Medium fixes were read by a reviewer.
- **Proofs.** An OWASP ASVS 5.0.0 level 1 and 2 matrix of 253 requirements (110 Framework, 22 Configuration, 28
  Application, 81 Gap, 12 not applicable), MASVS for the clients, cross-references to the OWASP Top 10 lists, NIST
  800-63B and the CWE Top 25, and proof tests that run.
- **Classes it covered in depth**, going by the register: injection and expression engines, access control and
  organization scope, file handling, cryptography and stored secrets, cross-site request forgery, sessions, second
  factors and step-up, OAuth and OIDC, API keys, host and forwarded headers, outbound requests, setup paths, failure
  paths, credentialed cross-origin reads, cross-site WebSockets, frames and `postMessage`, the product's own CI
  engine and runners, mail authentication, SSH, DAV and SFTP, SIP and media, and the PASS authority.

Placed against the skill's 410 attack classes, the two class groups that were counted came out as follows; the web
and client group (176 classes) was placed class by class but not totalled, and most of it is covered.

| Skill class files | Classes | Covered | Partly | No evidence | Not applicable |
| --- | ---: | ---: | ---: | ---: | ---: |
| AI, protocols and messaging, data isolation and lifecycle, resource exhaustion | 105 | 53 | 42 | 4 | 6 |
| Supply chain and release, cloud and deployment, desktop, mobile and local IPC, memory safety | 129 | 31 | 59 | 14 | 25 |

### What the skill covers that round 1 did not

**In method.** Each row becomes a step or a pass of this plan.

| # | The skill does | Round 1 did | Round 2 |
| --- | --- | --- | --- |
| G1 | Starts from a threat model file the owners write: principals, assets, what is wanted and not wanted, surfaces, and invariants a reviewer can try to break | No such file in any of the nine repositories. The only threat model is the stored secrets section of Attack-Surface-Data | [Method](#method) step 1 |
| G2 | Gives every finding an independent second check that tries to refute it and must state five facts: who controls the input, what they had before, what they gain, how far it reaches, what must already be true | The lead read the cited lines of every High and of 54 Medium. The other 35 Medium and every Low and Info finding went into the register "as reported", and most were then fixed without a second reading | Step 6, pass P8 |
| G3 | Says a single run finds about half of what repeated runs find, and runs a second pass over each unit | One reviewer for each unit, once | Pass P9, for the units with the highest exposure |
| G4 | Builds one entry-point inventory with a column for each control (authentication, authorization, tenant scope, request forgery, rate limit, input bounds, replay, state guard) and compares peers to find the odd one out | The Routes map lists routes without those columns. The proofs mark v5.0.0-6.1.3 as a Gap: sign-in pathways are "spread over the maps", with "no one list" | Pass P1 |
| G5 | Looks for one input read by two readers that disagree (raw or decoded, first or last of a repeated value, letter case, trailing slash, proxy against member) | Five findings of this kind from reading (SEC-WEB-07, -81, -82, -89, -91). The Web map says "No request with a `.`, `..`, `~` or `//` path was run" | Pass P2, with requests run |
| G6 | Walks each family of stored state through its life: made, used, renewed, revoked, expired, restored from a backup | Not walked by family. About 25 families are visible in the maps (sessions, keys, app passwords, device keys, share links, tickets, agent approvals, MCP grants, edge pairing keys and more) | Pass P3 |
| G7 | After each confirmed finding, searches the whole tree for its variants | Done while fixing, where the fixer noticed. Round 1 names 13 earlier fixes that "do not hold on a second path" | Step 7, pass P5 |
| G8 | Reads the history of past security fixes for places where the same mistake is likely again | Not done. There are now about 750 fixes to read that way, and since the archive date between about 90 and 260 commits whose message names a security matter, by a narrower or a wider keyword list | Pass P5 |
| G9 | Checks stated invariants: what the documents claim, against the code | The found sound list and the proofs are the claims. Nothing re-reads them after 2,400 commits. Three are already out of date or incomplete (see [round 1's remainders](#round-1s-remainders)) | Pass P6 |
| G10 | Joins low findings ("primitives") into chains and rates the chain | No pass composed the 413 Low findings | Pass P7 |
| G11 | Checks dependencies against an advisory database, then checks whether the vulnerable code can be reached; reviews the parsers that come from dependencies | Attack-Surface-Data: "`Cargo.lock` was not checked against the advisory database". The gix and yrs forks were read; most parser crates were not | Unit E1, E5 |
| G12 | Reproduces a finding in a sandbox (no network, target read-only) where reading cannot settle it | "No reviewer ran anything: every item is from reading code" | Step 8 |
| G13 | Keeps a coverage ledger by surface, boundary, subsystem and attack class, with a state for each cell | Coverage is prose: a slice table and a "still not reached" list for each area | [Coverage](#coverage): a table by unit and class group, in the tree |
| G14 | Reviews each change in CI against a baseline of known findings, and only blocks on new ones | Nothing reviews changes. About 2,400 commits have landed since the archive, with a security pass on two features only (Assist-Presenter, SEC-AI-103 to 109; Autofill, SEC-CLI-130 to 137) | [After the release](#after-the-release) |
| G15 | Separates a finding from a hardening note, requires impact for a severity, records what a finding depends on (`holds_if`) and lists "facts for the owners" | Low means hardening, and 413 of the 778 are Low. Conditions are in prose | [Severity, status and ids](#severity-status-and-ids) |
| G16 | Writes findings as data (JSON, SARIF) and a baseline file | The register is Markdown, built by a script kept in mr-moqui-info | Not taken up: the register stays in round 1's form (decision 4) |

**In classes of weakness.** Grouped by the skill's class files. "Evidence" is what this plan's reading of today's tree
found; none of it is a finding yet.

| Class group | Round 1 | Evidence in today's tree | Round 2 |
| --- | --- | --- | --- |
| Dependencies, build and release | Deep on the product's CI engine; almost nothing on this repository's own build and release | `cargo deny` runs in no pipeline of `ci.xml` (only by hand through `./moq`). No advisory check anywhere. `deny.toml` bans `ring`, and `ring` 0.17.14 is in `Cargo.lock` (whether it is built was not checked). The release pipeline (tags `v*`) signs nothing and publishes a checksum only. No bill of materials or provenance. The four GitHub actions in `windows.yml` are pinned by tag, not by commit. Base images are by tag. Seven git sources, among them new forks. CEF, Chromium, OpenSearch, the Postgres payload and the webroot libraries are outside any scan | Units E1 to E3 |
| Memory safety and native code | The proofs count `unsafe` "only at thirteen reviewed server sites", and a test holds the server to its list. The clients and the vendored code are outside that count | 683 lines of `unsafe` code: 76 in the project's own code across 12 crates, 607 in the two vendored patches (wry, tauri-runtime-cef). No crate of the workspace forbids `unsafe`. 65 JNI exports and 12 `extern "C"` exports. No fuzz targets, property tests or sanitizer runs. Release builds have no overflow checks | Unit E5 |
| Deployment files | The systemd unit was hardened (SEC-OUT-13, fixed); the container and compose files only sampled | The systemd unit has no capability bound or system call filter. `podman/quadlet/moqui.container` publishes the web and SSH ports on every address and sets no user, no dropped capability and no read-only root. Both compose files turn OpenSearch's security plugin off and run it as user 0. The default conf enables the SSH server on every address. The image build copies the whole `runtime/conf` | Unit E4 |
| Desktop, mobile and local IPC | Clients read in round 3 on a small budget, then the proofs' MASVS pass | Android components exported with no permission (contacts sync and authenticator, the share target, the new phone and SMS plugin components). The mobile app grants 98 permissions to its main window. Both Tauri configs have no content security policy. LAN discovery (mDNS) and screen sharing have no row in the register | Units B18 to B20 |
| Resource exhaustion | Scattered Low findings. No table of limits. The word "DoS" is not in the register | Load shedding is new, and which paths it never sheds has not been read. Local inference has its own bounds. This week's reviews list unbounded reads and filter-after-limit in many places | Pass P4 |
| Data isolation and lifecycle | Organization scope covered well in the framework and BOSS; search hide rules fixed in part (SEC-DAT-82) | This week's reviews found the organization or privacy rule skipped by local readers in Mantle and Marble (see [check first](#check-first)). Soft-delete by `thruDate`, restore bringing back revoked state, and cursor binding were not walked | Units D16 to D19, pass P3 |
| AI and LLM | 35 findings; the protocols and the run loop read whole | The proofs say "The server loads no model", which moqui-ml now does. The AI map says results of the `screen`, `data`, `search` and service tools "are not wrapped" as untrusted. `provider/` and most of `approval/` were not reached. The new model API is a second way to reach a model, with its own keys | Units A20, A21, B27 |
| Protocols and messaging | SMTP, SIP, XMPP and the cluster link read in part | Mesh radios, XMPP federation, the iMessage and JMP bridges and the default phone and SMS app are new. The cluster's replicate, state and claims files were never reached | Units A23, A24, carry-over |
| Web protocol and authentication | Strong, from reading | Request framing between edge and member, cache variants, path normalization, repeated parameters, the JWT verifier and key fetch in huskarl, the six pre-session token services, and the HTML sanitizer's library were not read or not run. `verify#ReCaptcha` passes when no secret is set | Passes P1, P2, carry-over |
| Client side | Sanitizing and frames covered | DOM clobbering and cross-site leaks have no evidence. Other `v-html` screens were not traced. Service workers inside CEF and the WebView were not looked at | Unit B18, carry-over |
| Business logic | Access rules read; no state machine walked, no race run | Money rule copies that drift, authorization by call stack, price and payment recomputation in BOSS, redemption under concurrency | Units D17 to D19 |

### What round 1 has that the skill does not

Round 2 keeps all of these.

- **The attack-surface map as documents in the tree**, one file for each area, kept current by the area's writer. The
  skill writes an `architecture.md` for one run and does not maintain it.
- **Proofs against a standard**: each ASVS and MASVS requirement with its evidence, a status and a test that runs. The
  skill has attack classes, not requirements, and proves no control.
- **Fixes.** Round 1 fixed what it found, in batches, each fix with a regression test and a reviewer's reading. The
  skill ends at a report and a baseline.
- **The owner's decisions in the register**: accepted, kept by decision, deferred, proposed, moved, each with its
  reason, and the remainders carried to Remaining-Work and Testing-Needed with links back.
- **Found sound.** A list of the controls a reviewer tried and could not break. The skill records refuted findings but
  not sound controls. It is the natural seed for the threat model's invariants.
- **Depth in this stack's own rules.** Organization scope, artifact authorization, the PASS authority's operation
  table, BOSS grants, ledger posting guards. The skill's business logic classes are general.
- **Reviews of design plans** before the code exists (the two secrets plans, `proposed` findings).
- **Units cut by exposure and read whole**, with a report that says what was read whole, sampled or not reached. The
  skill cuts units of about 12 files by a script.
- **Openness before 0.1.0.** Findings are recorded in the repository. The skill advises keeping its report and
  baseline private; round 2 keeps round 1's way (decisions 6 and 15).

### What in the skill does not apply here

| Skill content | Why it does not apply |
| --- | --- |
| Framework defaults (Django, Flask, Rails, Spring, Express, Superset) and the notes for nginx, Caddy, Envoy and Cloudflare products | The stack is its own framework and serves TLS itself. The reverse proxy notes matter only to a deployer who puts one in front, which the deployment guide can mention |
| Kubernetes (RBAC, admission, service accounts), cross-account cloud roles, serverless and edge isolates, infrastructure as code, pipeline-to-cloud federation | None of the nine repositories has such files. Deployment is systemd, Podman and compose |
| SAML, LDAP, DPoP, a cookie-compared request forgery token | SAML is refused in code. The others are not used |
| WebAuthn sign-in to the server | The stack is a passkey provider (SEC-CLI-135 to 137); the server does not take passkey sign-in yet. It applies the day the vault's passkey slot is built |
| Smart contracts, consensus and cross-chain, firmware update and boot, bus and DMA, kernel user copy, hypervisor guests, browser extensions, GraphQL, industrial field protocols, iOS universal links, C format strings | Not in the stack. The project has no C or C++ sources of its own and no iOS app in the release set. FFmpeg, which the GPL helper links, is C; it is a dependency, and unit E6 covers how it is built, fed and confined |
| JIT compilers | The script engine is an interpreter. Low confidence: unit E5 confirms it |
| The diff review as a GitHub Action | The project's pipelines run on its own CI engine (`ci.xml`); GitHub runs only the Windows build. The method applies, the packaging does not |
| The skill's scripts and file formats | They are one way to run the method. Round 2 uses the method without them: the skill is not installed and none of its scripts is run (decision 4) |
| Reproduction against a running target as a default | A build takes over 20 minutes here and most findings are settled by reading. Round 2 runs the four kinds of check step 8 names, and nothing else |

## What changed since round 1

Round 1's units read mr-moqui at `f6a7de2f9` (2026-11-17) and at `40c0b234e` and later commits. Its last fixes are in
the tree of 2026-11-27 (`3bb49bdbd`, the last commit before the 28th, is used as the "after the fixes" commit here).

| Repository | Commits since round 3 read it | Commits since 2026-11-27 | Lines added since 2026-11-27 |
| --- | ---: | ---: | ---: |
| mr-moqui | 3,921 | 2,401 | about 689,000 (about 307,000 of them Rust outside tests) |
| mr-mantle | 628 | 342 | about 57,000 |
| mr-boss | 527 | 349 | about 30,000 |
| mr-marble | 437 | 399 | about 58,000 |
| mr-pass | 120 | 52 | about 6,000 |

Tracked Rust in mr-moqui went from about 1.01 million lines (round 3) to 1.23 million (the archive) to 1.68 million
today. So about two fifths of today's Rust did not exist when round 3 read the tree.

- **Crates new since 2026-11-27 (13):** moqui-audio, moqui-code, moqui-helper, moqui-media, moqui-mesh, moqui-ml,
  moqui-ml-api, moqui-ml-helper, moqui-ml-meta, moqui-ml-proto, moqui-release, tauri-plugin-sim-dialer,
  tauri-plugin-sim-sms. New after round 3 read but before the archive: moqui-instance, moqui-maps, moqui-vault,
  moqui-vault-server. Of these 17, only moqui-vault is named in round 1's register.
- **Features built since:** local models (Candle, weights and tokenizers, an OpenAI-style API, a helper process under
  Landlock and seccomp with a serve mode), media through the GPL helper, mesh radios, the iMessage and JMP bridges, the
  Android default phone and SMS app, XMPP federation, MCP OAuth 2.1 with a consent screen, MCP resources, prompts and
  apps, Agent Code and `/agentws`, the Assist presenter with a browser worker and Chromium, desktop web tabs with
  vault fill, Android autofill and passkeys, sealed secrets (S0 to S15) and the keyring, LAN discovery, load
  shedding, runtime configuration, the upgrade framework, location sharing and maps, CalcGrid on IronCalc, Dev HEMP.
- **Where the shipped change is largest since 2026-11-27:** moqui-host (about 52,000 lines), dev-aide (40,000),
  moqui-llm (36,000), moqui-core (33,000), the framework component (30,000), moqui-ml (30,000, new).
- **Dependencies:** the root `Cargo.lock` went from 803 to 916 distinct packages; 115 added (candle, tokenizers,
  safetensors, landlock, seccompiler, mdns-sd, serialport, ash, cudarc among them) and 145 changed version (gix,
  russh, hyper, h2, aws-lc-rs, mail-auth, hickory, zip, calamine among them). Two npm locks hold 656 packages.
- **Marble** is now one of the three release apps and has about 68,000 lines of screens. Nearly all of its change is
  after the archive, and it has no map and no area of its own.

## Method

1. **The threat model.** One file, `docs/security/Threat-Model.md`, at most about 250 lines, in the skill's shape:
   principals, assets, what is wanted, what is not wanted, the surfaces with the invariants each must hold, and the
   global invariants. A drafter seeds it from round 1's found sound list, the proofs and the maps, and marks every line
   it guessed `(assumed)`. The owner corrects it and removes the marks; it is the owner's document (decision 9), and
   the units do not start from a draft that still carries marks. Reviewers are given it and asked to break its
   invariants. PASS and BOSS get a short section each, not files of their own.
2. **Three inventories again**, as round 1's step 1: listeners, routes, outbound clients and child processes; the base
   and dev components; the apps and the other release components (mr-l10n, mr-home, mr-three), with the GPL helper
   among the child processes. This time against the commit round 1 read, so the result is the list of what is new,
   changed or gone. The map files get the new surface first, before any unit reads for weaknesses.
3. **One pinned commit.** The lead names one commit in each of the nine repositories at the start. Every unit and pass reads that
   tree and its report names it. The tree moves by about 130 commits a day, so what lands after the pin is read at the
   end as a diff ([order of work](#order-of-work), phase 5).
4. **Units, by exposure**, as round 3: one reviewer reads each unit and its map text and writes a report in round 1's
   form, with four lists (what the map lacks, what in it is stale, suspected weaknesses, what was not settled), the
   controls found sound, and under "Read" what was read whole, sampled or not reached. A unit over about 20,000 lines
   is read from what untrusted input reaches inward. New in round 2: each suspected weakness states the skill's five
   facts (who controls the input, what they had before, what they gain, how far it reaches, what must already be
   true) and, where it depends on a setting or a deployment choice, what it holds on. A weakness with no stated gain
   is written as a hardening note, not a finding.
5. **Passes.** Nine steps that cut across the units ([passes](#passes)). Each has one owner and one report.
6. **A second check of every finding.** A reader who did not write the finding, and is given only its location and
   claim, tries to refute it and gives a verdict in round 1's terms: confirmed, likely or not confirmed (second
   check), or refuted with the guard named. The finder never checks its own finding. This is the largest change from
   round 1, where Low and Info went in as reported.
7. **The lead's Re-check** of every High and Medium candidate before it is recorded, as round 3: the entry's
   **Re-check** says which lines were read and what was not. After each confirmed High or Medium, a variant search of
   the whole tree for the same shape, recorded in the entry.
8. **What is run.** Reading stays the default. The owner allowed four kinds of run (decision 3), each in a throwaway
   container with the repository read-only and no network: the request handling checks of pass P2 against a local
   server; the proof tests, to see they still pass at the pinned commit; `cargo deny`, with its advisories, over the
   lock files (unit E1; decision 7); and a reproduction of a High candidate where reading cannot settle it. For
   `cargo deny` the advisory database is fetched to the machine before the container starts and mounted read-only, so
   the check itself sends nothing.

   A fifth kind was allowed after those (decision 12): the usual advisory checks for the two npm locks, the Gradle
   dependencies and the webroot libraries (unit E2). These ask a public registry or advisory service about package
   names and versions, so they cannot run without a network. They are the one exception to "no network", kept
   narrow: a container of their own that holds only the lock files and manifests, not the repository; outbound access
   to the registry or advisory service and nothing else; nothing installed and no package script run. What leaves the
   machine is package names and versions, which are already public in the lock files. The four kinds above keep
   their rule, and no project code runs in a container that has a network.

   Nothing else is run, and the skill's own check against a public service is not used. Each report says what was
   run and what it showed.
9. **The register.** One writer for each area writes the entries and brings the area's map file up to date from the
   reports, as round 3's step 7. Entries carry ids from 201 up in each area ([ids](#severity-status-and-ids)). Every
   entry, Critical and High included, is recorded in the open in this document as it is found, as SECURITY.md says
   for the time before 0.1.0 (decision 6); nothing is held in a private branch.
10. **Fixes**, in batches as round 1: High first, then Medium, then the Low findings confirmed by the second check,
    each fix with its regression test and a reviewer's reading of the fix, and the entry's **Fix** saying how. Under
    the owner's standing arrangement the fixes are made and tested as patches and applied locally; the review itself
    changes nothing.
11. **The proofs.** Each ASVS and MASVS row whose evidence a round 2 finding or the new code changes is brought up to
    date, with the stale statements named under [round 1's remainders](#round-1s-remainders).
12. **Closing.** This document's coverage, found sound, what is left and counts sections are filled, the remainders
    go to Remaining-Work and Testing-Needed, and the document is archived beside round 1's.

The reports, briefs and prompts go in mr-moqui-info under `security-review2/`, beside round 1's `security-review/`.

## Units

A proposed cut over the nine repositories of the release set (decision 1); the lead adjusts it after the
inventories, as round 3 did. Unit letters keep round 3's meaning and
continue its numbers: A is what a network peer or an anonymous caller reaches in the framework, B what a signed-in
user and the clients reach, C is PASS, D is BOSS and Marble with the Mantle services behind them. E is new: what a
dependency, a contributor or a release channel reaches.

### New code

| Unit | What it reads | Why |
| --- | --- | --- |
| A20 | Local model serving: `moqui-ml-api`, `moqui-ml-helper` in serve mode (routes, keys, TLS), `moqui-ml-proto` | A new listener and a new API with keys; never in the register |
| A21 | Model loading and the helper's sandbox: `moqui-ml` (weights, tokenizers, safetensors and GGUF parsing), `moqui-ml-meta`, `moqui-helper`, the Landlock and seccomp rules | Untrusted files parsed in process or in a helper; the proofs still say no model is loaded |
| A22 | Media and audio: `moqui-media`, `moqui-audio`, the host's `media/`, and how the GPL helper is started and fed | Untrusted media handed to a child process |
| A23 | Mesh radios: `moqui-mesh`, `moqui-channels/src/mesh/`, `service/mesh_admin.rs`, the client's `mesh/`, `chat/Mesh.js` | A radio link is a network peer with its own pairing; never reviewed |
| A24 | New bridges and federation: the iMessage and JMP bridges, `sim.rs`, XMPP `s2s/` and `jingle.rs`, remote chat members | New inbound webhooks and server-to-server trust |
| A25 | MCP OAuth 2.1 and its consent screen (webroot `oauth/`), MCP resources, prompts and apps, `gateway/`, `remote_member.rs`, A2A changes | A new authorization server role facing outside connectors |
| A26 | Agent Code: `moqui-code`, `agentws.rs` and `/agentws`, the `base/agent-code` component | A WebSocket that drives a coding agent |
| A27 | The presenter and browser worker: the host's `presenter/`, `browser_worker/` and `chromium/`, `presenter.xml`, the worker's systemd and Podman units | A browser the server drives on pages others control |
| A28 | Listeners, LAN discovery and load shedding: `moqui-core/src/listeners/`, the host's `lan/` and `shed.rs`, the client's `lan.rs`, `LanMulticast.kt` | New unauthenticated surface on the local network; exemptions from shedding |
| A29 | Secrets as built: `seal/keyring.rs`, `secret_log.rs`, `parent_seal.rs`, `moqui-vault-server`, `moqui-instance`, `import_snapshot/` | Round 1 reviewed the plans; the code was built after. Goes with the outside review of the review packet (S10) |
| B18 | Desktop web tabs and vault fill: `moqui-desktop` `browser/`, `tools/` and `cef-helper/`, `moqui-vault` `fill/` and `passkey.rs`, the vendored `tauri-runtime-cef` and wry | The desktop app is now a browser; `tauri-runtime-cef` was never reached, and the two vendored patches hold 607 lines of `unsafe` code |
| B19 | Android: every exported component in the manifest, the two SIM plugins, autofill and the credential provider, contacts sync, radio, call screening, screen sharing, and the 65 JNI exports | Zero register rows for most of these |
| B20 | The Tauri configs: the 98 permissions of the mobile main window, the missing content security policy, the custom schemes, the updater's signature when the environment does not set a key | Configuration that widens every script bug |
| B21 | CalcGrid on IronCalc and the co-edit server side (`m-coedit`), with the yrs fork's two fixes (SEC-TLS-117, SEC-TLS-118) read again | New formula engine storage; co-edit server side never reached |
| B22 | Runtime configuration, the upgrade framework, `moqui-release`, component install | Who can change what the server runs |
| B23 | Maps and location sharing: `moqui-maps`, `maps/LocationShares.js`, the capability links | Location is sensitive data behind bearer links |
| B24 | The terminal and TUI changes (Terminal-Fancy2, `moqui-tui`) | Escape handling and links from untrusted text |
| B25 | Dev HEMP in dev-aide and the agent's new tools | 40,000 new lines in a tool that runs commands |
| B26 | The framework component's services and screens changed since round 1, led by the diff | 30,000 lines changed in code round 1 called read |
| B27 | `moqui-llm`: `local/`, `call_assist.rs`, `tools/discover.rs`, with `provider/` and `approval/` from round 3's not reached list | Tool results as instructions, approval matching, provider adapters |
| C10 | PASS: the change since round 1 and round 3's not reached list (the theme sanitizer, `StoreSubscriptions.js`, `CartRecovery.js`, the importers' steps) | Anonymous exposure; small change |
| D16 | Marble: a first whole reading of its screens and transitions, with a map file written from it | A release app with no map and no area |
| D17 | Mantle: the services changed since round 1, led by the diff, ledger, work and party first | 57,000 lines changed; the two High candidates under check first are here |
| D18 | BOSS: the screens and services changed since round 1, led by the diff | 30,000 lines changed |
| D19 | Access rules across Mantle, BOSS and Marble: every copy of a money, privacy or organization rule against its original; authorization by call stack; groups used as permissions; `disable-authz` wrappers over services with no check of their own | The patterns this week's reviews found, searched as classes |
| D20 | The Mantle REST root and the services that are authorized but have no caller | A grant with no screen is still reachable |
| E1 | The Cargo graph: `cargo deny` with advisories over every committed lock file (the root's, the mobile app's and the client glue's; the desktop app's is copied from the root's at build) and the GPL helper's, over the whole graph (all features, every target); the git sources and forks, `ring`, build scripts | Round 1 did not check advisories; 115 crates are new |
| E2 | npm, Gradle and the webroot libraries: the usual advisory check for each (npm's own for the two locks; a standard scanner over the Gradle dependencies and the webroot manifest), run as step 8's fifth kind (decision 12); the generated bundles that are committed; CEF, Chromium, OpenSearch and the Postgres payload: version, source and how each is verified | Outside every scan today |
| E3 | The project's own pipelines and release: `ci.xml`, `windows.yml`, `moq`, `scripts/moq/`, `podman/`; who can run what on which runner; what is signed and what a user can verify; the updater | The release is the one artifact every user trusts |
| E4 | The deployment files and defaults: `systemd/`, `quadlet/`, the compose files, the default conf, the image contents | What an operator gets without changing anything |
| E5 | Native code: every `unsafe` site, the JNI and `extern "C"` exports, the vendored patches, the parsers that come from dependencies; which of them see untrusted bytes; whether fuzzing a few is worth it before the release | The proofs' count of `unsafe` sites covers the server only |
| E6 | mr-gpl-helper, whole (31 Rust files, about 13,000 lines): the media helper's jobs, probe, transcode and Landlock sandbox, the Meshtastic framing, link and session, the JSON lines protocol with the server, `build.rs` and the FFmpeg build script, its own lock and `deny.toml`, and its pin of mr-moqui's `moqui-mesh` and `moqui-media` by commit. Read with A22 and A23 | It links FFmpeg, the one C library that is fed untrusted media, and talks to a radio; never read |
| E7 | mr-l10n, whole (301 data files for Spanish and Chinese, 73,572 localized messages, and a docs wiki seed): every message scanned by script for markup, expressions and placeholders that differ from the English; every message the scan flags read against how the framework renders a localized message; the messages that carry consent, sign-in, permission and warning text compared with the English. That is what "in full" means here; the meaning of every string is not checked (decision 11) | A translation is text the server shows as its own; 186 of the files hold markup or an expression somewhere |
| E8 (dropped 2026-12-22, out of the 0.1 series; open again 2026-12-28, not reviewed) | mr-home and mr-three, whole. As of 2026-12-28 both run code, 77 and 542 files in git. mr-home: the household a request is of and what each member may use and do, accounts for children (guarded accounts, sign-in codes), and the public page of an invitation, `/h/<token>`, with Mantle's household services behind them. mr-three: who may enter the village, what its houses and rooms tell a user, people and voices in one place, meetings in 3D, and the scripts sent to the browser. And what the unit was when it was cut (31 files, plans and demo data): what each `PlansWikiDemoData.xml` loads and who can read it, mr-three's seven agent cast files (`mod/cast/*/AGENT.md`) read as agent configuration a component supplies, the SVG and images, the component files | A public page, accounts for children and new screens and services that no one has read; agent instructions and seed data ship with the release |

### Carried over from round 1

Round 3's coverage lists, for each of the 21 areas, what is "still not reached", and each map file ends with open
questions. Those lists are round 2's carry-over. The lead cuts them into about 12 units by exposure, most of them in
groups A and B. The ones to take first, because untrusted input reaches them:

- Web: the handlers behind the host routes, `web/reserved.rs`, `screen/static_files.rs`, `ProxyServlet.js`,
  `AuthFilter.js`, the huskarl JWS verifier and key fetch, `user/factor.rs`, `update#Password`, the six token services.
- Cluster and edge: `replicate.rs`, `cluster_state.rs`, `claims.rs`, the cluster send loop, most of `dial.rs` and
  `down.rs`.
- Calls: `moqui-rtc/src/sfu/`, the host's `rtc/mod.rs`, `media.rs` and `driver.rs`.
- Mail: `smtp.rs` and `delivery.rs` beyond the sampled ranges, the draft services, how the `imap` crate reads a literal.
- Scripts: quickjs-oxide's heap and interrupt limits, the sanitizer's library.
- BOSS and PASS: the client `.qvue` files, Smithy's GET transitions.

## Passes

| Pass | What it does | Output |
| --- | --- | --- |
| P1 | **Entry points.** One table of every route, transition, REST resource, service exported to a protocol, listener and scheduled entry, with a column for each control: authentication, authorization, organization scope, request forgery check, rate limit, input bounds, replay, state guard. Built from the code where it can be extracted, not from the maps. Then peers are compared and the odd one out is read | The table in `docs/security/`, and the sign-in pathway list the proofs' v5.0.0-6.1.3 row lacks |
| P2 | **One input, two readers.** For the path, the query, repeated parameters, letter case, trailing slashes, the host and the body: every place two readers of the same input could disagree (edge and member, guard and handler, static files and screens, proxy and target). Requests are run against a local server | A report with each request and what came back |
| P3 | **Stored state.** Each family of credential, token, link, grant and key walked through its life: made, shown, stored, used, renewed, revoked, expired, deleted with its owner, restored from a backup, copied to a cluster member | One table row for each family, with its gaps |
| P4 | **Limits.** One table of every bound on untrusted work: sizes, counts, depth, time, memory, concurrency, retries, queue length, and what happens at the bound. With the paths load shedding never sheds and the unbounded reads from this week's reviews | The table, and findings where a bound is missing on an anonymous path |
| P5 | **History and variants.** Round 1's High and Medium fixes and the 13 it says did not hold on a second path, each read again at the pinned commit, with a search for the same shape in code written since. The commits since the archive whose message names a security matter, read as leads | A row for each fix: holds, regressed, or has a variant |
| P6 | **Stated invariants.** Each line of round 1's found sound, each proof row marked Framework, and each invariant of the threat model, checked against the pinned commit. The proof tests are run | The list of statements that no longer hold |
| P7 | **Chains.** The Low findings and hardening notes of both rounds that are still open or accepted, with the round 2 "likely" findings, read together for combinations that reach a High | Chain entries in the register, each naming its links |
| P8 | **Second check.** Step 6, run as findings arrive, not at the end | Every entry's status |
| P9 | **Second pass.** A second reviewer, with a different brief and without the first report, reads the units an anonymous caller reaches (A20 to A28, C10, and round 1's A1 to A4 at today's commit) | Findings the first pass missed |

## Check first

Items from this week's three reviews that carry security weight, to be checked before the units start. Ids are the
reviews' own, prefixed R (Redundancy), G (Gotcha) and EW (Easy wins) because the three number alike. Severity is a
guess until checked. A row that cites a file and line was read again in today's code for this plan and is as the
review says; the rows without one are as their review reported them. Neither is a second check in the sense of
step 6. The relation to round 1 is from a keyword search.

| Item | Where | What looks wrong | Severity (guess) | Round 1 |
| --- | --- | --- | --- | --- |
| G:B2-5 | mr-mantle `service/mantle/party/ContactServices.xml:540-548`, `:742-761`; callers in mr-marble `SimpleScreens/Party/EditParty/UpdateContactInfo.xml:41`, `template/party/PartyForms.xml:141` | `store#PartyContactInfo` takes `orderId` and `shipmentId` and re-points the order parts' and route segments' addresses with no check that the caller may change that order or shipment | High | Near SEC-RTE-81, SEC-BAP-92 |
| R:B2-3, R:C1-4 | mr-mantle `service/mantle/work/ProjectBillingServices.xml:30` (the rule); copies at `ProjectServices.xml:3128`, `:3188`, `:3884` and others, and mr-boss `service/ironstone/projects/ReportServices.xml:106` | The rule for who "manages money" excludes a holder of `PROJECT_CLIENT`; the copies do not, so a project client with the other grant sees money figures. One defect in two repositories | High | Near SEC-BOS-96, SEC-BOS-101 |
| R:B1-7, R:B2-2 | mr-mantle `ledger/EntityLib.js:58-62`, `PostingGuard.js:569`, `work/WorkAccess.js:11-19` | Authorization by call stack: a check is skipped when any service named `mantle.*` is beneath the call | Medium | Mantle moved one case to a scoped token on 2026-12-14 |
| R:C1-8 | mr-boss `service/ironstone/accounting/ReceivableServices.xml:254-255` | A BOSS wrapper calls Mantle's `create#InvoiceCreditMemo` with authorization disabled, and the Mantle service has no finance check of its own | Medium | None found |
| EW (C1) | mr-mantle `service/mantle/account/FinancialAccountServices.xml:17-41` | `get#StatementPrintInfo` has no permission or organization test and is reached by a Marble screen and the Mantle REST root | Medium | None found |
| R:C1-1, -9, -12 | mr-marble, for one `Accounting/Reports/AssetValuation.xml:32-38` | Reports with no organization scope | Medium | None found for Marble |
| R:B1-12, R:B2-4, R:C1-15 | mr-mantle `product/ProductAccess.js:2-10` and others | A group (`ADMIN`) used as a permission, with no organization | Medium | Near SEC-BOS-105 |
| R:B1-1, R:B2-15 | mr-mantle `party/Identity.js:147-154` and others | Party names read without the privacy rule the shared reader applies | Medium | None found |
| R:B2-6 | mr-mantle `TimesheetServices.xml:433`, `:1062`, `TimeServices.xml:1684`, `ProjectReportServices.xml:337` | Raw reads in place of the reader that applies the people rule | Medium | None found |
| R:B2-8 | framework `mail/EmailClientServices.xml:2035-2040` | The mail client's reader of authentication results accepts a DMARC pass in any header field naming the server and ignores DKIM | Medium | Near SEC-BAP-84, SEC-MAIL-95 |
| G:B1-2 | `moqui-core/src/script/host/entities.rs:772-775`, `moqui-entity/src/entity/find.rs:257-258` | A find condition given as a map drops keys that are not fields, and `one()` with a full key drops the rest, so a scope condition with a misspelled name is silently not applied. 1,511 map calls and 389 `one()` calls are unread | Medium | None found |
| G:A2-3 | `moqui-core/src/screen/render.rs:2427-2434`; seen at mr-boss `Commons/Settings/Account.xml:42-43` | A transition's actions run after its service call failed, so the screen says "Access token revoked" when the revoke failed | Medium | None found |
| G:A2-9 | `XmlActions.js:658-660`; mr-marble `SimpleReport/ViewReport.xml:29` | A `return` with `error="true"` and an empty message adds no error, so the refusal does not stop the screen | Medium | None found |
| G:A2-4, G:B1-8 | The transition `read-only` switch and the static check of `setup#` verbs | A transition marked read-only skips the write gate and the cross-site check on GET; whether one that writes is caught is open | Medium | To settle in P1 |
| G:A2-1, -2 | Screens using `ignore-error` | Refusals hidden from the user and the log | Low | None found |
| R:A2 | `chat/MeshRadio.js:170-174`, `admin/Readiness.js:39-43`, `maps/MapProviders.js:1138` | Copies of the refusal helper without the refusal mark, so a refusal surfaces as a server error | Low | None found |
| R:A4 | Hand-built HTTP clients | Clients built outside `moqui_lib::http` skip its address guards; the Rspamd client has none | Low | Near SEC-OUT rows |
| R:B2-9 | mr-mantle `forum/Forum.js:2643-2646`, `ForumCore.js:2102-2108` | Forum attachments typed by what the client declares | Low | Near SEC-PFS rows |
| G:C-7 | About 206 raw `%term%` conditions | LIKE wildcards from the user are not escaped | Low | None found |
| R:C2-7 | mr-boss `RequestIntake.qvue:149` | A raw fetch without the token on the anonymous intake form; looks deliberate | Low | To confirm |
| G scan | 332 screens with `require-authentication` false | The list is P1's starting point for anonymous screens | Info | Covered in part |

The Easy wins review proposes exposing more to agents and links: `store#PartyContactInfo`, `approve#Order` and
`release#OrderHold` as agent tools (EW:B-4), model runs on bills and inbound mail (EW:B-3, B-8, B-9), finance and
warehouse services with no caller (EW:C1-1 to C1-7, C1-10, C1-12), bearer links valid for 60 days with no list or
revoke screen (EW:C2-6, C2-11), and the raw entity editor behind Commons search (EW:C2-1). Each adds surface. They
wait until round 2 is done and are not built before it (decision 8). Easy wins that give a caller nothing new to
reach can go ahead. Read again on 2026-12-16, that moves some items, and the owner agreed:
[Big-Reviews1, section 7](archive/Big-Reviews1.md#7-step-6-joins) has the list that holds. EW:C2-1 takes the raw editor away and
EW:C2-6 is the missing revoke screen, so both go ahead.

### State after the fix pass of December 16

Big-Reviews1's security items and the rows of the table above were fixed on 2026-12-16, in batches each reviewed by a
second agent before it landed, with a spec that failed first for each fault ([Big-Reviews1](archive/Big-Reviews1.md) has the
item states). This review pins its commits after them, as decided. Commits are short ids in the repository named.

| Row | State | Where |
| --- | --- | --- |
| G:B2-5 | **Medium, fixed.** Order and shipment addresses have services of their own (`set#OrderPartAddress`, `set#ShipmentAddress`, `store#OrderPartAddress`, `store#ShipmentAddress`); the contact services lost the order and shipment parameters. Variants fixed with it: Order Detail's and Shipment Detail's other address writes, a party rule on every contact service (decided: CONTACT_ADMIN or ADMIN_IDENTITY_MANAGE with `heldBeyond` for another user's account, ADMIN_SETTINGS_MANAGE for an internal organization), allowed addresses only, payment methods checked against the stored payer and payee, readable new parties | mr-mantle bcf76a1b, 1b29d800, bf9bc5c4, 61f8fdb7, 3df8da3f, 812e6d95; mr-marble 1b683a69, 7f242081, 66ed7c93 |
| R:B2-3, R:C1-4 | **Low to Medium, fixed.** `check#Money` (`Access.js managesMoney()`) and PROJECT_MANAGE everywhere | mr-mantle 69f9f97b, 7c4d9cbf; mr-boss 525a53e0, d7e3f89f; mr-marble ce8c11be |
| R:B1-7, R:B2-2 | **Medium, first part fixed.** The pack by scan, kit and raw receipt bypasses and the period close are checked; one reader of the call stack in EntityLib. The scoped token in place of the stack check is after 0.1.0 | mr-mantle cdc8e96d, 16f52c7f, 9caee3bb, 94aeb85f, 2e4d7b95 |
| R:C1-8 | **Closed: mistaken.** Mantle checks the finance permission on both paths | |
| EW (C1) | **Fixed.** `get#StatementPrintInfo` asks `check#FinancialAccountAccess` | mr-mantle 600ca187 |
| R:C1-1, -9, -12 | **Closed: mistaken.** Marble's reports are scoped by MARBLE_USER_ORG; a spec pins it | mr-marble ed6e50f7 |
| R:B1-12, R:B2-4, R:C1-15 | **Fixed.** About 140 group tests are permissions; four new ones, and the reach permissions of Mantle and BOSS sealed; `has()` and `systemAdmin()` respect what is withheld (1.5) | mr-mantle fab97588, b1631eda, 62bc2bd8, 5d688031; mr-boss 1cf8330e, ddb11461, b98313cd, 74b87fbf; mr-moqui 50fee452a, 92eb73508, d0507a737 |
| R:B1-1, R:B2-15 | **Low, fixed.** `EntityLib.partyName` in place of the readers that skipped the privacy rule, a stored form for text others read; another user's personal contact cannot be invited, given an account or related by an identity operator | mr-mantle 6545e050, da5d84a3, 35c0eb62, ee29fc77; mr-boss cf510515, 79ab40ea |
| R:B2-6 | **Fixed.** `get#LineReports` and `get#LineManagers` over `linesOf` | mr-mantle 87846b1e, b7a0e9cc; mr-boss 3dfe2bc5, f61c5a62 |
| R:B2-8 | **Low, fixed.** One reader of Authentication-Results, `ec.mail.authVerdict` (quote-safe, topmost trusted field, strict alignment; a DMARC fail counts for the From domain only), used by the mail client, the listener and ForumCore | mr-moqui 1c44eddb1, 07b89be0f, ddc15ff93; mr-mantle 6f39b90c |
| G:B1-2 | **Fixed.** The 23 sites, and `moqui lint --scripts` refuses a literal find map that drops a key | mr-mantle 67466a74; mr-moqui 89b8ff394 |
| G:A2-3 | **Fixed.** No success message beside an error | mr-moqui a23c21f73 |
| G:A2-9 | **Fixed.** `return error="true"` with no message refuses | mr-moqui a23c21f73; mr-marble 3efb9a97 |
| G:A2-4, G:B1-8 | **Fixed.** `method="get"` is read-only, the writing links post, a lint refuses a read-only write; one `reads_only` | mr-moqui 33a15f978; mr-boss 349f81a6 |
| G:A2-1, -2 | **Fixed in part.** A guard's refusal stands (1.2) and `ignore-error` takes back only its own errors. The `optional` call (Big-Reviews1 4.6) was built on December 17 | mr-moqui eef50202b, 71c170c3e |
| R:A2 | **Fixed.** The framework's and the apps' refusals are 4xx, an entity ECA's included; `unmarked-refusal` is a lint error in every component | mr-moqui 06ad27032, 2f2874785, 8e472b1be, 91e895cac; mr-boss 0b98998d; mr-mantle 5f0d294a |
| R:A4 | **Fixed.** Rspamd, SSO, printers and the load runner are guarded against link-local and metadata addresses, and MySQL under verify-full checks each address it connects to; the other hand-built clients are listed with why no guard applies | mr-moqui f09d16a05, 0bf3c9606, 7bf522701, 66452440a, 67e3cb225 |
| R:B2-9 | **Low, fixed.** Forum, avatar, import and theme files are checked by their bytes (`PortalMedia.js`) | mr-mantle f3192449, 4253c8d0; mr-pass 413629e, 012c6ad |
| G:C-7 | **Fixed** December 17 and 27: typed searches use `contains` and `begins`, which escape (Big-Reviews1 4.2); there was no injection | |
| R:C2-7 | **Closed: deliberate.** The anonymous intake form | |
| G scan | **Open.** P1's starting list | |

**Added by the pass.** Found while checking or fixing, each fixed in the same batch:

| Item | Severity | State | Where |
| --- | --- | --- | --- |
| 1.1, 1.16, 1.17: script in a qvt page from an error's text, from stored text, and from a response that begins with `define(` or looks like JSON | High | Fixed: the escapes write `{` as `&#123;`, saved print documents are `v-pre`, a qvt answer is run only as qjs and followed as JSON only when it is | mr-moqui f5ff6901a, 0240953ee, d20cac140, 4f82ff300, d21d0f6a4; mr-boss c92cdac2, 9ef88ae1 |
| 1.2: a screen's actions erased a guard's refusal | Medium | Fixed by an error mark the path's own actions cannot clear | mr-moqui eef50202b; mr-marble 86868e83 |
| 1.5: a permission turned off for agents still held by an administrator | Medium | Fixed | see R:B1-12 |
| 2.6: internal notes on a record two organizations share | Medium | Fixed: the writer's organization on the note, NoteWriter filters (seed), notices, edits and copies | mr-mantle 1777b99c, d62b81b7, e6fb220b; mr-marble 53a862f7, fcbba67f |
| Framework NEW-5: Marble's report screens exported any data document | Medium | Fixed | mr-moqui 769b3006b; mr-marble aa7979d4 |
| Whose time a time entry records; two running timers; a task in another organization | Medium | Fixed | mr-mantle 02cb3b26, 19ca3b15, 84a72bd8, 255ec0db |
| A person's payments: another party's bank as the receiving method, an outgoing payment created Delivered, a payee changed in the same call | Medium | Fixed: one rule for create#Payment and the services beneath it; `update#Payment` keeps parties and status | mr-mantle 27862b81, d7726c80, 72193b32, 67e84802, 812e6d95 |
| `isPermittedOwn` answered true with authorization disabled | Medium | Fixed; BOSS's 14 app access copies are one `AppAccess.js`, which leaves out a group withheld for agents (`ec.user.withheldArtifactGroupIds`); PROJECT_CLIENT is never withheld | mr-moqui ff6be2e03, bba8277f4, 60fac3bed, ff728e791; mr-boss d1ccbc5d, 79cc11b6, 7e970f8d |
| A git remote by file, ssh or path without GIT_REPOSITORY_ADMIN | Medium | Fixed in the git services and on every write; the fetch job skips an untrusted one | mr-moqui 561d0ba58, f55fa5353, 91e895cac, 340e1ce4f |

**Left open by the pass,** for this review's units: `authorize_own` answers yes with authorization disabled (documented;
its callers listed in moqui-core `user/authz.rs`); a MySQL name whose DNS answer changes between check and connect under
`verify-full` (the mysql fork has no TLS server-name option); the scoped token for the call stack (after 0.1.0); `create#TransPayment` and the other legacy paths a
system administrator keeps.

## Round 1's remainders

Open when round 1 closed, and carried into round 2's scope so that one document says where each stands at the release.

- **Fixed in part or moved, with code work left** (Remaining-Work): search hide rules as index fields with a reindex
  (SEC-DAT-82, Medium), session attributes encrypted for every app (SEC-PSF-07), the dialog-aware SIP target
  (SEC-COM-84), the `mysql` fork's column count (SEC-DAT-94), `rustup-init.sh` pinned (SEC-OUT-91).
- **The owner's decisions left** (Remaining-Work): the identity model for public accounts (SEC-PSA-11), the SMS
  bridges' webhook secret (SEC-COM-89), verified sending domains (SEC-BAP-100), credentials on the OpenSearch
  child. (Factor reset by an administrator, SEC-BOS-145, was decided and built 2026-12-23.)
- **Checks that need a device or a tool** (Testing-Needed): the desktop's lock (SEC-CLI-104), `cargo deny` over the
  whole graph (SEC-DAT-13, which unit E1 does), real phones against the SIP target.
- **Proposed:** SEC-CLI-128 and SEC-CLI-129, with App-Startup's decisions.
- **Three seal file items** in Remaining-Work (an older `seal.json` put back, a replaced one, `instance@purpose` read
  from `.env`): they go to unit A29.
- **Statements that are now out of date or incomplete**, found while writing this plan: the proofs' cross-reference for LLM03 says "The
  server loads no model"; V1's row for v5.0.0-1.4.1 counts `unsafe` "only at thirteen reviewed server sites"
  and says nothing of the client crates or the 607 lines in vendored code; V15's row for v5.0.0-15.1.2 says
  "four named forks" when `Cargo.lock` has seven git sources. Pass P6 looks for the rest.
- **Ids outside the register:** SEC-AI-103 to 109 (the Assist presenter's security pass) are in the AI map and that
  plan but have no row in round 1's register. Round 2's register lists them with their state.

## Severity, status and ids

Unchanged from round 1, so a row reads the same in both registers.

**Severity:** Critical, an unauthenticated caller gets code execution, another user's session, or bulk data. High, an
anonymous write or read of private data, or a low-privilege user reaching another organization's data or a privileged
action. Medium, needs a signed-in victim's click, an administrator's mistake, or leaks limited data. Low, hardening.
Info, worth writing down. Round 2 adds one rule from the skill: a severity above Low needs the gain stated; a gap in
a second line of defence with no way to reach it is Low or Info.

**Status values:** reported; confirmed, likely, not confirmed (second check); confirmed, likely (lead); refuted;
fixed, fixed in part; accepted; kept by decision, deferred; proposed; moved. In round 2 no entry stays `reported`
past the second check.

Where a tool or a reviewer uses the skill's verdicts, they map as follows.

| Skill verdict | Round 1 term |
| --- | --- |
| confirmed | confirmed (second check) |
| primitive (real, no impact alone) | confirmed, at Low or Info, and a candidate link for pass P7 |
| refuted, rejected | refuted |
| not-security | not recorded as a finding; a line in the unit's report |
| unclear, needs validation | likely, or not confirmed (second check), with what would settle it |
| holds_if | the entry's **Holds if** line |

**Ids:** `SEC-<AREA>-<nn>` in round 1's 21 areas, from 201 up in each area. Round 1 used 01 up for its first two
rounds and 81 up for round 3 and the proofs; the highest id in use anywhere in the tree is 146, so 201 is free in
every area and the number says which review found it. Two areas are added (decision 5), so round 2 has 23: `SUP`,
dependencies, build and release, for group E (SEC-SUP-201 up); and `MAR`, MarbleERP, for unit D16 (SEC-MAR-201 up).
Local models, mesh and Agent Code fit `AI`, `COM` and `AI`. Findings in the four added repositories take the area of
what they reach: the GPL helper's under `OUT` (its radio link under `COM`, its build and dependencies under `SUP`),
localized text and wiki seed data under `SCR`, agent cast files under `AI`.

**Open Low findings** (decided by the owner, 2026-12-29): an open Low finding is listed in the open, with its place and its
fix, in [Security-Review2-Low](Security-Review2-Low.md). From 2026-12-23 until then it was listed here only as a count of its area,
with its details private; that no longer holds, here or for [Remaining-Work](Remaining-Work.md) and the evidence.

## Order of work

| Phase | What | Before 0.1.0 |
| --- | --- | --- |
| 0 | The threat model drafted and corrected by the owner; the commits pinned in the nine repositories; the inventories and the map's new surface | Yes |
| 1 | The check first table, its two High candidates before anything else; unit E1's advisory check, which is quick and may change dependency versions | Yes |
| 2 | Units of groups A, C and E, then B and D, all of them before the release (decision 2); the carry-over units, those an anonymous caller reaches first; passes P1 to P4 beside them | Yes |
| 3 | Passes P5 to P7 and P9; the second check (P8) and the lead's Re-check run throughout | Yes |
| 4 | The register; fixes in batches, High then Medium then confirmed Low; the maps and proofs brought up to date | Yes for High and Medium |
| 5 | A diff review of what landed after the pin, by the same method on the changed files; the closing sections; the archive | Yes |
| 6 | The baseline, kept in the repository, and a review of each change in the pipeline, reporting only and to the maintainers (decisions 10, 14, 15) | After |

The gate for the release (decision 13), four conditions: no Critical or High open; every Medium fixed, or decided
by the owner with its reason in the entry; every anonymous entry point of pass P1 read by two reviewers; unit E3's
answer to "what can a user verify about a release" written into the release notes.

Because findings are recorded openly as found (decision 6), a High found late is public before it is fixed. The gate
is what covers that: the release waits for its fix.

Size, for planning only: round 3 was 60 units over about a million lines. This cut is 34 new units, about 12 carried
over and 9 passes, over a tree two thirds larger, with a second reading of every finding, all of it before 0.1.0
(decision 2). The four added repositories are about 107,000 lines, of which about 78,000 are localized messages that
are mostly scanned, and about 13,000 are the helper's Rust. It is more work than round 3, and phases 2 and 3
parallelize as round 3's did.

## Decisions

Decided by the owner on 2026-12-15, the first ten and then five that those left open. Each line gives the answer and
where the plan carries it.

| # | Point | Decided 2026-12-15 | In the plan |
| --- | --- | --- | --- |
| 1 | Scope | All nine repositories of the release set, in full: the five round 1 read and mr-l10n, mr-home, mr-three and mr-gpl-helper, data and static pages included | Units E6 to E8; steps 2 and 3; the ids paragraph; the size note |
| 2 | Depth | The whole plan before 0.1.0 | [Order of work](#order-of-work): every unit group and all nine passes are before the release |
| 3 | Running things | All four kinds of run are allowed | Step 8 |
| 4 | The skill itself | Its method only. It is not installed and its scripts, formats and gate are not used | Gap rows G13 and G16; step 8; the register stays in round 1's form |
| 5 | Areas | Two are added: `SUP` and `MAR` | [Severity, status and ids](#severity-status-and-ids) |
| 6 | Openness | Every finding is recorded openly as it is found, as SECURITY.md says for before 0.1.0. No private branch for Critical or High | Step 9; the note under the release gate |
| 7 | The advisory check | `cargo deny`, with the advisory database fetched to the machine | Step 8; unit E1 |
| 8 | Easy wins that add surface | They wait for round 2 | The paragraph under [check first](#check-first) |
| 9 | The threat model | The owner owns it and corrects a draft | Step 1; phase 0 |
| 10 | After the release | A review of each change in the project's own pipeline that reports only and never blocks a merge | [After the release](#after-the-release) |
| 11 | What "in full" means for mr-l10n | The scan: every message scanned, every flagged one read, the security-relevant ones compared with the English. The meaning of every Spanish and Chinese string is not checked | Unit E7 |
| 12 | Advisories outside Cargo | The usual tool checks for npm, Gradle and the webroot libraries. `cargo deny` stays for Cargo | Step 8, its fifth kind of run; unit E2 |
| 13 | The release gate | Accepted as proposed: its four conditions are the gate | [Order of work](#order-of-work) |
| 14 | After 0.1.0, where a change review's report goes | To the maintainers only. The public log shows only that the review ran | [After the release](#after-the-release) |
| 15 | The baseline file | In the repository | [After the release](#after-the-release) |

Decided on 2026-12-22, with the results of the scripted runs. Decision 1's scope is now seven repositories.

| # | Point | Decided 2026-12-22 | Where |
| --- | --- | --- | --- |
| 16 | What a demo visitor may put on its public sites | No text of their own. A message is generated from a seed, the only thing the form submits, and the button still works | SEC-DEV-201 |
| 17 | Findings that touch the live demo | Recorded openly now, as decision 6 has it for the rest; the demo is updated as needed | This document, the evidence |
| 18 | Per-client limits on a server with no proxy in front | The default stays (off until `trusted-proxies` is set). A production server says so at start and under Needs attention, and `MoquiDemoConf.xml` turns them on | SEC-WEB-201 |
| 19 | Signing a release | `SHA256SUMS` is signed with an SSH key the owner holds | SEC-SUP-203 |

Decided on 2026-12-28: mr-home and mr-three are in the 0.1.0 release, so decision 1's scope is nine repositories again
and unit E8 is open. It has not been started.

Decided on 2026-12-29, with the check of an outside scan of the code of December 25 (its 598 entries rated high or medium):

| # | Point | Decided 2026-12-29 | Where |
| --- | --- | --- | --- |
| 20 | How much of the scan the first pass fixes | The High, the Medium, and the Low ones in the same code | The rows that name the scan |
| 21 | Open Low findings | Listed in the open, in a file of their own | [Security-Review2-Low](Security-Review2-Low.md) |
| 22 | Who changes the files of a request | A customer their own, staff any | SEC-MAR-206 |
| 23 | What a payroll line for another payee says of the employee | The name and the payee's reference, no identification number | SEC-BOS-255 |
| 24 | A drop-ship facility that several organizations use | Its integration is not changed while an organization outside the user's own uses it | SEC-BAP-238 |
| 25 | The 20 open Low findings that asked for a decision (2026-12-30) | 17 are fixed as their entries say, 3 are accepted | [Security-Review2-Low](Security-Review2-Low.md) |
| 26 | A renewal payment sent before a refund cancelled the subscription, and approved after it (2026-12-30) | The charge and the access stay; the store's staff are told, and the customer's mail says it | mr-mantle `4b38ddc30`, `1ac34e463` |

### How two of the answers fit the rest

- **Decision 12 and step 8's "no network".** A registry check needs a network, and step 8 gave the four kinds of
  run none. The plan squares them by making the registry checks a fifth kind with its own container: lock files and
  manifests only, access to the registry or advisory service only, nothing installed, no project code. The rule
  that no project code runs with a network holds everywhere.
- **Decisions 14 and 15.** The baseline is public in the tree and a change review's report is not. So a finding made
  after 0.1.0 enters the baseline only once SECURITY.md's process has made it public; until then it stays in the
  maintainers' report.

### Left to the reviewers

Nothing is left for the owner. Two choices are left to whoever does the work, and each is recorded in its report: which
standard scanner reads the Gradle dependencies and the webroot manifest (unit E2; it has to work from the lock or
manifest alone), and where the maintainers-only report is written when the pipeline job is built (phase 6;
SECURITY.md's private report to the Board is the model).

## Coverage

Three scripted runs, each approved by the owner and made in a cloud container, are recorded with their pinned commits,
tools and commands: [chunk 1](https://github.com/moqui/mr-moqui-info/tree/master/security-review2/2026-12-20-rc2-chunk1/index.md) at `v0.1.0-rc2`,
[chunk 2](https://github.com/moqui/mr-moqui-info/tree/master/security-review2/2026-12-20-master-chunk2/index.md) and [chunk 3](https://github.com/moqui/mr-moqui-info/tree/master/security-review2/2026-12-21-master-chunk3/index.md) at master
(mr-moqui `5c22ecc4a` and `84d9310f5`). What they left were leads. Each lead above Low, and each Low one listed here, was
read again against the code of 2026-12-22 before it was fixed or closed. That is a first reading, not the independent
second check of step 6.

| Unit or pass | Read at | State | What is left |
| --- | --- | --- | --- |
| Threat model | mr-moqui `3885baa6` | Done, with the owner's answers: [Threat-Model](../docs/security/Threat-Model.md) | |
| Check first | rc2 | Done; its specs pass (429 features) and both lints are clean | |
| E1, by script | rc2 | Scripts done: no advisory in the four lock files and the desktop app's | The licenses check over the whole graph |
| E2 | rc2 | Scripts done: no npm advisory (656 packages); the 49 webroot libraries rebuilt and match | Gradle resolved (no Android SDK there), and a Gradle lock |
| E3, E4, first | rc2 | Read by script and by hand: 10 Medium leads, fixed below or closed | |
| E5, by script | chunk 3 | Inventory done: 864 `unsafe` sites, the server's 20 exactly the reviewed list | Below |
| E6, by script | rc2 | Advisories only: none | Read with A22 and A23 |
| E7 | rc2 | The scan done: 74,547 messages, no markup, script or link added | The sensitive messages compared with the English |
| P1 | chunk 2; mr-moqui `6098c8331` | The table done: 3,734 screens, 13,231 transitions, 1,792 other entries. The anonymous ones, 590, were read twice, each whole or traced in both readings (the release gate): 495 at `6098c8331`, and the other 95 at `536ca487d` | The peers compared; what changed since, at the final pin |
| P2 | chunk 2 | The corpus done: 222 requests from loopback and from another address, no bypass, no traversal | The reading of each pair of readers |
| P4 | chunk 3 | The table done: 4,012 bounds; no reader is unbounded on an anonymous path | The PDF, media, ML and audio parsers |
| P5 | chunk 3 | 202 High and Medium rows of round 1 in 24 shapes, searched for over the tree: no variant an anonymous caller reaches; 12 of the 13 second-path fixes hold and the owner superseded the 13th | Four shapes to triage; the 246 security commits to read |
| P6 | rc2 | The proofs run: none failed; the 333 places the threat model names exist | Round 1's found sound list line by line |
| A20, A21 local models | a, e | Read: 332 whole, 15 traced, 32 sampled, with our Candle fork | 99 files of the fork: 40 are tests, benchmarks and examples, most of the others GPU kernels, module lists and manifests. Nothing was run on a GPU |
| A22 media, E6 media | a | Read whole: 50 | Which FFmpeg versions refuse a frame of another size |
| A23 mesh radios, E6 mesh | a | Read: 56 whole, 1 traced, 4 sampled (examples and the airtime table) | What a radio's own firmware does |
| A24 bridges and federation | e | Read: 58 whole, 57 traced | Real servers and phones on the other side |
| A25 MCP, A2A, gateway | c | Read: 44 whole, 31 traced, 11 sampled (skills, constitution, settings) | |
| A26 Agent Code | c | Read: 28 whole, 1 traced | What the plan's later phases add |
| A27 presenter and browser worker | a | Read: 30 whole, 1 traced, 1 sampled | The presenter with other sites on, which is off |
| A28 listeners, links, shedding | e | Read: 39 whole, 86 traced | |
| A29 secrets as built | b, c | Read whole: 138, and 1 sampled | The clients' own key stores on Windows and macOS |
| B18 desktop web tabs and vault fill | a | Read: 103 whole, 24 traced, 24 sampled (the window and display code of the patched CEF runtime) | Filling a field, and a passkey, tried by a person in the real app |
| B19, B20 phone and desktop apps | a, c | Read: 264 whole, 75 traced, 115 sampled (commands whose work other units read, and the parts of wry that equal its release) | iOS, which has no build yet; autofill with real browsers on a phone |
| B21 workbooks and co-editing | b, e | Read: 37 whole, 1 traced, 3 sampled, with our forks of IronCalc and yrs | |
| B22 configuration, install, upgrade | c | Read: 90 whole, 8 traced | |
| B23 maps and location sharing | c | Read: 66 whole, 9 traced, 2 sampled. The map files were read by a reader of their own | The real time and memory of the largest files |
| B24 terminal | c | Read: 36 whole, 42 traced, 3 sampled | |
| B25 Dev AIDE and Dev HEMP | c | Read: 172 whole, 26 traced, 9 sampled | The page's own scripts were searched, not read |
| B26 framework services and screens | c | Read: 424 whole, 141 traced, 241 sampled | The largest part sampled: 30 screens of System under Llm, 31 service files, the shell's style sheets and libraries, the pages of Tools. The snapshot tools were read for what they open, call and log |
| B27 agents and models | c | Read: 111 whole, 11 traced, 2 sampled | |
| C10 forum and Smithy | b | Read: 190 whole, 84 traced, 14 sampled (settings pages and page scripts) | Those pages, beyond the services they call |
| D16 Marble | b | Read by four readers: 358 whole, 1,742 traced, 432 sampled. Then twice more by route: what a person can change, and what a person can see (c) | Of the sampled ones most are assets, accounting reports, manufacturing and shipment pages whose widgets were not read line by line |
| D17 Mantle's services | b | Read: 465 whole, 173 traced, 23 sampled (people, work and requests) | The bodies of those 23, beyond their checks |
| D18 BOSS | b | Read: 153 whole, 1,153 traced, 327 sampled | People is the weakest: many of its screens were followed to their service and no further. The settings and report pages of Accounting, Warehouse and Purchasing |
| D19 access rules across the components | b | Read: 384 whole, 353 traced, 26 sampled | The largest service files were searched for the rules, not read again |
| D20 Mantle's REST root | b | Read: 45 whole, 427 traced, 7 sampled. The methods that only `ADMIN` reaches were followed to their grant and their service's name | The bodies of those services |
| Changed files on no unit's list, framework | e | Read: 271 whole, 485 traced, 48 sampled (entity files) | |
| Changed files on no unit's list, Mantle, BOSS and Marble | e | Read: 166 whole, 181 traced, 112 sampled (entity, view and demo files, compared by script with the earlier state) | |
| E1 our forks of dependencies | e | Read: quickjs-oxide, IronCalc, stun-proto, rust-mysql-simple, yrs: 134 whole, 42 traced of 264 changed files | 88 files, the tests, benchmarks and examples of the two largest. `ring` and the build scripts of dependencies |
| E3, E4 release scripts, containers, units | e | Read: 45 whole, 41 traced, 2 sampled | A release build made and compared at the final pin |
| E5 native code | a, c | The patch sites of the desktop and phone runtimes were read with B18 to B20 | The MySQL driver's `transmute`; fuzzing |
| P3 stored credentials | d | Done: 141 families of credentials followed from their making to their end | Backups that are kept elsewhere |
| P7 chains | | Not started | All: the Low findings that were fixed last and the closed leads are its start |
| P8 second check | a to e | Most of the findings above Info were read again by a second reader who did not write them, the High ones first; others by the reviewer of the fix. A few were refuted, and one could not be settled by reading | The final pin |
| P9 second reading | c | Done by an attacker's route for A22, A23, A27, B18 to B20, B23's files and D16. 169 paths were followed to a sound end | The other units have had one reading |

The rows from A20 on are of the reading of December 23. **Whole** is a file read to its end. **Traced** is an entry
followed to the check that decides it. **Sampled** is one that was opened or listed and not followed. The counts are
of the entries on the readers' lists: files, screens, transitions, services, exports and commands. An entry that two
readers held counts once, at its deepest reading. A letter under "Read at" stands for these commits, all of
2026-12-23:

| | mr-moqui | mr-mantle | mr-boss | mr-marble | mr-pass |
| --- | --- | --- | --- | --- | --- |
| a | `27a4089c3` | `6edb171d` | `70eeb8c7` | `9d024618` | `984a098` |
| b | `260eca3d8` | `6edb171d` | `70eeb8c7` | `9d024618` | `984a098` |
| c | `6c54af9ae` | `f5785bd6` | `f4f2d655` | `9d024618` | `f0267f8` |
| d | `30d05ccbc` | `0f3fe621` | `3f6ad4d5` | `fba471d9` | `f0267f8` |
| e | `83d497229` | `3f62e488` | `36bfc18f` | `0c3f4c9c` | `e1c8191` |

How it was read: each unit by a reader with its list of files and entries; the largest ones, and what faces other
people, once more by a second reader who followed an attacker's route and not the files. A finding was then read by a
checker who did not write it, against the code and its callers, for whether it holds, how bad it is and what a fix
must leave working. Each fix was read by a reviewer before it was merged, and its corrections read again. What was
read is code. Nothing was run, so times, amounts and races are judged from the text.

### Gaps

- **Not read:** the largest sampled parts in the table: the framework's administration screens under Llm and Tools,
  some screens of People and the settings and report pages of Accounting, Warehouse and Purchasing in BOSS, and
  Marble's pages of assets, accounting reports, manufacturing and shipments. They were followed to the services that
  they call; what the pages themselves show was not read line by line.
- **Read once:** all but the units that P9 names.
- **Not run:** what depends on a device, a browser, a radio, a GPU, another server or a real provider. See
  [Testing-Needed](Testing-Needed.md).
- **Not started:** P7, whether several small findings together make a larger one; and, since 2026-12-28, unit E8 (mr-home and
  mr-three).
- **Read by change only:** what was merged on December 23 and 24 beside the fixes (custom fields, billing by a line's
  unit, encrypted fields left out of answers, the task page). Its own authors' reviews and the merge were read, not
  each file again.
- **The organization filter rules** ([below](#organization-filter-rules)) were written after this reading. Each step
  was read by a reviewer who did not write it, and its corrections were read again.

## Found sound

From the scripted runs, each at the commit its run read:

- No screen that needs a sign-in opened without one (3,490 asked); no request of the corpus reached a page or file it
  should not, and only `/health` and `/metrics` answer loopback otherwise than another address.
- Every router reads its body with a limit of its own, and the decoders carry caps.
- The server's `unsafe` sites are the reviewed ones, and the GPL helper forbids them.
- No known advisory in a Cargo or npm dependency. No live credential in the history of seven repositories.
- The 154 places in JavaScript that turn authorization off put it back. The HTTP clients built outside
  `moqui_lib::http` use its resolvers.
- No localized message adds an expression the English lacks and gets it rendered: the framework refuses it.
- On the demo server's conf the sign-in, burst and forwarded-address limits hold from another address, and the 12 stubbed
  screens stay stubbed. On `MoquiDemoConf.xml`, where those three proofs failed on December 20, they pass since the fix
  (run on 2026-12-22 from a container's gateway address).

From the readers of December 23, each at the commit of its unit:

- **Sessions and sign-in.** A session cookie carries a code that is made with a key outside the database; a new id
  comes with each change of user. Every credential goes through one gate, and every password path asks for the second
  factor. A wrong name and a wrong password cost the same and answer the same.
- **Agents.** Tools run as the user. An approval holds for the arguments and the record that were shown. A policy that
  cannot be read refuses. MCP's codes and tokens are used once and end with their grant. A remote service's text is
  marked as such.
- **Agent Code and Dev AIDE.** Another user's thread is not found, whatever is asked of it. An agent's container has
  no network, no engine socket and no secret of the server's, it gets only the files that git lists, and what comes
  back stays inside its folder.
- **Vault.** An encrypted value opens only in its own place, for its own item. Taking a member out makes the keys
  anew.
- **Seal and encrypted fields.** With the keys away a write fails and never falls back to clear text. A value copied
  to another row does not open.
- **Links between instances and members.** Both ends hold the other's key before anything is answered, a pairing works
  once, and an old link's messages cannot be sent again.
- **The approval engine.** Who asks for something and whom it is about do not decide it, also with another account of
  the same person, and a decision is of one revision.
- **Money.** Payment runs are fixed when they are approved and checked again when they are paid. Bank lines,
  statements and bank files ask for the account they belong to. Payroll's runs, results and payslips stay with the
  employer and the employee.
- **Warehouse and production in BOSS.** Receiving, picking, packing, moves, counts and returns ask for the permission,
  and for the facility or a check of their own.
- **Forum and Smithy.** "Not found" comes before any other answer for what is private, in pages, lists, counts,
  search, mail and references. Nobody gives a role above their own.
- **REST and DAV.** REST's entity operations refuse the entities that no tool may open, and a `/mantle/my` operation
  takes no other person's id. A DAV request has the scope of the path that is served, and another user's name is not
  found.
- **Files.** Drive paths cannot leave their drive, a public link asks its maker's right at each use, and trash asks
  for the place a file came from.
- **Chat, calls and bridges.** A room's pages and messages ask for its access each time they are opened. A guest's
  credential is bound to its call. Another XMPP server speaks only for a domain it has proved.
- **Outside requests.** Internal addresses are refused at the start, at each redirect and at the address that is
  connected to, and a credential stays with its origin.
- **Media helper.** It reads what it is given and opens no address and no second file, and no request carries an
  option of FFmpeg.
- **The apps.** A page in a web tab has none of the app's commands. The parts of the Android app that act are closed
  to other apps, or ask for the system's own permission. Vault values are filled only after a person's pick. The
  service worker keeps static files alone.
- **Bulk writes and rules.** The rules on records run for each row of a bulk write.
- **Releases.** Most of what the build downloads is held to sums in the repository (the rest is SEC-OUT-91 and
  SEC-CLI-104), and a signature is verified after it is made.

Round 1's list is the start for the rest; pass P6 says which of its lines still hold at the pinned commit.

## What is left

Filled at the close, in round 1's form. As of 2026-12-24, besides the units and passes [Coverage](#coverage) shows as
left:

- **The organization filter rules** are built ([below](#organization-filter-rules)). The time of the largest lists is
  still to be measured, and a person does an ordinary day's work under them ([Testing-Needed](Testing-Needed.md#apps)).
- **The Low findings** of the reading, the smaller points from the reviews of the fixes and of the filter rules, and the Info
  findings: done (2026-12-25).
- **Unit E8** (2026-12-28): mr-home and mr-three, back in the release set and not read.
- **Pass P7**, whether several small findings together make a larger one, and a second reading of the units that had
  one ([Gaps](#gaps)).
- **Left by the owner's decision, 2026-12-23**: the two Medium
  findings of round 1 that are fixed in part, SEC-DAT-82 and SEC-CLI-81
  ([Remaining-Work](Remaining-Work.md#sessions-notifications-and-security)).
- **The anonymous surface**: no finding is open. What the readers found wrong in the maps is corrected, and
  the sign-in pathways they listed are in [Sign-In-Pathways](../docs/security/Sign-In-Pathways.md).
- **Decided by the owner, 2026-12-23:** with pipelines off, the managers of a repository still see its past runs, and
  nobody else does; a commit's `.diff` past its limit is refused with an error, never cut short; 120 delivery steps and a
  voicemail box of 500 messages stay the defaults; other XMPP servers are blocked in a screen (System, Mail and
  protocols, XMPP servers), and the edge node refuses them too, for the node that blocks them alone; username look-ups of
  a vault key stay open to every signed-in user, 30 a minute; a confirmed move of a managed instance that no link uses
  ends after 24 hours (`manage@address-confirm-hours`), and a link names the cluster member that holds it.
- **For a person to check before the release**, as no test covers it: a checkout with a real carrier and tax service; the
  limits with real IPv6 clients and behind a proxy; calls over TCP and TURN from browsers; mail from slow and non-ASCII
  senders behind a PROXY front; a block between two real XMPP servers; the full mailbox's announcement on a phone; a PASS
  frontend and a long telemetry stream on the HTTPS port with web protection on; `/health` through a local proxy; static file
  names on Windows (SEC-WEB-209); a managed instance that moves while a manager is down.
- **Decided by the owner, 2026-12-22:** someone of another server whom a moderator took out of a room comes back by a button
  there, and one who left by themselves stays an outside member until a moderator removes them; a room linked to a group
  of another network counts as one with outside people from the link on; a password change offers to end the account's
  keys too; rsipstack is looked at again near the release ([Remaining-Work](Remaining-Work.md#sessions-notifications-and-security)).
- **Untested change:** SEC-COM-225 was made from reading alone; a person checks a JMP number's texts and calls before the
  release.
- **Built after the reading, for the last pass to read:** people in one place on the notification socket (`moqui-host`
  `notws/room.rs` and `notws/room/`, the branch of `run_socket` that sends what is not queued, `ask_room` in `moqui-core`
  `screen/shell.rs`, the conf hook that runs with authorization on, and that what its service says of a person and a place is not
  recorded, `telemetry::unrecorded`; `cluster/latest.rs` and the topic `room-presence`): that one
  who is not shown is sent to nobody, that a mark of a veiled zone tells no person, and what one member of a cluster believes
  of another ([Routes](../docs/security/Attack-Surface-Routes.md), [Cluster-Edge](../docs/security/Attack-Surface-Cluster-Edge.md)).
- **And the voices of a place** (`moqui-rtc` `voices.rs`, `moqui-host` `rtc/place_voices.rs`, `notws/room/voice.rs`, the datagrams that `rtc/driver.rs` hands on, and
  `names::forget` in `moqui-core` `watch/names.rs`): that nobody is heard, or hears, over a border, from the very turn of a crossing; that a page has a word on its
  own line alone; that a line's address takes nothing of a call's; and that nothing of who talked is kept
  ([Comms, Call media](../docs/security/Attack-Surface-Comms.md#call-media)).
- **Built after the reading too:** a room's call walked into (mr-moqui `b70787f38`, `c0dfe8ade`, `cbd8b7068`, `4a893138e`, `bace90324`, `6f914261f`): who `get#RoomCalls` and the
  push `roomCall` tell of a call (`Calls.js` `roomCalls` and `sendRoomCall`, two forms of one rule), that a quiet start writes of nobody
  else, that a link of the room which leads into its call makes nobody its host and lets no guest in unasked (`linkCall`, `straightIn`),
  what the media node keeps of a leg and for how long (`Said` in `rtc/driver.rs`), and `CallTransitions.xml`, whose transitions are
  open to whom the including screen is ([Comms](../docs/security/Attack-Surface-Comms.md#call-services)).
- **And the tabs of one user in a call and in a room** (mr-moqui `ad2e91823`, `8bafade0e`, `e8d86628c`, `bd9835795`, `45afc5400`,
  `7e22bef9e`, `ee82e7b14`, `87707ab1a`, `055e4f8ec`): which leg a tab is given (`legOfTab` in `Calls.js`, never another tab's), that the id is only in a request's body
  and four digits of it only where a user has two (`view`, and the pushes of `signal#Typing`), and the keys of an encrypted
  call that two tabs of a browser give each other (`tellTabs` in `WebrootCrypto.js`, and what `take` in
  `WebrootCallKeys.js` accepts of it); and whose acknowledgement of a recording or a transcript a new leg starts with (`partyAnswer` in
  `CallRecordings.js` and `CallCaptions.js`), and that a transfer closes all legs of who made it (`transferLeave`).
- **And the tabs of one user in a meeting in 3D** (mr-three `cbc8988`, `80346c9`; mr-moqui `770ced15b`, `b0db94f5a`): what `place` of
  `screen/venue.xml` tells a user of their own legs by the tab that asks (`ownLegs` in `script/Meetings.js`: nobody else's, and no tab's
  id whole), and that `without` of `moqui.call.join` only hides controls: the screen's own transitions are what may be asked.
- **And who may ask what of a call from that page** (mr-three `95aceaf`, `f80734f`, `dc58c61`; mr-moqui `f0a07d496`, `9cd698b72`): `check` and
  `isInCall` in `script/Meetings.js` (who is in a call by an answered leg is let past the right to come in, so `COMING_IN` must name each
  transition that lets somebody in), `membersOnly` and `closedTo` in `Calls.js` at each way into a call (a link, by hand, a number, a merge), and whom
  `callQuietRoom` rings.
- **And after it:** `memberIds` in the answer of a `socket-room` service (`notws/room.rs`, `notws/room/rights.rs`): that a place whose service
  does not say so tells no user id but by `userIds` and the chat's rule, and that a card is made anew when the answer changes
  ([Routes](../docs/security/Attack-Surface-Routes.md)).
- **And an account from outside** (one that holds `EXTERNAL_USER`, or is in no group besides `ALL_USERS`; a failed read counts as one):
  - mr-moqui `aada37574`: the rule, `is_outside_account` and `outside_account` in `user/preference.rs`, and `ec.user.isOutsideAccount`. Records, rooms
    and models go on asking `is_external_user`.
  - mr-moqui `d6928b7ad`: it is told no other user's presence, in `get#UserStatuses` and in the pushes, and `UserStatuses.js` reads all without a
    parameter that a request could give.
  - mr-moqui `6ac0c7910`: the services that give out the Constitution refuse it (`reader` in `constitution/services.rs`); the MCP resource
    has no check of its own but `McpServerUse`.
  - mr-moqui `f0d4b6520`, `8c454b141`: no terminal, at `/termws`, in the terminal's services, `apps`, `agent-apps` and the login dialog, and an open one
    ends at the next recheck, but not for a failed read ([SSH](../docs/security/Attack-Surface-SSH.md)).
  - mr-moqui `e9341226f`: a window that watches a shared terminal over SSH ends too. mr-moqui `ba704144d`: a run reads the references of its own document
    though its account is in no group.
  - mr-three `ebaf02a`, `8d1102f`: the meetings ask the same rule (`isOutside` in `script/Entry.js`), and who hears a knock.
- **And whom an agent is offered to, and where it may be** ([AI](../docs/security/Attack-Surface-AI.md)):
  - mr-moqui `7597b5d9b`: `usePermissionId` at each list and start of an agent (`offered_to` in `run/context.rs`; `start_run` is the guard that
    counts, `lost_standing` ends a run), which runs are exempt (`offer_asked`: a presenter's, a worker's, a trigger's as a service account), and that the grant is
    read whatever the user withheld (`granted_whatever_withheld`).
  - mr-moqui `d96299b3e`: `screenPaths`, asked before a `go` and of each answer of the screen tool (`is_under` in `screen.rs`, `is_shown` in
    `tools/screen.rs`); `data`, `search` and `run_tool` are not held to it, so the agent's tool policy has to leave them out.
  - mr-moqui `b1e03a447`: `moqui.assist.openAt` fills in a question and sends nothing.
  - mr-moqui `4c1a26b98`: `assistAgent` on a link opens the terminal's pane at an agent the user is offered, and nothing in a session that an agent works.
  - mr-three `a9a54ac`, `21ecf4d`: the seven agents of the town, their policy rows (read alone) and `screenPaths` (`data/ThreeAgentData.xml`), and who is offered
    one (`script/Cast.js`, which shows and guards nothing).
- **And private paths, of which nothing is taken from a browser** ([Routes](../docs/security/Attack-Surface-Routes.md)):
  - mr-moqui `3c404d90b`: `min-length` of a `token-path`, for an id in an address that is shorter than a token.
  - mr-moqui `ceb3cd1aa`: `telemetry/private_path.rs`, and what the server drops by it: a browser's records, those of a span's trace, replay
    chunks, attempts and abandoned forms that name no page, and its own events.
  - mr-moqui `6604648a6`: `WebrootRum.js` records nothing there and ends a replay for the rest of the page load.
  - mr-three `c4a149e`: the village, the venues and `/threestatic` are private, and a venue's room id is cut out of traced addresses.
  - mr-moqui `96ed048d9`, mr-three `01b8ff0`: a replay ends for good where the town is behind a page, and presses on the town count for nothing.
  - mr-moqui `0aa9c98b4`: a visit keeps the path alone of a private address.
  - Older than these, and open: `scrub` in `telemetry/browser.rs` reads the camelCase names of OTLP alone, while the decoder takes `resource_spans`
    too, so a post made by hand keeps the `service.name` and the span kind it claims.
- **And what a count or a sign told of others' records:** Support's account card counts the cases that the person may list (mr-mantle `2e57a6d36`,
  `c77eec7e2`: `accountCard` in `SupportPortal.js`), and the town's day leaves out the events of a household (mr-three `e032e77`: `TodaysEvents.js`).
- **And the mods of the town**, by which a component adds a house, a room, readings, an agent, a script of the page and a look (mr-three, in
  [Mods](https://github.com/moqui/mr-three/blob/master/docs/Mods.md) and the component's attack surface; all of it off until an administrator turns it on):
  - mr-three `98bbb5d`, `742378a`, `2ed479d`: what is found and checked of a `mod.json` (`script/Mods.js`, `ModCheck.js`), who turns it on and what is kept
    (`ModAdmin.js`, `ModState.js`), and what a script of a mod gets in the page (`js/mods.mjs`: it runs with all that the person may do).
  - mr-three `c6a4a33`: a text of a look goes into the page and into sentences of the server, and none is run (`Words.fill`, `ThemeCheck.js`).
  - mr-three `bdddc00`, `59d6b0f`: whoever an app is hidden from gets the answers of a server without the mod; one place says which houses and rooms there are.
  - mr-three `192a67f`: what a mod keeps, for whom, and that `world` is an administrator's.
  - mr-three `22b5229`, `76c4454`: a broken file or script of a mod costs its own part alone.
  - mr-marble `cd647f94`, mr-moqui `da910f697`: the sources of the coach house and of the example, each behind its screen, and `/exampleyardstatic`,
    which answers anybody.
- **And visitors from outside in the town**, and what an account from outside reaches at all (each read once by reviewers who had not built it, but the
  last two):
  - mr-moqui `dc21aa071`, `17c257a02`: a person from outside in a room of the socket: their name, the zones they are seen from and told nothing of, and the
    list of their words (`notws/room.rs`, `room/rights.rs`, `room/cluster.rs`).
  - mr-three `941e00b`, `a6a85aa`: who visits (`mayVisit`), and what is open to them (`VISITS` in `script/Entry.js`, the rows of `THREE_WORLD_VISIT`).
  - mr-mantle `7c2a6563f`, mr-three `6c3ebe3`: what waits at a counter, by the filter of the list it leads to; mr-mantle `ca16e3cb9`: `SITE_CUSTOMER`.
  - mr-pass `59c9e32`: the six pages that an origin of `pass@frame-origins` may frame.
  - mr-moqui `69c02cd2c`: the wiki's rules for an account from outside (`WikiAccess.js`), a hole that was older than the village.
  - mr-moqui `c7e772bcd`: outside answers, off as shipped, **not reviewed yet** (`crates/moqui-llm/src/outside.rs`).
- **And two faults of the framework found on the way:** an approved save that the screen refused was told as saved (mr-moqui `9eaa90858`), and a refusal looked
  up in the user's language while the messages were held ended the request's worker (`3ff8a98b1`).
- **The final pin**, and the check of every entry here at those commits, just before the release.
- **Of the units, still to read:** the MySQL driver's `transmute` of a lifetime (E5), and the four untriaged shapes of
  P5 (unbounded work, git, sign-in entry points, global flags).
- **For Remaining-Work** ([its row](Remaining-Work.md#sessions-notifications-and-security)): the entry points as a baseline,
  the l10n scan as a lint, gitleaks in the release audit, LIKE escaping, a Gradle lock, and fuzzing the MMS, mesh and GGUF parsers.

### Untested changes

By rule, a fix of a High finding has no test that names what it closed. The ordinary specs of the same pages and
services run. Beyond these, no test covers the following, and a person looks at them before the release
([Testing-Needed](Testing-Needed.md)):

- the desktop app's filling of a sign-in and its passkeys, and the phone's autofill and contacts sync, which no test
  builds or runs;
- the limits on what other XMPP servers, bridges and call signaling may cost, beyond the unit tests of the counters;
- a shape check in the GPU kernels, where no GPU was at hand;
- a rotation of stored passwords against real container hosts, and a new root key on a cluster of processes;
- the organization filter rules on a copy of real data, and the time of the largest lists;
- a direct message and a command from a real radio that runs Meshtastic;
- the release archives, made from fresh clones.

### What the reading started from

| Unit or pass | Started from (folders of the evidence) |
| --- | --- |
| A20, A21 | chunk 3 `e5-native/` (the GGUF map), `p4-limits/` (the ML rows) |
| A22, E6 | chunk 1 `e6-helper/` |
| A23, B19 | chunk 3 `e5-native/`: radio frames and MMS messages into their parsers, the 65 JNI exports |
| A26, A28, B24 | chunk 3 `p4-limits/`; chunk 2 `c-request-corpus/`, `d-remote-proofs/` |
| A27 | chunk 3 `p4-limits/` (the DevTools pipe) |
| B18 | chunk 3 `e5-native/`: the 13 sites the desktop patch adds, 8 with no SAFETY comment |
| D16 to D20 | chunk 2 `a-entry-points/`, `b-demo-exposure/`; chunk 3 `p5-history/` |
| P3 | Nothing yet |
| P7, not begun | The Low findings and the closed leads |

## Counts

As of 2026-12-24; filled at the close with a table of both reviews together.

**The scripted runs and the anonymous surface.** The 16 from the scripted runs and
SEC-COM-225 are fixed; of the rest the Medium and the Low are fixed, and the 25 Info are fixed or closed. The hardening
listed under the table of findings has no numbers and is not counted.

| Area | Critical | High | Medium | Low | Info | All |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| AI | | | 1 | 6 | 3 | 10 |
| CLI | | | | 2 | | 2 |
| CLU | | | 2 | 6 | 3 | 11 |
| COM | | 1 | 9 | 13 | 5 | 28 |
| DAT | | | | 1 | | 1 |
| DEV | | | 2 | | | 2 |
| FIL | | | 1 | 5 | | 6 |
| GIT | | | 2 | 1 | 1 | 4 |
| MAIL | | | 3 | 5 | | 8 |
| OUT | | 1 | 2 | 1 | | 4 |
| PFS | | | 4 | 10 | 5 | 19 |
| PSA | | | 1 | 2 | | 3 |
| PSF | | | 1 | 2 | 1 | 4 |
| PSS | | | | 3 | 3 | 6 |
| SCR | | | | 1 | | 1 |
| SUP | | | 3 | | | 3 |
| TLS | | | 1 | 2 | 1 | 4 |
| WEB | | | 4 | 13 | 3 | 20 |
| **All** | **0** | **2** | **36** | **73** | **25** | **136** |

**What a signed-in user reaches, and the units.** Every High and Medium finding is fixed. Of the Low ones that have a
row 3 are accepted and the others fixed. The list is not complete yet: a row that needs more time before it is public
is added later, and the counts with it.

| Area | High | Medium | Low, fixed or accepted | Low, open | Info, open | All |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ADM | | 5 | 7 | | 3 | 15 |
| AI | | 6 | 26 | | 19 | 51 |
| BAP | 3 | 8 | 26 | | 5 | 42 |
| BOS | 2 | 24 | 27 | | 10 | 63 |
| CLI | | 4 | 23 | | 18 | 45 |
| CLU | 1 | 2 | 9 | | 3 | 15 |
| COM | | 17 | 23 | | 10 | 50 |
| DAT | | 5 | 26 | | 17 | 48 |
| DEV | 1 | 4 | 12 | | 11 | 28 |
| FIL | 1 | 6 | 9 | | 4 | 20 |
| GIT | | 7 | 8 | | 2 | 17 |
| MAIL | | 1 | 1 | | | 2 |
| MAR | 2 | 1 | 2 | | 3 | 8 |
| OUT | | 2 | 4 | | 4 | 10 |
| PSA | | 1 | | | | 1 |
| PSF | | 3 | 4 | | | 7 |
| PSS | | 1 | | | | 1 |
| SCR | 1 | 4 | 4 | | 2 | 11 |
| SUP | 1 | 2 | 3 | | 1 | 7 |
| TLS | 2 | 11 | 13 | | 8 | 34 |
| WEB | 1 | 1 | 4 | | 2 | 8 |
| **All** | **15** | **115** | **231** | **0** | **122** | **483** |

SEC-AI-103 to 109, found by the Assist presenter's own security pass, are listed below and not counted.

## Findings by area

Filled by the area writers, in round 1's columns. Each fix has a regression test, named in its commit, unless its row says it is untested.

The rows that end in a reader's number (F1-1 and on) are from the first reading of the anonymous surface; what each rests
on is in that reader's report ([evidence](https://github.com/moqui/mr-moqui-info/tree/master/security-review2/2026-12-22-anonymous-surface/index.md)). `reported` is the reader's word alone; `confirmed` means the
lead read the cited code again. The Medium ones are fixed after the second reading, once with their variants; the Low ones
are the owner's to pick from. Fixes are made from reading, with no test that reproduces the fault, and their rows say so.

In each area the rows from the reading of December 23 follow the earlier ones; they begin at SEC-ADM-201, SEC-AI-211,
SEC-BAP-201, SEC-BOS-201, SEC-CLI-203, SEC-CLU-212, SEC-COM-229, SEC-DAT-202, SEC-DEV-203, SEC-FIL-207, SEC-GIT-205,
SEC-MAIL-209, SEC-MAR-201, SEC-OUT-205, SEC-PSA-204, SEC-PSF-205, SEC-PSS-207, SEC-SCR-202, SEC-SUP-204, SEC-TLS-205
and SEC-WEB-225. One row stands for one cause, and names every reader who found it. The severity is the one after the
check. `confirmed` means there that someone who did not write the finding read the cited code again. The Medium and
Low fixes have a regression test of the correct behavior unless the commit says otherwise. The High ones have none, by
rule: they were made and reviewed from reading ([Untested changes](#untested-changes)). A row is in `MAR` when the way
in is one of Marble's screens, whichever component holds the corrected code.

| ID | Location | Finding | Severity | Status |
| --- | --- | --- | --- | --- |
| SEC-ADM-201 | `moqui-core/src/user/authz.rs`; `mr-mantle` `party/Identity.js` | An identity operator could act on the account of an administrator whose rights they do not hold | Medium | confirmed, fixed 2026-12-23: an account in a group that a wider administrator assigns is changed only by such an administrator (G4a-2) |
| SEC-ADM-202 | framework `impl/UserServices.xml` `update#UserAccount`, `patch#UserAccount` | An account's own user may change fields of it that an administrator sets | Medium | confirmed, fixed 2026-12-23: a list names what a person changes of their own account; the rest asks `ADMIN_IDENTITY_MANAGE` (N2-1, N2-2) |
| SEC-ADM-203 | `moqui-core/src/user/session.rs`; framework `impl/UserServices.xml` | A browser's push subscription outlived the session it was made in | Medium | confirmed, fixed 2026-12-23: it ends with its session, and follows a new sign-in in the same browser (P3a-1) |
| SEC-ADM-204 | framework `chat/Mesh.js`; `mr-mantle` `party/Identity.js` | A mesh radio linked to an account outlived the account's other credentials, and was linked with no recent sign-in | Medium | confirmed, fixed 2026-12-23: the ways that end an account's credentials end its radios, and the link code asks for a recent sign-in (P3a-9, U4-9) |
| SEC-ADM-205 | `moqui-core/src/service/system_sync/entity_sync.rs` | An entity sync can carry changes to accounts' sign-in fields | Medium | confirmed, fixed 2026-12-23: refused unless `entity-facade@sync-account-identity` is on, for a replica that must have them (N7-1) |
| SEC-ADM-206 | framework `admin/Identity.js` `revoke#AccountAccess` | Ending an account's access left some of its machine credentials | Low | confirmed, fixed 2026-12-23: it ends every kind the account has, goes on past one that fails, and says what ended (P3c-3) |
| SEC-ADM-207 | `moqui-core/src/user/login.rs`, `service/user_keys.rs` | Ending a device by a key that a renewal had just replaced left its newer key signed in | Low | confirmed, fixed 2026-12-24: a renewal locks the device's keys and is one transaction, and ending any key of a device ends all of them (P3a-3) |
| SEC-ADM-208 | `moqui-core/src/service/user_keys.rs` | A key that a device made for one service outlived the device, and nobody was told | Low | confirmed, fixed 2026-12-24: the key says which device made it, and signing the device out names the keys that still work and offers to end them (P3a-4) |
| SEC-ADM-209 | `moqui-core/src/service/mesh_admin.rs` | A command over a mesh radio could change some rows that no generic tool may write | Low | confirmed, fixed 2026-12-24: it is refused as there, but for an update that only ends an invitation, a link, a share or a grant (R-2j-5) |
| SEC-ADM-210 | framework `Security.eecas.xml`, git repositories and remotes | A connection given another address kept the secret that was meant for the one before | Low | confirmed, fixed 2026-12-25: the stored secret goes unless it is given again (P3c-2) |
| SEC-ADM-211 | framework `admin/ConfigurationProviders.js` | A sign-in provider could be enabled that signs in accounts with more access than its administrator may give | Low | confirmed, fixed 2026-12-25: protected grants count too, as where such a group is given (G4a-3) |
| SEC-ADM-212 | framework `admin/Access.js`, `admin/Identity.js` | An access administrator could loosen the sign-in rules of their own groups and account | Low | confirmed, fixed 2026-12-25: another access administrator does it, or a member of `ADMIN`, whose change is marked on the audit log (G4a-4) |
| SEC-AI-201 | framework `admin/Identity.js`, `moqui-llm/src/mcp/oauth/` | Ending an account's access leaves its MCP OAuth grants alive, and their refresh tokens go on making access tokens | Medium | confirmed, fixed 2026-12-22: every way an account's keys are ended revokes the grants too (F4-1, S3-1) |
| SEC-AI-202 | `moqui-llm/src/mcp/oauth/clients.rs` `clean_name` | A registered client's name can carry bidirectional and invisible characters onto the consent page | Low | reported, fixed 2026-12-23: visible characters only, set apart from the text around it (F4-2, S3-5) |
| SEC-AI-203 | `moqui-llm/src/mcp/resources/wiki.rs` | A wiki page read by its old address after a move skips the rule that keeps a room's pages from agents | Low | reported, fixed 2026-12-23: the rule is asked of the space the page is in now. No test covers a moved page (F4-3) |
| SEC-AI-204 | `moqui-ml-api/src/chat.rs` | A request's tool results are matched to its calls in quadratic time, and in the gateway before its quota and limits | Low | reported, fixed 2026-12-23: calls are found by id in a table, and the messages are read once the quota and limits have passed (F9-1) |
| SEC-AI-205 | `moqui-llm/src/gateway/pictures.rs` `remote_content` | The gateway's check for inline content knows four key names, so other media addresses pass (SEC-AI-100) | Low | reported, fixed 2026-12-23: media is inline under every name a part has for it; only the conversation's own text may be an address (F9-2) |
| SEC-AI-206 | `moqui-ml-proto/src/message.rs` | The server reads an answer of up to 4 GiB from its helper into memory | Info | reported, fixed 2026-12-25: 512 MiB at most, and no more than was announced (F9-3) |
| SEC-AI-207 | `moqui-llm/src/gateway/mod.rs` `forward` | In a stream, a model server's own error frame reaches the caller | Info | reported, fixed 2026-12-25: the caller gets a text of the gateway (F9-4) |
| SEC-AI-208 | `moqui-ml-helper/src/api/calls.rs` | Engine error detail is kept for the helper's management log | Info | reported, fixed 2026-12-25: the log names the kind of the error alone (F9-5) |
| SEC-AI-209 | `moqui-llm/src/a2a/`; the run event streams | The event streams of runs and A2A tasks never look at their credential again | Low | reported, fixed 2026-12-23: asked again every 60 seconds (S3-3) |
| SEC-AI-210 | `moqui-llm/src/a2a/push.rs` | An A2A task's push notifications go on after the key, client or permission that asked for them ended | Low | reported, fixed 2026-12-23: asked before each notification; the config goes when its access has ended (S3-4) |
| SEC-AI-103, -105, -107, -109 | The presenter ([Attack-Surface-AI](../docs/security/Attack-Surface-AI.md)) | Outside a content session's fence; a removed director; a page's title unwrapped; handshakes held open | | fixed, December 2026 |
| SEC-AI-104 | The browser worker's link | `ws://` carries the token in the clear | | kept by decision until after 0.1.0; a readiness check warns |
| SEC-AI-106, -108 | The content tab's popups; the call tab's session | WebRTC outside the proxy; the call tab's session not held to its page | | -108 fixed in part; the rest deferred with the external web (AP5) |
| SEC-AI-211 | `moqui-code/src/command/` | An Agent Code command could change a setting of a conversation that is not Agent Code's | Medium | confirmed, fixed 2026-12-23: a thread's command acts on Agent Code threads only (G1-1) |
| SEC-AI-212 | `moqui-code/src/command/thread.rs`, `shell.rs` | A thread's options had no longest size, and a snapshot built all of them in memory | Medium | confirmed, fixed 2026-12-23: options, tags and names have one, and a backlog comes in passes (G1-2) |
| SEC-AI-213 | `moqui-llm/src/tools/screen.rs`; `moqui-host/src/llm/screens.rs` | The card for a write an agent makes on a screen showed the agent's changes, not all that the form posts | Medium | confirmed, fixed 2026-12-23: the card lists the rest too (G8b-1) |
| SEC-AI-214 | framework `agent/AgentEval.js`, `SelfAudit.js` | Evaluations and self audits could give another model service a conversation that keeps to local models | Medium | confirmed, fixed 2026-12-23: they go by the server's own rule for Local models only (G9-1, G9-2) |
| SEC-AI-215 | `moqui-ml/src/grammar/schema.rs` | The grammar made from a tool's schema had no bound on its size | Medium | confirmed, fixed 2026-12-23: each kind of a list of types counts once (U1-1) |
| SEC-AI-216 | `moqui-ml-meta/src/store/gguf.rs` | The server read a hand-added model file's header at the sizes the file states | Medium | confirmed, fixed 2026-12-23: only what sizes the model is kept, within a limit (U1-2) |
| SEC-AI-217 | `moqui-llm/src/tools/delegate.rs`, `lazy.rs` | Approval cards left out some arguments and did not say so | Low | confirmed, fixed 2026-12-23: a card names what it does not show (G8b-2) |
| SEC-AI-218 | `moqui-ml/src/ops/glimmer/vision.rs` | One call's images are encoded before the calls take turns, so other callers of that model wait | Low | confirmed, fixed 2026-12-23: images are encoded one at a time, between the other calls' steps (N16a-1) |
| SEC-AI-219 | framework `ml/lib/chat_text.js`; `moqui-llm/src/local/chat.rs` | A built-in model may read a mark in an assistant's earlier text as a real one | Low | confirmed, fixed 2026-12-23: an assistant's text is always text (N16b-1) |
| SEC-AI-220 | `moqui-ml-api/src/request.rs` | The size of a prompt leaves out part of a call's arguments | Low | confirmed, fixed 2026-12-23: arguments count as they are rendered (N16b-2) |
| SEC-AI-221 | our Candle fork, quantized and attention kernels; `moqui-ml/src/ops/` | Two GPU kernels rely on a model file's shapes without checking them | Low | confirmed, fixed 2026-12-23: shapes that do not agree are refused when the model loads, and in the kernels (N23-1, N23-2) |
| SEC-AI-222 | `moqui-ml/src/device.rs` | After a GPU fault every later session of the helper fails | Low | confirmed, fixed 2026-12-23: the helper sees that its device is lost and starts again (N23-3) |
| SEC-AI-223 | `moqui-llm/src/trigger.rs` | A trigger could run any agent as an account that some other agent already named | Low | confirmed, fixed 2026-12-24: an account that is not the trigger's own agent's asks what naming it on an agent asks (G9-4) |
| SEC-AI-224 | `moqui-core/src/screen/agent_tools.rs` | A page's agent tool could show a value of the request where a service's answer belongs | Low | confirmed, fixed 2026-12-24: it runs the page's actions as the page does (R-6h-F1) |
| SEC-AI-225 | tools `Llm/Calls`; `moqui-llm/src/usage.rs` | The text of a provider's error was shown to who may not read a call's content, and kept past its days | Low | confirmed, fixed 2026-12-25: it is content: shown to the call's own user or with `AgentAudit`, and cleared with the rest (Zc-3) |
| SEC-AI-226 | tools `Llm/Conversations/ConversationList.xml` | The list of conversations could be searched and sorted by fields it does not show | Low | confirmed, fixed 2026-12-25: by its listed columns only (G9-3) |
| SEC-AI-227 | `moqui-llm/src/run/` | A message sent with an app password or a key for one service went on in a run with the user's full rights | Low | confirmed, fixed 2026-12-25: what comes in under such a credential holds the rest of the run to it (G8a-3) |
| SEC-AI-228 | `moqui-llm/src/tools/data.rs`, `tools/spill.rs` | Text from outside lost its mark as untrusted when it was cut or read on by parts | Low | confirmed, fixed 2026-12-25: each part shown has its marks, and the server's own line stands outside them (G8b-4) |
| SEC-AI-229 | `moqui-llm/src/presenter.rs` | What earlier commands of a presenter had answered went into its prompt unmarked | Low | confirmed, fixed 2026-12-25: as untrusted text, on one line (U5-1) |
| SEC-AI-230 | `moqui-llm/src/memory.rs`, `skills/learn.rs` | An agent could remember something from a web page or a picture without asking | Low | confirmed, fixed 2026-12-25: it asks as for a tool's result (G8b-3) |
| SEC-AI-231 | `moqui-llm/src/gateway/mod.rs` | A gateway call that was dropped before its answer counted nothing toward the limits | Low | confirmed, fixed 2026-12-25: what was sent is counted by an estimate (G8b-5) |
| SEC-AI-232 | `moqui-host/src/browser_worker/`; `WebrootAssistCover.js` | The presenter read parts of a page that are kept from AI | Low | confirmed, fixed 2026-12-25: reads leave out what a picture of the page covers, and say what was left out (U5-2) |
| SEC-AI-233 | `moqui-host/src/presenter/services.rs` | Requests to a call's presenter went on after the person had lost the right to direct it, or was out of the call | Low | confirmed, fixed 2026-12-25: asked again when a request starts and at each command, and all end with the right (U5-3) |
| SEC-AI-234 | `moqui-host/src/presenter/link.rs` | Another program of the machine could answer in place of the server's browser worker | Low | confirmed, fixed 2026-12-25: the worker the server starts shows that it is the one before it gets a token (U5-4) |
| SEC-AI-235 | `moqui-llm/src/assist/canvas.rs`; `WebrootAssist.js` | The question before a canvas's change did not mark characters that draw nothing or turn the text around | Low | confirmed, fixed 2026-12-25: marked as in every approval (Zb-2) |
| SEC-AI-236 | `moqui-llm/src/retention.rs`, `memory.rs` | A deleted conversation left lessons and memories that were made from it | Low | confirmed, fixed 2026-12-25: they go with it (G9-5) |
| SEC-AI-237 | `moqui-llm/src/local/engine.rs`, `speech.rs` | The error of a built-in model could show a path of the server or a script's stack | Low | confirmed, fixed 2026-12-25: the caller gets a plain sentence, and the Built-in page the rest (U2-4) |
| SEC-AI-238 | `moqui-llm/src/speech.rs`; mr-boss `ironstone/commons/FileTranscripts.js` | A person from outside could have a recording transcribed, which nothing else of the models gives them | Low | confirmed, fixed 2026-12-25: refused; staff may have a note transcribed that such a person sent (U2-3) |
| SEC-AI-239 | `moqui-ml-helper/src/sandbox.rs` | On an older Linux kernel only a part of the model helper was held to its files, and nothing said so | Low | confirmed, fixed 2026-12-25: it is held before it starts a thread, and the Built-in page says what holds it (U2-1) |
| SEC-AI-240 | `moqui-ml/src/js/template.rs`, `src/grammar` | A model's chat template or a tool's schema could take the model helper's memory, or end it | Low | confirmed, fixed 2026-12-25: both have limits, and a text that is too long is compacted as any other (U1-3) |
| SEC-AI-241 | `moqui-code/src/command/thread.rs` | A thread of Agent Code could be given the number that another user's conversation takes next | Low | confirmed, fixed 2026-12-25: an id of a client's own never has the form of the server's numbers (G1-3) |
| SEC-AI-242 | `moqui-code/src/effect.rs` | Agent Code kept effects that nothing carries out, with no limit | Low | confirmed, fixed 2026-12-25: one is taken only when something carries it out, and a failed one goes after 30 days (G1-4) |
| SEC-AI-243 | `moqui-llm/src/tools/delegate.rs`, `tools/lazy.rs`; `moqui-tui/src/assist/` | An approval's card could show less than what was approved | Medium | confirmed, fixed 2026-12-30: each value is whole on the card, and an argument whose value is hidden is named (F-939e52df24) |
| SEC-BAP-201 | `mr-mantle` `order/OrderServices.xml`, `OrderNotes.js` | An approved order's lines, customer or supplier could change while the order stayed approved | High | confirmed, fixed 2026-12-23: a change waits for the approval of its revision (T2-3, T2b-1) |
| SEC-BAP-202 | `mr-mantle` `work/Production.js`, `ProductionSubcontracts.js` | A work order could name another organization's order as its demand, and then showed it | High | confirmed, fixed 2026-12-23: a run's demand belongs to the run's organization, and the page asks the same (T3c-1, B2c-1) |
| SEC-BAP-203 | `mr-mantle` `marketing/MarketingAutomations.js`; `moqui-llm/src/run/` | Work done in another user's name could leave the caller's own session, or an agent's step, with that user's rights | High | confirmed, fixed 2026-12-23: it runs in a scope of that user's own, and what was there before comes back whatever happens (T4b-1, G8a-2) |
| SEC-BAP-204 | `mr-mantle` `order/OrderServices.xml`, `SalesApprovals.js` | The sales approval rules did not see every entered price | Medium | confirmed, fixed 2026-12-23: every entered price is seen, and every line is judged (M2-7, T2b-2) |
| SEC-BAP-205 | `mr-mantle` `order/ReturnPolicies.js` | Who changed a return's lines could approve its exception | Medium | confirmed, fixed 2026-12-23: they are its contributor, so another decides (T2b-6, B2d-4) |
| SEC-BAP-206 | `mr-mantle` `order/Awards.js`, `OrderBatch.js` | The approval of a supplier award was not asked on every way a quote becomes an order, and judged each award alone | Medium | confirmed, fixed 2026-12-23: a supplier's quote is placed by its award, and the awards of a request count together (T2b-8, T2b-9) |
| SEC-BAP-207 | `mr-mantle` `product/StoreSubscriptions.js` | A store could sell access to another organization's paid forum or articles | Medium | confirmed, fixed 2026-12-23: only to what a site of the user's own organization serves (T2c-2) |
| SEC-BAP-208 | `mr-mantle` `marketing/MarketingForms.js` | A form's report showed who answered to a reader who may not see that | Medium | confirmed, fixed 2026-12-23: typed answers are for `MARKETING_AUDIENCE_VIEW`; others see choices and scores (T4b-2) |
| SEC-BAP-209 | `mr-boss` `projects/ProjectRequestServices.xml` | Triage in Projects reached requests that belong to other apps | Medium | confirmed, fixed 2026-12-23: it goes by the request's type, as the triage list does (B2b-2) |
| SEC-BAP-210 | `mr-mantle` `order/StoreOperations.js` | A store's workers saw the cases of a restricted queue | Medium | confirmed, fixed 2026-12-23: those cases are for the queue's team (B2d-2) |
| SEC-BAP-211 | `mr-boss` `customerservice/Customers.js` | Customer Service showed a customer's tax registration numbers whole to every agent | Low | confirmed, fixed 2026-12-23: its last four characters show (R1c-6) |
| SEC-BAP-212 | `mr-boss` `shared/RecordFilesServices.xml`; `mr-mantle` `order/OrderFiles.js` | An order's issued documents were kept like any other file, so a person could replace one | Low | confirmed, fixed 2026-12-23: the files that Mantle's services issue are not added, replaced or removed by a person, and one that is not as it was stored is left out (N19-1) |
| SEC-BAP-213 | `mr-mantle` `request/Channels.js` | A support channel's route could name the forum of another organization's site | Low | confirmed, fixed 2026-12-24: a new route takes a site of the queue's own organization; one that names another keeps it (B2d-7) |
| SEC-BAP-214 | `mr-mantle` `request/RequestScope.js`; `mr-boss`, `mr-marble` request lists | The cases of a restricted support queue could be found by the organization's other users once the queue had ended | Medium | confirmed, fixed 2026-12-24: a case left in a restricted queue that has ended is its assignee's alone wherever requests are found; those of an open queue are worked by the organization's case managers |
| SEC-BAP-215 | `mr-mantle` `request/CaseNotes.js`, `record/RecordNotes.js`, `data/InventoryAndWorkDocuments.xml` | A case's internal note could be read or searched from a task, an order or a facility that it was also filed on, and until the next change of a request that had just become a case | Low | confirmed, fixed 2026-12-24: the notes and the search document of each such record leave it out, and the request is indexed again when it becomes a case. An existing search index is built again (Upgrading) |
| SEC-BAP-216 | `mr-boss` `comms/InboxServices.xml` `unlink#ThreadRecord` | The Inbox took a colleague's message off a record for anyone who could see the record | Low | confirmed, fixed 2026-12-24: it asks for the sender or the right to change the record, as Chatter does (T4-13) |
| SEC-BAP-217 | `mr-mantle` `product/StoreAdmin.js` | A store could be bound to any open wiki space, whose pages the store then writes | Low | confirmed, fixed 2026-12-24: who binds the space administers it (B2d-5) |
| SEC-BAP-218 | `mr-mantle` `order/OrderServices.xml` `add#OrderPartParty` | An order's editor could add or take away the roles that decide who sees and approves it | Low | confirmed, fixed 2026-12-24: the representative and team roles of a sale ask for the sales team's rights and follow the quote's own rules (T2b-4) |
| SEC-BAP-219 | `mr-mantle` `order/SalesApprovals.js`, `OrderServices.xml` | A product could go on a sale at no price with nobody asked | Low | confirmed, fixed 2026-12-24: an order rule covers the line or a sales approver enters it; a line with no price is asked about when the order is placed or approved (T2b-3) |
| SEC-BAP-220 | `mr-mantle` `order/ReturnPolicies.js` | A return of several orders was judged by the policy dates of one of them | Low | confirmed, fixed 2026-12-24: each line is judged by its own order (T2b-5) |
| SEC-BAP-221 | `mr-mantle` `order/OrderServices.xml` `update#OrderHeader` | An order's editor could change who entered it, which the approval rules read | Low | confirmed, fixed 2026-12-24: a person's call takes only the fields that an editor may change (T2-4) |
| SEC-BAP-222 | `mr-mantle` `order/ReturnServices.xml` `create#ReturnFromOrder` | A return could name another organization's warehouse | Low | confirmed, fixed 2026-12-24: the warehouse is one of the seller's, as on the return's own page (T2b-7) |
| SEC-BAP-223 | `mr-mantle` `work/ProductionQuantities.js` | A loss with a free reason, or in several parts, passed the limit above which a supervisor approves | Low | confirmed, fixed 2026-12-24: a free reason has the organization's limit, and the losses of a line count together (T3c-5) |
| SEC-BAP-224 | `mr-mantle` `request/Warranty.js` `linkWork`, `updateWork` | A repair could be placed at another organization's facility, and go on after its claim was refused | Low | confirmed, fixed 2026-12-24: the facility is the organization's, and starting or finishing asks the claim's present decision (T3c-7) |
| SEC-BAP-225 | `mr-mantle` `work/ProductionQuantities.js` `store#ProductionOutput` | An output line named a product of another organization by its id | Low | confirmed, fixed 2026-12-24: it takes the products that the user may see (T3c-8) |
| SEC-BAP-226 | `mr-mantle` `request/Warranty.js` | The date that a warranty claim is judged by could be changed with the request | Low | confirmed, fixed 2026-12-24: it changes with a reason, never to the future, and the claim is decided again (T3c-9) |
| SEC-BAP-227 | `mr-mantle` `work/WorkAccess.js` `requireRunCreate` | By REST a production run could be put under another organization's work | Low | confirmed, fixed 2026-12-24: the work above it is asked as the run itself is (W1-2b) |
| SEC-BAP-228 | `mr-mantle` `order/ReturnHeaders.js` | A charge that is on two returns could be credited in full on each | Low | confirmed, fixed 2026-12-24: a return takes no more than was billed, less what other returns take (R-1h-3) |
| SEC-BAP-229 | `mr-mantle` `request/Knowledge.js`, `Channels.js`; `mr-boss` feedback and clock reports | Text and times of a restricted queue's case reached people outside its team by an article draft, a template, a feedback list and a report | Low | confirmed, fixed 2026-12-24: each asks the queue's rule (T3b-15) |
| SEC-BAP-230 | `mr-mantle` `forum/ForumIntegration.js` | A forum topic could be made a case in another organization's queue | Low | confirmed, fixed 2026-12-24: it takes a queue of the site's organization, or of one the moderator works for (T5-5) |
| SEC-BAP-231 | `mr-mantle` `marketing/MarketingAutomations.js` | Enrolling and simulating told whether a person of another organization may be mailed | Low | confirmed, fixed 2026-12-24: both take the organization's own audience (T4b-4) |
| SEC-BAP-232 | `mr-mantle` `party/PurchaseAgreements.js` | An agreement named a party or product of another organization by its id | Low | confirmed, fixed 2026-12-24: signers, products and risk owners are those that its editor may choose (T4b-7) |
| SEC-BAP-233 | `mr-mantle` `public/ThemeAuthoring.js` `importTheme` | A theme designer's import could write source that needs the theme developer's right | Low | confirmed, fixed 2026-12-24: a package with source of its own asks that right; a release's export does not (B2d-3) |
| SEC-BAP-234 | `mr-mantle` `product/Labels.js`, `facility/Printing.js`; framework `admin/ConfigurationConnections.js` | Labels could be printed on another organization's printer | Low | confirmed, fixed 2026-12-24: a printer may belong to one organization, and lists, prints and its connection ask whose it is (T2c-3) |
| SEC-BAP-235 | `mr-mantle` `party/PurchaseAgreements.js` | The text and signers of an approved agreement could change with no new approval | Low | confirmed, fixed 2026-12-24: a change ends the approval, and both texts are on the audit log (T4b-3) |
| SEC-BAP-236 | `mr-mantle` `marketing/MarketingDispatch.js`, `MarketingAutomations.js`; suppliers and agreements | Who wrote a part of a record could approve or release it when another had saved it last | Low | confirmed, fixed 2026-12-24: everyone who wrote it since its last approval is an author (T4b-5) |
| SEC-BAP-237 | `mr-mantle` `party/PurchaseAgreements.js` | An agreement with an item that has no limit was approved as one of no value | Low | confirmed, fixed 2026-12-24: it takes the steps of the highest band (T4b-6) |
| SEC-BAP-238 | `mr-mantle` `order/DropShip.js` `storeFacility`, `facility/FacilityServices.xml` | A buyer of one organization could change the integration of a drop-ship facility that others use | Medium | confirmed, fixed 2026-12-30: it is refused while an organization outside the user's own has orders there, and names none (decision 24; F-b355a52450) |
| SEC-BAP-239 | `mr-mantle` `order/OrderFiles.js`; `mr-boss` `shared/RecordFilesServices.xml`; `mr-marble` `template/basic/RecordContent.js` | A supplier's priced quote could be opened among an order's files without the right to see prices | Medium | confirmed, fixed 2026-12-30: it is withheld as the issued purchase order is, by one rule for the panel, the drive, the timeline and Marble (X-746cb002c0) |
| SEC-BAP-240 | `mr-mantle` `shipment/StockPosting.js` `scope`, `work/Production*.js`, `work/WorkAccess.js`, `work/BusinessTime.js`, `request/WorkRequirements.js`; `mr-marble` `template/work/RunScope.js` | Production took the user's organizations from the Warehouse area, so an administrator of Warehouse with a production permission reached every organization's runs | Medium | confirmed, fixed 2026-12-30: production asks the Manufacturing area and maintenance its own, and the rule for the stock that work takes is at `scope` (F-778ba0697f, F-73188194ac, F-61bcfd7d2b, X-a2e17e6bc2, X-df3b7eb463, F-7886aa9ca5, F-35d44ae8d0) |
| SEC-BAP-265 | `mr-mantle` `order/DropShip.js` | Drop-shipping took the buyer's organizations from the Warehouse area, so an administrator of Warehouse who buys for one organization reached every organization's lines | Medium | confirmed, fixed 2026-12-30: it asks the Purchasing area (found by the review of SEC-BAP-238) |
| SEC-BOS-201 | `mr-mantle` `work/TimesheetServices.xml`, `TimeServices.xml` | A project's manager got the whole week of any person they put on the project | High | confirmed, fixed 2026-12-23: they approve the week of a person who works for the project's organization, for their own, or for none; of others they have the project's own entries, and who may be put on a project has a rule (T3-1) |
| SEC-BOS-202 | `mr-boss` `commons/ContactServices.xml` `get#ContactRecord` | The contact record showed employees' private contact and personal data to BOSS users outside People | High | confirmed, fixed 2026-12-23: these fields follow People's own rule, on the pages, in exports and for a stored id (R3-1) |
| SEC-BOS-203 | `mr-mantle` `account/InvoiceServices.xml` | Who changed a bill's lines through the older pages was not known to its approval, and could approve it | Medium | confirmed, fixed 2026-12-23: who edits a draft is its contributor on every way, so another person approves it (T1-4) |
| SEC-BOS-204 | `mr-mantle` `account/InvoiceWorkflow.js` | The rule on who approves a customer's credit did not hold for every credit | Medium | confirmed, fixed 2026-12-23: it holds for each, and a credit of no invoice asks `INVOICE_APPROVE` (T1-5) |
| SEC-BOS-205 | `mr-mantle` `account/GatewayConnections.js` `store#PaymentGatewayOrganization` | An organization's administrator of connections could take over a gateway that is another organization's | Medium | confirmed, fixed 2026-12-23: a gateway is permitted to an organization only by who may change that gateway (T1b-1) |
| SEC-BOS-206 | `mr-mantle` `ledger/SetupServices.xml` `store#SettlementTerm` | One organization's accounting administrator changed payment terms that every organization uses | Medium | confirmed, fixed 2026-12-23: a term another organization uses is changed by who administers all of them (T1b-2, B1-3, R1b-6) |
| SEC-BOS-207 | `mr-mantle` `account/BankFiles.js` | A payroll run's bank file could be read from the bank account's page without `PAYROLL_VIEW` | Medium | confirmed, fixed 2026-12-23: a file that pays payroll is listed, read and sent by payroll's readers only (B1-1) |
| SEC-BOS-208 | `mr-mantle` `request/WorkRequirements.js` | A project's client contact could read its requirements, and the names of work not shared with them | Medium | confirmed, fixed 2026-12-23: a project's requirements are for its staff, and work the reader may not open is only counted (B1-2) |
| SEC-BOS-209 | `mr-boss` `projects/ProjectServices.xml`, `purchasing/Settings.js` | The settings of Projects and Purchasing changed vocabulary and queues that other apps use | Medium | confirmed, fixed 2026-12-23: each changes its own flows and categories (B1-5, B1-4) |
| SEC-BOS-210 | `mr-boss` `Admin/Users/UserDetail.xml` `loginAs` | Login as did not ask whether the person also works for another organization | Medium | confirmed, fixed 2026-12-23: only an administrator of all the organizations that the person works for, by the owner's decision (B1-6) |
| SEC-BOS-211 | `mr-boss` `Admin/Users/UserDetail.xml`, `Admin/Access/GroupDetail.xml` | The groups of a person who works for two organizations were changed by the access administrator of either | Medium | confirmed, fixed 2026-12-23: only an administrator of all of that person's organizations changes them, in BOSS and in Marble, by the owner's decision (B1b-7) |
| SEC-BOS-212 | `mr-mantle` `humanres/`, `request/PeopleCases.js` | A past tie to an employer (a panel, a decision, a case, an old employment) still opened a person's records of today | Medium | confirmed, fixed 2026-12-23: each asks for the tie as it is now; a past employer keeps the employment itself (T3b-3, T3b-7, T3b-9, T3b-13, B1b-1, B1b-9) |
| SEC-BOS-213 | `mr-mantle` `party/Invitations.js`, `Identity.js` | An identity administrator could give an account, or a membership, to a person of another organization | Medium | confirmed, fixed 2026-12-23: it takes `ADMIN_IDENTITY_GLOBAL` where none of the caller's organizations knows the person (T4-12, B1b-8) |
| SEC-BOS-214 | `mr-mantle` `humanres/PeopleApprovalKinds.js`, `Offers.js` | Who set an offer's terms or pay, or planned a position, could approve it | Medium | confirmed, fixed 2026-12-23: who wrote it decides no step of it (B1b-4, R1b-3) |
| SEC-BOS-215 | `mr-mantle` `humanres/PayInputs.js` | A payroll editor could withdraw an approved adjustment of their own pay | Medium | confirmed, fixed 2026-12-23: another payroll editor does (B1b-6, T3b-6) |
| SEC-BOS-216 | `mr-mantle` `request/PurchaseRequests.js` | A purchase request's largest amount could change without its approvers seeing it | Medium | confirmed, fixed 2026-12-23: the amount and the description are part of what is approved, and are kept after it (T3b-14, B1b-3) |
| SEC-BOS-217 | `mr-mantle` `humanres/Recruiting.js` | A change of many applications at once named applicants of another employer | Medium | confirmed, fixed 2026-12-23: only applicants of the caller's own recruiting are named (R1b-4) |
| SEC-BOS-218 | `mr-boss` `projects/BillingServices.xml` `find#RateRows` | Pay rates of other employers' people were shown to a user with both the money and the payroll permission | Medium | confirmed, fixed 2026-12-23: another organization's employee's pay is hidden, whatever the user holds (R1c-2) |
| SEC-BOS-219 | `mr-mantle` `work/TimeServices.xml` `find#TimeEntries` | The totals of a list of time gave an employee's pay rate without `PAYROLL_VIEW` | Medium | confirmed, fixed 2026-12-23: the cost is left out where hidden pay is in it; a whole project's own total stays (B1c-2) |
| SEC-BOS-220 | `mr-boss` `shared/ChatterServices.xml` `get#RecordCard` | The card of an order showed its total to whoever sees that the order exists | Medium | confirmed, fixed 2026-12-23: the total is for who reads the order's amounts, in Commons Search too (R1c-4) |
| SEC-BOS-221 | `mr-mantle` `party/PartyServices/findParty.js`; `mr-boss` `commons/ContactServices.xml` | A person known by a job application alone was listed in Contacts and the look-ups | Medium | confirmed, fixed 2026-12-23: they are left out, but for recruiters and the panel (R3-3) |
| SEC-BOS-222 | `mr-mantle` `work/ProductionShopFloor.js` | Completing an operation could change a time entry after its week was approved | Medium | confirmed, fixed 2026-12-23: an operation's pieces follow the time's own rules (T3c-2) |
| SEC-BOS-223 | `mr-mantle` `work/ResourceServices.xml`; `mr-boss` `projects/ResourceServices.xml` | Staffing candidates and the allocation search answered people of every organization | Medium | confirmed, fixed 2026-12-23: the people the user may put on a project, with a rate of their own organization or of none (T3c-3, R2-4, T3c-6) |
| SEC-BOS-224 | `mr-boss` `Commons/Calendar/EventDetail.xml`, `Shared/WorkItemDetail.xml` | Some detail pages put a value of their address into a script of the page | Medium | confirmed, fixed 2026-12-23: it is encoded for the script it stands in, on the event, request, work item and contact pages (B2-1, B2b-1) |
| SEC-BOS-225 | `mr-boss` `data/BossSetupData08CapabilityRegistry.xml`, `BossSetupPeopleReportData.xml` | An identity operator may give the bundles of payroll, HR, cases and payments, and change the sign-in of who holds them | Medium | confirmed, fixed 2026-12-23: `ADMIN_ACCESS_MANAGE` gives them, and the sign-in of who holds one is no longer an identity operator's (N21-1, N21-3) |
| SEC-BOS-226 | `mr-mantle` `entity/account/`, `humanres/`; framework `UserAccount.partyId` | A change of one's own bank account's numbers, of a rate, and of an account's person was not in the audit log | Low | confirmed, fixed 2026-12-23: all three are audited, the account number encrypted (N19-2) |
| SEC-BOS-227 | `mr-mantle` `account/PaymentRuns.js`; `mr-boss` `data/BossAccountingSetupData.xml` | One person could make, deliver and reconcile a single outgoing payment of any amount | Low | confirmed, fixed 2026-12-23: above an amount the organization sets, another person approves it. No amount is set by default, and who raises or removes the amount holds `ACCOUNTING_SELF_APPROVAL`, also when preferences are copied. Each payment is judged alone, also several to one payee in a day (N21-2) |
| SEC-BOS-228 | `mr-mantle` `ledger/AccountingSetup.js` `clone#Preferences` | A copy of accounting preferences took the self-approval setting along without asking its permission | Low | confirmed, fixed 2026-12-23: it stays off in the copy unless its maker holds `ACCOUNTING_SELF_APPROVAL`, and the preview says so (T1b-4) |
| SEC-BOS-229 | `mr-mantle` `humanres/Employment.js` | A hire from an offer does not ask whether the applicant works for another organization | Low | confirmed, accepted: refusing it would stop ordinary hires (B1b-5) |
| SEC-BOS-230 | `mr-mantle` `work/MaintenanceDispatch.js` | A maintenance team's default project could be another organization's, and its name was shown | Low | confirmed, fixed 2026-12-24: it is a project of the team's organization that the user may see (T3b-12) |
| SEC-BOS-231 | `mr-mantle` `work/ResourceServices.xml` `update#Allocation` | An approver could widen their own allocation after another had approved it | Low | confirmed, fixed 2026-12-24: it is requested again, and another approver decides (T3c-4) |
| SEC-BOS-232 | `mr-boss` `accounting/Collections.js` | The collection choices named a customer's open invoices, and payable schedules, to any Accounting role | Low | confirmed, fixed 2026-12-24: receivables and payables are each for who works with them (B1c-4) |
| SEC-BOS-233 | `mr-boss` `purchasing/Bills.js` | The text of a match exception gave prices that the page withholds | Low | confirmed, fixed 2026-12-24: without the right to amounts only the exception's name shows (R1c-5) |
| SEC-BOS-234 | `mr-boss` `projects/ProjectServices.xml` | A project's manager without the money right saw and changed its client budget, and saw its profit | Low | confirmed, fixed 2026-12-24: decided by the owner, a project's money is for those who manage money, on every page, in REST and in exports (R1-7) |
| SEC-BOS-235 | `mr-mantle` `humanres/Recruiting.js` | A recruiter who entered an email address learned the name of a person of another organization | Low | confirmed, fixed 2026-12-24: the form finds the people the employer knows, and else makes a new applicant (T3b-4) |
| SEC-BOS-236 | `mr-mantle` `humanres/PayrollResults.js` | A payslip told its reader of an adjustment to a line that it leaves out | Low | confirmed, fixed 2026-12-24: it goes with its line (T3b-5) |
| SEC-BOS-237 | `mr-mantle` `humanres/Checklists.js` | Who may open one task of a checklist read the names of the others | Low | confirmed, fixed 2026-12-24: it names the tasks that its reader may open (T3b-10) |
| SEC-BOS-238 | `mr-mantle` `humanres/Lookups.js`, `request/SupportCases.js` | An administrator of one organization changed the lists that all organizations share | Low | confirmed, fixed 2026-12-24: an administrator of all of them does, decided by the owner (T3b-11) |
| SEC-BOS-239 | `mr-mantle` `party/Identity.js` | The access of a person who starts at another organization in some days could be changed by one organization's administrator | Low | confirmed, fixed 2026-12-24: a later start counts, too (R-1m-F2) |
| SEC-BOS-240 | `mr-mantle` `party/Lifecycle.js` `workAddress` | A hire's invitation went to an address that someone else may have entered | Low | confirmed, fixed 2026-12-24: HR confirms the address with the hire (R-1m-F6) |
| SEC-BOS-241 | `mr-mantle` `party/Lifecycle.js` | The end of a fixed term left the person's account open | Low | confirmed, fixed 2026-12-24: HR and the operators are told some days before, and the account closes at the end; one that not everybody may close, and one seen late, waits for an operator (R-8h-a) |
| SEC-BOS-242 | `mr-mantle` `humanres/Employees.js`, `party/DuplicateServices` | HR of a former employer saw a person's present work contact | Low | confirmed, fixed 2026-12-24: it shows to those who work with the person now (W3-4b) |
| SEC-BOS-243 | `mr-mantle` `party/Invitations.js`, `party/Lifecycle.js` | An invitation to a new hire stayed good after the employment ended | Medium | confirmed, fixed 2026-12-24: the end of the employment ends it, and accepting it asks for the employment |
| SEC-BOS-244 | `mr-mantle` `other/Budgets.js` | An editor could raise an approved budget by a revision | Low | confirmed, fixed 2026-12-24: a raise of the approved total waits for another person's approval, amounts within it move freely, decided by the owner (T1b-7) |
| SEC-BOS-245 | `mr-mantle` `request/PurchaseRequests.js` | A buyer could change a submitted purchase request and approve it | Low | confirmed, fixed 2026-12-24: who changes it is one of its authors (B1b-2) |
| SEC-BOS-246 | `mr-mantle` `humanres/Recruiting.js`, offers | A recruiter could handle their own application and offer | Low | confirmed, fixed 2026-12-24: another recruiter does (B1b-10) |
| SEC-BOS-247 | `mr-mantle` `humanres/Organization.js`, `Employment.js` | An HR editor could choose their own manager, who approves for them | Low | confirmed, fixed 2026-12-24: another HR editor does, at a hire too (T3b-8) |
| SEC-BOS-248 | `mr-mantle` `work/RateAccess.js`; `mr-boss` `BillingServices.xml` | A payroll editor could end their own pay rate and set that of their own time | Low | confirmed, fixed 2026-12-24: another payroll editor does (T3b-2) |
| SEC-BOS-249 | `mr-mantle` `ledger/AccountingSetup.js` | A posting default took an account of another organization | Low | confirmed, fixed 2026-12-24: it takes one of the organization's chain or of the standard chart (T1b-3) |
| SEC-BOS-250 | `mr-mantle` `ledger/Currencies.js` | A rate from a pasted file stood as the provider's own | Low | confirmed, fixed 2026-12-24: it names who pasted it, and the provider's own replaces it until one is accepted (T1b-5) |
| SEC-BOS-251 | `mr-mantle` `account/RecurringInvoices.js` | A recurring schedule could be turned to the other side with that side's permission alone | Low | confirmed, fixed 2026-12-24: a schedule keeps its side and its party (R1b-5) |
| SEC-BOS-252 | `mr-mantle` `account/PaymentRuns.js` | An approved payment run could pay into an account that was changed or ended after the approval | Low | confirmed, fixed 2026-12-24: it is proposed again, the bank file takes only the accounts approved, and the run names the suppliers whose account changed (W2-2) |
| SEC-BOS-253 | `mr-boss` `accounting/Tax.js` | The tax statement page opened a wage statement of the same organization by its id for finance staff with no payroll right | Low | confirmed, fixed 2026-12-24: it opens sales tax and 1099 statements only, as its list; found in the work on the open points |
| SEC-BOS-254 | `mr-mantle` `account/PaymentMethodServices.xml` `produce#PaymentMethodFileSystemMessage` | A bank file that was cancelled could still be sent | Medium | confirmed, fixed 2026-12-30: it is refused, a send and a cancel wait for each other, and a cancel finds every message of the file (X-9f1c4aec5e) |
| SEC-BOS-255 | `mr-mantle` `data/20-install/CustomersAndOrders.xml`, `humanres/PayrollServices.xml`; `mr-l10n` | A payroll line for another payee gave the employee's identification number as plain text | Medium | confirmed, fixed 2026-12-30: it says the name and the payee's reference (decision 23; F-549b694177) |
| SEC-CLI-201 | webroot `js/WebrootChat.js` `plainText` | A message's HTML is read in an element of the page, which loads its images and runs their handlers | Low | fixed |
| SEC-CLI-202 | `moqui-host/src/vault_cmd/` | `moqui vault` prints names from the server and other members with their control characters | Low | reported, fixed 2026-12-23: control characters and direction overrides are shown escaped (F15-5) |
| SEC-CLI-203 | webroot `js/WebrootVue.qvt.js` | HTML in a text shown as markdown kept enough of its own styling to cover other parts of the page, and the editor's preview was less strict | Medium | confirmed, fixed 2026-12-23: only the renderer's own classes stay, and the preview goes by the same rule (G6a-1, G6a-3) |
| SEC-CLI-204 | `moqui-desktop/src/browser/fill.rs` | The desktop app checked a field and then typed into whatever had the focus | Medium | confirmed, fixed 2026-12-23: the script that finds the field fills it. To be checked by a person in the real app (U6-1, X2-3) |
| SEC-CLI-205 | `moqui-client-tauri/src/vault.rs` | The apps did not tell well enough which page is the vault's own | Medium | confirmed, fixed 2026-12-23: only the window's main page counts, by a mark that no page can set. To be checked by a person on a phone (U8-1) |
| SEC-CLI-206 | `moqui-mobile` `MoquiAutofillService.kt`; `moqui-mobile/src/autofill.rs` | The phone's autofill took one site for the whole screen | Medium | confirmed, fixed 2026-12-23: it fills and saves the fields of one site, that of the field in focus. To be checked by a person on a phone (U8-2, X3-1) |
| SEC-CLI-207 | `tauri-plugin-sim-dialer`: `SimCallActivity.kt`, `SimInCallService.kt` | A press of Answer for one carrier call could answer a later one | Low | confirmed, fixed 2026-12-24: Answer, Decline and Reply name their call and act once. To be checked by a person on a phone (U7-1) |
| SEC-CLI-208 | `webroot/js/WebrootVue.qvt.js` | Reading a Markdown text loaded the images it named from other hosts | Low | confirmed, fixed 2026-12-25: they are links, and a diagram draws none and names nothing outside itself in its CSS (G6a-2) |
| SEC-CLI-209 | `webroot/js/moqui-html.js`; `moqui-core/src/notify/message.rs` | A notification's link could have any scheme in the `/apps` client | Low | confirmed, fixed 2026-12-25: both clients follow app paths, http, https, mailto and tel alone, and the server sends no other (G6a-5) |
| SEC-CLI-210 | `moqui-desktop/src/browser/fill.rs`; `moqui-vault/src/passkey.rs` | The vault went by a frame's address alone, also when the document in it was not of that site | Low | confirmed, fixed 2026-12-25: a frame is filled only when its document is of the site (U6-2) |
| SEC-CLI-211 | `moqui-desktop/src/browser/` | A web page could open the computer's mail and call programs by itself, as often as it liked | Low | confirmed, fixed 2026-12-25: the person says so in the strip (U6-3, X2-5) |
| SEC-CLI-212 | `moqui-desktop/src/browser/passkey.rs` | A page's passkey requests, titles and questions to the app had no limit | Low | confirmed, fixed 2026-12-25: each has one (U6-4, X2-4) |
| SEC-CLI-213 | `moqui-desktop/src/browser/guard.rs` | A web tab reached ports that the app's own node listens on | Low | confirmed, fixed 2026-12-25: it reaches none of the node's TCP ports; a name that resolves to this computer, and what other programs listen on, stay the site's own matter (U6-5) |
| SEC-CLI-214 | `moqui-desktop/src/browser/fill.rs` | The vault filled fields a person does not see, and did not list them | Low | confirmed, fixed 2026-12-25: only fields that show, and the picker lists them (U6-6, X2-7) |
| SEC-CLI-215 | our patch of the CEF binding | A page's request header with other than plain ASCII ended the desktop app | Low | confirmed, fixed 2026-12-25: it goes on as its bytes, and an address that is too long gets a 414 (U6-7) |
| SEC-CLI-216 | `moqui-desktop/src/tools/viewer.rs` | A password copied from the vault stayed in clipboard histories | Low | confirmed, fixed 2026-12-25: it is marked for them to leave out (X3-4) |
| SEC-CLI-217 | `moqui-desktop/src/updates.rs` | An update of a .deb or .rpm install lay in a folder of the user's between its check and its installation | Low | confirmed, fixed 2026-12-25: such an install opens the release page; the AppImage and macOS update in place (X3-2) |
| SEC-CLI-218 | `tauri-plugin-sim-dialer`, Android | A SIM call showed the name the network gave as if it were a contact's | Low | confirmed, fixed 2026-12-25: the contact's name, or the number with the network's name marked as such (U7-2) |
| SEC-CLI-219 | `moqui-mobile`, Android `ScreenShare.kt` | A consent given after a screen share had ended started the capture | Low | confirmed, fixed 2026-12-25: it starts nothing (U7-3) |
| SEC-CLI-220 | `moqui-mobile`, Android `LocationShare.kt` | A phone's location share went on past the end the person had agreed to when the server gave a later one | Low | confirmed, fixed 2026-12-25: the person is asked, and it stops or pauses at the agreed end (U7-4) |
| SEC-CLI-221 | `moqui-mobile/src/autofill.rs` | The phone's vault could take a page in a browser it does not know for the form of an app | Low | confirmed, fixed 2026-12-25: an app that shows a web page gets none of the app's sign-ins (U8-3) |
| SEC-CLI-222 | `moqui-mobile/src/commands.rs` | A sign-in to a web site for the server did not say which server gets the session, and left the site's cookies in the app | Low | confirmed, fixed 2026-12-25: it says so, and leaves none (U8-4) |
| SEC-CLI-223 | `moqui-mobile`, Android autofill | The phone's picker did not say that a page is not secure | Low | confirmed, fixed 2026-12-25: it does, as the desktop's (U8-5) |
| SEC-CLI-224 | `moqui-mobile`, Android `MeshRadio.kt` | The guide took a radio paired in Android for one whose link is authenticated | Low | confirmed, fixed 2026-12-25: the guide says what a pairing tells; the radio's own key is not compared (X2-8) |
| SEC-CLI-225 | our patch of wry, Android | A file another app gave to a page's file field was read with the app's own rights | Low | confirmed, fixed 2026-12-25: it is taken by the rules of a shared one (X3-3) |
| SEC-CLI-226 | `moqui-client/src/carddav/plan.rs` | Contacts deleted on the phone, by any app, were deleted on the server however many they were | Low | confirmed, fixed 2026-12-25: many at once, or over a day, only after the person says so (X3-6) |
| SEC-CLI-227 | `moqui-mobile`, Android manifest | Another app could put a screen of its own into the app's task | Low | confirmed, fixed 2026-12-25: no activity has an affinity but those with a task of their own (X3-7) |
| SEC-CLI-228 | `moqui-mobile`, Android `CallRules.kt` | A push of a call that came late rang as a new one | Low | confirmed, fixed 2026-12-25: it shows as a missed call, and a ring ends after five minutes (Za-1) |
| SEC-CLI-229 | `moqui-client/src/lan.rs` | An app took every key it had learned for a server on the local network, with no end | Low | confirmed, fixed 2026-12-25: it keeps those the server names now, for thirty days (N15-1) |
| SEC-CLU-201 | `moqui-host/src/guard.rs` `is_shed_exempt_path` | Load shedding exempts every `/cluster/` path on the public listener, so an anonymous caller is never shed there | Low | fixed: the cluster has a listener of its own, and the path is no longer exempt |
| SEC-CLU-202 | `moqui-host/src/lan/mod.rs` | Any TLS client can ask for the link key's certificate, which names the product | Info | reported, closed 2026-12-25: documented, with the setting to turn it off (F10-7) |
| SEC-CLU-203 | `moqui-host/src/manage_link/accept.rs`, `edge_link/accept.rs` | A pairing or check connection may send messages of the link's full size (4 and 16 MiB), decoded before the call is refused. The manager's is on the default HTTPS port. Round 1 rated this class Low (SEC-TLS-17, SEC-AI-88); Medium here, as it needs no credential | Medium | confirmed in code, fixed 2026-12-22: 64 KiB a message until the caller is known (F15-1) |
| SEC-CLU-204 | `moqui-host/src/manage_link/accept.rs` `serve_up` | The manager link has no limit on refused up connections | Low | reported, fixed 2026-12-23: a source refused often is refused before the look-up, unless its key is one pinned here, as on the edge link (F15-2, S5 E044-1) |
| SEC-CLU-205 | `moqui-host/src/manage_link/accept.rs` `pair_allowed` | The manager's Pair limit counts exact addresses in a table with no bound | Low | reported, fixed 2026-12-23: counted by network in the bounded table the edge link uses (F15-3, S5 E044-1) |
| SEC-CLU-206 | `moqui-host/src/manage_link/accept.rs` `admit_address` | The manager forgets each instance's last address when it restarts, and another cluster member never knows it | Low | confirmed, fixed 2026-12-23: the address, the link's state and an operator's confirmation are on the instance's row (F15-4, R2-1; Info until R2) |
| SEC-CLU-207 | `moqui-host/src/ssh/server.rs`, `moqui-core/src/user/setup.rs` `initial_admin_local` | Over an edge node's SSH tunnel, first-administrator setup takes a loopback address the edge node names as this machine, and asks no setup secret. Needs SSH open through the tunnel and no account yet. The reader rated it Low; Medium here for what it gives | Medium | confirmed, fixed 2026-12-22: a client through an edge node gives the setup secret (S5 E029-2) |
| SEC-CLU-208 | `moqui-host/src/edge_link/tunnel.rs` | An edge node's tunnel ports have no share for each source | Low | reported, fixed 2026-12-23: a source has at most a quarter of a tunnel port's connections (S5 E042-1) |
| SEC-CLU-209 | `moqui-host/src/edge_link/accept.rs`, `hosts.rs` | A refused pairing attempt reloads the edge node's host table | Low | reported, fixed 2026-12-23: only a pairing that was made loads the table again (S5 E043-1) |
| SEC-CLU-210 | `moqui-host/src/edge_link/accept.rs` | The edge link's Probe answers anyone | Info | reported, closed 2026-12-25: by design and documented, pairing reads the role from the answer (S5 E043-3) |
| SEC-CLU-211 | `moqui-instance/src/shares.rs` | An instance whose own server was taken over while unsealed can deposit seal bundles and share sets without limit | Info | reported, fixed 2026-12-25: both have a limit for each instance and day (R1-4) |
| SEC-CLU-212 | `moqui-host/src/notws/rtc.rs` | A paired node could name what this server runs for one of its calls | High | confirmed, fixed 2026-12-23: only the services the conf lists run, and for a paired node's call only a delegated one on that node (N8-1) |
| SEC-CLU-213 | `moqui-instance/src/plan.rs`, `rotate/` | What is approved when logins are given to an instance's containers does not name every place they go to | Medium | confirmed, fixed 2026-12-23: the lease names the image and the Docker host of each container (K2a-3) |
| SEC-CLU-214 | `moqui-host/src/manage_link/` | Revoking an instance's link closes it only on the cluster member that ran it | Medium | confirmed, fixed 2026-12-23: a link whose key is no longer pinned ends on every member (K2a-4, P3c-6) |
| SEC-CLU-215 | `moqui-host/src/guard.rs`, `http/serve.rs` | Load shedding leaves out anonymous requests on the monitoring receiver's paths | Low | confirmed, fixed 2026-12-23: only what the receiver serves to a known sender is left out (N11a-1) |
| SEC-CLU-216 | `moqui-host/src/edge_link/tunnel.rs` | On a server that is its own edge node, its XMPP ports pass a client to a paired node without that node's bans | Low | confirmed, fixed 2026-12-23: web protection and the node's bans are asked, as at a tunnel port (N11a-2) |
| SEC-CLU-217 | `moqui-instance/src/environments.rs`, `services.rs` | One instance administrator could loosen the rules that ask for a second one | Low | confirmed, fixed 2026-12-25: such a change waits for another member of the approver group; `ADMIN` names another group when nobody in it can act (K2a-1, K2a-2) |
| SEC-CLU-218 | `moqui-instance/src/actions.rs` | A rollback of an instance asked for as an action ran without the second member that a deploy waits for | Low | confirmed, fixed 2026-12-25: both ways wait (K2a-7, K2a-10) |
| SEC-CLU-219 | `moqui-instance/src/transit.rs`, `actions.rs` | An approval could be used for another ask than the one shown | Low | confirmed, fixed 2026-12-25: it is for what was shown, and is refused when that has changed (K2a-9) |
| SEC-CLU-220 | `moqui-instance/src/lifecycle.rs`, `removal.rs` | A removed instance kept its link key and its database user | Low | confirmed, fixed 2026-12-25: its keys are forgotten and the user is locked; a removal that failed half way can be finished (K2a-5) |
| SEC-CLU-221 | `moqui-instance/src/database.rs` | The database clients of the manager did not check the server's certificate | Low | confirmed, fixed 2026-12-25: they check it against the one the manager made, before a value is staged (K2a-6) |
| SEC-CLU-222 | `moqui-host/src/manage_link/accept.rs`; `moqui-instance/src/transit.rs` | An accepted instance's link had no limit on calls, streams or bytes | Low | confirmed, fixed 2026-12-25: it has, and an unseal from a new address always leaves its row (K2a-8) |
| SEC-CLU-223 | `moqui-instance/src/services.rs` | Two environments with names alike shared one container network | Low | confirmed, fixed 2026-12-25: the name tells them apart, and a network of another environment is refused (K2a-11) |
| SEC-COM-201 | basic-comms `ChatJoin.xml`, `CallGuest.xml` | Joining by an invitation link, and a call guest's transitions, run on a plain GET | Info | reported, closed 2026-12-25: the pages ask first now (F3-4) |
| SEC-COM-202 | framework `ChatServices.xml` `remove#Member`; `chat/XmppFederation.js` | Someone of another server taken out of a room keeps getting its messages, and may join again. Needs federation, off by default | Medium | confirmed in code, fixed 2026-12-22: taken out, they are an occupant no more, and come back only by a moderator's invitation (F11-1, S4-2) |
| SEC-COM-203 | `moqui-llm/src/chat.rs` `external_members` | Someone of another server who joined a room and has not written is not counted as an outside member, so agents act there and their answers go out. Needs federation | Medium | confirmed in code, fixed 2026-12-22: an outside member from joining on (F11-2, S4-2) |
| SEC-COM-204 | framework `ChatBridgeServices.xml` `process#InboundItem` | Files a remote sender names are fetched one after another on a request worker, in the message's transaction. Needs federation | Medium | confirmed in code, fixed 2026-12-22: fetched outside the transaction on threads of their own, with a limit on time and bytes (F11-3, S4-5) |
| SEC-COM-205 | framework `chat/XmppFederation.js` `messageAllowed`, `presenceIn` | A stranger's contact request makes the roster row that "contacts only", the default, then accepts. Needs federation | Medium | confirmed in code, fixed 2026-12-22: a request is no contact until the user answers it (F12-1, F11-4, S4-3) |
| SEC-COM-206 | `moqui-xmpp/src/s2s/stream.rs` | An answer to a dialback request that was never made is kept, with no cap. Needs federation | Medium | confirmed in code, fixed 2026-12-22: an answer counts only for a request the stream made and waits for (F12-2) |
| SEC-COM-207 | `moqui-xmpp/src/s2s/pool.rs` | One stranger's domains can use up the outbound streams of all. Needs federation | Medium | confirmed in code, fixed 2026-12-22: shares for the domains of one parent and for streams that only verify (F12-3, S4-4) |
| SEC-COM-208 | `moqui-xmpp/src/s2s/limits.rs`; `moqui-host/src/xmpp/edge_s2s.rs` | The stanza rate is for each exact domain, with no total, and feeds the shared request pool or an unbounded channel. Needs federation | Medium | confirmed in code, fixed 2026-12-22: rates for a parent domain, a source and all together, and bounded work and queue (F12-4) |
| SEC-COM-209 | `moqui-xmpp/src/s2s/limits.rs` `block`; `chat/XmppFederation.js` | An administrator's block of a domain does not reach the streams, calls or rooms | Low | reported, fixed 2026-12-23: a block reaches streams both ways, calls and rooms, on every node within seconds and at the edge node, subdomains with it, with a screen for the list (F12-5, S4-2) |
| SEC-COM-210 | `chat/XmppFederation.js` | Another server can fill a user's roster and a room's occupant list | Low | reported, fixed 2026-12-23: at most 50 requests and 500 room members from one server, 1,000 outside people in a room, and ten apps of one person (F12-6, S4-10) |
| SEC-COM-211 | `chat/XmppFederation.js`; `ChatBridgeServices.xml` `note#DeliveryReceipt` | A delivery receipt is not tied to the person the message went to | Low | reported, fixed 2026-12-23: a receipt counts only in the conversation the message went to (F12-7, F11-5, S4-7) |
| SEC-COM-212 | `moqui-host/src/xmpp/edge_s2s.rs` | An edge node tells a stranger which usernames exist | Low | reported, fixed 2026-12-23: a stanza to an unknown username is dropped with no answer, as the node does (F12-8) |
| SEC-COM-213 | `chat/XmppFederation.js` `roomPresence` | Someone of another server can take a room name that looks like a member's | Low | reported, fixed 2026-12-23: names are compared without case, width, spaces and invisible characters. Look-alike letters of two alphabets are not compared: the server shown with an outside person's name tells them apart (F12-9, F11-6, S4-9) |
| SEC-COM-214 | `moqui-xmpp/src/session/auth.rs` | Sign-ins started and never finished are not counted | Low | reported, fixed 2026-12-23: counted at a tenth of a failure (F12-10) |
| SEC-COM-215 | `moqui-host/src/sip/jingle.rs` | A call's later signalling is matched by session id alone, not by who sends it | Low | reported, fixed 2026-12-23: by session, sender and the way it came (F12-11, F14-7) |
| SEC-COM-216 | `moqui-sip/src/ua.rs`; rsipstack 0.8.13 | Challenged INVITEs are kept for 32 seconds outside `max-transactions`, and each one's clean-up scans them all. Needs the SIP server on a public address | Medium | confirmed in code, fixed 2026-12-22: unknown sources share a rate and three quarters of the transactions; the scan itself is rsipstack's and stays (F14-1, S5 E038-1) |
| SEC-COM-217 | `moqui-host/src/rtc/tcp.rs`, `driver.rs` | ICE-TCP frames of any peer share the signalling queue, which is emptied with no limit before media is read. Needs `media-server@tcp-port`, empty by default | Medium | confirmed in code, fixed 2026-12-22: a queue of their own, a few taken in a turn, with limits for each connection (F14-2) |
| SEC-COM-218 | `moqui-host/src/notws/rtc.rs` `guest_frame` | A call guest's join, offer, candidate, publish and subscribe frames have no rate, and some leave state without bound | Low | reported, fixed 2026-12-23: the frames have a rate, and what a leg names is bounded (F14-3) |
| SEC-COM-219 | framework `call/Calls.js` `guestJoin` | A removed or denied call guest comes back by the same link | Low | reported, fixed 2026-12-23: after a removal or a refusal every later guest of that meeting waits to be let in (F14-4) |
| SEC-COM-220 | framework `call/CallRecordings.js` | A guest can give and withdraw consent without limit, pausing everyone's recording each time | Low | reported, fixed 2026-12-23: consent is given again at most five times in ten minutes; a withdrawal is always taken (F14-5) |
| SEC-COM-221 | framework `call/Voicemail.js`, `Voice.js` | There is no limit on the messages one caller leaves or one voicemail box holds | Low | reported, fixed 2026-12-23: a box holds 500 messages (`voicemail@max-messages`) and takes ten an hour from one caller; a full one says so (F14-8) |
| SEC-COM-222 | framework `call/MeetingBoardAccess.js` | A meeting board's guest reaches every image of the board's wiki page, not only those on the board | Info | reported, closed 2026-12-25: a guest needs a name that the board showed them (F14-6) |
| SEC-COM-223 | framework `call/CallRecordings.js` `recordingView` | A guest is told the recorder's internal error text | Info | reported, fixed 2026-12-25: a guest gets the state alone (F14-9) |
| SEC-COM-224 | rsipstack 0.8.13 | A malformed UDP SIP request is answered before the block list and the rate see it | Info | reported, closed 2026-12-25: documented; the answer is of the library, and small (F14-10) |
| SEC-COM-225 | `moqui-xmpp/src/client.rs`; `moqui-channels/src/jmp_client.rs` | The client of a JMP number's account on another server takes message copies as XEP-0280 asks | High | fixed 2026-12-22 from reading, no test written for it (S4-1) |
| SEC-COM-226 | `moqui-host/src/rtc/tcp.rs`, `turn.rs` | A media connection over TCP keeps its slot without ever authenticating | Low | reported, fixed 2026-12-23: a connection that has not proved itself in 15 to 20 seconds is closed (S5 E037-1) |
| SEC-COM-227 | `moqui-host/src/xmpp/wire.rs`; framework `chat/XmppFederation.js` | A stanza from the edge node may name the local node's own domain as its sender. Needs `s2s-through-edge`, off by default | Low | reported, fixed 2026-12-23: a stanza is taken only from its stream's own domain, never from one of ours (S5 E043-2) |
| SEC-COM-228 | framework `chat/ChatExternal.js`, `XmppFederation.js` | The name one user gave a contact on another server is the contact's name for everyone, until the contact next writes in or joins a room | Info | confirmed, fixed 2026-12-25 with SEC-COM-262 (found while fixing) |
| SEC-COM-229 | framework `call/Calls.js`; `chat/ChatServices.xml` | A person taken out of a room could stay in the room's call | Medium | confirmed, fixed 2026-12-23: who leaves a room, or is taken out of it, leaves its call (G6b-1) |
| SEC-COM-230 | `moqui-channels/src/jmp_commands.rs` | A person with a number of their own could change more of its voice trunk than their own account | Medium | confirmed, fixed 2026-12-23: a number's own trunk carries that number alone, at an address that is checked (G6b-5) |
| SEC-COM-231 | `moqui-mesh/src/helper/network.rs`; the GPL helper | A direct message over Meshtastic was tied to a radio's number, not to the key it was registered with | Medium | confirmed, fixed 2026-12-23: the server names the key it means, the helper sends only while the radio holds that key, and a radio with a new key is linked again (U4-2) |
| SEC-COM-232 | `moqui-channels/src/mesh/inbound.rs`; framework `chat/Mesh.js` | A radio reached over the network was trusted for more than its Trust this network switch says, and whoever adds a radio decided on that trust | Medium | confirmed, fixed 2026-12-23: the switch asks for `MESH_ADMIN_TRUST` and a recent sign-in. Accepted: posts and follows go on over an untrusted link, as its page and the documents say (U4-3, X2-1, U4-4) |
| SEC-COM-233 | framework `chat/Mesh.js` | A line from a mesh radio could start an agent as the user the radio is linked to | Medium | confirmed, fixed 2026-12-23: a message that came through a bridge starts no agent, except from an unlocked admin session (U4-5) |
| SEC-COM-234 | `moqui-host/src/sip/mod.rs` | A call that a paired node asks for by Jingle skipped checks that its other calls have | Medium | confirmed, fixed 2026-12-23: it has a trunk call's checks (N8-2) |
| SEC-COM-235 | `moqui-host/src/sip/jingle.rs`; `xmpp/s2s.rs` | Deciding on calls from other XMPP servers can hold up the engine that serves all calls | Medium | confirmed, fixed 2026-12-23: decided off the engine's loop, for a limited number at once (N8-5) |
| SEC-COM-236 | `moqui-host/src/xmpp/s2s.rs` | A room copies the whole of an outside person's message for each outside occupant | Medium | confirmed, fixed 2026-12-23: only known parts are copied, one copy at a time (N10-1) |
| SEC-COM-237 | `moqui-xmpp/src/s2s/limits.rs` | A server past its own rate still uses up what other servers may send | Medium | confirmed, fixed 2026-12-23: all limits are asked before any is taken from (N10-2) |
| SEC-COM-238 | `moqui-xmpp/src/s2s/mod.rs`, `stream.rs` | Returned messages and calls of other servers do not count toward the bound on those servers' work | Medium | confirmed, fixed 2026-12-23: they are worked in the same places (N10-3) |
| SEC-COM-239 | `moqui-host/src/notws.rs` | One client's refused topics can fill the server's log | Medium | confirmed, fixed 2026-12-23: refusals are written once, and names are limited (N11b-1) |
| SEC-COM-240 | `moqui-core/src/service/chat_bridge.rs` | All chat bridges share one delivery thread, so one slow server on the other side holds up everybody's | Medium | confirmed, fixed 2026-12-23: a few threads, with a share for each person's bridges and for slow ones (N12-1) |
| SEC-COM-241 | `moqui-channels/src/bluebubbles/` | An answer from a person's own Mac may be as large as a file, and is read whole | Medium | confirmed, fixed 2026-12-23: answers have a limit of their own, and lists come in pages (N12-2) |
| SEC-COM-242 | `moqui-channels/src/bluebubbles/mod.rs`; `moqui-host/src/channels.rs` | iMessage webhooks have no check for repeats and no limit for each bridge | Medium | confirmed, fixed 2026-12-23: a webhook only names a message, which the bridge fetches once, and a bridge's requests are limited (N12-3) |
| SEC-COM-243 | framework `call/Voice.js`, `chat/Jmp.js`; `moqui-channels/src/jmp_client.rs` | A JMP number given to another person, or a changed account, does not end the first connection | Medium | confirmed, fixed 2026-12-23: the first person's bridge and its kept password end with the number, and a changed account is signed in to anew (N12-4, N12-5) |
| SEC-COM-244 | framework `chat/GroupMe.js`, `IMessage.js`, `Jmp.js` | A bridge that an administrator disabled can be turned on again by its owner | Low | confirmed, fixed 2026-12-23: only an administrator undoes it (G6c-2, N12-6) |
| SEC-COM-245 | `moqui-host/src/rtc/agent.rs` | Voice agents were found by an id that two paired servers may both use | Low | confirmed, fixed 2026-12-23: they are found by their call and leg (N8-3) |
| SEC-COM-246 | `moqui-host/src/rtc/driver.rs` | A guest who joined after the stage was set could get video the host withholds from guests | Low | confirmed, fixed 2026-12-23: a room made after its stage has the stage's rule (N8-4) |
| SEC-COM-247 | `moqui-host/src/xmpp/s2s.rs`; `moqui-xmpp/src/session/` | Presence from other servers, and what a user sends to them, have no allowance of their own | Low | confirmed, fixed 2026-12-23: each has one (N10-4, N10-6) |
| SEC-COM-248 | `moqui-xmpp/src/framing.rs` | Before its sender is authenticated a stream may send as much at once as after, and only bytes are counted | Low | confirmed, fixed 2026-12-23: less until then, and the parts are counted too (N10-5) |
| SEC-COM-249 | `moqui-host/src/notws/rtc.rs` | Some messages of a call page have no rate, and a rate counts by what the message names | Low | confirmed, fixed 2026-12-23: each kind has a rate, counted by the person who sends (N11b-3, N11b-4) |
| SEC-COM-250 | framework `chat/Jmp.js`; `moqui-channels/src/jmp_commands.rs` | A person's JMP account is connected, and its commands started, without a recent sign-in | Low | confirmed, fixed 2026-12-23: both ask for one (N12-7) |
| SEC-COM-251 | our fork of stun-proto; `turn-server-proto` | The limit on what the TURN server keeps for unknown addresses does not hold for those that have signed in | Low | confirmed, fixed 2026-12-23: theirs expire too (N24-5); since 2026-12-29, without the fork, nonces are not stored and a username signs in from a limited number of addresses |
| SEC-COM-252 | `moqui-host/src/command/chat.rs` | The chat command that shows records does not see that a view renames an encrypted field | Low | confirmed, fixed 2026-12-23: it goes by the field itself (N11b-6) |
| SEC-COM-253 | `moqui-channels/src/mesh/inbound.rs`, `moqui-mesh`; the GPL helper | A message of a radio that runs Meshtastic, heard again later, counted as a new one | Medium | confirmed, fixed 2026-12-24: a message is known by its sender's key and its own packet's id, not by when it was heard, and unlocking the admin commands on such a network asks for a code or a command key (U4-1, X2-2) |
| SEC-COM-254 | framework `call/Calls.js` | A call link kept its room after its maker had left it, for Assist's answers and the call's posts there | Low | confirmed, fixed 2026-12-25: while its owner is out of the room a link's meeting is not the room's, and the room's boards in it close (G6c-1, P3b-3) |
| SEC-COM-255 | framework `call/Voicemail.js` | A voicemail box opened by its PIN, and took messages, after its owner's account had ended | Low | confirmed, fixed 2026-12-25: the box, calls, queues and transfers ask whether the account is open; a short password lock changes nothing (P3b-4) |
| SEC-COM-256 | framework `call/CallRecordings.js` | A member of a number's room could see that a colleague's phone call was recorded | Low | confirmed, fixed 2026-12-25: a recording shows by the call's own rule (G6b-2) |
| SEC-COM-257 | framework `chat/ChatServices.xml` | Search found messages of a room that was public once | Low | confirmed, fixed 2026-12-25: it takes the rooms that are public now (G6b-3) |
| SEC-COM-258 | basic-comms `ComposeServices.xml` | The mail window's recipient search named accounts that chat hides from the user | Low | confirmed, fixed 2026-12-25: it offers those the user may reach (G6c-3) |
| SEC-COM-259 | framework `chat/ChatBridgeServices.xml` | A bridged room's link could have any scheme | Low | confirmed, fixed 2026-12-25: it is an http or https address, and a page follows no other (G6a-4) |
| SEC-COM-260 | framework `maps/LocationShares.js` | Positions a phone kept while offline reached people added to the share since they were taken | Low | confirmed, fixed 2026-12-25: a share is read by when a position was taken, too (G5a-3) |
| SEC-COM-261 | framework `maps/LocationShares.js` | A batch of positions made as many trail rows as it held | Low | confirmed, fixed 2026-12-25: points go on a trail no closer than half of `min-interval-seconds` (G5a-4) |
| SEC-COM-262 | `moqui-core/src/service/chat_bridge.rs`; `moqui-llm/src/chat.rs` | A phone notice and Assist named a contact on another server by its address, not by the name the user gave | Low | confirmed, fixed 2026-12-25: by the user's own name for them, which goes to no other server (G6b-4) |
| SEC-COM-263 | `moqui-core/src/service/chat_command.rs` | A person's radio could get the rest of a command's answer that was asked for in the browser | Low | confirmed, fixed 2026-12-25: what is kept goes only where it was asked for, and the node's answer to a line of the web goes to no radio (N3a-1) |
| SEC-COM-264 | framework `chat/Mesh.js`; `moqui-client/src/mesh` | An app could send a message of a room that deletes on a timer by a mesh radio, whose device keeps it | Low | confirmed, fixed 2026-12-25: such a room is none of those a radio reaches (N15-2) |
| SEC-COM-265 | `moqui-client/src/mesh/radio.rs` | The app took a radio line for a contact's by the start of a key that two contacts share | Low | confirmed, fixed 2026-12-25: such a line is left out, and the app says so (U4-6, X2-6) |
| SEC-COM-266 | `moqui-mesh/src/meshcore/session.rs` | A radio could have the app or the server keep a list of contacts without end | Low | confirmed, fixed 2026-12-25: 1,024 at most, in three minutes, and the reason is shown (U4-7) |
| SEC-COM-267 | `moqui-channels/src/mesh/inbound.rs` | Anybody on a public mesh could fill a room with members, each under a new name | Low | confirmed, fixed 2026-12-25: after 50 new names a day further ones post as one member (U4-8) |
| SEC-COM-268 | `moqui-host/src/xmpp/mod.rs`, `src/ssh/sftp_fs.rs`; `moqui-git/src/server/lfs.rs` | After the sign-in, the work of an XMPP session, of a drive over SFTP and of a large file's transfer did not keep the limits of the app password or token it began with | Medium | confirmed, fixed 2026-12-25: each call keeps them, and so does all that it starts (R-14-M1) |
| SEC-COM-269 | `moqui-rtc/src/turn/mod.rs` | A TURN request that named its user by a hash, or by two names, passed the leg's quota and its revocation: a holder of a credential could have relay sockets bound without end (nothing was relayed over them) | Medium | confirmed, fixed 2026-12-29: such a request is dropped, and a peer address that cannot be read refuses its request |
| SEC-COM-270 | str0m 0.25 (`moqui-rtc/src/sfu`, `moqui-mobile/src/screen.rs`) | One malformed bandwidth feedback packet from anybody in a call made str0m panic. The media node caught it, but lost that turn's work for every call it carries, so a stream of them could degrade all of them; the phone's screen share had nothing to catch it | Medium | confirmed on the library with a made packet, fixed 2026-12-29: str0m 0.26, which skips the empty run (its #1143) |
| SEC-COM-271 | framework `chat/ChatServices.xml` `remove#Member`, `chat/RoomMembers.js`; `mr-three` `MeetingMembers.js` | Somebody taken out of a chat room could come back by an invite they had not answered | Medium | confirmed, fixed 2026-12-30: their pending invites to the room end with it; a new invite works (F-046a62b83e) |
| SEC-DAT-201 | `moqui-vault-server/src/personal.rs` | Any signed-in user can test usernames and get their user ids | Low | reported, fixed 2026-12-23: an account with no key is answered as one that does not exist, and look-ups by username are counted, 30 a minute; who has a key can still be asked, by the owner's decision (F15-6) |
| SEC-DAT-202 | `moqui-core/src/seal/keyring.rs`, `bootstrap.rs` | A new root key keeps the data keys that the old one wrapped | Medium | confirmed, fixed 2026-12-23: a new root key brings new ones, and the rows move to them once every live cluster member has it (K1a-1) |
| SEC-DAT-203 | `moqui-core/src/seal/mod.rs` | A running server takes a changed seal file from disk without checking that the seal's own key signed it | Medium | confirmed, fixed 2026-12-23: the file's authentication code is checked first, and `dev` is refused on a production instance (K1a-2) |
| SEC-DAT-204 | `moqui-vault/src/ops.rs`, `fingerprint.rs` | A check made for one purpose, the server's lease key, counts for another: who is in a vault | Medium | confirmed, fixed 2026-12-23: only a check signed by a person's key counts there (K1b-1) |
| SEC-DAT-205 | `moqui-entity/src/entity/sensitive.rs` | The generic data tools' list of refused entities leaves out sign-in codes, sessions and grants | Medium | confirmed, fixed 2026-12-23: an entity says itself whether generic tools may read or write it, and the entity lint asks for that on every credential (N7-3, N18a-1) |
| SEC-DAT-206 | `moqui-core/src/service/status_check.rs` | The rules on a record's status were not asked when the user does not find the record, or gives an empty status | Medium | confirmed, fixed 2026-12-23: a record the user does not find is not changed, and a request does not clear a status that a flow governs (Zd-3, N3b-2) |
| SEC-DAT-207 | `moqui-core/src/seal/keyring.rs` | Some keys stay in memory after `moqui operator seal`; their use is refused | Low | confirmed, fixed 2026-12-23: they are dropped too (K1a-4) |
| SEC-DAT-208 | `moqui-core/src/seal/keyring.rs` | One failed read of the keyring makes the server give up good keys for a moment | Low | confirmed, fixed 2026-12-23: the keys held stay in use until a new read succeeds (K1c-2) |
| SEC-DAT-209 | `moqui-entity/src/entity/sensitive.rs`; framework `entity/SecurityEntities.xml` | The generic data tools can change the rows of the server's own keys; they give no key | Low | confirmed, fixed 2026-12-23: refused, by the same mark (N7-4) |
| SEC-DAT-210 | framework `entity/TerminalEntities.xml` | The generic data tools can set the system account of a person's terminal, past the service's checks | Low | confirmed, fixed 2026-12-23: refused, by the same mark (N7-5) |
| SEC-DAT-211 | framework `entity/Security.eecas.xml` | Two kinds of stored script have no rule that asks for `DATABASE_ADMIN` | Low | confirmed, fixed 2026-12-23: both have it (N18a-2) |
| SEC-DAT-212 | `moqui-core/src/seal/mod.rs` | An older form of the seal's file is still opened when the recovery shares are given | Low | confirmed, accepted: it is how an older instance is recovered, and the documents say so (K1a-5) |
| SEC-DAT-213 | `moqui-core/src/seal/methods/tpm.rs` | A TPM seal opened on its machine whatever system was started there | Low | confirmed, fixed 2026-12-24: a new one is bound to PCR 7 (Secure Boot), and one that states no such binding is refused; the packaged unit on a new systemd is open in Remaining-Work (K1a-3) |
| SEC-DAT-214 | `moqui-core/src/seal/secrets.rs` | An earlier row of a stored secret, put back in the database, was used again | Low | confirmed, fixed 2026-12-24: `seal.json` keeps each one's newest generation and refuses an earlier; after a restore an operator lists and accepts them (K1a-6) |
| SEC-DAT-215 | `moqui-core/src/seal/mod.rs` | The number of share holders could be lowered from the server's own `.env` file | Low | confirmed, fixed 2026-12-24: it comes from the conf files, or the environment that started the server (K1a-7) |
| SEC-DAT-216 | `moqui-host/src/lib.rs`, `parent_seal.rs` | The commands that handle the root key were readable by other processes of the server's user | Low | confirmed, fixed 2026-12-24: they have the server's own limits from their start: no dump, no core file (K1a-8) |
| SEC-DAT-217 | `moqui-core/src/seal/methods/tpm.rs` | `systemd-creds` was started with the server's environment | Low | confirmed, fixed 2026-12-24: it gets the few variables it needs (K1a-9) |
| SEC-DAT-218 | `moqui-host/src/operator/commands.rs` | Exports of the recovery bundle and refused commands left no record, and the others did not name the operator | Low | confirmed, fixed 2026-12-24: each command is recorded with the user that ran it, however it ends (K1c-3) |
| SEC-DAT-219 | `moqui-host/src/operator/client.rs` | An export into a file that was there kept that file's mode | Low | confirmed, fixed 2026-12-24: it is written to a new file of the operator's own and moved there (K1c-4) |
| SEC-DAT-220 | `moqui-vault/src/keyversion.rs` | A check of a person's key counted for any user id a member list gave that key | Low | confirmed, fixed 2026-12-25: the user id, the key's id and the key are compared, and a replaced key anchors no later entry (K1b-3) |
| SEC-DAT-221 | `moqui-vault/src/vault.rs`, `moqui-client/src/vault` | An older copy of an item was taken under any revision number | Low | confirmed, fixed 2026-12-25: the revision is in what is sealed, and the page, the apps and the command remember the newest they opened and say when an older one comes (K1b-4) |
| SEC-DAT-222 | `moqui-vault/src/vault.rs`, `moqui-git/src/ops.rs` | A value the server deposits in an operational vault named no sender | Low | confirmed, fixed 2026-12-25: the server signs its revision and its body, and a member's client says what is proved before it takes one in (K1b-6) |
| SEC-DAT-223 | `moqui-vault/src/ops.rs` | A changed item could be sealed under an item key the server had held | Low | confirmed, fixed 2026-12-25: a key the server made or opened is used for no later write (K1b-5) |
| SEC-DAT-224 | `moqui-vault/src/managed.rs` | A share holder had only the manager's word for which link key is the instance's | Low | confirmed, fixed 2026-12-25: its fingerprint is inside the sealed share, and the client refuses another (K1b-2) |
| SEC-DAT-225 | `moqui-vault/src/fill/app.rs`, `moqui-mobile/src/autofill.rs` | On Android 8 a login saved for an https site was offered on its http page | Low | confirmed, fixed 2026-12-25: where the browser does not state the scheme the picker warns before a pick, and what is saved names no website (K1b-7) |
| SEC-DAT-226 | `moqui-vault-server/src/recovery/sessions.rs` | A recovery's holder got the vault's key wrap at its start, and from an ended session | Low | confirmed, fixed 2026-12-25: it comes once enough shares are in, from an open session, after a recent sign-in (K2b-1) |
| SEC-DAT-227 | `moqui-vault-server/src/limits.rs` | No limit on vaults, items, revisions, deliveries and waiting leases, and lists with every body | Low | confirmed, fixed 2026-12-25: the conf's `vault` element limits them, and a list gives at most 8 MB of bodies at once (K2b-2) |
| SEC-DAT-228 | `moqui-vault-server/src/vaults.rs` | Deleting a vault left its leases and machine access | Low | confirmed, fixed 2026-12-25: they end with it, and the answer names what to change at its source (K2b-3) |
| SEC-DAT-229 | `moqui-host/src/echo.rs`, `vault_cmd/` | Where a terminal could not hide what is typed, secrets were read with it shown | Low | confirmed, fixed 2026-12-25: they are hidden on Windows too, or not read (K2b-4) |
| SEC-DAT-230 | `moqui-vault-server/src/recovery` | Any signed-in user could list the recovery keys with their holders | Low | confirmed, fixed 2026-12-25: holders are named to them, the key's maker and `VAULT_RECOVERY`; others get those of their vaults, or the unused ones they may choose, without the holders (K1c-6) |
| SEC-DAT-231 | `moqui-vault-server/src/recovery/sessions.rs` | A recovery cancelled or run out after its shares came left the key as not used | Low | confirmed, fixed 2026-12-25: shares count across a holder's sessions, and the key is marked used, its owners told to replace it (P3a-10) |
| SEC-DAT-232 | framework `SecretAccessLog` | Application code could change or delete rows of the log of decrypted secrets | Low | confirmed, fixed 2026-12-25: the log is create-only, and only its purge deletes; a purge that leaves rows is an error (K1c-5) |
| SEC-DAT-233 | `moqui-core/src/search/mod.rs`, `search/rank.rs` | The ranking of a semantic find did not limit its query, and held a lock while the model worked | Medium | confirmed, fixed 2026-12-30: the query is cut as the texts are, and the model works outside the lock (F-e74604559d) |
| SEC-DEV-201 | `components/dev/demo`; the demo server's community and Shop | Any visitor of the demo, signed in as John Doe, publishes text and links of their own on the project's hosts | Medium | fixed: generated from a seed or refused, in the services and at the rows ([the demo component](../runtime/components/dev/demo/README.md#the-public-sites)); live since 2026-12-22, when the demo went from rc2 to the latest code |
| SEC-DEV-202 | `components/dev/demo/test/Demo.spec.js` | The spec that checks what the demo's ADMIN keeps reads four base components, not the add-ons, which give it 177 permissions and 37 grants | Medium | fixed: each is listed, and a new one fails the spec |
| SEC-DEV-203 | `moqui-host/src/devtools_cmd.rs`; `moqui-core/src/context/factory.rs` | Commands that only read another project did more of its start than reading | High | confirmed, fixed 2026-12-23: they start it for its files only (N9-1) |
| SEC-DEV-204 | dev-aide `hosting/review.rs` | Check out took the merge request as it was at that moment, not as it was read | Medium | confirmed, fixed 2026-12-23: the commit shown is checked out, or nothing (G2a-1) |
| SEC-DEV-205 | dev-aide `entities.rs` `get#EntityView` | The entity view showed rows of credential entities, which the export refuses | Medium | confirmed, fixed 2026-12-23: the view goes by the export's rule, and leaves out password and encrypted fields everywhere (G2b-1, G2c-1) |
| SEC-DEV-206 | `moqui-devkit/src/deploy/services.rs` `load#Component`, `load#ComponentData` | An `ADMIN` could load a component's demo data, and its accounts, on a running server | Medium | confirmed, fixed 2026-12-23: data of a type other than an install's needs `COMPONENT_DEPLOY` (G4b-1) |
| SEC-DEV-207 | `moqui-core/src/context/factory.rs`; `moqui-lib/src/env.rs` | Reading another project's files took over some of that project's settings into the running server | Medium | confirmed, fixed 2026-12-23: the server's own settings, locale and time zone stay (N9-2) |
| SEC-DEV-208 | `moqui-devkit/src/index/` | Making the artifact index asked servers for the addresses that files name | Low | confirmed, fixed 2026-12-23: an address is taken as written (N9-3) |
| SEC-DEV-209 | `moqui-devkit/src/index/mod.rs` | The index's walk followed links out of the component | Low | confirmed, fixed 2026-12-23: links to folders are not followed, and one to a file only inside the component (N9-4) |
| SEC-DEV-210 | `dev-aide/service/org/moqui/devaide/Boards.js` | A board's image was written for a login by an API key | Low | confirmed, fixed 2026-12-25: it is written once its directory may be (G2c-2) |
| SEC-DEV-211 | `dev-aide/src/agent/propose.rs`, `vcs.rs` | The card that asks for a change could leave out a part of it, and a commit's the files staged before | Low | confirmed, fixed 2026-12-25: each part of a file that differs is named, or its lines counted (G2a-4, G2a-5) |
| SEC-DEV-212 | `dev-aide/src/agent/agents_file.rs`, `hosting/review.rs` | With a merge request checked out, the agent followed the instructions of its author | Low | confirmed, fixed 2026-12-25: it follows the default branch's `AGENTS.md`, and says whose text it follows (G2a-3) |
| SEC-DEV-213 | `dev-aide/src/agent/plan_files.rs` | A plan could be written under the name of a file that steers agents without being asked for | Low | confirmed, fixed 2026-12-25: such a name is asked for (G2a-6) |
| SEC-DEV-214 | `dev-aide/src/confine.rs` | Some places of the runtime that hold secrets, and other spellings of a closed name, could be read by Dev AIDE's tools | Low | confirmed, fixed 2026-12-25: both are closed (G2b-2) |
| SEC-DEV-215 | `dev-aide/src/screens.rs`, `workspace.rs` | A screen's removal or move took a directory beside it that nobody had checked | Low | confirmed, fixed 2026-12-25: each file in it is checked, a link is not followed, and files that no commit has are asked for (G2b-6) |
| SEC-DEV-216 | `dev-aide/src/vcs.rs`, `hosting/` | Answers, messages and the audit could show a git remote's address with its sign-in | Low | confirmed, fixed 2026-12-25: without it (G2b-3) |
| SEC-DEV-217 | `dev-aide/src/vcs.rs` | A path could be read by git as a revision, and so name another file | Low | confirmed, fixed 2026-12-25: a file of the index is asked for by its stage (G2b-4, G2b-5) |
| SEC-DEV-218 | `moqui-devkit/src/deploy/git.rs`, `deploy/load.rs` | A preview made during a component's deploy could change the files that were checked | Low | confirmed, fixed 2026-12-25: each fetch has a directory of its own, and preview, deploy, update and removal take one lock (G4b-3) |
| SEC-DEV-219 | `moqui-devkit/src/deploy/conf_edit.rs` | A saved conf file could be read by others of the host for a moment | Low | confirmed, fixed 2026-12-25: by its owner alone until it has the mode of the one it takes the place of (G4b-4) |
| SEC-DEV-220 | `runtime/components/dev/demo` `service/Demo.secas.xml`, `service/demo/PublicText.js` | A visitor of the public demo could put text on a public page of its sites | Medium | confirmed, fixed 2026-12-30: the page's service is refused there and its texts are guarded, and so are Support's help articles, what the Shop offers by name, Marketing's forms and events and the tracking links, which the reviews of the fix found; the demo server's Shop serves no Marketing or Billing pages (X-d5a0fe382f) |
| SEC-FIL-201 | `moqui-host/src/termws.rs` | `/termws` sets no message size, so the library's 64 MiB stands for a signed-in user | Low | fixed: 1 MiB, and the browser sends a long paste in pieces |
| SEC-FIL-202 | framework `FileServices.xml` `list#` and `download#PublicShare` | A folder link's `path` may hold a `#`, which `get#DriveAccess` refuses: earlier versions of its files can be read, and the walk for a zip counts files but not folders | Medium | confirmed, fixed 2026-12-22: one path check for users and links, and a walk that counts folders, 32 deep at most (F3-2) |
| SEC-FIL-203 | `FileServices.xml` `check#PublicShareToken`; `call/Calls.js` | File links and call links go on working after the account that made them is disabled. Whether a leaver's file links should end is the owner's to say | Low | reported, fixed 2026-12-23: call links end with their maker's account; file links stay, and an administrator lists and ends them (the owner's choice) (F3-3) |
| SEC-FIL-204 | `moqui-host/src/termws.rs`, `agentws.rs` `still_signed_in` | An open terminal or Agent Code socket outlives the disabling of its account; `/notws` checks for it (threat model W8) | Low | confirmed, fixed 2026-12-23: every socket opened by a session asks for the account (F10-3, S3-2) |
| SEC-FIL-205 | `moqui-host/src/termws.rs` | `/termws` does not count a refused login key | Low | reported, fixed 2026-12-23: counted as `/notws` counts it (F10-4, S1-5) |
| SEC-FIL-206 | `moqui-host/src/ssh/server.rs` `permissions_of` | An open SSH connection goes on opening channels after the key or app password it signed in with is removed | Low | reported, fixed 2026-12-23: asked at each channel and every 60 seconds (S5 E029-1) |
| SEC-FIL-207 | `moqui-host/src/term/runas.rs` | With `terminal@run-as`, what a user sets for their own terminal reached a step that still had the server's rights | High | confirmed, fixed 2026-12-23: that step gets a fixed environment, and the user's own comes in only after the change of account (G5b-1) |
| SEC-FIL-208 | `moqui-host/src/term/share.rs`, `session.rs` | A terminal share lowered to watch did not reach a window already open | Medium | confirmed, fixed 2026-12-23: the open window goes to watching, and each write asks the share (G5b-2) |
| SEC-FIL-209 | `moqui-host/src/term/recording.rs` | A terminal recording was read and deleted wherever its record said | Medium | confirmed, fixed 2026-12-23: only under its owner's own folder, and the generic tools do not write these records (G5b-9) |
| SEC-FIL-210 | `moqui-host/src/ssh/server.rs` | An SSH connection signed in by the account's password was not asked again whether the password still holds | Medium | confirmed, fixed 2026-12-23: it follows the password, as one signed in by a key follows the key (P3a-2, N11b-2) |
| SEC-FIL-211 | framework `resource/FileServices.xml` `check#RecordPaths` | The records drive gave out files that the record's own Files panel holds back | Medium | confirmed, fixed 2026-12-23: both ask one rule, and Mantle's folders have their own readers (G7b-6) |
| SEC-FIL-212 | `moqui-core/src/script/host/files.rs` | A picture's preview read the whole file before it was known to be one | Medium | confirmed, fixed 2026-12-23: its head is read first, the size is limited, and a file with no preview is remembered (X1-4) |
| SEC-FIL-213 | framework `resource/WikiServices.xml` `move#WikiPage`, `clone#WikiSpace` | Moving or copying wiki pages, and a chat room's space, did not ask the restriction of each page | Medium | confirmed, fixed 2026-12-23: each page's own is asked, and a copy leaves out the pages its maker may not view (B2d-1, G7b-9, G7b-7) |
| SEC-FIL-214 | `moqui-dav/src/elfinder.rs` | The file manager writes a script page without `DATABASE_ADMIN`, which the wiki asks for | Low | confirmed, fixed 2026-12-23: the same permission is asked (N18a-3) |
| SEC-FIL-215 | framework `resource/FileServices.xml` | On a records drive an upload, a move or a restore was asked about by its folder, not by all it reaches | Low | confirmed, fixed 2026-12-25: every path it reaches is asked about, and a mapped folder is changed by a manager only (G7b-10) |
| SEC-FIL-216 | framework `resource/Shares.js` | A share with a person went on after its maker lost their own access | Low | confirmed, fixed 2026-12-25: it gives nothing while its maker may not edit the item, and the lists say so (G7b-11) |
| SEC-FIL-217 | framework `resource/Shares.js` | One member who declined a share with a group hid it for all of them | Low | confirmed, fixed 2026-12-25: each member answers for themselves (G7b-12) |
| SEC-FIL-218 | framework `resource/FileServices.xml` | A new file at the path of one deleted for good took over its shares and links | Low | confirmed, fixed 2026-12-25: they give nothing in the trash and end with the item; an item replaced by a new version keeps them (P3b-5) |
| SEC-FIL-219 | `moqui-host/src/term/`, `src/ssh/` | An open terminal, share or file connection went by the username, which may be another account's by now | Low | confirmed, fixed 2026-12-25: by the account's id (G5b-4) |
| SEC-FIL-220 | `moqui-host/src/termws.rs`, `src/command/attach.rs` | Terminal windows went on for up to days after the permission for them was taken away | Low | confirmed, fixed 2026-12-25: it is asked again each minute, over SSH too (G5b-5) |
| SEC-FIL-221 | `webroot/js/WebrootTerminal.js`; `moqui-host/src/term/record.rs` | A program in a terminal could write the clipboard of who only watched, or read a recording | Low | confirmed, fixed 2026-12-25: only that of the window that types, and a replay writes none (G5b-6) |
| SEC-FIL-222 | `moqui-host/src/term_cli.rs`, `src/tui.rs` | The command line client sent its key over plain HTTP, and to where a redirect led | Low | confirmed, fixed 2026-12-25: HTTPS or the machine itself, and no redirect is followed (G5b-7, G5b-8) |
| SEC-FIL-223 | `moqui-dav/src/pim/rrule.rs` | The exception dates of a calendar series were compared one by one with each instance | Medium | confirmed, fixed 2026-12-30: they are looked up, and count in the work that an expansion may take (F-deeaed709f) |
| SEC-GIT-201 | `moqui-git/src/ci/runner/mod.rs` | A job that prints one unbroken line, or prints faster than the server takes it, grows the runner's memory without end | Low | fixed: a line is cut at a cap, and the channel is bounded |
| SEC-GIT-202 | `moqui-git/src/hosting.rs`, `lib.rs` `indexed_at`; `compare` | The path index is built for each commit id asked for, with no limit on time or on builds at once, and compare has no limit | Medium | confirmed in code, fixed 2026-12-22: one shared build an index, two at once, each caller waits a limited time; compare has limits (F7-2, S9-3) |
| SEC-GIT-203 | `moqui-git/src/ci/runner_http.rs` | The runner endpoint returns internal error text | Info | reported, fixed 2026-12-25: the text goes to the log (F13-8) |
| SEC-GIT-204 | `moqui-git/src/diff.rs` `walk`, `index.rs` `diff_trees` | Comparing two trees has no limit on depth, trees read or files listed, so an abnormal tree pushed to a public repository makes one anonymous read costly | Medium | confirmed in code, fixed 2026-12-22: every comparison goes through one walk with limits on depth, trees, files, path bytes and time (S9-2) |
| SEC-GIT-205 | framework `git/GitReviewServices.xml`; `mr-mantle` `smithy/SmithyReviews.js`; `mr-boss` and `mr-pass` review pages | An approval did not say which commit its reviewer had read | Medium | confirmed, fixed 2026-12-23: every approval names the commit, and one of another commit is refused (G2a-2) |
| SEC-GIT-206 | `moqui-git/src/mirror.rs`; `moqui-core/src/user/mod.rs` | A push mirror went on after the account that gave its credential was closed | Medium | confirmed, fixed 2026-12-23: a closed account decides nothing as its user, so the mirror pauses and says so (P3c-1) |
| SEC-GIT-207 | `moqui-git/src/service.rs`; `mr-boss` `projects/CodeServices.xml` | The check for internal addresses does not hold for every import | Medium | confirmed, fixed 2026-12-23: the address is judged by its scheme as it is fetched (N13-1) |
| SEC-GIT-208 | `moqui-git/src/ci/service/`, `queue.rs` | A pipeline run made again may get secrets that its commit should not have | Medium | confirmed, fixed 2026-12-23: it has them only for a commit that its branch or tag has now (N13-2) |
| SEC-GIT-209 | `moqui-git/src/rules.rs`, `ci/trust.rs` | The rule on secrets and the rule on merges do not agree about a branch kept to a push group | Medium | confirmed, fixed 2026-12-23: it is merged by the group's members where no approval is asked (N13-3) |
| SEC-GIT-210 | `moqui-git/src/ci/artifact.rs` | The caches of trusted and other runs are not kept apart | Medium | confirmed, fixed 2026-12-23: a cache has a mark for who wrote it and one for what may be in it (N13-4) |
| SEC-GIT-211 | `moqui-git/src/lib.rs`; framework `resource/FileServices.xml` | The size of a drive kept in git is counted with no limit | Medium | confirmed, fixed 2026-12-23: counted within one, and a copy too (N13-5) |
| SEC-GIT-212 | `moqui-git/src/ci/service/deploys.rs` | A deployment's report from its target is shown to every signed-in viewer | Low | confirmed, fixed 2026-12-23: for maintainers only (N13-6) |
| SEC-GIT-213 | `moqui-git/src/fs.rs`, `lib.rs` | An import or a fetch has no limit of time or size | Low | confirmed, fixed 2026-12-23: `git-server` sets both (N13-7) |
| SEC-GIT-214 | `moqui-git/src/ci/runner/` | A job may keep its runner busy after its time is over | Low | confirmed, fixed 2026-12-23: a step past its time ends, whoever holds its output (N13-8) |
| SEC-GIT-215 | `moqui-git/src/ci/trust.rs` | The repository of a drive or a wiki space runs pipelines that nobody turned on | Low | confirmed, fixed 2026-12-23: it runs none until they are turned on (N13-9) |
| SEC-GIT-216 | `mr-mantle` `work/GitServices.xml` `find#TaskReferences` | A commit that names a task is listed on that task, whatever its project | Low | confirmed, accepted: it is how commits are linked, and the guide to Git hosting says so (T3-11) |
| SEC-GIT-217 | `mr-mantle` `work/GitServices.xml` `resolve#ReviewThread` | A review thread of a Smithy merge request was settled from Projects by a weaker rule than Smithy's | Low | confirmed, fixed 2026-12-24: Smithy's own rule decides (R2-3) |
| SEC-GIT-218 | `mr-mantle` `work/GitIssues.js` | A repository linked to several projects listed, and took, tasks of those the caller may not see | Low | confirmed, fixed 2026-12-24: only the projects that the caller may view are read, and only one they may update takes a task (R3-4) |
| SEC-GIT-219 | `moqui-git/src/service/hosting.rs` | Whoever pushed commits to another's merge request counted as its reviewer | Low | confirmed, fixed 2026-12-25: a setting of the branch rule, off by default, counts them only for commits that another counted approval covers (T5-2) |
| SEC-GIT-220 | `moqui-git/src/attributes.rs`, `lfs_files.rs` | A repository's attributes file was read whole whatever its size | Medium | confirmed, fixed 2026-12-30: its size is asked first, and one over 1 MiB or 10,000 lines on `filter` is not read (F-24f56c84ec) |
| SEC-MAIL-201 | `moqui-mail/src/auth.rs` `verify_with` | A message the authentication library cannot read is accepted with no SPF, DKIM or DMARC decision, and the mailbox still reads its From. Needs the mail listener in internet mode | Medium | confirmed in code, fixed 2026-12-22: such a message is refused in internet mode (F13-1) |
| SEC-MAIL-202 | `moqui-host/src/smtp.rs` | One list serves as the trusted proxies and the allowed clients, so with internet mode and PROXY on and the list empty any peer states its own address | Medium | confirmed in code, fixed 2026-12-22: `smtp-server@proxy-addresses` names the proxies, and with none named the listener does not start (F13-2) |
| SEC-MAIL-203 | `moqui-mail/src/store.rs` `find_thread` | Finding a message's thread makes a query for each id in References, with no limit. Reached by mail through a gateway or a synced mailbox too | Medium | confirmed in code, fixed 2026-12-22: one query for the nearest 20 (F13-3) |
| SEC-MAIL-204 | `moqui-mail/src/store.rs`; framework `EmailClientServices.xml` | The automatic reply uses the stored From text as a list of recipients | Low | reported, fixed 2026-12-23: one plain address, else no automatic reply (F13-4) |
| SEC-MAIL-205 | `moqui-host/src/smtp.rs` `rspamd` | A name that does not fit an HTTP header turns the Rspamd check off for the message | Low | reported, fixed 2026-12-23: names are sent in UTF-8, so Rspamd is always asked (F13-5) |
| SEC-MAIL-206 | `moqui-host/src/smtp.rs` `sender_key` | A forged envelope sender uses up the real sender's hourly allowance | Low | reported, fixed 2026-12-23: a sender's allowance is charged only for mail SPF passed; other mail is counted with its network (F13-6, S4-8) |
| SEC-MAIL-207 | `moqui-host/src/smtp.rs` `connection` | A few addresses can hold every SMTP connection | Low | reported, fixed 2026-12-23: one network holds at most a quarter of the connections (F13-7) |
| SEC-MAIL-208 | mr-mantle `humanres/Expense.js`, `Recruiting.js` | Two mail rule actions, for an expense line and an application, act on a From nobody proved | Low | reported, fixed 2026-12-23: both ask whether the sender is proved (S4-6) |
| SEC-MAIL-209 | framework `mail/EmailClientServices.xml` `unsubscribe#Message` | Unsubscribe could send a message that the list's sender wrote without showing it to the reader | Medium | confirmed, fixed 2026-12-23: the reader sees the message first, and it goes only when they send it (G6b-6) |
| SEC-MAIL-210 | `moqui-host/src/smtp.rs` | In internet mode a message refused after it was read counted toward no limit | Low | confirmed, fixed 2026-12-23: every message read counts (N8-6) |
| SEC-MAIL-211 | `moqui-mail/src/sync.rs`, `remote.rs` | The message numbers that a mail server names were limited for each range and not in all | Medium | confirmed, fixed 2026-12-30: a number's place is worked out from the ranges, none of them listed (F-3d7ba86e62) |
| SEC-MAR-201 | `mr-mantle` `work/GitServices.xml` `add#ProjectRepository`; `mr-boss` the new project wizard | A repository could be linked to a project by who may only view it, and the link gave the project's people more | High | confirmed, fixed 2026-12-23: the project's manager links one, with the right to change the repository's settings or `GIT_REPOSITORY_ADMIN` (M3-8, B1c-1) |
| SEC-MAR-202 | `mr-marble` `Party/FinancialInfo.xml` | A person's Financial Info counted payroll for users who may not see it | High | confirmed, fixed 2026-12-23: payroll's invoices, payments and entries are for `PAYROLL_VIEW`, on every page of Marble's accounting (R1-5, X5-3) |
| SEC-MAR-203 | `mr-marble` `Accounting/Reports/SalesAnalysis.xml` | Sales Analysis under Order showed cost and margin to users without the cost permission | Medium | confirmed, fixed 2026-12-23: the columns, and a search or an order by them, take `PRODUCT_COST_VIEW` (X5-8) |
| SEC-MAR-204 | `mr-marble` `template/party/SalesAgreement.js` | An approved purchase agreement could be changed with no new revision and no new approval | Low | confirmed, fixed 2026-12-23: it changes through Mantle's services, which ask for the approval again (N22-1) |
| SEC-MAR-205 | `mr-marble` `Customer/CustomerData.xml` | Customer Data could list people known by a job application alone | Low | confirmed, fixed 2026-12-23: employees and applicants are left out for who may not see them (X5-12) |
| SEC-MAR-206 | `mr-mantle` `request/RequestServices.xml`; `mr-marble` `MyAccount/User/Request/EditRequest.xml` | A customer could change or replace a file that somebody else added to their request | Medium | confirmed, fixed 2026-12-30: a customer changes their own, staff any (decision 22; X-9567b61807) |
| SEC-OUT-201 | `chromium/process.rs`, `backup.rs`, `ci/runner/mod.rs`, `cdp.rs` | Ending a process group can end every process of the server's user | High | fixed (below) |
| SEC-OUT-202 | `systemd/moqui.service`; Run-Deploy's `chown` lines | The ML and GPL helpers stay writable by the server that runs them (SEC-OUT-13 did the binary only) | Medium | fixed |
| SEC-OUT-203 | `podman/quadlet/moqui-browser-worker.container` | The browser worker, which one bearer token drives, is published on every address | Medium | fixed: on loopback, with a comment for a private address |
| SEC-OUT-204 | `podman/quadlet/moqui.container`, `systemd/moqui.service` | The server's units leave out hardening that costs nothing | Low | fixed: `NoNewPrivileges` and seven settings. Not `PrivateDevices` or an empty capability set, which break the TPM seal, GPUs, radios and port 443 |
| SEC-OUT-205 | GPL helper `media/sandbox.rs` | The media helper's sandbox left it more of the network and of the server's own sockets than it needs | Medium | confirmed, fixed 2026-12-23: no new sockets, a narrower scope and no core dumps, where the kernel has them (X1-1) |
| SEC-OUT-206 | `moqui-audio/src/ogg.rs` | Reading a sound file took many times its size in memory, in the server's own process | Medium | confirmed, fixed 2026-12-23: a page or an element is read at a time (U3-1, X1-2) |
| SEC-OUT-207 | framework `call/SipDevices.js`, shared devices | A phone's password and a shared device's code were given without a recent sign-in | Low | confirmed, fixed 2026-12-25: both ask it, as keys, tokens and factors do (P3a-6) |
| SEC-OUT-208 | `moqui-host/src/media/jobs.rs`; `mr-gpl-helper` | A media job could fill the disk | Low | confirmed, fixed 2026-12-25: what it writes is bounded by its source, in the helper too, and it ends when the disk is nearly full (U3-2) |
| SEC-OUT-209 | `moqui-host/src/media/pool.rs`, `chat_media/turns.rs` | One user's thumbnails and clips could hold every media job | Low | confirmed, fixed 2026-12-25: seven sizes, half of the queue and a quarter of the workers a user; the rest wait their turn (U3-3) |
| SEC-OUT-210 | `moqui-host/src/media/subcommand.rs` | The first start of a media helper had the server's whole environment | Low | confirmed, fixed 2026-12-25: the few settings it reads (U3-5) |
| SEC-PFS-201 | mr-mantle `forum/Forum.js` `searchForum` | The search cursor counts matches in help topics the member may not open, so it tells whether a phrase is in them | Medium | confirmed in code, fixed 2026-12-22: a cursor is given only when one more result the reader may open follows (F6-1, S7-2) |
| SEC-PFS-202 | mr-mantle `forum/Forum.js` `bounce`, `messageIds` | A delivery report's whole text goes through a backtracking pattern before its sender is checked. Needs mail-in lists, off by default | Medium | confirmed in code, fixed 2026-12-22: only a mail system's report is read, and a bounded part of it (F6-2, S7-4) |
| SEC-PFS-203 | mr-mantle `forum/Forum.js` `findTopics` | A title word that matches nothing evaluates up to 1,000 topics for one anonymous GET | Low | reported, fixed 2026-12-23: a page for a visitor ends with a cursor after 200 topics, and a batch's titles are read in one query (F6-3) |
| SEC-PFS-204 | mr-mantle `forum/Forum.js` `findTags` | The tag list gives the ids of categories the reader cannot discover | Low | reported, fixed 2026-12-23: only the categories the reader may discover (F6-4, S7-6) |
| SEC-PFS-205 | mr-mantle `forum/ForumLists.js` `hold` | One outside domain can use up a list's day of held mail | Info | reported, fixed 2026-12-24: one sender's domain takes at most half of the day (F6-5) |
| SEC-PFS-206 | mr-mantle `smithy/Smithy.js` `getCommit` | A public commit's checks show the user id and login name of who set them, which is the email address for a public account | Medium | confirmed in code, fixed 2026-12-22: the checks say nothing of the account (F7-1, S9-1) |
| SEC-PFS-207 | mr-mantle `smithy/SmithyIssues.js` | The title of a merge request held for moderation, or refused, shows on the public issue it names | Low | reported, fixed 2026-12-23: only requests the reader may see (F7-3, S9-5) |
| SEC-PFS-208 | mr-mantle `smithy/SmithyAgreements.js` | A group's agreement setting tells how many repositories it has, private ones included; two other lists count or name what the reader may not see | Info | reported, fixed 2026-12-24: the counts and labels are those that the reader may see (F7-4, S9-8) |
| SEC-PFS-209 | mr-mantle `forum/Forum.js` `processInbound` | A member's signed message to someone else, sent on to a list, is posted as theirs: the list is taken from the delivery, and To and Cc are not compared with it. Needs mail-in lists, off by default | Medium | confirmed in code, fixed 2026-12-22: held for a moderator unless To or Cc names the list, by `mantle@forum-inbound-addressed-only` (S7-1) |
| SEC-PFS-210 | mr-mantle `forum/ForumCore.js` | A post with no author counts as an anonymous visitor's own. Whether such posts exist is not known | Low | reported, fixed 2026-12-23: a visitor is the author of nothing (S7-3) |
| SEC-PFS-211 | mr-mantle `forum/Forum.js` `getProfile` | A suspended or expired member still reads profiles shown to members only | Low | reported, fixed 2026-12-23: members by a standing membership (S7-5) |
| SEC-PFS-212 | mr-mantle `forum/ForumCore.js` `site` | A visitor can tell an unpublished site's id from one that does not exist | Low | reported, fixed 2026-12-23: an unpublished site is Not Found to all who may not see it (S8-3) |
| SEC-PFS-213 | mr-mantle `smithy/Smithy.js` `findRefs`; mr-pass `script/SmithyApi.js` | Visitors' comparisons have no limit on how many run at once; the branch list runs one for each branch, and a commit's `.diff` one for each file | Low | reported, fixed 2026-12-23: visitors' comparisons have a share of their own, the branch list spends at most 5 seconds on them, and a `.diff` is one read, refused past 4 MiB (S9-3) |
| SEC-PFS-214 | mr-mantle `smithy/SmithyAgreements.js` `told` | The agreement check's status text names members whose profile is not shown | Low | reported, fixed 2026-12-23: the public handle only (S9-4) |
| SEC-PFS-215 | mr-mantle `smithy/SmithySite.js` `targetViewable` | An old address can redirect a visitor to a private repository's path | Low | reported, fixed 2026-12-23: no redirect to what the visitor may not see (S9-6) |
| SEC-PFS-216 | mr-mantle `smithy/SmithyPipelines.js` | With pipelines off, the API still answers old runs, their commands and failed tests | Info | reported, fixed 2026-12-23: the runs and jobs of a repository with pipelines off are Not Found for all but its Maintainers (S9-7) |
| SEC-PFS-217 | mr-mantle `smithy/SmithyReviews.js` | A group's merge requests are read whole, however many there are, for one page of them | Low | confirmed, fixed 2026-12-23: counted and paged in the database (R1-2) |
| SEC-PFS-218 | mr-mantle `forum/ForumModeration.js` `decideReview` | A site's row is locked before the caller's right is asked (what was left of SEC-PFS-105) | Info | confirmed, fixed 2026-12-23: the right is asked first, then again under the lock (R2-3) |
| SEC-PFS-219 | mr-mantle `forum/Forum.js` `categoryProjection` | A visitor is given a category's policy revision and qualifying sources, which no page shows them | Info | confirmed, fixed 2026-12-23: for signed-in readers only (R2) |
| SEC-PSA-201 | framework `public/Account.js`; mr-mantle `request/SupportPortal.js` `plain` | Backtracking patterns run on anonymous text before any length limit. The tag pattern also stands in `Channels.js`, `SalesIntake.js`, `SalesPortal.js`, `MarketingContent.js` and `ForumCore.js` | Medium | confirmed in code, fixed 2026-12-22: lengths are checked first, and tags are taken out in linear time (F8-1) |
| SEC-PSA-202 | framework `public/Account.js` `requesterKey` | The PASS limits count an IPv6 caller by its full address, not its network | Low | reported, fixed 2026-12-23: an IPv6 caller is counted by its /64 (F8-3, S6-4) |
| SEC-PSA-203 | framework `public/Account.js` `requesterKey` | A wrong client secret is tested without a count outside the REST servlet (rest of SEC-PSA-03) | Low | reported, fixed 2026-12-23: the count goes by what the authority set for a client it verified (S6-3) |
| SEC-PSA-204 | framework `public/Account.js`; `impl/UserServices.xml` | What an administrator closed or corrected on an account does not hold on every way back in | Medium | confirmed, fixed 2026-12-23: what an administrator closed stays closed, and disabling an account or changing its address ends what was mailed (N18b-1, P3a-5) |
| SEC-PSF-201 | mr-pass `service/pass/Account.js` `clearRemoteSession` | Sign-out on a remote frontend keeps the session's guest order links for the next person at that browser | Low | reported, fixed 2026-12-23: the browser's session starts over, as at a local sign-out (F5-4, S6-2) |
| SEC-PSF-202 | `moqui-core/src/script/theme/markup.rs` | The theme check reads comments in `<title>` and `<textarea>`, and by the reader's word CDATA in an `<svg>`, unlike a browser, so markup it refuses can reach a site's pages (threat model I57). The site's CSP stops script and other origins' forms and frames, not a page refresh | Medium | confirmed in code, fixed 2026-12-22: what the two would read differently is refused in each part of a theme; the composed page is not checked (F8-2, S8-1) |
| SEC-PSF-203 | `moqui-core/src/script/theme/markup.rs`, `svg.rs` | A CSS function name written with escapes skips the address check in SVG presentation attributes; the site's CSP stops the load | Low | reported, fixed 2026-12-23: the attributes are checked as CSS, escapes decoded (S8-2) |
| SEC-PSF-204 | mr-pass `screen/Shared/Headers.js` | The page cache rule does not know a dev instance's session cookie | Info | reported, fixed 2026-12-25 (S8-4) |
| SEC-PSF-205 | `mr-mantle` `smithy/SmithyCore.js`, `forum/Forum.js` | A member whom a site's staff suspended or removed kept their roles in Smithy | Medium | confirmed, fixed 2026-12-23: staff's decision counts in Smithy too: pages, REST, git and mail (T5-1) |
| SEC-PSF-206 | `mr-mantle` `forum/Forum.js` `leaveSite` | A suspended member who left the site could join it again | Medium | confirmed, fixed 2026-12-23: leaving keeps the staff's decision (T5b-2) |
| SEC-PSF-207 | `mr-mantle` `smithy/SmithyAgreements.js` | The agreement panel named the account behind a commit's email address | Medium | confirmed, fixed 2026-12-23: it shows the commit's own author name and what is missing (T5-4) |
| SEC-PSF-208 | `mr-mantle` `forum/ForumModeration.js` | A group's Owner could show a post again that the site's staff had removed, or close a report on their own | Low | confirmed, fixed 2026-12-24: staff's removal stands, and nobody decides about their own post (T5-3) |
| SEC-PSF-209 | `mr-mantle` `smithy/SmithyManage.js` | Adding a member showed the name behind a hidden profile | Low | confirmed, fixed 2026-12-24: such a member shows by handle alone (T5-6) |
| SEC-PSF-210 | `mr-mantle` `entity/forum/ForumViews.xml` | A client's account counted as one of the organization's own people | Low | confirmed, fixed 2026-12-24: a holder of `EXTERNAL_USER` does not, and confirms their address by mail (T5b-3) |
| SEC-PSF-211 | `mr-mantle` `party/ExternalAccess.js`, `forum/Forum.js` | Someone taken off a site could go on opening its customer or supplier pages | Low | confirmed, fixed 2026-12-24: the end of a membership ends that access; a suspension does not, and the page says so, decided by the owner (W3-4c) |
| SEC-PSS-201 | mr-mantle `product/ShopCatalog.js` `findProducts`, `getSitemap` | The product list searches by text without the shop search limit | Low | reported, fixed 2026-12-23: a list with a query counts as a search, and the sitemap is kept a minute (F5-1, S6-5) |
| SEC-PSS-202 | mr-mantle `order/ShopCheckout.js` | Guest checkout calls the carrier and tax services with only the cart lookup limit | Low | reported, fixed 2026-12-23: the steps that ask a carrier or the tax service count against `mantle@shop-delivery-calls`, 120 in ten minutes (F5-2, S6-6) |
| SEC-PSS-203 | mr-mantle `product/ShopCatalog.js` `getCategory` | A category outside the browse tree can be read by its id | Info | reported, fixed 2026-12-24: a category with no public product in or below it is not available (F5-3) |
| SEC-PSS-204 | mr-mantle `order/ShopCheckout.js` `requireCartWrite` | Checkout steps read the checkout's status without a lock, so one can land after the submit and change the shopper's own order. Whether a later step refuses it is not settled | Low | confirmed, fixed 2026-12-23: each step holds the order's lock. Two calls at once were not tested (S6-1) |
| SEC-PSS-205 | mr-mantle `order/ShopCart.js` | Attaching a guest cart at sign-in does not ask whether its payment is in progress | Info | reported, fixed 2026-12-24: it asks, and answers that a checkout is in progress (S6-7) |
| SEC-PSS-206 | mr-mantle `order/ShopCheckout.js` | The count of free guest orders takes a tagged address as a new one | Info | reported, fixed 2026-12-24: the orders of one visitor are counted too (S6-8) |
| SEC-PSS-207 | `mr-mantle` `party/ExternalAccess.js` | Staff could not end an outside contact's access to a customer's or supplier's portal pages | Medium | confirmed, fixed 2026-12-23: End access is on the customer's, the supplier's and the contact's page, and access ends with the relationship (T5b-1, P3b-1) |
| SEC-RTE-201 | `moqui-core/src/telemetry/browser.rs` | What a browser sends as telemetry was cleaned in one of the two spellings that are read | Medium | confirmed, fixed 2026-12-30: one rule finds a name for the cleaning and for the reading, at every level (F-4631a9466e) |
| SEC-RTE-202 | `moqui-core/src/screen/saved_finds.rs` | A saved find opened by its id for anyone who may open the screen | Medium | confirmed, fixed 2026-12-30: one that a request names is applied when it is the user's own or a group's of theirs, and the page says when it is not; the server's own renders name theirs apart (F-abc30e320d) |
| SEC-SCR-201 | `moqui-core/src/script/oxide/convert.rs` | An array's claimed `length` sizes an allocation, so a script can ask for all the memory in one line | Low | fixed |
| SEC-SCR-202 | `moqui-lib/src/barcode.rs` | The text under a barcode was compiled as part of the label's page | High | confirmed, fixed 2026-12-23: it is encoded so that it stays text (B2b-3) |
| SEC-SCR-203 | `moqui-lib/src/safe_html.rs`; the HTML parser | Some HTML cost far more to parse than its size | Medium | confirmed, fixed 2026-12-23: every text for the parser is bounded in one place first (N4-1) |
| SEC-SCR-204 | `moqui-core/src/user/session.rs`, `cluster/conditional.rs`, `script/host/cache.rs` | A try or a preview in the sim could change sessions, rows and cached values of the live server | Medium | confirmed, fixed 2026-12-23: raw statements ask the sim in one place, and the cache a try changes is a copy (N5-1, N5-2, N5-3) |
| SEC-SCR-205 | `moqui-lib/src/pim/` | Some contact and calendar files take far more work and memory than their size | Medium | confirmed, fixed 2026-12-23: read in one pass, with a bound on what is copied (N14-1, N14-2) |
| SEC-SCR-206 | our fork of quickjs-oxide, `builtins/` | The time and memory limits of a script do not hold inside some built-in functions | Medium | confirmed, fixed 2026-12-23: their loops count as the script's own do (N24-1) |
| SEC-SCR-207 | `moqui-core/src/context/resource.rs` | The hold on proposed code was not asked for every way of reading another storage | Low | confirmed, fixed 2026-12-23: it is asked where the storage is found, so by every use (N4-2) |
| SEC-SCR-208 | `moqui-lib/src/html_md.rs` | A web page kept as a note is measured only after it is converted, and may leave HTML in the note | Low | confirmed, fixed 2026-12-23: the limit holds while it is converted, and the note has no HTML (N14-3, N14-4) |
| SEC-SCR-209 | framework `XmlActions.js`; five lists of mr-marble | A list that leaves out a cost for who may not see it could still be searched and sorted by it | Low | confirmed, fixed 2026-12-25: `skip-fields` and `default-order-by` may be expressions, as the lists had them |
| SEC-SCR-210 | `moqui-core/src/script/host/sqlite.rs` | An SQLite file's own expressions could hold a thread past its time | Low | confirmed, fixed 2026-12-25: columns worked out when read are left out and named, and an answer's bytes are bounded (X1-5) |
| SEC-SCR-211 | `moqui-core/src/script/oxide/convert.rs`, `script/host/tools.rs`; `moqui-lib/src/object.rs` | Data from a request could pass in a script as one of the host's own objects | High | confirmed, fixed 2026-12-30: only host code makes the mark of such an object, which no text or JSON can hold, and parameters from outside are read without its key (X-0f313af0b1) |
| SEC-SUP-201 | `scripts/moq/release.sh` | `release-archives` packs a component that is no git clone, and does not check the GPL helper, so an archive can hold what no tag names | Medium | fixed: it refuses both |
| SEC-SUP-202 | `ci.xml`, `scripts/moq/` | The release pipeline builds the tag of mr-moqui with whatever the add-ons' and the helper's `master` holds then | Medium | fixed: all at the tag |
| SEC-SUP-203 | `scripts/moq/release.sh`, [Downloads](../docs/Downloads.md) | A download has a checksum from the page it came from and no signature, so who can change one can change both | Medium | fixed: `--sign`, `--check` and how to verify. **Holds once** the owner's public key is in `docs/release-signers` |
| SEC-SUP-204 | `runtime/conf/MoquiDevConf.xml` | The development conf served the demo accounts to the whole network | High | confirmed, fixed 2026-12-23: HTTPS listens on the machine itself, unless `http_bind` says otherwise (N17-2) |
| SEC-SUP-205 | `scripts/moq/release.sh` | A release's archives could take in components and files that its readiness check does not look at | Medium | confirmed, fixed 2026-12-23: one that is not listed stops the release and is named (N17-1) |
| SEC-SUP-206 | `scripts/moq/archive.sh` | An archive made without data could still hold some of the instance's data | Medium | confirmed, fixed 2026-12-23: hosted repositories and terminal recordings are left out too (N17-3) |
| SEC-SUP-207 | `moqui-release/src/advisories.rs`; `SECURITY.md` | The GPL helper's crates are in no advisory check | Low | confirmed, fixed 2026-12-23: they are checked with the others, and `SECURITY.md` says that FFmpeg and its codecs are in no check (N17-4) |
| SEC-SUP-208 | `podman/entrypoint.sh` | The container's start changed the owner of whatever a name in the data volume pointed to | Low | confirmed, fixed 2026-12-24: it follows no link, and a file it cannot use stops the start with a message (G4b-2) |
| SEC-SUP-209 | `systemd/moqui-browser-worker.service` | The browser worker's unit named a runtime folder that the packages do not have, so the server's files stayed readable to it | Low | confirmed, fixed 2026-12-24: the unit sees the program alone, with the limits of the server's own unit. To be checked on a Linux host (U5-5) |
| SEC-TLS-201 | `moqui-core/src/telemetry/received.rs`, `ingest.rs` | The stores of received metrics are capped by a count of series for all senders, not by size, and record before the queue accepts, so one ingest key can grow memory and shut others' new series out | Medium | confirmed in code, fixed 2026-12-22: bounded in bytes too, shared by the senders, and only what the queue took is counted (F10-1) |
| SEC-TLS-202 | `moqui-host/src/http/serve.rs` `h2_answer` | A gRPC telemetry call on the HTTPS listener has no time limit while it holds a shared permit | Low | reported, fixed 2026-12-23: a call waits as long as on the gRPC listener's own port (F10-5) |
| SEC-TLS-203 | `moqui-host/src/http.rs` `status_allowed` | Behind a proxy on the same machine, `/health` and `/metrics` answer everyone until `client-ip-header` is set | Low | reported, fixed 2026-12-23: a request a local proxy passed on without a believed header is answered 404, on `/status` too (SEC-WEB-224) (F10-6) |
| SEC-TLS-204 | `moqui-report/src/annotations.rs` | An ingest key can write a release or a marker in another sender's name | Info | reported, fixed 2026-12-25: an instance writes in its own name alone (F10-8) |
| SEC-TLS-205 | `moqui-collab/src/nesting.rs`; our fork of yrs | The numbers in a co-editing update were not all checked before the library added them up, which could end the server | High | confirmed, fixed 2026-12-23: an update whose numbers do not fit is refused, by our check and in the fork (G3-1) |
| SEC-TLS-206 | tools `Tools/Data/Grid.qvue`, the SQL result grid | The data grid and the SQL result grid put stored text into the page as HTML | High | confirmed, fixed 2026-12-23: a value is shown as text (Zc-1) |
| SEC-TLS-207 | `moqui-collab/src/markdown.rs` | A co-edited page's text could be written out far larger than the page | Medium | confirmed, fixed 2026-12-23: the text has a largest size, and a version past it is refused with the reason (G3-2) |
| SEC-TLS-208 | `moqui-collab/src/markdown.rs` | Writing one page's text could hold up every open document of the server | Medium | confirmed, fixed 2026-12-23: the work grows with the text alone, and each round of writing has a time after which the next goes on (G3-3) |
| SEC-TLS-209 | `moqui-calc/src/upload.rs`; our fork of IronCalc | The time limit of a workbook's calculation did not hold in every place | Medium | confirmed, fixed 2026-12-23: an upload is calculated by its room, within `calc@max-ms`, and conditional formats and matrix functions keep to the same time (G3-5, X1-3) |
| SEC-TLS-210 | our fork of IronCalc, `functions/` | A formula's limits are for each list it makes, not for all it holds at once, and one function does not ask them | Medium | confirmed, fixed 2026-12-23: all that a calculation holds counts (N24-2, N24-4) |
| SEC-TLS-211 | our fork of IronCalc, `xlsx/src/import/drawings.rs` | A chart of a workbook is read and kept again for each drawing that names it | Medium | confirmed, fixed 2026-12-23: kept once (N24-3) |
| SEC-TLS-212 | `moqui-lib/src/geo/overlay/` | Reading some map files took work far beyond their size | Medium | confirmed, fixed 2026-12-23: a file is read a feature at a time, and what it leaves out counts toward a limit (G5a-1, G5c-1, G5c-2) |
| SEC-TLS-213 | `moqui-lib/src/geo/simplify.rs`, `tiles.rs` | Preparing a large overlay could hold a job worker for long and did not hear a cancel | Medium | confirmed, fixed 2026-12-23: the work is limited by the length of a line, a cancel is heard, and one job leaves a worker for the others (G5c-4) |
| SEC-TLS-214 | `moqui-lib/src/geo/overlay.rs` | Reading an overlay took many times the file's size in memory | Medium | confirmed, fixed 2026-12-23: features are kept compactly, and large files are read in turns (G5c-5) |
| SEC-TLS-215 | `moqui-tools/src/etl/access.rs`, `mapping.rs` | The rules on what an ETL mapping may call did not know every way a service's name is written | Medium | confirmed, fixed 2026-12-23: the name is made one before the rules are asked (G7a-2) |
| SEC-TLS-216 | tools `Tools/Data/Snapshots.xml` | A full snapshot could be downloaded without the permission it takes to make one | Medium | confirmed, fixed 2026-12-23: a file's name says whether it is full, and a full one needs `ADMIN_BACKUP_DOWNLOAD` (G7b-8, Zb-1) |
| SEC-TLS-217 | `moqui-report/src/business.rs` | Who keeps a saved dataset may change parts of a report document that they did not add | Medium | confirmed, fixed 2026-12-23: what a dataset added is known by its document too (N6-1) |
| SEC-TLS-218 | `moqui-calc/src/room.rs`; our fork of IronCalc | A calculation that failed inside the engine left its open workbook unusable | Low | confirmed, fixed 2026-12-23: the room is opened anew from what was saved, and the engine ends the calculation cleanly (N24-6) |
| SEC-TLS-219 | `moqui-host/src/notws/calc.rs` | A viewer's place in a workbook is sent to all other viewers with no rate | Low | confirmed, fixed 2026-12-23: the latest place goes out at intervals (N11b-5) |
| SEC-TLS-220 | framework `entity/Security.eecas.xml`; `impl/BackupDestination.js` | The rule on changing where backups go did not watch the host key or the private network rule | Low | confirmed, fixed 2026-12-23: both are watched as the address is (N3b-3) |
| SEC-TLS-221 | `moqui-report/src/recovery/execute.rs` | Recovery calls that may go to internal addresses are not held to the deployer's list of hosts | Low | confirmed, fixed 2026-12-23: they are (N6-2) |
| SEC-TLS-222 | `moqui-host/src/http.rs` | Which requests are traced may follow a value that an anonymous caller sends | Low | confirmed, fixed 2026-12-23: it goes by a key that no caller knows (N6-3) |
| SEC-TLS-223 | `moqui-collab/src/board.rs` | On a board, a changed value under a key that the board has already was not checked as a new one is | Low | confirmed, fixed 2026-12-24: each element that an update adds or changes is checked (found in the review of a fix) |
| SEC-TLS-224 | `tools/screen/Tools/Database/SpeedTest.xml` | The database speed test ran when its page was opened, with any number of calls | Low | confirmed, fixed 2026-12-23: it runs on its button alone, for a bounded number of calls (Zc-4) |
| SEC-TLS-225 | `moqui-tools/src/sql.rs` | Explain Analyze did not ask all that a run of the same statement asks | Low | confirmed, fixed 2026-12-24: a read has the refusals of a read-only run, a change is refused over a mesh, and a refusal is on the audit log (G7a-3) |
| SEC-TLS-226 | `moqui-collab/src/board.rs`, `src/lib.rs` | A whiteboard with very many image entries made each further change slow for everybody | Low | confirmed, fixed 2026-12-25: a change is checked for what it adds, off the socket's thread, and the entries are bounded (G3-4) |
| SEC-TLS-227 | `moqui-maps/src/parquet/meta.rs` | A small Parquet file could take much memory by its lists of parts | Low | confirmed, fixed 2026-12-25: row groups, column chunks and pages have limits (G5a-2) |
| SEC-TLS-228 | `moqui-lib/src/geo/overlay/gml.rs` | A deeply nested GML file took very long to read | Low | confirmed, fixed 2026-12-25: in time by its size (G5c-3) |
| SEC-TLS-229 | `moqui-lib/src/geo/proj.rs` | A projection's name could end the reading of a map file with a panic | Low | confirmed, fixed 2026-12-25: such a name is none of a UTM zone (G5c-6) |
| SEC-TLS-230 | `moqui-tools/src/maps_extract.rs` | A map archive that lists one place with two lengths could end an extract, or mix its tiles | Low | confirmed, fixed 2026-12-25: it is refused (G5c-7) |
| SEC-TLS-231 | `moqui-calc/src/room.rs` `frame` | A range of a CalcGrid sheet read as a table was limited in rows and not in columns | Medium | confirmed, fixed 2026-12-30: it is cut to the used area and holds at most 500,000 cells (F-db48c8bb41) |
| SEC-TLS-232 | `moqui-calc/src/charts.rs`, `room.rs` | The charts of a CalcGrid document, their series and the points they read had no limit in all | Medium | confirmed, fixed 2026-12-30: a document has at most 100 charts of 100 series, which read 200,000 points in all; an author is told as a document opens with fewer (F-af5d396792, X-60173be859) |
| SEC-WEB-201 | `moqui-host/src/guard.rs` | A production server reached directly has no limit for each client, on sign-ins or requests, and nothing says so: three proofs failed on `MoquiDemoConf.xml` | Medium | fixed: a warning at start, an item under Needs attention, on in `MoquiDemoConf.xml` (decision 18) |
| SEC-WEB-202 | `moqui-core/src/web/address.rs` | With `client-ip-header` set and no `trusted-proxies`, any caller names itself loopback, which no limit counts | Low | fixed: a peer elsewhere cannot name a loopback address |
| SEC-WEB-205 | `moqui-host/src/guard.rs` `client_of`, `http.rs` `forwarded` | The guard reads the first line of the client address header and the handlers join them all. Holds if the proxy adds a line of its own | Medium | confirmed, fixed 2026-12-22: every reader takes the header's lines as one list (F1-1, S1-3) |
| SEC-WEB-206 | the same, and `http.rs` `header_map` | A forwarding header with a byte that is not ASCII counts as absent, so the client counts as the proxy. Holds if the proxy appends and passes such bytes | Medium | confirmed, fixed 2026-12-22: such a header is there, and a client it does not name counts as no machine's address (F1-2) |
| SEC-WEB-207 | `moqui-host/src/http/serve.rs` `h2_answer` | A gRPC call on the HTTPS listener passes no web protection check | Low | confirmed, fixed 2026-12-23: a call passes the checks of any request first (F1-3, S1-4) |
| SEC-WEB-208 | webroot `ProxyServlet.js` | The search and dashboard proxies pass on this server's own key and session token names | Low | reported, fixed 2026-12-23: the server's own names are taken out of the headers, the query and the Referer (F1-5) |
| SEC-WEB-209 | `moqui-core/src/screen/static_files.rs` | On Windows a trailing dot or space may pass the blocked file types | Low | not confirmed (needs Windows); fixed 2026-12-23: a name that ends in a dot or a space is refused on every platform (F1-6) |
| SEC-WEB-210 | `moqui-host/src/http/serve.rs` | An HTTP/2 stream its client resets leaves the connection counted as busy | Info | reported, fixed 2026-12-24: the stream is counted out however it ends (F1-4) |
| SEC-WEB-211 | `moqui-core/src/user/login.rs` `old_password_ok` | A password change does not check the account's `ipAllowed` | Low | reported, fixed 2026-12-23: asked as at a sign-in (F2-2) |
| SEC-WEB-212 | `moqui-core/src/screen/mod.rs` `authenticate` | Sign-in names are taken from a link's query, so a link can sign a visitor in to the sender's account | Low | reported, fixed 2026-12-23: from the request's body only (F2-3) |
| SEC-WEB-213 | framework `UserServices.xml` `update#Password` | A mailed reset password and a second-factor code sign in without the password being changed | Low | reported, fixed 2026-12-23: one marker of what the session proved; a reset password leads to a password change only (F2-4, S2-3) |
| SEC-WEB-214 | framework `UserServices.xml` `reset#Password` | Anyone can replace an account's mailed reset password every five minutes | Low | reported, fixed 2026-12-23: each mailed password stays good for its own time, three at most (F2-5) |
| SEC-WEB-215 | `moqui-core/src/user/session.rs` `end_sessions_using` | A session waiting for its second factor outlives a password change | Low | reported, fixed 2026-12-23: the marker ends with the password it was made on, and after ten minutes (F2-6, S2-4) |
| SEC-WEB-216 | framework `UserServices.xml` `send#ExternalAuthcCode` | A session waiting for its second factor reads the whole address or number, and has no hourly limit on codes | Info | reported, fixed 2026-12-25: masked until the sign-in is finished (F2-7) |
| SEC-WEB-217 | `moqui-host/src/shed.rs` `select_targets` | Load shedding turns away known clients before a new one that caused the load | Low | reported, fixed 2026-12-23: all of a new client's traffic counts as growth (F10-2) |
| SEC-WEB-218 | `moqui-core/src/screen/cache.rs`, `url.rs` `resolve_with` | The cache of resolved paths is limited by count, not size, and is filled before sign-in with the caller's whole path | Medium | confirmed in code, fixed 2026-12-22: a path with parameters of its own or a long one is not kept (S1-2) |
| SEC-WEB-220 | `moqui-core/src/service/user_keys.rs`, `user/session.rs` | A cookie session begun with an unscoped login key goes on after the key is revoked or ends | Low | reported, fixed 2026-12-23: it ends with the key, at the session's next request; a socket already open goes on until then (S2-5) |
| SEC-WEB-221 | mr-boss `Admin/Users/UserDetail.xml` | Login as writes a log line but no audit row | Info | reported, fixed 2026-12-25: it writes the row that Tools writes (S2-6) |
| SEC-WEB-223 | `moqui-core/src/screen/render.rs` `save_parameters` | A request another site started can change the signed-in user's saved screen parameters | Low | confirmed, fixed 2026-12-23: such a request saves nothing (R2-2) |
| SEC-WEB-224 | webroot `webroot.xml` `status` | Behind a proxy on the same machine, `/status` answers everyone until `client-ip-header` is set, as `/health` did (SEC-TLS-203) | Low | fixed 2026-12-23: `/status` answers by the rule of `/health` and `/metrics`, one function for the three (`moqui-core/src/web/status.rs`), and others get 404 |
| SEC-WEB-225 | tools `System/Security/UserAccount/UserAccountDetail/VerifyTotp.xml` | The page that shows an authenticator's QR code put a value of its address into the page as HTML | High | confirmed, fixed 2026-12-23: the page draws the code itself and shows only what the service answers (S1-1) |
| SEC-WEB-226 | `moqui-core/src/screen/` | A session had no limit on the size of what it keeps | Medium | confirmed, fixed 2026-12-23: bounded for each value and in all (N1-1, N1-2) |
| SEC-WEB-227 | `moqui-core/src/user/login.rs` | While a right password still waited for its second factor, the session it was sent in could count as the person's | Low | confirmed, fixed 2026-12-23: nobody new is signed in until the second factor is given, and another user of the session is signed out (N1-3) |
| SEC-WEB-228 | `moqui-core/src/user/session.rs` | On several servers, the end of a user's sessions could miss one that another server had not written yet, and an ended one could be written back | Low | confirmed, fixed 2026-12-23: the other servers are told whose sessions end, and an ended session is not written again (N1-4, N1-5) |
| SEC-WEB-229 | `moqui-core/src/web/status.rs` | Where `status-ips` names a proxy, the status pages answered whoever came through it | Low | confirmed, fixed 2026-12-23: a request with a forwarding header is never taken as the proxy's own (N1-6) |
| SEC-WEB-230 | `moqui-core/src/user/password.rs`, `login.rs` | After the password hash's cost was raised, the time of a refusal told whether an account with an older hash exists | Low | confirmed, fixed 2026-12-24: the difference is spent too (R-3l-F3) |

Improved the same day, with no numbers: the Login, second factor and error screens (sign-in goes by the service's own
answer, and what a page is given is encoded), and scheduled screens, which render with their user's own access. Their
tests are `screen/tests/authc.rs`, `user/system_tests.rs`, `ScheduledScreen.spec.js` and `SecurityHeaders.spec.js`.

### SEC-OUT-201: ending a process group could end every process of the user

**High, fixed 2026-12-20** (mr-moqui `d21b12cd8`, `6131c5c54`). Four places ran `kill -KILL -<group>`. The `kill` of
procps-ng 4.0.4, before Debian's 4.0.4-8, misreads the group as an option and signals `-<its first digit>`: for a group
whose number starts with 1, every process the user has. On Ubuntu 24.04 the first PDF's browser to close could take the
server down, and the CI runner did it as root after a step.

- **Holds if:** the host's `kill` is that build. Debian 13 ships 4.0.4-9, so the project's demo server was not open to it.
- **Fix:** the group is signalled by `kill(2)`, with no program between.
- **Re-check:** `ending_a_group_leaves_the_users_other_processes` (moqui-git).

### Organization filter rules

The organization filter limits people to the records of their own organizations. Many kinds of record have no
organization of their own: the lines of a shipment, the messages of a case, the tasks of a project. Each service
checked these itself. The owner decided to give them a rule in the filter too, before 0.1.0, and they are built
(2026-12-24):

- **Whoever finds a record finds what belongs to it**, in lists, views, reports and the data tools alike. The
  entity says by which record (`relationship@filter-through`). The other kinds have a rule of their own: work, weeks, requests and cases, people's records, rates, shipments, contact books and public sites.
- **Writes are held as finds are.** A write outside the filters of the user's grant is refused by default
  (`write-filters`).
- **Every entity of Mantle has a rule or a written reason why it has none.** A test fails for a new one with neither.
- **One set of rules for both apps:** Marble's set includes Mantle's.
- **The rules stand behind the checks of the services** and do not take their place. A service that has to work past
  them checks the user first.

What each kind of record goes by is in [Attack-Surface-Data](../docs/security/Attack-Surface-Data.md#entity-authorization-and-row-filters).
What an existing installation loads and looks for first is in
[Run-Deploy](../docs/Run-Deploy.md#what-an-existing-installation-loads-and-looks-for-first), and what the owner decided
with them is under [Closed leads](#closed-leads). Two findings of the reading are closed by this work and the work
beside it, and have their rows above (SEC-BAP-213, SEC-COM-253).

### Open Low findings

The entries of [Security-Review2-Low](Security-Review2-Low.md) that do not say `fixed` or `accepted`, from the outside scan checked on 2026-12-29
and the reviews of its fixes. Of this
review's own, none: the 171 that were open on December 24 were taken up in 16 batches, each read by agents that did not write it, and
have their rows above, but for a row that needs more time before it is public.

### Info findings of December 23

122 findings were Info: a sentence in the documentation, a small limit, or something that is so by design. Each was read
again on December 24: about 80 were worth a fix or a sentence and have it, or were found done, and about 40 are closed, as by
design, not reached by anything, or not worth their change. Six ranked as Low and were fixed with the Low ones. What an
administrator may want to know:

- After a restore, credentials that were ended since the backup work again. Who restores ends them again, with `moqui
  operator end-links` and the accounts' own page (P3a-7, P3c-4). A restore names the database a bundle is of, and warns
  when it is another (K1a-11).
- Where a system cannot hold the media helper in its sandbox, the helper still counts as ready, and its readiness says
  what is missing. `media@require-sandbox` makes it refuse instead (U3-4).
- By design, and documented: an administrator switches self-approval on for production and procedures (B2c-2), opening
  balances are entered by one person (T1b-6), and an Android build with no Firebase takes the push service that the
  phone has (X3-5).

### Closed leads

Read again and closed, so that a tool's next report of them is not a new question.

- **Mistaken, or nothing to change:** the POP3 reader's size (bounded in `inbound.rs`, SEC-MAIL-85). `SharedLocation/read` with no
  session token (a route token and a secret in the body stand in for it). The transitions `exportCsv` (writes nothing) and
  `exportMembers` (writes its audit record), which are read-only as marked. `sendUrl` and the sender's expansion (entity
  rules guard them). `ring`, which is in the lock and never built. The community Semgrep rules' 2,507 findings, none of
  which was a fault.
- **Accepted:** demo data loads only when all data is asked for (as SEC-BOS-09). GitHub's actions and the base images named
  by tag, not digest (the token is read-only and there are no secrets). The legacy DES field cipher, which reads old data. OpenSearch
  with no login on its compose file's private network. The size of a DevTools pipe message from the server's own browser.
- **Superseded:** SEC-BOS-02, -94, -140 and SEC-BAP-86, by the owner's decision of 2026-12-18 that an app's administrator with
  no organization active reaches every internal one.
- **Not security, fixed:** 668 Chinese messages had a translated text inside a `${}` expression, so the framework
  refused them and showed the English (mr-l10n).

From the reading of December 23:

- **Mistaken, or nothing to change:** a store editor who binds a shipping gateway of another organization (gateways
  serve every organization by decision, SEC-PSS-83; T2c-1). An author who sets another author's unsaved changes aside
  in a shared document (decided so; G3-6). An order line's change on a way that skips the order's rules (the rules
  hold there; T2-9).
- **Accepted:** the older form of the seal's file, opened with the recovery shares (K1a-5). A hire that does not ask
  whether the applicant works for another organization (B1b-5); the groups that a hire gives do ask. A commit that
  names a task is listed on it, whatever its project (T3-11). They are closed in the table.
- **Kept by the owner's decision:** either project's manager approves the whole week of a contractor who belongs to no
  organization. "Login as" in BOSS wrote no audit row until December 25 (SEC-WEB-221). Several payments to one
  payee on one day are not added up for the amount that needs a second person. A phone number that passes to another
  person keeps a trunk that others use, with a warning to the administrator.
- **Changed by the owner's decision, with no finding:**
  - A refund by hand takes the payment edit permission, and raising or removing the amount above which a payment needs
    a second person takes `ACCOUNTING_SELF_APPROVAL`.
  - Two organizations that share a customer see what the other recorded, but not identification numbers. Those who
    sell to or buy from a shared party correct its name, details and contact information, if it has no account and no
    other role.
  - A task is moved only by its project's team.
  - A support case's internal notes show, in Commons and in Marble too, to who may open the case, to the case's
    assignee and to its queue's service team. In a restricted queue being the assignee is not enough. Commerce shows
    none.
  - A password change ends the account's other sign-ins unless the person says otherwise.
  - Demo data on a production server warns and asks. The development and load test configurations answer HTTPS on the
    machine itself.
  - The capability bundles of payroll, treasury, HR and cases are given by access administrators.
  - `media@require-sandbox` refuses to convert media where the kernel cannot hold the helper; it is off by default.
  - A changed Docker host holds back only the password rotations that use it.
- **Built with the organization filter rules, by the owner's decision:** a task or event open to "all users" is open
  to those of its organization. Work that belongs to no project and no organization shows to the people on it.
  Statuses, flows and labels that all organizations share are changed only by a Projects administrator who is not
  limited to one. An agent may hand a part of a case, or a follow-up of it, to another team's queue in the case's own
  organization. A public site belongs to an organization, and its operators administer the sites of their own.
- **Not security, fixed:** a contacts sync dropped a whole address book when the server's list left it out once.

## After the release

- A baseline of the known findings (accepted, kept by decision, deferred) so that a later review reports only what
  is new. It is kept in the repository (decision 15): what it holds is already public in the two registers. A
  finding made after 0.1.0 joins it only once it is public under SECURITY.md.
- A review of each change, bounded and read-only, on the files the change touches and their callers. It reports only
  and never blocks a merge (decision 10). On the project's own pipeline it is a job in `ci.xml`'s `check` pipeline,
  made by the method of this plan and not with the skill's scripts (decision 4). Its report is written where only the
  maintainers read it, and the public log shows only that the review ran (decision 14).
- The entry point table of pass P1 and the limits table of pass P4 regenerated in the pipeline, so a new route with
  a missing control shows as a diff.
- `cargo deny` with advisories in the `check` pipeline (decision 7), and the checks [Release-Checks](Release-Checks.md) plans for
  Chromium and the pinned engines.
- From 0.1.0, new findings follow [SECURITY.md](../SECURITY.md): reported privately to the Board.
