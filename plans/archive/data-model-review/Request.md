# Data model review: request and support

The domain read of `mantle.request`, `mantle.request.requirement` and `mantle.request.support` for
[Data-Model-Review](../Data-Model-Review.md), in the form of [README](README.md). Read on 2026-12-12; nothing in the
model was changed.

Paths are relative to `runtime/components/addon/` unless they start with `crates/`. Short names: `ReqEnt`, `SupEnt`,
`RqmtEnt`, `ExtEnt` and `Views` are `RequestEntities.xml`, `SupportEntities.xml`, `RequirementEntities.xml`,
`RequestAndRequirementAndSupportExtensions.xml` and `RequestAndSupportViews.xml` in `mr-mantle/entity/request/`;
`req/` is `mr-mantle/service/mantle/request/`; `ReqSvc` is `req/RequestServices.xml`; `Cases` is
`req/SupportCases.js`; `CommSvc` is `mr-mantle/service/mantle/party/CommunicationServices.xml`; `boss-cs/` is
`mr-boss/service/ironstone/customerservice/`. The domain has 53 entities: 18 legacy (`mantle.request` 12,
`mantle.request.requirement` 6) and 35 new (26 of them `mantle.request.support`).

## 1. Summary

- Audience (R6): a case marks an internal message by the event's type or a `CpServiceInternal` purpose row, tested
  by five copies of one rule; Projects reads the same types the other way. One `audienceEnumId` serves both and files.
- Status flow: a case workflow can be a `StatusFlow` (nothing reads its rows by another date); the engine's status
  check ignores the flow. `CaseStatusMapping` is no organization's view of an enumeration (M9 dropped that merge).
- Preserve dated assignments and tags by period id. Count actual assignments. Keep organization scope on
  requests and requirements, subject to the confidential case rule in §6.
- Request's 14 added fields: 12 to `OrderChangeRequest [requestId]`, one to `WarrantyClaim`, `senderVerified` stays.
- Approvals: `OrderChangeDecision` maps cleanly; `WarrantyDecision` is an assessment, not an approval.
- Unused: of the six named only `RequirementBudgetAllocation`; five fields have no reader or no writer.
- Largest work: `RequestParty`'s key (49 service files, 54 tests), the audience field, the order change extension.

## 2. Keys

### Dated associations (Q1)

| Entity | Source key | Business match | Target or treatment | Evidence |
|---|---|---|---|---|
| `RequestParty` (legacy) | `[requestId, partyId, roleTypeId, fromDate]` | `[requestId, partyId, roleTypeId]` | `requestPartyId` | Every read but one is of current rows: the `date-filter` and `currentRows` reads of `Cases:82`, `req/Sla.js:78`, `:1258`, `req/Channels.js:425-482`, `boss-cs/Cases.js:228` (`thruDate` null). The one read by another date: `boss-cs/Reporting.js:650-658`, the case volume report's "assignments made", counts `Assignee` rows whose `fromDate` is in the period (`:706-709`). A case passed from A to B and back to A is three rows today and must remain three. Two reads take every row for its stamp, not its dates, and work with one row per key (`Cases:351-356`, `boss-cs/Cases.js:265-271`). No data file has two rows for one key (34 top-level rows of the components' `data/`; nested rows not checked). |
| `RequirementParty` (legacy) | `[requirementId, partyId, roleTypeId, fromDate]` | `[requirementId, partyId, roleTypeId]` | `requirementPartyId` | Written by `req/PurchaseRequests.js:518`, `mr-mantle/service/mantle/product/SupplyPlanning.js:1006`, `mr-mantle/service/mantle/work/ProductionSubcontracts.js:141-158`, `:204`. Read as current (`SupplyPlanning.js:1709`) or with no date at all (`:1692`, `:1769`, the first row of any date). Nothing reads by a date. |
| `RequestTag` (new) | `[requestId, tagEnumId, fromDate]` | `[requestId, tagEnumId]`, or a row of the record tag (section 3) | `recordTagId` after the merge | One writer, `set#CaseTags` (`Cases:696-720`). Readers take current rows (`Cases:706`, `req/Assignment.js:206`, `boss-cs/Cases.js:233`); `boss-cs/Cases.js:372` and `:736` not read. |

**Assignments made.** Count Assignee periods by start (`boss-cs/Reporting.js:650–658,706–709`).
A to B to A gives three assignments. Correcting the start of one assignment leaves three. Keep the audit
counts for status changes separate. Index the role and start for the report, and request, role and validity
for current reads. Check a gap and a future assignment. Exclude confidential cases from unauthorized views.

On return, create a new period. Resolve updates and ends by id. Check these writers:

| Entity | Service | Path and line | When a second row is made |
|---|---|---|---|
| `RequestParty` | `replace#RequestParty` | `ReqSvc:325-332` | Always when the new party is the current one (it ends the row and creates it again), and when the party held the role before. Called by `update#Request` (`ReqSvc:201-206`) and `mr-marble/screen/SimpleScreens/Request/EditRequest.xml:32`, `:37`. |
| | case assignment (`writeAssignee`) | `Cases:490-497` | A case assigned back to an earlier assignee. |
| | confidential case handlers | `req/PeopleCases.js:359-370`, `:677-688` | A handler removed and named again. |
| | maintenance triage | `mr-mantle/service/mantle/work/MaintenanceIntake.js:565-584` | The assignee had the role on an ended row. |
| | sales RFQ parties (`addParty`, `endParties`) | `mr-mantle/service/mantle/order/SalesQuoteRequests.js:108-123` | A party ended and added again. |
| | screens writing the row itself | `mr-marble/screen/SimpleScreens/Request/EditUsers.xml:24-28`, `EditRequest.xml:33`, `:40`, `Party/PartyRequests.xml:22-24` | Any add after an end; `updateParty` carries `fromDate` as a key. |
| | party merge | `mr-mantle/service/mantle/party/DuplicateServices.xml:1096-1107` | Moves every row of the merged party, ended ones too. |
| `RequirementParty` | `setRequirementSupplier` | `ProductionSubcontracts.js:141-158` | A supplier replaced and later named again. |
| `RequestTag` | `set#CaseTags` | `Cases:714-718` | A tag removed and added again. |

Creates on a request just made, which make no second row and only lose the `fromDate` parameter: `ReqSvc:55-65`,
`:293-295`, `:997`; `Cases:208-212`, `:556`; `req/Channels.js:1085`; `req/CaseRelations.js:564`, `:668`;
`req/SupportPortal.js:996`; `req/PurchaseRequests.js:226`; `mr-mantle/service/mantle/order/OrderChanges.js:695-697`,
`Sourcing.js:218`; `mr-mantle/service/mantle/work/ProductionDowntime.js:525`, `MaintenanceIntake.js:209-216`.
`create#Request` with `customerPartyId` and `clientPartyId` both set to one party writes the same key twice in one
call (`ReqSvc:62-65`), a key violation today and after.

Use an effective-date filter and enforce the expected role cardinality before taking a single row in
`ReqSvc:1373` (`Reporter`, `.one()` on a partial key) and `SupplyPlanning.js:1769` (`OrgInternal`, first row).

### Dated settings rows and events keyed by their time

No settings row of the domain is keyed by a date: all thirteen dated ones have a sequenced id already (section 3,
policies). One event is keyed by its time:

