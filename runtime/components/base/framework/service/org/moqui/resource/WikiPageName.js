// How a wiki page path and a page file name name a page (org.moqui.resource.WikiServices; plans/archive/Security-Review-Medium.md
// SEC-BOS-85), one rule for the record lookups, the file lookup and the children list, so the record whose access rules
// are asked and the file that is read are always the same page's:
//   normalPath(path)           the path with no empty segment (a doubled, leading or trailing slash names the same page),
//                              each segment in NFC, as update#WikiPage saves a name
//   pageNameOf(fileName)       the page a file is: its name less the longest page type it ends with (get#WikiPageTypes:
//                              Name.md.fancy is page Name), else less one extension (a file of another type), a dot first
//                              kept (.profile is page .profile); namer() gives it with the types looked up once
//   pageOfFile(spaceId, path, exceptWikiPageId)
//                              the WikiPage record (other than exceptWikiPageId) of the page at a file's page path: the
//                              one at that path, else one whose path is the same ignoring case (a case-insensitive file
//                              system finds Restricted.md for restricted), else null
// A folder space (docs/data/Revision-Management.md, Folder spaces) has a directory as its root page location: the root
// page and each plain subdirectory (one no file page names) are folder pages, whose text is the README.md in the folder:
//   isFolderRoot(rootLocation) the root is a directory: a location whose last segment has no extension, or one with a / at
//                              its end (my.wiki/, as create#WikiSpace's directory gives it), but no file
//   isReadme(fileName)         the file is a folder's text (README.md, any case)
//   folderText(dirLocation)    the reference of a folder page: its README.md, there or not, with matchingDirectoryLocation
//                              the folder, so findMatchingDirectory, getChildren and getChild('_attachments') are the folder's
//   childPages(pageRef, folder, pageNameOf)
//                              the pages under a page as {name, fileName, folder, ref}: in a file space the files of its
//                              directory (getChildren); in a folder space its files of a page type but not its own README,
//                              and the subdirectories no file page names (not _attachments or a dot directory), ref the
//                              subdirectory's folderText
//   hasChildPages(pageRef, folder, pageNameOf)
//   cleanName(text, maxChars, maxBytes)
//                              a page name made of any text, a document's title or a file's name: '' when nothing of it is left
//   freePageName(wikiSpaceId, parentPath, name)
//                              the name, or it with a number, "(2)" and on, that no page, file or folder there has yet. For
//                              nobody to take it meanwhile the caller holds the WikiSpace row, as update#WikiPage does
// CC0 plus patent grant.
function normalPath(path) {
    return String(path == null ? "" : path)
        .split("/")
        .filter(part => part !== "")
        .map(part => part.normalize("NFC"))
        .join("/")
}
// The socket may save an existing page as its editor without a screen. Only the named reads
// under that internal save use its authorization. The page type list still checks DATABASE_ADMIN.
function editorSave() {
    return ec.user.userId && ec.artifactExecution.authzDisabled() && Array.from(ec.artifactExecution.getStack())
        .some(frame => frame.typeEnumId === "AT_SERVICE" && frame.name === "org.moqui.resource.WikiServices.update#WikiPage")
}
// The types by which a file's name is read as a page's, for a service that itself runs with authorization off: its caller made
// the check (a call's board, CallBoards.js; the socket's save). Who is no DATABASE_ADMIN gets no script types either way.
function pageTypes() {
    const call = ec.service.sync().name("org.moqui.resource.WikiServices.get#WikiPageTypes")
    const types = (ec.artifactExecution.authzDisabled() ? call.disableAuthz() : call).call() || {}
    return Array.from(types.plainTypeList || [])
        .concat(Array.from(types.scriptTypeList || []))
        .concat(["markdown"])
        .sort((left, right) => right.length - left.length)
}
function pageNameOf(fileName, types = pageTypes()) {
    const name = String(fileName == null ? "" : fileName)
    const lower = name.toLowerCase()
    const type = types.find(type => name.length > type.length + 1 && lower.endsWith("." + type))
    if (type) return name.substring(0, name.length - type.length - 1)
    const dot = name.lastIndexOf(".")
    return dot > 0 ? name.substring(0, dot) : name
}
// pageNameOf with the types looked up once, for a loop over many file names
function namer() {
    const types = pageTypes()
    return fileName => pageNameOf(fileName, types)
}
function pageOfFile(wikiSpaceId, filePagePath, exceptWikiPageId) {
    if (!wikiSpaceId || filePagePath == null) return null
    const path = normalPath(filePagePath)
    const cf = ec.entity.conditionFactory
    const find = () => {
        const found = ec.entity.find("moqui.resource.wiki.WikiPage").condition("wikiSpaceId", wikiSpaceId)
        return exceptWikiPageId ? found.condition("wikiPageId", "not-equals", exceptWikiPageId) : found
    }
    const exact = Array.from(find().condition("pagePath", path || null).list())[0]
    if (exact) return exact
    if (!path) return null
    return Array.from(find().condition(cf.makeCondition("pagePath", "equals", path, false, true)).orderBy("wikiPageId").list())[0] || null
}

