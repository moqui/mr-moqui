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
            for (const path of ["prices.csv", "terms.rtf", "long.txt"]) if (file(path).exists) file(path).delete()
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
        smaller.kind == "none" && smaller.text == null
        indexed.extractedCount == 1
        found.result.parts[0].text == "Net 30 days"
    }
})

feature("Files streams a text preview without losing indentation or splitting Unicode characters", {
    when() { return system(() => get("FileServices.get#Preview", {driveId, path: "long.txt"})) },
    then({kind, text}) {
        kind == "text"
        text == "  a\r\n" + "📝".repeat(3995)
    }
})
