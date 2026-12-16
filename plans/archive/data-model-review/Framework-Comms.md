# Framework: chat, calls, agents and maps

Domain read of [Data-Model-Review](../Data-Model-Review.md) for `moqui.chat` (61 entities), `moqui.call` (59),
`moqui.xmpp` (9), `moqui.agent` (50), `moqui.agent.code` (55, with `ClientPairingCode` of `moqui.security` in the same
file), `moqui.llm` (13) and `moqui.maps` (27): 274 entities and 10 views. Read 2026-12-12.

Paths: `entity/` and `service/` are under `runtime/components/base/framework/`; `agent-code/` is
`runtime/components/base/agent-code/`; `tools/` is `runtime/components/base/tools/`; `crates/` is from the repository
root. An entity's definition is named as file and line (`VoiceEntities.xml:812`).

## 1. Summary

- Account for the 15 replaced Java agent entities. Convert authored skills and lessons and report the
  exclusions under #52 ([migration map](#7-the-migration-map)).
- **Q6 confirmed and wider:** of agent-code's 56 entities 7 have code and 49 leave; of its 98 extension fields 82
  have no code. Nine fields of `AgentApproval` in the framework are ahead of their code too (2.4, 2.5).
- **Q8:** the two locks (and a third, `LocationShareOwner`) are rows a transaction locks, with no holder or expiry;
  the three day counts fit one counter if it has a decrement, "lock, compare, add" and a clean-up;
  `VoiceAuthFailure` and `VoicemailPinFailure` are block lists and stay; five queues take four renames (3.7).
- **Q1:** `PhoneNumberUser` and `AgentPresenterDirector` take period ids. `LocationTrailPoint`
  keeps its key, as a time series written by upsert (2.1, 2.2).
- **Largest work:** key names (2.9): agent, llm and maps use bare names (`runId`, `clientId`, `shareId`) where chat
  and calls name every key for its entity; running state off cached, `configuration` and guarded rows
  (`AgentTrigger`, `MeshRadio`, `MapLayer`, six more: 2.5).
- Classify the 14 server and cluster state tables under R19 (§2.6).

## 2. Keys

### 2.1 Dated associations (Q1)

| Entity | Source key | Business match | Target or treatment | Evidence |
|---|---|---|---|---|
| `PhoneNumberUser` (`VoiceEntities.xml:112`) | `[phoneNumber, userId, fromDate]` | `[phoneNumber, userId]` | `phoneNumberUserId` | A second row is made by a grant after a revoke: `grantCallerId` creates with `fromDate` now when no grant is in effect (`Voice.js:1499-1502`); `revokeCallerId` sets `thruDate` (`Voice.js:1511-1515`). |
| `AgentPresenterDirector` (`AgentEntities.xml:989`) | `[presenterSessionId, userId, fromDate]` | `[presenterSessionId, userId]` | `agentPresenterDirectorId`. Index the live grant lookup (`crates/moqui-host/src/presenter/direct.rs:110–118`). | A host naming a director again after a revoke creates a second row (`direct.rs:216-222`); the revoke sets `thruDate` (`direct.rs:238-247`). |

Use a separate period for every renewed caller-id grant (`Voice.js:1492`). Preserve an active phone/user
lookup and serialize concurrent grants. For a director, lock the presentation, end a grant by id and create
another on regrant. Keep each grantor and interval. Verify grant, revocation and regrant within one session.
`PhoneNumberUser` has no "who granted" field; add `grantedByUserId` with the change.

`ChatRoomMember [chatRoomId, chatActorId]` supports one current membership with `joinedDate` and
`leftDate` as fields. A member who comes back is the same row with `leftDate` cleared and `joinedDate` set again
(`service/org/moqui/chat/ChatServices.xml:2163`, `ChatInvites.js:365`, `XmppFederation.js:201`). The earlier period is
not lost: each join and leave is a `CetMembership` event of the room's timeline (`ChatEntities.xml:209`, the
description). Nothing reads a member row as of a past time; `joinedDate` only orders lists (`ChatServices.xml:1560`,
`:2251`, `ChatBridgeServices.xml:1327`).

Dated rows that already have a sequenced id and need nothing: `ChatRoomBridge` (`fromDate`, `thruDate`), `ChatAddress`
(`linkedDate`, `thruDate`), `LocationShareAudience [locationShareId, audienceSeqId]` (`fromDate`, `revokedDate`),
`AgentMemory`, `LocationShare`. `AgentProjectMember [projectId, userId]` with dates as fields is unbuilt (2.4).

### 2.2 Events keyed by their time

| Entity | Key now | Finding | Proposal |
|---|---|---|---|
| `LocationTrailPoint` (`MapLocationEntities.xml:197`) | `[locationShareId, observedDate]` | Two points can share a time, and the code relies on the key to make that one row: a position is written with `createOrUpdate()` on the share and the device's observed time (`service/org/moqui/maps/LocationShares.js:981-989`); an approximate share rounds the time to the minute (`:907`), and a position at or before the latest is refused (`:1087`). Nothing refers to a row; rows are read by `receivedDate` in pages (`:1511-1520`) and deleted by share (`:1537`, `:1635`). The time is a JavaScript `Date`, whole milliseconds, on every database. | Keep the key: a sample of a time series, where the time is what the row is, the class the plan calls "a period that is the identity". A sequenced id would need a unique index on the same two columns and a find before each write to do what the key does now. **The user decides** (it is one of the two new entities in the plan's "event keyed by its time" list). |

`AgentRunEvent [runId, eventSeq]`, `ChatEvent [chatRoomId, eventSeq]`, `ChatRoomChange`, `ChatUserChange` and
`ChatToDevice [userId, deviceId, streamPos]` are events keyed by a counter, not a time: sound.

### 2.3 A match dimension, a type or an order in the key (K2)

