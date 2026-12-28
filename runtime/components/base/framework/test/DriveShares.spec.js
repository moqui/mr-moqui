// Whom a share of a drive's file reaches and when it gives nothing (FileServices, resource/Shares.js; docs/data/Revision-Management.md,
// "Access"): a member's own answer to a share with their group, a share whose maker lost the right to the file, and the shares
// and links of a file in the trash, restored, or deleted for good.
// Run: ./moq test framework --spec DriveShares
const F = "org.moqui.resource.FileServices."
const [OWNER, EDITOR, READER, OTHER] = ["OWNER", "EDITOR", "READER", "OTHER"].map(name => "SPEC_DSH_" + name)
const USERS = [OWNER, EDITOR, READER, OTHER]
const GROUP = "SPEC_DSH_GROUP"
let driveId

const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).create()
const all = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz()
function as(userId, action) {
    ec.user.internalLoginUser(userId.toLowerCase())
    return action()
}
function invoke(name, parameters) {
    try {
        const result = ec.service.sync().name(F + name).parameters(Object.assign({driveId}, parameters)).disableAuthz().call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
const put = (path, text) => as(OWNER, () => invoke("upload#Resource", {path: "", fileList: [text], relativePathList: [path]}))
// a save of one file's whole content over the file as it was read
const save = (userId, path, content, expectedDigest, more) => as(userId, () => {
    const slash = path.lastIndexOf("/")
    return invoke("upload#Resource", {path: path.slice(0, Math.max(slash, 0)), fileList: [content], relativePathList: [path.slice(slash + 1)], expectedDigest, ...more})
})
const share = (maker, path, fields) => as(maker, () => invoke("share#Resource", Object.assign({path}, fields)))
const level = (userId, path) => as(userId, () => {
    ec.artifactExecution.enableAuthz()
    try {
        return Number(ec.service.sync().name(F + "get#DriveAccess").parameters({driveId, path}).disableAuthz().call().level)
    } finally {
        ec.artifactExecution.disableAuthz()
    }
})
const levels = (path, users) => users.map(userId => level(userId, path))
const answered = row => row.pending ? " pending" : row.declinedDate ? " declined" : " accepted"
const incoming = userId => as(userId, () => invoke("get#Shares").incomingList).map(row => row.path + answered(row))
// what the owner sees of the shares and links of a path
const states = path => as(OWNER, () => {
    const {outgoingList, linkList} = invoke("get#Shares")
    return outgoingList.concat(linkList).filter(row => row.path === path).map(row => row.state)
})

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of USERS)
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Drive shares spec"})
        for (const userId of [OWNER, READER, OTHER]) make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId, fromDate: 0})
        driveId = as(OWNER, () => invoke("create#Drive", {driveId: null, driveName: "Drive shares spec",
            memberList: [{userId: EDITOR, permissionEnumId: "RdpEdit"}]})).driveId
    },
    setup() { ec.artifactExecution.disableAuthz() },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        all("moqui.resource.ResourceShareDecline", {}).condition("userId", "in", USERS).deleteAll()
        for (const name of ["ResourceShare", "ResourceTrash", "ResourceRecent", "ResourceDriveMember", "ResourceDrive"])
            all("moqui.resource." + name, {driveId}).deleteAll()
        ec.resource.makeChangeSet("dbresource://drive/shared").delete(driveId).commit(null)
        all("moqui.security.UserGroupMember", {userGroupId: GROUP}).deleteAll()
        all("moqui.security.UserGroup", {userGroupId: GROUP}).deleteAll()
        all("moqui.security.UserAccount", {}).condition("userId", "in", USERS).deleteAll()
    }
})

feature("a member who declines a share with their group declines for themselves, and may accept it later", {
    when() {
        put("team/plan.txt", "plan")
        const {shareId} = share(OWNER, "team", {sharedWithUserGroupId: GROUP})
        const users = [READER, OTHER]
        const before = levels("team/plan.txt", users)
        const declined = as(READER, () => invoke("decline#Share", {shareId})).error
        const after = {levels: levels("team/plan.txt", users), reader: incoming(READER), other: incoming(OTHER)}
        as(READER, () => invoke("accept#Share", {shareId}))
        const accepted = {levels: levels("team/plan.txt", users), reader: incoming(READER), other: incoming(OTHER)}
        // a share with one person is theirs to decline whole
        const own = share(OWNER, "team/plan.txt", {sharedWithUserId: EDITOR}).shareId
        as(EDITOR, () => invoke("decline#Share", {shareId: own}))
        return {before, declined, after, accepted, ownDeclined: all("moqui.resource.ResourceShare", {resourceShareId: own}).one().declinedDate}
    },
    then({before, declined, after, accepted, ownDeclined}) {
        before == [1, 1]
        declined == ""
        after.levels == [0, 1]
        after.reader == ["team declined"] && after.other == ["team pending"]
        accepted.levels == [1, 1]
        accepted.reader == ["team accepted"] && accepted.other == ["team pending"]
        ownDeclined != null
    }
})

