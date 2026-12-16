# Mechanical changes

The December 12 scan listed candidates for Q9, D2 and D3 of [Data-Model-Review](../Data-Model-Review.md).
The counts below describe that scan. A + marks a field the port added to a legacy entity. Existing Java field
names stay. Apply the domain decisions first, including moves, conversions, retirements and fixes already made.

For F1, regenerate against each merged component set. Identify findings by rule, entity and field. Record the
old and new owner, type, storage name, conversion and any justified exception. Compare results before and after
each change. Remove a finding only after checking consumers, including extension definitions, views, indexes,
seed data, import maps, form bindings and serialized field names. Map public parameters explicitly.

Use that baseline to reject new violations of proven rules during cleanup. Report heuristic findings for
review. Preserve existing references to deprecated fields and block new ones. The inventory below uses the
old owners. Apply the campaign preparation's digest and file renames on `CampaignSendPreparation`, and
rename `LlmUsageDaily.source` with its new key (R31). Distinguish a business revision from `lastUpdatedStamp`.
Check declared creation stamps on inserts only, including trusted imports with unavailable history.

- Check the unit and time zone of numeric instants. Verify UTC round trips, boundary dates and nulls. Keep a
  business day distinct from an instant. Use `expireDate` for expiration.
- For a polarity change map true, false and unset, including defaults and query predicates.
- For ids preserve business uniqueness and lookup indexes. Verify the target and key order. Use a logical
  relationship (`one-nofk` where appropriate) across database groups and reconcile the references during import.

## `*At` to `*Date` (93)

A date-time named `*At`. An integer one (milliseconds) also changes type to `date-time`; `createdAt` becomes
`createdDate`. Two of the 93 are out of the list: `VaultLease.expiresAt` and `VaultKeyCheck.checkedAt` are among the
bytes a signature covers (`crates/moqui-vault/src/lease.rs:87`, `fingerprint.rs:90`), so they stay integers, named
`expireMillis` and `checkedMillis`.

