// The Assist presenter's services (org.moqui.agent.PresenterServices, plans/archive/Assist-Presenter.md §2.1, §2.3): a
// presenter profile's run-as user is a service user whose own groups only view (D22), and start#PresenterSession
// refuses when the presenter is off, for a caller who is not a host of the call, in an end-to-end encrypted call, for a
// profile the host may not use, a call with a presenter or no room, a profile whose account writes, external sites, and
// when no browser worker has room (none runs under moqui test). Directors pause, hosts resume, and the panel's data is
// theirs alone. The worker, the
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
        ec.entity.find("moqui.agent.AgentPresenterRequest").condition("presenterSessionId", "like", "PRESENTER_SPEC%").deleteAll()
        ec.entity.find("moqui.agent.AgentPresenterDirector").condition("presenterSessionId", "like", "PRESENTER_SPEC%").deleteAll()
        ec.entity.find("moqui.agent.AgentPresenterSession").condition("agentId", "in", [PROFILE, LOCKED]).deleteAll()
        ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", "in", [PROFILE, LOCKED]).deleteAll()
        ec.entity.find("moqui.security.ArtifactAuthz").condition("userGroupId", WRITERS).deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", WRITERS).deleteAll()
        ec.entity.find("moqui.security.UserGroup").condition("userGroupId", WRITERS).deleteAll()
        ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll()
        ec.entity.find("moqui.chat.ChatRoomMember").condition("userId", CHAT).deleteAll()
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
        assert.ok(ec.user.internalLoginUser("john.doe"))
        removeAll()
        sys(() => ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: "ADMIN", userId: HOST}).deleteAll())
    }
})

