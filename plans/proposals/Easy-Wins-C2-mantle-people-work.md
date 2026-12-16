# C2. Mantle logic that no app exposes: people, work and the public side

Read only. Paths are relative to `/home/user/src`. Scripts: `/home/user/scripts/C2/` (`list_unexposed.py`,
`module_counts.py`, `who.sh`).

## 1. Summary

- The 12 areas hold 2,210 Mantle services in 128 files. 1,640 have an app caller by name, 570 do not, and 75 are
  called by Marble only (`module_counts.py` over `usage-scan.json`).
- Almost all of the 570 are false gaps: notification approve and refuse services, job and ECA workers, the DAV
  server's callbacks, services BOSS reaches through a prefix constant or the JS module, and legacy payroll that the
  People design leaves alone. `usl-inventory.md` names most of them with the reason.
- The real wins are joins between two finished things, not unused single services. The best one: the Commons Search
  page opens most results in the Tools raw data editor, while the command palette already maps the same results to
  BOSS screens.
- Second: six calendar projections (shifts, team absence, interviews, work orders, due maintenance, campaigns) are
  seeded and served to phones over CalDAV, and the Commons Calendar never shows them.
- 11 wins: 9 small, 2 medium. 2 high value, 6 medium, 3 low. 7 unplanned, 2 partly planned, 1 planned and deferred,
  1 a known gap.
- Nothing proposed here sits on an entity the data model review retires.

## 2. Wins

