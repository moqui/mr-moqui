// Whether what people use on this server works, org.moqui.admin.ServiceStatusServices (IronStone HOME's HC-LAB; ServiceStatus.js): the
// same closed list for whoever is signed in, each with one of four states and times and nothing else; outgoing mail is set up at best;
// backups work only while a run wrote its archive and another follows, whatever the reader may read of them; an answer is kept for a
// while; and nobody asks who is not signed in, nor asks for one line by its service.
// Run: ./moq test framework --spec AdminServiceStatus
const S = "org.moqui.admin.ServiceStatusServices."
const JOB = "backup_EmbeddedDatabase_daily"
const RUN = "moqui.service.job.ServiceJobRun"
const USER = "SPEC_SVC_STATUS"
const hour = 3600000

const find = (entityName, conditions = {}) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const change = (entityName, key, fields) => {
    const row = find(entityName, key).one()
    row.setFields(fields, true, null, null)
    row.update()
}
const clearRuns = () => {
    find("moqui.service.job.ServiceJobRunLock", {jobName: JOB}).deleteAll()
    find(RUN, {jobName: JOB}).deleteAll()
}
let seq = 0
function recordRun(startedAgo, fields) {
    const startTime = Number(ec.user.nowTimestamp) - startedAgo
    make(RUN, {jobRunId: "SPEC_SVC_R" + ++seq, jobName: JOB, startTime, endTime: startTime + 2000, hasError: "N", ...fields})
}
const written = {results: JSON.stringify({archivePath: "/var/moqui/backup/moqui-20261110T020000Z-d.dump", backupKind: "dump", bytesWritten: 4096, mirrored: "N", skipped: "N"})}
function invoke(name, parameters = {}) {
    try {
        const out = ec.service.sync().name(S + name).parameters(parameters).call() || {}
        return {...out, error: ec.message.hasError() ? ec.message.getErrorsString() : ""}
    } catch (e) {
        return {error: String(e.message || e)}
    } finally {
        ec.message.clearErrors()
    }
}
// As the person with no permission of the server's, with authorization on
function asPerson(action) {
    ec.user.internalLoginUser("spec.svc.status")
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.user.internalLoginUser("john.doe")
        signedInAgo()
        ec.artifactExecution.disableAuthz()
    }
}
const kept = () => ec.cache.getCache("moqui.admin.service.status")
const lines = () => Array.from(asPerson(() => invoke("get#ServiceStatus")).serviceList || [])
// The line read now, not the one kept
const line = serviceKey => {
    kept().clear()
    return lines().find(row => row.serviceKey === serviceKey)
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: USER, username: "spec.svc.status", userFullName: "Spec service status"})
        clearRuns()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        clearRuns()
        kept().clear()
        find("moqui.security.UserAccount", {userId: USER}).deleteAll()
    }
})

feature("whoever is signed in has the closed list, with a state and times and nothing else; nobody else has it", {
    when() {
        kept().clear()
        const list = lines()
        const one = asPerson(() => invoke("read#ServiceLine", {serviceKey: "backup"}))
        const unchecked = asPerson(() => {
            ec.artifactExecution.disableAuthz()
            return invoke("read#ServiceLine", {serviceKey: "backup"})
        })
        ec.user.logoutUser()
        const stranger = invoke("get#ServiceStatus")
        ec.user.internalLoginUser("john.doe")
        return {list, one, unchecked, stranger}
    },
    then({list, one, unchecked, stranger}) {
        list.map(row => row.serviceKey).join() == "pages,sync,mailOut,comms,media,maps,backup"
        list.every(row => ["working", "notWorking", "notSetUp", "notKnown"].includes(row.state)) == true
        list.every(row => Object.keys(row).sort().join() === "checkedDate,isSetUp,lastSuccessDate,serviceKey,state") == true
        list.every(row => Number(row.checkedDate) > 0) == true
        list[0].state == "working"
        one.error.includes("not authorized") == true
        unchecked.error.includes("PERMISSION_DENIED") == true
        stranger.error.includes("PERMISSION_DENIED") == true
        stranger.serviceList == null
    }
})

feature("a mail server that is set is set up, never working", {
    when() {
        const key = {emailServerId: "SYSTEM"}
        const before = find("moqui.basic.email.EmailServer", key).one().smtpHost ?? null
        try {
            change("moqui.basic.email.EmailServer", key, {smtpHost: null})
            const none = line("mailOut")
            change("moqui.basic.email.EmailServer", key, {smtpHost: "mail.example.com"})
            return {none, set: line("mailOut")}
        } finally {
            change("moqui.basic.email.EmailServer", key, {smtpHost: before})
        }
    },
    then({none, set}) {
        none.state == "notSetUp"
        none.isSetUp == false
        set.state == "notKnown"
        set.isSetUp == true
    }
})

feature("backups work while the last run wrote its archive and another follows; the last good one is told in each state", {
    when() {
        const key = {jobName: JOB}
        const JOBS = "moqui.service.job.ServiceJob"
        const job = find(JOBS, key).one().getMap()
        const out = {}
        try {
            clearRuns()
            out.paused = line("backup")
            recordRun(5 * hour, written)
            out.pausedAfterOne = line("backup")
            // on a schedule that is not reached while the spec runs
            change(JOBS, key, {paused: "N", cronExpression: "0 0 3 1 1 ? 2099"})
            out.scheduled = line("backup")
            recordRun(4 * hour, {hasError: "Y", errors: "moqui: pg_dump exited with status 1"})
            out.failed = line("backup")
            out.text = JSON.stringify(lines())
            clearRuns()
            recordRun(80 * hour, written)
            out.old = line("backup")
            // the answer that is kept: a run since then does not show yet
            recordRun(hour, written)
            out.kept = lines().find(row => row.serviceKey === "backup")
        } finally {
            change(JOBS, key, {paused: job.paused, cronExpression: job.cronExpression})
            clearRuns()
        }
        return out
    },
    then(out) {
        out.paused.state == "notSetUp"
        out.paused.lastSuccessDate == null
        out.pausedAfterOne.state == "notWorking"
        out.scheduled.state == "working"
        Number(out.scheduled.lastSuccessDate) > 0
        out.failed.state == "notWorking"
        Number(out.failed.lastSuccessDate) == Number(out.scheduled.lastSuccessDate)
        out.text.includes("pg_dump") == false
        out.text.includes("/var/moqui") == false
        out.old.state == "notWorking"
        out.kept.state == "notWorking"
    }
})
