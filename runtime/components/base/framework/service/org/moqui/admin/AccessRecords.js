// org.moqui.admin.AuditServices.purge#AccessRecords: the records of who signed in, what was refused, who was given access and what
// was done in the vaults, each table past the days it is kept.
//
// What still reads a record keeps it: the new-device notice compares a sign-in with those of its window (IdentityNewDevice.js), so no
// sign-in goes before that window has passed; and it, and the pages that show when a person was last here, need a person's last
// sign-in, so each account keeps that one. A lock after failed sign-ins and the limits on tries count in their own rows
// (UserAccount.successiveFailedLogins, ArtifactTarpitLock), not in these. AccessHistory.js answers the authorization rows as of any
// date inside the days kept, and may not of an earlier one.
//
// The days are the job's. A person who runs the service cannot give others: the days are changed in the job, which the audit log
// records (ServiceJobParameter.parameterValue).
const {find, text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const JOB = "purge_AccessRecords_daily"
const SIGN_IN = "moqui.security.UserLoginHistory"
const DAY = 86400000
const PAGE = 1000
const ms = value => (value == null ? null : value instanceof Date ? value.getTime() : Number(value) || Date.parse(String(value)))
const TABLES = [
    {parameter: "signInDays", entityName: SIGN_IN},
    {parameter: "refusalDays", entityName: "moqui.security.ArtifactAuthzFailure", dateField: "failureDate"},
    {parameter: "authorizationDays", entityName: "moqui.security.AuthzHistory", dateField: "changeDate"},
    {parameter: "vaultDays", entityName: "moqui.security.vault.VaultEvent", dateField: "eventDate"}
]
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

function purge(p) {
    if (ec.user.userId) {
        if (!ec.user.hasPermission("ADMIN_OPERATION_MANAGE")) {
            ec.message.addError("Purging the access records needs the ADMIN_OPERATION_MANAGE permission")
            return {}
        }
        const kept = Object.fromEntries(
            Array.from(find("moqui.service.job.ServiceJobParameter", {jobName: JOB}).list()).map(row => [
                row.parameterName,
                row.parameterValue
            ])
        )
        if (TABLES.some(({parameter}) => daysOf(p[parameter]) !== daysOf(kept[parameter]))) {
            ec.message.addError("The days the access records are kept are those of the job " + JOB + ": change them there")
            return {}
        }
    }
    const started = Date.now()
    const now = ms(ec.user.nowTimestamp)
    const windowDays = ec.resource.script("component://framework/service/org/moqui/admin/IdentityNewDevice.js").windowDays()
    const removed = {}
    TABLES.forEach(({parameter, entityName, dateField}, index) => {
        let days = daysOf(p[parameter])
        if (!days) return
        // what is left of the time, in equal parts for the tables still to do, so a backlog of one does not keep the others
        const until = Date.now() + (maxTime(p) - (Date.now() - started)) / (TABLES.length - index)
        const left = () => (until - Date.now()) / 1000
        try {
            if (entityName === SIGN_IN) {
                days = Math.max(days, windowDays + 1)
                removed[entityName] = purgeSignIns(new Date(now - days * DAY), left)
            } else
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
;({purge})