| Entity | Key now | Sequenced id | What refers to the row by its date |
|---|---|---|---|
| `RequestNote` (legacy) | `[requestId, noteDate]` | leaves the model (Q3) | `mr-marble/screen/SimpleScreens/Request/EditRequest.xml:98-101` (update by `noteDate`). Six of the seven writers pass `noteDate` as now (`ReqSvc:954`, `:995`, `:1111`; `req/Channels.js:591`, `:1057`; `mr-mantle/service/mantle/order/SalesQuoteRequests.js:1045`); two notes of one request in a millisecond collide. |

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule of the business? | Proposed |
|---|---|---|---|
| `RequestParty`, `RequirementParty` | `[..., partyId, roleTypeId]` | Each role can recur. | Index role with the business match and dates. Identify each period by id. |
| `ServiceLevelPolicy` (new) | `[serviceLevelPolicyId]`; dimensions `requestCategoryId`, `requestTypeEnumId`, `customerPartyId`, `agreementId` as fields | The one real "most specific row" table of the domain, and already in the proposed form: `selectPolicy` filters the rows in effect and ranks them (`req/Sla.js:150-161`). | As is. |
| `ServiceRoute`, `ServiceAssignmentRule`, `ServiceKnowledgeSource` | sequenced ids, the scope as fields | The same form (a source by the longest `pagePathPrefix`, `SupEnt:575-576`). | As is. |
| `ServiceLevelTarget` | `[serviceLevelTargetId]`, with `serviceLevelPolicyId` and `priorityBandEnumId` | One target per band of a policy row (`targetOf` takes the first, `req/Sla.js:163`). | `[serviceLevelPolicyId, priorityBandEnumId]` would be the honest key; left, since a sequenced id is safe. Its own `fromDate` and `thruDate` repeat its policy row's ("dated with it") and can go. |
| `ServiceAssignmentCursor` | `[rootAssignmentRuleId]` (was `rootRuleId`) | An extension keyed by a rule's first row. | The key is an `assignmentRuleId` under another name: see K3. |
| `PlanSchedule` | `[planScheduleId]`, once `[organizationPartyId]` | `PlanningRun` is per organization and facility set, so a second schedule for another plant was a key change. | Done (#6): `organizationPartyId` a field. A facility is the schedule's that names it, else of the one that names its nearest parent, else of the one that names none (the rest), so it is in one whatever is moved. `PlanningRunFacility` has every facility a run netted and the run that took it over, so it is in one current plan. A closed facility (its `closedDate` reached) is planned no more; a run reads the released methods it nets as the plan's own (`Boms.js` `planningExplosion`), so a runner without `METHOD_VIEW` no longer turns another plan's makes into exceptions (December 15). |

### Key names shared with an unrelated entity (K3)

All new entities. No Java conversion needed.

| Entity | Key now | Shared with | New name |
|---|---|---|---|
| `CaseRelationItem` | `[caseRelationId, itemSeqId]` | `TransferItem`, `ProductCatalogOperationItem`, `MethodReleaseItem` | `caseRelationItemSeqId` |
| `ServiceAssignmentCondition` | `[assignmentRuleId, conditionSeqId]` | a framework entity in `EntityEntities.xml` | `assignmentConditionSeqId` |
| `FeedbackFollowUp` | `followUpId`; `invitationId` to `FormInvitation` | `invitationId` is shared by three (the Party read) | `feedbackFollowUpId`, `formInvitationId` |

Not shared, but not named for the entity: `InventoryRequestAllocation.allocationId` to
`inventoryRequestAllocationId`, `ServiceTeamParticipation.participationId` to `serviceTeamParticipationId`,
`FeedbackDeliveryPolicy.feedbackPolicyId` to `feedbackDeliveryPolicyId`, `ServiceAssignmentCursor.rootRuleId` to
`rootAssignmentRuleId` (and the same field on `ServiceAssignmentRule`, with `previousRuleId` to
`previousAssignmentRuleId`; `ServiceLevelPolicy.previousPolicyId` to `previousServiceLevelPolicyId`).

Built (December 16, K3 batch 4D): all of them, with the cursor's and the rule's `rootAssignmentRuleId`, and
`FeedbackFollowUp.formInvitationId` beside the Party domain's rename of `FormInvitation`'s key. The services, BOSS's
Customer Service readers and the demo rule and cursor read the new names; service parameters and answers keep the old
ones (`conditionSeqId`, `followUpId`, `feedbackPolicyId`, `participationId`, the inventory request's `allocationId`
links, a rule's conditions in BOSS's list), mapped at the boundary. No REST path holds one of these keys (R34 applies to
none), and none is a Java entity. A database made before this change is cleaned and loaded again (R28).

### Extensions (K5)

Already in the form: `CaseProfile [requestId]` (a support case: written only by `ensure#CaseProfile` and
`create#Case`, `SupEnt:193-194`; 27 service files read it), `PeopleCase [requestId]` (a confidential case, type
`RqtHrCase`), `SavedReply [emailTextBlockId]`, `ServiceAssignmentCursor`.

The 14 fields the port added to `Request` (`ExtEnt:43-47`, `:80-90`, `:110-140`, `:167-171`):

| Fields | Implied by | Proposed | Readers and writers |
|---|---|---|---|
| `orderId`, `orderPartSeqId`, `orderChangeKindEnumId`, `expectedOrderRevision`, `customerConsentRef`, `cancellationReason`, `addressContactMechId`, `shipmentMethodEnumId`, `carrierPartyId`, `caseRequestId`, `changeAppliedDate` | `requestTypeEnumId` `RqtOrderChange` | `OrderChangeRequest [requestId]`, in `mantle.order` beside its services | `mr-mantle/service/mantle/order/OrderChanges.js` (save `:630-670`, list `:1406-1408`), `SalesOrderChanges.js`, `CustomerOrders.js`; the view `StoreOrderChangeView` (`Views:128-133`); `orderChangeKindEnumId` is named in 7 service files, 4 screens, 12 tests. |
| `changeSavedByUserIds` | `RqtOrderChange` | Goes with the approval (section 3): the authors of a revision are the one model's separation rule, not a text list. | Written `OrderChanges.js:670`, read `:596-604`. |
| `claimRevision` | `RqtWarranty` | `WarrantyClaim [requestId]`. One field today, but the rule is the point, and the claim's other facts are links (`ExtEnt:156-158`). | `req/Warranty.js:504-508` (written), `:136`, `:522-707` (checked); 3 service files, 1 screen, 9 tests. |
| `senderVerified` | No type: any request a public form filed (the project intake `ReqSvc:993-994` and a queue's form) | Stays on `Request`. | `Cases:357-366`, `req/SupportPortal.js:293`, `:661`; 7 service files. |

The cost of the order change move is not the 12 fields but the proposal's revision: it is the time of the last audit
row of those fields, found by `changedEntityName` `mantle.request.Request` and the request id
(`OrderChanges.js:48-58`, `:208-223`). The audit rows move to the new entity's name with the fields, and the stored
`OrderChangeDecision.sourceRevision` (that time in milliseconds) stays valid only if the audit history is kept under
one name. No ETL: all new.

`RequestItem` gained eight fields. `quantityUomId` and `costCenterId` are a purchase request line's and any line may
have them: stay. `changeActionEnumId`, `proposedUnitAmount` and `pickExceptionId` are an order change line's
(`ExtEnt:142-153`): `OrderChangeRequestItem [requestId, requestItemSeqId]`, with the same audit-log cost
(`OrderChanges.js:59-66`).

`CaseProfile` holds `assignmentRuleId`, `assignmentOutcomeEnumId` and `assignmentReason`, the last evaluation of the
assignment rules, audit-logged on update (`ExtEnt:207-212`). They are derived, but the row is written by the system
alone, so they stay.

## 3. Merges

### Content (M1, Q2)

| Entity | Fields beyond the shared set | Decision | What refers to it |
|---|---|---|---|
| `RequestContent` (legacy) | none | Merges (ETL), with one addition to `RecordContent`: the audience | See below. |

`RequestContent` is plain in its fields and not in its rules:

- **Its type is its audience.** A fixed list of six content types is what a request's customer side may see
  (`req/RequestContent.js:4-14`): a client on a project request, and the customer audience of a case's files
  (`req/CaseRelations.js:141`). The Support app shows a customer only `RqCntCustomerShared` (`req/SupportPortal.js:
  342-347`). `RqCntInternal` and `RqCntCaseSummary` never leave (`SupEnt:771-773`). Proposed: `RecordContent` has the
  same `audienceEnumId` as a communication event (below), and the list in code goes.
- **Another entity refers to its id.** `CaseRelationItem.requestContentId` (`SupEnt:851`; `req/CaseRelations.js:333`,
  `:612`, `:929`): becomes `recordContentId`; a new entity, no ETL. The customer's download takes the id as `fileId`
  (`req/SupportPortal.js:1153`).
- **Paths.** Five places build `<root>/request/<requestId>/content_<requestContentId>/<file>` (`ReqSvc:570`, `:960`,
  `:1004`, `:1397`; `req/SupportPortal.js:824`; `mr-boss/service/ironstone/client/ClientServices.xml:479`).
- **The registry.** It is a registered type ruled in code with its request (`RecordLinkTypes.js:54`; `CommSvc:2326`,
  `:2862`), and a confidential case's files are its people's alone (`CommSvc:2718`): that rule stays in code, keyed
  on the record the row names.
- Other writers: the case summary sent (`req/CaseSummary.js:193-200`), the published RFQ
  (`mr-mantle/service/mantle/order/SourcingServices.xml:158-179`), the mail intake (`ReqSvc:1395-1399`).

### Notes (M2, Q3) and the audience of a message (R6)

**How a case tells an internal note from a customer reply today.** No field of the event says it. Four mechanisms:

| Mechanism | Where it is set | Where it is read |
|---|---|---|
| The event's type. `Comment`, `Message` and `StatusUpdate` are "internal types". A note on a case is a `Comment` joined by `RequestCommEvent`. | `add#RequestComment` (`ReqSvc:400-418`), called for a saved reply's note action (`req/SavedReplies.js:305-308`, the text from `SavedReplyAction.noteText`) and for the reason of a status move (`Cases:682`). | Five copies of the rule: `req/CaseRelations.js:46`, `:133-140`; `req/SupportPortal.js:47`, `:314`; `req/CaseSummary.js:68-73`; `CommSvc:48`, `:59` (`find#PartyCommunicationEvents` with `audience` `customer`); `boss-cs/Channels.js:281-285`. |
| A purpose row, `CommunicationEventPurpose` `CpServiceInternal` (`SupEnt:459`), for an event whose type is not internal: a logged call marked internal. | `log#CaseCall` (`req/Channels.js:1009-1013`). | The same five places, each with its own find of the purpose row; and the rules of what counts as a response or a customer reply (`req/Sla.js:514`, `Cases:1037`). |
| The content type of a file (above). | `create#RequestContent`. | `req/RequestContent.js`, `req/SupportPortal.js:342-347`, `req/CaseRelations.js:141`. |
| A snapshot: `CaseRelationItem.audienceEnumId`, `CfaCustomer` or `CfaInternal`, "as it was on the source" (`SupEnt:842`). | A merge, split or follow-up (`req/CaseRelations.js:333-353`, `:603-612`, `:705`): computed from the two rules above for a message and a file; always `CfaInternal` for a linked record, a work item and a clock. | The merge and split previews and the lineage (`req/CaseRelations.js:190`, `:421`, `:455`, `:975`). |

Beside these, two enumeration types hold the same idea for other things: `CaseFieldAudience` (`CfaCustomer`,
`CfaInternal`) on a form field, `DbFormField.audienceEnumId`, and on a form purpose
(`mr-mantle/entity/moqui/FrameworkExtensions.xml:87-94`, `mr-mantle/entity/party/PartyEntities.xml:166`); and
`ServiceKnowledgeAudience` (`SkaInternal`, `SkaCustomer`, `SkaPublic`) on `ServiceKnowledgeSource.audienceEnumId`
(`SupEnt:583`, `:611-614`), read by the knowledge services (`req/Knowledge.js:24-25`, `:155`, `:187-190`).

**What a customer sees** (the PASS Support app, `req/SupportPortal.js:310-340`): of the case's `RequestCommEvent`
events, those not of an internal type, not cancelled, bounced or waiting, with no `CpServiceInternal` purpose, from
or to the customer's side (the customer, and the `Customer` and `Reporter` parties that are not staff, `:299-304`),
and for a staff mail only once sent. Files: `RqCntCustomerShared` only. Status: the workflow's `customerLabel`
(`:296-297`). `RequestNote` rows are not shown there at all.

**The type is not a safe marker.** Projects reads the same types the other way: a client contact never sees a
`Comment`, but does see "a status update posted for the client" and a message to or from the client
(`get#ClientRecordVisibility`, `CommSvc:1981-1984`), while the case rules call `StatusUpdate` and `Message` internal
whoever they are addressed to. And mr-marble's My Account shows a party to a request every `RequestNote` and lets
them add comments (`mr-marble/screen/MyAccount/User/Request/EditRequest.xml:36-39`, `:87`, `:143`). Three readers,
three rules.

**`RequestNote` today.** It has no internal flag (`ReqEnt:270-281`), unlike the other domains' notes.

| | `RequestNote` |
|---|---|
| Written by | Services only, each a system remark: the organization a public form's sender typed (`ReqSvc:954`, `:995`), "Sender not verified" (`ReqSvc:1111`), "Held for review" and "Dismissed in review" (`req/Channels.js:591`, `:1057`), an order change withdrawn (`mr-mantle/service/mantle/order/OrderChanges.js:808`), an RFQ declined (`SalesQuoteRequests.js:1045`); and mr-marble's `createNote` (`SimpleScreens/Request/EditRequest.xml:94`). None passes `requestItemSeqId`. |
| Read by | The held requests list, the latest note as the reason (`boss-cs/Channels.js:120-122`); the project request detail (`mr-boss/service/ironstone/projects/ProjectRequestServices.xml:803`); the timeline's note source (`CommSvc:2303`, `mr-boss/service/ironstone/shared/ChatterServices.xml:868`); mr-marble's two `EditRequest` screens. |
| Audience | Internal in BOSS: a client's filter hides the entity whole (`mr-boss/data/BossSetupData02Projects.xml:65`). Shown to the request's parties in My Account. So "Sender not verified: ..." is shown to that sender there: a fault to file. |

**Proposal: the enumeration.** One enumeration type for every audience field, seeded in `mantle.record` (R3):

| Value | Meaning | Today |
|---|---|---|
| `AudInternal` | The organization's own people who see the record. | A `Comment`; a `CpServiceInternal` purpose; `internalNote` `Y`; `CfaInternal`; `SkaInternal`; `RqCntInternal`. |
| `AudExternal` | Also the record's outside party, by the record's own rule: a case's customer side, a project's client contacts, an order's customer. | A mail, call or web message with the customer; `internalNote` `N`; `CfaCustomer`; `SkaCustomer`; the six customer content types. |
| `AudPublic` | Anyone who can reach the record's public page. | `SkaPublic`. No event on a case is public today. |

Rules that make one field serve case messages and legacy notes:

1. `CommunicationEvent.audienceEnumId` is set by the service that files the event on a record. Empty reads as
   internal, so a writer that forgets it fails closed.
2. The value says how far the entry may go, not who exactly: who the outside party is stays the record's rule
   (`customerSide` for a case, `get#ClientRecordVisibility` for a project). A drop-ship supplier reads an order's
   non-internal notes (the Order read), so the middle value is named external, not customer (R12).
3. A note is a `Comment` with `AudInternal`, a reply to the customer an `Email`, `Phone` or `WebSite` event with
   `AudExternal`, a call logged as internal a `Phone` event with `AudInternal` (the `CpServiceInternal` purpose goes).
   A status update for a client is `StatusUpdate` with `AudExternal`. The five copies of the type rule become one
   condition on the field, and the type keeps its own meaning: the channel.
4. Whether an event is a response for the service levels stays its own rule (`notResponses`, `req/Sla.js:44`,
   `CpAcknowledgement`): an acknowledgement is customer-visible and still no response.
5. `RecordContent`, `DbFormField`, `FormPurpose.fieldAudienceEnumId`, `ServiceKnowledgeSource` and
   `CaseRelationItem` use the same enumeration; `CaseFieldAudience` and `ServiceKnowledgeAudience` go. The relation
   item's value stays a snapshot (the event and the file are referenced, not copied, `SupEnt:798-800`).

#### The audience on existing events

An empty value reads as internal, so on the day the readers move to the field every event without one disappears from
customers and clients. Fill it once, before any reader changes, for the imported events and for those the import makes:

1. An event of a case takes today's case rule (`req/CaseRelations.js:133-140`): not an internal type and no
   `CpServiceInternal` purpose is `AudExternal`, else `AudInternal`.
2. An event of a project takes today's project rule (`get#ClientRecordVisibility`, `CommSvc:1981-1984`): never a
   `Comment`; a message from or to a client's party, and a status update posted for the client, is `AudExternal`.
3. An event on records of both kinds, which the two rules read differently (B11), takes `AudExternal` only where both
   let the outside party see it. It is reported, and a person decides.
4. Any other event, whose outside parties see it by being its from or to party or a `CommunicationEventParty`, takes
   `AudExternal` where such a party is not internal.
5. What no rule settles is `AudInternal` and reported with its record.

**The review codes** (`audienceReviewCode`), one set for the backfill of an existing database
([audience-backfill.sql](../../../crates/moqui-host/tests/fixtures/import/audience-backfill.sql)) and the importer of a Java snapshot
(`crates/moqui-tools/src/etl/snapshot/notes.rs`). An event with no code was settled by a rule.

| Code | Event | Audience given |
|---|---|---|
| `shared` | on a case and a project (rule 3), a confidential one too | external only where both rules allow it |
| `case` | of a case, with no type the case rule reads (rule 1 unsettled) | internal |
| `project` | of a project, that no client rule proves visible and not a `Comment`, or cancelled (rule 2 unsettled) | internal |
| `participants` | of neither, with no outside party proven (rules 4 and 5) | internal |
| `note_flag` | a converted note of a record outside parties read, with no internal flag in Java | internal |

A regression spec holds the backfill to the client's view: `mr-mantle/test/party/AudienceBackfill.spec.js` reads which
events a customer and a client see, applies the backfill to the same events with their audience cleared, and compares.

`WorkEffortUpdate.clientVisible` is the same fact under another name: whether a status update is for the client
(`work/ProjectServices.xml:364`, `:2575`, `:2835`). It becomes the audience of the update and of its event.

The client's row filters change in the same step (`mr-boss/data/BossSetupData02Projects.xml:37-43`):
`BOSS_PROJECT_CLIENT_CE` and `BOSS_PROJECT_CLIENT_CE_NOTE` add the audience to the party condition, and
`BOSS_PROJECT_CLIENT_WEU` reads it in place of `clientVisible`. So does every service that makes an event. Compare what
a customer, a client contact and a drop-ship supplier see before and after, record by record.

The conversion of a `RequestNote` row: a `CommunicationEvent` of type `Comment`, `contactMechTypeEnumId`
`CmtWebForm`, `statusId` `CeSent` (as `add#RequestComment` writes, `ReqSvc:411-414`), joined by `RequestCommEvent`;
`noteDate` to `entryDate`; `noteText` to `body`, `text/plain`; `userId` to `fromPartyId` (the user's party; empty
for a service-written note with no user); `audienceEnumId` `AudInternal` for every row, since the entity has no flag
and every service writer means it for staff; `requestItemSeqId` has no place on the event and no writer in MR Moqui:
kept as a line at the head of the body when a Java row has it. The seven writers call `add#RequestComment`, which
needs a way to write with no user party (three run for an anonymous sender).

### References to any record (M3)

| Entity | Fields now | Points at | Proposed |
|---|---|---|---|
| `RequestRecord` | `recordEntityName` (`text-medium`), `recordId` (`id`), both in the key | Any registered type with no join of its own; `link#RequestRecord` chooses (`ReqSvc:583-626`). A warranty claim's asset, order, invoice and agreement (`req/Warranty.js:59`, `:491`); a case's orders (`req/SupportPortal.js:373`, `:1003`; `mr-mantle/service/mantle/order/StoreOperations.js:478`). | As is: the convention's form. `req/SupportPortal.js:1003` and `Warranty.js` write the row past `link#RequestRecord`'s visibility check, by their own. |
| `RequestWorkEffort`, `WikiPageRequest`, `RequestCommEvent` | typed joins, natural keys | A work effort, a wiki page, an event | As is (K6). |
| `RequestEmailMessage` | `[requestId, emailMessageId]`, `partyId`, `statusId` | The mail a request came by or sent (`ReqSvc:1067`, `:1287`, `:1376`, `:1477`) | Stays: it is the thread lookup "is this mail on a request". `statusId` is written by nothing (section 5). |
| `CaseRelationItem` | `recordEntityName`, `recordId` beside five typed ids (`communicationEventId`, `emailMessageId`, `requestContentId`, `workEffortId`, two episode ids) | A linked record of the source (`req/CaseRelations.js:336-353`) | As is; `requestContentId` becomes `recordContentId`. |
| `CaseRelation.fromRevision` | `text-short`: the source case's revision in milliseconds (`Cases:351-356`) | not a reference | A revision in the one text form (R4). |
| `FormInvitation` (party) | context `CaseSlaEpisode` or `Request` (`req/CaseFeedback.js:404-406`) | | The Party read's. |
| `PlanningSuggestion.provenanceJson` | JSON naming demand and supply documents | orders, runs | Section 6. |

### Policies and settings (M4)

As built (December 14): the organization is a field, the author is `createdByUserId`, filled by the engine, and
`changeReason` says why a row started. Ending a row leaves its reason alone: why it ended is the change reason of
`thruDate` in the audit log, which also has who changed a row that is edited in place.

All have a sequenced id, `organizationPartyId` or a narrower owner as a field, and `fromDate` and `thruDate`. The
row in effect is found one way: the rows in effect at a date, newest `fromDate` first (`currentRows`, `Cases:56-63`);
a save ends the rows it replaces and creates the next (`startRow`, `Cases:68-78`); a draft has no `fromDate`. Read
as of a date other than now, so the dates are real: `ServicePolicy` and `ServiceLevelPolicy` at a case's received
time (`req/Sla.js:158`, `:1129`), `ServiceQueue` (`:170`), `ServiceAssignmentRule` and `ServiceTeamParticipation`
(`req/Assignment.js:150`, `:178`, `:726`), `FeedbackDeliveryPolicy` (`req/CaseFeedback.js:248`), `ServiceRoute`
(`req/Channels.js:79`).

| Entity | Key now | Differs from the one form |
|---|---|---|
| `ServicePolicy` | `[servicePolicyId]` | In the form. Holds three approval switches (below), which a save keeps. A case keeps the row it was opened under (`CaseProfile.servicePolicyId`). |
| `ServiceQueue` | `[serviceQueueId]`, per `requestCategoryId` | No `organizationPartyId` (the category's `ownerPartyId`, `Cases:105-110`); `offeredTypeEnumIds` a list. |
| `ServiceRequestType` | `[serviceRequestTypeId]` | In the form. See "an organization's view" below. |
| `ServiceRoute` | `[serviceRouteId]` | `lastErrorText`, `lastErrorDate` on the settings row (section 6). |
| `ServiceAssignmentRule` | `[assignmentRuleId]`, chain `previousRuleId`, `rootRuleId` | The chain: a change of a published rule is a new row naming the one it replaces (`req/Assignment.js:660-670`); `rootRuleId` is the first row's id, by which the cursor is kept (`:410-419`). `eligiblePartyIds` a list. Conditions are rows copied onto each new row (`SupEnt:98-100`). |
| `ServiceTeamParticipation` | `[participationId]`, per team and member | Key name. A dated row beside a dated `PartyRelationship` (`PrtServiceTeam`); a candidate for `PartyRelationshipSetting`-style extension, not proposed. |
| `ServiceLevelPolicy`, `ServiceLevelTarget` | sequenced ids, chain `previousPolicyId` | In the form; the chain as above (`req/Sla.js:1056-1078`). |
| `FeedbackDeliveryPolicy` | `[feedbackPolicyId]` | Key name; two lists. |
| `ServiceKnowledgeSource` | `[serviceKnowledgeSourceId]` | In the form. |
| `SupportAppSetting` | `[supportAppSettingId]` | Three lists and nothing else. |
| `CaseStatusMapping`, `CaseTransition` | sequenced ids, per workflow | Not an organization's: see the status flow below. |
| `PlanSchedule` | `[planScheduleId]`, undated | Not a dated policy: a schedule changed in place and audit-logged, several for an organization (#6), its facilities `PlanScheduleFacility` rows. `runAsUserId` is the user whose permissions its runs have. Run state on the settings row (section 6); `active` for `disabled`. |

A `previous*Id` chain is on two of the thirteen. The others find the prior row by the owner and dates. Proposed: the
one form keeps the chain optional, named `previous<Entity>Id`, and `root<Entity>Id` only where something is kept by
it (the cursor).

### An organization's view of a shared value (M9)

| | `ServiceRequestType` | `CaseStatusMapping` |
|---|---|---|
| Owner and value | `organizationPartyId`, `requestTypeEnumId` (an `Enumeration`) | `caseWorkflowId`, `statusId` (a `StatusItem`). No organization: workflows are shared settings (`mr-boss/screen/CustomerService/Settings/StatusCategories.xml:18-19`: "shared settings, as status flows are"). |
| Label, order, dates | `customerLabel`; no order; dated | `agentLabel`, `customerLabel`, `sequenceNum`; dated |
| Its own facts | `serviceEnabled`, `defaultCategoryId`, `defaultPriority`, `caseWorkflowId`, `templateFormId`, `publicAvailable` | `statusCategoryEnumId`, `reasonRequired` |
| Readers | `typeOf` (`Cases:111-112`, called at `:178`, `:204`, `:517`; `req/CaseTemplates.js:271`; `req/SupportPortal.js:980`), never with a date; `boss-cs/Cases.js:642`, `:671`, `CustomerService.js:849-856`, `Configuration.js:165`, `Feedback.js:173`, `SupportApp.js:125`, `Channels.js:459` | `mappingFor`, `mappings` (`Cases:304-328`), `req/Sla.js:79-84`, `mr-mantle/service/mantle/other/StatusLabels.js:195-200` |
| Writer | `save#ServiceRequestType` (`Cases:808-838`) | `save#CaseStatusMapping` (`Cases:845-867`) |

The shared entity was dropped (M9). One `OrganizationEnumeration [organizationPartyId, enumId]` would have held one of
`ServiceRequestType`'s seven facts (the label) and its dates; the other six would be an extension keyed the same. It
cannot hold `CaseStatusMapping`: the owner is a workflow and the value a status. `ServiceRequestType` stays, with its
dated rows. `publicAvailable` is written and shown in settings and read by no service: what the customer pages offer
comes from `SupportAppSetting.typeEnumIds` and the queue's offered types (`req/SupportPortal.js:237-239`).

### Status flow (M9)

**How the case workflow is used.** A workflow is an `Enumeration` of type `CaseWorkflow`; `save#CaseWorkflow` makes
one at run time with an id from the enumeration's sequence (`Cases:872-880`). `CaseProfile.caseWorkflowId` keeps the
one a case was opened under, taken from the type's row, else the policy's, else `CwfDefault` (`Cases:225`).

- `transition#Case` allows a move only if the workflow has a current `CaseTransition` for it, checks its flags
  (`manageRequired` asks for `SUPPORT_CASE_MANAGE`; `resolutionRequired`; `reasonRequired`), and then calls
  `update#mantle.request.Request` (`Cases:644-675`). A saved reply's status action checks the same (`req/
  SavedReplies.js:222-226`); the service levels and the lineage read the moves open from a status (`req/Sla.js:
  560-569`, `req/CaseRelations.js:791-796`).
- That update runs the framework's check: a changed `statusId` needs a `StatusFlowTransition` from the old to the
  new status in **any** flow; the find has no condition on `statusFlowId` (`crates/moqui-core/src/service/
  call.rs:2139-2143`). `save#CaseWorkflow` refuses a move that is not a transition of the `Default` flow
  (`Cases:884-885`). So a case workflow today is a subset of the `Default` flow's moves for `Request`, with flags.
- `update#Request` refuses a change of a case's status, due date, resolution, priority or queue (`guardUpdate`,
  `ReqSvc:188-199`, `Cases:1093-1105`). A raw entity update is not refused; the service level rule records a status
  change from any path (`mr-mantle/entity/Request.eecas.xml:64`).
- A workflow that maps no status, or has no moves, falls back to `CwfDefault`'s (`Cases:304-311`, `:330-335`).
- Nothing reads a mapping or a transition as of a date other than now: every call passes no date (`Cases:306-333`,
  `req/Sla.js:81-82`, `:563`, `req/CaseRelations.js:794`). The settings screen passes no `fromDate` either (no
  match in `StatusCategories.xml`), so a change starts when it is saved.
- `CaseTransition.notifyCustomer` is written (`Cases:902`) and read by nothing.

**As a `StatusFlow`.**

| Now | Becomes |
|---|---|
| `Enumeration` `CaseWorkflow` | `StatusFlow` with `statusTypeId` `Request` |
| `caseWorkflowId` on `CaseProfile`, `ServicePolicy`, `ServiceRequestType` | `statusFlowId`, as `WorkEffort.statusFlowId` (`mr-mantle/entity/work/EffortEntities.xml:176`) |
| `CaseStatusMapping` | `StatusFlowItem`, and `CaseStatusFlowItem [statusFlowId, statusId]`: `agentLabel`, `customerLabel`, `statusCategoryEnumId`, `reasonRequired`, `sequenceNum` |
| `CaseTransition` | `StatusFlowTransition`, with `manageRequired` as its `userPermissionId`, and `CaseStatusFlowTransition [statusFlowId, statusId, toStatusId]`: `resolutionRequired`, `reasonRequired` |

What it costs:

1. **The dates.** The flow's rows are undated with natural keys, so the extensions are too. The history of a label
   or a flag is then the audit log (the fields are audit-logged today), and a draft or a change from a future date,
   which `startRow` allows and no screen uses, is gone.
2. **The engine's check is blind to the flow.** With each workflow's moves as `StatusFlowTransition` rows, a move
   that exists only in a case flow becomes valid for every `Request` through `update#Request`. Either the rule
   "a subset of `Default`" stays in `save#CaseWorkflow`, or the check learns the flow, which needs the flow on the
   row it checks: `Request.statusFlowId`, where `CaseProfile` has it today. The second is the better model, and a
   framework change for the framework read.
3. **The fallback.** `CwfDefault` becomes a flow of its own with 8 items and 22 transitions
   (`mr-mantle/data/15-seed-initial/SupportCases.xml:10-68`) that repeat `Default`'s rows for `Request`.
4. **Code.** Small: `Cases` (six functions), `req/Sla.js`, `req/CaseRelations.js`, `StatusLabels.js`, one settings
   screen, one data file; 5 and 4 service files name the two entities, 1 test.

Verdict: confirmed, as extensions with natural keys and no dates. It removes a workflow made as an enumeration, puts
the permission of a move where the framework has it, and gives one list of flows. R15 settles the check: it reads
`Request.statusFlowId`, set when the case's profile is made from the organization's service request type, else its
policy, else the default (`Cases:225`), and kept from then on, as `CaseProfile` keeps it. A request that is no case
has an empty field and the `Default` flow, so a move that only a case flow has is refused for it. `notifyCustomer` is
dropped unless a reader is written.

Built (December 16): a workflow is a `StatusFlow` with `statusTypeId` `Request` (`CwfDefault` seeded, `save#CaseWorkflow`
makes one; the `CaseWorkflow` enumeration is gone). `Request` has `status-flow-field="statusFlowId"`, so the engine checks a
status change in that flow only, `Default` when empty. The framework requires the field to be create-only, so it is set by
`create#Request` when the request is a case from its start (`SupportCases.js` `caseFlowOf`: submitted and the case rule
finds its organization; the type's workflow, else the policy's, else `CwfDefault`), never from the caller's parameter; a
request that becomes a case later keeps the `Default` flow, and `CaseProfile.caseWorkflowId` is the request's flow when it
has one. Each workflow's `StatusFlowTransition` rows are kept by `syncFlow`, run by every save of a move: its current moves, the
`Default` flow's moves from every status it has no current move from (the system's own writers fall back per status: a
customer's reply reopening a resolved case, the end of a customer wait), and every open status to Cancelled (a merge's
cancel); `transition#Case` still allows a person only the workflow's own moves. The default's rows are seeded beside its
`CaseTransition` rows. No upgrade converts the old `CaseWorkflow` enumeration rows: MR databases made before this batch are
disposable (R28), and the Java import has no case workflows (Java has no `CaseProfile`; its requests load with an empty
`statusFlowId`, the `Default` flow). The labels and
flags stay on `CaseStatusMapping` and `CaseTransition`, as the flow's extensions under their dated ids and with
`caseWorkflowId` naming the flow: the natural-key, undated extensions above, `caseWorkflowId` renamed `statusFlowId` and
`manageRequired` as the transition's `userPermissionId` are not built (a permission on the transition would refuse the
system's own moves of a case, such as a merge's cancel, and the dated rows keep the history `startRow` gives).

### Approvals and decisions (M5, Q4, R4)

| What | Subject and revision | Policy and step | Outcome, who, when, why | Facts for an extension | Self-approval today |
|---|---|---|---|---|---|
| `OrderChangeDecision` (`SupEnt:670-700`) | The `Request` (`requestId`) at `sourceRevision`, an integer: the time in milliseconds of the proposal's last key-field change (`OrderChanges.js:208-223`) | `servicePolicyId`; one step; expiry `expireDate` from `ServicePolicy.orderChangeApprovalDays`, 7 by default (`OrderChanges.js:852-854`) | `decisionEnumId` (`OcdApproved`, `OcdRefused`), `decidedByUserId`, `decidedByPartyId`, `decisionDate`, `reason`, `operationKey`, `supersededDate` | `orderId`, `orderRevision` (the order's revision it saw) | Refused when the user filed or re-saved the proposal (`Request.filedByPartyId`, `changeSavedByUserIds`; `OrderChanges.js:596-604`, `:849-850`), unless `ServicePolicy.orderChangeSelfApproval` is `Y`; the filer is also left out of those told (`:550`). |
| The same, made by policy | A customer's own cancel under `ServicePolicy.customerImmediateCancel` | The policy, no user | A decision with no `decidedByUserId`, expiring at once (`OrderChanges.js:752-767`) | | The base model needs a decision made by a policy rule with no approver. |
| `WarrantyDecision` (`SupEnt:1060-1113`) | The `Request` at `sourceRevision`, `Request.claimRevision`, a counter (`req/Warranty.js:504-508`) | None. A goodwill decision or an override of the coverage end needs `WARRANTY_APPROVE` (`:743-746`) | `decisionEnumId` with four values (covered, partly covered, rejected, goodwill), `decidedByUserId`, `decidedByPartyId`, `decisionDate`, `reason`, `operationKey`, `supersededDate` | `coverageBasisEnumId`, `termsText`, `termsSourceText`, `agreementId`, `coverageEndDate`, `coverageEndSourceText`, `overrideReason`, `chargeEstimate`, `chargeCurrencyUomId`, `customerConsentRef`, `nextDueDate` | None. `approvedByUserId` is the deciding user whenever the permission was needed (`:785-787`): never a second person. |
| `ArticleFeedback`'s review | The feedback row; `versionName` is the article's version read, not a revision of the subject | None | `statusId` (`AfbSubmitted`, `AfbReviewed`), `decisionEnumId` (improve, no change, dismissed), `reviewedByUserId`, `reviewedDate`, `reviewNote`, `workEffortId` (`req/Knowledge.js:582-613`) | | None found (no check of the submitter in the review). |
| `ServicePolicy.returnExceptionSelfApproval` | A return's exception | | | | Read by `mr-mantle/service/mantle/order/ReturnPolicies.js:1093-1097`: the Order read's. |
| A held request's review | A `Request` with no profile | None | Accept, or dismiss: `ReqCancelled`, `RrRejected` and a `RequestNote` with the reason (`req/Channels.js:1040-1060`) | | Not an approval. |

