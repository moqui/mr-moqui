// purge#OldContent and its job purge_OldContent_daily: voicemail, mail and drive files past the days of each go, what a record names, what
// is shared and what is still to be sent stay, and the job removes nothing as shipped (docs/security/Data-Classes.md; OWASP ASVS
// v5.0.0-14.2.7).
// Does not prove: that a message goes from an outside mail server too, which the mail sync's own tests show for a delete.
// Run: ./moq test framework --spec OldContentPurge
const PURGE = "org.moqui.admin.AuditServices.purge#OldContent"
const JOB = "purge_OldContent_daily"
const DAY = 86400000
const ROOT = "dbresource://spec/oldcontent"
const MESSAGE = "moqui.basic.email.EmailMessage"
const VOICEMAIL = "moqui.call.Voicemail"
const TEMPLATE = "moqui.basic.email.EmailTemplate"
const ago = days => new Date(Date.now() - days * DAY)
const find = (entityName, fields) => ec.entity.find(entityName).condition(fields || {}).useCache(false).disableAuthz()
const make = (entityName, fields) => ec.entity.makeValue(entityName).setAll(fields).create()
const OVERLAY = "moqui.maps.MapOverlay"
const own = (entityName, key) => ec.entity.find(entityName).condition(key, "like", "OCP_%").useCache(false).disableAuthz()
const ids = (entityName, key) => Array.from(own(entityName, key).orderBy(key).list()).map(row => row[key].slice(4)).join()
// as the job runs it, with nobody signed in
const purge = parameters => {
    ec.user.logoutUser()
    const removed = ec.service.sync().name(PURGE).parameters(parameters).disableAuthz().call()?.recordsRemovedMap
    const error = ec.message.getErrorsString()
    ec.message.clearErrors()
    ec.user.internalLoginUser("john.doe")
    return {removed, error}
}
const there = path => ec.resource.getLocationReference(ROOT + "/" + path).exists
const clean = () => {
    ec.message.clearErrors()
    own("moqui.security.user.NotificationMessageUser", "notificationMessageId").deleteAll()
    own("moqui.security.user.NotificationMessage", "notificationMessageId").deleteAll()
    own(TEMPLATE, "emailTemplateId").deleteAll()
    own("moqui.basic.email.EmailMessageAttachment", "emailMessageAttachmentId").deleteAll()
    own(MESSAGE, "emailMessageId").deleteAll()
    own("moqui.call.CallTranscript", "callTranscriptId").deleteAll()
    own(VOICEMAIL, "voicemailId").deleteAll()
    own("moqui.call.VoicemailBox", "voicemailBoxId").deleteAll()
    own("moqui.resource.ResourceShare", "resourceShareId").deleteAll()
    own("moqui.maps.MapOverlayTiles", "overlayId").deleteAll()
    own(OVERLAY, "overlayId").deleteAll()
    own("moqui.resource.ResourceDriveRecordFolder", "driveId").deleteAll()
    own("moqui.resource.ResourceTrash", "driveId").deleteAll()
    own("moqui.resource.ResourceDrive", "driveId").deleteAll()
    if (ec.resource.getLocationReference(ROOT).exists) ec.resource.makeChangeSet("dbresource://spec").delete("oldcontent").commit(null)
}

