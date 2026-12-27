# A1 — Screens and shell: easy wins

Read-only review at mr-moqui 06ad9f0, mr-mantle b6b6cef, mr-boss 18d6274, mr-marble 0e36c00, mr-pass 0ae3502.
Paths are relative to the repository named first in each cell. Scripts and their outputs: `/home/user/scripts/A1/`.

## 1. Summary

- The framework's screen and shell tools are nearly all in use somewhere in BOSS. The wins are uneven use: one app
  or one record page has a tool and its siblings, built to the same pattern, do not.
- The largest gaps are on record pages. The purchase order, the supplier bill and the payment have no conversation
  panel while the sales order and the customer invoice do (A1-1), and 120 of 131 record headers fill the status
  slot with a hand-made chip where the style guide puts the `status-bar` (A1-4).
- In the shell, the palette's Actions group has entries from two of sixteen apps (A1-2), no BOSS home shows recent
  records or pinned saved finds though Marble's does (A1-3), and BOSS declares no shell indicator (A1-7).
- On lists, 209 of 247 BOSS find lists have no saved finds and 146 no export (A1-6); four apps ship a dashboard
  that no screen of theirs embeds (A1-5).
- Fifteen wins: nine planned or partly planned in mr-boss/plan, six unplanned. None needs framework work.
- Several items the scope lists as widgets (`contact-card`, `call-target`, `chat-target`, `call-context`,
  `record-link`, `record-lookup`, `create-from`) are provider hooks that Comms calls, not elements a screen places
  beside a phone number; section 6 says how each was treated.

## 2. Wins

