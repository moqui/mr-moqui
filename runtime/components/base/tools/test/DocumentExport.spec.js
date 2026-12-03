// Data document export (screen/Tools/Data/Export.xml): DocumentExport.json, which report screens of other components
// transition-include, sends one document to the browser and never writes a file on the server; writing files is
// exportDocuments, a Tools action only, to a name under runtime/export (plans/archive/Sealed-Secrets.md §3.7).
// Run: ./moq test tools --spec DocumentExport
const fileName = "DocumentExportSpec.json"
const location = "runtime://export/" + fileName
const outside = "runtime://tmp/" + fileName
const exists = (where) => !!ec.resource.getLocationReference(where)?.getExists()
const written = () => exists(location)
const remove = () => {
    for (const where of [location, outside]) if (exists(where)) ec.resource.getLocationReference(where).delete()
}
const exportDocuments = (parameters) =>
    ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml").render("Data/Export/exportDocuments", parameters, "post")

spec({
    setupSpec() {
        login("john.doe")
    },
    cleanup() { remove() },
})

feature("an included DocumentExport.json does not write to a file; Tools' exportDocuments does", {
    expect() {
        const dataDocumentId = ec.entity.find("moqui.entity.document.DataDocument").disableAuthz().list()[0].dataDocumentId
        const path = fileName
        remove()
        // as a report screen could post it: through Documents' ViewDataDocument, which includes the transition
        const included = ec.screen.makeTest().rootScreen("component://tools/screen/Tools.xml")
            .render("Data/Documents/Edit/ViewDataDocument/DocumentExport.json", { dataDocumentIds: dataDocumentId, output: "file", path },
                "post")
        const includedWrote = written()
        ec.message.clearErrors()
        exportDocuments({ dataDocumentIds: dataDocumentId, output: "file", path })
        included.errorMessages.join(" ").includes("No Data Document specified")
        !includedWrote
        written()
    },
})

feature("exportDocuments writes only to a name under runtime/export: an absolute path or one leaving it is refused", {
    expect() {
        const dataDocumentId = ec.entity.find("moqui.entity.document.DataDocument").disableAuthz().list()[0].dataDocumentId
        remove()
        const absolute = exportDocuments({ dataDocumentIds: dataDocumentId, output: "file",
            path: ec.factory.getRuntimePath() + "/tmp/" + fileName })
        ec.message.clearErrors()
        const up = exportDocuments({ dataDocumentIds: dataDocumentId, output: "file", path: "../tmp/" + fileName })
        ec.message.clearErrors()
        absolute.errorMessages.join(" ").includes("a name under runtime/export")
        up.errorMessages.join(" ").includes("a name under runtime/export")
        !exists(outside)
        !written()
    },
})
