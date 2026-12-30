// render#ScheduledScreen (service/org/moqui/impl/ScreenServices.xml) renders a schedule that has a user as that user, with
// only what the user may view, although the job runs it with nobody signed in and authorization off: a user who may view
// the screen gets the file, one who may not or cannot sign in gets none, and the run is recorded either way. The subject of
// a user's schedule is the user's text: only its date expression is replaced. One made in a page that was opened for one of
// several (test/screen/PageParameterApp.xml) renders for that one, or sends nothing. Deleting a saved find deletes its schedules
// (moqui-core screen/saved_finds.rs), here with the database's foreign keys and row locks. Run: ./moq test framework --spec ScheduledScreen
const capture = ec.factory.getTool("MailCapture")
const SCREEN = "apps/system/Security/UserAccount/UserAccountList"
const LIST = "component://tools/screen/System/Security/UserAccount/UserAccountList.xml"
const PLACES = "component://framework/test/screen/PageParameterApp.xml"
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
            make("moqui.security.ArtifactGroupMember", {artifactGroupId: "SSC_SCREEN", artifactName: PLACES,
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
function run(userId, emailSubject, fields = {}) {
    const screenScheduledId = fields.screenScheduledId || "SSC_" + userId + (fields.pageParameters || "").slice(-1)
    ec.user.logoutUser()
    capture.clear()
    sys(() => {
        make("moqui.screen.ScreenScheduled", {screenScheduledId, screenPath: SCREEN, renderMode: "csv", noResultsAbort: "N",
            cronExpression: "0 * * * * ?", emailTemplateId: "SCREEN_RENDER", emailSubject, userId, ...fields})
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

feature("a schedule made in a page of one place sends that place's rows, and nothing once the user has it no more", {
    when() {
        // the file it sends is also saved, to be read here
        const file = place => ec.resource.getLocationReference(`dbresource://report/ssc-${place}.csv`)
        const send = place => {
            const sent = run("SSC_VIEWER", "Places", {screenPath: "apps/pageParameterTest/Find", pageParameters: "testPlaceId=" + place,
                saveToLocation: file(place).getLocation()})
            return sys(() => {
                const text = file(place).getExists() ? file(place).getText() : null
                if (text != null) file(place).delete()
                return {...sent, text}
            })
        }
        return {theirs: send("PLACE_B"), gone: send("PLACE_GONE")}
    },
    then({theirs, gone}) {
        theirs.errors == ""
        theirs.messages.length == 1
        String(theirs.text).includes("One of PLACE_B")
        gone.errors == ""
        gone.messages.length == 0
        gone.text == null
        gone.recorded == 1
    }
})

feature("a schedule of a saved find sends the rows it finds, whoever the find is of", {
    when() {
        const file = () => ec.resource.getLocationReference("dbresource://report/ssc-find.csv")
        sys(() => {
            make("moqui.screen.form.FormListFind", {formListFindId: "SSC_FIND", formLocation: LIST + ".form_list$UserAccountList",
                description: "SSC another's find"})
            make("moqui.screen.form.FormListFindField", {formListFindId: "SSC_FIND", fieldName: "username", fieldValue: "ssc.other",
                fieldOperator: "equals"})
            make("moqui.screen.form.FormListFindUser", {formListFindId: "SSC_FIND", userId: "SSC_OTHER"})
        })
        const sent = run("SSC_VIEWER", "Found", {screenScheduledId: "SSC_FIND_RUN", formListFindId: "SSC_FIND", saveToLocation: file().getLocation()})
        return sys(() => {
            const text = file().getExists() ? file().getText() : ""
            if (text) file().delete()
            return {...sent, text}
        })
    },
    then({errors, messages, text}) {
        errors == ""
        messages.length == 1
        text.includes("ssc.other")
        !text.includes("ssc.closed")
    }
})

feature("deleting a saved find deletes its schedules, and a run queued before that does nothing", {
    when() {
        assert.ok(ec.user.internalLoginUser("john.doe"))
        const save = parameters => {
            const rendered = ec.screen.makeTest().rootScreen("component://webroot/screen/webroot.xml")
                .render(SCREEN + "/formSaveFind", {formLocation: "UserAccountList", ...parameters}, "post")
            const errors = Array.from(rendered.errorMessages || []).join(" ")
            ec.message.clearErrors()
            return errors
        }
        const count = (entityName, fields) => sys(() => ec.entity.find(entityName).condition(fields).useCache(false).count())
        const errors = [save({_findDescription: "SSC deleted find", username: "ssc"})]
        const find = sys(() => ec.entity.find("moqui.screen.form.FormListFind").condition("description", "SSC deleted find").one())
        const formListFindId = find?.formListFindId
        errors.push(save({formListFindId, ScheduleFind: "Y", screenPath: SCREEN, renderMode: "csv", cronSelected: "0 0 6 ? * MON"}))
        const scheduled = sys(() => ec.entity.find("moqui.screen.ScreenScheduled").condition({formListFindId}).one())
        const screenScheduledId = scheduled?.screenScheduledId
        sys(() => make("moqui.screen.ScreenScheduledLock", {screenScheduledId, lastRunTime: ec.user.nowTimestamp}))
        errors.push(save({formListFindId, DeleteFind: "Y"}))
        const left = count("moqui.screen.form.FormListFind", {formListFindId}) + count("moqui.screen.ScreenScheduled", {formListFindId}) +
            count("moqui.screen.ScreenScheduledLock", {screenScheduledId})
        capture.clear()
        ec.service.sync().name("org.moqui.impl.ScreenServices.render#ScheduledScreen").parameters({screenScheduledId}).disableAuthz().call()
        errors.push(ec.message.hasError() ? ec.message.getErrorsString() : "")
        ec.message.clearErrors()
        return {errors: errors.join(""), formListFindId, screenScheduledId, left, sent: Array.from(capture.getMessages()).length}
    },
    then({errors, formListFindId, screenScheduledId, left, sent}) {
        errors == ""
        !!formListFindId && !!screenScheduledId
        left == 0
        sent == 0
    }
})
