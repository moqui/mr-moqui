// Transcripts of calls in Knowledge or Files (plans/Machine-Learning.md §2.9, D7, D8, D20, D36; CallCaptions.js for the
// live transcript, CallTranscripts.js for the document and the saves): a host keeps a transcript with the recording's
// notice and consent (each leg's notice, the ack policy, a withdrawal and consent again, a phone's key 1), a room's own
// setting, an end-to-end encrypted call refused; the document of kept captions and its access; a recording's legs
// transcribed on the fake engine and merged by time, their rows going with the recording while a saved copy stays; the
// saves to Knowledge and to Files, private to the host, the summary off by default and refused until the host is told
// when its model is not local; a file's transcript, WAV and Ogg Opus in process and any other refused without a media
// helper. The media node's keeping of rows is crates/moqui-host rtc/captions_tests.rs; the helper's route
// speech_audio_tests.rs; the stretches and the timed decode crates/moqui-audio. No model is downloaded.
// Run: ./moq test framework --spec CallTranscript
const P = "TRANSCRIPT_SPEC_"
const A = P + "A"
const B = P + "B"
const C = P + "C"
const NODE = "transcript-spec-node"
const SESSION = "moqui.call.CallSession"
const LEG = "moqui.call.CallLeg"
const CONSENT = "moqui.call.CallTranscriptConsent"
const ENDPOINT = "transcript-spec-away"
const STT = "transcript-spec-stt"
const TTS = "transcript-spec-tts"
const AWAY = "transcript-spec-summary"
const REC_SESSION = P + "REC_SESSION"
const REC = P + "REC"
const REC_ROOT = "dbresource://moqui/call/recording/" + REC

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const username = userId => userId.toLowerCase().replace(/_/g, ".")
// as the screens' transitions call them (authorization off): the services check the user themselves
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
const captions = (userId, verb, parameters) => as(userId, "org.moqui.call.CallCaptionServices." + verb, parameters)
const transcripts = (userId, verb, parameters) => as(userId, "org.moqui.call.CallTranscriptServices." + verb, parameters)
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
    return row
})
const rows = (entityName, fields) => sys(() => Array.from(ec.entity.find(entityName).condition(fields).list()))
const on = (run) => withConf("calls/captions@enabled", "true", run)

