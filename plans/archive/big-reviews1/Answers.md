# Group 2: one question answered several ways, and services that quietly do the wrong thing

Read on 2026-12-16 at mr-moqui 7d210c1a9, mr-mantle 7fb38761, mr-boss de6f9674, mr-marble 06a33f02. Nothing was run; every verdict
is from reading code. Paths: `M/` = runtime/components/addon/mr-mantle/service/mantle/, `B/` = .../mr-boss/service/ironstone/,
`BS/` = .../mr-boss/screen/, `MS/` = .../mr-marble/screen/SimpleScreens/. `R-` = Redundancy review, `G-` = Gotcha review (both use
B2-n for different findings).

## The main result: the "service to keep" is often not ready

| Question | Named keeper | Right for each caller today? |
|---|---|---|
| Receivables aging | `run#Aging` | Books, due schedule, zone, credit memos: yes. Missing for Marble: more than one organization, unapplied payments column, all-party invoice detail, unapproved bills |
| Overdue by customer | `Aging.pastDue` | Yes (Credit and Dunning use it). Needs a list service around it |
| Sales summary | `get#SalesOrderSummary` etc. | Organizations: yes. Currency: adds currencies when none is named |
| Order line and totals | `get#OrderItemTotal` | No: rounds every line to a literal 2 decimals (wrong for JPY and KWD); no totals by kind |
| Unit conversion | `convert#Uom` | Amount right; no factor, row id, or null for none, which callers need |
| Customer email | `get#PrimaryEmailAddress` | No: ignores every address that is not EmailPrimary; picks among several in no order |
| Available to promise | `get#AvailableInventory` | Use `get#AvailableForOrder` instead: it already takes the order part |
| Below minimum | `get#ProductStockTotals` | Right figures, but one product, facility and owner a call; a list needs a bulk read |
| Holidays | `work/BusinessTime.js` | No: it is the one that ignores holiday calendars. `humanres/Schedules.holidaysOf` is the better base |
| Receipt progress | `PurchaseReceipts.js` | No: purchases only, by order line. Warehouse receives returns and transfers too |
| Invoice print | `get#InvoiceOutput` | No time detail; and the two prints do not differ as claimed |
| Past stock value | `run#InventoryValuation` | Yes for value by product; it has no asset-level rows |
| Invoice reconciliation | `run#InvoiceReconciliation` | Yes |

**Specs to write first** (the change moves a number or an address and nothing pins it): R-C1-1, R-C1-2, R-C1-7, R-C1-9 (Marble),
R-C1-12 (asset valuation), R-B1-4, R-B1-5, R-B1-6, R-B2-7, R-B2-19, G-B2-1.

---

# Redundancy review

## R-C1-1 Aging in Marble: STANDS (and there is one more copy)
- **Evidence.** `MS/Accounting/Reports/ArAgingSummary.xml`: default `invoiceDate`, session zone, `trunc(days/period)+1`, one row a
  party across currencies and organizations, unsigned. `MS/.../InvoiceAgingDetail.xml`: same rule per row. `FindInvoice.xml:475-495`:
  invoice date without `+1`, over the page's rows only. Keeper: `M/ledger/Aging.js:36-41, 48-80, 100-250`.
- **Missed by the review:** `MS/Accounting/Invoice/Aging.xml:51` over the view `InvoiceOrgAgingSummary`
  (`mr-mantle/entity/account/InvoiceViews.xml:474`): the database's CURRENT_DATE, by status. Its header says it is deliberately an
  operational report that includes `InvoiceReceived`.
- The Dec 14 data model work put all of these on the organization's book (`direction`, `InvoiceOrganization`), so the book is now
  right in each; the aging rules still differ.
- **Failure.** The same organization and day shows different totals in Marble and BOSS. An invoice due today is "1-30 days" in
  Marble and "Current" in BOSS. USD and EUR are added together.
- **Is the keeper right?** Yes for book, currency (rows and totals by currency), due schedule, organization zone, credit memos and
  payroll masking. It does not offer: more than one organization a run (`ORGANIZATION_REQUIRED`); unapplied payments and net balance
  (Marble's `unappliedTotal`, `balanceDue`); invoice rows without a party, or more than 500; bills not yet approved. It uses the
  invoice's status now, not on the day (Marble too). It needs AR/AP or report read, which Marble's reports do not ask.
  `invoiceType` must be lower case `payable`; Marble passes `Payable`, which would silently answer receivables.
- **Fix.** (1) Now, S: stop passing the user's date. `BS/Accounting/Reports/Aging.xml:32` and `B/accounting/Home.js:50` (`lib.today()`,
  user zone, `AccountingLib.js:7`) make `run#Aging` refuse with AS_OF_FUTURE for a user east of the organization; leave `asOfDate` empty
  and show the one returned. (2) Add to `run#Aging`: `unappliedTotal` by party and currency, and paged invoice rows without a party.
  (3) Port ArAgingSummary and InvoiceAgingDetail through `mr-marble/template/account/LedgerReports.js` `run`, with an organization
  choice, as TrialBalance was. (4) Remove FindInvoice's page-only card or feed it from `totals`. (5) Keep Invoice/Aging as the
  operational list, renamed, or drop it.
- **Specs.** `mr-mantle/test/account/AccountingRecurringAging.spec.js:249-310` covers past day, over-120 bucket and refusals. Missing:
  two currencies, a credit memo, an installment split over buckets, a user ahead of the organization's zone. No Marble regression spec.
