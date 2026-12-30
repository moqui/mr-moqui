// Voice agents in calls (org.moqui.call.CallAgentServices and Calls.js; docs/interfaces/Call-Agent.md): an agent member
// of a room is asked to join its calls only through a service of calls/agent@services (the moqui.call.agentService
// preference alone is anyone's to set), join#AgentLeg refuses a user who is not an agent of the room and repeats an
// agent already in, and an agent leg does not keep a call open. No speech worker runs: the media node's part is not
// tested here.
// Run: ./moq test framework --spec CallAgent
const A = "CALL_AGENT_SPEC_A"
const B = "CALL_AGENT_SPEC_B"
const AGENT = "CALL_AGENT_SPEC_AGENT"
const NODE = "call-agent-spec-node"
const JOIN = "org.moqui.call.CallAgentServices.join#AgentLeg"
const LEG = "moqui.call.CallLeg"
const callAccess = ec.resource.script("component://framework/test/CallAccess.js")

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function as(userId, name, parameters) {
    ec.user.internalLoginUser(userId.toLowerCase().replace(/_/g, "."))
    let out = {}
    let thrown = ""
    try {
        // The agent joins after commit under the authority of the caller's Comms screen.
        if (name === "start#Call") out = callAccess.invoke("org.moqui.call.CallServices.start#Call", parameters)
        else out = sys(() => ec.service.sync().name(name.includes(".") ? name : "org.moqui.call.CallServices." + name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
function makeUser(userId) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() > 0) return
        const account = ec.entity.makeValue("moqui.security.UserAccount")
        const username = userId.toLowerCase().replace(/_/g, ".")
        account.setFields({userId, username, userFullName: "Call agent " + userId.slice(-1), disabled: "N"}, true, null, null)
        account.create()
    })
}
// the agent service runs on another thread once the call's start commits (registerOnCommit)
function waitFor(test, millis) {
    const until = Date.now() + millis
    while (!test() && Date.now() < until) sleep(20)
    return test()
}
const agentLegs = id => sys(() => Array.from(ec.entity.find(LEG).condition({callSessionId: id, legTypeEnumId: "CltAgent"}).list()))
const takesCalls = (room) => (as(A, "org.moqui.chat.ChatServices.get#Room", {chatRoomId: room}).memberList || [])
    .find(m => m.userId === AGENT)?.takesCalls
function endAll() {
    sys(() => {
        for (const s of ec.entity.find("moqui.call.CallSession").condition("startedByUserId", "in", [A, B]).condition("statusId", "!=", "CssEnded").list()) {
            s.set("statusId", "CssEnded")
            s.update()
        }
    })
}

spec({
    stepwise: true,
    setupSpec() {
        for (const id of [A, B, AGENT]) makeUser(id)
        // of the organization: an account in no group is one from outside, which keeps no notes to have a board in
        sys(() => { callAccess.grant(A); callAccess.grant(B) })
        endAll()
        sys(() => {
            ec.entity.find("moqui.security.UserPreference").condition({userId: AGENT, preferenceKey: "moqui.call.agentService"}).deleteAll()
            // the agent names a service, as its user could: join#AgentLeg itself, which takes callSessionId and agentUserId
            ec.entity.makeValue("moqui.security.UserPreference").setAll({userId: AGENT, preferenceKey: "moqui.call.agentService",
                preferenceValue: JOIN}).create()
        })
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
    },
    cleanupSpec() {
        endAll()
        sys(() => {
            ec.entity.find("moqui.security.UserPreference").condition({userId: AGENT, preferenceKey: "moqui.call.agentService"}).deleteAll()
            ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll()
        })
    }
})

let room = null
let callId = null

