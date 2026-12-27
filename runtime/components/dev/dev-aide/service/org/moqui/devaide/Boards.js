/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The Boards of a component's HEMP set (plans/archive/Dev-HEMP.md §7.6, H23 to H26): its boards
// (`hemp/board/<Name>.excalidraw`) and its outlines' layout sketches (`hemp/outline/<Screen>.excalidraw`,
// `<Screen>-2.excalidraw` for a second state), each an Excalidraw file saved whole through Dev AIDE's save pipeline
// (WorkspaceServices save#File: the tier, the upstream lock, the confinement to a root, the audit and the base hash),
// with its images in the directory named for it (`board/<Name>/`, `outline/<Screen>/`):
//
// - an image put on a board is uploaded as `<dir>/<Name>/<file id>.<ext>` (Excalidraw's file id is a hash of its
//   bytes, so a name is its content), within board@max-images and board@max-total-image-bytes, its first bytes those of
//   its type, and served with the sandbox policy headers;
// - the preview is never in the repository: the small SVG the whiteboard exports at each Save (no fonts inlined, no
//   images) is kept in the runtime's own cache, `runtime://tmp/dev-aide/board-previews/<component>/<root>/<dir>/<Name>.svg`
//   with a `.key` beside it naming the board's hash and modified time it was made from, so a board changed since (a
//   pull, an edit in the Workspace) shows no preview rather than a stale one.
//
// An element's link is `hemp:<component>:<path>#<id>` for a HEMP item or `artifact:<index id>` for an implementation
// artifact (H24, H27), which the index reads as `hemp-drawn` references. Draw sketch makes a layout sketch's skeleton
// from an outline (H25) and Open as board a story's flow as Mermaid with each node named by its activity's id (H26);
// the browser turns both into shapes. A board in file mode is one person's at a time (H23): a Save given a hash the file
// no longer has is refused as a conflict, never written over. It holds no state.

const WS = "org.moqui.devaide.WorkspaceServices."
const DEV = "/qapps/dev/"
const BOARD = DEV + "Boards/Board"
const BOARD_DIRS = ["board", "outline"]
// a board's name (the file's, without .excalidraw): a letter or digit first, then letters, digits, - and _
const NAME = /^[A-Za-z0-9][A-Za-z0-9_-]{0,99}$/
// an image put on a board: the whiteboard names it by its file id and type
const IMAGE = /^[A-Za-z0-9_-]{1,100}\.(png|jpe?g|webp|gif|svg)$/i
// the preview cache in the runtime, and the most a preview may be
const PREVIEWS = "runtime://tmp/dev-aide/board-previews/"
const MAX_PREVIEW = 262144
const IMAGE_TYPES = {
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    webp: "image/webp",
    gif: "image/gif",
    svg: "image/svg+xml"
}
// the element types a board may show (the whiteboard's and moqui-collab's list): never an embeddable, an iframe or a
// magic frame, which run a page of their own
const DRAWING_TYPES = ["rectangle", "diamond", "ellipse", "arrow", "line", "freedraw", "text", "image", "frame"]
// the links an element may have, after control characters are taken out: a HEMP item, an artifact, a web page, a mail
// address or a path of this server
const LINK = /^(hemp:|artifact:|https?:\/\/|mailto:|\/(?![\/\\]))/i
// the first bytes of each image type an upload may be
const MAGIC = {
    png: bytes => bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47,
    jpg: bytes => bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff,
    gif: bytes => bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38,
    webp: bytes => String.fromCharCode(...bytes.slice(0, 4)) === "RIFF" && String.fromCharCode(...bytes.slice(8, 12)) === "WEBP",
    svg: bytes => /^\s*(<\?xml[^>]*>\s*)?(<!--[\s\S]*?-->\s*)*(<!DOCTYPE[^>]*>\s*)?<svg[\s>]/i.test(String.fromCharCode(...bytes))
}
MAGIC.jpeg = MAGIC.jpg
const HEMP_SCHEME = "hemp:"
const ARTIFACT_SCHEME = "artifact:"
// the kinds of the index that are HEMP items or files (crates/moqui-devkit/src/hemp/registry.rs FILES and ITEMS): a
// search row of one of them is linked as hemp:, any other as artifact:
const HEMP_KINDS = new Set([
    "business-case",
    "actors",
    "requirements",
    "story",
    "experience",
    "analysis",
    "outline",
    "data-concept",
    "process-outline",
    "interface",
    "scenario",
    "review",
    "graphic-design",
    "deployment-plan",
    "board",
    "objective",
    "actor",
    "requirement",
    "idea",
    "activity",
    "paragraph",
    "overlap",
    "gap",
    "outline-section",
    "outline-element",
    "outline-field",
    "data-statement",
    "process-step",
    "interface-field",
    "scenario-step",
    "review-item",
    "style-rule",
    "environment",
    "migration-item",
    "cutover-step"
])
const MAX_LINKS_SHOWN = 6
// the longest label of a linked item the list shows, its index summary cut at a word
const MAX_LINK_LABEL = 60
const MAX_TEXTS = 200
const CONFLICT = "Someone saved this board after you opened it: open it again to see theirs (Download keeps yours first)"

const screens = () => ec.resource.script("component://dev-aide/service/org/moqui/devaide/HempScreens.js")

// A Workspace or HEMP read whose refusal is an answer, not an error (HempScreens.read).
// apart: in a transaction of its own, so that a refusal leaves the caller's as it is
function read(name, parameters, apart) {
    ec.message.pushErrors()
    const out =
        ec.service
            .sync()
            .name(name)
            .parameters(parameters || {})
            .requireNewTransaction(!!apart)
            .call() || {}
    const error = ec.message.hasError() ? String(ec.message.getErrorsString() || "").trim() : ""
    ec.message.clearErrors()
    ec.message.popErrors()
    return Object.assign({}, out, {error})
}

// ---------------------------------------------------------------------------------------------------------------------
// Where a board is.

// A board's path under hemp/ (board/Talk.excalidraw, outline/Pack-2.excalidraw) as its parts, or null when it is not one:
// dir, name, file (the path), assets (the directory of its images and preview), sketch (in outline/) and outline (the
// outline a sketch is of: its name without a -2 of a second state).
function boardPath(path) {
    const match = /^(board|outline)\/([^/]+)\.excalidraw$/.exec(String(path || "").trim())
    if (!match || !NAME.test(match[2])) return null
    const [, dir, name] = match
    return {
        dir,
        name,
        file: dir + "/" + name + ".excalidraw",
        assets: dir + "/" + name,
        sketch: dir === "outline",
        outline: dir === "outline" ? name.replace(/-\d+$/, "") : ""
    }
}