| Domain | Entity and field, with the new name or type |
|---|---|
| Accounting | `PaymentGatewayAccessToken.expiresAt` → `expireDate` (type: date-time) |
| Marketing-Public | `ForumAttachment.expiresAt` → `expireDate`; `ForumBookmark.createdAt` → `createdDate`; `ForumBookmark.remindAt` → `remindDate`; `ForumBookmark.remindedAt` → `remindedDate`; `ForumCursor.expiresAt` → `expireDate`; `ForumDataRequest.createdAt` → `createdDate`; `ForumDataRequest.decidedAt` → `decidedDate`; `ForumDelivery.dueAt` → `dueDate`; `ForumDelivery.startedAt` → `startedDate`; `ForumDeliveryPreference.optOutAt` → `optOutDate`; `ForumDigestState.lastSentAt` → `lastSentDate`; `ForumDraft.updatedAt` → `updatedDate`; `ForumExport.createdAt` → `createdDate`; `ForumExport.expiresAt` → `expireDate`; `ForumHeldMail.createdAt` → `createdDate`; `ForumHeldMail.expiresAt` → `expireDate`; `ForumHeldMail.noticeSentAt` → `noticeSentDate`; `ForumImportMapping.decidedAt` → `decidedDate`; `ForumImportRun.createdAt` → `createdDate`; `ForumInboundReceipt.createdAt` → `createdDate`; `ForumJobRun.createdAt` → `createdDate`; `ForumMailRoute.createdAt` → `createdDate`; `ForumMemberPreference.expiresAt` → `expireDate`; `ForumMemberState.lastPostedAt` → `lastPostedDate`; `ForumMemberState.lastReadAt` → `lastReadDate`; `ForumMemberState.trustSetAt` → `trustSetDate`; `ForumModerationAction.createdAt` → `createdDate`; `ForumOptOut.expiresAt` → `expireDate`; `ForumOutbox.createdAt` → `createdDate`; `ForumParticipant.addedAt` → `addedDate`; `ForumParticipant.archivedAt` → `archivedDate`; `ForumParticipant.endedAt` → `endedDate`; `ForumPermalink.createdAt` → `createdDate`; `ForumPolicy.createdAt` → `createdDate`; `ForumPoll.closesAt` → `closesDate`; `ForumPollVote.votedAt` → `votedDate`; `ForumPostRevision.editedAt` → `editedDate`; `ForumPostState.deletedAt` → `deletedDate`; `ForumPostState.textRemovedAt` → `textRemovedDate`; `ForumReaction.createdAt` → `createdDate`; `ForumReplyToken.expiresAt` → `expireDate`; `ForumReplyToken.revokedAt` → `revokedDate`; `ForumRetentionPolicy.updatedAt` → `updatedDate`; `ForumReviewItem.claimExpiresAt` → `claimExpireDate`; `ForumReviewItem.createdAt` → `createdDate`; `ForumReviewNote.createdAt` → `createdDate`; `ForumReviewReport.createdAt` → `createdDate`; `ForumRule.createdAt` → `createdDate`; `ForumTag.createdAt` → `createdDate`; `ForumTagAlias.createdAt` → `createdDate`; `ForumTopicTimer.dueAt` → `dueDate`; `ForumTopicUser.archivedAt` → `archivedDate`; `ForumTrackingMode.effectiveAt` → `effectiveDate`; `PublicAccessGrant.createdAt` → `createdDate`; `PublicAccessGrant.revokedAt` → `revokedDate`; `PublicDiscussionLink.createdAt` → `createdDate`; `PublicDiscussionLink.detachedAt` → `detachedDate`; `PublicSiteInvitation.expiresAt` → `expireDate`; `PublicSiteInvitation.redeemedAt` → `redeemedDate`; `PublicSiteInvitation.revokedAt` → `revokedDate`; `PublicSiteParty.joinedAt` → `joinedDate`; `PublicSubscriptionBinding.createdAt` → `createdDate`; `SmithyAccount.claimedAt` → `claimedDate`; `SmithyAgreementSignature.checkedAt` → `checkedDate`; `SmithyGithubLink.provenAt` → `provenDate`; `SmithyGroup.createdAt` → `createdDate`; `SmithyGroup.decidedAt` → `decidedDate`; `SmithyGroup.hiddenAt` → `hiddenDate`; `SmithyImportRun.createdAt` → `createdDate`; `SmithyImportRun.finishedAt` → `finishedDate`; `SmithyIssue.createdAt` → `createdDate`; `SmithyMergeRequest.agreementCheckedAt` → `agreementCheckedDate`; `SmithyMergeRequest.createdAt` → `createdDate`; `SmithyMergeRequest.runApprovedAt` → `runApprovedDate`; `SmithyPathRedirect.createdAt` → `createdDate`; `SmithyRedirect.createdAt` → `createdDate`; `SmithyReleaseAsset.createdAt` → `createdDate`; `SmithyRepository.createdAt` → `createdDate`; `SmithyRepository.hiddenAt` → `hiddenDate` |
| Framework-Core | `AccountAttempt.expiresAt` → `expireDate`; `DelegatedSession.expiresAt` → `expireDate`; `DelegatedSession.issuedAt` → `createdDate`; `DelegatedSession.revokedAt` → `revokedDate`; `RegistrationChallenge.consumedAt` → `usedDate`; `RegistrationChallenge.expiresAt` → `expireDate`; `SsoHandoff.codeExpiresAt` → `codeExpireDate`; `SsoHandoff.consumedAt` → `usedDate`; `SsoHandoff.expiresAt` → `expireDate` (type: date-time) (type: date-time); `VaultRecoverySession.expiresAt` → `expireDate` (type: date-time); `VerifiedAddress.verifiedAt` → `verifiedDate` |

## Expiry to `expireDate` (19)

The other spellings of an expiry, apart from `*At` above.

| Domain | Entity and field, with the new name or type |
|---|---|
| Party | `UserInvitation.expiresDate` → `expireDate` |
| Accounting | `JournalPreview.expiresDate` → `expireDate`; `PaymentReview.expiresDate` → `expireDate` |
| Product | `AssetRevaluationPreview.expiresDate` → `expireDate`; `ProductCostCalculation.expiresDate` → `expireDate` |
| Framework-Core | `EdgeQueueItem.leaseExpiresDate` → `leaseExpireDate`; `IngestKey.expiresDate` → `expireDate`; `SignatureReplay.expireStamp` → `expireDate` (type: date-time) |
| Framework-Content | `EmailServerAccessToken.expiresDate` → `expireDate`; `ResourceLock.expiresDate` → `expireDate`; `SqlRunToken.expireTime` → `expireDate` |
| Framework-Comms | `CallLink.expiryDate` → `expireDate`; `ChatBridgeDelivery.leaseExpiresDate` → `leaseExpireDate`; `ChatInviteLink.expiryDate` → `expireDate`; `ChatPushJob.leaseExpiresDate` → `leaseExpireDate`; `ChatScheduledMessage.leaseExpiresDate` → `leaseExpireDate`; `LlmQuotaReservation.expiresDate` → `expireDate`; `PushOutbox.leaseExpiresDate` → `leaseExpireDate`; `SipRegistration.expiresDate` → `expireDate` |

