// render#ScheduledScreen (service/org/moqui/impl/ScreenServices.xml) renders a schedule that has a user as that user, with
// only what the user may view, although the job runs it with nobody signed in and authorization off: a user who may view
// the screen gets the file, one who may not or cannot sign in gets none, and the run is recorded either way. The subject of
// a user's schedule is the user's text: only its date expression is replaced. Run: ./moq test framework --spec ScheduledScreen
const capture = ec.factory.getTool("MailCapture")
const SCREEN = "apps/system/Security/UserAccount/UserAccountList"
const LIST = "component://tools/screen/System/Security/UserAccount/UserAccountList.xml"
const DATE = "${ec.l10n.format(ec.user.nowTimestamp, null)}"
// [userId, whether a group of theirs may view the screen, disabled]
const USERS = [["SSC_VIEWER", true, "N"], ["SSC_OTHER", false, "N"], ["SSC_CLOSED", true, "Y"]]

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function make(entityName, fields) {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
function setSender(fromAddress) {
    const template = ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "SCREEN_RENDER").one()
    template.fromAddress = fromAddress
    template.update()
}

spec({
    setupSpec() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        capture.enable()
        sys(() => {
            make("moqui.security.UserGroup", {userGroupId: "SSC_VIEWERS", description: "Scheduled screen spec"})
            make("moqui.security.ArtifactGroup", {artifactGroupId: "SSC_SCREEN", description: "Scheduled screen spec"})
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: "SSC_SCREEN", artifactName: LIST,
                artifactTypeEnumId: "AT_XML_SCREEN", nameIsPattern: "N", inheritAuthz: "Y"})
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: "SSC_AUTHZ", userGroupId: "SSC_VIEWERS",
                artifactGroupId: "SSC_SCREEN", authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"})
            for (const [userId, viewer, disabled] of USERS) {
                make("moqui.security.UserAccount", {userId, username: userId.toLowerCase().replace("_", "."), userFullName: userId,
                    emailAddress: userId.toLowerCase() + "@example.test", disabled})
                if (viewer) make("moqui.security.UserGroupMember", {userGroupId: "SSC_VIEWERS", userId, fromDate: "2020-01-01 00:00:00"})
            }
            // the sender an administrator sets on the template; the capture keeps the send
            setSender("reports@example.test")
        })
    },
    cleanupSpec() {
        sys(() => setSender(null))
        capture.reset()
        ec.message.clearErrors()
        ec.artifactExecution.enableAuthz()
    }
})

// one run of a schedule of the user, as the job makes it
function run(userId, emailSubject) {
    const screenScheduledId = "SSC_" + userId
    ec.user.logoutUser()
    capture.clear()
    sys(() => {
        make("moqui.screen.ScreenScheduled", {screenScheduledId, screenPath: SCREEN, renderMode: "csv", noResultsAbort: "N",
            cronExpression: "0 * * * * ?", emailTemplateId: "SCREEN_RENDER", emailSubject, userId})
        ec.service.sync().name("org.moqui.impl.ScreenServices.render#ScheduledScreen").parameters({screenScheduledId})
            .disableAuthz().call()
    })
    const errors = ec.message.hasError() ? ec.message.getErrorsString() : ""
    ec.message.clearErrors()
    return {
        errors,
        messages: Array.from(capture.getMessages()),
        recorded: sys(() => ec.entity.find("moqui.screen.ScreenScheduledLock").condition({screenScheduledId}).count()),
        userAfter: ec.user.userId,
        authzOff: ec.artifactExecution.authzDisabled()
    }
}

feature("a schedule sends its user a screen the user may view, with the user's text as the subject", {
    when() {
        return run("SSC_VIEWER", "Cost ${6 * 7} $& " + DATE)
    },
    then({errors, messages, recorded, userAfter, authzOff}) {
        errors == ""
        messages.length == 1
        Array.from(messages[0].toList).join() == "ssc_viewer@example.test"
        String(messages[0].subject).startsWith("Cost ${6 * 7} $& ")
        !String(messages[0].subject).includes("nowTimestamp")
        recorded == 1
        !userAfter
        !authzOff
    }
})

feature("a schedule sends nothing to a user who may not view the screen or cannot sign in, and its run is recorded", {
    when() {
        return {other: run("SSC_OTHER", "Users"), closed: run("SSC_CLOSED", "Users")}
    },
    then({other, closed}) {
        other.errors == ""
        other.messages.length == 0
        other.recorded == 1
        closed.errors == ""
        closed.messages.length == 0
        closed.recorded == 1
    }
})