// The set a screen shows (HempScreens.picker): the component, its root, its hemp/ directory in the root, whether this
// user may write it and why not, and the picker for the head.
function setOf(component, rootId) {
    const pick = screens().picker(component, rootId)
    const entry =
        pick.components.find(item => item.component === pick.component && (!pick.rootId || item.rootId === pick.rootId)) || {}
    return {
        pick,
        component: pick.component,
        rootId: pick.rootId || entry.rootId || "",
        hemp: entry.path || "",
        readOnly: !!entry.readOnly,
        readOnlyReason: entry.readOnlyReason || "",
        indexed: !!entry.indexed,
        error: pick.error || (pick.component && !entry.path ? "No HEMP set of " + pick.component + " is open" : "")
    }
}

function boardUrl(set, path, extra) {
    const parameters = Object.assign({component: set.component, rootId: set.rootId, path}, extra || {})
    return (
        BOARD +
        "?" +
        Object.entries(parameters)
            .filter(([, value]) => value)
            .map(([key, value]) => key + "=" + encodeURIComponent(value))
            .join("&")
    )
}

function imageUrl(set, path, filename) {
    return (
        BOARD +
        "/image?" +
        [
            "component=" + encodeURIComponent(set.component),
            "rootId=" + encodeURIComponent(set.rootId),
            "path=" + encodeURIComponent(path),
            "filename=" + encodeURIComponent(filename)
        ].join("&")
    )
}

// The elements a scene shows (not deleted), or [] for a text that is not a scene.
function elementsOf(text) {
    try {
        const scene = typeof text === "string" ? JSON.parse(text) : text
        return ((scene && scene.elements) || []).filter(e => e && typeof e === "object" && !e.isDeleted)
    } catch (err) {
        return []
    }
}

// The distinct links of the shown elements that are HEMP or artifact links, in the order they come.
function linksOf(elements) {
    const out = []
    for (const element of elements) {
        const link = String(element.link || "")
        if ((link.startsWith(HEMP_SCHEME) || link.startsWith(ARTIFACT_SCHEME)) && !out.includes(link)) out.push(link)
    }
    return out
}

// ---------------------------------------------------------------------------------------------------------------------
// The list.

// The boards of a set: its board/ files, then its layout sketches by outline, each with its preview (from the runtime's
// cache, when it was made from the board as it is now), what its elements link to (the index's hemp-drawn references,
// for a set the index reads; a worktree's set shows them when the board is opened), and its Open and Text links. A board
// is not read for the list: its directory is listed once.
function list(component, rootId) {
    const set = setOf(component, rootId)
    const rows = []
    if (set.error || !set.hemp) return {set, rows}
    for (const dir of BOARD_DIRS) {
        // a set with no boards or outlines yet has no such directory: none listed, nothing logged
        const listed = read(WS + "list#Directory", {rootId: set.rootId, path: set.hemp + "/" + dir, missingOk: true})
        for (const entry of (listed.entries || []).filter(entry => !entry.dir && String(entry.name).endsWith(".excalidraw"))) {
            const where = boardPath(dir + "/" + entry.name)
            if (!where) continue
            const links = set.indexed ? indexedLinks(set, where) : null
            const line = links ? linksLine(links, set.component) : {text: "", title: ""}
            rows.push({
                name: where.name,
                path: where.file,
                kind: where.sketch ? "sketch" : "board",
                kindText: where.sketch ? "Layout sketch of " + where.outline : "Board",
                outline: where.outline,
                previewUrl: previewKey(set, where, {modified: entry.modified}) ? previewUrl(set, where) : "",
                linkCount: links ? links.length : 0,
                linksText: line.text,
                linksTitle: line.title,
                noteText: links ? "" : "open it to see its links",
                openUrl: boardUrl(set, where.file),
                textUrl: screens().workspaceUrl(set.rootId, set.hemp + "/" + where.file)
            })
        }
    }
    return {set, rows}
}

// What a board's elements link to, as the index has them (hemp-drawn references, a HEMP item by its reference and an
// artifact by its index id), each {reference, summary} with the index's summary of what it names (an element's label, an
// activity's sentence; empty when the index has not got it); none while the index does not have the board.
function indexedLinks(set, where) {
    const found = read("org.moqui.devaide.ArtifactServices.get#Refs", {
        artifactId: "board:" + set.component + ":" + where.dir + "/" + where.name,
        direction: "out"
    })
    const out = []
    for (const ref of found.refs || []) {
        const reference = String(ref.toName || ref.toId || "")
        if (ref.refType !== "hemp-drawn" || !reference || out.some(link => link.reference === reference)) continue
        const other = ref.other || {}
        out.push({reference, summary: String(other.summary || other.name || "").trim()})
    }
    return out
}

