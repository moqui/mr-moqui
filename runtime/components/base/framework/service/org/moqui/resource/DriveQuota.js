// What a drive may hold (FileServices.xml): the bytes and the files its row names (ResourceDrive.quotaBytes, quotaFiles), and in a
// personal drive, which its owner manages, no more than the deployer gives every user
// (resource-facade/uploads@personal-drive-max-bytes, @personal-drive-max-files). Empty is no limit, as each ships.
// A value that is no whole number above 0 ("10g") is a mistake, and holds everything out rather than nothing (refusal logs it).
const setting = name => {
    const text = String(ec.factory.getConfValue("resource-facade/uploads@" + name) || "").trim()
    return !text ? null : /^[1-9][0-9]{0,14}$/.test(text) ? Number(text) : 0
}
const {bytesText} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")
const least = (own, most) => (own == null ? most : most == null ? Number(own) : Math.min(Number(own), most))

/** The limits of a drive's row, null for none. */
function limits(row) {
    const personal = row.driveKindEnumId === "RdkPersonal"
    return {
        quotaBytes: least(row.quotaBytes ?? null, personal ? setting("personal-drive-max-bytes") : null),
        quotaFiles: least(row.quotaFiles ?? null, personal ? setting("personal-drive-max-files") : null)
    }
}

/** What `read` answers, null when it cannot be told, which is logged. */
function known(drive, read) {
    try {
        return read()
    } catch (err) {
        ec.logger.warn(`Drive ${drive.driveId} at ${drive.rootLocation}: its files could not be counted: ${err}`)
        return null
    }
}

/**
 * The error for `moreBytes` and `moreFiles` more that do not fit `drive` (get#DriveAccess's): `text` with its name and the
 * limit passed, sizes as people read them, or that what it uses is not known; null when they fit. What takes no more room than was used is never refused.
 * `used` keeps what the drive uses between the calls of one piece of work, which counts it once.
 */
function refusal(drive, moreBytes, moreFiles, text, used = {}) {
    const judge = (most, unit, more) => {
        if (used[unit] == null)
            return ec.l10n.localize("Refused: how much of its quota the drive uses is not known now") + ` (${drive.driveName})`
        if (used[unit] + more <= most) return null
        const name = `personal-drive-max-${unit}`
        if (drive.driveKindEnumId === "RdkPersonal" && setting(name) === 0)
            ec.logger.error(`resource-facade/uploads@${name} is not a whole number, so users' own drives take nothing more`)
        const words = unit === "bytes" ? "(${most}; ${used} used, ${more} more)" : "(${most} files; ${used} used, ${more} more)"
        const shown = value => (unit === "bytes" ? bytesText(value) : String(value))
        const numbers = {most: shown(most), used: shown(used[unit]), more: shown(more)}
        return `${ec.l10n.localize(text)} ${drive.driveName} ${ec.resource.expand(words, "", numbers)}`
    }
    if (drive.quotaBytes != null && moreBytes > 0) {
        // with the call recordings of a personal drive's owner, which count toward its quota
        if (used.bytes === undefined)
            used.bytes = ec.resource.script("component://framework/service/org/moqui/resource/DrivePaths.js").usedBytes(drive)
        const refused = judge(Number(drive.quotaBytes), "bytes", moreBytes)
        if (refused) return refused
    }
    if (drive.quotaFiles != null && moreFiles > 0) {
        if (used.files === undefined) used.files = known(drive, () => Number(ec.resource.getTreeFileCount(drive.rootLocation)))
        return judge(Number(drive.quotaFiles), "files", moreFiles)
    }
    return null
}
;({limits, refusal})
