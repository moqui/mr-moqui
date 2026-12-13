# Data model review: accounting and ledger

Domain read of `mantle.account.*`, `mantle.ledger.*`, `mantle.other.budget` and `mantle.other.tax` (135 entities, 85
legacy) for [Data-Model-Review](../Data-Model-Review.md), 2026-12-12. Paths with no component are under
`runtime/components/addon/mr-mantle/`; `boss:` is `runtime/components/addon/mr-boss/`. "Named" counts are files, by a
word match of the entity's short name in `*.xml`, `*.js`, `*.qvue`, `*.json`, `*.rs`, `*.ts` under
`runtime/components/addon`, `base`, `test` and `crates`.

## 1. Summary

- Ledger configuration (2.3): the lookups find by field and take the first row of an unordered list; six of the
  thirteen tables get a sequenced id, six keep their key, one is never read. The cost is three writers and 230 seed rows.
- Dated associations (2.1): six take the natural key (five are written by nothing); `TaxAuthorityParty` is a dated
  settings row read as of a date and gets a sequenced id.
- The organization (6.1): `Invoice.financeOrganizationPartyId` is set on three paths only; a document between two
  internal organizations belongs to both, which Q7 does not cover: a decision for the user.
- `PostingOperation` is Mantle's operation record for 33 service files; `PaymentReview` is a second receipt (3.6).
- 10 of `PartyAcctgPreference`'s 23 new switches belong to other domains (3.4). Seventeen more entities are unused (5).
- Largest work: approvals into the one model (3.5), the six keys with their seed data, content (29 service files),
  the organization on `Invoice` and `Payment`.

## 2. Keys

### 2.1 Dated associations (Q1)

| Entity | Key now | Natural key | Written and read by | Exception |
|---|---|---|---|---|
| `BillingAccountParty` | `[billingAccountId, partyId, roleTypeId, fromDate]` | without `fromDate` | nothing; named only in the party merge's field list (`service/mantle/party/ContactBookServices.xml:1152`) | no |
| `FinancialAccountParty` | `[finAccountId, partyId, roleTypeId, fromDate]` | without `fromDate` | nothing; party merge list only (`ContactBookServices.xml:1154`) | no |
| `GlAccountCategoryMember` | `[glAccountId, glAccountCategoryId, fromDate]` | `[glAccountId, glAccountCategoryId]` | `service/mantle/ledger/AccountServices.xml:295-311` writes; `:247` lists an account's rows by `-fromDate` for display | no |
| `GlAccountParty` | `[glAccountId, partyId, roleTypeId, fromDate]` | without `fromDate` | nothing; party merge list only (`ContactBookServices.xml:1161`) | no |
| `GlBudgetXref` | `[glAccountId, budgetItemTypeEnumId, fromDate]` | `[glAccountId, budgetItemTypeEnumId]` | nothing at all (5) | no; unused |
| `TaxAuthorityAssoc` | `[taxAuthorityId, toTaxAuthorityId, fromDate]` | `[taxAuthorityId, toTaxAuthorityId]` | nothing at all (5) | no; unused |
| `TaxAuthorityParty` | `[partyId, taxAuthorityId, fromDate]` | `[partyId, taxAuthorityId]` | below | **yes**: `taxAuthorityPartyId` |

`TaxAuthorityParty` is not an association of ids: it holds a party's tax id, exemption and nexus at an authority
(`partyTaxId`, `isExempt`, `isNexus`; `entity/other/BudgetAndTaxEntities.xml:420-432`), and two periods for one key
are made and read:

- `service/mantle/other/TaxServices.xml:398-409` ends the organization's row in effect and creates the next whenever
  its nexus or tax id changes ("changes by effective date").
- `service/mantle/account/CustomerFinanceServices.xml:399-412` stores a customer's registration by `fromDate`: a new
  start is a new row, so an exemption that lapses and is renewed is two rows.
- Readers take the row in effect on a date, not now: nexus on the tax date (`service/mantle/other/SalesTax.js:44-48`),
  the customer's exemption on that date (`SalesTax.js:150-153`), a vendor's registration at the end of a statement
  period (`service/mantle/other/TaxStatements.js:238-245`). A tax recalculated for an earlier date needs the earlier row.

Named in 9 service files, 2 data files (`boss:data/demo/70Sales.xml:268`, `80Marketing.xml:801`) and 6 tests.

Services that create a second row for one key and will have to update: only
`AccountServices.xml:301-311` (`GlAccountCategoryMember`: it ends each current row and creates one at the new effective
date; with the natural key it sets `fromDate` and `thruDate` on the one row, both audited). `TaxServices.xml:402-409`
and `CustomerFinanceServices.xml:411` stay as they are under the sequenced id.

Already in the decided form: `PaymentGatewayOrganization [organizationPartyId, paymentGatewayConfigId]` with dates as
fields (`entity/account/MethodEntities.xml:493-504`).

### 2.2 Dated settings rows and events keyed by their time

None of the domain's settings rows has a date in its key (all have a sequenced id: 3.4). `TaxAuthorityParty` joins
this class (2.1). `InvoiceScheduleOccurrence [invoiceScheduleId, occurrenceDate]` is a period that is the identity
(a `date`): keep.

### 2.3 The ledger configuration (K2)

How a row is found. Every posting service asks one of these lookups. The first four expand the organization to itself
and its parents and find over the list (`service/mantle/ledger/LedgerServices.xml:240-261`, `PrtOrgRollup`); the last
two try the organization and then call themselves for its parent:

| Lookup | Order of tries | Lines |
|---|---|---|
| `get#PaymentTypeGlAccount` | `Payment.overrideTypeGlAccountId`; `PaymentTypeGlAccount` by type, payable, applied, organization in the list; the same with `isApplied = 'E'` | `service/mantle/ledger/PaymentAutoPostServices.xml:340-384` |
| `get#PaymentMethodGlAccount` | `Payment.overrideGlAccountId`; `PaymentMethod.glAccountId`; `CreditCardTypeGlAccount`; `FinancialAccountTypeGlAccount` or `FinancialAccountReasonGlAccount`; `PaymentInstrumentGlAccount` by instrument and payable, then `isPayable = 'E'` | `PaymentAutoPostServices.xml:385-467` |
| `get#InvoiceTypeTransType` | `InvoiceTypeTransType` by type, payable, organization in the list; with no account, `GlAccountTypeDefault` for `GatAccountsPayable` or `GatAccountsReceivable` | `service/mantle/ledger/InvoiceAutoPostServices.xml:613-650` |
| `get#InvoiceItemGlAccount` | for a product line: `ProductCategoryGlAccount` of the product's categories, `ProductGlAccount`, `AssetTypeGlAccount` of the product's asset type; for a tax line `TaxAuthorityGlAccount`; then `ItemTypeGlAccount` by item type and direction or `'E'` | `InvoiceAutoPostServices.xml:651-733` |
| `get#AssetTypeGlAccount` | by asset; by type and class; by type with no class; then the same for the parent organization | `service/mantle/ledger/AssetAutoPostServices.xml:1019-1067` |
| `get#DefaultGlAccountByType` | `GlAccountTypeDefault` of the organization, then of its parent | `LedgerServices.xml:303-332` |

Three things follow from the code:

- **The lookups are `entity-find` by field, not finds by key.** Only three places find one row by the whole key:
  `AssetAutoPostServices.xml:899` (`VarianceReasonGlAccount`), `service/mantle/other/TaxServices.xml:369`
  (`TaxAuthorityGlAccount`) and `service/mantle/ledger/AssetBooks.js:46` (`GlAccountTypeDefault`). A key change costs
  the writers, not the posting.
- **"Most specific row" is not implemented.** `PaymentAutoPostServices.xml:360-375`, `:455-466`,
  `InvoiceAutoPostServices.xml:629-635` and `:721-726` take element 0 of a list with no `order-by` over the
  organization and its parents; the item type find also mixes the exact direction with `'E'` in one unordered list. Only
  the tax authority lookup orders by the organization list (`InvoiceAutoPostServices.xml:715-716`). With one more
  dimension this becomes wrong more often; the fix is one helper that ranks rows (own organization before parent,
  exact value before any).
