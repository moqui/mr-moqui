// org.moqui.admin.AuditServices.purge#AccessRecords: the records of who signed in, what was refused, who was given access and what
// was done in the vaults, each table past the days it is kept; and purge#EventRecords: calls, incidents, runs of syncs and loads, and
// the other tables of events (docs/security/Logs.md); and purge#OldContent: voicemail, mail and drive files (OldContent.js).
//
// What still reads a record keeps it: the new-device notice compares a sign-in with those of its window (IdentityNewDevice.js), so no
// sign-in goes before that window has passed; and it, and the pages that show when a person was last here, need a person's last
// sign-in, so each account keeps that one. A lock after failed sign-ins and the limits on tries count in their own rows
// (UserAccount.successiveFailedLogins, ArtifactTarpitLock), not in these. AccessHistory.js answers the authorization rows as of any
// date inside the days kept, and may not of an earlier one.
//
// The days are the job's. A person who runs the service cannot give others: the days are changed in the job, which the audit log
// records (ServiceJobParameter.parameterValue).
const {find, toMillis: ms} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const SIGN_IN = "moqui.security.UserLoginHistory"
const DAY = 86400000
const PAGE = 1000
const ACCESS = {
    job: "purge_AccessRecords_daily",
    title: "access records",
    tables: [
        {parameter: "signInDays", entityName: SIGN_IN},
        {parameter: "refusalDays", entityName: "moqui.security.ArtifactAuthzFailure", dateField: "failureDate"},
        {parameter: "refusalDays", entityName: "moqui.security.ArtifactTarpitLock", dateField: "releaseDateTime"},
        {parameter: "refusalDays", entityName: "moqui.security.MalwareFinding", dateField: "foundDate"},
        {parameter: "authorizationDays", entityName: "moqui.security.AuthzHistory", dateField: "changeDate"},
        {parameter: "vaultDays", entityName: "moqui.security.vault.VaultEvent", dateField: "eventDate"}
    ]
}
// The `key` of the rows of an entity whose `by` is one of `values`.
const idsOf = (entityName, by, values, key) =>
    values.length ? Array.from(find(entityName, {}).condition(by, "in", values).list()).map(row => row[key]) : []
// `key` with `parts`: a record goes with its parts, the ones that name it by the key, in this order. `keptBy`: it stays while a row of
// these names it, whose own period is another. `before`: what else goes first, by the records' ids.
const EVENTS = {
    job: "purge_EventRecords_daily",
    title: "event records",
    tables: [
        {
            parameter: "callDays",
            entityName: "moqui.call.CallSession",
            dateField: "endedDate",
            key: "callSessionId",
            // the consent history before the consent it is of, the legs before their participants
            parts: [
                "CallAssistLook", "CallAssistNamed", "CallCaptionsNotice", "CallCaptions", "CallNoticeConsentHistory",
                "CallNoticeConsent", "CallTransfer", "CallQueueEntry", "CallIvrState", "CallRoute", "CallLeg", "CallParticipant",
                "CallUserLog", "CallGuest", "CallBoard"
            ].map(name => "moqui.call." + name),
            keptBy: ["moqui.call.CallRecording", "moqui.call.CallTranscript", "moqui.call.Voicemail"],
            // a leg's sockets name the leg, not the call
            before(ids) {
                const legs = idsOf("moqui.call.CallLeg", "callSessionId", ids, "callLegId")
                if (legs.length) find("moqui.call.CallConnection", {}).condition("callLegId", "in", legs).deleteAll()
            }
        },
        {
            // one still open, or open again, has no date or another status
            parameter: "incidentDays",
            entityName: "moqui.monitor.MonitorIncident",
            dateField: "resolvedDate",
            only: {statusId: "MicResolved"},
            key: "monitorIncidentId",
            parts: ["MonitorIncidentEvidence", "MonitorIncidentCause", "MonitorRegression", "RecoveryDecision"].map(
                name => "moqui.monitor." + name
            ),
            before(ids) {
                const decisions = idsOf("moqui.monitor.RecoveryDecision", "monitorIncidentId", ids, "recoveryDecisionId")
                const actions = idsOf("moqui.monitor.RecoveryAction", "recoveryDecisionId", decisions, "recoveryActionId")
                if (!actions.length) return
                for (const entityName of ["RecoveryVerification", "RecoveryAction"])
                    find("moqui.monitor." + entityName, {}).condition("recoveryActionId", "in", actions).deleteAll()
            }
        },
        {parameter: "syncDays", entityName: "moqui.entity.sync.EntitySyncHistory", dateField: "startDate"},
        {parameter: "syncDays", entityName: "moqui.etl.EtlRun", dateField: "startTime", key: "etlRunId", parts: ["moqui.etl.EtlRunError"]},
        {parameter: "agentAuditDays", entityName: "moqui.agent.AgentAuditLog", dateField: "auditDate"},
        {parameter: "deployDays", entityName: "moqui.server.DeployedComponentHistory", dateField: "historyDate"}
    ]
}
const daysOf = value => Math.max(Math.trunc(Number(value) || 0), 0)

