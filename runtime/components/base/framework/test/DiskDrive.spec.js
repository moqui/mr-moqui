// A drive on a folder of the server (disk://name/folder, the conf's resource-facade/disk-root; docs/data/Revision-Management.md,
// "Folders of the server"): only an administrator makes one, on a root this server has; uploads, versions, quota, the trash
// and its purge, also when a transaction rolls back or the disk is away; a copy and a move of what it does not list; a read-only root; and a storage that is not here told from an empty folder. The storage itself is in
// crates/moqui-core/src/resource/disk/tests.rs, WebDAV and SFTP on such a drive in crates/moqui-dav/src/dav/tests.rs.
// Run: ./moq test framework --spec DiskDrive
const F = "org.moqui.resource.FileServices."
const T = "org.moqui.resource.TrashServices."
const DISK = "runtime://tmp/spec-disk"
// a directory outside the runtime's own places, given by its path
const PLACE = "spec-drive-place"
const ROOT = "resource-facade/disk-root[specdisk]@"
const userId = "SPEC_DISK_USER"
const made = []

function invoke(name, parameters) {
    try {
        const result = ec.service.sync().name(name).parameters(parameters || {}).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        return Object.assign({}, result, {error})
    } catch (e) {
        return {error: String(e.message || e)}
    } finally {
        ec.message.clearErrors()
    }
}
/** What is at a path of the folder, read past the drive. */
const onDisk = path => {
    const ref = ec.resource.getLocationReference(`${DISK}/${path}`)
    return ref.exists && ref.isFile() ? ref.getText() : null
}
const drive = (rootLocation, more) => {
    const out = invoke(F + "create#Drive", Object.assign({driveName: "Spec disk", storage: "disk", rootLocation}, more))
    if (out.driveId && !out.error) made.push(out.driveId)
    return out
}
const names = driveId => invoke(F + "list#Folder", {driveId}).fileList.map(file => file.name)

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.security.UserAccount").setAll({userId, username: "spec.disk", userFullName: "Disk User"}).create()
        // who may make drives, as an app's screen grants it, and is no administrator
        const G = "SPEC_DISK"
        for (const [name, values] of [["UserGroup", {userGroupId: G, description: "Spec disk"}],
            ["UserGroupMember", {userGroupId: G, userId, fromDate: ec.user.nowTimestamp}],
            ["ArtifactGroup", {artifactGroupId: G, description: "Spec disk"}],
            ["ArtifactGroupMember", {artifactGroupId: G, artifactName: F + "create#Drive", artifactTypeEnumId: "AT_SERVICE",
                nameIsPattern: "N", inheritAuthz: "Y"}],
            ["ArtifactAuthz", {artifactAuthzId: G, userGroupId: G, artifactGroupId: G, authzTypeEnumId: "AUTHZT_ALWAYS",
                authzActionEnumId: "AUTHZA_ALL"}]])
            ec.entity.makeValue("moqui.security." + name).setAll(values).createOrUpdate()
        ec.resource.getLocationReference(DISK + "/films/one.txt").putText("first film")
        setConf(ROOT + "path", ec.factory.getRuntimePath() + "/tmp/spec-disk")
        setConf(ROOT + "read-only", "false")
    },
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const driveId of made)
            ec.entity.find("moqui.resource.ResourceDiskRoot").condition("diskRootName", "dir_" + driveId).deleteAll()
        if (ec.resource.getLocationReference("runtime://" + PLACE).exists) ec.resource.makeChangeSet("runtime://").delete(PLACE).commit(null)
        for (const name of ["ResourceTrash", "ResourceRecent", "ResourceDriveMember", "ResourceDrive"])
            for (const driveId of made) ec.entity.find("moqui.resource." + name).condition("driveId", driveId).deleteAll()
        ec.entity.find("moqui.security.ArtifactAuthz").condition("artifactAuthzId", "SPEC_DISK").deleteAll()
        for (const name of ["ArtifactGroupMember", "ArtifactGroup"])
            ec.entity.find("moqui.security." + name).condition("artifactGroupId", "SPEC_DISK").deleteAll()
        for (const name of ["UserGroupMember", "UserGroup"])
            ec.entity.find("moqui.security." + name).condition("userGroupId", "SPEC_DISK").deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
        ec.resource.makeChangeSet("runtime://tmp").delete("spec-disk").delete("spec-disk-empty").commit(null)
    }
})

