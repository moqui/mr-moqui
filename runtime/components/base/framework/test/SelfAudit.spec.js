// Self audits (SelfAudit.js): what an audit reads and leaves out, that it goes on after a stop, its cost limit, who may use
// it, and what the checks keep out of the report for the project. The model is the fake, which answers a sample of each schema.
const S = "org.moqui.agent.SelfAuditServices."
const P = "moqui.agent."
const DAY = 86400000
const FROM = Date.parse("2025-03-01T00:00:00Z")
const THRU = Date.parse("2025-05-01T00:00:00Z")
const one = (name, cond) => ec.entity.find(name).condition(cond).disableAuthz().one()
const list = (name, cond) => Array.from(ec.entity.find(name).condition(cond).disableAuthz().list())
const num = value => (value == null ? null : Number(String(value)))
const lib = () => ec.resource.script("component://framework/service/org/moqui/agent/SelfAudit.js")

function asAdmin() {
    assert.ok(ec.user.internalLoginUser("john.doe"))
    ec.artifactExecution.disableAuthz()
}
function refusal(name, parameters) {
    try {
        call(name, parameters)
        return ec.message.getErrorsString() || null
    } catch (error) {
        return ec.message.getErrorsString() || String(error.message || error)
    } finally { ec.message.clearErrors() }
}
// A conversation of a question and its answer, with one run
function conversation(conversationId, day, fields = {}, question = "How do I close the month for " + conversationId + "?") {
    const at = new Date(FROM + day * DAY)
    call("create#" + P + "AgentConversation", {conversationId, userId: "SA_T_USER", agentId: "assist", statusId: "AgcActive", lastMessageSeq: 2, lastMessageDate: at, createdDate: at, ...fields})
    const run = call("create#" + P + "AgentRun", {agentRunId: conversationId + "_R", conversationId, agentId: "assist", userId: "SA_T_USER", statusId: "AgrCompleted", submittedDate: at, endedDate: at})
    for (const [messageSeq, role, textValue] of [[1, "user", question], [2, "assistant", "Open the period and close it."]]) {
        const agentMessageId = conversationId + "_M" + messageSeq
        call("create#" + P + "AgentMessage", {agentMessageId, conversationId, messageSeq, agentRunId: run.agentRunId, role, createdDate: at})
        call("create#" + P + "AgentMessagePart", {agentMessageId, partSeq: 1, partKindEnumId: "AgpkText", textValue})
    }
}
const period = {fromDate: new Date(FROM), thruDate: new Date(THRU), modelId: "SA_T_MODEL"}
const advance = () => call(S + "advance#SelfAudits", {})
const auditOf = id => one(P + "AgentSelfAudit", {selfAuditId: id})
const items = id => Object.fromEntries(list(P + "AgentSelfAuditItem", {selfAuditId: id}).map(row => [row.conversationId, row]))

spec({
    setupSpec() {
        asAdmin()
        call("create#moqui.security.UserAccount", {userId: "SA_T_USER", username: "sa.person", userFullName: "Wilhelmina Quastel", emailAddress: "wq@example.com"})
        call("create#moqui.llm.LlmEndpoint", {llmEndpointId: "SA_T_FAKE", protocol: "fake", baseUrl: "https://fake.invalid", isLocal: "N"})
        call("create#moqui.llm.LlmModel", {modelId: "SA_T_MODEL", llmEndpointId: "SA_T_FAKE", providerModel: "fake", contextWindow: 32768, priceInput: 1, priceOutput: 1})
        conversation("SA_T_PLAIN", 1)
        conversation("SA_T_BACK", 2)
        call("create#" + P + "AgentToolCall", {toolCallId: "SA_T_BACK_T", agentRunId: "SA_T_BACK_R", stepSeq: 1, toolName: "screen", statusId: "AgtcDone", startedDate: new Date(FROM + 2 * DAY), takenBackDate: new Date(FROM + 2 * DAY)})
        conversation("SA_T_PRIVATE", 3, {isPrivate: "Y", privateDate: new Date(FROM)})
        conversation("SA_T_LOCAL", 4, {localOnly: "Y"})
        call("create#" + P + "AgentDefinition", {agentId: "SA_T_KEEPS", agentName: "Keeps to local models", localOnly: "Y"})
        conversation("SA_T_KEPT", 4, {agentId: "SA_T_KEEPS"})
        conversation("SA_T_OUTSIDE", 5, {startServiceName: "org.moqui.agent.AgentCodeServices.start#Turn"})
        conversation("SA_T_OLD", -5)
    },
    cleanup() { ec.message.clearErrors(); ec.artifactExecution.enableAuthz() }
})

