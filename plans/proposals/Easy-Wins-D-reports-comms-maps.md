# Part D: reports and monitoring, comms, and maps in the business apps

Read only, at mr-moqui 06ad9f0, mr-mantle b6b6cef, mr-boss 18d6274 (mr-marble and mr-pass as cloned). Paths are
repo-relative. Scripts: `/home/user/scripts/D/` (`report_defs.py`, `topics.py`, `topic_attrs.py`; run with `python3 -I`).

## 1. Summary

- 13 wins: 8 of effort S, 5 of effort M. Two are value H: an invoice dataset (D-1) and showing the shipped dashboards
  inside the apps they were made for (D-2).
- Reports: the report engine is used well by Sales, Marketing, Commerce, Maintenance, People and Customer Service
  (44 BOSS definitions). Accounting, Purchasing, Manufacturing, Projects and Products ship none, though Mantle already
  indexes documents for them in registered feeds (D-1, D-7).
- Four shipped dashboards are embedded or linked nowhere in their own apps; only Sales embeds one (D-2).
- Comms: record hooks are well covered. The gaps are small and mechanical: 22 notification topics that are sent but
  listed under no app (D-9), `call-context` in 5 of 12 business apps (D-10), and texts for the system's own notices,
  where the delivery ledger already sends SMS but only Marketing queues any (D-11).
- Maps: the local-map dialog is on most address-bearing records. A map of many records (`map-view` with Mantle's
  facility and asset layers) and the postal lookup in address forms have no app use at all (D-12, D-13).
- Plan status: 9 unplanned, 4 partly planned (D-1, D-4, D-7, D-10), none fully planned.

## 2. Wins

