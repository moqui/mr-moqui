# Data model review: product and inventory

The domain read of [Data-Model-Review](../Data-Model-Review.md) for `mantle.product` and the packages below it
(`.asset`, `.bom`, `.category`, `.cost`, `.feature`, `.issuance`, `.maintenance`, `.quality`, `.receipt`, `.store`,
`.subscription`): 132 entities, 94 legacy and 38 new. Read on 2026-12-12. Paths are relative to
`runtime/components/addon/mr-mantle/` unless they start with a component's name (`mr-boss/`, `mr-marble/`);
`service/mantle/` is left off service paths (`product/Boms.js` is `service/mantle/product/Boms.js`).
`...Extensions.xml` is `entity/product/ProductAndAssetAndCategoryAndIssuanceAndQualityAndReceiptAndStoreExtensions.xml`.
What was not checked is listed at the end of [9](#9-corrections-to-the-first-pass).

## 1. Summary

- Use period ids for the eight scheduled associations and seven further catalog and store links.
  Check the single list-version exception below. Keep settings under their own ids.
- Dropped: all four parallel models of M10; in each the new entities stand on the legacy one. A real pair was
  missed: `ProductDimension` and `ProductUomDimension`.
- Confirmed: one identification entity; ids for the dated settings rows and `AssetMeter`; four content entities into
  `RecordContent`; the nine unused candidates, and ten more.
- Largest work: the eight ids (79 service files, few of them writers); `organizationPartyId` on the stock ledger; an
  `InventoryCount` extension; the batch operation record under R8.

## 2. Keys

### Dated associations (Q1)

The catalog and Commerce services use effective dating as a
feature (impl-commerce §2): a row may start in the future, a change of a row's values from a date ends the row in
effect and starts its successor, and overlap of two rows of one key is checked. One helper does it for the store
entities, `saveDated` (`product/StoreAdmin.js:227-262`: the open row of the key ends at the new row's start `:255-257`,
a new row is created `:260`, a row that starts later is refused `:253`, a row not yet started is deleted when
withdrawn `:234-237`). So for these entities two rows of one natural key at once (the current one with a `thruDate`
ahead and the one that starts then) is the design, and the audit log cannot hold a row that has not started.

| Entity | Key now | Business match | Target key or treatment | Evidence |
|---|---|---|---|---|
| `ProductAssoc` | `[productId, toProductId, productAssocTypeEnumId, fromDate]` | the first three | `productAssocId` | A packaging quantity is changed by a dated successor row, a start in the future allowed, and read at a date (`product/Packaging.js:126-171`, `content(row, s, date)` `:27-60`; its revision is a hash of the dated rows `:20-26`). Kit components are dated with windows compared (`product/ProductPolicy.js:75-100`) and read at a demand's date (`product/SupplyPlanning.js:261-266`); where-used and the BOM import read at `asOfDate` (`product/Boms.js:688`, `:745-747`). |
| `ProductCategoryMember` | `[productCategoryId, productId, fromDate]` | `[productCategoryId, productId]` | `productCategoryMemberId` | The textbook case is real. Read at a date other than now: price rules by category at `validDate` (`product/PriceResolver.js:365-366`, `:510-511`), which is an order's placed date (`order/OrderInfoServices.xml:1372`), a recurrence's occurrence date (`order/SalesRecurrence.js:179`) or a report's as-of date (`product/EffectivePriceList.js:36`); tax rates by category at the document's date (`other/SalesTax.js:49-53`, `:156`). Written with a start ahead and with successors (`store#CategoryMembership`, `product/StoreMerchandising.js:1104-1109`); overlap of two rows of one key checked (`product/CatalogRecords.js:506-513`). |
| `ProductFeatureAppl` | `[productId, productFeatureId, fromDate]` | `[productId, productFeatureId]` | `productFeatureApplId` | It carries `amount` and `recurringAmount`, a price component, read at `validDate` (`product/PriceResolver.js:346-360`, `:517-518`); the same overlap check (`product/CatalogRecords.js:506-513`); the row is found by its `fromDate` (`:337`). |
| `ProductCategoryRollup` | `[productCategoryId, parentProductCategoryId, fromDate]` | the first two | `productCategoryRollupId` | The `fromDate` is the edge's identity in the tree paths BOSS and Marble send (`product/CategoryTree.js:10`, `:101-127`, `:185`); a move at an effective date ends the edge and starts another (`:222-246`), so a category moved away and back has two rows of one key; an edge that starts later can be withdrawn (`:254-264`); overlap checked (`:78-85`). |
| `ProductStoreProduct` | `[productStoreId, productId, fromDate]` | `[productStoreId, productId]` | `productStoreProductId` | Why the port added `fromDate` to the key: publication became effective dated, "a change of template, badge or rank is a new row" (`entity/product/StoreEntities.xml:295-301`). "Starts later" is a state of a product in a store (`product/StoreMerchandising.js:159-165`); publish and withdraw from a time (`:742-771`); a test schedules a publication for tomorrow (`test/product/StorePublication.spec.js:316`); the feed job asks which rows started or ended since its last build (`product/StoreFeeds.js:406-422`). |
| `ProductStoreCategory` | `[productStoreId, productCategoryId, storeCategoryTypeEnumId, fromDate]` | the first three | `productStoreCategoryId` | `saveDated` (`product/StoreMerchandising.js:960-965`), a single-role category replaced from a date (`:966-975`), and the same feed read (`product/StoreFeeds.js:414`). |
| `ProductSubscriptionResource` | `[productId, subscriptionResourceId, fromDate]` | `[productId, subscriptionResourceId]` | `productSubscriptionResourceId` | A change of terms ends the row in effect and starts its successor "so only later purchases take them" (`product/StoreSubscriptions.js:444-448`); `fulfill#ProductSubscriptionResource` takes the row's `psrFromDate` (`product/SubscriptionServices.xml:133`, `:144-148`). |
| `AssetPartyAssignment` | `[assetId, partyId, roleTypeId, fromDate]` | the first three | `assetPartyAssignmentId` | Custody is a history: `replace#AssetPartyAssignment` ends the holder and starts the next (`product/AssetServices.xml:3237-3268`), so an asset handed A, B, A has two rows for A. The history is listed (`mr-boss/service/ironstone/maintenance/Resources.js:117-121`, `humanres/Checklists.js:873`) and read at a separation's effective date (`humanres/Checklists.js:465-468`, `:815`). The same shape as `SalesOpportunityParty` in the order read. |
| `ProductStoreSetting` | `[productStoreId, settingTypeEnumId, fromDate]` | | A dated settings row: `productStoreSettingId` | See the next table. |
| `ProductStoreEmail` | `[productStoreId, emailTypeEnumId, fromDate]` | | A dated settings row: `productStoreEmailId` | See the next table. |
| `ProductParty` | `[productId, partyId, roleTypeId, fromDate]` | `[productId, partyId, roleTypeId]` | `productPartyId` | Read as of now: the other party's item id on an order (`order/OrderServices.xml:816`, `:835`), the catalog index (`product/ProductServices.xml:1125`). |
| `ProductCategoryFeatGrpAppl` | `[productCategoryId, productFeatureGroupId, fromDate]` | the first two | `productCategoryFeatGrpApplId` | A configuration link (`product/CatalogRecords.js:646-652`). One reader passes `validDate` (`product/PriceResolver.js:367-376`, the feature extras of a virtual product's fallback price); retain every period to reproduce a past price. |
| `ProductFeatureGroupAppl` | `[productFeatureGroupId, productFeatureId, fromDate]` | the first two | `productFeatureGroupApplId` | The same (`product/CatalogRecords.js:653-659`). |
| `ProductStoreFacility` | `[productStoreId, facilityId, fromDate]` | `[productStoreId, facilityId]` | `productStoreFacilityId` | Written by `saveDated` with a priority (`product/StoreAdmin.js:710-715`); readers take the rows in effect now (`product/StoreServices.xml:201`, `product/StoreAdoption.js:263`). |
| `ProductStoreParty` | `[productStoreId, partyId, roleTypeId, fromDate]` | the first three | `productStorePartyId` | Staff of a store, no values (`product/StoreAdmin.js:728-733`). Readers other than the staff scope were not checked. |
| `ProductStoreGroupMember`, `ProductStoreGroupParty` | date in key | without the date | `productStoreGroupMemberId`, `productStoreGroupPartyId` | `product/StoreAdmin.js:1148-1153`, `:1161`. |
| `ProductPriceListParty` (new) | `[priceListId, partyId, roleTypeId, fromDate]` | `[priceListId, partyId, roleTypeId]` | The triple, with no dates | One row per list and role, made with the list's own dates (`product/PriceLists.js:196-203`): the dates repeat `ProductPriceList.fromDate` and `thruDate` and go from the entity. |
| `ProductCategoryParty`, `ProductWorkEffort`, `AssetStandardCost` | date in key | | | Nothing writes them ([5](#5-unused-entities)). |

Review `AssetPoolParty` and `AssetPoolStore` too. Their dates are already outside their composite keys.
Require evidence that one state suffices before retaining that design. Otherwise allocate period ids.

Use one period-write path in `saveDated` and `CatalogRecords.js:273–399,733–744`. Preserve scheduled
successors. Serialize by match and reject conflicting overlaps. Test a priority change next month, withdrawing
it and restoring the previous end where it was shortened for that change. Check staff access before, at and
after the boundary. For a virtual product fallback, verify both feature links at the requested pricing date.
For `ProductPriceListParty` the list version already identifies the period (`PriceLists.js:177–203,219–251`). The entity
is new, so there is no Java data to check. A successor or a retirement changes only the list's `thruDate` (`:229`), so
the role's copy of it is wrong from then on: the dates go, and readers take the list's. Copying the roles to a successor
(`:245`) then takes every role of the version it replaces. A role that has to change on a date is a new list version.

Writers that need id-based correction and ending:

| Service | Where | Case |
|---|---|---|
| `store#CatalogRow`, kind `party` | `product/CatalogRecords.js:319-320`, `:398` | A product's party ended (`:389-396`), then added again. |
| `store#CatalogMaster`, kinds `categoryFeatureGroup`, `groupFeature` | `product/CatalogRecords.js:740-743` | `fromDate` is now when not given, so a link ended and made again is a second row. |
| `saveDated` for `ProductStoreFacility`, `ProductStoreParty`, `ProductStoreGroupMember`, `ProductStoreGroupParty` | `product/StoreAdmin.js:255-260`, from `:710`, `:728`, `:1148`, `:1161` | Any save from a new date; a change of `sequenceNum` from a date. |
| Marble's association form | `mr-marble/screen/SimpleScreens/Catalog/Product/EditAssocs.xml:46-50` | Its update and delete post the old key: they post `productAssocId` instead. |

A fault found on the way: `forum/ForumIntegration.js:395-398` reads `ProductStoreProduct` with `one` by store and
product alone, which is not its key and which the entity's description forbids (`entity/product/StoreEntities.xml:
299-300`); `mr-boss/service/ironstone/commerce/Commerce.js:632` counts rows of any period the same way.

**Public paths.** `service/mantle.rest.xml` names a `ProductCategoryMember` (`:377-385`) and a
`ProductSubscriptionResource` (`:416-424`) by `fromDate`, and a `ProductIdentification` (`:396-405`) by its type. Each
path takes the new id in the same change, with no fallback for an old path (R34). The list above it takes the old
fields as parameters. `ProductDimension` (`:387-395`, and its types at `:477`) goes with the entity.

### Dated settings rows and events keyed by their time

| Entity | Key now | New key | What refers to the row by its date today |
|---|---|---|---|
| `ProductCatalogSetting` (new) | `[organizationPartyId, fromDate]` | `productCatalogSettingId` | Readers load the organization's rows and take the latest in effect (`product/CatalogSettings.js:135`, `product/CatalogChecks.js:36`, `product/CatalogRecords.js:100-102`, `product/Costs.js:384`). |
| `ProductVariantSetting` (new) | `[organizationPartyId, fromDate]` | `productVariantSettingId` | `expectedFromDate` is the concurrency token (`product/CatalogSettings.js:236`, `product/ProductServices.xml:180`, `mr-boss/screen/Products/Settings/VariantSettings.xml:31`, `:55`). |
| `ProductPricingSetting` (new) | `[organizationPartyId, fromDate]` | `productPricingSettingId` | `expectedFromDate` (`product/PriceLists.js:469`, `product/PriceServices.xml:445`, `mr-boss/screen/Products/Settings/PricingSettings.xml:32`, `:48`); read at a price's `validDate` (`product/PriceResolver.js:640-642`). |
| `ProductStoreSetting` (legacy, `changeReason` added) | `[productStoreId, settingTypeEnumId, fromDate]` | `productStoreSettingId` | `saveDated` (`product/StoreAdmin.js:999-1004`) and checkout policy, which ends a row by its `fromDate` (`product/StoreCheckout.js:207-222`); a setting may be set from a date ahead. |
| `ProductStoreEmail` (legacy) | `[productStoreId, emailTypeEnumId, fromDate]` | `productStoreEmailId` | The template and addresses of a store's mail of one type from a date: a settings row, written by `saveDated` (`product/StoreAdmin.js:759-764`). |
| `AssetMeter` (legacy) | `[assetId, readingDate]` | `assetMeterId` | The key has no meter in it, so the code refuses two readings of one asset at one time, whichever meters they are (`READING_EXISTS`, `product/MaintenanceResources.js:13`, `:538`), and a work order's completion writes its readings at the finish time (`work/MaintenancePlans.js:2211`). A correction names the row by `correctReadingDate` (`product/MaintenanceResources.js:588-598`). |
| `AssetMaintenanceContent` (legacy) | `[assetMaintenanceId, contentDate]` | Merges (M1) | Marble's maintenance screen updates by the key (`mr-marble/screen/SimpleScreens/Asset/Asset/AssetMaintenance/EditAssetMaintenance.xml:34-36`). |
| `SubscriptionDelivery` (legacy) | `[subscriptionId, dateSent]` | Goes ([5](#5-unused-entities)) | Nothing. |

`ProductIdentifierPolicy`, `FixedAssetClass`, `ProductStoreShippingRate`, `ProductStoreFeed` and
`InspectionTemplateItem` are dated rows with a sequenced id already.
For dated edits replace `expectedFromDate` checks with id and original `lastUpdatedStamp`. Recheck the
schedule under the owner lock before changing a boundary. Preserve the pricing date on historical reads.

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `ProductIdentification` (legacy) with `ProductOtherIdentification` (legacy, sequenced) | `[productId, productIdTypeEnumId]` | Not a rule: the second entity exists because one per type was too narrow (a store's, a market segment's, a parent product's id). Every writer and check carries both: the uniqueness check loops over the two (`product/Identifiers.js:176-185`), `store#ProductIdentifier` takes an `other` flag (`product/CatalogRecords.js:301-308`), delete has a branch for each (`:43-48`). | One entity, `ProductIdentification`, key `productIdentificationId`, with `productStoreId`, `marketSegmentId` and `parentProductId` optional; "one unscoped row per type" stays a check in `store#ProductIdentifier`. Lookups by value are unchanged (index on `idValue`): `shipment/ShipmentServices.xml`, `shipment/Packing.js`, `edi/X12Documents.js`, `facility/FacilityServices.xml`, `GeneralServices.xml`. Two views join it (`entity/product/ProductAndFeatureAndIssuanceAndReceiptViews.xml:51`, `:58`). |
| `AssetIdentification` (legacy) | `[assetId, identificationTypeEnumId]` | In use for one thing, the source key of an imported asset (`AitMntSourceKey`, `product/MaintenanceImport.js:7`, `:24`). A second tag of one type on an asset (a fleet number, a regulator's number) is the same narrowing. | `assetIdentificationId`, low cost (3 service files). |
| `ProductCategoryIdent` (legacy) | `productCategoryIdentId` | Already sequenced, with store and segment. | Keep. |
| `ProductVariantIdentity` (new) | `[baseProductId, featureHash]` | Yes: the key is the guard that a base has one variant per feature combination (`product/Variants.js:175`, `:380-381`, `:434`). The hash is derived, so the row is replaced when a draft variant's features change. | Keep. |
| `ProductStoreCategory` | `storeCategoryTypeEnumId` in the key | One category may have several roles in a store. | Goes with the sequenced id above. |
| `ProductStorePaymentGateway [productStoreId, paymentInstrumentEnumId]`, `ProductStoreShippingGateway [productStoreId, carrierPartyId]`, `ProductStoreShipOption`, `ProductStoreDataDocument [productStoreId, typeEnumId]`, `ProductGlAppl`, `AssetGlAppl`, `ProductFeatureIactn`, `AssetDepreciation [assetId, timePeriodId]` (legacy) | a type or second id | Yes in each; the payment gateway binding is "not dated" on purpose (`entity/product/StoreEntities.xml:284-285`). | Keep. |

Built (December 15): one `ProductIdentification [productIdentificationId]` with `productStoreId`, `marketSegmentId`,
`parentProductId` and `isOther`. The product's own identifier of a type is its row with `isOther` empty, one per type and
unscoped (the check of `store#ProductIdentifier`, `Identifiers.js` `own`); every other row, scoped, a further code of the
type, a slug, or a former value a renumbering keeps for scans, has `isOther` Y. `isOther` is the merge's marker, accepted in review: one unscoped row per type could not
hold beside the former values and unscoped further codes the port already writes, so the legacy split became a field. The
REST path creates and changes a row through `store#ProductIdentifier`, so an own row is never scoped
(`IDENTIFIER_SCOPE_OTHER`). A row keeps its product and type (`IDENTIFIER_TYPE_FIXED`). The service parameter
`productOtherIdentId` is `productIdentificationId`; `ProductParameterOption.productOtherIdentId` (legacy) keeps its name and
refers to the merged entity. `delete#Product` removes every identification. `AssetIdentification [assetIdentificationId]`.
Java's rows import with `java-identifications` (an other one's old id stays in the journal's key map).

`ProductPriceRule`, `ProductStoreShippingRate`, `FixedAssetClass`, `InspectionTemplate` and `ProductStandardCost`
are match tables with a sequenced id and the dimensions as fields: the right form.

### Key names (K3)

| Entity | Key now | New name | Also renamed |
|---|---|---|---|
| `StoreItemFulfillment` | `fulfillmentId` (shared with `GiftCardFulfillment`) | `storeItemFulfillmentId` | `StoreDownloadGrant.fulfillmentId` |
| `StoreRenewalOccurrence` | `occurrenceId` (shared with `ReportOccurrence`) | `storeRenewalOccurrenceId` | `PortalPaymentAttempt.occurrenceId` if it is this one (not checked) |
| `AssetRevaluationPreview` | `previewId` (shared with three) | `assetRevaluationPreviewId` | `PostingOperation.previewId` |
| `StoreRecurringContract`, `StoreRecurringOffer` | `contractId`, `offerId` | `storeRecurringContractId`, `storeRecurringOfferId` | `StoreCheckout.contractId`, `.offerId`, `StoreRenewalOccurrence.contractId`; `EmploymentLetter.offerId` is another thing under the name |
| `ProductCatalogImportKind` | `kindId` (the name `AppInstance`, `DatabaseHost` and `InstanceImage` use for an instance kind) | `catalogImportKindId` | |
| `StoreChannelConnector` | `connectorId` | `storeChannelConnectorId` | `SystemMessageRemote.connectorId` |
| `ProductPriceList`, `ProductPriceRule`, `ProductBomItem`, `ProductCostCalculation`, `ProductStoreShippingRate`, `ProductStoreFeedBuild`, `StoreDownloadGrant` | `priceListId`, `priceRuleId`, `bomItemId`, `calculationId`, `shippingRateId`, `feedBuildId`, `downloadGrantId` | The entity's name in full (`productPriceListId` and so on) | `OrderItem.priceListId`, `.priceRuleId`; `PurchasePolicy`, `ProductPricingSetting` (`defaultPriceListId`); `ProductionRunLine.bomItemId`; `ProductStandardCost.calculationId`; `ProductStoreShippingRate.previousRateId` |
| `ProductCatalogOperation` | `operationKey` | See M6 | |

Built (December 16, K3 batch 4D): every row of the table but `ProductCatalogOperation` (left for M6) is renamed, with the referrers it
names: `StoreDownloadGrant.storeItemFulfillmentId`, `PortalPaymentAttempt.storeRenewalOccurrenceId` (it is this entity's: purpose
`PapShopRenewal`), `StoreRenewalOccurrence.storeRecurringContractId`, `StoreRecurringContract.storeRecurringOfferId`,
`StoreCheckout.storeRecurringOfferId` and `.renewStoreRecurringContractId` (the fields were `recurringOfferId` and `renewContractId`, not
`offerId` and `contractId`), `ProductPriceListParty` and `ProductPriceRule.productPriceListId`, `OrderItem.productPriceListId` and
`.productPriceRuleId`, `PurchasePolicy.productPriceListId`, `ProductPricingSetting.defaultProductPriceListId`,
`ProductionRunLine.productBomItemId`, `ProductStandardCost.productCostCalculationId`,
`ProductStoreShippingRate.previousProductStoreShippingRateId`, the `ProductStoreFeed.activeBuildId` key-map, and the framework
extension field `SystemMessageRemote.storeConnectorId`, now `storeChannelConnectorId`, the field named for its entity (no role). The
prefixed `ProductPriceRule.basePriceListId` and `ProductBomItem.replacesBomItemId` keep their names. `PostingOperation.previewId`
keeps its name: it names a journal or an asset revaluation preview (M6). Service parameters and answers keep the former names: the
price list services map at the boundary (`PriceLists.js` `input` and `answer`), the BOM detail's lines carry `bomItemId` beside
their key, the cost estimate answers `calculationId`, the catalog import kind keeps `kindId` in its configuration, the purchase
policy keeps its field `priceListId` (its column `productPriceListId`), and the BOSS feed build data document keeps
`feedBuildId` (`fieldNameAlias`). `store#ProductPriceList`, `store#ProductPriceRule`, `store#PricingSettings` and `store#BomItem`,
whose parameters come from their entities, declare the former names. The `java-boms` set writes `productBomItemId`. A database made
before this change is cleaned and loaded again (R28).

### Extensions (K5)

| Parent | Fields | Extension | Readers and writers | Recommendation |
|---|---|---|---|---|
| `PhysicalInventory` | The 22 fields of a planned count: `countModeEnumId`, `blindIndicator`, `assigneePartyId`, `plannedDate`, `countSourceEnumId`, `sourceReference`, `countScheduleId`, the seven `scope*` fields and `scopeVersion`, `startedDate`, `startedByUserId`, `submittedDate`, `reviewedDate`, `reviewedByUserId`, `reviewVersion`, `completedDate` (`entity/product/Product...Extensions.xml:130-168`) | `InventoryCount [physicalInventoryId]` | `product/InventoryCounts.js`, `product/InventoryCountServices.xml`, `facility/CountSchedule.js`, `mr-boss/service/ironstone/warehouse/Counts.js`, BOSS `Warehouse/Counts/*` and `NewCount.xml` | Do it. The definition already says which rows have them: "PhysicalInventory rows without [a count mode] are Mantle's immediate postings ... which the count services never list" (`:127-129`). The index on `countModeEnumId, statusId` (`:166`) becomes the extension's. `scrapIndicator` stays (it marks the other kind). No ETL: the fields are new. |
| `PhysicalInventoryCount` | 26 added fields (`:170-211`) | None | The same files | Stay: every one is a fact of the count line, and a legacy line (location, product, lot, quantity) is the same thing with fewer facts. `postReasonCode` and `postMessage` are the post's outcome on the line; fine. |
| `Asset` | The fixed-asset book: `salvageValue`, `depreciation`, `depreciationTypeEnumId`, `yearBeginDepreciation`, `taxDepreciation`, `taxDepreciationTypeEnumId` and the rest of the book fields (legacy), with `FixedAssetClass` and `AssetBookEvent.bookBeforeJson` beside them | Keep on `Asset` | `ledger/FixedAssets.js`, `ledger/AssetBooks.js` | Keep book updates and reversals coordinated with acquisition cost and useful life. Retain depreciation and book event history. |
| `Asset` | `bookable`, `warrantyThruDate`, `warrantyPartyId` (new, equipment only) | Keep on `Asset` | Maintenance and booking | Three fields; leave. |
| `ProductBom`, `ProductBomItem` | `legacyImportComplete`, `legacyImportIssuesJson`, `legacyAssocKey` | The ETL's own map, if the ETL does the conversion ([4](#4-parallel-legacy-and-new-models)) | `product/Boms.js:204`, `:334`, `:748-775` | Depends on the BOM decision. |
| `ProductPrice` | The supplier fields (`quantityIncrement`, `quantityIncluded`, `preferredOrderEnumId`, `supplierRatingTypeEnumId`, `standardLeadTimeDays`, `canDropShip`) and `sourceOrderId`, `sourceOrderItemSeqId` (new) | `SupplierProductPrice [productPriceId]` | Sourcing, awards, planning | Not proposed (legacy, 383 mentions); noted because the two new fields follow the same split. |

Built (December 15): `InventoryCount [physicalInventoryId]` holds the 22 fields (`blindIndicator` stored as `isBlind`, Q9;
the services keep the parameter), `PhysicalInventoryAndCount` reads a count whole, and `InventoryCounts.js` `writeCount`
splits a change between the two rows. The extension has no organization of its own: outside the count services it is read
only through the view, whose `PhysicalInventory` member the organization filters bound, so K5's protection is carried by
the parent's filter.

## 3. Merges

### Content (M1, Q2)

| Entity | Result | Facts of its own, and what refers to it |
|---|---|---|
| `ProductContent` (legacy) | Stays | `locale`, `productFeatureId`, `productStoreId`, `sequenceNum`, dates, and the translation review set (`sourceProductContentId`, `reviewedSourceRevision`, `reviewedByUserId`, `reviewedDate`). Referred to by `StoreDownloadGrant.productContentId` (unique with the order line, `entity/product/StoreEntities.xml:770`), `ContentEditConflict` (`product/Content.js:340`), and copied for a variant (`mr-boss/service/ironstone/products/Catalog.js:363-382`). |
| `ProductCategoryContent` (legacy) | Stays | The same set for a category. |
| `AssetContent` (new) | Merges | Plain shape. Written by `AssetRecordServices.create#AssetContent` (through `mr-boss/service/ironstone/shared/RecordFilesServices.xml:64`); read through the record files map (`party/CommunicationServices.xml:2330`) and `mr-boss/service/ironstone/manufacturing/WorkCenters.js:280`. A registered record type with its own rule (`entity/party/CommunicationEntities.xml:481`, `party/RecordLinkTypes.js:47`, `party/CommunicationServices.xml:2789`). |
| `QualityInspectionContent` (new) | Merges | Plain shape. `product/QualityServices.xml:524-551`, `product/Quality.js:26`; the files map (`party/CommunicationServices.xml:2331`); its rule at `:2796`. |
| `ProductBomContent` (new) | Merges, with one field to place | Not quite plain: `locale`, `fromDate`, `thruDate`, a type of two values (`BomctDocument`, `BomctInstruction`, `product/Boms.js:781`), and a `contentLocation` of `text-long`. `RecordContent` has the dates; `locale` needs a nullable field there or goes (whether anything reads it was not checked). Written at `product/Boms.js:779-800`; the files map (`party/CommunicationServices.xml:2312`); its rule with `ProductBomItem` (`:2956`). |
| `AssetMaintenanceContent` (legacy) | Merges in the ETL | Plain shape under a `[assetMaintenanceId, contentDate]` key. `product/EquipmentServices.xml:117-140`, Marble's `EditAssetMaintenance.xml:34-36`, `:61`; the files map (`party/CommunicationServices.xml:2314`). |
| `ProductReviewImage` (new) | Stays | `[productReviewId, imageSeqId]`: a scanned image served to the public by its `digest` (unique), with size and type. Not a record's file in the convention's sense. |
| `ProductStoreWikiContent` (legacy) | Stays; not content | Maps a store's template role to a wiki page (`product/StoreAdoption.js:170`). |
| `ProductClassContent` (legacy) | Unused ([5](#5-unused-entities)); not content | Which content types a product class has. |

The same caution as the other reads: the three that merge are each a registered record type with its own
visibility rule, so `RecordContent` decides by the owner's type.

### Notes (M2, Q3)

The domain has no `*Note` entity; nothing to convert. (BOSS shows notes on an asset,
`mr-boss/screen/Warehouse/Inventory/AssetDetail.xml:20`; how they are stored was not checked.)

### References to any record (M3)

| Entity | Fields now | Points at | Proposal |
|---|---|---|---|
| `ContentEditConflict` | `contentEntityName` (`text-medium`), `contentId` | `ProductContent`, `ProductCategoryContent` (`product/Content.js:178`, `:340`) | `recordEntityName`, `recordId`. |
| `ProductCatalogOperationItem` | `resultEntityName`, `resultRecordId`, and `resultProductId` beside them | A `ProductPrice` for a price change (`product/PriceChanges.js:226-232`), a product for variants and imports | `resultRecordEntityName`, `resultRecordId`; `resultProductId` is a typed convenience and stays. |
| `ProductStandardCostComponent` | `sourceEntityName`, `sourceId` (`text-long`), `sourceFromDate`, `sourceFingerprint` | `ProductPrice` (`product/Costs.js:83`, `:526`), `ProductPriceRule` (`:528-532`); the others (rates, BOM items) were not checked | `sourceRecordEntityName`, `sourceRecordId` as an `id`. `sourceFromDate` is there for sources keyed by a date (the rate rows of the work domain); it goes when they have ids. |
| `PhysicalInventory` | `sourceReference` (`text-medium`) | "The record the request came from, such as the shipment of a short pick" (`entity/product/Product...Extensions.xml:139-140`) | If only shipments, `sourceShipmentId`; else the pair. Not checked which. |
| `QualityInspection` | `sourceTypeEnumId` with `shipmentId`, `assetReceiptId`, `orderId` and `orderItemSeqId`, `returnId` and `returnItemSeqId`, `workEffortId`, `productionRunLineId`, `productionQualityGateId`, `demandOrderId` and `demandOrderItemSeqId` | Typed foreign keys, several of them two-part | Keep: the convention holds one single-key id, and these are joined in the inspection lists. |

### Policies and settings (M4)

As built (December 14): the organization is a field, the author is `createdByUserId`, filled by the engine, and
`changeReason` says why a row started. Ending a row leaves its reason alone: why it ended is the change reason of
`thruDate` in the audit log, which also has who changed a row that is edited in place. The older writers that put the end's
reason in `changeReason` (price lists, price rules and prices, BOM lines, standard costs, inspection items, store feeds,
work center rates, capacities and alternates, page redirects, supplier risks) end through `EntityLib.endRow`, which writes
`thruDate` with `thruDate_changeReason` (December 15; spec `PolicyEnds`).

| Entity | Key now | Differs from the one form |
|---|---|---|
| `ProductCatalogSetting`, `ProductVariantSetting`, `ProductPricingSetting` | sequenced | In the form. `ProductCatalogSetting.idPolicy` is a code (`internal`, `manual`, `product/CatalogSettings.js`); `requiredFields` and `copyFields` are lists of field names, fine as text. |
| `ProductIdentifierPolicy` | `productIdentifierPolicyId` | In the form; `enabled` for `disabled` (Q9); three codes ([6](#6-fields)). |
| `ProductStoreSetting` | `productStoreSettingId` | In the form, as a name and a value by an enumeration, validated by type in code (`settingTypes`, `product/StoreAdmin.js`); the checkout policy is a set of these rows. The store's `PartySetting`. A setting keeps the reason it started for; why it ended is the audit log's, which the store's History shows. |
| `FixedAssetClass`, `ProductStoreFeed` | sequenced | No author; `FixedAssetClass` no reason either. |
| `ProductStoreShippingRate` | `shippingRateId` | In the form, with a `previousRateId` chain. A rate keeps the reason it started for; why it ended is the audit log's, which the store's History shows. |

### Approvals and decisions (M5, Q4)

| What | Subject and revision | Outcome, who, when, why | No place in the one model | Self-approval today |
|---|---|---|---|---|
| `ProductStandardCost` approval columns | The estimate; no revision (an approved estimate is immutable, `product/Costs.js:213`) | `state` to `approved`, `approvedByUserId`, `approvedDate`, `changeReason` (`:380-421`) | `approvedPdfLocation` (the stored print) | Refused when the approver is the drafter, the last editor, or the creator or editor of any component, unless `ProductCatalogSetting.allowCostSelfApproval` is `Y` (`:384-388`). The author list is read from four user-id columns, not a text list. |
| `PhysicalInventory` review | The count at `reviewVersion` | `reviewedByUserId`, `reviewedDate`; per line `approvedDelta`, `reviewedByUserId`, `reviewedDate` | The per-line approved quantity | Not checked. |
| `QualityInspection` verification | The inspection | `verifiedByUserId`, `verifiedDate` | | Not checked. |
| `ProductPriceList` publication | The list at a `publicationToken` (a fingerprint of its rules and roles, `product/PriceLists.js:408-415`) | `state` to `published`; no approver recorded | | No separation: the editor publishes. |
| `ProductReview` moderation | The review | A status change, reason in the audit log, "no decision record" by design (`...Extensions.xml:52-53`) | | Not an approval of an insider's work. |

The standard cost approval is the one that belongs in `Approval` and `ApprovalDecision`: it already has the policy
switch and the separation rule. The count review is a step of the count's own workflow and can stay as columns.
**Built (December 15, R43):** the kind `AakStandardCost` on `ProductStandardCost`, its authors contributors,
`ProductCatalogSetting.allowCostSelfApproval` its self-approval policy; `approvedByUserId` left the entity
([Accounting 3.5](Accounting.md#35-approvals-and-decisions-m5-q4)).

### Operation keys (M6)

Product services use two operation records.

| Record | Used by | Retry made safe by |
|---|---|---|
| `PostingOperation`, through `ledger/EntityLib.js` | Commerce and the catalog record services: `product/StoreMerchandising.js:19`, `:789-790` (a publication batch, its results answered again on a retry), `product/CatalogRecords.js:82`, `:216-222`, `product/StorePromotionServices.xml`, `product/StoreChannelServices.xml`; revaluation (`ledger/AssetBooks.js:262`) | The receipt, as the accounting read found. |
| `ProductCatalogOperation [operationKey]` with `ProductCatalogOperationItem [operationKey, itemSeqId]` | Batches with a result per row: price changes (`product/PriceChanges.js:9-10`), catalog imports (`product/CatalogImport.js`), labels (`product/Labels.js`), method transfer (`product/MethodTransfer.js`), and BOSS's variants, imports and price notices, which write the two entities directly (`mr-boss/service/ironstone/products/Variants.js:211-246`, `Imports.js`, `PriceNotices.js`) | The key is the primary key, so a second create fails; an item is locked and skipped when it has a result (`product/PriceChanges.js:219-222`; `product/CatalogImport.js:66`, `:104`, `:189`). No race found. |

| Entity | Field | Type | Unique index | Note |
|---|---|---|---|---|
| `ProductCatalogOperation` | `operationKey` | `id` | the key | Eight `operationType` values in text (`import`, `variants`, `price-change`, `labels`, `bom-import`, `price-notice`, `price-import-notice`, `import-notice`); `state` holds a different progress code by type (`staged`, `mapped`, `validated`, `prepared`; `rendered`, `printed`, `render-failed`, `print-failed`). |
| `AssetBookEvent` | `operationKey` | `id` | none | Stands on the `PostingOperation` receipt. The service accepts a key of up to 255 characters (`ledger/AssetBooks.js:243`) and the column holds 40: the one type M6 asks for matters here. |
| `AssetRevaluationPreview`, `ProductCostCalculation` | `inputFingerprint`, `requestJson`, `expiresDate`, `complete` | | | Two of the four "review, then confirm" entities; `ProductStandardCost.calculationId` and `PostingOperation.previewId` point at them. Keep both entities. Use M6 confirmation checks and receipts. Recheck locked valuation inputs before posting and return the original draft cost on a successful replay. |

Keep the batch and items of `ProductCatalogOperation` in an extension of the scoped F7 receipt (#45).
Use the stored operation key. The proposed names are `OperationBatch` and `OperationBatchItem` because
labels, method transfer and price notices are not catalog operations; the publication batch
(`product/StoreMerchandising.js:773-800`) is then the same thing done the other way and can use it. `operationType`
becomes a `*Code`; `state` a `stateCode` the owning service defines; `result` on the item a `resultCode` (`ready`,
`valid`, `invalid`, `staged`, `applied`, `created`, `failed`, `stale`, `unavailable`).

Built (December 16, 4E): a batch is an extension of the receipt that made it (#45, `EntityLib.claimBatch`): an
`OperationReceipt` of kind `catalog` (the batch's `operationType`, the caller's key, the owner or none as scope, the
request's hash), completed with the batch's creation, and the batch's `operationKey` (`id-long`, `one-nofk` to the
receipt) is the receipt's scoped key, the handle the later steps and screens name. A retry of the same request answers
the same batch; another under the caller's key is refused with the API's own words. Import stage (the derived
`import-` key; the same file again is the same import), labels (a random key), price-change preview (the caller's key;
the same review again now answers the first, where it was refused, and replaces `FindProduct.xml`'s own lookup; another
review under the key is "Use a new operation key"; a caller's key waits on the organization before the claim, and the
review's date is checked after the replay, so a repeat of a review dated now answers the first once that moment passes)
and BOSS's variant batch (the caller's key; the start answers the
handle, which the builder screens carry; a handle given again is the same batch). Stored files use the key without its
`@scoped:` namespace in their path. Not built: the notice and BOM-import markers (`price-notice`,
`price-import-notice`, `import-notice`, `bom-import`) keep keys of their own on the entity, as they are not a user's
operation (written by jobs, deduplicated across users); `submittedByUserId` and `submittedDate` stay on the batch, read by
its access checks and lists; the `OperationBatch` names and the `*Code` fields are not made (a rename across Product and
BOSS left for its own change). Evidence: `ProductPricePolicy.spec.js`, `ProductCatalogImport`, `ProductLabels`, BOSS
`ProductsVariants`, `ProductsPricing`, `ProductsTools`, mr-marble `CatalogPrices`.

### Queues, deliveries and reuse (M7, M9)

| Entity | Has | Proposal |
|---|---|---|
| `StoreItemFulfillment` | `tries`, `nextTryDate`, `failureCode` (an `id`), `failureMessage`, a step enumeration | The one field set: `attemptCount`, `nextAttemptDate`, `lastError`. Stays its own entity (Q8). |
| `StoreRenewalOccurrence` | `attemptCount`, `nextRetryDate`, `firstFailureDate`, `failureCode`, `failureMessage` | `nextAttemptDate`, `lastError`. |
| `ProductStoreFeedBuild` | `failureCode` (`text-short`), `failureText` | The same names. |
| `StoreRecurringContract` | `consentDate`, `consentMethodId`, `consentTermsVersion`, `consentEvidence`, `consentPaymentId`, `consentEndedReason` | A payment mandate, not a consent to be messaged: stays, outside `PartyConsent`. `consentEndedReason` is a code (`PARTY_MERGED`, `METHOD_ENDED`). |
| `ProductReview`, `Product`, `InspectionTemplate`, `QualityInspection`, `PhysicalInventory`, `PhysicalInventoryCount` | `statusId` | The right form already. |

## 4. Parallel legacy and new models

None of the four areas is a new model beside a legacy one. In each the new entities are a layer that stands on the
legacy entity, which stays the record. That changes what the user has to decide: not "which side is the record" but
whether a legacy entity that only the layer reaches keeps its shape.

### Prices

| Side | Entities | Written by | Read by |
|---|---|---|---|
| Base price (legacy) | `ProductPrice` (`productPriceId`, sequenced, dated fields) | `store#`, `replace#`, `expire#ProductPrice` (`product/PriceServices.xml:17-69`, `product/PricePolicy.js`; a change is a dated successor, `:355`); bulk changes (`product/PriceChanges.js:226`); supplier prices from an award or agreement (`order/Awards.js:49`, `order/Sourcing.js`, `party/PurchaseAgreements.js`, `party/SalesAgreements.js`); `mr-boss/service/ironstone/products/Prices.js` | `get#ProductPrice`: `PriceResolver.js` `resolve` picks the dated `PptCurrent` row, else `PptList` (`product/PriceResolver.js:416-446`); costs (`product/Costs.js:468`, `:519-532`), planning (`product/SupplyPlanning.js`), drop ship, sourcing |
| The extension point (legacy) | `ProductPriceModify`, `ProductPriceModifyParameter` | Seed data only: one row, `priceModifyId="ProductPriceList"` (`data/10-seed/InventoryAndQuality.xml:179-180`) | The modifier loop of `get#ProductPrice`, `get#StoreProductPrice`, `get#SellerProductPrice` (`product/PriceServices.xml:221-237`, `:612`, `:672`); the parameters through the `parameters` relationship (`:227`) |
| Price lists (new) | `ProductPriceList`, `ProductPriceRule`, `ProductPriceListParty`, `ProductPricingSetting` | `store#ProductPriceList`, `store#ProductPriceRule`, `publish#`, `retire#` (`product/PriceServices.xml:355-456`, `product/PriceLists.js`) | `modify#ProductPriceList` (`product/PriceServices.xml:457-462`), which is the registered `ProductPriceModify` service: `applyList` (`product/PriceResolver.js:626-690`) |
| Promotions (legacy) | `ProductStorePromotion`, `ProductStorePromoParameter`, `ProductStorePromoProduct`, `ProductStorePromoCode`, `ProductStorePromoCodeParty` | `product/StorePromotions.js:23-27` (Commerce's editor), `product/PromotionServices.xml` | The registered promotion services (`data/15-seed-initial/ServicesAndJobs.xml:7-11`), `check#OrderPromotionLimits` |

Whether the new side reads the legacy side: yes. A price rule's base is a fixed price, another list, the standard
cost, or a typed `ProductPrice` row (`baseType === "typed"`, `product/PriceResolver.js:553-560`); a list overrides the
base price only when one is eligible, and the result keeps the `productPriceId` it came from (`:611`).

Proposed state: `ProductPrice` still the record; `ProductPriceModify` and its parameters still the record (a registry
of modifier services, as `ProductStoreApprove` is for order validation); the promotion entities still the record. No
ETL beyond a copy. `ProductPrice` is the one entity here with two jobs (a sales price and a supplier's offer with
lead time, increments and drop-ship terms, `entity/product/ProductEntities.xml:717-724`); splitting it is not
proposed (383 mentions).

### Bills of material

| Side | Entities | Written by | Read by |
|---|---|---|---|
| Legacy | `ProductAssoc` of type `PatMfgBom` on a manufactured product | Marble's association form, by entity-auto (`mr-marble/screen/SimpleScreens/Catalog/Product/EditAssocs.xml:46-50`); the catalog row service refuses the type (`product/CatalogRecords.js:346-347`) | The legacy run services (`work/ManufacturingServices.xml:508-512`, `:836-840`), where-used (`product/Boms.js:688`), the import below |
| Legacy, a different thing | `ProductAssoc` of type `PatMfgBom` on a `PtPickAssembly` product: a kit's components | `store#KitComponent` (`product/ProductServices.xml:72`, `product/ProductPolicy.js:75-100`) | Shipping and packing (`shipment/ShipmentServices.xml:1131`, `shipment/Packing.js:133`, `mr-boss/service/ironstone/warehouse/Packing.js:211`), reservation (`product/AssetServices.xml:225`, `:295`, `:442`), planning (`product/SupplyPlanning.js:261-266`) |
| New | `ProductBom`, `ProductBomItem`, `ProductBomContent` | `product/BomServices.xml`, `product/Boms.js`, `product/MethodReleases.js` | Production orders, standard cost (`product/Costs.js`), quality templates (`InspectionTemplate.productBomId`) |

How the conversion works (`import#LegacyBom`, `product/BomServices.xml:314`, `product/Boms.js:715-778`): a user starts
it for one product, from Marble's Find BOMs or a legacy run (`mr-marble/screen/SimpleScreens/Manufacturing/Bom/
FindBom.xml:83`, `Run/EditRun.xml:143-147`) or BOSS (`mr-boss/service/ironstone/products/MethodServices.xml:202`). It
makes the `ProductBom` for the product, organization and method `MAIN` if there is none, then for each `PatMfgBom`
row in effect at `asOfDate` makes a draft `ProductBomItem` (role `BmirConsume`, the quantity, sequence, scrap factor
and instruction copied), each in its own transaction. `legacyAssocKey` is the JSON of `[productId, toProductId,
String(fromDate)]` (`:748`) and is the retry check: a row whose key is already on the BOM is skipped (`:749`).
Components that fail are kept in `legacyImportIssuesJson` and `legacyImportComplete` is `N` until a user acknowledges
them (`:204`); a BOM with `N` cannot be released (`:334-335`). A kit is refused ("Kits retain their dated Kit
components", `:718-719`). The `ProductAssoc` rows are left as they are, so a legacy run of the product still works.

The new side reads the legacy side only in that import and in where-used.

What else uses `ProductAssoc`: variants (`PatVariant`: `product/Variants.js:403`, `product/PriceResolver.js:313`,
`product/StoreReviews.js:376`, `:838`, `product/AssetServices.xml:355`, Marble's return and pick screens), packaging
(`PatPackagingFor`: `product/Packaging.js`, `shipment/StockAdjustments.js:371`,
`mr-boss/service/ironstone/products/Suppliers.js:62`, `:95`), spare parts (`PatSparePart`:
`work/MaintenanceMaterials.js:150`), substitutes (`PatEquivalent`, `PatReplacement`: `order/OrderChanges.js:327`,
`work/ProductionChanges.js:167`), merchandising links (`product/StoreMerchandising.js:29`, `product/ShopCatalog.js:33`)
and four view entities. It is the general product-to-product association and stays.

Proposed state: `ProductAssoc` still the record for every type but the manufacturing BOM of a product that is not a
kit. For those rows the user chooses: (a) the ETL does what `import#LegacyBom` does for every product with such rows
(a draft BOM the user reviews and releases), the rows stay as history, and Marble's form stops writing the type; or
(b) as today, the legacy run and its BOM stay usable and the import stays a user's action. With (a),
`legacyAssocKey`, `legacyImportComplete` and `legacyImportIssuesJson` are migration facts on a business entity; they
could be in the ETL's own map and off `ProductBom` and `ProductBomItem`. Whether the legacy run services stay is the
work read's question.

Built (#44, the recommendation): the import set `java-boms` converts the rows that convert cleanly, the lines in effect
at the cutoff, into a draft BOM per product of its owner organization and method `MAIN`. Each line's `legacyAssocKey` is
the id `java-merchandising` gives its `ProductAssoc` row, which stays as history, so `import#LegacyBom` passes over it.
A line that does not convert fails for review in the journal and is listed in the BOM's `legacyImportIssuesJson`
(`legacyImportComplete` N); the per-product action handles it. A product of no internal owner, of no quantity unit or
with a `MAIN` BOM installed keeps all its lines for the action ([docs/tools/Database.md](../../../docs/tools/Database.md#the-java-import-sets)).

### Standard cost

| Side | Entities | Written by | Read by |
|---|---|---|---|
| Legacy | `AssetStandardCost [assetId, assetStandardCostTypeEnumId, fromDate]` | Nothing in MR Moqui (no service, screen, script, data file or test names it). Nothing in Moqui Java either: `rg -w AssetStandardCost ../moqui/runtime/component` finds only its definition | Nothing |
| New | `ProductStandardCost`, `ProductStandardCostComponent`, `ProductCostCalculation` | `product/CostServices.xml`, `product/Costs.js` (draft `:245`, `:1019`; approve `:380-421`) | Price rules with a standard base (`product/PriceResolver.js:565-569`), production receipts, revaluation (`AssetBookEvent.productStandardCostId`), `OrderItem.productStandardCostId` |

The new side does not read the legacy side; the legacy entity is per asset, the new one per product, organization
and optional facility. Proposed state: `AssetStandardCost` commented out (it joins the unused list,
[5](#5-unused-entities)); its type enumeration `AssetStandardCostType` goes with it if nothing else uses it (not checked).

### Paid access

| Entity | What it is | Written by | Read by |
|---|---|---|---|
| `SubscriptionResource` (legacy) | A thing access is sold to, with its handler service names | `store#SubscriptionBinding` for forum sites (`forum/ForumIntegration.js:255`), data | `fulfill#ProductSubscriptionResource`, the expiry job, the handlers (`forum/EntitlementServices.xml`, `product/TenantSubscriptionServices.xml`) |
| `ProductSubscriptionResource` (legacy) | The term a product grants on a resource | `store#ProductSubscriptionResource` (`product/StoreSubscriptions.js:444-520`) | `product/SubscriptionServices.xml:81`, `:144-148`; `product/ShopSubscriptions.js:113`, `:589`; `product/ShopFulfillment.js:95`, `:102`; `order/OrderServices.xml:1903`; `party/ShopCustomer.js:464` |
| `Subscription` (legacy) | One granted term of access for a party | `fulfill#ProductSubscriptionResource` (`product/SubscriptionServices.xml:119-222`), called on order approval (`:33-117`) and by the Shop renewal (`product/ShopSubscriptions.js:601-607`) | The expiry jobs (`product/SubscriptionServices.xml:224-300`), forum entitlement (`forum/ForumIntegration.js:304`), Sales' recurring list (`order/SalesRecurrence.js:43`, `:612`), BOSS and PASS subscription screens |
| `SubscriptionDelivery` (legacy) | A sent issue of a subscription | Nothing | Nothing (and nothing in Moqui Java) |
| `StoreRecurringOffer` (new) | A store's fixed plan for a paid-access product | `product/StoreSubscriptions.js` | Checkout, the contract |
| `StoreRecurringContract` (new) | A customer's accepted plan: price, payment method and consent, paid-through date | `product/ShopSubscriptions.js` | Renewals, the customer's and the store's screens |
| `StoreRenewalOccurrence` (new) | One due period: the renewal order, its payment attempts | `product/ShopSubscriptions.js` | The renewal job |

The new side stands on the legacy side: a contract's `contractId` is the `resourceInstanceId` of every `Subscription`
it pays for (`entity/product/MaintenanceAndSubscriptionEntities.xml:410-411`; `product/ShopSubscriptions.js:301`,
`:607`), and `StoreItemFulfillment.subscriptionId` and `StoreRenewalOccurrence.subscriptionId` name the term a paid
line activated. The contract is the billing agreement; `Subscription` is the access it buys.

How it relates to the other repeated billing (M9): the contract does not bill by itself. It makes a recurring base
order (`clone#Order`, purpose `OrpRecurringTemplate`, `recurCronExpression` set: `product/ShopSubscriptions.js:
678-687`), the order recurrence worker `create#RecurringOrders` hands each Shop base to `dispatch#Renewal`
(`:751`), and the renewal order is a clone of the base (`:792`). So there are two repeated billing engines, not four:
order recurrence (the `recur*` fields, proposed by the order read as `OrderRecurrence`), with the Shop contract a
layer on it that adds the payment consent, retries and the period claim; and `InvoiceSchedule`, which only
`account/RecurringInvoices.js` uses, for an invoice with no order. `Subscription` is not billing. No merge is
proposed; `StoreRecurringContract.baseOrderId` should become a reference to the `OrderRecurrence` extension when that
is made.

Proposed state: `Subscription`, `SubscriptionResource` and `ProductSubscriptionResource` still the record;
`SubscriptionDelivery` commented out.

## 5. Unused entities

Searched for each: the entity's name as a word in every service, script, screen, template, data file, test and Rust
source of `runtime/components/addon`, `base` and `test` and of `crates/` (definitions and documents left out), then
the relationships and masters that could reach it without its name. "Java" is the same search of
`../moqui/runtime/component` outside the entity definitions.

The first pass's candidates:

| Entity | Result | Evidence |
|---|---|---|
| `ProductClassContent`, `ProductClassDimension`, `ProductClassFeature`, `ProductClassFeatureGroup`, `ProductClassUomDimension` | Confirmed unused | Named only in `entity/product/ProductEntities.xml:351-392`. No relationship from `Product` or the enumeration reaches them. |
| `ProductParameterOption`, `ProductParameterProduct` | Confirmed unused | Named only in their definitions. |
| `ProductWorkEffort` | Confirmed unused | Its definition only (`:819`); Java: release notes only. |
| `AssetPaymentMethod` | Confirmed unused | Its definition only. |

Others that nothing writes and nothing reads (for decision R2):

| Entity | Evidence |
|---|---|
| `ProductParameter`, `ProductParameterValue` | Definitions only. With the two above and the next row, the whole parameter set is unused. |
| `ProductParameterSet` | Named in the reference check of `delete#Contact` (`party/ContactBookServices.xml:1200`) and as the target of `OrderItem.productParameterSetId`, which nothing sets (the field is the order domain's). Java: release notes only. |
| `ProductDbForm` | Definition only (`:453`). Java: release notes only. |
| `ProductGeo` | Its definition and `Product`'s `geos` relationship and master detail (`:182`, `:270`); nothing reads or writes rows. Java: no code. |
| `ProductCalculatedInfo` | Definition only; Java: no code. The first pass's D4 names it as the pattern for recomputed values: the pattern is sound, but this entity has never been written. |
| `AssetStandardCost` | Definition only; Java: no code ([4](#4-parallel-legacy-and-new-models)). |
| `SubscriptionDelivery` | Definition only; Java: no code. |
| `ProductCategoryParty` | Read in two places that only ask "is there a row": the unused-category check (`product/CategoryTree.js:281`) and the reference check of `delete#Contact` (`party/ContactBookServices.xml:1201`). Nothing writes it. Java: no code. |
| `AssetIssuanceParty` | The reference check of `delete#Contact` only (`party/ContactBookServices.xml:1198`). Retain under R2. |

Checked and in use, though thin: `ProductPriceModifyParameter` (read through `ProductPriceModify`'s `parameters`
relationship, `product/PriceServices.xml:227`; no rows in the seed data); `ProductStoreApproveParam`;
`ProductStoreWikiContent` and `ProductStoreWikiSpace` (`product/StoreAdoption.js:170`); `AssetRegistration`
(`product/MaintenanceResources.js`, `mr-marble/screen/SimpleScreens/Asset/Asset/AssetRegistrations.xml`);
`ProductMaintenance` and `ProductMeter` (`product/CatalogRecords.js:248-257`, `work/MaintenancePlans.js`);
`AssetPool`, `AssetPoolParty`, `AssetPoolStore` (`product/AssetPools.js`); `ProductStorePromoCodeParty`;
`ProductFeatureIactn`; `AssetMaintenanceOrderItem`; `AssetGlAppl` and `ProductGlAppl` (`other/BudgetServices.xml`).

The original read found two dimension models. The table records the reads before B4.

| Entity | Written by | Read by |
|---|---|---|
| `ProductDimension` with `ProductDimensionType` (legacy, "to be deprecated by ProductUomDimension", `entity/product/ProductEntities.xml:475-477`, `:488-490`) | Marble's product form, by entity-auto (`mr-marble/screen/SimpleScreens/Catalog/Product/EditProduct.xml:101-109`), demo data | Shipping weight: `shipment/ShipmentServices.xml:1944`, `:1949`, `shipment/CarrierServices.xml:1043`, and new code too, `product/StoreCheckout.js:420`; `product/ProductServices.xml:320`; the catalog check (`product/CatalogChecks.js:348`) |
| `ProductUomDimension` (legacy, the replacement) | The catalog row service (`product/CatalogRecords.js:235-239`) | Putaway (`facility/Putaway.js:109`), cost allocation (`ledger/AssetCosts.js:216`), the catalog check (`product/CatalogChecks.js:304`) |

B4 moved shipping weight to `ProductWeights.js` with a fallback to `ProductDimension`. BOSS shows the legacy rows too
(`mr-boss/service/ironstone/products/Catalog.js:148`), and the REST paths write them. Move Marble's form
and demo data to `ProductUomDimension` (#43). Map the twelve legacy dimension types, resolve conflicting
values or units and check weight and rating parity before dropping the fallback and legacy definitions.
The import set `java-product-dimensions` converts Java's rows: the twelve legacy types are `UomDimensionType` ids, a
row the same as Java's own unit dimension of the product and type is excluded and one with another value or unit fails
for review (`dimension-conflict`).
Built (#43): Marble's form, the demo data, `clone#Product`, the catalog check, BOSS's product view and the sales data
documents use `ProductUomDimension`; the fallback, `ProductDimension`, `ProductDimensionType`, their view and REST paths
are gone. An MR database made before this change that holds `ProductDimension` rows (from Marble's old form, say) is
disposable (R28): its weights are not carried over, and shipping reads no weight for those products until they are
entered again as unit dimensions.
Keep `AssetMeter` despite its deprecation note (`entity/product/MaintenanceAndSubscriptionEntities.xml:115`).
Maintenance services use it for meter readings.

## 6. Fields

### The organization (D1, Q7)

| Entity | Has | How the organization is found for an existing row |
|---|---|---|
| `AssetReceipt`, `AssetIssuance`, `AssetDetail` | No party field | Through `Asset.ownerPartyId`, and that is not safe for history: a serialized asset's owner is set to the customer when it is issued and put back on a reversal (`product/AssetServices.xml:1975`, `:2151`, `:2809`), and `update#Asset` may change it (`:500`). These three are the stock ledger and should carry `organizationPartyId`, set when written. The ETL takes the asset's owner where it is an internal organization, else the facility's owner. |
| `PhysicalInventory` | `partyId` (who counted), `assigneePartyId` | The facility's owner; the count services scope by facility. Gains `organizationPartyId`. |
| `AssetReservation` | No party field | The order part's vendor; follows the order read's rule for `OrderPart`. |
| `AssetMaintenance`, `AssetMeter` | No party field | The asset's owner; records of a thing, not documents. Leave. |
| `Subscription` | `subscriberPartyId`; the order and store | The store's organization, or the order's vendor for a storeless one (`order/SalesRecurrence.js:612`). Gains `organizationPartyId`. |
| `StoreRecurringOffer`, `StoreRecurringContract`, `StoreRenewalOccurrence`, `StoreItemFulfillment`, `StoreDownloadGrant`, `ProductStoreFeed`, `ProductStoreFeedBuild`, `ProductStoreShippingRate`, `ProductStorePromotion`, `ProductReview` | `productStoreId` | `ProductStore.organizationPartyId`. The rule asks for the column on the transactional ones (contract, occurrence, fulfillment, grant, review); all new but `ProductReview`, so no ETL beyond that one. |
| `Asset`, `Product`, `ProductCategory`, `ProductFeature`, `ProductFeatureGroup`, `AssetPool`, `Lot`, `Container` | `ownerPartyId` (`mfgPartyId` on `Lot`, none on `Container`) | Master records, not transactions: `ownerPartyId` is the owner now and `_NA_` means shared. Outside the rule; the name stays. |
| `ProductCatalogOperation` | `ownerPartyId` | It is the organization; rename with the M6 change. |
| `ProductPrice` | `vendorPartyId`, `customerPartyId` | A price is a rule between two parties, not a document. Leave. |

**R1.** Preserve distinct stock movements and ownership on each receipt, issuance and detail even when
the invoice is shared. Reconcile quantities and costs per owner. A transfer within one organization still
has one owner. Price lists have an organization and direction. Intercompany pricing can use a sales list of one
and a purchase list of the other already (`product/PriceLists.js:186-188`). A fixed asset sold to a sister company
is a disposal `AssetBookEvent` of the seller (`buyerPartyId`, `salesInvoiceId`); the buyer's side is its own asset
and event.

### Lists of ids in text (D2)

| Field | Read by | Proposal |
|---|---|---|
| `ProductBomItem.applicabilityFeatureIds` (`text-long`) | Split and matched against a variant's features (`product/Boms.js:241-253`, `:477-478`) | `ProductBomItemFeature [bomItemId, productFeatureId]`: record ids, and a feature merge or delete must find them. |
| `ProductPricingSetting.allowedPurposeIds` (`text-long`) | Split and tested (`product/PricePolicy.js:149-151`, `product/PriceLists.js:97-99`, `:479-489`) | Enumeration values read as a whole: may stay. |
| `ProductStoreFeedBuild.productIds` (`text-very-long`) | `product/StoreFeeds.js:93`, `:375`: which products a build held, compared with the next | A frozen fact of a build, never joined: may stay; `text-very-long` already. |
| `ProductCatalogSetting.requiredFields`, `ProductVariantSetting.copyFields`, `ProductCatalogImportKind.keyFields` | Lists of field names | Stay. |

### JSON holding record ids (D3)

`ProductCatalogOperation.requestJson` and its items' (the request as submitted: product and price ids, right as
JSON on a receipt); `AssetBookEvent.bookBeforeJson` and `bookAfterJson` (the book basis a reversal restores);
`ProductStandardCost.findingsJson`; `ProductStoreFeedBuild.skipsJson`, `errorsJson`, `sampleJson`;
`ContentEditConflict.submittedMetadataJson`; `ProductCatalogImportKind.columnsJson` and `fixedParametersJson`. None
is a rule that names records. Type only: `legacyImportIssuesJson`, `fixedParametersJson`, `errorsJson` and
`sampleJson` are `text-long` and become `text-very-long` (Mechanical).

### Derived values on an edited row (D4)

| Field | Written by | Result |
|---|---|---|
| `Asset.quantityOnHandTotal`, `availableToPromiseTotal` | The entity rule on each `AssetDetail` create (`entity/ProductAsset.eecas.xml:16-18`), in the writer's transaction | Keep: the locked running total. |
| `Asset.depreciation`, `yearBeginDepreciation`, `taxDepreciation` | The depreciation services ("History in AssetDepreciation", `entity/product/AssetEntities.xml`) | Keep: a book balance. |
| `StoreDownloadGrant.downloadCount`, `lastDownloadDate` | Each download | On a grant row, not a configuration row, and the count may be what a limit is checked against (not checked). Keep. |
| `ProductStoreFeed.activeBuildId`, `activatedDate`, `lastScheduledDate` | The feed job | A pointer and two stamps on a configuration row that is audited (`changeReason`): candidates for a companion `ProductStoreFeedState [productStoreFeedId]`. Small. |
| `StoreRecurringContract.paidThroughDate`, `nextRenewalDate`; `revision` | The renewal | State of the contract. Keep. |
| `PhysicalInventoryCount.snapshotQuantity`, `countTimeQuantity`, `interveningQuantity` | Start and review of a count | Frozen facts of the count. Keep. |

### Lifecycle or classification

| Field | Values | Result |
|---|---|---|
| `ProductPriceList.state` (`text-short`) | `draft`, `published`, and retired with a `thruDate` (`product/PriceLists.js:213-216`, `:415`, `:429`) | A lifecycle: `statusId` to a `StatusItem` with a flow. |
| `ProductStandardCost.state` | `draft`, `approved` (`product/Costs.js:245`, `:408`) | A lifecycle: `statusId`. |
| `ProductBomItem.state` | `draft`, `released` (`product/Boms.js`, `product/MethodReleases.js`) | A lifecycle: `statusId`. |
| `StoreRecurringContract.stateEnumId`, `StoreRenewalOccurrence.stateEnumId`, `ProductStoreFeedBuild.buildStatusEnumId` | Enumerations `StoreContractState`, `StoreRenewalState` | Lifecycles: `statusId` to status items, the transitions in a flow (Q9). `StoreItemFulfillment.stepEnumId` is the same. |
| `ProductCatalogOperation.state`, `ProductCatalogOperationItem.result`, `operationType` | See M6 | Codes the code owns: `*Code`. |
| `ProductPriceList.direction` | `sales`, `purchase` (`product/PriceLists.js:87`) | A code the code branches on: `directionCode`. `Invoice.financeDirection` is the same idea; one spelling for both. |
| `ProductPriceRule.selector`, `baseType` | `product`, `category`, `feature` (`product/PriceResolver.js:505-517`); `fixed`, `typed`, `list`, `standard` (`:547-569`) | Codes: `selectorCode`, `baseTypeCode`. A user picks them, but each needs code; an enumeration would only add labels. |
| `ProductStandardCost.materialBasis`, `overheadBasis` | `standard`, `supplier`, `average`, `last-receipt`, `manual`; `none`, `percent`, `work-center` (`product/Costs.js:219-220`, `:618-626`) | Codes. |
| `ProductIdentifierPolicy.format`, `uniquenessScope`, `generationRule` | Barcode symbologies (`Code128`, `GTIN`, `EAN-13` and six more, `product/Identifiers.js:15`); `global`, `organization`; `manual`, `internal` | Codes; `format` is what `ec.resource.barcodeSvg` takes. |
| `StoreChannelConnector.messageKind`, `direction`, `managedBy` | `ChannelOrder`, `EdiX12`; `in`, `both`; `edi` (`data/10-seed/MarketingAndCommerce.xml:288-293`) | Codes on a configuration registry. |
| `ProductCatalogSetting.idPolicy` | `internal`, `manual` | A code. |
| `ProductStoreProduct.publicationKindEnumId` | `PspkPublished`, `PspkExcluded` | A classification: right as it is. |

### Types

`Asset.exchangeRate` is `text-short` like the other three (D5) and takes the rate type. `ProductStandardCostComponent.
sourceId` is `text-long` for an id. `StoreRecurringOffer.changedByUserId` is `id-long` where every other user id is
`id`. `StoreRecurringOffer.retryDays` holds a list of numbers in `text-short`.

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `ProductAssoc [productId, toProductId, productAssocTypeEnumId, fromDate]` | `ProductAssoc [productAssocId]` | Every row kept, an id generated. Rows of type `PatMfgBom` on a product that is not a pick assembly, in effect at the cutoff, also a draft `ProductBom` and its `ProductBomItem` rows where they convert cleanly (`java-boms`, [4](#4-parallel-legacy-and-new-models)); the rest stay for the per-product action. |
| `ProductCategoryMember`, `ProductFeatureAppl`, `ProductCategoryRollup`, `ProductStoreCategory`, `ProductSubscriptionResource`, `AssetPartyAssignment` (key with `fromDate`) | The same entity, a sequenced id named for it | Every row kept (all periods), an id generated, the old key's fields ordinary fields with a non-unique index. |
| `ProductStoreProduct [productStoreId, productId]` | `ProductStoreProduct [productStoreProductId]` | One row each, an id generated; `fromDate` the Java row's stamp, no `publicationKindEnumId` ("a row with no kind is published", `entity/product/StoreEntities.xml:299`). |
| `ProductStoreSetting [productStoreId, settingTypeEnumId, fromDate]`, `ProductStoreEmail [productStoreId, emailTypeEnumId, fromDate]` | `[productStoreSettingId]`, `[productStoreEmailId]` | Every row kept, an id generated. |
| Seven catalog and store links in §2 (`ProductParty` through `ProductStoreGroupParty`) | Sequenced id per period | Map the complete old key and preserve scheduled, ended and current rows with their priorities and roles. |
| `ProductIdentification [productId, productIdTypeEnumId]` and `ProductOtherIdentification [productOtherIdentId]` | `ProductIdentification [productIdentificationId]` | The first: an id generated, the fields copied. The second: its fields copied (`productStoreId`, `marketSegmentId`, `parentProductId`), a new id and the old one kept in the ETL's map (the two id ranges can collide). |
| `AssetIdentification [assetId, identificationTypeEnumId]` | `[assetIdentificationId]` | An id generated. |
| `AssetMeter [assetId, readingDate]` | `[assetMeterId]` | An id generated. |
| `AssetMaintenanceContent [assetMaintenanceId, contentDate]` | `RecordContent` | `recordEntityName` the maintenance entity, `recordId` its id, the five fields copied. |
| `ProductDimension [productId, dimensionTypeId]`, `ProductDimensionType` | `ProductUomDimension [productUomDimensionId]` | One row each after reconciliation (`java-product-dimensions`): `dimensionTypeId` is the `UomDimensionType` of the same id, `value` and `valueUomId` copied; a row Java's own unit dimension has already is excluded, another value or unit fails for review. `ProductDimensionType` is not imported. |
| `AssetReceipt`, `AssetIssuance`, `AssetDetail`, `PhysicalInventory`, `Subscription`, `ProductReview` | The same, with `organizationPartyId` | Derived: the asset's owner where it is an internal organization, else the facility's owner; the store's organization. |
| `AssetStandardCost`, `SubscriptionDelivery`, `ProductWorkEffort`, `AssetPaymentMethod`, `ProductCategoryParty`, `ProductGeo`, `ProductDbForm`, `ProductCalculatedInfo`, the five `ProductClass*`, the five `ProductParameter*` | Retire under R2 | Report excluded rows. |
| `AssetIssuanceParty` | Keep | Preserve source links to issuance and party. |

Unchanged and copied as they are: `Product`, `ProductPrice`, `ProductPriceModify`, the promotion entities, `Asset`,
`Lot`, `Container`, `AssetReservation`, `Subscription` and `SubscriptionResource` (apart from the added column),
`ProductStore` (less `yotPoConfigId`), `ProductContent`, `ProductCategoryContent`, `PhysicalInventoryCount`.

## 8. Size of the work

Re-estimate scheduled store links, historical pricing, dimension reconciliation and stock ownership.
The original file counts below measure references and include paths already fixed where noted.

Files that name the entities of each change (services and scripts, screens and templates, data, tests), across
`mr-mantle`, `mr-boss`, `mr-marble` and `mr-pass`:

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| Sequenced ids for the eight dated rows that are versions or schedules | 8 legacy | 79 | 13 | 9 | 73 |
| Sequenced ids for the dated settings rows (`ProductStoreSetting`, `ProductStoreEmail`, the three organization settings) | 2 legacy, 3 new | 28 | 11 | 2 | 30 |
| Seven period conversions and one list-version check, including shared helpers | 7 legacy, 1 new | 23 | 2 | 5 | 13 |
| One identification entity; `AssetIdentification` | 3 legacy | 21 | 5 | 2 | 11 |
| `AssetMeter` | 1 legacy | 8 | 1 | 2 | 6 |
| Content into `RecordContent` | 1 legacy, 3 new | 11 | 5 | 0 | 4 |
| The batch operation (rename, codes, R8) | 2 new | 10 | 1 | 1 | 8 |
| `ProductDimension` into `ProductUomDimension` | 2 legacy | 7 | 1 | 3 | 6 |
| `InventoryCount` extension | 22 fields of 1 legacy | 7 | 9 | 1 | 4 |
| `statusId` for `ProductPriceList`, `ProductStandardCost`, `ProductBomItem` | 3 new | 30 | 4 | 4 | 31 |
| `organizationPartyId` on the stock ledger and the store's transactions | 6 legacy, 5 new | not counted | | | |
| Key names (K3) | 14 new | not counted (Mechanical) | | | |

The first row is the large one, and most of its service files only read (a find by the natural fields and a date
filter, which does not change). The writers are few: `saveDated`, `store#CatalogRow` and `store#CatalogMaster`,
`CategoryTree.js`, `Packaging.js`, `store#KitComponent`, `Variants.js`, `replace#AssetPartyAssignment`,
`StoreSubscriptions.js`, `StoreMerchandising.js` and three Marble forms. What changes in them is how a row is named
(an id for `[key, fromDate]`), which also takes the `fromDate` out of URLs and out of the category tree's paths.

## 9. Corrections to the first pass

- **K1 revised.** The seven additional associations use the same period writers. The old split would have lost scheduled changes and historical prices.
- **`ProductStoreProduct`'s key.** Reported as one of two key changes of the port with no reason. The reason is the
  publication model: the row became a dated publication with a kind, template, badge and rank.
- **M10, prices.** Not two models. `ProductPriceModify` is the registry through which the price lists run, and a
  price rule reads `ProductPrice`. Nothing to convert.
- **M10, bills of material.** `ProductAssoc` (102 mentions) is not replaced: one of its types on one kind of product
  is. Kits keep `PatMfgBom`. The conversion "already designed" is a user's action per product that leaves the legacy
  rows in place.
- **M10, standard cost.** `AssetStandardCost` was counted as named four times; this read finds no service, screen,
  script, data file or test that names it, here or in Java.
- **M10, paid access, and M9, repeated billing.** `Subscription` (269) is the access term the new contract pays
  for, not its predecessor. Repeated billing is two engines (order recurrence, `InvoiceSchedule`), with the Shop
  contract a layer on the first.
- **M6.** `ProductCatalogOperation` was listed as a receipt like `PostingOperation`. It is a batch with items, used
  for labels and method transfer as well as the catalog, and product services use `PostingOperation` too.
- **D4.** `ProductCalculatedInfo`, offered as the legacy model's pattern for recomputed values, has never been
  written by any code.
- **D1.** `Asset.ownerPartyId` was listed with the fields that say which organization a row belongs to. It changes
  (a serialized asset sold belongs to the customer), so the stock ledger cannot find its organization through it.
- **Missed.** `ProductDimension` beside `ProductUomDimension`, each with live readers; `AssetMeter`'s key refusing
  two meters read at one time; ten more unused entities beyond the nine listed.

Not checked in this read: the view entities of the domain beyond the two that join `ProductIdentification`
(`AssetViews.xml`, the four views over `ProductAssoc` and those over the other entities whose key changes need the
same pass); the quality entities beyond their definitions and content; `Lot`, `Container`, `AssetReservation` and
`AssetDetail` beyond what is said above; `ProductStoreFeed` and `ProductStoreFeedBuild` (the build keeps its whole
artifact in `artifactText`, a `text-very-long` column); `ProductStoreShippingRate`; the promotion entities beyond
their writer; whether the demo and seed data hold two rows of one natural key for the catalog and store associations; the
readers of `ProductStoreParty` beyond the staff scope; self-approval in the count review and the inspection
verification.
