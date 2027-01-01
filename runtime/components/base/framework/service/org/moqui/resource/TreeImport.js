// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// A directory tree copied into a folder of a drive: a directory of this server (FileServices.import#Directory), or an archive
// that was uploaded (UploadServices.finish#Upload of one with isArchive), which is unpacked beside the drives first and then
// copied as that directory is. The files are written by FileServices.upload#Resource, in one change set and by its rules.
const F = "org.moqui.resource.FileServices."
const STAGING = "runtime://tmp/drive-import"
// what list#DirectoryTree takes too
const LIMITS = {maxBytes: 4294967296, maxEntries: 100000}
const NOTED = 10
const {clean, hidden} = ec.resource.script("component://framework/service/org/moqui/resource/DrivePaths.js")

const call = (name, parameters) => ec.service.sync().name(name).parameters(parameters).call() || {}
const L = (text, values) => (values ? ec.resource.expand(text, "", values) : ec.l10n.localize(text))
const folderOf = path => path.split("/").slice(0, -1).join("/")
/** What macOS writes beside the files of a zip and in each folder. */
const isOfMacOs = path => path.startsWith("__MACOSX/") || path.split("/").pop() === ".DS_Store"

/** Remove what an archive was unpacked to. The job that cleans runtime://tmp/drive-* takes what stays. */
function remove(unpacked) {
    try {
        ec.resource.makeChangeSet(STAGING).delete(unpacked.key).commit(null)
    } catch (err) {
        ec.logger.warn(`The unpacked archive ${unpacked.location} was not removed: ${err}`)
    }
}

/**
 * Unpack a zip or a tar, gzipped or not, its content a stream: {key, location, folderList, skippedList, fileCount, byteCount},
 * to give to put and then to remove; or {problem}, why it cannot be, with nothing left of it.
 */
function unpack(content) {
    const key = ec.user.randomString(20)
    const unpacked = {key, location: `${STAGING}/${key}`}
    try {
        const out = ec.resource.extractArchive(content, unpacked.location, LIMITS)
        const entries = Array.from(out.entries)
        if (entries.length)
            return {
                ...unpacked,
                folderList: Array.from(out.folders),
                skippedList: Array.from(out.skipped),
                fileCount: entries.length,
                byteCount: entries.reduce((sum, entry) => sum + Number(entry.size), 0)
            }
        remove(unpacked)
        return {problem: L("There are no files in this archive")}
    } catch (err) {
        remove(unpacked)
        return {problem: L("The archive cannot be unpacked: ${reason}", {reason: String(err.message || err)})}
    }
}

/**
 * Copy the tree at location, which list#DirectoryTree reads, into the folder path of the drive, or into folderName in it. Of an
 * archive, unpacked is what unpack answered, and one that has all in a folder of that name has no second one around it. Who
 * may is asked before, and by upload#Resource of each file. Answers {path, versionName, counts, message, noteList}, or null with
 * an error and nothing written.
 */
function put({drive, path, folderName, location, unpacked = null, conflictPolicy, versionNote, asInternal = false}) {
    const tree = call(F + "list#DirectoryTree", {location, includeHidden: !!unpacked})
    if (tree.problem) ec.message.addError(L(tree.problem))
    if (ec.message.hasError()) return null
    const into = [clean(path), folderName].filter(Boolean).join("/")
    let files = Array.from(tree.fileList)
    let folders = Array.from(unpacked ? unpacked.folderList : tree.folderList)
    const leftOut = Array.from(unpacked ? unpacked.skippedList : []).concat(Array.from(tree.leftOutList))
    let leftOutCount = (unpacked ? unpacked.skippedList.length : 0) + Number(tree.leftOutCount)
    if (unpacked) {
        files = files.filter(file => !isOfMacOs(file.path))
        folders = folders.filter(folder => !isOfMacOs(folder + "/"))
        const top = folderName + "/"
        if (folderName && files.every(file => file.path.startsWith(top)) && folders.every(folder => (folder + "/").startsWith(top))) {
            files = files.map(file => ({...file, path: file.path.slice(top.length)}))
            folders = folders.filter(folder => folder !== folderName).map(folder => folder.slice(top.length))
        }
        // a folder of the server shows no name that starts with a dot, and takes none
        if (String(drive.rootLocation).startsWith("disk:")) {
            for (const file of files.filter(file => hidden(file.path))) {
                leftOutCount++
                leftOut.push({path: file.path, reason: "a hidden name"})
            }
            files = files.filter(file => !hidden(file.path))
            folders = folders.filter(folder => !hidden(folder))
        }
    }
    // the folders a file makes need no making
    const made = new Set()
    for (const {path} of files) for (let folder = folderOf(path); folder && !made.has(folder); folder = folderOf(folder)) made.add(folder)
    folders = folders.filter(folder => !made.has(folder))
    if (!files.length && !folders.length) {
        ec.message.addError(L("There is nothing in it to import"))
        return null
    }
    const writing = ec.service
        .sync()
        .name(F + "upload#Resource")
        .parameters({
            driveId: drive.driveId,
            path: into,
            fileList: files.map(file => file.content),
            relativePathList: files.map(file => file.path),
            folderList: folders,
            conflictPolicy,
            versionNote,
            asInternal,
            isNoted: false
        })
    const out = (asInternal ? writing.disableAuthz() : writing).call() || {}
    if (ec.message.hasError()) return null
    const rows = Array.from(out.uploadedList || [])
    const counts = {created: 0, replaced: 0, renamed: 0, skipped: 0, failed: 0, leftOut: leftOutCount}
    for (const {outcome} of rows) counts[outcome]++
    const said = [
        ["created", "${count} added"],
        ["replaced", "${count} replaced"],
        ["renamed", "${count} kept with a new name"],
        ["skipped", "${count} skipped"],
        ["failed", "${count} failed"],
        ["leftOut", "${count} left out"]
    ]
    const message = said.filter(([name]) => counts[name]).map(([name, text]) => L(text, {count: counts[name]}))
    const noteList = rows
        .filter(row => row.outcome === "failed")
        .slice(0, NOTED)
        .map(row => `${row.path || row.name}: ${L(row.error || "failed")}`)
        .concat(leftOut.slice(0, NOTED).map(row => `${row.path}: ${L(row.reason)}`))
        .slice(0, NOTED)
    return {path: into, versionName: out.versionName ?? null, counts, message: message.join(", ") || L("${count} added", {count: 0}), noteList}
}

;({unpack, put, remove})
