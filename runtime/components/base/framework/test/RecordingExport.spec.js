// A call recording's export and playback variants (org.moqui.call.CallRecordingServices export#Recording,
// get#RecordingVariant; plans/archive/Media.md §2.4, M4): the recording's access rule holds (its owner and the call's hosts may
// export, anyone else gets "not found"); a full personal drive refuses an export up front (quotaFull); with no media
// helper an export is refused notAvailable and a playback variant answers notAvailable, so the page offers the files;
// compose#Recording is only for a caller that checked access; and deleting the recording removes its exports, a file
// already saved to the owner's Files staying there; an export that fails is marked failed, one that will not end is
// failed by the hourly job, a user has one export at a time, and a video of more people with a camera than a video
// lays out is refused (tooManyPeople). The recording's rows are made here; the composing itself is the
// helper's (moqui-gpl-helper tests/media.rs) and the Compose request moqui-host's (src/media/compose_tests.rs).
// Run: ./moq test framework --spec RecordingExport
const P = "REC_EXP_"
const OWNER = P + "OWNER"
const HOST = P + "HOST"
const GUEST = P + "GUEST"
const STRANGER = P + "STRANGER"
const OUTSIDER = P + "OUTSIDER"
const SESSION = P + "SESSION"
const REC = P + "REC"
const ROOT = "dbresource://moqui/call/recording/" + REC
const EXPORT = "moqui.call.CallRecordingExport"
const CROWD = P + "CROWD"
const callAccess = ec.resource.script("component://framework/test/CallAccess.js")

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entityName, fields) => sys(() => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    if (fields.createdDate != null) row.set("createdDate", fields.createdDate)
    row.create()
})
const username = userId => userId.toLowerCase().replace(/_/g, ".")
// as the Recordings screen's transitions call them (authorization off): the services check the user's access themselves
function as(userId, name, parameters) {
    ec.user.internalLoginUser(username(userId))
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
const personalDrive = userId => sys(() => ec.service.sync().name("org.moqui.resource.FileServices.ensure#PersonalDrive")
    .parameter("userId", userId).call().driveId)
function setQuota(userId, quotaBytes) {
    sys(() => {
        const drive = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", personalDrive(userId)).one()
        drive.set("quotaBytes", quotaBytes)
        drive.update()
    })
}
function cleanup() {
    sys(() => {
        for (const entity of [EXPORT, "moqui.call.CallRecordingSegment", "moqui.call.CallRecordingTrack"])
            ec.entity.find(entity).condition("callRecordingId", "in", [REC, CROWD]).deleteAll()
        ec.entity.find(EXPORT).condition("userId", OWNER).deleteAll()
        ec.entity.find("moqui.call.CallRecording").condition("callRecordingId", "in", [REC, CROWD]).deleteAll()
        ec.entity.find("moqui.call.CallParticipant").condition("callSessionId", SESSION).deleteAll()
        ec.entity.find("moqui.call.CallSession").condition("callSessionId", SESSION).deleteAll()
        ec.resource.getLocationReference(ROOT).delete()
    })
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        cleanup()
        // in a group, as staff are, but for OUTSIDER: who is in none is from outside and has no drive
        sys(() => ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: P + "STAFF", description: "Spec: exports calls"}).createOrUpdate())
        for (const userId of [OWNER, HOST, GUEST, STRANGER, OUTSIDER]) {
            if (sys(() => ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one())) continue
            make("moqui.security.UserAccount", {userId, username: username(userId), userFullName: "Export " + userId.slice(P.length), disabled: "N"})
            if (userId !== OUTSIDER) make("moqui.security.UserGroupMember", {userGroupMemberId: userId, userGroupId: P + "STAFF", userId, fromDate: 0})
        }
        sys(() => callAccess.grant(OWNER))
        make("moqui.call.CallSession", {callSessionId: SESSION, kindEnumId: "CskGroup", statusId: "CssEnded", startedByUserId: OWNER})
        const roles = {[OWNER]: "CprHost", [HOST]: "CprHost", [OUTSIDER]: "CprHost", [GUEST]: "CprMember"}
        for (const [userId, roleEnumId] of Object.entries(roles))
            make("moqui.call.CallParticipant", {callParticipantId: P + "P_" + userId.slice(P.length), callSessionId: SESSION, userId,
                roleEnumId, admissionStatusId: "CasAdmitted", displayName: "Export " + userId.slice(P.length)})
        make("moqui.call.CallRecording", {callRecordingId: REC, callSessionId: SESSION, ownerUserId: OWNER, kindEnumId: "CrkPerTrack",
            statusId: "CrsStopped", segmentPeriod: 1, startedDate: ec.user.nowTimestamp})
        // the owner's camera and the mix, one period of a minute
        const tracks = [["CAM", "CrtVideo", "camera", "video/webm", "webm"], ["MIX", "CrtMix", null, "audio/ogg", "ogg"]]
        for (const [key, trackKindEnumId, source, contentType, extension] of tracks) {
            make("moqui.call.CallRecordingTrack", {callRecordingTrackId: P + key, callRecordingId: REC, trackKindEnumId, source,
                callParticipantId: key === "MIX" ? null : P + "P_OWNER", contentType})
            const contentLocation = `${ROOT}/${key}.${extension}`
            sys(() => ec.resource.getLocationReference(contentLocation).putText("a recording export spec's segment"))
            make("moqui.call.CallRecordingSegment", {callRecordingSegmentId: P + key, callRecordingId: REC, callRecordingTrackId: P + key,
                segmentPeriod: 1, segmentSeq: 1, startOffsetMs: 0, durationMs: 60000, contentLocation, contentType, byteSize: 34,
                processingStatusId: "CrgStored"})
        }
        // no helper, whatever this runtime has
        setConf("media@enabled", "false")
    },
    cleanupSpec() {
        cleanup()
        ec.user.internalLoginUser("john.doe")
    }
})