feature("a presenter profile needs a chat user and a run-as service user whose own groups only view", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const base = {agentId: PROFILE, agentName: "Presenter spec", surfaces: "presenter,chat", chatUserId: CHAT}
        const store = fields => {
            const out = as("JOHN_DOE", STORE, Object.assign({}, base, fields))
            assert.ok(ec.user.internalLoginUser("john.doe"))
            return out
        }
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
            sys(() => { const row = ec.entity.find("moqui.call.CallSession").condition("callSessionId", callId).one()
                row.set("encryptionMode", "dtls-srtp"); row.update() })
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

feature("the presenter's leg: an agent member's publish-only leg, never a person, on the browser stage in Hosts mode; removed, it ends the presenter", {
    when() {
        const room = sys(() => ec.entity.find("moqui.call.CallSession").condition("callSessionId", callId).one().chatRoomId)
        const notAgent = as(HOST, "org.moqui.call.CallAgentServices.join#BrowserLeg", {callSessionId: callId, agentUserId: CHAT})
        const added = as(HOST, "org.moqui.chat.ChatServices.add#Member", {chatRoomId: room, userId: CHAT, roleEnumId: "CmrAgent",
            agentRef: "org.moqui.agent.AgentServices.handle#ChatMessage"})
        if (added.errors) throw new Error("the agent member was not added: " + added.errors)
        const joined = as(HOST, "org.moqui.call.CallAgentServices.join#BrowserLeg", {callSessionId: callId, agentUserId: CHAT})
        const again = as(HOST, "org.moqui.call.CallAgentServices.join#BrowserLeg", {callSessionId: callId, agentUserId: CHAT})
        make("moqui.agent.AgentPresenterSession", {presenterSessionId: "PRESENTER_SPEC_1", callSessionId: callId, agentId: PROFILE,
            startedByUserId: HOST, statusId: "AgpnLive", callLegId: joined.callLegId, startDate: ec.user.nowTimestamp})
        const hostsMode = as(HOST, "org.moqui.call.CallServices.set#CallShareMode", {callSessionId: callId, shareModeEnumId: "CsmHosts"})
        const presented = as(HOST, "org.moqui.call.CallAgentServices.present#BrowserLeg", {callLegId: joined.callLegId})
        const view = as(HOST, "org.moqui.call.CallServices.get#Call", {callSessionId: callId}).call
        const presenterPart = (view.participants || []).find(p => p.userId == CHAT)
        const removed = as(HOST, "org.moqui.call.CallServices.remove#Participant", {callSessionId: callId,
            callParticipantId: joined.callParticipantId})
        // legLeft#Presenter runs once the removal commits
        const read = () => sys(() => ec.entity.find("moqui.agent.AgentPresenterSession").condition("presenterSessionId", "PRESENTER_SPEC_1").one())
        const until = Date.now() + 5000
        while (read().statusId != "AgpnEnded" && Date.now() < until) sleep(20)
        const session = read()
        const after = as(HOST, "org.moqui.call.CallServices.get#Call", {callSessionId: callId}).call
        return {notAgent, joined, again, hostsMode, presented, view, presenterPart, removed, session, after}
    },
    then({notAgent, joined, again, hostsMode, presented, view, presenterPart, removed, session, after}) {
        notAgent.reasonCode == "notAllowed"
        joined.errors == ""
        again.repeated == true
        again.callLegId == joined.callLegId
        hostsMode.errors == ""
        presented.presented == true
        view.stage.kind == "browser"
        view.stage.callLegId == joined.callLegId
        presenterPart.browser == true
        presenterPart.inCall == false
        removed.errors == ""
        session.statusId == "AgpnEnded"
        session.endReason == "removed"
        after.status == "active"
        after.stage.callLegId == null
    }
})

feature("directing: a host or a director requests; anyone else in the call asks and a host decides; a host drops and revokes", {
    when() {
        const P = "org.moqui.agent.PresenterServices."
        const joined = as(MEMBER, "org.moqui.call.CallServices.join#Call", {callSessionId: callId})
        // paused, so the queue holds its requests and no run starts
        make("moqui.agent.AgentPresenterSession", {presenterSessionId: "PRESENTER_SPEC_2", callSessionId: callId, agentId: PROFILE,
            startedByUserId: HOST, statusId: "AgpnPaused", pauseReason: "spec", startDate: ec.user.nowTimestamp})
        const id = "PRESENTER_SPEC_2"
        const notDirector = as(MEMBER, P + "request#Presenter", {presenterSessionId: id, requestText: "open the dashboard"})
        const asked = as(MEMBER, P + "ask#Presenter", {presenterSessionId: id, requestText: "show the west region"})
        // the text has a limit, and a person has five asks waiting at most
        const tooLong = as(MEMBER, P + "ask#Presenter", {presenterSessionId: id, requestText: "x".repeat(4001)})
        const more = [2, 3, 4, 5, 6].map(n => as(MEMBER, P + "ask#Presenter", {presenterSessionId: id, requestText: `ask ${n}`}))
        const memberDecides = as(MEMBER, P + "decide#PresenterAsk", {presenterRequestId: asked.presenterRequestId, decision: "once"})
        const decided = as(HOST, P + "decide#PresenterAsk", {presenterRequestId: asked.presenterRequestId, decision: "director"})
        const again = as(HOST, P + "decide#PresenterAsk", {presenterRequestId: asked.presenterRequestId, decision: "once"})
        const direct = as(MEMBER, P + "request#Presenter", {presenterSessionId: id, requestText: "filter to west"})
        const dropped = as(HOST, P + "drop#PresenterRequest", {presenterRequestId: direct.presenterRequestId})
        const hostRequest = as(HOST, P + "request#Presenter", {presenterSessionId: id, requestText: "go back"})
        const pair = {presenterSessionId: id, userId: MEMBER}
        const first = as(HOST, P + "grant#PresenterDirector", pair)
        const revoke = {...pair, agentPresenterDirectorId: first.agentPresenterDirectorId}
        const revoked = as(HOST, P + "revoke#PresenterDirector", revoke)
        const afterRevoke = as(MEMBER, P + "request#Presenter", {presenterSessionId: id, requestText: "one more"})
        const renewal = as(HOST, P + "grant#PresenterDirector", pair)
        const stale = as(HOST, P + "revoke#PresenterDirector", revoke)
        const periods = sys(() => Array.from(ec.entity.find("moqui.agent.AgentPresenterDirector").condition(pair).list()))
        const status = requestId => sys(() => ec.entity.find("moqui.agent.AgentPresenterRequest").condition("presenterRequestId", requestId).one().statusId)
        return {joined, notDirector, asked, tooLong, more, memberDecides, decided, again, direct, dropped, hostRequest, revoked, afterRevoke, first, renewal, stale, periods,
            askStatus: status(asked.presenterRequestId), droppedStatus: status(direct.presenterRequestId),
            hostStatus: status(hostRequest.presenterRequestId)}
    },
    then(r) {
        r.joined.errors == ""
        r.notDirector.reasonCode == "notFound"
        r.asked.statusId == "AgpqAsked"
        r.tooLong.reasonCode == "badRequest"
        r.more.slice(0, 4).every(one => one.statusId == "AgpqAsked")
        r.more[4].reasonCode == "tooMany"
        r.memberDecides.reasonCode == "notAllowed"
        r.decided.errors == ""
        r.again.reasonCode == "decided"
        r.askStatus == "AgpqQueued"
        r.direct.statusId == "AgpqQueued"
        r.droppedStatus == "AgpqDropped"
        r.hostStatus == "AgpqQueued"
        r.revoked.errors == ""
        r.afterRevoke.reasonCode == "notFound"
        r.first.agentPresenterDirectorId && r.renewal.agentPresenterDirectorId
        r.first.agentPresenterDirectorId != r.renewal.agentPresenterDirectorId
        r.stale.reasonCode == "staleGrant"
        r.periods.length == 2 && r.periods.every(row => row.grantedByUserId == HOST)
        r.periods.some(row => row.agentPresenterDirectorId == r.first.agentPresenterDirectorId && row.thruDate != null)
        r.periods.some(row => row.agentPresenterDirectorId == r.renewal.agentPresenterDirectorId && row.thruDate == null)
    }
})

feature("a director pauses and only a host resumes; the panel's requests and acts are for the hosts and the directors", {
    when() {
        const P = "org.moqui.agent.PresenterServices."
        const id = "PRESENTER_SPEC_3"
        make("moqui.agent.AgentPresenterSession", {presenterSessionId: id, callSessionId: callId, agentId: PROFILE,
            startedByUserId: HOST, statusId: "AgpnLive", startDate: ec.user.nowTimestamp})
        // MEMBER's director grant was revoked above
        const panelBefore = as(MEMBER, P + "get#PresenterPanel", {presenterSessionId: id})
        const pauseBefore = as(MEMBER, P + "pause#PresenterSession", {presenterSessionId: id})
        as(HOST, P + "grant#PresenterDirector", {presenterSessionId: id, userId: MEMBER})
        const panel = as(MEMBER, P + "get#PresenterPanel", {presenterSessionId: id})
        const paused = as(MEMBER, P + "pause#PresenterSession", {presenterSessionId: id})
        const memberResume = as(MEMBER, P + "resume#PresenterSession", {presenterSessionId: id})
        const hostResume = as(HOST, P + "resume#PresenterSession", {presenterSessionId: id})
        return {panelBefore, pauseBefore, panel, paused, memberResume, hostResume}
    },
    then(r) {
        r.panelBefore.reasonCode == "notFound"
        r.panelBefore.queue == null
        r.pauseBefore.reasonCode == "notFound"
        r.panel.errors == ""
        r.panel.directors.includes(MEMBER)
        Array.isArray(r.panel.queue)
        r.paused.statusId == "AgpnPaused"
        r.memberResume.reasonCode == "notFound"
        r.hostResume.statusId == "AgpnLive"
    }
})

feature("start#PresenterSession refuses: a call with a presenter, a call with no room, a profile whose account writes, external sites", {
    when() {
        const writer = "presenter-spec-writer"
        make("moqui.agent.AgentDefinition", {agentId: writer, agentName: "Presenter spec writer", surfaces: "presenter",
            chatUserId: CHAT, runAsUserId: RUNAS_W})
        try {
            return withConf("calls/presenter@enabled", "true", () => {
                // PRESENTER_SPEC_3 is live on the call
                const exists = as(HOST, START, {callSessionId: callId, agentId: PROFILE})
                // a meeting link made without a room is such a call
                const direct = as(HOST, "org.moqui.call.CallServices.start#Call", {calleeUserIdList: [MEMBER]})
                sys(() => { const row = ec.entity.find("moqui.call.CallSession").condition("callSessionId", direct.callSessionId).one()
                    row.set("chatRoomId", null); row.update() })
                const noRoom = as(HOST, START, {callSessionId: direct.callSessionId, agentId: PROFILE})
                sys(() => { const row = ec.entity.find("moqui.agent.AgentPresenterSession").condition("presenterSessionId", "PRESENTER_SPEC_3").one()
                    row.set("statusId", "AgpnEnded"); row.update() })
                const profile = as(HOST, START, {callSessionId: callId, agentId: writer})
                const external = as(HOST, START, {callSessionId: callId, agentId: PROFILE, externalWeb: true})
                return {exists, noRoom, profile, external}
            })
        } finally {
            sys(() => ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", writer).deleteAll())
        }
    },
    then({exists, noRoom, profile, external}) {
        exists.reasonCode == "exists"
        noRoom.reasonCode == "noRoom"
        profile.reasonCode == "profile"
        profile.errors.includes("grant more than view")
        external.reasonCode == "notYet"
    }
})

feature("a host changes the size and the settings; raises the limit once, up to the profile's maximum, and a presenter paused at it goes on", {
    when() {
        const P = "org.moqui.agent.PresenterServices."
        const id = "PRESENTER_SPEC_4"
        make("moqui.agent.AgentPresenterSession", {presenterSessionId: id, callSessionId: callId, agentId: PROFILE,
            startedByUserId: HOST, statusId: "AgpnPaused", pauseReason: "sessionCap", size: "1440x900x1", guestsView: "N",
            agentMayResize: "N", usedTokens: 1200, capTokens: 1000, startDate: ec.user.nowTimestamp})
        const memberUpdate = as(MEMBER, P + "update#PresenterSession", {presenterSessionId: id, size: "390"})
        const badSize = as(HOST, P + "update#PresenterSession", {presenterSessionId: id, size: "10x10"})
        const updated = as(HOST, P + "update#PresenterSession", {presenterSessionId: id, size: "390", guestsView: true})
        const kept = as(HOST, P + "update#PresenterSession", {presenterSessionId: id, agentMayResize: true})
        const noMax = as(HOST, P + "raise#PresenterCap", {presenterSessionId: id})
        sys(() => { const row = ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", PROFILE).one()
            row.set("sessionCapMaxTokens", 5000); row.update() })
        const over = as(HOST, P + "raise#PresenterCap", {presenterSessionId: id, capTokens: 9000})
        const memberRaise = as(MEMBER, P + "raise#PresenterCap", {presenterSessionId: id})
        const raised = as(HOST, P + "raise#PresenterCap", {presenterSessionId: id})
        const again = as(HOST, P + "raise#PresenterCap", {presenterSessionId: id, capTokens: 4000})
        const row = sys(() => ec.entity.find("moqui.agent.AgentPresenterSession").condition("presenterSessionId", id).one())
        sys(() => { row.set("statusId", "AgpnEnded"); row.update() })
        return {memberUpdate, badSize, updated, kept, noMax, over, memberRaise, raised, again, row}
    },
    then(r) {
        r.memberUpdate.reasonCode == "notFound"
        r.badSize.reasonCode == "badRequest"
        r.updated.size == "844x390x1"
        r.kept.errors == ""
        r.row.guestsView == "Y"
        r.row.agentMayResize == "Y"
        r.row.size == "844x390x1"
        r.noMax.reasonCode == "noMax"
        r.over.reasonCode == "badRequest"
        r.memberRaise.reasonCode == "notFound"
        r.raised.statusId == "AgpnLive"
        r.again.reasonCode == "raised"
        r.row.capTokens == 5000
        r.row.capRaised == "Y"
    }
})

feature("a director a host removed from the call no longer directs", {
    when() {
        const P = "org.moqui.agent.PresenterServices."
        const id = "PRESENTER_SPEC_5"
        make("moqui.agent.AgentPresenterSession", {presenterSessionId: id, callSessionId: callId, agentId: PROFILE,
            startedByUserId: HOST, statusId: "AgpnPaused", pauseReason: "spec", startDate: ec.user.nowTimestamp})
        as(HOST, P + "grant#PresenterDirector", {presenterSessionId: id, userId: MEMBER})
        const before = as(MEMBER, P + "get#PresenterPanel", {presenterSessionId: id})
        const participant = sys(() => ec.entity.find("moqui.call.CallParticipant").condition({callSessionId: callId, userId: MEMBER}).one())
        sys(() => { participant.set("admissionStatusId", "CasRevoked"); participant.update() })
        try {
            return {before, panel: as(MEMBER, P + "get#PresenterPanel", {presenterSessionId: id}),
                request: as(MEMBER, P + "request#Presenter", {presenterSessionId: id, requestText: "one more"})}
        } finally {
            sys(() => { participant.set("admissionStatusId", "CasAdmitted"); participant.update()
                const row = ec.entity.find("moqui.agent.AgentPresenterSession").condition("presenterSessionId", id).one()
                row.set("statusId", "AgpnEnded"); row.update() })
        }
    },
    then({before, panel, request}) {
        before.errors == ""
        panel.reasonCode == "notFound"
        request.reasonCode == "notFound"
    }
})
