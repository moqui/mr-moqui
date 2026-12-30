// Tools › Status Flows: moqui.tools.StatusFlowServices and the screen over it. A flow that a component keeps (StatusFlow.managedBy) is
// copied and not changed; a copy is the instance's own, whose name, statuses and transitions change; a transition that a flow keeps for
// a permission is opened by no other. The flows, statuses and users are the spec's own.
// Run: ./moq test tools --spec StatusFlows
const SERVICES = "moqui.tools.StatusFlowServices."
const FLOW = "moqui.basic.StatusFlow"
const ITEM = "moqui.basic.StatusFlowItem"
const MOVE = "moqui.basic.StatusFlowTransition"
const STATUS = "moqui.basic.StatusItem"
const VIEWER = "SFTEST_VIEWER"
const KEPT = "SfTestKept"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
const make = (entityName, fields) =>
    sys(() => {
        const row = ec.entity.makeValue(entityName)
        row.setFields(fields, true, null, null)
        row.createOrUpdate()
    })
const list = (entityName, statusFlowId) =>
    sys(() => Array.from(ec.entity.find(entityName).condition("statusFlowId", statusFlowId).useCache(false).orderByKey().list()))
const flowRow = statusFlowId => sys(() => ec.entity.find(FLOW).condition("statusFlowId", statusFlowId).one())
/* from>to name (sequence) permission, a line for each transition */
const moves = statusFlowId =>
    list(MOVE, statusFlowId).map(({statusId, toStatusId, transitionName, transitionSequence, userPermissionId}) =>
        [statusId + ">" + toStatusId, transitionName ?? "-", transitionSequence ?? "-", userPermissionId ?? "-"].join(" ")
    )
const statuses = statusFlowId => list(ITEM, statusFlowId).map(item => item.statusId + (item.isInitial === "Y" ? " first" : ""))
/* the error of a call, or "" */
function run(name, parameters) {
    let error = ""
    let out = {}
    try {
        out =
            sys(() =>
                ec.service
                    .sync()
                    .name(SERVICES + name)
                    .parameters(parameters)
                    .call()
            ) || {}
    } catch (failure) {
        error = String(failure.message || failure)
    }
    error = [error, ec.message.getErrorsString()].filter(text => text).join(" ")
    ec.message.clearErrors()
    return {...out, error}
}
function screen(path, parameters, method, mode = "qvt") {
    const str = ec.screen
        .makeTest()
        .rootScreen("component://webroot/screen/webroot.xml")
        .renderMode(mode)
        .render("apps/tools/StatusFlows" + path, {lastStandalone: "true", ...parameters}, method || null)
    const errors = str.errorMessages.join(" | ") + ec.message.getErrorsString()
    ec.message.clearErrors()
    return {status: str.status, errors, output: String(str.output || "")}
}
function withLocale(locale, body) {
    const before = ec.user.locale
    ec.user.setLocale(locale)
    try {
        return body()
    } finally {
        ec.user.setLocale(before)
    }
}
function removeAll() {
    sys(() => {
        const ours = (entityName, field) => ec.entity.find(entityName).condition(field, "like", "SfTest%").deleteAll()
        ours("moqui.basic.Enumeration", "enumId")
        for (const entityName of [MOVE, ITEM, FLOW]) ours(entityName, "statusFlowId")
        ours("moqui.basic.LocalizedMessage", "original")
        ours(STATUS, "statusId")
        ours("moqui.basic.StatusType", "statusTypeId")
        ec.entity.find("moqui.security.UserPermission").condition("userPermissionId", "SFTEST_APPROVE").deleteAll()
        ec.entity.find("moqui.security.ArtifactAuthzFailure").condition("userId", VIEWER).deleteAll()
        ec.entity.find("moqui.security.ArtifactAuthz").condition("userGroupId", VIEWER).deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", VIEWER).deleteAll()
        ec.entity.find("moqui.security.UserGroup").condition("userGroupId", VIEWER).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", VIEWER).deleteAll()
    })
}

