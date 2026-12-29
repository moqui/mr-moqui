// What is allowed to a guarded account (moqui.agent.AgentUserPolicy, AccountPolicyServices; docs/ai/Guarded-Accounts.md): who sets it;
// agents and captions around the account where they are allowed, and gone from a running call when that is turned off or when
// somebody in the call becomes a guarded account; the links that work without an account, a mail account of another server and
// calls and texts to outside numbers, each refused until it is allowed; and people: a guarded account and somebody it shares
// no chat room with do not reach each other, on other XMPP servers too. The rules with nothing allowed are in GuardedAccount.spec.js, the policy's
// reading in crates/moqui-core user/models_tests.rs, a provider that lets somebody be reached in basic-comms
// GuardedReach.spec.js, and a published calendar in mr-mantle. The media node is a row, so no audio goes anywhere.
// Run: ./moq test framework --spec GuardedPolicy
const P = "GPOLICY_SPEC_"
const [CAROL, BOB, SAM, EVE, AGENT] = ["CAROL", "BOB", "SAM", "EVE", "AGENT"].map(name => P + name)
const USERS = [CAROL, BOB, SAM, EVE, AGENT]
const GROUP = P + "GROUP"
const CHAT_GROUP = P + "CHAT"
const NODE = "gpolicy-spec-node"
const POLICY = "moqui.agent.AgentUserPolicy"
const CHAT = "org.moqui.chat.ChatServices."
const CALL = "org.moqui.call.CallServices."
const CAPTIONS = "org.moqui.call.CallCaptionServices."
const FILES = "org.moqui.resource.FileServices."
const MAIL = "org.moqui.mail.EmailClientServices."
const callAccess = ec.resource.script("component://framework/test/CallAccess.js")
const outside = "+15550123456"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
function answer(userId, run) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    let thrown = ""
    try {
        out = run() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
/** A service as the app's screens call it, which leave the checks to it. */
const as = (userId, name, parameters) => answer(userId, () => callAccess.invoke(name, parameters))
/** A service with authorization on, so that whom the user reaches is asked. */
const plain = (userId, name, parameters) => answer(userId, () => ec.service.sync().name(name).parameters(parameters || {}).call())
const make = (entityName, fields) => sys(() => ec.entity.makeValue(entityName).setFields(fields, true, null, null).createOrUpdate())
const rows = (entityName, fields) => sys(() => Array.from(ec.entity.find(entityName).condition(fields).list()))
const remove = (entityName, field, ids) => sys(() => ec.entity.find(entityName).condition(field, "in", ids).deleteAll())
const past = () => new Date(Date.now() - 60000)
/** userId is a guarded account from now on; meanwhile runs once it is written and before that is committed. */
const guard = (userId, meanwhile = () => {}) =>
    ec.transaction.runUseOrBegin(null, "Error guarding an account", () => {
        make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: past()})
        meanwhile()
    })
/** Another request asks who is a guarded account, as each message and call does. */
const askedElsewhere = userId =>
    parallel(
        1,
        (thread, {name, id}) =>
            Array.from(ec.service.sync().name(name).parameter("userIdList", [id]).disableAuthz().call().guardedUserIdList || [])
                .length,
        {name: CHAT + "get#GuardedUsers", id: userId}
    )[0]
/** What Carol, who looks after Sam, allows Sam. */
const allow = policy =>
    answer(CAROL, () => sys(() => call("org.moqui.agent.AccountPolicyServices.store#AccountPolicy", Object.assign({userId: SAM}, policy))))
/** Sam guarded, with nothing said about them yet. */
function startingValues() {
    remove("moqui.security.UserGroupMember", "userGroupId", [GROUP])
    remove(POLICY, "userId", USERS)
    guard(SAM)
}
const room = (userId, roomName, memberUserIdList) =>
    as(userId, CHAT + "create#Room", {roomTypeEnumId: "CrtPrivate", roomName, memberUserIdList}).chatRoomId
