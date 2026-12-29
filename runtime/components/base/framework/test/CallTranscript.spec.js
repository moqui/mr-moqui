// Transcripts of calls in Knowledge or Files (plans/archive/Machine-Learning.md §2.9, D7, D8, D20, D36; CallCaptions.js
// for the live transcript, CallTranscripts.js for the document and the saves): a host keeps a transcript with the
// recording's notice and consent (each leg's notice, the ack policy, a withdrawal and consent again, a phone's key 1);
// a caption is the transcript's only while its leg allows it (store#CallTranscript holds the policy,
// calls/captions@store never makes one), a withdrawal holds across its party's legs (the recording's too), and one key
// 1 answers only the notice heard last; a room's own setting, an end-to-end encrypted call refused; the document of the
// transcript's captions only and its access (the hosts); a recording's legs transcribed by a job on the fake engine and
// merged by time, one job at a time, a recording with no speech saved all the same, their rows going with the recording
// while a saved copy stays; the saves to Knowledge and to Files, private to the host, the options a read, a drive the
// host may not write refused, the summary off by default and refused until the host is told when its model is not
// local; an ended call's transcript saved from its history; a file's transcript as a job of its requester's, WAV and
// Ogg Opus in process, any other failed without a media helper, one over calls/transcript@max-file-mb failed, one at a
// time for a user, its document saved from the job and the job then gone, another user's job not found, its progress
// told by speech to text (and a discarded one stopped), stale and expired jobs; a voice note's transcript kept past the
// captions' retention. The media node's keeping of rows is crates/moqui-host rtc/captions_tests.rs; the helper's route
// and caps speech_audio_tests.rs; the stretches and the timed decode crates/moqui-audio. No model is downloaded. Run:
// ./moq test framework --spec CallTranscript
const P = "TRANSCRIPT_SPEC_"
const A = P + "A"
const B = P + "B"
const C = P + "C"
const D = P + "D"
const NODE = "transcript-spec-node"
const SESSION = "moqui.call.CallSession"
const LEG = "moqui.call.CallLeg"
const CONSENT = "moqui.call.CallNoticeConsent"
const ENDPOINT = "transcript-spec-away"
const STT = "transcript-spec-stt"
const TTS = "transcript-spec-tts"
const AWAY = "transcript-spec-summary"
const REC_SESSION = P + "REC_SESSION"
const REC = P + "REC"
const REC_ROOT = "dbresource://moqui/call/recording/" + REC
const REC2 = P + "REC2"
const FILE_JOB = "moqui.call.CallFileTranscript"
const callAccess = ec.resource.script("component://framework/test/CallAccess.js")
const cleanFileJobs = () => sys(() => ec.entity.find(FILE_JOB).condition("userId", "in", [A, B, C, D]).deleteAll())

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
const captions = (userId, verb, parameters) => as(userId, "org.moqui.call.CallCaptionServices." + verb, parameters)
const transcripts = (userId, verb, parameters) => as(userId, "org.moqui.call.CallTranscriptServices." + verb, parameters)
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    if (fields.createdDate != null) row.set("createdDate", fields.createdDate)
    row.create()
    return row
})
const rows = (entityName, fields) => sys(() => Array.from(ec.entity.find(entityName).condition(fields).list()))
/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}
/** What run answers while userId is from outside, in a group with EXTERNAL_USER. */
function fromOutside(userId, run) {
    const userGroupId = P + "GUESTS"
    make("moqui.security.UserGroup", {userGroupId, description: "Guests"})
    make("moqui.security.UserGroupPermission", {userGroupId, userPermissionId: "EXTERNAL_USER", fromDate: 0})
    unruled(() => make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: 0}))
    try {
        return run()
    } finally {
        sys(() => { for (const name of ["UserGroupMember", "UserGroupPermission", "UserGroup"]) ec.entity.find("moqui.security." + name).condition("userGroupId", userGroupId).deleteAll() })
    }
}
const on = (run) => withConf("calls/captions@enabled", "true", run)

/** A speech model: the fake on the built-in engine's local endpoint, bound to feature (plans/archive/Machine-Learning.md §2.6). */
function bind(featureId, modelId, providerModel, endpointId) {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", featureId).deleteAll()
        if (!ec.entity.find("moqui.llm.LlmModel").condition("modelId", modelId).one()) {
            make("moqui.llm.LlmModel", {modelId, llmEndpointId: endpointId || "local", providerModel, tier: "fast"})
        }
        make("moqui.llm.LlmFeatureBinding", {featureId, modelId, reasoningLevel: "none"})
    })
}
function unbind() {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition("modelId", "in", [STT, TTS, AWAY]).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", "in", [STT, TTS, AWAY]).deleteAll()
        ec.entity.find("moqui.llm.LlmEndpoint").condition("llmEndpointId", ENDPOINT).deleteAll()
    })
}

/** A WAV, 16 kHz mono: for each pair, that many seconds of silence and then of a 300 Hz tone, loud as speech. */
function toneWav(parts) {
    const samples = []
    for (const [silence, tone] of parts) {
        for (let i = 0; i < silence * 16000; i++) samples.push(0)
        for (let i = 0; i < tone * 16000; i++) samples.push(Math.round(Math.sin((2 * Math.PI * 300 * i) / 16000) * 6000))
    }
    const bytes = new Uint8Array(44 + samples.length * 2)
    const view = new DataView(bytes.buffer)
    const text = (at, value) => { for (let i = 0; i < value.length; i++) bytes[at + i] = value.charCodeAt(i) }
    text(0, "RIFF")
    view.setUint32(4, 36 + samples.length * 2, true)
    text(8, "WAVEfmt ")
    view.setUint32(16, 16, true)
    view.setUint16(20, 1, true)
    view.setUint16(22, 1, true)
    view.setUint32(24, 16000, true)
    view.setUint32(28, 32000, true)
    view.setUint16(32, 2, true)
    view.setUint16(34, 16, true)
    text(36, "data")
    view.setUint32(40, samples.length * 2, true)
    samples.forEach((sample, at) => view.setInt16(44 + at * 2, sample, true))
    return bytes
}
/** A WAV of silence, 16 kHz mono, seconds long: its samples are zero as made, so a large one costs no loop. */
function silentWav(seconds) {
    const length = Math.round(seconds * 16000) * 2
    const bytes = new Uint8Array(44 + length)
    const view = new DataView(bytes.buffer)
    const text = (at, value) => { for (let i = 0; i < value.length; i++) bytes[at + i] = value.charCodeAt(i) }
    text(0, "RIFF")
    view.setUint32(4, 36 + length, true)
    text(8, "WAVEfmt ")
    view.setUint32(16, 16, true)
    view.setUint16(20, 1, true)
    view.setUint16(22, 1, true)
    view.setUint32(24, 16000, true)
    view.setUint32(28, 32000, true)
    view.setUint16(32, 2, true)
    view.setUint16(34, 16, true)
    text(36, "data")
    view.setUint32(40, length, true)
    return bytes
}
// Wait for the actual post-commit wake and drain. A test-side claim would hide a failed worker authorization.
function fileTranscribed(fileTranscriptId) {
    const job = () => sys(() => ec.entity.find(FILE_JOB).condition("fileTranscriptId", fileTranscriptId).one())
    const until = Date.now() + 10000
    while (["CrxPending", "CrxRunning"].includes(job()?.statusId) && Date.now() < until) sleep(20)
    return job()
}
function transcribed(callRecordingId) {
    const job = () => sys(() => ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", callRecordingId).one())
    const until = Date.now() + 10000
    while (!["CrxDone", "CrxFailed"].includes(job()?.transcriptStatusId) && Date.now() < until) sleep(20)
    return job()
}
const store = (callLegId, captionsStore, text) => sys(() => call("org.moqui.call.CallCaptionServices.store#CallTranscript",
    {callSessionId: theCall.callSessionId, callLegId, speaker: "Spec", text: text || "Something said.", captionsStore}))
const personalDrive = userId => sys(() => ec.service.sync().name("org.moqui.resource.FileServices.ensure#PersonalDrive")
    .parameter("userId", userId).call().driveId)
const driveRoot = driveId => sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one().rootLocation)

