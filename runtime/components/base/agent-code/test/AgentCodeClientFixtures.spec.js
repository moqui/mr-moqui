// The users Agent Code's client specs (test/client, moqui test-client agent-code) sign in as: agent.code.client, in
// AGENT_CODE_USERS, and agent.code.stranger, with no AgentCodeUse; each has a password of its own.
// moqui test-client agent-code --serve runs this spec on its server's scratch database; for another server run it there:
//     moqui test agent-code --spec AgentCodeClientFixtures --db existing
// A row is made only when it is missing. Not demo data, so no production load reaches it.
const PASSWORD = "AgentCodeClient1!!"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

function ensureUser(username, fullName, group) {
    const existing = sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", username).one())
    const userId = existing != null ? existing.userId : sys(() => call("org.moqui.impl.UserServices.create#UserAccount",
        {username, newPassword: PASSWORD, newPasswordVerify: PASSWORD, userFullName: fullName})).userId
    if (group) sys(() => {
        if (ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", group).condition("userId", userId).count() > 0) return
        const member = ec.entity.makeValue("moqui.security.UserGroupMember")
        member.setFields({userGroupId: group, userId, fromDate: ec.user.nowTimestamp}, true, null, null)
        member.create()
    })
    return userId
}

feature("the client specs' users exist with their password", {
    when() {
        return {user: ensureUser("agent.code.client", "Agent Code Client", "AGENT_CODE_USERS"),
            stranger: ensureUser("agent.code.stranger", "Agent Code Stranger", null)}
    },
    then({user, stranger}) {
        user != null
        stranger != null
    }
})
