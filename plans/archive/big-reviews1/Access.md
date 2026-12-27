# Group 1: who may act or see

Read on 2026-12-16 at mr-moqui 7d210c1a9, mr-mantle 7fb38761, mr-boss de6f9674, mr-marble 06a33f02, mr-pass 6f8b905. Read only:
nothing was built, run or tested, so every failure below is from reading code. Paths: `M/` = runtime/components/addon/mr-mantle,
`B/` = .../mr-boss, `R/` = .../mr-marble, `P/` = .../mr-pass, `F/` = runtime/components/base/framework.
"SR2" is the row of plans/Security-Review2.md, "Check first".

## G:B1-2 EntityFind.condition(map) drops entries

**Verdict: STANDS, and it is worse than reported: there are real dropped scope fields.** SR2: the mechanism is described right;
its "unread" can now be replaced by the list below, and its severity (Medium) holds.

Mechanism today: non-field keys are skipped at `crates/moqui-core/src/script/host/entities.rs:773`; `one()` with the whole key drops
map entries on other fields at `crates/moqui-entity/src/entity/find.rs:635` (`narrow_to_full_pk`); documented at
docs/dev/JS-Core-API.md:557-569. `lib.oneWith` (`M/service/mantle/ledger/EntityLib.js:10`) was added for exactly this.

Method: a throwaway script parsed every entity and view definition, then every literal map passed to `.condition({...})` or to a
local `one/find/rows(entity, {...})` helper in service, screen, template, script, entity and test files: 18,955 literal maps, 11,243
of them ending in `one()`. 237 had an entity name it could not resolve. Maps built in a variable or with a spread are not covered
(about 119 `.condition(variable)` sites outside tests, many of them generic helpers). A plain grep gives 1,572 `.condition({` lines,
413 with `.one()` on the line, 117 of those outside tests.

**A scope field silently dropped beside a whole key: 23 sites, all in mr-mantle.**

| Where | Dropped | Effect |
| --- | --- | --- |
| `forum/ForumOperations.js:933` (erasure, step memberships) | `siteId` | **Reached with no guessing.** A member's erasure on site A ends their memberships in every site's forum categories |
| `forum/ForumOperations.js:768` (personal data export) | `siteId` | **Reached with no guessing.** Site A's export lists the member's categories of other sites |
| `forum/Forum.js:3378` getDraft, `:1456` discardDraft, `:1894`, `smithy/SmithyIssues.js:655` | `siteId`, `partyId` | A signed-in member who knows a draft id reads or deletes another member's draft |
| `forum/Forum.js:2918` removeStagedAttachment, `:3072` markNotifications | `siteId`, owner or party | The same, for a staged file and a notification's read mark |
| `forum/Forum.js:2636` revokeInvitation; `forum/ForumModeration.js:299`, `:412`, `:1010`, `:1775`, `:1817` | `siteId` | Staff of site A act on site B's invitation, review or sanction by id (the following `staff(p.siteId, ...)` asks about A; one with a category is then refused by `category(id, siteId)`) |
| `forum/ForumOperations.js:1371`, `forum/Forum.js:2725`, `:2938`, `:3123`, `:1295`, `:1993` | `siteId` or `rootCommEventId` | Wrong site or topic accepted; later checks or the secret token cover most of it |
| `work/ProjectServices.xml:3684`, `:3751`, `:3834` | `approvalKindEnumId: 'WakMilestone'` | An approval of another kind is taken; the milestone access check on its `recordId` then refuses, so no exploit found |

What limits the rows that need an id: these ids are `ec.user.randomString(32)` (`forum/ForumCore.js:16`), so they cannot be guessed.

**A key that is not a field: none in product code**, four in specs. `M/test/work/ProductionDowntime.spec.js:277`, `:290` (`userId` is
not on TimeEntry, so it counts every entry) and `P/test/acceptance/ShopFixtures.spec.js:386`, `:460` (`pageRole` was renamed
`pageRoleEnumId`, so any page of the site satisfies "the terms page exists": the fixture may never be made and the check is empty).

