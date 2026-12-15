# MR Moqui stack: easy wins review

Date: 2026-12-15. Read-only review; nothing was built, pushed or changed in any repository, and no server was run.
The only things run were read-only scan scripts (in `scan/`) over fresh clones.

| Repository | Commit (Dec 14-15) | Layer |
|---|---|---|
| mr-moqui | 06ad9f0 | tools: Rust crates, framework, tools, webroot, basic-comms, dev-aide |
| mr-mantle | b6b6cef | logic (no screens) |
| mr-boss | 18d6274 | app services and UI (16 apps) |
| mr-marble | 0e36c00 | UI (Simple Screens) |
| mr-pass | 0ae3502 | public UI |
| mr-home, mr-three, mr-l10n | 0ce3257, 4c67223, aaadbb3 | plans and translations only, read for correlations |

David's ask (Dec 15): find the big easy wins, planned or not: things we have all the pieces for but have not put
together yet, or have not exposed in the tools or apps where they would add value. Find the wins first, then check
them against the plans. Otherwise like the earlier reviews: a general review of the tools available (mostly mr-moqui
and mr-mantle) and where they are used versus where they could or should be.

An "easy win" here means three things are true: the capability is built (and usually tested), the place that would
use it exists, and joining them is small. It is not a redundancy (see the redundancy review), not a default or an
overload (see the gotcha review), not a bug, and not a new feature.

**Result: 77 candidate wins from six code parts, 71 after merging the ones two parts found from different sides.**
11 are small and high value, 4 take about a week and are high value, 30 are small with medium value and batch well,
12 take about a week with medium value, and 14 are low value. Against the plans: 14 are already planned or recorded
as a known gap, 20 are partly planned, 36 appear in no plan, and 1 goes against a plan rule.

## How to read this

- Each id points to its part file, which holds the evidence (file:line for what is built and for where it is missing),
  the work, and the plan search that was done:
  - `A1-*`: [parts/A1-screens-shell.md](parts/A1-screens-shell.md), screen widgets and shell providers, with a per-app
    inventory table.
  - `A2-*`: [parts/A2-framework-logic.md](parts/A2-framework-logic.md), framework services, jobs, files, notifications.
  - `B-*`: [parts/B-agents-ai.md](parts/B-agents-ai.md), Assist, skills, agent tools, AI tasks, MCP.
  - `C1-*`: [parts/C1-mantle-money-goods.md](parts/C1-mantle-money-goods.md), Mantle accounting, orders, inventory,
    shipping, EDI.
  - `C2-*`: [parts/C2-mantle-people-work.md](parts/C2-mantle-people-work.md), Mantle parties, work, calendar,
    requests, people.
  - `D-*`: [parts/D-reports-comms-maps.md](parts/D-reports-comms-maps.md), Insights datasets and dashboards,
    notifications by app, calls, messages, maps.
  - [parts/P-plans-index.md](parts/P-plans-index.md): an index of every open, deferred and decided-against item in
    the plans, by area, used for the correlations.
- Effort: **S** is a day or less in a handful of files; **M** is up to about a week. "S each" means the join repeats
  per app or per page and each one is S.
- Value: **H** many users or a daily job; **M** a real gain for one role or one app; **L** nice to have.
- Plan: **planned** (a plan names this join as open or later), **partly** (a plan names the feature or the gap, not
  this join), **unplanned** (searched, named nowhere). `RW` is mr-moqui `plans/Remaining-Work.md`, `FP` is
  `plans/Future-Plans.md`; other paths are under `mr-boss/plan/` unless a repository is named.
- Raw usage counts for all 7,812 services, the entities and every screen element are in
  [scan/usage-scan.md](scan/usage-scan.md). Counts by name are leads only: section "Tools surveyed" says why.

### What was read, built or run

- **Run:** `scan/scan.py` (mine) and the small scripts in `scan/part-scripts/` (written by the part agents). All
  read-only. Nothing was compiled, no server or test suite was run, so "built" below means the code, its seed data
  and usually its spec are in the repository, not that I watched it work.
