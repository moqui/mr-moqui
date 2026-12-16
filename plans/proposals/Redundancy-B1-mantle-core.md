# B1. Logic layer: Mantle core domains (Accounting, Order, Product, Party)

Checkout: /home/claude/moqui/mr-moqui at 0295f52, read only. Scope: `addon/mr-mantle/service/mantle/` {account, ledger,
other, order, sales, shipment, facility, product, party, ext}: 244 script modules and their service XML files.
Path shorthand: **`m/` = `addon/mr-mantle/service/mantle/`** (component-relative). Domain tags: [Acc] Accounting,
[Ord] Order (order, sales, shipment, facility), [Prod] Product, [Party] Party. Counts come from greps over these
directories (scripts in /home/claude/scripts/b1_*.py); each finding names the lines actually read.

## 1. Summary

- **Finance is in good shape.** account and ledger share `ledger/EntityLib.js` (through `AccountingPolicy.js` and
  `account/InvoiceWorkflowLib.js`); aging is computed once (`ledger/Aging.js`) and reused by Collections and Credit;
  payments go through Mantle's payment services. Most of what follows is in Order, Product and Party.
- **The biggest redundancy is look-ups that Mantle or the framework already has, rebuilt per module with different
  results:** party names (3 ways, one of which skips the privacy rule), a party's email (Mantle's `get#PrimaryEmailAddress`
  plus 5 local rules), currency and unit conversion (framework `convert#Uom` plus 5 local copies), and order line
  amounts and totals (`get#OrderItemTotal` plus about 15 local `quantity × unitAmount`, rounded three ways).
- **The helper-library rule is broken at scale:** 68 identical `blank`, 68 `text` in two opposite variants, 34 `dec`,
  34 `enumText`, ~16 `statusText`, 29 `nowMs`, 15+ `isInternal`, all in modules that already load EntityLib (170 of 244).
