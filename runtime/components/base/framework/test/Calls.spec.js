// Calls (org.moqui.call.CallServices and Calls.js; framework/entity/CallEntities.xml; plans/archive/Comms-Framework.md §5.4,
// §6.3, W1): starting, ringing, the first answer winning, repeated requests, binding a socket with a fenced generation,
// presence across two calls, leaving and ending, declining, ringing out, a lost connection and a lost media node, and a
// room's group call. With cascading media nodes (W7, media-server@cascade-enabled) a leg's media goes to its signaling node, an
// leg node, unless that is no live media node or its relay was refused; losing the leg node ends only its legs. Every refusal has
// its negative user with the same parameters as the positive one.
// Run: ./moq test framework --spec Calls
const A = "CALLS_SPEC_A"
const B = "CALLS_SPEC_B"
const C = "CALLS_SPEC_C"
const D = "CALLS_SPEC_D"
const NODE = "calls-spec-node"
const EDGE_NODE = "calls-spec-edge-node"
const SESSION = "moqui.call.CallSession"
const LEG = "moqui.call.CallLeg"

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
        // as the Calls screens' transitions call them: the services check the signed-in user's part in each call
        out = sys(() => ec.service.sync().name(name.includes(".") ? name : "org.moqui.call.CallServices." + name).parameters(parameters || {}).call()) || {}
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
        account.setFields({userId, username, userFullName: "Calls " + userId.slice(-1), disabled: "N"}, true, null, null)
        account.create()
    })
}
const nodeUp = () => sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
const session = id => sys(() => ec.entity.find(SESSION).condition("callSessionId", id).one())
const legs = id => sys(() => Array.from(ec.entity.find(LEG).condition("callSessionId", id).orderBy("offeredDate").list()))
const log = (id, userId) => sys(() => ec.entity.find("moqui.call.CallUserLog").condition({callSessionId: id, userId}).one())
const inCall = userId => sys(() => ec.entity.find("moqui.security.UserStatus").condition("userId", userId).one()?.inCall || "N")
const expire = () => sys(() => call("org.moqui.call.CallServices.expire#Calls", {}))
function age(entity, fields, field, millis) {
    sys(() => {
        for (const row of ec.entity.find(entity).condition(fields).list()) {
            row.set(field, new Date(Date.now() - millis))
            row.update()
        }
    })
}
function endAll() {
    sys(() => {
        for (const s of ec.entity.find(SESSION).condition("startedByUserId", "in", [A, B, C, D]).condition("statusId", "!=", "CssEnded").list()) {
            s.set("statusId", "CssEnded")
            s.update()
        }
        for (const l of ec.entity.find(LEG).condition("statusId", "in", ["ClsOffered", "ClsAnswered"]).list()) {
            const p = ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", l.callParticipantId).one()
            if ([A, B, C, D].includes(p?.userId)) {
                l.set("statusId", "ClsLeft")
                l.update()
            }
        }
    })
}

spec({
    stepwise: true,
    setupSpec() {
        for (const id of [A, B, C, D]) makeUser(id)
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll())
        endAll()
    },
    cleanupSpec() {
        endAll()
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", "in", [NODE, EDGE_NODE]).deleteAll())
    }
})

let direct = null
let room = null

feature("with no media server a call is refused, and the capabilities say why", {
    when() {
        const live = sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("heartbeatDate", ">=", new Date(Date.now() - 60000)).count())
        return {live, caps: as(A, "get#Capabilities"), started: as(A, "start#Call", {calleeUserIdList: [B]})}
    },
    then({live, caps, started}) {
        live > 0 || caps.active == false
        live > 0 || started.reasonCode == "mediaUnavailable"
        live > 0 || started.errors.includes("no media server")
    }
})

feature("a direct call rings its callee, through their direct room", {
    when() {
        nodeUp()
        const started = as(A, "start#Call", {calleeUserIdList: [B], idempotencyKey: "spec-direct-1"})
        direct = started.callSessionId
        const again = as(A, "start#Call", {calleeUserIdList: [B], idempotencyKey: "spec-direct-1"})
        const seenByB = as(B, "get#Call", {callSessionId: direct})
        const seenByC = as(C, "get#Call", {callSessionId: direct})
        const ringing = as(B, "find#ActiveCalls")
        const events = sys(() => ec.entity.find("moqui.chat.ChatEvent").condition("chatRoomId", started.call.chatRoomId)
            .condition("eventTypeEnumId", "CetCall").count())
        return {started, again, seenByB, seenByC, ringing, events, row: session(direct), legs: legs(direct)}
    },
    then({started, again, seenByB, seenByC, ringing, events, row, legs}) {
        started.errors == ""
        started.call.status == "ringing"
        started.call.kind == "direct"
        started.call.myLegStatus == "answered"
        started.callLegId == started.call.myLegId
        row.mediaNodeId != null
        again.repeated == true
        again.callSessionId == direct
        legs.length == 2
        seenByB.call.myLegStatus == "offered"
        seenByC.reasonCode == "notFound"
        ringing.callList.some(c => c.callSessionId == direct)
        events == 1
        inCall(A) == "Y"
    }
})

feature("the first answer wins and a second is the same answer; someone else cannot answer", {
    when() {
        const other = as(C, "answer#Call", {callSessionId: direct})
        const first = as(B, "answer#Call", {callSessionId: direct})
        const second = as(B, "answer#Call", {callSessionId: direct})
        return {other, first, second, row: session(direct)}
    },
    then({other, first, second, row}) {
        other.reasonCode == "notFound"
        first.errors == ""
        first.call.status == "active"
        second.repeated == true
        second.callLegId == first.callLegId
        row.statusId == "CssActive"
        Number(row.revision) == 2
        inCall(B) == "Y"
    }
})

feature("binding a socket claims the next generation and fences the older one", {
    when() {
        const myLeg = as(A, "get#Call", {callSessionId: direct}).call.myLegId
        const first = as(A, "bind#Connection", {callSessionId: direct, callLegId: myLeg})
        const second = as(A, "bind#Connection", {callSessionId: direct, callLegId: myLeg})
        const stranger = as(C, "bind#Connection", {callSessionId: direct, callLegId: myLeg})
        const otherSide = as(B, "bind#Connection", {callSessionId: direct, callLegId: myLeg})
        const stale = sys(() => call("org.moqui.call.CallServices.release#Connection", {callLegId: myLeg, generation: first.generation}))
        const conns = sys(() => Array.from(ec.entity.find("moqui.call.CallConnection").condition("callLegId", myLeg).orderBy("generation").list()))
        return {first, second, stranger, otherSide, stale, conns}
    },
    then({first, second, stranger, otherSide, stale, conns}) {
        first.generation == 1
        second.generation == 2
        first.mediaNodeId != null
        stranger.reasonCode == "notFound"
        otherSide.reasonCode == "notFound"
        stale.released == false
        conns[0].statusId == "CcsReplaced"
        conns[1].statusId == "CcsActive"
    }
})

feature("the session arbitrates presentation grants, takeover, host stop and approval", {
    when() {
        const binding = user => {
            const callLegId = as(user, "get#Call", {callSessionId:direct}).call.myLegId
            return {callLegId, generation:as(user, "bind#Connection", {callSessionId:direct, callLegId}).generation}
        }
        const host = binding(A), member = binding(B)
        const act = (who, leg, action, extra = {}) => as(who, "org.moqui.call.StageServices.change#CallStage",
                {callSessionId:direct, ...leg, action, ...extra})
        const setMode = shareModeEnumId => as(A, "set#CallShareMode", {callSessionId:direct, shareModeEnumId})
        const first = act(A, host, "ask")
        const untrustedInk = act(B, member, "inkMode", {mode:"everyone"})
        const inkMode = act(A, host, "inkMode", {mode:"hosts"})
        const embedded = act(A, host, "inkSurface", {embedded:true})
        const confirm = act(B, member, "ask")
        const fromHost = act(B, member, "take", {previousLegId:host.callLegId})
        const impostor = act(A, member, "stop")
        const stop = act(A, host, "stop")
        // a host takes over from a member, and the member's share annotation goes with their share
        act(B, member, "ask")
        act(B, member, "inkMode", {mode:"everyone"})
        act(B, member, "inkSurface", {embedded:true})
        const takeover = act(A, host, "take")
        act(A, host, "stop")
        const hosts = setMode("CsmHosts")
        const barred = act(B, member, "ask")
        setMode("CsmAsk")
        const queued = act(B, member, "ask")
        const approved = act(A, host, "approve", {targetLegId:member.callLegId})
        const view = as(A, "get#Call", {callSessionId:direct}).call
        const follow = act(A, host, "take", {kind:"follow"})
        act(A, host, "stop")
        setMode("CsmAnyone")
        return {first, untrustedInk, inkMode, embedded, confirm, fromHost, takeover, impostor, stop, hosts, barred, queued, approved, view, follow, host, member}
    },
    then(r) {
        r.first.stage.callLegId === r.host.callLegId
        r.confirm.reasonCode === "notAllowed" && r.fromHost.reasonCode === "notAllowed"
        r.follow.stage.kind === "follow" && r.follow.stage.followEpoch > 0
        r.untrustedInk.reasonCode === "notAllowed" && r.inkMode.stage.inkMode === "hosts" && r.embedded.stage.inkEmbedded === true
        !r.takeover.stage.inkEmbedded && !r.takeover.stage.inkMode
        r.takeover.stage.callLegId === r.host.callLegId && r.impostor.reasonCode === "notAllowed"
        r.stop.stage.kind == null && r.hosts.call.shareModeEnumId === "CsmHosts" && r.barred.reasonCode === "notAllowed"
        r.queued.stage.kind == null && r.queued.stage.requests.includes(r.member.callLegId)
        r.approved.stage.callLegId === r.member.callLegId && r.view.stage.callLegId === r.member.callLegId
    }
})

feature("presence stays in a call while one of two calls ends", {
    when() {
        const second = as(A, "start#Call", {calleeUserIdList: [C]})
        const endSecond = as(A, "leave#Call", {callSessionId: second.callSessionId})
        return {second, endSecond, a: inCall(A), c: log(second.callSessionId, C)}
    },
    then({second, endSecond, a, c}) {
        second.errors == ""
        endSecond.call.status == "ended"
        endSecond.call.endReason == "canceled"
        a == "Y"
        c.outcomeEnumId == "CuoMissed"
    }
})

// The phone app leaves for a page it lost (its renderer gone), and the person is back in the call before that leave comes
feature("a leave for a lost page's connection does not end a call its person came back to", {
    when() {
        const callLegId = as(B, "get#Call", {callSessionId: direct}).call.myLegId
        const lost = as(B, "bind#Connection", {callSessionId: direct, callLegId}).generation
        const back = as(B, "bind#Connection", {callSessionId: direct, callLegId}).generation
        const late = as(B, "leave#Call", {callSessionId: direct, callLegId, generation: lost})
        return {lost, back, late, row: session(direct), leg: legs(direct).find(l => l.callLegId == callLegId)}
    },
    then({lost, back, late, row, leg}) {
        back == lost + 1
        late.errors == ""
        late.reasonCode == "cameBack"
        late.call.status == "active"
        row.statusId == "CssActive"
        leg.statusId == "ClsAnswered"
    }
})

feature("leaving a direct call ends it, and each side has its history", {
    when() {
        // as the phone app leaves for a lost page: by its connection, here the last one
        const callLegId = as(B, "get#Call", {callSessionId: direct}).call.myLegId
        const {generation} = as(B, "bind#Connection", {callSessionId: direct, callLegId})
        const left = as(B, "leave#Call", {callSessionId: direct, callLegId, generation})
        const again = as(B, "leave#Call", {callSessionId: direct})
        const join = as(A, "join#Call", {callSessionId: direct})
        return {left, again, join, row: session(direct), legs: legs(direct), a: log(direct, A), b: log(direct, B)}
    },
    then({left, again, join, row, legs, a, b}) {
        left.call.status == "ended"
        again.repeated == true
        join.reasonCode == "callEnded"
        row.endReasonEnumId == "CerHangup"
        legs.every(l => l.statusId == "ClsLeft")
        a.outcomeEnumId == "CuoPlaced"
        b.outcomeEnumId == "CuoAnswered"
        inCall(A) == "N"
        inCall(B) == "N"
    }
})

