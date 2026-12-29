// A document made a page of a wiki space (org.moqui.resource.WikiServices import#WikiPage, which has the contract; plans/archive/File-Opening.md).
// - importPage(parameters) is the import: the right to add pages first, then the file, its text and pictures with no
//   transaction in place, then each page with its files in a transaction of its own (keep#ImportedPage).
// - keepPage(parameters) is that one page, for keep#ImportedPage.
// - EXTENSIONS and keepsOriginal(fileName), for the form.
// The converter gives Markdown, and gives a Markdown file as it was written, so all of it is cleaned here whatever the space
// allows: it is not the text of one of the space's writers.
// CC0 1.0 Universal plus Grant of Patent License.
const names = ec.resource.script("component://framework/service/org/moqui/resource/WikiPageName.js")
const wiki = "org.moqui.resource.WikiServices."
const EXTENSIONS = ["docx", "odt", "rtf", "epub", "pptx", "odp", "html", "htm", "md", "markdown", "txt"]
// the page has all of these files' text, so the file is not kept beside it unless it is asked for
const PLAIN = ["md", "markdown", "txt"]
const MAX_CHAPTERS = 200
// of pictures given to the scan at a time
const MAX_SCANNED = 8 * 1024 * 1024
// of pictures written for one book: a picture is a file of each chapter that shows it
const MAX_WRITTEN = 64 * 1024 * 1024

const L = text => ec.l10n.localize(text)
const told = (text, values) => ec.resource.expand(text, null, values)
const call = (name, parameters) => ec.service.sync().name(name).parameters(parameters).call() || {}
const extensionOf = name => /\.([^./\\]+)$/.exec(String(name || ""))?.[1].toLowerCase() || ""
const keepsOriginal = fileName => !PLAIN.includes(extensionOf(fileName))
const unread = () => L("The file could not be read. It may be damaged.")
const isNotes = wikiSpaceId => String(wikiSpaceId).startsWith("NOTES_")

function refuse(message) {
    ec.message.addError(message)
    return null
}

// Where the pages go, for a user who may add pages there: a parent page that is not there and one the user may not see are the
// same to them. The user's own notes space is made on first use, and its pages are a flat list.
function placeOf(wikiSpaceId, parentPath) {
    const own = "NOTES_" + ec.user.userId
    if (!wikiSpaceId || wikiSpaceId === own) {
        call(wiki + "ensure#UserNotesSpace", {})
        if (ec.message.hasError()) return null
        wikiSpaceId = own
    }
    const access = call(wiki + "get#WikiPageAccess", {wikiSpaceId})
    if (ec.message.hasError()) return null
    if (!access.canView) return refuse(L("Space not found"))
    if (access.readOnly) return refuse(L("This space is a read-only mirror: its pages change where it is copied from"))
    if (!access.canUpdate) return refuse(L("You may not add pages to this space"))
    const path = isNotes(wikiSpaceId) ? "" : names.normalPath(parentPath)
    if (!path) return {wikiSpaceId, parentPath: ""}
    const missing = () => refuse(L("Parent page not found"))
    if (path.split("/").some(part => part === "." || part === ".." || part === "_attachments")) return missing()
    const parent = call(wiki + "get#WikiPageReference", {wikiSpaceId, pagePath: path})
    if (ec.message.hasError()) return null
    if (!parent.exists || parent.wikiSpaceId !== wikiSpaceId) return missing()
    if (parent.wikiPageId && !call(wiki + "get#WikiPageAccess", {wikiPageId: parent.wikiPageId}).canView) return missing()
    return {wikiSpaceId, parentPath: parent.pagePath || ""}
}

// The document: an upload, which was held to the rules for what arrives as it came, or a file the user has here, which is
// held to them now, as it may have come before they were set.
function documentOf(file, fileSource) {
    if (!file && !fileSource) return refuse(L("Choose a file"))
    let found
    if (file) {
        const fileName = String(file.getName() || "").replace(/^.*[/\\]/, "")
        found = {fileName, contentType: file.getContentType(), content: file}
    } else {
        found = ec.resource.script("component://framework/service/org/moqui/resource/DocumentSources.js").fileFor(fileSource)
        if (found.reasonCode) return refuse(found.message)
    }
    if (!EXTENSIONS.includes(extensionOf(found.fileName))) {
        const {adviceFor} = ec.resource.script("component://framework/service/org/moqui/resource/FileKinds.js")
        return refuse(adviceFor(found.fileName) || L("A file of this kind cannot be made a page."))
    }
    if (!file) {
        const [answer] = scan([{location: found.location, fileName: found.fileName}])
        if (answer.message) return refuse(answer.message)
    }
    return found
}
const scan = files => ec.resource.script("component://framework/service/org/moqui/resource/MalwareScan.js").answers(files, "a document made a page")