feature("only the recording's owner and the call's hosts may export it; anyone else gets \"not found\"", {
    when() {
        return {
            owner: as(OWNER, "export#Recording", {callRecordingId: REC}),
            host: as(HOST, "export#Recording", {callRecordingId: REC, exportKind: "audio"}),
            guest: as(GUEST, "export#Recording", {callRecordingId: REC}),
            stranger: as(STRANGER, "export#Recording", {callRecordingId: REC}),
            outsider: as(OUTSIDER, "export#Recording", {callRecordingId: REC}),
            rows: sys(() => ec.entity.find(EXPORT).condition("callRecordingId", REC).count())
        }
    },
    then({owner, host, guest, stranger, outsider, rows}) {
        // a host from outside has no drive that it could go to
        outsider.reasonCode == "notAllowed" && outsider.errors.includes("cannot keep files on this server")
        // the owner and a host pass the access rule and meet the missing helper
        owner.reasonCode == "notAvailable"
        host.reasonCode == "notAvailable"
        owner.errors.includes("not available")
        guest.reasonCode == "notFound"
        stranger.reasonCode == "notFound"
        stranger.errors.includes("Recording not found")
        rows == 0
    }
})

feature("a personal drive with no room for the export refuses it before any job", {
    when() {
        setQuota(OWNER, 1000)
        const full = as(OWNER, "export#Recording", {callRecordingId: REC})
        const fullAudio = as(OWNER, "export#Recording", {callRecordingId: REC, exportKind: "audio"})
        setQuota(OWNER, null)
        return {full, fullAudio, roomy: as(OWNER, "export#Recording", {callRecordingId: REC})}
    },
    then({full, fullAudio, roomy}) {
        full.reasonCode == "quotaFull"
        full.errors.includes("not enough room")
        fullAudio.reasonCode == "quotaFull"
        roomy.reasonCode == "notAvailable"
    }
})

feature("with no media helper a playback variant is not available, and only for those who may read the recording", {
    when() {
        return {
            owner: as(OWNER, "get#RecordingVariant", {callRecordingSegmentId: P + "MIX", preset: "web-audio"}),
            host: as(HOST, "get#RecordingVariant", {callRecordingSegmentId: P + "CAM", preset: "web-video"}),
            stranger: as(STRANGER, "get#RecordingVariant", {callRecordingSegmentId: P + "MIX"})
        }
    },
    then({owner, host, stranger}) {
        owner.reasonCode == "notAvailable"
        !owner.location
        owner.errors == ""
        host.reasonCode == "notAvailable"
        stranger.reasonCode == "notFound"
    }
})

feature("compose#Recording is only for a caller that checked the recording's access", {
    when() {
        ec.user.internalLoginUser(username(OWNER))
        let enabled = {}
        const wasDisabled = ec.artifactExecution.disableAuthz()
        ec.artifactExecution.enableAuthz()
        try {
            enabled = ec.service.sync().name("org.moqui.media.MediaServices.compose#Recording")
                .parameters({manifest: "{}", outputLocation: "runtime://tmp/spec.webm"}).call() || {}
        } catch (err) {
            enabled = {thrown: String(err.message || err)}
        } finally {
            ec.message.clearErrors()
            if (wasDisabled) ec.artifactExecution.disableAuthz()
        }
        const internal = sys(() => ec.service.sync().name("org.moqui.media.MediaServices.compose#Recording")
            .parameters({manifest: "{\"periods\":[]}", outputLocation: "runtime://tmp/spec.webm"}).call()) || {}
        ec.message.clearErrors()
        return {enabled, internal}
    },
    then({enabled, internal}) {
        enabled.reasonCode == "notAllowed" || !!enabled.thrown
        internal.reasonCode == "notAvailable"
    }
})

