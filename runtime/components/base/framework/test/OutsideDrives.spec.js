// An account from outside (ec.user.isOutsideAccount) has no drive of its own, as nothing limits what a drive holds: FileServices refuses to make
// one, what lists drives answers none, and a drive it owned before, personal or shared, is read and emptied and takes nothing new. What is shared
// with it goes on. WebDAV and SFTP go through the same services: moqui-dav's tests.rs.
// Run: ./moq test framework --spec OutsideDrives
const F = "org.moqui.resource.FileServices."
const id = name => "SPEC_OSD_" + name
// a customer in no group; a guest, whose group has EXTERNAL_USER; staff; and a household's member and child, whose groups are theirs
const NAMES = ["CUSTOMER", "GUEST", "STAFF", "MEMBER", "CHILD", "LEFT", "MAKER", "SENDER"]
const USERS = NAMES.map(id)
const [CUSTOMER, GUEST, STAFF, MEMBER, CHILD, LEFT, MAKER, SENDER] = USERS
const GROUPS = {[id("GUESTS")]: [GUEST], [id("WORKERS")]: [STAFF, LEFT, MAKER, SENDER], [id("HOME")]: [MEMBER], [id("CHILDREN")]: [CHILD]}
const PERMISSIONS = {[id("GUESTS")]: "EXTERNAL_USER", [id("CHILDREN")]: "GUARDED_ACCOUNT"}
const ARTIFACT = id("ARTIFACT")
const NO = "Your account cannot keep files on this server. Ask the people who run it."

const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).create()
const all = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz()
const ownDrives = userId => Array.from(all("moqui.resource.ResourceDrive", {ownerUserId: userId}).list())

/** A service called by the user, with authorization on, from something each user may open; with its error, "" for none. */
function as(userId, name, parameters = {}) {
    ec.user.internalLoginUser(userId.toLowerCase())
    ec.artifactExecution.enableAuthz()
    let pushed = false
    try {
        ec.artifactExecution.push(ARTIFACT, "AT_OTHER", "AUTHZA_ALL", true)
        pushed = true
        const out = ec.service.sync().name(name.includes(".") ? name : F + name).parameters(parameters).call() || {}
        return Object.assign({}, out, {error: ec.message.hasError() ? ec.message.getErrorsString().trim() : ""})
    } catch (err) {
        return {error: String(err.message || err)}
    } finally {
        ec.artifactExecution.disableAuthz()
        if (pushed) ec.artifactExecution.pop()
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
    }
}
/** What became of the one file or folder of an answer's list: its error, or its outcome. */
const outcome = (out, list) => out.error || Array.from(out[list] || []).map(row => row.error || row.outcome).join()

/** Writes rows of a fixture without entity rules: Mantle, where it is installed, gives a group for people from outside to customers' accounts alone. */
const unruled = (run) => {
    const wasOff = ec.artifactExecution.disableEntityEca()
    try { return run() } finally { if (!wasOff) ec.artifactExecution.enableEntityEca() }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of USERS) make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
        make("moqui.security.ArtifactGroup", {artifactGroupId: ARTIFACT, description: ARTIFACT})
        make("moqui.security.ArtifactGroupMember", {artifactGroupId: ARTIFACT, artifactName: ARTIFACT, artifactTypeEnumId: "AT_OTHER", nameIsPattern: "N", inheritAuthz: "Y"})
        make("moqui.security.ArtifactAuthz", {artifactAuthzId: ARTIFACT, artifactGroupId: ARTIFACT, userGroupId: "ALL_USERS", authzTypeEnumId: "AUTHZT_ALWAYS",
            authzActionEnumId: "AUTHZA_ALL"})
        for (const [userGroupId, members] of Object.entries(GROUPS)) {
            make("moqui.security.UserGroup", {userGroupId, description: userGroupId})
            for (const userId of members) make("moqui.security.UserGroupMember", {userGroupId, userId, fromDate: 0})
        }
        for (const [userGroupId, userPermissionId] of Object.entries(PERMISSIONS))
            unruled(() => make("moqui.security.UserGroupPermission", {userGroupId, userPermissionId, fromDate: 0}))
    },
    setup() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const {driveId, rootLocation} of USERS.flatMap(ownDrives)) {
            for (const name of ["ResourceShare", "ResourceTrash", "ResourceRecent", "ResourceDriveMember", "ResourceDrive"])
                all("moqui.resource." + name, {driveId}).deleteAll()
            const at = rootLocation.lastIndexOf("/")
            ec.resource.makeChangeSet(rootLocation.slice(0, at)).delete(rootLocation.slice(at + 1)).commit(null)
        }
        for (const name of ["ArtifactAuthz", "ArtifactGroupMember", "ArtifactGroup"]) all("moqui.security." + name, {artifactGroupId: ARTIFACT}).deleteAll()
        for (const userGroupId of Object.keys(GROUPS))
            for (const name of ["UserGroupPermission", "UserGroupMember", "UserGroup"]) all("moqui.security." + name, {userGroupId}).deleteAll()
        all("moqui.security.UserAccount", {}).condition("userId", "in", USERS).deleteAll()
    }
})

