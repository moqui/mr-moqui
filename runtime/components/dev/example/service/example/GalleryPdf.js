// The PDF of /qapps/gallery/Book, made here: a cover and a list of contents with the numbers i and ii, ten pages with headings that are tagged, an
// outline, links in it and out of it, one page that lies across, and one that is a picture without words. It is plain ASCII, with the fonts
// that every reader of a PDF has. VERSION changes with what is written here.
const VERSION = "1"
const {WORDS} = ec.resource.script("component://example/service/example/GalleryBook.js")
const TALL = [595, 842], ACROSS = [842, 595]
const CHAPTERS = [["The Lane", 1], ["The Water", 4], ["The Long Way", 7], ["The Gate", 10]]
const COUNT = 10

const quoted = text => `(${text.replace(/([\\()])/g, "\\$1")})`
// lines of so many letters, as no font is measured here
const linesOf = (text, most) =>
    text.split(" ").reduce((lines, word) => {
        const last = lines.length - 1
        if (last >= 0 && lines[last].length + word.length < most) lines[last] += ` ${word}`
        else lines.push(word)
        return lines
    }, [])
const paragraphs = n => Array.from({length: 7}, (none, i) => Array.from({length: 4}, (no, k) => WORDS[(n * 3 + i * 5 + k * 3) % WORDS.length]).join(" "))

