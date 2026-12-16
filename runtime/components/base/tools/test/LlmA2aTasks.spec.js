// System › LLM › A2A Tasks (plans/archive/LLM-A2A-Assist2.md AS8): the A2A server's tasks are the runs of the a2a surface, and a
// selected task shows where its push configs post and how their deliveries went, never a config's token or
// credentials, nor a delivery's payload (the run's content, which Runs shows its own user or with AgentAudit). The task's
// context, its conversation, shows the run's status and dates as text (AI-UI-007). One render of each screen, in qvt.
// Run: ./moq test tools --spec LlmA2aTasks
const RUN = "SPEC_A2A_TASK", DRAWER_RUN = "SPEC_A2A_DRAWER", CONFIG = "SPEC_A2A_PUSH", DELIVERY = "SPEC_A2A_DELIVERY"
const CONVERSATION = "SPEC_A2A_CONTEXT"
const systemRoot = "component://tools/screen/System.xml"

function removeAll() {
    ec.artifactExecution.disableAuthz()
    ec.entity.find("moqui.agent.AgentPushDelivery").condition("agentPushDeliveryId", DELIVERY).deleteAll()
    ec.entity.find("moqui.agent.AgentPushConfig").condition("pushConfigId", CONFIG).deleteAll()
    ec.entity.find("moqui.agent.AgentRun").condition("agentRunId", "in", [RUN, DRAWER_RUN]).deleteAll()
    ec.entity.find("moqui.agent.AgentConversation").condition("conversationId", CONVERSATION).deleteAll()
    ec.artifactExecution.enableAuthz()
}

spec({
    setupSpec() {
        login("john.doe")
        removeAll()
        ec.artifactExecution.disableAuthz()
        const put = (entity, fields) => { const value = ec.entity.makeValue(entity); value.setFields(fields, true, null, null); value.create() }
        const now = ec.user.nowTimestamp
        put("moqui.agent.AgentConversation", {conversationId: CONVERSATION, userId: "EX_JOHN_DOE", agentId: "assist",
            surfaceEnumId: "AgsfA2a"})
        put("moqui.agent.AgentRun", {agentRunId: RUN, conversationId: CONVERSATION, userId: "EX_JOHN_DOE", agentId: "assist",
            surfaceEnumId: "AgsfA2a", statusId: "AgrCompleted", submittedDate: now, endedDate: now})
        put("moqui.agent.AgentRun", {agentRunId: DRAWER_RUN, userId: "EX_JOHN_DOE", agentId: "assist", surfaceEnumId: "AgsfDrawer",
            statusId: "AgrCompleted", submittedDate: now})
        put("moqui.agent.AgentPushConfig", {pushConfigId: CONFIG, agentRunId: RUN, userId: "EX_JOHN_DOE",
            url: "https://client.example/a2a/push", token: "SPEC-PUSH-TOKEN", createdDate: now})
        put("moqui.agent.AgentPushDelivery", {agentPushDeliveryId: DELIVERY, pushConfigId: CONFIG, agentRunId: RUN, eventSeq: 3,
            payloadJson: "{\"text\": \"SPEC-RUN-CONTENT\"}", attemptCount: 2, lastStatus: 502, lastError: "bad gateway",
            failedDate: now})
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearAll()
        login("john.doe")
        removeAll()
    },
})

feature("the tasks are the a2a runs, and a task's push shows where it posts and how it went, with no token or content", {
    when() {
        const render = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt").withStaticData()
            .render("Llm/A2aTasks", {runId: RUN, lastStandalone: "true"}, null)
        const out = {output: String(render.output || ""), errors: Array.from(render.errorMessages || []).join(" | ")}
        ec.message.clearAll()
        return out
    },
    then({output, errors}) {
        errors == ""
        output.includes(RUN) && !output.includes(DRAWER_RUN)
        output.includes("https://client.example/a2a/push") && output.includes("bad gateway") && output.includes("failed")
        !output.includes("SPEC-PUSH-TOKEN") && !output.includes("SPEC-RUN-CONTENT")
    }
})

feature("a task's conversation shows its run's status and dates as text, not the status id or epoch milliseconds", {
    when() {
        const render = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt").withStaticData()
            .render("Llm/Conversations/ConversationDetail", {conversationId: CONVERSATION, lastStandalone: "true"}, null)
        const out = {output: String(render.output || ""), errors: Array.from(render.errorMessages || []).join(" | ")}
        ec.message.clearAll()
        return out
    },
    then({output, errors}) {
        errors == ""
        output.includes(RUN) && output.includes("Completed") && !output.includes("AgrCompleted")
        // the displayed text, not the form's data (its lastUpdatedStamp is epoch milliseconds too)
        /RunList_submittedDate_0_display[^>]*><template v-slot:default>\d{4}-\d{2}-\d{2} \d{2}:\d{2}</.test(output)
        !/v-slot:default>\d{13}</.test(output)
    }
})