## On or off to `disabled` (19)

The meaning inverts: `enabled` Y becomes `disabled` N or empty. Each needs its readers changed with it.

| Domain | Entity and field, with the new name or type |
|---|---|
| Accounting | `PaymentGatewayOrganization.isEnabled` → `disabled` |
| Product | `ProductIdentifierPolicy.enabled` → `disabled` |
| Request | `PlanSchedule.active` → `disabled` |
| Marketing-Public | `ForumMailRoute.enabled` → `disabled`; `ForumRule.enabled` → `disabled`; `PublicSiteApp.enabled` → `disabled` |
| Framework-Core | `RecoveryPolicy.enabled` → `disabled`; `ScrapeTarget.enabled` → `disabled`; `SyntheticCheck.enabled` → `disabled` |
| Framework-Content | `DefinitionGitSync.enabled` → `disabled`; `EmailOutOfOffice.enabled` → `disabled`; `EmailRule.enabled` → `disabled`; `GitRepositoryMirror.enabled` → `disabled`; `GitRunnerPool.enabled` → `disabled`; `GitWebhook.active` → `disabled` |
| Framework-Comms | `AgentCodeHostAccount.enabled` → `disabled`; `AgentDeviceHost.enabled` → `disabled`; `AgentProviderInstance.enabled` → `disabled`; `AgentUsageLimitSource.enabled` → `disabled` |

## Free text to `comments` (15)

A field of remarks on a row. A note entity's own text (`noteText` of a `*Note`) is not in this list.

| Domain | Entity and field, with the new name or type |
|---|---|
| Accounting | `CollectionPromise.note` → `comments` |
| Request | `ArticleFeedback.comment` → `comments`; `FeedbackFollowUp.note` → `comments` |
| People | `EmploymentOffer.note` → `comments` |
| Marketing-Public | `ForumBookmark.note` → `comments`; `SmithyRedirect.note` → `comments` |
| Framework-Content | `DefinitionVersion.note` → `comments`; `ResourceShare.note` → `comments`; `WikiPageReview.note` → `comments` |
| Framework-Comms | `AgentCodePolicy.note` → `comments`; `AgentExperiment.notes` → `comments`; `AgentHarnessManifest.note` → `comments`; `ChatJoinRequest.note` → `comments`; `XmppRemoteDomain.note` → `comments` |

## `*Digest` and `*Fingerprint` to `*Hash` (40)

| Domain | Entity and field, with the new name or type |
|---|---|
| Party | `ExternalAccessCapability.tokenDigest` → `tokenHash`; `FormSubmission.payloadDigest` → `payloadHash`; `GeoPointProvenance.addressFingerprint` → `addressHash` |
| Accounting | `JournalPreview.inputFingerprint` → `inputHash`; `PaymentReview.inputFingerprint` → `inputHash`; `PortalPaymentAttempt.returnKeyDigest` → `returnKeyHash`; `PostingOperation.previewFingerprint` → `previewHash` |
| Order | `StoreCartAccess.capabilityDigest` → `capabilityHash`; `StoreCartAccess.recoveryTokenDigest` → `recoveryTokenHash`; `StoreCheckout.optInCodeDigest` → `optInCodeHash`; `StoreCheckout.returnKeyDigest` → `returnKeyHash` |
| Product | `AssetRevaluationPreview.inputFingerprint` → `inputHash`; `ProductCatalogOperation.inputFingerprint` → `inputHash`; `ProductCostCalculation.inputFingerprint` → `inputHash`; `ProductStandardCost.inputFingerprint` → `inputHash`; `ProductStandardCostComponent.sourceFingerprint` → `sourceHash`; `ProductStoreFeedBuild.artifactDigest` → `artifactHash` |
| Work | `EventRegistration.credentialDigest` → `credentialHash`; `EventReservation.returnKeyDigest` → `returnKeyHash`; `MethodReleaseDecision.inputFingerprint` → `inputHash`; `WorkEffortParty.invitationDigest`+ → `invitationHash` |
| Request | `ArticleFeedback.nonceDigest` → `nonceHash` |
| Marketing-Public | `CampaignSend.resultDigest` → `resultHash`; `PublicTheme.validationDigest` → `validationHash`; `PublicThemePreview.tokenDigest` → `tokenHash`; `PublicThemeRelease.manifestDigest` → `manifestHash`; `PublicThemeRelease.validationDigest` → `validationHash`; `SubscriptionRequestToken.tokenDigest` → `tokenHash` |
| Framework-Core | `AcmeChallenge.keyAuthDigest` → `keyAuthHash`; `AppInstance.imageDigest`+ → `imageHash`; `AppInstance.linkKeyFingerprint`+ → `linkKeyHash`; `ClusterMember.certFingerprint` → `certHash`; `ClusterMember.sessionKeyFingerprint` → `sessionKeyHash`; `ClusterMember.sshHostKeyFingerprint` → `sshHostKeyHash`; `EdgeClient.keyFingerprint` → `keyHash`; `SystemMessageRemote.sshHostKeyFingerprint`+ → `sshHostKeyHash`; `TransferBatch.inputFingerprint` → `inputHash` |
| Framework-Content | `EmailServerAccessToken.refreshTokenDigest` → `refreshTokenHash`; `GitRepositoryMirror.hostKeyFingerprint` → `hostKeyHash` |
| Framework-Comms | `LocationShareAudience.tokenDigest` → `tokenHash` |

