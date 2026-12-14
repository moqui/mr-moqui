# C1. UI layer: app logic in BOSS and Marble

Scope: `addon/mr-boss` (screen/, service/ironstone/, template/) and `addon/mr-marble` (screen/, template/) at mr-moqui
0295f52, read only. Judged against Practices-App-Dev §3-5. Paths below are relative to `runtime/components/`.

## 1. Summary

- **"Overdue" and aging are computed five ways.** Mantle's `run#Aging` / `Aging.pastDue` (due-schedule portions, the
  organization's zone, signed credit memos, payroll masked) feeds BOSS's Aging report, dunning and the credit check. Marble
  computes aging three more times in screens (ArAgingSummary, InvoiceAgingDetail, FindInvoice's aging card), and BOSS's
  Collections work list defines "overdue" a fourth way from a view. The results differ on the same day (C1-1, C1-2).
- **Access is computed from authorization rows in 13 BOSS copies** of one "screenAuthz/rootGrants" routine instead of
  `ec.artifactExecution.isPermittedOwn`, which BOSS Admin and Marble already use (C1-3). Projects decides "manager" and
  "sees money" from the group `BOSS_PROJECT_MANAGER` in 25 places while Mantle and Marble use `PROJECT_MANAGE` and
  `check#Money` (C1-4).
- **Copied helpers with drift**: the phone-to-party lookup (8 BOSS copies, 2 Mantle, matching differently, C1-5), the
  organization picker (C1-6), "open" status sets (C1-11) and the small script helpers (C1-10).
- **Same question, different rules**: "below minimum stock" (C1-7), sales summaries' currency and organization (C1-9).
- **What is fine**: most BOSS modules read and write through Mantle services and shape the answer; shared screens are
  mounted, not copied; Marble's upgraded screens (credit, trial balance, partner ledger, statements) call Mantle.

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk or behavior difference |
|---|---|---|---|---|---|---|
| C1-1 | duplicate, wrong layer | Aging computed in three Marble screens beside Mantle's `run#Aging`, which BOSS uses | mr-boss/screen/Accounting/Reports/Aging.xml:32-37; mr-marble/screen/SimpleScreens/Accounting/Reports/ArAgingSummary.xml:27-138; InvoiceAgingDetail.xml:27-34, 55-92; Accounting/Invoice/FindInvoice.xml:477-492; mr-mantle/service/mantle/ledger/Aging.js:36-41, 48-80, 100-176 | Marble's three screens call `run#Aging` (FindInvoice's card: its `totals`); drop `dateField`, or add an invoice-date basis to Mantle if wanted. BOSS Aging.xml leaves `asOfDate` empty for Mantle's default | L | Yes, they differ: due-day vs invoice-day default, bucket edges one day apart, no due schedule, user vs org zone, no credit-memo sign, no payroll masking, currencies summed, statuses (details) |
| C1-2 | wrong layer | BOSS Collections work list defines "overdue" itself: invoice `dueDate` before today, whole unpaid total, own 30/60/90 buckets; filters by bucket, collector, dispute and promise in JS after a 1,000-row limit | mr-boss/service/ironstone/accounting/Collections.js:7, 21-22, 36-56, 104-106, 126-130; mr-mantle/entity/account/InvoiceViews.xml:881-902; mr-mantle/service/mantle/account/Credit.js:42-50, 95-105; Collections.js:360-367 | A Mantle `find#CollectionWork` (CollectionServices) on `Aging.pastDue`, with the filters in Mantle; BOSS shapes rows | M | A customer whose installment is past due but whose invoice `dueDate` is later is missing from the work list but is dunned and fails the credit check; the list's overdue amount is the whole unpaid total |
| C1-3 | bypass, copy | "May the user open this app/area": 13 copies read `moqui.security.ArtifactAuthzCheckView` and re-evaluate ALWAYS/DENY/ALLOW and patterns in JS | mr-boss/service/ironstone/sales/Sales.js:64-95; customerservice/CustomerService.js:62, 89; maintenance/Maintenance.js:44, 65; commerce/Commerce.js:65, 92, 752; marketing/Marketing.js:71, 92; people/People.js:63, 84; purchasing/Purchasing.js:102, 126; insights/Insights.js:51, 76; admin/Admin.js:101, 157; manufacturing/Manufacturing.js:55; warehouse/Warehouse.js:93; products/SharedContext.js:47-60; commons/PaletteServices.xml:383; projects/TimeServices.xml:52 | `ec.artifactExecution.isPermittedOwn(location, 'AT_XML_SCREEN', 'view')` (docs/dev/JS-Core-API.md:502), as mr-boss/screen/Admin/Home.xml:29, Maintenance/Settings/Teams.xml:76 and mr-marble/template/basic/AreaAccess.js:12-14 do; one BOSS helper for the PROJECT_CLIENT and ADMIN rules | L | Copies differ by 2 lines each (Sales vs CS, Commerce, Purchasing, Insights, Admin). Check that `isPermittedOwn` also ignores a caller's disabled authz (impl-admin F35's reason for the copies; not checked) |
| C1-4 | bypass, duplicate | Projects manager and money rights from group membership: `isInGroup('BOSS_PROJECT_MANAGER') \|\| isInGroup('ADMIN')` in 14 files, 25 sites; "sees money" decided three ways | mr-boss/service/ironstone/projects/ProjectServices.xml:76, 897, 963, 1223, 1322; WorkItemServices.xml:284, 437, 563; ProjectRequestServices.xml:60, 117, 738, 815; PlanningServices.xml:612, 1314; ReportServices.xml:106; commons/TaskServices.xml:466, 507; screen/Projects/Projects/List.xml:141; WorkItems/List.xml:268; mr-mantle/service/mantle/work/ProjectBillingServices.xml `check#Money`; mr-mantle/service/mantle/work/WorkAccess.js:78-83; mr-marble/screen/SimpleScreens/Request/EditRequest.xml:74, 151 | `hasPermission('PROJECT_MANAGE')` (or Mantle `get#ProjectAccess.canManage`) for manager; `check#Money` for money; one Projects context value read by screens | M | ProjectServices.xml:76 shows money to the group, ReportServices.xml:106 to TIME_ENTRY_RATE without the PROJECT_CLIENT exclusion, Mantle to TIME_ENTRY_RATE minus clients. A group granted PROJECT_MANAGE elsewhere manages in Mantle and Marble but not in BOSS |
| C1-5 | copy, wrong layer | Caller-number to parties lookup (last seven digits in four spellings, then a whole-number check) copied 8 times in BOSS; Mantle has two of its own | mr-boss/service/ironstone/customerservice/Channels.js:353-377, 602-619; sales/SalesComms.js:262-287; maintenance/Stack.js:152-174; marketing/Marketing.js:1957-1980; commerce/Commerce.js:840-864; comms/ComposeServices.xml:540-553, 659; mr-mantle/service/mantle/party/MessageSms.js:72-92; party/ContactBookServices.xml:1462-1530 | One Mantle service (`mantle.party.ContactServices.find#PartiesByPhone`, from MessageSms `partiesWith` with the dialer normalize of ContactBookServices) used by every call-context provider | M | CS, Sales, Maintenance, Marketing keep any stored number with no country code (`!e164 \|\|`); Comms compose and Mantle normalize and require the whole number; Commerce does no whole-number check; ComposeServices:659 matches plain digits only; limits 60 vs 500. The ring bar can list different callers per app |
| C1-6 | copy | Organization drop-down built 9 ways | Sales.js:150, 436, 450; Marketing.js:214, 698, 765; Maintenance.js:122, 381, 644; People.js:142, 422 (identical copies); CustomerService.js:961-971; Commerce.js:506-516; Purchasing.js:774-784; Manufacturing.js:675-690 | One BOSS shared helper (`organizationOptions` + `withSelected`, searched in the query); each app passes its ids | M | CS, Commerce and Purchasing filter labels in JS after mapping all ids, by name only (not id), against §4 "search in the query"; Manufacturing reads every OrgInternal party |
| C1-7 | wrong layer | "Below minimum stock" decided three ways | mr-boss/service/ironstone/purchasing/Replenishment.js:165-187, 207, 212; warehouse/Inventory.js:615-652; mr-mantle/service/mantle/product/SupplyPlanning.js:326-351; product/AssetServices.xml:61 `get#ProductStockTotals` | One Mantle reading (a `get#ReorderState` beside ReorderRules, on `get#ProductStockTotals`) that both apps call | M | Purchasing: ATP of AstAvailable assets; Warehouse: on hand of every status (JS Number); planning: net of incoming supply. Purchasing filters `belowMinimum` in JS after `limit(ruleLimit)`, so pages miss rows |
| C1-8 | pass-through | `create#InvoiceCredit` renames Mantle `create#InvoiceCreditMemo` with `linkToOriginal:true` and authz off | mr-boss/service/ironstone/accounting/ReceivableServices.xml:235-260; mr-marble/screen/SimpleScreens/Accounting/Invoice/EditInvoice.xml:132-136 | Make Mantle check the finance permission on every path (or split the unlinked "Java path" into its own service), grant it to the finance groups, call it from the screen; delete the wrapper | S | The wrapper cannot pass `invoiceDate`, `itemTypeEnumId`, `overrideGlAccountId`, which Marble passes to the same Mantle service |
| C1-9 | different rules | Sales summaries over the same Mantle services with three currency and organization policies | mr-boss/screen/Sales/Reports/SalesSummary.xml:29-47; mr-marble/screen/SimpleScreens/Accounting/Reports/SalesSummary.xml:22-34; mr-boss/service/ironstone/commerce/Reporting.js:11-13, 163-164 | Mantle's `get#SalesOrderSummary`/`get#SalesInvoiceSummary` answer per currency (or refuse a mix); the one-organization default moves to Mantle | M | BOSS: one organization and currency, falls back to literal 'USD' (§4 Values); Marble: no organization or currency; Commerce: a row per currency. Whether Mantle sums across currencies when none is named: not checked |
| C1-10 | copy | Script helpers redefined per module, with drift; ProductsLib re-implements Mantle EntityLib | `blank` 39 files (34 one form, 5 others; warehouse/Policies.js:104 returns a string), `number` 15 (0 vs null), `quantityText` 21 (5 forms), `likeText` 18, `statusText` 20, `enumText` 19, `unique` 18, `L` 41; products/ProductsLib.js:6-37 vs mr-mantle/service/mantle/ledger/EntityLib.js:6-24 (imported by 95 BOSS files) | One BOSS library module (or per-app `*Lib.js` as Accounting/Products) on top of EntityLib; `likeText`, `statusText`, `enumText`, `quantityText` to the framework or EntityLib (see the tool-layer part) | M | `ms` differs (EntityLib handles Date). Warehouse sums quantities as JS Numbers (`number()`), not decimals |
| C1-11 | copy | "Open" status sets hard-coded per module, with different members | mr-boss/service/ironstone/customerservice/{Cases.js:15, Customers.js:14, Orders.js:20, Reporting.js:40, Configuration.js:108}; mr-mantle/service/mantle/request/{SupportCases.js:35, SupportPortal.js:36, Assignment.js:58}; order/SalesPortal.js:463; warehouse/Returns.js:17 vs purchasing/Returns.js:19-20, customerservice/Returns.js:20; customerservice/Orders.js:19 vs purchasing/Orders.js:21 | Named status groups in Mantle (one module per record kind, or a StatusItem grouping in seed data) read by apps | M | The customer portal's open cases leave out ReqOnHold, CS's include it; Warehouse's open returns include approved/shipped/received, CS's and Purchasing's do not |
| C1-12 | duplicate | Other Marble reports computed in the screen where Mantle has the service BOSS uses | mr-marble/screen/SimpleScreens/Accounting/Reports/InvoiceReconciliation.xml:26-30, 104-384 (10 finds); AssetValuation.xml:24-37; mantle LedgerReportServices `run#InvoiceReconciliation`, InventoryReportServices `run#InventoryValuation`; mr-boss/screen/Accounting/Reports/InvoiceReconciliation.xml | Port as MR-Upgrade §6.11 did TrialBalance and PartnerLedger (template/account/LedgerReports.js `run`) | M | AssetValuation values a past day at the current cost (Mantle restores the cost before later revaluations), no organization scope, server zone |
| C1-13 | duplicate | Warehouse computes receipt progress itself; Purchasing uses Mantle's | mr-boss/service/ironstone/warehouse/Receipts.js:84-104, 225-256; purchasing/Receipts.js:12, 140-161; mr-mantle/service/mantle/order/PurchaseReceipts.js:1-6, 64, 113, 143 | A per-shipment progress in PurchaseReceipts.js beside `lines` | S | Warehouse's "due" ignores held quantity and unit conversion (`factorOf`), in floats |
| C1-14 | copy | Shared screens' per-app read branches repeat the same shaping over one Mantle service | mr-boss/service/ironstone/manufacturing/Quality.js:255-275; warehouse/Inspections.js:145-161; purchasing/Receipts.js:581-596 | One shared read with the app's context (inspection context, edit capability) as data | S | Manufacturing reads each template again with `one()` per row (§4 Queries) |
| C1-15 | bypass | ADMIN-only actions checked with `isInGroup('ADMIN')` in screen transitions and services | mr-boss/screen/Projects/Code/RepositoryDetail/Settings.xml:109, 130, 140, 153, 165, 176; screen/Commons/Files.xml:417; Commons/Files/DriveSettings.xml:96; service/ironstone/projects/CodeServices.xml:337; commons/KnowledgeServices.xml:1615, 1775; {sales,products,marketing}/DemoServices.xml (4) | A permission per action (mirror admin, raw HTML, demo load) checked in the Mantle or framework service that does it | S | Practices §3: no `isInGroup` in a service; 67 `isInGroup('ADMIN')` sites in BOSS in all |

## 3. Details

**C1-1 Aging.** BOSS Aging.xml:35 calls `mantle.ledger.LedgerReportServices.run#Aging`, whose Aging.js ages each
portion of the invoice's due schedule (`openPortions`, 48-80, through PaymentTerms.schedules), counts days between
calendar days in the organization's zone (111-116), buckets `late <= 0` as Current and `ceil(late/periodDays)` after
(36-41), signs credit memos and names the counterparty through InvoiceBalances (176; statuses at InvoiceBalances.js:6-7),
masks payroll-origin invoices for non-payroll readers (164-169), refuses a future day and a user without AR/AP or report
read (104-109), and names more than 5,000 open invoices. Marble's ArAgingSummary.xml instead reads
`InvoiceOrgPaymentApplicationSummary` with `pageNoLimit`; it ages by `invoiceDate` unless the user picks due date (27);
takes the day's end in the session zone (31, its own comment says "FUTURE: [OrgTimeZoneMarker]"); buckets
`trunc(days/period)+1` (107-108), so an invoice due today is already in the first past-due bucket and each edge is one day
later than Mantle's; sums all currencies and organizations in one row per party (no currency or organization condition,
36-67); nets unapplied payments into `balanceDue` (121-138), which Mantle does not; and has no payroll masking or credit
memo sign. InvoiceAgingDetail.xml repeats the same bucket rule per row (88-92). FindInvoice.xml:477-492 is a third rule:
invoice-date index without `+1`, statuses including InvoiceInProcess and unapproved bills (InvoiceIncoming,
InvoiceReceived), excluding InvoicePmtRecvd and InvoiceWriteOff, and only over the rows of the page shown. So the three
Marble screens and BOSS show different totals for the same organization and day. BOSS Aging.xml:32 also sets `asOfDate`
to today in the user's zone; Mantle refuses a day after the organization's today (Aging.js:109), so a user east of the
organization gets AS_OF_FUTURE on the default run for part of each day. Leave the default to Mantle.

