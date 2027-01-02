// A gateway client's key made in System › LLM › Gateway › a client (plans/archive/LLM-A2A-Assist2.md AS7;
// org.moqui.agent.AgentAdminServices.make#LlmApiClientKey): only after a recent sign-in; a key of the client's user that
// opens the gateway alone, kept on the client as its hash and shown once, the one made before ending; a key of another
// account than yours needs ADMIN_LOGIN_AS; a client without the gateway scope gets none.
// Run: ./moq test tools --spec LlmGatewayKey
const MAKE = "org.moqui.agent.AgentAdminServices.make#LlmApiClientKey"
const ADMIN_ID = "SPEC_GWKEY_ADMIN", ADMIN_NAME = "spec.gwkey.admin"
const GROUP = "SPEC_GWKEY_ADMINS"
const OWN = "SPEC_GWKEY_OWN", MINE = "SPEC_GWKEY_MINE", JOHNS = "SPEC_GWKEY_JOHNS", NO_GATEWAY = "SPEC_GWKEY_A2A"
const CLIENTS = [OWN, MINE, JOHNS, NO_GATEWAY]
const systemRoot = "component://tools/screen/System.xml"

const client = (clientId) => ec.entity.find("moqui.llm.LlmApiClient").condition("llmApiClientId", clientId).disableAuthz().one()
const keysOf = (userId, clientId) => ec.entity.find("moqui.security.UserLoginKey")
    .condition({userId, deviceName: "LLM gateway client " + clientId}).disableAuthz().list()
// the service's own checks, past artifact authorization (which grants it through System's screens alone)
function make(clientId) {
    ec.artifactExecution.disableAuthz()
    let out
    try { out = ec.service.sync().name(MAKE).parameters({clientId}).call() || {} } finally { ec.artifactExecution.enableAuthz() }
    const errors = ec.message.getErrorsString()
    ec.message.clearAll()
    return Object.assign({}, out, {errors})
}
function page(path, params, method) {
    const render = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt")
        .render(path, Object.assign({lastStandalone: "true"}, params), method || null)
    const out = {output: String(render.output || ""), errors: Array.from(render.errorMessages || []).join(" | ")}
    ec.message.clearAll()
    return out
}
function removeAll() {
    ec.artifactExecution.disableAuthz()
    ec.entity.find("moqui.security.UserLoginKey").condition("deviceName", "in", CLIENTS.map(id => "LLM gateway client " + id)).deleteAll()
    ec.entity.find("moqui.llm.LlmApiClient").condition("llmApiClientId", "in", CLIENTS).deleteAll()
    ec.entity.find("moqui.security.UserGroupMember").condition("userGroupId", GROUP).deleteAll()
    ec.entity.find("moqui.security.UserGroupPermission").condition("userGroupId", GROUP).deleteAll()
    ec.entity.find("moqui.security.UserGroup").condition("userGroupId", GROUP).deleteAll()
    ec.entity.find("moqui.security.UserAccount").condition("userId", ADMIN_ID).deleteAll()
    ec.artifactExecution.enableAuthz()
}

spec({
    stepwise: true,
    setupSpec() {
        login("john.doe")
        removeAll()
        ec.artifactExecution.disableAuthz()
        const put = (entity, fields) => { const value = ec.entity.makeValue(entity); value.setFields(fields, true, null, null); value.create() }
        put("moqui.security.UserAccount", {userId: ADMIN_ID, username: ADMIN_NAME, userFullName: "Spec Gateway Key Admin"})
        put("moqui.security.UserGroup", {userGroupId: GROUP, description: "Spec gateway key administrators"})
        put("moqui.security.UserGroupPermission", {userGroupId: GROUP, userPermissionId: "AgentAdmin", fromDate: ec.user.nowTimestamp})
        put("moqui.security.UserGroupMember", {userGroupId: GROUP, userId: ADMIN_ID, fromDate: ec.user.nowTimestamp})
        put("moqui.llm.LlmApiClient", {llmApiClientId: OWN, userId: "EX_JOHN_DOE", scopes: "gateway", description: "john.doe's own"})
        put("moqui.llm.LlmApiClient", {llmApiClientId: MINE, userId: ADMIN_ID, scopes: "gateway", description: "the spec admin's"})
        put("moqui.llm.LlmApiClient", {llmApiClientId: JOHNS, userId: "EX_JOHN_DOE", scopes: "gateway", description: "another's"})
        put("moqui.llm.LlmApiClient", {llmApiClientId: NO_GATEWAY, userId: ADMIN_ID, scopes: "a2a", description: "no gateway"})
        ec.artifactExecution.enableAuthz()
    },
    cleanupSpec() {
        ec.message.clearAll()
        login("john.doe")
        removeAll()
    },
})