feature("an account from outside gets no drive of its own and an empty list, and staff and a household's member and child get theirs", {
    when() {
        const ask = userId => {
            const made = as(userId, "ensure#PersonalDrive")
            const {driveList, personalDriveId, error} = as(userId, "get#UserDrives")
            const shared = as(userId, "create#Drive", {driveName: "Shared by " + userId}).error
            const picker = as(userId, "org.moqui.comms.FilePickerServices.get#PickerData", {checkOnly: true})
            return {made: made.error, hasOne: !!made.driveId, listed: Array.from(driveList || []).length, isListed: !!personalDriveId, error, shared,
                offered: picker.hasDrive === true, pickerError: picker.error, stored: ownDrives(userId).length}
        }
        const asked = Object.fromEntries([CUSTOMER, GUEST, STAFF, MEMBER, CHILD].map(userId => [userId, ask(userId)]))
        // for them, by the system
        const bySystem = (() => {
            ec.service.sync().name(F + "ensure#PersonalDrive").parameter("userId", CUSTOMER).disableAuthz().call()
            const error = ec.message.getErrorsString().trim()
            ec.message.clearErrors()
            return error
        })()
        return {asked, bySystem, after: ownDrives(CUSTOMER).length}
    },
    then({asked, bySystem, after}) {
        [CUSTOMER, GUEST].every(userId => JSON.stringify(asked[userId]) === JSON.stringify({made: NO, hasOne: false, listed: 0, isListed: false, error: "",
            shared: NO, offered: false, pickerError: "", stored: 0}))
        [STAFF, MEMBER, CHILD].every(userId => JSON.stringify(asked[userId]) === JSON.stringify({made: "", hasOne: true, listed: 1, isListed: true, error: "",
            shared: "", offered: true, pickerError: "", stored: 2}))
        bySystem == NO
        after == 0
    }
})