- **The key lists live in three writers**: the one store service
  (`service/mantle/ledger/AccountingSetup.js:54-100`, find by key and create or update at `:406-420`), the copy from a
  chart template (`LedgerServices.xml:77-100`) and the party merge (`ContactBookServices.xml:1162-1168`, by field, so
  unchanged). Marble's organization settings screens write through that one service
  (`mr-marble/screen/SimpleScreens/Accounting/OrgSettings/InvoiceTypes.xml:28`, `:36`, and its siblings `ItemTypes`,
  `PaymentTypes`, `PaymentInstruments`, `TypeDefaults`, `FinAcctTypes`, `FinAcctReasons`, `AssetTypes`) and read the
  `*Detail` view entities, which take every field of the configuration entity
  (`entity/ledger/AccountAndConfigAndReportAndTransactionViews.xml:44-113`): a new id comes through the views with no
  change, and each screen passes it for an update.

`AssetTypeGlAccount` (already a sequenced id) shows what the sequenced form costs when nothing replaces the key: the
store makes a second row for the same type and class without a check (`AccountingSetup.js:407-408`: no id, no find),
the template copy has to compare by its own field list (`LedgerServices.xml:79`, `:97`), and its 12 seed rows carry no
id (`data/20-install/60PostingDefaults.xml:400-416`), so the data file cannot update them (whether a second load adds
them again was not checked in the loader).

Proposal by entity. "Rule" means one row per key is the business rule and a new dimension is unlikely.

| Entity | Key now | Seed rows | One row per key a rule? | Proposed key |
|---|---|---|---|---|
| `PaymentTypeGlAccount` | `[paymentTypeEnumId, organizationPartyId, isPayable, isApplied]` | 21 | No: a match table with an any value (`'E'`) in the key; `Payment.overrideTypeGlAccountId` was already added to get round it | `paymentTypeGlAccountId` |
| `PaymentInstrumentGlAccount` | `[paymentInstrumentEnumId, organizationPartyId, isPayable]` | 20 | No: any value in the key; the bank account, card type and financial account lookups before it are dimensions kept in other tables | `paymentInstrumentGlAccountId` |
| `ItemTypeGlAccount` | `[itemTypeEnumId, organizationPartyId, direction]` | 178 | No: any value in the key; the revenue or expense account by facility, store or cost center is the dimension most asked for, and `AcctgTransEntry` already has `facilityId` and `costCenterId` | `itemTypeGlAccountId` |
| `InvoiceTypeTransType` | `[invoiceTypeEnumId, organizationPartyId, isPayable]` | 11 | Today yes; a control account by currency or by party class is the usual next step, which `GlAccountTypePartyDefault` was meant for and nothing reads | `invoiceTypeTransTypeId` |
| `TaxAuthorityGlAccount` | `[taxAuthorityId, organizationPartyId]` | 0 | No: one account for an authority's sales tax and VAT in both directions (`InvoiceAutoPostServices.xml:708-717`); input and output VAT need a direction | `taxAuthorityGlAccountId` |
| `VarianceReasonGlAccount` | `[varianceReasonEnumId, organizationPartyId]` | 0 | No: its fallback is already by asset type (`AssetAutoPostServices.xml:899-914`, `AssetTypeGlAccount.scrapGlAccountId`), so an asset type or facility column is the next request | `varianceReasonGlAccountId` |
| `GlAccountTypeDefault` | `[glAccountTypeEnumId, organizationPartyId]` | 47 | Yes: "the default account of a type" | keep |
| `CreditCardTypeGlAccount` | `[creditCardTypeEnumId, organizationPartyId]` | 1 | Yes | keep |
| `FinancialAccountTypeGlAccount` | `[finAccountTypeId, organizationPartyId]` | 8 | Yes | keep |
| `FinancialAccountReasonGlAccount` | `[reasonEnumId, organizationPartyId]` | 8 | Yes | keep |
| `ProductGlAccount` | `[productId, organizationPartyId, glAccountTypeEnumId]` | 0 | Yes, as an override for one record; but see 9.3 | keep |
| `ProductCategoryGlAccount` | `[productCategoryId, organizationPartyId, glAccountTypeEnumId]` | 1 | Yes, as above | keep |
| `GlAccountTypePartyDefault` | `[organizationPartyId, partyId, roleTypeId, glAccountTypeEnumId]` | 0 | Not answerable: no lookup reads it (9.2) | wire it into the lookups, or comment it out |

For the six that change:

- The dimensions stay fields with a non-unique index on `[organizationPartyId, <type field>]`. No unique index: a
  later nullable dimension would make it wrong, and section 2 of the plan refuses a new unique index later.
- The store keeps one row per combination itself, under the organization lock it already takes
  (`AccountingSetup.js:406`): it finds by the dimension fields where it finds by key today (`:407-408`). The same check
  fixes `AssetTypeGlAccount`.
- `LedgerServices.xml:77-100` adds the six to the `setSequencedIdPrimary` branch (`:97`).
- `TaxServices.xml:369-382` and `AssetAutoPostServices.xml:899` find by fields, first row by the ranking helper.
- The seed rows (230 in `data/20-install/60PostingDefaults.xml` and `data/10-seed/Accounting.xml`) get explicit ids,
  as do `AssetTypeGlAccount`'s 12.
- `'E'` stays the stored "either" of the legacy flags; a new dimension is empty for "any", as `AssetTypeGlAccount`
  and `MaintenanceCostPolicy` do (`entity/ledger/ConfigEntities.xml:582-604`).
- None of these tables is dated, so a changed mapping applies to every later posting, including a repost of an old
  document. `MaintenanceCostPolicy` (new, sequenced, dated, "ended, not rewritten") is the other form; giving the six
  `fromDate` and `thruDate` is free now. Not proposed here; the user may want it.

Other type-in-key entities of the domain, read in their definitions only: `PaymentMethodFileType
[paymentMethodId, fileTypeEnumId]`, `GlAccountGroupMember [glAccountId, groupTypeEnumId]`, `BankAccountCheck
[paymentMethodId, checkNumber]`: one row per type is the rule in each; keep.

### 2.4 Key names (K3)

| Entity | Key now | New name | Referred to by |
|---|---|---|---|
| `PaymentReview` | `previewId` | `paymentReviewId` | `PaymentLifecycleEvent`, `PaymentSettlement.js`, `PaymentLifecycle.js` |
| `JournalPreview` | `previewId` | `journalPreviewId` | `PostingOperation.previewId` (`Journals.js:214`) |
| `CurrencyRateImport` | `importId` | `currencyRateImportId` | |
| `CurrencyRateProposal` | `rateProposalId` | `currencyRateProposalId` | |
| `SupplierBillSubmission` | `submissionId` | `supplierBillSubmissionId` | |
| `AccountingSetupRun` | `setupRunId` | `accountingSetupRunId` | `AccountingSetupBalance`, `Invoice.openingSetupRunId` |
| `AccountingCloseRun` | `closeRunId` | `accountingCloseRunId` | |
| `AccountingPeriodRun` | `periodRunId` | `accountingPeriodRunId` | `AccountingPeriodRunResult`, the `*ByRunId` fields |
| `PostingOperation` | `operationKey` | decided with M6 (3.6) | |
| `DunningNotice` | `[dunningRunId, noticeSeqId]` | `dunningNoticeSeqId` | |
| `InvoiceDueSchedule` | `[invoiceId, scheduleSeqId]` | `dueScheduleSeqId` | |
| `AccountingPeriodRunResult` | `[periodRunId, resultSeqId]` | `periodRunResultSeqId` | |
| `AcctgTransTemplateEntry` | `[acctgTransTemplateId, entrySeqId]` | `templateEntrySeqId` | |

