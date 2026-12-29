// The purge jobs of visits and the audit log (plans/archive/Data-Model-Review2.md step 2): what they keep by default, and what a
// retention removes.
const VISIT = "moqui.server.Visit"
const LOG = "moqui.entity.EntityAuditLog"
const DAY = 86400000
const run = (name, parameters) => ec.service.sync().name(name).parameters(parameters).disableAuthz().call()
const find = (entityName, fields) => ec.entity.find(entityName).condition(fields).useCache(false).disableAuthz()
const visit = (visitId, days) =>
    ec.entity.makeValue(VISIT).setAll({visitId, initialRequest: "purge spec", fromDate: new Date(Date.now() - days * DAY)}).create()
const visits = () => Array.from(find(VISIT, {initialRequest: "purge spec"}).orderBy("visitId").list()).map(row => row.visitId)
const log = (auditHistorySeqId, changedEntityName, days) =>
    ec.entity.makeValue(LOG).setAll({auditHistorySeqId, changedEntityName, changedFieldName: "testMedium", pkPrimaryValue: "PURGE",
        changedDate: new Date(Date.now() - days * DAY)}).create()
const logs = () => Array.from(find(LOG, {pkPrimaryValue: "PURGE"}).orderBy("auditHistorySeqId").list()).map(row => row.auditHistorySeqId)

spec({
    setupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.security.UserAccount").setAll({userId: "SPEC_PURGE_NONE", username: "spec.purge.none"}).create()
        visit("PURGE_V1", 40)
        visit("PURGE_V2", 40)
        visit("PURGE_V3", 1)
        // a login keeps its visit
        ec.entity.makeValue("moqui.security.UserLoginHistory").setAll({userLoginHistoryId: "PURGE_LOGIN", userId: "EX_JOHN_DOE",
            visitId: "PURGE_V2", fromDate: new Date(Date.now() - 40 * DAY), successfulLogin: "Y"}).create()
        log("PURGE_A1", "moqui.test.TestEntity", 40)
        log("PURGE_A2", "moqui.test.TestEntity", 1)
        log("PURGE_A3", "moqui.test.Foo", 40)
    },
    cleanupSpec() {
        find("moqui.security.UserLoginHistory", {userId: "SPEC_PURGE_NONE"}).deleteAll()
        find("moqui.security.UserLoginHistory", {userLoginHistoryId: "PURGE_LOGIN"}).deleteAll()
        find("moqui.security.UserAccount", {userId: "SPEC_PURGE_NONE"}).deleteAll()
        find(VISIT, {initialRequest: "purge spec"}).deleteAll()
        // the audit log is create-only: what is left goes the way the purge takes it
        run("org.moqui.admin.AuditServices.purge#EntityAuditLog", {daysToKeep: 30, entityNames: "moqui.test.TestEntity,moqui.test.Foo"})
        ec.artifactExecution.enableAuthz()
    }
})

feature("with the jobs' own parameters every visit and audit row is kept", {
    when() {
        const parameters = jobName => Object.fromEntries(Array.from(find("moqui.service.job.ServiceJobParameter", {jobName}).list())
            .map(row => [row.parameterName, row.parameterValue]))
        return {
            visits: run("org.moqui.impl.ServerServices.purge#Visit", parameters("purge_Visit_daily")).visitsRemoved,
            logs: run("org.moqui.admin.AuditServices.purge#EntityAuditLog", parameters("purge_EntityAuditLog_daily")).recordsRemoved,
            // days with no entity named keep the audit log too
            unnamed: run("org.moqui.admin.AuditServices.purge#EntityAuditLog", {daysToKeep: 30}).recordsRemoved
        }
    },
    then(removed) {
        Number(removed.visits) == 0
        Number(removed.logs) == 0
        Number(removed.unnamed) == 0
        visits() == ["PURGE_V1", "PURGE_V2", "PURGE_V3"]
        logs() == ["PURGE_A1", "PURGE_A2", "PURGE_A3"]
    }
})

feature("a retention removes the old visits nothing refers to, and the old audit rows of the entities named", {
    when() {
        run("org.moqui.impl.ServerServices.purge#Visit", {daysToKeep: 30})
        run("org.moqui.admin.AuditServices.purge#EntityAuditLog", {daysToKeep: 30, entityNames: "moqui.test.TestEntity, no.such.Entity"})
    },
    then() {
        visits() == ["PURGE_V2", "PURGE_V3"]
        logs() == ["PURGE_A2", "PURGE_A3"]
        !ec.message.hasError()
    }
})

feature("a signed-in user with no right to manage operations purges no audit row", {
    when() {
        const before = logs()
        ec.user.internalLoginUser("spec.purge.none")
        try {
            run("org.moqui.admin.AuditServices.purge#EntityAuditLog", {daysToKeep: 30, entityNames: "moqui.test.Foo"})
            return {before, error: ec.message.getErrorsString()}
        } finally {
            ec.message.clearErrors()
            ec.user.logoutUser()
        }
    },
    then({before, error}) {
        error.includes("ADMIN_OPERATION_MANAGE")
        logs() == before
    }
})
