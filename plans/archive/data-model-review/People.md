# Data model review: people

The domain read of [Data-Model-Review](../Data-Model-Review.md) for `mantle.humanres` and the packages below it
(`.ability`, `.approval`, `.attendance`, `.checklist`, `.employment`, `.expense`, `.leave`, `.payroll`, `.position`,
`.rate`, `.recruitment`, `.schedule`): 113 entities, 35 legacy and 78 new. Read on 2026-12-12. Paths are relative to
`runtime/components/addon/mr-mantle/` unless they start with a component's name (`mr-boss/`, `mr-marble/`); `hr/` is
`service/mantle/humanres/` and `ent/` is `entity/humanres/` (`hr/Approvals.js:1302`,
`ent/EmploymentEntities.xml:241`). The one approval model of decisions Q4 and R4 is designed in
[3.5](#35-approvals-and-decisions-m5-q4-r4-the-one-model).

## 1. Summary

- Confirmed: sequenced ids for `EmploymentSalary`, `PayGradeSalary`, `EmploymentPayHistory`; five content entities
  into `RecordContent`; the id lists and JSON of D2 and D3; the user-id lists as contributor rows.
- Preserve each dated assignment and benefit. Labor costing reads the position at the time entry's start.
  Keep the legacy payroll calculation under R13.
- Changed: employment, leave and most of payroll are not parallel models: the new entities stand on `Employment`,
  `EmploymentSalary`, `RateAmount`, `PayGrade` and `EmplPosition`. Parallel are the legacy pay calculation (no screen,
  one job, the product's only tax tables) and its results, which the new history import also writes.
- Dropped: row filters as the reason for People's scope columns (the scope is service code); `KioskAttempt` as a
  bucket counter; the import batches as `EtlRun` rows; `PerformanceNote` as a communication event.
- The main change is generalizing 13 approval kinds in 27 service files. Preserve the T1 and T6 fixes
  while moving to F7. Recheck current requirements before acting on pending work (§3.5).

## 2. Keys

### 2.1 Dated associations (Q1)

Preserve past and scheduled periods, even where all the current writers operate on the latest row.

| Entity | Key now | Business match | Target or treatment | Evidence |
|---|---|---|---|---|
| `EmplPositionParty` (legacy) | `[emplPositionId, partyId, roleTypeId, fromDate]` | `[emplPositionId, partyId, roleTypeId]` | `emplPositionPartyId` | Read as of a past time: the labor cost of production time takes the class of the position held at the entry's start (`service/mantle/work/ProductionShopFloor.js:1143-1151`); the costing rate of a person at a date (`hr/CostingRates.js:39-47`); the employee list as of a date (`hr/Employees.js:126-137`); vacancy "computed from them at a date" (`hr/PositionServices.xml:19`). It is the projection of `EmploymentAssignment` (`ent/EmploymentEntities.xml:246-249`), which is itself rows per period: a person who leaves a seat and returns has two assignments and needs two holder rows. Written at `hr/Positions.js:595` (create), `:611-624` (end by key). |
| `EmploymentBenefit` (legacy) | `[partyRelationshipId, benefitTypeId, fromDate]` | `[partyRelationshipId, benefitTypeId]` | `employmentBenefitId` | Not a bare association: each period has its own `cost` and `actualEmployerPaidPercent`. The service allows a second period of one benefit when it does not overlap (`hr/PayrollAssignments.js:962-963`), ends a period named by its `fromDate` (`:941-953`, parameter `benefitFromDate`) and lists every period (`:1216`). No pay calculation reads it (no match in `hr/PayrollRuns.js`). |
| `EmplPositionClassSkill` (legacy; `fromDate` added to the key by the port) | `[emplPositionClassId, skillTypeEnumId, fromDate]` | `[emplPositionClassId, skillTypeEnumId]` (the Java key) | `emplPositionClassSkillId` | Why the key changed: the port gave a requirement terms (`minimumLevel`, `qualificationTypeEnumId`, `requiredFlag`) and the user decided on Nov 12, 2026 that "each period is its own row, keyed by its start" (`ent/PositionAndRateEntities.xml:113-120`). A change ends the period and starts the next (`hr/Positions.js:968-1027`); readers take the row in effect at their date (`hr/Development.js:528-535`). A settings row, so a sequenced id; the Java rows (no dates) map one to one with `fromDate` empty. |
| `EmplPositionClassParty` (legacy) | `[emplPositionClassId, partyId, fromDate]` | `[emplPositionClassId, partyId]` | `emplPositionClassPartyId` | Read at `hr/PositionServices.xml:38` and, with a date filter on a time entry's start, at `service/mantle/work/TimeServices.xml:182-184`: a read as of a past time. No create in any service, screen or data file ([5](#5-unused-entities)). |
| `EmplPositionResponsibility`, `EmplClassResponsibility` (legacy) | `[owner, responsibilityEnumId, fromDate]` | | | Named nowhere ([5](#5-unused-entities)). |
| `PayrollAdjCalcParameter` | service, parameter and start | service and parameter | Retain per R13 | Preserve all periods with a sequenced `payrollAdjCalcParameterId`. |
| `PayrollGarnishMinWage` (legacy) | `[stateOrCountryGeoId, timePeriodTypeId, fromDate]` | | A settings row, not an association: `payrollGarnishMinWageId` under R13 ([4](#4-parallel-legacy-and-new-models-m10)) | A minimum wage by place and pay frequency from a date, read by the legacy calculation alone (`hr/PayrollServices.xml:901-906`); seeded in `data/20-install/PayrollTaxes.xml`. A wage changes each year, so two periods for one key are the normal case. |

Keep creating periods in `hr/Positions.js:595` and `hr/PayrollAssignments.js:979`. Pass the id for
correction or expiry. Map the legacy date parameter to exactly one period or report ambiguity.

### 2.2 Dated settings rows and events keyed by their time

| Entity | Key now | New key | What refers to the row by its date today |
|---|---|---|---|
| `EmploymentSalary` (legacy) | `[partyRelationshipId, fromDate]` | `employmentSalaryId` | `writeSalary` ends the row in effect by its full key and creates the next, answering `fromDate` and `endedFromDate` (`hr/PayrollAssignments.js:146-168`); a pay change is bound to the salary rows' stamps (`hr/Approvals.js:163-170`); a pay run loads every row of the employments and splits the period by their dates (`hr/PayrollRuns.js:531-534`), so pay for a past period reads past rows. `EmploymentChange` names no salary row ("has started the EmploymentSalary row from its date", `ent/EmploymentEntities.xml:308-310`): with the id it gains `employmentSalaryId`. View `EmploymentSalaryFromDetail` (`ent/EmploymentAndPositionViews.xml:66`). 5 service files, 19 test files. |
| `PayGradeSalary` (legacy) | `[payGradeId, fromDate]` | `payGradeSalaryId` | A band is ended by its key and the next created (`hr/PayrollSetup.js:229-230`); read by pay frequency and date (`hr/PayrollAssignments.js:270`). |
| `EmploymentPayHistory` (legacy) | `[partyRelationshipId, payDate]` | `employmentPayHistoryId` | `EmploymentPayDetail` points at it by `[partyRelationshipId, payDate]` and gains `employmentPayHistoryId`; the person's own historical payslip is read by the key (`mr-boss/screen/Shared/PeopleMyPayslip.xml:24`, `hr/PayrollResults.js:767`); the history import refuses a second record of a day with other amounts because the key allows one (`hr/PayrollExchange.js:402-413`); the legacy period services find by employment and period (`hr/PayrollServices.xml:432-433`). One pay record a day for an employment is a limit of the key, not a rule: a bonus or a correction paid on a regular pay day is a second record. |
| `EmploymentLeave` (legacy) | `[partyRelationshipId, fromDate]`, `fromDate` a `date` | `employmentLeaveId` for historical rows ([4](#4-parallel-legacy-and-new-models-m10)) | Nothing: read as a list of the employment's rows (`hr/Leave.js:1355`). |

### 2.3 A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `PayrollGroupPeriod` (new) | `[payrollGroupId, timePeriodId]` | Yes: a period is prepared once for a group. | Keep. |
| `PayrollLocalizationField` (new) | `[payrollLocalizationId, fieldName]` | Yes: a registry by a code-owned name. | Keep. |
| `JobOpeningPosition` (new) | `[jobOpeningId, emplPositionId]` | Yes: an undated join. | Keep. |
| `EmployeeAdvanceApplication` (new) | `[employeeAdvanceId, creditInvoiceId]` | Yes: one credit applies one advance once (`ent/Approval...Entities.xml:394-407`). | Keep. |
| `PartySkill` (legacy) | `[partyId, skillTypeEnumId]` | Yes: the current level; each evaluation is a `PartySkillEvaluation`. | Keep. |
| `WorkTypeGlOverride`, `WorkTypeRiskClass`, `EmplPositionClassWorkType`, `EmplPositionClassDimension` (legacy) | two or three ids | Legacy configuration joins. | Keep those that stay ([5](#5-unused-entities)). |
| `PeopleApprovalPolicy` (new) | sequenced, with `organizationPartyId`, `approvalKindEnumId`, `departmentPartyId`, `employeePartyId` as fields | A match table in the right form already. | Goes to `ApprovalPolicy` (3.5). |

### 2.4 Key names shared with an unrelated entity (K3)

| Entity | Key now | Finding |
|---|---|---|
| `KioskDeviceNotice` | `deviceCredentialId` | Not a collision: it is an extension of the framework's `moqui.security.DeviceCredential [deviceCredentialId]` (the kiosk is a registered shared device, `hr/KioskIdentity.js:558-560`), holding when a burst of refusals was last told. It takes its parent's key name (the framework renamed it in K3 batch 4A) and has the `one-nofk` relationship to `DeviceCredential`. It is also the companion entity D4 asks for. |
| `EmploymentApplicationContent` | `applicationContentId` | Goes with the merge into `RecordContent`. |
| `AttendanceImportRow`, `PayrollExchangeRow` | second part `rowSeqId` | The generic second part the first pass names: `attendanceImportRowSeqId`, `payrollExchangeRowSeqId`, or stay as children of one header each. Low value; the script's list. |
| `ChecklistStep.operationId` | a `UserLifecycleOperation` id | A foreign key named as an operation key: `userLifecycleOperationId` (the relationship already says so, `ent/Approval...Entities.xml:220`). The same on `EmploymentChange.accessOperationId`: fine, it has a prefix. |

Built (December 16, K3 batch 4D): `KioskDeviceNotice [deviceCredentialId]` with its `one-nofk` relationship to
`DeviceCredential`; `AttendancePunch.deviceId` and `KioskAttempt.deviceId` to `deviceCredentialId`;
`PayrollExchangeBatch.transferId` to `transferBatchId` (it names `moqui.server.TransferBatch`); `ChecklistStep.operationId`
to `userLifecycleOperationId`; `PersonTrainingResult` and `PerformanceReviewStep.invitationId` to `formInvitationId` (Party's
`FormInvitation` rename). The services' parameters and answers keep `deviceId`, `transferId`, `operationId` and
`invitationId`. Left: the `rowSeqId` second parts (not decided: "low value"), and `EmploymentApplicationContent`, gone with the `RecordContent` merge (an
application's files are its `RecordContent` rows). A database made before this change is cleaned and loaded again (R28).

### 2.5 Extensions (K5)

All of these are the pattern used as intended. The type value that implies each:

| Extension | Parent and key | Implied by | Evidence |
|---|---|---|---|
| `TrainingSession` | `WorkEffort [workEffortId]` | type `WetEvent`, purpose `WepTraining` | `hr/Training.js:736-737` |
| `PersonGoal` | `WorkEffort` | type `WetGoal`, purpose `WepGoal` | `hr/Reviews.js:1905-1906`, `ent/AbilityEntities.xml:587-590` |
| `ApplicationInterview` | `WorkEffort` | type `WetEvent`, visibility `WevRestricted`; no purpose of its own was seen. An interview is told from another restricted event only by the extension row: give it a purpose value. | `hr/Recruiting.js:1045-1046` |
| `ChecklistTemplate` | `WorkEffort` | a template root: `isTemplate` Y, type `WetTask`, purpose `WepPrOrgMgmt`, process policy `WppPeopleChecklist` | `hr/Checklists.js:238-239`, `ent/Approval...Entities.xml:168-173` |
| `EmploymentChecklist` | `WorkEffort` | the execution root made from a template: type `WetTask`, purpose `WepPrOrgMgmt` | `hr/Checklists.js:477-478` |
| `ChecklistStep` | `WorkEffort` | a step of either root (purpose `WepTask`); the same extension serves a template's step and a task made from it | `hr/Checklists.js:286` |
| `ExpenseClaim` | `Invoice [invoiceId]` | Nothing on the invoice: a claim is an `InvoiceSales` from the employee to the employer, told from another such invoice only by the extension row and its `ItemExpense` lines. State that in the rule, or add an invoice type; whether accounting's `financeDirection` tells it was not checked. | `hr/Expense.js:296` |
| `ExpenseClaimItem` | `InvoiceItem [invoiceId, invoiceItemSeqId]` | a line of a claim's invoice | `hr/Expense.js:471-479` |
| `Employment` (legacy) | `PartyRelationship [partyRelationshipId]` | `relationshipTypeEnumId` `PrtEmployee` | `hr/Approvals.js:772` |
| `Employee` (legacy) | `Party [partyId]` | role `Employee`; nothing writes it ([5](#5-unused-entities)) | |
| `KioskDeviceNotice` | `DeviceCredential [deviceId]` | a device of the kiosk route group | 2.4 |

No field of a general entity was found that People added and that belongs in an extension: `Employment` gained one
field (`clockingEnabled`), `EmplPosition` one (`departmentPartyId`), `PayGrade` and `RateAmount` one each
(`organizationPartyId`), `EmploymentApplication` eight (`ent/EmploymentAndPayrollExtensions.xml:17-34`), all general
to the entity. `EmploymentChange` holds a pay change's four salary fields and a separation's two termination fields
beside the transfer's terms (`ent/EmploymentEntities.xml:319-331`): one row per kind with disjoint columns. It is new
and could be split by kind into extensions; the four salary fields are the ones with their own read rule (a payroll
reader and the step's approver alone, `:310-311`), so `EmploymentChangePay [employmentChangeId]` is the one worth
making under #8. Preserve the narrower access policy.

Built (December 15): `EmploymentChangePay [employmentChangeId]` (`salaryAmount` keeps `ai-opt-out`), written with the change
in `Employment.js` `createChange`; the apply, `findEmploymentChanges` (a payroll reader of the employer and the step's
approver alone) and the pay assignments read it, and the `PakPayChange` revision names its stamp. It has no organization of its own: People scopes in service code (D1), so only People's
services read it, after the change's check.

## 3. Merges

### 3.1 Content (M1, Q2)

| Entity | Result | Facts of its own, and what refers to it |
|---|---|---|
| `EmploymentContent` (new) | Merges | Plain shape (`ent/EmploymentEntities.xml:214-239`). The employment is the content host so that an HR file is never on the person's `Party` record (`:216-219`). Registered as a record type ruled in code with its record (`service/mantle/party/RecordLinkTypes.js:55`, `entity/party/CommunicationEntities.xml:489`; `party/CommunicationServices.xml:2880-2881`); the files map (`party/CommunicationServices.xml:2336`), the create map (`mr-boss/service/ironstone/shared/RecordFilesServices.xml:69`). |
| `EmploymentApplicationContent` (new) | Merges, with one field to place | `panelShared`: whether the interview panel sees the file (`hr/Recruiting.js:851`, `:913`, set at `:1529-1531`). Either a nullable `audienceEnumId` on `RecordContent` (the enumeration R6 gives `CommunicationEvent`: here "the panel" against "recruiters only"), or an extension `EmploymentApplicationContentShare [recordContentId]`. The first is proposed: a file's audience is the same question as a note's. |
| `PartyQualificationContent` (new) | Merges | Plain. `party/CommunicationServices.xml:2343`, `:2890-2891`. |
| `PerformanceReviewContent` (new) | Merges | Plain. `party/CommunicationServices.xml:2347`, `:2895-2896`; a review's files are seen by the person only once it is released (`:3328`). |
| `PayslipContent` (new) | Merges | Plain. `party/CommunicationServices.xml:2350`, `:2900-2901`. |
| `InvoiceContent` (accounting's, legacy) | The accounting read merges it | `ExpenseClaimItem.receiptContentId` is a foreign key to `InvoiceContent.invoiceContentId` (`ent/Approval...Entities.xml:336`, `:341-342`; written at `hr/Expense.js:471-479`, read at `:507`, `:572`). It becomes `receiptRecordContentId`, and the ETL has nothing to rewrite (the claim is new). The party read said nothing refers to a content row by id: this does. |
| `EmploymentLetter` (new) | Stays | Not a content row: an issued document with its own facts (`includesPay`, the offer or change it was issued for) that also holds `contentLocation`, `contentType`, `fileName`. The same three fields are on `Payslip`. A candidate for one `RecordContent` row each with the id on the letter and the slip; low value. |

Each of the five has its visibility decided by a People access service (`check#EmploymentAccess`,
`check#ApplicationAccess`, `check#QualificationAccess`, `check#ReviewAccess`, `check#PayslipAccess`), called "for
every caller, authorization disabled or not" (`party/CommunicationServices.xml:2200-2260`). That is the party read's
point 1 ("seen as the record the row names") with a harder edge: these are the model's most private files, so the
merged entity must fail closed for a record type whose rule cannot be found.

### 3.2 Notes (M2, Q3)

| Entity | Writers | Readers | Proposal |
|---|---|---|---|
| `PerformanceNote` (new) | `hr/Reviews.js:1572-1593` (create, update and delete by its author) | `hr/Reviews.js:970`: the rows of the review whose `authorPartyId` is the caller, and nothing else. "Never in the released review, an export, Chatter, a notification, the search index or a model's input" (the description at `ent/AbilityEntities.xml:545`). | **Stays**, an exception to Q3. A communication event on the review would put the note in the record's timeline, its followers' notices and the search document, each of which the design refuses; R6's `audienceEnumId` (internal, the customer, public) has no value for "the author alone", and adding one makes every reader of events responsible for a rule one query enforces today. Rename only: `performanceNoteId` is fine; `noteText` is `comments` under Q9. |
| `EmploymentApplication.comments`, `EmploymentAssignment.comments`, `ShiftAssignment.comments` | fields | | Fields, not notes. |

People writes no legacy `*Note` entity. Notes on an employment or an application go through the record chatter
(`mr-boss/screen/People/LogNote.xml`), which is already the communication event on a record.

### 3.3 References to any record (M3)

| Entity | Fields now | Points at | Proposal |
|---|---|---|---|
| `PeopleApproval` | `sourceEntityName` (`text-medium`), `sourceId`, `sourceRevision` (`text-short`) | Eleven entities, one per kind and two for `PakPayrollConfig` (`hr/Approvals.js:84-622`, `otherSources` at `:443`) | `recordEntityName`, `recordId`, `recordRevision` on `Approval` (3.5). `ExpenseClaim`'s id is an `invoiceId`. `PayrollComponentTerm`, `PayrollStructure`, `PayrollInput`, `PayrollRun`, `EmplPosition`, `EmploymentChange`, `LeaveRequest`, `AttendanceCorrection`, `ExpenseClaim`, `EmployeeAdvance`, `EmploymentOffer`, `PersonTraining` are not registered `RecordLinkType` rows today (only `Employment`, `EmploymentApplication`, `PartyQualification`, `PerformanceReview`, `Payslip` are, `service/mantle/party/RecordLinkTypes.js:29-33`): the rule "always a registered type" needs them registered, or stated as the party read did ("registered when the record services are used on it"). |
| `PayrollInputSource` | `sourceEntityName` (`text-medium`), `sourceId`, `sourcePart` (`text-short`), `sourceRevision` (`text-medium`), `sourceKey`, `activeSourceKey` (unique) | A time entry (hours or pieces), a leave request (a day), an expense claim, an attendance day | `recordEntityName`, `recordId`, `recordPart`, `recordRevision`. `sourcePart` is a code the code owns. `activeSourceKey` is the uniqueness device: the key while the input is live, empty once voided. |
| `ExpenseClaim.reservedReference` | `text-medium` | "A payroll run's id" (`ent/Approval...Entities.xml:285`) | A typed field: `reservedPayrollRunId`, since `reservedRouteEnumId` has two values and only payroll reserves by a record. |
| `PayrollExchangeRow.resultRef` | `text-medium` | not read here | Not checked. |
| `ExpenseClaimItem.sourceKey`, `AttendancePunch.sourceKey`, `LeaveLedgerEntry.sourceKey`, `EmploymentApplication.sourceKey` | `text-medium`, unique on the first three | An outside key (a mail message, a chat event, a clock's event) or a composed one (`"allocation:" + operationKey + ":" + partyRelationshipId`, `hr/Leave.js:995`) | Not record references: keep the name `sourceKey`, as the order read proposed for `SalesLeadIntake`. |
| Notices | `NotificationMessage.recordEntityName`, `recordId` | The approval's source (`hr/Approvals.js:1094`) | As is. |

### 3.4 Policies and settings (M4)

| Entity | Key now | Differs from the one form |
|---|---|---|
| `PeopleApprovalPolicy` | `peopleApprovalPolicyId` | Goes to `ApprovalPolicy` (3.5). `changedByUserId` for `createdByUserId`; the reason is the audit row's (`thruDate_changeReason`, `hr/Approvals.js:1632`), which is the practice D6 asks for. |
| `LeavePolicy` | `leavePolicyId`, `organizationPartyId`, `leaveTypeEnumId`, dates | In the form: `createdByUserId` and `changeReason` are why and by whom it started. Its terms are changed in place, audited with their own reason. |
| `LeaveAccrualRule` | `leaveAccrualRuleId`, dated steps of a policy | A dated child; fine. |
| `LeavePolicyAssignment` | `leavePolicyAssignmentId` | An employment under a policy for a period, with `openingAmount`: a dated row with a sequenced id already. `assignedByUserId` is `createdByUserId`. |
| `ReviewTemplate` | `reviewTemplateId`, dated | A definition a cycle names, with its author; no reason. |
| `WorkingSchedule` | `workingScheduleId`, dated | A definition an assignment names; a copy is a new row (`copiedFromScheduleId`); no author or reason, its changes audited. |
| `PayrollGroup`, `PayrollStructure`, `PayrollComponentTerm`, `PayrollStructureComponent` | sequenced, dated, with a status | Configuration with a publish step (a draft, an approval, published). Not policies; fine. |
| `PayrollAssignment`, `PayrollTaxProfile` | sequenced, dated per employment | In the form. `assignedByUserId` is `createdByUserId`. |
| `EmploymentSalary`, `PayGradeSalary` (legacy) | the owner and `fromDate` | The key (2.2). |
| People's settings (`hr/PeopleSettings.js`) | `PartySetting` rows | Not read. |

How the row in effect is found: one helper, `people.current(find, at)` (`hr/Approvals.js:740`, `:811`;
`hr/Employees.js:128-135`), is used across the domain: closer to the "one helper" the order read asks for than any
other domain's code.

### 3.5 Approvals and decisions (M5, Q4, R4): the one model

**Built (December 15).** The model and its engine are in mr-mantle (`entity/approval/ApprovalEntities.xml`,
`service/mantle/approval/Approvals.js`, the hook contract `ApprovalServices.xml` `define#Kind`), and People's thirteen
kinds are on it, then the purchase, sales, invoice, payment run, budget, credit hold, standard cost, order change and
return exception forms; where the build differs from the design below is under [What is built](#what-is-built). The next
part is the record of People's engine before it.

#### How People's approval worked before

Three entities (`ent/Approval...Entities.xml:24-166`) and one engine (`hr/Approvals.js`, 2,045 lines), called by the
domain services after their own checks.

| Part | What it does | Where |
|---|---|---|
| Kinds | Thirteen, a code map: the source entity and key, the notice topic, and hooks: `revision` (what the request is bound to), `describe` (the notice's text, which never names an amount on a lock screen), `selfPartyIds` (who else may not decide), `defaultRole` and `defaultCandidates` (the route with no rule), `decidePermissions`, `requiredPermissions` | `hr/Approvals.js:84-622` |
| Rules | A row is one step: employer, kind, optional department, optional employee, `sequenceNum`, a role, a person, an alternate, dates. The rows that route a request: those naming its employee, else the nearest department at or above its department, else the employer's rows, else the kind's default (the manager, the department head, or HR) | `:808-839` |
| Who may decide a step | The role's candidates: the lead of the nearest department with one, the person's managers at the employer, the named person, the HR officer named or the employer's HR editors. Kept only if not excluded, on the employer's staff now, with an enabled account holding the kind's permissions. With none, the step's alternate; with none, the employer's fallback rows (`ParHrFallback`); with none, the request waits | `:853-886`, `:896-944`, `:707-730` |
| Request | `request`: a retry by operation key and user answers the first; a request waiting at the same revision is refused; one waiting at an earlier revision is superseded; the row is made `PapPending` and the first step notified | `:1138-1178` |
| Decision | `record#Decision`: the approval row is locked; a second decision by the same user answers the first or is refused; a stale notice (`REVISION_CHANGED`) and a changed source (`SOURCE_CHANGED`) are refused; a refusal needs a reason; the decider must be an approver of the step waiting. One decision closes a step. A refusal closes the request; the last approval approves it | `:1302-1386` |
| Self-approval | Refused for the requester, the person the request is about, and the kind's `selfPartyIds`; the same three are left out when the route is resolved. A person decides one step of a request at most (`excludedByStep`). A rule may not name its own employee as approver | `:1348-1352`, `:902-909`, `:1559-1560` |
| Revision | Text, computed on read: the source's `lastUpdatedStamp` in milliseconds by default; for a change, its stamp and the employment's revision; for a pay change, its stamp and the latest salary stamp; for payroll configuration the latest stamp of the draft and its children; for a run a value over its population, amounts and source revisions | `:637-642`, `:116-120`, `:163-170`, `:453-463`, `:579-581`; `hr/PayrollRuns.js:1465-1497` |
| Supersede | Lazy and eager: `statusOf` treats a waiting request whose source's revision moved as superseded whatever the row says; `sourceChanged` and `request` write `PapSuperseded`; `keepWaiting` re-binds a waiting request to the new revision when the change left what was asked as it was | `:1009-1015`, `:1179-1223`, `:1191-1209` |
| Route over time | Not stored. Each read resolves the route "now" from the rules and the organization, with the decisions made so far; `reroute` notifies again after a rule, a reporting line or an employment changes | `:1017-1025`, `:1110-1132` |
| What waits for a user | Read from the user's notifications of the kinds' topics, each checked against its route now | `:1967-2008` |

The records that use it:

| Kind | Source | Asked and decided at | Its own exclusions |
|---|---|---|---|
| `PakPosition` | `EmplPosition` | `hr/Positions.js:666-678`, `:692` | |
| `PakEmploymentChange` | `EmploymentChange` (transfer, separation) | `hr/Employment.js:2142`, `:2192` | |
| `PakPayChange` | `EmploymentChange` (pay) | the same; default route the payroll approvers (`hr/Approvals.js:151-170`) | |
| `PakLeave` | `LeaveRequest`, and the cancellation of approved leave | `hr/Leave.js:2094`, `:2304` | |
| `PakAttendance` | `AttendanceCorrection` | `hr/Attendance.js:958`, `:1010` | |
| `PakExpenseClaim` | `ExpenseClaim` | `hr/Expense.js:585`, `:637` | `createdByUserId` and `changedByUserIds` (`hr/Approvals.js:266-282`) |
| `PakAdvance` | `EmployeeAdvance` | `hr/Expense.js:1297`, `:1338` | |
| `PakOffer` | `EmploymentOffer` | `hr/RecruitingServices.xml:629` | the offer's creator (`:343-347`) |
| `PakTraining` | `PersonTraining` | `hr/Training.js:893`, `:953` | |
| `PakReview` | `PerformanceReview` | `hr/Reviews.js:1312`, `:1335` | the review's reviewer, checked by the caller (`hr/Reviews.js:1334`) |
| `PakPayrollConfig` | `PayrollComponentTerm`, `PayrollStructure` | `hr/PayrollConfiguration.js:949`, `:1743`, `:1012` | `draftedByUserIds` (`hr/Approvals.js:464-479`) |
| `PakPayAdjustment` | `PayrollInput` (the first of a series) | `hr/PayInputs.js:1380`, `:1598` | `changedByUserIds` (`:536-548`) |
| `PakPayrollRun` | `PayrollRun` | `hr/PayrollRuns.js:1533`, `:1558` | `preparedByUserIds`, and every person whose pay the run holds (`:582-604`) |

Three things the engine does that the other domains' forms do not: a request row that exists before any decision
(Order's forms have decisions only, the order read's "an `SdrRequested` row is the request"); approvers found by the
organization's structure, not by a user or group; and a route that follows the organization as it changes. Three
things it lacks: a quorum, rules in parallel, and expiry. "Return for correction" is not a decision value: a claim
returned and a claim refused are both `PpdRefused`, told apart by the domain's status (`hr/Expense.js:654-662`), and
a run's return is the same (`hr/PayrollRuns.js:1547`).

Approvals of this domain that do not go through the engine: a qualification's verification (a status, a verifier and
a reason on `PartyQualification`; the person may not verify their own, `hr/Development.js:469`), the grant of one's
own leave balance (`hr/Leave.js:723`), a change of one's own pay (`hr/PayrollAssignments.js:123`), one's own time in
an import (`hr/Attendance.js:1353`), one's own training attendance and result (`hr/Training.js:1033`, `:1076`). Each
is the same rule, "not on your own record", written per service. The payroll exchange's reconcile and execute steps
(`reconciledByUserId`, `executedByUserId`) were not read for a two-person rule.

#### The model

Seven entities in `mantle.approval` use the subject convention from `mantle.record`. The inbox is derived.

```xml
<!-- A kind of approval: the registry row a domain adds for each thing it asks approval of. Keyed by its Enumeration
     (K5), cached. Replaces the kinds map of hr/Approvals.js, PurchaseApprovalSource and SalesApprovalPurpose. -->
<entity entity-name="ApprovalKind" package="mantle.approval" use="configuration" cache="true">
    <field name="approvalKindEnumId" type="id" is-pk="true"/><!-- Enumeration of type ApprovalKind -->
    <field name="recordEntityName" type="text-medium"/><!-- the subject's entity; a kind with two has two rows' worth:
        see "one kind, one entity" below -->
    <field name="hookServiceName" type="text-medium"/><!-- implements mantle.approval.ApprovalServices.define#Kind:
        revision, describe, excluded parties, match facts, default candidates, and what a completed approval does -->
    <field name="topic" type="text-medium"/><!-- the notice topic of a step waiting -->
    <field name="decidePermissionId" type="id"/><!-- a decider holds it (PEOPLE_REQUEST_APPROVE, PURCHASE_APPROVE) -->
    <field name="readPermissionId" type="id"/><!-- and this one, when set (PAYROLL_VIEW) -->
    <field name="defaultRoleEnumId" type="id"/><!-- the one step when no rule is in effect; empty: a missing rule
        refuses the request -->
    <field name="selfApprovalAllowed" type="text-indicator"/><!-- the kind's default where a rule says nothing -->
    <field name="separateApprover" type="text-indicator"/><!-- the same, for one user across steps -->
    <relationship type="one" title="ApprovalKind" related="moqui.basic.Enumeration">
        <key-map field-name="approvalKindEnumId" related="enumId"/></relationship>
</entity>

<!-- One rule of an organization's kind of approval, dated: a required approval by quorum approvers. The rows that
     match a subject and have the most specific scope are its route; rows of one sequenceNum are decided in any
     order (parallel rules), and a later sequenceNum waits for every earlier one (steps). -->
<entity entity-name="ApprovalPolicy" package="mantle.approval" cache="never">
    <field name="approvalPolicyId" type="id" is-pk="true"/>
    <field name="organizationPartyId" type="id" enable-audit-log="true"/>
    <field name="approvalKindEnumId" type="id" enable-audit-log="true"/>
    <!-- scope: which subjects the row is for; each empty for "any" -->
    <field name="departmentPartyId" type="id" enable-audit-log="true"/><!-- this unit and those under it -->
    <field name="subjectPartyId" type="id" enable-audit-log="true"/><!-- one person's override (People's employee) -->
    <field name="fromAmount" type="currency-amount" enable-audit-log="true"/><!-- included; empty is zero -->
    <field name="thruAmount" type="currency-amount" enable-audit-log="true"/><!-- not included; empty: no limit -->
    <field name="currencyUomId" type="id" enable-audit-log="true"/>
    <!-- the step -->
    <field name="sequenceNum" type="number-integer" enable-audit-log="true"/><!-- from 1; rows sharing it are parallel -->
    <field name="approverRoleEnumId" type="id" enable-audit-log="true"/><!-- ApprovalApproverRole: AprUser, AprGroup,
        AprParty, AprManager (of the subject party), AprDepartmentHead, AprPermission (any holder of the kind's, or of
        approverPermissionId, on the organization's staff), AprFallback (not a step: who decides one no one else may) -->
    <field name="approverUserId" type="id" enable-audit-log="true"/>
    <field name="approverUserGroupId" type="id" enable-audit-log="true"/>
    <field name="approverPartyId" type="id" enable-audit-log="true"/>
    <field name="approverPermissionId" type="id" enable-audit-log="true"/>
    <field name="alternatePartyId" type="id" enable-audit-log="true"/><!-- decides when no one of the role may -->
    <field name="quorum" type="number-integer" enable-audit-log="true"/><!-- distinct approvers needed; empty is 1 -->
    <field name="selfApprovalAllowed" type="text-indicator" enable-audit-log="true"/><!-- Y, N, empty: the kind's -->
    <field name="separateApprover" type="text-indicator" enable-audit-log="true"/><!-- Y: not a decider of an
        earlier sequenceNum of this approval; empty: the kind's -->
    <field name="expiryDays" type="number-integer" enable-audit-log="true"/><!-- days a decision of the row stands:
        after them it counts neither toward the quorum nor at the action; empty: no expiry -->
    <field name="fromDate" type="date-time" enable-audit-log="true"/>
    <field name="thruDate" type="date-time" enable-audit-log="true"/>
    <field name="description" type="text-medium"/>
    <field name="createdByUserId" type="id"/>
    <relationship type="one" related="mantle.approval.ApprovalKind"/>
    <relationship type="one" title="Organization" related="mantle.party.Party">
        <key-map field-name="organizationPartyId" related="partyId"/></relationship>
    <!-- one-nofk to Party (department, subject, approver, alternate), UserAccount, UserGroup, UserPermission, Uom -->
    <index name="APPR_POL_ORG_KIND"><index-field name="organizationPartyId"/><index-field name="approvalKindEnumId"/></index>
    <index name="APPR_POL_APPROVER"><index-field name="approverPartyId"/></index><!-- find#OwnedApprovals -->
</entity>

<!-- A request for approval of a record at a revision. One waiting per record and kind (and organization). -->
<entity entity-name="Approval" package="mantle.approval" cache="never">
    <field name="approvalId" type="id" is-pk="true"/>
    <field name="approvalKindEnumId" type="id"/>
    <field name="recordEntityName" type="text-medium"/>
    <field name="recordId" type="id"/>
    <field name="recordRevision" type="text-medium"/><!-- R4: one text field. What the request is bound to, as the
        kind's hook computes it; a fingerprint longer than 255 characters is stored as its hash -->
    <field name="organizationPartyId" type="id"/><!-- D1; also what tells an invoice's two approvals apart -->
    <field name="departmentPartyId" type="id"/><!-- the scope it routes by, as the record had it when asked -->
    <field name="subjectPartyId" type="id"/><!-- the person it is about; never one of its approvers -->
    <field name="amount" type="currency-amount"/><!-- what the amount band was matched on; empty for a kind without -->
    <field name="currencyUomId" type="id"/>
    <field name="requestedByUserId" type="id"/>
    <field name="requestedByPartyId" type="id"/>
    <field name="requestedDate" type="date-time"/>
    <field name="effectiveDate" type="date-time"/>
    <field name="justification" type="text-long"/>
    <field name="statusId" type="id" enable-audit-log="true"/><!-- ApvPending, ApvApproved, ApvRefused, ApvReturned
        (sent back to be corrected and asked again), ApvSuperseded (the record changed before it was decided),
        ApvVoided (the record changed, or the approval was withdrawn, after it was approved) -->
    <field name="closedDate" type="date-time"/>
    <field name="closeReason" type="text-long"/><!-- a void's or a withdrawal's reason -->
    <field name="activeKey" type="text-medium"/><!-- the record, kind and organization, hashed, while it waits; empty
        once closed: its unique index refuses a second waiting request, as PayrollRun.activeRunKey does -->
    <relationship type="one" related="mantle.approval.ApprovalKind"/>
    <relationship type="one" title="Approval" related="moqui.basic.StatusItem"><key-map field-name="statusId"/></relationship>
    <relationship type="one-nofk" related="mantle.record.RecordLinkType"/>
    <index name="APPR_RECORD"><index-field name="recordEntityName"/><index-field name="recordId"/></index>
    <index name="APPR_ORG_STATUS"><index-field name="organizationPartyId"/><index-field name="statusId"/></index>
    <index name="APPR_REQUESTER"><index-field name="requestedByUserId"/><index-field name="statusId"/></index>
    <index name="APPR_ACTIVE" unique="true"><index-field name="activeKey"/></index>
</entity>

<!-- A requested step retains its meaning even when a policy changes. -->
<entity entity-name="ApprovalStep" package="mantle.approval" cache="never">
    <field name="approvalStepId" type="id" is-pk="true"/>
    <field name="approvalId" type="id"/>
    <field name="approvalPolicyId" type="id"/>
    <field name="sequenceNum" type="number-integer"/>
    <field name="ruleRevision" type="text-medium"/>
    <field name="quorum" type="number-integer"/>
    <field name="expiryDays" type="number-integer"/>
    <field name="selfApprovalAllowed" type="text-indicator"/>
    <field name="separateApprover" type="text-indicator"/>
    <field name="requirementsJson" type="text-very-long"/>
    <relationship type="one" related="mantle.approval.Approval"/>
    <index name="APPR_STEP_STAGE"><index-field name="approvalId"/><index-field name="sequenceNum"/></index>
</entity>

<!-- Who wrote what a step covers, taken when the step is requested: they do not decide it. Two parallel steps of one
     approval can have different authors. -->
<entity entity-name="ApprovalStepContributor" package="mantle.approval" cache="never">
    <field name="approvalStepId" type="id" is-pk="true"/>
    <field name="userId" type="id" is-pk="true"/>
    <field name="partyId" type="id"/>
    <relationship type="one" related="mantle.approval.ApprovalStep"/>
    <relationship type="one" related="moqui.security.UserAccount"/>
</entity>

<!-- A step given to someone by a person with the authority to, beside its route. Kept: the candidates are derived
     from it. -->
<entity entity-name="ApprovalStepAssignment" package="mantle.approval" cache="never">
    <field name="approvalStepAssignmentId" type="id" is-pk="true"/>
    <field name="approvalStepId" type="id"/>
    <field name="assignedUserId" type="id" enable-audit-log="true"/>
    <field name="assignedByUserId" type="id"/>
    <field name="reason" type="text-long"/>
    <field name="fromDate" type="date-time"/>
    <field name="thruDate" type="date-time" enable-audit-log="true"/>
    <relationship type="one" related="mantle.approval.ApprovalStep"/>
    <index name="APPR_STEP_ASGN"><index-field name="approvalStepId"/></index>
</entity>

<!-- One immutable decision of a specific requested step, including a default step. -->
<entity entity-name="ApprovalDecision" package="mantle.approval" cache="never">
    <field name="approvalDecisionId" type="id" is-pk="true"/>
    <field name="approvalId" type="id"/>
    <field name="approvalStepId" type="id"/>
    <field name="approvalPolicyId" type="id"/><!-- provenance only -->
    <field name="sequenceNum" type="number-integer"/>
    <field name="approverRoleEnumId" type="id"/><!-- how the decider came to it -->
    <field name="approverViaEnumId" type="id"/><!-- ApprovalVia: the route, the alternate, the fallback -->
    <field name="decisionEnumId" type="id"/><!-- ApprovalDecisionResult: AdrApproved, AdrRefused, AdrReturned -->
    <field name="decisionDate" type="date-time"/>
    <field name="decidedByUserId" type="id"/>
    <field name="decidedByPartyId" type="id"/><!-- whose decision it is: what a quorum counts -->
    <field name="decisionSourceEnumId" type="id"/><!-- AdsPerson, AdsPolicy (a policy
        applied it, no one decided), AdsImport -->
    <field name="recordedByUserId" type="id"/><!-- who entered another person's decision; empty when they entered it -->
    <field name="recordRevision" type="text-medium"/><!-- copied from the approval: the decision stands alone -->
    <field name="reason" type="text-long"/>
    <field name="isSelfApproved" type="text-indicator"/><!-- Y: the decider was a contributor and the rule allowed it -->
    <field name="expireDate" type="date-time"/><!-- decisionDate plus the rule's expiryDays; an extension's own date
        for a decision that stands for a time (a credit release) -->
    <relationship type="one" related="mantle.approval.Approval"/>
    <relationship type="one" related="mantle.approval.ApprovalStep"/>
    <relationship type="one-nofk" related="mantle.approval.ApprovalPolicy"/>
    <index name="APPR_DEC_APPROVAL"><index-field name="approvalId"/></index>
    <index name="APPR_DEC_USER"><index-field name="decidedByUserId"/><index-field name="decisionDate"/></index>
</entity>

<!-- A user who made or changed a record that is, or will be, a subject of approval. Written by the domain in the
     transaction of the change; read by the one self-approval rule. Replaces the user-id text lists. -->
<entity entity-name="ApprovalContributor" package="mantle.approval" cache="never">
    <field name="recordEntityName" type="text-medium" is-pk="true"/>
    <field name="recordId" type="id" is-pk="true"/>
    <field name="userId" type="id" is-pk="true"/>
    <field name="partyId" type="id"/>
    <field name="isCreator" type="text-indicator"/>
    <field name="firstDate" type="date-time"/>
    <field name="lastDate" type="date-time"/><!-- their latest change -->
    <field name="lastRevision" type="text-medium"/><!-- the record's revision after it, where the domain has one -->
    <relationship type="one" related="moqui.security.UserAccount"/>
    <index name="APPR_CONTRIB_USER"><index-field name="userId"/></index>
</entity>

<!-- The inbox: who each waiting step could be decided by, derived from the route, the assignments and the memberships,
     and rebuilt at any time. It grants nothing. One user can qualify for parallel steps. -->
<entity entity-name="ApprovalCandidate" package="mantle.approval" cache="never">
    <field name="approvalStepId" type="id" is-pk="true"/>
    <field name="userId" type="id" is-pk="true"/>
    <field name="notifiedDate" type="date-time"/>
    <relationship type="one" related="mantle.approval.ApprovalStep"/>
    <relationship type="one" related="moqui.security.UserAccount"/>
    <index name="APPR_CAND_USER"><index-field name="userId"/></index>
</entity>
```

**How the subject is named.** `recordEntityName` and `recordId` under the record convention (M3): the full entity
name, the entity's single key. The revision is the kind's: `hookServiceName` answers it for a record id, so the
engine never knows what a revision is made of. It is `text-medium`: People's is `text-short` today and holds
`<stamp>:<employment revision>` (`hr/Approvals.js:119`); Order's are integers (`orderRevision`) and for a return the
latest stamp as text; accounting's is a fingerprint in `text-long` (`Invoice.approvedSourceVersion`), which is hashed
to fit. A revision is compared for equality and never ordered, so the type costs nothing.

**One kind, one entity.** `PakPayrollConfig` has two sources (`hr/Approvals.js:443`) and `PakEmploymentChange` and
`PakPayChange` share one. The first becomes two kinds (a component term, a structure) that share a topic; the second
is already two kinds on one entity, which the model allows (an approval is found by record and kind).

**How each requirement is met.**

| Requirement | Found in | In the model |
|---|---|---|
| Ordered steps | People (`sequenceNum`), purchase (`order/PurchaseApprovals.js:155-163`) | `ApprovalPolicy.sequenceNum`; the stage waiting is the lowest `sequenceNum` with a row not yet done. |
| Parallel rules | Sales: every rule the order meets must be approved, in no order (the order read, `order/SalesApprovals.js:698-741`) | Rows of one `sequenceNum`. A sales rule is a row with `sequenceNum` 1; whether a row applies to this order is its match facts (below). People refuses two rows of one scope and step today (`hr/Approvals.js:1564-1580`): that check becomes a rule of the People kinds' screens, not of the entity. |
| Quorum | Purchase (`quorum`, `order/PurchaseApprovals.js:185-186`) | `quorum`: a row is done when that many distinct deciding parties have an `AdrApproved` decision of it that has not expired. A decision a manager records for someone else counts as that person's, never as the manager's. People's rows leave it empty. |
| Separate approver per step | Purchase (`separateApprover`, `:223-230`); People always (`hr/Approvals.js:906-909`) | `separateApprover` on the row, defaulted by `ApprovalKind.separateApprover` (Y for the People kinds). |
| Expiry | Purchase (`expiryDays`, `:183`); credit holds (`CreditHoldDecision.expireDate`) | `ApprovalPolicy.expiryDays` gives `ApprovalDecision.expireDate`; a decision past it counts neither toward its row's quorum nor at the action, also once the approval was complete, as purchasing does today (`PurchaseApprovals.js:183`, through `PurchaseOrders.js:421-433`). After the action it stays as history. A domain may set `expireDate` itself for a decision that stands for a time. |
| Amount thresholds | Purchase bands (`fromAmount`, `thruAmount`, `currencyUomId`); sales `SarAmount` (`thresholdAmount`, `currencyUomId`) | `fromAmount`, `thruAmount`, `currencyUomId` on the row, matched against `Approval.amount`, which the request passes. A sales threshold is `fromAmount`. A band in another currency does not match (as both do today; no conversion). |
| Scope by department or person | People (`hr/Approvals.js:817-829`) | `departmentPartyId`, `subjectPartyId` on the row; the engine walks the unit's parents. |
| A domain's other match facts | Purchase: `productCategoryId`, `facilityId`, with "the most specific rank wins" (`:132`, `:154-156`). Sales: `ruleTypeEnumId`, `discountPercent`, `floorMarginPercent` | An extension keyed by the rule (below). The engine asks the kind's hook which of the organization's rows in effect match the record and how specific each is; it then takes the most specific set. The base scope fields are matched by the engine. |
| Approver by user | Purchase `approverUserId` | `AprUser`, `approverUserId`. |
| Approver by user group | Purchase and sales `approverUserGroupId` | `AprGroup`, `approverUserGroupId`; a member must still hold the kind's permission, as today (`:112-117`). |
| Approver by party | People `ParPerson` (`approverPartyId`); `BudgetReview.partyId` | `AprParty`, `approverPartyId`; the engine finds the party's enabled account (`hr/Approvals.js:675-684`). |
| Approver by role | People: department head, manager, HR (`:853-886`) | `AprDepartmentHead`, `AprManager`; People's `ParHr` is `AprParty` when it names an officer and `AprPermission` with `approverPermissionId` `PEOPLE_HR_EDIT` when it does not. "Any purchase approver" and "any holder of `SALES_APPROVE`" are `AprPermission` with the kind's permission. |
| Alternates and a fallback | People (`alternatePartyId`, `ParHrFallback` rows; `:920-929`) | `alternatePartyId` on the row; `AprFallback` rows of the organization and kind. `ApprovalDecision.approverViaEnumId` records which, which nothing stores today. |
| Self-approval refused | Every form, each its own way (the order read's table; `hr/Approvals.js:1348-1352`; accounting's `allowAccountingSelfApproval`) | One rule in the engine: the decider may not be the requester, the account of `subjectPartyId`, an `ApprovalStepContributor` of the step, or a party the kind's hook excludes; unless the row's `selfApprovalAllowed` is Y (or empty and the kind's is Y), and then the decision is stored with `isSelfApproved` Y. The hook may still refuse where the kind allows it only in part: Marketing admits it for a campaign and for a send under its recipient limit (`MarketingApprovals.js:50-55`). **A step's contributors** come from `ApprovalContributor`: everyone who wrote what the step covers, for an expense claim and a pay input every author there has been (`hr/Approvals.js:266-282`). An approval does not clear them. Only a kind that says its content starts again may count from a date, as a pay term does from its last publication. So an approval of one step never lets the author of another decide it, and a change by one editor after an approval does not make the earlier authors eligible. The hook's list stays for what is not a contribution: everyone a pay run pays (`hr/Approvals.js:593-603`), a quote's owner, a review's reviewer. |
| A decision superseded by a new revision | People (`PapSuperseded`), purchase and return (`supersededDate` on each decision), sales (`invalidatedDate`) | On the approval, not the decision: a domain that changes the record calls the engine's `recordChanged`, which closes a waiting approval as `ApvSuperseded` and an approved one as `ApvVoided`; a read compares `recordRevision` with the hook's answer so a change the domain did not announce is still seen (`hr/Approvals.js:1009-1015`). `keepWaiting` stays as an engine operation. |
| Return for correction | Expense claims, pay runs (told from a refusal only by the domain's status) | `AdrReturned` and `ApvReturned`. |
| A void after approval | `PaymentRun` (`approvalVoidedDate`, `approvalVoidReason`), `Invoice` (the version cleared) | `ApvVoided` with `closedDate` and `closeReason`. |
| Does an approval still hold | Payroll and payment runs check revision before acting. | Evaluate current requirements against valid scoped decisions at the action, even if subject revision did not change. |
| A retry | A notice may name multiple rules. | Claim one scoped operation for the chosen step set and subject revision. Replay the same result without a second vote. |
| A decision no person made, or one recorded for another | A customer's cancel applied by the service policy (`OrderChanges.js:752-767`); a client approver's answer recorded by a manager (`recordedFor`, `ProjectServices.xml:3583`, `:3649`) | `decisionSourceEnumId` `AdsPolicy` with no decider and the policy named in the extension; `recordedByUserId` beside the approver's `decidedByPartyId`. |
| What waits for me | People, from notifications (`:1967-2008`); none elsewhere | `ApprovalCandidate` by `userId`, with the approvals of the kinds whose read permission the user holds. Derived: the engine checks authority again when the user decides (R14). |

**What stays in a domain extension.**

| Extension | Key | Fields | From |
|---|---|---|---|
| `PurchaseApprovalRule` | `approvalPolicyId` | `productCategoryId`, `facilityId` | `PurchaseApprovalPolicy` |
| `SalesApprovalRule` | `approvalPolicyId` | `ruleTypeEnumId`, `discountPercent`, `floorMarginPercent` | `SalesApprovalPolicy` |
| `PurchaseApprovalFact` | `approvalDecisionId` | `purchasePolicyId` (the buying policy row in effect) | `PurchaseApprovalDecision.policyFromDate` |
| `SalesApprovalFact` | `approvalDecisionId` | `orderStatusId` (the order's status at the decision), `evaluatedDate` | `OrderDecision` |
| `CreditHoldRelease` | `approvalDecisionId` | `orderHoldReasonId`, `exposureAmount`, `creditLimit`, `currencyUomId`, `customerPartyId` | `CreditHoldDecision` (its `expireDate` is the base field) |
| `PaymentRunApprovalFact` | `approvalDecisionId` | `approvedTotal` | `PaymentRun.approvedTotal` |
| `ReturnExceptionRequest` | `approvalId` | `exceptionText`, `returnPolicyId` | `ReturnAuthorizationDecision` (the exception half) |

People needs none: every People fact is in the base. Its domain rows keep their own state and reason
(`ExpenseClaim.statusEnumId`, `decisionReason`, `decidedDate` and the like), which is the document's lifecycle, moved
by what the engine answers.

**The mapping of every existing form.**

| Form | Onto the model | What does not fit |
|---|---|---|
| `PeopleApprovalPolicy` | `ApprovalPolicy`, one to one: `employeePartyId` is `subjectPartyId`; `ParDepartmentHead`, `ParManager`, `ParPerson`, `ParHr`, `ParHrFallback` map to the role values above; `changedByUserId` is `createdByUserId` | Nothing. |
| `PeopleApproval` | `Approval`, one to one: `sourceEntityName`, `sourceId`, `sourceRevision` are the record fields; the four `Pap*` statuses map by name | Nothing. `operationKey` goes: the retry is the operation receipt's (R8), whose scoped key names the kind and the record, so one operation may ask for two approvals. |
| `PeopleApprovalDecision` | `ApprovalDecision`, one to one; `PpdRefused` of a return becomes `AdrReturned` | Nothing. |
| People's `kinds` map | `ApprovalKind` rows and one hook service per source | The hooks are JavaScript functions in one module today; as services they cost a call each. `describe`'s "never an amount on a lock screen" rule is each hook's to keep. |
| `ExpenseClaim.changedByUserIds` with `createdByUserId`; `PayrollInput.changedByUserIds`; `PayrollComponentTerm.draftedByUserIds`, `PayrollStructure.draftedByUserIds`; `PayrollRun.preparedByUserIds` | `ApprovalContributor` rows on the claim, the input, the term, the structure, the run | "Since it was last published" (`ent/PayrollEntities.xml:162`) is the `lastDate` comparison. A new run starts its list again (`hr/PayrollRuns.js:297`), which a new record id gives. |
| `PurchaseApprovalPolicy` (order) | `ApprovalPolicy` with `PurchaseApprovalRule`; `sourceTypeEnumId` (`PasOrder`, `PasRequest`, `PasAward`, `PasSupplier`) becomes four kinds; three-valued `selfApprovalAllowed` as it is, the "as the buying policy" fallback read by the kind's hook | The no-policy rule ("one purchase approver", `order/PurchaseApprovals.js:134`) is `ApprovalKind.defaultRoleEnumId` `AprPermission`. "Rows in effect none of which fits is a missing policy" (`:153`) is a refusal the engine must keep: a kind says whether no matching row means the default step or a refusal. |
| `PurchaseApprovalDecision` (order) | `ApprovalDecision` under an `Approval` per source and revision; `stepSeqId` is `sequenceNum`; `policyFromDate` to the extension | Purchase has no request row: one is made when the source is submitted for approval. The supplier subject (a party and an organization in two columns) is not one record: the party read's `SupplierProfile` id is the record. |
| `SalesApprovalPolicy` (order) | `ApprovalPolicy` with `SalesApprovalRule`; `purposeEnumId` (`SapQuote`, `SapOrder`) becomes two kinds; `thresholdAmount` is `fromAmount` | The built-in manual-price rule with no row (`SarOverride`) is a decision with an empty `approvalPolicyId`, as the default step is. |
| `OrderDecision` (order, legacy entity) | An `SdrRequested` row is the `Approval`; `SdrApproved` and `SdrRefused` rows are `ApprovalDecision`s; `orderRevision` as text | `approvedAmount` is never written and goes. No Java service wrote the entity, so the ETL has only hand-made rows to carry. |
| `ReturnAuthorizationDecision` (order) | Only the exception rows: `RdExceptionRequested` is an `Approval` with `ReturnExceptionRequest`; `RdExceptionApproved` and `RdExceptionRefused` are decisions | **Do not fold in the rest.** `RdAuthorized`, `RdCancelled` and `RdRemainderClosed` are events of the return with a reason, not answers to a request: they stay as the return's own event entity (the entity renamed for what is left, `ReturnEvent`) or become status changes with the reason on the audit row. The order read's finding, confirmed against the model: none of the three has a requester, a rule or a second person. |
| `CreditHoldDecision` (accounting) | An `Approval` on the `OrderHoldReason` with one decision and `CreditHoldRelease`; the kind's default step is `AprPermission` `CREDIT_HOLD_RELEASE` | It has no request step today (the release is the decision): the approval and its decision are made together. `OrderHoldReason.sourceId` pointing back is the second link the order read flagged; it goes. |
| `Invoice` approval columns (accounting) | Two kinds, the issuer's approval and the payable approval, each an `Approval` of the invoice told apart by kind and `organizationPartyId`; `approvedSourceVersion` is `recordRevision` (hashed); `draftedByUserId` and `draftChangedByUserIds` are contributors; `isSelfApproved` is the decision's | Nine columns leave `Invoice`. `PartyAcctgPreference.invoiceApprovalRequired` and `allowAccountingSelfApproval` become "is there a kind row in effect" and the row's `selfApprovalAllowed`, or stay as switches the hook reads: accounting's choice. Opening bills written "self-approved" at import are a decision with `isSelfApproved` Y and no request. |
| `PaymentRun` approval columns (accounting) | An `Approval` of the run; `approvedVersion` is `recordRevision`; `changedByUserIds` are contributors; the void is `ApvVoided`; `approvedTotal` to the extension | Seven columns leave `PaymentRun`. |
| `BudgetReview` (accounting, legacy) | An `Approval` of the `Budget` with one decision; `partyId` is `decidedByPartyId` | The decider is a party with no user: `decidedByUserId` is empty for Java rows. The budget has no revision: the ETL writes an empty one. Budget approval refuses only the creator today (the accounting read's fault 9.6): the base rule refuses every contributor. |
| `Agreement.approvedRevision`, `approvedDate` (party) | Stay as the copied result; the decision is already a purchase approval of the agreement | Nothing. |
| `SupplierProfile.approvalStatusId` (party) | A purchase kind (`PasSupplier`) already routes it; the status stays the profile's | Nothing. |
| `PartyQualification` verification (people) | **Not folded in.** A status, a verifier and a reason on the row, one step, no route, no revision | It could be a kind with a default step, which would give the "not your own" rule for free; the gain is small and the qualification's status is read everywhere. Left as it is unless the user wants every "someone else must do this" in one list. |
| `InvoiceHold` release, `AccountingLockException`, `CurrencyRateProposal` (accounting) | **Not folded in**, as the accounting read says | A release is the hold's own end; a lock exception is a grant; a rate proposal has no person proposing. |
| `MethodReleaseDecision`, `WorkEffortApproval` and the rest of work's forms | Form by form in [Work, 3](Work.md#approvals-and-decisions-m5-q4) | |
| `OrderChangeDecision`, `MarketingDecision`, and the approval columns on `ProductStandardCost` | Their domains' files | Preserve domain rules and material evidence. See the domain decisions for the actions that need approval. |

**R14 revised. Preserve the request and recheck the action.**

- When requesting, snapshot each matched requirement including default steps. The proposed versioned
  `requirementsJson` holds the effective rule and evaluated facts, including currency, thresholds, basis and
  exclusions. Keep queryable line, contributor and protected evidence links per step. The same person can
  qualify for two parallel rules with different line authors (`order/SalesApprovals.js:698–741`). An inbox
  may summarize their assignments. Neither sequence nor a mutable policy id identifies a decision.
- Lock the subject and open approval when deciding. Validate revision, the steps actually requested and
  current authority, including organization, membership, contributor exclusions, quorum and separation.
  Reject a stale click. Count distinct unexpired approvers and avoid duplicate votes on concurrent retries.
  A change of employment alone need not revoke an earlier valid vote.
- At the action, resolve the applicable requirements again. Reuse only decisions still matching organization,
  subject, revision, rule meaning, relevant facts, evidence and expiry. A new rule can require a supplemental
  request on the same revision. A completed request records what it covered. Never silently expand an old
  notice. In `test/order/SalesQuoteApprovals.spec.js:503–539` the free-line approval survives, the added
  discount still blocks release, and only the discount is requested next.
- Try eligible ordinary approvers first. While those who may still decide are fewer than the votes the step still
  needs, add the configured step alternate, then the organization's `AprFallback` for this kind. Waiting until no one
  is left would stop a step that needs two votes and has one approver. Record the route and reason. Apply current
  authority, separation and quorum at every step. Count each deciding party once. If exhausted, keep the step visibly
  pending for authorized reassignment, an `ApprovalStepAssignment` that survives a rebuild of the candidates. Verify
  an unavailable manager, a disqualified alternate and an empty fallback list.
- For warranty exceptions follow [Request](Request.md). Require a separate eligible approver by default.
  An ordinary assessment remains with the agent. A route change cannot weaken the organization's policy.
- Refresh candidates on authorized reassignment, membership change and scheduled expiry. The assignment row says who
  changed it and why. Withdraw old notices. Never let an outgoing approver select their own replacement.
  If no one qualifies the work waits. Check an alternate added to an existing request, offboarding and a
  scheduled separation (`PeopleApprovals.spec.js:497–535,675–727`, `PeopleScheduledChanges.spec.js:322–354`).
  Page past the current 500-row limit (`humanres/Approvals.js:78–80,1105–1131`). Rebuild after missed events.
- Include `EmploymentChangePay` in the parent's transaction, revision check and access policy when extracting
  salary fields (`humanres/Approvals.js:145–170`). An authorized manager sees only the change they decide.
  Bind an expense line to the actual receipt reviewed. Distinguish an optional absent receipt from evidence lost
  after review. Verify actual bytes during extraction, including a bypassing file edit (`ExpenseClaims.spec.js:327,730–758`).
- One rule row per step repeats the scope on every row, as all three policy entities do today. A header (`the route
  for this scope and period`) with step rows is the normalized form; it can be added later as a new entity and a
  nullable field, so it is not needed now.
- A purchase or sales approver is found by a user group; a People approver by the organization. One engine has to
  hold both resolvers. People's is the larger (`hr/Approvals.js:673-944`), so it is the base.

#### What is built

The engine is `service/mantle/approval/Approvals.js`; a domain calls it after its own checks. People's adapter is
`hr/Approvals.js` (its rules, routes, decisions, reassignment and offboarding services in `PeopleApprovalServices.xml`)
and People's hook is `hr/PeopleApprovalKinds.js` behind `PeopleApprovalServices.answer#ApprovalKind`. The evidence of §9
row 6 is `test/approval/ApprovalEngine.spec.js`; People's routing and decisions stay in `test/humanres/PeopleApprovals.spec.js`.
Where the build differs from the design above:

- **Eight entities, not nine.** `ApprovalCandidate` is not built. The inbox (`inbox`) reads the waiting approvals of the
  organizations the user is on the staff of (`APPR_ORG_STATUS`) and of the kinds the user may decide. It passes over one
  whose record changed and evaluates at most 500, answering `truncated` when some were left unread (People's due work:
  `decisionsTruncated`). It grants nothing, and a decision evaluates again. An approver by user or group outside an
  organization's staff is reached by the step's notice. People's notices are still sent, one per waiting stage.
  `ApprovalStepContributor` is built. A step's authors are the hook's for its rule (`facts` `contributorsByPolicy`), so two
  parallel rules can have different authors, and a contributor of one step may decide another unless separation forbids
  it. A step of a kind whose hook names none has every contributor of the record, read again at each evaluation. A change
  after an approval never makes an earlier author eligible.
- **Relationships.** A relationship to a row other components may delete is `one-nofk`: a party, an enumeration, a user
  account. An approval, its steps and decisions are never deleted, and kinds are code-owned registry rows, so the
  relationships among them keep foreign keys.
- **`ApprovalPolicy.changeReason`** is added (M4's one form of a dated policy); an end's reason is `thruDate`'s on the
  audit row.
- **The hook contract** (`define#Kind`) has six operations: `kind` (decide permissions beside the kind's one, read
  permissions, the default step's and the domain's role words; read once a run), `revision`, `describe`, `facts`
  (`matchedPolicies` with their rank for a domain's match facts, `excludedPartyIds`, `contributorsSince` for a kind whose
  content starts again, `contributorsByPolicy`), `candidates` (the default step's), `completed`. An operation a hook leaves
  out takes the engine's default. A later domain adds an `ApprovalKind` row, an Enumeration of type `ApprovalKind`, a hook
  service and, for match facts, an extension keyed by `approvalPolicyId`.
- **Requirements and steps.** A requirement is a rule row in force (or the kind's default step) and its meaning
  (`ruleRevision`). The meaning is a hash of the row's matching and deciding fields. It leaves out the row's dates and
  description, and the people the row names (approver, user, alternate). An approver who leaves or hands the rule over
  changes who may decide, not the decision required. A step covers a requirement asked under the same row, or else under
  a predecessor of the same meaning and `sequenceNum` (a dated change, a handover). A request, a reroute (with the
  approval locked) and a decision ask for a step for each requirement no step covers, on the same revision. A step no
  requirement covers stays as history. People's `store#Policy` changes a description alone in place.
- **At the action.** `holds(kind, recordId, organizationPartyId)` is true only for the latest approval approved at the
  record's revision with every requirement in force met by unexpired decisions. `askUnmet` asks for the unmet
  requirements alone, at the same revision. An approved approval waits again (`ApvApproved` to `ApvPending`, audited),
  and every decision that still holds counts. People's domain decision services act on `decide`'s answer as before.
- **Organizations.** A request, `latestOf`, `summary`, `holds` and `askUnmet` are scoped to the organization when one is
  given, as `activeKey` is. Another organization's waiting request of the same record is its own.
- **Candidates.** The role's candidates come first. They must not be excluded, must be on the organization's staff now
  (for every role but `AprUser` and `AprGroup`) and must have an enabled account holding the kind's permissions. While they
  are fewer than the votes still needed, the step's alternate, then the organization's `AprFallback` rows, are added, and
  an `ApprovalStepAssignment`'s user is added always. A step with fewer candidates than it needs waits as unresolved.
  `assignStep` refuses a step that has the approvers it needs (`STEP_DECIDABLE`) and an assigner who is any candidate of
  the step. People admits the assigner by `PEOPLE_APPROVAL_OWNER_CHANGE` or by `PEOPLE_CONFIGURE` of the employer.
- **Separation** (`separateApprover` Y) keeps a decider of any other `sequenceNum` of the approval from a step, not only
  of an earlier one. Parallel rows of one `sequenceNum` may share a decider. The quorum and separation both count a
  decider by party, else by user (a user with no party).
- **Self-approval.** A rule's `selfApprovalAllowed` Y lifts the requester, the subject and the record's contributors, and
  the decision is `isSelfApproved` Y. A party the hook excludes never decides.
- **Retries and races.** A request's operation key and a decision's are scoped receipts (`moqui.service.OperationReceipt`,
  kind `approval`), not `PostingOperation` keys. A request's key is scoped to the kind, the record and the organization, so
  one domain operation can ask two approvals with one key. A decision's key is scoped to the approval. A claim another call
  made first replays its answer. A request locks its record first, so two at once give one waiting approval and
  `APPROVAL_PENDING` or a replay. A user's decision repeated on the same steps answers the first, as before.
- **A notice authorizes only what it named.** Its message carries `approvalId`, `recordRevision` and `approvalStepIds`.
  A decision naming steps that no longer wait is `REVISION_CHANGED`.
- **People's kinds.** `PakPayrollConfig` is a pay component's term and the new `PakPayrollStructure` a pay structure, on
  one topic. A structure's drafters count from its last publication (`contributorsSince` is `publishedDate`). People's
  rules take `AprDepartmentHead`, `AprManager`, `AprParty` (the old `ParPerson`, and `ParHr` with a designated officer),
  `AprPermission` with `PEOPLE_HR_EDIT` (the old `ParHr` without one) and `AprFallback` (`ParHrFallback`). A kind's default
  `AprManager` step about no one (a position) is the department head's. A return of an expense claim or a pay run is
  `AdrReturned` and `ApvReturned`. `recordChanged` supersedes a waiting request, and with `voidApproved` voids an approved
  one (no People caller asks it). The user-id lists `ExpenseClaim.changedByUserIds`, `PayrollInput.changedByUserIds`,
  `PayrollComponentTerm.draftedByUserIds`, `PayrollStructure.draftedByUserIds` and `PayrollRun.preparedByUserIds` are
  `ApprovalContributor` rows. People's kinds are the `ApprovalKind` rows whose hook is People's. A review's reviewer is
  excluded by its hook as well as by `Reviews.js`.
- **Record types.** The records People approves are registered `RecordLinkType` rows. The ten not yet registered are
  reference-only (`disabled` Y), so no record panel comes with them.
- **The Java import.** No Java rows map. Java had no approval entities for these kinds, and `EmploymentLeave`'s
  `leaveApproved` and `approverPartyId` stay with the history row ([4](#4-parallel-legacy-and-new-models-m10)).
- **The other domains' forms** (each an `ApprovalKind` row of its domain's entity file and one hook service per domain):
  purchase `PasOrder`, `PasRequest`, `PasAward`, `PasSupplier` (the profile row in effect is the record) and a fifth,
  `PasAgreement`, on the agreement (one kind, one entity: its rules are its own, where it shared the order's); sales
  `SapQuote` and `SapOrder` on the order header; accounting `AakInvoice` and `AakPayable` on the invoice told apart by the
  book's organization, `AakPaymentRun`, `AakBudget`, `AakCreditHold` on the hold (`OrderHoldReason`), `AakStandardCost` on
  `ProductStandardCost`; `OakOrderChange` on the change request; `RakReturnException` on the return. The extensions are
  as the table above has them, with `OrderChangeApprovalFact [approvalDecisionId]` (the service policy and order revision).
  `ReturnAuthorizationDecision` keeps the return's events as `ReturnEvent`. `OrderDecision`, `OrderDecisionReason`,
  `BudgetReview`, `CreditHoldDecision`, `OrderChangeDecision`, the two purchase entities, `SalesApprovalPolicy`, the
  approval columns of `InvoiceOrganization`, `PaymentRun` and `ProductStandardCost`, and the user-id lists
  `OrderHoldReason.changedByUserIds` and `Request.changeSavedByUserIds` (now `ApprovalContributor` rows) leave the model.
  The Java import's `java-approvals` set converts `OrderDecision` and `BudgetReview` as imported decisions.
- **What the forms added to the engine.** The hook's `facts` answers `defaultApplies` (false: the default step does not
  apply to this record: a quote with no rule and no manual price needs nothing; a purchase kind with rules in effect none of
  which fits is a missing policy), `selfApprovalAllowed` (the organization's own policy where a rule says nothing: the buying
  policy, `allowAccountingSelfApproval`, `ServicePolicy`'s switches, the cost setting) and `ruleMeanings` (a rule's own match
  facts, part of its meaning). A request may be the record's own (`systemRequest`: no requester, as a hold placed by the
  system, a budget approved as a draft, an order's approval). A decision may stand until a date the domain gives
  (`expireDate`: a credit release, an order change). `record` stores a decision no route decides, with its approval: a
  policy's (`AdsPolicy`, no decider, the caller as `recordedByUserId`: a customer's immediate cancel), an import's
  (`AdsImport`: opening bills) or a person's (`AdsPerson`, `selfApproved`: the payer of a bill its organization does not
  approve, R39); a recorded approval holds on its own decision until it expires. `requirementsFor` tells whether a record
  needs approval at all.
- **Who decides when the staff is not the answer** (`approvers`, `mayDecide`). A kind whose hook answers `approvers` in
  its `kind` operation names a step's candidates as users (`approvers`: for a permission step or the default step, the
  holders the domain scopes to the organization, such as accounting's users of the organizations they work for and Sales'
  scope of the seller), and admits a user it did not list (`mayDecide`: an `ACCOUNTING_ALL_ORGANIZATIONS` or
  `SALES_ALL_ORGANIZATIONS` holder, an administrator), so the notices and inboxes do not go to every such holder. The engine
  takes those users without its staff filter and still requires an enabled account holding the kind's permissions through a
  group, and applies the self, contributor, separation and already-voted checks; a rule naming a user, a group or a person
  stays the engine's own route. The accounting kinds (`AakInvoice`, `AakPayable`, `AakPaymentRun`, `AakBudget`,
  `AakCreditHold`, `AakStandardCost`) and the Sales kinds answer it; People's kinds keep their staff-based candidates.
  Invoices and payment runs are asked and decided through the engine (rules, a quorum, steps, separation); `record` is left
  for a policy's decision, an import, R39's payer and an approval where no rule of the kind applies. Such a kind may also
  answer `holdsPermission` (which users hold its permissions by the domain's own check, `ProductAccess.heldBy`: an
  administrator holds every one, a project client none), in place of the engine's read of group grants, so whoever approves
  today, an administrator included, decides a routed step; the accounting and Sales kinds do, People's keep the group read.
- **Also added.** `reask`: a refused approval asked again at the same revision withdraws the refused steps and asks only
  them and the unmet requirements, the other steps' approvals standing (R14; Sales asks again so). The `kind` operation's
  `ruleKindEnumId`: an organization with no rule of the kind that makes a step takes the steps of the kind named
  (`PasAgreement` takes `PasOrder`'s), keeping its own fallbacks and not the other kind's. A step's own permission (its
  rule's `approverPermissionId`) is required of every decider of it, however found (route, hook, alternate, fallback,
  assignment), so no hook can leave it out. A caller admitted by `mayDecide` is recorded as `AviAuthority`, not `AviRoute`. A decision carries its approval's organization (`ApprovalDecision.organizationPartyId`, create-only, as
  `Approval.organizationPartyId` is), and the approval, its decisions and the domains' decision facts have organization
  filters, as the folded decision rows had. A request locks its record `FOR NO KEY UPDATE` (a payment that locks its bill
  so does not deadlock with its approval). `record` refuses a decision of no organization. A recorded approval holds
  whatever the rules say now, so a domain records only where no rule applies.
- **The work, production, marketing and warranty forms** are built ([Work, 3](Work.md#approvals-and-decisions-m5-q4),
  [Marketing and public, M5](Marketing-Public.md), [Request](Request.md)), and with them four engine additions. A domain
  may name the requester (`request`'s `requestedByUserId`, an active account: R40's supervisor names who asked), and the requester's user is
  self as well as their party, so a requester with no party is still refused. A hook's `facts` may answer `defaultSteps`,
  the record's default steps in place of the kind's one (an amendment of a run: a method approver, then a supervisor).
  A domain that authorized the caller records another party's decision (`decide`'s `recordFor` with `decidedForPartyId`:
  `decidedByPartyId` the party, `recordedByUserId` the caller, no `decidedByUserId`), for a party the step's role names, the
  caller not self for the step (the requester, the subject, a contributor) unless the rule allows self-approval;
  a hook's `approvers` may name such parties (`candidatePartyIds`: a client contact with no account yet). A request
  superseded by `recordChanged` keeps the domain's reason.
- **Not built yet.** A scheduled refresh when a decision expires (a reroute or a read evaluates expiry) and a screen for
  `assign#ApprovalStep`.

### 3.6 Operation keys (M6)

People does not use Mantle's operation record: there is no `PostingOperation`, `lib.operation` or `lib.complete` in
any file of `hr/` (searched). Each service finds an earlier row of its own entity by the key and the user and
answers it. Whether that is safe depends on a lock between the find and the create, since only one entity here has
a unique index on the key.

| Entity | Field and type | Unique index | How a retry is answered | Race |
|---|---|---|---|---|
| `PeopleApproval` | `operationKey` `text-short` | No | The source's rows with the key and the user (`hr/Approvals.js:1144-1148`) | No: the domain service holds its own lock before it asks (the claim, the employment). |
| `PeopleApprovalDecision` | `operationKey` `text-short` | No | Not by the key: "this user already decided this request", under the approval's row lock (`hr/Approvals.js:1330-1339`). The key is stored and never read. | No. |
| `LeaveRequest` | `operationKey` `text-medium` | No | Find by key and user, lock the employment, find again (`hr/Leave.js:2047-2055`) | No. |
| `AttendanceCorrection` | `text-medium` | No | The same shape (`hr/Attendance.js:901-914`) | No. |
| `ExpenseClaim` | `text-medium` | No (plain index `EXP_CLAIM_OPER`) | Find by key and creator, then create, with no lock: the claim does not exist yet to lock (`hr/Expense.js:260-265`) | **Yes**: two first calls with one key make two invoices and two claims. |
| `EmployeeAdvance` | `text-medium` | No | Find by key and requester (`hr/Expense.js:1270`); what follows was not read | Not checked; the same shape as the claim. |
| `EmploymentChange` | `text-short` | No (plain index) | Find by key, user and employment before the employment is read (`hr/Employment.js:2100-2104`; a hire at `:1693`) | Not checked whether the employment is locked before the create. |
| `EmploymentDraft` | `text-short` | No | The key the draft's hire or change will be made with: a value carried, not a guard | |
| `PersonTraining`, `PersonTrainingResult` | `id-long` | No | Find by key and requester (`hr/Training.js:843`), then the session is locked (`:862`); a result under the enrollment's lock (`:1077-1082`) | The enrollment: not checked whether the find is repeated after the lock. |
| `ShiftAssignment` | `text-medium` | No | Find by key and creator (`hr/Shifts.js:651`); the person is locked elsewhere in the file (`:161`) | Not checked. |
| `LeavePolicyAssignment`, `LeaveAllocation` | `text-medium` | No; the allocation's ledger entry has a unique `sourceKey` | Under the employment's lock (`hr/Leave.js:784-795`, `:995`, `:1045`); the ledger key `"allocation:" + operationKey + ":" + partyRelationshipId` is what a second insert fails on | No. |
| `LeaveLedgerEntry`, `AttendancePunch`, `ExpenseClaimItem` | `sourceKey` `text-medium` | **Yes** | The unique index is the guard | No. |
| `PayrollInput` | `operationKey` `text-medium`; `activeEntitlementKey` unique | For the entitlement | Find by key, creator and adjustment (`hr/PayInputs.js:1326`); an input from a source is guarded by the unique key | An adjustment: not checked. |
| `PayrollRun` | `operationKey` `text-medium`; `activeRunKey` unique | For the active run | Find by key and creator (`hr/PayrollRuns.js:237`, `:1607`); a second live run of a group and period fails on `activeRunKey` | No, for a regular run; a correction run was not checked. |
| `PayrollAssignment` | `text-short` | No | Find by key, employment and structure (`hr/PayrollAssignments.js:802`) | Not checked. |
| `PayrollExchangeBatch` | `batchKey` unique | **Yes** | The index | No. |
| `PayrollObligation` | `obligationKey` unique, `invoiceId` unique | **Yes** | The index | No. |

T1 and T6 added protection for the known expense and employment change races. Preserve those guards.
Check the remaining paths and route keyed creates through F7. Keep durable business uniqueness on the
source where applicable. A receipt's expiry must never recreate a claim or payroll obligation.

Built (December 16, 4E): `EmploymentChange`, `EmploymentDraft` and `PayrollAssignment` keys are `text-medium`. `hire#Employee`,
`apply#EmploymentChange` and the schedule assignment claim a scoped `OperationReceipt` (kind `people`; `EmploymentHire` by the
user, `EmploymentChangeApply` and `EmploymentScheduleAssign` scoped by the employment) after their locks, through
`mantle/ledger/KeyedCreates.js`; `assign#PayStructure` claims one per row (`PayrollAssignmentAssign`, scoped by the employment
and structure) under the employment's lock. The rows keep their key and T6's lock-and-reread, so a replay answers the first
change as before, whatever its other terms (the API's replay is by key: no request hash). A keyed hire locks the employer and a keyed schedule assignment the employment before reading the key
again and claiming, so of two first calls under one key the second waits and answers the first's change, never a second
employment or a duplicate claim; a claim found completed is answered from its change when that is in the caller's scope.
Receipts are kept (no expiry). `EmploymentDraft.operationKey` is a value carried to the hire, not a guard. Evidence:
`PeopleEmployment.spec.js` (the receipt, a replay with other terms, two first hires at once).

### 3.7 Queues, mechanisms and reuse (M7, M8, M9)

- **Deliveries (M7).** `EmploymentOffer` holds a delivery in five columns: `letterSendStatus` (text: sent, queued,
  failed), `letterSendDate`, `letterSentTo`, `letterEmailMessageId`, `letterSendError`; `ApplicationInterview` holds
  three (`invitationSendStatus`, `invitationSendDate`, `invitationSendError`). Both are a message to an outside
  person on a channel with an outcome: `MessageDelivery` rows, as the party read found for quote and registration
  notices. Not checked: whether the sends already go through the message services and only copy the outcome.
- **Import staging (M8).** Dropped for this domain. The two batches are not runs of a mapping:

  | | `AttendanceImport` + rows | `PayrollExchangeBatch` + rows | `EtlRun` + `EtlRunError` |
  |---|---|---|---|
  | What a row is | Every line of the file, resolved (worker to employment, time to an instant, a source key) with an outcome `ready`, `known`, `duplicate` or refused, and the punch it made | Every line or generated row, resolved, with amounts and the input or record it made | Only the rows with an error, as JSON |
  | Steps | Previewed, then imported by a user who may not be importing their own time (`hr/Attendance.js:1334-1353`) | Previewed, reconciled against the sender's totals at a revision, executed; three kinds (export, history, results), each row in its own transaction (`hr/PayrollExchange.js:1-16`) | One run with counts, resumable by row number |
  | Header facts | Employer, zone, worker id kind, the column mapping | Kind, group, period, cutover day, expected count and totals, file hash, manifest, the run it made, who reconciled and who executed | The mapping, the user, the job |

  An `EtlRun` with a domain extension would hold neither the resolved rows nor the preview and reconcile steps; the
  only shared part is five count fields. What the two do share is each other: a header with a status and counts, and
  rows keyed `[header, rowSeqId]` with `lineNumber`, `workerText`, `partyId`, `partyRelationshipId`, `sourceKey`,
  `outcome`, `reasonCode`, `message`. If the model wants one staging form, it is this one (a `RecordImport` with
  `RecordImportRow` and a domain extension per row), which `AudienceImport` and `StatementImport` could be read
  against; that is a design for the framework read, not a merge to do here.
- **Attempt counters (M8, Q8).** `KioskAttempt` is not a counter: it is a row per refused proof with a device, a
  badge and a reason code, written in its own transaction (`hr/KioskIdentity.js:468`), counted by query for a badge's
  wrong PINs of a day (`:312`) and a device's burst (`:477`), and pruned after 90 days by a job
  (`data/15-seed-initial/People.xml:108-110`). The count by badge and day could be a bucket of the one counter; the
  rows are also the record HR reads when a device is refused, which a bucket does not keep. It stays; `reasonCode` is
  already named as a code.
- **Tokens (M8).** `KioskBadge.tokenHash` (unique), `pinHash`, `oneTimePinHash`: a credential with state of its own
  (issued, printed, revoked, disabled, locked). Stays; the names are already `*Hash`.
- **Working hours (M9).** Three models answer "when is this open":

  | | Rows | Holidays | Read by |
  |---|---|---|---|
  | `WorkingSchedule` + `WorkingScheduleLine` (people) | Weekly intervals by ISO day, `HH:mm` local in the schedule's zone, dated lines, a break | `holidayCategoryId`: a `WorkEffortCategory` of type `WcatHoliday` whose events are the holidays (`hr/Schedules.js:16`, `:189`, `:708`) | People only: `hr/Schedules.js`, `hr/Shifts.js`, `hr/Attendance.js`, `hr/People.js`, and a person's capacity for resource planning (`ent/EmploymentEntities.xml:265-267`) |
  | `CommsSchedule` + `CommsScheduleRule` (framework, calls) | Weekly rules by day, `HH:mm`, plus dated rules and yearly repeats in the same table | Rules of the schedule itself | Call handling |
  | `Calendar` (work) | Not hours: a named collection of events | | A plant's and a work center's `calendarId` (`entity/work/ProductionEntities.xml:423`, `:849`); a maintenance term's `holidayCategoryId` (`entity/work/EstimateAndMaintenanceAndMethodAndTimeEntities.xml:263`) |

  `WorkingSchedule` is the fullest (dated lines, breaks, night shifts, a holiday calendar that is itself a calendar
  of events). The framework's cannot depend on Mantle, so the two stay apart; inside Mantle, the plant and work
  center calendars are the candidates to become a `workingScheduleId`, which is the work read's call. The holiday
  calendar as a `WorkEffortCategory` is already shared between people and maintenance.
- **Status flow, tags, holds, consent.** None in this domain beyond the lifecycles of
  [6.5](#65-lifecycle-or-classification).

## 4. Parallel legacy and new models (M10)

The first pass lists three areas here. Read in the code, one is parallel (the pay calculation and its results), one
is a history list (leave), and one is not parallel at all (employment).

### 4.1 Payroll

Two calculations exist. The legacy one is `hr/PayrollServices.xml` (1,432 lines, the port of Mantle's):
`process#TimePeriodPay` and its helpers compute each employment's pay for a `TimePeriod` from salary, time entries
and `PayrollAdjustment` rows, write `EmploymentPayHistory` and `EmploymentPayDetail`, and make payroll invoices and
payments. The new one is the People payroll (`hr/PayrollRuns.js` and eleven more modules): components and structures,
a run per group and period, payslips, obligations handed to accounting. Each says of the other "the legacy payroll
services and PayrollAdjustment rows are not read" (`hr/PayrollRuns.js:12`, `hr/PayInputs.js:23`,
`hr/PayrollRunServices.xml:21`).

| Legacy entity | Written by | Read by | Does the new side read it | Proposed state |
|---|---|---|---|---|
| `EmploymentSalary` | New: `hr/PayrollAssignments.js:146-168` (a salary, a pay change applied), `hr/EmploymentServices.xml` `create#EmploymentSalary` | New: the run (`hr/PayrollRuns.js:531-534`), compensation (`hr/PayrollAssignments.js:430`), the pay change's revision (`hr/Approvals.js:166`). Legacy: `hr/PayrollServices.xml:612` | Yes, it is the new side's salary ("EmploymentSalary stays the salary and RateAmount the hourly rate", `hr/PayrollAssignments.js:10`) | **Still the record.** Key to `employmentSalaryId` (2.2). |
| `RateAmount` | `hr/RateServices.xml`, Marble `HumanRes/EditRateAmounts.xml`, `mr-boss/service/ironstone/projects/BillingServices.xml` (named there; writers were not told from readers) | New: the run reads the person's `RaprVendor` rates with no project (`hr/PayrollRuns.js:536-540`), `hr/PayrollAssignments.js:329`. Time entries (four relationships from `TimeEntry`), `hr/CostingRates.js` | Yes | **Still the record.** No change. |
| `PayGrade`, `PayGradeSalary` | New: `hr/PayrollSetup.js:229-276`; BOSS `People/Staffing/PayGrades.xml` | `hr/PayrollAssignments.js:267-270`, `hr/Positions.js:86`, `:445` | Yes | **Still the record.** `PayGradeSalary` key to `payGradeSalaryId`. |
| `EmploymentBenefit`, `BenefitType` | New: `hr/PayrollAssignments.js:934-985` | `:1216`; `mr-boss/service/ironstone/people/People.js` | Yes, as a list on the compensation screen; no calculation uses it | **Still the record**, though nothing computes from it: a benefit's cost reaches a payslip only if someone makes a component for it. Key to `employmentBenefitId` (2.1). |
| `EmploymentPayHistory`, `EmploymentPayDetail` | Legacy: `hr/PayrollServices.xml:528-538` (and deleted by `reopen#PayrollPeriod`, `:217-221`). New: the history import of a former system's pay records creates `EmploymentPayHistory` with `internalPayroll` N (`hr/PayrollExchange.js:1047`) | Legacy documents (`hr/PayrollDocumentServices.xml:133`, `:151`). New, read only: the payslip list and the person's own historical slip (`hr/PayrollResults.js:374`, `:767`; `mr-boss/screen/Shared/PeopleMyPayslip.xml:24`) | Yes, read only: "the legacy pay history ... is read only, by its own key" (`hr/PayrollResults.js:20`) | **History**, and the record of pay from before People's payroll, which a new deployment also fills by import. It stays in the model; key to `employmentPayHistoryId` (2.2). |
| `PayrollAdjustment`, `PayrollAdjustmentDetail`, `PayrollAdjustmentExempt`, `PayrollAdjustmentFedStts`, `PayrollAdjustmentStateStts` | `hr/PayrollServices.xml:1293-1400` (`create#`, `update#`, `delete#PayrollAdjustmentAndDetail`, the workers' compensation and garnishment services), called by one test file and no screen; seed data: 19 adjustments in `data/20-install/PayrollTaxes.xml` | The legacy calculation (`hr/PayrollServices.xml:842-1290`); `EmploymentPayDetail.payrollAdjustmentId`; `InvoiceItem` has a `one` relationship to it (`entity/account/InvoiceEntities.xml:406`) | No | See below. |
| `PayrollAdjCalcService` | Nothing (no data row, no create) | `hr/PayrollServices.xml:867` | No | With the calculation. |
| `PayrollAllowance`, `PayrollStdDeduction`, `PayrollGarnishMinWage` | Seed data only: 21, 12 and 4 rows of United States tax tables in `data/20-install/PayrollTaxes.xml` | `hr/PayrollServices.xml:901-906`, `:1199`, `:1220`, `:1273` | No | With the calculation. |
| `Employee` (the person's tax name, status and allowances) | Nothing but two tests (`test/humanres/PayrollServices.spec.js:34`) | `hr/PayrollServices.xml:345`, `:586`; `hr/PayrollDocumentServices.xml:47`, `:219` | No: the new side keeps tax facts in `PayrollTaxProfile.profileValues`, encrypted | With the calculation. |
| `WorkTypeRiskClass` | Nothing | `service/mantle/work/TimeServices.xml:1213` (a time entry's workers' compensation class) | No | With the calculation. |
| `WorkTypeGlOverride`, `UnemploymentClaim`, `PayrollAdjCalcParameter` | Nothing | Nothing | | Unused ([5](#5-unused-entities)). |

What uses the legacy calculation in MR Moqui: no screen (no file under `mr-boss`, `mr-marble` or `mr-pass` calls a
`PayrollServices` service; Marble's `HumanRes` screens are a dashboard, rate amounts and expense claims, and no
screen of any component under `../moqui/runtime/component` names `PayrollServices` or `PayrollAdjustment` either);
one seeded job, `ProcessTimePeriodPay`, with no schedule
(`data/15-seed-initial/ServicesAndJobs.xml:62-63`); two spec files (`test/humanres/PayrollServices.spec.js`,
`PayrollAdjustments.spec.js`); and `hr/PayrollDocumentServices.xml` (1,646 lines: the pay stub and the tax statement
of legacy pay records), whose callers were not traced.

What the new payroll does not have that the legacy one does: tax tables. The only `PayrollLocalization` row is
`PlzDemonstration` (`ent/PayrollEntities.xml:289`); a real localization is a service an add-on registers. The legacy
calculation is the only code in the product that withholds United States federal and state tax, with its allowances,
standard deductions and garnishment limits as data.

**R13.** Keep the legacy pay calculation, dependencies, service and seed data until a real localization
replaces it. A history-only import would leave an existing installation unable to run the next period.
Keep `EmploymentPayHistory` and the references from pay detail. Review retirement with the localization.

### 4.2 Leave and benefits

| Legacy entity | Written by | Read by | Does the new side read it | Proposed state |
|---|---|---|---|---|
| `EmploymentLeave` | Nothing in MR Moqui; no Java service wrote it (only `PayrollServices`, `PositionServices` and `TimeServices` of `mantle-usl` name any entity of this set, searched) | `hr/Leave.js:1355`: the employment's rows, "labelled historical and counted in no balance" (`:1303`; `hr/LeaveServices.xml:404`) | Yes, as a list | **History only.** A Java row has a type, a reason, dates, an approved flag and an approver party: enough for an approved `LeaveRequest` with a segment, but no policy, no unit and no ledger entry, and a converted row would count against a balance that never held it. Kept as it is, with `employmentLeaveId` for a key (#9). |
| `EmploymentBenefit`, `BenefitType` | 4.1 | | | Still the record. |

The new leave model (`LeavePolicy`, `LeaveAccrualRule`, `LeavePolicyAssignment`, `LeaveAllocation`,
`LeaveLedgerEntry`, `LeaveRequest`, `LeaveRequestSegment`, `LeaveBlockedInterval`) has no legacy counterpart that
anything wrote. Not a parallel model.

### 4.3 Employment

| Legacy entity | Written by | Read by | Relation to the new entities | Proposed state |
|---|---|---|---|---|
| `Employment [partyRelationshipId]` | `hr/EmploymentServices.xml:132`, `:207`, `:230`; `hr/Employment.js` (hire, separation) | Twelve `hr/` modules, the record registry (`service/mantle/party/RecordLinkTypes.js:29`), `Invoice`, `Payment` and `TaxStatement` (a `one` relationship each) | It is the identity every new entity carries as `partyRelationshipId`: "the payroll identity (the employment) is not split" (`ent/EmploymentEntities.xml:245`) | **Still the record.** Its legacy tax fields (`taxFederalAllowances`, `taxStateAllowances`, `taxFormId`, `taxClassificationEnumId`, `taxWorkContactMechId`) go with 4.1's decision. |
| `EmplPosition` | `hr/Positions.js`, `hr/PositionServices.xml` | The same, approvals (`PakPosition`), offers, openings | The seat a `JobOpeningPosition`, an `EmploymentOffer` and an `EmploymentAssignment` name | **Still the record.** |
| `EmplPositionParty` | `hr/Positions.js:595`, `:624`, as the projection of an assignment (`ent/EmploymentEntities.xml:248-249`) | 2.1 | Kept in step with `EmploymentAssignment.emplPositionId` in the same transaction | **Still the record**, a projection. Two entities hold "who holds this seat when": the assignment and this row. The readers outside People read this one (`service/mantle/work/ProductionShopFloor.js:1147`), so it cannot simply go; the model should say which is the source (the assignment) so nothing else writes the projection. |
| `EmplPositionClass`, `EmplPositionClassWorkType`, `EmplPositionClassSkill` | `hr/Positions.js` | People, time entries, costing | Job classes of the new position screens | **Still the record.** |
| `EmploymentApplication` | `hr/Recruiting.js` | BOSS's applicant screens, the record registry | Extended with eight fields for recruiting (`ent/EmploymentAndPayrollExtensions.xml:17-34`); `JobOpening`, `ApplicationInterview` and `EmploymentOffer` hang from it | **Still the record.** Its legacy `approverPartyId` is not read by the new code (no match outside the party-id map at `party/ContactBookServices.xml:1176`). |
| `Employee [partyId]` | 4.1 | | None | With the legacy calculation. |

`EmploymentAssignment`, `EmploymentChange`, `EmploymentDraft`, `EmploymentLetter`, `JobOpening`, `EmploymentOffer`
are additions to the legacy model, not a second one. The first pass's "legacy Employment keyed by
partyRelationshipId against the new EmploymentAssignment" is an entity and its dated child.

## 5. Unused entities

Searched: every `.xml`, `.js`, `.qvue`, `.json`, `.ftl`, `.rs`, `.groovy` and `.csv` under `runtime/components/addon`,
`runtime/components/base` and `crates`, by the entity's name as a word, entity definitions left out; and
`../moqui/runtime/component` for the same names outside entity definitions.

The first pass's list has none in this domain's packages. `AgreementItemEmployment` (the party domain's, with a
relationship to `Employment`) is the party read's.

Legacy entities of this domain that nothing writes, for the user's one list (R2):

| Entity | Named in | Writes | Reads |
|---|---|---|---|
| `EmplPositionResponsibility` | Nowhere, here or in Moqui Java's services and data | None | None |
| `EmplClassResponsibility` | Nowhere | None | None |
| `EmplPositionClassDimension` | Nowhere | None | None |
| `PayrollAdjCalcParameter` | Nowhere (the legacy calculation reads `PayrollAdjCalcService` and never its parameters) | None | None |
| `UnemploymentClaim` | Nowhere | None | None |
| `WorkTypeGlOverride` | Only a map of party id fields (`party/ContactBookServices.xml:1175-1181`) | None | None |
| `EmplPositionClassParty` | `hr/PositionServices.xml:38`, `service/mantle/work/TimeServices.xml:182`, the same map | None: no service, screen or data file creates a row | Two: the classes a person may be given on a time entry |
| `PayrollAdjCalcService` | `hr/PayrollServices.xml:867` | None: no data row | The legacy calculation |
| `WorkTypeRiskClass` | `service/mantle/work/TimeServices.xml:1213`; view `WorkTypeRiskClassAndDetail` | None | One |
| `Employee` | The legacy calculation and its documents | Two tests | 4.1 |
| `EmploymentLeave` | `hr/Leave.js:1355` | None | One, as history (4.2) |

Apply [the legacy list](Unwritten-Legacy.md). Keep `WorkTypeGlOverride` and the payroll dependencies.
Keep `EmplPositionClassParty` for the time-entry lookup (`work/TimeServices.xml:138–186`).

Views that go with them: `PayrollAdjustmentAndDetail`, `WageAndTaxStatementFromDetail`, `WorkTypeRiskClassAndDetail`,
`TimeEntryRiskClass`, `EmplPositionClassPartyClass`, `EmplPositionClassPartyDetail`
(`ent/EmploymentAndPositionViews.xml:86-167`); who reads each was not checked.

## 6. Fields

### 6.1 The organization and the scope columns (D1, Q7)

No transactional header of this domain lacks its organization. The new entities carry `organizationPartyId`; the
port added it to `EmplPosition` (which had it), `PayGrade`, `RateAmount` and `EmploymentApplication`; the legacy
children of an employment (`EmploymentSalary`, `EmploymentPayHistory`, `EmploymentBenefit`, `EmploymentLeave`) find
it through `Employment.partyRelationshipId` to `PartyRelationship.toPartyId`, which is how the ETL would fill a copy
if one were wanted. Outside the rule on purpose: what belongs to the person, not to an employer (`PartySkill`,
`PartySkillEvaluation`, `PartyQualification`, `PartyResume`, `Employee`).

The scope set (`partyRelationshipId`, `partyId`, `organizationPartyId`, on 24 entities; `departmentPartyId` as well
on eight):

| Question | Finding |
|---|---|
| Who has the full set | `PersonTraining`, `PerformanceReview`, `PersonGoal`, `AttendancePunch`, `AttendanceDay`, `AttendanceCorrection`, `KioskBadge`, `EmploymentChecklist`, `EmploymentAssignment`, `EmploymentChange`, `EmploymentLetter`, `ExpenseClaim`, `EmployeeAdvance`, `LeavePolicyAssignment`, `LeaveAllocation`, `LeaveLedgerEntry`, `LeaveRequest`, `PayrollAssignment`, `PayrollTaxProfile`, `PayrollInput`, `Payslip`, `PayrollObligation`, `PayrollRecovery`, `ShiftAssignment`. Children without it, by their parent: `PayrollRunEmployment` (no `organizationPartyId`; its run has it), `PayrollRunResult`, `PayslipItem`, the import rows. |
| What they are for | Not row filters: no `EntityFilter` in any data file names a `mantle.humanres` entity (searched `mr-mantle/data`, `mr-boss/data`, `mr-marble/data`; the only filter set that mentions payroll hides payroll-origin invoices, payments and transactions from data sheets, `data/10-seed/Accounting.xml:312-319`). People's scope is checked in service code with authorization off (`hr/Employment.js:5`): the caller's employers from `people.scopeOf()` (`hr/People.js:261`) compared with the row's `organizationPartyId` (`hr/PayrollAssignments.js:128`, `hr/PayrollRuns.js:173`, `hr/Approvals.js:1612`). The columns serve those checks, the indexes of the lists by person and by employer (`EMPL_ASSGN_PARTY`, `EXP_CLAIM_ORG`, `EMP_ADV_ORG`), and "for the reads by person and employer" (`ent/EmploymentEntities.xml:250-251`). |
| Are they set once | `partyRelationshipId`, `partyId` and `organizationPartyId` are the employment's own and cannot change: a person at another employer is another employment. No update of them on an existing row was seen in the files read; a search of every update was not done. |
| The department | It is not the employment's department now but the department when the row was made, and the definitions say so: "the employment's department on the day, which approval routing reads" (`ent/AttendanceEntities.xml:133`), "on the first day" (`ent/LeaveEntities.xml:233`), "when the review started" (`ent/AbilityEntities.xml:450`), "on the day it was made" (`ent/Approval...Entities.xml:269-270`). Set from the assignment in effect at that time (`hr/Attendance.js:939`, `hr/Expense.js:311`, `:1285`, `hr/Training.js:879`, `hr/Reviews.js:586`) and passed to the approval request (`hr/Leave.js:2098`, `hr/Expense.js:589`). A transfer does not rewrite it. |
| A cost of the copies | The map of party id fields at `party/ContactBookServices.xml:1175-1181` is the reference check of `delete#Contact`: it decides whether a contact's party is removed or only disabled. It lists eleven legacy `mantle.humanres` entities and none of the new ones, so the 24 `partyId` copies here do not hold a party back. Add them. The party merge (`party/DuplicateServices.xml`) names none of them either. |

The rule to state: the three employment columns are copied when the row is made and never changed (the lint can
check that no update names them); `departmentPartyId` on a transaction is "the department at the time" and is named
so in the rule, since it is the one scope column whose source moves. On `EmploymentAssignment` and `EmploymentChange`
the department is the row's own fact, not a copy.

### 6.2 Lists of ids in text (D2)

| Field | Type | Read by | Replaced by |
|---|---|---|---|
| `ExpenseClaim.changedByUserIds` | `text-long` | Split, joined with `createdByUserId`, mapped to parties: who may not decide the claim (`hr/Approvals.js:266-282`); appended at `hr/Expense.js:169-171` | `ApprovalContributor` (3.5) |
| `PayrollInput.changedByUserIds` | `text-medium`: the list is cut at 255 characters | `hr/Approvals.js:536-548`; appended at `hr/PayInputs.js:1452-1454` | `ApprovalContributor` |
| `PayrollComponentTerm.draftedByUserIds`, `PayrollStructure.draftedByUserIds` | `text-long` | `hr/Approvals.js:464-479`; appended at `hr/PayrollConfiguration.js:115-116`, `:546`, `:702`, `:1353` | `ApprovalContributor` |
| `PayrollRun.preparedByUserIds` | `text-long` | `hr/Approvals.js:582-592`; appended at `hr/PayrollRuns.js:177-181`, `:403` | `ApprovalContributor` |
| `PayrollAssignment.electedComponentIds` | `text-medium`: six ids of forty | Split in the run and on the assignment screens (`hr/PayrollRuns.js:645`, `hr/PayrollAssignments.js:490`, `:614`, `:677`, `:1278`); written at `:836` | `PayrollAssignmentComponent [payrollAssignmentId, payrollComponentId]`. A component id in text is invisible to "which assignments elect this component", which ending a component has to ask. Built (December 16): written by `assign#PayStructure` with the assignment (which is ended, never changed), read by the run's lines (`hr/PayrollRuns.js` `linesIn`) and the assignment views; the service parameter `electedComponentIds` is unchanged. |
| `PayrollComponentTerm.dependencyCodes` | `text-medium` | The codes of the components the formula reads, computed when the term is stored; split in the run (`hr/PayrollRuns.js:884`, `:916`) | Codes, not ids, and derived from the formula: may stay, as `text-long` (a formula that reads twenty components passes 255). |
| `PayrollComponentTerm.inputNames` | `text-medium` | The declared inputs (`hr/PayrollRuns.js:915`, `:1096`) | Names the code owns; may stay, as `text-long`. |
| `AttendanceDay.flagsText` | `text-medium` | `MISSING_OUT`, `MISSING_IN`, `REPEATED` (`ent/AttendanceEntities.xml:105`) | A closed set of codes on a derived row: stays. |
| `PayrollLocalization.supportedOutputs` | `text-medium` | Not read | Not checked. |

### 6.3 JSON and structured text (D3)

| Field | Type now | Holds | Proposal |
|---|---|---|---|
| `PayrollAssignment.inputValues` | `text-long` | A JSON object of input name to value (`hr/PayrollAssignments.js:489`, `:835`; `hr/PayrollRuns.js:871`) | `inputValuesJson`, `text-very-long`. No record ids inside. |
| `PayrollStructureComponent.parameterValues` | `text-long` | The same shape for a structure's line (`hr/PayrollConfiguration.js:1132`, `hr/PayrollRuns.js:883`) | `parameterValuesJson`, `text-very-long`. |
| `PayrollComponentExample.inputValues` | `text-long` | An example's values | `inputValuesJson`, `text-very-long`. |
| `PayrollTaxProfile.profileValues` | `text-long`, encrypted | The JSON object of the localization's declared fields; "a tax number may be one of them" (`ent/PayrollEntities.xml:381`) | `profileValuesJson`, `text-very-long`, still encrypted. It cannot be rows without encrypting each value; the localization's `PayrollLocalizationField` rows are its documented shape. Leave as one encrypted object. |
| `AttendanceImport.mappingJson` | `text-medium` | The columns read (`hr/Attendance.js:1249`): five names | `text-very-long`. Five column names fit 255 today; the type is the rule's. |
| `EmploymentDraft.draftJson` | `text-very-long` | A wizard's parameters, owned by one user, discarded when the hire is made (`ent/EmploymentEntities.xml:394-400`) | Stays. It holds ids (a department, a position, a manager): a party merge would miss them. Acceptable for a draft "never read by another user, an export or a search"; say so in the rule's exceptions. |
| `PayrollExchangeBatch.manifestJson` | `text-very-long` | The export's manifest (rows, employees, totals, the file's hash) | Stays: a signed-off document. |
| `PayrollLocalization.requiredSetup`, `PayrollLocalizationField.optionValues` | `text-long` | Text a localization declares ("value = label", one a line) | Stay: registration text, not JSON. |
| `PayrollRunEmployment.splitText`, `Payslip.splitText` | `text-long` | "How the period was split and prorated" | Not read: text or structure was not checked. |

### 6.4 Derived values on an edited row (D4)

| Value | Written by | Kind | Proposal |
|---|---|---|---|
| `AttendanceDay` (`firstInDate`, `lastOutDate`, `punchCount`, `punchedMinutes`, `workedMinutes`, `flagsText`) | Made on the first punch of a day (`hr/Attendance.js:245-248`) and recomputed from the punches (`refreshDay`, `:290-295`) | The whole entity is the summary of its punches, one a day by a unique index. It also holds what a person changes: `statusEnumId` and the correction applied (`:956`, `:1031`, `:1054`) | It is already the companion (of an employment's day). Keep; state that `workedMinutes` is the punches' until a correction sets it. |
| `KioskBadge.failedCount`, `lockedUntilDate`, `lockCount`, `lastUsedDate`, `lastDeviceId` | Each proof at a kiosk (`hr/KioskIdentity.js:318-323`) | Counters and "last used" stamps on the credential row, whose other fields are issue, revoke and PIN facts | A companion `KioskBadgeState [kioskBadgeId]`, the form the first pass proposes for credentials. Each refused PIN writes the badge row today. |
| `KioskDeviceNotice` | `hr/KioskIdentity.js:558-560` | Already a companion (2.4) | Keep. |
| `PartySkill.skillLevel`, `sourceEnumId`, `partySkillEvaluationId`, `evaluatedDate` (three added by the port) | The evaluation services | The current level, copied from the latest `PartySkillEvaluation` | Keep: the legacy row is the summary, the evaluations are the facts. |
| Counts on `AttendanceImport` and `PayrollExchangeBatch`; amounts on `PayrollRunEmployment`, `Payslip`, `PayslipItem` | At preview, calculation and finalization | Frozen with the document | Keep. |
| `LeaveRequest.chargedAmount`, `consumptionEntryId`, `reversalEntryId`; `LeaveAllocation.leaveLedgerEntryId` | The leave services | Links to the ledger entry the row made | Keep: a balance is never stored, it is the ledger's sum. |
| `ExpenseClaim.changedDate` | Every change of the claim or its lines | A hand-kept "last changed". The claim kind has no revision hook, so its approval is bound to the claim row's `lastUpdatedStamp` (`hr/Approvals.js:637-642`); writing this field is what moves that stamp when only a line changed | With a hook that computes the revision over the claim and its lines, the field can go (D6). |

### 6.5 Lifecycle or classification

| Field | Values | Lifecycle or class | Proposal |
|---|---|---|---|
| `ExpenseClaim.statusEnumId` | draft, waiting, returned, approved, refused, cancelled (audit-logged) | Lifecycle | `statusId` to a `StatusItem`, with its transitions as a flow. |
| `EmployeeAdvance.statusEnumId` | waiting, approved, refused, withdrawn | Lifecycle | `statusId` |
| `LeaveRequest.statusEnumId` | waiting, approved, refused, withdrawn, cancellation asked, cancelled (`hr/Approvals.js:207`) | Lifecycle | `statusId` |
| `AttendanceCorrection.statusEnumId`, `AttendanceDay.statusEnumId` | waiting, approved, refused, withdrawn; recorded, correction asked, corrected (`hr/Attendance.js:956`) | Lifecycle | `statusId` |
| `AttendanceImport.statusEnumId` | previewed, imported | Lifecycle | `statusId` (`PayrollExchangeBatch` has `statusId` for the same two steps) |
| `PersonTraining.statusEnumId` | waiting, enrolled, completed, refused, withdrawn, session cancelled (`ent/AbilityEntities.xml:316-322`) | Lifecycle | `statusId` |
| `ReviewCycle.statusEnumId`, `PerformanceReview.statusEnumId`, `PerformanceReviewStep.statusEnumId` | `PrvReleased`, `PrvAcknowledged` and others (`party/CommunicationServices.xml:3328`) | Lifecycle | `statusId` |
| `ShiftAssignment.statusEnumId` | draft, published, removed (`ent/RecruitmentAndScheduleEntities.xml:349-352`) | Lifecycle | `statusId` |
| `PartyQualification.verificationStatusId` | a `StatusItem` already (`ent/AbilityEntities.xml:127`) | Lifecycle | Keep; a second status is right to name. |
| `EmploymentAssignment.stateEnumId` | working, on a leave of absence | Classification: a row has one value for its life, and a change of it is a new assignment (`ent/EmploymentEntities.xml:244`) | An enumeration, named for what it is: `assignmentKindEnumId`. |
| `PersonTrainingResult.resultEnumId`, `PersonGoal.outcomeEnumId`, `PerformanceReview.ratingEnumId` | passed, failed; an outcome; a rating | Classification | Keep. |
| `AttendanceImportRow.outcome`, `PayrollExchangeRow.outcome` | `ready`, `known`, `duplicate`, `refused` (`hr/PayrollExchange.js:322-413`) | A code the code owns | `outcomeCode`; `reasonCode` beside it is already named. |
| `EmploymentDraft.draftKind` | `hire`, `change` | A code | `draftKindCode` |
| `EmploymentDraft.changeKind` | `transfer`, `manager`, `leave`, `return`, `separation` | The words of `EmploymentChangeKind` (`EckTransfer` and the rest), which the change itself holds as `changeKindEnumId` | `changeKindEnumId`: one vocabulary. |
| `AttendanceImport.workerIdKind` | `partyId`, People's person id, `workEmail` | A code | `workerIdKindCode` |
| `PayrollRunResult.localizationParty`, `PayslipItem.localizationParty` | `employee`, `employer` | A code | `localizationPartyCode`, or the legacy model's `isEmployerPaid` (`EmploymentPayDetail`). |
| `PayrollInputSource.sourcePart` | hours, pieces, a day | A code | `recordPartCode` (3.3) |
| `EmploymentOffer.letterSendStatus`, `ApplicationInterview.invitationSendStatus` | sent, queued, failed | A delivery's state | 3.7: a `MessageDelivery`. |
| The statuses already `statusId` | `PeopleApproval`, `EmploymentChange`, `EmploymentApplication`, `EmplPosition`, `JobOpening`, `EmploymentOffer`, `PayrollComponentTerm`, `PayrollStructure`, `PayrollStructureComponent`, `PayrollInput`, `PayrollRun`, `PayrollRunEmployment`, `Payslip`, `PayrollExchangeBatch` | Lifecycle | In the form. |

So the domain is split by when a module was written, not by meaning: payroll, employment and recruiting use
`StatusItem`, and time, expenses, training and reviews use an enumeration. Eleven entities move.

### 6.6 Day against date

Named `*Day` and typed `date` already (the form Q9 chose): `LeaveRequest.fromDay`, `thruDay`;
`LeaveRequestSegment.fromDay`, `thruDay`; `LeaveBlockedInterval.fromDay`, `thruDay`; `LeaveAllocation.periodFromDay`,
`periodThruDay`, `expiryDay`; `LeaveLedgerEntry.periodFromDay`, `periodThruDay`.

Typed `date` under a `*Date` name, in new entities, to rename: `PartyResume.fromDate`, `thruDate` (the only new
`fromDate` here that is a date); `ReviewCycle.periodFromDate`, `periodThruDate`, `selfDueDate`, `managerDueDate`;
`PerformanceReviewStep.dueDate`; `AttendanceDay.attendanceDate`, `AttendanceCorrection.attendanceDate`;
`ShiftAssignment.shiftDate`; `EmployeeAdvance.requiredDate`, `expectedSettlementDate`;
`PayrollGroup.firstPeriodFromDate`; `PayrollGroupPeriod.payDate`, `PayrollRun.payDate`, `Payslip.payDate`,
`PayrollExchangeRow.payDate`; `PayrollInput.inputDate`; `PayrollExchangeBatch.cutoverDate`. Legacy and kept:
`EmploymentLeave.fromDate`, `thruDate`; `EmploymentPayHistory.payDate`, `EmploymentPayDetail.payDate`.
`WorkEffortAllocation.fromDate` is the work domain's. `payDate` is the one to weigh: thirteen `hr/` files name it and
the legacy entity keeps the name, so `payDay` on the new entities would sit beside `payDate` on the old. Built (December 16): every
field of the second list is named `*Day` on its entity (`PartyResume.fromDay`, `thruDay`; `ReviewCycle.periodFromDay`,
`periodThruDay`, `selfDueDay`, `managerDueDay`; `PerformanceReviewStep.dueDay`; `attendanceDay`; `shiftDay`;
`EmployeeAdvance.requiredDay`, `expectedSettlementDay`; `PayrollGroup.firstPeriodFromDay`; the four `payDay`s;
`PayrollInput.inputDay`; `PayrollExchangeBatch.cutoverDay`), while the services' parameters and answers keep their `*Date`
names.

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `EmploymentSalary [partyRelationshipId, fromDate]` | `EmploymentSalary [employmentSalaryId]` | A generated id; fields copied. Nothing refers to a row. |
| `PayGradeSalary [payGradeId, fromDate]` | `PayGradeSalary [payGradeSalaryId]` | The same. |
| `EmploymentPayHistory [partyRelationshipId, payDate]` | `EmploymentPayHistory [employmentPayHistoryId]` | A generated id, kept in a map for the details. |
| `EmploymentPayDetail [employmentPayDetailId]` | the same key, with `employmentPayHistoryId` | The id looked up by the detail's `[partyRelationshipId, payDate]`; the two fields stay. |
| `EmplPositionParty [emplPositionId, partyId, roleTypeId, fromDate]` | `EmplPositionParty [emplPositionPartyId]` | A generated id; every period kept as a row. |
| `EmploymentBenefit [partyRelationshipId, benefitTypeId, fromDate]` | `EmploymentBenefit [employmentBenefitId]` | A generated id; every period kept. |
| `EmplPositionClassSkill [emplPositionClassId, skillTypeEnumId]` | `EmplPositionClassSkill [emplPositionClassSkillId]` | A generated id; `fromDate` empty (in effect from the start), the new fields empty. The port's interim key with `fromDate` never reached a release. |
| `EmploymentLeave [partyRelationshipId, fromDate]` | `EmploymentLeave [employmentLeaveId]`, or left behind (4.2) | A generated id; fields copied. |
| `PayrollGarnishMinWage`, `PayrollAdjCalcParameter` | Sequenced ids | Preserve every period and remap dependent keys. |
| Legacy payroll calculation and dependents (§4.1), `WorkTypeGlOverride` | Retain | Copy compatible rows, preserving adjustment links on pay details and invoice items. |
| `EmplPositionClassParty` | `emplPositionClassPartyId` | Retain every interval for the time-entry date. |
| `EmplPositionResponsibility`, `EmplClassResponsibility`, `EmplPositionClassDimension`, `UnemploymentClaim` | Retired (R2) | Account for excluded rows. |
| Receipts on migrated invoices | M1 content key map | Resolve every existing line reference. Preserve missing and unverified evidence explicitly. |
| `Employment`, `EmplPosition`, `EmplPositionClass`, `EmplPositionClassWorkType`, `EmploymentApplication`, `PayGrade`, `RateAmount`, `BenefitType`, `PartySkill` | The same keys | One to one; the fields the port added are empty, and `organizationPartyId` on `PayGrade`, `RateAmount` and `EmploymentApplication` is filled where the ETL can tell it (a rate's party, an application's position), else left empty as "shared". |
| (new) `PeopleApproval*` | `ApprovalPolicy`, `Approval`, `ApprovalDecision` | No Java rows. |

Not in the map because nothing in Java had them: every entity of `.approval`, `.attendance`, `.checklist`,
`.expense`, `.leave`, `.payroll`, `.recruitment`, `.schedule`, and the new ones of `.ability` and `.employment`.

## 8. Size of the work

Re-estimate step snapshots, candidate refresh, historical grants, salary revisions and retained payroll periods.
The original file counts below measure references and include paths already fixed where noted.

| Change | Entities | Service and script files | Screens and templates | Data | Tests |
|---|---|---|---|---|---|
| Shared approvals, including steps and derived candidates | 3 out, 7 in, 5 list fields out | 27 Mantle files name `PeopleApproval` or its constants (26 pass `peopleApprovalId`); the engine is one module of 2,045 lines that becomes the general one | 7 BOSS files pass `peopleApprovalId`, among them `mr-boss/screen/People/Settings/ApprovalPolicies.xml` | 3 Mantle, 1 BOSS | 12 Mantle, 6 BOSS |
| Sequenced ids for `EmploymentSalary`, `PayGradeSalary` | 2 | 5 and 4 | 0 | 1 each (`mr-boss/data/demo/26People.xml`) | 19 and 1 |
| Sequenced id for `EmploymentPayHistory`, the link on `EmploymentPayDetail` | 2 | 5 and 4 | 1 | 0 | 7 and 3 |
| Sequenced ids for `EmplPositionParty`, `EmploymentBenefit`, `EmplPositionClassSkill` | 3 | 9, 2 and 4 | 0 | 1, 0 and 1 | 6, 1 and 1 |
| Five content entities into `RecordContent` | 5 | 5, 4, 4, 3 and 5, plus the three maps of the party read | 0 by name | 0 | 5 in all |
| `statusEnumId` to `statusId` on eleven entities | 11, with their enumerations reseeded as status items and flows | 17 `hr/` files name the field | 15 BOSS People files | the seed data of each | 23 |
| Lists and JSON (6.2, 6.3) | 8 fields; one join entity | `electedComponentIds`: 3 | 1 | 0 | 4 |
| Legacy payroll | Retained | Keep existing calculation | No removal | Keep tax tables | Preserve regression coverage |
| Operation keys and scoped receipts (F7) | 14 | Each create-by-key (3.6) | 0 | 0 | not counted |
| Day names (6.6) | 12 entities, 19 fields | `payDate` alone: 13 | not counted | not counted | not counted |

The approval model's cost outside People is in the other reads: the order read counts six entities and three
meanings of "step"; accounting sixteen columns on two documents and two legacy entities.

## 9. Corrections to the first pass

1. **M10, payroll, leave and employment are mostly not parallel models.** The new side writes `EmploymentSalary`,
   `PayGradeSalary` and `EmploymentBenefit`, reads `RateAmount`, and writes `EmploymentPayHistory` from the history
   import. Only the legacy calculation and its configuration are a second model, and the choice about them is a
   product question (United States withholding exists nowhere else) more than a model one (4.1).
2. **K1: the port's change of `EmplPositionClassSkill`'s key was deliberate** (the user's call of Nov 12, 2026, in
   the entity's description). K1 preserves the periods under a sequenced id.
3. **K1: `EmploymentPayHistory` is not the only target of a relationship that matters here**; what the date key
   costs is that the new history import must refuse a second pay record of a day (2.2).
4. **K3: `KioskDeviceNotice [deviceId]` is an extension**, not a shared key name.
5. **D1: no row filter uses People's scope columns.** The scope is service code. The columns are still right (the
   checks and the indexes need them), but the lint's "never updated" rule should treat `departmentPartyId` as "at the
   time", and the reference check of `delete#Contact` (`party/ContactBookServices.xml:1175-1181`) names none of the
   new copies.
6. **M2: `PerformanceNote` should not become a communication event.** Its rule is "the author alone, in no
   timeline, notice, search or export".
7. **M5: the count of forms.** People's one engine serves thirteen kinds over eleven entities; five text lists of
   user ids feed it, one of them (`PayrollInput.changedByUserIds`) in 255 characters. The engine stores no step and
   reads what waits for a user from notifications: "one list of what waits for a user" is a notification query
   today, and the model offers `ApprovalCandidate` to make it a row query.
8. **M6: People is the domain where the first pass's worry is real.** It has its own retry scheme, three types for
   one field, and one create-by-key that can race (`ExpenseClaim`).
9. **M8: the import batches are not `EtlRun` shapes** (3.7).
10. **M1: something does refer to a content row by id**: `ExpenseClaimItem.receiptContentId` to `InvoiceContent`.

**Decisions and proposals from this read**

| | Question | Proposal |
|---|---|---|
| P1 | Legacy calculation | R13 keeps it whole until localization. |
| P2 | The package of the approval model | `mantle.approval`, beside `mantle.record`. |
| P3 | Approval scope | R14 snapshots requested steps and rechecks current requirements before action. Keep valid decisions. |
| P4 | `ApprovalCandidate`: a derived index of who an approval waits on, or the notification query People uses | The entity, derived by the engine and rebuildable; it also lets a kind without notices be listed. It grants nothing (R14). |
| P5 | `PerformanceNote` outside Q3 | Stays an entity. |
| P6 | `EmploymentLeave` | Kept as history with a sequenced id. |
| P7 | `EmplPositionClassParty` | Keep its periods under sequenced ids for time entries. |
| P8 | People operation keys | Preserve existing guards during the move to R8. Retain business uniqueness beyond receipt expiry. |
| P9 | `payDate` to `payDay` on the new payroll entities while the legacy ones keep `payDate` | Rename; the legacy pair is history. Built (December 16) on `PayrollGroupPeriod`, `PayrollRun`, `Payslip` and `PayrollExchangeRow`; the payroll services' parameters, answers and the history file keep `payDate`. |
| P10 | `EmploymentChangePay` as an extension for the four salary fields of a change | Yes: they have their own read rule. |

Not checked, beside what the sections say: the BOSS and PASS People screens field by field (searched by name only);
`hr/PayrollDocumentServices.xml`'s callers; the data files' rows for repeated keys; `PayrollObligation` and
`PayrollRecovery` against accounting's invoices; `PayrollInputSource`'s readers; `hr/PeopleSettings.js`; the
recruiting entities beyond their keys and the offer's send fields; the views of
`ent/EmploymentAndPositionViews.xml`; whether the four "not checked" creates of 3.6 hold a lock.
