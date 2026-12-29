// A user whose group may only view Tools and System: the reads their pages make as they load are not refused, and leave no
// authorization failure on record.
// - The Tools home's screen count (moqui.tools.ToolsHomeServices.get#ScreenCount): that user gets it and may have the
//   screens counted; one who may call the service but not count#Screens gets no count and no error. The kept count is set
//   here, so no screen is walked.
// - The services the pages of Schema, Monitor, Components and Trash call, by themselves: no page is rendered.
// Run: ./moq test tools --spec ToolsViewOnly
const SERVICES = "moqui.tools.ToolsHomeServices."
const VIEWER = "TOOLS_COUNT_VIEWER"
const CALLER = "TOOLS_COUNT_CALLER"
const READS = "TOOLS_VIEW_READS"
const FAILURE = "moqui.security.ArtifactAuthzFailure"
// each service with what it is called with, the output that shows it ran, and its own refusal of a user who is no
// administrator
const PAGE_READS = [
    ["org.moqui.dev.DatabaseServices.compare#Schema", {entityNames: ["moqui.basic.Enumeration"]}, "checked", ""],
    ["org.moqui.monitor.MonitorServices.list#RuntimeSettings", {}, "settings", ""],
    ["org.moqui.monitor.MonitorServices.list#IngestKeys", {}, "keys", ""],
    ["org.moqui.resource.TrashServices.list#Items", {}, "trashList", ""],
    ["org.moqui.dev.ComponentServices.scan#Components", {}, null, "Finding components needs the ADMIN group"],
]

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
    row.createOrUpdate()
}
function remove() {
    for (const id of [VIEWER, CALLER]) {
        ec.entity.find(FAILURE).condition("userId", id).deleteAll()
        ec.entity.find("moqui.security.ArtifactAuthz").condition("userGroupId", id).deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", id).deleteAll()
        ec.entity.find("moqui.security.UserGroup").condition("userGroupId", id).deleteAll()
        ec.entity.find("moqui.security.UserAccount").condition("userId", id).deleteAll()
    }
    for (const id of [CALLER, READS]) {
        ec.entity.find("moqui.security.ArtifactGroupMember").condition("artifactGroupId", id).deleteAll()
        ec.entity.find("moqui.security.ArtifactGroup").condition("artifactGroupId", id).deleteAll()
    }
}
// what the service answers the user, with authorization on
function counted(userId) {
    ec.user.internalLoginUser(userId.toLowerCase())
    ec.artifactExecution.enableAuthz()
    const out = ec.service.sync().name(SERVICES + "get#ScreenCount").call() || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    const mayCount = ec.artifactExecution.isPermittedOwn(SERVICES + "count#Screens", "AT_SERVICE", "view")
    ec.user.internalLoginUser("john.doe")
    return {screenCount: out.screenCount ?? null, counting: out.counting, errors, mayCount,
        failures: sys(() => Number(ec.entity.find(FAILURE).condition("userId", userId).count()))}
}

spec({
    setupSpec() {
        // grants are written by a full administrator
        ec.user.internalLoginUser("john.doe")
        sys(() => {
            remove()
            for (const [id, names] of [[CALLER, [SERVICES + "get#ScreenCount"]], [READS, PAGE_READS.map(([name]) => name)]]) {
                make("moqui.security.ArtifactGroup", {artifactGroupId: id, description: "Tools view spec"})
                for (const artifactName of names) make("moqui.security.ArtifactGroupMember", {artifactGroupId: id, artifactName,
                    artifactTypeEnumId: "AT_SERVICE", nameIsPattern: "N", inheritAuthz: "N"})
            }
            for (const [id, artifactGroupId] of [[VIEWER, "TOOLS_APP"], [CALLER, CALLER]]) {
                make("moqui.security.UserAccount", {userId: id, username: id.toLowerCase(), userFullName: "Tools view spec", disabled: "N"})
                make("moqui.security.UserGroup", {userGroupId: id, description: "Tools view spec"})
                make("moqui.security.UserGroupMember", {userGroupId: id, userId: id, fromDate: new Date(0)})
                make("moqui.security.ArtifactAuthz", {artifactAuthzId: id, userGroupId: id, artifactGroupId,
                    authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_VIEW"})
            }
            make("moqui.security.ArtifactAuthz", {artifactAuthzId: READS, userGroupId: VIEWER, artifactGroupId: READS,
                authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_VIEW"})
        })
    },
    cleanupSpec() {
        ec.cache.getCache("tools.home.counts").remove("screens")
        sys(remove)
    }
})

feature("a user who may view Tools gets the screen count; one who may not have the screens counted gets none and no error", {
    when() {
        ec.cache.getCache("tools.home.counts").put("screens", JSON.stringify({count: 12, time: Date.now()}))
        const viewer = counted(VIEWER)
        const caller = counted(CALLER)
        // with no count kept, the caller's request asks for none
        ec.cache.getCache("tools.home.counts").remove("screens")
        return {viewer, caller, again: counted(CALLER), kept: ec.cache.getCache("tools.home.counts").get("screens")}
    },
    then({viewer, caller, again, kept}) {
        viewer.screenCount == 12
        viewer.counting === false
        viewer.mayCount === true
        viewer.errors == ""
        viewer.failures == 0
        caller.screenCount === null
        caller.counting === false
        caller.mayCount === false
        caller.errors == ""
        again.counting === false
        again.errors == ""
        again.failures == 0
        kept == null
    }
})

feature("the reads a page makes as it loads need no more than a grant to view", {
    when() {
        ec.user.internalLoginUser(VIEWER.toLowerCase())
        ec.artifactExecution.enableAuthz()
        const wrong = PAGE_READS.filter(([name, parameters, output, refusal]) => {
            const out = ec.service.sync().name(name).parameters(parameters).call() || {}
            const errors = ec.message.getErrorsString()
            ec.message.clearErrors()
            return errors.trim() !== refusal || (output && out[output] == null)
        }).map(([name]) => name).join(", ")
        ec.user.internalLoginUser("john.doe")
        return {wrong, failures: sys(() => Number(ec.entity.find(FAILURE).condition("userId", VIEWER).count()))}
    },
    then({wrong, failures}) {
        wrong == ""
        failures == 0
    }
})

// A count is refused to a user who may only view when the service does not say that viewing is all it does: its verb alone
// counts as a write. Read from the definition, as a call would walk every screen.
feature("counting the screens needs no more than a grant to view", {
    when() {
        const services = MNode.parse("component://tools/service/moqui/tools/ToolsHomeServices.xml")
        const counting = Array.from(services.childNodes).find(node => node.attribute("verb") == "count" && node.attribute("noun") == "Screens")
        return {action: counting ? counting.attribute("authz-action") : null}
    },
    then({action}) {
        action == "view"
    }
})