const around = callSessionId => ({
    agents: rows("moqui.call.CallLeg", {callSessionId, legTypeEnumId: "CltAgent", statusId: "ClsAnswered"}).length,
    captions: rows("moqui.call.CallCaptions", {callSessionId})[0]?.captionsOn,
    people: rows("moqui.call.CallLeg", {callSessionId, legTypeEnumId: "CltWeb", statusId: "ClsAnswered"}).length
})
/** A call of Carol's with userId in it, and Carol's agent and captions put into it after. */
function callWith(userId) {
    const chatRoomId = room(CAROL, "Talk", [userId])
    const member = as(CAROL, CHAT + "add#Member", {chatRoomId, userId: AGENT, roleEnumId: "agent"})
    const theCall = {callSessionId: as(CAROL, CALL + "start#Call", {chatRoomId}).callSessionId}
    const {callLegId} = as(userId, CALL + "join#Call", theCall)
    as(userId, CALL + "bind#Connection", Object.assign({callLegId}, theCall))
    const agent = as(CAROL, "org.moqui.call.CallAgentServices.join#AgentLeg", Object.assign({agentUserId: AGENT}, theCall))
    const captions = as(CAROL, CAPTIONS + "start#Captions", theCall)
    return {theCall, member, agent, captions, now: () => around(theCall.callSessionId)}
}
/** Whether a transcript starts by itself when userId binds as the host of a call in a room that keeps transcripts. */
function keptAsHost(userId, other) {
    const chatRoomId = room(userId, "Keeps transcripts", [other])
    sys(() => ec.entity.find("moqui.chat.ChatRoom").condition({chatRoomId}).updateAll({keepCallTranscript: "Y"}))
    const {callSessionId, callLegId} = as(userId, CALL + "start#Call", {chatRoomId})
    as(userId, CALL + "bind#Connection", {callSessionId, callLegId})
    const kept = rows("moqui.call.CallCaptions", {callSessionId})[0]?.transcriptOn === "Y"
    as(userId, CALL + "end#Call", {callSessionId})
    return kept
}
function clean() {
    for (const entity of ["moqui.security.UserGroupMember", "moqui.security.UserGroupPermission", "moqui.security.UserGroup"])
        remove(entity, "userGroupId", [GROUP])
    remove(POLICY, "userId", USERS)
    remove("moqui.security.UserPreference", "userId", [EVE])
    remove("moqui.xmpp.XmppRosterItem", "userId", [EVE])
    const calls = rows("moqui.call.CallSession", {startedByUserId: CAROL}).map(row => row.callSessionId)
    if (calls.length)
        sys(() => {
            ec.entity.find("moqui.call.CallSession").condition("callSessionId", "in", calls).updateAll({statusId: "CssEnded"})
            const legs = ec.entity.find("moqui.call.CallLeg").condition("callSessionId", "in", calls)
            legs.condition("statusId", "ClsAnswered").updateAll({statusId: "ClsLeft"})
        })
    remove("moqui.agent.AgentDefinition", "agentId", [AGENT])
    remove("moqui.llm.LlmFeatureBinding", "modelId", ["gpolicy-spec-stt"])
    remove("moqui.llm.LlmModel", "modelId", ["gpolicy-spec-stt"])
    remove("moqui.call.CallMediaNode", "instanceId", [NODE])
    remove("moqui.call.PhoneNumber", "routeId", USERS)
}

