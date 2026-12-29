// A guarded account (the framework permission GUARDED_ACCOUNT, such as a child's; docs/ai/Guarded-Accounts.md): no agent comes
// into a room it is in and one that was there is silent (find#AgentHiddenRooms); a call it joins loses its captions,
// transcript and voice agent and gets none while it is in it; and what it said, in a voice note (also one somebody forwards), a
// voicemail or a recorded call (also one merged into another), is not turned into text, whoever asks and by the waiting job
// either. The same people without the permission have all of it. Its own use of a model but by call#Model,
// embeddings and the agents' answer in the room are in crates/moqui-llm members_tests.rs, and the grant's reading in
// crates/moqui-core user/models_tests.rs. The media node is a row, so no audio goes anywhere.
// Run: ./moq test framework --spec GuardedAccount
const P = "GUARDED_SPEC_"
const CAROL = P + "CAROL"
const BOB = P + "BOB"
const SAM = P + "SAM"
const AGENT = P + "AGENT"
const NODE = "guarded-spec-node"
const STT = "guarded-spec-stt"
const CHAT = "org.moqui.chat.ChatServices."
const CALL = "org.moqui.call.CallServices."
const CAPTIONS = "org.moqui.call.CallCaptionServices."
const JOIN_AGENT = "org.moqui.call.CallAgentServices.join#AgentLeg"
const LEG = "moqui.call.CallLeg"
const RECORDING = "moqui.call.CallRecording"
const TRACK = "moqui.call.CallRecordingTrack"
const SEGMENT = "moqui.call.CallRecordingSegment"
const ATTACHMENT = "moqui.chat.ChatAttachment"
const USER_LOG = "moqui.call.CallUserLog"
const TRANSCRIPTS = "org.moqui.call.CallTranscriptServices."
const callAccess = ec.resource.script("component://framework/test/CallAccess.js")

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
    let out = {}
    let thrown = ""
    try {
        out = callAccess.invoke(name, parameters)
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const make = (entityName, fields) =>
    sys(() => {
        const row = ec.entity.makeValue(entityName)
        row.setFields(fields, true, null, null)
        row.create()
        return row
    })
const rows = (entityName, fields) => sys(() => Array.from(ec.entity.find(entityName).condition(fields).list()))
const remove = (entityName, field, ids) => sys(() => ec.entity.find(entityName).condition(field, "in", ids).deleteAll())
/** Sam is a guarded account, through a group of the spec's own, or no longer. */
function guard(yes) {
    for (const entity of ["moqui.security.UserGroupMember", "moqui.security.UserGroupPermission", "moqui.security.UserGroup"])
        remove(entity, "userGroupId", [P + "GROUP"])
    if (!yes) return
    const fromDate = new Date(Date.now() - 60000)
    make("moqui.security.UserGroup", {userGroupId: P + "GROUP", description: "Guarded spec"})
    make("moqui.security.UserGroupPermission", {userGroupId: P + "GROUP", userPermissionId: "GUARDED_ACCOUNT", fromDate})
    make("moqui.security.UserGroupMember", {userGroupId: P + "GROUP", userId: SAM, fromDate})
}
const room = (userId, roomName, memberUserIdList) =>
    as(userId, CHAT + "create#Room", {roomTypeEnumId: "CrtPrivate", roomName, memberUserIdList})
const addAgent = chatRoomId => as(CAROL, CHAT + "add#Member", {chatRoomId, userId: AGENT, roleEnumId: "agent"})
const why = chatRoomId =>
    sys(() =>
        ec.service
            .sync()
            .name(CHAT + "find#AgentHiddenRooms")
            .parameters({chatRoomIdList: [chatRoomId], forAgent: true, forRead: false})
            .call()
    ).reasonByRoom[chatRoomId] || null
const legs = (callSessionId, fields) => rows(LEG, Object.assign({callSessionId, statusId: "ClsAnswered"}, fields))
const captionRow = callSessionId => rows("moqui.call.CallCaptions", {callSessionId})[0]
/** The speech model: the fake on the built-in engine's local endpoint. */
function speech(yes) {
    remove("moqui.llm.LlmFeatureBinding", "modelId", [STT])
    remove("moqui.llm.LlmModel", "modelId", [STT])
    if (!yes) return
    remove("moqui.llm.LlmFeatureBinding", "featureId", ["transcribe"])
    make("moqui.llm.LlmModel", {modelId: STT, llmEndpointId: "local", providerModel: "fake:stt", tier: "fast"})
    make("moqui.llm.LlmFeatureBinding", {featureId: "transcribe", modelId: STT, reasoningLevel: "none"})
}
/** One second of 16 kHz mono sound, loud as speech, as a WAV. */
function wav() {
    const count = 16000
    const bytes = new Uint8Array(44 + count * 2)
    const view = new DataView(bytes.buffer)
    const text = (at, value) => {
        for (let i = 0; i < value.length; i++) bytes[at + i] = value.charCodeAt(i)
    }
    text(0, "RIFF")
    view.setUint32(4, 36 + count * 2, true)
    text(8, "WAVEfmt ")
    view.setUint32(16, 16, true)
    view.setUint16(20, 1, true)
    view.setUint16(22, 1, true)
    view.setUint32(24, 16000, true)
    view.setUint32(28, 32000, true)
    view.setUint16(32, 2, true)
    view.setUint16(34, 16, true)
    text(36, "data")
    view.setUint32(40, count * 2, true)
    for (let i = 0; i < count; i++) view.setInt16(44 + i * 2, Math.round(Math.sin((2 * Math.PI * 300 * i) / 16000) * 6000), true)
    return bytes
}
const FILES = "dbresource://moqui/guarded-spec"
const SOUND = FILES + "/guarded-spec.wav"
/** A recording of a call with Sam's track in it, one second of sound. */
function recordingOf(callRecordingId, callSessionId, leg) {
    const startedDate = new Date(Date.now() - 60000)
    const its = {callRecordingId, callParticipantId: leg.callParticipantId, callLegId: leg.callLegId}
    make(RECORDING, {
        callRecordingId,
        callSessionId,
        ownerUserId: CAROL,
        kindEnumId: "CrkPerTrack",
        statusId: "CrsStopped",
        segmentPeriod: 1,
        startedDate,
        endedDate: new Date()
    })
    make(
        TRACK,
        Object.assign({callRecordingTrackId: callRecordingId, trackKindEnumId: "CrtAudio", contentType: "audio/wav"}, its)
    )
    make(
        SEGMENT,
        Object.assign(
            {
                callRecordingSegmentId: callRecordingId,
                callRecordingTrackId: callRecordingId,
                segmentPeriod: 1,
                segmentSeq: 1,
                startOffsetMs: 0,
                durationMs: 1000,
                fromDate: startedDate,
                contentLocation: SOUND,
                contentType: "audio/wav",
                byteSize: 32044,
                processingStatusId: "CrgStored"
            },
            its
        )
    )
    return {callRecordingId}
}
/** The recordings of the spec's calls, with what was made of them. */
function removeRecordings() {
    for (const entity of ["moqui.call.CallTranscript", SEGMENT, TRACK, RECORDING])
        remove(entity, "callRecordingId", [P + "REC", P + "MERGED"])
}
/** The recording once the drain has made its transcript, which it does on a thread of its own after transcribe#Recording. */
function transcribed(recording) {
    const until = Date.now() + 10000
    let row = rows(RECORDING, recording)[0]
    while (["CrxPending", "CrxRunning"].includes(row.transcriptStatusId) && Date.now() < until) {
        sleep(20)
        row = rows(RECORDING, recording)[0]
    }
    return row
}
/** The recording's transcript job as the drain runs it once it is claimed, for Carol: the recording after it. */
function runJob(recording) {
    sys(() => {
        const row = ec.entity.find(RECORDING).condition(recording).one()
        row.setFields({transcriptStatusId: "CrxRunning", transcriptUserId: CAROL, transcriptReasonCode: null}, true, null, null)
        row.update()
    })
    as(CAROL, TRANSCRIPTS + "run#RecordingTranscript", recording)
    return rows(RECORDING, recording)[0]
}
function clean() {
    guard(false)
    speech(false)
    remove("moqui.agent.AgentDefinition", "agentId", [P + "AGENT"])
    remove("moqui.call.CallTranscript", "voicemailId", [P + "MAIL"])
    remove("moqui.call.Voicemail", "voicemailId", [P + "MAIL"])
    removeRecordings()
    const calls = sys(() => Array.from(ec.entity.find("moqui.call.CallSession").condition("startedByUserId", CAROL).list())).map(
        s => s.callSessionId
    )
    if (calls.length)
        sys(() => {
            ec.entity.find("moqui.call.CallSession").condition("callSessionId", "in", calls).updateAll({statusId: "CssEnded"})
            ec.entity
                .find(LEG)
                .condition("callSessionId", "in", calls)
                .condition("statusId", "ClsAnswered")
                .updateAll({statusId: "ClsLeft"})
        })
    const files = rows(ATTACHMENT, {fileName: "guarded-spec.wav"})
    for (const file of files) if (file.location !== SOUND) sys(() => ec.resource.getLocationReference(file.location).delete())
    const attachments = files.map(row => row.chatAttachmentId)
    if (attachments.length) {
        remove("moqui.call.CallTranscript", "chatAttachmentId", attachments)
        remove(ATTACHMENT, "chatAttachmentId", attachments)
    }
    sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll())
    sys(() => ec.resource.getLocationReference(SOUND).delete())
}