spec({
    setupSpec() {
        login("john.doe")
        removeAll()
        make("moqui.basic.StatusType", {statusTypeId: "SfTestType", description: "Test record"})
        for (const [index, name] of ["Draft", "Sent", "Approved", "Closed", "Void"].entries())
            make(STATUS, {
                statusId: "SfTest" + name,
                statusTypeId: "SfTestType",
                description: "T " + name,
                sequenceNum: index + 1
            })
        make("moqui.security.UserPermission", {userPermissionId: "SFTEST_APPROVE", description: "Approve a test record"})
        make(FLOW, {statusFlowId: KEPT, statusTypeId: "SfTestType", description: "Kept by tests", managedBy: "tools-test"})
        for (const statusId of ["SfTestDraft", "SfTestSent", "SfTestApproved"])
            make(ITEM, {statusFlowId: KEPT, statusId, isInitial: statusId === "SfTestDraft" ? "Y" : "N"})
        make(MOVE, {
            statusFlowId: KEPT,
            statusId: "SfTestDraft",
            toStatusId: "SfTestSent",
            transitionName: "Send",
            transitionSequence: 2
        })
        make(MOVE, {
            statusFlowId: KEPT,
            statusId: "SfTestSent",
            toStatusId: "SfTestApproved",
            transitionName: "Approve",
            userPermissionId: "SFTEST_APPROVE"
        })
        // a user whose group may only view Tools
        make("moqui.security.UserAccount", {
            userId: VIEWER,
            username: VIEWER.toLowerCase(),
            userFullName: "Status flow viewer",
            disabled: "N"
        })
        make("moqui.security.UserGroup", {userGroupId: VIEWER, description: "Status flow viewer"})
        make("moqui.security.UserGroupMember", {userGroupId: VIEWER, userId: VIEWER, fromDate: new Date(0)})
        make("moqui.security.ArtifactAuthz", {
            artifactAuthzId: VIEWER,
            userGroupId: VIEWER,
            artifactGroupId: "TOOLS_APP",
            authzTypeEnumId: "AUTHZT_ALWAYS",
            authzActionEnumId: "AUTHZA_VIEW"
        })
    },
    cleanupSpec() {
        login("john.doe")
        removeAll()
    }
})

feature("a flow is copied with its statuses, transitions and type, as one of the instance's own", {
    when() {
        const made = run("copy#StatusFlow", {statusFlowId: KEPT, newStatusFlowId: "SfTestCopy", description: "A flow of ours"})
        // a flow with a transition that the kept one has for a permission: its copy has it for nobody
        make(FLOW, {statusFlowId: "SfTestOpen", statusTypeId: "SfTestType", description: "Open", managedBy: "tools-test"})
        make(MOVE, {statusFlowId: "SfTestOpen", statusId: "SfTestSent", toStatusId: "SfTestApproved", transitionName: "Approve"})
        make(MOVE, {statusFlowId: "SfTestOpen", statusId: "SfTestApproved", toStatusId: "SfTestClosed", transitionName: "Close"})
        const open = run("copy#StatusFlow", {
            statusFlowId: "SfTestOpen",
            newStatusFlowId: "SfTestOpenCopy",
            description: "Our open"
        })
        // a copy made by a user of another language has the names as they were typed
        make("moqui.basic.LocalizedMessage", {original: "SfTest Send", locale: "es", localized: "SfTest Enviar"})
        make(FLOW, {statusFlowId: "SfTestWords", statusTypeId: "SfTestType", description: "Words", managedBy: "tools-test"})
        make(MOVE, {
            statusFlowId: "SfTestWords",
            statusId: "SfTestDraft",
            toStatusId: "SfTestSent",
            transitionName: "SfTest Send"
        })
        const inSpanish = withLocale("es", () => {
            const {error} = run("copy#StatusFlow", {statusFlowId: "SfTestWords", newStatusFlowId: "SfTestEs", description: "Es"})
            const labelOf = statusFlowId => run("get#StatusFlow", {statusFlowId}).transitionList[0].transitionName
            const form = screen("/Transition", {statusFlowId: "SfTestEs", statusId: "SfTestDraft", toStatusId: "SfTestSent"})
            return {error, labels: ["SfTestWords", "SfTestEs"].map(labelOf), form: form.output}
        })
        const email = run("copy#StatusFlow", {
            statusFlowId: "Default",
            newStatusFlowId: "SfTestEmail",
            description: "Email",
            statusTypeId: "EmailMessage"
        })
        return {
            made,
            fields: ["description", "statusTypeId", "managedBy"].map(field => flowRow("SfTestCopy")[field]),
            copied: [moves("SfTestCopy"), statuses("SfTestCopy")],
            source: [moves(KEPT), statuses(KEPT)],
            open,
            openMoves: moves("SfTestOpenCopy"),
            inSpanish,
            spanishMoves: moves("SfTestEs"),
            email,
            emailRow: flowRow("SfTestEmail"),
            emailMoves: moves("SfTestEmail"),
            refused: [
                {statusFlowId: "Default", description: "All"},
                {statusFlowId: KEPT, newStatusFlowId: "SfTestCopy", description: "Again"},
                {statusFlowId: KEPT, newStatusFlowId: "SfTest copy", description: "Again"},
                {statusFlowId: KEPT, newStatusFlowId: "SfTestNoName"},
                {statusFlowId: "SfTestNone", description: "None"}
            ].map(parameters => run("copy#StatusFlow", parameters).error)
        }
    },
    then({made, fields, copied, source, open, openMoves, inSpanish, spanishMoves, email, emailRow, emailMoves, refused}) {
        made.error == ""
        made.statusFlowId == "SfTestCopy"
        fields == ["A flow of ours", "SfTestType", null]
        copied == source
        copied[0] == ["SfTestDraft>SfTestSent Send 2 -", "SfTestSent>SfTestApproved Approve - SFTEST_APPROVE"]
        open.error == ""
        openMoves == ["SfTestApproved>SfTestClosed Close - -"]
        open.message.includes("T Sent to T Approved")
        inSpanish.error == ""
        spanishMoves == ["SfTestDraft>SfTestSent SfTest Send - -"]
        inSpanish.labels == ["SfTest Enviar", "SfTest Send"]
        inSpanish.form.includes("SfTest Send")
        !inSpanish.form.includes("SfTest Enviar")
        email.error == ""
        emailRow.statusTypeId == "EmailMessage"
        emailMoves.includes("ES_DRAFT>ES_READY Ready - -")
        emailMoves.every(move => move.startsWith("ES_"))
        refused[0].includes("choose the type")
        refused[1].includes("already")
        refused[2].includes("An ID has")
        refused[3].includes("Give it a name")
        refused[4].includes("There is no status flow")
        flowRow("SfTestNoName") == null
    }
})

