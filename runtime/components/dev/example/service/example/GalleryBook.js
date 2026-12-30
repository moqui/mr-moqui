// The books of /qapps/gallery/Book, made here: "text" with chapters, notes, links, a picture and a long chapter; "pictures" of a
// fixed layout, shown as spreads; "right", whose pages follow from right to left, with Arabic, Hebrew and upright Japanese. Each is
// an EPUB file under the runtime's tmp, made when it is not there, so that the reader has it through the services that read any
// book. VERSION changes with what is written here.
const VERSION = "1"
const KINDS = ["text", "pictures", "right"]
const XHTML = 'xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"'

const page = (title, body, {head = "", attributes = 'xml:lang="en"', style = "book.css"} = {}) =>
    `<?xml version="1.0" encoding="UTF-8"?>\n<html ${XHTML} ${attributes}><head><title>${title}</title>` +
    `<link rel="stylesheet" type="text/css" href="${style}"/>${head}</head><body>${body}</body></html>`

const WORDS = [
    "The lane behind the house runs down to the water, and nobody has mended its wall for years.",
    "Bob had counted the stones once, and then again on the way back, and had two different numbers.",
    "Rain came over the hill in the afternoon and stayed until the lamps were lit.",
    "Carol kept the old map in the drawer with the string and the candles.",
    "Sam asked whether a river could forget its way, and nobody at the table was sure.",
    "In the morning the gate stood open, and there were no footprints in the grass.",
    "They walked along the bank as far as the second bridge, where the boats are kept in winter.",
    "It is not the length of a road that makes it long, she said, but how often you look behind you."
]
// paragraph n of a chapter: always the same words
const paragraph = (chapter, n) =>
    `<p id="p${n}">${Array.from({length: 4 + ((chapter + n) % 4)}, (none, i) => WORDS[(chapter * 3 + n * 5 + i * 3) % WORDS.length]).join(" ")}</p>`
const chapterOf = (chapter, count) => Array.from({length: count}, (none, n) => paragraph(chapter, n + 1)).join("\n")

const drawing = (width, height, hue, text) =>
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" width="${width}" height="${height}">` +
    `<rect width="${width}" height="${height}" fill="hsl(${hue},55%,72%)"/><circle cx="${width * 0.72}" cy="${height * 0.24}" r="${width * 0.1}" fill="hsl(${hue + 40},90%,88%)"/>` +
    `<path d="M0 ${height}L${width * 0.3} ${height * 0.5}L${width * 0.55} ${height * 0.8}L${width * 0.75} ${height * 0.6}L${width} ${height}Z" fill="hsl(${hue + 130},35%,34%)"/>` +
    `<text x="${width * 0.06}" y="${height * 0.12}" font-family="sans-serif" font-size="${width * 0.07}" fill="#222">${text}</text></svg>`

const CSS = `@import "more.css";
body { margin: 5%; font-family: "Lane Serif", Georgia, serif; line-height: 1.45; }
h1 { font-size: 1.6em; margin: 1.5em 0 1em; text-align: center; page-break-before: always; }
p { margin: 0; text-indent: 1.4em; font-size: 12pt; } h1 + p { text-indent: 0; }
figure { margin: 1.5em 0; text-align: center; }`

