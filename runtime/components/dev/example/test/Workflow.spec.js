// ./moq test example --spec Workflow
// Exercise the command and the outbox's delivery service in one transaction, before asynchronous delivery can race it.
const prefix = "org.moqui.workflow.WorkflowServices."
const jobName = "WF_SpecExample"
const job = "moqui.service.job.ServiceJob"
const run = "moqui.service.job.ServiceJobRun"
const receipt = "moqui.service.OperationReceipt"
const start = (requestId, recordId) => call(prefix + "start#Workflow", {jobName, requestId, input: {recordId}})
const get = jobRunId => call(prefix + "get#Workflow", {jobRunId})
const deliver = jobRunId => call(prefix + "deliver#Workflow", {jobRunId})
const rows = () => ec.entity.find(run).condition("jobName", jobName)
const workflow = () => ec.resource.script("component://framework/service/org/moqui/workflow/Workflow.js")

// Other workflow deliveries can finish while this fixture runs. Count only this admission's dispatch.
function pendingDeliveries(jobRunId) {
    const pending = ec.entity.find("moqui.service.job.ServiceOutbox").condition("serviceName", prefix + "start#Workflow").list()
    return Array.from(pending).filter(entry => {
        const result = JSON.parse(entry.queuedCall).results
        return result?.jobRunId === jobRunId && result.repeated === false
    }).length
}

// Roll back manual delivery fixtures so no asynchronous rule races cleanup.
function isolated(action) {
    const suspended = ec.transaction.suspend()
    try {
        const began = ec.transaction.begin(30)
        try {
            return action()
        } finally {
            ec.transaction.rollback(began, "Discard workflow fixture", null)
        }
    } finally {
        if (suspended) ec.transaction.resume()
    }
}

spec({
    dependsOn: ["WorkflowAdmission"],
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        for (const row of Array.from(rows().list())) {
            ec.entity.find(receipt).condition({receiptKind: "workflow", resultRecordId: row.jobRunId}).deleteAll()
        }
        rows().deleteAll()
        ec.entity.find(job).condition("jobName", jobName).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a lost reply recovers the same workflow and a second delivery preserves the committed result", {
    when() {
        return isolated(() => {
            const before = rows().count()
            const first = start("spec-workflow-replay", "EX_100")
            const again = start("spec-workflow-replay", "EX_100")
            const pending = get(first.jobRunId)
            const outbox = pendingDeliveries(first.jobRunId)
            const done = deliver(again.jobRunId)
            const replay = deliver(first.jobRunId)
            const current = get(first.jobRunId)
            return {first, again, pending, done, replay, current, outbox, added: rows().count() - before}
        })
    },
    then({first, again, pending, done, replay, current, outbox, added}) {
        first.repeated == false
        again.repeated == true
        first.jobRunId == again.jobRunId
        first.acceptedDate != null
        first.acceptedDate == again.acceptedDate
        added == 1
        outbox == 1
        pending.statusId == "SjdrQueued"
        done.statusId == "SjdrDone"
        replay.statusId == "SjdrDone"
        current.result.resultId == "EX_100"
        current.startTime != null
        current.endTime != null
    }
})

feature("cancellation wins over a late delivery and cannot be reused against a different request", {
    when() {
        return isolated(() => {
            const {jobRunId} = start("spec-workflow-stop", "EX_101")
            const args = {jobRunId, requestId: "spec-workflow-cancel"}
            const cancel = call(prefix + "cancel#Workflow", args)
            const again = call(prefix + "cancel#Workflow", args)
            const late = deliver(jobRunId)
            assert.throws(() => workflow().start(jobName, "spec-workflow-stop", {recordId: "EX_102"}), /another operation/)
            return {cancel, again, late, row: rows().condition("jobRunId", jobRunId).one().getMap()}
        })
    },
    then({cancel, again, late, row}) {
        cancel.statusId == "SjdrCanceled"
        again.statusId == "SjdrCanceled"
        late.statusId == "SjdrCanceled"
        row.startTime == null
        row.endTime != null
    }
})

feature("an ordinary service job and unexpected arguments cannot select an action", {
    expect() {
        assert.throws(() => workflow().start("clean_ServiceJobRun_daily", "unsafe", {recordId: "EX_100"}), /not registered/)
        assert.throws(() => workflow().start(jobName, "extra", {recordId: "EX_100", serviceName: "other"}), /only a recordId/)
    }
})

feature("rollback discards the request, job and dispatch together", {
    when() {
        const key = "spec-workflow-abort"
        const admitted = isolated(() => {
            const {jobRunId} = start(key, "EX_100")
            return {jobRunId, count: pendingDeliveries(jobRunId)}
        })
        return {admitted, after: pendingDeliveries(admitted.jobRunId), runs: rows().condition("jobRunId", admitted.jobRunId).count(),
            receipts: ec.entity.find(receipt).condition({receiptKind: "workflow", callerKey: key}).count()}
    },
    then({admitted, after, runs, receipts}) {
        admitted.count == 1
        after == 0
        runs == 0
        receipts == 0
    }
})

