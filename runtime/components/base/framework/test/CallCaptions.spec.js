// Call captions (org.moqui.call.CallCaptionServices and CallCaptions.js; plans/archive/Comms-Framework.md §6.4, W6): the policy
// switch, someone not in the call, an end-to-end encrypted call, turning captions on and off (their provider is the
// transcribe-live binding, else transcribe), and a fake model on the built-in engine's local endpoint answering
// transcribe-live (plans/Machine-Learning.md §2.2, §2.6). Every refusal uses the same parameters as the case that works. The media node's side (chunking, order, timeouts, backpressure) is
// crates/moqui-host rtc/captions_tests.rs; this spec's media node is a row, so no audio goes anywhere.
// Run: ./moq test framework --spec CallCaptions
const A = "CAPTIONS_SPEC_A"
const B = "CAPTIONS_SPEC_B"
const C = "CAPTIONS_SPEC_C"
const NODE = "captions-spec-node"
const SESSION = "moqui.call.CallSession"
const LEG = "moqui.call.CallLeg"
const MODEL = "captions-spec-whisper"
const ENDPOINT = "captions-spec-audio"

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
        // as the Calls screen's transitions call them: the services check the signed-in user's part in the call
        out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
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
        ec.entity.find("moqui.llm.LlmEndpoint").condition("endpointId", ENDPOINT).deleteAll()
        if (!present) return
        if (ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", "transcribe").count() > 0) return
        const rows = [
            ["moqui.llm.LlmEndpoint", {endpointId: ENDPOINT, protocol: "chat-completions", baseUrl: "http://127.0.0.1:9", isLocal: "Y"}],
            ["moqui.llm.LlmModel", {modelId: MODEL, endpointId: ENDPOINT, providerModel: "whisper-test", tier: "fast"}],
            ["moqui.llm.LlmFeatureBinding", {featureId: "transcribe", modelId: MODEL, reasoningLevel: "none"}],
        ]
        for (const [entity, fields] of rows) {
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
        for (const id of [A, B, C]) makeUser(id)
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
            const stopped = captions(B, "stop#Captions", theCall)
            const stoppedAgain = captions(B, "stop#Captions", theCall)
            const row = sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", theCall.callSessionId).one())
            return {started, atStart, again, afterAgain, cLeg, bound, afterJoin, seenByB, stopped, stoppedAgain, row}
        })
    },
    then({started, atStart, again, afterAgain, cLeg, bound, afterJoin, seenByB, stopped, stoppedAgain, row}) {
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
    }
})

feature("a kept caption goes after calls/captions@retention-days, and a recording's transcript stays", {
    when() {
        const transcript = (fields) => sys(() => {
            const row = ec.entity.makeValue("moqui.call.CallTranscript")
            row.setFields(Object.assign({callSessionId: theCall.callSessionId, statusId: "CtsDone"}, fields), true, null, null)
            row.setSequencedIdPrimary()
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
                ["moqui.llm.LlmModel", {modelId: LOCAL_MODEL, endpointId: "local", providerModel: "fake:stt",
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