let family = null

spec({
    setupSpec() {
        for (const [userId, name] of [
            [CAROL, "Carol"],
            [BOB, "Bob"],
            [SAM, "Sam"],
            [AGENT, "Agent"]
        ]) {
            if (!rows("moqui.security.UserAccount", {userId}).length)
                make("moqui.security.UserAccount", {
                    userId,
                    username: username(userId),
                    userFullName: "Guarded spec " + name,
                    disabled: "N"
                })
            sys(() => callAccess.grant(userId))
        }
        clean()
        make("moqui.agent.AgentDefinition", {agentId: P + "AGENT", agentName: "Guarded spec agent", chatUserId: AGENT})
        sys(() => ec.resource.getLocationReference(SOUND).putBytes(wav()))
        sys(() => call(CALL + "register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
        family = room(CAROL, "Family", [BOB, SAM]).chatRoomId
    },
    cleanupSpec() {
        clean()
        ec.user.internalLoginUser("john.doe")
    }
})

feature("no agent comes into a room with a guarded account, and one that was there keeps out of it", {
    when() {
        guard(true)
        const madeWithBoth = room(CAROL, "Both", [SAM, AGENT])
        const madeByHer = room(SAM, "Mine", [AGENT])
        const parents = room(CAROL, "Parents", [BOB])
        const addedForParents = addAgent(parents.chatRoomId)
        const addedForFamily = addAgent(family)
        const before = why(parents.chatRoomId)
        const samJoins = as(CAROL, CHAT + "add#Member", {chatRoomId: parents.chatRoomId, userId: SAM})
        // a member of the room before, made an agent again now
        as(CAROL, CHAT + "set#MemberRole", {chatRoomId: parents.chatRoomId, userId: AGENT, roleEnumId: "member"})
        const roleGiven = as(CAROL, CHAT + "set#MemberRole", {chatRoomId: parents.chatRoomId, userId: AGENT, roleEnumId: "agent"})
        const withSam = why(parents.chatRoomId)
        as(CAROL, CHAT + "remove#Member", {chatRoomId: parents.chatRoomId, userId: SAM})
        return {
            madeWithBoth,
            madeByHer,
            addedForParents,
            addedForFamily,
            before,
            samJoins,
            roleGiven,
            withSam,
            after: why(parents.chatRoomId)
        }
    },
    then({madeWithBoth, madeByHer, addedForParents, addedForFamily, before, samJoins, roleGiven, withSam, after}) {
        madeWithBoth.errors.includes("account without AI")
        // whom it shares no room with it does not find, an agent too
        madeByHer.errors.includes("not found")
        addedForParents.errors == ""
        addedForFamily.errors.includes("account without AI")
        before == null
        samJoins.errors == ""
        roleGiven.errors.includes("account without AI")
        withSam == "guardedMember"
        after == null
    }
})

feature("call#Model makes no call for a guarded account and gives it no kept answer, and does for the others", {
    requires: ["llm"],
    when() {
        const unbind = () => {
            remove("moqui.llm.LlmModelAlias", "alias", ["guarded-spec"])
            remove("moqui.llm.LlmModel", "modelId", ["guarded-spec-chat"])
        }
        const ask = userId =>
            as(userId, "org.moqui.llm.ModelGatewayServices.call#Model", {
                alias: "guarded-spec",
                messages: [{role: "user", content: "Hello"}],
                idempotencyKey: "guarded-spec"
            })
        const calls = () => rows("moqui.llm.LlmCall", {userId: SAM}).length
        guard(false)
        unbind()
        make("moqui.llm.LlmModel", {modelId: "guarded-spec-chat", llmEndpointId: "local", providerModel: "fake:chat"})
        make("moqui.llm.LlmModelAlias", {alias: "guarded-spec", modelId: "guarded-spec-chat"})
        try {
            const before = ask(SAM)
            const made = calls()
            guard(true)
            return {before, sam: ask(SAM), madeSince: calls() - made, bob: ask(BOB)}
        } finally {
            as(SAM, "org.moqui.llm.ModelGatewayServices.clear#ModelGatewayCache", {})
            unbind()
        }
    },
    then({before, sam, madeSince, bob}) {
        before.errors == ""
        sam.errors.includes("MODEL_REFUSED")
        !sam.content
        madeSince == 0
        bob.errors == ""
        bob.content.includes("Hello")
    },
    cleanup() {
        guard(false)
    }
})

feature("a call a guarded account joins loses its captions, transcript and voice agent, and has none while they are in it", {
    requires: ["llm"],
    when() {
        guard(true)
        speech(true)
        const talk = room(CAROL, "Talk", [BOB]).chatRoomId
        addAgent(talk)
        const started = as(CAROL, CALL + "start#Call", {chatRoomId: talk})
        const theCall = {callSessionId: started.callSessionId}
        const id = theCall.callSessionId
        const captions = (userId, verb) => as(userId, CAPTIONS + verb, theCall)
        return withConf("calls/captions@enabled", "true", () => {
            const agentIn = as(CAROL, JOIN_AGENT, Object.assign({agentUserId: AGENT}, theCall))
            const kept = captions(CAROL, "start#CallTranscript")
            const before = {agents: legs(id, {legTypeEnumId: "CltAgent"}).length, row: captionRow(id)}
            as(CAROL, CHAT + "add#Member", {chatRoomId: talk, userId: SAM})
            const samLeg = as(SAM, CALL + "join#Call", theCall)
            const bound = as(SAM, CALL + "bind#Connection", Object.assign({callLegId: samLeg.callLegId}, theCall))
            const joined = {
                agents: legs(id, {legTypeEnumId: "CltAgent"}).length,
                row: captionRow(id),
                session: rows("moqui.call.CallSession", theCall)[0],
                people: legs(id, {legTypeEnumId: "CltWeb"}).length
            }
            const seen = captions(CAROL, "get#CaptionState")
            const refused = ["start#Captions", "start#CallTranscript", "start#CallAssist"].map(
                verb => captions(CAROL, verb).reasonCode
            )
            const bySam = captions(SAM, "start#Captions").reasonCode
            const agentAgain = as(CAROL, JOIN_AGENT, Object.assign({agentUserId: AGENT}, theCall)).reasonCode
            // a caption that comes late is not kept
            const late = sys(() =>
                call(CAPTIONS + "store#CallTranscript", {
                    callSessionId: id,
                    callLegId: samLeg.callLegId,
                    speaker: "Sam",
                    text: "Late",
                    captionsStore: true
                })
            )
            as(SAM, CALL + "leave#Call", theCall)
            const stillInRoom = as(CAROL, JOIN_AGENT, Object.assign({agentUserId: AGENT}, theCall)).reasonCode
            const again = captions(CAROL, "start#Captions")
            const summary = as(CAROL, "org.moqui.call.CallTranscriptServices.get#TranscriptDocument", {
                callSessionId: id,
                summary: true
            })
            as(CAROL, CALL + "end#Call", theCall)
            return {agentIn, kept, before, bound, joined, seen, refused, bySam, agentAgain, late, stillInRoom, again, summary}
        })
    },
    then({agentIn, kept, before, bound, joined, seen, refused, bySam, agentAgain, late, stillInRoom, again, summary}) {
        agentIn.errors == ""
        kept.errors == ""
        before.agents == 1
        before.row.captionsOn == "Y"
        before.row.transcriptOn == "Y"
        bound.errors == ""
        joined.agents == 0
        joined.row.captionsOn == "N"
        joined.row.transcriptOn == "N"
        joined.session.statusId == "CssActive"
        joined.people == 2
        seen.captions.allowed == false
        seen.reasonCode == "guardedInCall"
        refused.join() == "guardedInCall,guardedInCall,guardedInCall"
        bySam == "notAllowed"
        agentAgain == "guardedInCall"
        late.kept == false
        // they left the call, not its room
        stillInRoom == "guardedInCall"
        again.errors == ""
        again.captions.on == true
        summary.reasonCode == "guardedInCall"
    }
})

feature("what a guarded account said is not turned into text, whoever asks; the same sound is when it is nobody's of theirs", {
    requires: ["llm"],
    when() {
        guard(true)
        speech(true)
        const note = uploadedByUserId =>
            make(ATTACHMENT, {
                chatAttachmentId: P + "NOTE_" + uploadedByUserId,
                chatRoomId: family,
                location: SOUND,
                fileName: "guarded-spec.wav",
                contentType: "audio/wav",
                fileSize: 32044,
                uploadedByUserId,
                uploadedDate: new Date()
            }).chatAttachmentId
        const text = chatAttachmentId => as(CAROL, CHAT + "transcribe#VoiceNote", {chatAttachmentId})
        const samNote = note(SAM)
        const bobNote = note(BOB)
        // sent, and forwarded by Carol to a room without Sam, and on from there: the voice is still theirs
        const parents = room(CAROL, "Parents", [BOB]).chatRoomId
        const adults = room(CAROL, "Adults", [BOB]).chatRoomId
        const send = (userId, fields) => as(userId, CHAT + "send#Message", fields).eventSeq
        const forward = (toRoomId, forwardOfChatRoomId, forwardOfEventSeq) => {
            const eventSeq = send(CAROL, {chatRoomId: toRoomId, forwardOfChatRoomId, forwardOfEventSeq})
            return {eventSeq, file: rows(ATTACHMENT, {chatRoomId: toRoomId, eventSeq})[0]}
        }
        const twice = (userId, chatAttachmentId) => {
            const once = forward(parents, family, send(userId, {chatRoomId: family, chatAttachmentIdList: [chatAttachmentId]}))
            return [once, forward(adults, parents, once.eventSeq)].map(one => one.file)
        }
        const samForwarded = twice(SAM, samNote)
        const bobForwarded = twice(BOB, bobNote)
        const bobText = text(bobNote)
        const samText = text(samNote)
        const samForwardedText = samForwarded.map(file => text(file.chatAttachmentId))
        const bobForwardedText = bobForwarded.map(file => text(file.chatAttachmentId))
        // a recorded call: asked for, and by the job of a recording asked for before the grant
        const session = make("moqui.call.CallSession", {
            callSessionId: P + "CALL",
            kindEnumId: "CskGroup",
            statusId: "CssEnded",
            startedByUserId: CAROL
        }).callSessionId
        for (const [userId, roleEnumId] of [
            [CAROL, "CprHost"],
            [SAM, "CprMember"]
        ]) {
            make("moqui.call.CallParticipant", {
                callParticipantId: userId,
                callSessionId: session,
                userId,
                roleEnumId,
                admissionStatusId: "CasAdmitted"
            })
            make(LEG, {
                callLegId: userId,
                callSessionId: session,
                callParticipantId: userId,
                legTypeEnumId: "CltWeb",
                statusId: "ClsLeft",
                answeredDate: new Date(Date.now() - 60000)
            })
        }
        const recording = recordingOf(P + "REC", session, {callParticipantId: SAM, callLegId: SAM})
        // and a message left in a call Sam was in
        const mail = {voicemailId: P + "MAIL"}
        make(
            "moqui.call.Voicemail",
            Object.assign({callSessionId: session, audioLocation: SOUND, folder: "inbox", statusId: "VmsStored"}, mail)
        )
        const mailText = () =>
            withConf("voicemail@transcribe", "true", () => {
                as(CAROL, "org.moqui.call.VoicemailServices.transcribe#Voicemail", mail)
                return rows("moqui.call.CallTranscript", mail)[0]
            })
        const asked = () => as(CAROL, TRANSCRIPTS + "transcribe#Recording", recording)
        const refused = asked()
        const refusedJob = runJob(recording)
        const refusedMail = mailText()
        guard(false)
        const samAfter = text(samNote)
        const mailAfter = mailText()
        const allowed = asked()
        const job = transcribed(recording)
        return {
            samForwarded,
            bobText,
            samText,
            samForwardedText,
            bobForwardedText,
            refused,
            refusedJob,
            refusedMail,
            samAfter,
            job,
            mailAfter,
            allowed
        }
    },
    cleanup() {
        remove(LEG, "callLegId", [CAROL, SAM])
        remove("moqui.call.CallParticipant", "callParticipantId", [CAROL, SAM])
        removeRecordings()
        remove("moqui.call.CallSession", "callSessionId", [P + "CALL"])
    },
    then({
        samForwarded,
        bobText,
        samText,
        samForwardedText,
        bobForwardedText,
        refused,
        refusedJob,
        refusedMail,
        samAfter,
        job,
        mailAfter,
        allowed
    }) {
        bobText.errors == ""
        bobText.text.startsWith("Fake transcript")
        samText.reasonCode == "refused"
        samText.text == null
        samForwarded.every(file => file.uploadedByUserId === CAROL && file.firstUploadedByUserId === SAM)
        samForwardedText.map(one => one.reasonCode).join() == "refused,refused"
        bobForwardedText.every(one => one.text.startsWith("Fake transcript"))
        refused.reasonCode == "guardedInCall"
        refusedJob.transcriptStatusId == "CrxFailed"
        refusedJob.transcriptReasonCode == "refused"
        refusedMail.statusId == "CtsFailed"
        refusedMail.lastError.startsWith("refused")
        samAfter.text.startsWith("Fake transcript")
        job.transcriptStatusId == "CrxDone"
        job.transcriptTurnCount == 1
        mailAfter.statusId == "CtsDone"
        allowed.errors == ""
    }
})

feature("a call merged into another keeps who was in it: its recording gets no text and no summary", {
    requires: ["llm"],
    when() {
        guard(true)
        speech(true)
        const start = chatRoomId => as(CAROL, CALL + "start#Call", {chatRoomId}).callSessionId
        const joined = (userId, callSessionId) => as(userId, CALL + "join#Call", {callSessionId}).callLegId
        const merge = (callSessionId, otherCallSessionId) =>
            as(CAROL, "org.moqui.call.CallTransferServices.merge#Calls", {callSessionId, otherCallSessionId})
        const logOf = callSessionId => rows(USER_LOG, {callSessionId, userId: SAM})[0]
        const first = start(family)
        const samLeg = joined(SAM, first)
        const recording = recordingOf(P + "MERGED", first, rows(LEG, {callLegId: samLeg})[0])
        const second = start(room(CAROL, "Second", [BOB]).chatRoomId)
        // the second call rang for Sam before, who did not answer
        make(USER_LOG, {
            callSessionId: second,
            userId: SAM,
            roleEnumId: "CurCallee",
            outcomeEnumId: "CuoMissed",
            logDate: new Date()
        })
        const merged = merge(second, first)
        const moved = rows(LEG, {callLegId: samLeg})[0]
        const secondLog = logOf(second)
        const refused = as(CAROL, TRANSCRIPTS + "transcribe#Recording", recording)
        const refusedJob = runJob(recording)
        sys(() => ec.entity.find(RECORDING).condition(recording).updateAll({transcriptStatusId: "CrxDone"}))
        const summary = as(CAROL, TRANSCRIPTS + "get#TranscriptDocument", Object.assign({summary: true}, recording))
        guard(false)
        const job = runJob(recording)
        as(CAROL, CALL + "end#Call", {callSessionId: second})
        return {second, merged, moved, secondLog, refused, refusedJob, summary, job}
    },
    then({second, merged, moved, secondLog, refused, refusedJob, summary, job}) {
        merged.errors == ""
        merged.reasonCode == null
        moved.callSessionId == second
        secondLog.outcomeEnumId == "CuoAnswered"
        refused.reasonCode == "guardedInCall"
        refusedJob.transcriptReasonCode == "refused"
        summary.reasonCode == "guardedInCall"
        job.transcriptStatusId == "CrxDone"
    }
})
