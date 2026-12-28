// System › LLM › Agents (plans/archive/LLM-A2A-Assist2.md AS4; org.moqui.agent.AgentAdminServices.store#AgentDefinition): an
// agent is stored only by an AgentAdmin holder, each field as the runtime reads it, refused whole when one does not
// read; a run-as or chat user other than the caller needs ADMIN_LOGIN_AS (a trigger may run as any agent's service
// user); a row changed since the editor read it is not overwritten; an agent's Constitution domains bring its
// application notes into its prompt. AgentDetail renders once in qvt, with a routine member's setup, and its own form's
// stamp saves through it.
// Run: ./moq test tools --spec LlmAgents
const STORE = "org.moqui.agent.AgentAdminServices.store#AgentDefinition"
const AGENT = "spec-agent"
// the agent's remote member endpoint, a Claude Code routine: the screen shows the routine's setup
const ENDPOINT = "SPEC_AGENT_ROUTINE"
// an agent administrator without ADMIN_LOGIN_AS, and an account in no group; the framework ships neither
const ADMIN_ID = "SPEC_AGENT_ADMIN", ADMIN_NAME = "spec.agent.admin"
const OUTSIDER_ID = "SPEC_AGENT_OUTSIDER", OUTSIDER_NAME = "spec.agent.outsider"
const GROUP = "SPEC_AGENT_ADMINS"
const systemRoot = "component://tools/screen/System.xml"

// the service's own checks (AgentAdmin, ADMIN_LOGIN_AS): artifact authorization, which grants these services through
// ADMIN alone and refuses everyone else before the body runs, is left aside so the checks are what decides
function call(params) {
    ec.artifactExecution.disableAuthz()
    let out
    try { out = ec.service.sync().name(STORE).parameters(params).call() || {} } finally { ec.artifactExecution.enableAuthz() }
    const errors = ec.message.getErrorsString()
    const messages = String(ec.message.messagesString || "")
    ec.message.clearAll()
    return Object.assign({}, out, {errors, messages})
}
const row = () => ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", AGENT).disableAuthz().one()
const asUser = (username, body) => {
    ec.user.internalLoginUser(username)
    try {
        return body()
    } finally {
        logout()
        assert.ok(ec.user.internalLoginUser("john.doe"))
    }
}
function removeAll() {
    ec.artifactExecution.disableAuthz()
    ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", AGENT).deleteAll()
    ec.entity.find("moqui.agent.AgentRemoteEndpoint").condition("remoteEndpointId", ENDPOINT).deleteAll()
    ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", GROUP).deleteAll()
    ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", GROUP).deleteAll()
    ec.entity.find("moqui.security.UserGroup").condition("userGroupId", GROUP).deleteAll()
    ec.entity.find("moqui.security.UserAccount").condition("userId", "in", [ADMIN_ID, OUTSIDER_ID]).deleteAll()
    ec.artifactExecution.enableAuthz()
}

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        removeAll()
        ec.artifactExecution.disableAuthz()
        const make = (entity, fields) => { const value = ec.entity.makeValue(entity); value.setFields(fields, true, null, null); value.create() }
        make("moqui.security.UserAccount", {userId: ADMIN_ID, username: ADMIN_NAME, userFullName: "Spec Agent Admin"})
        make("moqui.security.UserAccount", {userId: OUTSIDER_ID, username: OUTSIDER_NAME, userFullName: "Spec Agent Outsider"})
        make("moqui.security.UserGroup", {userGroupId: GROUP, description: "Spec agent administrators"})
        make("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "AgentAdmin", fromDate: ec.user.nowTimestamp})
        make("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: ADMIN_ID, fromDate: ec.user.nowTimestamp})
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearErrors()
        assert.ok(ec.user.internalLoginUser("john.doe"))
        removeAll()
    },
})

feature("only an AgentAdmin holder stores an agent", {
    when() { return asUser(OUTSIDER_NAME, () => ({refused: call({agentId: AGENT, agentName: "Not mine"}), after: row()})) },
    then({refused, after}) {
        refused.errors.includes("AgentAdmin")
        after == null
    }
})

feature("an agent is stored as the runtime reads it, and a field that would not read refuses the whole change", {
    when() {
        return asUser(ADMIN_NAME, () => {
            const made = call({agentId: AGENT, agentName: "Spec agent", surfaces: " Drawer, chat ,drawer", tier: "fast",
                constitutionDomains: "dev", canvasDialects: "openui", maxSteps: "8", startPath: "/apps"})
            const stored = row()
            const badSurface = call({agentId: AGENT, agentName: "Renamed", surfaces: "drawer,email"})
            const fileLocation = call({agentId: AGENT, instructionsLocation: "file:///etc/passwd"})
            // whom it is offered to, that no list shows it, and the screens it may be at
            const offered = call({agentId: AGENT, usePermissionId: "AgentAdmin", isListed: "N", screenPaths: "/qapps/, /apps/system"})
            const noPermission = call({agentId: AGENT, usePermissionId: "NoSuchPermission"})
            const startOutside = call({agentId: AGENT, screenPaths: "/apps/system"})
            const badId = call({agentId: "2 agents", agentName: "Bad"})
            // an agent that acts as another account is Login as; the caller's own account is theirs to name
            const another = call({agentId: AGENT, runAsUserId: "EX_JOHN_DOE"})
            const own = call({agentId: AGENT, runAsUserId: ADMIN_ID})
            const sfc = call({agentId: AGENT, canvasDialects: "openui,vue-sfc"})
            const read = row()
            const stale = call({agentId: AGENT, agentName: "Stale", lastUpdatedStamp: stored.lastUpdatedStamp})
            const fresh = call({agentId: AGENT, agentName: "Fresh", lastUpdatedStamp: read.lastUpdatedStamp})
            return {made, stored, badSurface, fileLocation, offered, noPermission, startOutside, badId, another, own, sfc, after: row()}
        })
    },
    then({made, stored, badSurface, fileLocation, offered, noPermission, startOutside, badId, another, own, sfc, after}) {
        made.errors == "" && made.created == true
        stored.surfaces == "drawer,chat" && stored.tier == "fast" && stored.constitutionDomains == "dev" && stored.maxSteps == 8
        badSurface.errors.includes("email is not a surface")
        fileLocation.errors.includes("component's Markdown file")
        offered.errors == ""
        noPermission.errors.includes("there is no permission NoSuchPermission")
        startOutside.errors.includes("not under one of screenPaths")
        badId.errors.includes("cannot name an agent")
        another.errors.includes("ADMIN_LOGIN_AS")
        own.errors == ""
        sfc.errors == "" && sfc.messages.includes("Vue SFC canvases")
        // the refused changes left the row as the accepted ones made it
        after.agentName == "Fresh" && after.surfaces == "drawer,chat" && after.instructionsLocation == null
        after.usePermissionId == "AgentAdmin" && after.isListed == "N" && after.screenPaths == "/apps,/apps/system"
        after.runAsUserId == ADMIN_ID && after.canvasDialects == "openui,vue-sfc"
    }
})