// The list's line of what a board links to: each item by its label (its summary, cut to MAX_LINK_LABEL at a word, or
// its reference where it has none), the first MAX_LINKS_SHOWN and how many more; and its title, the references, the
// component's own written without it.
function linksLine(links, component) {
    const shortRef = reference => (reference.startsWith(component + ":") ? reference.slice(component.length + 1) : reference)
    const cut = text => {
        if (text.length <= MAX_LINK_LABEL) return text
        const at = text.lastIndexOf(" ", MAX_LINK_LABEL - 1)
        return text.slice(0, at > MAX_LINK_LABEL / 2 ? at : MAX_LINK_LABEL - 1).replace(/[\s,.;:]+$/, "") + "…"
    }
    const shown = links.slice(0, MAX_LINKS_SHOWN)
    const more = links.length > MAX_LINKS_SHOWN ? " and " + (links.length - MAX_LINKS_SHOWN) + " more" : ""
    return {
        text: shown.map(link => (link.summary ? cut(link.summary) : shortRef(link.reference))).join(", ") + more,
        title: shown.map(link => shortRef(link.reference)).join(", ") + more
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The preview, in the runtime's cache.

function cachePart(text) {
    return (
        String(text || "")
            .replace(/[^A-Za-z0-9_.-]/g, "_")
            .replace(/^\.+/, "_") || "_"
    )
}

function previewBase(set, where) {
    return PREVIEWS + cachePart(set.component) + "/" + cachePart(set.rootId) + "/" + where.dir + "/" + where.name
}

function previewUrl(set, where) {
    return (
        BOARD +
        "/preview?" +
        [
            "component=" + encodeURIComponent(set.component),
            "rootId=" + encodeURIComponent(set.rootId),
            "path=" + encodeURIComponent(where.file)
        ].join("&")
    )
}

// Whether the cached preview was made from the board as it is: by its hash (when the caller read the board) or its
// modified time (a directory's entry).
function previewKey(set, where, board) {
    const key = ec.resource.getLocationReference(previewBase(set, where) + ".key")
    if (!key.getExists()) return false
    try {
        const made = JSON.parse(String(key.getText() || "{}"))
        return board.hash ? made.hash === board.hash : Number(made.modified) === Number(board.modified)
    } catch (err) {
        return false
    }
}

// Why a preview is not kept, or "": an SVG of at most MAX_PREVIEW characters with no script, no foreign object, no event
// attribute and no reference to anything outside it (an element's link, which the export wraps the shape in, is taken
// out first).
function previewProblem(svg) {
    if (!/^\s*<svg[\s>]/.test(svg)) return "it is not an SVG"
    if (svg.length > MAX_PREVIEW) return "it is over " + MAX_PREVIEW / 1024 + " KB"
    const plain = svg.replace(/<a\b[^>]*>|<\/a\s*>/gi, "")
    if (/<script/i.test(plain) || /foreignObject/i.test(plain) || /\son[a-z]+\s*=/i.test(plain)) return "it holds active content"
    if (/(?:xlink:)?href\s*=\s*["']?(?!#|data:image\/(?:png|jpeg|gif|webp);)/i.test(plain))
        return "it refers to something outside it"
    return ""
}

// Keep a board's preview, made from the scene just saved: the SVG and its key (the hash, and the modified time the
// directory lists). Answers why it was not kept, or "".
function savePreview(set, where, svg, hash) {
    const problem = previewProblem(svg)
    if (problem) return "The preview was not kept: " + problem
    const listed = read(WS + "list#Directory", {rootId: set.rootId, path: set.hemp + "/" + where.dir})
    const entry = (listed.entries || []).find(item => item.name === where.name + ".excalidraw") || {}
    const base = previewBase(set, where)
    ec.resource.getLocationReference(base + ".svg").putText(svg)
    ec.resource.getLocationReference(base + ".key").putText(JSON.stringify({hash, modified: entry.modified || 0}))
    return ""
}

// The cached preview of a board to send, or why not: the board must be readable by this user (get#File, view tier) and
// the preview made from it as it is now.
function previewLocation(component, rootId, path) {
    const set = setOf(component, rootId)
    const where = boardPath(path)
    if (set.error || !where) return {error: "Preview not found", status: 404}
    const file = read(WS + "get#File", {rootId: set.rootId, path: set.hemp + "/" + where.file, missingOk: true})
    if (file.error || file.missing || !previewKey(set, where, {hash: file.hash})) return {error: "Preview not found", status: 404}
    return {location: previewBase(set, where) + ".svg"}
}

// The path of a new board from its name: board/<Name>.excalidraw, or why not.
function newBoardPath(name) {
    const text = String(name || "")
        .trim()
        .replace(/\s+(\w)/g, (m, c) => c.toUpperCase())
    if (!NAME.test(text)) return {error: "A board's name is letters, digits, - and _, starting with a letter or digit"}
    return {path: "board/" + text + ".excalidraw"}
}

// ---------------------------------------------------------------------------------------------------------------------
// One board.

// A board as the editor opens it: its scene text (null when the file is not there yet: a new board, made by its first
// Save), the hash it was read at, whether this user may write it and why not, its preview, its links and texts (for the
// terminal), and its Open and Text links.
function board(component, rootId, path) {
    const set = setOf(component, rootId)
    const where = boardPath(path)
    if (set.error) return {error: set.error}
    if (!where) return {error: "Not a board's path: board/<Name>.excalidraw or outline/<Screen>.excalidraw"}
    const file = read(WS + "get#File", {rootId: set.rootId, path: set.hemp + "/" + where.file, missingOk: true})
    if (file.error) return {error: file.error}
    const elements = file.missing ? [] : elementsOf(file.text)
    const readOnly = !!file.readOnly || set.readOnly
    return {
        component: set.component,
        rootId: set.rootId,
        path: where.file,
        name: where.name,
        kind: where.sketch ? "sketch" : "board",
        outline: where.outline,
        outlineReference: where.outline ? set.component + ":outline/" + where.outline : "",
        rootPath: set.hemp + "/" + where.file,
        missing: !!file.missing,
        scene: file.missing ? null : file.text,
        hash: file.hash || "",
        readOnly,
        readOnlyReason: readOnly ? file.readOnlyReason || set.readOnlyReason || "This board is read only for you" : "",
        previewUrl: !file.missing && previewKey(set, where, {hash: file.hash}) ? previewUrl(set, where) : "",
        filesUrl: imageUrl(set, where.file, "{name}").replace("%7Bname%7D", "{name}"),
        links: linksOf(elements),
        texts: elements
            .filter(e => e.type === "text" && String(e.text || "").trim())
            .slice(0, MAX_TEXTS)
            .map(e => String(e.text).trim().replace(/\s+/g, " ")),
        boardUrl: boardUrl(set, where.file),
        textUrl: file.missing ? "" : screens().workspaceUrl(set.rootId, set.hemp + "/" + where.file),
        listUrl:
            DEV +
            "Boards/List?component=" +
            encodeURIComponent(set.component) +
            (set.rootId ? "&rootId=" + encodeURIComponent(set.rootId) : "")
    }
}

// Why a scene may not be saved, or "": it is an Excalidraw scene; each shown element is one of the drawing types, with
// no generated HTML, and a link only of the kinds LINK allows (control characters taken out first); each image entry is
// the reference to an image of the board's directory, never the image's bytes.
function sceneProblem(text) {
    let scene
    try {
        scene = JSON.parse(String(text || ""))
    } catch (err) {
        return "The board is not JSON"
    }
    if (!scene || scene.type !== "excalidraw" || !Array.isArray(scene.elements)) return "Not an Excalidraw board"
    for (const element of scene.elements) {
        if (!element || typeof element !== "object" || typeof element.id !== "string" || !element.id)
            return "An element of the board has no id"
        if (element.customData && element.customData.generationData) return "A board holds no generated HTML"
        if (!element.isDeleted && !DRAWING_TYPES.includes(element.type)) return "A board holds no " + element.type
        if (element.link && !LINK.test(String(element.link).replace(/[\u0000-\u001f\u007f-\u009f\s]/g, "")))
            return "A board's link is to a HEMP item (hemp:), an artifact (artifact:), a web page, a mail address or a path of this server"
    }
    for (const [id, file] of Object.entries(scene.files || {})) {
        const name = file && (typeof file === "string" ? file : file.attachmentName)
        if (!name || !IMAGE.test(String(name)) || (file && file.dataURL))
            return "The image " + id + " is not an image of the board"
    }
    return ""
}

// Save a board: its scene, given the hash it was read at (none for a new board), through save#File, then its preview in
// the runtime's cache (never a second write in the root, so a hosted root's Save is one commit). A conflict (the file changed since it was read) is answered with the hash on disk, and nothing is written.
// A refusal (the tier, the upstream lock, a scene that may not be saved) is answered as error, with no message added: the caller says it (the service as its error, the transition as JSON).
function save(component, rootId, path, scene, preview, baseHash, message) {
    const set = setOf(component, rootId)
    const where = boardPath(path)
    if (set.error) return fail(set.error)
    if (!where) return fail("Not a board's path")
    if (set.readOnly) return fail(set.readOnlyReason || "This board is read only for you")
    const problem = sceneProblem(scene)
    if (problem) return fail(problem)
    const svg = String(preview || "")
    const saved = read(WS + "save#File", {
        rootId: set.rootId,
        path: set.hemp + "/" + where.file,
        text: String(scene),
        baseHash: baseHash || "",
        message: message || "Save board " + where.file
    })
    if (saved.error) return fail(saved.error)
    if (saved.conflict)
        return {
            conflict: true,
            diskHash: saved.diskHash || "",
            error: CONFLICT
        }
    const previewNote = svg ? savePreview(set, where, svg, saved.hash) : ""
    return {hash: saved.hash, problems: saved.problems || [], saved: true, previewNote}
}

function fail(error) {
    return {error, refused: true}
}

// The file of an image of a board on disk, confined to its root as a read is (get#File, view tier), or why not: a name
// the whiteboard makes, in the board's own directory, in a root on this server's disk.
function imageFile(set, path, filename, forWrite) {
    const where = boardPath(path)
    const name = String(filename || "")
    if (!where || !IMAGE.test(name)) return {error: "Invalid board image name", status: 400}
    const found = read(WS + "get#File", {rootId: set.rootId, path: set.hemp + "/" + where.assets + "/" + name, missingOk: true})
    if (found.error) return {error: found.error, status: 404}
    const roots = read(WS + "get#Roots", {}).roots || []
    const root = roots.find(item => item.id === set.rootId)
    if (!root || root.hosted) return {error: "Board images are kept only in a root on this server's disk", status: 404}
    const extension = name.slice(name.lastIndexOf(".") + 1).toLowerCase()
    return {
        relative: found.path,
        directory: set.hemp + "/" + where.assets,
        directoryLocation: "file:" + String(root.path).replace(/\/+$/, "") + "/" + set.hemp + "/" + where.assets,
        location: "file:" + String(root.path).replace(/\/+$/, "") + "/" + found.path,
        extension,
        missing: !!found.missing,
        readOnly: !!found.readOnly,
        readOnlyReason: found.readOnlyReason || "",
        contentType: IMAGE_TYPES[extension]
    }
}

// The location of a board's image to send, or why not.
function imageLocation(component, rootId, path, filename) {
    const set = setOf(component, rootId)
    if (set.error) return {error: set.error, status: 404}
    const file = imageFile(set, path, filename, false)
    if (file.error) return file
    if (file.missing) return {error: "Image not found", status: 404}
    return file
}

// An image put on a board, written into the board's directory as its file id names it: refused for a set this user may
// not write, a name that is not an image's, bytes that do not start as that type's do, one over board@max-image-bytes,
// and one past the board's board@max-images or board@max-total-image-bytes; an image already there (the same name is
// the same bytes) is not written again. The write is recorded in Dev AIDE's audit as a save's is.
function upload(component, rootId, path, upload) {
    const set = setOf(component, rootId)
    if (set.error) return {error: set.error, status: 404}
    if (!upload) return {error: "No image was sent", status: 400}
    const file = imageFile(set, path, String(upload.getName() || ""), true)
    if (file.error) return file
    if (file.readOnly || set.readOnly)
        return {error: file.readOnlyReason || set.readOnlyReason || "This board is read only", status: 403}
    const size = Number(upload.getSize() || 0)
    const maxImage = Number(ec.factory.getConfValue("board@max-image-bytes"))
    if (size > maxImage) return {error: "The image is over " + maxImage + " bytes", status: 413}
    const name = file.relative.slice(file.relative.lastIndexOf("/") + 1)
    if (!file.missing) return {attachmentName: name}
    const head = Array.from(upload.getInputStream().read(0, 512) || [])
    if (!MAGIC[file.extension](head))
        return {error: "The file is not the " + file.extension + " image its name says", status: 415}
    const kept = ec.resource.getLocationReference(file.directoryLocation)
    const files = kept.getExists() ? (kept.getDirectoryEntries() || []).filter(entry => entry.isFile()) : []
    const maxImages = Number(ec.factory.getConfValue("board@max-images"))
    const maxTotal = Number(ec.factory.getConfValue("board@max-total-image-bytes"))
    if (files.length >= maxImages) return {error: "A board keeps at most " + maxImages + " images", status: 413}
    if (files.reduce((sum, entry) => sum + Number(entry.getSize() || 0), 0) + size > maxTotal)
        return {error: "A board's images are at most " + maxTotal + " bytes together", status: 413}
    // its own check of who may write in the root, a request logged in by a header included; one that is there is no error
    const made = read(WS + "create#Directory", {rootId: set.rootId, path: file.directory}, true)
    if (made.error) return {error: made.error, status: 403}
    upload.write(file.location)
    const hash = ec.resource.digest(file.location, "sha256")
    const already = ec.artifactExecution.disableAuthz()
    try {
        const row = ec.entity.makeValue("moqui.dev.DevAideAudit")
        row.setSequencedIdPrimary()
        row.setFields(
            {
                userId: ec.user.userId,
                auditDate: ec.user.nowTimestamp,
                actionEnumId: "DAA_CREATE",
                rootId: set.rootId,
                filePath: file.relative,
                hashAfter: hash,
                detail: JSON.stringify({boardImage: true})
            },
            true,
            null,
            null
        )
        row.create()
    } catch (err) {
        ec.logger.error("Could not write the Dev AIDE audit row of the board image " + file.relative + ": " + err)
    } finally {
        if (!already) ec.artifactExecution.enableAuthz()
    }
    return {attachmentName: name}
}

// ---------------------------------------------------------------------------------------------------------------------
// Links.

// A HEMP reference (comp:dir/Name#id, comp:actors#Id, comp:story/Name) as its parts, or null.
function referenceOf(text) {
    const match = /^([A-Za-z0-9_.-]+):([A-Za-z0-9_/-]+)(?:#([A-Za-z0-9_-]+))?$/.exec(String(text || "").trim())
    if (!match) return null
    const [, component, path, id] = match
    const cut = path.indexOf("/")
    return {component, path, id: id || "", dir: cut < 0 ? path : path.slice(0, cut), name: cut < 0 ? "" : path.slice(cut + 1)}
}

// Where a HEMP item opens: its screen in Dev AIDE (a story or activity in the story editor, an outline in UI Design's
// outlines when that screen is there, an actor, statement, objective, paragraph, analysis or board on its screen), else
// its file in the Workspace. rootId is the root of the reference's set when that is not the component's indexed one (a
// worktree's); components is get#HempComponents' list, for the file's path.
function hempUrl(reference, components, rootId) {
    const q = value => encodeURIComponent(value)
    const ref = reference
    const at = "?component=" + q(ref.component) + (rootId ? "&rootId=" + q(rootId) : "")
    switch (ref.dir) {
        case "story":
            return DEV + "Requirements/Stories/Edit" + at + "&story=" + q(ref.name) + (ref.id ? "&onlyActivity=" + q(ref.id) : "")
        case "actors":
            return DEV + "Requirements/Actors" + at
        case "requirements":
            return DEV + "Requirements/Statements" + at
        case "business-case":
            return DEV + "Requirements/BusinessCase" + at
        case "experience":
            return DEV + "Requirements/Experience" + at + "&actor=" + q(ref.name)
        case "analysis":
            return DEV + "ExistingSystem/Analysis" + at + "&story=" + q(ref.name)
        case "board":
            return BOARD + at + "&path=" + q("board/" + ref.name + ".excalidraw")
        case "outline":
            if (ec.resource.getLocationReference("component://dev-aide/screen/DevAide/UiDesign/Outlines.xml").getExists())
                return DEV + "UiDesign/Outlines" + at + "&outline=" + q(ref.name)
    }
    const entry =
        (components || []).find(item => item.component === ref.component && item.rootId === rootId) ||
        (components || []).find(item => item.component === ref.component && item.indexed) ||
        (components || []).find(item => item.component === ref.component)
    return entry && entry.path ? screens().workspaceUrl(entry.rootId, entry.path + "/" + ref.path + ".xml") : ""
}

// What a board element's link names, for its bar in the editor and the terminal: the kind (hemp or artifact), the
// reference or index id, the label (the item's summary or the artifact's name), the url that opens it, and missing when
// it names nothing there now (a broken link). components is get#HempComponents' list, read once by the caller; set is the
// board's ({component, rootId}): a link to its own component is read, and opens, in its root.
function linkInfo(link, components, set) {
    const text = String(link || "").trim()
    if (text.startsWith(HEMP_SCHEME)) {
        const reference = referenceOf(text.slice(HEMP_SCHEME.length))
        if (!reference) return {link: text, kind: "hemp", label: text, missing: true, url: ""}
        const rootId = set && set.component === reference.component ? set.rootId || "" : ""
        const found = read("org.moqui.devaide.HempServices.get#HempLinks", {
            component: reference.component,
            rootId,
            reference: reference.path + (reference.id ? "#" + reference.id : "")
        })
        const summary = found.error ? "" : String(found.summary || "")
        return {
            link: text,
            kind: "hemp",
            reference: text.slice(HEMP_SCHEME.length),
            label: summary || text.slice(HEMP_SCHEME.length),
            missing: !!found.error,
            note: found.error || "",
            url: found.error ? "" : hempUrl(reference, components, rootId)
        }
    }
    if (text.startsWith(ARTIFACT_SCHEME)) {
        const id = text.slice(ARTIFACT_SCHEME.length).trim()
        const found = id ? read("org.moqui.devaide.ArtifactServices.get#ArtifactDetail", {artifactId: id}) : {error: "no id"}
        const artifact = found.artifact || null
        return {
            link: text,
            kind: "artifact",
            reference: id,
            label: artifact ? String(artifact.name || id) + (artifact.kind ? " (" + artifact.kind + ")" : "") : id,
            missing: !artifact,
            note: artifact ? "" : found.error || "Not in the artifact index",
            url: artifact ? DEV + "Artifacts/Browse?artifactId=" + encodeURIComponent(id) : ""
        }
    }
    return {link: text, kind: "", label: text, missing: false, url: ""}
}

// The links of the board of set with what each names (linkInfo), for the terminal and the editor's list.
function linkInfos(links, set) {
    const components = read("org.moqui.devaide.HempServices.get#HempComponents", {}).components || []
    return links.map(link => linkInfo(link, components, set))
}

// Link to's choices: the artifact index's search (search#Artifacts, view tier) over every kind, a HEMP item's row as its
// hemp: link (its reference, the component always written) and any other as its artifact: link (its index id, whole).
function linkChoices(term) {
    const text = String(term || "").trim()
    if (text.length < 2) return []
    const found = read("org.moqui.devaide.ArtifactServices.search#Artifacts", {text, limit: 20})
    return (found.artifacts || []).map(row => {
        const id = String(row.id || "")
        const kind = String(row.kind || id.slice(0, id.indexOf(":")))
        const hemp = HEMP_KINDS.has(kind) && id.startsWith(kind + ":")
        const value = hemp ? HEMP_SCHEME + id.slice(kind.length + 1) : ARTIFACT_SCHEME + id
        const summary = String(row.summary || "").trim()
        return {value, label: id + (summary && summary !== id ? " · " + summary : "")}
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Make activity (§7.6, H35): notes of a board as activities of a story of its component.

// What a note's text begins with when its first part says when the action happens ("If an item is damaged, ...").
const WHEN = /^(when|whenever|if|once|after|before|while|until|unless|as soon as|as long as|for each|for every|every|each time|at the end of|in case)\b/i

// The notes among the elements ids of a scene: the shapes with a text, and texts on their own, in the order they are
// read on the board, from top to bottom and those side by side from left to right. Each is {id, text, link} with the
// link of the shape or of its text. An arrow's label, a frame and an image are no notes.
function notesOf(elements, ids) {
    const live = elements.filter(e => !e.isDeleted)
    const byId = new Map(live.map(e => [e.id, e]))
    const chosen = new Set()
    for (const id of ids) {
        const picked = byId.get(id)
        const element = (picked && picked.containerId && byId.get(picked.containerId)) || picked
        if (element && ["rectangle", "diamond", "ellipse", "text"].includes(element.type)) chosen.add(element)
    }
    const notes = []
    for (const element of chosen) {
        const label = element.type === "text" ? element : live.find(e => e.type === "text" && e.containerId === element.id)
        const text = label ? oneLine(label.originalText || label.text) : ""
        if (text) notes.push({element, id: element.id, text, link: element.link || label.link || ""})
    }
    notes.sort((a, b) => a.element.y - b.element.y || a.element.x - b.element.x)
    // a note that begins in the upper half of the one the row starts with is beside it
    const rows = []
    for (const note of notes) {
        const first = rows.length ? rows[rows.length - 1][0].element : null
        if (first && note.element.y < first.y + Math.abs(first.height || 0) / 2) rows[rows.length - 1].push(note)
        else rows.push([note])
    }
    return rows.flatMap(row => row.sort((a, b) => a.element.x - b.element.x)).map(({id, text, link}) => ({id, text, link}))
}

function oneLine(text) {
    return String(text || "")
        .trim()
        .replace(/\s+/g, " ")
}

// A note's words as an activity: the condition it begins with, up to the first comma that an actor's name follows
// ("When A, B and C are ready, Packer ..."), else up to the first comma; the actors it names next, among actors ({id,
// name}); and the rest, what they do. A part the note does not have is empty. A name is a whole word: "Packer's list" and
// "Customer-facing" name nobody.
function wordsOf(text, actors) {
    let rest = oneLine(text).replace(/\.$/, "")
    let condition = ""
    const next = from => {
        const begins = actors.filter(
            ({name}) =>
                name && from.toLowerCase().startsWith(name.toLowerCase()) && !/^[\p{L}\p{N}'’-]/u.test(from.slice(name.length))
        )
        return begins.sort((a, b) => b.name.length - a.name.length)[0]
    }
    const commas = WHEN.test(rest) ? [...rest.matchAll(/, /g)].map(found => found.index) : []
    if (commas.length) {
        const comma = commas.find(at => next(rest.slice(at + 2))) ?? commas[0]
        condition = rest.slice(0, comma)
        rest = rest.slice(comma + 2)
    }
    const named = []
    for (let actor = next(rest); actor; ) {
        if (!named.includes(actor.id)) named.push(actor.id)
        rest = rest.slice(actor.name.length)
        const and = /^\s*(?:,\s*and\b|,|&|\/|and\b)\s*/i.exec(rest)
        actor = and ? next(rest.slice(and[0].length)) : null
        if (actor) rest = rest.slice(and[0].length)
    }
    return {condition, actors: named, action: named.length ? rest.replace(/^\s*(?:[:,]|-(?!>))?\s*/, "") : rest}
}

// What Make activity asks about the selected elements ids of a scene: the notes with their words, those that are linked
// already, which it leaves, and, when a story is picked, its hash, its actors and the rows an activity can go below.
function noteActivities(component, rootId, story, scene, ids) {
    const set = setOf(component, rootId)
    if (set.error) return fail(set.error)
    const problem = sceneProblem(scene)
    if (problem) return fail(problem)
    const all = notesOf(JSON.parse(scene).elements, ids || [])
    const linked = all.filter(note => note.link)
    let answer = {}
    if (story) {
        answer = screens().read("get#HempStory", {component: set.component, rootId: set.rootId, story})
        if (answer.error) return fail(answer.error)
    }
    const actors = answer.actors || []
    return {
        notes: all.filter(note => !note.link).map(({id, text}) => Object.assign({id, text}, wordsOf(text, actors))),
        linked: linked.map(({id, text, link}) => ({id, text, link})),
        story: story ? {reference: answer.reference, title: answer.title, hash: answer.hash} : null,
        actors: actors.map(actor => ({value: actor.id, label: actor.name})),
        rows: screens()
            .editorRows(answer, false, true, null)
            .filter(row => row.rowKind !== "supporting")
            .map(row => ({
                value: row.key,
                label: row.lineText || row.number + ". " + row.text
            }))
    }
}

// Notes made activities of a story of the board's component, below the row previousSiblingId (first for none), in the
// order of notes ({id, actors, condition, action}), each linked to its activity: the scene and the story are one change
// set (add#HempActivities). As the whiteboard's Save, the scene goes over the board read at baseHash alone: a board
// that someone else saved since is answered as a conflict, and nothing is written. A note that is linked already, or is
// not on the board, is left out and named in skipped. Answers the board's new hash and the elements that changed, for the
// editor to take over.
function makeActivities(component, rootId, path, {scene, preview, baseHash, story, storyHash, previousSiblingId, notes}) {
    const set = setOf(component, rootId)
    const where = boardPath(path)
    if (set.error) return fail(set.error)
    if (!where) return fail("Not a board's path")
    if (set.readOnly) return fail(set.readOnlyReason || "This board is read only for you")
    if (!story) return fail("Pick the story the activities go in")
    const problem = sceneProblem(scene)
    if (problem) return fail(problem)
    const file = read(WS + "get#File", {rootId: set.rootId, path: set.hemp + "/" + where.file, missingOk: true})
    if (file.error) return fail(file.error)
    if ((file.hash || "") !== (baseHash || "")) return {conflict: true, diskHash: file.hash || "", error: CONFLICT}
    const data = JSON.parse(scene)
    const given = notes || []
    const there = new Map(notesOf(data.elements, given.map(note => note.id)).map(note => [note.id, note]))
    const skipped = given.filter(note => !there.has(note.id) || there.get(note.id).link).map(note => note.text || note.id)
    const making = given.filter(note => there.has(note.id) && !there.get(note.id).link)
    if (!making.length) return fail("Select the notes to make activities of: a note that is linked already stays as it is")
    // in a transaction of its own (below), so that a story someone changed since is an answer the dialog can show;
    // a link of its own for each until the ids of the activities are known
    const mark = "hemp:new:" + Math.random().toString(36).slice(2) + ":"
    const linkOf = new Map(making.map((note, index) => [note.id, mark + index]))
    const draw = ec.resource.script("component://framework/service/org/moqui/resource/WikiBoardDraw.js")
    const changed = data.elements.filter(e => linkOf.has(e.id)).map(e => Object.assign({}, e, {link: linkOf.get(e.id)}))
    const made = read("org.moqui.devaide.HempServices.add#HempActivities", {
        component: set.component,
        rootId: set.rootId,
        story,
        hash: storyHash || "",
        previousSiblingId: previousSiblingId || "",
        activities: making.map(note => ({
            actors: [].concat(note.actors || []).join(" "),
            condition: note.condition || "",
            action: note.action || "",
            link: linkOf.get(note.id)
        })),
        boardPath: where.file,
        boardText: draw.fileText(data, changed),
        boardHash: baseHash || ""
    }, true)
    if (made.error) {
        // someone changed the story since: the dialog reads it again and keeps what was typed
        const now = screens().read("get#HempStory", {component: set.component, rootId: set.rootId, story})
        return Object.assign(fail(made.error), {storyChanged: !now.error && now.hash !== storyHash})
    }
    const board = (made.saved || []).find(saved => String(saved.path || "").endsWith("/" + where.file)) || {}
    const written = board.hash ? elementsOf(read(WS + "get#File", {rootId: set.rootId, path: set.hemp + "/" + where.file}).text) : []
    return {
        hash: board.hash,
        problems: made.problems || [],
        previewNote: preview && board.hash ? savePreview(set, where, String(preview), board.hash) : "",
        elements: written
            .filter(e => linkOf.has(e.id))
            .map(({id, link, version, versionNonce, updated}) => ({id, link, version, versionNonce, updated})),
        ids: made.ids || [],
        reference: made.reference,
        storyUrl: screens().storyUrl(made.reference, set.component, "Edit", set.rootId),
        skipped
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Draw sketch (§7.2, H25).

const SKETCH = {stroke: "#1e1e1e", link: "#1971c2", font: 2, size: 16, gap: 24, rowWidth: 900, sectionGap: 72}

// A text's width at the sketch's font, by an estimate, for laying shapes out only: the browser measures each label and
// grows its shape to fit (the server never sizes a shape to its text).
function estimate(text, size) {
    return Math.ceil(String(text || "").length * (size || SKETCH.size) * 0.55)
}

function common(id, group) {
    return {
        id,
        strokeColor: SKETCH.stroke,
        backgroundColor: "transparent",
        fillStyle: "solid",
        strokeWidth: 2,
        roughness: 0,
        groupIds: group ? [group] : []
    }
}

function textShape(id, group, x, y, text, size, color) {
    return Object.assign(common(id, group), {
        type: "text",
        x,
        y,
        text,
        fontSize: size || SKETCH.size,
        fontFamily: SKETCH.font,
        strokeColor: color || SKETCH.stroke
    })
}

function box(id, group, x, y, width, height, label, size) {
    const out = Object.assign(common(id, group), {type: "rectangle", x, y, width, height})
    if (label) out.label = {text: label, fontSize: size || SKETCH.size, fontFamily: SKETCH.font, strokeColor: SKETCH.stroke}
    return out
}

// An outline element as wireframe-library shapes (the library's button, field, form and table: webroot's
// build/whiteboard/library/wireframe.excalidrawlib), relative to its top left corner: {width, height, items}, the main
// shape carrying the element's link.
function elementShapes(element, link) {
    const id = element.id
    const label = element.label || element.id
    const group = "sketch-" + id
    const fields = element.fields
    switch (element.kind) {
        case "button": {
            const width = Math.min(320, Math.max(108, estimate(label) + 40))
            return {width, height: 40, items: [Object.assign(box(id, null, 0, 0, width, 40, label), {link})]}
        }
        case "link":
            return {
                width: estimate(label),
                height: 20,
                items: [Object.assign(textShape(id, null, 0, 0, label, SKETCH.size, SKETCH.link), {link})]
            }
        case "field": {
            const width = Math.max(220, estimate(label) + 20)
            return {
                width,
                height: 64,
                items: [textShape(id + "-label", group, 0, 0, label), Object.assign(box(id, group, 0, 28, width, 36), {link})]
            }
        }
        case "form": {
            const rows = fields.length ? fields.slice(0, 8) : [{id: "", label: ""}]
            const width = Math.max(300, estimate(label) + 28, ...rows.map(field => estimate(field.label) + 28))
            const height = 44 + rows.length * 58 + (fields.length > 8 ? 24 : 0) + 8
            const items = [
                Object.assign(box(id, group, 0, 0, width, height), {link}),
                textShape(id + "-title", group, 14, 12, label)
            ]
            rows.forEach((field, i) => {
                const y = 44 + i * 58
                if (field.label) items.push(textShape(id + "-f" + i, group, 14, y, field.label, 14))
                items.push(box(id + "-i" + i, group, 14, y + 22, width - 28, 28))
            })
            if (fields.length > 8)
                items.push(textShape(id + "-more", group, 14, height - 30, "and " + (fields.length - 8) + " more", 14))
            return {width, height, items}
        }
        case "table": {
            const columns = fields.length ? fields.slice(0, 6) : [{label: ""}, {label: ""}, {label: ""}]
            const more = fields.length > 6
            const cells = columns.length + (more ? 1 : 0)
            const width = Math.max(cells * 120, estimate(label))
            const cell = width / cells
            const items = [textShape(id + "-title", group, 0, 0, label), Object.assign(box(id, group, 0, 28, width, 108), {link})]
            columns.concat(more ? [{label: "…"}] : []).forEach((column, i) => {
                items.push(box(id + "-h" + i, group, i * cell, 28, cell, 44, column.label, 14))
                for (let row = 1; row < 3; row++)
                    items.push(box(id + "-c" + i + "-" + row, group, i * cell, 40 + row * 32, cell, 32))
            })
            return {width, height: 136, items}
        }
        default:
            return {width: estimate(label), height: 20, items: [Object.assign(textShape(id, null, 0, 0, label), {link})]}
    }
}

// An outline read for its sketch: its title and its live sections in order, each with its live elements (id, kind,
// label) and their fields' labels; null when the text does not read as an outline.
function outlineOf(text) {
    const root = MNode.parseText(null, String(text || ""))
    if (!root || root.name !== "screen-outline") return null
    const live = node => node.attribute("removed") !== "true"
    return {
        title: root.attribute("title") || "",
        sections: root
            .children("section")
            .filter(live)
            .map(section => ({
                id: section.attribute("id") || "",
                title: section.attribute("title") || section.attribute("id") || "",
                elements: section
                    .children("element")
                    .filter(live)
                    .map(element => ({
                        id: element.attribute("id") || "",
                        kind: element.attribute("kind") || "label",
                        label: element.attribute("label") || "",
                        fields: element
                            .children("field")
                            .filter(live)
                            .map(field => ({id: field.attribute("id") || "", label: field.attribute("label") || ""}))
                    }))
                    .filter(element => element.id)
            }))
    }
}

// The skeleton of a layout sketch from an outline's text (H25): a frame per section in the outline's order, named by the
// section's title, and in it a wireframe shape per element (elementShapes), labelled with the element's label and linked
// to it (hemp:<component>:outline/<Screen>#<element id>), laid out in rows. present is the links a sketch has already:
// an element linked there is left out, and with any present the sections are not framed again (Add what it lacks never
// redraws). Answers {title, skeleton, elements (the ids drawn), total (the outline's elements)}.
function sketchSkeleton(component, outlineName, text, present) {
    const outline = outlineOf(text)
    if (!outline) return {error: "outline/" + outlineName + " does not read as a Screen Outline"}
    const have = new Set((present || []).map(String))
    const adding = have.size > 0
    const skeleton = []
    const drawn = []
    let total = 0
    let top = 0
    for (const section of outline.sections) {
        const children = []
        let x = 0
        let y = top
        let rowHeight = 0
        for (const element of section.elements) {
            total++
            const link = HEMP_SCHEME + component + ":outline/" + outlineName + "#" + element.id
            if (have.has(link)) continue
            const shape = elementShapes(element, link)
            if (x > 0 && x + shape.width > SKETCH.rowWidth) {
                x = 0
                y += rowHeight + SKETCH.gap
                rowHeight = 0
            }
            for (const item of shape.items) {
                skeleton.push(Object.assign({}, item, {x: item.x + x, y: item.y + y}))
                children.push(item.id)
            }
            drawn.push(element.id)
            x += shape.width + SKETCH.gap
            rowHeight = Math.max(rowHeight, shape.height)
        }
        if (!children.length) continue
        if (!adding) skeleton.push({type: "frame", id: section.id || "section-" + top, name: section.title, children})
        top = y + rowHeight + SKETCH.sectionGap
    }
    return {title: outline.title, skeleton, elements: drawn, total}
}

// Draw sketch on an outline of a set: the skeleton of outline/<Screen> (sketchSkeleton), and the sketch's path, the
// first of outline/<Screen>.excalidraw that is not there yet unless asked to add to one (sketch, with the links it has).
function sketch(component, rootId, outlineName, present) {
    const set = setOf(component, rootId)
    if (set.error) return {error: set.error}
    const name = String(outlineName || "")
        .replace(/^outline\//, "")
        .replace(/\.xml$/, "")
    if (!NAME.test(name)) return {error: "Not an outline's name"}
    const file = read(WS + "get#File", {rootId: set.rootId, path: set.hemp + "/outline/" + name + ".xml"})
    if (file.error) return {error: file.error}
    return Object.assign({outline: set.component + ":outline/" + name}, sketchSkeleton(set.component, name, file.text, present))
}

// ---------------------------------------------------------------------------------------------------------------------
// A story as a board (H26).

function mermaidText(text) {
    const plain = String(text || "")
        .replace(/\s+/g, " ")
        .trim()
    const cut = plain.length > 80 ? plain.slice(0, 77).replace(/\s+\S*$/, "") + "…" : plain
    return cut.replace(/"/g, "#quot;").replace(/</g, "#lt;").replace(/>/g, "#gt;")
}

// A story's flow as Mermaid (get#HempStory's rows): a lane (subgraph) per actor in the order they first act, each live
// activity a node in its first actor's lane, its id the activity's id and its label its number and sentence (a
// high-level activity as a subroutine), the primary flow joined in order (dotted across a paragraph break) and each
// alternate flow dotted from the activity it follows. links has each node's hemp: link and labels its label, for the
// shapes the browser makes of it.
function storyMermaid(answer) {
    const component = answer.component
    const reference = component + ":story/" + answer.story
    const lanes = []
    const nodes = []
    const edges = []
    const links = {}
    const labels = {}
    let number = 0
    let alternate = 0
    let previous = null
    let broken = false
    let lastPrimary = null
    // the actors' names by id (the component's and any other the story names)
    const actorName = {}
    for (const actor of answer.actors || []) actorName[actor.id] = String(actor.name || actor.id)
    for (const row of answer.rows || []) {
        if (row.kind === "break") {
            broken = true
            continue
        }
        if (row.kind !== "activity" || row.removed || !row.id) continue
        if (row.depth) alternate++
        else {
            number++
            alternate = 0
        }
        const numbered = row.depth ? number + String.fromCharCode(96 + Math.min(alternate, 26)) : String(number)
        const actorIds = String(row.actors || "")
            .split(/\s+/)
            .filter(id => id)
        const names = actorIds.map(id => (actorName[id] || id).trim())
        const lane = actorIds[0] || "_"
        if (!lanes.some(item => item.id === lane)) lanes.push({id: lane, name: names[0] || lane})
        const others = names.slice(1).filter(name => name)
        const sentence =
            (row.condition ? String(row.condition).trim().replace(/[,.]$/, "") + ", " : "") +
            String(row.action || row.text || "").trim()
        const label =
            numbered + ". " + mermaidText(sentence) + (others.length ? " (with " + mermaidText(others.join(", ")) + ")" : "")
        nodes.push({id: row.id, lane, label, high: !!row.detailReference})
        links[row.id] = HEMP_SCHEME + reference + "#" + row.id
        labels[row.id] = label
            .replace(/#quot;/g, '"')
            .replace(/#lt;/g, "<")
            .replace(/#gt;/g, ">")
        if (row.depth) {
            edges.push({from: previous && alternate > 1 ? previous : row.after || lastPrimary, to: row.id, dotted: true})
        } else {
            if (lastPrimary) edges.push({from: lastPrimary, to: row.id, dotted: broken})
            lastPrimary = row.id
            broken = false
        }
        previous = row.id
    }
    const lines = ["flowchart LR"]
    lanes.forEach((lane, i) => {
        lines.push("    subgraph lane" + (i + 1) + '["' + mermaidText(lane.name) + '"]')
        lines.push("        direction TB")
        for (const node of nodes.filter(item => item.lane === lane.id))
            lines.push("        " + node.id + (node.high ? '[["' + node.label + '"]]' : '["' + node.label + '"]'))
        lines.push("    end")
    })
    for (const edge of edges.filter(item => item.from))
        lines.push("    " + edge.from + (edge.dotted ? " -.-> " : " --> ") + edge.to)
    return {title: answer.title || answer.story, reference, mermaid: lines.join("\n") + "\n", links, labels}
}

// The Mermaid frame a board opens with, by its source: story:<reference> a story's flow (storyMermaid); flow, the Screen
// Flow Diagram, which UI Design's Flow screen opens here (Boards/Board?path=board/ScreenFlow.excalidraw&frame=flow), from
// org.moqui.devaide.HempServices.get#HempScreenFlow's {mermaid, links and labels by node id, title}.
function frame(component, rootId, source) {
    const set = setOf(component, rootId)
    if (set.error) return {error: set.error}
    const text = String(source || "")
    if (text.startsWith("story:")) {
        const target = screens().storyOf(text.slice(6), set.component)
        const answer = read("org.moqui.devaide.HempServices.get#HempStory", {
            component: target.component,
            rootId: target.component === set.component ? set.rootId : "",
            story: target.story
        })
        if (answer.error) return {error: answer.error}
        return Object.assign({source: text}, storyMermaid(answer))
    }
    if (text === "flow") {
        const name = "org.moqui.devaide.HempServices.get#HempScreenFlow"
        if (!ec.service.getServiceDefinition(name)) return {error: "The Screen Flow Diagram is not drawn here yet"}
        const flow = read(name, {component: set.component, rootId: set.rootId})
        if (flow.error) return {error: flow.error}
        return {
            source: text,
            title: flow.title || "Screen Flow",
            mermaid: flow.mermaid || "",
            links: flow.links || {},
            labels: flow.labels || {}
        }
    }
    return {error: "No such frame: " + text}
}

// The board a story opens as: board/<Story>Flow.excalidraw.
function storyBoardPath(story) {
    const name = String(story || "")
        .replace(/^.*\//, "")
        .replace(/#.*$/, "")
    return NAME.test(name + "Flow") ? "board/" + name + "Flow.excalidraw" : ""
}

;({
    NAME,
    boardPath,
    setOf,
    boardUrl,
    elementsOf,
    linksOf,
    linksLine,
    list,
    newBoardPath,
    board,
    sceneProblem,
    save,
    imageLocation,
    previewLocation,
    previewProblem,
    upload,
    referenceOf,
    hempUrl,
    linkInfo,
    linkInfos,
    linkChoices,
    notesOf,
    wordsOf,
    noteActivities,
    makeActivities,
    outlineOf,
    sketchSkeleton,
    sketch,
    storyMermaid,
    frame,
    storyBoardPath
})