feature("a flow that a component keeps is not changed, and the refusal names the component and says what a copy is", {
    when() {
        const before = [moves(KEPT), statuses(KEPT), flowRow(KEPT).description]
        const key = {statusFlowId: KEPT, statusId: "SfTestDraft", toStatusId: "SfTestSent"}
        const errors = [
            ["update#StatusFlow", {statusFlowId: KEPT, description: "Ours"}],
            ["delete#StatusFlow", {statusFlowId: KEPT}],
            ["create#StatusFlowTransition", {...key, toStatusId: "SfTestApproved", userPermissionId: "SFTEST_APPROVE"}],
            ["update#StatusFlowTransition", {...key, transitionName: "Post"}],
            ["delete#StatusFlowTransition", key],
            ["create#StatusFlowItem", {statusFlowId: KEPT, statusId: "SfTestClosed"}],
            ["update#StatusFlowItem", {statusFlowId: KEPT, statusId: "SfTestSent", isInitial: "Y"}],
            ["delete#StatusFlowItem", {statusFlowId: KEPT, statusId: "SfTestSent"}]
        ].map(([name, parameters]) => run(name, parameters).error)
        return {
            before,
            after: [moves(KEPT), statuses(KEPT), flowRow(KEPT).description],
            errors,
            shown: run("get#StatusFlow", {statusFlowId: KEPT}).flow
        }
    },
    then({before, after, errors, shown}) {
        errors.every(
            error => error.includes("tools-test keeps the status flow SfTestKept") && error.includes("A copy is a separate flow")
        )
        after == before
        shown.isOwn === false
        shown.keptText.includes("tools-test")
    }
})

