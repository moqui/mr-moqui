// System › LLM › Triggers › Watches (what agents watch for changes; docs/ai/Assist.md "Watching for changes"): the list shows a
// watch that is on, and End ends it, for a holder of AgentAdmin alone. Wake Endpoints (docs/ai/MCP.md "Being woken"): what the
// page sends of an endpoint, and never its token or the hash of the key it is of.
// No generic tool reads either, as both hold that hash.
// Run: ./moq test tools --spec LlmWatches
const WATCH = "SPEC_WATCH"
const STOP = "org.moqui.agent.AgentAdminServices.stop#AgentWatch"
const WAKE = "moqui.agent.AgentWakeEndpoint"
const MCP_USERS = "AGENT_MCP_USERS"
const row = () => ec.entity.find("moqui.agent.AgentWatch").condition("agentWatchId", WATCH).disableAuthz().one()
const remove = () => ec.entity.find("moqui.agent.AgentWatch").condition("agentWatchId", WATCH).disableAuthz().deleteAll()
const stop = () => {
    ec.service.sync().name(STOP).parameters({agentWatchId: WATCH}).disableAuthz().call()
    const errors = ec.message.getErrorsString()
    ec.message.clearAll()
    return errors
}

spec({
    setupSpec() {
        login("john.doe")
        remove()
        const now = ec.user.timestampMillis(ec.user.nowTimestamp)
        ec.artifactExecution.disableAuthz()
        ec.entity.makeValue("moqui.agent.AgentWatch").setAll({agentWatchId: WATCH, userId: ec.user.userId, conversationId: "SPEC_WATCH", agentId: "assist",
            targetType: "record", targetEntity: "moqui.basic.email.EmailMessage", targetId: "SPEC_RECORD", wake: "Y", fromDate: ec.user.nowTimestamp,
            expireDate: now + 3600000, changeSeq: 2, toldSeq: 1}).create()
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        login("john.doe")
        remove()
        ec.entity.find(WAKE).condition("url", "like", "https://agents.example.com/spec-%").disableAuthz().deleteAll()
        ec.entity.find("moqui.security.UserGroupMember").condition({userGroupId: MCP_USERS, userId: ec.user.userId}).disableAuthz().deleteAll()
    }
})

feature("the wake endpoints are shown with their state, without the token or the key's hash", {
    when() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        const key = ec.user.getLoginKey(1)
        const hash = ec.entity.find("moqui.security.UserLoginKey").condition("userId", ec.user.userId).orderBy("-fromDate").list()[0].loginKey
        // another connection, that may watch, of an endpoint that would be on
        ec.entity.makeValue("moqui.security.UserGroupMember").setAll({userGroupId: MCP_USERS, userId: ec.user.userId, fromDate: ec.user.nowTimestamp}).create()
        const hashes = () => ec.entity.find("moqui.security.UserLoginKey").condition("userId", ec.user.userId).list().map(row => row.loginKey)
        // keys that are there already, of another spec too, may have ended
        const known = hashes()
        ec.user.getLoginKey(1)
        const other = hashes().find(one => !known.includes(one))
        const make = fields => ec.entity.makeValue(WAKE).setAll({userId: ec.user.userId, kindEnumId: "ArekRoutine", token: "spec-shown-never", ...fields}).create()
        make({wakeEndpointId: "SPEC_WAKE_OFF", callerId: "key:" + hash, url: "https://agents.example.com/spec-live", disabled: "Y",
            lastWakeDate: ec.user.nowTimestamp})
        const woken = ec.entity.find(WAKE).condition("wakeEndpointId", "SPEC_WAKE_OFF").one().lastWakeDate
        make({wakeEndpointId: "SPEC_WAKE_ENDED", callerId: "key:spec-ended-hash", url: "https://agents.example.com/spec-ended",
            failureCount: 3, lastError: "the receiver answered 401"})
        make({wakeEndpointId: "SPEC_WAKE_ON", callerId: "key:" + other, url: "https://agents.example.com/spec-on"})
        setConf("llm-facade/agent-watch@wakes-per-day", "0")
        const connection = ec.service.sync().name("org.moqui.agent.RemoteAgentServices.find#AgentWakeEndpoint").call()
            .endpointList.find(row => row.wakeEndpointId === "SPEC_WAKE_OFF")
        const errors = ec.message.getErrorsString()
        ec.artifactExecution.enableAuthz()
        const page = screenTest("apps/system").render("Llm/Triggers/WakeEndpoints", {}, null)
        return {errors, key, hash, millis: String(ec.user.timestampMillis(woken)), shownDate: ec.l10n.format(woken, null),
            fenced: [WAKE, "moqui.agent.AgentWatch"].map(name => WebUtilities.isRestrictedGenericEntity(name)), connection: connection.connection, connectedBy: connection.connectedBy, failed: page.errorMessages, text: page.output}
    },
    then({errors, key, hash, millis, shownDate, fenced, connection, connectedBy, failed, text}) {
        errors == ""
        connectedBy == "key"
        failed.length == 0
        text.includes("spec-live") && text.includes("spec-ended")
        text.includes("Connection ended") && text.includes("the receiver answered 401")
        text.includes("Waking is turned off")
        text.includes(shownDate) && !text.includes(millis)
        fenced.every(one => one === true)
        !text.includes("spec-shown-never")
        !text.includes(hash) && !text.includes("spec-ended-hash") && !text.includes(key)
        !hash.includes(connection)
    }
})

