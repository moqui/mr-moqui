# Data model review: accounting and ledger

Domain read of `mantle.account.*`, `mantle.ledger.*`, `mantle.other.budget` and `mantle.other.tax` (135 entities, 85
legacy) for [Data-Model-Review](../Data-Model-Review.md), 2026-12-12. Paths with no component are under
`runtime/components/addon/mr-mantle/`; `boss:` is `runtime/components/addon/mr-boss/`. "Named" counts are files, by a
word match of the entity's short name in `*.xml`, `*.js`, `*.qvue`, `*.json`, `*.rs`, `*.ts` under
`runtime/components/addon`, `base`, `test` and `crates`.

## 1. Summary

- For ledger defaults (§2.3), rank organization before specificity and reject conflicting ties. Six tables
  get sequenced ids and six retain their keys. B2 retired the thirteenth.
- Preserve ledger classification and tax periods. Use R2 for retired associations.
- Keep shared invoices, payments and applications with scoped records for each organization. Reconcile each
  bank leg independently. The invoice header keeps only the status both sides share (R27), and one payment may settle
  two sellers' invoices through due-to and due-from (R26). See §6.1 and the snapshot map in §7.
- `PostingOperation` is Mantle's operation record for 33 service files; `PaymentReview` is a second receipt (3.6).
- 10 of `PartyAcctgPreference`'s 23 new switches belong to other domains (3.4). Seventeen more entities are unused (5).
- Largest work: approvals into the one model (3.5), the six keys with their seed data, content (29 service files),
  the organization on `Invoice` and `Payment`.

## 2. Keys

### 2.1 Dated associations (Q1)

| Entity | Key now | Business match | Written and read by | Disposition |
|---|---|---|---|---|
| `BillingAccountParty` | `[billingAccountId, partyId, roleTypeId, fromDate]` | without `fromDate` | nothing; named only in the reference check of `delete#Contact` (`service/mantle/party/ContactBookServices.xml:1152`) | Retire (R2) |
| `FinancialAccountParty` | `[finAccountId, partyId, roleTypeId, fromDate]` | without `fromDate` | nothing; the contact delete check only (`ContactBookServices.xml:1154`) | Retire (R2) |
| `GlAccountCategoryMember` | `[glAccountId, glAccountCategoryId, fromDate]` | account and category | `ledger/AccountServices.xml:301–311` | `glAccountCategoryMemberId` per period |
| `GlAccountParty` | `[glAccountId, partyId, roleTypeId, fromDate]` | without `fromDate` | nothing; the contact delete check only (`ContactBookServices.xml:1161`) | Retire (R2) |
| `GlBudgetXref` | `[glAccountId, budgetItemTypeEnumId, fromDate]` | `[glAccountId, budgetItemTypeEnumId]` | nothing at all (5) | Retire (R2) |
| `TaxAuthorityAssoc` | `[taxAuthorityId, toTaxAuthorityId, fromDate]` | `[taxAuthorityId, toTaxAuthorityId]` | nothing at all (5) | Retire (R2) |
| `TaxAuthorityParty` | `[partyId, taxAuthorityId, fromDate]` | `[partyId, taxAuthorityId]` | below | `taxAuthorityPartyId` |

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

Keep the end and create behavior in `AccountServices.xml:301–311`. A return to the same category
creates a separate period. Preserve historical queries, check effective membership at each boundary and
index the business match. Retain the registration periods in `TaxServices.xml` and `CustomerFinanceServices.xml`.

`PaymentGatewayOrganization [organizationPartyId, paymentGatewayConfigId]` has dates outside its key
(`entity/account/MethodEntities.xml:493-504`). Check planned switches and reinstatement. Default to period ids
unless a single current binding suffices.

### 2.2 Dated settings rows and events keyed by their time

None of the domain's settings rows has a date in its key (all have a sequenced id: 3.4). `TaxAuthorityParty` joins
this class (2.1). `InvoiceScheduleOccurrence [invoiceScheduleId, occurrenceDate]` is a period that is the identity
(a `date`): keep.

### 2.3 The ledger configuration (K2)