feature("a drive is made on a root of this server, by an administrator alone", {
    when() {
        const out = {there: drive("disk://specdisk/films/"), fresh: drive("disk://specdisk/new/album"),
            top: drive("disk://specdisk"), byFolder: drive("disk://specdisk/films", {storage: "folder"}),
            unknown: drive("disk://nowhere/films"), above: drive("disk://specdisk/../films"),
            hiddenFolder: drive("disk://specdisk/.trash"), file: drive("disk://specdisk/films/one.txt"), none: drive(null)}
        out.access = invoke(F + "get#DriveAccess", {driveId: out.there.driveId}).drive
        out.freshMade = ec.resource.getLastChange(DISK + "/new/album")
        out.kind = invoke(F + "get#DriveAccess", {driveId: out.byFolder.driveId}).drive.storage
        out.roots = ec.resource.getDiskRoots().filter(root => root.name === "specdisk")
        ec.user.internalLoginUser("spec.disk")
        ec.artifactExecution.enableAuthz()
        out.user = drive("disk://specdisk/films", {storage: "folder"})
        return out
    },
    then({there, fresh, top, unknown, above, hiddenFolder, file, none, access, freshMade, kind, roots, user}) {
        there.error == "" && there.rootLocation == "disk://specdisk/films"
        access.storage == "disk" && access.isVersioned == false && access.readOnly == false
        fresh.error == "" && freshMade.isFile == false
        top.error == "" && kind == "disk"
        unknown.error.includes("This storage is not available here: nowhere")
        above.error.includes("needs its location") && hiddenFolder.error.includes("needs its location") && none.error.includes("needs its location")
        file.error.includes("Folder not found")
        user.error == "Only an administrator sets a drive location"
        roots.length == 1 && roots[0].location == "disk://specdisk" && roots[0].available == true && roots[0].path == null
    }
})

feature("a drive is made on a directory by its path, which only a holder of DATABASE_ADMIN names and no answer has", {
    when() {
        const path = ec.factory.getRuntimePath() + "/" + PLACE
        ec.resource.getLocationReference(`runtime://${PLACE}/notes/one.txt`).putText("there before")
        const onPath = more => drive(null, {directory: path, ...more})
        const member = [{userId, permissionEnumId: "RdpView"}]
        const open = onPath({memberList: member})
        const shut = onPath({readOnly: true})
        const upload = (driveId, name) => invoke(F + "upload#Resource", {driveId, fileList: ["new"], relativePathList: [name]})
        const text = name => {
            const ref = ec.resource.getLocationReference(`runtime://${PLACE}/${name}`)
            return ref.exists ? ref.getText() : null
        }
        const out = {open, shut, names: names(open.driveId), wrote: upload(open.driveId, "notes/two.txt").error, two: text("notes/two.txt"),
            refused: upload(shut.driveId, "notes/three.txt").error, three: text("notes/three.txt"),
            readOnly: [open, shut].map(made => invoke(F + "get#DriveAccess", {driveId: made.driveId}).drive.readOnly),
            sameFolder: ec.resource.isDiskWithin(open.rootLocation + "/notes", shut.rootLocation),
            listed: ec.resource.getDiskRoots().some(root => root.name.startsWith("dir_")),
            shown: JSON.stringify(invoke(F + "get#DriveAccess", {driveId: open.driveId})).includes(PLACE),
            missing: drive(null, {directory: path + "/none"}), file: drive(null, {directory: path + "/notes/one.txt"}),
            own: drive(null, {directory: ec.factory.getRuntimePath() + "/conf"}), around: drive(null, {directory: ec.factory.getRuntimePath()}),
            both: drive("disk://specdisk/films", {directory: path})}
        ec.user.internalLoginUser("spec.disk")
        const levels = invoke(F + "get#DriveAccess", {driveId: open.driveId})
        out.viewer = [levels.level, levels.canWrite, names(open.driveId).join()].join()
        ec.artifactExecution.enableAuthz()
        out.others = [path, path + "/none"].map(directory => drive(null, {directory}).error)
        return out
    },
    then({open, shut, names, wrote, two, refused, three, readOnly, sameFolder, listed, shown, missing, file, own, around, both, viewer, others}) {
        open.error == "" && shut.error == "" && open.rootLocation == "disk://dir_" + open.driveId
        names.join() == "notes" && wrote == "" && two == "new"
        refused != "" && three == null && readOnly.join() == "false,true"
        sameFolder == true && listed == false && shown == false
        missing.error.includes("/none: ") && file.error.includes("is not a directory")
        own.error.includes("is the server's own") && around.error.includes("holds the server's own files")
        both.error.includes("no other location")
        viewer == "1,false,notes"
        others.every(error => error == "A drive on a directory of this server needs the DATABASE_ADMIN permission") == true
    }
})

