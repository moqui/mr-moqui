// A screen's guard refuses its data endpoints too (plans/archive/MR-Upgrade-Framework.md, Always-actions errors): Data › Browse ›
// AutoFind's actions refuse an entity the generic tools may not read (isRestrictedGenericEntity), and its list's rows
// (`AutoFind/actions/ListEntityValue`, whose form-list has a find of its own) are refused with them, before the form is
// made; System › LLM's
// always-actions refuse a user without AgentAdmin, and Agent Detail's getGroupList, a transition whose actions run
// after that refusal, answers no user groups.
// Run: ./moq test tools --spec AlwaysActionsRefusals
const USER_ID = "SPEC_AAR_NOADMIN", USERNAME = "spec.aar.noadmin"

function render(root, path, parameters) {
    const result = ec.screen.makeTest().rootScreen(root).renderMode("html").render(path, parameters, null)
    const errors = Array.from(result.errorMessages || []).join(" | ") + (ec.message.hasError() ? ec.message.getErrorsString() : "")
    ec.message.clearErrors()
    return {status: result.status, errors, output: String(result.output || "")}
}

spec({
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserAccount").condition("userId", USER_ID).deleteAll()
        const account = ec.entity.makeValue("moqui.security.UserAccount")
        account.setFields({userId: USER_ID, username: USERNAME, userFullName: "Spec no AgentAdmin"}, true, null, null)
        account.create()
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        ec.entity.find("moqui.security.UserAccount").condition("userId", USER_ID).deleteAll()
        ec.artifactExecution.enableAuthz()
    },
})

feature("AutoFind's list rows of an entity the tools may not read are refused", {
    when() {
        return render("component://tools/screen/Tools.xml", "Data/Browse/AutoFind/actions/ListEntityValue",
            {aen: "moqui.security.UserGroupPermission"})
    },
    then({errors, output}) {
        (output + errors).includes("is not available through this tool")
        !output.includes("userPermissionId")
    }
})

feature("getGroupList answers no user groups to a user the System › LLM screens refuse", {
    when() {
        ec.user.internalLoginUser(USERNAME)
        // the screens' artifact authorization aside: the always-actions' AgentAdmin check is what decides
        ec.artifactExecution.disableAuthz()
        try {
            return render("component://tools/screen/System.xml", "Llm/Agents/AgentDetail/getGroupList", {term: ""})
        } finally {
            ec.artifactExecution.enableAuthz()
            login("john.doe")
        }
    },
    then({errors, output}) {
        errors.includes("AgentAdmin")
        !output.includes("ADMIN")
    }
})
