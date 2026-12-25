// Sessions and account access, org.moqui.admin.IdentityServices (mr-boss plan/impl-admin.md P4; design-admin §4 Sessions,
// UserDetail AccessCredentials; F3, F4, F42): the caller's own sessions without any permission and another user's only with
// ADMIN_IDENTITY_VIEW, named by visit and never by cookie or token; a revoked session's visit ended and its web session gone,
// so its next request starts over signed out; and revoke#AccountAccess ending another user's sessions, keys, app passwords,
// SSH keys and agent triggers at once, refused without ADMIN_IDENTITY_MANAGE; and revoke#OwnAccess, the account's own sign
// out everywhere with its keys and app passwords, after a recent sign-in (SEC-WEB-06). The session refresh that signs a disabled
// account out on its next request, and the cluster end of a session, are cargo's (user::session_tests
// every_session_of_a_user_ends_and_a_disabled_account_signs_out).
// Run: ./moq test framework --spec AdminSessions
const S = "org.moqui.admin.IdentityServices."
const operator = "spec.sessions.operator"
const operatorId = "SPEC_SES_OPERATOR"
const operatorPassword = "Spec-sessions-9!"
// the signed-in user confirms who they are (the browser's ReAuth transition calls it with authorization disabled)
const confirm = () =>
    ec.service
        .sync()
        .name("org.moqui.sso.RecentAuthServices.reauthenticate#User")
        .parameters({password: operatorPassword})
        .disableAuthz()
        .call()
const self = "spec.sessions.self"
const selfId = "SPEC_SES_SELF"
const selfPassword = "Spec-sessions-self-9!"
const viewerId = "SPEC_SES_VIEWER"
const targetId = "SPEC_SES_TARGET"
const sealedId = "SPEC_SES_SEALED"
const visit = n => "SPEC_SES_VISIT_" + n