feature("a declined direct call ends; only its callee may decline it", {
    when() {
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const stranger = as(C, "decline#Call", {callSessionId: started.callSessionId})
        const declined = as(B, "decline#Call", {callSessionId: started.callSessionId})
        return {stranger, declined, row: session(started.callSessionId), b: log(started.callSessionId, B)}
    },
    then({stranger, declined, row, b}) {
        stranger.reasonCode == "notFound"
        declined.call.status == "ended"
        row.endReasonEnumId == "CerDeclined"
        b.outcomeEnumId == "CuoDeclined"
    }
})

feature("a call that rings out is missed", {
    when() {
        const started = as(A, "start#Call", {calleeUserIdList: [C]})
        age(SESSION, {callSessionId: started.callSessionId}, "ringExpireDate", 1000)
        const expired = expire()
        return {expired, row: session(started.callSessionId), c: log(started.callSessionId, C), legs: legs(started.callSessionId)}
    },
    then({expired, row, c, legs}) {
        expired.endedCount >= 1
        row.endReasonEnumId == "CerNoAnswer"
        c.outcomeEnumId == "CuoMissed"
        legs.some(l => l.statusId == "ClsTimedOut")
    }
})

// The direct path (plans/archive/Comms-Messaging.md §8.3 item 15): a one-to-one call of two users goes peer to peer; either
// one's Always relay my calls, or a third person rung in, keeps it on the media server, and a socket that asks for the
// direct path then is refused.
feature("a one-to-one call goes direct unless either person always relays or a third person is rung, and a media-server join moves it for good", {
    when() {
        endAll()
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const id = started.callSessionId
        const answered = as(B, "answer#Call", {callSessionId: id})
        const before = as(A, "get#Call", {callSessionId: id}).call.direct
        const bound = as(B, "bind#Connection", {callSessionId: id, callLegId: answered.callLegId, direct: true})
        const relay = as(B, "set#CallPreferences", {alwaysRelay: true})
        const relayed = as(A, "get#Call", {callSessionId: id}).call.direct
        const refused = as(B, "bind#Connection", {callSessionId: id, callLegId: answered.callLegId, direct: true})
        const plain = as(B, "bind#Connection", {callSessionId: id, callLegId: answered.callLegId})
        const back = as(B, "set#CallPreferences", {alwaysRelay: false})
        const prefs = as(A, "get#CallPreferences", {})
        const again = as(A, "get#Call", {callSessionId: id}).call.direct
        sys(() => call("org.moqui.call.CallTransferServices.add#CallParticipant", {callSessionId: id, userId: C}))
        ec.user.internalLoginUser(A.toLowerCase().replace(/_/g, "."))
        const third = sys(() => call("org.moqui.call.CallServices.get#Call", {callSessionId: id})).call
        endAll()
        // a page that joins a direct call through the media server moves it there for good, for both pages
        const next = as(A, "start#Call", {calleeUserIdList: [B]})
        const nextAnswer = as(B, "answer#Call", {callSessionId: next.callSessionId})
        as(B, "bind#Connection", {callSessionId: next.callSessionId, callLegId: nextAnswer.callLegId, direct: true})
        const moved = as(A, "bind#Connection", {callSessionId: next.callSessionId, callLegId: next.callLegId})
        const movedView = as(B, "get#Call", {callSessionId: next.callSessionId}).call
        const backDirect = as(B, "bind#Connection", {callSessionId: next.callSessionId, callLegId: nextAnswer.callLegId, direct: true})
        const relayedDate = session(next.callSessionId).relayedDate
        endAll()
        return {before, bound, relay, relayed, refused, plain, back, prefs, again, third, moved, movedView, backDirect, relayedDate}
    },
    then({before, bound, relay, relayed, refused, plain, back, prefs, again, third, moved, movedView, backDirect, relayedDate}) {
        moved.generation == 1 && moved.call.direct == false
        movedView.direct == false
        backDirect.reasonCode == "notDirect"
        relayedDate != null
        before == true
        bound.direct == true && bound.generation == 1
        relay.alwaysRelay == true
        relayed == false
        refused.reasonCode == "notDirect"
        plain.generation == 2 && !plain.direct
        back.alwaysRelay == false && prefs.alwaysRelay == false && prefs.directPathEnabled == true
        again == true
        third.direct == false
    }
})

// A move on the direct path (plans/archive/Comms-Messaging2.md §1): the new leg binds direct beside the one it moves from, the
// call stays direct, and once its media connects the old leg leaves and the call is still direct; a second page of the same
// person that is no move keeps the call off the direct path.
feature("a move to another device stays on the direct path; a second page of one person that is no move does not", {
    when() {
        endAll()
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const id = started.callSessionId
        const answered = as(B, "answer#Call", {callSessionId: id})
        as(A, "bind#Connection", {callSessionId: id, callLegId: started.callLegId, direct: true})
        as(B, "bind#Connection", {callSessionId: id, callLegId: answered.callLegId, direct: true})
        const moving = as(B, "move#Call", {callSessionId: id})
        const during = as(A, "get#Call", {callSessionId: id}).call.direct
        const bound = as(B, "bind#Connection", {callSessionId: id, callLegId: moving.callLegId, direct: true})
        // the new leg's connected peer frame, as the media node notes it
        sys(() => call("org.moqui.call.CallServices.note#MediaEvent", {callLegId: moving.callLegId, generation: bound.generation, event: "connected"}))
        const after = as(A, "get#Call", {callSessionId: id}).call
        const old = legs(id).find(l => l.callLegId == answered.callLegId)
        // a second page of A's that is no move (a leg row as a stale page would leave it): not direct
        const own = legs(id).find(l => l.callLegId == started.callLegId)
        sys(() => {
            const extra = ec.entity.makeValue(LEG)
            extra.setFields({callLegId: "CALLS_SPEC_EXTRA_LEG", callSessionId: id, callParticipantId: own.callParticipantId, legTypeEnumId: own.legTypeEnumId,
                statusId: "ClsAnswered", offeredDate: new Date(), answeredDate: new Date()}, true, null, null)
            extra.create()
        })
        const twoPages = as(A, "get#Call", {callSessionId: id}).call.direct
        const relayedDate = session(id).relayedDate
        sys(() => ec.entity.find(LEG).condition("callLegId", "CALLS_SPEC_EXTRA_LEG").deleteAll())
        endAll()
        return {moving, during, bound, after, old, twoPages, relayedDate}
    },
    then({moving, during, bound, after, old, twoPages, relayedDate}) {
        moving.callLegId != null && during == true
        bound.direct == true && bound.generation == 1
        old.statusId == "ClsLeft" && old.endReasonEnumId == "CerMoved"
        after.direct == true && after.status == "active"
        relayedDate == null
        twoPages == false
    }
})

feature("a leg whose socket did not come back in a minute leaves, and the call ends", {
    when() {
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const answered = as(B, "answer#Call", {callSessionId: started.callSessionId})
        const bound = as(B, "bind#Connection", {callSessionId: started.callSessionId, callLegId: answered.callLegId})
        sys(() => call("org.moqui.call.CallServices.release#Connection", {callLegId: answered.callLegId, generation: bound.generation}))
        // gone 40 s (a phone's network back within the minute, Comms-Messaging §8.3 item 11): still in the call
        age("moqui.call.CallConnection", {callLegId: answered.callLegId}, "closedDate", 40000)
        expire()
        const kept = session(started.callSessionId).statusId
        age("moqui.call.CallConnection", {callLegId: answered.callLegId}, "closedDate", 61000)
        const expired = expire()
        return {kept, expired, row: session(started.callSessionId)}
    },
    then({kept, expired, row}) {
        kept != "CssEnded"
        expired.legCount >= 1
        row.statusId == "CssEnded"
        row.endReasonEnumId == "CerConnectionLost"
    }
})

// Move to this device (plans/archive/Comms-Messaging.md §8.3 item 6): a second leg of the same person, the first leaving only once
// the second's media connected; a move that never connects is left and the call goes on. Call waiting (item 7): a user's
// own leg on hold, and back when it binds again.
let movedCall = null
feature("moving a call to another device adds a leg, and the first leaves once it connects; a move left before it connects keeps the call", {
    when() {
        endAll()
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const id = (movedCall = started.callSessionId)
        const answered = as(B, "answer#Call", {callSessionId: id})
        as(B, "bind#Connection", {callSessionId: id, callLegId: answered.callLegId})
        const live = as(A, "get#Call", {callSessionId: id}).call
        const stranger = as(C, "move#Call", {callSessionId: id})
        const first = as(B, "move#Call", {callSessionId: id})
        // one move at a time: a new one replaces a move that has not connected
        const replaced = as(B, "move#Call", {callSessionId: id})
        const firstAfter = legs(id).find(l => l.callLegId == first.callLegId)
        const left = as(B, "leave#Call", {callSessionId: id, callLegId: replaced.callLegId})
        const afterLeft = session(id).statusId
        const second = as(B, "move#Call", {callSessionId: id})
        const bound = as(B, "bind#Connection", {callSessionId: id, callLegId: second.callLegId})
        const before = legs(id).find(l => l.callLegId == answered.callLegId).statusId
        sys(() => call("org.moqui.call.CallServices.note#MediaEvent", {callLegId: second.callLegId, generation: bound.generation, event: "connected"}))
        return {answered, live, stranger, first, replaced, firstAfter, left, afterLeft, second, before, legs: legs(id), view: as(B, "get#Call", {callSessionId: id}).call, row: session(id)}
    },
    then({answered, live, stranger, first, replaced, firstAfter, left, afterLeft, second, before, legs, view, row}) {
        replaced.movedFromLegId == answered.callLegId
        firstAfter.statusId == "ClsLeft" && firstAfter.endReasonEnumId == "CerCanceled"
        live.participants.find(p => p.userId == B).legs.find(l => l.callLegId == answered.callLegId).live == true
        stranger.reasonCode == "notFound"
        first.movedFromLegId == answered.callLegId && first.callLegId != answered.callLegId
        left.call.status == "active" && afterLeft == "CssActive"
        second.movedFromLegId == answered.callLegId
        before == "ClsAnswered"
        legs.find(l => l.callLegId == answered.callLegId).statusId == "ClsLeft"
        legs.find(l => l.callLegId == answered.callLegId).endReasonEnumId == "CerMoved"
        legs.find(l => l.callLegId == second.callLegId).statusId == "ClsAnswered"
        row.statusId == "CssActive"
        view.myLegId == second.callLegId && view.participants.find(p => p.userId == B).inCall == true
    }
})

feature("a user puts their own leg on hold for another call, everyone sees it, and binding it again takes it off", {
    when() {
        const id = movedCall
        const held = as(B, "hold#OwnLeg", {callSessionId: id})
        const again = as(B, "hold#OwnLeg", {callSessionId: id})
        const stranger = as(C, "hold#OwnLeg", {callSessionId: id})
        const seen = as(A, "get#Call", {callSessionId: id}).call.participants.find(p => p.userId == B).onHold
        as(B, "bind#Connection", {callSessionId: id, callLegId: held.callLegId})
        const back = as(A, "get#Call", {callSessionId: id}).call.participants.find(p => p.userId == B).onHold
        as(B, "hold#OwnLeg", {callSessionId: id})
        const off = as(B, "hold#OwnLeg", {callSessionId: id, held: false})
        // on hold, the leg outlives its socket (a reconnect, a reload) for half an hour, then leaves
        const bound = as(B, "bind#Connection", {callSessionId: id, callLegId: held.callLegId})
        as(B, "hold#OwnLeg", {callSessionId: id})
        sys(() => call("org.moqui.call.CallServices.release#Connection", {callLegId: held.callLegId, generation: bound.generation}))
        age("moqui.call.CallConnection", {callLegId: held.callLegId}, "closedDate", 61000)
        expire()
        const kept = legs(id).find(l => l.callLegId == held.callLegId).statusId
        age(LEG, {callLegId: held.callLegId}, "heldDate", 31 * 60000)
        expire()
        const gone = legs(id).find(l => l.callLegId == held.callLegId).statusId
        endAll()
        return {held, again, stranger, seen, back, off, kept, gone}
    },
    then({held, again, stranger, seen, back, off, kept, gone}) {
        kept == "ClsAnswered"
        gone == "ClsLeft"
        held.errors == "" && held.callLegId != null
        again.repeated == true
        stranger.reasonCode == "notFound"
        seen == true
        back == false
        off.call.participants.find(p => p.userId == B).onHold == false
    }
})

