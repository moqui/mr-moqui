// ./moq accept tools --spec AssistDocumentFormats
// Compare the evidence a model can receive. Make a small PDF for the real PDF.js path.
function pdf() {
    const stream = "BT /F1 16 Tf 20 90 Td (A17 12.50) Tj ET\n"
    const objects = [
        "<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 150] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        "<< /Length " + stream.length + " >>\nstream\n" + stream + "endstream"
    ]
    let out = "%PDF-1.4\n"
    let xref = "xref\n0 6\n0000000000 65535 f \n"
    objects.forEach((obj, i) => {
        xref += String(out.length).padStart(10, "0") + " 00000 n \n"
        out += (i + 1) + " 0 obj\n" + obj + "\nendobj\n"
    })
    return out + xref + "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n" + out.length + "\n%%EOF\n"
}

const driveId = "SPEC_FORMATS"
const root = "dbresource://drive/spec/" + driveId
const ref = name => ec.resource.getLocationReference(root + "/" + name)
const documents = {
    "invoice.pdf": pdf(),
    "sheet.tsv": "item\tprice\nA17\t11.50",
    "message.eml": "From: user@example.com\r\nSubject: Order\r\n\r\nA17",
    "transcript.md": "00:00:00 Ann: quote\n00:00:03 Tim: Net 30 days",
    "old.xls": "legacy"
}
const read = (path, range, view) => ec.service.sync().name("org.moqui.resource.DocumentServices.read#Document")
    .parameters({source: {kind: "drive", driveId, path}, range, view}).call()
spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        const row = ec.entity.makeValue("moqui.resource.ResourceDrive")
        row.setFields({driveId, driveName: "Evidence", driveKindEnumId: "RdkShared", rootLocation: root,
            ownerUserId: ec.user.userId, createdDate: ec.user.nowTimestamp}, true, null, null)
        row.create()
        for (const [name, body] of Object.entries(documents)) ref(name).putText(body)
        // ODP content.xml with one slide entitled Terms.
        ref("terms.odp").putBytes(StringUtilities.base64Decode("UEsDBBQAAAAIAPh+lV3BAYYVdgAAANcAAAALAAAAY29udGVudC54bWyzyU9Ly0xOtUrJTy7NTc0r0U3OzysB0nY2UImk/JRKOKegKLUYKJlYkpmfZ2eTUpRYblWQmJ6qAGblJeam2iqFpBblFitBJdOKgGJ2NiWpFSVWBXZ+qSUKxgYKKYmVxTb6UDEbfWSF+nAjgWysduqjOEsfl+sBUEsBAhQDFAAAAAgA+H6VXcEBhhV2AAAA1wAAAAsAAAAAAAAAAAAAAIABAAAAAGNvbnRlbnQueG1sUEsFBgAAAAABAAEAOQAAAJ8AAAAAAA=="))
    },
    setup() { ec.user.internalLoginUser("john.doe"); ec.artifactExecution.enableAuthz() },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        for (const path of [...Object.keys(documents), "terms.odp"]) if (ref(path).exists) ref(path).delete()
        ec.entity.find("moqui.resource.ResourceDrive").condition("driveId", driveId).deleteAll()
    }
})

feature("compare digital page and row then inspect the page image and evidence of terms", {
    when() {
        const page = read("invoice.pdf", {pages: [1, 1]}, "text")
        const picture = read("invoice.pdf", {pages: [1, 1]}, "image")
        const sheet = read("sheet.tsv", {rows: [2, 2]}, "rows")
        const slide = read("terms.odp", {slides: [1, 1]}, "text")
        const mail = read("message.eml", {message: 1}, "text")
        const transcript = read("transcript.md", {timeMs: [3000, 5000]}, "transcript")
        const legacy = read("old.xls", {}, "text")
        return {page, picture, sheet, slide, mail, transcript, legacy}
    },
    then({page, picture, sheet, slide, mail, transcript, legacy}) {
        page.result.parts[0].text.includes("12.50")
        picture.images.length == 1
        sheet.result.parts[0].rows[0][1] == "11.50"
        slide.result.parts[0].text == "Net 30 days"
        mail.result.parts[0].text.includes("A17")
        transcript.result.parts[0].text.includes("Net 30 days")
        legacy.reasonCode == "unsupportedFormat"
    }
})