const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    // setFields leaves who made it to the create
    if (fields.createdByUserId) row.set("createdByUserId", fields.createdByUserId)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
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
// a browser session of userId: its visit and its web session row
function browser(n, userId, agent) {
    make("moqui.server.Visit", {
        visitId: visit(n),
        userId,
        fromDate: ec.user.nowTimestamp,
        initialUserAgent: agent,
        clientIpAddress: "203.0.113." + n
    })
    make("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_" + n, userId, visitId: visit(n), sessionToken: "secret-" + n})
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        // the operator's password, to confirm who they are before ending another account's credentials
        make("moqui.security.UserAccount", {userId: operatorId, username: operator, userFullName: "Spec identity operator",
            currentPassword: ec.user.hashPassword(operatorPassword), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N"})
        make("moqui.security.UserAccount", {
            userId: viewerId,
            username: "spec.sessions.viewer",
            userFullName: "Spec identity viewer"
        })
        make("moqui.security.UserAccount", {
            userId: targetId,
            username: "spec.sessions.target",
            userFullName: "Spec session target"
        })
        make("moqui.security.UserGroup", {userGroupId: "SPEC_SES_OPERATORS", description: "Spec identity operators"})
        make("moqui.security.UserGroup", {userGroupId: "SPEC_SES_VIEWERS", description: "Spec identity viewers"})
        for (const permission of ["ADMIN_IDENTITY_VIEW", "ADMIN_IDENTITY_MANAGE"])
            make("moqui.security.UserGroupPermission", {
                userGroupId: "SPEC_SES_OPERATORS",
                userPermissionId: permission,
                fromDate: 0
            })
        make("moqui.security.UserGroupPermission", {
            userGroupId: "SPEC_SES_VIEWERS",
            userPermissionId: "ADMIN_IDENTITY_VIEW",
            fromDate: 0
        })
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_SES_OPERATORS", userId: operatorId, fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_SES_VIEWERS", userId: viewerId, fromDate: 0})
        browser(1, targetId, "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) Firefox/140.0")
        browser(2, targetId, "Mozilla/5.0 (Windows NT 10.0) Chrome/130.0")
        browser(3, targetId, "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0) Safari/604.1")
        browser(4, operatorId, "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0")
        browser(5, operatorId, "Mozilla/5.0 (X11; Linux x86_64) Chrome/130.0")
        // an account holding a sealed permission the operator lacks (bounded delegation, review R1)
        make("moqui.security.UserAccount", {
            userId: sealedId,
            username: "spec.sessions.sealed",
            userFullName: "Spec sealed holder"
        })
        make("moqui.security.UserGroup", {userGroupId: "SPEC_SES_SEALED", description: "Spec sealed holders"})
        make("moqui.security.UserGroupPermission", {
            userGroupId: "SPEC_SES_SEALED",
            userPermissionId: "ADMIN_IDENTITY_GLOBAL",
            fromDate: 0
        })
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_SES_SEALED", userId: sealedId, fromDate: 0})
        browser(6, sealedId, "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0")
        // an account that signs itself out everywhere: two browsers, a key, an app password and an SSH key
        make("moqui.security.UserAccount", {userId: selfId, username: self, userFullName: "Spec self service",
            currentPassword: ec.user.hashPassword(selfPassword), passwordHashType: "argon2", passwordSalt: "", passwordBase64: "N"})
        browser(7, selfId, "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0")
        browser(8, selfId, "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0) Safari/604.1")
        make("moqui.security.UserLoginKey", {loginKey: "SPEC_SES_SELF_KEY", userId: selfId, fromDate: ec.user.nowTimestamp,
            description: "Spec self token"})
        make("moqui.security.UserAppPassword", {appPasswordId: "SPEC_SES_SELF_APP", userId: selfId, name: "Spec self mail",
            passwordHash: "y", createdDate: ec.user.nowTimestamp})
        make("moqui.security.UserSshKey", {sshKeyId: "SPEC_SES_SELF_SSH", userId: selfId, fingerprint: "SHA256:specself",
            publicKey: "ssh-ed25519 AAAA specself", fromDate: ec.user.nowTimestamp})
        // a mesh radio linked to each of three accounts
        for (const [n, id, userId] of [[1, "TARGET", targetId], [2, "SELF", selfId], [3, "OTHER", sealedId]])
            make("moqui.chat.ChatAddress", {chatAddressId: "SPEC_SES_RADIO_" + id, userId, networkEnumId: "MnMeshCore",
                externalKey: "f1a2b" + n + "0".repeat(58),
                addressName: "Spec radio", fingerprint: "f100", linkedDate: ec.user.nowTimestamp, commandKey: "spec"})
        // what the target made: an ingest key, a room's invite link and a call link; and what it set that others use
        make("moqui.monitor.IngestKey", {ingestKeyId: "SPEC_SES_INGEST", userId: targetId, source: "spec",
            createdDate: ec.user.nowTimestamp, revoked: "N"})
        make("moqui.resource.GitWebhook", {webhookId: "SPEC_SES_WEBHOOK", url: "https://hooks.example.com/build/main?team=spec",
            createdByUserId: targetId})
        make("moqui.call.CallLink", {callLinkId: "SPEC_SES_CALL_LINK", tokenHash: "spec-ses-link", name: "Spec meeting",
            ownerUserId: targetId, policyEnumId: "ClpLobby", createdDate: ec.user.nowTimestamp})
        make("moqui.chat.ChatBridge", {chatBridgeId: "SPEC_SES_BRIDGE", name: "Spec own bridge", typeEnumId: "CbtGroupMe",
            adapterName: "groupme", statusId: "CbsNotConnected", ownerUserId: targetId})
        // the target's credentials and an agent trigger that runs as the target
        make("moqui.security.UserLoginKey", {
            loginKey: "SPEC_SES_KEY_HASH",
            userId: targetId,
            fromDate: ec.user.nowTimestamp,
            description: "Spec token"
        })
        // an MCP client the target approved, whose current access token is that key
        make("moqui.agent.AgentMcpOAuthGrant", {mcpOAuthGrantId: "SPEC_SES_GRANT", userId: targetId,
            loginKey: "SPEC_SES_KEY_HASH", refreshHash: "spec-refresh", approvedDate: ec.user.nowTimestamp,
            refreshExpireDate: Number(ec.user.nowTimestamp) + 86400000})
        make("moqui.security.UserAppPassword", {
            appPasswordId: "SPEC_SES_APP",
            userId: targetId,
            name: "Spec phone mail",
            passwordHash: "x",
            createdDate: ec.user.nowTimestamp
        })
        make("moqui.security.UserSshKey", {
            sshKeyId: "SPEC_SES_SSH",
            userId: targetId,
            fingerprint: "SHA256:spec",
            publicKey: "ssh-ed25519 AAAA spec",
            fromDate: ec.user.nowTimestamp
        })
        // a phone whose last registration is on its state row (SipDeviceState), not the device's
        make("moqui.call.SipDevice", {sipDeviceId: "SPEC_SES_PHONE", userId: targetId, username: "spec-ses-phone",
            name: "Spec desk phone", statusId: "SdsActive", createdDate: ec.user.nowTimestamp})
        make("moqui.call.SipDeviceState", {sipDeviceId: "SPEC_SES_PHONE", lastSeenDate: new Date(1700000000000)})
        make("moqui.agent.AgentTrigger", {
            triggerId: "SPEC_SES_TRIGGER",
            agentId: "SPEC_SES_AGENT",
            runAsUserId: targetId,
            description: "Spec trigger",
            paused: "N"
        })
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const [entityName, conditions] of [
            ["moqui.agent.AgentTrigger", {triggerId: "SPEC_SES_TRIGGER"}],
            ["moqui.security.FactorRecovery", {userId: targetId}],
            ["moqui.security.FactorRecovery", {userId: viewerId}],
            ["moqui.chat.ChatAddress", {userId: targetId}],
            ["moqui.chat.ChatAddress", {userId: selfId}],
            ["moqui.chat.ChatAddress", {userId: sealedId}],
            ["moqui.monitor.IngestKey", {ingestKeyId: "SPEC_SES_INGEST"}],
            ["moqui.resource.GitWebhook", {webhookId: "SPEC_SES_WEBHOOK"}],
            ["moqui.call.CallLink", {callLinkId: "SPEC_SES_CALL_LINK"}],
            ["moqui.chat.ChatBridge", {chatBridgeId: "SPEC_SES_BRIDGE"}],
            ["moqui.agent.AgentMcpOAuthGrant", {userId: targetId}],
            ["moqui.call.SipDeviceState", {sipDeviceId: "SPEC_SES_PHONE"}],
            ["moqui.call.SipDevice", {sipDeviceId: "SPEC_SES_PHONE"}],
            ["moqui.security.UserSshKey", {userId: targetId}],
            ["moqui.security.UserAppPassword", {userId: targetId}],
            ["moqui.security.UserLoginKey", {userId: targetId}],
            ["moqui.server.HttpSession", {userId: targetId}],
            ["moqui.server.HttpSession", {userId: operatorId}],
            ["moqui.server.Visit", {userId: targetId}],
            ["moqui.server.Visit", {userId: operatorId}],
            ["moqui.server.HttpSession", {userId: sealedId}],
            ["moqui.server.Visit", {userId: sealedId}],
            ["moqui.security.UserSshKey", {userId: selfId}],
            ["moqui.security.UserAppPassword", {userId: selfId}],
            ["moqui.security.UserLoginKey", {userId: selfId}],
            ["moqui.server.HttpSession", {userId: selfId}],
            ["moqui.server.Visit", {userId: selfId}]
        ])
            ec.entity.find(entityName).condition(conditions).disableAuthz().deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a user lists and ends their own sessions with no permission, never another user's", {
    when() {
        return as("spec.sessions.target", () => ({
            own: invoke(S + "find#Sessions"),
            other: invoke(S + "find#Sessions", {userId: operatorId}),
            // the operator's session is not the target's to end: refused and counted, not ended
            foreign: invoke(S + "revoke#Sessions", {sessionKeyList: [visit(4)]}),
            ended: invoke(S + "revoke#Sessions", {sessionKeyList: [visit(3)]})
        }))
    },
    then({own, other, foreign, ended}) {
        own.error == ""
        own.sessionList.length == 3 && own.activeCount == 3
        own.sessionList.every(row => row.userId == "SPEC_SES_TARGET" && row.state == "active")
        own.sessionList.some(row => row.clientSummary == "Firefox on macOS")
        // a session is its visit: no cookie, token or user agent comes back
        !JSON.stringify(own).includes("secret-") && !JSON.stringify(own).includes("SPEC_SES_SESSION_")
        !JSON.stringify(own).includes("Mozilla")
        other.error.includes("ADMIN_IDENTITY_VIEW")
        foreign.refusedCount == 1 && foreign.sessionCount == 0
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_4"}) != null
        ended.sessionCount == 1 && ended.refusedCount == 0
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_3"}) == null
        one("moqui.server.Visit", {visitId: visit(3)}).thruDate != null
    }
})

