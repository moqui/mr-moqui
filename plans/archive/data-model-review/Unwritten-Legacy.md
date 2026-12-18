# Legacy candidates and their disposition

This is the R2 inventory for [Data-Model-Review](../Data-Model-Review.md). The groups describe how the
December 12 searches found candidates. Domain §5 records the evidence. Before retiring a definition check
the merged model, reverse relationships, automatic forms, masters, data documents, exports, extension code,
seeds and tests. A name search cannot exclude those uses.

| Group | Disposition for the clean target |
|---|---|
| A and B | Retire 52 of 54. Keep `FacilityGroupMember` and `PayrollAdjCalcParameter`. |
| C | Retire 16. Keep seven. Mark the dependent fields below deprecated. |
| D | Preserve all 19 uses, including the note conversion under Q3. |
| E | Keep two tracking writers. Retire the duplicate fulfillment write. B2 already retired the unused ledger default. |
| F | Keep payroll intact. Finish the dimension conversion before removing its fallback. |

For each retirement remove dependent references and check loading and rendering of affected consumers. Account
for every source table in the snapshot manifest, including empty and deliberately excluded tables. Report excluded
counts and keys, examples of dependent references and any site-specific migration needed. Isolate failures
and dependent rows, continue independent work and reconcile before cutover. Keep the Java snapshot available
for recovery (F5, F10). For retained fields marked `deprecated="true"`, verify legacy access, full backup
and restore, default hiding in data tools and lint rejection of new references (F3).

