// org.moqui.media.MediaServices read#SoundInfo: a sound file by its drive is read only for who may view it, a location is taken only from a caller with
// authorization disabled, and a file that is no sound is told of with a reason and no error. What is read of each kind of file is tested in
// crates/moqui-core/src/service/sound/tests.rs. Run: ./moq test framework --spec SoundInfo
const P = "SPEC_SOUND_"
const [ownerId, otherId, driveId] = [P + "OWNER", P + "OTHER", P + "DRIVE"]
const root = "dbresource://drive/spec/" + driveId
const M = "org.moqui.media.MediaServices."
// half a second of silence, 8000 bytes a second, with a title and an artist
const letters = text => Array.from(text, letter => letter.charCodeAt(0))
const chunk = (name, body) => [
    ...letters(name),
    body.length & 255,
    body.length >> 8,
    0,
    0,
    ...body,
    ...(body.length % 2 ? [0] : [])
]
const SOUND = Uint8Array.from(
    chunk("RIFF", [
        ...letters("WAVE"),
        ...chunk("fmt ", [1, 0, 1, 0, 0x40, 0x1f, 0, 0, 0x40, 0x1f, 0, 0, 1, 0, 8, 0]),
        ...chunk("LIST", [...letters("INFO"), ...chunk("INAM", letters("Rain\0")), ...chunk("IART", letters("Ann Lee\0"))]),
        ...chunk("data", Array(4000).fill(128))
    ])
)
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
const file = path => ec.resource.getLocationReference(root + "/" + path)
function invoke(name, parameters) {
    const result =
        ec.service
            .sync()
            .name(M + name)
            .parameters(parameters)
            .call() || {}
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
        make("moqui.security.UserGroup", {userGroupId: P + "USERS", description: "Spec sound callers"})
        for (const userId of [ownerId, otherId]) {
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
            make("moqui.security.UserGroupMember", {userGroupId: P + "USERS", userId, fromDate: 0})
        }
        make("moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES", description: "Spec sound services"})
        make("moqui.security.ArtifactGroupMember", {
            artifactGroupId: P + "SERVICES",
            artifactName: M + "read#SoundInfo",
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
            driveName: "Spec sounds",
            driveKindEnumId: "RdkShared",
            rootLocation: root,
            ownerUserId: ownerId,
            createdDate: ec.user.nowTimestamp
        })
        file("rain.wav").putBytes(SOUND)
        file("notes.txt").putText("no sound")
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const name of ["rain.wav", "notes.txt"]) file(name).delete()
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

feature("a sound file is read for who may view it", {
    when() {
        const read = (userId, parameters) => as(userId, () => invoke("read#SoundInfo", parameters))
        const sound = {driveId, path: "rain.wav"}
        return {
            owner: read(ownerId, sound),
            other: read(otherId, sound),
            missing: read(ownerId, {driveId, path: "none.wav"}),
            location: read(ownerId, {location: root + "/rain.wav"}),
            text: read(ownerId, {driveId, path: "notes.txt"})
        }
    },
    then({owner, other, missing, location, text}) {
        owner.error == "" && !owner.reasonCode
        owner.contentType == "audio/wav" && owner.durationMs == 500 && owner.coverArt == false
        owner.tags.title == "Rain" && owner.tags.artist == "Ann Lee"
        other.reasonCode == "notFound" && !other.tags && other.error.includes("File not found")
        missing.reasonCode == "notFound"
        location.reasonCode == "notAllowed" && !location.tags
        // no sound: a reason and no error, so a scan of many goes on
        text.reasonCode == "unsupported" && text.error == ""
    }
})