function makeVoicemail() {
    make("moqui.call.VoicemailBox", {voicemailBoxId: "OCP_BOX"})
    for (const [id, days, folder] of [["OLD", 4000, "inbox"], ["TRASHED", 4000, "trash"], ["NAMED", 4000, "inbox"], ["NEW", 1, "inbox"]]) {
        ec.resource.getLocationReference(ROOT + "/audio/" + id + ".ogg").putText(id)
        make(VOICEMAIL, {voicemailId: "OCP_" + id, voicemailBoxId: "OCP_BOX", receivedDate: ago(days), folder, statusId: "VmsStored",
            audioLocation: ROOT + "/audio/" + id + ".ogg"})
        make("moqui.call.CallTranscript", {callTranscriptId: "OCP_" + id, voicemailId: "OCP_" + id})
    }
    make(TEMPLATE, {emailTemplateId: "OCP_AUDIO", bodyScreenLocation: ROOT + "/audio/NAMED.ogg"})
}
function makeMail() {
    const mail = (id, fields) => make(MESSAGE, {emailMessageId: "OCP_" + id, statusId: "ES_RECEIVED", subject: id, ...fields})
    mail("OLD", {receivedDate: ago(4000), messageDate: ago(4000)})
    mail("SENT", {sentDate: ago(4000), statusId: "ES_SENT"})
    mail("NAMED", {receivedDate: ago(4000)})
    mail("FILE", {receivedDate: ago(4000)})
    mail("DRAFT", {messageDate: ago(4000), statusId: "ES_DRAFT"})
    mail("LATER", {sentDate: ago(4000), messageDate: ago(1)})
    mail("UNDATED", {})
    mail("NEW", {receivedDate: ago(1)})
    for (const id of ["OLD", "FILE"]) {
        ec.resource.getLocationReference(ROOT + "/mail/" + id + ".txt").putText(id)
        make("moqui.basic.email.EmailMessageAttachment", {emailMessageAttachmentId: "OCP_" + id, emailMessageId: "OCP_" + id,
            attachmentLocation: ROOT + "/mail/" + id + ".txt"})
    }
    // a record of another package that names a message, and one that names a message's file
    make("moqui.security.user.NotificationMessage", {notificationMessageId: "OCP_NOTE"})
    make("moqui.security.user.NotificationMessageUser", {notificationMessageId: "OCP_NOTE", userId: ec.user.userId, emailMessageId: "OCP_NAMED"})
    make("moqui.screen.ScreenDocument", {screenLocation: "OCP_SCREEN", docIndex: 1, docLocation: ROOT + "/mail/FILE.txt"})
}
const DRIVE_ROOT = ROOT + "/drive"
// old, but for the last: an overlay's file and its tiles, and one in a folder of records, are named by their paths in the drive
const HELD = ["named.txt", "shared/in.txt", "area.geojson", "area.tiles", "orders/1/in.txt"]
const FILES = ["old.txt", "sub/old.txt", ...HELD, "new.txt"]
function makeDrive() {
    for (const name of FILES) ec.resource.getLocationReference(DRIVE_ROOT + "/" + name).putText(name)
    make("moqui.resource.ResourceDrive", {driveId: "OCP_DRIVE", driveName: "Old content", driveKindEnumId: "RdkShared", rootLocation: DRIVE_ROOT,
        ownerUserId: ec.user.userId})
    make("moqui.resource.ResourceShare", {resourceShareId: "OCP_SHARE", driveId: "OCP_DRIVE", path: "shared", isDirectory: "Y", userId: ec.user.userId,
        permissionEnumId: "RspView"})
    make(TEMPLATE, {emailTemplateId: "OCP_FILE", bodyScreenLocation: DRIVE_ROOT + "/named.txt"})
    make(OVERLAY, {overlayId: "OCP_MAP", ownerUserId: ec.user.userId, driveId: "OCP_DRIVE", path: "area.geojson"})
    make("moqui.maps.MapOverlayTiles", {overlayId: "OCP_MAP", tilesPath: "area.tiles"})
    make("moqui.resource.ResourceDriveRecordFolder", {driveId: "OCP_DRIVE", folderPath: "orders/*"})
    // the files' last change, as if long ago
    const old = Array.from(ec.entity.find("moqui.resource.DbResource").condition("filename", "in", ["old.txt", "named.txt", "in.txt", "area.geojson", "area.tiles"]).disableAuthz().list())
        .map(row => row.resourceId)
    ec.entity.find("moqui.resource.DbResourceFileHistory").condition("resourceId", "in", old).disableAuthz().updateAll({versionDate: ago(4000)})
    return FILES.map(name => Number(ec.resource.getLastChange(DRIVE_ROOT + "/" + name).date) < ago(3650).getTime())
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        clean()
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        clean()
    }
})

feature("the job ships paused, with no days of any kind, and removes nothing until both are changed", {
    when() {
        const job = find("moqui.service.job.ServiceJob", {jobName: JOB}).one()
        const days = Array.from(find("moqui.service.job.ServiceJobParameter", {jobName: JOB}).orderBy("parameterName").list()).map(
            row => row.parameterName + "=" + row.parameterValue
        )
        const none = purge({})
        return {job, days, none, person: (() => {
            ec.artifactExecution.enableAuthz()
            try {
                ec.service.sync().name(PURGE).parameters({mailDays: 1}).call()
                return ec.message.getErrorsString()
            } finally {
                ec.message.clearErrors()
                ec.artifactExecution.disableAuthz()
            }
        })()}
    },
    then({job, days, none, person}) {
        job.paused == "Y"
        days.join() == "driveFileDays=0,mailDays=0,voicemailDays=0"
        none.removed == {} && none.error == ""
        person.includes(JOB)
    }
})

feature("what is past its days goes with its parts; what a record names or is shared, a draft and what is newer stay", {
    when() {
        makeVoicemail()
        makeMail()
        const dates = makeDrive()
        // one run for the three, which reads every entity's fields
        const result = purge({voicemailDays: 3650, mailDays: 3650, driveFileDays: 3650})
        find("moqui.screen.ScreenDocument", {screenLocation: "OCP_SCREEN"}).deleteAll()
        return {
            result,
            dates,
            voicemail: ids(VOICEMAIL, "voicemailId"),
            texts: ids("moqui.call.CallTranscript", "callTranscriptId"),
            audio: ["OLD", "TRASHED", "NAMED", "NEW"].filter(id => there("audio/" + id + ".ogg")).join(),
            mail: ids(MESSAGE, "emailMessageId"),
            attachments: ids("moqui.basic.email.EmailMessageAttachment", "emailMessageAttachmentId"),
            files: FILES.filter(name => there("drive/" + name)).join(),
            trash: Array.from(find("moqui.resource.ResourceTrash", {driveId: "OCP_DRIVE"}).orderBy("path").list()).map(row => row.path).join()
        }
    },
    then({result, dates, voicemail, texts, audio, mail, attachments, files, trash}) {
        result.error == ""
        // voicemail, in the inbox or the trash; one whose audio a record names stays
        result.removed[VOICEMAIL] == 2
        [voicemail, texts, audio] == ["NAMED,NEW", "NAMED,NEW", "NAMED,NEW"]
        // mail: a record names NAMED, and the attachment of FILE
        result.removed[MESSAGE] >= 2
        mail == "DRAFT,FILE,LATER,NAMED,NEW,UNDATED"
        attachments == "FILE"
        // files, by their last change, to the drive's trash
        dates.filter(isOld => !isOld).length == 1 && dates.at(-1) == false
        result.removed["moqui.resource.ResourceDrive"] == 2
        files == [...HELD, "new.txt"].join()
        trash == "old.txt,sub/old.txt"
    }
})