// The sign-ins from before `cutoff`, a page a transaction, but for the last one of each account that a person made. A page that fails
// is left for the next run.
function purgeSignIns(cutoff, left) {
    let removed = 0
    let after = null
    while (left() > 0) {
        const old = find(SIGN_IN, {}).condition("fromDate", "less", cutoff)
        if (after) old.condition("userLoginHistoryId", "greater", after)
        const page = Array.from(old.orderBy("userLoginHistoryId").limit(PAGE).list())
        if (!page.length) break
        after = page[page.length - 1].userLoginHistoryId
        const userIds = Array.from(new Set(page.map(row => row.userId).filter(Boolean)))
        const last = new Map(
            (userIds.length
                ? Array.from(find("moqui.security.UserLastSignIn", {}).condition("userId", "in", userIds).list())
                : []
            ).map(row => [row.userId, ms(row.lastSignInDate)])
        )
        const isLast = row => row.successfulLogin === "Y" && !row.madeForEnumId && ms(row.fromDate) === last.get(row.userId)
        const ids = page.filter(row => !isLast(row)).map(row => row.userLoginHistoryId)
        if (ids.length)
            try {
                removed += ec.transaction.runRequireNew(null, "Error purging sign-ins", () =>
                    find(SIGN_IN, {}).condition("userLoginHistoryId", "in", ids).deleteAll()
                )
            } catch (error) {
                ec.logger.error("Could not purge a page of sign-ins, left for the next run: " + error.message)
            }
        if (page.length < PAGE) break
    }
    return removed
}

// The records of a table with parts from before `cutoff`, a page a transaction. A page that fails is left for the next run.
function purgeWithParts({entityName, dateField, key, parts, keptBy = [], only = {}, before}, cutoff, left) {
    let removed = 0
    let after = null
    while (left() > 0) {
        const old = find(entityName, only).condition(dateField, "less", cutoff)
        if (after) old.condition(key, "greater", after)
        const page = Array.from(old.orderBy(key).limit(PAGE).list()).map(row => row[key])
        if (!page.length) break
        after = page[page.length - 1]
        const kept = new Set(
            keptBy.flatMap(name => Array.from(find(name, {}).condition(key, "in", page).list()).map(row => row[key]))
        )
        const ids = page.filter(id => !kept.has(id))
        if (ids.length)
            try {
                removed += ec.transaction.runRequireNew(null, "Error purging " + entityName, () => {
                    if (before) before(ids)
                    for (const name of parts) find(name, {}).condition(key, "in", ids).deleteAll()
                    return find(entityName, {}).condition(key, "in", ids).deleteAll()
                })
            } catch (error) {
                ec.logger.error("Could not purge a page of " + entityName + ", left for the next run: " + error.message)
            }
        if (page.length < PAGE) break
    }
    return removed
}

function purge(p, {job, title, tables} = ACCESS) {
    if (ec.user.userId) {
        if (!ec.user.hasPermission("ADMIN_OPERATION_MANAGE")) {
            ec.message.addError("Purging the " + title + " needs the ADMIN_OPERATION_MANAGE permission")
            return {}
        }
        const kept = Object.fromEntries(
            Array.from(find("moqui.service.job.ServiceJobParameter", {jobName: job}).list()).map(row => [
                row.parameterName,
                row.parameterValue
            ])
        )
        if (tables.some(({parameter}) => daysOf(p[parameter]) !== daysOf(kept[parameter]))) {
            ec.message.addError("The days the " + title + " are kept are those of the job " + job + ": change them there")
            return {}
        }
    }
    const started = Date.now()
    const now = ms(ec.user.nowTimestamp)
    const windowDays = ec.resource.script("component://framework/service/org/moqui/admin/IdentityNewDevice.js").windowDays()
    const removed = {}
    tables.forEach((table, index) => {
        const {parameter, entityName, dateField} = table
        let days = daysOf(p[parameter])
        if (!days) return
        // what is left of the time, in equal parts for the tables still to do, so a backlog of one does not keep the others
        const until = Date.now() + (maxTime(p) - (Date.now() - started)) / (tables.length - index)
        const left = () => (until - Date.now()) / 1000
        try {
            if (entityName === SIGN_IN) {
                days = Math.max(days, windowDays + 1)
                removed[entityName] = purgeSignIns(new Date(now - days * DAY), left)
            } else if (table.remove) removed[entityName] = table.remove(new Date(now - days * DAY), left)
            else if (table.parts) removed[entityName] = purgeWithParts(table, new Date(now - days * DAY), left)
            else
                removed[entityName] = find(entityName, {})
                    .condition(dateField, "less", new Date(now - days * DAY))
                    .purge(Math.max(left(), 0))
            ec.logger.info("Removed " + removed[entityName] + " rows of " + entityName + " more than " + days + " days old")
        } catch (error) {
            ec.logger.error("Could not purge " + entityName + ": " + error.message)
        }
    })
    return {recordsRemovedMap: removed}
}
const maxTime = p => (Number(p.maxSeconds) || 0) * 1000
;({
    purge,
    purgeEvents: p => purge(p, EVENTS),
    purgeContent: p => purge(p, ec.resource.script("component://framework/service/org/moqui/admin/OldContent.js")())
})
