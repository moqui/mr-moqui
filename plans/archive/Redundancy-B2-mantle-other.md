# Part B2: Mantle's other domains (work, request, humanres, marketing, forum, public, smithy, edi)

Scope: `addon/mr-mantle/service/mantle/{work,request,humanres,marketing,forum,public,smithy,edi}` at 0295f52, read only.
Paths below are component-relative to `runtime/components/` unless they start with `docs/` or `plans/`. Line numbers
are from this checkout. Counts come from a scan of definitions in these eight packages (scripts in
/home/claude/scripts/b2_helpers.py and b2_services.py), and the findings were then checked by reading the code.

## 1. Summary

- **The biggest framework bypass is in the forum and Smithy.** Their 314 services take one `input` map and validate it
  against their own operation schemas (2,621 lines). mr-pass has byte-identical copies of those schemas. This is
  B2-1.
- **Access rules are copied, and the copies differ from the shared rule.** The "manages money" check is inlined 10
  times and every copy leaves out the client exclusion (B2-3). The task-of-no-project rule exists twice, and each copy
  reads a different organization (B2-5). Line managers are read from raw `PrtManager` rows in work, where People's
  `linesOf` is the authority (B2-6). Authority is also decided by what is on the caller stack (B2-2), and 57 checks use
  the ADMIN group where a permission belongs (B2-4).
- **Holidays and working time are computed six ways, with different precedence.** BusinessTime ignores People's
  holiday calendars (B2-7).
- **Several security-relevant pieces have two or more implementations that behave differently.** These are mail
  authentication results (B2-8), file intake and scanning (B2-9) and site redirects (B2-11).
- **The Projects/Time/Calendar services (`work/*Services.xml`) are about 205 inline scripts, each with its own
  helpers.** For example, there are 34 copies of `toMillis` where `ec.user.timestampMillis` exists (B2-13).
  Production, maintenance, People and marketing mostly use `EntityLib` and per-area modules as the practices ask.
