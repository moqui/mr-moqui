// K3 of the data model review (plans/archive/Data-Model-Review.md): the agent and LLM keys are named for their entity
// (agentRunId, agentMessageId, agentApprovalId, agentDatasetId, llmApiClientId, remoteEndpointId, mcpOAuthGrantId),
// while the services keep the public names their callers use, in and out: runId, approvalId, messageId, datasetId,
// clientId, endpointId and the device list's grantId (the desktop's Account screen reads it). The audit view's rows
// answer by the old names too: a whole row in an answer keeps its keys.
// get#AgentAuditView is the admin screens' (AT_SERVICE authz is off here); the run is the viewer's own, so its content
// shows. The drawer's own answers (runId of a turn) are checked by the host tests (crates/moqui-host/tests/it/assist.rs).
// Run: ./moq test framework --spec AgentKeyNames
const AUDIT = "org.moqui.agent.AgentAdminServices.get#AgentAuditView"
const RUN = "K3_SPEC_RUN", CONVERSATION = "K3_SPEC_CONV", MESSAGE = "K3_SPEC_MSG", APPROVAL = "K3_SPEC_APPR"
const AGENT = "K3_SPEC_AGENT", REMOTE_AGENT = "K3_SPEC_REMOTE", DATASET = "K3_SPEC_DS", CLIENT = "K3_SPEC_CLIENT"
const ADMIN_ID = "K3_SPEC_ADMIN", ADMIN_NAME = "k3.spec.admin", GROUP = "K3_SPEC_ADMINS", APP_PASSWORD = "K3_SPEC_APW"
const OAUTH_CLIENT = "K3_SPEC_OAC", GRANT = "K3_SPEC_GRANT"

const sys = (body) => { ec.artifactExecution.disableAuthz(); try { return body() } finally { ec.artifactExecution.enableAuthz() } }
const put = (entity, fields) => { const value = ec.entity.makeValue(entity); value.setFields(fields, true, null, null); value.create() }
const one = (entity, fields) => sys(() => ec.entity.find(entity).condition(fields).one())
const call = (name, parameters) => {
    try { return ec.service.sync().name(name).parameters(parameters).call() || {} }
    finally { ec.message.clearErrors() }
}

function removeAll() {
    sys(() => {
        const del = (entity, field, value) => ec.entity.find(entity).condition(field, value).deleteAll()
        del("moqui.agent.AgentApproval", "agentApprovalId", APPROVAL)
        del("moqui.agent.AgentMessagePart", "agentMessageId", MESSAGE)
        del("moqui.agent.AgentMessage", "agentMessageId", MESSAGE)
        del("moqui.agent.AgentRun", "agentRunId", RUN)
        del("moqui.agent.AgentConversation", "conversationId", CONVERSATION)
        del("moqui.agent.AgentDatasetItem", "agentDatasetId", DATASET)
        del("moqui.agent.AgentDataset", "agentDatasetId", DATASET)
        del("moqui.agent.AgentRemoteEndpoint", "remoteEndpointId", REMOTE_AGENT)
        ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", "in", [AGENT, REMOTE_AGENT]).deleteAll()
        del("moqui.llm.LlmApiClient", "llmApiClientId", CLIENT)
        del("moqui.agent.AgentMcpOAuthGrant", "mcpOAuthGrantId", GRANT)
        del("moqui.agent.AgentMcpOAuthClient", "mcpOAuthClientId", OAUTH_CLIENT)
        del("moqui.security.UserAppPassword", "appPasswordId", APP_PASSWORD)
        del("moqui.security.UserGroupMember", "userGroupId", GROUP)
        del("moqui.security.UserGroupPermission", "userGroupId", GROUP)
        del("moqui.security.UserGroup", "userGroupId", GROUP)
        del("moqui.security.UserAccount", "userId", ADMIN_ID)
    })
}

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        removeAll()
        sys(() => {
            const now = ec.user.nowTimestamp
            const day = 24 * 3600 * 1000
            put("moqui.agent.AgentConversation", {conversationId: CONVERSATION, userId: ec.user.userId, agentId: "assist",
                surfaceEnumId: "AgsfDrawer"})
            put("moqui.agent.AgentRun", {agentRunId: RUN, conversationId: CONVERSATION, userId: ec.user.userId, agentId: "assist",
                surfaceEnumId: "AgsfDrawer", statusId: "AgrCompleted", submittedDate: now, endedDate: now})
            put("moqui.agent.AgentMessage", {agentMessageId: MESSAGE, conversationId: CONVERSATION, agentRunId: RUN,
                messageSeq: 1, role: "user", createdDate: now})
            put("moqui.agent.AgentMessagePart", {agentMessageId: MESSAGE, partSeq: 1, partKindEnumId: "AgpkText", textValue: "Hello"})
            put("moqui.agent.AgentApproval", {agentApprovalId: APPROVAL, agentRunId: RUN, userId: ec.user.userId, agentId: "assist",
                statusId: "AgaPending", targetKind: "service", targetName: "org.moqui.impl.BasicServices.noop", requestedDate: now})
            put("moqui.agent.AgentDefinition", {agentId: AGENT, agentName: "K3 spec agent", surfaces: "job"})
            put("moqui.agent.AgentDefinition", {agentId: REMOTE_AGENT, agentName: "K3 spec remote member", surfaces: "chat",
                chatUserId: "EX_JOHN_DOE"})
            put("moqui.agent.AgentDataset", {agentDatasetId: DATASET, datasetName: "K3 spec", versionNum: 0, createdDate: now})
            // a live MCP OAuth grant of john.doe's: a device row of get#UserDeviceKeys
            put("moqui.agent.AgentMcpOAuthClient", {mcpOAuthClientId: OAUTH_CLIENT, clientName: "K3 spec client", createdDate: now})
            put("moqui.agent.AgentMcpOAuthGrant", {mcpOAuthGrantId: GRANT, mcpOAuthClientId: OAUTH_CLIENT, userId: ec.user.userId,
                loginKey: "k3-spec-not-a-key-hash", approvedDate: now,
                refreshExpireDate: ec.user.timestampMillis(now) + day})
            put("moqui.security.UserAccount", {userId: ADMIN_ID, username: ADMIN_NAME, userFullName: "K3 spec admin"})
            put("moqui.security.UserGroup", {userGroupId: GROUP, description: "K3 spec agent administrators"})
            put("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "AgentAdmin", fromDate: now})
            put("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: ADMIN_ID, fromDate: now})
            put("moqui.security.UserAppPassword", {appPasswordId: APP_PASSWORD, userId: ADMIN_ID, name: "K3 spec", scope: "ai",
                passwordHash: "k3-spec-not-a-hash", createdDate: now})
        })
    },
    cleanupSpec() {
        ec.message.clearErrors()
        login("john.doe")
        removeAll()
    },
})

