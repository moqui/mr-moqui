// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The rules of a file sent in parts (UploadServices.xml, which has each service's contract; docs/data/Uploads.md). An upload is
// found by its user and their name for it, so nobody reaches another's. Its parts are upload.rs's.
const UPLOAD = "moqui.resource.ResourceUpload"
const S = "org.moqui.resource.UploadServices."
const F = "org.moqui.resource.FileServices."
const RESOURCE = "component://framework/service/org/moqui/resource/"
// nothing is sent of it any more, and a start of its name begins again
const OVER = ["finished", "refused", "cancelled"]
const POLICIES = ["replace", "keepBoth", "skip"]
const {toMillis, nowMillis, json, bytesText} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const {clean, pathWithin, inTrash, hidden, changeReach} = ec.resource.script(RESOURCE + "DrivePaths.js")

const call = (name, parameters) => ec.service.sync().name(name).parameters(parameters).call() || {}
const L = (text, values) => (values ? ec.resource.expand(text, "", values) : ec.l10n.localize(text))
const setting = (name, fallback) => {
    const value = Number(ec.factory.getConfValue("resource-facade/upload-parts@" + name))
    return value > 0 ? value : fallback
}
const partSizes = () => ({partBytes: setting("part-bytes", 8388608), minPartBytes: setting("min-part-bytes", 262144)})
/** Errors of this call, added as messages: whether there are any. */
const failed = () => ec.message.hasError()

/** The current user's upload of that name, null for none. */
function own(uploadId, forUpdate = false) {
    if (!ec.user.userId) throw new Error("No user")
    return ec.entity
        .find(UPLOAD)
        .condition({userId: ec.user.userId, uploadId: String(uploadId)})
        .forUpdate(forUpdate)
        .disableAuthz()
        .one()
}

/** Change the upload's row in a transaction of its own; change(row) answers what this answers. */
const alone = (uploadId, change) =>
    ec.transaction.runRequireNew(null, "Error updating an upload", () => {
        const row = own(uploadId, true)
        return row ? change(row) : null
    })

const answerOf = row => ({
    found: true,
    status: row.status,
    receivedSize: Number(row.receivedSize || 0),
    totalSize: Number(row.totalSize || 0),
    result: row.status === "finished" ? json(row.resultText) : null,
    message: row.refusedText ?? null
})
const NOT_THERE = {found: false, status: null, receivedSize: 0, totalSize: 0, result: null, message: null}