feature("a pending export wakes the drain as its requester and reaches the media availability check", {
    when() {
        const callRecordingExportId = P + "WAKE"
        make(EXPORT, {callRecordingExportId, callRecordingId: REC, userId: OWNER, exportKind: "video", layout: "grid",
            format: "webm", statusId: "CrePending", progress: 0, durationMs: 60000, createdDate: ec.user.nowTimestamp})
        const job = () => sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", callRecordingExportId).one())
        ec.user.internalLoginUser(username(OWNER))
        ec.artifactExecution.push("component://basic-comms/screen/BasicComms.xml", "AT_XML_SCREEN", "AUTHZA_VIEW", true)
        try {
            call("org.moqui.call.CallRecordingServices.wake#RecordingExport", {callRecordingExportId})
        } finally {
            ec.artifactExecution.pop()
        }
        const until = Date.now() + 5000
        while (["CrePending", "CreRunning"].includes(job()?.statusId) && Date.now() < until) sleep(20)
        const row = job()
        sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", callRecordingExportId).deleteAll())
        return {statusId: row.statusId, reasonCode: row.reasonCode}
    },
    then({statusId, reasonCode}) {
        statusId == "CreFailed"
        reasonCode == "notAvailable"
    }
})

feature("a user has one export at a time, and a video of more people with a camera than it lays out is refused", {
    when() {
        // seventeen people with a camera at once, and the mix
        make("moqui.call.CallRecording", {callRecordingId: CROWD, callSessionId: SESSION, ownerUserId: OWNER, kindEnumId: "CrkPerTrack",
            statusId: "CrsStopped", segmentPeriod: 1, startedDate: ec.user.nowTimestamp})
        for (let n = 0; n <= 17; n++) {
            const mix = n === 17
            make("moqui.call.CallRecordingTrack", {callRecordingTrackId: `${CROWD}_${n}`, callRecordingId: CROWD,
                trackKindEnumId: mix ? "CrtMix" : "CrtVideo", source: mix ? null : "camera", callParticipantId: mix ? null : `${CROWD}_P${n}`})
            make("moqui.call.CallRecordingSegment", {callRecordingSegmentId: `${CROWD}_${n}`, callRecordingId: CROWD,
                callRecordingTrackId: `${CROWD}_${n}`, segmentPeriod: 1, segmentSeq: 1, startOffsetMs: 0, durationMs: 1000,
                contentLocation: `${ROOT}/CAM.webm`, contentType: mix ? "audio/ogg" : "video/webm", byteSize: 34, processingStatusId: "CrgStored"})
        }
        const crowdVideo = as(OWNER, "export#Recording", {callRecordingId: CROWD})
        const crowdAudio = as(OWNER, "export#Recording", {callRecordingId: CROWD, exportKind: "audio"})
        // one of the owner's exports waiting: another, of any recording, is refused
        make(EXPORT, {callRecordingExportId: P + "WAITING", callRecordingId: CROWD, userId: OWNER, exportKind: "audio",
            statusId: "CrePending", progress: 0, durationMs: 1000, createdDate: ec.user.nowTimestamp})
        const second = as(OWNER, "export#Recording", {callRecordingId: REC})
        const host = as(HOST, "export#Recording", {callRecordingId: REC})
        sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", P + "WAITING").deleteAll())
        return {crowdVideo, crowdAudio, second, host}
    },
    then({crowdVideo, crowdAudio, second, host}) {
        crowdVideo.reasonCode == "tooManyPeople"
        crowdAudio.reasonCode == "notAvailable"
        second.reasonCode == "exportRunning"
        // another user's export is theirs to ask for
        host.reasonCode == "notAvailable"
    }
})

feature("an export that fails is marked failed with its reason and what it wrote removed", {
    when() {
        // as the drain hands it over: claimed, running
        make(EXPORT, {callRecordingExportId: P + "CLAIMED", callRecordingId: REC, userId: OWNER, exportKind: "video", layout: "grid",
            format: "webm", statusId: "CreRunning", progress: 0, durationMs: 60000, createdDate: ec.user.nowTimestamp,
            startedDate: ec.user.nowTimestamp})
        const ran = as(OWNER, "run#RecordingExport", {callRecordingExportId: P + "CLAIMED"})
        const row = sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", P + "CLAIMED").one())
        const drive = sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", personalDrive(OWNER)).one())
        const written = row.path ? sys(() => ec.resource.getLocationReference(`${drive.rootLocation}/${row.path}`).getExists()) : false
        // not run twice
        const again = as(OWNER, "run#RecordingExport", {callRecordingExportId: P + "CLAIMED"})
        sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", P + "CLAIMED").deleteAll())
        return {ran, statusId: row.statusId, reasonCode: row.reasonCode, ended: !!row.endedDate, written, again}
    },
    then({ran, statusId, reasonCode, ended, written, again}) {
        ran.reasonCode == "notAvailable"
        statusId == "CreFailed"
        reasonCode == "notAvailable"
        ended
        written == false
        !again.reasonCode
    }
})

