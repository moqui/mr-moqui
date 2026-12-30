# The workflow service as the shared Moqui scheduler

Use one workflow service to schedule durable work across the framework and its components.
Follow the [model review](archive/Data-Model-Review.md) and [rolling upgrade rules](../docs/Build-Test.md#changing-the-model-after-010).
The first release adds no tables. A later replay milestone has one conditional candidate.

## One scheduler for durable work

The workflow service is the framework scheduler. It owns admission, ordering, capacity, due times, waits, retries, cancellation and recovery.
Use the existing service job runner and one Moqui database. Keep ordinary synchronous calls and transient futures available.
A domain executor checks authority and performs an action. It cannot independently schedule a second attempt.

| Producer | What enters the workflow service | What the executor owns |
|---|---|---|
| ServiceJob and application services | Scheduled occurrence, queued call or explicit request. Use the same ordering, capacity and retry rules. | Authorized service execution and the business record. |
| Assist | A turn, a delegated task, a follow-up after a run, or a wake from an approval or input. | AgentRun, model and tool policy, execution lease, events and decisions. |
| Agent Code | A client command, automation occurrence or webhook. Preserve the original command and target identifiers. | Protocol translation, subscriptions and projections. Route native execution through Assist. |
| Build and integration workers | A bounded launch, a completion input or an explicit reconciliation request. | Process supervision, logs, artifacts and remote acknowledgements. |

### How to converge the existing paths

1. Extend [the framework scheduler pass](../crates/moqui-core/src/service/jobs.rs) in place. It already discovers jobs and replays the service outbox.
   Normalize due items from each source into a registered action, stable key, owner, due date, priority and capacity requirement.
   Treat an immediate commit notification as a wake. Apply the same eligibility check after a restart.
2. Claim a request once. Use OperationReceipt for explicit requests and a stable schedule identity plus occurrence time for cron.
   Keep each existing authoritative run ID. Avoid a second ServiceJobRun when an executor already stores the run and its lease.
   Resolve status and cancel through the workflow service using the registered source and run ID. Recheck access on every call.
3. Give due work a fair share across sources and users. Reserve capacity before launch. Leave work due when the queue fills.
   Store policy decisions in the owning transaction. Use database time and compare the current generation on each settlement.
4. Move [automation due selection](../crates/moqui-code/src/automation/schedule.rs) behind this pass. Keep existing occurrence keys and trigger authorization.
   Disable the previous launch path in the same cutover. Treat webhook redelivery and a lost client reply as retries of the original request.
5. Register [agent recovery](../crates/moqui-llm/src/run/lease.rs) with this pass. Let the scheduler decide eligibility and call the native claim once.
   Preserve the AgentRun lease generation. Disable the independent sweep only when takeover works through the shared scheduler.
   Keep the current claim path authoritative until then. Never bind an agent run to a second active lease.
6. Commit a wait and release capacity. An input, timer or child completion makes the run eligible once.
   A queued message waits for the target run to end. Steering delivers input to that exact active run. Neither can silently become the other.
7. Compare candidate IDs and decisions without launching work from the new path. Switch one source at a time.
   Roll back by stopping new claims, draining active claims and resuming from the same durable records. Never replay a completed effect.

**Release test.** Submit a scheduled service, a delegated task and a client automation together. Fill the worker pool and restart the scheduler.
Recover each original ID. Verify one launch per eligible request, no lost wake, bounded waiting and no duplicate effect.
Cancel one queued item and one running item. Confirm that each surface reports the same terminal outcome.

## Current implementation

### Agent work

Assist and Agent Code share the framework job pool for dispatch after commit and recovery.
The Assist worker still owns model execution. Its AgentRun generation fences the result.
When the job pool is full, Assist releases the exact lease generation for recovery.
Agent Code commits the harness effect with the client command. A missed wake leaves the effect due for its ServiceJob.
The wake preserves the original service caller and does not store another one-shot job.
The regular scheduler admits at most one recovery pass per factory. A full pool gives the next pass priority.
Each source runs in a fresh context. The lease keeper still renews active runs independently.
The scheduler does not create a second ServiceJobRun for an AgentRun.

### Local database actions

A workflow runs one short database action. The commit hook can dispatch it immediately.
ServiceOutbox recovers missed delivery. The job runner reserves capacity before dispatching a replay or a scheduled call.
The runner rotates the first slot among schedules, outbox recovery and queued calls.
It reads up to eight extra queued records to interleave callers. The window limits fairness when one caller fills the entire window.
A full pool leaves the action due without charging a retry. A dispatch generation fences stale workers.
A failed queued one-shot keeps its run and pauses its job. A successful one-shot removes both records.

Use [WorkflowServices.xml](../runtime/components/base/framework/service/org/moqui/workflow/WorkflowServices.xml) for one short database action.
The [Example spec](../runtime/components/dev/example/test/Workflow.spec.js) registers a job and calls the services.
Run it with `./moq test example --spec Workflow`. Run the retention check with `./moq test framework --spec ServiceJobRetention`.

1. Define a local handler such as [example.WorkflowServices.execute#Example](../runtime/components/dev/example/service/example/WorkflowServices.xml).
2. Set `workflow="local" workflow-job="WF_SpecExample" workflow-version="1"` on the handler. Change the version when its behavior changes.
   Register a ServiceJob with that workflow-job name and serviceName. Leave cronExpression and queuedCall empty.
3. Check the business operation and user rights in the application service. Use the default entity group.
4. Call the start service in the transaction that stores the business request. Return the run ID after commit.

```js
const prefix = "org.moqui.workflow.WorkflowServices."
const {jobRunId, repeated} = ec.service.sync().name(prefix + "start#Workflow")
    .parameters({jobName: "WF_SpecExample", requestId, input: {recordId: "EX_100"}})
    .throwOnError(true).call()
```

The service returns jobRunId, acceptedDate and repeated. The request ID identifies one intent for one user. Reuse it after a lost reply. Change it for a new intent.
The only input is a recordId of up to 40 characters. Store any version or scope on the referenced record.
The transaction writes OperationReceipt, ServiceJobRun and the ServiceOutbox entry for the commit rule.
The rule skips repeat submissions. Delivery locks the run and calls the registered handler with jobRunId and recordId.
Check record access and version again in the handler. Return resultId on success or reasonCode for rejection before any write.
Throw on partial failure. Use the caller's transaction for every write. Never send network requests from this handler.

Use optional Timestamp parameters notBefore and deadlineDate to limit when the handler can start.
A repeated request must use the same time window. A lost reply remains recoverable after the operator pauses the job.
Delivery rejects a missing or changed version with definitionChanged. Reconcile old requests before submitting replacements.

The original user calls get#Workflow with jobRunId for statusId, stepId, attemptCount, nextAttemptDate, startTime, endTime and result.
Call find#Workflow with jobName and an optional limit from 1 to 100. Pass nextCursor as afterId for the next page.
Call cancel#Workflow with jobRunId and requestId to cancel queued work. A terminal result wins over a late cancellation.
Use retry#Workflow with jobRunId, a new requestId and a reason code for a resolved local failure.
A failure can have one successor. The retry preserves the original reason and deadline. Repeat that requestId to recover the new run ID.
Only the framework calls deliver#Workflow. The run moves from SjdrQueued to SjdrDone, SjdrCanceled or SjdrFailed.
A thrown error rolls back delivery. Retry exhaustion sets SjdrFailed and RETRY_EXHAUSTED. Inspect the retained ServiceOutbox entry for diagnostics.
Cleanup counts retention from endTime. A retained receipt prevents restarting a purged run with its old key.
The current implementation does not expire these receipts. Plan storage limits before production use.

### External delivery

Use SystemMessage outside a local handler. Set SystemMessageRemote.holdOnSendError to Y when a lost response can hide a committed effect.
The REST sender supplies a stable Idempotency-Key. The destination must enforce it for duplicate suppression.
An uncertain send retains SmsgSending. An observed error returns OUTCOME_UNKNOWN. A process crash can leave only the sending claim.
Check the destination before settling the claim in the existing recovery screen. Never infer success from the claim.

### Upgrade checks

Apply the framework fields before starting workers. Keep the same database group for local actions and their outbox.
The table check stops before adding columns when client_pairing_code has the old pairing_code_id key or both keys.
Duplicate non-null code hashes also stop the check. The check leaves existing data unchanged.
Stop pairing writes before migrating that column to client_pairing_code_id. Check for duplicate code hashes before creating the unique index.
Do not run mixed pairing writers. A database with both columns requires manual reconciliation before upgrading.

The following sections describe the target. General waits, multi-step coordination and migration of all sources remain future work.

## Target behavior

A caller submits a named Moqui operation and receives a stable run ID after commit.
The caller can read progress, wait, deliver input, cancel or retrieve the result after a restart.
A worker takes eligible work, renews its lease and commits the next durable state.
Ordinary synchronous calls and transient futures keep their existing behavior. Register each durable action with the scheduler.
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
All proposed fields start nullable. Older rows with null durableStatusId retain ordinary scheduler behavior.
Require a concrete writer and reader in the same change. Map draft fields before considering any physical rename.

| Stage | Proposed field | Moqui type | Why existing data is insufficient |
|---|---|---|---|
| A | durableStatusId | id | Distinguish queued, running, waiting, failed, cancelled, completed and unresolved. Existing hasError and endTime cannot. |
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
Keep the existing durableStatusId field and status values from Agent Code. Expose durableStatusId as statusId in the service API.

Add a status relationship. Start with non-unique indexes on (durableStatusId, nextAttemptDate, jobRunId) and (durableStatusId, leaseExpireDate, jobRunId).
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

Extend runtime/components/base/framework/service/org/moqui/workflow/WorkflowServices.xml.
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