**Built (batch 4B).** Groups A, B, C and E are commented out as decided, each with its relationships, extensions,
organization filters, owner and scope rules, the contact delete check's entries, the category delete check's entry, the
data document and view of `ProductionEstimate` (with the planned production supply of the inventory projection, which
read only that document), the access walk's entry and the `java-owners` mappings of `ReturnContactMech`,
`ReturnSystemMessage` and `BudgetScenarioApplication`. `OrderDecisionReason` had left with M5. `paymentFraudEvidenceId` (`ContactMech`, `PaymentMethod`) and
`FinancialAccountTrans.glReconciliationId` lose their relationships and keep a value as text; they are not marked
deprecated, since F3 names only `billingAccountId` and `productParameterSetId` and a deprecated field fails the lint of
every view that aliases it. `OlapEntities.xml` keeps its load entry
with both entities commented out. The [import inventory](../../../scripts/data-model/inventory.tsv) gives each table its disposition and
source count ([Retired tables](import/README.md#retired-tables)). #43 retired `ProductDimension` and
`ProductDimensionType` (F); `TaxAuthorityCategory` stays under R7.

## A. First-pass candidates (20)

Retire 19. The facility group membership exception is included here in its original group.

| Domain | Entities | Goes with it |
|---|---|---|
| Party | `AgreementItemEmployment`, `AgreementItemGeo` | |
| Accounting | `BillingAccountTerm`, `BitcoinWallet`, `PayPalAccount` | |
| Order | `FacilityGroupMember`, `OrderServiceJobRun`, `ReturnSystemMessage`, `ShipmentSystemMessage` | Keep `FacilityGroupMember` and `Facility.groups` with the group (see C). |
| Product | `ProductClassContent`, `ProductClassDimension`, `ProductClassFeature`, `ProductClassFeatureGroup`, `ProductClassUomDimension`, `ProductParameterOption`, `ProductParameterProduct`, `ProductWorkEffort`, `AssetPaymentMethod` | |
| Framework | `UomGroupMember`, `EntitySyncRemove` | The view `UomAndGroup`, itself named nowhere; the `UomGroup` enumeration type in its seed data |

## B. Named nowhere but in entity definitions (34)

Retire 33. Keep `PayrollAdjCalcParameter` with the legacy payroll service under R13.

| Domain | Entities | Note |
|---|---|---|
| Party | `AgreementAddendum`, `AgreementItemWorkEffort`, `EmplPositionClassPtyClsTp` | |
| Accounting | `BudgetScenario`, `BudgetScenarioApplication`, `BudgetScenarioRule`, `GlBudgetXref`, `GlReconciliationEntry`, `InvoiceSystemMessage`, `InvoiceTerm`, `PaymentBudgetAllocation`, `TaxAuthorityAssoc`, `GiftCard` | A gift card today is a `FinancialAccount` of that type |
| Order | `OrderDecisionReason`, `ReturnContactMech` | |
| Product | `ProductParameter`, `ProductParameterValue`, `ProductDbForm`, `ProductCalculatedInfo`, `AssetStandardCost`, `SubscriptionDelivery`, `ProductGeo` | With group A's two and C's `ProductParameterSet` the whole parameter set is unused. `ProductGeo` has a relationship and a master detail on `Product` |
| Work | `ProductionEstimateWorkEff`, `ProductionEstimateAsset`, `WorkEffortEmplPosition` | |
| Request | `RequirementBudgetAllocation` | |
| People | `EmplPositionResponsibility`, `EmplClassResponsibility`, `EmplPositionClassDimension`, `PayrollAdjCalcParameter`, `UnemploymentClaim` | |
| Marketing | `TrackingCodeOrderReturn` | |
| Framework | `CurrencyDimension`, `DateDayDimension` | All of `moqui.olap` |

## C. Named only in a list, a check or a definition of something else (23)

Nothing writes a row; the name appears in the reference check of `delete#Contact`
(`service/mantle/party/ContactBookServices.xml:1152-1218`, "the contact delete check" below), another delete check, a
spec's list, a data document or a view. Commenting one out means removing that mention too.

| Domain | Entities | Where it is named |
|---|---|---|
| Party | `AgreementItemParty`, `PartySystemMessage` | The contact delete check |
| Accounting | `BillingAccount`, `BillingAccountParty`, `FinancialAccountParty`, `GlAccountParty`, `GiftCardFulfillment`, `PaymentFraudEvidence`, `GlReconciliation` | The contact delete check; `billingAccountId` fields on `PaymentApplication`, `Invoice` and `OrderHeader`; an access walk's entity list for `GlReconciliation` |
| Order | `PartyCarrierAccount`, `OrderItemParty`, `OrderItemFormResponse`, `FacilityGroup`, `FacilityGroupParty`, `PartyNeed` | The contact delete check; a visibility spec uses `FacilityGroup` as a record type; a category's delete check |
| Product | `ProductParameterSet`, `ProductCategoryParty`, `AssetIssuanceParty` | The contact delete check; `OrderItem.productParameterSetId`, which nothing sets; the unused-category check |
| Work | `ProductionEstimate`, `TimesheetParty` | A data document and the view `ProductionEstimateSummary`; the contact delete check |
| People | `WorkTypeGlOverride` | The contact delete check |
| Marketing | `MarketInterest` | A category's delete check |
| Framework | `UomDimTypeGroupMember` | 16 seed rows; no reader |

**Decided for group C, 2026-12-12.**

| | Entities |
|---|---|
| Commented out (16), with the mention removed | `BillingAccount`, `BillingAccountParty`, `GiftCardFulfillment`, `GlAccountParty`, `FinancialAccountParty`, `GlReconciliation`, `PaymentFraudEvidence`, `PartyCarrierAccount`, `PartyNeed`, `AgreementItemParty`, `PartySystemMessage`, `ProductParameterSet`, `ProductCategoryParty`, `ProductionEstimate` (with its data document and the view `ProductionEstimateSummary`), `TimesheetParty`, `MarketInterest` |
| Fields marked deprecated with them | `billingAccountId` on `PaymentApplication`, `Invoice` and `OrderHeader`; `OrderItem.productParameterSetId`. Their relationships to the retired entities go (`PaymentEntities.xml:322` for the first) with the entities they name. An imported value is kept as text with nothing to look up. |
| Stay (7) | `OrderItemParty`, `OrderItemFormResponse`, `FacilityGroup`, `FacilityGroupParty`, `AssetIssuanceParty`, `WorkTypeGlOverride`, `UomDimTypeGroupMember` |

`FacilityGroupMember` in A takes `facilityGroupMemberId` per period. Index the facility and group for membership
lookups. Preserve dated source rows and the group and party links.

## D. Read by code, written by nothing in the tree (19)

Keep these uses. Preserve the periods of `EmplPositionClassParty` and `WorkEffortContactMech` under K1.

| Domain | Entities | Read by |
|---|---|---|
| Party | `PartyDimension` | The segment evaluation |
| Order | `OrderPartTerm`, `ShipmentContactMech`, `FacilityGlAppl`, `SalesForecastDetail` | Order clone, map places, budgets, forecasts (the last one's writer was not looked for) |
| Work | `WorkEffortContactMech` | One read and the `WorkEffort` master |
| People | `EmplPositionClassParty`, `PayrollAdjCalcService`, `WorkTypeRiskClass`, `EmploymentLeave` | Time entry's position classes; the legacy pay calculation; leave history |
| Marketing | `MarketingCampaignNote` | Convert to a communication event under Q3 and update `get#Campaign`. |
| Framework | `ScreenPathAlias`, `SubscreensDefault`, `ScreenThemeIcon`, `DbFormFieldEntOpts`, `DbFormFieldEntOptsCond`, `DbFormFieldEntOptsOrder`, `FormConfigUserGroup`, `EmailTemplateAttachment` | The screen and form engine, the mail sender |

## E. Originally written without a business reader (4)

| Entity | Evidence | Disposition under R25 |
|---|---|---|
| `TrackingCodeVisit`, `TrackingCodeOrder` | `MarketingTracking.js:713`, `MarketingAttribution.js:245` | Retain both writes with the new tracking events. |
| `WorkRequirementFulfillment` | `product/SupplyPlanning.js:1640–1657`, `test/product/SupplyPlanning.spec.js:380–409` | Remove duplicate write and expectation. Assert the production link on `RequirementSupply`. Reconcile any source-only links. Revised December 17 (R25): the entity is restored for work requirements; supply planning still does not write it. |
| `GlAccountTypePartyDefault` | `mr-mantle/entity/ledger/ConfigEntities.xml:250–266` | Already commented out (B2). Check source exclusions. |

## F. Whole areas

| Area | Entities | Disposition |
|---|---|---|
| Legacy pay calculation (R13) | The 14 entities including `PayrollAdjCalcParameter`, `PayrollAdjCalcService`, adjustments, allowances, deductions and `Employee`, with `hr/PayrollServices.xml` | Keep the service, tables and tax data until the new payroll has a real localization. |
| Product dimensions (#43) | `ProductDimension`, `ProductDimensionType` | B4 moved weight reads to `ProductWeights.js` with a fallback. Convert to `ProductUomDimension`, resolve conflicts, move Marble and demo data, then remove the fallback and old definitions. |