feature("an identity operator reads another user's sessions and ends one, a viewer only reads them", {
    when() {
        return {
            viewer: as("spec.sessions.viewer", () => ({
                found: invoke(S + "find#Sessions", {userId: targetId, activeOnly: true}),
                // every account's, narrowed to those whose name holds the text, whatever its case
                named: invoke(S + "find#Sessions", {allUsers: true, text: "SESSIONS.TARGET", activeOnly: true}),
                revoked: invoke(S + "revoke#Sessions", {sessionKeyList: [visit(2)]}),
                credentials: invoke(S + "get#AccountCredentials", {userId: targetId})
            })),
            // without a sign-in in the last five minutes another account's session is not ended; after confirming it is
            operator: as(operator, () => {
                const listed = invoke(S + "find#Sessions", {userIdList: [targetId], activeOnly: true})
                const stale = invoke(S + "revoke#Sessions", {userId: targetId, sessionKeyList: [visit(2)]})
                const staleKept = one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_2"}) != null
                confirm()
                return {listed, stale, staleKept, revoked: invoke(S + "revoke#Sessions", {userId: targetId, sessionKeyList: [visit(2)]})}
            })
        }
    },
    then({viewer, operator}) {
        operator.stale.error.includes("Confirm it is you") && operator.stale.reasonCode == "reauthRequired"
        operator.stale.sessionCount == 0 && operator.staleKept
        viewer.found.error == "" && viewer.found.sessionList.length >= 1
        viewer.named.sessionList.length >= 1 && viewer.named.sessionList.every(row => row.userId == targetId)
        viewer.revoked.refusedCount == 1 && viewer.revoked.sessionCount == 0
        viewer.credentials.error == ""
        viewer.credentials.credentialList.some(row => row.kind == "accessToken" && row.description == "Spec token")
        viewer.credentials.credentialList.some(row => row.kind == "sshKey" && row.fingerprint == "SHA256:spec")
        viewer.credentials.credentialList.some(row => row.kind == "sipDevice" && row.lastUsedDate == 1700000000000)
        !JSON.stringify(viewer.credentials).includes("ssh-ed25519") &&
            !JSON.stringify(viewer.credentials).includes("passwordHash")
        operator.listed.sessionList.every(row => row.userId == "SPEC_SES_TARGET")
        operator.revoked.sessionCount == 1
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_2"}) == null
    }
})

