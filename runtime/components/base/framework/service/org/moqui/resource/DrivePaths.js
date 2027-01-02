// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The paths of a drive as the file services take them (org.moqui.resource.FileServices), for a signed-in user and for the
// visitor of a public link alike, the walk of a folder's files for a zip or an export, the bytes a drive uses, and what a
// change reaches on a records drive.

/** The path's segments joined by '/', with no empty one and no '.'. */
const clean = (path) => String(path == null ? '' : path).split('/').filter((part) => part && part !== '.').join('/')

/**
 * The clean path below a drive's or a shared folder's top ('' for the top), or null for one that is not there: a '..' would
 * leave the folder, and a location is read only to its first '#' (a version follows it), so a path with one names another
 * file than it says.
 */
function pathWithin(path) {
  const text = String(path == null ? '' : path)
  return text.split('/').includes('..') || text.includes('#') ? null : clean(text)
}

/** Whether the path, from the drive's top, is in the drive's hidden trash folder, in any case of its name. */
const inTrash = (path) => clean(path).split('/')[0].toLowerCase() === '.trash'

/**
 * Whether a name in the path, from the drive's top, is one a folder of the server (disk://) does not show: one that starts
 * with a dot, but for the trash of the drive itself.
 */
const hidden = (path) => clean(path).split('/').some((part, index) => part.startsWith('.') && !(index === 0 && inTrash(part)))

/** Whether a location can name the child: a git repository may hold a name with a '#', which no location reaches. */
const reachable = (child) => !String(child.name).includes('#')

/**
 * The files below a folder. children(path) answers the entries of the folder at path ('' for the top) as
 * ec.resource.getChildChanges does, without those to leave out; onFile(child, path) takes each file, and answers false to
 * stop. Folders count too, at most maxFolders, and none is read more than maxDepth levels down. An entry whose name no
 * location reaches is left out and given to onSkipped(path). True when every folder was read, false when a limit or onFile
 * stopped the walk.
 */
function walkFiles({ children, onFile, onSkipped = null, maxFolders = 20000, maxDepth = 32 }) {
  const waiting = [{ path: '', depth: 0 }]
  let folders = 0
  let whole = true
  while (waiting.length) {
    const folder = waiting.pop()
    const below = []
    for (const child of children(folder.path)) {
      const path = folder.path ? `${folder.path}/${child.name}` : child.name
      if (!reachable(child)) {
        if (onSkipped) onSkipped(path)
      } else if (child.isFile) {
        if (onFile(child, path) === false) return false
      } else if (folder.depth >= maxDepth) {
        whole = false
      } else {
        if (++folders > maxFolders) return false
        below.push({ path, depth: folder.depth + 1 })
      }
    }
    while (below.length) waiting.push(below.pop())
  }
  return whole
}

/**
 * The bytes of the files of a zip a signed-in user asks for (download#Zip, export#Drive, an app's own of a record), against the most one may hold
 * (resource-facade/drive-share user-zip-max-bytes): add(size) answers false once they pass it, as full() does then.
 */
function zipRoom() {
  const setting = Number(ec.factory.getConfValue('resource-facade/drive-share@user-zip-max-bytes'))
  const most = Number.isFinite(setting) && setting > 0 ? setting : 8589934592
  let bytes = 0
  const full = () => bytes > most
  return { full, add: (size) => { bytes += Number(size || 0); return !full() } }
}

/**
 * The bytes the files of a drive use, with the call recordings of a personal drive's owner, which count toward its quota
 * (CallRecordings.js). Null when they are not known, which is logged: the storage cannot be read, it holds more files than
 * are counted, or they were not counted in maxMillis. A quota refuses what it cannot judge, and a page shows no size.
 */
function usedBytes(drive, maxMillis = null) {
  const recordings = drive.driveKindEnumId === 'RdkPersonal' && drive.ownerUserId
    ? Number(ec.service.sync().name('org.moqui.call.CallRecordingServices.get#RecordingBytes')
      .parameter('userId', drive.ownerUserId).disableAuthz().call()?.recordingBytes || 0) : 0
  const files = treeBytes(drive, maxMillis)
  return files == null ? null : files + recordings
}

/** The bytes of the drive's files alone, else as usedBytes. */
function treeBytes(drive, maxMillis = null) {
  try {
    const bytes = ec.resource.getTreeSize(drive.rootLocation, maxMillis)
    if (bytes != null) return Number(bytes)
    ec.logger.info(`Drive ${drive.driveId} at ${drive.rootLocation} was not sized in ${maxMillis} ms`)
  } catch (e) {
    ec.logger.warn(`Drive ${drive.driveId} at ${drive.rootLocation} could not be sized: ${e}`)
  }
  return null
}

/**
 * What a change by a user below the manage level reaches on a records drive, whose access get#DriveAccess answered: that
 * answers for the one path it is asked about, and a change may reach others, by a name with a folder in it or with what is in
 * a folder. Each path it reaches is asked of check#RecordPaths, down to where the folder map and the records' own files end,
 * below which all is as the folder it is in. On another drive, and at the manage level, all pass.
 *   mayWrite(path): the path itself, for a new file or folder.
 *   mayPut(path, isFile, source): the path with what a file or folder at the location source has in it.
 *   mayTake(path, isFile, source): the same for an item moved, renamed or deleted, or brought back from the trash (its
 *     source null where what it had in it cannot be read), and never a folder of the map itself or a step on the way to one.
 */
function changeReach(driveId, access) {
  const gated = access.drive?.driveKindEnumId === 'RdkRecords' && access.level < 3
  const known = {}
  let patterns = null
  const matching = (segments) => patterns.filter((pattern) =>
    pattern.every((part, index) => index >= segments.length || part === '*' || part === segments[index]))
  // how many segments of the path say whose it is: the map's folder, the record in it and a name in the record's folder
  const deepest = (segments) => Math.max(0, ...matching(segments).map((pattern) => pattern.length + 2))
  const ask = (path) => ec.service.sync().name('org.moqui.resource.FileServices.check#RecordPaths')
    .parameters({ driveId, path }).call()
  const mayWrite = (path) => {
    if (!gated) return true
    if (patterns == null) patterns = Array.from(ask('')?.folderList || []).map((folder) => folder.folderPath.split('/'))
    const segments = clean(path).split('/')
    const asked = segments.slice(0, deepest(segments) || 1).join('/')
    if (known[asked] == null) known[asked] = ask(asked)?.pathInfoList?.[0]?.visible === true
    return known[asked]
  }
  const mayPut = (path, isFile, source) => {
    if (!gated) return true
    const waiting = [{ path: clean(path), isFile, source }]
    while (waiting.length) {
      const item = waiting.pop()
      if (!mayWrite(item.path)) return false
      const segments = item.path.split('/')
      if (item.isFile || segments.length >= deepest(segments)) continue
      if (item.source == null) return false
      for (const child of ec.resource.getChildChanges(item.source))
        waiting.push({ path: `${item.path}/${child.name}`, isFile: child.isFile, source: `${item.source}/${child.name}` })
    }
    return true
  }
  const mayTake = (path, isFile, source) => {
    if (!gated) return true
    const segments = clean(path).split('/')
    return mayWrite(path) && !matching(segments).some((pattern) => pattern.length >= segments.length) && mayPut(path, isFile, source)
  }
  return { mayWrite, mayPut, mayTake }
}

;({ clean, pathWithin, inTrash, hidden, reachable, walkFiles, zipRoom, usedBytes, treeBytes, changeReach })