feature("an agent's preference counts only for a service of calls/agent@services", {
    when() {
        ec.user.internalLoginUser("call.agent.spec.a")
        const makeRoom = roomName => sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName, memberUserIdList: [B, AGENT]}).call()).chatRoomId
        room = makeRoom("Call agent spec")
        const quietRoom = makeRoom("Call agent spec quiet")
        ec.message.clearErrors()
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition("chatRoomId", "in", [room, quietRoom]).condition("userId", AGENT)
            .updateAll({roleEnumId: "CmrAgent"}))
        const notListed = takesCalls(room)
        const first = as(A, "start#Call", {chatRoomId: room})
        // the listed case below waits for its join; one asked here would have joined by then too
        const firstId = first.callSessionId
        as(A, "end#Call", {callSessionId: first.callSessionId})
        const listed = withConf("calls/agent@services", "some.Other.service#Name, " + JOIN, () => {
            // a meeting that starts quietly, in a room of its own, asks no agent: one asked would have joined by the wait's end
            const quietId = as(A, "start#Call", {chatRoomId: quietRoom, quiet: true}).callSessionId
            const started = as(A, "start#Call", {chatRoomId: room})
            return {quietId, started, takes: takesCalls(room)}
        })
        callId = listed.started.callSessionId
        waitFor(() => agentLegs(callId).length > 0, 5000)
        const quietly = {call: listed.quietId, agents: agentLegs(listed.quietId).length}
        as(A, "end#Call", {callSessionId: listed.quietId})
        return {notListed, first, notAsked: agentLegs(firstId).length, quietly, listed, legs: agentLegs(callId), view: as(A, "get#Call", {callSessionId: callId})}
    },
    then({notListed, first, notAsked, quietly, listed, legs, view}) {
        notListed == false
        first.errors == ""
        notAsked == 0
        quietly.call != null && quietly.agents == 0
        listed.started.errors == ""
        listed.takes == true
        legs.length == 1
        legs[0].statusId == "ClsAnswered"
        view.call.participants.find(p => p.userId === AGENT).agent == true
    }
})

feature("join#AgentLeg repeats an agent already in and refuses a user who is not an agent of the room", {
    when() {
        const again = as(A, JOIN, {callSessionId: callId, agentUserId: AGENT})
        const notAgent = as(A, JOIN, {callSessionId: callId, agentUserId: B})
        const sent = as(A, "org.moqui.call.CallAgentServices.send#AgentLeg", {callLegId: agentLegs(callId)[0].callLegId, message: {type: "clear"}})
        const notAgentLeg = as(A, "org.moqui.call.CallAgentServices.send#AgentLeg", {callLegId: "no-such-leg", message: {type: "clear"}})
        return {again, notAgent, sent, notAgentLeg, legs: agentLegs(callId)}
    },
    then({again, notAgent, sent, notAgentLeg, legs}) {
        again.repeated == true
        again.callLegId == legs[0].callLegId
        legs.length == 1
        notAgent.reasonCode == "notAllowed"
        sent.errors == ""
        sent.reasonCode == null
        notAgentLeg.reasonCode == "notFound"
    }
})

feature("an agent leg does not keep a call open: the last person's leaving ends it", {
    when() {
        const b = as(B, "join#Call", {callSessionId: callId})
        const aLeft = as(A, "leave#Call", {callSessionId: callId})
        const bLeft = as(B, "leave#Call", {callSessionId: callId})
        const afterEnd = as(A, "org.moqui.call.CallAgentServices.leave#AgentLeg", {callLegId: agentLegs(callId)[0].callLegId})
        return {b, aLeft, bLeft, afterEnd}
    },
    then({b, aLeft, bLeft, afterEnd}) {
        b.call.myLegStatus == "answered"
        aLeft.call.status == "active"
        bLeft.call.status == "ended"
        afterEnd.repeated == true
    }
})