feature("a move that never bound does not keep a direct call going once the person's real leg leaves", {
    when() {
        endAll()
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const id = started.callSessionId
        const answered = as(B, "answer#Call", {callSessionId: id})
        as(B, "bind#Connection", {callSessionId: id, callLegId: answered.callLegId})
        const moved = as(B, "move#Call", {callSessionId: id})
        const left = as(B, "leave#Call", {callSessionId: id, callLegId: answered.callLegId})
        return {moved, left, row: session(id), pending: legs(id).find(l => l.callLegId == moved.callLegId)}
    },
    then({moved, left, row, pending}) {
        moved.callLegId != null
        left.call.status == "ended"
        row.statusId == "CssEnded"
        pending.statusId == "ClsLeft"
    }
})

// Each tab of a user is a leg of its own (join#Call tab): the whole id is the user's page's and the server's, the others are told four digits
const TABS = ["a3f200000001", "9b7e00000002", "c1d200000003", "d4e500000004", "e6f700000005"]
const callRoom = (members) => {
    ec.user.internalLoginUser("calls.spec.a")
    const {chatRoomId} = sys(() => call("org.moqui.chat.ChatServices.create#Room",
        {roomTypeEnumId: "CrtPrivate", roomName: "Calls spec tabs", memberUserIdList: members}))
    return as(A, "start#Call", {chatRoomId, tab: TABS[0]})
}
const bound = (userId, callSessionId, callLegId) => as(userId, "bind#Connection", {callSessionId, callLegId}).generation
const tabsOf = (view, userId) => view.participants.find(p => p.userId == userId).legs.filter(l => l.status == "answered").map(l => l.tab ?? null).sort()

feature("each tab of a user is a leg of its own in a call, four at most, and only its first digits are told, only where there are two", {
    when() {
        const started = callRoom([B, C])
        const id = started.callSessionId
        const one = as(B, "join#Call", {callSessionId: id, tab: TABS[1]})
        bound(B, id, one.callLegId)
        const alone = as(A, "get#Call", {callSessionId: id}).call
        const reload = as(B, "join#Call", {callSessionId: id, tab: TABS[1]})
        const two = as(B, "join#Call", {callSessionId: id, tab: TABS[2]})
        const both = as(A, "get#Call", {callSessionId: id}).call
        const noTab = as(B, "join#Call", {callSessionId: id})
        const badTab = as(B, "join#Call", {callSessionId: id, tab: "Not hex, 1234"})
        // a third and a fourth; a fifth is refused while every one has its socket, and takes the place of one that lost it
        const more = [TABS[3], TABS[4]].map(tab => as(B, "join#Call", {callSessionId: id, tab}))
        const generations = [two, ...more].map(leg => bound(B, id, leg.callLegId))
        const fifth = as(B, "join#Call", {callSessionId: id, tab: "0a0b0c0d0e0f"})
        sys(() => call("org.moqui.call.CallServices.release#Connection", {callLegId: two.callLegId, generation: generations[0]}))
        const inPlace = as(B, "join#Call", {callSessionId: id, tab: "0a0b0c0d0e0f"})
        const rows = legs(id)
        const seen = JSON.stringify([started, alone, both, as(A, "get#Call", {callSessionId: id}), as(B, "get#Call", {callSessionId: id})])
        as(A, "end#Call", {callSessionId: id})
        return {one, alone, reload, two, both, noTab, badTab, more, fifth, inPlace, rows, seen, after: legs(id)}
    },
    then({one, alone, reload, two, both, noTab, badTab, more, fifth, inPlace, rows, seen, after}) {
        tabsOf(alone, B) == [null]
        reload.repeated == true && reload.callLegId == one.callLegId
        !two.repeated && two.callLegId != one.callLegId
        tabsOf(both, B) == ["9b7e", "c1d2"] && tabsOf(both, A) == [null]
        noTab.repeated == true && noTab.callLegId == two.callLegId
        badTab.repeated == true && badTab.callLegId == two.callLegId
        more.every(leg => leg.callLegId && !leg.repeated)
        fifth.reasonCode == "tooManyTabs" && fifth.errors.includes("four tabs")
        inPlace.callLegId && !inPlace.reasonCode
        rows.find(l => l.callLegId == two.callLegId).statusId == "ClsLeft"
        rows.find(l => l.callLegId == one.callLegId).tabId == TABS[1]
        TABS.every(tab => !seen.includes(tab)) && !seen.includes("tabId")
        after.every(l => l.tabId == null)
    }
})

feature("a leg of another tab is never a tab's own; one without a tab and a socket is taken over", {
    when() {
        const started = callRoom([B])
        const id = started.callSessionId
        // opened by a form or an older page: no tab. While a socket has it another tab is beside it, and then it is that tab's
        const older = as(B, "join#Call", {callSessionId: id})
        const generation = bound(B, id, older.callLegId)
        const beside = as(B, "join#Call", {callSessionId: id, tab: TABS[1]})
        sys(() => call("org.moqui.call.CallServices.release#Connection", {callLegId: older.callLegId, generation}))
        const claimed = as(B, "join#Call", {callSessionId: id, tab: TABS[2]})
        // that of a tab which lost its socket is still its own: it may be on its way back
        const third = as(B, "join#Call", {callSessionId: id, tab: TABS[3]})
        as(A, "end#Call", {callSessionId: id})
        return {older, beside, claimed, third}
    },
    then({older, beside, claimed, third}) {
        beside.callLegId != older.callLegId
        claimed.callLegId == older.callLegId && claimed.repeated == true
        ![older.callLegId, beside.callLegId].includes(third.callLegId)
    }
})

feature("a call answered in one tab rings no more in the others, which may join; leaving one stays in with the other, a removal takes both", {
    when() {
        const started = as(A, "start#Call", {calleeUserIdList: [B], tab: TABS[0]})
        const id = started.callSessionId
        const second = as(A, "join#Call", {callSessionId: id, tab: TABS[3]})
        bound(A, id, second.callLegId)
        const callerLeft = as(A, "leave#Call", {callSessionId: id, callLegId: started.callLegId})
        const first = as(B, "answer#Call", {callSessionId: id, tab: TABS[1]})
        const late = as(B, "answer#Call", {callSessionId: id, tab: TABS[2]})
        const joined = as(B, "join#Call", {callSessionId: id, tab: TABS[2]})
        const two = as(A, "get#Call", {callSessionId: id}).call
        bound(B, id, first.callLegId)
        bound(B, id, joined.callLegId)
        age(LEG, {callLegId: first.callLegId}, "answeredDate", 60000)
        age(LEG, {callLegId: joined.callLegId}, "answeredDate", 40000)
        const left = as(B, "leave#Call", {callSessionId: id, callLegId: first.callLegId})
        const stillIn = inCall(B)
        const leftAgain = as(B, "leave#Call", {callSessionId: id, callLegId: first.callLegId})
        const notTheirs = as(B, "leave#Call", {callSessionId: id, callLegId: second.callLegId})
        const after = as(A, "get#Call", {callSessionId: id}).call
        const last = as(B, "leave#Call", {callSessionId: id, callLegId: joined.callLegId})
        const time = Number(log(id, B).durationSeconds)
        const group = callRoom([B])
        const groupId = group.callSessionId
        for (const tab of [TABS[1], TABS[2]]) as(B, "join#Call", {callSessionId: groupId, tab})
        const removed = as(A, "remove#Participant", {callSessionId: groupId,
            callParticipantId: group.call.participants.find(p => p.userId == B)?.callParticipantId || as(A, "get#Call", {callSessionId: groupId}).call.participants.find(p => p.userId == B).callParticipantId})
        const b = as(A, "get#Call", {callSessionId: groupId}).call.participants.find(p => p.userId == B)
        const again = as(B, "join#Call", {callSessionId: groupId, tab: TABS[1]})
        as(A, "end#Call", {callSessionId: groupId})
        return {callerLeft, first, late, joined, two, left, stillIn, leftAgain, notTheirs, after, last, time, removed, b, again, gone: inCall(B)}
    },
    then({callerLeft, first, late, joined, two, left, stillIn, leftAgain, notTheirs, after, last, time, removed, b, again, gone}) {
        callerLeft.call.status == "ringing"
        first.call.status == "active"
        late.reasonCode == "answeredElsewhere" && !late.callLegId
        joined.callLegId != first.callLegId
        tabsOf(two, B) == ["9b7e", "c1d2"] && tabsOf(after, B) == [null]
        left.call.status == "active" && stillIn == "Y"
        leftAgain.repeated == true && leftAgain.errors == "" && notTheirs.reasonCode == "notFound"
        last.call.status == "ended" && gone == "N"
        time >= 60 && time < 70
        removed.errors == ""
        b.inCall == false && b.legs.every(l => l.status == "left")
        again.reasonCode == "notFound" && !again.callLegId
    }
})

feature("a call started for no tab is the first tab's that joins it, on the direct path; a second tab takes it off that path for good", {
    when() {
        // as an app window of the desktop client starts one, whose media the main window takes
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const id = started.callSessionId
        const taken = as(A, "join#Call", {callSessionId: id, tab: TABS[0]})
        const answered = as(B, "answer#Call", {callSessionId: id, tab: TABS[1]})
        for (const [userId, leg] of [[A, taken], [B, answered]]) as(userId, "bind#Connection", {callSessionId: id, callLegId: leg.callLegId, direct: true})
        const direct = () => as(A, "get#Call", {callSessionId: id}).call.direct
        const alone = direct()
        const beside = as(B, "join#Call", {callSessionId: id, tab: TABS[2]})
        const two = direct()
        as(B, "leave#Call", {callSessionId: id, callLegId: beside.callLegId})
        const after = as(A, "get#Call", {callSessionId: id}).call
        as(A, "end#Call", {callSessionId: id})
        return {started, taken, alone, beside, two, after}
    },
    then({started, taken, alone, beside, two, after}) {
        taken.callLegId == started.callLegId && taken.repeated == true
        alone == true
        beside.callLegId != null && two == false
        after.status == "active" && after.direct == false && tabsOf(after, B) == [null]
    }
})

feature("a move takes the call from the tab it names, and the user's other tab stays in it", {
    when() {
        const started = callRoom([B])
        const id = started.callSessionId
        const one = as(B, "join#Call", {callSessionId: id, tab: TABS[1]})
        const two = as(B, "join#Call", {callSessionId: id, tab: TABS[2]})
        const foreign = as(B, "move#Call", {callSessionId: id, tab: TABS[3], fromLegId: started.callLegId})
        // two moves on their way, one from each tab: a new one takes the place of that from the same leg, or to the same tab
        const pending = [[one, TABS[3]], [two, TABS[4]], [one, "0a0b0c0d0e0f"], [one, TABS[4]]].map(([leg, tab]) => {
            const {callLegId} = as(B, "move#Call", {callSessionId: id, tab, fromLegId: leg.callLegId})
            return {callLegId, open: legs(id).filter(l => l.movedFromLegId && l.statusId == "ClsAnswered").map(l => l.callLegId).sort()}
        })
        const moved = as(B, "move#Call", {callSessionId: id, tab: TABS[3], fromLegId: one.callLegId})
        sys(() => call("org.moqui.call.CallServices.note#MediaEvent", {callLegId: moved.callLegId, generation: bound(B, id, moved.callLegId), event: "connected"}))
        const after = legs(id)
        const view = as(A, "get#Call", {callSessionId: id}).call
        // on hold with one tab, in the call with the other
        as(B, "hold#OwnLeg", {callSessionId: id, callLegId: two.callLegId})
        const oneHeld = as(A, "get#Call", {callSessionId: id}).call.participants.find(p => p.userId == B).onHold
        as(B, "hold#OwnLeg", {callSessionId: id, callLegId: moved.callLegId})
        const bothHeld = as(A, "get#Call", {callSessionId: id}).call.participants.find(p => p.userId == B).onHold
        as(A, "end#Call", {callSessionId: id})
        return {one, two, foreign, pending, moved, after, view, oneHeld, bothHeld}
    },
    then({one, two, foreign, pending, moved, after, view, oneHeld, bothHeld}) {
        foreign.reasonCode == "notInCall"
        pending[1].open == [pending[0].callLegId, pending[1].callLegId].sort()
        pending[2].open == [pending[1].callLegId, pending[2].callLegId].sort()
        pending[3].open == [pending[3].callLegId]
        moved.movedFromLegId == one.callLegId
        after.find(l => l.callLegId == one.callLegId).endReasonEnumId == "CerMoved"
        after.find(l => l.callLegId == two.callLegId).statusId == "ClsAnswered"
        tabsOf(view, B) == ["c1d2", "d4e5"]
        oneHeld == false && bothHeld == true
    }
})

