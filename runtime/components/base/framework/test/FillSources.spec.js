// A person's details for a form of a web page (org.moqui.ui.ShellServices get#FillRecords over the fill-source hook,
// plans/archive/Autofill-Tools.md §3.8; the desktop's "Fill from a contact" through /rest/s1/moqui/fill/sources): the user's own
// first, from their account, then what the providers of the apps the user may open find; one record by its id. The
// example gallery's provider answers a holder of its app (the ADMIN group) and nobody else: to another user its contact
// is neither found nor answered by id. Skipped when the example component is not loaded.
// Run: ./moq test framework --spec FillSources
const OTHER = "SPFILLOTHER"
const exampleInstalled = ec.resource.getLocationReference("component://example/screen/Gallery.xml").getExists()

// as the REST route calls it: the path is open to every user (MOQUI_API_FILL), and call#Providers checks the user's apps
function records(parameters) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        const out = ec.service.sync().name("org.moqui.ui.ShellServices.get#FillRecords").parameters(parameters).call() || {}
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        ec.message.clearErrors()
        return {list: Array.from(out.recordList || []), failed: Array.from(out.failedParts || []), error}
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        if (ec.entity.find("moqui.security.UserAccount").condition("userId", OTHER).one() == null) {
            const other = ec.entity.makeValue("moqui.security.UserAccount")
            other.setFields(
                {userId: OTHER, username: "spec.fill.other", userFullName: "Fill Other", emailAddress: "fill.other@spec.example"},
                true,
                null,
                null
            )
            other.create()
        }
        ec.artifactExecution.enableAuthz()
    },
    cleanup() {
        ec.user.internalLoginUser("john.doe")
    }
})

feature("a holder of the gallery finds its contact after their own details, and gets it by its id", {
    when() {
        if (!exampleInstalled) return {skip: true}
        ec.user.internalLoginUser("john.doe")
        const account = ec.user.userAccount
        const found = records({text: "gallery"})
        const one = records({partyId: "GALLERY_CONTACT"})
        const own = records({ownOnly: true})
        return {skip: false, name: account.userFullName, found, one, own}
    },
    then({skip, name, found, one, own}) {
        skip || found.error == ""
        skip || found.list[0].isSelf == true
        skip || found.list[0].fullName == name
        skip || found.list.filter(record => record.isSelf).length == 1
        skip ||
            found.list.some(
                record =>
                    record.partyId == "GALLERY_CONTACT" &&
                    record.sourceId == "gallery.fillSource" &&
                    record.email == "contact@gallery.example" &&
                    record.isSelf == false
            )
        skip || one.list.length == 1
        skip || one.list[0].address1 == "1 Gallery Row"
        skip || one.list[0].countryCode == "US"
        skip || own.list.length == 1
        skip || own.list[0].isSelf == true
    }
})

feature("a user who may not open the gallery gets their own details alone: its contact is neither found nor answered by id", {
    when() {
        if (!exampleInstalled) return {skip: true}
        ec.user.internalLoginUser("spec.fill.other")
        const found = records({text: "gallery"})
        const one = records({partyId: "GALLERY_CONTACT"})
        return {skip: false, found, one}
    },
    then({skip, found, one}) {
        skip || found.error == ""
        skip || found.list.length == 1
        skip || found.list[0].isSelf == true
        skip || found.list[0].fullName == "Fill Other"
        skip || found.list[0].email == "fill.other@spec.example"
        skip || one.list.length == 0
    }
})