| ID | Win | Built (evidence) | Missing where (evidence) | The work | Effort | Value | Plan |
| --- | --- | --- | --- | --- | --- | --- | --- |
| D-1 | Admit the sales invoice documents as a dataset; with it an invoiced-revenue panel and an overdue-receivables alert | Documents `MantleSalesInvoice` and `MantleSalesInvoiceItem` (invoiceTotal, unpaidTotal, dueDate, statusId) at mr-mantle/data/15-seed-initial/SalesDocumentsAndReports.xml:223, :257, in feed `MantleSales` (:324-331). Dataset pattern in use: mr-mantle/report/mantle-sales-orders.json:6-11 | No `mantle-sales-invoices` JSON among the 10 files of mr-mantle/report; Accounting has no dataset, dashboard or alert in mr-boss/report (44 files) | One dataset JSON (copy of mantle-sales-orders.json, timeField invoiceDate or dueDate), grant rows as mr-boss/data/BossSetupData09DatasetAccess.xml:34-52, one alert JSON shaped like mr-boss/report/boss-people-qualification-expiring.json:8-10, one panel | S | H | partly planned: mr-boss/plan/impl-insights.md:3345 (F67), design-insights.md:185 name the need; no step builds it, and no alert is named |
| D-2 | Show the shipped Maintenance, People, Marketing and Commerce dashboards in their own apps | `report-embed` (mr-moqui/runtime/components/base/framework/xsd/mr-xml-screen.xsd:1696; mr-moqui/docs/tools/Monitoring.md:527). Used at mr-boss/screen/Sales/Home.xml:224 and Sales/Reports/PipelineAnalysis.xml:199 | `boss-maintenance-operations`, `boss-people-workforce`, `boss-marketing-campaigns`, `boss-commerce-store-operations`: no reference in mr-boss/screen or template. mr-boss/screen/Maintenance/Reports/Overview.xml:125, People/Home.xml:95, Commerce/Home.xml:148 hold only `dashboard` number cards | One `report-embed` line (or a link to Insights' Dashboard) per app, on Reports home or Home | S | H | unplanned: grepped mr-boss/plan/impl-*.md and design-*.md for `report-embed` and the four ids; only Sales and Insights plan embeds |
| D-3 | Weekly digests for Maintenance, People and Commerce | Digest definition is 19 lines: mr-boss/report/boss-sales-weekly-digest.json:3-13 (`type` report, `kind` digest, `dashboardRef`); also boss-marketing-weekly-digest.json | No digest for the other three shipped app dashboards (report_defs.py: 3 digests in mr-boss/report: sales, marketing, insights) | One JSON each, after the two that exist | S | L | unplanned: grepped impl/design maintenance, people, commerce for "digest"; users can compose their own (design-insights.md:592-598) |
| D-4 | Record links from Insights drill rows for the newer datasets | `recordScreens` map, mr-boss/service/ironstone/insights/Drill.js:20-26 (sales orders, inventory asset, service clock); record mounts mr-boss/screen/Insights/Records.xml:38-48 (11 screens) | No entry for BossStoreCheckout, BossStorePaymentAttempt, MantleSalesQuote (orderId), BossMaintenanceWorkOrder, BossMaintenanceOutage (assetId, facilityId), BossPeopleQualification (partyId). mr-boss/service/ironstone/insights/Records.js:107, :135, :141, :161, :173 have `sources: []` | One map line per document (orders to OrderDetail, assets to EquipmentDetail, people to Employee360), and the matching `sources` | S | M | partly planned: mr-boss/plan/impl-maintenance.md:4786, :6188 (F311) names Maintenance only |
| D-5 | Stock nearing expiry: a second inventory dataset and an alert | `expectedEndOfLife` is in the indexed document (mr-mantle/data/15-seed-initial/InventoryAndWorkDocuments.xml:50). Two datasets over one document with different time fields exist: mr-boss/report/boss-service-clocks.json:7 and boss-service-breaches.json:7. Look-ahead alert: boss-people-qualification-expiring.json:9-10 (`now` to `now+30d`) | mr-mantle/report/mantle-inventory.json:7 uses receivedDate only; no Warehouse alert in mr-boss/report | One dataset JSON (timeField expectedEndOfLife), one alert JSON, grants | S | M | unplanned: grepped impl/design insights, warehouse, crosscut for "expir"; only the expiry gate (impl-warehouse.md:844) |
| D-6 | An "orders by country" geomap panel | Geomap shades countries from a Moqui geoId field (mr-moqui/docs/tools/Monitoring.md:490-496); `countryGeoId` is in mr-mantle/report/mantle-sales-orders.json:20 | No shipped business panel is a geomap (panels in mr-boss/report and mr-mantle/report: bar, table, one funnel) | One panel JSON on boss-sales-pipeline or the Insights suite | S | L | unplanned: design-crosscut.md:2361 names only a later drill from a geomap into Maps |
| D-7 | Datasets from the four inventory work documents already indexed (demand by order item, material consumed, output produced, production estimate) | `MantleInventoryOrderItem`, `RunConsume`, `RunProduce`, `ProdEstimate` at mr-mantle/data/15-seed-initial/InventoryAndWorkDocuments.xml:56, :89, :115, :141, each with an `ownerPartyId` alias, all in feed `MantleInventoryData` (:153-160) with the admitted `MantleInventoryAsset` | Purchasing, Manufacturing and Warehouse have no dataset but mantle-inventory (report_defs.py) | One dataset JSON each plus grants; a panel or two on a Warehouse or Manufacturing report screen | S each | M | partly planned: design-crosscut.md:520 plans "inventory dataset over the existing index" for Warehouse and Manufacturing; the other four documents are not named |
| D-8 | More business events as chart annotations | Event table and `register(event, recordId)`, mr-mantle/service/mantle/party/BusinessEvents.js:21-80 (4 events, about 10 lines each); emitters e.g. mr-mantle/service/mantle/ledger/PeriodClose.js:773, product/PriceLists.js:421; dataset mr-mantle/report/mantle-business-events.json | Only PriceListPublished, PromotionStart, CampaignSent, PeriodClosed. No event for a pay run posted, a stock count posted or a store opened | One function and one `register` call per event | S each | L | unplanned: design-insights.md:245 lists exactly the four |
| D-9 | List 22 sent notification topics under their apps | `notification-topic` element (mr-xml-screen.xsd:804-806, "the Notifications panel's filter by app"); People lists its approvals, mr-boss/screen/People.xml:168-231 | Sent but listed under no app root: e.g. BillApproval (mr-mantle/service/mantle/account/InvoiceServices.xml:4808), PaymentRunApproval (account/PaymentRuns.js:348), BudgetOverride (other/Budgets.js:783), PurchaseOrderApproval (order/PurchaseOrders.js:336). mr-boss/screen/Accounting.xml:78-80 lists 3 topics, Purchasing.xml:64-81 lists 3 | One line per topic in the owning app root | S | M | unplanned: grepped design-crosscut.md, impl-purchasing.md and impl-accounting.md for the topic names with `notification-topic`; design-crosscut.md:3406 names the purchasing topics as approval hooks, not their app listing; no comment in the roots says the omission is meant |
| D-10 | `call-context` for Accounting, Purchasing, Projects, Warehouse and People | Hook at mr-xml-screen.xsd:646; pattern service mr-boss/service/ironstone/maintenance/StackServices.xml:38-50; declared in Comms.xml:65, Commerce.xml:58, CustomerService.xml:72, Maintenance.xml:144, Marketing.xml:198, Sales.xml:132 | No `call-context` in the other app roots (grep of mr-boss/screen/*.xml), so a supplier or a debtor calling shows no open purchase orders or unpaid invoices | One provider line and one small service per app | S each | M | partly planned: design-crosscut.md:4056 says each app answers `call-context`; the table at :511-520 plans it for four apps only |
| D-11 | Texts for the system's own notices (order confirmation, quote reminder, event registration) | The delivery ledger already sends SMS: `attemptSms`, mr-mantle/service/mantle/party/MessageDeliveries.js:394-440 (text from the build's `smsText`), channel `MdcSms` (mr-mantle/data/10-seed/Collaboration.xml:24), used by Marketing sends (mr-mantle/service/mantle/marketing/MarketingDispatch.js) | The transactional sources queue email only: mr-mantle/data/10-seed/Sales.xml:188, :202, :211; 10-seed/MarketingAndCommerce.xml:239 | Each build service answers `smsText`; queue a second delivery on `MdcSms` where the party has a consented mobile number; a store or organization setting | M | M | unplanned: grepped mr-boss/plan, mr-mantle/plan, mr-pass/plan, Future-Plans.md, Remaining-Work.md for transactional SMS and text notices |
| D-12 | A map of facilities and equipment | Record layers `MANTLE_FACILITIES` and `MANTLE_ASSETS` (mr-mantle/data/15-seed-initial/MapLayers.xml:8-11, "in no profile: a map shows one when it asks for it by ID"); services mr-mantle/service/mantle/other/MapPlaceServices.xml:147, :196; `map-view` with `layers` (mr-xml-screen.xsd:1536-1605), used at mr-moqui/runtime/components/base/tools/screen/Maps/LocalMap.xml:300 | 0 `map-view` in mr-boss, mr-marble, mr-pass; no `MANTLE_FACILITIES`, `MANTLE_ASSETS` or `layerIds` in mr-boss screen, service, data or template. LocalMap passes `recordLayers: false` (tools/screen/Maps/LocalMap.xml:58-66) | One screen or tab (Maintenance Equipment or Facilities, Warehouse Locations) with a `map-view` and one config transition that asks for the layer | M | M | unplanned: grepped mr-boss/plan/*.md, Future-Plans.md, Remaining-Work.md, ui-review-maps.md, mr-mantle/plan for the layer ids, "record layer", `map-view` |
| D-13 | Fill city and state from the postal code in address forms | `org.moqui.maps.MapServices.get#PostalLocation` (mr-moqui/runtime/components/base/framework/service/org/moqui/maps/MapServices.xml:576-608: country and code in, place names out, any signed-in user) | Called only by Maps code. 6 BOSS address forms take `postalCode` with no lookup, e.g. mr-boss/template/ContactRecord.xml:578, :620, Shared/FacilityDetail.xml, Shared/Supplier360/Overview.xml; 3 in mr-marble | One shared transition and a small form hook, used by the 6 forms; works only where Geo postal data is imported | M | M | unplanned: grepped mr-boss/plan, mr-pass/plan, Future-Plans.md, Remaining-Work.md, ui-review-maps.md for "postal lookup", "PostalLocation", "address search", "autocomplete" |

## 3. Details

**D-1, invoice dataset (S, H).** Invoiced revenue and receivables are the first numbers finance asks of a reporting
tool, and Insights cannot show them: F67 records "there is no admitted invoice dataset" (mr-boss/plan/impl-insights.md:3345)
and the design says "Invoiced revenue waits for an admitted invoice dataset" (design-insights.md:185). The hard part is
already done. The documents exist with the fields a dataset needs (SalesDocumentsAndReports.xml:223 and :257), they are in
the registered feed `MantleSales` (:324-331) and granted to ADMIN (:340-341), which are the admission conditions the
order dataset meets. What is missing is the definition file, which for orders is 30-odd lines
(mr-mantle/report/mantle-sales-orders.json), and the grant rows (pattern mr-boss/data/BossSetupData09DatasetAccess.xml:34-52).
With `dueDate` as the time field of a second dataset over the same document, an overdue-receivables alert is one more
JSON file, as the service clock and breach pair shows (boss-service-clocks.json:7, boss-service-breaches.json:7). It also
gives Insights' InvoiceDetail record type its first source (Records.js `sources: []`). Not checked: whether the document's
organization field name fits `get#OrganizationRowFilter` without a change, and whether purchase invoices (bills) are in
the same document.

**D-2, dashboards in their apps (S, H).** Four dashboards were built, seeded and granted, and a user of the app they
describe has no way to them except through Insights. `boss-maintenance-operations` and `boss-people-workforce` are
referenced nowhere in mr-boss/screen, service or data; `boss-marketing-campaigns` only by its digest;
`boss-commerce-store-operations` only in data. The Maintenance datasets are granted to Maintenance supervisors and
administrators (mr-boss/data/BossMaintenanceReportData.xml:26-27), so the readers are the app's own people. Sales shows
the pattern: one line, `<report-embed definition-id="boss-sales-pipeline" panel-id="funnel" from="now-3y" thru="now"/>`
(mr-boss/screen/Sales/Home.xml:224), which renders nothing for a viewer who may not read it. Each app has an obvious
place: Maintenance/Reports/Overview.xml, People/Reports.xml, Marketing/Reports.xml, Commerce/Reports/ReportsHome.xml.
This is not C2-12 of the redundancy review (app homes building their own numbers): it adds the saved dashboard beside
them, and may let some of those numbers go later. Not checked: whether each app's user groups may open the Insights app.

**D-11, system texts (M, M).** Mantle has one outbound ledger for email and SMS. Its SMS attempt takes the text from
the source's build service and calls the framework's `send#SmsMessage`, marking it transactional or promotional
(MessageDeliveries.js:394-440, call at :405). Only Marketing queues deliveries on the SMS channel. The transactional
sources (order confirmation, quote reminder, RFQ acknowledgement, event registration, download notice, review request)
are registered as `MessageDeliverySource` rows with build services and queue email only. Joining them is: the build
service also answers `smsText`, the queueing code adds a second delivery when the party has a mobile number with
consent, and a setting turns it on. mr-moqui/docs/interfaces/SMS.md:348-367 describes the system's texts on the
framework side. M because each source is touched and consent has to be read correctly.

**D-12, facility and equipment map (M, M).** Mantle seeds two record layers and the services behind them
(MapLayers.xml:8-11; MapPlaceServices.xml:147 `find#FacilityPlaces`, :196 `find#AssetPlaces`) and says in the seed that
a map shows them when it asks by ID. Nothing asks. The framework reads record-layer features in `get#EffectiveConfig`
unless told not to (mr-moqui/runtime/components/base/framework/service/org/moqui/maps/MapConfig.js:1094-1100), and
`map-view` takes `layers` and a `config-transition`. So a Maintenance "Equipment map" or a Warehouse "Sites" tab is a
screen with one widget and one transition. BOSS today opens a map for one record at a time through Shared/LocalMap.xml.

**D-13, postal lookup (M, M).** The lookup service is general (country and code in; matches with place name and two
administrative names out) and open to any signed-in user. Six BOSS forms and three Marble forms ask for city, state
and postal code by hand. A shared transition plus a form hook (on postal code change, fill empty city and state) covers
them. It gives nothing on a server with no Geo postal data imported, so it must fail quietly. M because of the shared
form behaviour, which A1 (widgets) may also touch.

**D-7, inventory work datasets (S each, M).** The five documents of feed `MantleInventoryData` share one index and
each carries `ownerPartyId` for the organization row filter; only the asset document has a dataset. Order-item demand
(requiredByDate, promised date), material consumed and output produced are what Purchasing and Manufacturing reports
would start from. Not checked: that each document's fields suit a dataset without a field default or lookup.

**D-9, topic listings (S, M).** `topics.py` compares the topics seeded, the topic names in code and the
`notification-topic` lines of the app roots. 22 topics are sent and listed under no app: BillApproval, BillHoldRelease,
BudgetOverride, PaymentRunApproval, PaymentValidation (Accounting); PurchaseAwardApproval, PurchaseSupplierApproval,
PurchaseOrderApproval, PurchaseRequestApproval (Purchasing); MilestoneApproval, MilestoneDecision (Projects);
MarketingPageReview (Marketing); OrderHighPriority (Sales or Customer Service); PeopleKioskBadgeDisabled,
PeopleKioskRefusals, PeopleMyKioskBadgeDisabled, PeoplePayrollConfigApproval (People); IdentityOperatorRequest (Admin);
CatalogImportResult (Products); InsightsBusinessAlert (Insights); BossDemoApproval, AccountSignIn. BOSS does give most of
them a link template (e.g. mr-boss/data/BossAccountingSetupData.xml:570-576), so the notices open the right record; they
just do not appear under the app in the Notifications panel's filter. The Purchasing approvals reach the Today list
through a `today-source` (mr-boss/screen/Purchasing.xml:62), which may be why nobody missed the line.

**D-10, call context (S each, M).** A `call-context` provider answers who a caller is and their open records
(contactList, recordList). The six that exist are 10 to 30 lines of service each. Accounting (the caller's unpaid
invoices, for collections calls), Purchasing (a supplier's open orders) and People (an employee's open cases) are the
plain candidates; Warehouse and Projects are weaker.

## 4. Inventory

Counts are by component; "BOSS" is mr-boss/screen roots and screens unless said.

| Tool | What it is | Used today | Not used |
| --- | --- | --- | --- |
| Business datasets (`report/*.json`, signal business) | A DataDocument admitted for reports with a row filter | Mantle 8 (sales 6, inventory 1, events 1); BOSS 14 (commerce 3, maintenance 3, marketing 2, people 3, service 2, admin 1) | Accounting, Purchasing, Manufacturing, Projects, Products: 0. Documents in feeds with no dataset: MantleSalesInvoice, MantleSalesInvoiceItem, 4 inventory work documents |
| Dashboards | Saved dashboards | Mantle 1; BOSS 6 (commerce, maintenance, marketing, people, sales, insights suite); tools 26 technical definitions | No dashboard for Customer Service (2 datasets, 1 alert), Accounting, Purchasing, Warehouse, Projects |
| Alerts | Alert templates | Mantle 1; BOSS 14 (commerce 3, maintenance 3, marketing 3, people 1, sales 2, service 1, admin 1) | Accounting, Purchasing, Warehouse, Projects, Manufacturing: 0 |
| Digests (`type` report) | Scheduled mail of dashboards | BOSS 3 (sales, marketing, insights) | Maintenance, People, Commerce |
| `report-embed` | A saved panel or dashboard in a screen | BOSS 5 (Sales 2, Insights 3) | Every other app |
| `report-panel` | Frame for a report panel | BOSS 1 (Accounting/Receivables/Invoices.xml:234) | Elsewhere |
| `dashboard` element | Number-card grid, not a report | BOSS 77 | n/a |
| Business events | Chart annotations from business commits | Mantle 4 event types, 5 emitters | Other flows |
| Drill record links | Row to record screen | 5 documents (Drill.js:20-26) | 8 or more dataset documents |
| Wall display and playlists | Shared-device display | Insights (mr-boss/screen/Insights.xml:41-53), Admin Devices | No shipped playlist; not looked for per app |
| CalcGrid | Spreadsheet over granted entities | Mounted in Insights (mr-boss/screen/Insights.xml:96); profiles sales, marketing, accounting seeded in Mantle and granted in BOSS (BossSetupSalesData.xml:37, BossSetupMarketingData.xml:629, BossAccountingSetupData.xml:599) | No profile for purchasing, inventory, people, maintenance |
| Comms provider hooks | App answers for Comms | Comms root 14 kinds; `call-context` 6 roots; `record-lookup` 5; `contact-card` 2; `inbox-source`, `meetings-source`, `record-link`, `home-source` 1 each (Comms) | `call-context` in Accounting, Purchasing, Projects, Warehouse, People, Manufacturing, Products |
| `chatter` | Record conversation | BOSS 48 | See Not checked |
| Notification topics | Seeded topics, sends, app listings | Mantle seeds 108; BOSS lists 99 lines; 78 Mantle topics have an email template, 29 approve and refuse services | 22 sent and unlisted; 1 seeded and never sent (ProcessTimePeriodPay) |
| Delivery ledger | Outbound email and SMS with status | Email: 8 transactional sources and Marketing; SMS: Marketing only | Texts for transactional sources |
| Email templates | Seeded templates | 29 across Mantle and BOSS | Store notice types are bound per store in demo data only (mr-boss/data/demo/14CommerceStores.xml:37-49) |
| Video call links | Call link on a scheduled thing | Calendar events, interviews, webinars (Commons/Calendar/EventDetail.xml:562, People/Staffing/ApplicantDetail.xml:320, Marketing/Events/RegistrationSetup.xml:200) | Not looked for elsewhere |
| Framework comms services with 0 app callers | Queues, IVR, recordings, transcripts, room boards, whiteboards, scheduled and rich chat, suggestions, menu links, SMS rooms | Framework Comms screens only | BOSS, Mantle |
| Map adapters | Record to place | Mantle 5 (postalAddress, party, facility, asset, transactionAddress), mr-mantle/data/10-seed/MapPlaces.xml:7-23 | n/a |
| Local-map dialog | Map of one record | Mounted under 12 BOSS apps through Shared/LocalMap.xml | Projects, Products, Insights |
| `map-view` | Map widget, many records | Gallery 1, tools Maps 2 | BOSS, Marble, PASS: 0 |
| Record layers | Facilities, assets as map layers | Seeded in Mantle | Asked for by no screen |
| Postal lookup, place search | Code to place; geocoder | Maps tools | App address forms |
| Live location guest share | Share a record's live position | Maintenance work orders (mr-boss/screen/Maintenance/WorkOrders/ShareLocation.xml:56-89) | Deliveries (waiting, see 6) |

## 5. Bigger, not easy

- A queue or IVR for Customer Service calls: the framework services have no app caller; it needs a design for agents, hours and case creation.
- Notices for opportunity or lead assignment, late customer shipments and ledger events: sibling topics exist (SupportCaseAssigned, PurchaseLateReceipt) but each needs new sending code in Mantle.
- CalcGrid profiles for purchasing, inventory and people: each is authorization data plus an organization filter per entity, and payroll rules for people.
- Datasets from the search-feed documents (MantleShipment, MantleProject, MantleTask, MantleRequest, MantlePayment): they are search documents, and each needs an organization field and admission review.
- "Add to my dashboard" from any list, generic pivot and graph, alerts to a chat room: on Insights' later list (mr-boss/plan/impl-insights.md:3354-3393).
- Live location for deliveries: refused until warehouse trips give a delivery its driver (mr-mantle/service/mantle/other/LocationShareServices.xml:27).
- Address search (geocoder) as you type in address forms: more than the postal prefill of D-13.

## 6. Checked and left alone

- Local-map coverage and its "Not yet" list (other InvoiceDetail mounts, a PO's ship-to, Warehouse receipt and transfer details, Products' Supplier360, Insights record mounts): planned, mr-boss/plan/design-crosscut.md §3.32 (from :2282).
- BOSS registers no `MapRoute` rows and uses its own MapLinks.js: deliberate, same section.
- Push notifications: `pushNotifications` is set on no topic, but empty means on for the notifications inbox; not a gap.
- Seeded but never sent topics: only ProcessTimePeriodPay (mr-mantle/data/15-seed-initial/ServicesAndJobs.xml) and the framework's WebServletError; nothing to join.
- App Home number cards against shipped dashboards: C2-12 of the redundancy review; D-2 only adds the embed.
- Shipment shipped and delivered emails: built in Mantle (mr-mantle/service/Shipment.secas.xml:17-24, `send#ShipmentStoreEmail`); mr-boss/plan/ss-inventory.md:932-933 decides the Warehouse mounts send no shipment email by hand.
- CalcGrid accounting profile: seeded with "No grant is here" (mr-mantle/data/10-seed/Accounting.xml:290-301) and granted by BOSS (BossAccountingSetupData.xml:599-611).
- Video call links on interviews, webinars and calendar events: built, as the crosscut table plans (design-crosscut.md:513, :516).
- Public or anonymous dashboard links: deferred on purpose (mr-moqui/plans/Future-Plans.md, Monitoring).
- Wall displays: built in Insights with Admin's device registration; no app-specific gap found.

## 7. Not checked

- Monitor's business operations (which Mantle jobs and flows emit spans or metrics) and agent eval sets for BOSS agents.
- `chatter` coverage: 70 of 121 `*Detail.xml` and `*360.xml` files in mr-boss/screen have no direct chatter or Conversation reference, but many are thin mounts of Shared screens; not resolved file by file.
- Click to call from phone numbers shown on records; `call-target` is declared once (mr-boss/screen/Comms.xml:77).
- Composer suggestions, room menu links, whiteboards, recordings and transcripts on records, voicemail to case, shared team mail accounts.
- mr-moqui/plans/ui-review-dashboards.md, ui-review-basic-comms.md, Remaining-Work.md "Monitoring", and plans/archive/*; mr-boss/plan/design-drawers-commons.md and impl-drawers-commons.md beyond grep hits.
- Mantle report and summary services that could be catalog entries or service-source panels (left to C1 and C2).
- mr-marble and mr-pass beyond the greps named above (no report-embed, map-view or call-context found in either).
- Whether any of the 22 unlisted topics is left out on purpose; no comment in the app roots says so.
- Email template count (29) is approximate.