feature("a call link's meeting is its room's while the link's owner is in the room; it goes on without the room, its agent and its posts after they left", {
    when() {
        const chat = "org.moqui.chat.ChatServices."
        const link = as(B, "create#CallLink", {name: "Room meeting", policy: "link", chatRoomId: room})
        const opened = as(B, "open#CallLink", {callLinkId: link.callLinkId})
        const id = opened.callSessionId
        const joined = as(A, "join#Call", {callSessionId: id})
        const agent = as(A, JOIN, {callSessionId: id, agentUserId: AGENT})
        // a board of the room is on the stage, and one of the owner's own notes is open too
        const ownNotes = as(B, "org.moqui.resource.WikiServices.ensure#UserNotesSpace", {userId: B}).wikiSpaceId
        const ownBoard = as(B, "org.moqui.resource.WikiServices.create#WikiBoard", {wikiSpaceId: ownNotes, pageName: "Own board"}).wikiPageId
        const board = as(A, "create#MeetingBoard", {callSessionId: id, pageName: "Room board"}).wikiPageId
        const {generation} = as(A, "bind#Connection", {callSessionId: id, callLegId: joined.callLegId})
        const staged = as(A, "org.moqui.call.StageServices.change#CallStage", {callSessionId: id, callLegId: joined.callLegId, generation,
            action: "ask", kind: "board", wikiPageId: board})
        sys(() => ec.entity.makeValue("moqui.call.CallBoard").setAll({callSessionId: id, wikiPageId: ownBoard, openedByUserId: B,
            openedDate: ec.user.nowTimestamp, memberCanEdit: "Y", guestCanEdit: "Y"}).create())
        const boardsOf = () => {
            const grant = wikiPageId => !!as(B, "org.moqui.call.MeetingBoardServices.get#MeetingBoardGrant",
                {wikiPageId, callSessionId: id, callLegId: opened.callLegId, userId: B}).canView
            const session = sys(() => ec.entity.find("moqui.call.CallSession").condition("callSessionId", id).one())
            return {room: grant(board), own: grant(ownBoard), stage: JSON.parse(session.stageStateJson || "{}").wikiPageId || null}
        }
        const boardsBefore = boardsOf()
        const roomOf = callSessionId => sys(() => ec.entity.find("moqui.call.CallSession").condition("callSessionId", callSessionId).one()).chatRoomId
        const before = roomOf(id)
        const events = () => sys(() => ec.entity.find("moqui.chat.ChatEvent").condition({chatRoomId: room, eventTypeEnumId: "CetCall"}).count())
        const removed = as(A, chat + "remove#Member", {chatRoomId: room, userId: B})
        // after the removal's commit, on a service worker
        waitFor(() => !roomOf(id), 5000)
        const after = {room: roomOf(id), legs: agentLegs(id).filter(leg => leg.statusId == "ClsAnswered").length,
            boards: boardsOf(), b: as(B, "get#Call", {callSessionId: id}).call, a: as(A, "get#Call", {callSessionId: id}).call}
        ec.user.logoutUser()
        const guest = sys(() => call("org.moqui.call.CallServices.join#AsGuest", {token: link.token, displayName: "Visitor"}))
        const eventsBefore = events()
        as(B, "end#Call", {callSessionId: id})
        const posted = events() - eventsBefore
        const alone = as(B, "open#CallLink", {callLinkId: link.callLinkId})
        const aloneRoom = roomOf(alone.callSessionId)
        as(B, "end#Call", {callSessionId: alone.callSessionId})
        as(A, chat + "add#Member", {chatRoomId: room, userId: B})
        const back = as(B, "open#CallLink", {callLinkId: link.callLinkId})
        const backRoom = roomOf(back.callSessionId)
        as(B, "end#Call", {callSessionId: back.callSessionId})
        // a guest starts the next one, its owner in the room and not in the call
        ec.user.logoutUser()
        const starter = sys(() => call("org.moqui.call.CallServices.join#AsGuest", {token: link.token, displayName: "Visitor"}))
        const guestRoom = roomOf(starter.callSessionId)
        as(B, "end#Call", {callSessionId: starter.callSessionId})
        return {board, staged, boardsBefore, starter, guestRoom, opened, joined, agent, before, removed, after, guest, posted, alone, aloneRoom, back, backRoom}
    },
    then({board, staged, boardsBefore, starter, guestRoom, opened, joined, agent, before, removed, after, guest, posted, alone, aloneRoom, back, backRoom}) {
        opened.errors == "" && joined.errors == "" && agent.errors == ""
        before == room
        staged.errors == "" && staged.reasonCode == null
        boardsBefore.room == true && boardsBefore.own == true && boardsBefore.stage == board
        removed.errors == ""
        after.boards.room == false && after.boards.own == true && after.boards.stage == null
        after.room == null
        after.legs == 0
        after.b.status == "active" && after.b.myLegStatus == "answered"
        after.a.myLegStatus == "answered"
        guest.admission == "admitted"
        posted == 0
        alone.errors == "" && alone.call.myLegStatus == "answered"
        aloneRoom == null
        back.errors == ""
        backRoom == room
        starter.admission == "admitted"
        guestRoom == room
    }
})
