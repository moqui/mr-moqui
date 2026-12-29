// MediaFiles (plans/archive/Media.md §2.5 "Files", §4 Acceptance, M3): business media in Files with the real media helper. A small
// WebM (VP8 and Opus) and an MP3 are uploaded to a drive with media@variants-at-upload on, with a Matroska copy of the
// WebM that a browser may not play; get#Preview answers the video's poster (a JPEG), duration and size and the audio's
// duration and waveform peaks; get#PlaybackVariant answers notReady until a start makes the web-video (WebM) and
// web-audio (MP3) variants on a service worker, then ready, each checked by its first bytes; the Matroska file's variant was made at upload (kept, not made again); and list#Folder shows the
// durations from the probes kept. A copy of the WebM without its metadata (copy#MediaWithoutMetadata) has none of its words. Needs moqui-gpl-helper with its media subcommand at media@helper-command (beside moqui, on
// the PATH, or moqui_conf__media__helper_command=<path>); fixtures in test/fixtures/media (NOTICE there).
// Run when asked: ./moq accept framework --spec MediaFiles
const P = "ACC_MEDIAFILES_"
const ownerId = P + "OWNER"
const driveId = P + "DRIVE"
const root = "dbresource://drive/spec/" + driveId
const F = "org.moqui.resource.FileServices."
const M = "org.moqui.media.MediaServices."
const log = (label, value) => ec.logger.warn("MediaFiles: " + label + " " + JSON.stringify(value))
const fixture = name =>
    ec.resource
        .getLocationReference("component://framework/test/fixtures/media/" + name)
        .openStream()
        .readAllBytes()
const head = (location, count) => {
    const bytes = ec.resource.getLocationReference(location).openStream().readAllBytes()
    return Array.from(bytes.slice(0, count)).map(byte => byte & 0xff)
}
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
function asOwner(action) {
    ec.user.internalLoginUser(ownerId.toLowerCase())
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}
function invoke(name, parameters = {}) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: ownerId, username: ownerId.toLowerCase(), userFullName: "Media owner"})
        make("moqui.security.UserGroup", {userGroupId: P + "USERS", description: "Acceptance media files"})
        make("moqui.security.UserGroupMember", {userGroupId: P + "USERS", userId: ownerId, fromDate: 0})
        make("moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES", description: "Acceptance media file services"})
        for (const verb of ["get#Preview", "get#PlaybackVariant", "list#Folder", "upload#Resource"])
            make("moqui.security.ArtifactGroupMember", {
                artifactGroupId: P + "SERVICES",
                artifactName: F + verb,
                artifactTypeEnumId: "AT_SERVICE",
                inheritAuthz: "Y"
            })
        make("moqui.security.ArtifactAuthz", {
            artifactAuthzId: P + "SERVICES",
            userGroupId: P + "USERS",
            artifactGroupId: P + "SERVICES",
            authzTypeEnumId: "AUTHZT_ALLOW",
            authzActionEnumId: "AUTHZA_ALL"
        })
        make("moqui.resource.ResourceDrive", {
            driveId,
            driveName: "Acceptance media",
            driveKindEnumId: "RdkShared",
            rootLocation: root,
            ownerUserId: ownerId,
            createdDate: ec.user.nowTimestamp
        })
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.factory.waitWorkerPoolEmpty(100)
        for (const name of ["clip.webm", "tone.mp3", "clip.mkv"]) {
            try {
                const ref = ec.resource.getLocationReference(root + "/" + name)
                if (ref.exists) ref.delete()
            } catch (e) {
                log("file not removed", String(e))
            }
        }
        for (const [entityName, conditions] of [
            ["moqui.resource.ResourceRecent", {driveId}],
            ["moqui.resource.ResourceDrive", {driveId}],
            ["moqui.security.ArtifactAuthz", {artifactAuthzId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroupMember", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.UserGroupMember", {userGroupId: P + "USERS"}],
            ["moqui.security.UserGroup", {userGroupId: P + "USERS"}]
        ])
            ec.entity.find(entityName).condition(conditions).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", ownerId).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("the media helper answers", {
    when() {
        return invoke(M + "get#MediaStatus").status
    },
    then(status) {
        log("helper", {state: status.state, helper: status.helperVersion, ffmpeg: status.ffmpeg, reason: status.reason})
        status.found == true
    }
})

