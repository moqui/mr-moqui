// The Assist presenter's services (org.moqui.agent.PresenterServices, plans/Assist-Presenter.md §2.1, §2.3): a
// presenter profile's run-as user is a service user whose own groups only view (D22), and start#PresenterSession
// refuses when the presenter is off, for a caller who is not a host of the call, in an end-to-end encrypted call, for a
// profile the host may not use, and when no browser worker has room (none runs under moqui test). The worker, the
// sign-in key and the read fence over the browser's web session are Rust tests (moqui-host browser_worker,
// moqui-core user::session and screen::tests::servlets).
// Run: ./moq test framework --spec PresenterServices
const HOST = "PRESENTER_SPEC_HOST", MEMBER = "PRESENTER_SPEC_MEMBER"
const RUNAS = "PRESENTER_SPEC_RUNAS", RUNAS_PW = "PRESENTER_SPEC_RUNAS_PW", RUNAS_W = "PRESENTER_SPEC_RUNAS_W"
const CHAT = "PRESENTER_SPEC_CHAT"
const WRITERS = "PRESENTER_SPEC_WRITERS"
const PROFILE = "presenter-spec", LOCKED = "presenter-spec-locked"
const NODE = "presenter-spec-node"
const PERMISSION = "PRESENTER_SPEC_USE"
const STORE = "org.moqui.agent.AgentAdminServices.store#AgentDefinition"
const START = "org.moqui.agent.PresenterServices.start#PresenterSession"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    let thrown = ""
    try {
        out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
function make(entity, fields) {
    sys(() => { const value = ec.entity.makeValue(entity); value.setFields(fields, true, null, null); value.create() })
}
function removeAll() {
    sys(() => {
        for (const s of ec.entity.find("moqui.call.CallSession").condition("startedByUserId", HOST).condition("statusId", "!=", "CssEnded").list()) {
            s.set("statusId", "CssEnded"); s.update()
        }
        ec.entity.find("moqui.agent.AgentPresenterSession").condition("agentId", "in", [PROFILE, LOCKED]).deleteAll()
        ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", "in", [PROFILE, LOCKED]).deleteAll()
        ec.entity.find("moqui.security.ArtifactAuthz").condition("userGroupId", WRITERS).deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", WRITERS).deleteAll()
        ec.entity.find("moqui.security.UserGroup").condition("userGroupId", WRITERS).deleteAll()
        ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll()
        ec.entity.find("moqui.security.UserPermission").condition("userPermissionId", PERMISSION).deleteAll()
    })
}

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        removeAll()
        sys(() => {
            for (const userId of [HOST, MEMBER, RUNAS, RUNAS_PW, RUNAS_W, CHAT]) {
                if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() > 0) continue
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Presenter " + userId.slice(15)})
            }
            const pw = ec.entity.find("moqui.security.UserAccount").condition("userId", RUNAS_PW).one()
            pw.set("currentPassword", "x"); pw.update()
            make("moqui.security.UserPermission", {userPermissionId: PERMISSION, description: "Presenter spec: nobody holds it"})
            make("moqui.security.UserGroup", {userGroupId: WRITERS, description: "Presenter spec writers"})
            make("moqui.security.UserGroupMember", {userGroupId: WRITERS, userId: RUNAS_W, fromDate: ec.user.nowTimestamp})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: WRITERS, userGroupId: WRITERS, artifactGroupId: "SYSTEM_APP",
                authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_ALL"})
            for (const userId of [HOST]) {
                make("moqui.security.UserGroupMember", {userGroupId: "ADMIN", userId, fromDate: ec.user.nowTimestamp})
            }
            call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"})
        })
    },
    cleanupSpec() {
        login("john.doe")
        removeAll()
        sys(() => ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: "ADMIN", userId: HOST}).deleteAll())
    }
})

feature("a presenter profile needs a chat user and a run-as service user whose own groups only view", {
    when() {
        login("john.doe")
        const base = {agentId: PROFILE, agentName: "Presenter spec", surfaces: "presenter,chat", chatUserId: CHAT}
        const store = fields => { const out = as("JOHN_DOE", STORE, Object.assign({}, base, fields)); login("john.doe"); return out }
        return {
            password: store({runAsUserId: RUNAS_PW}),
            writer: store({runAsUserId: RUNAS_W}),
            noChat: store({runAsUserId: RUNAS, chatUserId: ""}),
            stored: store({runAsUserId: RUNAS}),
            locked: store({agentId: LOCKED, runAsUserId: RUNAS, usePermissionId: PERMISSION}),
        }
    },
    then({password, writer, noChat, stored, locked}) {
        password.errors.includes("has a password")
        writer.errors.includes("grant more than view")
        noChat.errors.includes("needs chatUserId")
        stored.errors == ""
        locked.errors == ""
    }
})

let callId = null

feature("start#PresenterSession refuses: off, not a host, encrypted, a profile the host may not use, no worker", {
    when() {
        ec.user.internalLoginUser(username(HOST))
        const room = sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Presenter spec", memberUserIdList: [MEMBER]}).call()).chatRoomId
        ec.message.clearErrors()
        callId = as(HOST, "org.moqui.call.CallServices.start#Call", {chatRoomId: room}).callSessionId
        const off = as(HOST, START, {callSessionId: callId, agentId: PROFILE})
        return withConf("calls/presenter@enabled", "true", () => {
            const member = as(MEMBER, START, {callSessionId: callId, agentId: PROFILE})
            const locked = as(HOST, START, {callSessionId: callId, agentId: LOCKED})
            const unknown = as(HOST, START, {callSessionId: callId, agentId: "no-such-profile"})
            const badSize = as(HOST, START, {callSessionId: callId, agentId: PROFILE, size: "9000x9000"})
            const busy = as(HOST, START, {callSessionId: callId, agentId: PROFILE, size: "1920-tall"})
            const profiles = as(HOST, "org.moqui.agent.PresenterServices.get#PresenterProfiles").profiles || []
            sys(() => { const row = ec.entity.find("moqui.call.CallSession").condition("callSessionId", callId).one()
                row.set("encryptionMode", "e2ee-sframe"); row.update() })
            const encrypted = as(HOST, START, {callSessionId: callId, agentId: PROFILE})
            return {off, member, locked, unknown, badSize, busy, profiles, encrypted}
        })
    },
    then({off, member, locked, unknown, badSize, busy, profiles, encrypted}) {
        off.reasonCode == "presenterOff"
        member.reasonCode == "notFound"
        unknown.reasonCode == "notFound"
        badSize.reasonCode == "badRequest"
        busy.reasonCode == "busy"
        busy.errors.includes("no browser worker")
        encrypted.reasonCode == "encrypted"
        // nobody holds the locked profile's permission: it is neither listed nor started
        locked.reasonCode == "notFound"
        profiles.some(p => p.agentId == PROFILE)
        !profiles.some(p => p.agentId == LOCKED)
    }
})