function endAll() {
    sys(() => {
        for (const s of ec.entity.find(SESSION).condition("startedByUserId", "in", [A, B, C]).condition("statusId", "!=", "CssEnded").list()) {
            s.set("statusId", "CssEnded")
            s.update()
        }
        for (const l of ec.entity.find(LEG).condition("statusId", "in", ["ClsOffered", "ClsAnswered"]).list()) {
            const p = ec.entity.find("moqui.call.CallParticipant").condition("callParticipantId", l.callParticipantId).one()
            if ([A, B, C].includes(p?.userId) || String(p?.callParticipantId || "").startsWith(P)) {
                l.set("statusId", "ClsLeft")
                l.update()
            }
        }
    })
}
function cleanRecording() {
    sys(() => {
        for (const entity of ["moqui.call.CallTranscript", "moqui.call.CallRecordingSegment", "moqui.call.CallRecordingTrack"])
            ec.entity.find(entity).condition("callRecordingId", "in", [REC, REC2]).deleteAll()
        ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", "in", [REC, REC2]).deleteAll()
        const second = ec.resource.getLocationReference("dbresource://moqui/call/recording/" + REC2)
        if (second.getExists()) for (const file of second.getDirectoryEntries()) file.delete()
        second.delete()
        ec.entity.find("moqui.call.CallParticipant").condition("callSessionId", REC_SESSION).deleteAll()
        ec.entity.find(SESSION).condition("callSessionId", REC_SESSION).deleteAll()
        const folder = ec.resource.getLocationReference(REC_ROOT)
        if (folder.getExists()) for (const file of folder.getDirectoryEntries()) file.delete()
        folder.delete()
    })
}
const legOf = (callSessionId, userId) => sys(() => {
    const p = ec.entity.find("moqui.call.CallParticipant").condition({callSessionId, userId}).one()
    return Array.from(ec.entity.find(LEG).condition({callParticipantId: p.callParticipantId, statusId: "ClsAnswered"}).list())[0]
})

let theCall = null

spec({
    stepwise: true,
    setupSpec() {
        for (const userId of [A, B, C, D]) {
            if (!sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()))
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Transcript " + userId.slice(-1), disabled: "N"})
            sys(() => callAccess.grant(userId))
        }
        endAll()
        unbind()
        cleanRecording()
        cleanFileJobs()
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
        const started = as(A, "org.moqui.call.CallServices.start#Call", {calleeUserIdList: [B], idempotencyKey: "transcript-spec-1"})
        as(B, "org.moqui.call.CallServices.answer#Call", {callSessionId: started.callSessionId})
        theCall = {callSessionId: started.callSessionId}
    },
    cleanupSpec() {
        unbind()
        endAll()
        cleanRecording()
        cleanFileJobs()
        sys(() => ec.entity.find("moqui.call.CallMediaNode").condition("instanceId", NODE).deleteAll())
        ec.user.internalLoginUser("john.doe")
    }
})

feature("a host keeps a transcript: every leg told who keeps it, held for an acknowledgement, a withdrawal and consent again", {
    requires: ["llm"],
    when() {
        bind("transcribe", STT, "fake:stt")
        return on(() => withConf("calls/transcript@ack-required", "true", () => {
            const byMember = captions(B, "start#CallTranscript", theCall)
            const started = captions(A, "start#CallTranscript", theCall)
            const consents = rows(CONSENT, {noticeKindEnumId: "CnkTranscript", callSessionId: theCall.callSessionId})
            const seenByB = captions(B, "get#CaptionState", theCall)
            const acked = captions(B, "ack#TranscriptNotice", theCall)
            const withdrawn = captions(B, "withdraw#TranscriptConsent", theCall)
            const again = captions(B, "ack#TranscriptNotice", theCall)
            const history = rows("moqui.call.CallNoticeConsentHistory", {noticeKindEnumId: "CnkTranscript", callSessionId: theCall.callSessionId})
            const stranger = captions(C, "ack#TranscriptNotice", theCall)
            const kept = sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", theCall.callSessionId).one())
            return {byMember, started, consents, seenByB, acked, withdrawn, again, history, stranger, kept}
        }))
    },
    then({byMember, started, consents, seenByB, acked, withdrawn, again, history, stranger, kept}) {
        byMember.reasonCode == "notAllowed"
        started.errors == ""
        started.captions.on == true
        started.captions.transcript.keptBy == "Transcript A"
        started.captions.transcript.ackRequired == true
        started.captions.transcript.pauseReason == "ack"
        consents.length == 2
        consents.every(c => c.noticeMethodEnumId == "CnmWeb" && c.keptByUserId == A && c.ackRequired == "Y")
        consents.filter(c => c.ackDate != null).length == 1
        seenByB.captions.transcript.state == "paused"
        seenByB.myTranscriptConsent.acknowledged == false
        seenByB.captions.transcriptAllowed == false
        acked.transcript.state == "kept"
        acked.myConsent.acknowledged == true
        withdrawn.transcript.pauseReason == "withdrawn"
        withdrawn.myConsent.withdrawn == true
        again.transcript.state == "kept"
        again.myConsent.withdrawn == false
        history.length == 1
        history[0].withdrawnDate != null
        history[0].callNoticeConsentId == consents.find(c => c.callLegId == history[0].callLegId).callNoticeConsentId
        history[0].callRecordingId == null
        consents.every(c => c.callRecordingId == null && c.transcriptStartedDate != null)
        // the transcript's key: the session, the leg and the turning on
        consents.every(c => c.noticeKey.startsWith("transcript:" + c.callSessionId + ":" + c.callLegId + ":") && /:\d+$/.test(c.noticeKey))
        stranger.reasonCode == "notFound"
        kept.transcriptOn == "Y"
        kept.transcriptUserId == A
    }
})

