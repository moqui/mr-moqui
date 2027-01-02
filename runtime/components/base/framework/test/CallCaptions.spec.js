// Call captions (org.moqui.call.CallCaptionServices and CallCaptions.js; plans/archive/Comms-Framework.md §6.4, W6): the policy
// switch, someone not in the call, an end-to-end encrypted call, turning captions on and off (their provider is the
// transcribe-live binding, else transcribe), and a fake model on the built-in engine's local endpoint answering
// transcribe-live (plans/archive/Machine-Learning.md §2.2, §2.6), and Assist in calls (§2.8): a host lets it listen and
// chooses who may ask it, and a phone leg hears Assist's own prompt. Every refusal uses the same parameters as the case
// that works. The media node's side (chunking, order, timeouts, backpressure) is crates/moqui-host
// rtc/captions_tests.rs; this spec's media node is a row, so no audio goes anywhere. Run: ./moq test framework --spec
// CallCaptions
const A = "CAPTIONS_SPEC_A"
const B = "CAPTIONS_SPEC_B"
const C = "CAPTIONS_SPEC_C"
const NODE = "captions-spec-node"
const SESSION = "moqui.call.CallSession"
const LEG = "moqui.call.CallLeg"
const MODEL = "captions-spec-whisper"
const ENDPOINT = "captions-spec-audio"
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
        out = callAccess.invoke(name, parameters)
    } catch (err) {
        thrown = String(err.message || err)
    }
    const errors = thrown + (ec.message.hasError() ? ec.message.errorsString : "")
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}
const captions = (userId, verb, parameters) => as(userId, "org.moqui.call.CallCaptionServices." + verb, parameters)
const on = (run) => withConf("calls/captions@enabled", "true", run)
function makeUser(userId) {
    sys(() => {
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", userId).count() > 0) return
        const account = ec.entity.makeValue("moqui.security.UserAccount")
        const username = userId.toLowerCase().replace(/_/g, ".")
        account.setFields({userId, username, userFullName: "Captions " + userId.slice(-1), disabled: "N"}, true, null, null)
        account.create()
    })
}
/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}
/** The user is a person from outside (EXTERNAL_USER, through a group of its own), or no longer. */
function external(userId, yes) {
    const GROUP = "CAPTIONS_SPEC_EXT"
    sys(() => {
        for (const entity of ["moqui.security.UserGroupMember", "moqui.security.UserGroupPermission", "moqui.security.UserGroup"]) {
            ec.entity.find(entity).condition("userGroupId", GROUP).deleteAll()
        }
        if (!yes) return
        const fromDate = new Date(Date.now() - 60000)
        for (const [entity, fields] of [
            ["moqui.security.UserGroup", {userGroupId: GROUP, description: "Captions spec external"}],
            ["moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "EXTERNAL_USER", fromDate}],
            ["moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate}],
        ]) {
            const row = ec.entity.makeValue(entity)
            row.setFields(fields, true, null, null)
            unruled(() => row.create())
        }
    })
}
function endAll() {
    sys(() => {
        for (const s of ec.entity.find(SESSION).condition("startedByUserId", "in", [A, B, C]).condition("statusId", "!=", "CssEnded").list()) {
            s.set("statusId", "CssEnded")
            s.update()
        }
        for (const l of ec.entity.find(LEG).condition("statusId", "in", ["ClsOffered", "ClsAnswered"]).list()) {
            const p = ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", l.callParticipantId).one()
            if ([A, B, C].includes(p?.userId)) {
                l.set("statusId", "ClsLeft")
                l.update()
            }
        }
    })
}
/** A speech provider for the policy check only: a loopback endpoint nothing here calls. */
function provider(present) {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId: "transcribe", modelId: MODEL}).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", MODEL).deleteAll()
        ec.entity.find("moqui.llm.LlmEndpoint").condition("llmEndpointId", ENDPOINT).deleteAll()
        if (!present) return
        if (ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", "transcribe").count() > 0) return
        const rows = [
            ["moqui.llm.LlmEndpoint", {llmEndpointId: ENDPOINT, protocol: "chat-completions", baseUrl: "http://127.0.0.1:9", isLocal: "Y"}],
            ["moqui.llm.LlmModel", {modelId: MODEL, llmEndpointId: ENDPOINT, providerModel: "whisper-test", tier: "fast"}],
            ["moqui.llm.LlmFeatureBinding", {featureId: "transcribe", modelId: MODEL, reasoningLevel: "none"}],
        ]
        for (const [entity, fields] of rows) {
            const row = ec.entity.makeValue(entity)
            row.setFields(fields, true, null, null)
            row.create()
        }
    })
}