- **What is fine:** BusinessTime is shared by SLA, assignment, warranty, production and marketing. Event recurrence
  uses the framework's ICalendar tool. Markdown is rendered with `ec.resource.markdownHtml` and `cleanHtml`
  everywhere. EDI parses with `EdiHandler`. The portals' throttles use the framework's `record#Attempt`. Smithy
  layers over `org.moqui.git` rather than copying it.

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk or behavior difference |
|---|---|---|---|---|---|---|
| B2-1 | bypass, copy | The forum and Smithy declare one `input` Map per service. Allowed fields, types and length caps come from their own schemas and dispatchers. PASS keeps identical copies of both schemas. | addon/mr-mantle/service/mantle/forum/ForumServices.xml:20-58 (56 `input` services); smithy/SmithyServices.xml (57); forum/ForumSchema.js (1,885 lines, 280 operations); smithy/SmithySchema.js (736); forum/Forum.js:5955-5995; smithy/Smithy.js:1304-1340; `cmp` shows addon/mr-pass/service/pass/Schema.js and SmithySchema.js are identical to Mantle's; mr-pass/service/pass/Facade.js:3-7 | Declare in-parameters on the Mantle services, with interfaces for shared sets. Have PASS take its allowed fields from the service definitions. Until then, delete one copy and have PASS load Mantle's file. | L | The dispatchers enforce list sizes and text caps (Smithy.js:1312-1322) that service parameters do not express today. That needs a framework parameter attribute or stays in code. |
| B2-2 | bypass | Authority is decided by the caller stack. `WorkAccess.mantleCaller` repeats `EntityLib.personCall`, inverted. Two guards allow a write only when a named service is on the stack. | work/WorkAccess.js:11-16 (used at :19, :45, :97, :124); ledger/EntityLib.js:44-53; work/RoutingStandards.js:65-67 (`release#RoutingDraft`); humanres/ExpenseReceipts.js:151-157 (`submit#Claim`) | In the short term, use `EntityLib.personCall` only. Then drop the named-service guards: the writing module is the only writer, and the practices say no guard on an entity only its own module writes. Use a `StatusFlowTransition` where a state is meant. | M | Practices §4 says "No authorization by caller". A renamed service silently breaks the guard. |
| B2-3 | copy | The "manages money" rule (`!PROJECT_CLIENT && (ADMIN \|\| TIME_ENTRY_RATE)`) is inlined 10 times **without** the `PROJECT_CLIENT` exclusion. | Shared rule: work/ProjectBillingServices.xml:30, WorkAccess.js:44-48. Copies: ProjectServices.xml:3053, :3113, :3809, :4098, :4202, :4259, :4320; ProjectReportServices.xml:321, :1127; ResourceServices.xml:1242; TimeServices.xml:1651 | Call `check#Money` with `need none` (or `WorkAccess.requireMoney`). | M | A client contact who also holds `TIME_ENTRY_RATE` sees estimates, billing shares and rates through the copies but not through `check#Money`. check#Money's own description says "never for a client". |
| B2-4 | bypass | System administrator by group, not permission: 29 `isInGroup` calls in scope. The forum's "operator" is the ADMIN group (28 calls of `isOperator()` across forum and Smithy). No forum, Smithy or site permission exists in seed data. | work: 24 (e.g. TimesheetServices.xml:498, :1117, :1384; ProjectServices.xml:508; TaskServices.xml:133; WorkAccess.js:82, :175); request/RequestServices.xml:533; humanres/CostingRates.js:105; forum/ForumCore.js:64; forum/BootstrapServices.xml:32; forum/ForumOperations.js:342; `grep userPermissionId="FORUM...` in mr-mantle/data finds none | Put one predicate in Mantle (product/ProductAccess.js:2 `systemAdmin()` already exists) and call it, not `isInGroup`. Then add permissions (for example a forum or site operator permission and `PROJECT_ALL`) granted to ADMIN in data. | M | Practices §3: "not from `ec.user.isInGroup` in a service". An operator cannot be delegated without making them ADMIN. |
| B2-5 | copy | The rule for a task of no project is written twice: inline in `get#TaskAccess` and in `WorkAccess.managesUnprojected`. | work/TaskServices.xml:132-141; work/WorkAccess.js:80-91 (used by `requireCreate` :119) | `get#TaskAccess` calls `managesUnprojected(ownerPartyId, organizationPartyId)`. | S | The two read different organizations. TaskServices uses `row.organizationPartyId` first. WorkAccess uses only the owner, so a create with an `organizationPartyId` is judged by the owner's organization. |
| B2-6 | wrong layer | Work services read raw `PrtManager` rows for "my reports". People's `linesOf` is the rule: the assignment's manager wins, and the two must share an employer. | humanres/People.js:202-246; raw reads: work/TimesheetServices.xml:433, :1062; work/TimeServices.xml:1684; work/ProjectReportServices.xml:337 | Add a People service (`get#LiveReports`, `get#LineManagers`) over `linesOf` and call it from these four places. | M | A manager whose line an `EmploymentAssignment` replaced, or one at another employer, still approves and reads the person's timesheets and time. |
| B2-7 | duplicate | An organization's holidays and a person's working days are computed six ways. The order of employer and calendar holidays differs, and so does whether People's holiday calendar counts. | BusinessTime.js:4-7, :157-162 (holiday categories "not read"); EventServices.xml:2747-2805 `get#NextBusinessDay`; ResourceServices.xml:133-143, :237-243; TimesheetServices.xml:290-296; humanres/Leave.js:1745-1766 (employer first); humanres/Shifts.js:244-260 (calendar first); MaintenancePlans.js:446-453 | Add one `holidaysOf(organizationPartyId, holidayCategoryIds, days)` in humanres/Schedules.js, or in a small work library that both use. Leave asks `get#PartyCapacity` as Timesheets do. BusinessTime takes the category as an option. | M | Today an SLA or assignment clock runs on a People holiday that capacity and leave honour. A shift day ignores holidays in capacity (ResourceServices.xml:243) but not in Shifts. |
| B2-8 | duplicate, framework | Two implementations decide whether a mail's sender was authenticated. ForumCore has a full RFC 8601 parser, trusts only the topmost field and accepts strict DKIM alignment; support email intake uses it too. The framework's message reader has a simpler copy. | forum/ForumCore.js:992-1130 (`authResultParts`, `listenerAuthservIds`, `gatewayAuthenticated`); request/Channels.js:303, :354; forum/Forum.js:5484; base/framework/service/org/moqui/mail/EmailClientServices.xml:2003-2042 | Move one parser and verdict to the framework (crates/moqui-mail/src/auth.rs already writes these fields) and expose it to scripts. The forum, Channels and the mail reader call it. | M | The framework accepts a DMARC pass in **any** field naming its authserv-id, not only the topmost (ForumCore's comment, SEC-BAP-84: a lower field can be forged), and it ignores DKIM. It limits itself to mail its listener delivered, which may cover this. Needs a security read, not asserted as a bug. Support intake depending on the forum library is a layering smell. |
| B2-9 | duplicate | File intake (stage, check type, scan by `pass@scanner-service`) is written four times. Only some of them check the file's leading bytes. | party/PortalMedia.js:21-60 (checks the leading bytes, used by 4 portals); forum/Forum.js:2589-2716 (type from `file.contentType`, :2643); forum/ForumImport.js:1586-1600; public/ThemeAuthoring.js:60-70, :600-640 (its own signature table) | Make `PortalMedia` the one intake: a type and signature table per purpose, size, and staging root. The forum and themes call it. | M | Forum attachments are accepted by the type the client declares (`ATTACHMENT_TYPES` includes `text/plain`, ForumCore.js:2102-2108). How they are served afterwards was not checked. |
| B2-10 | bypass | `randomString` is used as record ids, including forum posts that are `CommunicationEvent` rows. Random "operation keys" defeat retry de-duplication. | forum/ForumCore.js:16 `id()`, used for 56 ids in forum and smithy (e.g. Forum.js:1498, smithy/SmithyIssues.js:556, :641); forum/DeliveryWorker.js:432, :790, :801; forum/Tracking.js:44; work/Routings.js:276 (`mop-` WorkEffort), :378 (`mrd-`), :504 (`wcr-`); keys: smithy/SmithySite.js:869, smithy/SmithyReviews.js:1066 | Use sequenced ids (`sequencedIdPrimary` or `create#`). Smithy already does for some rows (SmithySite.js:1726), and public/SitePages.js does 5 times. Derive an operation key from the release or review id, not from randomness. | M | Practices §4 calls for sequenced ids. Mixed id forms in `CommunicationEvent`. A retried release publishes its forum post twice. |
| B2-11 | duplicate | There are two site redirect implementations, each with its own CRUD, loop check, search and resolve. | public/SitePages.js:1247-1300, :1434, :1711 (PublicSiteRedirect); smithy/SmithySite.js:1595-1760 (SmithyRedirect, `loops` :1675) | Smithy writes `PublicSiteRedirect` rows (add `oldHost` and a source enumeration) and uses the one resolver. | M | Public has publish/withdraw windows; Smithy has an old host and an import source. The data model review listed this as an unchecked candidate (Marketing-Public §3 "Redirects"); the code confirms the duplication. |
| B2-12 | duplicate | Two git front ends. work/GitServices.xml and GitIssues.js branch on `SmithyRepository` in about 8 services. Review comments are then written two ways: a `CommunicationEventRecord`, or a forum post through Smithy. | work/GitServices.xml:353, :565, :708, :1005, :1058, :1300, :1515; work/GitIssues.js:36, :80, :134-191 | A registered repository keeper (rights, issues, review comment) that GitServices asks. This is the pattern ForumCore uses for record scopes (`PublicApps` `scope`, forum/ForumCore.js:1355-1370). | M | No behavior difference was found. The cost is every new git service growing a second branch. |
| B2-13 | bypass, copy | Projects/Time/Calendar/Resource/Git are about 205 inline `<script>` bodies over 10 lines, in 11 XML files, with per-service helpers: `toMillis` 34 times, `isAdmin`, `partyName`, `enumText`, caches. | e.g. TimesheetServices.xml:1118, ProjectServices.xml:1793, CalendarServices.xml:900, EventServices.xml (13 copies); counts in Details | Add one library module per area (for example `work/ProjectsLib.js`, or `EntityLib` plus `WorkAccess`). Move services over 60 lines (56 in work, the largest 325 lines, `import#TimeEntryCsv`) into named functions. Use `ec.user.timestampMillis`. | L | `toMillis` uses `Date.parse` for text, which reads text with no offset in the server's zone. `timestampMillis` reads it in the session's zone. |
| B2-14 | copy, query | "The open, non-template projects the user sees" is built six times. Each copy takes `limit(1000/2000)` and then filters `isTemplate` in JavaScript. | ProjectServices.xml:3021; ProjectReportServices.xml:967, :1140; ResourceServices.xml:975, :1316; TimesheetServices.xml:1039 | A `find#VisibleProjects` beside `get#VisibleProjectInfo`, with `isTemplate` in the find (`not-equals Y` or `is-null`). | S | Filtering after a limit drops projects past the cap (practices §4 Queries). |
| B2-15 | copy | Local `partyName` copies (20 in scope, 6 variants) skip `EntityLib.partyNames`' rule on private contacts. | ledger/EntityLib.js:206-217 (hides another user's private contact); copies: work/ProjectReportServices.xml:527, ProjectServices.xml:2835, EventRegistrationPlaces.js:76, ResourcePolicy.js:143, WorkEffortServices.xml:827; 10 call `lib.partyNames([id])` once per row (e.g. ProductionSubcontracts.js:62) | Use `partyNames(ids)` once per list. | S | The copies name another user's private contact. The per-row form makes one query per row. |
| B2-16 | copy | Shared helpers are copied across modules (in scope). | See the table in Details | Owners: `EntityLib` for record-aware helpers, the framework for value helpers (see Details). | M | Variants differ: `blank` in 3 forms, `likeText` escaping versus Smithy's replace-with-`_`, and `yes`/`flag`/`truthy` accepting different words. |
| B2-17 | bypass | Hand-made revision tokens for stale-write checks: 19 `revisionOf` definitions in 14 variants, plus 21 `stampOf`. The framework offers `optimistic-lock="true"`, which compares in SQL. | docs/logic/Services.md:223-228; e.g. request/PeopleCases.js:420, marketing/MarketingLeads.js:113, work/EventCheckIn.js:66, humanres/Organization.js:57, request/SupportCases.js:346, request/PurchaseRequests.js:132 | Single-row revisions: put `optimistic-lock` on the entity and pass `lastUpdatedStamp`. Composite revisions (max over lines, audit log, hash): one helper in `EntityLib`. | M | A read-compare-write in script needs its own row lock to be safe. Not checked per site. |
| B2-18 | duplicate | "A request item becomes an approved Requirement linked by `RequirementRequestItem`" is written twice. | request/PurchaseRequests.js:475-510; request/InventoryRequests.js:105-128 | One Mantle request function or service taking the requirement type and facility. | S | Purchase updates an already linked requirement to the line's quantity; Inventory leaves it as it is. |
| B2-19 | duplicate | Two clock-in paths. `create#TimeEntryClockIn` has no one-running-timer rule. `start#Timer` adds it and calls the former. | work/TimeServices.xml:429-452; work/TimesheetServices.xml:1432-1470; direct callers: mantle.rest.xml:671, party/PartyServices.xml:1587 (badge scan), mr-marble/screen/SimpleScreens/Task/TaskSummary.xml:172 | Put the one-timer rule in `create#TimeEntryClockIn`, or route the three callers through `start#Timer`. | S | Through REST, a badge scan or Marble, a person can have two running timers. |
| B2-20 | bypass, query | Forum search is a case-sensitive `like` over post HTML, with a visibility check per row after the page is taken. Each other site search escapes `like` its own way. | forum/Forum.js:3461-3575 (no `ignoreCase`, `topic()` per candidate); smithy/Smithy.js:109 `likeOf`; public/SitePages.js:510 | Use `.ignoreCase()` and a framework term-condition helper (B2-16). Longer term, index posts in the framework's search (`ec.search`, used by search/UniversalSearchServices.xml:97). | S | "Cash" does not find "cash". Pages come back short when rows are hidden after the limit. |

