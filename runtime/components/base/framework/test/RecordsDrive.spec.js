// What an editor of a records drive changes there (FileServices; docs/data/Revision-Management.md, "Records drive"): their own
// records' files and folders, and nothing in a record they do not see, a file kept from them, or a folder of the drive's map,
// whichever path or name the change is asked by. A manager changes all. Which records are seen is TrashTestServices
// check#Visible's to say, named in the theme as an application names its own.
// Run: ./moq test framework --spec RecordsDrive
const F = "org.moqui.resource.FileServices."
const MANAGER = "SPEC_RDR_MANAGER"
const EDITOR = "SPEC_RDR_EDITOR"
const THEME = {screenThemeId: "DEFAULT_QUASAR", sequenceNum: 0}
let driveId, root

const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).create()
const all = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz()
function invoke(name, parameters) {
    try {
        const result = ec.service.sync().name(F + name).parameters(parameters || {}).disableAuthz().call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
const on = (name, parameters) => invoke(name, Object.assign({driveId}, parameters))
const put = path => ec.resource.getLocationReference(root + "/" + path).putText(path)
const there = path => ec.resource.getLocationReference(root + "/" + path).exists
const said = list => Array.from(list || []).map(row => row.outcome + (row.error ? ": " + row.error : ""))
const MANAGERS = "Only a manager of the drive changes this folder"

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of [MANAGER, EDITOR])
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
        const made = invoke("create#Drive", {driveName: "Records drive spec", driveKindEnumId: "RdkRecords", memberList: [
            {userId: MANAGER, permissionEnumId: "RdpManage"}, {userId: EDITOR, permissionEnumId: "RdpEdit"}]})
        driveId = made.driveId
        root = made.rootLocation
        const folder = (folderPath, sequenceNum) => make("moqui.resource.ResourceDriveRecordFolder", {driveId, folderPath,
            recordEntityName: "moqui.spec." + folderPath.split("/").pop(), idField: "id", label: folderPath, sequenceNum})
        folder("party", 1)
        folder("asset", 2)
        folder("asset/*/work", 3)
        make("moqui.screen.ScreenThemeResource", Object.assign({resourceTypeEnumId: "STRT_RECORD_VISIBLE_SERVICE",
            resourceValue: "org.moqui.trashtest.TrashTestServices.check#Visible"}, THEME))
    },
    setup() {
        ec.artifactExecution.disableAuthz()
        ec.user.internalLoginUser(EDITOR.toLowerCase())
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        all("moqui.screen.ScreenThemeResource", THEME).deleteAll()
        for (const name of ["ResourceTrash", "ResourceDriveRecordFolder", "ResourceDriveMember", "ResourceRecent", "ResourceDrive"])
            all("moqui.resource." + name, {driveId}).deleteAll()
        ec.resource.makeChangeSet("dbresource://drive/shared").delete(driveId).commit(null)
        all("moqui.security.UserAccount", {}).condition("userId", "in", [MANAGER, EDITOR]).deleteAll()
    }
})

feature("an editor uploads a folder into a record they see, and each file elsewhere fails by itself", {
    when() {
        const names = ["party/OPEN1/plans/a.txt", "party/OPEN1/b.txt", "party/CLOSED1/c.txt", "party/OPEN1/KEPT/d.txt",
            "asset/OPEN2/work/CLOSED2/e.txt", "loose.txt"]
        const top = on("upload#Resource", {path: "", fileList: names, relativePathList: names})
        const own = on("upload#Resource", {path: "party/OPEN1", fileList: ["1", "2"], relativePathList: ["set/one.txt", "set/two/three.txt"]})
        const folders = [["party", "OPEN3"], ["party/OPEN1", "more"], ["party", "CLOSED3"], ["", "other"]]
            .map(([path, name]) => on("create#Folder", {path, name}).error)
        return {top, own, folders, written: names.map(there)}
    },
    then({top, own, folders, written}) {
        said(top.uploadedList) == ["created", "created"].concat(Array(4).fill("failed: not permitted"))
        written == [true, true, false, false, false, false]
        said(own.uploadedList) == ["created", "created"]
        folders == ["", "", "You may not change this folder", "You may not change this folder"]
    }
})

feature("an editor renames, moves, trashes and restores what is in the records they see, and a manager the drive's folders too", {
    when() {
        for (const path of ["party/OPEN5/a.txt", "party/OPEN5/sub/b.txt", "party/OPEN6/a.txt", "party/OPEN6/KEPT/k.txt",
            "asset/OPEN7/work/OPEN8/a.txt", "asset/OPEN7/work/CLOSED8/a.txt", "asset/OPEN7/mine/m.txt"]) put(path)
        const move = (path, toPath) => said(on("move#Resource", {path, toPath}).movedList)
        const trash = path => on("trash#Resource", {path}).trashList[0]
        const out = {
            renamed: on("rename#Resource", {path: "party/OPEN5/sub", newName: "kept"}).error,
            renames: [["party", "people"], ["asset/OPEN7/work", "x"], ["party/OPEN6", "OPEN9"], ["party/OPEN5", "CLOSED5"]]
                .map(([path, newName]) => on("rename#Resource", {path, newName}).error),
            moved: move("party/OPEN5/a.txt", "asset/OPEN7/mine"),
            moves: [["party", "asset/OPEN7/mine"], ["party/OPEN6", "asset/OPEN7/mine"], ["asset/OPEN7", "party"], ["party/OPEN5/kept", ""]]
                .map(([path, toPath]) => move(path, toPath)[0]),
            copied: said(on("copy#Resource", {path: "party/OPEN5/kept", toPath: "party"}).copiedList),
            trashes: ["party", "asset", "party/OPEN6", "asset/OPEN7/work"].map(path => trash(path).error)
        }
        const own = trash("party/OPEN5/kept")
        out.trashed = own.outcome
        out.restored = invoke("restore#Resource", {trashId: own.trashId}).error
        out.back = there("party/OPEN5/kept/b.txt")
        ec.user.internalLoginUser(MANAGER.toLowerCase())
        const folder = trash("party")
        out.byManager = folder.outcome
        ec.user.internalLoginUser(EDITOR.toLowerCase())
        out.folderBack = invoke("restore#Resource", {trashId: folder.trashId}).error
        out.folderGone = invoke("delete#TrashForever", {trashId: folder.trashId}).error
        ec.user.internalLoginUser(MANAGER.toLowerCase())
        out.managersBack = invoke("restore#Resource", {trashId: folder.trashId}).error
        out.whole = there("party/OPEN6/KEPT/k.txt")
        return out
    },
    then(out) {
        out.renamed == ""
        out.renames == [MANAGERS, MANAGERS, MANAGERS, "You may not change this file"]
        out.moved == ["moved"]
        out.moves == ["failed: " + MANAGERS, "failed: " + MANAGERS, "failed: " + MANAGERS, "failed: not permitted"]
        out.copied == ["failed: not permitted"]
        out.trashes == [MANAGERS, MANAGERS, MANAGERS, MANAGERS]
        out.trashed == "trashed" && out.restored == "" && out.back
        out.byManager == "trashed" && out.folderBack == MANAGERS && out.folderGone == MANAGERS
        out.managersBack == "" && out.whole
    }
})