Mapping to the one model:

- `OrderChangeDecision` becomes `Approval` and `ApprovalDecision` rows, with `OrderChangeApproval
  [approvalDecisionId]` for the order and its revision, or nothing: `Request.expectedOrderRevision` already holds
  the revision the proposal was made against. The three switches on `ServicePolicy` (`orderChangeSelfApproval`,
  `orderChangeApprovalDays`, `returnExceptionSelfApproval`) become the `ApprovalPolicy` rows of the two subjects.
  `changeSavedByUserIds` is the list of a revision's authors: the model's general answer (the audit log of the
  revision fields, as purchase agreements read it, Party read) serves it, and the field goes.
- Keep `WarrantyDecision` for the four assessment outcomes. Goodwill or an override granting otherwise
  unavailable coverage also requires an `Approval` tied to the claim revision and evidence. Require a
  different eligible approver by default. Only explicit policy for the organization may allow an authorized
  assessor to approve their own exception. Record the policy and actors. An absent approver follows M5's
  fallback chain. Never infer a second decision from a legacy `approvedByUserId`.
  Built: a goodwill decision, or a covered or partial one whose coverage end is set to cover what the lookup found
  ended, is marked `WarrantyDecision.isException` Y and asks an `Approval` of kind `RqkWarrantyException` on the claim
  (`Request`), its revision the claim revision and the current decision (`r<claimRevision>:<warrantyDecisionId>`), so a
  new decision or new evidence asks again and voids an earlier approval. The assessor may ask it whatever their
  permission; another holder of `WARRANTY_APPROVE` decides it (`decide#WarrantyException`), and the assessor's own is
  refused (`SELF_APPROVAL`) unless the organization's `ServicePolicy.warrantyExceptionSelfApproval` is Y (the switch
  beside `orderChangeSelfApproval` and `returnExceptionSelfApproval`, chosen over a rule because the domain's two other
  separations are kept there; a rule of the kind with `selfApprovalAllowed` Y works as well), when it is approved at
  once and marked self-approved. The exception takes effect only while its approval holds, read at the action
  (`link#WarrantyWork`, `check#WarrantyRepair`; the claim's state `exceptionPending` meanwhile). Who approved is read
  from the decision: `approvedByUserId` is gone. The hook is `Warranty.js` (`WarrantyServices.answer#ApprovalKind`),
  the notice `WarrantyExceptionApproval`. Evidence: `test/request/SupportWarranty.spec.js`.
- `ArticleFeedback`'s review is a triage of a report: stays as columns.
- Purchase requests are decided through the order domain's `PurchaseApprovalDecision` with the request as source
  (`req/PurchaseRequests.js`; not read here).

### Operation keys (M6)

| Entity | Field | Type | Unique index | How a retry is safe | Race |
|---|---|---|---|---|---|
| `PeopleCase` | `operationKey` | `text-medium` | No (`ReqEnt:42`, not unique) | Read first by key and filer (`req/PeopleCases.js:420-425`) | Yes: two creates with one key both pass the read. A unique index on the key cannot be added as it is (the key is unique per filer); `[operationKey]` with the filer in it, or the receipt. |
| `OrderChangeDecision` | `operationKey` | `text-short` | No | The receipt, `lib.operation` (`OrderChanges.js:820-830`, `:880`), Mantle's `PostingOperation` (Party read) | No |
| `WarrantyDecision` | `operationKey` | `text-short` | No | The receipt (`req/Warranty.js:713`, `:798`) | No |
| `CaseRelation` | `operationKey` | `text-short` | No | The receipt (`req/CaseRelations.js:365`, `:517`); a merge of several sources writes several rows with one key (`:377`), so it cannot be unique | No |
| `RequirementSupply` | `operationKey` | `text-medium` | No | "Under the requirement's lock with its operation key" (`RqmtEnt:262-265`) | Code not read. |
| `InventoryRequestAllocation` | `operationKey` | `id` | No | A back reference to the posting operation (`ReqEnt:371`) | Code not read (the shipment services write it). |
| `CaseSlaEvent` | `eventKey` | `text-medium` | Yes (`SupEnt:1035`) | Read first (`req/Sla.js:190-191`); a natural key of the event (`response:<event>`, `breach:<episode>`) | The index refuses the second. |
| `ArticleFeedback` | `nonceDigest` | `text-medium` | Yes (`ExtEnt:227`) | Read first, a repeat answers the first (`req/SupportPortal.js:560-561`) | The index refuses the second. |
| `Request` | none | | | `create#Request` takes an `operationKey` and keeps it in the receipt alone (`ReqSvc:44-47`, `:66-67`) | No |

One name and type for the first six: `operationKey`, `text-medium`.

Built (December 16, 4E): `CaseRelation`, `WarrantyDecision` and `InventoryRequestAllocation` keys are `text-medium`; each
operation already claims its receipt (`CaseRelations.js:360`, `:512`; `Warranty.js:639`, `:789`, `:1025`; the allocation
through `StockPosting.begin`, `WarehouseTaskServices.xml` allocate#InventoryRequest). Replay evidence:
`SupportRelations.spec.js` (a merge retried answers the first).

### Queues and deliveries (M7), tags, working hours (M9)

- **Deliveries.** The order change code is a `MessageDelivery` source (`SupEnt:785-786`). Feedback invitations are
  `FormInvitation` rows with their own send state (`req/CaseFeedback.js:410`, `:497-509`), outside `MessageDelivery`
  as the Party read found. `FeedbackFollowUp` is a task record, not a delivery.
- **Tags.** A tag is an `Enumeration` of type `RequestTag`, five seeded (`ReqEnt:347-352`), shared by every
  organization; no service creates one (the four places that name the type only read it: `Cases:703`,
  `req/SavedReplies.js:231`, `boss-cs/Replies.js:185`, `CustomerService.js:863`). What a record tag in
  `mantle.record` needs to carry `RequestTag`: who set it (`userId`); a removal that keeps the fact ("ended, never
  deleted", `ReqEnt:336-337`), so keep a separate id and dates for each period, a find by tag
  for a list filter (`boss-cs/Cases.js:372`) and by record for an assignment condition (`AcfTag`,
  `req/Assignment.js:206`); the add, remove and replace modes of the bulk action (`Cases:696-720`); and a tag
  definition with an owner organization, which the enumeration cannot give. `SavedReplyAction.tagEnumId` and the
  condition's value then name the tag definition.
- **Working hours.** A service level names a `Calendar` (`ServiceLevelPolicy.calendarId`, else the working hours of
  the queue's team, `req/Sla.js:166-172`), and a participation names one (`ServiceTeamParticipation.calendarId`).
  Both use `mantle.work.calendar.Calendar`: nothing of their own to merge.
- **Service levels.** `CaseSlaEvent` is the ledger (never edited, one row per `eventKey`); `CaseSlaEpisode` holds
  the derived times and the copies taken at its start (`serviceLevelPolicyId`, `serviceLevelTargetId`,
  `calendarId`, `timeZone`, `organizationPartyId`, `targetMinutes`, `warningMinutes`), stored so "a later holiday
  or hours edit changes none" (`SupEnt:960-961`). D5's kind: keep. The reports read episodes by `startDate`,
  `actualDate` and `breachedDate` as of a time (`boss-cs/Reporting.js:368-375`, `:477-505`; indexes `ExtEnt:
  241-245`).

## 4. Parallel legacy and new models (M10)

| Area | Legacy side | New side | Does the new read the legacy | Proposed state |
|---|---|---|---|---|
| Notes on a request | `RequestNote`: seven service writers, one screen | A `Comment` event by `RequestCommEvent`: `add#RequestComment` | No. The timeline merges both (`CommSvc:2303`). | Converted by the ETL and commented out (Q3). |
| A requirement and what covers it | `RequirementOrderItem`: written for the sales lines whose demand a requirement is (`SupplyPlanning.js:1013-1026`), read as that (`SupplyPlanningRoutes.js:73`, `mr-mantle/service/mantle/order/PurchasePegs.js:4-5`), and lowered by a purchase line as "the Requirement allocation" (`mr-mantle/service/mantle/order/PurchaseRemainders.js:80-89`) | `RequirementSupply`, "the one covered-demand link", with `orderId` and `orderItemSeqId` for a purchase order | Yes, both in one module. | Still the record, for demand only. The entity then links a requirement to two kinds of order line, told apart by the order's type; whether a purchase line is ever written to it was not established (`PurchaseRemainders.js` reads by a purchase line). To be read before the migration map is fixed. |
| A requirement and its work | `WorkRequirementFulfillment` (`WrfDelivers`) | `RequirementSupply` (`RstProductionRun`, `workEffortId`) | Both written in one conversion (`SupplyPlanning.js:1636-1650`). | Retire the duplicate writer and test expectation under R25. Preserve the production link on `RequirementSupply`. Revised December 17: the entity is restored for `RqTpWork` requirements (Maintenance, Projects, Manufacturing quality); supply planning does not write it. |
| A requirement and its request line | `RequirementRequestItem`: the requirement an approved request line became (`req/PurchaseRequests.js:514-517`, `req/InventoryRequests.js:125`) | `RequirementSupply` (`RstPurchaseRequest`): the request line that supplies a requirement | Opposite directions; both read (`mr-boss/service/ironstone/purchasing/Requests.js:91-98`). | Both still the record. |
| A request line and an order line | `RequestItemOrder`: an RFQ line and a quote's line, an order change line and the order's line (27 service files) | none | | Still the record. |
| A request line and another | `RequestItemAssoc`: an RFQ item and the purchase request line it sources (`mr-mantle/service/mantle/order/Sourcing.js:31`, `:233`; `Awards.js:258`) | none | | Still the record. |
| A mail on a request | `RequestEmailMessage` | The mail's `CommunicationEvent` by `RequestCommEvent` (`ReqSvc:1043-1044`) | Both written by `file#RequestEmail` (`ReqSvc:1375-1380`). | Both stay: the first is the lookup by mail, the second the conversation. |
| The request's flow | The `Default` flow's transitions for `Request` | `CaseTransition` | Yes (`Cases:884`). | Section 3. |
| A category's owner | `RequestCategory.responsiblePartyId` (Projects' intake, `mr-boss/service/ironstone/projects/ProjectRequestServices.xml:1016`) | `RequestCategory.ownerPartyId` with `ServiceQueue.responsibleTeamPartyId` | `save#ServiceQueue` passes it through (`Cases:748`). | Both stay; two apps use one entity for two things (a project's categories, an organization's queues). |

## 5. Unused entities

The first pass named none of this domain. The six the brief asked about, and the rest:

| Entity | Result | Searched |
|---|---|---|
| `RequirementBudgetAllocation` (legacy) | Confirmed unused: named in no service, script, screen, template, data file, test or Rust source | The word in `addon/*/service`, `script`, `screen`, `template`, `data`, `test`, `base/*`, and `crates/` |
| `RequestItemAssoc` | In use | `Sourcing.js:31`, `Awards.js:41`, `mr-boss/service/ironstone/purchasing/Sourcing.js:221` |
| `RequestItemOrder` | In use | 27 service files |
| `RequirementRequestItem` | In use | 9 service files |
| `WorkRequirementFulfillment` | Written once, read by nothing but its own existence check (revised December 17: restored, see R25) | `SupplyPlanning.js:1645-1646`; one test names it |
| `RequirementOrderItem` | In use | 5 service files |

No other entity of the domain is without a writer. Fields written by nothing or read by nothing, which go with the
list to the user: `RequestEmailMessage.statusId` (no writer), `RequestParty.receiveNotifications` (no reader or
writer on this entity in any service), `RequestNote.requestItemSeqId` (no writer), `CaseTransition.notifyCustomer`
and `ServiceRequestType.publicAvailable` (no reader). Three legacy view entities are named nowhere:
`RequestAndFacilityAndStatus`, `RequestItemAndProduct`, `RequestPartyAndPerson`.

## 6. Fields

### The organization (D1, Q7)

`Request` has no organization. How one is found today:

| Kind of request | Where its organization is | Evidence |
|---|---|---|
| A support case, a purchase request, a purchase or sales RFQ, an order change, a maintenance request, a stock request, a downtime request | A current `RequestParty` in the role `OrgInternal` | `Cases:403`, `:556`; `req/PurchaseRequests.js:107`, `:226`; `Sourcing.js:130`; `SalesQuoteRequests.js:730`; `OrderChanges.js:695`; `MaintenanceIntake.js:352-356`; `ReqSvc:55-57`; `ProductionDowntime.js:525-528` |
| A request held in a queue, not yet a case | The queue's `RequestCategory.ownerPartyId` | `Cases:105-110`, `req/Channels.js:1040-1044` |
| A project's request | The project (`rootWorkEffortId`) | `CommSvc:2149-2150` |
| Any request, for who may see it | The filer, any current `RequestParty`, the organization of its store, the owner of its facility | `CommSvc:2146-2149` |
| A confidential case | `PeopleCase.organizationPartyId`; the `Request` row has no organization on purpose, "so a reader that finds requests by any of those never finds it" | `ReqEnt:19-21`, `:30` |

Headers of the domain without `organizationPartyId`: `Request`, `Requirement` (its `OrgInternal`
`RequirementParty`, `SupplyPlanning.js:1692`, `:1769`), `CaseProfile` (the request's), `ServiceQueue` (the
category's), `RequestCategory` (`ownerPartyId`, empty for a category that is no queue). Those that have it:
`PeopleCase`, `CaseRelation`, `CaseSlaEpisode`, `FeedbackFollowUp`, `ArticleFeedback`, both decisions, the
policies, `PlanningRun`.

The rule for `Request.organizationPartyId`:

1. Set from the `OrgInternal` party given at creation; else the owner of its category; else its project's owner;
   else the owner of its facility or the organization of its store.
2. It may be empty when the request is made and is set once: a request becomes a case after it is filed, when a
   customer party is added and the rules find the serving organization (`ensure#CaseProfile`, `Cases:160-212`).
   "Set when it is made and never changed" becomes "set once, never changed".
3. A confidential case keeps it empty on `Request`, or every filter and document on the field must leave the type
   out. Decided (#28): empty, with `PeopleCase` holding it as now.
4. The `OrgInternal` `RequestParty` and `RequirementParty` rows are then a second record of the same fact. Proposed:
   the field is the record and the services stop writing the role rows; the party merge and the visibility rule
   read the field. Built: no service writes either row (the request and requirement writers set
   `organizationPartyId`; `SupportCases.spec.js` and `PurchaseRequests.spec.js` check that no role row is made), the
   record visibility rule reads `Request.organizationPartyId` and leaves the role rows out, and the party merge refuses
   a party that owns requests, requirements or work by the field (`PartyMerge.js`).
5. ETL: a Java request has no `OrgInternal` convention. The field is filled from the store's organization, the
   facility's owner or the project's owner, and stays empty otherwise.

### Lists of ids in text (D2)

| Field | Type | Read by | Proposed |
|---|---|---|---|
| `SupportAppSetting.queueIds`, `wikiSpaceIds` | `text-medium` | `req/SupportPortal.js:237`, `:432`, split in code | `SupportAppQueue [supportAppSettingId, requestCategoryId]`, `SupportAppWikiSpace [supportAppSettingId, wikiSpaceId]`. Built (December 16): the queues with a `sequenceNum` (the mount's order); written with the setting's new row by `save#SupportAppSetting`, whose `queueIds` and `wikiSpaceIds` parameters, and `get#SupportAppSetting`'s comma separated lists, are unchanged. |
| `SupportAppSetting.typeEnumIds`, `ServiceQueue.offeredTypeEnumIds`, `FeedbackDeliveryPolicy.requestTypeEnumIds` | `text-medium` | `req/SupportPortal.js:239`; `Cases:522`, `req/CaseRelations.js:532`, `:646`, `req/Channels.js:211`; `req/CaseFeedback.js:370` | Enumeration values read as a whole: stay, as `text-long`. Built (December 16). |
| `FeedbackDeliveryPolicy.requestCategoryIds` | `text-medium` | `req/CaseFeedback.js:371` | `FeedbackDeliveryPolicyQueue [feedbackDeliveryPolicyId, requestCategoryId]`. Built (December 16): written with the policy's new row by `save#InvitationPolicy` (parameter `requestCategoryIds` unchanged), read by `create#Invitation`'s eligibility and BOSS's policy view (`CaseFeedback.js` `policyQueueIds`). |
| `ServiceAssignmentRule.eligiblePartyIds` | `text-medium` | `req/Assignment.js:259` | `ServiceAssignmentRuleParty [assignmentRuleId, partyId]`, copied with the rule's row as its conditions are. A party merge does not find the ids today. Built (December 16): with a `sequenceNum`; `save#AssignmentRule` writes them (a draft's replaced in place), copies the row's onto a published rule's new row unless `eligiblePartyIds` is given, and the evaluator and BOSS's rule list read them (`Assignment.js` `eligibleOf`). `merge#Parties` moves them to the kept party at their place (a rule naming both keeps one), with the rule's `fallbackPartyId` (`PartyMergePeriods.spec.js`). |
| `PlanSchedule.facilityIds` | was `text-medium` | `SupplyPlanning.js` | Done: `PlanScheduleFacility [planScheduleId, facilityId]`, as `PlanningRunFacility` is |
| `PlanningRun.facilitySetKey` | `text-medium` | The identity of a run's facility set: the sorted ids joined, found by equality (`SupplyPlanning.js:718-723`, `:1258`) | A lookup key cut at 255 characters makes two sets equal. A hash of the sorted ids (`facilitySetHash`), the set itself in `PlanningRunFacility`. |
| `PlanningRun.productScope` | `text-long` | written `SupplyPlanning.js:724`; readers not read | A snapshot of a run's input: stays |
| `Request.changeSavedByUserIds` | `text-long` | `OrderChanges.js:601` | Goes with the approval (section 3) |
| `SavedReply.variableNames`, `PlanningSuggestion.warningCodes` | `text-medium` | names and codes, not ids | Stay |

The dated settings rows make a new row on each save, so a join's rows are copied with the row, as
`ServiceAssignmentCondition`'s are (`SupEnt:98-100`).

### JSON holding record ids (D3)

| Field | Holds | Proposed |
|---|---|---|
| `PlanningSuggestion.provenanceJson` | The demand and supply lines netted, "each with its kind, document, date, quantity" (`RqmtEnt:222-223`) | A snapshot of a run that a later run supersedes: stays JSON, with a documented shape and a version in it. The live links are rows already (`RequirementSupply`, `RequirementOrderItem`). |
| `PlanningRun.findingsJson` | Named findings | Stays. |

### Derived values on an edited row (D4)

| Field | Written by | Proposed |
|---|---|---|
| `PlanSchedule.lastRunDate`, `lastPlanningRunId`, `lastRunMessage`, `nextRunDate` | Each scheduled run (`SupplyPlanning.js:806-807`, `:1403`, `:1417`); `nextRunDate` is audit-logged, so each run writes an audit row of a settings entity | `PlanScheduleState [planScheduleId]` |
| `ServiceRoute.lastErrorText`, `lastErrorDate` | An intake that fails (`req/Channels.js:601-602`), on a dated, audited settings row | `ServiceRouteState [serviceRouteId]`, or the route's root |
| `ServiceAssignmentCursor` | The assignment (`req/Assignment.js:410-470`) | Already the companion form: the example for the two above |
| `PlanningRun.suggestionCount`, `exceptionCount`; `CaseSlaEpisode`'s times; `CaseProfile.closedDate` | Frozen when the run completes; a measurement; an event's stamp | Keep |

### Lifecycle or classification

| Field | Values | Lifecycle? | Proposed |
|---|---|---|---|
| `FeedbackFollowUp.statusEnumId` | open, acknowledged, done; audit-logged | Yes | `statusId` to a `StatusItem` |
| `CaseSlaEpisode.stateEnumId` | running, paused, met, missed, unmet, cancelled | Yes, moved by the service level rules alone | `statusId`; its changes are already `CaseSlaEvent` rows, so the audit of each change is not needed |
| `PlanningSuggestion.stateEnumId` | proposed, partly converted, converted, exception, superseded | Yes | `statusId` |
| `ArticleFeedback.statusId` | to review, reviewed | Yes | As is |
| `CaseProfile.assignmentOutcomeEnumId`, `ServiceAssignmentCursor.lastOutcomeEnumId` | what an evaluation did | A classification | As is |
| `PlanningSuggestion.exceptionCode` (`id`), `warningCodes` | closed sets the code owns | Codes | As is; `exceptionCode` is typed `id` and is a code: `text-short` |
| `PlanSchedule.active` | Y or N | | `disabled` (Q9) |
| `FeedbackFollowUp.note`, `ArticleFeedback.comment`, `reviewNote`, `SavedReplyAction.noteText` | free text | | `comments` where it is the row's remark (Q9); `noteText` of a saved reply action is the body of the note it adds and keeps a name of its own |
| `FeedbackFollowUp.updatedByUserId` | a hand-kept "last changed" | | Goes (D6) |

## 7. The migration map

Rows for the legacy entities this read changes. The 35 new entities have no row.

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `RequestParty` (request, party, role, start) | `requestPartyId` | Keep all intervals and compare counts by reporting period. |
| `RequirementParty` (requirement, party, role, start) | `requirementPartyId` | Keep all intervals and update the supply reader. |
| `RequestNote [requestId, noteDate]` | `CommunicationEvent` (`Comment`) and `RequestCommEvent [requestId, communicationEventId]` | A new event id; `noteDate` to `entryDate`, `noteText` to `body`, `userId` to `fromPartyId` by the user's party, `audienceEnumId` `AudInternal`; `requestItemSeqId`, when set, as a first line of the body. |
| `RequestContent [requestContentId]` | `RecordContent [recordContentId]` | A new id from the ETL's map; `recordEntityName` `mantle.request.Request`, `recordId` the `requestId`; `contentLocation` copied (the old id stays in the path); `audienceEnumId` from the type: `RqCntInternal` internal, the Java types `RqCntUserDefined`, `RqCntDocumentation`, `RqCntStory`, `RqCntImage` as `req/RequestContent.js` has them. |
| `Request [requestId]` | `Request [requestId]`, with `organizationPartyId` | Copied; the organization from the store, facility or project, else empty. |
| `Requirement [requirementId]` | `Requirement [requirementId]`, with `organizationPartyId` | Copied; the organization from a Java `RequirementParty` in an internal role if any, else the facility's owner. |
| `RequirementBudgetAllocation` | Retire under R2 | Report excluded rows. |
| `WorkRequirementFulfillment` | `WorkRequirementFulfillment` (restored, R25 revised December 17) | Copied. A row of a supply requirement (`RqTpProduct`, `RqTpInventory`) whose production run is already its `RequirementSupply` link is reported as a duplicate. |

## 8. Size of the work

Re-estimate assignment counts, effective joins, audience checks and the duplicate supply link.
The original file counts below measure references and include paths already fixed where noted.

Files that name each entity (services and scripts, screens and templates, data, tests):

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| `RequestParty` to the period id | 1 (and 6 view entities over it) | 49 | 9 | 7 | 54 |
| `RequirementParty` to the period id | 1 | 6 | 0 | 2 | 4 |
| `RequestTag` to a record tag | 1 | 7 | 0 | 1 | 3 |
| `RequestNote` to a comment | 1 | 8 | 2 | 1 | 7 |
| `RequestContent` to `RecordContent` | 1, and `CaseRelationItem` | 17 | 4 | 0 | 18 |
| The audience field | `CommunicationEvent`, `CaseRelationItem`, `ServiceKnowledgeSource`, `DbFormField`, `FormPurpose` | 5 copies of the rule, 2 response rules, `log#CaseCall`, 7 note writers | not counted | 3 data files with `Cfa*` values | not counted |
| The case workflow as a status flow | `CaseStatusMapping`, `CaseTransition`, `CaseProfile`, `ServicePolicy`, `ServiceRequestType` | 5 and 4 | 1 | 1 | 1 |
| `OrderChangeRequest` and its item | `Request`, `RequestItem`, 2 views | 7 (by `orderChangeKindEnumId`) | 4 | not counted | 12 |
| `WarrantyClaim` | `Request` | 3 | 1 | 0 | 9 |
| Decisions to the approval model | `OrderChangeDecision`, `ServicePolicy`; goodwill and coverage overrides with configurable separation | 3 and 3 | 0 and 1 | 0 | 5 and 4 |
| `Request.organizationPartyId` | `Request`, `Requirement` | the nine modules of section 6 that read `OrgInternal` | not counted | 7 | not counted |
| Key names (K3), lists (D2), state companions (D4) | 12 new entities | 2 to 13 each | 0 to 5 each | | |

Not counted: the files that read `RequestParty` through the views `RequestAndParty`, `RequestAndPartyDetail`,
`CaseRequestParty` and `CaseRequestOrganization`, which do not name the entity.

## 9. Corrections to the first pass

- **`CaseStatusMapping` is not an organization's view** (M9): it and `CaseTransition` have no organization;
  workflows are shared. Of the six entities M9 lists for `OrganizationEnumeration`, this one does not belong.
- **`RequestContent` is not plain** (M1): its type decides its audience, a customer downloads by its id, and
  `CaseRelationItem` refers to it.
- **`RequestTag` is not one of six tag models with an owner**: its tags are a global enumeration nobody can add to.
- **Unused candidates**: five of the six entities suggested for this domain are in use; one is confirmed.
- **M5** counts `WarrantyDecision` and `ArticleFeedback`'s review as approvals. The first is an assessment with four
  outcomes and no second person; the second a triage.
- **K5** names the 14 fields as one group: 12 are an order change's, one a claim's, one (`senderVerified`) general.
- **D1**: the practice in this domain is an `OrgInternal` party row, written by nine modules, and one request type
  must have no organization on its header.
- **The status check** (M9, status flow): the engine accepts a transition of any flow, which the plan's proposal
  did not know.

**Decisions from this read**

1. Count `RequestParty` assignments by start (K1).
2. Use external for outside parties of the record and default to internal (R12).
3. Keep `WarrantyDecision` separate. Require separation by default for goodwill and coverage overrides (#36). Built
   (kind `RqkWarrantyException`, above).
4. Set `Request.statusFlowId` when a case opens, and check by it with F9 (R15).
5. Set the organization once except for confidential cases. Retire only redundant roles (#28).
6. Retire `WorkRequirementFulfillment` with its writer (`SupplyPlanning.js:1640–1657`) and duplicate
   expectation (`test/product/SupplyPlanning.spec.js:380–409`). Keep independent coverage of the
   `RequirementSupply` link, type, quantity and no duplicate after replay. Revised December 17: the entity is restored
   for work requirements (R25); supply planning's writer stays removed.
7. Give tag definitions an owner organization (#40).
8. Use `planScheduleId` with organization as a field (#6).

**Original findings.** See [§11](../Data-Model-Review.md#11-faults-found-on-the-way) for fixes including
My Account note access (S2), reporter dates (S7) and `PeopleCase` retry handling (T2). Preserve these
behaviors during conversion. Verify the audience for status updates and matching customer and client roles.

**Not checked:** nested `RequestParty` rows in data files; `boss-cs/Cases.js:372` and `:736` (tag reads); the code
paths of `RequirementSupply.operationKey` and `InventoryRequestAllocation.operationKey`; whether a purchase line is
written to `RequirementOrderItem`; the readers of `PlanningRun.productScope`; the readers of
`ServiceKnowledgeSource.audienceEnumId` beyond the lines named; `FeedbackFollowUp`'s services
(`req/CaseFeedback.js` beyond the lines cited); purchase requests' use of `PurchaseApprovalDecision`; whether My
Account lists a request's comments as well as its notes; the tests of each entity beyond the counts.
