// The operations that ask a person for a sign-in of the last five minutes (docs/security/Recent-Auth.md; ASVS 7.5.3), each
// refused where it is done, whatever calls it, without one, and done or let past the question with one: a data export, a
// backup, the SQL Runner as it is opened, a component deploy and a grant of access. john.doe may do each of them. What
// asks nobody is here too: work with authorization off, a grant a rule gives, and the end of one. It does not show the
// browser's question before a form is sent (webroot's moqui-html client spec) nor a schedule's run
// (crates/moqui-core service/recent_auth_tests.rs, with the command line's opening in crates/moqui-host term/access_tests.rs
// and a conf edit in crates/moqui-devkit deploy/conf_edit_tests.rs).
// Run: ./moq test framework --spec RecentAuthOperations
const REFUSAL = "Confirm it is you"
const ADMIN = "org.moqui.admin."
const GROUP = "SPEC_RA", USER = "SPEC_RA_USER", PERMISSION = "SPEC_RA_VIEW", JOB = "backup_EmbeddedDatabase_daily"
const MEMBER = "moqui.security.UserGroupMember"
const GRANT = "moqui.security.UserGroupPermission"

const sys = work => {
    const was = ec.artifactExecution.disableAuthz()
    try {
        return work()
    } finally {
        if (!was) ec.artifactExecution.enableAuthz()
    }
}
const rows = (entity, fields) => sys(() => ec.entity.find(entity).condition(fields).useCache(false).list().length)
const make = (entity, fields) => sys(() => ec.entity.makeValue(entity).setFields(fields, true, null, null).create())
// what a call as from the Tools app answers, its errors in told
const tried = work => {
    let out = null
    let thrown = ""
    ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
        try {
            out = work()
        } catch (e) {
            thrown = String(e.message || e)
        }
    })
    const told = thrown + String(ec.message.errorsString || "")
    ec.message.clearAll()
    return {out, told, asked: told.includes(REFUSAL)}
}
const service = (name, parameters = {}) => tried(() => ec.service.sync().name(name).parameters(parameters).call())
// john.doe with a sign-in that many minutes ago (null: by no password)
const signIn = minutes => {
    ec.user.logoutUser()
    ec.user.internalLoginUser("john.doe")
    signedInAgo(minutes)
}
// each of the calls without a recent sign-in, then with one
const both = calls => {
    const run = () => Object.fromEntries(Object.entries(calls).map(([name, call]) => [name, call()]))
    signIn(6)
    const stale = run()
    signIn(1)
    return {stale, recent: run()}
}
const named = (found, asked) =>
    Object.keys(found)
        .filter(name => found[name].asked !== asked)
        .map(name => name + ": " + found[name].told)
        .join("; ")

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        make("moqui.security.UserAccount", {userId: USER, username: "spec.ra", userFullName: "Spec recent sign-in"})
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Spec recent sign-in", groupTypeEnumId: "UgtCustomTeam"})
        make("moqui.security.UserPermission", {userPermissionId: PERMISSION, description: "Spec recent sign-in"})
    },
    cleanupSpec() {
        signIn(0)
        sys(() => {
            for (const entity of ["moqui.security.ArtifactAuthz", GRANT, MEMBER, "moqui.security.UserGroup"])
                ec.entity.find(entity).condition({userGroupId: GROUP}).deleteAll()
            ec.entity.find("moqui.security.UserPermission").condition({userPermissionId: PERMISSION}).deleteAll()
            ec.entity.find("moqui.security.UserAccount").condition({userId: USER}).deleteAll()
            ec.entity.find("moqui.service.job.ServiceJobParameter").condition({jobName: JOB, parameterName: "daysToKeep"}).deleteAll()
            const file = ec.resource.getLocationReference("runtime://db/snapshot/SpecRecentAuth.zip")
            if (file.getExists()) file.delete()
        })
    }
})

// ==== exports
feature("an export of records asks: a snapshot, a transfer's file, and the data grid's", {
    when() {
        const grid = {source: {type: "entity", entityName: "moqui.basic.Uom"}, format: "csv"}
        return both({
            snapshot: () =>
                service("org.moqui.impl.EntityServices.export#EntityDataSnapshot", {
                    entitiesToInclude: "moqui.basic.Uom",
                    baseFilename: "SpecRecentAuth"
                }),
            transfer: () => service(ADMIN + "DataTransferServices.run#ExportRequest", {targetId: "messageTranslationsExport", option1: "zz"}),
            grid: () => service("org.moqui.dev.DatabaseServices.export#DataGrid", grid)
        })
    },
    then({stale, recent}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(named(recent, false) === "", named(recent, false))
        assert(Number(recent.snapshot.out?.recordsWritten) > 0 && stale.snapshot.out?.recordsWritten == null, JSON.stringify([recent.snapshot, stale.snapshot]))
        assert(recent.grid.out?.location && !stale.grid.out?.location, recent.grid.told)
    }
})