- **Read by the part agents:** every file:line cited in a part was read by the agent that wrote it. Seven agents
  worked from one brief ([parts/BRIEF-common.md](parts/BRIEF-common.md)).
- **Re-read by me:** all seven parts in full, and the code behind these: C2-1, C1-2, C1-1, C1-4, C1-5, C1-6, C2-2,
  C2-4, C2-5, A1-1 (the purchase order page), A1-2, A2-01, A2-02, A2-03, B-1 (skill list), B-2 (chip counts), B-3,
  D-1, D-2, and the plan rows in "Plans that already say the pieces exist". All held, with three corrections that
  are applied below:
  1. C2-1 is not unplanned: RW:197 lists it as open.
  2. C1-1 needs a design decision before it is a join (BOSS chose guarded actions over a direct status edit).
  3. B-2 said seven apps have no Assist chips; it is eight (Customer Service has skills but no chips), as A1-8 says.
- The other wins rest on the parts' reading.

## Do first: small and high value

Ranked by how many users see the gain, then by how small the join is.

1. **C2-1, Commons Search opens the real record page (S, planned: RW:197).** Search results in BOSS link to the
   seeded `linkSet="boss"` url, which is the generic Tools entity editor
   (`mr-mantle/data/.../Documents.xml:92-368`, `/apps/tools/Data/Browse/AutoEdit/...`), for parties, orders, invoices,
   shipments, products, assets and more. The command palette already maps the same documents to BOSS record screens
   through `ironstone.commons.PaletteServices.get#RecordLink` (`PaletteServices.xml:28-130`, used at `:490-503`).
   `mr-boss/screen/Commons/Search.xml:141` just prints `${result.url}`. RW:197 says the links stay generic "until the
   apps have record screens": they have them now. The work is one call per result row.
2. **C1-2, apply a payment to the oldest open invoices in one step (S, known gap: usl-inventory.md:210, :332).**
   `preview#PaymentAutoApplication` and `autoApply#Payment` (`mr-mantle/.../account/PaymentServices.xml:3380, :1401`)
   are built with specs, and BOSS already seeds the right to run them (`BossAccountingSetupData.xml:157`). No BOSS
   screen calls either. A preview dialog and a button on the payment page.
3. **D-1, an invoice dataset, an invoiced-revenue panel and an overdue-receivables alert (S, partly: impl-insights.md
   F67, design-insights.md:185).** The `MantleSalesInvoice` and `MantleSalesInvoiceItem` documents are indexed and in
   the `MantleSales` feed (`SalesDocumentsAndReports.xml:223, :257, :324-331`) with total, unpaid total, due date and
   status. No dataset JSON admits them, so Insights has no invoiced revenue; F67 records exactly that as missing.
   One dataset file after `mantle-sales-orders.json`, then a panel and an alert definition.
4. **D-2 / A1-5, the four shipped dashboards nobody can see in their app (S, unplanned).**
   `boss-maintenance-operations`, `boss-people-workforce`, `boss-marketing-campaigns` and
   `boss-commerce-store-operations` are in `mr-boss/report/` and named by no screen, template or service. Sales shows
   its dashboard with one `report-embed` element (`Sales/Home.xml:224`). One element on each of four homes.