| ID | Win | Built (evidence) | Missing where (evidence) | The work | Effort | Value | Plan |
|---|---|---|---|---|---|---|---|
| A1-1 | Conversation and files panels on the record pages that lack them | mr-moqui `runtime/components/base/framework/xsd/mr-xml-screen.xsd:1436` (`chatter`), `:1454` (`record-files`). Used: mr-boss `template/SalesOrderDetail.xml:921,927`; `screen/Accounting/Receivables/InvoiceDetail/Conversation.xml:39` | mr-boss `template/PurchasingOrderDetail.xml` (context at :259, neither panel); `screen/Accounting/Payables/BillDetail.xml:96-99` mounts the invoice's Files and History tabs, not Conversation; `screen/Accounting/Payments/PaymentDetail/` has Files only; `screen/Shared/Customer360/` has no chatter (Supplier360 has, `Shared/Supplier360/Conversation.xml:23`); `template/CommerceOrderDetail.xml`; `screen/Warehouse/Picking/PicklistDetail.xml:52`; `screen/Manufacturing/Subcontracting/SubcontractDetail.xml:98`; `screen/People/Staffing/ApplicantDetail.xml` (files :427, no chatter) | One `<chatter>` or one `subscreens-item` per page; Chatter already knows each entity | S each, M for all | H | planned: `plan/impl-purchasing.md:660-662`; `plan/design-drawers-commons.md:2109-2120`; `plan/design-crosscut.md:1120,1566` |
| A1-2 | Palette actions from every app | mr-moqui `mr-xml-screen.xsd:770`; `webroot/screen/webroot/js/WebrootVue.qvt.js:13137-13147` (Actions come only from `paletteActions`). Used: mr-boss `screen/Projects.xml:52-58`, `screen/Admin.xml:77` | The other 14 app roots declare 42 `quick-create` kinds and no `palette-action` (e.g. `screen/Sales.xml:137-146`, `screen/Purchasing.xml:59-76`, `screen/Warehouse.xml:52-62`, `screen/Accounting.xml:49-64`) | One `palette-action` line per quick create, plus the two or three screens each app opens most | S | H | planned: `plan/design-drawers-commons.md:265` ("Create sales order", "Receive shipment"), `plan/style-guide.md:957` |
| A1-3 | Recent records and pinned saved finds on the app homes | mr-moqui `mr-xml-screen.xsd:1767` (`saved-find-pins`), `:1791` (`recent-records`); `docs/ui/Qvt-Client.md:281-304`. Used: mr-marble `screen/marble/dashboard.xml:92,94` | All 15 `mr-boss/screen/<App>/Home.xml`: 0 of either (grep over mr-boss screen and template) | Two elements per home, with `app` and `screen-root` set | S | M | unplanned for BOSS homes (see Details) |
| A1-4 | `status-bar` in the record header's status slot | mr-moqui `mr-xml-screen.xsd:1612-1676`; `docs/ui/Qvt-Client.md:206`. Used read-only: mr-boss `screen/Shared/OrderDetail.xml:287`, `screen/Shared/InvoiceDetail.xml:258`, `template/PurchasingOrderDetail.xml:273` | 120 of the 131 files with an `m-record-status` slot fill it with a label or a hand-made chip: `screen/Maintenance/WorkOrders/WorkOrderDetail.xml:152-156`, `screen/Manufacturing/WorkOrders/WorkOrderDetail.xml:118-122`, `template/WarehouseShipmentDetail.xml:38-39`, `template/CustomerServiceReturnDetail.xml:214-219`, `screen/Accounting/Payments/PaymentDetail.xml:85` | Replace the chip with a read-only `status-bar` where the record has a `statusId` on a status flow | S each, M for the set | M | planned: `plan/style-guide.md:299,805-806`; `plan/design-maintenance.md:222`; `plan/design-manufacturing.md:240`; `plan/design-warehouse.md:639,836` |
| A1-5 | Each app's own shipped dashboard on its home or reports page | mr-moqui `mr-xml-screen.xsd:1696-1716` (`report-embed`). Used: mr-boss `screen/Sales/Home.xml:224`, `screen/Sales/Reports/PipelineAnalysis.xml:199` | `report/boss-maintenance-operations.json`, `boss-marketing-campaigns.json`, `boss-people-workforce.json`, `boss-commerce-store-operations.json` are named by no screen; `screen/Maintenance/Home.xml`, `Marketing/Home.xml`, `People/Home.xml`, `Commerce/Home.xml` have 0 `report-embed` | One `report-embed` per panel worth showing | S | M | unplanned (see Details) |
| A1-6 | Saved finds and exports on find lists | mr-moqui `xsd/mr-xml-form.xsd:504,507,510`. Used: mr-boss `screen/Purchasing/Orders/PurchaseOrders.xml:164`, `screen/Accounting/Receivables/Invoices.xml:249-258` (a service-backed list) | 209 of 247 find lists have no `saved-finds`, 146 no csv (`scripts/A1/find_lists.out.md`): `screen/Sales/Orders/Orders.xml:86`, `screen/CustomerService/Orders/Orders.xml:161`, `screen/Maintenance/Equipment/Find.xml:198`, `screen/Warehouse/Picking/Picklists.xml:94`, `screen/Commons/Tasks/List.xml:315`. All 15 Purchasing find lists have no export; all 11 Marketing and 7 People find lists no saved finds | Attributes on the `form-list` tag | S per list | M | planned: `plan/style-guide.md:262,623,626` |
| A1-7 | A shell chip for the running timer and for "clocked in" | mr-moqui `mr-xml-screen.xsd:669` (`shell-indicator` hook); `docs/ui/Qvt-Client.md:1582-1605`. Used: mr-marble `screen/marble.xml:186`, `service/marble/ShellServices.xml:54-76` | mr-boss: 0 `shell-indicator`. The data is read today: mr-mantle `service/mantle/work/TimesheetServices.xml:1403` (`get#Timer`), `service/mantle/humanres/AttendanceServices.xml:61` (`get#MyClock`) | One provider line in `Projects.xml` and `People.xml`, and a service of about 20 lines each on Marble's model | S | M | unplanned: `shell-indicator` appears in no file of mr-boss/plan |
| A1-8 | Assist prompt chips in the eight apps without any | mr-moqui `mr-xml-screen.xsd:833,845`. Used: mr-boss `screen/Sales.xml:156-171`, `screen/Maintenance.xml:150-152` | 0 `assist-prompt` in `Accounting.xml`, `Comms.xml`, `CustomerService.xml`, `Manufacturing.xml`, `Products.xml`, `Projects.xml`, `Purchasing.xml`, `Warehouse.xml` | Three to six prompt lines per root; "Log as note" needs a small screen per app as `Sales/LogNote` | S per app | M | planned: `plan/design-crosscut.md:524-530,4050` (each app root declares them) |
| A1-9 | Today rows, quick creates and topics for Commerce, Products, Admin, Insights | mr-moqui `mr-xml-screen.xsd:740-769,804`. Used: mr-boss `screen/Warehouse.xml:52-67`; contract at `service/ironstone/warehouse/HomeServices.xml:146-167` | `screen/Commerce.xml` (only palette source, call context :58, Assist); `screen/Insights.xml`; `screen/Products.xml:35-37` (no `today-source`); `screen/Admin.xml:76-77` (no `today-source`, no topic). The homes already read the work: `screen/Commerce/Home.xml:70,82,91`, `screen/Insights/Home.xml:54` | A `get#TodayItems` wrapper over the summary each home reads, and the provider lines | M | M | partly planned: `plan/design-commerce.md:151-153`; `plan/design-admin.md:1511`; `plan/design-products.md:227,1369` |
| A1-10 | A scannable code on the printed pick sheet | mr-moqui `docs/data/Barcodes.md` (`ec.resource.barcodeSvg`). Used: mr-boss `screen/Manufacturing/WorkOrders/WorkOrderDetail/Traveler.xml:32`, `screen/Maintenance/Equipment/AssetTags.xml:64` | mr-boss `screen/Warehouse/Picking/PickSheet.xml:94` prints "shipment ${block.shipmentId}" as text; the handheld's first step is "Scan the shipment" (`screen/Warehouse/Picking/Pick.xml:103`) | One `barcodeSvg('Code128', shipmentId)` per shipment block | S | M | unplanned: `plan/design-warehouse.md:1686,1708,1718,1784` cover labels and scanning, not the sheet |
| A1-11 | The Peek pane on the main lists | mr-moqui `mr-xml-form.xsd:554`. Used: mr-boss `screen/Projects/WorkItems/List.xml:340`; mr-marble 10 lists (`screen/SimpleScreens/Party/FindParty.xml:302`) | One BOSS list has it; none of cases, orders, invoices, leads | `peek-url` on the list; the detail screen may need a compact branch as `Shared/WorkItemDetail.xml:86` has | S to M per list | M | partly planned: `plan/design-crosscut.md:3617` names WorkItems only |
| A1-12 | A totals row on single-unit lists | mr-moqui `mr-xml-form.xsd:1035-1045` (`show-total`); `crates/moqui-core/src/screen/aggregate.rs`. Used: mr-marble 37 fields (`screen/SimpleScreens/Accounting/Invoice/FindInvoice.xml:623-629`) | mr-boss: 0. Candidates: `screen/Manufacturing/ShopFloor/ProductionTime.xml:185-199` (hours), `screen/People/Time/LeaveRequestDetail.xml:186-197`, `screen/Accounting/Receivables/InvoiceDetail/Items.xml:144,175` (one invoice, one currency), `screen/Accounting/Payments/PaymentDetail/Applications.xml:98` | `show-total="sum"` on the field | S | L | partly planned: `plan/style-guide.md:629` names totals rows by `last-row-field`, not `show-total` |
| A1-13 | Show a field only for the choice it belongs to | mr-moqui `mr-xml-form.xsd:1169-1187`; `docs/ui/Db-Forms.md`. Used: mr-boss `screen/Commons/QuickCreate.xml:235,307`, `screen/Projects/Projects/NewProject/Modules.xml:83,86` | Create forms that show every field with a tooltip "For a … rule": `screen/Sales/Settings/ApprovalPolicies.xml:95-104` (its edit rows already use `conditional-field`, :200-212), `screen/Marketing/Automations/AutomationDetail.xml:218-242`, `screen/Warehouse/Settings/StockPolicies/CountSchedule.xml:91,96` | A `visible-when` child per field | S | L | partly planned: `plan/style-guide.md:613` lists the tool |
| A1-14 | Caller context for supplier and finance calls | mr-moqui `mr-xml-screen.xsd:646`. Used: mr-boss `screen/Commerce.xml:58`, `screen/Sales.xml:132` | No `call-context` in `Purchasing.xml`, `Accounting.xml` (also Projects, Warehouse, Manufacturing, People) | A provider service per app answering the caller's open orders or invoices | M | L | unplanned for these apps: the hook is planned per app only in `plan/design-commerce.md:196`, `design-customer-service.md:48`, `design-maintenance.md:118` |
| A1-15 | Tools and System in the palette beyond screen titles | mr-moqui `mr-xml-screen.xsd:783-803` (`palette-source`). Used: `runtime/components/dev/dev-aide/screen/DevAide.xml` (9 actions, 1 source), `base/basic-comms/screen/BasicComms.xml:33-35` | `base/tools/screen/Tools.xml`, `System.xml`, `Dashboards.xml`, `Maps.xml` have no `shell-providers` | A source that answers entity and service names with links to the data and service screens | S | M (developers) | unplanned: "palette" appears in neither `plans/ui-review-tools.md` nor `plans/ui-review-system.md` |

