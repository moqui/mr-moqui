// Call recording (org.moqui.call.CallRecordingServices and CallRecordings.js; plans/archive/Comms-Framework.md W5, §5.4
// "Recording", D-V5): the policy off refuses; the host records and each current leg gets the notice, logged, a late
// joiner too; under the acknowledgement policy the recording pauses until every current leg acknowledged, and a resume
// starts the next period of segments; a withdrawal pauses; only the owner and the hosts read a recording (another user
// with the same segment id gets "not found"); a recorder failure ends the recording and not the call; retention deletes
// the files and rows, the recording's transcripts too; the job fails a recording whose media node restarted since it began. The media node is simulated: its segments come in through store#RecordingSegment, as the recorder
// hands them, and its failure through note#RecorderEnd. The recorder itself is moqui-host's (it rtc::).
// Run: ./moq test framework --spec CallRecording
const A = "REC_SPEC_A"
const B = "REC_SPEC_B"
const C = "REC_SPEC_C"
const D = "REC_SPEC_D"
const AGENT = "REC_SPEC_AGENT"
const NODE = "rec-spec-node"
const EDGE_NODE = "rec-spec-edge-node"
const RECORDING = "moqui.call.CallRecording"
const CONSENT = "moqui.call.CallNoticeConsent"
const SEGMENT = "moqui.call.CallRecordingSegment"
const TRANSCRIPT = "moqui.call.CallTranscript"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// as the Calls screens' transitions call them: the services check the signed-in user's part in the call themselves
function as(userId, name, parameters) {
    ec.user.internalLoginUser(userId.startsWith("_") ? userId : userId.toLowerCase().replace(/_/g, "."))
    let out = {}
    let thrown = ""
    try {
        out = sys(() => ec.service.sync().name(name.includes(".") ? name : "org.moqui.call.CallRecordingServices." + name)
            .parameters(parameters || {}).call()) || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const STAFF = "SPEC_CREC_STAFF"
const calls = name => "org.moqui.call.CallServices." + name
function makeUser(userId) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() > 0) return
        const account = ec.entity.makeValue("moqui.security.UserAccount")
        const username = userId.toLowerCase().replace(/_/g, ".")
        account.setFields({userId, username, userFullName: "Recording " + userId.slice(-1), disabled: "N"}, true, null, null)
        account.create()
        // in a group, as staff are: who is in none is from outside and has no drive
        ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: STAFF, description: "Spec: records calls"}).createOrUpdate()
        ec.entity.makeValue("moqui.security.UserGroupMember").setAll({userGroupId: STAFF, userId, fromDate: 0}).setSequencedIdPrimary().create()
    })
}
const recording = id => sys(() => ec.entity.find(RECORDING).condition("callRecordingId", id).one())
const consents = id => sys(() => Array.from(ec.entity.find(CONSENT).condition("callRecordingId", id).list()))
const legOf = (callSessionId, userId) => sys(() => {
    const p = ec.entity.find("moqui.call.CallParticipant").condition({callSessionId, userId}).one()
    return Array.from(ec.entity.find("moqui.call.CallLeg").condition({callParticipantId: p.callParticipantId, statusId: "ClsAnswered"}).list())[0]
})
// a segment as the media node's recorder hands it over: a spooled file, then store#RecordingSegment
let spooled = 0
function storeSegment(callRecordingId, fields) {
    const dir = ec.factory.getRuntimePath() + "/tmp/call-recording/" + callRecordingId
    const path = dir + "/spec-" + (++spooled) + ".ogg"
    ec.resource.getLocationReference("file:" + path).putText("OggS a recording spec's segment")
    return sys(() => call("org.moqui.call.CallRecordingServices.store#RecordingSegment", Object.assign({callRecordingId,
        trackKind: "audio", source: "microphone", codec: "opus", contentType: "audio/ogg", segmentPeriod: 1, segmentSeq: 1,
        startOffsetMs: 0, durationMs: 1000, tempPath: path}, fields || {})))
}
function endAll() {
    sys(() => {
        for (const s of ec.entity.find("moqui.call.CallSession").condition("startedByUserId", "in", [A, B, C, D])
            .condition("statusId", "!=", "CssEnded").list()) {
            s.set("statusId", "CssEnded")
            s.update()
        }
        for (const r of ec.entity.find(RECORDING).condition("ownerUserId", "in", [A, B, C, D]).list()) {
            for (const seg of ec.entity.find(SEGMENT).condition("callRecordingId", r.callRecordingId).list()) {
                if (seg.contentLocation) ec.resource.getLocationReference(seg.contentLocation).delete()
            }
            for (const entity of [SEGMENT, "moqui.call.CallRecordingTrack", "moqui.call.CallNoticeConsentHistory", CONSENT, TRANSCRIPT]) {
                ec.entity.find(entity).condition("callRecordingId", r.callRecordingId).deleteAll()
            }
            r.delete()
        }
    })
}