feature("another user's run cannot be read, executed or cancelled", {
    expect() {
        isolated(() => {
            const jobRunId = "SPEC_OTHER_OWNER"
            ec.entity.makeValue(run).setAll({jobRunId, jobName, userId: "other", durableStatusId: "SjdrQueued"}).create()
            const api = workflow()
            assert.throws(() => api.read(jobRunId), /Workflow not found/)
            assert.throws(() => api.deliver(jobRunId), /Workflow not found/)
            assert.throws(() => api.cancel(jobRunId, "other"), /Workflow not found/)
            return true
        })
    }
})

feature("the commit rule delivers without a manual call and removes its outbox entry", {
    when() {
        const row = rows().one()
        return {run: get(row.jobRunId), pending: pendingDeliveries(row.jobRunId)}
    },
    then(out) {
        out.run.statusId == "SjdrDone"
        out.run.result.resultId == "EX_100"
        out.pending == 0
    }
})

feature("a handler rejection is terminal and returns only its reason", {
    when() {
        return isolated(() => {
            const {jobRunId} = start("spec-workflow-missing", "NO_SUCH_EXAMPLE")
            deliver(jobRunId)
            const replay = deliver(jobRunId)
            return {replay, current: get(jobRunId)}
        })
    },
    then({replay, current}) {
        replay.statusId == "SjdrFailed"
        current.statusId == "SjdrFailed"
        current.result == {reasonCode: "missingRecord"}
    }
})

feature("a delayed action cannot run early or reuse the request with a different window", {
    expect() {
        isolated(() => {
            const input = {recordId: "EX_100"}
            const notBefore = "4102444800000"
            const {jobRunId} = call(prefix + "start#Workflow", {jobName, requestId: "future", input, notBefore})
            const api = workflow()
            assert.throws(() => api.deliver(jobRunId), /not due/)
            assert.throws(() => api.start(jobName, "future", input, "4102444800001"), /another operation/)
            assert.equal(get(jobRunId).statusId, "SjdrQueued")
            return true
        })
    }
})

feature("an expired workflow ends before the handler runs", {
    when() {
        return isolated(() => {
            const {jobRunId} = call(prefix + "start#Workflow", {jobName, requestId: "expired",
                input: {recordId: "EX_100"}, deadlineDate: "1000"})
            deliver(jobRunId)
            return get(jobRunId)
        })
    },
    then(current) {
        current.statusId == "SjdrFailed"
        current.result.reasonCode == "DEADLINE_EXCEEDED"
        current.startTime == null
        current.attemptCount == 0
    }
})

feature("workflow pages are bounded and resume after the previous ID", {
    when() {
        return isolated(() => {
            start("page1", "EX_100")
            start("page2", "EX_101")
            const first = call(prefix + "find#Workflow", {jobName, limit: 1})
            const next = call(prefix + "find#Workflow", {jobName, limit: 1, afterId: first.nextCursor})
            return {first, next}
        })
    },
    then({first, next}) {
        first.runs.length == 1
        next.runs.length == 1
        first.nextCursor == first.runs[0].jobRunId
        first.runs[0].jobRunId != next.runs[0].jobRunId
    }
})

feature("a paused registration still replays a prior receipt", {
    when() {
        return isolated(() => {
            const first = start("paused-admission", "EX_100")
            const definition = ec.entity.find(job).condition("jobName", jobName).one()
            definition.set("paused", "Y").update()
            const again = start("paused-admission", "EX_100")
            assert.throws(() => workflow().start(jobName, "new-while-paused", {recordId: "EX_100"}), /paused/)
            return {first, again}
        })
    },
    then({first, again}) {
        again.jobRunId == first.jobRunId
        again.repeated == true
    }
})

feature("a queued action with no pinned version needs reconciliation", {
    when() {
        return isolated(() => {
            const {jobRunId} = start("legacy-definition", "EX_100")
            const row = ec.entity.find(run).condition("jobRunId", jobRunId).one()
            const parameters = JSON.parse(row.parameters)
            delete parameters.version
            row.set("parameters", JSON.stringify(parameters)).update()
            deliver(jobRunId)
            deliver(jobRunId)
            return get(jobRunId)
        })
    },
    then(current) {
        current.statusId == "SjdrFailed"
        current.result.reasonCode == "definitionChanged"
        current.startTime == null
    }
})

feature("a retry creates one distinct action and preserves the prior failure", {
    when() {
        return isolated(() => {
            const {jobRunId} = start("failed-before-retry", "NO_SUCH_EXAMPLE")
            const args = {jobRunId, requestId: "one-retry", reason: "recordUpdated"}
            assert.throws(() => workflow().retry(jobRunId, args.requestId, args.reason), /resolved failure/)
            deliver(jobRunId)
            const first = call(prefix + "retry#Workflow", args)
            const again = call(prefix + "retry#Workflow", args)
            assert.throws(() => workflow().retry(jobRunId, args.requestId, "different"), /another operation/)
            assert.throws(() => workflow().retry(jobRunId, "second-retry", args.reason), /already has a retry/)
            return {jobRunId, first, again, original: get(jobRunId), next: get(first.jobRunId)}
        })
    },
    then({jobRunId, first, again, original, next}) {
        first.jobRunId != jobRunId
        first.repeated == false
        again.jobRunId == first.jobRunId
        again.repeated == true
        original.statusId == "SjdrFailed"
        original.result.reasonCode == "missingRecord"
        original.result.retryJobRunId == first.jobRunId
        next.statusId == "SjdrQueued"
    }
})
