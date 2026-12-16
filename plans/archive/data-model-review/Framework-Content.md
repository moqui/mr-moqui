# Data model review: framework resources, screens, mail and tools

The domain read of [Data-Model-Review](../Data-Model-Review.md) for `moqui.resource`, `moqui.resource.wiki`,
`moqui.screen`, `moqui.screen.form`, `moqui.basic.email`, `moqui.basic.print`, `moqui.basic.client`, `moqui.report`,
`moqui.database`, `moqui.etl`, `moqui.devtools`, `moqui.dev`, `moqui.terminal` and `moqui.calc`: 165 entities, 43
legacy and 122 new. Read on 2026-12-12. Short paths: `FE/` is `runtime/components/base/framework/entity/`; `FS` is
`runtime/components/base/framework/service/org/moqui/resource/FileServices.xml`; `ECS` is
`runtime/components/base/framework/service/org/moqui/mail/EmailClientServices.xml`; `RFS` is
`runtime/components/addon/mr-boss/service/ironstone/shared/RecordFilesServices.xml`; `crates/` paths are from the
repository root. Section 10 lists what was not checked.

## 1. Summary

- Use period ids for mail access and aliases. S1 already moved terminal identities to user ids.
  The historical width analysis found the text keys fit MySQL's 3,072 bytes.
- K4 changed: the three drive tables keyed by a path are rewritten on a rename by one service and orphaned by every
  other way a file moves; `ResourceRecent` is disposable, `ResourceTagMember` and `ResourceFavorite` need a sequenced id.
  The legacy location keys (`SubscreensItem`, `FormConfigUser` and four more) stay, with a value rewrite in the ETL:
  the port renamed the components their locations name.
- The original inventory grouped six rebuilt, fourteen disposable and seven content-addressed entities.
  Apply R19 to each. Only verified rebuildable tables qualify for replacement. Runtime keys must
  remain compatible while members running different versions share them.
- Mail: the folder counts are the server's, not derived; no general extension of `EmailMessage`, one small one for the
  IMAP state; `EmailRemoteChange` already has the proposed retry fields.
- ETL: one mapping is one source to one target, a row at a time. The migration needs a key map, a set of ordered
  mappings, a composite lookup and a paged SQL source, none of which exist.
- S6 and B8 widened deployment hashes and Git object ids. B9 consolidated push mirrors. Verify the resulting
  catalog on the clean target and keep the single push implementation.
- Largest work: the CI status fields (20 code files), the report names, the K3 renames, the locks into `NamedLock`.

## 2. Keys

### 2.1 A class the plan lacks: tables that are not the record

Section 2 binds a table whose rows cannot be made again. Three kinds in this domain are different:

