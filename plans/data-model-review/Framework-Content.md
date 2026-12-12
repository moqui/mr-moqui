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

- Confirmed: `EmailAccountUser` and `TerminalSessionShare` take the natural key (every read is as of now);
  `TerminalOsAccount` and `ScreenPathAlias` are settings rows; every text key of the domain fits MySQL's 3,072 bytes
  (`AlertNotification` with 12 to spare).
- K4 changed: the three drive tables keyed by a path are rewritten on a rename by one service and orphaned by every
  other way a file moves; `ResourceRecent` is disposable, `ResourceTagMember` and `ResourceFavorite` need a sequenced id.
  The legacy location keys (`SubscreensItem`, `FormConfigUser` and four more) stay, with a value rewrite in the ETL:
  the port renamed the components their locations name.
- New class, proposed as a rule: 6 rebuilt and 14 disposable entities are outside section 2's rule when they are
  replaced under a new name; 7 are content addressed, where the type of the hash is what must be right.
- The username is in two terminal keys and decides which OS account a host session runs as: a security fault.
- Mail: the folder counts are the server's, not derived; no general extension of `EmailMessage`, one small one for the
  IMAP state; `EmailRemoteChange` already has the proposed retry fields.
- ETL: one mapping is one source to one target, a row at a time. The migration needs a key map, a set of ordered
  mappings, a composite lookup and a paged SQL source, none of which exist.
- Faults found: `GitDeployment.fetchTokenHash` is one character too short for its hash; git object ids are 63
  characters where SHA-256 needs 64; two push mirror mechanisms; `ownerId` means a user in reports and an opaque
  owner in CI.
- Largest work: the CI status fields (20 code files), the report names, the K3 renames, the locks into `NamedLock`.

## 2. Keys

### 2.1 A class the plan lacks: tables that are not the record

Section 2 binds a table whose rows cannot be made again. Three kinds in this domain are different:

| Kind | Entities | What an upgrade may do |
|---|---|---|
| Rebuilt from another source | `DevArtifactFile`, `DevArtifact`, `DevArtifactRef`, `DevArtifactBinding` (from the components' files: "built in the background at startup, each file's rows replaced when a reload reads it again", `FE/DevToolsEntities.xml:15-18`); `GitPipelineSchedule` (written again from `ci.xml` whenever the default branch moves, `crates/moqui-git/src/ci/queue.rs:659-700`; its `lastCheckDate` is lost); `WikiPageLink` (indexed from the page's text at each write, `FE/ResourceEntities.xml:884-889`) | Replace the entity by one of a new name and build it again. |
| Disposable: a convenience, a cursor a client resets, or work in flight | `ResourceRecent`, `UserRecentRecord` (the latest 50 a user, `FE/ScreenEntities.xml:123-125`), `DevArtifactCall` (observed calls, `crates/moqui-core/src/devtools/calls.rs:17`), `DevDataLoadBaseline`, `EmailUserChange` and the log part of `EmailUserState` (a reader is told to reset, `FE/BasicEntities.xml:1227-1229`), `EmailOutOfOfficeSent`, `EmailServerAccessToken`, `GitRunLogChunk` (removed when the job ends, `FE/GitCiEntities.xml:139`), `ContentBlobUpload`, `ClientUpload`, `ClientRequestRef`, `SqlRunToken`, `GitReviewRefusal`, `GitLease` | The same; what is lost is stated per entity. |
| Content addressed: the key is a hash of the content | `GitObject [repositoryId, objectId]`, `GitLfsObject [repositoryId, oid]`, `ContentBlob [blobId]`, `ContentBlobChunk [storageKey, chunkSeq]`; and by reference `GitCommitPush`, `GitCommitStatus`, `GitRef.objectId` | Nothing: this is the content. The key never changes, but its width does when the hash does (2.4). |

Proposal: an attribute on the entity (`rebuilt="true"`, `disposable="true"`, names open) that the lint (F1) and the
compatibility check (F2) read. Such an entity may have text or a path in its key, and may be replaced by a new entity
under a new name, which section 2 already allows: older members keep writing the old table, new members build the new
one, and the old table is dropped by hand later. A change of its key in place stays refused, since two versions would
write one table. Not rebuildable, though they look it: `DevArtifactProject` (an administrator's list), `EmailFolder`
(its counts are the server's, but the UID state decides what the next sync reads) and `GitRepositoryPathRedirect`.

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

| Entity | Key now | Natural key | Exception | Evidence |
|---|---|---|---|---|
| `EmailAccountUser` (new) | `[emailAccountId, userId, fromDate]` | `[emailAccountId, userId]` | No | Every read is as of now: `ECS:112-113`, `:426-427`, `:627-628`, `:841-842`, `:2464-2465`, `:2911-2912`, `:3022`; `crates/moqui-mail/src/sync.rs:1505-1512`; `mr-mantle/service/mantle/party/CommunicationServices.xml:1821-1822`, `PartyServices.xml:502-503`. Nothing reads a member as of a message's date. |
| `TerminalSessionShare` (new) | `[terminalSessionId, username, fromDate]` | `[terminalSessionId, userId]` | No | A session is short-lived; a share is found by `thruDate` empty (`crates/moqui-host/src/term/share.rs:59-65`, `:179`). The username in the key is 2.3. |
| `ScreenPathAlias` (legacy) | `[aliasPath, fromDate]` | `[aliasPath]` | No: a settings row | Read as "the newest row in the from/thru window" (`crates/moqui-core/src/screen/url.rs:643-651`). Nothing in the tree writes it and no data file has a row. |

`WikiPageCategoryMember [wikiPageCategoryId, wikiPageId]` and `ResourceDriveMember` (a sequenced id) already have
the dates as fields.

Services that create a second row for one natural key and will update (new `fromDate`, `thruDate` cleared):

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
| `ResourceFavorite [userId, driveId, path]`, `ResourceTagMember [tagId, driveId, path]`, `ResourceRecent [userId, driveId, path]` | **Rewritten by one service, orphaned by the rest.** `move#DriveMetadata` copies each row under the new path and deletes the old one, for the path and everything below it, reading every row of the drive to do so (`FS:1688-1697`); it is called by `rename#Resource` (`FS:1728`) and a move within a drive (`FS:1803`), and by nothing else in the tree. A move to another drive is a copy and a trash and carries none (`FS:1757-1765`). A trash leaves the rows (`FS:1913-1970`), so they come back with a restore and are orphans after `delete#TrashForever` (`FS:2032-2050`). A file changed by a push to a git drive's repository moves no row. The readers skip a row whose file is gone (`FS:1238-1246`, `:2412-2418`), and nothing removes one. | `ResourceFavorite` and `ResourceTagMember`: a sequenced id (`resourceFavoriteId`, `resourceTagMemberId`), `[driveId, path]` indexed, `path` as `text-long`; a rename is then an update, as it is for `ResourceShare.path` (`FS:1683-1686`). `ResourceRecent`: disposable (2.1); keep the key, and prune it (nothing does). A file id would be the real fix, but "a file of a git:// drive has no row of its own" (`FE/ResourceEntities.xml:611-613`), so the path is the only name a file has. |
| `ResourceDriveRecordFolder [driveId, folderPath]` | Never renamed: `folderPath` is a pattern (`party`, `asset/*/maintenance`) that the application's file services fix in code, loaded as seed data (`mr-boss/data/BossSetupData03CommonsAndPermissions.xml:95-121`). | Keep: a registry by a code-owned name. See 3.1 for its future under `RecordContent`. |
| `GitRepositoryPathRedirect [oldPathKey]` | Immutable by nature: the row is the old path. Written by `set#GitRepositoryPath` (`crates/moqui-git/src/service/hosting.rs:1088-1094`), read by the path lookup (`crates/moqui-git/src/server/path.rs:136`), and gone when a repository takes the path. `GitRepository` itself has `repositoryId` with a unique index on `repositoryPathKey` (`FE/ResourceEntities.xml:142`): the form K4 proposes. | Keep. |
| `GitRef [repositoryId, refName]`, `GitUpdateRef [updateId, refName]` | Immutable by nature: git has no rename of a ref; `changeType` is create, update, force or delete (`FE/ResourceEntities.xml:289`). | Keep. Width: 2.4. |
| `GitObject [repositoryId, objectId]`, `GitLfsObject [repositoryId, oid]`, `GitCommitPush [repositoryId, commitId]` | Immutable: a hash. | Keep. Width: 2.4. |
| `GitPipelineSchedule [repositoryId, pipelineName]` | Rebuilt: a pipeline renamed in `ci.xml` is a row deleted and a row created at the next move of the default branch (`crates/moqui-git/src/ci/queue.rs:685-700`). | Keep; rebuilt (2.1). |
| `GitLfsLock [lockId]`, unique `[repositoryId, lockPath]` | Already the proposed form. | Keep. |
| `DevArtifactFile [filePath]`, `DevArtifact [artifactId]`, `DevArtifactRef [filePath, refSeqId]`, `DevArtifactBinding [filePath, bindingSeqId]`, `DevArtifactCall [fromArtifactId, toArtifactId]` | Rebuilt per file by hash. `artifactId` is a name made of a kind and a location (`form:component://...#Name`, `FE/DevToolsEntities.xml:37-38`). | Keep; rebuilt or disposable (2.1). An id over 255 characters fails on MySQL (2.4). |
| `DevDataLoadBaseline [rootId, filePath]` | Orphaned: a renamed data file has no baseline, so its next load has no base for the three-way compare. | Keep; disposable. |
| `WikiPageAlias [wikiSpaceId, aliasPath]` (legacy) | Immutable by nature: the alias is the old path a moved page leaves (`FE/ResourceEntities.xml:886-888`; read at `.../resource/WikiServices.xml:104`, `:401`). `WikiPage` has `wikiPageId` and a unique `[wikiSpaceId, pagePath]` (`FE/ResourceEntities.xml:846`). | Keep. |
| `ScreenPathAlias [aliasPath, fromDate]` (legacy) | The alias is the identity. | `[aliasPath]` (2.2). |
| `SubscreensItem [screenLocation, subscreenName, userGroupId]`, `SubscreensDefault [screenLocation, defaultSeqId]`, `ScreenDocument [screenLocation, docIndex]`, `FormConfigUser [formLocation, userId]`, `FormConfigUserType [formLocation, userId, configTypeEnumId]`, `FormListFindUserDefault [screenLocation, userId]` (all legacy) | **Orphaned**, and it has happened once: the key is a `component://` location (a form's is "the screen location, `.form_list$` or `.form_single$`, and the form name", `crates/moqui-core/src/screen/saved_finds.rs:105-106`), and the port renamed the components (`component://SimpleScreens/...` and `component://MarbleERP/...` to `component://mr-marble/...`, `mantle-usl` and `mantle-udm` to `mr-mantle`; `docs/dev/Moqui-Java-Migration.md`, "Component and repository renames"). Every such row of a Java database names a location that no longer exists. No code rewrites a row when a screen file moves. | Keep the keys: a location is the only identity a screen or a form in a file has, the tables are small, and a sequenced id would not stop the orphaning. The ETL rewrites the locations (section 7). After the release a screen file that moves orphans its rows the same way and nothing says so: proposed, a `moqui lint` check that reports rows whose location does not resolve. |
| `UserRecentRecord [userId, recordEntity, recordId]` | Orphaned by an entity rename; the writer checks the entity exists (`.../org/moqui/ui/HomeServices.js:187`). | Keep the key, disposable; rename `recordEntity` to `recordEntityName` (3.3). |
| `EmailOutOfOfficeSent [emailAccountId, toAddress]`, `EtlValueMapEntry [valueMapId, fromValue]`, `EmailTemplateAttachment [emailTemplateId, fileName]` (legacy), `ScreenThemeIcon [screenThemeId, textPattern]` (legacy), `ClientUpload [userId, uploadId]`, `ClientRequestRef [userId, serviceName, clientRef]` | The text is the identity of the row (an address replied to, a source value, a client's own reference). | Keep. |
| `TerminalSessionShare [terminalSessionId, username, fromDate]`, `TerminalOsAccount [username, fromDate]` | **A username is editable** (`runtime/components/base/tools/screen/System/Security/UserAccount/UserAccountDetail.xml:209`), and the OS account a host session runs as is found by the username alone (`crates/moqui-host/src/term/host.rs:427-436`). A renamed user loses the mapping and the shares; a user later given the old name runs host programs as the first user's OS account. `TerminalRecording.username` is its owner the same way (`FE/TerminalEntities.xml:66-68`, `:79`). | `TerminalOsAccount [userId]` with `osUsername`, `fromDate`, `thruDate` as fields (one OS account a user; the history is the audit log); `TerminalSessionShare [terminalSessionId, userId]`; `TerminalRecording.userId`. `TerminalSession` keeps `username` beside `userId` as the audit's copy. A security fix as well as a key change. |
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
| A drive path is 255 characters in six entities | `path` on `ResourceShare`, `ResourceFavorite`, `ResourceTagMember`, `ResourceTrash`, `ResourceRecent`; no service checks the length (`FS`, searched for a limit). An upload writes a `ResourceRecent` row for each file (`FS:1381-1385`). | `text-long` where the path is not a key; for the two that keep it in a key, the lint's rule decides. Not checked: what MySQL does to an upload whose path is longer. |
| Git object ids are `text-short` (63) | `GitObject.objectId` (a key part), `deltaBaseId`, `GitRef.objectId`, `commitId`, `headCommitId`, `baseCommitId`, `mergeCommitId`, `oldObjectId`, `newObjectId`, `reviewedCommitId`, `lastCommitId`: 40 characters of SHA-1 today (the server advertises `object-format=sha1`, `crates/moqui-git/src/server/upload.rs:42`). Git's SHA-256 format is 64. | One dictionary type for an object id, 64 or more, before the release: a key type cannot change later. `versionName` has the same question: `text-short` in the framework and `id` (40) on Mantle's `PublicSitePage`, holding a commit id for a git drive. |
| A ref name is 255 characters | `GitRef.refName`, `GitUpdateRef.refName`. Not checked: whether the server refuses a longer ref before the insert. | State the limit in the receive check. |
| **`GitDeployment.fetchTokenHash` is `text-short`** | The value is the hex SHA-256 of the token, 64 characters (`crates/moqui-git/src/ci/token.rs:38-40`, written at `crates/moqui-git/src/ci/deploy.rs:1346-1366`), in a VARCHAR(63) (`FE/GitCiEntities.xml:338`). The other token hashes are `text-medium`. Not run: whether the write fails or a test covers it. | `text-medium`, as `GitJobRun.tokenHash`. To be filed. |

### 2.5 A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `ReportScheduleRecipient` (new) | `[screenScheduledId, recipientKind, recipientId]`: `recipientKind` is `user` or `group` and `recipientId` either's id (`FE/ReportEntities.xml:83-90`) | The pair is a polymorphic reference in a key. | `reportScheduleRecipientId`, with `userId` and `userGroupId` as two fields (the share field set, 3.7). |
| `AlertNotification` (new) | `[definitionId, contactId, groupId]` | Yes today: one pending notification per rule, contact and group (`crates/moqui-report/src/alert.rs:885-904`). It is state of the evaluator, at the index limit. | `alertNotificationId`, the three indexed unique. |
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

One name with two meanings: `ownerId` is a user on `Definition` (its relationship maps it to `UserAccount.userId`,
`FE/ReportEntities.xml`, `Definition`) and an opaque owner the application names, `id-long`, on `GitPipelineRun`,
`GitRunArtifact`, `GitCiSecret`, `GitCiEnvironment`, `GitRunnerPool` and `GitRunnerUsage` ("a group, an account",
`FE/GitCiEntities.xml:35-36`). Proposal: `Definition.ownerUserId` and `ScreenScheduled.reportOwnerUserId` (the name
ten other entities of the domain use), and `ownerKey` for the CI owner.

### 2.7 Extensions (K5)

| General entity | Fields | Proposal | Who reads and writes |
|---|---|---|---|
| `EmailMessage` (legacy, 27 added, `FE/BasicEntities.xml:676-724`) | Placement and mailbox state: `emailAccountId`, `emailFolderId`, `emailIdentityId`, `isRead`, `isFlagged`, `isAnswered`, `snoozedThruDate`, `archivedDate`, `scheduledSendDate`, `clientRef`, `lastSaveRef`; facts of any stored message: `messageDate`, `hasAttachment`, `snippet`, `messageSize`, `inReplyTo`, `referencesHeader` | **Stay.** The message list is one index, `[emailAccountId, emailFolderId, messageDate]` (`:752-753`), over fields a join would split between two tables; the quota is a sum of `messageSize` by account in a view on this entity (`:1091-1097`). In a deployment that uses the mail client nearly every row has them. | `ECS` (407 mentions of `emailAccountId`), `crates/moqui-mail`, and 84 other files. |
| | IMAP and POP state: `remoteUid`, `remoteFolderId`, `remoteUidl`, with the index `[remoteFolderId, remoteUid]` (`:758`) | **`EmailMessageRemote [emailMessageId]`.** Only the sync uses them: 50 mentions in `crates/moqui-mail/src`, 7 in `ECS`, none anywhere else. `EmailRemoteChange` already repeats them for a deleted message (`:1203-1208`). | `crates/moqui-mail/src/sync.rs`, `remote.rs`. |
| | Send state: `sendError`, `sendOutcome`, `sendClaimDate`; the settlement `sendSettlement`, `sendSettledByUserId`, `sendSettledDate`, `sendSettledReason` | Stay: they are the outbound message's lifecycle beside `statusId`, for the system's messages as well as the client's (`crates/moqui-mail/src/implementation.rs:968-978`, `:998-1030`, `:1040-1060`), and the Outbox filters on them. Rename the settlement to match `MessageDelivery`'s `resolvedByUserId`, `resolvedDate`, `resolutionNote`: one spelling for "a person concluded what an uncertain send did". | `implementation.rs`, `ECS` (27 mentions of `sendClaimDate`), Admin's mail queue. |
| `ScreenScheduled` (legacy, 7 added, `FE/ScreenEntities.xml:30-56`) | `reportDefinitionId`, `reportOwnerId`, `paused`, `pausedReason`, `deliveryMode`, `recipientCap`, `versionNumber` | **`ReportSchedule [screenScheduledId]`.** A report schedule is a user's transactional row with a revision, inside an entity marked `use="configuration"`; all seven are written by `crates/moqui-report/src/schedule.rs`, `delivery.rs` and `alert_delivery.rs` and read by nothing in the legacy screen runner. `ReportScheduleRecipient` and `ReportOccurrence` are keyed by `screenScheduledId` already. Not checked: whether a plain screen schedule can be paused. | `crates/moqui-report`. |
| `ScreenScheduledLock` (legacy, 2 added) | `reportRunningUntil` (integer milliseconds), `reportRunId` | To `NamedLock` (3.6); `lastRunTime` stays, it is the runner's cursor (`crates/moqui-core/src/service/jobs.rs:517-520`). | `crates/moqui-report/src/schedule.rs:999-1005`, `:1321-1330`, `:1635-1636`. |
| `GitRepository` (new, 30 fields) | State written at each push, fetch or collection: `headCommitId`, `lastUpdateDate`, `lastFetchDate`, `lastFetchError`, `lastPushMirrorDate`, `lastPushMirrorError`, `objectCount`, `storedBytes`, `lastGcDate`, `lastGcResult`; the lock `gcLeaseOwner`, `gcLeaseUntil` | `GitRepositoryState [repositoryId]` for the ten (D4); the lock to `NamedLock`. The configuration row (path, kind, URL, credentials, merge method) is then written only by a person. | `crates/moqui-git`. |
| `ResourceTrash`, extended by mr-boss (`mr-boss/entity/RecordFilesEntities.xml:16-21`) | `attachmentRecordEntity`, `attachmentRecordId`, `attachmentRowJson`, beside the framework's `restoreServiceName` | See 3.1: with `RecordContent` the snapshot is not needed. Until then: `recordEntityName`, `recordId` (3.3), in the framework's definition, since the framework's own field names the service that reads them. | `RFS:632-636`, `:652-660`; `mr-boss/service/ironstone/shared/RecordTrash.js:56-71`. |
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
- `RecordContent` has `thruDate` in the sketch. If removing a file ends the row instead of deleting it,
  `attachmentRowJson` is not needed, a restore clears `thruDate`, and the snapshot of a row inside another entity (ids
  the migration and a party merge cannot see) goes. `ResourceTrash` then needs only `restoreServiceName`,
  `recordEntityName` and `recordId`. A decision (section 9).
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
| `DevAideSetting [settingName]` | a name and `settingValue` (`text-long`): `siteComponents`, `networkGit` (`runtime/components/dev/dev-aide/src/settings.rs:16`, `:26`, `:120`) | No registry, no audit, no who or why. | `InstancePreference` rows described by `InstanceSetting`, as decided. `InstancePreference.preferenceValue` is `text-medium` (`FE/ServerEntities.xml:714`) and `siteComponents` is a list: the value needs `text-long` first. One Rust file and two tests name the entity. |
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
| `ReportRecipientDelivery` | `attemptCount`, `attemptDate`, `attemptId` (the claim, `crates/moqui-report/src/delivery.rs:1434-1437`), `statusId` to a `StatusItem`, `reasonCode` | `attemptDate` for `lastAttemptDate`; the claim is `attemptId` with status "sending", no expiry | `lastAttemptDate`; `leaseOwner` and `leaseExpireDate` in place of `attemptId`. |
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
has all of it and is the implementation to generalize; its names split at the colon into scope and key. The two
entities that hold a cursor beside the lock keep the cursor: `ScreenScheduledLock.lastRunTime` (legacy) and
`AlertRuleLock.lastEvaluated`, the second renamed `AlertRuleState [definitionId]` with `lastEvaluatedDate`.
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
| `TerminalSessionShare` | `username` (text), given by `sharedByUsername` | `writeAllowed` (Y or N) | `fromDate`, `thruDate` | `[terminalSessionId, username, fromDate]` |
| `WikiSpaceUser`, `WikiPageUser` (legacy) | `userId` | `allowAdmin`, `allowView`, `allowUpdate`, `receiveNotifications` | none | `[wikiSpaceId, userId]`, `[wikiPageId, userId]` |
| `FormListFindUser`, `FormListFindUserGroup`, `FormConfigUserGroup`, `DbFormUserGroup` (legacy) | `userId` or `userGroupId` | none | none | the pair |
| `ReportScheduleRecipient` | `recipientKind` and `recipientId` | none | none | the three |
| `EmailTextBlock`, `Definition` | `userGroupId` on the row | none | none | |
| `SavedQuery`, `GridView` | `isShared` (with every holder of the tool's permission) | none | none | |
| `GitBranchRule`, `GitCiEnvironment` | `pushUserGroupId`, `approverGroupId` | the field is the permission | none | |
| `GitMergeRequestReviewer` | `userId` | Not a share: a review assignment with a status. | | |

The one set: **`userId`, `userGroupId`** (a relationship each, exactly one set where both exist), **`permissionEnumId`**
with an enumeration type per entity, **`fromDate`, `thruDate`**, and `createdByUserId`, `createdDate` for who gave it.
The key follows Q1, not a blanket sequenced id: the natural pair where the member is always a user
(`EmailAccountUser`, `TerminalSessionShare`), a sequenced id where it is a user or a group or something else
(`ResourceDriveMember`, `ResourceShare`, `ReportScheduleRecipient`). Renames:

| Entity | Now | New |
|---|---|---|
| `ResourceShare` | `shareId`, `sharedWithUserId`, `sharedWithUserGroupId`, `sharedWithPartyId`, `sharedWithEmail` | `resourceShareId`, `userId`, `userGroupId`, `partyId`, `emailAddress`. Its `expireDate`, `revokedDate`, `acceptedDate` and `declinedDate` are the life of an invitation or a link and stay. |
| `ResourceDriveMember` | `driveMemberId` | `resourceDriveMemberId` |
| `EmailAccountUser` | key with `fromDate` | `[emailAccountId, userId]` |
| `TerminalSessionShare` | `username`, `sharedByUsername`, `writeAllowed` | `userId`, `createdByUserId`, `permissionEnumId` (view, write) |
| `ReportScheduleRecipient` | `recipientKind`, `recipientId` | `reportScheduleRecipientId`, `userId`, `userGroupId` |
| `GitCiEnvironment` | `approverGroupId` | `approverUserGroupId` |

The legacy wiki and form joins keep their names (Q9). A wiki space cannot be shared with a group; that is a feature
to add as a new entity when wanted, not a change to the legacy key.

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
| Push mirrors (both new) | `GitRepository.pushMirrorRemoteId`, `pushMirrorRefs`, `lastPushMirrorDate`, `lastPushMirrorError`, pushing through a `SystemMessageRemote`; and `GitRepositoryMirror` with a credential, patterns, back-off and a notification | The first: `push#GitMirror` (`crates/moqui-git/src/lib.rs:1414-1448`), a git ECA rule (`.../service/Git.gitecas.xml`) and `runtime/components/base/tools/screen/System/Resource/GitRepositoryDetail.xml`. The second: `crates/moqui-git/src/mirror.rs:21` and `store#GitRepositoryMirror`. Each takes its own lease. | One: `GitRepositoryMirror`. The four fields leave `GitRepository`; no data to convert before a release. The user decides. |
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
| `BusinessDataset.fieldSeqIds`, `conditionSeqIds` | `text-medium` | The fields and conditions of a data document that this dataset added, "the only ones its steward changes or removes" (`FE/ReportEntities.xml:46-49`): a security list cut at 255 characters. | A join entity each, or a `datasetId` on the document's field and condition rows; at least `text-long`. |
| `CollabDocument.editorUserIds`, `meetingEditorNames` | `text-medium` | The users whose changes are not yet in a version (`FE/ResourceEntities.xml:909`). | `CollabDocumentEditor [documentKey, userId]`: it is who a saved version is credited to. |
| `GitBranchRule.allowedMergeMethods` (enumeration ids), `requiredStatusContexts`; `GitWebhook.events`; `GitCiEnvironment.allowedRefs`, `dataTypes`; `GitRepository.pushMirrorRefs`; `GitRepositoryMirror.refPattern`; `EmailOutOfOffice.internalDomains`; `EtlMapping.matchFields` | `text-medium` | Each read whole as a list of names or patterns. | `text-long`; no join. |
| `GitUpdate.priorTips` | `text-very-long` | Object ids of every ref before the change. | As is. |
| `GitJobRun.needs` | `text-long` | job names | As is. |

### 6.3 JSON holding record ids (D3)

| Field | Holds | Proposal |
|---|---|---|
| `EmailRule.conditionsJson`, `actionsJson` | An action's value is "a folder id, name or path" for `moveToFolder` and "a label id or name" for `addLabel` (`ECS:4301`), a forwarding address, or an application's action by enumeration code. | Rows: `EmailRuleCondition [emailRuleId, conditionSeq]` (field, operator, value) and `EmailRuleAction [emailRuleId, actionSeq]` (action, `emailFolderId`, `emailLabelId`, value). A deleted folder or label can then be found in the rules; today nothing can tell. If JSON stays: the id form only, and a version in it. |
| `ResourceTrash.attachmentRowJson` | A whole content row with its key (`RFS:636`). | Goes with `RecordContent` (3.1). |
| `EmailRemoteChange.changeJson`, `EmailUserChange.changeJson` | Flags, keywords, an old folder name; `removedMessageIds`. | A payload of a short-lived row; stays, `text-very-long`. |
| `SavedQuery.parametersJson`, `GridView.sourceJson`, `layoutJson`, `EtlMapping.sourceConditionsJson`, `Definition.bodyJson`, `DefinitionVersion.bodyJson` | Configuration that names entities, fields and other definitions. | Stay. `DefinitionReference [definitionId, referencedId]` already holds a definition's references as rows, the pattern D3 asks for. |
| `DevAideRoot.hostedJson`, `DevAideServer.offerJson`, `setupJson`, `envPriorJson` | What a server answered or what Connect set. | Stay. |
| `GitJobRun.jobSpec`, `CalcDocumentEdit.opsJson`, `AlertInstance.labelsJson`, `AlertNotification.payloadJson`, `DatabaseAudit.detailJson`, `EtlRunError.rowJson` | Payloads. `jobSpec` lacks the suffix. | `jobSpecJson`. |

### 6.4 Derived values on an edited row (D4)

| Field | Who writes it and when | Proposal |
|---|---|---|
| `EmailFolder.unreadCount`, `totalCount` | **Not derived from local rows.** They are the IMAP server's counts at the last sync (`crates/moqui-mail/src/sync.rs:2367`, `:2752-2755`; "the services count the local messages", `FE/BasicEntities.xml:1144-1145`); the client's unread count is computed from messages (`ECS:809`), and `totalCount` is shown as the server's (`ECS:740`, `:762`). | Stay, renamed `remoteUnreadCount`, `remoteTotalCount` beside the other `remote*` fields. Ten of the folder's nineteen fields are sync state (`remoteUidValidity`, `remoteHighestModSeq`, `remoteUidNext`, `lastFlagScanDate`, `remoteRemovedDate`, the three `storeFail*`, the two counts) and four are a user's (`folderName`, `folderKindEnumId` with `kindByUser`, `subscribed`, `sequenceNum`). The row is not cached, not audited and has no revision, so D4's harms are absent; a companion `EmailFolderSync [emailFolderId]` is the tidy form and costs one crate. Proposed: leave, the user may prefer the companion. |
| `EmailRule.matchedCount` | Each run of the rules reads the rule and writes the count plus what matched (`ECS:4913-4917`): a write on a user's configuration row at each sync, and two runs at once lose counts. | `EmailRuleUse [emailRuleId]` with `matchedCount`, `lastMatchedDate`, or drop the count. |
| `EmailAccount.lastSyncDate`, `lastSyncError`, `quotaFullDate`, and the lock | The sync, each interval. The row also has the account's settings and `statusId`. | `EmailAccountSync [emailAccountId]` for the three; the lock to `NamedLock`. |
| `GitRepository`: ten state fields | 2.7 | `GitRepositoryState [repositoryId]`. |
| `ResourceShare.openedCount`, `lastOpenedDate`, `uploadCount`, `uploadBytes` | Each open and each upload through a link (`FS:3445`). `uploadCount` and `uploadBytes` are checked against the link's caps in the writer's transaction: the plan's second kind. | The upload pair stays. `openedCount` and `lastOpenedDate` are the third kind: `ResourceShareUse [resourceShareId]`, or stay on a row that is `cache="never"`; low priority. |
| `GitCiSecret.lastUsedDate`, `GitRunArtifact.lastUsedDate`, `GitRunner.lastContactDate`, `lastAddress`, `GitJobRun.lastContactDate`, `GitWebhook.lastDeliveryDate`, `lastDeliveryStatus`, `GitCiEnvironment.lastCommitId`, `lastDeploymentId`, `lastDeployDate`, `GitPipelineSchedule.lastCheckDate` | The CI engine. `GitCiSecret` and `GitWebhook` are configuration with an encrypted value; the others are run records. | Companions for the two configuration rows (`GitCiSecretUse`, and the webhook's last delivery is already its `SystemMessage` rows, so the two fields can go); the rest stay. |
| `GitMergeRequest.headCommitId`, `baseCommitId`, `mergeableEnumId`, `conflictPaths`, `lastUpdatedDate` | `refresh#MergeRequests` on every ref update (`FE/ResourceEntities.xml:405-406`). Rebuildable, on a row with a title and a description a user edits and an audited `statusId`. | Stay: the row is the merge request's state. `lastUpdatedDate` is its last activity, not a hand-kept change stamp: `lastActivityDate`. |
| `BusinessDataset.lastIndexedDate`, `lastIndexedCount`, `lastIndexedByUserId`, `fieldsChangedDate` | The index build, on a `configuration` row with `admittedDate` and `stewardUserId`. | A companion, or accept: low volume. |
| `UserRecentRecord.viewCount`, `DevArtifactCall.callCount`, `EtlRun` counts, `ReportOccurrence` counts, `ContentBlobUpload.receivedSize`, `ClientUpload.receivedSize`, `GitRepository.objectCount` | Run records and disposable rows. | Stay. |
| `DefinitionGitSync.lastPushDate`, `lastPullDate`, `lastError`; `DevAideServer.statusText`, `lastError`, `connectedDate`; `DevAideRoot.hostedDate` | State on configuration rows, low volume. | Stay. |

### 6.5 Lifecycle or classification

Only where judgment is needed. "Code" means a closed set the code owns, named `*Code`.

| Field | Values | Lifecycle? | Proposal |
|---|---|---|---|
| `GitPipelineRun.statusId`, `GitJobRun.statusId`, `GitDeployment.statusId` (`text-short`, audited; `FE/GitCiEntities.xml:47`, `:92`, `:345`) | waiting, queued, running, success, failure, error, cancelled; requested, waiting-pipeline and on | Yes: users see them, they are audited and indexed. The name says `StatusItem` and the value is a bare word. | `StatusItem`s with `statusCode` the present word and transitions, as `GitMergeRequest` has (`FE/ResourceEntities.xml:459-470`). The alternative, `statusCode` as a code, is half the work; the name `statusId` on a bare string cannot stay. 20 code files and 16 test files name these entities. |
| `GitJobStep.statusId`, `GitRunner.statusId` | pending to skipped; active, revoked | A step's is a run's detail; a runner's is one bit | `statusCode`; `GitRunner.revokedDate` in place of a status. |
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
  `ReportDefinitionReference`, since a rename is free now and `Definition` alone will be wanted elsewhere.
- **A revision.** `versionNumber` is the optimistic revision on `Definition`, `BusinessDataset`, `ScreenScheduled`
  and `ReportOccurrence` and the business version in `DefinitionVersion [definitionId, versionNumber]`;
  `DatabaseConnection.revision` is a pool generation. Under section 6's rule: `revision` for the concurrency number,
  `versionNumber` only in `DefinitionVersion`.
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
| `ScreenPathAlias [aliasPath, fromDate]` | `[aliasPath]` | Rows collapsed: the row in effect, else the latest; the earlier periods to audit rows. |
| `SubscreensItem [screenLocation, subscreenName, userGroupId]` | unchanged | `screenLocation` and `subscreenLocation` rewritten by the component renames (`component://SimpleScreens/` and `component://MarbleERP/` to `component://mr-marble/`, `mantle-usl` and `mantle-udm` to `mr-mantle`); a row whose location does not resolve is reported, not dropped. |
| `SubscreensDefault`, `ScreenDocument` (`screenLocation`, `docLocation`), `FormConfigUser`, `FormConfigUserType` (`formLocation`), `FormListFindUserDefault` (`screenLocation`), `FormListFind.formLocation`, `FormResponse.formLocation`, `WikiSpace.decoratorScreenLocation`, `ScreenThemeResource` values, `EmailTemplate` screen locations | unchanged | The same rewrite, a value map on a prefix. Two rows that differ only in a prefix that now maps to one (a form of SimpleScreens and its MarbleERP extension) collide: the ETL keeps the later and reports the other. Not checked: how many Java locations changed beyond the component name. |
| `DbResource`, `DbResourceFile`, `DbResourceFileHistory` | the same, in the `content` group | Copied to the content database when it is a separate one; large `fileData` to blobs by `migrate#DbResourceBlobs`. Paths under the tree that name a component follow the same rewrite. |
| `EmailMessage [emailMessageId]` | the same, 27 fields added | One to one; the added fields empty (a Java message is in no account). If `EmailMessageRemote` is made, nothing of a Java row goes there. |
| `ScreenScheduled`, `ScreenScheduledLock` | the same; the report fields in `ReportSchedule` and `NamedLock` | One to one; a Java row has none of the moved fields. |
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
| Rows collapsed (several periods of one natural key to one row, the others to audit rows) | Only as SQL the mapping's author writes (a window function), with a second mapping for the audit rows. A SQL source is read at once, capped at 200,000 rows (`crates/moqui-tools/src/etl/source.rs:43`, `:360`). | A paged SQL source (a key column to page by), or a collapse step: `groupFields` and an order on the mapping, with "keep first, send the rest to mapping X". |
| A key generated and mapped (22 content id sequences into one, the sequenced ids of Q1's exceptions) | No. A create with no key gets a sequenced id; nothing records which old key became which id. A lookup can find a target row by one field (`lookupMatchField`), which works only where the target keeps the old key in a column, as `ProductBomItem.legacyAssocKey` does. | **`EtlKeyMap [keyMapName, sourceKey]` with `targetId`**, written by a mapping that generates ids and read by a lookup in later mappings. It is also what makes a rerun during a cutover give the same ids. |
| A lookup by a composite key (`[partyId, noteDate]`) | No: one match field. | `lookupMatchFields`, or a lookup through the key map with a composed source key. |
| An order among mappings, run as one migration and resumed | No: a run is one mapping; `EtlRun` has no parent. | **`EtlMappingSet` with members in order**, and a set run that `EtlRun` rows belong to (`etlSetRunId`). |
| A source that is the Java database | An entity source reads the instance's own entities, so a legacy entity commented out (Q5) or removed (Q3's notes) cannot be an entity source; it is a SQL source on its table in the instance's own database, which works on a production instance. An external connection (`ext:<connectionId>`) is refused on a production instance (`crates/moqui-tools/src/ext.rs:57`), so a migration that reads a second database runs only where the instance is not production. | A decision: migrate in place (MR started on a copy of the Java database, the table check adds what is missing) or from a second database; and whether a migration run is exempt from the production gate. |
| A shipped mapping | Yes: `EtlMapping` is `use="configuration"` with `mappingId`; `ownerUserId` decides who may change it. | A mapping the product ships needs an owner that is not a person, and `mappingId` values that are names. |
| An outcome per row | Yes: `EtlRunError` for the first 1,000 errors and a CSV of all (`FE/DatabaseEntities.xml:266-267`). | |

`EtlRun` as the base of Mantle's import batches was dropped by the People read; nothing here changes that. `EtlRun`'s
own names: `runId` to `etlRunId`, `startTime` and `endTime` (6.5).

## 8. Size of the work

Files that name the entities, by a search of service and script, screen, Rust (tests apart), data and test files. A
file that names two entities of a row is counted once in the row.

| Change | Entities | Service | Screen | Rust | Data | Test |
|---|---|---|---|---|---|---|
| Sequenced id for `ResourceFavorite`, `ResourceTagMember`; pruning `ResourceRecent` | 3 | 5 | 0 | 0 | 0 | 8 |
| Terminal: `userId` in place of `username` | 3 | 2 | 3 | 6 | 0 | 1 |
| `EmailAccountUser` natural key | 1 | 5 | 1 | 1 | 3 | 15 |
| Share field set (`ResourceShare`, `ResourceDriveMember`) | 2 | 4 | 0 | 1 | 1 | 14 |
| CI status fields to `StatusItem` or code; `gitJobRunId` | 5 | 9 | 0 | 11 | 0 | 16 |
| Git object id type | about 12 fields | no code change if only the type widens | | | | |
| Locks to `NamedLock` (`GitLease`, the two report locks, the two on-row leases) | 5 | 6 | 0 | 13 | 0 | 19 |
| `EmailMessageRemote` | 1 new | 1 | 0 | about 6 | 0 | not counted |
| Mail companions and `EmailRule` rows (`EmailRemoteChange`, `EmailFolder`, `EmailRule` named) | 3 | 17 | 4 | 6 | 1 | 24 |
| `ResourceTrash` and the record fields | 1 | 6 | 0 | 0 | 1 | 7 |
| `UserRecentRecord`, `CollabDocument` renames | 2 | 6 | 2 | 2 | 0 | 4 |
| `DevAideSetting` to `InstancePreference` | 1 | 0 | 0 | 1 | 0 | 2 |
| ETL: key map, mapping set, renames | 5 and 2 new | 2 | 7 | 6 | 1 | 7 |
| Report renames (`Definition` and the alert and delivery fields) | 13 | not counted: the entity name `Definition` cannot be searched as a word; `crates/moqui-report` has about 35 source files and mr-boss's Insights is its main caller | | | | |
| Push mirror: one mechanism | 2 | 2 | 1 | 2 | 0 | 1 or more |

## 9. Corrections to the first pass

- **K4** counted "text that can change" by type. In this domain most text keys are immutable by nature (a hash, a ref
  name, an old path, an author's name) or belong to a table that is rebuilt. The ones that move are three drive
  tables and two terminal tables, and the legacy location keys, which already moved once at the port.
- **K4's proposal** ("a sequenced id with a unique index on the natural columns") does not fit a path: a unique
  index on a 255-character column is the same limit under another name, and the path wants `text-long`. An ordinary
  index on `[driveId, path]` and a check in the service.
- **K1.** `TerminalSessionShare` and `TerminalOsAccount` are listed for their date; the larger fault is the username.
  `ScreenPathAlias` is listed as a dated association; it is a settings row keyed by a path.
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
- **M10** has no framework row; the two push mirror mechanisms are one, both new.

**Decisions the user must make that the plan does not list**

1. The class of 2.1: an attribute for rebuilt and disposable entities, exempt from the key rules and replaceable
   under a new name; and which entities carry it.
2. Git object ids and `versionName`: one type wide enough for SHA-256 now, or stay at 63 and accept that a SHA-256
   repository is a new entity later.
3. The terminal's `username` keys to `userId` (a security fix; to do whatever else is decided).
4. `EmailMessage`: no general extension, `EmailMessageRemote` for the three IMAP fields, the send state in place; or
   the user's own split.
5. `ReportSchedule [screenScheduledId]` for the seven fields added to the legacy `ScreenScheduled`.
6. The CI `statusId` fields: `StatusItem`s, or bare codes renamed `statusCode`.
7. `moqui.report`: `Definition` renamed `ReportDefinition`, and the field renames of 6.5.
8. One push mirror mechanism (`GitRepositoryMirror`).
9. `RecordContent` rows ended, not deleted, when a record file is removed, so `ResourceTrash.attachmentRowJson` goes;
   and the records drive's folder map written from the registry.
10. `EmailRule` conditions and actions as rows.
11. The ETL: `EtlKeyMap`, `EtlMappingSet`, a paged SQL source; migrate in place or from a second database; the
    production gate for a migration run.
12. The companions of 6.4 (`GitRepositoryState`, `EmailAccountSync`, `EmailRuleUse`), each small; and
    `InstancePreference.preferenceValue` as `text-long` (the core read's entity) so `DevAideSetting` can merge.

**Faults in behavior found on the way** (to be filed): `GitDeployment.fetchTokenHash` (2.4); the OS account found by
a username that can be given to another user (2.3); drive favorites and tags orphaned by a move to another drive, a
permanent delete or a change from outside `FileServices`, and `ResourceRecent` never pruned (2.3);
`move#DriveMetadata` reads every favorite, tag and recent row of the drive for each item moved (`FS:1689`);
`EmailRule.matchedCount` loses counts under two runs at once (6.4); `BusinessDataset.fieldSeqIds` cut at 255
characters on MySQL while it is the list of what a steward may change (6.2).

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