## 3. Details

**B2-1. The forum and Smithy schemas.**

- Every forum and Smithy service is `<parameter name="input" type="Map"/>` and `result` (forum/ForumServices.xml:20-58),
  dispatched by `execute(operation, p)`.
- The dispatcher rejects fields not listed in `ForumSchema.js`, then type-checks a hard-coded list of keys
  (Forum.js:5955-5995). Smithy does the same with length caps (Smithy.js:1304-1340).
- PASS keeps `service/pass/Schema.js` and `SmithySchema.js`. SmithySchema's header says "PASS keeps an identical copy",
  and `cmp` confirms both pairs are byte-identical today. No test was found that keeps them identical.
- The schema also names services outside the forum (`mantle.public.SiteServices.*`, ForumSchema.js:3-40), so the
  copy spans packages.
- The framework already does this work: declared in-parameters (undeclared are dropped, practices §4 Definitions),
  types, `required` and `allow-html`.

The first step is cheap: PASS's Facade.js loads Mantle's two files instead of its own copies. The full step is
declaring parameters, with a framework attribute for the list and text caps if needed.

**B2-2. Authority read from the stack.**

- `EntityLib.personCall` (ledger/EntityLib.js:44-53) and `WorkAccess.mantleCaller` (work/WorkAccess.js:11-16) are the
  same frame walk.