## 3. Details

**A1-1 Conversation and files panels.** BOSS mounts `Chatter` and `RecordFiles` on each app root, and a record
page gets them with one element. 31 screen files and 14 templates do so. The gaps are pages of the same
kind as ones that have them:

- *Purchase order.* `template/SalesOrderDetail.xml` has both panels for the quote (:552, :558) and the order
  (:921, :927). `template/PurchasingOrderDetail.xml` has neither, though the purchase request
  (`template/PurchasingRequestDetail.xml:521,530`), the RFQ (`screen/Purchasing/Sourcing/QuoteRequestDetail.xml:537,545`),
  the receipt (`template/PurchasingReceiptDetail.xml:499,508`) and the supplier return
  (`template/PurchasingReturnDetail.xml:437,446`) do. `impl-purchasing.md:660-662` lists "Chatter and files" among
  the order's parts, and `design-drawers-commons.md:2117` sets Purchasing's default tab to "Send message to the
  supplier".
- *Supplier bill and payment.* `BillDetail.xml` reuses the invoice's Files and History tabs by location (:96-99) and
  leaves out `InvoiceDetail/Conversation.xml`; one more `subscreens-item` adds it. `PaymentDetail/` has eight tabs
  and no conversation; Chatter maps `Payment` already (`service/ironstone/shared/ChatterServices.xml:290-293`).
  `design-crosscut.md:1566` gives Accounting "Chatter defaulting to Send message with the invoice or statement
  attached". Its "hides activities on InvoiceDetail" (:1555-1557) concerns the activity tab, not the panel.
