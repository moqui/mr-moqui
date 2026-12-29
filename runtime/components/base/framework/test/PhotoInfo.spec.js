// org.moqui.media.MediaServices read#ImageInfo and copy#ImageWithoutMetadata: a photo's file by its drive is read only for who
// may view it, a location is taken only from a caller with authorization disabled, and a file that cannot be copied leaves
// no copy. What is read of each kind of photo is tested in crates/moqui-core/src/service/photo/tests.rs. And the pictures made of
// it, get#DerivedPicture with make and remove, whose store and turns are tested in crates/moqui-core/src/service/derived/tests.rs.
// Run: ./moq test framework --spec PhotoInfo
const P = "SPEC_PHOTO_"
const [ownerId, otherId, driveId] = [P + "OWNER", P + "OTHER", P + "DRIVE"]
const root = "dbresource://drive/spec/" + driveId
const M = "org.moqui.media.MediaServices."
// a png of two pixels whose EXIF turns it a quarter and says when and where it was taken, a made-up place
const PHOTO =
    "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAvmVYSWZJSSoACAAAAAMAEgEDAAEAAAAGAAAAaYcEAAEAAAAyAAAA" +
    "JYgEAAEAAABYAAAAAAAAAAEAA5ACABQAAABEAAAAAAAAADIwMjY6MDc6MDQgMTg6MzA6MDUABAABAAIAAgAAAE4AAAACAAUAAwAA" +
    "AI4AAAADAAIAAgAAAFcAAAAEAAUAAwAAAKYAAAAAAAAADAAAAAEAAAAeAAAAAQAAAAAAAAABAAAALQAAAAEAAAAPAAAAAQAAAAAA" +
    "AAABAAAAvyrubAAAAA1JREFUeJxjOCEHBCcAByMCCeRYiDkAAAAASUVORK5CYII="
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
const file = path => ec.resource.getLocationReference(root + "/" + path)
function invoke(name, parameters) {
    const result = ec.service.sync().name(M + name).parameters(parameters).call() || {}
    const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
    ec.message.clearErrors()
    return Object.assign({}, result, {error})
}
// as a user with authorization on, granted the services as a screen that calls them grants them
function as(userId, action) {
    ec.user.internalLoginUser(one("moqui.security.UserAccount", {userId}).username)
    ec.artifactExecution.enableAuthz()
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserGroup", {userGroupId: P + "USERS", description: "Spec photo callers"})
        for (const userId of [ownerId, otherId]) {
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
            make("moqui.security.UserGroupMember", {userGroupId: P + "USERS", userId, fromDate: 0})
        }
        make("moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES", description: "Spec photo services"})
        for (const name of ["read#ImageInfo", "copy#ImageWithoutMetadata", "get#DerivedPicture", "remove#DerivedPictures"])
            make("moqui.security.ArtifactGroupMember", {
                artifactGroupId: P + "SERVICES",
                artifactName: M + name,
                artifactTypeEnumId: "AT_SERVICE",
                inheritAuthz: "Y"
            })
        make("moqui.security.ArtifactAuthz", {
            artifactAuthzId: P + "SERVICES",
            userGroupId: P + "USERS",
            artifactGroupId: P + "SERVICES",
            authzTypeEnumId: "AUTHZT_ALLOW",
            authzActionEnumId: "AUTHZA_ALL"
        })
        make("moqui.resource.ResourceDrive", {
            driveId,
            driveName: "Spec photos",
            driveKindEnumId: "RdkShared",
            rootLocation: root,
            ownerUserId: ownerId,
            createdDate: ec.user.nowTimestamp
        })
        file("gate.png").putBytes(StringUtilities.base64Decode(PHOTO))
        file("notes.txt").putText("no photo")
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const name of ["gate.png", "notes.txt", "copy.png", "moved.png"]) file(name).delete()
        for (const [entityName, conditions] of [
            ["moqui.resource.ResourceDrive", {driveId}],
            ["moqui.security.ArtifactAuthz", {artifactAuthzId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroupMember", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES"}],
            ["moqui.security.UserGroupMember", {userGroupId: P + "USERS"}],
            ["moqui.security.UserGroup", {userGroupId: P + "USERS"}]
        ])
            ec.entity.find(entityName).condition(conditions).deleteAll()
        for (const userId of [ownerId, otherId])
            ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a photo is read for who may view its file", {
    when() {
        const photo = {driveId, path: "gate.png"}
        const outputLocation = root + "/copy.png"
        return {
            owner: as(ownerId, () => invoke("read#ImageInfo", photo)),
            other: as(otherId, () => invoke("read#ImageInfo", photo)),
            missing: as(ownerId, () => invoke("read#ImageInfo", {driveId, path: "none.png"})),
            location: as(ownerId, () => invoke("read#ImageInfo", {location: root + "/gate.png"})),
            text: as(ownerId, () => invoke("read#ImageInfo", {driveId, path: "notes.txt"})),
            copy: as(ownerId, () => invoke("copy#ImageWithoutMetadata", {...photo, outputLocation}))
        }
    },
    then({owner, other, missing, location, text, copy}) {
        owner.error == "" && !owner.reasonCode
        owner.contentType == "image/png" && owner.width == 1 && owner.height == 2 && owner.orientation == 6
        owner.takenDay == "2026-07-04" && owner.takenLocal == "2026-07-04T18:30:05"
        // no zone is said, so no instant is
        !owner.takenDate && !owner.takenZone
        owner.latitude == 12.5 && owner.longitude == -45.25
        other.reasonCode == "notFound" && !other.takenDay && other.error.includes("File not found")
        missing.reasonCode == "notFound"
        location.reasonCode == "notAllowed"
        // no photo: a reason and no error, so a scan of many goes on
        text.reasonCode == "unsupported" && text.error == ""
        copy.reasonCode == "notAllowed" && !copy.outputLocation
    }
})