/** A speech model: the fake on the built-in engine's local endpoint, bound to feature (plans/Machine-Learning.md §2.6). */
function bind(featureId, modelId, providerModel, endpointId) {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", featureId).deleteAll()
        if (!ec.entity.find("moqui.llm.LlmModel").condition("modelId", modelId).one()) {
            make("moqui.llm.LlmModel", {modelId, endpointId: endpointId || "local", providerModel, tier: "fast"})
        }
        make("moqui.llm.LlmFeatureBinding", {featureId, modelId, reasoningLevel: "none"})
    })
}
function unbind() {
    sys(() => {
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition("modelId", "in", [STT, TTS, AWAY]).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", "in", [STT, TTS, AWAY]).deleteAll()
        ec.entity.find("moqui.llm.LlmEndpoint").condition("endpointId", ENDPOINT).deleteAll()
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
            ec.entity.find(entity).condition("callRecordingId", REC).deleteAll()
        ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", REC).deleteAll()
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
        for (const userId of [A, B, C]) {
            if (!sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()))
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Transcript " + userId.slice(-1), disabled: "N"})
        }
        endAll()
        unbind()
        cleanRecording()
        sys(() => call("org.moqui.call.CallServices.register#MediaNode", {instanceId: NODE, mediaAddress: "127.0.0.1:10000"}))
        const started = as(A, "org.moqui.call.CallServices.start#Call", {calleeUserIdList: [B], idempotencyKey: "transcript-spec-1"})
        as(B, "org.moqui.call.CallServices.answer#Call", {callSessionId: started.callSessionId})
        theCall = {callSessionId: started.callSessionId}
    },
    cleanupSpec() {
        unbind()
        endAll()
        cleanRecording()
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
            const consents = rows(CONSENT, {callSessionId: theCall.callSessionId})
            const seenByB = captions(B, "get#CaptionState", theCall)
            const acked = captions(B, "ack#TranscriptNotice", theCall)
            const withdrawn = captions(B, "withdraw#TranscriptConsent", theCall)
            const again = captions(B, "ack#TranscriptNotice", theCall)
            const history = rows("moqui.call.CallTranscriptConsentHistory", {callSessionId: theCall.callSessionId})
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
            const consent = rows(CONSENT, {callSessionId: theCall.callSessionId, callLegId: leg.callLegId})[0]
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

feature("the kept captions make the document, the keeper's and the hosts' only", {
    when() {
        const at = (seconds) => new Date(Date.now() + seconds * 1000)
        sys(() => {
            const session = ec.entity.find(SESSION).condition("callSessionId", theCall.callSessionId).one()
            session.set("answeredDate", at(-60))
            session.update()
        })
        for (const [seconds, speaker, text] of [[-55, "Transcript A", "Shall we start?"], [-50, "Transcript B", "Yes, the budget first."]]) {
            make("moqui.call.CallTranscript", {callTranscriptId: P + "LIVE" + seconds, callSessionId: theCall.callSessionId,
                callLegId: null, speaker, text, statusId: "CtsDone", createdDate: at(seconds)})
        }
        return {
            mine: transcripts(A, "get#TranscriptDocument", theCall),
            member: transcripts(B, "get#TranscriptDocument", theCall),
            stranger: transcripts(C, "get#TranscriptDocument", theCall),
        }
    },
    then({mine, member, stranger}) {
        mine.errors == ""
        mine.turnCount == 2
        mine.document.startsWith("# Transcript: ")
        mine.document.includes("\n- Date: ")
        mine.document.includes("\n- Duration: ")
        mine.document.includes("\n- People: Transcript A, Transcript B")
        mine.document.includes("\n## Transcript\n")
        mine.document.includes("\n00:00:05 Transcript A: Shall we start?\n")
        mine.document.includes("\n00:00:10 Transcript B: Yes, the budget first.\n")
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

feature("a room keeps a transcript of its calls from a host's bind; not one whose calls are encrypted", {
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
        captions(A, "set#RoomCallTranscript", {chatRoomId, keep: false})
        as(A, "org.moqui.call.CallServices.set#RoomCallEncryption", {chatRoomId, required: true})
        const encrypted = captions(A, "set#RoomCallTranscript", {chatRoomId, keep: true})
        return {byMember, byOwner, bound, kept, encrypted}
    },
    then({byMember, byOwner, bound, kept, encrypted}) {
        byMember.reasonCode == "notAllowed"
        byOwner.keep == true
        bound.errors == ""
        kept.transcriptOn == "Y"
        kept.transcriptUserId == A
        encrypted.reasonCode == "encrypted"
    }
})

feature("a recording's legs are transcribed on the fake engine and merged by time, the speaker by leg", {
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
        const made = transcripts(A, "transcribe#Recording", {callRecordingId: REC})
        const again = transcripts(A, "transcribe#Recording", {callRecordingId: REC})
        const kept = sys(() => Array.from(ec.entity.find("moqui.call.CallTranscript").condition("callRecordingId", REC).orderBy("segment").list()))
        const doc = transcripts(B, "get#TranscriptDocument", {callRecordingId: REC})
        return {stranger, made, again, kept, doc}
    },
    then({stranger, made, again, kept, doc}) {
        stranger.reasonCode == "notFound"
        made.errors == ""
        made.turnCount == 3
        again.turnCount == 3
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
        return {options, page, file, second, space, pageText, fileText, bAccess}
    },
    then({options, page, file, second, space, pageText, fileText, bAccess}) {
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

feature("a summary by a model that is not local is refused until the host was told", {
    requires: ["llm"],
    when() {
        sys(() => {
            make("moqui.llm.LlmEndpoint", {endpointId: ENDPOINT, protocol: "chat-completions", baseUrl: "http://127.0.0.1:9", isLocal: "N"})
            make("moqui.llm.LlmModel", {modelId: AWAY, endpointId: ENDPOINT, providerModel: "summary-test", tier: "fast"})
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

feature("a file's transcript: WAV and Ogg Opus in process, any other refused without a media helper", {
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
        const wav = transcripts(A, "transcribe#File", {driveId, path: "Spec/talk.wav"})
        const ogg = transcripts(A, "transcribe#File", {driveId, path: "Spec/note.ogg"})
        const mp3 = withConf("media@enabled", "false", () => transcripts(A, "transcribe#File", {driveId, path: "Spec/talk.mp3"}))
        const stranger = transcripts(B, "transcribe#File", {driveId, path: "Spec/talk.wav"})
        const saved = transcripts(A, "save#Transcript", {document: wav.document, title: wav.title, target: "files", filePath: "Spec/talk transcript.md"})
        sys(() => {
            for (const name of ["talk.wav", "note.ogg", "talk.mp3", "talk transcript.md"]) ec.resource.getLocationReference(root + "/Spec/" + name).delete()
            ec.resource.getLocationReference(root + "/Spec").delete()
        })
        return {spoken, wav, ogg, mp3, stranger, saved}
    },
    then({spoken, wav, ogg, mp3, stranger, saved}) {
        spoken.mediaType == "audio/ogg"
        wav.errors == ""
        wav.turnCount == 2
        wav.document.startsWith("# Transcript: talk.wav")
        wav.document.includes("\n- File: talk.wav\n")
        wav.document.includes("\n00:00:00 Speaker: Fake transcript of")
        wav.document.includes("\n00:00:02 Speaker: Fake transcript of")
        ogg.errors == ""
        ogg.turnCount == 1
        mp3.reasonCode == "notAvailable"
        mp3.errors.includes("WAV and Ogg Opus")
        stranger.reasonCode == "notFound"
        saved.saved.path == "Spec/talk transcript.md"
    }
})
