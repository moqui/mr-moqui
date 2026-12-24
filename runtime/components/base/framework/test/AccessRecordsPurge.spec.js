// purge#AccessRecords and its job purge_AccessRecords_daily: the sign-ins, refused uses and files, authorization changes and vault events past
// the days of each, what still reads a sign-in, and that the days are not changed unseen (docs/security/Logs.md); and
// purge#EventRecords and its job: calls, incidents, runs and the other events, each with its parts.
// Does not prove: that a holder of the entity tools or of the database removes no row; those are not kept from them.
// Run: ./moq test framework --spec AccessRecordsPurge
const JOB = "purge_AccessRecords_daily"
const PURGE = "org.moqui.admin.AuditServices.purge#AccessRecords"
const PARAMETER = "moqui.service.job.ServiceJobParameter"
const AUDIT = "moqui.entity.EntityAuditLog"
const DAY = 86400000
const TABLES = [
    ["moqui.security.UserLoginHistory", "userLoginHistoryId"],
    ["moqui.security.ArtifactAuthzFailure", "failureId"],
    ["moqui.security.AuthzHistory", "authzHistoryId"],
    ["moqui.security.vault.VaultEvent", "vaultEventId"],
    ["moqui.security.MalwareFinding", "findingId"]
]
const [SIGN_IN, REFUSED, CHANGED, VAULT, FINDING] = TABLES.map(([entityName]) => entityName)
const find = (entityName, fields) => ec.entity.find(entityName).condition(fields).useCache(false).disableAuthz()
const ago = days => new Date(Date.now() - days * DAY)
const make = (entityName, fields) => ec.entity.makeValue(entityName).setAll(fields).create()
const signIn = (id, userId, days, more) =>
    make(SIGN_IN, {userLoginHistoryId: "ACR_" + id, userId, fromDate: ago(days), successfulLogin: "Y", ...more})
const ids = () =>
    TABLES.map(([entityName, key]) =>
        Array.from(
            ec.entity.find(entityName).condition(key, "like", "ACR_%").orderBy(key).useCache(false).disableAuthz().list()
        ).map(row => row[key].slice(4))
    )
const purge = parameters => {
    const removed = ec.service.sync().name(PURGE).parameters(parameters).disableAuthz().call()?.recordsRemovedMap
    const error = ec.message.getErrorsString()
    ec.message.clearErrors()
    return {removed, error}
}
const as = (username, work) => {
    ec.user.internalLoginUser(username)
    try {
        return work()
    } finally {
        ec.user.logoutUser()
    }
}
const jobDays = () =>
    Object.fromEntries(Array.from(find(PARAMETER, {jobName: JOB}).list()).map(row => [row.parameterName, row.parameterValue]))