| Kind | Entities | What an upgrade may do |
|---|---|---|
| Rebuilt from another source | `DevArtifactFile`, `DevArtifact`, `DevArtifactRef`, `DevArtifactBinding` (from the components' files: "built in the background at startup, each file's rows replaced when a reload reads it again", `FE/DevToolsEntities.xml:15-18`); `GitPipelineSchedule` (written again from `ci.xml` whenever the default branch moves, `crates/moqui-git/src/ci/queue.rs:659-700`; its `lastCheckDate` is lost); `WikiPageLink` (indexed from the page's text at each write, `FE/ResourceEntities.xml:884-889`) | Replace the entity by one of a new name and build it again. |
| Disposable: a convenience, a cursor a client resets, or work in flight | `ResourceRecent`, `UserRecentRecord` (the latest 50 a user, `FE/ScreenEntities.xml:123-125`), `DevArtifactCall` (observed calls, `crates/moqui-core/src/devtools/calls.rs:17`), `DevDataLoadBaseline`, `EmailUserChange` and the log part of `EmailUserState` (a reader is told to reset, `FE/BasicEntities.xml:1227-1229`), `EmailOutOfOfficeSent`, `EmailServerAccessToken`, `GitRunLogChunk` (removed when the job ends, `FE/GitCiEntities.xml:139`), `ContentBlobUpload`, `ClientUpload`, `ClientRequestRef`, `SqlRunToken`, `GitReviewRefusal`, `GitLease` | Review migration disposition separately from compatibility. Keep shared runtime keys stable. |
| Content addressed: the key is a hash of the content | `GitObject [repositoryId, objectId]`, `GitLfsObject [repositoryId, oid]`, `ContentBlob [blobId]`, `ContentBlobChunk [storageKey, chunkSeq]`; and by reference `GitCommitPush`, `GitCommitStatus`, `GitRef.objectId` | Nothing: this is the content. The key never changes, but its width does when the hash does (2.4). |

F1 and F2 read `rebuilt="true"` and `runtime="true"` (F11, R19). For a verified rebuildable table,
recreate it from its source under a new name while old members use the old table. Never change a key
in place during mixed-version operation. A runtime table can be omitted from migration but must keep
compatible keys. An inventory label of “disposable” grants no exemption by itself.

Preserve `DevArtifactProject` (an administrator's list), `EmailFolder` (the UID state controls the next sync)
and `GitRepositoryPathRedirect`. None can be regenerated safely from other rows.

**The content database.** `DbResource`, `DbResourceFile`, `DbResourceFileHistory`, `ContentBlob`, `ContentBlobChunk`,
`ContentBlobUpload`, `GitObject`, `GitRef` and `GitLfsObject` are in the `content` group, which may be another
database; "no foreign key or view-entity crosses to another group, and only the resource implementations read and
write these entities" (`FE/ResourceEntities.xml:21-27`; `docs/Run-Deploy.md`, "Content database"). What follows:

- A relationship across the groups is `one-nofk` in both directions, and is today: `GitObject`, `GitRef` and
  `GitLfsObject` to `GitRepository` (`FE/ResourceEntities.xml:208-209`, `:239-240`, `:512-513`), `GitJobRun` and
  `GitRunArtifact` to `ContentBlob` (`FE/GitCiEntities.xml:117-120`, `:172`). The relationship is still needed: it is
  how `gc#ContentBlobs` knows what refers to a blob (`FE/ResourceEntities.xml:554-556`). Lint rule for F1: a
  relationship from or to a `content` entity from another group is never `one`.
- Section 2's "a new foreign key is unsafe" cannot arise across the groups. Inside the group it holds as written.
- No view, data document or entity filter can reach these rows, so a row that points at a file holds a location as
  text (`EmailMessageAttachment.attachmentLocation`, `RichTextImage.location`, Mantle's `contentLocation`), 255
  characters on MySQL. `RecordContent.contentLocation` is proposed `text-long` in [Party](Party.md); the framework's
  location fields should be the same type.
- Migration: a Java database has `DB_RESOURCE*` beside everything else. With the content database the transactional
  one (the default for an external database) nothing moves; with a separate one the three tables are copied to it
  first, and `migrate#DbResourceBlobs` moves large `fileData` to blobs (`FE/ResourceEntities.xml:45-49`).

### 2.2 Dated associations (Q1)

| Entity | Source key | Lookup | Target | Evidence |
|---|---|---|---|---|
| `EmailAccountUser` (new) | `[emailAccountId, userId, fromDate]` | `[emailAccountId, userId]` | `emailAccountUserId` | Every read is as of now: `ECS:112-113`, `:426-427`, `:627-628`, `:841-842`, `:2464-2465`, `:2911-2912`, `:3022`; `crates/moqui-mail/src/sync.rs:1505-1512`; `mr-mantle/service/mantle/party/CommunicationServices.xml:1821-1822`, `PartyServices.xml:502-503`. Nothing reads a member as of a message's date. |
| `TerminalSessionShare` | session and user after S1 | session, user | Keep pair | One immediate permission within a live session. Revisit if scheduling is introduced. |
| `ScreenPathAlias` | `[aliasPath, fromDate]` | path and validity | `screenPathAliasId` | Keep each redirect period and resolve the effective one (`screen/url.rs:651`). |

`WikiPageCategoryMember [wikiPageCategoryId, wikiPageId]` and `ResourceDriveMember` (a sequenced id) already have
the dates as fields.

Update mail permissions within a period by id. On regrant create another. Terminal session shares remain immediate.

| Service | Where | Case |
|---|---|---|
| `add#EmailAccountUser` | `ECS:904-914` | It updates the permission of a current row (`:904-909`), else creates one dated now (`:911-914`): a user removed (`:935-936`, `thruDate` set) and added again gets a second row. |
| Owner transfer | `ECS:875-876` | Ends the new owner's member rows; a later share back creates another. |
| `share#TerminalSession` | `crates/moqui-host/src/term/share.rs:85-120` | A share revoked (`:59-65`) and given again. |
| Demo data | `mr-boss/data/demo/56Accounting.xml:25-29`, `60ServiceOrdersAndKnowledge.xml:22-24`, `70Sales.xml:236-238` (`fromDate="0"`); `mr-boss/service/ironstone/comms/MailDemoServices.xml:292-294` | Drop the `fromDate` from the key in each row. |

### 2.3 Text that can change in the key (K4)

What the code does when the thing named is renamed or moved, and the proposal. "Keep" means the natural key stays.

| Entity and key | On a rename or move | Proposal |
|---|---|---|
| `ResourceFavorite [userId, driveId, path]`, `ResourceTagMember [tagId, driveId, path]`, `ResourceRecent [userId, driveId, path]` | **Rewritten by one service, orphaned by the rest.** `move#DriveMetadata` copies each row under the new path and deletes the old one, for the path and everything below it, reading every row of the drive to do so (`FS:1688-1697`); it is called by `rename#Resource` (`FS:1728`) and a move within a drive (`FS:1803`), and by nothing else in the tree. A move to another drive is a copy and a trash and carries none (`FS:1757-1765`). A trash leaves the rows (`FS:1913-1970`), so they come back with a restore and are orphans after `delete#TrashForever` (`FS:2032-2050`). A file changed by a push to a git drive's repository moves no row. The readers skip a row whose file is gone (`FS:1238-1246`, `:2412-2418`), and nothing removes one. | Built (December 15): `ResourceFavorite` and `ResourceTagMember` have a sequenced id (`resourceFavoriteId`, `resourceTagMemberId`), `path` as `text-long` beside a `pathHash` (2.4); `move#DriveMetadata` updates both in place (a rename, a move within a drive) and, when a row of the same user or tag is already at the new path (a trashed file's, kept for its restore), keeps that row and drops the moved one, which says the same of the same path; a trash leaves them, so a restore brings them back; `remove#DriveMetadata` deletes those of a path and below when its trash item is deleted for good or purged, unless something is at the path again; a move to another drive is a copy and a trash, and the copy starts with none. `ResourceRecent`: disposable (2.1); keep the key, and prune it (nothing does). A file id would be the real fix, but "a file of a git:// drive has no row of its own" (`FE/ResourceEntities.xml:611-613`), so the path is the only name a file has. |
| `ResourceDriveRecordFolder [driveId, folderPath]` | Never renamed: `folderPath` is a pattern (`party`, `asset/*/maintenance`) that the application's file services fix in code, loaded as seed data (`mr-boss/data/BossSetupData03CommonsAndPermissions.xml:95-121`). | Keep: a registry by a code-owned name. See 3.1 for its future under `RecordContent`. |
| `GitRepositoryPathRedirect [oldPathKey]` | Immutable by nature: the row is the old path. Written by `set#GitRepositoryPath` (`crates/moqui-git/src/service/hosting.rs:1088-1094`), read by the path lookup (`crates/moqui-git/src/server/path.rs:136`), and gone when a repository takes the path. `GitRepository` itself has `repositoryId` with a unique index on `repositoryPathKey` (`FE/ResourceEntities.xml:142`): the form K4 proposes. | Keep. |
| `GitRef [repositoryId, refName]`, `GitUpdateRef [updateId, refName]` | Immutable by nature: git has no rename of a ref; `changeType` is create, update, force or delete (`FE/ResourceEntities.xml:289`). | Keep. Width: 2.4. |
| `GitObject [repositoryId, objectId]`, `GitLfsObject [repositoryId, oid]`, `GitCommitPush [repositoryId, commitId]` | Immutable: a hash. | Keep. Width: 2.4. |
| `GitPipelineSchedule [repositoryId, pipelineName]` | Rebuilt: a pipeline renamed in `ci.xml` is a row deleted and a row created at the next move of the default branch (`crates/moqui-git/src/ci/queue.rs:685-700`). | Keep; rebuilt (2.1). |
| `GitLfsLock [lockId]`, unique `[repositoryId, lockPath]` | Already the proposed form. | Keep. |
| `DevArtifactFile [filePath]`, `DevArtifact [artifactId]`, `DevArtifactRef [filePath, refSeqId]`, `DevArtifactBinding [filePath, bindingSeqId]`, `DevArtifactCall [fromArtifactId, toArtifactId]` | Rebuilt per file by hash. `artifactId` is a name made of a kind and a location (`form:component://...#Name`, `FE/DevToolsEntities.xml:37-38`). | Keep; rebuilt or disposable (2.1). An id over 255 characters fails on MySQL (2.4). |
| `DevDataLoadBaseline [rootId, filePath]` | Orphaned: a renamed data file has no baseline, so its next load has no base for the three-way compare. | Keep; disposable. |
| `WikiPageAlias [wikiSpaceId, aliasPath]` (legacy) | Immutable by nature: the alias is the old path a moved page leaves (`FE/ResourceEntities.xml:886-888`; read at `.../resource/WikiServices.xml:104`, `:401`). `WikiPage` has `wikiPageId` and a unique `[wikiSpaceId, pagePath]` (`FE/ResourceEntities.xml:846`). | Keep. |
| `ScreenPathAlias` | Resolve by alias and date. | Stable id per period (§2.2). |
| `SubscreensItem [screenLocation, subscreenName, userGroupId]`, `SubscreensDefault [screenLocation, defaultSeqId]`, `ScreenDocument [screenLocation, docIndex]`, `FormConfigUser [formLocation, userId]`, `FormConfigUserType [formLocation, userId, configTypeEnumId]`, `FormListFindUserDefault [screenLocation, userId]` (all legacy) | **Orphaned**, and it has happened once: the key is a `component://` location (a form's is "the screen location, `.form_list$` or `.form_single$`, and the form name", `crates/moqui-core/src/screen/saved_finds.rs:105-106`), and the port renamed the components (`component://SimpleScreens/...` and `component://MarbleERP/...` to `component://mr-marble/...`, `mantle-usl` and `mantle-udm` to `mr-mantle`; `docs/dev/Moqui-Java-Migration.md`, "Component and repository renames"). Every such row of a Java database names a location that no longer exists. No code rewrites a row when a screen file moves. | Keep the keys: a location is the only identity a screen or a form in a file has, the tables are small, and a sequenced id would not stop the orphaning. The ETL rewrites the locations (section 7). After the release a screen file that moves orphans its rows the same way and nothing says so: proposed, a `moqui lint` check that reports rows whose location does not resolve. |
| `UserRecentRecord [userId, recordEntity, recordId]` | Orphaned by an entity rename; the writer checks the entity exists (`.../org/moqui/ui/HomeServices.js:187`). | Keep the key, disposable; rename `recordEntity` to `recordEntityName` (3.3). |
| `EmailOutOfOfficeSent [emailAccountId, toAddress]`, `EtlValueMapEntry [valueMapId, fromValue]`, `EmailTemplateAttachment [emailTemplateId, fileName]` (legacy), `ScreenThemeIcon [screenThemeId, textPattern]` (legacy), `ClientUpload [userId, uploadId]`, `ClientRequestRef [userId, serviceName, clientRef]` | The text is the identity of the row (an address replied to, a source value, a client's own reference). | Keep. |
| `TerminalSessionShare`, `TerminalOsAccount`, until S1 keyed by `username` and now by `[terminalSessionId, userId]` and `[userId]` | Before the fix: **a username is editable** (`runtime/components/base/tools/screen/System/Security/UserAccount/UserAccountDetail.xml:209`), and the OS account a host session runs as is found by the username alone (`crates/moqui-host/src/term/host.rs:427-436`). A renamed user loses the mapping and the shares; a user later given the old name runs host programs as the first user's OS account. `TerminalRecording.username` is its owner the same way (`FE/TerminalEntities.xml:66-68`, `:79`). | `TerminalOsAccount [userId]` with `osUsername`, `fromDate`, `thruDate` as fields (one OS account a user; the history is the audit log); `TerminalSessionShare [terminalSessionId, userId]`; `TerminalRecording.userId`. `TerminalSession` keeps `username` beside `userId` as the audit's copy. A security fix as well as a key change. |
| `DbFormField [formId, fieldName]` and the six below it (legacy) | A field is not renamed: a changed published field is a successor row (`replacesFieldName`, added by the port), and answers name `fieldName` as text (`FE/ScreenEntities.xml:647-653`). | Keep (section 3.8). |
| `Definition [definitionId]` and the report entities keyed by it | Immutable: the id is a name its author gives (`monitor-browser`), letters, digits and `_-.:` (`crates/moqui-report/src/definitions.rs:503-507`); the title is a field. | Keep. |

### 2.4 Key and field widths

`id` is VARCHAR(40), `text-short` 63, `text-medium` and `id-long` 255
(`runtime/components/base/framework/conf/MoquiDefaultConf.xml:2152-2168`); on MySQL a character is 4 bytes and an index
3,072. On Postgres `text-medium` is `TEXT` with no limit (`MoquiDefaultConf.xml:2404`),
so a value over 255 characters is stored there and refused on MySQL: the same data, two behaviors.

| Finding | Detail | Proposal |
|---|---|---|
| Every key of the domain fits | The widest: `AlertNotification [definitionId, contactId, groupId]`, three `id-long`, 3,060 bytes; `DbFormFieldEntOptsCond` 2,208; `UserRecentRecord`, `SubscreensItem`, `DbFormFieldAttribute`, `ClientRequestRef` 2,200; `DevArtifactCall`, `DefinitionReference`, `AlertInstance` 2,040; the path keys 1,340. | `AlertNotification` cannot take a fourth part: give it a sequenced id now (2.5). |
| A drive path is 255 characters in six entities | `path` on `ResourceShare`, `ResourceFavorite`, `ResourceTagMember`, `ResourceTrash`, `ResourceRecent`; no service checks the length (`FS`, searched for a limit). An upload writes a `ResourceRecent` row for each file (`FS:1381-1385`). | `text-long`. It cannot be indexed itself: on MySQL `text-long` is `TEXT` (`MoquiDefaultConf.xml:2300`, `:2338`), which takes an index only with a prefix length, and `create_index` writes none. So `pathHash`, the SHA-256 of the normalized path, `text-medium`: unique on `[userId, driveId, pathHash]` for a favorite and `[tagId, driveId, pathHash]` for a tag member, which keeps the uniqueness the old keys gave, and indexed as `[driveId, pathHash]` for a file's own rows. The service that moves a folder reads the drive's rows as now (`FS:1688-1697`) and writes both fields. Not checked: what MySQL does to an upload whose path is longer. |
| B8, before the fix to `text-medium` | `GitObject.objectId` (a key part), `deltaBaseId`, `GitRef.objectId`, `commitId`, `headCommitId`, `baseCommitId`, `mergeCommitId`, `oldObjectId`, `newObjectId`, `reviewedCommitId`, `lastCommitId`: 40 characters of SHA-1 today (the server advertises `object-format=sha1`, `crates/moqui-git/src/server/upload.rs:42`). Git's SHA-256 format is 64. | One dictionary type for an object id, 64 or more, before the release: a key type cannot change later. `versionName` has the same question: `text-short` in the framework and `id` (40) on Mantle's `PublicSitePage`, holding a commit id for a git drive. |
| A ref name is 255 characters | `GitRef.refName`, `GitUpdateRef.refName`. Not checked: whether the server refuses a longer ref before the insert. | State the limit in the receive check. |
| `GitDeployment.fetchTokenHash` | A hex SHA-256 token needs 64 characters (`crates/moqui-git/src/ci/token.rs:38-40`, `crates/moqui-git/src/ci/deploy.rs:1346-1366`). | S6 widened it to `text-medium`. Verify the physical column on import. |

### 2.5 A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `ReportScheduleRecipient` (new) | `[screenScheduledId, recipientKind, recipientId]`: `recipientKind` is `user` or `group` and `recipientId` either's id (`FE/ReportEntities.xml:83-90`) | The pair is a polymorphic reference in a key. | Built: `reportScheduleRecipientId`, with `userId` and `userGroupId` as two fields (the share field set, 3.7). The save, which replaces a schedule's rows whole, keeps each user and group once; a unique index would not hold, as one of the two is always empty. |
| `AlertNotification` (new) | `[definitionId, contactId, groupId]` | Yes today: one pending notification per rule, contact and group (`crates/moqui-report/src/alert.rs:885-904`). It is state of the evaluator, at the index limit. | Built: `alertNotificationId`, the three indexed unique (`ALERT_NOTIFY_UNIQUE`). |
| `AlertInstance` (new) | `[definitionId, seriesId]`, `seriesId` the SHA-256 of the series' labels (`crates/moqui-report/src/alert.rs:572`, `:850`) | Yes: the hash is the series. | Keep. |
| `FormConfigUserType` (legacy) | `[formLocation, userId, configTypeEnumId]` | Yes: one column layout per form, user and layout type (`crates/moqui-core/src/screen/saved_finds.rs:995`, `:1108-1179`). | Keep. |
| `ScreenColorSchemeColor` (new) | `[colorSchemeId, colorModeEnumId, colorName]` | Yes: a color's value in a mode. | Keep. |
| `GitCommitPush` (new) | `[repositoryId, commitId]` | Yes: the first push that brought the commit (`FE/ResourceEntities.xml:273-276`). | Keep. |

### 2.6 Key names shared with an unrelated entity (K3)

Extensions keep their parent's name and are not listed (`EmailOutOfOffice` and `EmailAccount`, `EmailServerAccessToken`
and `EmailServer`, `ScreenScheduledLock`, `CalcDocumentHead` and `AlertRuleLock` on `definitionId`, `GitRunnerUsage`
on `jobRunId`, `DbResourceFile`).

| Entity | Key now | Shared with | New name |
|---|---|---|---|
| `GitJobRun` (and `GitRunnerUsage`, `GitJobStep`, `GitRunLogChunk`, `GitRunTestFailure`) | `jobRunId` | the legacy `ServiceJobRun`, which keeps it; `EtlRun.jobRunId` means the service job's | `gitJobRunId` |
| `GitRunArtifact`, `DevArtifact` | `artifactId` | each other and `AgentArtifact`; one is an id and one a 255-character name | `gitRunArtifactId`, `devArtifactId` |
| `GitCiEnvironment` | `environmentId` | `InstanceEnvironment`, to which this entity also has `instanceEnvironmentId` | `gitCiEnvironmentId` |
| `ReportRecipientDelivery`, `AlertRecipientDelivery` | `deliveryId` | each other and six more | `reportRecipientDeliveryId`, `alertRecipientDeliveryId` |
| `ReportOccurrence` | `occurrenceId` | `StoreRenewalOccurrence` | `reportOccurrenceId` |
| `BusinessDataset` | `datasetId` | `AgentDataset`, `DatasetClass` | Keep: it is an extension of the `Definition` of the dataset; say so with a relationship, or name it `definitionId`. |
| `EtlRun` | `runId` | `AgentRun`, `ForumJobRun`; 33 fields in the model are named `runId` | `etlRunId` |
| `ResourceShare` | `shareId` | `AgentGuestShare`, `LocationShare` | `resourceShareId` |
| `ResourceTag` | `tagId` | `ForumTag` | `resourceTagId` |
| `ResourceLock` | `lockKey` | `LlmQuotaLock`, `CallLimitLock` (both go to `NamedLock`) | Keep after that merge. |
| `DatabaseAudit`, `DevAideAudit` | `auditId` | each other | `databaseAuditId`, `devAideAuditId` |
| `DevArtifactProject` | `projectId` | `AgentProject` | `devArtifactProjectId` |
| `TerminalRecording` | `recordingId` | `AgentPreviewRecording` | `terminalRecordingId` |
| `DevAideSetting` | `settingName` | `AgentCodeSetting` | Goes to `InstancePreference` (3.4). |
| `EmailUserState` | `userId` | An extension of `UserAccount`, as `ChatUserState` is. | Keep. |

Not shared, but not named for their entity, and free to fix now: `DatabaseJob.jobId`, `SavedQuery.queryId`,
`GridView.viewId`, `DatabaseConnection.connectionId`, `EtlMapping.mappingId`, `EtlValueMap.valueMapId`,
`DefinitionGitSync.syncId`, `GitLfsLock.lockId`, `GitUpdate.updateId`, `GitRepositoryMirror.mirrorId`,
`GitWebhook.webhookId`, `GitCiSecret.secretId`, `GitReviewRefusal.refusalId`, `ResourceTrash.trashId`,
`RichTextImage.imageId`, `ResourceDrive.driveId`, `ResourceDriveMember.driveMemberId`, `DevAideRoot.rootId`,
`DevAideServer.serverId`, `DevAideCredential.credentialId`, `DevAideTaskSource.taskSourceId`. `rootId` and
`serverId` are the ones most likely to collide later. Second parts: `CalcDocumentEdit.seq` to `editSeq`;
`GitJobStep.stepSeq`, `GitRunLogChunk.chunkSeq`, `ContentBlobChunk.chunkSeq` are named already.

Built (December 15): `gitJobRunId` on `GitJobRun` and the entities that name it (`GitJobStep`, `GitRunLogChunk`,
`GitRunTestFailure`, `GitRunnerUsage`, `GitRunArtifact`), `gitRunArtifactId`, `devArtifactId`, `gitCiEnvironmentId` (with
`GitPipelineRun`, `GitCiSecret` and `GitDeployment`), `reportRecipientDeliveryId`, `alertRecipientDeliveryId`,
`reportOccurrenceId` (with `ReportRecipientDelivery`), `etlRunId` (with `EtlRunError`), `resourceShareId`,
`resourceTagId` (with `ResourceTagMember`), `databaseAuditId`, `devAideAuditId`, `devArtifactProjectId`,
`terminalRecordingId`; `BusinessDataset` has a `one-nofk` relationship to its `ReportDefinition`. Of the free ones:
`ResourceDriveMember.resourceDriveMemberId`, `SavedQuery.savedQueryId`, `GridView.gridViewId`,
`GitLfsLock.gitLfsLockId`, `RichTextImage.richTextImageId` and `CalcDocumentEdit.editSeq`; the rest wait. The storage
names changed and the public ones did not: service parameters and answers, screen and REST parameters, the CI runner's
and the git LFS protocol's JSON keep `jobRunId`, `artifactId`, `environmentId`, `deliveryId`, `occurrenceId`, `runId`,
`shareId`, `tagId`, `auditId`, `queryId`, `viewId`, `driveMemberId`, `recordingId` and `projectId`, mapped where an answer
is made from a row (`get#EtlRun`, `find#SqlHistory`, `find#SavedQueries`, `find#GridViews`). A database made before this
batch is cleaned and loaded again (R28).

One name with two meanings: `ownerId` is a user on `Definition` (its relationship maps it to `UserAccount.userId`,
`FE/ReportEntities.xml`, `Definition`) and an opaque owner the application names, `id-long`, on `GitPipelineRun`,
`GitRunArtifact`, `GitCiSecret`, `GitCiEnvironment`, `GitRunnerPool` and `GitRunnerUsage` ("a group, an account",
`FE/GitCiEntities.xml:35-36`). Proposal: `Definition.ownerUserId` and `ScreenScheduled.reportOwnerUserId` (the name
ten other entities of the domain use), and `ownerKey` for the CI owner.

### 2.7 Extensions (K5)

| General entity | Fields | Proposal | Who reads and writes |
|---|---|---|---|
| `EmailMessage` (legacy, 27 added, `FE/BasicEntities.xml:676-724`) | Placement and mailbox state: `emailAccountId`, `emailFolderId`, `emailIdentityId`, `isRead`, `isFlagged`, `isAnswered`, `snoozedThruDate`, `archivedDate`, `scheduledSendDate`, `clientRef`, `lastSaveRef`; facts of any stored message: `messageDate`, `hasAttachment`, `snippet`, `messageSize`, `inReplyTo`, `referencesHeader` | **Stay.** The message list is one index, `[emailAccountId, emailFolderId, messageDate]` (`:752-753`), over fields a join would split between two tables; the quota is a sum of `messageSize` by account in a view on this entity (`:1091-1097`). In a deployment that uses the mail client nearly every row has them. | `ECS` (407 mentions of `emailAccountId`), `crates/moqui-mail`, and 84 other files. |
| | IMAP and POP state: `remoteUid`, `remoteFolderId`, `remoteUidl`, with the index `[remoteFolderId, remoteUid]` (`:758`) | **`EmailMessageRemote [emailMessageId]`, built.** Only the sync uses them: the crate's writes go through `store::update_fields`, which keeps these three on the remote row, and its reads through the view `EmailMessageAndRemote` (the message with the remote row joined optionally); `delete#LocalMessages` and `detach#LocalMessages` delete the row. `EmailRemoteChange` already repeats them for a deleted message (`:1203-1208`). | `crates/moqui-mail/src/sync.rs`, `remote.rs`. |
| | Send state: `sendError`, `sendOutcome`, `sendClaimDate`; the settlement `sendSettlement`, `sendSettledByUserId`, `sendSettledDate`, `sendSettledReason` | Stay: they are the outbound message's lifecycle beside `statusId`, for the system's messages as well as the client's (`crates/moqui-mail/src/implementation.rs:968-978`, `:998-1030`, `:1040-1060`), and the Outbox filters on them. Rename the settlement to match `MessageDelivery`'s `resolvedByUserId`, `resolvedDate`, `resolutionNote`: one spelling for "a person concluded what an uncertain send did". | `implementation.rs`, `ECS` (27 mentions of `sendClaimDate`), Admin's mail queue. |
| `ScreenScheduled` (legacy, 7 added, `FE/ScreenEntities.xml:30-56`) | `reportDefinitionId`, `reportOwnerId`, `paused`, `pausedReason`, `deliveryMode`, `recipientCap`, `versionNumber` | **Built: `ReportSchedule [screenScheduledId]`** with six of them (`reportOwnerId` as `reportOwnerUserId`); `paused` stays on `ScreenScheduled`, since a plain screen schedule is paused too (`ReportWrites.js` `store#ScreenSchedule`) and the legacy runner skips every paused row. As read: A report schedule is a user's transactional row with a revision, inside an entity marked `use="configuration"`; all seven are written by `crates/moqui-report/src/schedule.rs`, `delivery.rs` and `alert_delivery.rs` and read by nothing in the legacy screen runner. `ReportScheduleRecipient` and `ReportOccurrence` are keyed by `screenScheduledId` already. Not checked: whether a plain screen schedule can be paused. | `crates/moqui-report`. |
| `ScreenScheduledLock` (legacy, 2 added) | `reportRunningUntil` (integer milliseconds), `reportRunId` | Stay (R20), renamed to the one set: `leaseToken`, `leaseExpireDate` as a date-time by the database's clock. "Is it due" reads `lastRunTime`, the runner's cursor (`crates/moqui-core/src/service/jobs.rs:517-520`), in the step that takes the lease. | `crates/moqui-report/src/schedule.rs:999-1005`, `:1321-1330`, `:1635-1636`. |
| `GitRepository` (new, 30 fields) | State written at each push, fetch or collection: `headCommitId`, `lastUpdateDate`, `lastFetchDate`, `lastFetchError`, `objectCount`, `storedBytes`, `lastGcDate`, `lastGcResult`; the lock `gcLeaseOwner`, `gcLeaseUntil` (B9 removed the two push mirror fields) | `GitRepositoryState [repositoryId]` for the eight (D4); the lock to `NamedLock`, scope `GitCollect`. The configuration row (path, kind, URL, credentials, merge method) is then written only by a person. | `crates/moqui-git`. |
| `ResourceTrash`, extended by mr-boss (`mr-boss/entity/RecordFilesEntities.xml:16-21`) | `attachmentRecordEntity`, `attachmentRecordId`, `attachmentRowJson`, beside the framework's `restoreServiceName` | Retain restore metadata for specialized content until typed replacements cover it. Use `recordEntityName`, `recordId` (3.3), in the framework's definition, since the framework's own field names the service that reads them. | `RFS:632-636`, `:652-660`; `mr-boss/service/ironstone/shared/RecordTrash.js:56-71`. |
| `DbForm`, `DbFormField`, `DbFormFieldOption`, `FormResponseAnswer`, extended by Mantle (`mr-mantle/entity/moqui/FrameworkExtensions.xml:52-94`) | `ownerPartyId`, `audienceEnumId`, `scoreValue`, and `valueText` marked `ai-opt-out` | Stay as extensions of the definition; `audienceEnumId` takes the values of decision R12 (it has `CfaCustomer`, `CfaInternal` today). | `mr-mantle/service/mantle/party/FormDefinitions.js`. |

## 3. Merges

### 3.1 Content (M1, Q2): how record files work today

The framework has no `*Content` entity of the merged shape. `EmailMessageAttachment` (a message's files, with
`contentId` and `isInline`), `EmailTemplateAttachment` (legacy), `RichTextImage` and `DbResourceFile` stay. What the
merge replaces runs through this domain's drive entities:

1. **The row** is the record type's Mantle content entity, found from a code map of 22 record types to a create
   service, an id field and an enumeration type (`RFS:44-70`).
2. **The file** is written by that create service's `save#<X>ContentFile` at
   `<content root>/<folder>/<recordId>/content_<contentId>/<filename>`; Facility has no pair, so `upload#RecordFile`
   writes the row and the file itself (`RFS:560-574`).
3. **The drive.** One `ResourceDrive` of kind `RdkRecords` has the content root as its `rootLocation`
   (`mr-boss/data/BossSetupData03CommonsAndPermissions.xml:91-92`), and 14 or more `ResourceDriveRecordFolder` rows map
   a top folder to the record entity whose ids name the folders below (`:95-121`). The framework reads the map to say
   which record a path belongs to and asks a hook whether the user may see that record (`check#RecordPaths`,
   `FS:174-262`; the hook is the theme's `STRT_RECORD_VISIBLE_SERVICE`). So the folder map, the code map of 1 and the
   path built in 2 are three statements of one fact.
4. **Removal.** `remove#RecordFile` moves the file and its versions to the trash (`TrashServices.trash#Location`),
   writes the content row as JSON on the `ResourceTrash` row with the record's entity and id and the name of the
   restore service (`RFS:629-637`), then deletes the content row (`:639`). `restore#RecordFile` creates the row again
   from the JSON, "a collision refuses the restore" (`RFS:652-660`).
5. **Copies from a drive**: `add#RecordFilesFromDrive` copies a drive file into the record's folder and creates the
   row (`RFS:861-866`).

What the merge should settle here:

- `RecordLinkType.contentPath` ([Party](Party.md) proposes it) and `ResourceDriveRecordFolder.folderPath` are the same
  value. The framework cannot read Mantle's registry, so the folder map stays an entity of the framework, but its rows
  are then derived: written from the registry by the application (a service at load, not seed rows kept in step by
  hand). Its key `[driveId, folderPath]` stays.
- Preserve typed content ids and the original validity for restore. Remove the JSON snapshot only when both
  merged and specialized entities have a typed recovery path. The parent id alone cannot name an attachment.

### File versions and recovery

`Trash.js:202–255` purges trash after the configured interval (default 30 days). Deleting a tree removes file
history (`crates/moqui-entity/src/entity/dbresource/changes.rs:315–351`). A communication event can also delete
files directly (`party/CommunicationServices.xml:4385–4427`). Retain a protected version separately from the
working file. Each action records its own version reference, digest, audience and retention. Resolve access
through that use. Share immutable bytes where safe. End one use without ending another and collect the
bytes only once no protected uses or other live references remain. Built (December 15): the host's read of a use
(`readProtectedContent`, `readObservedContent`, `crates/moqui-core/src/script/host/protected.rs`) finds the relying record
under the caller's authorization (artifact authorization and entity filters) before it returns bytes, so a caller that
forgot its own check reads nothing of a record its user may not read; a service that checked its caller and disabled
authorization reads as itself. A relying record whose entity has more than one primary key field is refused. The record's domain rule stays the domain's (Mantle's readers check it). Retention dates
and their release are Mantle's ([Party, the content hash](Party.md#the-content-hash)).

Write a fresh immutable version before publishing the reference and digest. The content database commits first
([Run-Deploy](../../../docs/Run-Deploy.md)). If publication fails, the old bytes must remain accessible. Reclaim
orphan uploads later. Exercise failure between commits, concurrent replacement during use and backup recovery.
The collector follows declared `ContentBlob` relationships (`resource/blob.rs:353–405`). A hash alone cannot
pin bytes. Check small inline files, reverse deltas, large blobs and Git objects across moves and cleanup.

Distinguish end dating, recoverable trash and permanent purge. Restore the original attachment key, author,
type, description, dates and versions. A path collision must leave both files intact. Check denied reads and
the retained specialized entities (`mr-boss/test/Shared/RecordFiles.spec.js:189–244,320–337`).

For `EmailMessageRemote` capture the old account, folder, UID and UID validity for the queued deletion before
clearing the extension on a move (`EmailClientServices.xml:3609–3616`, `moqui-mail/src/remote.rs:737–755`).
- `ResourceTrash.attachmentRecordId` is `id-long`; `recordId` is `id` under M3.

### 3.2 Notes (M2)

None in this domain. `WikiPageReview.note` and `decisionNote`, `GitMergeRequestReviewer.reviewNote` and
`DefinitionVersion.note` are a field of their row.

### 3.3 References to any record (M3)

| Entity | Fields now | Points at | Proposal |
|---|---|---|---|
| `UserRecentRecord` | `recordEntity`, `recordId` (both `text-medium`, key parts) | any entity a screen's context element names (`.../org/moqui/ui/HomeServices.js:184-199`) | `recordEntityName`; `recordId` stays wide, the framework has no registry of single-key types. |
| `ResourceDriveRecordFolder` | `recordEntityName`, `idField` | a record type | As is; `idField` goes when the registry says the key. |
| `ResourceTrash` (mr-boss) | `attachmentRecordEntity`, `attachmentRecordId` (`id-long`) | the record a removed file was on | `recordEntityName`, `recordId`. |
| `CollabDocument` | `documentKey` (`id-long`), `WikiPage:<wikiPageId>` (`.../resource/CollabServices.xml:37`; `WikiServices.xml:1470`, `:2041`) | a wiki page; a short entity name and an id in one string | `recordEntityName`, `recordId` with a unique index, the key a sequenced id; or keep the key and state that the prefix is a code, not an entity name. Not rebuildable: it holds unsaved edits. |
| `EtlMapping`, `EtlMappingField` | `sourceEntityName`, `targetName`, `lookupEntityName` | entity and service names in configuration | As is; an entity rename has to rewrite them (section 7). |
| `ClientRequestRef` | `serviceName` (key part) | a service | As is; disposable. |
| `DevAideAudit` | `agentRunId`, `approvalId` | rows of another component | Not read. |
| `GitPipelineRun` and five more | `ownerId` (`id-long`) | whatever the application names | `ownerKey` (2.6): it is not a record id. |

The legacy `EmailMessage` is the target of Mantle's `EmailMessageRecord` and of `CommunicationEvent.emailMessageId`,
both in the party read.

### 3.4 Policies and settings (M4)

| Entity | Key | What differs from the one form | Proposal |
|---|---|---|---|
| `DevAideSetting [settingName]` | a name and `settingValue` (`text-long`): `siteComponents`, `networkGit` (`runtime/components/dev/dev-aide/src/settings.rs:16`, `:26`, `:120`) | No registry, no audit, no who or why. | Built: `InstancePreference` rows `devaide.siteComponents`, `devaide.networkGit`, registered by `dev-aide/data/DevAideSettingsData.xml`. `InstancePreference` rows described by `InstanceSetting`, as decided. `InstancePreference.preferenceValue` is `text-medium` (`FE/ServerEntities.xml:714`) and `siteComponents` is a list: the value needs `text-long` first. One Rust file and two tests name the entity. |
| `DevAideTaskApp [taskAppName]`, `DevAideRoot`, `DevAideServer`, `DevAideCredential`, `DevAideTaskSource` | registries | Not settings: a user's or an administrator's list. `DevAideRoot` has `rootId` with a unique index on `location`, the K4 form. | Keep. `DevAideRoot.hostedRepositoryId`, `gitRepositoryId` are `text-medium` where every other repository id is `id`: not read why. |
| `EmailOutOfOffice [emailAccountId]` | one row an account, its dates as fields | Already an extension with dates as fields. | Keep. |
| `EmailOAuthProvider [oauthProviderEnumId]`, `DatabaseConnection`, `GitBranchRule`, `GitCiEnvironment`, `GitRunnerPool` | configuration with a sequenced or code-owned key | None. | Keep. |
| `ScreenScheduled` | a schedule | See 2.7. | |

### 3.5 Approvals and decisions (M5)

The one approval model is Mantle's, and the framework cannot use it. These stay, with their fields under the names
the model uses, so a later framework model has one shape to generalize:

| Entity | Subject and revision | Outcome, who, when, why | Self-approval today |
|---|---|---|---|
| `GitMergeRequestReviewer [mergeRequestId, userId]` | the merge request at `reviewedCommitId` | `statusId` (a `StatusItem`), `reviewedDate`, `reviewNote` | An importer "counted as an author, so their approval does not count" (`FE/ResourceEntities.xml:430-431`); the check in code was not read. |
| `WikiPageReview` | a page at `versionName`, from `baseVersionName` | `statusId`, `decidedByUserId`, `decidedDate`, `decisionNote`; the decision is a notification's approve or refuse service (`FE/ResourceEntities.xml:970-974`) | Not checked. |
| `GitDeployment` | a commit to an environment | `approvalRequired`, `approvedByUserId`, `approvedDate`, `refusedByUserId`; no reason and no refused date | Not checked. The approver group is `GitCiEnvironment.approverGroupId`. |
| `GitPipelineRun` | a run of an untrusted source | `approvalState` (none, waiting, approved, refused), `approvedByUserId`; no date | Not checked. |

Proposal: `GitDeployment` gains `decidedByUserId`, `decidedDate`, `decisionNote` in place of the approved and refused
pair, as `WikiPageReview` has; `GitPipelineRun` the same three; `approverGroupId` becomes `approverUserGroupId`.

### 3.6 Operation keys, queues, locks, tokens (M6, M7, M8)

**Operation keys.**

| Entity | Field | Type | Unique index | How a retry is made safe |
|---|---|---|---|---|
| `ClientRequestRef` | the key `[userId, serviceName, clientRef]` | `text-medium` | the key | The framework's receipt for a client's own reference (`FE/BasicEntities.xml:1527-1540`); the code was not read. For decision R8: it is a second receipt entity beside `OperationResult`. |
| `EmailMessage` | `clientRef`, `lastSaveRef` | `text-medium` | No: an index on `[fromUserId, clientRef]` (`FE/BasicEntities.xml:760`) | Not read: whether `save#Draft` finds then creates without a lock. To check with the lint's list of keys that can race. |
| `ReportOccurrence` | `occurrenceKey` | `text-medium` | Yes (`REPORT_OCC_KEY`) | The key is the schedule and the cron instant, "so a retry does not depend on the clock". |
| `ClientUpload` | the key `[userId, uploadId]` | `text-medium` | the key | A chunked upload goes on from where it stopped. |

**Queues and deliveries**, against the proposed set (`attemptCount`, `nextAttemptDate`, `lastAttemptDate`,
`lastError`, `leaseOwner`, `leaseExpireDate`):

| Entity | Has | Lacks or spells otherwise | Proposal |
|---|---|---|---|
| `EmailRemoteChange` | `attemptCount`, `lastAttemptDate`, `lastError`; the attempt is counted before the command goes (`crates/moqui-mail/src/remote.rs:401-407`), dropped at the limit (`:388-400`) | No `nextAttemptDate`: a change waits for the account's next sync by design. No lease of its own: the account's sync lock holds the whole queue (`crates/moqui-mail/src/sync.rs:1008-1020`). | No change. It is not a `ServiceOutbox` candidate: its order within an account and its tie to one IMAP session are the point. |
| `GitRepositoryMirror` | `attemptCount`, `nextAttemptDate`, `lastError`, `lastResult`, `lastPushDate` (the last that worked) | `lastAttemptDate`; its lease is a `GitLease` named `git-mirror:<mirrorId>` | Add `lastAttemptDate`. |
| `ReportRecipientDelivery` | `attemptCount`, `attemptDate`, `attemptId`, status and reason | `attemptId` identifies a particular handoff. | Rename the date. Retain the attempt id separately from lease ownership and expiry. |
| `AlertRecipientDelivery` | `attemptCount`, `attemptDate`, `statusId`, `reasonCode` | the same | `lastAttemptDate`. |
| `AlertNotification` | `firstPending`, `lastSent`, `sendingSince` (a claim by time) | none of the set's names | `firstPendingDate`, `lastSentDate`, `leaseExpireDate` for `sendingSince`. |
| `GitUpdate` | `ecaStatus` (recording, pending, running, done, failed, none), `ecaError`, `processedDate` | no count, no lease: a restart finds pending rows | `attemptCount`, `lastError` for `ecaError`; a candidate to be a `ServiceOutbox` row if the core read's design carries an ordered key. |
| `GitWebhook` deliveries | each a `SystemMessage` of type `GitWebhook` (`FE/ResourceEntities.xml:317-318`, `:333-334`) | | Already on the framework's queue. |
| `EmailMessage` (Outbox) | `sendClaimDate`, `sendError`, `sendOutcome` | a claim by time, no owner | Leave: a legacy entity's lifecycle, not a queue row. |
| `EmailFolder` | `storeFailUid`, `storeFailCount`, `storeFailError` | a retry counter for one message of the sync | `attemptCount`, `lastError` under a prefix, or leave as sync state. |
| `PrintJob` (legacy) | `statusId` | | Unchanged. |

**How `EmailMessage` relates to `MessageDelivery`.** They are two layers and stay two. A `MessageDelivery` is Mantle's
record of one message to one recipient on a channel, with consent, suppression and retries; each attempt calls
`send#EmailTemplate` and keeps the `emailMessageId` it made ([Party](Party.md), "Queues and deliveries"). The
`EmailMessage` is the stored message and the transport's own result: `sendOutcome` is the `deliveryOutcome` the send
answered (retryable, permanent, uncertain; `crates/moqui-mail/src/implementation.rs:1036-1049`), which the delivery's
attempt copies as its `outcome`. Nothing in the framework retries a failed system message: Admin's mail queue lists
them for a person. With decision R11 the forum's mail joins the same path, so every business email is a delivery with
`EmailMessage` rows under it, and `EmailMessage` needs no queue fields. The two things to align are names: the
outcome values are the same three in both and should be one enumeration or one documented code, and the settlement
fields (2.7).
Return the original attempt identity and any provider evidence to the delivery owner. Automate recovery
only when the outcome is known or a retry cannot duplicate delivery. Otherwise preserve the uncertainty
for manual review. A timeout or expired lease alone gives no assurance of nonacceptance.

**Locks.** How each is claimed, for the design of `NamedLock`:

| Lock | Fields | Claimed | Clock |
|---|---|---|---|
| `GitLease [leaseName]` | `holderId`, `leaseUntil`, `takenDate` | One conditional `UPDATE` (or the first `INSERT`) "committed at once on a reserve connection", free when `holderId` is empty or `leaseUntil` has passed (`crates/moqui-git/src/lease.rs:17-20`, `:250-274`); renewed by a thread; **fenced**: a writer calls `check` before each write under it and stops if the lease lapsed or was taken (`:22-27`, `:420-426`); re-entrant in a thread (`:29-31`). Names: `repository:<id>`, `fetch-due`, `push-mirror:<id>`, `git-mirror:<id>`, `ci-pool:<id>` (`FE/ResourceEntities.xml:154-158`, `:341`). | the database's |
| `GitRepository.gcLeaseOwner`, `gcLeaseUntil` | on the repository row | Not read. | |
| `EmailAccount.syncLockedBy`, `syncLockedUntil` | on the account row | A conditional update in its own transaction, the holder a name with random bytes (`crates/moqui-mail/src/sync.rs:1002-1020`), renewed (`:1042`), released by holder (`:1072-1082`). | the member's |
| `AlertRuleLock [definitionId]` | `claimToken`, `claimedUntil` (integer milliseconds), with the cursor `lastEvaluated` | The lock row is read, its `claimedUntil` compared with the member's wall clock ("claims expire on the wall clock"), and a UUID token written (`crates/moqui-report/src/alert.rs:1241-1254`, cleared `:1303-1304`); state is written back only while the token still matches (`FE/ReportEntities.xml`, `AlertRuleLock`). Not read: whether the read locks the row. | the member's |
| `ScreenScheduledLock` | `reportRunId`, `reportRunningUntil` (integer milliseconds), with the cursor `lastRunTime` | The same pattern, ten minutes (`crates/moqui-report/src/schedule.rs:1321-1330`). | the member's |

So `NamedLock [lockScope, lockKey]` needs: a holder, an expiry as a date-time by the database's clock, a taken date,
a claim by conditional update in a transaction of its own, renewal, and a fenced check a writer can make. `GitLease`
has all of it and is the implementation to generalize; its names split at the colon into scope and key. The scopes and
callers of every lock are in one table in [Framework-Core](Framework-Core.md#named-locks-and-leases-m8): `GitLease`,
the repository's collection lease and the mail sync's go there. `ScreenScheduledLock` and `AlertRuleLock` do not (R20).
Each is a schedule's memory, its cursor (`lastRunTime`, `lastEvaluated`) checked in the step that takes the lease. They
keep their names and rows, with the lease fields renamed and their integers made date-times.
`ResourceLock` (WebDAV, a user's lock with a token and an owner element) and `GitLfsLock` (a user's lock on a path)
are features and stay, as the plan says.

**Counters.** `GitReviewRefusal` is a row per refusal counted by the hour, rows over two hours old removed
(`FE/ResourceEntities.xml:166-169`): a bucket counter under Q8. `ResourceShare.openedCount`, `uploadCount` and
`uploadBytes` are caps of a link, not a rate window; they are D4 (section 6).

**Tokens and stored secrets.** Hashes: `tokenHash` on `GitJobRun` and `GitRunner`, `registrationTokenHash` on
`GitRunnerPool`, `fetchTokenHash` on `GitDeployment` (2.4), `linkTokenHash` and `passwordHash` on `ResourceShare`,
`tokenHash` as the key of `SqlRunToken` (spent by a delete of exactly that row, `FE/DatabaseEntities.xml:131-135`):
all named `*Hash` already, with `*ExpireDate` beside them except `SqlRunToken.expireTime` and
`EmailServerAccessToken.expiresDate` (both in [Mechanical](Mechanical.md)). They stay on their rows: each is one
token of a job, a runner or a link, not a row of a token table. Encrypted values: `GitRepository.accessToken`,
`GitWebhook.secret`, `GitRepositoryMirror.credential`, `GitCiSecret.secretValue`, `EmailServerAccessToken.accessToken`,
`EmailOAuthProvider.clientSecret`, `DatabaseConnection.password`, `DevAideCredential.token`, five fields of
`DevAideServer`, and the two the port added to the legacy `EmailServer`, `smtpPassword` and `oauthRefreshToken`
(`FE/BasicEntities.xml:837`, `:849`). None was found stored in the clear.

### 3.7 Shares and members (Q8: one field set)

| Entity | Who | Permission | Dates | Key |
|---|---|---|---|---|
| `ResourceDriveMember` | `userId` or `userGroupId` | `permissionEnumId` (`RdpView`, `RdpEdit`, `RdpManage`) | `fromDate`, `thruDate` | `driveMemberId` |
| `ResourceShare` | `sharedWithUserId`, `sharedWithUserGroupId`, `sharedWithPartyId`, `sharedWithEmail`, or a link | `permissionEnumId` (`RspView`, `RspEdit`, `RspUpload`) | `createdDate`, `expireDate`, `revokedDate`, `acceptedDate`, `declinedDate` | `shareId` |
| `EmailAccountUser` | `userId` | `permissionEnumId` (`EapRead`, `EapSend`, `EapManage`) | `fromDate`, `thruDate` | `[emailAccountId, userId, fromDate]` |
| `TerminalSessionShare` | `userId` since S1 | `writeAllowed` (Y or N) | `fromDate`, `thruDate` | `[terminalSessionId, userId]` |
| `WikiSpaceUser`, `WikiPageUser` (legacy) | `userId` | `allowAdmin`, `allowView`, `allowUpdate`, `receiveNotifications` | none | `[wikiSpaceId, userId]`, `[wikiPageId, userId]` |
| `FormListFindUser`, `FormListFindUserGroup`, `FormConfigUserGroup`, `DbFormUserGroup` (legacy) | `userId` or `userGroupId` | none | none | the pair |
| `ReportScheduleRecipient` | `recipientKind` and `recipientId` | none | none | the three |
| `EmailTextBlock`, `Definition` | `userGroupId` on the row | none | none | |
| `SavedQuery`, `GridView` | `isShared` (with every holder of the tool's permission) | none | none | |
| `GitBranchRule`, `GitCiEnvironment` | `pushUserGroupId`, `approverGroupId` | the field is the permission | none | |
| `GitMergeRequestReviewer` | `userId` | Not a share: a review assignment with a status. | | |

The one set: **`userId`, `userGroupId`** (a relationship each, exactly one set where both exist), **`permissionEnumId`**
with an enumeration type per entity, **`fromDate`, `thruDate`**, and `createdByUserId`, `createdDate` for who gave it.
Use a period id for mail access, the existing pair for a live terminal share and stable ids for polymorphic
memberships. Renames:

| Entity | Now | New |
|---|---|---|
| `ResourceShare` | `shareId`, `sharedWithUserId`, `sharedWithUserGroupId`, `sharedWithPartyId`, `sharedWithEmail` | `resourceShareId`, `userId`, `userGroupId`, `partyId`, `emailAddress`. Its `expireDate`, `revokedDate`, `acceptedDate` and `declinedDate` are the life of an invitation or a link and stay. |
| `ResourceDriveMember` | `driveMemberId` | `resourceDriveMemberId` |
| `EmailAccountUser` | key with `fromDate` | `emailAccountUserId` plus an account/user lookup |
| `TerminalSessionShare` | `writeAllowed`, `sharedByUserId` | `permissionEnumId` (view, write), `createdByUserId` |
| `ReportScheduleRecipient` | `recipientKind`, `recipientId` | `reportScheduleRecipientId`, `userId`, `userGroupId` |
| `GitCiEnvironment` | `approverGroupId` | `approverUserGroupId` |

The legacy wiki and form joins keep their names (Q9). A wiki space cannot be shared with a group; that is a feature
to add as a new entity when wanted, not a change to the legacy key.

Built (December 15): `ResourceShare` keeps `userId`, `userGroupId`, `partyId` and `emailAddress` (`shareId` stays until
the key renames); `share#Resource` keeps its `sharedWith*` parameters. `TerminalSessionShare` has `permissionEnumId`
(`TspView`, `TspWrite`) and `createdByUserId`. `GitCiEnvironment.approverUserGroupId`, the services' `approverGroupId`.
`EmailAccountUser` (`emailAccountUserId`) and `ReportScheduleRecipient` (`reportScheduleRecipientId`, `userId`,
`userGroupId`) were built before the key batch, and `ResourceDriveMember.resourceDriveMemberId` and
`ResourceShare.resourceShareId` in it (December 15).

### 3.8 Forms

`DbForm [formId]`, `DbFormField [formId, fieldName]`, `DbFormFieldOption`, `DbFormFieldAttribute`, the three
`DbFormFieldEntOpts*` entities and `DbFormUserGroup` are legacy with keys unchanged; the port added dating
(`DbForm.isDated`, `fromDate`, `thruDate` and `replacesFieldName` on a field, dates on an option) and
`DbFormFieldDependency [formId, dependencySeqId]`. Mantle builds case templates, surveys and scorecards on them with
no entity of its own for the definition (`mr-mantle/entity/moqui/FrameworkExtensions.xml:64-94`). Three things before
they carry more:

- A published field or option is never edited: a change is a successor row from a date, so "a response reads the
  scores as of its date" (`FrameworkExtensions.xml:56-59`, `:83-85`). That makes `[formId, fieldName]` stable, and
  `FormResponseAnswer.fieldName` a sound reference. The rule is in Mantle's services, not in the framework's: state it
  in `docs/ui/Db-Forms.md` and check it in the framework's own form services. Not checked: whether
  `.../org/moqui/impl/DbForms.js` refuses an edit of a published field.
- `DbFormFieldOption [formId, fieldName, sequenceNum]`: an option's successor "with the same value from now" needs a
  new `sequenceNum`; the option's value, not its sequence, is what an answer stores. A sequenced `dbFormFieldOptionId`
  would say so, at the cost of an ETL row; proposed to leave it.
- `FormResponse` has `formId`, `formLocation`, `userId` and `responseDate`, and no party, no record and no
  organization: a customer's or an applicant's response is tied to its record only from Mantle's side
  (`CaseProfile.formResponseId`, `FormSubmission`). That is the extension pattern and can stay; the framework's row
  should not gain Mantle's ids.

### 3.9 The Mantle reuse items (M9)

- **Tags.** `ResourceTag` with `ResourceTagMember` tags a path of a drive, a user's own or everyone's;
  `EmailLabel` with `EmailMessageLabel` is a mail account's label, mirrored to an IMAP keyword (`onServer`);
  `WikiPageCategory` with `WikiPageCategoryMember` is the legacy wiki's. Each is scoped to its owner and synced or
  indexed with it (a drive's search document carries `tagIds`, `FE/ResourceEntities.xml:685-688`). None is a record
  tag; they stay. A file has no record id, so `RecordTag` cannot hold a drive tag.
- **Status.** `GitMergeRequest`, `GitMergeRequestReviewer`, `WikiPageReview`, `EmailAccount`, `EmailMessage`,
  `DatabaseJob`, `EtlRun`, `ReportOccurrence` and the two deliveries use `statusId` to a `StatusItem` with
  transitions. The CI entities do not (section 6).

## 4. Parallel legacy and new models (M10)

| Area | Sides | What writes and reads each | Proposed state |
|---|---|---|---|
| Push mirrors (both new), as read; B9 since removed the first | `GitRepository.pushMirrorRemoteId`, `pushMirrorRefs`, `lastPushMirrorDate`, `lastPushMirrorError`, pushing through a `SystemMessageRemote`; and `GitRepositoryMirror` with a credential, patterns, back-off and a notification | The first: `push#GitMirror` (`crates/moqui-git/src/lib.rs:1414-1448`), a git ECA rule (`.../service/Git.gitecas.xml`) and `runtime/components/base/tools/screen/System/Resource/GitRepositoryDetail.xml`. The second: `crates/moqui-git/src/mirror.rs:21` and `store#GitRepositoryMirror`. Each takes its own lease. | Done (B9): `GitRepositoryMirror` is the one mechanism. |
| Scheduled screens and report schedules | One legacy entity, `ScreenScheduled`, for both | The legacy runner (`crates/moqui-core/src/service/jobs.rs`) and `crates/moqui-report/src/schedule.rs` | Not parallel: one entity, the report's facts in an extension (2.7). A Java row is a plain screen schedule and maps unchanged. |
| Recipients of a schedule | `ScreenScheduled.userId`, `userGroupId` (legacy) and `ReportScheduleRecipient` | The first by the legacy send, the second by `store#Schedule` (`FE/ReportEntities.xml:84-85`) | Both stay: the legacy pair is the plain schedule's one recipient. |
| Forms | `DbForm*` (legacy) and Mantle's form definitions | Mantle writes the legacy entities (`mr-mantle/service/mantle/party/FormDefinitions.js:32`) | Not parallel. |
| Email templates | `EmailTemplate` (legacy) and Mantle's `MessageTemplate` | `MessageTemplate` is a library entry over one `EmailTemplate` ([Party](Party.md)) | Not parallel. |
| Wiki pages and public pages | `WikiPage`, `WikiBlog` (legacy) and Mantle's `PublicSitePage` | `PublicSitePage` is "an exact WikiPage version bound to the site" with a route, a role and SEO fields (`mr-mantle/entity/public/PublicEntities.xml:109-137`); `WikiBlog` is an article over a wiki page with title, author, summary and meta fields, used by 10 code files | Not parallel: both are bindings of a `WikiPage`. `WikiBlog` and `PublicSitePage` overlap in purpose (a published page with a title and meta text); whether the blog becomes a kind of public page is the marketing read's. Campaign content was not compared. |
| Saved finds and grid views | `FormListFind*` (legacy, a form's saved find) and `GridView` (Tools' data grid) | Different screens | Not parallel. |

## 5. Unused entities

The first pass named none in this domain, and none has zero references. Read by the framework and written by nothing
in the tree (no service, screen or data file): for the R2 list, as configuration a deployment's own data may hold.

| Entity | Read at | Written by |
|---|---|---|
| `ScreenPathAlias` (legacy) | `crates/moqui-core/src/screen/url.rs:651` | nothing |
| `SubscreensDefault` (legacy) | `crates/moqui-core/src/screen/url.rs:484` | nothing |
| `ScreenThemeIcon` (legacy) | `crates/moqui-core/src/screen/sri/theme.rs:278` | nothing |
| `DbFormFieldEntOpts`, `DbFormFieldEntOptsCond`, `DbFormFieldEntOptsOrder` (legacy) | `crates/moqui-core/src/screen/db_form.rs:342`, `:379`, `:384`; `runtime/components/dev/dev-aide/src/dbform.rs:61-63` (the converter to a screen file) | nothing |
| `FormConfigUserGroup` (legacy) | `crates/moqui-core/src/screen/saved_finds.rs:1019`, `:1136` (both reads: a shared configuration is not changed, the user gets a copy, `:1139-1142`) | nothing |
| `EmailTemplateAttachment` (legacy) | `crates/moqui-mail/src/implementation.rs:58`, `:1236` | nothing found in services or screens; not checked in data files of the add-ons |

All of these work as in Moqui Java and a Java database may have rows. Proposed: all stay.

## 6. Fields

### 6.1 The organization (D1, Q7)

The framework has no organization. Three fields point at a party without a relationship, because the party is
Mantle's: `EmailAccount.ownerPartyId` (an organization's shared account), `ResourceShare.sharedWithPartyId`, and
`DbForm.ownerPartyId` (added by Mantle's extension, with a relationship there). They are the scope column of their
row and follow the rule: set when made, not changed. `ResourceDrive`, `GitRepository`, `Definition`, `WikiSpace` and
`EtlMapping` have an owner user and no organization; an application that needs one adds an extension (as Mantle's
`WorkEffortGitRepository` and Smithy's `SmithyRepository` do), which is the pattern to keep.

### 6.2 Lists of ids in text (D2)

| Field | Type | Read how | Proposal |
|---|---|---|---|
| `BusinessDataset.fieldSeqIds`, `conditionSeqIds` | `text-long` since S4 | The fields and conditions of a data document that this dataset added, "the only ones its steward changes or removes" (`FE/ReportEntities.xml:46-49`): a security list, cut at 255 characters before S4. | A join entity each, or a `datasetId` on the document's field and condition rows. |
| `CollabDocument.editorUserIds`, `meetingEditorNames` | `text-medium` | The users whose changes are not yet in a version (`FE/ResourceEntities.xml:909`). | `CollabDocumentEditor [documentKey, userId]`: it is who a saved version is credited to. Built (December 16): the join (`one-nofk` to the document, which a wiki page's removal deletes with it, and to the user), written with the document's state in its transaction (`moqui_collab`, `write_editors`); `get#CollabDocument` still answers `unsavedUserIdList`. `meetingEditorNames` (meeting guests' names, JSON, no record ids) stays. A database made before this change is cleaned and loaded again (R28). |
| `GitBranchRule.allowedMergeMethods` (enumeration ids), `requiredStatusContexts`; `GitWebhook.events`; `GitCiEnvironment.allowedRefs`, `dataTypes`; `GitRepositoryMirror.refPattern`; `EmailOutOfOffice.internalDomains`; `EtlMapping.matchFields` | `text-medium` | Each read whole as a list of names or patterns. | `text-long`; no join. |
| `GitUpdate.priorTips` | `text-very-long` | Object ids of every ref before the change. | As is. |
| `GitJobRun.needs` | `text-long` | job names | As is. |

### 6.3 JSON holding record ids (D3)

| Field | Holds | Proposal |
|---|---|---|
| `EmailRule.conditionsJson`, `actionsJson` | An action's value is "a folder id, name or path" for `moveToFolder` and "a label id or name" for `addLabel` (`ECS:4301`), a forwarding address, or an application's action by enumeration code. | Built: `EmailRuleCondition [emailRuleId, conditionSeq]` (`fieldCode`, `headerName`, `operatorCode`, `conditionValue`) and `EmailRuleAction [emailRuleId, actionSeq]` (`actionCode`, `emailFolderId`, `emailLabelId`, `actionValue`), written by `store#EmailRuleLines`. A folder or label of the rule's account named by id, path or name is kept by id; a name the account lacks (a rule on all of an owner's accounts, a label made when missing) stays text. `find#EmailRules` marks an action whose folder or label is gone. The services keep `conditionList` and `actionList` (and the editors' JSON text) as their interface. |
| `ResourceTrash.attachmentRowJson` | Full original record | Replace only after §3.1 recovery checks cover all content types. |
| `EmailRemoteChange.changeJson`, `EmailUserChange.changeJson` | Flags, keywords, an old folder name; `removedMessageIds`. | A payload of a short-lived row; stays, `text-very-long`. |
| `SavedQuery.parametersJson`, `GridView.sourceJson`, `layoutJson`, `EtlMapping.sourceConditionsJson`, `Definition.bodyJson`, `DefinitionVersion.bodyJson` | Configuration that names entities, fields and other definitions. | Stay. `DefinitionReference [definitionId, referencedId]` already holds a definition's references as rows, the pattern D3 asks for. |
| `DevAideRoot.hostedJson`, `DevAideServer.offerJson`, `setupJson`, `envPriorJson` | What a server answered or what Connect set. | Stay. |
| `GitJobRun.jobSpec`, `CalcDocumentEdit.opsJson`, `AlertInstance.labelsJson`, `AlertNotification.payloadJson`, `DatabaseAudit.detailJson`, `EtlRunError.rowJson` | Payloads. `jobSpec` lacks the suffix. | `jobSpecJson`. |

### 6.4 Derived values on an edited row (D4)

| Field | Who writes it and when | Proposal |
|---|---|---|
| `EmailFolder.unreadCount`, `totalCount` | **Not derived from local rows.** They are the IMAP server's counts at the last sync (`crates/moqui-mail/src/sync.rs:2367`, `:2752-2755`; "the services count the local messages", `FE/BasicEntities.xml:1144-1145`); the client's unread count is computed from messages (`ECS:809`), and `totalCount` is shown as the server's (`ECS:740`, `:762`). | Stay, renamed `remoteUnreadCount`, `remoteTotalCount` beside the other `remote*` fields. Ten of the folder's nineteen fields are sync state (`remoteUidValidity`, `remoteHighestModSeq`, `remoteUidNext`, `lastFlagScanDate`, `remoteRemovedDate`, the three `storeFail*`, the two counts) and four are a user's (`folderName`, `folderKindEnumId` with `kindByUser`, `subscribed`, `sequenceNum`). The row is not cached, not audited and has no revision, so D4's harms are absent; a companion `EmailFolderSync [emailFolderId]` is the tidy form and costs one crate. Proposed: leave, the user may prefer the companion. |
| `EmailRuleUse [emailRuleId]` | Done (T7): the count left `EmailRule`, and a run of the rules counts under a lock of the rule's row. | Keep. |
| `EmailAccount.lastSyncDate`, `lastSyncError`, `quotaFullDate`, and the lock | The sync, each interval. The row also has the account's settings and `statusId`. | `EmailAccountSync [emailAccountId]` for the three; the lock to `NamedLock`, scope `MailSync`. |
| `GitRepository`: eight state fields | 2.7 | `GitRepositoryState [repositoryId]`. |
| `ResourceShare.openedCount`, `lastOpenedDate`, `uploadCount`, `uploadBytes` | Each open and each upload through a link (`FS:3445`). `uploadCount` and `uploadBytes` are checked against the link's caps in the writer's transaction: the plan's second kind. | The upload pair stays. `openedCount` and `lastOpenedDate` are the third kind: `ResourceShareUse [resourceShareId]`, or stay on a row that is `cache="never"`; low priority. |
| `GitCiSecret.lastUsedDate`, `GitRunArtifact.lastUsedDate`, `GitRunner.lastContactDate`, `lastAddress`, `GitJobRun.lastContactDate`, `GitWebhook.lastDeliveryDate`, `lastDeliveryStatus`, `GitCiEnvironment.lastCommitId`, `lastDeploymentId`, `lastDeployDate`, `GitPipelineSchedule.lastCheckDate` | The CI engine. `GitCiSecret` and `GitWebhook` are configuration with an encrypted value; the others are run records. | Companions for the two configuration rows (`GitCiSecretUse`, and the webhook's last delivery is already its `SystemMessage` rows, so the two fields can go); the rest stay. |
| `GitMergeRequest.headCommitId`, `baseCommitId`, `mergeableEnumId`, `conflictPaths`, `lastUpdatedDate` | `refresh#MergeRequests` on every ref update (`FE/ResourceEntities.xml:405-406`). Rebuildable, on a row with a title and a description a user edits and an audited `statusId`. | Stay: the row is the merge request's state. `lastUpdatedDate` is its last activity, not a hand-kept change stamp: `lastActivityDate`. |
| `BusinessDataset.lastIndexedDate`, `lastIndexedCount`, `lastIndexedByUserId`, `fieldsChangedDate` | The index build, on a `configuration` row with `admittedDate` and `stewardUserId`. | A companion, or accept: low volume. |
| `UserRecentRecord.viewCount`, `DevArtifactCall.callCount`, `EtlRun` counts, `ReportOccurrence` counts, `ContentBlobUpload.receivedSize`, `ClientUpload.receivedSize`, `GitRepository.objectCount` | Run records and disposable rows. | Stay. |
| `DefinitionGitSync.lastPushDate`, `lastPullDate`, `lastError`; `DevAideServer.statusText`, `lastError`, `connectedDate`; `DevAideRoot.hostedDate` | State on configuration rows, low volume. | Stay. |

Built (December 15): `GitRepositoryState [repositoryId]` with the eight fields (`lastFetchError` keeps its name: a fetch
is not a retried row), read with the repository through the view `GitRepositoryAndState`; the gc lease was already the
`NamedLock` scope `GitCollect`. `EmailAccountSync [emailAccountId]` with `lastSyncDate`, `lastSyncError` and
`quotaFullDate`, replicated in `mailRecipients` beside the account, read through `EmailAccountAndSync`; the sync lock was
already `NamedLock` scope `MailSync`. `GitCiSecretUse [secretId]` for `lastUsedDate`, and `GitWebhookState [webhookId]`
for `lastDeliveryDate` and `lastDeliveryStatus`: the webhook's `SystemMessage` rows keep a failed attempt's HTTP status
only as error text, so the two fields moved rather than went. Each companion is in `GUARDED_ENTITIES` with its owner
and has its lineage edge. Queues (3.6): `ReportRecipientDelivery` and `AlertRecipientDelivery.lastAttemptDate`,
`GitUpdate.lastError` and `attemptCount` (its services answer `ecaError`), `GitRepositoryMirror.lastAttemptDate`;
`AlertNotification` and the two schedule locks already had `firstPendingDate`, `lastSentDate`, `leaseToken` and
`leaseExpireDate`. Names (§6): `disabled` on `DefinitionGitSync`, `EmailOutOfOffice`, `EmailRule`,
`GitRepositoryMirror`, `GitRunnerPool` and `GitWebhook` (the services keep `enabled` and `active` and invert),
`GitJobRun.jobSpecJson`, `GitRepositoryMirror.hostKeyHash`, `EmailServerAccessToken.expireDate` and
`refreshTokenHash`, `ResourceLock.expireDate`, `SqlRunToken.expireDate`.

### 6.5 Lifecycle or classification

Only where judgment is needed. "Code" means a closed set the code owns, named `*Code`.

| Field | Values | Lifecycle? | Proposal |
|---|---|---|---|
| `GitPipelineRun.statusId`, `GitJobRun.statusId`, `GitDeployment.statusId` (`text-short`, audited; `FE/GitCiEntities.xml:47`, `:92`, `:345`) | waiting, queued, running, success, failure, error, cancelled; requested, waiting-pipeline and on | Yes: users see them, they are audited and indexed. The name says `StatusItem` and the value is a bare word. | Decided (R32): `StatusItem`s with `statusCode` the present word and transitions, as `GitMergeRequest` has (`FE/ResourceEntities.xml:459-470`). What an outside system or a pipeline file reads keeps the word, by `statusCode`. The engine's claims stay conditional updates on the new ids. The service status check does not see a write made in Rust, so the engine keeps its own order of states. 20 code files and 16 test files name these entities. |
| `GitJobStep.statusId`, `GitRunner.statusId` | pending to skipped; active, revoked | A step's is a run's detail; a runner's is one bit | `statusCode` on both (R32). |
| `GitPipelineRun.approvalState` | none, waiting, approved, refused | An outcome | With the decision fields of 3.5: `approvalCode`. |
| `GitCommitStatus.state` | pending, success, failure, error: GitHub's status vocabulary, posted by outside CI | No | `stateCode`. |
| `GitUpdate.ecaStatus`; `source`, `transport`; `GitUpdateRef.changeType`, `result` | queue state; codes; `result` is "ok, pending, or why it was refused", a code and a message in one field | Queue | `ecaStatusCode`, `sourceCode`, `transportCode`, `changeTypeCode`; split `result` into `resultCode` and `resultMessage`. |
| `GitRepository.repositoryKind`, `GitRunnerPool.poolKind`, `GitRunArtifact.artifactKind`, `GitCiSecret.scope`, `GitPipelineRun.event`, `definitionSource`, `GitObject.objectType`, `storage`, `ContentBlob.storageKind` | closed sets | No | Codes. `repositoryKind` decides storage and is the one a user chooses: an enumeration, as `ResourceDrive.driveKindEnumId` beside it is. |
| `ContentBlobUpload.status` | not documented | | `statusCode`. |
| `AlertInstance.state`, `AlertRecipientDelivery.alertState` | the alerting states (Normal, Pending, Firing and the like) | The engine's | `stateCode`; beside it `stateSince` to `stateDate`, `lastEvaluated` to `lastEvaluatedDate`. |
| `ReportOccurrence.occurrenceKind`, `renderMode`, `deliveryMode`, `reasonCode`; `ReportRecipientDelivery.channel`; `ScreenScheduled.deliveryMode`, `pausedReason` | closed sets | No | Codes; `reasonCode` is the model for the name. |
| `EmailMessage.sendOutcome`, `sendSettlement`; `EmailRemoteChange.changeType`; `EmailUserChange.changeKind` | closed sets | No | Codes (3.6 for the outcome). |
| `TerminalSession.kind`, `Definition.definitionType`, `DevAideRoot.rootKind`, `DevAideTaskSource.kind`, `DevAideServer.statusText`, `DevArtifactFile.fileKind`, `DevArtifact.artifactKind`, `origin`, `DevArtifactRef.refType`, `toKind`, `DatabaseConnection.dbType`, `sslMode`, `EtlMapping.fileFormat` | closed sets | No | Codes; the dev index is rebuilt, so its names can change at any time. |

Names that need a decision beyond [Mechanical](Mechanical.md):

- **The report entities.** `moqui.report` was not ported from another schema; its vocabulary is the alerting
  engine's (definition, series, contact, group, firing) and its fields were named without the model's suffixes:
  `changedBy` (a user id; it is the version's author: `createdByUserId`, with `changedDate` to `createdDate`),
  `lastEvaluated`, `stateSince`, `firstPending`, `lastSent`, `sendingSince` (date-times with no `Date`),
  `claimedUntil` and `ScreenScheduledLock.reportRunningUntil` (integer milliseconds), `ownerId` (2.6). The ids:
  `definitionId` an author's name, `seriesId` and `stateHash` SHA-256 hex, `contactId` and `groupId` names from the
  definition's body, `claimToken` and `attemptId` UUIDs, all `id-long`. The entity names `Definition`,
  `DefinitionVersion`, `DefinitionReference` carry no domain: proposed `ReportDefinition`, `ReportDefinitionVersion`,
  `ReportDefinitionReference`, since a rename is free now and `Definition` alone will be wanted elsewhere. Built
  (December 15) with `ownerUserId`, `createdByUserId`, `createdDate`, `stateCode`, `stateDate`, `lastEvaluatedDate`,
  `firstPendingDate`, `lastSentDate` and the send claim as `leaseExpireDate`; `DefinitionGitSync` and `DefinitionGitFile`
  keep their names, and the services and their answers keep theirs (`save#Definition`, a definition's `ownerId`).
- **A revision.** `versionNumber` is the optimistic revision on `Definition`, `BusinessDataset`, `ScreenScheduled`
  and `ReportOccurrence` and the business version in `DefinitionVersion [definitionId, versionNumber]`;
  `DatabaseConnection.revision` is a pool generation. Use `lastUpdatedStamp` for guarded edits and retain
  version identity and generation where they carry business or operational meaning.
- **Start and end.** `startTime` and `endTime` on `DatabaseJob`, `DatabaseJobStatement`, `EtlRun` and
  `DatabaseAudit`; `startedDate` and `finishedDate` on the CI runs; `fromDate` and `thruDate` on `TerminalSession`
  and `TerminalRecording` (a past event, not a validity period). One pair for a run: proposed `startedDate`,
  `finishedDate`.
- **A size in bytes** is `fileSize`, `blobSize`, `objectSize`, `messageSize`, `sizeBytes`, `storedBytes`, `logBytes`,
  `packBytes`, `size` (`ResourceTrash`) and `bytes` (`TerminalRecording`). Proposed `*Bytes`.
- `SavedQuery.db`, `DatabaseJob.db`, `SqlRunToken.db`, `EtlMapping.sourceDb`: a reference in text
  (`group:<name>` or `ext:<connectionId>`), named `db`. Proposed `databaseRef`.
- `GitRunArtifact.sha256` to `contentHash`; `GitLfsObject.oid` stays (the protocol's word).

## 7. The migration map

### 7.1 Legacy entities this read changes

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `ScreenPathAlias [aliasPath, fromDate]` | `screenPathAliasId` | Map every period. Preserve gaps and scheduled redirects through component path rewrites. |
| `SubscreensItem [screenLocation, subscreenName, userGroupId]` | unchanged | `screenLocation` and `subscreenLocation` rewritten by the component renames (`component://SimpleScreens/` and `component://MarbleERP/` to `component://mr-marble/`, `mantle-usl` and `mantle-udm` to `mr-mantle`); a row whose location does not resolve is reported, not dropped. |
| `SubscreensDefault`, `ScreenDocument` (`screenLocation`, `docLocation`), `FormConfigUser`, `FormConfigUserType` (`formLocation`), `FormListFindUserDefault` (`screenLocation`), `FormListFind.formLocation`, `FormResponse.formLocation`, `WikiSpace.decoratorScreenLocation`, `ScreenThemeResource` values, `EmailTemplate` screen locations | unchanged | The same rewrite, a value map on a prefix. Two rows that differ only in a prefix that now maps to one (a form of SimpleScreens and its MarbleERP extension) collide: the ETL keeps the later and reports the other. Not checked: how many Java locations changed beyond the component name. |
| `DbResource`, `DbResourceFile`, `DbResourceFileHistory` | the same, in the `content` group | Copied to the content database when it is a separate one; large `fileData` to blobs by `migrate#DbResourceBlobs`. Paths under the tree that name a component follow the same rewrite. |
| `EmailMessage [emailMessageId]` | the same, 27 fields added | One to one; the added fields empty (a Java message is in no account). A Java row has no `EmailMessageRemote` row. |
| `ScreenScheduled`, `ScreenScheduledLock` | the same; the report fields in `ReportSchedule`, the lock's lease fields renamed | One to one; a Java row has none of the moved fields. |
| `WikiPageHistory` (+2), `WikiSpace` (+1), `DbResourceFile` (+3), `EmailServer` (+11), `NetworkPrinter` (+2), `PrintJob` (+2), `DbForm` (+2), `DbFormField` (+4), `DbFormFieldOption` (+3) | unchanged | One to one. |
| The other legacy entities of the domain (wiki, forms, themes, templates, printers) | unchanged | One to one. |

### 7.2 What the ETL entities can express

`EtlMapping` is one source (an entity find with equality conditions, a SQL statement, a file) to one target (an
entity with create, store or update, or a service called once a row), with a batch size, a resumable position and an
error list (`FE/DatabaseEntities.xml:172-214`, `:258-303`). `EtlMappingField` gives one target field from a constant,
a source column, a default, a value map, a format, a lookup of one record by one field, then a JavaScript expression
(`:215-240`; `crates/moqui-tools/src/etl/transform.rs:326-373`). Against what the Mantle reads' maps need:

| Need | Today | Missing |
|---|---|---|
| A field copied, a value mapped (status and enumeration ids) | Yes: `sourceColumn`, `EtlValueMap`. The value map matches without case (`FE/DatabaseEntities.xml:242`), which is wrong for ids that differ by case. | An exact-match switch on `EtlValueMap`. |
| An entity renamed, the rows the same | Yes: source entity or SQL, another `targetName`. | The (entity name, id) columns elsewhere (`recordEntityName`, `EntityAuditLog.changedEntityName`) need the rename as a value map applied by a mapping per such column; the list of columns is the M3 registry. |
| Rows converted to another entity (`AgreementContent` to `RecordContent`) | Yes for one target: constants for `recordEntityName`, a column for `recordId`. | |
| One source row to several target rows (a note to a `CommunicationEvent` and its party or record link) | Only through a service target, one call a row (`crates/moqui-tools/src/etl/run.rs:420-436`), or several mappings over the same source. | Nothing in the model; a convention. |
| Several source periods | A SQL source currently caps results at 200,000. | Page by full unique source key and preserve periods. Flag conflicts on proved single-state targets. |
| New ids, merged and split records | A generated id alone cannot restore dependent links. | `EtlKeyMap` scoped to snapshot, mapping version, typed full source key and output role or owner. Preserve composite target keys and a stable id across retries. |
| A lookup by a composite key (`[partyId, noteDate]`) | No: one match field. | `lookupMatchFields`, or a lookup through the key map with a composed source key. |
| An order among mappings, run as one migration and resumed | No: a run is one mapping; `EtlRun` has no parent. | **`EtlMappingSet` with members in order**, and a set run that `EtlRun` rows belong to (`etlSetRunId`). |
| Java source | External access is blocked on production (`crates/moqui-tools/src/ext.rs:54–59`). | Isolated offline reader with read-only snapshot access. Keep the production restriction. |
| The source's database | Postgres and MySQL only (`DB_TYPES`, `crates/moqui-tools/src/ext.rs:51`). Java also runs on H2, Oracle, SQL Server and others. | Decided (R37): these two are the sources the import supports. A site on another database first copies its snapshot to a Postgres staging database with a tool for that, and the import reads the staging copy. The migration guide names the tool and the checks of the copy: row counts by table, time zones of date-times, empty text that Oracle stores as null, decimal scale and binary files. Values stay encrypted through the copy. |
| An encrypted field | No. A SQL source reads Java's ciphertext, and the target then seals the ciphertext as if it were the value. An entity source decrypts, but leaves encrypted fields out unless the user may read them (`crates/moqui-tools/src/etl/access.rs:245`). | A decrypt step in a mapping field, with the Java deployment's pass and algorithms given to the import as a secret. The readers of Java's formats exist (`decrypt_with_alts`, `crates/moqui-entity/src/entity/crypto.rs:94`). The target seals the value under its new key, which is part of the sealed form, so this comes after the key is mapped. A value that does not decrypt fails its row. The encrypted copies in `EntityAuditLog` take the same step, with `seal_audit_copy`. |
| Writes with no side effects | No. A run writes through entity services with rules and authorization on (`crates/moqui-tools/src/etl/run.rs:17-20`), so turning jobs off does not stop an entity rule, an audit row or a data feed. | The loader's switches (`WriteSwitches`, `crates/moqui-entity/src/entity/facade.rs:56`) for the set. Security checks and the authorization history still run under them (`is_kept_under_load`, `load_feed/eca.rs:97`), so the import runs as a user who may make every grant it carries. Keep the source `lastUpdatedStamp` and creation stamps. |
| A shipped mapping | Yes: `EtlMapping` is `use="configuration"` with `mappingId`; `ownerUserId` decides who may change it. | A mapping the product ships needs an owner that is not a person, and `mappingId` values that are names. |
| An outcome per row | Yes: `EtlRunError` for the first 1,000 errors and a CSV of all (`FE/DatabaseEntities.xml:266-267`). | Persist keyed outcomes, dependencies and retry state beyond the display limit. Reconcile the complete set. |

`EtlRun` as the base of Mantle's import batches was dropped by the People read; nothing here changes that. `EtlRun`'s
own names: `runId` to `etlRunId`, `startTime` and `endTime` (6.5).

### Snapshot import

Complete F10's generic reader, maps, checkpoints, failure isolation and recovery with framework fixtures
before beginning the following migration work. Exercise a mismatched snapshot, a dependency failure and
a replay across a page boundary. Start F5 source mappings only after the framework checks pass.

1. Freeze a consistent Java snapshot with content, record its identity and the component and mapping versions.
   Inventory tables, extensions, seed ownership, external files and constraints. Every table needs a disposition
   (copy, convert, split, rebuild, archive or exclude), counts and a responsible mapping. Flag unmapped input.
2. Create a clean MR database from the target definitions. Verify physical keys, types, constraints and index
   definitions. Load required reference data, reconcile overrides and reserve seed ids. Keep application writers,
   jobs, senders and automatic posting off. Import existing postings and deliveries without replaying events.
3. Generate simple copies for compatible tables. Run ordered sets for transformations. Read bounded pages ordered
   by all key parts using a deterministic tie breaker where needed. Commit rows, maps and last complete key
   together or make batch replay idempotent. Refuse mismatched snapshot or mapping versions on resume.
   A row offset alone is insufficient (`etl/source.rs:43,360–424`, `etl/run.rs:20–26`).
   Persist failures with source key, mapping, reason and dependent records. Hold the affected dependency
   chain and continue independent batches. On retry, resolve parents before dependents, including exceptions
   behind the checkpoint. A corrupt map, invalid snapshot or incompatible schema blocks all work that
   relies on it. Keep intentional exclusions separate. Reconcile retries and exceptions before cutover.
4. Prove restart early with B10 login history, a dependent key lookup, an encrypted field, grants under their new
   period ids and a seed override. Cross 200,000 rows with repeated first key parts. Interrupt between write and
   checkpoint. Replay seeds twice. Verify no duplicate ids, no lost references, preserved history and a next id beyond
   imports and reserved ranges.
5. A later change of a key makes the target again: a new database from the new definitions, the seed data, and the same
   snapshot. Keep `EtlKeyMap` outside the target and give it to the next import, so a source row gets the same id.
6. Before cutover reconcile all counts including rejects, balances by book, documents, evidence, access and
   outstanding queues. Resolve unexplained differences before enabling writes. Measure time, space and restart.
   Define write cutoff and source recovery. After new writes reconcile them before switching back.

## 8. Size of the work

Re-estimate offline paging, restart, storage retention, trash restore and uncertain handoffs.
The original file counts below measure references and include paths already fixed where noted.

Files that name the entities, by a search of service and script, screen, Rust (tests apart), data and test files. A
file that names two entities of a row is counted once in the row.

| Change | Entities | Service | Screen | Rust | Data | Test |
|---|---|---|---|---|---|---|
| Sequenced id for `ResourceFavorite`, `ResourceTagMember`; pruning `ResourceRecent` | 3 | 5 | 0 | 0 | 0 | 8 |
| S1 completed. Terminal: `userId` in place of `username` | 3 | 2 | 3 | 6 | 0 | 1 |
| `EmailAccountUser` period id and lookup | 1 | 5 | 1 | 1 | 3 | 15 |
| Share field set (`ResourceShare`, `ResourceDriveMember`) | 2 | 4 | 0 | 1 | 1 | 14 |
| CI status fields to `StatusItem` or code; `gitJobRunId` | 5 | 9 | 0 | 11 | 0 | 16 |
| Git object id type (B8 completed) | about 12 fields | check stored widths | | | | |
| Locks to `NamedLock` (`GitLease`, the two on-row leases); the two report locks' fields renamed | 5 | 6 | 0 | 13 | 0 | 19 |
| `EmailMessageRemote` | 1 new | 1 | 0 | about 6 | 0 | not counted |
| Mail companions and `EmailRule` rows (`EmailRemoteChange`, `EmailFolder`, `EmailRule` named) | 3 | 17 | 4 | 6 | 1 | 24 |
| `ResourceTrash` and the record fields | 1 | 6 | 0 | 0 | 1 | 7 |
| `UserRecentRecord`, `CollabDocument` renames | 2 | 6 | 2 | 2 | 0 | 4 |
| `DevAideSetting` to `InstancePreference` | 1 | 0 | 0 | 1 | 0 | 2 |
| ETL: key map, mapping set, renames | 5 and 2 new | 2 | 7 | 6 | 1 | 7 |
| Report renames (`Definition` and the alert and delivery fields) | 13 | not counted: the entity name `Definition` cannot be searched as a word; `crates/moqui-report` has about 35 source files and mr-boss's Insights is its main caller | | | | |
| Push mirror (B9 completed) | 2 | 2 | 1 | 2 | 0 | 1 or more |

## 9. Corrections to the first pass

- **K4** counted "text that can change" by type. In this domain most text keys are immutable by nature (a hash, a ref
  name, an old path, an author's name) or belong to a table that is rebuilt. The ones that move are three drive
  tables and two terminal tables, and the legacy location keys, which already moved once at the port.
- **K4's proposal** ("a sequenced id with a unique index on the natural columns") does not fit a path: a unique
  index on a 255-character column is the same limit under another name, and the path wants `text-long`. An ordinary
  index on `[driveId, path]` and a check in the service.
- **K1.** `TerminalSessionShare` and `TerminalOsAccount` are listed for their date; the larger fault is the username.
  S1 fixed the username identity. `ScreenPathAlias` takes a period id with a path lookup.
- **D4.** `EmailFolder.unreadCount` and `totalCount` are not a summary a job recomputes: they are the mail server's
  numbers, sync state like the UID fields beside them.
- **M7** lists `EmailRemoteChange` as drifted; it has the proposed names. The drift in this domain is in the report
  deliveries (`attemptDate`, `attemptId`, `sendingSince`).
- **M8.** `GitLease` is listed as one lock among ten; it is the only one with fencing and the database's clock, and
  the two report locks use integer wall-clock milliseconds of the member. `ScreenScheduledLock` and `AlertRuleLock`
  each hold a cursor that is not a lock. `ResourceShare` is in the share list with `EmailAccountUser`; it is an
  invitation and a link with five dates of its own, not a membership.
- **M8, import staging.** `EtlRun` was offered as the base for file imports; as it stands it cannot express the
  migration it is meant for (7.2).
- **K3** missed `ownerId` (a field, not a key): one name for a user and for an opaque owner.
- **Section 6** did not have the widths: an object id of 63 characters, a 64-character hash in a 63-character
  column, and `text-medium` unbounded on Postgres and 255 on MySQL.
- **M10** had no framework row for the two push mirror mechanisms, both new. B9 made them one.

**Decisions and proposals from this read**

1. Use R19 for rebuilt and runtime marks.
2. Verify the widened Git object ids, including the four key parts (#12, B8).
3. Keep S1's user-id keys (#13).
4. Extract the three IMAP fields as `EmailMessageRemote` (#11). Preserve send state.
5. Move the seven schedule fields to `ReportSchedule [screenScheduledId]` (#11).
6. Decided (R32): runs, jobs and deployments have `StatusItem`s; steps and runners a `statusCode`.
7. `moqui.report`: `Definition` renamed `ReportDefinition`, and the field renames of 6.5.
8. Done: one push mirror mechanism (`GitRepositoryMirror`, B9).
9. Keep typed restore references and derive the folder map from the registry. See file versions and recovery.
10. `EmailRule` conditions and actions as rows.
11. R23 settled. Use the offline snapshot import above.
12. The companions of 6.4 (`GitRepositoryState`, `EmailAccountSync`, `EmailRuleUse`), each small; and
    `InstancePreference.preferenceValue` as `text-very-long` (the core read's entity) so `DevAideSetting` can merge.

**Faults at the time of the read.** See the [fault register](../Data-Model-Review.md#11-faults-found-on-the-way)
for fixes to terminal access (S1), field widths (S4, S6), rule counts (T7) and drive operations. Include
path collisions, deletion and pruning in the file recovery checks.

## 10. Not checked

- No test, server or build was run; every finding is from reading. The `fetchTokenHash` fault in particular is not
  reproduced.
- `moqui.calc` (`CalcDocumentHead`, `CalcDocumentEdit`): read as definitions only; they are an edit log keyed by the
  `Definition` of the document and a sequence, and look sound.
- `moqui.database` beyond its definitions: `DatabaseJob`, `DatabaseJobStatement`, `DatabaseAudit`, `SavedQuery`,
  `GridView`. `DatabaseJob.statusId` is a `StatusItem`; `DatabaseAudit.runId` and `statementSeq` point at an
  `EtlRun` or a job without a relationship.
- `PrintJob`, `NetworkPrinter`, the screen themes, color schemes and fonts, `EmailIdentity`, `EmailSearch`,
  `EmailTextBlock`, `EmailOAuthProvider`: definitions only.
- dev-aide beyond `DevAideSetting`: `DevAideAudit`'s references, how `DevAideCredential.token` is used, and why two
  repository ids on `DevAideRoot` are text.
- The self-approval checks of merge requests, wiki reviews, deployments and pipeline approvals (3.5).
- Whether `EmailMessage.clientRef` can race, and `ClientRequestRef`'s code (3.6).
- `agent-code`'s extension of `TerminalSession` (`runtime/components/base/agent-code/entity/AgentCodeExtensions.xml:146`)
  and Smithy's of `GitWebhook` (`mr-mantle/entity/smithy/SmithyEntities.xml:482`): left to the reads of those domains.
- How the dev index removes the rows of a file that is gone, and whether `WikiPageLink` has a service that rebuilds
  it for every page.
- Campaign content against the wiki; the count of Java screen and form locations the port changed beyond the
  component names.
- The data and test files of the add-ons for repeated natural keys of `EmailAccountUser` beyond the demo rows named.