- RoutingStandards.js:65-67 lets only `mantle.work.RoutingServices.release#RoutingDraft` close a standard.
- ExpenseReceipts.js:151-157 lets only `mantle.humanres.ExpenseServices.submit#Claim` create receipt evidence.
- Practices §4 forbids this ("No authorization by caller ... Status rules are StatusFlowTransition data"). A rename
  or a wrapper silently changes who may write.

The ledger copies (EntityLib, PostingGuard, InvoiceWorkflow) are another part's. This part covers the work and People
uses.

**B2-3 and B2-4. Money and ADMIN.**

`check#Money` (ProjectBillingServices.xml:26-32) is the stated single rule: its description says it was moved to
Mantle "so that every app checks the same rule". Ten scripts in ProjectServices, ProjectReportServices, ResourceServices
and TimeServices inline it as `ec.user.isInGroup('ADMIN') || ec.user.hasPermission('TIME_ENTRY_RATE')`. They drop
`!ec.user.hasPermission('PROJECT_CLIENT')`.

The ADMIN checks group into four:

- work's `isAdmin` and `allProjects` (24 calls);
- the forum's `isOperator` (ForumCore.js:64), which Smithy also uses through `forum.isOperator`
  (smithy/SmithyCore.js, SmithyIssues.js, SmithyImport.js);
