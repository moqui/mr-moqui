// v5.0.0-5.2.4 (docs/security/proofs/V5-File-Handling.md): what the deployer gives each user's own drive (resource-facade/uploads
// personal-drive-max-bytes and personal-drive-max-files) holds there whatever the drive's own row says, and in no other
// drive; both are empty as shipped. The drive's own limits, on database and git storage, are proved by moqui-git's
// files_tests.rs. It does not prove a limit on how many shared drives a user makes.
// Run: ./moq test framework --spec DriveQuota
const userId = "SPEC_DRIVE_QUOTA"
const F = "org.moqui.resource.FileServices."
const drives = {}

/** The error of a service call, "" for none. */
function save(driveId, path, text) {
    try {
        ec.service.sync().name(F + "save#Text").parameters({driveId, path, text}).call()
        return ec.message.hasError() ? ec.message.errorsString : ""
    } catch (err) {
        return String(err.message || err)
    } finally {
        ec.message.clearErrors()
    }
}

/** Delete a folder with all in it. */
function removeTree(ref) {
    if (ref.isDirectory()) for (const entry of ref.getDirectoryEntries()) removeTree(entry)
    ref.delete()
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.security.UserAccount").setAll({userId, username: "spec.drivequota", userFullName: "Drive Quota"}).create()
        // in a group, as staff are: who is in none is from outside and has no drive
        ec.entity.makeValue("moqui.security.UserGroup").setAll({userGroupId: userId, description: "Spec: drive quota"}).create()
        ec.entity.makeValue("moqui.security.UserGroupMember").setAll({userGroupId: userId, userId, fromDate: 0}).setSequencedIdPrimary().create()
        ec.user.internalLoginUser("spec.drivequota")
        drives.own = ec.service.sync().name(F + "get#UserDrives").call().personalDriveId
        drives.shared = ec.service.sync().name(F + "create#Drive").parameters({driveName: "Spec quota"}).call().driveId
    },
    cleanupSpec() {
        for (const driveId of Object.values(drives)) {
            const drive = ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).one()
            const root = ec.resource.getLocationReference(drive.rootLocation)
            if (root.getExists()) removeTree(root)
            for (const name of ["ResourceRecent", "ResourceDriveMember"])
                ec.entity.find("moqui.resource." + name).condition("driveId", driveId).deleteAll()
            drive.delete()
        }
        ec.user.internalLoginUser("john.doe")
        for (const name of ["UserGroupMember", "UserGroup"]) ec.entity.find("moqui.security." + name).condition("userGroupId", userId).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", userId).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("a user's own drive holds no more bytes and files than the deployer gives, and a shared one is not held to that", {
    when() {
        const UPLOADS = "resource-facade/uploads@"
        const free = save(drives.own, "one.txt", "12345")
        const few = withConf(UPLOADS + "personal-drive-max-files", "2", () => ({
            second: save(drives.own, "two.txt", "12345"),
            third: save(drives.own, "three.txt", "1"),
            again: save(drives.own, "two.txt", "1234567"),
            shared: ["a", "b", "c"].map(name => save(drives.shared, name + ".txt", "1")).join("")
        }))
        const small = withConf(UPLOADS + "personal-drive-max-bytes", "20", () => {
            ec.service.sync().name(F + "update#Drive").parameters({driveId: drives.own, quotaBytes: 1000}).call()
            return {
                fits: save(drives.own, "three.txt", "12345678"),
                over: save(drives.own, "four.txt", "1"),
                given: ec.service.sync().name(F + "get#DriveAccess").parameters({driveId: drives.own}).call().drive.quotaBytes
            }
        })
        const mistaken = withConf(UPLOADS + "personal-drive-max-bytes", "10g", () => save(drives.own, "four.txt", "1"))
        return {free, few, small, mistaken, after: save(drives.own, "four.txt", "1")}
    },
    then({free, few, small, mistaken, after}) {
        free == ""
        few.second == "" && few.again == "" && few.shared == ""
        few.third.includes("would pass the quota of drive") && few.third.includes("(2 files; 2 used, 1 more)")
        small.fits == ""
        small.over.includes("(20 bytes; 20 used, 1 more)")
        small.given == 20
        // no number is no limit by mistake: nothing more is taken
        mistaken.includes("(0 bytes;")
        after == ""
    }
})