// ==== backups
feature("a backup asks, however it is started, and so does a change of where backups go", {
    when() {
        const found = both({
            // the schedule's parameters, which say what is kept and where
            parameter: () =>
                tried(() =>
                    ec.entity
                        .makeValue("moqui.service.job.ServiceJobParameter")
                        .setFields({jobName: JOB, parameterName: "daysToKeep", parameterValue: "30"}, true, null, null)
                        .createOrUpdate()
                )
        })
        const runs = () => rows("moqui.service.job.ServiceJobRun", {jobName: JOB})
        const before = runs()
        signIn(6)
        found.starts = {
            asked: service(ADMIN + "BackupServices.run#Backup", {reason: "Spec"}),
            start: service(ADMIN + "BackupServices.start#BackupRun"),
            byName: service("org.moqui.impl.ServerServices.backup#EmbeddedDatabase"),
            job: tried(() => ec.service.job(JOB).run())
        }
        return Object.assign(found, {made: runs() - before})
    },
    // a backup taken with a recent sign-in is AdminBackups'
    then({stale, recent, starts, made}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(named(starts, true) === "" && made === 0, named(starts, true))
        assert(recent.parameter.told === "", recent.parameter.told)
    }
})

// ==== sql
feature("the SQL Runner asks as it is opened and not at each run, and a run that opened nothing is refused", {
    when() {
        const D = "org.moqui.dev.DatabaseServices."
        const run = () => service(D + "run#Sql", {sqlText: "SELECT 1"})
        const grid = () => service(D + "get#DataGridRows", {source: {type: "sql", sqlText: "SELECT 1 AS one"}, page: 1, size: 5})
        const open = () => service(D + "open#SqlRunner")
        const asks = () => service(D + "check#SqlRunner").out.asks
        signIn(6)
        const stale = {run: run(), grid: grid(), open: open()}
        const page = {before: asks()}
        signIn(1)
        const opened = open()
        // half an hour into the work
        signedInAgo(30)
        const later = {run: run(), grid: grid()}
        page.after = asks()
        // another session of the same user
        signIn(6)
        const other = run()
        return {stale, page, opened, later, other}
    },
    then({stale, page, opened, later, other}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(page.before === true && page.after === false, JSON.stringify(page))
        assert(opened.out.opened === true && opened.told === "", opened.told)
        assert(named(later, false) === "" && later.run.out.results[0].records.length === 1, named(later, false) + later.run.told)
        assert(other.asked, other.told)
    }
})

// ==== deploy
feature("a component is loaded, given its data again and removed only after the question", {
    when() {
        const C = "org.moqui.dev.ComponentServices."
        const componentName = "spec-none-such"
        return both({
            load: () => service(C + "load#Component", {componentName, mode: "now"}),
            data: () => service(C + "load#ComponentData", {componentName, dataTypes: ["seed"]}),
            remove: () => service(C + "remove#Component", {componentName}),
            deploy: () => service(C + "deploy#Component", {componentName, mode: "now"}),
            update: () => service(C + "update#Component", {componentName, mode: "now"})
        })
    },
    then({stale, recent}) {
        assert(named(stale, true) === "", named(stale, true))
        // past the question, there is no such component
        assert(named(recent, false) === "", named(recent, false))
        assert(Object.values(recent).every(found => found.told !== ""), JSON.stringify(recent))
    }
})

// ==== grants
feature("who gives access is asked, whatever writes it, and who ends it is not", {
    when() {
        const A = ADMIN + "AccessServices."
        const fromDate = 1000
        const found = both({
            membership: () => service(A + "store#Membership", {userGroupId: GROUP, userId: USER, reason: "Spec"}),
            memberRow: () => service("create#" + MEMBER, {userGroupId: GROUP, userId: "EX_JOHN_DOE", fromDate}),
            permission: () => service("create#" + GRANT, {userGroupId: GROUP, userPermissionId: PERMISSION, fromDate}),
            authorization: () =>
                service("create#moqui.security.ArtifactAuthz", {
                    artifactAuthzId: GROUP,
                    userGroupId: GROUP,
                    artifactGroupId: "TOOLS_APP",
                    authzTypeEnumId: "AUTHZT_ALLOW",
                    authzActionEnumId: "AUTHZA_VIEW"
                })
        })
        signIn(6)
        const member = sys(() => ec.entity.find(MEMBER).condition({userGroupId: GROUP, userId: "EX_JOHN_DOE"}).one())
        const update = thruDate =>
            service("update#" + MEMBER, {userGroupMemberId: member.userGroupMemberId, thruDate})
        const ended = update(ec.user.nowTimestamp)
        const reopened = update(null)
        const removed = service("delete#moqui.security.ArtifactAuthz", {artifactAuthzId: GROUP})
        // a rule's own write, and work with authorization off
        const byRule = sys(() => {
            const row = ec.entity.makeValue(GRANT)
            row.setFields({userGroupId: GROUP, userPermissionId: "AgentUse", fromDate: 2000, thruDate: 3000}, true, null, null)
            row.create()
            return row.isMutable()
        })
        return Object.assign(found, {ended, reopened, removed, byRule, given: rows(GRANT, {userGroupId: GROUP})})
    },
    then({stale, recent, ended, reopened, removed, byRule, given}) {
        assert(named(stale, true) === "", named(stale, true))
        assert(Object.values(recent).every(found => found.told === ""), JSON.stringify(recent))
        assert(ended.told === "" && removed.told === "", ended.told + removed.told)
        assert(reopened.asked, "an ended membership was given again: " + reopened.told)
        assert(byRule && given === 2)
    }
})
