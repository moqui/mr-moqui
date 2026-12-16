# Data model review: work, production and maintenance

The domain read of [Data-Model-Review](../Data-Model-Review.md) for `mantle.work` and the packages below it
(`.calendar`, `.effort`, `.estimate`, `.maintenance`, `.measurement`, `.method`, `.production`, `.registration`,
`.time`): 91 entities, 28 legacy and 63 new. Read on 2026-12-12. Paths are relative to
`runtime/components/addon/mr-mantle/` unless they start with a component's name; `work/X` is
`service/mantle/work/X`, and an entity file named alone (`EffortEntities.xml`, `ProductionEntities.xml`,
`...Extensions.xml` for `EffortAndMaintenanceAndProductionExtensions.xml`, `Estimate...Entities.xml`,
`Measurement...Entities.xml`, `CalendarEntities.xml`) is under `entity/work/`.

## 1. Summary

- Use period ids for product, equipment, contact and Git repository links.
  Six dated settings rows get ids. `WorkEffortContent` stays and
  `EventRegistrationContent` merges; `WorkEffortNote` converts.
- `WorkEffortParty` and `WorkEffortAssoc` need period ids (time entries read an assignment
  as of their start; routing releases, sprints and recurrence instances are several rows for one key).
  `ProductionReason` is a dated settings row, `WorkEffortProcessPolicy` an extension keyed by `workEffortId`.
- K5: `WorkEffort`'s 49 production fields are three extensions (method 14, run 25, operation 10); no view selects them.
- Preserve the T4 retry guards during the move to receipts. Apply S3's contributor checks and close
  the remaining gaps when converting the fourteen approval forms.
- Largest work: `WorkEffortParty` (83 service, 17 screen files), the extensions, the approvals.

## 2. Keys

### Dated associations (Q1)