feature("the drive of somebody who is from outside now is read and emptied and takes nothing new, by a share or a link neither", {
    when() {
        const {driveId} = as(LEFT, "ensure#PersonalDrive")
        const put = (userId, path, text, folder = "") =>
            outcome(as(userId, "upload#Resource", {driveId, path: folder, fileList: [text], relativePathList: [path]}), "uploadedList")
        const before = [put(LEFT, "old.txt", "old"), put(LEFT, "gone.txt", "gone"), put(LEFT, "drop/a.txt", "a")]
        const link = as(LEFT, "share#Resource", {driveId, path: "drop", isLink: "Y", permissionEnumId: "RspUpload"})
        const shared = [CUSTOMER, STAFF].map(sharedWithUserId => as(LEFT, "share#Resource", {driveId, path: "drop", sharedWithUserId, permissionEnumId: "RspEdit"}).error)
        all("moqui.security.UserGroupMember", {userId: LEFT}).deleteAll()

        const {personalDriveId, driveList} = as(LEFT, "get#UserDrives")
        const {folder} = as(LEFT, "list#Folder", {driveId, path: ""})
        const access = as(LEFT, "get#DriveAccess", {driveId})
        const trashed = as(LEFT, "trash#Resource", {driveId, path: "gone.txt"})
        const trashId = Array.from(trashed.trashList || [])[0]?.trashId
        return {
            before, link: link.error, shared,
            listed: [personalDriveId === driveId, Array.from(driveList).map(drive => [drive.canWrite, drive.canTrash])],
            folder: [folder.canWrite, folder.canTrash],
            may: [access.level, access.canWrite, access.canUpload, access.canTrash],
            read: Array.from(as(LEFT, "list#Folder", {driveId, path: ""}).fileList || []).map(({name}) => name).sort(),
            refused: {
                ensure: as(LEFT, "ensure#PersonalDrive").error,
                upload: put(LEFT, "new.txt", "new"),
                over: put(LEFT, "old.txt", "more"),
                text: as(LEFT, "save#Text", {driveId, path: "old.txt", text: "more"}).error,
                folder: as(LEFT, "create#Folder", {driveId, path: "", name: "New"}).error,
                copy: as(LEFT, "copy#Resource", {driveId, path: "old.txt", toDriveId: driveId, toPath: "drop"}).error,
                capture: as(LEFT, "capture#File", {contentType: "image/png", data: "iVBORw0KGgo=", title: "x"}).error,
                share: as(LEFT, "share#Resource", {driveId, path: "drop", sharedWithUserId: GUEST, permissionEnumId: "RspEdit"}).error,
                customer: put(CUSTOMER, "b.txt", "b", "drop"),
                link: outcome(as(CUSTOMER, "upload#PublicShare", {token: link.linkToken, fileList: [uploadedFile("b.txt", "b")]}), "uploadedList")
            },
            staff: put(STAFF, "c.txt", "c", "drop"),
            restored: as(LEFT, "restore#Resource", {trashId}).error,
            again: outcome(as(LEFT, "trash#Resource", {driveId, path: "gone.txt"}), "trashList"),
            emptied: as(LEFT, "empty#Trash", {driveId})
        }
    },
    then({before, link, shared, listed, folder, may, read, refused, staff, restored, again, emptied}) {
        before == ["created", "created", "created"] && link == "" && shared == ["", ""]
        listed == [true, [[false, true]]]
        folder == [false, true]
        may == [3, false, false, true]
        read == ["drop", "old.txt"]
        refused.ensure == NO && refused.capture == NO
        refused.upload.includes("may not upload") && refused.over.includes("may not upload")
        refused.text.includes("may not change") && refused.folder.includes("may not change") && refused.copy.includes("may not change")
        refused.share.includes("read only")
        refused.customer.includes("may not upload")
        !["", "created", "renamed", "replaced"].includes(refused.link)
        staff == "created"
        restored == "" && again == "trashed"
        emptied.error == "" && emptied.deletedCount == 1
    }
})

feature("so are the shared drives that somebody made who is from outside now, kept as files or in git, and a colleague writes in them", {
    when() {
        const drives = ["folder", "gitDb"].map(storage => {
            const made = as(MAKER, "create#Drive", {driveName: "Made as " + storage, storage, memberList: [{userId: STAFF, permissionEnumId: "RdpManage"}, {userId: CUSTOMER, permissionEnumId: "RdpEdit"}]})
            return {storage, driveId: made.driveId, error: made.error}
        })
        const put = (userId, driveId, path) => outcome(as(userId, "upload#Resource", {driveId, path: "", fileList: ["text"], relativePathList: [path]}), "uploadedList")
        const before = drives.map(({driveId}) => put(MAKER, driveId, "old.txt"))
        const [{driveId: first}] = drives
        // a colleague who manages the drive makes links
        const link = permissionEnumId => as(STAFF, "share#Resource", {driveId: first, path: "", permissionEnumId, isLink: "Y"}).error
        const links = [link("RspUpload")]
        all("moqui.security.UserGroupMember", {userId: MAKER}).deleteAll()
        links.push(link("RspUpload"), link("RspView"))
        return {
            links,
            made: drives.map(({error}) => error), before,
            after: drives.map(({driveId}) => {
                const access = as(MAKER, "get#DriveAccess", {driveId})
                return {may: [access.level, access.canWrite, access.canUpload, access.canTrash], maker: put(MAKER, driveId, "new.txt"), customer: put(CUSTOMER, driveId, "new.txt"),
                    staff: put(STAFF, driveId, "staff.txt"), trashed: outcome(as(MAKER, "trash#Resource", {driveId, path: "old.txt"}), "trashList")}
            })
        }
    },
    then({links, made, before, after}) {
        links == ["", "Whoever made this drive is from outside now, so nothing comes in by a link", ""]
        made == ["", ""] && before == ["created", "created"]
        for (const {may, maker, customer, staff, trashed} of after) {
            assert.deepEqual([may, staff, trashed], [[3, false, false, true], "created", "trashed"])
            assert.ok(maker.includes("may not upload") && customer.includes("may not upload"), `${maker} | ${customer}`)
        }
    }
})

