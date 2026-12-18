// A bounded, database-only action. The outbox delivery, domain write and final state share a transaction.
// The ServiceJob's configured service accepts jobRunId and recordId. Never expand a caller-supplied map into a service call.
const RUN = "moqui.service.job.ServiceJobRun"
const receipt = ec.resource.script("component://framework/service/org/moqui/OperationReceipt.js")
const queued = "SjdrQueued"

function actor() {
    if (!ec.user.userId) throw new Error("A workflow requires a signed-in user")
    return ec.user.userId
}

// Limit internal writes to the framework's bookkeeping. The action runs under the original authorization.
function save(row, create = false) {
    const disabled = ec.artifactExecution.disableAuthz()
    try {
        if (create) row.create()
        else row.update()
    } finally {
        if (!disabled) ec.artifactExecution.enableAuthz()
    }
}

function registration(jobName, required = true) {
    const job = ec.entity.find("moqui.service.job.ServiceJob").condition("jobName", jobName).disableAuthz().one()
    if (job && /^WF_[A-Za-z0-9_]+$/.test(jobName) && job.paused !== "Y" && !job.cronExpression && !job.queuedCall) {
        const definition = ec.service.getServiceDefinition(job.serviceName)
        const node = definition?.serviceNode
        if (node?.attribute("workflow") === "local" && node.attribute("workflow-job") === jobName)
            return {service: job.serviceName, version: node.attribute("workflow-version")}
    }
    if (required) throw new Error("Workflow is not registered or is paused")
    return null
}

function owned(jobRunId, lock) {
    const userId = actor()
    const run = ec.entity.find(RUN).condition("jobRunId", jobRunId).forUpdate(lock).disableAuthz().one()
    if (!run || run.userId !== userId || !run.jobName?.startsWith("WF_") ||
        ![queued, "SjdrDone", "SjdrCanceled", "SjdrFailed"].includes(run.durableStatusId))
        throw new Error("Workflow not found")
    return run
}

function key(operationType, callerKey, values) {
    const requestHash = ec.resource.digestText(JSON.stringify(values), "sha256")
    return {receiptKind: "workflow", operationType, callerKey, requestHash}
}

function start(jobName, requestId, input, notBefore, deadlineDate) {
    const userId = actor()
    const recordId = input.recordId
    if (Object.keys(input).length !== 1 || typeof recordId !== "string" || !recordId.trim() || recordId.length > 40)
        throw new Error("Workflow input must contain only a recordId of up to 40 characters")
    const due = notBefore == null ? null : Number(notBefore)
    const deadline = deadlineDate == null ? null : Number(deadlineDate)
    if ((due != null && !Number.isSafeInteger(due)) || (deadline != null && !Number.isSafeInteger(deadline))
        || (due != null && deadline != null && due >= deadline)) throw new Error("Invalid workflow time window")
    // Preserve request hashes for admissions made before scheduling was available.
    const values = [jobName, recordId]
    if (due != null || deadline != null) values.push(due, deadline)
    const request = key("start#Workflow", requestId, values)
    const previous = receipt.previous(request)
    const definition = previous ? null : registration(jobName)
    const {row, duplicate} = previous ? {row: previous, duplicate: true} : receipt.claim(request)
    if (duplicate) {
        if (!row.completedDate || !row.resultRecordId) throw new Error("Workflow admission is incomplete")
        owned(row.resultRecordId, false)
        return {jobRunId: row.resultRecordId, acceptedDate: row.createdDate, repeated: true}
    }
    const {service, version} = definition
    const run = ec.entity.makeValue(RUN)
    run.setSequencedIdPrimary()
    run.setAll({jobName, userId, durableStatusId: queued, nextDueMs: due, attemptCount: 0,
        parameters: JSON.stringify({service, version, recordId, deadline})})
    save(run, true)
    receipt.complete(row, JSON.stringify({jobRunId: run.jobRunId}), RUN, run.jobRunId)
    return {jobRunId: run.jobRunId, acceptedDate: row.createdDate, repeated: false}
}

