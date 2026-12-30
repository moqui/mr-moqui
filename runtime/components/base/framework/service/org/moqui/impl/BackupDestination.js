// The rules of Security.eecas.xml BackupDestination* (plans/archive/Security-Review-Medium.md SEC-TLS-83): where a whole-database
// backup goes is its download, so a write that changes it needs the sealed ADMIN_BACKUP_DOWNLOAD, whatever screen or tool
// makes it, and a sign-in in the last five minutes of its holder (docs/security/Recent-Auth.md). The destination
// parameters, the backup service and the permission are get#BackupDestination's (service/backup.rs, which refuses another
// destination named in a call by the same list), so they are kept once. A write with authorization disabled (a data load, a
// setup) answers for itself. How many archives a backup job keeps is held the same way: a write that leaves it keeping fewer
// than the stored jobs do (get#BackupDestination's keepsFewer) removes older ones at the next run. Each check throws an
// Unauthorized error, which stops the write.
const {text, find} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const rules = jobParameters =>
    ec.service.sync().name("org.moqui.impl.ServerServices.get#BackupDestination").parameters({jobParameters}).disableAuthz().call()
// a relative path of plain parts, as moqui_lib::write_root::name_under takes it; empty is the default directory
const isName = value =>
    value === "" ||
    (!value.startsWith("/") && !/[\\\0]/.test(value) && value.split("/").every(part => part !== "" && part !== "." && part !== ".."))

// The rules a person's write is held to; null for one that answers for itself.
const guarded = () => (ec.artifactExecution.authzDisabled() ? null : rules())
// What sets a destination: refused without the permission, and its holder is asked for a recent sign-in.
function hold(found, what, why = "Where a database backup goes is a download of the whole database: ") {
    if (ec.user.hasPermission(found.permissionId)) return UserSecurityChecks.assertRecentAuth()
    const refused = new Error(why + what + " needs " + found.permissionId)
    refused.moquiErrorKind = "Unauthorized"
    throw refused
}
// What leaves a backup job keeping fewer archives, held as a destination is.
function holdCounts(found, jobParameters, what) {
    if (rules(jobParameters).keepsFewer) hold(found, what, "A backup job that keeps fewer archives removes older ones: ")
}
const PARAMETER = "moqui.service.job.ServiceJobParameter"
const parametersOf = jobName =>
    Object.fromEntries(Array.from(find(PARAMETER, {jobName}).list()).map(row => [row.parameterName, row.parameterValue]))
const names = list => Array.from(list).map(String)
const backupJob = (jobName, found) => text(find("moqui.service.job.ServiceJob", {jobName}).one()?.serviceName) === found.serviceName
// whether a backup job mirrors to the remote
const mirrorRemote = (systemMessageRemoteId, found) =>
    Array.from(find("moqui.service.job.ServiceJobParameter", {parameterName: "systemMessageRemoteId", parameterValue: systemMessageRemoteId}).list())
        .some(row => backupJob(row.jobName, found))
// whether the write changes a field of the row, a field that it clears too (any one given, for a create)
const changes = (entityValue, name, original) =>
    entityValue.isFieldSet(name) && text(entityValue.get(name)) !== text(original?.get(name))

// ServiceJobParameter: a backup job's directory, mirror or retention parameter, created, changed or removed
function parameter(operation, entityValue, original) {
    const {jobName, parameterName, parameterValue} = entityValue
    // a directory a job parameter names is a name under db/backup, never a path of its own: an absolute directory comes
    // from the conf's database-backup@dir only (plans/archive/Sealed-Secrets.md §3.7)
    if (text(parameterName) === "backupDir" && operation !== "delete" && !isName(text(parameterValue))) {
        const refused = new Error("A backup job's backupDir is a name under db/backup, not a path: " + text(parameterValue))
        refused.moquiErrorKind = "BadRequest"
        throw refused
    }
    const found = guarded()
    if (!found) return
    const counts = names(found.retentionNameList).includes(text(parameterName))
    if (!counts && !names(found.parameterNameList).includes(text(parameterName))) return
    if (operation === "update" && !changes(entityValue, "parameterValue", original)) return
    if (!backupJob(jobName, found)) return
    if (counts) {
        const after = Object.assign(parametersOf(jobName), {[parameterName]: operation === "delete" ? null : parameterValue})
        holdCounts(found, after, "changing a backup job's " + parameterName)
    } else hold(found, "changing a backup job's " + parameterName)
}
// ServiceJob: a job made a backup that has destination parameters or keeps fewer archives than the backup jobs there are
function job(operation, jobName, serviceName, original) {
    if (text(serviceName) === "" || text(serviceName) === text(original?.get("serviceName"))) return
    const found = guarded()
    if (!found || text(serviceName) !== found.serviceName) return
    const given = parametersOf(jobName)
    if (names(found.parameterNameList).some(name => name in given)) hold(found, "making a job with a directory or a mirror a backup")
    else holdCounts(found, given, "making this job a backup")
}
// SystemMessageRemote: the address, credentials or message type (whose sendPath is the mirror's path) of a backup mirror, the
// host key that ties it to one server, and whether it may be a private address
const destination = ["sendUrl", "username", "password", "privateKey", "sharedSecret", "sendSharedSecret", "systemMessageTypeId",
    "sshHostKeyHash", "allowPrivateNetwork"]
function remote(entityValue, original) {
    if (!destination.some(name => changes(entityValue, name, original))) return
    const systemMessageRemoteId = entityValue.systemMessageRemoteId
    const found = guarded()
    if (found && mirrorRemote(systemMessageRemoteId, found)) hold(found, "changing remote " + systemMessageRemoteId + ", a backup's mirror,")
}
// SystemMessageType: the sendPath of a type a backup mirror's remote has, the directory or key prefix the mirror writes
function messageType(entityValue, original) {
    if (!changes(entityValue, "sendPath", original)) return
    const systemMessageTypeId = entityValue.systemMessageTypeId
    const found = guarded()
    if (!found) return
    const mirrors = Array.from(find("moqui.service.message.SystemMessageRemote", {systemMessageTypeId}).list())
        .some(row => mirrorRemote(row.systemMessageRemoteId, found))
    if (mirrors) hold(found, "changing the send path of " + systemMessageTypeId + ", a backup mirror's,")
}

;({parameter, job, remote, messageType})