**Built (December 15).** The six tables below that change have a sequenced id and their old key columns as fields with a
non-unique index on `[organizationPartyId, <type field>]`. Every lookup takes its row through one helper,
`service/mantle/ledger/LedgerConfigRank.js`: the posting organization and its rollup parents by distance (as of the
posting's date), the nearest organization with a matching row first, then within it the row with the most dimensions of
the exact value (an `E` or empty one matches any), and two rows of one rank that answer differently refused as
`LEDGER_CONFIG_CONFLICT`, naming both. Explicit overrides stay first, and the order of the tables is the lookup's: the
product's mapping and its categories' (ranked by organization the same way; two categories of one organization that answer
differently are a conflict), the asset type's, the tax authority's, then the item type's. `AccountingSetup.js` finds a
mapping by its dimensions under the organization lock and edits the one row of a combination (an asset mapping of a type,
class and asset saved twice is refused, `MAPPING_EXISTS`); its clone and the chart template's copy give a copy a new id;
`migrate#PayrollOrigin` finds by fields and makes rows with ids; `store#TaxAuthority` finds the organization's row by its
fields under the organization lock. The 230 seed rows and `AssetTypeGlAccount`'s 12 carry ids (`DS_<table>_<key>`). The Java
rows come in through `java-ledger-config`. Specs: `test/ledger/LedgerConfigRank.spec.js` and the store and clone feature of
`AccountingControls.spec.js`. What follows is the read that led to it. A new row of the six has one writer, `service/mantle/ledger/LedgerConfigStore.js`, which under the organization's lock finds
the row of the same dimensions and refuses a second (`MAPPING_EXISTS`) or, asked to keep, answers it: the posting defaults' store
and clone, the chart template's copy, `migrate#PayrollOrigin`, the tax authority's account and the BOSS demo all go through it.
No unique index on the dimensions: they are all filled (`E` is the stored either), but a dimension added later would change
the index, which section 2 of the plan refuses once a release is out, so the lock and the one writer keep the rule. A category
mapping is refused at save (`CATEGORY_MAPPING_CONFLICT`) when a product now in the category is also in another category of the
organization mapped for the same account type to other accounts; a product put in both later is caught at posting, since the
save cannot know of it.

How a row is found. Every posting service asks one of these lookups. The first four expand the organization to itself
and its parents and find over the list (`service/mantle/ledger/LedgerServices.xml:240-261`, `PrtOrgRollup`); the last
two try the organization and then call themselves for its parent:

| Lookup | Order of tries | Lines |
|---|---|---|
| `get#PaymentTypeGlAccount` | `Payment.overrideTypeGlAccountId`; `PaymentTypeGlAccount` by type, payable, applied, organization in the list; the same with `isApplied = 'E'` | `service/mantle/ledger/PaymentAutoPostServices.xml:340-384` |
| `get#PaymentMethodGlAccount` | `Payment.overrideGlAccountId`; `PaymentMethod.glAccountId`; `CreditCardTypeGlAccount`; `FinancialAccountTypeGlAccount` or `FinancialAccountReasonGlAccount`; `PaymentInstrumentGlAccount` by instrument and payable, then `isPayable = 'E'` | `PaymentAutoPostServices.xml:385-467` |
| `get#InvoiceTypeTransType` | `InvoiceTypeTransType` by type, payable, organization in the list; with no account, `GlAccountTypeDefault` for `GatAccountsPayable` or `GatAccountsReceivable` | `service/mantle/ledger/InvoiceAutoPostServices.xml:613-650` |
| `get#InvoiceItemGlAccount` | for a product line, since B1: `ProductGlAccount`, then `ProductCategoryGlAccount` of the product's categories, each of the item type's account type and of the organization before its parents; then `AssetTypeGlAccount` of the product's asset type; for a tax line `TaxAuthorityGlAccount`; then `ItemTypeGlAccount` by item type and direction or `'E'` | `InvoiceAutoPostServices.xml:651-745` |
| `get#AssetTypeGlAccount` | by asset; by type and class; by type with no class; then the same for the parent organization | `service/mantle/ledger/AssetAutoPostServices.xml:1019-1067` |
| `get#DefaultGlAccountByType` | `GlAccountTypeDefault` of the organization, then of its parent | `LedgerServices.xml:303-332` |

Three things follow from the code:

- **The lookups are `entity-find` by field, not finds by key.** Only three places find one row by the whole key:
  `AssetAutoPostServices.xml:899` (`VarianceReasonGlAccount`), `service/mantle/other/TaxServices.xml:369`
  (`TaxAuthorityGlAccount`) and `service/mantle/ledger/AssetBooks.js:46` (`GlAccountTypeDefault`). A key change costs
  the writers, not the posting.
- **"Most specific row" is not implemented.** `PaymentAutoPostServices.xml:360-375`, `:455-466`,
  `InvoiceAutoPostServices.xml:629-635` and `:673-678` take element 0 of a list with no `order-by` over the
  organization and its parents; the item type find also mixes the exact direction with `'E'` in one unordered list.
  That row also gives the account type by which the product and category mappings are matched, so a wrong pick there
  misdirects them too. The tax authority lookup and, since B1, the product and category lookups order by the
  organization list (`:701`, `:714`, `:735-736`). With one more dimension this becomes wrong more often; the fix is
  one helper that ranks rows (own organization before parent, exact value before any). Preserve explicit transaction
  overrides before searching configuration. Search the posting organization first and then its ancestors in order.
  Within each, rank applicable matches by specificity. A subsidiary's general rule beats a parent's payable-only rule.
  Reject conflicting matches of equal rank and report them on import. Exercise this with reversed insertion order and
  repeat after seed reload. This ranking is within one table. The order of the tables stays as the lookup has it, so a
  parent's mapping of one product still beats the subsidiary's mapping of its category.
- **Several parents.** `expand#ParentOrganizationList` (`LedgerServices.xml:240-261`) walks each parent to the top
  before the next one, and finds the parents in no order, while the last two lookups follow only the first parent. The
  helper orders them by distance from the posting organization, and refuses two matches at one distance as a conflict.
- **The key lists live in five writers**: the one store service (`service/mantle/ledger/AccountingSetup.js:54-100`,
  find by key and create or update at `:406-420`); its `clone` (from `:422`), which copies an organization's rows by
  the same key lists and must not carry the source's id to the copy; the copy from a chart template
  (`LedgerServices.xml:77-100`); `migrate` in `service/mantle/account/PayrollOrigin.js:150`, which finds
  `PaymentTypeGlAccount` and `InvoiceTypeTransType` by their whole key and creates rows with no id; and the demo
  (`mr-boss/service/ironstone/accounting/Demo.js:1213`, `:1445`). The reference check of `delete#Contact`
  (`ContactBookServices.xml:1162-1168`) reads them by field and does not change. Marble's organization settings
  screens write through that one service (`mr-marble/screen/SimpleScreens/Accounting/OrgSettings/InvoiceTypes.xml:28`,
  `:36`, and its siblings `ItemTypes`, `PaymentTypes`, `PaymentInstruments`, `TypeDefaults`, `FinAcctTypes`,
  `FinAcctReasons`, `AssetTypes`) and read the `*Detail` view entities, which take every field of the configuration
  entity (`entity/ledger/AccountAndConfigAndReportAndTransactionViews.xml:44-113`): a new id comes through the views
  with no change, and each screen passes it for an update.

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
| `GlAccountTypePartyDefault` | `[organizationPartyId, partyId, roleTypeId, glAccountTypeEnumId]` | 0 | No lookup read it | Retired (B2) |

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

Built (December 16, K3 batch 4D): every row of the table but `PostingOperation`, with the children that share the key
(`AccountingSetupBalance.accountingSetupRunId`, `AccountingPeriodRunResult.accountingPeriodRunId`,
`DunningNoticeInvoice.dunningNoticeSeqId`). The prefixed references keep their names and their key-maps follow
(`Invoice.openingSetupRunId`, `supersededByRunId`, `reversedByRunId`, `reverseOfRunId`). `PaymentLifecycleEvent` holds no
review key. `PostingOperation.previewId` stays: a copy of whichever preview a posting confirmed (journal, inventory
revaluation), left with `operationKey` for M6; `EntityLib.confirmPosting` takes the preview's id from the operation, as
each preview now names its key for itself. Service parameters, screen parameters and answers keep their names, mapped
where the row is read or written (`previewId`, `rateProposalId`, `importId`, `submissionId`, `setupRunId`, `closeRunId`,
`periodRunId` and `resultSeqId`, `noticeSeqId`, `scheduleSeqId` in a schedule's portions, `entrySeqId` of a template's
lines); no REST resource holds these keys. None has a Java source, so no import set changes. A database made before this
change is cleaned and loaded again (R28).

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

**Built (December 15), R42.** The port's switches left `PartyAcctgPreference`, which keeps its Java fields and the two the
approval kind reads (`invoiceApprovalRequired`, `allowAccountingSelfApproval`). The accounting ones and
`returnSettlementRequired` are a dated `AccountingPolicy`, the five document fields a dated `DocumentPolicy`
(`entity/ledger/ConfigEntities.xml`; `invoiceEmailTemplateId` is an `id` now), each in the one form; the order confirmation
at placement, the sales invoice finalized at ship and the commercial revision are `SalesPolicy` fields, and the kit cost is
`WarehousePolicy`'s operation policy. All are read as of now (`service/mantle/ledger/OrganizationPolicies.js`,
`find#AccountingPolicy`, `find#DocumentPolicy`, `SalesApprovals.js switchOn`, `KitCost.js enabled`). Each keeps the trigger and
shape of the preference it came from. The accounting and document switches are a whole row of the organization whose
`PartyAcctgPreference` governs it: an organization with a preference of its own reads only its own rows, and with none in
effect every switch is off, whatever its parent's; only one with no preference of its own takes the row of the preference it
inherits. The order switches and the kit cost are read field by field: a `SalesPolicy` or an operation policy (the facility's
row, then the organization's) that leaves one empty takes the nearest parent's that sets it. Of two parents at one distance
both take the one `find#PartyAcctgPreference` takes, the first its rollup find answers (`OrganizationPolicies.js
rollupChain`), where the posting match tables of 2.3 refuse the tie. `store#Preferences` still shows and saves the accounting and document switches with the
preference (one revision for both: the latest change of the preference and of the organization's own policy rows), publishing
a successor from now that keeps what it is not given; the order switches are saved with the Sales defaults
(`store#SalesPolicy`, `store#SalesCommercialRevision`, which publishes a successor now) and the kit cost with the operation
policy. `LedgerServices.store#OrganizationSwitches` sets any of them, wherever kept, for Mantle's own writers (an accounting
setup, a demo, a spec), the accounting and document ones on the organization whose preference governs it, as an update of that
preference did; an organization's first own preference takes the switches it inherited; a change at the instant the row in
effect started corrects that row. No Java table holds these
switches, so no import set maps them. The one form also reached the accounting policies of the table below:
`createdByUserId` in place of `changedByUserId` and `changeReason` as `text-long` on `CustomerCreditPolicy`,
`InvoiceMatchPolicy`, `BudgetControlPolicy`, `DunningLevel` and `SettlementTermLine` (which also names the organization that
published the line; the term stays shared), and the two fields added to `BankMatchRule`, `MaintenanceCostPolicy`,
`TaxAuthorityRate` and `FixedAssetClass`. A row keeps the reason it started for; ending it writes the reason as the change
reason of `thruDate` in the audit log. `CustomerCreditPolicy`'s save keeps a setting not sent (told by its presence among the
parameters, since one not passed reads as empty) and clears one sent empty.

