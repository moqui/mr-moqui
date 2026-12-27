# B2. Overloads in the app layer (Mantle, BOSS, Marble, PASS)

Read at mr-mantle 19a8e93, mr-boss 10e5445, mr-marble 89e9ce2, mr-pass 0ae3502, mr-moqui 8f4ff59. Read only; nothing
run. Scripts: /home/user/scripts/B2/ifaces.py (interfaces with many out-parameters), opts.py (JS option objects).

## 1. Summary

- One real defect found through an overloaded signature: BOSS's bulk **End existing row** for category and feature
  assignments does nothing (or adds a row) and reports success, because `bulk#Products` takes `operation` and
  `thruDate` but forwards to `ensure#CatalogAssignment`, which declares neither (B2-1).
- `store#CatalogRow` is one service for nine kinds of product row and four operations; what `operation` does depends on
  the kind, and two combinations quietly do something else (B2-2).
- Catalog content guesses product or category from whichever id is present, so `recordKind` is a hint, not a switch;
  BOSS repeats the guess with drift. Data Model M1 keeps `ProductContent` and `ProductCategoryContent`, so this survives
  the content rework (B2-3).
- The interface fix that Practices §4 asks for has been applied with the out-parameter union kept inside the interface
  (8 interfaces, up to 80 outputs shared by 20 services), which Practices names as the copied union again (B2-4).
- Smaller: `store#PartyContactInfo` also re-points order and shipment addresses (B2-5); the "remove this row" flag is
  spelled 8 ways and is untyped in 11 services, some of which honor only `'Y'` (B2-6); id lists are typed `Object` and
  split by hand 7 ways although the framework converts a `List` (B2-7); payment `void` is a different operation inside the
  lifecycle action list (B2-8).