## A file's SHA-256 to `contentHash` (5)

These five were added by hand for #53. Verify the algorithm, representation and exact stored bytes before
carrying a value over. Keep a business action's link to the retained version. A hash alone cannot retrieve it.

| Domain | Entity and field, with the new name or type |
|---|---|
| Work | `WorkEffortContent.contentChecksum`+ → `contentHash` |
| Marketing-Public | `ForumExport.checksum` → `contentHash`; `ForumImportRun.checksum` → `contentHash`; `SmithyReleaseAsset.sha256` → `contentHash` |
| Framework-Comms | `ChatSticker.digest` → `contentHash` |

`GitRunArtifact.sha256`, `MapPackage.sha256` and `GeoDataImport.checksum` are in their domain files. Two need judgment:
`PublicThemeReleaseFile.digest` is the hash of a file's text, or of a binary file's bytes or base64 text by the
release's age. `ProductReviewImage.digest` covers base64 text and serves in the public address. Preserve lookup
compatibility and compute the bytes' hash separately. Keep rendered HTML hashes distinct as well.

## The `Flag` and `Indicator` suffixes (15)

Proposed as `isX`; a bare word is also allowed where it reads better. Outside this list, the lint's other Mantle
suffixes are legacy Java fields and keep their names (`InvoiceItem.taxableFlag`, `Payment.presentFlag`, `swipedFlag`, the
four `EmplPosition` flags, `AcctgTransEntry.debitCreditFlag`, `BudgetRevisionImpact.addDeleteFlag`), except the port's
`AcctgTransTemplateEntry.debitCreditFlag`, built (December 16) as `debitCredit` (D or C), which the journal services still
take and answer as `debitCreditFlag`, the journal line's name.

| Domain | Entity and field, with the new name or type |
|---|---|
| Party | `SupplierProfile.selfBillingIndicator` → `isSelfBilling` |
| Accounting | `PaymentRunItem.selectedIndicator` → `isSelected` |
| Order | `CountSchedule.blindIndicator` → `isBlind`; `SalesOpportunityStage.foldFlag`+ → `isFold`; `SalesPipeline.defaultFlag` → `isDefault` |
| Product | `InspectionReading.passIndicator` → `isPass`; `PhysicalInventory.blindIndicator`+ → `isBlind`; `PhysicalInventory.scrapIndicator`+ → `isScrap`; `PhysicalInventoryCount.extraIndicator`+ → `isExtra` |
| People | `EmplPositionClassSkill.requiredFlag`+ → `isRequired`; `PersonTraining.attendedFlag` → `isAttended` |
| Framework-Comms | `PhoneNumberFallback.voicemailFlag` → `isVoicemail`; `SipRegistration.outboundFlag` → `isOutbound`; `VoiceTrunk.registerFlag` → `isRegister` |

## JSON fields in a bounded column (82)

A field named `*Json` that is not `text-very-long`. Built (December 16) for the Mantle rows of the table, the 23 and
Mantle's `SystemMessageRemote.storeMappingJson`, the type alone (each already had the suffix, so no reader changed).