feature("files are uploaded, replaced and counted, and none is hidden or put past the trash", {
    when() {
        const {driveId} = drive("disk://specdisk/uploads", {quotaBytes: 40})
        const upload = (name, text, more) => invoke(F + "upload#Resource", Object.assign({driveId, fileList: [text], relativePathList: [name]}, more))
        const first = upload("2026/a.txt", "hello")
        const second = upload("2026/a.txt", "hello again")
        const both = upload("2026/a.txt", "third", {conflictPolicy: "keepBoth"})
        const info = invoke(F + "get#ResourceInfo", {driveId, path: "2026/a.txt"}).resource
        const address = ec.resource.getContentAddress(info.location)
        return {first, second, both, info, address, versions: invoke(F + "get#Versions", {driveId, path: "2026/a.txt"}),
            hidden: upload(".profile", "x").uploadedList, nested: upload("2026/.trash/x.txt", "x").uploadedList,
            hiddenInfo: invoke(F + "get#ResourceInfo", {driveId, path: "2026/.trash/x.txt"}),
            over: upload("big.txt", "x".repeat(60)), usage: invoke(F + "get#DriveUsage", {driveId}).usageList[0].usedBytes,
            now: onDisk("uploads/2026/a.txt"), other: onDisk("uploads/2026/a (2).txt")}
    },
    then({first, second, both, info, address, versions, hidden, nested, hiddenInfo, over, usage, now, other}) {
        first.uploadedList[0].outcome == "created" && second.uploadedList[0].outcome == "replaced"
        both.uploadedList[0].outcome == "renamed" && other == "third"
        now == "hello again" && info.size == 11 && info.versionName == null
        address.kind == "file-time" && address.size == 11
        versions.error == "" && versions.versionList.length == 0
        hidden[0].error == "not permitted" && nested[0].error == "not permitted"
        hiddenInfo.error.includes("File not found")
        over.error.includes("would pass the quota") && usage == 16
    }
})

