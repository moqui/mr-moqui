// What a drive may hold (FileServices.xml): the bytes and the files its row names (ResourceDrive.quotaBytes, quotaFiles), and in a
// personal drive, which its owner manages, no more than the deployer gives every user
// (resource-facade/uploads@personal-drive-max-bytes, @personal-drive-max-files). Empty is no limit, as each ships.
const setting = name => {
    const most = Number(ec.factory.getConfValue("resource-facade/uploads@" + name))
    return most > 0 ? most : null
}
const least = (own, most) => (own == null ? most : most == null ? Number(own) : Math.min(Number(own), most))

/** The limits of a drive's row, null for none. */
function limits(row) {
    const personal = row.driveKindEnumId === "RdkPersonal"
    return {
        quotaBytes: least(row.quotaBytes ?? null, personal ? setting("personal-drive-max-bytes") : null),
        quotaFiles: least(row.quotaFiles ?? null, personal ? setting("personal-drive-max-files") : null)
    }
}

/**
 * Why `moreBytes` and `moreFiles` more do not fit `drive` (get#DriveAccess's): its name with the limit passed, for the end of a
 * message; null when they fit. What takes no more room than was used is never refused.
 */
function over(drive, moreBytes, moreFiles) {
    const root = drive.rootLocation.replace(/\/+$/, "")
    const passed = (most, used, more, unit) =>
        used + more > most ? ` ${drive.driveName} (${most} ${unit}; ${used} used, ${more} more)` : null
    if (drive.quotaBytes != null && moreBytes > 0) {
        // a personal drive's owner's call recordings count toward its quota (CallRecordings.js)
        const recordings =
            drive.driveKindEnumId === "RdkPersonal" && drive.ownerUserId
                ? Number(
                      ec.service
                          .sync()
                          .name("org.moqui.call.CallRecordingServices.get#RecordingBytes")
                          .parameter("userId", drive.ownerUserId)
                          .disableAuthz()
                          .call()?.recordingBytes || 0
                  )
                : 0
        const refused = passed(drive.quotaBytes, ec.resource.getTreeSize(root) + recordings, moreBytes, "bytes")
        if (refused) return refused
    }
    if (drive.quotaFiles != null && moreFiles > 0)
        return passed(drive.quotaFiles, ec.resource.getTreeFileCount(root), moreFiles, "files")
    return null
}
;({limits, over})
