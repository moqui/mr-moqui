# MR Moqui stack: redundancy review above the data model

Date: 2026-12-14. Read-only review; nothing was built, run, pushed or changed in any repository.

Checkouts reviewed (public, anonymous clones):

| Repository | Commit | Layer |
|---|---|---|
| mr-moqui | 0295f52 "Data model review: what the first wave finished, and what is left" | tools (Rust crates, framework, tools, webroot, basic-comms, dev-aide) |
| mr-mantle | 6b89c35 | logic |
| mr-boss | e98fc7c | logic in app services, UI |
| mr-marble | b3345fe | UI (Simple Screens), some logic in screens |
| mr-pass | b9dae1e | public UI (Forum, Shop, Smithy, Billing) |

This extends `plans/archive/Data-Model-Review.md` upward. Anything that review already decides was skipped: content (M1), notes (M2),
record references (M3), policies (M4), approvals (M5), operation receipts (M6), deliveries (M7), locks, counters, tokens and
shares (M8), status flows and consent (M9), legacy versus new (M10), organization ownership (D1) and period ids (K1). Where a
finding here touches one of those, it says so.

The judging rules are the ones in `docs/dev/Practices-App-Dev.md` and `Practices-Rust.md`: use Mantle before adding to it, no
pass-through services, permissions not groups, sequenced ids, no authorization by caller, filter in the find, one library
module per area, and the documented script globals.

## How to read this

- Each finding has an id that points to its part file, where the evidence (file and line), size, risk and proposal are:
  - `A*`: [parts/A-tool-layer.md](parts/A-tool-layer.md), mr-moqui crates and base components.
  - `B1-*`: [parts/B1-mantle-core.md](parts/B1-mantle-core.md), Mantle accounting, ledger, order, product, party, shipment, facility.
  - `B2-*`: [parts/B2-mantle-other.md](parts/B2-mantle-other.md), Mantle work, humanres, request, forum, Smithy, public, marketing, EDI.
  - `C1-*`: [parts/C1-boss-marble-logic.md](parts/C1-boss-marble-logic.md), BOSS and Marble app services and screen logic.
  - `C2-*`: [parts/C2-screens-pass.md](parts/C2-screens-pass.md), screen markup across all components, and PASS.
- Size: S is a few files, M a module or a pattern across one component, L a pattern across components.
- "Behavior" means the copies give users different answers today, not only that code is repeated. Those come first.
- The raw candidate counts behind the parts are in [scan/pattern-scan.md](scan/pattern-scan.md) (scanner: `scan/scan.py`).
- The original plan, with the early examples, is [plan.md](plan.md).