| ID | Win | Built (evidence) | Missing where (evidence) | The work | Effort | Value | Plan |
|---|---|---|---|---|---|---|---|
| C2-1 | Commons Search results open the BOSS screen of the record, not the raw data editor | `ironstone.commons.PaletteServices.get#RecordLink` maps 10+ document types to BOSS screens (`mr-boss/service/ironstone/commons/PaletteServices.xml:28-130`); the palette uses it for every search result (`:494-503`) | `mr-boss/screen/Commons/Search.xml:141` links `${result.url}` as it comes; that url is the seeded `linkSet="boss"` link, which for 10 of 13 types is `/apps/tools/Data/Browse/AutoEdit/AutoEditMaster?aen=...` (`mr-mantle/data/15-seed-initial/Documents.xml:92-93, 135-136, 208-209, 231-232, 257-258, 289-290, 319-320, 343-344, 367-368`; `InventoryAndWorkDocuments.xml:192-193`) | In Search.xml's actions pass each result through `get#RecordLink` as the palette does, keep `result.url` as the fallback; or repoint the ten seed rows | S | H | Unplanned. Grepped `mr-boss/plan/*.md`, `mr-moqui/plans/*.md` for `AutoEditMaster`, `linkSet`, `link set`: only Tools and security text. `design-drawers-commons.md:445, 2560` only say Search is the palette's "more" page |
| C2-2 | Projected calendars (My shifts, Team absence, My interviews, My work orders, Due maintenance, Campaign calendar) appear in the Commons Calendar rail | Six `CalendarProjection` rows (`mr-mantle/data/15-seed-initial/People.xml:207, 278, 345`; `10-seed/Maintenance.xml:132-137`; `10-seed/MarketingAndCommerce.xml:269`); owner contract `define#ProjectionOwner` and reader `get#ProjectionObjects`, `get#DavCollections` (`mr-mantle/service/mantle/work/CalendarDavServices.xml:162-177, 178, 229-251`) | `ironstone.commons.CalendarServices.get#CalendarEvents` reads the user's calendars and tasks only (`mr-boss/service/ironstone/commons/CalendarServices.xml:285-300`); no BOSS, PASS or Marble file names `CalendarProjection`, `ProjectionOwner` or `DavCollections` except a comment in `mr-boss/screen/Marketing/Calendar.xml:24` | Add the admitted projections to the rail list (`Commons/Calendar.xml:32-36`) and call each owner's `eventList` for the window in `get#CalendarEvents`; read-only events with the owner's link | M | H | Partly planned: `design-drawers-commons.md:2511` says "`get#DavCollections` and the Calendar rail list it"; the rail half was not built. `design-crosscut.md:551-559` |
| C2-3 | Settings > Sync says what will sync: the calendars, task list, projected calendars and contact books this user's device gets | `CalendarDavServices.get#DavCollections` (`CalendarDavServices.xml:229-251`) and the same in `mantle/party/ContactDavServices.xml`; `ContactProjection` Sales My accounts (`mr-mantle/data/10-seed/Sales.xml:167`) | `mr-boss/screen/Commons/Settings/Sync.xml:65-133` shows app passwords, devices, server addresses and set-up steps, no list of collections | One read in Sync.xml's actions and one list section | S | M | Unplanned for the list: `design-drawers-commons.md:473` describes Sync as device set-up only |
| C2-4 | Snooze on a reminder notification | `mantle.work.EventServices.snooze#Reminder` (`mr-mantle/service/mantle/work/EventServices.xml:2715-2729`; spec `mr-mantle/test/work/CalendarServices.spec.js:598`); topic `WorkEffortReminder` is a sticky alert (`mr-mantle/data/15-seed-initial/Notifications.xml:53-55`) | `mr-boss/screen/Commons/Panel/Notifications.xml:64-78` has approve and refuse transitions only; `Commons/Calendar/EventDetail.xml:115-128` adds and removes a reminder; no app names `snooze#Reminder` | One transition and a "Snooze" menu (10 min, 1 hour, tomorrow) on reminder rows of the panel | S | M | Partly planned: `design-crosscut.md:3580` "a job that sends on topic WorkEffortReminder with snooze". Not in `usl-inventory.md` |
| C2-5 | Case tags are editable in Customer Service settings | `mantle.request.SupportCaseServices.save#CaseTagDefinition` (`mr-mantle/service/mantle/request/SupportCaseServices.xml:245-256`) over `RecordTags.js` `save` (`mr-mantle/service/mantle/record/RecordTags.js:80`; five seeded defaults `:9-15`); spec `mr-mantle/test/request/SupportCases.spec.js:728-733` | BOSS reads tags (`mr-boss/service/ironstone/customerservice/CustomerService.js:875`, `Cases.js:236-240, 754`, `Replies.js:186`) and never saves a definition; `mr-boss/screen/CustomerService/Settings/` has 13 screens, none for tags | One settings screen (list, add, rename, retire) beside `CaseTypes.xml`, same pattern | S | M | Unplanned. `design-customer-service.md:924, 1056` and `archive/data-model-review/Request.md:36` cover the tag entity, no settings screen; no row in `usl-inventory.md` |
| C2-6 | A record's outside links can be seen and ended: who holds a link to this case, invoice, order or quote, until when, with Revoke | `find#AccessCapabilities` (by recordType and recordId, no tokens) and `revoke#AccessCapability` (`mr-mantle/service/mantle/party/ExternalAccessServices.xml:110-121, 101-109`; `ExternalAccess.js:552, 531`); nine record kinds (`ExternalAccess.js:26-185`) | `find#AccessCapabilities` has no screen caller (only an authz row, `mr-boss/data/BossAccountingSetupData.xml:138`); revoke is called only inside issue and withdraw steps (`mr-boss/template/AccountingRecords.xml:84-88`; `usl-inventory.md:2450`). Case links are made on every agent reply and last 60 days (`mr-mantle/service/mantle/request/SupportNotices.js:88-93, 108-130`) | One shared section ("Shared links": list and Revoke) included on CaseDetail, the accounting record template and the Sales quote | M | M | Unplanned. Grepped `mr-boss/plan`, `mr-pass/plan` for `AccessCapabilit` with list, find, revoke: only `impl-accounting.md:812` naming the services |
| C2-7 | Projects staffing shows whether a candidate holds the qualification the role needs | `mantle.humanres.DevelopmentServices.check#Qualifications` (`mr-mantle/service/mantle/humanres/DevelopmentServices.xml:194-210`); Maintenance already reads the answer (`mr-boss/screen/Maintenance/WorkOrders/WorkOrderDetail/Overview.xml:26-27`) | `mr-boss/screen/Projects/Resources/Allocations/Staff.xml:14-19` ranks candidates by free hours and skill; no file under `mr-boss/screen/Projects` or `mr-boss/service/ironstone/projects` contains "ualification" | One call per candidate in `get#StaffCandidates` and a badge column | S | M | Planned, deferred: `design-projects.md:2015` "check#Qualifications for a placeholder's skill is later Projects work (impl-people §7)" |
| C2-8 | Restore an expired address, phone or email on a contact | `mantle.party.ContactServices.undelete#PartyContactMech` (`mr-mantle/service/mantle/party/ContactServices.xml:1464-1477`; specs `mr-mantle/test/party/PartyContactPeriods.spec.js`); Marble has the button (`mr-marble/screen/SimpleScreens/Party/EditParty/ExpiredPostal.xml:20`, `ExpiredContactOther.xml:20`) | `mr-boss/template/ContactRecord.xml:249-250` shows expired rows ("Show expired"), `:508` strikes them through, `:510, 605` give row actions only when not expired | One transition and a "Restore" row action on expired rows of the shared contact record | S | M | Unplanned: `usl-inventory.md:1323` both columns blank; `ss-inventory.md:737-739` maps the expired lists to ContactDetail without the restore |
| C2-9 | Undo "Not a duplicate" and see the pairs already decided | `mantle.party.DuplicateServices.unmark#PartyNotDuplicate`, `get#PartyNotDuplicates` (`mr-mantle/service/mantle/party/DuplicateServices.xml:506-512, 441-447`; spec `mr-mantle/test/party/Contacts.spec.js`); Marble uses it (`mr-marble/screen/SimpleScreens/Party/EditParty/FindDuplicates.xml:32`) | BOSS only marks (`mr-boss/screen/Commons/Contacts/Duplicates.xml:55`, `Compare.xml:49`, `Sales/Accounts/MergeAccounts.xml:28`); `unmark` appears nowhere in `mr-boss` | A "Decided" filter on Duplicates with an Undo action | S | L | Unplanned: no row for either service in `usl-inventory.md`; `design-drawers-commons.md:916` lists Compare, merge and Not a duplicate only |
| C2-10 | Change a contact from person to organization or back | `mantle.party.PartyServices.convert#PartyToOrganization`, `convert#PartyToPerson` (`mr-mantle/service/mantle/party/PartyServices.xml:1270-1310`); Marble has both (`mr-marble/screen/SimpleScreens/Party/EditParty.xml:46-58, 326, 344`) | No BOSS caller; `mr-boss/template/ContactRecord.xml` has no convert action | Two transitions and one menu item with a confirm on the contact record | S | L | Unplanned: `usl-inventory.md:1350-1351` and `ss-inventory.md:697-698` both columns blank |
| C2-11 | "Copy customer link" on a case | `mantle.request.SupportCaseServices.get#CaseCustomerLink` (`SupportCaseServices.xml:1305-1317`; `SupportPortal.js:1199`) | No BOSS caller; the link only goes out inside agent mail (`impl-customer-service.md:3189-3194`) | One transition and a button on CaseDetail's header (sits well beside C2-6) | S | L | Known gap: `usl-inventory.md:2739` "not yet called by CaseDetail's reply" |