spec({
    stepwise: true,
    setupSpec() {
        for (const id of [A, B, C, D]) makeUser(id)
        endAll()
        sys(() => call(calls("register#MediaNode"), {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
        setConf("calls/recording@enabled", "false")
        setConf("calls/recording@ack-required", "false")
        setConf("calls/recording@retention-days", "30")
    },
    cleanupSpec() {
        endAll()
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll())
    }
})

let callId = null
let recId = null

feature("with the policy off, even the host's start is refused", {
    when() {
        const started = as(A, calls("start#Call"), {calleeUserIdList: [B, C]})
        callId = started.callSessionId
        const joined = as(B, calls("join#Call"), {callSessionId: callId})
        return {started, joined, refused: as(A, "start#Recording", {callSessionId: callId}),
            stateOff: as(A, "get#RecordingState", {callSessionId: callId}),
            rows: sys(() => ec.entity.find(RECORDING).condition("callSessionId", callId).count())}
    },
    then({started, joined, refused, stateOff, rows}) {
        started.call.kind == "group"
        joined.call.myLegStatus == "answered"
        refused.reasonCode == "recordingOff"
        refused.errors.includes("off")
        stateOff.enabled == false
        stateOff.canRecord == false
        rows == 0
    }
})

feature("the host records: each current leg gets the notice, logged; no one else may start it with the same call", {
    when() {
        setConf("calls/recording@enabled", "true")
        const byMember = as(B, "start#Recording", {callSessionId: callId})
        const byStranger = as(D, "start#Recording", {callSessionId: callId})
        const started = as(A, "start#Recording", {callSessionId: callId})
        recId = started.callRecordingId
        const again = as(A, "start#Recording", {callSessionId: callId})
        return {byMember, byStranger, started, again, rows: consents(recId), seenByB: as(B, "get#RecordingState", {callSessionId: callId}),
            seenByA: as(A, "get#RecordingState", {callSessionId: callId}), aLeg: legOf(callId, A), bLeg: legOf(callId, B)}
    },
    then({byMember, byStranger, started, again, rows, seenByB, seenByA, aLeg, bLeg}) {
        byMember.reasonCode == "notAllowed"
        byStranger.reasonCode == "notFound"
        started.errors == ""
        started.recording.state == "recording"
        started.recording.kind == "perTrack"
        started.recording.period == 1
        again.repeated == true
        again.callRecordingId == recId
        rows.length == 2
        rows.every(r => r.noticeMethodEnumId == "CnmWeb" && r.noticeDate && r.policyRevision == "1")
        rows.find(r => r.callLegId == aLeg.callLegId).ackDate != null
        rows.find(r => r.callLegId == bLeg.callLegId).ackDate == null
        seenByB.recording.state == "recording"
        seenByB.recording.callRecordingId == recId
        !("lastError" in seenByB.recording)
        "lastError" in seenByA.recording
        seenByB.myConsent.noticed == true
        seenByB.canRecord == false
        seenByA.canRecord == true
        recording(recId).retentionUntilDate != null
    }
})

feature("a room's group call shows its recording to the room's members; a phone call there only to the people in it", {
    when() {
        const room = as(A, "org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "private", roomName: "Recording room", memberUserIdList: [B]}).chatRoomId
        const session = kindEnumId => sys(() => {
            const row = ec.entity.makeValue("moqui.call.CallSession")
            row.setSequencedIdPrimary()
            row.setFields({chatRoomId: room, kindEnumId, statusId: "CssActive", startedByUserId: A, startedDate: ec.user.nowTimestamp}, true, null, null)
            row.create()
            const person = ec.entity.makeValue("moqui.call.CallParticipant")
            person.setSequencedIdPrimary()
            person.setFields({callSessionId: row.callSessionId, userId: A, identityKindEnumId: "CikLocal", roleEnumId: "CprHost", admissionStatusId: "CasAdmitted"}, true, null, null)
            person.create()
            return row.callSessionId
        })
        const state = (userId, callSessionId) => as(userId, "get#RecordingState", {callSessionId})
        const group = session("CskGroup")
        const phone = session("CskPhone")
        const out = {inPhone: state(A, phone), memberPhone: state(B, phone), memberGroup: state(B, group), strangerGroup: state(D, group)}
        sys(() => ec.entity.find("moqui.call.CallSession").condition("callSessionId", "in", [group, phone]).updateAll({statusId: "CssEnded"}))
        return out
    },
    then({inPhone, memberPhone, memberGroup, strangerGroup}) {
        inPhone.errors == ""
        inPhone.enabled == true
        memberPhone.reasonCode == "notFound"
        memberGroup.errors == ""
        memberGroup.enabled == true
        strangerGroup.reasonCode == "notFound"
    }
})

feature("a late joiner gets the notice when its leg is bound, logged for its leg", {
    when() {
        const joined = as(C, calls("join#Call"), {callSessionId: callId})
        const before = consents(recId).length
        const bound = as(C, calls("bind#Connection"), {callSessionId: callId, callLegId: joined.callLegId})
        return {joined, bound, before, rows: consents(recId), seenByC: as(C, "get#RecordingState", {callSessionId: callId})}
    },
    then({joined, bound, before, rows, seenByC}) {
        bound.generation == 1
        before == 2
        rows.length == 3
        rows.some(r => r.callLegId == joined.callLegId && r.noticeMethodEnumId == "CnmWeb")
        seenByC.myConsent.noticed == true
        seenByC.recording.state == "recording"
    }
})

feature("the Assist presenter's call tab, bound while the call records, is no one to tell: no notice and no phone prompt", {
    when() {
        makeUser(AGENT)
        const legId = sys(() => {
            const participant = ec.entity.makeValue("moqui.call.CallParticipant")
            participant.setSequencedIdPrimary()
            participant.setFields({callSessionId: callId, userId: AGENT, roleEnumId: "CprMember", admissionStatusId: "CasAdmitted",
                identityKindEnumId: "CikLocal"}, true, null, null)
            participant.create()
            const leg = ec.entity.makeValue("moqui.call.CallLeg")
            leg.setSequencedIdPrimary()
            leg.setFields({callSessionId: callId, callParticipantId: participant.callParticipantId, legTypeEnumId: "CltBrowser",
                statusId: "ClsAnswered", mediaNodeId: NODE}, true, null, null)
            leg.create()
            return leg.callLegId
        })
        const before = consents(recId).length
        const bound = as(AGENT, calls("bind#Connection"), {callSessionId: callId, callLegId: legId})
        return {legId, bound, before, rows: consents(recId)}
    },
    then({legId, bound, before, rows}) {
        bound.errors == ""
        bound.generation == 1
        rows.length == before
        !rows.some(r => r.callLegId == legId)
    }
})

// a guest's page, signed in as no one (the /call/<token> route's transitions)
function anon(name, parameters) {
    ec.user.logoutUser()
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}

feature("a guest is told of the recording before joining, while waiting in the lobby and in the call, and reads nothing more of it", {
    when() {
        const link = as(A, calls("create#CallLink"), {name: "Recorded meeting", policy: "lobby"})
        const quiet = anon(calls("check#CallLinkToken"), {token: link.token})
        const opened = as(A, calls("open#CallLink"), {callLinkId: link.callLinkId})
        as(A, calls("bind#Connection"), {callSessionId: opened.callSessionId, callLegId: opened.callLegId})
        const started = as(A, "start#Recording", {callSessionId: opened.callSessionId})
        const before = anon(calls("check#CallLinkToken"), {token: link.token})
        const guest = anon(calls("join#AsGuest"), {token: link.token, displayName: "Visitor"})
        const waiting = anon(calls("get#GuestState"), {credential: guest.credential})
        const detail = anon("org.moqui.call.CallRecordingServices.get#RecordingState", {credential: guest.credential})
        const guestParticipant = sys(() => ec.entity.find("moqui.call.CallParticipant").condition("callSessionId", opened.callSessionId)
            .condition("identityKindEnumId", "CikGuest").one())
        as(A, calls("admit#Guest"), {callSessionId: opened.callSessionId, callParticipantId: guestParticipant.callParticipantId})
        const inside = anon("org.moqui.call.CallRecordingServices.get#RecordingState", {credential: guest.credential})
        as(A, "stop#Recording", {callSessionId: opened.callSessionId})
        const stopped = anon(calls("get#GuestState"), {credential: guest.credential})
        as(A, calls("end#Call"), {callSessionId: opened.callSessionId})
        return {quiet, started, before, guest, waiting, detail, inside, stopped}
    },
    then({quiet, started, before, guest, waiting, detail, inside, stopped}) {
        quiet.valid == true
        quiet.routeContext.recording == null
        started.errors == ""
        before.routeContext.recording.state == "recording"
        before.routeContext.recording.ackRequired == false
        Object.keys(before.routeContext.recording).sort().join() == "ackRequired,state"
        guest.admission == "waiting"
        waiting.admission == "waiting"
        waiting.recording.state == "recording"
        waiting.people.length == 0
        detail.reasonCode == "notFound"
        inside.errors == ""
        inside.recording.state == "recording"
        Object.keys(inside.recording).sort().join() == "ackRequired,kind,pauseReason,period,state"
        stopped.recording == null
    }
})

feature("under the acknowledgement policy the recording waits for every current leg, and each resume is a new period", {
    when() {
        const stopped = as(A, "stop#Recording", {callSessionId: callId})
        setConf("calls/recording@ack-required", "true")
        const started = as(A, "start#Recording", {callSessionId: callId})
        recId = started.callRecordingId
        const bAck = as(B, "ack#RecordingNotice", {callSessionId: callId})
        const cAck = as(C, "ack#RecordingNotice", {callSessionId: callId})
        const first = storeSegment(recId, {callLegId: legOf(callId, B).callLegId, segmentPeriod: 1})
        // C leaves and comes back: its new leg has not acknowledged, so the recording waits again
        as(C, calls("leave#Call"), {callSessionId: callId})
        const rejoined = as(C, calls("join#Call"), {callSessionId: callId})
        as(C, calls("bind#Connection"), {callSessionId: callId, callLegId: rejoined.callLegId})
        const held = recording(recId)
        const cAgain = as(C, "ack#RecordingNotice", {callSessionId: callId})
        const second = storeSegment(recId, {callLegId: rejoined.callLegId, segmentPeriod: 2})
        const stranger = as(D, "ack#RecordingNotice", {callSessionId: callId})
        return {stopped, started, bAck, cAck, first, held, cAgain, second, stranger, segments: sys(() =>
            Array.from(ec.entity.find(SEGMENT).condition("callRecordingId", recId).orderBy("segmentPeriod").list()))}
    },
    then({stopped, started, bAck, cAck, first, held, cAgain, second, stranger, segments}) {
        stopped.recording.state == "stopped"
        started.recording.state == "paused"
        started.recording.pauseReason == "ack"
        started.recording.period == 0
        bAck.recording.state == "paused"
        cAck.recording.state == "recording"
        cAck.recording.period == 1
        first.stored == true
        held.statusId == "CrsPaused"
        held.pauseReason == "ack"
        cAgain.recording.state == "recording"
        cAgain.recording.period == 2
        second.stored == true
        segments.map(s => s.segmentPeriod) == [1, 2]
        segments.every(s => s.processingStatusId == "CrgStored" && s.contentLocation.startsWith("dbresource://moqui/call/recording/"))
        stranger.reasonCode == "notFound"
    }
})

feature("a withdrawal pauses the recording; acknowledging again resumes it in a new period; every earlier ack and withdrawal stays as a row", {
    when() {
        const bLeg = legOf(callId, B).callLegId
        const current = () => consents(recId).find(r => r.callLegId == bLeg)
        const history = () => sys(() => Array.from(ec.entity.find("moqui.call.CallNoticeConsentHistory")
            .condition({callRecordingId: recId, callLegId: bLeg}).orderBy("withdrawnDate").orderBy("callRecordingConsentHistoryId").list()))
        const firstAck = current().ackDate
        const withdrawn = as(B, "withdraw#RecordingConsent", {callSessionId: callId})
        const row = current()
        const again = as(B, "ack#RecordingNotice", {callSessionId: callId})
        const withdrawnAgain = as(B, "withdraw#RecordingConsent", {callSessionId: callId})
        const ackedAgain = as(B, "ack#RecordingNotice", {callSessionId: callId})
        // one notice a leg and recording, held by a key with no empty part: a second row of the same key is refused
        const twin = sys(() => {
            const copy = ec.entity.makeValue(CONSENT)
            copy.setFields(current().getMap(), true, null, null)
            copy.setSequencedIdPrimary()
            try {
                ec.transaction.runRequireNew(10, "spec twin consent", () => copy.create())
                return false
            } catch (error) {
                return true
            }
        })
        ec.message.clearErrors()
        return {firstAck, withdrawn, row, again, withdrawnAgain, ackedAgain, now: current(), earlier: history(), twin, bLeg,
            seenByB: as(B, "get#RecordingState", {callSessionId: callId})}
    },
    then({firstAck, withdrawn, row, again, withdrawnAgain, ackedAgain, now, earlier, twin, bLeg, seenByB}) {
        now.noticeKey == "recording:" + recId + ":" + bLeg
        twin == true
        withdrawn.recording.state == "paused"
        withdrawn.recording.pauseReason == "withdrawn"
        row.withdrawnDate != null
        row.ackDate != null
        again.recording.state == "recording"
        again.recording.period == 3
        withdrawnAgain.recording.state == "paused"
        ackedAgain.recording.state == "recording"
        ackedAgain.recording.period == 4
        // the first ack and its withdrawal, the second ack and its withdrawal; the third ack is the current answer
        earlier.length == 2
        String(earlier[0].ackDate) == String(firstAck)
        earlier.every(r => r.ackDate != null && r.withdrawnDate != null && r.ackMethodEnumId == "CamClick")
        earlier[0].callNoticeConsentId == now.callNoticeConsentId
        now.ackDate != null
        now.withdrawnDate == null
        seenByB.myConsent.acknowledged == true
        seenByB.myConsent.withdrawn == false
    }
})

feature("a person consents again five times in ten minutes; their withdrawal is taken every time", {
    when() {
        const history = () => sys(() => ec.entity.find("moqui.call.CallNoticeConsentHistory").condition({callRecordingId: recId}))
        sys(() => history().deleteAll())
        const states = []
        let last = null
        for (let time = 0; time < 6; time++) {
            states.push(as(B, "withdraw#RecordingConsent", {callSessionId: callId}).recording.state)
            last = as(B, "ack#RecordingNotice", {callSessionId: callId})
            states.push(last.reasonCode || last.recording.state)
        }
        const held = as(B, "get#RecordingState", {callSessionId: callId}).recording
        sys(() => history().deleteAll())
        const later = as(B, "ack#RecordingNotice", {callSessionId: callId})
        return {states, held, later}
    },
    then({states, held, later}) {
        states.filter((state) => state == "paused").length == 6
        states.filter((state) => state == "recording").length == 5
        states[11] == "tooManyChanges"
        held.state == "paused" && held.pauseReason == "withdrawn"
        later.recording.state == "recording"
    }
})

feature("who is in the call with two tabs answers the notice once: an answer is of both and of one that joins later, until they left with all", {
    when() {
        const join = tab => {
            const leg = as(B, calls("join#Call"), {callSessionId: callId, tab})
            as(B, calls("bind#Connection"), {callSessionId: callId, callLegId: leg.callLegId})
            return leg
        }
        const given = consents(recId).find(r => r.callLegId == join("a3f200000001").callLegId)
        const beside = join("9b7e00000002")
        const carried = consents(recId).find(r => r.callLegId == beside.callLegId)
        const state = () => { const {recording, myConsent} = as(B, "get#RecordingState", {callSessionId: callId}); return [recording.state, recording.pauseReason, myConsent.acknowledged, myConsent.withdrawn] }
        const joined = state()
        as(B, "withdraw#RecordingConsent", {callSessionId: callId})
        const withdrawn = state()
        // the tab that joined last leaves: the withdrawal is the person's, not that tab's
        as(B, calls("leave#Call"), {callSessionId: callId, callLegId: beside.callLegId})
        const oneLeft = state()
        const third = join("c1d200000003")
        const joinedWithdrawn = state()
        as(B, "ack#RecordingNotice", {callSessionId: callId})
        const back = state()
        // out with every tab and in again: asked again
        for (const leg of [third, {callLegId: given.callLegId}]) as(B, calls("leave#Call"), {callSessionId: callId, callLegId: leg.callLegId})
        join("a3f200000001")
        const rejoined = state()
        as(B, "ack#RecordingNotice", {callSessionId: callId})
        return {given, beside, carried, joined, withdrawn, oneLeft, joinedWithdrawn, back, rejoined}
    },
    then({given, beside, carried, joined, withdrawn, oneLeft, joinedWithdrawn, back, rejoined}) {
        beside.errors == "" && !beside.repeated
        joined == ["recording", null, true, false]
        given.ackDate != null && String(carried.ackDate) == String(given.ackDate) && carried.ackMethodEnumId == given.ackMethodEnumId
        joinedWithdrawn == ["paused", "withdrawn", false, true]
        rejoined == ["paused", "ack", false, false]
        withdrawn == ["paused", "withdrawn", true, true]
        oneLeft == ["paused", "withdrawn", true, true]
        back[0] == "recording" && back[3] == false
    }
})

feature("only the owner and the call's hosts read a recording: another user with the same segment gets not found", {
    when() {
        const segmentId = sys(() => Array.from(ec.entity.find(SEGMENT).condition("callRecordingId", recId).list())[0].callRecordingSegmentId)
        const owner = as(A, "get#RecordingFile", {callRecordingSegmentId: segmentId})
        const member = as(B, "get#RecordingFile", {callRecordingSegmentId: segmentId})
        const stranger = as(D, "get#RecordingFile", {callRecordingSegmentId: segmentId})
        const ownerList = as(A, "find#Recordings", {callSessionId: callId})
        const memberList = as(B, "find#Recordings", {callSessionId: callId})
        const memberDelete = as(B, "delete#Recording", {callRecordingId: recId})
        const text = owner.location ? sys(() => ec.resource.getLocationReference(owner.location).getText()) : null
        return {owner, member, stranger, ownerList, memberList, memberDelete, text}
    },
    then({owner, member, stranger, ownerList, memberList, memberDelete, text}) {
        owner.errors == ""
        owner.contentType == "audio/ogg"
        owner.fileName.endsWith(".ogg")
        text == "OggS a recording spec's segment"
        member.reasonCode == "notFound"
        member.location == null
        stranger.reasonCode == "notFound"
        stranger.location == null
        ownerList.recordingList.some(r => r.callRecordingId == recId && r.periods.length == 2)
        memberList.recordingList.length == 0
        memberDelete.reasonCode == "notFound"
    }
})

feature("a recorder failure ends the recording and not the call; a segment after it is dropped", {
    when() {
        sys(() => call("org.moqui.call.CallRecordingServices.note#RecorderEnd", {callRecordingId: recId, outcome: "failed",
            errorText: "the recorder fell behind: its queue of 4096 frames was full"}))
        const late = storeSegment(recId, {segmentPeriod: 3})
        return {row: recording(recId), late, call: as(A, calls("get#Call"), {callSessionId: callId}),
            state: as(B, "get#RecordingState", {callSessionId: callId})}
    },
    then({row, late, call, state}) {
        row.statusId == "CrsFailed"
        row.lastError.includes("fell behind")
        row.endedDate != null
        late.stored == false
        call.call.status == "active"
        call.call.participants.filter(p => p.inCall).length == 3
        state.recording == null
    }
})

feature("the call's end stops its recording, and retention deletes the files and rows, its transcripts too", {
    when() {
        setConf("calls/recording@ack-required", "false")
        const started = as(A, "start#Recording", {callSessionId: callId})
        const kept = storeSegment(started.callRecordingId, {callLegId: legOf(callId, A).callLegId})
        as(A, calls("end#Call"), {callSessionId: callId})
        const ended = recording(started.callRecordingId)
        // a transcript of the recording (as a transcription of it would keep), and a live caption of the same call
        sys(() => {
            for (const [callTranscriptId, callRecordingId] of [["REC_SPEC_TR1", started.callRecordingId], ["REC_SPEC_TR2", null]]) {
                const row = ec.entity.makeValue(TRANSCRIPT)
                row.setFields({callTranscriptId, callSessionId: callId, callRecordingId, segment: 1, statusId: "CtsDone", text: "hello"}, true, null, null)
                row.create()
            }
        })
        const stillThere = sys(() => ec.resource.getLocationReference(kept.contentLocation).getExists())
        sys(() => {
            for (const r of ec.entity.find(RECORDING).condition("callSessionId", callId).list()) {
                r.set("retentionUntilDate", new Date(Date.now() - 60000))
                r.update()
            }
        })
        const expired = sys(() => call("org.moqui.call.CallRecordingServices.expire#Recordings", {}))
        return {started, ended, stillThere, expired, gone: !sys(() => ec.resource.getLocationReference(kept.contentLocation).getExists()),
            rows: sys(() => ec.entity.find(RECORDING).condition("callSessionId", callId).count()),
            segments: sys(() => ec.entity.find(SEGMENT).condition("callRecordingId", started.callRecordingId).count()),
            consentRows: sys(() => ec.entity.find(CONSENT).condition("callSessionId", callId).count()),
            transcripts: sys(() => Array.from(ec.entity.find(TRANSCRIPT).condition("callSessionId", callId).list()).map(t => t.callTranscriptId))}
    },
    then({started, ended, stillThere, expired, gone, rows, segments, consentRows, transcripts}) {
        started.recording.state == "recording"
        ended.statusId == "CrsStopped"
        stillThere == true
        expired.deletedCount >= 3
        gone == true
        rows == 0
        segments == 0
        consentRows == 0
        transcripts == ["REC_SPEC_TR2"]
    },
    cleanup() {
        sys(() => ec.entity.find(TRANSCRIPT).condition("callTranscriptId", "in", ["REC_SPEC_TR1", "REC_SPEC_TR2"]).deleteAll())
    }
})

// the host's personal drive quota with the bytes it holds now plus room for one spec segment (31 bytes), or none
function quotaOfA(extraBytes) {
    ec.user.internalLoginUser(A.toLowerCase().replace(/_/g, "."))
    return sys(() => {
        const driveId = call("org.moqui.resource.FileServices.ensure#PersonalDrive", {userId: A}).driveId
        const drive = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one()
        drive.set("quotaBytes", null)
        drive.update()
        const used = call("org.moqui.resource.FileServices.get#DriveUsage", {driveId}).usageList[0].usedBytes
        drive.set("quotaBytes", extraBytes == null ? null : used + extraBytes)
        drive.update()
        return {driveId, used}
    })
}

feature("recordings count toward the host's drive quota: a segment that fills it stops the recording, a start on a full drive is refused, and the same start with room records", {
    when() {
        const started = as(A, calls("start#Call"), {calleeUserIdList: [B]})
        as(B, calls("answer#Call"), {callSessionId: started.callSessionId})
        const quota = quotaOfA(40)
        const rec = as(A, "start#Recording", {callSessionId: started.callSessionId})
        const first = storeSegment(rec.callRecordingId, {callLegId: legOf(started.callSessionId, A).callLegId})
        const afterFirst = recording(rec.callRecordingId)
        const second = storeSegment(rec.callRecordingId, {callLegId: legOf(started.callSessionId, A).callLegId, segmentSeq: 2})
        const afterSecond = recording(rec.callRecordingId)
        const usage = as(A, "org.moqui.resource.FileServices.get#DriveUsage", {driveId: quota.driveId})
        const full = as(A, "start#Recording", {callSessionId: started.callSessionId})
        quotaOfA(null)
        const withRoom = as(A, "start#Recording", {callSessionId: started.callSessionId})
        as(A, calls("end#Call"), {callSessionId: started.callSessionId})
        return {rec, first, afterFirst, second, afterSecond, used: quota.used, usage, full, withRoom}
    },
    then({rec, first, afterFirst, second, afterSecond, used, usage, full, withRoom}) {
        rec.errors == ""
        first.stored == true
        afterFirst.statusId == "CrsRecording"
        second.stored == true
        afterSecond.statusId == "CrsStopped"
        afterSecond.lastError.includes("quota")
        usage.usageList[0].usedBytes == used + 62
        full.reasonCode == "quotaFull"
        withRoom.errors == ""
        withRoom.recording.state == "recording"
    }
})

feature("a recording whose media node restarted since it began has no recorder: the job fails it, and the call goes on", {
    when() {
        const started = as(A, calls("start#Call"), {calleeUserIdList: [B]})
        as(B, calls("answer#Call"), {callSessionId: started.callSessionId})
        const rec = as(A, "start#Recording", {callSessionId: started.callSessionId})
        const node = sys(() => ec.entity.find("moqui.call.CallSession").condition("callSessionId", started.callSessionId).one()).mediaNodeId
        // the node started again a minute later, and has beaten since
        sys(() => {
            const row = ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", node).one()
            row.setFields({startedDate: new Date(Date.now() + 60000), heartbeatDate: new Date()}, true, null, null)
            row.update()
        })
        sys(() => call("org.moqui.call.CallRecordingServices.expire#Recordings", {}))
        const row = recording(rec.callRecordingId)
        const callNow = as(A, calls("get#Call"), {callSessionId: started.callSessionId})
        as(A, calls("end#Call"), {callSessionId: started.callSessionId})
        return {rec, node, row, callNow}
    },
    then({rec, node, row, callNow}) {
        rec.recording.state == "recording"
        node == NODE
        row.statusId == "CrsFailed"
        row.lastError.includes("restarted")
        callNow.call.status == "active"
    }
})

feature("an edge node's recorder's segment and end come through the edge link's queue, stored from its copy, for the queue's user only", {
    when() {
        setConf("calls/recording@enabled", "true")
        const started = as(A, calls("start#Call"), {calleeUserIdList: [B]})
        as(B, calls("answer#Call"), {callSessionId: started.callSessionId})
        const rec = as(A, "start#Recording", {callSessionId: started.callSessionId})
        // the queue's copy of the item's content, as the link's receiver keeps it (plans/archive/Edge-Node.md §5.2, §5.4)
        const received = "dbresource://moqui/edge/content/in/spec-edge-node/spec-edge-item-1.r1"
        sys(() => ec.resource.getLocationReference(received).putText("OggS an edge node's segment"))
        const segment = {op: "segment", parameters: {callRecordingId: rec.callRecordingId, trackKind: "audio", source: "microphone",
            codec: "opus", contentType: "audio/ogg", segmentPeriod: 1, segmentSeq: 1, startOffsetMs: 0, durationMs: 1000}}
        const item = payload => ({queueItemId: "spec-edge-item-1", pairedNodeId: "spec-edge-node", kind: "callRecording",
            conversationKey: "callRecording:" + rec.callRecordingId, payload: JSON.stringify(payload), contentLocation: received})
        const byUser = as(A, "receive#EdgeRecording", item(segment))
        // the call's media is on another media node, not this node's edge node: refused with the same item
        const notOnEdge = as("_edge_", "receive#EdgeRecording", item(segment))
        sys(() => {
            call(calls("register#MediaNode"), {instanceId: EDGE_NODE, mediaAddress: "203.0.113.5:10000", edgeLinked: true})
            const s = ec.entity.find("moqui.call.CallSession").condition("callSessionId", started.callSessionId).one()
            s.set("mediaNodeId", EDGE_NODE)
            s.update()
        })
        const byQueue = as("_edge_", "receive#EdgeRecording", item(segment))
        const outside = as("_edge_", "receive#EdgeRecording", Object.assign(item(segment),
            {contentLocation: "dbresource://moqui/call/recording/" + rec.callRecordingId + "/elsewhere.ogg"}))
        const stored = sys(() => Array.from(ec.entity.find(SEGMENT).condition("callRecordingId", rec.callRecordingId).list()))
        const text = stored.length ? sys(() => ec.resource.getLocationReference(stored[0].contentLocation).getText()) : null
        const ended = as("_edge_", "receive#EdgeRecording", item({op: "end", callRecordingId: rec.callRecordingId,
            outcome: "failed", errorText: "the edge node's recorder fell behind"}))
        const row = recording(rec.callRecordingId)
        as(A, calls("end#Call"), {callSessionId: started.callSessionId})
        sys(() => ec.resource.getLocationReference(received).delete())
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", EDGE_NODE).deleteAll())
        return {rec, byUser, notOnEdge, byQueue, outside, stored, text, ended, row}
    },
    then({rec, byUser, notOnEdge, byQueue, outside, stored, text, ended, row}) {
        rec.recording.state == "recording"
        byUser.errors.includes("Only the edge link queue")
        notOnEdge.errors.includes("only recordings of calls whose media is on it")
        byQueue.errors == ""
        outside.errors.includes("is not the content of an item the edge link received")
        stored.length == 1
        stored[0].contentLocation.startsWith("dbresource://moqui/call/recording/" + rec.callRecordingId + "/")
        text == "OggS an edge node's segment"
        ended.errors == ""
        row.statusId == "CrsFailed"
        row.lastError.includes("fell behind")
    }
})
