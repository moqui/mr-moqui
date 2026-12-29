// System › LLM shows an administrator whose group had AgentAudit taken away, and has AgentAdmin alone, what ran and how it ended, and of another user's content
// nothing: a provider's words of an error are shown for the user's own call (get#LlmCallContent), and the search of the
// conversations takes a condition or an order on the fields it lists only.
// With AgentAudit a person reads it, and each reading is logged; an agent of theirs is shown what is shown without it.
// Run: ./moq test tools --spec LlmContentReaders
const [OWN, OTHERS] = ["SPEC_LCR_OWN", "SPEC_LCR_OTHERS"]
const CONVERSATION = "SPEC_LCR_CONV"
const [RUN, OWN_RUN] = ["SPEC_LCR_RUN", "SPEC_LCR_OWN_RUN"], APPROVAL = "SPEC_LCR_APPROVAL", SKILL = "SPEC_LCR_SKILL"
const rows = [
    ["moqui.llm.LlmCall", "callId", [OWN, OTHERS]],
    ["moqui.agent.AgentAuditLog", "targetUserId", ["SPEC_LCR_USER"]],
    ["moqui.agent.AgentApproval", "agentApprovalId", [APPROVAL]],
    ["moqui.agent.AgentRun", "agentRunId", [RUN, OWN_RUN]],
    ["moqui.agent.AgentSkill", "skillId", [SKILL]],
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
/** The page as john.doe has it; agent: as an agent of theirs has it. */
function page(path, parameters, agent = false) {
    const test = ec.screen.makeTest().rootScreen("component://tools/screen/System.xml").renderMode(agent ? "tui" : "qvt").withStaticData()
    const {output, errorMessages} = (agent ? test.agent() : test)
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

feature("with AgentAudit an agent is shown what is shown without it, and a person reads another's run once it is asked for by its id", {
    given() {
        auditOfAdmin(true)
        sys(() => {
            const make = (entity, fields) => ec.entity.makeValue(entity).setFields(fields, true, null, null).create()
            for (const [agentRunId, userId] of [[RUN, "SPEC_LCR_USER"], [OWN_RUN, "EX_JOHN_DOE"]])
                make("moqui.agent.AgentRun", {agentRunId, userId, agentId: "assist", conversationId: agentRunId === RUN ? CONVERSATION : null, statusId: "AgrCompleted",
                    submittedDate: ec.user.nowTimestamp, resultJson: JSON.stringify({text: agentRunId + "-WORDS"}), errorText: agentRunId + "-WORDS"})
            make("moqui.agent.AgentApproval", {agentApprovalId: APPROVAL, agentRunId: RUN, userId: "SPEC_LCR_USER", argumentsJson: "{\"note\": \"THEIR-WORDS\"}",
                requestedDate: ec.user.nowTimestamp})
            make("moqui.agent.AgentSkill", {skillId: SKILL, skillName: "spec-lcr-skill", title: "Steps", skillKind: "how-to", body: "THEIR-WORDS",
                ownerUserId: "SPEC_LCR_USER", statusId: "AgskPublished", provenance: "learned", versionNum: 1})
        })
        login("john.doe")
    },
    when() {
        const readings = () => sys(() => Array.from(ec.entity.find("moqui.agent.AgentAuditLog").condition("targetUserId", "SPEC_LCR_USER").list(), row => row.agentRunId))
        const agent = [["Conversations/ConversationDetail", {conversationId: CONVERSATION}], ["Runs/RunDetail", {runId: RUN}], ["Approvals/ApprovalDetail", {approvalId: APPROVAL}],
            ["Calls/CallDetail", {callId: OTHERS}], ["Evals/Runs", {runId: RUN}], ["Skills/SkillDetail", {skillId: SKILL}]].map(([path, ids]) => ({path, ...page(path, ids, true)}))
        const none = readings()
        const list = page("Evals/Runs", {}), listed = readings()
        const one = page("Evals/Runs", {runId: RUN})
        return {agent, none, list, listed, one, read: readings()}
    },
    then({agent, none, list, listed, one, read}) {
        assert.deepEqual(agent.map(({path, errors}) => [path, errors]), agent.map(({path}) => [path, ""]))
        assert.deepEqual(agent.filter(({output}) => /-WORDS/.test(output)).map(({path}) => path), [])
        agent.slice(0, 5).every(({output}) => output.includes("AgentAudit permission"))
        none.length == 0
        list.errors + one.errors == ""
        list.output.includes(OWN_RUN + "-WORDS") && list.output.includes(RUN) && !list.output.includes(RUN + "-WORDS")
        listed.length == 0
        one.output.includes(RUN + "-WORDS")
        assert.deepEqual(read, [RUN])
    }
})