| Domain | Entity and field, with the new name or type |
|---|---|
| Party | `MessageDelivery.consentJson` → type: text-very-long; `MessageDelivery.parametersJson` → type: text-very-long; `MessageTemplateContent.variablesJson` → type: text-very-long |
| Accounting | `AccountingPeriodRun.sourceSelectionJson` → type: text-very-long; `StatementImport.warningsJson` → type: text-very-long |
| Order | `StoreCheckout.optInsJson` → type: text-very-long; `StoreCheckout.policyJson` → type: text-very-long; `StoreCheckout.reviewJson` → type: text-very-long; `StoreCheckout.snapshotJson` → type: text-very-long |
| Product | `ProductBom.legacyImportIssuesJson` → type: text-very-long; `ProductCatalogImportKind.fixedParametersJson` → type: text-very-long; `ProductStoreFeedBuild.errorsJson` → type: text-very-long; `ProductStoreFeedBuild.sampleJson` → type: text-very-long |
| People | `AttendanceImport.mappingJson` → type: text-very-long |
| Marketing-Public | `CampaignSend.audienceJson` → type: text-very-long; `CampaignSend.bucketCountsJson` → type: text-very-long; `CampaignSend.preparedAttachmentsJson` → type: text-very-long; `CampaignSend.preparedVariablesJson` → type: text-very-long; `CampaignSend.variablesJson` → type: text-very-long; `ForumDraft.pollJson` → type: text-very-long; `ForumDraft.tagsJson` → type: text-very-long; `SmithyImportRun.countsJson` → type: text-very-long; `SmithyImportRun.cursorJson` → type: text-very-long |
| Framework-Core | `EdgeClient.setupJson` → type: text-very-long; `EdgeReplicaConflict.pkJson` → type: text-very-long; `EdgeReplicaValue.pkJson` → type: text-very-long; `MonitorIncidentCause.contradictingJson` → type: text-very-long; `MonitorIncidentCause.supportingJson` → type: text-very-long; `MonitorIncidentEvidence.detailJson` → type: text-very-long; `RecoveryAction.requestJson` → type: text-very-long; `RecoveryAction.undoJson` → type: text-very-long; `RecoveryAdapter.headerPropertiesJson` → type: text-very-long; `RecoveryDecision.rationaleJson` → type: text-very-long; `RecoveryPolicy.contactJson` → type: text-very-long; `RecoveryPolicy.ladderJson` → type: text-very-long; `RecoveryVerification.checksJson` → type: text-very-long; `SystemMessageRemote.storeMappingJson`+ → type: text-very-long; `TransferTarget.columnsJson` → type: text-very-long; `TransferTarget.fixedValuesJson` → type: text-very-long; `TransferTarget.optionsJson` → type: text-very-long |
| Framework-Content | `AlertInstance.labelsJson` → type: text-very-long; `DevAideServer.envPriorJson` → type: text-very-long; `EmailRemoteChange.changeJson` → type: text-very-long; `EmailUserChange.changeJson` → type: text-very-long |
| Framework-Comms | `AgentApproval.recordRefsJson` → type: text-very-long; `AgentDatasetItem.metadataJson` → type: text-very-long; `AgentDefinition.a2aSkillsJson` → type: text-very-long; `AgentMcpServer.authJson` → type: text-very-long; `AgentMcpUserToken.tokenJson` → type: text-very-long; `AgentMessage.metadataJson` → type: text-very-long; `AgentMessagePart.metadataJson` → type: text-very-long; `AgentPushConfig.authenticationJson` → type: text-very-long; `AgentQuestion.choicesJson` → type: text-very-long; `AgentRemoteA2a.authJson` → type: text-very-long; `AgentScore.judgeJson` → type: text-very-long; `AgentScorer.configJson` → type: text-very-long; `AgentSkill.frontMatterJson` → type: text-very-long; `CallLeg.qualityJson` → type: text-very-long; `ChatBridge.healthJson` → type: text-very-long; `ChatComposerSuggestion.suggestionsJson` → type: text-very-long; `ChatDeviceKey.keyJson` → type: text-very-long; `ChatEventExternal.metadataJson` → type: text-very-long; `ChatMessageReminder.screenPathJson` → type: text-very-long; `ChatRoomBridge.metadataJson` → type: text-very-long; `ChatRoomChange.changeJson` → type: text-very-long; `ChatRoomMenuLink.linksJson` → type: text-very-long; `ChatScheduledMessage.recordsJson` → type: text-very-long; `ChatScheduledMessage.screenPathJson` → type: text-very-long; `ChatUserChange.changeJson` → type: text-very-long; `LlmEndpoint.headersJson` → type: text-very-long; `LlmLocalModel.settingsJson` → type: text-very-long; `LlmModel.apiConfigJson` → type: text-very-long; `LlmModel.reasoningJson` → type: text-very-long; `MapLayer.rasterJson` → type: text-very-long; `MeshRadio.keyRequestJson` → type: text-very-long; `MeshRadio.testRequestJson` → type: text-very-long; `OvertureImport.changesJson` → type: text-very-long; `SmsSpamNumber.lastReasonsJson` → type: text-very-long; `SmsSpamNumber.lookupJson` → type: text-very-long; `SmsSpamVote.filteredJson` → type: text-very-long; `VoiceTrunk.authJson` → type: text-very-long; `XmppPushRegistration.optionsJson` → type: text-very-long |