feature(
    "a transition of an own flow is added, changed and removed; what does not fit, or opens what is kept for a permission, is refused",
    {
        when() {
            const statusFlowId = "SfTestCopy"
            const at = (from, to, more) => ({statusFlowId, statusId: "SfTest" + from, toStatusId: "SfTest" + to, ...more})
            const add = (...key) => run("create#StatusFlowTransition", at(...key)).error
            const change = (...key) => run("update#StatusFlowTransition", at(...key)).error
            const added = add("Approved", "Closed", {transitionName: "Close", transitionSequence: "3"})
            // a status that comes with a transition is one of the flow
            const withStatus = statuses(statusFlowId)
            const renamed = change("Draft", "Sent", {transitionName: "Post"})
            const afterRename = moves(statusFlowId)
            const cleared = change("Draft", "Sent", {transitionName: "", transitionSequence: ""})
            return {
                added,
                withStatus,
                renamed,
                afterRename,
                cleared,
                afterClear: moves(statusFlowId),
                refused: {
                    again: add("Draft", "Sent"),
                    self: add("Draft", "Draft"),
                    type: run("create#StatusFlowTransition", {statusFlowId, statusId: "SfTestDraft", toStatusId: "ES_DRAFT"})
                        .error,
                    none: add("Draft", "Nothing"),
                    sequence: add("Draft", "Closed", {transitionSequence: "first"}),
                    permission: add("Draft", "Closed", {userPermissionId: "SFTEST_NONE"}),
                    missing: change("Closed", "Draft", {transitionName: "Open"}),
                    opened: change("Sent", "Approved", {userPermissionId: ""}),
                    addedOpen: run("create#StatusFlowTransition", {
                        ...at("Sent", "Approved"),
                        statusFlowId: "SfTestOpenCopy",
                        transitionName: "Approve"
                    }).error
                },
                permitted: run("create#StatusFlowTransition", {
                    ...at("Sent", "Approved"),
                    statusFlowId: "SfTestOpenCopy",
                    userPermissionId: "SFTEST_APPROVE"
                }).error,
                removed: run("delete#StatusFlowTransition", at("Approved", "Closed")).error,
                left: [moves(statusFlowId), statuses(statusFlowId)]
            }
        },
        then({added, withStatus, renamed, afterRename, cleared, afterClear, refused, permitted, removed, left}) {
            ;[added, renamed, cleared, permitted, removed] == ["", "", "", "", ""]
            withStatus == ["SfTestApproved", "SfTestClosed", "SfTestDraft first", "SfTestSent"]
            afterRename ==
                [
                    "SfTestApproved>SfTestClosed Close 3 -",
                    "SfTestDraft>SfTestSent Post 2 -",
                    "SfTestSent>SfTestApproved Approve - SFTEST_APPROVE"
                ]
            afterClear[1] == "SfTestDraft>SfTestSent - - -"
            refused.again.includes("already")
            refused.self.includes("another status")
            refused.type.includes("is not a status of the flow's type, Test record")
            refused.none.includes("There is no status SfTestNothing")
            refused.sequence.includes("whole number")
            refused.permission.includes("There is no permission SFTEST_NONE")
            refused.missing.includes("There is no transition")
            refused.opened.includes("SFTEST_APPROVE")
            refused.addedOpen.includes("SFTEST_APPROVE")
            left ==
                [
                    ["SfTestDraft>SfTestSent - - -", "SfTestSent>SfTestApproved Approve - SFTEST_APPROVE"],
                    ["SfTestApproved", "SfTestClosed", "SfTestDraft first", "SfTestSent"]
                ]
        }
    }
)

feature(
    "a status of an own flow is added, marked as a first one and removed with its transitions; a flow that a record names is not deleted",
    {
        when() {
            const statusFlowId = "SfTestOpenCopy"
            // its statuses are those of its transitions alone, until one is added
            const before = statuses(statusFlowId)
            const added = run("create#StatusFlowItem", {statusFlowId, statusId: "SfTestDraft", isInitial: "Y"}).error
            const withAdded = statuses(statusFlowId)
            const again = run("create#StatusFlowItem", {statusFlowId, statusId: "SfTestClosed"}).error
            const other = run("create#StatusFlowItem", {statusFlowId, statusId: "ES_DRAFT"}).error
            const first = run("update#StatusFlowItem", {statusFlowId, statusId: "SfTestSent", isInitial: "Y"}).error
            const removed = run("delete#StatusFlowItem", {statusFlowId, statusId: "SfTestApproved"})
            const left = [moves(statusFlowId), statuses(statusFlowId)]
            make("moqui.basic.Enumeration", {
                enumId: "SfTestUser",
                enumTypeId: "_NA_",
                description: "Uses the flow",
                statusFlowId
            })
            const used = run("delete#StatusFlow", {statusFlowId}).error
            // a flow that leaves a status out of its stages still does after changes of others
            const partly = "SfTestPartly"
            make(FLOW, {statusFlowId: partly, statusTypeId: "SfTestType", description: "Partly"})
            for (const statusId of ["SfTestSent", "SfTestApproved"]) make(ITEM, {statusFlowId: partly, statusId})
            for (const [from, to] of [
                ["Draft", "Sent"],
                ["Draft", "Approved"]
            ])
                make(MOVE, {statusFlowId: partly, statusId: "SfTest" + from, toStatusId: "SfTest" + to})
            const between = (from, to) => ({statusFlowId: partly, statusId: "SfTest" + from, toStatusId: "SfTest" + to})
            const partlyErrors = [
                run("create#StatusFlowTransition", between("Approved", "Sent")).error,
                run("create#StatusFlowTransition", between("Approved", "Closed")).error,
                run("delete#StatusFlowTransition", between("Draft", "Approved")).error
            ]
            const stages = [statuses(partly)]
            // the last transition that names it is gone: it stays in the flow
            partlyErrors.push(run("delete#StatusFlowItem", {statusFlowId: partly, statusId: "SfTestSent"}).error)
            stages.push(statuses(partly))
            sys(() => ec.entity.find("moqui.basic.Enumeration").condition("enumId", "SfTestUser").deleteAll())
            const kept = flowRow(statusFlowId) != null
            const deleted = run("delete#StatusFlow", {statusFlowId}).error
            return {
                before,
                errors: [added, first, removed.error, deleted],
                withAdded,
                again,
                other,
                removed,
                left,
                partlyErrors,
                stages,
                used,
                kept,
                gone: flowRow(statusFlowId) == null && !statuses(statusFlowId).length
            }
        },
        then({before, errors, withAdded, again, other, removed, left, partlyErrors, stages, used, kept, gone}) {
            before == []
            errors == ["", "", "", ""]
            withAdded == ["SfTestApproved", "SfTestClosed", "SfTestDraft first", "SfTestSent"]
            again.includes("in the flow already")
            other.includes("not a status of the flow's type")
            removed.message.includes("T Approved")
            left == [[], ["SfTestClosed", "SfTestDraft first", "SfTestSent first"]]
            partlyErrors == ["", "", "", ""]
            stages[0] == ["SfTestApproved", "SfTestClosed", "SfTestSent"]
            stages[1] == ["SfTestApproved", "SfTestClosed", "SfTestDraft"]
            used.includes("Enumeration")
            kept
            gone
        }
    }
)

