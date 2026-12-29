/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The HEMP book in book/ (plans/archive/Dev-HEMP.md §9) for the Book screen and its spec: the chapters in the book's
// order, a chapter's text and the section a heading's anchor names, the headings of a text with the ids markdown-view
// gives them, the search of the chapters' text, and where a figure is. It reads the component's own files and writes
// nothing.

const BOOK = "component://dev-aide/book/"

// The contents, in the book's order: README.md first, then the chapters as README.md lists them. Each chapter has its
// Chinese text beside it (zh), which says the same with a block for each of its own (book/TRANSLATION.md has the
// conventions), and its title there (zhTitle) for the contents of the Chinese view.
const CHAPTERS = [
    {file: "README.md", title: "HEMP", zh: "README.zh.md", zhTitle: "HEMP"},
    {file: "Preface.md", title: "Preface", zh: "Preface.zh.md", zhTitle: "前言"},
    {
        file: "The-Same-Thing-Every-Night.md",
        title: "1. The Same Thing Every Night",
        zh: "The-Same-Thing-Every-Night.zh.md",
        zhTitle: "1. 每晚同样的那件事"
    },
    {file: "The-Story-of-HEMP.md", title: "2. The Story of HEMP", zh: "The-Story-of-HEMP.zh.md", zhTitle: "2. HEMP 的故事"},
    {
        file: "Gathering-Requirements.md",
        title: "3. Gathering Requirements",
        zh: "Gathering-Requirements.zh.md",
        zhTitle: "3. 收集需求"
    },
    {
        file: "Building-on-Existing-Systems.md",
        title: "4. Building on Existing Systems",
        zh: "Building-on-Existing-Systems.zh.md",
        zhTitle: "4. 在既有系统上构建"
    },
    {
        file: "User-Interface-Design.md",
        title: "5. User Interface Design",
        zh: "User-Interface-Design.zh.md",
        zhTitle: "5. 用户界面设计"
    },
    {file: "Technical-Design.md", title: "6. Technical Design", zh: "Technical-Design.zh.md", zhTitle: "6. 技术设计"},
    {file: "Implementation.md", title: "7. Implementation", zh: "Implementation.zh.md", zhTitle: "7. 实现"},
    {file: "Tools-and-Systems.md", title: "8. Tools and Systems", zh: "Tools-and-Systems.zh.md", zhTitle: "8. 工具与系统"},
    {file: "Case-Studies.md", title: "9. Case Studies", zh: "Case-Studies.zh.md", zhTitle: "9. 案例研究"},
    {file: "Examples.md", title: "Appendix: Examples", zh: "Examples.zh.md", zhTitle: "附录：示例"}
]

// A figure's file name: no directory, an image's extension. An SVG is sent with a policy that runs nothing in it (the
// figures transition in Book.xml).
const FIGURE_NAME = /^[A-Za-z0-9][A-Za-z0-9_-]*\.(svg|png|jpg)$/