/** A model of this server bound to live (the conversation is moqui-llm's and the worker's tests), or none. */
function liveModel(present) {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId: "live", modelId: "SPEC_LIVE"}).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", "SPEC_LIVE").deleteAll()
        if (!present) return
        for (const [entity, fields] of [
            ["moqui.llm.LlmModel", {modelId: "SPEC_LIVE", llmEndpointId: "local", providerModel: "fake:live", tier: "fast"}],
            ["moqui.llm.LlmFeatureBinding", {featureId: "live", modelId: "SPEC_LIVE", reasoningLevel: "none"}],
        ]) {
            const row = ec.entity.makeValue(entity)
            row.setFields(fields, true, null, null)
            row.create()
        }
    })
}

/** A WAV of `samples` of 16 kHz mono silence. */
function silentWav(samples) {
    const bytes = new Uint8Array(44 + samples * 2)
    const view = new DataView(bytes.buffer)
    const text = (at, value) => { for (let i = 0; i < value.length; i++) bytes[at + i] = value.charCodeAt(i) }
    text(0, "RIFF")
    view.setUint32(4, 36 + samples * 2, true)
    text(8, "WAVEfmt ")
    view.setUint32(16, 16, true)
    view.setUint16(20, 1, true)
    view.setUint16(22, 1, true)
    view.setUint32(24, 16000, true)
    view.setUint32(28, 32000, true)
    view.setUint16(32, 2, true)
    view.setUint16(34, 16, true)
    text(36, "data")
    view.setUint32(40, samples * 2, true)
    return bytes
}

let theCall = null

spec({
    stepwise: true,
    setupSpec() {
        for (const id of [A, B, C]) {
            makeUser(id)
            sys(() => callAccess.grant(id))
        }
        endAll()
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
        const started = as(A, "org.moqui.call.CallServices.start#Call", {calleeUserIdList: [B], idempotencyKey: "captions-spec-1"})
        as(B, "org.moqui.call.CallServices.answer#Call", {callSessionId: started.callSessionId})
        theCall = {callSessionId: started.callSessionId}
    },
    cleanupSpec() {
        provider(false)
        endAll()
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll())
    }
})

feature("with the policy off captions are refused, and the call view has no CC button", {
    when() {
        return withConf("calls/captions@enabled", "false", () => ({
            started: captions(A, "start#Captions", theCall),
            state: captions(A, "get#CaptionState", theCall),
        }))
    },
    then({started, state}) {
        started.reasonCode == "captionsOff"
        started.errors.includes("Captions are turned off")
        state.captions.allowed == false
        state.reasonCode == "captionsOff"
    }
})

feature("someone not in the call is refused with the same parameters", {
    when() {
        return on(() => ({
            started: captions(C, "start#Captions", theCall),
            stopped: captions(C, "stop#Captions", theCall),
            state: captions(C, "get#CaptionState", theCall),
        }))
    },
    then({started, stopped, state}) {
        started.reasonCode == "notFound"
        stopped.reasonCode == "notFound"
        state.reasonCode == "notFound"
        state.captions.allowed == false
    }
})

feature("an end-to-end encrypted call refuses captions", {
    when() {
        sys(() => {
            const row = ec.entity.find(SESSION).condition("callSessionId", theCall.callSessionId).one()
            row.set("encryptionMode", "e2ee-sframe")
            row.update()
        })
        const out = on(() => ({started: captions(A, "start#Captions", theCall), state: captions(A, "get#CaptionState", theCall)}))
        sys(() => {
            const row = ec.entity.find(SESSION).condition("callSessionId", theCall.callSessionId).one()
            row.set("encryptionMode", "dtls-srtp")
            row.update()
        })
        return out
    },
    then({started, state}) {
        started.reasonCode == "encrypted"
        started.errors.includes("end-to-end encrypted")
        state.captions.allowed == false
        state.reasonCode == "encrypted"
    }
})

