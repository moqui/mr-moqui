// Data document export (screen/Tools/Data/Export.xml): DocumentExport.json, which report screens of other components
// transition-include, sends one document to the browser and never writes a file on the server; writing files is
// exportDocuments, a Tools action only, to a name under runtime/export (plans/archive/Sealed-Secrets.md §3.7).
// Run: ./moq test tools --spec DocumentExport
const fileName = "DocumentExportSpec.json"
const location = "runtime://export/" + fileName
const outside = "runtime://tmp/" + fileName
const RESTRICTED = "SPEC_DOC_RESTRICTED"
const PLAIN = "SPEC_DOC_PLAIN"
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
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        try {
            for (const entityName of ["moqui.entity.document.DataDocumentField", "moqui.entity.document.DataDocument"])
                ec.entity.find(entityName).condition("dataDocumentId", "in", [RESTRICTED, PLAIN]).deleteAll()
            ec.entity.find("moqui.security.UserAccount").condition("userId", "SPEC_DOC_USER").deleteAll()
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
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

// SEC-TLS-245: a document of an entity the generic tools leave out is exported as a full backup is, by a holder of
// ADMIN_BACKUP_DOWNLOAD (john.doe); without it any other document is
feature("a data document that lists a restricted entity is exported only with ADMIN_BACKUP_DOWNLOAD", {
    when() {
        const make = (entityName, fields) => {
            const row = ec.entity.makeValue(entityName)
            row.setFields(fields, true, null, null)
            row.create()
        }
        ec.artifactExecution.disableAuthz()
        try {
            for (const [dataDocumentId, fieldPath] of [[RESTRICTED, "groups:userGroupId"], [PLAIN, "username"]]) {
                make("moqui.entity.document.DataDocument", {dataDocumentId, documentName: dataDocumentId, primaryEntityName: "moqui.security.UserAccount"})
                make("moqui.entity.document.DataDocumentField", {dataDocumentId, fieldSeqId: "01", fieldPath})
            }
            make("moqui.security.UserAccount", {userId: "SPEC_DOC_USER", username: "spec.doc.user", userFullName: "Spec document user"})
        } finally {
            ec.artifactExecution.enableAuthz()
        }
        const problems = () => {
            const {exportProblem} = ec.resource.script("component://framework/service/org/moqui/impl/DataDocumentChange.js")
            return [RESTRICTED, PLAIN].map(id => exportProblem(id))
        }
        const holder = problems()
        ec.user.internalLoginUser("spec.doc.user")
        const other = problems()
        login("john.doe")
        exportDocuments({dataDocumentIds: RESTRICTED, output: "file", path: fileName})
        return {holder, other}
    },
    then({holder, other}) {
        holder.every(problem => problem == null)
        other[0].includes("UserGroupMember") && other[0].includes("ADMIN_BACKUP_DOWNLOAD")
        other[1] == null
        written()
    },
})