feature("a call whose media server stopped ends with that reason", {
    when() {
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        age("moqui.call.CallMediaNode", {instanceId: NODE}, "heartbeatDate", 120000)
        sys(() => {
            const s = ec.entity.find(SESSION).condition("callSessionId", started.callSessionId).one()
            s.set("mediaNodeId", NODE)
            s.update()
        })
        const expired = expire()
        nodeUp()
        return {expired, row: session(started.callSessionId)}
    },
    then({expired, row}) {
        expired.endedCount >= 1
        row.endReasonEnumId == "CerMediaNodeLost"
    }
})

feature("a room's group call: members join, a non-member cannot, the host's leaving keeps it, the last leg ends it", {
    when() {
        const agent = "CALLS_SPEC_AGENT", blocker = "CALLS_SPEC_BLOCKER"
        makeUser(agent)
        makeUser(blocker)
        ec.user.internalLoginUser("calls.spec.a")
        room = sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Calls spec", memberUserIdList: [B, C, D, agent, blocker]}).call()).chatRoomId
        ec.message.clearErrors()
        sys(() => {
            ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: D}).updateAll({leftDate: ec.user.nowTimestamp})
            ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: agent}).updateAll({roleEnumId: "CmrAgent"})
            const actor = ec.entity.makeValue("moqui.chat.ChatActor")
            actor.setSequencedIdPrimary()
            actor.set("kindEnumId", "CakExternal").create()
            ec.entity.makeValue("moqui.chat.ChatRoomMember").setAll({chatRoomId: room, chatActorId: actor.chatActorId, roleEnumId: "CmrMember"}).create()
        })
        const block = as(blocker, "org.moqui.chat.ChatBlockServices.block#ChatUser", {blockedUserId: A})
        const started = as(A, "start#Call", {chatRoomId: room})
        const id = started.callSessionId
        const offered = started.call.participants.filter(p => p.ringing).map(p => p.userId).sort()
        as(blocker, "org.moqui.chat.ChatBlockServices.unblock#ChatUser", {blockedUserId: A})
        const again = as(B, "start#Call", {chatRoomId: room})
        const outsider = as(D, "join#Call", {callSessionId: id})
        const outsiderStart = as(D, "start#Call", {chatRoomId: room})
        const b = as(B, "join#Call", {callSessionId: id})
        const c = as(C, "join#Call", {callSessionId: id})
        const notHost = as(B, "end#Call", {callSessionId: id})
        const hostLeft = as(A, "leave#Call", {callSessionId: id})
        const bLeft = as(B, "leave#Call", {callSessionId: id})
        const cLeft = as(C, "leave#Call", {callSessionId: id})
        return {started, offered, block, again, outsider, outsiderStart, b, c, notHost, hostLeft, bLeft, cLeft, row: session(id)}
    },
    then({started, offered, block, again, outsider, outsiderStart, b, c, notHost, hostLeft, bLeft, cLeft, row}) {
        block.errors == ""
        offered == [B, C]
        started.call.kind == "group"
        started.call.status == "active"
        again.reasonCode == "callActive"
        again.callSessionId == started.callSessionId
        outsider.reasonCode == "notFound"
        outsiderStart.reasonCode == "notFound"
        b.call.myLegStatus == "answered"
        c.call.myLegStatus == "answered"
        notHost.reasonCode == "notAllowed"
        hostLeft.call.status == "active"
        bLeft.call.status == "active"
        cLeft.call.status == "ended"
        row.endReasonEnumId == "CerEmpty"
    }
})

feature("a member who leaves the room or is taken out of it is out of its call, which goes on, and joins it as a member again", {
    when() {
        const chat = "org.moqui.chat.ChatServices."
        ec.user.internalLoginUser("calls.spec.a")
        const chatRoomId = sys(() => ec.service.sync().name(chat + "create#Room")
            .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Calls spec members", memberUserIdList: [B, C]}).call()).chatRoomId
        const {callSessionId} = as(A, "start#Call", {chatRoomId})
        const joined = as(B, "join#Call", {callSessionId})
        // C is still rung when they leave the room by themselves; B is in the call when A takes them out. Both are after the commit
        const person = userId => as(A, "get#Call", {callSessionId}).call.participants.find(p => p.userId === userId)
        const out = userId => {
            const until = Date.now() + 5000
            while (person(userId).admission !== "revoked" && Date.now() < until) sleep(20)
            return person(userId)
        }
        const left = as(C, chat + "remove#Member", {chatRoomId})
        const c = out(C)
        const removed = as(A, chat + "remove#Member", {chatRoomId, userId: B})
        const b = out(B)
        const going = as(A, "get#Call", {callSessionId}).call
        const inCallAfter = {a: inCall(A), b: inCall(B)}
        as(A, chat + "add#Member", {chatRoomId, userId: B})
        const again = as(B, "join#Call", {callSessionId})
        const ended = as(A, "end#Call", {callSessionId})
        return {joined, left, c, removed, b, going, inCallAfter, again, ended}
    },
    then({joined, left, c, removed, b, going, inCallAfter, again, ended}) {
        joined.call.myLegStatus == "answered"
        left.errors == "" && removed.errors == ""
        c.admission == "revoked" && c.ringing == false
        b.admission == "revoked" && b.inCall == false
        b.legs.every(leg => leg.status == "left")
        going.status == "active" && going.myLegStatus == "answered"
        inCallAfter.a == "Y" && inCallAfter.b == "N"
        again.call.myLegStatus == "answered"
        again.call.participants.find(p => p.userId == B).admission == "admitted"
        ended.call.status == "ended"
    }
})

// A room's meeting (start#Call quiet): people walk in, nobody is rung
const capture = ec.factory.getTool("NotificationCapture")
const chatService = "org.moqui.chat.ChatServices."
function roomOf(owner, roomName, memberUserIdList) {
    const {chatRoomId} = as(owner, chatService + "create#Room", {roomTypeEnumId: "CrtPrivate", roomName, memberUserIdList})
    return chatRoomId
}
const withCapture = run => {
    capture.enable()
    try {
        return run()
    } finally {
        capture.disable()
        capture.clear()
    }
}
// the pushes that went to a user on their own topic; type is roomCall's, action a call's
const pushedTo = userId => Array.from(capture.getMessages("chatUser:" + userId))
    .map(row => typeof row.message === "string" ? JSON.parse(row.message) : row.message)
/** The ring of a call that was sent to the pages of a user. */
const ringTo = (userId, callSessionId) => pushedTo(userId).find(m => m.kind === "call" && m.action === "ring" && m.callSessionId === callSessionId)
const roomCallsTo = (userId, chatRoomId) => pushedTo(userId).filter(m => m.type === "roomCall" && m.chatRoomId === chatRoomId)
// they are sent on a thread, after the commit
const untilTold = (userId, chatRoomId, test) => {
    const until = Date.now() + 5000
    while (!roomCallsTo(userId, chatRoomId).some(test) && Date.now() < until) sleep(5)
    return roomCallsTo(userId, chatRoomId).filter(test).length > 0
}

feature("two who walk into a room's meeting at once make one call, which rings nobody and nobody has missed", {
    when() {
        const agent = "CALLS_SPEC_AGENT"
        const chatRoomId = roomOf(A, "Calls spec quiet", [B, C, agent])
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId, userId: agent}).updateAll({roleEnumId: "CmrAgent"}))
        const missedBefore = as(A, "count#MissedCalls").missedCount
        return withCapture(() => {
            const starts = Array.from(parallel(2, (n, args) => {
                ec.user.internalLoginUser(args.names[n])
                const wasDisabled = ec.artifactExecution.disableAuthz()
                try {
                    const out = ec.service.sync().name("org.moqui.call.CallServices.start#Call").requireNewTransaction(true)
                        .parameters({chatRoomId: args.chatRoomId, quiet: true}).call() || {}
                    return {callSessionId: out.callSessionId, callLegId: out.callLegId || null, reasonCode: out.reasonCode || null}
                } finally {
                    if (!wasDisabled) ec.artifactExecution.enableAuthz()
                }
            }, {names: ["calls.spec.b", "calls.spec.c"], chatRoomId}, {transaction: false}))
            const first = starts[0].callLegId ? B : C, second = first === B ? C : B
            const callSessionId = starts[0].callSessionId
            const view = as(first, "get#Call", {callSessionId}).call
            const logsAtStart = sys(() => ec.entity.find("moqui.call.CallUserLog").condition("callSessionId", callSessionId).count())
            const joined = as(second, "join#Call", {callSessionId})
            as(first, "leave#Call", {callSessionId})
            const ended = as(second, "leave#Call", {callSessionId})
            const told = untilTold(A, chatRoomId, m => m.callSessionId === null)
            const outcomes = sys(() => Array.from(ec.entity.find("moqui.call.CallUserLog").condition("callSessionId", callSessionId).list()).map(l => l.outcomeEnumId))
            return {starts, first, view, logsAtStart, joined, ended, told, outcomes, missedBefore,
                missedAfter: as(A, "count#MissedCalls").missedCount,
                rang: [A, B, C, agent].filter(id => pushedTo(id).some(m => m.kind === "call" && m.action === "ring")),
                calls: sys(() => ec.entity.find(SESSION).condition("chatRoomId", chatRoomId).count()),
                pushJobs: sys(() => ec.entity.find("moqui.chat.ChatPushJob").condition("chatRoomId", chatRoomId).count())}
        })
    },
    then({starts, first, view, logsAtStart, joined, ended, told, outcomes, missedBefore, missedAfter, rang, calls, pushJobs}) {
        calls == 1
        starts[0].callSessionId == starts[1].callSessionId
        starts.filter(s => s.reasonCode === "callActive" && !s.callLegId).length == 1
        view.status == "active" && view.kind == "group"
        view.participants.map(p => p.userId) == [first]
        view.participants[0].role == "host"
        logsAtStart == 1
        joined.call.participants.length == 2
        ended.call.status == "ended"
        told
        rang == []
        outcomes.slice().sort() == ["CuoAnswered", "CuoPlaced"]
        missedAfter == missedBefore
        pushJobs == 0
    }
})

feature("only the call of a group room starts quietly, by one who may join it", {
    when() {
        const direct = as(A, chatService + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [B]}).chatRoomId
        const chatRoomId = roomOf(A, "Calls spec quiet refusals", [B, C])
        const refused = {
            noRoom: as(A, "start#Call", {calleeUserIdList: [B], quiet: true}),
            direct: as(A, "start#Call", {chatRoomId: direct, quiet: true}),
            stranger: as(D, "start#Call", {chatRoomId, quiet: true})
        }
        const {callSessionId, call} = as(A, "start#Call", {chatRoomId, quiet: true})
        const b = as(B, "join#Call", {callSessionId}).call.participants.find(p => p.userId === B)
        as(A, "remove#Participant", {callSessionId, callParticipantId: b.callParticipantId})
        // B is a member of the room still, and out of this call: nothing of it is told
        refused.removed = as(B, "start#Call", {chatRoomId, quiet: true})
        as(A, "end#Call", {callSessionId})
        return {refused, call}
    },
    then({refused, call}) {
        call.status == "active"
        refused.noRoom.reasonCode == "notAllowed" && refused.direct.reasonCode == "notAllowed"
        refused.stranger.reasonCode == "notFound"
        refused.removed.reasonCode == "notAllowed"
        refused.removed.call == null && refused.removed.callSessionId == null
    }
})