## 3. Details

**C2-1, Search opens the right screen (S, H).** Universal search returns, per result, the link of the caller's link
set (`mr-mantle/service/mantle/search/UniversalSearchServices.xml:151-152, 279`). BOSS asks for link set `boss`
(`mr-boss/screen/Commons.xml:45-46`, `Commons/Search.xml:29, 41-42`). In Mantle's seed only Task, Event and Request
have a `boss` link to a BOSS screen (`InventoryAndWorkDocuments.xml:243-244, 284-285, 333-334`). Party,
CommunicationEvent, Product, Facility, WikiPage, Order, Invoice, Shipment, Asset and Project point at the Tools
entity editor. `mr-boss/data` has no `DataDocumentLink` override (grep), while Marble ships its own rows
(`mr-marble/data/ZmeMarbleErpSetupData.xml:43-58`). So a user who searches for a customer on the Search page, or
follows the palette's "more" link (`PaletteServices.xml:473-510`, moreUrl `/qapps/Commons/Search?q=...`), lands in a
raw editor most users have no grant for. The palette has the fix in place: it calls `get#RecordLink` with the
document type and id and falls back to the raw url. The same six lines in Search.xml close it. Gain: search results
open Customer360, OrderDetail, InvoiceDetail and so on, the same as the palette. Not in the redundancy or gotcha
reviews as a finding (grep of `/mnt/project-files` reviews for `Commons/Search`, `search#Universal`: one scan row).

