// A transcript saved to Files and to Knowledge (plans/archive/Machine-Learning.md §2.9, §4 Acceptance, M8): a
// two-person call's recording, each person's track spoken by the real text to speech model (Qwen3-TTS, as Ogg Opus, the
// recorder's format), is transcribed by the real speech to text model (Qwen3-ASR, the batch transcribe binding) leg by
// leg and merged by time, then saved by its host to their Files and to a Knowledge space; both are private to the host,
// and the words come back with the right speaker in the right order. Needs qwen3-asr-0.6b and
// qwen3-tts-0.6b-customvoice at ml@models-location, which an acceptance run resolves against the checkout's runtime
// (runtime/models by default), not the scratch runtime it boots in. Without them it is reported skipped, with why
// (MOQUI_ACCEPT_REQUIRE_MODELS=1 fails instead). The transcript is a job of the transcripts' drain: the spec waits for
// it. Run when asked: ./moq accept framework --spec CallTranscriptSaved
const P = "ACC_TRANSCRIPT_"
const HOST = P + "HOST"
const GUEST = P + "OTHER"
const SESSION = P + "SESSION"
const REC = P + "REC"
const ROOT = "dbresource://moqui/call/recording/" + REC
const ASR = "qwen3-asr-0.6b"
const TTS = "qwen3-tts-0.6b-customvoice"
const SAID = {
    [HOST]: "Let us meet on Tuesday morning to plan the garden.",
    [GUEST]: "Tuesday works for me, and I will bring the seeds.",
}
const callAccess = ec.resource.script("component://framework/test/CallAccess.js")
const log = (label, value) => ec.logger.warn("CallTranscriptSaved: " + label + " " + JSON.stringify(value))
/** The recording's transcript job once it ended (done or failed), or as it is after ten minutes. */
function transcribed(callRecordingId) {
    const until = Date.now() + 600000
    let job = null
    while (Date.now() < until) {
        job = sys(() => ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", callRecordingId).one())
        if (!job || ["CrxDone", "CrxFailed"].includes(job.transcriptStatusId)) break
        sleep(250)
    }
    return job ? {status: job.transcriptStatusId, turnCount: job.transcriptTurnCount, errorText: job.transcriptErrorText} : null
}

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
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
})
const location = String(ec.factory.getConfValue("ml@models-location") || "")
const modelsHere = [ASR, TTS].every(id => {
    const dir = location.startsWith("/") ? location : ec.factory.getRuntimePath() + "/" + location
    return ec.resource.getLocationReference("file:" + dir + "/" + id).getExists()
})
function cleanup() {
    sys(() => {
        for (const entity of ["moqui.call.CallTranscript", "moqui.call.CallRecordingSegment", "moqui.call.CallRecordingTrack"])
            ec.entity.find(entity).condition("callRecordingId", REC).deleteAll()
        ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", REC).deleteAll()
        ec.entity.find("moqui.call.CallParticipant").condition("callSessionId", SESSION).deleteAll()
        ec.entity.find("moqui.call.CallSession").condition("callSessionId", SESSION).deleteAll()
        const folder = ec.resource.getLocationReference(ROOT)
        if (folder.getExists()) for (const file of folder.getDirectoryEntries()) file.delete()
        folder.delete()
        ec.entity.find("moqui.llm.LlmFeatureBinding").condition("modelId", "in", [P + "ASR", P + "TTS"]).deleteAll()
        ec.entity.find("moqui.llm.LlmModel").condition("modelId", "in", [P + "ASR", P + "TTS"]).deleteAll()
    })
}

spec({
    stepwise: true,
    setupSpec() {
        if (!modelsHere) {
            const why = `${ASR} and ${TTS} are not at ml@models-location (${location})`
            if (System.getProperty("MOQUI_ACCEPT_REQUIRE_MODELS") === "1") throw new Error("CallTranscriptSaved needs its models: " + why)
            skip(why)
        }
        cleanup()
        for (const userId of [HOST, GUEST]) {
            if (!sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()))
                make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: userId === HOST ? "Hana Host" : "Omar Other", disabled: "N"})
            // of the organization: an account in no group is one from outside, which keeps no files and notes of its own
            sys(() => callAccess.grant(userId))
        }
        sys(() => {
            for (const [featureId, modelId, providerModel] of [["transcribe", P + "ASR", ASR], ["speak", P + "TTS", TTS]]) {
                ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", featureId).deleteAll()
                make("moqui.llm.LlmModel", {modelId, llmEndpointId: "local", providerModel, tier: "fast"})
                make("moqui.llm.LlmFeatureBinding", {featureId, modelId, reasoningLevel: "none"})
            }
        })
    },
    cleanupSpec() {
        if (modelsHere) cleanup()
        ec.user.internalLoginUser("john.doe")
    }
})

let made = null