feature("someone in the call turns captions on and someone else turns them off", {
    requires: ["llm"],
    when() {
        provider(true)
        return on(() => {
            const notices = () => sys(() => Array.from(ec.entity.find("moqui.call.CallCaptionsNotice")
                .condition("callSessionId", theCall.callSessionId).list()))
            const started = captions(A, "start#Captions", theCall)
            const atStart = notices()
            const again = captions(A, "start#Captions", theCall)
            const afterAgain = notices()
            // C is added and answers: the leg bound while captions are on gets the notice, logged for its leg
            as(A, "org.moqui.call.CallTransferServices.add#CallParticipant", {callSessionId: theCall.callSessionId, userId: C})
            as(C, "org.moqui.call.CallServices.answer#Call", theCall)
            const cLeg = sys(() => {
                const p = ec.entity.find("moqui.call.CallParticipant").condition({callSessionId: theCall.callSessionId, userId: C}).one()
                return Array.from(ec.entity.find(LEG).condition({callParticipantId: p.callParticipantId, statusId: "ClsAnswered"}).list())[0]
            })
            const bound = as(C, "org.moqui.call.CallServices.bind#Connection", {callSessionId: theCall.callSessionId, callLegId: cLeg.callLegId})
            const afterJoin = notices()
            const seenByB = captions(B, "get#CaptionState", theCall)
            // C as a person from outside: reads them while they are on, and turns none on
            external(C, true)
            const outsideOn = captions(C, "get#CaptionState", theCall)
            const stopped = captions(B, "stop#Captions", theCall)
            const stoppedAgain = captions(B, "stop#Captions", theCall)
            const outsideOff = captions(C, "get#CaptionState", theCall)
            const outsideStart = captions(C, "start#Captions", theCall)
            external(C, false)
            const row = sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", theCall.callSessionId).one())
            return {started, atStart, again, afterAgain, cLeg, bound, afterJoin, seenByB, stopped, stoppedAgain, row, outsideOn, outsideOff, outsideStart}
        })
    },
    then({started, atStart, again, afterAgain, cLeg, bound, afterJoin, seenByB, stopped, stoppedAgain, row, outsideOn, outsideOff, outsideStart}) {
        atStart.length == 2
        atStart.every(n => n.noticeMethodEnumId == "CnmWeb" && n.noticeDate != null && n.providerLabel != null)
        afterAgain.length == 2
        bound.errors == ""
        afterJoin.length == 3
        afterJoin.some(n => n.callLegId == cLeg.callLegId)
        started.errors == ""
        started.captions.on == true
        started.repeated == false
        again.repeated == true
        seenByB.captions.allowed == true
        seenByB.captions.on == true
        seenByB.captions.startedByUserId == A
        stopped.errors == ""
        stopped.captions.on == false
        stoppedAgain.repeated == true
        row.captionsOn == "N"
        row.startedByUserId == A
        row.stoppedByUserId == B
        outsideOn.captions.on == true
        outsideOn.captions.allowed == false
        outsideOff.captions.allowed == false
        outsideStart.reasonCode == "notAllowed"
    }
})

feature("a kept caption goes after calls/captions@retention-days, and a recording's transcript stays", {
    when() {
        const transcript = (fields) => sys(() => {
            const row = ec.entity.makeValue("moqui.call.CallTranscript")
            row.setFields(Object.assign({callSessionId: theCall.callSessionId, statusId: "CtsDone"}, fields), true, null, null)
            row.setSequencedIdPrimary()
            row.set("createdDate", fields.createdDate)
            row.create()
            return row.callTranscriptId
        })
        const old = new Date(Date.now() - 31 * 86400000)
        const ids = {
            oldCaption: transcript({text: "old caption", createdDate: old}),
            newCaption: transcript({text: "new caption", createdDate: new Date()}),
            recording: transcript({text: "a recording's", callRecordingId: "CAPTIONS_SPEC_REC", createdDate: old}),
        }
        sys(() => ec.service.sync().name("org.moqui.call.CallRecordingServices.expire#Recordings").call())
        const kept = sys(() => Array.from(ec.entity.find("moqui.call.CallTranscript")
            .condition("callTranscriptId", "in", Object.values(ids)).list()).map(r => r.callTranscriptId))
        sys(() => ec.entity.find("moqui.call.CallTranscript").condition("callTranscriptId", "in", Object.values(ids)).deleteAll())
        return {ids, kept}
    },
    then({ids, kept}) {
        !kept.includes(ids.oldCaption)
        kept.includes(ids.newCaption)
        kept.includes(ids.recording)
    }
})

feature("transcribe#Audio answers a reason, not a failure, when there is no audio", {
    when() {
        return sys(() => ec.service.sync().name("org.moqui.call.SpeechServices.transcribe#Audio")
            .parameters({mediaType: "audio/wav", audio: ""}).call()) || {}
    },
    then(out) {
        out.reasonCode == "invalid"
        out.errorText.includes("audioLocation or audio")
    }
})

feature("transcribe#Audio refuses a file over the assist's most audio by its size", {
    when() {
        const ref = ec.resource.getLocationReference("dbresource://captions-spec/long.wav")
        try {
            return withConf("llm-facade/assist@max-audio-bytes", "100", () => sys(() => {
                ref.putBytes(new Uint8Array(200))
                return ec.service.sync().name("org.moqui.call.SpeechServices.transcribe#Audio")
                    .parameters({mediaType: "audio/wav", audioLocation: ref.getLocation()}).call()
            })) || {}
        } finally { sys(() => ref.delete()) }
    },
    then(out) {
        out.reasonCode == "tooLarge"
        out.errorText.includes("max-audio-bytes")
    }
})

