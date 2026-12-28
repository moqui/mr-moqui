// The same caller and saved file through the document, preview and text cache APIs.
const driveId = "SPEC_READING"
const root = "dbresource://drive/spec/" + driveId
const file = path => ec.resource.getLocationReference(root + "/" + path)
const get = (operation, params) => ec.service.sync().name("org.moqui.resource." + operation).parameters(params).call()
const source = {kind: "drive", driveId, path: "prices.csv"}
const read = params => get("DocumentServices.read#Document", {source, ...params})
function system(run) {
    const off = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!off) ec.artifactExecution.enableAuthz() }
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        system(() => {
            const row = ec.entity.makeValue("moqui.resource.ResourceDrive")
            row.setFields({driveId, driveName: "Reader", driveKindEnumId: "RdkShared", rootLocation: root,
                ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp}, true, null, null)
            row.create()
            file("prices.csv").putText("item,price\nA17,11.50\n")
            file("long.txt").putText("  a\r\n" + "📝".repeat(4100))
            file("terms.rtf").putText("{\\rtf1\\ansi Net 30 days}")
        })
    },
    setup() { ec.user.internalLoginUser("john.doe"); ec.artifactExecution.enableAuthz() },
    cleanupSpec() {
        system(() => {
            for (const path of ["prices.csv", "terms.rtf", "long.txt", "made/picture.png"]) if (file(path).exists) file(path).delete()
            // Files preview records an open. The linked reader must leave no such marker.
            ec.entity.find("moqui.resource.ResourceRecent").condition("driveId", driveId).deleteAll()
            ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).deleteAll()
        })
    }
})

feature("a bounded continuation is tied to the source version and original range", {
    when() {
        const info = get("DocumentServices.get#DocumentInfo", {source}).result
        const first = read({limit: 1}).result
        const next = read({limit: 1, version: info.version, cursor: first.nextCursor}).result
        const bad = read({range: {rows: [1, 1]}, cursor: first.nextCursor})
        const hits = get("DocumentServices.search#Document", {source, query: "a17"}).result
        const small = withConf("resource-facade/document-reader@max-bytes", "8", () => read({}))
        system(() => file(source.path).putText("item,price\nA17,12.50\n"))
        const changed = read({version: first.version, limit: 1, cursor: first.nextCursor})
        const recent = system(() => ec.entity.find("moqui.resource.ResourceRecent").condition({driveId, path: source.path}).count())
        return {info, first, next, bad, hits, small, changed, recent}
    },
    then({info, first, next, bad, hits, small, changed, recent}) {
        recent == 0
        info.format == "csv"
        first.parts[0].rows[0][0] == "item"
        !first.coverage.complete
        next.parts[0].rows[0][1] == "11.50"
        next.coverage.complete
        hits.parts[0].at.rows[0] == 2
        bad.reasonCode == "invalidCursor"
        small.reasonCode == "limit"
        changed.reasonCode == "changed"
    }
})

feature("Files previews RTF text and the asynchronous extraction uses its own cached view", {
    when() {
        const path = "terms.rtf"
        const preview = system(() => get("FileServices.get#Preview", {driveId, path}))
        const smaller = withConf("resource-facade/document-reader@max-bytes", "8",
            () => system(() => get("FileServices.get#Preview", {driveId, path})))
        const indexed = system(() => get("FileServices.extract#DriveFileText", {driveId, pathList: [path]}))
        const found = read({source: {...source, path}})
        return {preview, smaller, indexed, found}
    },
    then({preview, smaller, indexed, found}) {
        preview.kind == "text"
        preview.text == "Net 30 days"
        smaller.kind == "none" && smaller.text == null && smaller.reasonCode == "limit"
        !preview.reasonCode
        indexed.extractedCount == 1
        found.result.parts[0].text == "Net 30 days"
    }
})

feature("a file is made the Markdown of a page, its pictures as streams, and one that cannot be says why", {
    when() {
        const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
        const html = `<h1>Terms</h1><p>Net 30</p><img alt="Seal" src="data:image/png;base64,${png}"><a href="#x">note</a>`
        // as the import that calls it has the right to
        const convert = params => system(() => get("DocumentServices.convert#Document", params))
        const made = convert({fileName: "terms.html", content: uploadedFile("terms.html", html, "text/html")})
        const image = made.imageList[0]
        const target = file("made/" + image.filename)
        system(() => target.putStream(image.content))
        const kept = system(() => StringUtilities.base64Encode(target.openStream().readAllBytes()))
        const again = convert({fileName: "terms.html", content: image.content})
        const text = convert({fileName: "prices.txt", location: file("prices.csv").location})
        return {
            made, image, kept, again, text,
            scanned: system(() => get("MalwareServices.scan#File", {content: image.content, fileName: image.filename})),
            old: convert({fileName: "terms.doc", location: file("terms.rtf").location}),
            none: convert({fileName: "none.md", location: root + "/none.md"}),
            small: withConf("resource-facade/document-reader@max-bytes", "8", () => convert({fileName: "a.md", location: file("prices.csv").location})),
            png
        }
    },
    then({made, image, kept, again, text, scanned, old, none, small, png}) {
        made.title == "Terms" && made.format == "html" && !made.reasonCode
        made.sectionList.length == 1 && made.sectionList[0].title == "Terms"
        made.sectionList[0].markdown == "# Terms\n\nNet 30\n\n![Seal](_attachments/picture.png)note\n"
        made.sectionList[0].filenameList[0] == "picture.png"
        made.noteList.length == 1 && made.noteList[0].endsWith(": 1")
        image.contentType == "image/png" && image.size == 70
        kept == png
        again.reasonCode == "unsupportedFormat"
        text.title == "prices" && text.sectionList[0].markdown.startsWith("item,price  \n")
        scanned.message == null
        old.reasonCode == "unsupportedFormat" && old.message == "Save it as DOCX or ODT to read or import it here" && !old.sectionList
        none.reasonCode == "unavailable"
        small.reasonCode == "limit"
    }
})

feature("Files streams a text preview without losing indentation or splitting Unicode characters", {
    when() { return system(() => get("FileServices.get#Preview", {driveId, path: "long.txt"})) },
    then({kind, text}) {
        kind == "text"
        text == "  a\r\n" + "📝".repeat(3995)
    }
})
