# Security review, round 2

> **Status 2026-12-23: under way.** Done: phase 0's threat model, phase 1, and the scripted parts of units E1 to E5 and E7
> and of passes P1, P2, P4, P5 and P6, in three runs of December 20 and 21 ([Coverage](#coverage)). They found one High (fixed
> the day it was found), 8 Medium and 7 Low, all fixed ([Findings by area](#findings-by-area)). Not done: the reading units,
> the carried-over units, passes P3 and P7 to P9, and the final pin ([What is left](#what-is-left)). The runs' reports,
> tables and scripts are in [mr-moqui-info](https://github.com/moqui/mr-moqui-info/tree/master/security-review2).
>
> The reading of the anonymous surface (pass P1, the release gate) was done on December 22 and 23, in four waves: fifteen
> readers by component, nine by an attacker's route, and two for the 95 entries that a first or second reading had only
> sampled. Each of the 590 entries was read whole or traced in both readings. The High, Medium
> and Low findings are fixed; 22 Info are open. The final pin and the check of every entry come just before the release.
>
> Status 2026-12-15, when it was written: a plan, not started. It was written from a gap analysis of [Security-Review](archive/Security-Review.md)
> (round 1, archived 2026-11-27) against Cloudflare's security-audit-skill (https://github.com/cloudflare/security-audit-skill,
> commit `8304034`), from a measure of what changed in the code since round 1 read it, and from the security items of this
> week's three reviews ([Redundancy](proposals/Redundancy-Review.md), [Gotcha](proposals/Gotcha-Review.md),
> [Easy wins](proposals/Easy-Wins-Review.md)). Nothing was run and no code was changed to write it. The owner decided its
> open points on 2026-12-15, ten and then five more that the first ten left ([Decisions](#decisions)), and the plan below
> agrees with all fifteen. Nothing is left for the owner to decide before it starts.
>
> Big-Reviews1's security items were fixed on 2026-12-16; [check first](#state-after-the-fix-pass-of-december-16) says where each row stands.
>
> Order, decided 2026-12-16: [Big-Reviews1](Big-Reviews1.md) goes first. It fixes the items of [check first](#check-first)
> that the two share, and this review pins its commits after it. That pass read the items again on 2026-12-16, and its
> [section 3](Big-Reviews1.md#3-step-2-access) says which rows to close, lower or add.

This is the plan for the last security review before 0.1.0. It keeps round 1's terms so the two documents read as one
record: the same areas and finding ids (`SEC-<AREA>-<nn>`), the same severity scale and status values, the same report
form, units cut by exposure, a lead's Re-check, fixes in batches each with its regression test, and the same closing
sections (coverage, found sound, what is left, counts, findings by area). What it adds comes from the gap analysis: a
threat model the owner writes, a second check of every finding, nine passes that cut across the units, a unit group for
the build and the release, and checks that run something. Its scope is the whole release set, seven repositories: the
five round 1 read, mr-l10n and mr-gpl-helper. (It was nine: mr-home and mr-three have since left the 0.1 series, so
unit E8 is dropped.)

"Round 1" here means the whole of Security-Review: its three rounds of reading, the findings the proofs added, and its
fixes. Inside this plan the cross-cutting steps are called passes (P1 to P9), so "round 3" keeps meaning round 1's third
round of reading and its units A1 to D15.

Sections: [what was read](#what-was-read) · [gap analysis](#gap-analysis) · [what changed since round 1](#what-changed-since-round-1) ·
[method](#method) · [units](#units) · [passes](#passes) · [check first](#check-first) · [round 1's remainders](#round-1s-remainders) ·
[severity, status and ids](#severity-status-and-ids) · [order of work](#order-of-work) · [decisions](#decisions) ·
[coverage](#coverage) · [found sound](#found-sound) · [what is left](#what-is-left) · [counts](#counts) ·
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
| E8 (dropped 2026-12-22, out of the 0.1 series) | mr-home and mr-three, whole (31 files, plans and demo data): what each `PlansWikiDemoData.xml` loads and who can read it, mr-three's seven agent cast files (`mod/cast/*/AGENT.md`) read as agent configuration a component supplies, the SVG and images, the component files | Small, but agent instructions and seed data ship with the release |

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
[Big-Reviews1, section 7](Big-Reviews1.md#7-step-6-joins) has the list that holds. EW:C2-1 takes the raw editor away and
EW:C2-6 is the missing revoke screen, so both go ahead.

### State after the fix pass of December 16

Big-Reviews1's security items and the rows of the table above were fixed on 2026-12-16, in batches each reviewed by a
second agent before it landed, with a spec that failed first for each fault ([Big-Reviews1](Big-Reviews1.md) has the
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
| G:A2-1, -2 | **Fixed in part.** A guard's refusal stands (1.2) and `ignore-error` takes back only its own errors. The `optional` call (Big-Reviews1 4.6) is not built | mr-moqui eef50202b |
| R:A2 | **Fixed.** The framework's and the apps' refusals are 4xx, an entity ECA's included; `unmarked-refusal` is a lint error in every component | mr-moqui 06ad27032, 2f2874785, 8e472b1be, 91e895cac; mr-boss 0b98998d; mr-mantle 5f0d294a |
| R:A4 | **Fixed.** Rspamd, SSO, printers and the load runner are guarded against link-local and metadata addresses, and MySQL under verify-full checks each address it connects to; the other hand-built clients are listed with why no guard applies | mr-moqui f09d16a05, 0bf3c9606, 7bf522701, 66452440a, 67e3cb225 |
| R:B2-9 | **Low, fixed.** Forum, avatar, import and theme files are checked by their bytes (`PortalMedia.js`) | mr-mantle f3192449, 4253c8d0; mr-pass 413629e, 012c6ad |
| G:C-7 | **Open.** LIKE escaping is Big-Reviews1 4.2, a find operator change; no injection | |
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
| E1 | rc2 | Scripts done: no advisory in the four lock files and the desktop app's | `ring` and the build scripts read; the licenses check over the whole graph |
| E2 | rc2 | Scripts done: no npm advisory (656 packages); the 49 webroot libraries rebuilt and match | Gradle resolved (no Android SDK there), and a Gradle lock |
| E3, E4 | rc2 | Read by script and by hand: 10 Medium leads, fixed below or closed | |
| E5 | chunk 3 | Inventory done: 864 `unsafe` sites, the server's 20 exactly the reviewed list | Reading the 37 client and 13 desktop patch sites, the MySQL driver's `transmute`; fuzzing |
| E6 | rc2 | Advisories only: none | The reading |
| E7 | rc2 | The scan done: 74,547 messages, no markup, script or link added | The sensitive messages compared with the English |
| P1 | chunk 2; mr-moqui `6098c8331` | The table done: 3,734 screens, 13,231 transitions, 1,792 other entries. The anonymous ones, 590, were read twice, each whole or traced in both readings (the release gate): 495 at `6098c8331`, and the other 95 at `536ca487d` | The peers compared; what changed since, at the final pin |
| P2 | chunk 2 | The corpus done: 222 requests from loopback and from another address, no bypass, no traversal | The reading of each pair of readers |
| P4 | chunk 3 | The table done: 4,012 bounds; no reader is unbounded on an anonymous path | The PDF, media, ML and audio parsers |
| P5 | chunk 3 | 202 High and Medium rows of round 1 in 24 shapes, searched for over the tree: no variant an anonymous caller reaches; 12 of the 13 second-path fixes hold and the owner superseded the 13th | Four shapes to triage; the 246 security commits to read |
| P6 | rc2 | The proofs run: none failed; the 333 places the threat model names exist | Round 1's found sound list line by line |
| P3, P7, P8, P9 | | Not started | All |
| A20, A24, A25, A28, C10 | mr-moqui `6098c8331` | Read once, as far as a caller with no sign-in reaches them | The second reading (P9), and what each report names as not read |
| A21 to A23, A26, A27, A29, B18 to B27, D16 to D20, and the carried-over units | | Not started | All. [What the reading starts from](#what-the-reading-starts-from) |

The table of unit against class group waits for the reading units.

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

Round 1's list is the start for the rest; pass P6 says which of its lines still hold at the pinned commit.

## What is left

Filled at the close, in round 1's form. As of 2026-12-23, besides the units and passes [Coverage](#coverage) shows as
left:

- **The open findings of the anonymous surface**: 22 Info. What the readers found wrong in the maps is corrected, and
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
- **The final pin**, after the fixes below, and the second check (P8) of every entry here by someone who did not write it.
- **For the reading units:** the MySQL driver's `transmute` of a lifetime (E5); a group name used as a permission in
  mr-boss's `PriceNotices.js` and mr-pass's `ReportEvidence.js` (D19); `eventUrl` in invitations, and how an inbox matches
  a sender (D17, D18); the four untriaged shapes of P5 (unbounded work, git, sign-in entry points, global flags).
- **For Remaining-Work** ([its row](Remaining-Work.md#sessions-notifications-and-security)): the entry points as a baseline,
  the l10n scan as a lint, gitleaks in the release audit, LIKE escaping, a Gradle lock, and fuzzing the MMS, mesh and GGUF parsers.

### What the reading starts from

| Unit or pass | Starts from (folders of the evidence) |
| --- | --- |
| A20, A21 | chunk 3 `e5-native/` (the GGUF map), `p4-limits/` (the ML rows) |
| A22, E6 | chunk 1 `e6-helper/` |
| A23, B19 | chunk 3 `e5-native/`: radio frames and MMS messages into their parsers, the 65 JNI exports |
| A26, A28, B24 | chunk 3 `p4-limits/`; chunk 2 `c-request-corpus/`, `d-remote-proofs/` |
| A27 | chunk 3 `p4-limits/` (the DevTools pipe) |
| B18 | chunk 3 `e5-native/`: the 13 sites the desktop patch adds, 8 with no SAFETY comment |
| D16 to D20 | chunk 2 `a-entry-points/`, `b-demo-exposure/`; chunk 3 `p5-history/` |
| P3 | Nothing yet |
| P7 | The Low rows below and the closed leads |

## Counts

As of 2026-12-23; filled at the close with a second table of both reviews together. The 16 from the scripted runs and
SEC-COM-225 are fixed; of the rest the Medium, the Low and 3 Info are fixed, and 22 Info are open. The hardening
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

SEC-AI-103 to 109, found by the Assist presenter's own security pass, are listed below and not counted.

## Findings by area

Filled by the area writers, in round 1's columns. Each fix has a regression test, named in its commit, unless its row says it is untested.

The rows that end in a reader's number (F1-1 and on) are from the first reading of the anonymous surface; what each rests
on is in that reader's report ([evidence](https://github.com/moqui/mr-moqui-info/tree/master/security-review2/2026-12-22-anonymous-surface/index.md)). `reported` is the reader's word alone; `confirmed` means the
lead read the cited code again. The Medium ones are fixed after the second reading, once with their variants; the Low ones
are the owner's to pick from. Fixes are made from reading, with no test that reproduces the fault, and their rows say so.

| ID | Location | Finding | Severity | Status |
| --- | --- | --- | --- | --- |
| SEC-AI-201 | framework `admin/Identity.js`, `moqui-llm/src/mcp/oauth/` | Ending an account's access leaves its MCP OAuth grants alive, and their refresh tokens go on making access tokens | Medium | confirmed, fixed 2026-12-22: every way an account's keys are ended revokes the grants too (F4-1, S3-1) |
| SEC-AI-202 | `moqui-llm/src/mcp/oauth/clients.rs` `clean_name` | A registered client's name can carry bidirectional and invisible characters onto the consent page | Low | reported, fixed 2026-12-23: visible characters only, set apart from the text around it (F4-2, S3-5) |
| SEC-AI-203 | `moqui-llm/src/mcp/resources/wiki.rs` | A wiki page read by its old address after a move skips the rule that keeps a room's pages from agents | Low | reported, fixed 2026-12-23: the rule is asked of the space the page is in now. No test covers a moved page (F4-3) |
| SEC-AI-204 | `moqui-ml-api/src/chat.rs` | A request's tool results are matched to its calls in quadratic time, and in the gateway before its quota and limits | Low | reported, fixed 2026-12-23: calls are found by id in a table, and the messages are read once the quota and limits have passed (F9-1) |
| SEC-AI-205 | `moqui-llm/src/gateway/pictures.rs` `remote_content` | The gateway's check for inline content knows four key names, so other media addresses pass (SEC-AI-100) | Low | reported, fixed 2026-12-23: media is inline under every name a part has for it; only the conversation's own text may be an address (F9-2) |
| SEC-AI-206 | `moqui-ml-proto/src/message.rs` | The server reads an answer of up to 4 GiB from its helper into memory | Info | reported, open (F9-3) |
| SEC-AI-207 | `moqui-llm/src/gateway/mod.rs` `forward` | In a stream, a model server's own error frame reaches the caller | Info | reported, open (F9-4) |
| SEC-AI-208 | `moqui-ml-helper/src/api/calls.rs` | Engine error detail is kept for the helper's management log | Info | reported, open (F9-5) |
| SEC-AI-209 | `moqui-llm/src/a2a/`; the run event streams | The event streams of runs and A2A tasks never look at their credential again | Low | reported, fixed 2026-12-23: asked again every 60 seconds (S3-3) |
| SEC-AI-210 | `moqui-llm/src/a2a/push.rs` | An A2A task's push notifications go on after the key, client or permission that asked for them ended | Low | reported, fixed 2026-12-23: asked before each notification; the config goes when its access has ended (S3-4) |
| SEC-CLI-201 | webroot `js/WebrootChat.js` `plainText` | A message's HTML is read in an element of the page, which loads its images and runs their handlers | Low | fixed |
| SEC-CLI-202 | `moqui-host/src/vault_cmd/` | `moqui vault` prints names from the server and other members with their control characters | Low | reported, fixed 2026-12-23: control characters and direction overrides are shown escaped (F15-5) |
| SEC-CLU-201 | `moqui-host/src/guard.rs` `is_shed_exempt_path` | Load shedding exempts every `/cluster/` path on the public listener, so an anonymous caller is never shed there | Low | fixed: the cluster has a listener of its own, and the path is no longer exempt |
| SEC-CLU-202 | `moqui-host/src/lan/mod.rs` | Any TLS client can ask for the link key's certificate, which names the product | Info | reported, open (F10-7) |
| SEC-CLU-203 | `moqui-host/src/manage_link/accept.rs`, `edge_link/accept.rs` | A pairing or check connection may send messages of the link's full size (4 and 16 MiB), decoded before the call is refused. The manager's is on the default HTTPS port. Round 1 rated this class Low (SEC-TLS-17, SEC-AI-88); Medium here, as it needs no credential | Medium | confirmed in code, fixed 2026-12-22: 64 KiB a message until the caller is known (F15-1) |
| SEC-CLU-204 | `moqui-host/src/manage_link/accept.rs` `serve_up` | The manager link has no limit on refused up connections | Low | reported, fixed 2026-12-23: a source refused often is refused before the look-up, unless its key is one pinned here, as on the edge link (F15-2, S5 E044-1) |
| SEC-CLU-205 | `moqui-host/src/manage_link/accept.rs` `pair_allowed` | The manager's Pair limit counts exact addresses in a table with no bound | Low | reported, fixed 2026-12-23: counted by network in the bounded table the edge link uses (F15-3, S5 E044-1) |
| SEC-CLU-206 | `moqui-host/src/manage_link/accept.rs` `admit_address` | The manager forgets each instance's last address when it restarts, and another cluster member never knows it | Low | confirmed, fixed 2026-12-23: the address, the link's state and an operator's confirmation are on the instance's row (F15-4, R2-1; Info until R2) |
| SEC-CLU-207 | `moqui-host/src/ssh/server.rs`, `moqui-core/src/user/setup.rs` `initial_admin_local` | Over an edge node's SSH tunnel, first-administrator setup takes a loopback address the edge node names as this machine, and asks no setup secret. Needs SSH open through the tunnel and no account yet. The reader rated it Low; Medium here for what it gives | Medium | confirmed, fixed 2026-12-22: a client through an edge node gives the setup secret (S5 E029-2) |
| SEC-CLU-208 | `moqui-host/src/edge_link/tunnel.rs` | An edge node's tunnel ports have no share for each source | Low | reported, fixed 2026-12-23: a source has at most a quarter of a tunnel port's connections (S5 E042-1) |
| SEC-CLU-209 | `moqui-host/src/edge_link/accept.rs`, `hosts.rs` | A refused pairing attempt reloads the edge node's host table | Low | reported, fixed 2026-12-23: only a pairing that was made loads the table again (S5 E043-1) |
| SEC-CLU-210 | `moqui-host/src/edge_link/accept.rs` | The edge link's Probe answers anyone | Info | reported, open (S5 E043-3) |
| SEC-CLU-211 | `moqui-instance/src/shares.rs` | An instance whose own server was taken over while unsealed can deposit seal bundles and share sets without limit | Info | reported, open (R1-4) |
| SEC-COM-201 | basic-comms `ChatJoin.xml`, `CallGuest.xml` | Joining by an invitation link, and a call guest's transitions, run on a plain GET | Info | reported, open (F3-4) |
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
| SEC-COM-222 | framework `call/MeetingBoardAccess.js` | A meeting board's guest reaches every image of the board's wiki page, not only those on the board | Info | reported, open (F14-6) |
| SEC-COM-223 | framework `call/CallRecordings.js` `recordingView` | A guest is told the recorder's internal error text | Info | reported, open (F14-9) |
| SEC-COM-224 | rsipstack 0.8.13 | A malformed UDP SIP request is answered before the block list and the rate see it | Info | reported, open (F14-10) |
| SEC-COM-225 | `moqui-xmpp/src/client.rs`; `moqui-channels/src/jmp_client.rs` | The client of a JMP number's account on another server takes message copies as XEP-0280 asks | High | fixed 2026-12-22 from reading, no test written for it (S4-1) |
| SEC-COM-226 | `moqui-host/src/rtc/tcp.rs`, `turn.rs` | A media connection over TCP keeps its slot without ever authenticating | Low | reported, fixed 2026-12-23: a connection that has not proved itself in 15 to 20 seconds is closed (S5 E037-1) |
| SEC-COM-227 | `moqui-host/src/xmpp/wire.rs`; framework `chat/XmppFederation.js` | A stanza from the edge node may name the local node's own domain as its sender. Needs `s2s-through-edge`, off by default | Low | reported, fixed 2026-12-23: a stanza is taken only from its stream's own domain, never from one of ours (S5 E043-2) |
| SEC-COM-228 | framework `chat/ChatExternal.js`, `XmppFederation.js` | The name one user gave a contact on another server is the contact's name for everyone, until the contact next writes in or joins a room | Info | confirmed, open (found while fixing) |
| SEC-DAT-201 | `moqui-vault-server/src/personal.rs` | Any signed-in user can test usernames and get their user ids | Low | reported, fixed 2026-12-23: an account with no key is answered as one that does not exist, and look-ups by username are counted, 30 a minute; who has a key can still be asked, by the owner's decision (F15-6) |
| SEC-DEV-201 | `components/dev/demo`; the demo server's community and Shop | Any visitor of the demo, signed in as John Doe, publishes text and links of their own on the project's hosts | Medium | fixed: generated from a seed or refused, in the services and at the rows ([the demo component](../runtime/components/dev/demo/README.md#the-public-sites)); live since 2026-12-22, when the demo went from rc2 to the latest code |
| SEC-DEV-202 | `components/dev/demo/test/Demo.spec.js` | The spec that checks what the demo's ADMIN keeps reads four base components, not the add-ons, which give it 177 permissions and 37 grants | Medium | fixed: each is listed, and a new one fails the spec |
| SEC-FIL-201 | `moqui-host/src/termws.rs` | `/termws` sets no message size, so the library's 64 MiB stands for a signed-in user | Low | fixed: 1 MiB, and the browser sends a long paste in pieces |
| SEC-FIL-202 | framework `FileServices.xml` `list#` and `download#PublicShare` | A folder link's `path` may hold a `#`, which `get#DriveAccess` refuses: earlier versions of its files can be read, and the walk for a zip counts files but not folders | Medium | confirmed, fixed 2026-12-22: one path check for users and links, and a walk that counts folders, 32 deep at most (F3-2) |
| SEC-FIL-203 | `FileServices.xml` `check#PublicShareToken`; `call/Calls.js` | File links and call links go on working after the account that made them is disabled. Whether a leaver's file links should end is the owner's to say | Low | reported, fixed 2026-12-23: call links end with their maker's account; file links stay, and an administrator lists and ends them (the owner's choice) (F3-3) |
| SEC-FIL-204 | `moqui-host/src/termws.rs`, `agentws.rs` `still_signed_in` | An open terminal or Agent Code socket outlives the disabling of its account; `/notws` checks for it (threat model W8) | Low | confirmed, fixed 2026-12-23: every socket opened by a session asks for the account (F10-3, S3-2) |
| SEC-FIL-205 | `moqui-host/src/termws.rs` | `/termws` does not count a refused login key | Low | reported, fixed 2026-12-23: counted as `/notws` counts it (F10-4, S1-5) |
| SEC-FIL-206 | `moqui-host/src/ssh/server.rs` `permissions_of` | An open SSH connection goes on opening channels after the key or app password it signed in with is removed | Low | reported, fixed 2026-12-23: asked at each channel and every 60 seconds (S5 E029-1) |
| SEC-GIT-201 | `moqui-git/src/ci/runner/mod.rs` | A job that prints one unbroken line, or prints faster than the server takes it, grows the runner's memory without end | Low | fixed: a line is cut at a cap, and the channel is bounded |
| SEC-GIT-202 | `moqui-git/src/hosting.rs`, `lib.rs` `indexed_at`; `compare` | The path index is built for each commit id asked for, with no limit on time or on builds at once, and compare has no limit | Medium | confirmed in code, fixed 2026-12-22: one shared build an index, two at once, each caller waits a limited time; compare has limits (F7-2, S9-3) |
| SEC-GIT-203 | `moqui-git/src/ci/runner_http.rs` | The runner endpoint returns internal error text | Info | reported, open (F13-8) |
| SEC-GIT-204 | `moqui-git/src/diff.rs` `walk`, `index.rs` `diff_trees` | Comparing two trees has no limit on depth, trees read or files listed, so an abnormal tree pushed to a public repository makes one anonymous read costly | Medium | confirmed in code, fixed 2026-12-22: every comparison goes through one walk with limits on depth, trees, files, path bytes and time (S9-2) |
| SEC-MAIL-201 | `moqui-mail/src/auth.rs` `verify_with` | A message the authentication library cannot read is accepted with no SPF, DKIM or DMARC decision, and the mailbox still reads its From. Needs the mail listener in internet mode | Medium | confirmed in code, fixed 2026-12-22: such a message is refused in internet mode (F13-1) |
| SEC-MAIL-202 | `moqui-host/src/smtp.rs` | One list serves as the trusted proxies and the allowed clients, so with internet mode and PROXY on and the list empty any peer states its own address | Medium | confirmed in code, fixed 2026-12-22: `smtp-server@proxy-addresses` names the proxies, and with none named the listener does not start (F13-2) |
| SEC-MAIL-203 | `moqui-mail/src/store.rs` `find_thread` | Finding a message's thread makes a query for each id in References, with no limit. Reached by mail through a gateway or a synced mailbox too | Medium | confirmed in code, fixed 2026-12-22: one query for the nearest 20 (F13-3) |
| SEC-MAIL-204 | `moqui-mail/src/store.rs`; framework `EmailClientServices.xml` | The automatic reply uses the stored From text as a list of recipients | Low | reported, fixed 2026-12-23: one plain address, else no automatic reply (F13-4) |
| SEC-MAIL-205 | `moqui-host/src/smtp.rs` `rspamd` | A name that does not fit an HTTP header turns the Rspamd check off for the message | Low | reported, fixed 2026-12-23: names are sent in UTF-8, so Rspamd is always asked (F13-5) |
| SEC-MAIL-206 | `moqui-host/src/smtp.rs` `sender_key` | A forged envelope sender uses up the real sender's hourly allowance | Low | reported, fixed 2026-12-23: a sender's allowance is charged only for mail SPF passed; other mail is counted with its network (F13-6, S4-8) |
| SEC-MAIL-207 | `moqui-host/src/smtp.rs` `connection` | A few addresses can hold every SMTP connection | Low | reported, fixed 2026-12-23: one network holds at most a quarter of the connections (F13-7) |
| SEC-MAIL-208 | mr-mantle `humanres/Expense.js`, `Recruiting.js` | Two mail rule actions, for an expense line and an application, act on a From nobody proved | Low | reported, fixed 2026-12-23: both ask whether the sender is proved (S4-6) |
| SEC-OUT-201 | `chromium/process.rs`, `backup.rs`, `ci/runner/mod.rs`, `cdp.rs` | Ending a process group can end every process of the server's user | High | fixed (below) |
| SEC-OUT-202 | `systemd/moqui.service`; Run-Deploy's `chown` lines | The ML and GPL helpers stay writable by the server that runs them (SEC-OUT-13 did the binary only) | Medium | fixed |
| SEC-OUT-203 | `podman/quadlet/moqui-browser-worker.container` | The browser worker, which one bearer token drives, is published on every address | Medium | fixed: on loopback, with a comment for a private address |
| SEC-OUT-204 | `podman/quadlet/moqui.container`, `systemd/moqui.service` | The server's units leave out hardening that costs nothing | Low | fixed: `NoNewPrivileges` and seven settings. Not `PrivateDevices` or an empty capability set, which break the TPM seal, GPUs, radios and port 443 |
| SEC-PFS-201 | mr-mantle `forum/Forum.js` `searchForum` | The search cursor counts matches in help topics the member may not open, so it tells whether a phrase is in them | Medium | confirmed in code, fixed 2026-12-22: a cursor is given only when one more result the reader may open follows (F6-1, S7-2) |
| SEC-PFS-202 | mr-mantle `forum/Forum.js` `bounce`, `messageIds` | A delivery report's whole text goes through a backtracking pattern before its sender is checked. Needs mail-in lists, off by default | Medium | confirmed in code, fixed 2026-12-22: only a mail system's report is read, and a bounded part of it (F6-2, S7-4) |
| SEC-PFS-203 | mr-mantle `forum/Forum.js` `findTopics` | A title word that matches nothing evaluates up to 1,000 topics for one anonymous GET | Low | reported, fixed 2026-12-23: a page for a visitor ends with a cursor after 200 topics, and a batch's titles are read in one query (F6-3) |
| SEC-PFS-204 | mr-mantle `forum/Forum.js` `findTags` | The tag list gives the ids of categories the reader cannot discover | Low | reported, fixed 2026-12-23: only the categories the reader may discover (F6-4, S7-6) |
| SEC-PFS-205 | mr-mantle `forum/ForumLists.js` `hold` | One outside domain can use up a list's day of held mail | Info | reported, open (F6-5) |
| SEC-PFS-206 | mr-mantle `smithy/Smithy.js` `getCommit` | A public commit's checks show the user id and login name of who set them, which is the email address for a public account | Medium | confirmed in code, fixed 2026-12-22: the checks say nothing of the account (F7-1, S9-1) |
| SEC-PFS-207 | mr-mantle `smithy/SmithyIssues.js` | The title of a merge request held for moderation, or refused, shows on the public issue it names | Low | reported, fixed 2026-12-23: only requests the reader may see (F7-3, S9-5) |
| SEC-PFS-208 | mr-mantle `smithy/SmithyAgreements.js` | A group's agreement setting tells how many repositories it has, private ones included; two other lists count or name what the reader may not see | Info | reported, open (F7-4, S9-8) |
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
| SEC-PSF-201 | mr-pass `service/pass/Account.js` `clearRemoteSession` | Sign-out on a remote frontend keeps the session's guest order links for the next person at that browser | Low | reported, fixed 2026-12-23: the browser's session starts over, as at a local sign-out (F5-4, S6-2) |
| SEC-PSF-202 | `moqui-core/src/script/theme/markup.rs` | The theme check reads comments in `<title>` and `<textarea>`, and by the reader's word CDATA in an `<svg>`, unlike a browser, so markup it refuses can reach a site's pages (threat model I57). The site's CSP stops script and other origins' forms and frames, not a page refresh | Medium | confirmed in code, fixed 2026-12-22: what the two would read differently is refused in each part of a theme; the composed page is not checked (F8-2, S8-1) |
| SEC-PSF-203 | `moqui-core/src/script/theme/markup.rs`, `svg.rs` | A CSS function name written with escapes skips the address check in SVG presentation attributes; the site's CSP stops the load | Low | reported, fixed 2026-12-23: the attributes are checked as CSS, escapes decoded (S8-2) |
| SEC-PSF-204 | mr-pass `screen/Shared/Headers.js` | The page cache rule does not know a dev instance's session cookie | Info | reported, open (S8-4) |
| SEC-PSS-201 | mr-mantle `product/ShopCatalog.js` `findProducts`, `getSitemap` | The product list searches by text without the shop search limit | Low | reported, fixed 2026-12-23: a list with a query counts as a search, and the sitemap is kept a minute (F5-1, S6-5) |
| SEC-PSS-202 | mr-mantle `order/ShopCheckout.js` | Guest checkout calls the carrier and tax services with only the cart lookup limit | Low | reported, fixed 2026-12-23: the steps that ask a carrier or the tax service count against `mantle@shop-delivery-calls`, 120 in ten minutes (F5-2, S6-6) |
| SEC-PSS-203 | mr-mantle `product/ShopCatalog.js` `getCategory` | A category outside the browse tree can be read by its id | Info | reported, open (F5-3) |
| SEC-PSS-204 | mr-mantle `order/ShopCheckout.js` `requireCartWrite` | Checkout steps read the checkout's status without a lock, so one can land after the submit and change the shopper's own order. Whether a later step refuses it is not settled | Low | confirmed, fixed 2026-12-23: each step holds the order's lock. Two calls at once were not tested (S6-1) |
| SEC-PSS-205 | mr-mantle `order/ShopCart.js` | Attaching a guest cart at sign-in does not ask whether its payment is in progress | Info | reported, open (S6-7) |
| SEC-PSS-206 | mr-mantle `order/ShopCheckout.js` | The count of free guest orders takes a tagged address as a new one | Info | reported, open (S6-8) |
| SEC-SCR-201 | `moqui-core/src/script/oxide/convert.rs` | An array's claimed `length` sizes an allocation, so a script can ask for all the memory in one line | Low | fixed |
| SEC-SUP-201 | `scripts/moq/release.sh` | `release-archives` packs a component that is no git clone, and does not check the GPL helper, so an archive can hold what no tag names | Medium | fixed: it refuses both |
| SEC-SUP-202 | `ci.xml`, `scripts/moq/` | The release pipeline builds the tag of mr-moqui with whatever the add-ons' and the helper's `master` holds then | Medium | fixed: all at the tag |
| SEC-SUP-203 | `scripts/moq/release.sh`, [Downloads](../docs/Downloads.md) | A download has a checksum from the page it came from and no signature, so who can change one can change both | Medium | fixed: `--sign`, `--check` and how to verify. **Holds once** the owner's public key is in `docs/release-signers` |
| SEC-TLS-201 | `moqui-core/src/telemetry/received.rs`, `ingest.rs` | The stores of received metrics are capped by a count of series for all senders, not by size, and record before the queue accepts, so one ingest key can grow memory and shut others' new series out | Medium | confirmed in code, fixed 2026-12-22: bounded in bytes too, shared by the senders, and only what the queue took is counted (F10-1) |
| SEC-TLS-202 | `moqui-host/src/http/serve.rs` `h2_answer` | A gRPC telemetry call on the HTTPS listener has no time limit while it holds a shared permit | Low | reported, fixed 2026-12-23: a call waits as long as on the gRPC listener's own port (F10-5) |
| SEC-TLS-203 | `moqui-host/src/http.rs` `status_allowed` | Behind a proxy on the same machine, `/health` and `/metrics` answer everyone until `client-ip-header` is set | Low | reported, fixed 2026-12-23: a request a local proxy passed on without a believed header is answered 404, on `/status` too (SEC-WEB-224) (F10-6) |
| SEC-TLS-204 | `moqui-report/src/annotations.rs` | An ingest key can write a release or a marker in another sender's name | Info | reported, open (F10-8) |
| SEC-WEB-201 | `moqui-host/src/guard.rs` | A production server reached directly has no limit for each client, on sign-ins or requests, and nothing says so: three proofs failed on `MoquiDemoConf.xml` | Medium | fixed: a warning at start, an item under Needs attention, on in `MoquiDemoConf.xml` (decision 18) |
| SEC-WEB-202 | `moqui-core/src/web/address.rs` | With `client-ip-header` set and no `trusted-proxies`, any caller names itself loopback, which no limit counts | Low | fixed: a peer elsewhere cannot name a loopback address |
| SEC-WEB-205 | `moqui-host/src/guard.rs` `client_of`, `http.rs` `forwarded` | The guard reads the first line of the client address header and the handlers join them all. Holds if the proxy adds a line of its own | Medium | confirmed, fixed 2026-12-22: every reader takes the header's lines as one list (F1-1, S1-3) |
| SEC-WEB-206 | the same, and `http.rs` `header_map` | A forwarding header with a byte that is not ASCII counts as absent, so the client counts as the proxy. Holds if the proxy appends and passes such bytes | Medium | confirmed, fixed 2026-12-22: such a header is there, and a client it does not name counts as no machine's address (F1-2) |
| SEC-WEB-207 | `moqui-host/src/http/serve.rs` `h2_answer` | A gRPC call on the HTTPS listener passes no web protection check | Low | confirmed, fixed 2026-12-23: a call passes the checks of any request first (F1-3, S1-4) |
| SEC-WEB-208 | webroot `ProxyServlet.js` | The search and dashboard proxies pass on this server's own key and session token names | Low | reported, fixed 2026-12-23: the server's own names are taken out of the headers, the query and the Referer (F1-5) |
| SEC-WEB-209 | `moqui-core/src/screen/static_files.rs` | On Windows a trailing dot or space may pass the blocked file types | Low | not confirmed (needs Windows); fixed 2026-12-23: a name that ends in a dot or a space is refused on every platform (F1-6) |
| SEC-WEB-210 | `moqui-host/src/http/serve.rs` | An HTTP/2 stream its client resets leaves the connection counted as busy | Info | reported, open (F1-4) |
| SEC-WEB-211 | `moqui-core/src/user/login.rs` `old_password_ok` | A password change does not check the account's `ipAllowed` | Low | reported, fixed 2026-12-23: asked as at a sign-in (F2-2) |
| SEC-WEB-212 | `moqui-core/src/screen/mod.rs` `authenticate` | Sign-in names are taken from a link's query, so a link can sign a visitor in to the sender's account | Low | reported, fixed 2026-12-23: from the request's body only (F2-3) |
| SEC-WEB-213 | framework `UserServices.xml` `update#Password` | A mailed reset password and a second-factor code sign in without the password being changed | Low | reported, fixed 2026-12-23: one marker of what the session proved; a reset password leads to a password change only (F2-4, S2-3) |
| SEC-WEB-214 | framework `UserServices.xml` `reset#Password` | Anyone can replace an account's mailed reset password every five minutes | Low | reported, fixed 2026-12-23: each mailed password stays good for its own time, three at most (F2-5) |
| SEC-WEB-215 | `moqui-core/src/user/session.rs` `end_sessions_using` | A session waiting for its second factor outlives a password change | Low | reported, fixed 2026-12-23: the marker ends with the password it was made on, and after ten minutes (F2-6, S2-4) |
| SEC-WEB-216 | framework `UserServices.xml` `send#ExternalAuthcCode` | A session waiting for its second factor reads the whole address or number, and has no hourly limit on codes | Info | reported, open (F2-7) |
| SEC-WEB-217 | `moqui-host/src/shed.rs` `select_targets` | Load shedding turns away known clients before a new one that caused the load | Low | reported, fixed 2026-12-23: all of a new client's traffic counts as growth (F10-2) |
| SEC-WEB-218 | `moqui-core/src/screen/cache.rs`, `url.rs` `resolve_with` | The cache of resolved paths is limited by count, not size, and is filled before sign-in with the caller's whole path | Medium | confirmed in code, fixed 2026-12-22: a path with parameters of its own or a long one is not kept (S1-2) |
| SEC-WEB-220 | `moqui-core/src/service/user_keys.rs`, `user/session.rs` | A cookie session begun with an unscoped login key goes on after the key is revoked or ends | Low | reported, fixed 2026-12-23: it ends with the key, at the session's next request; a socket already open goes on until then (S2-5) |
| SEC-WEB-221 | mr-boss `Admin/Users/UserDetail.xml` | Login as writes a log line but no audit row | Info | reported, open (S2-6) |
| SEC-WEB-223 | `moqui-core/src/screen/render.rs` `save_parameters` | A request another site started can change the signed-in user's saved screen parameters | Low | confirmed, fixed 2026-12-23: such a request saves nothing (R2-2) |
| SEC-WEB-224 | webroot `webroot.xml` `status` | Behind a proxy on the same machine, `/status` answers everyone until `client-ip-header` is set, as `/health` did (SEC-TLS-203) | Low | fixed 2026-12-23: `/status` answers by the rule of `/health` and `/metrics`, one function for the three (`moqui-core/src/web/status.rs`), and others get 404 |
| SEC-AI-103, -105, -107, -109 | The presenter ([Attack-Surface-AI](../docs/security/Attack-Surface-AI.md)) | Outside a content session's fence; a removed director; a page's title unwrapped; handshakes held open | | fixed, December 2026 |
| SEC-AI-104 | The browser worker's link | `ws://` carries the token in the clear | | kept by decision until after 0.1.0; a readiness check warns |
| SEC-AI-106, -108 | The content tab's popups; the call tab's session | WebRTC outside the proxy; the call tab's session not held to its page | | -108 fixed in part; the rest deferred with the external web (AP5) |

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
