// A reader of Dev AIDE's view tier (DEV_AIDE_VIEW, with the app's VIEW grant) lists a root's files: a read whose verb is
// not view, find, get or search declares authz-action="view", or its call checks for all actions and a VIEW grant
// refuses it, as the Workspace tree's list did (plans/ui-review-dev-aide-workspace.md DEVW-UI-003). A user with the
// same grant and no Dev AIDE permission is refused by the tier. The Overview offers the reader no Publish, which takes the
// extend tier (HEMP-UI-005): its data says canPublish false, a full-tier user's true. No screen is rendered.
// The root that holds dev-aide is the repository in a checkout and dev-aide itself outside one (a source release), so
// the paths here are what get#Roots says of its component.xml.
// Run: ./moq test dev-aide --spec WorkspaceReader
const call = (name, parameters) => {
    try {
        const out = ec.service.sync().name("org.moqui.devaide.WorkspaceServices." + name).parameters(parameters || {}).call() || {}
        const errors = ec.message.getErrorsString()
        ec.message.clearErrors()
        return {out, errors}
    } catch (error) {
        ec.message.clearErrors()
        return {out: {}, errors: String(error.message)}
    }
}

spec({
    setupSpec() {
        ec.artifactExecution.disableAuthz()
        try {
            const make = (entity, fields) => { const row = ec.entity.makeValue(entity); row.setFields(fields, true, null, null); row.createOrUpdate() }
            const since = new Date(Date.now() - 60000)
            for (const [group, permission] of [["SPEC_WS_READERS", "DEV_AIDE_VIEW"], ["SPEC_WS_OUTSIDERS", null]]) {
                make("moqui.security.UserGroup", {userGroupId: group, description: "Dev AIDE workspace spec"})
                if (permission) make("moqui.security.UserGroupPermission", {userGroupId: group, userPermissionId: permission, fromDate: since})
                ec.resource.script("component://framework/test/GrantFixtures.js").install(() => {
                    make("moqui.security.ArtifactAuthz", {artifactAuthzId: group + "_APP", artifactGroupId: "DEV_AIDE_APP", userGroupId: group,
                        authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"})
                })
            }
            make("moqui.security.UserAccount", {userId: "specWsReader", username: "spec.ws.reader", userFullName: "Spec Workspace Reader"})
            make("moqui.security.UserGroupMember", {userGroupId: "SPEC_WS_READERS", userId: "specWsReader", fromDate: since})
            make("moqui.security.UserAccount", {userId: "specWsOutsider", username: "spec.ws.outsider", userFullName: "Spec Workspace Outsider"})
            make("moqui.security.UserGroupMember", {userGroupId: "SPEC_WS_OUTSIDERS", userId: "specWsOutsider", fromDate: since})
        } finally {
            ec.artifactExecution.enableAuthz()
        }
    },
    cleanupSpec() {
        ec.user.internalLoginUser("john.doe")
    }
})

feature("a reader of the view tier lists a root's files, and a user without the tier is refused", {
    when() {
        ec.user.internalLoginUser("spec.ws.reader")
        const place = call("get#Roots", {file: "component://dev-aide/component.xml"}).out
        const test = {rootId: place.fileRootId, path: place.filePath.replace(/component\.xml$/, "test")}
        const listed = call("list#Directory", test)
        ec.user.internalLoginUser("spec.ws.outsider")
        const refused = call("list#Directory", test)
        return {listed, refused}
    },
    then({listed, refused}) {
        listed.errors == ""
        listed.out.entries.length > 0
        refused.errors.includes("DEV_AIDE_VIEW")
    }
})

feature("the roots say where a file named by its location is, and nothing of one in no root", {
    when() {
        ec.user.internalLoginUser("spec.ws.reader")
        const found = call("get#Roots", {file: "component://dev-aide/component.xml"}).out
        const none = call("get#Roots", {file: "component://no-such-component/a.md"})
        ec.user.internalLoginUser("john.doe")
        const root = found.roots.find(root => root.id === found.fileRootId)
        return {found, none, root}
    },
    then({found, none, root}) {
        root != null
        (root.path + "/" + found.filePath).endsWith("/dev-aide/component.xml")
        none.errors == ""
        none.out.fileRootId == null
    }
})

feature("the Overview offers Publish to the extend tier and up, not to a reader of the view tier", {
    when() {
        const overview = () =>
            ec.screen
                .makeTest()
                .rootScreen("component://dev-aide/screen/DevAide.xml")
                .render("Overview/overview", {}, null).jsonObject || {}
        ec.user.internalLoginUser("spec.ws.reader")
        const reader = overview()
        ec.user.internalLoginUser("john.doe")
        const full = overview()
        return {reader, full}
    },
    then({reader, full}) {
        reader.canPublish === false
        full.canPublish === true
    }
})