feature("a phone leg hears the transcript's tone and acknowledges with 1", {
    requires: ["llm"],
    when() {
        const phone = make("moqui.call.CallParticipant", {callParticipantId: P + "PHONE", callSessionId: theCall.callSessionId,
            roleEnumId: "CprMember", admissionStatusId: "CasAdmitted", displayName: "+1 555 0100"})
        const leg = make(LEG, {callLegId: P + "PHONE_LEG", callSessionId: theCall.callSessionId, callParticipantId: phone.callParticipantId,
            legTypeEnumId: "CltPstn", statusId: "ClsAnswered", answeredDate: ec.user.nowTimestamp})
        return on(() => {
            sys(() => call("org.moqui.call.CallCaptionServices.note#TranscriptChange", {callSessionId: theCall.callSessionId,
                change: "legBound", callLegId: leg.callLegId}))
            const held = captions(A, "get#CaptionState", theCall)
            const pressed = sys(() => call("org.moqui.call.CallCaptionServices.ack#LegTranscriptNotice", {callSessionId: theCall.callSessionId,
                callLegId: leg.callLegId}))
            const again = sys(() => call("org.moqui.call.CallCaptionServices.ack#LegTranscriptNotice", {callSessionId: theCall.callSessionId,
                callLegId: leg.callLegId}))
            const consent = rows(CONSENT, {noticeKindEnumId: "CnkTranscript", callSessionId: theCall.callSessionId, callLegId: leg.callLegId})[0]
            const kept = captions(A, "get#CaptionState", theCall)
            // the phone hangs up: it no longer holds the transcript
            sys(() => {
                const row = ec.entity.find(LEG).condition("callLegId", leg.callLegId).one()
                row.set("statusId", "ClsLeft")
                row.update()
            })
            return {held, pressed, again, consent, kept}
        })
    },
    then({held, pressed, again, consent, kept}) {
        held.captions.transcript.pauseReason == "ack"
        pressed.acknowledged == true
        again.acknowledged == false
        consent.noticeMethodEnumId == "CnmVoice"
        consent.ackMethodEnumId == "CamDtmf"
        kept.captions.transcript.state == "kept"
    }
})

feature("a caption is the transcript's only while its leg allows it, and a withdrawal holds for the person's next leg", {
    requires: ["llm"],
    when() {
        const legA = legOf(theCall.callSessionId, A)
        const legB = legOf(theCall.callSessionId, B)
        return on(() => {
            const allowed = store(legB.callLegId, false)
            captions(B, "withdraw#TranscriptConsent", theCall)
            // the node not told yet (keep:false missed): the service holds the policy; calls/captions@store keeps it as no transcript's
            const withdrawn = store(legB.callLegId, false)
            const everyCaption = store(legB.callLegId, true)
            const paused = store(legA.callLegId, false)
            // B rejoins on a new leg: the withdrawal holds, nothing of B's is kept
            sys(() => {
                const old = ec.entity.find(LEG).condition("callLegId", legB.callLegId).one()
                old.set("statusId", "ClsLeft")
                old.update()
            })
            const rejoined = make(LEG, {callLegId: P + "B_LEG2", callSessionId: theCall.callSessionId, callParticipantId: legB.callParticipantId,
                legTypeEnumId: "CltWeb", statusId: "ClsAnswered", answeredDate: ec.user.nowTimestamp})
            sys(() => call("org.moqui.call.CallCaptionServices.note#TranscriptChange", {callSessionId: theCall.callSessionId,
                change: "legBound", callLegId: rejoined.callLegId}))
            const carried = rows(CONSENT, {noticeKindEnumId: "CnkTranscript", callSessionId: theCall.callSessionId, callLegId: rejoined.callLegId})[0]
            const heldState = captions(A, "get#CaptionState", theCall)
            const afterRejoin = store(rejoined.callLegId, false)
            const again = captions(B, "ack#TranscriptNotice", theCall)
            const consentedAgain = store(rejoined.callLegId, false)
            // a tab of B's beside it: the consent B gave is of that too, and the transcript is kept on
            const tab = make(LEG, {callLegId: P + "B_TAB", callSessionId: theCall.callSessionId, callParticipantId: legB.callParticipantId,
                legTypeEnumId: "CltWeb", statusId: "ClsAnswered", answeredDate: ec.user.nowTimestamp})
            sys(() => call("org.moqui.call.CallCaptionServices.note#TranscriptChange", {callSessionId: theCall.callSessionId,
                change: "legBound", callLegId: tab.callLegId}))
            const [first, second] = [rejoined, tab].map(leg => rows(CONSENT, {noticeKindEnumId: "CnkTranscript", callSessionId: theCall.callSessionId, callLegId: leg.callLegId})[0])
            const beside = {first, second, state: captions(B, "get#CaptionState", theCall)}
            sys(() => tab.set("statusId", "ClsLeft").update())
            const kept = rows("moqui.call.CallTranscript", {callSessionId: theCall.callSessionId})
            sys(() => ec.entity.find("moqui.call.CallTranscript").condition("callSessionId", theCall.callSessionId).deleteAll())
            return {allowed, withdrawn, everyCaption, paused, carried, heldState, afterRejoin, again, consentedAgain, beside, kept}
        })
    },
    then({allowed, withdrawn, everyCaption, paused, carried, heldState, afterRejoin, again, consentedAgain, beside, kept}) {
        beside.second.ackDate != null && String(beside.second.ackDate) == String(beside.first.ackDate)
        beside.state.captions.transcript.state == "kept" && beside.state.myTranscriptConsent.acknowledged == true
        allowed.kept == true
        allowed.forTranscript == true
        withdrawn.kept == false
        everyCaption.kept == true
        everyCaption.forTranscript == false
        paused.kept == false
        carried.withdrawnDate != null
        heldState.captions.transcript.pauseReason == "withdrawn"
        afterRejoin.kept == false
        again.transcript.state == "kept"
        consentedAgain.forTranscript == true
        kept.length == 3
        kept.filter(t => t.transcriptStartedDate != null).length == 2
    }
})