function isFolderRoot(rootLocation) {
    const given = String(rootLocation == null ? "" : rootLocation)
    const location = given.replace(/\/+$/, "")
    // a root page file has an extension: no lookup for it (a get#WikiPageFile is made for every page read)
    if (!location || location.includes("#")) return false
    if (given === location && location.substring(location.lastIndexOf("/") + 1).includes(".")) return false
    const ref = ec.resource.getLocationReference(location)
    return !ref.exists || !!ref.directory
}
function isReadme(fileName) {
    return String(fileName == null ? "" : fileName).toLowerCase() === "readme.md"
}
function folderText(dirLocation) {
    const dir = String(dirLocation).replace(/\/+$/, "")
    let ref = ec.resource.getLocationReference(dir + "/README.md")
    if (!ref.exists) {
        const dirRef = ec.resource.getLocationReference(dir)
        const other = dirRef.exists && dirRef.directory ? Array.from(dirRef.getDirectoryEntries())
            .find(entry => entry.isFile() && isReadme(entry.fileName)) : null
        if (other) ref = other
    }
    ref.matchingDirectoryLocation = dir
    return ref
}
function childPages(pageRef, folder, pageNameOf = namer()) {
    if (pageRef == null) return []
    if (!folder) return Array.from(pageRef.getChildren() || [])
        .map(ref => ({name: pageNameOf(ref.fileName), fileName: ref.fileName, folder: false, ref}))
    const dirRef = pageRef.findMatchingDirectory()
    if (dirRef == null || !dirRef.exists || !dirRef.directory) return []
    const types = pageTypes()
    const pageType = fileName => {
        const lower = String(fileName).toLowerCase()
        return types.some(type => lower.length > type.length + 1 && lower.endsWith("." + type))
    }
    const ownText = !!pageRef.matchingDirectoryLocation
    const entries = Array.from(dirRef.getDirectoryEntries())
    const pages = entries.filter(entry => entry.isFile() && !String(entry.fileName).startsWith(".") && pageType(entry.fileName)
            && !(ownText && isReadme(entry.fileName)))
        .map(ref => ({name: pageNameOf(ref.fileName), fileName: ref.fileName, folder: false, ref}))
    const named = new Set(pages.map(page => page.name))
    for (const entry of entries) {
        const name = String(entry.fileName)
        if (!entry.isDirectory() || name.startsWith(".") || name === "_attachments" || named.has(name)) continue
        pages.push({name, fileName: name, folder: true, ref: folderText(entry.location)})
    }
    return pages
}
function hasChildPages(pageRef, folder, pageNameOf = namer()) {
    try {
        return childPages(pageRef, folder, pageNameOf).length > 0
    } catch (err) {
        return false
    }
}

// What update#WikiPage takes in a name: letters, digits and combining marks (after a letter or digit) of any script and
// .,'-_:()!? in NFC, with room for a number. No dot first, as the lists of pages leave such files out, and never the folder of
// a page's files.
function cleanName(text, maxChars = 80, maxBytes = 200) {
    const plain = String(text == null ? "" : text)
        .slice(0, 4000)
        .normalize("NFC")
        .replace(/[^\p{L}\p{M}\p{Nd}_.\-,':()!? ]+/gu, " ")
        .replace(/(^|[^\p{L}\p{M}\p{Nd}])\p{M}+/gu, "$1")
        .replace(/ +/g, " ")
        .replace(/^[. ]+/, "")
    const chars = Array.from(plain).slice(0, maxChars)
    while (encodeURIComponent(chars.join("")).replace(/%[0-9A-F]{2}/g, "_").length > maxBytes) chars.pop()
    const name = chars.join("").trim().replace(/^_attachments$/i, "attachments")
    return StringUtilities.isAlphaNumeric(name, ".,'-_:()!? ", true) ? name : ""
}

function freePageName(wikiSpaceId, parentPath, name) {
    const parent = normalPath(parentPath)
    const space = ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", wikiSpaceId).useCache(true).one()
    const root = String(space?.rootPageLocation || "")
    // update#WikiPage takes these for the space's home page, as a page's name or its parent's
    const rootName = root.replace(/\/+$/, "").replace(/^.*\//, "")
    const homeNames = [wikiSpaceId, root.endsWith("/") ? rootName : rootName.replace(/\.[^.]*$/, "")]
    const folder = isFolderRoot(root)
    const isTaken = name => {
        if (homeNames.includes(name) || (folder && name.toLowerCase() === "readme")) return true
        const pagePath = parent ? parent + "/" + name : name
        if (pageOfFile(wikiSpaceId, pagePath)) return true
        const file = ec.service.sync().name("org.moqui.resource.WikiServices.get#WikiPageFile")
            .parameters({wikiSpaceId, pagePath, wikiType: "md"}).call()
        if (ec.message.hasError() || file.exists) return true
        // pages or files whose own page is not there would become this one's
        const below = ec.resource.getLocationReference(file.pageLocation.replace(/\.md$/, ""))
        return below.exists && below.directory
    }
    for (let n = 1; n < 1000 && !ec.message.hasError(); n++) {
        const numbered = n === 1 ? name : `${name} (${n})`
        if (!isTaken(numbered)) return numbered
    }
    return null
}

;({editorSave, cleanName, freePageName, normalPath, pageNameOf, namer, pageOfFile, isFolderRoot, isReadme, folderText, childPages, hasChildPages})