feature("who calls a room in which others only walked in rings those who are not there, once, and is in that call: it is an ordinary one from then on", {
    when() {
        const agent = "CALLS_SPEC_AGENT"
        const chatRoomId = roomOf(A, "Calls spec called", [B, C, D, agent])
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId, userId: agent}).updateAll({roleEnumId: "CmrAgent"}))
        const {callSessionId, callLegId} = as(A, "start#Call", {chatRoomId, quiet: true})
        // D was in it, and the host removed them: they hear nothing of it
        const d = as(D, "join#Call", {callSessionId}).call.participants.find(p => p.userId === D)
        as(A, "remove#Participant", {callSessionId, callParticipantId: d.callParticipantId})
        const rung = () => [A, B, C, D, agent].filter(id => pushedTo(id).some(m => m.kind === "call" && m.action === "ring"))
        const out = withCapture(() => {
            const called = as(B, "start#Call", {chatRoomId, video: false, tab: "a3f20b11c9d8"})
            const first = rung()
            capture.clear()
            // a second start finds a call that rings already
            const again = as(C, "start#Call", {chatRoomId})
            return {called, first, again, second: rung()}
        })
        const answered = as(C, "answer#Call", {callSessionId})
        const kept = session(callSessionId).quiet
        const inIt = answered.call.participants.filter(p => p.inCall).map(p => p.userId).sort()
        const roles = answered.call.participants.filter(p => p.role === "host").map(p => p.userId)
        as(A, "end#Call", {callSessionId})
        // the one who sits in it calls the others in, and is in it as before
        const next = as(A, "start#Call", {chatRoomId, quiet: true}).callSessionId
        const byHost = withCapture(() => {
            const {reasonCode, callLegId: leg} = as(A, "start#Call", {chatRoomId})
            return {reasonCode, leg: leg || null, rung: rung(), legs: legs(next).filter(l => l.statusId === "ClsAnswered").length}
        })
        const ringing = legs(next).filter(l => l.statusId === "ClsOffered")
        age(LEG, {callSessionId: next, statusId: "ClsOffered"}, "offeredDate", 3600000)
        const late = as(C, "count#MissedCalls").missedCount
        expire()
        const missed = as(C, "count#MissedCalls").missedCount - late
        as(A, "end#Call", {callSessionId: next})
        return Object.assign(out, {callSessionId, callLegId, kept, inIt, roles, byHost, ringing: ringing.length, missed})
    },
    then({callSessionId, called, first, again, second, kept, inIt, roles, byHost, ringing, missed}) {
        called.callSessionId == callSessionId && !!called.callLegId && !called.reasonCode
        called.call.participants.filter(p => p.ringing).map(p => p.userId) == [C]
        first == [C]
        again.reasonCode == "callActive" && !again.callLegId
        second == []
        kept == null
        inIt == [A, B, C]
        roles == [A]
        byHost == {reasonCode: "callActive", leg: null, rung: [B, C, D], legs: 1}
        ringing == 3
        missed == 1
    }
})

feature("the calls of a room that are its members' alone take no link, nobody by hand, no number and no other call, and whoever is out of the room is out of them", {
    when() {
        const TRANSFER = "org.moqui.call.CallTransferServices."
        const open = roomOf(A, "Calls spec open", [B]), closed = roomOf(A, "Calls spec closed", [B, C])
        // a link of the room from before leads into a meeting of its own
        const link = as(B, "create#CallLink", {name: "Old link", policy: "link", chatRoomId: closed})
        sys(() => ec.entity.find("moqui.chat.ChatRoom").condition({chatRoomId: closed}).updateAll({callMembersOnly: "Y"}))
        const tried = chatRoomId => {
            const {callSessionId, call} = as(B, "start#Call", {chatRoomId, quiet: true})
            const added = as(B, TRANSFER + "add#CallParticipant", {callSessionId, userId: D})
            const seen = !!as(D, "get#Call", {callSessionId}).call
            return {callSessionId, name: call.roomName, added: added.reasonCode || "", seen, theirs: seen ? as(D, "get#Call", {callSessionId}).call.roomName : null,
                rooms: as(D, "get#RoomCalls", {chatRoomIdList: [chatRoomId]}).roomCallList.length,
                link: as(B, "create#CallLink", {name: "Way in", chatRoomId}).reasonCode || ""}
        }
        const free = tried(open), kept = tried(closed), {callSessionId} = kept
        const guest = anon("join#AsGuest", {token: link.token, displayName: "Mallory"})
        const out = {free, kept, guest: {admission: guest.admission, isIn: guest.callSessionId === callSessionId, room: session(guest.callSessionId).chatRoomId}}
        anon("leave#AsGuest", {credential: guest.credential})
        out.number = as(B, TRANSFER + "add#CallParticipant", {callSessionId, phoneNumber: "+15555550123"}).reasonCode
        out.merged = [[callSessionId, free.callSessionId], [free.callSessionId, callSessionId]].map(([id, otherCallSessionId]) =>
            as(B, TRANSFER + "merge#Calls", {callSessionId: id, otherCallSessionId}).reasonCode)
        // a member who is not in the call is added as ever
        out.member = as(B, TRANSFER + "add#CallParticipant", {callSessionId, userId: C}).reasonCode || ""
        // who is in it and no member any more, whatever took them out of the room
        as(C, "answer#Call", {callSessionId})
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: closed, userId: C}).updateAll({leftDate: ec.user.nowTimestamp}))
        out.left = as(C, "get#Call", {callSessionId}).reasonCode
        for (const id of [callSessionId, free.callSessionId]) as(B, "end#Call", {callSessionId: id})
        return out
    },
    then({free, kept, guest, number, merged, member, left}) {
        free.added == "" && free.seen && free.rooms == 1 && free.link == ""
        // the name of the room is told to who is in the room
        free.name == "Calls spec open" && free.theirs == null
        kept.added == "membersOnly" && !kept.seen && kept.rooms == 0 && kept.link == "membersOnly"
        guest == {admission: "admitted", isIn: false, room: null}
        ["membersOnly", "outboundNotAllowed"].includes(number)
        merged == ["membersOnly", "membersOnly"]
        member == ""
        left == "notFound"
    }
})

feature("a link's board goes on the stage of the room's call only where anyone may present", {
    when() {
        const chatRoomId = roomOf(A, "Calls spec link board", [B])
        const first = as(B, "start#Call", {chatRoomId, quiet: true}).callSessionId
        const {wikiPageId} = as(B, "create#MeetingBoard", {callSessionId: first, pageName: "Link board"})
        as(B, "end#Call", {callSessionId: first})
        const {callLinkId} = as(B, "create#CallLink", {name: "With a board", chatRoomId, wikiPageId})
        const stageAfter = mode => {
            const {callSessionId} = as(A, "start#Call", {chatRoomId, quiet: true})
            as(A, "set#CallShareMode", {callSessionId, shareModeEnumId: mode})
            const {call} = as(B, "open#CallLink", {callLinkId})
            as(A, "end#Call", {callSessionId})
            return [call.callSessionId === callSessionId, call.stage.wikiPageId || null]
        }
        return {wikiPageId, hosts: stageAfter("CsmHosts"), anyone: stageAfter("CsmAnyone")}
    },
    then({wikiPageId, hosts, anyone}) {
        !!wikiPageId
        hosts == [true, null]
        anyone == [true, wikiPageId]
    }
})

feature("a room's call is told to those who may join it, asked for and pushed, and to nobody else", {
    when() {
        const GROUP = "CALLS_SPEC_EXTERNAL", outside = "CALLS_SPEC_OUTSIDE"
        makeUser(outside)
        sys(() => {
            for (const [entityName, fields] of [
                ["moqui.security.UserGroup", {userGroupId: GROUP, description: "Calls spec people from outside"}],
                ["moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "EXTERNAL_USER", fromDate: 0}],
                ["moqui.security.UserGroupMember", {userGroupId: GROUP, userId: outside, fromDate: 0}]
            ]) ec.entity.makeValue(entityName).setFields(fields, true, null, null).createOrUpdate()
        })
        // a room anyone may read, where D is no member; and a record's room, where the external user has a member row
        const open = roomOf(A, "Calls spec signs", [B, C, outside]), record = roomOf(A, "Calls spec record signs", [B, outside])
        const roomSet = (chatRoomId, fields) => sys(() => ec.entity.find("moqui.chat.ChatRoom").condition({chatRoomId}).updateAll(fields))
        roomSet(open, {visibilityEnumId: "CrvUsers"})
        roomSet(record, {roomTypeEnumId: "CrtRecord", visibilityEnumId: "CrvRecord", recordEntityName: "moqui.test.TestEntity", recordId: "CALLS"})
        const signs = userId => {
            const list = as(userId, "get#RoomCalls", {chatRoomIdList: ["CALLS_SPEC_NO_ROOM", record, open]}).roomCallList
            return list.map(r => ({at: r.chatRoomId === open ? "open" : r.chatRoomId === record ? "record" : r.chatRoomId, in: r.inCount,
                call: r.callSessionId, started: r.startedDate, isE2ee: r.isE2ee}))
        }
        const at = list => list.map(r => r.at)
        return withCapture(() => {
            const none = signs(A)
            const {callSessionId} = as(A, "start#Call", {chatRoomId: open, quiet: true})
            const inRecord = as(A, "start#Call", {chatRoomId: record, quiet: true}).callSessionId
            const c = as(C, "join#Call", {callSessionId})
            // the same person on two devices is one in the call
            as(C, "move#Call", {callSessionId})
            const going = signs(B)
            const seen = {stranger: at(signs(D)), outside: at(signs(outside)), c: at(signs(C))}
            const started = {b: untilTold(B, open, m => m.callSessionId === callSessionId && m.inCount === 2), record: untilTold(B, record, m => m.callSessionId === inRecord)}
            const outsideTold = {open: untilTold(outside, open, m => m.inCount === 2), record: roomCallsTo(outside, record).length}
            // the host takes C out of the call: it is nothing of theirs until it is over
            const cId = c.call.participants.find(p => p.userId === C).callParticipantId
            as(A, "remove#Participant", {callSessionId, callParticipantId: cId})
            const counted = untilTold(B, open, m => m.callSessionId === callSessionId && m.inCount === 1)
            seen.removed = at(signs(C))
            const removedTold = sys(() => call("org.moqui.call.CallServices.send#RoomCall", {chatRoomId: open})).userIdList
            // B leaves the room: a former member
            as(B, chatService + "remove#Member", {chatRoomId: open})
            seen.former = at(signs(B))
            const formerTold = sys(() => call("org.moqui.call.CallServices.send#RoomCall", {chatRoomId: open})).userIdList
            // the outside user has the room in Spam & blocked; then it is archived, and only who is in the call may come back
            const member = fields => sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: open, userId: outside}).updateAll(fields))
            const toldNow = () => sys(() => call("org.moqui.call.CallServices.send#RoomCall", {chatRoomId: open})).userIdList
            member({filterEnumId: "CmfBlocked"})
            const filteredTold = toldNow()
            member({filterEnumId: null})
            roomSet(open, {archivedDate: ec.user.nowTimestamp})
            const archived = {told: toldNow(), outside: at(signs(outside))}
            roomSet(open, {archivedDate: null})
            as(A, "end#Call", {callSessionId})
            const over = untilTold(C, open, m => m.callSessionId === null && m.inCount === 0)
            seen.after = at(signs(C))
            const strangerTold = pushedTo(D).filter(m => m.type === "roomCall").length
            as(A, "end#Call", {callSessionId: inRecord})
            // who is called there is told the room's name, but for the external user, whose member row opens them nothing of a record's room
            const called = as(A, "start#Call", {chatRoomId: record}).callSessionId
            const nameTold = {b: ringTo(B, called)?.call.roomName, outside: ringTo(outside, called)?.call.roomName,
                asked: as(outside, "get#Call", {callSessionId: called}).call.roomName}
            as(A, "end#Call", {callSessionId: called})
            return {nameTold, none, going, seen, started, outsideTold, counted, removedTold, formerTold, filteredTold, archived, over, strangerTold, callSessionId, inRecord,
                named: roomCallsTo(A, open)[0], tooMany: as(A, "get#RoomCalls", {chatRoomIdList: Array.from({length: 101}, (x, i) => "R" + i)}).reasonCode}
        })
    },
    then({nameTold, none, going, seen, started, outsideTold, counted, removedTold, formerTold, filteredTold, archived, over, strangerTold, callSessionId, inRecord, named, tooMany}) {
        none.map(r => [r.at, r.in, r.call]) == [["record", 0, null], ["open", 0, null]]
        going.map(r => [r.at, r.in, r.call]) == [["record", 1, inRecord], ["open", 2, callSessionId]]
        going.every(r => r.started > 0 && r.isE2ee === false)
        seen.c == ["open"]
        seen.stranger == []
        seen.outside == ["open"]
        started.b && started.record
        outsideTold.open && outsideTold.record == 0
        nameTold.b == "Calls spec record signs"
        nameTold.outside === null && nameTold.asked === null
        counted
        seen.removed == []
        removedTold.slice().sort() == [A, B, "CALLS_SPEC_OUTSIDE"]
        seen.former == ["record"]
        formerTold.slice().sort() == [A, "CALLS_SPEC_OUTSIDE"]
        filteredTold == [A]
        archived.told == [A] && archived.outside == []
        over
        seen.after == ["open"]
        strangerTold == 0
        // it names nobody
        Object.keys(named).sort() == ["callSessionId", "chatRoomId", "inCount", "type"]
        tooMany == "tooManyRooms"
    }
})

