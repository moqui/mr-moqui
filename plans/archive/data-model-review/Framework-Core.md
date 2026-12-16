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
  `NamedLock`; `CallLimitLock` and `LlmQuotaLock`, and the comms read's `LocationShareOwner`, only lock a row for a
  transaction and use the same table; three are a schedule's state with a lease and do not merge whole.
- Counters (Q8): `AccountAttempt` already is the general counter (about 20 callers); the three day counters fit it,
  the two voice failure entities are block lists and stay.
- R8: one framework `OperationReceipt` for `OperationResult` and `ClientRequestRef`, which Mantle uses;
  `PostingOperation` shrinks to an extension. Keep the T5 fixes for `DeviceCredential` and `RecoveryAction`.
- Q1 and R18 revised. Give memberships and grants sequenced ids and keep all effective periods. Seed ids are stable.
  Their security rules read old key columns and must read the stored row before the key changes (§2).
- S8 added deletes and change grouping. The remaining audit work is named identity and dependent readers.
- Use the rate type from #21. Extend compatibility checks to ordered keys, and classify runtime state under R19.
- Largest work: the lock module (9 Rust modules), the receipt (about 60 files), the two authorization keys.

## 2. Keys

### Dated associations (Q1)

| Entity | Source key | Business match | Target | Evidence |
|---|---|---|---|---|
| `UserGroupMember` | group, user, start | group, user | `userGroupMemberId` | Access review, scheduled changes and SSO need separate intervals. |
| `UserGroupPermission` | group, permission, start | group, permission | `userGroupPermissionId` | Evaluate the grant at the requested date. |

