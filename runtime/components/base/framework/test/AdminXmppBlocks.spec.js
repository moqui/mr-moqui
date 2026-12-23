// The block list of other XMPP servers (org.moqui.admin.ConfigurationServices find#XmppBlocks and store#XmppBlock): who may read
// and change it, what is a server's domain, and a block made, commented on and lifted.
const C = "org.moqui.admin.ConfigurationServices."
const DOMAIN = "moqui.xmpp.XmppRemoteDomain"
const users = {manage: "SPEC_XB_MANAGE", view: "SPEC_XB_VIEW", none: "SPEC_XB_NONE"}
const groups = {manage: "ADMIN_CONNECTION_MANAGE", view: "ADMIN_CONNECTION_VIEW"}

const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
function as(userId, noun, parameters = {}) {
    ec.user.internalLoginUser(userId.toLowerCase().replace(/_/g, "."))
    ec.artifactExecution.enableAuthz()
    let out = {}
    try {
        out = ec.service.sync().name(C + noun).parameters(parameters).call() || {}
    } catch (err) {
        out = {error: String(err.message || err)}
    }
    if (ec.message.hasError()) out = Object.assign({}, out, {error: ec.message.getErrorsString()})
    ec.message.clearErrors()
    ec.user.internalLoginUser("john.doe")
    ec.artifactExecution.disableAuthz()
    return out
}
const block = (remoteDomain, more = {}) => as(users.manage, "store#XmppBlock", Object.assign({remoteDomain}, more))
const listed = remoteDomain => as(users.view, "find#XmppBlocks").serverList.find(row => row.remoteDomain === remoteDomain)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        setConf("xmpp-server@domain", "chat.own.test")
        for (const [key, userId] of Object.entries(users))
            make("moqui.security.UserAccount", {
                userId,
                username: userId.toLowerCase().replace(/_/g, "."),
                userFullName: "Spec XMPP blocks " + key
            })
        for (const [key, userPermissionId] of Object.entries(groups)) {
            make("moqui.security.UserGroup", {userGroupId: users[key], description: "Spec XMPP blocks " + key})
            make("moqui.security.UserGroupPermission", {userGroupId: users[key], userPermissionId, fromDate: 0})
            make("moqui.security.UserGroupMember", {userGroupId: users[key], userId: users[key], fromDate: 0})
        }
    },
    cleanupSpec() {
        setConf("xmpp-server@domain", null)
        ec.message.clearErrors()
        ec.artifactExecution.disableAuthz()
        ec.entity.find(DOMAIN).condition("remoteDomain", "like", "%spec-blocks.test").deleteAll()
    }
})

feature("a server is blocked with a comment, the comment changed, the block lifted with the server kept, and put back", {
    when() {
        const made = block(" Chat.Spec-Blocks.test. ", {comments: "Unwanted messages"})
        const first = listed("chat.spec-blocks.test")
        const again = block("chat.spec-blocks.test", {comments: "Unwanted messages, asked twice"})
        const second = listed("chat.spec-blocks.test")
        const lifted = block("chat.spec-blocks.test", {blocked: false})
        const third = listed("chat.spec-blocks.test")
        const back = block("chat.spec-blocks.test")
        return {made, first, again, second, lifted, third, back, fourth: listed("chat.spec-blocks.test")}
    },
    then({made, first, again, second, lifted, third, back, fourth}) {
        made.applied && made.remoteDomain == "chat.spec-blocks.test"
        first.blocked && first.blockedDate != null && first.comments == "Unwanted messages"
        again.applied && second.blockedDate == first.blockedDate && second.comments == "Unwanted messages, asked twice"
        lifted.applied && lifted.blocked == false
        third.blocked == false && third.blockedDate == null && third.comments == second.comments
        back.applied && fourth.blocked && fourth.comments == second.comments
    }
})

feature("what is not a server's domain, this server's own and one that is not listed are answered with a reason", {
    when() {
        return {
            codes: ["ann@spec-blocks.test", "spec-blocks.test:5269", "spec blocks.test", ".test"].map(name => block(name).reasonCode),
            own: ["chat.own.test", "rooms.chat.own.test"].map(name => block(name).reasonCode),
            unlisted: block("other.spec-blocks.test", {blocked: false}).reasonCode,
            wide: block("müller.spec-blocks.test").applied
        }
    },
    then({codes, own, unlisted, wide}) {
        codes.every(code => code == "DOMAIN_INVALID")
        own.every(code => code == "OWN_DOMAIN")
        unlisted == "NOT_LISTED"
        wide == true
    }
})

feature("reading the list needs ADMIN_CONNECTION_VIEW and changing it ADMIN_CONNECTION_MANAGE", {
    when() {
        return {
            viewer: as(users.view, "find#XmppBlocks"),
            manager: as(users.manage, "find#XmppBlocks"),
            other: as(users.none, "find#XmppBlocks"),
            viewerStore: as(users.view, "store#XmppBlock", {remoteDomain: "viewer.spec-blocks.test"}),
            kept: ec.entity.find(DOMAIN).condition("remoteDomain", "viewer.spec-blocks.test").count()
        }
    },
    then({viewer, manager, other, viewerStore, kept}) {
        !viewer.error && viewer.canManage == false
        !manager.error && manager.canManage == true
        other.error.includes("ADMIN_CONNECTION_VIEW")
        viewerStore.error.includes("ADMIN_CONNECTION_MANAGE")
        kept == 0
    }
})