feature("an estimate counts what would be read and leaves out what may not be", {
    when() { asAdmin(); return call(S + "estimate#SelfAudit", period) },
    then(plan) {
        plan.conversationCount == 2
        plan.wholeCount == 1
        plan.leftOut.private == 1
        plan.leftOut.local == 2
        plan.leftOut.harness == 1
        plan.isLocal == false
        plan.isFew == true
        num(plan.estimatedCost) > 0
    }
})

let selfAuditId
feature("an audit stops at its cost limit with what it has, goes on, and ends with its report", {
    when() {
        asAdmin()
        selfAuditId = call(S + "start#SelfAudit", {...period, maxCost: 0.000001}).selfAuditId
        const second = refusal(S + "start#SelfAudit", period)
        advance()
        const limited = auditOf(selfAuditId).getMap()
        const noRaise = refusal(S + "resume#SelfAudit", {selfAuditId, maxCost: 0})
        call(S + "resume#SelfAudit", {selfAuditId, maxCost: 5})
        call(S + "cancel#SelfAudit", {selfAuditId})
        advance()
        const stopped = auditOf(selfAuditId).getMap()
        call(S + "resume#SelfAudit", {selfAuditId})
        advance()
        return {second, limited, noRaise, stopped, done: auditOf(selfAuditId).getMap(), its: items(selfAuditId), findings: list(P + "AgentSelfAuditFinding", {selfAuditId}),
            groups: list(P + "AgentSelfAuditGroup", {selfAuditId}), log: list(P + "AgentAuditLog", {conversationId: "SA_T_BACK"})}
    },
    then({second, limited, noRaise, stopped, done, its, findings, groups, log}) {
        second != null
        limited.statusId == "SaStopped"
        limited.errorText.includes("cost limit")
        num(limited.cost) == 0
        noRaise != null
        stopped.statusId == "SaStopped"
        done.statusId == "SaCompleted"
        num(done.conversationCount) == 2
        num(done.cost) > 0
        its.SA_T_PRIVATE.leftOut == "private"
        its.SA_T_LOCAL.leftOut == "local"
        its.SA_T_KEPT.leftOut == "local"
        its.SA_T_OLD == null
        its.SA_T_BACK.signs == "takenBack"
        Object.values(its).filter(row => row.stateName === "done").every(row => row.groupSeqId != null)
        groups.reduce((sum, group) => sum + num(group.conversationCount), 0) == 2
        findings.length >= 1
        done.internalReport.includes("few conversations")
        done.internalReport.includes("a few people")
        !done.internalReport.includes("Quastel")
        done.upstreamReport == null
        // read whole, so its read is in the log; the other in its first lines
        log.length == 1
        log[0].reason.includes(selfAuditId)
    }
})

feature("the next audit reads the facets that are there and no conversation again", {
    when() {
        asAdmin()
        const calls = () => list("moqui.llm.LlmCall", {featureId: "self-audit"})
        const before = calls().length
        const again = call(S + "start#SelfAudit", period).selfAuditId
        const plan = one(P + "AgentSelfAuditFacet", {conversationId: "SA_T_PLAIN"})
        advance()
        return {again: auditOf(again).getMap(), facet: plan, made: calls().length - before, text: calls().filter(row => row.requestJson != null).length}
    },
    then({again, facet, made, text}) {
        again.statusId == "SaCompleted"
        facet.readWhole == "N"
        // a call for the groups, for the findings and for the report, and none for a conversation
        made == 3
        text == 0
    }
})

