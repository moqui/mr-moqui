// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// The paths of a drive as the file services take them (org.moqui.resource.FileServices), for a signed-in user and for the
// visitor of a public link alike, and the walk of a folder's files for a zip, an export or a copy.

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

;({ clean, pathWithin, inTrash, reachable, walkFiles })