`InvoiceMatch` when a bill moves to another buyer (December 15, `InvoiceScope.js` `matchesFollow`): an ended match and its
lines follow the bill to its new payable book; an applied match, whose lines bill the first buyer's order lines and
receipts, is refused (`MATCH_APPLIED`) until it is unapplied.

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

**Built (December 15)** on `mantle.approval` ([People 3.5, What is built](People.md#what-is-built)); the rest of this
section is the record of the forms before it.

- **Invoices.** `AakInvoice` (a receivable book) and `AakPayable` (a payable book), each an approval of the invoice for the
  book's organization (R27), bound to the draft's fingerprint. The drafter and each changer are `ApprovalContributor` rows;
  a change voids both books' approvals. `invoiceApprovalRequired` and `allowAccountingSelfApproval` stay on
  `PartyAcctgPreference` as switches the kinds' hook reads. The six approval columns leave `InvoiceOrganization`; the book's
  projection derives the approver, date and self-approval from the model. Where the kind requires an approval (the
  organization's `ApprovalPolicy` rows of the kind, else the default step where `invoiceApprovalRequired` is Y) the approver's decision is asked and decided through the engine (`request` by the invoice
  itself, `decide`): rules, a quorum, steps and separation apply, and the invoice moves only once every step is approved
  (`change#InvoiceState` answers `APPROVAL_WAITING` till then, keeping the decision). The workflow checks the permission and
  the contributors first, for its own refusals. Where nothing is required (an invoice of an organization that does not
  approve its invoices and has no rule of the kind, a bill a Mantle service approves as its step there) the workflow's
  check is the decision, recorded (`record`). Whether a book needs an approval is the engine's answer (`requirementsFor`),
  not the switch: a rule of the kind whose band fits the invoice requires its approvers though `invoiceApprovalRequired` is N.
  R39: a payment is refused where an approval is required and the bill is not approved, else the payer is recorded as
  approver, self-approved; money taken is always recorded; opening bills are imported decisions. A receivable's finalize
  waits for the approval by the same test. A write-off's maker, an invoice approver, is its approver (SEC-BOS-127): the
  decision is recorded, self-approved, whatever the rules would route, since a settlement applies it in the same confirm. The
  invoice status flow's Approve transitions carry no permission of their own: the workflow and the engine decide, reading
  `INVOICE_APPROVE` as `ProductAccess.has` does (an administrator holds it with ADMIN's seed grant ended). An invoice is
  marked sent by hand only with a delivery on its way or out (queued, sending, retrying, sent, uncertain), never a failed or
  suppressed one. A return's credit,
  approved before without regard to `invoiceApprovalRequired`, needs an approver other than its drafter where approval is
  required, unless self-approval is allowed.
- **Who decides an accounting kind.** The hook answers the engine's `approvers` and `mayDecide` (People 3.5): a step decided
  by a permission's holders goes to the holders who work for the organization as accounting scopes a user (an agent,
  employee or member of it or of its parent, `get#PartyInternalOrgIds`), not to its staff alone; an
  `ACCOUNTING_ALL_ORGANIZATIONS` holder or an administrator decides too without being listed (so the notices and inboxes do
  not go to every one of them). Each still needs an enabled account holding the kind's permission as accounting reads a user's (the hook's
  `holdsPermission`, `ProductAccess.heldBy`: an administrator holds every permission, a project client none), and is not
  self, a contributor or separated. A rule naming a user, a group or a person is the engine's own route.
- **No backfill of lost authors.** The user-id lists the contributors replace (`InvoiceOrganization.draftChangedByUserIds`,
  `PaymentRun.changedByUserIds`, the budget's audit-log check of who wrote its amounts) are not carried into
  `ApprovalContributor`: MR databases before 0.1.0 are disposable (R28) and Java has none of these fields, so there is
  nothing to convert. A draft changed before the change of model has only the authors recorded since.
- **Payment runs.** `AakPaymentRun` with `PaymentRunApprovalFact` (the approved total and the organization, per decision),
  asked and decided through the engine as an invoice is (the run is approved once every step is); the creator and changers
  of the selection are contributors; a change of the selection or of a supplier's bank details voids the approval with its reason;
  execution refuses a run whose approval no longer holds. The nine approval columns leave `PaymentRun`.
- **Budgets.** `AakBudget` on the budget, decided as the budget's own request; every writer of its header (while it is a
  draft), items and details is a contributor (9.6 and S3 closed: not only the creator is refused). Its revision is a hash of
  the ids and amounts of the header, items and details, so a deleted item supersedes an earlier vote. `BudgetReview` is
  gone; the import converts it. The budget, credit hold and standard cost kinds answer `approvers` and `mayDecide` as the
  invoice kinds do (`account/AccountingApprovers.js`).
- **Credit holds.** `AakCreditHold` on the hold (`OrderHoldReason`, revision its placement), asked by the hold and decided
  in one release with the policy's expiry; `CreditHoldRelease` keeps the exposure and limit. The order's enterer and
  placer do not release it unless `allowAccountingSelfApproval`. `CreditHoldDecision` and the hold's link back to it are
  gone.
- **Standard costs** (R43). `AakStandardCost` on `ProductStandardCost`; its drafter, editors and component authors are
  contributors; `ProductCatalogSetting.allowCostSelfApproval` is the self-approval policy; `approvedByUserId` leaves the
  entity (the estimate keeps `state`, `approvedDate` and its PDF).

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
| `PaymentReview.operationKey` | `id` | yes after T3 | The review row is locked and stores the result (`PaymentServices.xml:2905–2975`). | T3 added uniqueness after two confirmations could pass the same count check. Keep concurrent confirmation coverage when moving to F7. |
| `PaymentGatewayResponse.operationKey` | `id` | no (index with `paymentId`) | the payment is locked, then the latest response of the key is replayed (`PaymentServices.xml:1572-1589`) | no |
| `PaymentGatewayResponse.idempotencyKey` | `text-short` | no (index) | sent to the provider; a lost answer is looked up by it (`service/mantle/ext/account/gateway/GatewayLib.js:135-137`) | no |
| `AccountingCloseRun.operationKey` | `text-short` | no | a copy; the guard is `PostingOperation` and the organization lock (`service/mantle/ledger/PeriodClose.js:685-689`, `:709`) | no |
| `LandedCostAllocation.operationKey` | `id` | no | a copy on each allocation of one operation (`service/mantle/ledger/AssetCosts.js:582`, `:615`, `:703`) | no |
| `PaymentLifecycleEvent.operationKey` | `id` | no | a copy (`PaymentLifecycle.js:232`) | no |
| `SupplierBillSubmission.operationId` | `text-short` | no | not checked | not checked |
| `Invoice.workflowSourceKey` | `text-medium` | no (index) | "a second invoice of the same source is refused" (`Payables.js:297`); not read further | not checked |
| `DunningNotice.noticeKey` | `text-medium` | no | not a retry key: a hash to find a recent notice of the same customer and level (`Collections.js:516-520`) | |

Keep `JournalPreview` and `PaymentReview`. The journal's confirmation currently lives on `PostingOperation`
and the payment combines a preview, claim and result. Share expiry, fingerprint, concurrency and receipt
handling under M6 with `AssetRevaluationPreview` and `ProductCostCalculation`. Keep authorization, expiry
policy, result links and recalculation in each domain. Refuse a refund after a material amount change.
For an authorized retry with matching inputs, replay the completed receipt even after the preview expires.

T3 added uniqueness to `PaymentReview.operationKey`. Keep the guard while moving the receipt to F7.
Route the 33 service files through the existing library. Keep posting scope and preview evidence in the
extension. Preserve user and result lookups and the changed-input refusal. Replaying an operation must
never create a second application, reversal or bank leg.

Built (December 16, 4E): every `operationKey` on a domain row is `text-medium` (the caller's key, a back reference to
its receipt); `PaymentDeposit.requestHash` is `text-medium`. `create#DepositSlip` claims a scoped `OperationReceipt`
(kind `payment`, `DepositSlipCreate`, scoped by the organization, with the request hash) under the bank account's lock
through `mantle/ledger/KeyedCreates.js`, the deposit's unique key still refusing another user's key; a replay answers the
first deposit from its completed receipt, a deposit under the key that has none completes the claim before it answers,
and a changed request is `OPERATION_KEY_CONFLICT` (`AccountingBankReconciliation.spec.js`). `PaymentReview`
already claims its receipt (`PaymentSettlement.js` `receipt`), T3's index kept. `PaymentGatewayResponse` is not routed:
it is the gateway attempt, replayed per payment by its latest response and run again with the same idempotency key
after an unknown outcome is resolved as not done, which a completed receipt would forbid; the operations that call the
gateway hold their own receipts (M6: the operation and its attempts stay distinct).

Built (December 16, 4E, `PostingOperation`): `PostingOperation.operationKey` is `id-long` and `requestHash`
`text-medium`. Every posting through `EntityLib.operation`/`complete`, `confirmPosting` (journal post, revaluation) and
now the journal reversal (`Journals.js` `reverse`, which wrote the row itself) claims its `@posting:` receipt first; a
retry of a reversal answers the first and a changed one is `OPERATION_KEY_CONFLICT` (`AccountingControls.spec.js`). The
row keeps its fields, not trimmed to the posting's own facts, because each duplicate is the only copy for a writer the
receipt cannot hold: a bearer or guest flow with no user (shop cart, checkout and reorder, the capability postings),
a record keyed by its source and written by whoever changes it (`wec:` project costs, whose `resultJson` is the running
list of posted lines; `ia:`/`ra:` issuance and receipt adjustments, which also run from jobs), and the rows whose `status`
carries a posting's progress (journal `pending`, revaluation `posting`, quote award `pending`/`approved`, adjustment
`error`); the Boss lists read `userId` and the award reads `submittedDate`. Trimming waits for a receipt principal other
than a user (a capability, the system).

### 3.7 Queues, mechanisms and reuse (M7, M8, M9)

- A `DunningNotice` holds reminder facts. Link it to delivery attempts. Keep its reasoned settlement of
  unknown sends (`Collections.js:608–640,670–677`). See [invoice delivery](#invoice-delivery).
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
  extension was considered and dropped (M9): they share six fields only. Both entities stay. `InvoiceHold` is named in 8
  service files, 4 screens, 13 tests.
- **Repeated billing (M9).** `InvoiceSchedule` with its occurrences stands alone:
  `service/mantle/account/RecurringInvoices.js` names no order, subscription or store contract. The design decision
  the plan asks for is across domains and is not made here.
- **Status against enumeration (M9).** See 6.5.

## 4. Parallel legacy and new models (M10)

| Area | Legacy side | New side | Reads and writes | Proposed state of the legacy entities |
|---|---|---|---|---|
| Customer credit | `BillingAccount`, `BillingAccountParty`, `BillingAccountTerm` | `CustomerCreditPolicy`, `CreditHoldDecision`; and legacy `FinancialAccount` for a customer's credit balance | Nothing writes or reads a `BillingAccount` row; `PaymentServices.xml:820`, `:891`, `:950` only pass `billingAccountId` to `PaymentApplication`. `Credit.js` reads no billing account | Retire all three under R2. Deprecate the remaining billing account fields and reconcile source references. |
| Reconciliation | `GlReconciliation`, `GlReconciliationEntry` | `BankReconciliation`, `BankReconciliationLine`, `StatementImport`, `BankMatchRule`, `PaymentDeposit`, over legacy `PaymentMethodTrans` | No service names `GlReconciliation` but the reference check of `delete#Contact`; no code names `glReconciliationId` outside entity files | Retire both under R2. Keep `PaymentMethodTrans`. |
| Budgets | `Budget`, `BudgetItem`, `BudgetRevision`, `BudgetRevisionImpact`, `BudgetReview`, `BudgetParty` | `BudgetControlPolicy`, `BudgetCommitment`, `BudgetContent` | The new code writes the legacy entities (`Budgets.js:174-210`) | Still the record, except `BudgetReview` (3.5). `BudgetScenario`, `BudgetScenarioApplication`, `BudgetScenarioRule`, `GlBudgetXref`, `PaymentBudgetAllocation` unused (5) |
| Payment terms | `SettlementTerm`, `InvoiceTerm` | `SettlementTermLine`, `InvoiceDueSchedule` | `SettlementTerm` is the header of the new lines (21 service files); `InvoiceTerm` is named nowhere | `SettlementTerm` the record; `InvoiceTerm` commented out |
| Tax | `TaxAuthorityCategory`, `TaxAuthorityAssoc`, `TaxAuthorityParty`, `TaxGatewayConfig` | `TaxAuthorityRate` | `TaxAuthorityCategory` is named once, in a list by category (`service/mantle/product/CategoryTree.js:284`, not read further); `TaxAuthorityAssoc` nowhere | `TaxAuthorityParty` and `TaxGatewayConfig` the record; `TaxAuthorityAssoc` commented out; preserve `TaxAuthorityCategory` pending a check of the category lookup |
| Gift cards | `GiftCard`, `GiftCardFulfillment` | none; a gift card is a `FinancialAccount` of type `GiftCard` (`data/20-install/60PostingDefaults.xml:384`) | Neither entity is written or read | Retire both under R2. Flag any outstanding balances for resolution. |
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
| `GiftCardFulfillment`, `BillingAccountParty`, `FinancialAccountParty`, `GlAccountParty` | not listed | Named in code only in the reference check of `delete#Contact` (`ContactBookServices.xml:1152-1161`): never written, so the check finds nothing |
| `GlReconciliation` | not listed | Party merge list and an access walk's entity list (`boss:test/acceptance/Accounting/AccountingAccessWalk.spec.js:99`) |
| `BillingAccount` | not listed | No row is written or read; definitions in `entity/account/PaymentEntities.xml`, `InvoiceEntities.xml` and `entity/order/OrderEntities.xml` refer to it by `billingAccountId` |
| `PaymentFraudEvidence` | not listed | Party merge list and relationships from three entity files; no service writes it |

R2 covers the three initial and seventeen additional candidates. Before removing them check indirect consumers,
including automatic forms, the contact delete check and the access walk. B2 already retired `GlAccountTypePartyDefault`.

## 6. Fields

### 6.1 The organization (D1, Q7)

| Entity | Has | How the organization is found today | For an existing row |
|---|---|---|---|
| `Invoice` | Parties, override, finance organization and direction | Ledger checks both endpoints and accounting preferences. | Keep one invoice and identify each book and its side separately. |
| `Payment` | Parties, override, bank methods | Both endpoints can participate, including a single owner transfer. | Keep one payment, direction per organization and incoming and outgoing legs. |
| `Budget` | `timePeriodId` | the period's party (`Budgets.js:47-52`) | `TimePeriod.partyId` |
| `TaxStatement` | `timePeriodId`, `partyId` (whom it is for) | the period's party (`service/mantle/other/TaxStatements.js:17-19`) | `TimePeriod.partyId` |
| `BillingAccount` | `billFromPartyId`, `billToPartyId` | unused (4) | `billFromPartyId` |
| `PaymentMethod` | `ownerPartyId` | an organization's own method is owned by it; a customer's by the customer | not a document: no organization proposed |
| Applications, holds, gateway results and content | Various parent ids | Follow each actual use. | A shared application is counted once. Scope private rows by the organization record or leg. |

`financeOrganizationPartyId` and `financeDirection` are not a general organization column. They are set by three
services only: a credit memo linked to its original (`InvoiceServices.xml:2443-2448`), a reversed draft (`:3922`)
and a manual receivable (`:4068-4069`), and by demo data. They exist because a credit reverses the parties
(`InvoiceServices.xml:2436`), so from and to no longer say whose document it is or on which side. Every list has to
allow for both forms: a payable is "to the organization with no direction, or the finance organization with direction
payable" (`service/mantle/account/Payables.js:19-34`; the receivable twin at `InvoiceWorkflow.js:686-694`).

**D1 and R1.** Keep shared commercial facts once. Use a single organization entity per transaction type.

| Identity | Belongs there | Invariant |
|---|---|---|
| Invoice or payment id | Parties, original amount and currency, common items and issue references | No duplicated commercial total. Preserve separately entered source documents. |
| `InvoiceOrganization` or `PaymentOrganization` | Parent id, organization, direction, state, approval and ledger links | Unique parent, organization and direction. Index by organization, direction and state for lists. |
| `PaymentLeg` | Payment, organization, incoming or outgoing role, account, method, amount and currency, reconciliation, deposit, statement and posting references | Distinguish both legs even within one owner. |
| `PaymentApplication` | Original and applied amounts and endpoints, including credits or payment pairs | Aggregate before joining organization rows. Identify posting purpose and organization for reversal. |

**What the header status keeps (R27).** `Invoice.statusId` is one field for both sides today, so a buyer's approval sets
`InvoiceApproved` and takes the invoice out of the seller's receivables (`ledger/Aging.js:12-13`). The proposed split:

| Status now | On `Invoice` | On `InvoiceOrganization` |
|---|---|---|
| `InvoiceInProcess`, `InvoiceCancelled` | The same | |
| `InvoiceIncoming` | Draft, as received from outside | The buyer's: incoming |
| `InvoiceFinalized`, `InvoiceSent`, `InvoiceAcked` | The same | |
| `InvoiceReceived`, `InvoiceApproved` | Finalized: the seller issued it | The buyer's: received, approved |
| `InvoicePmtRecvd`, `InvoiceWriteOff` | The last shared status its history shows, else finalized | The seller's: paid, written off |
| `InvoicePmtSent`, `InvoiceBilledThrough` | As above | The buyer's: paid, billed through |

An invoice with one internal organization follows the same table and has one organization row. A supplier's bill is one
(R27): its header is `InvoiceIncoming` while it is entered and `InvoiceFinalized` once received, since the supplier has
issued it, and received, approved and paid are the buyer's row. So a finalized header does not mean we issued the
invoice. A reader that takes it so must also look at the direction: the posting rule for a finalized invoice, the
finalized email and its PDF, aging and the sales reports named below. What reads or reacts to
the one status moves with it:

- The rules of `service/AccountingLedger.secas.xml:17-58` (posting, reversal) and `AccountingInvoice.secas.xml:81-149`
  (paid by a zero total, due schedule, applying payments, cancel, unpay, the finalized email) start from the header's
  change or from the organization row's, whichever now holds the fact.
- `update#InvoiceTotals` and `apply#InvoicePayment`, which set the paid statuses.
- The status lists in `Aging.js`, `FinanceReports.js:269`, `SalesAnalysis.js:25`, `SalesForecasts.js:46`,
  `TaxStatements.js:11`, `CollectionServices.xml` and the portals.

The status transitions need a flow for each entity. Not checked: which status a Java invoice between two internal
organizations holds most often, which decides how many rows the import has to resolve from history.

**Access and posting.** Start lists at the organization record. Restrict direct header, item, attachment and
update paths too. A row filter cannot reach a child table: it compares fields of the entity it names or of a member of
the view being read (`applies_to`, `crates/moqui-core/src/user/filter.rs`). So keep the party filters on `Invoice` and
`Payment` in `data/15-seed-initial/OrganizationFilters.xml:8–17,72–81`, add `overrideOrgPartyId`, which they leave out
today, and add filters on `InvoiceOrganization`, `PaymentOrganization` and `PaymentLeg` by `organizationPartyId`. The
party filter lets an organization see the header and lines of a shared invoice, and the other side's approvals, notes
and ledger links are on a row it cannot read. Search scopes the same entities by the same party fields
(`search/SearchScope.js:15-17`). Change
checks before and after locking in `InvoiceWorkflowLib.js:95–115`. Include customer overrides of seed
filters. Test an actor for each side, both and neither, on a direct read of the parent, through a view and in search.
Preserve payroll and audience restrictions.

Seller issue can post both books. Buyer approval must preserve seller approval and due dates without posting
again (`InvoiceWorkflow.js:19–38,339–355`, `MoneyGuards.spec.js:143–147,244–257`). Recover direction from
the original invoice for a credit, original payment for a refund, and actual books for overrides. Use source
history to distinguish receipt from first issue. Never infer approval or generate postings during import.

**A payment applied to another seller's invoice (R26).** `apply#InvoicePayment` refuses it today
(`PaymentServices.xml:928`, and `:1027` in the bulk form), and `post#PaymentApplication` posts only the payment's two
parties (`PaymentAutoPostServices.xml:563-598`). Allow it only between orders of one group ([Order
§6](Order.md#6-fields)), under a permission at both sellers or by the system at shipment. A customer pays $30 to A,
and $20 is applied to B's invoice:

| Book | At the receipt | At the application |
|---|---|---|
| A, which received it | Debit cash 30, credit unapplied payments 30 | Debit unapplied payments 20, credit due to B 20 |
| B, whose invoice it settles | | Debit due from A 20, credit accounts receivable 20 |

B has a `PaymentOrganization` for its side and no `PaymentLeg`, since no money reached its account: its bank
reconciliation never sees the payment. One transaction posts both books, and undoing the application reverses both or
neither. A later transfer from A to B clears the due-to and due-from as a payment of its own. An internal customer has
its own book as for any payment. This needs two account types and a default of each per organization: the account types
have none for amounts due between organizations. Each book posts in its own base currency at the application's rate. A
refund goes out of A's leg, after the application to B is undone.

**Recovery.** `ledger/PaymentAutoPostServices.xml:490–507,587–604,773–788` can create two postings but
skips at any existing posting and rejects two on reversal. Check the expected set by application, book and
purpose. Complete or reverse each once in a transaction. Preserve direct AR/AP posting paths (538–558, 790
onward). `ReconciliationServices.xml:452–499` can clear other bank matches by payment id or take the first
live posting. Match by leg and account. Closing A's statement must still allow B to correct its own match.

Import a posted $100 invoice with $40 applied. Each book has $60 outstanding at its own rate. Retry an
interrupted import, verify unchanged ledger totals, then undo the application once and verify $100 on both
sides. Include an already reversed application and keep its original amount.

#### Invoice delivery

A finalized invoice becomes `InvoiceSent` once at least one valid destination is **durably queued**. Zero
qualifying recipients leaves it finalized. Sending a paid copy preserves paid status. Keep partial failures and
later outcomes visible separately (`AccountingDelivery.spec.js:83–113,206–222`). Preserve existing status on
import without dispatching old mail.

1. Claim the scoped operation key atomically. Check the reviewed revision and destination list. Preserve the
   exact PDF and attachment versions (M1). `InvoiceServices.xml:4323–4372` can reuse a content id by HTML
   fingerprint while rendering fresh PDF bytes. Send verified stored bytes or retain a new rendition. Keep the
   raw byte digest separate from the HTML fingerprint and base64 hash in `InvoiceAttachments.js:83`.
2. Commit the business status, issue references, replay result and one request per valid destination together. Account
   for invalid addresses separately. Replace the separate sends before receipt in `InvoiceServices.xml:4405–4436`.
   Align the other send path (3197–3219) and `InvoiceWorkflow.js:290–295`. A mail link or `ES_READY` alone does not
   establish a queue entry. A rollback leaves no dispatchable work. The store's email on finalizing is the third path:
   `InvoiceFinalizedSendEmail` runs at `tx-commit` (`service/AccountingInvoice.secas.xml:139`), so a server that stops
   between the commit and the rule leaves a finalized invoice and nothing that says an email is due. Queue it inside
   the finalizing transaction and dispatch after the commit.
3. Dispatch after commit, recording an attempt id before transport. Replay finds the same deliveries. Preserve
   original submission results and show current outcomes separately. Retry confirmed temporary refusals.
   Resolve uncertain outcomes automatically with conclusive provider evidence or guaranteed idempotency.
   Otherwise hold that destination for authorized manual review. Never repeat a confirmed acceptance.
   Test a crash after acceptance for A, temporary refusal for B, replay after cleanup and a deliberate resend.
   Keep issue evidence beyond the lifetime of an operation receipt. See [Party](Party.md) for destination keys.

Built (December 15): `send#Invoice` claims its scoped operation key (`EntityLib.operation`) before it issues anything, then
commits the issued PDF and supporting copies, the message as issued (subject, sender and body with its pay link, kept with
its digest under `dbresource://mantle/content/invoice-delivery/`), one `MessageDelivery` per valid address (source
`MdsrcInvoice`, `inTransaction`, the record the invoice) and the receipt's result (with each address's `deliveryId`)
together; a finalized invoice with one queued address is `InvoiceSent`, none leaves it finalized. The attempts run after the
commit (`attempt#InvoiceDeliveries`); each sends the stored bytes, verified against their digests (`build#InvoiceMessage`),
never a new rendering. The ledger (Party, delivery) writes the attempt's key before the hand-off, backs off a temporary
refusal, settles a worker that stopped by the stored message of the key and keeps an unknown outcome for review; the job
(`run#Deliveries`) sends what a missed wakeup left. `find#InvoiceDeliveries` gives each address's current outcome, shown on
BOSS's invoice Overview (Delivery outcomes) and Marble's invoice (Deliveries); a sent message is filed in
`InvoiceEmailMessage` by an entity rule on the attempt (`InvoiceDelivery.eecas.xml`). The store's notice is queued in the
finalizing transaction (`InvoiceFinalizedSendEmail` at `post-service`, `MdsrcInvoiceStoreEmail`, one delivery per invoice,
type and address), not for the finalize of `send#Invoice` (its reason, `ISSUE_REASON`, a parameter of that finalize), and
one that cannot be queued is logged and never rolls back the finalize. A replay answers the recorded result. A reader of
the invoice sees why a delivery is not sent in words of its state; the provider's text only with `MESSAGE_DELIVERY_REVIEW`. Not built: the import's dispatch of old mail (none is dispatched: the import writes no
delivery).

### 6.2 Lists of ids in text (D2)

| Field | Written | Read | Replace with |
|---|---|---|---|
| `CollectionActivity.invoiceIds` (`text-long`) | `service/mantle/account/Collections.js:124` | shown whole on the customer's collection page (`Collections.js:258`) | `CollectionActivityInvoice [workEffortId, invoiceId]` |
| `CollectionPromise.invoiceIds` | `Collections.js:159` | shown whole | `CollectionPromiseInvoice [collectionPromiseId, invoiceId]` |
| `DunningNotice.invoiceIds` | `Collections.js:485`, `:539`, `:736` | split and looked up again when the notice is sent (`Collections.js:693-697`) | `DunningNoticeInvoice [dunningRunId, noticeSeqId, invoiceId]` |
| `AccountingCloseRun.closingAcctgTransIds` | `service/mantle/ledger/PeriodClose.js:764` | by nothing: the only other use is the service's own answer (`PeriodClose.js:770`) | Dropped (R36), and the service's answer keeps the ids. The transactions are found by their type (`AttPeriodClosing`), organization and the period's dates. |
| `Invoice.draftChangedByUserIds`, `PaymentRun.changedByUserIds` | `InvoiceWorkflow.js:222-231`, `PaymentRuns.js:158-163` | the self-approval rule (3.5) | contributor rows of the approval model |

Nothing today asks "which notices, promises or activities name this invoice"; the join entities make it possible.

Built (December 15): the three join entities, each with an index on `invoiceId` and the invoice `one-nofk` (an invoice
made and found empty is deleted, `InvoiceServices.xml`); `Collections.js` writes them where it wrote the text, the
customer's page, a run's notices and the send read them, and a notice names the invoices it is prepared, then sent,
for (`prepareNotice`, in place of the text the send rewrote). The answers keep an `invoiceIds` text for the screens.
`closingAcctgTransIds` is dropped. There is no Java source for any of the four (port entities).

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

Decided (#21): a dictionary type for a rate, `number-rate`, `NUMERIC(28,12)` (twelve places is what the code already
rounds to, and 28 digits is what the Rust decimal holds; the dictionary is
`runtime/components/base/framework/conf/MoquiDefaultConf.xml:2159-2164`), for `exchangeRate` on `Invoice`, `Payment`,
`AcctgTrans` and `Asset` and for `CurrencyRateProposal.conversionFactor`. `UomConversion.conversionFactor` is legacy
and the framework's: retyping it to the same type is the consistent end (a decimal from a double converts without loss
of the digits the code keeps); for the framework read. `AcctgTrans` has no `exchangeRateToUomId` (its `amountUomId` is
the base): right as it is.

Built (December 15): the six fields are `number-rate`, `UomConversion.conversionFactor` through Mantle's extension of the
framework entity. `Currencies.js` keeps a rate as a decimal of 12 places end to end (`rateOf`, rounded half up; a kept
rate is compared with `eq`), `store#Rate` rounds the factor it is given the same way and refuses one that rounds to
zero, and the readers that took a factor through `Number` take it as a decimal (`CatalogChecks.js`). Java has no rate on
its invoices, payments, transactions or assets, and no proposals; `--set java-rates` copies `uom_conversion` with each
double's shortest decimal rounded to 12 places (`invalid-rate` when it is lost there).

### 6.7 Gateway entities

- `PaymentGatewayAuthorizeNet` and `PaymentGatewayPayTrace` are extensions of `PaymentGatewayConfig` by its key,
  holding only non-secret options; credentials moved to the config's `SystemMessageRemote`
  (`MethodEntities.xml:665-727`). Right as they are. Their rows of the migration map are in 7.
- `PaymentGatewayAccessToken [accessTokenKey]`: a hash of the connection as the key, the token encrypted, `expiresAt`
  an integer of milliseconds compared in script (`service/mantle/ext/account/gateway/PayTrace.js:190-199`, `:244`).
  Under Q9: `expireDate`, a date-time. It is a cache row; `PayTrace.js` is its only user.

- Built (December 16, 4E): `AcctgTransTemplateEntry.debitCreditFlag`, the port's, is `debitCredit` (D or C, Q9); the
  journal services take and answer it as `debitCreditFlag`, the journal line's name, so the template screen and its
  messages are unchanged. `AcctgTransEntry.debitCreditFlag`, `InvoiceItem.taxableFlag` and `Payment.presentFlag`,
  `swipedFlag` are Java's and keep their names, as does `CreditCard.expireDate` (Java's `MM/yyyy` text).
  `StatementImport.warningsJson` and `AccountingPeriodRun.sourceSelectionJson` are `text-very-long` (type only).

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `PaymentTypeGlAccount [paymentTypeEnumId, organizationPartyId, isPayable, isApplied]` | `[paymentTypeGlAccountId]` | Allocate a stable id per complete source key. Match seed overrides and retain the indexed business lookup. |
| `PaymentInstrumentGlAccount [paymentInstrumentEnumId, organizationPartyId, isPayable]` | `[paymentInstrumentGlAccountId]` | as above |
| `ItemTypeGlAccount [itemTypeEnumId, organizationPartyId, direction]` | `[itemTypeGlAccountId]` | as above |
| `InvoiceTypeTransType [invoiceTypeEnumId, organizationPartyId, isPayable]` | `[invoiceTypeTransTypeId]` | as above |
| `TaxAuthorityGlAccount [taxAuthorityId, organizationPartyId]` | `[taxAuthorityGlAccountId]` | as above |
| `VarianceReasonGlAccount [varianceReasonEnumId, organizationPartyId]` | `[varianceReasonGlAccountId]` | as above |
| `GlAccountTypePartyDefault` | Retired (B2) | Account for excluded rows. |
| `TaxAuthorityParty [partyId, taxAuthorityId, fromDate]` | `[taxAuthorityPartyId]` | one row for each Java row, `fromDate` a field; id made by the ETL |
| `GlAccountCategoryMember` (account, category, start) | `glAccountCategoryMemberId` | Map all periods and retain the original dates. |
| `BillingAccountParty`, `FinancialAccountParty`, `GlAccountParty` | Retired per R2 | Report exclusions rather than fabricating current rows. |
| `InvoiceContent`, `PaymentContent`, `PaymentMethodContent` | `RecordContent` and retained evidence | Map ids and receipt references. Distinguish original hashes, first observation on import and missing files. |
| `BudgetReview [budgetReviewId]` | `Approval`, historical step and decision | Retain result, date and party. Preserve unknown revision and actor as unknown. Do not grant current authority from an ambiguous match. |
| `AuthorizeDotNet.PaymentGatewayAuthorizeNet [paymentGatewayConfigId]` | `mantle.account.method.PaymentGatewayAuthorizeNet`, same key | `duplicateWindow` copied; `login`, `tranKey`, `transactionUrl` to the config's `SystemMessageRemote` (`username`, `password`, `sendUrl`), encrypted again under the instance's key; `certificateAlias`, `apiVersion`, `cpVersion`, `cpMarketType`, `cpDeviceType` dropped; `publicClientKey`, `validationMode`, `lookupGraceSeconds` empty |
| `PayTrace.PaymentGatewayPayTrace [paymentGatewayConfigId]` | `mantle.account.method.PaymentGatewayPayTrace`, same key | `integratorId` copied (encrypted in Java, plain here); `username`, `password`, `hostName` to the remote; `apiVersion` dropped; `merchantId`, which the v3 API needs on every request, has no Java source: entered by an operator |
| `Invoice`, `Payment` | Same ids plus `InvoiceOrganization` or `PaymentOrganization` by direction | Resolve direction, status and approvals from history and books, the header and organization status by the table in §6.1. Flag conflicting override and owner evidence. No reissue. |
| `PaymentApplication`, bank and ledger links | Application once, separate `PaymentLeg` rows and postings | Preserve references and reversals. Reconcile totals per book and across shared events as in §6.1. |
| `Budget [budgetId]`, `TaxStatement [taxStatementId]` | + `organizationPartyId` | `TimePeriod.partyId` |
| `PartyAcctgPreference [organizationPartyId]` | the same | its Java fields copied; the new switches take their defaults, in the new policy rows if 3.4 is taken |
| Retirements in §5 | Source exclusions under R2 | Report counts. Resolve references to excluded wallet or PayPal details before enabling payment methods. |

The exchange rate set, the approval columns and the operation fields are new: no Java source.

## 8. Size of the work

Re-estimate organization records, application reversals, bank legs and durable destination writes.
The original file counts below measure references and include paths already fixed where noted.

File counts, as at the top (service and script, screen, data, test).

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| Six configuration keys | 6 (+ the duplicate check for `AssetTypeGlAccount`) | 5 writers (`AccountingSetup.js` twice, `LedgerServices.xml`, `PayrollOrigin.js`, mr-boss `Demo.js`), 3 finds by key, 1 new ranking helper used at 5 lookups | 4 Marble screens pass the id | 2 files, about 230 rows to give ids | 3, 3, 1, 1, 1, 1 files naming them |
| `TaxAuthorityParty` to a sequenced id | 1 | 9 | 0 | 2 | 6 |
| `GlAccountCategoryMember` period id | 1 | 1 | 0 | 0 | 0 |
| Three unused dated associations | 3 | 0 (the contact delete check is by field) | 0 | 0 | 0 |
| Content into `RecordContent` | 5 | 29 (10, 8, 5, 4, 2), with one entity rule and one service rule | 4 | 0 | 20 |
| Approvals into the one model | `Invoice` (9 columns), `PaymentRun` (7), `BudgetReview`, `CreditHoldDecision` | `InvoiceWorkflow.js`, `InvoiceServices.xml`, `SetupServices.xml`, `PaymentRuns.js`, `PaymentRunServices.xml`, `Budgets.js`, `Credit.js`, and the Boss services that show them (not counted) | not counted | 0 | `PaymentRun` 8, `CreditHoldDecision` 3, `BudgetReview` 1; invoice approval tests not counted |
| `AccountingPolicy` and the moved switches | `PartyAcctgPreference` (23 fields out), 1 new | 66 files name the entity; those reading a moved switch not counted | 12 | 8 | 74 |
| Organization scope and dispatch | Re-estimate sides, legs and destinations | Include posting, reversal, matching, sends and list queries | Both books and mail outcomes | Both filters | §6.1 cases |
| Id lists to joins | 4 new joins | `Collections.js`, `PeriodClose.js` | 0 | 0 | not counted |
| Rate type | 5 fields on 5 entities | `Currencies.js` (`rateText`, `positiveRate` and their callers) | 0 | 0 | not counted |
| Key names (2.4) | 13 | each entity's 2 to 5 service files | 1 to 2 | 0 | 1 to 5 each |
| Commented out | 20 under R2 | 1 (the contact delete check loses the names) | 0 | 0 | 1 (the access walk's list) |

## 9. Corrections to the first pass

1. **The configuration lookups do not use the keys.** K2 reads as though account determination finds rows by key; it
   finds lists by field and takes the first (2.3). The key change is cheap in the posting code and costs the writers
   and the seed data; and the sequenced precedent, `AssetTypeGlAccount`, has no duplicate check and no ids in its seed
   rows.
2. **B2 completed.** The posting default with no reader is retired. Report any Java `GlAccountTypePartyDefault` rows excluded from the import.
3. **B1 completed.** The product account lookups ignored a key column, `glAccountTypeEnumId`, and took an arbitrary
   row of two account types. They now match the item type's account type (2.3).
4. **`TaxAuthorityParty` is not a dated association** (2.1), and `GlAccountCategoryMember`'s key is unchanged from
   Java (the extension at `AccountAndConfigAndTransactionExtensions.xml:24-27` only repeats `fromDate` as a key field).
5. **The unused list is short by seventeen in this domain**: ten named only in entity definition files, seven named
   only in the contact delete check or a test's list (5).
6. **S3.** Preserve the budget edit checks already added when moving to contributor rows.
7. **D1.** Finance direction and the legacy override are inputs to the organization mapping in §6.1.
8. **The approval columns are not `approvedRevision`**: `Invoice.approvedSourceVersion` is a `text-long` fingerprint,
   `PaymentRun.approvedVersion` a `text-medium` one, and an intercompany bill's second approval records no version.
9. **`PostingOperation` is not a posting entity** but Mantle's operation record, also read as data; and
   `PaymentReview` is a receipt as well as a preview (3.6).
10. **The exchange rate text is not exact at its source**: every rate comes from a `number-float` (6.6).
11. **`AccountingCloseRun.closingAcctgTransIds` has no reader** (6.2).
12. **`PartyAcctgPreference`'s growth is mostly not accounting's**: 10 of its 23 new fields are order, return,
    warehouse and document settings (3.4).

Not checked in this read: the Marble and Boss screens field by field (only which files name an entity); `EtlRun` and
`OperationResult` in the framework; whether any `PartyAcctgPreference`
switch is needed as of a past date; the data loader's handling of a seed row with no id; `SupplierBillSubmission`,
`PortalPaymentAttempt` and `PaymentLifecycleEvent` beyond their definitions; the view entities of
`entity/account/*Views.xml` and `entity/other/BudgetAndTaxViews.xml` (those of the ledger configuration were read:
2.3).
