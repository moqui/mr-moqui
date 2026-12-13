# Data model review: framework, security, server and the basics

The domain read of [Data-Model-Review](../Data-Model-Review.md) for `moqui.security` and below, `moqui.server` and
`moqui.server.instance`, `moqui.service` and below, `moqui.basic` (not email), `moqui.entity` and below, `moqui.edge`,
`moqui.monitor`, `moqui.olap` and `moqui.test`: 224 entities, 101 legacy and 123 new. Read on 2026-12-12. Paths are
relative to the repository root; `entity/X` is `runtime/components/base/framework/entity/X`, `fw/X` is
`runtime/components/base/framework/service/org/moqui/X`, `tools/X` is `runtime/components/base/tools/X`, `mantle/X`
is `runtime/components/addon/mr-mantle/service/mantle/X`; a Rust path starts at `crates/`, and one given without its
crate (`user/authz.rs`, `service/jobs.rs`) is under `crates/moqui-core/src/`. The locks and counters outside these
packages were read too, because decision Q8 merges them here.

## 1. Summary

- Locks (Q8): the ten are three mechanisms. Five, and a sixth found in a counter table, are one lease and merge into
  `NamedLock`; two only lock a row for a transaction; three are a schedule's state with a lease and do not merge whole.
- Counters (Q8): `AccountAttempt` already is the general counter (about 20 callers); the three day counters fit it,
  the two voice failure entities are block lists and stay.
- R8: one framework `OperationReceipt` for `OperationResult` and `ClientRequestRef`, which Mantle uses;
  `PostingOperation` shrinks to an extension. Two more races found (`DeviceCredential`, `RecoveryAction`).
- Q1: `UserGroupMember` and `UserGroupPermission` are exceptions by the test (the access review reads them as of a
  past date); the natural key is proposed anyway, the earlier periods in `AuthzHistory`: 1,312 seed rows load by key.
- The audit log records no delete, ties no fields of one update together and names a row by key position.
- `NUMERIC(32,12)` does not fit the Rust decimal; `SchemaDiff` compares no keys; a `use="runtime"` class is proposed.
- Largest work: the lock module (9 Rust modules), the receipt (about 60 files), the two authorization keys.

## 2. Keys

### Dated associations (Q1)

| Entity | Key now | Natural key | Exception by the test | Evidence |
|---|---|---|---|---|
| `UserGroupMember` (legacy) | `[userGroupId, userId, fromDate]` | `[userGroupId, userId]` | **Yes by the test; natural key proposed** | Below. |
| `UserGroupPermission` (legacy) | `[userGroupId, userPermissionId, fromDate]` | `[userGroupId, userPermissionId]` | **Yes by the test; natural key proposed** | Below. |

