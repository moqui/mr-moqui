// System › LLM shows an administrator whose group had AgentAudit taken away, and has AgentAdmin alone, what ran and how it ended, and of another user's content
// nothing: a provider's words of an error are shown for the user's own call (get#LlmCallContent), and the search of the
// conversations takes a condition or an order on the fields it lists only.
// Run: ./moq test tools --spec LlmContentReaders
const [OWN, OTHERS] = ["SPEC_LCR_OWN", "SPEC_LCR_OTHERS"]
const CONVERSATION = "SPEC_LCR_CONV"
const rows = [
    ["moqui.llm.LlmCall", "callId", [OWN, OTHERS]],
    ["moqui.agent.AgentConversation", "conversationId", [CONVERSATION]]
]

function sys(run) {
    const was = ec.artifactExecution.disableAuthz()
    try { return run() } finally { if (!was) ec.artifactExecution.enableAuthz() }
}
/** ADMIN's own grant of AgentAudit, which is there as shipped. */
const auditOfAdmin = on => sys(() => {
    const grant = ec.entity.makeValue("moqui.security.UserGroupPermission").setFields(
        {userGroupPermissionId: "SEED_UGP_1285", userGroupId: "ADMIN", userPermissionId: "AgentAudit", fromDate: 0}, true, null, null)
    if (on) grant.createOrUpdate()
    else grant.delete()
})
const removeAll = () => sys(() => rows.forEach(([entity, key, ids]) => ec.entity.find(entity).condition(key, "in", ids).deleteAll()))
function page(path, parameters) {
    const {output, errorMessages} = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode("qvt").withStaticData()
        .render("Llm/" + path, {...parameters, lastStandalone: "true"}, null)
    ec.message.clearAll()
    return {output: String(output || ""), errors: Array.from(errorMessages || []).join(" | ")}
}

spec({
    setupSpec() {
        login("john.doe")
        removeAll()
        auditOfAdmin(false)
        sys(() => {
            const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
            for (const [callId, userId] of [[OWN, "EX_JOHN_DOE"], [OTHERS, "SPEC_LCR_USER"]])
                make("moqui.llm.LlmCall", {callId, userId, startDate: ec.user.nowTimestamp, httpStatus: 400, errorClass: "SpecErrorClass",
                    errorText: "refused: " + callId + "-WORDS", pairedNodeId: callId === OTHERS ? "SPEC_LCR_NODE" : null})
            make("moqui.agent.AgentConversation", {conversationId: CONVERSATION, userId: "SPEC_LCR_USER", agentId: "assist",
                pageStateJson: "{\"path\": \"/spec\"}", lastMessageDate: ec.user.nowTimestamp})
        })
    },
    cleanupSpec() {
        ec.message.clearAll()
        login("john.doe")
        removeAll()
        auditOfAdmin(true)
    }
})

feature("a call's error is told by its class and status to an administrator, and in the provider's words to the call's own user", {
    when() {
        return {own: page("Calls/CallDetail", {callId: OWN}), others: page("Calls/CallDetail", {callId: OTHERS})}
    },
    then({own, others}) {
        own.errors + others.errors == ""
        own.output.includes(OWN + "-WORDS")
        !others.output.includes("-WORDS") && others.output.includes("needs the AgentAudit permission")
        others.output.includes("SpecErrorClass")
    }
})

feature("a call names the paired node it was made for, and the calls of one node are found by it", {
    when() {
        return {
            others: page("Calls/CallDetail", {callId: OTHERS}),
            node: page("Calls/CallList", {pairedNodeId: "SPEC_LCR_NODE"})
        }
    },
    then({others, node}) {
        others.errors + node.errors == ""
        others.output.includes("SPEC_LCR_NODE")
        node.output.includes(OTHERS) && !node.output.includes(OWN)
    }
})

feature("the conversations are found by the fields listed, and a condition on any other field is none", {
    when() {
        const listed = ["conversationId", "userId", "agentId", "surfaceEnumId", "statusId", "activeRunId", "lastMessageSeq",
            "lastMessageDate", "recordEntityName", "recordId", "createdDate"]
        // a condition on each other field, that no conversation meets
        const others = Object.fromEntries(
            ec.entity.getEntityDefinition("moqui.agent.AgentConversation").getAllFieldNames()
                .filter(name => !listed.includes(name)).map(name => [name, "7"])
        )
        return {
            page: page("Conversations/ConversationList", {userId: "SPEC_LCR_USER", userId_op: "begins", orderByField: "-createdDate", ...others}),
            unmet: page("Conversations/ConversationList", {userId: "SPEC_LCR_USER", recordId: "SPEC-NO-SUCH"})
        }
    },
    then({page, unmet}) {
        page.errors == "" && page.output.includes(CONVERSATION)
        !unmet.output.includes(CONVERSATION)
    }
})