feature("a fake model on the built-in engine's local endpoint transcribes for captions through transcribe-live", {
    requires: ["llm"],
    when() {
        const LOCAL_MODEL = "captions-spec-local-stt"
        const remove = () => sys(() => {
            ec.entity.find("moqui.llm.LlmFeatureBinding").condition({featureId: "transcribe-live", modelId: LOCAL_MODEL}).deleteAll()
            ec.entity.find("moqui.llm.LlmModel").condition("modelId", LOCAL_MODEL).deleteAll()
        })
        remove()
        sys(() => {
            for (const [entity, fields] of [
                ["moqui.llm.LlmModel", {modelId: LOCAL_MODEL, llmEndpointId: "local", providerModel: "fake:stt",
                    apiConfigJson: JSON.stringify({text: "Hello from the fake engine"})}],
                ["moqui.llm.LlmFeatureBinding", {featureId: "transcribe-live", modelId: LOCAL_MODEL, reasoningLevel: "none"}],
            ]) {
                const row = ec.entity.makeValue(entity)
                row.setFields(fields, true, null, null)
                row.create()
            }
        })
        try {
            const speech = (parameters) => sys(() => ec.service.sync().name("org.moqui.call.SpeechServices." + parameters.verb)
                .parameters(parameters.with).call()) || {}
            const live = speech({verb: "get#SpeechProvider", with: {feature: "transcribe-live"}})
            const audio = StringUtilities.base64Encode(silentWav(1600))
            const heard = speech({verb: "transcribe#Audio", with: {mediaType: "audio/wav", audio, feature: "transcribe-live",
                purpose: "captions:spec"}})
            const webm = speech({verb: "transcribe#Audio", with: {mediaType: "audio/webm",
                audio: StringUtilities.base64Encode("not audio"), feature: "transcribe-live"}})
            return {live, heard, webm}
        } finally {
            remove()
        }
    },
    then({live, heard, webm}) {
        live.available == true
        live.local == true
        live.providerLabel == "local (fake:stt)"
        heard.text == "Hello from the fake engine"
        webm.reasonCode == "invalid"
        webm.errorText.includes("WAV or Ogg")
    }
})

// Assist in calls (plans/archive/Machine-Learning.md §2.8, D39): only a host lets Assist listen, in a call with a chat room and a
// voice (calls/agent@url); captions come on with it and their state says Assist listens; Assist's chat user joins the
// room as an agent and its voice is an agent leg; a host switches a signed-in member on as a director, never a guest or
// a host; turning Assist off leaves the captions on, and turning the captions off turns Assist off. What a director says
// (hear#CallAssist) is moqui-llm call_assist_tests.rs; the media node's side is moqui-host rtc/captions_tests.rs.
feature("a host lets Assist listen and chooses the members who may ask it, never a guest", {
    requires: ["llm"],
    when() {
        provider(true)
        const id = theCall.callSessionId
        const row = () => sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", id).one())
        const participant = (userId) => sys(() => ec.entity.find("moqui.call.CallParticipant").condition({callSessionId: id, userId}).one())
        const agentLegs = () => sys(() => Array.from(ec.entity.find(LEG).condition({callSessionId: id, legTypeEnumId: "CltAgent", statusId: "ClsAnswered"}).list()))
        return on(() => withConf("calls/agent@url", "local:", () => {
            // this call's room is the direct room of A and B, which takes no other member: Assist cannot answer there
            const noRoom = captions(A, "start#CallAssist", theCall)
            // a room Assist can join: where it answers and asks for approvals
            ec.user.internalLoginUser("captions.spec.a")
            const room = sys(() => ec.service.sync().name("org.moqui.chat.ChatServices.create#Room")
                .parameters({roomTypeEnumId: "CrtPrivate", roomName: "Captions spec", memberUserIdList: [B, C]}).call()).chatRoomId
            ec.message.clearErrors()
            sys(() => {
                const session = ec.entity.find(SESSION).condition("callSessionId", id).one()
                session.set("chatRoomId", room)
                session.update()
            })
            const byMember = captions(B, "start#CallAssist", theCall)
            const noVoice = withConf("calls/agent@url", "", () => captions(A, "start#CallAssist", theCall))
            const started = captions(A, "start#CallAssist", theCall)
            const again = captions(A, "start#CallAssist", theCall)
            const seenByB = captions(B, "get#CaptionState", theCall)
            const seenByA = captions(A, "get#CaptionState", theCall)
            const member = sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: "_AGENT_ASSIST_"}).one())
            const legs = agentLegs()
            const switchedByMember = captions(B, "set#CallAssistDirector", {callSessionId: id, callParticipantId: participant(C).callParticipantId, director: true})
            const switched = captions(A, "set#CallAssistDirector", {callSessionId: id, callParticipantId: participant(C).callParticipantId, director: true})
            const view = as(A, "org.moqui.call.CallServices.get#Call", theCall)
            const host = captions(A, "set#CallAssistDirector", {callSessionId: id, callParticipantId: participant(A).callParticipantId, director: true})
            // a guest admitted to the call, as a guest link makes one
            const guestId = sys(() => {
                const guest = ec.entity.makeValue("moqui.call.CallParticipant")
                guest.setSequencedIdPrimary()
                guest.setFields({callSessionId: id, identityKindEnumId: "CikGuest", displayName: "A guest", roleEnumId: "CprGuest",
                    admissionStatusId: "CasAdmitted"}, true, null, null)
                guest.create()
                return guest.callParticipantId
            })
            const guest = captions(A, "set#CallAssistDirector", {callSessionId: id, callParticipantId: guestId, director: true})
            const stoppedByMember = captions(B, "stop#CallAssist", theCall)
            const stopped = captions(A, "stop#CallAssist", theCall)
            const afterStop = {row: row(), legs: agentLegs(),
                member: sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: "_AGENT_ASSIST_"}).one())}
            const restarted = captions(A, "start#CallAssist", theCall)
            const captionsOff = captions(B, "stop#Captions", theCall)
            const afterCaptionsOff = {row: row(), legs: agentLegs()}
            // talking: with a model here bound to live and the built-in worker alone, and off with Assist
            const talk = {callSessionId: id, live: true}
            const noLive = captions(A, "start#CallAssist", talk)
            liveModel(true)
            const live = {}
            try {
                live.elsewhere = withConf("calls/agent@url", "ws://127.0.0.1:9", () => captions(A, "start#CallAssist", talk))
                live.offered = captions(A, "get#CaptionState", theCall)
                live.started = captions(A, "start#CallAssist", talk)
                live.row = row()
                live.stopped = captions(A, "stop#CallAssist", theCall)
                live.after = row()
                captions(A, "stop#Captions", theCall)
            } finally { liveModel(false) }
            sys(() => ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", guestId).deleteAll())
            return {noRoom, byMember, noVoice, started, again, seenByA, seenByB, member, legs, switchedByMember, switched, view,
                host, guest, stoppedByMember, stopped, afterStop, restarted, captionsOff, afterCaptionsOff, noLive, live}
        }))
    },
    then({noRoom, byMember, noVoice, started, again, seenByA, seenByB, member, legs, switchedByMember, switched, view, host, guest,
          stoppedByMember, stopped, afterStop, restarted, captionsOff, afterCaptionsOff, noLive, live}) {
        noLive.reasonCode == "noLive"
        live.elsewhere.reasonCode == "noLive"
        live.offered.captions.assistLiveAllowed == true
        live.started.errors == ""
        live.started.captions.assistLive == true
        live.row.assistLive == "Y"
        live.stopped.captions.assistLive == false
        live.after.assistLive == "N"
        started.captions.assistLive == false
        noRoom.reasonCode == "noRoom"
        byMember.reasonCode == "notAllowed"
        noVoice.reasonCode == "noVoice"
        started.errors == ""
        started.captions.on == true
        started.captions.assist == true
        again.repeated == true
        seenByA.captions.assistAllowed == true
        seenByB.captions.assistAllowed == false
        seenByB.captions.assist == true
        member.roleEnumId == "CmrAgent"
        legs.length == 1
        switchedByMember.reasonCode == "notAllowed"
        switched.errors == ""
        switched.assistDirector == true
        view.call.participants.find(p => p.userId === C).assistDirector == true
        view.call.participants.find(p => p.userId === B).assistDirector == false
        host.reasonCode == "notAllowed"
        guest.reasonCode == "notAllowed"
        stoppedByMember.reasonCode == "notAllowed"
        stopped.captions.assist == false
        stopped.captions.on == true
        afterStop.row.assistOn == "N"
        afterStop.legs.length == 0
        afterStop.member.leftDate != null
        restarted.captions.assist == true
        captionsOff.captions.on == false
        afterCaptionsOff.row.assistOn == "N"
        afterCaptionsOff.legs.length == 0
    }
})

