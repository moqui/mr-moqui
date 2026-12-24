# Security proofs: completing the set

Status 2026-12-24: every batch is built and reviewed; what stays open is in [What is left](#what-is-left). It continues [Proofs-Initial](Proofs-Initial.md) (P1 to P8): levels 1 to 3,
the clients, and the items other plans left to the proofs. The lost-factor design is
[Factor-Recovery](Factor-Recovery.md).

## What is left

The matrices give each open row its reason and size. Of the framework's 31, by what would close them (the owner put off
pushed authorization requests, 10.4.13, and certificates of a few days, 12.1.4, too):

| What it needs | Requirements |
| --- | --- |
| A larger feature: sender-constrained tokens, pushed authorization requests, private-key clients for the MCP sign-in | 10.3.5, 10.4.13, 10.4.14, 10.4.16 |
| A larger feature: certificate revocation, Encrypted Client Hello, an isolated module for keys, parsers in a process of their own, secrets cleared from memory after use, device and risk checks for administrators | 8.4.2, 11.7.2, 12.1.4, 12.1.5, 13.3.3, 15.2.5 |
| Put off by the owner (2026-12-24): each cluster member with keys of its own | 11.1.1 |
| A change of what a deployment or the other end of a link does | 6.3.6, 11.2.2, 11.2.3, 12.3.5, 13.2.1, 13.3.4 |
| More of what is there: retention of mail, voicemail and drive files; masking by class of data; locks' order checked as the server runs | 14.2.4, 14.2.7, 15.4.3, 16.2.5 |
| Kept as they are, with the reason in the row: chat keys stay in a browser after a sign-out; a sign-in page may answer the window that opened it; the bundled programs are in no advisory check, and an add-on adds crates of its own | 3.4.8, 14.3.1, 15.1.2, 15.2.1, 15.2.4 |
| Smaller: a step limit for a script's patterns, one reader of URLs for the map and connection scripts, a pixel limit for stored images, the documented times tested, a name after a page's own refused | 1.3.12, 1.5.3, 5.2.6, 13.2.6, 14.2.5 |

The clients' own gaps are in their [matrix](../docs/security/proofs/clients/README.md); what needs a phone is in
[Testing-Needed](Testing-Needed.md).

## Context

The ASVS proofs for levels 1 and 2 are written wherever a requirement holds (`plans/Proofs-Initial.md`, P1 to P8). What
is left is 78 Gap rows in the framework's matrix, 53 in PASS's and 52 in BOSS's, the MASVS client gaps, level 3 (not
graded), and work noted in other plans. Three readers checked the gaps against today's code on 2026-12-23: about 20
framework rows and most of PASS's and BOSS's own rows already hold and need only a proof or a citation. The rest need a
fix, mostly under 300 lines.

**Outcome:** every row of the three ASVS matrices, at levels 1 to 3, is either met with a proof, a named setting, the
builder's, N/A, or a Gap with a stated reason and size. The proofs also run from an address that is not loopback.

### The owner's decisions (2026-12-23)