feature("a file in parts is refused before its first part where the whole file would be, and what was begun before is not put there and is cleaned up", {
    when() {
        const U = "org.moqui.resource.UploadServices."
        const size = 300000
        const bytes = count => new Uint8Array(count).fill(65)
        const {driveId} = as(SENDER, "ensure#PersonalDrive")
        const git = as(SENDER, "create#Drive", {driveName: "Sent", storage: "gitDb"}).driveId
        const theirs = as(STAFF, "create#Drive", {driveName: "Of staff", memberList: [{userId: SENDER, permissionEnumId: "RdpEdit"}]}).driveId
        const start = (uploadId, to, more = {}) => as(SENDER, U + "start#Upload", {uploadId, driveId: to, fileName: uploadId + ".txt", totalSize: size, ...more}).error
        const send = (uploadId, offset, count) => as(SENDER, U + "send#UploadPart", {uploadId, offset, part: bytes(count)}).receivedSize
        const uploads = () => Array.from(all("moqui.resource.ResourceUpload", {userId: SENDER}).orderBy("uploadId").list(), row => `${row.uploadId} ${row.status}`)
        const parts = () => Number(all("moqui.resource.ContentBlobChunk", {}).count())
        const none = parts()
        const before = [start("half", driveId), send("half", 0, 290000), start("group", git, {uploadGroupId: "G"}), send("group", 0, size), as(SENDER, U + "finish#Upload", {uploadId: "group"}).status]
        const kept = parts()
        all("moqui.security.UserGroupMember", {userId: SENDER}).deleteAll()
        const refused = [start("new", driveId), start("new", git), start("half", driveId)]
        const after = [uploads(), parts() === kept]
        send("half", 290000, 10000)
        const ends = [as(SENDER, U + "finish#Upload", {uploadId: "half"}).error, ...Array.from(as(SENDER, U + "finish#UploadGroup", {uploadGroupId: "G"}).itemList, row => row.status + ": " + row.message)]
        const names = [driveId, git].map(id => Array.from(as(SENDER, "list#Folder", {driveId: id}).fileList || [], row => row.name).join())
        const shared = [start("shared", theirs), send("shared", 0, size), as(SENDER, U + "finish#Upload", {uploadId: "shared"}).status]
        const large = as(SENDER, U + "start#Upload", {uploadId: "large", driveId: theirs, fileName: "large", totalSize: 60 * 1024 ** 3}).error
        all("moqui.resource.ResourceUpload", {userId: SENDER}).updateAll({lastPartDate: 0})
        ec.service.sync().name(U + "clean#Uploads").call()
        ec.message.clearErrors()
        const cleaned = [uploads().length, parts() - none]
        return {before, refused, after, ends, names, shared, large, cleaned}
    },
    then({before, refused, after, ends, names, shared, large, cleaned}) {
        const NOT = "You may not upload to this folder"
        assert.deepEqual(before, ["", 290000, "", 300000, "waiting"])
        assert.deepEqual(refused, [NOT, NOT, NOT])
        assert.deepEqual(after, [["group waiting", "half open"], true])
        ends == [NOT, "open: " + NOT]
        names == ["", ""]
        // in a drive of staff that is shared with it, as any file, up to the limits of uploads
        shared == ["", 300000, "finished"]
        large.includes("the largest that can be uploaded here")
        // the shared file itself is kept in parts
        assert.deepEqual(cleaned, [0, 1])
    }
})

feature("an account from outside writes in the folder of a drive that is shared with it", {
    when() {
        const {driveId} = as(STAFF, "ensure#PersonalDrive")
        const put = (userId, path) => outcome(as(userId, "upload#Resource", {driveId, path: "together", fileList: ["text"], relativePathList: [path]}), "uploadedList")
        const first = put(STAFF, "a.txt")
        const share = as(STAFF, "share#Resource", {driveId, path: "together", sharedWithUserId: CUSTOMER, permissionEnumId: "RspEdit"}).error
        return {first, share, second: put(CUSTOMER, "b.txt"), trashed: outcome(as(CUSTOMER, "trash#Resource", {driveId, path: "together/a.txt"}), "trashList"),
            stored: ownDrives(CUSTOMER).length}
    },
    then({first, share, second, trashed, stored}) {
        first == "created" && share == "" && second == "created"
        trashed == "trashed"
        stored == 0
    }
})