// The document as text: objects by number, then where each is
function write(objects, root, info) {
    let out = "%PDF-1.7\n"
    const places = objects.map((body, n) => {
        const at = out.length
        out += `${n + 1} 0 obj\n${body}\nendobj\n`
        return at
    })
    const start = out.length
    out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${places.map(at => `${String(at).padStart(10, "0")} 00000 n \n`).join("")}`
    return `${out}trailer\n<< /Size ${objects.length + 1} /Root ${root} 0 R /Info ${info} 0 R >>\nstartxref\n${start}\n%%EOF\n`
}

function make() {
    const objects = []
    const add = body => objects.push(body)
    const reserve = () => add("")
    const stream = text => add(`<< /Length ${text.length} >>\nstream\n${text}\nendstream`)
    const [catalog, info, tree, structure, serif, sans] = [reserve(), reserve(), reserve(), reserve(), 0, 0].map((id, n) =>
        n === 4 ? add("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>") : n === 5 ? add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>") : id
    )
    const total = COUNT + 2
    const pages = Array.from({length: total}, reserve)
    const pageOf = n => pages[n + 1] // of the pages with numbers, from 1
    const line = (font, size, x, y, text) => `BT /${font} ${size} Tf ${x} ${y} Td ${quoted(text)} Tj ET`
    const link = (rect, more) => add(`<< /Type /Annot /Subtype /Link /Rect [${rect.join(" ")}] /Border [0 0 0] ${more} >>`)
    const parts = [], parents = []
    const put = (n, [width, height], content, links = [], tags = []) => {
        const body = stream(content)
        const own = tags.map((tag, id) => add(`<< /Type /StructElem /S /${tag} /P ${structure} 0 R /Pg ${pages[n]} 0 R /K ${id} >>`))
        if (own.length) parents.push(`${n} [${own.map(id => `${id} 0 R`).join(" ")}]`)
        parts.push(...own)
        objects[pages[n] - 1] =
            `<< /Type /Page /Parent ${tree} 0 R /MediaBox [0 0 ${width} ${height}] /Contents ${body} 0 R /Resources << /Font << /F1 ${serif} 0 R /F2 ${sans} 0 R >> >>` +
            `${own.length ? ` /StructParents ${n}` : ""}${links.length ? ` /Annots [${links.map(id => `${id} 0 R`).join(" ")}]` : ""} >>`
    }
    put(0, TALL, `0.80 0.88 0.95 rg 0 0 595 842 re f 0.24 0.36 0.45 rg 0 0 m 180 330 l 330 150 l 450 260 l 595 0 l f 0 g ${line("F2", 34, 70, 660, "The Lane")} ${line("F1", 16, 70, 625, "A made-up PDF of the gallery")}`)
    put(
        1,
        TALL,
        [line("F2", 20, 70, 740, "Contents"), ...CHAPTERS.map(([title, page], n) => line("F1", 13, 70, 700 - n * 26, `${title}, page ${page}`))].join("\n"),
        CHAPTERS.map(([, page], n) => link([66, 694 - n * 26, 300, 714 - n * 26], `/Dest [${pageOf(page)} 0 R /XYZ 0 800 null]`))
    )
    for (let n = 1; n <= COUNT; n++) {
        const size = n === 5 ? ACROSS : TALL, [width, height] = size
        if (n === 6) {
            put(n + 1, size, "0.93 0.86 0.70 rg 60 160 475 560 re f 0.45 0.55 0.35 rg 60 160 m 220 480 l 330 300 l 430 420 l 535 160 l f 0.85 0.45 0.25 rg 380 560 70 70 re f")
            continue
        }
        const chapter = CHAPTERS.find(([, page]) => page === n)
        const out = [], tags = []
        const tagged = (tag, text) => {
            out.push(`/${tag} << /MCID ${tags.length} >> BDC ${text} EMC`)
            tags.push(tag)
        }
        let y = height - 80
        if (chapter) {
            tagged("H1", line("F2", 22, 70, y, chapter[0]))
            y -= 44
        }
        const links = []
        if (n === 1) {
            tagged("P", line("F1", 12, 70, y, "There is more of it on a page of another site, and the way goes on by the water."))
            links.push(link([68, y - 4, 300, y + 12], "/A << /S /URI /URI (https://example.com/lane?from=pdf) >>"), link([302, y - 4, 520, y + 12], `/Dest [${pageOf(4)} 0 R /XYZ 0 800 null]`))
            y -= 30
        }
        paragraphs(n).forEach(text => {
            const lines = linesOf(text, Math.floor((width - 140) / 5.4))
            if (y - lines.length * 16 < 70) return
            tagged("P", lines.map((words, k) => line("F1", 12, 70, y - k * 16, words)).join("\n"))
            y -= lines.length * 16 + 12
        })
        out.push(`/Artifact BMC ${line("F1", 10, width / 2 - 4, 40, String(n))} EMC`)
        put(n + 1, size, out.join("\n"), links, tags)
    }
    const outline = reserve(), lines = CHAPTERS.map(reserve)
    CHAPTERS.forEach(([title, page], n) => {
        const beside = `${n ? `/Prev ${lines[n - 1]} 0 R ` : ""}${n < lines.length - 1 ? `/Next ${lines[n + 1]} 0 R ` : ""}`
        objects[lines[n] - 1] = `<< /Title ${quoted(title)} /Parent ${outline} 0 R ${beside}/Dest [${pageOf(page)} 0 R /XYZ 0 800 null] >>`
    })
    objects[outline - 1] = `<< /Type /Outlines /First ${lines[0]} 0 R /Last ${lines[lines.length - 1]} 0 R /Count ${lines.length} >>`
    objects[structure - 1] = `<< /Type /StructTreeRoot /K [${parts.map(id => `${id} 0 R`).join(" ")}] /ParentTree << /Nums [${parents.join(" ")}] >> /ParentTreeNextKey ${total} >>`
    objects[tree - 1] = `<< /Type /Pages /Count ${total} /Kids [${pages.map(id => `${id} 0 R`).join(" ")}] >>`
    objects[info - 1] = "<< /Title (The Lane, as a PDF) /Author (Carol Jones) >>"
    objects[catalog - 1] =
        `<< /Type /Catalog /Pages ${tree} 0 R /Outlines ${outline} 0 R /Lang (en) /MarkInfo << /Marked true >> /StructTreeRoot ${structure} 0 R ` +
        "/PageLabels << /Nums [0 << /S /r >> 2 << /S /D >>] >> >>"
    return write(objects, catalog, info)
}

/** The location of the made PDF, with the tag and the size that name its content. */
function fileOf() {
    const location = `runtime://tmp/gallery-book-${VERSION}.pdf`
    const file = () => ec.resource.getLocationReference(location)
    if (!file().getExists()) file().putText(make())
    // of a reference made after the writing, which knows the size
    return {location, tag: `gallery-pdf-${VERSION}`, size: file().getSize()}
}

;({fileOf})