**What a refusal would break.** Refusing a non-field key at run time would break the many callers that pass a whole `context` or
parameter map on purpose (`condition(context)`, `entity-find-one` with no field-map), which is Java's behavior. Refusing it only for
a literal map breaks nothing in product code today. Making `one()` keep the extra fields for every map would change Java's
documented behavior and the XML finds; for literal maps the 23 sites are the only ones that would change, all toward what they mean.

**Fix.** (1) Now, S: make `ForumCore.js:29` `one` apply each entry as `.condition(field, value)`, which `one()` keeps; that repairs the 20
forum and Smithy sites in one place (Forum, ForumModeration, ForumOperations and Smithy all take it from ForumCore). Use
`oneWith` at the three ProjectServices sites. Correct the four spec maps. (2) Then, M: a `moqui lint` rule for a literal map with a
key that is not a field, or with a whole key plus other fields in a find ending `one()`; it also has to know the `one(entity, map)`
helpers. No new `key()` method: the single-field form already does it.
**Specs:** add to `M/test/forum/ForumStaffRules.spec.js` a second site: erasure on A leaves B's membership; another member's draft id is
Not Found. None exists today. **Size:** S, then M for the lint. **Owner:** none for (1).

## G:B2-5 store#PartyContactInfo re-points order and shipment addresses

**Verdict: STANDS.** SR2: right on the code (lines moved slightly: `ContactServices.xml:540-548`, `:742-761`, update path `:874-892`);
the severity guess High is too high for orders, see below. Medium.

**Who reaches it, settled.** `R/screen/SimpleScreens/Party/EditParty/UpdateContactInfo.xml:41` passes the whole request. It is mounted
under Party (`EditParty`), Customer (`EditCustomer.xml:140`), Supplier (`EditSupplier.xml:97`), Order Detail (`:301`) and Shipment Detail (`:237`).
So every seeded Marble group but Make, Money and Work has it: Setup (Party), Sell (Customer, Order), Buy (Supplier, Order), Stock
(Shipment), Full and Admin (`R/data/ZmeMarbleErpSetupGroupsData.xml:725-728`, `:787-790`, `:848`, `:1087`). `R/template/party/PartyForms.xml:142`
is an example transition that nothing includes: dead, delete it. The REST route (`M/service/mantle.rest.xml:110`) is ADMIN's only.

**What they can do.**
- Orders: the OrderPart read is filtered to the user's organizations (`MARBLE_USER_ORG_3`), so no other organization's order. But Setup and
  Stock, which hold no order permission, can change the ship-to of any order of their organizations, in any status (the "part is
  editable" rule is only on the button, `OrderDetail.xml:1243`).
- Shipments: **no entity filter names ShipmentRouteSegment** (none in mr-mantle, mr-marble or mr-boss data), and the service reads it by
  `shipmentId` alone. So any of these groups can re-point the origin or destination of another organization's shipment by id, sequential
  ids. That matters only where one install holds several organizations.

**Fix.** Remove `orderId`, `orderPartSeqId`, `shipmentId`, `shipmentRouteSegmentSeqId`, `shipmentSetOrigin`, `shipmentSetDest` from
`store#PartyContactInfo`, `create#PostalAddress` and `update#PartyPostalAddress`. Add `set#OrderPartAddress` (OrderServices: the part of an
organization the user works in, SALES_ORDER_EDIT or PURCHASE_ORDER_EDIT by side, part still editable) and `set#ShipmentAddress`
(ShipmentServices, over `ShipmentRecords.shipmentOf`, not shipped). Order Detail and Shipment Detail get a small transition each that
stores the address and then calls theirs; the party screens pass an explicit map. Make `partyId` required: callers that rely on
the default are My Account and BOSS Account, and both already pass it. **Risk:** the update path re-points *every* part with the old
address; keep that in the order service. **Specs:** `M/test/party/PartyContactPeriods.spec.js`, `R/test/MyAccountRecords.spec.js:153`; none covers
the order or shipment side. **Size:** M. **Collides with** EW:B-4 (exposing this service to agents): do this first.
**Owner:** may Setup and Stock change an order's ship-to? Recommend no (Stock changes the shipment's).

## R:B1-7 and R:B2-2 authorization by the call stack

**Verdict: STANDS, with one real bypass found.** SR2: still describes the code; line numbers moved (`EntityLib.js:64`, `PostingGuard.js:573`,
`WorkAccess.js:11-19`). Medium is right.