spec({
    setupSpec() {
        for (const userId of USERS) {
            make("moqui.security.UserAccount", {
                userId,
                username: username(userId),
                userFullName: "Policy spec " + userId.slice(P.length),
                disabled: "N"
            })
            sys(() => callAccess.grant(userId))
        }
        clean()
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Guarded policy spec"})
        make("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "GUARDED_ACCOUNT", fromDate: past()})
        make("moqui.security.UserGroup", {userGroupId: CHAT_GROUP, description: "Guarded policy spec chat"})
        sys(() =>
            ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                const its = {artifactGroupId: CHAT_GROUP}
                make("moqui.security.ArtifactGroup", Object.assign({description: "Guarded policy spec chat"}, its))
                const member = {artifactName: "org\\.moqui\\.chat\\..*", artifactTypeEnumId: "AT_SERVICE", nameIsPattern: "Y"}
                make("moqui.security.ArtifactGroupMember", Object.assign({inheritAuthz: "Y"}, member, its))
                const grant = {artifactAuthzId: CHAT_GROUP, userGroupId: CHAT_GROUP, authzTypeEnumId: "AUTHZT_ALWAYS"}
                make("moqui.security.ArtifactAuthz", Object.assign({authzActionEnumId: "AUTHZA_ALL"}, grant, its))
            })
        )
        for (const userId of USERS) make("moqui.security.UserGroupMember", {userGroupId: CHAT_GROUP, userId, fromDate: past()})
        make("moqui.agent.AgentDefinition", {agentId: AGENT, agentName: "Guarded policy agent", chatUserId: AGENT})
        sys(() => call(CALL + "register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
        // before Sam is a guarded account: Carol could not find them after
        room(CAROL, "Family", [SAM])
    },
    cleanupSpec() {
        clean()
        ec.user.internalLoginUser("john.doe")
    }
})

feature("the policy is set for a guarded account by a service that checked who may, and by nobody for themselves", {
    when() {
        startingValues()
        const name = "org.moqui.agent.AccountPolicyServices.store#AccountPolicy"
        const policy = ec.resource.script("component://framework/service/org/moqui/agent/AccountPolicy.js")
        const unchecked = answer(CAROL, () => policy.store({userId: SAM, allowLinks: true}))
        const own = answer(SAM, () => sys(() => call(name, {userId: SAM, allowLinks: true})))
        const adult = allow({userId: BOB, allowLinks: true})
        const none = rows(POLICY, {userId: SAM}).length
        const same = allow({allowOutsideSites: true, allowLinks: false})
        const first = allow({allowLinks: true})
        const second = allow({allowOutsideSites: false})
        return {unchecked, own, adult, none, same, first, second, row: rows(POLICY, {userId: SAM})[0]}
    },
    then({unchecked, own, adult, none, same, first, second, row}) {
        unchecked.errors.includes("authorization disabled")
        own.errors.includes("not yours to say")
        adult.errors.includes("not available")
        none == 0
        same.errors == ""
        same.changed == false
        first.changed == true
        second.changed == true
        row.allowLinks == "Y"
        row.allowOutsideSites == "N"
        row.allowAgentsAround == null
        row.setByUserId == CAROL
    }
})

feature("what was allowed is withdrawn when nobody looks after the account, and nothing that was off goes on", {
    when() {
        startingValues()
        const name = "org.moqui.agent.AccountPolicyServices.withdraw#Allowances"
        const policy = ec.resource.script("component://framework/service/org/moqui/agent/AccountPolicy.js")
        const none = answer(CAROL, () => sys(() => call(name, {userId: SAM})))
        allow({allowLinks: true, allowAgentsAround: true, allowOutsideSites: false, disabled: true})
        const unchecked = answer(CAROL, () => policy.withdraw({userId: SAM}))
        const withdrawn = answer(CAROL, () => sys(() => call(name, {userId: SAM})))
        return {none, unchecked, withdrawn, row: rows(POLICY, {userId: SAM})[0]}
    },
    then({none, unchecked, withdrawn, row}) {
        none.changed == false
        unchecked.errors.includes("authorization disabled") == true
        withdrawn.changed == true
        row.allowLinks + row.allowAgentsAround == "NN"
        // links to other sites were off
        row.allowOutsideSites == "N"
        row.disabled == "Y"
    }
})

feature("agents and captions are around a guarded account where that is allowed, and stop at once when it no longer is", {
    requires: ["llm"],
    when() {
        startingValues()
        remove("moqui.llm.LlmFeatureBinding", "featureId", ["transcribe"])
        make("moqui.llm.LlmModel", {modelId: "gpolicy-spec-stt", llmEndpointId: "local", providerModel: "fake:stt", tier: "fast"})
        make("moqui.llm.LlmFeatureBinding", {featureId: "transcribe", modelId: "gpolicy-spec-stt", reasoningLevel: "none"})
        return withConf("calls/captions@enabled", "true", () => {
            allow({allowAgentsAround: true})
            const sams = callWith(SAM)
            const allowed = sams.now()
            const hosts = [keptAsHost(CAROL, SAM), keptAsHost(SAM, CAROL)]
            allow({allowAgentsAround: false})
            const turnedOff = sams.now()
            // and somebody in a call becomes a guarded account
            const bobs = callWith(BOB)
            const before = bobs.now()
            let asked = null
            guard(BOB, () => (asked = askedElsewhere(BOB)))
            const became = bobs.now()
            for (const one of [sams, bobs]) as(CAROL, CALL + "end#Call", one.theCall)
            return {sams, allowed, hosts, turnedOff, before, asked, became}
        })
    },
    then({sams, allowed, hosts, turnedOff, before, asked, became}) {
        sams.member.errors == ""
        sams.agent.errors == ""
        sams.captions.errors == ""
        allowed == {agents: 1, captions: "Y", people: 2}
        // the account itself starts none
        hosts == [true, false]
        turnedOff == {agents: 0, captions: "N", people: 2}
        before == {agents: 1, captions: "Y", people: 2}
        // who asks before the change is there hears no, and the call is asked by the change
        asked == 0
        became == {agents: 0, captions: "N", people: 2}
    }
})

feature("a guarded account makes a link that works without an account only where that is allowed", {
    when() {
        startingValues()
        const chatRoomId = room(SAM, "Sam's room", [])
        const {driveId} = as(SAM, FILES + "create#Drive", {driveName: "Guarded policy spec"})
        as(SAM, FILES + "upload#Resource", {driveId, path: "", fileList: ["text"], relativePathList: ["note.txt"]})
        const share = {audienceList: [{audienceTypeEnumId: "LsaLink"}], thruDate: new Date(Date.now() + 3600000), label: "Way home"}
        const links = () => {
            const made = [
                as(SAM, CALL + "create#CallLink", {name: "Homework"}),
                as(SAM, "org.moqui.chat.ChatInviteServices.create#InviteLink", {chatRoomId}),
                as(SAM, "org.moqui.maps.LocationServices.create#Share", share),
                as(SAM, FILES + "share#Resource", {driveId, path: "note.txt", isLink: "Y"})
            ]
            if (made[2].shareId) as(SAM, "org.moqui.maps.LocationServices.stop#Share", {shareId: made[2].shareId})
            return made.map(one => one.errors)
        }
        const refused = links()
        // a share with a person is no link
        const withBob = as(SAM, FILES + "share#Resource", {driveId, path: "note.txt", sharedWithUserId: BOB}).errors
        allow({allowLinks: true})
        const allowed = links()
        allow({disabled: true})
        const disabled = links()
        return {driveId, refused, withBob, allowed, disabled}
    },
    then({refused, withBob, allowed, disabled}) {
        refused.length == 4
        refused.every(errors => errors.includes("Whoever looks after it can allow that"))
        withBob == ""
        allowed == ["", "", "", ""]
        disabled == refused
    },
    cleanup() {
        const drives = rows("moqui.resource.ResourceDrive", {driveName: "Guarded policy spec"}).map(row => row.driveId)
        for (const name of ["ResourceShare", "ResourceRecent", "ResourceDriveMember", "ResourceDrive"])
            remove("moqui.resource." + name, "driveId", drives)
    }
})

feature("a guarded account has a mail account of another server only where that is allowed", {
    when() {
        startingValues()
        const emailAddress = "sam@gpolicy.example.test"
        const server = {storeHost: "imap.example.test", smtpHost: "smtp.example.test", mailUsername: "sam", mailPassword: "spec-1"}
        const add = () =>
            as(SAM, MAIL + "create#EmailAccount", Object.assign({accountKindEnumId: "EakExternal", accountName: "Sam", emailAddress}, server))
        const refused = add()
        allow({allowOutsideMail: true})
        const made = add()
        const change = fields => as(SAM, MAIL + "update#EmailAccount", Object.assign({emailAccountId: made.emailAccountId}, fields)).errors
        allow({allowOutsideMail: false})
        return {
            refused,
            made,
            moved: change({storeHost: "imap2.example.test", mailPassword: "spec-2"}),
            renamed: change({accountName: "Sam's mail"}),
            password: change({mailPassword: "spec-3"})
        }
    },
    then({refused, made, moved, renamed, password}) {
        refused.errors.includes("Whoever looks after it can allow that")
        refused.emailAccountId == null
        made.errors == ""
        moved.includes("Whoever looks after it can allow that")
        renamed == ""
        password == ""
    }
})

feature("a guarded account calls and texts outside numbers only where that is allowed, and an emergency number always", {
    when() {
        startingValues()
        const script = name => ec.resource.script("component://framework/service/org/moqui/call/" + name + ".js")
        const place = phoneNumber => as(SAM, "org.moqui.call.VoiceServices.place#PhoneCall", {phoneNumber}).reasonCode
        const forward = userId =>
            sys(() => script("Voice").execute("forwardCheck", {phoneNumber: outside, userId, byAdmin: false})).reasonCode
        const text = userId => sys(() => script("Sms").execute("destinationRefusal", {phoneNumber: outside, userId})).reasonCode || null
        const all = () => [place(outside), forward(SAM), text(SAM)]
        const refused = all()
        const emergency = place("911")
        const others = [forward(BOB), text(BOB), text(null)]
        allow({allowOutsideCalls: true})
        return {refused, emergency, others, allowed: all()}
    },
    then({refused, emergency, others, allowed}) {
        refused == ["guardedAccount", "guardedAccount", "guardedAccount"]
        emergency == "emergencyNotReady"
        // then as anybody whom no administrator let call outside
        others == ["forwardNotAllowed", null, null]
        allowed == ["notAllowed", "forwardNotAllowed", null]
    }
})

feature("a guarded account and somebody it shares no chat room with do not reach each other", {
    when() {
        startingValues()
        const calls = ec.resource.script("component://framework/service/org/moqui/call/Calls.js")
        const others = me => USERS.filter(id => id !== me && id !== AGENT)
        const refused = me => ({
            chat: Array.from(plain(me, CHAT + "get#RefusedUsers", {userIdList: others(me)}).refusedUserIdList || []),
            call: answer(me, () => sys(() => calls.execute("refusedTargets", {userIdList: others(me)}))).refusedUserIdList
        })
        const write = (me, other) => plain(me, CHAT + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [other]}).errors
        const before = {sam: refused(SAM), eve: refused(EVE), carol: refused(CAROL)}
        const wrote = [write(SAM, EVE), write(EVE, SAM), write(SAM, CAROL), write(EVE, BOB)]
        const nobody = write(EVE, P + "NOBODY")
        USERS.forEach((userId, at) =>
            make("moqui.call.PhoneNumber", {phoneNumber: "+1555012340" + at, routeTypeEnumId: "PnrUser", routeId: userId})
        )
        const dials = me =>
            Array.from(
                as(me, "org.moqui.call.CallHandlingServices.search#Dialable", {text: "Policy spec"}).resultList || [],
                row => row.userId
            )
                .filter(id => id !== AGENT)
                .sort()
        const dialed = {sam: dials(SAM), eve: dials(EVE), carol: dials(CAROL)}
        room(CAROL, "Club", [SAM, EVE])
        return {before, wrote, nobody, dialed, together: {sam: refused(SAM), eve: refused(EVE)}}
    },
    then({before, wrote, nobody, dialed, together}) {
        before.sam == {chat: [BOB, EVE], call: [BOB, EVE]}
        before.eve == {chat: [SAM], call: [SAM]}
        before.carol == {chat: [], call: []}
        // the dialer's search finds whom one may call
        dialed == {sam: [CAROL], eve: [BOB, CAROL], carol: [BOB, EVE, SAM]}
        wrote[0].includes("not found")
        wrote[1] == nobody.replace(P + "NOBODY", SAM)
        wrote[1].includes("not found")
        wrote[2] == ""
        wrote[3] == ""
        together.sam == {chat: [BOB], call: [BOB]}
        together.eve == {chat: [], call: []}
    }
})

