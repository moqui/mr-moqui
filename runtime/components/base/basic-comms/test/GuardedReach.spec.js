// Whom a guarded account (GUARDED_ACCOUNT, such as a child's; docs/ai/Guarded-Accounts.md) reaches where an app says so: by an app's
// chat-target provider (test/service/moqui/basiccommstest/TextNamesServices.xml get#ChatTarget, which names the users whose id
// starts with BASIC_COMMS_KIN) it finds and writes to somebody it shares no chat room with, and nobody else. The rule with
// no provider is in framework/test/GuardedPolicy.spec.js.
// Run: ./moq test basic-comms --spec GuardedReach
const SAM = "BASIC_COMMS_GUARDED_SAM"
const KIN = "BASIC_COMMS_KIN_GRAN"
const STRANGER = "BASIC_COMMS_GUARDED_EVE"
const GROUP = "BASIC_COMMS_GUARDED"
const CHAT = "org.moqui.chat.ChatServices."

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).createOrUpdate()
const remove = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).deleteAll()
function clean() {
    sys(() => {
        for (const name of ["UserGroupMember", "UserGroupPermission", "UserGroup"]) remove("moqui.security." + name, {userGroupId: GROUP})
        ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
            for (const name of ["ArtifactAuthz", "ArtifactGroupMember", "ArtifactGroup"])
                remove("moqui.security." + name, {artifactGroupId: GROUP})
        })
    })
}
/** A service as userId, with authorization on, so that whom they reach is asked. */
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name).parameters(parameters).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}

spec({
    setupSpec() {
        clean()
        sys(() => {
            const fromDate = new Date(Date.now() - 60000)
            make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Guarded reach spec"})
            make("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "GUARDED_ACCOUNT", fromDate})
            for (const userId of [SAM, KIN, STRANGER]) {
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Guarded reach " + userId, disabled: "N"})
                make("moqui.security.UserGroupMember", {userGroupId: "BASIC_COMMS_USERS", userId, fromDate: 0})
            }
            make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: SAM, fromDate})
            // the app of the provider, and the chat services themselves, for the users of Comms
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                make("moqui.security.ArtifactGroup", {artifactGroupId: GROUP, description: "Guarded reach spec"})
                const member = {artifactGroupId: GROUP, inheritAuthz: "Y"}
                const app = "component://basic-comms/test/screen/TextNamesApp.xml"
                make("moqui.security.ArtifactGroupMember", {...member, artifactName: app, artifactTypeEnumId: "AT_XML_SCREEN"})
                const chat = {artifactName: "org\\.moqui\\.chat\\..*", nameIsPattern: "Y", artifactTypeEnumId: "AT_SERVICE"}
                make("moqui.security.ArtifactGroupMember", {...member, ...chat})
                const grant = {artifactAuthzId: GROUP, artifactGroupId: GROUP, userGroupId: "BASIC_COMMS_USERS"}
                make("moqui.security.ArtifactAuthz", {...grant, authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
            })
        })
    },
    cleanupSpec() {
        clean()
        ec.user.logoutUser()
    }
})

feature("a guarded account reaches whom an app's provider names, and no other it shares no room with", {
    when() {
        const refused = as(SAM, CHAT + "get#RefusedUsers", {userIdList: [KIN, STRANGER]})
        const write = userId => as(SAM, CHAT + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [userId]}).errors
        return {refused, kin: write(KIN), stranger: write(STRANGER)}
    },
    then({refused, kin, stranger}) {
        refused.errors == ""
        refused.refusedUserIdList == [STRANGER]
        kin == ""
        stranger.includes("not found")
    }
})
