# Data model review

**Review of 2026-12-13.** [Step 1](data-model-review/baseline/README.md) captured the original models,
physical catalogs and SQL workloads, including partial loads on MySQL and MariaDB. Step 2 added the
[model checks](data-model-review/lint/README.md), shared framework mechanisms and
[offline importer](../docs/tools/Database.md#offline-snapshot-import). [Step 3](data-model-review/import/verification.md)
converted the two grant keys and compared a resumed import with a clean run on a disposable Java PostgreSQL
snapshot. The proof covers five tables. Continue with identity in [Step 4](#9-next-steps) before expanding the
conversion. The [domain files](data-model-review/) give the mappings and checks.

The original inventory and batch reports record the December 12 read. This review checked selected paths against
mr-moqui `067e5b027` and mr-mantle `ea1cac33`, including the regression specifications. A second check the same day
read the revised designs against mr-moqui `1e8dfc851` and corrected them here and in the domain files. Neither ran a
migration or measured performance. Sections 2–9 and the revised decision rows give the current direction. Suggested
entity layouts and checks in the detail files are implementation proposals.

| Decision revised | Consequence |
|---|---|
| [K1](#k1-a-date-in-the-key-115-entities-79-legacy-36-new), R10, R18 | Keep each effective period under its own id unless one current state suffices. |
| F1–F11, R23 | Complete and verify the framework first. Then map the Java snapshot and prove a restartable import. |
| D1, R1, shared transactions | Share invoices and payments with separate organization records. |
| D1, R1, R29 | Split mixed orders by internal seller. One order is the lead and carries the shared payment. |
| M5, R14 | Recheck applicable requirements before acting and keep decisions that still qualify. |
| M1, #53 | Share immutable versions. Each relying action controls access and retention independently. |
| M6, M7 | Set `InvoiceSent` when at least one valid destination is durably queued. Track later outcomes independently. |
| R26 | A payment shared by two sellers' orders stays one payment. Applying it to the other seller's invoice posts due-to and due-from. |
| R27 | `Invoice.statusId` keeps the shared lifecycle. Each organization's own state is on its `InvoiceOrganization`. |
| R28 | MR Moqui databases made before 0.1.0 are disposable. |

How it was made: a first pass read every entity's name, key, field list and description (the counts in sections 1
and 6 were measured that day on the definitions of the framework, agent-code, dev-aide, mr-mantle and mr-boss, and on
Moqui Java's in `../moqui`) and made proposals; the user decided on them; eleven domain reads then checked each
proposal against the services, scripts, screens and data, and the user decided what they raised. Sections 3 to 7
were rewritten on 2026-12-12 to carry the decisions and what the reads found; section 10 keeps the record of how the
first pass changed.

The pre-release opportunity is to settle identities, constraints and ownership while the model can still change.
A clean target avoids inheriting Java keys. It still costs a full data copy, conversion of references and extensions,
and changes to clients, seed data and reports. After 0.1.0 an upgraded member must coexist with older writers.
There are no production systems on MR Moqui yet. A development, test or demo database made before 0.1.0 is cleaned and
loaded again after a step that changes a key (R28), since the startup table check cannot change one.
Natural multi-column keys stay where their pattern is stable.

## Status of Steps 4 to 6 (December 14)

Steps 4 to 6 were implemented in part and reviewed, and the review's defects were fixed (the commits of December 14).

- **Step 4, identity.** Every K1 entity has a period ID; the 13 unwritten tables are retired and the R16 splits are
  made. The framework's grant periods reach login, comms, voice, presenter and screen redirects. A party merge keeps
  the duplicates' shared past and folds a period both still hold (PeriodGuard.mergePeriods). 24 Java import sets map
  the converted tables ([The Java import sets](../docs/tools/Database.md#the-java-import-sets)).
- **Step 5, ownership.** Invoices and payments have a book per organization, seller orders a lead, and a shared payment
  settles across books with due-to and due-from. A seller's book of another's shared payment is listed through the
  book (`filter-through`), cancelling one seller's invoice keeps the shared payment, and the rest of an authorization
  is released when every seller order closes.
- **Step 6, evidence and notes.** M3 and M1 are built with the receipt, the issued invoice PDF and the issued quote PDF;
  imported files are shown with their evidence status. M2 notes are communication events with an audience.
- **Framework support the steps needed.** A view member filtered through another member (`filter-through`), an alias
  compared but not selected by default (`default-select="false"`, for a filter's alias on a summary view), a write
  that entity rules match run in a transaction when none is in place (so a guard's lock holds), and the observed
  bytes of an imported protected file (`readObservedContent`).
- **The regression suites** were run whole after the fixes and their failures from Steps 4 to 6 corrected: specs whose
  fixtures broke the new rules (a mixed-seller order, an issued unit with no owner, a raw receipt, a header in a book's
  status) and code the rules left behind (summary views a filter closed or split, an order change with no organization).

Done after that review (the rest of December 14), each batch reviewed again before it landed:

- **Identity.** One overlap guard (`PeriodGuard.guard`) and one test of a period in effect (`EntityLib.active`). The
  party merge moves the eleven party-keyed entities it left behind, refuses a real conflict in its preview, and passes
  on no staff authority unchecked. Contacts, classifications, work and request parties have REST paths by period id.
  Posting reads categories, parents and accounts as of the transaction's date. A membership that starts or ends takes
  effect in a context that stays open.
- **Ownership.** A shared payment's writes are authorized by a scoped token. Invoice Reconciliation counts an
  application in its seller's book. Paying a received bill follows R39 on every path: money about to move may be refused,
  money already taken is always recorded. Both cash postings of a payment between two organizations come before its
  applications. The summary views have the aliases the organization filters need, and a project client reads no order
  header or line.
- **Import.** One registry of the sets with their shared helpers, overlap checks against installed rows, and the order
  set's payees and rounding as Java has them. A load reports the data files it could not load, and `moqui test` then fails.
  Sets for prices, for the files Java kept in its database and for the audit history (run last, with the records' new
  keys; history of a record that is gone keeps its old key apart). A file's owner comes from the frozen source. The source's
  time zones must be named (any zone since December 16: a converting reader).
- **Money and shipping.** A `PaymentLeg` per captured movement, so captures reconcile one by one; a capture answered late
  is recorded at its own amount; a discounted group's one capture takes the net total. One net payment settles what two
  organizations owe each other, with its reversal and a report (R41). `ShipmentPackageLabel` keeps every label issued. The
  children of orders, invoices and payments have organization filters, a hold its own book.
- **Policies outside accounting (M4).** One form, with `createdByUserId` and a reason on the row that starts; a save keeps
  a setting it is not given. A facility belongs to one plan schedule: the one that names it, else its nearest parent's,
  else the one for the rest. `EventRegistrationOffer`, and `ProjectProfile` for a project's lists and record ids.

The final run of December 14 (`./moq test-framework`, `./moq test-apps`) found seven failures, all corrected and run
again. Budgets: mr-mantle's regression time was 862.8 s (budget raised from 745) and mr-boss's 445.8 s (from 415), with
the user's agreement. What that review left for the next work was done on December 15 and 16 (below).

## Status of Steps 6 to 9 (December 16)

The remaining items through Step 9 were built in batches, each reviewed by an independent reader and its findings fixed
before it was committed, the domain files' "Built" notes saying what each built and where it differs from the text.

- **Framework (batches 1A, 2C, 4A).** `InstancePreference` holds the agent-code and Dev AIDE settings (#23), policies
  fail closed; `EmailMessageRemote`, `ReportSchedule`, `ReportDefinition` (#14), path-hash ids for favorites and tags
  (K4), one `CallNoticeConsent` (#19), `AgentToolPolicy` ids, `ChatEventRecord` and a hashed direct key (#17), email rule
  rows (#33), `LlmQuotaLock` as a `NamedLock` scope; agent-code's unbuilt entities in the design (M11). D4 running state
  on companions keyed by their owner and the other K5 extensions; one retried-row field set (M7, #34); token and share
  names (M8); `disabled` in place of `enabled` with every reader inverted, `*Date`, `*Hash`, `isX` (§6); JSON as
  `text-very-long` with its suffix (D3). K3: every shared framework key named for its entity, public names kept.
- **Accounting and policies (1B).** `AccountingPolicy` and `DocumentPolicy` with R42's moved switches, the one dated form
  on the accounting policies, K2's ledger configuration ids and ranking, `NUMERIC(28,12)` rates (D5), invoice id lists as
  joins (D2), `verifyCode` out of the audit log.
- **Approvals (1C, 2A, 3A).** `mantle.approval` and its engine (People §3.5), with People's thirteen kinds, purchase,
  sales, budget, invoice and payable (each book's own, R27), payment run, credit hold, standard cost, order change, return
  exception, production (R40), work, method release, allocation, marketing and warranty exception forms; R39 on every
  payment path; S3 and #39 closed by contributors.
- **Delivery (2B).** One `MessageDelivery` ledger: claim, fenced hand-off and outcome; invoice delivery committed with its
  issue and queued per destination (`InvoiceSent` on the first); forum mail, invitations and consent by site (R11, #26,
  #41, #47).
- **Mantle model (3B, 3C, 4B, 4D).** Identifiers by id (#1), the K5 extensions (`OrderRecurrence`, `InventoryCount`,
  `EmploymentChangePay`, `MarketingCampaignSummary`), the EDI sequence id, the campaign organization as its field (#48);
  forum, public and Smithy classes as statuses, enumerations or codes (#31, #32), `*Date` and `payDay` names, the case
  workflow as a `StatusFlow` (M9, F9); Unwritten-Legacy groups A, B, C and E retired (R2, R25), product dimensions as unit
  dimensions (#43); every Mantle key named for its entity (K3).
- **Step 6 (4C).** Evidence retention by kind and organization with release by `EVIDENCE_ADMIN` (R38), verification of
  imported evidence (R43), the host's check at a protected read, tagging through the record type's edit service, one
  review vocabulary and a before-and-after audience spec, and the smaller list (the bill's matches follow it, planning
  reads its own methods and skips closed facilities, ends keep the starting reason, the case lock order, a second capture
  answering `BILL_BUSY`).
- **Import and Step 9 (5A, 5B, 5D).** Sets for gateway captures, shipments and labels, postings outside settlements,
  gateways, preferences, BOMs, dimensions, login history, agent skills and the 288 tables that kept their shape; a reader
  for any time zone. `./moq import-rehearsal` with the §9 evidence as acceptance tests, `./moq compat-check` (F2) in
  release-test, the release audit and CI, `./moq old-writers`, and the migration guide's cutover. The whole rehearsal
  passed on a real Java database ([verification](data-model-review/import/verification.md#the-whole-rehearsal-on-a-real-java-database-december-16)).

Left, with the reason:

- **The 0.1.0 compatibility snapshot** is frozen at the release (`./moq compat-check --freeze`, the pre-production skill);
  until then compat-check reports no snapshot.
- **Keys not renamed because nothing shares them:** the moqui.llm and maps keys the files list as "free to fix", the
  content keys "free to fix now", and Framework-Core's instance, session, edge queue, app password, SSH key and vault keys
  (their collisions went with the renames). People's `rowSeqId` and the forum and marketing token and watermark keys the
  domain files leave undecided.
- **Framework proposals not built:** the `*Use` companions of app passwords, device credentials, ingest keys and the
  vault, WebPushSubscription's counters, the last-result companions of scrape targets, synthetic checks and edge clients.
- **Import:** a shipment label's image as `RecordContent` evidence; an order item's reference to a financial account
  transaction is not deferred (the real data has none); volume past 200,000 rows on real data was not rehearsed (the demo
  source has 37,376 rows).
- **Known limits:** a case moved to a queue whose rules pick the agent locks the parties first, but a concurrent turn of
  the round-robin can still pick an agent locked after the case; a caller that captures two bills in one transaction must
  read `BILL_BUSY` (only the group payment does, and it checks the status after).
- **M6's trim of `PostingOperation`** to posting's own facts waits for a receipt that a guest, bearer or job posting can
  hold (`OperationReceipt.userId` is not-null): the cart, checkout and capability postings and the project cost lines
  still keep their facts there.

The final run (December 16, after every batch): `cargo lint`, `cargo lint-min`, the entity lint (0 errors, 37 known:
Java's legacy names and F3's deprecated references) and the screen lint pass; every workspace test passes (the cluster
notify test's raw SQL and Auto-approve's table of `moq` tasks were brought up to the renames); `./moq test-framework`:
1,418 framework specs, 191 client specs and the proofs pass; `./moq test-apps`: 5,854 features and the client specs and
proofs pass, with one spec setup (mr-pass MarketingPages) failing in the full run: the party merge spec's `PMP_ORG` was the
Marketing fixture's organization, so the fixture skipped its site; the merge spec's ids are now `PMRG_`. Regression time
against the budgets: mr-mantle 891.8 s of 863, mr-boss 452.1 s of 446, mr-pass 26.9 s of 24, framework 40.6 s of 34,
basic-comms 11.9 s of 11, tools 12.4 s of 9, webroot 77.4 s of 73, framework client 7.4 s of 6, mr-boss client 105.3 s
of 105; each within 1.5 times its budget, and each raised with the user's agreement to the higher of the day's
two runs, rounded up.

## 1. Where the model is

The figures below are the original inventory. Repeat it on the effective definitions before changing them.

| | Moqui Java | MR Moqui | |
|---|---|---|---|
| Entities | 575 | 1,526 | 544 in both, 982 new, 31 only in Java |
| Fields | 4,366 | 16,650 | 4,774 on the shared entities (706 added to 132 of them), 11,876 on new ones |
| View entities | 331 | 424 | |
| Fields per entity | 7.6 | 10.9 | shared 8.8, new 12.1 |

By component: framework 603 entities, mr-mantle 877, agent-code 56, dev-aide 8, mr-boss 6. The large new areas: in the
framework `moqui.chat` 61, `moqui.call` 59, `moqui.agent` 50 (plus agent-code 55), `moqui.resource` 48 (git hosting,
CI, drives), `moqui.security.vault` 19, `moqui.maps` 27, `moqui.server` 31, mail 17; in Mantle `mantle.humanres`
113 (78 new), `mantle.forum` 50, `mantle.request.support` 26, `mantle.work.production` 19, `mantle.smithy` 18,
`mantle.public` 18, marketing 49 (32 new).

**What the port changed in the legacy model** is small, which is why the migration is close to one-to-one today:

- Two primary keys: `EmplPositionClassSkill` and `ProductStoreProduct` gained `fromDate`.
- Fields removed from eight shared entities (`ProductStore.yotPoConfigId`, `UserLoginHistory.passwordUsed`, the
  example's `Example`, and the instance entities `AppInstance`, `AppInstanceHostConfig`, `DatabaseHost`,
  `InstanceHost`, `InstanceImage`); one type widened (`DataDocumentField.fieldPath`).
- 31 Java entities gone: `moqui.a2a.*` (9) and `moqui.llm.*` (6), replaced by `moqui.agent.*`; seven instance image
  entities, replaced by `InstanceKind*`; `ArtifactHit`, `ArtifactHitBin`; four example entities; `YotPoConfiguration`;
  and the two gateway option entities, which moved package (`AuthorizeDotNet.PaymentGatewayAuthorizeNet` and
  `PayTrace.PaymentGatewayPayTrace` are now in `mantle.account.method`).
- The largest additions to shared entities: `WorkEffort` +53 (now 100 fields), `AppInstance` +42, `EmailMessage` +27,
  `PhysicalInventoryCount` +26, `PartyAcctgPreference` +23 (now 45), `PhysicalInventory` +23, `Invoice` +22,
  `OrderHeader` +15.

**The shape of the growth.** The legacy model is a small number of general entities told apart by a type enumeration
(`WorkEffort`, `Request`, `CommunicationEvent`, `Asset`, `Party`), joined by natural-key associations. Most of the 982
new entities are one entity per feature noun: 33 `*Policy`, 19 `*Event`, 18 `*Run`, 12 `*Lock`, 11 `*Delivery`, 10
`*Decision`, 9 `*Token`, 9 `*Share`. Each is reasonable alone; together the same shape was built several times with
different names, types and keys. That is where most of this review's proposals are.

**What a server can change at startup.** The table check (`crates/moqui-entity/src/entity/meta.rs`) is additive only:
it creates a missing table and adds missing columns, indexes and foreign keys. It never drops or renames a column,
changes a type or changes a key; `plan_ddl` writes that SQL for a developer to run by hand on a dev database. A rolling
upgrade is drain, stop, upgrade, start, one member at a time ([Run-Deploy](../docs/Run-Deploy.md)), so for a while old
and new members write the same tables.

## 2. The rule to hold after 0.1.0

A change is safe when a member on the prior version keeps working beside it. That gives a short list, proposed as the
rule the model is checked against from the first release on ([F2](#7-framework-support)):

| Safe | Not safe |
|---|---|
| A new entity, with no foreign key to a table whose rows older members delete | Removing or renaming an entity or a field |
| A new nullable field | Any change to a primary key: a field added, removed or retyped |
| A new non-unique index on a small table (see below) | A field's type or length changed |
| A new relationship without a foreign key | A new `not-null` field, or `not-null` added to a field |
| A new enumeration or status value, where older code tolerates one it does not know | A new unique index or foreign key on a table older members write (the index build fails on rows they write, or their writes fail) |
| | Moving a meaning from one field to another (older members keep writing the old one) |

Two of the safe changes have a cost while members on two versions run:

- **An index on a large table.** The table check runs a plain `CREATE INDEX` (`create_index`,
  `crates/moqui-db/src/sql/statement.rs:912`), which on Postgres blocks every member's writes to the table until it is
  built. For a large table the release notes give the index as SQL to run beforehand with `CONCURRENTLY`. The check then
  finds it by name and skips it.
- **A new entity that refers to an existing one.** Its foreign key makes an older member's delete of the parent fail
  where a child row exists, since the older services do not know the child. Use `one-nofk`, or show that nothing
  deletes the parent.

Before release, settle keys, names, types, storage ownership, uniqueness, required values and foreign keys.
For a new status or a moved fact, also show what an old reader sees and an old writer supplies. A structural
comparison alone cannot establish behavioral compatibility. See F2 and the release rehearsal in §9.
References such as Q1, R8 and #15 point to §§8, 10 and 12 respectively.

## 3. Keys

Key arity when the review began: 935 entities with one key field, 400 with two, 142 with three, 46 with four, 3 with
five. The single and the two- and three-part keys are mostly sound. The problems were in what the parts are. Each item
below is what is decided, with the decision's number.

### K1. A date in the key (115 entities: 79 legacy, 36 new)

**Give every effective-dated association a sequenced id per period** (Q1, R10, R18). Keep `fromDate` and
`thruDate` as ordinary audited fields. Correcting a date preserves the id. A return after a gap creates another
row. A future row can coexist with the current one. Treat periods as [start, end), with an open end when omitted,
and document exceptions to those bounds. Date finds already read them so. The framework's grant checks do not all agree
([Framework-Core](data-model-review/Framework-Core.md#dated-associations-q1)).

Keep the natural key only where writers maintain one current state, a successor never has to coexist with it, and
no as-of calculation, reference or count needs the earlier row. Verify that against the source data too. When
in doubt keep the periods. A log of changes cannot answer a query for the grant scheduled to start next month.

- **A dated settings row and an event keyed by its time get a sequenced id.**
- **A period that is the row's identity stays in the key** (`InvoiceScheduleOccurrence [invoiceScheduleId,
  occurrenceDate]`, `MapProviderDayCount`, and `LocationTrailPoint`, whose write is an upsert on the time).

Of the 32 originally proposed natural keys, 30 take sequenced period ids. `PartyGeoPoint` is verified against the
writers and the snapshot, and a failed check means a period id. `ProductPriceListParty` is new, so there is no snapshot
to check: the list version is the period, and the row loses its own dates. The 15 original period associations keep
their ids in the design.

| | Entities |
|---|---|
| Period id, party and order | `PartyContactMech`, `PartyClassificationAppl`, `ContactBookParty`, `FacilityContactMech`, `FacilityParty`, `FacilityFeature`, `FacilityGroupMember`, `SalesLeadSourceBinding`, `ReturnParty` |
| Period id, product and work | `ProductParty`, `ProductCategoryFeatGrpAppl`, `ProductFeatureGroupAppl`, `ProductStoreFacility`, `ProductStoreParty`, `ProductStoreGroupMember`, `ProductStoreGroupParty`, `WorkEffortProduct` (type is part of the business match), `WorkEffortAssetAssign`, `WorkEffortContactMech`, `WorkEffortGitRepository` |
| Period id, other | `RequestParty`, `RequirementParty`, `RequestTag` (or its shared replacement), `ContactListParty`, `GlAccountCategoryMember`, `UserGroupMember`, `UserGroupPermission`, `EmailAccountUser`, `PhoneNumberUser`, `AgentPresenterDirector` |
| Natural keys | `PartyGeoPoint` (a fresh point per link; conditional on the check above), `ProductPriceListParty` (no dates of its own: the list version's dates govern) |
| Period id, already identified | `WorkEffortParty` (a time entry reads the assignment at its own start), `WorkEffortAssoc` (sprints; its routing standards and recurrence instances leave it, R16), `ProductAssoc`, `ProductCategoryMember` (prices and tax read membership at an order's date), `ProductFeatureAppl`, `ProductCategoryRollup`, `ProductStoreProduct`, `ProductStoreCategory`, `ProductSubscriptionResource`, `AssetPartyAssignment`, `SalesOpportunityParty`, `EmplPositionParty`, `EmploymentBenefit`, `EmplPositionClassSkill`, `MarketingCampaignParty` |
| Sequenced id: a settings row | `PurchasePolicy`, `WarehousePolicy`, `SupplierScorecardPolicy`, `SupplierScorecardCriterion`, `ProductCatalogSetting`, `ProductPricingSetting`, `ProductVariantSetting`, `ProductStoreSetting`, `ProductStoreEmail`, `ProductionPolicy`, `ProductionReason`, `MaintenancePolicy`, `MaintenanceScheduleTerm`, `MaintenanceTeamDefaults`, `WorkEffortStepPolicy`, `TaxAuthorityParty`, `EmploymentSalary`, `PayGradeSalary`, `ContactListPolicy`, `MarketSegmentFilter`, `ScreenPathAlias` |
| Sequenced id: an event | `AssetMeter` (its key refuses two meters read at one time), `EmploymentPayHistory`, `EmploymentLeave`, `TrackingCodeVisit`, `UserLoginHistory`, `UserPasswordHistory`, `SystemMessageError`, `EntitySyncHistory`, `DeployedComponentHistory` |
| Another form | `WorkEffortProcessPolicy` becomes an extension keyed by `workEffortId` (it never gets a second row); `ContactListEmail` moves onto `ContactListPolicy`; the terminal entities are keyed by `userId` (fault S1) |
| Leaves the model | The six `*Note` entities (M2); `OrderDecision` and `OrderDecisionReason` (M5); and those commented out as unwritten (M10): `ProductWorkEffort`, `AssetStandardCost`, `PartyCarrierAccount`, `ProductCategoryParty`, `MarketInterest`, `TaxAuthorityAssoc`, `GlBudgetXref`, `GlAccountParty`, `BillingAccountParty`, `FinancialAccountParty`, `EmplPositionResponsibility`, `EmplClassResponsibility`, `SubscriptionDelivery` |

The [appendix](#date-in-the-key-by-class) also covers checks for dates outside the key, including
`MarketSegmentParty`, which takes a period id for as-of queries. The remaining entries in the original inventory are classified in each domain's §2.

For each change, carry the following through the entity definition, writers, consumers and migration map.

- Keep the old business lookup columns indexed for the actual query direction. Preserve uniqueness where required.
  For exclusive periods serialize the overlap check on a stable parent or scope, including when there is no period
  yet. Test two concurrent inserts, a correction, adjacent periods and a gap. Keep simultaneous roles where valid.
- **Rules and checks that read the old key.** A delete by id carries only the id, so an entity rule that reads an old
  key column from the written value sees it empty. For `UserGroupMember` and `UserGroupPermission` that skips the
  privileged and sealed grant checks. Every entity rule, security check and REST path on a converted entity reads the
  stored row. On a grant the user, group and permission are `create-only`: a grant is ended and another made, never
  pointed at someone else. On the other entities no service changes the business match of a period but the party merge.
- **Party merge** (`mantle/party/DuplicateServices.xml:950-955`, `:1085-1101`, `:1125-1140`). It copies a row, changes
  the party, creates the copy only where no row has its key, and in two of the three places deletes the original. With
  an id as the key the copy has the original's id, so nothing is created and the row is lost. For each converted
  entity update the row in place after checking overlap on the business match. Add a merge regression with the first
  conversion it covers.
- Update and end by id. A service given the old tuple must resolve one period or report ambiguity. Preserve implicit
  start dates and distinguish retrying a create from creating a successor. Give shipped periods stable ids so a
  reload and an override identify the same grant.
- Map the entire old key including dates to the new id. Migrate dependent references, including embedded keys,
  audit identities, URL parameters and source-period references such as `psrFromDate`. Keep earlier periods as
  data. For a proved single state account for every source row and flag unexpected history for review.
- Keep the audit writers and reports that depend on the old layout together (F6). Use the original key for
  unmatched historical events, including deleted records. Do not manufacture change times or actors.
- Replace `expectedFromDate` in `PurchasePolicy` and `WarehousePolicy` with the period id and original
  `lastUpdatedStamp`. Correct in place under the same id. When editing a schedule, lock the scope and recheck
  affected periods, including inserts since the form was loaded. The current row's stamp alone misses those.

Twice during the port a natural key had to gain a date because a feature became effective dated
(`ProductStoreProduct`, `EmplPositionClassSkill`). After the release that is a change section 2 refuses, so the test
above is applied when an association is designed, not after.

### K2. A match dimension in the key

A table searched for a matching row is given another dimension later, and that is a key change when the dimensions
are the key.

- **The ledger configuration (R5).** The lookups find by field and take the first row of an unordered list; "the most
  specific row" was never implemented. A sequenced id, the old key columns as indexed fields, for
  `PaymentTypeGlAccount`, `PaymentInstrumentGlAccount`, `ItemTypeGlAccount`, `InvoiceTypeTransType`,
  `TaxAuthorityGlAccount` and `VarianceReasonGlAccount`; the natural key for the other six
  ([Accounting, 2.3](data-model-review/Accounting.md)); no dates now. `GlAccountTypePartyDefault` is retired (R25). The
  cost is five writers and about 230 seed rows. Preserve explicit overrides. Within one table choose the nearest
  organization first, then the most specific match within it. Reject conflicting ties. The order of the tables does not
  change: a product's mapping, then its categories', then the item type's.
- **Others.** Give `WarehousePolicy`, `ProductionReason`, `EdiControlSequence` and `AgentToolPolicy` sequenced ids.
  `LlmUsageDaily` gets one too, so that it can take harness usage (R31). Preserve unique policy order by agent (#17).
  Forum preference keys and import maps are in [Marketing-Public](data-model-review/Marketing-Public.md).
- **A type in the key.** `PartyIdentification`, `AssetIdentification`, and `ProductIdentification` with
  `ProductOtherIdentification` as one entity, each get a sequenced id (12, #1): one identifier per type was too narrow,
  which is why the second product entity exists.

### K3. One key name for unrelated entities

A key field's name says which entity it refers to. About 40 single-key names were the key of two or more unrelated
entities ([appendix](#shared-key-names)). The rule: an entity's own key is named for the entity
(`messageDeliveryId`, `forumDataRequestId`), and a name is shared only by an extension (K5). The renames are in each
domain's file, section 2. The largest is in the framework's agent, LLM and maps entities, which use bare names
(`runId` in 169 files, `clientId`, `endpointId`, `shareId`, `importId`; `approvalId` would collide with Mantle's
`Approval`). See #15. Keep public parameters stable when renaming storage fields. Convert the child references
and retention queries together. A legacy entity keeps its name where a new one collides with it.

### K4. Text that can change in the key

The content read checked every text key: most are immutable by nature (a git object id, a job name) or belong to a
rebuilt table, and all fit MySQL's 3,072 bytes (`AlertNotification` is at 3,060). What changes:

- The drive path tables are rewritten by one service on a rename and orphaned by a move or a delete: a sequenced id
  for `ResourceFavorite` and `ResourceTagMember` (12, #11). `ResourceRecent` is disposable.
- Git object ids are 63 characters and a key part; SHA-256 needs 64: a wider type now (12, #12).
- The terminal entities are keyed by a username that can be edited: `userId` (12, #13; fault S1).
- The legacy screen and form location keys stay. The port renamed the components those locations name, so the ETL
  rewrites them.

### K5. Extension entities

An entity keyed by another's key, holding what one kind of the parent needs, is the model's best pattern for the goal:
a feature adds a table and the general entity is untouched. About 50 key names are shared this way already
(`workEffortId` by ten entities). It is the rule for a feature's facts about a general entity. Decided extensions:

| General entity | Extension | Fields |
|---|---|---|
| `WorkEffort` | `WorkEffortMethod`, `ProductionRun`, `ProductionOperation` | 14, 25 and 10 of the 49 production fields the port added; no view selects any of them |
| `WorkEffort` | `WorkEffortProcessPolicy [workEffortId]` | The process policy, which never gets a second row |
| `Request` | `OrderChangeRequest`, `WarrantyClaim` | 12 and 1 of the 14 fields the port added |
| `OrderHeader` | `OrderRecurrence` | Base configuration and worker state including `lastOrderedDate`. The generated order keeps `recurOccurrenceDate`. |
| `PhysicalInventory` | `InventoryCount` | The 22 count fields |
| `EmploymentChange` | `EmploymentChangePay` | The four salary fields, which have their own read rule |
| `EmailMessage` | `EmailMessageRemote` | The three IMAP fields; the other added fields stay |
| `ScreenScheduled` | `ReportSchedule` | The seven fields the port added |
| Cached and configuration rows | `AgentTriggerState`, `MeshRadioState`, `MapLayerSource`, `MapOverlayTiles` and six small ones | Running state (D4) |
| `MarketingCampaign` | `MarketingCampaignSummary [marketingCampaignId]` | Recomputed delivery and qualified lead counts with their observation time (D4) |

Keep the fixed-asset book and equipment fields on `Asset`, quote template fields on `OrderHeader` and
current supplier acknowledgment on `OrderPart`. Two other features need multiple rows per parent.
Give each successful `CampaignSendPreparation` a sequenced id even for the same draft revision. Link
recipients, posts, variants, approval and release to that preparation. Give each `ShipmentPackageLabel`
issuance its own id. Reprint from the existing issuance and preserve superseded and refunded labels.

Two uses of `WorkEffortAssoc` become entities of their own (R16): `RoutingOperationStandard`, with the ten routing
fields and `sequenceNum`, a real id that `MethodReleaseItem` names, and its predecessors as a join; and
`WorkEffortRecurrenceInstance`. `lagDays`, the eleventh field the port added, stays: it is the lag of a project
dependency.

**A protection goes with the fields it protects.** The framework guards entities by name: `sensitive.rs`, `fence.rs`
and `cache.rs` in `crates/moqui-entity/src/entity`, and `mesh_admin.rs` in `crates/moqui-core/src/service`. An entity
that is extracted from, merged with or renamed from one on those lists takes its own entry in the same commit. So do
record type registrations, organization filters and field audit flags. The lint (F1) checks it.

### K6. What stays natural, and what the rule does not bind

Kept, and the form for new ones: an association of two or three entity ids, dated or not, that passes K1's test; a
header and its lines by a secondary sequence (`[orderId, orderItemSeqId]`, `[chatRoomId, eventSeq]`, which is
allocated under the room's row lock and is sound in a cluster); an extension by its parent's key; a registry by its
code-owned name.

Two marks on an entity say the rule binds it differently (R19). **`rebuilt`**: the server can drop the table and fill
it again from its source (the artifact index, imported Overture places, recent lists); it is exempt from migration and
from the key rule, and an upgrade may replace it under a new name. **`runtime`**: cluster and session state (sessions,
registrations, locks); it is exempt from migration only, and its keys follow the rule, since members on two versions
share it during a rolling upgrade. The lists are in the three framework files.

## 4. What becomes one

Each item is what is decided. "ETL" marks a change to a legacy entity.

### M1. Content: `RecordContent` (Q2)

One `mantle.record.RecordContent` takes the 22 plain `*Content` entities: a sequenced id, `recordEntityName`,
`recordId`, the content type, location (`text-long`), description, date, user, and `fromDate`, `thruDate`,
`sequenceNum`, `isImmutable`, `recordRevision` and `audienceEnumId` (12, #24), and an optional `contentHash`
(12, #53). It is sketched in [Party, 3](data-model-review/Party.md). The 14 new ones merge with no migration; the 8
plain legacy ones (`InvoiceContent`, `PaymentContent`, `PaymentMethodContent`, `AgreementContent`, `RequestContent`,
`FacilityContent`, `CommunicationEventContent`, `AssetMaintenanceContent`) through the ETL. `ProductContent`,
`ProductCategoryContent`, `OrderContent`, `ShipmentContent` and `WorkEffortContent` stay; `PartyContent` keeps the party's typed slots and its
uploaded files move (12, #25).

It costs more than the first pass counted. Twenty content entities are already registered record types ruled in code
beside their records, so the registry gains a rule "seen as the record the row names" and three columns. The merged
entities' ids collide, so the ETL makes new ids and keeps a map. `RequestContent` and `EmploymentApplicationContent`
decide their audience by type or a flag, which is why the audience field is on the row. `ExpenseClaimItem` has a
foreign key to `InvoiceContent`. Map that reference to the new row and preserve the particular receipt reviewed.

**Evidence (#53).** Keep the exact bytes a business action relied on through the applicable retention period.
Link the action to an immutable version, its purpose and SHA-256 of the raw bytes (lowercase hex). Use an
existing protected object when possible. Check access through each relying record. Release shared bytes only
when all protected uses have ended. Store the reference and digest together. Replacing a working file
cannot change earlier evidence. Check the same bytes used for a decision, copy or send.

A working row can have an optional `contentHash`. A new or restored working version updates it. Preserve old
versions relied on independently of trash cleanup. End the association when removed and distinguish recoverable
trash from permanent purge. Retire `attachmentRowJson` only when specialized content can also be restored.
On import retain any trustworthy original evidence. If bytes are available, label a newly computed digest
with the import observation time. Keep unverified or missing evidence explicit and require verification before
reuse. See [Party](data-model-review/Party.md#the-content-hash) and [storage](data-model-review/Framework-Content.md).

### M2. Notes are communication events (Q3)

The six legacy `*Note` entities leave the model and the ETL converts their rows. A note on a party is linked by
`CommunicationEventParty` with the role `_NA_`; a note on another record by that record type's own join where it has one
(`OrderCommunicationEvent`, `RequestCommEvent`), else by `CommunicationEventRecord`. The legacy
`internalNote`, and the internal messages of a case, are `audienceEnumId` on `CommunicationEvent` (R6, R12):
**internal, external, public**, external meaning the outside parties of the record as its roles say, an empty value
reading as internal. It replaces five copies of a rule that infers audience from the event's type, and three audience
enumerations. An empty value hides a message from a client, so the import fills it: today's visibility rule is applied
once to every existing event, and the uncertain ones are internal and reported. `WorkEffortUpdate.clientVisible` becomes
the same field. `PerformanceNote` and `ForumReviewNote` stay entities (12, #38). The party search document indexes note
events in place of `PartyNote` (12, #42).

### M3. References to any record: `mantle.record` (R3)

One spelling for a pointer to "some record": `recordEntityName` (the full name) and `recordId` (the single key of a
registered type), a prefix where an entity has two. `RecordLinkType`, `ConfidentialRecordType`, `RecordFollower`,
`RecordContent` and a record tag live in the new package `mantle.record`; `CommunicationEventRecord`,
`WorkEffortRecord`, `RequestRecord` and `EmailMessageRecord` stay in their own entity's package. The registry admits
a type whose visibility is a site's (12, #49). The tag gets a definition entity with an owner organization (12, #40).
A field that names a kind the code owns, not an entity (`ExternalAccessCapability.recordType`), is not respelled. The
framework takes the same field names and gets no registry of its own before the release. The registry is also the
migration's list of columns to rewrite when an entity is renamed.

### M4. Policies and settings

- **One form for a dated policy:** a sequenced id, `organizationPartyId` and any narrower scope as fields, `fromDate`,
  `thruDate`, `changeReason`, `createdByUserId`. The settings rows of K1 take it.
- **A setting the product's code reads is a typed column** on its domain's policy. `PartyAcctgPreference`'s new
  switches go to a dated `AccountingPolicy` (13) and to other domains' policies (10) (12, #22). `PartySetting` and
  `WorkEffortSetting` keep scalar values; the JSON and ids held in them become typed fields (12, #29).
- **In the framework,** `InstancePreference.preferenceValue` is widened to `text-very-long` and `AgentCodeSetting`,
  `DevAideSetting` and `AgentCodePolicy` become its rows, described by `InstanceSetting` (12, #23).
- `PlanSchedule` gets a sequenced id (12, #6); `EventRegistrationPolicy` is renamed `EventRegistrationOffer` (12, #5).

### M5. One approval model: `mantle.approval` (Q4, R4, R14)

Use one `mantle.approval` model ([People §3.5](data-model-review/People.md)). An `Approval` identifies
the organization, subject, action and revision. Capture what each requested step asks, including parallel rules,
quorum, separation, expiry, material inputs and evidence. A decision identifies that step. A notice can authorize
only the steps and revision it named. `ApprovalContributor` records the authors of what a step covers, and none of them
decides it: an approval of one step never clears the authors of another. Derive the inbox from
current eligible candidates and recheck authority at the decision.

If fewer approvers are eligible than the votes still needed, add the configured step alternate, then the
organization's fallback for this approval kind. If the step still cannot complete, show it as pending for authorized
reassignment, which is a row of its own (`ApprovalStepAssignment`). Record the route. Preserve separation and count
distinct deciding parties. A fallback cannot relax the requirements. An expired decision counts neither toward a
quorum nor at the action.

**Before performing the action**, evaluate the requirements then in force. Keep still-valid decisions, request
only unmet requirements and retain the original history. A new discount rule can require another approval
at the same quote revision. A manager's departure can change the eligible people without changing the required
decision. An unrelated attachment need not invalidate a quote. Domain facts can extend a decision.

Folded in: People's approvals, the purchase and sales approval policies and decisions, `OrderDecision` and
`BudgetReview` (ETL, small: no Java service wrote `OrderDecision`), the approval columns on `Invoice` and
`PaymentRun`, `OrderChangeDecision`, `MarketingDecision`, the approval values of `ReturnAuthorizationDecision`, and
production and budget approvals. Preserve the checks added under S3. Cover the remaining staged release and
start override paths. Keep separate the event values of `ReturnAuthorizationDecision`, `InvoiceHold` release,
`AccountingLockException`, `CurrencyRateProposal`,
`PartyQualification` verification, ordinary `WarrantyDecision` assessments, `ArticleFeedback` review and
framework `AgentApproval`. Goodwill and overrides granting otherwise uncovered warranty work use M5.
Require a second eligible approver by default. An explicit organization policy may permit self-approval.

### M6. One operation receipt (R8)

One framework `OperationReceipt` replaces `OperationResult` and `ClientRequestRef`: keyed by a scoped operation key,
with the user, a request hash, the result's entity and id, result JSON and a purge date. Every keyed create goes
through it, in the framework and in Mantle (through `EntityLib.operation` and `complete`, which 33 service files call
already). Preserve the fixes in §11, including the unique indexes. `PostingOperation` keeps only posting's
own facts; `ProductCatalogOperation`, a batch with items, and the forum's receipt, scoped by actor, action and site,
are extensions (#45). Separate raw caller keys from scoped receipt references.

Keep `PaymentReview`, `JournalPreview`, `AssetRevaluationPreview` and `ProductCostCalculation` separate.
Share expiry checks, fingerprint comparison, atomic confirmation and receipts. Each domain supplies its
expiry policy, permissions, recalculation and result. Refuse stale inputs on first confirmation. An authorized
retry of a completed operation with matching input returns the recorded result even after preview expiry.

Claim the scoped key atomically. Preserve each API's behavior for changed input and access on replay. Store
business facts independently of expiring receipts. Keep the operation, the deliveries it requests and their
attempts distinct. Receipt expiry must never remove posting, stock movement or evidence history.

### M7. Deliveries and queues

- **Mantle: `MessageDelivery` is the one record of a message to a recipient on a channel.** Quote and registration
  notices use it already; `CampaignRecipient` hands off to it. Forum email and digests become its rows, forum bounces
  write `MessageSuppression`, which every sender checks, and a member's stop is a `PartyConsent` row with a site scope
  and a purpose (R11); `ForumOutbox`, the event feed, stays. `FormInvitation` and `UserInvitation` send through it
  (12, #41). The writes to `ContactListCommStatus` stop (12, #47).
- **Framework: one field set for a retried row, no merge (Q8):** `attemptCount`, `nextAttemptDate`,
  `lastAttemptDate`, `lastError`, `leaseOwner`, `leaseExpireDate`. The renames are in the framework files (12, #34);
  `EmailRemoteChange` already has the set.

**Invoice delivery.** Commit the issued version, scoped operation result and work for each valid destination
together. At least one durably queued recipient moves a finalized invoice to `InvoiceSent`. Show later acceptance,
failure or uncertainty per destination. Dispatch after commit. Recover committed work after a missed wakeup.
Record an attempt identity before external handoff. An expired lease cannot prove the provider refused a send.
Retry temporary refusals with backoff. Recover uncertain attempts automatically only when provider evidence
settles the outcome or guaranteed idempotency makes a retry safe. Otherwise require authorized manual review.
Preserve the forum worker's
safe internal retries and fair scheduling across sites. See [Accounting](data-model-review/Accounting.md).

### M8. The framework's small mechanisms (Q8, R20)

| What | Decided |
|---|---|
| Locks | `NamedLock`, modeled on `GitLease` (the one with fencing and the database's clock), takes the six leases (`EdgeSenderLock`, `AcmeOrderLock`, `GitLease`, `MonitorScopeLock`, `ServiceParameterSemaphore`, and one found kept in `AccountAttempt`), the two kept on configuration rows (`GitRepository`, `EmailAccount`) and the three rows locked for a transaction (`CallLimitLock`, `LlmQuotaLock`, `LocationShareOwner`). `ServiceJobRunLock`, `ScreenScheduledLock` and `AlertRuleLock` carry schedule state checked in the statement that takes the lease and stay, their lease fields aligned. `ResourceLock`, `GitLfsLock` and `ArtifactTarpitLock` are features and stay. |
| Counters | `AccountAttempt`, already the general counter with about 20 callers, becomes `BucketCounter` and takes the three day counters and `GitReviewRefusal`. `VoiceAuthFailure` and `VoicemailPinFailure` are block lists and stay. |
| One-use codes and tokens | One name for the stored hash (`*Hash`) and one for the expiry (`expireDate`); the entities stay separate. |
| Shares and members | One field set (`userId`, `userGroupId`, `permissionEnumId`, `fromDate`, `thruDate`); the entities stay separate. |
| Import staging | Not merged: the reads found the People and accounting batches are not `EtlRun`s. |
| Call consent | The recording and transcript consent pairs become one `CallNoticeConsent` with its history (12, #19). |

### M9. Reuse in Mantle

- **Status flow (R15).** A case workflow becomes a `StatusFlow`, its labels and flags in extensions.
  `Request.statusFlowId` names the flow, set when the case is opened from the organization's service request type or
  policy, as `CaseProfile.caseWorkflowId` is today. An opt-in attribute on the entity definition names that field, and
  the engine then checks only that flow's transitions ([F9](#7-framework-support)).
- **Status against enumeration (Q9).** A lifecycle is `statusId` to a `StatusItem`; an enumeration classifies; a closed
  set the code owns is a `*Code`. Each file classes its fields (12, #31); `ForumPostState.visibility` splits into a
  status and the event's audience (12, #32).
- **Consent.** `PartyConsent` (a party and a purpose) and `MessageSuppression` (a destination) are the two records a
  sender checks. SMS opt-outs and list changes write them already; the forum will (R11);
  `PartyContactMech.allowSolicitation` is derived from consent (12, #26). `PartyConsent` has no site today and reads a
  row with no organization as global, so a forum stop needs `siteId`, a forum purpose and a change to
  `get#PartyConsentState` first. The framework keeps and enforces `SmsOptOut` and Mantle listens through an entity
  rule, which is sound.
- **Repeated billing** is two engines, not four: order recurrence (which the Shop's contract renews through) and
  `InvoiceSchedule`. No merge.
- **Dropped by the reads:** one entity for an organization's view of an enumeration (only two kinds of
  `MarketingVocabulary` fit); one hold entity (`OrderHoldReason` and `InvoiceHold` share six fields); a merge of
  maintenance schedules with invoice schedules. Working hours (`WorkingSchedule`, `CommsSchedule`, the calendars) were
  not taken up.

### M10. Legacy entities beside new ones, and legacy entities nothing writes

Most of what the first pass listed as parallel models is not: the new code stands on the legacy entity.

| Area | Finding | Decided |
|---|---|---|
| Prices | Price lists run as a registered `ProductPriceModify` service over `ProductPrice` | Both stay |
| Paid access | The Shop's contract pays for `Subscription` terms and renews through order recurrence | Both stay |
| Bills of material | `ProductBom` replaces `ProductAssoc` only for manufacturing BOMs of non-kit products | The ETL converts the rows that convert cleanly; a user's action for the rest (12, #44) |
| Employment, leave, most of payroll | The new code writes the legacy entities | They stay; `EmploymentLeave` is history |
| The legacy pay calculation | 14 entities, no screen, the product's only real tax tables | Kept whole until the new payroll has a real localization (R13) |
| Order approval | `ProductStoreApprove` registers validation services | It stays; `OrderDecision` goes to M5 |
| Tracking | The new code writes `TrackingCodeVisit` and `TrackingCodeOrder`; nothing reads them | They stay and keep being written (R25) |
| Product dimensions | B4 changed shipping weight reads to `ProductWeights.js` with a legacy fallback. | Convert and reconcile before retiring the fallback, old form and definitions (#43). |

Most removals are in [Unwritten-Legacy](data-model-review/Unwritten-Legacy.md). Of A and B, 19 and 33
respectively leave after the two exceptions. Of C, 16 leave with their mentions. D stays. In E retire
`WorkRequirementFulfillment` with its duplicate writer and expectation. `GlAccountTypePartyDefault` is already
retired. Record exclusions and source counts in the import report. Leave Java's old agent tables in the snapshot except
`LlmSkill` and `LlmLesson` (12, #52).

### M11. Entities defined ahead of their code (Q6)

An entity enters the model with the code that writes it. 49 of agent-code's 56 entities, 82 of the 98 fields its
extensions add to framework entities (all 23 on `AgentRun`, all 19 on `AgentTrigger`), and nine fields of
`AgentApproval` have no code: they move to the design ([agent-code](agent-code/README.md)), which lists them already,
and return with the code. `ClientPairingCode`, a framework security entity defined by that optional component,
returns in the framework's own file.

The other way about, [Assist-Upgrades](Assist-Upgrades.md) moved two of agent-code's fields, `runtimeModeEnumId` and
`interactionModeEnumId`, to the framework's `AgentConversation`, `AgentRun` and `AgentTrigger` with their enumerations
(2026-12-15): Assist's code uses them on the first two, and on a trigger only Agent Code's threads do. It also added
`AgentDefinition.modes` and `planInstructionsLocation`, and `LlmModel.imageMaxSide`. An image and a plan are kinds of
`AgentArtifact`, not entities of their own.
On 2026-12-16 its last batches added `moqui.call.CallAssistLook` (with the run and the call it belongs to),
`AgentArtifact.chatAttachmentId`, `CallCaptions.assistLookOn`, `CallParticipant.assistLookOff` and
`UserLoginHistory.madeForEnumId` (`LoginMadeFor`), named by the rules here, and gave the mode fields their relationships.

## 5. Denormalized, derived and redundant fields

### D1. The organization on the row (Q7, R1)

For a transaction owned by one organization, set `organizationPartyId` once. Copy it to children with the
same scope. For shared facts index the organization records for lists and check visibility on detail joins.

**Row filters.** An `EntityFilter` compares fields of the entity it names, or of a member of the view that is read
(`applies_to`, `crates/moqui-core/src/user/filter.rs`). It cannot look in a child table. So `Invoice` and `Payment` keep
the filters on their parties, with `overrideOrgPartyId` added, and each organization record gets a filter of its own.
A filter moved to the child would leave every direct read of the parent unfiltered.

- **Invoices and payments.** Keep one issued invoice, one payment per movement and each application once.
  Use `InvoiceOrganization` and `PaymentOrganization`, each unique by parent, organization and direction.
  Keep approvals, workflow, private data and ledger links there. Use `PaymentLeg` per account movement.
  `Invoice.statusId` keeps what both sides share: draft, finalized, sent, acknowledged and cancelled. Receipt, approval,
  payment and write-off are each organization's own state (R27).
  Reconcile incoming and outgoing bank legs independently even within one organization. Preserve each book's
  original postings, rates and reversals. See [Accounting](data-model-review/Accounting.md).
- **Orders.** Give different internal sellers separate orders, linked to the one that is the lead (R29). The lead
  keeps the customer's number and the shared payment, also when it is cancelled. Capture a shared payment per shipment
  (R30). Keep multipart orders within one seller. Preserve part and line identities in the map. A single intercompany
  part can have a buyer and a seller. Preserve separately entered purchase orders. Maintain one shared payment
  balance. Applying the payment to an invoice of a seller that did not receive it posts due-to in the receiver's books
  and due-from in the seller's, and that seller gets a `PaymentOrganization` with no `PaymentLeg` (R26). Count
  applications once, respect explicit allocations and prorate shared discounts and charges over eligible lines.
  Compatible orders can share a shipment. Link each source line to its seller and order. Keep dispatch and receipt
  responsibilities separate. See [Order](data-model-review/Order.md).
- Apply the single-owner rule to the order header and parts of a seller, returns where unambiguous, requests,
  work efforts, store carts and checkouts, budgets, tax statements, asset receipts, issuances and details (#27).
  Use role rows as migration evidence, checking ledger and other source facts. Stop writing a role only where
  its meaning is fully covered. Flag ambiguous ownership before conversion.
- It is empty by rule on a person's own task or event and on a confidential case; `CommunicationEvent` is outside the
  rule (12, #28).
- `siteId` is the same kind of column for the public entities; it is never updated.
- People checks scope in service code, with no entity filter; `departmentPartyId` on a transaction is the department
  at the time, by design.

### D2. Lists of ids in a text field

A list of record ids becomes a join entity keyed `[owner, member]`; each file names its own (`invoiceIds` on
`CollectionActivity`, `CollectionPromise` and `DunningNotice`; `facilityIds` on `PlanSchedule`). The user-id lists
kept for separation of duties become `ApprovalContributor` rows (M5). A list of enumeration values read only as a
whole may stay, as `text-long`. The 22 lists in `text-medium`, cut at 255 characters today, are in
[Mechanical](data-model-review/Mechanical.md); one is a security list (fault S4).

### D3. JSON fields (226 in 153 entities)

A payload kept as it came is the right use. Decided: every JSON field is `text-very-long` (82 are in a bounded column
today, listed in Mechanical) and carries the `Json` suffix; rules that name records are rows, as
`ServiceAssignmentCondition` is and `EmailRule`'s conditions and actions become (12, #33); where JSON stays it has a
documented shape with a version. Accounting's JSON is all snapshots and receipts and stays.

### D4. Derived values on the row a user edits

A total frozen on an issued document stays. A running total kept in the writer's transaction (`Asset` quantities,
`Invoice` and `Payment` totals, confirmed as kept by entity rules) stays. A summary that is recomputed, and running
state and "last used" stamps on configuration rows, move to a companion keyed by the owner (K5's last row): each
write to them today changes a configuration row, drops a cache entry and bumps a revision. `EmailFolder`'s counts are
the IMAP server's numbers and stay. `ProductCalculatedInfo`, the legacy model's example of the pattern, was itself
never written and is commented out.

### D5. Values copied for the record

Copies taken when a document is made stay (the exchange rate set, the entered quantity set, `policyFromDate`). The
rate was text copied from a float: a rate type of `NUMERIC(28,12)`, what the Rust decimal holds, for the exchange
rates and for the legacy `UomConversion.conversionFactor` (12, #21).

### D6. Stamps

For declared `createdDate` and `createdByUserId` fields the engine fills missing values on insert only
(Q9, F4). Preserve trusted inputs and unknown historical values. An absent user leaves the actor unknown.
Use `lastUpdatedStamp` for optimistic locking and the audit log for history. Keep `changeReason` on a dated
row to explain the version. Business revisions identify the content reviewed or approved.

## 6. Names and types

Decided as Q9 for new entities and for fields the port added to legacy ones; a legacy field keeps its name. The plain
cases, 310 fields, are listed by domain in [Mechanical](data-model-review/Mechanical.md); the ones that need judgment
are in each file's section 6.

| What | Rule |
|---|---|
| A moment | `*Date` for a date-time (93 fields named `*At` change), `*Day` for a date (`payDay`, 12, #30) |
| Expiry | `expireDate`, a date-time; the integer millisecond ones change type |
| On or off | `disabled`; a rename from `enabled` or `active` inverts the meaning, so its readers change with it |
| A yes/no field | `isX` or a bare word; the `Flag` and `Indicator` suffixes go |
| Free text | `comments` |
| A lifecycle | `statusId` to a `StatusItem`, with a flow |
| A class | An enumeration (`*EnumId`) when a user sees, labels or extends it; a `*Code` when the code owns a closed set; where a file gives two answers, a `*Code` |
| A hash | `*Hash`. On a row that holds a file's location, `contentHash` is the SHA-256 of the file's bytes, lowercase hex, and nothing else |
| Created | `createdDate`, `createdByUserId` |
| A key | Named for its entity (K3) |
| JSON | The `Json` suffix, `text-very-long` |
| A rate | The rate type, `NUMERIC(28,12)` |
| A retried row | The field set of M7 |
| An id field | Has a relationship, `one` or a stated `one-nofk`; 1,941 have none today, and a foreign key added after the release is one of section 2's unsafe changes. A relationship into the content database is `one-nofk` |
| A revision | Preserve the original `lastUpdatedStamp` through the save. Compare and advance it atomically even within one clock tick. Name business revisions for their document. |

## 7. Framework support

The table records the design decisions before implementation. F5 applies the F10 tooling to each source.
F6 includes generic audit support and moves each affected domain reader at conversion. The first conversion
covers grant periods. For F7, posting keeps its domain evidence alongside the shared receipt while existing
readers depend on it. Anonymous operations that use bearer credentials retain their own authorization checks.
The scope-only quota fence remains separate as specified in [Framework-Core](data-model-review/Framework-Core.md).

| | What | State |
|---|---|---|
| F6 | **Audit identity** (R21). Carry named business columns and original keys through changes. Move dependent readers with the writer. Earlier periods live in the association. | Deletes, change id and index built (S8). Named identity and report conversions remain. |
| F7 | **`OperationReceipt`** (R8, M6), in place of `OperationResult` and `ClientRequestRef`. Share confirmation checks across separate domain previews. | Decided |
| F8 | **`NamedLock` and `BucketCounter`** (R20, M8), designed in [Framework-Core](data-model-review/Framework-Core.md). | Decided |
| F9 | **A flow source for the status check** (R15): an opt-in attribute on the entity definition naming the field that holds the row's `statusFlowId`. On an entity that has it, an empty field means the `Default` flow, so a row with no flow cannot use another flow's moves. Without the attribute the check is as now (49 status pairs are in more than one flow). | Decided |
| F10 | **Snapshot import** (R23). Read the Java snapshot offline into a clean target with ordered mapping sets, durable key maps, composite lookups and paged SQL. Decrypt Java's encrypted fields and seal them again, write with entity rules, audit and data feeds off, and keep the source stamps. [Design and restart proof](data-model-review/Framework-Content.md#snapshot-import). | Build the mechanism first. Exercise the real snapshot in §9 step 3. |
| F11 | **The `rebuilt` and `runtime` marks** (R19, K6), read by the lint and the compatibility check; `moqui.test` is outside the check. | Decided |
| F3 | **Deprecation** on entities and fields. Keep storage and existing access. Hide by default in data tools and lint new references. Start with `billingAccountId` and `productParameterSetId`. | Decided. Retire through `deprecated` after 0.1.0. |
| F4 | **A rate type** of `NUMERIC(28,12)` in the dictionary (12, #21). Created stamps filled by the engine when an entity has them. | Both decided. Insert only, including bulk creates and the insert branch of an upsert. |
| F1 | **A model lint** (`moqui lint --entities`): the rules of sections 3, 5 and 6 as checks, so they hold after the cleanup, and the report of what Mechanical lists today. It also checks that an entity split from or merged with a guarded one is on the same name lists (K5). | Decided. Baseline existing findings and reject new violations of proven rules during cleanup. |
| F2 | **Compatibility**. Capture the merged model per supported component set and dialect. Compare ordered keys, types, mappings, constraints and indexes against the release snapshot. Exercise the comparison before enforcing it at 0.1.0 in CI and release audit. Include applications. | Decided. Include actual catalog checks and older writers. Enforce from 0.1.0. |
| F5 | **Migration map**. For each source table record disposition, target, key translation, dependent consumers and reconciliation. Domain §7 feeds the eventual [migration guide](../docs/dev/Moqui-Java-Migration.md). Existing database instructions there describe earlier upgrades. | Maintain alongside each change. |

## 8. Decisions

Decisions from December 12, updated December 13. The detailed decisions in §§10 and 12 refine these rules.

| | Question | Decided |
|---|---|---|
| Q1 | A date in the key | Revised. A sequenced id per effective period unless one current state demonstrably suffices. Of the original 32 only the two exceptions in K1 can keep natural keys. |
| Q2 | Content | One `RecordContent`: the 14 new plain `*Content` entities merge now, the 8 plain legacy ones through the ETL. The six with facts of their own stay. |
| Q3 | Notes | A note is a `CommunicationEvent` on a record. The six legacy `*Note` entities leave the model; the ETL converts their rows. |
| Q4 | Approvals | One model in Mantle (`ApprovalPolicy`, `Approval`, `ApprovalStep`, `ApprovalDecision`) generalized from `PeopleApproval`, a domain's extra facts in an extension. `OrderDecision` and `BudgetReview` convert in the ETL. |
| Q5 | Unused and parallel models | Follow M10 and R2, R13 and R25. Preserve the listed exceptions. Account for excluded rows in the snapshot report. |
| Q6 | Unbuilt agent-code definitions | Move only the verified unused definitions to design, per M11 and R22. |
| Q7 | Organization | Single owner where applicable, organization records for shared transactions, orders grouped by internal seller (D1). |
| Q8 | The framework's repeated mechanisms | One set of field names and types across queues, locks, counters and tokens now. The locks merge into one `NamedLock` and the counters into one bucket counter. Queues and tokens stay separate entities. |
| Q9 | Names | The proposed set for new entities: `createdDate` and `createdByUserId`, `*Date` for a date-time and `*Day` for a date, `expireDate`, `disabled`, `comments`, `*Hash`, `statusId` to a `StatusItem` for a lifecycle. Legacy fields keep their names. A yes/no field is `isX` or a bare word; the `Flag` and `Indicator` suffixes are renamed away in new entities. |

## 9. Next steps

**Finish the framework before migration or domain changes.** Capture the comparison point first. Use
isolated fixtures to verify shared mechanisms. Generic import support belongs to step 2. Source-specific
mappings and the Java snapshot proof start in step 3. This delays feedback from real data, so resolve
any gaps in the proof before expanding the conversion.

Startup cannot change a key, so each step that changes one makes the target again: create it from the new definitions,
load the seed data and import the same snapshot. Keep the key maps between imports, so a source row gets the same id
every time. Development, test and demo databases are cleaned and loaded again at the same points (R28).

Coordinate framework and component revisions. Move each domain change with its source conversion, readers,
writers, seed data, views, public contracts and focused regressions. Independent features in step 8 may
start after step 3 once their dependencies are ready. Delivery needs durable claims, destination identity
and the retained issue. Apply approvals only where the action calls for them.

| Step | Work and dependencies | Evidence before expanding |
|---|---|---|
| 1. Baseline | Record Java and MR commits, component sets, merged definitions, dialects, catalogs and current workloads. | Preserve the original inputs so lint, compatibility and performance comparisons can be repeated. |
| 2. Framework | Complete F1–F4 and F6–F11, including optimistic locking, shared confirmation, version protection and restartable import infrastructure. Baseline lint before removals. | Verify key order, changed indexes, nullable additions, deprecation, trusted inserts, same-tick saves, audit identity, replay, claims, counters, flow-specific transitions, protected bytes and interrupted batches. Enforce proven lint rules on new findings. |
| 3. Clean import | First convert `UserGroupMember` and `UserGroupPermission` to period ids, with their security rules reading the stored row (K1). Apply F5/F10 with them, B10 login history, a dependent reference, a deleted audit subject, an encrypted field and a grant with a seed override. Keep normal writers and jobs off. | Cross 200,000 rows, isolate a failed dependency and continue unrelated work. Correct, resume and compare with an uninterrupted run. Seed twice, allocate the next id and check catalog constraints and references. Delete and end a privileged membership and a sealed grant by id, and see an unauthorized user refused. |
| 4. Identity | Finish the grant periods in login, SSO, admin and audit. Pair affected F6 writers and reports, including sprint membership. Expand to prices and assignments, with the party merge and the REST paths of each. | Merge two parties that both have converted rows and lose none. Check a gap, correction, simultaneous grant and scheduled return. Verify historical pricing, attribution and old links. |
| 5. Ownership | With stable mappings define D1 scope and the ids M3 references. Change organization filters, service checks and reports with the data. | A $100 invoice with $40 applied has $60 open on each side. Reverse once. Split an order without duplicating payment or shipment. Apply one payment to both sellers' invoices and reverse it, with both books balanced (R26). Capture it in two parts, and cancel the lead while a sibling ships (R29, R30). Reconcile discounts and label replacements. Check access for either, both and neither, on direct reads of the parent too. |
| 6. Evidence and approvals | Build M3 and M1 with a receipt and an issued PDF. Convert M2 notes, and fill the audience of every existing event before a reader uses the field. Use M4 policies, evidence and organization scope in M5. | Retrieve the original after purge. Check changed rules on an unchanged quote, expired votes, fallback, separation, departures and restricted files. A client sees the same messages before and after. |
| 7. Delivery | Use F7 and the retained issue for invoice delivery. Preserve forum recovery and suppression before moving its senders. | Interrupt before dispatch and after acceptance. Check queue status and independent recovery per recipient. Replay safely and route unresolved outcomes to manual review. |
| 8. Domain changes | Apply K2–K6, D2–D6, M9–M11 and §6 by feature, once prerequisites hold. Move constraints and consumers with each change. | Check permissions, revisions, lifecycle cleanup, unit and boolean conversions. Check repeated campaign preparation and independent forum inheritance. Verify source disposition before removing definitions. |
| 9. Cutover and compatibility | Rehearse the full import, including extensions, content, inactive queues and unresolved records. Verify old writers. Freeze supported snapshots at 0.1.0. | Record elapsed time, peak space and restart time. Reconcile history, access, balances and every source disposition. Define final write cutoff and recovery before enabling writers. After new writes, reconcile them before any fallback. |

**Measurements.** Compare identical results and data volumes first. Record cold and warm latency including p95,
database calls and rows, write cost and index space for authorization with long histories, quote pricing,
organization lists, approval inboxes and delivery recovery. Inspect plans for missing access paths and extra joins.
Report regressions before expanding the pattern. The original reference counts estimate scope only.

**Compatibility.** Check physical indexes by ordered columns and uniqueness. Startup and the current catalog
comparison match existing names (`meta.rs:1019–1032`, `meta_compare.rs:441–466` in `crates/moqui-entity/src/entity`).
Exercise incompatible examples before release. Include the main application pipeline since the framework job
alone does not load the add-ons (`ci.xml:21–51`). Separate normal regression work from authorized acceptance,
load and release rehearsals.

## 10. What the domain reads found

**Historical findings, December 12.** These batches preserve the rationale for the earlier proposals. The
December 13 review supersedes their natural-key lists, audit dependency, in-place import, document split,
approval routing and file retention assumptions. Use §§2–9 and the decision table below for implementation. Two things
the batches name loosely: the "party merge map" in `ContactBookServices.xml` is the reference check of `delete#Contact`,
and the merge itself is in `DuplicateServices.xml`.

**Batch 1, 2026-12-12: [Party](data-model-review/Party.md), [Accounting](data-model-review/Accounting.md),
[Order](data-model-review/Order.md).**

- **Original Q1 test, superseded by K1.** The first batch looked for past-date reads. It found
  `SalesOpportunityParty` in forecasts and pipeline reports and reclassified `TaxAuthorityParty` and
  `SupplierScorecardCriterion` as settings. Checking future changes and returns after a gap changes the result
  for contact, classification and facility links.
- **K2, the ledger configuration.** The lookups find by field and take the first row of an unordered list; "the most
  specific row" is not implemented. Proposed: a sequenced id for six (`PaymentTypeGlAccount`,
  `PaymentInstrumentGlAccount`, `ItemTypeGlAccount`, `InvoiceTypeTransType`, `TaxAuthorityGlAccount`,
  `VarianceReasonGlAccount`), the natural key for six. The cost is three writers and about 230 seed rows.
- **K1, the dated policies.** `PurchasePolicy` and `WarehousePolicy` use the row's `fromDate` as the concurrency token
  (`expectedFromDate`) in services and screens; that is most of the cost of their sequenced id.
- **M1, content.** `RecordContent` is sketched in the party file. It costs more than section 4 says: 20 content
  entities are already registered record types ruled in code beside their records; the registry needs a rule "seen as
  the record the row names"; `InvoiceContent` needs `isImmutable`; and the merged entities' ids collide, so the ETL
  makes new ids and keeps a map. `PartyContent` stays as the party's typed slots.
- **M2, notes.** A note on a party is linked by `CommunicationEventParty` with the role `_NA_`, not by
  `CommunicationEventRecord`. `internalNote` has no place on `CommunicationEvent` today. The party search document
  indexes `PartyNote` text.
- **M5, approvals.** The one model needs what `PeopleApproval` lacks and `PurchaseApprovalPolicy` has: parallel rules,
  a quorum, a separate approver per step, expiry. A revision is an integer in two decisions and text in a third.
  `ReturnAuthorizationDecision` is half events of the return. Budget approval refuses only the creator.
- **M6, operation keys.** `PostingOperation` is Mantle's general operation record (33 service files), and every retry
  in the three domains stands on it, so none can race; the one that can is `PaymentReview`'s check of a key used by
  another review.
- **M7 and M9 are further along than section 4 says.** Quote and registration notices already use `MessageDelivery`;
  SMS opt-outs and list changes already write `PartyConsent`. `FormInvitation` and `UserInvitation` still send outside
  it. Holds are not one shape (six fields in common): that merge is dropped.
- **M10.** Order approval is not a parallel model: `ProductStoreApprove` registers validation services and stays, and
  no Java service wrote `OrderDecision`, so its conversion has almost no ETL. Accounting adds areas: customer credit
  (`BillingAccount*`, written by nothing), reconciliation (`GlReconciliation*`), gift cards, payment terms, tax.
- **Unused entities.** All nine of the first pass's candidates in these domains are confirmed. The reads found about
  thirty more legacy entities that nothing writes: order 8, party 5, accounting 17.
- **D5.** The exchange rate text is copied from `UomConversion.conversionFactor`, a float, so it is not exact at its
  source. Proposed: a rate type of `NUMERIC(32,12)` for all of them.
- **Faults in behavior found on the way** are in [section 11](#11-faults-found-on-the-way).

**Batch 2, 2026-12-12: [Product](data-model-review/Product.md), [Work](data-model-review/Work.md),
[Request](data-model-review/Request.md), [People](data-model-review/People.md),
[Marketing-Public](data-model-review/Marketing-Public.md).**

- **Q1 across Mantle, superseded by K1.** The original split relied on current readers and would have
  required two modes in shared writers. `saveDated` in `product/StoreAdmin.js` already makes successors.
  `ProductStoreProduct` and `EmplPositionClassSkill` both needed key changes during the port.
- **K5.** `WorkEffort`'s production fields are three extensions: `WorkEffortMethod` (14 fields), `ProductionRun` (25),
  `ProductionOperation` (10); no view selects any of them. Twelve of `Request`'s 14 added fields go to
  `OrderChangeRequest [requestId]` and one to `WarrantyClaim [requestId]`. `PhysicalInventory`'s 22 count fields to an
  `InventoryCount` extension.
- **M10: most of the parallel models are not parallel.** Prices: price lists run as a registered `ProductPriceModify`
  service over `ProductPrice`. Paid access: the Shop contract pays for `Subscription` terms and renews through order
  recurrence. Bills of material: `ProductAssoc` is replaced only for manufacturing BOMs of non-kit products, by a
  user's action per product. Standard cost: nothing names `AssetStandardCost`. Employment, leave and most of payroll:
  the new code writes the legacy entities. Tracking: the new code writes the legacy rows and nothing reads them. What
  is parallel: the legacy pay calculation (`hr/PayrollServices.xml`, 14 entities, no screen, the product's only real
  tax tables), and `ProductDimension` beside `ProductUomDimension`, which the first pass missed.
- **M5, the approval model** is designed in [People, 3.5](data-model-review/People.md): `ApprovalKind`,
  `ApprovalPolicy` (a rule row per step; rows of one `sequenceNum` are parallel), `Approval`, `ApprovalDecision`,
  `ApprovalContributor` in place of the user-id lists, with every People, Order, Accounting and Party form mapped.
  Not folded in: the event values of `ReturnAuthorizationDecision`, `InvoiceHold` release, `AccountingLockException`,
  `CurrencyRateProposal`, `WarrantyDecision` (an assessment by one person), `ArticleFeedback`'s review.
- **R6, the audience.** A case marks an internal message by the event's type or a purpose row, in five copies of the
  rule; Projects reads two of the types the other way for a client. Proposed values `AudInternal`, `AudCustomer`,
  `AudPublic`, replacing three audience enumerations. `RequestContent` and `EmploymentApplicationContent` decide
  their audience by content type or a flag, so `RecordContent` needs `audienceEnumId` too.
- **M9, status flow.** A case workflow can be a `StatusFlow`. The engine's status check finds a transition by the old
  and new status alone, in any flow (`crates/moqui-core/src/service/call.rs`), so a second flow over the same statuses
  needs a flow-aware check. The organization's-view merge is dropped: of its six candidates only two kinds of
  `MarketingVocabulary` fit.
- **M7, the forum's mail.** The forum keeps its own delivery ledger, bounces, suppression and opt-outs and never
  reads `MessageDelivery`, `MessageSuppression` or `PartyConsent`: an address that bounced on a Marketing message is
  still mailed by the forum, and the reverse. `CampaignRecipient` hands off to `MessageDelivery` and is not a second
  queue. `ForumJobRun` does not repeat `ServiceJobRun`.
- **M6, operation keys.** People has its own retry scheme (a find by key and user, no unique index, three field
  types), and work's five keyed entities are found then created the same way: these can race. Product uses
  `PostingOperation`; `ProductCatalogOperation` is a batch with items, not a receipt.
- **M8 dropped in part:** the People import batches are not `EtlRun`s, and `KioskAttempt` is not a bucket counter.
- **D1.** No entity filter names a People entity: scope is checked in service code; `departmentPartyId` on a
  transaction is the department at the time. `siteId` is never updated; `PublicSite` has no organization.
  `Asset.ownerPartyId` changes when a serialized asset is sold, so receipts and issuances need their own
  organization.
- **Names.** [Marketing-Public, 6](data-model-review/Marketing-Public.md) classes about 75 string fields as a
  lifecycle, an enumeration or a code.
- **Faults in behavior found on the way** are in [section 11](#11-faults-found-on-the-way).

**Batch 3, 2026-12-12: [Framework-Core](data-model-review/Framework-Core.md),
[Framework-Content](data-model-review/Framework-Content.md), [Framework-Comms](data-model-review/Framework-Comms.md).**

- **Q8, locks: three mechanisms, not one.** Five are the same lease and merge into `NamedLock` (`EdgeSenderLock`,
  `AcmeOrderLock`, `GitLease`, `MonitorScopeLock`, `ServiceParameterSemaphore`), with a sixth lease found kept in
  `AccountAttempt`. `GitLease` is the one to generalize: it alone has fencing and uses the database's clock.
  `CallLimitLock`, `LlmQuotaLock` and `LocationShareOwner` are rows locked for a transaction, with no holder or
  expiry; they can use the same table. `ServiceJobRunLock`, `ScreenScheduledLock` and `AlertRuleLock` carry schedule
  state checked in the statement that takes the lease, and are proposed to stay with their lease fields aligned.
- **Q8, counters.** `AccountAttempt` is already the general counter (about 20 callers, 15 in Mantle). The three day
  counters fit it under the name `BucketCounter`, though each is also the lock of its limit and none is cleaned up.
  `VoiceAuthFailure` is a block list with a screen and stays.
- **R8.** Proposed: one framework `OperationReceipt` in place of `OperationResult` and `ClientRequestRef`, used by
  Mantle through `EntityLib.operation` and `complete`, `PostingOperation` reduced to an extension.
- **Q1 in the framework, revised in R18.** Past-date reads and scheduled grants require period identity.
  The initial seed count missed aliases and nested declarations. [Framework-Core](data-model-review/Framework-Core.md)
  accounts for 1,783 declarations and 1,733 source keys. S1 changed terminal keys. K1 lists the remaining candidates.
- **Audit history.** S8 added deletes and grouping after the read. R21 still needs named identities and the
  sprint report conversion.
- **K4.** Most text keys are immutable by nature or belong to a rebuilt table, and all fit MySQL's 3,072 bytes
  (`AlertNotification` at 3,060). The drive path tables are rewritten by one service on a rename and orphaned by a
  move or a delete: sequenced ids for `ResourceFavorite` and `ResourceTagMember`. The legacy screen and form
  location keys stay; the port renamed the components they name, so the ETL rewrites them.
- **A class the plan lacked: tables a server rebuilds or that hold only running state.** Content lists 6 rebuilt, 14
  disposable and 7 content-addressed entities; comms 14 state tables; core the cluster and session tables. A mark on
  the entity would let the compatibility check treat them apart. Core's caution: during a rolling upgrade the locks
  and `ClusterMember` are still shared by old and new members, so the mark exempts from migration, and from the key
  rule only with a full stop. R19.
- **Q6, agent-code.** 49 of the 56 entities have no code, not 44; 7 do. Of the 105 fields its extensions add to
  framework entities 82 have no code (all 23 on `AgentRun`, all 19 on `AgentTrigger`), and nine fields of
  `AgentApproval` likewise. The design already lists them.
- **K3 in the framework.** `moqui.agent`, `moqui.llm` and `moqui.maps` use bare key names (`runId` in 169 files,
  `clientId`, `endpointId`, `shareId`, `importId`); `approvalId` will collide with Mantle's `Approval`. Chat and calls
  already follow the rule.
- **D4.** Running state sits on cached, configuration and mesh-guarded rows: proposed `AgentTriggerState`,
  `MeshRadioState`, `MapLayerSource`, `MapOverlayTiles` and six small ones. `EmailFolder`'s counts are the IMAP
  server's numbers, not derived, and stay. `EmailMessage` gets no general extension; `EmailMessageRemote` for its
  three IMAP fields, and `ReportSchedule [screenScheduledId]` for the seven fields added to `ScreenScheduled`.
- **The ETL entities cannot express the migration as they stand.** Missing: a key map, an ordered set of mappings, a
  composite lookup, and a paged SQL source (it stops at 200,000 rows); external connections are refused on
  production. This precedes the migration set.
- **The migration guide does not name Java's 15 `moqui.a2a` and `moqui.llm` entities.** Proposed: left behind,
  except `LlmSkill` and `LlmLesson`.
- **Corrections to section 7.** `NUMERIC(32,12)` exceeds what the Rust decimal holds: `NUMERIC(28,12)`. `SchemaDiff`
  compares no primary keys, so F2 is more than a reuse. Five created stamps use a `default`, not 73.
  `InstancePreference`'s value is 255 characters, so the three settings tables fit it only if it is widened now.
  The engine's status check needs an opt-in attribute for where the flow comes from: 49 status pairs are in more than
  one flow today (R15).
- **Consent across the boundary is sound:** the framework keeps and enforces `SmsOptOut`, and Mantle listens through
  an entity rule and answers a hook.

**Decisions the reads raised**, each with the read's proposal in its file:

| | Question | State |
|---|---|---|
| R1 | Intercompany transactions | Revised. Two linked copies would duplicate shared invoices and settlements. Use shared identities with private organization records. Split orders by internal seller, linked to a lead order (R29). Preserve shipment source lines (D1). |
| R2 | Legacy retirements | [Unwritten-Legacy](data-model-review/Unwritten-Legacy.md) governs. Of 54 in A and B keep two. C retains seven, D retains all. Apply R13 and R25. |
| R3 | The package of the record convention's entities, now `mantle.party.communication` | Decided: a new `mantle.record` for `RecordLinkType`, `ConfidentialRecordType`, `RecordFollower`, `RecordContent` and the tag. `CommunicationEventRecord`, `WorkEffortRecord`, `RequestRecord` and `EmailMessageRecord` stay in their own entity's package. |
| R4 | Whether the one approval model has parallel rules, quorum, separate approvers and expiry | Decided: yes, in the base model. The subject's revision is one text field. |
| R5 | The ledger configuration keys as proposed, and whether those tables get `fromDate` and `thruDate` | Decided: as proposed, a sequenced id for the six and the natural key for the other six; no dates now. Rank by organization before specificity (K2). |
| R6 | An internal flag on `CommunicationEvent` for notes | Decided: an enumeration, `audienceEnumId` (internal, the customer, public), not a flag. The request read reports how cases mark an internal note today, so one field serves both. |
| R7 | Accounting retirements | Follow R2. Proposed safeguard. Keep `TaxAuthorityCategory` pending verification of its category lookup. |
| R8 | `PostingOperation`: Mantle's operation record under a general name, or the framework's `OperationResult` | Decided: one framework `OperationReceipt` in place of `OperationResult` and `ClientRequestRef`, keyed by a scoped operation key, with the user, a request hash, the result's entity and id, result JSON and a purge date. Every keyed create goes through it, in the framework and in Mantle (through `EntityLib.operation` and `complete`); `PostingOperation` keeps only posting's own facts. |
| R9 | Smaller ones, each with a proposal in its file: `PartyIdentification` to a sequenced id; a rate type; a dated `AccountingPolicy` for the accounting switches of `PartyAcctgPreference`; `GlAccountTypePartyDefault` wired in or commented out; `TestCarrierLabel` in the production model; `OrderRecurrence` and the other extensions; `allowSolicitation` derived from consent; party files in `RecordContent`; `CommunicationEvent` outside the organization rule; `operationKey` required on decisions | listed with the others in [section 12](#12-the-smaller-questions) |
| R10 | Dated associations | Revised. Current-only writers alone cannot rule out scheduling or as-of reads. K1 replaces the original natural-key list. |
| R11 | Forum mail | Decided: forum email and digests are `MessageDelivery` rows; bounces write `MessageSuppression`, which every sender checks; a member's stop is a `PartyConsent` row with a site scope and a purpose. Merge watch and email settings into `ForumPreference` with independent inheritance. Keep `ForumOutbox` for events. |
| R12 | The audience values | Decided: internal, external, public. External means the outside parties of the record (its customer, client or supplier, as its roles say). An empty value reads as internal. `RecordContent` carries the same field. |
| R13 | The legacy pay calculation: history only, kept as the record until a real localization exists, or removed | Decided 2026-12-12: kept as it is, all 14 entities and the service, until the new payroll has a real localization built from its tax tables. `PayrollAdjCalcParameter` therefore stays, out of group B of the unwritten list. |
| R14 | Approval requirements and inbox | Revised. In `mantle.approval` snapshot requested steps and decisions. Re-evaluate at action time, preserving valid decisions. A derived inbox cannot grant authority. See M5. |
| R15 | The engine's status check made aware of the flow, so a case workflow can be a `StatusFlow` | Revised December 13. An opt-in attribute on the entity definition names the `statusFlowId` field; with it only that flow's transitions count, an empty field means `Default`, and without it the check is as now. The flow is on `Request`, not on its type: today the organization's dated service request type, else its policy, chooses it when the case opens (`SupportCases.js:225`). The case workflow becomes a `StatusFlow` with labels and flags in extensions. |
| R16 | `WorkEffortAssoc` split: routing operation standards and recurrence instances as entities of their own | Decided: both split out. `RoutingOperationStandard` takes the ten routing fields and `sequenceNum` (not `lagDays`, which is a project dependency's), with a real id that `MethodReleaseItem` names and its predecessors as a join; `WorkEffortRecurrenceInstance` takes the recurrence instances. `WorkEffortAssoc` keeps links between work efforts (dependencies, sprints, milestones) under its sequenced id. |
| R17 | Smaller ones from batch 2, each with a proposal in its file: `WarrantyDecision` outside the approval model; a rule against approving your own production report; `Request.organizationPartyId` and `WorkEffort.organizationPartyId` empty for a confidential case or a person's own task; the organization on `AssetReceipt`, `AssetIssuance`, `AssetDetail`; legacy manufacturing BOM rows converted by the ETL or by a user; `ProductDimension` against `ProductUomDimension`; `PerformanceNote` and `ForumReviewNote` outside Q3; tags with an owner and a definition entity; `EventRegistrationPolicy` renamed an offer; `PlanSchedule`'s key; stopping the legacy tracking and `ContactListCommStatus` writes; a unique index for People's operation keys now or with R8; `payDate` to `payDay` | listed with the others in [section 12](#12-the-smaller-questions) |
| R18 | Membership and permission grants | Revised. Use period ids and stable seed ids. Earlier and future grants remain queryable. Keep `AuthzHistory` for changes. |
| R19 | A mark for an entity that is rebuilt, disposable or running state, and what it exempts from | Decided: two marks. `rebuilt`: the server can drop the table and fill it again from its source; exempt from migration and from the key rule (an upgrade may replace it under a new name). `runtime`: cluster and session state; exempt from migration only, its keys under the rule, since members on two versions share it. The lint and the compatibility check read both. |
| R20 | Locks and counters as the core read designs them: six leases and three row locks in `NamedLock`, the three schedule locks kept, `AccountAttempt` renamed `BucketCounter` with the day counters | Decided: as the core read designs it. `NamedLock`, modeled on `GitLease`, takes the six leases and the three row locks; `ServiceJobRunLock`, `ScreenScheduledLock` and `AlertRuleLock` stay with lease fields aligned; `AccountAttempt` becomes `BucketCounter` and takes the day counters; `VoiceAuthFailure` stays. |
| R21 | Audit support | Revised ordering. Carry named business identity through key changes and migrate each affected report with its writer. S8 delivered deletes and grouping. See F6. |
| R22 | agent-code: 49 entities, 82 extension fields and nine `AgentApproval` fields out until built | Follows Q6: out until built. No further decision. |
| R23 | Migration architecture | Revised. Additive startup cannot replace a primary key. Create a clean MR target and load it from an isolated Java snapshot. Isolate failed rows and dependencies, continue independent work and reconcile before cutover. See F5, F10 and §9. |
| R25 | Group E of the unwritten list (written, never read) | Decided: `WorkRequirementFulfillment` and `GlAccountTypePartyDefault` are retired (the write and the screen's fields removed, the entity commented out). `TrackingCodeVisit` and `TrackingCodeOrder` stay and keep being written. |
| R26 | One payment for orders of two internal sellers | Decided December 13: one shared payment. An application to the other seller's invoice posts due-to and due-from, and reverses as one. That seller has a `PaymentOrganization` and no `PaymentLeg`. See [Order](data-model-review/Order.md). |
| R27 | What stays on `Invoice.statusId` once each organization has its own record | Decided December 13: the shared lifecycle (draft, finalized, sent, acknowledged, cancelled). Receipt, approval, payment and write-off are on `InvoiceOrganization`. A supplier's bill is finalized on the header once received. See [Accounting](data-model-review/Accounting.md). |
| R28 | MR Moqui databases made before 0.1.0 | Decided December 13: disposable, cleaned and loaded again after a key change. No upgrade path and no import from them. |
| R29 | How the orders of one split are linked | Decided December 13: `OrderHeader.leadOrderId` names one order of the group, with no group entity. The lead has the customer's number and the shared payment (`Payment.isGroupPayment`). Cancelled, it stays the lead, and a shared payment is voided only when no order of the group needs it. See [Order](data-model-review/Order.md). |
| R30 | Capture of a payment shared by two sellers' orders | Decided December 13: the amount of each invoice where the gateway allows several captures, else in full at the first shipment with the rest as unapplied credit. |
| R31 | `LlmUsageDaily` and the planned `AgentHarnessUsageDaily` | Decided December 13, in place of #17's composite key: one table with an id and a unique hash of its dimensions. The rollup and the quotas leave harness rows alone. See [Framework-Comms](data-model-review/Framework-Comms.md). |
| R32 | CI states | Decided December 13: `StatusItem`s for pipeline runs, job runs and deployments, as merge requests have; a `statusCode` for steps and runners. |
| R33 | The leases kept on `GitRepository` and `EmailAccount` | Decided December 13: in `NamedLock`, with R20's. |
| R34 | REST paths that hold an old key | Decided December 13: they take the new id, with no fallback. Lists take the old fields as parameters, and the migration guide names each change. |
| R35 | Work's approval forms | Decided December 13: each as [Work, 3](data-model-review/Work.md#approvals-and-decisions-m5-q4) lists. Waivers, work center rates and resource bookings stay outside the model. |
| R36 | Small fields | Decided December 13: `AccountingCloseRun.closingAcctgTransIds` goes, `ProductFacility.lastCountDate` is read from the last posted count, and the `verifyCode*` fields of `PartyContactMech` stay. |
| R37 | Java databases that are not Postgres or MySQL | Decided December 13: copied to a Postgres staging database, which the import reads. |
| R38 | Retention of protected evidence | Decided December 14: each organization sets the years to keep per kind of evidence; none set means forever. A report lists the uses past their date and a permitted user releases them. Nothing is released on its own. |
| R39 | Paying a received bill nobody approved | Decided December 14: refused where the organization requires invoice approval. Where it does not, the payer is recorded as the approver, marked self-approved. |
| R40 | A production start override in the approval model (R35) | Decided December 14: one action by the supervisor, who names the person who asked. No request waits. An override of one's own start is refused unless `ProductionPolicy.allowSelfApproval` is Y. |
| R41 | Settling due-to and due-from | Decided December 14: one net payment per pair of organizations and currency, up to a date, in full or a chosen amount. The user needs the payment permission in both organizations. A report gives the balance by counterparty. |
| R42 | Where the port's switches on `PartyAcctgPreference` go | Decided December 14, in place of 3.4's split: the 13 accounting switches and `returnSettlementRequired` to the dated `AccountingPolicy` (`ReturnPolicy` has no organization-wide row); `orderConfirmationOnPlace`, `salesInvoiceFinalizedAtShip` and `salesCommercialRevisionOnly` to `SalesPolicy`; `kitCostFromComponents` to `WarehousePolicy`; the five document fields to a dated `DocumentPolicy`. They are read as of now. `invoiceApprovalRequired` and `allowAccountingSelfApproval` stay switches, which the approval kind reads. |
| R43 | Smaller ones of Steps 5 and 6 | Decided December 14: a bank line may match a capture of a payment that is only partly captured; a gateway that takes one capture captures the discounted total; a project client reads no order header or line directly; a credit hold's release and a standard cost's approval are approval kinds (M5); verifying imported evidence needs its own permission, is refused to whoever imported it, and records its proof; a Java price the price rules refuse is reported, not changed. |
| R24 | Smaller ones from batch 3, each with a proposal in its file: the git object id's width; the terminal entities keyed by `userId` (fault S1); key renames in the agent, LLM and maps entities; the running-state companions; Java's `moqui.a2a` and `moqui.llm` entities left behind; a rate type of `NUMERIC(28,12)`; `InstancePreference` widened; CI status as `StatusItem`s or codes; `Definition` renamed `ReportDefinition`; one push mirror mechanism; `EmailRule` conditions as rows; one call consent pair; a record registry for the framework | listed with the others in [section 12](#12-the-smaller-questions) |

## 11. Faults found on the way

Faults in what the code does today that the reads came across. They are not changes to the model and none is fixed
by this plan; they are kept here in one list, the security ones first, to be worked before the wider security review.
"Read" in the last column means the domain read reported it with the evidence shown and it was not checked again;
"checked" means the cited code was read a second time for this plan and says what the row says. None was reproduced
on a running server.

**Security and access**

| | Fault | Evidence | From | State |
|---|---|---|---|---|
| S1 | A host terminal session finds the OS account it runs as by the Moqui username alone (`TerminalOsAccount [username, fromDate]`), and a username can be edited. A user later given a username that had an OS account mapped runs host programs as that account; a renamed user loses the mapping and the shares. Proposed fix: key the terminal entities by `userId`. | `crates/moqui-host/src/term/host.rs:427-436`; `runtime/components/base/tools/screen/System/Security/UserAccount/UserAccountDetail.xml:209` | [Framework-Content](data-model-review/Framework-Content.md), 2 | Fixed Dec 12, 2026: the OS account, the shares and the recordings by the account's id; a renamed account keeps its OS account and one given its old username does not get it (`termws` run-as test). A running session still names its owner and shares by username for its life. |
| S2 | My Account shows the parties of a request every `RequestNote`, including the notes services write ("Sender not verified", "Held for review"), so a sender reads the note about themselves. | [Request](data-model-review/Request.md), 3 (audience) | Request | Fixed Dec 12, 2026: My Account's request page shows no notes; the party reads the comments (`MyAccountRecords`). |
| S3 | Self-approval is refused unevenly. Budget approval refuses only the budget's creator, not someone who edited the draft. In production, loss, downtime, overproduction, substitution, amendment, schedule override and staged release are approved on the permission `PRODUCTION_SUPERVISE` alone, by the person who reported them, in the same call. Of work's fourteen approval forms only the maintenance procedure refuses its author. | `service/mantle/other/Budgets.js:191-193`; `service/mantle/work/ProductionQuantities.js:594`; `work/ProductionChanges.js:315`, `:336` | Accounting 9; Work 3 | Fixed Dec 12, 2026: a budget's approval is refused to anyone who wrote its amounts (from the audit log); production's losses, overproduction, downtime, schedule overrides, substitutions and amendment reviews are refused to their requester unless the new `ProductionPolicy.allowSelfApproval` is Y (default N; in BOSS's production settings). Not covered: a staged release and a start override, which record no requester (`AccountingBudgets`, `ProductionQuantities`, `ProductionChanges`). |
| S4 | `BusinessDataset.fieldSeqIds` and `conditionSeqIds`, the list of a data document's fields and conditions that a dataset's steward may change, are `text-medium`: cut at 255 characters. | `runtime/components/base/framework/entity/ReportEntities.xml:46-49` | Framework-Content 6 | Fixed Dec 12, 2026 (second round): `text-long`. On Postgres every text field is `TEXT` already, so the cut was MySQL's and the others'; an existing MySQL database is changed by hand (Run-Deploy, the upgrade steps). |
| S5 | The forum and Marketing share no suppression: an address that hard-bounced or opted out on one is still mailed by the other. Decision R11 closes it. | [Marketing-Public](data-model-review/Marketing-Public.md), 3 | Marketing-Public | Fixed Dec 12, 2026 for bounces, the address's own failures: forum email checks the ledger's blocks of every organization, and the forum's third hard bounce writes one (`Outbox`, `InboundMail` in mr-pass). An opt-out stays per purpose by design; R11 moves forum mail into the ledger. |
| S6 | `GitDeployment.fetchTokenHash` is VARCHAR(63) for a 64-character hash. | [Framework-Content](data-model-review/Framework-Content.md) | Framework-Content | Fixed Dec 12, 2026 (second round): `text-medium`. On Postgres `text-short` is `VARCHAR(63)`, so storing the hash failed there; an existing database is changed by hand (Run-Deploy). No test writes the hash on Postgres. |
| S7 | A request's reporter is taken from any `Reporter` row, ended or not. | `service/mantle/request/RequestServices.xml:1373` | Request 9 | Fixed Dec 12, 2026 (second round): the reporter in effect now (`SupportCases`). |
| S8 | The entity audit log does not log deletes, and nothing ties the field rows of one update together. | [Framework-Core](data-model-review/Framework-Core.md), the audit log | Framework-Core | Fixed Dec 12, 2026 (third round): F6 in part. A delete logs each audited field it held (`changeOperation` delete), the rows of one write share a `changeId` and a `changedDate`, and `(changedEntityName, pkSecondaryValue)` is indexed. An association's side fields get `enable-audit-log="create"` when K1 gives it an id. |
| S9 | `ChatUserBlock` and `XmppBlockedJid` do not read each other: a block made in one client does not hold in the other. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Fixed Dec 12, 2026 (third round): one list. A JID of this server's user is a `ChatUserBlock` (XmppJids.js maps it), the chat blocks are on the XMPP list, `XmppBlockedJid` keeps other servers' JIDs only, and a change is pushed so open sessions read the list again. |

**Retry and concurrency findings before the fixes listed below**

| | Fault | Evidence | From | State |
|---|---|---|---|---|
| T1 | `ExpenseClaim` creation: two first calls with one key make two invoices and two claims. | `service/mantle/humanres/Expense.js:260-265` | People 3.6 | Fixed Dec 12, 2026: a unique index on the key and its creator (`ExpenseClaims`, two parallel calls). |
| T2 | `PeopleCase` creation: two creates with one key both pass the read. | `service/mantle/request/PeopleCases.js:420-425` | Request 3 | Fixed Dec 12, 2026: the filer's party locked, then the key read again, as a leave request does. |
| T3 | `PaymentReview`: "a key another review used" is a count with no lock or index; two reviews confirmed at once under one client key both pass. | `service/mantle/account/PaymentServices.xml:2953-2958` | Accounting 3.6 | Fixed Dec 12, 2026: the key is unique on the review (`AccountingSettlementConcurrency`, two reviews in parallel). |
| T4 | The operation keys of `MaintenanceWorkOrder`, `WorkEffortProcessPolicy`, `WorkEffortCheck`, `WorkEffortExecutionAmendment` and `MaintenanceSchedule`; a covering lock was traced for the first two only. | [Work](data-model-review/Work.md), 3 (operation keys) | Work | Fixed Dec 12, 2026: unique indexes on the five keys (each is on one row). |
| T5 | `DeviceCredential.operationKey` and `RecoveryAction.idempotencyKey`. | [Framework-Core](data-model-review/Framework-Core.md), the operation record | Framework-Core | Fixed Dec 12, 2026: unique indexes; a racing recovery action answers the first row. |
| T6 | People's creates in general use a find by key and user with no unique index. | People 3.6 | People | Fixed Dec 12, 2026 for `EmployeeAdvance` (a unique index) and `EmploymentChange` (the employment locked, then the key read again). The People rows the read left unchecked were not reviewed. |
| T7 | `EmailRule.matchedCount` loses counts when two runs of the rules overlap. | [Framework-Content](data-model-review/Framework-Content.md), 6 | Framework-Content | Fixed Dec 12, 2026 (third round): `EmailRuleUse [emailRuleId]` (D4), counted under a lock of the rule's row; `EmailRule.matchedCount` commented out. |
| T8 | `CallSession.idempotencyKey` is found then created with no lock or unique index: two starts can race. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Fixed Dec 12, 2026: the index is unique. |
| T9 | `AgentCodeEffect` and `AgentPushDelivery` claim rows by an update-all compare-and-set, the form a comment at `chat_bridge.rs:1547` says two members can both pass. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Fixed Dec 12, 2026: both claim by a locked read and check in a transaction of their own. |

**Wrong or dead behavior**

| | Fault | Evidence | From | State |
|---|---|---|---|---|
| B1 | The product account lookups find `ProductGlAccount` and `ProductCategoryGlAccount` by product or category and organization only and take the first row, ignoring `glAccountTypeEnumId`, which is in the key: two rows of different account types give an arbitrary account. Moqui Java does the same. | `service/mantle/ledger/InvoiceAutoPostServices.xml:678-691` | Accounting 9 | Fixed Dec 12, 2026: a product's or category's row of the item type's account type only, the product's before its categories', the organization's before its parents' (`ProductAccountMapping`). |
| B2 | `GlAccountTypePartyDefault` is written by the posting defaults screen and read by no posting: a per-party account a user sets has no effect. | `service/mantle/ledger/AccountingSetup.js:93` | Accounting 9 | Fixed Dec 12, 2026 (third round): retired (R25): the mapping kind, the merge entry and the entity (commented out). |
| B3 | The forum integration reads `ProductStoreProduct` with a find-one by store and product alone, which is not its key. | `service/mantle/forum/ForumIntegration.js:395-398` | Product 2 | Fixed Dec 12, 2026 (second round): a row of the store and product not ended (`Integrations` in mr-pass). |
| B4 | Carrier rating and checkout read shipping weight from `ProductDimension`, marked to be deprecated, while the catalog services write `ProductUomDimension`. | `service/mantle/shipment/ShipmentServices.xml:1944`, `:1949`; `shipment/CarrierServices.xml:1043` | Product 4 | Fixed Dec 12, 2026: one reader (`ProductWeights.js`) reads the catalog's `ProductUomDimension` and falls back to `ProductDimension`; Marble's legacy form and the demo rows are left to the model work (`StoreShippingRates`). |
| B5 | `create#Request` with one party as customer and client writes one `RequestParty` key twice. | [Request](data-model-review/Request.md), 9 | Request | Fixed Dec 12, 2026 (second round): one Customer row when the client is the customer (`SupportCases`). |
| B6 | `AssetBookEvent.operationKey` is a 40-character column and the service accepts a key of 255. | `service/mantle/ledger/AssetBooks.js:243` | Product 3 | Fixed Dec 12, 2026 (second round): the service refuses a key over 40 characters, the column's and the posting receipt's limit (`AccountingValuation`). |
| B7 | `PartySetting.settingValue` (255 characters) holds JSON objects for the project settings. | [Party](data-model-review/Party.md), 3 (policies) | Party | Fixed Dec 12, 2026 (third round): `ProjectPolicy` (M4, dated, typed columns) and `ProjectWorkItemTypeIcon` in place of the eight PartySettings; the settings keep their names and keys (ProjectPolicy.js), so the project fallback and the services' shapes are unchanged. `WorkEffortSetting`'s record ids (#29's other half) wait for the model work. |
| B8 | Git object ids are `text-short` (63 characters) and a key part; a SHA-256 id is 64. No SHA-256 repository is stored today, and a key's type cannot change after the release. | `runtime/components/base/framework/entity/ResourceEntities.xml:193` | Framework-Content 9 | Fixed Dec 12, 2026 (third round): every git object id is `text-medium`, the four key parts among them; upgrade SQL in Run-Deploy. |
| B9 | Two push mirror mechanisms exist, both new. | [Framework-Content](data-model-review/Framework-Content.md), 9 | Framework-Content | Fixed Dec 12, 2026 (third round): `push#GitMirror` and its four `GitRepository` fields removed; `GitRepositoryMirror` is the one mechanism, its SSH push now covered end to end by the host's git hosting test. |
| B10 | `UserLoginHistory`'s writer works around its date key: it skips a second row within a minute and on a taken key writes again a millisecond later. The sequenced id of K1 removes the need. | `crates/moqui-core/src/user/login.rs:644-667` | Framework-Core 2 | Fixed Dec 12, 2026 (third round): `UserLoginHistory [userLoginHistoryId]` (K1); the key-collision retry and the per-user distinct dates removed, the one-a-minute rate kept. |
| B11 | Projects reads the `StatusUpdate` and `Message` event types the opposite way from cases when deciding what a client sees. | [Request](data-model-review/Request.md), 3 (audience) | Request | Read again Dec 12: not a leak. A client sees a status update posted for the client and messages its organization is a party to; the different reading of the types is closed by the audience field (R6, R12). |
| B12 | A framework crate writes `TerminalSession` fields that only the optional agent-code component defines. | `crates/moqui-host/src/term/audit.rs:106-124` | Framework-Comms 9 | Fixed Dec 12, 2026 (third round): not a missing definition: `TerminalSession` defines the seven fields itself, and agent-code's extension defined them again with narrower types (`clientTerminalId` as `id`), which an extension applies. The extension is removed, and the model load now warns when an extension changes a field's type. |
| B13 | `SmsSendCount.counterKey` is 40 characters and holds a prefix plus an id. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Fixed Dec 12, 2026 (third round): `counterKey` is `id-long` (`room:` keys too). |
| B14 | Reading a receipt keeps its extracted text by the content row's id, so when the receipt file is replaced in place the proposed values can come from the old file, until the text is cleaned up after about a day. Proposed fix: the key includes the file's hash or version. | `service/mantle/humanres/Expense.js:510`; `crates/moqui-core/src/script/host/files.rs:850-860` | The content hash (12, #53) | Fixed Dec 12, 2026: the text is kept by the file's SHA-256 (`ExpenseClaims`, a receipt replaced in place). |
| B15 | An approved purchase agreement's PDF ("as approved") is stored in the agreement's own folder with nothing marking it as kept, so the user who stored it, or one who may change the agreement's files, can write a new version over it. Issued invoices are guarded; order, confirmation and quote PDFs are outside the order's folder, so this path does not reach them. Proposed fix: `isImmutable` on the row, with M1; until then an `AcntApprovedVersion` file refused in `check#RecordDrivePath` and `RecordTrash.js`. | `service/mantle/party/PurchaseAgreements.js:1054-1072`; `mr-boss/service/ironstone/shared/RecordFilesServices.xml:714-721` | The content hash (12, #53) | Fixed Dec 12, 2026: one rule for the files that are kept (`RecordTrash.js`, `kept`) refuses a new version, a restore and a removal, and Mantle's `update#AgreementContent` refuses the approved PDF and a document retyped as one (`RecordFiles`, `ContentRecords`). A posted payment's files had the same gap, a new version taken though they are kept as issued, and are under the same rule (`AccountingPaymentFiles`). `isImmutable` on the row still comes with M1. |

## 12. The smaller questions

The questions the reads raised that are not in the decision tables above, each with its read's proposal. "Rec." is
this plan's recommendation where it adds to or differs from the read's. The detail and evidence are in the domain
file named.

The December 12 review accepted the recommendations for 1–52. The updated rows reflect the December 13
review. The grouping and policy keys in #17 are settled. See M1, D1 and M7 for evidence, scope and retries.

**Keys and entities**

| | Domain | Question | Proposal |
|---|---|---|---|
| 1 | Party, Product | Identification: `PartyIdentification`, `AssetIdentification`, and `ProductIdentification` with `ProductOtherIdentification` as one entity | A sequenced id for each; legacy keys, so an ETL row each |
| 2 | Order | Recurrence, templates, acknowledgments and labels | Extract `OrderRecurrence` and `ShipmentPackageLabel` per issuance. Keep the generated occurrence date and template fields on `OrderHeader`, and current acknowledgment on `OrderPart`. |
| 3 | Product | `InventoryCount` as an extension for the 22 count fields of `PhysicalInventory` | Yes |
| 4 | Work | `WorkEffortProcessPolicy` as an extension keyed by `workEffortId` (it never gets a second row) | Yes |
| 5 | Work | `EventRegistrationPolicy` is an offer with a lifecycle, not a policy | Renamed `EventRegistrationOffer`, its key `eventRegistrationOfferId` |
| 6 | Request | `PlanSchedule [organizationPartyId]`, one schedule per organization | Rec.: a sequenced id with the organization as a field, so a second schedule for another set of facilities is possible later |
| 7 | Request | `RequirementOrderItem` carries two meanings | As the file says |
| 8 | People | `EmploymentChangePay` as an extension for the four salary fields of a change | Yes: they have their own read rule |
| 9 | People | `EmploymentLeave` | Kept as history, with a sequenced id |
| 10 | Marketing | `ContactListEmail`, a list's templates by type and date | Moved onto `ContactListPolicy`, with a field for each of the four template types, the wiki category, and a switch for "unsubscribing needs confirmation", which today is the presence of a row |
| 11 | Content | `ResourceFavorite` and `ResourceTagMember` (a path in the key, replaced by an id and a unique hash of the path); `EmailMessageRemote` for `EmailMessage`'s three IMAP fields; `ReportSchedule [screenScheduledId]` for the seven fields added to `ScreenScheduled` | Sequenced ids; the two extensions |
| 12 | Content | Git object ids are 63 characters and a key part; SHA-256 needs 64 | A wider type now, since a key's type cannot change (fault B8) |
| 13 | Content | The terminal entities keyed by a username that can be edited | Keyed by `userId` (fault S1) |
| 14 | Content | `Definition` and the report entities' names (`changedBy`, `lastEvaluated`, `firstPending`) | `ReportDefinition`, with the field renames in the file |
| 15 | Comms | Key names in `moqui.agent`, `moqui.llm`, `moqui.maps` (`runId` in 169 files, `clientId`, `endpointId`, `shareId`, `importId`); `approvalId` collides with Mantle's `Approval` | Renamed for the entity, as K3 says; the largest single rename in the framework |
| 16 | Comms | Running state on cached and configuration rows | Companions `AgentTriggerState`, `MeshRadioState`, `MapLayerSource`, `MapOverlayTiles` and six small ones |
| 17 | Comms | Usage, policy order and chat | Usage: R31. Preserve the unique policy order (see Framework-Comms §2.3). Give each policy rule a sequenced id. Hash the direct key under a unique index and add `ChatEventRecord`. |
| 18 | Comms | `LocationTrailPoint [shareId, observedDate]` | Keeps its key: the write is an upsert on the time by design |
| 19 | Comms | The two call consent pairs (recording, transcript), one shape | One `CallNoticeConsent` with its history |
| 20 | Comms | `AgentCodeThread [conversationId]` as an extension, against agent-code's "extend, do not fork" | Decided with agent-code when it is built |

**Fields, types and rules**

| | Domain | Question | Proposal |
|---|---|---|---|
| 21 | Accounting, Core | The exchange rate and conversion factor type | A rate type of `NUMERIC(28,12)` (what the Rust decimal holds) on `Invoice`, `Payment`, `AcctgTrans`, `Asset`, `CurrencyRateProposal`; the legacy float `UomConversion.conversionFactor` with it, an ETL row |
| 22 | Accounting | `PartyAcctgPreference`'s 23 new switches | A dated `AccountingPolicy` for the 13 that are accounting's; the 10 of other domains to their own policies |
| 23 | Core | `InstancePreference.preferenceValue` is 255 characters | Widened to `text-very-long` now (the agent-code values are that type already), so `AgentCodeSetting`, `DevAideSetting` and `AgentCodePolicy` can become its rows |
| 24 | Party | Content and trash | Keep the fields in M1 and typed references for restore. Remove the JSON copy only after covering specialized rows too. |
| 25 | Party | A party's uploaded files | Into `RecordContent`; `PartyContent` keeps only the typed slots |
| 26 | Party | `PartyContactMech.allowSolicitation`, a third answer to "may we send" | Derived from `PartyConsent` only; the ETL writes consent rows |
| 27 | Order, Accounting, Product | Where `organizationPartyId` goes beyond the headers | `StoreCartAccess`, `StoreCheckout` and the child rows of orders and shipments named in the order file; `Budget`, `TaxStatement`; `AssetReceipt`, `AssetIssuance`, `AssetDetail` (an asset's owner changes when it is sold) |
| 28 | Party, Work, Request | Where the organization is empty by rule | `CommunicationEvent` is outside the rule; `WorkEffort` for a person's own task or event; `Request` for a confidential case, and "set once" in place of "set when made". The `OrgInternal` role rows stop being written where the field replaces them |
| 29 | Work | `WorkEffortSetting` and `PartySetting` values that hold JSON, party ids and record ids | Typed fields on the project's policy; a setting value stays a scalar (fault B7) |
| 30 | People | `payDate` on the new payroll entities is a day | `payDay`; the legacy pair keeps `payDate` |
| 31 | Marketing, Content, Comms | The string class fields: about 75 in the forum, public and Smithy entities, the CI `statusId`s, the LLM engine's closed sets | As each file's table classes them: a lifecycle to a `StatusItem`, a value a user sees to an enumeration, a closed set the code owns to a `*Code`. Rec.: where a file gives two answers, a `*Code` |
| 32 | Marketing | `ForumPostState.visibility` | Split into a status and the event's `audienceEnumId` (R12) |
| 33 | Content | `EmailRule.conditionsJson` and `actionsJson` hold ids | Rows, as `ServiceAssignmentCondition` |
| 34 | Comms | Queue field names (`leaseExpiresDate`, `lastErrorText` in 56 files, `failText`, `nextTryDate`) | Renamed to the one set of Q8 |
| 35 | Core | `moqui.test` entities | Outside what the compatibility check binds |
| 53 | Party, Accounting, Order, Work | File evidence | Preserve the exact version used for the applicable retention period. Use the SHA-256 of raw bytes on verified versions. Extend this to `OrderContent` and preserve the meaning of `WorkEffortContent.contentChecksum` on rename. See M1. |

**Reuse and behavior**

| | Domain | Question | Proposal |
|---|---|---|---|
| 36 | Request | Warranty exception approval | Retain ordinary assessments. Require separation by default for goodwill and coverage overrides, configurable per organization (M5). |
| 37 | Order | `ReturnAuthorizationDecision`: three of six values are events of the return | The approval values to the approval model; the events stay with the return |
| 38 | People, Marketing | `PerformanceNote` (the author alone reads it) and `ForumReviewNote` | Stay entities, outside Q3 |
| 39 | Work, Accounting | Self-approval in production and budgets (fault S3) | Closed by the approval model's contributor rule when those forms move to it |
| 40 | Request | Tags: today a global enumeration nobody can add to | The record tag of `mantle.record` gets a definition entity with an owner organization |
| 41 | Party | `FormInvitation` and `UserInvitation` send outside `MessageDelivery` | Through it |
| 42 | Party | The party search document indexes `PartyNote` text | It indexes the party's note events once notes are events |
| 43 | Product | Product dimensions after B4 | Use `ProductUomDimension`. Convert and reconcile legacy rows, move Marble and demo data, then retire both legacy definitions and the fallback. |
| 44 | Product | Legacy manufacturing BOM rows in `ProductAssoc` | Rec.: the ETL converts the rows that convert cleanly; the per-product action stays for the ones with issues |
| 45 | Product, Marketing | `ProductCatalogOperation` (a batch with items) and the forum's receipt (scoped by actor and action, and by site) | Extensions of the `OperationReceipt` of R8, whose key takes a scope |
| 46 | Marketing | The "As of" field of the segment previews, already approximate | Kept and labeled as an approximation |
| 47 | Marketing | `ContactListCommStatus`, still written beside `CampaignRecipient` | The writes stop |
| 48 | Marketing | A campaign's organization kept as a field and as a party role | The field alone |
| 49 | Marketing, Comms | Record types whose visibility is a site's, not an organization's; and a registry for the framework, so `ChatRoom` and `AgentConversation` name a registered type | The registry admits a site rule. Rec.: no framework registry before the release; the framework's pair of fields takes the same names |
| 50 | Order | `TestCarrierLabel`, a test double's table in every database | Kept: the demo's carrier depends on it |
| 51 | Content | Two push mirror mechanisms, both new (fault B9) | One |
| 52 | Comms | Java's 15 `moqui.a2a` and `moqui.llm` entities, which the migration guide does not name | Left behind, except `LlmSkill` and `LlmLesson`, converted |

## Appendix

### Date in the key, by class

This is the first pass's classification of 115 entities. Use [K1](#k1-a-date-in-the-key-115-entities-79-legacy-36-new)
and each domain's §2 and §7 for the target. The list includes reclassified settings and events, retained payroll
rows, retirements and already changed keys such as terminal access and login history.

**Check dates outside primary keys as well.** For example, [Marketing-Public](data-model-review/Marketing-Public.md)
uses period ids for `MarketSegmentParty` because segment previews query past membership. The two
current-state candidates in K1 refer only to the original 32. Test other natural keys with dates independently.

| Business match | Constraint and access path to verify | Example |
|---|---|---|
| User, group and grant scope | Serialize conflicting periods for the same grant. Index by user and group, and group and permission, with validity. | Seed override, SSO login and scheduled return |
| Record, party and role or purpose | Preserve simultaneous roles. Constrain the full exclusive scope separately when only one holder is allowed. Index both the record lookup and the reverse party lookup where used. | A to B to A counts as three assignments |
| Product and typed link | Keep role, store and feature dimensions required by each match. Index the pricing or catalog lookup by parent and validity. | A future priority and a historical price |
| Policy and scope | Preserve simultaneous matching rules where allowed. Index the effective scope and resolve tied precedence explicitly. | Parallel approval steps and dated templates |
| Events, settings and occurrence keys | Keep the occurrence unique where it defines the fact. Allow distinct events at the same time. | A schedule retry versus two meter readings |

Include each actual key order and overlap rule in the mapping set. Prove them with the domain cases and
query plans before settling the indexes.

**Dated association, legacy (58).** `BillingAccountParty`, `FinancialAccountParty`, `FacilityContactMech`,
`FacilityGroupMember`, `FacilityParty`, `EmploymentBenefit`, `EmplClassResponsibility`, `EmplPositionClassParty`,
`EmplPositionClassSkill`, `EmplPositionParty`, `EmplPositionResponsibility`, `PayrollAdjCalcParameter`,
`PayrollGarnishMinWage`, `GlAccountCategoryMember`, `GlAccountParty`, `GlBudgetXref`, `MarketingCampaignParty`,
`ContactListEmail`, `ContactListParty`, `MarketInterest`, `TrackingCodeVisit`, `TaxAuthorityAssoc`,
`TaxAuthorityParty`, `PartyClassificationAppl`, `PartyGeoPoint`, `PartyContactMech`, `ProductAssoc`, `ProductParty`,
`ProductWorkEffort`, `AssetPartyAssignment`, `AssetStandardCost`, `ProductCategoryMember`, `ProductCategoryParty`,
`ProductCategoryRollup`, `ProductCategoryFeatGrpAppl`, `ProductFeatureAppl`, `ProductFeatureGroupAppl`,
`ProductStoreCategory`, `ProductStoreEmail`, `ProductStoreFacility`, `ProductStoreGroupMember`,
`ProductStoreGroupParty`, `ProductStoreParty`, `ProductStoreProduct`, `ProductStoreSetting`,
`ProductSubscriptionResource`, `RequestParty`, `RequirementParty`, `SalesOpportunityParty`, `PartyCarrierAccount`,
`WorkEffortAssetAssign`, `WorkEffortAssoc`, `WorkEffortContactMech`, `WorkEffortParty`, `WorkEffortProduct`,
`ScreenPathAlias`, `UserGroupMember`, `UserGroupPermission`.

**Dated association, new (13).** `FacilityFeature`, `ReturnParty`, `ContactBookParty`, `ProductPriceListParty`,
`RequestTag`, `SalesLeadSourceBinding`, `SupplierScorecardCriterion`, `ProductionReason`, `WorkEffortGitRepository`,
`AgentPresenterDirector`, `EmailAccountUser`, `PhoneNumberUser`, `TerminalSessionShare`.

**Dated settings row (2 legacy, 17 new).** `EmploymentSalary`, `PayGradeSalary`; `WarehousePolicy`,
`ContactListPolicy`, `MarketingPageSpace`, `MarketSegmentFilter`, `PurchasePolicy`, `SupplierScorecardPolicy`,
`ProductCatalogSetting`, `ProductPricingSetting`, `ProductVariantSetting`, `PublicSiteNavigationVersion`,
`WorkEffortProcessPolicy`, `WorkEffortStepPolicy`, `MaintenancePolicy`, `MaintenanceScheduleTerm`,
`MaintenanceTeamDefaults`, `ProductionPolicy`, `TerminalOsAccount`.

**Event keyed by its time (19 legacy, 2 new).** `FacilityNote`, `MarketingCampaignNote`, `OrderNote`, `PartyNote`,
`RequestNote`, `WorkEffortNote`, `OrderDecision`, `OrderDecisionReason`, `PartyBadgeScan`, `PartyDimension`,
`AssetMaintenanceContent`, `AssetMeter`, `SubscriptionDelivery`, `EmploymentPayHistory`, `EmploymentLeave`,
`EntitySyncHistory`, `UserLoginHistory`, `UserPasswordHistory`, `SystemMessageError`; `DeployedComponentHistory`,
`LocationTrailPoint`.

**Period as identity (4 new).** `InvoiceScheduleOccurrence`, `MapProviderDayCount`, `LlmUsageDaily`,
`AgentHarnessUsageDaily`.

### Shared key names

Single-key names that are the key of unrelated entities (an extension keyed by its parent is left out):
`deliveryId` (8), `importId` (4), `previewId` (4), `tokenHash` (4), `requestId` (3), `shareId` (3), `runId` (3),
`artifactId` (3), `datasetId` (3), `targetId` (3), `actionId` (3), `invitationId` (3), `projectionId` (3),
`providerKey` (3), `operationKey` (3), `lockKey` (3), and of two each: `assetId`, `subscriptionId`, `fulfillmentId`,
`jobRunId`, `projectId`, `transferId`, `profileId`, `recordingId`, `linkId`, `pairingCodeId`, `settingName`,
`messageId`, `handoffId`, `endpointId`, `clientId`, `grantId`, `auditId`, `environmentId`, `reservationId`,
`adapterKey`, `themeId`, `keyId`, `occurrenceId`, `tagId`, `outboxId`, `responseId`, `redirectId`. Those that collide
with a legacy entity's key, which keeps its name: `requestId` (`Request`), `assetId` (`Asset`), `subscriptionId`
(`Subscription`), `deliveryId` (`Delivery`), `fulfillmentId` (`GiftCardFulfillment`), `jobRunId` (`ServiceJobRun`).

### How the numbers were made

A script parsed every `entity`, `extend-entity` and `view-entity` of both trees (test and template definitions left
out), applied the extensions, and counted. "Named in code" is the number of times an entity's short or full name
appears as a word in the services, screens, scripts, templates and Rust sources of the framework and the components,
the entity definitions, data and tests left out: a measure of how much a change touches, not an exact reference
count, and a zero is a candidate to check, not a proof.
