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
            const outbox = ec.entity.find("moqui.service.job.ServiceOutbox").condition("serviceName", prefix + "start#Workflow").count()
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
        outbox > 0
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
        const dispatches = () => ec.entity.find("moqui.service.job.ServiceOutbox").condition("serviceName", prefix + "start#Workflow").count()
        const before = dispatches()
        const admitted = isolated(() => {
            const {jobRunId} = start(key, "EX_100")
            return {jobRunId, count: dispatches()}
        })
        return {before, admitted, after: dispatches(), runs: rows().condition("jobRunId", admitted.jobRunId).count(),
            receipts: ec.entity.find(receipt).condition({receiptKind: "workflow", callerKey: key}).count()}
    },
    then({before, admitted, after, runs, receipts}) {
        admitted.count == before + 1
        after == before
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
        return {run: get(row.jobRunId), pending: ec.entity.find("moqui.service.job.ServiceOutbox")
            .condition("serviceName", prefix + "start#Workflow").count()}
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
