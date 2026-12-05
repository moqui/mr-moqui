/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The HEMP book in book/ (plans/Dev-HEMP.md §9) for the Book screen and its spec: the chapters in the book's order, a
// chapter's text and the section a heading's anchor names, the headings of a text with the ids markdown-view gives them,
// the search of the chapters' text, and where a figure is. It reads the component's own files and writes nothing.

const BOOK = "component://dev-aide/book/"

// The contents, in the book's order: README.md first, then the chapters as README.md lists them.
const CHAPTERS = [
    {file: "README.md", title: "HEMP"},
    {file: "Preface.md", title: "Preface"},
    {file: "The-Same-Thing-Every-Night.md", title: "1. The Same Thing Every Night"},
    {file: "The-Story-of-HEMP.md", title: "2. The Story of HEMP"},
    {file: "Gathering-Requirements.md", title: "3. Gathering Requirements"},
    {file: "Building-on-Existing-Systems.md", title: "4. Building on Existing Systems"},
    {file: "User-Interface-Design.md", title: "5. User Interface Design"},
    {file: "Technical-Design.md", title: "6. Technical Design"},
    {file: "Implementation.md", title: "7. Implementation"},
    {file: "Tools-and-Systems.md", title: "8. Tools and Systems"},
    {file: "Case-Studies.md", title: "9. Case Studies"},
    {file: "Examples.md", title: "Appendix: Examples"}
]

// A figure's file name: no directory, an image's extension. An SVG is sent with a policy that runs nothing in it (the
// figures transition in Book.xml).
const FIGURE_NAME = /^[A-Za-z0-9][A-Za-z0-9_-]*\.(svg|png|jpg)$/

// The chapter of a file name of the contents, with its text; null for any other name.
function chapter(file) {
    const entry = CHAPTERS.find(item => item.file === file)
    if (!entry) return null
    return {file: entry.file, title: entry.title, text: ec.resource.getLocationText(BOOK + entry.file) || ""}
}

// The prefix markdown-view (m-markdown) puts before each heading's id.
const HEADING_PREFIX = "md-"

// A heading's words as m-markdown makes an id of them (moqui.markdown.slug): lower case, the rest one dash, at most 60
// characters; the emphasis and code marks of the markdown left out, as m-markdown takes the heading's rendered text.
function slug(text) {
    const plain = String(text || "")
        .replace(/<[^>]*>/g, "")
        .replace(/[*`]/g, "")
    const out = plain
        .toLowerCase()
        .replace(/[^\p{L}\p{N}]+/gu, "-")
        .replace(/^-+|-+$/g, "")
        .substring(0, 60)
    return out || "section"
}

// The headings of a markdown text outside its code blocks, each {level, text, id}: the id m-markdown gives it in the
// page (md-business-case), a repeated one made unique as m-markdown makes it.
function headings(text) {
    const out = []
    const used = new Set()
    let fence = false
    String(text || "")
        .split("\n")
        .forEach(line => {
            if (/^ {0,3}(```|~~~)/.test(line)) fence = !fence
            if (fence) return
            const match = line.match(/^(#{1,6}) +(.*?) *#*$/)
            if (!match) return
            let id = HEADING_PREFIX + slug(match[2])
            while (used.has(id)) id += "-1"
            used.add(id)
            out.push({level: match[1].length, text: match[2].replace(/[*_`]/g, ""), id})
        })
    return out
}

// The section of a chapter a link's anchor names (business-case or md-business-case), from its heading to the next heading
// of the same or a higher level, as markdown: the help of a HEMP screen (plans/Dev-HEMP.md §9). The whole chapter with
// no anchor; null for a file that is no chapter or an anchor that is no heading of it.
function section(file, anchor) {
    const found = chapter(file)
    if (!found) return null
    const wanted = String(anchor || "").replace(/^#/, "")
    if (!wanted) return found.text
    const id = wanted.startsWith(HEADING_PREFIX) ? wanted : HEADING_PREFIX + slug(decodeURIComponent(wanted))
    const lines = found.text.split("\n")
    const used = new Set()
    let fence = false
    let start = -1
    let level = 0
    for (let index = 0; index < lines.length; index++) {
        const line = lines[index]
        if (/^ {0,3}(```|~~~)/.test(line)) fence = !fence
        if (fence) continue
        const match = line.match(/^(#{1,6}) +(.*?) *#*$/)
        if (!match) continue
        if (start >= 0 && match[1].length <= level) return lines.slice(start, index).join("\n").trim()
        let headingId = HEADING_PREFIX + slug(match[2])
        while (used.has(headingId)) headingId += "-1"
        used.add(headingId)
        if (start < 0 && headingId === id) {
            start = index
            level = match[1].length
        }
    }
    return start >= 0 ? lines.slice(start).join("\n").trim() : null
}

// The lines of the chapters that hold the text, case ignored: {file, title, heading, label, line}, at most limit of them,
// the heading the one the line is under and the label the chapter and the heading. A line is the paragraph's line as the file has it, without its markup.
function search(query, limit) {
    const needle = String(query || "")
        .trim()
        .toLowerCase()
    const most = limit || 50
    const out = []
    if (!needle) return out
    for (const entry of CHAPTERS) {
        const text = ec.resource.getLocationText(BOOK + entry.file) || ""
        let heading = entry.title
        for (const line of text.split("\n")) {
            const match = line.match(/^#{1,6} +(.*)$/)
            if (match) heading = match[1].replace(/[*_`]/g, "")
            if (line.toLowerCase().indexOf(needle) < 0) continue
            const plain = line
                .replace(/^[\s>#|-]+/, "")
                .replace(/<[^>]*>|[*`]/g, "")
                .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
                .trim()
            const label = heading === entry.title ? entry.title : entry.title + ": " + heading
            out.push({file: entry.file, title: entry.title, heading, label, line: plain})
            if (out.length >= most) return out
        }
    }
    return out
}

// The location of a figure of the book by its file name, or null when the name is not a figure's or no file is there.
function figureLocation(name) {
    if (!FIGURE_NAME.test(String(name || ""))) return null
    const location = BOOK + "figures/" + name
    return ec.resource.getLocationReference(location).getExists() ? location : null
}

;({BOOK, CHAPTERS, HEADING_PREFIX, chapter, section, slug, headings, search, figureLocation})
