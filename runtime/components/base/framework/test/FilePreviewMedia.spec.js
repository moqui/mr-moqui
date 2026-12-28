// Video and audio in Files (plans/archive/Media.md §2.5 "Files", M3): get#Preview's video and audio kinds, get#PlaybackVariant,
// list#Folder's durations from the probe cache only, and upload#Resource's variants at upload, as they are without a
// media helper (none at media@helper-command): a preview answers kind none as before and a variant notAvailable, each
// with no error; a listing shows no duration and never runs a job; an upload is not held up. Access: a file the caller
// cannot view is not found, and the probe cache answers only a caller with authorization disabled. The paths with a
// helper are tested on moqui-media's fake helper (crates/moqui-host/src/media/probe_cache_tests.rs, tests.rs) and with
// the real one in test/acceptance/MediaFiles.spec.js.
// Run: ./moq test framework --spec FilePreviewMedia
const P = "SPEC_FPMEDIA_"
const ownerId = P + "OWNER"
const otherId = P + "OTHER"
const driveId = P + "DRIVE"
const root = "dbresource://drive/spec/" + driveId
const F = "org.moqui.resource.FileServices."
const GRANTED = [
    F + "get#Preview",
    F + "get#PlaybackVariant",
    F + "list#Folder",
    F + "upload#Resource",
    "org.moqui.media.MediaServices.get#CachedProbes"
]
const NO_HELPER = "/nonexistent/spec-fpmedia/moqui-gpl-helper"
// a/b.txt of three bytes
const ZIP = "UEsDBBQAAAAAAAAAIQDwFdaIAwAAAAMAAAAHAAAAYS9iLnR4dGhleVBLAQIUAxQAAAAAAAAAIQDwFdaIAwAAAAMAAAAHAAAAAAAAAAAAAACAAQAAAABhL2IudHh0UEsFBgAAAAABAAEANQAAACgAAAAAAA=="
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
function as(userId, action) {
    ec.user.internalLoginUser(one("moqui.security.UserAccount", {userId}).username)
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
// a text of a preview, and what it is in Spanish
const NO_SUBJECT = {original: "(no subject)", locale: "es"}
const madeRows = []
const noHelper = action => withConf("media@helper-command", NO_HELPER, action)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of [ownerId, otherId])
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
        make("moqui.security.UserGroup", {userGroupId: P + "USERS", description: "Spec media file users"})
        for (const userId of [ownerId, otherId])
            make("moqui.security.UserGroupMember", {userGroupId: P + "USERS", userId, fromDate: 0})
        make("moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES", description: "Spec media file services"})
        for (const artifactName of GRANTED)
            make("moqui.security.ArtifactGroupMember", {
                artifactGroupId: P + "SERVICES",
                artifactName,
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
            driveName: "Spec media files",
            driveKindEnumId: "RdkShared",
            rootLocation: root,
            ownerUserId: ownerId,
            createdDate: ec.user.nowTimestamp
        })
        ec.resource.getLocationReference(root + "/clip.webm").putText("not really a video")
        ec.resource.getLocationReference(root + "/song.mp3").putText("not really audio")
        ec.resource.getLocationReference(root + "/notes.txt").putText("text")
        ec.resource.getLocationReference(root + "/note.eml").putText(
            "From: a@example.com\r\nSubject: Budget\r\nContent-Type: text/html\r\n\r\n<p>Net 30</p>\r\n")
        ec.resource.getLocationReference(root + "/box.mbox").putText("From a@example.com Thu Jan  1 00:00:00 2026\nFrom: a@example.com\n\nHi\n")
        if (!one("moqui.basic.LocalizedMessage", NO_SUBJECT)) {
            make("moqui.basic.LocalizedMessage", Object.assign({localized: "(sin asunto)"}, NO_SUBJECT))
            madeRows.push(["moqui.basic.LocalizedMessage", NO_SUBJECT])
        }
        ec.resource.getLocationReference(root + "/logs.tar").putText("no archive")
        ec.resource.getLocationReference(root + "/one.zip").putBytes(StringUtilities.base64Decode(ZIP))
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        ec.factory.waitWorkerPoolEmpty(50)
        for (const name of ["clip.webm", "song.mp3", "notes.txt", "note.eml", "box.mbox", "logs.tar", "one.zip", "upload.mkv"]) {
            try {
                const ref = ec.resource.getLocationReference(root + "/" + name)
                if (ref.exists) ref.delete()
            } catch (e) {
                log.warn("spec media file not removed: " + e)
            }
        }
        for (const [entityName, conditions] of [
            ...madeRows,
            ["moqui.resource.ResourceRecent", {driveId}],
            ["moqui.resource.ResourceDrive", {driveId}],
            ["moqui.security.ArtifactAuthz", {artifactAuthzId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroupMember", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.UserGroupMember", {userGroupId: P + "USERS"}],
            ["moqui.security.UserGroup", {userGroupId: P + "USERS"}]
        ])
            ec.entity.find(entityName).condition(conditions).deleteAll()
        for (const userId of [ownerId, otherId])
            ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("without a media helper a video or audio preview is none and its playback variant not available, with no error", {
    when() {
        return noHelper(() =>
            as(ownerId, () => ({
                video: invoke(F + "get#Preview", {driveId, path: "clip.webm"}),
                audio: invoke(F + "get#Preview", {driveId, path: "song.mp3"}),
                play: invoke(F + "get#PlaybackVariant", {driveId, path: "clip.webm"}),
                // starting one with no helper starts nothing: the reason comes back at once
                playAudio: invoke(F + "get#PlaybackVariant", {driveId, path: "song.mp3", start: true}),
                notMedia: invoke(F + "get#PlaybackVariant", {driveId, path: "notes.txt"}),
                missing: invoke(F + "get#PlaybackVariant", {driveId, path: "nothing.webm"})
            }))
        )
    },
    then({video, audio, play, playAudio, notMedia, missing}) {
        video.error == "" && video.kind == "none" && video.previewLocation == null && video.durationMs == null
        audio.error == "" && audio.kind == "none" && audio.peaks == null
        play.error == "" && play.state == "unavailable" && play.reasonCode == "notAvailable" && play.variantLocation == null
        // a fixed message: nothing of the server's paths or the helper's words
        !play.message.includes("/") && !play.message.includes("moqui-gpl-helper")
        playAudio.error == "" && playAudio.state == "unavailable" && playAudio.reasonCode == "notAvailable"
        notMedia.error == "" && notMedia.state == "unavailable" && notMedia.reasonCode == "unsupported"
        missing.error.includes("File not found")
    }
})

feature("a file the caller cannot view is not found, and the probe cache answers only a caller that checked its access", {
    when() {
        const sources = [{location: root + "/clip.webm"}]
        return {
            preview: as(otherId, () => invoke(F + "get#Preview", {driveId, path: "clip.webm"})),
            // the reader behind it is no way round it
            mail: as(ownerId, () => invoke(F + "get#Preview", {driveId, path: "note.eml"})),
            mailOther: as(otherId, () => invoke(F + "get#Preview", {driveId, path: "note.eml"})),
            mailRead: as(ownerId, () => invoke("org.moqui.resource.DocumentServices.preview#Document",
                {location: root + "/note.eml", fileName: "note.eml"})),
            // made, and as it is kept
            zips: as(ownerId, () => [1, 2].map(() => invoke(F + "get#Preview", {driveId, path: "one.zip"}))),
            // each in the language of who asks, whoever asked first
            boxes: as(ownerId, () => ["es", "en_US", null].map(locale => {
                ec.user.setLocale(locale)
                return [invoke(F + "get#Preview", {driveId, path: "box.mbox"}).text, "1. " + ec.l10n.localize(NO_SUBJECT.original)]
            })),
            damaged: as(ownerId, () => invoke(F + "get#Preview", {driveId, path: "logs.tar"})),
            play: as(otherId, () => invoke(F + "get#PlaybackVariant", {driveId, path: "clip.webm"})),
            climb: as(ownerId, () => invoke(F + "get#PlaybackVariant", {driveId, path: "../" + driveId + "/clip.webm"})),
            probesOn: as(ownerId, () => invoke("org.moqui.media.MediaServices.get#CachedProbes", {sourceList: sources})),
            probesOff: invoke("org.moqui.media.MediaServices.get#CachedProbes", {sourceList: sources})
        }
    },
    then({preview, mail, mailOther, mailRead, zips, boxes, damaged, play, climb, probesOn, probesOff}) {
        preview.error.includes("File not found") && preview.kind != "video"
        mail.error == "" && mail.kind == "text" && !mail.truncated && !mail.reasonCode
        mail.text == "From: a@example.com\nTo: \nDate: \nSubject: Budget\n\nNet 30"
        mailOther.error.includes("File not found") && mailOther.text == null
        mailRead.error != "" && mailRead.text == null
        zips.every((zip) => zip.kind == "archive" && JSON.stringify(zip.rows) == '[["a/b.txt",3]]' && !zip.truncated)
        boxes.every(([text, line]) => text.endsWith(line)) && boxes[0][1] != boxes[1][1]
        damaged.error == "" && damaged.kind == "none" && damaged.reasonCode == "malformed"
        play.error.includes("File not found") && play.variantLocation == null
        climb.error.includes("File not found")
        probesOn.error.includes("authorization disabled") && probesOn.probeList == null
        probesOff.error == "" && probesOff.probeList.length == 1 && probesOff.probeList[0] == null
    }
})

feature("a folder lists media with no duration until a probe is kept, and an upload with variants at upload is not held up", {
    when() {
        const listed = noHelper(() => as(ownerId, () => invoke(F + "list#Folder", {driveId})))
        const uploaded = noHelper(() =>
            withConf("media@variants-at-upload", "true", () =>
                as(ownerId, () =>
                    invoke(F + "upload#Resource", {
                        driveId,
                        fileList: ["not really a matroska video"],
                        relativePathList: ["upload.mkv"]
                    })
                )
            )
        )
        // the variant job runs on a service worker after the upload, and finds no helper
        ec.factory.waitWorkerPoolEmpty(50)
        return {listed, uploaded, kept: ec.resource.getLocationReference(root + "/upload.mkv").exists}
    },
    then({listed, uploaded, kept}) {
        listed.error == ""
        const clip = listed.fileList.find(row => row.name == "clip.webm")
        clip.fileType == "video" && clip.durationMs == null && clip.width == null
        listed.fileList.find(row => row.name == "song.mp3").fileType == "audio"
        uploaded.error == "" && uploaded.uploadedList.length == 1 && uploaded.uploadedList[0].outcome == "created"
        kept
    }
})
