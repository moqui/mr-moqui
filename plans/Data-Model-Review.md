# Data model review

Status 2026-12-12: the first pass, the eleven domain reads and the decisions are done; nothing in the model is
changed and no work has started. The user is letting the plan rest and will review it further first, and any decision
here may still be revisited. Where things are: decisions Q1 to Q9 in [section 8](#8-decisions); what the reads
changed and decisions R1 to R25 in [section 10](#10-what-the-domain-reads-found); the faults the reads found on the
way, to be worked before the wider security review, in [section 11](#11-faults-found-on-the-way); the 52 smaller
questions, approved as proposed, in [section 12](#12-the-smaller-questions); each read's detail in
[data-model-review/](data-model-review/). Every count below was measured on the entity
definitions of that day (framework, agent-code, dev-aide, mr-mantle, mr-boss) and on Moqui Java's (`../moqui`: the
framework and every component under `runtime/component`). The proposals come from reading every entity's name, key,
field list and description, not from reading every service that uses it: each one needs its domain read before it is
carried out ([Next steps](#9-next-steps)). Where a proposal below names a decision, section 8 has what was decided,
and it governs where the two differ.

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
Everything else can wait. Sections 3 to 6 take them.

## 3. Keys

Key arity now: 935 entities with one key field, 400 with two, 142 with three, 46 with four, 3 with five. The single
and two- and three-part keys are mostly sound. The problems are in what the parts are.

### K1. A date in the key (115 entities: 79 legacy, 36 new)

The `[a, b, fromDate]` pattern is the most common reason a Moqui key has had to change. `fromDate` is not identity:
correcting it is a delete and a create; its precision differs by database; screens carry it in URLs; almost nothing can
refer to the row (of the 115, only `OrderDecision` and `EmploymentPayHistory` are the target of a `one` relationship);
and the audit log keys the row by a timestamp. The model already moved away from it: 132 new entities have `fromDate`
as an ordinary field under a sequenced id, and `ProductBomItem` replaced `ProductAssoc` for bills of material with
`bomItemId`, `replacesBomItemId` and dates as fields. The 115 fall into four classes:

| Class | Count | Examples | Proposal |
|---|---|---|---|
| Dated association `[a, b, (type), fromDate]` | 58 legacy, 13 new | `PartyContactMech`, `WorkEffortParty`, `ProductCategoryMember`, `UserGroupMember`, `ProductStoreCategory`; new `ReturnParty`, `ContactBookParty`, `EmailAccountUser` | Decided (Q1): the natural key without the date (`[partyId, contactMechId, contactMechPurposeId]`), `fromDate` and `thruDate` ordinary fields, one row per key. A sequenced id named for the entity only where the domain read finds that two separate periods for one key are a real case. |
| Dated settings row `[owner, fromDate]` | 2 legacy, 17 new | `EmploymentSalary`, `PayGradeSalary`; new `PurchasePolicy`, `MaintenancePolicy`, `ProductionPolicy`, `WarehousePolicy`, `ProductCatalogSetting` | A sequenced id, as most new policies already have (`salesPolicyId`). See [M4](#m4-policies-and-settings-47-entities). |
| An event keyed by its time `[owner, someDate]` | 19 legacy, 2 new | the six `*Note`, `OrderDecision`, `AssetMeter`, `PartyBadgeScan`, `UserLoginHistory`, `SystemMessageError`, `EmploymentPayHistory` | A sequenced id. Two events in one millisecond (an import, a job) collide today. The notes go to [M2](#m2-notes-8-entities-and-a-second-model). |
| A period that is the identity `[dims, day]` | 4 new | `InvoiceScheduleOccurrence`, `MapProviderDayCount`, `LlmUsageDaily`, `AgentHarnessUsageDaily` | Keep the two-part ones: the day is what the row is. The roll-ups with dimension lists are [K2](#k2-a-match-dimension-in-the-key). |

The full lists are in the [appendix](#date-in-the-key-by-class). The cost is in the legacy associations: the 115
entities are named about 4,500 times in services, screens, scripts and Rust (3,700 for the legacy ones), led by
`WorkEffortParty` 540, `UserGroupMember` 254, `RequestParty` 248, `ContactListParty` 217, `PartyContactMech` 198,
`WorkEffortAssoc` 182, `UserGroupPermission` 182.

What the decision (natural keys by default, [Q1](#8-decisions)) asks of the code and of the migration:

- A key has one row, so a service that ends an association and later makes it again updates the row (a new
  `fromDate`, `thruDate` cleared) where it creates a second row today. The earlier period is in the audit log, so
  `fromDate` and `thruDate` are audited on these entities. The domain read lists the services that create a second row.
- A Java database may hold several rows for one key. The ETL keeps the one in effect (else the latest) and writes the
  earlier periods as audit rows.
- An exception gets a sequenced id: an association where two separate periods must both be rows (a product in a
  seasonal category twice, a party's repeated assignment that is billed by period). Where it has one, a legacy row's
  id is generated by the ETL; nothing refers to these rows, so it can make ids freely, unless it must be re-runnable
  during a cutover, in which case the id is derived from the old key (a hash) or kept in a map.

### K2. A match dimension in the key

A table that is searched for "the most specific row that matches" will be given another dimension later, and that is
a key change when the dimensions are the key.

- `WarehousePolicy [organizationPartyId, policyType, facilityId, productId, fromDate]`: five parts, one a free string,
  two that mean "any" when not set. A policy by product category would change the key.
- The ledger configuration, all legacy: `PaymentTypeGlAccount [paymentTypeEnumId, organizationPartyId, isPayable,
  isApplied]`, `InvoiceTypeTransType`, `ItemTypeGlAccount`, `PaymentInstrumentGlAccount`, `GlAccountTypePartyDefault`,
  `ProductCategoryGlAccount`, `ProductGlAccount`. Account determination is where new dimensions arrive: the port
  already added `facilityRequired` and `costCenterRequired` to `GlAccountOrganization` and `facilityId` and
  `costCenterId` to `AcctgTransEntry`.
- `ProductionReason [organizationPartyId, reasonCode, fromDate]`, `EdiControlSequence` (five parts),
  `ForumPreference` and `ForumDeliveryPreference [siteId, partyId, scopeType, scopeId]`, `SmithyImportMap`,
  `AgentHarnessUsageDaily [usageDate, hostInstanceId, driverEnumId, model, accountKey]`, `LlmUsageDaily`.

Proposal: a sequenced id for every rule table and every roll-up with more than one dimension, the dimensions as
indexed fields. The ledger configuration is the costly part (legacy, with an ETL mapping); it is also the part most
likely to grow.

The same fault in a milder form is **a type enumeration in the key** (78 entities, 61 legacy): `[productId,
productIdTypeEnumId]` allows one identifier per type, and the legacy model already had to add
`ProductOtherIdentification` with a sequenced id because that was too narrow. Proposal: `ProductIdentification` and
`ProductOtherIdentification` become one entity with a sequenced id; `PartyIdentification` and `AssetIdentification`
get one too. The rest of the 78 are read in the domain pass: a type in the key is right only where one row per type is
a rule of the business.

### K3. One key name for unrelated entities (about 40 names, about 100 entities)

In Moqui a key field's name says which entity it refers to: relationships map keys by name, and forms, documents and
REST paths follow. About 40 single-key names are now the key of two or more unrelated entities: `deliveryId` of eight
(`MessageDelivery`, `ForumDelivery`, `VaultDelivery`, `AgentPushDelivery`, `AgentWebhookDelivery`,
`ReportRecipientDelivery`, `AlertRecipientDelivery` and the legacy shipment `Delivery`), `importId` and `previewId` of
four each, `requestId` (`Request`, and `ForumDataRequest`, `AgentSecretRequest`), `assetId` (`Asset`, and
`SmithyReleaseAsset`), `subscriptionId` (`Subscription`, and `WebPushSubscription`), `fulfillmentId`, `shareId`,
`runId`, `artifactId`, `datasetId`, `targetId`, `actionId`, `invitationId`, `tagId`, `themeId`, `linkId`,
`occurrenceId`, `responseId`, `redirectId`, `outboxId`, `environmentId`, `clientId`, `grantId` and others
([appendix](#shared-key-names)).

Proposal: every entity's own key is named for the entity (`messageDeliveryId`, `forumDataRequestId`); a name is shared
only by an extension entity ([K5](#k5-extension-entities-keep-and-use-more)). All but a handful are new entities, so
there is no migration cost, and a rename is never possible later. The generic second parts (`itemSeqId` on four
entities, `seq`, `rowSeqId`) get the same treatment.

### K4. Text that can change in the key

154 key fields are `text-medium` (VARCHAR 255). Most are honest names (`jobName`, `topic`, an entity name). Some are
values that move: file paths (`ResourceFavorite`, `ResourceTagMember` and `ResourceRecent [userId, driveId, path]`,
`ResourceDriveRecordFolder`, `DevArtifactRef [filePath, refSeqId]`, `PublicThemeReleaseFile`), host names, a model
name. Renaming the file is then a key change in several tables. Proposal: a new rule, no path, URL or display name in
a key; a sequenced id with a unique index on the natural columns where the table is not written by older members.
These are framework feature tables with no migration cost; lower priority than K1 to K3.

### K5. Extension entities: keep and use more

About 50 key names are shared on purpose: an entity keyed by another's key, holding what one kind of the parent needs.
`workEffortId` has ten (`MaintenanceWorkOrder`, `TrainingSession`, `PersonGoal`, `ChecklistTemplate`, `ChecklistStep`,
`EmploymentChecklist`, `ApplicationInterview`, `CollectionActivity`, `RegistrationEvent`, `WorkEffortRecurrence`);
others are `CaseProfile` and `PeopleCase [requestId]`, `ExpenseClaim [invoiceId]`, `WorkCenter [facilityId]`,
`SavedReply [emailTextBlockId]`, `ForumCategory [contactListId]`, `ForumTopic [rootCommEventId]`. This is the model's
best pattern for the goal: a feature adds a table, and the general entity is untouched. Two proposals:

- Make it the stated rule for a feature's facts about a general entity, and name the type value that implies each
  extension.
- Apply it where the port did not: `WorkEffort` took 53 new columns, 49 of them for production and its methods
  (`method*`, `production*`, and the demand, routing and work center links), while maintenance put its facts in
  `MaintenanceWorkOrder`. Move them
  to `ProductionRun [workEffortId]` and `WorkEffortMethod [workEffortId]`. The same question for `OrderHeader`'s
  eleven `recur*` fields, `PhysicalInventory`'s `scope*` fields and `AppInstance` (48 fields).

### K6. What stays natural

Kept as they are, and the form for new ones: an association of two or three entity ids with no date (`OrderPartParty`,
`InvoiceParty`, `ShipmentParty`, `ProductGlAppl`, `CalendarWorkEffort`); a header and its lines by a secondary sequence
(`[orderId, orderItemSeqId]`, `[chatRoomId, eventSeq]`, `[runId, stepSeq]`); an extension by its parent's key; a
registry by its code-owned name.

## 4. What is similar and could be one

Each item says what there is, the proposal, and the migration cost: **none** when every entity is new, **ETL** when a
legacy entity changes.

### M1. Content (33 entities, 22 of one shape)

Twenty-two `*Content` entities have the same fields: an id, the owner's id, `contentTypeEnumId`, `contentLocation`,
`description`, `contentDate`, `userId`. Fourteen are new (`AssetContent`, `ReturnContent`, `PayslipContent`,
`QualityInspectionContent`, `EmploymentContent` and the rest), eight legacy. Five of the 33 are something else under
the name (`CampaignContent`, `MessageTemplateContent`, `ShipmentPackageContent`). Six have real facts of their own and
stay:
`ProductContent` and `ProductCategoryContent` (locale, store, sequence, review), `OrderContent` (item, party, viewed),
`ShipmentContent` (package, route segment), `PartyContent`, `WorkEffortContent` (other entities refer to it).

Proposal: one `RecordContent` (a sequenced id, `recordEntityName`, `recordId`, the shared fields, and `fromDate`,
`thruDate`, `sequenceNum`), under the record registry that already exists for this purpose and has been through the
security review: `RecordLinkType [recordEntityName]` says which entities may be linked and how a record's visibility is
decided. The fourteen new ones merge at no cost; the eight plain legacy ones (`InvoiceContent`, `PaymentContent`,
`PaymentMethodContent`, `AgreementContent`, `RequestContent`, `FacilityContent`, `CommunicationEventContent`,
`AssetMaintenanceContent`) are an ETL mapping each. The cost on the other side: no foreign key to the owner, and a view
entity joins on the id with a condition on the entity name. Cost: none for 14, ETL for 8. Decision
[Q2](#8-decisions).

### M2. Notes (8 entities, and a second model)

Six legacy `*Note [owner, noteDate]` entities, two new ones with sequenced ids, and beside them the newer way: a note
as a `CommunicationEvent` filed on any record by `CommunicationEventRecord [communicationEventId, recordEntityName,
recordId]`, with followers notified (`RecordFollower.notifyNotes`). Both are in use (the legacy note entities are
named 165 times in code). Proposal: one model, the communication event on a record; the legacy notes become events in
the ETL. Cost: ETL for 6. Decision [Q3](#8-decisions).

### M3. References to any record

The pair (entity name, id) is how a new entity points at "some record", and it is spelled at least six ways:
`recordEntityName`/`recordId` (14 entities), `sourceEntityName`/`sourceId` (8), `contextEntityName`/`contextId`,
`recordEntity`/`recordId` (`UserRecentRecord`), `recordType`/`recordId` (`ExternalAccessCapability`),
`sourceType`/`sourceId`, `targetKindEnumId`/`targetId`, `methodEntityName`/`methodId`, `rateEntityName`/`rateId`,
`scopeType`/`scopeId`. Four joins have the same shape: `WorkEffortRecord`, `RequestRecord`,
`CommunicationEventRecord`, `EmailMessageRecord`.

Proposal: one spelling (`recordEntityName`, `recordId`, a prefix when an entity has two), the full entity name always,
the id always the single key of a registered `RecordLinkType`, and `id` as its type. This is the convention M1, M2, M5,
M9 and tags (below) stand on. It is also what the migration must know about: an ETL that renames an entity has to
rewrite these columns, so the registry is its list. Cost: none.

### M4. Policies and settings (47 entities)

33 `*Policy` and 14 `*Setting` entities, all but three new, in three forms:

- A wide typed row per organization or other owner, dated: about thirty, eleven of them keyed by the owner and
  `fromDate` and the rest by a sequenced id. Some carry `changeReason` and `changedByUserId`, some
  `createdByUserId`, some a `previous*Id` chain, some none.
- A name and a value: `PartySetting` with `PartySettingType` (legacy, typed and validated), `ProductStoreSetting`,
  `WorkEffortSetting`, and in the framework `AgentCodeSetting`, `AgentProjectSetting`, `DevAideSetting`,
  `AgentCodePolicy`, `InstancePreference` with its registry `InstanceSetting`.
- One undated row per organization with a column per switch: `PartyAcctgPreference` (45 fields, 23 new).

Proposal, not a merge into name and value (the typed columns are worth keeping): one form for the first group, a
sequenced id, `organizationPartyId` and any narrower scope as fields, `fromDate`, `thruDate`, `changeReason`,
`createdByUserId`; the rule that a setting the product's code reads is a typed column on its domain's policy, and a
setting an add-on or a customer defines is a `PartySetting`; and in the framework, the three instance-wide name and
value tables (`AgentCodeSetting`, `DevAideSetting`, `AgentCodePolicy`) become `InstancePreference` rows described by
`InstanceSetting`. Cost: none, except `ProductStoreSetting`'s key (K1).

### M5. Approvals and decisions (about a dozen forms)

`PeopleApproval` with `PeopleApprovalPolicy` and `PeopleApprovalDecision`; `PurchaseApprovalPolicy` and
`PurchaseApprovalDecision`; `SalesApprovalPolicy` with the legacy `OrderDecision` (ten fields added);
`ReturnAuthorizationDecision`, `OrderChangeDecision`, `WarrantyDecision`, `CreditHoldDecision`, `MarketingDecision`,
`MethodReleaseDecision`, `WorkEffortApproval`, `BudgetReview`; and the same facts as columns on the document
(`approvedByUserId`, `approvedDate`, `isSelfApproved`, `approvedRevision`) on `Invoice`, `PaymentRun`,
`ProductStandardCost`, `WorkCenterRate`, `ProductionDowntime` and others. They share a subject and its revision, the
policy in effect, the outcome, who decided as a user and as a party, when, why, an operation key and a superseded
date. Separation of duties is kept beside them as text lists of user ids (`changedByUserIds`, `draftedByUserIds`,
`preparedByUserIds`).

Proposal: one Mantle approval model generalized from `PeopleApproval` (it already has the subject as an entity name
and id with a revision, ordered steps by policy, and one decision per step): `ApprovalPolicy` (steps), `Approval` (a
request on a record at a revision), `ApprovalDecision`. A domain's extra facts (a warranty's coverage, a credit
decision's exposure) go in an extension keyed by the decision. One model gives one list of what waits for a user and
one rule for who may not approve their own work. Cost: none, except `OrderDecision` and `BudgetReview`, which are
ETL. The largest merge here in work and in value. Decision [Q4](#8-decisions).

### M6. Operation keys, receipts and previews

`operationKey` is a field of 59 entities in four types (`text-medium` 23, `text-short` 20, `id` 13, `id-long` 3), with
a unique index that includes it on six. Beside it: `idempotencyKey` (6), `requestKey` (3), `clientRequestId`,
`eventKey`, and four receipt entities, `OperationResult [operationKey]` in the framework, `PostingOperation` and
`ProductCatalogOperation` in Mantle, `ForumOperationReceipt`, and `ClientRequestRef [userId, serviceName, clientRef]`.
Four "review, then confirm what was reviewed" entities share another shape (`inputFingerprint`, `requestJson`,
`resultJson`, an expiry, the user): `PaymentReview`, `JournalPreview`, `AssetRevaluationPreview`,
`ProductCostCalculation`.

Proposal: one field name and one type; a unique index wherever the key is what makes a retry safe (the 53 without one
are to be read: each either relies on a receipt entity or can race); the framework's `OperationResult` as the one
receipt (the Mantle ones become extensions keyed by it or go); one preview entity. Cost: none.

### M7. Queues, deliveries and retries

A row waiting to be sent, with tries and a lease, exists as `ServiceOutbox`, `PushOutbox`, `EdgeQueueItem`,
`EdgeMailDelivery`, `ChatBridgeDelivery`, `AgentPushDelivery`, `AgentWebhookDelivery`, `ReportRecipientDelivery`,
`AlertRecipientDelivery`, `EmailRemoteChange`, in Mantle `MessageDelivery` (with attempt, receipt and report),
`ForumOutbox` and `ForumDelivery`, `CampaignRecipient`, `StoreItemFulfillment`, and the legacy `SystemMessage`. The
fields have drifted: `attemptCount` (23 entities), `attempts`, `tries`, `placementTries`, `failedTries`;
`nextAttemptDate`, `nextTryDate`, `nextRetryDate`, `nextCheckDate`; `leaseOwner` with `leaseExpiresDate`, `leaseUntil`,
`leaseUntilDate`, `claimKey`; `lastError`, `lastErrorText`, `failureMessage`.

Proposal in two parts. In Mantle, `MessageDelivery` is the one record of a message to a recipient on a channel, and
the forum's deliveries and the dunning, quote and registration notices use it (`CampaignRecipient` already links to
it). In the framework, one field set for a retried row (`attemptCount`, `nextAttemptDate`, `lastAttemptDate`,
`lastError`, `leaseOwner`, `leaseExpireDate`), checked by the lint, and a read of which of the ten could be
`ServiceOutbox` rows. Cost: none.

### M8. Small repeated mechanisms in the framework

| What | Entities | Proposal |
|---|---|---|
| Named locks and leases | `ServiceJobRunLock`, `ScreenScheduledLock`, `AlertRuleLock`, `MonitorScopeLock`, `CallLimitLock`, `LlmQuotaLock`, `EdgeSenderLock`, `AcmeOrderLock`, `GitLease`, legacy `ServiceParameterSemaphore`; the expiry is `leaseExpireDate`, `leaseUntil`, or an integer `claimedUntil` | One `NamedLock [lockScope, lockKey]` with holder and expiry: one place to see and clear a stuck lock. `ResourceLock` (WebDAV), `GitLfsLock` and `ArtifactTarpitLock` are features and stay. |
| Attempt counters and rate windows | `AccountAttempt [bucketId]`, `VoiceAuthFailure`, `VoicemailPinFailure`, `KioskAttempt`, `SmsSendCount`, `ChatBridgeMediaDay`, `MapProviderDayCount` (the day is a `date` in one and text in two) | One counter by bucket and window, as `AccountAttempt` already is. |
| One-use codes and tokens | About 20: `UserAppCode`, `RegistrationChallenge`, `ClientPairingCode`, `EdgePairingCode`, `ChatAddressLinkCode`, `SqlRunToken`, `ForumOptOut`, `ForumReplyToken`, `MarketingTrackingToken`, `SubscriptionRequestToken`, `ContactListToken` and more; named `tokenHash` (19), `tokenDigest`, `codeHash`, `capabilityDigest` | One name for the stored hash and one for the expiry everywhere. One entity for the simple ones (a hash, a purpose, a subject, an expiry, a used date), the purpose part of the lookup so a token of one kind is never taken as another; the capabilities with state of their own stay. A security change: review it as one. |
| Import staging | `AttendanceImport` and rows, `PayrollExchangeBatch` and rows, `AudienceImport` and items, `StatementImport` (rows as JSON), `CurrencyRateImport`, beside the framework's `EtlRun` and `EtlRunError` | A file import with an outcome per row is an `EtlRun` with rows; the domain keeps its header facts in an extension keyed by the run. The large importers (Overture, forum, Smithy) stay. |
| Shares and members | `CalendarShare`, `ContactBookShare`, `ResourceShare`, `ResourceDriveMember`, `EmailAccountUser`, `TerminalSessionShare`, `AgentProjectMember` | One field set (`userId`, `userGroupId`, `permissionEnumId`, `fromDate`, `thruDate`) and a sequenced id; not a merge, since each is read on its own hot path. |

Cost: none for all of these.

### M9. Reuse that is missing in Mantle

- **Status flow.** `CaseStatusMapping` and `CaseTransition` (a workflow, a status, a status it may move to, flags)
  repeat `StatusFlow`, `StatusFlowItem` and `StatusFlowTransition`, with the workflow an enumeration. Proposal: a case
  workflow is a `StatusFlow`, the labels and flags in extensions keyed as the flow's rows are.
- **An organization's view of a shared value.** `MarketingVocabulary`, `ReturnReasonPolicy`, `ServiceRequestType`,
  `ProductionReason`, `CaseStatusMapping` and `MaintenanceLookupApplicability` each say that an organization uses a
  shared enumeration or status value, under its own label, in its own order, from a date. Proposal: one
  `OrganizationEnumeration` for the label, order, dates and customer-facing text, the domain's extra flags in an
  extension.
- **Status against enumeration.** A lifecycle is `statusId` to a `StatusItem` on 182 entities, `statusEnumId` or
  `stateEnumId` to an enumeration on 38, and a bare `state` on 23 (14 typed as an id, 9 as text). Proposal: a
  lifecycle is always a `StatusItem` named `statusId` (it gets a flow, transitions and the audit of each change); an
  enumeration classifies.
- **Tags.** Six models: `RequestTag`, `ForumTag` with `ForumTopicTag`, `ResourceTag`, `AgentConversationTag`,
  `EmailLabel`, `WorkEffortCategoryAppl`. Proposal for Mantle: one tag on any record under M3.
- **Holds.** `OrderHoldReason` and `InvoiceHold` are one shape (placed by, released by, a reason, a comment).
- **Consent and suppression.** Whether a message may go to someone is answered by `PartyConsent`, `ContactListParty`'s
  status, `MessageSuppression`, `SubscriptionRequest`, the framework's `SmsOptOut`, `ForumOptOut` and
  `ForumDeliveryPreference`. Proposal: `PartyConsent` (a party and a purpose) and `MessageSuppression` (a destination)
  are the two records every sender checks; the others write them.
- **Repeated billing.** Four ways: `OrderHeader`'s `recur*` fields, `InvoiceSchedule` with its occurrences,
  `StoreRecurringContract` with its renewal occurrences, and the legacy `Subscription`. This needs a design decision
  before the release more than a merge; it is for the accounting and commerce domain pass.
- **Working hours.** `WorkingSchedule` with lines (people), `CommsSchedule` with rules (calls, in the framework) and
  the calendars that service levels and work centers name.

### M10. Parallel legacy and new models

Where the port built a new model beside a legacy one, the migration cannot be designed until each legacy entity is
one of: still the record, history the ETL fills and nothing writes, or converted by the ETL and removed.

| Area | Legacy (times named in code) | New |
|---|---|---|
| Payroll | `PayrollAdjustment` (40) and its details, `EmploymentPayHistory` (44), `EmploymentPayDetail` (22), `EmploymentSalary` (57), `PayGradeSalary` (17), `PayrollAllowance`, `PayrollStdDeduction` | `PayrollComponent`, `PayrollStructure`, `PayrollGroup`, `PayrollRun`, `Payslip`, `PayrollInput`, `PayrollObligation` (23 entities) |
| Leave and benefits | `EmploymentLeave` (29), `EmploymentBenefit` (13) | `LeavePolicy`, `LeaveRequest`, `LeaveLedgerEntry` (8 entities) |
| Prices | `ProductPrice` (383), `ProductPriceModify` (17) | `ProductPriceList`, `ProductPriceRule` |
| Bills of material | `ProductAssoc` (102) | `ProductBom`, `ProductBomItem` (with `legacyAssocKey` and `legacyImportComplete`: a conversion already designed) |
| Standard cost | `AssetStandardCost` (4) | `ProductStandardCost` and its components |
| Paid access | `Subscription` (269), `SubscriptionDelivery` | `StoreRecurringOffer`, `StoreRecurringContract`, `StoreRenewalOccurrence` |
| Order approval | `ProductStoreApprove` (11), `OrderDecision` (52) | `SalesApprovalPolicy` |
| Tracking | `TrackingCodeVisit` (21) | `MarketingTrackingEvent`, `MarketingOutcomeLink` |

Eighteen legacy Mantle entities are named nowhere in any service, screen, script, data file or Rust source:
`BillingAccountTerm`, `BitcoinWallet`, `PayPalAccount`, `FacilityGroupMember`, `OrderServiceJobRun`,
`ReturnSystemMessage`, `ShipmentSystemMessage`, `AgreementItemEmployment`, `AgreementItemGeo`, `ProductClassContent`,
`ProductClassDimension`, `ProductClassFeature`, `ProductClassFeatureGroup`, `ProductClassUomDimension`,
`ProductParameterOption`, `ProductParameterProduct`, `ProductWorkEffort`, `AssetPaymentMethod` (and in the framework
`UomGroupMember` and `EntitySyncRemove`). They are candidates to leave the model: removing an entity is free now and
not possible later. The count is by name, so each is checked before it goes, and a Java deployment may hold rows in
them, which the ETL then leaves behind. Decided ([Q5](#8-decisions)): each one the domain read confirms unused is
commented out in its definition file, not deleted, so the legacy definition stays to be read.

### M11. Entities defined ahead of their code

44 of agent-code's 56 entities are named in no service, screen, script or Rust source; its plan is a design, not built
([agent-code](agent-code/README.md)). Their tables are made in every database, and they will change when the code is
written, which after 0.1.0 means the kind of change section 2 refuses. Proposal: an entity enters the model with the
code that writes it; these stay in the design until then. Decided ([Q6](#8-decisions)): out until built.

## 5. Denormalized, derived and redundant fields

### D1. Scope columns: already the practice, not yet the rule

The new model repeats the owning scope on each row instead of joining to it: `organizationPartyId` on 218 entities
(36 legacy), `siteId` on 89, the people set (`partyRelationshipId`, `partyId`, `organizationPartyId`,
`departmentPartyId`) on about 40 HR entities, `rootWorkEffortId` beside `workEffortId`. This is the denormalization a
flexible model needs: a row filter, a report or a customer's own entity selects by one column with no join, and the
value never changes after the row is made, so there is nothing to keep in step.

The legacy documents do not follow it: `OrderHeader` and `Request` have no organization, `OrderPart` and `ReturnHeader`
have `vendorPartyId`, `Invoice`, `Payment` and `Shipment` have a from and a to party, `WorkEffort`, `Asset`, `Product`
and `Facility` have `ownerPartyId`, `AcctgTrans` and `Agreement` have `organizationPartyId`. The port already added
`financeOrganizationPartyId` and `financeDirection` to `Invoice` for this reason.

Proposal: state the rule (a transactional entity carries the organization it belongs to, set when it is made and never
changed), give it to the document headers that lack it as an added field the ETL fills from the roles, and have the
lint check that a field of the set is never updated. Adding the field is safe at any time; deciding it now lets the
filters and documents be written once. Decision [Q7](#8-decisions).

### D2. Lists of ids in a text field (40 fields)

`invoiceIds` on `CollectionActivity`, `CollectionPromise` and `DunningNotice`; `closingAcctgTransIds`; `facilityIds` on
`PlanSchedule` (while `PlanningRunFacility` is a proper join); `eligiblePartyIds`, `queueIds`, `typeEnumIds`,
`wikiSpaceIds`, `requestCategoryIds`, `allowedReasonEnumIds`, `electedComponentIds`, `bundleGroupIds`. They cannot be
joined or constrained, "which notices name this invoice" is a text search, and 22 of them are `text-medium`: the list
is cut at 255 characters, six ids of forty.

Proposal: a join entity for each list of record ids, keyed `[owner, member]`, the stable natural form. A list of
enumeration values that is only read as a whole may stay, as `text-long`. The user-id lists kept for separation of
duties go with M5.

### D3. JSON fields (226 in 153 entities)

Sixty-nine are in the agent entities and 26 in chat, where a payload from outside is kept as it came: the right use,
and a good way to stay flexible. Three things to fix before the release:

- **Type.** 144 are `text-very-long`, 74 `text-long` and 8 `text-medium`. JSON in a bounded column fails when it
  grows. Proposal: every JSON field is `text-very-long`.
- **Name.** Structured text also hides without the suffix: `inputValues`, `parameterValues`, `profileValues`, `config`,
  `options`, `memberList`. Proposal: the `Json` suffix always.
- **Ids inside.** Where the JSON holds rules that name records (`EmailRule.conditionsJson` and `actionsJson`,
  `CampaignSend.audienceJson`, `MarketSegmentFilter.filterJson`, `StoreCheckout.policyJson`, the import mappings), an
  id in it is invisible to the migration, to a party merge and to search. `ServiceAssignmentCondition` shows the other
  way, typed rows. Proposal: rules with record ids are rows; where JSON stays, it has a documented shape with a
  version in it.

### D4. Derived values on the row a user edits

Three kinds, with different answers:

- A total frozen on an issued document (`Payslip` amounts, `PayrollRunEmployment`, `InvoiceDueSchedule`,
  `StatementImport` counts): not derived once issued. Keep.
- A running total kept in the writer's transaction (`Asset.quantityOnHandTotal`, `Invoice.unpaidTotal`,
  `Payment.unappliedTotal`, `GlAccountOrgTimePeriod`): needed for locking and speed. Keep.
- A summary a job or a read recomputes, and "last used" stamps: `MarketingCampaign.qualifiedLeadCount` with
  `summaryDate`, `EmailFolder.unreadCount` and `totalCount`, `ChatCalEvent`'s answer counts, `EmailRule.matchedCount`,
  `StoreDownloadGrant.downloadCount`, and `lastUsedDate`, `lastSeenDate` and use counts on about 30 credential and
  configuration rows (`UserLoginKey`, `UserAppPassword`, `DeviceCredential`, `WebPushSubscription`, `LlmApiClient`,
  `GitCiSecret`, `AgentSkill`). Each write to them changes a row whose other fields are configuration: audit noise, a
  bumped `revision`, a cache entry dropped (`AgentTrigger` is cached and holds `runCount`, `failureCount` and
  `lastRunDate`), and a write on what should be a read.

Proposal for the third kind: the legacy model's own answer, `ProductCalculatedInfo [productId]`: a companion entity
keyed by the owner for what is recomputed. Moving a meaning between entities is unsafe later, so the list is settled
now.

### D5. Values copied for the record: keep, but type them

Copies taken when a document is made are right and stay: the exchange rate set (`exchangeRate`, `exchangeRateDate`,
`exchangeRateSource`, `exchangeRateToUomId`) on `Invoice`, `Payment`, `AcctgTrans` and `Asset`; the entered quantity
set on `AssetIssuance`, `AssetReceipt` and `ShipmentItemSource`; `policyFromDate`, `templateAsOfDate`,
`agreementRevision`. One fault: `exchangeRate` and `CurrencyRateProposal.conversionFactor` are `text-short`, a decimal
kept as text, presumably because `number-decimal` has six places and the legacy `UomConversion.conversionFactor` is a
float. Proposal: a dictionary type for an exact rate (a decimal with twelve or more places) used by all of them; a
type cannot change later.

### D6. Stamps and their names

Every entity has the framework's `lastUpdatedStamp`. There is no automatic created stamp, so 191 entities have
`createdDate`, 30 `createdAt`, 87 `createdByUserId`, and 73 fields set themselves with a `default`. Who last changed a
row is `changedByUserId` (30), `lastUpdatedByUserId`, `lastModifiedByUserId`, `lastEditedByUserId`, `updatedByUserId`,
`lastChangedByUserId` or `changedBy`, with `changedDate`, `lastUpdatedDate`, `lastModifiedDate`, `updatedAt` beside the
automatic stamp. 71 entities carry `changeReason` while the practice is that a change's reason belongs to its audit
row ([Practices-App-Dev](../docs/dev/Practices-App-Dev.md)).

Proposal: two names, `createdDate` and `createdByUserId`, which the entity engine fills on create when an entity has
them; no hand-kept "last changed" fields (the stamp and the audit log have it); `changeReason` as a column only on a
dated row, where it says why that version exists.

## 6. Names and types

All of these are renames or retypes: free now, refused later. None has a migration cost beyond the handful of legacy
fields noted.

| What | Now | Proposal |
|---|---|---|
| A moment | `*Date` on 2,155 fields; `*At` on 93, all in forum, smithy, public and `moqui.security.public` | `*Date` for a date-time, `*Day` for a date (HR's `fromDay` is the good form; five `fromDate` fields are dates) |
| Expiry | `expireDate` 39, `expiresAt` 15, `expiresDate` 10, `expiryDate` 2, `expireTime`, `expireStamp`; five are integer milliseconds | `expireDate`, a date-time |
| On or off | `disabled` 61, `enabled` 16, `active`, `isEnabled`, `isActive` | `disabled` |
| A flag | `isX`, `xFlag` (`defaultFlag`, `foldFlag`), `xIndicator` (`blindIndicator`), bare (`bookable`, `late`) | one form |
| Free text | `comments` 58, `note` 14, `noteText` 9 | `comments` |
| A class in a string | 144 fields with no `EnumId`: `reason` 49 (text, fine), `state` 23, `kind` 13, `source` 12, `action` 9, `outcome` 8, `mode`, `role`, `phase` | An enumeration when a user sees, labels or extends it; a short code, named `*Code`, when the code owns a closed set |
| A revision | `revision` on 59 entities, `version` on 15, while the engine's `optimistic-lock` is set on 3; `sourceRevision` is an integer, short text, text or long text by entity | one concurrency field and one type; a document's business revision named for the document (`orderRevision`) |
| A hash | `*Hash` 102, `*Digest` 22, `*Fingerprint` 18 | `*Hash` |
| A second sequence | `*SeqId` as an id (193), `*Seq` and `*SeqNum` as an integer (about 90) | `*SeqId` for a padded id, `*Seq` for an integer; both stay, named apart |
| An id with no relationship | 1,941 `id` fields have no relationship to the entity they name: `createdByUserId` 79, `userId` 66, `organizationPartyId` 65, `partyId` 35; 197 new entities have no relationship at all | every id field has a relationship, `one` or a stated `one-nofk`: integrity, load order for the ETL, joins in documents and names in forms. A foreign key added later is one of section 2's unsafe changes |

## 7. Framework support

- **F1. A model lint** (`moqui lint --entities`): the rules of sections 3, 5 and 6 as checks, so they hold after the
  cleanup. A date or a path in a key; a key name shared by entities that are not extensions; a JSON field that is not
  `text-very-long` or lacks the suffix; a list of ids in text; the name sets of section 6; an id field with no
  relationship; an entity nothing names. The numbers in this plan came from a throwaway script over the definitions;
  the lint is their durable form.
- **F2. A compatibility check**: the model at HEAD against the model at the last release, refusing every row of
  section 2's right column. The entity facade already compares a model with a database (`SchemaDiff`); this compares
  two models. It belongs in `./moq release-audit` and in CI once 0.1.0 is tagged. It is what turns the goal from a
  practice into a test.
- **F3. A way to retire**: `deprecated` on an entity and a field. The table and column stay, the lint refuses a new
  use, and the data tools hide it. After 0.1.0 this is the only way anything leaves the model.
- **F4. Created stamps filled by the engine** ([D6](#d6-stamps-and-their-names)) and **an exact rate type**
  ([D5](#d5-values-copied-for-the-record-keep-but-type-them)).
- **F5. The migration map**: each change this review makes to a legacy entity is recorded as it is made, in
  [Moqui-Java-Migration](../docs/dev/Moqui-Java-Migration.md), in one table (Java entity and key, MR entity and key,
  how a row maps). It starts with what section 1 lists. The ETL set is then written from the table, not from a diff
  taken later.

## 8. Decisions

Made by the user on 2026-12-12. Where a section above proposes otherwise, this is what holds.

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

In order, each stage complete before the next where it depends on it:

1. **The decisions above.** Made.
2. **The rule and the lint (F1, F3)**, with today's violations as its first report. From then no new entity makes the
   list longer.
3. **A read of each domain** against sections 3 to 6, entity by entity with its services: party and communication;
   accounting and ledger; order, sales, shipment and facility; product and inventory; work, production and
   maintenance; request and support; people; marketing, forum, public and Smithy; and the framework in three parts
   (security and server; resource, screen and mail; chat, calls, agents and maps). Each produces the exact list of
   changes for its domain and its rows of the migration map, in one file each under
   [data-model-review/](data-model-review/). This pass read keys, field lists and descriptions; the domain read is
   where a proposal is confirmed or dropped.
4. **Changes to new entities** (no migration cost), a domain at a time: key names (K3), dates and dimensions out of
   new keys (K1, K2), names and types (section 6), JSON and lists (D2, D3), extensions (K5), the merges of M4, M6, M7,
   M8.
5. **Changes to legacy entities**, each with its row in the migration map: the 79 legacy date keys (K1), the ledger
   configuration keys (K2), identification (K2), content and notes (M1, M2), the parallel models (M10).
6. **The compatibility check (F2)** switched on at the 0.1.0 tag.

Stage 3 is the large one. Done by subagents it is eleven reads of roughly 300,000 to 500,000 tokens each, 3 to 5
million in all; it is to be run two or three at a time with the results checked between batches, not at once.

## 10. What the domain reads found

Kept current as each read finishes. The detail and the evidence are in each domain's file; this is what changes the
sections above, and the decisions the reads raised.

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
"checked" means the cited code was read a second time for this plan. None was reproduced on a running server.

**Security and access**

| | Fault | Evidence | From | State |
|---|---|---|---|---|
| S1 | A host terminal session finds the OS account it runs as by the Moqui username alone (`TerminalOsAccount [username, fromDate]`), and a username can be edited. A user later given a username that had an OS account mapped runs host programs as that account; a renamed user loses the mapping and the shares. Proposed fix: key the terminal entities by `userId`. | `crates/moqui-host/src/term/host.rs:427-436`; `runtime/components/base/tools/screen/System/Security/UserAccount/UserAccountDetail.xml:209` | [Framework-Content](data-model-review/Framework-Content.md), 2 | The lookup checked; the rename path read only |
| S2 | My Account shows the parties of a request every `RequestNote`, including the notes services write ("Sender not verified", "Held for review"), so a sender reads the note about themselves. | [Request](data-model-review/Request.md), 3 (audience) | Request | Read |
| S3 | Self-approval is refused unevenly. Budget approval refuses only the budget's creator, not someone who edited the draft. In production, loss, downtime, overproduction, substitution, amendment, schedule override and staged release are approved on the permission `PRODUCTION_SUPERVISE` alone, by the person who reported them, in the same call. Of work's fourteen approval forms only the maintenance procedure refuses its author. | `service/mantle/other/Budgets.js:191-193`; `service/mantle/work/ProductionQuantities.js:594`; `work/ProductionChanges.js:315`, `:336` | Accounting 9; Work 3 | Read |
| S4 | `BusinessDataset.fieldSeqIds` and `conditionSeqIds`, the list of a data document's fields and conditions that a dataset's steward may change, are `text-medium`: cut at 255 characters. | `runtime/components/base/framework/entity/ReportEntities.xml:46-49` | Framework-Content 6 | Read |
| S5 | The forum and Marketing share no suppression: an address that hard-bounced or opted out on one is still mailed by the other. Decision R11 closes it. | [Marketing-Public](data-model-review/Marketing-Public.md), 3 | Marketing-Public | Read |
| S6 | `GitDeployment.fetchTokenHash` is VARCHAR(63) for a 64-character hash. | [Framework-Content](data-model-review/Framework-Content.md) | Framework-Content | Read |
| S7 | A request's reporter is taken from any `Reporter` row, ended or not. | `service/mantle/request/RequestServices.xml:1373` | Request 9 | Read |
| S8 | The entity audit log does not log deletes, and nothing ties the field rows of one update together. | [Framework-Core](data-model-review/Framework-Core.md), the audit log | Framework-Core | Read |
| S9 | `ChatUserBlock` and `XmppBlockedJid` do not read each other: a block made in one client does not hold in the other. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Read |

**Retries that can write twice** (a key found by a read, then a create, with no unique index or lock)

| | Fault | Evidence | From | State |
|---|---|---|---|---|
| T1 | `ExpenseClaim` creation: two first calls with one key make two invoices and two claims. | `service/mantle/humanres/Expense.js:260-265` | People 3.6 | Read |
| T2 | `PeopleCase` creation: two creates with one key both pass the read. | `service/mantle/request/PeopleCases.js:420-425` | Request 3 | Read |
| T3 | `PaymentReview`: "a key another review used" is a count with no lock or index; two reviews confirmed at once under one client key both pass. | `service/mantle/account/PaymentServices.xml:2953-2958` | Accounting 3.6 | Read |
| T4 | The operation keys of `MaintenanceWorkOrder`, `WorkEffortProcessPolicy`, `WorkEffortCheck`, `WorkEffortExecutionAmendment` and `MaintenanceSchedule`; a covering lock was traced for the first two only. | [Work](data-model-review/Work.md), 3 (operation keys) | Work | Read |
| T5 | `DeviceCredential.operationKey` and `RecoveryAction.idempotencyKey`. | [Framework-Core](data-model-review/Framework-Core.md), the operation record | Framework-Core | Read |
| T6 | People's creates in general use a find by key and user with no unique index. | People 3.6 | People | Read |
| T7 | `EmailRule.matchedCount` loses counts when two runs of the rules overlap. | [Framework-Content](data-model-review/Framework-Content.md), 6 | Framework-Content | Read |
| T8 | `CallSession.idempotencyKey` is found then created with no lock or unique index: two starts can race. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Read |
| T9 | `AgentCodeEffect` and `AgentPushDelivery` claim rows by an update-all compare-and-set, the form a comment at `chat_bridge.rs:1547` says two members can both pass. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Read; the read did not verify it either |

**Wrong or dead behavior**

| | Fault | Evidence | From | State |
|---|---|---|---|---|
| B1 | The product account lookups find `ProductGlAccount` and `ProductCategoryGlAccount` by product or category and organization only and take the first row, ignoring `glAccountTypeEnumId`, which is in the key: two rows of different account types give an arbitrary account. Moqui Java does the same. | `service/mantle/ledger/InvoiceAutoPostServices.xml:678-691` | Accounting 9 | Checked |
| B2 | `GlAccountTypePartyDefault` is written by the posting defaults screen and read by no posting: a per-party account a user sets has no effect. | `service/mantle/ledger/AccountingSetup.js:93` | Accounting 9 | Read |
| B3 | The forum integration reads `ProductStoreProduct` with a find-one by store and product alone, which is not its key. | `service/mantle/forum/ForumIntegration.js:395-398` | Product 2 | Read |
| B4 | Carrier rating and checkout read shipping weight from `ProductDimension`, marked to be deprecated, while the catalog services write `ProductUomDimension`. | `service/mantle/shipment/ShipmentServices.xml:1944`, `:1949`; `shipment/CarrierServices.xml:1043` | Product 4 | Read |
| B5 | `create#Request` with one party as customer and client writes one `RequestParty` key twice. | [Request](data-model-review/Request.md), 9 | Request | Read |
| B6 | `AssetBookEvent.operationKey` is a 40-character column and the service accepts a key of 255. | `service/mantle/ledger/AssetBooks.js:243` | Product 3 | Read |
| B7 | `PartySetting.settingValue` (255 characters) holds JSON objects for the project settings. | [Party](data-model-review/Party.md), 3 (policies) | Party | Read |
| B8 | Git object ids are `text-short` (63 characters) and a key part; a SHA-256 id is 64. No SHA-256 repository is stored today, and a key's type cannot change after the release. | `runtime/components/base/framework/entity/ResourceEntities.xml:193` | Framework-Content 9 | The definition checked |
| B9 | Two push mirror mechanisms exist, both new. | [Framework-Content](data-model-review/Framework-Content.md), 9 | Framework-Content | Read |
| B10 | `UserLoginHistory`'s writer works around its date key: it skips a second row within a minute and on a taken key writes again a millisecond later. The sequenced id of K1 removes the need. | `crates/moqui-core/src/user/login.rs:644-667` | Framework-Core 2 | Read |
| B11 | Projects reads the `StatusUpdate` and `Message` event types the opposite way from cases when deciding what a client sees. | [Request](data-model-review/Request.md), 3 (audience) | Request | Read |
| B12 | A framework crate writes `TerminalSession` fields that only the optional agent-code component defines. | `crates/moqui-host/src/term/audit.rs:106-124` | Framework-Comms 9 | Read |
| B13 | `SmsSendCount.counterKey` is 40 characters and holds a prefix plus an id. | [Framework-Comms](data-model-review/Framework-Comms.md), 9 | Framework-Comms | Read |

## 12. The smaller questions

The questions the reads raised that are not in the decision tables above, each with its read's proposal. "Rec." is
this plan's recommendation where it adds to or differs from the read's. The detail and evidence are in the domain
file named.

**Approved by the user on 2026-12-12 from a spot check: every row takes its proposal, and the "Rec." where there is
one. Any of them may still be revisited: the user is letting the whole plan rest and will review it further before
any of the work starts.**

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
