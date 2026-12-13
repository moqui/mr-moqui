// System › Resources › Trash (tools/screen/System/Resource/Trash.xml): the root trash's items with Restore and Delete
// forever, and Empty trash, over org.moqui.resource.TrashServices (whose rules are in framework's ResourceTrash spec).
// Run: ./moq test tools --spec SystemTrash
const T = "org.moqui.resource.TrashServices."
const LOCATION = "dbresource://spec/systemTrash/plan.md"
const screen = () => ec.screen.makeTest().rootScreen("component://tools/screen/System.xml")
const items = () => Array.from(ec.service.sync().name(T + "list#Items").disableAuthz().call().trashList || [])

spec({
    setupSpec() { login("john.doe") },
    cleanupSpec() {
        ec.service.sync().name(T + "empty#Trash").disableAuthz().call()
        ec.message.clearAll()
    },
})

feature("the trash lists what was deleted with its actions, and Empty trash deletes it all for good", {
    when() {
        const wasDisabled = ec.artifactExecution.disableAuthz()
        try {
            ec.resource.getLocationReference(LOCATION).putText("plan")
            ec.service.sync().name(T + "trash#Location").parameter("location", LOCATION).call()
        } finally {
            if (!wasDisabled) ec.artifactExecution.enableAuthz()
        }
        const shown = screen().render("Resource/Trash", {}, "get")
        ec.message.clearAll()
        screen().render("Resource/Trash/emptyTrash", {}, "post")
        ec.message.clearAll()
        return {shown, left: items().length}
    },
    then({shown, left}) {
        shown.errorMessages.length == 0
        shown.output.includes("plan.md") && shown.output.includes(LOCATION)
        shown.output.includes("Empty trash") && shown.output.includes("Delete forever") && shown.output.includes("Restore")
        left == 0
    },
})