feature("a client is changed and its key made only after a recent sign-in, and the key then shown once on the client's page", {
    when() {
        // an internal login is not a sign-in (signed out first, so the setup's password sign-in is not the session's)
        logout()
        ec.user.internalLoginUser("john.doe")
        const stale = page("Llm/Gateway/ClientDetail/makeKey", {clientId: OWN}, "post")
        const unsaved = page("Llm/Gateway/ClientDetail/storeClient", {clientId: OWN, dailyTokens: "500"}, "post")
        const untouched = client(OWN).loginKey || client(OWN).dailyTokens
        logout(); login("john.doe")
        const made = page("Llm/Gateway/ClientDetail/makeKey", {clientId: OWN}, "post")
        const first = page("Llm/Gateway/ClientDetail", {clientId: OWN})
        const again = page("Llm/Gateway/ClientDetail", {clientId: OWN})
        const stored = client(OWN).loginKey, keys = Array.from(keysOf("EX_JOHN_DOE", OWN))
        // another, and the page an agent has of it
        page("Llm/Gateway/ClientDetail/makeKey", {clientId: OWN}, "post")
        const asAgent = String(ec.screen.makeTest().rootScreen(systemRoot).renderMode("tui").agent()
            .render("Llm/Gateway/ClientDetail", {clientId: OWN, lastStandalone: "true"}, null).output || "")
        // a change of the client asks the same, and keeps what it is not given
        const saved = page("Llm/Gateway/ClientDetail/storeClient", {clientId: OWN, dailyTokens: "500"}, "post")
        const row = client(OWN)
        return {unsaved, saved, row, stale, untouched, made, first, again, asAgent, stored, keys}
    },
    then({unsaved, saved, row, stale, untouched, made, first, again, asAgent, stored, keys}) {
        stale.errors.includes("Confirm it is you") && unsaved.errors.includes("Confirm it is you") && untouched == null
        saved.errors == "" && String(row.dailyTokens) == "500" && row.scopes == "gateway" && row.userId == "EX_JOHN_DOE"
        made.errors == "" && stored != null
        first.output.includes("shown this once") && !again.output.includes("shown this once")
        // an agent reads that there is one, not the key
        asAgent.includes("shown this once") && asAgent.includes("Not shared with AI")
        // the key is on the page once, and stored only as its hash: the client row never holds the key itself
        keys.length == 1 && keys[0].scope == "gateway" && keys[0].loginKey == stored
        !first.output.includes(stored)
    }
})

feature("a new key ends the one made before; a key of another account needs ADMIN_LOGIN_AS; no gateway scope, no key", {
    when() {
        ec.user.internalLoginUser(ADMIN_NAME)
        try {
            const first = make(MINE)
            const firstHash = client(MINE).loginKey
            const second = make(MINE)
            const keys = keysOf(ADMIN_ID, MINE)
            const another = make(JOHNS)
            const noGateway = make(NO_GATEWAY)
            return {first, firstHash, second, keys, another, johns: client(JOHNS).loginKey, noGateway, now: client(MINE).loginKey}
        } finally { logout(); login("john.doe") }
    },
    then({first, firstHash, second, keys, another, johns, noGateway, now}) {
        first.errors == "" && first.loginKey && second.errors == "" && second.loginKey && second.loginKey != first.loginKey
        now != firstHash
        // the first key ended when the second was made; the second is the one the client has
        keys.size() == 2
        keys.find(key => key.loginKey == firstHash).thruDate != null
        keys.find(key => key.loginKey == now).thruDate > ec.user.nowTimestamp
        another.errors.includes("ADMIN_LOGIN_AS") && johns == null
        noGateway.errors.includes("no gateway scope")
    }
})
