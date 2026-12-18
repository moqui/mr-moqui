# Data model review 2: what settles before 0.1.0

Archived 2026-12-18, built through step 7. What it leaves is in [Remaining-Work](../Remaining-Work.md#data-model-before-010)
(the review of relationships and foreign keys, MySQL's lock waits), [Future-Plans](../Future-Plans.md#data-model) (the edit
checks of groups 3 to 6) and [Testing-Needed](../Testing-Needed.md#java-import) (the import on real data).

A second review, of 2026-12-18, raised 25 points after [Data-Model-Review](Data-Model-Review.md) was archived. Each
was checked against the code that day and gone over with the user. After 0.1.0 a key, a name, a type, a unique index or a
foreign key cannot change ([Build-Test](../../docs/Build-Test.md#changing-the-model-after-010)), so what freezes is settled
here. Databases made before 0.1.0 are disposable (R28): nothing migrates in place, but the Java import sets follow each
change.

## Status

| Step | State |
|---|---|
| 0. Plan record and sweep | Done: [what was not built](Data-Model-Review2-Sweep.md), with what the user decided of it |
| 1. PostgreSQL types, collation and indexes | Built December 18, with the retirement path of step 2 |
| 2. Framework model | Built December 18 |
| 3. Extensions (K5) | Built December 18 |
| 4. Mantle fields | Built December 18 |
| 5. The sweep: shapes, lifecycles, the listed names | Built December 18 |
| 6. Finds and locking | Finds built and the locking convention written December 18; of the [edits with no check](#edits-with-no-check), groups 1 and 2 are built |
| 7. Close | Built December 18: regression suites, lints, import evidence, the changed acceptance specs, and every data file on both databases |

## Decisions


| # | Decision |
|---|---|
| 1, 2, 12, 13 | Build everything the archived domain files decided, after a sweep for other decided items not built |
| 3 | `Invoice.dueDate` and `Payment.dueDate` become `date`. `invoiceDate`, `effectiveDate` and the other due times stay |
| 4 | Unique indexes get a nulls-are-equal option, used on `PMT_LEG_ROLE` |
| 5 | `SubscriptionRequest` unique on (`requestKey`, `contactListId`). The other three keys stay and their descriptions say why |
| 6 | Payroll: a child row per tax basis |
| 7, 8 | `changedDate` index; purge jobs for the audit log and Visit, keeping everything by default. No key changes |
| 9 | Nothing: fixed December 16 (`pkValue` is `text-short`, with a lint test) |
| 10 | Remove `CreditCard.cardNumberLookupHash` and `CC_NUMBER_LOOKUP` |
| 11 | Not chosen: Visit coordinates stay text |
| 14 | `moqui.test.*` leaves the shipped model with its dependents. `TestCarrierLabel` stays |
| 15, 16, 17 | On PostgreSQL `date-time` is TIMESTAMPTZ and `number-integer` is BIGINT. JSON stays TEXT. MySQL is unchanged |
| 18 | "Latest" finds order by a date first. No padding, no UUID change |
| 19 | `id` and `id-long` columns get `COLLATE "C"` on PostgreSQL |
| 20, 21, 22 | All built: richer indexes, no redundant foreign key indexes, online DDL at startup |
| 23 | Correct wrong `use` labels; the lint refuses new foreign keys to or from a short list of log tables. No groups |
| 24 | Document the locking convention, then audit user-edited documents |
| 25 | Retirement path documented and enforced by compat-check |

**What building showed.** Item 20: `gin` is not offered. No column type of the model has a GIN operator class (JSON is
text, a full-text field has its index already), so one could only fail. A partial index on `thruDate` `is-null` serves a
find that asks for exactly that, not `date-filter`.

A foreign key's own index returned rows in the order they were written. Where another index covers it now, an unordered
find can return them in another order: one spec depended on it. Step 6 looks for services that take the first row of an
unordered find. Item 7: about 60 application services read `EntityAuditLog` as data (status history, who submitted, stock
at a date, separation of duties), so its purge takes only the entities an administrator names, and none by default.

Item 23: the labels were right. `nontransactional` is documented to include master data, so `Employment` and `ContactMech`
have it rightly; what was missing was `use="logging"`, which the real logs now have (`EntityAuditLog`, `Visit`, `LlmCall`,
`ServiceJobRun`, `SecretAccessLog`, `DatabaseAudit`, `ArtifactAuthzFailure`, `UserLoginHistory`), and the lint goes by it. Item 7:
a table partitioned by time in the database, its key wider than the model's, works with the model unchanged
([Run-Deploy](../../docs/Run-Deploy.md#logs-that-grow)), so no key needed a date.

Step 3: the extensions are read with their work effort or request in one view (`WorkEffortAndMethod`,
`WorkEffortAndProduction`, `RequestAndOrderChange`, `RequestItemAndOrderChange`) and written through one module each
(`WorkMethods.js`, `RunRecords.js`, `OrderChangeRecords.js`), which map the names the services take. An entity update ignores a
name that is no field, so a write left on the old entity is silent: look for them by structure, not by line. The rule
that gives an order change its order's seller moved with `orderId` to an entity rule of `OrderChangeRequest`.

`moqui test` databases no longer wait for the disk (`scratch-cluster` in the cluster directory, written only by the
scratch runtime): twelve workers restored their databases in seconds where sixteen had taken 325.

Step 4: a service that takes `auto-parameters` of an entity loses a field with it, silently (BOM features); after each
move every find, view, document and auto-parameter of the entity was checked by a script, which found six finds left
behind by step 3. A `date` field reads in a script as midnight UTC, so formatting it in a zone west of it shows the day
before: due days go through `calendarDateText`. A due day is due all day, and "due within N days" counts days.
`SupplierPortalResponse` needed no state at all. The import takes a due time's day in the zone of the source's database.

Step 5: a delivery is written in its own transaction, so a foreign key to a consent its caller has not committed fails:
its consent references are `one-nofk`. The same holds for any row written apart from what it names. An empty list of
agents means every agent, so a client limited to agents keeps that limit as a flag (`limitAgents`) beside its rows: one
limited to no agent was let in to all of them before. A deployment and a run keep one decision
(`decidedByUserId`, `decidedDate`, `decisionNote`); who approved or refused is read from the status. The forum's and the
public site's rows name their target by entity and id; the words the services take and answer are mapped in one place
(`ForumRecords.js`). A grant that an import made is a kind of its own, unique beside staff's own grant, and answers as
staff's. An id whose record is not in the model gets no relationship: `billingAccountId`, `productParameterSetId`,
`paymentFraudEvidenceId`, and codes typed `id`. The relationships were added where the sweep listed them (accounting, order
and party, and the framework entities named there); about 1,300 ids elsewhere have none, which the lint lists for review.
Adding a `one-nofk` to one of those later is safe; a foreign key is not.

Step 6: most finds of the newest row already sorted by a date. About 40 did not and do now. Two still sort by the id alone
on purpose: the asset whose cost a found one takes (a moved asset keeps its received date), and secondary sequences. The
first row of an unordered find is now the first by key: `rows` and `rowsIn` of the script library order by the primary key
through a new `orderByKey()` of a find, which costs about a microsecond (reading the entity's definition from a script for
it cost over a millisecond). That showed a fault: a case took any of its mails as the one it came by; it takes the
earliest now.

Step 7: the whole model and every data file load on PostgreSQL 18 and MySQL 8.4. PostgreSQL's `text-medium` has no bound, so
MySQL alone showed five seed values longer than their fields: two patterns of services are two rows each now, and
`pkText`, `operatorNote`, `idempotencyNote`, `effectsNote` and a job's description are `text-long`. The entity lint refuses
such a seed value (`seed-text-too-long`).

**What the check corrected in the review.** Item 5: a subscription request writes one row per topic with the same
`requestKey`, a file can be staged again under the same `importKey`, a suppression has a row per period, and a repeated
`CampaignCost` is answered by its operation receipt. Item 7: the engine creates only missing tables, so an operator may be
able to partition one whose key in the database is wider than the model's (step 2 tests it). Item 14: the shipped user of the
`moqui.test` entities is the Speed Test screen, not the load tool. Item 25: four fields of the shipped model are deprecated, not 15.

## Edits with no check

Item 24's audit of December 18: of 976 services that update, store, save or set a record, 283 compare a revision or a
stamp. Most of the others do not need to: they write one field, replace a dated row, or set a preference of the caller's
own. What is left is the forms that save many fields of a record two people may have open. None of this freezes: the
parameter is an addition, at any time.

| Group | Edit services | What a lost edit costs |
|---|---|---|
| 1. Orders, shipments and returns | `update#OrderPart`, `update#PurchaseOrder`, `store#PurchaseOrderItem`, `update#ShipmentAndRouteSegment`, `update#ReturnItem`, `store#QuoteRequest`, `store#SupplierQuote`, `store#PurchaseAgreement`, `store#AgreementItem` | A price, date, address or quantity goes back to the older one, and is bought, shipped or paid |
| 2. Books not yet posted | `update#AcctgTrans`, `update#GlJournal`, `store#BudgetItem`, `update#RateAmount`, `update#PaymentMethodMutable` | A wrong entry, found at the review or not |
| 3. People and parties | `update#PartyDetail`, `update#Account`, `update#Contact`, `update#Employment`, `store#SupplierProfile` | A name, term or identifier goes back; the audit log has it |
| 4. Work and requests | `update#Task`, `update#Project`, `save#ProjectGeneral`, `update#Milestone`, `update#Request`, `update#MyRequest`, `update#ProjectRequest` | A description or an estimate goes back |
| 5. Assets and places | `update#Asset`, `update#Facility`, `update#FacilityCertification`, `store#WorkCenter` | As 3 |
| 6. Service settings | `save#ServiceQueue`, `save#CaseTemplate`, `save#AssignmentRule`, `store#CallQueue`, `store#VoiceTrunk`, `store#IvrMenu`, `save#Definition` (reports), `update#DataDocument`, `update#GitRepository` | Few people edit these; the audit log has most |

Built December 18: groups 1 and 2 (sales agreements had the check), by an optional `lastUpdatedStamp` that the form sends and the service compares under a lock (the
convention in [Practices-App-Dev](../../docs/dev/Practices-App-Dev.md#failure-tolerance-and-errors)), not by
`optimistic-lock` on the entities, which status changes, totals and jobs write too.

## Order of work


Commit on master in each repository, do not push. Focused specs per commit; the full runs once at the end.

### 0. Plan record and sweep
- Add `Data-Model-Review2.md` with these decisions, and list it in `README.md` and
  `Remaining-Work.md` (Data model, before 0.1.0).
- Compare every decision in `archive/data-model-review/*.md` with the tree. The first pass found candidates:
  `CampaignSendPreparation`, `CampaignSendAudience`, `ForumTagCategory`, `KioskBadgeState`, `PlanScheduleState`,
  `ServiceRouteState`, `ProductStoreFeedState`, `AgentMcpServerAgent`, `LlmApiClientAgent`, `ProductionRunMethod`,
  `EdgeQueueItem.statusEnumId`, `MessageDelivery.stateEnumId`, `GitRepository.repositoryKind`. Some may be built under another
  name or rejected later in the files.
- **Stop point:** bring the user the list (built, rejected, open), with the undecided keys and companions already in
  Remaining-Work, before building any beyond this plan.

### 1. PostgreSQL types, collation and indexes (Rust, conf)
- `runtime/components/base/framework/conf/MoquiDefaultConf.xml`, `postgres` block: BIGINT, TIMESTAMPTZ, and a new
  `collate` attribute on `database-type` (conf XSD and schema entry). Emit it in `write_column`
  (`crates/moqui-db/src/sql/statement.rs`) only, since the SQL type is also used in array casts.
- The driver already decodes INT8 and TIMESTAMPTZ and sets the session to UTC (`crates/moqui-drivers/src/postgres.rs`).
  Check code that expects a decimal from an integer column, integer division in view aliases, and catalog comparison.
- `IndexDefinition` (`crates/moqui-db/src/model/mod.rs`), `mr-entity-definition.xsd` and `create_index`: nulls equal,
  a condition (the existing condition elements, not SQL text), included fields, descending fields, and method (btree,
  gin, brin). Where a database lacks one: a plain index, or for a unique index a logged warning. NULLS NOT DISTINCT
  needs PostgreSQL 15.
- Redundant foreign key indexes: one shared function in `moqui-db` says whether the primary key or another index
  already leads with those columns. Use it in `ensure_indexes` (`crates/moqui-entity/src/entity/meta.rs`),
  `expected_index_ddl` (`crates/moqui-tools/src/schema.rs`) and the compat snapshot
  (`crates/moqui-devkit/src/entity_lint/compatibility.rs`), so the tools do not report them as missing.
- Online DDL: move the online forms in `crates/moqui-tools/src/schema.rs` (from line 215, and NOT VALID then VALIDATE
  from 381) to `moqui-db` and use them in `meta.rs` for tables that already existed. New tables keep plain DDL. Rebuild an
  invalid index left by a failed build, and let one cluster member at a time run it (an advisory lock).

### 2. Framework model
- **Test entities.** Move `TestEntities.xml` (with `spec.home.FilteredRecord`) to `base/framework/test/entity/`, loaded by
  `base/framework/test/MoquiConf.xml`, which merges only in `moqui test` runs. Point the Rust tests that load
  `framework/entity` (about 80 files, most in moqui-core, moqui-entity and moqui-host) at it through one shared helper
  where possible, and the moqui-browser smoke component. The shipped user is the Database › Speed Test screen: give it
  a small table of its own, `moqui.database.SpeedTestRow`, and drop its NoSQL lines.
- **Audit log and Visit.** Index `EntityAuditLog.changedDate`; daily jobs `purge_EntityAuditLog_daily` and
  `purge_Visit_daily` with the days kept as job parameters, as the other clean jobs have, default 0 (keep all). Visit
  purges only rows nothing refers to; the audit log only the entities its `entityNames` parameter lists.
- Test on a scratch database that a table partitioned with a wider database key works with the unchanged model, and
  document it only if it does.
- **Labels.** Correct `use` on entities such as `Employment`, `ContactMech` and `GitRepository`. Add the lint rule, with
  the existing foreign keys to `Visit` in the baseline.
- **Retirement.** `compare` accepts a removed field, entity or index when the previous snapshot marks it deprecated;
  describe the two-release path in Build-Test.

### 3. Extensions (K5)
Follow `Work.md` (Extensions) and `Request.md` (Extensions): names without the prefix, service parameters keep their
names and are mapped at the boundary.
- `WorkEffortMethod` (14 fields), `ProductionRun` (25), `ProductionOperation` (10), each keyed `[workEffortId]`. Lists that
  filter on them read a view. A legacy run has no `ProductionRun` row. `methodPredecessorIds` and `productionMethodRefs`
  become rows.
- `OrderChangeRequest` (11 fields) and `OrderChangeRequestItem` (3), and `WarrantyClaim` (`claimRevision`).
- In the same commits: the audit references that name the old entity (`MethodReleaseDecision.auditRefsJson`, the order
  change revision read from the audit log), organization filters, record type registrations, audit flags, and the name lists
  in `sensitive.rs`, `fence.rs`, `cache.rs` and `mesh_admin.rs`.
- Main files: `mr-mantle/service/mantle/work/` (Routings, OperationTemplates, Production*), `ledger/ProductionCostClose.js`,
  `order/OrderChanges.js`, `request/Warranty.js`; `mr-boss/service/ironstone/{products,manufacturing}`; the demo data.

### 4. Mantle fields
- **States:** `statusId` with a flow for `ProductBomItem`, `ProductPriceList`, `ProductStandardCost`, `WorkCenterRate` and
  `TransferBatch`; `stateCode` for `GitCommitStatus`, `ProductCatalogOperation` and `SecretKeyring`; `submittedDate` in place
  of the state on `SupplierPortalResponse`.
- **Lists:** `ProductBomItemFeature` for `applicabilityFeatureIds`. `allowedPurposeIds` and `allowedWorkers` stay, as decided
  before; the second becomes `text-long`.
- **Due dates:** writers give the book day in the organization's zone (`bookDay`, `todayOf` in `ledger/EntityLib.js`), and
  overdue, aging, payment run and portal comparisons use days. The import converts in the organization's zone.
- **Keys:** the `PMT_LEG_ROLE` option, the `SubscriptionRequest` index, and the card hash removed (with its exclusion in
  `PaymentMethodServices.xml`).
- **Payroll:** `EmploymentPayBasis [employmentPayHistoryId, basisEnumId]` with the taxable pay and the year to date, in
  place of the four social and medical fields. The general taxable fields stay. Change `PayrollServices.xml`,
  `PayrollDocumentServices.xml` and the import (`crates/moqui-tools/src/etl/snapshot/people.rs`); results must not change.

### 5. The sweep
- A domain at a time, each change with its writers, readers, seed and demo data, import set, lint baseline and specs:
  shapes first (A), then lifecycles to a `statusId` with a flow (B), then the listed names (C).
- The CI states as R32 decided: `StatusItem`s for pipeline runs, job runs and deployments, `statusCode` for steps and
  runners.

### 6. Finds and locking
- Review each find ordered only by a descending id. Where it means "latest", order by the date first
  (`PaymentGatewayResponse.transactionDate` first among them), adding a date field where there is none. Keep id order
  where it only fixes the lock order (`AssetServices.xml`) or sorts a padded secondary sequence.
- Write the locking convention in `docs/dev/Practices-App-Dev.md`: `optimistic-lock` with the original
  `lastUpdatedStamp` for edits, named revisions for what was reviewed or approved. Audit the user-edited documents and
  bring the user the list before adding the attribute widely.

### 7. Close
- Update the XSDs, `docs/`, the import sets, the entity lint baselines (entries removed, never regenerated) and the plan
  records.

## Verification


- Per commit: `cargo lint`, `cargo lint-min` and the touched crates' tests for Rust; `./moq test <component> --spec ...` for
  the touched specs; the entity lint.
- New tests: DDL text per dialect for each index option; catalog round trip of BIGINT, TIMESTAMPTZ and the collation;
  an id column joined to a text column; a second table check that makes no change; an invalid index rebuilt; two equal
  null-capture payment legs refused; an invoice due on the same day for users in two time zones; ids 999999 and 1000000
  giving the right latest gateway response; compat-check with and without deprecation; the payroll specs unchanged in
  amount.
- On a fresh embedded database: count the indexes (about 1,100 fewer expected), and load the seed and demo data. Repeat the
  table check on external PostgreSQL and on MySQL.
- At the end, once: `./moq test-framework`, `./moq test-apps`, `./moq compat-check`, and the import evidence tests. The
  acceptance suites and `./moq import-rehearsal` only with the user's permission.
- Budgets in `test/budget` are not raised without the user's agreement.
