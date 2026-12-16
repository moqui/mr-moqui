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

function registration(jobName) {
    const job = ec.entity.find("moqui.service.job.ServiceJob").condition("jobName", jobName).disableAuthz().one()
    if (!job || !/^WF_[A-Za-z0-9_]+$/.test(jobName) || job.paused === "Y" || job.cronExpression || job.queuedCall ||
        !/^[A-Za-z0-9_.]+\.WorkflowServices\.execute#[A-Za-z0-9_]+$/.test(job.serviceName))
        throw new Error("Workflow is not registered or is paused")
    return job.serviceName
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

function start(jobName, requestId, input) {
    const userId = actor()
    const service = registration(jobName)
    const recordId = input.recordId
    if (Object.keys(input).length !== 1 || typeof recordId !== "string" || !recordId.trim() || recordId.length > 40)
        throw new Error("Workflow input must contain only a recordId of up to 40 characters")
    const {row, duplicate} = receipt.claim(key("start#Workflow", requestId, [jobName, recordId]))
    if (duplicate) {
        if (!row.completedDate || !row.resultRecordId) throw new Error("Workflow admission is incomplete")
        owned(row.resultRecordId, false)
        return {jobRunId: row.resultRecordId, acceptedDate: row.createdDate, repeated: true}
    }
    const run = ec.entity.makeValue(RUN)
    run.setSequencedIdPrimary()
    run.setAll({jobName, userId, durableStatusId: queued, parameters: JSON.stringify({service, recordId})})
    save(run, true)
    receipt.complete(row, JSON.stringify({jobRunId: run.jobRunId}), RUN, run.jobRunId)
    return {jobRunId: run.jobRunId, acceptedDate: row.createdDate, repeated: false}
}

function read(jobRunId) {
    const run = owned(jobRunId, false)
    return {statusId: run.durableStatusId, startTime: run.startTime, endTime: run.endTime,
        result: run.results ? JSON.parse(run.results) : {}}
}

function finish(run, statusId, result) {
    run.setAll({durableStatusId: statusId, endTime: ec.user.nowTimestamp, hasError: statusId === "SjdrFailed" ? "Y" : "N",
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
    const {service, recordId} = JSON.parse(run.parameters)
    if (registration(run.jobName) !== service) return finish(run, "SjdrFailed", {reasonCode: "definitionChanged"})
    run.set("startTime", ec.user.nowTimestamp)
    const out = ec.service.sync().name(service).parameters({jobRunId, recordId}).generic(true).throwOnError(true).call()
    // Only explicitly safe output is exposed. A thrown error rolls back the action and retains the outbox entry.
    if (out?.reasonCode) return finish(run, "SjdrFailed", {reasonCode: out.reasonCode})
    return finish(run, "SjdrDone", {resultId: out?.resultId || null})
}

;({start, read, cancel, deliver})