// The qvt template is the one with the drawing, so the page is rendered in it, once.
feature("the page of an own flow offers its changes; who may only view Tools changes nothing", {
    when() {
        ec.artifactExecution.enableAuthz()
        // for the type alone, which the Default flow has not: the first flow that has it, by name
        const page = screen("", {statusTypeId: "SfTestType"})
        const changed = screen(
            "/changeTransition",
            {
                linkAction: "update",
                statusFlowId: "SfTestCopy",
                statusId: "SfTestDraft",
                toStatusId: "SfTestSent",
                transitionName: "Mail"
            },
            "post"
        )
        const afterAdmin = moves("SfTestCopy")
        // a flow deleted while it is the one shown: the page drawn in place no longer asks for it
        screen("/copyFlow", {statusFlowId: "SfTestCopy", newStatusFlowId: "SfTestGone", description: "Gone"}, "post")
        const wasMade = !!flowRow("SfTestGone")
        const deleted = screen("/deleteFlow", {statusFlowId: "SfTestGone"}, "post", "tui")
        ec.user.internalLoginUser(VIEWER.toLowerCase())
        const refused = screen(
            "/changeTransition",
            {linkAction: "remove", statusFlowId: "SfTestCopy", statusId: "SfTestDraft", toStatusId: "SfTestSent"},
            "post"
        )
        const copied = screen(
            "/copyFlow",
            {statusFlowId: "SfTestCopy", newStatusFlowId: "SfTestViewer", description: "Viewer's"},
            "post"
        )
        const options = screen("/flowOptions", {statusTypeId: "SfTestType"})
        ec.user.internalLoginUser("john.doe")
        return {
            page,
            changed,
            afterAdmin,
            wasMade,
            deleted,
            stillThere: !!flowRow("SfTestGone"),
            refused,
            copied,
            options,
            afterViewer: moves("SfTestCopy"),
            made: flowRow("SfTestViewer")
        }
    },
    then({page, changed, afterAdmin, wasMade, deleted, stillThere, refused, copied, options, afterViewer, made}) {
        wasMade
        deleted.errors == ""
        !stillThere
        JSON.parse(deleted.output).screenParameters.statusFlowId === ""
        page.status == 200
        page.errors == ""
        !/Error rendering|Exception in render/.test(page.output)
        page.output.includes("SfTestCopy · Test record")
        page.output.includes("m-list-views")
        page.output.includes("StatusFlows/changeTransition")
        page.output.includes("StatusFlows/Transition")
        // the drawing's own button
        page.output.includes("StatusFlows/AddStatus")
        page.output.includes("Found 4 statuses, 2 transitions")
        page.output.includes("stateDiagram-v2")
        changed.errors == ""
        afterAdmin[0] == "SfTestDraft>SfTestSent Mail - -"
        refused.errors != ""
        copied.errors != ""
        afterViewer == afterAdmin
        made == null
        // the flows that have a status of the type
        options.output.includes("SfTestKept: Kept by tests")
        options.output.includes("SfTestCopy: A flow of ours")
        !options.output.includes("Default")
    }
})