function textBook() {
    const chapters = [
        ["one", "The Lane", 14],
        ["two", "The Water", 40],
        ["three", "The Long Way", 900],
        ["four", "The Gate", 10]
    ]
    const files = {
        "OEBPS/book.css": CSS,
        "OEBPS/more.css": "sup { font-size: .7em; line-height: 0; } .aside { border-inline-start: 3px solid #999; padding-inline-start: 1em; }",
        "OEBPS/map.svg": drawing(800, 500, 200, "The lane and the water"),
        "OEBPS/title.xhtml": page("Title", `<h1>The Lane</h1><p style="text-align:center;text-indent:0">A made-up book of the gallery</p>`),
        "OEBPS/notes.xhtml": page("Notes", `<h1>Notes</h1><div id="note2"><p>2. The second bridge was built after the flood, of the stones of the first.</p></div>`)
    }
    chapters.forEach(([id, title, count], n) => {
        let text = chapterOf(n + 1, count)
        if (id === "one")
            text =
                `<p id="p0">There is a map in this chapter, and a word with a note<a epub:type="noteref" href="#note1"><sup>1</sup></a>. The way goes on in <a id="on" href="two.xhtml#p20">the twentieth paragraph of the next chapter</a>, ` +
                `and there is more of it <a id="out" href="https://example.com/lane?from=book">on a page of another site</a>.</p>\n${text}` +
                `<figure><img src="map.svg" alt="A map of the lane and the water"/><figcaption>The lane and the water</figcaption></figure>` +
                `<aside epub:type="footnote" id="note1"><p>1. A note at the end of the chapter, which the reader shows where it is asked for.</p></aside>`
        if (id === "two") text = text.replace("<p id=\"p3\">", `<p id="p3">The bridge<a epub:type="noteref" href="notes.xhtml#note2"><sup>2</sup></a> is older than the house. `)
        files[`OEBPS/${id}.xhtml`] = page(title, `<h1 id="top">${title}</h1>\n${text}`)
    })
    return {
        files,
        title: "The Lane",
        language: "en",
        items: ["title", ...chapters.map(([id]) => id)].map(id => ({id, href: `${id}.xhtml`})),
        beside: [{id: "notes", href: "notes.xhtml"}],
        others: [["css", "book.css", "text/css"], ["more", "more.css", "text/css"], ["map", "map.svg", "image/svg+xml"]],
        contents: chapters.map(([id, title]) => [title, `${id}.xhtml`, id === "two" ? [["As far as the bridge", "two.xhtml#p20"]] : []]),
        pages: [["1", "one.xhtml"], ["2", "one.xhtml#p8"], ["3", "two.xhtml"], ["4", "two.xhtml#p20"]]
    }
}

function pictureBook() {
    const files = {"OEBPS/book.css": "body { margin: 0; } img { width: 600px; height: 800px; display: block; } p { position: absolute; left: 40px; bottom: 30px; margin: 0; font: 22px sans-serif; }"}
    const items = [], others = [["css", "book.css", "text/css"]]
    for (let n = 1; n <= 9; n++) {
        files[`OEBPS/p${n}.svg`] = drawing(600, 800, n * 40, n === 1 ? "Four Seasons" : `Picture ${n}`)
        files[`OEBPS/p${n}.xhtml`] = page(`Page ${n}`, `<img src="p${n}.svg" alt="Hills, picture ${n}"/><p>What is on page ${n}</p>`, {head: '<meta name="viewport" content="width=600, height=800"/>'})
        items.push({id: `p${n}`, href: `p${n}.xhtml`})
        others.push([`i${n}`, `p${n}.svg`, "image/svg+xml"])
    }
    return {files, title: "Four Seasons", language: "en", items, beside: [], others, isFixed: true, contents: items.slice(0, 4).map((item, n) => [`Picture ${n * 2 + 1}`, `p${n * 2 + 1}.xhtml`, []]), pages: []}
}

