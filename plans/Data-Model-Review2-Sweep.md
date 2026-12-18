# Data model review 2: decided changes that were not built

Step 0 of [Data-Model-Review2](Data-Model-Review2.md): every change of the archived
[domain files](archive/data-model-review/README.md) compared with the entity definitions on 2026-12-18. Four readers made
the lists and a sample was checked by hand; counts of files are word matches, so upper bounds. Most of what the domain
files decided is built (about 600 changes checked). What follows is not, beyond the items already in the plan. No note
says these were dropped on purpose. Abbreviations: FC, FX, FM are Framework-Core, -Content and -Comms; the others are the
domain files by name.

**Decided by the user, 2026-12-18.** A: all of it. B: all of it. C: the fields the review's mechanical list names
([Mechanical](archive/data-model-review/Mechanical.md)): `*Hash`, `disabled`, `comments`; the rest keep their names. D and
E: kept as they are.

## A. Shape and meaning

Moves of facts, joins, keys, types that cut or misread data, and removals.

| Item | Source | Files |
|---|---|---|
| `CampaignSendPreparation`: a preparation with its own id, in place of `sendRevision` and the prepared fields | Marketing 234-248, decided | 9 |
| `CampaignSend.audienceJson` to rows `CampaignSendAudience`; today a list merge leaves the merged list's id in it | Marketing 626 | 2 |
| `ForumTag.allowedCategories` to `ForumTagCategory` | Marketing 617, D2 | 7 |
| `AgentMcpServer.allowedAgents`, `LlmApiClient.allowedAgents` to joins | FM 605 | 11 |
| Draft `methodPredecessorIds` to rows, as the released `RoutingOperationPredecessor`; `productionMethodRefs` to `ProductionRunMethod` (both in the plan) | Work 441, 451 | 9 |
| `BusinessDataset.fieldSeqIds`, `conditionSeqIds` to a join, or an id on the document's rows | FX 507 | 1 |
| Running state to companions (D4): `KioskBadgeState`, `PlanScheduleState`, `ServiceRouteState`, `ProductStoreFeedState` | People 926, Request 593-594, Product 511 | 2, 4, 3, 1 |
| `ProductFacility.lastCountDate` removed, read from the last posted count | Order 492, R36, decided | 2 |
| `CampaignSend.policyFromDate`, `MethodReleaseItem.previousFromDate`, `LlmModel.lastUpdatedByUserId`, `FeedbackFollowUp.updatedByUserId`, `CaseTransition.notifyCustomer`, `ServiceLevelTarget` dates removed | Marketing 109, Work 216, FM 176, Request 610, 388, 83 | 1 to 5 |
| `PlanningRun.facilitySetKey` to a hash, `facilitySetHash` | Request 574 | 1 |
| `WarehousePolicy`: an empty facility or product for "any", in place of `_NA_` | Order 75, 503 | 6 |
| `OrderHoldReason.sourceId` holds a payment id or a revision: a record pair and `startedRevision`; `SalesLeadIntake.sourceId` to `sourceKey` | Order 169-170 | 9, 3 |
| `ExternalAccessCapability`: `recordEntityName` beside its kind | Party 420 | 27 |
| `MessageDelivery.consentJson` to four fields; `MessageSuppression.sourceMessageDeliveryId` | Party 639, 423 | 3, 5 |
| Record pairs (M3) for the forum, public, campaign and automation sources | Marketing 321-329 | 3 to 12 |
| JSON still in a bounded column: payroll input, parameter and profile values, `PublicSite.theme`, `ForumPolicy.config`, `SmithyImportRun.options`, `SmithyMergeRequest.agreementDetail`, `FlowTarget.parameterContract`, the two counts, `AttentionProvider.countParameters` | D3, decided | 5 and more |
| `CommsScheduleRule` dates as `date` fields; paths of shares, trash and recent files, and the bounded code lists, to `text-long`; `LlmEndpoint.headersJson` encrypted; other wrong types (`exceptionCode`, `changedByUserId`, `routeId`, `usedCost`) | FM 551, 606-609, 620, 337, 694; FX 124, 509; Request 607; Product 536 | 1 to 3 each |
| Organization on the row: `ContactBook.ownerPartyId` renamed; added to `AgreementRelease`, `SalesQuoteResponse`, `CampaignRecipient`, `CampaignCost`, `AutomationSourceEvent` | Party 615-617, Order 385, Marketing 605 | 2 to 13 |
| Decision fields of `GitDeployment`, `GitPipelineRun`, `AgentApproval` | FX 312, FM 370 | 4 to 10 |
| Token entities `ForumOptOut`, `ForumReplyToken`, `MarketingTrackingToken` keyed by an id, the hash unique | Marketing 118, then "left" | 1 to 3 |
| Text in keys: `PublicSiteHost`, `SmithyPathRedirect`, `ForumLegacyUrl`, `ForumTagAlias`, `SmithyAgreementSignature`, `GeoPostalCodePlace` | Marketing 126-131, FC 130 | 17, 3, 1, 1, 2, 4 |
| `OrderContent.contentHash`, the decider on `WorkEffortFacility` and `WorkEffortAssetAssign` (nullable, so safe later) | Party 331, Work 279 | |
| Id fields with no relationship at all: about 340 in accounting, order and party by a rough parse, some of them codes; six framework entities | section 6, FM 683 | |

