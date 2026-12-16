# Data model review: marketing, forum, public sites, Smithy, EDI and the BOSS registries

The domain read of `mantle.marketing.*`, `mantle.forum`, `mantle.public`, `mantle.smithy`, `mantle.edi` and mr-boss's
`ironstone.admin` and `ironstone.insights` for [Data-Model-Review](../Data-Model-Review.md), in the form of
[README](README.md). Read on 2026-12-12; nothing in the model was changed. 150 entities: marketing 49 (17 legacy, 32
new), forum 50, public 18, Smithy 18, EDI 9, mr-boss 6; all but the 17 are new, so almost nothing here has a migration
cost.

Paths are relative to `runtime/components/addon/mr-mantle/` unless they start with `mr-boss/`. `marketing/X` is
`service/mantle/marketing/X`, and `forum/`, `public/`, `smithy/`, `edi/`, `party/` likewise. `ContactEnt` is
`entity/marketing/ContactEntities.xml`, `CampaignEnt` is `entity/marketing/CampaignEntities.xml`, `SegEnt` is
`entity/marketing/LeadAndSegmentAndTrackingEntities.xml`, `MktExt` is
`entity/marketing/AutomationAndCampaignAndContactAndTrackingExtensions.xml`, `ForumEnt`, `PublicEnt`, `SmithyEnt` and
`EdiEnt` are the one entity file of each of those packages. Where a definition is cited without a line it is by its
entity's name in that file.

## 1. Summary

- Preserve list membership periods. Consent history and effective membership answer different questions (§2).
- Keep campaign and segment party periods for dated reads. `ContactListEmail` and
  `TrackingCodeVisit` were misfiled as associations (a dated settings row and an event).
- Give each successful send preparation its own id. Separate recomputed campaign summaries from the
  plan. Merge forum settings with independent watch and email inheritance.
- Tracking (M10) is not old against new: the new code writes both sides and nothing reads the legacy side.
- The forum built its own mail ledger: `ForumDelivery` sends, retries, reads bounces and suppresses outside
  `MessageDelivery`, `MessageSuppression` and `PartyConsent`. That is the largest reuse item (12 service files, 21
  tests). `ForumJobRun` is not a duplicate of `ServiceJobRun`, and `CampaignRecipient` is not a second delivery queue.
- Names and types: about 75 string fields in forum and public whose values exist only in code; the table is in
  section 6. Most are lifecycles or code-owned sets typed `id` with no relationship.
- Unused: `TrackingCodeOrderReturn` and `MarketInterest`; `MarketingCampaignNote` is read and never written.
- Largest work: the forum delivery merge, the string-field renames (50 forum entities, 18 public), the key renames of
  K3 (about 45 keys), `ContactListParty` (29 service files, about 10 of them writers; 53 tests).

## 2. Keys

### Dated associations (Q1)

| Entity | Source key | Business match | Target or treatment | Evidence |
|---|---|---|---|---|
| `ContactListParty` (legacy) | `[contactListId, partyId, fromDate]` | `[contactListId, partyId]` | `contactListPartyId` | An unsubscribe changes `statusId` (audited) on the current row and does not end it (`party/ConsentServices.xml:797-803`, `:846-850`); a subscribe again moves the same row back (`marketing/MarketingAudiences.js:739-753`). A row is ended only when a member leaves a mailbox (`marketing/ContactListServices.xml:505-540`), when a status cannot move (`MarketingAudiences.js:755-770`), by a checkout's pending choice (`public/StoreTopics.js:266-275`) and by the merges. Every membership read outside the two previews below is as of now (`forum/ForumCore.js:210-224`, `forum/Forum.js:3220-3233`, `marketing/MarketingReports.js:736-738`, `marketing/MarketingDispatch.js:1261`). The history of a list (opening, grants, withdrawals, closing) is read from `PartyConsent` by `consentDate`, not from membership periods (`marketing/MarketingReports.js:660-720`). |
| `MarketingCampaignParty` (legacy) | `[marketingCampaignId, partyId, roleTypeId, fromDate]` | `[marketingCampaignId, partyId, roleTypeId]` | `marketingCampaignPartyId` | `get#Campaign` takes `asOf` and answers the parties "in effect then", listing every dated row with its from and thru (`marketing/MarketingCampaigns.js:755-776`); the plan print passes it (`mr-boss/screen/Marketing/Campaigns/CampaignPlan.xml:24-27`). The campaign's organization is one of these rows (role `MarketingOrganization`) and is replaced by a successor (`MarketingCampaigns.js:402-437`), so A, B, A is two periods of one key. The same test as `SalesOpportunityParty`. |
| `MarketSegmentParty` (legacy) | `[marketSegmentId, partyId, roleTypeId]` | the same | `marketSegmentPartyId` | Re-add overwrites dates today (`SegEnt`). `MarketingSegments.js:789–797` needs the period at `asOf`. |
| `ContactListEmail` (legacy) | `[contactListId, emailTypeEnumId, fromDate]` | not an association | A dated settings row: next table | The value (`emailTemplateId`) is not in the key; `store#ContactListEmail` ends the binding in effect and starts the next (`marketing/MarketingAudiences.js:408-437`), and the list's detail shows the history (`:319-335`). |
| `TrackingCodeVisit` (legacy) | `[trackingCodeId, visitId, fromDate]` | not an association | An event keyed by its time: next table | One row per recorded click or page visit with `fromDate` now (`marketing/MarketingTracking.js:711-718`). |
| `MarketInterest` (legacy) | `[productCategoryId, marketSegmentId, fromDate]` | | | Unused (section 5). |

Check current-state assumptions for `PublicSiteParty [siteId, partyId]` (the dates are fields), `SmithyGroupParty
[groupId, partyId]` ("A change of role updates it, and the audit log keeps the history", `SmithyEnt`),
`SmithyRepositoryParty`, `ForumParticipant [rootCommEventId, partyId]`, `SmithyAccount [siteId, partyId]`. Under a
sequenced id with the dates as fields: `ForumSanction`, `PublicAccessGrant`, `CampaignAssociation`, `CampaignContent`,
`MarketingVocabulary`, `MarketingLeadRule`, `MarketingAutomationStep`.

**The question the party read left open: does segment evaluation read associations as of a past date?** Yes, but only
from two preview screens, and the answer is not exact today.

- The evaluation is written for any date: `ctx.asOf` is applied to `ContactListParty` (`MarketingSegments.js:684`,
  `:329`), `PartyClassificationAppl` (`:221`, `:734`), `PartyContactMech` through its two views (`:241`, `:249`,
  `:744`), `SalesOpportunityParty` (`:148`, `:177`), `MarketSegmentParty` (`:793`), `MarketSegmentFilter` (`:659`),
  `PartyDimension` (`:765`) and `UomConversion` (`:719`). The eligibility pass does the same for `ContactListParty`,
  `PartyContactMech` and `PartyConsent` (`marketing/MarketingEligibility.js:143-161`, `:360-364`). `PartyRole` has no
  date and `PartyRelationship` is not read.
- Who passes a date other than now: `evaluate#Segment` and `preview#Audience` take `asOf`
  (`marketing/SegmentServices.xml:208`, `:250`), offered as an "As of" field on two screens
  (`mr-boss/screen/Marketing/Audiences/SegmentDetail.xml:507`, `AudiencePreview.xml:145`), and one spec passes a time
  a minute ago (`test/marketing/Eligibility.spec.js:186`).
- Who never does: a send's preparation and an automation's admission evaluate at now
  (`marketing/MarketingSends.js:1021-1024`, `marketing/MarketingAutomations.js:263`, `:286`), and the result is
  stored as `CampaignRecipient` rows ("the selection is a fact of the preparation, never a live query",
  `CampaignEnt`). Nothing recomputes a past audience.
- The past answer is already approximate: the membership's `statusId` is the row's current value
  (`MarketingSegments.js:328`, `MarketingEligibility.js:143-147`), and a party's disabled or merged state
  (`MarketingSegments.js:669-676`), its roles (`:222`) and the suppressions (`party/MessageSuppressions.js:262-274`,
  no date) are read as they are now.

Preserve historical classification and membership intervals for as-of previews. Check a join, gap and
rejoin on both sides of a scheduled send. Label any remaining approximation where other source data lacks
history. Keep separate `MarketSegmentParty` periods on rejoin. Consent still applies at dispatch.

Use a fresh period after an end. A status change within one period keeps its id. Review these writers:

| Service | Path and line | When a second row is made |
|---|---|---|
| `set#ContactListPartySubscription` | `party/ConsentServices.xml:808`, `:842` | No current row (the earlier one was ended): a new row, accepted or unsubscribed. |
| `file#SubscriptionRequest` | `marketing/MarketingAudiences.js:755-770` | The latest row's status cannot move to the target: every current row is ended and one created. |
| `join#ContactList`, `add#ContactListParty`, list creation | `marketing/ContactListServices.xml:484`, `:596`, `:254` | A mailbox member who left joins again. |
| Forum join and list import | `forum/Forum.js:3234-3247`, `forum/ForumLists.js:1116` | A category member who left joins again. |
| Checkout's news choice | `public/StoreTopics.js:266-275` | An unsubscribed or rejected row is ended and a pending one created. |
| Party merge | `marketing/MarketingPartyMerge.js:225-239` | The surviving party already has a row on the list: the moved row is created ended beside it. The merge then has to fold the two (keep the stronger status, as it already ranks them at `:229`). |
| List merge | `marketing/MarketingListMerge.js:69` | Files requests on the target list through the service above. |

Today several current rows for one list and party are allowed and handled (`ConsentServices.xml:775-777`, the loop at
`:849`, `MarketingAudiences.js:757`). Flag ambiguous overlaps. Pass ids instead of starts in
`MarketingAudiences.js:740-770`, `StoreTopics.js:268`, `:307`, `end#ContactListParty`
(`ContactListServices.xml:505-540`), and the view `InternalMailboxMember` (`entity/forum/ForumViews.xml`), which
joins without the date.

### Dated settings rows and events keyed by their time

