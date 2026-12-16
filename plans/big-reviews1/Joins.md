# 5. Easy wins, re-checked against the code of 2026-12-16

Read at mr-moqui 7d210c1a9, mr-mantle 7fb38761, mr-boss de6f9674, mr-marble 06a33f02, mr-pass 6f8b905 (the review read
Dec 14-15 commits). Paths: `boss/` is runtime/components/addon/mr-boss, `mantle/` is .../mr-mantle, `marble/` .../mr-marble,
`base/` is runtime/components/base. Read only: nothing was run.

Verdict words are the brief's. STANDS here means: the capability is there, its parameters are what the join needs, the app
still lacks it. **Class** is GO AHEAD or WAITS under Security-Review2 decision 8 (my reading); "Para" is what the paragraph at
plans/Security-Review2.md:376-381 says today.

Overall: the data model work broke none of the joins. All 17 in-depth items still have a gap; what changed is the work or the
risk of six of them (C1-2, D-1, D-2, D-9, A1-2, B-3). One "plans already say" row is mostly wrong (invitations).

## C2-1 Commons Search opens the record page

**STANDS. S. GO AHEAD. Para: WAITS (wrong, see below).**

- boss/screen/Commons/Search.xml:141 links `${result.url}` as it comes. The `boss` link set is still the raw editor for ten
  document types: mantle/data/15-seed-initial/Documents.xml:93, 136, 209, 232, 258, 290, 320, 344, 368 and
  InventoryAndWorkDocuments.xml:178 (Task, Event and Request already point at BOSS).
- The palette's version is still there: boss/service/ironstone/commons/PaletteServices.xml:28 (`get#RecordLink`), used at
  :480-505. Its parameters (docType, id, partyTypeEnumId) fit the search results unchanged.
