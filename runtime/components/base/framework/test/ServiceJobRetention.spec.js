// Run with ./moq test framework --spec ServiceJobRetention
const jobName = "SPEC_JOB_RETENTION"
const job = "moqui.service.job.ServiceJob"
const run = "moqui.service.job.ServiceJobRun"
const serviceName = "org.moqui.impl.ServiceServices.clean#ServiceJobRun"
const day = 86400000
// Keep the purge cutoff well before other specs' run history.
const now = Date.UTC(2000, 0, 1)

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.user.setEffectiveTime(now)
        ec.entity.makeValue(job).setAll({jobName, serviceName, paused: "Y"}).create()
    },
    cleanupSpec() {
        ec.entity.find(run).condition("jobName", jobName).deleteAll()
        ec.entity.find(job).condition("jobName", jobName).deleteAll()
        ec.user.setEffectiveTime(null)
        ec.artifactExecution.enableAuthz()
    }
})

feature("retain unfinished runs and count the retention period from completion", {
    when() {
        const record = (suffix, started, ended) => {
            const row = ec.entity.makeValue(run).setAll({jobName, jobRunId: jobName + suffix, startTime: now - started * day})
            if (ended != null) row.set("endTime", now - ended * day)
            row.create()
        }
        record("_WAIT", 31, null)
        record("_RECENT", 32, 1)
        record("_CUTOFF", 32, 30)
        record("_EXPIRED", 32, 31)
        ec.service.sync().name(serviceName).parameter("daysToKeep", 30).call()
        const rows = ec.entity.find(run).condition("jobName", jobName).orderBy("jobRunId").list()
        return {remaining: Array.from(rows, row => row.jobRunId)}
    },
    then({remaining}) {
        remaining == [jobName + "_CUTOFF", jobName + "_RECENT", jobName + "_WAIT"]
    }
})