feature("what goes on in rooms is asked by the user's own rows alone: nothing is read of a room that is not theirs, so the time tells nothing", {
    when() {
        const chatRoomId = roomOf(A, "Calls spec not theirs", [B, C])
        const {callSessionId} = as(A, "start#Call", {chatRoomId, quiet: true})
        // B is a former member, C is in the room, D never was
        sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId, userId: B}).updateAll({leftDate: ec.user.nowTimestamp}))
        // how often each statement ran in the service and in what it asks of rooms. The stats keep a statement's first twenty
        // artifacts, so they start anew here
        ec.user.internalLoginUser("john.doe")
        sys(() => ec.entity.clearQueryStats())
        const ran = () => {
            const counts = {}
            for (const row of ec.entity.getQueryStatsList(null, null, null)) {
                for (const [artifact, count] of Object.entries(row.artifactCounts || {})) {
                    if (!/get#RoomCalls|get#RoomAccess/.test(artifact)) continue
                    const key = row.entityName + ": " + row.sql
                    counts[key] = (counts[key] || 0) + Number(count)
                }
            }
            return counts
        }
        const reads = userId => {
            const before = ran()
            const told = as(userId, "get#RoomCalls", {chatRoomIdList: [chatRoomId]}).roomCallList.length
            const after = ran()
            return {told, statements: Object.keys(after).sort().map(key => [key, after[key] - (before[key] || 0)]).filter(row => row[1] > 0)}
        }
        const going = {b: reads(B), c: reads(C), d: reads(D)}
        as(A, "end#Call", {callSessionId})
        return {going, none: {b: reads(B), d: reads(D)}}
    },
    then({going, none}) {
        going.c.told == 1 && going.b.told == 0 && going.d.told == 0
        going.d.statements.length > 0 && going.c.statements.length > going.d.statements.length
        // the same statements, as many times, with a call going on and without one
        going.d.statements == none.d.statements
        going.b.statements == none.b.statements
    }
})

feature("a room of more than thirty hears of its call once in two seconds, a smaller one of each change", {
    when() {
        const small = roomOf(A, "Calls spec few", [B]), large = roomOf(A, "Calls spec many", [B])
        sys(() => {
            for (let i = 0; i < 29; i++) {
                const chatActorId = "CALLS_SPEC_MANY_" + i
                ec.entity.makeValue("moqui.chat.ChatActor").setAll({chatActorId, actorTypeEnumId: "CatUser"}).createOrUpdate()
                ec.entity.makeValue("moqui.chat.ChatRoomMember").setAll({chatRoomId: large, chatActorId, roleEnumId: "CmrMember"}).create()
            }
        })
        const publish = chatRoomId => sys(() => call("org.moqui.call.CallServices.publish#RoomCall", {chatRoomId}))
        const toldAfter = (chatRoomId, count, millis) => {
            const until = Date.now() + millis
            while (roomCallsTo(B, chatRoomId).length < count && Date.now() < until) sleep(5)
            return roomCallsTo(B, chatRoomId).length
        }
        return withCapture(() => {
            const twice = chatRoomId => {
                publish(chatRoomId)
                const first = toldAfter(chatRoomId, 1, 5000)
                publish(chatRoomId)
                return [first, toldAfter(chatRoomId, 2, 300)]
            }
            return {few: twice(small), thirtyOne: twice(large)}
        })
    },
    then({few, thirtyOne}) {
        few == [1, 2]
        thirtyOne == [1, 1]
    }
})

feature("an active room board grants drawing until the host restricts it and becomes call history at hangup", {
    when() {
        const {callSessionId} = as(A,"start#Call",{chatRoomId:room})
        const hostLeg = as(A,"get#Call",{callSessionId}).call.myLegId
        const {generation} = as(A,"bind#Connection",{callSessionId,callLegId:hostLeg})
        as(B,"join#Call",{callSessionId})
        const {wikiPageId,errors} = as(A,"create#MeetingBoard",{callSessionId,pageName:"Call history sketch"})
        if (errors) throw Error(errors)
        const shown = as(A,"org.moqui.call.StageServices.change#CallStage",{callSessionId,callLegId:hostLeg,generation,action:"ask",kind:"board",wikiPageId})
        const restrict = who => as(who,"set#BoardDrawing",{callSessionId,wikiPageId,memberCanEdit:false,guestCanEdit:false})
        const refused = restrict(B), changed = restrict(A)
        as(A,"end#Call",{callSessionId})
        const history = as(A,"find#MeetingBoards",{callSessionId})
        return {shown,refused,changed,history,wikiPageId}
    },
    then(r) {
        r.shown.stage.wikiPageId === r.wikiPageId && r.shown.stage.guestCanEdit === true
        r.refused.errors.includes("host")
        !r.changed.errors && r.changed.guestCanEdit === false
        r.history.shown.some(b=>b.wikiPageId===r.wikiPageId && b.closedDate)
    }
})

feature("a non-host cannot take the stage from a host; a leg that rebinds, releases or is removed gives up its share", {
    when() {
        const {callSessionId} = as(A, "start#Call", {chatRoomId: room})
        as(B, "join#Call", {callSessionId})
        as(C, "join#Call", {callSessionId})
        const binding = user => {
            const callLegId = as(user, "get#Call", {callSessionId}).call.myLegId
            return {callLegId, generation: as(user, "bind#Connection", {callSessionId, callLegId}).generation}
        }
        const host = binding(A), b = binding(B), c = binding(C)
        const act = (who, leg, action, extra = {}) => as(who, "org.moqui.call.StageServices.change#CallStage",
                {callSessionId, ...leg, action, ...extra})
        const setStage = value => sys(() => { const row = session(callSessionId); row.set("stageStateJson", value); row.update() })
        const stageOf = () => as(A, "get#Call", {callSessionId}).call.stage
        act(A, host, "ask")
        const fromHost = act(B, b, "take", {previousLegId: host.callLegId})
        act(A, host, "stop")
        const memberShows = act(B, b, "ask")
        const confirm = act(C, c, "ask")
        const fromMember = act(C, c, "take", {previousLegId: b.callLegId})
        const hostTakes = act(A, host, "take")
        act(A, host, "stop")
        // a request of a leg that is gone: the answer is the stage as stored, without it
        setStage(JSON.stringify({kind: null, callLegId: null, requests: ["GONE_LEG"]}))
        const reread = act(B, b, "ask")
        // an unreadable stage is nobody presenting, and the next change replaces it
        setStage("{not json")
        const badView = stageOf()
        const afterBad = act(C, c, "ask")
        // C's page reloads: its new connection ends its screen share
        c.generation = as(C, "bind#Connection", {callSessionId, callLegId: c.callLegId}).generation
        const rebound = stageOf()
        act(B, b, "ask")
        sys(() => call("org.moqui.call.CallServices.release#Connection", {callLegId: b.callLegId, generation: b.generation}))
        const released = stageOf()
        act(C, c, "ask")
        const cParticipant = as(A, "get#Call", {callSessionId}).call.participants.find(p => p.userId === C).callParticipantId
        as(A, "remove#Participant", {callSessionId, callParticipantId: cParticipant})
        const removed = stageOf()
        as(A, "end#Call", {callSessionId})
        return {host, b, c, fromHost, memberShows, confirm, fromMember, hostTakes, reread, badView, afterBad, rebound, released, removed}
    },
    then(r) {
        r.fromHost.reasonCode === "notAllowed" && r.fromHost.errors.includes("host")
        r.memberShows.stage.callLegId === r.b.callLegId && r.confirm.reasonCode === "takeoverRequired"
        r.fromMember.stage.callLegId === r.c.callLegId
        r.hostTakes.stage.callLegId === r.host.callLegId
        r.reread.stage.callLegId === r.b.callLegId && !r.reread.stage.requests.includes("GONE_LEG")
        r.badView.kind == null && r.badView.callLegId == null
        r.afterBad.stage.callLegId === r.c.callLegId
        r.c.generation === 2 && r.rebound.callLegId == null
        r.released.callLegId == null
        r.removed.callLegId == null
    }
})

feature("the app's screen leg shares for its page leg, ends with its Stop or that leg, and keeps nobody in the call", {
    when() {
        endAll()
        const id = as(A, "start#Call", {calleeUserIdList: [B]}).callSessionId
        const bLeg = as(B, "answer#Call", {callSessionId: id}).callLegId
        const aLeg = as(A, "get#Call", {callSessionId: id}).call.myLegId
        const unbound = as(A, "add#ScreenLeg", {callSessionId: id})
        as(A, "bind#Connection", {callSessionId: id, callLegId: aLeg, direct: true})
        const onDirect = as(A, "add#ScreenLeg", {callSessionId: id})
        // the page moves the call to the media server first, as the browser's share does
        as(A, "bind#Connection", {callSessionId: id, callLegId: aLeg})
        as(B, "bind#Connection", {callSessionId: id, callLegId: bLeg})
        const stranger = as(C, "add#ScreenLeg", {callSessionId: id})
        const othersLeg = as(A, "add#ScreenLeg", {callSessionId: id, callLegId: bLeg})
        const first = as(A, "add#ScreenLeg", {callSessionId: id})
        const second = as(A, "add#ScreenLeg", {callSessionId: id, callLegId: aLeg})
        const bound = as(A, "bind#Connection", {callSessionId: id, callLegId: second.callLegId})
        const notHers = as(B, "bind#Connection", {callSessionId: id, callLegId: second.callLegId})
        const stage = as(A, "org.moqui.call.StageServices.change#CallStage",
            {callSessionId: id, callLegId: second.callLegId, generation: bound.generation, action: "ask"})
        const seen = as(B, "get#Call", {callSessionId: id}).call
        // Stop: the page's leave of the screen leg ends the share only, and its stage
        const stopped = as(A, "leave#Call", {callSessionId: id, callLegId: second.callLegId})
        const afterStop = session(id)
        // again, then the page leaves: the share goes with it, and the call of two ends
        const third = as(A, "add#ScreenLeg", {callSessionId: id})
        const thirdBound = as(A, "bind#Connection", {callSessionId: id, callLegId: third.callLegId})
        as(A, "org.moqui.call.StageServices.change#CallStage",
            {callSessionId: id, callLegId: third.callLegId, generation: thirdBound.generation, action: "ask"})
        const left = as(A, "leave#Call", {callSessionId: id})
        const all = legs(id)
        return {unbound, onDirect, stranger, othersLeg, first, second, bound, notHers, stage, seen, stopped, afterStop, third, left,
            all, aLeg, row: session(id)}
    },
    then({unbound, onDirect, stranger, othersLeg, first, second, bound, notHers, stage, seen, stopped, afterStop, third, left, all, aLeg,
            row}) {
        unbound.reasonCode == "notConnected"
        onDirect.reasonCode == "notRelayed"
        stranger.reasonCode == "notFound"
        othersLeg.reasonCode == "notInCall"
        first.screenOfLegId == aLeg
        second.screenOfLegId == aLeg
        all.find(l => l.callLegId == first.callLegId).statusId == "ClsLeft"
        bound.generation == 1
        bound.screenLeg == true
        bound.screenOfLegId == aLeg
        notHers.reasonCode == "notFound"
        stage.stage.callLegId == second.callLegId
        seen.participants.find(p => p.userId == A).legs.some(l => l.callLegId == second.callLegId && l.type == "screen" && l.screenOfLegId == aLeg)
        stopped.call.status == "active"
        all.find(l => l.callLegId == second.callLegId).statusId == "ClsLeft"
        afterStop.stageStateJson == null
        left.call.status == "ended"
        all.find(l => l.callLegId == third.callLegId).statusId == "ClsLeft"
        row.stageStateJson == null
    }
})

feature("each user's history has their outcome of each call, and missed calls count until seen", {
    when() {
        const missedBefore = as(C, "count#MissedCalls")
        const cMissed = as(C, "find#Calls", {outcome: "missed"})
        const aPlaced = as(A, "find#Calls", {outcome: "placed", pageSize: 3})
        const bAll = as(B, "find#Calls", {pageSize: 50})
        const marked = as(C, "mark#MissedSeen")
        const missedAfter = as(C, "count#MissedCalls")
        return {missedBefore, cMissed, aPlaced, bAll, marked, missedAfter}
    },
    then({missedBefore, cMissed, aPlaced, bAll, marked, missedAfter}) {
        missedBefore.missedCount >= 2
        cMissed.callList.every(c => c.outcome == "missed" && c.unseen && c.otherNames.includes("Calls A"))
        cMissed.callListCount == missedBefore.missedCount
        aPlaced.callList.length == 3
        aPlaced.callListCount > 3
        aPlaced.callList.every(c => c.outcome == "placed" && c.role == "caller")
        bAll.callList.some(c => c.outcome == "answered" && c.callSessionId == direct)
        bAll.callList.some(c => c.outcome == "declined")
        marked.markedCount == missedBefore.missedCount
        missedAfter.missedCount == 0
    }
})