**C2-2, projected calendars in the Calendar (M, H).** A projection is a read-only calendar whose events an owner
service computes with the owner's checks. Six are seeded and the CalDAV server lists them for a phone. Inside BOSS
the same person must open People for shifts and absence, Maintenance for work orders and Marketing for the campaign
calendar. The design said the rail lists them. Work: in the rail's read add the projections whose owner admits the
user (the `admitted` half of the owner contract), and in `get#CalendarEvents` call the owner's event list for the
visible window and map it to the grid's event shape, read-only, with a link to the owner's screen. One service file,
`Calendar.qvue` rail and colour, a spec. Gain: one calendar in BOSS shows a person's shifts, leave, interviews, work
orders and campaigns without a phone.

**C2-3, what syncs (S, M).** The Sync screen tells a user how to connect a device and never what the device will
receive. `get#DavCollections` exists for calendars and for contact books and answers exactly that for the signed-in
user. Gain: a user sees "Calendar, Tasks, My shifts, Team absence, My accounts" before setting up a phone, and
support can tell why a collection is absent.

**C2-4, snooze a reminder (S, M).** The reminder alert stays on screen until dismissed. The Today page can snooze a
task (`mr-boss/screen/Commons/Today.xml:44-49, 174`), the notification cannot, though the service is written and
tested. Gain: "remind me in an hour" from the alert itself.

**C2-5, case tag settings (S, M).** Tags are request-scoped definitions with five seeded defaults (Billing,
Shipping, Product, VIP, Follow up). Agents pick from them on cases, replies and rules. A manager who wants a sixth
tag has no screen; the only writer is the Mantle service. `RecordTagDefinition` is the tag entity the data model
review keeps (`archive/data-model-review/Request.md:36`). Gain: a Customer Service manager adds and retires tags.

**C2-6, outside links (M, M).** A capability is a bearer link an outside party holds to one record. BOSS issues them
for supplier invoices, quotes and, on every agent reply, cases. Nobody inside can see which links are live for a
record or end one, short of withdrawing the quote. The list and revoke services check the issuing permission
themselves. Work: one shared section (`section-include`) with a list (contact, scopes, issued, expires, last used)
and a Revoke row action, included in three places. Gain: when a case mail was sent to the wrong address, the agent
ends that link from the case.

**C2-7, qualification in staffing (S, M).** People keeps qualifications, expiry and the check; Maintenance uses the
check when assigning a work order. Projects ranks candidates for a role by free hours and skill and does not say
whether a required certificate has lapsed. Both designs name this as later Projects work. Gain: a project manager
sees "certificate expired" before allocating.

**C2-8, restore expired contact data (S, M).** BOSS shows expired addresses and phones and offers no way back. The
service survives the data model review, which only changes its key (`archive/data-model-review/Party.md:75`). Gain: an
address ended by mistake is restored in one click instead of typed again.

## 4. Inventory

Counts are services by caller, from `module_counts.py` (name-based; under-counts BOSS use through prefix constants
and direct JS module calls).

| Area | Services | BOSS | Marble | PASS | Any app | Marble only | No app caller | No caller of any kind |
|---|---|---|---|---|---|---|---|---|
| party | 362 | 192 | 66 | 13 | 239 | 34 | 123 | 25 |
| work | 587 | 412 | 101 | 0 | 442 | 30 | 145 | 21 |
| humanres | 358 | 255 | 13 | 0 | 259 | 4 | 99 | 33 |
| request | 182 | 110 | 12 | 14 | 128 | 4 | 54 | 10 |
| marketing | 217 | 151 | 0 | 16 | 167 | 0 | 50 | 8 |
| sales | 71 | 58 | 8 | 0 | 58 | 0 | 13 | 2 |
| forum | 166 | 17 | 0 | 122 | 127 | 0 | 39 | 1 |
| smithy | 188 | 3 | 3 | 145 | 150 | 2 | 38 | 9 |
| public | 74 | 31 | 0 | 40 | 67 | 0 | 7 | 4 |
| pass, record, search, GeneralServices | 5 | 2 | 2 | 0 | 3 | 1 | 2 | 2 |

The modules the task named:

| Module | Services, no app caller | Verdict | Evidence |
|---|---|---|---|
| humanres/PayrollServices | 24, 24 | Legacy; People neither calls nor reads it | `usl-inventory.md` HumanRes rows citing design-people §8.4 |
| humanres/PayrollDocumentServices, PayrollLocalizationServices | 9, 9 | Deliberately waiting on a real localization | `usl-inventory.md` HumanRes rows, impl-people P31 |
| humanres/EmploymentServices | 6, 5 | Legacy update and delete; the job `apply_EmploymentDueAssignments` covers the rest | same |
| party/ContactDavServices, work/CalendarDavServices | 23, 21 | Headless by design: the framework DAV server calls them. `get#DavCollections` is the exception (C2-2, C2-3) | `CalendarDavServices.xml:162-251` |
| party/FormDefinitionServices | 9, 0 | Fully reached | scan |
| request/PeopleCaseServices | 9, 2 | Reached; the two are notification approve and refuse | scan, data count |
| party/CommunicationServices | 50, 20 | Reached through the `COMM` prefix constant | `mr-boss/service/ironstone/comms/InboxServices.xml:731, 734` |
| party/MessageServices | 29, 15 | Workers of `run_MessageDeliveries` and `run_DeliveryReports`; receipts shown by Marketing's own detail | `mr-boss/screen/Marketing/Sends/RecipientDetail.xml:36, 158-167` |
| party/TimeServices | 10, 6 | Marble's time period forms; periods are accounting's (C1) | `usl-inventory.md:1368-1376` |
| work/TimeServices | 25, 14 | Reached through `ironstone.projects.TimeServices` | `mr-boss/service/ironstone/projects/TimeServices.xml:904-998` |
| work/TaskServices | 36, 7 | Reached; comments go through Shared/Chatter | `usl-inventory.md:1841-1843` |
| work/ProcessServices | 25, 6 | Mostly reached (Maintenance procedures); `instantiate#WorkProcess`, `find#ProcessInstructions` not examined | `mr-boss/screen/Maintenance/Procedures/ProcedureDetail/Steps.xml:19, 137, 234` |
| work/RoutingServices | 20, 4 | Reached; the four are internal steps | scan (mantle callers) |
| request/SupportCaseServices | 65, 17 | Reached by BOSS (38) and PASS (10); jobs take most of the rest; C2-5 and C2-11 are the two real gaps | scan |
| marketing/MarketingFormServices | 20, 7 | Reached; second readers such as `get#ResponseStats` are shown by `Shared/SurveyResponses.xml:24-84` | read |
| marketing/AutomationServices | 18, 5 | Job-driven (`run_Marketing*`) | job seed |
| party/ExternalAccessServices | 6, 3 | Real gap: list and revoke (C2-6) | above |
| party/DuplicateServices | 13, 4 | Reached except undo (C2-9); the bulk check job is paused and run on demand | `mr-boss/screen/Commons/Contacts/Duplicates.xml:35` |