feature("a delete goes to the trash on the same disk, comes back, and is purged with its file", {
    when() {
        const {driveId} = drive("disk://specdisk/bin")
        for (const name of ["keep/a.txt", "b.txt", "c.txt"]) ec.resource.getLocationReference(`disk://specdisk/bin/${name}`).putText(name)
        const folder = invoke(F + "trash#Resource", {driveId, path: "keep"}).trashList[0]
        const file = invoke(F + "trash#Resource", {driveId, path: "b.txt"}).trashList[0]
        // as a file manager outside Files does
        const outside = invoke(T + "trash#Location", {location: "disk://specdisk/bin/c.txt"})
        const out = {folder, file, outside, names: names(driveId), kept: onDisk(`bin/.trash/${folder.trashId}/keep/a.txt`),
            outsideKept: onDisk(`bin/.trash/${outside.trashId}/c.txt`), used: Number(ec.resource.getTreeSize("disk://specdisk/bin")),
            restored: invoke(F + "restore#Resource", {trashId: folder.trashId}), back: onDisk("bin/keep/a.txt")}
        const row = ec.entity.find("moqui.resource.ResourceTrash").condition("trashId", file.trashId).one()
        row.trashedDate = new Date(Date.now() - 3000 * 86400000)
        row.update()
        out.purged = invoke(T + "purge#Trash", {daysToKeep: 2000})
        out.purgedFile = onDisk(`bin/.trash/${file.trashId}/b.txt`)
        out.emptied = invoke(F + "empty#Trash", {driveId})
        out.emptiedFile = onDisk(`bin/.trash/${outside.trashId}/c.txt`)
        return out
    },
    then({folder, file, outside, names, kept, outsideKept, used, restored, back, purged, purgedFile, emptied, emptiedFile}) {
        folder.outcome == "trashed" && file.outcome == "trashed" && outside.trashId != null
        names.length == 0 && kept == "keep/a.txt" && outsideKept == "c.txt"
        used == 20
        restored.error == "" && back == "keep/a.txt"
        purged.deletedCount == 1 && purgedFile == null
        emptied.deletedCount == 1 && emptiedFile == null
    }
})

feature("a read-only storage is read and refuses changes, and one that is not here is no empty folder", {
    when() {
        const {driveId} = drive("disk://specdisk/films")
        const readOnly = withConf(ROOT + "read-only", "true", () => ({
            access: invoke(F + "get#DriveAccess", {driveId}),
            names: names(driveId),
            upload: invoke(F + "upload#Resource", {driveId, fileList: ["x"], relativePathList: ["x.txt"]}),
            trash: invoke(F + "trash#Resource", {driveId, path: "one.txt"}).trashList[0]
        }))
        const away = withConf(ROOT + "path", ec.factory.getRuntimePath() + "/tmp/spec-not-mounted", () => ({
            status: ec.resource.getStorageStatus("disk://specdisk/films/one.txt"),
            list: invoke(F + "list#Folder", {driveId}),
            info: invoke(F + "get#ResourceInfo", {driveId, path: "one.txt"})
        }))
        return {readOnly, away, status: ec.resource.getStorageStatus("disk://specdisk/no/such.txt"), still: onDisk("films/one.txt")}
    },
    then({readOnly, away, status, still}) {
        readOnly.access.level == 3 && readOnly.access.canWrite == false && readOnly.access.drive.readOnly == true
        readOnly.names.join() == "one.txt" && readOnly.upload.error.includes("may not upload")
        readOnly.trash.outcome == "failed" && still == "first film"
        away.status.available == false && away.status.message == "This storage is not available here: specdisk"
        away.list.error.includes("not available here: specdisk") && away.info.error.includes("not available here: specdisk")
        !away.info.error.includes("spec-not-mounted")
        status.available == true && status.readOnly == false && status.message == null
    }
})

feature("what a listing leaves out is told by a copy, and keeps a folder from being moved to another drive", {
    when() {
        const from = drive("disk://specdisk/from").driveId
        const to = drive(null, {driveName: "Spec other", storage: "folder"}).driveId
        ec.resource.getLocationReference("disk://specdisk/from/whole/a.txt").putText("a")
        ec.resource.getLocationReference("disk://specdisk/from/album/sub/b.txt").putText("b")
        // as another program keeps beside its files; the spec's own location of the folder writes it
        ec.resource.getLocationReference(DISK + "/from/album/sub/.edits").putText("edits")
        const copied = invoke(F + "copy#Resource", {driveId: from, path: "album", toDriveId: to}).copiedList
        const moved = invoke(F + "move#Resource", {driveId: from, pathList: ["whole", "album"], toDriveId: to, toPath: ""}).movedList
        const movedAlone = invoke(F + "move#Resource", {driveId: from, path: "album", toDriveId: to, conflictPolicy: "keepBoth"}).movedList
        return {copied, moved, movedAlone, there: names(to).sort(), left: names(from), edits: onDisk("from/album/sub/.edits"), unlisted:
            ec.resource.getUnlisted("disk://specdisk/from/album/sub")}
    },
    then({copied, moved, movedAlone, there, left, edits, unlisted}) {
        copied[0].outcome == "copied" && copied[0].leftOutList.length == 1 && copied[0].leftOutList[0].path == "album/sub/.edits"
        moved.find(row => row.path == "whole").outcome == "moved"
        movedAlone[0].outcome == "failed" && movedAlone[0].error.includes("cannot be moved")
        there.join() == "album,whole" && left.join() == "album" && edits == "edits"
        unlisted.length == 1 && unlisted[0].name == ".edits"
    }
})

