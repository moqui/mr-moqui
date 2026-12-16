# C1. Mantle logic that no app exposes: money and goods

Part C1 of the big easy wins review. Read only; nothing in any repository was changed. Paths are relative to
`/home/user/src`. Scripts are in `/home/user/scripts/C1/`.

## 1. Summary

- Surveyed the Mantle areas account, ledger, order, product, facility, shipment, edi, ext and other (1,751
  services in 124 files) against BOSS, Marble and PASS, starting from the usage scan and four lead scripts.
- 15 wins: 3 of high value, 8 medium, 4 low; 11 are effort S and 4 are effort M.
- The three richest seams: services BOSS already authorizes in its seed data but never calls (auto-apply, due
  schedule); services added to Mantle for Marble's later releases after BOSS was built (year close, stock status,
  un-ship, bank-line payment, bank files); and items in an `impl-<app>.md` "Later" section whose Mantle half exists.
- 7 wins are unplanned anywhere in `mr-boss/plan`; 6 are planned or known gaps; 2 are partly planned.
- Most of the "no app caller" count in the scan is not a gap: parameter interfaces, gateway adapters called by
  configured name, pipeline steps behind jobs and SECAs, test gateways and legacy services (section 6).
- No win rests on an entity the data model review retires (checked against `Accounting.md`, `Order.md`, `Product.md`).

## 2. Wins

Effort: S = a day or less, M = up to a week. Value: H, M, L. "Authz row" = a BOSS seed row that already lets the app's
users run the service.