| Topic | Decision |
| --- | --- |
| Level 3 | Grade it, prove what holds, build small and medium fixes, list large ones for the owner |
| On by default | Password screening (and no digit or symbol rule), stricter CSP, HSTS `includeSubDomains` |
| Off by default | Absolute session limit: a setting, so its rows become Configuration |
| Proof budgets | Raise at the end to the measured time, rounded up, with a dated note |
| Patching | Critical 14 days, high 30 days, the rest and other library updates at the next release: goals, no SLA |
| Java encryption formats | Refused by default; a setting turns them on for a migration; an error at start names old values |
| Large items in scope | Malware scan hook, least-privilege database role, BOSS method declarations, lost-factor recovery |
| Sign-out | Clear drafts and outbox, ask first when text is unsent, keep chat keys except on a shared device |
| Data protection | Goals for each class of data, in [Data-Classes](../docs/security/Data-Classes.md#goals) |
| Migration | None between builds: no live systems, every database starts fresh ([README](../README.md)). The Java import stays |
| Keys | Replaced after a year, and after three for the identities another end pins: goals, in [Key-Policy](../docs/security/Key-Policy.md#when-each-is-replaced). Members of a cluster go on sharing their private keys |
| Recent sign-in | Asked, with a five minute window, for snapshots (upload, import, download, a job that imports one), data exports, backups, the SQL Runner and the command line when opened, component deploys, conf edits and grants of access; never of a schedule, or of access given by single sign-on, hiring or seed data ([Recent-Auth](../docs/security/Recent-Auth.md)) |
| Added 2026-12-24 | Yes: a recent sign-in for System and BOSS settings, authorization filters, payment runs, payroll and bank details, terminals on the server's own machine, and approving an agent's conf write; mails about suspicious sign-ins, changed sign-in details and credentials that end soon; a method named on each transition of Marble and Dev-AIDE; the most files of a drive in BOSS. No: a recent sign-in for conf files that git writes. Later: pushed authorization requests, certificates of a few days |
| Tests | Focused tests for each commit and merge; the whole regression suite once, at the end. Budgets and the 15 second limit are not looked at until then |
| Builds | One Rust build on the machine at a time: batches are committed unbuilt, merged in one worktree, and linted, built and tested there once ([Build-Test](../docs/Build-Test.md#several-checkouts-on-one-machine)) |

## How the work runs

- **Agents.** I coordinate, merge and keep the matrices' counts. At most three agents run at once, reviewers included.
- **Trees.** Each lane has a worktree I make under `target/sec-wt/<batch>`, with a worktree of each component it changes
  and the rest linked (not the Agent tool's isolation, which deletes component work). I merge to `master` in the main
  checkout. No feature branches otherwise; the owner pushes.
- **Machine limits.** Only 58 GB of disk is free and `target/debug` is 171 GB. First I run `./moq tidy-cargo`. The second
  Rust tree starts only if there is room for it; otherwise the two Rust lanes take turns. Builds use `-j 4`,
  `MOQ_GPL_HELPER=0` and `MOQ_ML_HELPER=0`. The third lane changes no Rust and uses a copied binary.
- **Each batch, in order:**
  1. The implementer re-reads each row before relying on it, then fixes, writes the proof and updates the row, in one commit per topic.
  2. Before each commit: the specs touched, `cargo test -p <crate> <module>` and clippy on that crate.
  3. A fresh reviewer agent gets the diff and the requirement ids, not our conclusions. It checks that the code meets
     the whole requirement, that each proof fails when the control is taken out, that each refusal has a positive
     control, and that nothing users see changed without a note.
  4. Findings are fixed, I merge, and the focused tests run again on the merge.
- **Between batches** I fetch and merge `origin/master` here and in the components.
- **Proof rules** stay as they are: a feature starts with its id (`v5.0.0-6.2.4: ...`); black-box where a client can see
  it, in-process otherwise; `needsFixtures` where it needs fixture users; no screen sweeps.

## Batches

### 0. Baseline and level 3 grading (three read-only agents, then me)

- Run the three proof suites once for a baseline: `./moq test-client <component> --serve --proofs`.
- Grade the 92 or so level 3 rows for the framework, PASS and BOSS, by chapter: V1 to V5 and V15; V6 to V10; V11 to V14,
  V16 and V17. Each gets a status, evidence and size. Rows go in the existing chapter files with `L` = 3.
- Correct the rows that already hold and the old "to write" markers that point at finished PASS proofs.
- Add a test in `crates/moqui-host/src/test_client/proofs_tests.rs`: the README's count table matches the chapter files,
  and each Rust test a row names exists. Both have drifted.

### Lane A (Rust: sign-in, sessions, database)

- **A1, passwords and codes.** 6.2.4, 6.2.5, 6.2.11, 6.2.12, 6.1.2, 6.4.3, 6.5.1, 6.5.2, 6.5.5, 6.6.1, 6.6.2, 11.5.1.
  - One check beside `password_acceptable` (`crates/moqui-core/src/user/policy.rs`), called there and by
    `update#PasswordInternal`: an offline common and breached list, a conf word list, and the user's own names.
  - `min-digits` and `min-others` default to 0. Sent codes last 10 minutes and work only in the sign-in that asked.
    Printed codes get Argon2id with a random salt. Do not change `single_use_hash`, which other tokens use.
  - The list needs a license that suits CC0. **The owner is asked before it is downloaded, with its source and size.**
- **A2, sessions and single sign-on** (after B1, which shares `session.rs`). 7.1.1, 7.1.2, 7.2.4, 7.3.2, 7.5.1, 7.6.1, 7.6.2,
  6.3.4, 6.8.2, 6.8.4, 10.1.1, 10.2.2, 10.4.3, 10.5.1, 10.5.3.
  - `session-config@absolute-hours`, empty by default, held across device key renewals. A new session id on
    re-authentication, keeping the page's session token so open pages still work.
  - `crates/moqui-host/src/sso.rs`: check the issuer (with Azure's tenant template), and refuse a wrong `iss`. A sign-in
    another site starts asks first. The mail client checks its ID token's signature.
  - Per-provider `acr`/`amr` and second-factor rules are settings, off by default.
- **A3, least-privilege database role.** 13.2.2. Application pools of the embedded cluster stop using the superuser
  (`crates/moqui-drivers/src/embedded.rs` `driver_for`). A cluster made before it is
  refused with an error that says to make a new one. Tested on a new cluster, never on a live one.

### Lane B (Rust: web edge, data, configuration)

- **B1, web edge and logs.** 1.2.2, 3.3.1, 3.3.3, 3.4.1, 3.4.3, 3.4.4, 3.4.6, 3.5.3, 4.1.1, 4.1.2, 5.2.1, 13.4.2, 14.2.1, 14.3.1,
  14.3.3, 7.4.4, 16.2.1, 16.3.1, 16.3.3, 16.4.1.
  - A layer in `crates/moqui-host/src/http.rs` fills in missing security headers on every route, refusals included.
  - The default CSP adds `object-src 'none'; base-uri 'none'` and
    `script-src 'self' 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'`. The two `unsafe` words stay: html mode has
    inline scripts and the qvt client compiles templates. BOSS's request form adds Google's host when reCAPTCHA is on. A
    Chromium check looks for policy violations on one page per app, and on the desktop client, which starts to receive the policy.
  - `__Host-` cookies over https, the only names read there.
  - Passwords in a query string stop signing in. Log lines escape control characters; every sign-in attempt is logged.
- **B2, cryptography, data and supply chain.** 1.2.3, 1.3.6, 5.2.3, 5.3.2, 11.2.2, 11.2.3, 11.3.1 to 11.3.3, 11.4.1, 12.3.4,
  13.2.1, 13.3.2, 14.2.2, 14.2.4, 15.1.2, 15.2.1, 15.2.2, 17.3.1, 17.3.2.
  - The Java format switch, read by `field_rw.rs`; `docs/dev/Moqui-Java-Migration.md` turns it on for a migration.
  - An optional outbound host allowlist, Postgres client certificates, a legacy SIP MD5 switch, RSA-3072 for new DKIM keys.
  - A software inventory (CycloneDX) in the release build, `cargo deny` in `ci.xml`, and a check of the patching deadlines.
- **B3, malware scan hook.** 5.4.3. A clamd client called before a file is kept by drives, DAV, SFTP and public shares. Off
  by default; when on and the scanner is down, uploads are refused. Reuse PASS's quarantine rules where they fit.

### Lane C (no Rust: specs, applications, documents)

- **C1, the items planned elsewhere.**
  - `./moq test-limits`: serves the fixtures under a conf with web protection on, on an address that is not loopback, and
    runs the proofs that skip today: 2.4.1, 6.3.1 and 15.3.4, plus tests of the other limits (uploads, bans, anonymous
    git, tarpits). Linux uses a private network namespace. macOS uses this machine's own network address, where the
    test server, with its known test passwords, closes every connection from another address. It is a CI nightly and
    `release-test` step, not part of `test-framework`, since the limits need a minute to pass.
  - Agent Code: only phase P0 is built, so only its gates get tests now: scope, permission, the access ceiling, approval by
    someone other than the owner, the outside agent's environment, and the sandbox frame. Existing tests are cited, not
    repeated. Pairing, links, guests and `AgentCodeHost` threads are named in `plans/agent-code/16-Phases.md` as part of
    the phase that builds each.
- **C2, PASS and BOSS.** Proofs for the rows that hold, and the small fixes: state checked against country, Sign out in
  every PASS header, a PASS session list, a recent sign-in to end BOSS sessions, html text encoding, test services
  guarded, refusals logged with the user, calendar password limits.
- **C3, documents and clients.** 11.1.1, 11.1.2, 15.1.1, 16.1.1, 17.2.1 and the applications' 2.1.x, 5.1.1, 8.1.2 and 14.1.x: the
  patching deadlines in `SECURITY.md`, a key policy, a log and event inventory, data classification, input rules, and
  session limits with their reasons. Then the clients' Android static and Rust tests, and a new reading of MASVS-AUTH-2,
  whose N/A is wrong now that `KeyVault.kt` uses biometrics. Checks that need a phone go in `plans/Testing-Needed.md`.
- **C4, BOSS method declarations.** 3.5.3. Declare about 1,900 transitions in groups by app, each checked for what it
  writes, then a lint that refuses an undeclared one.

### D. Level 3 fixes

Small and medium level 3 gaps, grouped by the files they touch and given to the lane that knows them. Large ones, such as
passkeys, are listed with a size for the owner.

### E. Lost-factor recovery

6.4.4. I write a two-page design for PASS customers and BOSS staff while the lanes run and **stop for the owner's approval**.
Then one agent builds it. The rest does not wait for it. Built 2026-12-23
([Factor-Recovery](../docs/security/Factor-Recovery.md)).

### F. Close

- Update both README tables, `Cross-References.md`, `Certifier-Guide.md`, the attack surface maps the changes touch,
  `docs/Run-Deploy.md`, `Proofs-Initial.md` (P9 onward) and `Remaining-Work.md`.
- `ReleaseNotes.md`: what a deployer or user will notice, chiefly the password rules, CSP, HSTS on subdomains, Java
  formats, the database role, shorter code lifetimes and the end of passwords in query strings.
- A last reviewer reads all three matrices against the merged code, then the budgets are set.

## Order

| Step | Lane A | Lane B | Lane C |
| --- | --- | --- | --- |
| 1 | Batch 0 | Batch 0 | Batch 0 |
| 2 | A1 | B1 | C1 |
| 3 | A2 | B2 | C2 |
| 4 | A3 | B3 | C3 |
| 5 | D | D | C4, then D |
| 6 | E, once approved | F | F |

A reviewer takes the slot of the lane whose batch it reviews.

## Verification

- **Each commit:** focused specs and crate tests, as above.
- **Each merge:** the same on the merge; the typegen golden when a host member is added.
- **At the end**, one [full run](../docs/Build-Test.md#the-full-run): `cargo lint` and `cargo lint-min`,
  `scripts/check-packages.sh` when features or dependencies changed, `./moq test-framework`, `./moq test-apps`, `./moq test-clients`, `./moq test-limits`, `moqui lint --screens`
  and `--scripts`. JavaScript tests need Zed's Node 24 on the PATH.
- **By hand, in the browser:** sign in, change a password, sign out with a draft, and open one page of each app under the
  new policy.
- **Evidence:** `proofs.md` from the fixtures run and from the non-loopback run.
- **Not run unless the owner asks:** acceptance suites. A browser sweep after the CSP change would be worth it, and I will ask
  then. The Android Gradle check cannot run here (Java 11 only) and will be reported as not run.

## Risks

- **CSP and HSTS** can break a deployment's own scripts or its plain-http subdomains. Both are one conf line to undo.
- **Level 3 is not sized yet.** After Batch 0 I report the counts and the large items, then continue.

Not included: porting the Java Spock security suite, and the rest of the Security-Review2 list (fuzzing, the entry point
baseline, the localization lint, gitleaks).

## Batch 0's result (2026-12-23)

Level 3 is graded: 92 requirements, 345 rows in all in each matrix. V9 has none at level 3.

| Matrix | Level 3 rows met, a setting, the builder's or not applicable | Level 3 gaps | All gaps |
| --- | ---: | ---: | ---: |
| Framework | 28 | 64 | 142 |
| PASS | 70, of them 51 inherited | 22 | 75 |
| BOSS | 75, of them 65 inherited | 17 | 69 |

An inherited row counts as met here even where the framework's own row is a gap.

**Large level 3 items, listed and not built:** passkey sign-in (6.3.3 at level 3), sender-constrained tokens (10.3.5, 10.4.14 and
10.4.5 at level 3), key-based OAuth clients (10.4.16), layered administrator access (8.4.2), parsers in a confined helper process
(15.2.5), a check-then-act sweep of Mantle and BOSS (15.4.2), Encrypted Client Hello (12.1.5, blocked in the TLS library), keys used
only inside a hardware module (13.3.3), secrets cleared from memory everywhere (11.7.2), certificates on every internal link (12.3.5),
and metadata removal from PDF, Office and video files (14.2.8).

**Shipped as a setting that is off**, since the owner has not chosen them as defaults: asking before leaving the site (3.7.3), storage
quotas (5.2.4), refusing archives that hold links (5.2.5), a minimum time to fill a form (2.4.2), emailed and texted codes turned off
(6.3.6, 6.6.1), administrators unable to set a password (6.4.6), automatic key rotation (13.3.4), deleting by retention period (14.2.7),
and removing image metadata on upload (14.2.8).

**Found while grading, and added to A1:** an authenticator gets an end date one year out, and an account whose only factor has
passed its end date signs in by password alone.