feature("a file in the trash of a disk is listed there whatever becomes of the transaction, and one that did not move is not", {
    when() {
        const {driveId} = drive("disk://specdisk/kept")
        const to = drive(null, {driveName: "Spec target", storage: "folder"}).driveId
        for (const name of ["a.txt", "b.txt", "c.txt"]) ec.resource.getLocationReference("disk://specdisk/kept/" + name).putText(name)
        const rolledBack = work => {
            try { ec.transaction.runRequireNew(null, "rolled back by the spec", () => { work(); throw new Error("rolled back") }) }
            catch (e) { ec.message.clearErrors() }
        }
        rolledBack(() => invoke(F + "trash#Resource", {driveId, path: "a.txt"}))
        rolledBack(() => invoke(F + "move#Resource", {driveId, path: "b.txt", toDriveId: to}))
        rolledBack(() => invoke(T + "trash#Location", {location: "disk://specdisk/kept/c.txt"}))
        const listed = invoke(F + "list#Trash", {driveId}).trashList
        const target = names(to)
        const restored = listed.map(row => invoke(F + "restore#Resource", {trashId: row.trashId}).error).join("")
        const none = withConf(ROOT + "read-only", "true", () => invoke(T + "trash#Location", {location: "disk://specdisk/kept/a.txt"}))
        return {listed: listed.map(row => row.path).sort(), target, restored, back: names(driveId).sort(), none,
            after: invoke(F + "list#Trash", {driveId}).trashList}
    },
    then({listed, target, restored, back, none, after}) {
        listed.join() == "a.txt,b.txt,c.txt" && target.length == 0
        restored == "" && back.join() == "a.txt,b.txt,c.txt"
        none.error.includes("read only") && after.length == 0
    }
})

feature("a trash that is not there keeps its rows, and one that has the item no more lets its row go", {
    when() {
        const {driveId} = drive("disk://specdisk/gone")
        for (const name of ["a.txt", "b.txt"]) ec.resource.getLocationReference("disk://specdisk/gone/" + name).putText(name)
        const [a, b] = invoke(F + "trash#Resource", {driveId, pathList: ["a.txt", "b.txt"]}).trashList
        // an empty folder where the disk was mounted
        ec.resource.makeChangeSet("runtime://tmp").mkdir("spec-disk-empty/gone").commit(null)
        const out = withConf(ROOT + "path", ec.factory.getRuntimePath() + "/tmp/spec-disk-empty", () => ({
            forever: invoke(F + "delete#TrashForever", {trashId: a.trashId}).error,
            item: invoke(T + "delete#Item", {trashId: a.trashId}).error,
            emptied: invoke(F + "empty#Trash", {driveId}).deletedCount}))
        out.kept = invoke(F + "list#Trash", {driveId}).trashList.length
        ec.resource.makeChangeSet(DISK + "/gone/.trash").delete(b.trashId).commit(null)
        out.after = [a, b].map(item => invoke(F + "delete#TrashForever", {trashId: item.trashId}).error)
        out.left = invoke(F + "list#Trash", {driveId}).trashList.length
        return out
    },
    then({forever, item, emptied, kept, after, left}) {
        forever.includes("not there now") && item.includes("not there now") && emptied == 0 && kept == 2
        after.join("") == "" && left == 0
    }
})
