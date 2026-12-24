// revoke#AllAccess, org.moqui.admin.IdentityServices (plans/archive/Sealed-Secrets.md §3.12, S15; docs/security/Incident-Response.md):
// containment in an incident ends every credential of every account at once and pauses the jobs, each kind on its own; it
// needs ADMIN_IDENTITY_MANAGE and the sealed ADMIN_IDENTITY_GLOBAL and a sign-in in the last five minutes. The call runs
// in a transaction the spec rolls back, so the other specs' credentials and jobs are as they were.
// Run: ./moq test framework --spec AdminRevokeAll
const S = "org.moqui.admin.IdentityServices."
const operator = "spec.revokeall.operator"
const operatorId = "SPEC_RVA_OPERATOR"
const operatorPassword = "Spec-revoke-all-9!"
const managerId = "SPEC_RVA_MANAGER"
const targetId = "SPEC_RVA_TARGET"
const JOB = "SPEC_RVA_JOB"

const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
const confirm = () =>
    ec.service
        .sync()
        .name("org.moqui.sso.RecentAuthServices.reauthenticate#User")
        .parameters({password: operatorPassword})
        .disableAuthz()
        .call()
function as(username, action) {
    ec.user.internalLoginUser(username)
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
        const now = ec.user.nowTimestamp
        const later = Number(now) + 86400000
        make("moqui.security.UserAccount", {userId: operatorId, username: operator, userFullName: "Spec revoke-all operator",
            currentPassword: ec.user.hashPassword(operatorPassword), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N"})
        make("moqui.security.UserAccount", {userId: managerId, username: "spec.revokeall.manager", userFullName: "Spec manager"})
        make("moqui.security.UserAccount", {userId: targetId, username: "spec.revokeall.target", userFullName: "Spec target"})
        // the operator holds both permissions; the manager only ADMIN_IDENTITY_MANAGE
        make("moqui.security.UserGroup", {userGroupId: "SPEC_RVA_OPERATORS", description: "Spec revoke-all operators"})
        make("moqui.security.UserGroup", {userGroupId: "SPEC_RVA_MANAGERS", description: "Spec identity managers"})
        for (const permission of ["ADMIN_IDENTITY_MANAGE", "ADMIN_IDENTITY_GLOBAL"])
            make("moqui.security.UserGroupPermission", {userGroupId: "SPEC_RVA_OPERATORS", userPermissionId: permission, fromDate: 0})
        make("moqui.security.UserGroupPermission", {userGroupId: "SPEC_RVA_MANAGERS", userPermissionId: "ADMIN_IDENTITY_MANAGE", fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_RVA_OPERATORS", userId: operatorId, fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_RVA_MANAGERS", userId: managerId, fromDate: 0})
        // the target's credentials of several kinds, a code for an app not used yet, and a job that runs
        make("moqui.security.UserAppCode", {codeHash: "spec-rva-code", userId: targetId, expireDate: later})
        make("moqui.server.Visit", {visitId: "SPEC_RVA_VISIT", userId: targetId, fromDate: now})
        make("moqui.server.HttpSession", {sessionId: "SPEC_RVA_SESSION", userId: targetId, visitId: "SPEC_RVA_VISIT", sessionToken: "t"})
        make("moqui.security.user.WebPushSubscription", {webPushSubscriptionId: "SPEC_RVA_PUSH", userId: targetId, visitId: "SPEC_RVA_VISIT",
            pushProviderEnumId: "PushWeb", endpointHash: "spec-rva", createdDate: now})
        make("moqui.security.UserLoginKey", {loginKey: "SPEC_RVA_KEY", userId: targetId, fromDate: now, description: "Spec key"})
        make("moqui.security.UserAppPassword", {appPasswordId: "SPEC_RVA_APP", userId: targetId, name: "Spec mail",
            passwordHash: "spec-rva", createdDate: now})
        make("moqui.security.UserSshKey", {sshKeyId: "SPEC_RVA_SSH", userId: targetId, fingerprint: "SHA256:specrva",
            publicKey: "ssh-ed25519 AAAA specrva", fromDate: now})
        make("moqui.xmpp.XmppFastToken", {fastTokenId: "SPEC_RVA_FAST", userId: targetId, appPasswordId: "SPEC_RVA_APP",
            userAgentId: "spec-agent", mechanism: "HT-SHA-256-NONE", token: "x", createdDate: now,
            expireDate: later})
        make("moqui.agent.AgentMcpOAuthGrant", {mcpOAuthGrantId: "SPEC_RVA_GRANT", userId: targetId, loginKey: "SPEC_RVA_KEY",
            refreshHash: "spec-refresh", approvedDate: now, refreshExpireDate: later})
        make("moqui.chat.ChatAddress", {chatAddressId: "SPEC_RVA_RADIO", userId: targetId, networkEnumId: "MnMeshCore",
            externalKey: "d1e2f3" + "0".repeat(58), addressName: "Spec radio", linkedDate: now})
        make("moqui.monitor.IngestKey", {ingestKeyId: "SPEC_RVA_INGEST", userId: targetId, source: "spec", createdDate: now, revoked: "N"})
        make("moqui.security.public.DelegatedSession", {delegatedSessionId: "SPEC_RVA_DELEGATION", userId: targetId, tokenHash: "spec-rva",
            createdDate: now, expireDate: later})
        make("moqui.service.job.ServiceJob", {jobName: JOB, serviceName: "org.moqui.impl.ServerServices.clean#PrintJobData",
            cronExpression: "0 0 3 * * ?", paused: "N"})
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const [entityName, field, id] of [
            ["moqui.service.job.ServiceJob", "jobName", JOB],
            ["moqui.security.public.DelegatedSession", "delegatedSessionId", "SPEC_RVA_DELEGATION"],
            ["moqui.monitor.IngestKey", "ingestKeyId", "SPEC_RVA_INGEST"],
            ["moqui.chat.ChatAddress", "chatAddressId", "SPEC_RVA_RADIO"],
            ["moqui.agent.AgentMcpOAuthGrant", "mcpOAuthGrantId", "SPEC_RVA_GRANT"],
            ["moqui.xmpp.XmppFastToken", "fastTokenId", "SPEC_RVA_FAST"],
            ["moqui.security.UserSshKey", "sshKeyId", "SPEC_RVA_SSH"],
            ["moqui.security.UserAppPassword", "appPasswordId", "SPEC_RVA_APP"],
            ["moqui.security.UserLoginKey", "loginKey", "SPEC_RVA_KEY"],
            ["moqui.security.user.WebPushSubscription", "webPushSubscriptionId", "SPEC_RVA_PUSH"],
            ["moqui.security.UserAppCode", "codeHash", "spec-rva-code"],
            ["moqui.server.HttpSession", "sessionId", "SPEC_RVA_SESSION"]
        ])
            ec.entity.find(entityName).condition(field, id).disableAuthz().deleteAll()
    }
})