// With server-stats@visit-enabled false a session has a key of its own in its visit's place (user/session.rs): it names no
// device, and is listed and ended by the same rules, the PASS delegation issued in it too.
feature("where the server keeps no visits a live session is still listed, and ended by who may", {
    when() {
        const keyed = {target: "session:" + "a1".repeat(16), other: "session:" + "b2".repeat(16)}
        for (const [name, userId] of [["target", targetId], ["other", sealedId]]) {
            make("moqui.server.HttpSession", {sessionId: "SPEC_SES_KEYED_" + name, userId, visitId: keyed[name],
                sessionToken: "secret-" + name, attributes: JSON.stringify({moquiSignedInAt: 1700000000000})})
            make("moqui.security.public.DelegatedSession", {delegatedSessionId: "SPEC_SES_DELEGATED_" + name, userId, visitId: keyed[name]})
        }
        const kept = () => one("moqui.server.HttpSession", {sessionId: "SPEC_SES_KEYED_target"}) != null
        const row = found => found.sessionList.find(session => session.sessionKey == keyed.target)
        const viewer = as("spec.sessions.viewer", () => ({
            found: row(invoke(S + "find#Sessions", {userId: targetId})),
            revoked: invoke(S + "revoke#Sessions", {sessionKeyList: [keyed.target]})
        }))
        const refusedKept = kept()
        const target = as("spec.sessions.target", () => ({
            foreign: invoke(S + "revoke#Sessions", {sessionKeyList: [keyed.other]}),
            ended: invoke(S + "revoke#Sessions", {sessionKeyList: [keyed.target]}),
            left: row(invoke(S + "find#Sessions"))
        }))
        const delegated = name => one("moqui.security.public.DelegatedSession", {delegatedSessionId: "SPEC_SES_DELEGATED_" + name})
        const ended = {own: delegated("target").revokedDate, other: delegated("other").revokedDate}
        const otherKept = one("moqui.server.HttpSession", {sessionId: "SPEC_SES_KEYED_other"}) != null
        for (const name of ["target", "other"]) {
            ec.entity.find("moqui.security.public.DelegatedSession").condition({delegatedSessionId: "SPEC_SES_DELEGATED_" + name}).disableAuthz().deleteAll()
            ec.entity.find("moqui.server.HttpSession").condition({sessionId: "SPEC_SES_KEYED_" + name}).disableAuthz().deleteAll()
        }
        return {viewer, refusedKept, target, ended, otherKept, keptAfter: kept()}
    },
    then({viewer, refusedKept, target, ended, otherKept, keptAfter}) {
        viewer.found.state == "active" && viewer.found.userId == targetId && !viewer.found.current
        viewer.found.clientSummary == "Device not recorded" && viewer.found.clientAddress == ""
        viewer.found.startedDate == 1700000000000
        viewer.revoked.refusedCount == 1 && viewer.revoked.sessionCount == 0
        refusedKept
        target.foreign.refusedCount == 1 && target.foreign.sessionCount == 0
        otherKept && ended.other == null
        target.ended.sessionCount == 1 && target.ended.refusedCount == 0
        target.left == null && !keptAfter
        ended.own != null
    }
})