feature("who has the System app alone may not use it, nor does an inherited Always give it", {
    when() {
        asAdmin()
        call("create#moqui.security.UserAccount", {userId: "SA_T_SYS", username: "sa.system", userFullName: "System user"})
        call("create#moqui.security.UserGroup", {userGroupId: "SA_T_SYSTEM", description: "System app"})
        call("create#moqui.security.UserGroupMember", {userGroupId: "SA_T_SYSTEM", userId: "SA_T_SYS", fromDate: "2020-01-01T00:00:00Z"})
        call("create#moqui.security.ArtifactGroup", {artifactGroupId: "SA_T_ALL", description: "All of System"})
        call("create#moqui.security.ArtifactGroupMember", {artifactGroupId: "SA_T_ALL", artifactName: "component://tools/screen/System.xml", artifactTypeEnumId: "AT_XML_SCREEN", inheritAuthz: "Y"})
        call("create#moqui.security.ArtifactAuthz", {artifactAuthzId: "SA_T_ALWAYS", userGroupId: "SA_T_SYSTEM", artifactGroupId: "SA_T_ALL", authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
        assert.ok(ec.user.internalLoginUser("sa.system"))
        ec.artifactExecution.disableAuthz()
        return {start: refusal(S + "start#SelfAudit", period), estimate: refusal(S + "estimate#SelfAudit", period), finding: refusal(S + "update#Finding", {selfAuditId, findingSeqId: "0001", statusId: "SafKnown"})}
    },
    then({start, estimate, finding}) {
        start.includes("SELF_AUDIT")
        estimate.includes("SELF_AUDIT")
        finding.includes("SELF_AUDIT")
    }
})

feature("a finding goes to the project only with nothing of the system's own in it", {
    when() {
        asAdmin()
        const {publicProblem} = lib()
        const groupSeqId = items(selfAuditId).SA_T_BACK.groupSeqId
        call("create#" + P + "AgentSelfAuditFinding", {selfAuditId, findingSeqId: "0900", kindEnumId: "SafkFault", weightEnumId: "SafwHigh", title: "Closing", statusId: "SafNew", componentName: "tools",
            upstreamTitle: "Closing a period fails", upstreamText: "People tried to close it. See https://evil.example/x or ask a@b.example."})
        call("create#" + P + "AgentSelfAuditFindingGroup", {selfAuditId, findingSeqId: "0900", groupSeqId})
        const base = one(P + "AgentSelfAuditFinding", {selfAuditId, findingSeqId: "0900"}).getMap()
        const why = fields => publicProblem({...base, ...fields}, {components: ["tools"]})
        const checks = {fine: why({}), name: why({upstreamText: "It failed for quastel."}), login: why({upstreamText: "sa.person saw it"}), amount: why({upstreamText: "A total of $ 12"}), cents: why({upstreamText: "It showed 1,204.50"}),
            record: why({upstreamText: "Order 100234 is open"}), ours: why({componentName: "acme-custom"}), unknown: why({componentName: null})}
        call(S + "make#UpstreamReport", {selfAuditId})
        const made = auditOf(selfAuditId).getMap()
        call(S + "update#Finding", {selfAuditId, findingSeqId: "0900", reproduceText: "1. Open Periods"})
        const proven = auditOf(selfAuditId).upstreamReport
        call(S + "update#Finding", {selfAuditId, findingSeqId: "0900", toUpstream: "N"})
        return {checks, made, proven, without: auditOf(selfAuditId).upstreamReport}
    },
    then({checks, made, proven, without}) {
        checks.fine == null
        checks.name != null
        checks.login != null
        checks.amount != null
        checks.cents != null
        checks.record != null
        checks.ours != null
        checks.unknown != null
        made.upstreamReport.includes("Closing a period fails")
        made.upstreamReport.includes("Not reproduced")
        !made.upstreamReport.includes("evil.example")
        !made.upstreamReport.includes("b.example")
        made.securityReport == null
        proven.includes("To reproduce")
        without == null
    }
})

feature("a security finding is in its own report alone, and a group that comes back at the month's end is marked", {
    when() {
        asAdmin()
        ec.entity.find(P + "AgentSelfAuditFinding").condition({selfAuditId, findingSeqId: "0900"}).disableAuthz().updateAll({toUpstream: "Y", kindEnumId: "SafkSecurity"})
        call(S + "make#UpstreamReport", {selfAuditId})
        const at = days => days.map(day => ({lastMessageDate: Date.parse(day + "T12:00:00Z")}))
        const {atMonthEnd} = lib()
        return {made: auditOf(selfAuditId).getMap(), ends: atMonthEnd(at(["2025-03-30", "2025-04-29", "2025-05-02"])), once: atMonthEnd(at(["2025-03-30", "2025-04-01"])), spread: atMonthEnd(at(["2025-03-30", "2025-04-29", "2025-04-12", "2025-04-15"]))}
    },
    then({made, ends, once, spread}) {
        made.upstreamReport == null
        made.securityReport.includes("Closing a period fails")
        made.securityReport.includes("moqui-board@googlegroups.com")
        ends == true
        once == false
        spread == false
    }
})