No other dated association is in these packages (`ScreenPathAlias` is the content read's; `EmailAccountUser` and
`PhoneNumberUser` the other two framework reads').

**Who reads them.** Every authorization read is by one side and as of now, never by the full key:

| Reader | Where | How |
|---|---|---|
| A session's groups | `crates/moqui-core/src/user/authz.rs:1090-1110` | All rows of the user, kept where `membership_open(row, now)`; cached on the session. `membership_open` reads a row with no `fromDate` as closed (`:1288-1294`): with the date an ordinary field it must read an empty one as open. |
| Presenter and delegation checks | `authz.rs:1343-1378`, `:1401-1440` | The user's rows and each group's grants, open now. |
| Permissions, preferences | `user/withhold.rs:366-390`, `:628`; `user/preference.rs:176`, `:295-301`; `user/device.rs:436` | By `userId` or `userGroupId`, as of the effective time. |
| Security checks, SSO | `service/security_checks.rs:139`, `:341`, `:428-462`; `service/sso.rs:892-903`, `:1086-1090` | By one side, now. |
| Notices, reports, quotas, instances | `notify/message.rs:510`; `moqui-report/src/delivery.rs:47`, `schedule.rs:1534`; `moqui-llm/src/usage.rs:800`, `trigger.rs:979-992`; `moqui-instance/src/shares.rs:101`, `link.rs:318` | By group, now. |
| Mantle and mr-boss (about 45 service files) | for example `mantle/request/Assignment.js:82`, `:104-117`; `mantle/party/Identity.js:243-246`; `mr-boss/service/ironstone/commons/ShareGroups.js:55` | `conditionDate("fromDate", "thruDate", now)` by group or user. |
| **The access review** | `fw/admin/AccessCapabilities.js:468-475` (`gatesAsOf(at)`), `:514`, `:556`, `:634-655` | **As of `at`, a past time**: the members of a group and the groups that held a permission then, from the rows' own dates with deleted rows put back from `AuthzHistory` (`fw/admin/AccessHistory.js:118-133`, `withDeleted`). |

**Who writes them.**

| Writer | Where | A second row for one natural key? |
|---|---|---|
| Admin `store#Membership` | `fw/admin/Access.js:598-670` | **Yes, on purpose**: "An ended membership is kept as it was; add a new one" (`:635-636`); a new row is refused only where its dates overlap one (`:639-646`). `end#Membership` sets `thruDate` on the row found by its `fromDate` (`:589-595`, `:684-710`). |
| Admin grants | `Access.js:961-985` | Yes: an added permission is a create with a new `fromDate`; an ended one keeps its row. |
| Admin bundle proposal | `Access.js:1227-1235` | Yes, after an ended row (skipped only while one is open). |
| SSO role mapping | `crates/moqui-core/src/service/sso.rs:838-871`, `:875-881` | **Yes**: a role lost sets `thruDate` (`:855-867`), the role regained creates a row at now. A user whose provider role comes and goes gets a row each time. |
| Mantle case teams | `mantle/request/Assignment.js:84-91` | Yes: off the team sets `thruDate`, back on creates. |
| Mantle invitations, lifecycle | `mantle/party/Invitations.js:924-934`; `mantle/party/Lifecycle.js:422-434` (end), `:1389-1400` (undo: `thruDate` cleared on the same row) | Invitations yes; the offboarding undo already reopens the row. |
| Tools screens | `runtime/components/base/tools/screen/System/Access/GroupDetail.xml:136-146`, `:196-201`; `.../Security/UserAccount/UserAccountDetail.xml:66-68` | Entity-auto by the full key. |
| Marble | `runtime/components/addon/mr-marble/screen/SimpleScreens/Party/EditParty.xml:118-130` | Through `store#Membership` and `end#Membership`, passing `fromDate`. |
| Account creation | `fw/impl/UserServices.xml:651-654`; `mantle/party/PartyServices.xml:1002` | First row. |
| Seed and demo data | 529 `UserGroupMember` rows in 8 files, 783 `UserGroupPermission` rows in 42 (36 of them with a `thruDate`, the way a seed file retires a grant) | **None**: no natural key has two `fromDate` values in any data file (counted by script over `runtime/components`). |

**The finding.** By the test the batch 1 and 2 reads used (who reads the row with a date other than now, who relies
on two periods for one key), both entities are exceptions: the access review reads them as of a past date, and Admin
and SSO make a second row on purpose. A sequenced id (`userGroupMemberId`, `userGroupPermissionId`) keeps that code
as it is. This read proposes the natural key all the same, for reasons the Mantle exceptions did not have:

- **Seed data loads by key.** 1,312 rows in 50 files, and every Moqui Java deployment's own files, are written
  `<UserGroupMember userGroupId userId fromDate/>` and stored by primary key at each load. With the natural key they
  load unchanged (`fromDate` becomes a field). With a sequenced id every row needs a stable id written in the file, or
  each load makes another membership.
- **The history exists, apart from the row.** `moqui.security.AuthzHistory` is "the dated history of the
  authorization rows that have no dates of their own" (`fw/admin/AccessHistory.js:1-15`): the row before and after
  each change as JSON, read as of a time by `asOf` (`:85-113`). It records `ArtifactAuthz`, `ArtifactGroupMember`,
  the filters, and for these two only their deletes (`:24-26`; `entity/AccessHistory.eecas.xml:43-49`). Recording
  every change of them is two attributes there; the review then reads the row's own dates for the period in effect
  and `AuthzHistory` for the ones before, and "undated" is already its word for what the history does not reach.
- **The audit log names both sides only under the natural key** ([the audit log](#the-audit-log-and-a-key-change)):
  `mantle/party/Identity.js:442` finds a user's membership changes by `pkSecondaryValue`, and the
  `AuditProjection` rows of these entities say the first key value is a group
  (`runtime/components/base/framework/data/AdminAuditData.xml:47-49`; Mantle's for the members,
  `runtime/components/addon/mr-mantle/data/10-seed/PartyAndIdentity.xml:135-141`).

Under the natural key, what changes: `Access.js` reopens an ended row (new `fromDate`, `thruDate` cleared) where it
creates (`:636`, `:666-667`, `:963-970`, `:1232-1234`); `sso.rs:875-881`, `Assignment.js:91`, `Invitations.js:928`
become a store; `memberRow` (`Access.js:589-595`) finds by the two ids; `AccessHistory.js:25-26` drops `fromDate` from
`KEYS`; `fromDate`'s `enable-audit-log="create"` becomes `"true"` (`entity/SecurityEntities.xml`, both entities);
the Tools and Marble transitions stop passing `fromDate` as a key. Not checked: the 1,028 and 533 mentions in tests
for one that makes two rows for one key.

**The decision for the user** (new; not in the plan's list): natural key with `AuthzHistory` as the record of earlier
periods, or the exception and ids in every seed file. R10 gave the split by the test alone; here the test and the cost
point opposite ways.

### Events keyed by their time

| Entity | Key now | New key | What refers to the row by its date today |
|---|---|---|---|
| `UserLoginHistory` (legacy; `passwordUsed` removed) | `[userId, fromDate]` | `userLoginHistoryId` | Nothing reads by the full key. The writer already works around the key: it skips a second row within a minute, and on a taken key writes again one millisecond later (`crates/moqui-core/src/user/login.rs:644-667`). The new-device rule passes the row's `fromDate` (`entity/Security.eecas.xml:297-303`) to a service that reads a range (`fw/admin/IdentityNewDevice.js:74-104`). Lists by user: `tools/screen/System/Security/UserAccount/UserAccountDetail.xml:117`, `mantle/party/Identity.js:208`, `:409`. It is on the read fence's allowed list (`crates/moqui-entity/src/entity/fence.rs:66`). |
| `UserPasswordHistory` (legacy) | `[userId, fromDate]` | `userPasswordHistoryId` | Read by user, ordered by `fromDate`, the oldest removed (`fw/impl/UserServices.xml:400-424`); written there (`:416`) and at a rehash (`login.rs:2474`). |
| `SystemMessageError` (legacy) | `[systemMessageId, errorDate]` | `systemMessageErrorId` | Written with `errorDate` now (`fw/impl/SystemMessageServices.xml:241`, `:430`; `mantle/edi/X12.js:128`; `mantle/product/StoreChannels.js:1008`). Every read is by message, newest first (`fw/admin/OperationMessages.js:263`, `:496`, `:668`; `StoreChannels.js:287`, `:638`; `crates/moqui-git/src/service/hosting.rs:1988-1992`; `tools/screen/System/Integrations/SystemMessageDetail.xml:106`). Two failures of one message in one millisecond collide today. |
| `EntitySyncHistory` (legacy) | `[entitySyncId, startDate]` | `entitySyncHistoryId` | Created by the sync run (`crates/moqui-core/src/service/system_sync/entity_sync.rs:135`), listed by a screen (`tools/screen/System/EntitySync/EntitySyncHistory.xml:27`). |
| `DeployedComponentHistory` (new) | `[componentName, historyDate]` | `deployedComponentHistoryId` | Written by the deploy (`crates/moqui-devkit/src/deploy/git.rs:1973`, `deploy/load.rs:43`); on the mesh guard list (`crates/moqui-core/src/service/mesh_admin.rs:1703`). |

None is the target of a relationship, so the ETL makes the legacy ids freely. `AuthzHistory`, `SecretAccessLog`,
`VaultEvent`, `ServiceJobRun` and `EntityAuditLog` already have a sequenced id.

### A match dimension or a type in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `ArtifactGroupMember` (legacy) | `[artifactGroupId, artifactName, artifactTypeEnumId]` | Yes: the type is part of what is named (a screen and a service may share a name). | Keep. |
| `UserGroupScreenTheme`, `UserScreenTheme` (legacy) | `[owner, screenThemeTypeEnumId]` | Yes: one theme of a type. | Keep. |
| `UserPreference`, `UserGroupPreference` (legacy) | `[owner, preferenceKey]` | Yes. | Keep ([M4](#policies-and-settings-m4)). |
| `LocalizedEntityField` (legacy) | `[entityName, fieldName, pkValue, locale]` | Yes. | Keep; it is one of the record references of [M3](#references-to-any-record-m3). |
| `GeoPostalCodePlace` (new) | `[geoId, sourceKey, placeName]`, the name `text-medium` | A display name in a key (K4). | `geoPostalCodePlaceId`, the three indexed. Not read: its writer (the importer). |
| `TransferItem` (new) | `[transferId, itemSeqId]`, an integer | A line of a batch. | Keep; the integer is `itemSeq` by the naming rule. |
| `VaultKeyVersion`, `VaultMember`, `VaultItemHistory`, `InstanceRecoveryShare`, `EdgeReplicaValue` (new) | a version, an index or a hash as the last part | The version is the identity. | Keep. Not read in code. |
| `AppInstanceEnv`, `AppInstanceVolume`, `AppInstanceHostConfig`, `InstanceKind*` | `[owner, name]` | A name owned by the parent. | Keep. |

### Key names (K3)

New entities only; the legacy ones keep theirs. A registry keyed by its code-owned name (`settingKey`, `providerKey`,
`descriptorKey`, `jobName`, `topic`, `hostName`) is K6's form and stays; an extension that shares its parent's key
(`InstancePreference`, `CapabilityBundle [userGroupId]`, `UserStatus [userId]`, `GeoPostalCode [geoId]`,
`DeployedComponentAttestation`, `AcmeChallenge` and `AcmeCertificate [hostName]`, `TopicRegistration [topic]`,
`JobRegistration [jobName]`) is K5's.

| Entity | Key now | New name | Shares the name with |
|---|---|---|---|
| `VaultDelivery` | `deliveryId` | `vaultDeliveryId` | seven others, the legacy `Delivery` among them |
| `WebPushSubscription` | `subscriptionId` | `webPushSubscriptionId` | Mantle's `Subscription` |
| `RecoveryAction`, `RecoveryPolicy`, `RecoveryDecision`, `RecoveryAdapter`, `RecoveryControl` | `actionId`, `policyId`, `decisionId`, `adapterId`, `controlId` | `recoveryActionId` and so on | `actionId` with two Mantle entities |
| `MonitorIncident`, `MonitorRegression`, `MonitorBaseline`, `SyntheticCheck` | `incidentId`, `regressionId`, `baselineId`, `checkId` | `monitorIncidentId`, `monitorRegressionId`, `monitorBaselineId`, `syntheticCheckId` | |
| `ScrapeTarget`, `TransferTarget` | `targetId` both | `scrapeTargetId`, `transferTargetId` | each other and `FlowTarget` |
| `TransferBatch` | `transferId` (`id-long`) | `transferBatchId` | `AgentContextTransfer` |
| `IngestKey`, `SecretKeyring` | `keyId` both | `ingestKeyId`, `secretKeyringId` | each other |
| `SsoHandoff`, `RegistrationChallenge`, `DelegatedSession` | `handoffId`, `challengeId`, `delegationId` | `ssoHandoffId`, `registrationChallengeId`, `delegatedSessionId` | `handoffId` with `AgentHandoff` |
| `EdgePairingCode`, `ClientPairingCode` | `pairingCodeId` both | `edgePairingCodeId`, `clientPairingCodeId` | each other |
| `DeviceCredential`, `DeviceRouteGroup` | `deviceId`, `routeGroupId` | `deviceCredentialId`, `deviceRouteGroupId` | `deviceId` with `KioskDeviceNotice` |
| `UserAppPassword`, `UserSshKey` | `appPasswordId`, `sshKeyId` | `userAppPasswordId`, `userSshKeyId` | |
| `VaultLease`, `VaultKeyCheck`, `VaultDeviceMemory`, `VaultPersonalKey`, `VaultRecoveryKey`, `VaultRecoverySession` | `leaseId`, `keyCheckId`, `deviceMemoryId`, `personalKeyId`, `recoveryKeyId`, `recoverySessionId` | each with `vault` in front | |
| `InstanceEnvironment`, `InstanceCluster` | `environmentId`, `clusterId` | `instanceEnvironmentId`, `instanceClusterId` | `GitCiEnvironment` |
| `EdgeQueueItem`, `EdgeMailDelivery`, `ServiceOutbox` | `queueItemId`, `mailDeliveryId`, `outboxId` | `edgeQueueItemId`, `edgeMailDeliveryId`, `serviceOutboxId` | `outboxId` with `ForumOutbox` |
| `ClusterMessage`, `HttpSession` | `messageId`, `sessionId` | `clusterMessageId`, `httpSessionId` | `messageId` with `AgentMessage` |
| `ClusterMember`, `InstanceDrain` | `instanceId` both | Keep: `InstanceDrain` is an extension of the member; `SipNode` and `CallMediaNode` (the comms read's) are the same id. | |
| `EdgeClient` | `pairedNodeId` | Keep: every edge entity refers to it by this name. | |

`DeviceCredential.deviceId` and the vault ids are named in client protocols; not checked which renames reach a wire
format.

### Extensions (K5)

`AppInstance` is the one general entity of the domain the port widened: 48 fields, 42 added (four removed). The added
fields are four groups, three of which are written by a loop and not by the person who configures the instance:

| Extension keyed by `appInstanceId` | Fields | Why apart |
|---|---|---|
| `AppInstanceObserved` | `observedState`, `observedHealth`, `observedDate`, `sealState`, `sealCheckedDate`, `sealedSince`, `linkState`, `linkCheckedDate`, `schemaHash`, `imageDigest`, `componentCommits`, `clusterMembers` | Recomputed by the monitor (`crates/moqui-instance/src/monitor.rs`, 7 mentions; `lifecycle.rs`, 10; `fleet.rs`, 5): the derived values of D4 on a row whose other fields are configuration and audit logged. |
| `AppInstanceLink` | `pairingTokenHash`, `pairingTokenExpires`, `linkKeyFingerprint`, `linkBundleKey`, `linkPairedDate`, `linkAddress`, `linkSignPublic`, `sshAddress`, `sshUser`, `sshHostKey` | The pairing of the parent with the instance: a one-use token and pinned keys (`crates/moqui-instance/src/link.rs`). |
| `AppInstanceSeal` | `approverSet`, `bootstrapDate`, `unsealProofKey`, `unsealProofTrust`, `recoverySetId`, `sealBundleDate`, `sealBundleHash`, `unsealKeyPublic`, `unsealKeySignature`, `unsealKeyExpires`, `unsealAddresses` | Sealed-secrets state of the instance. |
| stays on `AppInstance` | `instanceKindId`, `environmentId`, `clusterId`, `hostPort`, `networkName`, `tlsCertificate`, `databaseName`, `databaseUser`, `desiredStateEnumId` | What a person sets. |

The grouping is from the field names and the modules that name them; the writers were not read field by field. The
entity is legacy only in name: Java's ten fields were a Docker launcher's, and four of them are gone
([the migration map](#7-the-migration-map)).

### The audit log and a key change

How it is written (`crates/moqui-entity/src/entity/field_rw.rs`):

- One row per changed field that has `enable-audit-log` (`:899-933`): on a create a non-empty value of a field
  flagged `true` or `create`; on an update a changed value of one flagged `true` or `update` (`update` skips the
  first value set, `:911-914`). **A delete writes nothing** (`:876`), as in Moqui Java, which logs from its create
  and its update alone (`../moqui/framework/src/main/groovy/org/moqui/impl/entity/EntityValueBase.java:1559`, `:1716`).
- The row is identified by position in the key (`put_pk`, `:1179-1208`): the first key field's value in
  `pkPrimaryValue`, the second in `pkSecondaryValue`, the rest as `name:'value',...` in `pkRestCombinedValue`. The
  entity is its full name in `changedEntityName` (`:1133-1136`).
- Values are text: a timestamp ISO 8601 in UTC (`audit_value_text`, `:1098-1105`); a key part is its plain text.
- Nothing ties the rows of one update together: each row takes the time by itself (`changed_now`, `:1215-1217`).
- The indexes lead with `changedEntityName` and `pkPrimaryValue` (`entity/EntityEntities.xml:36-39`); none covers
  `pkSecondaryValue`.

How it is read: by entity and `pkPrimaryValue` in about 30 screens and services (for example
`mantle/work/ProjectReportServices.xml:108-110`, `tools/screen/System/Audit/AuditChanges.xml:225-229`); by
`pkSecondaryValue` in `mantle/party/Identity.js:442` (a user's memberships) and
`ProjectReportServices.xml:169-171` (a sprint's tasks); through `moqui.server.AuditProjection`, whose seed rows say
what an entity's first and second key value are, a user, a group, plain or hidden (`entity/ServerEntities.xml:1086-
1108`; `fw/admin/Audit.js:351`, `:393`, `:440`).

What the two proposed uses need:

| Use | Needs | State |
|---|---|---|
| The ETL writes a Java database's earlier periods of an association as audit rows (Q1) | For each earlier row two audit rows (`fromDate` with the period's start as the new value, `thruDate` with its end), `changedDate` the period's end, the key columns in the **new** key's layout, the dates as ISO text. `EntityAuditLog` is `create-only` (`EntityEntities.xml:21`), so the ETL writes rows directly; no user or visit. | Possible as it is. The entity's `fromDate` and `thruDate` must be flagged `true`, not `create`. |
| A report of past assignees from the audit log (mr-boss) | (1) the association's natural key, so the audit row names both ids; (2) removal by `thruDate`, never by delete, since a delete leaves no row; (3) both date fields audit logged; (4) a way to pair the `fromDate` and `thruDate` rows of one reopening; (5) an index on `(changedEntityName, pkSecondaryValue)` for "what was this person on". | (1) holds for the natural-key list of R10 only. (4) is missing: propose one time for all rows of one write (a code change in `audit_log`, no model change). (5) is a new non-unique index, safe at any time. |

A precedent, and a warning: the sprint scope report already works this way, with audit rows written by hand in the
key's layout (`mantle/work/TaskServices.xml:638-643`: `pkPrimaryValue` the sprint, `pkSecondaryValue` the task,
`pkRestCombinedValue` a hand-built string) and read back by those columns (`ProjectReportServices.xml:169-175`).
`WorkEffortAssoc` is one of R10's fifteen exceptions: with `workEffortAssocId` as its key the engine's own rows carry
the id alone and that report reads nothing.

What a key change does to existing audit rows:

- **A date dropped from a three-part key** (`UserGroupMember`): the first two columns keep their meaning; old rows
  keep a `pkRestCombinedValue` new rows lack. Readers by the first two columns are unaffected.
- **A sequenced id in place of a natural key**: the first column changes meaning. Old rows are unreachable by the new
  id, and new rows no longer say which records they join. The ETL has to rewrite the three key columns of every
  audit row of the entity from its map of old key to new id; where an association's audit must stay readable by its
  sides, the side ids need `enable-audit-log="create"` so the creation rows record them.
- **A reordered key**: the columns swap silently. The compatibility check (F2) should refuse a change of key field
  order as it refuses a change of key.
- **A renamed or merged entity**: `changedEntityName` is the full name; the ETL rewrites it, and
  `AuditProjection.changedEntityName`, `AuthzHistory.entityName` and `SecretAccessLog.entityName` with it.

`AuthzHistory` (`entityName`, `pkText` a JSON array of the key values, `oldJson`, `newJson`, written by entity rules)
is a second change history beside the audit log, whole rows where the audit log is per field, deletes included. It
stays: it is what makes an as-of read of authorization possible. Its `pkText` has the same dependence on the key.

## 3. Merges

### References to any record (M3)

| Entity | Fields now | Points at | Proposal |
|---|---|---|---|
| `NotificationMessage` (legacy; both added by the port) | `recordEntityName`, `recordId` (`text-medium` both) | The record a notice is about. | The one spelling already; `recordId` becomes `id`. Not checked: whether a writer stores a composite key there. |
| `EntityAuditLog` (legacy) | `changedEntityName` and the three key columns | Any row. | Stays: any key arity. |
| `AuthzHistory`, `SecretAccessLog` (new) | `entityName`, `pkText` | Any row, the key as JSON. | Stay; outside the single-key registry by nature. |
| `LocalizedEntityField` (legacy), `LocalizedLabelTarget` (new) | `entityName`, `fieldName`, `pkValue` | A field of a row. | Stay. |
| `EdgeReplicaValue`, `EdgeReplicaConflict` (new) | `entityName`, `pkHash`, `pkJson` | A replicated row on another node. | Stay. |
| `DataFeedPending` (new) | `entityName` | A changed entity. | Stays. |
| `OperationResult`, `RecoveryDescriptor` (new) | `targetKey`, `targetKind` | A message, a job, by kind. | With [the receipt](#operation-keys-m6-r8). |

An ETL that renames an entity rewrites all of these; with the registry (`RecordLinkType`) they are its list.

### Policies and settings (M4)

| Entity | Key | Value | Differs from the one form |
|---|---|---|---|
| `InstanceSetting` (new) | `settingKey` (`id-long`) | The registry: title, group, type, allowed values, bounds, default, the conf attribute it shadows, `editable`, `isSecret`, a permission. Seed data (about 70 rows), no writer in code. | It is the description; fine. `allowedValues` is a comma list in `text-long`, read whole. |
| `InstancePreference` (new) | `settingKey` | `preferenceValue` **`text-medium`**, `changeReason`, `changedByUserId`, `changedDate`; the value audit logged. Written only by `store#InstancePreference` (`fw/admin/ConfigurationSettings.js:329`), read by `get#InstancePreference` (`:319`). | `changedByUserId` and `changedDate` repeat the stamp and the audit row (D6). The `InstanceSetting.maxLength` note caps a value at 255 (`entity/ServerEntities.xml:675`). |
| `AgentCodeSetting` | `settingName` | `settingValue` **`text-very-long`**, `lastUpdatedByUserId` (`crates/moqui-code/src/settings.rs:35`) | Holds JSON and ids made once for the cluster (`moqui-code/src/environment.rs:16`), not typed choices. |
| `AgentCodePolicy` | `policyKey` | `policyValue` `text-very-long`, `note` (`settings.rs:36`) | The same shape under a third pair of names. |
| `DevAideSetting` | `settingName` (`id`) | `settingValue` `text-long` (`runtime/components/dev/dev-aide/src/settings.rs:26`) | A comma list of components. |
| `UserPreference`, `UserGroupPreference` (legacy) | `[owner, preferenceKey]` | `preferenceValue` `text-medium` | The legacy form; stays. |

Confirmed with a condition: the three become `InstancePreference` rows only if `preferenceValue` is widened to
`text-very-long` now (a type cannot change later) and `InstanceSetting` gains a value type for free JSON, or their
long values stay out. The gain is real: a registry row for each, validation, the audit of each change, one settings
screen. `AgentCodeSetting` also holds state the server made for itself (the environment id), which is not a
preference: that row belongs with the cluster's state, not in the registry.

### Operation keys (M6, R8)

The three receipts, and the forum's, field by field:

| | `moqui.server.OperationResult` | `moqui.basic.client.ClientRequestRef` | `mantle.ledger.transaction.PostingOperation` | `mantle.forum.ForumOperationReceipt` |
|---|---|---|---|---|
| Key | `operationKey` `id-long`, stored as `kind:key` (`fw/admin/OperationLib.js:35`) | `[userId, serviceName, clientRef]` | `operationKey` `id`, at most 40 (`mantle/ledger/EntityLib.js:229`) | `[siteId, actorPartyId, operationId, action]` |
| Key is unique | in all the instance | for one user and one service | in all the instance | for one actor, site and action |
| The caller's key | `^[A-Za-z0-9_.:-]{1,64}$` (`OperationLib.js:25`) | the same pattern (`fw/edge/ClientSyncServices.xml:45`) | any text to 40 | `id-long` |
| Who may repeat | the same `userId` and `targetKey`, else an error (`OperationLib.js:38-39`) | the user, by the key | the same type, organization, user and request hash, else `OPERATION_KEY_CONFLICT` (`EntityLib.js:233-240`) | the actor, by the key |
| The request | `targetKey`, compared | not kept: the same reference with other parameters answers the first result, by design (`ClientSyncServices.xml:28-30`) | `requestHash` `text-long`, compared | `payloadHash` |
| Scope | `operationKind` | `serviceName` | `operationType`, `organizationPartyId` | `siteId`, `actorPartyId`, `action` |
| The result | `resultText` **`text-long`**: a batch keeps a short form so it fits (`OperationLib.js:32`, `:52`) | `resultJson` `text-very-long`, emptied past 256 KB (`ClientSyncServices.xml:82`) | `resultJson` (added by an extension, `entity/ledger/AccountAndConfigAndTransactionExtensions.xml:174-176`), `resultEntityName`, `resultId` | `resultJson` |
| When written | after the action, only if it applied (`OperationLib.js:43-55`) | claimed by an insert before the work, the result stored at its end, one transaction (`ClientSyncServices.xml:53-55`, `:83-90`) | at the end, in the posting transaction (`EntityLib.js:243-256`); `status` is only ever `complete`, `submittedDate` and `completedDate` the same instant | not read |
| A concurrent repeat | the second insert fails on the key | waits on the insert, then fails; the client tries again and gets the duplicate | both do the work; the second insert fails and its transaction rolls back | not read |
| Purge | none found | a daily job after `client-sync@request-keep-days`, 30 (`ClientSyncServices.xml:125-135`), by an index on `createdDate` | none: every field is audit logged, and it is read later as a record (the picks of a source line, by the index `POSTOP_RESULT` on `resultId`, `operationType`: `...Extensions.xml:191-194`; `Shipment`'s `operationKey`, `entity/shipment/ShipmentEntities.xml:623`) and is a registered record type (`entity/party/CommunicationEntities.xml:507`) | not read |
| Also | | | `previewId`, `previewFingerprint` | |
| Users | Four admin modules through `once`, six calls (`fw/admin/OperationMail.js`, `OperationRecovery.js`, `DataTransferBatch.js`, `Backups.js`) | `fw/edge/ClientSyncServices.xml`; `basic-comms` Chat and Inbox, Maps, `fw/maps/MapOverlays.js:1015`; mr-boss `comms/ComposeServices.xml:1237`, `client/ClientServices.xml`, two Projects screens | 49 service, script and screen files name it; most through `operation`, `complete` and `previous` | the forum |

They are one mechanism in three stages of completeness, and none has all of it: only the client one claims before the
work, only Mantle's compares the request, only the client one expires.

**Proposal: one framework receipt, which Mantle uses.** The mechanism has nothing of the ledger in it, the framework
already built it twice, and People and work need it (their keys are a find and a create with no unique index: the
People and Work reads). Mantle keeps what is its own in an extension.

`moqui.service.OperationReceipt`, `cache="never"`:

| Field | Type | |
|---|---|---|
| `operationKey` | `id-long`, the key | The key as stored. A key that is unique in all the instance is the caller's own (Mantle's stay as they are, so the 59 `operationKey` fields that refer to one still match by name). A key that is one user's own is stored as `u:{userId}:{type}:{ref}`, one of an actor's as its scope and the key, hashed when over 255. |
| `operationType` | `text-medium` | The service or a code-owned name. Compared on a repeat. |
| `userId` | `id` | Compared on a repeat. |
| `scopeKey` | `text-medium` | What else the key belongs to: an organization, a site and actor, a target. Compared on a repeat. |
| `requestHash` | `text-medium` | Optional; when given, a repeat with another request is refused. A hash, so never `text-long`. |
| `resultEntityName`, `resultId` | `text-medium`, `id` | The record made, by the M3 convention. |
| `resultJson` | `text-very-long` | The answer a repeat gets. |
| `createdDate`, `completedDate` | `date-time` | `completedDate` empty while the work runs (a claim before the work). |
| `expireDate` | `date-time`, indexed | Empty: kept (a posting). Set: one purge job removes it after (a client's reference, an admin action). |

One library does claim, complete and previous: `OperationLib.once` and `EntityLib.operation` and `complete` become
calls of it, so their callers do not change. Mantle's `PostingOperation [operationKey]` stays as an extension with
`organizationPartyId` (a typed column, for the row filters of D1), `previewId` and `previewFingerprint`, or goes if
`scopeKey` is enough: Mantle's choice once the framework entity exists. `ForumOperationReceipt` and the People and
work keys become receipts. Not folded in: the `idempotencyKey` of a queue row (`EdgeQueueItem`, unique with its node
and direction, `entity/EdgeEntities.xml:172-174`; `EdgeReceipt`), which is the queue's own.

The other operation keys of the domain:

| Entity | Field | Unique index | How a retry is made safe | Race |
|---|---|---|---|---|
| `DeviceCredential` | `operationKey` `text-medium` | No (`DEVICE_CRED_OPKEY` is plain, `entity/SecurityEntities.xml:586`) | A find, then a create (`fw/admin/Devices.js:245-252`, `:296`) | **Yes**: two requests with one key register two devices. Use the receipt. |
| `RecoveryAction` | `idempotencyKey` `text-medium`, a hash of the decision | No | A find, then a create in a transaction of its own (`crates/moqui-report/src/recovery/execute.rs:150-174`) | **Yes** for an escalation, which takes no scope lease (`:157-158`); other actions are serialized by the lease. A unique index now. |
| `TransferItem` | `operationKey` `text-medium` | No | Not read. | Not checked. |
| `EdgeQueueItem` | `idempotencyKey`, `not-null` | Yes | The insert. | No. |
| `EmailMessage` (the content read's) | `clientRef` with `fromUserId`, a plain index (`entity/BasicEntities.xml:760`) | No | Not read. | Not checked. |

One type for a caller's key: the two framework patterns allow 64 characters, `text-short` is 63, Mantle takes 40,
`Devices.js` 100. Proposed: at most 63, `text-short` on every referring field.

### Queues and deliveries (M7): align only

The proposed set is `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `lastError`, `leaseOwner`,
`leaseExpireDate`.

| Entity | Has | Differs |
|---|---|---|
| `ServiceOutbox` (new) | `availableDate`, `attemptCount`, `lastAttemptDate`, `lastError` (`text-very-long`), `phase` | `availableDate` is `nextAttemptDate`. No lease: the scheduler pass runs it. |
| `EdgeQueueItem` (new) | `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `leaseOwner`, `leaseExpiresDate`, `lastErrorText`, `failedDate`, `waitCount`, `statusEnumId` | `leaseExpiresDate` to `leaseExpireDate`; `lastErrorText` to `lastError`; `statusEnumId` is a lifecycle ([6](#6-fields)). |
| `EdgeMailDelivery` (new) | `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `lastReplyText`, `failedJson`, `sentCount`, `bouncedCount`, `statusEnumId` | No `lastError` (the reply text serves); the status as above. |
| `TransferBatch`, `TransferItem` (new) | `state`, `lastError`; `result`, `errorMessage`, `attemptCount` | A batch a person runs, not a retried queue: only `errorMessage` to `lastError`, and `state` ([6](#6-fields)). |
| `SystemMessage` (legacy) | `failCount`, `lastAttemptDate`, `processedDate`, `statusId`; errors as `SystemMessageError` rows | Legacy names stay. The port added seven fields and Mantle seven more ([7](#7-the-migration-map)). |
| `DataFeedPending`, `ClusterMessage` | no retry fields | Not queues with tries. |

### Named locks and leases (M8)

What each does, from the code that takes and releases it:

| Entity, key | How it is claimed | Expiry | What else the row holds | Kind |
|---|---|---|---|---|
| `EdgeSenderLock [lockName]`: `replicate`, `sipTrunks`, `groupme:{bridge}`, `mesh:{bridge}`, `jmp-client:{bridge}` | The row made when missing, then read for update and written in a transaction of its own (`crates/moqui-core/src/edge/replica_sender.rs:120-169`); for a set of bridges, conditional updates (`crates/moqui-channels/src/lease.rs:45-146`) | `leaseExpireDate`, a date-time by the database's clock (`replica_sender.rs:124`) | `instanceId`; `claimedDate`, which is the fencing token every batch carries (`replica_sender.rs:96-104`). Read by a script for the holder (`fw/call/Voice.js:1161-1166`). | **Lease** |
| `AcmeOrderLock [hostName]` | Read for update, then created or updated (`crates/moqui-host/src/acme/store.rs:342-364`); the row deleted at release (`:367-377`) | `leaseExpireDate`, date-time, **the member's own clock** (`:340`) | `instanceId` | **Lease** |
| `GitLease [leaseName]`: `repository:{id}`, `fetch-due`, `push-mirror:{id}`, `ci-pool:{id}` | One conditional `UPDATE`, or the first `INSERT`, on a reserve connection committed at once (`crates/moqui-git/src/lease.rs:244-281`, `:299-326`); renewed by one thread; `check()` before each write (`:421-445`) | `leaseUntil`, date-time, the database's clock (`:139-175`) | `holderId`, one per take (process, time, count), not per member; `takenDate` | **Lease** |
| `MonitorScopeLock [scopeKey]` | Made when missing, read for update, written, each in a new transaction (`crates/moqui-report/src/lock.rs:13-53`) | `claimedUntil`, **an integer of milliseconds, the member's clock** (`:37-49`) | `claimToken`, a UUID; the action holds it (`RecoveryAction.leaseToken`) | **Lease** |
| `ServiceParameterSemaphore [serviceName, parameterValue]` (legacy) | Conditional insert or update on a reserve connection (`crates/moqui-core/src/service/semaphore.rs:119-146`, `:151-215`); cleared when the call ends (`:90`) | None stored: `lockTime` plus the service's `semaphore-ignore` (`:218-235`; `service/define.rs:303-305`) | `lockThread` | **Lease** (expiry worked out) |
| a share's zip build, in **`AccountAttempt`** | A row `share-zip-claim:{...}` read for update, `expiresAt` five minutes on (`fw/resource/FileServices.xml:3322-3337`) | `expiresAt` | `attemptCount` 1 | **Lease**, kept in the counter table |
| `CallLimitLock [lockKey]`, one row `all` | `find ... forUpdate`, held to the end of the caller's transaction (`fw/call/Voice.js:338-345`) | None | `lastLockedDate`, set once at creation | **Transaction lock** |
| `LlmQuotaLock [lockKey]`: `user:{id}`, `client:{id}` | Created when missing, then read for update in a short transaction (`crates/moqui-llm/src/usage.rs:1161-1172`) | None | Nothing. On the read fence's allowed list and the sim's production list (`crates/moqui-entity/src/entity/fence.rs:79`, `cache.rs:377`). | **Transaction lock** |
| `ServiceJobRunLock [jobName]` (legacy; three fields added) | One conditional statement sets `jobRunId`, `lastRunTime`, `instanceId` and `leaseExpireDate` where the lock is absent, free or held by a named run (`crates/moqui-core/src/service/jobs.rs:2137-2202`); the leases of a process's runs renewed in one update (`service/job_lease.rs:202-253`) | `leaseExpireDate`, date-time, the database's clock; the job's `expireLockTime` an upper bound (`jobs.rs:600-607`) | **`lastRunTime`**, which is what says the job ran and when it is next due (`jobs.rs:517-520`, `:1644`); **`runCount`**, the count `repeatCount` is checked against when success rows are not kept (`jobs.rs:2030-2074`); `jobRunId`, a foreign key | **State with a lease** |
| `ScreenScheduledLock [screenScheduledId]` (legacy; two fields added) | Read for update with the schedule; refused when not due by `lastRunTime` or still running (`crates/moqui-report/src/schedule.rs:1296-1331`) | `reportRunningUntil`, **an integer of milliseconds**, ten minutes (`:1329`) | **`lastRunTime`** (the cron check, `:1312-1318`; Java's only field, still read by `fw/impl/ScreenServices.xml:31-33`, `:78-86`); `reportRunId` the token | **State with a lease** |
| `AlertRuleLock [definitionId]` | Read for update in a new transaction; refused inside the rule's interval (`crates/moqui-report/src/alert.rs:1221-1257`) | `claimedUntil`, an integer of milliseconds, five minutes (`:1212`, `:1253`) | **`lastEvaluated`**; `claimToken`. The evaluation's results are saved under the same row lock, only by the claim's holder (`:1271-1307`). | **State with a lease** |

`AgentRun` (`leaseOwner`, `leaseExpireDate`, `leaseGeneration`: `crates/moqui-llm/src/run/lease.rs:74-108`),
`EdgeQueueItem` and `InstanceRotation.claimedUntil` hold a lease on a row of work itself; they are not named locks
and stay, with the names aligned.

So five entities and one stray are the same mechanism, written five times with three clocks and two types for the
expiry; two are a different, simpler one; three are not locks alone.

**`moqui.server.NamedLock`**, `cache="never"`:

| Field | Type | |
|---|---|---|
| `lockScope` | `id`, key | Code-owned: `EdgeSender`, `AcmeOrder`, `GitLease`, `MonitorScope`, `ServiceSemaphore`, `ShareZip`, `CallLimit`, `LlmQuota`. A lock of one kind is never taken as another, and a screen lists by kind. |
| `lockKey` | `text-medium`, key | What is locked. A semaphore's is its name and the parameter's value, hashed past 255 (two `text-medium` parts today). |
| `leaseOwner` | `text-medium` | The member's `instanceId` (so "its holder is no longer a live member" can free it, as the job lock does); empty when free. |
| `leaseToken` | `text-medium` | Made at each new claim, kept through renewals: what a writer checks before it writes, and what a take within one process tells itself apart by (`GitLease.holderId`). |
| `claimedDate` | `date-time` | When this holding began: the edge sender's batch token. |
| `leaseExpireDate` | `date-time`, indexed | By the database's clock (`cluster::db_now`), always. Empty for a row only ever locked for a transaction. |

One module (proposed `moqui_core::cluster::lock`) with `claim`, `renew`, `check`, `release`, `holder`, by the
conditional update committed at once that `GitLease` and the job lock use (it holds on every database and inside any
caller's transaction), and `lock_in_transaction` for the two that only need the row lock.

| Caller | Changes to |
|---|---|
| `moqui-core/src/edge/replica_sender.rs`, `edge/sip.rs:644-653`, `moqui-channels/src/lease.rs`, `moqui-host/src/sip/trunk_lock.rs`, `edge_link/replicate.rs`; `fw/call/Voice.js:1163`, `fw/edge/EdgeServices.xml:107` | `claim("EdgeSender", name, member, ttl)`; `claim_all` keeps its batch form over the same table; the batch token is `claimedDate`. |
| `moqui-host/src/acme/store.rs:340-403` | `claim("AcmeOrder", host, ...)`, and the database's clock in place of the member's. |
| `moqui-git/src/lease.rs` (690 lines: re-entry by thread, the renewal thread, fencing) | The row statements only (`:244-326`, `:465-480`); `holderId` is `leaseToken`, `leaseUntil` is `leaseExpireDate`. The largest and the model for the shared module. |
| `moqui-report/src/lock.rs`, `recovery/execute.rs:160` | `claim("MonitorScope", scope, ...)`; the integer becomes a date-time. |
| `moqui-core/src/service/semaphore.rs` | `claim("ServiceSemaphore", name and value, owner, semaphore-ignore)`: the expiry is stored where it is worked out today. |
| `fw/resource/FileServices.xml:3322-3345` | A lock, out of `AccountAttempt`; it needs a script member for a named lock (`ec.service` or `ec.factory`, to be added to the JS reference). |
| `fw/call/Voice.js:338-345`; `moqui-llm/src/usage.rs:1161-1172` | `lock_in_transaction`. `NamedLock` then takes `LlmQuotaLock`'s place on the fence and sim lists, which lets a fenced tool write any lock row: a point for the security review, and a reason to leave these two as they are if it objects. |
| Name lists in Rust | `fence.rs:79`, `cache.rs:377`, `sensitive.rs` (`AcmeOrderLock`), `mesh_admin.rs:1692` (`GitLease`). |

**The three that do not merge whole.** Each row is a schedule's memory (`lastRunTime`, `runCount`, `lastEvaluated`)
that must outlive every lease, checked and written in the statement or the row lock that takes the lease: "is it due"
and "take it" are one step. Moved to `NamedLock`, each claim is two rows and the job pass, which reads the lock rows
of every job in one query (`jobs.rs:23-25`), reads two tables. Proposed: they stay, with the lease fields under the
one set of names and types (`leaseOwner` for `instanceId`, `leaseToken` for `reportRunId` and `claimToken`,
`leaseExpireDate` a date-time by the database's clock for the two integers), all on fields the port added, so no
migration cost. If the user wants ten of ten, the price is that split; the gain, one screen of held locks, can be
had by a view over the four tables.

### Counters (M8)

| Entity, key | Window | What it counts | Besides a count | Fits |
|---|---|---|---|---|
| `AccountAttempt [bucketId]` | Fixed: `bucketId` is a hash of the caller's key and the window's number (`fw/public/Account.js:26-42`); `expiresAt` two windows on, indexed | Anything a caller names: `record#Attempt` is called from about 20 places, 15 of them in Mantle (`mantle/order/ShopCheckout.js:1096`, `party/ExternalAccess.js:338`, `marketing/MarketingPortal.js:120`, ...), mail and files. Read directly by `mr-mantle/script/PassApi.js:113`. Purged with three other tables (`fw/public/AccountServices.xml:175`). | Nothing | **It is the bucket counter** |
| `SmsSendCount [counterKey, dayDate]` | A UTC day, `text-short` | Texts of a user, of all, of the system, of a number's promotions; reserved and given back by plus and minus one (`fw/call/SmsSpam.js:195`; `Sms.js`, `SmsRoom.js:156`) | `lastSentDate` | Yes |
| `ChatBridgeMediaDay [chatBridgeId, dayDate]` | A UTC day, `text-short` | Bytes (`crates/moqui-core/src/service/chat_bridge_web.rs:686-757`) | `lastDate` | Yes |
| `MapProviderDayCount [providerId, countDate]` | A UTC day, a `date` | Requests, refused at the limit under the row's lock (`fw/maps/MapGeocoders.js:464-473`) | A relationship to `MapProvider` | Yes; the foreign key goes |
| `VoiceAuthFailure [sourceAddress]` | Rolling: one row per source, the count reset in place when the window passed (`fw/call/Voice.js:1069-1090`) | Failed SIP digests | **`blockedUntilDate`**, `lastUsername`, `alertedDate`; listed for admins (`:1687-1694`), cleared by one (`:1697-1703`), handed to the SIP engines (`:964-966`), searched by a prefix and capped by rows per hour (`:1004-1007`, `:1070-1071`) | **No**: a block list |
| `VoicemailPinFailure [failureKey]` | Rolling, as above (`fw/call/Voicemail.js:583-597`) | Wrong PINs | `blockedUntilDate`; purged by `lastFailureDate` (`:865-866`) | **No**: the same block list without two fields |

**`moqui.server.BucketCounter`** in place of the four that fit (`AccountAttempt` renamed and moved out of
`moqui.security.public`, where a general mechanism does not belong):

| Field | Type | |
|---|---|---|
| `bucketId` | `id-long`, key | `scope:key:window`, hashed where the key holds an address or another personal value, as now. |
| `counterScope` | `id`, indexed | Code-owned (`PublicAccount`, `SmsSend`, `BridgeMedia`, `MapProvider`), for a list and a purge by kind. |
| `counterKey` | `text-medium` | The plain key where it is not personal (a user id, a bridge, a provider); empty when hashed. |
| `windowStartDate` | `date-time` | |
| `countValue` | `number-integer` | Attempts, messages, bytes. |
| `lastCountDate` | `date-time` | |
| `expireDate` | `date-time`, indexed | When the row may go. |

The callers of `record#Attempt` do not change. The three day counters change to one service or Rust function each
(`Sms.js`, `SmsSpam.js`, `SmsRoom.js`; `chat_bridge_web.rs`; `MapGeocoders.js`). The two voice entities stay; whether
they become one `[blockScope, sourceKey]` entity is the comms read's.

### One-use codes and tokens (M8): names

| Entity | Hash | Expiry | Used | Notes |
|---|---|---|---|---|
| `UserAppCode` | `codeHash`, the key | `expireDate` | `usedDate` | The form to copy. |
| `EdgePairingCode` | `codeHash`, unique | `expireDate` | `usedDate` | |
| `ClientPairingCode` | `codeHash`, **no unique index** | `expireDate` | `usedDate` | `attempts` for `attemptCount`. Package `moqui.security`, defined in agent-code, named in no code but a guard list (`mesh_admin.rs`): out with Q6. |
| `RegistrationChallenge` | `tokenHash`, unique | `expiresAt` | `consumedAt` | `expireDate`, `usedDate`. |
| `SsoHandoff` | `codeHash` and `verifierHash`, **no index** | `expiresAt`, `codeExpiresAt` | `consumedAt` | `expireDate`, `codeExpireDate`, `usedDate`. `state` is OAuth's parameter, not a lifecycle: `oauthState`. Found by `handoffId`. |
| `DelegatedSession` | `tokenHash`, unique | `expiresAt` | `revokedAt` | `issuedAt` to `createdDate`, `expireDate`, `revokedDate`. |
| `SignatureReplay` | `replayHash`, the key | `expireStamp`, integer milliseconds | `worked` | `expireDate` unless the integer is deliberate; not checked (`crates/moqui-core/src/service/replay_store.rs`). |
| `AppInstance` | `pairingTokenHash` | `pairingTokenExpires` | | `pairingTokenExpireDate`. |

One name for the hash: **`tokenHash`** for a token the server made and a client presents, **`codeHash`** for a code a
person types; both are in use and say something, so two names, with `*Digest` gone. All are made by
`ec.user.singleUseCodeHash` or its Rust twin (`fw/public/Account.js:8`; `crates/moqui-core/src/service/sso_app.rs:451`).

A stored hash over a mutable value: `DelegatedSession.accountStamp` is a hash of the account's `currentPassword` and
`passwordSalt` (`fw/public/Account.js:385-389`), compared at each use so a credential change ends the session
(`:413-421`). Deliberate and sound; the name is wrong (`credentialHash`). `OperationReceipt.requestHash`,
`AuthFlow.testedConfigHash` and `ConnectionCheck`'s endpoint fingerprint are the same idea: a hash that is meant to
stop matching. No hash was found that is a lookup key over a value that can change.

### The status check (M9, R15)

What it does (`crates/moqui-core/src/service/call.rs:2105-2183`): an entity-auto `update` that passes `statusId` for
an entity with that field reads the stored row, and when the status changes finds `StatusFlowTransition` rows by
`statusId` and `toStatusId` alone (`:2139-2143`), counts those with no `userPermissionId` or one the user holds, and
refuses when there is none. Moqui Java does exactly this (`EntityAutoServiceRunner.groovy:460-461`, a cached find by
the two statuses). A row written by `value.update()` in a script or in Rust is never checked.

The seed data has 12 flows and 997 transitions, 894 of them in `Default`; 49 pairs of statuses are in more than one
flow, and 19 statuses of 530 are in more than one. So today a move allowed in any flow is allowed for every row.

Where a flow could come from:

| Source | State |
|---|---|
| A `statusFlowId` field on the row | `WorkEffort` only (legacy). Its services resolve the flow as the task's own, else its project's, else `Default` (`mantle/work/TaskServices.xml:980-1000`; `GitServices.xml:658`): an inheritance the engine cannot know. |
| The row's type enumeration, `Enumeration.statusFlowId` | The field is in the legacy model (`entity/BasicEntities.xml:55`) and nothing in MR reads it. This is the hook for a case workflow that is an enumeration value. |
| Chosen in a service | `Invoice`: `InvoicePayable`, `InvoiceReceivable` or none, for the screen's buttons only (`mantle/account/InvoiceServices.xml:84-89`); the entity has no field, and the engine takes any flow. |

**Proposal.** The check takes the flow from the row when the entity says where it is, and stays as it is otherwise:
an attribute on the entity definition naming either a field that holds the flow (`statusFlowId`) or a field whose
`Enumeration` row holds it (`Enumeration.statusFlowId`). With a flow, only that flow's transitions count; with the
field empty, or no attribute, any flow, as now. Nothing changes for the 894 `Default` transitions or for any entity
that does not opt in. `Request` opts in by its workflow enumeration; `CaseTransition`'s flags go in an extension keyed
as `StatusFlowTransition` is.

Who relies on the present behavior: any service that moves a `WorkEffort` with its own flow by a transition that is
only in `Default` or in its project's flow (not checked; `mantle/work/MaintenanceWork.js:703`, `:861` set
`WorkEffortMaintenance` on creation); the invoice services, if `Invoice` opted in; and the 49 shared pairs. So
`WorkEffort` opts in last, after its tests run under the stricter check. The cost in the framework is one find and
one attribute; the new attribute is safe to add at any time, so R15 does not block the release, but a case workflow
built as a `StatusFlow` before it would be checked against every flow.

## 4. Parallel legacy and new models

| Area | Legacy side | New side | Proposed state |
|---|---|---|---|
| Change history | `EntityAuditLog`: written by the engine for every flagged field | `AuthzHistory`: written by entity rules for the authorization rows; `SecretAccessLog`, `VaultEvent` | Both the record; different grain ([2](#the-audit-log-and-a-key-change)). |
| Instance images | Java's `InstanceImageType` and its four children, `DatabaseType`, `AppInstanceLink` (seven entities, gone) | `InstanceKind` and its five children, `InstanceEnvironment`, `InstanceCluster`, `InstanceAction` | Converted by the ETL or left behind: a Java instance list is a Docker launcher's rows, and credentials moved to vaults ([7](#7-the-migration-map)). |
| Request statistics | Java's `ArtifactHit`, `ArtifactHitBin` (gone) | The monitoring store, outside the entity model | Left behind; the migration guide says so. |
| Semaphore | `ServiceParameterSemaphore` | `NamedLock` | Commented out with the merge; rows are running state, nothing to convert. |
| Job and schedule locks | `ServiceJobRunLock`, `ScreenScheduledLock` | The same entities with a lease | The record. The ETL copies `lastRunTime` so a migrated job is not run at once; a held lock is not copied. |
| Notices | `NotificationMessage`, `NotificationTopic` and their user rows | The same, with fields added; `WebPushSubscription`, `TopicRegistration` beside them | The record. |
| Messages between systems | `SystemMessage`, `SystemMessageRemote`, `SystemMessageType` | The same; `ServiceOutbox` and the edge queue are other mechanisms, and `TransferBatch` is a person's import or export | The record. `EntitySync` is in use (`crates/moqui-core/src/service/system_sync/`). |

## 5. Unused entities

Searched: every Rust source, service, script, screen, data file and test under `crates/` and `runtime/components/`,
by the entity's short name as a word.

| Entity | Result |
|---|---|
| `UomGroupMember` (legacy) | **Confirmed unused**, with a catch: the view entity `UomAndGroup` names it (`entity/BasicEntities.xml:604-610`; the view is itself named nowhere) and its `seed-data` block holds the `EnumerationType` `UomGroup` (`:600-602`). Comment out the view with it and decide whether the type row stays. |
| `EntitySyncRemove` (legacy) | **Confirmed unused**: only its definition (`entity/EntityEntities.xml:369`). |
| `CurrencyDimension`, `DateDayDimension` (`moqui.olap`, legacy) | **Unused**, not on the first pass's list: only their definitions (`entity/OlapEntities.xml:16`, `:33`). The whole package can be commented out. |
| `UomDimTypeGroupMember` (legacy) | Seed data only (16 rows, `data/UnitData.xml`); no reader. A candidate. |
| `TestIntPk`, `TestNoSqlEntity` (`moqui.test`) | Used by tests and a Tools speed screen. Stay; `moqui.test` should be outside what the compatibility check binds. |
| `ClientPairingCode` | Named only by a guard list; with agent-code's unbuilt entities (Q6). |
| `MonitorBaseline`, `RecoveryVerification`, `RecoveryControl`, `EdgeReplicaConflict`, `StatusFlowItem`, `SystemMessageEnumMap`, `DataDocumentRelAlias`, `EntitySyncArtifact`, the `AppInstance*` and `InstanceKind*` children | Each is read or written by at least one Rust module, service or screen (`crates/moqui-report/src/regression/mod.rs`, `recovery/mod.rs`; `crates/moqui-instance/src/common.rs`; `fw/ui/StatusServices.xml`; `tools/screen/System/Integrations/ConnectionDetail.xml`; `crates/moqui-entity/src/entity/document.rs`). In use. |
| `ArtifactTarpit`, `ArtifactTarpitLock` | In use: locks are made and read by `crates/moqui-core/src/user/authz.rs:951`, `:989`. |
| `ServiceParameterSemaphore` | In use (`service/semaphore.rs`; seven service files declare a semaphore). |
| `moqui.entity.sync.*` | `EntitySync`, `EntitySyncArtifact`, `EntitySyncHistory` in use; `EntitySyncRemove` not. |

**Does the framework name what Q5 comments out?** The definition loader reads `entity`, `extend-entity` and
`view-entity` elements only (`crates/moqui-db/src/model/mod.rs:400`), so a commented entity is simply absent. What
then fails is whatever names it: a view entity's member (the case above), a `relationship` from another entity, a
seed row, and the name lists in Rust (`fence.rs`, `cache.rs`, `sensitive.rs`, `mesh_admin.rs`). None of those lists
names one of this domain's unused entities. The lint (F1) should check all four kinds of reference before an entity
is commented out.

## 6. Fields

**The organization (D1).** Nothing here: the framework has no organization. `OperationReceipt.scopeKey` and the
Mantle extension carry it for a receipt.

**Lists of ids in text (D2).**

| Field | Read by | Proposal |
|---|---|---|
| `CapabilityBundleArtifact.entityFilterSetIds`, `text-medium`: filter set ids, comma separated (`entity/SecurityEntities.xml:708`) | Split in `fw/admin/AccessCapabilities.js:126`, `:320`, `:357`, `:395`, `:401` and `Access.js:178`, `:836` | A join `CapabilityBundleArtifactFilter [userGroupId, artifactGroupId, entityFilterSetId]`: record ids, cut at 255 characters, six ids of forty. Seed data (46 rows) changes with it. |
| `AppInstance.clusterMembers`, `unsealAddresses`, `componentCommits`, `approverSet` (`text-long`) | `crates/moqui-instance` | Observed values and address lists read whole; stay, in the extensions of [2](#extensions-k5). `approverSet` holds user ids: not checked whether it is a list of record ids. |
| `InstanceSetting.allowedValues`, `AuditProjection.viewPermission` | Read whole | Stay: values and permission names, not record ids. |

**JSON (D3).** 17 `*Json` fields of the domain are `text-long` (4,095 characters): `EdgeClient.setupJson`,
`EdgeReplicaValue.pkJson` and `EdgeReplicaConflict.pkJson`, the monitor's `supportingJson`, `contradictingJson`,
`detailJson`, `requestJson`, `undoJson`, `headerPropertiesJson`, `rationaleJson`, `ladderJson`, `contactJson`,
`checksJson`, `TransferTarget`'s three and `SystemMessageRemote.storeMappingJson` (Mantle's). All become
`text-very-long`. JSON without the suffix: `HttpSession.attributes`, `EdgeMemberLinks` (already `linksJson`),
`ServiceJob.queuedCall`, `OperationResult.resultText`, `AuthzHistory.oldJson` (fine). None was found holding record
ids that a merge would need, except `TransferTarget`'s mappings, which name entities and fields.

**Derived values on an edited row (D4).**

| Entity | Fields | Written by | Proposal |
|---|---|---|---|
| `UserLoginKey` (legacy) | `lastUsedDate`, `lastAuthDate`, `strongAuthDate`, `reauthPasswordDate`, added by the port | Each authenticated request or re-authentication | A companion `UserLoginKeyUse [loginKey]`: the key row is a credential, and every use rewrites it. |
| `UserAppPassword`, `DeviceCredential`, `IngestKey`, `Vault` | `lastUsedDate`; `lastSeenDate`, `lastSeenAddress`, `lastSeenAgent`; `lastSeen`; `lastOpenedDate` | Each use | The same: a `*Use` companion keyed by the owner. |
| `WebPushSubscription` | nine counters and dates (`sentCount`, `ackedCount`, `failedCount`, `failureCount`, `lastPushDate`, ...) | Each push | A companion; the subscription row is the browser's registration. |
| `ScrapeTarget`, `SyntheticCheck`, `AcmeName`, `ConnectionCheck`, `EdgeClient` | `lastScrapeDate`, `lastStatus`, `lastSamples`, `lastError`; `lastCheckDate`, ...; `lastConnectDate`, `lastAddress`, `lastMemberId` | A loop | `ConnectionCheck` is already the companion of a connection. The monitor's two and `EdgeClient` mix configuration with the last result: companions. |
| `AppInstance` | the observed group | The monitor | `AppInstanceObserved` ([2](#extensions-k5)). |
| `ServiceJobRunLock`, `EntitySync`, `DataFeed` | `lastRunTime`, `runCount`; `lastStartDate`, `lastSuccessfulSyncTime`; `lastFeedStamp` | The runner | `ServiceJobRunLock` is the companion of `ServiceJob`. The other two are legacy fields on a configuration row; leave. |
| `SecretKeyring.writeCount`, `SecretAccessLog.accessCount`, `UserAuthcFactor.lastTotpStep` | | | Part of what the row is (a rotation's progress, a rolled-up log line, replay protection). Keep. |

**Lifecycle or classification.**

| Field | Is | Proposal |
|---|---|---|
| `EdgeQueueItem.statusEnumId`, `EdgeMailDelivery.statusEnumId`, `InstanceAction.statusEnumId` | A lifecycle on an enumeration | `statusId` to a `StatusItem` (Q9). |
| `UserStatus.statusEnumId` | A presence a user picks | Classification: stays an enumeration; the name is honest. |
| `SecretKeyring.state` (`id`), `TransferBatch.state` (`text-short`), `DeployedComponent.status`, `DeployedComponentHistory.status`, `RecoveryAction.statusId` (**`text-short`**), `MonitorIncident.causeStatus`, `RecoveryAction.verificationStatus` | Lifecycles in text | `statusId` with status items where a person sees or filters it (`TransferBatch`, `RecoveryAction`, `MonitorIncident`); a code-owned `*Code` where only code reads it (`SecretKeyring`). `RecoveryAction.statusId` already has the name without the type. Not read: who shows each. |
| `ScrapeTarget.lastStatus`, `SyntheticCheck.lastStatus`, `AppInstance.observedState`, `sealState`, `linkState`, `observedHealth` | The last observation | Code-owned codes; stay text, in the companions above. |
| `kind` (`EdgeQueueItem`, `EdgeReceipt`, `MonitorIncidentCause`, `MonitorIncidentEvidence`), `tunnelKind`, `baselineKind`, `accessKind`, `changeKind`, `senderKind`, `operationKind`, `targetKind`, `claimKind` (an `id`), `source` (four), `action` (three), `mode`, `direction` (two), `result` (two), `valueMode`, `retryMode`, `reconcileMode`, `cancelMode`, `targetMode`, `phase` | Closed sets the code owns | `*Code` for the bare words (`kindCode`, `sourceCode`, `actionCode`, `resultCode`), the suffixed ones as they are; none is shown for a person to extend. `AuditProjection.category` lists eight values a screen groups by: an enumeration. |
| `SsoHandoff.state` | OAuth's `state` parameter | `oauthState`. |

**Names and types that need judgment.**

- `moqui.security.public` (five entities) uses `*At` throughout and has no `use`, no `cache` and no description on
  any entity (`entity/PublicAccountEntities.xml:4-64`). The renames are Q9's and in the mechanical list; the missing
  attributes matter more: `AccountAttempt` and the tokens are read on public requests and should say `cache="never"`.
- **Integer milliseconds in the vault.** `VaultLease.expiresAt` is "Epoch millis, as signed"
  (`entity/VaultEntities.xml:354`), and the signature covers its bytes (`crates/moqui-vault/src/lease.rs:87`):
  deliberate, and right, since a date-time's stored precision differs by database. `VaultKeyCheck.checkedAt` and
  `VaultRecoverySession.expiresAt` sit beside a `signature` field (`:233-236`, `:296-299`); not checked that the
  time is among the signed bytes. `VaultDeviceMemory.thruStamp`, `AppInstance.unsealKeyExpires` and
  `SignatureReplay.expireStamp`: not checked. Proposed rule: a time that is an input of a signature or a hash is an
  integer named `*Millis` (`expireMillis`, `checkedMillis`, `thruMillis`); every other time is a date-time named
  `*Date`. The lint can then tell the two apart by name.
- `InstancePreference.preferenceValue` `text-medium` ([M4](#policies-and-settings-m4)); `OperationResult.resultText`
  `text-long` for JSON; `PostingOperation.requestHash` `text-long` for a hash; `RecoveryAction.resultingState`
  `text-long`.
- `ServiceJob.expireLockTime`, `minRetryTime` are integers of minutes (legacy names; stay).

## 7. The migration map

Rows for the legacy entities this read changes, and for those the port already changed.

| Java entity and key | MR entity and key | How a row maps |
|---|---|---|
| `UserGroupMember [userGroupId, userId, fromDate]` | `[userGroupId, userId]` (proposed) | The row in effect, else the latest, is kept with its dates. Each earlier row becomes an `AuthzHistory` entry (`changeKind` update, the old row as `oldJson`, `changeDate` its `thruDate`) and the two audit rows of [2](#the-audit-log-and-a-key-change). Existing `EntityAuditLog` rows keep their first two key columns. |
| `UserGroupPermission [userGroupId, userPermissionId, fromDate]` | `[userGroupId, userPermissionId]` (proposed) | The same. |
| `UserLoginHistory [userId, fromDate]`, with `passwordUsed` | `[userLoginHistoryId]` | An id made by the ETL in `fromDate` order; `passwordUsed` dropped (the conf attribute that filled it is kept so a Java conf still loads, and does nothing: `runtime/components/base/framework/xsd/mr-moqui-conf.xsd:1246`). |
| `UserPasswordHistory [userId, fromDate]` | `[userPasswordHistoryId]` | An id made by the ETL. |
| `SystemMessageError [systemMessageId, errorDate]` | `[systemMessageErrorId]` | An id made by the ETL. |
| `EntitySyncHistory [entitySyncId, startDate]` | `[entitySyncHistoryId]` | An id made by the ETL. |
| `UserAccount` | the same key; `canonicalUsername`, `externalAuthFlowId`, `displayAccount` added, and `partyId` by Mantle | Copied. `canonicalUsername` is derived from `username` (not read: the rule, and what two Java names that fold to one do). |
| `UserLoginKey [loginKey]` | the same; six fields added | Copied; the added fields empty. If the use dates move to a companion, nothing to map. |
| `UserAuthcFactor` | `lastTotpStep` added | Copied. |
| `AuthFlow`, `OauthFlow`, `OidcFlow` | fields added (the test mark, endpoints, Apple ids) | Copied; an untested flow has no mark (not read: whether an unmarked flow still signs in). |
| `NotificationMessage` | `reasonEnumId`, `recordEntityName`, `recordId`, `actorUserId`, `appName` added | Copied; a Java notice names no record. |
| `NotificationTopic`, `NotificationTopicUser`, `NotificationMessageUser` | switches added | Copied; the defaults apply. |
| `ServiceJob`, `ServiceJobRun`, `ServiceJobUser` | fields added | Copied. |
| `ServiceJobRunLock [jobName]` | the same; `instanceId`, `leaseExpireDate`, `runCount` added | `lastRunTime` copied; `jobRunId` left empty (no run is in flight in the new system). |
| `ScreenScheduledLock [screenScheduledId]` (the content read's) | the same | `lastRunTime` copied. |
| `ServiceParameterSemaphore` | none (`NamedLock`) | Not migrated: running state. |
| `SystemMessage` | seven fields added by the framework (`outcomeSettlement` and its three, `productStoreId`, `contentHash`, `duplicateOfMessageId`), and Mantle's `invoiceId`, `orderId` and others as in Java's mantle | Copied. |
| `SystemMessageRemote` | `sshHostKeyFingerprint`, `receiveUserId`, `disabled`, `allowPrivateNetwork`, and Mantle's store binding | Copied. **`allowPrivateNetwork` is empty for a Java remote**: one that points at a private address is then refused until an admin sets it; the guide must say so (the same field on `EntitySync`, `AuthFlow`, `NetworkPrinter`). |
| `AppInstance [appInstanceId]`, ten fields | 48 fields; `databaseHostId`, `initCommand`, `jsonConfig`, `networkMode` removed | The six shared fields copied; `instanceKindId` derived from the row's `InstanceImage`; the removed four left behind. A Java instance row is not a managed instance until it is paired: the guide should say the list is carried for reference. |
| `InstanceImage`, with `imageTypeId`, `hostTypeId`, `username`, `password`, `emailAddress`, `authTokenCmd` | `instanceKindId`, `registryLogin`, `vaultId`, source fields | `imageTypeId` to an `InstanceKind` of the same id; **the registry credentials are not copied into a field: they go to a vault item**, or are left for the admin to enter. |
| `DatabaseHost`, with `databaseTypeId`, `adminUser`, `adminPassword` | `instanceKindId`, `vaultId` | As above: the type to a kind, the admin credentials to a vault item. |
| `InstanceHost`, with `username`, `password` | `tlsCaCert`, `tlsClientCert`, `vaultId`, `environmentId` | As above. |
| `AppInstanceHostConfig`, with `type` | `type` removed | Copied without it. |
| `InstanceImageType` and four children, `DatabaseType`, `AppInstanceLink` | `InstanceKind` and children; no link entity | Types to kinds by id, the children one to one by name; links left behind. |
| `ArtifactHit`, `ArtifactHitBin` | none | Left behind. |
| `Enumeration`, `StatusItem`, `UomConversion`, `NetworkPrinter`, `PrintJob`, `DataDocumentField`, `EntitySync` | a field or two added each; `DataDocumentField.fieldPath` widened | Copied. |
| `UomGroupMember`, `EntitySyncRemove`, `moqui.olap.*` | commented out (Q5) | Left behind. |

## 8. Size of the work

| Change | Entities | Files that name them (tests apart) |
|---|---|---|
| `NamedLock` and its module | 5 merged (`EdgeSenderLock`, `AcmeOrderLock`, `GitLease`, `MonitorScopeLock`, `ServiceParameterSemaphore`), 2 optional (`CallLimitLock`, `LlmQuotaLock`), 3 aligned | 9 Rust modules, 3 scripts, 4 name lists; about 8 Rust test files |
| `BucketCounter` | 4 | `Account.js`, `AccountServices.xml`, `PassApi.js`, `FileServices.xml`; `Sms.js`, `SmsSpam.js`, `SmsRoom.js`, `SmsServices.xml`; `chat_bridge_web.rs`; `MapGeocoders.js`, `MapServices.xml` |
| `OperationReceipt` | 2 framework, 1 Mantle to an extension, the forum's, and the People, work, `DeviceCredential` and `RecoveryAction` keys | Framework: `OperationLib.js` (its six callers unchanged), `ClientSyncServices.xml`, `MapOverlays.js`, `Backups.js` (which also locks an `OperationResult` row as its ledger, `:491-498`), mr-boss `ComposeServices.xml`. Mantle: `EntityLib.js` for most of the 49 files; the direct readers not counted. |
| `UserGroupMember`, `UserGroupPermission` to the natural key | 2 | Writers: `Access.js`, `sso.rs`, `Assignment.js`, `Invitations.js`, `Lifecycle.js`, three screens, `AccessHistory.js` and its rules. Readers unchanged (about 60 service and screen files, about 30 Rust modules read by one side). `membership_open`'s empty date. 1,312 seed rows unchanged. Tests: 1,028 and 533 mentions, not sized. |
| Five events to a sequenced id | 5 | `login.rs` (and the collision workaround removed), `UserServices.xml`, 4 writers and 7 readers of `SystemMessageError`, `entity_sync.rs`, `deploy/git.rs`, `deploy/load.rs` |
| Key names | about 45 new entities | Not counted per entity; `DeviceCredential` (22 code mentions), `WebPushSubscription` (18), `VaultLease` (35), `TransferTarget` (42), `RecoveryPolicy` (58) lead. |
| `AppInstance` extensions | 1 to 4 | `crates/moqui-instance` (7 modules name the observed fields), `tools/screen/System/Instances` |
| Use companions (D4) | 6 | Not counted |
| Status check | 0 entities, 1 definition attribute | `call.rs`, the XSD, the loader |

## 9. Corrections to the first pass

- **Locks.** "12 `*Lock`" are three mechanisms, not one; the expiry is on three clocks (the database's, the member's,
  and for a semaphore none stored). A thirteenth lease lives in `AccountAttempt`, and `Backups.js` locks an
  `OperationResult` row as a mutex.
- **Counters.** `AccountAttempt` is not one counter among seven: it is the general one, used through `record#Attempt`
  by about 20 callers in the framework and Mantle. `VoiceAuthFailure` and `VoicemailPinFailure` are block lists.
- **D6.** "73 fields set themselves with a `default`": the model has 158 fields with a `default`, of which **five**
  are a created stamp (`DatabaseJob`, `ContactListToken`, `ContactBook`, `Container`, `Calendar`). The other 300 or
  so created fields are set by service code.
- **D5, R9.** `NUMERIC(32,12)` is more than the Rust decimal holds ([10](#10-framework-support)).
- **F2.** `SchemaDiff` does not compare primary keys at all.
- **K1.** `UserGroupMember` and `UserGroupPermission` were listed as plain dated associations; by the test they are
  the framework's own exceptions. `UserLoginHistory` already collides and is patched in code.
- **M6.** `PostingOperation` is named in 49 files and is read back as a record, not only as a receipt.
  `OperationResult.operationKey` is the caller's key with a kind in front, so the three "`operationKey`" keys of the
  appendix are not one value space.
- **M1 to M3.** The audit log was treated as able to hold an association's history. It can for a natural key whose
  rows are ended and never deleted; it records no delete, and under a sequenced id it names neither side.
- **Missed.** `AuthzHistory`, a second change history. The `moqui.olap` entities as unused. `moqui.security.public`'s
  entities carry no `use`, `cache` or description. `ClientPairingCode` sits in `moqui.security` but is agent-code's.
- **M4.** The three name-and-value tables do not fit `InstancePreference` as it is: its value is 255 characters.

## 10. Framework support

What each item of the plan's section 7 takes, and the class the plan lacks.

**F1, a model lint.** The lints are modules of `crates/moqui-devkit/src`: `screen_lint.rs` (`lint_screens`, `:665`),
`shortcut_lint.rs`, `lint_hazards.rs`, with `check.rs` for a file's problems; the command line dispatches them in
`crates/moqui-host/src/lib.rs:1272-1310` (`moqui lint --screens`, `--groovy`, a path, or nothing). A model lint is a
new module there over the parsed model (`crates/moqui-db/src/model/mod.rs`, which has applied the extensions) and one
more arm, `lint --entities`. "An entity nothing names" needs the reference index the devkit already builds
(`refs.rs`, `index/`). It needs a baseline file of today's violations so that it fails only on a new one. Rules this
read adds: a time named `*Millis` is an integer and any other time a date-time; a `*Hash` is at most `text-medium`;
a field named `operationKey` is `text-short`; the lease and retry names of M7 and M8; an entity to be commented out
has no view member, relationship, seed row or Rust name list pointing at it.

**F2, a compatibility check.** `SchemaDiff` (`crates/moqui-entity/src/entity/meta_compare.rs:42-77`) compares the
model with a database's catalog: missing and extra columns, column types, indexes, foreign keys. It has no field for
a primary key. Comparing two models is a different and smaller function, over two parsed `Model` values, with no
database. It needs the prior release's model: the definitions read from the release tag's tree
(`crates/moqui-lib/src/git_read.rs` reads a tree without a checkout) or a snapshot written at the release (the
devkit's autodoc already writes each entity's model, `crates/moqui-devkit/src/autodoc/model/entity.rs:175`). Beyond
section 2's right column it must check: the order of key fields (the audit log's key columns are positional); the
dictionary itself (a changed `default-sql-type` in the conf retypes every field of that type); and the component
repositories, each against its own tag.

**F3, `deprecated`.** The XSD has no such attribute on `entity` or `field`
(`runtime/components/base/framework/xsd/mr-entity-definition.xsd:90-153`). It takes the attribute in the XSD, a flag
on the entity and field definitions (parsed at `model/mod.rs:883-983` and `:1109-1115`), the flag in what the data
tools read (`crates/moqui-entity/src/entity/info.rs:463` already hands them the entity's attributes), and the lint
rule. `Enumeration.thruDate`, added by Mantle so a vocabulary value can end without being deleted
(`runtime/components/addon/mr-mantle/entity/moqui/FrameworkExtensions.xml:30-33`), is the same idea for data.

**F4, created stamps.** `lastUpdatedStamp` is added to every entity by the loader (`model/mod.rs:896-905`) and set by
the write: a create sets a missing one, and the value is the time the transaction began, so every row of one
transaction has the same stamp (`crates/moqui-entity/src/entity/value.rs:2016-2028`, `:2047-2062`). The pieces for a
created stamp exist: a field `default` of `ec.user.nowTimestamp` or `ec.user.userId` is handled natively
(`value.rs:2283-2305`). But a default is also applied on an update when the stored value is empty (`value.rs:1198`),
which would stamp an old row with the time of its next change. So: the loader gives a `createdDate` (date-time) and a
`createdByUserId` (id) with no `default` a fill that runs on create only, and service code that sets them keeps
working, since a value given wins. A data load stamps its rows with the load's time; the ETL passes its own.

**F4, a rate type.** The dictionary is in `runtime/components/base/framework/conf/MoquiDefaultConf.xml:2152-2179`:
`number-decimal` is `NUMERIC(26,6)`, `currency-precise` `NUMERIC(25,5)`. A decimal is a `rust_decimal::Decimal`
(`crates/moqui-lib/src/object.rs:35`, `:61`): a 96-bit integer and a scale, so at most 28 digits are safe (its
largest value has 29). A column of `NUMERIC(32,12)` can hold values the server cannot read. Proposed: `number-rate`,
`NUMERIC(28,12)`, sixteen digits before the point, which no rate needs more than. Not checked: the per-database
`database-type` overrides, each of which needs the type too.

**A class the plan lacks: running state.** Some tables hold nothing that outlives the running cluster: a member
rebuilds them, or their rows mean something only while their writer lives. The ETL should skip them, a backup may,
and a change to one costs no data. Proposed: a sixth value of the entity's `use` attribute, **`use="runtime"`**
(the XSD has `transactional`, `nontransactional`, `configuration`, `analytical`, `logging`, `:94-112`; MR reads
`use` only to describe an entity and, in `mesh_admin.rs:1618-1621`, to tell configuration apart). The compatibility
check then reports a breaking change of such an entity as "needs every member stopped", not as refused.

The limit, which is why it is not simply exempt: in a rolling upgrade the old and the new members are one cluster,
and these are the tables they coordinate through. A job lock the old member cannot read is a job run twice; a
`ClusterMember` row it cannot read is a member it does not see. So section 2 binds a running-state entity during a
roll exactly as it binds any other; what the class buys is that a full stop is enough, with no conversion, and that
the migration ignores it. For the locks and counters that is one more reason to settle `NamedLock` and
`BucketCounter` before the release.

| This domain's running state | Why |
|---|---|
| `HttpSession`, `ClusterMember`, `ClusterMessage` | Sessions, liveness and oversized cluster messages; rows past the liveness window are deleted. |
| `NamedLock` and the entities it replaces; the lease fields of `ServiceJobRunLock` (not its `lastRunTime` and `runCount`) | Held by live members only. |
| `BucketCounter` (`AccountAttempt`), `SignatureReplay`, `ArtifactTarpitLock` | Windows and replay keys that lapse. |
| `UserAppCode`, `RegistrationChallenge`, `SsoHandoff`, `EdgePairingCode`, `AcmeChallenge` | One-use, minutes to a day. `DelegatedSession` is fifteen minutes (`fw/public/Account.js:378`). |
| `SecretKeyringAck`, `EdgeMemberLinks`, `InstanceDrain` | A member's mark for the others. |
| `EdgeReplicaValue`, `EdgeReplicaCursor` | A copy the local node sends again whole when the cursor does not follow. |
| `DataFeedPending`, `ClientUpload` | Work in flight; dropping them loses a pending index update or a partial upload. Runtime only if that loss is accepted: not proposed. |

**The registries of `moqui.server`.** `JobRegistration`, `JobParameterDefinition`, `TopicRegistration`,
`ReadinessProvider`, `MessageHandler`, `ConnectionAdapter`, `ConnectionConsumerProvider`, `RecoveryDescriptor`,
`SettingsEntry`, `RefreshOperation`, `MailOutcomeOwner`, `InstanceSetting`, `AuditProjection`,
`LocalizedLabelTarget` and `CapabilityBundle` with its two children are seed data of the components that own what
they describe; no create, update or store of any was found in Rust, a service or a screen (searched by service name
and by `makeValue`; `RecoveryAdapter` is the one a screen writes, `tools/screen/System/Monitor/Recovery.xml`). They
are loaded, not rebuilt at start: a row whose component is gone stays until someone removes it. They are not running
state. They are configuration that must stay compatible in one direction: an older member reads a newer seed row and
must tolerate a value it does not know (a new `targetKind`, a new `valueMode`), which is section 2's rule for
enumeration values applied to text codes. That is an argument for their class fields staying short codes the code
owns, as proposed in [6](#6-fields).

## Not checked

- The tests (1,028 mentions of `UserGroupMember` alone) for a case that relies on two rows for one key.
- `moqui.security.vault` beyond its time fields and key names: 19 entities, none legacy; `VaultItemPending`,
  `VaultRecoveryDelivery`, `VaultItemTypeField` and `VaultKeyVersion` have two or fewer mentions in code.
- `moqui.monitor`'s incident and recovery entities beyond keys, names and the scope lease.
- `moqui.edge` beyond the sender lock, the queue's retry fields and the replica entities' descriptions.
- `GeoPostalCode`, `GeoPostalCodePlace`, `GeoPointAssoc` and their importer; `ClientUpload`.
- `TransferBatch` and `TransferTarget` beyond their names; `TransferItem.operationKey`.
- `DataDocument*`, `DataFeed*`, `DbViewEntity*`, `EntitySync`: legacy, unchanged but for a field; not read.
- Which key renames of K3 reach a client protocol or a stored URL.
- The per-database type overrides for a new dictionary type.