function rightBook() {
    const many = (text, count) => Array.from({length: count}, (none, n) => `<p id="p${n + 1}">${Array(5).fill(text).join(" ")}</p>`).join("\n")
    const files = {
        "OEBPS/book.css": "body { margin: 0; line-height: 1.8; } p { margin: 0 0 1em; }",
        "OEBPS/up.css": "html { writing-mode: vertical-rl; -epub-writing-mode: vertical-rl; } body { margin: 0; line-height: 1.9; } p { margin: 0; text-indent: 1em; }",
        "OEBPS/japanese.xhtml": page("日本語", `<h1>小道</h1>${many("家の裏の小道は水辺まで続いている。だれも長いあいだ石垣を直していない。", 24)}`, {attributes: 'xml:lang="ja"', style: "up.css"}),
        "OEBPS/arabic.xhtml": page("العربية", `<h1>الدرب</h1>${many("يمتد الدرب خلف البيت نزولا إلى الماء، ولم يصلح أحد جداره منذ سنين.", 24)}`, {attributes: 'xml:lang="ar" dir="rtl"'}),
        "OEBPS/hebrew.xhtml": page("עברית", `<h1>השביל</h1>${many("השביל שמאחורי הבית יורד אל המים, ואיש לא תיקן את החומה שלו שנים.", 24)}`, {attributes: 'xml:lang="he" dir="rtl"'})
    }
    const items = ["japanese", "arabic", "hebrew"].map(id => ({id, href: `${id}.xhtml`}))
    return {files, title: "小道", language: "ja", items, beside: [], others: [["css", "book.css", "text/css"], ["up", "up.css", "text/css"]], isRight: true, contents: [["日本語", "japanese.xhtml", []], ["العربية", "arabic.xhtml", []], ["עברית", "hebrew.xhtml", []]], pages: []}
}

function filesOf(book) {
    const line = ([label, href, under]) => `<li><a href="${href}">${label}</a>${under && under.length ? `<ol>${under.map(line).join("")}</ol>` : ""}</li>`
    const nav = page("Contents", `<nav epub:type="toc"><ol>${book.contents.map(line).join("")}</ol></nav>` + (book.pages.length ? `<nav epub:type="page-list"><ol>${book.pages.map(line).join("")}</ol></nav>` : ""))
    const item = ({id, href}, more = "") => `<item id="${id}" href="${href}" media-type="application/xhtml+xml"${more}/>`
    const opf =
        `<?xml version="1.0" encoding="UTF-8"?>\n<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">` +
        `<dc:identifier id="id">urn:moqui:gallery:${book.title}</dc:identifier><dc:title>${book.title}</dc:title><dc:creator>Carol Jones</dc:creator><dc:language>${book.language}</dc:language>` +
        `<meta property="dcterms:modified">2026-12-29T00:00:00Z</meta>${book.isFixed ? '<meta property="rendition:layout">pre-paginated</meta><meta property="rendition:spread">landscape</meta>' : ""}</metadata>` +
        `<manifest>${item({id: "nav", href: "nav.xhtml"}, ' properties="nav"')}${[...book.items, ...book.beside].map(one => item(one)).join("")}${book.others.map(([id, href, type]) => `<item id="${id}" href="${href}" media-type="${type}"/>`).join("")}</manifest>` +
        `<spine${book.isRight ? ' page-progression-direction="rtl"' : ""}>${book.items.map(({id}) => `<itemref idref="${id}"/>`).join("")}${book.beside.map(({id}) => `<itemref idref="${id}" linear="no"/>`).join("")}</spine></package>`
    return {
        mimetype: "application/epub+zip",
        "META-INF/container.xml": '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
        "OEBPS/book.opf": opf,
        "OEBPS/nav.xhtml": nav,
        ...book.files
    }
}

/** The location of a made book, by its kind alone: nothing of a request is ever in it but one of KINDS. */
function locationOf(kind) {
    const name = KINDS.includes(kind) ? kind : KINDS[0]
    const target = `runtime://tmp/gallery-book-${VERSION}-${name}.epub`
    if (ec.resource.getLocationReference(target).getExists()) return target
    const files = filesOf({text: textBook, pictures: pictureBook, right: rightBook}[name]())
    const parts = `runtime://tmp/gallery-book-parts-${StringUtilities.getRandomString(12)}`
    const entries = Object.entries(files).map(([path, text], n) => {
        const location = `${parts}/${n}`
        ec.resource.getLocationReference(location).putText(text)
        return {path, location, stored: path === "mimetype"}
    })
    try {
        ec.resource.writeZip(target, entries)
    } finally {
        entries.forEach(({location}) => ec.resource.getLocationReference(location).delete())
        ec.resource.getLocationReference(parts).delete()
    }
    return target
}

;({locationOf, WORDS})