No other dated association is in these packages (`ScreenPathAlias` is the content read's; `EmailAccountUser` and
`PhoneNumberUser` the other two framework reads').

**Who reads them.** Every authorization read is by one side and as of now, never by the full key:

| Reader | Where | How |
|---|---|---|
| A session's groups | `crates/moqui-core/src/user/authz.rs:1090-1110` | All rows of the user, kept where `membership_open(row, now)`; cached on the session. `membership_open` reads a row with no `fromDate` as closed (`:1288-1294`). That stays: see "Dates" below. |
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
| Seed and demo data | See the full count below including aliases and nested rows. | A later file can update an earlier grant. |

**R18.** Earlier rows remain queryable. `AuthzHistory` records changes. It cannot activate a scheduled grant.
End the selected row by id, including in `crates/moqui-core/src/service/sso.rs:853–878`. Preserve future grants
when ending current ones. Serialize exclusive periods by the business match, including simultaneous first grants.

**The security rules read the old key columns.** Change them in the same commit as the key.

| Rule or reader | What it does today | With one id as the key |
|---|---|---|
| `UserGroupMemberPrivileged`, `UserGroupPermissionSealed` (`entity/Security.eecas.xml:16-19`, `:27-30`), on create, update and delete, before the write | Check `userGroupId` or `userPermissionId` from the written value | `delete_entity` sets only key fields (`service/call.rs:2063-2069`), so the rule gets an empty id, and the checks pass an empty id (`service/security_checks.rs:67`, `:95`). Anyone who may delete the entity could delete a privileged membership or a sealed grant. |
| `UserGroupMemberSealed` (`Security.eecas.xml:22-26`) | Skips the check for a change that only ends a membership sooner, by the stored `thruDate` | The user and the group are no longer key fields. Pointing an ended row at another user or group would pass as "ends sooner". |
| `fw/admin/AccessHistory.js:18`, `KEYS` | The key fields of each entity it records | Record the id and the named business columns. |
| `ForumTrackingGroupChange` (mr-mantle `entity/ForumTracking.eecas.xml:3`), on delete too | Refreshes the tracking of `userId` | Empty on a delete by id: the account's tracking is not refreshed. |

Make `userGroupId`, `userId` and `userPermissionId` `create-only` on both entities. Give the rules `get-entire-entity`
or have them read `originalValue`, and have the checks refuse an empty id instead of passing it. Test as a user
without the grant: delete by id, reopen an ended row, and point a row at another user, group and permission.

**Dates.** `fromDate` is `not-null` on both entities. Rust's session read takes a row with no start as closed, while
date finds and `security_checks.rs:501` take it as open; a missing date must not become a live grant. The same
function in `security_checks.rs` counts the end instant as inside the period (`:512`), where the session read and date
finds do not. Use one function with the end outside, so a row and its successor are never both open.

**Stable seed identity.** The review found 1,783 XML declarations in 51 files representing 1,733 complete source
keys. Memberships account for 529 declarations and 528 keys. Permissions account for 1,254 and 1,205. The
earlier 783 explicit permission count omitted 131 aliases and 340 nested declarations (see mr-mantle
`data/15-seed-initial/Access.xml:32` and mr-marble `data/ZmeMarbleErpSetupGroupsData.xml:125–129`).
These are source counts across components. Recount on the implementation baseline.

Assign a fixed id to each shipped period. Use the same id in overrides such as `SecurityTypeData.xml:90`
and `DemoSecurityData.xml:15–18,66`. Match the normalized old key once, including the start, then keep the id
across corrections. Map equivalent imported rows and report conflicting custom overrides. Reserve seed ids
against generated ids. Test normal loads twice, create-only loads, a custom end and a scheduled return.

**Defaults and read cost.** `service/call.rs:1960–1969,1992–2009` supplies an implicit start for a key.
Preserve it explicitly on creation, including the first admin (`impl/UserServices.xml:651–655`). A store
without its id can insert instead of updating. Check the generated parameters and
`moqui-entity/src/entity/load_feed/loader.rs:584–606,698–731` for partial keys.

`user/authz.rs:1090–1107` fetches by user then filters in memory. The user link is `one-nofk` for external
accounts. Automatic FK indexes cover only `one` (`entity/meta.rs:1035–1057`). Compare user-leading membership
and group-leading permission indexes with the cached path over long histories. Check cache behavior at the
instant a grant starts or ends without a write.

### Events keyed by their time

| Entity | Key now | New key | What refers to the row by its date today |
|---|---|---|---|
| `UserLoginHistory` | Java `[userId, fromDate]` | `userLoginHistoryId` already implemented (B10) | Use as the first import example and verify the user/date lookup index. |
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
| `LocalizedEntityField` (legacy) | `[entityName, fieldName, pkValue, locale]` | Yes. | Keep; it is one of the record references of [M3](#references-to-any-record-m3). Built (December 16): the key is kept and `pkValue` is `text-short` (63 characters, any id; Java's is `text-medium`), so the key is 636 characters and fits MySQL's utf8mb4 index (768; it was 828 and the table was refused there). `fieldName` stays `text-medium`, as in Java (the `LocalizedEntityField` spec). The Java copy set is unchanged: a Java row whose `pkValue` is over 63 characters is not copied. A database made before this change is cleaned and loaded again (R28). |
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
| `UserAppPassword`, `UserSshKey` | `appPasswordId`, `sshKeyId` | `userAppPasswordId`, `userSshKeyId`. Not required now: left for later. | |
| `VaultLease`, `VaultKeyCheck`, `VaultDeviceMemory`, `VaultPersonalKey`, `VaultRecoveryKey`, `VaultRecoverySession` | `leaseId`, `keyCheckId`, `deviceMemoryId`, `personalKeyId`, `recoveryKeyId`, `recoverySessionId` | each with `vault` in front. Not required now: left for later. | |
| `InstanceEnvironment`, `InstanceCluster` | `environmentId`, `clusterId` | `instanceEnvironmentId`, `instanceClusterId`. Not required now: left for later. | `GitCiEnvironment` (now `gitCiEnvironmentId`) |
| `EdgeQueueItem`, `EdgeMailDelivery`, `ServiceOutbox` | `queueItemId`, `mailDeliveryId`, `outboxId` | `edgeQueueItemId`, `edgeMailDeliveryId` (not required now: left for later), `serviceOutboxId` (built) | `outboxId` with `ForumOutbox` |
| `ClusterMessage`, `HttpSession` | `messageId`, `sessionId` | `clusterMessageId` (built), `httpSessionId` (not required now: left for later) | `messageId` with `AgentMessage` |
| `ClusterMember`, `InstanceDrain` | `instanceId` both | Keep: `InstanceDrain` is an extension of the member; `SipNode` and `CallMediaNode` (the comms read's) are the same id. | |
| `EdgeClient` | `pairedNodeId` | Keep: every edge entity refers to it by this name. | |

`DeviceCredential.deviceId` and the vault ids are named in client protocols; not checked which renames reach a wire
format.

**Built (December 15), the collisions and the small ones.** `VaultDelivery` (`vaultDeliveryId`, with
`VaultEvent.vaultDeliveryId` and `InstanceRecoveryShare.vaultDeliveryId`), `WebPushSubscription`
(`webPushSubscriptionId`, with `PushOutbox.webPushSubscriptionId`), the five recovery entities (`recoveryActionId`,
`recoveryPolicyId`, `recoveryDecisionId`, `recoveryAdapterId`, `recoveryControlId`, with every field of the monitor
package that names them, `InstanceDrain.recoveryActionId` among them), `MonitorIncident`, `MonitorRegression`,
`MonitorBaseline` (`monitor*Id`, with their children), `SyntheticCheck`, `ScrapeTarget`, `IngestKey`, `TransferTarget`
and `TransferBatch` (`transferTargetId`, `transferBatchId`, with `TransferItem.transferBatchId`), `SecretKeyring`
(`secretKeyringId`, with `SecretKeyringAck`), `SsoHandoff`, `RegistrationChallenge`, `DelegatedSession`,
`EdgePairingCode`, `ClientPairingCode`, `DeviceCredential` (`deviceCredentialId`) and `DeviceRouteGroup`
(`deviceRouteGroupId`, also on the credential), `ServiceOutbox` (`serviceOutboxId`) and `ClusterMessage`
(`clusterMessageId`). The services' parameters and answers keep their names (`deliveryId`, `subscriptionId`,
`incidentId`, `actionId`, `targetId`, `checkId`, `keyId`, `deviceId`, `routeGroupId`, `handoffId`, `transferId`):
the monitor answers map each row's key back (`regression::row_json`), the transfer library gives each registration its
`targetId` (`DataTransferLib.checked`), and the device, vault event, ingest key and keyring answers name the old key. The
device cookie, the vault's signed records and the push `pushId` carry values, not names, and are unchanged. Kept:
`SecretAccessLog.keyId` (a key version written as text in a log, not a reference) and the vault and `InstanceHost`
`environmentId` (a value, the CI environment of machine access; the AEAD takes the value, not the field's name). The
app entities that name a renamed key by its old name (`PayrollExchangeBatch.transferId`, the kiosk and attendance
entities' `deviceId`) go with the Mantle key batch. Not required now and left for later: `InstanceEnvironment`,
`InstanceCluster`, `HttpSession`, `EdgeQueueItem`, `EdgeMailDelivery`, `UserAppPassword`, `UserSshKey` and the six vault
keys. Their collisions are gone (`GitCiEnvironment` is `gitCiEnvironmentId`, `ClusterMessage` `clusterMessageId`,
`ServiceOutbox` `serviceOutboxId`), so they are unshared names free to fix when their package next changes. A database
made before this batch is cleaned and loaded again (R28), and so are what holds the old names as text: a saved SQL
query, a grid view or an ETL mapping that names an old column is edited by hand. A rolling cluster upgrade across this
batch is a full stop: `ClusterMessage` and `ServiceOutbox` are read by field name by every member, so an old and a new
member cannot share them.

### Extensions (K5)

`AppInstance` is the one general entity of the domain the port widened: 48 fields, 42 added (four removed). The added
fields are four groups, three of which are written by a loop and not by the person who configures the instance:

| Extension keyed by `appInstanceId` | Fields | Why apart |
|---|---|---|
| `AppInstanceObserved` | `observedState`, `observedHealth`, `observedDate`, `sealState`, `sealCheckedDate`, `sealedSince`, `linkState`, `linkCheckedDate`, `schemaHash`, `imageDigest`, `componentCommits`, `clusterMembers` | Recomputed by the monitor (`crates/moqui-instance/src/monitor.rs`, 7 mentions; `lifecycle.rs`, 10; `fleet.rs`, 5): the derived values of D4 on a row whose other fields are configuration and audit logged. |
| `AppInstancePairing` (not `AppInstanceLink`, the name of a retired Java entity with another key, [4](#4-parallel-legacy-and-new-models)) | `pairingTokenHash`, `pairingTokenExpires`, `linkKeyFingerprint`, `linkBundleKey`, `linkPairedDate`, `linkAddress`, `linkSignPublic`, `sshAddress`, `sshUser`, `sshHostKey` | The pairing of the parent with the instance: a one-use token and pinned keys (`crates/moqui-instance/src/link.rs`). |
| `AppInstanceSeal` | `approverSet`, `bootstrapDate`, `unsealProofKey`, `unsealProofTrust`, `recoverySetId`, `sealBundleDate`, `sealBundleHash`, `unsealKeyPublic`, `unsealKeySignature`, `unsealKeyExpires`, `unsealAddresses` | Sealed-secrets state of the instance. |
| stays on `AppInstance` | `instanceKindId`, `environmentId`, `clusterId`, `hostPort`, `networkName`, `tlsCertificate`, `databaseName`, `databaseUser`, `desiredStateEnumId` | What a person sets. |

Built (December 15): the three extensions, with the view `AppInstanceDetail` that reads an instance with them
(`crates/moqui-instance` `common::detail`, `Parts`, `store_detail`); in the move `imageDigest` became `imageHash`,
`linkKeyFingerprint` `linkKeyHash`, `pairingTokenExpires` `pairingTokenExpireDate`, and `unsealKeyExpires`, which the
unseal key's signature covers, `unsealKeyExpireMillis`. The SSH fields are on `AppInstancePairing` as the table says.
A database made before this batch is not converted: the table check adds the new columns and companion tables beside
the old ones (a moved field's values are left behind, and an `enabled` that was N reads as on through its empty new
`disabled`), so a development, test or demo database made before it is cleaned and loaded again (R28, [Run-Deploy,
upgrade steps](../../../docs/Run-Deploy.md)). Edge pairs and mail edge nodes upgrade in lockstep with their server.

**Protection by name.** `AppInstance`, `UserLoginKey` and `DeviceCredential` are guarded by their entity names, in
`sensitive.rs` (`crates/moqui-entity/src/entity`) and `GUARDED_ENTITIES`
(`crates/moqui-core/src/service/mesh_admin.rs:1646`). A new entity that takes their fields is on neither list, and the
generic REST paths and tools could write pinned keys, token hashes or an approver set. Every extraction, merge and
rename here and in D4 adds its entry to `sensitive.rs`, `mesh_admin.rs`, `fence.rs` and `cache.rs` as its source has
it. F1 checks this from a list of what came from what.

The grouping is from the field names and the modules that name them; the writers were not read field by field. The
entity is legacy only in name: Java's ten fields were a Docker launcher's, and four of them are gone
([the migration map](#7-the-migration-map)).

### The audit log and a key change

How it is written (`crates/moqui-entity/src/entity/field_rw.rs`):

- One row per changed field that has `enable-audit-log` (`:899-933`): on a create a non-empty value of a field
  flagged `true` or `create`; on an update a changed value of one flagged `true` or `update` (`update` skips the
  first value set). S8 now groups changes and logs deletes for audited fields.
- The row is identified by position in the key (`put_pk`, `:1179-1208`): the first key field's value in
  `pkPrimaryValue`, the second in `pkSecondaryValue`, the rest as `name:'value',...` in `pkRestCombinedValue`. The
  entity is its full name in `changedEntityName` (`:1133-1136`).
- Values are text: a timestamp ISO 8601 in UTC (`audit_value_text`, `:1098-1105`); a key part is its plain text.
- S8 also added the secondary lookup index. Review named business columns and all manual writers under F6.

How it is read: by entity and `pkPrimaryValue` in about 30 screens and services (for example
`mantle/work/ProjectReportServices.xml:108-110`, `tools/screen/System/Audit/AuditChanges.xml:225-229`); by
`pkSecondaryValue` in `mantle/party/Identity.js:442` (a user's memberships) and
`ProjectReportServices.xml:169-171` (a sprint's tasks); through `moqui.server.AuditProjection`, whose seed rows say
what an entity's first and second key value are, a user, a group, plain or hidden (`entity/ServerEntities.xml:1086-
1108`; `fw/admin/Audit.js:351`, `:393`, `:440`).

**F6.** Read effective dates from the business rows. Log the period id and named business columns for
attribution. Keep the legacy positional values available for historical reads. Do not synthesize change events
from dates of validity. The dependency is local to each key change.

`work/TaskServices.xml:609–645` writes sprint audit rows manually. `work/ProjectReportServices.xml:167–175`
looks up the sprint key and attributes by nearby time. Change the pair together. Record the association id
and change id and join by those. Exercise removal and re-addition by different people within one minute.

- **New identity.** Map complete source keys to target ids and update the projection and readers. Keep an
  explicit old identity for unmatched audit history, especially deleted rows. Never assign a new period's
  actor to an earlier one. Translate `AuthzHistory.pkText` and embedded references with the same map.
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
preference.

**Built (December 15).** `preferenceValue` is `text-very-long`; `InstanceSetting` has the value type `IsvJson` (parsed
and stored compact, up to 100,000 characters) and a text preference may be up to 4,000. The three entities are gone:

- Agent Code's 79 server settings and its policy are rows `code.server.<name>` and `code.policy.<name>`, each registered
  by an `InstanceSetting` of `agent-code/data/AgentCodeSettingsData.xml` (JSON, `managePermission` `AgentCodeAdmin`,
  the schema's default); a test keeps the file and `settings-schema.json` in step. Agent Code writes them with who and
  when, and checks each stored value against the schema when it reads it: a server setting the schema does not take is
  logged and its default used. A policy is registered `disabled`, so only Agent Code's validating path writes it, and a
  stored policy the schema does not take is read as its `failClosed` value (`read-only` for `limits.maxRuntimeMode`),
  never its default; a policy that names no mode allows the least.
- The environment id is the row `code.environment.id`, registered `disabled` so no settings service lists or changes
  it: no framework entity holds a cluster's own state, and a new one for one row was not made. Its label is the
  preference `code.environment.label`.
- Dev AIDE's are `devaide.siteComponents` (text) and `devaide.networkGit` (a choice, Y or N), registered `disabled` by
  `dev-aide/data/DevAideSettingsData.xml`, so `set#Setting`'s checks (the DEV_AIDE full tier, the ADMIN group for
  network git) stay the only way in.
- `InstancePreference` is on the mesh guard list in place of `AgentCodePolicy` (it is `use="configuration"` too); the
  lint's lineage has the three edges.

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
| `operationKey` | `id-long`, primary key | Use a deterministic encoding of the full scoped identity. Keep existing global keys reserved. For new scoped keys use an unambiguous tuple encoding and a distinct namespace, hashing oversized values. Compare the original scope on replay. |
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
| `DeviceCredential` | `operationKey` `text-medium` | Yes since T5 (`DEVICE_CRED_OPKEY_UQ`, `entity/SecurityEntities.xml:587`) | A find, then a create (`fw/admin/Devices.js:245-252`, `:296`); the index refuses the second | No. Use the receipt, and keep the index until it does. |
| `RecoveryAction` | `idempotencyKey` `text-medium`, a hash of the decision | Yes since T5 (`MON_ACTION_IDEM_UQ`, `entity/MonitorEntities.xml:257`) | A find, then a create in a transaction of its own (`crates/moqui-report/src/recovery/execute.rs:150-174`); a racing action answers the first row | No. |
| `TransferItem` | `operationKey` `text-medium` | No | Not read. | Not checked. |
| `EdgeQueueItem` | `idempotencyKey`, `not-null` | Yes | The insert. | No. |
| `EmailMessage` (the content read's) | `clientRef` with `fromUserId`, a plain index (`entity/BasicEntities.xml:760`) | No | Not read. | Not checked. |

Keep API key limits, including 64-character client keys and 100-character device keys. Use `text-medium`
for raw caller keys where stored, and the receipt's `id-long` type for references to its scoped key. Exercise
boundary lengths and separators, two sites using the same raw key and a changed request under one key.
T5 already added uniqueness for device and recovery operations. Preserve those guards through conversion.

### Queues and deliveries (M7): align only

The proposed set is `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `lastError`, `leaseOwner`,
`leaseExpireDate`.

| Entity | Has | Differs |
|---|---|---|
| `ServiceOutbox` (new) | `availableDate`, `attemptCount`, `lastAttemptDate`, `lastError` (`text-very-long`), `phase` | `availableDate` is `nextAttemptDate` (renamed, built). No lease: the scheduler pass runs it. |
| `EdgeQueueItem` (new) | `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `leaseOwner`, `leaseExpiresDate`, `lastErrorText`, `failedDate`, `waitCount`, `statusEnumId` | `leaseExpiresDate` to `leaseExpireDate`; `lastErrorText` to `lastError` (both built); `statusEnumId` is a lifecycle ([6](#6-fields)). |
| `EdgeMailDelivery` (new) | `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `lastReplyText`, `failedJson`, `sentCount`, `bouncedCount`, `statusEnumId` | No `lastError` (the reply text serves); the status as above. |
| `TransferBatch`, `TransferItem` (new) | `state`, `lastError`; `result`, `errorMessage`, `attemptCount` | A batch a person runs, not a retried queue: only `errorMessage` to `lastError` (built; the services' rows keep `errorMessage`, as `inputFingerprint` stays their name for the batch's `inputHash`), and `state` ([6](#6-fields)). |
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
| `LocationShareOwner [ownerUserId]` (the comms read's) | The owner's row read for update while the owner's shares and audiences change (`fw/maps/LocationShares.js`, `OWNER_LOCK`) | None | `createdDate` | **Transaction lock** |
| `GitRepository.gcLeaseOwner`, `gcLeaseUntil`; `EmailAccount.syncLockedBy`, `syncLockedUntil` (the content read's) | A lease kept on a configuration row; the mail one by a conditional update in its own transaction (`crates/moqui-mail/src/sync.rs:1002-1020`). The git one was not read. | A date-time, the member's clock for mail | Nothing: the rest of the row is configuration | **Lease** |
| `LlmQuotaLock [lockKey]`: `user:{id}`, `client:{id}` (built: now `NamedLock` scope `LlmQuota`) | Created when missing, then read for update in a short transaction (`crates/moqui-llm/src/usage.rs`, `lock_named_row`) | None | Nothing. The read fence and the sim name the scope, not the entity: `fence::ALLOWED_LOCK_SCOPES` and `cache::SIM_PRODUCTION_LOCK_SCOPES`, read by `lock_named_row` (`fence::check_lock`); the lint checks them by scope (`SCOPED_LINEAGE`). | **Transaction lock** |
| `ServiceJobRunLock [jobName]` (legacy; three fields added) | One conditional statement sets `jobRunId`, `lastRunTime`, `instanceId` and `leaseExpireDate` where the lock is absent, free or held by a named run (`crates/moqui-core/src/service/jobs.rs:2137-2202`); the leases of a process's runs renewed in one update (`service/job_lease.rs:202-253`) | `leaseExpireDate`, date-time, the database's clock; the job's `expireLockTime` an upper bound (`jobs.rs:600-607`) | **`lastRunTime`**, which is what says the job ran and when it is next due (`jobs.rs:517-520`, `:1644`); **`runCount`**, the count `repeatCount` is checked against when success rows are not kept (`jobs.rs:2030-2074`); `jobRunId`, a foreign key | **State with a lease** |
| `ScreenScheduledLock [screenScheduledId]` (legacy; two fields added) | Read for update with the schedule; refused when not due by `lastRunTime` or still running (`crates/moqui-report/src/schedule.rs:1296-1331`) | `reportRunningUntil`, **an integer of milliseconds**, ten minutes (`:1329`) | **`lastRunTime`** (the cron check, `:1312-1318`; Java's only field, still read by `fw/impl/ScreenServices.xml:31-33`, `:78-86`); `reportRunId` the token | **State with a lease** |
| `AlertRuleLock [definitionId]` | Read for update in a new transaction; refused inside the rule's interval (`crates/moqui-report/src/alert.rs:1221-1257`) | `claimedUntil`, an integer of milliseconds, five minutes (`:1212`, `:1253`) | **`lastEvaluated`**; `claimToken`. The evaluation's results are saved under the same row lock, only by the claim's holder (`:1271-1307`). | **State with a lease** |

`AgentRun` (`leaseOwner`, `leaseExpireDate`, `leaseGeneration`: `crates/moqui-llm/src/run/lease.rs:74-108`),
`EdgeQueueItem` and `InstanceRotation.claimedUntil` hold a lease on a row of work itself; they are not named locks
and stay, with the names aligned.

So five entities and one stray are the same mechanism, written five times with three clocks and two types for the
expiry, and two more leases sit on configuration rows; three are a different, simpler one; three are not locks alone.
**This table and the caller table below are the one list of lock scopes.** The content and comms files refer to it.

**`moqui.server.NamedLock`**, `cache="never"`:

| Field | Type | |
|---|---|---|
| `lockScope` | `id`, key | Code-owned: `EdgeSender`, `AcmeOrder`, `GitLease`, `MonitorScope`, `ServiceSemaphore`, `ShareZip`, `GitCollect`, `MailSync`, `CallLimit`, `LlmQuota`, `LocationOwner`. A lock of one kind is never taken as another, and a screen lists by kind. |
| `lockKey` | `text-medium`, key | What is locked. A semaphore's is its name and the parameter's value, hashed past 255 (two `text-medium` parts today). |
| `leaseOwner` | `text-medium` | The member's `instanceId` (so "its holder is no longer a live member" can free it, as the job lock does); empty when free. |
| `leaseToken` | `text-medium` | Made at each new claim, kept through renewals: what a writer checks before it writes, and what a take within one process tells itself apart by (`GitLease.holderId`). |
| `claimedDate` | `date-time` | When this holding began: the edge sender's batch token. |
| `leaseExpireDate` | `date-time`, indexed | By the database's clock (`cluster::db_now`), always. Empty for a row only ever locked for a transaction. |

One module (proposed `moqui_core::cluster::lock`) with `claim`, `renew`, `check`, `release`, `holder`, by the
conditional update committed at once that `GitLease` and the job lock use (it holds on every database and inside any
caller's transaction), and `lock_in_transaction` for the three that only need the row lock.

| Caller | Changes to |
|---|---|
| `moqui-core/src/edge/replica_sender.rs`, `edge/sip.rs:644-653`, `moqui-channels/src/lease.rs`, `moqui-host/src/sip/trunk_lock.rs`, `edge_link/replicate.rs`; `fw/call/Voice.js:1163`, `fw/edge/EdgeServices.xml:107` | `claim("EdgeSender", name, member, ttl)`; `claim_all` keeps its batch form over the same table; the batch token is `claimedDate`. |
| `moqui-host/src/acme/store.rs:340-403` | `claim("AcmeOrder", host, ...)`, and the database's clock in place of the member's. |
| `moqui-git/src/lease.rs` (690 lines: re-entry by thread, the renewal thread, fencing) | The row statements only (`:244-326`, `:465-480`); `holderId` is `leaseToken`, `leaseUntil` is `leaseExpireDate`. The largest and the model for the shared module. |
| `moqui-report/src/lock.rs`, `recovery/execute.rs:160` | `claim("MonitorScope", scope, ...)`; the integer becomes a date-time. |
| `moqui-core/src/service/semaphore.rs` | `claim("ServiceSemaphore", name and value, owner, semaphore-ignore)`: the expiry is stored where it is worked out today. |
| `fw/resource/FileServices.xml:3322-3345` | A lock, out of `AccountAttempt`; it needs a script member for a named lock (`ec.service` or `ec.factory`, to be added to the JS reference). |
| The repository collection lease in `moqui-git`; `moqui-mail/src/sync.rs:1002-1082` | `claim("GitCollect", repositoryId, ...)`, `claim("MailSync", emailAccountId, ...)`: the two leases leave the configuration rows, which they rewrite today (D4, R33). |
| `fw/call/Voice.js:338-345`; `moqui-llm/src/usage.rs:1161-1172`; `fw/maps/LocationShares.js` | `lock_in_transaction`. The fence and sim lists name `LlmQuotaLock` today. In its place they name `NamedLock` with the scope `LlmQuota`, not the whole entity, or a read tool under the fence could take any lock. Built: the lists name the scope through `lock_named_row`, the one path that takes a transaction lock, so a read tool under the fence takes no other lock and writes no `NamedLock` row through the entity facade; a sim takes an `LlmQuota` lock on the real database, where the reservation is written, and refuses it under a preview as it refused the entity. |
| Name lists in Rust | `fence.rs:79`, `cache.rs:377`, `sensitive.rs` (`AcmeOrderLock`), `mesh_admin.rs:1692` (`GitLease`). |

**Cleaning.** A released lease's row stays with no owner and is reused, except where the key is one of many short-lived
ones: `ShareZip`, `AcmeOrder` and `MonitorScope` rows are deleted at release. One job deletes rows of those scopes whose
lease expired over a day ago, since a crash leaves them. Today the attempt purge does that for a share's zip claim, and
the move takes the claim out of its reach.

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
| `GitReviewRefusal` (the content read's) | An hour | A row per refusal, rows over two hours old removed | Nothing | Yes |
| `VoiceAuthFailure [sourceAddress]` | Rolling: one row per source, the count reset in place when the window passed (`fw/call/Voice.js:1069-1090`) | Failed SIP digests | **`blockedUntilDate`**, `lastUsername`, `alertedDate`; listed for admins (`:1687-1694`), cleared by one (`:1697-1703`), handed to the SIP engines (`:964-966`), searched by a prefix and capped by rows per hour (`:1004-1007`, `:1070-1071`) | **No**: a block list |
| `VoicemailPinFailure [failureKey]` (and the same three facts as columns of `VoicemailBox`) | Rolling, as above (`fw/call/Voicemail.js:583-597`) | Wrong PINs | `blockedUntilDate`; purged by `lastFailureDate` (`:865-866`) | **No**: the same block list without two fields |

**`moqui.server.BucketCounter`** in place of the five that fit (`AccountAttempt` renamed and moved out of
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

It takes two operations that `record#Attempt` does not have: a decrement, for a reserved message that was not sent, and
"lock the row, compare with a limit, add", which the day counters use as the lock of their limit.

The callers of `record#Attempt` do not change. The three day counters change to one service or Rust function each
(`Sms.js`, `SmsSpam.js`, `SmsRoom.js`; `chat_bridge_web.rs`; `MapGeocoders.js`). The two voice entities stay; whether
they become one `[blockScope, sourceKey]` entity is the comms read's.

### One-use codes and tokens (M8): names

| Entity | Hash | Expiry | Used | Notes |
|---|---|---|---|---|
| `UserAppCode` | `codeHash`, the key | `expireDate` | `usedDate` | The form to copy. |
| `EdgePairingCode` | `codeHash`, unique | `expireDate` | `usedDate` | |
| `ClientPairingCode` | `codeHash`, **no unique index** | `expireDate` | `usedDate` | `attempts` for `attemptCount`. Package `moqui.security`, defined in agent-code, named in no code but a guard list (`mesh_admin.rs`): out with Q6. Moved instead into the framework's `EdgeEntities.xml` (M11, as decided), now with a unique index on `codeHash`. |
| `RegistrationChallenge` | `tokenHash`, unique | `expiresAt` | `consumedAt` | `expireDate`, `usedDate` (built). |
| `SsoHandoff` | `codeHash` and `verifierHash`, **no index** | `expiresAt`, `codeExpiresAt` | `consumedAt` | `expireDate`, `codeExpireDate`, `usedDate`. `state` is OAuth's parameter, not a lifecycle: `oauthState` (built; the PASS service keeps its `state` parameter). Found by `handoffId`. |
| `DelegatedSession` | `tokenHash`, unique | `expiresAt` | `revokedAt` | `issuedAt` to `createdDate`, `expireDate`, `revokedDate`, and `accountStamp` to `credentialHash` (built; `issue#Delegation` still answers `expiresAt`). |
| `SignatureReplay` | `replayHash`, the key | `expireStamp`, integer milliseconds | `worked` | Built: `expireDate`, a date-time: the hold is not among the bytes of any signature (`crates/moqui-core/src/service/replay_store.rs`). |
| `AppInstance` | `pairingTokenHash` | `pairingTokenExpires` | | `pairingTokenExpireDate`, on `AppInstancePairing` (built). |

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
| The row's type enumeration, `Enumeration.statusFlowId` | The field is in the legacy model (`entity/BasicEntities.xml:55`) and nothing in MR reads it. It is one value for every organization, so it cannot carry a workflow an organization chooses. Not used. |
| Chosen in a service | `Invoice`: `InvoicePayable`, `InvoiceReceivable` or none, for the screen's buttons only (`mantle/account/InvoiceServices.xml:84-89`); the entity has no field, and the engine takes any flow. |

**Proposal.** The check takes the flow from the row when the entity says where it is, and stays as it is otherwise:
an attribute on the entity definition naming the field that holds the flow (`statusFlowId`). With a flow, only that
flow's transitions count. On an entity that opts in, an empty field means the `Default` flow: if it meant any flow, a
request that is not a case could use a move that only a case workflow defines. With no attribute, any flow, as now, so
nothing changes for an entity that does not opt in. `Request` opts in by `Request.statusFlowId`, which the case's
opening sets. Its type cannot name the flow: the workflow is chosen by the organization's dated service request type,
else by its policy (`mantle/request/SupportCases.js:225`), and one enumeration row is shared by every organization.
`CaseTransition`'s flags go in an extension keyed as `StatusFlowTransition` is.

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
| `UomDimTypeGroupMember` (legacy) | Seed data only (16 rows, `data/UnitData.xml`); no reader. Keep under R2. |
| `TestIntPk`, `TestNoSqlEntity` (`moqui.test`) | Used by tests and a Tools speed screen. Stay; `moqui.test` should be outside what the compatibility check binds. |
| `ClientPairingCode` | Named only by a guard list. Moved from agent-code into the framework's `EdgeEntities.xml` beside `EdgePairingCode`, whose shape it repeats (M11). |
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
| `CapabilityBundleArtifact.entityFilterSetIds`, `text-medium`: filter set ids, comma separated (`entity/SecurityEntities.xml:708`) | Split in `fw/admin/AccessCapabilities.js:126`, `:320`, `:357`, `:395`, `:401` and `Access.js:178`, `:836` | A join `CapabilityBundleArtifactFilter [userGroupId, artifactGroupId, entityFilterSetId]`: record ids, cut at 255 characters, six ids of forty. Seed data (46 rows) changes with it. Built (December 16): the join (`one` to the binding, which no service deletes; `one-nofk` to the filter set), guarded with its binding (`mesh_admin.rs`, the lint's lineage); `Access.js` and `AccessCapabilities.js` read it, and the services still answer `registeredFilterSetIds` (`AdminAccessCapabilities`). The bundles' seed rows are the applications' (mr-boss, mr-marble). A database made before this change is cleaned and loaded again (R28). |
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
| `UserLoginKey` (legacy) | `lastUsedDate`, `lastAuthDate`, `strongAuthDate`, `reauthPasswordDate`, added by the port | Each authenticated request or re-authentication | Built: `UserLoginKeyUse [loginKey]` with the view `UserLoginKeyAndUse` for the device list. `lastUsedDate` and `lastAuthDate` to a companion `UserLoginKeyUse [loginKey]`: the key row is a credential, and every use rewrites it. `strongAuthDate` and `reauthPasswordDate` stay: they are evidence that a later check relies on (`user/login.rs:2343-2356`), not usage, and change only at a strong sign-in or re-authentication. |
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
  deliberate, and right, since a date-time's stored precision differs by database. `VaultKeyCheck.checkedAt` is signed
  too (`crates/moqui-vault/src/fingerprint.rs:90`). `VaultRecoverySession.expiresAt` is not (`recovery.rs:243-255`), so
  it can be a date-time, `expireDate`. `VaultDeviceMemory.thruStamp`, `AppInstance.unsealKeyExpires` and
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
| `UserGroupMember [userGroupId, userId, fromDate]` | `userGroupMemberId` | Map each interval. Reconcile stable seed ids and preserve ended and future memberships. |
| `UserGroupPermission [userGroupId, userPermissionId, fromDate]` | `userGroupPermissionId` | Same. Check effective access before, within and after a gap. |
| `UserLoginHistory [userId, fromDate]`, with `passwordUsed` | `[userLoginHistoryId]` | An id made from the Java key by `java-logins` (every reader orders by `fromDate`, none by id); `passwordUsed` dropped (the conf attribute that filled it is kept so a Java conf still loads, and does nothing: `runtime/components/base/framework/xsd/mr-moqui-conf.xsd:1246`). |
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

Re-estimate nested seed overrides, concurrent grants, named audit identities and catalog checks.
The original file counts below measure references and include paths already fixed where noted.

| Change | Entities | Files that name them (tests apart) |
|---|---|---|
| `NamedLock` and its module | 5 merged (`EdgeSenderLock`, `AcmeOrderLock`, `GitLease`, `MonitorScopeLock`, `ServiceParameterSemaphore`), 3 row locks (`CallLimitLock`, `LlmQuotaLock`, `LocationShareOwner`), 2 pairs of fields (`GitRepository`, `EmailAccount`), 3 aligned | 9 Rust modules, 3 scripts, 4 name lists; about 8 Rust test files |
| `BucketCounter` | 4 | `Account.js`, `AccountServices.xml`, `PassApi.js`, `FileServices.xml`; `Sms.js`, `SmsSpam.js`, `SmsRoom.js`, `SmsServices.xml`; `chat_bridge_web.rs`; `MapGeocoders.js`, `MapServices.xml` |
| `OperationReceipt` | 2 framework, 1 Mantle to an extension, the forum's, and the People, work, `DeviceCredential` and `RecoveryAction` keys | Framework: `OperationLib.js` (its six callers unchanged), `ClientSyncServices.xml`, `MapOverlays.js`, `Backups.js` (which also locks an `OperationResult` row as its ledger, `:491-498`), mr-boss `ComposeServices.xml`. Mantle: `EntityLib.js` for most of the 49 files; the direct readers not counted. |
| `UserGroupMember`, `UserGroupPermission` to period ids plus seed rewrites | 2 | Writers: `Access.js`, `sso.rs`, `Assignment.js`, `Invitations.js`, `Lifecycle.js`, three screens, `AccessHistory.js` and its rules. Recheck about 60 service and screen files and 30 Rust modules. Include `membership_open` and all 1,783 seed and demo declarations (§2). Tests: 1,028 and 533 mentions, not sized. |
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
- **K1.** Both access tables take period ids. B10 already changed login history.
- **M6.** `PostingOperation` is named in 49 files and is read back as a record, not only as a receipt.
  `OperationResult.operationKey` is the caller's key with a kind in front, so the three "`operationKey`" keys of the
  appendix are not one value space.
- **F6.** S8 delivered delete logging and grouping. Named identities and readers remain.
- **Missed.** `AuthzHistory`, a second change history. The `moqui.olap` entities as unused. `moqui.security.public`'s
  entities carry no `use`, `cache` or description. `ClientPairingCode` sits in `moqui.security` but is agent-code's.
- **M4.** The three name-and-value tables do not fit `InstancePreference` as it is: its value is 255 characters (widened
  since, and the three merged: [M4](#policies-and-settings-m4)).

## 10. Framework support

What each item of the plan's section 7 takes, and the class the plan lacks.

**Sequence.** Finish and verify shared framework behavior before source-specific migration or domain
changes. Use isolated definitions, concurrent writers and injected failures in framework fixtures. Cover
the generic audit, receipt, lease, flow and [snapshot import](Framework-Content.md#snapshot-import)
contracts here. Convert specific audit reports alongside the affected domain keys after the import proof.

**F1, a model lint.** The lints are modules of `crates/moqui-devkit/src`: `screen_lint.rs` (`lint_screens`, `:665`),
`shortcut_lint.rs`, `lint_hazards.rs`, with `check.rs` for a file's problems; the command line dispatches them in
`crates/moqui-host/src/lib.rs:1272-1310` (`moqui lint --screens`, `--groovy`, a path, or nothing). A model lint is a
new module there over the parsed model (`crates/moqui-db/src/model/mod.rs`, which has applied the extensions) and one
more arm, `lint --entities`. "An entity nothing names" needs the reference index the devkit already builds
(`refs.rs`, `index/`). It needs a baseline file of existing findings by rule and definition. Block new violations of proven rules during cleanup. Rules this
read adds: a time named `*Millis` is an integer and any other time a date-time; a `*Hash` is at most `text-medium`;
a field named `operationKey` is `id-long` where it holds a receipt's scoped key and `text-medium` where it holds the
caller's own; the lease and retry names of M7 and M8; an entity to be commented out
has no view member, relationship, seed row or Rust name list pointing at it.

Label heuristic findings for review. A missing static reference alone cannot establish that dynamic
callers are absent. Retire baseline entries as violations are corrected.

**F2, a compatibility check.** `SchemaDiff` (`crates/moqui-entity/src/entity/meta_compare.rs:42-77`) compares the
model with a database's catalog: missing and extra columns, column types, indexes, foreign keys. It has no field for
a primary key. Comparing two models is a different and smaller function, over two parsed `Model` values, with no
database. It needs the prior release's model: the definitions read from the release tag's tree
(`crates/moqui-lib/src/git_read.rs` reads a tree without a checkout) or a snapshot written at the release (the
devkit's autodoc already writes each entity's model, `crates/moqui-devkit/src/autodoc/model/entity.rs:175`). Beyond
section 2's right column it must check: the order of key fields (the audit log's key columns are positional); the
dictionary itself (a changed `default-sql-type` in the conf retypes every field of that type); and the component
repositories, each against its own tag.

Capture the merged definitions before removals. Exercise F2 on a reordered key, changed uniqueness, a
new required field and a safe nullable addition. Compare the physical index columns and uniqueness independently
of names. Exercise an older writer. Freeze the supported 0.1.0 snapshots per component set and dialect.

Centralize expiry, fingerprint and claim checks for confirmations. Domain code supplies the authorized
input and recalculation under the appropriate locks. Resolve a completed, authorized replay before testing
expiry for a new claim. Preserve separate payment, journal, revaluation and costing previews.

**F7.** Claim a scoped operation atomically. Preserve the client contract that replays the first result
(`ClientSyncServices.xml:23–31`) and Mantle's changed-input refusal (`ledger/EntityLib.js:260–274`).
Check access on replay. A short-lived receipt cannot be the only source of stock movements
(`shipment/Picking.js:279–287`, `Transfers.js:210–211,287–289`), postings or delivery history.
Test two concurrent calls, crash after claim, and reuse after cleanup. For F8 also check a stale holder
returning after a new lease was granted.

**F3, `deprecated`.** The XSD has no such attribute on `entity` or `field`
(`runtime/components/base/framework/xsd/mr-entity-definition.xsd:90-153`). It takes the attribute in the XSD, a flag
on the entity and field definitions (parsed at `model/mod.rs:883-983` and `:1109-1115`), the flag in what the data
tools read (`crates/moqui-entity/src/entity/info.rs:463` already hands them the entity's attributes), and the lint
rule. `Enumeration.thruDate`, added by Mantle so a vocabulary value can end without being deleted
(`runtime/components/addon/mr-mantle/entity/moqui/FrameworkExtensions.xml:30-33`), is the same idea for data.

Support `deprecated="true"` in the entity and field definitions, merged metadata and generated documentation.
Identify replacements where known. Baseline existing references and reject new uses. Hide retired names by
default in data tools, with explicit inclusion for inspection. Verify older callers can still read and write
and a full backup and restore preserves every deprecated column and table.

**F4, creation stamps.** Fill a declared `createdDate` (date-time) and `createdByUserId` (id) only on
insert. Use the engine's transaction time and authenticated user where available. Preserve trusted explicit
values. Leave an unknown creator empty. Support trusted imports that preserve unknown source stamps and
record import time and operator separately. Exclude caller-supplied provenance from ordinary input binding.

Cover automatic creates, bulk creates and both upsert paths (`value.rs:1574–1596`). An update must never
supply or replace these fields. Convert existing creation defaults to insert-only behavior. General defaults
can run on update when the stored field is empty (`value.rs:1198,2283–2305`). Test a historical row with
no creator or time, then edit it and verify both fields remain empty.

**Optimistic locking.** Strengthen `lastUpdatedStamp` on guarded writes. Preserve the caller's original
stamp and require it for an edit. Compare and advance atomically, using the database's stored precision.
Check that two saves from one version cannot both succeed, including within one timestamp tick. The
transaction start time alone cannot guarantee this (`value.rs:1313,2016–2062`). Keep domain revision
and approval checks. A period correction retains its id. Serialize schedule changes by scope and verify
the relevant set again so a newly inserted period cannot escape the check.

**F4, a rate type.** The dictionary is in `runtime/components/base/framework/conf/MoquiDefaultConf.xml:2152-2179`:
`number-decimal` is `NUMERIC(26,6)`, `currency-precise` `NUMERIC(25,5)`. A decimal is a `rust_decimal::Decimal`
(`crates/moqui-lib/src/object.rs:35`, `:61`): a 96-bit integer and a scale, so at most 28 digits are safe (its
largest value has 29). A column of `NUMERIC(32,12)` can hold values the server cannot read. Proposed: `number-rate`,
`NUMERIC(28,12)`, sixteen digits before the point, which no rate needs more than. Not checked: the per-database
`database-type` overrides, each of which needs the type too.

**Running state (F11).** Mark rows that exist only while the cluster runs as `runtime` to skip source import.
Keep mixed-version checks on them. Use `rebuilt` only for data reproducible from an identified source.
Neither mark licenses the loss of pending work.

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
