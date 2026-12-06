// The trash of dbresource:// (TrashServices; docs/data/Revision-Management.md, "Trash"): a delete a user asks for moves
// the file or folder, with its history, into dbresource://.trash/<trashId>/<name>, or into its drive's .trash when it is
// under a drive's root; restore puts it back, delete and empty take it for good, and purge#Trash takes what has been
// there longer than resource-facade@trash-days. Other storage is deleted. The elFinder rm is in
// crates/moqui-dav/src/elfinder/tests.rs.
// Run: ./moq test framework --spec ResourceTrash
const T = "org.moqui.resource.TrashServices."
const F = "org.moqui.resource.FileServices."
const W = "org.moqui.resource.WikiServices."
const ROOT = "dbresource://spec/trash"
const TMP = "runtime://tmp/spec-trash"
function invoke(name, parameters) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
const textAt = location => {
    const ref = ec.resource.getLocationReference(location)
    return ref.exists ? ref.getText() : null
}
const versionsAt = location => Array.from(ec.resource.getLocationReference(location).getVersionHistory()).length
const row = trashId => ec.entity.find("moqui.resource.ResourceTrash").condition("trashId", trashId).one()
const backDate = (trashId, days) => {
    const trash = row(trashId)
    trash.trashedDate = new Date(Date.now() - days * 86400000)
    trash.update()
}

spec({
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        invoke(T + "empty#Trash")
        const tmp = ec.resource.getLocationReference(TMP)
        if (tmp.exists) ec.resource.makeChangeSet("runtime://tmp").delete("spec-trash").commit(null)
    }
})

feature("a trashed file and folder keep their history, and restore puts them back where they were", {
    when() {
        const file = ec.resource.getLocationReference(ROOT + "/notes.md")
        file.putText("one")
        file.putText("two")
        ec.resource.getLocationReference(ROOT + "/docs/a.md").putText("a")
        ec.resource.getLocationReference(ROOT + "/docs/sub/b.md").putText("b")
        const fileTrash = invoke(T + "trash#Location", {location: ROOT + "/notes.md"})
        const folderTrash = invoke(T + "trash#Location", {location: ROOT + "/docs"})
        const fileRow = row(fileTrash.trashId)
        const listed = invoke(T + "list#Items").trashList.filter(item => item.trashId === fileTrash.trashId || item.trashId === folderTrash.trashId)
        const afterTrash = {file: textAt(ROOT + "/notes.md"), folder: textAt(ROOT + "/docs/sub/b.md"),
            kept: textAt(fileRow.trashLocation), keptVersions: versionsAt(fileRow.trashLocation)}
        // something new at the location holds the restore back until it is gone
        ec.resource.getLocationReference(ROOT + "/notes.md").putText("new")
        const blocked = invoke(T + "restore#Item", {trashId: fileTrash.trashId})
        ec.resource.getLocationReference(ROOT + "/notes.md").delete()
        const restored = invoke(T + "restore#Item", {trashId: fileTrash.trashId})
        const folderRestored = invoke(T + "restore#Item", {trashId: folderTrash.trashId})
        return {fileTrash, folderTrash, fileRow, listed, afterTrash, blocked, restored, folderRestored,
            holderLeft: ec.resource.getLocationReference("dbresource://.trash/" + fileTrash.trashId).exists,
            back: textAt(ROOT + "/notes.md"), backVersions: versionsAt(ROOT + "/notes.md"), folderBack: textAt(ROOT + "/docs/sub/b.md"),
            rowsLeft: [row(fileTrash.trashId), row(folderTrash.trashId)].filter(r => r != null).length}
    },
    then({fileTrash, folderTrash, fileRow, listed, afterTrash, blocked, restored, folderRestored, holderLeft, back, backVersions, folderBack, rowsLeft}) {
        fileTrash.error == "" && fileTrash.trashId != null && fileTrash.driveId == null
        folderTrash.error == "" && folderTrash.trashId != null
        fileRow.driveId == null && fileRow.path == ROOT + "/notes.md" && fileRow.isDirectory == "N"
        fileRow.trashLocation == "dbresource://.trash/" + fileTrash.trashId + "/notes.md"
        listed.length == 2 && listed.some(item => item.name == "docs" && item.isDirectory && item.expiresDate > item.trashedDate)
        afterTrash.file == null && afterTrash.folder == null
        afterTrash.kept == "two" && afterTrash.keptVersions == 2
        blocked.error.includes("Something else is at that location")
        restored.error == "" && restored.location == ROOT + "/notes.md"
        folderRestored.error == ""
        back == "two" && backVersions == 2 && folderBack == "b"
        !holderLeft
        rowsLeft == 0
    }
})