## B. Lifecycles on an enumeration or text

81 fields are a `statusEnumId` or `stateEnumId` today. Decided (Q9, section 6): a lifecycle is a `statusId` to a
`StatusItem` with a flow.

- **CI, decided (R32).** `GitPipelineRun`, `GitJobRun`, `GitDeployment.statusId` are `text-short` words; `GitJobStep` and
  `GitRunner` take a `statusCode`.
- **Framework.** `EdgeQueueItem`, `EdgeMailDelivery`, `InstanceAction`, `RecoveryAction` (text), `MonitorIncident`
  (text), `DeployedComponent` and its history (text), eight chat entities.
- **People.** Eleven entities (about 41 files).
- **Party and marketing.** `MessageDelivery` (24 files), `FormInvitation`, `FormSubmission`, `MessageDeliveryReport`.
- **Product, work, request.** `StoreRecurringContract`, `StoreRenewalOccurrence`, `ProductStoreFeedBuild`,
  `StoreItemFulfillment`, `WorkEffortCheck`, `ProductionCostEvent`, `MachineRuntimeEvent`, `EventRegistration`,
  `FeedbackFollowUp`, `CaseSlaEpisode`, `PlanningSuggestion`.

## C. Names only

| Rule | Left |
|---|---|
| `*Hash` for `*Digest` and `*Fingerprint`, and for `WorkEffortContent.contentChecksum` | 35 fields; `inputFingerprint` alone is named in 57 files |
| `disabled`, inverted, for `enabled` and `active` | 6 fields |
| `comments` for `note` and `comment` | about 14 fields |
| The retried-row field set, and lease names | 8 entities |
| One hash and one expiry name on tokens | 4 entities |
| `*Code` on a text class the code owns | about 70 fields (`kind`, `source`, `action`, `result`, `policyType`, `priceSource` and the like) |
| Others: `statusId` and date names, `*Bytes`, `databaseRef`, `GitRepository.repositoryKind` (32 files) | about 25 fields |

## D. Keys nothing shares

Already in [Remaining-Work](Remaining-Work.md#data-model-before-010) as undecided: about 60 keys named with a bare word
(`jobId`, `callId`, `modelId`, `environmentId`, `leaseId`, `skillId`), and `rowSeqId` on two People entities. Each domain
file calls them free to leave.

## E. Use stamps of credentials and checks

Also there as undecided: companions for `UserAppPassword`, `DeviceCredential`, `IngestKey`, `Vault`,
`WebPushSubscription`, `ScrapeTarget`, `SyntheticCheck`, `EdgeClient`, and the low priority ones (`ResourceShareUse`,
`MessageSendingProfileCheck`, `AgentSkill`'s counters, a calendar subscription's fetch fields).