feature("a run and an approval are asked for by runId and approvalId and answer by those names", {
    when() {
        const audit = (parameters) => sys(() => ec.service.sync().name(AUDIT).parameters(parameters).call() || {})
        return {byRun: audit({runId: RUN}), byConversation: audit({conversationId: CONVERSATION}),
            byApproval: audit({approvalId: APPROVAL})}
    },
    then({byRun, byConversation, byApproval}) {
        byRun.shown === true
        byRun.approvalList.length == 1
        byRun.approvalList[0].approvalId == APPROVAL
        byRun.approvalList[0].runId == RUN
        byRun.approvalList[0].agentApprovalId === undefined
        byConversation.runList.length == 1
        byConversation.runList[0].runId == RUN
        byConversation.runList[0].agentRunId === undefined
        byConversation.messageList.length == 1
        byConversation.messageList[0].runId == RUN
        byConversation.messageList[0].messageId == MESSAGE
        byConversation.messageList[0].text.includes("Hello")
        byApproval.approval.approvalId == APPROVAL
        byApproval.approval.runId == RUN
    },
})

feature("start#AgentRun answers runId, the key of the run it made", {
    when() {
        const started = sys(() => call("org.moqui.agent.AgentServices.start#AgentRun",
            {agentId: AGENT, messageText: "K3 spec", surface: "job"}))
        const run = started.runId ? one("moqui.agent.AgentRun", {agentRunId: started.runId}) : null
        if (started.runId) sys(() => call("org.moqui.agent.AgentServices.cancel#AgentRun", {runId: started.runId}))
        return {started, run}
    },
    then({started, run}) {
        !!started.runId
        run != null
        run.agentId == AGENT
    },
})

feature("the eval services take datasetId and store it as agentDatasetId", {
    when() {
        const added = call("org.moqui.agent.AgentEvalServices.add#DatasetItem", {datasetId: DATASET, inputText: "K3 case"})
        return {added, item: added.itemId ? one("moqui.agent.AgentDatasetItem", {itemId: added.itemId}) : null}
    },
    then({added, item}) {
        !!added.itemId
        item.agentDatasetId == DATASET
    },
})

feature("the device list names an MCP grant by grantId", {
    when() {
        // as the Account screen calls it: the artifact check is the screen's
        return {devices: Array.from(sys(() => call("org.moqui.impl.UserServices.get#UserDeviceKeys", {})).deviceList || [])}
    },
    then({devices}) {
        devices.some(device => device.grantId == GRANT && device.deviceName == "K3 spec client (MCP)")
    },
})

feature("store#LlmApiClient and store#AgentRemoteEndpoint keep clientId and endpointId in and out", {
    when() {
        ec.user.internalLoginUser(ADMIN_NAME)
        try {
            const client = sys(() => call("org.moqui.agent.AgentAdminServices.store#LlmApiClient",
                {clientId: CLIENT, userId: ADMIN_ID, appPasswordId: APP_PASSWORD, scopes: "a2a", description: "K3 spec"}))
            const endpoint = sys(() => call("org.moqui.agent.RemoteAgentServices.store#AgentRemoteEndpoint",
                {agentId: REMOTE_AGENT, kindEnumId: "ArekWebhook", url: "https://hooks.example.com/k3-spec"}))
            return {client, endpoint, clientRow: one("moqui.llm.LlmApiClient", {llmApiClientId: CLIENT}),
                endpointRow: one("moqui.agent.AgentRemoteEndpoint", {remoteEndpointId: REMOTE_AGENT}),
                agent: one("moqui.agent.AgentDefinition", {agentId: REMOTE_AGENT})}
        } finally { logout(); login("john.doe") }
    },
    then({client, endpoint, clientRow, endpointRow, agent}) {
        client.clientId == CLIENT
        clientRow.userId == ADMIN_ID
        endpoint.endpointId == REMOTE_AGENT
        endpointRow.url == "https://hooks.example.com/k3-spec"
        agent.remoteEndpointId == REMOTE_AGENT
    },
})