- a minified operator gate (forum/BootstrapServices.xml:32);
- an operator flag captured into a job's config (ForumOperations.js:342).

People, marketing and request otherwise use permissions throughout, and People is the model to follow.

**B2-6. Line managers.**

`People.linesOf` (humanres/People.js:202-246) keeps a `PrtManager` line only where the two share an employer. Where
an `EmploymentAssignment` names a manager, it keeps that manager alone (`claimed`, `assignedTo`).

Four work scripts query `PartyRelationship` with `relationshipTypeEnumId PrtManager` and `fromPartyId = me` directly:

- the timesheet approvers (TimesheetServices.xml:433);
- `get#LineReports` (:1062);
- `find#TimeEntries` (TimeServices.xml:1684);
- the time report (ProjectReportServices.xml:337).

So Projects and People disagree on who someone's manager is.

**B2-7. Holidays.** The same query, `WorkEffort` with `purposeEnumId WepHoliday` and `ownerPartyId` an organization
and `allDayStart in days`, is written in all of these:

- BusinessTime.js:157-162
- EventServices.xml:2796
- ResourceServices.xml:138
- TimesheetServices.xml:293
- Leave.js:1752
- Shifts.js:255

People's holiday calendars (`WcatHoliday` categories via `Schedules.holidaysOf`) are combined differently by each
caller:

- Leave takes the employer's holiday first (Leave.js:1762-1766).
- Shifts takes the calendar first (Shifts.js:248-253).
- Capacity takes the employer first and skips holidays on shift days (ResourceServices.xml:243).
- BusinessTime does not read categories at all (BusinessTime.js:6).
- Maintenance passes the term's category to `get#NextBusinessDay` (MaintenancePlans.js:448-453).

The data model review decided not to merge the working-hours models (Data-Model-Review §M9; People §3.7, Work §3).
This finding is about the code that reads them, which can be one function whatever the models stay.

**B2-8. Mail authentication results.** The framework's reader (EmailClientServices.xml:2027-2042):

- splits each `Authentication-Results` value on `;`;
- accepts `dmarc=pass` with a matching `header.from` from any field whose first token is `smtp-server@authserv-id`.

ForumCore (:992-1130):

- tokenizes quoted strings and comments;
- trusts only the topmost field;
- accepts DMARC, or DKIM with strict alignment;
- knows provider ids for synced mailboxes.

Customer Service's intake loads the forum library to use it (request/Channels.js:303-354). One verdict function in the
framework, next to moqui-mail's own `auth.rs`, removes the copy and the forum dependency.

**B2-9. File intake.**