Every file and line cited in the parts was read by the agent that wrote it. I spot-checked five (B2-1 schema hashes, B1-7
`personCall`, C2-2 colors, A5 `postgresql_embedded`, C1-1 Marble's aging defaults); all five held.

## Fix first

Ranked by what a wrong answer or a bypass costs a user, then by how much code it removes.

1. **B2-3, money rule copied without the client exclusion (security, M).** "Manages money" is
   `!PROJECT_CLIENT && (ADMIN || TIME_ENTRY_RATE)` in `check#Money`, but 10 inline copies drop the `PROJECT_CLIENT` part. A
   client contact who also holds `TIME_ENTRY_RATE` sees estimates, billing shares and rates through the copies. BOSS adds a
   third and fourth version (C1-4). Fix: every caller uses `check#Money`; BOSS's manager rule becomes a permission.
2. **C1-1 and C1-2, aging and "overdue" computed four ways (behavior, L).** Three Marble screens compute aging in the screen,
   with invoice date instead of due date, bucket edges one day apart, no due schedule, the user's zone instead of the
   organization's, no credit-memo sign and currencies summed. BOSS Accounting uses Mantle `run#Aging`; BOSS Collections defines
   overdue itself from `dueDate`, so a customer with a late installment is dunned and fails the credit check but is missing
   from the work list. Fix: Marble's screens and BOSS Collections read Mantle's aging service.
3. **A2, permission refusals surface as 500s (behavior, S).** `denied()` copies throw a plain Error without the refusal mark,
   so clients see a fault and retry. Three files. Fix: use the framework's refusal.
4. **B2-8 and B2-9, mail authentication and file intake written more than once, the weaker copy in the framework (security, M).**
   The framework's message check accepts a DMARC pass in any Authentication-Results field naming its authserv-id, not only the
   topmost, and ignores DKIM; ForumCore has the careful parser. Forum attachments are accepted by declared type, without the
   leading-bytes check PortalMedia does. Fix: move ForumCore's parser into the framework; one intake path. Both need a security
   read before and after.
5. **B1-7, B2-2, authorization by caller stack (rule break, L).** `EntityLib.personCall` and `WorkAccess.mantleCaller` look at
   `ec.artifactExecution.getStackArray` to decide whether a check runs (32 + 4 call sites). A renamed service silently changes
   who is checked. Fix: explicit parameters or service-level `authenticate`/authz settings; needs a careful pass over jobs,
   data loads and Mantle-to-Mantle calls, which rely on it today.
6. **C1-3, C1-4, C1-15, B1-12, B2-4, groups as authority (rule break, L).** About 140 `isInGroup` checks remain in services
   and screens (scan count), 67 of them `isInGroup('ADMIN')` in BOSS. Product's `ProductAccess.systemAdmin` gives ADMIN every
   permission and is loaded by the ledger. BOSS has 13 copies of an "may open this app" check that re-reads
   `ArtifactAuthzCheckView` in JS instead of `isPermittedOwn`. Fix: seed permissions (forum operator, Smithy operator, project
   manager, sees money) and replace the checks; delete the 13 copies once `isPermittedOwn` is confirmed to honor a disabled
   authz the same way (C1-3's open question).
7. **B1-1 and B2-15, party names that skip the privacy rule (behavior, M).** `EntityLib.partyNames` hides another user's
   private contact; about 25 local readers do not, and the three ways also disagree on name order and middle names.
8. **B1-5, B1-4, B1-6, B1-13, B2-7, C1-7, C1-9, C1-11, B1-9, C2-2, C2-10: one business answer, several results (behavior, M
   each).** Order totals, unit conversion, which email a customer gets, available stock, holidays, minimum stock, sales summary
   currencies, "open" status sets, invoice status sets, status colors, invoice print. Each is listed under theme 3 with what
   differs. Fix each by pointing callers at the Mantle service that already exists.
9. **B2-10, B1-15, random ids and random operation keys (rule break, M).** Forum and Smithy make 56 kinds of record id with
   `randomString`, including `CommunicationEvent` rows; random operation keys mean a retried release posts twice. Fix: sequenced
   ids and keys derived from the operation.
10. **A1 + B1-2/3 + B2-16 + C1-10 + C2-8, one script helper library (cleanup, L, highest line count).** The same dozen helpers
    are written hundreds of times with drift that changes results (`text` returns null in 43 Mantle files and `""` in 25;
    `dec("")` throws in 23 and is 0 in 11). Fix: a framework value-helper library from EntityLib's app-agnostic half; Mantle
    keeps the record-aware half.

## Theme 1: copied script helpers in every layer

The largest redundancy by volume, and the root of several behavior differences.

| Layer | Finding | What is copied |
|---|---|---|
| framework, tools, basic-comms, dev-aide | A1, A6, A12, A13 | `find`, `one`, `ms`, `text`, `blank`, `nowMs`, `rows` in 166 modules; `ms` beside `ec.user.timestampMillis`; the l10n guard in 78 files; the refusal shape and hand paging |
| Mantle core | B1-2, B1-3, B1-16 | 32 `enumText`, 13 `statusText` (uncached, unlocalized), 68 `blank`, 68 `text` in two meanings, 34 `dec` in two meanings, 10 `dayText` with a fixed English pattern |
| Mantle other | B2-13, B2-16 | `toMillis` 34 times (server zone, not session zone), `isAdmin`, `partyName`, `yes`/`flag`/`truthy` accepting different words, `likeText` escaping two ways |
| BOSS, Marble | C1-10 | `blank` in 39 files (5 forms; one returns a string), `number` 15 (0 vs null), `quantityText` 21 (5 forms); BOSS ProductsLib re-implements Mantle EntityLib |
| Screens | C2-8, A12 | the `t` localize wrapper in 42 `.qvue` files, `dayNum` in two variants, a byte-size formatter about 13 times |

Scan totals for the most common names (files with a local definition, tests excluded): `text` 252 (21 variants), `blank` 231 (8),
`nowMs` 119, `L` 100, `enumText` 94, `find` 66, `dec` 65, `statusText` 61, `one` 58.

Proposal:
- A framework script library (or more globals) for value helpers: blank, text, number and decimal parsing, time to millis
  in the session zone, day text through `ec.l10n.format`, the localize guard, a refusal result and paging through
  `CollectionUtilities.paginateParameters`.
- Mantle's EntityLib keeps the record-aware helpers: party names with the privacy rule, cached enum and status descriptions,
  `active`/`current`.
- Pick one meaning per name and record it in `docs/dev/JS-Globals.md`. The drift is the risk: replace a copy only after
  checking which meaning its callers expect, module by module, and run that module's specs.
- Inline `<script>` service bodies (B1-11: 127 party services, ~7,500 lines; B2-13: ~205 work services) cannot share helpers,
  which is why they each redefine them. Moving their bodies into area modules is the step that makes the library usable.

## Theme 2: authorization done outside the framework

| Finding | Pattern | Where |
|---|---|---|
| B2-3 | money rule copied without its exclusion | 10 copies in Mantle work; C1-4 adds BOSS versions |
| C1-4, C1-15, B1-12, B2-4 | group membership as authority | ~140 `isInGroup` (Mantle 38, BOSS 74, framework 20); 180 hard-coded group names in services and screens |
| B1-7, B2-2 | authorization by caller stack | `EntityLib.personCall` (32 sites), `WorkAccess.mantleCaller`, two guards that pass a write when a named service is on the stack |
| C1-3 | app access check re-implemented in JS | 13 BOSS copies reading `ArtifactAuthzCheckView` |
| B2-5, B2-6 | the same access rule twice, reading different data | task-without-project rule; raw `PrtManager` rows vs People's `linesOf` (a replaced manager still approves timesheets) |
| A2 | refusals that are not refusals | `denied()` copies give a 500 |
| B2-8, B2-9 | security checks written twice, one weaker | sender authentication, file intake |
| C2-7, C2-13, C2-14 | client and PASS bypasses | raw `fetch` that skips `moqui.request`'s CSRF and token handling; PASS's 7 own HTML escapers and 46 hand-written session-token fields; PASS's own session message keys |

Data model link: D1 (organization ownership) and M9 (status flows) are decided there; these findings are about who may act,
not about what is stored.

## Theme 3: one business answer, computed several ways

Each row is a case where a user can see two different numbers or lists for the same question.

| Question | Findings | What differs | The one to keep |
|---|---|---|---|
| How old is this receivable? | C1-1, C1-2 | date basis, bucket edges, due schedule, zone, credit memos, currencies | Mantle `run#Aging` / `Aging.pastDue` |
| What does this order cost? | B1-5 | `selectedAmount` ignored, three rounding rules | `get#OrderItemTotal`, `get#OrderPartTotal` |
| What is this in another unit or currency? | B1-4 | tie-breaking, inverse-rate rounding (12 places vs scale 10) | framework `convert#Uom` |
| Which email does this customer get? | B1-6 | five local rules | `get#PrimaryEmailAddress` |
| How much can we promise? | B1-13 | other owners' stock counted, pools ignored, float sums | `get#AvailableInventory` |
| Is this below minimum stock? | C1-7 | ATP vs on hand vs net of supply | Mantle SupplyPlanning |
| Is this a working day? | B2-7 | six computations; holiday calendars applied in different orders | `work/BusinessTime.js` |
| What were sales? | C1-9 | one currency with a literal `'USD'` fallback, no currency, a row per currency | Mantle sales summary services, with an explicit currency rule |
| Which cases, returns, invoices are "open" or "issued"? | C1-11, B1-9 | literal status sets with different members | status groups in seed data, read by one function |
| What color is this status? | C2-2 | 66 maps; `InvoiceReceived` is warning in Bills and Payables, grey-7 in Receivables | `StatusItem.statusColor` via `get#StatusColors` (Mantle seeds none yet) |
| What does the invoice look like? | C2-10 | Projects prints its own HTML but emails Mantle's PDF | Mantle `get#InvoiceOutput` with `projectBilling` |
| Who is this party? | B1-1, B2-15 | privacy rule, name order, middle name | `EntityLib.partyNames` |
| What was this asset worth on a past day? | C1-12 | Marble uses today's cost; Mantle restores the cost | Mantle ledger report service |
| How far along is this receipt? | C1-13 | Warehouse ignores held quantity and unit factors | Mantle `PurchaseReceipts.js` |
| Can this person start a timer? | B2-19 | one path has no one-running-timer rule | `start#Timer` only |

Several of these are single screens or modules that predate the Mantle service; the fix is a caller change, not new logic.
Pass-throughs to delete along the way: C1-8 (`create#InvoiceCredit`, which also cannot pass three parameters Marble needs),
and the 28 pass-through candidates in the scan (not reviewed one by one).

## Theme 4: screens building markup the framework should provide

| Finding | Size | What is hand-built | Missing in the framework |
|---|---|---|---|
| C2-1 | L, mechanical | 657 status chips in 453 files, 50 shapes; 162 have no html twin, so html, csv and print show nothing | a status chip widget (text, tone, icon) with qvt, tui and html output |
| C2-3 | M | 201 empty `tui` twins in 40 files; lists, cards and banners spliced from qvt markup | list, card and banner widgets; the terminal currently shows loose labels |
| C2-9 | M | 91 `*Html =` strings built in screen actions, shown through `${xxxHtml}` | same widgets; the tui twin shows the HTML as text |
| C2-4 | S | AcceptInvitation writes three forms as `<m-form>` | a fix to `form-single` transition URLs under a token route |
| C2-5 | M | Drive file picker: 4 client and 3 server copies | one picker component and one service |
| C2-6 | M | location sender 3 times; one ignores two refusal codes | one client module |
| C2-11, C2-12 | M | shared detail screens branching on `appRoot` (24 tests in one screen); dashboards in 119 long screen scripts | per-app context through screen extend or an app service |
| C2-13 | L | PASS: ~960 lines of HTML string building, 210 hand-written inputs, 7 escapers | PASS on html-mode screens and form widgets |

Counterexamples worth copying: BOSS Insights reuses the tools dashboard screens; Chatter and record files use
`transition-include`; whiteboards and code editors share `m-whiteboard` and `m-code`.

C2-1 and C2-3 together are the biggest UI change and the most mechanical once the widgets exist. They also fix the "every
screen works in qvt and tui" rule in practice, which these screens break quietly.

## Theme 5: tool layer duplicates and dependencies

| Finding | Size | Duplicate | Proposal |
|---|---|---|---|
| A3 | M | backoff and jitter in 15+ places, one `jitter()` body copied exactly | one `moqui_lib` backoff type; keep each caller's numbers. Delivery retries overlap data model M7 |
| A4 | M | hand-built reqwest clients that skip the sim guard; MTA-STS builds a client per call | `moqui_lib::http` everywhere |
| A5 | M | `postgresql_embedded` pulls a second Postgres client (sqlx) and a downloader, 22 packages, for setup, start, stop and create database | do those steps with the existing pgwire client and own process control; needs embedded tests on Linux, macOS and Windows |
| A7, A8, A11 | S | `now_millis` 45 times, hex encoders beside `codec::hex_encode`, HTML/XML escaping with no shared function | use or add the `moqui_lib` function; check each escaper for `'` in attributes |
| A9 | S-M | two crypto APIs for SHA-256 and HMAC in application code | one API; aws-lc-rs stays for TLS either way |
| A10 | M | catalog SQL per dialect written three times | one catalog module in moqui-db |
| A14 | S | stale Cargo comments on where the Postgres client lives | edit the comments |

Not redundant (checked): chat bridges all implement `ChatBridgeAdapter`; mesh layering; ML API; the framework's interface
service files; git under Smithy; Markdown and HTML cleaning; business time and event recurrence.

## Theme 6: queries and ids that skip the framework

| Finding | Pattern |
|---|---|
| B1-8 | 175 date filters in JS after reading whole lists, against 8 `makeConditionDate` and no `filterMapListByDate`; unbounded on prices, relationships and contact history |
| B2-14, C1-2, C1-6, C1-7 | `limit(1000/2000)` then filtering in JS, which drops rows past the cap |
| B2-20 | forum search: case-sensitive `like` over post HTML, visibility checked after paging |
| B2-17 | 19 hand-made revision tokens in 14 variants plus 21 `stampOf`, beside `optimistic-lock="true"` (data model M8 covers locks; this is the service side) |
| B2-10, B1-15 | `randomString` record ids and operation keys (44 scan hits) |
| B1-10 | copied parameter unions (45 in, 23 out repeated in 9 services) instead of an interface |
| B2-1 | forum and Smithy validate one `input` map against their own schemas; PASS has byte-identical copies of both schemas |
| B2-11, B2-12, B2-18 | two redirect implementations, two git front ends, request-to-requirement written twice. B2-11 is the data model review's unchecked "Redirects" candidate, now confirmed in code |

## Early finds from the plan, and where they ended up

| Early example | Now |
|---|---|
| `blank` copies everywhere | Theme 1 (A1, B1-3, B2-16, C1-10) |
| `isInGroup('ADMIN')` in Mantle (TimesheetServices.xml:498, ProjectServices.xml:508, ForumCore.js:64) | Theme 2 (B2-4, B1-12) |
| DeliveryWorker.js:432 and :801 random ids | Theme 6 (B2-10 class); DeliveryWorker itself is under data model M7 |
| BOSS Commons/Home.xml:172-189 hand-built list with an empty tui twin | Theme 4 (C2-3) |
| BOSS aging uses Mantle, Marble computes its own | Fix first #2 (C1-1) |
| sqlx via `postgresql_embedded` | Theme 5 (A5) |
| BOSS Insights reuses tools dashboards (counterexample) | Theme 4 counterexamples |

## Suggested order of work

1. Security and refusals, small and independent: B2-3, A2, then B2-8 and B2-9 with a security read.
2. Behavior: aging (C1-1, C1-2), then the theme 3 table one row at a time. Each is a caller change with a visible result, so
   each can be checked against the screen it fixes.
3. Permissions: seed the missing permissions, then replace group checks module by module (C1-4, B2-4, B1-12, C1-15, C1-3). Do
   the caller-stack checks (B1-7, B2-2) last in this step, since jobs and loads depend on them.
4. The helper library (theme 1), after picking one meaning per name; then move inline service scripts into modules as each
   area is touched.
5. Framework widgets for chips, lists and cards (C2-1, C2-3, C2-9), then the mechanical screen sweep.
6. Tool layer cleanups (theme 5) whenever those crates are open; A5 needs the cross-platform embedded tests.

## Not checked

- Nothing was built or run, so no behavior difference above was observed at runtime; each comes from reading both copies.
- The parts list their own gaps in their "Not checked" sections. The main ones: the 77 long basic-comms service scripts and
  305 dev-aide native services one by one; Marble's 1,480 screen `entity-find`s outside the reports read; payroll engines
  against each other beyond M10; how forum attachments are served; whether two webroot POSTs need CSRF; `cargo tree` for
  `quinn`; whether `isPermittedOwn` honors a disabled authz like the 13 copies do.
- Scan counts are candidates, not confirmed findings: 270 one-script service bodies over 60 lines, 111 screens with long
  scripts, 28 pass-through candidates and 64 raw `fetch` uses were sampled, not each read.
- mr-home, mr-three and mr-l10n (listed in addons.xml) were out of scope.
