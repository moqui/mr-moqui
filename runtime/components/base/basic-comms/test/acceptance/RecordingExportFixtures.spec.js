// The recording export walk's fixtures (test/acceptance/client/RecordingExportWalk, plans/archive/Media.md §2.4, M4): a stopped
// call recording john.doe made of three people, two periods, from the tiny files of fixtures/recording (VP8 WebM cameras
// and a screen share of flat greys, Ogg Opus; made with FFmpeg for this walk). Period 1 (6 s): Ann's camera (a white
// flash at 2.0 s), Bob's camera from 0.5 s with a gap from 1.5 s to 5.0 s, Cy's microphone and no camera (heard in the
// mix, no tile); the mix has a
// tone at 2.0 s. Period 2 (4 s): Cy shares a screen, Ann's camera (a flash at 1.5 s), Bob's camera; the mix a tone at
// 1.5 s. Each file's own timestamps start at 0, as the recorder writes them. Made again on each run.
const SESSION = "REC_WALK_SESSION"
const REC = "REC_WALK_REC"
const ROOT = "dbresource://moqui/call/recording/" + REC
const FIXTURES = "component://basic-comms/test/acceptance/fixtures/recording/"
const PEOPLE = [["ANN", "Ann Lee"], ["BOB", "Bob Ray"], ["CY", "Cy Moss"]]
// track key, kind, source, participant, [file, period, offset, duration]
const TRACKS = [
    ["ANN_CAM", "CrtVideo", "camera", "ANN", [["p1-ann.webm", 1, 0, 6000], ["p2-ann.webm", 2, 0, 4000]]],
    ["BOB_CAM", "CrtVideo", "camera", "BOB", [["p1-bob.webm", 1, 500, 5000], ["p2-bob.webm", 2, 0, 4000]]],
    ["CY_MIC", "CrtAudio", "microphone", "CY", [["p1-cy.ogg", 1, 1000, 5000]]],
    ["CY_SCREEN", "CrtVideo", "screen", "CY", [["p2-screen.webm", 2, 0, 4000]]],
    ["MIX", "CrtMix", null, null, [["p1-mix.ogg", 1, 0, 6000], ["p2-mix.ogg", 2, 0, 4000]]],
]

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}

feature("a stopped recording of three people with a screen share, its files stored, is there for john.doe", {
    when() {
        return sys(() => {
            const owner = ec.entity.find("moqui.security.UserAccount").condition("username", "john.doe").one()
            for (const entity of ["moqui.call.CallRecordingExport", "moqui.call.CallRecordingSegment", "moqui.call.CallRecordingTrack"])
                ec.entity.find(entity).condition("callRecordingId", REC).deleteAll()
            ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", REC).deleteAll()
            ec.entity.find("moqui.call.CallParticipant").condition("callSessionId", SESSION).deleteAll()
            ec.entity.find("moqui.call.CallSession").condition("callSessionId", SESSION).deleteAll()
            ec.resource.getLocationReference(ROOT).delete()
            make("moqui.call.CallSession", {callSessionId: SESSION, kindEnumId: "CskGroup", statusId: "CssEnded",
                startedByUserId: owner.userId, startedDate: ec.user.nowTimestamp, endedDate: ec.user.nowTimestamp})
            for (const [key, name] of PEOPLE) {
                make("moqui.call.CallParticipant", {callParticipantId: "REC_WALK_" + key, callSessionId: SESSION, displayName: name,
                    userId: key === "ANN" ? owner.userId : null, roleEnumId: key === "ANN" ? "CprHost" : "CprMember",
                    admissionStatusId: "CasAdmitted"})
            }
            make("moqui.call.CallRecording", {callRecordingId: REC, callSessionId: SESSION, ownerUserId: owner.userId,
                kindEnumId: "CrkPerTrack", statusId: "CrsStopped", segmentPeriod: 2, startedDate: ec.user.nowTimestamp,
                endedDate: ec.user.nowTimestamp})
            let stored = 0
            for (const [key, trackKindEnumId, source, who, files] of TRACKS) {
                const contentType = trackKindEnumId === "CrtVideo" ? "video/webm" : "audio/ogg"
                make("moqui.call.CallRecordingTrack", {callRecordingTrackId: "REC_WALK_" + key, callRecordingId: REC, trackKindEnumId,
                    source, callParticipantId: who ? "REC_WALK_" + who : null, contentType})
                files.forEach(([file, period, offset, duration], index) => {
                    const location = `${ROOT}/${file}`
                    const source = ec.resource.getLocationReference(FIXTURES + file)
                    ec.resource.getLocationReference(location).putStream(source.openStream(), null)
                    const byteSize = ec.resource.getLocationReference(location).getSize()
                    if (byteSize !== source.getSize()) throw new Error(`${file} was not stored whole: ${byteSize} of ${source.getSize()} bytes`)
                    make("moqui.call.CallRecordingSegment", {callRecordingSegmentId: `REC_WALK_${key}_${index}`, callRecordingId: REC,
                        callRecordingTrackId: "REC_WALK_" + key, callParticipantId: who ? "REC_WALK_" + who : null, segmentPeriod: period,
                        segmentSeq: index + 1, startOffsetMs: offset, durationMs: duration, contentLocation: location, contentType,
                        byteSize, processingStatusId: "CrgStored"})
                    stored++
                })
            }
            return {stored, sizes: Array.from(ec.entity.find("moqui.call.CallRecordingSegment").condition("callRecordingId", REC).list())
                .map(s => Number(s.byteSize))}
        })
    },
    then({stored, sizes}) {
        stored == 8
        sizes.every(size => size > 1000)
    }
})
