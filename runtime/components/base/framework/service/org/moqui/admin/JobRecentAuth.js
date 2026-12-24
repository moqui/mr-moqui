// A person who makes a job, or changes what it runs, confirms who they are (docs/security/Recent-Auth.md): the schedule runs
// it with nobody signed in and authorization off, so it can do whatever its service can and asks nobody. The rule of
// Security.eecas.xml's RecentAuthJob*, on every write of a job, one of its parameters or one it runs as, whatever screen,
// service or tool makes it. Its schedule, a pause, how it retries, what it keeps and whom it tells do not ask, nor does
// removing it. A write with authorization disabled answers for itself (an agent's trigger, the Geo data refresh, a queued
// call), but for a job of a service that asks (UserSecurityChecks.assertJobChange).
const {text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const JOB = "moqui.service.job.ServiceJob", PARAMETER = "moqui.service.job.ServiceJobParameter"
// The services that sign in, for a scheduled run, as one of the job's users: such a row says whom it runs as
// (moqui-tools etl/service.rs sign_in_owner, geo/service.rs sign_in_job_user).
const RUNS_AS_ITS_USER = ["org.moqui.dev.EtlServices.run#EtlMapping", "org.moqui.maps.GeoDataServices.import#GeoData",
    "org.moqui.maps.GeoDataServices.run#GeoDataRefresh"]
const stored = (entity, fields) => ec.entity.find(entity).condition(fields).useCache(false).disableAuthz().one()
const changes = (value, before, name) => value.isFieldSet(name) && text(value.get(name)) !== text(before?.get(name))
// a job's row may write the name as x.y.run#Thing, x.y.run-Thing or x.y.runThing
const plain = name => text(name).replace(/[#-]/, "")
const runsAsItsUser = jobName => {
    const serviceName = plain(stored(JOB, {jobName})?.serviceName)
    return RUNS_AS_ITS_USER.some(name => plain(name) === serviceName)
}

function changesWhatRuns(entity, value, operation) {
    const jobName = value.get("jobName")
    if (entity === "ServiceJobUser") return operation === "create" && runsAsItsUser(jobName)
    if (operation === "create") return true
    if (entity === "ServiceJob") return operation === "update" && changes(value, stored(JOB, {jobName}), "serviceName")
    const before = stored(PARAMETER, {jobName, parameterName: value.get("parameterName")})
    return operation === "delete" ? !!before : changes(value, before, "parameterValue")
}
// whether the write asks: with nobody signed in, as the server's own and a seed load's, there is nobody to ask
const asks = (entity, value, operation) =>
    !!ec.user.userId && !UserSecurityChecks.seedLoadRunning() && changesWhatRuns(entity, value, operation)

;({asks, runsAsItsUser})
