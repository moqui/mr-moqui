# Part A: tool layer (mr-moqui crates, framework components, dependencies)

Read at mr-moqui 0295f52. Read only; counts are grep or script counts over non-test sources (files named `*_tests.rs`,
`tests.rs`, `tests/` and `test/` left out). Scripts: /home/claude/scripts/{lockdeps,exclusive,directdeps,fndups,fwhelpers}.py.
Paths are relative to `crates/` for Rust and to `runtime/components/` for components unless they start otherwise.

## 1. Summary

- The big subsystems are mostly layered, not duplicated: the messaging stack (mail, chat bridges, SMS/RCS, XMPP, SIP,
  WebRTC, mesh) meets in one `ChatBridgeAdapter` trait; ML is split on purpose (engine, helper process, protocol, OpenAI
  API "implemented once"); dashboards, business datasets, drill and CalcGrid all sit on DataDocument and the data grid;
  desktop and mobile share `moqui-client` and `moqui-client-tauri`. Section 4 lists these.
- The redundancy is in the small parts below them. In JavaScript, the framework's own service modules copy the same
  ten helpers (`find`, `one`, `rows`, `ms`, `text`, `blank`, `nowMs`, `yes`, `denied`, `refused`) about 300 times, while
  the most complete copy, `mantle/ledger/EntityLib.js`, lives in Mantle and BOSS imports it 95 times (A1).
- Three framework permission guards throw without the refusal mark that EntityLib sets, so they answer 500 where 403
  is meant (A2). Copies of `ms` and `yes` also disagree on what they accept (A1, A6).
- In Rust, the same few helpers are written again in each crate: backoff with jitter (15+ schedules, three `Backoff`
  types), `now_millis` (45 definitions), hex (14 functions beside `moqui_lib::codec::hex_encode`), HTML/XML escaping
  (12 functions, none in moqui-lib), and HMAC on two crypto APIs (A3, A6, A7, A8, A9).
- Outbound HTTP clients are built directly on reqwest in 8 places. These skip `moqui_lib::http`'s sim guard and body
  cap, and repeat its private-address resolver setup (A4).
