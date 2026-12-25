// The decrypt log (plans/archive/Sealed-Secrets.md §3.10, §4 S13): a read of an encrypted field writes a line in
// moqui.security.SecretAccessLog that names the reader and the record and never the value, and
// org.moqui.admin.AuditServices.find#SecretAccess answers it only to a holder of ADMIN_ACCESS_VIEW.
// Run: ./moq test framework --spec SecretAccessLog
const A = "org.moqui.admin.AuditServices."
const SECRET = "moqui.test.TestAuditedSecret"
const users = {view: "SPEC_SAL_VIEW", none: "SPEC_SAL_NONE"}
const GROUP = "SPEC_SAL_READERS"
const PLAIN = "spec decrypt log plain text"

const find = (entityName, conditions = {}) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
function as(userId, action) {
    ec.user.internalLoginUser(userId.toLowerCase().replace(/_/g, "."))
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}
function invoke(name, parameters = {}) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const [key, userId] of Object.entries(users))
            make("moqui.security.UserAccount", {
                userId,
                username: userId.toLowerCase().replace(/_/g, "."),
                userFullName: "Spec decrypt log " + key
            })
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Spec decrypt log readers"})
        make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: users.view, fromDate: 0})
        make("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "ADMIN_ACCESS_VIEW", fromDate: 0})
        make(SECRET, {auditedId: "SPEC_SAL_1", loggedText: PLAIN})
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        find(SECRET, {auditedId: "SPEC_SAL_1"}).deleteAll()
        find("moqui.security.UserGroupPermission", {userGroupId: GROUP}).deleteAll()
        find("moqui.security.UserGroupMember", {userGroupId: GROUP}).deleteAll()
        find("moqui.security.UserGroup", {userGroupId: GROUP}).deleteAll()
        for (const userId of Object.values(users)) find("moqui.security.UserAccount", {userId}).deleteAll()
    }
})

feature("a read writes a line a holder of ADMIN_ACCESS_VIEW reads, with no value; another user is refused", {
    when() {
        const read = find(SECRET, {auditedId: "SPEC_SAL_1"}).useCache(false).one().loggedText
        const query = {entityName: SECRET, fieldName: "loggedText", accessKind: "decrypt"}
        // the reader's service writes the held lines before it reads
        ec.factory.flushSecretLog()
        const written = find("moqui.security.SecretAccessLog", {entityName: SECRET, pkText: "SPEC_SAL_1"}).count() > 0
        const line = find("moqui.security.SecretAccessLog", {entityName: SECRET, pkText: "SPEC_SAL_1"}).list()[0].cloneValue()
        const refused = change => {
            try { change(); return false } catch (e) { return true } finally { ec.message.clearAll() }
        }
        const kept = [refused(() => line.cloneValue().set("userId", "SPEC_SAL_OTHER").update()), refused(() => line.cloneValue().delete()),
            refused(() => find("moqui.security.SecretAccessLog", {entityName: SECRET, pkText: "SPEC_SAL_1"}).deleteAll())]
        return {
            read,
            written,
            kept,
            stranger: as(users.none, () => invoke(A + "find#SecretAccess", query)),
            reader: as(users.view, () => invoke(A + "find#SecretAccess", query))
        }
    },
    then(out) {
        out.read === PLAIN
        out.written === true
        // the log is create-only
        out.kept == [true, true, true]
        out.stranger.error.includes("is not authorized for AT_SERVICE [" + A + "find#SecretAccess]")
        out.reader.error === ""
        out.reader.accessList.some(line => line.pkText === "SPEC_SAL_1" && line.keyId)
        !JSON.stringify(out.reader.accessList).includes(PLAIN)
    }
})