feature("one key 1 answers the notice the phone heard last; a recording's withdrawal holds for the person's next leg", {
    requires: ["llm"],
    when() {
        const phone = make("moqui.call.CallParticipant", {callParticipantId: P + "PHONE2", callSessionId: theCall.callSessionId,
            roleEnumId: "CprMember", admissionStatusId: "CasAdmitted", displayName: "+1 555 0101"})
        const leg = make(LEG, {callLegId: P + "PHONE2_LEG", callSessionId: theCall.callSessionId, callParticipantId: phone.callParticipantId,
            legTypeEnumId: "CltPstn", phoneNumber: "+15550101", statusId: "ClsAnswered", answeredDate: ec.user.nowTimestamp})
        return on(() => withConf("calls/recording@enabled", "true", () => withConf("calls/recording@ack-required", "true", () => {
            sys(() => call("org.moqui.call.CallCaptionServices.note#TranscriptChange", {callSessionId: theCall.callSessionId,
                change: "legBound", callLegId: leg.callLegId}))
            const recording = as(A, "org.moqui.call.CallRecordingServices.start#Recording", theCall)
            const callRecordingId = recording.callRecordingId
            const recordingConsent = () => rows("moqui.call.CallNoticeConsent", {callRecordingId, callLegId: leg.callLegId})[0]
            const transcriptConsent = () => rows(CONSENT, {noticeKindEnumId: "CnkTranscript", callSessionId: theCall.callSessionId, callLegId: leg.callLegId})[0]
            // the transcript's tone first, the recording's after it
            sys(() => {
                for (const [row, secondsAgo] of [[transcriptConsent(), 20], [recordingConsent(), 10]]) {
                    row.set("noticeDate", new Date(Date.now() - secondsAgo * 1000))
                    row.update()
                }
            })
            const press = () => sys(() => call("org.moqui.call.VoiceServices.note#PhoneLeg", {callSessionId: theCall.callSessionId,
                callLegId: leg.callLegId, event: "dtmf", digits: "1"}))
            press()
            const first = {recording: recordingConsent(), transcript: transcriptConsent()}
            press()
            const second = {recording: recordingConsent(), transcript: transcriptConsent()}
            sys(() => {
                const row = ec.entity.find(LEG).condition("callLegId", leg.callLegId).one()
                row.set("statusId", "ClsLeft")
                row.update()
            })
            // B withdraws from the recording, leaves, and comes back on a new leg
            const legB = legOf(theCall.callSessionId, B)
            as(B, "org.moqui.call.CallRecordingServices.ack#RecordingNotice", theCall)
            as(B, "org.moqui.call.CallRecordingServices.withdraw#RecordingConsent", theCall)
            sys(() => {
                const old = ec.entity.find(LEG).condition("callLegId", legB.callLegId).one()
                old.set("statusId", "ClsLeft")
                old.update()
            })
            const rejoined = make(LEG, {callLegId: P + "B_LEG3", callSessionId: theCall.callSessionId, callParticipantId: legB.callParticipantId,
                legTypeEnumId: "CltWeb", statusId: "ClsAnswered", answeredDate: ec.user.nowTimestamp})
            sys(() => call("org.moqui.call.CallRecordingServices.note#CallChange", {callSessionId: theCall.callSessionId,
                change: "legBound", callLegId: rejoined.callLegId}))
            const carried = rows("moqui.call.CallNoticeConsent", {callRecordingId, callLegId: rejoined.callLegId})[0]
            const held = sys(() => ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", callRecordingId).one())
            as(A, "org.moqui.call.CallRecordingServices.stop#Recording", {callRecordingId})
            sys(() => {
                for (const entity of ["moqui.call.CallNoticeConsentHistory", "moqui.call.CallNoticeConsent"])
                    ec.entity.find(entity).condition("callRecordingId", callRecordingId).deleteAll()
                ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", callRecordingId).deleteAll()
            })
            return {recording, first, second, carried, held}
        })))
    },
    then({recording, first, second, carried, held}) {
        recording.errors == ""
        first.recording.ackMethodEnumId == "CamDtmf"
        first.transcript.ackDate == null
        second.transcript.ackMethodEnumId == "CamDtmf"
        carried.withdrawnDate != null
        carried.noticeKindEnumId == "CnkRecording"
        held.pauseReason == "withdrawn"
    }
})

feature("the transcript's captions make the document, the hosts' only", {
    when() {
        const at = (seconds) => new Date(Date.now() + seconds * 1000)
        sys(() => {
            const session = ec.entity.find(SESSION).condition("callSessionId", theCall.callSessionId).one()
            session.set("answeredDate", at(-60))
            session.update()
        })
        const startedDate = sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", theCall.callSessionId).one().transcriptStartedDate)
        for (const [seconds, speaker, text] of [[-55, "Transcript A", "Shall we start?"], [-50, "Transcript B", "Yes, the budget first."],
            [-48, "Ana *Front_desk*", "Hello."]]) {
            make("moqui.call.CallTranscript", {callTranscriptId: P + "LIVE" + seconds, callSessionId: theCall.callSessionId,
                callLegId: null, speaker, text, statusId: "CtsDone", createdDate: at(seconds), transcriptStartedDate: startedDate})
        }
        // kept by calls/captions@store alone: no transcript's
        make("moqui.call.CallTranscript", {callTranscriptId: P + "PLAIN", callSessionId: theCall.callSessionId, callLegId: null,
            speaker: "Transcript B", text: "Not for the transcript.", statusId: "CtsDone", createdDate: at(-45)})
        return {
            mine: transcripts(A, "get#TranscriptDocument", theCall),
            member: transcripts(B, "get#TranscriptDocument", theCall),
            stranger: transcripts(C, "get#TranscriptDocument", theCall),
            // with its summary (Big-Reviews1 6.11, B-7): none with no model set up to summarize
            summary: transcripts(A, "get#TranscriptDocument", Object.assign({summary: true}, theCall)),
        }
    },
    then({mine, member, stranger, summary}) {
        summary.reasonCode == "noSummary"
        mine.errors == ""
        mine.turnCount == 3
        // a name is shown as it is written, its characters no marks of the document
        mine.document.includes("\n00:00:12 Ana \\*Front\\_desk\\*: Hello.\n")
        mine.document.startsWith("# Transcript: ")
        mine.document.includes("\n- Date: ")
        mine.document.includes("\n- Duration: ")
        mine.document.includes("\n- People: Transcript A, Transcript B")
        mine.document.includes("\n## Transcript\n")
        mine.document.includes("\n00:00:05 Transcript A: Shall we start?\n")
        mine.document.includes("\n00:00:10 Transcript B: Yes, the budget first.\n")
        !mine.document.includes("Not for the transcript.")
        // a member who is not a host, and anyone else: the same answer
        member.reasonCode == "notFound"
        stranger.reasonCode == "notFound"
    }
})

feature("an end-to-end encrypted call keeps no transcript", {
    when() {
        const encryption = (mode) => sys(() => {
            const row = ec.entity.find(SESSION).condition("callSessionId", theCall.callSessionId).one()
            row.set("encryptionMode", mode)
            row.update()
        })
        captions(A, "stop#Captions", theCall)
        encryption("e2ee-sframe")
        const started = on(() => captions(A, "start#CallTranscript", theCall))
        encryption("dtls-srtp")
        return {started}
    },
    then({started}) {
        started.reasonCode == "encrypted"
        started.errors.includes("end-to-end encrypted")
    }
})

feature("a room keeps a transcript of its calls from a host's bind; not of one that began quietly until its host asks, nor one whose calls are encrypted", {
    requires: ["llm"],
    when() {
        ec.user.internalLoginUser(username(A))
        const room = sys(() => call("org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "CrtPrivate", roomName: "Transcript spec room",
            memberUserIdList: [B]}))
        const chatRoomId = room.chatRoomId
        const byMember = captions(B, "set#RoomCallTranscript", {chatRoomId, keep: true})
        const byOwner = captions(A, "set#RoomCallTranscript", {chatRoomId, keep: true})
        const roomCall = as(A, "org.moqui.call.CallServices.start#Call", {chatRoomId})
        const leg = legOf(roomCall.callSessionId, A)
        const bound = on(() => as(A, "org.moqui.call.CallServices.bind#Connection", {callSessionId: roomCall.callSessionId, callLegId: leg.callLegId}))
        const kept = sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", roomCall.callSessionId).one())
        as(A, "org.moqui.call.CallServices.end#Call", {callSessionId: roomCall.callSessionId})
        // someone walks in (start#Call quiet): none starts by itself, for them or for one who comes later, until the host asks
        const captionsRow = callSessionId => sys(() => ec.entity.find("moqui.call.CallCaptions").condition("callSessionId", callSessionId).one())
        const quiet = as(B, "org.moqui.call.CallServices.start#Call", {chatRoomId, quiet: true})
        const callSessionId = quiet.callSessionId
        on(() => as(B, "org.moqui.call.CallServices.bind#Connection", {callSessionId, callLegId: quiet.callLegId}))
        const second = as(A, "org.moqui.call.CallServices.join#Call", {callSessionId})
        on(() => as(A, "org.moqui.call.CallServices.bind#Connection", {callSessionId, callLegId: second.callLegId}))
        const byItself = captionsRow(callSessionId)?.transcriptOn || null
        const asked = on(() => captions(B, "start#CallTranscript", {callSessionId}))
        const quietly = {byItself, asked: captionsRow(callSessionId)?.transcriptOn, errors: asked.errors}
        as(B, "org.moqui.call.CallServices.end#Call", {callSessionId})
        captions(A, "set#RoomCallTranscript", {chatRoomId, keep: false})
        as(A, "org.moqui.call.CallServices.set#RoomCallEncryption", {chatRoomId, required: true})
        const encrypted = captions(A, "set#RoomCallTranscript", {chatRoomId, keep: true})
        return {byMember, byOwner, bound, kept, quietly, encrypted}
    },
    then({byMember, byOwner, bound, kept, quietly, encrypted}) {
        byMember.reasonCode == "notAllowed"
        byOwner.keep == true
        bound.errors == ""
        kept.transcriptOn == "Y"
        kept.transcriptUserId == A
        quietly.byItself == null
        quietly.errors == "" && quietly.asked == "Y"
        encrypted.reasonCode == "encrypted"
    }
})