| ID | Win | Built (evidence) | Missing where (evidence) | The work | Effort | Value | Plan |
|---|---|---|---|---|---|---|---|
| C1-1 | Hold, release or quarantine stock from BOSS Warehouse | `mr-mantle/service/mantle/shipment/WarehouseTaskServices.xml:264` `change#StockStatus`, `:337` `change#StockStatuses` (STOCK_ADJUST, reason, operation key, re-reserves); spec `mr-mantle/test/shipment/StockStatus.spec.js`; Marble calls it at `mr-marble/screen/SimpleScreens/Asset/Asset/FindAsset.xml:53-55` and `AssetDetail.xml:22,35` | `mr-boss/screen/Warehouse/Home.xml:223-226` shows a "Stock lines on hold" card linking to `Inventory/Assets?statusId=AstOnHold`, but `mr-boss/screen/Warehouse/Inventory/Assets.xml:122-196` offers only "Relocate" and "Request a count", and `Inventory/AssetDetail.xml:24-26` has only `storeMetadata` | Add a row-selection action "Change status" on Assets (calls `change#StockStatuses`) and the same dialog on AssetDetail; one authz row | S | H | Unplanned. grep `StockStatus` in `mr-boss/plan/*.md`: none. `design-warehouse.md:478` says a hold release "uses its guarded business action"; only `mr-marble/plan/impl-stock.md:17-20` names the service |
| C1-2 | Apply a payment to the oldest open invoices in one step | `mr-mantle/service/mantle/account/PaymentServices.xml:3380` `preview#PaymentAutoApplication`, `:1401` `autoApply#Payment`; `PaymentSettlement.js:714` `previewAuto`, `:754` `autoApply`; specs `mr-mantle/test/account/AccountingSettlement.spec.js`, `InvoicePaymentMisc.spec.js`. Authz row exists: `mr-boss/data/BossAccountingSetupData.xml:157` | `mr-boss/screen/Accounting/Payments/PaymentDetail/Applications.xml` (159 lines): only `previewPaymentUnapply` (:25), "Release applications" (:56) and a link "Allocate in the workbench" (:91-95) | Add a preview transition and a confirm dialog "Apply to oldest" on Applications, in the pattern of the unapply review already there | S | H | Planned, known gap. `mr-boss/plan/usl-inventory.md:210` "(no screen calls it)", `:332` "(no screen calls it yet)"; `impl-accounting.md:431` |
| C1-3 | Record a bank fee or unexpected receipt straight from an unmatched bank line | `mr-mantle/service/mantle/account/ReconciliationServices.xml:350` `create#TransPayment` (creates the payment and reconciles the line); Marble `mr-marble/screen/SimpleScreens/Party/PaymentMethod/PaymentMethodTrans/CreatePayment.xml:23` | `mr-boss/screen/Accounting/Banking/UnmatchedTransactions.xml:34-58` (apply rules, find lines only); `ReconciliationDetail.xml:30-99` (clear, unclear, match, exclude, store, finish) | A reviewed dialog on the unmatched line (type, party, account), calling the service; an `ironstone` wrapper if the review must be retained | M | H | Planned. `mr-boss/plan/impl-accounting.md:1497-1503` (§7 Later, Banking) names `create#TransPayment` |
| C1-4 | Close a fiscal year in one action | `mr-mantle/service/mantle/ledger/CloseServices.xml:220` `close#Year` (each open period in order, stops at the first refusal, FISCAL_CLOSE); Marble `mr-marble/screen/SimpleScreens/Accounting/TimePeriod/EditTimePeriod.xml:52` | `mr-boss/screen/Accounting/PeriodClose/PeriodCloseDetail.xml:28` calls only `close#Period`; `PeriodClose/Periods.xml:27-37` only generates periods | On PeriodCloseDetail for a fiscal-year period, a "Close the year" dialog (reason, net income account) and a result list of periods closed and the refusal | S | M | Unplanned in BOSS. grep `close#Year` and `closeYear` over `mr-boss/plan`, `mr-mantle/plan`, `mr-moqui/plans`: none; only `mr-marble/plan/impl-r2-writes.md:27,36,94` |
| C1-5 | Show the installment schedule and the prompt-payment discount on an invoice and a bill | `mr-mantle/service/mantle/account/InvoiceServices.xml:5229` `get#InvoiceDueSchedule` (scheduleRows, discountAvailable, discountDateText) over `PaymentTerms.js:329`; rows written by `mr-mantle/service/AccountingInvoice.secas.xml:103-124`. Authz row: `mr-boss/data/BossAccountingSetupData.xml:149` | `mr-boss/screen/Accounting/Receivables/InvoiceDetail/Overview.xml:56-58` and `Payables/BillDetail/Overview.xml:69-76` show one "Due" date and the term name | Call the service in each Overview's actions; a small schedule table and a "discount until" line | S | M | Partly planned. `mr-boss/plan/impl-accounting.md:2080` says the schedule is "read by `get#InvoiceDueSchedule`" and `:556` uses it in the workbench; grep `InvoiceDueSchedule` in `usl-inventory.md`, `design-accounting.md`: no row for the detail screens |
| C1-6 | Un-ship or un-deliver a shipment made in error | `mr-mantle/service/mantle/shipment/WarehouseTaskServices.xml:3531` `unship#Shipment` (SHIPMENT_UNSHIP, reason, operation key); spec `mr-mantle/test/shipment/ShipmentUnship.spec.js`; permission seeded `mr-mantle/data/10-seed/InventoryAndQuality.xml:120-122`; Marble groups hold it `mr-marble/data/ZmeMarbleErpSetupGroupsData.xml:364,485` | No "unship" in `mr-boss/screen`, `mr-boss/service` or `mr-boss/template` (grep); `mr-boss/screen/Shared/ShipmentDetail.xml:57-79` has no such transition; `Warehouse/Shipping/Pack.xml:23-33` only reopens a package before shipping; no BOSS group holds SHIPMENT_UNSHIP | A transition and reason dialog on Shared/ShipmentDetail; grant the permission to the warehouse manager group; one authz row | S | M | Unplanned. grep `unship`, `SHIPMENT_UNSHIP` in `mr-boss/plan` and `mr-boss/data`: none |
| C1-7 | List EDI documents sent with no acknowledgment, or stuck in sending | `mr-mantle/service/mantle/edi/EdiServices.xml:264` `find#OverdueAcknowledgments` (overdueList, stuckList; `X12.js` `overdue`); described in `mr-mantle/plan/payments-shipping-edi.md:1197,1275` | No caller in any component (grep). `mr-boss/screen/Commerce/Integrations/IntegrationDetail.xml:215-249` lists only rejected and quarantined documents (`mr-mantle/service/mantle/product/StoreChannels.js:80`, `:430-438`) | A second list on IntegrationDetail, or two more statuses in the StoreChannels exception read; optionally a count on the Integrations list | S | M | Unplanned in BOSS. grep `OverdueAcknowledgments` in `usl-inventory.md`, `impl-commerce.md`: none. The Mantle plan describes the service only |
| C1-8 | Show how full each warehouse location is | `mr-mantle/service/mantle/facility/PutawayServices.xml:130` `get#Capacity` (capacity, occupied, incoming, remaining, unmeasured) | `mr-boss/screen/Shared/FacilityDetail/Locations.xml:355` shows the capacity as a plain number; nothing reads occupancy | An "Occupied / remaining" column on Locations (S); the planned Capacity screen is M | S | M | Planned. `mr-boss/plan/usl-inventory.md:2252` "(the Capacity screen is impl-warehouse §7)"; `impl-warehouse.md:519` |
| C1-9 | Check the ship-to address when the order is taken, not at the packing bench | `mr-mantle/service/mantle/shipment/CarrierServices.xml:200` `validate#PostalAddress` (takes orderId, shipmentId or partyId). Marble offers it on `mr-marble/screen/SimpleScreens/Order/OrderDetail.xml:177,1258` | BOSS reaches it only from `mr-boss/template/WarehouseShipParts.xml:22-36` (used by `Warehouse/Shipping/Ship.xml:28,185`); the Sales order has no check | A "Check address" action beside the ship-to on the Sales order detail, reusing the Ship part's result panel | S | M | Partly planned. `mr-boss/plan/usl-inventory.md:1710` designs it for Carriers, Ship and Shop checkout, not the Sales order |
| C1-10 | Send payment files and positive pay to the bank, and cancel a file, from BOSS | `mr-mantle/service/mantle/account/PaymentMethodServices.xml:829` `produce#PaymentMethodFileSystemMessage`, `:776` `cancel#PaymentMethodFile`; `mr-mantle/service/mantle/ext/account/PositivePayServices.xml:132` `send#PositivePayJob`; Marble `mr-marble/screen/SimpleScreens/Party/PaymentMethod/PaymentMethodFiles.xml:39-44` | `mr-boss/screen/Accounting/Payables/PaymentRunDetail.xml:80-86,243-246` only generates and downloads a run's file | A "Bank files" box on BankAccountDetail: list, generate positive pay, send, cancel, download | M | M | Planned. `mr-boss/plan/impl-accounting.md:1499` (§7, "BankAccountDetail's bank files box"). `mr-moqui/plans/archive/data-model-review/Accounting.md:371` keeps PaymentMethodFile |
| C1-11 | Fetch exchange-rate proposals every day without a person | `mr-mantle/service/mantle/ledger/CurrencyServices.xml:219` `refresh#Rates` (provider fetch; proposals still need a finance user's acceptance) | Only the manual "Fetch rates" at `mr-boss/screen/Accounting/Settings/Currencies.xml:43-48`; no seeded ServiceJob names it (`scripts/C1/jobs.py`) | A job service that runs `refresh#Rates` for each organization with a provider set (the service refuses a user without finance administration), plus a seed job | M | M | Unplanned as a job. `mr-boss/plan/impl-accounting.md:915` decides only that a fetch proposes and a person accepts |
| C1-12 | Edit a stored-value account, transfer between two, reverse a movement | `mr-mantle/service/mantle/account/FinancialAccountServices.xml`: `update#FinancialAccount`, `transfer#FinancialAccount`, `reverse#FinancialAccountTrans` (19 of its 25 services have no app caller) | `mr-boss/screen/Accounting/Banking/FinancialAccountDetail.xml:29-54` has deposit, withdraw and adjust only | Three dialogs on FinancialAccountDetail | M | L | Planned. `mr-boss/plan/usl-inventory.md:91` "(not built; FinancialAccountDetail edits no account header)", `:97-98` "(§7: financial account transfer and reversal)" |
| C1-13 | See which store notices were not delivered, in one list | `mr-mantle/service/mantle/order/StoreOperationsServices.xml:367` `find#StoreDeliveries` (`StoreOperations.js:566`) | No caller. `mr-boss/screen/Commerce/Orders/Orders.xml:82` has only a "Notice not delivered" filter on orders | A list on the Commerce store operations screen | S | L | Planned, known. `mr-boss/plan/impl-commerce.md:1957` "(no screen uses it yet)" |
| C1-14 | Validate a whole address list at once | `mr-mantle/service/mantle/shipment/CarrierServices.xml:293` `validate#PostalAddressBulk` | No caller (grep); `mr-boss/plan/usl-inventory.md:1711` has both columns blank | A row-selection action on a shipment or customer address list; depends on a connected carrier gateway | S | L | Unplanned (blank inventory row) |
| C1-15 | Preview a cost roll-up for many products after a price change | `mr-mantle/service/mantle/product/CostServices.xml:261` `preview#ProductCostRollups` (`Costs.js:1106` `previewMany`) | `mr-boss/screen/Shared/CostRollup.xml:37,50,61` rolls up one product at a time; no caller of the plural (grep). No spec names it, so it is built but not tested | A row-selection "Preview roll-up" on Shared/StandardCosts with a result table; add a spec | S | L | Unplanned. grep `ProductCostRollups`, `previewMany` in `mr-boss/plan`, `mr-mantle/plan`, `mr-marble/plan`: none |

## 3. Details

**C1-1 Stock status.** BOSS already counts and lists stock on hold (`mr-boss/screen/Warehouse/Home.xml:223-226`) but
gives the user no way to put stock on hold or let it go. The BOSS inventory service says why the detail screen has no
edit: "Quantity, location, status, owner and cost have no edit here: they change by their guarded tasks"
(`mr-boss/service/ironstone/warehouse/InventoryServices.xml:117-120`). The guarded task for status now exists
(`change#StockStatus`, `WarehouseTaskServices.xml:264`): it checks STOCK_ADJUST, takes a reason and an operation key,
and re-reserves. It was added for Marble (`mr-marble/plan/impl-stock.md:17-20`) after the BOSS Warehouse build. The
Assets list already has a row-selection block (`Assets.xml:122-196`), so the work is one more action there and one
dialog on AssetDetail. A user gains: quality and warehouse staff can quarantine a damaged lot and release it without
leaving BOSS.

**C1-2 Auto-apply.** The service pair is a retained review (preview, then confirm) that applies an unapplied payment
to the party's open invoices, oldest due first. BOSS seed data authorizes both services for Accounting users
(`BossAccountingSetupData.xml:157`) and the inventory plan records twice that no screen calls them
(`usl-inventory.md:210`, `:332`). The Applications tab today sends the user to the allocation workbench
(`Applications.xml:91-95`), which is the right tool for a split but slow for the common case. A user gains: one click
and one confirmation to settle a customer's payment against their oldest invoices.

**C1-3 Bank-line payment.** Reconciliation in BOSS can match a bank line to an existing payment or exclude it. A line
with no payment behind it (a bank fee, interest, a receipt nobody recorded) needs a payment made elsewhere first.
`create#TransPayment` creates the payment and reconciles the line in one call and checks bank access. The BOSS plan
lists it as a later item (`impl-accounting.md:1497-1503`). It is M because the plan asks for a reviewed dialog. A user
gains: the reconciliation finishes on the reconciliation screen.

**C1-4 Year close.** `close#Year` closes each open period of the year in order, each in its own transaction, and
reports the periods closed and the first refusal (`CloseServices.xml:220-236`). BOSS closes one period per visit to
PeriodCloseDetail (`PeriodCloseDetail.xml:28`). The same permission and reason apply, so the BOSS work is a dialog and
a result list. A user gains: year end is one reviewed action in place of one visit per month, quarter and year.

**C1-10 Bank files.** Mantle makes NACHA and positive pay files, sends them as system messages and cancels them.
BOSS shows a run's file for download only. The plan places the box on BankAccountDetail. It is M because sending needs
the bank connection's state shown and a cancel review.

**C1-11 Rate proposals job.** The fetch is safe to automate because it only proposes; acceptance stays with a person
(`impl-accounting.md:915`). `refresh#Rates` runs with no transaction and refuses a user without finance
administration, so a job needs a small wrapper that picks the organizations with a provider and runs as a service
user. That wrapper is the reason for M.

**C1-12 Financial accounts.** The services are at `FinancialAccountServices.xml:208` (update), `:502` (transfer) and
`:550` (reverse). The data model review keeps FinancialAccount as in real use
(`mr-moqui/plans/archive/data-model-review/Accounting.md:365-374`). Value is low because BOSS already covers the daily
movements; M because the plan asks for a reviewed transfer and reversal, not a bare call.

## 4. Inventory

Counts are "services / with no app caller" from `usage-scan.json` (text matches; each candidate above was confirmed
by grep). "App" means a BOSS, Marble or PASS screen, service or template.

| Service file (area) | Count | Used by | Not used by, and why |
|---|---|---|---|
| account/PaymentServices | 114 / 57 | BOSS Accounting Payments, Banking; PASS Billing | The 57: `define#` interfaces, gateway interfaces, review plumbing, SECA targets, two deprecated capture services, one migration service; real gap is C1-2 |
| account/InvoiceServices | 89 / 28 | BOSS Receivables, Payables; PASS Billing, Supplier | Mostly internal steps; real gap is C1-5; `send#SalesInvoicePastDueEmails` is legacy (BOSS uses Dunning) |
| account/ReconciliationServices | 30 / 8 | BOSS Banking | C1-3; `preview#CsvStatement` is a known later item |
| account/PaymentMethodServices, PaymentRunServices | 21 / 10, 18 / 8 | BOSS Payables payment runs | C1-10 |
| account/FinancialAccountServices | 25 / 19 | BOSS FinancialAccountDetail (movements) | C1-12 |
| account/PaymentTestServices, order/OrderTestServices | 31 / 23, 2 / 2 | seeded test gateway config | Test only |
| ledger/CloseServices, CurrencyServices | 8 / 1, 13 / 3 | BOSS PeriodClose, Settings | C1-4, C1-11 |
| ledger/LedgerServices | 32 / 19 | BOSS Journals, reports | Posting primitives; `move#AcctgTransEntry` kept out on purpose |
| order/OrderServices | 71 / 35 | BOSS Sales, Purchasing; PASS Shop | Legacy bulk and part services (`change#OrderPartsStatus`, `merge#OrderItems`, `reject#OrderPart`: blank rows at `usl-inventory.md:1156,1179,1202`) |
| order/StoreOperationsServices | 22 / 4 | BOSS Commerce | C1-13 |
| order/ReturnServices | 40 / 16 | BOSS Sales returns | Whole-shipment return and resell are REST only (section 5) |
| product/AssetServices | 45 / 30 | BOSS Warehouse through WarehouseTaskServices | Legacy reservation and receive primitives |
| product/CostServices | 18 / 5 | BOSS Shared/StandardCosts, CostRollup, CostHistory | C1-15; the rest are interfaces |
| product/ProductImportServices | 15 / 13 | BOSS Products import through CatalogImport | Internal adapters |
| product/SubscriptionServices | 14 / 14 | SECA, `expire_SubscriptionAccess` job, Shop renewals | Headless by design |
| product/QualityServices, ShopCatalogServices, order/SourcingServices | 14 / 0, 14 / 0, 9 / 0 | BOSS, PASS | Fully reached |
| facility/PutawayServices | 4 / 1 | BOSS Warehouse putaway | C1-8 |
| shipment/WarehouseTaskServices | 63 / 8 | BOSS Warehouse | C1-1, C1-6; the rest are job and webhook drivers |
| shipment/CarrierServices | 24 / 18 | BOSS Ship, Carriers | Gateway interfaces; C1-9, C1-14 |
| edi/EdiServices | 18 / 18 | `send_EdiPendingDocuments` job, SystemMessage, three Edi SECAs | Pipeline steps; C1-7 |
| ext AuthorizeNet 19 / 19, PayTrace 12 / 12, Shippo 10 / 10, PositivePay 9 / 8 | — | called by the configured gateway or format name | Adapters, headless by design |
| ext GooglePartyServices | 3 / 3 | nothing | Superseded by the framework geocoder (its own description says so) |
| other/BudgetServices | 24 / 12 | BOSS Accounting Budgets, purchasing checks | Old budget reports replaced by BudgetVariance |
| other/TaxServices | 19 / 11 | BOSS Tax statements | `create#AllVendor1099MiscStatements` "Not used" (`usl-inventory.md:1266`) |
| Mantle REST (`mantle.rest.xml`, 289 services) | n/a | Marble notice counts only | Legacy services, ADMIN only; left to part B |

Seeded jobs in scope (`scripts/C1/jobs.py`): 21 active, among them `run_MatchReevaluation`, `notify_LateReceipts`,
`send_EdiPendingDocuments`, `generate_RecurringInvoices`, `create_RecurringOrders`, `expire_PurchaseAgreements`,
`run_ScheduledSupplyPlans`, `recalculate_GlAccountOrgSummaries`. Paused by seed: `poll_PaymentGatewayDetails`,
`retry_PayTraceEnhancedData`, `finish_PendingLabelRequests`, `send_SalesInvoicePastDueEmails` and the demo bank jobs.

SECA coverage compared for sales against purchase: sales orders have a placed confirmation, approval and recurrence
rules; purchase orders have pre-approval, revision approval and match rules; shipments have store notices only.

## 5. Bigger, not easy

- Shipped and delivered notices for Sales orders with no store: `mr-mantle/service/Shipment.secas.xml:17-26` calls
  `send#ShipmentStoreEmail`, which returns when there is no store (`ShipmentServices.xml:2439-2444`); needs a template.
- An EDI profile and connection setup screen (EdiProfile, EdiProfileDocument, EdiProfileCode, EdiConnection);
  `mr-boss/screen/Commerce/Integrations/IntegrationDetail.xml:154` leaves them to "the EDI administrator".
- Return or resell a whole shipment (`ReturnServices` `return#Shipment`, `resell#Shipment`): REST only, legacy style.
- Re-reserve after a stock adjustment (impl-warehouse §7, F160); `reReserve#Assets` exists but carries TODOs.
- Reversing depreciation runs and landed cost; the unmatched-bills queue (impl-accounting §7).
- The full Capacity screen behind C1-8 and a bank connection status view behind C1-10.

## 6. Checked and left alone

- `PaymentRunServices.get#RunFile`: BOSS calls `generate#RunFile`, which returns the same file when asked again.
- `approve#` and `refuse#PaymentValidationNotice`: wired as notification actions
  (`mr-mantle/data/15-seed-initial/Accounting.xml:67-75`).
- `get#PaymentRefundSummary`, `get#PaymentGatewayActions`, `get#SalesWorkSummary`, `check#Budget`,
  `refund#OrderPayment`, `release#ShipmentDraftInvoice`: reached indirectly (JS modules, `get#SalesHome`, SECAs).
- `LedgerServices.move#AcctgTransEntry`: deliberate (`impl-accounting.md:1106`; replaced by `move#DraftLine`).
- `run#BudgetExpenseReport`, `run#BudgetExpenseDetailReport`, `release#Commitment`: "Not used" by decision
  (`usl-inventory.md:1249-1250`, `:1284`).
- Check printing and check numbers: BOSS has them through `get#PaymentOutput`; `get#PaymentCheckInfo` is legacy.
- Reservation moves (`move#AssetReservation`, `displace#AssetReservations`): deliberate; BOSS states reservations
  change only through order and pick flows (`mr-boss/screen/Warehouse/Inventory/AssetDetail/Reservations.xml` header).
- `get#FacilityLocationBlockers`: `close#FacilityLocation` names the same blockers (`usl-inventory.md:2210`).
- `create#ShipmentAutoPackages`: deliberate (impl-warehouse §7, F299). Product clone and bulk actions: BOSS has its own.
- Paused jobs: paused on purpose until a gateway or carrier is connected, and an operator can resume them on
  `mr-boss/screen/Admin/Operations/JobDetail.xml` (framework `saveJob`, field `paused`). Nothing resumes
  `finish_PendingLabelRequests` when a Shippo connection is activated; that is a default, not a missing join.
- PayrollServices (humanres): legacy payroll, "kept for its specs and history" (`usl-inventory.md:476-499`); part C2.
- PaymentTestServices, OrderTestServices, TestGatewayServices: test only. AuthorizeNet, PayTrace, Shippo, positive pay
  bank formats: adapters called by configured name. EdiServices internals: pipeline steps; retry is reached through
  `StoreChannelServices.retry#StoreMessages`.
- Retired entities (BillingAccount, GlReconciliation, GiftCard; `archive/data-model-review/Accounting.md:365-374`): nothing
  proposed on them. PaymentMethodFile, FinancialAccount and InvoiceDueSchedule are kept by that review.
- Redundancy theme 3 topics (aging, order totals, unit conversion, available stock and the rest): not repeated.
- MapPlaceServices and report datasets: part D. Agent exposure of any of the above: part B.

## 7. Not checked

- `impl-sales.md`, `impl-products.md`, `impl-manufacturing.md` and `impl-commerce.md` "Later" sections were searched
  for named services only, not read through; more planned deferrals with an existing Mantle half may be there.
- PASS Shop, Billing and Supplier screens were checked by grep for each candidate, not read screen by screen.
- `Planning.txt`, `ServicePlanning.txt`, and `archive/data-model-review/Mechanical.md` and `Unwritten-Legacy.md` were not read.
- Order group services (`add#OrderGroupAdjustment`, `get#OrderGroupInfo`), `send#DropShipPurchaseOrder` and
  `preview#StoreAdoption` were not traced to a caller.
- No service was run; "tested" means a spec file names it. C1-15 has no spec.
- Whether each BOSS dialog proposed here needs an `ironstone` wrapper for a retained review was judged from the
  neighbouring screens, not designed.