- **Framework bypasses:** 175 in-JavaScript date filters after unbounded reads (8 `makeConditionDate` in a find, 0
  `filterMapListByDate`); authorization by caller (`personCall`, 3 copies, 32 call sites); the `ADMIN` group as
  authority (`ProductAccess.systemAdmin`, 62 calls, plus 7 inline `isInGroup('ADMIN')`); copied parameter unions in 4
  product service files (31 services); 127 party services as inline scripts (~7,500 lines).

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk or behavior difference |
|---|---|---|---|---|---|---|
| B1-1 | duplicate | Party display name built 3 ways [Party, Ord, Prod] | `ledger/EntityLib.js:206-217` (privacy, one query); `data/15-seed-initial/Defaults.xml:74-79` `PartyNameOnlyTemplate` (26 uses); local Person/Organization readers `party/Identity.js:147`, `party/Invitations.js:87`, `party/Lifecycle.js:117`, `party/SupplierProfile.js:323`, `party/SharedDevices.js:39`, `order/PurchasePolicy.js:30`, `order/SupplierPortal.js:60`, `product/StoreSubscriptions.js:72`, `other/LocationRecordShares.js:55`, `sales/SalesAccounts.js:50`, `shipment/Shipping.js:269`; 22 order wrappers `partyName = id => lib.partyNames([id])[id]` (`order/SalesOrders.js:66` etc.) | One `partyName(id)`/`partyNames(ids)` in EntityLib that applies the privacy rule and expands `PartyNameOnlyTemplate`; delete the local readers and wrappers | M | Local readers skip `privateOwnerUserId` (a private contact's name shows); person-first vs organization-first differs; EntityLib adds the middle name, the template does not; template is localizable, the JS is not |
| B1-2 | copy / bypass | Enumeration and status descriptions read uncached and unlocalized per call [all] | 32 identical `enumText` (`ledger/FixedAssets.js:57`, `order/CustomerReturns.js:47`, `order/ShopCheckout.js:123`), 2 more returning null; 13 identical `statusText` (`order/SalesOrders.js:67`, `order/DropShip.js:47`, `party/SalesAgreements.js:64`) plus 8 variants; the cached, localized one is `other/StatusLabels.js:139-143` (`describe`, `useCache(true)`, `ec.l10n.localize`) | Export `enumText`/`statusText` (cached, localized) from EntityLib or StatusLabels; status chips keep `statusLabel(kind)` | M | Copies are one uncached read per row in lists; `""` vs null on empty; descriptions not localized |
| B1-3 | copy | Local copies of library helpers [all] | `blank` 68 identical (`ledger/ProductionCostClose.js:72`, `other/MapPlaces.js:89`); `text` 43 × `blank ? null` (`order/PurchaseOrders.js:35`) vs 25 × `null ? ""` (`order/ShopCart.js:62`, `order/ShopCheckout.js:109`); `dec` 23 × `toDecimal(v ?? 0)` (`account/InvoiceMatch.js:26`) vs 11 × empty-as-0 (`order/Sourcing.js:47`); `nowMs` 29 (`order/ShopCart.js:63`); `isInternal` 15 identical (`order/Sourcing.js:63`, `order/OrderBatch.js:40`) while `EntityLib.js:168` `isInternalParty` (cached) is not exported; `dayNumber` `ledger/Aging.js:17`, `account/Credit.js:17`; product `find/one/rows` in 10+ modules (`product/PriceLists.js:8`, `product/PricePolicy.js:5`, `product/PriceChanges.js:12`, `product/Variants.js:5`, `product/ProductPolicy.js:2`, `product/FeaturePolicy.js:3`) | EntityLib (or a renamed `MantleLib.js`) owns `blank`, `text` (one meaning), `dec`, `nowMs`, `isInternalParty`, `dayNumber`, `find/one/rows/rowsIn`; product modules load it instead of local copies | L | `text` with the same name returns null in 43 files and `""` in 25; `dec("")` throws in 23 copies and is 0 in 11; product `find` is `disableAuthz()` in some files and not in others (`Variants.js:5`, `ProductPolicy.js:2`, `FeaturePolicy.js:3` are not) |
| B1-4 | duplicate / bypass | Dated two-way `UomConversion` look-up written 5 times beside the framework's `convert#Uom` [Acc, Prod, Ord] | framework `base/framework/service/org/moqui/impl/BasicServices.xml:154-200`; `ledger/Currencies.js:20-61`; `product/PriceResolver.js:164-200`; `product/CostPolicy.js:55-80`; `product/MethodPolicy.js:90-117`; `order/OrderServices.xml:3595-3628` | One factor look-up in the framework (`get#UomConversionFactor`: factor, row id, direction, from date, null when none), used by all six; currency text and rounding stay in Currencies.js | M | Ties broken by `uomConversionId` in 2 copies, not in MethodPolicy; inverse rate rounded to 12 places in Currencies and OrderServices, divide default (scale 10) in PriceResolver/CostPolicy; Currencies takes the end of the day in the user's zone; MethodPolicy hard-codes time units |
| B1-5 | duplicate | Order line amounts and totals outside `get#OrderItemTotal` [Ord] | original `order/OrderServices.xml:222-249` (selectedAmount factor, line rounded) and `:3321-3366`; local `order/ShopCheckout.js:321-331` (`grandTotal` used for the due amount, `:435`, `:491`, `:963`, `:1186`, `:1332`), `order/ShopCart.js:338`, `order/SalesQuotes.js:762-771`, `order/SalesQuoteIssues.js:333-342`, `order/SalesOrders.js:731`, `order/OrderConfirmations.js:126`; about 15 order/sales modules multiply quantity by unitAmount; `taxTypes` literal in 9 modules (`order/ShopCart.js:58` …) | A Mantle `get#OrderTotals` (by item kind: products, shipping, tax, total) over `get#OrderItemTotal`; checkout compares with `OrderHeader.grandTotal`; one tax item-type set | M | `selectedAmount` ignored outside OrderGroups and SalesTax; rounding: none (ShopCart, ShopCheckout, SalesQuotes), `roundCurrency` (OrderConfirmations), `setScale(2)` per line (Mantle); a checkout due amount can differ from the order's own total |
| B1-6 | duplicate | A party's email chosen by 5 local rules beside `get#PrimaryEmailAddress` [Party, Ord, Prod] | `party/ContactServices.xml:1213-1232` (EmailPrimary, else the user account); `order/SalesQuoteIssues.js:175` and `order/SalesOrders.js:931` (first 20 lines identical); `sales/SalesAccounts.js:121` (latest email of any purpose); `party/SupplierProfile.js:330` (one read per mechanism); `product/ShopSubscriptions.js:1380` (user account only) | Call `get#PrimaryEmailAddress` (add a purpose list parameter where a quote or order wants a billing email) and delete the copies; `other/LocationRecordShares.js:62` already does | M | The same customer can be mailed at different addresses by quotes, orders, renewals and the sales account page |
| B1-7 | bypass | Authorization by caller: the artifact stack decides whether a check runs [Acc, Ord, Prod, Party] | `ledger/EntityLib.js:40-50` `personCall`; inline copies `account/InvoiceWorkflow.js:41-45`, `ledger/PostingGuard.js:564-567`; 32 call sites in 17 files (`shipment/ShipmentRecords.js:57-85`, `order/ReturnHeaders.js:104-252`, `account/InvoiceOrganizations.js:297`, `facility/FacilitySetup.js:148`, `OrganizationScope.js:41`) | First: delete the two inline copies (call `personCall`). Then, with the framework part: Mantle's own internal writes run under `runAsSystem` or an explicit internal-call marker, and the public services check permissions (Practices §4 "No authorization by caller") | L | `PostingGuard.js:556-560` notes any component's `mantle.*` service passes; behavior must stay the same for jobs, loads and Mantle-to-Mantle calls |
| B1-8 | bypass | Dated rows read whole and filtered in JavaScript [all] | 175 `.filter(... active/current(...))` (product 23, order 18, party 8, sales 6) against 8 `makeConditionDate` and 0 `filterMapListByDate`; e.g. `facility/ReorderRules.js:43-53` (all purchase prices, then vendor, date, sort, first), `order/SalesApprovals.js:612-621`, `product/StoreMerchandising.js:516-528`, `order/SalesQuoteIssues.js:176`, `party/Lifecycle.js:176-177` | EntityLib `findActive(entity, conditions, at)` adding `makeConditionDate`; conditions, order and limit in the find (Practices §4 Queries) | M | Same result when lists are small; unbounded on price, relationship and contact history; thruDate semantics are the same as `EntityLib.active` |
| B1-9 | duplicate | Status and item-type sets as literals, one name with different members [Acc, Ord] | invoice "issued": 3 statuses `account/InvoiceSettlement.js:5`, `account/InvoiceOrganizations.js:9`; 4 `account/Portal.js:14`, `order/SalesPortal.js:461`, `party/ExternalAccess.js:9`, `party/ShopCustomer.js:249`; 5 `ledger/InvoiceBalances.js:6`, `sales/SalesAnalysis.js:25`, `sales/SalesForecasts.js:46`, `other/TaxStatements.js:11`; 19 literal lists in all | Named sets exported once (`InvoiceBalances.js`: issued, open, settled), or `EnumGroupMember`/status groups in data; same for the tax item types of B1-5 | S | A written-off invoice counts as issued in sales analysis and tax, not in the portals; intended per use, but nothing says so |
| B1-10 | bypass | Copied parameter unions instead of an interface [Prod] | `product/ContentServices.xml` 9 services, identical 45 in and 23 out (`:3-77` vs `:78-152` diff empty); `product/LabelServices.xml` 7 (17/20); `product/ProductImportServices.xml` 11 (22/38); `product/ProductServices.xml:1233-1590` 4-5 (29/33); each body one `execute(op, context)` | One `type="interface"` per module with the shared in-parameters; each service implements it and declares its own outs (Practices §4 Definitions) | M | Each service accepts parameters it ignores; outs are unions, so declared-out filtering returns nothing narrower |
| B1-11 | bypass | 127 party services are inline scripts (~7,500 lines) [Party] | `party/CommunicationServices.xml` 47/3,685 lines, `ContactBookServices.xml` 27/1,130, `ConsentServices.xml` 15/1,126, `ContactDavServices.xml` 14/549, `ContactImportServices.xml` 10/505, `DuplicateServices.xml` 6/333, `PartyServices.xml` 6/174; e.g. `update#ContactBook` `ContactBookServices.xml:126-163` (find, sets, update); `delete#ContactBook` counts per party in a loop `:189-191` | XML Actions for the CRUD-shaped ones; a `ContactBook.js` module (operations table) for the rest; the `in` query for the orphan check | L | None intended; inline scripts cannot share helpers, which is why `rows`/`text` are redefined inside them |
| B1-12 | bypass / wrong layer | `ADMIN` group membership as authority, owned by a product module [all] | `product/ProductAccess.js:2-11` (`systemAdmin` = `isInGroup("ADMIN")`; `has()` gives it every permission); loaded by `ledger/EntityLib.js:4`, 62 calls in 38 files; inline `isInGroup('ADMIN')` at `product/Variants.js:297`, `product/ProductServices.xml:222`, `party/PartyServices.xml:703`, `party/ConstitutionServices.xml:56`, `party/UserFactServices.xml:41`, `party/CommunicationServices.xml:2410`, `:4245` | A Mantle access module (not under product/) or the framework; system administration as a permission granted to `ADMIN` in data; remove the inline checks | M | Practices §3: permissions, not groups; ledger and account depend on product/ for access |
| B1-13 | duplicate | Availability to promise summed locally [Ord] | `order/OrderChanges.js:374-381` sums every asset's ATP of the product at the facility as JS numbers; Mantle `product/AssetServices.xml:152-175` `get#AvailableInventory` (owner scope, pools, kits) | Call `get#AvailableInventory` with the part's facility and owner | S | Local sum counts other owners' stock and ignores pools; float addition |
| B1-14 | bypass | Order status reopened by direct entity updates [Ord] | `shipment/Packing.js:356-368` `update#mantle.order.OrderPart` then `OrderHeader` to OrderApproved; Mantle's `update#OrderStatus` `order/OrderServices.xml:1181-1228` | Call `update#OrderStatus` per reopened part | S | Same transitions today; skips the service's guards and header rule |
| B1-15 | bypass | `randomString` record ids [Prod, Party] | `product/Costs.js:283` (`scc-` component id), `:984` (`pcalc-` calculation id, expiry by `toISOString` `:992`); `product/Boms.js:283` (`bmi-` BOM item), `:427` (`mrd-` decision); `party/ExternalAccess.js:600` (`invitationId`; `Date.now()` at `:601`) | Sequenced ids (`create#` without an id); `ec.user.nowTimestamp` for the expiry | S | None for readers; ids lose order and the sequence; `Date.now()` ignores an effective time |
| B1-16 | copy | Day text formatted locally [Ord, Prod, Party] | 10 identical `dayText` with a fixed `"d MMM yyyy"` pattern (plus 5 variants); `party/Invitations.js:297` `expiresText` as a UTC day by `toISOString().slice(0, 10)`; library `ledger/EntityLib.js:131-151` (`dateText`, `calendarDateText`) | Use EntityLib's two functions (and `bookDay` for book days); no UTC slicing for display | S | Fixed English pattern; a SQL DATE formatted as a timestamp in the user's zone shows the previous day in the Americas; the invitation's expiry day is UTC |

## 3. Details

**B1-1 Party names.** Three mechanisms: the seed template `PartyNameOnlyTemplate` (`Defaults.xml:76-77`, expanded
by `ContactImportServices.xml:169`, `ContactBookServices.xml:768`, `DuplicateServices.xml:436`); `EntityLib.partyNames`
(`EntityLib.js:206-217`), one `in` query on `PartyDetail` that leaves out a party another user keeps private; and about
12 local functions that read `Person` and `Organization` by key (two reads per party, no privacy check). Order's 22
one-line wrappers call `partyNames([id])` once per party, so a row with five parties makes five queries
(`order/SalesOrders.js:831-836`). Proposal: EntityLib's `partyNames(ids)` expands the template per row (so a locale
can reorder names), keeps the privacy rule, and gets a `partyName(id)` sibling; delete the local readers.

