# Durable Moqui services and workflow contract

This is a proposal for opt-in durable calls through the framework service facade.
Follow the [model review](archive/Data-Model-Review.md) and [rolling upgrade rules](../docs/Build-Test.md#changing-the-model-after-010).
The first release adds no tables. A later replay milestone has one conditional candidate.

## Target behavior

A caller submits a named Moqui operation and receives a stable run ID after commit.
The caller can read progress, wait, deliver input, cancel or retrieve the result after a restart.
A worker takes eligible work, renews its lease and commits the next durable state.
Ordinary synchronous calls and transient futures keep their existing behavior. Applications opt in by service.
Use existing service XML, authorization, entity transactions, job workers and administrative screens.
Keep workflow definitions in version-controlled code. Do not let a request name an arbitrary service, script, identity or callback URL.

### A concrete first workflow

1. Submit a review of repository R at commit C. Return the committed jobRunId.
2. Start the approved CI pipeline for C using a stable operation ID. Record its pipelineRunId.
3. Release the workflow worker. The CI engine retains ownership of its jobs and steps.
4. Resume from the pipeline completion callback or a reconciliation read of the stored pipeline state.
5. Require a maintainer decision for exactly C after success. Reject an approval for a superseded commit.
6. Submit the approved action with a stable effect key. Reconcile a lost response before trying again.
7. Return the outcome and existing domain record IDs. Keep logs and artifacts under their current permissions.

First implement this flow using its existing domain statuses and service calls. Use a synthetic repository.
Test submission replay separately from worker recovery and pipeline completion.

## Entity list

### 1. Reuse unchanged

| Existing entity | Purpose | Boundary |
|---|---|---|
| moqui.service.OperationReceipt | Admit start, signal, cancel and retry commands once per scoped key. Store the original response and jobRunId. | Authorize again on replay. Receipt completion means the command committed. It says nothing about final job success. |
| moqui.service.job.ServiceJob | Register jobName and serviceName. Reuse schedule, priority, pause and timeout settings. | Register a valid job before inserting a run. Never use an unchecked service name as the foreign key. |
| ServiceJobParameter and ServiceJobUser | Defaults and existing user associations | Validate caller authority at admission and execution. Never infer new grants from a saved payload. |
| ServiceJobRunLock | Serialize schedule evaluation by jobName. Reuse the existing lease implementation. | Its key cannot distinguish overlapping runs of the same job. Use per-run fencing for execution. |
| ServiceOutbox | Recover eligible transaction-commit rules | Existing scope covers default-group commit rules. This is neither the generic job queue nor a permanent event history. |
| SystemMessage and SystemMessageType | Existing remote delivery and acknowledgement flows | Use where the remote system already has a message contract. Keep acknowledgements distinct from work completion. |
| AgentRun, AgentRunStep, AgentRunEvent, AgentInput, AgentToolCall, AgentApproval, AgentQuestion | Agent execution, model steps, inputs, waits and decisions | Keep the native agent lease and recovery sweep. Link by agentRunId. Never claim one turn with two schedulers. |
| GitPipelineRun, GitJobRun, GitJobStep, GitRunArtifact | CI ownership, progress and outputs | A workflow observes the CI result. CI continues to execute its own jobs. |
| ContentBlob and existing resource services | Large payloads and results | Verify authorization through the owning resource. A blob ID alone grants no access. |
| StatusType, StatusItem, StatusFlow, StatusFlowItem and StatusFlowTransition | Seed the new workflow lifecycle using existing status records | Add data only. Validate transitions in the service as well. |

### 2. Change ServiceJobRun only, in stages

Use framework ServiceEntities.xml. Keep jobRunId, jobName, userId, traceId, parameters, results, messages, hasError, errors, startTime and endTime.
Keep instanceId for existing execution provenance. It does not distinguish restarted processes on the same node.
All proposed fields start nullable. Older rows with null statusId retain ordinary scheduler behavior.
Require a concrete writer and reader in the same change. Map draft fields before considering any physical rename.

| Stage | Proposed field | Moqui type | Why existing data is insufficient |
|---|---|---|---|
| A | statusId | id | Distinguish queued, running, waiting, failed, cancelled, completed and unresolved. Existing hasError and endTime cannot. |
| A | nextAttemptDate | date-time | Find due retries or timer wakes for this run. A job-level cron expression is insufficient. |
| A | attemptCount | number-integer | Bound retries of a single operation. Schedule runCount counts different executions. |
| A | lastAttemptDate | date-time | Preserve original startTime while recording retry time. |
| A | leaseOwner | text-medium | Identify the current live claimant per run. |
| A | leaseExpireDate | date-time | Recover an abandoned run using database time. |
| A | leaseGeneration | number-integer | Reject a stale worker even when the same member reacquires a run. |
| A | cancelRequested | text-indicator | A live worker can acknowledge cancellation after reaching a safe point. |
| B | stateJson | text-very-long | Versioned bounded continuation for a multi-step service. Keep business facts in their domain records. |
| B | definitionVersion | text-short | Select compatible workflow logic before charging an attempt. Omit if the registered jobName already pins an immutable version. |
| B | deadlineDate | date-time | Enforce one deadline across retries, waits and process restarts. |
| C | parentJobRunId | id | Find and cancel independent child jobs. Add a self relationship only when implementing generic children. |
| C | continuedFromId | id | Preserve lineage when a bounded run hands off to its successor. Defer until continuation exists. |

Stage A proposes eight nullable fields. Register a dedicated job without a cron expression for explicit submissions.
Keep durable schedule evaluation under one owner during upgrades. Old schedulers must never dispatch the same occurrence.
 Use errors for the last redacted failure if its legacy contract permits that use.
Verify the existing parameters serializer round-trips inputs before using it for recovery. Never replay truncated display text.
For an oversized input, store an authorized resource reference within the existing payload contract or reject the request before acceptance.
Do not silently truncate. Do not persist raw credentials. Reuse results for the final response.
If a pre-release implementation has already stored durableStatusId or generation, map those values explicitly. Avoid creating two status sources.

Add a status relationship. Start with non-unique indexes on (statusId, nextAttemptDate, jobRunId) and (statusId, leaseExpireDate, jobRunId).
Measure query plans with production-sized data. Add a parent index only with child queries. Follow Moqui’s rolling-upgrade rules.
Disable errorHistoryOnly deletion for durable work. Keep unresolved rows regardless of age. Retain terminal rows through the replay horizon.
For durable jobs, keep request admission time in OperationReceipt.createdDate. Use startTime for actual execution.
Use endTime for retention. Protect pending children, command references and required audit history.

### 3. One conditional entity for general history

**Candidate: moqui.service.job.ServiceJobRunEvent.** Defer until two independent service workflows need ordered, resumable history across restarts.
This proposal supersedes separate generic Step and Signal tables for the first history prototype.

Prove the gap first. Submit two signals before a generic wait. Complete two children in reverse order. Disconnect the observer.
After a restart, reconstruct the exact order, deliver each input once and resume the observer from its cursor.
Try existing domain events and bounded state first. If they pass within required size, retention and access limits, skip this entity.
OperationReceipt records request results. ServiceOutbox deletes successful work. AgentRunEvent requires an agent. GitJobStep requires CI.
None currently supplies a general append-only service history with those semantics.

| Field | Type | Use |
|---|---|---|
| jobRunId, eventSeq | id, number-integer | Composite primary key. Relate to ServiceJobRun. Allocate the next sequence under the parent row lock. |
| eventTypeCode | text-short | Closed vocabulary such as StepPrepared, StepCompleted, SignalReceived, SignalConsumed, TimerFired and ChildEnded. |
| stepId | text-medium | Stable logical step name within a versioned execution. Include an iteration or branch key for repeated steps. |
| operationKey | id-long | Stable correlation for the command or external effect. Multiple lifecycle events may share one key. |
| payloadHash | text-medium | Detect changed input during replay. |
| payloadJson | text-very-long | Versioned payload or references to existing resources. Redact sensitive values. |
| eventDate | date-time | Database timestamp. Ordering comes from eventSeq. |

Make the event stream append-only. Record signal consumption by referencing the received event sequence.
Store the state transition and corresponding event in one transaction. Rebuild the projection and compare it in a test.
Use the parent lock and receipt claim for duplicate prevention. A unique index on operationKey alone would block legitimate follow-up events.
If concurrent branch contention or large histories fail measurements, revisit the design before adding another table.

### 4. Explicit exclusions

| Draft or possible addition | Decision |
|---|---|
| ServiceJobRunReceipt | Reject. OperationReceipt already supports a scoped actor, key, request hash and original result. |
| ServiceJobRunEpoch | Reject. Keep request identity stable across UTC midnight. Manage expiry by retained receipt and terminal state. |
| ServiceJobRunSignal | Defer. Use existing domain inputs first. Consider an event only for durable generic signals. |
| ServiceJobRunStep | Defer. Use domain steps first. Evaluate one history stream before adding a mutable step table. |
| AgentRun.durableJobRunId | Exclude from the initial design. Keep native recovery active. Reconcile any existing bindings before migration. |
| WorkflowDefinition, WorkflowQueue, WorkflowTimer, WorkflowWorker, WorkflowAttempt | No new tables. Use registered services, due state, existing workers and bounded retry state. |
| AgentDelegatedTask | Separate Assist decision. First test parent tool call, child run and input delivery. Generic workflows do not require it. |

## Public service contract, version 1

Proposed service file: runtime/components/base/framework/service/org/moqui/impl/WorkflowServices.xml.
Use one service contract for Rust, XML Actions, JavaScript, CLI and optional HTTP or MCP adapters.
Use named, authorized services for worker execution. Keep claim, heartbeat and settlement internal.
Publish the payload types and stable error codes with fixture requests and responses. Validate inputs against the registered service schema.

| Service | Required inputs and optional inputs in brackets | Returns | First stage |
|---|---|---|---|
| start#Workflow | jobName, requestId, input, [deadlineDate] | jobRunId, acceptedDate, repeated | A, deadline in B |
| get#Workflow | jobRunId | statusId, attemptCount, nextAttemptDate, timestamps, permitted result or error | A |
| find#Workflow | [jobName, statusId, cursor, limit] | Authorized page and opaque next cursor | A |
| cancel#Workflow | jobRunId, requestId, [reason] | Recorded cancellation intent or existing terminal state | A |
| retry#Workflow | jobRunId, requestId, reason | New run ID for an authorized retry of a resolved failure. Preserve the old outcome. | A |
| wait#Workflow | jobRunId, [timeoutMs] | Current state, timedOut and permitted result. Caller timeout leaves the run unchanged. | B |
| signal#Workflow | jobRunId, requestId, signalName, payload, [expectedStepId] | Accepted input reference and repeated. Initially support declared domain inputs only. | B |
| get#WorkflowEvents | jobRunId, [afterSeq, limit] | Ordered authorized events, throughSeq and hasMore | Conditional history |
| resolve#Workflow | jobRunId, requestId, expectedGeneration, evidenceRef, decision | Audited reconciliation of an uncertain external outcome | Before any external side effect |

Example proposed start input

    {"jobName":"reviewCommit","requestId":"review-42","input":{"repositoryId":"R","commitId":"C"}}

Example proposed response

    {"jobRunId":"J42","acceptedDate":"2026-12-16T18:20:00Z","repeated":false}

The server derives actor and scope. Use OperationReceipt’s tuple of receipt kind, operation type, user, scope and caller key.
Include target and canonical input in the request hash. Authorize before reading a receipt. Recheck resource access before executing.
A duplicate returns the original run identity. Read current state separately. Reject changed input with REQUEST_CONFLICT.
Other stable errors include INVALID_INPUT, ACCESS_DENIED, NOT_FOUND, INVALID_STATE, UNSUPPORTED_VERSION and OUTCOME_UNKNOWN.
An uncommitted request returns no accepted identity. After an ambiguous connection failure, retry with the original requestId.
Use a new requestId only for a genuinely new operation. Reject manual retry of an unknown external effect until reconciled.

### Worker interface

The proposed internal coordinator consumes a typed input, versioned state, committed inputs and a cancellation flag.
It returns one bounded decision per execution. Persist the decision under the current lease generation.

| Decision | Runtime action |
|---|---|
| Complete or fail | Commit result or failure, terminal status and endTime. Notify after commit. |
| Retry at date | Save the next attempt and error. Apply a capped policy with a deadline. |
| Wait for input or timer | Record the expected input and earliest wake in the same transaction as the state change. Release the worker. Recheck pending input under the same lock. |
| Execute a local service | Commit its mutation and durable outcome together only within the same group and transaction. |
| Call an external service | Persist intent and stable effect ID. Send outside the transaction. Reconcile an ambiguous response before retry. |
| Start or join children | Claim each child by parent and stable branch key. Resume from persisted child results. Support all, any and explicit cancellation policy. |
| Continue | Create the next bounded run and link the predecessor atomically. Transfer only acknowledged state. |

Use callbacks or notifications for fast wake-up and a database recovery scan for missed notifications.
Keep a wait distinct from an execution failure. Resuming after a normal wait must not consume failure retries.
Do not hold a database transaction, worker thread or service pool slot across human approval.
Model compensation as an authorized, idempotent operation. Cancelling a job cannot undo an external change already made.

## Implementation order and proof

| Stage | Work | Release evidence |
|---|---|---|
| 0 | Define fixtures and permissions. Audit existing jobs, binding callers, queue limits, payload handling and cleanup. | Prove which paths persist before acknowledgment. Run with PostgreSQL foreign keys enabled. |
| A | Implement admission and result lookup. Extend scheduler discovery, lease renewal, cancellation and terminal retention. | Lose the reply across midnight. Kill the submitting process after commit. Fill the queue. Reclaim a four-minute job. Reject a stale worker. |
| B | Add bounded continuation and registered domain signals. Implement timers, external reconciliation and version-aware worker selection. | Resume a 31-day approval after cleanup. Race signal and suspension. Recover a lost remote reply without duplicating a pipeline. |
| C | Add fan-out, join, cancellation propagation, continuation and explicit cron catch-up policy. | Reorder child outcomes. Restart during a join. Cross a time-zone transition and replay each requested occurrence once. |
| D | Run the generic-history proof. Add the event entity only if needed. Provide a history cursor, replay verifier and bounded retention. | Rebuild state using events. Reject incompatible code or inputs before effects. Demonstrate visibility, recovery and safe upgrade. |
| E | Expose operations in Tools. Add backlog age, blocked versions, expired leases, unresolved effects and cleanup metrics. | Restore a backup. Reconcile accepted IDs. Exercise prior writers and a rolling upgrade. |

Start operational metrics in A. Stage E completes the administrative surface.
Keep a fixture for every supported workflow version. Drain old handlers or migrate state explicitly.
Never run new code against old state solely because the names match.
Verify retries, timers, worker failover, signals, history and upgrades before claiming feature parity.
The contract is Moqui-native. It does not promise binary or SDK compatibility with Temporal or Vercel.