// The chapter of a file name of the contents, with its text and its Chinese text; null for any other name. The name may be
// the chapter's or its Chinese text's (zh), which is the lang=zh view of the same chapter.
function chapter(file) {
    const name = String(file || "")
    const entry = CHAPTERS.find(item => item.file === name) || CHAPTERS.find(item => item.zh === name)
    if (!entry) return null
    return {
        file: entry.file,
        title: entry.title,
        zh: entry.zh || "",
        zhTitle: entry.zhTitle || entry.title,
        lang: entry.zh === name ? "zh" : "en",
        text: ec.resource.getLocationText(BOOK + entry.file) || "",
        zhText: entry.zh ? ec.resource.getLocationText(BOOK + entry.zh) || "" : ""
    }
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

// The blocks of a markdown text, each {kind, text}: a fenced block is one block whatever it holds, and so is each run of
// lines between blank lines. A chapter's Chinese text has the same blocks, kind for kind, at the same places.
function blocks(text) {
    const out = []
    let current = []
    let fence = false
    for (const line of String(text || "").split("\n")) {
        if (/^ {0,3}(```|~~~)/.test(line)) fence = !fence
        if (!fence && line.trim() === "") {
            if (current.length) {
                out.push(current.join("\n"))
                current = []
            }
            continue
        }
        current.push(line)
    }
    if (current.length) out.push(current.join("\n"))
    return out.map(block => ({kind: blockKind(block), text: block}))
}

// What a block is, by its first line: the kind a chapter's Chinese block must match.
function blockKind(block) {
    const first = String(block || "").split("\n")[0]
    if (/^#{1,6} /.test(first)) return "heading"
    if (/^ {0,3}(```|~~~)/.test(first)) return "code"
    if (/^\|/.test(first)) return "table"
    if (/^>/.test(first)) return "quote"
    if (/^!\[/.test(first)) return "figure"
    if (/^\s*([-*]|\d+\.)\s/.test(first)) return "list"
    return "paragraph"
}

// A chapter as both languages read together (the Book screen's lang=both): each block of the English text, then the
// Chinese block that says it, a blank line between. A code block or a figure is written once, as is a block the two
// texts share word for word (an ISBN, a URL, a list of entity names). A heading is written once as a heading, the one
// that gives the page its id; its Chinese words follow as a bold line, not a heading, so the outline and every anchor
// stay the ones the English file has. A link of the Chinese text to a heading of its own (`#业务流程故事`) is moved to
// the English heading's id, the one the page has.
function aligned(found) {
    if (!found) return null
    if (!found.text) return ""
    const en = blocks(found.text)
    const zh = blocks(found.zhText)
    const moved = {}
    const enIds = headings(found.text).map(heading => heading.id)
    headings(found.zhText).forEach((heading, index) => {
        if (enIds[index]) moved[heading.id] = enIds[index]
    })
    const out = []
    en.forEach((block, index) => {
        out.push(block.text)
        const other = zh[index]
        if (!other || block.kind === "code" || block.kind === "figure" || other.text.trim() === block.text.trim()) return
        if (block.kind === "heading") {
            const words = other.text
                .trim()
                .replace(/^#{1,6}\s+/, "")
                .replace(/\s+#+$/, "")
                .replace(/[*`]/g, "")
            out.push("**" + words + "**")
            return
        }
        out.push(
            other.text.replace(/\]\(#([^)\s]+)\)/g, whole => {
                const anchor = whole.slice(3, -1)
                const id = moved[anchor] || moved[HEADING_PREFIX + slug(decodeURIComponent(anchor))]
                return id ? "](" + id + ")" : whole
            })
        )
    })
    return out.join("\n\n")
}

// The section of a chapter a link's anchor names (business-case or md-business-case), from its heading to the next heading
// of the same or a higher level, as markdown: the help of a HEMP screen (plans/archive/Dev-HEMP.md §9). The whole
// chapter with no anchor; null for a file that is no chapter or an anchor that is no heading of it.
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
// the heading the one the line is under and the label the chapter and the heading. A line is the paragraph's line as the file has it, without its markup. The English chapters' lines first, then the Chinese ones, whose label says so.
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
    for (const entry of CHAPTERS) {
        if (!entry.zh) continue
        const text = ec.resource.getLocationText(BOOK + entry.zh) || ""
        let heading = entry.zhTitle || entry.title
        for (const line of text.split("\n")) {
            const match = line.match(/^#{1,6} +(.*)$/)
            if (match) heading = match[1].replace(/[*_`]/g, "")
            if (line.toLowerCase().indexOf(needle) < 0) continue
            const plain = line
                .replace(/^[\s>#|-]+/, "")
                .replace(/<[^>]*>|[*`]/g, "")
                .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
                .trim()
            const title = entry.zhTitle || entry.title
            const label = (heading === title ? title : title + ": " + heading) + "（中文）"
            out.push({file: entry.zh, title, heading, label, line: plain, lang: "zh"})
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

;({BOOK, CHAPTERS, HEADING_PREFIX, chapter, section, slug, headings, blocks, blockKind, aligned, search, figureLocation})