feature("the hourly job fails the exports that will not end", {
    when() {
        const twoDaysAgo = new Date(Date.now() - 2 * 86400000)
        const minuteAgo = new Date(Date.now() - 60000)
        make(EXPORT, {callRecordingExportId: P + "STUCK", callRecordingId: REC, userId: OWNER, exportKind: "video", statusId: "CreRunning",
            progress: 0.3, durationMs: 60000, createdDate: twoDaysAgo, startedDate: twoDaysAgo})
        make(EXPORT, {callRecordingExportId: P + "FORGOTTEN", callRecordingId: REC, userId: OWNER, exportKind: "audio", statusId: "CrePending",
            progress: 0, durationMs: 60000, createdDate: twoDaysAgo})
        make(EXPORT, {callRecordingExportId: P + "FRESH", callRecordingId: REC, userId: HOST, exportKind: "audio", statusId: "CreRunning",
            progress: 0.1, durationMs: 60000, createdDate: minuteAgo, startedDate: minuteAgo})
        sys(() => ec.service.sync().name("org.moqui.call.CallRecordingServices.expire#Recordings").call())
        ec.message.clearErrors()
        const state = id => sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", P + id).one())
        const result = {stuck: state("STUCK"), forgotten: state("FORGOTTEN"), fresh: state("FRESH")}
        sys(() => ec.entity.find(EXPORT).condition("callRecordingExportId", "in", [P + "STUCK", P + "FORGOTTEN", P + "FRESH"]).deleteAll())
        return {stuck: [result.stuck.statusId, result.stuck.reasonCode], forgotten: [result.forgotten.statusId, result.forgotten.reasonCode],
            fresh: result.fresh.statusId}
    },
    then({stuck, forgotten, fresh}) {
        stuck[0] == "CreFailed"
        stuck[1] == "stale"
        forgotten[0] == "CreFailed"
        forgotten[1] == "stale"
        fresh == "CreRunning"
    }
})

feature("deleting the recording removes its exports; a file already saved stays in its owner's Files", {
    when() {
        const driveId = personalDrive(OWNER)
        const drive = sys(() => ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one())
        const saved = `${drive.rootLocation}/Call recordings/Export spec.webm`
        sys(() => ec.resource.getLocationReference(saved).putText("an exported recording"))
        make(EXPORT, {callRecordingExportId: P + "DONE", callRecordingId: REC, userId: OWNER, exportKind: "video", statusId: "CreDone",
            progress: 1, driveId, path: "Call recordings/Export spec.webm", byteSize: 21, createdDate: ec.user.nowTimestamp})
        make(EXPORT, {callRecordingExportId: P + "RUNNING", callRecordingId: REC, userId: OWNER, exportKind: "audio",
            statusId: "CreRunning", progress: 0.4, createdDate: ec.user.nowTimestamp})
        const listed = as(OWNER, "get#RecordingExports", {callRecordingId: REC})
        const notTheirs = as(HOST, "get#RecordingExports", {callRecordingId: REC})
        const file = as(OWNER, "get#ExportFile", {callRecordingExportId: P + "DONE"})
        const otherFile = as(HOST, "get#ExportFile", {callRecordingExportId: P + "DONE"})
        // the running export's next progress line hears it is gone
        const goingOn = as(OWNER, "note#ExportProgress", {callRecordingExportId: P + "RUNNING", fraction: 0.5})
        const deleted = as(OWNER, "delete#Recording", {callRecordingId: REC})
        const cancelled = as(OWNER, "note#ExportProgress", {callRecordingExportId: P + "RUNNING", fraction: 0.6})
        return {listed, notTheirs, file, otherFile, goingOn, deleted, cancelled,
            rows: sys(() => ec.entity.find(EXPORT).condition("callRecordingId", REC).count()),
            kept: sys(() => ec.resource.getLocationReference(saved).getExists()),
            segment: sys(() => ec.resource.getLocationReference(ROOT + "/MIX.ogg").getExists()),
            saved}
    },
    then({listed, notTheirs, file, otherFile, goingOn, deleted, cancelled, rows, kept, segment, saved}) {
        listed.exportList.length == 2
        listed.exportList.find(x => x.callRecordingExportId == P + "DONE").fileName == "Export spec.webm"
        listed.exportList.find(x => x.callRecordingExportId == P + "RUNNING").state == "running"
        notTheirs.exportList.length == 0
        file.location == saved
        otherFile.reasonCode == "notFound"
        goingOn.cancel == false
        deleted.deleted == true
        cancelled.cancel == true
        rows == 0
        kept == true
        segment == false
    }
})
