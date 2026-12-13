# Data model review

Status 2026-12-12: the first pass, the eleven domain reads and the decisions are done; nothing in the model is
changed and no work has started. The user is letting the plan rest and will review it further first, and any decision
here may still be revisited. Where things are: decisions Q1 to Q9 in [section 8](#8-decisions); what the reads
changed and decisions R1 to R25 in [section 10](#10-what-the-domain-reads-found); the faults the reads found on the
way, to be worked before the wider security review, in [section 11](#11-faults-found-on-the-way); the 52 smaller
questions, approved as proposed, in [section 12](#12-the-smaller-questions), with one added since (#53, the content
hash, proposed); each read's detail in [data-model-review/](data-model-review/).

How it was made: a first pass read every entity's name, key, field list and description (the counts in sections 1
and 6 were measured that day on the definitions of the framework, agent-code, dev-aide, mr-mantle and mr-boss, and on
Moqui Java's in `../moqui`) and made proposals; the user decided on them; eleven domain reads then checked each
proposal against the services, scripts, screens and data, and the user decided what they raised. Sections 3 to 7
were rewritten on 2026-12-12 to carry the decisions and what the reads found; section 10 keeps the record of how the
first pass changed.

The bulk of the 0.1.0 functionality is in place, there are no production systems, and the only cost of a change to the
model is the Moqui Java migration (an ETL set, to be built once the model is settled;
[Moqui-Java-Migration](../docs/dev/Moqui-Java-Migration.md)). This review looks at the whole model with that freedom.
Its goal is the user's: after 0.1.0 every expansion is a new field or a new entity, never a change of a primary key or
another change that a server cannot make at startup while other members of its cluster still run the prior version.
Natural multi-column keys stay where their pattern is stable.

## 1. Where the model is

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
| A new entity | Removing or renaming an entity or a field |
| A new nullable field | Any change to a primary key: a field added, removed or retyped |
| A new non-unique index | A field's type or length changed |
| A new relationship without a foreign key | A new `not-null` field, or `not-null` added to a field |
| A new enumeration or status value, where older code tolerates one it does not know | A new unique index or foreign key on a table older members write (the index build fails on rows they write, or their writes fail) |
| | Moving a meaning from one field to another (older members keep writing the old one) |

So what has to be right before the release is exactly: **keys, names, types, and which entity a fact lives in**.
Everything else can wait. Sections 3 to 6 take them, as decided; a parenthesis such as (Q1), (R8) or (12, #15) names
the decision in section 8, section 10 or section 12.

## 3. Keys

Key arity when the review began: 935 entities with one key field, 400 with two, 142 with three, 46 with four, 3 with
five. The single and the two- and three-part keys are mostly sound. The problems were in what the parts are. Each item
below is what is decided, with the decision's number.

### K1. A date in the key (115 entities: 79 legacy, 36 new)

`fromDate` is not identity: correcting it is a delete and a create, its precision differs by database, screens carry it
in URLs, almost nothing can refer to the row, and the audit log keys the row by a timestamp. The rule (Q1, kept after
the reads as R10, with R18 for the authorization joins):

- **A dated association of entity ids keeps its natural key without the date**, `fromDate` and `thruDate` ordinary
  audited fields, one row per key.
- **It is an exception, with a sequenced id named for the entity, when something reads the row as of a date other
  than now, or relies on several periods for one key.** That test is the reads'; it is what an association added
  later is held to.
- **A dated settings row and an event keyed by its time get a sequenced id.**
- **A period that is the row's identity stays in the key** (`InvoiceScheduleOccurrence [invoiceScheduleId,
  occurrenceDate]`, `MapProviderDayCount`, and `LocationTrailPoint`, whose write is an upsert on the time).

What the reads classified:

| | Entities |
|---|---|
| Natural key | `PartyContactMech`, `PartyClassificationAppl`, `PartyGeoPoint`, `ContactBookParty`, `FacilityContactMech`, `FacilityParty`, `FacilityFeature`, `FacilityGroupMember`, `SalesLeadSourceBinding`, `ReturnParty`, `ProductParty`, `ProductCategoryFeatGrpAppl`, `ProductFeatureGroupAppl`, `ProductStoreFacility`, `ProductStoreParty`, `ProductStoreGroupMember`, `ProductStoreGroupParty`, `ProductPriceListParty`, `WorkEffortProduct` (with `typeEnumId` added to the key), `WorkEffortAssetAssign`, `WorkEffortContactMech`, `WorkEffortGitRepository`, `RequestParty`, `RequirementParty`, `RequestTag`, `ContactListParty`, `GlAccountCategoryMember`; in the framework `UserGroupMember` and `UserGroupPermission` (R18: earlier periods in `AuthzHistory`), `EmailAccountUser`, `PhoneNumberUser`, `AgentPresenterDirector` |
| Sequenced id: an exception | `WorkEffortParty` (a time entry reads the assignment at its own start), `WorkEffortAssoc` (sprints; its routing standards and recurrence instances leave it, R16), `ProductAssoc`, `ProductCategoryMember` (prices and tax read membership at an order's date), `ProductFeatureAppl`, `ProductCategoryRollup`, `ProductStoreProduct`, `ProductStoreCategory`, `ProductSubscriptionResource`, `AssetPartyAssignment`, `SalesOpportunityParty`, `EmplPositionParty`, `EmploymentBenefit`, `EmplPositionClassSkill`, `MarketingCampaignParty` |
| Sequenced id: a settings row | `PurchasePolicy`, `WarehousePolicy`, `SupplierScorecardPolicy`, `SupplierScorecardCriterion`, `ProductCatalogSetting`, `ProductPricingSetting`, `ProductVariantSetting`, `ProductStoreSetting`, `ProductStoreEmail`, `ProductionPolicy`, `ProductionReason`, `MaintenancePolicy`, `MaintenanceScheduleTerm`, `MaintenanceTeamDefaults`, `WorkEffortStepPolicy`, `TaxAuthorityParty`, `EmploymentSalary`, `PayGradeSalary`, `ContactListPolicy`, `MarketSegmentFilter`, `ScreenPathAlias` |
| Sequenced id: an event | `AssetMeter` (its key refuses two meters read at one time), `EmploymentPayHistory`, `EmploymentLeave`, `TrackingCodeVisit`, `UserLoginHistory`, `UserPasswordHistory`, `SystemMessageError`, `EntitySyncHistory`, `DeployedComponentHistory` |
| Another form | `WorkEffortProcessPolicy` becomes an extension keyed by `workEffortId` (it never gets a second row); `ContactListEmail` moves onto `ContactListPolicy`; the terminal entities are keyed by `userId` (fault S1) |
| Leaves the model | The six `*Note` entities (M2); `OrderDecision` and `OrderDecisionReason` (M5); and those commented out as unwritten (M10): `ProductWorkEffort`, `AssetStandardCost`, `PartyCarrierAccount`, `ProductCategoryParty`, `MarketInterest`, `TaxAuthorityAssoc`, `GlBudgetXref`, `GlAccountParty`, `BillingAccountParty`, `FinancialAccountParty`, `EmplPositionResponsibility`, `EmplClassResponsibility`, `SubscriptionDelivery` |

The date-keyed entities not named here (the first pass's whole list is in the
[appendix](#date-in-the-key-by-class)) are classified in their domain's file, section 2.

What the natural key asks of the code and of the migration:

- A key has one row, so a service that ends an association and later makes it again updates the row (a new `fromDate`,
  `thruDate` cleared) where it creates a second row today. An address change makes a new `ContactMech`, so a second
  row comes only from remove and add again. The writers to change are listed in each file: eight service files for
  `PartyContactMech`, about ten for `ContactListParty`, the catalog's shared dated-row writer (`saveDated`), which then
  works in two modes, and a handful in the order and people domains.
- The earlier period is in the audit log, which must first be able to hold it (R21, [F6](#7-framework-support)): the
  case volume report and the access review read history from there, and the sprint report already reads
  `WorkEffortAssoc`'s audit rows by its natural-key layout.
- A Java database may hold several rows for one key. The ETL keeps the one in effect (else the latest) and writes the
  earlier periods as audit rows.
- For an exception, a legacy row's id is generated by the ETL; nothing refers to these rows, so it can make ids
  freely and keeps them in its key map.
- `PurchasePolicy` and `WarehousePolicy` use the row's `fromDate` as the concurrency token (`expectedFromDate`) in
  services and screens, which is most of the cost of their sequenced id.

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
  cost is three writers and about 230 seed rows.
- **Others.** A sequenced id for `WarehousePolicy` and `ProductionReason` (K1), `EdiControlSequence`, `LlmUsageDaily`
  and `AgentToolPolicy` (12, #17). The forum's preference keys and the import maps are in
  [Marketing-Public](data-model-review/Marketing-Public.md).
- **A type in the key.** `PartyIdentification`, `AssetIdentification`, and `ProductIdentification` with
  `ProductOtherIdentification` as one entity, each get a sequenced id (12, #1): one identifier per type was too narrow,
  which is why the second product entity exists.

### K3. One key name for unrelated entities

A key field's name says which entity it refers to. About 40 single-key names were the key of two or more unrelated
entities ([appendix](#shared-key-names)). The rule: an entity's own key is named for the entity
(`messageDeliveryId`, `forumDataRequestId`), and a name is shared only by an extension (K5). The renames are in each
domain's file, section 2. The largest is in the framework's agent, LLM and maps entities, which use bare names
(`runId` in 169 files, `clientId`, `endpointId`, `shareId`, `importId`; `approvalId` would collide with Mantle's
`Approval`): 12, #15. Chat and calls already follow the rule. A legacy entity keeps its name where a new one collides
with it.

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
| `OrderHeader` | `OrderRecurrence` | The twelve `recur*` fields |
| `PhysicalInventory` | `InventoryCount` | The 22 count fields |
| `EmploymentChange` | `EmploymentChangePay` | The four salary fields, which have their own read rule |
| `EmailMessage` | `EmailMessageRemote` | The three IMAP fields; the other added fields stay |
| `ScreenScheduled` | `ReportSchedule` | The seven fields the port added |
| Cached and configuration rows | `AgentTriggerState`, `MeshRadioState`, `MapLayerSource`, `MapOverlayTiles` and six small ones | Running state (D4) |

Two uses of `WorkEffortAssoc` become entities of their own (R16): `RoutingOperationStandard`, with the eleven routing
fields, a real id that `MethodReleaseItem` names, and its predecessors as a join; and `WorkEffortRecurrenceInstance`.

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
foreign key to `InvoiceContent`. A row is ended, not deleted, so the trash's copy of the row goes.

**The content hash** (12, #53; suggested by Igor on the Moqui forum). A file can be replaced while its
`contentLocation` stays the same: a new version and a restored one are written over the file today and no content row
changes. `contentHash` is the SHA-256 of the file's bytes, taken each time the record's file services write it, so
anyone can hash the file again and see whether it is still the one recorded.

- It is optional. Empty means not recorded (a migrated row, or a location whose bytes the server does not keep), never
  "changed". The ETL leaves it empty.
- A new version updates it, and the audit log keeps the one before. So the row says what the file is now; a record that
  must prove which file it used keeps the hash it used itself.
- An immutable row must have one, and it cannot change.
- It is used where a kept file is relied on again: issued and approved documents before they are sent again, the
  revision an approval is bound to (M5), receipts, invoice attachments, payment evidence, and a Verify action in a
  record's Files panel.

A nullable field could also be added after 0.1.0 (section 2), but a file stored before the field exists has no hash
from the time it was stored. The rules, the writers and the uses are in
[Party, The content hash](data-model-review/Party.md#the-content-hash).

### M2. Notes are communication events (Q3)

The six legacy `*Note` entities leave the model and the ETL converts their rows. A note on a party is linked by
`CommunicationEventParty` with the role `_NA_`; a note on any other record by `CommunicationEventRecord`. The legacy
`internalNote`, and the internal messages of a case, are `audienceEnumId` on `CommunicationEvent` (R6, R12):
**internal, external, public**, external meaning the outside parties of the record as its roles say, an empty value
reading as internal. It replaces five copies of a rule that infers audience from the event's type, and three audience
enumerations. `PerformanceNote` and `ForumReviewNote` stay entities (12, #38). The party search document indexes note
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
- **In the framework,** `InstancePreference.preferenceValue` is widened to `text-long` and `AgentCodeSetting`,
  `DevAideSetting` and `AgentCodePolicy` become its rows, described by `InstanceSetting` (12, #23).
- `PlanSchedule` gets a sequenced id (12, #6); `EventRegistrationPolicy` is renamed `EventRegistrationOffer` (12, #5).

### M5. One approval model: `mantle.approval` (Q4, R4, R14)

Designed in [People, 3.5](data-model-review/People.md): `ApprovalKind`; `ApprovalPolicy`, a rule row per step, rows of
one `sequenceNum` parallel, with quorum, a separate approver per step and expiry; `Approval`, a request on a record
at a revision (one text field), with the steps that apply copied onto it when it is requested, so a policy edited
later does not change a pending request; `ApprovalDecision`; `ApprovalContributor`, in place of the user-id lists
that refuse self-approval today; and `ApprovalCandidate`, written by the engine, so what waits for a user is a query.
A domain's extra facts go in an extension keyed by the decision. Where an approver relies on a record's files, the
revision includes their `contentHash` (M1), so replacing a file supersedes a pending approval.

Folded in: People's approvals, the purchase and sales approval policies and decisions, `OrderDecision` and
`BudgetReview` (ETL, small: no Java service wrote `OrderDecision`), the approval columns on `Invoice` and
`PaymentRun`, `OrderChangeDecision`, `MarketingDecision`, the approval values of `ReturnAuthorizationDecision`, and
production's and budgets' approvals, which gain the contributor rule they lack (fault S3). Not folded in: the event
values of `ReturnAuthorizationDecision`, `InvoiceHold` release, `AccountingLockException`, `CurrencyRateProposal`,
`PartyQualification` verification, `WarrantyDecision` (an assessment by one person; an `Approval` only for goodwill
and overrides), `ArticleFeedback`'s review, and the framework's `AgentApproval`.

### M6. One operation receipt (R8)

One framework `OperationReceipt` replaces `OperationResult` and `ClientRequestRef`: keyed by a scoped operation key,
with the user, a request hash, the result's entity and id, result JSON and a purge date. Every keyed create goes
through it, in the framework and in Mantle (through `EntityLib.operation` and `complete`, which 33 service files call
already), which closes the retries that can write twice (faults T1 to T8). `PostingOperation` keeps only posting's
own facts; `ProductCatalogOperation`, a batch with items, and the forum's receipt, scoped by actor, action and site,
are extensions (12, #45). The `operationKey` field has one type. The first pass's one preview entity for the four
"review, then confirm" entities was not taken up by the reads and is not decided.

### M7. Deliveries and queues

- **Mantle: `MessageDelivery` is the one record of a message to a recipient on a channel.** Quote and registration
  notices use it already; `CampaignRecipient` hands off to it. Forum email and digests become its rows, forum bounces
  write `MessageSuppression`, which every sender checks, and a member's stop is a `PartyConsent` row with a site scope
  and a purpose (R11); `ForumOutbox`, the event feed, stays. `FormInvitation` and `UserInvitation` send through it
  (12, #41). The writes to `ContactListCommStatus` stop (12, #47).
- **Framework: one field set for a retried row, no merge (Q8):** `attemptCount`, `nextAttemptDate`,
  `lastAttemptDate`, `lastError`, `leaseOwner`, `leaseExpireDate`. The renames are in the framework files (12, #34);
  `EmailRemoteChange` already has the set.

### M8. The framework's small mechanisms (Q8, R20)

| What | Decided |
|---|---|
| Locks | `NamedLock`, modeled on `GitLease` (the one with fencing and the database's clock), takes the six leases (`EdgeSenderLock`, `AcmeOrderLock`, `GitLease`, `MonitorScopeLock`, `ServiceParameterSemaphore`, and one found kept in `AccountAttempt`) and the three rows locked for a transaction (`CallLimitLock`, `LlmQuotaLock`, `LocationShareOwner`). `ServiceJobRunLock`, `ScreenScheduledLock` and `AlertRuleLock` carry schedule state checked in the statement that takes the lease and stay, their lease fields aligned. `ResourceLock`, `GitLfsLock` and `ArtifactTarpitLock` are features and stay. |
| Counters | `AccountAttempt`, already the general counter with about 20 callers, becomes `BucketCounter` and takes the three day counters. `VoiceAuthFailure` is a block list with a screen and stays. |
| One-use codes and tokens | One name for the stored hash (`*Hash`) and one for the expiry (`expireDate`); the entities stay separate. |
| Shares and members | One field set (`userId`, `userGroupId`, `permissionEnumId`, `fromDate`, `thruDate`); the entities stay separate. |
| Import staging | Not merged: the reads found the People and accounting batches are not `EtlRun`s. |
| Call consent | The recording and transcript consent pairs become one `CallNoticeConsent` with its history (12, #19). |

### M9. Reuse in Mantle

- **Status flow (R15).** A case workflow becomes a `StatusFlow`, its labels and flags in extensions; `Request` names
  its type's flow through an opt-in attribute on the entity definition, and the engine then checks only that flow's
  transitions ([F9](#7-framework-support)).
- **Status against enumeration (Q9).** A lifecycle is `statusId` to a `StatusItem`; an enumeration classifies; a closed
  set the code owns is a `*Code`. Each file classes its fields (12, #31); `ForumPostState.visibility` splits into a
  status and the event's audience (12, #32).
- **Consent.** `PartyConsent` (a party and a purpose) and `MessageSuppression` (a destination) are the two records a
  sender checks. SMS opt-outs and list changes write them already; the forum will (R11);
  `PartyContactMech.allowSolicitation` is derived from consent (12, #26). The framework keeps and enforces `SmsOptOut`
  and Mantle listens through an entity rule, which is sound.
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
| Product dimensions | Carrier rating reads `ProductDimension` while the catalog writes `ProductUomDimension` (fault B4) | `ProductUomDimension` the record; the readers moved; the ETL converts; the legacy pair commented out (12, #43) |

**Legacy entities nothing writes** are in [Unwritten-Legacy](data-model-review/Unwritten-Legacy.md), decided as R2
and R25: 19 confirmed first candidates and 33 more named nowhere but in definitions are commented out in their files,
not deleted; 16 of the 23 named only in a list or a check are commented out with that mention; the 19 that code reads
and data fills stay; `WorkRequirementFulfillment` and `GlAccountTypePartyDefault` are retired. A Java database's rows
in them are left behind by the ETL. Java's 15 `moqui.a2a` and `moqui.llm` entities are left behind too, except
`LlmSkill` and `LlmLesson` (12, #52).

### M11. Entities defined ahead of their code (Q6)

An entity enters the model with the code that writes it. 49 of agent-code's 56 entities, 82 of the 105 fields its
extensions add to framework entities (all 23 on `AgentRun`, all 19 on `AgentTrigger`), and nine fields of
`AgentApproval` have no code: they move to the design ([agent-code](agent-code/README.md)), which lists them already,
and return with the code. `ClientPairingCode`, a framework security entity defined by that optional component,
returns in the framework's own file.

## 5. Denormalized, derived and redundant fields

### D1. The organization on the row (Q7, R1)

A transactional entity carries the internal organization it belongs to, in `organizationPartyId`, set once and never
changed, so a row filter, a report or a customer's own entity selects by one column with no join. The new model does
this on 218 entities; the legacy document headers did not. Decided:

- The headers gain it: `OrderHeader` and `OrderPart`, `ReturnHeader`, `Shipment`, `Invoice`, `Payment`, `Request`,
  `WorkEffort`, and the further rows named in the files (`StoreCartAccess`, `StoreCheckout`, `Budget`, `TaxStatement`,
  `AssetReceipt`, `AssetIssuance`, `AssetDetail`, since an asset's owner changes when it is sold) (12, #27). The ETL
  fills it from the `OrgInternal` roles; those role rows stop being written where the field replaces them.
- **A transaction between two internal organizations is two linked documents** (R1), a sales document of one and a
  purchase document of the other, each with one owner and posting once. Today one invoice posts for both sides and
  neither Sales nor Purchasing accepts such an order part; intercompany posting changes, and the ETL splits a Java
  document with two internal parties.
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

`createdDate` and `createdByUserId` are the names (Q9). No hand-kept "last changed" fields: the engine's stamp and the
audit log have it. `changeReason` is a column only on a dated row, where it says why that version exists. Filling the
created stamps in the engine is still a proposal ([F4](#7-framework-support)); only five fields use a `default` for
it today.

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
| A revision | One concurrency field; a document's business revision named for the document. Not settled beyond that: `revision` is on 59 entities and the engine's `optimistic-lock` on 3 |

## 7. Framework support

What the decisions need from the framework, in the order the work depends on it.

| | What | State |
|---|---|---|
| F6 | **The audit log** (R21): deletes logged, the rows of one change sharing a change id, an association's natural columns recorded by name; the legacy columns stay and new ones are added. It comes before any key change of K1, since the earlier periods, the ETL's audit rows and three reports rest on it. | Decided; deletes, the change id and the index built (fault S8) |
| F7 | **`OperationReceipt`** (R8, M6), in place of `OperationResult` and `ClientRequestRef`. | Decided |
| F8 | **`NamedLock` and `BucketCounter`** (R20, M8), designed in [Framework-Core](data-model-review/Framework-Core.md). | Decided |
| F9 | **A flow source for the status check** (R15): an opt-in attribute on the entity definition naming a `statusFlowId` field or the `Enumeration` row of its type; without it the check is as now (49 status pairs are in more than one flow). | Decided |
| F10 | **The ETL** (R23): `moqui.etl` gains a key map, ordered mapping sets, composite lookups and a paged SQL source (it stops at 200,000 rows today). The migration is in place: MR Moqui starts on a copy of the Java database, the table check adds what is new, and the ETL converts in the same database, reading a commented-out entity's table by SQL. | Decided |
| F11 | **The `rebuilt` and `runtime` marks** (R19, K6), read by the lint and the compatibility check; `moqui.test` is outside the check. | Decided |
| F3 | **A way to retire**: `deprecated` on an entity and a field. The table and column stay, the lint refuses a new use, the data tools hide it. It is used at once for `billingAccountId` and `productParameterSetId`, and after 0.1.0 it is the only way anything leaves the model. | Proposed; the decisions rely on it |
| F4 | **A rate type** of `NUMERIC(28,12)` in the dictionary (12, #21). Created stamps filled by the engine when an entity has them. | The type decided; the fill proposed |
| F1 | **A model lint** (`moqui lint --entities`): the rules of sections 3, 5 and 6 as checks, so they hold after the cleanup, and the report of what Mechanical lists today. | Proposed |
| F2 | **A compatibility check**: the model at HEAD against the model at the last release, refusing every row of section 2's right column, in `./moq release-audit` and CI from the 0.1.0 tag. The existing `SchemaDiff` compares a model with a database and compares no primary keys, so this is new work, not a reuse. | Proposed |
| F5 | **The migration map**: each change to a legacy entity recorded as it is made, in [Moqui-Java-Migration](../docs/dev/Moqui-Java-Migration.md), one table (Java entity and key, MR entity and key, how a row maps). Each domain file's section 7 has its rows. | Proposed |

## 8. Decisions

Made by the user on 2026-12-12, on the first pass's proposals. Sections 3 to 7 now say the same; where a later
decision in section 10 changed one of these (Q1 was kept as R10; Q5 became R2, R13 and R25; Q8 became R20), the
later one holds.

| | Question | Decided |
|---|---|---|
| Q1 | The key of a row with a date in its key | A dated association of entity ids keeps its natural key without the date, the dates ordinary fields, one row per key: role joins and contact mechanisms included. The domain read names the exceptions, where two separate periods for one key are a real case; those get a sequenced id. Dated settings rows and events keyed by their time get a sequenced id. |
| Q2 | Content | One `RecordContent`: the 14 new plain `*Content` entities merge now, the 8 plain legacy ones through the ETL. The six with facts of their own stay. |
| Q3 | Notes | A note is a `CommunicationEvent` on a record. The six legacy `*Note` entities leave the model; the ETL converts their rows. |
| Q4 | Approvals | One model in Mantle (`ApprovalPolicy`, `Approval`, `ApprovalDecision`) generalized from `PeopleApproval`, a domain's extra facts in an extension. `OrderDecision` and `BudgetReview` convert in the ETL. |
| Q5 | Unused legacy entities | Each of the 18 that the domain read confirms unused is commented out in its file, not deleted. The ETL leaves a Java database's rows in them behind; the migration guide says so. |
| Q5 | The eight parallel models of M10 | After the domain read: it reports what writes and reads each side and proposes a state; the user decides each then. |
| Q6 | agent-code's 44 entities with no code | Out of the model until built: the definitions move to the design and return with the code that writes them. |
| Q7 | The organization on documents | The rule of D1 holds: a transactional entity carries the internal organization it belongs to, set when it is made and never changed. The legacy headers that lack it gain `organizationPartyId`; the ETL fills it from the roles. The domain read gives the list. |
| Q8 | The framework's repeated mechanisms | One set of field names and types across queues, locks, counters and tokens now. The locks merge into one `NamedLock` and the counters into one bucket counter. Queues and tokens stay separate entities. |
| Q9 | Names | The proposed set for new entities: `createdDate` and `createdByUserId`, `*Date` for a date-time and `*Day` for a date, `expireDate`, `disabled`, `comments`, `*Hash`, `statusId` to a `StatusItem` for a lifecycle. Legacy fields keep their names. A yes/no field is `isX` or a bare word; the `Flag` and `Indicator` suffixes are renamed away in new entities. |

## 9. Next steps

Nothing has started. The user is letting the plan rest and reviewing it; the faults of section 11 are worked first,
apart from this plan. When the work begins, the order the decisions give it:

1. **The framework support the rest stands on** (section 7): the audit log (F6) before any key change; the
   `deprecated` attribute, the two marks and the rate type (F3, F11, F4); `OperationReceipt` (F7); `NamedLock` and
   `BucketCounter` (F8); the status check's flow source (F9); and the lint (F1), with today's violations as its first
   report, so that from then no new entity makes the list longer.
2. **What leaves the model**: the unwritten legacy entities commented out (M10), agent-code's unbuilt entities and
   fields moved to its design (M11). Small, and it shortens every later step.
3. **Changes to new entities**, a domain at a time, with no migration cost: key names (K3), the settings rows' ids
   and the new exceptions (K1), names and types (section 6, from Mechanical), JSON and lists (D2, D3), the extensions
   (K5), the companions (D4).
4. **The shared models**: `mantle.record` with `RecordContent` and the tag (M1, M3); notes and the audience (M2);
   `mantle.approval` (M5); `MessageDelivery` for the forum and the invitations (M7); the organization on documents and
   two documents between internal organizations (D1).
5. **Changes to legacy entities**, each with its row in the migration map (F5): the natural keys and the exceptions'
   ids (K1), the ledger configuration and identification (K2), the content and note conversions, `OrderDecision`,
   `ProductDimension`, the fields that become extensions of legacy entities.
6. **The ETL** (F10): `moqui.etl` extended, then the migration set written from the map.
7. **The compatibility check** (F2) switched on at the 0.1.0 tag.

The eleven domain reads that stage 3 of the first plan called for are done: about 4.1 million tokens.

## 10. What the domain reads found

The record of what each batch of reads changed in the first pass, and the decisions the reads raised. Sections 3 to
7 above were rewritten to carry all of it; the detail and the evidence are in each domain's file.

**Batch 1, 2026-12-12: [Party](data-model-review/Party.md), [Accounting](data-model-review/Accounting.md),
[Order](data-model-review/Order.md).**

- **Q1 holds, with a sharper test for an exception.** The natural key is confirmed for `PartyContactMech`,
  `PartyClassificationAppl`, `PartyGeoPoint`, `ContactBookParty`, `FacilityContactMech`, `FacilityParty`,
  `FacilityFeature`, `SalesLeadSourceBinding`, `ReturnParty` and six of accounting's seven. An address change makes a
  new `ContactMech`, so a second row for one key comes only from remove and add again: eight service files write
  `PartyContactMech`, three more services in order's domain create a second row and will update. The exceptions found
  are the associations something reads as of a past time: `SalesOpportunityParty` (forecasts and pipeline reports),
  `TaxAuthorityParty` and `SupplierScorecardCriterion` (both settings rows read by date, misfiled as associations).
  That is the test for the reads to come: who reads the row with a date other than now.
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

- **Q1 across the eight Mantle domains.** Of the dated associations something writes, about 25 keep the natural key
  and 15 are exceptions; 7 more were settings rows or events misfiled as associations (a sequenced id in any case),
  and about a dozen are written by nothing.

  | | Entities |
  |---|---|
  | Natural key | `PartyContactMech`, `PartyClassificationAppl`, `PartyGeoPoint`, `ContactBookParty`, `FacilityContactMech`, `FacilityParty`, `FacilityFeature`, `SalesLeadSourceBinding`, `ReturnParty`, `ProductParty`, `ProductCategoryFeatGrpAppl`, `ProductFeatureGroupAppl`, `ProductStoreFacility`, `ProductStoreParty`, `ProductStoreGroupMember`, `ProductStoreGroupParty`, `ProductPriceListParty`, `WorkEffortProduct`, `WorkEffortAssetAssign`, `WorkEffortGitRepository`, `RequestParty`, `RequirementParty`, `RequestTag`, `ContactListParty`, `GlAccountCategoryMember` |
  | Exception: read as of another date, or several periods for one key | `WorkEffortParty` (a time entry reads the assignment at its own start), `WorkEffortAssoc` (routing releases, sprints, recurrence instances), `ProductAssoc`, `ProductCategoryMember` (prices and tax read membership at an order's date), `ProductFeatureAppl`, `ProductCategoryRollup`, `ProductStoreProduct`, `ProductStoreCategory`, `ProductSubscriptionResource`, `AssetPartyAssignment`, `SalesOpportunityParty`, `EmplPositionParty`, `EmploymentBenefit`, `EmplPositionClassSkill`, `MarketingCampaignParty` |
  | A settings row or an event, not an association | `TaxAuthorityParty`, `SupplierScorecardCriterion`, `ProductionReason`, `ProductStoreSetting`, `ProductStoreEmail`, `ContactListEmail`, `TrackingCodeVisit` |

  The catalog and Commerce services date rows on purpose, through one writer that makes a successor row with a future
  start (`saveDated`, `product/StoreAdmin.js`); under the split it and the other shared writers work in two modes.
  Twice during the port a natural key had to gain a date because a feature became effective dated
  (`ProductStoreProduct`, `EmplPositionClassSkill`): the change section 2 refuses after the release. Q1 stands as
  decided (R10), with this table as its list.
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
- **Q1 in the framework.** `EmailAccountUser`, `TerminalSessionShare`, `PhoneNumberUser` and
  `AgentPresenterDirector` take the natural key. `UserGroupMember` and `UserGroupPermission` are exceptions by the
  test (Admin's access review reads them as of a past date; `Access.js`, SSO and Mantle make a second row on
  purpose), yet 1,312 seed rows load them by primary key: R18. `ChatRoomMember` already has the natural form.
  `LocationTrailPoint` keeps its key: its write is an upsert on the time by design.
- **The audit log does not carry what Q1 leans on.** Deletes are not logged, nothing ties one update's field rows
  together, and the key columns are positional, so a sequenced id makes an association's audit rows name neither
  side. The sprint report already reads `WorkEffortAssoc`'s audit rows by the natural-key layout. R21.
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
| R1 | Which organization a document between two internal organizations belongs to (`OrderPart`, `Shipment`, `Invoice`, `Payment`) | Decided 2026-12-12: two documents. A transaction between two internal organizations is a sales document of one and a purchase document of the other, linked; each has one owner and posts once. Intercompany posting changes, and the ETL splits a Java document that has two internal parties. |
| R2 | Whether a legacy entity that nothing writes or reads is commented out, beyond the first 18 | Decided 2026-12-12 on the list in [Unwritten-Legacy](data-model-review/Unwritten-Legacy.md): groups A and B (54 entities named nowhere but in definitions) are commented out; of group C's 23, 16 are commented out and 7 stay, as listed in that file; group D stays. |
| R3 | The package of the record convention's entities, now `mantle.party.communication` | Decided: a new `mantle.record` for `RecordLinkType`, `ConfidentialRecordType`, `RecordFollower`, `RecordContent` and the tag. `CommunicationEventRecord`, `WorkEffortRecord`, `RequestRecord` and `EmailMessageRecord` stay in their own entity's package. |
| R4 | Whether the one approval model has parallel rules, quorum, separate approvers and expiry | Decided: yes, in the base model. The subject's revision is one text field. |
| R5 | The ledger configuration keys as proposed, and whether those tables get `fromDate` and `thruDate` | Decided: as proposed, a sequenced id for the six and the natural key for the other six; no dates now (a nullable field can be added later). |
| R6 | An internal flag on `CommunicationEvent` for notes | Decided: an enumeration, `audienceEnumId` (internal, the customer, public), not a flag. The request read reports how cases mark an internal note today, so one field serves both. |
| R7 | The state of accounting's legacy entities (`BillingAccount*`, `GlReconciliation*`, the gift card entities, `TaxAuthorityCategory`, `InvoiceTerm`) | with R2's list, once all reads are in |
| R8 | `PostingOperation`: Mantle's operation record under a general name, or the framework's `OperationResult` | Decided: one framework `OperationReceipt` in place of `OperationResult` and `ClientRequestRef`, keyed by a scoped operation key, with the user, a request hash, the result's entity and id, result JSON and a purge date. Every keyed create goes through it, in the framework and in Mantle (through `EntityLib.operation` and `complete`); `PostingOperation` keeps only posting's own facts. |
| R9 | Smaller ones, each with a proposal in its file: `PartyIdentification` to a sequenced id; a rate type; a dated `AccountingPolicy` for the accounting switches of `PartyAcctgPreference`; `GlAccountTypePartyDefault` wired in or commented out; `TestCarrierLabel` in the production model; `OrderRecurrence` and the other extensions; `allowSolicitation` derived from consent; party files in `RecordContent`; `CommunicationEvent` outside the organization rule; `operationKey` required on decisions | listed with the others in [section 12](#12-the-smaller-questions) |
| R10 | Whether Q1 stands (natural keys with 15 exceptions and two modes in the shared writers) or every dated row gets a sequenced id | Decided 2026-12-12: Q1 stands, the split as the reads found it. The table above is the list: about 25 natural keys, 15 sequenced ids. |
| R11 | Forum mail | Decided: forum email and digests are `MessageDelivery` rows; bounces write `MessageSuppression`, which every sender checks; a member's stop is a `PartyConsent` row with a site scope and a purpose. `ForumOutbox`, the event feed, stays. |
| R12 | The audience values | Decided: internal, external, public. External means the outside parties of the record (its customer, client or supplier, as its roles say). An empty value reads as internal. `RecordContent` carries the same field. |
| R13 | The legacy pay calculation: history only, kept as the record until a real localization exists, or removed | Decided 2026-12-12: kept as it is, all 14 entities and the service, until the new payroll has a real localization built from its tax tables. `PayrollAdjCalcParameter` therefore stays, out of group B of the unwritten list. |
| R14 | The approval model's package (`mantle.approval`), its route resolved at each read or frozen at the request, and "what waits for me" from a candidate entity or from notifications | Decided 2026-12-12: `mantle.approval`; `ApprovalCandidate` written by the engine, so what waits for a user is a query; and the route frozen: the steps that apply are copied onto the `Approval` when it is requested, so a policy edited later does not change a pending request and a decided one shows the rules it was decided under. |
| R15 | The engine's status check made aware of the flow, so a case workflow can be a `StatusFlow` | Decided: an opt-in attribute on the entity definition naming where its flow comes from (a `statusFlowId` field, or the `Enumeration` row of its type); with it only that flow's transitions count, without it the check is as now. `Request` names its type's flow and the case workflow becomes a `StatusFlow` with labels and flags in extensions. |
| R16 | `WorkEffortAssoc` split: routing operation standards and recurrence instances as entities of their own | Decided: both split out. `RoutingOperationStandard` takes the eleven routing fields, with a real id that `MethodReleaseItem` names and its predecessors as a join; `WorkEffortRecurrenceInstance` takes the recurrence instances. `WorkEffortAssoc` keeps links between work efforts (dependencies, sprints, milestones) under its sequenced id. |
| R17 | Smaller ones from batch 2, each with a proposal in its file: `WarrantyDecision` outside the approval model; a rule against approving your own production report; `Request.organizationPartyId` and `WorkEffort.organizationPartyId` empty for a confidential case or a person's own task; the organization on `AssetReceipt`, `AssetIssuance`, `AssetDetail`; legacy manufacturing BOM rows converted by the ETL or by a user; `ProductDimension` against `ProductUomDimension`; `PerformanceNote` and `ForumReviewNote` outside Q3; tags with an owner and a definition entity; `EventRegistrationPolicy` renamed an offer; `PlanSchedule`'s key; stopping the legacy tracking and `ContactListCommStatus` writes; a unique index for People's operation keys now or with R8; `payDate` to `payDay` | listed with the others in [section 12](#12-the-smaller-questions) |
| R18 | `UserGroupMember` and `UserGroupPermission`: the natural key with earlier periods in `AuthzHistory` (the core read's proposal, for the 1,312 seed rows), or a sequenced id as the Q1 test says | Decided: the natural keys `[userGroupId, userId]` and `[userGroupId, userPermissionId]`, the dates as fields, earlier periods written to `AuthzHistory`, which the access review reads. Seed data is unchanged; the writers that make a second row update. |
| R19 | A mark for an entity that is rebuilt, disposable or running state, and what it exempts from | Decided: two marks. `rebuilt`: the server can drop the table and fill it again from its source; exempt from migration and from the key rule (an upgrade may replace it under a new name). `runtime`: cluster and session state; exempt from migration only, its keys under the rule, since members on two versions share it. The lint and the compatibility check read both. |
| R20 | Locks and counters as the core read designs them: six leases and three row locks in `NamedLock`, the three schedule locks kept, `AccountAttempt` renamed `BucketCounter` with the day counters | Decided: as the core read designs it. `NamedLock`, modeled on `GitLease`, takes the six leases and the three row locks; `ServiceJobRunLock`, `ScreenScheduledLock` and `AlertRuleLock` stay with lease fields aligned; `AccountAttempt` becomes `BucketCounter` and takes the day counters; `VoiceAuthFailure` stays. |
| R21 | The audit log: deletes logged, an update's rows tied together, key columns named, since Q1's history and two reports rest on it | Decided: yes, and before any key change of Q1. Deletes are logged, the rows of one change share a change id, and an association's natural columns are recorded by name; the legacy columns stay and new ones are added. |
| R22 | agent-code: 49 entities, 82 extension fields and nine `AgentApproval` fields out until built | Follows Q6: out until built. No further decision. |
| R23 | The ETL: the additions it needs, and whether a Java database is migrated in place or from a second database | Decided: in place. MR Moqui starts on a copy of the Java database, the table check adds what is new, and the ETL set converts in the same database, reading legacy tables by SQL source. `moqui.etl` gains first a key map, ordered mapping sets, composite lookups and a paged SQL source. |
| R25 | Group E of the unwritten list (written, never read) | Decided: `WorkRequirementFulfillment` and `GlAccountTypePartyDefault` are retired (the write and the screen's fields removed, the entity commented out). `TrackingCodeVisit` and `TrackingCodeOrder` stay and keep being written. |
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

**Retries that can write twice** (a key found by a read, then a create, with no unique index or lock)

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

**Approved by the user on 2026-12-12 from a spot check: every row takes its proposal, and the "Rec." where there is
one. Any of them may still be revisited: the user is letting the whole plan rest and will review it further before
any of the work starts.** Row 53 was added after that, the same day: the user asked for the field, and its details are
proposed, not yet approved.

**Keys and entities**

| | Domain | Question | Proposal |
|---|---|---|---|
| 1 | Party, Product | Identification: `PartyIdentification`, `AssetIdentification`, and `ProductIdentification` with `ProductOtherIdentification` as one entity | A sequenced id for each; legacy keys, so an ETL row each |
| 2 | Order | `OrderRecurrence [orderId]` for `OrderHeader`'s twelve `recur*` fields; the two `template*` fields, `OrderPart`'s acknowledgement fields and a label entity for `ShipmentPackageRouteSeg` | The extension, yes; the three smaller ones as the file says |
| 3 | Product | `InventoryCount` as an extension for the 22 count fields of `PhysicalInventory` | Yes |
| 4 | Work | `WorkEffortProcessPolicy` as an extension keyed by `workEffortId` (it never gets a second row) | Yes |
| 5 | Work | `EventRegistrationPolicy` is an offer with a lifecycle, not a policy | Renamed `EventRegistrationOffer` |
| 6 | Request | `PlanSchedule [organizationPartyId]`, one schedule per organization | Rec.: a sequenced id with the organization as a field, so a second schedule for another set of facilities is possible later |
| 7 | Request | `RequirementOrderItem` carries two meanings | As the file says |
| 8 | People | `EmploymentChangePay` as an extension for the four salary fields of a change | Yes: they have their own read rule |
| 9 | People | `EmploymentLeave` | Kept as history, with a sequenced id |
| 10 | Marketing | `ContactListEmail`, a list's templates by type and date | Moved onto `ContactListPolicy` |
| 11 | Content | `ResourceFavorite` and `ResourceTagMember` (a path in the key); `EmailMessageRemote` for `EmailMessage`'s three IMAP fields; `ReportSchedule [screenScheduledId]` for the seven fields added to `ScreenScheduled` | Sequenced ids; the two extensions |
| 12 | Content | Git object ids are 63 characters and a key part; SHA-256 needs 64 | A wider type now, since a key's type cannot change (fault B8) |
| 13 | Content | The terminal entities keyed by a username that can be edited | Keyed by `userId` (fault S1) |
| 14 | Content | `Definition` and the report entities' names (`changedBy`, `lastEvaluated`, `firstPending`) | `ReportDefinition`, with the field renames in the file |
| 15 | Comms | Key names in `moqui.agent`, `moqui.llm`, `moqui.maps` (`runId` in 169 files, `clientId`, `endpointId`, `shareId`, `importId`); `approvalId` collides with Mantle's `Approval` | Renamed for the entity, as K3 says; the largest single rename in the framework |
| 16 | Comms | Running state on cached and configuration rows | Companions `AgentTriggerState`, `MeshRadioState`, `MapLayerSource`, `MapOverlayTiles` and six small ones |
| 17 | Comms | `LlmUsageDaily`, `AgentToolPolicy` keys; `ChatRoom.directKey`; record cards in chat | Sequenced ids; the key a hash; a new `ChatEventRecord` |
| 18 | Comms | `LocationTrailPoint [shareId, observedDate]` | Keeps its key: the write is an upsert on the time by design |
| 19 | Comms | The two call consent pairs (recording, transcript), one shape | One `CallNoticeConsent` with its history |
| 20 | Comms | `AgentCodeThread [conversationId]` as an extension, against agent-code's "extend, do not fork" | Decided with agent-code when it is built |

**Fields, types and rules**

| | Domain | Question | Proposal |
|---|---|---|---|
| 21 | Accounting, Core | The exchange rate and conversion factor type | A rate type of `NUMERIC(28,12)` (what the Rust decimal holds) on `Invoice`, `Payment`, `AcctgTrans`, `Asset`, `CurrencyRateProposal`; the legacy float `UomConversion.conversionFactor` with it, an ETL row |
| 22 | Accounting | `PartyAcctgPreference`'s 23 new switches | A dated `AccountingPolicy` for the 13 that are accounting's; the 10 of other domains to their own policies |
| 23 | Core | `InstancePreference.preferenceValue` is 255 characters | Widened to `text-long` now, so `AgentCodeSetting`, `DevAideSetting` and `AgentCodePolicy` can become its rows |
| 24 | Party | `RecordContent`'s fields | `contentLocation` as `text-long`; `isImmutable`, `recordRevision`, `audienceEnumId`; the registry gains `parentEntityField`, `contentEnumTypeId`, `contentPath`; rows are ended, not deleted, so `ResourceTrash.attachmentRowJson` goes |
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
| 53 | Party, Accounting, Order, Work | A hash of the file on `RecordContent` (added later, proposed) | `contentHash`, optional, `text-medium`, audited on update: the SHA-256 of the file's bytes, written only by the record's file services and kept current by them, required on an immutable row, empty after the ETL, with no unique index. `OrderContent` gets the same field and `WorkEffortContent.contentChecksum` is renamed to it; the other content entities that stay can gain it later. A service compares the file with it on request ([Party](data-model-review/Party.md#the-content-hash)) |

**Reuse and behavior**

| | Domain | Question | Proposal |
|---|---|---|---|
| 36 | Request | `WarrantyDecision` is an assessment by one person | Its own entity; an `Approval` only for goodwill and overrides |
| 37 | Order | `ReturnAuthorizationDecision`: three of six values are events of the return | The approval values to the approval model; the events stay with the return |
| 38 | People, Marketing | `PerformanceNote` (the author alone reads it) and `ForumReviewNote` | Stay entities, outside Q3 |
| 39 | Work, Accounting | Self-approval in production and budgets (fault S3) | Closed by the approval model's contributor rule when those forms move to it |
| 40 | Request | Tags: today a global enumeration nobody can add to | The record tag of `mantle.record` gets a definition entity with an owner organization |
| 41 | Party | `FormInvitation` and `UserInvitation` send outside `MessageDelivery` | Through it |
| 42 | Party | The party search document indexes `PartyNote` text | It indexes the party's note events once notes are events |
| 43 | Product | `ProductDimension` beside `ProductUomDimension` (fault B4) | `ProductUomDimension` the record; the four readers and Marble's form moved; the ETL converts; the two legacy entities commented out |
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

The first pass's listing of the 115, by the class it gave each. The key each one gets is in
[K1](#k1-a-date-in-the-key-115-entities-79-legacy-36-new) and in its domain's file; several were reclassed by the
reads.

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
