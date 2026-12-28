// A file the user has in Files, a message or a page, as Boards/Board puts it on a board ("Add to a board" of the menus of files):
// read(options) answers one picture, one page of a PDF as a picture, or the text of an .excalidraw or Mermaid file. It changes
// nothing: the board page adds it as it adds what is drawn or pasted there, once the user presses Add.
const { fileFor } = ec.resource.script("component://framework/service/org/moqui/resource/DocumentSources.js")
const L = (text) => ec.l10n.localize(text)

// What a script holds of a picture at once is its bytes and their base64, twice; Excalidraw takes no picture over 4 MiB either.
const PICTURE_BYTES = Math.min(4 * 1024 * 1024, Number(ec.factory.getConfValue("board@max-image-bytes")) || 4 * 1024 * 1024)
// The longest side of a picture made here: a page's small print can be read, and a photo is as sharp as a board shows it.
const PICTURE_SIDE = 2048
const DIAGRAM_CHARS = 50000
// most: the largest file read. A picture is decoded by the image services within their own limits, not by this script. A drawing is
// held as text, twice, of two bytes a character when it has one that is no Latin letter.
const kinds = {
    picture: { extensions: ["png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "tif", "tiff", "bmp"], most: 192000000 },
    pdf: { extensions: ["pdf"], most: Number(ec.factory.getConfValue("resource-facade/document-reader@max-bytes")) || 16 * 1024 * 1024 },
    drawing: { extensions: ["excalidraw"], most: 8 * 1024 * 1024 },
    diagram: { extensions: ["mmd", "mermaid"], most: 4 * DIAGRAM_CHARS }
}
const kindOf = (name) => {
    const extension = String(name).toLowerCase().split(".").pop()
    return Object.keys(kinds).find((kind) => kinds[kind].extensions.includes(extension)) || null
}
const sizeOf = (location) => Number(ec.resource.getLocationReference(location).size)

function bytesAt(location, most) {
    const stream = ec.resource.getLocationReference(location).openStream()
    try { return most ? stream.read(0, most) : stream.readAllBytes() } finally { stream.close() }
}
// The type of a picture a browser and a board take, by its first bytes; null for any other, whatever its name.
function pictureType(location) {
    const head = bytesAt(location, 12)
    const at = (from, text) => Array.from(text).every((letter, index) => head[from + index] === letter.charCodeAt(0))
    if (at(1, "PNG")) return "image/png"
    if (head[0] === 0xff && head[1] === 0xd8) return "image/jpeg"
    if (at(0, "GIF8")) return "image/gif"
    return at(0, "RIFF") && at(8, "WEBP") ? "image/webp" : null
}
const answerOf = (location, mimeType, sides) => ({ mimeType, base64: StringUtilities.base64Encode(bytesAt(location)), ...sides })

// Runs make(target), which writes a PNG at target and answers its sides, and answers the picture: that PNG, or a JPEG of it when it is
// too large. null when nothing was made. The files are under a drive-* folder, so clean#DriveTempFiles takes what a stopped server left.
function made(make) {
    const png = `runtime://tmp/drive-image/${ec.user.randomString(16)}.png`, jpeg = png.replace(/png$/, "jpg")
    try {
        const info = make(png)
        if (!info?.width) return info ? { pages: info.pages } : null
        const sides = { width: info.width, height: info.height, ...(info.pages ? { pages: info.pages } : {}) }
        if (sizeOf(png) <= PICTURE_BYTES) return answerOf(png, "image/png", sides)
        ec.service.sync().name("org.moqui.impl.ImageServices.convert#Image").parameters({ inputLocation: png, outputImageFormat: "jpg",
            outputResourceReferenceLarge: jpeg, pixelWidthLarge: info.width }).disableAuthz().call()
        if (ec.message.hasError() || sizeOf(jpeg) > PICTURE_BYTES) return null
        return answerOf(jpeg, "image/jpeg", sides)
    } finally {
        for (const location of [png, jpeg]) {
            const left = ec.resource.getLocationReference(location)
            if (left.exists) left.delete()
        }
    }
}
const readers = {
    picture({ location, size }) {
        const mimeType = size <= PICTURE_BYTES ? pictureType(location) : null
        return (mimeType ? answerOf(location, mimeType) : made((png) => ec.resource.makeThumbnail(location, png, PICTURE_SIDE))) ||
            { message: L("This picture could not be read") }
    },
    pdf({ location }, page) {
        const out = made((png) => ec.resource.makePdfPreview(location, png, PICTURE_SIDE, page))
        if (!out) return { message: L("This page could not be shown") }
        return out.base64 ? out : { ...out, message: ec.resource.expand("This file has no page ${page}. Its last page is ${pages}.", null, { page, pages: out.pages }) }
    },
    drawing: ({ location }) => ({ text: textAt(location) }),
    diagram({ location }) {
        const text = textAt(location)
        return text.length > DIAGRAM_CHARS ? { message: L("This diagram is too long to add to a board") } : { text }
    }
}
function textAt(location) {
    const stream = ec.resource.getLocationReference(location).openStream()
    try { return stream.getText("UTF-8").replace(/^\uFEFF/, "") } finally { stream.close() }
}

/**
 * fileSource: the file's typed keys, resolved as the user on each call (fileFor). page: of a PDF, from 1. infoOnly: its name and kind
 * (picture, pdf, drawing or diagram) alone. Answers {name, kind, mimeType, base64, width, height, pages} or {name, kind, text}; with
 * message, why there is nothing: a file that is not there and one the user may not open read the same.
 */
function read({ fileSource, page, infoOnly }) {
    const found = fileFor(fileSource, { infoOnly: true, maxBytes: kinds.picture.most })
    if (found.reasonCode) return { message: found.message }
    const name = found.fileName, kind = kindOf(name)
    if (!kind) return { name, message: L("A board takes pictures, pages of a PDF, Excalidraw drawings and Mermaid diagrams") }
    const file = fileFor(fileSource, { infoOnly, maxBytes: kinds[kind].most })
    if (file.reasonCode) return { name, kind, message: file.message }
    if (infoOnly) return { name, kind }
    const asked = Number(page)
    ec.message.pushErrors()
    try {
        return { name, kind, ...readers[kind](file, Number.isInteger(asked) && asked > 0 ? Math.min(asked, 1000000) : 1) }
    } catch (e) {
        ec.logger.warn(`A ${kind} to add to a board was not read: ${e.message || e}`)
        return { name, kind, message: L("This file could not be read") }
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

;({ read })