Recount: `personCall()` is called at 32 places in 17 files (`grep -rnE "personCall\(\)" M/service/mantle`), inline copies in
`account/InvoiceWorkflow.js:44` and `ledger/PostingGuard.js:574`, the inverse `mantleCaller` in `work/WorkAccess.js:11` (4 uses), named-service guards at
`work/RoutingStandards.js:65` and `humanres/ExpenseReceipts.js:158`. The rule against it is docs/dev/Practices-App-Dev.md:200.

**The bypass.** `pack#ShipmentProductScan` (`M/service/mantle/shipment/ShipmentServices.xml:1093`) has no check of its own and calls `pack#ShipmentProduct`
(`:1219`) and `pack#ShipmentAssemblyComponent` (`:1437`), whose `requirePersonPack` then sees a `mantle.` service beneath and passes. Marble offers
it directly: `Shipment/ShipmentDetail.xml:138`, `Shipping/PackShipment/PackSummary.xml:49`. So a user with the Shipment screens but without
SHIPMENT_PACK is refused by "Pack" and not by "Scan"; the facility organization check is skipped too. Every seeded group with these
screens also holds SHIPMENT_PACK, so it bites custom groups and several organizations. `create#PeriodCloseAcctgTrans` (`ledger/LedgerServices.xml:1817`,
Marble `ViewPeriodGlAccounts.xml:28`) has the same shape: it posts closing entries with no ACCOUNTING_GL_POST check. A scan of the 62 guarded
services for unchecked `mantle.*` callers offered by a screen found these two; `create#MilestoneInvoiceItems`, `cancel#OrderItem`, `snooze#UserTodayItem`
and `make#RequestWorkItem` came up too and look deliberate (their own rule is elsewhere), not traced in full.

**Fix.** The pattern to copy exists: commit f6a3f6d1 (2026-12-14) replaced the stack read in `account/GroupPayment.js` by `within(work, action)`, a
token in `ec.context.sharedMap` naming the exact records, ended with the call. Steps: (a) S, now: `requirePersonPack(shipmentId)` in
`pack#ShipmentProductScan`, GL posting in `create#PeriodCloseAcctgTrans`; (b) S: the two inline copies and `mantleCaller` call `lib.personCall` (WorkAccess also
passes when authz is disabled; keep that there); (c) L, per area: move `within/working` to EntityLib and have the internal caller name its work.
Order: posted ledger tools, invoices, shipments and returns, work; the two named-service guards become a token too.
**Risk:** jobs, loads and app wrappers; a call with no user must keep passing. **Specs:** `M/test/shipment/ShipmentReturnMisc.spec.js:57` packs by scan;
add a refused user. **Size:** S + L. **Owner:** whether (c) is before 0.1.0. Recommend (a) and (b) before, (c) after.

## R:C1-3 the app access check copied in BOSS

**Verdict: STANDS (14 files, not 13), and the open question is settled: isPermittedOwn does NOT honor the records when authorization is
disabled.** SR2: no row.

`permitted_own` (`crates/moqui-core/src/user/authz.rs:452-475`) passes the stack's `authz_disabled` into `decide`, which returns true for a deny
(`:746`) and for no record (`:766`) when it is set. So inside any call made with `disableAuthz()`, `ec.artifactExecution.isPermittedOwn` answers true for
everyone. The copies read the rows and are right in that case. Replacing them with it today would open the apps' scopes.
CalcGrid knew: it wraps the call in `ExecutionContext::require_authz` (`crates/moqui-calc/src/profile.rs:112`, `service.rs:301`, `:1335`).
**Others that did not** (NEW): script callers `F/service/org/moqui/maps/GeoData.js:881`, `OvertureData.js`, `MapConfig.js:118`, `MapSources.js:131`,
`report/ReportReads.js:197`, `:276`, `:343`, and `crates/moqui-report/src/definitions.rs:63`, `business.rs:129`: each says "the caller's own grant" and passes when a
caller disabled authorization. No such caller was looked for.