feature("delete and empty take items of the trash for good", {
    when() {
        ec.resource.getLocationReference(ROOT + "/gone1.md").putText("1")
        ec.resource.getLocationReference(ROOT + "/gone2.md").putText("2")
        ec.resource.getLocationReference(ROOT + "/gone3.md").putText("3")
        const one = invoke(T + "trash#Location", {location: ROOT + "/gone1.md"})
        const location = row(one.trashId).trashLocation
        const deleted = invoke(T + "delete#Item", {trashId: one.trashId})
        invoke(T + "trash#Location", {location: ROOT + "/gone2.md"})
        invoke(T + "trash#Location", {location: ROOT + "/gone3.md"})
        const emptied = invoke(T + "empty#Trash")
        return {deleted, emptied, copy: textAt(location), rowLeft: row(one.trashId), left: invoke(T + "list#Items").trashList.length}
    },
    then({deleted, emptied, copy, rowLeft, left}) {
        deleted.error == ""
        copy == null && rowLeft == null
        emptied.error == "" && emptied.deletedCount >= 2
        left == 0
    }
})

feature("purge#Trash takes what has been in a trash longer than the days kept, and 0 keeps everything", {
    when() {
        ec.resource.getLocationReference(ROOT + "/old.md").putText("old")
        ec.resource.getLocationReference(ROOT + "/recent.md").putText("recent")
        const old = invoke(T + "trash#Location", {location: ROOT + "/old.md"})
        const recent = invoke(T + "trash#Location", {location: ROOT + "/recent.md"})
        backDate(old.trashId, 31)
        backDate(recent.trashId, 5)
        const oldLocation = row(old.trashId).trashLocation
        const kept = invoke(T + "purge#Trash", {daysToKeep: 0})
        const keptRows = [row(old.trashId), row(recent.trashId)].filter(r => r != null).length
        const purged = invoke(T + "purge#Trash")
        return {kept, keptRows, purged, oldRow: row(old.trashId), oldCopy: textAt(oldLocation), recentRow: row(recent.trashId)}
    },
    then({kept, keptRows, purged, oldRow, oldCopy, recentRow}) {
        kept.error == "" && kept.deletedCount == 0 && keptRows == 2
        purged.error == "" && purged.deletedCount >= 1
        oldRow == null && oldCopy == null
        recentRow != null
    }
})

feature("a file under a drive's root goes to that drive's trash, where Files lists and restores it", {
    when() {
        const drive = invoke(F + "create#Drive", {driveName: "Trash spec"})
        ec.resource.getLocationReference(drive.rootLocation + "/report.md").putText("report")
        const trashed = invoke(T + "trash#Location", {location: drive.rootLocation + "/report.md"})
        const listed = invoke(F + "list#Trash", {driveId: drive.driveId}).trashList || []
        const rootListed = invoke(T + "list#Items").trashList.filter(item => item.trashId === trashed.trashId).length
        const fromRoot = invoke(T + "restore#Item", {trashId: trashed.trashId})
        const restored = invoke(F + "restore#Resource", {trashId: trashed.trashId})
        return {drive, trashed, listed, rootListed, fromRoot, restored, back: textAt(drive.rootLocation + "/report.md")}
    },
    then({drive, trashed, listed, rootListed, fromRoot, restored, back}) {
        drive.error == ""
        trashed.error == "" && trashed.driveId == drive.driveId
        listed.some(item => item.trashId == trashed.trashId && item.path == "report.md")
        rootListed == 0
        fromRoot.error.includes("drive")
        restored.error == "" && back == "report"
    }
})