feature("a copy says nothing of the photo, and there is none of what cannot be copied", {
    when() {
        const outputLocation = root + "/copy.png"
        const refused = invoke("copy#ImageWithoutMetadata", {location: root + "/notes.txt", outputLocation})
        const none = !file("copy.png").exists
        const itself = invoke("copy#ImageWithoutMetadata", {location: root + "/gate.png", outputLocation: root + "/gate.png"})
        const copy = invoke("copy#ImageWithoutMetadata", {location: root + "/gate.png", outputLocation})
        return {refused, none, itself, copy, read: invoke("read#ImageInfo", {location: outputLocation})}
    },
    then({refused, none, itself, copy, read}) {
        refused.reasonCode == "unsupported" && !refused.outputLocation && none
        itself.reasonCode == "badRequest"
        !copy.reasonCode && copy.outputLocation == root + "/copy.png" && copy.redrawn == false
        copy.contentType == "image/png" && copy.width == 1 && copy.height == 2 && copy.bytes > 0
        read.orientation == 6 && read.width == 1
        !read.takenDay && !read.takenSource && read.latitude == null && read.positionSource == null
    }
})

feature("a derived picture is given to who may view the file, and is kept by its content", {
    when() {
        const photo = {driveId, path: "gate.png"}
        const ahead = invoke("make#DerivedPictures", {location: root + "/gate.png", sizeList: [960, 320]})
        const owner = as(ownerId, () => invoke("get#DerivedPicture", photo))
        const text = as(ownerId, () => invoke("get#DerivedPicture", {driveId, path: "notes.txt", size: 960}))
        const refused = {
            other: as(otherId, () => invoke("get#DerivedPicture", photo)),
            missing: as(ownerId, () => invoke("get#DerivedPicture", {driveId, path: "none.png"})),
            location: as(ownerId, () => invoke("get#DerivedPicture", {location: root + "/gate.png"})),
            size: as(ownerId, () => invoke("get#DerivedPicture", {...photo, size: 5000})),
            remove: as(ownerId, () => invoke("remove#DerivedPictures", photo))
        }
        // a tag of another file is passed over, whoever gives it
        const contentTag = ec.resource.getContentAddress(root + "/gate.png").tag
        const tagged = invoke("get#DerivedPicture", {location: root + "/notes.txt", contentTag})
        file("gate.png").move(root + "/moved.png")
        const moved = invoke("get#DerivedPicture", {location: root + "/moved.png", contentTag, size: 2048})
        file("moved.png").delete()
        const removed = invoke("remove#DerivedPictures", {location: root + "/moved.png", contentTag})
        return {ahead, owner, text, refused, tagged, moved, removed, left: ec.resource.getLocationReference(owner.pictureLocation).exists}
    },
    then({ahead, owner, text, refused, tagged, moved, removed, left}) {
        ahead.error == "" && ahead.made == true && ahead.sourceWidth == 1 && ahead.sourceHeight == 2
        owner.error == "" && !owner.reasonCode && owner.made == false
        owner.contentType == "image/jpeg" && owner.width == 1 && owner.height == 2
        owner.placeholder == ahead.placeholder && /^1x2-[0-9a-f]{6}$/.test(owner.placeholder)
        // no picture of it: a reason and no error, so a page of many goes on
        text.reasonCode == "unsupported" && text.error == "" && !text.pictureLocation
        refused.other.reasonCode == "notFound" && !refused.other.pictureLocation && refused.other.error.includes("File not found")
        refused.missing.reasonCode == "notFound"
        refused.location.reasonCode == "notAllowed" && refused.remove.reasonCode == "notAllowed"
        refused.size.reasonCode == "badRequest"
        tagged.reasonCode == "unsupported"
        moved.made == false && moved.pictureLocation == owner.pictureLocation
        removed.removedCount == 2 && !left
    }
})