feature("revoke#AccountAccess ends another user's sessions, keys, app passwords, SSH keys and triggers at once", {
    when() {
        const refused = as("spec.sessions.viewer", () => invoke(S + "revoke#AccountAccess", {userId: targetId}))
        const self = as(operator, () => invoke(S + "revoke#AccountAccess", {userId: operatorId}))
        // a session alone (no sign-in in the last five minutes) ends no credential; after confirming who they are, it does
        const stale = as(operator, () => invoke(S + "revoke#AccountAccess", {userId: targetId, reason: "Device lost"}))
        const staleKept = one("moqui.security.UserLoginKey", {loginKey: "SPEC_SES_KEY_HASH"}).thruDate == null &&
            one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_1"}) != null
        // a recovery of its second factor under way, one asked for and not begun, and another account's
        for (const [factorRecoveryId, userId, statusId] of [["SPEC_SES_FREC_1", targetId, "FrecReady"], ["SPEC_SES_FREC_2", targetId, "FrecRequested"],
            ["SPEC_SES_FREC_3", viewerId, "FrecReady"]])
            make("moqui.security.FactorRecovery", {factorRecoveryId, userId, statusId, verifyMethodEnumId: "FvmMailbox",
                requestedDate: ec.user.nowTimestamp, codeHash: "spec-code", linkHash: "spec-link-" + factorRecoveryId, cancelHash: "spec-cancel-" + factorRecoveryId})
        const revoked = as(operator, () => {
            confirm()
            return invoke(S + "revoke#AccountAccess", {userId: targetId, reason: "Device lost"})
        })
        const sealed = as(operator, () => ({
            access: invoke(S + "revoke#AccountAccess", {userId: sealedId}),
            session: invoke(S + "revoke#Sessions", {sessionKeyList: [visit(6)]})
        }))
        return {refused, self, stale, staleKept, revoked, sealed}
    },
    then({refused, self, stale, staleKept, revoked, sealed}) {
        refused.error.includes("ADMIN_IDENTITY_MANAGE")
        self.error.includes("your account settings")
        stale.error.includes("Confirm it is you") && stale.reasonCode == "reauthRequired"
        staleKept
        // an account holding a sealed permission the operator lacks is not the operator's to sign out
        sealed.access.error.includes("ADMIN_IDENTITY_GLOBAL")
        sealed.session.refusedCount == 1 && sealed.session.sessionCount == 0
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_6"}) != null
        revoked.error == "" && revoked.failedKinds.length == 0
        revoked.revokedCounts.sessions == 1
        revoked.revokedCounts.loginKeys == 1 && revoked.revokedCounts.appPasswords == 1 && revoked.revokedCounts.sshKeys == 1
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_1"}) == null
        one("moqui.security.UserLoginKey", {loginKey: "SPEC_SES_KEY_HASH"}).thruDate != null
        // with its access token the MCP client's grant ends
        one("moqui.agent.AgentMcpOAuthGrant", {mcpOAuthGrantId: "SPEC_SES_GRANT"}).revokedDate != null
        one("moqui.security.UserAppPassword", {appPasswordId: "SPEC_SES_APP"}).revokedDate != null
        one("moqui.security.UserSshKey", {sshKeyId: "SPEC_SES_SSH"}).thruDate != null
        one("moqui.agent.AgentTrigger", {triggerId: "SPEC_SES_TRIGGER"}).paused == "Y"
        one("moqui.security.UserAccount", {userId: targetId}).hasLoggedOut == "Y"
        // its radio is unlinked, another account's is not, and what it made ends
        revoked.revokedCounts.meshRadios == 1 && one("moqui.chat.ChatAddress", {chatAddressId: "SPEC_SES_RADIO_TARGET"}).thruDate != null
        one("moqui.chat.ChatAddress", {chatAddressId: "SPEC_SES_RADIO_TARGET"}).commandKey == null
        one("moqui.chat.ChatAddress", {chatAddressId: "SPEC_SES_RADIO_OTHER"}).thruDate == null
        revoked.revokedCounts.ingestKeys == 1 && one("moqui.monitor.IngestKey", {ingestKeyId: "SPEC_SES_INGEST"}).revoked == "Y"
        revoked.revokedCounts.callLinks == 1 && one("moqui.call.CallLink", {callLinkId: "SPEC_SES_CALL_LINK"}).revokedDate != null
        // whoever began a recovery of its second factor cannot finish it: no code or link of one is left
        revoked.revokedCounts.factorRecoveries == 2
        ["SPEC_SES_FREC_1", "SPEC_SES_FREC_2"].map(factorRecoveryId => one("moqui.security.FactorRecovery", {factorRecoveryId}))
            .every(row => row.statusId == "FrecCancelled" && row.codeHash == null && row.linkHash == null && row.cancelHash == null)
        one("moqui.security.FactorRecovery", {factorRecoveryId: "SPEC_SES_FREC_3"}).statusId == "FrecReady"
        // its chat bridge and its webhook go on, and the answer names them, the webhook by its host
        revoked.leftList.map(row => row.kind + " " + row.name).sort().join() == "chatBridge Spec own bridge,gitWebhook hooks.example.com"
        one("moqui.chat.ChatBridge", {chatBridgeId: "SPEC_SES_BRIDGE"}).statusId == "CbsNotConnected"
        // the operator's own sessions are untouched
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_4"}) != null
    }
})

