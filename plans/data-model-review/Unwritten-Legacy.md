# Legacy entities that nothing writes

The list decision R2 of [Data-Model-Review](../Data-Model-Review.md) asks for: every legacy entity the eleven domain
reads found with no writer, gathered from section 5 of each domain file, where the evidence is. A read searched for
the entity's name as a word in the services, scripts, screens, templates, data files, tests and Rust sources of the
framework and the components, and in Moqui Java's services. A screen that reaches an entity through an automatic form
by relationship, with no name in its source, would not be found by that search. A Java deployment may hold rows in
any of these; under decision Q5 the ETL leaves them behind and the migration guide says so.

Nothing here is commented out yet. Decided on 2026-12-12 (R2, R13, R25 of the plan): groups A and B are commented
out, except `PayrollAdjCalcParameter`, which stays with the legacy pay calculation; group C is decided entity by
entity (below); group D stays; of group E, `WorkRequirementFulfillment` and `GlAccountTypePartyDefault` are retired
and the two tracking entities stay; of group F, the legacy pay calculation stays whole until the new payroll has a
real localization.

## A. The first pass's candidates, all confirmed (20)

Decided under Q5: commented out in their files.

| Domain | Entities | Goes with it |
|---|---|---|
| Party | `AgreementItemEmployment`, `AgreementItemGeo` | |
| Accounting | `BillingAccountTerm`, `BitcoinWallet`, `PayPalAccount` | |
| Order | `FacilityGroupMember`, `OrderServiceJobRun`, `ReturnSystemMessage`, `ShipmentSystemMessage` | `Facility`'s `groups` relationship |
| Product | `ProductClassContent`, `ProductClassDimension`, `ProductClassFeature`, `ProductClassFeatureGroup`, `ProductClassUomDimension`, `ProductParameterOption`, `ProductParameterProduct`, `ProductWorkEffort`, `AssetPaymentMethod` | |
| Framework | `UomGroupMember`, `EntitySyncRemove` | The view `UomAndGroup`, itself named nowhere; the `UomGroup` enumeration type in its seed data |

## B. Named nowhere but in entity definitions (34)

No service, script, screen, data file, test or Rust source names them, here or in Moqui Java's services. Proposed:
commented out with group A.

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

Nothing writes a row; the name appears in the party merge's map of party fields
(`service/mantle/party/ContactBookServices.xml:1152-1218`), a delete check, a spec's list, a data document or a view.
Commenting one out means removing that mention too.

| Domain | Entities | Where it is named |
|---|---|---|
| Party | `AgreementItemParty`, `PartySystemMessage` | The merge map |
| Accounting | `BillingAccount`, `BillingAccountParty`, `FinancialAccountParty`, `GlAccountParty`, `GiftCardFulfillment`, `PaymentFraudEvidence`, `GlReconciliation` | The merge map; `billingAccountId` fields on `Payment`, `Invoice` and `OrderPart`; an access walk's entity list for `GlReconciliation` |
| Order | `PartyCarrierAccount`, `OrderItemParty`, `OrderItemFormResponse`, `FacilityGroup`, `FacilityGroupParty`, `PartyNeed` | The merge map; a visibility spec uses `FacilityGroup` as a record type; a category's delete check |
| Product | `ProductParameterSet`, `ProductCategoryParty`, `AssetIssuanceParty` | The merge map; `OrderItem.productParameterSetId`, which nothing sets; the unused-category check |
| Work | `ProductionEstimate`, `TimesheetParty` | A data document and the view `ProductionEstimateSummary`; the merge map |
| People | `WorkTypeGlOverride` | The merge map |
| Marketing | `MarketInterest` | A category's delete check |
| Framework | `UomDimTypeGroupMember` | 16 seed rows; no reader |

**Decided for group C, 2026-12-12.**

| | Entities |
|---|---|
| Commented out (16), with the mention removed | `BillingAccount`, `BillingAccountParty`, `GiftCardFulfillment`, `GlAccountParty`, `FinancialAccountParty`, `GlReconciliation`, `PaymentFraudEvidence`, `PartyCarrierAccount`, `PartyNeed`, `AgreementItemParty`, `PartySystemMessage`, `ProductParameterSet`, `ProductCategoryParty`, `ProductionEstimate` (with its data document and the view `ProductionEstimateSummary`), `TimesheetParty`, `MarketInterest` |
| Fields marked deprecated with them | `billingAccountId` on `Payment`, `Invoice` and `OrderPart`; `OrderItem.productParameterSetId` |
| Stay (7) | `OrderItemParty`, `OrderItemFormResponse`, `FacilityGroup`, `FacilityGroupParty`, `AssetIssuanceParty`, `WorkTypeGlOverride`, `UomDimTypeGroupMember` |

`FacilityGroupMember`, in group A, stays with `FacilityGroup` and `FacilityGroupParty` (decided the same day), so a
group can have members; under Q1 it takes the natural key `[facilityId, facilityGroupId]`. Group A is then 19.

## D. Read by code, written by nothing in the tree (19)

Each is a place data or a customer fills: a setting the code honors when a row is there. Proposed: all stay.

| Domain | Entities | Read by |
|---|---|---|
| Party | `PartyDimension` | The segment evaluation |
| Order | `OrderPartTerm`, `ShipmentContactMech`, `FacilityGlAppl`, `SalesForecastDetail` | Order clone, map places, budgets, forecasts (the last one's writer was not looked for) |
| Work | `WorkEffortContactMech` | One read and the `WorkEffort` master |
| People | `EmplPositionClassParty`, `PayrollAdjCalcService`, `WorkTypeRiskClass`, `EmploymentLeave` | Time entry's position classes; the legacy pay calculation; leave history |
| Marketing | `MarketingCampaignNote` | `get#Campaign`; it leaves under Q3 in any case |
| Framework | `ScreenPathAlias`, `SubscreensDefault`, `ScreenThemeIcon`, `DbFormFieldEntOpts`, `DbFormFieldEntOptsCond`, `DbFormFieldEntOptsOrder`, `FormConfigUserGroup`, `EmailTemplateAttachment` | The screen and form engine, the mail sender |

## E. Written, read by nothing (4)

| Entity | Written by | Proposal in its file |
|---|---|---|
| `TrackingCodeVisit`, `TrackingCodeOrder` | The new tracking code (`MarketingTracking.js:713`, `MarketingAttribution.js:245`) | Stop the writes; the new events are the record |
| `WorkRequirementFulfillment` | `SupplyPlanning.js:1645-1646` | It repeats `RequirementSupply` |
| `GlAccountTypePartyDefault` | The posting defaults screen | Wire it into the lookups or comment it out (fault B2) |

## F. Whole areas

| Area | Entities | Question |
|---|---|---|
| The legacy pay calculation (R13) | `PayrollAdjustment` and its detail, exempt and status entities, `PayrollAdjCalcService`, `PayrollAllowance`, `PayrollStdDeduction`, `PayrollGarnishMinWage`, `Employee` and others: 14 in all, `hr/PayrollServices.xml`, no screen, one unscheduled job | It holds the product's only real tax tables; the new payroll has a demonstration localization. History only, the record until a real localization exists, or out |
| Product dimensions | `ProductDimension`, `ProductDimensionType` ("to be deprecated by ProductUomDimension") | Carrier rating reads these while the catalog writes `ProductUomDimension` (fault B4). Proposed: the readers moved, the ETL converting, these two commented out |
