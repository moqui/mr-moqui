// The rules of Security.eecas.xml BackupDestination* (plans/archive/Security-Review-Medium.md SEC-TLS-83): where a whole-database
// backup goes is its download, so a write that changes it needs the sealed ADMIN_BACKUP_DOWNLOAD, whatever screen or tool
// makes it. The destination parameters, the backup service and the permission are get#BackupDestination's (service/
// backup.rs, which refuses another destination named in a call by the same list), so they are kept once. A write with
// authorization disabled (a data load, a setup) answers for itself. Each check throws an Unauthorized error, which stops
// the write.
const {text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const rules = () => ec.service.sync().name("org.moqui.impl.ServerServices.get#BackupDestination").disableAuthz().call()
const find = (entity, conditions) => ec.entity.find(entity).condition(conditions).disableAuthz()
// a relative path of plain parts, as moqui_lib::write_root::name_under takes it; empty is the default directory
const isName = value =>
    value === "" ||
    (!value.startsWith("/") && !/[\\\0]/.test(value) && value.split("/").every(part => part !== "" && part !== "." && part !== ".."))

// The rules when the signed-in user may not set a destination, else null.
function guarded() {
    if (ec.artifactExecution.authzDisabled()) return null
    const found = rules()
    return ec.user.hasPermission(found.permissionId) ? null : found
}
function refuse(found, what) {
    const refused = new Error("Where a database backup goes is a download of the whole database: " + what + " needs " + found.permissionId)
    refused.moquiErrorKind = "Unauthorized"
    throw refused
}
const backupJob = (jobName, found) => text(find("moqui.service.job.ServiceJob", {jobName}).one()?.serviceName) === found.serviceName
// whether a backup job mirrors to the remote
const mirrorRemote = (systemMessageRemoteId, found) =>
    Array.from(find("moqui.service.job.ServiceJobParameter", {parameterName: "systemMessageRemoteId", parameterValue: systemMessageRemoteId}).list())
        .some(row => backupJob(row.jobName, found))
// whether the write changes a field of the row, a field that it clears too (any one given, for a create)
const changes = (entityValue, name, original) =>
    entityValue.isFieldSet(name) && text(entityValue.get(name)) !== text(original?.get(name))

// ServiceJobParameter: a backup job's directory or mirror parameter, created, changed or removed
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
    if (!found || !Array.from(found.parameterNameList).map(String).includes(text(parameterName))) return
    if (operation === "update" && !changes(entityValue, "parameterValue", original)) return
    if (backupJob(jobName, found)) refuse(found, "changing a backup job's " + parameterName)
}
// ServiceJob: a job with destination parameters made a backup
function job(operation, jobName, serviceName, original) {
    if (text(serviceName) === "" || text(serviceName) === text(original?.get("serviceName"))) return
    const found = guarded()
    if (!found || text(serviceName) !== found.serviceName) return
    const named = Number(find("moqui.service.job.ServiceJobParameter", {jobName}).condition("parameterName", "in", Array.from(found.parameterNameList)).count())
    if (named > 0) refuse(found, "making a job with a directory or a mirror a backup")
}
// SystemMessageRemote: the address, credentials or message type (whose sendPath is the mirror's path) of a backup mirror, the
// host key that ties it to one server, and whether it may be a private address
const destination = ["sendUrl", "username", "password", "privateKey", "sharedSecret", "sendSharedSecret", "systemMessageTypeId",
    "sshHostKeyHash", "allowPrivateNetwork"]
function remote(entityValue, original) {
    if (!destination.some(name => changes(entityValue, name, original))) return
    const systemMessageRemoteId = entityValue.systemMessageRemoteId
    const found = guarded()
    if (found && mirrorRemote(systemMessageRemoteId, found)) refuse(found, "changing remote " + systemMessageRemoteId + ", a backup's mirror,")
}
// SystemMessageType: the sendPath of a type a backup mirror's remote has, the directory or key prefix the mirror writes
function messageType(entityValue, original) {
    if (!changes(entityValue, "sendPath", original)) return
    const systemMessageTypeId = entityValue.systemMessageTypeId
    const found = guarded()
    if (!found) return
    const mirrors = Array.from(find("moqui.service.message.SystemMessageRemote", {systemMessageTypeId}).list())
        .some(row => mirrorRemote(row.systemMessageRemoteId, found))
    if (mirrors) refuse(found, "changing the send path of " + systemMessageTypeId + ", a backup mirror's,")
}

;({parameter, job, remote, messageType})