feature("ending one device's key ends its other keys and names the keys for one service made on it", {
    when() {
        const key = fields => make("moqui.security.UserLoginKey", Object.assign({userId: targetId, scope: "account",
            deviceName: "Spec laptop", fromDate: ec.user.nowTimestamp, thruDate: new Date(Date.now() + 3600000)}, fields))
        key({loginKey: "SPEC_SES_DEVICE_OLD", description: "renewed:SPEC_SES_DEVICE_NEW"})
        key({loginKey: "SPEC_SES_DEVICE_NEW"})
        key({loginKey: "SPEC_SES_DEVICE_GIT", scope: "git", deviceName: "Spec build host", madeByLoginKey: "SPEC_SES_DEVICE_NEW"})
        return as(operator, () => {
            confirm()
            return invoke(S + "revoke#AccountAccess",
                {userId: targetId, credentialKind: "deviceKey", credentialId: "SPEC_SES_DEVICE_OLD"})
        })
    },
    then({error, revokedCounts, leftList}) {
        const inDate = loginKey => Number(one("moqui.security.UserLoginKey", {loginKey}).thruDate) > Date.now()
        error == ""
        revokedCounts.deviceKey == 2
        !inDate("SPEC_SES_DEVICE_OLD") && !inDate("SPEC_SES_DEVICE_NEW")
        inDate("SPEC_SES_DEVICE_GIT")
        leftList.length == 1 && leftList[0].kind == "scopedKey" && leftList[0].name == "Spec build host" && leftList[0].where == "git"
    }
})