| Entity | Source key | Business match | Target or treatment | Evidence |
|---|---|---|---|---|
| `WorkEffortParty` (legacy) | `[workEffortId, partyId, roleTypeId, fromDate]` | `[workEffortId, partyId, roleTypeId]` | `workEffortPartyId` | A time entry reads the row in effect at its own start, not now: the person's position class and work type on the task, then on the project (`work/TimeServices.xml:144-160`, `:193-209`), the client and the vendor of the task or project (`:221-235`, `:258-272`), and the organizations whose rates apply (`:1276-1277`). Moqui Java does the same (`mantle-usl/service/mantle/work/TimeServices.xml:92-216`). A week's time is entered after the week, so the date is often in the past. `replace#WorkEffortParty` ends the others in a role and creates the new party's row (`work/WorkEffortServices.xml:388-403`): a task handed A, B, A has two rows for A. The row also carries facts of one period: `statusId`, `invitationSentDate`, `invitationDigest`, `snoozedThruDate` (`EffortEntities.xml:789-804`). Every other read found is as of now (about forty `conditionDate(..., null)` finds in `work/ProjectServices.xml`, `ResourceServices.xml`, `ProjectReportServices.xml` and others). |
| `WorkEffortAssoc` (legacy, 11 fields added) | `[workEffortId, toWorkEffortId, workEffortAssocTypeEnumId, fromDate]` | the first three | `workEffortAssocId` | Three of its types need several rows for one key. `WeatRoutingComp`: each release of a routing ends the row of every operation and creates the next with the approved standards (`work/Routings.js:383-434`), and a run reads the rows in effect at its method date (`:67-73`, `released(id, date)`). `WeatSprint`: a task taken out of a sprint and put back gets a second row (`work/TaskServices.xml:582-594`, with a special case for a row ended "in the same instant", `:590-592`), and the sprint report reads every membership's from and thru dates (`work/ProjectReportServices.xml:18`, `:101-103`). `WeatRecurrenceInstance`: `fromDate` is not a period but the start of the instance replaced (the iCalendar RECURRENCE-ID), "so these rows are not date-filtered" (`EffortEntities.xml:605-609`; `work/EventServices.xml:1156-1159`). |
| `WorkEffortProduct` (legacy, 3 added) | `[workEffortId, productId, fromDate]` | `[workEffortId, productId, typeEnumId]` | `workEffortProductId` | Reads are as of now: a run's aggregate rows (`work/Production.js:265-267`), a work order's open part lines (`work/MaintenanceMaterials.js:59`, `openAt`). Receipts and issuances join by work effort and product, not by date (`EffortEntities.xml:933-936`). `typeEnumId` joins the key: the legacy key let a run consume and produce one product as two rows told apart only by date. |
| `WorkEffortAssetAssign` (legacy) | `[workEffortId, assetId, fromDate]` | `[workEffortId, assetId]` | `workEffortAssetAssignId` | A booking of equipment for an event: created requested or assigned (`work/EventServices.xml:2282`), released by `thruDate` (`:2292-2317`). Its twin for rooms, `WorkEffortFacility [workEffortId, facilityId]`, already has no date in its key and a "Request Again" transition from denied (`EffortEntities.xml:738-765`). Not checked: whether the conflict check (`work/EventServices.xml:1982`) reads the row's dates or the event's. |
| `WorkEffortContactMech` (legacy) | `[workEffortId, contactMechId, contactMechPurposeId, fromDate]` | the first three | `workEffortContactMechId` | Read by one service (`work/WorkEffortServices.xml:162`); nothing writes it ([5](#5-unused-entities)). |
| `WorkEffortGitRepository` (new) | `[workEffortId, repositoryId, fromDate]` | `[workEffortId, repositoryId]` | `workEffortGitRepositoryId` | Linked (`work/GitServices.xml:50`), ended (`:64`), read as of now (`smithy/SmithyCore.js:334`). |

Lock the work effort when linking. End by link id. Relinking the same repository creates another period.
Check that Smithy sees only effective links and that earlier links still resolve.

`WorkEffortGitRef [workEffortId, repositoryId, refName]` has `thruDate` outside the key. Check the same
single-state conditions before keeping that key. Give repeatable links period ids.
`WorkEffortFacility`, `WorkEffortCategoryAppl`, `WorkEffortCommEvent`, `CalendarWorkEffort`, `WorkEffortRecord` have
no date and stay.

For assignments and links, existing writers already create successor rows and
almost every find is by fields, not by the full key. What changes is each update or delete by key (Marble's
`Task/EditUsers.xml:35`, `Project/EditUsers.xml:35`, `Party/PartyProjects.xml:29`, `:37`, `Party/PartyTasks.xml:22-24`,
`MyAccount/User/Task/TaskDetail.xml:81`, `Calendar/EventDetail.xml:51-54`; `work/EventServices.xml:1615`;
`work/MaintenanceWork.js:1006,1034,1061`), which pass `fromDate` today. Resolve the assignment at a time
entry's start. Preserve the original actor when a sprint member is removed and re-added by another user within
a minute. Change `TaskServices.xml:609–645` and `ProjectReportServices.xml:167–175` together. Use the association
id and exact change id for attribution. Keep the legacy key map for historical events (F6).

Keep successive bookings. `ProductionOrders.js:1151–1196,1289–1304` checks equipment across runs.
Serialize conflicting reservations by asset. Include type in the product match and filter dates in the nine
view members. Check totals across repeated planned parts. Keep the start of each repository link for ordering.

Writers to convert with the keys:

| Service | Where | Case |
|---|---|---|
| Maintenance planned part | `work/MaintenanceMaterials.js:423-432` | Every change of a part line ends the row and creates the next; the line's `fromDate` is the concurrency token (`:423`, compared to the second). Keep the periods and guard changes with the loaded id and original `lastUpdatedStamp`. |
| A run's product rows | `work/Production.js:254-286` (`writeProducts`) | A product taken off a run and put back. It keys by product alone (`:259`), so a product that is both material and output keeps the first line's type: to fix with the key. |
| `add#WorkEffortProduct` | `work/WorkEffortServices.xml:923` | Not read: whether it creates beside an ended row. |
| Equipment booking | `work/EventServices.xml:2282` | Released, then booked again. |
| Project repository | `work/GitServices.xml:50` | Unlinked, then linked again. |
| Other writers retaining periods | `work/WorkEffortServices.xml:331-343`, `:388-403`; `work/TaskServices.xml:582-594`; `work/Routings.js:383-434`; `work/MaintenanceWork.js:1006-1069` | Only the key changes. |

Not checked: demo and test data for a repeated natural key (10 data files and 94 test files name `WorkEffortParty`).

### Dated settings rows and events keyed by their time

| Entity | Key now | New key | What refers to the row by its date today |
|---|---|---|---|
| `ProductionPolicy` (new) | `[organizationPartyId, facilityId, fromDate]`, `facilityId` `_NA_` for the organization's row (`ProductionEntities.xml:375`) | `productionPolicyId`; `facilityId` empty for the organization | Read as of a run's release, layered facility over organization over defaults (`work/ProductionPolicy.js:163-193`). `expectedFromDate` is the concurrency token (`:266`, `:313`; seven uses in `work/ProductionServices.xml`, five in `mr-boss/screen/Manufacturing/Settings/ProductionSettings.xml`). A second row at one instant is refused in code (`:317`). |
| `ProductionReason` (new) | `[organizationPartyId, reasonCode, fromDate]` | `productionReasonId`, with `[organizationPartyId, reasonCode]` indexed | A dated version of a code's classification: an event reads the row in effect at its own date and copies the classification (`work/ProductionPolicy.js:342-345`; `work/ProductionDowntime.js:77`, `:174`). `expectedFromDate` in `mr-boss/screen/Manufacturing/Settings/ReasonCodes.xml` (six uses). Events name the code, not the row; `reasonCode` is an `id` on `ProductionChange` and `ProductionDowntime` and `text-short` on `ProductionCostEvent`, `ProductionQuantityEvent`, `ProductionLoss` and `MachineRuntimeEvent`: one type. |
| `MaintenancePolicy` (new) | `[organizationPartyId, fromDate]` | `maintenancePolicyId` | Read by `policyOf(organizationPartyId, at)` (`work/MaintenanceWork.js:267`); `storePolicy` ends the row in effect and any planned later by their full keys (`:340-368`). No `expectedFromDate` is taken; not checked what guards two concurrent stores. |
| `MaintenanceScheduleTerm` (new) | `[maintenanceScheduleId, fromDate]` | `maintenanceScheduleTermId` | `MaintenanceOccurrence.termFromDate` (`Estimate...Entities.xml:310`) is a copy of the key, written and read in `work/MaintenancePlans.js:621`, `:716`, `:1309-1317`, `:1395`, `:1726-1786`: it becomes `maintenanceScheduleTermId` with a relationship. |
| `MaintenanceTeamDefaults` (new) | `[teamPartyId, fromDate]` | `maintenanceTeamDefaultsId` | Ended by its full key (`work/MaintenanceDispatch.js:264-266`); found as of now (`:124`). |
| `WorkEffortStepPolicy` (new) | `[workEffortId, fromDate]` | `workEffortStepPolicyId` | A change ends the row and creates the next (`work/WorkProcesses.js:127-153`); an amendment changes an open execution's from its effective date (`EffortEntities.xml:1513-1516`). |
| `WorkEffortProcessPolicy` (new) | `[workEffortId, fromDate]` | `[workEffortId]`: an extension, `fromDate` a field | No writer ends a row and starts another: one create per template (`work/MaintenanceProcedures.js:921`) and per execution (`work/WorkProcesses.js:306`), every other write an update in place by the key (`work/MaintenanceProcedures.js:214`, `:886`, `:1379`, `:1389`, `:1436`). The reader takes the latest (`:87`). Its effectivity is `effectiveFromDate` and `effectiveThruDate`, fields already. |
| `WorkEffortNote` (legacy) | `[workEffortId, noteDate]` | Converted (M2) | Marble updates by key (`MyAccount/User/Task/TaskDetail.xml:56`, `Calendar/EventDetail.xml:39`, `SimpleScreens/Manufacturing/Run/EditRun.xml:56`). |

`ProductionAllocationPolicy`, `ResourceBookingPolicy`, `EventRegistrationOffer`, `WorkCenterRate`,
`WorkCenterCapacity` and `WorkCenterAlternate` have a sequenced id and dates as fields already.
Replace the `expectedFromDate` edit guard on `ProductionAllocationPolicy` (`ledger/ProductionCostServices.xml`)
with the loaded id and `lastUpdatedStamp`. Recheck the schedule under the scope lock. Keep the booking
decision's `expectedFromDate` and `expectedThruDate` as the span reviewed (`work/ResourceBookingDecisions.js:319`).

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `ProductionPolicy` | `facilityId` with `_NA_` | The scope is a match dimension (facility, then those above it: `work/ProductionPolicy.js:149-180`). | `productionPolicyId`, above. A policy by product category or work center is then a new field. |
| `WorkEffortSetting` | `[workEffortId, settingTypeEnumId]` | Yes: one value of a setting for a project (`EffortEntities.xml:1011-1017`). | Keep. |
| `WorkEffortSkillStandard`, `WorkEffortAssetNeeded` (legacy) | `[workEffortId, skillTypeEnumId]`, `[workEffortId, assetProductId]` | Yes: one requirement of a skill or an equipment model per step; a release captures them by that key (`work/Routings.js:406-418`). | Keep. |
| `WorkEffortReminder` | `[workEffortId, partyId, reminderSeqId]` | A line under a party of an event. | Keep. |
| `EventRegistrationTerms` | `[eventRegistrationOfferId, termsRevision]` | Yes: the words of one revision, written once. | Keep. |
| `WorkEffortGitCommit` | `[workEffortId, repositoryId, commitId]` | Yes. | Keep. |
| `MethodReleaseItem` | `[methodReleaseDecisionId, itemSeqId]`, `itemSeqId` an integer | A line of a decision. | Keep; the integer is `itemSeq` by the naming rule. |

### Key names (K3)

| Entity | Key now | New name | Also renamed |
|---|---|---|---|
| `EventRegistrationPolicy`, renamed `EventRegistrationOffer` (#5) | `registrationPolicyId` | `eventRegistrationOfferId` | six entities' foreign keys |
| `EventRegistration` | `registrationId` | `eventRegistrationId` | `EventAttendance` (its extension, same key), `EventRegistrationAction`, `EventRegistrationContent` |
| `EventReservation` | `reservationId` (shared with another entity, first pass appendix) | `eventReservationId` | `EventRegistration.reservationId` |
| `EventTicketType` | `ticketTypeId` | `eventTicketTypeId` | `EventRegistration`, `EventAttendance` |
| `EventCommunicationSchedule` | `scheduleId` | `eventCommunicationScheduleId` | |
| `EventRegistrationAction` | `actionId` (shared with two others) | `eventRegistrationActionId` | |
| `CalendarProjection` | `projectionId` (shared with `ContactProjection`) | `calendarProjectionId` | the collection id `projected-{projectionId}` (`CalendarEntities.xml:150`) |
| `MaintenanceLookupApplicability` | `applicabilityId` | `maintenanceLookupApplicabilityId` | |
| `ProductionScheduleChange` | `scheduleChangeId` | `productionScheduleChangeId` | |
| `WorkEffortExecutionAmendment` | `executionAmendmentId` | `workEffortExecutionAmendmentId` | `WorkEffortCheck`, `WorkEffortWaiver` |

Built (December 16, K3 batch 4D): every key of the table but the offer's (already `eventRegistrationOfferId`) is renamed,
with its children: `EventRegistration.eventReservationId` and `eventTicketTypeId`, `EventAttendance` keyed by
`eventRegistrationId` as its extension with `eventTicketTypeId`, `EventRegistrationAction.eventRegistrationId`, and the
work effort check's and waiver's `workEffortExecutionAmendmentId`. `EventAttendance.deviceId` follows the framework's
`DeviceCredential` key as `deviceCredentialId`, with its `one-nofk` relationship. The organization rule of an action, the
Chatter and files check of a registration, the external access of a reservation, the marketing leads, automations,
engagement and party merge, BOSS's Marketing and Manufacturing readers and the seed and demo rows read the new names.
Service parameters, screen parameters, notification messages and answers keep the old names (`registrationId`,
`reservationId`, `ticketTypeId`, `scheduleId`, `actionId`, `applicabilityId`, `scheduleChangeId`,
`executionAmendmentId`), mapped at the boundary; the CalDAV collection id stays `projected-{id}`, and a projection's owner
service still receives `projectionId`. No REST path holds one of these keys (R34 applies to none). None is a Java entity,
so no import set changes. A database made before this change is cleaned and loaded again (R28).

### Extensions (K5)

`WorkEffort` has 100 fields, 53 added by the port. Four are general and stay: `sequenceNum`, `estimatedPoints`,
`healthEnumId`, `isTemplate` (`EffortEntities.xml:181-191`). Fourteen `method*` fields are in the base definition
(`EffortEntities.xml:193-212`) and 35 are in `...Extensions.xml:37-151`. They are three groups by the kind of work
effort that has them:

| Extension | Implied by | Fields (new names without the prefix) | Writers | Readers |
|---|---|---|---|---|
| `WorkEffortMethod [workEffortId]` | `purposeEnumId` `WepRouting` (a routing: two of the fields) or `WepRoutingTask` (its operation; with no parent, an operation template: `work/OperationTemplates.js:42`) | `methodDraft`, `methodRemoved`, `methodFromDate`, `methodBatchQuantity`, `methodQuantityUomId`, `methodMachineSetupTime`, `methodMachineRunTime`, `methodWorkCenterId`, `methodPredecessorIds`, `methodChangeReason`, `methodSourceWorkEffortId`, `methodRequiredEvidence`, `methodInspectionTemplateId`, `methodArchived` | `work/Routings.js` (49 mentions), `work/OperationTemplates.js` (42), `work/RoutingServices.xml` (23), `product/MethodTransfer.js` (5), `product/MethodReleases.js` (2) | `work/ProductionQuality.js`, `ProductionShopFloor.js`, `ProductionSchedule.js`, `ProductionOrders.js`; `mr-boss/service/ironstone/products/Methods.js` (10), `manufacturing/Methods.js`, `Manufacturing.js`; screens `mr-boss/screen/Manufacturing/Routings/OperationTemplates.xml` (19), `Shared/RoutingDetail.xml` (8) |
| `ProductionRun [workEffortId]` | `purposeEnumId` `WepProductionRun` made by `create#ProductionOrder` (a legacy run has no row: `work/ProductionOrders.js:592-595`) | The run (7): `productionRevision`, `productionMethodDate`, `productionReleaseDate`, `productBomId`, `productionRoutingId`, `productionMethodRefs`, `productStandardCostId`. Demand (3): `demandOrderId`, `demandOrderItemSeqId`, `demandRequirementId`. Origin (2): `productionSourceRunId`, `productionSourceEnumId`. Release (4): `productionStagedRevision`, `productionStagedByUserId`, `productionStagedDate`, `productionGatesDate`. Cost close (3): `productionCostClosedDate`, `productionCostCloseTransId`, `productionAllocationPolicyId`. Cost review (6): `productionCostReviewStatusId`, `...ReviewDate`, `...ReviewByUserId`, `...ReviewRevision`, `productionCostAccountingDate`, `productionCostReviewNote` | `work/Production.js` (25), `ProductionOrders.js` (17 and the staged six), `ProductionChanges.js` (13, and the origin); cost close: `ledger/ProductionCostClose.js` (18), `ledger/ProductionCostServices.xml`; cost review: `work/ProductionCosts.js` (17) | `work/ProductionQuality.js`, `ProductionReports.js`, `ProductionShopFloor.js`, `ProductionQuantities.js`, `ProductionMaterials.js`, `ProductionPolicy.js`; demand: `product/Quality.js` (24), `work/ProductionSubcontracts.js`; `mr-boss/service/ironstone/accounting/ProductionCosts.js` (8), `warehouse/Production.js`; screens `mr-boss/screen/Manufacturing/WorkOrders/WorkOrderDetail/Overview.xml`, `mr-marble/screen/SimpleScreens/Manufacturing/Run/EditRun.xml` |
| `ProductionOperation [workEffortId]` | A `WetTask` child of a released run (`work/Production.js:482-488`) | `routingOperationWorkEffortId`, `operationSequenceNum`, `workCenterFacilityId`, `scheduleRevision`, `productionGoodQuantity`, `productionLossQuantity`, `productionStartOverride`, `productionStartOverrideChecks`, `productionStartOverrideByUserId`, `productionStartOverrideDate` | `work/Production.js` (14), `ProductionSchedule.js` (18), `ProductionShopFloor.js` (12 and the override and quantities, 14), `ProductionChanges.js` (30) | `work/ProductionOrders.js`, `ProductionMaterials.js`, `ProductionQuantities.js`, `ProductionQuality.js`, `ProductionReports.js`, `ProductionCalendar.js`; `humanres/Schedules.js` (9: a person's schedule reads the work center); `product/SupplyPlanning.js`; screens `mr-boss/screen/Manufacturing/ShopFloor/OperationExecution.xml`, `WorkOrders/WorkOrderDetail/Components.xml`, `Operations.xml` |

What it costs. No view entity selects any of the 49 (searched `entity/` for each name; the hits are other entities'
own fields). Every use is a find on `WorkEffort` in a script. The field names are named in 36 service files (22 for
the run and operation groups, 14 for the method group), 5 screens, 3 data files and about 46 test files. A list that
filters runs by a production field (`work/ProductionOrders.js:963`) or operations by work center
(`work/ProductionSchedule.js`) then reads a view of `WorkEffort` and its extension. Two things move with the method
fields: a routing release captures audit-log references of `WorkEffort` fields by name (`work/Routings.js:18-32`,
`:380`, `:405`), kept in `MethodReleaseDecision.auditRefsJson`, and reads them back (`:80-82`); and the released
copy of the same standards on `WorkEffortAssoc`, below. None of the 49 exists in Moqui Java: no migration cost.

A fourth extension is on `WorkEffortAssoc`. Ten of its eleven added fields are the released standards of a routing
operation (`setupTime`, `runTime`, `machineSetupTime`, `machineRunTime`, `batchQuantity`, `quantityUomId`,
`timeUomId`, `workCenterFacilityId`, `predecessorWorkEffortIds`, `methodReleaseDecisionId`:
`EffortEntities.xml:572-581`). The eleventh, `lagDays`, is the lag of a project dependency (`WeatDependsOn`), which
project scheduling reads and writes (`work/TaskServices.xml:743-777`, `:950`; `work/ProjectServices.xml:1193`; BOSS's
timeline), and stays on `WorkEffortAssoc`. Proposed: `RoutingOperationStandard [routingOperationStandardId]` with the
routing, the operation, `sequenceNum`, `fromDate`, `thruDate` and those ten, written by a release in place of the
`WeatRoutingComp` row (`work/Routings.js:420-435`); `MethodReleaseItem.lineId` then names it. `sequenceNum` is a
legacy field of `WorkEffortAssoc` that the release also writes, and production puts the operations in its order
(`work/ProductionOrders.js:1350`). The readers of the released rows move with it: `Routings.js:73`, `:383`,
`ProductionOrders.js:1336`, `ProductionMaterials.js:141`, `ProductionQuality.js:400`, `ProductionSchedule.js:111`,
`ProductionCalendar.js:212`, `ProductionShopFloor.js:133`, and the demo rows
(`mr-boss/data/demo/24Manufacturing.xml:140`). No Moqui Java service wrote `WeatRoutingComp`: only its entity file
names the value, so the import has rows only where a site made them by hand.

And `WorkEffortRecurrenceInstance [workEffortId]`, keyed by the changed instance, with the series and
`recurrenceDate`, unique together, in place of the `WeatRecurrenceInstance` row whose `fromDate` is not a period. It
is used for recurring tasks as well as events: `work/EventServices.xml`, `CalendarServices.xml`,
`CalendarDavServices.xml`, `TaskServices.xml` (which writes the rows of a recurring task) and
`ResourceBookingDecisions.js`; `party/CommunicationServices.xml`; `marketing/MarketingCalendar.js`; in mr-boss
`commons/EventServices.xml`, `CalendarServices.xml`, `CalendarDemoServices.xml`, `projects/WorkItemServices.xml` and
`Calendar/EventDetail.xml`; and Marble's `TaskLabels.js`. `WorkEffortAssoc` gets its sequenced id either way
(sprints).

The type and purpose that imply each existing extension of this domain:

| Extension | Implied by | Evidence |
|---|---|---|
| `MaintenanceWorkOrder [workEffortId]` | A root `WetTask` of purpose `WepMaintenance` with no project; the row is what makes the root managed | `Estimate...Entities.xml:53-56`; `work/ProcessServices.xml` `check#ManagedWork` reads it by name |
| `WorkEffortRecurrence [workEffortId]` | Any event (`WetEvent`) or task with a rule; no type value | `EffortEntities.xml:969-975` |
| `RegistrationEvent [workEffortId]` | A `WetEvent` an organization offers registration for | `Measurement...Entities.xml:120-123` |
| `WorkEffortProcessPolicy` (proposed `[workEffortId]`) | A process root: `isTemplate` Y for a template, else an execution; `processPolicyEnumId` says whose | `EffortEntities.xml:1313-1318` |
| `EventAttendance [registrationId]` | An `EventRegistration` checked in | `Measurement...Entities.xml:499-506` |
| `CalendarSubscription [calendarId]` | A `Calendar` of kind `CalkSubscription` | `CalendarEntities.xml:105-110` |
| `WorkCenter [facilityId]` | A `Facility` used as a work center | `ProductionEntities.xml:843-846` |

`TrainingSession`, `PersonGoal`, `ChecklistTemplate`, `ChecklistStep`, `EmploymentChecklist`, `ApplicationInterview`
and `CollectionActivity` are other domains' and were not read; `mantle.work.calendar.EventManager` names three of
them as the owners of their events (`entity/humanres/AbilityEntities.xml:268`,
`RecruitmentAndScheduleEntities.xml:101`, `LeaveEntities.xml:299`).

## 3. Merges

### Content (M1, Q2)

| Entity | Result | Facts of its own, and what refers to it |
|---|---|---|
| `WorkEffortContent` (legacy, 3 added) | Stays | `fromDate`, `thruDate` (a published instruction is dated; a publish ends the one before) and `contentChecksum` (`EffortEntities.xml:688-692`), which becomes `contentHash`, the name `RecordContent` uses ([Party, The content hash](Party.md#the-content-hash)): 7 service and entity files in mr-mantle, 3 files in mr-boss, 2 tests. Referred to by `WorkEffortCheckEvidence.workEffortContentId`, part of its key (`:1478`, `:1482`), `WorkEffortApproval.workEffortContentId` (`:1171`, `:1184`), `InstructionAcknowledgment.workEffortContentId` (`ProductionEntities.xml:756`) and `WorkEffortProcessPolicy.publishedContentId` (`EffortEntities.xml:1351`). Evidence a check names is protected from removal (`:1475-1476`). 21 service and screen files, 18 tests. |
| `EventRegistrationContent` (new) | Merges | Plain shape (`Measurement...Entities.xml:478-485`). Written by `create#EventRegistrationContent` (`work/EventRegistrationServices.xml:558`, `work/EventRegistrationPlaces.js:1206-1210`) through the record files map (`mr-boss/service/ironstone/shared/RecordFilesServices.xml:92-93`). No view, no foreign key to it, no test names it. |

### Notes (M2, Q3)

| Entity | Writers | Readers | What the conversion carries |
|---|---|---|---|
| `WorkEffortNote` | Only Marble's legacy screens, by the entity's own create and update: `mr-marble/screen/MyAccount/User/Task/TaskDetail.xml:54-56`, `Calendar/EventDetail.xml:37-39`, `SimpleScreens/Manufacturing/Run/EditRun.xml:55-56`. No Mantle service writes one. | Those screens (`EventDetail.xml:116`, `EditRun.xml:187`), `work/WorkEffortServices.xml:177` (the work effort's display information), the record chatter (`mr-boss/service/ironstone/shared/ChatterServices.xml:868`), the `WorkEffort` master (`EffortEntities.xml:509`) | `noteText`, `noteDate`, `userId`, `internalNote`. BOSS's projects and tasks already use communication events on the work effort (`WorkEffortCommEvent`, 10 service files; `WorkEffortUpdate` for a status update). The smallest of the six conversions. |

### References to any record (M3)

| Entity | Fields now | Points at | Proposal |
|---|---|---|---|
| `WorkEffortRecord` | `recordEntityName`, `recordId` | Any registered record without a join of its own (`EffortEntities.xml:953-960`) | The convention's form; stays in this package (R3). |
| `ProductionCostEvent` | `sourceEntityName` and `sourceId` (both `text-medium`), `sourceRevision`; unique with the cost component (`ProductionEntities.xml:140-142`, `:202-207`) | The record that caused the cost: an issuance, a receipt, a time entry, a machine runtime interval, a service acceptance or bill match (`:120-125`). The same row also has typed ids for most of these (`assetIssuanceId`, `assetReceiptId`, `timeEntryId`, `orderId`, `invoiceId`). | `recordEntityName`, `recordId` as an `id`, with a `source` prefix (the entity has two pairs). Not checked: the exact values `work/ProductionCosts.js` writes, and whether any is not a single-key record. |
| `ProductionCostEvent` | `rateEntityName` (`text-medium`), `rateId` | The rate row: an asset's acquire cost, the frozen standard, a `WorkCenterRate` or a `RateAmount` (`:126-128`) | `rateRecordEntityName`, `rateRecordId`. |
| `MethodReleaseDecision` | `methodEntityName`, `methodId` | A routing, as `WorkEffort` (`work/Routings.js:453-456`), and a bill of material (`product/MethodReleases.js`, not read) | Becomes the `Approval`'s subject (M5). |
| `MethodReleaseItem` | `lineEntityName`, `lineId`, `fromDate`, `previousFromDate` | For a routing the entity is `WorkEffortAssoc` and `lineId` is the operation's work effort id: one part of a four-part key, the date in a second column (`work/Routings.js:401`, `:449`, `:467`) | A real id once the line has one (`routingOperationStandardId`, `bomItemId`); `previousFromDate` goes. |
| `EventManager` | `entityName`, `fieldName` | Not a record: an entity whose rows mark events as managed by an application; four seeded rows (`ProductionEntities.xml:359` and three in `entity/humanres/`) | Leave: a registry by entity, as `RecordLinkType` is. |

### Policies and settings (M4)

As built (December 14): the organization is a field, the author is `createdByUserId`, filled by the engine, and
`changeReason` says why a row started. Ending a row leaves its reason alone: why it ended is the change reason of
`thruDate` in the audit log, which also has who changed a row that is edited in place.

| Entity | Key now | Differs from the one form |
|---|---|---|
| `ProductionPolicy` | `productionPolicyId` | In the form, with `facilityId` as the scope; every field audit-logged. |
| `ProductionReason` | `productionReasonId` | In the form. A code list, not a policy: one row per code and version. |
| `ProductionAllocationPolicy` | `productionAllocationPolicyId` | In form: organization, dates, `changeReason`, `createdByUserId`. |
| `MaintenancePolicy` | `maintenancePolicyId` | In the form. A planned policy is changed in place; its fields are audit-logged. |
| `MaintenanceTeamDefaults` | `maintenanceTeamDefaultsId` | In the form, for a team; its organization is a field. |
| `MaintenanceScheduleTerm` | `maintenanceScheduleTermId` | In the form, for a plan. A draft's terms are changed in place, dated only from activation; its fields are audit-logged. |
| `ResourceBookingPolicy` | `resourceBookingPolicyId` | In form; the owner is one of `assetId` and `facilityId`; `revision`. |
| `EventRegistrationOffer` | `eventRegistrationOfferId` | Not a policy, so it is named an offer (#5): one occurrence's, with a status, `offerRevision`, `termsRevision` and published and closed stamps. |
| `WorkEffortSetting` | `[workEffortId, settingTypeEnumId]` | Name and value, a scalar, typed by an enumeration whose `optionValue` names the `ProjectPolicy` setting it falls back to. |
| `ProjectPolicy` | `projectPolicyId` | In the form: an organization's Projects settings. |
| `ProjectProfile` | `[workEffortId]` | Not dated: an extension of the project (K5) with the settings that are lists or name a record (#29): the modules, the work item and request types offered, the intake mail account, the triage assignee, the default request type, the documentation space and the Estimate milestone. An empty field falls back on the `ProjectPolicy` column of the same name. |
| `WorkEffortProcessPolicy`, `WorkEffortStepPolicy` | `[workEffortId]`, `workEffortStepPolicyId` | Facts of a process and its steps, not an organization's settings: above. |

How the row in effect is found: by the one date test, `EntityLib.active`. `work/ProductionPolicy.js` then reads from
the organization down to the facility, since a narrower row sets only some values, and does not use
`EntityLib.rowInEffect`.

### Approvals and decisions (M5, Q4)

| What | Subject | Revision | Policy and step | Outcome | Who, when, why | No place in the one model |
|---|---|---|---|---|---|---|
| `WorkEffortApproval` | `workEffortId` (a milestone's gate) | none; the file approved is `workEffortContentId` | The project's settings `WstApprovalRequired`, `WstApproverParty` (`work/ProjectServices.xml:3508-3522`); one step | `statusId`: requested, approved, refused, cancelled | `approverPartyId`, `requestedByUserId`, `requestedDate`, `requestComments`, `decidedByUserId`, `decidedDate`, `decisionComments` | `recordedFor` (a manager recorded the approver's answer: `:3592`, `:3658`); the content id. The approver is a party who may be a client contact with no user. |
| `MethodReleaseDecision`, `MethodReleaseItem` | `methodEntityName`, `methodId` | `inputFingerprint`; `auditRefsJson` names the values approved | none; the permission to approve (`work/Routings.js:361`) | approved only: a create-only fact | `approvedByUserId`, `approvedDate`, `changeReason`, `fromDate` (when it takes effect) | `fromDate`, `auditRefsJson`, and the items (which lines started and ended): an extension keyed by the decision. |
| `WorkEffortProcessPolicy` columns | the procedure (a template root) | none | `MaintenancePolicy.procedureSelfApproval` | the template's status | `approvedByUserId`, `approvedDate`, `lastAuthorUserId`, `lastAuthoredDate`, `effectiveFromDate`, `publishedContentId` | The effective date and the published file. |
| `WorkEffortWaiver` | a step, with the failed check it answers | none | The step policy's `waiverAllowed` | a waiver stands until ended (`thruDate`) | `userId`, `partyId`, `waivedDate`, `reason` | Not an approval of a request: a supervisor's own decision. It stays, as `ServiceAcceptance` does in order's read. |
| `ProductionChange` | a run | `runRevision`, `previewKey` | Two reviews in fixed order for an amendment (a method approver, then a supervisor), one for a substitution (`ProductionEntities.xml:25-27`; `work/ProductionChanges.js:806-808`) | `statusId`: requested, applied, refused | `requestedByUserId`, `requestedDate`, `methodApprovedByUserId`, `methodApprovedDate`, `supervisorApprovedByUserId`, `supervisorApprovedDate`, `refusedByUserId`, `refusalReason`, `reason` | The change itself (lines, quantities, `planJson`) stays on `ProductionChange`; the two reviews are two steps of one `Approval`. |
| `ProductionScheduleChange` | an operation | `fromRevision`, `runRevision` | A scheduler without the override permission requests; a supervisor decides (`:658-661`) | `statusId` | `requestedByUserId`, `requestedDate`, `decidedByUserId`, `decidedDate`, `decisionReason` | The move and its conflicts stay. |
| `ProductionLoss` | itself | none | The reason's `approvalThreshold` (percent of the run) | `statusId`: pending, approved, refused | `requestedByUserId`, `approvedByUserId`, `approvedDate` | Nothing. |
| `ProductionDowntime` | itself | `revision` | `approvalThreshold` (minutes), `approvalRequired` | none: approved when `approvedByUserId` is set | `approvedByUserId`, `approvedDate` (`work/ProductionDowntime.js:284`) | Nothing. |
| `ProductionQuantityEvent` | an overproduction request of an output line | `runRevision` | `ProductionPolicy.overProducePercent` | `approvalStatusEnumId` | `approvedByUserId`, `approvedDate` (`work/ProductionQuantities.js:963`, `:1006`) | The result is copied to `ProductionRunLine.overApprovedQuantity`, `overApprovedByUserId`, `overApprovedDate` (`:999`): a second copy of who approved. |
| `WorkEffort` staged release | a run | `productionStagedRevision` | none | holds while the run stays at that revision | `productionStagedByUserId`, `productionStagedDate` (`work/ProductionOrders.js:556`) | Nothing. |
| `WorkEffort` cost review | a run | `productionCostReviewRevision` | `ProductionPolicy.closeApproval` | `productionCostReviewStatusId` | `productionCostReviewByUserId` is who asked (`work/ProductionCosts.js:504`); the approver was not found on the row (not checked in `ledger/ProductionCostClose.js`) | `productionCostAccountingDate`. |
| `WorkEffort` start override | an operation | none | none | given | `productionStartOverrideByUserId`, `...Date`, `productionStartOverride` (the reason), `...Checks` | A supervisor's own override, as a waiver is: stays. |
| `WorkCenterRate` | itself | none | none | `state` (`approved`, set in the same write: `work/Routings.js:512`, `:535`) | `approvedByUserId`, `approvedDate`, `changeReason` | Nothing; there is no request, so no separate approval exists today. |
| `WorkEffortAllocation` | itself | none | "one who approves allocations" | `statusId` | `requestedByUserId`, `requestedDate`, `reviewedByUserId`, `reviewedDate`, `reviewComments` (`work/ResourceServices.xml:593-649`) | Nothing. |
| Resource bookings | `WorkEffortFacility`, `WorkEffortAssetAssign` | the meeting's span (`expectedFromDate`, `expectedThruDate`) | `ResourceBookingPolicy.approvalModeEnumId`; approvers are parties in the role `BookingApprover` | the booking row's `statusId`; the reason in `comments` | not on the row (`work/ResourceBookingDecisions.js`, the notices carry it) | The approvers by role on the resource. |

**What each form becomes.** Decided December 13 (R35), from the table above and M5. The requester and the decider must
differ by default in each that moves.

| Form | Decided | In the model |
|---|---|---|
| `WorkEffortApproval` | Moves | A kind whose default candidate is the project's approver party. The approver's answer is `decidedByPartyId` with `recordedByUserId` where a manager enters it. The file is evidence of the step. |
| `MethodReleaseDecision`, `MethodReleaseItem` | The release stays; its approval moves | The release is what took effect, with its lines and audit references. It names its `approvalId`. |
| `WorkEffortProcessPolicy` columns | Move | `MaintenancePolicy.procedureSelfApproval` becomes the rule's. The effective date and published file stay. |
| `ProductionChange` | The change stays; its two reviews move | One approval with two steps in order, the method approver and then the supervisor. |
| `ProductionScheduleChange`, `ProductionLoss`, `ProductionDowntime`, `ProductionQuantityEvent` | The fact stays; its approval moves | One step. The kind's hook answers whether the threshold asks for it. `ProductionRunLine`'s copy of who approved goes. |
| Staged release, start override | Move | The approval and its decision are made together, as a credit hold's release is, and the requester is recorded, which neither does today (S3). |
| Cost review | Moves | A kind at the cost review's revision, asked where `ProductionPolicy.closeApproval` says. |
| `WorkEffortAllocation` | Moves | One step, by whoever approves allocations. |
| `WorkEffortWaiver` | Stays | A supervisor's own answer to a failed check, not to a request. |
| `WorkCenterRate` | Stays | No one asks: the permission decides. A kind can be added later. |
| Resource bookings | Stay | The booking's status decides, by the resource's own approvers. Record the decider on the booking row. |

`MaintenanceOccurrence.decidedByUserId` and `decisionReason` record a planner's skip or correction, not an approval.
Not read: the approval of planned maintenance work over `MaintenancePolicy.approvalThresholdHours`.

The original checks before S3 were as follows.

| Approval | Who may not approve | How |
|---|---|---|
| Maintenance procedure | Its last author, unless `MaintenancePolicy.procedureSelfApproval` | `work/MaintenanceProcedures.js:1344-1345` (`SELF_APPROVAL`); the approver list leaves the author out (`:1259-1263`). |
| Milestone gate | Nobody is refused: the approver is one named party of the project; another user's answer is marked `recordedFor` | `work/ProjectServices.xml:3516-3518`, `:3592`. |
| Production loss, downtime, overproduction, substitution, amendment, schedule override, staged release | Nobody: the permission `PRODUCTION_SUPERVISE` alone decides. A supervisor who reports a loss or asks for a substitution approves it in the same call | `work/ProductionQuantities.js:594`; `work/ProductionChanges.js:315`, `:336`. A search of the production scripts for a comparison of the approver with the requester found none. |
| Routing release, work center rate | Nobody: the permission to approve | `work/Routings.js:361`, `:493-535`. |
| Allocation | Nobody: a requester who is also an approver allocates at once | `work/ResourceServices.xml:435`. |

Preserve S3's default refusal and explicit production policy exception. Capture the requester for staged
release and start override. Recheck policy, contributor, revision and evidence at action time (R14).
Exercise a new requirement while a release waits and a requester who also has supervisory permission.

`SmithyRunApproval` (and `SmithyMergeRequest`'s run and bot confirmations) stays outside the model: it authorizes a
pipeline run by a site's roles, not an organization's approval of a document ([Marketing and public, M5](Marketing-Public.md)).

**As built (December 16).** Each form is an `ApprovalKind` with its hook. Production's are
`work/ProductionApprovals.js` (`ProductionServices.answer#ApprovalKind`), whose per-kind facts come from the module of the
form (its `approvalKinds`); work's are `work/WorkApprovals.js` (`WorkApprovalServices.answer#ApprovalKind`). The
requester is never the decider unless the policy allows it. For production that policy is `ProductionPolicy.allowSelfApproval`,
the kinds' self-approval answer, and S3's code `SELF_APPROVAL_DENIED` stays. Such a decision is marked `isSelfApproved`.
None of these forms had a Java source table, so no Java import set changed.

| Form | Kind and record | As built |
|---|---|---|
| Loss | `WakProductionLoss`, `ProductionLoss` | Asked above the reason's threshold, with whoever recorded it as requester. The loss is applied, and becomes `PlsApproved`, only when the approval is complete. Until then the answer is `WAITING`. A supervisor's own exceptional loss is approved in the same call only with `allowSelfApproval` Y. `requestedByUserId`, `approvedByUserId` and `approvedDate` leave the loss. |
| Overproduction | `WakOverproduction`, `ProductionQuantityEvent` | `approvalStatusEnumId` stays as the request's lifecycle, moved by the engine's answer, because the reports filter by it. The approved quantity is added to `ProductionRunLine.overApprovedQuantity` once the approval is complete; every step decides the quantity asked (`QUANTITY_CHANGED` refuses another). `overApprovedByUserId`, `overApprovedDate` and the event's approver columns go. |
| Downtime | `WakDowntime`, `ProductionDowntime` | Asked when a stop over its threshold ends, with the reporter as requester. An approval no longer counts as a change of the stop's `revision`. A correction voids the old row's approval, and the new row asks its own. |
| Schedule override | `WakScheduleChange`, `ProductionScheduleChange` | The move is applied once the approval is complete. A supervisor's own direct override is approved in one action only with `allowSelfApproval` Y. The change keeps `createdByUserId` and `createdDate`; its requested and decided columns go. |
| Substitution | `WakSubstitution`, `ProductionChange` | One step. The change keeps `requestedByUserId`, `requestedDate` and `refusalReason`, since a change applied without approval still names its maker. |
| Amendment | `WakAmendment`, `ProductionChange` | Two default steps from the hook (`defaultSteps`): `METHOD_APPROVE`, then `PRODUCTION_SUPERVISE`. A user holding both gives both in one call. The review columns go. |
| Staged release | `WakStagedRelease`, the run at `productionRevision` | `requestStaged` asks with the planner as requester. `approveStaged` decides it, or, when none waits, is one action naming who asked (`requestedByUserId`, the caller by default), who must be an active planner of the run's organization (`REQUESTER_INVALID`). The release reads `holds`. `productionStaged*` go. |
| Start override | `WakStartOverride`, the operation | R40: one action by the supervisor, who names who asked (`requestedByUserId` on `override#ProductionOperationStart`): an active assignee of the operation or the run, whose party is the approval's subject. The supervisor's own override, or one by a supervisor assigned to the operation, is refused unless `allowSelfApproval` is Y, and so is a start by the supervisor who decided it. No request waits: an organization's rule that would leave it waiting refuses it (`APPROVAL_REQUIRED`). The reason and checks stay on the operation, and the start reads them only while the approval holds. |
| Cost review | `WakCostReview`, the run at `productionRevision` | Asked by `review#ProductionCosts` and decided by a `PRODUCTION_COST_POST` holder. Where `closeApproval` is Y, the close needs it (`REVIEW_REQUIRED`) and `post#CostClose` approves it first; a decision that leaves the review waiting (a second step, a quorum) is kept and the post answers `REVIEW_WAITING`, posting nothing. A return is the engine's return. |
| Milestone gate | `WakMilestone`, the milestone `WorkEffort` | `WorkEffortApproval` is gone. `MilestoneApprovalFact [approvalId]` keeps the approver asked and the estimate file. `WstApproverParty` stays a setting the hook reads as the default candidate. A manager's entry of the approver's answer is a decision recorded for that party (`recordFor`), never by the requester or a contributor unless self-approval is allowed. The milestone is reached only while its approval holds. |
| Maintenance procedure | `WakProcedure`, the template root | The authors are `ApprovalContributor` rows, so every author since the last approval is refused, not only the last. `procedureSelfApproval` is the hook's self-approval answer. `WorkEffortProcessPolicy` loses its approver and author columns. |
| Method release | `WakRoutingRelease` on the routing, `WakBomRelease` on `ProductBom` | `MethodReleaseDecision` names its `approvalId`, and its approver columns go. Every draft edit of a routing or BOM records its author as an `ApprovalContributor`, and the hook counts them from the last release. A requested release refuses its requester. A release with no request is asked by the method itself and decided at once, so an author since the last release is refused unless a rule of the kind allows self-approval. |
| Allocation | `WakAllocation`, `WorkEffortAllocation` | An approver's own request, or one an approver changed or staffed (a contributor), no longer allocates at once unless a rule of the organization allows self-approval. The request and review columns go. |

### Operation keys (M6)

| Entity | Field and type | Unique index | How a retry is made safe | Can race |
|---|---|---|---|---|
| Production writes (`ProductionChange`, `ProductionScheduleChange`, `ProductionQuantityEvent`, `ProductionLoss`, `MachineRuntimeEvent`, the run and its lines) | none on the entity | | `posting.begin`, the `PostingOperation` receipt: `work/ProductionShopFloor.js:712`, and about thirty mentions across `ProductionSchedule.js`, `ProductionQuantities.js`, `ProductionChanges.js`, `ProductionOrders.js`, `ProductionMaterials.js`, `MaintenanceMaterials.js`, `SupportedAssembly.js`. Not checked: that every write of each entity goes through it. | No, where it is used |
| `ProductionCostEvent` | no key; `sourceEntityName`, `sourceId`, `costComponentEnumId`, `sourceRevision` | Yes (`PRODCOSTEVT_SOURCE`) | The index: one event per source, component and revision | No |
| `ProductionCostAllocation` | `operationKey` `text-medium` | No | The cost close's posting operation (`ledger/ProductionCostClose.js`, not read line by line) | Not checked |
| `MaintenanceWorkOrder` | `operationKey`, `operationHash` `text-medium` | No (`MNT_WO_OPKEY`) | A find by key, then a create (`work/MaintenanceWork.js:631-636`, `:764-769`); no lock (the file has no `forUpdate`) | **Yes** |
| `MaintenanceSchedule` | the same | No (`MNT_SCH_OPKEY`) | `work/MaintenancePlans.js:1172-1176`, `:1215` | **Yes**, unless one of the file's two locks covers the create (not traced) |
| `WorkEffortProcessPolicy` | `operationKey` `text-medium` | No (`WE_PROC_POL_OPKEY`) | `work/WorkProcesses.js:247-248`, `:268-271`, `:306` | **Yes** |
| `WorkEffortCheck`, `WorkEffortExecutionAmendment` | `operationKey`, `operationHash` `text-medium` | No | `work/ProcessChecks.js:212-217`, `:246`, `:595` | **Yes**, unless the step's lock covers it (one `forUpdate` in the file; not traced) |
| `MaintenanceOccurrence` | `obligationKey` `text-short`; also `operationKey` | Yes on `[maintenanceScheduleId, obligationKey]` | The index: a planner's and the job's generation make one row (`Estimate...Entities.xml:295-298`) | No |
| `EventReservation` | `requestKey` `text-short`, `requestHash` | Yes on `[eventRegistrationOfferId, requestKey]` | `work/EventRegistrationPlaces.js:305-311` and the index | No |
| `EventRegistrationAction` | `operationKey` `text-short` | Yes on `[registrationId, operationKey]` | The index | No |
| `EventAttendance` | `operationKey` `text-short` | Its key is `registrationId` | Written once at the first check-in (`work/EventCheckIn.js:344-368`) | No |

T4 already added five unique indexes. Keep those guards during the F7 conversion and retain distinct
business keys such as `obligationKey` after receipts expire.

Built (December 16, 4E): `EventRegistrationAction` and `EventAttendance` keys are `text-medium` and stay as they are: the
check-in's guard is the registration's row lock with `ALREADY_CHECKED_IN` (an attendance is keyed by its registration), and
the action's key is a guard of the public ticket page and the door tablet, callers with no user, kept by its unique index
`[registrationId, operationKey]`; a receipt needs a user.

### Queues, small mechanisms and reuse (M7, M8, M9)

- **Deliveries.** Registration notices go through `MessageDelivery` (`work/EventRegistrationNotices.js:5`, `:84`,
  `:106`), as the first batch found. Not checked: whether event invitations (`WorkEffortParty.invitationSentDate`)
  and reminders (`WorkEffortReminder.sentDate`) do. `EventReservation.placementTries` and `failureMessage` are the
  queue field set under other names (`attemptCount`, `lastError`).
- **Shares.** `CalendarShare` has the proposed field set and a sequenced id already (`CalendarEntities.xml:74-83`).
- **Projections.** `CalendarProjection` and `ContactProjection` have the same fields and the same key name
  (`CalendarEntities.xml:154-159`; `entity/party/ContactAndTimeEntities.xml:26-28`): one `DavProjection` with a kind,
  or two key names.
- **Tokens.** `EventRegistration.credentialDigest` and `EventReservation.returnKeyDigest` take the `*Hash` name (Q9).
  `WorkEffortContent.contentChecksum` does too, as `contentHash` (12, #53).
- **An organization's view of an enumeration.** Neither of this domain's two candidates is one. `ProductionReason`
  is an organization's own code list (the code is its key, not an enumeration value). `MaintenanceLookupApplicability`
  limits a failure mode to an asset class or a model, not to an organization (`Estimate...Entities.xml:358-366`); one
  service file names it.
- **Tags.** `WorkEffortCategory` is two things by `categoryTypeEnumId`: a task label (`WcatLabel`, with a color) and
  a holiday calendar (`WcatHoliday`, named by `MaintenanceScheduleTerm.holidayCategoryId`). The labels are the tag
  candidate (15 service and screen files); the holiday use stays.
- **Working hours.** Three models. A work center's and a plant's hours are a `mantle.work.calendar.Calendar`
  (`WorkCenter.calendarId`, `ProductionPolicy.calendarId`; `work/ProductionCalendar.js:66-69`, `:84`); a maintenance
  plan's business days are the organization's holidays and a holiday category; people have `WorkingSchedule`, which
  no file under `service/mantle/work/` names. Not a merge for this release; the People read has the other side.
- **Schedules and occurrences.** `MaintenanceSchedule`, its terms and `MaintenanceOccurrence` are a schedule, its
  dated terms and one row per obligation with a unique key. Not compared field by field with `InvoiceSchedule` and
  `StoreRenewalOccurrence`: the meter trigger has no counterpart there, so no merge is proposed.

## 4. Parallel legacy and new models

| Area | Legacy side | New side | Does the new read the legacy | Proposed state |
|---|---|---|---|---|
| Production runs | A run made by `ManufacturingServices.create#ProductionRun` with `WorkEffortProduct` consume and produce rows, no BOM and no lines; Marble's `SimpleScreens/Manufacturing/Run/` screens | `create#ProductionOrder`, `ProductionRunLine` and the production entities; BOSS Manufacturing | Yes: the lifecycle refuses a legacy run by rule (`work/ProductionOrders.js:592-677`), and the new side writes `WorkEffortProduct` aggregates for planning (`work/Production.js:252-286`) | Both stay the record: a Java database's runs are legacy runs (the code cites MR-Upgrade D6). `WorkEffortProduct` is still the record for four uses: these aggregates, legacy runs, maintenance parts, ticket products (`work/EventRegistrations.js`). |
| Routings | `WorkEffortAssoc` `WeatRoutingComp` as a plain link of a routing to its tasks | The same rows as dated released standards | The release reads and ends every open row (`work/Routings.js:383-386`) | Moves to `RoutingOperationStandard` (R16, [2](#extensions-k5)); the ETL then makes one release per Java routing that has rows. No Java service wrote them. |
| Recurrence | `WorkEffort.recurStartCron`, `recurLimit`, `recurEndDate` | `WorkEffortRecurrence` | No; the description keeps the old fields "for jobs" (`EffortEntities.xml:974-975`) | Not checked what reads the three fields. |
| Estimates | `ProductionEstimate` and its two joins | Supply planning (`PlanningRun`) and `ProductStandardCost`, other domains' | No | Unused: [5](#5-unused-entities). |
| Notes | `WorkEffortNote` | Communication events on a work effort | The chatter shows both | Converted (Q3). |
| Billing of work | `WorkEffortInvoice` (8 service and screen files, 12 tests), `WorkEffortBilling` (milestone shares: `work/ProjectServices.xml:4125`, `mr-boss/service/ironstone/projects/BillingServices.xml:528`) | none: the port uses both | | Both still the record. |

`AssetMaintenance` beside `MaintenanceWorkOrder` is the product read's: the work order names one primary
`AssetMaintenance`, which "follows the root's status" (`Estimate...Entities.xml:57-58`), so both are written.

## 5. Unused entities

Searched: each name as a word in every component's `service`, `script`, `screen`, `template`, `src`, `data` and
`test` directories and in `runtime/components/base`. For R2's list; nothing here is decided.

| Entity | Result | What names it |
|---|---|---|
| `ProductWorkEffort` (product's, first pass) | Confirmed unused | Its definition only. |
| `ProductionEstimate` | Nothing writes or reads it | A data document, `MantleInventoryProdEstimate` (`data/15-seed-initial/InventoryAndWorkDocuments.xml:139-140`), and the view `ProductionEstimateSummary`. |
| `ProductionEstimateWorkEff`, `ProductionEstimateAsset` | Unused | Their definitions only. |
| `WorkEffortEmplPosition` | Unused | Its definition only. (`WorkEffortParty.emplPositionId` is a separate field.) |
| `TimesheetParty` | Unused | The reference check of `delete#Contact` (`party/ContactBookServices.xml:1218`). |
| `WorkEffortContactMech` | Nothing writes it | One read (`work/WorkEffortServices.xml:162`) and the `WorkEffort` master (`EffortEntities.xml:503-506`). |

Checked and in use: `Deliverable` and `WorkEffortDeliverableProd` (`mr-boss/service/ironstone/projects/
PlanningServices.xml:1682`, `:1740-1761`), `WorkEffortSkillStandard` (11 files), `WorkEffortAssetNeeded` (7),
`WorkEffortBilling`, `WorkEffortInvoice`, `Timesheet` (30), `Measurement`, `MeasurementType`,
`MaintenanceLookupApplicability` (one file), `InstructionAcknowledgment` (two).

## 6. Fields

### The organization (D1, Q7)

`WorkEffort` has `ownerPartyId` and no organization. How the organization is found today, by kind:

| Kind | Rule today | Evidence |
|---|---|---|
| Project and its items | The owner when it is an organization, else the party in the `Vendor` role now; time entry reverses the order (the Vendor parties, else the owner) | `work/ProjectServices.xml:664-667`, `:2659`; `work/TimeServices.xml:1274-1279` |
| Maintenance work order | The root's owner, else the organization of its facility | `work/MaintenanceAccess.js:152` |
| Production run, routing, operation template | `ownerPartyId`; a legacy run may have none | `work/ProductionOrders.js:638`; `work/Routings.js:176` |
| A task or event of no project | The owner is a person; whether it "belongs" to an organization is decided by the owner's party type | `work/WorkAccess.js:80-85` |
| An event with registration | `RegistrationEvent.organizationPartyId`, added because the event's owner is a person | `Measurement...Entities.xml:121-125` |

Proposed rule: `WorkEffort.organizationPartyId`, set when the root is made by the first row of the table that
applies, copied to every work effort under the root, never changed, and empty for a person's own task or event (a
personal calendar entry belongs to no organization: the same exception the party read asked for
`CommunicationEvent`). `ownerPartyId` keeps its meaning. The ETL fills it by the same rows. This also retires
`RegistrationEvent`'s only fact, though the extension can stay as the marker.

Headers of this domain without the field, and where it comes from: `TimeEntry` (`vendorPartyId`, the employer:
`Estimate...Entities.xml:438-439`); `Timesheet` (none: the person's employer); `MaintenanceWorkOrder`,
`WorkEffortAllocation`, `WorkEffortApproval`, `WorkEffortCheck`, `WorkEffortWaiver`, `WorkEffortExecutionAmendment`,
`ProductionRunLine`, `ProductionQuantityEvent`, `ProductionQualityGate` (the root or run's); `MaintenanceOccurrence`
(its schedule's); `EventRegistration`, `EventReservation`, `EventTicketType` (the offer's); `Measurement` (none);
`Calendar` (`ownerPartyId`, a person or an organization). Under D1 the lines and events of a run and the registration
rows should carry it. `EventAttendance` already does. Billing a time entry between two internal organizations
uses one shared invoice with separate records for vendor and client (R1). Reconcile the billed quantity once.

### Lists of ids in text (D2)

| Field | Read by | Replacement |
|---|---|---|
| `WorkEffort.methodPredecessorIds` (`text-long`) | Split on commas and walked for cycles (`work/Routings.js:237-239`, `:342-349`) | Rows: `WorkEffortAssoc` `WeatDependsOn` between two operations already says this, with `lagDays`; else a join keyed `[workEffortId, predecessorWorkEffortId]`. |
| `WorkEffortAssoc.predecessorWorkEffortIds` (`text-long`) | The released copy (`work/Routings.js:433`), read with the standards (`:93`) | A join under `RoutingOperationStandard`. |
| `WorkEffortSetting.settingValue` | One scalar per setting type, and `WstApproverParty` | The record ids and the comma lists are fields of `ProjectProfile`. The approver of a milestone's gate goes to the approval model (M5). |
| `WorkEffort.productionStartOverrideChecks` (`text-short`) | A list of two codes | Stays; codes the code owns. |
| `WorkEffortRecurrence.exdates`, `rdates` | iCalendar values kept as they came | Stay. |

### JSON holding record ids (D3)

| Field | Holds | Proposal |
|---|---|---|
| `WorkEffort.productionMethodRefs` (`text-long`, no `Json` suffix: `...Extensions.xml:86-88`) | `{bomIds, routingIds}` of a run; read to find later releases (`work/Production.js:290-292`) | Rows of the run (`ProductionRunMethod [workEffortId, ...]`) or at least `methodRefsJson`, `text-very-long`, on `ProductionRun`. |
| `MethodReleaseDecision.auditRefsJson` | Audit log references by entity, key and field name | Stays: a frozen reference set. It names `WorkEffort` field names, so it moves with K5. |
| `ProductionChange.planJson` | Lines kept, changed, added, removed | Stays as the plan applied; documented shape with a version. |
| `ProductionScheduleChange.conflictsJson` | `[{code, message}]` | Stays. |

### Derived values on an edited row (D4)

| Field | Writer | Proposal |
|---|---|---|
| `WorkEffort.healthEnumId` (and `percentComplete` for a project) | Follows the latest `WorkEffortUpdate` (`EffortEntities.xml:185-186`, `:1089-1090`) | Small; stays, or read from the update. |
| `WorkEffortParty.invitationSentDate`, `invitationDigest` | The invitation sender (`EffortEntities.xml:801-804`) | A sending state on an audited assignment row; goes to the delivery if invitations move to `MessageDelivery`. |
| `CalendarSubscription.lastFetchDate`, `lastFetchStatus`, `lastFetchError` | The fetch job, every `refreshMinutes` (`CalendarEntities.xml:107-116`) | The row is itself a companion of `Calendar`, but holds the feed's `url` beside them; low priority. |
| `ProductionRun` cost close and review fields | Accounting (`ledger/ProductionCostClose.js`) and the review | Records of what happened, not recomputed: stay, in the extension. |

Not checked: who keeps `WorkEffort.actualWorkTime`, `remainingWorkTime` and `actualCost` in step with time entries.

### Lifecycle or classification

| Field | Is | Proposal |
|---|---|---|
| `WorkCenterRate.state` (`text-short`; `approved`) | Lifecycle | `statusId`, or drop it with the approval moved to the one model. |
| `WorkEffortCheck.checkStatusEnumId` (accepted, unresolved, superseded, invalidated) | Lifecycle | `statusId`. |
| `ProductionQuantityEvent.approvalStatusEnumId` | Lifecycle of an approval | Goes with M5. |
| `ProductionCostEvent.valuationStatusEnumId`, `ledgerStatusEnumId`; `MachineRuntimeEvent.valuationStatusEnumId` | Two lifecycles on one row | `valuationStatusId`, `ledgerStatusId`. |
| `EventRegistration.refundStatusEnumId` | Lifecycle | `refundStatusId`. |
| `EventAttendance.statusIdAtCheckIn` | A copy of a status | Fine; `checkInStatusId` reads better. |
| `CalendarSubscription.lastFetchStatus` (`ok`, `error`) | A code the code owns | `lastFetchResultCode`. |
| `WorkEffortGitRef.refType` (`branch`, `tag`), `MethodReleaseItem.action` (`start`, `end`) | Codes the code owns | `refTypeCode`, `actionCode`. |
| `MaintenanceWorkOrder.holdFromStatusId` | A status reference | Fine. |

## 7. The migration map

The 53 fields added to `WorkEffort` have no Java source.
If a source extension supplies repository links, map work effort, repository and start to one id per period.
Preserve gaps, end dates and historical references. Verify link, unlink and relink on the same day.

**Retained evidence (M1).** Use one protection decision for row edits, path writes, replacement, removal and
restore. `work/ProcessChecks.js:1179–1204` lists check evidence and completed checklists for file access,
while its entity guard also protects intervention reports and stored customer acknowledgments. Cover both
sets. Link the exact protected versions through the action's retention period. Allow text-only attestations.

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `WorkEffortParty [workEffortId, partyId, roleTypeId, fromDate]` | `WorkEffortParty [workEffortPartyId]` | Map every source period to a stable id and preserve time-entry and audit references. |
| `WorkEffortAssoc [workEffortId, toWorkEffortId, workEffortAssocTypeEnumId, fromDate]` | `WorkEffortAssoc [workEffortAssocId]` | Map routing components to `RoutingOperationStandard`, recurrence instances to `WorkEffortRecurrenceInstance` and each remaining link to a period id (R16). Preserve predecessor and release references. |
| `WorkEffortProduct` (work, product, start) | `workEffortProductId` | Map every interval and preserve type when present. Reconcile inputs and outputs separately. |
| `WorkEffortAssetAssign` (work, asset, start) | `workEffortAssetAssignId` | Preserve prior reservations and flag overlapping exclusive bookings across runs. |
| `WorkEffortContactMech` (four parts) | `workEffortContactMechId` | Preserve purpose and each period. |
| `WorkEffortNote [workEffortId, noteDate]` | `CommunicationEvent` on the work effort | `noteText` to the body, `noteDate`, `userId`, `internalNote` to the audience (R6). |
| `WorkEffort [workEffortId]` | the same, with `organizationPartyId` | Filled by the rule in [6](#6-fields). |
| `ProductionEstimate*`, `WorkEffortEmplPosition`, `TimesheetParty` | Retire under R2 | Report excluded rows. |

## 8. Size of the work

Re-estimate sprint reports, routing predecessors, recurrence, protected versions and staged approvals.
The original file counts below measure references and include paths already fixed where noted.

Files that name each, by a word match (service is Mantle's and BOSS's services and scripts; screen is BOSS, Marble
and PASS):

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| `WorkEffortParty` to a sequenced id | 1, and 11 view members | 83 | 17 | 10 | 94 |
| `WorkEffortAssoc` to a sequenced id (and the two entities split from it) | 1 to 3, 4 view members | 33 | 5 | 3 | 26 |
| Evidence protection | Retained work files | Include entity and path writers | Drive and restore | Protected ids | Report and acknowledgment |
| `WorkEffortProduct` period id | 1, 9 view members | 19 | 3 | 4 | 13 |
| `WorkEffortAssetAssign` period id | 1, 4 view members | 22 | 4 | 0 | 8 |
| `WorkEffortGitRepository` period id | 1 | 10 | 6 | 0 | 6 |
| Seven dated settings rows | 7 | 33 | 3 | 5 | 32 |
| `ProductionRun` and `ProductionOperation` | 2 new, 35 fields moved | 22 | 3 | 2 | 23 |
| `WorkEffortMethod` | 1 new, 14 fields moved | 14 | 2 | 1 | 23 |
| Approvals to the one model | 4 entities and 10 sets of columns | 14 for the four entities; the columns not counted | 2 | 4 | 8 |
| `WorkEffortNote` | 1 | 3 | 3 | 1 | 0 |
| `EventRegistrationContent` | 1 | 5 | 0 | 0 | 0 |
| Key renames (K3) | 10 | not counted | | | |

Most of the `WorkEffortParty` files only find by fields and do not change; the writes by key listed in
[2](#dated-associations-q1) do.

## 9. Corrections to the first pass

- The 49 production fields did not all come through the extensions file: 35 are there and the 14 `method*` fields are
  in `WorkEffort`'s base definition (`EffortEntities.xml:193-212`). They are three extensions, not two: an
  operation's ten fields belong to neither the run nor the method.
- `ProductionReason` was listed as a dated association and under M9 as an organization's view of an enumeration. It
  is a dated settings row read as of an event's date, and its code is the organization's own.
- `WorkEffortProcessPolicy` was listed as a dated settings row; it is one row per process root, updated in place.
- `WorkEffortAssoc` does not merely "carry routing times": its `WeatRoutingComp` rows are the released versions of
  a routing, and `MethodReleaseItem` refers to them by an id and a date in two columns.
- M6 said the keys without a unique index either rely on a receipt or can race. Here both are true: production
  relies on `PostingOperation`; maintenance, process executions and plans can race.
- The unused list missed `ProductionEstimate` and its joins, `WorkEffortEmplPosition`, `TimesheetParty` and
  `WorkEffortContactMech`: each is named once outside its definition (a data document, the contact delete check, one
  read), so the count by name was not zero.
- `EventRegistrationPolicy` was counted among the 33 policies; it is an offer with a lifecycle, now `EventRegistrationOffer`.
- M5's list for this domain was four entities and three sets of columns; the read found fourteen forms.

Not reached, beside the items marked "not checked" above: `Measurement` and `MeasurementType` (legacy, in use, no
proposal touches them); `TimeEntry`'s 33 fields against the organization rule beyond its header; the Git link
entities beyond their keys; `ResourceUnavailability` and the three `WorkCenter*` dated rows (sequenced ids already);
the tests and demo data for repeated natural keys; and Moqui Java's services for each legacy entity other than
`TimeServices`.