/** The file's path under its folder, '' for one that is none. A '#' is made '_', as in an uploaded file's name. */
function pathOf(given) {
    const text = String(given ?? "").replace(/#/g, "_")
    return text.split("/").includes("..") ? "" : clean(text)
}

/** Where the file goes, as its caller or its target service says: null, with an error, when the user may not put it there. */
function placeOf(upload, isStart) {
    let place = {
        driveId: upload.driveId,
        path: upload.folderPath || "",
        relativePath: upload.relativePath,
        conflictPolicy: upload.conflictPolicy,
        versionNote: upload.versionNote ?? null,
        asInternal: false
    }
    if (upload.targetServiceName) {
        const out = call(upload.targetServiceName, {
            target: json(upload.targetText) || {},
            isStart,
            fileName: upload.fileName,
            relativePath: upload.relativePath,
            contentType: upload.contentType,
            totalSize: Number(upload.totalSize),
            modifiedDate: upload.modifiedDate ?? null
        })
        if (failed()) return null
        place = {
            driveId: out.driveId,
            path: out.path || "",
            relativePath: pathOf(out.relativePath || upload.relativePath),
            conflictPolicy: out.conflictPolicy || place.conflictPolicy,
            versionNote: out.versionNote ?? place.versionNote,
            asInternal: out.asInternal === true
        }
    }
    return place
}

/**
 * What stands against a file of that size there now, as an error, by the rules of FileServices.upload#Resource, which asks
 * them again as it writes: null then, else {drive, existing}.
 */
function checkPlace(place, size) {
    const refuse = text => {
        ec.message.addError(text)
        return null
    }
    const folder = pathWithin(place.path)
    if (folder == null || !place.driveId || inTrash(folder)) return refuse(L("Folder not found"))
    if (!place.relativePath) return refuse(L("The file has no name that can be used"))
    if (!POLICIES.includes(place.conflictPolicy)) throw new Error(`Unknown conflict policy ${place.conflictPolicy}`)
    const lookup = ec.service
        .sync()
        .name(F + "get#DriveAccess")
        .parameters({driveId: place.driveId, path: folder, internal: place.asInternal})
    const access = (place.asInternal ? lookup.disableAuthz() : lookup).call()
    if (!access?.drive || (access.level < 1 && !access.canUpload)) return refuse(L("Folder not found"))
    if (!access.canUpload) return refuse(L("You may not upload to this folder"))
    const drive = access.drive
    const full = folder ? `${folder}/${place.relativePath}` : place.relativePath
    if (inTrash(full) || (drive.storage === "disk" && hidden(full)) || !changeReach(place.driveId, access).mayWrite(full))
        return refuse(L("You may not upload this file to this folder"))
    const root = drive.rootLocation.replace(/\/+$/, "")
    const existing = ec.resource.getLastChange(`${root}/${full}`)
    if (existing && existing.isFile === false) return refuse(L("A folder has the name ${name}", {name: full}))
    const replaces = !!existing && access.canWrite && place.conflictPolicy === "replace"
    const refused = ec.resource
        .script(RESOURCE + "DriveQuota.js")
        .refusal(
            drive,
            size - (replaces ? Number(existing.size) || 0 : 0),
            replaces ? 0 : 1,
            "Upload refused: it would pass the quota of drive"
        )
    if (refused && !(existing && place.conflictPolicy === "skip")) return refuse(refused)
    return {drive, full, existing, skips: !!existing && access.canWrite && place.conflictPolicy === "skip"}
}

/** The error for a file no upload may have, for its size; null for none. */
function tooLarge(name, size) {
    const most = setting("max-bytes", 53687091200)
    if (size > most)
        return L("The file ${name} is over ${size}, the largest that can be uploaded here", {name, size: bytesText(most)})
    // it would be refused once all of it is here
    const scan = attribute => String(ec.factory.getConfValue("resource-facade/malware-scan@" + attribute) || "").trim()
    const scanned = Number(scan("max-bytes")) || 104857600
    if (scan("address") && scan("over-size").toLowerCase() !== "allow" && size > scanned)
        return L("The file ${name} was refused: it is over ${mb} MB, the largest that is checked for malware", {
            name,
            mb: Math.max(1, Math.floor(scanned / 1048576))
        })
    return null
}

function start(p) {
    const refuse = text => {
        ec.message.addError(text)
        return {}
    }
    if (!ec.user.userId) throw new Error("No user")
    const uploadId = String(p.uploadId)
    if (!/^[A-Za-z0-9_.:-]{1,64}$/.test(uploadId)) return refuse(L("An uploadId is up to 64 letters, digits and _ . : -"))
    const size = Number(p.totalSize)
    if (!Number.isSafeInteger(size) || size < 0) return refuse(L("An upload needs its total size"))
    const relativePath = pathOf(p.relativePath || p.fileName)
    const hash = p.contentHash ? String(p.contentHash).toLowerCase() : null
    if (hash && !/^[0-9a-f]{64}$/.test(hash)) return refuse(L("A contentHash is a SHA-256 in hex"))
    const upload = {
        userId: ec.user.userId,
        uploadId,
        fileName: relativePath.split("/").pop().substring(0, 250),
        relativePath,
        contentType: p.contentType ? String(p.contentType).substring(0, 250) : null,
        modifiedDate: Number(p.modifiedDate) > 0 ? Number(p.modifiedDate) : null,
        contentHash: hash,
        totalSize: size,
        driveId: p.driveId ?? null,
        folderPath: p.path ? clean(p.path) : null,
        conflictPolicy: p.conflictPolicy,
        versionNote: p.versionNote ?? null,
        targetServiceName: p.targetServiceName ?? null,
        writtenServiceName: p.writtenServiceName ?? null,
        targetText: p.target ? JSON.stringify(p.target) : null
    }
    const answer = row => ({...answerOf(row), ...partSizes(), expireHours: setting("expire-hours", 72)})
    const large = tooLarge(upload.fileName, size)
    if (large) return refuse(large)
    if (
        String(p.path || "")
            .split("/")
            .includes("..")
    )
        return refuse(L("Folder not found"))
    const place = placeOf(upload, true)
    if (!place) return {}
    const found = checkPlace(place, size)
    if (!found) return {}

    let row = own(uploadId)
    if (row && OVER.includes(row.status)) {
        dropRow(row)
        row = null
    }
    if (row) {
        const same = ["relativePath", "driveId", "folderPath", "targetServiceName", "targetText"].every(
            name => (row[name] ?? null) === (upload[name] ?? null)
        )
        if (!same || Number(row.totalSize) !== size) return refuse(L("This upload is of another file"))
        // what the person answered now for a name that is there, until the file is being put there
        if (row.status === "open")
            row.setAll({
                conflictPolicy: upload.conflictPolicy,
                versionNote: upload.versionNote,
                lastPartDate: ec.user.nowTimestamp
            }).update()
        return answer(row)
    }
    // nothing of it is needed
    if (found.skips) {
        const result = {
            driveId: place.driveId,
            path: found.full,
            name: upload.fileName,
            outcome: "skipped",
            versionName: null,
            more: null
        }
        return {
            status: "finished",
            receivedSize: 0,
            totalSize: size,
            ...partSizes(),
            expireHours: setting("expire-hours", 72),
            result
        }
    }

    const waiting = Array.from(
        ec.entity
            .find(UPLOAD)
            .condition("userId", ec.user.userId)
            .condition("status", "in", ["open", "finishing"])
            .selectField("totalSize")
            .disableAuthz()
            .list()
    )
    const count = setting("max-open", 50)
    if (waiting.length >= count)
        return refuse(L("At most ${count} uploads can be unfinished at once: finish or cancel one first", {count}))
    const most = setting("max-open-bytes", 107374182400)
    if (waiting.reduce((sum, item) => sum + Number(item.totalSize || 0), size) > most)
        return refuse(L("Your unfinished uploads may have ${size} together: finish or cancel one first", {size: bytesText(most)}))

    const parts = call(S + "begin#UploadParts", {rootLocation: found.drive.rootLocation})
    if (failed()) return {}
    row = ec.entity.makeValue(UPLOAD)
    row.setAll({
        ...upload,
        status: "open",
        receivedSize: 0,
        storageKey: parts.storageKey,
        chunkSize: parts.chunkSize,
        draftLocation: parts.draftLocation ?? null,
        startedDate: ec.user.nowTimestamp,
        lastPartDate: ec.user.nowTimestamp
    })
    row.create()
    return answer(row)
}

function send(p) {
    const kept = call(S + "keep#UploadPart", {uploadId: p.uploadId, offset: p.offset, part: p.part})
    if (failed()) return {}
    return {...kept, isWhole: kept.found === true && Number(kept.receivedSize) === Number(kept.totalSize)}
}

function state(p) {
    const row = own(p.uploadId)
    return row ? {...answerOf(row), ...partSizes()} : NOT_THERE
}

function list() {
    if (!ec.user.userId) throw new Error("No user")
    const rows = Array.from(
        ec.entity
            .find(UPLOAD)
            .condition("userId", ec.user.userId)
            .condition("status", "in", ["open", "finishing"])
            .orderBy("startedDate,uploadId")
            .limit(1000)
            .disableAuthz()
            .list()
    )
    return {
        uploadList: rows.map(row => ({
            uploadId: row.uploadId,
            fileName: row.fileName,
            relativePath: row.relativePath,
            totalSize: Number(row.totalSize),
            receivedSize: Number(row.receivedSize),
            modifiedDate: toMillis(row.modifiedDate)
        }))
    }
}

/** Remove an upload's row, with its parts, which go in a transaction of their own: the caller has no lock on the row. */
function dropRow(row) {
    ec.service
        .sync()
        .name(S + "drop#UploadParts")
        .parameters({userId: row.userId, uploadId: row.uploadId})
        .disableAuthz()
        .call()
    if (failed()) return false
    ec.entity.find(UPLOAD).condition({userId: row.userId, uploadId: row.uploadId}).disableAuthz().deleteAll()
    return true
}

/** How long a request that puts the file in its place has it for itself: the scan, and a copy, at 20 MB a second. */
function claimMillis(row) {
    const scan = Number(ec.factory.getConfValue("resource-facade/malware-scan@timeout-seconds")) || 60
    return (120 + scan + Math.ceil(Number(row.totalSize || 0) / 20971520)) * 1000
}

function finish(p) {
    const uploadId = p.uploadId
    // one request at a time; the one that ended with its server is over at claimedUntilDate
    let claimed = false
    const row = alone(uploadId, row => {
        if (OVER.includes(row.status) || Number(row.receivedSize) !== Number(row.totalSize)) return row
        if (row.status === "finishing" && toMillis(row.claimedUntilDate) > Date.now()) return row
        claimed = true
        return row.setAll({status: "finishing", claimedUntilDate: Date.now() + claimMillis(row)}).update()
    })
    if (!row) return NOT_THERE
    if (!claimed) {
        if (row.status === "open") ec.message.addError(L("The file has not arrived whole"))
        return answerOf(row)
    }
    const release = () => {
        alone(uploadId, row => row.status === "finishing" && row.setAll({status: "open", claimedUntilDate: null}).update())
        return {...answerOf(row), status: "open"}
    }
    const refuse = message => {
        const refused = alone(uploadId, row =>
            row.setAll({status: "refused", refusedText: String(message).substring(0, 4000)}).update()
        )
        call(S + "drop#UploadParts", {uploadId})
        return answerOf(refused || row)
    }
    let done = false
    try {
        // it is there already when only the service to tell failed
        if (!row.resultText) {
            const place = placeOf(row, false)
            if (!place || !checkPlace(place, Number(row.totalSize))) return release()
            const opened = call(S + "open#UploadParts", {uploadId})
            if (failed()) return release()
            if (row.contentHash && row.contentHash !== opened.contentHash)
                return refuse(L("The file ${name} did not arrive as it was sent. Send it again", {name: row.fileName}))
            const file = {content: opened.content, fileName: row.fileName}
            // a picture without its metadata is kept in its place, where the deployer asks for that
            const [scan] = ec.resource.script(RESOURCE + "MalwareScan.js").answers([file], `drive ${place.driveId}`)
            if (failed()) return release()
            if (scan.message && scan.tryAgain) {
                ec.message.addError(scan.message)
                return release()
            }
            if (scan.message) return refuse(scan.message)
            call(S + "place#Upload", {uploadId, content: file.content, contentHash: opened.contentHash, place})
            if (failed()) return release()
            // those that a copy was made of, or that were not needed
            call(S + "drop#UploadParts", {uploadId})
            if (failed()) {
                ec.logger.warn(`The parts of upload ${uploadId} of ${row.userId} were not removed: ${ec.message.errorsString}`)
                ec.message.clearErrors()
            }
        }
        call(S + "tell#UploadWritten", {uploadId})
        if (failed()) return release()
        done = true
        return answerOf(own(uploadId))
    } catch (err) {
        if (!done) release()
        throw err
    }
}

function place({uploadId, content, contentHash, place}) {
    const {driveId, path, relativePath, conflictPolicy, versionNote, asInternal} = place
    const writing = ec.service
        .sync()
        .name(F + "upload#Resource")
        .parameters({
            driveId,
            path,
            fileList: [content],
            relativePathList: [relativePath],
            conflictPolicy,
            versionNote,
            asInternal
        })
    const out = (asInternal ? writing.disableAuthz() : writing).call() || {}
    if (failed()) return {}
    const [file] = Array.from(out.uploadedList || [])
    if (!file || file.outcome === "failed") {
        ec.message.addError(`${relativePath}: ${file?.error || L("The upload failed")}`)
        return {}
    }
    const result = {driveId, path: file.path, name: file.name, outcome: file.outcome, versionName: out.versionName ?? null}
    own(uploadId, true)
        ?.setAll({resultText: JSON.stringify(result), contentHash})
        .update()
    return {result}
}

function tell({uploadId}) {
    const row = own(uploadId, true)
    const result = json(row.resultText)
    if (row.writtenServiceName) {
        const out = call(row.writtenServiceName, {
            ...result,
            target: json(row.targetText) || {},
            fileName: row.fileName,
            contentType: row.contentType,
            totalSize: Number(row.totalSize),
            modifiedDate: row.modifiedDate ?? null,
            contentHash: row.contentHash ?? null
        })
        if (failed()) return {}
        result.more = out.more ?? null
    }
    row.setAll({status: "finished", claimedUntilDate: null, resultText: JSON.stringify(result)}).update()
    return {result}
}

function cancel(p) {
    const row = alone(p.uploadId, row => {
        const isPlaced = row.status === "finishing" && toMillis(row.claimedUntilDate) > Date.now()
        return isPlaced || OVER.includes(row.status) ? row : row.setAll({status: "cancelled"}).update()
    })
    if (!row) return {status: null}
    if (row.status === "finished") return {status: "finished"}
    if (row.status === "finishing") {
        ec.message.addError(L("The file is being put in its place. Try again in a minute"))
        return {status: "finishing"}
    }
    dropRow(row)
    return {status: null}
}

function cleanUp() {
    let removedCount = 0
    const before = nowMillis() - setting("expire-hours", 72) * 3600000
    const rows = Array.from(
        ec.entity
            .find(UPLOAD)
            .condition("lastPartDate", "less", String(before))
            .selectField("userId")
            .selectField("uploadId")
            .orderBy("lastPartDate")
            .limit(5000)
            .disableAuthz()
            .list()
    )
    for (const row of rows) {
        ec.message.pushErrors()
        try {
            if (dropRow(row)) removedCount++
            else ec.logger.error(`Could not remove upload ${row.uploadId} of user ${row.userId}: ${ec.message.errorsString}`)
        } catch (err) {
            ec.logger.error(`Could not remove upload ${row.uploadId} of user ${row.userId}: ${err}`)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    return {removedCount}
}
;({start, send, state, list, finish, place, tell, cancel, clean: cleanUp})