The copies: `grep -rln ArtifactAuthzCheckView B/service`: sales, customerservice, maintenance, commerce, marketing, people, purchasing, insights,
admin, manufacturing, warehouse, products/SharedContext.js, commons/PaletteServices.xml:383, projects/TimeServices.xml:52; mr-mantle has two more
(`party/CommunicationServices.xml:2424`, `:4648`). Four are byte-identical (Sales, Maintenance, Marketing, People), five more identical to each other.
Three things isPermittedOwn cannot give: the tri-state (no row, so the root decides; a deny), the `artifactAuthzId` four of them need to
read its filter sets (Admin, Commerce, Warehouse, Manufacturing), and the PROJECT_CLIENT and ADMIN rules. Two drift: SharedContext and the
palette let DENY beat ALWAYS, the others the reverse. None reads `authzServiceName`, nor what a user turned off for agents.

**Failure:** none seen today; cleanup, with a trap in the obvious fix. **Fix.** (1) S, framework: `permitted_own` always asks with
authorization required (take `require_authz` inside it), and say so at docs/dev/JS-Core-API.md:502; drop CalcGrid's own wraps. Check the job
paths first: a job with no user would now be refused. (2) M, BOSS: one `service/ironstone/shared/AppAccess.js` (rootGrants, areaGrant, mayOpen(path),
activeOrganizationRows) from Admin's copy, the most complete; the 14 use it. **Specs:** each app's access spec; add a disabled-authz case to
`crates/moqui-core/src/user/withhold_tests.rs` or beside it. **Size:** S + M. **Owner:** DENY or ALWAYS first? Recommend ALWAYS, as the framework.

## R:B2-3 and R:C1-4 the money rule and Projects' manager rule

**Verdict: STANDS; severity Low to Medium, not High.** SR2: describes the defect, but its line numbers are stale and its High is
overstated: the gap needs one user with both PROJECT_CLIENT and TIME_ENTRY_RATE (or ADMIN). No seeded group gives both, and such a user's
projects are still only their client projects (`ProjectServices.xml:497`).

The rule: `M/service/mantle/work/ProjectBillingServices.xml:30`. Copies without the client exclusion, 11 in Mantle: `ProjectServices.xml:3126`, `:3186`, `:3895`,
`:4183`, `:4287`, `:4344`, `:4405`, `ProjectReportServices.xml:321`, `:1127`, `ResourceServices.xml:1305`, `TimeServices.xml:1651` (and `:329`, permission only). BOSS: `ReportServices.xml:106`,
`ResourceServices.xml:325`, `ProjectServices.xml:400`, seven permission-only checks in `projects/TimeServices.xml` (785 to 1084), `TimeEntries.xml:157`. Marble:
`PartyTimeEntries.xml:40`. `B/service/ironstone/projects/ProjectServices.xml:76` uses the group instead, so a custom group with TIME_ENTRY_RATE sees money on a
project and not in the list, and the reverse.
Manager by group: 25 `BOSS_PROJECT_MANAGER` checks in 14 files (17 in services, 8 in screens). A group granted PROJECT_MANAGE
manages projects in Mantle and Marble and cannot make a project or template in BOSS.

**Fix.** Money: `check#Money` with `need: 'none'` everywhere, once per service. Manager: `ec.user.hasPermission('PROJECT_MANAGE')`; ADMIN holds it by seed, so
the `|| ADMIN` goes too. Keep the `!PROJECT_CLIENT` test where a client can arrive. **Permissions: all exist** (PROJECT_MANAGE and PROJECT_VIEW_ALL in
`M/data/10-seed/Collaboration.xml:111-114`, TIME_ENTRY_RATE and PROJECT_CLIENT in `M/data/15-seed-initial/Access.xml:280`, `:368`; BOSS grants at
`BossSetupData16ProjectsMantleAccess.xml:20`, `BossSetupData02Projects.xml:410`). **Specs:** add one user with both grants. **Size:** M, mechanical. **Owner:** none.

## R:B1-12, R:B2-4, R:C1-15 groups as authority

**Verdict: STANDS.** SR2: still describes it; "with no organization" is right for `systemAdmin`, which passes every organization.