feature("the list shows a watch that is on, and only an agent administrator ends it", {
    when() {
        const list = screenTest("apps/system").render("Llm/Triggers/WatchList", {userId: ec.user.userId}, null)
        const shown = {errors: list.errorMessages, text: list.output}
        logout()
        const unsigned = stop()
        login("john.doe")
        const left = row().endedDate
        const first = stop(), again = stop()
        return {shown, unsigned, left, first, again, ended: row()}
    },
    then({shown, unsigned, left, first, again, ended}) {
        shown.errors.length == 0
        shown.text.includes("SPEC_WATCH") && shown.text.includes("stopWatch")
        !shown.text.includes("EmailMessage") && !shown.text.includes("SPEC_RECORD")
        unsigned != ""
        left == null
        first == ""
        again.includes("no watch")
        ended.endedDate != null
    }
})

feature("a sheet that is not opened for agents says so, and an open one does not", {
    when() {
        const kept = (definitionId) => String(ec.service.sync().name("org.moqui.calc.CalcServices.check#CalcAgentRead")
            .parameters({definitionId}).disableAuthz().call().keptReason || "")
        const save = (definitionId, source) => {
            ec.artifactExecution.disableAuthz()
            try {
                ec.entity.makeValue("moqui.report.ReportDefinition").setAll({definitionId, definitionType: "calcgrid", title: definitionId,
                    bodyJson: JSON.stringify({dataSheets: [{name: "Rows", source}]})}).createOrUpdate()
            } finally { ec.artifactExecution.enableAuthz() }
        }
        login("john.doe")
        save("SPEC_WATCH_OPEN", {type: "entity", entityName: "moqui.basic.Enumeration"})
        save("SPEC_WATCH_KEPT", {type: "entity", entityName: "moqui.maps.LocationLatest"})
        const out = {open: kept("SPEC_WATCH_OPEN"), kept: kept("SPEC_WATCH_KEPT"), none: kept("SPEC_WATCH_NONE")}
        ec.entity.find("moqui.report.ReportDefinition").condition("definitionId", "in", ["SPEC_WATCH_OPEN", "SPEC_WATCH_KEPT"]).disableAuthz().deleteAll()
        return out
    },
    then({open, kept, none}) {
        open == ""
        kept.includes("not shared with AI")
        none.includes("not a saved CalcGrid document")
    }
})