feature("a share works while its maker may edit the file, by membership or a share that works, and is not made with oneself", {
    when() {
        put("work/a.txt", "a")
        const self = share(EDITOR, "work", {sharedWithUserId: EDITOR, permissionEnumId: "RspEdit"}).error
        // the editor to the reader, the reader to the other, who shares back
        const made = [share(EDITOR, "work", {sharedWithUserId: READER, permissionEnumId: "RspEdit"}),
            share(READER, "work", {sharedWithUserId: OTHER, permissionEnumId: "RspEdit"}),
            share(OTHER, "work", {sharedWithUserId: READER, permissionEnumId: "RspEdit"})].map(row => row.error)
        const users = [READER, OTHER]
        const before = levels("work/a.txt", users)
        const member = () => all("moqui.resource.ResourceDriveMember", {driveId, userId: EDITOR}).one()
        const permit = permissionEnumId => {
            const row = member()
            row.permissionEnumId = permissionEnumId
            row.update()
        }
        permit("RdpView")
        const lowered = {levels: levels("work/a.txt", users), incoming: incoming(READER).filter(path => path.startsWith("work")), states: states("work")}
        permit("RdpEdit")
        return {self, made, before, lowered, back: levels("work/a.txt", users)}
    },
    then({self, made, before, lowered, back}) {
        self.includes("share it with someone else")
        made == ["", "", ""]
        before == [2, 2]
        lowered.levels == [0, 0] && lowered.incoming == []
        lowered.states == ["makerMayNotEdit", "makerMayNotEdit", "makerMayNotEdit"]
        back == [2, 2]
    }
})

feature("the shares and links of a file in the trash come back with it, and end when it is deleted for good, whatever is at the path now; those of a file written over stay", {
    when() {
        const path = "sent/report.txt"
        put(path, "one")
        share(OWNER, path, {sharedWithUserId: READER})
        const {linkToken} = share(OWNER, path, {isLink: "Y"})
        const works = () => [level(READER, path), invoke("check#PublicShareToken", {token: linkToken}).valid]
        const trash = item => as(OWNER, () => invoke("trash#Resource", {path: item})).trashList[0].trashId
        const out = {before: works()}
        put(path, "two")
        out.replaced = works()
        const first = trash(path)
        out.trashed = works()
        out.states = states(path)
        // a write over a file that moves another into its place
        put("sent/new.txt", "three")
        as(OWNER, () => invoke("rename#Resource", {path: "sent/new.txt", newName: "report.txt"}))
        const stranger = as(OTHER, () => invoke("keep#ReplacedShares", {path, trashId: first})).error
        as(OWNER, () => invoke("keep#ReplacedShares", {path, trashId: first}))
        out.moved = [stranger, ...works()]
        const again = trash(path)
        as(OWNER, () => invoke("restore#Resource", {trashId: again}))
        out.restored = works()
        const second = trash("sent")
        put(path, "another file")
        out.another = works()
        // one of the new file is its own
        share(OWNER, path, {sharedWithUserId: OTHER})
        as(OWNER, () => invoke("delete#TrashForever", {trashId: second}))
        out.gone = works()
        out.newShare = level(OTHER, path)
        out.ended = all("moqui.resource.ResourceShare", {driveId, path}).list().filter(row => row.revokedDate != null).length
        return out
    },
    then({before, replaced, trashed, states, moved, restored, another, gone, newShare, ended}) {
        before == [1, true] && replaced == before
        trashed == [0, false]
        states == ["inTrash", "inTrash"]
        moved == ["File not found", 1, true]
        restored == [1, true]
        another == [0, false] && gone == [0, false]
        newShare == 1 && ended == 2
    }
})

