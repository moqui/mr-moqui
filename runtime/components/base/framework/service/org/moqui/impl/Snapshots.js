// The entity data snapshots of runtime/db/snapshot (EntityServices.xml export#EntityDataSnapshot, Tools' Data > Snapshots). What a
// snapshot holds depends on who makes it: every entity and field for a holder of the sealed ADMIN_BACKUP_DOWNLOAD, and no
// restricted entity, password or encrypted field for anyone else (a job with no user too). The export names the second kind,
// <name>-partial.zip, and gives that ending to no other file, so a file without it, an uploaded one or one of unknown origin
// among them, is a full one: only a holder downloads or deletes it.
const permission = "ADMIN_BACKUP_DOWNLOAD"
const ending = "-partial"
const holds = () => ec.user.hasPermission(permission)
const partialName = baseName => String(baseName).toLowerCase().endsWith(ending)

// The base name of the zip an export writes for the current user, from the name asked for or a dated one; null, with the error
// added, when the name is not one path segment or is a partial snapshot's and the user makes full ones.
function exportName(baseFilename) {
    const name = baseFilename ? String(baseFilename) : `MoquiSnapshot-${ec.l10n.format(ec.user.nowTimestamp, "yyyyMMdd-HHmm")}`
    if (!WebUtilities.isSafeSinglePathSegment(name)) {
        ec.message.addError(ec.l10n.localize("The snapshot name must be one file name, with no path"))
        return null
    }
    if (!holds()) return name.endsWith(ending) ? name : name + ending
    if (partialName(name)) {
        ec.message.addError(ec.l10n.localize("A name that ends in -partial is for a snapshot with no restricted records: choose another name"))
        return null
    }
    return name
}
// Whether an uploaded file may have this name: a partial snapshot's is the export's to give.
const uploadable = filename => !partialName(String(filename).replace(/\.zip$/i, ""))
// Whether the current user may download or delete a snapshot file.
const allowed = filename => String(filename).endsWith(ending + ".zip") || holds()

;({permission, exportName, uploadable, allowed})