- *Customer360.* The Sales, Customer Service, Marketing and Commerce customer pages
  (`template/SalesCustomer360.xml` and its three siblings) show no chatter; `Shared/Customer360/Activities.xml` is
  Accounting's collections list and `ServiceActivities.xml` a read-only list. The supplier's page has the panel in
  three apps (`Shared/Supplier360/Conversation.xml:19-23`). `design-crosscut.md` §3.2 (line 768) puts Chatter in a
  side column of Customer360.
- *Others.* Commerce's order (`design-crosscut.md:1120` lists a Chatter tab), the picklist, the subcontract order,
  the applicant and the offer. Check each against People's privacy rule (`design-drawers-commons.md:2120`) before
  adding it to an HR record.

The Data Model Review proposes one `RecordContent` entity and notes as communication events. Neither changes these
declarations: the panels take the record's entity and id, and the storage behind them can move later.

**A1-2 Palette actions.** The palette's Actions group is filled from `app.providers.paletteActions`
(`WebrootVue.qvt.js:13137-13147`); a `quick-create` kind feeds the `+` menu only. So "new order", "receive", "new
invoice" and "new lead" cannot be reached by typing in the palette, while "New work item" and "Invite users" can.
`design-drawers-commons.md:265` gives "Create sales order" and "Receive shipment" as the examples of this group.
Each line names a screen that exists (the quick create's own). The terminal palette reads the same providers.

**A1-3 Recent records and saved-find pins.** Both elements are served by `org.moqui.ui.HomeServices` and need no
app service. `saved-find-pins` lists the user's saved finds under one screen root; `recent-records` lists the
records the user last opened in the app, which the shell already records from each page's `<context>` line (BOSS
has 179, of which 113 name a record). Marble's home has both. Searched for `recent-records`, `saved-find-pins`, `recentRecords`,
"Recently viewed" and "Recent records" in mr-boss/plan, mr-moqui/plans/*.md and mr-marble/plan: the framework
build is in `mr-moqui/plans/archive/MR-Upgrade-Framework.md:465,685,762`, Marble's adoption in
`mr-marble/plan/impl-r2-adopt.md:29-30`, and BOSS has one review note that recent records are untested
(`mr-boss/plan/ui-review-drawers-commons.md:1098`). No BOSS design asks for either on an app home. The pins gain
value with A1-6, since a user can only pin a find on a list that allows saved finds.

**A1-4 Status bar.** The style guide's record header has a status slot that "shows the flow with the current
stage filled" (`style-guide.md:299`). Eleven files follow it. The rest write a chip by hand, most with a `qvt` and
a `tui` text pair (the pattern redundancy finding C2-1 counts across lists and details). This win is narrower than
C2-1: only detail headers, and only records whose status is a `StatusItem` on a flow, where
`org.moqui.ui.StatusServices.get#StatusBar` can answer the stages with no new service. The two work order pages,
shipments, returns, payments and bills qualify. Records with a computed state (a quote's "Expired", a payroll
run's phase) keep their label. Use `read-only="true"` as the eleven do: the transitions stay on the page's own
buttons, which carry the app's checks.

**A1-5 Dashboards on app pages.** Five BOSS apps ship a dashboard definition in `mr-boss/report/`. Sales embeds
its funnel on its home. The other four can be opened only from the Dashboards list. Their panels suit the homes
they belong to: work by status and outages (Maintenance), deliveries by state (Marketing), joins and leave taken
(People), orders, checkouts and payment failures (Commerce). The plans record these dashboards as shipped reports
(`design-maintenance.md:121`, `design-people.md:177`, `design-marketing.md:1886`, `impl-commerce.md:2509`) and do
not ask for them on a home; `design-insights.md:75,156,182` covers Insights' own embeds only. Mantle's
`mantle-sales` dashboard (monthly, status, products) is embedded by no BOSS app screen either; Insights' dashboard
page can open it (`screen/Insights/Dashboard.xml:49`).

**A1-6 Saved finds and exports.** A find list here is a `form-list` with `header-dialog`, `select-columns` or a
`header-field` (247 in `mr-boss/screen`). The style guide's list pattern sets `saved-finds="true"`,
`select-columns="true"` and the export buttons (`style-guide.md:262`). A saved find stores the list's parameters
and sort, so it works on the service-backed lists BOSS uses; Accounting's invoice list and trial balance show it.
Several lists offer fixed stage links instead (`Sales/Orders/Orders.xml:55-57,76-84`); those stay, and saved
finds add the user's own. Purchasing is the reverse case: 11 of its 15 find lists have saved finds and none an
export. Leave exports off lists whose rows carry HR or payroll data until People's privacy classes are checked.

**A1-9 Shell providers for four apps.** Twelve app roots answer Today; Commerce, Products, Admin and Insights do
not, and Commerce and Insights also offer no quick create and no notification topic. Each home already computes a
"needs attention" set (`get#StoreWorkSummary`, `get#Attention`, `get#CatalogSummary` at `Products/Home.xml:19`),
so the Today service is a wrapper that shapes those rows to the contract in
`ironstone/warehouse/HomeServices.xml:146-167`. The plans propose it: ADM-SHELL (`design-admin.md:1511`),
PRD-SHELL (`design-products.md:1369`), and Commerce's "reuse existing notification/Today mechanisms"
(`design-commerce.md:151-153`).

**A1-11 Peek.** Effort depends on the detail screen. Marble points `peek-url` at its existing edit screens and
accepts the full page in the pane. BOSS's one use has a compact branch. Cases (`CustomerService/Cases/Cases.xml`)
and leads are the likeliest next lists, as triage reads many rows in turn.

**A1-14 Caller context.** Each app answers with its own records for the caller. Purchasing would answer a
supplier's open orders and receipts, Accounting a customer's open invoices and promises
(`mantle.account.CollectionServices.get#CustomerCollections` reads them for Customer360). It is M because each
needs the lookup from a phone number to a party the user may see, as `ironstone/commerce/ContextServices.xml:204-216` does.

## 4. Inventory

Counts of opening tags in `mr-boss/screen/<App>/` with the app's root file, and in `mr-boss/template/` (149
files, which the app screens include). `@` rows count attributes set to a value other than false. From
`scripts/A1/inventory_table.py`. Columns: Accounting, Admin, Commerce, Commons, Comms, Customer Service,
Insights, Maintenance, Manufacturing, Marketing, People, Products, Projects, Purchasing, Sales, Warehouse.

| tool | Acc | Adm | Cmc | Cmn | Cms | CS | Ins | Mnt | Mfg | Mkt | Ppl | Prd | Prj | Pur | Sal | Wh | Shared | tmpl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| quick-create | 4 | 1 | · | 9 | 2 | 2 | · | 1 | 2 | 4 | 2 | 3 | 3 | 3 | 6 | 4 | · | · |
| palette-action | · | 1 | · | · | · | · | · | · | · | · | · | · | 5 | · | · | · | · | · |
| palette-source | 1 | 1 | 1 | 6 | 2 | 1 | 1 | 1 | 1 | 1 | 1 | 2 | 1 | 1 | 1 | 1 | · | · |
| palette-type | 4 | · | · | 7 | · | · | · | · | · | · | · | 1 | 3 | · | · | 2 | · | · |
| today-source | 1 | · | · | 2 | · | 1 | · | 1 | 1 | 1 | 1 | · | 1 | 4 | 1 | 1 | · | · |
| notification-topic | 3 | · | · | 12 | 2 | 11 | · | 5 | 13 | 3 | 24 | 2 | 14 | 3 | 3 | 4 | · | · |
| assist-prompt | · | 3 | 5 | 1 | · | · | 3 | 3 | · | 3 | 5 | · | · | · | 6 | · | · | · |
| response-action | · | 1 | 1 | · | · | · | 1 | 2 | · | 2 | 2 | · | · | · | 2 | · | · | · |
| call-context | · | · | 1 | · | 1 | 1 | · | 1 | · | 1 | · | · | · | · | 1 | · | · | · |
| record-lookup | · | · | · | · | 1 | · | · | 1 | · | 1 | 1 | · | · | · | 1 | · | · | · |
| shell-indicator | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · |
| context | 4 | 2 | 5 | 5 | · | 9 | · | 9 | 14 | 12 | 2 | 6 | 13 | 23 | 3 | 14 | 18 | 40 |
| chatter | 1 | 1 | · | 2 | · | · | · | 1 | 2 | 2 | · | · | 6 | 2 | 1 | 1 | 18 | 17 |
| record-files | 3 | · | · | 1 | · | · | · | 1 | 2 | 2 | 4 | · | 1 | 1 | 1 | 1 | 14 | 16 |
| status-bar | · | · | · | · | · | · | · | · | · | · | · | · | 5 | · | · | · | 7 | 1 |
| form-list | 141 | 39 | 80 | 57 | 4 | 64 | 18 | 59 | 111 | 98 | 166 | 20 | 135 | 77 | 61 | 101 | 329 | 231 |
| row-selection | 5 | · | 2 | 4 | 2 | 3 | · | 4 | 1 | 2 | 4 | 2 | 6 | 6 | 5 | 4 | 5 | · |
| number-card | 61 | 10 | 21 | 5 | · | 7 | 1 | 1 | 18 | 12 | 42 | 5 | 81 | 11 | 11 | 21 | 45 | 54 |
| report-embed | · | · | · | · | · | · | 3 | · | · | · | · | · | · | · | 2 | · | · | · |
| scan-input | · | · | · | 1 | · | · | · | 1 | 2 | 1 | 1 | · | · | · | · | 19 | · | · |
| view-board | · | · | · | 1 | · | 1 | · | 1 | 1 | 2 | 3 | 1 | 4 | · | 1 | 6 | · | · |
| view-calendar | 1 | · | · | 1 | · | · | · | 2 | 1 | 2 | · | · | 2 | · | 1 | 4 | · | 1 |
| view-tree | 1 | · | · | · | · | · | · | 1 | · | · | 2 | 1 | 2 | · | · | 2 | 3 | · |
| text-find | 1 | 3 | · | · | · | 2 | · | 2 | 2 | 1 | 18 | · | · | 11 | · | 4 | 1 | · |
| date-period | 11 | 2 | 1 | 3 | 1 | 9 | 1 | 5 | 10 | 8 | 3 | 1 | 10 | 7 | 6 | 3 | 2 | 2 |
| dynamic-dialog | 2 | 1 | 1 | 4 | · | · | · | · | · | · | · | · | 10 | · | 1 | · | 5 | 19 |
| editable | · | · | · | 3 | · | · | · | · | · | · | · | · | 4 | · | · | · | · | · |
| visible-when | · | · | · | 4 | · | · | · | · | · | · | · | · | 2 | · | · | · | · | 6 |
| markdown-view | · | · | · | 2 | · | · | · | · | · | · | · | · | 8 | · | · | · | 2 | · |
| recent-records, saved-find-pins | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · |
| @saved-finds | 6 | · | · | · | · | 2 | · | 1 | 2 | · | · | 4 | 6 | 11 | 3 | 2 | 1 | · |
| @select-columns | 42 | · | 2 | · | · | 5 | · | 9 | 19 | 10 | 7 | 1 | 19 | 14 | 11 | 11 | 7 | 4 |
| @show-csv-button | 36 | 1 | · | · | · | 1 | · | 6 | 19 | 13 | 8 | 4 | 23 | · | 13 | 11 | 39 | 6 |
| @show-xlsx-button | 22 | · | · | · | · | · | · | · | 11 | · | · | 4 | 14 | · | 8 | 2 | 5 | 4 |
| @header-dialog | 15 | · | · | · | · | 2 | · | 7 | 11 | 6 | · | 4 | 12 | 11 | 11 | 14 | 7 | · |
| @peek-url | · | · | · | · | · | · | · | · | · | · | · | · | 1 | · | · | · | · | · |
| @row-open-field | · | · | · | 2 | · | · | · | · | · | · | · | · | · | · | · | · | · | · |
| @show-total | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · | · |

Other components and the remaining tools (`scripts/A1/per_app_counts.out.md`, `list_features.out.md`):

| Tool | BOSS | Marble | Framework apps (Tools/System, BasicComms, Dev AIDE) | Gallery | Note |
|---|---|---|---|---|---|
| `shell-providers` block | 16 app roots | 1 | BasicComms 1, Dev AIDE 1, Tools/System/Dashboards/Maps 0 | 1 | A1-15 |
| Comms hooks (`inbox-source`, `home-source`, `meetings-source`, `recipient-source`, `record-link`, `create-from`, `call-target`, `chat-target`, `invitation`, `chat-calendar`, `external-conversation`) | `Comms.xml`, 1 each | 0 | BasicComms is the caller | 0 | One answerer by design |
| `contact-card` hook | `Comms.xml`, `Sales.xml` | 0 | 0 | 0 | |
| `fill-source`, `account-menu-item` | Commons 1 and 2 | 0 | 0 | 0 | |
| `keymap` | 1 per app root | 1 | 0 | 1 | |
| `shell-indicator` | 0 | 1 | conf 1 (live location, `MoquiDefaultConf.xml:1137`) | 0 | A1-7 |
| `ext-action` / `ext-panel` | 16 (in screen-extend) / 0 | 0 | 0 | 0 | See section 5 |
| `recent-records`, `saved-find-pins` | 0 | 1 each | 0 | 1 each | A1-3 |
| `status-bar` | 13 | 10 | 0 | 1 | A1-4 |
| `report-embed` / `report-panel` / `report-dashboard` | 5 / 1 / 0 | 0 | Tools 8 / 12 / 1 | 0 | A1-5 |
| `number-card`, `dashboard` | 406, 92 | 0 | Tools 18 | yes | Well used |
| `nav-card` | 0 | 0 | 0 | 12 | Section 6 |
| `tree` element | 0 (`view-tree` 12) | 4 | Tools 1 | 1 | Section 6 |
| `map-view` | 0 (LocalMap dialog in 12 roots) | 0 | Tools 2 | 1 | Section 6 |
| `time-range` | 0 | 0 | Tools 10 | 1 | Section 7 |
| `date-find`, `range-find` | 0, 0 (`date-period` 85) | 4, 49 | Tools 0, 2 | 1, 3 | Section 6 |
| `search-form-inputs` | 0 | 108 | Tools 38 | 0 | BOSS lists are service-backed |
| `code-view`, `html-view` | Projects 3; Accounting 2, Shared 1 | 0 | Tools 10; BasicComms 1 | yes | |
| `container-split` | Commons 1 | 0 | Dev AIDE 1 | 1 | Peek uses it (A1-11) |
| `require-when` | 0 | 0 | 0 | 2 | A1-13 |
| `last-row-field` | 0 | 0 | 0 | 6 | A1-12 uses `show-total` instead |
| `file`, `image` | 41, 5 | 29, 0 | | | |
| `scan-input` | 25 (Warehouse 19) | 0 | 0 | yes | |
| `barcodeSvg` | 6 screens, 1 script; 9 Mantle service files behind the label screens | 0 | 0 | | A1-10; PASS 1 (`Shop/ShopCheckout.js:1142`) |
| html-print pages | 136 files; Commerce and Products 0 | | | | Not a gap found |
| Db-Forms (`DbForm`) | surveys only (`Shared/SurveyFormDetail.xml`) | 0 | Tools | | |
| Themes (`ec.resource.theme`) | Commerce theme editor | 0 | | | PASS Shop renders; section 6 |
| Any of the above in mr-pass | one `file`; PASS screens build HTML in scripts (C2-13) | | | | Section 5 |

## 5. Bigger, not easy

- **Chatter and files from a page's `context` line, declared once per app.** Would close A1-1 for every record
  page at once; it is framework work, already listed in mr-moqui `plans/Future-Plans.md` ("Record panels from a
  screen's `context` line", lines 600-606).
- **`ext-panel`** (`mr-xml-screen.xsd:707-733`) is used nowhere. Its natural first use is the same record panels.
- **Offline work for an app.** The desktop and phone clients keep a store and an outbox, but for a fixed set of
  operations: chat, mail, internal messages and a saved map place (`docs/ui/Desktop-Client.md:185-197`). An app
  cannot declare an operation of its own, so a warehouse scan or a clock punch made offline needs client work.
- **A second phone app by `start-path`** (`docs/ui/Desktop-Client.md:108,114-116`): a build that opens one screen as
  its home, such as Warehouse's handheld. No component sets `client-conf` (grep over mr-boss, mr-marble, mr-pass,
  mr-mantle). It is a build and packaging task.
- **PASS on framework widgets.** PASS's 173 screens use none of the widgets surveyed; that is redundancy finding
  C2-13 and not small.
- **Themes for PASS apps other than Shop.** The theme adapter is called by Shop alone; Forum, Sites and Support
  render their own pages. `mr-pass/plan/design-forum.md:46` keeps Shop's shell out of them by choice.
- **Editing in place on BOSS lists.** `editable` is in Commons and Projects only (7 uses). Each further list needs
  a save transition with the app's checks, so it is per-list design, not a join.

## 6. Checked and left alone

- **`contact-card`, `call-target`, `chat-target`, `record-link`, `record-lookup`, `create-from`.** These are
  provider hooks (`mr-xml-screen.xsd:625-680`). `call-target` and `chat-target` say which users may be called or
  messaged; `contact-card` answers a card for an address in Comms' reading pane. One answerer in `Comms.xml`
  serves the suite. There is no element to place beside a phone number, so "a number shown without `call-target`"
  is not a gap.
- **`palette-type`.** Fourteen document types are declared; orders, quotes, opportunities and facilities are not,
  but each owning app answers them through its own `palette-source` service. Not checked that every type is
  covered.
- **`map-view`.** BOSS reaches maps through the framework's local-map dialog, wrapped as
  `mr-boss/screen/Shared/LocalMap.xml:14-37` and mounted by twelve roots.
- **`tree`.** BOSS uses `view-tree` on lists (12), which keeps filters and saved finds; the older element adds
  nothing.
- **`date-find`, `range-find`, `search-form-inputs`.** They serve entity finds. BOSS lists are service-backed and
  use `date-period` (85) and plain header fields.
- **Totals on money lists.** BOSS shows per-currency summaries instead of a footer sum
  (`screen/Accounting/Receivables/Invoices.xml:207-239`), which is right for mixed currencies. A1-12 is limited to
  single-unit lists.
- **`nav-card`.** The settings landing pages are tables of each setting with its state
  (`screen/Maintenance/Settings/SettingsHome.xml`), which says more than a tile.
- **Count sheet barcodes.** `Warehouse/Counts/CountSheet.xml` lists locations, which carry their own labels
  (`screen/Shared/FacilityDetail/Locations.xml:303-304`).
- **Status chips in lists** (C2-1), **empty terminal twins** (C2-3), **`*Html` strings** (C2-9): redundancy
  findings, not repeated.
- **Marble.** It lacks Chatter, status chips and Today providers of its own, but mr-boss adds the record panels to
  eleven Marble screens by `screen-extend`, and BOSS has an equivalent screen for the rest.
- **Stage links above a list** (`Sales/Orders/Orders.xml:55-57`): fixed workflow lists, kept beside saved finds.

## 7. Not checked

- Whether each record in A1-4's 120 headers has a status flow; only the named examples were read.
- Whether `saved-finds` behaves on every service-backed list; two Accounting lists that use it were read, none
  was run.
- `row-open-field` (2 in BOSS, 48 in Marble): which BOSS lists open the wrong link on Enter.
- `time-range` (Tools only) against BOSS's report date filters; `text-find` on the header fields of the 13 apps
  that use plain text lines.
- `require-when`: no BOSS form was found that needs it; the 54 tooltips matched were read for three screens only.
- Notification topics: counted per app, not compared with the events each app raises.
- The terminal: which BOSS palette, Today and status-bar declarations draw there; TUI.md was read for its author
  section only. `docs/ui/Screen-Output.md`, `Semantic-Find.md` and `Terminal.md` were not read.
- BasicComms' and Dev AIDE's screens beyond their root providers; Tools' own lists (409) for list features.
- mr-three and mr-home plans.
- Nothing was run: no server, no browser, no tests. All findings are from reading files.