`GiftCardFulfillment.fulfillmentId` is legacy and keeps its name (the product domain's `StoreItemFulfillment` renames).

### 2.5 Extensions (K5)

In use and right: `CollectionActivity [workEffortId]`, `PortalPaymentAttempt [paymentId]`, `BankReconciliationLine
[paymentMethodId, fitId]` (the key is the guard: `MethodEntities.xml:614-625`), the two gateway option entities
`[paymentGatewayConfigId]`, and from People `ExpenseClaim [invoiceId]`.

`Invoice` gained 22 fields. After the approval columns leave for the approval model (3.5) and the finance organization
pair is settled (6.1), what is left are copies and links that belong on the header (the exchange rate set,
`accountingDate`, `creditForInvoiceId`, `workflowSourceKey`, `openingSetupRunId`, `payrollOrigin`, the dispute pair):
no extension proposed. The same for `Payment` (+8), `AcctgTrans` (+11) and `PaymentGatewayResponse` (+9).
`PartyAcctgPreference` (+23) is 3.4.

## 3. Merges

### 3.1 Content (M1, Q2)

| Entity | Fields beyond the shared shape | Referred to by | Verdict |
|---|---|---|---|
| `InvoiceContent` (legacy; 10 service files, 1 screen, 9 tests) | `isImmutable` (`entity/account/InvoiceExtensions.xml:77-80`) | an entity rule on it that keeps issued files as sent (`entity/InvoiceWorkflow.eecas.xml:17-31`, `service/mantle/account/InvoiceAttachments.js:20`, `:211`, `:241`); a count by `isImmutable` (`service/AccountingInvoice.secas.xml:145`); `ExpenseClaimItem.receiptContentId` (`entity/humanres/ApprovalAndChecklistAndExpenseEntities.xml:336-342`, `one-nofk`); the generic file services (`boss:service/ironstone/shared/RecordFilesServices.xml:346`, `:389`, `:482`) | merges, if `RecordContent` has `isImmutable` and the rule moves to it with a condition on the entity name |
| `PaymentContent` (legacy; 8, 1, 4) | none | `Payment` relationship `contents` (`entity/account/PaymentEntities.xml:144`); the file services treat a locked payment's files as immutable (`RecordFilesServices.xml:346`) | merges |
| `PaymentMethodContent` (legacy; 5, 1, 3) | none | nothing by key | merges |
| `AcctgTransContent` (new; 4, 0, 3) | none; no relationship at all; `contentLocation` is `text-long` | `JournalContentServices.xml` | merges |
| `BudgetContent` (new; 2, 1, 1) | `revisionSeqId`: the PDF of each approved revision (`entity/other/BudgetAndTaxEntities.xml:344-363`) | `Budgets.js` | merges only if `RecordContent` carries a revision of its record (`recordRevision`); else it stays, a content entity with a fact of its own |

`RecordContent` therefore needs two fields the plan's list does not have: `isImmutable` (also what a locked payment's
and an order confirmation's files want) and, optionally, `recordRevision`. A third was added later, `contentHash`: an
immutable row must have one, so that a file kept as sent can be checked as well as guarded
([Party, The content hash](Party.md#the-content-hash)). `ExpenseClaimItem.receiptContentId` becomes
a reference to `RecordContent`. No view entity names any of the five (searched `entity/account/*Views.xml`,
`entity/ledger/*Views.xml`, `entity/other/*Views.xml`).

### 3.2 Notes (M2, Q3)

The domain has no note entity and its services write none of the legacy `*Note` entities and no
`CommunicationEventRecord` (searched `service/mantle/account`, `ledger`, `other`). Free text is kept on the row:
`Invoice.disputeNote`, `CollectionPromise.note`, `InvoiceHold.holdComment`, `releaseRequestNote`, `releaseComment`.
Under Q9 `CollectionPromise.note` and `Invoice.disputeNote` would be `comments`.

### 3.3 References to any record (M3)

| Entity | Fields now | Points at | Change |
|---|---|---|---|
| `PostingOperation` | `resultEntityName` (`text-medium`), `resultId` | the record an operation made: `AcctgTrans` (`PostingGuard.js:579`), `PaymentRun` (`PaymentRuns.js:521`), and whatever each of 33 callers passes to `complete` (`EntityLib.js:243-256`) | `resultRecordEntityName`, `resultRecordId` |
| `AccountingPeriodRunResult` | `sourceEntityName`, `sourceId` | an asset, a time entry (per its description) | `recordEntityName`, `recordId` |
| `BudgetCommitment` | `sourceEntityName`, `sourceId`, `sourceItemId`, `sourceRevision` (`text-medium`) | a source document line (`Budgets.js:808-816`) | `recordEntityName`, `recordId`, `recordItemId`, `recordRevision`; a line is a two-part key, which M3's "single key" rule has to allow for |

`OrderHoldReason.sourceId` is set to a `creditHoldDecisionId` with no entity name
(`service/mantle/account/Credit.js:321`): for the order domain.

### 3.4 Policies and settings (M4)

| Entity | Key | Scope fields | Dated | Change fields | Differs from the one form |
|---|---|---|---|---|---|
| `PartyAcctgPreference` (legacy) | `[organizationPartyId]` | | no | audit log on the new fields | the whole shape: one undated row, 45 fields |
| `CustomerCreditPolicy` | `customerCreditPolicyId` | organization, `customerPartyId` (empty: the default) | yes | `changeReason`, `changedByUserId` | `changedByUserId` for `createdByUserId`; the reason of a change is written on the row it ends (`Credit.js:428-434`) |
| `InvoiceMatchPolicy` | `invoiceMatchPolicyId` | organization, `productCategoryId`, `productId` | yes | `changeReason`, `changedByUserId` | as above |
| `BudgetControlPolicy` | `budgetControlPolicyId` | organization, `budgetId`, `glAccountId`, `stageEnumId` | yes | `changeReason`, `changedByUserId` | as above |
| `DunningLevel` | `dunningLevelId` | organization, `sequenceNum` | yes | `changeReason`, `changedByUserId`, `previousLevelId` | the `previous*` chain |
| `SettlementTermLine` | `settlementTermLineId` | `settlementTermId` (the term is shared, no organization) | yes | `changeReason`, `changedByUserId` | no organization |
| `MaintenanceCostPolicy` | `maintenanceCostPolicyId` | organization, `maintenanceKindEnumId`, `facilityId` | yes | none | no change fields |
| `TaxAuthorityRate` | `taxAuthorityRateId` | authority, organization, store, category | yes | none | no change fields |
| `BankMatchRule` | `bankMatchRuleId` | organization, `paymentMethodId` | yes | none | no change fields |
| `AccountingLock` | `accountingLockId` | organization, `lockScope` | no (a state: `lockThroughDate`) | `changeReason`, `changedByUserId` | not a policy; a current state with an audit log. Keep |

The form of an organization's accounting settings. `PartyAcctgPreference` is read as the one current row through
`find#PartyAcctgPreference` (`service/mantle/ledger/AccountingPolicy.js:125-131`); named in 66 service files. Its 22
Java fields are identity and structure that cannot have two values over time without a restatement (base currency,
fiscal year start, COGS method, the sequence modes, the error journal): one undated row keyed by the organization is
right for them. The 23 fields the port added are switches, and they are of four owners:

| Owner | Fields |
|---|---|
| Accounting (13) | `taxGatewayConfigId`, `projectCostPostingEnabled`, `postingGuardEnabled`, `requiredLedgerDimensionsEnabled`, `forwardIssuanceRepostEnabled`, `forwardReceiptRepostEnabled`, `allowAccountingSelfApproval`, `writeOffToleranceAmount`, `rateProviderServiceName`, `invoicePayGatewayConfigId`, `inventoryRevaluationEnabled`, `invoiceApprovalRequired`, `receiptInvoiceSelfBilledOnly` |
| Documents (5) | `invoiceDocumentTemplate`, `paymentDocumentTemplate`, `documentLocale`, `documentFooter`, `invoiceEmailTemplateId` (an id typed `text-medium`) |
| Order and returns (4) | `orderConfirmationOnPlace`, `returnSettlementRequired`, `salesInvoiceFinalizedAtShip`, `salesCommercialRevisionOnly` |
| Warehouse and production (1) | `kitCostFromComponents` |

Definitions: `entity/ledger/AccountAndConfigAndTransactionExtensions.xml:33-139`.

Proposal: `PartyAcctgPreference` keeps its Java fields (the migration stays one-to-one). The accounting switches go to
a new `AccountingPolicy` in the one form (`accountingPolicyId`, `organizationPartyId`, `fromDate`, `thruDate`,
`changeReason`, `createdByUserId`, the typed columns): three of them are approval rules
(`invoiceApprovalRequired`, `allowAccountingSelfApproval`, `writeOffToleranceAmount`) whose value on the day of a
decision is what an auditor asks for. The order, return and warehouse switches go to those domains' policies
(`SalesPolicy`, `ReturnPolicy`, `WarehousePolicy` or its successor), where M4's rule puts them; the document fields
to the organization's document settings. All 23 are new, so the move is free now and refused later. Not checked:
whether any reader needs a switch as of a document's date rather than now.

### 3.5 Approvals and decisions (M5, Q4)

Target fields, from `PeopleApproval` and `PeopleApprovalDecision`: an approval has the record (entity name, id), its
revision, the organization, who asked and when, a status; a decision has the step, the policy row, the outcome, who (user
and party), when, the revision decided, why, an operation key.

| What | Subject | Revision | Policy | Outcome | Who, when, why | No place in the model | Self-approval today |
|---|---|---|---|---|---|---|---|
| `Invoice` approval (the seller's or the single organization's) | the invoice | `approvedSourceVersion` (`text-long`, a fingerprint of the draft: `InvoiceWorkflow.js:258`, compared at `:280`, `:382`) | none as a row: `PartyAcctgPreference.invoiceApprovalRequired` and `INVOICE_APPROVE` | approve only; a void is the version cleared (`InvoiceServices.xml:3673`, `:3706`) | `approvedByUserId`, `approvedDate`; no reason | `isSelfApproved`; the contributors `draftedByUserId` and `draftChangedByUserIds` | refused for the drafter and every changer unless `allowAccountingSelfApproval` (`InvoiceWorkflow.js:232-253`) |
| `Invoice` payable approval (an intercompany bill's buyer) | the same invoice, for the buying organization | none recorded | as above | approve | `payableApprovedByUserId`, `payableApprovedDate` (`InvoiceWorkflow.js:343-361`) | `payableIsSelfApproved` | the same rule (`:353-354`) |
| Opening bills | the invoice | none | none | approve | written directly at import with `isSelfApproved 'Y'` (`service/mantle/ledger/SetupServices.xml:1029-1031`) | | none: by design |
| `PaymentRun` | the run | `approvedVersion` (`text-medium`; execution refuses a run that changed: `PaymentRuns.js:530`) | none as a row: `PAYMENT_RUN_APPROVE` | approve; void (`approvalVoidedDate`, `approvalVoidReason`) | `approvedByUserId`, `approvedDate` | `approvedTotal`, `isSelfApproved`, `changedByUserIds` | refused for the creator and every changer unless allowed (`PaymentRuns.js:368-376`) |
| `BudgetReview` (legacy, +1 field) | the budget | none; a `BudgetRevision` is made next and not linked (`service/mantle/other/Budgets.js:196-204`) | none | `budgetReviewResultEnumId` (only `BrrApproved` is written) | `partyId` (a party, not a user), `reviewDate` | `isSelfApproved` | refused for the budget's creator only (`Budgets.js:191-193`); see 9.6 |
| `CreditHoldDecision` | an `OrderHoldReason` (with `orderId`, `orderPartSeqId`) | none | `CustomerCreditPolicy`, not by id: the limit is copied | `decisionEnumId` (`CrdRelease`) | `decidedByUserId`, `decidedDate`, `reason` (`Credit.js:306-320`) | `expireDate` (how long the decision stands), `exposureAmount`, `creditLimit`, `currencyUomId`, `customerPartyId` | none: `CREDIT_HOLD_RELEASE` alone (`Credit.js:298`); whether an order's own clerk can hold that permission was not checked |
| `InvoiceHold` release | the hold | | | released | request: `releaseRequestedByUserId`, `releaseRequestedDate`, `releaseRequestNote` (`InvoiceServices.xml:4838`); release: `releasedByUserId`, `releasedDate`, `releaseComment` | | who placed a hold may not release it (`InvoiceServices.xml:4874`, `Payables.js:480`) |
| `AccountingLockException` | a soft lock, for a user or group, optionally one transaction | | | a grant until `thruDate` | `approvedByUserId` is the grantor, `changeReason` (`service/mantle/ledger/CloseServices.xml:127-131`) | | none: nothing stops a grantor naming themselves (`CloseServices.xml:107-131`) |
| `CurrencyRateProposal` | a provider's rate | | | `statusId` `RateAccepted` or `RateRejected` | `decidedByUserId`, `decidedDate` (`service/mantle/ledger/Currencies.js:732-734`) | `uomConversionId`, the rate | not applicable: the proposer is a provider |

Proposal:

- Into the one model: the two `Invoice` approvals (two `Approval` rows on one invoice, told apart by
  `organizationPartyId`), `PaymentRun`, `BudgetReview`, `CreditHoldDecision`. The nine approval columns leave
  `Invoice` and seven leave `PaymentRun`. `CreditHoldDecision`'s exposure, limit and expiry, and `PaymentRun`'s
  `approvedTotal`, go in an extension keyed by the decision.
- The model needs three things these show: (1) the revision as text long enough for a fingerprint, since two of four
  subjects have no integer revision; (2) contributors as rows, `ApprovalContributor [recordEntityName, recordId,
  userId]` or on the approval, replacing `draftedByUserId`, `draftChangedByUserIds`, `changedByUserIds`,
  `createdByUserId` as the input to the one self-approval rule; `isSelfApproved` is then derived (decider is a
  contributor) and stored on the decision; (3) a void of an approval (the subject changed after it), which
  `PaymentRun` has as columns and `Invoice` as a cleared version.
- Staying where they are: the `InvoiceHold` release (the rule is about who placed the hold, and the release is the
  hold's own end; M9), `AccountingLockException` (a grant; rename `approvedByUserId` to `createdByUserId`) and
  `CurrencyRateProposal` (the proposal's own lifecycle).
- What an approval policy row would replace here: `invoiceApprovalRequired` and `allowAccountingSelfApproval` (3.4).

### 3.6 Operation keys, receipts and previews (M6)

The domain's one mechanism is `PostingOperation [operationKey]`: `operation` reads the row by key and refuses a key used
by another user, type, organization or request hash; `previous` answers a retry from `resultJson`; `complete` creates
the row at the end (`service/mantle/ledger/EntityLib.js:224-263`). Two first requests with one key both do the work
and the second's insert fails on the primary key, which is safe where the work is in that transaction and has no
effect outside it. It is not a ledger entity: 33 service files use it (sales import, shop checkout, themes, store
feeds, picking), three Boss services list a user's operations from it (`boss:service/ironstone/warehouse/Moves.js:162`,
`Adjustments.js:106`, `Transfers.js:103`), and picking reads operations by their result (index `POSTOP_RESULT`,
`AccountAndConfigAndTransactionExtensions.xml:192-194`).

| Entity and field | Type | Unique index | What makes a retry safe | Races |
|---|---|---|---|---|
| `PostingOperation.operationKey` | `id`, the key | the key | above | not where the caller sends mail between the replay check and the record: `InvoiceServices.xml:4261` and `:4410` (send an invoice), `CollectionServices.xml:155` and `:218` (send a statement). Not checked whether a lock is held between them |
| `PostingOperation` for a journal post | | | the row is created `pending` before the post (`service/mantle/ledger/Journals.js:207-216`): the insert is the guard | no |
| `PaymentDeposit.operationKey`, `requestHash` | `id`, `text-long` | yes | find by key, compare hash and user, else create; the receipts are locked (`PaymentServices.xml:5535-5574`) | no |
| `PaymentRun.executeOperationKey` | `id` | no | a claim written under a row lock in its own transaction (`PaymentRuns.js:525-533`), the result on `PostingOperation` (`:456-459`, `:521`) | no |
| `PaymentReview.operationKey` | `id` | no | the review row is locked and is its own receipt (`statusId`, `resultJson`: `PaymentServices.xml:2905-2975`) | **yes, narrowly**: "a key another review used" is a count with no lock or index (`PaymentServices.xml:2953-2958`); two reviews confirmed at once under one client key both pass. The default key is per review (`PaymentSettlement.js:480`) |
| `PaymentGatewayResponse.operationKey` | `id` | no (index with `paymentId`) | the payment is locked, then the latest response of the key is replayed (`PaymentServices.xml:1572-1589`) | no |
| `PaymentGatewayResponse.idempotencyKey` | `text-short` | no (index) | sent to the provider; a lost answer is looked up by it (`service/mantle/ext/account/gateway/GatewayLib.js:135-137`) | no |
| `AccountingCloseRun.operationKey` | `text-short` | no | a copy; the guard is `PostingOperation` and the organization lock (`service/mantle/ledger/PeriodClose.js:685-689`, `:709`) | no |
| `LandedCostAllocation.operationKey` | `id` | no | a copy on each allocation of one operation (`service/mantle/ledger/AssetCosts.js:582`, `:615`, `:703`) | no |
| `PaymentLifecycleEvent.operationKey` | `id` | no | a copy (`PaymentLifecycle.js:232`) | no |
| `SupplierBillSubmission.operationId` | `text-short` | no | not checked | not checked |
| `Invoice.workflowSourceKey` | `text-medium` | no (index) | "a second invoice of the same source is refused" (`Payables.js:297`); not read further | not checked |
| `DunningNotice.noticeKey` | `text-medium` | no | not a retry key: a hash to find a recent notice of the same customer and level (`Collections.js:516-520`) | |

The two reviews are two designs. `JournalPreview` is a preview only, its confirmation recorded on `PostingOperation`
(`previewId`, `previewFingerprint`); `PaymentReview` is preview, claim and receipt in one row, with a kind, a status and
a payload. One preview entity (M6) should take `PaymentReview`'s shape (kind, record, user, fingerprint, request,
payload, expiry) and leave the receipt to the operation record, as the journal does.

Proposal for the domain: `operationKey` is `id` everywhere (`AccountingCloseRun`'s is `text-short`); a unique index on
`PaymentReview.operationKey` or its receipt moved to the operation record; `PostingOperation` renamed for what it is
(Mantle's operation record) or replaced by the framework's `OperationResult`. The second is a 33-file change and
`OperationResult` was not read here: it has to hold `operationType`, organization, user, `requestHash`, the result
record and `resultJson`, and be listable by user and by result.

### 3.7 Queues, mechanisms and reuse (M7, M8, M9)

- **Deliveries (M7).** `DunningNotice` is a message to a customer with its own state, addresses, `emailMessageId`
  and error (`entity/account/InvoiceEntities.xml`, inventory); whether it can be a `MessageDelivery` was not checked.
  `InvoiceScheduleOccurrence` already uses `attemptCount` and `lastAttemptDate`; `PortalPaymentAttempt` has
  `checkCount`, `lastCheckDate`, `nextCheckDate` for the same thing.
- **Import staging (M8).** `StatementImport` keeps the parsed rows as JSON with each row's class and what commit did
  (written `service/mantle/account/ReconciliationServices.xml:994`, `:1134`; read `:1037`, `:1087`), has its own
  review, committing, committed status, and is referred to by `PaymentMethodTrans.statementImportId`
  (`entity/account/MethodAndPaymentExtensions.xml:32`, `:39`). `CurrencyRateImport` is a result JSON only. Neither
  was compared with `EtlRun` field by field: not checked.
- **Holds (M9).** `InvoiceHold` and `OrderHoldReason` share reason type, comment, placed by and when, released by,
  when and why. `InvoiceHold` adds `reviewDate` and the release request; `OrderHoldReason` adds the part, `sourceId`,
  `returnStatusId`, `appliedRevision` and `changedByUserIds` (`entity/order/OrderEntities.xml:699-720`,
  `OrderAndPurchaseAndReturnExtensions.xml:118-125`). One `RecordHold` on any record with the order's four in an
  extension is possible; "is this bill held" (`InvoiceWorkflowLib.js:300`, called before each approval, payment run
  and application) then reads by entity name and id. `InvoiceHold` is named in 8 service files, 4 screens, 13 tests.
- **Repeated billing (M9).** `InvoiceSchedule` with its occurrences stands alone:
  `service/mantle/account/RecurringInvoices.js` names no order, subscription or store contract. The design decision
  the plan asks for is across domains and is not made here.
- **Status against enumeration (M9).** See 6.5.

## 4. Parallel legacy and new models (M10)

| Area | Legacy side | New side | Reads and writes | Proposed state of the legacy entities |
|---|---|---|---|---|
| Customer credit | `BillingAccount`, `BillingAccountParty`, `BillingAccountTerm` | `CustomerCreditPolicy`, `CreditHoldDecision`; and legacy `FinancialAccount` for a customer's credit balance | Nothing writes or reads a `BillingAccount` row; `PaymentServices.xml:820`, `:891`, `:950` only pass `billingAccountId` to `PaymentApplication`. `Credit.js` reads no billing account | History only: the ETL fills the three, nothing writes them. `BillingAccountTerm` commented out (5) |
| Reconciliation | `GlReconciliation`, `GlReconciliationEntry` | `BankReconciliation`, `BankReconciliationLine`, `StatementImport`, `BankMatchRule`, `PaymentDeposit`, over legacy `PaymentMethodTrans` | No service names `GlReconciliation` but the party merge; no code names `glReconciliationId` outside entity files | `GlReconciliationEntry` commented out; `GlReconciliation` history only or commented out. `PaymentMethodTrans` is still the record |
| Budgets | `Budget`, `BudgetItem`, `BudgetRevision`, `BudgetRevisionImpact`, `BudgetReview`, `BudgetParty` | `BudgetControlPolicy`, `BudgetCommitment`, `BudgetContent` | The new code writes the legacy entities (`Budgets.js:174-210`) | Still the record, except `BudgetReview` (3.5). `BudgetScenario`, `BudgetScenarioApplication`, `BudgetScenarioRule`, `GlBudgetXref`, `PaymentBudgetAllocation` unused (5) |
| Payment terms | `SettlementTerm`, `InvoiceTerm` | `SettlementTermLine`, `InvoiceDueSchedule` | `SettlementTerm` is the header of the new lines (21 service files); `InvoiceTerm` is named nowhere | `SettlementTerm` the record; `InvoiceTerm` commented out |
| Tax | `TaxAuthorityCategory`, `TaxAuthorityAssoc`, `TaxAuthorityParty`, `TaxGatewayConfig` | `TaxAuthorityRate` | `TaxAuthorityCategory` is named once, in a list by category (`service/mantle/product/CategoryTree.js:284`, not read further); `TaxAuthorityAssoc` nowhere | `TaxAuthorityParty` and `TaxGatewayConfig` the record; `TaxAuthorityAssoc` commented out; `TaxAuthorityCategory` for the user |
| Gift cards | `GiftCard`, `GiftCardFulfillment` | none; a gift card is a `FinancialAccount` of type `GiftCard` (`data/20-install/60PostingDefaults.xml:384`) | Neither entity is written or read | Commented out, or history only if a Java site used them |
| Payment files | `PaymentMethodFile`, `PaymentMethodFileType` | `PaymentRun`, `PaymentRunItem` | The run writes the legacy file (`PaymentRun.paymentMethodFileId`) | Still the record |
| Repeated billing | (`Subscription`, `OrderHeader.recur*`: other domains) | `InvoiceSchedule`, `InvoiceScheduleOccurrence` | 3.7 | not this domain's to settle |

`FinancialAccount` and its transactions, authorizations and types are in real use: 13 service files, 16 screens
(Marble's and `boss:screen/Accounting/Banking/FinancialAccounts.xml`), 8 tests. Only `FinancialAccountParty` is unused.

## 5. Unused entities

Searched as described at the top, and for the key field name where it could be used without the entity name.

| Entity | First pass | Result |
|---|---|---|
| `BillingAccountTerm` | candidate | Confirmed: named only in `entity/account/BillingAndFinancialEntities.xml` |
| `BitcoinWallet` | candidate | Confirmed: only in `entity/account/MethodEntities.xml` |
| `PayPalAccount` | candidate | Confirmed: only in `entity/account/MethodEntities.xml` |
| `BudgetScenario`, `BudgetScenarioApplication`, `BudgetScenarioRule` | not listed | Named only in `entity/other/BudgetAndTaxEntities.xml` |
| `GlBudgetXref` | not listed | Only in `entity/ledger/AccountEntities.xml` |
| `GlReconciliationEntry` | not listed | Only in `entity/ledger/ReconciliationAndTransactionEntities.xml` |
| `InvoiceSystemMessage`, `InvoiceTerm` | not listed | Only in `entity/account/InvoiceEntities.xml` |
| `PaymentBudgetAllocation` | not listed | Only in `entity/account/PaymentEntities.xml` |
| `TaxAuthorityAssoc` | not listed | Only in `entity/other/BudgetAndTaxEntities.xml` |
| `GiftCard` | not listed | The entity is named only in entity files; the word elsewhere is the financial account type id |
| `GiftCardFulfillment`, `BillingAccountParty`, `FinancialAccountParty`, `GlAccountParty` | not listed | Named in code only in the party merge's field list (`ContactBookServices.xml:1152-1161`): never written, so the merge finds nothing |
| `GlReconciliation` | not listed | Party merge list and an access walk's entity list (`boss:test/acceptance/Accounting/AccountingAccessWalk.spec.js:99`) |
| `BillingAccount` | not listed | No row is written or read; definitions in `entity/account/PaymentEntities.xml`, `InvoiceEntities.xml` and `entity/order/OrderEntities.xml` refer to it by `billingAccountId` |
| `PaymentFraudEvidence` | not listed | Party merge list and relationships from three entity files; no service writes it |

Seventeen beyond the first pass's three are written by nothing. Proposed: the ten named only in entity definition
files are commented out with the three; the user decides the other seven with section 4. A screen that reaches one
of these through an automatic form by relationship, with no name in its source, would not be found by this search.

`GlAccountTypePartyDefault` is the opposite case: written by a screen, read by nothing (9.2).

## 6. Fields

### 6.1 The organization (D1, Q7)

| Entity | Has | How the organization is found today | For an existing row |
|---|---|---|---|
| `Invoice` | `fromPartyId`, `toPartyId`, legacy `overrideOrgPartyId`, new `financeOrganizationPartyId` and `financeDirection` | posting: `overrideOrgPartyId` else each of from and to that has a `PartyAcctgPreference`, so both sides of an intercompany invoice post (`InvoiceAutoPostServices.xml:396`, `:406`); the workflow: `financeOrganizationPartyId`, else from if it has the `OrgInternal` role, else to (`service/mantle/account/InvoiceWorkflowLib.js:91-95`) | `overrideOrgPartyId`, else `financeOrganizationPartyId`, else from if internal, else to |
| `Payment` | `fromPartyId`, `toPartyId`, `overrideOrgPartyId` | posting as for invoices (`PaymentAutoPostServices.xml:289`, `:299`); an internal transfer has the organization on both sides (`PaymentAutoPostServices.xml:392-393`) | the same rule |
| `Budget` | `timePeriodId` | the period's party (`Budgets.js:47-52`) | `TimePeriod.partyId` |
| `TaxStatement` | `timePeriodId`, `partyId` (whom it is for) | the period's party (`service/mantle/other/TaxStatements.js:17-19`) | `TimePeriod.partyId` |
| `BillingAccount` | `billFromPartyId`, `billToPartyId` | unused (4) | `billFromPartyId` |
| `PaymentMethod` | `ownerPartyId` | an organization's own method is owned by it; a customer's by the customer | not a document: no organization proposed |
| `InvoiceHold`, `PaymentApplication`, `PaymentGatewayResponse`, `FinancialAccountTrans`, the content entities | their parent | through the parent | children: by the plan's rule they carry it too; from the parent |

`financeOrganizationPartyId` and `financeDirection` are not a general organization column. They are set by three
services only: a credit memo linked to its original (`InvoiceServices.xml:2443-2448`), a reversed draft (`:3922`)
and a manual receivable (`:4068-4069`), and by demo data. They exist because a credit reverses the parties
(`InvoiceServices.xml:2436`), so from and to no longer say whose document it is or on which side. Every list has to
allow for both forms: a payable is "to the organization with no direction, or the finance organization with direction
payable" (`service/mantle/account/Payables.js:19-34`; the receivable twin at `InvoiceWorkflow.js:686-694`).

Proposal: `Invoice` and `Payment` get `organizationPartyId`, filled on every row, and `financeOrganizationPartyId`
becomes it. `financeDirection` stays as the side of that organization, filled on every row too (a code the code
owns: `receivable`, `payable`, and for a payment `transfer`, as `PaymentWorkflow.js:543-550` derives), so the lists
become one condition. `overrideOrgPartyId` stays a legacy field the posting reads.

**A decision the plan does not list**: an intercompany invoice or an internal transfer belongs to two internal
organizations, and each must see it under its own row filter. Either (a) `organizationPartyId` is the from side's and a
second field, set only when the other party is internal too, names the other (a filter is then "either field"), or
(b) such a document is two documents. The code today is (a) without the fields: one invoice, two postings, two
approvals (3.5).

### 6.2 Lists of ids in text (D2)

| Field | Written | Read | Replace with |
|---|---|---|---|
| `CollectionActivity.invoiceIds` (`text-long`) | `service/mantle/account/Collections.js:124` | shown whole on the customer's collection page (`Collections.js:258`) | `CollectionActivityInvoice [workEffortId, invoiceId]` |
| `CollectionPromise.invoiceIds` | `Collections.js:159` | shown whole | `CollectionPromiseInvoice [collectionPromiseId, invoiceId]` |
| `DunningNotice.invoiceIds` | `Collections.js:485`, `:539`, `:736` | split and looked up again when the notice is sent (`Collections.js:693-697`) | `DunningNoticeInvoice [dunningRunId, noticeSeqId, invoiceId]` |
| `AccountingCloseRun.closingAcctgTransIds` | `service/mantle/ledger/PeriodClose.js:764` | by nothing: the only other use is the service's own answer (`PeriodClose.js:770`) | `AccountingCloseRunTrans [closeRunId, acctgTransId]`, or drop the field |
| `Invoice.draftChangedByUserIds`, `PaymentRun.changedByUserIds` | `InvoiceWorkflow.js:222-231`, `PaymentRuns.js:158-163` | the self-approval rule (3.5) | contributor rows of the approval model |

Nothing today asks "which notices, promises or activities name this invoice"; the join entities make it possible.

### 6.3 JSON holding record ids (D3)

All of the domain's JSON is a snapshot or a receipt, none is a rule: `PaymentReview.requestJson`, `payloadJson`,
`resultJson`; `JournalPreview.requestJson`, `resultJson`; `PostingOperation.resultJson` (the typed link is
`resultId`); `StatementImport.rowsJson`; `AccountingSetupRun.lastImportJson`, `lastCheckJson`;
`AccountingCloseRun.checklistJson`; `CurrencyRateImport.resultJson`; `PaymentLifecycleEvent.validationPolicyJson`. They
hold ids of payments, invoices and transactions as they were reviewed; none becomes rows. A party merge or an entity
rename does not reach them: acceptable for a review that expires in ten minutes (`PaymentServices.xml:2828`), to be
stated for the receipts. Two are in a bounded column and should be `text-very-long`:
`AccountingPeriodRun.sourceSelectionJson` and `StatementImport.warningsJson` (both `text-long`).

### 6.4 Derived values (D4)

| Value | Maintained by | When |
|---|---|---|
| `Invoice.invoiceTotal`, `appliedPaymentsTotal`, `unpaidTotal` | `update#InvoiceTotals` (`InvoiceServices.xml:285-320`) | entity rules on `InvoiceItem` and `PaymentApplication`, in the writer's transaction (`entity/Accounting.eecas.xml:16-27`) |
| `Payment.appliedTotal`, `unappliedTotal` | `update#PaymentTotals` (`PaymentServices.xml:207`) | entity rules on `Payment` and `PaymentApplication` (`Accounting.eecas.xml:34-48`) |
| `GlAccountOrganization.postedBalance`, `GlAccountOrgTimePeriod` | the post, only with `realTimeGlSummary` (`LedgerServices.xml:610`, `:700`, `:729`, `:741`); otherwise the period recalculation and close (`LedgerServices.xml:2102-2149`, `PeriodClose.js:632`, `:662`) | in the posting transaction, or at close |
| `FinancialAccount.actualBalance`, `availableBalance` | the balance calculation from its transactions and authorizations (`service/mantle/account/FinancialAccountServices.xml:300-338`) | not checked which rule calls it |
| `StatementImport` counts, `BankReconciliation.clearedInflow`, `clearedOutflow`, `clearedCount`, `PaymentDeposit.totalAmount`, `paymentCount`, `PaymentRun.approvedTotal` | their own service, once | frozen at commit, finish, create or approval |

Confirmed: the first two are running totals kept in the writer's transaction; keep. `GlAccountOrgTimePeriod` is a
summary a close recomputes unless the organization asks for it at each post: it is its own entity already, which is
the companion form D4 proposes. Nothing to move.

### 6.5 Lifecycle or classification

| Field | Values seen | Verdict |
|---|---|---|
| `PostingOperation.status` (`text-short`) | `pending`, `posting`, `posted`, `complete` (`EntityLib.js:252`, `Journals.js:216`, `service/mantle/ledger/AssetBooks.js:292`, `:351`) | a technical state the code owns: `statusCode`, not a `StatusItem` |
| `PostingOperation.operationType` (`text-short`) | a name per caller (`LedgerPost`, `JournalPost`, `PaymentRunExecute`, `PeriodClose`, `InvoiceState`...) | a code the code owns: `operationTypeCode` |
| `PortalPaymentAttempt.phase`, `outcome` | `authorizing` and others in `PaymentAttempts.js` (not listed in full) | a lifecycle of the attempt: one `statusId`, or codes named `*Code`; not checked which |
| `PaymentLifecycleEvent.action` | an action name per event | `actionCode` |
| `AccountingLock.lockScope`, `AccountingLockException.lockScope` | `all`, `sales`, `purchases` and others (`service/mantle/ledger/PostingGuard.js:80-86`) | a user sees and picks it: an enumeration, `lockScopeEnumId` |
| `Invoice.financeDirection` | `receivable`, `payable` | a code the code owns: `financeDirectionCode` (6.1) |
| `PaymentGatewayAuthorizeNet.validationMode` | `none`, `testMode`, `liveMode` | the provider's own word: keep as text |
| `TaxStatement.exportFormat` | not checked | |
| `BudgetControlPolicy.stageEnumId`, `BudgetCommitment.stageEnumId`, `decisionEnumId` | enumerations | classification: right as they are |
| `ItemTypeGlAccount.direction`, `PaymentTypeGlAccount.isPayable`, `isApplied` | legacy `text-indicator` holding `I`, `O`, `E` or `Y`, `N`, `E` | legacy: keep |

Every lifecycle in the domain's new entities is already `statusId` to a `StatusItem` (`PaymentRun`, `DunningRun`,
`DunningNotice`, `InvoiceMatch`, `StatementImport`, `BankReconciliation`, `CurrencyRateProposal`, the three runs,
`PaymentReview`, `CollectionPromise`, `BudgetCommitment`, `LandedCostAllocation`).

### 6.6 Exchange rates (D5)

- Where the text comes from: a rate is read from the framework's `UomConversion.conversionFactor`, a `number-float`
  (`runtime/components/base/framework/entity/BasicEntities.xml:562`), turned to text and cut to 12 places
  (`rateText`, `service/mantle/ledger/Currencies.js:14-18`; `rateOn`, `:36-56`; the inverse is divided to 12 places,
  `:50`). The text on a document is that string (`Currencies.js:111`, `:124`, `:140`, `:253`).
- How it is used: parsed back with `toDecimal` and multiplied into base-currency amounts (`Currencies.js:193`,
  `:381`); a kept rate is reused for the document's later applications (`:109`, `:180`).
- `CurrencyRateProposal.conversionFactor` is the same 12-place text (`Currencies.js:608`, `:623`), and accepting it
  writes the float (`service/mantle/ledger/CurrencyServices.xml:99`).
- So the text is exact only from the double onward: the stored source of every rate is a float, and the comment that
  justifies the text (`AccountAndConfigAndTransactionExtensions.xml:164-165`: `number-decimal` keeps 6 places) is
  about the documents only.

Proposal: a dictionary type for a rate, `number-rate`, `NUMERIC(32,12)` (twelve places is what the code already
rounds to; the dictionary is `runtime/components/base/framework/conf/MoquiDefaultConf.xml:2159-2164`), for
`exchangeRate` on `Invoice`, `Payment`, `AcctgTrans` and `Asset` and for `CurrencyRateProposal.conversionFactor`.
`UomConversion.conversionFactor` is legacy and the framework's: retyping it to the same type is the consistent end
(a decimal from a double converts without loss of the digits the code keeps); for the framework read. `AcctgTrans`
has no `exchangeRateToUomId` (its `amountUomId` is the base): right as it is.

### 6.7 Gateway entities

- `PaymentGatewayAuthorizeNet` and `PaymentGatewayPayTrace` are extensions of `PaymentGatewayConfig` by its key,
  holding only non-secret options; credentials moved to the config's `SystemMessageRemote`
  (`MethodEntities.xml:665-727`). Right as they are. Their rows of the migration map are in 7.
- `PaymentGatewayAccessToken [accessTokenKey]`: a hash of the connection as the key, the token encrypted, `expiresAt`
  an integer of milliseconds compared in script (`service/mantle/ext/account/gateway/PayTrace.js:190-199`, `:244`).
  Under Q9: `expireDate`, a date-time. It is a cache row; `PayTrace.js` is its only user.

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `PaymentTypeGlAccount [paymentTypeEnumId, organizationPartyId, isPayable, isApplied]` | `[paymentTypeGlAccountId]` | fields copied; the id made by the ETL (a hash of the old key if it must be re-runnable: the four ids do not fit 40 characters joined) |
| `PaymentInstrumentGlAccount [paymentInstrumentEnumId, organizationPartyId, isPayable]` | `[paymentInstrumentGlAccountId]` | as above |
| `ItemTypeGlAccount [itemTypeEnumId, organizationPartyId, direction]` | `[itemTypeGlAccountId]` | as above |
| `InvoiceTypeTransType [invoiceTypeEnumId, organizationPartyId, isPayable]` | `[invoiceTypeTransTypeId]` | as above |
| `TaxAuthorityGlAccount [taxAuthorityId, organizationPartyId]` | `[taxAuthorityGlAccountId]` | as above |
| `VarianceReasonGlAccount [varianceReasonEnumId, organizationPartyId]` | `[varianceReasonGlAccountId]` | as above |
| `GlAccountTypePartyDefault` | the same, or commented out | copied, or left behind (9.2) |
| `TaxAuthorityParty [partyId, taxAuthorityId, fromDate]` | `[taxAuthorityPartyId]` | one row for each Java row, `fromDate` a field; id made by the ETL |
| `GlAccountCategoryMember [glAccountId, glAccountCategoryId, fromDate]` | `[glAccountId, glAccountCategoryId]` | the row in effect, else the latest; earlier periods as audit rows of `fromDate` and `thruDate` |
| `BillingAccountParty`, `FinancialAccountParty`, `GlAccountParty` `[..., fromDate]` | the key without `fromDate` | as above |
| `InvoiceContent [invoiceContentId]`, `PaymentContent`, `PaymentMethodContent` | `RecordContent` | `recordEntityName` the owner's entity, `recordId` its id, the shared fields copied; `isImmutable` and `contentHash` empty |
| `BudgetReview [budgetReviewId]` | `Approval`, `ApprovalDecision` | one approval and one decision: the budget as the record, the result as the outcome, `reviewDate` as the date, `partyId` as the deciding party (the user from the party's account where there is one); no revision |
| `AuthorizeDotNet.PaymentGatewayAuthorizeNet [paymentGatewayConfigId]` | `mantle.account.method.PaymentGatewayAuthorizeNet`, same key | `duplicateWindow` copied; `login`, `tranKey`, `transactionUrl` to the config's `SystemMessageRemote` (`username`, `password`, `sendUrl`), encrypted again under the instance's key; `certificateAlias`, `apiVersion`, `cpVersion`, `cpMarketType`, `cpDeviceType` dropped; `publicClientKey`, `validationMode`, `lookupGraceSeconds` empty |
| `PayTrace.PaymentGatewayPayTrace [paymentGatewayConfigId]` | `mantle.account.method.PaymentGatewayPayTrace`, same key | `integratorId` copied (encrypted in Java, plain here); `username`, `password`, `hostName` to the remote; `apiVersion` dropped; `merchantId`, which the v3 API needs on every request, has no Java source: entered by an operator |
| `Invoice [invoiceId]`, `Payment [paymentId]` | the same key, + `organizationPartyId`, `financeDirection` | derived as in 6.1 |
| `Budget [budgetId]`, `TaxStatement [taxStatementId]` | + `organizationPartyId` | `TimePeriod.partyId` |
| `PartyAcctgPreference [organizationPartyId]` | the same | its Java fields copied; the new switches take their defaults, in the new policy rows if 3.4 is taken |
| `BillingAccountTerm`, `BitcoinWallet`, `PayPalAccount`, and those of section 5 the user confirms | commented out | left behind; a `PaymentMethod` whose kind was a wallet or PayPal migrates without its extension row |

The exchange rate set, the approval columns and the operation fields are new: no Java source.

## 8. Size of the work

File counts, as at the top (service and script, screen, data, test).

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| Six configuration keys | 6 (+ the duplicate check for `AssetTypeGlAccount`) | 3 writers (`AccountingSetup.js`, `LedgerServices.xml`, `TaxServices.xml`), 1 find by key, 1 new ranking helper used at 5 lookups | 4 Marble screens pass the id | 2 files, about 230 rows to give ids | 3, 3, 1, 1, 1, 1 files naming them |
| `TaxAuthorityParty` to a sequenced id | 1 | 9 | 0 | 2 | 6 |
| `GlAccountCategoryMember` natural key | 1 | 1 | 0 | 0 | 0 |
| Three unused dated associations | 3 | 0 (the party merge list is by field) | 0 | 0 | 0 |
| Content into `RecordContent` | 5 | 29 (10, 8, 5, 4, 2), with one entity rule and one service rule | 4 | 0 | 20 |
| Approvals into the one model | `Invoice` (9 columns), `PaymentRun` (7), `BudgetReview`, `CreditHoldDecision` | `InvoiceWorkflow.js`, `InvoiceServices.xml`, `SetupServices.xml`, `PaymentRuns.js`, `PaymentRunServices.xml`, `Budgets.js`, `Credit.js`, and the Boss services that show them (not counted) | not counted | 0 | `PaymentRun` 8, `CreditHoldDecision` 3, `BudgetReview` 1; invoice approval tests not counted |
| `AccountingPolicy` and the moved switches | `PartyAcctgPreference` (23 fields out), 1 new | 66 files name the entity; those reading a moved switch not counted | 12 | 8 | 74 |
| Organization on `Invoice`, `Payment`, `Budget`, `TaxStatement` | 4 | 15 files name `financeOrganizationPartyId`; the create services of each | not counted | demo data | not counted |
| Id lists to joins | 4 new joins | `Collections.js`, `PeriodClose.js` | 0 | 0 | not counted |
| Rate type | 5 fields on 5 entities | `Currencies.js` (`rateText`, `positiveRate` and their callers) | 0 | 0 | not counted |
| Key names (2.4) | 13 | each entity's 2 to 5 service files | 1 to 2 | 0 | 1 to 5 each |
| Commented out | 13 to 20 | 0 (the party merge's list loses the names) | 0 | 0 | 1 (the access walk's list) |

## 9. Corrections to the first pass

1. **The configuration lookups do not use the keys.** K2 reads as though account determination finds rows by key; it
   finds lists by field and takes the first (2.3). The key change is cheap in the posting code and costs the writers
   and the seed data; and the sequenced precedent, `AssetTypeGlAccount`, has no duplicate check and no ids in its seed
   rows.
2. **`GlAccountTypePartyDefault` is written and never read.** The PostingDefaults screen stores rows
   (`AccountingSetup.js:93`), the party merge moves them (`ContactBookServices.xml:1164`), and no posting service
   reads them (the comment at `LedgerServices.xml:102-103` is its only other mention; Moqui Java names it in the same
   file only). A user can set a per-party account that has no effect.
3. **The product account lookups ignore a key column.** `ProductGlAccount` and `ProductCategoryGlAccount` have
   `glAccountTypeEnumId` in the key, and `InvoiceAutoPostServices.xml:678-691` finds by product or category and
   organization only and takes the first row: two rows of different account types give an arbitrary account.
4. **`TaxAuthorityParty` is not a dated association** (2.1), and `GlAccountCategoryMember`'s key is unchanged from
   Java (the extension at `AccountAndConfigAndTransactionExtensions.xml:24-27` only repeats `fromDate` as a key field).
5. **The unused list is short by seventeen in this domain**: ten named only in entity definition files, seven named
   only in the party merge's field list or a test's list (5).
6. **Budget approval checks the creator only** (`Budgets.js:191`): a budget has no list of who changed it, so a user
   who edited another's draft may approve it, which the invoice and payment run rules refuse. The one approval model
   with contributor rows closes it.
7. **`Invoice.financeOrganizationPartyId` is not the organization on `Invoice`** (6.1); the legacy
   `overrideOrgPartyId` is a third notion on the same entity, and the plan's D1 does not mention documents between two
   internal organizations.
8. **The approval columns are not `approvedRevision`**: `Invoice.approvedSourceVersion` is a `text-long` fingerprint,
   `PaymentRun.approvedVersion` a `text-medium` one, and an intercompany bill's second approval records no version.
9. **`PostingOperation` is not a posting entity** but Mantle's operation record, also read as data; and
   `PaymentReview` is a receipt as well as a preview (3.6).
10. **The exchange rate text is not exact at its source**: every rate comes from a `number-float` (6.6).
11. **`AccountingCloseRun.closingAcctgTransIds` has no reader** (6.2).
12. **`PartyAcctgPreference`'s growth is mostly not accounting's**: 10 of its 23 new fields are order, return,
    warehouse and document settings (3.4).

Not checked in this read: the Marble and Boss screens field by field (only which files name an entity); `EtlRun` and
`OperationResult` in the framework; `MessageDelivery` against `DunningNotice`; whether any `PartyAcctgPreference`
switch is needed as of a past date; the data loader's handling of a seed row with no id; `SupplierBillSubmission`,
`PortalPaymentAttempt` and `PaymentLifecycleEvent` beyond their definitions; the view entities of
`entity/account/*Views.xml` and `entity/other/BudgetAndTaxViews.xml` (those of the ledger configuration were read:
2.3).