feature("a two-person call's recording is transcribed by the real models, leg by leg and merged by time", {
    when() {
        const started = new Date(Date.now() - 600000)
        make("moqui.call.CallSession", {callSessionId: SESSION, kindEnumId: "CskDirect", statusId: "CssEnded", startedByUserId: HOST})
        make("moqui.call.CallRecording", {callRecordingId: REC, callSessionId: SESSION, ownerUserId: HOST, kindEnumId: "CrkPerTrack",
            statusId: "CrsStopped", segmentPeriod: 1, startedDate: started, endedDate: new Date(started.getTime() + 30000)})
        // the host speaks first, the other from 8 s: each a leg's own Ogg Opus track, as the recorder writes them
        const spoken = {}
        for (const [userId, offset] of [[HOST, 0], [GUEST, 8000]]) {
            const key = userId.slice(P.length)
            make("moqui.call.CallParticipant", {callParticipantId: P + "P_" + key, callSessionId: SESSION, userId,
                roleEnumId: userId === HOST ? "CprHost" : "CprMember", admissionStatusId: "CasAdmitted", displayName: userId === HOST ? "Hana Host" : "Omar Other"})
            make("moqui.call.CallRecordingTrack", {callRecordingTrackId: P + "T_" + key, callRecordingId: REC, trackKindEnumId: "CrtAudio",
                source: "microphone", callParticipantId: P + "P_" + key, callLegId: P + "L_" + key, contentType: "audio/ogg"})
            const audio = as(HOST, "org.moqui.call.SpeechServices.speak#Text", {text: SAID[userId], format: "ogg-opus", timeoutSeconds: 300, allowInTransaction: true})
            spoken[key] = {mediaType: audio.mediaType, durationMs: audio.durationMs, reasonCode: audio.reasonCode || null}
            if (!audio.audio) throw new Error(`${key}'s speech was not made: ${audio.reasonCode} ${audio.errorText || ""} ${audio.errors}`)
            const contentLocation = `${ROOT}/${key}.ogg`
            sys(() => ec.resource.getLocationReference(contentLocation).putBytes(audio.audio))
            make("moqui.call.CallRecordingSegment", {callRecordingSegmentId: P + "S_" + key, callRecordingId: REC, callRecordingTrackId: P + "T_" + key,
                segmentPeriod: 1, segmentSeq: 1, startOffsetMs: offset, durationMs: audio.durationMs, fromDate: new Date(started.getTime() + offset),
                contentLocation, contentType: "audio/ogg", byteSize: audio.audio.length, processingStatusId: "CrgStored"})
        }
        const begun = Date.now()
        made = as(HOST, "org.moqui.call.CallTranscriptServices.transcribe#Recording", {callRecordingId: REC})
        const job = transcribed(REC)
        const tookMs = Date.now() - begun
        const kept = sys(() => Array.from(ec.entity.find("moqui.call.CallTranscript").condition("callRecordingId", REC).orderBy("segment").list())
            .map(t => ({speaker: t.speaker, offsetMs: t.offsetMs, text: t.text})))
        log("spoken", spoken)
        log("transcribed", {tookMs, made, job, kept})
        return {spoken, made, job, kept}
    },
    then(out) {
        out.spoken.HOST.mediaType == "audio/ogg"
        out.made.errors == ""
        out.made.transcript.state == "pending"
        out.job.status == "CrxDone"
        out.kept.length >= 2
        out.kept[0].speaker == "Hana Host"
        out.kept[out.kept.length - 1].speaker == "Omar Other"
        out.kept[out.kept.length - 1].offsetMs >= 7000
        out.kept[0].text.toLowerCase().includes("tuesday")
        out.kept[out.kept.length - 1].text.toLowerCase().includes("seed")
    }
})

feature("the host saves it to their Files and to a Knowledge space, each private to them", {
    when() {
        const file = as(HOST, "org.moqui.call.CallTranscriptServices.save#Transcript", {callRecordingId: REC, target: "files"})
        const page = as(HOST, "org.moqui.call.CallTranscriptServices.save#Transcript", {callRecordingId: REC, target: "knowledge"})
        const root = sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", file.saved.driveId).one().rootLocation)
        const fileText = sys(() => ec.resource.getLocationReference(root + "/" + file.saved.path).getText())
        const pageText = sys(() => ec.service.sync().name("org.moqui.resource.WikiServices.get#WikiPageReference")
            .parameters({wikiSpaceId: page.saved.wikiSpaceId, pagePath: page.saved.pagePath}).call()?.pageReference?.getText() || "")
        const otherFile = as(GUEST, "org.moqui.resource.FileServices.get#DriveAccess", {driveId: file.saved.driveId, path: file.saved.path})
        const space = sys(() => ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", page.saved.wikiSpaceId).one())
        const otherPage = sys(() => ec.entity.find("moqui.resource.wiki.WikiSpaceUser").condition({wikiSpaceId: page.saved.wikiSpaceId, userId: GUEST}).count())
        log("saved", {file: file.saved, page: page.saved})
        log("document", fileText)
        return {file, page, fileText, pageText, otherFile, space, otherPage}
    },
    then(out) {
        out.file.errors == ""
        out.file.saved.path.startsWith("Calls/")
        out.page.errors == ""
        out.page.saved.wikiSpaceId == "NOTES_" + HOST
        new RegExp("\\n00:00:0\\d Hana Host: .*tuesday", "i").test(out.fileText)
        new RegExp("\\n00:00:0\\d Omar Other: .*seed", "i").test(out.fileText)
        out.fileText.includes("- People: Hana Host, Omar Other")
        out.pageText.includes("Omar Other: ")
        out.otherFile.level == 0
        out.space.restrictView == "Y"
        out.otherPage == 0
    }
})