**C1-2 Collections work list.** Collections.js:36-56 reads `CollectionOverdueSummary` (InvoiceViews.xml:881-902: the
sum of `unpaidTotal` of invoices whose `dueDate` is before the organization's today) and buckets the oldest due day with
fixed 30/60/90 labels (21-22, 104-106). Mantle uses `Aging.pastDue` for dunning lines (account/Collections.js:360-367)
and the credit check's overdue (Credit.js:95-105), which counts only the past-due portions of the due schedule. The work
list, the reminder it leads to and the customer's credit status disagree for installment invoices. The list also filters
by collector, bucket, dispute and promise state in JavaScript after `limit(GROUP_LIMIT + 1)` (126-130) and pages in
memory, so a filtered page can be incomplete beyond 1,000 groups. Mantle's `get#CustomerCollections` already holds one
customer's side; a `find#CollectionWork` beside it would hold the list.

**C1-3 Screen authorization copies.** Sales.js:64-95 (identical in Maintenance, Marketing and People; two lines different
in six more) lists the user's groups' `ArtifactAuthzCheckView` rows for screens and decides ALWAYS over DENY over ALLOW
and regex patterns itself, then an area's grant under the root (`areaGrant`). Products' SharedContext.js:47-60,
Commerce.js:752 and the palette and Projects time services do the same for other apps' roots. The framework offers
`ec.artifactExecution.isPermittedOwn(name, type, action)`: "the same question of the user's own authorization records:
nothing is inherited from the frames on the stack" (JS-Core-API.md:502). BOSS Admin (Home.xml:29,
Operations/Monitoring.xml:26-27), Maintenance Teams (Settings/Teams.xml:76) and Marble (AreaAccess.js:12-14) use it. The
copies' header (People.js:7-8) gives the reason "read directly so an inherited or disabled authorization cannot widen
it"; confirm `isPermittedOwn` holds when authz is disabled by a caller, then replace the 13 copies with it (one BOSS
helper adds the PROJECT_CLIENT exclusion and the ADMIN shortcut).