feature("revoke#AllAccess needs both permissions and a recent sign-in, then ends each kind of credential everywhere and pauses the jobs", {
    when() {
        const manager = as("spec.revokeall.manager", () => invoke(S + "revoke#AllAccess", {reason: "Spec incident"}))
        const stale = as(operator, () => invoke(S + "revoke#AllAccess", {reason: "Spec incident"}))
        const staleKept = one("moqui.security.UserLoginKey", {loginKey: "SPEC_RVA_KEY"}).thruDate == null
        // the containment, in a transaction rolled back after its effects are read
        const began = ec.transaction.begin(null)
        let revoked, after, counted, countKept
        try {
            revoked = as(operator, () => {
                confirm()
                counted = invoke(S + "revoke#AllAccess", {reason: "Spec incident", countOnly: true})
                countKept = one("moqui.security.UserLoginKey", {loginKey: "SPEC_RVA_KEY"}).thruDate == null
                return invoke(S + "revoke#AllAccess", {reason: "Spec incident"})
            })
            after = {
                key: one("moqui.security.UserLoginKey", {loginKey: "SPEC_RVA_KEY"}).thruDate != null,
                app: one("moqui.security.UserAppPassword", {appPasswordId: "SPEC_RVA_APP"}).revokedDate != null,
                ssh: one("moqui.security.UserSshKey", {sshKeyId: "SPEC_RVA_SSH"}).thruDate != null,
                radio: one("moqui.chat.ChatAddress", {chatAddressId: "SPEC_RVA_RADIO"}).thruDate != null,
                fast: Number(one("moqui.xmpp.XmppFastToken", {fastTokenId: "SPEC_RVA_FAST"}).expireDate) <= Date.now(),
                grant: one("moqui.agent.AgentMcpOAuthGrant", {mcpOAuthGrantId: "SPEC_RVA_GRANT"}).revokedDate != null,
                ingest: one("moqui.monitor.IngestKey", {ingestKeyId: "SPEC_RVA_INGEST"}).revoked == "Y",
                delegation: one("moqui.security.public.DelegatedSession", {delegatedSessionId: "SPEC_RVA_DELEGATION"}).revokedDate != null,
                push: one("moqui.security.user.WebPushSubscription", {webPushSubscriptionId: "SPEC_RVA_PUSH"}) == null,
                code: one("moqui.security.UserAppCode", {codeHash: "spec-rva-code"}) == null,
                job: one("moqui.service.job.ServiceJob", {jobName: JOB}).paused == "Y",
                loggedOut: one("moqui.security.UserAccount", {userId: targetId}).hasLoggedOut == "Y",
                accessEnded: one("moqui.security.UserAccount", {userId: targetId}).accessEndedDate != null,
                operatorIn: one("moqui.security.UserAccount", {userId: operatorId}).hasLoggedOut != "Y"
            }
        } finally {
            ec.transaction.rollback(began, "Spec revoke-all rolled back", null)
        }
        return {manager, stale, staleKept, revoked, after, counted, countKept}
    },
    then({manager, stale, staleKept, revoked, after, counted, countKept}) {
        manager.error.includes("ADMIN_IDENTITY_GLOBAL is required")
        stale.reasonCode == "reauthRequired" && staleKept
        revoked.error == ""
        revoked.failedKinds.length == 0
        ["sessions", "loginKeys", "appPasswords", "sshKeys", "sipDevices", "meshRadios", "fastTokens", "deviceCredentials", "passDelegations",
            "ciTokens", "ingestKeys", "shareLinks", "callLinks", "issuedAccess", "portalLinks", "otherLinks", "mcpTokens",
            "factorRecoveries", "agents", "jobs"].every(kind => revoked.revokedCounts[kind] != null)
        counted.error == "" && countKept && counted.revokedCounts.loginKeys == revoked.revokedCounts.loginKeys
        counted.revokedCounts.jobs == revoked.revokedCounts.jobs && counted.pausedJobNames.length == 0
        revoked.revokedCounts.loginKeys >= 1 && revoked.revokedCounts.jobs >= 1
        revoked.pausedJobNames.includes(JOB)
        after.key && after.grant && after.app && after.push && after.ssh && after.radio && after.fast && after.ingest && after.delegation && after.code && after.job
        // the web session itself is ended at commit (end_user_sessions), which the spec rolls back: counted here
        revoked.revokedCounts.sessions >= 1
        after.loggedOut && after.accessEnded && after.operatorIn
    }
})
