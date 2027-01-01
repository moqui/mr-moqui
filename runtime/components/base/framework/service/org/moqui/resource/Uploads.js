// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The rules of a file sent in parts (UploadServices.xml, which has each service's contract; docs/data/Uploads.md). An upload is
// found by its user and their name for it, so nobody reaches another's. Its parts are upload.rs's.
const UPLOAD = "moqui.resource.ResourceUpload"
const LOCK = "moqui.resource.ResourceUploadLock"
const S = "org.moqui.resource.UploadServices."
const F = "org.moqui.resource.FileServices."
const RESOURCE = "component://framework/service/org/moqui/resource/"
// nothing is sent of it any more, and a start of its name begins again
const OVER = ["finished", "refused", "cancelled"]
const UNFINISHED = ["open", "finishing", "waiting"]
const NAME = /^[A-Za-z0-9_.:-]{1,64}$/
const NOTHING = "nothing"
const POLICIES = ["replace", "keepBoth", "skip"]
const {toMillis, nowMillis, json, bytesText, dec} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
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

/**
 * Hold everyone else who asks for lockId until this transaction ends. The row is for this alone, as a lock on a drive's or an
 * account's own row would wait for, and could deadlock with, every write of a row that refers to it.
 */
function exclusive(lockId) {
    const held = () => ec.entity.find(LOCK).condition("lockId", lockId).forUpdate(true).disableAuthz().one()
    if (held()) return
    try {
        ec.transaction.runRequireNew(null, "Error making an upload lock", () =>
            ec.entity.makeValue(LOCK).setAll({lockId, createdDate: ec.user.nowTimestamp}).create()
        )
    } catch (err) {
        // another made it meanwhile
        ec.message.clearErrors()
    }
    if (!held()) throw new Error("No upload lock " + lockId)
}

/** Change the upload's row in a transaction of its own; change(row) answers what this answers. */
const alone = (uploadId, change) =>
    ec.transaction.runRequireNew(null, "Error updating an upload", () => {
        const row = own(uploadId, true)
        return row ? change(row) : null
    })

// message: why it was refused, or why it is not in its place yet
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
        isArchive: upload.isArchive === "Y",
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
            isArchive: place.isArchive,
            asInternal: out.asInternal === true
        }
    }
    return place
}

/** What is at a location, to know it again: the storage's name for its content, or NOTHING. */
const tagOf = (location, existing) =>
    !existing
        ? NOTHING
        : ec.resource.getContentAddress(location)?.tag || [existing.size, existing.versionName, toMillis(existing.date)].join(" ")

/**
 * The conflict policy at the end: what came to the place since the start, or was changed there, is not what the person said
 * to replace, and is kept beside the file.
 */
const policyNow = (row, conflictPolicy, location, existing) =>
    conflictPolicy === "replace" && existing && tagOf(location, existing) !== row.foundTag ? "keepBoth" : conflictPolicy

/** What place() is told of a file. */
const itemOf = (row, place, found) => ({
    relativePath: place.relativePath,
    conflictPolicy: place.conflictPolicy,
    location: found.location,
    foundTag: row.foundTag
})

/**
 * What stands against a file of that size there now, as an error, by the rules of FileServices.upload#Resource, which asks
 * them again as it writes: null then, else {drive, full, location, existing, skips}. known keeps what the files of a group have in
 * common, and counts them together toward the quota. row is that of an upload that ends, whose replace is for what was there
 * at its start alone.
 */