// What is asked of the pictures, a few at a time. One that has to change (its metadata removed) is answered as bytes, which go to a
// temporary file, as the pictures of a book are together too much for a script to hold. clean#DriveTempFiles takes what a
// stopped server left of them.
function scanPictures(pictures) {
    const answers = []
    while (answers.length < pictures.length) {
        const batch = []
        let size = 0
        for (const picture of pictures.slice(answers.length)) {
            size += picture.size
            if (batch.length && size > MAX_SCANNED) break
            batch.push(picture)
        }
        // a scanner that does not answer is not asked again
        const silent = answers.find(answer => answer.tryAgain)
        const asked = batch.map(({fileName, content}) => ({fileName, content}))
        answers.push(...(silent ? batch.map(() => silent) : scan(asked)))
        batch.forEach((picture, index) => {
            if (asked[index].content === picture.content) return
            const ref = ec.resource.getLocationReference(`runtime://tmp/drive-import/${ec.user.randomString(16)}`)
            ref.putBytes(asked[index].content)
            Object.assign(picture, {content: null, ref})
        })
    }
    return answers
}

// The file's name for a file of the page: one part of a path and of a link, with its extension.
function originalName(fileName) {
    const extension = extensionOf(fileName)
    const stem = names.cleanName(fileName.slice(0, -extension.length - 1), 120, 200)
    return (stem || "document") + "." + extension
}

// The Markdown with the pictures of these file names as their alternative text alone.
function withoutPictures(markdown, filenames) {
    const left = new Set(filenames)
    const mark = "](_attachments/"
    const isEscaped = at => {
        let slashes = 0
        while (markdown[at - 1 - slashes] === "\\") slashes++
        return slashes % 2 === 1
    }
    let out = ""
    let from = 0
    for (let at = markdown.indexOf(mark); left.size && at >= 0; at = markdown.indexOf(mark, at + 1)) {
        // a name is short: a text of many marks is not searched to its end for each
        const length = markdown.slice(at, at + 301).indexOf(")")
        const end = at + length
        if (length < 0 || !left.has(markdown.slice(at + mark.length, end))) continue
        // back to its own ![, and never past what is written already
        let depth = 1
        let start = at
        while (depth && start > from) {
            start--
            if (markdown[start] === "]" && !isEscaped(start)) depth++
            else if (markdown[start] === "[" && !isEscaped(start)) depth--
        }
        if (!depth && start > from && markdown[start - 1] === "!") out += markdown.slice(from, start - 1) + markdown.slice(start + 1, at)
        else out += markdown.slice(from, at + 1)
        from = end + 1
    }
    return out + markdown.slice(from)
}