| Entity | Key now | Sequenced id | What refers to the row by its date |
|---|---|---|---|
| `ContactListPolicy` (new) | `[contactListId, fromDate]` | `contactListPolicyId` | The store answers `fromDate` (`MarketingAudiences.js:405`); the history list (`:304-318`). |
| `ContactListEmail` (legacy) | `[contactListId, emailTypeEnumId, fromDate]` | `ContactListPolicy` (#10) | The end action finds the binding by `fromDate` (`MarketingAudiences.js:416-424`), passed by `mr-boss/template/MarketingAudiences.xml:80`. |
| `MarketSegmentFilter` (new) | `[marketSegmentId, fromDate]` | `marketSegmentFilterId` | The update that ends the row (`MarketingSegments.js:1231`); read at a date (`:659`); history (`:978`). |
| `MarketingPageSpace` (new) | `[organizationPartyId, fromDate]` | `marketingPageSpaceId` | Not read (2 service files name it). |
| `PublicSiteNavigationVersion` (new) | `[navigationId, fromDate]` | `publicSiteNavigationVersionId` | `public/SitePages.js:44` onward; not read further. |
| `MarketingCampaignNote` (legacy) | `[marketingCampaignId, noteDate]` | leaves the model (Q3) | Read by date order only (`MarketingCampaigns.js:803-806`). |
| `TrackingCodeVisit` (legacy) | `[trackingCodeId, visitId, fromDate]` | `trackingCodeVisitId` (R25) | Nothing. A collision in one millisecond is caught and dropped today (`MarketingTracking.js:712-720`). |

`MarketingPolicy` already has `marketingPolicyId`; `CampaignSend` and `MarketingDecision` store both the id and
`policyFromDate` (`MarketingSends.js:1105`, `:1251`; `marketing/MarketingApprovals.js:335`, `:398`). The date is
redundant beside the id and goes.

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule of the business? | Proposed |
|---|---|---|---|
| `ForumPreference`, `ForumDeliveryPreference` | `[siteId, partyId, scopeType, scopeId]` | One member's preferences per site, category or topic. | Merge into `ForumPreference` using the same key with `scopeTypeCode`. Resolve each group independently. |
| `ForumOptOut`, `ForumReplyToken`, `MarketingTrackingToken` | `[tokenHash]` | A hash as the key; `tokenHash` is the key of four entities. | A sequenced id named for the entity and a unique index on `tokenHash`, as `ContactListToken` has (`ContactEnt:394-415`). |
| `ForumOperationReceipt` | `[siteId, actorPartyId, operationId, action]` | See M6. | With R8. |
| `ForumImportMap`, `SmithyImportMap`, `ForumImportMapping` | `[siteId, sourceType, sourceId]`, `[siteId, repositoryId, sourceType, sourceId]`, `[importId, mappingType, sourceId]` | Yes: the key is the source item's identity, which is how a replay finds its earlier row (`ForumEnt`, `SmithyEnt` descriptions). | Keep. `sourceType`, `mappingType` to `*Code`. The two maps are one shape (section 3, M8). |
| `ForumReaction`, `ForumPollVote`, `ForumMemberPreference`, `ForumTopicUser`, `ForumMemberState`, `ForumDigestState` | two or three ids | Yes. | Keep. |
| `EdiControlSequence` | `[organizationPartyId, partnerPartyId, usageCode, directionEnumId, controlLevel]` | The identity of a counter. The dimensions are the envelope's, and X12 counts a group by its application codes and a set within its group, which are not in the key. | `ediControlSequenceId`, a unique index on the five. The allocation already finds the row by a map of fields under a lock (`edi/X12.js:1096-1107`), so only the create changes. One service file names it. |
| `EdiProfileDocument`, `EdiLocation` | `[ediProfileId, transactionSetId, directionEnumId]`, `[partnerPartyId, idQualifier, idValue]` | Yes: one mapping per set and direction; a partner's code is its identity. | Keep. |
| `EdiProfileCode` | `[ediProfileId, codeTypeEnumId, ediCode]` | Doubtful: an SAC02 code is told apart by `ediQualifier` (A or C), which is not in the key (`EdiEnt` description). | `ediProfileCodeId`, or the qualifier in the key. The lookup reads all rows of a type (`edi/X12Lib.js:80-88`); whether two rows share a code was not checked. |
| `TrackingCodeOrder`, `TrackingCodeOrderReturn` (legacy) | `[orderId, trackingCodeTypeEnumId]`, three parts | One row per order and code type; the new `MarketingOutcomeLink` has a sequenced id and a chain. | Section 4. |
| `SmithyAgreementSignature` | `[repositoryId, refName, listEnumId, login]` | A cache rebuilt from the file; a branch name and a login in the key (K4). | `smithyAgreementSignatureId`, an index on the four. |
| `SmithyIssue`, `SmithyLabel`, `SmithyMilestone`, `SmithyRunApproval`, `ForumPolicy [siteId, policyRevision]`, `ForumPostRevision [communicationEventId, revision]` | a parent and a number, or two ids | Yes (K6). | Keep. |

Text that can change in a key (K4): `PublicSiteHost [hostname]`, `SmithyPathRedirect [siteId, oldPath]`,
`ForumLegacyUrl [siteId, sourcePath]`, `ForumTagAlias [siteId, normalizedName]`: each a sequenced id with a unique
index. `PublicThemeReleaseFile [releaseId, filePath]` is written once with its release and stays.
`ForumInboundReceipt.receiptId` is `text-medium`; what it holds was not checked.

### Key names shared with an unrelated entity (K3)

All new entities. The key becomes the entity's name with `Id`; listed are those the appendix of the plan names as
shared, then the rest by rule.

| Shared name | Entity | New name |
|---|---|---|
| `deliveryId`, `outboxId` | `ForumDelivery`, `ForumOutbox` | `forumDeliveryId`, `forumOutboxId` (both stayed after M7) |
| `requestId` | `ForumDataRequest` | `forumDataRequestId` |
| `runId` | `ForumJobRun` (and `ForumJobItem`) | `forumJobRunId` |
| `importId` | `ForumImportRun`, `SmithyImportRun` | `forumImportRunId`, `smithyImportRunId` |
| `tagId` | `ForumTag` | `forumTagId` |
| `actionId` | `ForumModerationAction` | `forumModerationActionId` |
| `invitationId` | `PublicSiteInvitation` | `publicSiteInvitationId` |
| `grantId`, `linkId` | `PublicAccessGrant`, `PublicDiscussionLink` | `publicAccessGrantId`, `publicDiscussionLinkId` |
| `redirectId` | `PublicSiteRedirect`, `SmithyRedirect` | `publicSiteRedirectId`, `smithyRedirectId` |
| `previewId`, `themeId` | `PublicThemePreview`, `PublicTheme` | `publicThemePreviewId`, `publicThemeId` |
| `assetId` | `SmithyReleaseAsset` | `smithyReleaseAssetId` (the legacy `Asset` keeps the name) |
| `targetId`, `providerKey` | `FlowTarget`, `AttentionProvider` (mr-boss) | `flowTargetId`, `attentionProviderKey` |
| `datasetId` | `DatasetClass` (mr-boss) | Kept: it is the report engine's dataset key (`moqui.report.BusinessDataset`), so the entity is an extension (K5). |

By the same rule, not shared today: `reviewId`, `noteId`, `draftId`, `attachmentId`, `sanctionId`, `routeId`,
`heldId`, `ruleId`, `timerId`, `exportId`, `bookmarkId`, `pollId` with `optionId`, `cursorId` (forum);
`navigationId`, `sitePageId`, `releaseId` (public); `groupId` (`SmithyGroup`; `TrackingCode.groupId` is a legacy
field of another meaning); `tokenId` (`SubscriptionRequestToken`); `leadRuleId`, `leadCaptureId`, `trackingEventId`,
`outcomeLinkId`, `automationStepId` (marketing); `entryId`, `metricId` (mr-boss).

`siteId` is `PublicSite`'s key and a scope column on 89 entities; it keeps its name, as `organizationPartyId` does.
`ContactListPolicy.publicSiteId` is the one other spelling and becomes `siteId`. The legacy
`TrackingCodeOrder.siteId` (`text-medium`) is another thing and keeps its name.

Built (December 16, K3 batch 4D), forum: `ForumDelivery.forumDeliveryId` and `ForumOutbox.forumOutboxId` (both stayed
after M7; `ForumDelivery`'s outbox is `forumOutboxId`), `ForumDataRequest.forumDataRequestId`, `ForumJobRun.forumJobRunId`
(with `ForumJobItem`'s, `ForumExport`'s and `ForumDataRequest`'s), `ForumImportRun.forumImportRunId` (with
`ForumImportMapping`'s, `ForumImportMap`'s and `ForumLegacyUrl`'s), `ForumTag.forumTagId` (with `ForumTopicTag`'s,
`ForumTagAlias`'s and the `ForumTaggedTopic` alias), `ForumModerationAction.forumModerationActionId`,
`ForumReviewItem.forumReviewItemId` (with `ForumReviewReport`'s, `ForumReviewNote`'s and `ForumHeldMail`'s),
`ForumReviewNote.forumReviewNoteId`, `ForumDraft.forumDraftId` (with `ForumAttachment`'s),
`ForumAttachment.forumAttachmentId`, `ForumSanction.forumSanctionId`, `ForumMailRoute.forumMailRouteId` (with
`ForumHeldMail`'s, `ForumInboundReceipt`'s and `ForumReplyToken`'s), `ForumHeldMail.forumHeldMailId`,
`ForumRule.forumRuleId`, `ForumTopicTimer.forumTopicTimerId`, `ForumExport.forumExportId` (with `ForumDataRequest`'s),
`ForumBookmark.forumBookmarkId`, `ForumPoll.forumPollId` with `ForumPollOption.forumPollOptionId` (and `ForumPollVote`'s),
`ForumCursor.forumCursorId`. The prefixed role fields (`ForumReviewItem.linkedReviewId`, `ForumImportRun.stageRunId`,
`importRunId`, `reportExportId`, `ForumDigestState.lastOutboxId`) keep their names. The forum API's parameters and
answers keep the former names (`ForumCore.js` `pick` takes `name=field` for a key named otherwise: `draftId`, `reviewId`,
`tagId`, `pollId` and `optionId`, `routeId`, `runId` and the rest), as do the worker services' parameters, the job
checkpoints' stored `requestId`, `exportId` and `importId`, the export files and the deliveries report's column. No REST
path holds these keys and no Java set imports them. The `tokenHash` keys, `ForumInboundReceipt.receiptId` and the
`siteId` keys are not in the table and are left. A database made before this change is cleaned and loaded again (R28).

Built (December 16, K3 batch 4D), marketing and mr-boss: `SubscriptionRequestToken.subscriptionRequestTokenId`,
`MarketingLeadRule.marketingLeadRuleId` (and `MarketingLeadCapture`'s, with the `MarketingLeadCaptureCount` alias),
`MarketingLeadCapture.marketingLeadCaptureId`, `MarketingTrackingEvent.marketingTrackingEventId` (and
`MarketingOutcomeLink`'s), `MarketingOutcomeLink.marketingOutcomeLinkId`, `MarketingAutomationStep.marketingAutomationStepId`
(and `AutomationStepExecution`'s and `CampaignSend`'s, which gets its `one-nofk` relationship), `ContactListPolicy.siteId`;
in mr-boss `ReportCatalogEntry.reportCatalogEntryId` (`MetricRegistration.catalogEntryId` keeps its role name),
`MetricRegistration.metricRegistrationId`, `AttentionProvider.attentionProviderKey`, `FlowTarget.flowTargetId`.
`DatasetClass [datasetId]` is keyed by the report engine's `moqui.report.BusinessDataset [datasetId]`: an extension (K5),
it keeps the name and gets a `one-nofk` relationship (a class may be seeded before its dataset is admitted). The prefixed
role fields (`replacesLeadRuleId`, `supersedesLinkId`, `supersededByLinkId`) keep their names. The service parameters
and answers keep the former names (`leadRuleId`, `leadCaptureId`, `outcomeLinkId`, `automationStepId`,
`automationStepIdList`, `publicSiteId`; the Insights registry answers `entryId`, `metricId`, `providerKey` and `targetId`
from `Registry.js` `registered`), as do the screen parameters and the flow map steps' stored `targetId`. No REST path
holds these keys and no Java set imports them. `MarketingTrackingToken [tokenHash]` and `MarketingReportWatermark
[watermarkKey]` are not in the table and are left. A database made before this change is cleaned and loaded again (R28).

Built (December 16, K3 batch 4D), public and Smithy: `PublicSiteInvitation.publicSiteInvitationId`,
`PublicAccessGrant.publicAccessGrantId`, `PublicDiscussionLink.publicDiscussionLinkId`,
`PublicSiteRedirect.publicSiteRedirectId`, `PublicThemePreview.publicThemePreviewId`, `PublicTheme.publicThemeId` (with
the preview's, release's and binding's), `PublicSiteNavigation.publicSiteNavigationId` (with its versions'),
`PublicSitePage.publicSitePageId` (with `CampaignContent` and `TrackingCode`), `PublicThemeRelease.publicThemeReleaseId`
(with its files' and the binding's; the binding's activation history is the audit log of `publicThemeReleaseId` from now
on); `SmithyImportRun.smithyImportRunId` (with `SmithyImportMap`), `SmithyRedirect.smithyRedirectId`,
`SmithyReleaseAsset.smithyReleaseAssetId`, its `gitRunArtifactId` (the framework's renamed key, now with a `one-nofk`
relationship to `GitRunArtifact`), and `SmithyGroup.smithyGroupId` (with `SmithyGroupParty`, `SmithyRepository`,
`SmithyPathRedirect` and `SmithyImportRun`). The prefixed role fields (`parentGroupId`, `homeGroupId`,
`sourceReleaseId`) and the polymorphic `targetId` fields keep their names; `PublicSite.siteId` keeps its name. The
service parameters and answers, the PASS routes' JSON (`access-grants/{grantId}`, `integrations/discussions/{linkId}`:
the id is the same value under the new field), the theme manifest's `releaseId` and `themeId`, the screen parameters and
the notification link `sitePageId` keep the former names, mapped at the boundary; a Smithy group's or repository's row is
read by `SmithyCore.keyField`. No REST path of `mantle.rest.xml` holds these keys and no Java set imports them. A
database made before this change is cleaned and loaded again (R28).

### Extensions (K5)

The domain is the model's largest user of the pattern. What implies each:

| Extension | Key | The general entity and the value that implies the row |
|---|---|---|
| `ForumCategory` | `contactListId` | A `ContactList` of type `MAILBOX` that is a category of a site (`forum/Forum.js:836`, `forum/ForumImport.js:1879`, `smithy/SmithyCore.js:597`). Its members are `ContactListParty` rows, status `CLPT_ACCEPTED` or `CLPT_PENDING`. |
| `ForumTopic` | `rootCommEventId` | The root `CommunicationEvent` of a thread: type `Message`, status `CeReceived`, or `CeResolved` for a closed topic (`forum/Forum.js:1499-1507`, `forum/ForumModeration.js:809`). |
| `ForumPostState` | `communicationEventId` | Every post: a `Message` event with the topic's `rootCommEventId`; a reader's receipt is a `CommunicationEventParty` row, status `CepReceived` (`forum/Forum.js:2210`). `ForumPostRevision [communicationEventId, revision]` holds each text. |
| `ForumMailSettings`, `ForumRetentionPolicy`, `SmithySite` | `siteId` | A `PublicSite`; for `SmithySite`, one that mounts the Smithy app. |
| `SmithyRepository`, `SmithyMergeRequest` | `repositoryId`, `mergeRequestId` | The framework's `GitRepository` and `GitMergeRequest`. |
| `SmithyIssue` (unique `workEffortId`), `SmithyMilestone`, `SmithyLabel` | natural | A task `WorkEffort`, a `WetMilestone` work effort, a `WorkEffortCategory` of type `WcatLabel`; a release is a `WorkEffort` of type `WetRelease`. |
| `SmithyGithubLink` | `userId` | A `UserAccount` whose sign-in proved a GitHub id. |
| `EdiConnection` | `systemMessageRemoteId` | The framework's `SystemMessageRemote` that is an X12 trading partner. |
| `PublicSubscriptionBinding` | `subscriptionResourceId` | A `SubscriptionResource` that grants site or category access. |
| `ForumTrackingMode` | `partyId` | A party; one row for all sites, where every other forum row is by site. Not checked why. |

**Campaign preparation.** A draft can be prepared twice without changing `sendRevision`. Its eligible
audience, posts or attachments may have changed (`MarketingSends.js:991–1122`, `Experiments.spec.js:309`).
Create `CampaignSendPreparation [campaignSendPreparationId]` with a sequenced id per successful
preparation. Index by send and draft revision without making that pair unique. Keep the draft, workflow,
current preparation reference and release on `CampaignSend`. Publish the current reference atomically
with the completed preparation. A failed attempt leaves the old reference intact. A replay of the same
successful operation returns its id.

Freeze the preparer, time, policy, digest, rendered content, variables, attachments and audience counts.
Use independent immutable versions for changed files under M1. Key `CampaignSendPost` by preparation
and blog. Link `CampaignRecipient` and prepared experiment variants to the exact preparation. Preserve
superseded selections and prevent them from dispatching. Review and release identify the preparation
reviewed. Recheck requirements and relevant evidence under M5, including when the revision is unchanged.
Verify consent and suppression at dispatch. Check two preparations of one revision with different
recipients and files, a stale release and an automation's fixed preparation.

**Forum preferences.** The two services already coordinate edits using a combined revision
(`Forum.js:1953–2068`). Merge both groups on the full scope key. Resolve watch level and email settings
separately from topic to category to site, then use the defaults `Normal` and `Notifications`
(`DeliveryWorker.js:26–66`). An unset group inherits. Explicit email `None` stops mail. Take digest period
and inclusion of one's own posts from the selected mail group. Save or clear either group independently.
Automatic topic tracking must preserve a mail-only row. Test a watched topic inheriting a weekly category
digest, a topic opt-out, a reset and a site-wide stop. Keep consent and suppression independent under R11.

Built (December 15): `ForumDeliveryPreference` is merged into `ForumPreference` on the same key, the watch group
(`watchLevel`) and the email group (`emailMode`, `digestPeriod`, `includeOwn`) each empty until set, resolved on its own
(`DeliveryWorker.js` `effective`). `setPreferences` saves either group and clears either with `clearWatch` or `clearEmail`;
a row with both empty stays and inherits both, so its revision never goes back. Automatic tracking adds the level to a
mail-only topic row. `suppressed` and `optOutAt` are gone: the stop is consent and the block is suppression (§3). The
forum has no Java source, so there is no import set.

## 3. Merges

### Content (M1, Q2)

| Entity | Fields beyond the shared set | Decision | What refers to it |
|---|---|---|---|
| `CampaignAsset` (new) | none | Merges into `RecordContent` | A registered host of `MarketingCampaign`'s files (`CampaignEnt`); `CampaignContent.campaignAssetId` points at a row, so that field becomes `recordContentId`. 7 service files. |
| `CampaignSendContent` (new) | `assetUsageEnumId`, `assetLabel`, `fromDate`, `thruDate` | Merges; the usage and label go in an extension keyed by `recordContentId`, or stay as they are | Itself a registered record type (`party/RecordLinkTypes.js:51`); the preparation copies the files it names (`MarketingSends.js`, `copyAttachments`). 6 service files. |
| `CampaignContent` (new) | Not a file: a campaign's dated link to a blog post, site page, wiki page or asset | Stays | |
| `ForumAttachment` (new) | `purpose`, `draftId`, `scanState`, `expiresAt`, `byteSize`, `mimeType`, `altText` | Stays | A post's file would be a `CommunicationEventContent`, but the row exists before the post (staged on a draft, `forum/Forum.js:2590` onward), is scanned, expires, and also holds avatars and repository files. |
| `SmithyReleaseAsset` (new) | tag, kind, image name, size, hash, the pipeline run and artifact | Stays | Facts of its own; a release's file by `contentLocation`. |

mr-boss's record files and the planned `RecordContent`: `RecordFilesServices` keeps a map from each record entity to
its content entity's create service, id field and type enumeration
(`mr-boss/service/ironstone/shared/RecordFilesServices.xml:44-70`), which is the map the party read proposes as two
columns of `RecordLinkType`. `mr-boss/entity/RecordFilesEntities.xml` extends the framework's `ResourceTrash` with
`attachmentRecordEntity`, `attachmentRecordId` and `attachmentRowJson`: a removed content row is kept whole as JSON
and created again with its original key on restore (`RecordFilesServices.xml:630-637`, `:650-660`;
`mr-boss/service/ironstone/shared/RecordTrash.js:56–58`). Preserve a typed attachment reference on
restore. Cover retained specialized content before dropping the JSON copy (Framework-Content §3.1).

**Forum delivery cutover (M7).** Keep the event feed. Move the recipient jobs after the common worker
has the safeguards in `forum/DeliveryWorker.js:456–471,923–960,1039–1054`. Commit a sending claim before
transport. Retry interrupted in-app notifications. Mark abandoned external claims uncertain. Automate
resolution only on conclusive provider evidence or guaranteed idempotency. Otherwise require an
authorized decision with reason and stale-edit protection. Keep the raw attempt, check site and purpose consent
and suppression at dispatch, and process sites in turns. Verify stale review rejection and a second site's
progress during a large mailing (`mr-pass/test/Forum/Outbox.spec.js:259–344`).

### Notes (M2, Q3) and the forum on `audienceEnumId` (R6)

| Entity | Written by | Read by | The conversion carries |
|---|---|---|---|
| `MarketingCampaignNote` (legacy) | Nothing in MR Moqui (no create in any service, screen or data file) | `get#Campaign` (`MarketingCampaigns.js:803-806`) | A Comment event linked by `CommunicationEventRecord` to `mantle.marketing.campaign.MarketingCampaign` (a registered type, `party/RecordLinkTypes.js:34`); `noteDate` to `entryDate`, `noteText` to the body. The row has no user and no internal flag: no author, audience internal. |
| `ForumReviewNote` (new) | `forum/ForumModeration.js:398` | `forum/ForumModeration.js:343` | A staff note on a review item: `staffPartyId`, `noteText`, `createdAt`. As an event it needs `ForumReviewItem` registered as a record type whose visibility is the site's staff, and audience internal. |
| `ForumBookmark.note`, `SmithyRedirect.note`, `CampaignSend.dispatchNote` | | | Remarks on a row, not notes (`Mechanical.md`). |

What the forum would need from `CommunicationEvent.audienceEnumId`:

- `ForumPostState.visibility` holds two things. Five values are the post's moderation lifecycle (`pending`,
  `approved`, `rejected`, `hidden`, `deleted`); one is an audience: `staff`, "a post of a record that only the
  record's Owners read, checked for each reader" (`ForumEnt`, `ForumPostState.postKind`). Proposed: the lifecycle
  becomes `ForumPostState.statusId`, and `staff` becomes the event's `audienceEnumId` internal, where "internal"
  for a forum event means the staff of its record or site, decided by the forum's access code as now.
- A post's normal audience is not a value of the event: it is its category's (`ForumCategory.visibility`: `public`,
  `members`, `category`, `help`, `forum/Forum.js:924`). So a forum event has audience public or internal, and
  "public" has to read "as its list allows". The enumeration needs no fourth value for members.
- Every read of posts must then honor the field: `ForumPostSearch` and the receipt views
  (`entity/forum/ForumViews.xml`) select on `ForumPostState` today. 18 service files and 17 tests name
  `ForumPostState`.
- Keep `ForumReviewNote` separate under #38. Internal notes must stay out of public event and topic lists.

### References to any record (M3)

| Entity | Fields now (all typed `id`) | Points at | Proposed |
|---|---|---|---|
| `PublicDiscussionLink` | `sourceType`, `sourceId` | `product`, `article`, `article-source`, `case`, `issue` (the task), `mergeRequest`, `release` (the work effort) (`PublicEnt` description; `forum/ForumIntegration.js:730`) | `recordEntityName`, `recordId`: each value is one entity. `article-source` and `article` are both a wiki page with different rules, so a `sourceKindCode` stays beside the pair, as the party read found for `ExternalAccessCapability`. |
| `PublicAccessGrant` | `targetType`, `targetId`; `sourceType`, `sourceId`; a unique index on the six with `partyId` and `siteId` | Target: `site`, `category`, `article`. Source: `manual`, `subscription` (the subscription's id) | Target: `targetRecordEntityName`, `targetRecordId`. Source: `sourceKindCode` and `subscriptionId` as a typed field (a closed set of two). |
| `PublicSubscriptionBinding` | `targetType`, `targetId` | `site`, `category`, `article` | The same pair as the grant's target. |
| `ForumReviewItem`, `ForumModerationAction` | `targetType`, `targetId` | `post`, `mail` (a `ForumHeldMail`), `topic`, `category`, `member`, `site` (`forum/ForumModeration.js`) | `targetRecordEntityName`, `targetRecordId`; a member is a party in a site, so `targetPartyId` as a typed field. |
| `ForumMailRoute`, `ForumHeldMail`, `ForumLegacyUrl`, `ForumImportMap`, `SmithyImportMap` | `targetType`, `targetId` | a category, an `issue`, a topic, whatever an import made | The pair for the first three; an import map's target is an importer's own reference and stays, as `*Code` and id. |
| `ForumPreference`, `ForumDeliveryPreference`, `ForumOptOut` | `scopeType`, `scopeId` | the site, a category (`contactListId`), a topic (`rootCommEventId`) | A scope, in a key: stays a code and an id (K2). |
| `CampaignAssociation` | `associationKindEnumId`, `sourceId` | a `ContactList`, `MarketSegment`, `ProductStorePromotion` or `FormPublication` | `recordEntityName`, `recordId` filled from the kind, so a list merge finds the row. |
| `MarketingDecision` | `targetKindEnumId`, `targetId` | a campaign, a send, an automation, a page | The approval model's subject (M5). Built: the entity is gone; each target is an `Approval`'s `recordEntityName`, `recordId`, one kind per entity (below). |
| `MarketingLeadRule`, `MarketingLeadCapture`, `AutomationSourceEvent` | `sourceKindEnumId`, `sourceId`; `sourceKey` | a `FormPublication`, a `FormSubmission`, a registration | The pair, the kind kept. |
| `ResourceTrash` (mr-boss extension) | `attachmentRecordEntity`, `attachmentRecordId` | the record a removed file belonged to | `recordEntityName`, `recordId` (above). |

None of the forum, public or Smithy targets is a registered `RecordLinkType` except `PublicSite`, `PublicSitePage`
and `PublicTheme`; their visibility is the forum's own access code (`forum/ForumCore.js`), by site and party, not by
organization. The rule "the id is always the key of a registered type" would need the registry to accept a type whose
visibility is a site's. That is a design point for the record registry, not a rename.

### Policies and settings (M4)

As built (December 14): the organization is a field, the author is `createdByUserId`, filled by the engine, and
`changeReason` says why a row started. Ending a row leaves its reason alone: why it ended is the change reason of
`thruDate` in the audit log, which also has who changed a row that is edited in place.

| Entity | Key now | Differs from the one form |
|---|---|---|
| `MarketingPolicy` | `[marketingPolicyId]`, dated per organization | In the form; `changeReason` was `explanation`. `testAddresses` and `trackingDomains` are text lists of values, which is right. |
| `ContactListPolicy` | `contactListPolicyId` | In the form, for a list. |
| `MarketSegmentFilter`, `MarketingPageSpace` | sequenced | In the form, for a segment and an organization. |
| `ForumPolicy` | `[siteId, policyRevision]`, `config` (`text-long`), `createdAt` | A revision per site, named by `ForumCategory.policyRevision` and `PublicSite.policyRevision`: a stable key. `config` is JSON in a bounded column without the suffix: `configJson`, `text-very-long`. Whether it holds record ids was not checked (`forum/ForumCore.js:1212`, `forum/ForumModeration.js:1141`). |
| `ForumRetentionPolicy`, `ForumMailSettings` | `[siteId]` | One undated row per site, an extension of the site. Fine as that; the audit log has its history. |
| `SmithySite`, and the limits on `SmithyGroup`, `SmithyAccount` | `[siteId]`, with inheritance by empty field | Typed columns with stated defaults: the good form. |
| `EdiProfile` | `[ediProfileId]` with `profileRevision` | "A partner's changed guide is a new profile (or revision)" (`EdiEnt`): versioned by a new row. Fine. |

### Approvals and decisions (M5, Q4)

`MarketingDecision` is the domain's one approval entity, built "on Purchasing's rules"
(`marketing/MarketingApprovals.js:1-4`). A request and its decision are two rows of the one entity
(`requestDecisionId`).

| The one model | `MarketingDecision` today |
|---|---|
| Subject | `targetKindEnumId` (campaign, send, automation, page) and `targetId` |
| Revision | `targetRevision` (integer: `campaignRevision`, `sendRevision`, `automationRevision`) and, for a page, `targetVersionName` (text). R4's one text field takes both. |
| Policy | `marketingPolicyId` (and the redundant `policyFromDate`). The policy is not an approval policy with steps: it holds two switches, `selfApprovalAllowed` and `managerRequired`. |
| Step | None: one decision by one holder of `MARKETING_APPROVE` in the target's organization. |
| Outcome | `decisionEnumId` (a request, an approval, a refusal) |
| Who, when, why | `decidedByUserId`, `decidedByPartyId`, `decisionDate`, `reason` (required for a refusal) |
| Superseded | `supersededDate`, set on the earlier revision's rows by a material change |
| No place in the model | `recipientCount` (a send's recipients when decided, which the self-approval rule reads), `selfApproval`. Both go in an extension keyed by the decision, unless the base model records a self-approval, which it should: three domains now have the flag. |

Self-approval today: the authors of a target are its creator, whoever made the current revision's material change
(`revisedByUserId`) and the requester; an author's decision is refused `SELF_APPROVAL` unless the organization's
policy has `selfApprovalAllowed` and, for a send, fewer than 500 recipients; then it is recorded with `selfApproval`
`Y` (`MarketingApprovals.js:11-15`, `:48-53`, `:99-101`). The request is read locked so two decisions decide once
(`:13`). A release repeats the rule for dispatch (`CampaignSend.selfDispatch`, `CampaignExperiment.winnerSelfDispatch`,
`MktExt`).

Other decisions in the domain, with a proposal for each:

| What | Fields | In the one model? |
|---|---|---|
| `ForumImportRun` | `operatorPartyId` with `operatorRevision`, `ownerPartyId` with `ownerRevision`: two parties approve one reconciliation revision | The same shape (a subject at a revision, two steps), but the approvers are a site's operator and owner, parties of a public site, not users of an organization. Stays. |
| `SmithyGroup` | `requestedByPartyId`, `requestReason`, `decidedByPartyId`, `decidedAt`, `decisionReason`, `statusId` | A request to open a group, decided by an operator. Stays, for the same reason. |
| `ForumDataRequest` | `decidedByPartyId`, `decidedAt`, `decisionReason` | An erasure decided by a site owner (`forum/ForumOperations.js:1003`). Stays. |
| `ForumReviewItem` | `state`, `claimedByPartyId`, `decisionReason` | Moderation of a post, not an approval of a document. Stays. |
| `SmithyRunApproval`, `SmithyMergeRequest.runApprovedByPartyId`, `botConfirmedByPartyId` | who allowed a pipeline run | An authorization of a run. Stays. |
| `PublicSitePage`, `PublicSiteNavigationVersion`, `PublicSiteRedirect` | `publishedByUserId`, `publishedDate`, `changeReason` | Publication, not approval; a page's optional review is a `MarketingDecision` of the page kind. |

So the one approval model takes `MarketingDecision` and nothing else here. The public side shows its limit: an
approval whose approvers are a site's roles, not an organization's permissions, is outside it.

**What is built** (M5). `MarketingDecision`, its `targetVersionName` extension and the enumerations
`MarketingDecisionTarget` and `MarketingDecisionType` are gone. Each target is a kind of approval on its own entity:
`MakCampaign` (`MarketingCampaign`), `MakSend` (`CampaignSend`), `MakAutomation` (`MarketingAutomation`, registered
reference-only) and `MakPage` (`PublicSitePage`), seeded with `MarketingPolicy`, their topics the ones the domain had.
`marketing/MarketingApprovals.js` is the adapter and the hook (`CampaignServices.answer#ApprovalKind`): the revision is
the target's own counter (a page's count of saved versions), a target's authors (every user who wrote it since its last
approval, as `ApprovalContributor` rows written at each material change, or for a page the wiki's savers since then; with
the current revision's maker, and the creator until the first approval) are the contributors of every step (the hook's
`contributorsByPolicy`), the requester is the engine's self, and
`MarketingPolicy.selfApprovalAllowed` is the kind's self-approval where no rule says otherwise, answered only for a
campaign and for a send under 500 recipients (counted now), never an automation or a page: the partial refusal stays the
hook's. The approvers are the holders of `MARKETING_APPROVE` who work for the target's organization (notified), and a
holder the Marketing service admitted (`mayDecide`). A decision is the engine's (`isSelfApproved` replaces `selfApproval`);
`recipientCount`, `marketingPolicyId` and `policyFromDate` had no reader and are not kept, so no fact extension was
needed. A material change calls `recordChanged` (a waiting request superseded, an approved one voided), and a campaign's
start, a send's release, resume and winner release, and an automation's activation re-evaluate the approval
(`engine.holds`: a rule added after it asks again). `CampaignSend.releaseDecisionId` and
`MarketingAutomation.activationDecisionId` name the `ApprovalDecision`. An organization may add `ApprovalPolicy` rows of
the kinds (a quorum, steps); with none, the kind's default step is one approver. Evidence:
`test/marketing/MarketingApprovals.spec.js`, `Sends`, `Automations`, `test/public/SitePages.spec.js`.

### Operation keys (M6)

| Entity | Field | Type | Unique index | How a retry is made safe | Race |
|---|---|---|---|---|---|
| `ForumOperationReceipt` | key `[siteId, actorPartyId, operationId, action]`, with `payloadHash`, `resultJson` | `operationId` is `id-long` | The key | A lock on the actor, then read first: the same key with another payload is refused, else the stored result is answered (`forum/ForumCore.js:548-577`); Smithy uses it too (`smithy/SmithyPipelines.js:1336-1340`) | No: serialized by the lock. |
| `CampaignRecipient` | `executionKey` | `text-short` | Yes | A random value made at preparation, the delivery's event key (`CampaignEnt`); the hand-off reads the ledger's row for the key (`marketing/MarketingDispatch.js:712-745`) | The claim (`claimKey`, `leaseUntilDate`) and the ledger's own unique index. |
| `MarketingLeadCapture` | `operationKey` | `text-short` | Yes, and on `[leadRuleId, sourceKindEnumId, sourceId]` | "Answers Sales' first result and never makes a second lead" (`SegEnt`) | Code path not read. |
| `CampaignCost` | `operationKey` | `text-short` | No | Not read. | Not checked. |
| `AutomationSourceEvent`, `AutomationEnrollment` | `sourceKey` | `text-medium` | Yes, with the automation (and party) | One event and one enrollment per source key | Code path not read. |
| `AutomationStepExecution` | `[automationEnrollmentId, automationStepId]` | ids | Yes | One execution per step of an enrollment | Not read. |
| `SubscriptionRequest` | `requestKey` | `text-medium` | No | "A repeat answers the first request" (`MktExt`) | Not checked: without a unique index two requests at once can both be filed. |
| `AudienceImport` | `importKey` | `text-medium` | No (a plain index) | The same file staged again answers the same import (`ContactEnt:110-111`) | Not checked. |
| `ForumDelivery` | `[outboxId, partyId, channel]` | ids | Yes | Read first in the fan-out (`forum/DeliveryWorker.js:423-430`) | The index refuses the second. |
| `ForumInboundReceipt`, `ForumHeldMail` | `messageId` with `fingerprint`; `tokenHash` (unique) | text | On the token | Not read. | Not checked. |

`ForumOperationReceipt` against `PostingOperation`: the same purpose (a key, a hash of the input, the stored result),
with three differences the general record would need: the key is scoped by the actor and the action, so one member
cannot meet or probe another's key; there is no organization, only a site; and nothing purges it (no service names it
besides the two above). If the receipts merge (R8), the forum's key becomes one value derived from the four, and the
general record gains a scope other than `organizationPartyId`.

Built (December 16, 4E, #45): the forum's receipt is an `OperationReceipt` of kind `forum`: the action is its type, the
`operationId` its caller key, the site and actor its scope (with the user, so a member never meets another's id) and the
payload's hash its request hash; it is claimed under the actor's lock before the work and completed with the answer
(without `token` and `credential`). `ForumOperationReceipt` is its extension, keyed by the receipt's key, with `siteId`
and `actorPartyId`. Every caller has a user (`requireUser` answers a party only for a signed-in account), so there is no
userless path. Smithy's deploy request claims inside its own transaction as before. Evidence: `SmithyMirrors.spec.js`
(a retry answers the first, another input is a Conflict), `SmithyDeployments`, mr-pass Forum specs.

Built (December 16, 4E): `CampaignCost` and `MarketingLeadCapture` keys are `text-medium`. `store#CampaignCost` already claims
its receipt through `lib.operation` when given a key (`MarketingCosts.js:131`); a changed request under the key is refused
(`Campaigns.spec.js`). `MarketingLeadCapture.operationKey` is the key the capture sends to Sales' intake
(`mkt-lead:` and its id), unique, not a caller's key: left as it is.

### Queues and deliveries (M7)

**Marketing uses the ledger.** A `CampaignRecipient` is the selection of a prepared send and the claim of a
dispatcher; the hand-off queues a `MessageDelivery` with the consent inputs and records its id
(`marketing/MarketingDispatch.js:712-745`); attempts and receipts are the ledger's. It is not a second delivery
queue. Its `claimKey` and `leaseUntilDate` take Q8's names (`leaseOwner`, `leaseExpireDate`).
`MarketingLeadCapture` has the retried-row field set already (`attemptCount`, `lastAttemptDate`, `nextAttemptDate`);
`errorText` becomes `lastError`.

**The forum does not.**

| | `ForumOutbox` and `ForumDelivery` | `MessageDelivery` |
|---|---|---|
| Unit | An outbox row per event (a post, a reminder, a digest), fanned out by a cursor over candidate sources into one delivery per member and channel (`forum/DeliveryWorker.js:398-454`) | One row per event key, recipient, channel and template |
| Channels | `in-app`, `email`, `digest`. An in-app row is the member's notification itself (`DeliveryWorker.js:489-492`; listed at `forum/Forum.js:2811`) | email, SMS |
| Send | `send#EmailTemplate` directly, to the account's address (`DeliveryWorker.js:648-669`) | The same service, through an attempt row |
| Retry | `attempts`, five tries, backoff in `dueAt` (`DeliveryWorker.js:673-690`); states `pending`, `sending`, `sent`, `retry`, `failed`, `suppressed`, `uncertain` | The same lifecycle (`stateEnumId`), attempts as rows |
| Bounces | Its own reader: a hard bounce fails the delivery, the third stops the member's mail (`forum/Forum.js:5802-5850`) | `MessageDeliveryReport`, which writes `MessageSuppression` |
| Suppression | `ForumDeliveryPreference.suppressed` and `optOutAt`, by site, category or topic (`forum/Forum.js:2560-2581`) | `MessageSuppression` by destination; `PartyConsent` by purpose |
| Unsubscribe | `ForumOptOut [tokenHash]`, a token per message (`DeliveryWorker.js:627-634`) | `ContactListToken` for lists |
| Checked before a send | The member's access and preference again (`DeliveryWorker.js:478-487`), a verified address (`:597-606`) | The consent snapshot and the suppression list |

S5 closed the first of two gaps: a forum mail is refused to an address that the ledger blocks for every organization
(`DeliveryWorker.js:606-620`), and a third hard bounce on the forum writes such a block (`Forum.js:5837-5842`). Keep
both checks when the rows move. The second is open: a member's unsubscribe from forum mail leaves no `PartyConsent`
row.

Proposed: `ForumOutbox` stays (the fan-out is the forum's). The `email` and `digest` rows of `ForumDelivery` become
`MessageDelivery` rows (event key: the outbox and the member), with the forum's message built at the attempt as
Marketing's is (`build#CampaignDelivery`), the access recheck in that build step. The `in-app` rows stay a forum
entity, renamed for what they are (`ForumNotification`), or become the framework's `NotificationMessage`; the
framework read decides. Bounces come through `MessageDeliveryReport`; a hard bounce is a `MessageSuppression`. What
the ledger lacks for this: the threading headers (a reply's `In-Reply-To` is the earlier delivery's provider id,
`DeliveryWorker.js:494-520`), the `List-Id` headers, and a recipient who is an account with no contact mechanism
(`toAddress` is text, so it fits). Cost: 12 service files, 21 tests. The forum's two other direct sends
(`forum/Forum.js:5168`, `:5785`; `forum/ForumLists.js:973`) were not read.

Built (December 15, R11): the fan-out (`DeliveryWorker.js` `prepare`, `prepareDigest`) writes the in-app notice as
`ForumDelivery` (now the in-app rows only, `providerId` gone) and queues each member's email on the ledger in the page's
transaction: sources `MdsrcForumNotice` and `MdsrcForumDigest`, event key `forum:` or `forumDigest:` and the outbox,
`recordEntityName` `mantle.forum.ForumOutbox`, the site's notice template, the site and no organization, promotional
with the purpose `PcpForumNotice` sent unless withdrawn (`consentOptOut`). `build#ForumNotice` and `build#ForumDigest` make
the message at each attempt: the audience again (suppressed when it no longer holds), the verified address (suppressed),
the settings, host and mounts (an error fails the delivery), a fresh `ForumOptOut` token, the `List-*` headers and the
thread from the member's earlier delivery of the root and parent post (`providerMessageId`). The ledger records the
attempt before the hand-off, checks the site stop and every organization's blocks (the forum's own S5 check is gone),
retries refusals with backoff and keeps an uncertain send for review; the forum's `dispatch` attempts its due mail a site
at a time in turn, and `run#Deliveries` takes what a missed run left. A site's staff reconcile its mail on the Mail page
(`resolveDelivery`: a failed one queued again, an uncertain one settled by the provider's evidence). Bounces: a hard bounce
of a forum mail is the delivery's `MdrHardBounce` receipt; the third to the same address writes a `MessageSuppression` of
every organization. This is fault S5's accepted rule (SEC-PFS-106: a report is no authenticated sender's word, so one report
marks its delivery alone), counted by the address the deliveries went to, so a member's old address that bounced never
blocks the new one. The forum no longer registers a
mail outcome owner: the ledger owns its attempts. Not built: the `in-app` rows as `NotificationMessage` (they stay
`ForumDelivery`); retention of the forum's mail rows (the ledger keeps them, as it keeps every source's).

**The legacy list send.** `send#ContactListEmail` (`marketing/ContactListServices.xml:693-910`) mails each member
through `send#EmailTemplate` outside the ledger and writes a `ContactListCommStatus` row; mr-boss's demo and one spec
call it (`mr-boss/service/ironstone/comms/ConsentDemoServices.xml:163`, `test/marketing/ContactListSend.spec.js`).
Section 4.

Built (December 15, #47): nothing writes `ContactListCommStatus`: Marketing's dispatch and its sweep, and the legacy
`send#ContactListEmail`, whose token per message already holds the list, party, address, event and Message-ID. An
unsubscribe by Message-ID (`create#UnsubscribeToken`) finds them in the ledger's delivery that went out with it (its
consent's list and address, its send's event), else in a list send's token (indexed by `messageId`), else in a
`ContactListCommStatus` row of the Java history, which the entity stays for.

### Consent and suppression (M9)

| Record | State |
|---|---|
| `ContactListParty.statusId` | The state of one list's subscription, with a status flow. Every change through `set#ContactListPartySubscription` and `file#SubscriptionRequest` also writes `PartyConsent` (`party/ConsentServices.xml:788-815`; `MarketingAudiences.js:773-776`). In step. |
| `SubscriptionRequest` | The evidenced path to membership; an accepted one names its `partyConsentId` (`ContactEnt:72`). Not a second consent record. |
| `ContactListToken` | An unsubscribe link; applying it goes through the consent services (`ContactEnt:385-393`). |
| `ForumDeliveryPreference` | Two things on one row: what a member wants (`emailMode`, `digestPeriod`, `includeOwn`), which is a preference and stays; and a stop (`suppressed`, `optOutAt`) set by an unsubscribe link or by bounces, which is consent and suppression kept outside both records. |
| `ForumOptOut` | A token, not a record of consent; with the delivery merge its row is a token of the forum's unsubscribe page and keeps its scope. |

**What `PartyConsent` lacks for a forum stop (R11).** It has no site, no forum purpose is seeded
(`entity/party/PartyEntities.xml:1105-1150`), and a row with no organization is global. A public site has no
organization, so a stop on one site would stop every site. Before the forum writes it: add `siteId`, a purpose for
forum notifications, and `contactListId` or `communicationEventId` for a stop of one category or topic, and have
`get#PartyConsentState` take the site, so that a row with a site never answers for another site or for Marketing. A
withdrawal with neither an organization nor a site stays global.

A hard bounce writes `MessageSuppression` by destination. An unsubscribe records the member's scoped
`None` preference and `PartyConsent` withdrawal for forum notifications (R11). Support site and purpose
as well as narrower scope where applicable. A watch change, reset or narrower preference cannot clear a
broader withdrawal or a delivery block. Check current authority and suppression immediately before handoff.

Built (December 15): `PartyConsent.siteId` and the purpose `PcpForumNotice`; `get#PartyConsentState` with `siteId` answers a
site's row for that site only, a global withdrawal winning. A stop of the whole site (the unsubscribe link at or widened to
the site, the site's email mode None, an erasure) records the member's withdrawal for the site with the scope's `None`; a
category or topic unsubscribe is the scoped `None` preference alone (the consent row is the site's scope; a narrower stop
stays a preference). Choosing a mode for the site again records a grant; a narrower mode never lifts the site's stop, and
nothing in the forum ends a block.

### The framework's small mechanisms (M8) and other reuse (M9)

| Item | Entities here | Finding |
|---|---|---|
| Tokens (Q8: separate entities, one set of names) | `ContactListToken`, `SubscriptionRequestToken`, `MarketingTrackingToken`, `ForumOptOut`, `ForumReplyToken`, `PublicSiteInvitation`, `ForumHeldMail.tokenHash`, `PublicThemePreview` | Hash: `tokenHash` in six, `tokenDigest` in two. Expiry: `thruDate` (2), `expireDate` (2), `expiresAt` (4). Used: `usedDate`, `redeemedAt`. Created: `createdDate`, none. Type of the hash: `id-long`, `text-medium`. One set: `tokenHash` (`text-medium`), `expireDate`, `usedDate`, `createdDate`, `revokedDate`. |
| Runs with items | `ForumJobRun` with `ForumJobItem`; `ForumImportRun`; `SmithyImportRun`; `AudienceImport` with `AudienceImportItem` | `ForumJobRun` is not a `ServiceJobRun`: that is one execution of a job; this is a unit of work resumed over many executions, with a checkpoint and a row per finished item (`forum/Bootstrap.js:152-159`, `forum/Tracking.js:54`, `forum/ForumOperations.js:251`, `:1123-1131`). The framework's nearest are `TransferBatch` with `TransferItem` and `EtlRun`. It stays; the framework read says whether `TransferBatch` is the general form. `AudienceImport` has the same fields as `TransferBatch` (file, hash, staged, applied, purged, counts) plus its evidence: a candidate extension keyed by the batch. |
| Import maps | `ForumImportMap`, `SmithyImportMap` | One shape (source type and id, target type and id, checksum, state, error). One entity would serve both importers; no cost, small value. The Discourse importer's entities stay in the model: they have code, the same run entity serves mailing list archives (`forum/ForumLists.js:510`, `:544`), and `ForumLegacyUrl` and `ForumPermalink` are read at run time. |
| Leases and claims | `CampaignRecipient.claimKey`, `leaseUntilDate`; `SmithyImportRun.leaseUntil`, `waitingUntil`; `ForumReviewItem.claimedByPartyId`, `claimExpiresAt` | Q8's names. |
| Rate counters | `ForumMemberState.dayKey`, `dailyTopics`, `dailyReplies`, `dailyCounts` (JSON by kind in `text-medium`) | The post gate's counter by member and day: a case for the one bucket counter of Q8. The rest of the row (trust, reading totals) is the member's state and stays. |
| Redirects | `PublicSiteRedirect`, `SmithyRedirect`, `SmithyPathRedirect`, `ForumLegacyUrl`, `ForumPermalink`, and the framework's `GitRepositoryPathRedirect` | Five "an old path and where it leads" tables. `SmithyRedirect` (an old host and path of a site to a target) and `ForumLegacyUrl` overlap `PublicSiteRedirect`; whether they can be its rows was not checked in the resolvers. A candidate, not a finding. |
| Tags | `ForumTag`, `ForumTopicTag`, `ForumTagAlias` | A site's public vocabulary: a normalized unique name per site, aliases, a description, the categories it is allowed in (`allowedCategories`, a text list of category ids). A record tag `[recordEntityName, recordId, tagId]` takes the join; the definition would need a site as its scope beside an organization, and the alias. Proposed: stays the forum's, with `allowedCategories` as a join `ForumTagCategory`; revisit if the Mantle tag gets scopes. |
| An organization's view of an enumeration | `MarketingVocabulary` | Half fits. Two kinds bind an `Enumeration` (a list type, a tracking code type) with a label, order and dates. The shared entity for them was dropped (M9), so `MarketingVocabulary` stays whole. The UTM kinds are the organization's own codes (`vocabularyCode`, `label`), no enumeration behind them (`marketing/MarketingPolicies.js:206-243`, `marketing/MarketingTracking.js:221`): they stay. |
| Roles on a list, site or group | `ContactListParty.roleTypeId` (`ListOwner`, `ListModerator`), `PublicSiteParty.role` (`owner`, `moderator`, `member`), `ForumParticipant.role`, `SmithyGroupParty.roleEnumId` (`SmithyRole`) | Three spellings of one idea. Smithy's levels are ordered and compared, which an enumeration with a sequence serves. Proposed: `roleEnumId` for the three new ones, each with its enumeration type; the legacy `roleTypeId` stays. |
| Polls, reactions, bookmarks, drafts | `ForumPoll` and its two, `ForumReaction`, `ForumBookmark`, `ForumDraft` | Nothing in Mantle to reuse. The framework's chat has reactions and polls of its own; not compared (the framework read's). |

## 4. Parallel legacy and new models (M10)

In Moqui Java none of these entities had code: no service, screen or data file under `../moqui/runtime/component`
names `ContactListParty`, `ContactListEmail`, `ContactListCommStatus`, `MarketSegment`, `MarketInterest`,
`MarketingCampaignNote`, `MarketingCampaignParty`, `TrackingCodeVisit` or `TrackingCodeOrder` (searched `.xml`,
`.groovy`, `.ftl`). A Java database holds in them only what a deployment loaded itself.

| Area | Legacy side | New side | Does the new side read the legacy one | Proposed state |
|---|---|---|---|---|
| Tracking: a visit | `TrackingCodeVisit`: written beside each event that has a local visit (`marketing/MarketingTracking.js:711-718`); read by nothing | `MarketingTrackingEvent`, which has `visitId` itself; attribution reads the events by visit (`SegEnt` comment on its indexes; `marketing/MarketingAttribution.js`) | No | Keep the write under R25. Use a visit event id. |
| Tracking: an order | `TrackingCodeOrder`: written beside a decision from a tracking event, "never billable" (`MarketingAttribution.js:241-251`); read only by its own existence check (`:244`) | `MarketingOutcomeLink`: one decision in force per order, with its basis, evidence and a correction chain | No | Keep the write under R25. `TrackingCodeOrderReturn` is unused (section 5). |
| Tracking: the link | `TrackingCode` (legacy, 10 fields added: organization, site, public code, destination, UTM) | The same entity | It is the record | Still the record. `redirectUrl`, `fromDate`, `thruDate`, `trackableLifetime` are in use; `billableLifetime`, `groupId`, `subgroupId` were not checked. |
| A message to a list | `send#ContactListEmail` with `ContactListCommStatus` (`marketing/ContactListServices.xml:693-910`) | `CampaignSend`, `CampaignRecipient`, `MessageDelivery` | The new dispatch also writes `ContactListCommStatus` (`marketing/MarketingDispatch.js:729-736`, `:755-790`), so that an unsubscribe by Message-ID finds its list and party (`party/ConsentServices.xml:1341-1347`) | The legacy send goes, or queues deliveries. `ContactListCommStatus` is then a copy of what the delivery holds (`providerMessageId`, the consent list, the recipient and address): history only, the lookup moved to `MessageDelivery`. |
| A segment's rule | `MarketSegmentClassification`, `MarketSegmentGeo`, `MarketSegmentDimension` (native rule rows) | `MarketSegmentFilter.filterJson` | Both are read and joined in one evaluation (`marketing/MarketingSegments.js:725-786`, `:810-826`) | Both still the record. The native rows are the typed-rows form D3 prefers. |
| A campaign's organization | The `MarketingOrganization` row of `MarketingCampaignParty` | `MarketingCampaign.organizationPartyId`, "an audit-logged copy" kept equal by the services (`CampaignEnt`; `MarketingCampaigns.js:303`, `:414-435`) | Yes | Use the field (#48). Reconcile existing role periods and preserve source history before retiring that role. Built (December 15): the services and adoption write the field alone; `java-marketing` imports `marketing_campaign` with the field from the organization of its latest period (`campaign-owner-ambiguous` only for overlapping periods of two parties) and keeps the rows as history, which the campaign's parties leave out; a new row of the role is refused (`ROLE_RETIRED`). |
| A list's templates | `ContactListEmail` by type (subscribe notice, unsubscribe verify and notice, outgoing) | `ContactListPolicy.confirmEmailTemplateId`, `noticeEmailTemplateId` | The unsubscribe path reads the legacy rows (`party/ConsentServices.xml:836`, `:916`), the subscribe path the policy | Move the dated templates to `ContactListPolicy` (#10). Preserve all effective boundaries and update both paths. |
| A list's public offer | `ContactList.isPublic` | `ContactListPolicy.publicOffer` with a site and an interval; "`isPublic` alone publishes nothing" (`MktExt`) | No | The legacy field is dead for Marketing lists; whether mailboxes read it was not checked. |
| A campaign's counts | `MarketingCampaign.convertedLeads` (typed `id`), `isActive`, `startDate` | `qualifiedLeadCount`, `numSent` with `summaryDate` | No ("not the legacy id-typed convertedLeads", `MktExt`) | Preserve legacy values and rebuild the summary separately under D4. |

## 5. Unused entities

None of the first pass's 18 candidates is in this domain. Searched each entity's name as a word in every `.xml`,
`.js`, `.qvue`, `.rs`, `.json`, `.ftl`, `.html` and `.md` file under `runtime/components` and `crates`, counted by
kind of file.

| Entity | Found | Result |
|---|---|---|
| `TrackingCodeOrderReturn` (legacy) | Its definition and two documents | Unused: nothing writes or reads it. |
| `MarketInterest` (legacy) | Its definition and the list of category references the category delete checks (`service/mantle/product/CategoryTree.js:293`) | Nothing writes or reads rows. |
| `MarketingCampaignNote` (legacy) | Read by `get#Campaign` (`MarketingCampaigns.js:803`); no create anywhere | Nothing writes it. Leaves under Q3 in any case. |
| `TrackingCodeVisit` (legacy) | Written (`MarketingTracking.js:713`), read by nothing | Section 4. |
| `TrackingCodeOrder` (legacy) | Written (`MarketingAttribution.js:245`), read by its own check | Section 4. |

Every new entity of the domain is named in at least one service or script. The thinnest: `ForumReviewNote`,
`ForumDigestState`, `ForumRetentionPolicy`, `ForumImportMapping`, `ForumTagAlias`, `MarketingPageSpace`,
`EdiControlSequence`, each in one or two files, all with a writer. The mr-boss registries are written only by seed
data (nine data files, 208 rows) and read by `mr-boss/service/ironstone/insights/Registry.js` and
`admin/Registry.js`: registries by a code-owned name (K6), as intended.

## 6. Fields

### The organization (D1, Q7)

| Entity | Has it | How the organization is found, and whether it holds still |
|---|---|---|
| `MarketingCampaign` (legacy) | `organizationPartyId`, added | It can change: a successor organization is allowed while the campaign has no costs, links, parent or children (`MarketingCampaigns.js:402-437`), audited. Empty on a legacy campaign until an administrator adopts it (`marketing/MarketingAdoption.js:131`). An exception to "never changed" that the rule should name: a plan with nothing posted. |
| `ContactList`, `MarketSegment` (legacy) | `ownerPartyId`, audited, `_NA_` or empty when unowned | The legacy name is the column (the filters use it); changed only by adoption. A mailbox or a forum category has none. |
| `CampaignSend`, `CampaignExperiment`, `CampaignContent`, `MarketingAutomation`, `AutomationEnrollment`, `MarketingDecision`, `MarketingPolicy`, `MarketingVocabulary`, `SubscriptionRequest`, `AudienceImport`, `MarketingLeadRule`, `MarketingLeadCapture`, `TrackingCode`, `MarketingTrackingEvent`, `MarketingTrackingToken`, `MarketingOutcomeLink` | Yes | "A send never moves between organizations" (`CampaignEnt`). |
| `CampaignRecipient` | No | Its send's. Add: the largest table of the domain, and the one a row filter or a retention job selects. |
| `CampaignCost`, `CampaignAssociation`, `CampaignAsset`, `CampaignSendContent`, `AutomationSourceEvent`, `AutomationStepExecution`, `MarketingAutomationStep`, `ContactListPolicy`, `ContactListToken` | No | The campaign's, the send's, the automation's or the list's. Add to `CampaignCost` (money) and `AutomationSourceEvent`; the rest are lines of a header. |
| `PublicSite` | No | A site belongs to no organization. Its app mounts each target one: an internal organization or a product store (`PublicSiteApp.targetId`; `public/PublicApps.js:103-118`), and a site may mount several. Forum, public and Smithy rows carry `siteId` in its place. |
| the 89 entities with `siteId` | | Set when the row is made and never changed: no script of `forum/`, `public/` or `smithy/` sets `siteId` in an update (searched for a `set` or `update` naming it). It is a scope column under D1's rule, with the site as the scope. An import fills a disabled staging site that is then made active (`ForumEnt`, `ForumImportRun`); rows are not moved between sites. |
| `EdiInterchange`, `EdiDocument`, `EdiControlSequence` | Yes | `EdiConnection` finds it through its product store; `EdiProfile` is shared configuration. |
| mr-boss registries | No | Configuration of the instance. |

### Lists of ids in text (D2)

| Field | Holds | Read how | Proposed |
|---|---|---|---|
| `ReportCatalogEntry.metricIds`, `MetricRegistration.datasetIds` (`text-medium`) | ids of registered metrics and of report datasets | Split for display (`mr-boss/service/ironstone/insights/Registry.js:214`, `:364`, `:504`) | Seed data read as a whole: `text-long`. A join only if a metric is to be found by its dataset. Built (December 16): `text-long`. |
| `ForumTag.allowedCategories` (`text-long`) | category ids | Not read | A join `ForumTagCategory [forumTagId, contactListId]`: record ids. |
| `ContactListToken.unsubscribedListIds` (`text-long`) | lists this link unsubscribed, for a day (`ContactEnt:406-408`) | As a whole | Stays: a short memory of one link. A list merge does not rewrite it; a day is the limit of the harm. |
| `ForumCategory.qualifyingSources` (`text-medium`) | codes: `manual`, `subscription` | As a whole | Stays, as codes. |
| `PublicSiteInvitation.scopes`, `MarketingLeadRule.noteFieldNames`, `MarketingPolicy.testAddresses`, `trackingDomains`, `SmithyRepository.componentDependsOn`, the dimension lists of `MetricRegistration` | codes, names, addresses | As a whole | Stay. |

### JSON holding record ids (D3)

| Field | Type | Holds | Proposed |
|---|---|---|---|
| `CampaignSend.audienceJson` | `text-long`, audited | `{listIds, segmentIds, excludeListIds, excludeSegmentIds}`: ids of contact lists and segments (`CampaignEnt`; read at `MarketingSends.js:145`, `marketing/MarketingDispatch.js:267`) | Rows: `CampaignSendAudience [campaignSendId, recordEntityName, recordId]` with `isExcluded`, or two typed joins. The list merge does not rewrite the JSON (`marketing/MarketingListMerge.js` does not name it), so a send keeps the id of a merged list. |
| `MarketSegmentFilter.filterJson` | `text-very-long` | A predicate tree, at most three levels and twenty conditions; a condition's value is an id for the fields of type `ids` or `id`: party classifications, role types, subscribed lists, geos (`MarketingSegments.js:205-232`, `:318`) | Stays JSON, with a version in it: the tree is bounded and typed, and three of the four id kinds are seed data. For the list ids, the store writes the lists a filter names to a small join (`MarketSegmentFilterList`), so a list merge and the migration find them. |
| `PublicSiteNavigation.draftText`, `PublicSiteNavigationVersion.snapshotText` | `text-very-long` | Menu items as JSON: `destinationTypeEnumId`, `destinationValue` (`PublicEnt`); the value can be a page | Named `draftJson`, `snapshotJson`. The snapshot is a published copy and stays; whether a page's removal checks the menus was not read. |
| `ForumPolicy.config`, `ForumMemberState.dailyCounts`, `ForumPostState.reactionCounts`, `SmithyImportRun.options`, `SmithyMergeRequest.agreementDetail`, `PublicThemeRelease.manifestText`, `PublicSite.theme`, `EdiDocument.documentData`, `AttentionProvider.countParameters`, `FlowTarget.parameterContract` | bounded text, no suffix | JSON | The `Json` suffix and `text-very-long`. Ids inside not checked. |
| `CampaignSend.preparedAttachmentsJson`, `preparedVariablesJson`, `variablesJson`, `bucketCountsJson`, `AudienceImport.mappingJson`, `ForumDraft.tagsJson`, `pollJson`, `ForumOperationReceipt.resultJson` | | Move prepared copies and preparation counts to `CampaignSendPreparation`. Keep draft inputs on the send. | Type only (`Mechanical.md`). |

### Derived values on an edited row (D4)

| Field | Written by | Proposed |
|---|---|---|
| `MarketingCampaign.numSent`, `qualifiedLeadCount`, `summaryDate` | Reporting job (`MarketingReports.js:1184–1226`) | Move all three to `MarketingCampaignSummary [marketingCampaignId]`. Rebuild independently and leave the campaign edit stamp untouched. Built (December 15): `sentCount`, `qualifiedLeadCount` and `summaryDate` on the summary, the never computed first; the legacy `numSent` stays as source data and is not written. The summary has no organization of its own (a campaign's can change): only the report services read it, after the campaign's scope check. |
| `MarketingCampaign.actualCost` | "The sum of a campaign's rows, kept by CampaignServices" (`CampaignEnt`, `CampaignCost`) | A running total in the writer's transaction: keep. |
| `MarketingReportWatermark [watermarkKey]` | The attribution and reporting jobs (`MarketingAttribution.js:347`, `MarketingReports.js:1240`) | A job's own row, keyed by a code-owned name: keep. It is a third "job state" form beside `ForumDigestState` and the cursors on `MarketingAutomation` (`admissionCursorDate`); none is on a row a user edits except the automation's. |
| `MarketingAutomation.admissionCursorDate` and the like | The admission job | On the automation's row beside its audited definition: a companion row, or left. Low priority. |
| `ForumTopic.visiblePostCount`, `reactionCount`, `lastActivity`, `nextOrdinal`; `ForumPostState.reactionCount`; `ForumPoll.voterCount`, `ForumPollOption.voteCount`; `SmithyRepository.nextIssueNumber` | The writer's transaction | Keep: the row is the forum's extension, not the `CommunicationEvent` or the `WorkEffort`. This is what the extension pattern is for. |
| `CampaignSend.eligibleCount`, `untrackedCount`, `releasedCount`; `CampaignExperiment` counts; `AudienceImport` counts | Frozen at a preparation, a release or an outcome | Keep the first two on the preparation and `releasedCount` with release. Preserve experiment and import facts. |
| `SmithyRepository.componentName`, `componentVersion`, `componentDependsOn`, `componentCommitId` | Read from `component.xml` at a commit | A cache on the settings row; left. |

Select open campaigns and those actually closed within 30 days. Use the closure event or timestamp.
The current filter on `lastUpdatedStamp` can include a campaign because reporting refreshed it. Include
campaigns without a summary, and distinguish “never computed” from zero. Verify repeated refresh does
not extend the window, block an edit or alter approval evidence.

### Lifecycle or classification: the string fields

Every field below is typed `id` (or `text-short` where marked) with no relationship and no seeded values; the values
are literals in the scripts. "Where" is where a set is checked or written; a set marked partial was collected from
the literals found, not from one definition. Class: **L** a lifecycle (then `statusId` to a `StatusItem`), **E** a
classification a user sees or chooses (an enumeration, `*EnumId`), **C** a closed set the code owns (`*Code`).

| Entity | Field | Values | Where | Class | Proposed |
|---|---|---|---|---|---|
| `PublicSite` | `state` | `disabled`, `published` | `forum/Forum.js:357` | L | `statusId` |
| | `registrationMode` | `closed`, `invitation`, `open` | `forum/Forum.js:2362` | E | `registrationModeEnumId` |
| | `locale`, `timeZone` | a locale, a zone | | | `text-short`, as the framework's own |
| `PublicSiteParty` | `state` | `active`, `pending`, `suspended`, `ended` | `forum/Forum.js:516`, `:3298` | L | `statusId`; `stateSetByPartyId` is then the status change's actor |
| | `role` | `member`, `moderator`, `owner` | `forum/Forum.js:553` | E | `roleEnumId` (section 3) |
| `PublicSiteProfile` | `discoverability` | `hidden`, `members`, `public` | partial | E | `discoverabilityEnumId` |
| `PublicSiteApp` | `app` | `forum`, `shop`, `smithy`, `account` and the other registered apps | `public/PublicApps.js` registry | C | `appCode` |
| `PublicSitePage` | `pageRole` | `guidelines`, `about`, `delivery`, `returns`, `privacy`, `terms` | `PublicEnt` description | E | `pageRoleEnumId` |
| | `failureCode` (also on the navigation version and redirect) | a publication failure's code | | C | type `text-short` |
| | `versionName`, `scheduledVersionName` | a wiki version | | | `text-short`, as `WikiPage.publishedVersionName` |
| `PublicAccessGrant` | `targetType`, `sourceType` | section 3, M3 | | C | |
| `PublicDiscussionLink` | `gate` | `none`, `narrow` | partial | C | `gateCode` |
| `PublicTheme`, `PublicThemeRelease` | `engine` | not found | | C | `engineCode` |
| `PublicThemeBinding` | `activation` | `publish`, `restore` | `PublicEnt` description | C | `activationCode` |
| `PublicThemePreview` | `pageKind` (`text-short`) | the theme's page kinds | `public/Themes.js:33` | C | `pageKindCode` |
| `ForumCategory` | `publicationState` | `disabled`, `published` | `forum/Forum.js:925` | L | `statusId` |
| | `visibility` | `public`, `members`, `category`, `help` | `forum/Forum.js:924` | E | `visibilityEnumId`, as Smithy has |
| | `mode` | `discussion`, `qa`, `list` | `forum/Forum.js:808` | E | `modeEnumId` |
| `ForumTopic` | `kind` | `category`, `private`, `record` | `ForumEnt` description | C | `kindCode`: it selects the access rule |
| `ForumPostState` | `visibility` | `pending`, `approved`, `rejected`, `hidden`, `deleted`; and `staff` | partial; section 3 | L, and an audience | `statusId`; `staff` to the event's audience |
| | `postKind` | empty, `event` | `ForumEnt` description | C | `postKindCode` |
| `ForumPostRevision`, `ForumDraft` | `sourceFormat` | `html`, `markdown` | `forum/ForumCore.js:1780` | C | `sourceFormatCode` |
| `ForumDraft` | `mode` | `reply`, `edit`, and a new topic | `forum/Forum.js:1329`, partial | C | `draftModeCode` |
| `ForumPreference`, `ForumTopicUser` | `watchLevel`, `watchOverride` | `Muted`, `Normal`, `Tracking`, `Watching`, `WatchingFirstPost` | `forum/Forum.js:2004` | E | `watchLevelEnumId` |
| `ForumDeliveryPreference` | `emailMode` | `None`, `Notifications`, `EveryPost`, `Digest` | `forum/Forum.js:2017–2053` | E | `ForumPreference.emailModeEnumId` |
| | `digestPeriod` | `daily`, `weekly` | `forum/Forum.js:2032` | E | `digestPeriodEnumId` |
| the three preference and opt-out entities | `scopeType` | `site`, `category`, `topic` | `forum/DeliveryWorker.js:34-58` | C | `scopeTypeCode` |
| `ForumTrackingMode` | `mode` | not collected | `forum/Tracking.js` | C | `modeCode` |
| `ForumAttachment` | `purpose` | `post`, `avatar`, `repositoryFile` | partial | C | `purposeCode` |
| | `scanState` | `pending`, `clean`, `quarantined` | partial | L | `statusId` |
| `ForumReviewItem` | `state` | `pending`, `claimed`, then `approved`, `rejected`, `dismissed` | `forum/ForumModeration.js:460`, partial | L | `statusId` |
| | `reasonFamily` | `mail-held`, `appeal` and the flag families | partial | E | `reasonEnumId` |
| `ForumModerationAction` | `action` | `merge`, `split`, `move-posts`, `pin`, `unpin`, `list`, `unlist`, `close`, `reopen`, `archive`, `delete`, `restore` and more | `forum/ForumModeration.js:594-715` | C | `actionCode` |
| `ForumMemberState` | `trustLevel` | `new`, `basic`, `member`, `regular` | `forum/ForumCore.js:1208` | E, ordered | `trustLevelEnumId` |
| | `dayKey`, `lastVisitDay` | a day, typed `id` | | | `date`, named `*Day` |
| `ForumSanction` | `kind` | `silence`, `suspend` | `forum/ForumModeration.js:946` | E | `sanctionTypeEnumId` |
| `ForumOutbox` | `eventType` | `post`, `reminder`, `digest`, `classify` | partial | C | `eventTypeCode` |
| | `state` | `pending`, `classify`, `prepared`, `complete` | `forum/DeliveryWorker.js:400-449`, partial | L | `statusId` |
| `ForumDelivery` | `channel` | `in-app`, `email`, `digest` | `forum/DeliveryWorker.js:419-422` | C | with M7: the ledger's `channelEnumId` |
| | `state` | `pending`, `sending`, `sent`, `retry`, `failed`, `suppressed`, `uncertain` | `forum/DeliveryWorker.js:456-490`, `:673-680` | L | with M7: the ledger's status |
| | `reason` | why the member gets it (a watch, a mention, `digest`) | partial | C | `reasonCode` |
| `ForumJobRun` | `jobType` | `bootstrap`, `tracking`, `mode-scan`, `trust`, `op-erasure`, `op-export-site`, `op-export-personal`, `op-retention` | partial | C | `jobTypeCode` |
| | `state`; `ForumJobItem.state` | `pending`, `running`, `complete`, `failed`, `cancelled`; `complete`, `failed` | partial | L | `statusId` |
| `ForumHeldMail` | `state` | `held`, `claimed`, `dropped` | `ForumEnt` description | L | `statusId` |
| `ForumInboundReceipt` | `result` | `pass`, `failed`, `duplicate`, partial | | C | `resultCode` |
| `ForumParticipant` | `role` | `owner`, `member` | partial | E | `roleEnumId` |
| `ForumMemberPreference` | `preference` | `mute`, `block`, `none` | `forum/Forum.js:5018` | E | `preferenceEnumId` |
| `ForumRule` | `ruleType`; `action` | `pattern`, `regex`, `link`; `block`, `approve`, `flag`, `censor` | `forum/ForumModeration.js:1339` | E | `ruleTypeEnumId`, `actionEnumId` |
| `ForumTopicTimer` | `action`; `state` | `close`, `reopen`, `unpin`, `list`, `unlist`; `pending`, `done`, `cancelled`, `failed` | `forum/ForumModeration.js:1846` | C; L | `actionCode`; `statusId` |
| `ForumExport` | `kind`; `state` | `site`, `personal`, `report-*`; `pending`, `complete` and more | partial | C; L | `kindCode`; `statusId` |
| `ForumDataRequest` | `kind`; `state` | `export`, `erasure`; `requested`, `running`, decided states | `forum/ForumOperations.js:903`, `:1003` | E; L | `requestTypeEnumId`; `statusId` |
| `ForumImportRun` | `stage` | `registered`, `staging`, `staged`, `importing`, `imported`, `reconciled`, `active`, `cancelled` | `ForumEnt` description | L | `statusId`, as `SmithyImportRun` has |
| `ForumImportMap` | `state` | `staged`, `imported`, `changed`, `failed`, partial | | L | `statusId`, as `SmithyImportMap` has |
| `ForumImportMapping` | `decision` | `map`, `create`, `inactive`, `grant`, `snapshot`, `deny`, `preserve`, `defer` | `ForumEnt` description | C | `decisionCode` |
| `ForumPoll` | `resultsPolicy` | `always`, `voted`, partial | | E | `resultsPolicyEnumId` |
| `ForumReaction` | `reactionKey` (in the key) | `like`, `thanks`, `insightful`, `agree`, `laugh` | `forum/Forum.js:3833` | C | Keep |
| `SmithySite`, `SmithyGroup` | `outsideRunApproval` (`text-short`) | `first`, `always`, `never` | `SmithyEnt` description | E | `outsideRunApprovalEnumId`; the rest of Smithy already uses enumerations and status items |
| `SmithySite` | `repositoryKind` (`text-short`) | `db`, `local` | the framework's `GitRepository.repositoryKind` | C | `repositoryKindCode`, with the framework's |
| `AudienceImportItem` | `proposedAction`, `outcome`, `matchReason` (`text-short`) | `add`, `match`, `skip`, `exclude`; `staged`, `pending`, `accepted`, `existing`, `refused`, `skipped`, `failed` | `ContactEnt:178-188` | C | `proposedActionCode`, `outcomeCode`, `matchReasonCode` |
| `AudienceImport` | `stateEnumId` | staged, applying, complete, partial, expired | `ContactEnt:158-163` | L | `statusId` |
| `SubscriptionRequest`, `AutomationSourceEvent`, `MarketingLeadCapture` | `statusEnumId` | pending, accepted, refused; filed to processed; pending, handed off, skipped, failed (with retry) | `ContactEnt:95-98`, `SegEnt` | L | `statusId` |
| `AutomationStepExecution`, `MarketingDecision` | `outcomeEnumId`, `decisionEnumId` | an outcome of one act | | E | Stay |
| `EdiControlSequence`, the EDI envelopes | `controlLevel`, `usageCode`, `functionalIdCode`, `versionCode`, `ackCode` | X12's own codes | `EdiEnt` | C | Right as they are; `controlLevel` to `controlLevelCode`. EDI's lifecycles are `statusId` already. |
| mr-boss registries | `ownerApp`, `purpose`, `aggregation`, `unitPolicy`, `resourceKind` (`text-short`); `version` | code-owned words; a descriptor's version | `mr-boss/entity/AdminEntities.xml` | C | `*Code`; `version` to `descriptorRevision`, with the plan's one name for a revision |

Built (December 16, #31, #32): the forum's and the public site's fields as the table classes them, with the forum's bare
`*Type` ids (`targetType`, `sourceType`, `mappingType`) as `*Code`; a lifecycle is a `StatusItem` of its own type with its
moves as `Default` flow transitions, and the forum's and public writers refuse a move the flow does not have
(`ForumCore.js` `checkStatusMove`, `ForumLifecycles.spec.js`); an enumeration's ids are a prefix and the word
(`FcvMembers`, `FwlWatchingFirstPost`); a `*Code` keeps its words. The forum's API keeps its words: parameters and answers
say `visibility: "members"`, `state: "pending"`, mapped to and from the ids in `ForumCore.js` (`idOf`, `wordOf`).
`ForumDelivery.channel` is `channelCode` (only `in-app` is left; the ledger's channel enumeration has no in-app value).
`ForumMemberState.dayKey` and `lastVisitDay` stay text days (the code compares them as `yyyy-MM-dd`), and
`PublicSitePage.pageRole` is `pageRoleEnumId` (`PublicSitePageRole`, the API keeping its words). The public and Smithy
fields map through `public/PublicWords.js`, which, like the forum's table, refuses a word it does not know; `SmithySite.repositoryKind` is `repositoryKindCode` while the framework's
`GitRepository.repositoryKind` is not yet renamed; `PublicAccessGrant.targetType` and `sourceType` stay (M3). The `*At`
fields of the new forum, public and Smithy entities are `*Date` (`expireDate` for an expiry); the forum's and the public
answers and parameters are renamed with them, while Smithy's answers keep their `*At` keys (the Dev AIDE and the
Forgejo-style API read them), as do the export archives and other stored formats. `ForumPostState.visibility` is `statusId`; a staff post is a shown post of a record
topic whose event is `RecInternal`, and every other forum post is written `RecPublic`; the party communications list leaves
out every forum post for a customer and the client record rule leaves out forum posts. Marketing:
`AudienceImport`, `SubscriptionRequest`, `AutomationSourceEvent` and `MarketingLeadCapture` have `statusId` (their old enumeration ids as status
ids), `AudienceImportItem`'s three fields and `EdiControlSequence.controlLevel` are `*Code`, and the mr-boss registries'
fields are `*Code` with `descriptorRevision`.

Three notes on the table:

- A forum or site member acts as a party, so the forum's actor fields are `*ByPartyId` (`deletedByPartyId`,
  `staffPartyId`, `createdByPartyId`), not Q9's `createdByUserId`. That is right for public members and should be the
  stated form for them; the public entities written by staff (`PublicSitePage`, the themes) use `*ByUserId`, typed
  `id-long` where a user id is `id`.
- The forum, public and Smithy lifecycles become status items by the dozen (about 20 status types). Their writers set
  a literal today and check transitions in code; a `StatusItem` gives the label and the audit, and the flows can stay
  in code until someone needs them configured.
- 78 relationships in `ForumEnt` point at five entities (`PublicSite`, `Party`, `ContactList`, `CommunicationEvent`,
  and the forum's own); none of the fields above has one. Most forum fields have no description, so the code is the
  only definition of their values.

- Built (December 16, 4E): `PublicSitePage`, `PublicTheme` and `PublicThemeRelease.createdByUserId` are `id` (they were
  `id-long`; each holds `ec.user.userId`); `SmithyGroupParty`'s index on site and party is `SMITHY_GROUP_PARTY_SITE`, as
  `SMITHY_GROUP_PARTY` was also the table's name on PostgreSQL. The JSON fields of 6.3 are `text-very-long` (type only).

## 7. The migration map

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `ContactListParty [contactListId, partyId, fromDate]` | `contactListPartyId` | Keep each period, status and consent history. Reconcile source keys in mailbox and audience joins. |
| `MarketSegmentParty [marketSegmentId, partyId, roleTypeId]` | `marketSegmentPartyId` | Preserve existing dates. Only restore earlier periods from reliable history. Report gaps, index by segment, party, role and validity and test a rejoin. |
| `MarketingCampaignParty [marketingCampaignId, partyId, roleTypeId, fromDate]` | `marketingCampaignPartyId` | Preserve the periods. Derive the campaign owner from an unambiguous organization role (#48). Retain that role's history and flag conflicts. |
| `ContactListEmail [contactListId, emailTypeEnumId, fromDate]` | `ContactListPolicy` | Split at the union of policy and template boundaries. Preserve each template type and gap. Resolve conflicts before enabling mail. `CONT_SUB_NOT` is `noticeEmailTemplateId`. Three fields are new: `unsubscribeVerifyEmailTemplateId` (`CONT_UNSUB_VER`), `unsubscribeNoticeEmailTemplateId` (`CONT_UNSUB_NOT`) and `outgoingEmailTemplateId` (`CONT_EMAIL_TEMPLATE`), with `wikiPageCategoryId`. A Java list with a different category on two types is reported. `unsubscribeConfirmationRequired` is Y where a `CONT_UNSUB_VER` row is in effect: today the row itself makes an unsubscribe wait for a confirmation (`party/ConsentServices.xml:836`), so moving only the template would end that. |
| `MarketingCampaignNote [marketingCampaignId, noteDate]` | `CommunicationEvent` with `CommunicationEventRecord [communicationEventId, mantle.marketing.campaign.MarketingCampaign, marketingCampaignId]` | A Comment event: `entryDate` the note's date, the body its text, no author, audience internal. |
| `TrackingCodeVisit [trackingCodeId, visitId, fromDate]` | `trackingCodeVisitId` | Preserve every visit and the original time. Keep writing (R25). |
| `TrackingCodeOrder` | Same key | Copy and retain the writer (R25). |
| `TrackingCodeOrderReturn`, `MarketInterest` | Retire (R2) | Report exclusions. |
| `ContactList`, `MarketSegment` and its three rule entities, `TrackingCode`, `ContactListCommStatus` | Unchanged keys | One to one; the added fields empty. For unresolved ownership use adoption (`marketing/MarketingAdoption.js`). A Java `TrackingCode` has no `publicCode`, so it has no public URL until one is stored. |
| `MarketingCampaign [marketingCampaignId]` | Same key and a separate summary | Reconcile ownership under #48. Preserve legacy `numSent` as source evidence. Populate the summary from verified delivery and lead facts with its own computation date. |

For supplied extensions, merge forum settings by the union of full keys. Preserve missing groups, explicit
`None`, consent withdrawals and bounce evidence. Flag uncertain stops for review and prevent mail while
unresolved. Map any supplied campaign preparations, posts, variants and recipients by verified preparation.
A revision alone may be ambiguous. Hold dependent releases until reconciled. Import never queues a send.

## 8. Size of the work

Re-estimate segment party periods, template boundaries, site isolation and recovery by delivery channel.
Include repeated preparation, campaign summaries, inherited preferences and all readers of the old keys.
The original file counts below measure references and include paths already fixed where noted.

Files that name each entity (services and scripts, screens and templates, data, tests), by word match in the
components; definitions left out. Rust names none of them outside tests.

| Change | Entities | Service | Screen | Data | Test |
|---|---|---|---|---|---|
| Period id | `ContactListParty` and membership joins | 29 (about 10 write) | 2 | 4 | 53 |
| Sequenced id | `MarketingCampaignParty` | 6 | 0 | 2 | 2 |
| | `ContactListEmail`, `ContactListPolicy` | 10 | 1 | 1 | 7 |
| | `MarketSegmentFilter`, `MarketingPageSpace`, `PublicSiteNavigationVersion` | 4 | 0 | 1 | 3 |
| | `EdiControlSequence` | 1 | 0 | 0 | 0 |
| Notes | `MarketingCampaignNote`, `ForumReviewNote` | 3 | 0 | 0 | 0 |
| Content | `CampaignAsset`, `CampaignSendContent` | 13 | 0 | 0 | 1 |
| Approval | `MarketingDecision` | 5 | 0 | 1 | 4 |
| Deliveries | `ForumOutbox`, `ForumDelivery` | 12 | 0 | 0 | 21 |
| | `ForumOptOut`, `ForumDeliveryPreference`, `ForumPreference` | 15 | 0 | 0 | 5 |
| Legacy tracking and list status | `TrackingCodeVisit`, `TrackingCodeOrder`, `ContactListCommStatus` | 10 | 0 | 0 | 4 |
| JSON to rows | `CampaignSend` (the audience) | 20 name it, 2 read the field | 6 | 2 | 26 |
| Status and audience | `ForumPostState` | 18 | 0 | 0 | 17 |
| | `PublicSiteParty` | 9 | 0 | 0 | 34 |
| | `PublicSite` (`state`, `registrationMode`) | 48 name it | 3 | 1 | 78 |
| Receipts, runs, tags | `ForumOperationReceipt`, `ForumJobRun`, `ForumJobItem`, the three tag entities | 22 | 0 | 0 | 13 |
| Record references | `PublicAccessGrant`, `PublicDiscussionLink` | 16 | 1 | 1 | 5 |

The string-field renames of section 6 and the key renames of K3 touch nearly every script of `forum/` (23 files,
about 22,800 lines), `public/` (11) and `smithy/` (22), and their specs. They are mechanical, and the forum's scripts
build entity and field names from literals, so a rename there is a search by string, not by reference.

## 9. Corrections to the first pass

- **Tracking (M10)** is not a legacy model beside a new one with separate writers. The new code writes
  `TrackingCodeVisit` and `TrackingCodeOrder` beside its own rows and reads neither. The 21 mentions counted are
  those writes and comments.
- **`TrackingCodeVisit` and `ContactListEmail`** are not dated associations (appendix): an event keyed by its time,
  and a dated settings row.
- **`MarketSegmentParty`** needs periods for as-of reads despite the absence of a date in its key.
- **M7.** `CampaignRecipient` is a selection and a claim that hands off to `MessageDelivery`, not a delivery queue.
  `ForumDelivery` is two things, a member's in-app notifications and a mail ledger of its own.
- **M8.** `ForumJobRun` does not repeat `ServiceJobRun`; three of the domain's tokens are keyed by their hash.
- **M9.** `MarketingVocabulary` is an organization's view of an enumeration for two of its kinds only. List
  subscriptions already write `PartyConsent`; the forum is the sender that does not.
- **M5.** `MarketingDecision` held the request and the decision in one entity, with one step (now on the one model:
  kinds `MakCampaign`, `MakSend`, `MakAutomation`, `MakPage`); the public side's
  decisions (a group request, an import's two approvals, an erasure) have a site's roles as approvers and do not fit
  an organization's approval model.
- **D1.** `PublicSite` has no organization; a site's app mounts target one each. `siteId` behaves as a scope column
  (never updated). `MarketingCampaign.organizationPartyId` can change.
- **Legacy code.** None of the legacy marketing entities checked had a service or screen in Moqui Java; MR Moqui's
  Marketing is their first code. "Named 217 times" for `ContactListParty` is 29 service files, about ten of which
  write it.
- **Names.** Twelve of the model's 23 bare `state` fields are here (ten in the forum, two in public), all typed
  `id` with no relationship.

**Decisions and proposals from this read**

1. Keep campaign and list membership periods under sequenced ids.
2. Keep the as-of preview and disclose remaining limitations of each source.
3. Forum email and digests go through `MessageDelivery`. Share suppression and preserve consent by site and purpose (R11).
4. Split `ForumPostState.visibility` into status and audience (#32). Keep `ForumReviewNote` separate (#38).
5. Merge `ForumDeliveryPreference` into `ForumPreference` with independent inheritance per group.
6. Roles on a site, a conversation and a group: `roleEnumId` for the new entities, the legacy `roleTypeId` left.
7. Keep both tracking writers (R25). Move the unsubscribe lookup before stopping `ContactListCommStatus` writes (#47).
8. A campaign's organization as the field alone, the `MarketingOrganization` party row gone; a list's templates on
   `ContactListPolicy`, `ContactListEmail` gone.
9. Apply a site visibility rule in the record registry (#49).
10. Sequence each successful `CampaignSendPreparation`. Use `MarketingCampaignSummary` for recomputed totals.
11. Retire `TrackingCodeOrderReturn` and `MarketInterest` (R2).
12. With R8: the forum's receipt needs a key scoped by actor and action and a scope that is a site.

**Not checked:** the automation services (`marketing/MarketingAutomations.js`) beyond their calls to the segment
evaluation, and the automation entities' fields past the inventory; the code paths of `MarketingLeadCapture`,
`CampaignCost.operationKey`, `SubscriptionRequest.requestKey` and `AudienceImport.importKey`; the forum's three other
direct sends; `ForumPolicy.config`'s content; the values of `ForumTrackingMode.mode`, `PublicTheme.engine` and the
sets marked partial; the resolvers of the five redirect tables; `PublicSitePage` against the framework's `WikiPage`
beyond its definition (it binds an exact page version to a site, route and publication window, and adds no content
of its own); the Smithy scripts (its entities already use enumerations and status items, so only its definitions and
keys were read); the EDI services beyond the control sequence and the code lookups, and `EdiInterchange` and
`EdiDocument` against `SystemMessage` beyond their definitions (they refer to it by `systemMessageId` and repeat its
order, shipment and invoice ids as typed fields); the screens of mr-pass and mr-marble; the `.qvue` templates; chat's
reactions and polls against the forum's; the view entities beyond their member lists.
