// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The trash of dbresource:// (org.moqui.resource.TrashServices; docs/data/Revision-Management.md, "Trash"). A
// dbresource file keeps its own versions but the tree keeps no history, so a delete a user makes moves the file or
// folder, with its history, into a trash folder and records it in moqui.resource.ResourceTrash: under a drive's root into
// that drive's .trash/<trashId>/<name> (as FileServices.trash#Resource, so Files shows and restores it), elsewhere into
// dbresource://.trash/<trashId>/<name> (System, Resource, Trash). purge#Trash deletes what has been in a trash longer
// than resource-facade@trash-days. A drive on a folder of the server (disk://) has its trash on the same disk, in the same
// way. Other storage is deleted as before: git keeps the history.

const TRASH = 'moqui.resource.ResourceTrash'
const DRIVE = 'moqui.resource.ResourceDrive'
/** The root trash folder, outside every drive. */
const ROOT_TRASH = 'dbresource://.trash'
const DAY_MS = 86400000

const {find, toMillis: ms, nowMillis: nowMs} = ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const firstLine = (err) => String(err && err.message ? err.message : err).split('\n')[0]
/** A refusal the user reads: an error of the service, not a failure logged with its stack. */
class Refusal extends Error {}
const refuse = (text, values) => { throw new Refusal(values ? ec.resource.expand(text, '', values) : ec.l10n.localize(text)) }

/** Days an item stays in a trash before purge#Trash deletes it; 0 keeps it. */
function trashDays() {
  const days = Math.floor(Number(ec.factory.getConfValue('resource-facade@trash-days') ?? 30))
  return Number.isFinite(days) && days >= 0 ? days : 30
}