5. **A2-02, Excel and OpenDocument files in the import wizard (S, partly: design-admin.md:1483 "CSV/XLSX where
   available").** `org.moqui.resource.SpreadsheetServices.read#Spreadsheet` reads a workbook into headers and rows
   and has no caller in any component. The import batch refuses anything that is not UTF-8 text and tells the user to
   "save it as CSV (UTF-8)" (`DataTransferBatch.js:225-262`). One branch there serves all 14 import targets.
6. **A1-2, palette actions for every app (S, planned: design-drawers-commons.md:265, style-guide.md:957).** The
   palette's Actions group is filled only from `palette-action`. Projects declares 5 and Admin 1; the other 14 app
   roots declare 42 `quick-create` kinds and no action, so "new bill", "receive", "new case" are not reachable from
   the palette. One line per action, pointing at the quick-create that exists.
7. **A1-1, Conversation and Files on the record pages that lack them (S each, planned: impl-purchasing.md:660-662,
   design-drawers-commons.md:2109-2120).** `chatter` and `record-files` are one element each. Sales orders and
   invoices have them; the purchase order, supplier bill, payment, Customer360, Commerce order, picklist, subcontract
   and applicant pages do not. The purchase order page is checked: neither panel in `Shared/OrderDetail.xml` or
   `template/PurchasingOrderDetail.xml`, though its plan lists "Chatter and files" among the page's parts.
8. **B-2 / A1-8, Assist chips in the eight apps that have none (S per app, partly: design-crosscut.md:526-528).**
   Accounting, Purchasing, Warehouse, Manufacturing, Projects, Products, Comms and Customer Service declare no
   `assist-prompt`; the other eight declare 1 to 6 each. A user who opens Assist in Accounting gets a blank start.
   Three to six lines per root, and a "Log as note" response action where the app has a note target (B-6 is the
   Customer Service one).
9. **B-1, procedure skills for the money and goods apps (S each, about a week for twelve, partly:
   design-crosscut.md:511-528).** `mr-boss/skill/` has 24 skills, none for Accounting, Purchasing, Warehouse,
   Manufacturing, Projects or Products. The procedures are already written as user help in `mr-boss/docs/screen/`
   (Period-Close, Bank-Reconciliation, Payment-Runs, receiving, put-away, picking and so on). Turning a help page
   into a skill is adding the header (`screens:`, `risk:`) and trimming to steps.
10. **Notification topic pass: A2-03, A2-04, D-9 (S, unplanned).** Three seed-only gaps on the same rows:
    - 22 topics that are sent (BillApproval, PaymentRunApproval, BudgetOverride, PurchaseOrderApproval and more) are
      listed under no app root, so the Notifications panel's filter by app never shows them (D-9).
    - 30 Mantle topics name no `emailTemplateId`, so the settings page offers no Email choice for them, though the
      generic `NOTIFICATION` template serves 89 other topics (A2-04).
    - `digestDefault="Y"` is set on 0 of 160 topics while the digest job runs hourly, so nobody gets a digest unless
      they opt in per topic (A2-03). This one is a default for you to decide, not only a join: approvals are the
      natural first set.
11. **C1-1, hold, release or quarantine stock from BOSS Warehouse (S, unplanned, needs a decision).**
    `change#StockStatus` and `change#StockStatuses` (`WarehouseTaskServices.xml:264, :337`) are built with a spec and
    Marble offers them. BOSS Warehouse's home counts "Stock lines on hold" and "in quarantine" but no BOSS screen can
    put a line on hold or release one. The caveat: design-warehouse.md:478 says "no direct edit of ... hold release
    ...; each uses its guarded business action", and BOSS changes status through inspection dispositions. So the win
    is the ad hoc hold of available stock (damaged pallet, customer dispute), offered as a guarded action with a
    reason, and it should not release quarantine that an inspection owns. Decide that first; the screen work is S.

## Next: about a week each, high value

12. **A2-01, previews in the Files panel of every record (M, partly: design-drawers-commons.md:509 lists "preview").**
    `FileServices.get#Preview` renders images, a PDF's first page, sheet rows, text, audio and video, and Commons
    Files uses it (`Commons/Files.xml:115, :129, :152`). The record Files panel (`Shared/RecordFiles.xml:31-138`)
    has list, upload, versions and download only. Two transitions and the preview pane reused from Files.
13. **C2-2, the six projected calendars in Commons Calendar (M, partly: design-drawers-commons.md:2511).** My shifts,
    Team absence, My interviews, My work orders, Due maintenance and Campaign calendar are seeded as
    `CalendarProjection` rows with owner contracts and a reader (`get#ProjectionObjects`), and they sync to devices
    over CalDAV. The Calendar screen in BOSS shows none of them (no reference in mr-boss code outside tests).
14. **C1-3, record a bank fee or an unexpected receipt from an unmatched bank line (M, planned:
    impl-accounting.md:1497-1503).** `ReconciliationServices.create#TransPayment` creates the payment and reconciles
    the line in one call; Marble has the screen. BOSS's unmatched list can only apply rules or find a match.
15. **B-3, "Read the bill" (M, planned and put off: design-crosscut.md:614-619, impl-purchasing.md:3677).** The whole
    extract pattern runs for expense receipts (`Expense.js:508-540`, button on the claim page). `import#Bill`
    (`InvoiceServices.xml:4684-4712`) takes the same fields. Copy the receipt reader onto the bill upload, with the
    same review-before-save step.

## Cheap and worth batching (S effort, medium value)

Grouped so each row can be one small batch. Details and evidence are in the parts under each id.

| Id | Win | Plan |
|---|---|---|
| A1-3 | Recent records and pinned saved finds on the 15 BOSS homes (Marble's dashboard has both) | unplanned |
| A1-4 | `status-bar` in the record header's status slot (120 of 131 headers use a hand-made chip) | planned: style-guide.md:299, :805-806 |
| A1-6 | Saved finds and CSV export on find lists (209 of 247 have no saved finds, 146 no export; Purchasing has no export on 15 lists) | planned: style-guide.md:262, :623, :626 |
| A1-7 | A shell chip for a running timer and "clocked in" (Marble has the pattern) | unplanned |
| A1-10 | A scannable code on the printed pick sheet (the handheld's first step is "scan the shipment") | unplanned |
| A1-15 | Tools and System entity and service names in the palette | unplanned |
| A2-06 | Download all of a record's files as one zip | unplanned |
| B-4 | Two Mantle skills tell the agent to `run_tool` services that are not exposed as tools: expose them or fix the text | unplanned |
| B-5 | A first typed read tool for Accounting, Purchasing, Warehouse, Projects, Manufacturing (ten read services are ready). Note the plan rule against it: a tool "exists only where no screen does the job" (design-crosscut.md:528-529); the agent already reaches these apps through screens | against a plan rule |
| B-6 | "Use as reply" and "Log as note" on a Customer Service answer | partly: design-crosscut.md:527-528 |
| B-7 | Log a call from the call itself with its transcript summary (`logCall` never reads `callSessionId`) | partly: design-sales.md:2631, impl-sales.md F119 |
| B-9 | "Draft from record" for product copy with `run#Generate` | design only: design-commerce.md:190-193 |
| B-10 | The MCP chart panel on the three Insights tools | unplanned |
| B-11 | Knowledge search by meaning (the hybrid search exists; wiki search is word-prefix only) | unplanned |
| B-12 / A2-07 | Find by meaning on long pages: `MoquiFind.js` is loaded by no page | unplanned |
| C1-4 | Close a fiscal year in one action (`close#Year`; Marble has it) | unplanned in BOSS |
| C1-5 | Installment schedule and prompt-payment discount on an invoice and a bill (authz row exists, no caller) | partly |
| C1-6 | Un-ship a shipment made in error (`unship#Shipment`, permission seeded) | unplanned |
| C1-7 | EDI documents sent with no acknowledgment, or stuck in sending | unplanned in BOSS; mr-mantle plan/payments-shipping-edi.md:1197 |
| C1-8 | Occupied and remaining on warehouse locations (`get#Capacity`) | planned: usl-inventory.md:2252 |
| C1-9 | Check the ship-to address on the Sales order, not at the packing bench | partly |
| C2-3 | Settings > Sync lists what will sync (`get#DavCollections`) | unplanned |
| C2-4 | Snooze on a reminder notification | partly: design-crosscut.md:3580 |
| C2-5 | Case tags editable in Customer Service settings | unplanned |
| C2-7 | Qualification state in Projects staffing (Maintenance already reads it) | planned, deferred: design-projects.md:2015 |
| C2-8 | Restore an expired address, phone or email (Marble has the button) | unplanned |
| D-4 | Record links from Insights drill rows for the newer datasets | partly: impl-maintenance.md F311 |
| D-5 | Stock nearing expiry: a dataset and an alert | unplanned |
| D-7 | Datasets from the four indexed inventory work documents | partly: design-crosscut.md:520 |
| D-10 / A1-14 | Caller context for Accounting, Purchasing, Projects, Warehouse, People calls (the parts differ: D says S each and medium, A1 says M and low; the provider service per app is the real cost) | partly: design-crosscut.md:4056 |

## A week each, medium value

| Id | Win | Plan |
|---|---|---|
| A1-9 | Today rows, quick creates and topics for Commerce, Products, Admin, Insights | partly: design-commerce.md:151-153, design-admin.md:1511, design-products.md:1369 |
| A1-11 | The Peek pane on cases, orders, invoices and leads (one BOSS list has it; Marble has ten) | partly: design-crosscut.md:3617 |
| A2-05 | Product images sized for where they show (`convert#Image` has no caller) | partly: design-products.md:247, :1036 |
| B-8 | Suggest a case's type and priority on mail intake with `run#Classify` | unplanned |
| B-13 | Let the agent read the 177 screen help pages | unplanned |
| B-15 | One seeded, paused agent trigger with an agent that serves jobs | unplanned |
| C1-10 | Payment files and positive pay to the bank, and cancel a file, from BOSS | planned: impl-accounting.md:1499 |
| C1-11 | A daily job that fetches exchange-rate proposals | unplanned |
| C2-6 | A record's outside links listed with Revoke | unplanned |
| D-11 | Texts for transactional notices through the delivery ledger | unplanned |
| D-12 | A map of facilities and equipment (layers are seeded, no map asks for them) | unplanned |
| D-13 | Fill city and state from the postal code in 6 BOSS and 3 Marble address forms | unplanned |

## Low value, listed for completeness

A1-12 totals row on single-unit lists; A1-13 show a field only for the choice it belongs to; B-14 app chat commands;
B-16 a sales-notes domain row for Commerce; C1-12 stored-value account edit, transfer, reverse (M, planned:
usl-inventory.md:91, :97-98); C1-13 store notice deliveries list (known: impl-commerce.md:1957); C1-14 bulk address
validation; C1-15 bulk cost roll-up preview (built, no spec); C2-9 undo "Not a duplicate"; C2-10 convert person or
organization; C2-11 "Copy customer link" on a case (known: usl-inventory.md:2739); D-3 weekly digests for three more
apps; D-6 orders-by-country geomap; D-8 more business events as chart annotations.

## Themes

1. **Built for Marble, or built in Mantle after BOSS's page was planned, and never joined in BOSS.** C1-1, C1-3,
   C1-4, C1-6, C1-9, C1-10, C2-8, C2-9, C2-10, A1-3, A1-7, A1-11, A1-12. Marble calls the Mantle service; BOSS's
   page stops one action short. A quick check for any new BOSS page: grep Marble for the same record's transitions.
2. **Authorized and never called.** BOSS seeds the right to run a Mantle service that no BOSS screen calls: C1-2
   (`BossAccountingSetupData.xml:157`), C1-5 (`:149`). `scan/part-scripts/C1/authz_unreached.py` lists these; it is
   the cheapest lead list in the review, and worth rerunning before a release.
3. **Assist content stops at half the apps.** Of the 16 BOSS apps, eight have no chips, seven have no skill and
   eleven have no tool (Commerce by plan), and the only AI task any app calls is the expense receipt reader. `run#Classify`, `run#Generate` and `propose#AiFieldValue`
   have no app caller at all (B-3, B-8, B-9). The part's coverage table per app is the picture to work from.
4. **Insights has more indexed than admitted.** Documents are indexed and in feeds, with no dataset (D-1, D-5, D-7),
   and dashboards are shipped with no screen (D-2). Each is one JSON file or one element.
5. **Shell providers are uneven across the 16 apps.** Palette actions (2 apps), recent records (0), shell indicator
   (0), call context (6), notification topics by app (22 topics missing). The A1 inventory table shows every hook by
   app; the empty cells are the list.
6. **Seed-only gaps.** Topic email templates, digest defaults, topic app listing, chat commands, domain rows: no code
   at all, only rows (A2-03, A2-04, D-9, B-14, B-16).

## Tools surveyed, and where they are used

The scan counts 7,812 services (3,961 in Mantle), 1,488 entities and every screen and form element, with who calls
or places each. Of Mantle's services, 1,261 have no app caller by name and 223 have only a spec or nothing. Most of
those are not gaps. Names hide calls behind `service-include` aliases, script prefix constants, direct script module
calls, template includes, gateway services called by configured name, notification approve and refuse services, job
and rule workers, DAV callbacks and REST callers. Each part's section 6 lists what was checked and left alone for
that reason (payment gateway adapters, legacy payroll, test services, paused jobs).

What the parts found, by layer:

- **Screen and form elements (A1).** The framework's record-page and list elements are used unevenly rather than
  unused. In BOSS: `chatter` and `record-files` on the Sales, Projects and shared record pages but not the eight
  pages of A1-1, `saved-finds` on 38 of 247 find
  lists, csv export on 101, `status-bar` in 11 of 131 headers, `peek-url` on 1 list, `show-total` on 0 (Marble: 37
  fields), `recent-records` and `saved-find-pins` on 0 homes. `contact-card`, `call-target`, `chat-target`,
  `record-link`, `record-lookup` and `create-from` are provider hooks, not elements to place, and are in use.
- **Framework services (A2).** Used well: files, drives, versions, notifications, data transfer. Built with no app
  caller: `read#Spreadsheet`, `convert#Image`, and `get#Preview` and `download#Zip` outside Commons Files.
- **Agents and AI (B).** Skills: 24 in BOSS, 4 in Mantle, 6 in Marble. Tool exposures: 21 in BOSS, in five apps
  (Sales 7, Insights 8, Admin 2, Marketing 2, People 2), none in the money and goods apps. No app seeds an agent
  trigger, an agent definition, suggested prompts, chat commands or evals.
- **Mantle money and goods (C1).** The gaps cluster in corrections and exceptions (un-ship, stock hold, year close,
  bank line to payment, auto-apply) rather than in the main flows, which BOSS covers.
- **Mantle people and work (C2).** Calendar projections and DAV listings, external access links, tag and duplicate
  upkeep.
- **Reports, messages, maps (D).** 22 business datasets (Mantle 8, BOSS 14) and none for Accounting, Purchasing,
  Manufacturing, Projects or Products; `report-embed` in Sales and Insights only; map layers seeded that no map
  asks for; SMS built in the delivery ledger and used only by Marketing.

## Plans that already say the pieces exist

Found in the plans index rather than from the code: the plan itself records that the capability is built and only
the screen or the join is missing. The State column says what I checked: "confirmed" means against the code, "row
confirmed" means I read the plan row and did not check the code.

| Item | Where the plan says it | State |
|---|---|---|
| Invite a customer's or supplier's contact to Billing or Supplier from BOSS | impl-accounting.md:1037: "`invite#Contact` is built and the demo uses it; no BOSS screen calls it yet" | confirmed: only `SupportDemo.js:76` calls it |
| A control for `EmailServer.storeAllowPlain` in BOSS mail settings | RW:33 | confirmed: named in no BOSS screen |
| Stored alerts after login: `get#UserNotifications` returns `showAlert`, no client reads it | RW:258 | row confirmed |
| The Plant display group has nothing to open | impl-manufacturing.md:3011; `42Users.xml:382` | confirmed; needs WallDisplay, so M or more |
| A product's storage type has no screen | impl-warehouse.md:1218 (F215) | row confirmed; pairs with C1-8 |
| A sales target's audit history has no screen | impl-sales.md:6504 (F282) | row confirmed |
| Import run records for Commons contacts and Projects work items, so Imports lists their runs | impl-admin.md:5549 (F13) | row confirmed |
| Comms' own mounts of MessageTemplates, SendingProfiles, Suppressions, CampaignDelivery | impl-marketing.md:8408-8410 | row confirmed; M |
| Insights metric sources registered but called by no Insights screen | usl-inventory.md:54-58 | row confirmed |
| "View map" on the record pages still on the "Not yet" list | design-crosscut.md:2324-2328 | row confirmed |
| Alerts to a Comms chat room | impl-insights.md:3395 | open question in the plan |
| `preview#Audience` as an aggregate-only Assist tool | impl-marketing.md:8308 (F389) | needs a new operation, not a join |
| `get#StatementPrintInfo` | impl-accounting.md:1041 (F432) | not a win: it checks no access, so no screen should call it yet |
| Projects Code taking Dev AIDE's widgets | FP:477-479 | after 0.1.0 |
| Wiki member services | FP:594-599 | after 0.1.0 |

Two plan notes look stale against the code and are worth a glance when the plans are next edited: RW:197 (C2-1: the
apps now have record screens) and impl-admin.md:5547-5548 with RW:298 (AgentsHome links). The BOSS impl plans date
from Oct 28 to Nov 15, and several "later" items in them have since been built in Mantle.

## Overlaps with the earlier reviews

- Redundancy review, theme 3 (one business answer computed several ways): several C1 and C2 wins are the positive
  side of it. Where BOSS already calls the Mantle service the redundancy review covers it; the wins here are only
  where BOSS has no action at all.
- Redundancy review, C2-1 (657 hand-made status chips, asks for a chip widget) and A1-4 here: A1-4 is the narrower
  case of the record header, where the `status-bar` element already exists. If the chip widget of C2-1 is done
  first, A1-4 becomes part of that sweep.
- Redundancy review, C2-12 (dashboards in long screen scripts) and D-2, A1-3 here: same home pages, different
  changes; batch them per home.
- Redundancy review, C2-13 (PASS building its own HTML) is the same ground as "PASS on framework widgets" under
  "Bigger" here; not repeated.
- Data model review: `OperationReceipt` adoption (operation keys hand-handled in 204 Mantle and 178 BOSS service
  files against 6 users of the entity) is its M6, M8, F7, F8, and is listed under "bigger" in A2, not as a win.
- Nothing here repeats a finding of either review.

## Bigger, not easy

Each part's section 5 lists what has the pieces but is more than a week: record panels generated from a page's
`context` line (FP:600-606), `ext-panel` (unused), offline operations for the apps, PASS on framework widgets (A1);
`OperationReceipt` adoption, xlsx output from the export wizard (there is a reader, no writer), supplier bills by
email (A2); and the agent items in B, C1, C2 and D.

## Suggested order of work

1. One sitting of seed and one-line joins: C2-1, D-2, A1-2, D-9 with A2-04, B-2. Every user of BOSS sees these.
2. Accounting batch: C1-2, D-1, C1-5, C1-4, then C1-3.
3. Record page batch: A1-1 across the eight pages, then A2-01 and A2-06 in the same panel.
4. A2-02 (Excel import), alone: small, and it removes a refusal message users hit.
5. Assist batch: B-1 for Accounting and Warehouse first, then B-3.
6. Decide two things, then they are small: the digest default for approvals (A2-03) and whether BOSS offers an ad hoc
   stock hold (C1-1).
7. The S and medium table, by app, when that app is next touched.

If tested patches would help, the best candidates are C2-1, D-2, A1-2 and D-9 with A2-04: each is a handful of lines
in mr-boss or seed data, and each can be checked with the existing specs. I made none, since this review is read-only.

## Not checked

- Nothing was run, so "built" was not verified by execution. Specs are cited where they exist; C1-15 has none.
- Each part's section 7 lists what it did not read. The main ones: mr-pass screens against framework widgets (A1),
  Rust crates beyond what services reach (A2), agent evals (B), payroll and tax (C1), forum and wiki member services
  (C2), Monitoring's non-business panels (D).
- The plan correlation searched plan files by service name, element name and keywords; a plan that describes a join
  in other words could be missed, which would turn an "unplanned" into "partly".
- Value ratings are judgments from reading screens and plans, not from users.
- mr-home and mr-three were read as plans only.

## Files

- `Easy-Wins-Review.md`: this report.
- `parts/`: the six code parts, the plans index and the common brief.
- `scan/scan.py`, `scan/usage-scan.md`, `scan/usage-scan.json`: the usage scan and its output. Rerun with
  `python3 -I scan/scan.py OUTDIR MR_MOQUI MR_MANTLE MR_BOSS MR_MARBLE MR_PASS` (the five repository roots).
- `scan/part-scripts/`: the small scripts the parts used, by part; each takes the folder holding the clones as its
  first argument (their default is the path used in this run). `scan/README.md` says how to rerun them.
- `easy-wins-review.zip`: everything above.