- Dependencies: `postgresql_embedded` brings sqlx, a second Postgres client, plus a download stack, all unused because
  the archive is staged and moqui-drivers has its own client (22 packages only through it, A5). Catalog SQL per
  dialect is written three times (A10). Other multi-version and second-library cases are transitive and need no action
  (section 4).

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk or behavior difference |
|---|---|---|---|---|---|---|
| A1 | copy, wrong layer | Script helpers copied in framework JS. The generic library is Mantle's EntityLib | fwhelpers.py on 166 framework, tools, basic-comms and dev-aide modules: `find` 51, `one` 37, `ms` 26, `text` 33, `blank` 29, `nowMs` 22, `rows` 21, `L` 16, `yes` 15, `say` 10; 53 files define 3 or more. `addon/mr-mantle/service/mantle/ledger/EntityLib.js:1-120` is imported by 341 Mantle and 95 BOSS service files | Add one framework script library with the app-agnostic half of EntityLib (find/one/oneWith/rows/map/text/blank/yes, json, call/probe/errorsError, denied/reasonCode/check, page, refused). EntityLib keeps the finance-only parts and re-exports the rest. Retire ConfigurationLib's copies into it | L | Copies differ (A2, A6). A move is mechanical, but each changed import needs its specs run |
| A2 | bypass | `denied` copies throw a plain Error with no refusal mark, so a permission refusal is a fault | `base/framework/service/org/moqui/admin/Readiness.js:39-43` (called at :72, :505, :675, :677), `chat/MeshRadio.js:170-174` (:179), `maps/MapProviders.js:1138-1142` (:1147, :1303). EntityLib sets the mark: `addon/mr-mantle/service/mantle/ledger/EntityLib.js:55-60`. Rule: docs/dev/JS-Core-API.md:209-212 | Throw with `ec.message.errorMark("unauthorized")`, or call the shared `denied` of A1 | S | Behavior: today a 500 that clients retry. The fix makes it a 403. Not run |
| A3 | duplicate | Backoff and jitter, each crate its own | `moqui-lib/src/reconnect.rs:30,63` (fixed 2 s to 60 s), `moqui-host/src/link/backoff.rs:21,55` (configurable; `jitter()` is the same body as lib's), `moqui-helper/src/process/supervise.rs:53`, `moqui-core/src/service/chat_push.rs:215` (hash jitter), `service/outbox.rs:59`, `service/chat_expiry.rs:153`, `service/mesh_admin.rs:342`, `moqui-git/src/mirror.rs:59`, `moqui-code/src/effect.rs:90`, `moqui-client/src/sync/outbox.rs:210`, `moqui-llm/src/provider/classify.rs:349,364`, `moqui-mail/src/mx.rs:152`, `moqui-llm/src/local/engine.rs:383`; fixed tables `moqui-channels/src/jmp_client.rs:75`, `mesh/mod.rs:107`, `moqui-core/src/service/chat_bridge.rs:95`, `moqui-llm/src/a2a/push.rs:64` | Make `moqui_lib::reconnect::Backoff` configurable (first, max, factor, cap, and a table option) with one `jitter`. Use it in the doubling cases. Keep the fixed tables as data | M | Schedules differ on purpose. Keep each crate's numbers and change only the code. The delivery retry tables overlap M7 |
| A4 | bypass | reqwest clients built by hand instead of `moqui_lib::http` | Builders: `moqui-host/src/sso.rs:71-85`, `ipp.rs:98-112`, `smtp.rs:2280`, `vault_cmd/remote.rs:66`, `tui_remote.rs:53`, `moqui-mail/src/mx.rs:1492-1497`, `moqui-mobile/src/web.rs:282`, `moqui-ml-helper/src/standalone/http.rs:52`. `PublicOnly` resolver wired by hand 5 times besides `moqui-lib/src/http.rs:276` | For server-side calls (sso, ipp, rspamd, MTA-STS), add an async `RestClient` builder in moqui-lib, or a `client(AddressGuard)` that hands back the configured reqwest client. CLI and app clients may stay | M | The hand-built clients skip the sim guard (`sim_allows_http`, http.rs header). The MTA-STS fetch builds a new client and TLS setup on every call |
| A5 | duplicate (dependency) | A second Postgres client (sqlx) and an archive downloader, pulled in by `postgresql_embedded` for setup, start, stop and `create_database` | `Cargo.toml:454`; `moqui-drivers/src/embedded.rs:25-26, 254-258, 956-987`; exclusive.py: 22 packages reachable only through it (sqlx, sqlx-core, sqlx-postgres, sqlx-macros, sqlx-macros-core, postgresql_archive, postgresql_commands, reqwest-middleware, reqwest-retry, reqwest-tracing, retry-policies, whoami, dotenvy, ...) | Run `initdb` and `pg_ctl` directly; embedded.rs already runs `pg_ctl reload` itself (:1445) and stages the archive. Use the crate's own pgwire client for `database_exists` and `create_database` | M | Startup path of every embedded install. Needs the embedded tests on Linux, macOS and Windows. Not built |
| A6 | copy, bypass | Time and truth helpers that duplicate documented globals | `ms`: `base/framework/service/org/moqui/admin/ConfigurationLib.js:11`, `AccessHistory.js:29`, `Identity.js:38` vs `ec.user.timestampMillis` (docs/dev/JS-Globals.md, Dates and times). `yes`: `admin/ConfigurationProtocols.js:54` (`true/y/yes/1`, any case), `call/Voicemail.js:60` (`true`, `'Y'`, `'true'`), `admin/OperationJobs.js:69` (`'Y'` only) vs `basicConvert(v, "Boolean")`. In-effect checks: `admin/Identity.js:47` (`open`), `agent/AgentEval.js:112` (`active`, compares with `ms`) vs `filterMapListByDate` / `conditionDate` | Use `ec.user.timestampMillis`, `basicConvert(..., "Boolean")` (or one `yes` in the A1 library with a stated truth set), and `conditionDate` in finds | S | They differ. `AccessHistory.ms` reads non-numeric text with `new Date(text)`, `Identity.ms` with `Date.parse`; neither reads zone-less text in the session's zone as timestampMillis does. `yes("y")` is true in one copy and false in two |
| A7 | copy | `now_millis` / `now_ms` written 45 times | Public ones: `moqui-entity/src/hooks.rs:264` (also `now_effective_millis` :272), `moqui-core/src/service/util.rs:56`, `user/login.rs:2529`, `live_settings/mod.rs:134`, `moqui-host/src/logging.rs:495`; private ones in 11 crates, e.g. `moqui-git/src/{events.rs:128,mirror.rs:131,db.rs:148,gc.rs:487,ci/mod.rs:133}`, `moqui-code/src/support.rs:86`, `moqui-collab/src/board.rs:255` | One `moqui_lib::time::now_millis()`; keep `now_effective_millis` where ec.user's effective time is meant | S | Same value (wall clock), two ways (SystemTime vs jiff). Each caller should be checked for whether it meant the effective time |
| A8 | copy | Hex encoders beside `moqui_lib::codec::hex_encode` (used in 49 files) | `moqui-mesh/src/network.rs:27` (exported), `moqui-sip/src/digest.rs:76`, `moqui-git/src/ci/attest.rs:101`, `service/hosting.rs:1738`, `moqui-lib/src/tls_pin.rs:117`, `sigv4.rs:77`, `moqui-xmpp/src/s2s/dialback.rs:53`, `moqui-entity/src/resource/blob.rs:123`, `moqui-ml-api/src/lib.rs:124`, `moqui-tools/src/geo/fetch.rs:145`, `moqui-vault` `text::hex`; also `sha256_hex` in 6 crates (`moqui-lib/src/sigv4.rs:83`, `moqui-core/src/service/chat_bridge.rs:776`, `moqui-tools/src/sql.rs:337`, ...) | Use `codec::hex_encode`. Add `codec::sha256_hex`. moqui-vault (wasm, no moqui-lib) keeps its own | S | Same output. The `format!` versions allocate per byte |
| A9 | duplicate (dependency, code) | Two crypto APIs for the same primitives in application code | aws-lc-rs: SHA-256 in 7 moqui-channels files (`providers/twilio.rs:425`, `sinch.rs:176`, `groupme/mod.rs:271`, ...), HMAC `providers/twilio.rs:59`, `sinch.rs:71`, `moqui-host/src/media/variant.rs:154`, Ed25519 `moqui-channels/src/providers/telnyx.rs:42`, `moqui-host/src/edge_link/member_key.rs:30`, RSA `moqui-mail/src/auth.rs:101-125`. RustCrypto: `sha2` in 138 files, `hmac` in 31, `ed25519-dalek` in moqui-vault, `rsa` in moqui-lib. Local HMAC helpers: `moqui-instance/src/database.rs:102`, `moqui-core/src/script/host/archive.rs:143`, `moqui-lib/src/sigv4.rs:89`, `moqui-xmpp/src/scram.rs:51` | Keep aws-lc-rs as rustls's provider. Write application code on one API: RustCrypto, which wasm (vault, browser) needs anyway. Add `moqui_lib::codec::{sha256, hmac_sha256}` | S-M | No dependency is dropped (aws-lc-rs stays for TLS). This reduces the APIs people must read. Signature formats are tested by provider vectors |
| A10 | duplicate | Per-dialect catalog SQL written three times | `moqui-db/src/sql/catalog.rs:38-92` (columns, indexes, foreign keys of the schema); `moqui-entity/src/entity/meta.rs:875` `existing_constraints`, :918 `existing_fk_columns`, :224 `table_columns`, :1339 `column_names`, :1354 `table_probe` (own SQL at :240, :880-925, :1265-1387); `moqui-tools/src/catalog.rs` (its header says the comparison queries are in moqui-db) | Move meta.rs's queries into `moqui_db::sql::catalog` (entity already depends on db) and share the index and FK queries. Tools keeps its screen probes | M | Postgres index names come from `pg_indexes` in meta.rs and from `pg_class` joins in catalog.rs; whether they list the same set is not checked |
| A11 | copy | HTML/XML text escaping, with no moqui-lib function for it | Rust: `moqui-mail/src/oauth.rs:1935`, `moqui-host/src/test_cmd/report.rs:278`, `moqui-channels/src/jmp.rs:112`, `moqui-collab/src/markdown.rs:1003`, `moqui-lib/src/html_md.rs:182`, `barcode.rs:154`, `xml_edit/mod.rs:442`, `moqui-entity/src/resource/textdiff.rs:433`, `moqui-xmpp/src/framing.rs:235`, `moqui-client/src/offline.rs:1248`, `moqui-desktop/src/browser/capture.rs:96`, `os/entries.rs:148`. JS: `base/framework/service/org/moqui/chat/ChatRich.js:39`, `ChatLocation.js:20`, `ChatCal.js:36`, `Mesh.js:618,1252` vs `WebUtilities.encodeHtml` | Add `moqui_lib::string::{escape_html, escape_xml_text}` next to `encode_for_xml_attribute` (string.rs:133); JS uses `WebUtilities.encodeHtml` | S | Some escape `'`, most do not. In attributes that matters. Check each caller |
| A12 | copy | Client-side localize guard and `{name}` fill copied per screen | `moqui.l10n && moqui.l10n.localize ? ... : text` in 78 files (webroot 18, basic-comms 19, tools 4, dev-aide 6, BOSS 21, PASS 8, example 2), e.g. `base/tools/screen/Maps/Browse.qvue:534`, `base/webroot/screen/webroot/js/WebrootCall.js:42`; `fill` in `base/basic-comms/screen/ChatJoin.qvue:52`, `BasicComms/Panel/ChatPanel.qvue:177`, `BasicComms/Chat.qvue:437` | Add `moqui.l10n.t(text, values)` to MoquiL10n.js (its API list :12-18 has no such call) and use it | S-M | None if the function keeps the "text itself when no catalog" fallback |
| A13 | copy | Refusal result shape `{applied:false, reasonCode, reason}` and hand paging | `refused`: `admin/ConfigurationLib.js:36`, `Access.js:74`, `Devices.js:36`, `maps/MapPackages.js:68`, `MapConfig.js:1358`. Paging: `ConfigurationLib.js:71-75`, `AccessCapabilities.js:443`, `DataTransferImports.js:386`, `OperationJobs.js:362`, `Audit.js:517` vs `CollectionUtilities.paginateParameters` / `paginateList` (JS-Globals.md, CollectionUtilities) | Put `refused` and one `page` in the A1 library. Where screens read `*PageIndex` etc., use `paginateParameters` | S | Page sizes differ: ConfigurationLib 50 by default and at most 100 (`ConfigurationLib.js:72`), paginateParameters 20 (JS-Globals.md:330) |
| A14 | duplicate (doc rot) | Stale comments on where the Postgres client lives | `Cargo.toml:448-466` speaks of "moqui-host's blocking client", `crates/moqui-host/build.rs`, `db/embedded.rs`; the code is `moqui-drivers/src/{pgwire.rs,embedded.rs}` and `moqui-drivers/build` | Update the comments | S | None |

## 3. Details

**A1. One framework script library.** Practices-App-Dev §4 (docs/dev/Practices-App-Dev.md:262-264) asks for "one library
module" per area, and the framework follows it within an area: ConfigurationLib.js is imported 13 times, OperationLib.js 7
times, DataTransferLib.js 3. Across areas there is nothing shared, so `chat/`, `maps/`, `call/`, `admin/` and the Tools
templates each start with their own `find`/`one`/`rows`/`text`/`blank`/`nowMs`. `ConfigurationLib.js:7-22` and
`EntityLib.js:6-25` open with the same five lines. EntityLib's header (`EntityLib.js:1-3`) describes generic helpers
("entity reads without artifact authorization ..., service calls and probes, ... refusals with reason codes, ...
paging, and operation keys"). Its `denied`, `reasonCode`, `check`, `errorsError`, `call`, `probe` and `json`
(`EntityLib.js:51-110`) are framework conventions (JS-Core-API.md:204-212), and BOSS reaches into Mantle's ledger
folder for them (`addon/mr-boss/service/ironstone/warehouse/Facilities.js:6`, `Returns.js:11`). Proposal: a framework
module (for example `component://framework/service/org/moqui/ScriptLib.js`) holding the app-agnostic part. EntityLib
re-exports it so its 436 importers keep working. Do not make these script globals: a global `find` that turns off
authorization would be easy to misuse. Only add a global where it mirrors an existing Java helper. The Mantle and BOSS
copies are Part B and C. This finding gives them the place to move to.

**A2. Refusals that become faults.** JS-Core-API.md:209-212: an error with no `moquiRefusal` or `moquiErrorKind` is a
fault, which the web answers with 500 and a client retries. `Readiness.js:39-43` sets `error.reason` but no mark, and it
throws from top-level guards (`Readiness.js:72`: `if (!ec.user.hasPermission(OVERVIEW)) denied("PERMISSION_DENIED", ...)`).
`MapProviders.js:1138-1142` and `MeshRadio.js:170-174` do the same. EntityLib's `denied` (`EntityLib.js:55-60`) sets
`moquiRefusal = true`. Not run, so the status code is inferred from the documented rule.

**A3. Backoff.** The three `Backoff` types all compute "half the step plus jitter of the other half, doubling to a cap"
(`moqui-lib/src/reconnect.rs:53-58`, `moqui-host/src/link/backoff.rs:43-48`) or "doubling between min and max"
(`moqui-helper/src/process/supervise.rs:53-75`). host's `jitter()` (`link/backoff.rs:55-64`) is lib's `jitter()`
(`reconnect.rs:63-72`) copied. Core has four more doubling functions and llm two. Jitter comes three ways: RandomState
hash (lib, host), SHA-256 of the push id and attempt (`chat_push.rs:223-225`, deterministic per push), and llm's own
(`classify.rs:364`). The fixed tables (`chat_bridge.rs:95`, `a2a/push.rs:64`, `client/sync/outbox.rs:83`,
`channels/mesh/mod.rs:107`) are product decisions and can stay as data passed to one type.

**A4. HTTP clients.** `moqui_lib::http` exists so that every outbound call goes through one sim check, one body cap and
one address guard (its header, http.rs:14-40). The host's SSO and IPP clients copy the guard setup word for word
(`sso.rs:71-85` and `ipp.rs:98-112`: two `OnceLock` slots, `no_proxy().dns_resolver(PublicOnly)`, no redirects). The
MTA-STS fetch (`mx.rs:1488-1507`) builds a new blocking client on every call and caps the body itself. The Rspamd call
(`smtp.rs:2280`) builds a new async client on every message. Its server is configured by an admin, so an address guard
would be wrong there, but the client could be shared. They are async because the host is async; `RestClient::open_abortable` already
runs async reqwest behind the same settings (http.rs:20-27), so an async entry is a small addition. The CLI clients
(`tui_remote.rs`, `term_cli.rs`, `devtools_remote.rs`, `vault_cmd/remote.rs`) and the app clients (`moqui-client`,
desktop, mobile) are a different case (a user's own server, cookies) and already share `moqui_lib::remote_login`.

**A5. Embedded Postgres.** `moqui-drivers` runs Postgres on its own blocking client (`pgwire.rs`, `postgres.rs`, on
`postgres-protocol`). `postgresql_embedded` (with `blocking`) is used only for `PostgreSQL::new/setup/start/stop` and
`database_exists`/`create_database` (`embedded.rs:254-258, 950-987`). Those two run through sqlx, which brings tokio, a
second SCRAM and TLS path and proc-macros. The archive is `include_bytes!` of a file build.rs stages (`embedded.rs:38`).
postgresql_archive's download stack (reqwest-middleware, reqwest-retry) is built and never called. embedded.rs already
writes its own initdb password file (:914-923, :1261), sets pg_ctl options (:1149) and runs `pg_ctl reload` (:1445).
Owning setup, start and stop takes about 200 lines, and 22 packages leave the graph.

**A10. Catalog SQL.** moqui-db's `schema_catalog` (catalog.rs:92) gives whole-schema columns, indexes and foreign keys
per dialect for the schema comparison. On startup, moqui-entity's table check (meta.rs) asks the same catalogs with its
own SQL. `existing_constraints` (:875) reads index names from `pg_indexes` and constraint names from
`information_schema.table_constraints`. `existing_fk_columns` (:918) joins `pg_constraint`/`pg_class`. `column_names`
(:1339) and the probes (:1354-1400) are per table. A dialect fix (a MySQL 8 change, a new dialect) must be made in both
places. moqui-tools keeps its own probes on purpose (catalog.rs header: entity cannot depend on tools), but the
comparison queries are already shared through moqui-db. moqui-instance's database check (`database.rs`) is a fourth,
smaller set and was not compared.

**A12. Client l10n.** MoquiL10n.js installs `moqui.l10n` and is added by both shells (`webroot/screen/webroot/qapps.xml:605`,
`PublicShell.xml:36`). The guard is there for pages that load without it. A `moqui.l10n.t(text, values)` that localizes
and fills `{name}` would replace the `t`/`L`/`fill` trio in each screen. The BOSS and PASS copies are Part C's.

## 4. Checked and not redundant

- **Messaging.** Every bridge implements `moqui_core::service::chat_bridge::ChatBridgeAdapter` (`chat_bridge.rs:382`):
  JMP, SIM, mesh, BlueBubbles and GroupMe in moqui-channels, XMPP in `moqui-host/src/xmpp/s2s.rs:1195`. Push goes one
  way: `chat_push_transport.rs` calls `fcm` and `web_push` and the RFC 8291 code in `notify/push_crypto.rs`. Mail is
  moqui-mail behind the `send#EmailTemplate` interface. The top-level `org/moqui/EmailServices.xml`, `ImageServices.xml`
  and `EntityServices.xml` are `type="interface"` files that the `mail/` and `impl/` files implement (Moqui's
  convention), not copies. `tokio-xmpp` is a dev-dependency of moqui-host (`Cargo.toml:340,349`), a test client
  against the framework's own XMPP server.
- **Mesh.** `moqui-mesh` is the codec and links. `moqui-channels/src/mesh` (the server's adapter) and
  `moqui-client/src/mesh` (an app's radio) both build on it (`moqui-client/src/mesh/driver.rs:20-48`). The two `line.rs`
  files are the two ends of one line protocol.
- **ML.** `moqui-ml-api` says it is "implemented once" for the gateway and the helper's serve mode, and moqui-llm's
  gateway uses it (`moqui-llm/src/gateway/local_chat.rs:42-45`). moqui-ml-proto builds on moqui-helper's supervisor.
  `moqui-llm/src/provider/*` are the client side of other providers.
- **Reports.** Business datasets are DataDocuments (`moqui-report/src/business.rs:4`). Drill and delivery reuse the
  dashboard engine. The Tools templates `ReportDelivery.js` and `ReportAlerts.js` are presentation only and call
  ReportServices (their headers). CalcGrid reads through moqui-tools' data grid. Semantic find
  (docs/ui/Semantic-Find.md) is a page-text feature with no relation to reports.
- **Clients.** The desktop and mobile scheme handlers are thin hooks over `moqui_client_tauri::scheme`
  (`moqui-desktop/src/scheme.rs:1-4`, `moqui-mobile/src/scheme.rs:1-3`). Passkeys share `moqui_vault::passkey` and
  `fill`. Keystores differ by platform.
- **Git.** dev-aide's `git.rs`/`vcs.rs` run the developer's own git CLI on working trees by design (design-dev-aide D5:
  their config, hooks, signing) and harden it with `moqui_lib::git_read::harden` (`dev-aide/src/git.rs:197-198`).
  moqui-git (gitoxide) serves the server's repositories. Blame, diff and log exist in both for those two targets.
  Tools' ServiceDetail links to Dev AIDE's artifact doc when it is mounted (`base/tools/screen/Tools/Service/ServiceDetail.xml:34`).
- **SQLite.** One rusqlite (0.43) with four separate jobs: the scripts' `sqlite` host (core), the browser's database,
  the client's offline store, and ETL snapshots (tools).
- **Transitive duplicates.** Of 51 multi-version packages, none is a direct dependency in two versions. base64 0.13
  comes only through tokenizers' `spm_precompiled` (moqui-ml), 0.22 through axum, imap, postgres-protocol and
  rsipstack, and 0.23 is the workspace's. chrono comes through ironcalc, imap, parquet and russh-util; jiff is the only
  direct date crate (21 crates). `ring` is reached only through hickory-proto, quinn-proto and rustls-webpki, and has
  no direct use. `time` comes through cookie, rcgen and hickory. Removing any of these means changing upstream
  crates, which is not worth it.
- **`Date.now()` in framework JS** (55 uses, 15 of them in `ui/HomeServices.js`): mostly the age of in-memory cache
  entries, where the wall clock is right.
- **Mantle's ledger also handles operation keys** (`EntityLib.operation`/`complete`): these are M6 and stay out of A1's
  move.

## 5. Covered by the data model review

- Leases written per crate on `NamedLock` (`moqui-git/src/lease.rs`, `moqui-mail/src/sync.rs:977` with its own
  `Lease`, `moqui-channels/src/lease.rs`, `moqui-host/src/sip/trunk_lock.rs`, `acme/store.rs`): M8 and F8 (one
  `moqui_core::cluster::lock`; mail's sync lease is not on it yet).
- `BucketCounter.js` and `adjust#BucketCounter`, `AccountAttempt`: M8.
- `OperationReceipt.js`, `claim#ClientRequest`, EntityLib's `operation`/`beginPosting`: M6.
- Delivery workers and their retry tables (`chat_push.rs`, `chat_bridge.rs:95`, `service/outbox.rs`,
  `client/sync/outbox.rs`, `a2a/push.rs`): M7 (deliveries and queues). A3 covers only the backoff code.
- Hard-coded group names and `isInGroup` in framework services (pattern scan: framework 38 and 20): not part of a data
  model decision. Left to Part D as a cross-layer item and not developed here.

## 6. Not checked

- Whether `quinn` (HTTP/3) is actually linked: the lock lists it under reqwest, but the lock is a superset across
  features and targets. Run `cargo tree -e features -i quinn` when online.
- The lockfiles of `moqui-mobile` and `moqui-client-tauri` (separate workspaces).
- The 77 long script bodies in basic-comms services and the 305 dev-aide native services, one by one. Only their
  helper copies were counted.
- Whether A10's catalog queries return the same sets, A2's status codes at runtime, and anything that needs a build.
- moqui-instance's catalog SQL, moqui-vault vs moqui-vault-server (layering assumed from Cargo deps), and the tools
  screens' 241 entity-find uses (Part C).

## Framework index

What the framework already provides, for Parts B and C to test "skips the framework". Doc paths are under `docs/`.

Script globals and helper objects (dev/JS-Globals.md)
- `basicConvert(v, type)`: conversion and truth (`"Boolean"`: true for `true`/`y` in any case, or a nonzero number). Replaces `yes`/`flag`/`truthy`.
- `compare(field, op, value, toField, format, type)`: `empty`/`not-empty` replace `blank`. `"Timestamp"` compares times.
- `orderMapList`, `filterMapList`, `filterMapListByDate(list, from, thru, valid)`: sorting, filtering, in-effect rows.
- `toDecimal`, `toNumber` (Decimals): money math. Replaces `dec`/`zero`/`number`.
- `ObjectUtilities.isEmpty`, `compareLike`, `toPlainString`, `addNumbers`.
- `CollectionUtilities.paginateParameters` / `paginateList`, `getMapArrayListValues`, `addToBigDecimalInMap`, `mapMatchesFields`, `mergeNestedMap`.
- `StringUtilities.base64*`, `camelCaseToPretty`, `cleanHtml`/`cleanMarkdown`, `regexTest` (linear time), `paddedNumber`, `masker`, `getRandomString`.
- `WebUtilities.encodeHtml`, `encodeHtmlJsSafe`, `isSameOriginRedirect`, `isSafeSinglePathSegment`, `ipMatches`.
- `UserSecurityChecks` (JS-Globals.md §UserSecurityChecks), `MNode`, `EdiHandler`, `SftpClient`.

ec facades (dev/JS-Core-API.md)
- `ec.user.nowTimestamp`, `timestampMillis(v)`, `getNowCalendar()`, `setEffectiveTime`: use these instead of `ms`/`nowMs`/`Date.now()` for business time.
- `ec.user.hasPermission(id)`: the rule (Practices-App-Dev §3). `isInGroup` is not for services.
- `ec.user.randomString`, `randomCode`, `singleUseCodeHash`, `serverGrant`/`checkServerGrant`, `totp*`: tokens. Not record ids.
- `ec.user.getPeriodRange/Label/Description`: period math.
- `ec.l10n.localize`, `format(v, pattern, locale, zone)`, `formatCurrency`, `roundCurrency`, `parseTimestamp`, `addPeriod`: replaces `L`, `dateText`, `money`.
- `ec.message.addError(msg, class)`, `addFault`, `errorClass`, `errorMark`, `isFault`: refusal vs fault. Use with A1's `denied`.
- `ec.resource.expand(text, loc, map, localize)`: replaces `say`/`fill`. Also `script(location)` for library modules, `template`, `getContentType`.
- `ec.entity.find(...).conditionDate(from, thru, moment)`, `useCache`, `forUpdate`, `fastFindOne`; `ec.entity` data loader and writer.
- `ec.service.sync()...disableAuthz()`; `ec.service.rest()` (RestClient, JS-Core-API §RestClient) for HTTP instead of a hand fetch.
- `ec.cache.getCache(name)`: `get`/`put`/`putIfAbsent` with conf expiry, instead of `{at: Date.now()}` entries.
- `ec.transaction`, `ec.artifactExecution.disableAuthz()`/`authzDisabled()`, `ec.makeNotificationMessage()`, `ec.search`, `ec.llm`, `ec.vault`.

Framework services worth reusing (dev/JS-Framework-Services.md)
- `org.moqui.impl.BasicServices`: `find#Enumeration`, `get#EnumsByTypeForDropDown`, `find#StatusItem`, `find#StatusFlowTransitionToDetail`, `get#GeoRegionsForDropDown`, `convert#Uom`.
- `org.moqui.edge.ClientSyncServices.claim#ClientRequest` / `store#ClientRequest`, and `OperationReceipt.js` `once`/`confirm`: keyed retries (§Retrying a keyed action).
- `org.moqui.impl.SystemMessageServices.queue#SystemMessage` / `receive#IncomingSystemMessage`: system-to-system messages with retry.
- `org.moqui.EmailServices.send#EmailTemplate` (interface, moqui-mail) and `SmsServices.send#SmsMessage`.
- `org.moqui.ui.NotificationServices` and `ec.makeNotificationMessage()`: user notifications, Web Push and FCM.
- `org.moqui.ui.StatusServices.get#StatusBar`: a record's flow stages and transitions (with the `status-bar` widget).
- `org.moqui.impl.ExpressionServices`: decimal formulas.
- `org.moqui.resource.FileServices`, `TrashServices`, `WikiServices`, `CollabServices`: files, trash, wiki, co-editing.
- `org.moqui.report.ReportServices`: datasets, dashboards, drill, schedules, alerts. Mount the Tools Dashboards screens (tools/Monitoring.md, "Mounting the report screens").
- `org.moqui.search.SearchServices` and `ec.search`: DataDocument search, including the shell palette (`palette-type`).
- `org.moqui.chat.*` bridges and `basic-comms` provider interfaces (`org.moqui.comms.ProviderInterfaces`): record links, contact cards, inbox sources.

Screen and form widgets (framework/xsd/mr-xml-screen.xsd, mr-xml-form.xsd; ui/Qvt-Client.md)
- Layout: `container-box` (box-header, box-toolbar, box-body), `container-row`/`row-col`, `container-panel`, `container-split` (list beside detail), `container-dialog`, `dynamic-dialog`, `dynamic-container`, `button-menu`, `subscreens-panel`/`subscreens-menu`.
- Repetition and modes: `section`, `section-iterate`, `section-include`, `render-mode` with `text type=...` (per mode). Use a widget, not raw qvt markup with an empty tui twin.
- Record panels: `chatter`, `record-files`, `status-bar`, `context` (quick create), `html-view`, `markdown-view`, `code-view`, `map-view`.
- Home and dashboards: `dashboard`, `number-card`, `nav-card`, `saved-find-pins`, `recent-records`, `report-panel`, `report-dashboard`, `report-embed`.
- Forms: `form-list` (with `row-actions`, `header-field`, saved finds), `form-single` (`field-layout`, `field-row`, `field-group`), `auto-fields-entity`/`auto-fields-service`, `widget-template-include`.
- Fields: `display`, `display-entity`, `link`, `label`, `image`, `drop-down` with `entity-options`/`list-options`/`dynamic-options` and `depends-on`, `date-find`, `date-period`, `range-find`, `text-find`, `scan-input`, `editable`, `visible-when`, `require-when`.
- Shell hooks: `shell-providers`, `palette-action`/`palette-source`/`palette-type`, `quick-create`, `today-source`, `notification-topic`, `ext-action`/`ext-panel`, `keymap`, `assist-prompt`.
- Not provided (asked for by the plan's early example 4): a list or card item widget that renders in both qvt and tui. Candidate for the framework.

Client JS (base/webroot/screen/webroot/js)
- `moqui.l10n` (MoquiL10n.js:12-18): `localize`, `format`, `formatCurrency`, `formatZoned`, `dayKey`. No `t(text, values)` yet (A12).
- `MoquiFind.js` (`moqui.find.attach`, ui/Semantic-Find.md): find by meaning on a page.

Rust (dev/Practices-Rust.md §1)
- `moqui_lib`: `codec::{hex_encode, constant_time_eq, fnv1a}`, `reconnect::{Backoff, jitter}`, `http::{RestClient, PublicOnly}`, `remote_login`, `git_read::{harden, isolate}`, `string::{encode_for_xml_attribute, url_encode_if_needed}`, `cron`, `cache` (with `Clock`), `object::basic_convert`, `sigv4`, `s3`, `docker`, `safe_html`, `html_md`, `markdown`.
- `moqui_entity::hooks::{now_millis, now_effective_millis}`; `moqui_core::cluster::lock` (leases, M8); `moqui_core::extension` (how a framework crate adds services).