/** The location without a trailing '/'. */
const trimmed = (location) => String(location || '').trim().replace(/\/+$/, '')
const isDb = (location) => location.startsWith('dbresource:')
/** A location whose drive keeps what is deleted in its .trash folder. */
const keepsTrash = (location) => isDb(location) || location.startsWith('disk:')
/** The path of a dbresource:// or disk:// location, its segments joined by '/' (no '.', no empty segment). */
const dbPath = (location) => location.replace(/^(dbresource|disk):\/*/, '').split('/').filter((part) => part && part !== '.').join('/')
const nameOf = (location) => location.slice(location.lastIndexOf('/') + 1)
/** The parent of a location, or null at the top of its scheme (where a change set has no root). */
function parentOf(location) {
  const scheme = location.indexOf('://')
  const slash = location.lastIndexOf('/')
  return scheme >= 0 && slash <= scheme + 2 ? null : location.slice(0, slash)
}

function withoutAuthz(work) {
  const was = ec.artifactExecution.disableAuthz()
  try { return work() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}

/** The drive whose root (of the scheme, dbresource or disk) holds the path (the deepest one), with the path under it; null
 * when none does. Only the roots the path is under are looked for, with and without a trailing '/', not every drive. */
function driveOf(path, scheme = 'dbresource') {
  const parts = path.split('/')
  const roots = []
  for (let count = 1; count < parts.length; count++) {
    const root = `${scheme}://` + parts.slice(0, count).join('/')
    roots.push(root, root + '/')
  }
  if (!roots.length) return null
  let found = null
  for (const drive of find(DRIVE).condition('rootLocation', 'in', roots).selectField('driveId,driveKindEnumId,rootLocation').list()) {
    const rootPath = dbPath(String(drive.rootLocation || ''))
    if (found == null || rootPath.length > found.rootPath.length) {
      found = {driveId: drive.driveId, kind: drive.driveKindEnumId, root: `${scheme}://${rootPath}`, rootPath, path: path.slice(rootPath.length + 1)}
    }
  }
  return found
}

/** Delete a file or a folder with everything under it, for storage that keeps no trash. */
function deleteTree(location) {
  const parent = parentOf(location)
  if (parent != null) {
    const result = ec.resource.makeChangeSet(parent).delete(nameOf(location)).commit(`Delete ${nameOf(location)}`)
    if (result.failures.length) throw new Error(result.failures[0].error)
    return
  }
  const ref = ec.resource.getLocationReference(location)
  if (ref.isDirectory()) for (const child of ref.getDirectoryEntries()) deleteTree(child.location)
  ref.delete()
}

/**
 * Move items of a drive into its trash with `apply`, which answers the outcome of the change set, and keep their rows, each of
 * planned {value: its ResourceTrash with all fields set, path, trashPath}. On a folder of the server (disk://) a move is done
 * at once and no rollback takes it back, so there the rows are committed first, in a transaction of their own: whatever ends
 * the caller's transaction, or the server, what is in the trash is listed there. The row of one that did not move is taken
 * away again. Answers the failures, by trashPath.
 */
function moveWithRows(root, planned, apply) {
  const onDisk = root.startsWith('disk:')
  const apart = (work) => ec.transaction.runRequireNew(null, 'Trash rows not written', work)
  if (onDisk) apart(() => { for (const row of planned) row.value.create() })
  const failed = {}
  try {
    for (const failure of apply().failures) failed[failure.path] = failure.error
  } catch (err) {
    // what of it moved before it ended stays in the trash, with its row
    if (onDisk) dropRows(planned.filter((row) => ec.resource.getLastChange(`${root}/${row.trashPath}`) == null), apart)
    throw err
  }
  if (onDisk) dropRows(planned.filter((row) => failed[row.trashPath] != null), apart)
  else for (const row of planned) if (failed[row.trashPath] == null) row.value.create()
  return failed
}

function dropRows(rows, apart) {
  if (rows.length) apart(() => { for (const row of rows) find(TRASH).condition('trashId', row.value.trashId).deleteAll() })
}

/**
 * Why the trash copy of an item of a disk:// drive cannot be deleted now, or null when it can, or is truly gone. Where a disk is
 * not mounted its folder may be there and empty, so a copy that is not found says nothing of itself: only when the drive's
 * trash folder is there, or something at the path the item had, is it the storage that has it no more.
 */
function trashNotHere(trash) {
  const from = String(trash.trashLocation || '')
  if (!from.startsWith('disk:') || !from.includes('/.trash/')) return null
  const status = ec.resource.getStorageStatus(from)
  if (!status.available) return status.message
  const holder = from.slice(0, from.lastIndexOf('/'))
  const trashFolder = parentOf(holder)
  if (ec.resource.getLastChange(holder) != null || ec.resource.getLastChange(trashFolder) != null) return null
  if (trash.path && ec.resource.getLastChange(`${parentOf(trashFolder)}/${trash.path}`) != null) return null
  return ec.l10n.localize('The trash of this drive is not there now, so nothing of it was deleted')
}

/** trash#Location: move a dbresource:// file or folder, or one of a drive on disk://, to its trash; delete one of other
 * storage. */
function trashLocation(p) {
  const location = trimmed(p.location)
  if (!location) refuse('No location to trash')
  const scheme = isDb(location) ? 'dbresource' : 'disk'
  if (!isDb(location) && !(keepsTrash(location) && driveOf(dbPath(location), scheme))) {
    if (p.requiredDriveKindEnumId) refuse('This storage cannot retain the file for recovery')
    if (ec.resource.getLastChange(location) == null) return {trashId: null, driveId: null}
    deleteTree(location)
    return {trashId: null, driveId: null}
  }
  const path = dbPath(location)
  if (!path) refuse('The dbresource root is not trashed')
  if (path.split('/').some((part) => part.toLowerCase() === '.trash')) refuse('Already in a trash: ${location}', {location})
  const dbLocation = `${scheme}://${path}`
  const change = ec.resource.getLastChange(dbLocation)
  if (change == null) refuse('Nothing to trash at ${location}', {location})
  let size = change.size ?? null
  if (!change.isFile) { try { size = ec.resource.getTreeSize(dbLocation, 2000) } catch (e) { size = null } }
  return withoutAuthz(() => {
    const trash = ec.entity.makeValue(TRASH)
    trash.setSequencedIdPrimary()
    const name = nameOf(path)
    const drive = driveOf(path, scheme)
    if (p.requiredDriveKindEnumId && drive?.kind !== p.requiredDriveKindEnumId) {
      refuse('This file is outside the drive that keeps its trash')
    }
    const trashPath = `.trash/${trash.trashId}/${name}`
    const trashLocation = drive != null ? `${drive.root}/${trashPath}` : `${ROOT_TRASH}/${trash.trashId}/${name}`
    trash.setFields({driveId: drive ? drive.driveId : null, path: drive ? drive.path : dbLocation,
      isDirectory: change.isFile ? 'N' : 'Y', trashedDate: ec.user.nowTimestamp, trashedByUserId: ec.user.userId || null,
      size: size, trashLocation: trashLocation}, true, null, null)
    if (drive == null) {
      ec.resource.getLocationReference(dbLocation).move(trashLocation)
      trash.create()
    } else {
      // as FileServices.trash#Resource: a change set on the drive's root, so its locks and paths are the drive's
      const failed = moveWithRows(drive.root, [{value: trash, trashPath}], () =>
        ec.resource.makeChangeSet(drive.root).move(drive.path, trashPath).commit(`Delete ${drive.path}`))
      if (failed[trashPath] != null) throw new Error(failed[trashPath])
      ec.resource.script('component://framework/service/org/moqui/resource/Shares.js').trashed(drive.driveId, drive.path, trash.trashId)
      ec.service.sync().name('org.moqui.resource.FileServices.index#DriveFiles')
        .parameters({driveId: drive.driveId, removePathList: [drive.path]}).disableAuthz().call()
    }
    return {trashId: trash.trashId, driveId: drive ? drive.driveId : null}
  })
}

/** Restore a drive item after the caller has locked its trash row and checked the right to restore it.
 * A drive checks edit permission; a record attachment checks its owning record and content policy. */
function restoreDriveItem(trash, drive) {
  const root = drive.rootLocation.replace(/\/+$/, '')
  if (ec.resource.getLastChange(`${root}/${trash.path}`) != null) {
    ec.message.addError(ec.l10n.localize('Something else is at that path now; move or rename it first')); return
  }
  if (root.startsWith('git:')) {
    if (!trash.versionName) { ec.message.addError(ec.l10n.localize('No version to restore')); return }
    ec.resource.restoreVersion(`${root}/${trash.path}`, trash.versionName, `Restore ${trash.path} from the trash`)
  } else {
    const from = String(trash.trashLocation || '').startsWith(root + '/') ? String(trash.trashLocation).slice(root.length + 1) : null
    if (!from) { ec.message.addError(ec.l10n.localize('No trash copy to restore')); return }
    const result = ec.resource.makeChangeSet(root).move(from, trash.path).commit(`Restore ${trash.path}`)
    if (result.failures.length) { ec.message.addError(result.failures[0].error); return }
    // the emptied trash folder of the item
    const holder = from.slice(0, from.lastIndexOf('/'))
    ec.resource.makeChangeSet(root).delete(holder).commit(null)
  }
  const driveId = trash.driveId
  const path = trash.path
  ec.resource.script('component://framework/service/org/moqui/resource/Shares.js').restored(driveId, trash.trashId)
  trash.delete()
  ec.service.sync().name('org.moqui.resource.FileServices.index#DriveFiles').parameters({driveId: driveId, pathList: [path]}).disableAuthz().call()
  return {driveId, path}
}

/** restore#DriveItem: the item of a drive's trash back to its path, for a caller that has locked the trash row and checked
 * the right (FileServices.restore#Resource, an app's restoreServiceName). */
function restoreDriveTrashItem(parameters) {
  const trash = find(TRASH).condition('trashId', parameters.trashId).forUpdate(true).one()
  const drive = trash && trash.driveId ? find(DRIVE).condition('driveId', trash.driveId).one() : null
  if (drive == null) refuse('Not in the trash')
  return restoreDriveItem(trash, drive) || {}
}

/** list#Items: the root trash (no drive), newest first. */
function listItems() {
  const days = trashDays()
  const trashList = []
  for (const row of find(TRASH).condition('driveId', null).orderBy('-trashedDate').orderBy('-trashId').list()) {
    const trashedDate = ms(row.trashedDate)
    trashList.push({trashId: row.trashId, location: row.path, name: nameOf(String(row.path || '')),
      isDirectory: row.isDirectory === 'Y', size: row.size ?? null, trashedDate,
      trashedByUserId: row.trashedByUserId ?? null, expiresDate: days && trashedDate != null ? trashedDate + days * DAY_MS : null})
  }
  return {trashList, trashDays: days}
}

/** restore#Item: move an item of the root trash back to where it was. */
function restoreItem(p) {
  const trash = find(TRASH).condition('trashId', p.trashId || '').forUpdate(true).one()
  if (trash == null) refuse('Not in the trash')
  if (trash.driveId) refuse('This item is in a drive\'s trash: restore it from the drive in Files')
  const location = String(trash.path || '')
  const from = String(trash.trashLocation || '')
  if (!from.startsWith(ROOT_TRASH + '/')) refuse('No trash copy to restore')
  if (ec.resource.getLastChange(location) != null) refuse('Something else is at that location now; move or rename it first')
  if (ec.resource.getLastChange(from) == null) refuse('The trash copy is missing')
  ec.resource.getLocationReference(from).move(location)
  // the emptied folder of the item
  ec.resource.getLocationReference(from.slice(0, from.lastIndexOf('/'))).delete()
  withoutAuthz(() => trash.delete())
  return {location}
}

/** Delete the trash copy of a row (its <trash>/<trashId> folder) and the row. */
function deleteCopy(trash) {
  const from = String(trash.trashLocation || '')
  const notHere = trashNotHere(trash)
  if (notHere) throw new Refusal(notHere)
  if (keepsTrash(from) && from.includes('/.trash/')) {
    const holder = from.slice(0, from.lastIndexOf('/'))
    const result = ec.resource.makeChangeSet(parentOf(holder)).delete(nameOf(holder)).commit(null)
    if (result.failures.length) throw new Error(result.failures[0].error)
  }
  withoutAuthz(() => trash.delete())
  // a drive's file deleted for good: its favorites and tags name nothing now, and its shares and links end
  if (trash.driveId)
    ec.service.sync().name('org.moqui.resource.FileServices.remove#DriveMetadata')
      .parameters({driveId: trash.driveId, path: trash.path, trashId: trash.trashId}).disableAuthz().call()
}

/** delete#Item: delete an item of a trash for good. */
function deleteItem(p) {
  const trash = find(TRASH).condition('trashId', p.trashId || '').forUpdate(true).one()
  if (trash == null) refuse('Not in the trash')
  deleteCopy(trash)
  return {}
}

/** Call delete#Item for each id in its own transaction; one that fails is logged and the others go. */
function deleteEach(trashIds, what, deadline) {
  let deletedCount = 0
  for (const trashId of trashIds) {
    if (deadline != null && Date.now() > deadline) break
    ec.message.pushErrors()
    try {
      ec.service.sync().name('org.moqui.resource.TrashServices.delete#Item').parameter('trashId', trashId)
        .requireNewTransaction(true).disableAuthz().call()
      if (ec.message.hasError()) ec.logger.error(`${what}: trash item ${trashId} not deleted: ${ec.message.errorsString}`)
      else deletedCount++
    } catch (err) {
      ec.logger.error(`${what}: trash item ${trashId} not deleted: ${firstLine(err)}`)
    } finally {
      ec.message.clearErrors()
      ec.message.popErrors()
    }
  }
  return deletedCount
}

/** empty#Trash: delete every item of the root trash for good. */
function emptyTrash() {
  const ids = Array.from(find(TRASH).condition('driveId', null).selectField('trashId').list()).map((row) => row.trashId)
  return {deletedCount: deleteEach(ids, 'Empty trash', null)}
}

/** purge#Trash: delete what has been in any trash (the root's and every drive's) longer than daysToKeep. */
function purgeTrash(p) {
  const days = p.daysToKeep != null && p.daysToKeep !== '' ? Math.floor(Number(p.daysToKeep)) : trashDays()
  if (!(days > 0)) return {deletedCount: 0}
  const deadline = Date.now() + Math.max(1, Number(p.maxSeconds) || 600) * 1000
  const before = new Date(nowMs() - days * DAY_MS)
  const ids = Array.from(find(TRASH).condition('trashedDate', '<', before).selectField('trashId').orderBy('trashedDate')
    .limit(10000).list()).map((row) => row.trashId)
  let deletedCount = deleteEach(ids, 'Trash purge', deadline)
  // a folder of the root trash with no row (its row was never written) is restored by nothing: it goes when as old
  try {
    const holders = ec.resource.getLocationReference(ROOT_TRASH)
    if (holders.exists && holders.isDirectory()) {
      for (const holder of holders.getDirectoryEntries()) {
        if (Date.now() > deadline) break
        const trashId = nameOf(String(holder.location))
        if (find(TRASH).condition('trashId', trashId).one() != null) continue
        const change = ec.resource.getLastChange(holder.location)
        if (change == null || change.date == null || change.date >= before.getTime()) continue
        try {
          deleteTree(holder.location)
          deletedCount++
        } catch (err) {
          ec.logger.error(`Trash purge: ${holder.location} not deleted: ${firstLine(err)}`)
        }
      }
    }
  } catch (err) {
    ec.logger.error(`Trash purge: the root trash not read: ${firstLine(err)}`)
  }
  return {deletedCount}
}

const operations = {trashLocation, listItems, restoreItem, restoreDriveItem: restoreDriveTrashItem, deleteItem, emptyTrash, purgeTrash}

function execute(op, parameters) {
  const operation = operations[op]
  if (operation == null) throw new Error(`Unknown trash operation ${op}`)
  try {
    return operation(parameters || {})
  } catch (err) {
    if (!(err instanceof Refusal)) throw err
    ec.message.addError(err.message)
    return {}
  }
}

;({execute, moveWithRows, trashNotHere})