feature("a wiki page deleted with its files goes to the trash with them", {
    when() {
        invoke(W + "create#WikiSpace", {wikiSpaceId: "SPTRASH", description: "Spec trash"})
        const page = invoke(W + "update#WikiPage", {wikiSpaceId: "SPTRASH", pageName: "Doomed", pageText: "# Doomed\n"})
        const attached = invoke(W + "upload#WikiPageAttachment", {wikiSpaceId: "SPTRASH", pagePath: "Doomed", attachmentFile: uploadedFile("plan.txt", "plan")})
        const deleted = invoke(W + "delete#WikiPage", {wikiSpaceId: "SPTRASH", pagePath: "Doomed", deleteAttachments: true})
        const trashed = invoke(T + "list#Items").trashList.filter(item => item.location.startsWith("dbresource://WikiSpace/SPTRASH/"))
        return {page, attached, deleted, trashed}
    },
    then({page, attached, deleted, trashed}) {
        page.error == "" && attached.error == ""
        deleted.error == ""
        trashed.some(item => item.name == "Doomed.md" && !item.isDirectory)
        trashed.some(item => item.name == "_attachments" && item.isDirectory && item.location.endsWith("/Doomed/_attachments"))
    }
})

feature("refused: the dbresource root, a location in a trash, nothing there; other storage is deleted", {
    when() {
        ec.resource.getLocationReference(TMP + "/plain.txt").putText("plain")
        ec.resource.getLocationReference(ROOT + "/kept.md").putText("kept")
        const kept = invoke(T + "trash#Location", {location: ROOT + "/kept.md"})
        return {
            root: invoke(T + "trash#Location", {location: "dbresource://"}),
            inTrash: invoke(T + "trash#Location", {location: row(kept.trashId).trashLocation}),
            missing: invoke(T + "trash#Location", {location: ROOT + "/never.md"}),
            plain: invoke(T + "trash#Location", {location: TMP + "/plain.txt"}),
            plainLeft: textAt(TMP + "/plain.txt")
        }
    },
    then({root, inTrash, missing, plain, plainLeft}) {
        root.error.includes("root")
        inTrash.error.includes("Already in a trash")
        missing.error.includes("Nothing to trash")
        plain.error == "" && plain.trashId == null && plainLeft == null
    }
})

// A record attachment's trash (BOSS DC-UI-047): a location that must be kept for recovery is refused, before storage
// changes, unless it is under a drive of the kind asked for; and a records-drive row that names its owner's restore
// service is restored by that service, not by the drive's own move.
feature("a recoverable trash refuses storage outside the drive kind asked for, and a records row restores through its owner", {
    when() {
        ec.resource.getLocationReference(TMP + "/kept.txt").putText("kept")
        ec.resource.getLocationReference(ROOT + "/loose.md").putText("loose")
        const plain = invoke(T + "trash#Location", {location: TMP + "/kept.txt", requiredDriveKindEnumId: "RdkRecords"})
        const outside = invoke(T + "trash#Location", {location: ROOT + "/loose.md", requiredDriveKindEnumId: "RdkRecords"})
        const records = invoke(F + "create#Drive", {driveName: "Trash spec records", driveKindEnumId: "RdkRecords"})
        ec.resource.getLocationReference(records.rootLocation + "/attachment.txt").putText("attached")
        const trashed = invoke(T + "trash#Location", {location: records.rootLocation + "/attachment.txt", requiredDriveKindEnumId: "RdkRecords"})
        const trash = row(trashed.trashId)
        trash.restoreServiceName = "org.moqui.trashtest.TrashTestServices.restore#Owned"
        trash.update()
        const restored = invoke(F + "restore#Resource", {trashId: trashed.trashId})
        return {plain, plainLeft: textAt(TMP + "/kept.txt"), outside, outsideLeft: textAt(ROOT + "/loose.md"), records, trashed, restored,
            stillTrashed: row(trashed.trashId) != null, notMoved: textAt(records.rootLocation + "/attachment.txt")}
    },
    then({plain, plainLeft, outside, outsideLeft, records, trashed, restored, stillTrashed, notMoved}) {
        plain.error.includes("cannot retain") && plainLeft == "kept"
        outside.error.includes("outside the drive") && outsideLeft == "loose"
        records.error == "" && trashed.error == "" && trashed.driveId == records.driveId
        restored.error == "" && restored.driveId == records.driveId && restored.path == "owner:attachment.txt"
        stillTrashed && notMoved == null
    }
})