Counts of `isInGroup(` outside tests: mr-mantle 38 (37 ADMIN), mr-boss 74 (67), mr-marble 4, base 22 (15), dev 1. `systemAdmin()`: 62 uses in mr-mantle
services, 27 in mr-boss. `M/service/mantle/product/ProductAccess.js:2-11`: `has()` gives ADMIN every permission.

**User failure:** nobody can delegate these without making a person ADMIN. And a NEW one, see NEW-1.

**Proposed permissions.**

| Use | Permission | State and place |
| --- | --- | --- |
| Allocation, milestone, timesheet, rates, notes, contacts | ALLOCATION_APPROVE, MILESTONE_APPROVE, TIMESHEET_APPROVE, TIME_ENTRY_RATE, RECORD_NOTE_ADMIN, CONTACT_ADMIN | Exist, and ADMIN is granted each in seed: just delete the `isInGroup('ADMIN') \|\|` (and BOSS's nine `BOSS_CONTACT_ADMIN` tests) |
| Work's `isAdmin`, `allProjects` (every organization) | `PROJECT_ALL_ORGANIZATIONS`, named as SALES_, PEOPLE_, MAINTENANCE_ALL_ORGANIZATIONS are | New: `M/data/10-seed/Collaboration.xml` beside PROJECT_VIEW_ALL |
| Forum and Smithy operator (`ForumCore.js:205`, `ForumOperations.js:355`, `BootstrapServices.xml:32`; 28 `isOperator()` uses) | `PUBLIC_SITE_OPERATE` | New: `M/data/10-seed/Collaboration.xml` |
| Git mirror, fetch, collect, check, export, import (`B/screen/Projects/Code/RepositoryDetail/Settings.xml:109-176`, `CodeServices.xml:91`, `:256`, `:338`) | `GIT_REPOSITORY_ADMIN` | New: `F/data/MoquiSetupData.xml:263` beside GIT_CI_ADMIN, checked in org.moqui.git.GitServices |
| Fetch a drive's mirror (`Files.xml:417`, `DriveSettings.xml:96`, `KnowledgeServices.xml:1615`) | the same GIT_REPOSITORY_ADMIN | as above |
| Any HTML in a wiki space (`WikiServices.xml:1615`, `KnowledgeServices.xml:1775`) | `WIKI_ANY_HTML`, sealed (MoquiDefaultConf authz sealed-permissions) | New: `F/data/SecurityTypeData.xml` |
| Demo loads (5 sites), account and privileged-group rules in org.moqui.admin Access.js | none | Leave on ADMIN |

Each new one is granted to ADMIN with a fixed `userGroupPermissionId` (as `SEED_UGP_EVIDENCE_ADMIN` is), and to no other group.
**Order:** exist-already deletions first (S), then move `ProductAccess.js` to `M/service/mantle/Access.js` with a re-export (S), then each new permission
(M in all). **Risk:** `systemAdmin()` also means "every organization"; keep it for that until each area's *_ALL_ORGANIZATIONS is used.
**Owner:** the new names, and whether `has()` stops passing ADMIN by group. Recommend yes, after a check that seed grants ADMIN everything:
PARTY_LOCATION_EDIT is not granted today (`Access.xml:400`).

## R:B1-1 and R:B2-15 party names without the privacy rule

**Verdict: PARTLY.** SR2: overstated as a privacy gap. The shared reader: `M/service/mantle/ledger/EntityLib.js:226`. Local readers of Person,
Organization or PartyDetail by name function: 104 (71 mr-mantle, 30 mr-boss, 3 mr-marble, by script).
**Wrong part:** many copies read `PartyDetail` without `disableAuthz` (`ProjectServices.xml:2743`, `EventServices.xml:1811`, `ResourceServices.xml:1016`, `ProjectReportServices.xml:527`, B
`ChatterServices.xml:488`), so the MANTLE_PRIVATE_CONTACT and org filters (`M/data/15-seed-initial/OrganizationFilters.xml:225-229`) hide the contact when authorization is on;
they leak only in a block that disabled it. About 20 read only an organization's name. The copies that always skip the rule use a `disableAuthz` helper:
`party/Identity.js:147`, `Invitations.js:87`, `Lifecycle.js:117`, `SupplierProfile.js:317`, `SharedDevices.js:39`, `order/PurchasePolicy.js:30`, `SupplierPortal.js:60`,
`product/StoreSubscriptions.js:72`, `other/LocationRecordShares.js:55`, `sales/SalesAccounts.js:50`, `work/EventRegistrationPlaces.js:76`, `ResourcePolicy.js:143`, `edi/X12Documents.js:67`, B
`Purchasing.js:201`, `CustomerService.js:204`.
**Failure:** another user's personal contact shows by name only where a business record names it; a document sent to that party (X12, a supplier
portal's own page) *should* show it. The daily cost is the other difference: person-first or organization-first, middle name or not, and
one query a row (138 lines call `partyNames([...])` with a listed id or two).
**Fix:** `partyName(id)` beside `partyNames(ids)` in EntityLib; replace by area, with an explicit `{own: true}` for documents to the party. **Size:** M, low
priority. **Owner:** none.

## R:B2-5 the rule for a task of no project, twice

**Verdict: STANDS as a copy; the described difference does not bite.** `TaskServices.xml:132-145` reads `organizationPartyId` first, `WorkAccess.managesUnprojected`
(`WorkAccess.js:80`) the owner only. But `create#Task`'s `ownerPartyId` defaults to the caller (`TaskServices.xml:332`) and an own task passes before the rule is
asked (`WorkAccess.js:118`).
**The real gap:** `create#Task` and `create#SimpleTask` take every WorkEffort field, so any user who may call them sets `organizationPartyId` to any
organization, and no check reads it. **Fix:** `managesUnprojected(ownerPartyId, organizationPartyId)` used by both, and `requireCreate` refuses an organization that is
not one of the user's. **Size:** S. **Spec:** none names it. SR2: no row.

## R:B2-6 line managers read raw

**Verdict: STANDS, narrower than written.** SR2: right, lines unchanged (`TimesheetServices.xml:433`, `:1062`; `TimeServices.xml:1684`; `ProjectReportServices.xml:337`). A fifth, for display only:
B `projects/ResourceServices.xml:500`. The rule is `humanres/People.js:202` `linesOf`.
`Employment.js:483-510` ends the old PrtManager row when an assignment changes the manager, so a replaced manager normally loses access. What is left: a row
kept "in use" at another employer, a row added by hand, and a manager with no shared employer. Those still approve and read the person's time.
**Fix:** `get#LineReports` and a new `get#LineManagers` in mantle.humanres over `linesOf`; the four call them. **Risk:** an install with PrtManager rows and no
Employment records: `linesOf` drops a line whose people have no employer, so its line approval policy would stop. Keep the raw row there.
**Size:** M. **Spec:** `M/test/work/WorkTimeEntries.spec.js` uses PrtManager; add the two-employer case. **Owner:** that fallback; recommend keeping it.

## R:B2-8 two readers of mail authentication

**Verdict: STANDS as a duplicate; the security weight is Low.** SR2: describes the code, now `F/service/org/moqui/mail/EmailClientServices.xml:2046-2062`; Medium is too high.
The weaker reader feeds only `fromVerdict`, whose `pass` decides only whether remote images load in mail that claims to be from the reader's own address
(`Mail.qvue:2025`). A trusted sender's images need no pass. It already limits itself to mail this listener delivered and to the configured authserv-id,
and the listener drops other servers' fields then (`crates/moqui-mail/src/delivery.rs:751`). No sender is authenticated by it for posting or cases: those use ForumCore's
(`forum/ForumCore.js:1256`, `request/Channels.js:372`).
A real parser flaw: it splits on `;` without reading quotes, so a quoted `smtp.mailfrom` holding `; dmarc=pass header.from=...` reads as a pass when the true result is
`dmarc=none`. The Rust `entries()` (`delivery.rs:1330`) handles this.
**Fix:** expose one verdict from moqui-mail (over `entries`, `first_entry`, topmost field, strict DKIM) as a host call; all three use it and `ForumCore.js:1145-1280` goes.
**Specs:** `crates/moqui-mail/src/client_tests.rs:3342`, `M/test/forum/MailingLists.spec.js:604`. **Size:** M. **Owner:** none.

## R:B2-9 forum file intake

**Verdict: STANDS as a duplicate; Low.** SR2: right, now `forum/Forum.js:2825`, `ForumCore.js:2278`. `stageAttachment` trusts `file.contentType`, with no leading-byte check (avatars too).
What the review left open is answered: files are served with an inert type, `nosniff`, `attachment` and a sandbox policy (`P/service/pass/Facade.js:75-95`), and inline only as a
re-encoded PNG thumbnail. So a false type reaches a user only as a download with the wrong extension, after the scanner.
**Fix:** `party/PortalMedia.js` takes a type table and size per purpose (add gif, webp, woff2, and a text rule: no NUL byte, valid UTF-8); Forum, ForumImport and ThemeAuthoring
call its `sniff` and scan step. Keep the forum's quarantine row and its daily counts. **Size:** M. **Owner:** none.

## R:B2-20 forum search

**Verdict: STANDS.** `forum/Forum.js:3745`, `:3754`: `like` with no `ignoreCase`, so on PostgreSQL "Cash" does not find "cash". The code after it lower-cases (`:3779`), so
insensitive was meant. Rows hidden after the limit (`:3773`) shorten a page, though `nextCursor` stays right. `%` and `_` are post-filtered, so no wildcard leak.
**Fix:** `.ignoreCase()` on both conditions now (S); loop in batches as `smithy/Smithy.js` does above `:109` for short pages. **Spec:** `RecordTopics.spec.js:51` searches the exact
case; add the other. SR2: no row (near G:C-7). **Owner:** none.

## R:C1-8 create#InvoiceCredit

**Verdict: STANDS as a pass-through; the security reading is WRONG today.** SR2's row ("the Mantle service has no finance check of its own") should be closed:
`create#InvoiceCreditMemo` (`M/service/mantle/account/InvoiceServices.xml:2412`) asks `workflow.scope` need write when linked (`:2460`, `lib.writeInvoice`: RECEIVABLE_EDIT or PAYABLE_EDIT in the
organization), and `legacyEdit` for a person's unlinked call (`:2455`). The BOSS wrapper always links, so it is checked though authorization is off.
**Fix:** add `create#InvoiceCreditMemo` to the Accounting artifact group (`B/data/BossAccountingSetupData.xml:118`), call it from `InvoiceDetail.xml:70` with `linkToOriginal:true, allocateToLines:true`,
delete the wrapper and its stale text; three specs name it (`AccountingAccessChoices.spec.js:200`, `AccountingAccessWrites.spec.js:442`, `AccountingReceivables.spec.js:407`).
**Depends on** B1-7: the unlinked path's check is `personCall`'s. **Size:** S. **Failure:** none, cleanup.

## R:A2 refusals that surface as 500

**Verdict: STANDS, much wider than three files.** SR2: right but incomplete. The three helpers: `F/service/org/moqui/admin/Readiness.js:39`, `chat/MeshRadio.js:172`,
`maps/MapProviders.js:1138`. Also unmarked: `maps/GeoData.js:774`, `OvertureData.js:819`, `MapSources.js:1241`, `M/service/mantle/other/LimitsServices.xml:28`, `marketing/MarketingPartyMerge.js:84`,
`product/PricePolicy.js:56`. Beyond helpers, 48 inline `new Error('PERMISSION_DENIED...')` throws carry no mark: 31 in mr-boss screens (Marketing, Maintenance, Sales
area guards), 7 in mr-boss services (`accounting/Payables.js:69`, `Collections.js:27`, `PaymentRuns.js:13`), 5 in mr-mantle, 5 in the framework.
**Failure:** by the documented rule (docs/dev/JS-Core-API.md, `errorMark`, `isFault`) a user without the right gets a 500 "fault", and a client retries, where a 403 is meant. Not run.
**Fix:** use `Object.assign(new Error(text), ec.message.errorMark("unauthorized"))`. In the framework, one `org/moqui/Refusals.js` `denied`; in Mantle and BOSS, EntityLib's `denied`
(a plain refusal, 4xx). A lint for `new Error("PERMISSION_DENIED` is cheap. **Specs:** `F/test/AdminReadiness.spec.js` tests the text, not the class; add one status check per area.
**Size:** S for the framework, M with BOSS. **Owner:** none.

## R:C2-7 raw fetch

**Verdict: PARTLY.** SR2's row (RequestIntake) can be closed: the transition is deliberately anonymous, `require-session-token="false"` (`B/screen/RequestIntake.xml:28`), bound by the link's token,
a rate limit and an optional CAPTCHA, and it uses XHR only for upload progress. Also mistaken: `WebrootVue.qvt.js:3296` reads `$root.moquiSessionToken`, which is kept in step (`:12854-12863`).
What stands is cleanup: 13 calls in PASS, 4 BOSS uploads or beacons plus `Vault.qvue:1214`, and WebrootTerminal, WebrootCrypto, MoquiFind and `Sql.qvue:484`.
`WebrootSpeech.js:168` posts with no token to the gateway's transcription path; whether that path needs one was not checked.
**Fix:** `onUploadProgress` and `responseType` on `moqui.request` (`MoquiLib.js:610`), then replace. **Failure:** none, cleanup. **Size:** M, low priority.

## R:C2-14 PASS notices in session keys

**Verdict: STANDS, cleanup.** 17 distinct `pass*Notice/Error/Form` keys in P/screen; `savedMessages`, `savedErrors` and `errorParameters` are used nowhere in mr-pass. Example `P/screen/Support/Support.js:17-60`.
**Failure:** none; a notice can show late in another tab. **Fix:** one `flash` in `P/screen/Shared/Portal.js` (`set(app, {notice, error, form})`, `take(app)`). Do not move to the framework's saved messages: PASS
redirects itself so that a refusal does not roll back the request (CS-UI-001). **Size:** S to M.

## NEW

- **NEW-1 (Medium): what an administrator turned off for agents is ignored by Mantle and BOSS.** `ProductAccess.has()` returns true for the ADMIN group before it asks `hasPermission` (`M/.../product/ProductAccess.js:5`),
  and `is_in_group` does not read what is withheld (`crates/moqui-core/src/user/preference.rs:191`), while `has_permission` does (`:232`). docs/ai/Assist.md:157 promises a permission turned off is not held. So an ADMIN who turns off
  ACCOUNTING_GL_POST for agents still has an agent that passes Mantle's check; artifact group narrowing still applies. The same holds for every `isInGroup('ADMIN') || hasPermission(...)`. Fix: a host read of "withheld"
  that `has()` asks first (S), or the end of ADMIN by group above.
- **NEW-2 (Medium): isPermittedOwn passes when authorization is disabled** (C1-3), with about nine callers that assume otherwise.
- **NEW-3 (Medium): a forum member's erasure on one site ends their memberships on the others**, and an export includes them (G:B1-2).
- **NEW-4 (Medium): packing by scan skips the pack permission and facility check** (B1-7).
- **NEW-5 (Low): create#Task accepts any organizationPartyId** (B2-5).
- **NEW-6 (tests): four specs whose conditions name no field** (G:B1-2).

## Security-Review2's rows, in short

| Row | Still describes the code? |
| --- | --- |
| G:B2-5 | Yes; severity Medium; the PartyForms caller is dead code |
| R:B2-3, R:C1-4 | Yes; lines stale; severity Low to Medium, not High |
| R:B1-7, R:B2-2 | Yes; lines moved; add the pack scan bypass |
| R:C1-8 | No: Mantle checks on both paths. Close |
| R:B1-12, R:B2-4, R:C1-15 | Yes |
| R:B1-1, R:B2-15 | Partly: filtered reads are not leaks |
| R:B2-6 | Yes, narrower |
| R:B2-8 | Yes as a duplicate; Low |
| G:B1-2 | Yes; replace "unread" with the 23 sites |
| R:A2 | Yes, incomplete |
| R:B2-9 | Yes; Low, as it says |
| R:C2-7 | Deliberate, confirmed. Close |

Decision 8 holds here: `store#PartyContactInfo` must not become an agent tool before G:B2-5 is fixed.

## Not checked

Nothing was run: status codes, the erasure, the scan pack and the draft read are from code. Variable maps in `condition(x)` and 237 literal maps with an unresolved entity name.
Callers that reach isPermittedOwn with authorization disabled. Whether org.moqui.git services check rights themselves. The rest of SR2's table (G:A2-*, EW, C1-1/-9/-12, A4, C-7).
