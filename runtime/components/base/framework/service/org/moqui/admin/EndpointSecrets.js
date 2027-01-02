// The endpoint-change rule (ConfigurationConnections.js, mr-boss plan/design-admin.md §8.1) for a record that keeps a secret
// beside the address it is sent to, on every write path (plans/archive/Security-Review-Low.md SEC-TLS-116): the Security.eecas.xml
// rules *SecretMoves of LlmEndpoint (apiKey), EntitySync (targetPassword), SystemMessageRemote (password, the shared
// secrets, privateKey), ScrapeTarget (bearerToken), EmailServer (the passwords and the OAuth refresh token),
// AgentMcpServer and AgentRemoteA2a (authJson), AgentRemoteEndpoint and AgentWakeEndpoint (token), MapProvider (apiKey) and
// GitRepository (accessToken).
//
// moved(entityValue, originalValue, rule), run before an update. rule: {endpoints: the fields the secrets are sent to or
// with (a URL, a host, a port, a user, an auth header), secrets: the secret fields, admin: a change is ADMIN's only,
// origin: a URL counts as changed only when its scheme, host or port does, as the store service of the record decides,
// passThrough: an address that is no network host (the edge node's "edge:"), to or from which a change keeps the secrets}.
// When an endpoint field given in the write differs from the stored row, the change is refused outside ADMIN (admin), and
// each stored secret is cleared unless the write's caller gives one with it, with a message saying so. The same secret
// entered again with the new address is given (entityValue.isFieldGiven: the caller set it); the stored one an update
// carries over is not, though the rule's value holds it: an update of an entity with an audit-logged field fills in the
// whole stored row, and a value read and written back holds what it read. Only a
// seed or install load (an entity data load that is not a request's: UserSecurityChecks.seedLoadRunning) answers for
// itself; a Tools load or an entity sync, which restrict sensitive entities, a snapshot somebody imports (with entity ECA
// rules off too: moqui-entity load_feed/eca.rs is_kept_under_load) and a service with authorization disabled are held to
// the rule too.
const IMPORT = "org.moqui.impl.EntityServices.import#EntityDataSnapshot"
const answersForItself = () =>
    UserSecurityChecks.seedLoadRunning() &&
    !(ec.user.userId && Array.from(ec.artifactExecution.getStack() || []).some(frame => String(frame?.name) === IMPORT))
const ownedByAdmin = names =>
    new Error("Changing " + names.join(" or ") + " sends the stored secret to another address: an administrator (ADMIN) changes it")
function moved(entityValue, originalValue, rule) {
    if (originalValue == null || answersForItself()) return
    const plain = value => (value == null ? "" : String(value))
    // read by the parser the call that sends the secret uses (WebUtilities.urlParts), so no way of writing an address
    // passes for the stored one; text that is no URL with a host is compared as it is
    const originOf = text => {
        const parts = WebUtilities.urlParts(text.trim())
        if (!parts || !parts.host) return text.trim()
        return parts.scheme + "://" + (parts.userInfo == null ? "" : parts.userInfo + "@") + parts.host + ":" + parts.port
    }
    const passThrough = rule.passThrough || []
    const changed = rule.endpoints.filter(name => {
        if (!entityValue.isFieldSet(name)) return false
        const before = plain(originalValue.get(name))
        const after = plain(entityValue.get(name))
        if (passThrough.includes(before) || passThrough.includes(after)) return false
        return rule.origin ? originOf(before) !== originOf(after) : before !== after
    })
    if (!changed.length) return
    if (rule.admin && !ec.user.isInGroup("ADMIN")) throw ownedByAdmin(changed)
    const cleared = []
    for (const name of rule.secrets) {
        const stored = plain(originalValue.get(name))
        const given = entityValue.isFieldGiven(name) ? plain(entityValue.get(name)) : ""
        if (stored !== "" && given === "") {
            entityValue.set(name, null)
            cleared.push(name)
        }
    }
    if (cleared.length)
        ec.message.addMessage(ec.l10n.localize("The stored secret was cleared because the address changed; enter it again") +
            " (" + cleared.join(", ") + ")", "warning")
}
// A new LlmEndpoint row, run before its create: over an endpoint of the conf (its id) that has a key, the conf's address is what
// the row changes, and it is ADMIN's to change as a stored row's is. A row with a key of its own is sent that one, and what it
// leaves empty stays the conf's; the registry drops the conf's key for another host whoever wrote the row.
function overConf(entityValue) {
    if (answersForItself() || ec.user.isInGroup("ADMIN")) return
    const plain = value => (value == null ? "" : String(value))
    const id = plain(entityValue.get("llmEndpointId"))
    if (!/^[\w.-]+$/.test(id) || plain(entityValue.get("apiKey")) !== "") return
    const at = name => "llm-facade/endpoint[" + id + "]@" + name
    if (!ec.factory.isConfValueSet(at("api-key")) && !ec.factory.isConfValueSet(at("api-key-env"))) return
    const attributes = {baseUrl: "url", path: "path", authHeader: "auth-header", authScheme: "auth-scheme"}
    const changed = Object.keys(attributes).filter(name => {
        const given = plain(entityValue.get(name))
        return given !== "" && given !== plain(ec.factory.getConfValue(at(attributes[name])))
    })
    if (plain(entityValue.get("headersJson")) !== "") changed.push("headersJson")
    if (changed.length) throw ownedByAdmin(changed)
}

;({moved, overConf})