feature("a recording's legs are transcribed by a job on the fake engine and merged by time, the speaker by leg; one job at a time", {
    requires: ["llm"],
    when() {
        bind("transcribe", STT, "fake:stt")
        const started = new Date(Date.now() - 600000)
        make(SESSION, {callSessionId: REC_SESSION, kindEnumId: "CskGroup", statusId: "CssEnded", startedByUserId: A})
        for (const [userId, roleEnumId] of [[A, "CprHost"], [B, "CprMember"]])
            make("moqui.call.CallParticipant", {callParticipantId: P + "RP_" + userId.slice(-1), callSessionId: REC_SESSION, userId,
                roleEnumId, admissionStatusId: "CasAdmitted", displayName: "Transcript " + userId.slice(-1)})
        make("moqui.call.CallRecording", {callRecordingId: REC, callSessionId: REC_SESSION, ownerUserId: A, kindEnumId: "CrkPerTrack",
            statusId: "CrsStopped", segmentPeriod: 1, startedDate: started, endedDate: new Date(started.getTime() + 60000)})
        // A speaks 1 s at the start and 1.5 s from 5 s (its second segment); B 2 s from 2 s
        const segments = [["A", 1, 0, [[0, 1]]], ["B", 1, 2000, [[0, 2]]], ["A", 2, 5000, [[0, 1.5]]]]
        for (const who of ["A", "B"]) make("moqui.call.CallRecordingTrack", {callRecordingTrackId: P + "T" + who, callRecordingId: REC,
            trackKindEnumId: "CrtAudio", source: "microphone", callParticipantId: P + "RP_" + who, callLegId: P + "RL_" + who, contentType: "audio/wav"})
        for (const [who, seq, offset, parts] of segments) {
            const contentLocation = `${REC_ROOT}/${who}${seq}.wav`
            sys(() => ec.resource.getLocationReference(contentLocation).putBytes(toneWav(parts)))
            make("moqui.call.CallRecordingSegment", {callRecordingSegmentId: P + "S" + who + seq, callRecordingId: REC,
                callRecordingTrackId: P + "T" + who, segmentPeriod: 1, segmentSeq: seq, startOffsetMs: offset, durationMs: 3000,
                fromDate: new Date(started.getTime() + offset), contentLocation, contentType: "audio/wav", byteSize: 1, processingStatusId: "CrgStored"})
        }
        const stranger = transcripts(C, "transcribe#Recording", {callRecordingId: REC})
        const asked = transcripts(A, "transcribe#Recording", {callRecordingId: REC})
        const made = transcribed(REC)
        // asked again while a job is made: refused (running, which the drain never claims)
        sys(() => {
            const row = ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", REC).one()
            row.set("transcriptStatusId", "CrxRunning")
            row.update()
        })
        const running = transcripts(A, "transcribe#Recording", {callRecordingId: REC})
        const seen = transcripts(A, "get#RecordingTranscript", {callRecordingId: REC})
        sys(() => {
            const row = ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", REC).one()
            row.set("transcriptStatusId", "CrxDone")
            row.update()
        })
        const askedAgain = transcripts(A, "transcribe#Recording", {callRecordingId: REC})
        const again = transcribed(REC)
        const kept = sys(() => Array.from(ec.entity.find("moqui.call.CallTranscript").condition("callRecordingId", REC).orderBy("segment").list()))
        const doc = transcripts(B, "get#TranscriptDocument", {callRecordingId: REC})
        return {stranger, asked, made, running, seen, askedAgain, again, kept, doc}
    },
    then({stranger, asked, made, running, seen, askedAgain, again, kept, doc}) {
        stranger.reasonCode == "notFound"
        asked.errors == ""
        asked.transcript.state == "pending"
        made.transcriptStatusId == "CrxDone"
        made.transcriptTurnCount == 3
        made.transcriptProgress == 1
        made.transcriptUserId == A
        running.reasonCode == "transcribeRunning"
        seen.transcript.state == "running"
        askedAgain.errors == ""
        again.transcriptTurnCount == 3
        // made again, the rows are replaced, not added to
        kept.length == 3
        kept.map(t => t.speaker).join() == "Transcript A,Transcript B,Transcript A"
        kept.map(t => t.callLegId).join() == [P + "RL_A", P + "RL_B", P + "RL_A"].join()
        kept[1].offsetMs >= 1800 && kept[1].offsetMs <= 2000
        kept[2].offsetMs >= 4800 && kept[2].offsetMs <= 5000
        kept[0].text == "Fake transcript of 1.0 seconds of audio."
        kept[1].text == "Fake transcript of 2.0 seconds of audio."
        // B was in the call but is not its host: a recording is its owner's and the hosts'
        doc.reasonCode == "notFound"
    }
})

let savedPage = null
let savedFile = null