feature("a row changed since the editor read it is not overwritten", {
    when() {
        return asUser(ADMIN_NAME, () => {
            const first = row().lastUpdatedStamp
            call({agentId: AGENT, description: "Changed elsewhere"})
            return {stale: call({agentId: AGENT, agentName: "Overwritten", lastUpdatedStamp: first}), after: row()}
        })
    },
    then({stale, after}) {
        stale.errors.includes("changed since it was read")
        after.agentName == "Fresh"
    }
})

feature("an agent's Constitution domains bring their application notes into its prompt", {
    when() {
        // as System › LLM › Prompt Preview calls it (the screen's grant), for john.doe's organization and language
        const preview = (agentId) => {
            ec.artifactExecution.disableAuthz()
            try {
                return ec.service.sync().name("org.moqui.agent.AgentAdminServices.get#PromptPreview")
                    .parameters({agentId, userId: "EX_JOHN_DOE"}).call() || {}
            } finally { ec.artifactExecution.enableAuthz(); ec.message.clearAll() }
        }
        return {text: String(preview(AGENT).systemText || ""), plain: String(preview("assist").systemText || "")}
    },
    then({text, plain}) {
        text.includes("\ndev: Run the build and tests before saying a change works.\n")
        plain.includes("C07 — ") && !plain.includes("\ndev: ")
    }
})

feature("System › LLM › Agents › Agent renders the agent and a routine member's setup, and its form's stamp saves through its transition", {
    when() {
        ec.artifactExecution.disableAuthz()
        try {
            ec.entity.makeValue("moqui.agent.AgentRemoteEndpoint").setFields({remoteEndpointId: ENDPOINT, kindEnumId: "ArekRoutine",
                url: "https://api.anthropic.com/v1/claude_code/routines/trig_spec/fire"}, true, null, null).createOrUpdate()
            ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", AGENT).updateAll({remoteEndpointId: ENDPOINT})
        } finally { ec.artifactExecution.enableAuthz() }
        let test = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt").withStaticData()
        const page = test.render("Llm/Agents/AgentDetail", {agentId: AGENT, lastStandalone: "true"}, null)
        const output = String(page.output || "")
        ec.message.clearErrors()
        // the stamp as the edit form holds it (its initial fields), posted back as the form posts it
        const stamp = (output.match(/'moquiFormName':'EditAgent','lastUpdatedStamp':'([^']+)'/) || [])[1] || ""
        const saved = ec.screen.makeTest().rootScreen(systemRoot).render("Llm/Agents/AgentDetail/storeAgent",
            {agentId: AGENT, agentName: "Saved from the form", lastUpdatedStamp: stamp}, "post")
        const savedErrors = Array.from(saved.errorMessages || []).join(" | ")
        ec.message.clearErrors()
        return {errors: Array.from(page.errorMessages || []).join(" | "), output, stamp, savedErrors, after: row()}
    },
    then({errors, output, stamp, savedErrors, after}) {
        errors == ""
        output.includes("Constitution domains") && output.includes("Runs as")
        output.includes("Model now") && output.includes("on its own")
        output.includes("Fresh")
        // a routine member: the .mcp.json to commit, its key left to the environment, and the saved prompt
        output.includes("Routine setup") && output.includes("MOQUI_MCP_KEY") && output.includes("/mcp")
        output.includes("routine-fire-payload")
        stamp != ""
        savedErrors == "" && after.agentName == "Saved from the form"
    }
})

feature("System › LLM › Models binds a worker agent's feature once a model is picked, and not before", {
    when() {
        const bind = (parameters) => {
            const saved = ec.screen.makeTest().rootScreen(systemRoot).render("Llm/Models/ModelList/storeBinding",
                Object.assign({featureId: "spec-explore"}, parameters), "post")
            const errors = Array.from(saved.errorMessages || []).join(" | ")
            ec.message.clearErrors()
            const row = ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", "spec-explore").disableAuthz().one()
            return {errors, modelId: row && row.modelId}
        }
        try {
            return {none: bind({modelId: "", reasoningLevel: "low"}), picked: bind({modelId: "default", reasoningLevel: "low"})}
        } finally {
            ec.entity.find("moqui.llm.LlmFeatureBinding").condition("featureId", "spec-explore").disableAuthz().deleteAll()
        }
    },
    then({none, picked}) {
        none.errors.includes("Pick the model") && !none.modelId
        picked.errors == "" && picked.modelId == "default"
    }
})