spec({
    stepwise: true,
    setupSpec() {
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: "ACR_NONE", username: "acr.none"})
        // one who was last here long ago, and one who still comes
        signIn("AWAY_FIRST", "ACR_AWAY", 900)
        signIn("AWAY_LAST", "ACR_AWAY", 800)
        signIn("AWAY_WRONG", "ACR_AWAY", 790, {successfulLogin: "N"})
        signIn("AWAY_SHOT", "ACR_AWAY", 780, {madeForEnumId: "LmfScreenshot"})
        signIn("HERE_OLD", "ACR_HERE", 800)
        signIn("HERE_WINDOW", "ACR_HERE", 60)
        signIn("HERE_NOW", "ACR_HERE", 1)
        for (const [id, days] of [
            ["OLD", 800],
            ["NEW", 60]
        ]) {
            make(REFUSED, {failureId: "ACR_" + id, artifactName: "spec", failureDate: ago(days)})
            make(CHANGED, {authzHistoryId: "ACR_" + id, entityName: "spec", changeKind: "update", changeDate: ago(days)})
            make(VAULT, {vaultEventId: "ACR_" + id, eventDate: ago(days), detail: "spec"})
            make(FINDING, {findingId: "ACR_" + id, foundDate: ago(days), foundName: "spec"})
        }
    },
    cleanupSpec() {
        for (const [entityName, key] of TABLES)
            ec.entity.find(entityName).condition(key, "like", "ACR_%").disableAuthz().deleteAll()
        find(PARAMETER, {jobName: "ACR_JOB"}).deleteAll()
        find("moqui.service.job.ServiceJob", {jobName: "ACR_JOB"}).deleteAll()
        find("moqui.security.UserAccount", {userId: "ACR_NONE"}).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("the job ships paused with days of its own for each table, and no days keep every row", {
    when() {
        const before = ids()
        return {
            before,
            removed: purge({}).removed,
            after: ids(),
            paused: find("moqui.service.job.ServiceJob", {jobName: JOB}).one().paused,
            days: jobDays()
        }
    },
    then({before, removed, after, paused, days}) {
        paused == "Y"
        Object.keys(days).sort() == ["authorizationDays", "refusalDays", "signInDays", "vaultDays"]
        Object.values(days).every(value => Number(value) >= 365)
        removed == {}
        after == before
        before[0].length == 7
    }
})

feature("each table loses its rows past its days, but no sign-in the new-device notice compares with and no one's last one", {
    when() {
        const one = purge({refusalDays: 365})
        const afterOne = ids()
        // fewer days than the notice's window, 90
        const all = purge({signInDays: 5, authorizationDays: 365, vaultDays: 365})
        return {one, afterOne, all, after: ids()}
    },
    then({one, afterOne, all, after}) {
        one.error == "" && all.error == ""
        Object.keys(one.removed).sort() ==
            ["moqui.security.ArtifactAuthzFailure", "moqui.security.ArtifactTarpitLock", "moqui.security.MalwareFinding"]
        afterOne[0].length == 7
        afterOne.slice(1) == [["NEW"], ["NEW", "OLD"], ["NEW", "OLD"], ["NEW"]]
        after == [["AWAY_LAST", "HERE_NOW", "HERE_WINDOW"], ["NEW"], ["NEW"], ["NEW"], ["NEW"]]
        Number(all.removed["moqui.security.UserLoginHistory"]) == 4
    }
})

feature("a signed-in person purges with the job's own days only, and only to manage operations", {
    when() {
        const days = jobDays()
        return {
            none: as("acr.none", () => purge(days)),
            shorter: as("john.doe", () => purge({...days, refusalDays: 1})),
            own: as("john.doe", () => purge(days)),
            after: ids()
        }
    },
    then({none, shorter, own, after}) {
        none.error.includes("ADMIN_OPERATION_MANAGE")
        shorter.error.includes("purge_AccessRecords_daily")
        own.error == ""
        after[1] == ["NEW"]
    }
})

feature("a change of the days, or another job made to run the purge, is in the audit log with who made it", {
    when() {
        const since = Date.now() - 1000
        const audits = jobName =>
            Array.from(
                find(AUDIT, {changedEntityName: PARAMETER, pkPrimaryValue: jobName})
                    .condition("changedDate", "greater-equals", new Date(since))
                    .orderBy("auditHistorySeqId")
                    .list()
            ).map(row => [row.pkSecondaryValue, row.oldValueText, row.newValueText, row.changedByUserId])
        const store = (verb, parameters) =>
            ec.service
                .sync()
                .name(verb + "#" + PARAMETER)
                .parameters(parameters)
                .call()
        const was = jobDays().signInDays
        return as("john.doe", () => {
            store("update", {jobName: JOB, parameterName: "signInDays", parameterValue: "100"})
            store("update", {jobName: JOB, parameterName: "signInDays", parameterValue: was})
            make("moqui.service.job.ServiceJob", {jobName: "ACR_JOB", serviceName: PURGE, paused: "Y"})
            store("create", {jobName: "ACR_JOB", parameterName: "signInDays", parameterValue: "100"})
            return {
                was,
                audits: audits(JOB),
                other: audits("ACR_JOB"),
                listed: Array.from(find("moqui.server.AuditProjection", {changedEntityName: PARAMETER}).list()),
                errors: ec.message.getErrorsString()
            }
        })
    },
    then({was, audits, other, listed, errors}) {
        errors == ""
        audits ==
            [
                ["signInDays", was, "100", "EX_JOHN_DOE"],
                ["signInDays", "100", was, "EX_JOHN_DOE"]
            ]
        other == [["signInDays", null, "100", "EX_JOHN_DOE"]]
        // find#Changes, which a delegated auditor reads, names the job and the parameter and never the value
        listed.map(row => [row.changedFieldName, row.valueMode ?? null, row.category]) == [["*", null, "operation"]]
    }
})

// v5.0.0-14.2.7 (docs/security/proofs/V14-Data-Protection.md): a purge for the classes of records that had none. Does not
// prove that a deployer turns it on; what has no purge is named in docs/security/Data-Classes.md.
feature("the event records' job ships paused, and each kind goes past its days with its parts, but a call that has a voicemail", {
    when() {
        const EVENTS = "org.moqui.admin.AuditServices.purge#EventRecords"
        const CALL = "moqui.call."
        const MONITOR = "moqui.monitor."
        const call = (id, days) => {
            const callSessionId = "ACR_" + id
            make(CALL + "CallSession", {callSessionId, kindEnumId: "CskPhone", statusId: "CssEnded", endedDate: ago(days)})
            make(CALL + "CallParticipant", {callParticipantId: callSessionId, callSessionId})
            make(CALL + "CallLeg", {callLegId: callSessionId, callSessionId, callParticipantId: callSessionId})
            make(CALL + "CallConnection", {callConnectionId: callSessionId, callLegId: callSessionId, statusId: "CcsClosed"})
            make(CALL + "CallUserLog", {callSessionId, userId: "ACR_NONE", logDate: ago(days)})
        }
        call("OLD", 800)
        call("NEW", 60)
        call("VOICE", 800)
        make(CALL + "Voicemail", {voicemailId: "ACR_VOICE", callSessionId: "ACR_VOICE"})
        // one never answered nor ended has no date
        make(CALL + "CallSession", {callSessionId: "ACR_LIVE", kindEnumId: "CskPhone", statusId: "CssActive", startedDate: ago(800)})
        for (const [id, statusId, days] of [
            ["OLD", "MicResolved", 800],
            ["AGAIN", "MicReopened", 800],
            ["NEW", "MicResolved", 60]
        ]) {
            const monitorIncidentId = "ACR_" + id
            make(MONITOR + "MonitorIncident", {monitorIncidentId, statusId, resolvedDate: ago(days)})
            make(MONITOR + "MonitorIncidentEvidence", {monitorIncidentId, evidenceSeqId: "01"})
            make(MONITOR + "RecoveryDecision", {recoveryDecisionId: monitorIncidentId, monitorIncidentId})
            make(MONITOR + "RecoveryAction", {recoveryActionId: monitorIncidentId, recoveryDecisionId: monitorIncidentId})
            make(MONITOR + "RecoveryVerification", {recoveryActionId: monitorIncidentId, verificationSeqId: "01"})
        }
        for (const [id, days] of [
            ["OLD", 800],
            ["NEW", 60]
        ]) {
            make("moqui.etl.EtlRun", {etlRunId: "ACR_" + id, startTime: ago(days)})
            make("moqui.etl.EtlRunError", {etlRunId: "ACR_" + id, errorSeqId: "01"})
            make("moqui.agent.AgentAuditLog", {auditLogId: "ACR_" + id, auditDate: ago(days)})
            make("moqui.server.DeployedComponentHistory", {
                deployedComponentHistoryId: "ACR_" + id,
                componentName: "spec",
                historyDate: ago(days)
            })
        }
        const rows = [
            [CALL + "CallSession", "callSessionId"],
            [CALL + "CallParticipant", "callSessionId"],
            [CALL + "CallLeg", "callSessionId"],
            [CALL + "CallUserLog", "callSessionId"],
            [MONITOR + "MonitorIncident", "monitorIncidentId"],
            [MONITOR + "MonitorIncidentEvidence", "monitorIncidentId"],
            [MONITOR + "RecoveryVerification", "recoveryActionId"],
            [MONITOR + "RecoveryAction", "recoveryActionId"],
            [MONITOR + "RecoveryDecision", "recoveryDecisionId"],
            ["moqui.etl.EtlRunError", "etlRunId"],
            ["moqui.etl.EtlRun", "etlRunId"],
            ["moqui.agent.AgentAuditLog", "auditLogId"],
            ["moqui.server.DeployedComponentHistory", "deployedComponentHistoryId"],
            [CALL + "CallConnection", "callConnectionId"]
        ]
        const like = ([entityName, key]) => ec.entity.find(entityName).condition(key, "like", "ACR_%").useCache(false).disableAuthz()
        const left = () => rows.map(row => Array.from(like(row).orderBy(row[1]).list()).map(found => found[row[1]].slice(4)).join())
        const run = parameters => {
            const removed = ec.service.sync().name(EVENTS).parameters(parameters).disableAuthz().call()?.recordsRemovedMap
            const error = ec.message.getErrorsString()
            ec.message.clearErrors()
            return {removed, error}
        }
        const job = find("moqui.service.job.ServiceJob", {jobName: "purge_EventRecords_daily"}).one()
        const before = left()
        const none = run({})
        const kept = left()
        const all = run({callDays: 365, incidentDays: 365, syncDays: 365, agentAuditDays: 365, deployDays: 365})
        const after = left()
        const person = as("john.doe", () => run({callDays: 1}))
        // what is left of the spec's own, the parts first
        like([CALL + "Voicemail", "voicemailId"]).deleteAll()
        for (const row of [rows[13], rows[2], rows[1], rows[3], rows[0], rows[5], rows[6], rows[7], rows[8], rows[4], ...rows.slice(9, 13)])
            like(row).deleteAll()
        return {job, before, none, kept, all, after, person}
    },
    then({job, before, none, kept, all, after, person}) {
        job.paused == "Y"
        none.removed == {} && none.error == ""
        kept == before
        all.error == ""
        after.slice(0, 4) == ["LIVE,NEW,VOICE", "NEW,VOICE", "NEW,VOICE", "NEW,VOICE"]
        after.slice(4, 9).every(ids => ids == "AGAIN,NEW")
        after.slice(9, 13).every(ids => ids == "NEW")
        // a call's sockets, which name its legs
        before[13] == "NEW,OLD,VOICE" && after[13] == "NEW,VOICE"
        person.error.includes("purge_EventRecords_daily")
    }
})