feature("a link of one who no longer manages the drive says so, a list of files asks each path, no upload lands in the trash, one that expects a file as it was read writes over no other, and a picture is kept as a PNG beside it", {
    when() {
        const member = () => all("moqui.resource.ResourceDriveMember", {driveId, userId: EDITOR}).one()
        const permit = permissionEnumId => {
            const row = member()
            row.permissionEnumId = permissionEnumId
            row.update()
        }
        for (const name of ["one", "two", "three"]) put(`list/${name}.txt`, name)
        permit("RdpManage")
        share(EDITOR, "list", {isLink: "Y"})
        const managing = states("list")
        permit("RdpEdit")
        const lowered = states("list")
        share(OWNER, "list/one.txt", {sharedWithUserId: READER, permissionEnumId: "RspEdit"})
        const trashList = as(READER, () => invoke("trash#Resource", {pathList: ["list/one.txt", "list/two.txt", "list/../list/three.txt"]})).trashList
        const digest = text => ec.resource.digestText(text), bytes = text => Uint8Array.from(text, char => char.charCodeAt(0))
        const textOf = path => ec.resource.getLocationReference("dbresource://drive/shared/" + driveId + "/" + path).getText()
        const answer = ({uploadedList, conflict, gone, currentDigest, error}) => [(uploadedList || []).map(row => row.outcome).join(), !!conflict, !!gone, currentDigest ?? null, error]
        const saves = {
            stale: answer(save(OWNER, "list/two.txt", bytes("2"), digest("one"))), left: textOf("list/two.txt"),
            // what is there already is saved, though another digest was expected
            same: answer(save(OWNER, "list/two.txt", bytes("two"), digest("one"))),
            matching: answer(save(OWNER, "list/two.txt", bytes("2"), digest("two"))), written: textOf("list/two.txt"),
            gone: answer(save(OWNER, "list/none.txt", bytes("2"), digest("two"))),
            beside: save(OWNER, "list/two.txt", "3", digest("2"), {conflictPolicy: "keepBoth"}).error,
            stranger: answer(save(OTHER, "list/two.txt", "3", digest("2")))
        }
        // one who may only add files to the folder is not told of the file there; one with whom the file alone is shared saves it
        share(OWNER, "list", {sharedWithUserId: READER, permissionEnumId: "RspUpload"})
        saves.uploader = answer(save(READER, "list/two.txt", "3", digest("one")))
        share(OWNER, "list/two.txt", {sharedWithUserId: READER, permissionEnumId: "RspEdit"})
        saves.shared = [answer(save(READER, "list/two.txt", "3", digest("one"))), answer(save(READER, "list/two.txt", "3", digest("2"))), textOf("list/two.txt")]
        const upload = names => as(OWNER, () => invoke("upload#Resource", {path: "", fileList: names.map(() => "x"), relativePathList: names})).uploadedList
        // two pixels of a BMP, and what is none
        const bmp = new Uint8Array([66, 77, 62, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0, 0, 0, 0, 0, 8, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0])
        // a pixel of a TIFF in 32 bit floats, which a PNG cannot hold: each tag's number, type, count and value (an offset past the tags)
        const short = n => [n & 255, n >> 8]
        const tags = [[256, 3, 1, 1], [257, 3, 1, 1], [258, 3, 3, 134], [259, 3, 1, 1], [262, 3, 1, 2], [273, 4, 1, 146], [277, 3, 1, 3], [278, 3, 1, 1],
            [279, 4, 1, 12], [339, 3, 3, 140]].flatMap(([tag, type, count, value]) => [...short(tag), ...short(type), ...short(count), 0, 0, ...short(value), 0, 0])
        const tiff = new Uint8Array([73, 73, 42, 0, 8, 0, 0, 0, 10, 0, ...tags, 0, 0, 0, 0, 32, 0, 32, 0, 32, 0, 3, 0, 3, 0, 3, 0, ...Array(12).fill(0)])
        as(OWNER, () => invoke("upload#Resource", {path: "list", fileList: [bmp, "no picture", tiff], relativePathList: ["Scan 1.bmp", "broken.bmp", "deep.tiff"]}))
        const png = (userId, path) => as(userId, () => invoke("convert#ImageFile", {path}))
        share(OWNER, "list/Scan 1.bmp", {sharedWithUserId: OTHER})
        const pngs = {made: png(OWNER, "list/Scan 1.bmp"), again: png(OWNER, "list/Scan 1.bmp").name,
            refused: [png(OWNER, "list/deep.tiff"), png(OWNER, "list/broken.bmp"), png(OWNER, "list/two.txt"), png(OTHER, "list/Scan 1.bmp"), png(OTHER, "list/broken.bmp")].map(row => row.error)}
        const made = ec.resource.getLocationReference("dbresource://drive/shared/" + driveId + "/list/Scan 1.png")
        pngs.bytes = Array.from(made.openStream().read(0, 8))
        pngs.size = Number(made.size)
        pngs.left = ec.resource.getLocationReference("runtime://tmp/drive-image").directoryEntries.map(entry => entry.fileName)
        return {managing, lowered, pngs, saves, twoDigest: digest("two"), digest2: digest("2"), trashList: trashList.map(row => row.path + " " + row.outcome),
            uploads: upload([".trash/a.txt", "./.TRASH/b/c.txt", "list/.trash/d.txt"]).map(row => row.outcome)}
    },
    then({managing, lowered, pngs, saves, twoDigest, digest2, trashList, uploads}) {
        managing == ["works"]
        lowered == ["makerNotManager"]
        trashList == ["list/two.txt failed", "list/../list/three.txt failed", "list/one.txt trashed"]
        uploads == ["failed", "failed", "created"]
        saves.stale == ["", true, false, twoDigest, ""] && saves.left == "two"
        saves.same == ["replaced", false, false, null, ""]
        saves.matching == ["replaced", false, false, null, ""] && saves.written == "2"
        saves.gone == ["", true, true, null, ""]
        saves.beside.includes("expectedDigest is for one file")
        saves.stranger == ["", false, false, null, "File not found"]
        saves.uploader == ["", false, false, null, "You may not change this file"]
        saves.shared == [["", true, false, digest2, ""], ["replaced", false, false, null, ""], "3"]
        [pngs.made.error, pngs.made.newPath, pngs.made.name, pngs.again] == ["", "list/Scan 1.png", "Scan 1.png", "Scan 1 (2).png"]
        pngs.bytes == [137, 80, 78, 71, 13, 10, 26, 10] && pngs.made.size == pngs.size
        pngs.left == []
        pngs.refused == ["This picture could not be read", "This picture could not be read", "This file is not a picture", "You may not upload to this folder", "File not found"]
    }
})