- User sees: a click on a customer, order or invoice in Search opens Tools' raw entity editor, or a refusal for most users.
- Fix: move the palette's per-result block (:490-505) into one shared function or service (`get#SearchResultLink`) and call it
  from both. Copy all of its rules, not only the link call: the key is `result.key`'s first field; a Warehouse kind or a task
  with no link of its own gets none; a task is shown only if `HiddenItems.mayName` says so (Search has no such check today,
  though Mantle's `SearchScope.hitHidden` already drops the Smithy and protected ones).
- **Do not keep `result.url` as the fallback**, as the part file advises: for a type with no BOSS page the fallback is the raw
  editor again. With no link, show the title as text (Search.xml:142 already does that). Better still, take the ten
  `linkSet="boss"` rows out of Mantle's seed, after checking nobody else reads them (mr-marble has its own `marble` set).
- Cost: one to several reads per row, 20 rows a page. The palette does 5. Acceptable; measure it.
- Spec: none names Commons/Search. Palette.spec.js (boss/test/Commons) covers `get#RecordLink`. Add one case to it.
- Which way it counts: the paragraph lists "the raw entity editor behind Commons search" as surface the win adds. The win
  **removes** those links and reaches only pages the palette already links for the same user. It should go first.

## C1-2 Apply a payment to the oldest open invoices

**STANDS. S to M. GO AHEAD. Para: WAITS (too strict).**

- mantle/service/mantle/account/PaymentServices.xml:3402 `preview#PaymentAutoApplication`, :1401 `autoApply#Payment`;
  PaymentSettlement.js `previewAuto`, `autoApply` (:762). Right to run seeded at boss/data/BossAccountingSetupData.xml:157.
  No BOSS caller (grep `AutoApplication` and `autoApply#Payment` over screen, service, template: none). Spec:
  mantle/test/account/AccountingSettlement.spec.js:316-350.
- Parameters after the book change are fine: organizationPartyId, paymentId, effectiveDate, sourceVersion; `paymentScope` finds
  the organization's movement itself. **Trap:** `sourceVersion` is the settlement open-item version
  (`find#OpenItems(...).sourceVersions[key]`, as the spec reads it), not `financePayment.sourceVersion` of the payment page.
  Passing the latter gives STALE_PREVIEW every time.
- Fix, smaller than the part file's: `get#SettlementPreview` and `apply#Settlement` already accept a `PrkAutoApply` review
  (PaymentServices.xml:3250; PaymentSettlement.js `apply`). So add `ironstone.accounting.PaymentScreenServices.preview#PaymentAutoApply`
  (reads find#OpenItems for the one payment, calls the preview) and a transition on
  boss/screen/Accounting/Payments/PaymentDetail/Applications.xml that goes to the existing Receivables/SettlementReview with the
  previewId. No new review kind in Payments.js:541-715 is needed. Check that SettlementReview copes with no draftId
  (Settlements.js `checkReviewCurrent` already lets that pass).
- The neighbour button is shown on `financePayment.canSettle`, which is receivable only (Payments.js:436). Start with
  receivables; the Mantle service also serves payables.
- Spec to extend: boss/test/Accounting/AccountingPayments.spec.js or AccountingSettlement.spec.js.
- Why GO AHEAD: the same users can already make the same applications in the workbench, the service is already granted to them,
  and it keeps a preview and a fingerprint.

## D-1 Invoice dataset, revenue panel, overdue alert

**PARTLY (the gap stands; "one dataset file" is wrong). M, not S. WAITS as proposed. Para: not named (should be).**

- Documents still indexed: mantle/data/15-seed-initial/SalesDocumentsAndReports.xml:223 and :257, feed at :330-331, ADMIN only at
  :340-341. No dataset in mantle/report or boss/report. The row field works: `fromPartyId` with
  `get#OrganizationRowFilter` (a sales invoice's seller book is its fromPartyId; the new InvoiceOrganization row is not needed).
- What the review missed:
  1. **Payroll.** `Invoice.payrollOrigin` marks rows that only a PAYROLL_VIEW holder may read ("the mark every finance read
     filters on", mantle/entity/account/InvoiceExtensions.xml). Search honours it (SearchScope `financeHidden`). The document does
     not carry the field (grep `payrollOrigin` in 15-seed-initial: none), so a dataset would show a pay run's receivable from a
     person to every reader. The document needs the field and the dataset a fixed exclusion.
  2. **Readers.** Invoices in search need a finance or billing right. The existing pattern grants a business dataset to every
     Insights group, and a dataset of class operations is also answered to MCP clients by `insights_operations_query`
     (boss/data/BossSetupData13SettingsAndOperations.xml:126). That is a new reader group and a new agent path.
  3. `MantleSalesInvoiceItem` carries cost and margin; leave it out, or grant it like BOSS_INS_COST_DATASETS.
  4. Rows needed besides the JSON: BusinessDataset, DatasetClass, ReadinessProvider, RefreshOperation, grants, document groups
     (pattern in BossSetupData09DatasetAccess.xml:33-60, 261-312 and BossSetupData13:84).
  5. Draft, cancelled and credit invoices must be filtered (SalesReportServices.xml:262 has the status list), and money split by
     currency.
- Fix: one document change (payrollOrigin, reindex), dataset `mantle-sales-invoices` (timeField invoiceDate) and
  `mantle-sales-invoices-due` (dueDate) for the alert, a finance class, granted to accounting read groups only.
- Owner decision: who reads it. With accounting readers only and no MCP path, it adds nothing new and could go ahead.

## D-2 / A1-5 The four shipped dashboards on their apps' pages

**STANDS. S, with a check per app. GO AHEAD. Para: not named (right).**

- The four definitions are named by no screen or template (grep over boss/screen and boss/template: none). Pattern:
  boss/screen/Sales/Home.xml:224.
- "One element on each of four homes" is not enough. A viewer who may read the definition but not the dataset gets a panel
  saying "Not available: viewer may not read dataset" (docs/tools/Monitoring.md:530-534), and the grants are narrower than the
  apps:

| App | Who reads the datasets | Consequence |
|---|---|---|
| Maintenance | supervisors and administrators (BossSetupMaintenanceData.xml:404-412) | technicians and viewers of Reports/Overview see refusals |
| People | only holders of the separate bundle BOSS_PEOPLE_INSIGHTS (BossSetupPeopleReportData.xml:133-141) | most HR users see refusals |
| Marketing | analyst, reader, administrator (BossSetupMarketingData.xml:447-452) | fits its Reports page; best first |
| Commerce | manager, administrator for three panels; the `orders` panel reads `mantle-sales-orders`, granted to Insights groups only, and it also waits for a steward's Admit | one panel of four refused |

- Fix: on each app's Reports landing page (not the Home), compute `canEmbed` from `list#Datasets` and leave the embed out
  otherwise, as Monitoring.md says. For Commerce name the three panels it may read, or decide to grant its managers the orders
  dataset (that is new reach: leave it).
- Specs: MaintenanceReports, PeopleInsights, MarketingReports, CommerceReports already check the definitions; add the embed to the
  render they already do.

## A2-02 Excel and OpenDocument in the import wizard

**STANDS. S to M. GO AHEAD. Para: not named (right).**

- base/framework/service/org/moqui/resource/SpreadsheetServices.xml:22 `read#Spreadsheet` (contentBytes, sheetIndex, headerRow,
  maxRows). Callers: two specs only. Refusal still at base/framework/service/org/moqui/admin/DataTransferBatch.js:241
  (`FILE_NOT_TEXT`); field title at boss/screen/Shared/DataImport.xml:172.
- The reader is already bounded (64 MiB expanded, 10M cells: crates/moqui-core/src/service/spreadsheet.rs:52, 476) and already
  reads uploaded files for Files previews, so this is no new parser exposure.
- Fix: in `stage`, when the bytes are not UTF-8 text and are a workbook, call the reader with `headerRow:false` and
  `maxRows: bounds.maxRows + 1`, turn each cell to text, and write the rows through `lib.writeDelimited` to a CSV string that then
  follows the existing path. That keeps `parseDelimited`'s checks (distinct headers, column and cell limits) and the fileHash,
  instead of a second code path. Do not use `headerRow:true`: its row map silently drops repeated and blank headers.
- The real work is the cell to text step: dates arrive as Timestamps in the user's zone (write ISO days when the time is
  midnight), whole numbers as Long, and a code typed as a number in Excel has already lost its leading zeros (say so in the
  preview). Say which sheet was read when there are several.
- Mantle's PayrollExchange.js:185 and Attendance.js:1221 call `parseDelimited` on their own and will still refuse Excel.
- Spec: none tests the workbook branch; add one beside boss/test/Admin/AdminExports.spec.js or in the framework's suite.

## A1-2 Palette actions for every app

**STANDS, but fix it once in the shell, not 42 times. S. GO AHEAD. Para: not named (right).**

- Recount: 42 `quick-create` in 12 app roots besides Projects and Admin; `palette-action` only in Projects.xml:52-58 (5) and
  Admin.xml:77 (1). Commerce and Insights declare neither, so "the other 14 roots declare 42" overstates by two.
- `paletteActions()` (base/webroot/screen/webroot/js/WebrootVue.qvt.js:13181) reads palette-action only; `quickCreateItems()`
  (:13078) already has the same items with their record and permission rules.
- Why not a line per action: `quick-create` has `condition-service` and `requires-record`, `palette-action` has neither, so a
  copied line would offer what the + menu hides (Clock in to someone who does not clock). And a palette action opens its screen
  as a page, while most of these are dialog screens.
- Fix: in `paletteActions()` append `quickCreateItems`, title "Create: <label>", with `run: () => this.openQuickCreate(item)`,
  skipping a URL a palette-action already has (Projects and Admin declare both). Keep `palette-action` lines for the few
  non-create actions worth it. The terminal palette (crates/moqui-tui) and the agent's app list
  (crates/moqui-llm/src/tools/apps.rs:182) read `paletteActions` from the shell data and need the same addition if wanted there.
- Spec: base/webroot/test/client/pages/WebrootPalette.page.js.

## A1-1 Conversation and Files on record pages

**STANDS. S each, M for all. GO AHEAD, with two pages to check first. Para: not named (right).**

- Today (grep `<chatter`, `<record-files`): PurchasingOrderDetail.xml 0/0, CommerceOrderDetail.xml 0/0, PicklistDetail.xml 0/0,
  SubcontractDetail.xml 0/0, ApplicantDetail.xml 0/1, the four `*Customer360.xml` templates 0/0.
  Accounting/Payables/BillDetail.xml mounts the invoice's Files and History but not Conversation; PaymentDetail/ has Files and no
  Conversation.
- All needed record types are known to Chatter: ChatterServices.xml `types` map has Order, Invoice, Payment, Shipment; party as
  Supplier360 does. Visibility for invoice and payment goes through Mantle's own finance reads
  (mantle CommunicationServices.xml:2742-2747), so the panel shows nothing a reader could not open.
- Fix: purchase order: copy the container-row at boss/template/SalesOrderDetail.xml:917-929 above the History box. Bill: one
  `subscreens-item` for InvoiceDetail/Conversation.xml. Payment: a new Conversation.xml on the model of InvoiceDetail's.
  Customer360: one tab for Sales, Customer Service and Marketing on the model of Shared/Supplier360/Conversation.xml.
- Two cautions:
  - **Intercompany bills.** An invoice between two of our organizations is now one record with two books. The timeline filters by
    audience (customer or all) and I found no organization filter in it, so the seller's internal notes would likely show on
    the buyer's BillDetail. Likely, not traced to the end. Settle before adding it to BillDetail, or use purchase orders,
    payments and Customer360 first. The same holds for an order between two organizations.
  - Applicants: check People's privacy rule (design-drawers-commons.md:2120) first. Leave it out of the first batch.

## B-2 / A1-8 Assist chips

**STANDS. S per app. GO AHEAD. Para: not named (right).**

- Recount of `<assist-prompt`: Accounting, Comms, CustomerService, Manufacturing, Products, Projects, Purchasing, Warehouse 0;
  Sales 6, People 5, Commerce 5, Admin, Insights, Maintenance, Marketing 3, Commons 1. Customer Service gets two from its skills.
- Chips are text put to an agent that acts as the user; nothing new is reachable. Follow Sales.xml:156-171. Skip Comms (its pages
  hold other people's text). "Log as note" needs a screen per app like Sales/LogNote.xml (about 60 lines); rather than copying it
  eight times, make one Shared/LogNote that takes the record and asks the app's own record check.
- Do it with B-1: each skill brings its own chip.

## B-1 Procedure skills for money and goods

**STANDS. S each, M for twelve. GO AHEAD. Para: not named (right).**

- boss/skill/ still holds 24 skills and aliases.json, none for Accounting, Purchasing, Warehouse, Manufacturing, Projects,
  Products. Help text exists: docs/screen/accounting (12), warehouse (12), purchasing (5), projects (4), manufacturing (2),
  products (1, import only).
- A skill names pages and steps; the tools, approvals and permissions stay as they are. It also becomes a prompt for MCP
  clients. That is instructions, not reach.
- Fix: one file each with `risk: confirm` and "never press it for the user", after sales-issue-quote.md; aliases; a case in
  test/skill-retrieval.json (`moqui test mr-boss --skills`). Check each help page against its screen first: the approval work
  of Dec 15 (mantle.approval) changed bill, payment run and purchase approval pages after the help was written.
- First: Period-Close, Bank-Reconciliation, Payment-Runs, Bill-Approval-Holds, Receiving, Picking.

## A2-03 Digest default on approval topics

**STANDS. S. GO AHEAD (owner's default). Para: not named.**

- `digestDefault="Y"` on 0 of 162 seeded topics today; `emailNotifications="Y"` on 2. The job and its rules are unchanged
  (base/framework/service/org/moqui/ui/NotificationServices.xml:333-376). It needs no email template on the topic, and skips a
  topic the user already gets by email at once.
- 31 topics have an approve service today. Not all are business approvals (BossDemoApproval is demo, ResourceBooking and
  WikiPageReview are light). BillApproval, BillHoldRelease, PaymentRunApproval and BudgetOverride have no approve service but are
  approvals: include them.
- Effect to state: one email a day with the titles of unread items, to people who did not ask for it, from a server with mail set
  up.

## A2-04 Email choice on 30 Mantle topics

**STANDS, with exclusions; useless for five of them without D-9. S. GO AHEAD. Para: not named.**

- Recount: 30 Mantle topics with no `emailTemplateId`, 67 in all. Core returns before sending without one
  (crates/moqui-core/src/notify/message.rs:959-966).
- Exclude **NewMail** (mantle/data/15-seed-initial/Notifications.xml:168): an email about each new mail, which would itself arrive
  as new mail. Exclude ProcessTimePeriodPay (legacy, never sent). 28 remain.
- BOSS's own five (CatalogImportResult, InsightsBusinessAlert, ProductPriceChanged, ProductPriceExpiring, BossDemoApproval): the
  first four can be added in the same pass.

## D-9 Topics under their app

**STANDS, and it is worse than reported. S. GO AHEAD. Para: not named.**

- Recount: 23, the review's 22 and WarrantyExceptionApproval (Customer Service, new on Dec 15). Without BossDemoApproval (demo) and
  AccountSignIn it is 21.
- The cost is not only a filter. These topics are private, and Settings › Notifications lists a private topic **only when an app
  root declares it** or the user already has a setting (boss/service/ironstone/commons/CommonsServices.xml:470-472). So an
  approver cannot turn on email or the digest for BillApproval, PaymentRunApproval, PurchaseOrderApproval and the rest at all.
  This makes D-9 the first of the three, and H rather than M.
- Safe: a setting row only chooses how the user's own messages come. Private topics reach a subscriber only through a registered
  audience (message.rs:527-546), and `store#TopicSetting` does not set `allNotifications`.
- Fix: one `<notification-topic>` line per topic in Accounting.xml (BillApproval, BillHoldRelease, BudgetOverride,
  PaymentRunApproval, PaymentValidation), Purchasing.xml (PurchaseAwardApproval, PurchaseSupplierApproval, PurchaseOrderApproval,
  PurchaseRequestApproval), Projects.xml (MilestoneApproval, MilestoneDecision), Marketing.xml (MarketingPageReview), Sales.xml
  (OrderHighPriority), People.xml (PeopleKioskBadgeDisabled, PeopleKioskRefusals, PeopleMyKioskBadgeDisabled,
  PeoplePayrollConfigApproval), Admin.xml (IdentityOperatorRequest), Products.xml (CatalogImportResult), Insights.xml
  (InsightsBusinessAlert), CustomerService.xml (WarrantyExceptionApproval).
- Add a static check to a spec: every topic a Mantle approval kind names (`topic=` on ApprovalKind) is declared by an app root. It
  would have caught the new one. Spec file: boss/test/Commons/Notifications.spec.js.

## C1-1 Hold, release or quarantine stock

**STANDS, and the review's decision is mostly already made in code. S. WAITS. Para: WAITS.**

- mantle/service/mantle/shipment/WarehouseTaskServices.xml:264 and :337. BOSS has no caller (grep `StockStatus`: none). Cards:
  boss/screen/Warehouse/Home.xml:223-226. Selection block to extend: Inventory/Assets.xml:122.
- The service already refuses any change from quarantine (HELD_STOCK: only an inspection's disposition releases it), requires a
  reason to hold or quarantine, checks STOCK_ADJUST and the user's facilities, and takes an operation key. So "must not release
  quarantine that an inspection owns" needs no new rule, and it is a guarded business action as design-warehouse.md:478 asks.
- What is left to decide: whether a BOSS stock adjuster may hold stock, which re-reserves orders. I recommend yes for
  BOSS_WAREHOUSE_ADJUST and _ADMIN, which already hold STOCK_ADJUST and can already adjust the quantity to nothing.
- Why WAITS: a new write for BOSS users. It is the mildest of the paragraph's list; the owner could release it now.
- Spec: mantle/test/shipment/StockStatus.spec.js covers the service; add to boss/test/Warehouse/WarehouseInventory.spec.js.

## A2-01 Previews in the Files panel

**STANDS. M (S for thumbnails and a PDF's first page). GO AHEAD. Para: not named (right).**

- FileServices.xml:2677 `get#Preview`. boss/screen/Shared/RecordFiles.xml has no preview or thumb transition; RecordFiles.qvue:298
  opens an image as the full file, a PDF in a tab, the rest downloads.
- The open question of the part file is answered: `get#DriveAccess` on a records drive admits a user below manage to the paths of
  records they may see, and an outside user (EXTERNAL_USER) to none (FileServices.xml:24-31, 49-56).
- Fix: do **not** pass driveId and path from the browser to get#Preview as Commons/Files.xml does. Take recordEntity, recordId and
  contentKey (or drivePath), check it as `get#RecordDriveFile` does (RecordFilesServices.xml:828: `check#RecordDrivePath`), then
  call get#Preview. A client contact (PROJECT_CLIENT) gets `drivePath: null` on purpose: no preview for them.
- Load only image thumbnails with the list; draw PDFs, sheets and media when the user opens one. Many of these files come from
  outsiders (support cases, supplier bills), and drawing every PDF on page open would run the PDF engine on them unasked.
- Share the preview block with Commons/Files.qvue as one component rather than copying it.
- Specs: boss/test/Shared/RecordFiles.spec.js, boss/test/proofs/V5FileHandling.spec.js.

## C2-2 Projected calendars in Commons Calendar

**STANDS. M. GO AHEAD. Para: not named (right).**

- Six CalendarProjection rows: mantle/data/15-seed-initial/People.xml:206, 277, 343; 10-seed/Maintenance.xml:132, 135;
  10-seed/MarketingAndCommerce.xml:279. Reader: CalendarDavServices.xml:178 `get#ProjectionObjects(collectionId, checkOnly, start,
  end)`. The key is `calendarProjectionId` now; `get#ProjectionObjects` hides that behind `projected-<id>`. BOSS names none of it
  (only a comment, boss/screen/Marketing/Calendar.xml:24).
- Two gaps the review did not see: the owner's event maps hold **no link** (uid, summary, times only, CalendarDavServices.xml:162),
  so "with a link to the owner's screen" needs either an optional `url` in the contract or a uid parser per owner. And times come
  as epoch millis and must be put in the grid's wall-clock form.
- Fix: `get#CalendarSetup` (boss/service/ironstone/commons/CalendarServices.xml:201) adds the admitted projections (`checkOnly`) as a
  fourth rail group; `get#CalendarEvents` (:285) adds one `attempt` per projection shown. Default off except My shifts, My
  interviews and My work orders.
- Same data the same user already gets on a phone over CalDAV. Spec: boss/test/Commons/Calendar.spec.js.

## C1-3 Bank fee or receipt from an unmatched bank line

**STANDS. M. WAITS. Para: WAITS (right).**

- mantle/service/mantle/account/ReconciliationServices.xml:350 `create#TransPayment` implements create#Payment, so it takes
  organizationPartyId, direction, overrideGlAccountId (what a bank fee needs) and operationKey. Marble's form:
  SimpleScreens/Party/PaymentMethod/PaymentMethodTrans/CreatePayment.xml. Not in BOSS's service grants
  (BossAccountingSetupData.xml:168-170 lists the others). BOSS's unmatched list has only applyRules
  (Banking/UnmatchedTransactions.xml:34).
- Its one access check is bank reconciliation. It then makes a payment of any type, status and party, so a user who may
  reconcile could record a delivered payment and its posting. Nothing in create#Payment's own actions checks more (entity rules
  not traced). BOSS should wrap it: kinds fee, interest and receipt only, amount and date from the line and not editable, an
  account list, a review step, and the payment-edit right for a receipt from a customer.
- Specs: mantle/test/ext/BankFileServices.spec.js:143 covers the service; add to boss/test/Accounting/AccountingBanking.spec.js.

## B-3 Read the bill

**STANDS, and it is easier than the review says. S to M. WAITS. Para: WAITS (right).**

- `import#Bill` moved to mantle/service/mantle/account/InvoiceServices.xml:4714; its header parameters are as the review lists.
  Three forms call it, not two: boss/screen/Accounting/Payables/Bills.xml:40, Purchasing/Bills/BillList.xml:45 and
  template/PurchasingOrderBills.xml:44.
- **Changed since:** `run#Extract` now reads an image or a PDF itself (base/.../agent/AiTaskServices.xml:85-107: `file`, or driveId
  and path, `pages`, 20 MB), committed Dec 15. "Scanned images need OCR, not built" no longer holds, and the text extraction step
  of the receipt reader need not be copied. The expense reader (Expense.js:500-560) still goes by text only and would gain from
  the same change.
- Fix: `mantle.account.InvoiceServices.read#Bill(contentFile)` with a fixed fieldMap (reference number, date, amount, currency),
  validated as `readReceipt` does, saving nothing; a "Read the bill" button on the upload dialog that fills the form.
- WAITS is right: an outsider's document goes to a model, and to whatever provider is set up.

# Medium tables (lighter check)

"Holds" means a grep of today's code shows the service or element, and no BOSS caller.

| Id | Verdict | Class | Para | Note |
|---|---|---|---|---|
| A1-3 recents, pins on homes | STANDS | GO | - | 0 uses in boss |
| A1-4 status-bar in headers | STANDS | GO | - | 131 files with the slot, 11 with a status-bar |
| A1-6 saved finds, export | STANDS | GO, exports case by case | - | 245 find lists, 38 saved finds, 100 csv; 0 of Purchasing's. An export of a list the user reads is no new reach; leave HR and payroll lists out |
| A1-7 timer and clock chip | STANDS | GO | - | 0 shell-indicator in boss |
| A1-10 code on the pick sheet | STANDS | GO | - | PickSheet.xml:94; Pick.xml:101 asks for the scan |
| A1-15 entity and service names in the palette | STANDS | GO | - | for users who already open Tools; keep it out of production exposure by the same rule as Tools |
| A2-06 download all as zip | STANDS | GO | - | through the record check, not the raw drive path; same files as A2-01 |
| B-4 skills naming non-tools | STANDS | split | WAITS | strike the sentences now (approve-placed-order.md:12, 20; contact-info.md:13). Exposing the services WAITS, and store#PartyContactInfo must not be exposed before G:B2-5 is fixed |
| B-5 read tools | STANDS | WAITS | not named | new MCP reach, and against a plan rule. I would drop it |
| B-6 reply and note actions in Customer Service | STANDS | GO | - | needs the case's own note write |
| B-7 log a call with its transcript | STANDS | WAITS | not named | `callSessionId` is declared (ContextServices.xml:282) and never read (SalesComms.js:371). Passing the number and deal is GO; filing a transcript or its model summary on a record is new reach |
| B-9 draft product copy | STANDS | WAITS | WAITS | mild: the text is our own product record. Reasonable to release early |
| B-10 chart panel in MCP | STANDS | GO | - | same answer, another drawing |
| B-11 knowledge search by meaning | STANDS | GO | - | keep get#WikiViewScope on the hits (WikiServices.xml:3667) |
| B-12 / A2-07 find by meaning | STANDS | GO | - | MoquiFind.js loaded by no page |
| C1-4 close a fiscal year | STANDS | GO | WAITS | a loop over close#Period, which the same user may already run, with the same permission and reason. Too strict |
| C1-5 due schedule and discount | STANDS | GO | WAITS | read only, right already seeded (BossAccountingSetupData.xml:149), takes the book. Too strict |
| C1-6 un-ship | STANDS | WAITS | WAITS | no BOSS group holds SHIPMENT_UNSHIP: a new permission. It leaves the invoice, label and email as they were, so the dialog must say so |
| C1-7 EDI without acknowledgment | STANDS | GO, with a check | WAITS | read only, but the service checks no access of its own (EdiServices.xml:264; X12.js `overdue`). The BOSS screen must limit it to its own connection |
| C1-8 location capacity | STANDS | GO | - | PutawayServices.xml:130, checks the facility |
| C1-9 address check on the sales order | PARTLY | WAITS | not named | see NEW-1: the service changes the order's address with no check. Needs a guard as WarehouseShipParts.xml:22-36 has |
| C2-3 what syncs | STANDS | GO | - | one read |
| C2-4 snooze | STANDS | GO | - | EventServices.xml:2715, own reminders only |
| C2-5 case tags | STANDS | GO | - | saves by recordTagDefinitionId or tagCode now. The service has no retire: "add, rename, retire" needs one |
| C2-7 qualification in staffing | STANDS | GO, limited | - | check#Qualifications refuses a caller with no People reach, so most project managers would get a refusal: handle it, or the badge is empty for them |
| C2-8 restore a contact mechanism | STANDS | GO | - | takes partyContactMechId now and opens a new period. Marble's button still works by contactMechId |
| D-4 drill links | STANDS | GO | - | Drill.js:20-26; five `sources: []` in Records.js |
| D-5 expiring stock | STANDS | GO | not named | over a document the same groups already read |
| D-7 inventory work documents | PARTLY | WAITS | not named | three remain (InventoryAndWorkDocuments.xml:55, 88, 114); the production estimate document is no longer in Mantle's data. New datasets for Insights and MCP |
| D-10 / A1-14 call context | STANDS | GO, after a look | - | caller id can be faked; the app's own reader sees only what they may read |

| Id | Verdict | Class | Para | Note |
|---|---|---|---|---|
| A1-9 Today rows for four apps | STANDS | GO | - | Commerce, Products, Admin, Insights have no today-source |
| A1-11 Peek | STANDS | GO | - | one list (WorkItems/List.xml:340) |
| A2-05 sized product images | STANDS | split | not named | staff side GO. On the public shop use fixed sizes only: a free `width` lets anyone make the server draw and keep images |
| B-8 case type by a model | STANDS | WAITS | WAITS | right: outsiders' mail to a model |
| B-13 help pages to the agent | STANDS | GO | - | our own text |
| B-15 a seeded trigger | STANDS | WAITS | not named | an agent that acts with no one asking |
| C1-10 bank files | STANDS | WAITS | WAITS | right, and more so: produce#PaymentMethodFileSystemMessage and cancel#PaymentMethodFile show no permission check at their start (PaymentMethodServices.xml:775, 829). Cancel puts payments back. Guard them in Mantle first |
| C1-11 daily rate fetch | STANDS | WAITS | not named | a job with finance administration and outbound calls |
| C2-6 outside links with Revoke | STANDS | **GO, early** | WAITS | backwards: see below |
| D-11 texts for notices | STANDS | WAITS | not named | new outbound channel, consent rules |
| D-12 map of facilities | STANDS | GO | - | two layers seeded, no map asks |
| D-13 city from postal code | STANDS | GO | - | public reference data, any signed-in user |

# "Plans that already say the pieces exist": confirmed rows

| Row | Today |
|---|---|
| Invite a contact to Billing or Supplier from BOSS | **WRONG for Supplier, STANDS for Billing.** The review says only the demo calls `invite#Contact`. Supplier invitations are in boss/template/PurchasingSupplierPortal.xml:25-35 (`app:'supplier'`), support in service/ironstone/customerservice/SupportApp.js:70, sales in template/SalesInvite.xml; they date from November. Only Billing has no screen. impl-accounting.md:1037 is stale. A Billing invitation WAITS: it gives an outside account access |
| `EmailServer.storeAllowPlain` in BOSS mail settings | STANDS: no screen names it. It loosens transport security, so if added it belongs to an administrator with a warning. WAITS |
| Plant display has nothing to open | STANDS (boss/data/demo/42Users.xml:382). Needs WallDisplay: M. WAITS |
| get#StatementPrintInfo | Still has no access check (mantle FinancialAccountServices.xml:17). Security finding, not a win |

I only read the plan text for the rows marked "row confirmed", except: a product's storage type is in the product's editable
field list (boss/service/ironstone/products/Catalog.js:63) and no Products screen shows it, so that row stands.

# The paragraph under "Check first"

Listed as WAITS and should go ahead:

- **EW:C2-1**: removes links to the raw editor. Do it first.
- **EW:C2-6**: the links exist today, are made on agent replies, and last 60 days; C2-6 is the screen that lists and ends them.
  Waiting keeps the exposure. `find#` and `revoke#AccessCapability` check the issuing right
  (mantle/service/mantle/party/ExternalAccess.js:552). It is the remedy the paragraph itself names as missing.
- **EW:C1-2, C1-4, C1-5**: the same user can already do or read this by another button, with the same right.
- **EW:C1-7**: read only; go ahead with an access check in the screen's service.

Listed and right to wait: C1-1 (mild), C1-3, C1-6, C1-10, C1-12, C2-11 (hands staff a copyable bearer link), B-3, B-8, B-9, and
B-4's exposures.

Missing and should wait: D-1 and D-7 (new datasets, also answered over MCP), B-5 (agent tools), B-7's transcript half, B-15
(unattended agent), C1-9 (NEW-1), C1-11 (job with finance rights), D-11 (outbound texts), A2-05's public half, Billing
invitations, `storeAllowPlain`.

Decision 8 is the owner's and names C1-1 to C1-7 and C2-6, so the moves need the owner's word and an edit of lines 376-381.

# Batches that share files

1. **Links and search** (GO): C2-1 alone. Commons/Search.xml, PaletteServices.xml, Mantle Documents.xml.
2. **Notifications** (GO): D-9, then A2-04, then A2-03; C2-4 touches Panel/Notifications.xml. Mantle seed and the app roots.
3. **App roots** boss/screen/<App>.xml (GO): D-9's lines, B-2, B-6, A1-7, A1-9, D-10. One commit per app root, or they collide.
   A1-2 is in the framework shell and does not collide.
4. **Home and Reports pages** (GO): D-2, A1-3, with the redundancy review's C2-12.
5. **Files panel** RecordFiles.xml and .qvue (GO): A2-01 and A2-06.
6. **Record pages** (GO): A1-1 and A1-4 (PurchasingOrderDetail.xml, PaymentDetail.xml and others), with the status chip sweep of
   redundancy C2-1.
7. **Accounting** (GO): C1-2 (PaymentDetail/Applications), C1-5 (InvoiceDetail and BillDetail Overview), C1-4 (PeriodCloseDetail).
   Then, after the review: C1-3 and C1-10 (Banking), B-3 (the three bill upload forms).
8. **Import wizard** (GO): A2-02 alone.
9. **Commons calendar and sync** (GO): C2-2 and C2-3, both over the projections.
10. **Assist content** (GO): B-1 with B-2, B-4's text.
11. **Contact record** ContactRecord.xml (GO): C2-8 and D-13.
12. **Case page and Customer Service settings**: C2-5, B-6, C2-6 (GO); C2-11 (WAITS) on the same header.
13. **Warehouse**: A1-10, C1-8 (GO); C1-1, C1-6 (WAITS).
14. **Datasets** BossSetupData09 and 13: D-4, D-5 (GO); D-1, D-7 (WAITS).

# NEW

- **NEW-1 (Medium, guess).** `mantle.shipment.CarrierServices.validate#PostalAddress` (CarrierServices.xml:200-292) takes orderId
  and shipmentId and re-points the order parts' and route segments' addresses to the gateway's corrected address, with no check
  that the caller may change that order or shipment. Marble calls it straight from five screens (OrderDetail.xml:177,
  ShipmentDetail.xml:93, EditParty.xml:160, EditCustomer.xml:95, EditSupplier.xml:79). Same shape as G:B2-5. It acts only when the
  gateway answers a different address and only on parts that used the old one, so the reach is small. Add it to the same
  security review row.
- **NEW-2.** Private notification topics not declared by an app root cannot be set by the user at all (D-9 above).
- **NEW-3.** The indexed sales invoice documents carry no `payrollOrigin`. Today only administrators may read them as documents; any
  wider grant would pass AC-23's rule (D-1 above).
- **NEW-4 (likely, not traced).** Chatter on an intercompany invoice or order may show one organization's internal notes to the
  other's staff (A1-1 above).
- The expense receipt reader can now read photos through `run#Extract`'s `file` and does not.

# Not checked

- Nothing was run: no render, spec, search or model call. Performance of C2-1 is a guess.
- In the medium tables I confirmed that the service exists and BOSS does not call it; I did not read each target screen, and
  the A1-4, A1-6 and A1-11 candidate lists were counted, not read.
- "Sent" for D-9 is a match of the topic name in service code, and I read the senders of nine.
- Whether entity or service rules add a permission to `create#Payment` (C1-3) or to the bank file services (C1-10) beyond what
  their own actions show.
- Plan rows marked "row confirmed" by the review, beyond the one named. The low value list, as asked.