- PortalMedia (party/PortalMedia.js:1-60) states the rule: leading bytes must match PDF, PNG or JPEG; at most 10 MB;
  clean by the scanner; nothing received without a scanner or media root. Accounting, Purchasing, Returns, Reviews and
  Support portals reuse it.
- The forum's `stageAttachment` (Forum.js:2589-2716) repeats the staging, the scanner call and the quarantine. It takes
  the MIME type from the browser (:2643).
- ThemeAuthoring (:60-70, :600-640) has a second signature table (adding gif, webp and woff2) and a third staging
  path.
- ForumImport (:1586-1600) has a fourth scan call.

**B2-13. Projects' inline scripts.** Scripts over 10 lines per file:

| File | Scripts over 10 lines |
|---|---|
| ProjectServices | 50 |
| TimesheetServices | 25 |
| CalendarServices | 25 |
| EventServices | 24 |
| GitServices | 21 |
| TaskServices | 16 |
| ResourceServices | 15 |
| ProjectReportServices | 9 |
| TimeServices | 8 |
| CalendarDavServices | 7 |
| WorkEffortServices | 5 |

Only three of these files load `EntityLib`. The rest of work (production, maintenance, events, routings) and
humanres, marketing and request use modules with `EntityLib` (52, 37, 29 and 19 files load it). So this is the one
area that still has the shape practices §4 describes Accounting leaving behind. It is also where most of B2-3, B2-4,
B2-6, B2-14 and B2-15 sit.

**B2-16. Helper copies in these packages.** Definitions counted by name in the eight packages:

| Helper | Definitions (variants) | Owner | Note |
|---|---|---|---|
| `text` | 189 (40) | framework value helper | Three trim and null forms dominate (37, 30, 25) |
| `blank` | 82 (3) | `ObjectUtilities.isEmpty` or one framework `blank` | 65 trim the value, 6 do not |
| `nowMs` / `now` | 75 (13) | `ec.user.timestampMillis(ec.user.nowTimestamp)`; `EntityLib.ms` | |
| `enumText` | 49 (7) | `EntityLib.enumText` | Enumeration and StatusItem are cached entities, so this is copies, not cost |
| `statusText` | 34 (9) | `EntityLib.statusText` | 5 already call `maintenanceAccess.workStatusText` |
| `toMillis` | 34 (4) | `ec.user.timestampMillis` | All in work, request and marketing XML scripts |
| `unavailable` | 30 (about 20) | `EntityLib.unavailable(kind, id)` | Most wrap `denied("RECORD_UNAVAILABLE", kind + " " + id + " is not available")`; "Case X" appears 5 times in request |
| `dayText`, `dayOf` | 53 (28) | `EntityLib.calendarDateText`, `TimeZones.dayIn` | 7 use `toISOString().slice(0,10)` on day numbers |
| `yes`, `flag`, `truthy` | 52 (12) | one framework boolean reader | EventRegistrations.js:70 also accepts `y`/`on`; TimesheetServices.xml:78 has a three-state form |
| `likeText`, `like`, `likeOf` | 29 (13) | a framework term condition (escape plus `ignoreCase`) | Smithy.js:109 turns `%` into a one-character wildcard |
| `fail` (portal kind error) | 6 in scope, 10 in Mantle and framework | `EntityLib.fail(kind, message)`, or `ec.message.errorMark` | MarketingPortal.js:86 adds `portalText` |
| portal `throttle` | 5 | one portal helper over `record#Attempt` | SupportPortal.js:114, CaseFeedback.js:647, MarketingPortal.js:116, EventCheckIn.js:114 |
| `isInternal` | 7 (1) | `EntityLib.isInternalParty` (cached) | Identical copies; ForumCore's `internalParty` means something else (an account in a group) |

`approvals` (24 in Mantle) is not a copy: it is the module load of one of four approval engines, which the data model
review merges (M5).

## 4. Checked and not redundant

- **Business time:** `work/BusinessTime.js` is loaded by request/Sla.js, Assignment.js, Warranty.js, SupportPortal.js,
  work/ProductionCalendar.js, CalendarServices.xml and marketing/MarketingAutomations.js. This is reuse.
- **Event recurrence:** `EventServices.get#EventInstances` expands RRULEs with the framework's ICalendar tool
  (EventServices.xml:444-448). MarketingCalendar and BusinessTime call it.