**B1-2/B1-3 Helpers.** 170 of 244 modules already load EntityLib, yet define their own `blank`, `text`, `dec`,
`nowMs`, `enumText`, `statusText`, `isInternal`. The divergent pairs are the risk: `text` returns null in 43 files and
`""` in 25 with the same name, `dec("")` throws in 23 and is zero in 11, and product's `find` disables artifact
authorization in `PriceLists.js:8`, `PricePolicy.js:5`, `PriceChanges.js:12`, `PriceResolver.js:4` but not in
`Variants.js:5`, `ProductPolicy.js:2`, `FeaturePolicy.js:3`. `PriceChanges.js:19` also has its own `ms`, which parses a
`Date` differently from `EntityLib.ms` (`EntityLib.js:18-25`). Proposal: EntityLib (finance-named today; its header says
"Shared helpers of the finance modules") becomes Mantle's one library, or a thin `mantle/MantleLib.js` re-exports it
plus the missing helpers; then a mechanical replacement per domain. `StatusLabels.describe` (`other/StatusLabels.js:140`)
is the model for cached, localized descriptions.

**B1-4 Conversion.** Mantle has four JavaScript copies and one XML copy of "the newest dated row for from→to, else the
inverse": `Currencies.js:20-61` (with the condition in the find), `PriceResolver.js:164-200` and `CostPolicy.js:55-80`
(read all rows, filter by `active`, sort, also checking the unit type), `MethodPolicy.js:90-117` (units, with
hard-coded time factors) and `OrderServices.xml:3595-3628` (a stock factor, commented "not through convert#Uom, which
fails when there is none"). The framework's `convert#Uom` (`BasicServices.xml:154-200`) returns only the amount. The
copies exist because callers need the factor, the row id (PriceResolver records it as a step) and a null for "none".
That is a framework API to add, not a copy per module.

**B1-5 Order totals.** Mantle-usl's `get#OrderItemTotal` multiplies by `selectedAmount` and rounds each line
(`OrderServices.xml:242-249`); `update#OrderPartTotal` sums it (`:3321-3366`). The new modules rebuild the sum:
`ShopCheckout.js:321-331` defines `amountOf`, `shippingTotal`, `taxTotal`, `grandTotal` and compares that grand total
with the checkout's due amount (`:1332`); `SalesQuotes.js:762-771` and `SalesQuoteIssues.js:333-342` sum products,
shipping and tax by kind (the second reads `Product` once per line, `:344`). None applies `selectedAmount`, and none
rounds per line. A Mantle service that returns totals by kind over `get#OrderItemTotal` serves all three.

**B1-6 Email.** `get#PrimaryEmailAddress` takes the dated `EmailPrimary` purpose, else the user account's email
(`ContactServices.xml:1213-1232`). Quotes and order confirmations (`SalesQuoteIssues.js:175`, `SalesOrders.js:931`, a
copy of each other) prefer EmailPrimary but fall back to any current email; the sales account page takes the newest
email of any purpose (`SalesAccounts.js:121`); supplier profiles read one `ContactMech` per row (`SupplierProfile.js:330`);
shop renewals use only the user account (`ShopSubscriptions.js:1380`).

**B1-7 personCall.** EntityLib documents `personCall` as "a user, and no Mantle service beneath its own frame on the
artifact stack" (`EntityLib.js:40-50`); `InvoiceWorkflow.js:41-45` and `PostingGuard.js:564-567` repeat the same stack
read inline. It decides whether a permission check runs at all in shipments, returns, invoices, payments, facilities,
packaging, bank imports and party notes (17 files). Practices §4 says a service does not decide by its caller, and
`PostingGuard.js:556-560` notes that any component's service named `mantle.*` passes. This needs a framework-level answer
(an internal call marker or `runAsSystem` at the Mantle caller); until then, one implementation.

**B1-8 Date filters.** The pattern `rows(entity, key).filter(row => lib.active(row))` reads a record's whole history
and filters in JavaScript. Practices §4 puts conditions in the find. An EntityLib `findActive` that adds
`makeConditionDate` (the way `InvoiceMatch.js:72-78` and `Credit.js:24-31` already do) replaces most of them.

**B1-10 Parameter unions.** Practices §4 names this exact pattern as what Products had before its review; four product
service files still have it. `ContentServices.xml` repeats one 68-parameter block nine times; `ProductImportServices.xml`
eleven times. Each body dispatches `execute(op, context)`.

**B1-11 Inline scripts.** Party's service files hold 127 services whose whole body is a `<script>` (as opposed to a
one-line module call, which 91 party services use). `update#ContactBook` is entity-find-one, field sets and update;
`delete#ContactBook` counts book memberships once per party (`ContactBookServices.xml:189-191`). Communication and
consent services overlap M2, M7 and M9; ContactBook, ContactDav, ContactImport, Duplicate and PartyServices do not.