feature("a guarded account keeps its conversations on other XMPP servers, and none starts from either side", {
    when() {
        startingValues()
        return withConf("xmpp-server@domain", "moqui.local", () => {
            const XMPP = "org.moqui.chat.XmppServices."
            const [friend, stranger] = ["gpolicy-friend@remote.test", "gpolicy-stranger@remote.test"]
            const from = (jid, fields) =>
                sys(() =>
                    call(
                        XMPP + "receive#RemoteStanza",
                        Object.assign({domain: "remote.test", from: jid, to: username(EVE) + "@moqui.local", username: username(EVE)}, fields)
                    )
                ).outcome
            const message = (jid, id) => from(jid, {stanza: "message", type: "chat", id, body: "hello " + id})
            const ask = jid => from(jid, {stanza: "presence", type: "subscribe"})
            const start = remoteJid =>
                sys(() => call(XMPP + "ensure#RemoteRoom", {userId: EVE, localJid: username(EVE) + "@moqui.local", remoteJid})).chatRoomId
            make("moqui.security.UserPreference", {userId: EVE, preferenceKey: "CHAT_XMPP_REMOTE", preferenceValue: "anyone"})
            const before = [message(friend, "m1"), ask(friend)]
            const openRoom = room(EVE, "Open to others", [])
            sys(() => ec.entity.find("moqui.chat.ChatRoom").condition({chatRoomId: openRoom}).updateAll({federationEnabled: "Y"}))
            // a contact by store#RosterItem, which an app sends before it asks; by the subscription; by an invitation into a room
            const adds = jid => [
                as(EVE, XMPP + "store#RosterItem", {jid, name: "Pal"}).reasonCode || null,
                as(EVE, XMPP + "note#RosterSubscription", {jid, type: "subscribe"}).reasonCode || null,
                as(EVE, XMPP + "invite#RemoteMember", {chatRoomId: openRoom, remoteJid: jid}).reasonCode || null
            ]
            const added = adds(friend)
            guard(EVE)
            const contacts = [adds(friend), adds(stranger)]
            const strangers = [message(stranger, "m2"), ask(stranger)]
            const friends = [message(friend, "m3"), ask(friend)]
            const started = answer(EVE, () => ({chatRoomId: start(stranger)}))
            return {before, added, contacts, strangers, friends, started}
        })
    },
    then({before, added, contacts, strangers, friends, started}) {
        before == ["accepted", "route"]
        added == [null, null, null]
        // those it has stay its contacts, and no other becomes one
        contacts == [added, ["notAllowed", "notAllowed", "notAllowed"]]
        strangers == ["refused", "refused"]
        friends[0] == "accepted"
        started.errors != ""
        started.chatRoomId == null
    }
})