**C1-4 Projects by group.** BOSS_PROJECT_MANAGER holds `PROJECT_MANAGE` (data/BossSetupData16ProjectsMantleAccess.xml:20)
and Mantle's work rules test that permission (WorkAccess.js:78-83). BOSS Projects instead tests the group in 25 places
(services and screens listed above), and three rules decide who sees project money: ProjectServices.xml:76 (the group or
ADMIN), ReportServices.xml:106 (ADMIN or TIME_ENTRY_RATE, without Mantle's PROJECT_CLIENT exclusion) and Mantle's
`check#Money` (ADMIN or TIME_ENTRY_RATE, never a client), which Profitability.xml uses. Marble's EditRequest.xml:74, 151
uses `PROJECT_MANAGE`. Commons contacts repeat `hasPermission('CONTACT_ADMIN') || isInGroup('BOSS_CONTACT_ADMIN') ||
isInGroup('ADMIN')` in 9 places (screen/Commons/Contacts/List.xml:161, Duplicates.xml:33, 62, Compare.xml:73,
Import/Options.xml:30, 58; service/ironstone/commons/ContactServices.xml:70, 1595; comms/ConsentServices.xml:45); the
permission alone, granted to the group in data, is the rule.

**C1-5 Phone lookup.** Seven BOSS functions carry the same 20 lines (Channels.js twice, SalesComms, Stack, Marketing,
Commerce, ComposeServices) and comment on each other ("as Customer Service's call context finds them", Stack.js:152).
The kept-party test differs: CS, Sales, Maintenance and Marketing keep every row with no country code; ComposeServices
:540-553 and Mantle (MessageSms.js:72-92, ContactBookServices.xml:1505-1530) normalize through
`org.moqui.call.CallHandlingServices.normalize#PhoneNumber` and keep only the exact E.164 number; Commerce (847-862)
keeps every last-seven match; ComposeServices:659 matches the digits typed. One Mantle service, with the dialer's
normalization, removes the drift.

**C1-6 Organization picker.** `organizationOptions` and `withSelected` are byte-identical in Sales, Marketing,
Maintenance and People. CS, Commerce and Purchasing build all options from the scope ids, then filter by label in
JavaScript and cut to `choiceLimit`. Manufacturing queries `PartyDetailAndRole` itself. A shared helper taking the ids
and searching id and name in the query serves all.

**C1-7 Below minimum.** Purchasing's reorder-rule list (Replenishment.js:165-187) sums `availableToPromiseTotal` of
`AstAvailable` assets per facility and product and calls the rule "Below minimum" when that is under `minimumStock`;
Warehouse's product replenishment tab (Inventory.js:615-652) compares on hand of every status from
`AssetQuantitySummary`; Mantle's supply planning (SupplyPlanning.js:326-351) treats the minimum as demand netted with
incoming supply. The same product can read "Below minimum" in Purchasing, "At or above minimum" in Warehouse, and need no
order in the plan. Mantle's `get#ProductStockTotals` already returns on hand, available, reserved, ATP and incoming.

**C1-9 Sales summaries.** The BOSS screen fixes one organization and one currency (fixes F77/F81) but falls back to
`'USD'` (SalesSummary.xml:35); Marble passes neither organization nor currency (22-31); Commerce Reporting splits per
currency itself (Reporting.js:11-13). The chart-shaping script is also copied between the BOSS and Marble screens (forked; 162 diff lines between
them). The currency rule belongs in the Mantle services that sum.

**C1-10 Helpers.** Practices §4 asks for one library module per area. Only Accounting (AccountingLib.js) and Products
(ProductsLib.js) have one; the other apps redefine the same one-liners at the top of each module. Variants differ:
`blank` returns a string in warehouse/Policies.js:104 and a boolean elsewhere; `number` returns 0 in 10 files and null in
3; `quantityText` has 5 forms. ProductsLib's `find`/`one`/`rows`/`map`/`ms` repeat EntityLib's, which 95 BOSS files
import; its `ms` parses differently. Cross-component helpers (likeText also in 32 Mantle files) are for the tool-layer
part.

**C1-11 Open statuses.** The open-case list is written in five CS modules and three Mantle modules; SalesPortal.js:463
leaves out ReqOnHold. "Open" for returns and orders differs between Warehouse, CS and Purchasing. This is not M9 (status
flows) but a missing shared definition of status groups.

**C1-12 Marble reports.** MR-Upgrade §6.11 ported Marble's trial balance and partner ledger to Mantle's services
(TrialBalance.xml:15-18, 46-52); InvoiceReconciliation.xml (ten entity-finds, three `calculate#AcctgTransTrialBalance`
calls) and AssetValuation.xml (AssetValuationSummary through a day, at current cost) were not, while BOSS uses
`run#InvoiceReconciliation` and `run#InventoryValuation` (Shared/InventoryValuation.xml, mounted by Accounting/Inventory.xml:26). The aging screens (C1-1) belong to
the same port.

## 4. Checked and not redundant

- **Shared screens with per-app branches** (Shared/StockAtDate.xml mounted at Warehouse/Reports.xml:22 and
  CustomerService/Availability.xml:26, both over Mantle `get#InventoryAtDate`): reuse; only the repeated shaping (C1-14)
  is a copy.
- **Per-app call-context and contact-card providers** (`get#CallContext` in CS, Sales, Commerce, Maintenance) implement
  `org.moqui.comms.ProviderInterfaces.call#Context` by design; only the phone lookup inside is copied (C1-5).
- **Purchasing receipts** use Mantle PurchaseReceipts.js; **Commerce reports** use Mantle SalesReportServices;
  **Projects Profitability** uses `get#ProjectProfitability` and `check#Money`; **CS stock at date** wraps
  `get#InventoryAtDate` for its facility scope.
- **Marble's upgraded screens** call Mantle: EditCustomer's credit (`get#CustomerCreditStatus`, `store#Policy`,
  `release#CreditHold`), EditInvoice's credit memo (`create#InvoiceCreditMemo` with `linkToOriginal`), TrialBalance,
  PartnerLedger, BalanceSheet, IncomeStatement, CashFlowStatement, FinancialRatios, RetainedEarnings, SalesSummary's data.
  Marble's AreaAccess.js uses `isPermittedOwn`.
- **Manufacturing downtime vs Maintenance outages**: two Mantle records, but `store#ProductionDowntime` records or links
  the equipment's `ResourceUnavailability` in the same transaction (ProductionServices.xml:1148-1156): linked, not copied.
- **The scan's 111 "script" wrappers** in Commons, Comms and Projects (e.g. PlanningServices.xml:394 start#Sprint,
  TimeServices.xml:457 start#Timer) do the app's access check, call Mantle and word a message; that is the app's part
  under §3. Whether Mantle repeats each access check: not checked one by one (Mantle `start#Sprint` does not check
  project access itself, so the BOSS check is the only one there).
- **AccountingLib's id~version tokens** are used only within Accounting (Accounting.js:777, 865; Settlements.js:252-259),
  not copied to other apps.
- **BOSS and Marble as two UIs** over Mantle: by design.

## 5. Covered by the data model review

- Operation keys from `ironstone.accounting.OperationKey` (AccountingLib.js:89-95): M6.
- Marble's RecordContent.js:74 owner check with `isInGroup('ADMIN')`: M1.
- Purchasing settings and CS configuration writers (purchasing/Settings.js, customerservice/Configuration.js): M4.
- Projects' milestone and allocation approvals (`ALLOCATION_APPROVE`, `MILESTONE_APPROVE` checks): M5.
- Case workflows as status flows: M9 (C1-11 is the separate question of shared "open" groups).
- Invoice books and the organization on the invoice (`InvoiceBalances.scope`'s `organizationPartyId`): D1.

## 6. Not checked

- BOSS: Insights (FlowMaps.js, Registry.js), Admin beyond its authz copy, Comms beyond the phone lookup, Commons beyond
  group checks, People payroll and time screens, Manufacturing beyond Quality and Downtime, screen-extend/, the 124
  screens with empty TUI twins.
- Marble: the 285 screens with entity-find outside Accounting reports, FindInvoice, EditInvoice, EditCustomer and
  SalesSummary (orders, shipments, manufacturing runs, assets); Marble SalesAnalysis vs Mantle SalesAnalysis.js.
- Whether `isPermittedOwn` ignores a caller's disabled authorization (C1-3), and whether Mantle's sales summaries add
  currencies when none is named (C1-9).
- Credit memos in Marble's aging: Mantle signs them; how they appear in Marble's view rows was not traced.