// A title as the words of a heading or a link: one line, and no Markdown or HTML of its own.
const words = title =>
    String(title || "")
        .replace(/[\x00-\x20\x7f]+/g, " ")
        .replace(/\[/g, "(")
        .replace(/\]/g, ")")
        .replace(/[`*\\]/g, "")
        .replace(/<(?=[a-z/!?])/gi, "< ")
        .trim()

// The text with the page's title as its first heading. One there already stays, and a smaller one that says the same becomes it.
function headed(markdown, title) {
    const text = markdown.replace(/^\s+/, "")
    const heading = "# " + words(title)
    // the data before the text of a Markdown file, which the converter made a block of code
    const fence = /^(`{3,})yaml\n/.exec(text)?.[1]
    const front = fence ? text.indexOf("\n" + fence + "\n", fence.length) : -1
    const body = front < 0 ? text : text.slice(front + fence.length + 2).replace(/^\s+/, "")
    const [first, second] = body.slice(0, 2000).split("\n", 2)
    const own = /^ {0,3}(#{1,6}) (.*)$/.exec(first)
    if (own?.[1] === "#" || /^ {0,3}=+ *$/.test(second || "")) return text
    if (own && front < 0 && words(own[2]) === words(title)) return heading + text.slice(first.length)
    return heading + "\n\n" + text
}

// The first page of a book: its chapters, as links from beside the page.
function contentsOf(title, pageName, chapters) {
    const encoded = path => encodeURIComponent(path).replace(/[()'!*]/g, c => "%" + c.charCodeAt(0).toString(16).toUpperCase())
    const line = ({title, name, isMissing}) =>
        "- " + (isMissing ? words(title) : `[${words(title)}](${encoded(pageName)}/${encoded(name)})`)
    return `# ${words(title)}\n\n${chapters.map(line).join("\n")}\n`
}

// What convert#Document makes of a file the caller may have. It is its caller's to allow, and has no grant of its own.
const convert = parameters =>
    ec.service.sync().name("org.moqui.resource.DocumentServices.convert#Document").parameters(parameters).disableAuthz().call() || {}

// {pageText}, the Markdown with no raw HTML and no link that runs, or {failure} with why there is none. What stands in raw HTML
// is no link to the converter, and may be one once the HTML is taken out, so it reads again what is left until nothing is taken out.
function safe(markdown) {
    // the pictures are the page's files already, which the converter would take for some beside the file
    const kept = "](https://attachments.invalid/"
    for (let n = 0; n < 5; n++) {
        const cleaned = StringUtilities.cleanMarkdown(markdown)
        if (cleaned === markdown) return {pageText: markdown}
        const content = StringUtilities.base64Decode(StringUtilities.base64Encode(cleaned.replaceAll("](_attachments/", kept)))
        const made = convert({fileName: "page.md", content})
        const section = made.sectionList?.[0]
        if (!section) return {failure: made.message || unread()}
        markdown = section.markdown.replaceAll(kept, "](_attachments/")
    }
    return {failure: unread()}
}

// One page through keep#ImportedPage: what it answers, or {failure} with why, that of its text too.
function keep({failure: ofText, ...parameters}) {
    if (ofText) return {failure: ofText}
    const {out, failure} = ec.service.sync().name(wiki + "keep#ImportedPage").parameters(parameters).optional(true).call()
    return failure || !out?.wikiPageId ? {failure: failure?.reason || L("The page could not be made")} : out
}

function importPage(parameters) {
    const pictures = []
    try {
        return importDocument(parameters, pictures)
    } finally {
        for (const {ref} of pictures) ref?.delete()
    }
}

function importDocument({fileSource, file, wikiSpaceId, parentPath, pageName, split, keepOriginal}, pictures) {
    const place = placeOf(wikiSpaceId, parentPath)
    if (!place) return {}
    const found = documentOf(file, fileSource)
    if (!found) return {}
    const isBook = extensionOf(found.fileName) === "epub"
    const chaptered = isBook && !!split && !isNotes(place.wikiSpaceId)
    const made = convert({fileName: found.fileName, contentType: found.contentType, location: found.location, content: found.content, split: chaptered})
    if (ec.message.hasError()) return {}
    if (made.reasonCode || !made.sectionList?.length) {
        const instead = made.reasonCode === "limit" && isBook && !chaptered ? L("Make a page for each chapter, in a space other than My notes.") : ""
        return refuse(`${made.message || unread()} ${instead}`.trim()) || {}
    }
    const sections = Array.from(made.sectionList)
    if (sections.length > MAX_CHAPTERS)
        return refuse(told("This book has ${count} chapters. The most is ${most}: make one page of it.", {count: sections.length, most: MAX_CHAPTERS})) || {}

    const warnings = Array.from(made.noteList || [])
    for (const {filename, size, content} of made.imageList || []) pictures.push({fileName: filename, size, content})
    const answers = scanPictures(pictures)
    const refused = pictures.filter((picture, index) => answers[index].message).map(({fileName}) => fileName)
    const kept = new Map(pictures.filter(({fileName}) => !refused.includes(fileName)).map(picture => [picture.fileName, picture]))
    if (refused.length) warnings.push(told("Pictures left out, as they did not pass the check of files: ${count}", {count: refused.length}))
    if (answers.some(answer => answer.tryAgain)) warnings.push(L("The check of files does not answer just now"))

    const title = made.title || ""
    const name = names.cleanName(pageName) || names.cleanName(title) || names.cleanName(found.fileName.replace(/\.[^.]*$/, "")) || L("Imported page")
    const versionNote = told("Made from ${fileName}", {fileName: originalName(found.fileName)}).slice(0, 255)
    const originals = (keepOriginal == null ? keepsOriginal(found.fileName) : keepOriginal)
        ? [{filename: originalName(found.fileName), content: found.content || ec.resource.getLocationReference(found.location).openStream()}]
        : []
    const result = {wikiSpaceId: place.wikiSpaceId, pageCount: 0, imagesKept: 0, warningList: warnings, failedPaths: []}
    const tell = (page, originalsOf) => {
        const failed = Array.from(page.failedList || [])
        const lost = failed.filter(filename => !originalsOf.some(original => original.filename === filename))
        result.pageCount++
        result.imagesKept += page.filesKept - (originalsOf.length - (failed.length - lost.length))
        if (failed.length > lost.length) warnings.push(L("The original file could not be kept"))
        return lost.length
    }
    // the text of a section and its pictures
    let written = 0
    let beyond = 0
    let lost = 0
    const pageOf = section => {
        const left = []
        const files = []
        for (const filename of new Set(Array.from(section.filenameList || []))) {
            const picture = kept.get(filename)
            if (picture && written + picture.size <= MAX_WRITTEN) {
                written += picture.size
                files.push({filename, content: picture.ref?.openStream() || picture.content})
            } else {
                if (picture) beyond++
                left.push(filename)
            }
        }
        const text = left.length ? withoutPictures(section.markdown, left) : section.markdown
        return {...safe(headed(text, section.title)), fileList: files}
    }
    const at = {wikiSpaceId: place.wikiSpaceId, versionNote}

    if (!chaptered || sections.length === 1) {
        const {fileList, ...text} = pageOf({...sections[0], title: title || name})
        const page = keep({...at, ...text, parentPath: place.parentPath, pageName: name, fileList: fileList.concat(originals)})
        if (page.failure) return refuse(page.failure) || {}
        lost = tell(page, originals)
        if (lost) warnings.push(told("Pictures that could not be kept: ${count}", {count: lost}))
        return {...result, wikiPageId: page.wikiPageId, pagePath: page.pagePath}
    }

    // Under a page that is new each chapter's name is free: their links are in its text from the start.
    const given = new Set()
    const chapters = sections.map((section, index) => {
        const base = names.cleanName(section.title) || told("Chapter ${number}", {number: index + 1})
        let chapterName = base
        for (let n = 2; given.has(chapterName.toLowerCase()); n++) chapterName = `${base} (${n})`
        given.add(chapterName.toLowerCase())
        return {title: section.title || base, name: chapterName}
    })
    const book = keep({...at, parentPath: place.parentPath, pageName: name, fileList: originals, contents: {title: title || name, chapters}})
    if (book.failure) return refuse(book.failure) || {}
    tell(book, originals)
    sections.forEach((section, index) => {
        const chapter = chapters[index]
        // in the order of the book, as the tree sorts by it
        const page = keep({...at, ...pageOf(section), parentPath: book.pagePath, pageName: chapter.name, sequenceNum: index + 1})
        if (page.failure) {
            const path = `${book.pagePath}/${chapter.name}`
            ec.logger.error(`Chapter ${index + 1} of a book was not made the page ${place.wikiSpaceId}/${path}: ${page.failure}`)
            result.failedPaths.push(path)
            chapter.isMissing = true
            return
        }
        lost += tell(page, [])
        const madeName = page.pagePath.slice(book.pagePath.length + 1)
        if (madeName !== chapter.name) Object.assign(chapter, {name: madeName, isMoved: true})
        // its text and pictures are kept: a long book's are not held to its end
        sections[index] = null
    })
    if (chapters.some(({isMissing, isMoved}) => isMissing || isMoved)) {
        // the list names what is there, unless somebody has written the page meanwhile
        const bookName = book.pagePath.split("/").pop()
        const {failure} = ec.service.sync().name(wiki + "update#WikiPage")
            .parameters({wikiSpaceId: place.wikiSpaceId, wikiPageId: book.wikiPageId, pageName: bookName,
                pageText: contentsOf(title || name, bookName, chapters), versionNote, baseVersionName: book.versionName})
            .optional(true).call()
        if (failure) ec.logger.warn(`The list of chapters of the page ${place.wikiSpaceId}/${book.pagePath} names some that are not there: ${failure.reason}`)
    }
    if (result.failedPaths.length)
        warnings.push(told("Chapters that could not be made pages: ${names}", {names: chapters.filter(({isMissing}) => isMissing).map(({name}) => name).slice(0, 10).join(", ")}))
    if (beyond) warnings.push(told("Pictures left out, as they are too many or too large: ${count}", {count: beyond}))
    if (lost) warnings.push(told("Pictures that could not be kept: ${count}", {count: lost}))
    return {...result, wikiPageId: book.wikiPageId, pagePath: book.pagePath}
}

// The page and its files, all or nothing, under a name nobody has: the space is held from the look for one until the end, as
// update#WikiPage holds it to make a page, so another import waits and then finds the name taken.
function keepPage({wikiSpaceId, parentPath, pageName, pageText, contents, sequenceNum, versionNote, fileList}) {
    const space = ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", wikiSpaceId).forUpdate(true).one()
    if (!space) return refuse(L("Space not found")) || {}
    const parent = names.normalPath(parentPath)
    const name = names.freePageName(wikiSpaceId, parent, pageName)
    if (!name) return ec.message.hasError() ? {} : refuse(L("The page could not be made")) || {}
    const pagePath = parent ? `${parent}/${name}` : name
    const parentPage = parent && ec.entity.find("moqui.resource.wiki.WikiPage").condition({wikiSpaceId, pagePath: parent}).one()
    let text = contents ? contentsOf(contents.title, name, Array.from(contents.chapters)) : pageText
    const save = more => call(wiki + "update#WikiPage", {wikiSpaceId, pageName: name, pageText: text, versionNote, ...more})
    let page = null
    let isWhole = false
    try {
        // the version is none a page has, so one that is there after all is refused before its text is written
        page = save({parentPath: parent || null, parentWikiPageId: parentPage?.wikiPageId || null, wikiType: "md", sequenceNum, baseVersionName: "none"})
        if (ec.message.hasError()) return {}
        if (!page.createdRecord || page.pagePath !== pagePath) return refuse(L("The page could not be made")) || {}
        const files = call(wiki + "save#PageFiles", {wikiPageId: page.wikiPageId, fileList, versionNote})
        if (ec.message.hasError()) return {}
        const failedList = Array.from(files.failedList || [])
        const shown = withoutPictures(text, failedList)
        if (shown !== text) {
            text = shown
            page = {...page, versionName: save({wikiPageId: page.wikiPageId}).versionName || page.versionName}
            if (ec.message.hasError()) return {}
        }
        isWhole = true
        return {wikiPageId: page.wikiPageId, pagePath, versionName: page.versionName, filesKept: files.filesKept, failedList}
    } finally {
        if (!isWhole && page?.createdRecord !== false) removeFiles(wikiSpaceId, pagePath)
    }
}

// The transaction takes back the rows, and the files of a space in the database with them. Those of a space on the disk are
// removed here, while the name is still held.
function removeFiles(wikiSpaceId, pagePath) {
    const root = String(ec.entity.find("moqui.resource.wiki.WikiSpace").condition("wikiSpaceId", wikiSpaceId).useCache(true).one()?.rootPageLocation || "")
    if (root.startsWith("dbresource:")) return
    ec.message.pushErrors()
    try {
        const {pageLocation} = call(wiki + "get#WikiPageFile", {wikiSpaceId, pagePath, wikiType: "md"})
        const slash = pageLocation.lastIndexOf("/")
        const file = pageLocation.slice(slash + 1)
        const folder = file.replace(/\.md$/, "")
        const there = [file, folder].filter(name => ec.resource.getLocationReference(`${pageLocation.slice(0, slash)}/${name}`).exists)
        const changes = ec.resource.makeChangeSet(pageLocation.slice(0, slash))
        there.forEach(name => changes.delete(name))
        const failures = there.length ? Array.from(changes.commit(L("The import of this page failed")).failures || []) : []
        if (failures.length) throw new Error(failures.map(({path, error}) => `${path}: ${error}`).join("; "))
    } catch (error) {
        ec.logger.error(`Files of the page ${wikiSpaceId}/${pagePath}, which could not be made, were not removed: ${error}`)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

;({EXTENSIONS, keepsOriginal, importPage, keepPage, withoutPictures, headed})