// As the user's page and the account lifecycle call it: with a new transaction asked for, each kind commits on its own.
feature("what revoke#AccountAccess ended stays ended and is counted, whatever becomes of the caller's transaction", {
    when() {
        const createdDate = ec.user.nowTimestamp
        make("moqui.security.UserAppPassword", {appPasswordId: "SPEC_SES_APP_2", userId: targetId, name: "Spec second mail",
            passwordHash: "spec-ses-2", createdDate})
        make("moqui.security.UserSshKey", {sshKeyId: "SPEC_SES_SSH_2", userId: targetId, fingerprint: "SHA256:spec2",
            publicKey: "ssh-ed25519 AAAA spec2", fromDate: createdDate})
        return as(operator, () => {
            confirm()
            const began = ec.transaction.begin(null)
            try {
                return ec.service.sync().name(S + "revoke#AccountAccess").requireNewTransaction(true)
                    .parameters({userId: targetId, kindList: ["appPasswords", "sshKeys"], reason: "Device lost"}).call()
            } finally {
                ec.transaction.rollback(began, "Spec caller rolled back", null)
            }
        })
    },
    then({revokedCounts, failedKinds}) {
        failedKinds.length == 0
        revokedCounts.appPasswords == 1 && revokedCounts.sshKeys == 1
        one("moqui.security.UserAppPassword", {appPasswordId: "SPEC_SES_APP_2"}).revokedDate != null
        one("moqui.security.UserSshKey", {sshKeyId: "SPEC_SES_SSH_2"}).thruDate != null
    }
})

// SEC-WEB-06: the account Security page's "sign out everywhere and end my keys and app passwords", self-service with no
// permission, needs a sign-in in the last five minutes; then every session of the account ends (hasLoggedOut, so this
// one too at its next request) with its login keys, app passwords and mesh radios, and its SSH keys and other accounts are left.
feature("revoke#OwnAccess signs the account out everywhere and ends its keys and app passwords after a recent sign-in", {
    when() {
        const stale = as(self, () => invoke(S + "revoke#OwnAccess"))
        const staleKept = one("moqui.security.UserLoginKey", {loginKey: "SPEC_SES_SELF_KEY"}).thruDate == null &&
            one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_7"}) != null
        const done = as(self, () => {
            ec.service.sync().name("org.moqui.sso.RecentAuthServices.reauthenticate#User")
                .parameters({password: selfPassword}).disableAuthz().call()
            return invoke(S + "revoke#OwnAccess")
        })
        return {stale, staleKept, done}
    },
    then({stale, staleKept, done}) {
        stale.error.includes("Confirm it is you") && stale.reasonCode == "reauthRequired"
        staleKept
        done.error == "" && done.failedKinds.length == 0
        done.revokedCounts.sessions == 2 && done.revokedCounts.loginKeys == 1 && done.revokedCounts.appPasswords == 1
        done.revokedCounts.meshRadios == 1 && one("moqui.chat.ChatAddress", {chatAddressId: "SPEC_SES_RADIO_SELF"}).thruDate != null
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_7"}) == null
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_8"}) == null
        one("moqui.security.UserLoginKey", {loginKey: "SPEC_SES_SELF_KEY"}).thruDate != null
        one("moqui.security.UserAppPassword", {appPasswordId: "SPEC_SES_SELF_APP"}).revokedDate != null
        one("moqui.security.UserSshKey", {sshKeyId: "SPEC_SES_SELF_SSH"}).thruDate == null
        one("moqui.security.UserAccount", {userId: selfId}).hasLoggedOut == "Y"
        one("moqui.security.UserAccount", {userId: selfId}).accessEndedDate != null
        one("moqui.server.HttpSession", {sessionId: "SPEC_SES_SESSION_4"}) != null
    }
})