// as a guest's page and the /call/<token> route call them: anonymous, by token and credential
function anon(name, parameters) {
    ec.user.logoutUser()
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name.includes(".") ? name : "org.moqui.call.CallServices." + name).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
// as the host's /callws calls them: internal work, the refusals answered
function internal(name, parameters) {
    let out = {}
    let thrown = ""
    try {
        out = sys(() => ec.service.sync().name(name.includes(".") ? name : "org.moqui.call.CallServices." + name).parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
let link = null
let guest = null

feature("a call link takes a guest by name into its meeting's lobby, and only someone in the call lets them in", {
    when() {
        link = as(A, "create#CallLink", {name: "Spec meeting", policy: "lobby"})
        const bad = anon("check#CallLinkToken", {token: "not-a-real-token-at-all"})
        const good = anon("check#CallLinkToken", {token: link.token})
        guest = anon("join#AsGuest", {token: link.token, displayName: "Visitor"})
        const noName = anon("join#AsGuest", {token: link.token, displayName: "  "})
        const waiting = anon("get#GuestState", {credential: guest.credential})
        const earlyBind = internal("bind#GuestConnection", {credential: guest.credential, callSessionId: guest.callSessionId, callLegId: guest.callLegId})
        ec.message.clearErrors()
        const view = as(A, "get#Call", {callSessionId: guest.callSessionId})
        const waitingParticipant = view.call.participants.find(p => p.admission == "waiting")
        const stranger = as(D, "admit#Guest", {callSessionId: guest.callSessionId, callParticipantId: waitingParticipant.callParticipantId})
        const opened = as(A, "open#CallLink", {callLinkId: link.callLinkId})
        const admitted = as(A, "admit#Guest", {callSessionId: guest.callSessionId, callParticipantId: waitingParticipant.callParticipantId})
        const inState = anon("get#GuestState", {credential: guest.credential})
        const bound = internal("bind#GuestConnection", {credential: guest.credential, callSessionId: guest.callSessionId, callLegId: guest.callLegId})
        const guestFollow = internal("org.moqui.call.StageServices.change#CallStage", {credential:guest.credential,
            callSessionId:guest.callSessionId,callLegId:guest.callLegId,generation:bound.generation,action:"take",kind:"follow"})
        const wrongCall = internal("bind#GuestConnection", {credential: guest.credential, callSessionId: direct, callLegId: guest.callLegId})
        ec.message.clearErrors()
        const links = as(A, "find#CallLinks")
        return {bad, good, noName, waiting, earlyBind, stranger, opened, admitted, inState, bound, guestFollow, wrongCall, links}
    },
    then({bad, good, noName, waiting, earlyBind, stranger, opened, admitted, inState, bound, guestFollow, wrongCall, links}) {
        link.path == "/call/" + link.token
        bad.valid == false
        good.valid == true
        good.routeContext.name == "Spec meeting"
        good.routeContext.policy == "lobby"
        guest.admission == "waiting"
        guest.credential.length >= 20
        noName.reasonCode == "noName"
        waiting.admission == "waiting"
        waiting.people.length == 0
        earlyBind.reasonCode == "notAdmitted"
        stranger.reasonCode == "notFound"
        opened.callSessionId == guest.callSessionId
        opened.call.myLegStatus == "answered"
        opened.call.participants.some(p => p.userId == A && p.role == "host")
        admitted.call.participants.some(p => p.displayName == "Visitor" && p.admission == "admitted")
        inState.admission == "admitted"
        inState.people.some(p => p.displayName == "Visitor")
        bound.generation == 1
        guestFollow.reasonCode == "notAllowed" && bound.memberScreen === false
        wrongCall.reasonCode == "notFound"
        links.linkList.some(l => l.callLinkId == link.callLinkId && l.callSessionId == guest.callSessionId)
    }
})

feature("revoking the link removes its guest, whose credential then works nowhere", {
    when() {
        const notOwner = as(B, "revoke#CallLink", {callLinkId: link.callLinkId})
        const revoked = as(A, "revoke#CallLink", {callLinkId: link.callLinkId})
        const state = anon("get#GuestState", {credential: guest.credential})
        const bind = internal("bind#GuestConnection", {credential: guest.credential, callSessionId: guest.callSessionId, callLegId: guest.callLegId})
        ec.message.clearErrors()
        const again = anon("join#AsGuest", {token: link.token, displayName: "Visitor"})
        const view = as(A, "get#Call", {callSessionId: guest.callSessionId})
        return {notOwner, revoked, state, bind, again, view}
    },
    then({notOwner, revoked, state, bind, again, view}) {
        notOwner.reasonCode == "notFound"
        revoked.revoked == true
        state.admission == "gone"
        bind.reasonCode == "notFound"
        again.reasonCode == "notFound"
        view.call.participants.some(p => p.displayName == "Visitor" && p.admission == "revoked" && !p.inCall)
        view.call.status == "active"
    }
})

feature("a link that lets guests straight in, guests who leave, and a meeting nobody is in ends", {
    when() {
        const open = as(A, "create#CallLink", {name: "Open door", policy: "link"})
        const g = anon("join#AsGuest", {token: open.token, displayName: "Walk-in"})
        const left = anon("leave#AsGuest", {credential: g.credential})
        const after = anon("get#GuestState", {credential: g.credential})
        // a guest who gives up in the lobby leaves a meeting with nobody in it: the cleanup ends it
        const lobby = as(A, "create#CallLink", {name: "Waiting room"})
        const w = anon("join#AsGuest", {token: lobby.token, displayName: "Patient"})
        anon("leave#AsGuest", {credential: w.credential})
        const before = session(w.callSessionId)
        age(SESSION, {callSessionId: w.callSessionId}, "startedDate", 300000)
        const expired = expire()
        return {g, left, after, row: session(g.callSessionId), before, expired, emptied: session(w.callSessionId)}
    },
    then({g, left, after, row, before, expired, emptied}) {
        g.admission == "admitted"
        left.left == true
        after.admission == "gone"
        row.statusId == "CssEnded"
        row.endReasonEnumId == "CerEmpty"
        before.statusId == "CssActive"
        expired.endedCount >= 1
        emptied.endReasonEnumId == "CerEmpty"
    }
})

feature("after a guest was removed the meeting's guests wait to be let in, also by a link that lets them straight in", {
    when() {
        const open = as(A, "create#CallLink", {name: "Guarded door", policy: "link"})
        const opened = as(A, "open#CallLink", {callLinkId: open.callLinkId})
        const first = anon("join#AsGuest", {token: open.token, displayName: "First"})
        const guestNamed = (name, admission) => as(A, "get#Call", {callSessionId: opened.callSessionId}).call.participants
            .find(p => p.displayName == name && p.admission == admission)
        as(A, "remove#Participant", {callSessionId: opened.callSessionId, callParticipantId: guestNamed("First", "admitted").callParticipantId})
        const page = anon("check#CallLinkToken", {token: open.token})
        const second = anon("join#AsGuest", {token: open.token, displayName: "Second"})
        as(A, "admit#Guest", {callSessionId: opened.callSessionId, callParticipantId: guestNamed("Second", "waiting").callParticipantId})
        const state = anon("get#GuestState", {credential: second.credential})
        as(A, "end#Call", {callSessionId: opened.callSessionId})
        const next = anon("join#AsGuest", {token: open.token, displayName: "Next meeting"})
        anon("leave#AsGuest", {credential: next.credential})
        return {first, page, second, state, next}
    },
    then({first, page, second, state, next}) {
        first.admission == "admitted"
        page.routeContext.policy == "lobby"
        second.admission == "waiting"
        state.admission == "admitted"
        next.admission == "admitted"
    }
})

feature("a link of a room leads into the call the room has: its guest waits there, the call keeps its host, and who leaves the room takes their guests along", {
    when() {
        const chatRoomId = roomOf(A, "Calls spec one call", [B, C])
        const link = as(B, "create#CallLink", {name: "Room link", policy: "link", chatRoomId})
        const page = () => anon("check#CallLinkToken", {token: link.token}).routeContext.policy
        const going = () => sys(() => ec.entity.find(SESSION).condition("chatRoomId", chatRoomId).condition("statusId", "!=", "CssEnded").count())
        const admission = g => anon("get#GuestState", {credential: g.credential}).admission
        const out = {idle: page()}
        const {callSessionId} = as(A, "start#Call", {chatRoomId, quiet: true})
        // nobody in the call said that it is open to who has the link: the guest waits, whatever the link's policy
        out.page = page()
        const first = anon("join#AsGuest", {token: link.token, displayName: "First visitor"})
        out.first = {same: first.callSessionId === callSessionId, admission: first.admission}
        out.link = as(B, "find#CallLinks").linkList.find(l => l.callLinkId === link.callLinkId)
        out.door = as(C, "get#RoomCalls", {chatRoomIdList: [chatRoomId]}).roomCallList.map(r => [r.callSessionId === callSessionId, r.inCount])
        out.walkedIn = as(C, "start#Call", {chatRoomId, quiet: true}).callSessionId === callSessionId
        const waiting = as(C, "get#Call", {callSessionId}).call.participants.find(p => p.admission === "waiting").callParticipantId
        // the link's owner lets their guest in from outside the call, another member only from inside
        out.outside = as(C, "admit#Guest", {callSessionId, callParticipantId: waiting}).reasonCode
        as(B, "admit#Guest", {callSessionId, callParticipantId: waiting})
        out.admitted = admission(first)
        const opened = as(B, "open#CallLink", {callLinkId: link.callLinkId})
        out.opened = {same: opened.callSessionId === callSessionId, role: opened.call.participants.find(p => p.userId === B).role}
        const second = anon("join#AsGuest", {token: link.token, displayName: "Second visitor"})
        out.second = {admission: second.admission, page: page()}
        out.going = going()
        as(B, chatService + "remove#Member", {chatRoomId})
        // after the removal's commit, on a service worker
        for (let i = 0; i < 1000 && admission(second) !== "gone"; i++) sleep(5)
        out.left = {first: admission(first), second: admission(second), status: as(A, "get#Call", {callSessionId}).call.status,
            inCall: as(A, "get#Call", {callSessionId}).call.participants.filter(p => p.inCall).map(p => p.userId)}
        // the link is a meeting of its own now
        const alone = anon("join#AsGuest", {token: link.token, displayName: "Third visitor"})
        out.alone = {admission: alone.admission, room: session(alone.callSessionId).chatRoomId, same: alone.callSessionId === callSessionId}
        anon("leave#AsGuest", {credential: alone.credential})
        as(A, "end#Call", {callSessionId})
        // a link that has to be encrypted opens no call that is not
        const sealed = as(A, "create#CallLink", {name: "Sealed", chatRoomId, requireE2ee: true})
        const plain = as(A, "start#Call", {chatRoomId, quiet: true}).callSessionId
        out.sealed = as(A, "open#CallLink", {callLinkId: sealed.callLinkId}).reasonCode
        as(A, "end#Call", {callSessionId: plain})
        return out
    },
    then({idle, page, first, link, door, walkedIn, outside, admitted, opened, second, going, left, alone, sealed}) {
        idle == "link" && page == "lobby"
        first == {same: true, admission: "waiting"}
        link.callSessionId != null && link.waitingCount == 1
        door == [[true, 1]]
        walkedIn
        outside == "notAllowed"
        admitted == "admitted"
        opened == {same: true, role: "member"}
        second == {admission: "admitted", page: "link"}
        going == 1
        left == {first: "gone", second: "gone", status: "active", inCall: [A]}
        alone == {admission: "admitted", room: null, same: false}
        sealed == "callNotEncrypted"
    }
})

feature("a guest by a room's link and one who walks in at once are in one call, and beside a direct call a link has a meeting of its own", {
    when() {
        const chatRoomId = roomOf(A, "Calls spec at once", [B])
        const link = as(A, "create#CallLink", {name: "At once", chatRoomId})
        const both = Array.from(parallel(2, (n, args) => {
            if (n) ec.user.internalLoginUser("calls.spec.b")
            const wasDisabled = ec.artifactExecution.disableAuthz()
            try {
                return (ec.service.sync().name("org.moqui.call.CallServices." + (n ? "start#Call" : "join#AsGuest")).requireNewTransaction(true)
                    .parameters(n ? {chatRoomId: args.chatRoomId, quiet: true} : {token: args.token, displayName: "Visitor"}).call() || {}).callSessionId || null
            } finally {
                if (!wasDisabled) ec.artifactExecution.enableAuthz()
            }
        }, {chatRoomId, token: link.token}, {transaction: false}))
        const calls = sys(() => ec.entity.find(SESSION).condition("chatRoomId", chatRoomId).count())
        sys(() => ec.entity.find(SESSION).condition("chatRoomId", chatRoomId).updateAll({statusId: "CssEnded"}))

        const direct = as(A, chatService + "create#Room", {roomTypeEnumId: "CrtDirect", memberUserIdList: [B]}).chatRoomId
        const directLink = as(A, "create#CallLink", {name: "Beside", chatRoomId: direct})
        const {callSessionId} = as(A, "start#Call", {chatRoomId: direct})
        const guest = anon("join#AsGuest", {token: directLink.token, displayName: "Visitor"})
        // the two people's own call is what the room has, though the link's meeting began later
        const told = as(B, "get#RoomCalls", {chatRoomIdList: [direct]}).roomCallList.map(r => r.callSessionId)
        anon("leave#AsGuest", {credential: guest.credential})
        as(A, "leave#Call", {callSessionId})
        sys(() => ec.entity.find(SESSION).condition("callLinkId", directLink.callLinkId).updateAll({statusId: "CssEnded"}))
        return {both, calls, beside: guest.callSessionId, callSessionId, told}
    },
    then({both, calls, beside, callSessionId, told}) {
        both[0] != null && both[0] == both[1]
        calls == 1
        beside != null && beside != callSessionId
        told == [callSessionId]
    }
})

feature("a call link works while its owner's account is open, and again once it is enabled", {
    when() {
        const made = as(B, "create#CallLink", {name: "Owner's link", policy: "link"})
        const guest = anon("join#AsGuest", {token: made.token, displayName: "Visitor"})
        const disabled = value => sys(() => {
            const account = ec.entity.find("moqui.security.UserAccount").condition("userId", B).one()
            account.set("disabled", value)
            account.update()
        })
        const works = () => anon("check#CallLinkToken", {token: made.token}).valid
        const admission = () => anon("get#GuestState", {credential: guest.credential}).admission
        const open = {works: works(), admission: admission()}
        disabled("Y")
        const closed = {works: works(), admission: admission()}
        disabled("N")
        const again = {works: works(), admission: admission()}
        anon("leave#AsGuest", {credential: guest.credential})
        return {open, closed, again}
    },
    then({open, closed, again}) {
        open.works == true && open.admission == "admitted"
        closed.works == false && closed.admission == "gone"
        again.works == true && again.admission == "admitted"
    }
})

// SEC-COM-05: 50 guests who joined and left kept a link's meeting full; now a place is an open guest leg, and a link
// takes calls@guest-joins-per-minute (20) joins a minute whatever the client
feature("a link's places are held by guests with an open leg, and a link takes only so many joins a minute", {
    when() {
        const open = as(A, "create#CallLink", {name: "Busy door", policy: "link"})
        const first = anon("join#AsGuest", {token: open.token, displayName: "First"})
        const linkId = open.callLinkId
        // 50 guests who joined two minutes ago and left: admitted, their legs closed
        const seeded = sys(() => {
            const legIds = []
            for (let i = 0; i < 50; i++) {
                const g = ec.entity.makeValue("moqui.call.CallGuest")
                g.setSequencedIdPrimary()
                g.setFields({callLinkId: linkId, callSessionId: first.callSessionId, displayName: "Gone " + i}, true, null, null)
                g.set("createdDate", new Date(Date.now() - 120000))
                g.create()
                const p = ec.entity.makeValue("moqui.call.CallParticipant")
                p.setSequencedIdPrimary()
                p.setFields({callSessionId: first.callSessionId, identityKindEnumId: "CikGuest", callGuestId: g.callGuestId,
                    displayName: "Gone " + i, roleEnumId: "CprGuest", admissionStatusId: "CasAdmitted"}, true, null, null)
                p.create()
                const l = ec.entity.makeValue(LEG)
                l.setSequencedIdPrimary()
                l.setFields({callSessionId: first.callSessionId, callParticipantId: p.callParticipantId, legTypeEnumId: "CltGuest",
                    statusId: "ClsLeft", offeredDate: new Date(Date.now() - 120000)}, true, null, null)
                l.create()
                legIds.push(l.callLegId)
            }
            return {legIds}
        })
        const freed = anon("join#AsGuest", {token: open.token, displayName: "Next"})
        const setLegs = status => sys(() => {
            for (const l of ec.entity.find(LEG).condition("callLegId", "in", seeded.legIds).list()) { l.set("statusId", status); l.update() }
        })
        setLegs("ClsAnswered")
        const full = anon("join#AsGuest", {token: open.token, displayName: "Too many"})
        setLegs("ClsLeft")
        sys(() => {
            // Twenty new arrivals in this minute, distinct from the closed legs above.
            for (let i = 0; i < 20; i++) {
                const guest = ec.entity.makeValue("moqui.call.CallGuest")
                guest.setSequencedIdPrimary()
                guest.setAll({callLinkId: linkId, callSessionId: first.callSessionId, displayName: "Recent " + i})
                guest.create()
            }
        })
        const rushed = anon("join#AsGuest", {token: open.token, displayName: "Rushed"})
        for (const g of [first, freed]) anon("leave#AsGuest", {credential: g.credential})
        return {first, freed, full, rushed}
    },
    then({first, freed, full, rushed}) {
        first.admission == "admitted"
        freed.admission == "admitted"
        full.reasonCode == "callFull"
        rushed.reasonCode == "tooManyJoins"
    }
})

const LEG_NODE = "calls-spec-leg-node"
feature("with cascading media nodes a leg's media is on its signaling node, and losing that node ends only its legs", {
    when() {
        nodeUp()
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: LEG_NODE, mediaAddress: "127.0.0.1:10002"}))
        const started = as(A, "start#Call", {calleeUserIdList: [B, C]})
        const id = started.callSessionId
        sys(() => {
            const s = ec.entity.find(SESSION).condition("callSessionId", id).one()
            s.set("mediaNodeId", NODE)
            s.update()
        })
        const bLeg = as(B, "answer#Call", {callSessionId: id}).callLegId
        const cLeg = as(C, "answer#Call", {callSessionId: id}).callLegId
        // off: every leg's media is on the call's node, whatever its socket's
        setConf("media-server@cascade-enabled", "false")
        const off = as(B, "bind#Connection", {callSessionId: id, callLegId: bLeg, signalingNodeId: LEG_NODE})
        setConf("media-server@cascade-enabled", "true")
        const onLegNode = as(B, "bind#Connection", {callSessionId: id, callLegId: bLeg, signalingNodeId: LEG_NODE})
        const stranger = as(D, "bind#Connection", {callSessionId: id, callLegId: bLeg, signalingNodeId: LEG_NODE})
        const noMedia = as(A, "bind#Connection", {callSessionId: id, callLegId: started.callLegId, signalingNodeId: "calls-spec-nowhere"})
        // the call's node refused B's leg node's relay: B's media goes back to the call's node, and stays there
        sys(() => call("org.moqui.call.CallServices.note#MediaEvent", {callLegId: bLeg, generation: onLegNode.generation, event: "relayRefused"}))
        const pinned = as(B, "bind#Connection", {callSessionId: id, callLegId: bLeg, signalingNodeId: LEG_NODE})
        const cOnLegNode = as(C, "bind#Connection", {callSessionId: id, callLegId: cLeg, signalingNodeId: LEG_NODE})
        // the leg node is lost: C's leg leaves with that reason; the call and the others go on
        age("moqui.call.CallMediaNode", {instanceId: LEG_NODE}, "heartbeatDate", 120000)
        const expired = expire()
        setConf("media-server@cascade-enabled", "false")
        const leg = (legId) => sys(() => ec.entity.find(LEG).condition("callLegId", legId).one())
        const out = {off, onLegNode, stranger, noMedia, pinned, cOnLegNode, expired, row: session(id), b: leg(bLeg), c: leg(cLeg)}
        as(A, "end#Call", {callSessionId: id})
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", LEG_NODE).deleteAll())
        return out
    },
    then({off, onLegNode, stranger, noMedia, pinned, cOnLegNode, expired, row, b, c}) {
        off.mediaNodeId == NODE
        off.originNodeId == NODE
        onLegNode.mediaNodeId == LEG_NODE
        onLegNode.originNodeId == NODE
        stranger.reasonCode == "notFound"
        noMedia.mediaNodeId == NODE
        pinned.mediaNodeId == NODE
        b.mediaNodePinned == "Y"
        cOnLegNode.mediaNodeId == LEG_NODE
        expired.legCount >= 1
        row.statusId == "CssActive"
        c.statusId == "ClsLeft"
        c.endReasonEnumId == "CerMediaNodeLost"
        b.statusId == "ClsAnswered"
    }
})