// A retry is a new action. Keep the original result and its receipt for audit and lost replies.
function retry(jobRunId, requestId, reason) {
    const prior = owned(jobRunId, true)
    if (prior.durableStatusId !== "SjdrFailed") throw new Error("Only a resolved failure can be retried")
    if (!/^[A-Za-z][A-Za-z0-9_-]{0,62}$/.test(reason)) throw new Error("Supply a retry reason code")
    const request = key("retry#Workflow", requestId, [jobRunId, reason])
    const earlier = receipt.previous(request)
    if (earlier) {
        if (!earlier.completedDate || !earlier.resultRecordId) throw new Error("Workflow retry is incomplete")
        owned(earlier.resultRecordId, false)
        return {jobRunId: earlier.resultRecordId, acceptedDate: earlier.createdDate, repeated: true}
    }
    const {service, version, recordId, deadline} = JSON.parse(prior.parameters)
    const outcome = JSON.parse(prior.results || "{}")
    if (outcome.retryJobRunId) throw new Error("Workflow already has a retry")
    if (!outcome.reasonCode || outcome.reasonCode === "OUTCOME_UNKNOWN") throw new Error("Reconcile the outcome before retrying")
    const current = registration(prior.jobName)
    if (service !== current.service || version !== current.version) throw new Error("Workflow definition changed")
    if (deadline != null && Number(ec.user.nowTimestamp) >= deadline) throw new Error("Workflow deadline has passed")
    const {row, duplicate} = receipt.claim(request)
    if (duplicate) throw new Error("Concurrent workflow retry, repeat the request")
    const next = ec.service.sync().name("org.moqui.workflow.WorkflowServices.start#Workflow")
        .parameters({jobName: prior.jobName, requestId: row.operationKey, input: {recordId}, deadlineDate: deadline})
        .throwOnError(true).call()
    if (!next?.jobRunId || next.repeated) throw new Error("Conflicting workflow retry")
    const run = owned(next.jobRunId, true)
    run.set("parameters", JSON.stringify({...JSON.parse(run.parameters), retriedJobRunId: jobRunId, retryReason: reason}))
    save(run)
    // The original row stays locked through the new admission. A second key cannot start another successor.
    prior.set("results", JSON.stringify({...outcome, retryJobRunId: run.jobRunId}))
    save(prior)
    receipt.complete(row, JSON.stringify({jobRunId: run.jobRunId}), RUN, run.jobRunId)
    return {jobRunId: run.jobRunId, acceptedDate: row.createdDate, repeated: false}
}

function read(jobRunId) {
    const run = owned(jobRunId, false)
    return {statusId: run.durableStatusId, startTime: run.startTime, endTime: run.endTime,
        stepId: "execute", attemptCount: Number(run.attemptCount || 0),
        nextAttemptDate: run.durableStatusId === queued && run.nextDueMs ? String(run.nextDueMs) : null,
        result: run.results ? JSON.parse(run.results) : {}}
}

function find(jobName, afterId, limit) {
    const userId = actor()
    const count = Number(limit ?? 25)
    if (!Number.isInteger(count) || count < 1 || count > 100) throw new Error("Invalid workflow limit")
    if (!/^WF_[A-Za-z0-9_]+$/.test(jobName)) throw new Error("Invalid workflow job")
    const query = ec.entity.find(RUN).condition({jobName, userId}).disableAuthz()
    if (afterId) query.condition("jobRunId", "greater", afterId)
    const rows = Array.from(query.orderBy("jobRunId").limit(count + 1).list())
    const page = rows.slice(0, count)
    return {runs: page.map(row => ({jobRunId: row.jobRunId, ...read(row.jobRunId)})),
        nextCursor: rows.length > count ? page[page.length - 1].jobRunId : null}
}

function finish(run, statusId, result) {
    run.setAll({durableStatusId: statusId, nextDueMs: null, endTime: ec.user.nowTimestamp, hasError: statusId === "SjdrFailed" ? "Y" : "N",
        results: JSON.stringify(result)})
    save(run)
    return statusId
}

function cancel(jobRunId, requestId) {
    const run = owned(jobRunId, true)
    const {row, duplicate} = receipt.claim(key("cancel#Workflow", requestId, [jobRunId]))
    if (duplicate) return JSON.parse(row.resultJson).statusId
    const statusId = run.durableStatusId === queued ? finish(run, "SjdrCanceled", {}) : run.durableStatusId
    receipt.complete(row, JSON.stringify({statusId}), RUN, jobRunId)
    return statusId
}

function deliver(jobRunId) {
    const run = owned(jobRunId, true)
    if (run.durableStatusId !== queued) return run.durableStatusId
    const {service, version, recordId, deadline} = JSON.parse(run.parameters)
    const now = Number(ec.user.nowTimestamp)
    if (deadline != null && now >= deadline) return finish(run, "SjdrFailed", {reasonCode: "DEADLINE_EXCEEDED"})
    if (run.nextDueMs != null && Number(run.nextDueMs) > now) throw new Error("Workflow is not due")
    const current = registration(run.jobName, false)
    if (!current || current.service !== service || current.version !== version) return finish(run, "SjdrFailed", {reasonCode: "definitionChanged"})
    run.set("startTime", ec.user.nowTimestamp)
    const out = ec.service.sync().name(service).parameters({jobRunId, recordId}).generic(true).throwOnError(true).call()
    // Only explicitly safe output is exposed. A thrown error rolls back the action and retains the outbox entry.
    if (out?.reasonCode) return finish(run, "SjdrFailed", {reasonCode: out.reasonCode})
    return finish(run, "SjdrDone", {resultId: out?.resultId || null})
}

;({start, retry, read, find, cancel, deliver})