- Thin `action` dispatchers with one permission (pack station) and documented per-action authority (offers) are fine.

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk |
|---|---|---|---|---|---|---|
| B2-1 | hidden behavior | Bulk "End existing row" on selected products ends nothing. The form sends `operation=expire` and `thruDate`; `bulk#Products` declares both (copied from `store#CatalogRow`'s list) but calls `ensure#CatalogAssignment`, which declares neither, so the framework drops them. `ensureRow` then finds the assignment current at the given start and returns it unchanged (success), or, with none current, creates one. | mr-boss/screen/Products/Products/List.xml:121-140, :161-168 (options `store`/`expire`, "Existing start: Required to end a row"); mr-boss/service/ironstone/products/CatalogServices.xml:304-315; Catalog.js:263-266; mr-mantle/service/mantle/product/CatalogRecordServices.xml:249-257; CatalogRecords.js:463-482; mr-moqui docs/dev/JS-Service-Scripts.md:55, crates/moqui-core/src/service/call.rs:1342-1345 | Route `operation=expire` to `store#CatalogRow` (which ends a category or feature assignment, CatalogRecords.js:310-315) and `store` to `ensure#CatalogAssignment`; trim `bulk#Products` to what it uses (`productIds`, `kind`, `operation`, the target id, `fromDate`, `thruDate`, `applTypeEnumId`). Add a test that bulk-ends a row. | S | High: users are told "N products updated" and nothing ended |
| B2-2 | overload | `store#CatalogRow`: `kind` (9 row types) × `operation` (none, update, expire, delete), each kind reading `operation` its own way. `update` is required-id for category, feature and association, refused for party, ignored for dimension, meter, maintenance and identifier. `expire` ends category, feature, party and association rows, fails for meter and maintenance with "Dated row is not on this product", and for identifier is dropped: the call saves the identifier. `delete` works for 5 kinds only. Outputs differ by kind. Parameters are 7 entities' `auto-parameters include="all"` merged (shared `comments`, `quantity`, `sequenceNum`, dates); BOSS re-declares 51. BOSS's `store#CategoryRow`/`store#FeatureRow` add a second vocabulary (`rowKind` member, featureProduct, categoryGroup map to Mantle `kind` category, feature, categoryFeatureGroup). | mr-mantle/service/mantle/product/CatalogRecordServices.xml:34-48; CatalogRecords.js:40-52, :291, :310-316, :357-364, :375-387, :445-454; ProductPeriods.js:53-64; mr-boss/service/ironstone/products/CatalogServices.xml:209-275; Taxonomy.js:440-459; screen/Shared/Product360/Associations.xml:27, Features.xml:36 | One table of allowed operations per kind in `storeRow`, refusing any other pair with `OPERATION_INVALID` (fixes the identifier `expire` save). Then split by row family: `store#ProductAssignment` (category, feature, party: dated periods), `store#ProductIdentifier` (exists), `store#ProductMeasure` (dimension, meter, maintenance). One kind vocabulary across BOSS and Mantle. | M | Medium: a wrong pair saves instead of ending; callers read the description to learn the matrix |
| B2-3 | overload | Catalog content picks product or category by any category id present (`recordKind === "category" \|\| productCategoryContentId \|\| productCategoryId`), so `recordKind="product"` is not honored. BOSS repeats the rule without `productCategoryContentId`. `contentId` aliases either id. `store` creates or updates by id presence, so the add screen must null three ids. Names change meaning: `filename` is a substring filter in find and a file name out; `contentLocation` out of the resource read carries `#version`; `contentText` is the new text in, the current text out. `translations` returns nothing silently without `targetLocale`; the datasheet refuses a category. | mr-mantle/service/mantle/product/Content.js:24-25, :292, :389, :483, :501, :601, :632-636; ContentServices.xml:3-77 (45 in, 23 out on each of 9 services); mr-boss/service/ironstone/products/Documents.js:60-65; mr-boss/screen/Shared/Documents.xml:26, :42 | Make `recordKind` required and the only switch (refuse a category id with `recordKind=product`); BOSS calls Mantle's `config` instead of its own test. Rename the filter `filenameText`; return the version as its own field. With B1-10's interface: give `datasheet`, `translations` and `resource` their own small signatures. Survives M1 (see Details). | M | Low to medium: wrong kind on a mixed parameter set; copy-paste of id-nulling |
| B2-4 | overload | Interfaces that hold the out-parameter union: Practices §4 says each service declares its own outputs and that an interface listing every service's outputs "is the copied union again". 8 interfaces do it (outs/ins × implementers): `define#MethodParameters` 80/81 × 20, `DataImportServices define#ImportParameters` 66/22 × 3, products `define#ImportParameters` 41/21 × 3, `define#CostParameters` 37/36 × 10, `define#BomOperationParameters` 36/15 × 5, `define#BomReadParameters` 36/5 × 3, `define#InventoryParameters` 28/6 × 6, `define#RoutingParameters` 22/39 × 10. A new output not added to the interface is silently dropped by out filtering, so it is added per service (`standardTimesShown`). Callers cannot tell what a service returns; Documents screens test `result.conflict` after upload and restore, which never set it. | mr-moqui docs/dev/Practices-App-Dev.md:182-186; mr-boss/service/ironstone/products/MethodServices.xml:17, :101, :238-245; shared/DataImportServices.xml:23; products/CostServices.xml:17; mr-mantle/service/mantle/work/RoutingServices.xml:4; product/BomServices.xml:4, :62; mr-boss/screen/Shared/Documents.xml:44, DocumentDetail.xml:43 with mr-mantle Content.js:437-498 | Keep the in-parameters in the interface; move each output to the service that returns it (the script's result keys say which). A dev-aide check: an interface with more than a few outs, or an out no implementing script sets. | M | Low: no wrong data, but misleading contracts and dead caller code |
| B2-5 | hidden behavior | `store#PartyContactInfo` writes up to five contact kinds in one call, and with `orderId` or `shipmentId` also re-points `OrderPart.postalContactMechId` and route segment addresses, with no order or shipment authority check in the service; `partyId` defaults to the caller's own party. Marble's My Account screen had to filter the service's parameter names to keep `orderId`/`shipmentId` out (SEC-RTE-81); Marble's party edit transition and form template still pass the whole request (a transition-level `service-call` has `in-map=true`). BOSS callers build explicit maps for the same reason. | mr-mantle/service/mantle/party/ContactServices.xml:540-548, :742-760, :874-892; mr-marble/screen/MyAccount/User/ContactInfo/UpdateContactInfo.xml:28-38; mr-marble/screen/SimpleScreens/Party/EditParty/UpdateContactInfo.xml:41; mr-marble/template/party/PartyForms.xml:141-142; mr-moqui framework/xsd/mr-xml-screen.xsd:356; mr-boss/screen/Admin/Settings/OrganizationDetail.xml:70-80 | Take the order and shipment side effects out of the party service (the order and shipment services set their own address, with their own authority), make `partyId` required, and give the two Marble transitions explicit in-maps. | M | Medium: an order's or shipment's address can be changed from a party screen |
| B2-6 | inconsistent | "Take this row off" as a flag on `store#`/`update#`: 61 services, spelled `remove` 42, `endNow` 6, `cancel` 5, `close` 3, `retire` 2, `expireCurrent` 2, `void` 1, `removeMissingItems` 1, besides `operation=expire\|delete` on catalog rows. `remove` is `Boolean` in 31 and untyped in 11; three untyped ones honor only `'Y'`, so a script passing `remove: true` saves instead of removing. The framework already converts `true` and `y` for a `Boolean` parameter. | mr-mantle/service/mantle/shipment/PackagingServices.xml:115, :137, :159, :174; mr-boss/service/ironstone/projects/ProjectServices.xml:1477, :1490; mr-mantle/service/mantle/shipment/carrier/CarrierSetupServices.xml:34, :58; sales/OpportunityServices.xml:552 with SalesOpportunities.js:629; mr-moqui crates/moqui-lib/src/object.rs:586 | Declare every such flag `type="Boolean"` and read it as a boolean (drops the `'Y'` compares and the local `flag()` readers). One spelling per meaning: `remove` deletes, `endNow` end-dates; a status change is its own service (M9). | S | Medium for the three `'Y'`-only services; low otherwise |
| B2-7 | missing default | Id lists typed `Object` (81 `Object` parameters in app services; e.g. `productIds` in `bulk#Products`, price and label services) and normalized by hand in at least 7 forms: split on `,` without trim, split on `[\s,]+`, wrap a single value without splitting, parse JSON, trim and dedupe. The framework converts a text value to a `List` parameter (split on commas, brackets stripped) but does not trim or drop empties, which is likely why apps avoid it. | mr-moqui crates/moqui-core/src/service/validate.rs:291-314; mr-boss/service/ironstone/products/CatalogServices.xml:307, Catalog.js:248-256, ProductsLib.js:44-50; mr-mantle/service/mantle/product/Labels.js:30-32, EffectivePriceList.js:16-18, CatalogImport.js:452; request/PurchaseRequests.js:938; order/SupplierPortal.js:91-95 | Framework: trim items and drop empty ones in `text_collection` (Java's list conversion did the same split; check before changing). Apps: declare id lists `type="List"` and delete the hand splits. | S framework, M sweep | Low: "a, b" keeps " b" in some services and not others |
| B2-8 | overload | `preview#PaymentState` lists `void` beside validate, deliver, confirm and cancel, but `void` takes the unapply path: delivered or confirmed payments only, a reason always required, all positive applications unapplied, its own fingerprint; only `void` fills the original, reversal and replacement transaction lists on `change#PaymentState`. | mr-mantle/service/mantle/account/PaymentServices.xml (`preview#PaymentState`, `change#PaymentState` out-parameters); PaymentLifecycle.js:697-700, `stateNormalized` first line, `unapplyNormalized` (voidPayment) | Either a `preview#PaymentVoid` beside `preview#PaymentUnapply`, or say in the description that `void` is a full unapply with a reason and lists the extra outputs. | S | Low |

## 3. Details

**B2-1 Bulk end does nothing.** The Products list's row selection offers Category and Feature dialogs with an Action
drop-down, Apply (`store`) or End existing row (`expire`), a "Existing start" date "Required to end a row" and a Through
date (List.xml:121-140). The `bulk` transition calls `bulk#Products` with the context (List.xml:45-47). `bulk#Products`
declares 47 parameters, among them `operation` and `thruDate` (CatalogServices.xml:304-315), but for each product it
calls `callNew("mantle.product.CatalogRecordServices.ensure#CatalogAssignment", data)` (Catalog.js:263-266).
`ensure#CatalogAssignment` declares only kind, productId, productCategoryId, productFeatureId, applTypeEnumId and fromDate
(CatalogRecordServices.xml:249-257), and undeclared in-parameters are dropped (JS-Service-Scripts.md:55; `validate::clean`
keeps only declared names, call.rs:1342-1345). `ensureRow` then reads the assignments active at `fromDate`; with the
existing start given, the row is active there, so it returns it unchanged (CatalogRecords.js:473-481), and the screen
reports success (List.xml:48-52). With no current row it falls to `storeRow` without an operation and creates one. Marble's
equivalent offers only "add" (FindProduct.xml:52-63), so only BOSS is affected. This is the overload's cost in one line:
the 47-name list was copied from `store#CatalogRow`, so the signature promised an operation the callee never sees.

**B2-2 One service, nine row kinds, four operations.** `storeRow` (CatalogRecords.js:375-454) dispatches on `kind`, then
each branch reads `operation`:

| kind | none | update | expire | delete |
|---|---|---|---|---|
| category, feature | create or update by period | needs the period id (:291) | ends (:310-315) | "ends by its thru date" (:52) |
| party | create or update | refused, "Unknown party assignment operation" (:364) | ends (:357) | refused (:52) |
| association | create or update | needs the id (ProductPeriods.js:55) | ends (ProductPeriods.js:59) | refused |
| kit | passed to `store#KitComponent` | passed | passed | refused |
| identifier, otherIdentifier | `store#ProductIdentifier` | ignored | **ignored: saves** (:380-387, `fields()` drops it) | deletes (:43-48) |
| dimension, meter, maintenance | create (no id) or store | ignored | dimension: generic end; meter, maintenance: "Dated row is not on this product" (:448) | deletes |

The description (CatalogRecordServices.xml:35-41) documents part of this. Product 360 screens pass `operation:'update'`
for association and feature but not for the others (Associations.xml:27, Features.xml:36). The permission is the same
for every kind (catalog edit over the product), so this is not a permission gotcha but a contract one: the same word
does three things. `store#CatalogMaster` (CatalogRecordServices.xml:70-104) has the same shape for master data, and the
BOSS taxonomy layer renames kinds on the way in (Taxonomy.js:442-459).

**B2-3 Catalog content: product or category by guess.** `config(p)` (Content.js:24-25) chooses the category variant
when `recordKind` is "category" or when either category id is set; there is no way to say "product" and have it hold.
`execute` copies `contentId` into the kind's id (:635), so a URL's `contentId` turns an add into an update, which is why
`Documents.xml:26` and `:42` pass `contentId:null, productContentId:null, productCategoryContentId:null`. BOSS's
`Documents.js:60` decides the kind again with only `productCategoryId`, then passes that `recordKind` to Mantle; with only
`productCategoryContentId` set, BOSS builds product links (`c.owner` productId) while Mantle reads a category. The union
signature (all 45 in, 23 out on each of the 9 services, B1-10) hides which names each operation reads: `find` reads 11
(filters), `get` reads the id, owner and two version names, `restore` reads the id, `expectedRevision` and `versionName`,
`translations` and `store#CatalogTranslation` read their own source and target names. **Data Model M1** moves 22 plain
`*Content` entities to `RecordContent` but says `ProductContent`, `ProductCategoryContent`, `OrderContent`,
`ShipmentContent` and `WorkEffortContent` stay (plans/archive/Data-Model-Review.md:362-371). M1 therefore does not cover this
service shape; the fix here (explicit kind, per-service signatures) is independent of it.

**B2-4 Interfaces that keep the out union.** Practices §4 (Practices-App-Dev.md:182-186) was written after Products had
"thousands of lines of copied parameter unions", and B1-10 asks the four remaining Mantle product files to adopt an
interface. Where interfaces were adopted, the outputs came along: `define#MethodParameters` (MethodServices.xml:17-183) has
81 in and 80 out, and its 20 implementers are one-line `execute('op', context)` calls; `get#RoutingDetail` adds
`standardTimesShown` on its own (:238-245) because out filtering would otherwise drop it. The scan
(/home/user/scripts/B2/ifaces.py) found 23 interfaces with 10 or more outs; 8 combine a wide in-list with a wide out-list,
listed in the table. Result-only interfaces (0 in, a shared result shape, e.g. `define#PaymentReviewResult` used by
preview and get of one review) are fine and not counted. Caller confusion is visible in the content screens, where the
copied `result.conflict` check sits after upload and restore (Documents.xml:44, DocumentDetail.xml:43), neither of which
returns it (Content.js:437-468 returns `uploadResults`; :489-498 throws on a stale revision).

**B2-5 A party service that edits orders.** `store#PartyContactInfo` (ContactServices.xml:540-) declares `orderId`,
`orderPartSeqId`, `shipmentId`, `shipmentRouteSegmentSeqId`, `shipmentSetOrigin`, `shipmentSetDest` and passes them to
`create#PostalAddress`/`update#PartyPostalAddress`, which iterate the order's parts and the shipment's route segments and
update them (:742-760, :874-892) with no check that the caller may change that order or shipment. `partyId` defaults to
`ec.user.userAccount.partyId` (:542), so a caller that forgets it writes to the user's own party. Marble fixed the
self-service screen by filtering the service's parameter names (UpdateContactInfo.xml:28-36, citing SEC-RTE-81); BOSS's
organization settings say "never ids from the request" and build the map (OrganizationDetail.xml:70-80). The Marble party
edit transition (`<transition name="storeContactInfo"><service-call .../>`, EditParty/UpdateContactInfo.xml:41) and the
template it was copied from (PartyForms.xml:142) still pass the request, since a transition-level service-call has
`in-map=true` (mr-xml-screen.xsd:356). Who can reach those screens: not checked.

**B2-6 and B2-7** are small to fix but wide: each is a parameter shape the framework already handles (`Boolean`
conversion of `true`/`y` at object.rs:586; `List` conversion at validate.rs:291-314), worked around by hand per service.

## 4. Checked and fine

- `edit#ShipmentPackage`, the pack station dispatcher (mr-mantle/service/mantle/shipment/WarehouseTaskServices.xml:2894-2940): five actions, all pack
  edits of one shipment, one permission (`SHIPMENT_PACK`, passed to `posting.begin`), refuses an unknown action
  (`ACTION_INVALID`), and the result carries `resultCode`. A thin dispatcher.
- `change#OfferState` (mr-mantle/service/mantle/humanres/RecruitingServices.xml:620-656): seven actions with per-action authority stated in the description
  ("Each but approve and refuse needs PEOPLE_RECRUIT_EDIT or PEOPLE_HR_EDIT"); approve and refuse go to `record#Decision`.
  Documented, and the approval half is M5.
- `define#*Parameters` interfaces as such: the Moqui pattern Practices §4 prescribes; only the out unions are a finding (B2-4).
- `updateMode` (16 services): one vocabulary, create, update or upsert, default upsert (CatalogImport.js:80, :118;
  ReorderRules.js:210; CatalogImportAdapters.js:34).
- `search#Party` (30) and `find#Party` (30) (PartyServices.xml:16, :74): wide because they are search forms; each
  parameter is a filter.
- `get#OperationCostBasis` (44), `get#DocumentContext` (42): screen context builders; wide by design (the latter's kind
  guess is in B2-3).
- PASS `call#Operation` (mr-pass/service/pass/Facade.xml:3-14, Facade.js:72-87): a transport boundary that checks each
  operation's fields against its schema before calling; the schema copies are B2-1 of the redundancy review.
- JS option objects: `PeriodGuard.guard` (mr-mantle/service/mantle/PeriodGuard.js:117-140) takes 8 options, each
  documented above it; `EntityLib.page`/`pageList` (ledger/EntityLib.js:231-282) take one or two. The functions the
  scan found reading 15 to 34 keys of one argument are row-to-view mappers, not switches.
- Defaulted ids: only 14 app parameters default a party or user from the session (userId 5, partyId 7, ownerPartyId 2);
  `store#PartyContactInfo` is the one that matters (B2-5).

## 5. Covered elsewhere

- B1-10 (redundancy): copied parameter unions in ContentServices, LabelServices, ProductImportServices and
  ProductServices packaging. New here only: IdentifierServices `get#IdentifierContext` and `store#IdentifierPolicy` carry
  the packaging union (29 params) into a second file (IdentifierServices.xml:3, :74), which Practices §4 calls a copy too.
- B2-16 (redundancy): `yes`/`flag`/`truthy` readers accepting different words; B2-6 adds the untyped declarations.
- B2-1 (redundancy): forum and Smithy `input` Map per service, and PASS's schema copies.
- B1-7, B2-2 (redundancy): authorization by caller stack; not repeated.
- M1 (data model): content rework; does not reach Product or Category content (B2-3).
- M5 (data model): approve and refuse actions in offers, purchase and marketing decisions.
- M9 (data model): status changes along `StatusFlowTransition`, including the payment lifecycle actions other than void.
- D2 (data model): lists of ids stored in text fields; B2-7 is about parameters, not stored fields.

## 6. Not checked

- Each of the 341 dispatch-parameter services; sampled about 15 (catalog, content, payment, offers, pack station, import,
  taxonomy, PASS).
- Marble services beyond the contact and catalog paths; PASS beyond the facade.
- `store#KitComponent`'s handling of `operation`; `store#ProductIdentifier` with no `idValue` (B2-2 says "saves", it may
  refuse instead).
- Whether non-admin users can reach Marble's party edit screens (B2-5); runtime behavior of anything (nothing run).
- Java Moqui's list conversion, for the trim proposal in B2-7.
