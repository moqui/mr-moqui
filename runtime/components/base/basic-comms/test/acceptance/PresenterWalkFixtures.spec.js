// The presenter walk's fixtures (test/acceptance/client/PresenterFlow, plans/archive/Assist-Presenter.md §4): a presenter
// profile that john.doe may use, whose run-as user is a service user that only views BasicComms (D22) and whose chat user
// opens the call page (D28), on a model of the scripted fake (crates/moqui-llm/src/provider/fake.rs), which calls the
// tools a request names; and the walk's people (john.doe and calls.client.b) use agents, john.doe as an AgentAdmin. The
// basic-comms acceptance suite's server turns the presenter on, with a child browser worker.
// The rows are made only when missing. Not demo data, so no production load reaches it.
const PROFILE = "PRESENTER_WALK"
const VIEW_GROUP = "PRESENTER_WALK_VIEW"
const FEATURE = "presenterWalk"
// john.doe, who starts the presenter and stores its profile, and calls.client.b, whose ask runs as them
const PEOPLE_GROUP = "PRESENTER_WALK_PEOPLE"
const ADMIN_GROUP = "PRESENTER_WALK_ADMIN"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
function ensure(entity, key, fields) {
    sys(() => {
        if (ec.entity.find(entity).condition(key).count() > 0) return
        const value = ec.entity.makeValue(entity)
        value.setFields(Object.assign({}, key, fields || {}), true, null, null)
        value.create()
    })
}
// a service user: no password, so no way to sign in but the presenter's one-time keys
function serviceUser(username, fullName, group) {
    const existing = sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", username).one())
    const userId = existing ? existing.userId : username.toUpperCase().replace(/\./g, "_")
    ensure("moqui.security.UserAccount", {userId}, {username, userFullName: fullName, disabled: "N"})
    ensure("moqui.security.UserGroupMember", {userGroupId: group, userId}, {fromDate: ec.user.nowTimestamp})
    return userId
}

feature("the walk's presenter profile, its two service users and its scripted model exist", {
    when() {
        // an administrator's to give, with authorization off too (admin/GrantGuard.js)
        login("john.doe")
        ensure("moqui.security.UserGroup", {userGroupId: VIEW_GROUP}, {description: "Presenter walk: views BasicComms"})
        ensure("moqui.security.ArtifactAuthz", {artifactAuthzId: VIEW_GROUP}, {userGroupId: VIEW_GROUP,
            artifactGroupId: "BASIC_COMMS", authzTypeEnumId: "AUTHZT_ALLOW", authzActionEnumId: "AUTHZA_VIEW"})
        const viewer = serviceUser("presenter.walk.viewer", "Comms viewer", VIEW_GROUP)
        const chat = serviceUser("presenter.walk.assist", "Walk Assist", "BASIC_COMMS_USERS")
        ensure("moqui.llm.LlmEndpoint", {llmEndpointId: "PRESENTER_WALK_FAKE"}, {protocol: "fake", baseUrl: "https://fake.invalid",
            description: "The presenter walk's scripted model"})
        ensure("moqui.llm.LlmModel", {modelId: "PRESENTER_WALK_MODEL"}, {llmEndpointId: "PRESENTER_WALK_FAKE", providerModel: "fake",
            tier: "balanced", contextWindow: 200000})
        ensure("moqui.llm.LlmFeatureBinding", {featureId: FEATURE}, {modelId: "PRESENTER_WALK_MODEL", reasoningLevel: "none"})
        // the walk's people use agents; john.doe stores the profile as an AgentAdmin, with its checks of the two users
        for (const [group, permissions, usernames] of [[PEOPLE_GROUP, ["AgentUse"], ["john.doe", "calls.client.b"]],
                [ADMIN_GROUP, ["AgentAdmin"], ["john.doe"]]]) {
            ensure("moqui.security.UserGroup", {userGroupId: group}, {description: "Presenter walk: " + permissions.join(", ")})
            for (const permission of permissions) {
                ensure("moqui.security.UserGroupPermission", {userGroupId: group, userPermissionId: permission},
                    {fromDate: ec.user.nowTimestamp})
            }
            for (const username of usernames) {
                const account = sys(() => ec.entity.find("moqui.security.UserAccount").condition("username", username).one())
                if (account) ensure("moqui.security.UserGroupMember", {userGroupId: group, userId: account.userId},
                    {fromDate: ec.user.nowTimestamp})
            }
        }
        login("john.doe")
        const stored = sys(() => ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", PROFILE).count()) > 0 ? {} :
            sys(() => call("org.moqui.agent.AgentAdminServices.store#AgentDefinition", {agentId: PROFILE, agentName: "Walk presenter",
                description: "The presenter walk's profile", surfaces: "presenter", runAsUserId: viewer, chatUserId: chat,
                featureId: FEATURE, startPath: "/qapps/BasicComms/Chat"}))
        const errors = ec.message.hasError() ? ec.message.errorsString : ""
        ec.message.clearErrors()
        return {viewer, chat, stored, errors}
    },
    then({viewer, chat, errors}) {
        viewer != null
        chat != null
        errors == ""
    }
})
