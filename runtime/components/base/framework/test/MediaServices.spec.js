// org.moqui.media.MediaServices (plans/archive/Media.md §2.3, M2; docs/interfaces/Media-Helper.md "The server's side"): each
// service checks the caller's view access to the source first, as FileServices get#Preview does, so a file the caller
// cannot view is "File not found" whatever else holds; a location is taken only from a caller with authorization
// disabled; and with no media helper (none at media@helper-command, or media@enabled false, or a build without the
// media feature) a job answers reasonCode notAvailable with no error, so a caller such as a preview goes on.
// The jobs themselves are tested on moqui-media's fake helper (crates/moqui-host/src/media/tests.rs).
// Run: ./moq test framework --spec MediaServices
const P = "SPEC_MEDIA_"
const ownerId = P + "OWNER"
const otherId = P + "OTHER"
const driveId = P + "DRIVE"
const root = "dbresource://drive/spec/" + driveId
const M = "org.moqui.media.MediaServices."
const SERVICES = ["probe#Media", "make#Thumbnail", "get#VideoFrames", "get#SoundPart", "get#MediaVariant", "get#MediaPeaks", "copy#MediaWithoutMetadata"]
const GRANTED = [...SERVICES, "transcode#Media"]
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const one = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().one()
// as the user with authorization on: the spec's group is granted the media services (inheriting, as a screen's grant
// does), as an app grants the screen or service that calls them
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
function invoke(name, parameters = {}) {
    try {
        const result =
            ec.service
                .sync()
                .name(M + name)
                .parameters(parameters)
                .call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return Object.assign({}, result, {error})
    } catch (e) {
        ec.message.clearErrors()
        return {error: String(e.message || e)}
    }
}
const each = parameters => SERVICES.map(name => invoke(name, Object.assign({preset: "web-video", endMs: 1000}, parameters)))

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const userId of [ownerId, otherId])
            make("moqui.security.UserAccount", {userId, username: userId.toLowerCase(), userFullName: userId})
        make("moqui.security.UserGroup", {userGroupId: P + "USERS", description: "Spec media callers"})
        for (const userId of [ownerId, otherId])
            make("moqui.security.UserGroupMember", {userGroupId: P + "USERS", userId, fromDate: 0})
        make("moqui.security.ArtifactGroup", {artifactGroupId: P + "SERVICES", description: "Spec media services"})
        for (const name of GRANTED)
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
            driveName: "Spec media",
            driveKindEnumId: "RdkShared",
            rootLocation: root,
            ownerUserId: ownerId,
            createdDate: ec.user.nowTimestamp
        })
        ec.resource.getLocationReference(root + "/clip.webm").putText("not really a video")
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        try {
            ec.resource.getLocationReference(root + "/clip.webm").delete()
        } catch (e) {
            log.warn("spec media file not removed: " + e)
        }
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

feature("a file the caller cannot view is not found, and a location needs a caller that checked its own access", {
    when() {
        return {
            // another user, not a member of the drive: refused before any helper is asked for
            other: as(otherId, () => each({driveId, path: "clip.webm"})),
            climb: as(ownerId, () => each({driveId, path: "../" + driveId + "/clip.webm"})),
            missing: as(ownerId, () => each({driveId, path: "nothing-here.webm"})),
            location: as(ownerId, () => each({location: root + "/clip.webm"})),
            neither: as(ownerId, () => each({})),
            // a transcode's output location is an internal caller's to name, never one with authorization on
            output: as(ownerId, () =>
                invoke("transcode#Media", {driveId, path: "clip.webm", preset: "web-video", outputLocation: root + "/out.webm"})
            ),
            // a version the file does not have is not found
            version: as(ownerId, () => each({driveId, path: "clip.webm", versionName: "no-such-version"}))
        }
    },
    then({other, climb, missing, location, neither, output, version}) {
        other.every(out => out.reasonCode == "notFound" && out.error.includes("File not found"))
        climb.every(out => out.reasonCode == "notFound")
        missing.every(out => out.reasonCode == "notFound")
        location.every(out => out.reasonCode == "notAllowed" && out.error.includes("authorization disabled"))
        neither.every(out => out.reasonCode == "badRequest")
        output.reasonCode == "notAllowed" && output.error.includes("authorization disabled")
        version.every(out => out.reasonCode == "notFound")
    }
})

feature("with no media helper a job answers notAvailable, with no error; a preset that is not one is refused", {
    when() {
        const file = {driveId, path: "clip.webm"}
        return {
            missing: withConf("media@helper-command", "/nonexistent/spec-media/moqui-gpl-helper", () =>
                as(ownerId, () => each(file))
            ),
            off: withConf("media@enabled", "false", () => as(ownerId, () => each(file))),
            preset: as(ownerId, () => invoke("get#MediaVariant", Object.assign({preset: "-vf movie=/etc/passwd"}, file))),
            status: withConf("media@enabled", "false", () => invoke("get#MediaStatus").status),
            // more than five minutes of sound at once, or none
            parts: as(ownerId, () => [{endMs: 300001}, {startMs: 5, endMs: 5}].map(part => invoke("get#SoundPart", {...file, ...part})))
        }
    },
    then({missing, off, preset, status, parts}) {
        parts.every(out => out.reasonCode == "badRequest" && out.error.includes("300 seconds"))
        missing.every(out => out.reasonCode == "notAvailable" && out.error == "" && out.message.includes("not available"))
        // a fixed message: nothing of the server's paths or the helper's words
        missing.every(out => !out.message.includes("/") && !out.message.includes("moqui-gpl-helper"))
        off.every(out => out.reasonCode == "notAvailable" && out.error == "")
        preset.reasonCode == "unknownPreset" || preset.reasonCode == "notAvailable"
        status.found == false && ["off", "notBuilt"].includes(status.state)
    }
})