feature("an upload's media are previewed with a poster, durations and peaks, and play as web variants", {
    when() {
        const webm = fixture("clip.webm")
        const uploaded = withConf("media@variants-at-upload", "true", () =>
            asOwner(() =>
                invoke(F + "upload#Resource", {
                    driveId,
                    fileList: [webm, fixture("tone.mp3"), webm],
                    relativePathList: ["clip.webm", "tone.mp3", "clip.mkv"]
                })
            )
        )
        // the Matroska file's variant is made on a service worker after the upload
        const waitedFrom = Date.now()
        ec.factory.waitWorkerPoolEmpty(600)
        const atUploadMs = Date.now() - waitedFrom
        const video = asOwner(() => invoke(F + "get#Preview", {driveId, path: "clip.webm", size: 256}))
        const videoAgain = asOwner(() => invoke(F + "get#Preview", {driveId, path: "clip.webm", size: 256}))
        const audio = asOwner(() => invoke(F + "get#Preview", {driveId, path: "tone.mp3"}))
        // a playback variant is never made in the request: asked, then started on a service worker, then asked again
        const before = asOwner(() => invoke(F + "get#PlaybackVariant", {driveId, path: "clip.webm"}))
        const started = ["clip.webm", "tone.mp3"].map(path =>
            asOwner(() => invoke(F + "get#PlaybackVariant", {driveId, path, start: true}))
        )
        const ready = path => {
            for (let tries = 0; tries < 60; tries++) {
                ec.factory.waitWorkerPoolEmpty(50)
                const now = asOwner(() => invoke(F + "get#PlaybackVariant", {driveId, path}))
                if (now.state != "preparing" && now.state != "notReady") return now
            }
            return {state: "timedOut"}
        }
        const webVideo = ready("clip.webm")
        const webAudio = ready("tone.mp3")
        const fromUpload = invoke(M + "get#MediaVariant", {location: root + "/clip.mkv", preset: "web-video"})
        const listed = asOwner(() => invoke(F + "list#Folder", {driveId}))
        const out = {
            before,
            started,
            uploaded,
            atUploadMs,
            video,
            videoAgain,
            audio,
            webVideo,
            webAudio,
            fromUpload,
            listed,
            poster: video.previewLocation ? head(video.previewLocation, 3) : [],
            webVideoHead: webVideo.variantLocation ? head(webVideo.variantLocation, 4) : [],
            webAudioHead: webAudio.variantLocation ? head(webAudio.variantLocation, 3) : []
        }
        log("previews", {
            video: {
                kind: video.kind,
                durationMs: video.durationMs,
                width: video.width,
                height: video.height,
                contentType: video.contentType
            },
            audio: {kind: audio.kind, durationMs: audio.durationMs, peaks: (audio.peaks || []).length},
            before: before.state,
            started: started.map(out => out.state),
            webVideo: {state: webVideo.state, contentType: webVideo.contentType, reasonCode: webVideo.reasonCode},
            webAudio: {state: webAudio.state, contentType: webAudio.contentType, reasonCode: webAudio.reasonCode},
            fromUpload: {made: fromUpload.made, reasonCode: fromUpload.reasonCode},
            atUploadMs
        })
        return out
    },
    then({
        before,
        started,
        uploaded,
        video,
        videoAgain,
        audio,
        webVideo,
        webAudio,
        fromUpload,
        listed,
        poster,
        webVideoHead,
        webAudioHead
    }) {
        uploaded.error == "" && uploaded.uploadedList.every(row => row.outcome == "created")
        // the poster is the helper's JPEG; the WebM is one second of 160x120
        video.error == "" && video.kind == "video" && video.contentType == "image/jpeg"
        poster[0] == 0xff && poster[1] == 0xd8 && poster[2] == 0xff
        video.durationMs >= 900 && video.durationMs <= 1100 && video.width == 160 && video.height == 120
        videoAgain.previewLocation == video.previewLocation && videoAgain.durationMs == video.durationMs
        audio.error == "" && audio.kind == "audio" && audio.durationMs > 0
        audio.peaks.length == 200 && audio.peaks.every(peak => peak >= 0 && peak <= 255) && audio.peaks.some(peak => peak > 0)
        // the web variants by their first bytes: an EBML header, an MP3's ID3 tag or frame sync
        before.error == "" && before.state == "notReady"
        started.every(out => out.error == "" && (out.state == "preparing" || out.state == "ready"))
        webVideo.error == "" && webVideo.state == "ready" && webVideo.contentType == "video/webm"
        webVideoHead.join(",") == "26,69,223,163"
        webAudio.error == "" && webAudio.state == "ready" && webAudio.contentType == "audio/mpeg"
        webAudioHead.join(",") == "73,68,51" || (webAudioHead[0] == 0xff && (webAudioHead[1] & 0xe0) == 0xe0)
        // made at upload, so kept now
        fromUpload.error == "" && fromUpload.variantLocation != null && fromUpload.made == false
        // the listing reads the probes kept by the preview and the upload
        listed.error == ""
        listed.fileList.find(row => row.name == "clip.webm").durationMs == video.durationMs
        listed.fileList.find(row => row.name == "clip.mkv").durationMs > 0
        listed.fileList.find(row => row.name == "tone.mp3").durationMs > 0
    }
})

feature("a copy without metadata is made once asked for, and says nothing of its file", {
    when() {
        const copy = more => invoke(M + "copy#MediaWithoutMetadata", {location: root + "/clip.webm", ...more})
        const says = location => {
            const bytes = ec.resource.getLocationReference(location).openStream().readAllBytes()
            return Array.from(bytes, byte => String.fromCharCode(byte & 0xff))
                .join("")
                .includes("Test clip")
        }
        const before = copy({start: false})
        const started = copy()
        let made = copy()
        for (let tries = 0; tries < 100 && made.reasonCode == "preparing"; tries++) {
            ec.factory.waitWorkerPoolEmpty(50)
            sleep(100)
            made = copy()
        }
        log("copy", {before, started, made})
        return {
            before,
            started,
            made,
            original: says(root + "/clip.webm"),
            copied: made.copyLocation ? says(made.copyLocation) : null
        }
    },
    then({before, started, made, original, copied}) {
        before.reasonCode == "notReady" && before.error == ""
        started.reasonCode == "preparing" || !!started.copyLocation
        made.contentType == "video/webm" && made.error == ""
        original == true
        copied == false
    }
})