- **Markdown and HTML** in the forum, Smithy, public, request and marketing go through `ec.resource.markdownHtml` and
  `StringUtilities.cleanHtml`. There is no local renderer.
- **Rate limits:** the portal throttles call the framework's `org.moqui.public.AccountServices.record#Attempt`. Only
  the 8-line wrapper is copied (B2-16). The forum's daily counter is data model review M8.
- **Smithy over the framework's git:** SmithyGit, SmithyReviews and SmithyPipelines call `org.moqui.git.*` after
  Smithy's role check (smithy/SmithyGit.js:1-25, SmithyPipelines.js:1-12). Issues are Mantle tasks; conversations are
  forum topics (SmithyScope.js). This is layering, not copy.
- **EDI** parses on `EdiHandler` (edi/X12Lib.js:133-136, X12.js:1201).
- **Attendance punches versus time entries** are separate by design: presence as evidence versus payable work
  (humanres/Attendance.js:7-8). Timesheets and time entries share `TimeEntry`; `start#Timer` calls
  `create#TimeEntryClockIn` (but see B2-19).
- **Portal modules** (CaseFeedback, SupportPortal, MarketingPortal, EventRegistrations) share ExternalAccess, FormPublication,
  CaseTemplates and PortalMedia. Only small helpers are copied.
- **Marketing's party and list merges** hook into `mantle.party.DuplicateServices merge#Parties`
  (MarketingPartyMerge.js:1-3). Marketing forms are the party FormDefinitions builder (MarketingForms.js:5-8).
- **Pass-throughs in scope** (`create#Milestone`/`Release`/`Component` to `create#PlanItem`,
  `set#TaskRelease`/`Component`, `find#TimeEntryRateAmount`) fix a type or adapt legacy parameters. Not worth a
  finding.
- **Public app registries:** mantle/public/PublicApps.js (targets, readiness, account cards) and
  mr-pass/service/pass/Apps.js (screens, base paths) hold different facts under the same keys.
- **`randomString` values that are not record ids:** entry codes, return keys, publish tokens, public tracking codes,
  nonces, staging paths, claim and execution keys (EventRegistrationPlaces.js:150, EventRegistrationPayments.js:270,
  CalendarServices.xml:418, MarketingTracking.js:499, :756, SupportPortal.js:506, ThemeAuthoring.js:316, MarketingSends.js:271,
  :1054, MarketingDispatch.js:561).

## 5. Covered by the data model review

- Four approval engines (humanres/Approvals.js, order/PurchaseApprovals.js, SalesApprovals.js, marketing/MarketingApprovals.js) and the `approvals` loads: M5.
- The forum's idempotent `receipt` (ForumCore.js:546), `EntityLib.operation`/`complete`, and registration and import operation keys: M6.
- Forum email, digests and DeliveryWorker outbox and deliveries; offer letter and interview invitation send columns; FormInvitation sends: M7.
- Token field names (`ForumReplyToken`, `MarketingTrackingToken`, ...), the forum's daily counters (`ForumMemberState`), `KioskAttempt`, and leases and claims: M8.
- Working-hours data models (`WorkingSchedule`, `CommsSchedule`, `Calendar`), case workflows as status flows, consent and suppression: M9. B2-7 is the code that reads them.
- Roles on a list, site or group, tags (`RequestTag`, `ForumTag`), and import maps (`ForumImportMap`, `SmithyImportMap`): Marketing-Public §M8/M9 table, M3.
- Notes and case messages' audience: M2. Request, employment and other content: M1.
- The organization on request, work and marketing rows; `OrganizationScope.js`: D1.

## 6. Not checked

- Screens and PASS pages (other parts). How forum attachments are served (content type, disposition) after B2-9.
- Payroll calculation engines (PayrollRuns, PayInputs, PayrollObligations, the legacy pay calculation) against each other beyond the data model review's M10.
- Marketing's sends against its automations' send steps (MarketingSends.js, MarketingAutomations.js:1538): both build `executionKey`s and recipients; not compared line by line.
- MaintenanceAccess.js and the production access modules against WorkAccess.js.
- The forum's cursor `page()` (ForumCore.js:486) against `EntityLib.page` (offset). The two serve different callers (a public API versus screens); not judged.
- request/Channels.js email intake against basic-comms' mail intake.
- Whether each `revisionOf` site locks the row before comparing (B2-17).
- `ec.search` suitability for forum posts (B2-20).