**B1-12 ADMIN.** `ProductAccess.js` is the access helper for every domain through EntityLib, and its `has()` gives the
ADMIN group every permission. Seven more places call `isInGroup('ADMIN')` directly. This belongs in a Mantle access
module (or the framework), as a permission.

## 4. Checked and not redundant

- **Aging** (the brief's lead): `account/Collections.js:365-367` and `account/Credit.js:10`, `:102` call
  `Aging.pastDue`; `ledger/FinanceReports.js:536-570` ties the aging total to the ledger with sums over
  `InvoiceBalances.scope`, the module `Aging.js:12` also uses. Reuse; only `dayNumber` is copied (B1-3).
- **Payments**: no JS creates `Payment` directly in these domains; `order/PurchaseBills.js:42` goes through
  `add#OrderPartPayment`; status changes go through `update#mantle.account.payment.Payment` (status flow).
- **Invoices**: created through `create#mantle.account.invoice.Invoice` in `account/InvoiceServices.xml:744`; totals
  through `InvoiceWorkflowLib.totals`/`get#InvoiceTotal` (`order/SalesPortal.js:587`, `party/ShopCustomer.js:253`).
- **Finance library layering**: `account/InvoiceWorkflowLib.js:3-9` and `ledger/AccountingPolicy.js` re-export
  EntityLib: layering, not copies.
- **Gateways**: `ext/account/gateway/AuthorizeNet.js` and `PayTrace.js` share `GatewayLib.js` (record, refuse, dispatch);
  the 18 same-named functions are each provider's operation table with its own codes. Carriers share `shipment/Shipping.js`.
- **Picking stock**: `shipment/Picking.js:109-140` filters by location, held status and owner for transfers; a
  specialisation, not a copy of `get#AvailableInventory`.
- **Pass-throughs**: `propose#Order` (`order/OrderServices.xml:1231`) and `complete#Order` (`:2142`) implement
  `change#OrderStatusInterface` over `update#OrderStatus`; `update#PaymentMethodMutable`, `expire#FinancialAccountAuth`
  are mantle-usl API names. Keep.
- **`PostingGuard.js:198`** `isInGroup(e.userGroupId)`: the group is named on a lock exception row (data), not hard-coded.
- **Tokens**: `randomString` in `order/ShopCart.js:73`, `order/CartRecovery.js:415`, `order/ShopCheckout.js:1034`,
  `party/ExternalAccess.js:300`, `:599` are secrets or return keys, not record ids.
- **NACHA and Positive Pay** (`ext/account/*`): mantle-usl's bank formats, one per bank.
- `other/LocationRecordShares.js:62` already uses `get#PrimaryEmailAddress`.

## 5. Covered by the data model review

- Dated policy writers outside `PolicyPeriods.edit` (used by 4 modules: `facility/WarehousePolicy.js`,
  `order/PurchasePolicy.js`, `party/SupplierScorecards.js`, work's ProductionPolicy) while `account/Credit.js:420-475`,
  `order/SalesApprovals.js:536-570`, `ledger/ProductionCostClose.js:120-200` write their own: M4, K1.
- `create#FacilityNote` → `log#RecordNote` pass-through (`facility/FacilityServices.xml`): M2.
- `OrderDecision` in `order/SalesApprovals.js`: M5.
- Operation keys and previews (`EntityLib.operation`, `PostingOperation`, `AssetBooks.js:212` preview ids): M6.
- Communication threads and deliveries in `party/CommunicationServices.xml`: M2, M7; consent in `ConsentServices.xml`: M9.
- Content conflict records (`product/Content.js:155`): M1.
- Price lists over `ProductPrice`, legacy BOM import, standard cost: M10 (Product.md §4).
- `internalOrganizationOf` and the organization on finance rows: D1.
- Overlap guard of dated associations (`PeriodGuard.js`): K1.

## 6. Not checked

- Whether each of the 175 in-JS date filters reads an unbounded list (sampled five).
- humanres, work, marketing, request, record, edi, search, public, pass, smithy (other parts).
- Screens and BOSS/Marble callers of these services (parts C).
- `ext/party/GooglePartyServices.xml`, `ext/shipment/Shippo.js` against `shipment/Shipping.js` beyond helper copies.
- Whether `update#OrderPartTotal`'s `'USD'` fallback (`order/OrderServices.xml:3337`) is ever reached.
- Behavior under tests; nothing was run.