function checkPlace(place, size, known = {}, row = null) {
    const refuse = text => {
        ec.message.addError(text)
        return null
    }
    const folder = pathWithin(place.path)
    if (folder == null || !place.driveId || inTrash(folder)) return refuse(L("Folder not found"))
    if (!place.relativePath) return refuse(L("The file has no name that can be used"))
    if (!POLICIES.includes(place.conflictPolicy)) throw new Error(`Unknown conflict policy ${place.conflictPolicy}`)
    const once = (key, read) => (Object.hasOwn(known, key) ? known[key] : (known[key] = read()))
    const access = once(`access ${place.driveId} ${place.asInternal} ${folder}`, () => {
        const lookup = ec.service
            .sync()
            .name(F + "get#DriveAccess")
            .parameters({driveId: place.driveId, path: folder, internal: place.asInternal})
        return (place.asInternal ? lookup.disableAuthz() : lookup).call()
    })
    if (!access?.drive || (access.level < 1 && !access.canUpload)) return refuse(L("Folder not found"))
    if (!access.canUpload) return refuse(L("You may not upload to this folder"))
    if (place.isArchive && !access.canWrite) return refuse(L("You may not change this folder"))
    const drive = access.drive
    const full = folder ? `${folder}/${place.relativePath}` : place.relativePath
    if (inTrash(full) || (drive.storage === "disk" && hidden(full)) || !changeReach(place.driveId, access).mayWrite(full))
        return refuse(L("You may not upload this file to this folder"))
    const root = drive.rootLocation.replace(/\/+$/, "")
    const location = `${root}/${full}`
    // an archive is not kept itself, so what has its name is not in its way
    const existing = place.isArchive ? null : ec.resource.getLastChange(location)
    if (existing && existing.isFile === false) return refuse(L("A folder has the name ${name}", {name: full}))
    const policy = row ? policyNow(row, place.conflictPolicy, location, existing) : place.conflictPolicy
    const replaces = !!existing && access.canWrite && policy === "replace"
    const quota = once(`quota ${place.driveId}`, () => ({used: {}, bytes: 0, files: 0}))
    const bytes = quota.bytes + size - (replaces ? Number(existing.size) || 0 : 0)
    const files = quota.files + (replaces ? 0 : 1)
    const refused = ec.resource
        .script(RESOURCE + "DriveQuota.js")
        .refusal(drive, bytes, files, "Upload refused: it would pass the quota of drive", quota.used)
    if (refused && !(existing && place.conflictPolicy === "skip")) return refuse(refused)
    const skips = !!existing && access.canWrite && place.conflictPolicy === "skip"
    if (!skips) Object.assign(quota, {bytes, files})
    return {drive, full, location, existing, skips}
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
    if (!NAME.test(uploadId)) return refuse(L("An uploadId is up to 64 letters, digits and _ . : -"))
    const size = Number(p.totalSize)
    if (!Number.isSafeInteger(size) || size < 0) return refuse(L("An upload needs its total size"))
    const relativePath = pathOf(p.relativePath || p.fileName)
    const uploadGroupId = p.uploadGroupId ? String(p.uploadGroupId) : null
    if (uploadGroupId && !NAME.test(uploadGroupId)) return refuse(L("An uploadId is up to 64 letters, digits and _ . : -"))
    const hash = p.contentHash ? String(p.contentHash).toLowerCase() : null
    if (hash && !/^[0-9a-f]{64}$/.test(hash)) return refuse(L("A contentHash is a SHA-256 in hex"))
    const upload = {
        userId: ec.user.userId,
        uploadId,
        uploadGroupId,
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
        isArchive: p.isArchive === true ? "Y" : null,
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

    // one start of a user at a time: the limits count what the one before it began, and an equal one finds its row
    exclusive("user " + ec.user.userId)
    let row = own(uploadId)
    if (row && OVER.includes(row.status)) {
        dropRow(row)
        row = null
    }
    if (row) {
        const same = ["relativePath", "driveId", "folderPath", "targetServiceName", "targetText", "isArchive"].every(
            name => (row[name] ?? null) === (upload[name] ?? null)
        )
        // said both times, and not the same: another content, whatever its size
        const isOther = (was, is) => was != null && is != null && was !== is
        if (
            !same ||
            Number(row.totalSize) !== size ||
            isOther(toMillis(row.modifiedDate), upload.modifiedDate) ||
            (row.status === "open" && !row.resultText && row.contentSize == null && isOther(row.contentHash, hash))
        )
            return refuse(L("This upload is of another file"))
        // what the person answered now for a name that is there, until the file is being put there
        const answered = {
            uploadGroupId,
            refusedText: null,
            conflictPolicy: upload.conflictPolicy,
            versionNote: upload.versionNote,
            lastPartDate: ec.user.nowTimestamp
        }
        if (!p.isContinued) answered.foundTag = tagOf(found.location, found.existing)
        if (hash && row.status === "open" && !row.contentHash) answered.contentHash = hash
        return answer(
            alone(uploadId, row => (["open", "waiting"].includes(row.status) ? row.setAll(answered).update() : row)) || row
        )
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

    // one that is whole and waits for its group takes room, and is no longer sent
    const totals = Array.from(
        ec.entity
            .find(UPLOAD + "Totals")
            .condition("userId", ec.user.userId)
            .condition("status", "in", UNFINISHED)
            .disableAuthz()
            .list()
    )
    const sum = (list, name) => list.reduce((all, row) => all + dec(row[name] ?? 0).toNumber(), 0)
    const count = setting("max-open", 50)
    if (
        sum(
            totals.filter(row => row.status !== "waiting"),
            "uploadCount"
        ) >= count
    )
        return refuse(L("At most ${count} uploads can be unfinished at once: finish or cancel one first", {count}))
    const most = setting("max-open-bytes", 107374182400)
    if (sum(totals, "totalSize") + size > most)
        return refuse(L("Your unfinished uploads may have ${size} together: finish or cancel one first", {size: bytesText(most)}))

    const parts = call(S + "begin#UploadParts", {rootLocation: found.drive.rootLocation})
    if (failed()) return {}
    // there for all before the lock is let go
    return answer(
        ec.transaction.runRequireNew(null, "Error making an upload", () =>
            ec.entity
                .makeValue(UPLOAD)
                .setAll({
                    ...upload,
                    status: "open",
                    foundTag: tagOf(found.location, found.existing),
                    receivedSize: 0,
                    storageKey: parts.storageKey,
                    chunkSize: parts.chunkSize,
                    draftLocation: parts.draftLocation ?? null,
                    startedDate: ec.user.nowTimestamp,
                    lastPartDate: ec.user.nowTimestamp
                })
                .create()
        )
    )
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
            .condition("status", "in", UNFINISHED)
            .orderBy("startedDate,uploadId")
            .limit(10000)
            .disableAuthz()
            .list()
    )
    return {
        uploadList: rows.map(row => ({
            uploadId: row.uploadId,
            uploadGroupId: row.uploadGroupId ?? null,
            status: row.status,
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
    ec.transaction.runRequireNew(null, "Error removing an upload", () =>
        ec.entity.find(UPLOAD).condition({userId: row.userId, uploadId: row.uploadId}).disableAuthz().deleteAll()
    )
    return true
}

/** How long a request that puts files in their place has them for itself: a scan, and a copy of all, at 20 MB a second. */
function claimMillis(rows) {
    const scan = Number(ec.factory.getConfValue("resource-facade/malware-scan@timeout-seconds")) || 60
    const bytes = rows.reduce((sum, row) => sum + Number(row.totalSize || 0), 0)
    // an archive is unpacked to 4 GB at most before it is known how much there is to write
    const unpacking = rows.some(row => row.isArchive === "Y") ? 300 : 0
    return (120 + scan + unpacking + Math.ceil(bytes / 20971520 + rows.length / 10)) * 1000
}

/** Whether the row is still this request's: one whose time ran out may have been taken by another. */
const isMine = (row, claimKey) => row.status === "finishing" && row.claimKey === claimKey

/** Take back what a request had for itself: the upload is open, all of it kept, with why it is not in its place, or null. */
const release = (uploadId, claimKey, message = null, status = "open") =>
    alone(uploadId, row =>
        isMine(row, claimKey)
            ? row.setAll({status, claimedUntilDate: null, refusedText: message && String(message).substring(0, 4000)}).update()
            : row
    )

/** The errors there are, taken off the messages. */
function takeErrors() {
    const text = ec.message.errorsString
    ec.message.clearErrors()
    return text
}

/** Remove the parts a copy was made of, or that were not needed. */
function dropParts(row) {
    call(S + "drop#UploadParts", {uploadId: row.uploadId})
    if (failed()) ec.logger.warn(`The parts of upload ${row.uploadId} of ${row.userId} were not removed: ${takeErrors()}`)
}

function finish(p) {
    const uploadId = p.uploadId
    // one request at a time; the one that ended with its server is over at claimedUntilDate
    let claimed = false
    const claimKey = ec.user.randomString(20)
    const row = alone(uploadId, row => {
        if (OVER.includes(row.status) || Number(row.receivedSize) !== Number(row.totalSize)) return row
        // checked already, and put in its place with its group
        if (row.status === "waiting" && row.uploadGroupId) return row
        if (row.status === "finishing" && toMillis(row.claimedUntilDate) > Date.now()) return row
        claimed = true
        return row
            .setAll({status: "finishing", refusedText: null, claimKey, claimedUntilDate: Date.now() + claimMillis([row])})
            .update()
    })
    if (!row) return NOT_THERE
    if (!claimed) {
        if (row.status === "open") ec.message.addError(L("The file has not arrived whole"))
        return answerOf(row)
    }
    const giveBack = () => {
        release(uploadId, claimKey)
        return {...answerOf(row), status: "open"}
    }
    const refuse = message => {
        const refused = alone(uploadId, row =>
            isMine(row, claimKey)
                ? row.setAll({status: "refused", refusedText: String(message).substring(0, 4000)}).update()
                : row
        )
        if (refused?.status !== "refused") return answerOf(refused || row)
        call(S + "drop#UploadParts", {uploadId})
        return answerOf(refused || row)
    }
    let done = false
    try {
        // it is there already when only the service to tell failed
        if (!row.resultText) {
            const place = placeOf(row, false)
            const found = place && checkPlace(place, Number(row.totalSize), {}, row)
            if (!found) return giveBack()
            const opened = call(S + "open#UploadParts", {uploadId})
            if (failed()) return giveBack()
            if (row.contentHash && row.contentHash !== opened.contentHash)
                return refuse(L("The file ${name} did not arrive as it was sent. Send it again", {name: row.fileName}))
            const file = {content: opened.content, fileName: row.fileName}
            // a picture without its metadata is kept in its place, where the deployer asks for that
            const [scan] = ec.resource.script(RESOURCE + "MalwareScan.js").answers([file], `drive ${place.driveId}`)
            if (failed()) return giveBack()
            if (scan.message && scan.tryAgain) {
                ec.message.addError(scan.message)
                return giveBack()
            }
            if (scan.message) return refuse(scan.message)
            if (place.isArchive) {
                const trees = ec.resource.script(RESOURCE + "TreeImport.js")
                const unpacked = trees.unpack(file.content)
                if (unpacked.problem) return refuse(unpacked.problem)
                try {
                    call(S + "place#Archive", {uploadId, claimKey, place, unpacked})
                } finally {
                    trees.remove(unpacked)
                }
                if (failed()) return giveBack()
                dropParts(row)
                call(S + "tell#UploadWritten", {uploadId, claimKey})
                if (failed()) return giveBack()
                done = true
                return answerOf(own(uploadId))
            }
            if (row.uploadGroupId && found.drive.storage.startsWith("git-")) {
                // one commit for all of its group: finish#UploadGroup
                let contentHash = opened.contentHash
                if (file.content !== opened.content) {
                    contentHash = call(S + "replace#UploadParts", {uploadId, content: file.content}).contentHash
                    if (failed()) return giveBack()
                }
                done = true
                return answerOf(
                    alone(uploadId, row =>
                        isMine(row, claimKey)
                            ? row.setAll({status: "waiting", claimedUntilDate: null, contentHash}).update()
                            : row
                    )
                )
            }
            const item = {uploadId, content: file.content, contentHash: opened.contentHash, ...itemOf(row, place, found)}
            const [placed] = Array.from(call(S + "place#Uploads", {itemList: [item], place, claimKey}).resultList || [])
            if (!failed() && placed?.error) ec.message.addError(placed.error)
            if (failed()) return giveBack()
            dropParts(row)
        }
        call(S + "tell#UploadWritten", {uploadId, claimKey})
        if (failed()) return giveBack()
        done = true
        return answerOf(own(uploadId))
    } catch (err) {
        if (!done) release(uploadId, claimKey)
        throw err
    }
}

/** The current user's uploads of a group, in the order of their paths, with the conditions more. */
const ofGroup = (uploadGroupId, more = {}) =>
    ec.entity
        .find(UPLOAD)
        .condition({userId: ec.user.userId, uploadGroupId: String(uploadGroupId), ...more})
        .orderBy("relativePath,uploadId")
        .disableAuthz()

/** The files of a group that wait, taken for this request alone: at most group-files, which is what one commit has. */
const claimGroup = (uploadGroupId, claimKey) =>
    ec.transaction.runRequireNew(null, "Error updating the uploads of a group", () => {
        const now = Date.now()
        const free = Array.from(
            ofGroup(uploadGroupId).condition("status", "in", ["waiting", "finishing"]).forUpdate(true).list()
        ).filter(row => row.status === "waiting" || !(toMillis(row.claimedUntilDate) > now))
        const rows = free.slice(0, setting("group-files", 5000))
        const claimedUntilDate = now + claimMillis(rows)
        for (const row of rows) row.setAll({status: "finishing", claimKey, claimedUntilDate, refusedText: null}).update()
        return rows
    })

function finishGroup({uploadGroupId}) {
    if (!ec.user.userId) throw new Error("No user")
    const claimKey = ec.user.randomString(20)
    const rows = claimGroup(uploadGroupId, claimKey)
    const open = new Set(rows.map(row => row.uploadId))
    const letGo = (row, message, status) => {
        release(row.uploadId, claimKey, message || L("The upload failed"), status)
        open.delete(row.uploadId)
    }
    // one file's failure is its own; what fails for all of a commit leaves them waiting, to finish again
    const each = (list, work) =>
        list.filter(row => {
            try {
                if (work(row) !== false && !failed()) return true
                letGo(row, takeErrors())
            } catch (err) {
                ec.message.clearErrors()
                ec.logger.error(`Upload ${row.uploadId} of ${row.userId} was not put in its place: ${err}`)
                letGo(row, null)
            }
            return false
        })
    let message = null
    let placedCount = 0
    try {
        const sets = new Map()
        const known = {}
        const already = rows.filter(row => row.resultText)
        each(
            rows.filter(row => !row.resultText),
            row => {
                const place = placeOf(row, false)
                const found = place && checkPlace(place, Number(row.contentSize ?? row.totalSize), known, row)
                if (!found) return false
                const opened = call(S + "open#UploadParts", {uploadId: row.uploadId})
                if (failed()) return false
                const {driveId, path, versionNote, asInternal} = place
                const key = JSON.stringify([driveId, path, versionNote, asInternal])
                if (!sets.has(key)) sets.set(key, {place, rows: [], itemList: []})
                sets.get(key).rows.push(row)
                sets.get(key).itemList.push({uploadId: row.uploadId, ...opened, ...itemOf(row, place, found)})
                return true
            }
        )
        const placed = [...already]
        for (const set of sets.values()) {
            let resultList = []
            let failure = null
            try {
                resultList = Array.from(
                    call(S + "place#Uploads", {itemList: set.itemList, place: set.place, claimKey}).resultList || []
                )
                if (failed()) failure = takeErrors()
            } catch (err) {
                ec.message.clearErrors()
                ec.logger.error(`The uploads of group ${uploadGroupId} of ${ec.user.userId} were not put in their place: ${err}`)
                failure = L("The upload failed")
            }
            if (failure) {
                message = failure
                for (const row of set.rows) letGo(row, failure, "waiting")
            } else
                set.rows.forEach((row, index) => {
                    if (!resultList[index] || resultList[index].error) letGo(row, resultList[index]?.error)
                    else {
                        dropParts(row)
                        placed.push(row)
                    }
                })
        }
        for (const row of each(placed, row => call(S + "tell#UploadWritten", {uploadId: row.uploadId, claimKey}))) {
            open.delete(row.uploadId)
            placedCount++
        }
    } finally {
        for (const uploadId of open) release(uploadId, claimKey, null, "waiting")
    }
    const waitingCount = Number(ofGroup(uploadGroupId, {status: "waiting"}).count())
    // more than one commit takes
    if (placedCount && waitingCount && !message) return {status: "waiting", isMore: true, waitingCount, message, itemList: []}
    const all = Array.from(ofGroup(uploadGroupId).list())
    const isElsewhere = !rows.length && all.some(row => row.status === "finishing" && toMillis(row.claimedUntilDate) > Date.now())
    return {
        status: isElsewhere ? "finishing" : waitingCount ? "waiting" : "finished",
        isMore: false,
        waitingCount,
        message,
        itemList: isElsewhere ? [] : all.map(row => ({uploadId: row.uploadId, ...answerOf(row)}))
    }
}

/** Have the claim of files for its whole time again: the uploadId of one that is another's by now, null for none. */
const keepClaim = (items, claimKey, more = 0) =>
    ec.transaction.runRequireNew(null, "Error updating uploads", () => {
        const rows = items.map(item => own(item.uploadId, true))
        const lost = rows.findIndex(row => !row || !isMine(row, claimKey))
        if (lost >= 0) return items[lost].uploadId
        const claimedUntilDate = Date.now() + claimMillis(rows) + more
        for (const row of rows) row.setAll({claimedUntilDate}).update()
        return null
    })

/** Hold everyone else who puts files in a drive with a quota, so that each counts what the one before it wrote. */
function takeTurns(driveId) {
    const drive = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).disableAuthz().one()
    const {quotaBytes, quotaFiles} = ec.resource.script(RESOURCE + "DriveQuota.js").limits(drive || {})
    if (quotaBytes != null || quotaFiles != null) exclusive("drive " + driveId)
    return drive
}

/**
 * Write what an archive was unpacked to (TreeImport.js) as one change set, and note it in the same transaction. It goes where the
 * archive itself would: one sent as photos/photos.zip is unpacked into the folder photos.
 */
function placeArchive({uploadId, claimKey, place, unpacked}) {
    const millis = (Number(unpacked.byteCount) / 20971520 + Number(unpacked.fileCount) / 50) * 1000
    if (keepClaim([{uploadId}], claimKey, Math.ceil(millis))) throw new Error(`Another request has upload ${uploadId}`)
    const drive = takeTurns(place.driveId)
    const {path, conflictPolicy, versionNote, asInternal} = place
    const folders = place.relativePath.split("/").slice(0, -1)
    const out = ec.resource.script(RESOURCE + "TreeImport.js").put({
        drive,
        path: clean([path, ...folders.slice(0, -1)].join("/")),
        folderName: folders[folders.length - 1] || "",
        location: unpacked.location,
        unpacked,
        conflictPolicy,
        versionNote: versionNote || L("Import of ${name}", {name: place.relativePath.split("/").pop()}),
        asInternal
    })
    if (!out) return {}
    const row = own(uploadId, true)
    if (!row || !isMine(row, claimKey)) throw new Error(`Another request has upload ${uploadId}`)
    const {counts, message, noteList, versionName} = out
    const result = {driveId: place.driveId, path: out.path, name: row.fileName, outcome: "unpacked", versionName, unpacked: {counts, message, noteList}}
    row.setAll({resultText: JSON.stringify(result)}).update()
    return {}
}

/** Write files of one place as one change set, and note in the same transaction which are there: each is {result} or {error}. */
function place({itemList, place, claimKey}) {
    const {driveId, path, conflictPolicy, versionNote, asInternal} = place
    const items = Array.from(itemList)
    // before the time of the claim goes on, and before anything is written
    const lost = keepClaim(items, claimKey)
    if (lost) throw new Error(`Another request has upload ${lost}`)
    takeTurns(driveId)
    const writing = ec.service
        .sync()
        .name(F + "upload#Resource")
        .parameters({
            driveId,
            path,
            fileList: items.map(item => item.content),
            relativePathList: items.map(item => item.relativePath),
            conflictPolicy,
            conflictPolicyList: items.map(item =>
                policyNow(item, item.conflictPolicy, item.location, ec.resource.getLastChange(item.location))
            ),
            versionNote,
            asInternal
        })
    const out = (asInternal ? writing.disableAuthz() : writing).call() || {}
    if (failed()) return {}
    const files = Array.from(out.uploadedList || [])
    const resultList = items.map((item, index) => {
        const file = files[index]
        if (!file || file.outcome === "failed") return {error: `${item.relativePath}: ${file?.error || L("The upload failed")}`}
        const result = {driveId, path: file.path, name: file.name, outcome: file.outcome, versionName: out.versionName ?? null}
        const row = own(item.uploadId, true)
        if (!row || !isMine(row, claimKey)) throw new Error(`Another request has upload ${item.uploadId}`)
        row.setAll({resultText: JSON.stringify(result), contentHash: item.contentHash}).update()
        return {result}
    })
    return {resultList}
}

function tell({uploadId, claimKey}) {
    const row = own(uploadId, true)
    if (!row || !isMine(row, claimKey)) throw new Error(`Another request has upload ${uploadId}`)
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
        const isTaken = row.status === "finishing" && toMillis(row.claimedUntilDate) > Date.now()
        return isTaken || row.resultText || OVER.includes(row.status) ? row : row.setAll({status: "cancelled"}).update()
    })
    if (!row) return {status: null}
    if (row.status === "finishing" && toMillis(row.claimedUntilDate) > Date.now()) {
        ec.message.addError(L("The file is being put in its place. Try again in a minute"))
        return {status: "finishing"}
    }
    // The file is there, so it is too late, also when the service to tell has failed: it is told now, or by the job
    if (row.resultText) {
        if (row.status !== "finished") {
            finish({uploadId: row.uploadId})
            if (failed())
                ec.logger.warn(`Upload ${row.uploadId} of ${row.userId} is in its place, and is told of later: ${takeErrors()}`)
        }
        return {status: "finished"}
    }
    dropRow(row)
    return {status: null}
}

/** Run fn as that user, back to who was there after; false when they may not sign in. */
function asUser(userId, fn) {
    const account = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).disableAuthz().one()
    const was = ec.user.username || null
    try {
        if (!account?.username || !ec.user.internalLoginUser(account.username) || ec.user.userId !== userId) return false
        fn()
        return true
    } finally {
        ec.user.logoutLocal()
        if (was) ec.user.internalLoginUser(was)
    }
}

/** Finish the groups that wait and had no part for group-wait-minutes: the page that sent them is closed, or a file of theirs is paused. */
function finishQuietGroups() {
    const before = nowMillis() - setting("group-wait-minutes", 30) * 60000
    const groups = Array.from(
        ec.entity
            .find(UPLOAD + "Totals")
            .condition("status", "in", UNFINISHED)
            .condition("uploadGroupId", "is-not-null", null)
            .disableAuthz()
            .list()
    )
    const quiet = new Map()
    for (const row of groups) {
        const key = JSON.stringify([row.userId, row.uploadGroupId])
        const group = quiet.get(key) || {userId: row.userId, uploadGroupId: row.uploadGroupId, waits: false, last: 0}
        group.waits = group.waits || row.status === "waiting"
        group.last = Math.max(group.last, toMillis(row.lastPartDate) || 0)
        quiet.set(key, group)
    }
    let groupCount = 0
    for (const {userId, uploadGroupId, waits, last} of quiet.values()) {
        if (!waits || last > before) continue
        ec.message.pushErrors()
        try {
            let out
            const isIn = asUser(userId, () => {
                do out = call(S + "finish#UploadGroup", {uploadGroupId})
                while (out.isMore && !failed())
            })
            if (isIn && !failed() && !out.message) groupCount++
            else
                ec.logger.error(
                    `Uploads of group ${uploadGroupId} of user ${userId} wait: ${isIn ? out?.message || ec.message.errorsString : "the user may not sign in"}`
                )
        } catch (err) {
            ec.logger.error(`Could not finish the uploads of group ${uploadGroupId} of user ${userId}: ${err}`)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
    return groupCount
}

/** Tell the services that failed of the files that are in their place, as their users. */
function tellAgain() {
    const rows = Array.from(
        ec.entity
            .find(UPLOAD)
            .condition("status", "in", ["open", "finishing"])
            .condition("resultText", "is-not-null", null)
            .limit(1000)
            .disableAuthz()
            .list()
    )
    for (const {userId, uploadId} of rows) {
        ec.message.pushErrors()
        try {
            asUser(userId, () => finish({uploadId}))
            if (failed())
                ec.logger.error(
                    `Upload ${uploadId} of user ${userId} is in its place, and its service fails: ${ec.message.errorsString}`
                )
        } catch (err) {
            ec.logger.error(`Upload ${uploadId} of user ${userId} is in its place, and its service fails: ${err}`)
        } finally {
            ec.message.clearErrors()
            ec.message.popErrors()
        }
    }
}

function cleanUp() {
    tellAgain()
    const groupCount = finishQuietGroups()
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
    return {removedCount, groupCount}
}
;({start, send, state, list, finish, finishGroup, place, placeArchive, tell, cancel, clean: cleanUp})