// Assist looks at a shared screen (docs/ai/Assist.md, A shared screen): a host lets it, while Assist listens; the share on the stage
// says so to every leg, only its sharer turns it off, and it goes with Assist. What the tool checks of it and the picture's way
// are moqui-llm call_look_tests.rs; the sharer's page is webroot WebrootCallLook.spec.js.
feature("a host lets Assist look at shared screens, and the one who shares turns it off for their share", {
    requires: ["llm"],
    when() {
        provider(true)
        const id = theCall.callSessionId
        // the share on the stage is told after the commit, on a service worker
        const look = (userId, on) => {
            const out = captions(userId, "set#CallAssistLook", {callSessionId: id, look: on})
            ec.factory.waitWorkerPoolEmpty()
            return out
        }
        const stage = () => as(B, "org.moqui.call.CallServices.get#Call", theCall).call.stage
        return on(() => withConf("calls/agent@url", "local:", () => {
            const bind = (userId) => {
                const callLegId = as(userId, "org.moqui.call.CallServices.get#Call", theCall).call.myLegId
                return {callSessionId: id, callLegId, generation: as(userId, "org.moqui.call.CallServices.bind#Connection", {callSessionId: id, callLegId}).generation}
            }
            const legA = bind(A), legB = bind(B)
            const act = (userId, leg, action, extra) => as(userId, "org.moqui.call.StageServices.change#CallStage", Object.assign({action}, leg, extra))
            const early = look(A, true)
            captions(A, "start#CallAssist", theCall)
            act(B, legB, "ask")
            const before = stage().assistLook
            const byMember = look(B, true)
            const allowed = look(A, true)
            const shown = stage().assistLook
            // each for what they share themselves: the host's no is no no for Bob's share
            const byHost = act(A, legA, "assistLook", {mode: "off"})
            act(A, legA, "assistLook", {mode: "on"})
            const refused = act(B, legB, "assistLook", {mode: "off"})
            look(A, false)
            const stopped = stage().assistLook
            look(A, true)
            const again = stage().assistLook
            // his page is loaded again, which ends the share, and shares anew: his no is the server's to keep
            const reloaded = bind(B)
            const ended = stage().kind
            const shared = act(B, reloaded, "ask").stage.assistLook
            const changed = act(B, reloaded, "assistLook", {mode: "on"}).stage.assistLook
            // a look that came, and one that did not
            const ask = (runId) => sys(() => call("org.moqui.call.CallCaptionServices.ask#AssistLook", {callSessionId: id, callLegId: legB.callLegId,
                runId, requestId: "look:x", askedByUserId: A}))
            ask("LOOK_SPEC_1")
            ask("LOOK_SPEC_2")
            sys(() => call("org.moqui.call.CallCaptionServices.note#AssistLooked", {callSessionId: id, runId: "LOOK_SPEC_1"}))
            const looks = Array.from(captions(C, "get#CaptionState", theCall).assistLooks || [])
            captions(A, "stop#CallAssist", theCall)
            ec.factory.waitWorkerPoolEmpty()
            const after = {stage: stage().assistLook, looks: Array.from(captions(C, "get#CaptionState", theCall).assistLooks || []), row: sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", id).one())}
            act(B, reloaded, "stop")
            captions(A, "stop#Captions", theCall)
            sys(() => ec.entity.find("moqui.call.CallAssistLook").condition("callSessionId", id).deleteAll())
            return {early, before, byMember, allowed, shown, byHost, refused, stopped, again, ended, shared, changed, looks, after, legB}
        }))
    },
    then({early, before, byMember, allowed, shown, byHost, refused, stopped, again, ended, shared, changed, looks, after, legB}) {
        early.reasonCode == "notListening"
        before == null
        byMember.reasonCode == "notAllowed"
        allowed.captions.assistLook == true
        shown == "on"
        byHost.stage.assistLook == "on"
        refused.stage.assistLook == "off"
        stopped == null
        again == "off"
        ended == null
        shared == "off"
        changed == "on"
        looks.length == 1
        looks[0].leg == legB.callLegId
        looks[0].of == "Captions B"
        looks[0].by == "Captions A"
        Number(looks[0].at) > 0
        after.stage == null
        after.row.assistLookOn == "N"
        after.looks.length == 1
    }
})

feature("a host lets Assist watch while it talks, and each person refuses it for themselves", {
    requires: ["llm"],
    when() {
        provider(true)
        const id = theCall.callSessionId
        const watch = (userId, on) => captions(userId, "set#CallAssistWatch", {callSessionId: id, watch: on})
        const allow = (userId, on) => captions(userId, "allow#CallAssistWatch", {callSessionId: id, allow: on})
        const row = () => sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", id).one())
        const person = (userId) => sys(() => ec.entity.find("moqui.call.CallParticipant").condition({callSessionId: id, userId}).one())
        return on(() => withConf("calls/agent@url", "local:", () => {
            const early = watch(A, true)
            captions(A, "start#CallAssist", theCall)
            const silent = watch(A, true)
            // as with a model that talks and sees, which this spec has none of
            sys(() => { const it = row(); it.setFields({assistLive: "Y", assistWatchOn: "Y"}, true, null, null); it.update() })
            const shown = captions(C, "get#CaptionState", theCall)
            const refused = allow(B, false)
            const kept = [person(B).assistWatchOff, person(A).assistWatchOff]
            const own = captions(B, "get#CaptionState", theCall).myAssistWatch
            const byMember = watch(B, false)
            const outside = allow("john.doe", false)
            const again = allow(B, true)
            const stopped = watch(A, false)
            sys(() => { const it = row(); it.set("assistWatchOn", "Y"); it.update() })
            captions(A, "stop#CallAssist", theCall)
            ec.factory.waitWorkerPoolEmpty()
            const after = row().assistWatchOn
            captions(A, "stop#Captions", theCall)
            return {early, silent, shown, refused, kept, own, byMember, outside, again, back: person(B).assistWatchOff, stopped, after}
        }))
    },
    then({early, silent, shown, refused, kept, own, byMember, outside, again, back, stopped, after}) {
        early.reasonCode == "notListening"
        silent.reasonCode == "noSight"
        shown.captions.assistWatch == true
        shown.myAssistWatch == true
        refused.allowed == false
        kept == ["Y", null]
        own == false
        byMember.reasonCode == "notAllowed"
        outside.reasonCode == "notFound"
        again.allowed == true
        back == null
        stopped.captions.assistWatch == false
        after == "N"
    }
})

// Assist's leg is its life in the call: when the leg leaves (its worker gone, a host's removal) Assist is off and the
// membership it added is taken back; a row left saying it is on with a leg gone is joined again, not "repeated". Assist
// coming on while captions are on tells every leg again (a notice logged with assist Y), and Assist's own participant
// is never a director.
feature("Assist goes off with its leg, starts again with a new one, and tells the legs when it comes on", {
    requires: ["llm"],
    when() {
        provider(true)
        const id = theCall.callSessionId
        const row = () => sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", id).one())
        const room = sys(() => ec.entity.find(SESSION).condition("callSessionId", id).one()).chatRoomId
        const member = () => sys(() => ec.entity.find("moqui.chat.ChatRoomMember").condition({chatRoomId: room, userId: "_AGENT_ASSIST_"}).one())
        const legOf = (userId) => sys(() => Array.from(ec.entity.find(LEG).condition({callSessionId: id, statusId: "ClsAnswered"}).list())
            .find((leg) => ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", leg.callParticipantId).one()?.userId === userId))
        const assistNotices = (callLegId) => sys(() => ec.entity.find("moqui.call.CallCaptionsNotice")
            .condition({callSessionId: id, callLegId, assist: "Y"}).count())
        return on(() => withConf("calls/agent@url", "local:", () => {
            // captions first, then Assist: the legs are told again
            const captionsOn = captions(A, "start#Captions", theCall)
            const beforeAssist = assistNotices(legOf(A).callLegId)
            const started = captions(A, "start#CallAssist", theCall)
            const afterAssist = assistNotices(legOf(A).callLegId)
            const agentParticipant = sys(() => ec.entity.find("moqui.call.CallParticipant").condition({callSessionId: id, userId: "_AGENT_ASSIST_"}).one())
            const agentDirector = captions(A, "set#CallAssistDirector", {callSessionId: id, callParticipantId: agentParticipant.callParticipantId, director: true})
            // its worker goes: the media node leaves its leg
            const firstLeg = row().assistLegId
            sys(() => ec.service.sync().name("org.moqui.call.CallAgentServices.leave#AgentLeg").parameters({callLegId: firstLeg}).call())
            ec.message.clearErrors()
            const afterLeave = {row: row(), member: member(), state: captions(B, "get#CaptionState", theCall)}
            // started again; then its leg is gone with the row not told (a stale row)
            const restarted = captions(A, "start#CallAssist", theCall)
            const secondLeg = row().assistLegId
            sys(() => {
                const leg = ec.entity.find(LEG).condition("callLegId", secondLeg).one()
                leg.set("statusId", "ClsLeft")
                leg.update()
            })
            const rejoined = captions(A, "start#CallAssist", theCall)
            const afterRejoin = row()
            const captionsOff = captions(A, "stop#Captions", theCall)
            return {captionsOn, beforeAssist, started, afterAssist, agentDirector, firstLeg, afterLeave, restarted, secondLeg,
                rejoined, afterRejoin, captionsOff, memberAfter: member()}
        }))
    },
    then({captionsOn, beforeAssist, started, afterAssist, agentDirector, firstLeg, afterLeave, restarted, secondLeg, rejoined,
          afterRejoin, captionsOff, memberAfter}) {
        captionsOn.errors == ""
        started.errors == ""
        afterAssist == beforeAssist + 1
        agentDirector.reasonCode == "notAllowed"
        firstLeg != null
        afterLeave.row.assistOn == "N"
        afterLeave.row.assistLegId == null
        afterLeave.row.captionsOn == "Y"
        afterLeave.member.leftDate != null
        afterLeave.state.captions.assist == false
        restarted.repeated == false
        secondLeg != firstLeg
        rejoined.errors == ""
        rejoined.repeated == false
        afterRejoin.assistOn == "Y"
        afterRejoin.assistLegId != secondLeg
        captionsOff.captions.on == false
        memberAfter.leftDate != null
    }
})

// A phone leg's own notice that Assist listens (§2.8): Assist coming on with the captions plays the captions' prompt
// then Assist's; Assist coming on while captions are on plays Assist's alone, and so does each time it comes on again
// in the same captions (off, on, off, on: a notice for each start, by its assistStartedDate); a phone that joins while
// Assist listens hears both. Each notice logs the prompts the phone was played; a browser's leg has none. The "Yes?"
// windows (CallAssistNamed) go with Assist off, a leg's with its leaving, and any left with the hourly expiry.
feature("a phone leg hears Assist's own prompt each time Assist starts and when it joins while Assist listens", {
    requires: ["llm"],
    when() {
        provider(true)
        const id = theCall.callSessionId
        const phoneLeg = (n) => sys(() => {
            const participant = ec.entity.makeValue("moqui.call.CallParticipant")
            participant.setFields({callParticipantId: "CAPTIONS_SPEC_PHONE" + n, callSessionId: id, roleEnumId: "CprMember",
                admissionStatusId: "CasAdmitted", displayName: "+1 555 010" + n}, true, null, null)
            participant.create()
            const leg = ec.entity.makeValue(LEG)
            leg.setFields({callLegId: "CAPTIONS_SPEC_PHONE_LEG" + n, callSessionId: id, callParticipantId: participant.callParticipantId,
                legTypeEnumId: "CltPstn", statusId: "ClsAnswered", answeredDate: ec.user.nowTimestamp}, true, null, null)
            leg.create()
            return leg.callLegId
        })
        const notices = (callLegId) => sys(() => Array.from(ec.entity.find("moqui.call.CallCaptionsNotice")
            .condition({callSessionId: id, callLegId}).orderBy("noticeDate").orderBy("callCaptionsNoticeId").list()))
        const prompts = (callLegId) => notices(callLegId).map((n) => n.phonePrompts)
        const NAMED = "moqui.call.CallAssistNamed"
        const open = (callLegId, untilMs) => sys(() => {
            const row = ec.entity.makeValue(NAMED)
            row.setFields({callSessionId: id, callLegId, untilDate: untilMs}, true, null, null)
            row.createOrUpdate()
        })
        const windows = () => sys(() => Array.from(ec.entity.find(NAMED).condition("callSessionId", id).list()).map((w) => w.callLegId).sort())
        const legOf = (userId) => sys(() => Array.from(ec.entity.find(LEG).condition({callSessionId: id, statusId: "ClsAnswered"}).list())
            .find((leg) => ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", leg.callParticipantId).one()?.userId === userId))
        return on(() => withConf("calls/agent@url", "local:", () => {
            const first = phoneLeg(1)
            // Assist with the captions: the captions' prompt, then Assist's
            const together = captions(A, "start#CallAssist", theCall)
            const withCaptions = prompts(first)
            captions(A, "stop#Captions", theCall)
            // captions first, then Assist: Assist's alone
            captions(A, "start#Captions", theCall)
            const assisted = captions(A, "start#CallAssist", theCall)
            const afterAssist = prompts(first)
            // a phone that joins while Assist listens hears both
            const second = phoneLeg(2)
            const joined = sys(() => call("org.moqui.call.CallCaptionServices.note#CaptionsLeg", {callSessionId: id, callLegId: second}))
            const browserLeg = sys(() => Array.from(ec.entity.find(LEG).condition({callSessionId: id, legTypeEnumId: "CltWeb", statusId: "ClsAnswered"}).list())[0])
            const browserNotices = browserLeg ? prompts(browserLeg.callLegId) : []
            // off and on again, twice, in the same captions: each start tells the phone again; off takes the windows
            open(first, Date.now() + 10000)
            open(second, Date.now() + 10000)
            const offOn = []
            for (let i = 0; i < 2; i++) {
                const off = captions(A, "stop#CallAssist", theCall)
                const windowsOff = windows()
                const again = captions(A, "start#CallAssist", theCall)
                offOn.push({off: off.errors, windowsOff, again: again.errors, assist: again.captions?.assist})
            }
            const afterOffOn = notices(first)
            // a leg that leaves takes its window; one left behind goes an hour past its end
            const legA = legOf(A).callLegId
            open(legA, Date.now() + 10000)
            captions(A, "stop#Captions", theCall)
            const left = as(A, "org.moqui.call.CallServices.leave#Call", theCall)
            const afterLeave = windows()
            open("CAPTIONS_SPEC_GONE_LEG", Date.now() - 2 * 3600000)
            open("CAPTIONS_SPEC_NEW_LEG", Date.now() + 10000)
            const expired = sys(() => call("org.moqui.call.CallRecordingServices.expire#RecordingItem", {itemKind: "assistNamed"}))
            const afterExpiry = windows()
            sys(() => ec.entity.find(NAMED).condition("callSessionId", id).deleteAll())
            sys(() => {
                for (const callLegId of [first, second]) {
                    const leg = ec.entity.find(LEG).condition("callLegId", callLegId).one()
                    leg.set("statusId", "ClsLeft")
                    leg.update()
                }
            })
            return {together, withCaptions, assisted, afterAssist, joined, browserNotices, offOn, afterOffOn, left,
                afterLeave, expired, afterExpiry, legA}
        }))
    },
    then({together, withCaptions, assisted, afterAssist, joined, browserNotices, offOn, afterOffOn, left, afterLeave, expired,
          afterExpiry, legA}) {
        together.errors == ""
        withCaptions.length == 1
        withCaptions[0] == "captions,assist"
        assisted.errors == ""
        afterAssist.length == 3
        afterAssist[1] == "captions"
        afterAssist[2] == "assist"
        Array.from(joined.phonePrompts).join(",") == "captions,assist"
        browserNotices.every(p => p == null)
        offOn.every(o => o.off == "" && o.again == "" && o.assist == true && o.windowsOff.length == 0)
        afterOffOn.length == 5
        afterOffOn.slice(3).every(n => n.phonePrompts == "assist" && n.assist == "Y")
        new Set(afterOffOn.slice(2).map(n => String(n.assistStartedDate))).size == 3
        left.errors == ""
        !afterLeave.includes(legA)
        expired.done == true
        afterExpiry.length == 1
        afterExpiry[0] == "CAPTIONS_SPEC_NEW_LEG"
    }
})
