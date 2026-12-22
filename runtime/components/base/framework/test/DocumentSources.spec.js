// A linked document is read under its parent's rights, including a follow-up after a file change.
// No mutable "opened" marker or location is needed by a read.
const DRIVE = "SPEC_DOCUMENT_SOURCE"
const ROOT = "dbresource://drive/spec/" + DRIVE
const key = {kind: "drive", driveId: DRIVE, path: "quote.txt"}
const service = "org.moqui.resource.DocumentSourceServices.open#DocumentSource"
const read = source => ec.service.sync().name(service).parameters({source}).call()
const ref = () => ec.resource.getLocationReference(ROOT + "/" + key.path)
function admin(run) {
    const off = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!off) ec.artifactExecution.enableAuthz() }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        admin(() => {
            const row = ec.entity.makeValue("moqui.resource.ResourceDrive")
            row.setFields({driveId: DRIVE, driveName: "Spec prices", driveKindEnumId: "RdkShared",
                rootLocation: ROOT, ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp}, true, null, null)
            row.create()
            ref().putText("Price")
            if (ec.search.isAvailable() && ec.search.indexExists({documentType: "MoquiDriveFile"}))
                call("org.moqui.resource.FileServices.index#DriveFiles", {driveId: DRIVE, pathList: [key.path], extractMissing: false})
        })
    },
    setup() { ec.user.internalLoginUser("john.doe"); ec.artifactExecution.enableAuthz() },
    cleanupSpec() {
        admin(() => {
            if (ref().exists) ref().delete()
            ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", DRIVE).deleteAll()
        })
    }
})

feature("reads exact drive bytes, rejects path overrides and never writes recent files", {
    when() {
        const found = ec.service.sync().name("org.moqui.resource.DocumentSourceServices.find#DocumentFiles").parameter("text", "quote.txt").call()
        const hit = Array.from(found.files).find(row => row.driveId === DRIVE)
        const result = read(key)
        const denied = ["../quote.txt", ".trash/quote.txt", "quote.txt#01", "/quote.txt", "other.txt"]
            .map(path => read({...key, path}).reasonCode)
        denied.push(read({...key, location: ROOT + "/quote.txt"}).reasonCode)
        const unknown = read({kind: "location", location: ROOT + "/quote.txt"})
        const recent = admin(() => ec.entity.find("moqui.resource.ResourceRecent").condition("driveId", DRIVE).count())
        return {result, denied, unknown, recent, hit}
    },
    then({result, denied, unknown, recent, hit}) {
        hit.path == key.path && hit.location == null && hit.name == "quote.txt"
        result.fileName == "quote.txt"
        Array.from(result.contentBytes) == [80, 114, 105, 99, 101]
        result.location == null
        denied.every(reason => reason === "unavailable")
        unknown.reasonCode == "unavailable"
        recent == 0
    }
})

feature("a completed transcript is available only for the same source content", {
    when() {
        const source = {kind: "transcript", fileTranscriptId: DRIVE}
        admin(() => {
            const row = ec.entity.makeValue("moqui.call.CallFileTranscript")
            row.setFields({fileTranscriptId: DRIVE, driveId: DRIVE, path: key.path, userId: ec.user.userId,
                statusId: "CrxDone", document: "00:00:00 A: Costs", sourceTag: ec.resource.getContentAddress(ROOT + "/" + key.path).tag,
                expireDate: new Date(Date.now() + 86400000)}, true, null, null)
            row.create()
        })
        try {
            const first = read(source)
            admin(() => ref().putText("Change"))
            return {first, stale: read(source)}
        } finally {
            admin(() => {
                ref().putText("Price")
                ec.entity.find("moqui.call.CallFileTranscript").condition("fileTranscriptId", DRIVE).deleteAll()
            })
        }
    },
    then({first, stale}) {
        first.text == "00:00:00 A: Costs"
        stale.reasonCode == "unavailable" && stale.text == null
    }
})