feature("the transcript is saved to Knowledge and to Files, private to the host; no summary unless asked", {
    requires: ["llm"],
    when() {
        const options = transcripts(A, "get#TranscriptOptions", {callRecordingId: REC})
        const page = transcripts(A, "save#Transcript", {callRecordingId: REC})
        const file = transcripts(A, "save#Transcript", {callRecordingId: REC, target: "files"})
        const second = transcripts(A, "save#Transcript", {callRecordingId: REC, target: "files"})
        savedPage = page.saved
        savedFile = file.saved
        const space = sys(() => ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", page.saved.wikiSpaceId).one())
        const pageText = sys(() => ec.service.sync().name("org.moqui.resource.WikiServices.get#WikiPageReference")
            .parameters({wikiSpaceId: page.saved.wikiSpaceId, pagePath: page.saved.pagePath}).call()?.pageReference?.getText() || "")
        const fileText = sys(() => ec.resource.getLocationReference(driveRoot(file.saved.driveId) + "/" + file.saved.path).getText())
        const bAccess = as(B, "org.moqui.resource.FileServices.get#DriveAccess", {driveId: file.saved.driveId, path: file.saved.path})
        // what was said is not the text of a writer of the space, which may allow any HTML
        const turn = sys(() => ec.entity.find("moqui.call.CallTranscript").condition({callRecordingId: REC, segment: 1}).one())
        const said = turn.text
        const setText = text => sys(() => { turn.set("text", text); turn.update() })
        ec.user.internalLoginUser("john.doe")
        sys(() => call("org.moqui.resource.WikiServices.create#WikiSpace", {wikiSpaceId: "CTSANY", description: "Spec any HTML", allowAnyHtml: "Y"}))
        setText("Hi <img src=x onerror=x()>")
        const anyHtml = transcripts(A, "save#Transcript", {callRecordingId: REC, wikiSpaceId: "CTSANY"})
        setText(said)
        const anyText = sys(() => ec.service.sync().name("org.moqui.resource.WikiServices.get#WikiPageReference")
            .parameters({wikiPageId: anyHtml.saved?.wikiPageId}).call()?.pageReference?.getText() || "")
        return {options, page, file, second, space, pageText, fileText, bAccess, anyText}
    },
    then({options, page, file, second, space, pageText, fileText, bAccess, anyText}) {
        anyText.includes('Hi <img src="x">') && !anyText.includes("onerror")
        options.options.kind == "recording"
        options.options.outlivesSource == true
        options.options.filePath.startsWith("Calls/")
        options.options.filePath.endsWith(".md")
        options.options.notesSpaceId == "NOTES_" + A
        page.errors == ""
        page.saved.wikiSpaceId == "NOTES_" + A
        page.saved.summaryMade == false
        space.restrictView == "Y"
        pageText.includes("00:00:02 Transcript B: Fake transcript of 2.0 seconds of audio.")
        !pageText.includes("## Summary")
        file.errors == ""
        file.saved.path.startsWith("Calls/")
        file.saved.path.endsWith(".md")
        second.saved.path.endsWith(" (2).md")
        fileText.includes("## Transcript")
        bAccess.level == 0
    }
})

feature("a host from outside is told that their account keeps no transcript, and saves it only where others let them write", {
    requires: ["llm"],
    when() {
        const count = () => [rows("moqui.resource.wiki.WikiPage", {wikiSpaceId: "NOTES_" + A}).length, rows("moqui.resource.ResourceDrive", {ownerUserId: A}).length]
        make("moqui.resource.wiki.WikiSpaceUser", {wikiSpaceId: "CTSANY", userId: A, allowView: "Y", allowUpdate: "Y"})
        const before = count()
        return fromOutside(A, () => ({
            before, options: transcripts(A, "get#TranscriptOptions", {callRecordingId: REC}),
            saves: ["knowledge", "files"].map(target => transcripts(A, "save#Transcript", {callRecordingId: REC, target})),
            old: transcripts(A, "save#Transcript", {callRecordingId: REC, wikiSpaceId: "NOTES_" + A}),
            read: transcripts(A, "get#TranscriptDocument", {callRecordingId: REC}).document,
            shared: transcripts(A, "save#Transcript", {callRecordingId: REC, wikiSpaceId: "CTSANY"}), after: count()
        }))
    },
    then({before, options, saves, old, read, shared, after}) {
        for (const {reasonCode, errors, saved} of [options, ...saves])
            assert.deepEqual([reasonCode, errors.trim(), saved], ["notAllowed", "Your account cannot keep a transcript on this server. Ask the people who run it.", undefined])
        old.errors.includes("may not add pages") && !old.saved
        read.includes("Transcript B: ")
        shared.errors == "" && shared.saved.wikiSpaceId == "CTSANY"
        assert.deepEqual(after, before)
    }
})

feature("a summary by a model that is not local is refused until the host was told", {
    requires: ["llm"],
    when() {
        sys(() => {
            make("moqui.llm.LlmEndpoint", {llmEndpointId: ENDPOINT, protocol: "chat-completions", baseUrl: "http://127.0.0.1:9", isLocal: "N"})
            make("moqui.llm.LlmModel", {modelId: AWAY, llmEndpointId: ENDPOINT, providerModel: "summary-test", tier: "fast"})
        })
        bind("summarize", AWAY, "summary-test", ENDPOINT)
        const options = transcripts(A, "get#TranscriptOptions", {callRecordingId: REC})
        const untold = transcripts(A, "save#Transcript", {callRecordingId: REC, summary: true})
        return {options, untold}
    },
    then({options, untold}) {
        options.options.summary.available == true
        options.options.summary.local == false
        options.options.summary.providerLabel.includes("summary-test")
        untold.reasonCode == "summaryNotLocal"
        untold.errors.includes("summary-test")
    }
})

feature("deleting the recording deletes its transcript; the saved page and file stay the host's", {
    when() {
        const deleted = as(A, "org.moqui.call.CallRecordingServices.delete#Recording", {callRecordingId: REC})
        const left = sys(() => ec.entity.find("moqui.call.CallTranscript").condition("callRecordingId", REC).count())
        const page = sys(() => ec.entity.find("moqui.resource.wiki.WikiPage").condition({wikiSpaceId: savedPage.wikiSpaceId,
            pagePath: savedPage.pagePath}).count())
        const file = sys(() => ec.resource.getLocationReference(driveRoot(savedFile.driveId) + "/" + savedFile.path).getExists())
        return {deleted, left, page, file}
    },
    then({deleted, left, page, file}) {
        deleted.deleted == true
        left == 0
        page == 1
        file == true
    }
})

feature("a file's transcript is its requester's job: WAV and Ogg Opus in process, any other failed without a media helper; one at a time", {
    requires: ["llm"],
    when() {
        bind("transcribe", STT, "fake:stt")
        bind("speak", TTS, "fake")
        const driveId = personalDrive(A)
        const root = driveRoot(driveId)
        const put = (path, bytes) => sys(() => ec.resource.getLocationReference(root + "/" + path).putBytes(bytes))
        put("Spec/talk.wav", toneWav([[0.5, 1], [1, 1]]))
        // Ogg Opus from the fake speech model: a tone of 60 ms a character
        const spoken = sys(() => ec.service.sync().name("org.moqui.call.SpeechServices.speak#Text")
            .parameters({text: "A short thing to say.", format: "ogg-opus", allowInTransaction: true}).call()) || {}
        put("Spec/note.ogg", spoken.audio)
        put("Spec/talk.mp3", StringUtilities.base64Decode("SUQzBAAAAAAAAP/7kGQAAAAAAAAAAAAAAAAAAAAA"))
        const stranger = transcripts(B, "transcribe#File", {driveId, path: "Spec/talk.wav"})
        // one waiting or running at a time for a user
        make(FILE_JOB, {fileTranscriptId: P + "BUSY", userId: A, driveId, path: "Spec/other.wav", fileName: "other.wav", statusId: "CrxRunning",
            requestedDate: new Date(), runDate: new Date(), progress: 0})
        const second = transcripts(A, "transcribe#File", {driveId, path: "Spec/talk.wav"})
        sys(() => ec.entity.find(FILE_JOB).condition("fileTranscriptId", P + "BUSY").deleteAll())
        const asked = transcripts(A, "transcribe#File", {driveId, path: "Spec/talk.wav"})
        const wav = fileTranscribed(asked.fileTranscript.fileTranscriptId)
        const seen = transcripts(A, "get#FileTranscript", {})
        const options = transcripts(A, "get#TranscriptOptions", {fileTranscriptId: wav.fileTranscriptId})
        const saved = transcripts(A, "save#Transcript", {fileTranscriptId: wav.fileTranscriptId, target: "files", filePath: "Spec/talk transcript.md"})
        const savedText = sys(() => ec.resource.getLocationReference(root + "/Spec/talk transcript.md").getText())
        const left = rows(FILE_JOB, {fileTranscriptId: wav.fileTranscriptId}).length
        const ogg = fileTranscribed(transcripts(A, "transcribe#File", {driveId, path: "Spec/note.ogg"}).fileTranscript.fileTranscriptId)
        const mp3 = withConf("media@enabled", "false", () =>
            fileTranscribed(transcripts(A, "transcribe#File", {driveId, path: "Spec/talk.mp3"}).fileTranscript.fileTranscriptId))
        sys(() => {
            for (const name of ["talk.wav", "note.ogg", "talk.mp3", "talk transcript.md"]) ec.resource.getLocationReference(root + "/Spec/" + name).delete()
            ec.resource.getLocationReference(root + "/Spec").delete()
        })
        cleanFileJobs()
        return {spoken, stranger, second, asked, wav, seen, options, saved, savedText, left, ogg, mp3}
    },
    then({spoken, stranger, second, asked, wav, seen, options, saved, savedText, left, ogg, mp3}) {
        spoken.mediaType == "audio/ogg"
        stranger.reasonCode == "notFound"
        stranger.fileTranscript == null
        second.reasonCode == "transcribeRunning"
        asked.errors == ""
        asked.fileTranscript.state == "pending"
        asked.fileTranscript.fileName == "talk.wav"
        wav.statusId == "CrxDone"
        wav.userId == A
        wav.progress == 1
        wav.turnCount == 2
        wav.title == "Transcript: talk.wav"
        wav.document.startsWith("# Transcript: talk.wav")
        wav.document.includes("\n- File: talk.wav\n")
        wav.document.includes("\n00:00:00 Speaker: Fake transcript of")
        wav.document.includes("\n00:00:02 Speaker: Fake transcript of")
        wav.expireDate != null
        seen.fileTranscript.fileTranscriptId == wav.fileTranscriptId
        seen.fileTranscript.state == "done"
        seen.fileTranscript.document == null
        options.options.kind == "file"
        options.options.pageName == "talk"
        saved.errors == ""
        saved.saved.path == "Spec/talk transcript.md"
        savedText.includes("Speaker: Fake transcript of")
        // saved: the job and its document are gone
        left == 0
        ogg.statusId == "CrxDone"
        ogg.turnCount == 1
        mp3.statusId == "CrxFailed"
        mp3.reasonCode == "notAvailable"
        mp3.errorText.includes("WAV and Ogg Opus")
    }
})

feature("a file's transcript job is its requester's alone; its progress is told by speech to text, and a discarded one stops", {
    requires: ["llm"],
    when() {
        bind("transcribe", STT, "fake:stt")
        const driveId = personalDrive(A)
        const location = driveRoot(driveId) + "/progress.wav"
        sys(() => ec.resource.getLocationReference(location).putBytes(toneWav([[1, 1]])))
        const now = new Date()
        make(FILE_JOB, {fileTranscriptId: P + "DONE", userId: A, driveId, path: "talk.wav", fileName: "talk.wav", statusId: "CrxDone",
            requestedDate: now, endedDate: now, progress: 1, turnCount: 1, title: "Transcript: talk.wav", baseName: "talk", document: "# Transcript: talk.wav\n"})
        make(FILE_JOB, {fileTranscriptId: P + "WAIT", userId: A, driveId, path: "talk.wav", fileName: "talk.wav", statusId: "CrxPending",
            requestedDate: new Date(now.getTime() - 1000), progress: 0})
        make(FILE_JOB, {fileTranscriptId: P + "RUN", userId: A, driveId, path: "progress.wav", fileName: "progress.wav", statusId: "CrxRunning",
            requestedDate: new Date(now.getTime() - 2000), runDate: now, progress: 0})
        const byB = {
            get: transcripts(B, "get#FileTranscript", {fileTranscriptId: P + "DONE"}),
            options: transcripts(B, "get#TranscriptOptions", {fileTranscriptId: P + "DONE"}),
            save: transcripts(B, "save#Transcript", {fileTranscriptId: P + "DONE", target: "files"}),
            discard: transcripts(B, "discard#FileTranscript", {fileTranscriptId: P + "DONE"}),
            latest: transcripts(B, "get#FileTranscript", {}),
        }
        const early = transcripts(A, "save#Transcript", {fileTranscriptId: P + "WAIT", target: "files"})
        ec.user.internalLoginUser(username(A))
        const audio = (progressId) => sys(() => call("org.moqui.call.SpeechServices.transcribe#Audio", {audioLocation: location, mediaType: "audio/wav",
            turns: true, progressService: "org.moqui.call.CallTranscriptServices.note#FileTranscriptProgress", progressId}))
        const told = audio(P + "RUN")
        const progress = rows(FILE_JOB, {fileTranscriptId: P + "RUN"})[0].progress
        const discarded = transcripts(A, "discard#FileTranscript", {fileTranscriptId: P + "RUN"})
        const stopped = audio(P + "RUN")
        sys(() => ec.resource.getLocationReference(location).delete())
        const kept = rows(FILE_JOB, {fileTranscriptId: P + "DONE"}).length
        cleanFileJobs()
        return {byB, early, told, progress, discarded, stopped, kept}
    },
    then({byB, early, told, progress, discarded, stopped, kept}) {
        byB.get.reasonCode == "notFound"
        byB.options.reasonCode == "notFound"
        byB.save.reasonCode == "notFound"
        byB.discard.reasonCode == "notFound"
        byB.latest.fileTranscript.state == null
        early.reasonCode == "notTranscribed"
        told.reasonCode == null
        told.turnList.length == 1
        progress > 0 && progress < 1
        discarded.discarded == true
        stopped.reasonCode == "canceled"
        kept == 1
    }
})

feature("a file's transcript job that waited or ran past a day fails stale; an ended one is deleted at its expiry", {
    when() {
        const day = 86400000
        const now = Date.now()
        const job = (id, statusId, fields) => make(FILE_JOB, Object.assign({fileTranscriptId: P + id, userId: C, driveId: "none", path: "x.wav",
            fileName: "x.wav", statusId, progress: 0}, fields))
        job("OLD_WAIT", "CrxPending", {requestedDate: new Date(now - 2 * day)})
        job("OLD_RUN", "CrxRunning", {requestedDate: new Date(now - 2 * day), runDate: new Date(now - 2 * day)})
        job("NEW_RUN", "CrxRunning", {requestedDate: new Date(now - 60000), runDate: new Date(now - 60000)})
        job("EXPIRED", "CrxDone", {requestedDate: new Date(now - 9 * day), endedDate: new Date(now - 8 * day), expireDate: new Date(now - day), document: "x"})
        job("KEPT", "CrxDone", {requestedDate: new Date(now - day), endedDate: new Date(now - day), expireDate: new Date(now + 6 * day), document: "x"})
        const out = sys(() => call("org.moqui.call.CallTranscriptServices.expire#FileTranscripts", {}))
        const state = id => rows(FILE_JOB, {fileTranscriptId: P + id})[0] || null
        const after = {oldWait: state("OLD_WAIT"), oldRun: state("OLD_RUN"), newRun: state("NEW_RUN"), expired: state("EXPIRED"), kept: state("KEPT")}
        cleanFileJobs()
        return {out, after}
    },
    then({out, after}) {
        out.staleCount >= 2
        out.deletedCount >= 1
        after.oldWait.statusId == "CrxFailed"
        after.oldWait.reasonCode == "stale"
        after.oldWait.expireDate != null
        after.oldRun.statusId == "CrxFailed"
        after.newRun.statusId == "CrxRunning"
        after.expired == null
        after.kept.statusId == "CrxDone"
    }
})

feature("a recording with no speech is transcribed and saved; a drive the host may not write is refused before it is looked at", {
    requires: ["llm"],
    when() {
        bind("transcribe", STT, "fake:stt")
        const started = new Date(Date.now() - 300000)
        make("moqui.call.CallRecording", {callRecordingId: REC2, callSessionId: REC_SESSION, ownerUserId: A, kindEnumId: "CrkPerTrack",
            statusId: "CrsStopped", segmentPeriod: 1, startedDate: started, endedDate: new Date(started.getTime() + 5000)})
        make("moqui.call.CallRecordingTrack", {callRecordingTrackId: P + "T2", callRecordingId: REC2, trackKindEnumId: "CrtAudio",
            source: "microphone", callParticipantId: P + "RP_A", callLegId: P + "RL_A", contentType: "audio/wav"})
        const contentLocation = "dbresource://moqui/call/recording/" + REC2 + "/quiet.wav"
        sys(() => ec.resource.getLocationReference(contentLocation).putBytes(silentWav(2)))
        make("moqui.call.CallRecordingSegment", {callRecordingSegmentId: P + "S2", callRecordingId: REC2, callRecordingTrackId: P + "T2",
            segmentPeriod: 1, segmentSeq: 1, startOffsetMs: 0, durationMs: 2000, fromDate: started, contentLocation, contentType: "audio/wav",
            byteSize: 1, processingStatusId: "CrgStored"})
        transcripts(A, "transcribe#Recording", {callRecordingId: REC2})
        const job = transcribed(REC2)
        const saved = transcripts(A, "save#Transcript", {callRecordingId: REC2, target: "files", filePath: "Spec/quiet.md"})
        const root = driveRoot(personalDrive(A))
        const text = sys(() => ec.resource.getLocationReference(root + "/Spec/quiet.md").getText())
        sys(() => ec.resource.getLocationReference(root + "/Spec/quiet.md").delete())
        const othersDrive = transcripts(A, "save#Transcript", {callRecordingId: REC2, target: "files", saveDriveId: personalDrive(B),
            filePath: "Calls/x.md"})
        const noDrive = transcripts(A, "save#Transcript", {callRecordingId: REC2, target: "files", saveDriveId: P + "NO_DRIVE"})
        return {job, saved, text, othersDrive, noDrive}
    },
    then({job, saved, text, othersDrive, noDrive}) {
        job.transcriptStatusId == "CrxDone"
        job.transcriptTurnCount == 0
        saved.errors == ""
        saved.saved.path == "Spec/quiet.md"
        text.includes("Nothing was said")
        othersDrive.reasonCode == "notFound"
        noDrive.reasonCode == "notFound"
        !noDrive.errors.includes("rootLocation")
    }
})

feature("the save dialog's options are a read: the notes space is named, not made", {
    requires: ["llm"],
    when() {
        const driveId = personalDrive(D)
        sys(() => ec.resource.getLocationReference(driveRoot(driveId) + "/talk.wav").putBytes(silentWav(1)))
        const before = sys(() => ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", "NOTES_" + D).count())
        const options = transcripts(D, "get#TranscriptOptions", {driveId, path: "talk.wav"})
        const after = sys(() => ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", "NOTES_" + D).count())
        sys(() => ec.resource.getLocationReference(driveRoot(driveId) + "/talk.wav").delete())
        return {before, options, after}
    },
    then({before, options, after}) {
        before == 0
        options.errors == ""
        options.options.notesSpaceId == "NOTES_" + D
        options.options.notesSpaceName == "Notes of Transcript D"
        after == 0
    }
})

feature("a file whose sound is over calls/transcript@max-file-mb fails its job before it is read", {
    requires: ["llm"],
    when() {
        bind("transcribe", STT, "fake:stt")
        const driveId = personalDrive(A)
        const location = driveRoot(driveId) + "/long.wav"
        // 40 s of 16 kHz WAV: 1.28 MB
        sys(() => ec.resource.getLocationReference(location).putBytes(silentWav(40)))
        const out = withConf("calls/transcript@max-file-mb", "1", () => withConf("media@enabled", "false", () => {
            const asked = transcripts(A, "transcribe#File", {driveId, path: "long.wav"})
            return {
                file: fileTranscribed(asked.fileTranscript.fileTranscriptId),
                audio: sys(() => call("org.moqui.call.SpeechServices.transcribe#Audio", {audioLocation: location, mediaType: "audio/wav", turns: true})),
            }
        }))
        sys(() => ec.resource.getLocationReference(location).delete())
        cleanFileJobs()
        return out
    },
    then({file, audio}) {
        file.statusId == "CrxFailed"
        file.reasonCode == "tooLarge"
        file.errorText.includes("1 MB")
        file.document == null
        audio.reasonCode == "tooLarge"
    }
})

feature("a voice note's transcript is not one of the captions that expire", {
    when() {
        const old = new Date(Date.now() - 3 * 86400000)
        make("moqui.call.CallTranscript", {callTranscriptId: P + "NOTE", chatAttachmentId: P + "ATTACH", speaker: "Spec", text: "A voice note.",
            statusId: "CtsDone", createdDate: old})
        make("moqui.call.CallTranscript", {callTranscriptId: P + "OLD_CAPTION", callSessionId: theCall.callSessionId, speaker: "Spec",
            text: "An old caption.", statusId: "CtsDone", createdDate: old})
        withConf("calls/captions@retention-days", "1", () => sys(() => call("org.moqui.call.CallRecordingServices.expire#RecordingItem", {itemKind: "captions"})))
        const left = rows("moqui.call.CallTranscript", {callTranscriptId: P + "NOTE"}).length
        const caption = rows("moqui.call.CallTranscript", {callTranscriptId: P + "OLD_CAPTION"}).length
        sys(() => ec.entity.find("moqui.call.CallTranscript").condition("callTranscriptId", P + "NOTE").deleteAll())
        return {left, caption}
    },
    then({left, caption}) {
        left == 1
        caption == 0
    }
})

feature("an ended call's live transcript is saved from its history by a host, while its rows are kept", {
    when() {
        as(A, "org.moqui.call.CallServices.end#Call", theCall)
        const history = as(A, "org.moqui.call.CallServices.find#Calls", {pageSize: 100})
        const row = Array.from(history.callList || []).find(c => c.callSessionId == theCall.callSessionId) || {}
        const hostView = as(A, "org.moqui.call.CallServices.get#Call", theCall)
        const memberView = as(B, "org.moqui.call.CallServices.get#Call", theCall)
        const outsideView = fromOutside(A, () => as(A, "org.moqui.call.CallServices.get#Call", theCall))
        const saved = transcripts(A, "save#Transcript", Object.assign({target: "files", filePath: "Spec/ended.md"}, theCall))
        const member = transcripts(B, "save#Transcript", Object.assign({target: "files"}, theCall))
        const root = driveRoot(personalDrive(A))
        const text = sys(() => ec.resource.getLocationReference(root + "/Spec/ended.md").getText())
        sys(() => ec.resource.getLocationReference(root + "/Spec/ended.md").delete())
        // a call that kept none: no transcript to save
        const none = transcripts(A, "get#TranscriptDocument", {callSessionId: REC_SESSION})
        return {row, hostView, memberView, outsideView, saved, member, text, none}
    },
    then({row, hostView, memberView, outsideView, saved, member, text, none}) {
        row.transcriptSavable == true
        hostView.call.transcriptSavable == true
        memberView.call.transcriptSavable == false
        // a host from outside, who could keep it nowhere
        outsideView.call.transcriptSavable == false
        saved.errors == ""
        text.includes("Shall we start?")
        member.reasonCode == "notFound"
        none.reasonCode == "notKept"
    }
})