## Lists of ids in `text-medium` (22)

The original scan found columns limited to 255 characters on some databases. S4 has since widened the two
`BusinessDataset` fields. Where these select records, use the domain's join rows with ordering and uniqueness as required. Reserve
wider text for a documented opaque value or snapshot. Check for source truncation before conversion and report
unresolved ids. A wider column cannot recover a truncated list. Built (December 16) for Party, Order, Request, People's
`electedComponentIds` and Marketing-Public as their domain files decide: six joins and eight `text-long` lists; and for
the framework (December 16): two joins, `CapabilityBundleArtifactFilter` and `CollabDocumentEditor`, and two `text-long`
lists, `offerUserIds` and `basemapLayerIds`.

| Domain | Entity and field, with the new name or type |
|---|---|
| Party | `FormPurpose.accessEnumIds` → a join entity, or type: text-long; `UserInvitation.bundleGroupIds` → a join entity, or type: text-long |
| Order | `ReturnPolicy.allowedReasonEnumIds` → a join entity, or type: text-long; `ReturnPolicy.allowedResponseEnumIds` → a join entity, or type: text-long |
| Request | `FeedbackDeliveryPolicy.requestCategoryIds` → a join entity, or type: text-long; `FeedbackDeliveryPolicy.requestTypeEnumIds` → a join entity, or type: text-long; `ServiceAssignmentRule.eligiblePartyIds` → a join entity, or type: text-long; `ServiceQueue.offeredTypeEnumIds` → a join entity, or type: text-long; `SupportAppSetting.queueIds` → a join entity, or type: text-long; `SupportAppSetting.typeEnumIds` → a join entity, or type: text-long; `SupportAppSetting.wikiSpaceIds` → a join entity, or type: text-long |
| People | `PayrollAssignment.electedComponentIds` → a join entity, or type: text-long; `PayrollInput.changedByUserIds` → a join entity, or type: text-long |
| Marketing-Public | `MetricRegistration.datasetIds` → a join entity, or type: text-long; `ReportCatalogEntry.metricIds` → a join entity, or type: text-long |
| Framework-Core | `CapabilityBundleArtifact.entityFilterSetIds` → a join entity, or type: text-long |
| Framework-Content | `BusinessDataset.conditionSeqIds` → a join entity, or type: text-long; `BusinessDataset.fieldSeqIds` → a join entity, or type: text-long; `CollabDocument.editorUserIds` → a join entity, or type: text-long |
| Framework-Comms | `CallQueueEntry.offerUserIds` → a join entity, or type: text-long; `MapPackage.basemapLayerIds` → a join entity, or type: text-long |

## Id fields with no relationship (1941)

Too many to list here; the lint reports each. By domain: Party 73, Accounting 169, Order 111, Product 167, Work 141,
Request 71, People 250, Marketing-Public 326, Framework-Core 130, Framework-Content 107, Framework-Comms 396. The most
common: `createdByUserId` 79, `userId` 66, `organizationPartyId` 65, `partyId` 35, `changedByUserId` 26, `siteId` 24,
`currencyUomId` 22, `partyRelationshipId` 20, `conversationId` 19, `statusId` 18, `approvedByUserId` 16, `runId` 14,
`state` 14, `targetId` 14, `quantityUomId` 13, `emailMessageId` 12, `operationKey` 12, `sourceId` 12, `productId` 10,
`departmentPartyId` 10, `workEffortId` 9, `requestedByUserId` 9, `decidedByPartyId` 9, `publishedByUserId` 9. Some of
these are not references at all (`state`, `operationKey`, `failureCode` typed as an id): the lint separates a wrong
type from a missing relationship.
