// The screens' help (data/BasicCommsScreenDocumentData.xml): every row names a BasicComms screen and a document of
// docs/screen that exist, with a title, and a screen's screenDoc sends its document as HTML. No screen render: the rows
// and the transition only.
// Run: ./moq test basic-comms --spec BasicCommsScreenDocuments
const webroot = "component://webroot/screen/webroot.xml"

spec({
    setupSpec() {
        login("john.doe")
    }
})

feature("every help row of basic-comms names a screen and a document that exist, and the Inbox sends its document", {
    when() {
        const wasDisabled = ec.artifactExecution.disableAuthz()
        let rows
        try {
            rows = ec.entity.find("moqui.screen.ScreenDocument").condition("screenLocation", "like", "component://basic-comms/%").list()
        } finally {
            if (!wasDisabled) ec.artifactExecution.enableAuthz()
        }
        const exists = (location) => ec.resource.getLocationReference(location).exists
        const inbox = Array.from(rows).find((row) => row.screenLocation.endsWith("/BasicComms/Inbox.xml"))
        const str = ec.screen.makeTest().rootScreen(webroot)
            .render("apps/BasicComms/Inbox/screenDoc", {docIndex: String(inbox ? inbox.docIndex : "")}, null)
        ec.message.clearErrors()
        return {count: rows.size(), doc: {status: str.status, output: String(str.output || "")},
            bad: Array.from(rows).filter((row) => !row.docTitle || !exists(row.screenLocation) || !exists(row.docLocation))
                .map((row) => `${row.screenLocation} ${row.docIndex} ${row.docLocation}`)}
    },
    then({count, bad, doc}) {
        count >= 9
        bad.length == 0
        doc.status == 200
        doc.output.includes("<h2")
    },
})