feature("a leg in the call gets its TURN servers with a credential of its own; nobody else does", {
    when() {
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000",
            turnUrls: "turn:127.0.0.1:3478?transport=udp,turns:127.0.0.1:5349?transport=tcp"}))
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        sys(() => {
            const s = ec.entity.find(SESSION).condition("callSessionId", started.callSessionId).one()
            s.set("mediaNodeId", NODE)
            s.update()
        })
        const mine = as(A, "get#IceServers", {callSessionId: started.callSessionId})
        const ringing = as(B, "get#IceServers", {callSessionId: started.callSessionId})
        const stranger = as(D, "get#IceServers", {callSessionId: started.callSessionId})
        // with two tabs in the call, the leg the page names, and one of theirs only
        const answered = as(B, "answer#Call", {callSessionId: started.callSessionId, tab: TABS[1]})
        const second = as(B, "join#Call", {callSessionId: started.callSessionId, tab: TABS[2]})
        const named = [answered, second, started].map(leg => as(B, "get#IceServers", {callSessionId: started.callSessionId, callLegId: leg.callLegId}))
        as(A, "end#Call", {callSessionId: started.callSessionId})
        return {started, mine, ringing, stranger, answered, second, named}
    },
    then({started, mine, ringing, stranger, answered, second, named}) {
        named[0].iceServers[0].username.endsWith(":" + answered.callLegId)
        named[1].iceServers[0].username.endsWith(":" + second.callLegId)
        named[2].iceServers.length == 0 && named[2].reasonCode == "notAdmitted"
        mine.iceServers.length == 1
        mine.iceServers[0].urls.length == 2
        mine.iceServers[0].username.endsWith(":" + started.callLegId)
        mine.iceServers[0].credential.length > 20
        ringing.iceServers.length == 0
        ringing.reasonCode == "notAdmitted"
        stranger.reasonCode == "notFound"
    }
})

feature("a new call's media goes to the edge node, whose row the edge link keeps, before a newer media node", {
    when() {
        // the edge node's row (plans/archive/Edge-Node.md §5.4), its heartbeat older than the other media node's
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: EDGE_NODE, mediaAddress: "203.0.113.5:10000",
            edgeLinked: true}))
        age("moqui.call.CallMediaNode", {instanceId: EDGE_NODE}, "heartbeatDate", 5000)
        nodeUp()
        const started = as(A, "start#Call", {calleeUserIdList: [B]})
        const row = session(started.callSessionId)
        const edgeRow = sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", EDGE_NODE).one())
        const other = sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).one())
        // a media node's own heartbeat never takes the edge row, and the link never takes another node's row
        const plainOnEdge = as(A, "register#MediaNode", {instanceId: EDGE_NODE, mediaAddress: "127.0.0.1:10009"})
        const linkOnOther = as(A, "register#MediaNode", {instanceId: NODE, mediaAddress: "203.0.113.9:10000", edgeLinked: true})
        const edgeAfter = sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", EDGE_NODE).one())
        const otherAfter = sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).one())
        as(A, "end#Call", {callSessionId: started.callSessionId})
        // unpairing removes the edge node's row
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: EDGE_NODE, edgeLinked: true, stopping: true}))
        const gone = sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", EDGE_NODE).count())
        return {started, row, edgeRow, other, gone, plainOnEdge, linkOnOther, edgeAfter, otherAfter}
    },
    then({started, row, edgeRow, other, gone, plainOnEdge, linkOnOther, edgeAfter, otherAfter}) {
        plainOnEdge.errors.includes("is not a node of this cluster")
        linkOnOther.errors.includes("is not this node's edge node")
        edgeAfter.edgeLinked == "Y"
        edgeAfter.mediaAddress == "203.0.113.5:10000"
        otherAfter.edgeLinked == "N"
        otherAfter.mediaAddress == "127.0.0.1:10000"
        started.errors == ""
        edgeRow.edgeLinked == "Y"
        other.edgeLinked == "N"
        row.mediaNodeId == EDGE_NODE
        gone == 0
    }
})