| Entity | Key | One row per value a rule? | Proposal |
|---|---|---|---|
| `LlmUsageDaily` | `[userId, usageDate, modelId, source]` | `usage.rs:560–605,1024–1036` rebuilds the day and sums a user's date range. | Decided (R31): `llmUsageDailyId`, the old key as fields, and the three dimensions of harness usage. See "One usage table" below. |
| `AgentHarnessUsageDaily` (agent-code) | `[usageDate, hostInstanceId, driverEnumId, model, accountKey]` | No code. | Does not come back (R31): its rows are `LlmUsageDaily`'s. |
| `SmsSendCount`, `ChatBridgeMediaDay`, `MapProviderDayCount` | `[key, day]` | Yes: the row is the count of one key on one day, and it is the row the limit locks. | [3.7](#37-queues-locks-counters-tokens-consent-m7-m8-m9). |
| `AgentToolPolicy` | `[agentId, sequenceNum]` | Evaluation depends on rule order. | Give each rule a sequenced id and preserve unique `(agentId, sequenceNum)`. Reorder in one transaction without passing through a duplicate: the unique index is checked at each statement, so two updates that swap two positions fail at the first. Move the changed rows to free numbers past the last one, then to their places. Check the winning rule before and after a swap. Built (December 15): `agentToolPolicyId` with `AGENT_TOOL_POLICY_SEQ` unique on `(agentId, sequenceNum)`; `AgentAdminServices.store#AgentToolPolicy` and `reorder#AgentToolPolicies` (a changed place another rule holds trades the two). An approval's `policy` text still names the agent and the place (`AgentToolPolicy agent#seq`). The dev agent's seeded rules are `seed-initial` (`dev-aide/data/DevAideAgentPolicyData.xml`), so a reload of the seed leaves an admin's order alone. |
| `AgentUserWithhold` (`AgentEntities.xml:705`) | `[userId, withholdTypeEnumId, withholdId]` | Yes: a set of things a user turned off. | Keep. |
| `LlmModelCapability [modelId, capability]`, `LlmLocalModelSpeed [localModelId, device]`, `AgentSkillPin [agentId, skillName]`, `AgentMcpServerTool [mcpServerId, toolName]`, `IvrOption [ivrMenuId, digits]`, `CallerListEntry [callerListId, phoneNumber]`, `RingGroupMember`, `CallQueueAgent`, `MapProfileLayer`, `OvertureRegionTheme` | owner and a code or member | Yes for each: one verdict per capability, one option per key press, one entry per number or prefix. | Keep. `CallerListEntry.phoneNumber` holds a prefix pattern (`+1555*`) as well as a number: rename `numberPattern`, since `phoneNumber` elsewhere is `PhoneNumber`'s key. How `store#IvrMenu` rewrites options whose digits change was not checked. |
| `SipDeviceVerifier [sipDeviceId, algorithm, realm]` (`VoiceEntities.xml:352`) | | Yes, and the protocol's: one HA1 per algorithm and realm (RFC 7616). | Keep. |
| `AgentScreenDomain [screenPath, domain]` (`AgentEntities.xml:151`) | a path prefix in the key (K4) | Configuration by path, 4 seed rows, cached. A screen moved is a row rewritten. | Keep (the same case as `ScreenPathAlias`, the core read's). |

**One usage table (R31).** `LlmUsageDaily` takes the usage that a coding harness reports, so it gets these before 0.1.0:

| Field | |
|---|---|
| `llmUsageDailyId` | The key. |
| `usageKey` (`text-medium`), unique | A hash of the day and every dimension, an empty one included. A unique index over the dimensions themselves would let two rows through, since an empty value is not equal to another in an index. |
| `userId`, `usageDate`, `modelId`, `callSourceCode` (now `source`) | The old key, as fields. Indexes on the day, and on the user and the day. |
| `driverEnumId`, `hostInstanceId`, `accountKey` | Empty for the server's own calls. Nothing writes them until agent-code does: an exception to M11, taken because the row's owner has to be known to every member from the first release. |
| `modelName` | What a harness calls a model that has no `LlmModel`. |

Two pieces of code read the table as their own and have to change with it:

- **The rollup deletes the whole day** and writes it again (`usage.rs:579-583`). It would delete harness rows, which it
  cannot make again. It touches only rows with no `driverEnumId`, updates by `usageKey`, and deletes those of its own
  that no longer have calls. This must be in 0.1.0: an older member's rollup would otherwise delete them during an
  upgrade.
- **Quotas add up every row of a user** where the limit counts all sources (`month_before`, `usage.rs:1017-1036`). A
  harness spends on an account of its own, not through the server, so its rows do not count against a quota. A harness
  that calls through the gateway is already in `LlmCall`: its native history is then not counted a second time in a
  total.

`LlmUsageSummary`, the usage screen and `AgentAdminServices.xml` show the two kinds apart. The cost fields that only a
harness has (`costSourceEnumId`, `premiumCost`, `otherCost`, `sourceStatus`) can be added with its code.

### 2.4 agent-code: what is built (Q6)

Searched: each of the 56 names as a word in `crates/`, `runtime/components/base`, `runtime/components/addon`,
`runtime/components/test` and `docs/`, the two definition files left out; then each extension field as a string in
`crates/moqui-code/src` and in the other crates. The component has four service files, two data files and one spec;
its code is `crates/moqui-code` (4,257 lines), which is phase P0 and part of P1 of `plans/agent-code/16-Phases.md:25`.

| State | Entities | Evidence |
|---|---|---|
| Written and read (7) | `AgentCodeCommand` | The receipt of a command, keyed by the client's `commandId`: `crates/moqui-code/src/command/mod.rs:38`, read `:210-212`, written `:338-355`, cleaned `:374`. |
| | `AgentCodeChange` | The shell stream's feed: `change.rs:40`, appended `:103-122` with `changeSeq` from the entity's sequence (`:104`), read `:136`, `:180`. |
| | `AgentCodeEffect` | The effect queue: `effect.rs:39`, queued `:103-110`, claimed `:141-188`, cleaned `:275`; its two jobs are in `agent-code/data/AgentCodeSecurityData.xml:44-47`. |
| | `AgentCodeSetting`, `AgentCodePolicy` | `settings.rs:35-36`, read `:177`, `:183`, `:190`, written `:222`, `:239`; the environment id `environment.rs:83-102`. |
| | `AgentConversationUser`, `AgentConversationTag` | `shell.rs:30-31`, `:154-161`, `:184`; `command/thread.rs:119-131`, `:311-314`, `:398-554` (settle, snooze, pin, unread, notify), `:506-518` (tags). |
| Checked for existence only (1) | `AgentProject` | `command/thread.rs:259-265` refuses a thread that names a project that is not there. Nothing creates a project, so `AgentConversation.projectId` and `AgentCodeChange.projectId` are always empty. |
| Named only in the mesh admin guard list (4) | `ClientPairingCode`, `AgentGuestShare`, `AgentProjectScript`, `AgentWebhook` | `crates/moqui-core/src/service/mesh_admin.rs:1665`, `:1681`, `:1745`, `:1746` (and `AgentCodePolicy` at `:1744`); one test names `AgentGuestShare` (`mesh_admin_tests.rs:670`). No reader or writer. |
| Only defined (44) | `AgentProjectFolder`, `AgentProjectSetting`, `AgentProjectMember`, `AgentProjectTracker`, `AgentWorkRoot`, `AgentCodeLaunch`, `AgentProviderInstance`, `AgentProviderInstanceEnv`, `AgentProviderAccount`, `AgentProviderInstall`, `AgentHarnessManifest`, `AgentAcpRegistryEntry`, `AgentUsageLimitSource`, `AgentHarnessSession`, `AgentHarnessThread`, `AgentRunAttempt`, `AgentContextTransfer`, `AgentDelegatedTask`, `AgentConversationLink`, `AgentPrWatch`, `AgentCheckpoint`, `AgentFileChange`, `AgentReviewFile`, `AgentReviewGuide`, `AgentWebhookDelivery`, `AgentWebhookDedupe`, `AgentPreviewTab`, `AgentBrowserProfile`, `AgentPreviewRecording`, `AgentDeviceHost`, `AgentDeviceSession`, `AgentSecretSource`, `AgentSecretRequest`, `AgentGuestMessage`, `AgentVoiceModel`, `AgentHarnessUsageDaily`, `AgentModelPriceOverride`, `AgentCodeHostAccount`, `AgentEnvironmentLink`, `AgentLinkedThreadCache`, `AgentSshHost`, `AgentCodeCleanupRun`, `AgentMcpSessionKey`, `AgentCodeAccessLog` | No name in any source. |

So 49 definitions leave (48 and `AgentProject`, whose one check goes with it or stays as a refusal of any
`projectId`), and 7 stay.

**Built (December 15).** 47 definitions moved to `plans/agent-code/AgentCodeEntities.design.xml` (not loaded), with
`AgentProject`, whose check now refuses any `projectId`; `AgentHarnessUsageDaily` was gone already (R31).
`ClientPairingCode` moved into the framework's `EdgeEntities.xml` beside `EdgePairingCode`. `AgentCodeSetting` and
`AgentCodePolicy` became `InstancePreference` rows (3.4). `AgentCodeEntities.xml` keeps the five with code
(`AgentConversationUser`, `AgentCodeCommand`, `AgentCodeChange`, `AgentCodeEffect`, `AgentConversationTag`), and
`AgentCodeExtensions.xml` the fields of `AgentConversation` with code; the 78 other extension fields are in the design file
(82 at the move; the four mode fields of `AgentRun` and `AgentTrigger` are the framework's since Assist's modes),
and so are `AgentApproval`'s nine skill-change fields, as the extension `AgentSkillChangeApproval [approvalId]` they
return as. `AgentGuestShare`, `AgentProjectScript` and `AgentWebhook` left the mesh guard list with them (the lint refuses a
guarded name with no entity); the design file says they go back on it when they return. The enumerations of `data/AgentCodeTypeData.xml` were not sorted.

**The extension fields** (`agent-code/entity/AgentCodeExtensions.xml`, 98 fields on 11 entities, since B12 removed the
seven of `TerminalSession`):

| Entity | Fields added | With code | Without |
|---|---|---|---|
| `AgentConversation` | 27 (37 to 64) | 14 written: `engineEnumId`, `projectId`, `branch`, `providerInstanceId`, `harnessModel`, `reasoningLevel`, `modelOptionsJson` (`command/thread.rs:211-222`), `runtimeModeEnumId`, `interactionModeEnumId`, `titleSourceEnumId`, `creationSourceEnumId` (`:265-306`), `autoSettleDisabled` (`:432`), `archivedDate` (`:326`, `:333`), `deletedDate` (`:355`). 2 only read: `workRootId`, `parentConversationId` (`shell.rs:141-142`). | 11: `harnessThreadId`, `rootConversationId`, `relationEnumId`, `forkPointJson`, `delegatedFromRunId`, `delegatedFromToolCallId`, `createdByKindEnumId`, `linkId`, `remoteConversationId`, `streamingModeEnumId`, `hostInstanceId` |
| `AgentRun` | 23 (50 to 73) | none | all 23 |
| `AgentTrigger` | 19 (23 to 42) | none: `crates/moqui-llm/src/trigger.rs` and the trigger screens name none of them | all 19, `runCount`, `nextRunDate` and `lastRunStatusEnumId` among them |
| `AgentToolCall` 8, `AgentMessage` 4, `AgentApproval` 4, `AgentQuestion` 4, `AgentMessagePart` 2, `AgentArtifact` 1, `LlmModel` 3, `WebPushSubscription` 3 | 29 | none | all 29 |

- **No built entity has a relationship to an unbuilt one**, because neither file has a `relationship` or an `index`
  element at all. The links are bare id fields: `AgentConversation.projectId`, `workRootId`, `providerInstanceId`,
  `harnessThreadId`, `linkId`; `AgentCodeChange.projectId`. When the definitions return they come with relationships
  and indexes (`AgentConversationUser` is read by `userId`, `AgentCodeEffect` by `statusId`: `thread.rs:442`,
  `effect.rs:143-151`, both without an index today).
- **Where the unbuilt definitions go.** `plans/agent-code/01-Data-Mapping.md` already lists every entity with its key
  and fields (section 9.1 at `:283`, section 10 at `:291`, section 11 at `:352`), without types. So the XML moves, not
  only the names: one file beside the design (`plans/agent-code/AgentCodeEntities.design.xml`, not loaded) keeps the
  types the table lacks. The 82 extension fields move with it; `AgentCodeExtensions.xml` keeps the 16 fields of
  `AgentConversation`. `TerminalSession` defines its thread fields itself (B12).
- **`AgentTrigger`'s extension repeats the base's running state**: `runCount`, `nextRunDate` and
  `lastRunStatusEnumId` beside the base's `lastRunDate`, `failureCount` and `breakerState`. When built they go in the
  state extension of [2.5](#25-wide-entities-and-extensions-k5-d4), not on the cached trigger.
- **The built seven against the rules:** `AgentCodeEffect` already uses the Q8 set but for `lastErrorText`
  (`effect.rs:206`); `AgentCodeSetting` and `AgentCodePolicy` are what M4 turns into `InstancePreference` rows (3.4);
  `AgentConversationTag [conversationId, tag]` is one of M9's six tag models; `AgentCodeChange [changeSeq]` is keyed by
  a number from the entity's sequence bank (`change.rs:104`), whose order need not be commit order across cluster
  members, while the stream reads by `changeSeq >` a floor (`change.rs:180`). Whether the reader allows for a row
  that commits late was not checked; if not, it is a fault in behavior to file, not a model change.

### 2.5 Wide entities and extensions (K5, D4)

Three reasons to move a group off a row, in this domain: it is a feature's facts (K5); it is running state on a row
whose other fields are configuration (D4), which here costs a cache entry (`cache="true"`) and crosses a security
line, since the mesh admin guard refuses every write of an entity of `use="configuration"`
(`crates/moqui-core/src/service/mesh_admin.rs:1595-1621`, for a command that came over a mesh), so `use` must mean
the whole row; or it has no code. The audit-noise reason of D4 is weak here: only 24 fields of the domain are
audited.

| Entity | Groups | Proposal |
|---|---|---|
| `AgentRun` (73; `AgentEntities.xml:233`) | Identity and origin 13 (`conversationId` to `clientRequestId`); state and pause 5; lease 4 (`leaseOwner`, `leaseExpireDate`, `leaseGeneration`, `attempt`); counters and usage 7 (`lastEventSeq`, `stepCount`, `toolCallCount`, the tokens, `cost`); limits 5 (`max*`); settings copied at start 3; times 5; result 3; Constitution 4; agent-code 23 with no code. | Keep as one row: a run is rewritten by its one worker under its lease, never cached, and every group is read by the loop (`crates/moqui-llm/src/run/mod.rs`, `run/step.rs`). The 23 leave with Q6; when the harness is built they are `AgentHarnessRun [runId]`, not columns. The four Constitution fields could be `AgentRunConstitution [runId]` but are set once and read with the run: keep. |
| `AgentConversation` (64; `:159`) | Surface services 4 (`startServiceName` and three more, with defaults); identity and description 13; head 4 (`activeRunId`, `lastMessageSeq`, `lastMessageDate`, `statusId`); frozen prompt prefix 9 (`systemText`, `constitutionKey`, `toolsHash`, `toolsWithheld`, `promptVariant`, `skillCatalog`, `modelId`, `constitutionDomains`, `contextVersion`); compaction 3; record link 2; screen state and the memory gate 2; agent-code 27. | The 16 agent-code fields with code describe a coding thread: `AgentCodeThread [conversationId]` (engine, project, branch, provider, model, modes, title source, archive and delete dates), which is the plan's best pattern and lets `moqui.agent` stay free of the component. The principle in `plans/agent-code/README.md` ("extend the agent entities, do not fork them") says the opposite, so **the user decides**. The frozen prefix is rewritten rarely and read each step: keep. |
| `AgentTrigger` (42; `:734`; `cache="true"`, `use="configuration"`) | Definition 15 and `paused`, an admin's switch; running state 6: `failureCount`, `breakerState`, `breakerOpenedDate`, `lastFailureText`, `lastRunId`, `lastRunDate`; agent-code 19 with no code. | `AgentTriggerState [triggerId]` for the six: every fire writes `lastRunId` and `lastRunDate` (`crates/moqui-llm/src/trigger.rs:652-659`), a failure writes four (`:941-946`), a reset three (`:234-235`, `:374-376`). Each drops the cached trigger. Built (December 15): `AgentTriggerState [triggerId]` with `failureCount`, `breakerStateCode`, `breakerOpenedDate`, `lastError`, `lastRunId`, `lastRunDate`, written under the trigger row's lock (not written); `AgentTriggerAndState` for the list. |
| `AgentDefinition` (35; `:28`; cached) | Identity and instructions 5; who it runs as 4; model 4; limits 5 and session caps 4; scope lists 6 (`surfaces`, `requireSkill`, `canvasDialects`, `constitutionDomains`, `allowedWorkers`, `startPath`); exposure 3 (`exposeA2a`, `exposeMcp`, `a2aSkillsJson`); flags 4. | Keep: all configuration, no running state. The lists are 6.2. |
| `AgentApproval` (35; `:465`) | Request 16; decision 5; result 1; a skill change's approval 9 (`skillId`, `baseVersionNum`, `resultVersionNum`, `candidateExperimentId`, `passRateBefore`, `passRateAfter`, `brokenCount`, `estimatedCost`, `revertedDate`); agent-code 4. | The nine have no code: no source names `candidateExperimentId`, `passRateBefore`, `baseVersionNum` or `resultVersionNum`, and `revertedDate` appears only in a comment (`crates/moqui-llm/src/approval/mod.rs:78`). They leave until built (M11 applies in the framework too) and return as `AgentSkillChangeApproval [approvalId]`. See 3.5. |
| `LlmModel` (35; `LlmEntities.xml:57`; cached) | Identity 4; size and price 7; how it is driven 16; agent-code 3 with no code. | Keep: configuration. `lastUpdatedByUserId` goes (D6). |
| `MeshRadio` (58; `ChatEntities.xml:1135`, extended four times at `:1397`, `:1476`, `:1524`, `:1535`) | Settings an admin stores 20 (connection 4, radio 7, `strangersEnabled`, `trustNetwork`, `airtimeBudgetPct`, `airtimeWindowMinutes`, `queueCap`, `clockAnyway`, and `regionName`, `presetName`, `directTextMax`, which may be the radio's report: not checked); what the driver reports 26 (`statusId`, the `last*` and `heard*` fields, `batteryMv`, the `airtime*` readings, `queueDepth`, `droppedCount`, `unackedCount`, `queueOldestDate`, `limitedDate`, `downSinceDate`, `helperFound`, `helperVersion`, `firmwareVersion`, `channelUtilPct`, `airUtilTxPct`, `advertLatitude`, `advertLongitude`); a request and its answer 4 (`testRequestJson`, `testResultText`, `keyRequestJson`, `keyResultText`); key custody 4 (`keySealed`, `keyPublicKey`, `keyKeptDate`, `keyGivenDate`, audited). | `MeshRadioState [meshRadioId]` for the 26 and the 4 request fields; `MeshRadio` keeps settings and the key. The state half is then one of 2.6's tables. `MeshRadio` is also in the mesh guard list (`mesh_admin.rs:1655`): a guarded entity the driver rewrites each frame is the same contradiction as running state on a configuration entity. **Built** (December 15): `MeshRadioState` with the 24 reported fields (`lastErrorText` as `lastError`) and the test request and result, read with the radio through `MeshRadioAndState`; the driver's `update_radio` writes it, and the radio's row only for what the radio says of itself at a connect (`publicKey`, `radioName`, the preset) when that changed. The custody results (`keyResultText`, `keySealed`, `keyKeptDate`; `custody.rs`) stay on `MeshRadio`: they are written in one statement with the custody they report and cleared atomically with `keySealed`, which a split across two rows could not do. `advertLatitude` and `advertLongitude` stay: an administrator sets them (`set#RadioPosition`) and the driver only reads them. `keyRequestJson` and `keyResultText` stay with the key custody: the driver clears the request in the same statement that writes the kept key, under a compare on the request, so a `forget#RadioKey` meanwhile is not undone. The state is guarded over a mesh as the radio is (`GUARDED_ENTITIES`): the guard refuses a mesh command's writes, never the driver's. |
| `MapLayer` (39; `MapEntities.xml:121`; cached, configuration) | Definition 22; the registered source's revision 8 (`sourceEdition`, `sourceRevision`, `sourceTag`, `sourceSize`, `sourceVersionName`, `sourceAddressKind`, `sourceModifiedDate`, `sourceRegisteredDate`); OGC 6 (`ogc*`); raster 1; access 2. | `MapLayerSource [layerId]` for the eight, written when a file is registered or changes, not by an admin's edit. The OGC six stay (definition). **Built** (December 15), read through `MapLayerAndSource`; a registration writes the layer's own fields only where they changed. |
| `MapOverlay` (30; `MapEntities.xml:310`) | The file 18; the tiles job and its archive 12 (`tiles*`). | `MapOverlayTiles [overlayId]` for the twelve: `tilesStatus` is a lifecycle in a bare string, `tilesProgress` is rewritten during the run. **Built** (December 15): `statusId` (`MapOverlayTiles`: `MotPending` to `MotReady`, `MotFailed`, `MotCancelled`, with its flow) for `tilesStatus`, the other eleven by their names; the services keep `tilesStatus` codes in their answers. Read through `MapOverlayAndTiles`. |
| `OvertureImport` (36; `MapOvertureEntities.xml:76`) | A run's record: counts 7, results 5, the archive 8, control and outcome 9, times 4. | Keep: a run row written by its job, not cached. M8's `EtlRun` does not fit (regions, themes, an activation step). |
| `ChatRoom` (33; `ChatEntities.xml:31`) | Definition 15; head 10 (`lastEventSeq`, `lastChangeSeq`, `lastChangeDate`, `purgedChangeSeq`, `lastEventDate`, the five `lastMessage*`); switches 8. | Keep: the head is D4's second kind, a running value kept in the writer's transaction under the room's row lock (2.7). |
| `VoicePolicy` (27; `VoiceEntities.xml:165`, extended at `:835`) | One row, `voicePolicyId` `DEFAULT` (`service/org/moqui/call/Voice.js:117`, `:1626-1632`): calls 13, texts 13. | Keep the key (an id, so a second policy by trunk or group is a field added). Split not needed. |

**Other running state on a configuration row** (D4), each proposed for a state extension keyed by the same key, or
for the counter of 3.7:

| Entity (use, cache) | Fields | Written |
|---|---|---|
| `SmsSpamRule` (configuration) | `hitCount`, `notSpamCount`, `spamCount`, `lastHitDate` | Each judged text: `service/org/moqui/call/SmsSpam.js:362-371`. |
| `RingGroup` (configuration) | `lastMemberUserId`, `lastRungDate` | Each call to a round-robin group: `CallHandling.js:568`. |
| `CallQueue` (configuration) | `lastAgentUserId` | Each offer: `CallQueues.js:165`. |
| `SipDevice` (configuration) | `lastSeenDate`, `edgeDigestDate` | A registration: `SipDevices.js:379`. |
| `VoiceTrunk` (configuration) | `statusId`, `lastErrorText`, `lastStatusDate`, `alertedDate` | The trunk's registration state: `Voice.js:1035`. |
| `AgentScorerAttach` (configuration) | `lastScoredDate` | Each scoring pass: `service/org/moqui/agent/AgentEval.js:200`. Built (December 15): `AgentScorerAttachState [attachId]`, made by `attach#Scorer` for an agent's attach. |
| `GeoDataSet` (configuration, cached) | `removingStamp`, `removingCountryGeoId` | While a removal runs (`MapEntities.xml:510`). Built (December 15): `GeoDataSetState [dataSetId]`, `removingDate` and `removingCountryGeoId`. |
| `AgentSkill` | `useCount`, `successCount`, `lastUsedDate` | Each load of a skill: `crates/moqui-llm/src/skills/uses.rs:155-156`. The body and `versionNum` on the same row are what an approval binds to. |
| `AgentLesson`, `AgentMemory` | `useCount`; `lastUsedDate` | Writers not found for either field in `crates/moqui-llm/src` beyond the create (`AgentMemory.lastUsedDate`, `AgentLesson.useCount`): not checked further. |
| `LlmApiClient`, `AgentMcpOAuthClient`, `AgentMcpOAuthGrant`, `XmppFastToken`, `ChatInviteLink`, `CallLink`, `ChatDevice`, `MapPackage` | `lastUsedDate`, `useCount`, `lastSeenDate`, `lastCount`, `lastDownloadDate` | The grant's is throttled (`crates/moqui-llm/src/mcp/oauth/mod.rs:382-386`); the others on each use (`oauth/token.rs:243`, `:355`, `:455`; `service/org/moqui/call/Calls.js:2238`; `chat/ChatKeys.js:458`, `:680`; `maps/MapPackages.js:1526`). None is cached or audited. Keep on the row, except where the row is a credential a guard protects: `XmppFastToken`, `ChatDevice`, `LlmApiClient`, `AgentMcpOAuthClient` and `AgentMcpOAuthGrant` are in `GUARDED_ENTITIES` (`mesh_admin.rs:1670-1679`), so a use stamp written under a mesh command's mark is refused unless the write is one the framework exempts by name (`FrameworkWrites`, `:1767-1770`). One rule for all of them is the core read's call (it has the same case in `UserLoginKey`). |
| `LocationShareAudience` (audited fields) | `failedTries`, `lastViewedDate`, `viewMinuteDate`, `viewMinuteCount` | A guest link's attempt and view counters on the audience row: the counter of 3.7. |

Built (December 15) for the five of calls and texts: `SmsSpamRuleState [smsSpamRuleId]`, `RingGroupState [ringGroupId]`,
`CallQueueState [callQueueId]`, `SipDeviceState [sipDeviceId]` and `VoiceTrunkState [voiceTrunkId]` (`statusId`,
`lastError`, `lastStatusDate`, `alertedDate`; a guarded entity like its trunk, `sensitive.rs`). The configuration row is
locked, not written, while its state is kept, so a judged text, a call, an offer, a registration or an engine's report
no longer changes the row, its revision or (for a trunk) its replicated copy.

### 2.6 State tables: a class the plan lacks

Tables that hold only what a server or a cluster is doing now. A row is made again by the running system and nothing
durable refers to it by key. They take the mark `runtime` (R19, F11), which exempts them from the migration and from
nothing else: in a rolling upgrade members on two versions share these tables, so their keys and types follow section
2's rule, and no release empties them at startup. `use="nontransactional"` cannot be the mark: it also covers durable
rows (drives, shares, git repositories: `crates/moqui-core/src/service/mesh_admin.rs:1685-1694`).

Mark `runtime`: the three node tables, `SipRegistration`, `CallConnection`, `CallAssistNamed`, `LlmQuotaReservation`,
`ChatCommandMore`, `ChatComposerSuggestion`, `ChatLinkPreview`, `LocationLatest` and `LocationXmppLatest`.
`CallIvrState` and `CallRoute` only if nothing reads them after the call. No mark: `CallQueueEntry`, `CallQueueAgent`,
`ChatExpirySession` and `UserStatus`, for the reasons in the table. `rebuilt`: the two Overture tables below, not
`LlmUsageDaily`, whose source rows are not kept for ever.

| Entity | Key | What it holds | Remade by |
|---|---|---|---|
| `CallMediaNode` (`CallEntities.xml:361`), `SipNode` (`VoiceEntities.xml:212`), `BrowserWorker` (`AgentEntities.xml:1030`) | `instanceId` or `workerId`, text | A node that is up: addresses, a heartbeat, `draining`. | The node, every 20 seconds (the descriptions). |
| `SipRegistration` (`VoiceEntities.xml:364`) | `sipRegistrationId` | A phone's binding at one node, with the protocol's `expiresDate` (RFC 3261 Expires: leave the name). | The phone's next REGISTER. |
| `CallConnection` (`CallEntities.xml:237`) | `callConnectionId` | A leg's signaling socket and its generation. | The client's reconnect. |
| `CallAssistNamed` (`CallEntities.xml:696`), `CallIvrState` (`VoiceEntities.xml:662`), `CallRoute` (`VoiceEntities.xml:582`) | `callSessionId` (and leg) | Where a live call is in its menu, plan or assist window. | Only while the call lasts; a call in progress at an upgrade is lost with its node anyway. `CallRoute.planJson` and `CallIvrState.pathText` are also read for history: keep those two out of the class if support needs them after the call (not checked). |
| `CallQueueEntry` (`VoiceEntities.xml:729`), `CallQueueAgent` | | A waiting call; an agent's sign-in state. | Not in the class: `CallQueueEntry` keeps the outcome (answered, abandoned) for reports, `CallQueueAgent` is membership. |
| `LlmQuotaReservation` (`LlmEntities.xml:274`) | `reservationId` | What an admitted call may still use; deleted when its `LlmCall` is written or at `expiresDate` (`crates/moqui-llm/src/usage.rs:1174-1178`). | The next admission. |
| `ChatCommandMore`, `ChatComposerSuggestion`, `ChatLinkPreview`, `ChatExpirySession` | | The rest of a cut answer; a room's suggested drafts; a day's link preview cache; a session whose backup is due to go. | Each is a cache or a timer with an expiry. `ChatExpirySession` drives a deletion: keep it out. |
| `LocationLatest`, `LocationXmppLatest` (`MapLocationEntities.xml:161`, `:184`) | `locationShareId` | The last position, replaced by each report (`service/org/moqui/maps/LocationShares.js:965-979`). | The next report. |
| `AgentLinkedThreadCache`, `AgentHarnessSession` (agent-code) | | Unbuilt. | |
| `UserStatus` (`moqui.security`, defined in `ChatEntities.xml:618`) | `userId` | Presence and heartbeat beside a status text the user set. | Half of each: the core read's entity, defined in this domain's file. |

Rebuildable from a source, a neighbouring class: `OverturePlace` and `OvertureAddress` (`MapOvertureEntities.xml:143`,
`:176`) are imported reference data scoped by `overtureImportId`; an import replaces a region's rows and deletes the old
import's (`service/org/moqui/maps/OvertureData.js:120-126`). They can be dropped and imported again from Overture's
release, at the cost of the download. `LlmUsageDaily` is rebuildable from `LlmCall` while those rows are kept (only
their content is cleared: `crates/moqui-llm/src/usage.rs:667-674`). `ChatEventMention`, `ChatEventLink` and
`ChatUserActivity` are derived from events; whether a rebuild exists for them was not checked.

### 2.7 The chat model's keys

- **`eventSeq` is allocated under the room's row lock**, so it is gapless and ordered in a cluster: `append#Event`
  reads `ChatRoom` `forUpdate` (`service/org/moqui/chat/ChatServices.xml:538`), takes `lastEventSeq + 1` (`:541`),
  creates the event and writes the new head (`:559`) in the caller's transaction. A send with a `clientRef` takes the
  same lock first (`:2895`). `ChatUserChange.changeSeq` is allocated the same way on `ChatUserState` (`:1130`).
- **What hangs from `[chatRoomId, eventSeq]`**, all sound natural keys of the form K6 keeps: `ChatEventMention` and
  `ChatCalAnswer` (plus `chatActorId`), `ChatEventLink` (plus `linkSeq`), `ChatPoll` with `ChatPollOption` (plus
  `optionSeq`) and `ChatPollVote` (plus actor and option), `ChatCalEvent`, `ChatLiveShare`, `ChatViewOnceOpen` (plus
  `userId`). `ChatAttachment`, `ChatEventExternal`, `ChatUserActivity`, `ChatScheduledMessage`, `ChatMessageReminder`
  and `PushOutbox` carry the pair as fields under their own id. `ChatCalEvent`, `ChatPoll` and `ChatLiveShare` share
  the key on purpose: extensions of a message.
- **Who is in a room: one id.** `ChatActor [chatActorId]` is the one identity of a participant: a local user (its
  `chatActorId` is the `userId`) or an external one (`chatExternalUserId`, unique: `ChatEntities.xml:650`).
  `ChatExternalUser` is a person on a bridge's network, unique on bridge and their id there (`:814`). `ChatRoomMember`
  and the event's `senderActorId` use the actor; `userId` is repeated beside it for reads by user, with a unique index
  `[chatRoomId, userId]`. That is three ids for a local user on one row (`chatActorId`, `userId`, and they are equal),
  which is sound but should be said in the entity's description as a rule: `userId` is never set for an external
  actor. The other two entities are not identities of a participant: `ChatAddress` is a user's registered radio key
  (`:1189`), and `ChatPerson` with `ChatPersonAddress [ownerUserId, addressKey]` is one user's private merge of
  addresses into people (`ChatPeopleEntities.xml:22`, `:35`), where `addressKey` is a typed string (`user:`, `tel:`,
  `email:`, `ext:`): a reference to any record in one text key. It is a per-user address book key, so leave it.
- **Mixed references to a message.** Most entities point at a message by `chatRoomId` and `eventSeq`;
  `AgentPresenterRequest.chatMessageId` (`AgentEntities.xml:1001`) is a single id of something that has none: not
  checked what it holds.

### 2.8 Keys with free text, and the protocol's keys

| Entity | Key | Whose |
|---|---|---|
| `ChatDevice [userId, deviceId]`, `ChatDeviceKey [userId, deviceId, keyId]`, `ChatCrossSigningKey [userId, keyUsage]`, `ChatKeySignature [targetUserId, targetKeyId, signerUserId, signerKeyId]`, `ChatKeyBackup [userId, version]`, `ChatKeyBackupSession [userId, version, roomId, sessionId]`, `ChatToDevice [userId, deviceId, streamPos]` (`ChatKeyEntities.xml:28-155`) | Matrix's own names and identities (device keys, cross-signing, `room_keys` backup versions, to-device stream). | The protocol's: leave keys and names, `version` and `algorithm` included. `ChatKeyBackupSession.roomId` is the Matrix room id as the browser names it, not `chatRoomId`: say so in a relationship-free description (it does). |
| `XmppRosterItem` and `XmppBlockedJid [userId, jid]`, `XmppPepNode [userId, node]`, `XmppPepItem [userId, node, itemId]`, `XmppRemoteOccupant [chatRoomId, occupantJid]`, `XmppRemoteDomain [remoteDomain]` (`XmppEntities.xml:42-106`) | XMPP's roster, blocking (XEP-0191), PEP and MUC occupants. | The protocol's: leave. |
| `ChatBridgeInbound [chatBridgeId, transactionId]` (`ChatEntities.xml:884`) | The Matrix application service transaction id: the key is what makes a batch sent again a no-op. | The protocol's: leave. |
| `SipDeviceVerifier`, `SipRegistration`, `SipNode` | RFC 3261, 5626, 7616. | The protocol's. |
| `PhoneNumber [phoneNumber]` (`VoiceEntities.xml:62`), with `PhoneNumberFallback` and `SmsSpamNumber` keyed the same | The number in E.164, type `id`. | Natural and stable: a number moved to another trunk changes `voiceTrunkId`, not the key; the format is canonical (`toE164`, `Voice.js:1496`). `PhoneNumberFallback` is an extension (what an edge node does while this node is away). `SmsSpamNumber` is keyed by an *outside* number under the same field name as our own numbers: rename its key `otherNumber`, as `SmsOptOut` names the outside party. The same value is `id` here and `text-short` on `CallLeg`, `CallRoute`, `CallQueueEntry` and `CallerListEntry`: one type, `id`, for a whole number. |
| `SmsSendCount.counterKey`, `LlmQuotaLock.lockKey`, `VoicemailPinFailure.failureKey`, `VoiceAuthFailure.sourceAddress` | A prefix and an id in text (`user:<userId>`, `client:<clientId>`, `room:<chatRoomId>`). | 3.7. `counterKey` is `id-long` since B13, wide enough for a prefix and an id. |
| `LlmModelAlias [alias]`, `AgentToolExposure [toolName]`, `ChatCommand [verb]`, `MapAdapter [adapterKey]`, `MapProjection [projectionId]` (an EPSG code) | A registry by a name the code or a standard owns. | K6: keep. |
| `AgentConstitutionSnapshot [contentHash]`, `ChatLinkPreview [urlHash]`, `MeshAdminLine [lineHash]` | Content addressed. | Keep. |
| `AgentReviewFile [reviewKey, userId, path]`, `AgentFileChange [checkpointId, path]` (agent-code) | A file path in the key (K4). | Unbuilt: fix in the design before they return. |

### 2.9 Key names shared with an unrelated entity (K3)

`moqui.chat` and `moqui.call` name every key for its entity (`chatRoomBridgeId`, `callRecordingSegmentId`). The other
packages do not. Collisions found by key name over the whole model:

| Name | Entities | Proposed |
|---|---|---|
| `runId` | `AgentRun`, `EtlRun`, `ForumJobRun` | `agentRunId`: the name two entities already use for it (`MeshAdminRun [agentRunId]`, `AgentPresenterRequest.agentRunId`). 169 files name `runId`. Built (4A): the key and every child field of the same name (`AgentRunStep`, `AgentRunEvent`, `AgentInput`, `AgentMessage`, `AgentToolCall`, `AgentApproval`, `AgentQuestion`, `AgentHandoff`, `AgentArtifact`, `AgentSkillUse`, `AgentTriggerEvent`, `AgentPushConfig`, `AgentPushDelivery`, `AgentRemoteTask`, `AgentAuditLog`, `AgentExperimentResult`, `AgentScore`, `LlmCall`), and `MeshAdminRun` says it extends the run. Service parameters and answers, the drawer, chat, TUI and A2A wire names, the `/assist/runs/{runId}` routes, screen parameters and the stored `assist.runId` of chat content keep `runId`. `EtlRun` is `etlRunId` ([Content 2.6](Framework-Content.md)). |
| `messageId` | `AgentMessage`, `ClusterMessage` | `agentMessageId` (`ClusterMessage` is `clusterMessageId`). Built (4A), with `AgentMessagePart`; the A2A `messageId` and the drawer's event payloads keep the wire name. |
| `artifactId`, `datasetId` | `AgentArtifact`, `DevArtifact`, `GitRunArtifact`; `AgentDataset`, `BusinessDataset`, `DatasetClass` | `agentArtifactId`, `agentDatasetId`. Built (4A): `AgentArtifactPart`; `AgentDatasetItem`, `AgentExperiment` and `AgentScorerAttach` name `agentDatasetId`. The canvas and plan answers keep `artifactId`, the eval services and screens' parameters `datasetId`. |
| `handoffId`, `deliveryId` | `AgentHandoff`, `SsoHandoff`; `AgentPushDelivery` and seven others | `agentHandoffId`, `agentPushDeliveryId`. Built (4A); the drawer's hand-off answers and events keep `handoffId`. |
| `approvalId` | `AgentApproval`, and the decided `mantle.approval.Approval` ([People 3.5](People.md)) | `agentApprovalId`: Mantle's takes the plain name. Built (4A), with `AgentToolCall`, `AgentHandoff`, `AgentLesson`, `AgentRemoteTask` and `DevAideAudit`; `AgentApproval` now relates its `agentId`, `decisionUserId`, `llmCallId`, `verdictModelId` and `allowsApprovalId` (one-nofk). Parameters, cards, chat confirms and the MCP `_meta` keep `approvalId`. |
| `clientId`, `grantId` | `LlmApiClient`, `AgentMcpOAuthClient`; `AgentMcpOAuthGrant`, `PublicAccessGrant` | `llmApiClientId`, `mcpOAuthClientId`, `mcpOAuthGrantId`. Today `AgentToolCall.clientId` and `LlmCall.clientId` mean the first and `AgentMcpOAuthGrant.clientId` the second. Built (4A): the three keys, and `AgentMcpOAuthGrant.mcpOAuthClientId`. `LlmCall.clientId` and `LlmQuotaReservation.clientId` keep their name: they hold an API client's id or a caller's label (`call-agent:<callSessionId>`, a speech call's purpose), not only a reference; `AgentToolCall.clientId` is unwritten and `AgentConversation.clientId` is a drawer tab. Parameters and answers (`store#LlmApiClient`, the device list's `grantId`) keep their names. |
| `endpointId` | `LlmEndpoint`, `AgentRemoteEndpoint` | `llmEndpointId`, `remoteEndpointId` (`AgentDefinition` already calls it that). Built (4A), with `LlmModel.llmEndpointId` and `LlmCall.llmEndpointId`; `get#EffectiveConfig`'s lists and the services' parameters keep `endpointId`. |
| `reservationId` | `LlmQuotaReservation`, `EventReservation` | `llmQuotaReservationId`. Built (4A). |
| `shareId` | `LocationShare` (with its extensions `LocationLatest`, `LocationXmppLatest`), `ResourceShare`, `AgentGuestShare` | `locationShareId`. 60 files, 975 uses, the most of the maps names. Built (4A): the key of `LocationShare` and of its audience, audience member, latest, XMPP latest and trail point rows, and `ChatLiveShare`'s reference to it. The services' `shareId` parameters, answers and pushes, the topics, the share links and the mobile and XMPP wire names keep `shareId`. |
| `importId`, `themeId`, `profileId`, `projectionId`, `adapterKey` | `OvertureImport` and three importers; `OvertureTheme`, `PublicTheme`; `MapProfile`, `AgentBrowserProfile`; `MapProjection` and two; `MapAdapter`, `ConnectionAdapter` | `overtureImportId`, `overtureThemeId`, `mapProfileId`, `mapProjectionId`, `mapAdapterKey`. Built (4A), with every child field of the same name (`OverturePlace`, `OvertureAddress`, `OvertureRegionTheme`, `OvertureRegion.mapProfileId`, `MapProfileLayer`, `MapSavedView`, `MapPackage`, `MapLayer.mapAdapterKey`); the service parameters and answers, screen parameters and the `m-map` configuration keep the old names. The Mantle importers (`ForumImportRun`, `SmithyImportRun`, `CurrencyRateImport`) keep `importId`. |
| `lockKey` | `CallLimitLock`, `LlmQuotaLock`, `ResourceLock` | Gone with the lock merge (3.7). |
| `triggerId`, `requestId`, `linkId`, `recordingId`, `transferId`, `projectId`, `settingName` | agent-code entities against others | `AgentWebhook [triggerId]` is an extension of `AgentTrigger` (right); the rest are fixed in the design. |

Not yet shared, but the same fault waiting: `callId` (`LlmCall`, in a model with 59 call entities), `modelId`,
`featureId`, `quotaId` (`moqui.llm`); `itemId`, `resultId`, `scoreId`, `scorerId`, `attachId`, `experimentId` (the eval
entities); `inputId`, `questionId`, `memoryId`, `lessonId`, `skillId`, `promptId`, `turnId`, `remoteId`
(`moqui.agent`); `layerId`, `overlayId`, `packageId`, `providerId`, `regionId`, `dataSetId` (`moqui.maps`). Built: the
shared keys above, renamed for their entity, and of `moqui.maps` also `mapPackageDownloadId`, `overturePlaceId`,
`overtureAddressId` and `mapSavedViewId`. The unshared keys listed here collide with nothing now and are free to fix
later, a package at a time when it is next changed. A database made before these renames is cleaned and loaded again
(R28). `conversationId`, `toolCallId` and `mcpServerId` are already specific.
The A2A and MCP wire names (`taskId`, `contextId`, `messageId`) are the protocol's and are mapped at the edge today
(`AgentEntities.xml:159`, `:233`, the descriptions), so a rename does not reach a client.

Generic second parts: `partSeq` (`AgentMessagePart`, `AgentArtifactPart`), `eventSeq` (`ChatEvent` and
`AgentRunEvent`, unrelated), `stepSeq`, `changeSeq` (`ChatRoomChange`, `ChatUserChange`, `AgentCodeChange`),
`ruleSeqId`, `audienceSeqId`, `linkSeq`, `optionSeq`. They are integers named `*Seq` and padded ids named `*SeqId`,
as section 6 asks. `eventSeq` meaning a chat event on 21 entities and a run event on two is the one to watch:
`AgentRemoteTurn.eventSeq` is a chat event, `AgentPushDelivery.eventSeq` a run event. Proposed: `runEventSeq` on the
agent side.

## 3. Merges

### 3.1 Content and 3.2 Notes (M1, M2)

None. `ChatAttachment` is a message's file with media facts of its own, `AgentArtifact` an A2A artifact; no entity
here has the `*Content` shape or is a note.

### 3.3 References to any record (M3)

The framework cannot use `mantle.record.RecordLinkType`, and has two registries of its own for the same purpose.

| Entity | Fields | Points at | Note |
|---|---|---|---|
| `ChatRoom` (`ChatEntities.xml:31`) | `recordEntityName`, `recordId`, both `text-medium`; index on the pair | The record a `CrtRecord` room is bound to | The plan's spelling; `recordId` is `text-medium`, not `id`. |
| `AgentConversation` (`AgentEntities.xml:159`) | `recordEntityName`, `recordId`, both `text-medium`; indexed | The record a conversation was started on | The same. |
| `LocationShare` (`MapLocationEntities.xml:33`) | `recordAdapterKey` (`id`), `recordKey` (`text-medium`), `recordThruDate`; indexed | A record through a registered `MapAdapter [adapterKey]`, whose services resolve the key (`MapEntities.xml:462`) | A third spelling, on purpose: the adapter, not the entity, is the type. Keep, and say in the plan that maps has its own registry. |
| `ChatEvent.contentJson` `records`, `ChatScheduledMessage.recordsJson`, `AgentApproval.recordRefsJson` | `[{entity, id}]` in JSON | Record cards of a message; the records an approval touches | 6.3. |
| `AgentUserWithhold` | `withholdTypeEnumId`, `withholdId` (`id-long`) | A permission, an artifact group, a tool | A typed id of framework things: keep. |
| `PhoneNumber` `routeTypeEnumId`, `routeId`; `IvrOption`, `CallHandlingRule`, `CallTransfer` `targetTypeEnumId`, `targetId`; `RingGroup`, `CallQueue` `fallbackTypeEnumId`, `fallbackId`; `IvrMenu` `invalidTypeEnumId`, `invalidId`, `timeoutTypeEnumId`, `timeoutId`, `closedTypeEnumId`, `closedId` | A type enumeration and an id, the id `id` on `PhoneNumber` and `text-medium` on the others | A user, a ring group, a queue, a menu, a voicemail box or an outside number | One shape under six prefixes, and the prefix says what the pair is for, so keep them; one type (`text-medium`, since a number is a target) for all. |
| `ChatPersonAddress.addressKey`, `SmsSendCount.counterKey` | A prefix and an id in one text field | 2.7, 3.7 | |

No change of spelling is proposed. The open point is for the core read: whether the framework gets a record registry
of its own that `RecordLinkType` extends, so `ChatRoom` and `AgentConversation` name a registered type.

### 3.4 Policies and settings (M4)

| Entity | Key | Against the one form |
|---|---|---|
| `VoicePolicy` | `voicePolicyId`, one row `DEFAULT` | A deployment's typed switches; not dated, no organization (the framework has none). Keep. |
| `VoiceUserSetting [userId]` (`VoiceEntities.xml:147`), `CallHandlingSetting [userId]` (`:560`) | the user | Not one entity: the first is what an administrator allows a user (outbound, international, premium, forwarding, limits), the second what the user chooses (call waiting, mobile, caller id, spam filter). Different writers and different authorization. Rename the first `VoiceUserPermission` so the pair reads as what it is. |
| `LlmQuota` (`LlmEntities.xml:207`) | `quotaId`; `userId` or `userGroupId`, `scope`, `period` as fields | Already the form a rule table should have. `scope` and `period` are codes (6.5). |
| `AgentToolPolicy` | `[agentId, sequenceNum]` | 2.3. |
| `AgentCodeSetting [settingName]`, `AgentCodePolicy [policyKey]` | a name | Built: `InstancePreference` rows `code.server.<name>`, `code.policy.<name>` ([Framework-Core](Framework-Core.md#policies-and-settings-m4)). M4 turns both into `InstancePreference` rows. The code reads them through two functions (`crates/moqui-code/src/settings.rs:177`, `:183`) against a schema file (`agent-code/service/org/moqui/code/settings-schema.json`), so the change is two readers and two writers (`:222`, `:239`). A policy is changed by an admin only and is in the mesh guard list (`mesh_admin.rs:1744`): `InstancePreference` needs no guard by row: it is `use="configuration"`, and the mesh already refuses every write to such an entity. |
| `CommsSchedule` with `CommsScheduleRule` | sequenced; `[commsScheduleId, ruleSeqId]` | 3.7, working hours. |

### 3.5 Approvals and decisions (M5, Q4)

The framework cannot use `mantle.approval`, and these are not the same thing: Mantle's approval is one person
deciding on another's work under a policy; an agent approval is a user consenting to what their own agent is about to
do, where the requester and the approver are the same user by design.

| Entity | Subject | Revision | Outcome | Who, when, why | Self-approval | Extra facts |
|---|---|---|---|---|---|---|
| `AgentApproval` (`AgentEntities.xml:465`) | `runId`, `toolCallId`, `targetKind`, `targetName`; the records in `recordRefsJson` | `argumentsHash`: the canonical hash of the arguments the decision is bound to; `snapshotJson` | `statusId` (a `StatusItem` with a flow, audited) | `decisionUserId`, `decisionDate`, `decisionChannel`, `feedback` (`crates/moqui-llm/src/approval/handoff.rs:315-317`, `mod.rs:618`) | The point of it: only `userId`, the run's user, decides | `argumentsJson`, `previewJson`, `resultJson`, `policy`, `expireDate`; the nine skill fields of 2.5 |
| `AgentQuestion` (`:518`) | `runId`, `toolCallId` | none | `statusId` | `userId`, `answeredDate`, `answerJson` | | A question, not a decision: outside the model. |
| `AgentHandoff` (`:538`) | `runId`, `approvalId`, a screen and a transition | | `statusId`, `outcomeJson` | `userId`, `endedDate` | | A watch on a user's own save: outside. |
| `ChatJoinRequest` (`ChatEntities.xml:520`) | a room and a user | | `statusEnumId` | not read in full: not checked | | A moderator admits a person: an approval in the plain sense, by a room's role, not a policy. Outside. |
| `AgentLesson` | the lesson | | `statusId` | `reviewerUserId`, `reviewedDate` | Not checked | A review column set. |
| `GeoDataSet`, `OvertureTheme` | a license | | | `licenseAckUserId`, `licenseAckDate` (audited) | | An acknowledgement. |

So no merge. What the two models should share is the names, so one screen fragment and one reader's habit serve both:
`AgentApproval.decisionUserId` to `decidedByUserId`, `feedback` to `reason`, `createdDate` to `requestedDate`; the key
to `agentApprovalId` (2.9). `decisionDate`, `expireDate` and `statusId` already match. `argumentsHash` stays (it is not
a record's revision). Mantle's approval of a document an agent prepared then reads `AgentApproval` as the
contributor's consent, not as a decision of its own.

### 3.6 Operation keys (M6)

| Entity | Field, type | Unique index | How a retry is safe |
|---|---|---|---|
| `AgentRun` | `clientRequestId`, `text-medium` (an A2A `messageId`) | `AGENT_RUN_REQUEST [userId, clientRequestId]`, unique | The index (`AgentEntities.xml:233`); found first at `crates/moqui-llm/src/run/mod.rs:593`. Safe. |
| `AgentMessage`, `AgentInput` | `clientMessageId`, `text-medium` | unique `[userId, clientMessageId]` on each | The index. Safe. |
| `AgentCodeCommand` | `commandId`, the primary key | the key | A second create fails (`crates/moqui-code/src/command/mod.rs:355`); the stored receipt is answered (`:210`). Safe. The id is the client's and the key is global, so one user's `commandId` is taken for every user; what the code answers a second user with the same id was not checked. If ids are not globally unique by the wire format's promise, the key is `[userId, commandId]`. |
| `ChatEvent` | `clientRef`, `text-medium` | `CHAT_EVENT_CLIENT_REF [chatRoomId, senderUserId, clientRef]`, not unique | The room's row lock taken before the find (`service/org/moqui/chat/ChatServices.xml:2895-2897`). Safe. The field is also rewritten (a mesh short form replaced by the full one, `:2903-2905`), so a unique index would not hold: leave. |
| `CallSession` | `idempotencyKey`, `text-medium` | `CALL_SESSION_IDEM [startedByUserId, idempotencyKey]` | T8 made the index unique. Preserve one call on concurrent starts. |
| `ChatBridgeDelivery` | `idempotencyKey`, `text-medium` | unique on `[chatRoomId, eventSeq, chatRoomBridgeId]` | The key is sent to the network with every attempt; the row is unique by event and mapping. A different meaning of the same name: this one is ours to the provider. |
| `ChatBridgeInbound` | `transactionId` in the key | the key | 2.8. |
| `ChatToDevice` | `txnId`, `text-medium` | `CHAT_TODEV_TXN`, not unique | Not checked. |
| `ChatRoom` | `directKey`, `text-medium` | `CHAT_ROOM_DIRECT`, not unique | Not an operation key but the same pattern: the direct room of a set of users is found by the key, then created (`ChatServices.xml:1823-1867`); no lock was seen between the two, so two users opening the same direct room at once can make two. A hash alone keeps that race: make `directKeyHash` (6.3) unique, and on a refused insert read the room the other call made. Built (December 15): `directKeyHash` alone (`directKey` is gone), unique; `create#Room` locks the members' accounts in one order before it looks, so a second open finds the first's room, and a writer that does not lock is refused by the index. |

Names: `clientRequestId`, `clientMessageId`, `clientRef`, `commandId`, `idempotencyKey`, `txnId`. Proposed:
`CallSession.idempotencyKey` to `operationKey` (the plan's one name) with the unique index; the client-named ones keep
names that say whose id it is. None of these uses or needs the framework's `OperationResult`: each row is its own
receipt.

### 3.7 Queues, locks, counters, tokens, consent (M7, M8, M9)

**Queues (Q8: one field set, no merge).** The set: `attemptCount`, `nextAttemptDate`, `lastAttemptDate`, `lastError`,
`leaseOwner`, `leaseExpireDate`.

| Entity | Tries | Next try | Last try | Lease | Last error | Claimed how | Renames |
|---|---|---|---|---|---|---|---|
| `PushOutbox` (`ChatEntities.xml:1026`) | `attemptCount` | `nextAttemptDate` | none | `leaseOwner`, `leaseExpiresDate` | `lastErrorText`, `reasonCode` | Row read `for_update`, checked and leased in one new transaction, by one function for this and `ChatPushJob` (`crates/moqui-core/src/service/chat_push.rs:507-522`); result by compare on `attemptCount` (`:1675-1681`). | `leaseExpiresDate`, `lastErrorText` |
| `ChatPushJob` (`:1008`) | `attemptCount` | none: taken as soon as its lease is free | none | `leaseOwner`, `leaseExpiresDate` | `lastErrorText` | The same function. | the same two |
| `ChatBridgeDelivery` (`:929`) | `attemptCount` (and `providerContentTries` for a clean-up of its own) | `nextAttemptDate` | `lastAttemptDate` | `leaseOwner`, `leaseExpiresDate` | `lastErrorText`, `reasonCode` | The same (`chat_bridge.rs:1547-1578`); the comment at `:1547` says why a compare-and-set by `update_all` is not enough. | the same two |
| `AgentPushDelivery` (`AgentEntities.xml:807`) | `attemptCount` | `nextAttemptDate` | `lastAttemptDate` (built, set by the claim) | retry time | `lastError`, `lastStatus` | T9 changed the claim to a locked read and check in its own transaction (`crates/moqui-llm/src/a2a/push.rs`). | Keep that guard. |
| `AgentCodeEffect` | `attemptCount` | `nextAttemptDate` | `lastAttemptDate` (built) | `leaseOwner`, `leaseExpireDate` | `lastError` (built) | Same T9 fix in `crates/moqui-code/src/effect.rs`. | Done (December 15) |
| `ChatScheduledMessage` (`ChatScheduleEntities.xml:26`) | `attemptCount` | `sendDate` (the schedule, not a retry) | none | `leaseDeviceId`, `leaseExpiresDate`: a user's device holding an encrypted draft, not a node | `failText`, `reasonCode` | Not read. | `leaseExpiresDate`; `failText` to `lastError`. `leaseDeviceId` stays: the owner is a device. |
| `ChatBridgeInbound` (`:884`) | none | none | none | none | in `outcomesJson` | A stored batch with a status; no retry of its own. | none: not a retried queue |
| `ChatMessageReminder` (`ChatScheduleEntities.xml:91`) | none | `remindDate` | | none | `reasonCode` | A timer. | none |
| `AgentWebhookDelivery` (agent-code) | | | | | `errorText` | Unbuilt; an inbound log, not a queue. | in the design |
| `ChatAddress`, `ChatBridge`, `ChatCalEvent`, `LocationShareAudience` | `failureCount`; `calendarSyncTries`; `failedTries` | `nextTryDate`; `retryDate`; `calendarSyncNextDate` | | | `lastErrorText`, `lastErrorDate` | Retry state kept on the row itself. | `nextTryDate` and `retryDate` to `nextAttemptDate`; `calendarSyncTries` to `calendarSyncAttemptCount`; `failedTries` goes to the counter below. |

`lastErrorText` is on 12 entities of the domain (56 files name it): besides the queues, `CallRecording`,
`CallRecordingSegment`, `CallTranscript`, `Voicemail`, `VoiceTrunk`, `ChatBridge`, `MeshRadio`,
`XmppPushRegistration`. One rename, `lastError`, for all. `errorText` on a finished run row (`AgentRun`, `LlmCall`,
`AgentScore`, `CallFileTranscript`, `CallRecordingExport`) is a result, not a retry's last error: it stays.
`lastAttemptDate` is missing on four of the five queues; add it with the rename so the lint has one set.
Built (December 15) for chat and calls: `leaseExpireDate` and `lastError` on the four queues, `lastAttemptDate` added to
`PushOutbox`, `ChatPushJob` and `ChatScheduledMessage` (set at each claim or try), `ChatBridge.nextAttemptDate`,
`ChatCalEvent.calendarSyncAttemptCount`, and `lastError` on every entity of the domain that had `lastErrorText` except
`MeshRadio` and `ChatAddress` (the maps and mesh work).

Keep T9's transactional claims. Distinguish ownership of a lease from an external attempt. Check the
attempt id when recording completion. Exercise an expired worker returning late after another claim and
a lost response after handoff. Reconcile an uncertain outcome before retrying externally.

None of these could be a `ServiceOutbox` row: each is claimed by a specialised sender with its own order (per device,
per mapping with `dependsOnDeliveryId`, per thread) and its own rate limit.

**Locks (Q8: merged into `NamedLock`).** All three are the same mechanism, and it is not a lease:

| Entity | Rows | Claimed | Held until | Expires | Read otherwise | Beyond a key |
|---|---|---|---|---|---|---|
| `CallLimitLock [lockKey]` (`VoiceEntities.xml:200`) | One, `all`, seeded or made on first use | `find … forUpdate(true)` (`service/org/moqui/call/Voice.js:338-345`) before the calls at once and in a day are counted from `CallSession` | The caller's transaction ends | Never: the database releases it | No | `lastLockedDate`, set once at create (`:343`), never updated: dead. |
| `LlmQuotaLock [lockKey]` (`LlmEntities.xml:290`; built: `NamedLock` scope `LlmQuota`, the fence and sim lists by scope) | One per `user:<userId>` and `client:<clientId>`, made on first admission (`crates/moqui-llm/src/usage.rs:1164-1166`), never deleted | `for_update` in a new transaction (`:1167-1172`), after an in-process stripe lock (`:1159`) | That short transaction | Never | No | Nothing. It is named in two hard lists: written under the read-tool fence (`crates/moqui-entity/src/entity/fence.rs:79`) and to the real database in a sim (`entity/cache.rs:377`). |
| `LocationShareOwner [ownerUserId]` (`MapLocationEntities.xml:151`) | One per owner | `OWNER_LOCK`, locked while an owner's shares and audiences change (`service/org/moqui/maps/LocationShares.js:11`, `:515`) | The transaction | Never | No | `createdDate`. Not named `*Lock`, so the first pass did not count it. |

The scopes and callers of every lock are in one table in
[Framework-Core](Framework-Core.md#named-locks-and-leases-m8). What the merge has to carry:
`NamedLock [lockScope, lockKey]` needs to serve a row that is only locked (`holder` and `expireDate` empty, a
`create_if_missing` then `for update`), beside the leases the core read designs it for; and the two lists in
`moqui-entity` must name `NamedLock` rows by scope, not the whole entity, or a read tool under the fence could take
any lock. If the core read's design cannot do that, these three stay as they are: they hold no data and no change to
them will ever be needed.

**Counters (Q8: one bucket counter).**

| Entity | Key | Counts | Window | Claims and reads | Deleted | Beyond key, count, window |
|---|---|---|---|---|---|---|
| `SmsSendCount` (`VoiceEntities.xml:825`) | `[counterKey, dayDate]`, the day as `yyyy-MM-dd` text in UTC (`Sms.js:413-415`) | `sentCount`; keys `user:<id>`, `all`, `system`, `promo:<number>`, `room:<id>`, `lookup`, `roomAdds:<id>` (`Sms.js:542-550`, `SmsSpam.js:202`, `SmsRoom.js:158-168`) | A calendar day | A reserve locks the day's `all`, `system` or `promo` row `forUpdate`, making it at 0 if absent (`Sms.js:519-525`), reads each key (`:418`), then adds (`:552-563`). A text that does not reach the provider is given back: the count goes down (`release#SmsSend`, `countSent` with -1, never below 0). | Never: no delete of old days found in `service/org/moqui/call` | `lastSentDate`; the row is also the lock; a decrement. |
| `ChatBridgeMediaDay` (`ChatEntities.xml:875`) | `[chatBridgeId, dayDate]`, text, UTC | `byteCount` | A day | Read with no lock before a fetch (`crates/moqui-core/src/service/chat_bridge_web.rs:687-697`); added after it in a new transaction under the row's lock, a lost create retried once (`:719-753`). | Never | `lastDate`; a count in bytes (needs a 64-bit count). |
| `MapProviderDayCount` (`MapEntities.xml:110`) | `[providerId, countDate]`, a `date`, UTC | `requestCount` | A day | One step: lock, compare with the provider's `requestsPerDay`, add (`service/org/moqui/maps/MapGeocoders.js:458-473`). | Never (only a test deletes: `test/MapsGeocoder.spec.js:177`) | Nothing. |
| `VoicemailPinFailure` (`VoiceEntities.xml:306`) | `[failureKey]`: a caller's number, or a box number | `failureCount` | From `firstFailureDate`, a rolling window the caller gives | Lock, reset when the window is past, add, set `blockedUntilDate` at the limit (`service/org/moqui/call/Voicemail.js:574-597`). | A job, a day after the last failure (`:865-866`) | `firstFailureDate`, `lastFailureDate`, `blockedUntilDate`. |
| `VoicemailBox.pinFailureCount`, `pinFailureDate`, `pinBlockedUntil` | on the box row | The same thing per box | | `Voicemail.js:599-609` | | The same three facts as columns of a settings row. |
| `VoiceAuthFailure` (`VoiceEntities.xml:187`) | `[sourceAddress]`, with an `edge:` prefix for an edge node's reports | `failureCount` | From `firstFailureDate`, `VoicePolicy.authFailureWindowSeconds` | Lock, reset, add, block at the limit, alert the admins once (`Voice.js:1055-1104`); an edge node's rows are capped per hour by a prefix `like` and a count (`:1070-1071`) and deleted when their block ends (`:1067`). | Edge rows only | `lastUsername`, `alertedDate`, `blockedUntilDate`; listed for an administrator (`:1687-1689`), unblocked by hand (`:1700`), sent to the SIP engine as its block list (`:964`). |
| `LocationShareAudience.failedTries`, `viewMinuteDate`, `viewMinuteCount` | on the audience row | A guest link's wrong secrets; its reads in the current minute | A minute | Not read. | | 2.5. |
| `ChatAddress.failureCount`, `nextTryDate` | on the address row | A radio's failed admin commands, each doubling the wait | | Not read. | | A backoff, not a count in a window. |

Judged against one counter by bucket and window (`AccountAttempt [bucketId]` with `attemptCount` and an expiry, the
core read's):

- The three day counts fit if the counter has: a window that is a calendar day in UTC (the bucket's text can carry
  the day, as `AccountAttempt`'s does, with the expiry the day's end plus a margin, which also gives them the clean-up
  none has today); a count that can go down; a 64-bit count; and a claim that is "lock, compare with a limit, add" in
  one call. Their `lastSentDate` and `lastDate` are read by nothing found and go.
- `VoicemailPinFailure` does not fit: it holds a `blockedUntilDate`, which the counter does not have, and is the same
  block list as `VoiceAuthFailure` without two fields. The three columns on `VoicemailBox` become a row of it, so that
  running state leaves a settings row. The audience's columns stay on their row: its count of wrong secrets has no
  window, and the minute count is read with the row.
- `VoiceAuthFailure` does not fit and stays: it is the SIP block list, with an administrator's list and unblock, an
  alert stamp and the last username. Its fields are already the names the counter should use.
- `ChatAddress`'s backoff stays on its row.
- The day as text against a `date`: with the merge the day is part of the bucket. If the three stay separate,
  `dayDate` (text) becomes a `date` named `countDay`, and `MapProviderDayCount.countDate` the same name.

**Tokens (Q8: one name for the hash and the expiry; entities stay).** [Mechanical.md](Mechanical.md) has the plain
ones (`expiryDate`, `tokenDigest`). Needing judgment:

| Field | Now | Proposal |
|---|---|---|
| `LlmApiClient.loginKey`, `AgentMcpOAuthGrant.loginKey`, `ChatBridge.deviceLoginKey` (`text-medium`) | Each holds the hash a `UserLoginKey` is stored under (`LlmEntities.xml:183`, `AgentEntities.xml:1078`, `ChatEntities.xml:675`): a foreign key to `UserLoginKey.loginKey`, whose own name says "key" for a hash. | Follow the core read's name for `UserLoginKey`'s column; if it becomes `loginKeyHash`, these three follow (agent-code's `AgentMcpSessionKey.loginKeyHash` already does). |
| `CallGuest.credentialExpiry`, `CallConnection.credentialExpiry` | A date-time with no `Date` | `credentialExpireDate` (built) |
| `AgentMcpOAuthGrant.codeExpireDate`, `refreshExpireDate`; `AgentRun.pauseExpireDate`, `leaseExpireDate`; `CallSession.ringExpireDate` | Already the form, prefixed | Keep. |
| `SipRegistration.expiresDate` | The SIP Expires of a binding | Mechanical lists it for `expireDate`; fine, the wire name is mapped in the engine. Built: the engine still sends `expiresDate`, `store#SipRegistration` keeps it as `expireDate`. |
| `LlmLocalModel.scriptSha256` (`id-long`), `MapPackage.sha256`, `GeoDataImport.checksum` | A SHA-256 under three names | `scriptHash` (built, with the services' parameter), `contentHash`, `contentHash` (both built; the package manifest's members keep `sha256`, its file format) |
| `ChatInviteLink.tokenText` (encrypted) beside `tokenHash` | The token kept so a moderator can show the link again | Keep; it is the one token here stored recoverably, and the description says why. |
| `LocationShareAudience.tokenSelector` with `tokenDigest` | A selector and a verifier | `tokenHash` for the second (Mechanical; built); the selector stays. |
| `VoicemailBox.pinHash`, `ChatBridge.inboundTokenHash`, `AgentRemoteTurn.tokenHash`, `XmppUpload.tokenHash`, `CallLink.tokenHash`, `ChatAddressLinkCode.codeHash`, `AgentMcpOAuthGrant.codeHash` and `refreshHash`, `AgentMcpOAuthClient.clientKeyHash` | `*Hash` | Already the form. |

`ChatAddressLinkCode` (a hash, an address, an expiry, a used date) is the only one here that fits M8's simple one-use
token entity; `AgentMcpOAuthGrant`, `CallLink`, `ChatInviteLink`, `XmppFastToken`, `AgentRemoteTurn` and `CallGuest`
have state of their own and stay.

**Shares and members (M8: one field set).** `LocationShareAudience` (`audienceTypeEnumId`, `userId`, `userGroupId`,
`jid`, a link token, `fromDate`, `revokedDate`) is a share's audience with two kinds the set lacks (an XMPP contact, a
guest link) and its own snapshot of group members (`LocationShareAudienceMember`): keep its shape, rename nothing.
`ChatRoomMember`, `RingGroupMember`, `CallQueueAgent` are memberships with a role or a state, not shares.

**Consent and block lists (M9, R11).**

| Entity | Key | What it answers | Read by |
|---|---|---|---|
| `SmsOptOut` (`VoiceEntities.xml:812`) | `[phoneNumber, otherNumber]`: ours and theirs | Whether the person at their number said STOP to our number (`optedOut`, `lastKeyword`, `keywordDate`) | Every send, before the provider: `service/org/moqui/call/Sms.js:504`; a room's text member: `SmsRoom.js:224`, `:466`. Written under a row lock from the provider's keyword: `Sms.js:623-634`. |
| `CallerList` with `CallerListEntry` (`:486`, `:507`) | a user's list; a number or prefix | A user's own blocked callers (`listTypeEnumId` `CltBlocked`) and the lists their handling rules name | Call handling. |
| `SmsSpamRule`, `SmsSpamNumber`, `SmsSpamVote [phoneNumber, userId]` (`:863-909`) | | The deployment's spam filter of inbound texts: rules, a number's verdict and lookup, a user's vote | `SmsSpam.js`. Not consent: a filter of what comes in. |
| `ChatUserBlock [userId, blockedUserId]` (`ChatEntities.xml:459`) | | A local user another user blocked | `chat/ChatBlocks.js`, the push sender (`crates/moqui-core/src/service/chat_push.rs:984`). |
| `XmppBlockedJid [userId, jid]` (`XmppEntities.xml:73`) | | A JID a user blocked from an XMPP client (XEP-0191) | `chat/XmppServices.xml:828-861`, `XmppFederation.js:32`. |

Five lists, four different subjects (an outside number against one of ours; a caller against a user; a local user
against a user; a JID against a user). Only the last two overlapped, and S9 made them one list: a JID of this server's
user is a `ChatUserBlock`, the chat blocks are on the XMPP list, and `XmppBlockedJid` keeps other servers' JIDs only.

**How the SMS opt-out reaches Mantle, and whether the direction is sound.** The framework keeps the wire's own
record and enforces it; Mantle listens and answers:

1. A STOP sets `SmsOptOut.optedOut` in the framework (`Sms.js:623-634`), and every send checks it there
   (`Sms.js:504`), with no Mantle installed.
2. Mantle has an entity rule on the framework's entity: on a create or update with `optedOut` `Y` and the keyword
   `STOP` it calls `mantle.party.MessageSmsServices.note#SmsKeyword` in a new transaction, which withdraws the
   `PcpSms` consent of the party at that number with each organization that owns our number and writes an SMS
   `MessageSuppression`; a failure is logged and the framework's row stands
   (`runtime/components/addon/mr-mantle/entity/SmsOptOut.eecas.xml:20-37`). A START ends neither: new consent needs
   new evidence (the file's comment, `:15-18`).
3. For a promotional text the framework asks whoever is installed: the provider hook `sms-consent`
   (`Sms.js:430-446`, called at `:508-510`), which Mantle answers from `PartyConsent`
   (`mr-mantle/service/mantle/party/MessageSms.js:247`). No answer, or a failed provider, is a refusal.

This is sound, and it is the pattern for R11 on the framework side: the framework's entity is the fact as the network
states it, keyed by what the network knows (two numbers); Mantle's `PartyConsent` and `MessageSuppression` are the
answer in terms of parties and purposes; the dependency runs from Mantle to the framework only (an entity rule one
way, a hook the other). Two gaps to note: a non-promotional text from a user's chat to a number Mantle has suppressed
for another reason (a bounce, a complaint) is sent, because only promotional sends ask the hook; and after a START the
framework sends again while Mantle's suppression stands, which is right for a person's own reply and wrong for a
campaign, and the hook covers the campaign. `SmsOptOut` stays, with its key.

**The two consent pairs.** `CallRecordingConsent` with `CallRecordingConsentHistory` (`CallEntities.xml:563`,
`:603`) and `CallTranscriptConsent` with `CallTranscriptConsentHistory` (`:710`, `:738`) share nine fields
(`callSessionId`, `callParticipantId`, `callLegId`, `noticeDate`, `noticeMethodEnumId`, `ackRequired`, `ackDate`,
`ackMethodEnumId`, `withdrawnDate`) and the history's three, and the code is written twice
(`service/org/moqui/call/CallRecordings.js:219-265`, `CallCaptions.js:540-679`). They differ in the subject (a
`callRecordingId`, deleted with the recording at `CallRecordings.js:790`; a `transcriptStartedDate` and
`keptByUserId`) and in `recordingScope` and `policyRevision`.
Built (December 15): one `CallNoticeConsent` (a notice a leg got and its answer) with `noticeKindEnumId` (`CnkRecording`, `CnkTranscript`)
and the subject fields nullable, and one history. The next notice (captions kept, an assistant listening) is then a
value. Keep history as rows so it can be removed with the recording. Preserve the call notice decision (M8).

**Working hours (M9).** `CommsSchedule` (`VoiceEntities.xml:395`: `name`, `timeZone`, `ownerUserId`) with
`CommsScheduleRule [commsScheduleId, ruleSeqId]` (`:412`: `ruleTypeEnumId`, `dayOfWeek` 1 to 7, `fromTime` and
`thruTime` as `HH:mm`, `onDate` and `thruDate` as `yyyy-MM-dd` text, `repeatYearly`) against Mantle's
`WorkingSchedule` (`scheduleName`, `organizationPartyId`, `timeZone`, `holidayCategoryId`, dated) with
`WorkingScheduleLine` (`isoDay`, `startTime`, `endTime`, `breakMinutes`, dated). The people read found the same and
that they stay apart ([People 3.7](People.md)). What can be made equal at no cost: the field names (`isoDay`,
`startTime`, `endTime` on both), and `CommsScheduleRule.onDate` and `thruDate` as `date` fields named `onDay` and
`thruDay` in place of text. `fromTime` and `thruTime` on a rule read as a row's effective dates, which they are not.

## 4. Parallel legacy and new models (M10)

There is no legacy side inside MR Moqui: every entity here is new. The legacy side is Moqui Java's `moqui.a2a` and
`moqui.llm`, which no longer exist in the model ([section 7](#7-the-migration-map)). Pairs inside the domain that
look parallel and are not:

| Pair | Finding |
|---|---|
| `ChatPushJob` and `PushOutbox` | Two stages of one pipeline: an event to fan out, then one push per device (`ChatEntities.xml:1008`, `:1026`). |
| `PushOutbox` and `AgentPushDelivery` | Device push against A2A webhook callbacks to a client's URL (`AgentPushConfig`). Different receivers. |
| `AgentSkill` body in the row and at `sourceLocation` | One record: a file-sourced skill is synced into the row at startup, by `contentHash` (`AgentEntities.xml:596`, the description; `crates/moqui-llm/src/skills/sync.rs`). |
| `LlmUsageDaily` and `LlmCall` | A roll-up and its source (2.3). |
| `AgentHarnessUsageDaily` and `LlmUsageDaily` | One table (R31, 2.3). |
| `ChatUserBlock` and `XmppBlockedJid` | 3.7: one list since S9. |
| `CallCaptionsNotice` and the two consent pairs | Not read against each other: not checked. |

## 5. Unused entities

The first pass's two framework candidates (`UomGroupMember`, `EntitySyncRemove`) are the core read's. In this
domain:

| Entity or fields | Searched | Result |
|---|---|---|
| agent-code, 49 entities and 82 extension fields | 2.4 | Confirmed: out until built. |
| `ClientPairingCode` (`moqui.security`, defined at `agent-code/entity/AgentCodeEntities.xml:680`) | The whole tree | One name, in the guard list (`mesh_admin.rs:1665`). Unbuilt; it is a framework security entity defined by an optional component, so when it returns it belongs in the framework's files with `EdgePairingCode`, whose shape it repeats (`pairingCodeId` is the key of both). |
| `AgentApproval`'s nine skill-change fields | `crates/`, `runtime/components/base` | No reader or writer (2.5). |
| `CallLimitLock.lastLockedDate` | The tree | Set once, read never. |
| `SmsSendCount.lastSentDate`, `ChatBridgeMediaDay.lastDate` | Their service files | Written, read by nothing found. |
| `ChatBridgeMediaDay`, `VoiceAuthFailure`, `CallIvrState`, `CallRecordingExport`, `ChatStickerPack`, `SmsSpamVote` (one file of code each in the first pass's count) | The file each is named in | All in use, each through one constant: `crates/moqui-core/src/service/chat_bridge_web.rs:684`, `service/org/moqui/call/Voice.js:23`, `Ivr.js:25`, `CallRecordings.js:961`, `chat/ChatSticker.js:16`, `call/SmsSpam.js:38`. A low count is a constant, not disuse. |
| `AgentSkillPin`, `AgentSkillUse`, `AgentLesson`, `AgentMemory` (no test names them) | `crates/moqui-llm/src/skills` | Used in code; untested, which is another matter. |

No entity of the framework packages was found that nothing writes.

## 6. Fields

### 6.1 The organization (D1, Q7)

Does not apply: the framework has no organization, and these are a user's or a deployment's rows. Where Mantle needs
an organization for one of them it derives it from its own data (the owner of our phone number, in
`note#SmsKeyword`). The scope columns the domain does repeat are `userId` beside `chatActorId` on `ChatRoomMember`,
`chatRoomId` beside `eventSeq`, and `conversationId` beside `runId` on `AgentMessage`, `AgentArtifact` and
`AgentSkillUse`: each set once and never changed, the practice D1 describes.

### 6.2 Lists of ids in text (D2)

| Field | Type | Read | Proposal |
|---|---|---|---|
| `CallQueueEntry.offerUserIds` | `text-medium` | Split on commas to find who is being offered a call (`service/org/moqui/call/CallQueues.js:93-94`, `:324`); written `:153`, cleared `:198`, `:310` | Running state of a waiting call, rewritten per offer, at most a queue's agents: `text-long` is enough; a join entity only if a report needs "who was offered". Built (December 16): `text-long`. |
| `ChatRoom.directKey` | `text-medium`, indexed | The members' user ids sorted and joined, with an `e2ee:` prefix, to find the direct room of a set of users by equality (`chat/ChatServices.xml:1823-1826`) | A list of ids used as a lookup key in 255 characters: a direct room of about 25 users with ten-character ids does not fit. Store a SHA-256 of the list (`directKeyHash`), under a unique index (3.6); the members are `ChatRoomMember` rows already. Built: `directKeyHash` in its place (3.6). |
| `MapPackage.basemapLayerIds` | `text-medium` | Not read | Mechanical lists it; a package is a build's record, so `text-long`. Built (December 16): `text-long` (`MapPackages.js` reads it whole, as the package's request). |
| `AgentMcpServer.allowedAgents` (`text-medium`), `LlmApiClient.allowedAgents`, `allowedAliases` (`text-long`), `LlmApiClient.scopes` | comma lists of agent ids, aliases, scope codes | Not read | `allowedAgents` twice is a list of `agentId`: a join entity (`AgentMcpServerAgent [mcpServerId, agentId]`, `LlmApiClientAgent`) so an agent's removal can be seen, or at least `text-long` on the first. |
| `AgentDefinition.surfaces`, `canvasDialects`, `constitutionDomains`, `allowedWorkers`, `requireSkill` (`text-medium`) | lists of codes | Read as a whole | Lists of code-owned values: may stay, as `text-long`. `allowedWorkers` names `BrowserWorker` ids, which are a node's own text and change with the node: fine as text. |
| `AgentRemoteTurn.foldedEventSeqs` | `text-medium` | Not read | A list of numbers that grows with a turn: `text-long`. |
| `AgentConversation.toolsWithheld`, `skillCatalog` (`text-long`), `AgentRun.capsText` | frozen copies of lists | Part of the frozen prompt prefix | D5's kind: copied for the record. Keep. |
| `VoicePolicy.emergencyNumbers` (`text-medium`), `premiumPrefixes` (`text-long`), `GeoDataSet.countryCodes`, `OvertureImport.countryCodes` (`text-short`), `MapLayer.ogcLayers`, `ogcStyles`, `MapProvider.allowedOperations`, `MapProfile.allowedOverrides` | lists of codes and numbers | Read as a whole | Stay. `OvertureImport.countryCodes` in `text-short` holds at most twenty codes: `text-long`. |

### 6.3 JSON (D3)

80 `*Json` fields on the framework entities of the domain, 8 more added to them by agent-code's extensions (none
with code but `AgentConversation.modelOptionsJson`), and 27 on agent-code's own entities (3 with code: the payloads
of its change, command and effect rows). The 80, classed by what reads them:

| Class | Fields | Verdict |
|---|---|---|
| A payload kept as it came, or the protocol's object | `ChatDevice.deviceKeysJson`, `ChatDeviceKey.keyJson`, `ChatCrossSigningKey.keyJson`, `ChatKeyBackup.authDataJson`, `ChatKeyBackupSession.sessionDataJson`, `ChatToDevice.contentJson` (answered byte for byte so signatures check); `ChatBridgeInbound.batchJson`, `ChatBridgeWebhookRefused.requestJson`; `LlmCall.requestJson`, `responseJson`; `AgentRemoteA2a.cardJson`; `AgentMcpOAuthClient.metadataJson`, `redirectUrisJson`; `AgentRunEvent.payloadJson`, `AgentTriggerEvent.eventJson`; `AgentMessagePart.dataJson`, `AgentArtifactPart.dataJson`, `AgentInput.dataJson`; `PushOutbox.payloadJson`, `AgentPushDelivery.payloadJson`; `AgentToolCall.argumentsJson`, `AgentApproval.argumentsJson`, `snapshotJson`, `previewJson`, `resultJson`; `AgentQuestion.schemaJson`, `choicesJson`, `answerJson`; `OvertureImport.licensesJson`, `rejectionsJson`, `changesJson`; `MapProvider.capabilitiesJson`; `MeshRadio.heardJson`; `ChatBridge.healthJson`; `CallLeg.qualityJson` | Right as they are. Types per Mechanical. |
| Secrets, encrypted | `ChatBridge.configJson`, `AgentMcpServer.authJson`, `AgentRemoteA2a.authJson`, `AgentPushConfig.authenticationJson`, `VoiceTrunk.authJson`, `AgentMcpUserToken.tokenJson`, `XmppPushRegistration.optionsJson` | One name for the same thing: `authJson` (so `authenticationJson`). `LlmEndpoint.headersJson` may carry a credential header and is not encrypted: encrypt it, since a type or an `encrypt` change is a column rewrite later. |
| Configuration the server reads back | `AgentDefinition.a2aSkillsJson` (the skills of its A2A card), `AgentToolExposure.schemaOverrideJson` (an input schema), `LlmModel.reasoningJson`, `apiConfigJson`, `LlmLocalModel.settingsJson`, `AgentScorer.configJson`, `AgentSkill.frontMatterJson`, `MapLayer.rasterJson`, `MapSavedView.viewJson`, `ChatRoomMenuLink.linksJson`, `ChatComposerSuggestion.suggestionsJson` | Each is a document with a shape of its own and no record id found inside: stay, with the shape and a version said in the description. `a2aSkillsJson` and `schemaOverrideJson` are on cached entities and are parsed at each read: not a model matter. |
| Record ids inside | `ChatBridge.configJson`: `ownerUserId`, which is also a column and is read from the JSON as a fallback (`service/org/moqui/chat/GroupMe.js:83`, `:181`, `IMessage.js:144`, `:240`), and `number`, our `PhoneNumber` (`Jmp.js:79`), while `PhoneNumber.messagingBridgeId` is the link the other way | The column and `messagingBridgeId` are the record: drop the JSON's `ownerUserId` fallback, and derive `number` from `PhoneNumber` by `messagingBridgeId`. Ids in an encrypted document are invisible to everything. |
| | `ChatEvent.contentJson`: `mentions [userId]`, `attachments [{chatAttachmentId, …}]`, `records [{entity, id}]`, `forwardOf.senderUserId`, a membership event's `userId` and `byUserId` (`ChatEntities.xml:209`, the description) | See below. |
| | `ChatScheduledMessage.recordsJson`, `AgentApproval.recordRefsJson`: `[{entity, id}]` | Short-lived rows; the ids are a copy for display. Stay; an ETL or a merge of users does not reach them, which is acceptable for a pending message and a decided approval. |
| | `ChatRoomBridge.metadataJson`, `ChatEventExternal.metadataJson`, `AgentMessage.metadataJson`, `replayJson` | What an adapter or the provider keeps: opaque to us. Stay. |
| | `CallRoute.planJson` (the users and numbers a call rings, step by step), `CallSession.stageState` (`text-very-long`, no suffix) | Running state of a live call (2.6). `stageState` gets the suffix: `stageStateJson` (built). |
| | `SmsSpamNumber.lastReasonsJson`, `lookupJson`, `SmsSpamVote.filteredJson`, `MeshRadio.testRequestJson`, `keyRequestJson` (`text-medium`) | JSON in 255 characters: Mechanical retypes them. `lastReasonsJson` holds `smsSpamRuleId`s whose counts a vote changes (`SmsSpam.js:362-371`): at most a few rules, stay. |
| Hidden without the suffix | `MapPackage.sourceRevisions` ("as JSON", `text-long`), `AgentRemoteTask.requestState` (`text-very-long`), `ChatBridgeDelivery.recipientReceipts` ("JSON of number to …", `text-medium`), `WebPushSubscription.agentPrefs` (agent-code, unbuilt) | `sourceRevisionsJson` (built), `requestStateJson` (built; MCP's wire `requestState` keeps its name), `recipientReceiptsJson`, all `text-very-long`. |

**`ChatEvent`: what is the record.** The event row is, and `contentJson` is the record of what was said: the body
(safe HTML), mentions, attachments, record cards. The typed columns after `sentDate` are the message's current state
kept for the reads, as the description says (`ChatEntities.xml:209`): `bodyText` is the current plain text for search
and snippets (empty for an encrypted event: `chat/ChatServices.xml:553`), with `editedDate`, `lastEditEventSeq`,
`redactedDate`, `pinnedDate`, the thread counts and `linkPreviewJson`. An edit is its own event whose `contentJson` is
the new body; the message's `bodyText` follows it. So there are two derived layers over the events: the columns on the
message row, and the rows of `ChatEventMention`, `ChatEventLink`, `ChatAttachment`, `ChatPoll`, `ChatCalEvent`. That
is sound for a timeline that is pushed as written, with one rule to state: an id inside `contentJson` (a mention, a
record, an attachment) always has a row in a typed entity that a query, a user merge or an ETL can reach, and the JSON
copy is for display. It holds for mentions and attachments; for `records` there is no row (a record card is found only
by reading the JSON). Built (December 15): `ChatEventRecord [chatRoomId, eventSeq, recordSeq]` with `recordEntityName` and
`recordId`, written with the event, so "which messages name this order" is a query. Encrypted rooms keep none of this
by design.

### 6.4 Derived values on an edited row (D4)

The lists are in [2.5](#25-wide-entities-and-extensions-k5-d4). Kept in the writer's transaction and right where they
are (D4's second kind): `ChatRoom`'s head, `ChatEvent.threadReplyCount` and the `threadLast*` fields,
`ChatPoll.voterCount` and `ChatPollOption.voteCount`, `ChatCalEvent.goingCount`, `maybeCount`, `noCount` (under the
event's lock; `ChatCal.js` has six `forUpdate` reads), `AgentRun`'s step and token totals, `AgentExperiment`'s result
counts, `ChatRoomBridge.digestCount`. Recomputed by a job: `LlmUsageDaily` (2.3).

### 6.5 Lifecycle or classification

29 entities of the domain already have `statusId` to a `StatusItem`. The rest, where judgment is needed:

| Field | Now | It is | Proposal |
|---|---|---|---|
| `PushOutbox.statusEnumId`, `ChatBridgeDelivery.statusEnumId`, `ChatBridgeInbound.statusEnumId`, `ChatScheduledMessage.statusEnumId`, `ChatMessageReminder.statusEnumId`, `ChatJoinRequest.statusEnumId`, `ChatRoomInvite.statusEnumId`, `ChatStickerPack.statusEnumId` | an enumeration | A lifecycle | `statusId` to a `StatusItem`, as the call and agent entities have. Eight fields, all in chat. `ChatRoomInvite` came after this read (December 13): its key follows the rule, and its rows decide who may enter an invite-only room, so its status is changed only by `ChatInviteServices`. |
| `CallParticipant.admissionStatusId`, `CallRecording.transcriptStatusId`, `CallRecordingSegment.processingStatusId`, `EmergencyLocation.validationStatusId` | a second status on a row | A lifecycle of one aspect | Keep: named for what it tracks. |
| `AgentArtifact.statusId`, `CallTransfer.statusId` | no relationship | A lifecycle | Add the relationship (the first is an unbuilt agent-code field). |
| `AgentTrigger.breakerState` (`closed`, `open`) | `text-short` | The state of a circuit breaker | A code the code owns; moves to the state extension as `breakerStateCode`, or a flag `breakerOpen` with `breakerOpenedDate`. Built: `AgentTriggerState.breakerStateCode`. |
| `MapOverlay.tilesStatus` | `text-short` (pending, running, ready, failed, cancelled) | A lifecycle | `statusId` on `MapOverlayTiles` (2.5). Built. |
| `AgentRemoteTask.remoteState` | `text-short` | The remote agent's own A2A state | The protocol's value: keep, as `remoteStateCode`. |
| `LlmCall.source`, `LlmQuotaReservation.source`, `LlmQuota.scope` | `text-short` | One closed set (agent, gateway, api, probe, embed, test), named two ways | Use `callSourceCode` on these three. The same name on `LlmUsageDaily`, whose rollup uses the same codes. |
| `LlmModel.tier`, `AgentDefinition.tier`, `AgentRun.tier`; `LlmModel.toolMode`, `promptVariant`, `reasoningReplay`, `intentPrefilter`; `LlmLocalModel.mode`, `device`, `dtype`; `LlmEndpoint.protocol`; `LlmFeatureBinding.reasoningLevel`; `LlmQuota.period` | `text-short` | Closed sets the engine switches on, set by an administrator in a form | A user sees and picks them, so by the plan's test they are enumerations; they are also read on the hot path of every call from cached rows, where an enumeration costs nothing. Proposed: enumerations for `tier`, `protocol`, `mode` and `period` (shown in lists and filtered on), `*Code` for the rest. **For the user**: the plan's rule gives two answers here. |
| `AgentMessage.role`, `AgentArtifact.artifactKind`, `AgentSkill.skillKind`, `provenance`, `AgentSkillUse.outcome`, `AgentApproval.targetKind`, `decisionChannel`, `AgentSuggestedPrompt.sendMode`, `AgentToolExposure.previewMode`, `AgentRun.narrowScope`, `constitutionSource` | `text-short` | Codes the runtime owns | `*Code` where the name is bare (`roleCode` is odd for A2A's `role`: leave `role`, the protocol's). |
| `CallSession.encryptionMode`, `CallRecordingConsent.recordingScope`, `CallRecordingExport.exportKind`, `CallRecordingTrack.source`, `SipRegistration.transport`, `MeshRadio.connectionKind`, `MeshAdminConfirm.kind` and `outcome`, `CallHandlingRule.scheduleWhen`, `SipDevice.deviceProfile` | `text-short` | Codes | `*Code`. `CallRecordingTrack.source` and `MeshAdminConfirm.kind` are the two bare words to rename first. |
| `LocationLatest.positionSource`, `OvertureAddress.positionKind`, `MapLayer.sourceAddressKind`, `MapProvider.cachePolicy`, `MapProfile.displayUnits`, `viewProjection` | `text-short` | Codes; `viewProjection` is a `MapProjection` id | `viewProjection` to `viewProjectionId` with a relationship. |
| `ChatBridge.adapterName`, `AgentApproval.policy` | a registered adapter's name; the policy text in effect | Names | Keep. |

`LlmModelCapability.verdict` and `source`, `LlmLocalModelSpeed.rateUnit`: codes on rows the probe writes; leave.

### 6.6 Other names and types

- **`extend-entity` used as an append log.** The framework's own files extend their own entities 26 times:
  `MeshRadio` four times and `ChatAddress` four (`ChatEntities.xml:1261-1535`), `ChatAttachment` four across three
  files, `ChatRoom` three across three files, `CallLeg` twice, `ChatRoomBridge` and `ChatBridgeDelivery` twice each.
  The model is the same either way, but the definition a reader opens is not the entity: fold each into its entity
  before the release, keeping `extend-entity` for a later file that adds a feature's field on purpose
  (`VoiceEntities.xml:932-936` extending chat's bridge entities for SMS is that case).
- **`moqui.security.UserStatus` is defined in `ChatEntities.xml:618`.** The core read's entity; noted so it is not
  lost between the two reads.
- **37 of the domain's 219 framework entities have no relationship**, and none of agent-code's 56 has one. Most of
  the 37 are registries, locks, counters and protocol tables with nothing to point at; those with id fields that name
  another entity are `LlmQuotaReservation` (`userId`, `clientId`), `AgentMcpOAuthClient`, `SmsSpamNumber`
  (`lookupBridgeId`), `XmppUpload`, `XmppRemoteOccupant` and `ChatExpirySession` (`chatRoomId`), `MeshAdminRun`
  (`agentRunId`). Each id field gets a `one` or `one-nofk` (section 6 of the plan); the framework's practice here is
  `one-nofk` to `UserAccount` and to parents that are deleted on their own schedule, which is right for these.
- **`AgentAuditLog.callId`** points at an `LlmCall` in an entity with `runId` and `conversationId` beside it: the name
  that most needs 2.9's rename.
- **Decimal types.** `AgentRun.cost`, `LlmCall.cost`, `LlmUsageDaily.cost`, `LlmQuotaReservation.cost` are
  `currency-precise`; `AgentRun.maxCost`, `LlmQuota.maxCost`, `LlmApiClient.dailyCost`, `AgentDefinition.maxCost` and
  `AgentPresenterSession.usedCost`, `capCost` are `currency-amount`. A limit compared with a precise sum is fine, but
  `usedCost` is a running sum of precise costs kept at two places: `currency-precise`.
- **Coordinates** are `number-float` everywhere in maps (`latitude`, `longitude`, the box fields). Checked: the type
  is a double (`crates/moqui-entity/src/entity/schema.rs:322`, `FLOAT8` in `crates/moqui-db/src/dialect.rs:379`), so
  nothing to change.
- **`MapPackage.size`, `AgentPresenterSession.size`**: a bare word meaning bytes in one and a window size in the
  other: `sizeBytes`, `windowSizeCode`.
- **Read and found sound, with nothing to change beyond the above:** the map registries (`MapProvider`,
  `MapProfile` with `MapProfileLayer`, `MapAdapter`, `MapRoute`, `MapProjection`: configuration under a sequenced id
  or a code the standard owns); `GeoDataImport` (a run row with `fromDate` and `thruDate` as its start and end, which
  read as effective dates: `startedDate`, `finishedDate` as `OvertureImport` has them); `LocationShare` and its
  audiences (a share is dated, revoked and ended by fields under `shareId`; an audience entry is a sequenced second
  part); `VoiceTrunk`, `EmergencyLocation`, `RingGroup`, `CallQueue`, `IvrMenu` (configuration under their own ids);
  `VoicemailBox` (unique on `userId`) and `Voicemail`; `CallLink` and `CallGuest` (a hash, an expiry, a revoke date);
  `CallTransfer`; `AgentMessage` with parts and `AgentArtifact` with parts (A2A's shapes, numbered parts, unique
  message sequence per conversation); `AgentToolCall`; the MCP server, tool and token entities.

## 7. The migration map

The [migration guide](../../../docs/dev/Moqui-Java-Migration.md) omits the 15 Java agent entities. Under #52
convert authored `LlmSkill` and `LlmLesson` content, reconciling file-backed skills by identity and content.
Report the remaining source counts as excluded. The table shows the corresponding MR concepts for reference.

| Java entity and key | MR entity and key | How a row would map |
|---|---|---|
| `moqui.a2a.A2AContext [contextId]`, `moqui.llm.LlmConversation [conversationId]` | `AgentConversation [conversationId]` | One to one by id; two Java sources, so ids can collide: prefix or keep a map. Exclude. |
| `moqui.a2a.A2ATask [taskId]` | `AgentRun [runId]` | `taskId` is the run id. Exclude. |
| `moqui.a2a.A2ATaskStatus [taskStatusId]`, `A2ATaskEvent [taskEventId]` | `AgentRunEvent [runId, eventSeq]` | Rows numbered per task by date. Left behind. |
| `moqui.a2a.A2AMessage [a2aMessageId]`, `moqui.llm.LlmMessage [messageId]` | `AgentMessage [messageId]` | With `messageSeq` assigned per conversation. Left behind. |
| `moqui.a2a.A2AMessagePart [a2aMessageId, messagePartSeqId]` | `AgentMessagePart [messageId, partSeq]` | A padded id to an integer. Left behind. |
| `moqui.a2a.A2AArtifact [taskId, artifactId]`, `A2AArtifactPart [taskId, artifactId, artifactPartSeqId]` | `AgentArtifact [artifactId]`, `AgentArtifactPart [artifactId, partSeq]` | The task leaves the key; `artifactId` was unique only within a task, so new ids. Left behind. |
| `moqui.a2a.A2APushConfig [configId]` | `AgentPushConfig [pushConfigId]` | A client's callback registration: dies with its task. Left behind. |
| `moqui.llm.LlmCallLog [callId]` | `LlmCall [callId]` | One to one; cost history. Exclude under #52 and document the reporting boundary. |
| `moqui.llm.LlmSkill [skillId]`, `LlmSkillUse [skillUseId]` | `AgentSkill [skillId]`, `AgentSkillUse [skillUseId]` | A user-authored skill is content: convert `LlmSkill` rows that have no source file; uses left behind. |
| `moqui.llm.LlmLesson [lessonId]` | `AgentLesson [lessonId]` | Convert: reviewed lessons are content. |

If the key renames of 2.9 are made, the right column changes name and nothing else.

Rename `LlmUsageDaily.source` to `callSourceCode` with the others (2.3), and map its values if a code changes. For any
supplied MR extensions or seed rules, map the full agent and sequence to the new rule id. Preserve which rule and
position governed a historical decision. Map each presenter grant by session, user and start. Do not invent Java
source rows for MR-only definitions.

## 8. Size of the work

Re-estimate run cleanup, usage rollups, policy reordering and retry claims.
The original file counts below measure references and include paths already fixed where noted.

Counted as files that name the field or entity as a word in `crates/` and `runtime/components/base` and `addon`
(definitions, tests and specs included, documents left out); a name shared with another domain counts its uses too.

| Change | Entities | Files |
|---|---|---|
| agent-code definitions out (2.4) | 49 entities, 82 fields | 2 definition files, the guard list (`mesh_admin.rs`, 4 names) and its test, `command/thread.rs:259`; 13 enumeration and status types in `agent-code/data/AgentCodeTypeData.xml` to sort into kept and not |
| `AgentApproval`'s nine fields out | 1 | 1 definition; 1 comment |
| Run key graph | Parent, citations and children | Keep external `runId` parameters separate from stored names. Convert `ConversationServices.xml:60–101` and the child predicates in `crates/moqui-llm/src/retention.rs:310–317,386–395` together. Verify purge by run. |
| Dated keys (2.1) | 2 | `PhoneNumberUser` 16 files, `AgentPresenterDirector` 7. Convert both and exercise revoke and regrant. |
| Usage and policy keys (2.3) | `LlmUsageDaily`, `AgentToolPolicy` | The rollup, the quota sum, the summary view, one screen and one service for the first. Reorder policy rules across 25 code, 7 data and 7 test files. |
| State extensions (2.5) | `AgentTriggerState`, `MeshRadioState`, `MapLayerSource`, `MapOverlayTiles`, and six small ones (`SmsSpamRule`, `RingGroup`, `CallQueue`, `SipDevice`, `VoiceTrunk`, `AgentScorerAttach`) | `breakerState` 5 files, `lastFailureText` 4; `MeshRadio` 36 code and 13 test; `MapLayer` 17 code and 44 test; `MapOverlay` 6 and 10 |
| `AgentCodeThread` (2.5, if decided) | 1 new, 16 fields moved | `shell.rs`, `command/thread.rs`, 1 spec |
| Key names (2.9) | about 20 in `moqui.agent`, 13 in `moqui.llm`, 27 in `moqui.maps` | The largest: `runId` 169 files, `messageId` 108, `datasetId` 115, `modelId` 103, `endpointId` 81, `clientId` 73, `shareId` 60, `profileId` 58, `adapterKey` 54, `approvalId` 52, `artifactId` 47, `layerId` 38, `deliveryId` 32, `callId` 26, `providerId` 23, `handoffId` 20, `importId` 17, `themeId` 16, `grantId` 13 (each count includes other domains' entities of the same name) |
| Queue field set (3.7) | 6 | `leaseExpiresDate` 11 files, `lastErrorText` 56, `failText` 6, `nextTryDate` 5 |
| Locks (3.7) | 3 | `CallLimitLock` 2, `LlmQuotaLock` 4 (two of them the lists in `moqui-entity`), `LocationShareOwner` 4 |
| Counters (3.7) | 3 entities; one column set to `VoicemailPinFailure` | `SmsSendCount` 9, `ChatBridgeMediaDay` 2, `MapProviderDayCount` 4; `pinBlockedUntil` 2 |
| Consent pair merge (3.7, #19) | 4 to 2 | `CallRecordings.js`, `CallCaptions.js`, 4 files each for the history entities |
| Operation keys (3.6) | `CallSession` | `idempotencyKey` 58 files (most are other entities'); one index |
| Lifecycles (6.5) | 8 `statusEnumId` to `statusId` in chat | Not counted: each needs its seed enumerations turned into status items |
| `ChatEventRecord` (6.3) | 1 new | `chat/ChatServices.xml` |
| Mechanical renames and types | | [Mechanical.md](Mechanical.md): 396 for this domain |

## 9. Corrections to the first pass

- **agent-code is 49 out and 7 in, not 44 and 12.** Four of the twelve named entities are named only in the mesh
  admin guard list, and `AgentProject` only in an existence check. The first pass also counted entities only: 82 of
  the component's extension fields have no code, and they are what made `AgentRun` 73 fields, `AgentConversation`
  64 and `AgentTrigger` 42. Without the unbuilt fields those are 50, 53 and 23.
- **M11 applies inside the framework too**: nine fields of `AgentApproval` have no code.
- **The locks are not leases.** M8 lists `CallLimitLock` and `LlmQuotaLock` with leases that have a holder and an
  expiry; both are rows a transaction locks with `SELECT … FOR UPDATE`. A third of the kind, `LocationShareOwner`, was
  missed because it is not named a lock. `LlmQuotaLock` is named in two entity lists in `crates/moqui-entity`.
- **The day counters are also the locks of their limits**, are decremented, and are never cleaned up; one counts
  bytes. `VoiceAuthFailure` is a block list with an administrator's screen, not a counter. `VoicemailBox`'s three pin
  columns are a fourth counter the first pass did not list, and `LocationShareAudience` holds a fifth.
- **`LocationTrailPoint` is not an event that can collide**: the write is an upsert on the key on purpose.
- **`ChatMessageReminder` and `ChatBridgeInbound` are not retried queues** (M7 lists neither, the brief did); and
  `ChatScheduledMessage`'s lease is a user's device, not a node.
- **K3 is a package matter here**: chat and calls follow the rule in full; agent, llm and maps do not, and the
  appendix's list (`clientId`, `endpointId`, `handoffId`, `reservationId`, `adapterKey`, `shareId`, `importId`,
  `projectionId`) is their visible part. `approvalId` is not in the appendix and will collide with Mantle's decided
  `Approval`.
- **D4's reasons need a third.** Audit noise barely applies (24 audited fields in the domain). What does: the cache,
  and the mesh admin guard, which refuses writes by an entity's `use` and by name, so running state on a
  `configuration` or guarded entity is a contradiction the code has to work around.
- **D3's count of 69 agent JSON fields includes agent-code's** (27 on its own entities and 7 added to the agent
  entities); the framework's agent entities have 35 and chat 26.
  The JSON that holds record ids is `ChatBridge.configJson` (encrypted) and `ChatEvent.contentJson`'s `records`, not
  the configuration fields the first pass suspected (`AgentDefinition`, `AgentToolExposure`, `MapLayer`), where no id
  was found.
- **A class is missing from section 2**: state tables (2.6) and data rebuildable from a source.
- **The Java agent entities have no migration decision** (section 7).

Not checked, beyond what the sections say: the screens under `tools/screen/System/Llm`, `basic-comms` and `webroot`
(read only for `AgentApproval` and `AgentTrigger`); `moqui-rtc`, `moqui-sip`, `moqui-xmpp`, `moqui-mesh` and
`moqui-media` (state tables and `MeshRadio` are described from the definitions and the service scripts); the eval
entities beyond their keys; `Voicemail`, `CallRecording*`, `CallTranscript` and `CallFileTranscript` beyond their
retry and consent fields; `IvrMenu`, `CallQueue` and `CallHandlingRule` beyond their keys; `MapProvider`,
`MapProfile`, `GeoDataSet` and `GeoDataImport` beyond field grouping; the test and data files, except where named.