Other things surveyed: search index coverage (13 document types in the `mantle` feed, opportunities and quotes in
`mantle_sales` and reached by the palette's Sales provider, `impl-sales.md:1113, 1187`); seeded jobs in these areas
(two paused, both deliberate); email-rule and chat "create from" kinds; Mantle REST top-level resources; PASS
account hub cards (`mr-mantle/service/mantle/public/PublicApps.js:9-57`).

## 5. Bigger, not easy

- More projections: a Projects milestones and releases calendar, a Manufacturing or Customer Service one, a People
  directory contact book. The owner contract is there, each needs a new owner service. Unplanned beyond the built
  list (`design-crosscut.md:1494-1497`).
- A general delivery ledger screen (every mail and text sent for a record, with receipts). `find#DeliveryReceipts`
  exists per delivery; there is no list service.
- A Marketing card on the PASS account hub ("my registrations"). No find service in
  `mr-mantle/service/mantle/marketing/MarketingPortalServices.xml:23-253`.
- Warranty coverage lookup for a customer in PASS Support. `get#WarrantyCoverage` is agent-side only
  (`mr-boss/screen/CustomerService/Returns/WarrantyAssessment.xml:23`).
- REST for requests, cases, opportunities, leave, expenses and timesheets. `mantle.rest.xml` has 442 methods and
  only "the parties of a request" (`:684`) from these areas.
- "Report a maintenance problem" from a chat message. Mail rules have it
  (`mr-mantle/service/mantle/work/MaintenanceServices.xml:611`), chat's create-from kinds do not
  (`mr-boss/service/ironstone/comms/ChatServices.xml:109-131`), and there is no from-chat service.

## 6. Checked and left alone

- Legacy payroll, W-2, 1099 and EFW2 documents: deliberate (table above).
- Every `approve#` and `refuse#` service in Attendance, Development, Expense, Leave, PayrollInput, PayrollSetup,
  Position, Recruiting, Review: called by the notification topic through the panel's approve and refuse.
- Forum and Smithy workers, delivery, moderation and import services: `pass_*` and `smithy_run_imports` jobs and
  git ECAs. `create#CaseFromTopic` is used (`mr-pass/screen/Forum/Topics/TopicDetail.xml:720`), `resolve#Redirect`
  through the facade (`mr-pass/screen/Smithy/Smithy.js:1307-1316`).
- `set#InternalMessageLabels`, `close#ListThread`; theme services (`mr-boss/screen/Commerce/Website/ThemeEditor.xml:
  74-93`); `set#TaskRelease`, `set#TaskComponent` (Projects' own PlanningServices); `get#ProjectMilestoneSummary`,
  `get#WorkEffortChildStats` (inside the Progress report); `resetAndGet#TimeEntryRates` (EditEntry and the project
  variant, `design-projects.md:700, 1793`); `get#TeamTimesheetInfo` (BOSS has its own TeamTimesheet).
- Marketing second readers (`find#CampaignCosts`, `find#LeadCaptures`): the screens show the same data through
  their detail service.
- Paused jobs `check_AllPartyDuplicates` and `generate_MaintenanceWorkOrders`: deliberate
  (`mr-mantle/data/15-seed-initial/ServicesAndJobs.xml:82`; Operations seed `:20`).
- `verify#RecordContent` (`mr-mantle/service/mantle/record/RecordServices.xml:17-24`): no caller anywhere, but
  record content is being reworked by the data model review, so not proposed.
- `set#VendorRepresentative` (`PartyServices.xml:1351-1360`): no caller; supplier side, left to C1.
- `get#BusinessTimeElapsed`: in the redundancy review, theme 3.
- `ManufacturingServices` and `ShipmentWorkServices` Marble-only rows: `usl-inventory.md:1796-1834` records each as
  replaced by ProductionServices or Warehouse tasks. C1's side in any case.
- Data model review: `PartyContactMech` (C2-8) keeps its service with a new key; `ExternalAccessCapability` (C2-6)
  only renames id and hash fields (`archive/data-model-review/Party.md:126`, `Mechanical.md:81`); `CalendarProjection` and
  `ContactProjection` (C2-2, C2-3) only rename ids (`Party.md:121`); `RecordTag` stays. None is retired.
- `mr-mantle/Planning.txt`, `ServicePlanning.txt`, `mr-moqui/plans/Dogfood.md`, `mr-pass/plan/*`: grepped for
  snooze, undelete, convert#Party, AccessCapabilit, RecordLink, AutoEditMaster, DavCollections, CaseTagDefinition,
  record tag. No plan for any win; PASS plans name the capability service only as the issuer of Shop links.

## 7. Not checked

- `instantiate#WorkProcess`, `find#ProcessInstructions`, `ProjectPolicyServices.get#/store#ProjectSetting`,
  `get#Decisions`, `get#TrackingLinkResults`, `sales get#SalesOptions`: no app caller by name; not traced through
  JS modules.
- Smithy `compute#Agreement`, `count#PipelineRun`, `bind#Repository`, `create#Group`; `ext/party`
  GooglePartyServices (3 services, specs only).
- PASS Members and Sites screens were not read screen by screen against Mantle; only by caller counts.
- ECA and notification symmetry across sibling record families was sampled (cases, tasks, events, leave), not
  listed in full.
- Party notes (`create#`, `update#`, `delete#PartyNote`, Marble only): assumed covered by Shared/Chatter, not
  verified.
- People, Marketing and Sales settings entities without a settings screen: only Customer Service was compared
  entity by entity.
- No code was run; each win is from reading both sides, not from using the screens.