- **Size** L (step 1 is S). **Owner:** does Marble keep "age by invoice date"? Recommend no.

## R-C1-2 Collections work list: STANDS
- **Evidence.** `B/accounting/Collections.js:37-57` reads `CollectionOverdueSummary` with `dueDate < today` and sums whole `unpaidTotal`;
  own buckets `:21-22`; filters in JS after `GROUP_LIMIT` 1000 (`:126-130`). Dunning: `M/account/Collections.js:407-426`; credit:
  `M/account/Credit.js:95-110`; both `Aging.pastDue`. The Dec 14 change (487f4d73) added the book condition only.
- **Failure.** A customer with a late first installment whose invoice `dueDate` is later is dunned and fails the credit check but is not
  on the list. An invoice with no `dueDate` is never listed, though `pastDue` falls back to its accounting or invoice day. The overdue
  amount is the whole unpaid total. Past 1,000 groups the filters miss rows, but the screen does say it is incomplete.
- **Keeper right?** Yes. Credit memos stay out, as dunning has it (the memo's `toPartyId` is the organization).
- **Fix.** `find#CollectionWork` in `M/account/CollectionServices.xml`: the organization's open receivables that are not credit memos,
  where `dueDate` is past or null or an `InvoiceDueSchedule` row is past; `Aging.pastDue` in batches of 500; group by customer and
  currency; then collector, bucket, dispute and promise filters and paging. `Collections.js work()` only shapes rows. Keep the payroll
  mark condition. Keep the view: Credit still sums exposure from it.
- **Specs.** `mr-mantle/test/account/AccountingCollections.spec.js:374` proves the installment case for dunning and credit; extend it to
  the list first. BOSS: `test/Accounting/AccountingCollections.spec.js`.
- **Size** M. Do it before C1-1. See NEW-1: five more "overdue" rules.

## R-C1-6 Organization drop-down: PARTLY (cleanup)
- **Evidence.** `organizationOptions` is identical in Sales.js:150, Marketing.js:214, Maintenance.js:122, People.js:142; `withSelected` in
  Sales:436, Marketing:698, Maintenance:381, People:422. CS (`CustomerService.js:960-973`), Commerce (`:512`) and Purchasing (`:778`) filter
  labels in JS. Others exist: Admin.js `organizations`, warehouse/Facilities.js:532, manufacturing/Methods.js:21.
- **Review overstated.** The review's summary lists this under "limit then filter". These map every id, filter, then slice, so no row is
  dropped. The only difference is that three apps do not find an organization by its id.
- **Fix.** One `B/shared/Choices.js` with `organizationOptions(ids, term, limit)` and `withSelected`; delete the copies.
- **Size** S-M. Failure: none, cleanup. Do it with C-6, which needs the same helper.

## R-C1-7 Below minimum stock: STANDS; the proposed fix needs a bulk read
- **Evidence.** `B/purchasing/Replenishment.js:171-189` (ATP of AstAvailable assets of every owner, filter `:213` after `ruleLimit`);
  `B/warehouse/Inventory.js:615-652` (on hand of every status, JS numbers); `M/product/SupplyPlanning.js:428-450` (minimum as demand, netted).
- **Failure.** 12 on hand, 8 reserved, minimum 10: Purchasing says "Below minimum", Warehouse "At or above minimum". Quarantined stock
  counts in Warehouse. Another owner's stock in a shared facility counts in both.
- **Keeper.** `get#ProductStockTotals` (`M/product/AssetServices.xml:61-149`) takes one product, facility and owner and runs several
  queries; up to 500 rules would call it 500 times.
- **Fix.** `get#ReorderStates` in `M/facility/ReorderRuleServices.xml`: rules in, per rule ATP and on hand of the facility owner's
  stock in one grouped query, plus `belowMinimum` = ATP under minimum. Both screens call it; Purchasing applies `belowMinimum`
  before its cap. The plan stays as it is: it answers "must we order", not "are we low".
- **Specs.** None for either label (grep "Below minimum" finds only pick faces). Write first.
- **Size** M. **Owner:** is "below minimum" ATP or on hand? Recommend ATP, with on hand shown beside it.

## R-C1-9 Sales summaries: PARTLY (Marble stands; Commerce is right)
- **Evidence.** The open question is settled: `M/sales/SalesReportServices.xml:91` and `:267` filter by currency only when named, and the
  aggregation has no currency bucket, so it adds currencies. With none named, the organizations are all the user's
  (`SalesAnalysis.js:407-418`). `MS/Accounting/Reports/SalesSummary.xml:26-41` names neither; its top product and customer class calls
  do not pass even the chosen vendor. `BS/Sales/Reports/SalesSummary.xml:35` falls back to `'USD'`.
- **Failure.** Marble adds EUR and USD, and an intercompany sale to the outside sale. In BOSS, an organization with no accounting
  preference that sells in EUR sees zeros, with nothing said.
- **Fix.** In the three Mantle services return `currencyUomIds` found, and refuse a mix (or answer per currency); move BOSS's
  organization and base currency default into Mantle; Marble gains both fields; replace the `'USD'` fallback with the currency of the
  organization's orders, or ask. `B/commerce/Reporting.js` already does one call a currency and stays.
- **Specs.** Marble `SalesSummaryCharts.spec.js` is about charts; add a two-currency case to a Mantle spec first.
- **Size** M. **Owner:** refuse a mix, or a row per currency? Recommend per currency rows, one currency in charts.

## R-C1-11 "Open" status sets: PARTLY
- **Evidence.** The five-status case set is written 9 times (CS Cases.js:15, Customers.js:14, Orders.js:20, CustomerService.js:946,
  Configuration.js:106, Reporting.js:40; Mantle SupportCases.js:35, SupportPortal.js:36, Assignment.js:58), all identical. Two leave out
  ReqOnHold: `M/order/SalesPortal.js:459` and, not in the review, `M/party/ShopCustomer.js:299`.
- **Review overstated.** Neither outlier counts open cases. Both ask "is a cancellation request already open". The Support portal does
  include ReqOnHold. Returns and orders differ between apps for a reason (Warehouse waits for goods; Purchasing has not approved
  OrderPlaced), though the names do not say it.
- **Failure.** A buyer whose cancellation request is on hold is offered "request cancellation" again, if such a request can be put on
  hold (`CwfDefault` allows it for cases; not checked for `RqtOrderChange`).
- **Fix.** S: export `openCaseStatuses` from SupportCases.js and use it in the other ten. Rename the order and return sets for what they
  mean. No status-group entity.
- **Size** S.

## R-C1-12 Marble's other reports: STANDS
- **Evidence.** `MS/Accounting/Reports/InvoiceReconciliation.xml`: 10 entity-finds, three `calculate#AcctgTransTrialBalance`
  (`:293, :327, :367`). `AssetValuation.xml:24-37`: `AssetValuationSummary` through a day at current cost, session zone, no organization.
  Keepers `M/ledger/LedgerReportServices.xml:1091`, `M/product/InventoryReportServices.xml:336`.
- **Fixed part.** Reconciliation now reads the organization's own book (a85f84f4, f9324c75, e03c6ffa, Dec 14).
- **Failure.** After a revaluation, last month's inventory value changes in Marble and not in BOSS; every organization's stock is listed
  to any user who can open the screen.
- **Keeper right?** Reconciliation yes. Valuation is by product; Marble's list is by asset and facility, so a port loses those columns.
- **Fix.** Port Reconciliation through `LedgerReports.js run`. For valuation show `run#InventoryValuation` by product, and link to assets.
- **Specs.** Mantle `AccountingPeriodClose.spec.js`, `AccountingValuation.spec.js` cover the keepers; none for the Marble screens.
- **Size** M, after C1-1 (same pattern).

## R-C1-13 Receipt progress: mostly WRONG
- **Why.** "Ignores unit conversion": shipment sources, issuances and receipts are in the stock unit already
  (`M/order/OrderServices.xml:3593-3596`; `M/shipment/ShipmentServices.xml:578-583, 739-744`; since 6ed1ad33, 2026-10-31).
  `PurchaseReceipts.js` needs `factorOf` because it starts from order items. "Ignores held": Mantle's `remainingQuantity` is also
  expected less accepted and rejected (`PurchaseReceipts.js:214-224`); held is a separate column.
- **The keeper does not fit.** It handles purchase order lines only; Warehouse's list has customer returns and transfers
  (`B/warehouse/Receipts.js:14`).
- **What remains.** `progressOf` (`:82-104`) sums all products before `max(0, …)` (`:109`), so 5 extra of A hide 5 missing of B in the
  list's due; the detail is by product and right. JS numbers instead of decimals.
- **Fix.** In `progressOf`, keep sums by product and add each product's due. **Size** S. Do not merge the two.

## R-B1-4 Unit conversion: STANDS
- **Evidence.** `M/ledger/Currencies.js:24-61`, `M/product/PriceResolver.js:164-205`, `CostPolicy.js:55-85`, `MethodPolicy.js:90-118`,
  `M/order/OrderServices.xml:3592-3636`, and a sixth, `M/marketing/MarketingSegments.js:712-722` (JS numbers, no order: takes
  whichever active row comes first; a missing factor counts as 1). Framework: `base/framework/service/org/moqui/impl/BasicServices.xml:154`.
- **Corrections.** `convert#Uom` now breaks ties by `uomConversionId`; the review saw that only in the copies. Currencies'
  12-place rounding is deliberate (a stored rate compares equal) and must stay.
- **Failure.** Rare: only with two rates from the same moment, or an inverse rate where the 10 or 12 places matter.
- **Fix.** `get#UomConversionFactor` in BasicServices: `factor`, `uomConversionId`, `reverse`, `fromDate`, `offset`, all null when none.
  `convert#Uom` uses it. Callers keep their own refusal text, rounding and price steps. `effectiveDate` from the caller (Currencies
  uses the day's end in the user's zone; that should be the organization's, see `policy.lib.bookDay`).
- **Specs.** Framework `test/compare/Uom.spec.js` covers `convert#Uom` only. Add direct, inverse, tie, none first. Existing:
  AccountingCurrency, ProductPriceLists.
- **Size** M. Start with MarketingSegments and OrderServices.

## R-B1-5 Order totals: PARTLY
- **Evidence.** `M/order/ShopCheckout.js:321-331`, used as the amount due at `:435, :491, :963, :1186, :1332`; `ShopCart.js:338`;
  `SalesQuotes.js:745, :763`; `SalesQuoteIssues.js:335`; `SalesQuoteTemplates.js:222`; `SalesOrders.js:732`; about 25 sites in order,
  sales, product and request multiply quantity by unit price. `taxTypes` literal in 8 modules, all identical.
- **Overstated.** `selectedAmount` is not written by any BOSS, Marble or PASS screen ("not yet generally supported for orders",
  `MS/Request/EditRequestItems.xml:54`), so ignoring it changes nothing today. Confirmation, purchase order and drop-ship documents do
  round by line.
- **The keeper is wrong too.** `get#OrderItemTotal` has `.setScale(2, 'HALF_UP')` with a "CurrencyRoundingMarker" note
  (`OrderServices.xml:247`): a KWD line loses its third decimal, a JPY line keeps two until `roundCurrency` on the part total.
- **Failure.** `unitAmount` keeps 5 decimals. Two lines of 3 at 0.125: checkout asks 0.75, the order's `partTotal` is 0.76, so the order
  stays a cent short. Not for two-decimal prices.
- **Fix.** (1) Give `get#OrderItemTotal` the order's currency and round with `ec.l10n.roundCurrency`. (2) Add `get#OrderTotals`
  (products, discounts, shipping, tax, total) over it. (3) Checkout, cart and quotes use it; checkout last, with its frozen
  `dueAmount` check unchanged. (4) One tax type list.
- **Specs.** `OrderLifecycle.spec.js` touches totals; write a 3-decimal price and a KWD order first, then checkout due = part total.
- **Size** M; checkout is payment code.

## R-B1-6 Which email: STANDS, but do not point callers at the keeper as it is
- **Evidence.** `M/order/SalesQuoteIssues.js:175-192` and `SalesOrders.js:931-951` (identical), `SalesQuoteRequests.js:581`,
  `M/sales/SalesAccounts.js:121`, `M/party/SupplierProfile.js:325-336`, `M/product/ShopSubscriptions.js:1383`; also three in request/
  (CaseFeedback:363, SavedReplies:133, SupportNotices:73), `M/work/EventRegistrationNotices.js:50`, BOSS Suppliers.js:201, Knowledge.js:207.
- **Keeper.** `M/party/ContactServices.xml:1213-1235` takes EmailPrimary or the account's email. No other purpose, no order among several
  rows, and it does not skip a disabled account. The quote and order copies fall back to any current email. Swapping them in
  **would stop quotes and confirmations to customers whose only address is EmailBilling or EmailOther**.
- **Failure today.** The sales account page shows the newest address, which may not be the one a quote goes to.
- **Fix.** Extend the service: `purposeIds` (List, default EmailPrimary), `anyPurpose` (Boolean), order by purpose then `-fromDate`, skip
  disabled accounts. Then replace: quotes, orders and the account page with `anyPurpose`; documents with their own purposes
  (PurchaseOrderDocuments.js:225, Lifecycle.js:950). Leave People alone: work email is never EmailPrimary by the user's decision
  (Employees.js:27).
- **Specs.** `ContactAndFacilityServices.spec.js:47-54` covers the two present cases. Add "only EmailBilling" and "two EmailPrimary" first.
- **Size** M.

## R-B1-9 Invoice status sets: PARTLY (cleanup)
- **Evidence.** 3 statuses: GroupPayment.js:243, Collections.js:18, Credit.js:16, InvoiceOrganizations.js:9, InvoiceSettlement.js:5,
  BOSS Collections.js:7. 4: Portal.js:14, SalesPortal.js:457, ExternalAccess.js:9, ShopCustomer.js:249, BOSS Reporting.js:29. 5:
  InvoiceBalances.js:6, SalesAnalysis.js:25, SalesForecasts.js:46, TaxStatements.js:11. About 60 literal lists with XML.
- The three sizes are three meanings: open, customer-visible, posted.
- **Real differences found.** Sales Summary leaves out InvoiceWriteOff (`SalesReportServices.xml:262, :561`) while Sales Analysis counts it,
  so two sales reports differ by written-off invoices. `copyOnly` sends leave out InvoiceAcked (`InvoiceServices.xml:4361`; BOSS CS
  `Orders.js:661`), so customer service cannot resend an acknowledged invoice.
- **Fix.** Export `open`, `issued`, `posted` from `M/ledger/InvoiceBalances.js`; use them in the modules; add InvoiceAcked to both copy
  lists. Leave XML transition rules. **Size** S. **Owner:** do sales include written-off invoices? Recommend yes (the sale happened; the
  loss is a write-off).

## R-B1-13 Available to promise on order changes: STANDS, narrow
- **Evidence.** `M/order/OrderChanges.js:398-403`; its one use is the text of a proposed substitute (`:1247`, shown in
  `BS/Shared/OrderChangeDetail.xml:542`).
- **Failure.** The reviewer reads "available 20" where 15 are another owner's or on hold (no status condition). Nothing is reserved from it.
- **Fix.** Call `get#AvailableForOrder` (`AssetServices.xml:251`) with order, part and product, not `get#AvailableInventory`: it supplies
  facility, store, vendor and customer. Null when the part has no facility. **Size** S. Spec: one assertion in the order change spec.

## R-B1-8 Date filters in JavaScript: STANDS (performance)
- **Count.** `grep -rnE '\.filter\([^)]*(\bactive|current)\(' --include=*.js M` gives 228 lines (product 72, order 33, party 15, sales 9,
  account 8, ledger 8), against 10 `makeConditionDate`. The review's 175 used another pattern.
- **Failure.** None in results. Slow only where history is long: `M/facility/ReorderRules.js:43-54` (purchase prices),
  `PriceResolver.js`, relationships of a large organization.
- **Fix.** `EntityLib.findActive(entity, key, at)`; convert the price, relationship and contact reads by hand, not all 228. The
  finder exists (`.conditionDate(from, thru, at)`).
- **Size** S for the helper and about ten sites. Skip the sweep.

## R-B1-10 Copied parameter lists: STANDS (cleanup)
- **Evidence.** Recounted from the XML: ContentServices 9 services 45 in/23 out; LabelServices 7 (17/20); ProductImportServices 11
  (22/38); ProductServices 3 (29/33) and IdentifierServices 2 with the same 29/33. The K2 rename (e0cfd752) had to edit each copy.
- **Fix.** An interface per file for in-parameters, outs on each service. Do it with G-B2-3 and G-B2-4: one pass over the same files.
- **Size** M. Failure: none.

## R-B1-15 Random record ids: STANDS, with changed lines
- **Evidence.** `M/product/Costs.js:291` (`scc-`), `:1074` (`pcalc-`), `Boms.js:292` (`bmi-`), `:458` (`mrd-`), `M/party/ExternalAccess.js:600`,
  `M/work/Routings.js:289, :401, :541`, `M/product/Content.js:155`. `bmi-` and `mop-` are primary keys of `ProductBomItem` and `WorkEffort`.
- **Not findings:** tokens, return keys, staging paths, and preview ids with an expiry.
- **Fix.** Omit the id on `create#`. Boms.js and Routings.js use the id for child rows before the create: call
  `sequencedIdPrimary` there. **Size** S. Failure: none. Cheapest before 0.1.0, with no data to keep.

## R-B2-10 Forum and Smithy ids and keys: PARTLY
- **Evidence.** `forum/ForumCore.js:16`; about 60 `id()` sites in forum and smithy; `DeliveryWorker.js:469, :823`, `Tracking.js:48`.
- **The "posts twice" claim is WRONG.** `storeRelease` runs inside `receipt(p, "smithy.storeRelease", work)` (`SmithySite.js:844`,
  `ForumCore.js:699-740`), which answers a repeated operation; and it announces only when `announcementOf` finds no topic (`:831-832`).
  The random key at `:870` is an inner key in the same transaction. `SmithyReviews.js:1071` is different: the comment comes from Projects'
  Code with no key of its own, so a resubmitted form does post twice.
- **New case.** `M/order/DropShip.js:415` gives each send a random operation key, so the email has no duplicate protection beyond the
  order's status.
- **Fix.** Pass an `operationKey` through `create#ReviewComment` to `reviewCommentPost`. Derive DropShip's from order and revision, so a
  deliberate resend needs a changed order or an explicit flag. Leave forum ids: public ids of posts in URLs should not be guessable
  or show volume.
- **Size** S. **Owner:** may forum and Smithy keep random ids? Recommend yes, written in Practices as the exception.

## R-B2-17 Revision tokens: PARTLY
- **Count today.** 43 `revisionOf` and 27 `stampOf` definitions in Mantle and BOSS. About 18 return a business revision
  (`orderRevision`, `productionRevision`, `agreementRevision`), which the data model decided to keep; about 11 are one row's
  `lastUpdatedStamp`; the rest are composite. Only three entities have `optimistic-lock="true"` (invoice, payment, payment method).
- **Locking, sampled.** Locked before comparing: EventCheckIn:330, MarketingLeads:605, StoreFeeds:700, StoreReviews:560 (account row). Not
  locked: `M/sales/SalesAccounts.js:738-746` (`endContact`), `M/humanres/Organization.js:559-567` (membership). In those two, two people
  saving at once both pass.
- **Fix.** `EntityLib.lockRevision(entity, key, expected, label)`: forUpdate, compare, one refusal code. Use it for the single-row ones.
  Do not set `optimistic-lock` widely: every entity-auto edit would then need the stamp.
- **Size** S for the helper and the two unlocked sites, M for all single-row ones.

## R-B2-1 Forum and Smithy `input` map: PARTLY; the cheap step is WRONG
- **Evidence.** ForumSchema.js 1,887 lines, SmithySchema.js 736; `cmp` says both PASS copies are identical.
- **Corrections.** Specs do keep them identical: `mr-pass/test/Forum/Forum.spec.js:370-395`, `test/Smithy/Smithy.spec.js:1738-1747`. And "PASS
  loads Mantle's file" breaks the remote frontend: "A remote PASS host has no Mantle and the authority has no PASS, so each keeps a
  copy" (that spec; `mr-pass/component.xml`).
- **Failure.** None, cleanup. The ASVS matrix does list missing format rules per field as a gap (`mr-pass/docs/ASVS-Matrix.md:60`).
- **Recommendation.** Drop from this plan. If field rules are wanted for ASVS 2.1.1, add types and lengths to the schema files.
- **Size** L for the full rework.

## R-B2-11 Two redirect tables: STANDS as duplication; merging is not small
- **Evidence.** `M/public/SitePages.js:1264-1340, 1729-1739` (PublicSiteRedirect); `M/smithy/SmithySite.js:1674-1760, 1822-1885` (SmithyRedirect).
- **They differ in more than the review says.** Public: an app mount, typed destination checked live, draft and scheduled states, 301 or
  302. Smithy: old host, case-insensitive fallback, hides a private repository's path, GitHub forms, csv import. `resolve#SiteRedirect`
  is asked by the Shop; Smithy's before Not Found.
- **Failure.** The two do not check each other, so one old path can be in both, or loop across them. Not seen happening.
- **Fix if wanted.** Cross-check `oldPath` in both writers (S). A merge is M-L and a data model change. **Owner:** recommend the
  cross-check only.

## R-B2-12 Two git front ends: PARTLY (overstated; no change)
- **Evidence.** A read of `SmithyRepository` is in three places: GitServices.xml:1005 and :1303, GitIssues.js:36. The others (`:353, :565, :708,
  :1058, :1515`) call a Smithy service that answers for repositories it keeps, which is the "registered keeper" the review asks for,
  without a registry.
- **Failure.** None. **Recommendation.** Drop.

## R-B2-14 Visible projects, limit then `isTemplate`: STANDS, rare
- **Evidence.** `M/work/ProjectServices.xml:3094` (1000), `ProjectReportServices.xml:741` (5000), `:967`, `:1140` (2000, no order), `ResourceServices.xml:1036`,
  `:1379` (2000). `TimesheetServices.xml:1039` has no limit. The right form is in the same package: `ProjectServices.xml:331`
  (`isTemplate not-equals Y, or null`).
- **Failure.** Only past 1,000 visible projects, templates included; counts and reports are then short without saying so.
- **Fix.** Move the condition into the find at the six sites. A new `find#VisibleProjects` is optional. **Size** S.

## R-B2-7 Holidays and working days: STANDS; the keeper is the weakest one
- **Evidence.** `M/work/BusinessTime.js:4-8, 157-176`; `EventServices.xml:2796`; `ResourceServices.xml:133-148, 232-243`; `TimesheetServices.xml:293`;
  `M/humanres/Leave.js:1745-1775`; `Shifts.js:245-261`; `Schedules.js:794-809`.
- **What differs.** BusinessTime reads the organization's holidays, not `WcatHoliday` calendars. Precedence (employer first in Leave and
  Capacity, calendar first in Shifts) only changes the **name** shown, since either makes the day a holiday. The shift-day exception in
  Capacity is documented and deliberate ("worked as rostered").
- **Failure.** An organization that keeps its holidays in a People calendar has support SLA clocks and production calendars running on
  them, while leave and capacity treat them as days off.
- **Fix.** `holidaysFor({organizationPartyId, holidayCategoryIds, days})` in Schedules.js (employer's own, then calendars); Leave, Shifts,
  Capacity and Timesheets use it. BusinessTime takes `holidayCategoryIds` from its calendar. That needs a place to name one: see owner.
- **Specs.** None compares them. Write one day, one calendar, every reader.
- **Size** M. **Owner:** should SLA and production clocks stop on People holiday calendars? Recommend only when the service calendar
  names one; never automatic.

## R-B2-18 Request item to requirement: PARTLY (cleanup)
- **Evidence.** `M/request/PurchaseRequests.js:470-514`, `InventoryRequests.js:102-130`. Both now set `organizationPartyId`.
- The different handling of a linked requirement is right for each: a purchase request can be approved again after a change; a stock
  request moves to ReqInProgress at once. They share about ten lines.
- **Failure.** None. **Recommendation.** Drop, or one `linkRequirement` helper (S).

## R-B2-19 Two clock-in paths: PARTLY
- **Evidence.** `M/work/TimeServices.xml:429-452` has no rule; `TimesheetServices.xml:1448-1470` stops the others. Direct callers today:
  `mantle.rest.xml:660`, badge scan `M/party/PartyServices.xml:1624`, and four Marble screens (EditTimeEntries:28, TaskSummary:172,
  PartyTimeEntries:24, MyAccount TimeEntries:43), not one.
- **Correction.** The badge scan closes the open entry first (`:1603-1620`), so it cannot leave two.
- **Failure.** Through REST or a Marble form a person has two running timers; `get#Timer` shows only the latest and the other keeps
  counting.
- **Fix.** Put the rule in `create#TimeEntryClockIn`, for the entry's `partyId`. Routing callers to `start#Timer` does not work: it is
  the signed-in user only, and Marble and REST clock in another person. Refuse, naming the running entry, rather than closing it
  (closing needs a break and a piece count). Lock the Party row so two requests cannot both pass.
- **Specs.** `WorkTimesheets.spec.js:114-122` covers `start#Timer`. Add REST or direct twice first. `ProcessChecks.spec.js:369` calls it directly.
- **Size** S. See NEW-4.

## R-C2-10 Invoice print: the difference is WRONG; the duplicate template remains
- **Why.** The review says Projects prints its own HTML but emails Mantle's PDF. BOSS sets the default of
  `OrgTemplateProjectInvoicePrint` to `BS/Projects/Billing/InvoicePrint.xml` (`mr-boss/data/BossSetupData02Projects.xml:426-429`),
  `send#Invoice` uses it with `projectBilling` and renders that screen for the PDF (`M/account/InvoiceServices.xml:4349-4357, 4424-4431`).
  So it has been since 2026-11-09 (6d100070, 2c6a26e0), before the review.
- **What remains.** HTML built in a script (`B/projects/BillingServices.xml:738-792`) beside Mantle's template. The two look different, but
  each app prints and emails its own.
- **Fix.** Optional: an `.html.fancy` template for the Projects print. **Size** S-M. Failure: none. See NEW-3.

---

# Gotcha review

## G-B2-1 Bulk "End existing row": STANDS, worst of the group
- **Evidence.** `BS/Products/Products/List.xml:45-53, 115-150`; `B/products/Catalog.js:262-269` sends `operation` and `thruDate` to
  `ensure#CatalogAssignment`, which declares neither (`M/product/CatalogRecordServices.xml:248-256`); `ensureRow`
  (`CatalogRecords.js:467-487`) returns the active row or creates one.
- **Failure.** The user ends a category for 200 products and reads "200 products updated, 0 failed"; nothing ended. For a product
  without the category, one is **added**. Also, "Apply" with a Through date drops the date, so the assignment is open-ended.
- **Fix.** In Mantle, `end#CatalogAssignment` (kind, productId, category or feature, thruDate default now): the row active now, ended;
  an error for a product without one. Add `thruDate` to `ensure#` for new rows. `Catalog.js bulk` chooses by `operation`. Take
  "Existing start" out of the dialog: each product's start differs. Cut `bulk#Products`' 47 parameters to what is used. Do not route
  to `store#CatalogRow`: its expire needs each row's id or start.
- **Specs.** `mr-boss/test/Products/ProductsCatalog.spec.js:139-165` tests bulk apply only. Add expire, and expire without a row.
- **Size** S. No dependency.

## G-B2-2 `store#CatalogRow`: STANDS (contract), no live wrong result found
- **Evidence.** `M/product/CatalogRecords.js:376-462`. `expire` on identifier and otherIdentifier is dropped by `fields()` and saves
  (with no `idValue` it is refused: `ProductServices.xml:98` requires it). `expire` on dimension, meter and maintenance is refused.
  `update` is refused for party.
- **Callers.** Only `MS/Catalog/Product/EditProduct.xml:98` sends `expire` among the kinds checked (a feature, which works).
- **Fix.** S: a table of allowed operations by kind at the top of `storeRow`, refusing the rest with one code. Skip splitting it.

## G-B2-3 Product or category content: STANDS
- **Evidence.** `M/product/Content.js:25`, `:635`; `B/products/Documents.js:62`; `BS/Shared/Documents.xml:26, :42`. Not touched by M1.
- **Failure.** None found from a screen; a script passing `recordKind: "product"` with a category id changes the category's content.
- **Fix.** In `config`: when `recordKind` is given it decides, and an id of the other kind is refused. When it is absent keep the
  guess, but refuse both ids. BOSS `Documents.js` uses `content.config(p).kind`. The renames are optional.
- **Size** S for the rule; M with R-B1-10.

## G-B2-4 Interfaces with every output: STANDS (cleanup)
- **Recount** (top-level parameters in the XML): `define#MethodParameters` 81 in/80 out × 20; shared `define#ImportParameters` 22/66 × 2; products
  `define#ImportParameters` 21/41 × 1; `define#BomOperationParameters` 15/38 × 5; `define#BomReadParameters` 5/38 × 3; `define#CostParameters`
  36/37 × 10; `define#InventoryParameters` 6/28 × 6; `define#RoutingParameters` 39/24 × 10. New since: `approval define#Kind` 22/22 × 14, a
  contract every kind must answer, so it is right as it is.
- Dead test: `result.conflict` after upload at `BS/Shared/Documents.xml:44` and restore at `DocumentDetail.xml:43`; `upload` never sets it.
- **Consequence.** A document that conflicts inside an upload is reported "Uploaded" (the store returns `conflict`, `upload()` drops it,
  `Content.js:437-468`). Set `conflict` on the row and say it.
- **Size** M for the sweep, S for the upload message. Do with R-B1-10.

## G-B2-6 "Remove this row": PARTLY
- **Recount.** `remove`: 34 Boolean, 11 untyped. Also `endNow` 6, `cancel` 5, `close` 3, `retire` 2, `expireCurrent` 2, `void` 1,
  `removeMissingItems` 1, and `ended` 7 untyped, which the review missed.
- Only `'Y'` counts in four: `store#FlowTransition` (`B/projects/ProjectServices.xml:1490`), `store#CarrierShipmentBoxType`, `store#FacilityBoxType`
  and `retire` on `store#ShipmentBoxType` (`M/shipment/PackagingServices.xml:137, 174, 115`). The carrier setup and the opportunity
  services also take `true`, so the review's count of three was nearly right but not its examples.
- **Failure.** None from a screen: every caller passes `'Y'`. A script or an agent passing `true` gets success and no removal.
- **Fix.** Type the 11 `remove`, 7 `ended` and the odd ones `Boolean` and drop the `'Y'` compares. Careful with `retire`: `'N'` there
  means "un-retire", so null must stay apart from false. **Size** S. Spec: `WarehousePacking.spec.js:888-940` passes `'Y'`; add `true`.

## G-B2-7 Id lists as `Object`: STANDS (low)
- **Evidence.** 73 `Object` parameters in add-on services, 29 of them id lists by name. `crates/moqui-core/src/service/validate.rs:291-314` splits on
  commas without trimming or dropping empties.
- **Failure.** "A, B" typed in a `List` parameter looks up " B" and finds nothing.
- **Fix.** Trim and drop empties in `text_collection`, with a Rust test; then type id lists `List` as files are touched. No sweep.
- **Size** S. **Owner:** this is a deviation from Java if Java does not trim (not checked; there is no Java source here). Recommend it.

## G-B2-8 Payment void among the lifecycle actions: STANDS (words only)
- **Evidence.** `M/account/PaymentServices.xml:3745-3749`; `PaymentLifecycle.js:513-514, 698-699, 897-968`. It is checked, previewed and
  fingerprinted on its own path.
- **Failure.** None. **Fix.** Two sentences in the description of `preview#` and `change#PaymentState`: void unapplies everything, needs a
  reason, only for delivered or confirmed. **Size** S.

## G-C-6 Pickers that limit first and filter after: STANDS
- **Evidence** (the term is applied only after the limit):
  - `B/customerservice/CustomerService.js`: customerCases :944-957 (30), customerOrders :978-988 (30), returnOrders :1095-1107 (30),
    customerAssets :1178-1201 (500 orders, then 200 issuances), serviceAgreements :1205-1218 (30), customerInvoices :1219-1231 (30)
  - `B/maintenance/Maintenance.js`: measurementUoms :939 (120), partFacilities :1058 (60), chargeOptions projects :1091 (60)
  - `B/commons/ScheduleServices.xml:74, :94` (200 rooms, 200 assets); `B/marketing/Marketing.js:1221` (200 vocabulary rows)
  - `M/sales/SalesForecasts.js:1178` (200 periods), `:1225` (500 forecasts, no order)
  - A cousin: the case picker at CustomerService.js:1060 puts the term in the find but drops requests without a CaseProfile after the limit
- **Failure.** Customer service types an order number older than the customer's newest 30 and is told there is none, so the return or
  the cancellation cannot be started from that order.
- **Fix.** Put `like` on id and name, ignore case, before `.limit` in the six CS pickers and the three in Maintenance; status text
  cannot be searched that way, so drop it from matching. customerAssets: search serial and lot on Asset joined to the issuance.
  The 200-row ones can wait.
- **Specs.** None. One spec: 31 orders, the oldest found by number.
- **Size** S. Shares the helper of R-C1-6.

---

# NEW

- **NEW-1 "Overdue" queues count an invoice on its due day.** `InvoiceWorkflow.js:813` (Receivables), `Payables.js:82-83`,
  `mr-marble/template/account/AccountQueues.js:61`, BOSS Projects `BillingServices.xml:418, 597` compare `dueDate` with the present moment, not the
  start of the organization's today, and ignore due schedules. `PaymentWorkflow.js:141-143` has it right. So Receivables > Overdue,
  Collections and Aging disagree the same day. Fix with C1-2: `policy.dayStartOf(policy.todayOf(org), org)`. S.
- **NEW-2 Aging drops invoices without saying so.** `Aging.js:170` skips a counterparty `partyNames` does not name (a contact another user
  keeps private), but still answers `complete: true`. The total is then short of the ledger. BOSS `Collections.js:87` does the same.
  Show the row as "Private contact" and count it. S; matters for close.
  Also `daysPastDue` in the detail (`Aging.js:197`) uses the invoice's due date while the bucket uses the portion, so an installment
  can read "1-30 days, 0 days past due".
- **NEW-3 The invoice PDF a client is emailed shows more than their portal does.** `get#InvoicePrint` gives a client only day, work item and
  hours, "never who, a rate, an amount or a comment" (design-projects.md:2151-2155). `send#Invoice` renders the screen as the staff
  sender, so the PDF has names, rates, amounts and internal time comments (`BillingServices.xml:779-786`) unless WstTimeDetail is N; the
  WstShareHours setting is not asked. May be intended (§14 wants time detail on invoices). **Owner decision.**
- **NEW-4 `create#TimeEntryClockIn` does not itself check who `partyId` is** (`TimeServices.xml:429-452`), unlike `stop#Timer`
  (`get#TimerAccess`), and it is open over REST. Service authorization may cover it; not checked.
- **NEW-5 Two shipped XML files are not well formed**: `M/work/WorkApprovalServices.xml:14-17` (a comment opened twice, since e0cfd752) and
  `base/framework/conf/MoquiDefaultConf.xml:1548` (`--` in a comment). Our reader skips to the first `-->` and loads both (`crates/moqui-lib/src/node/parse.rs:90-93`, which has
  `malformed_comments` to find them), so nothing is broken; xmllint, Java and IDEs refuse them. Fix both comments. S, cosmetic.

# Decisions for the owner

1. Marble aging: drop "age by invoice date" (recommended).
2. Below minimum means available to promise (recommended) or on hand.
3. Sales summary with several currencies: a row per currency (recommended) or refuse.
4. Written-off invoices count as sales (recommended yes).
5. SLA and production clocks stop on a People holiday calendar only when their calendar names it (recommended).
6. Forum and Smithy keep random ids (recommended yes, as a written exception).
7. Redirect tables: cross-check only (recommended), no merge.
8. List parameters trimmed, a possible deviation from Java (recommended).
9. NEW-3: what a client's emailed PDF shows.

# Suggested order

1. Small and wrong today: G-B2-1, C1-1 step 1, NEW-1, NEW-2, G-C-6, R-B2-19, R-B1-13, C1-13's remainder.
2. After a spec each: C1-2, then C1-1 and C1-12 together; C1-9; C1-7; B1-6; B1-5; B2-7.
3. Cleanup when the files are open: B1-10 with G-B2-3 and G-B2-4; B1-4; B1-9 and C1-11; B1-15; G-B2-6; G-B2-7; C1-6; B2-14; B2-17.
4. Drop: R-B2-1, R-B2-12, R-B2-18, R-C2-10 (keep NEW-3), and the B1-8 sweep.

# Not checked

- Nothing was run: no query, spec or screen. All failures are read from code.
- Whether a cancellation request can be put on hold (C1-11); Java's list conversion (G-B2-7); service authorization on `create#TimeEntryClockIn` (NEW-4).
- Which Marble users hold the finance permissions `run#Aging` asks for.
- R-B2-17: eight of the `revisionOf` users were read for locking, not all 43. R-B1-8: the 228 lines were counted, not read.
- R-B2-10: each `id()` site was listed, not read. G-B2-2: `store#KitComponent`'s handling of `operation`.
