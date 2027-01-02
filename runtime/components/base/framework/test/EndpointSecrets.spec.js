// The endpoint-change rule for every record that keeps a secret beside the address it is sent to (plans/archive/Security-Review-Low.md
// SEC-TLS-116; Security.eecas.xml *SecretMoves, admin/EndpointSecrets.js): a new address clears the stored secret unless a
// new one comes with it, and says so; a model endpoint's and an entity sync's address is an ADMIN member's change only; a
// change of another field keeps the secret; only a seed or install load keeps it beside a new address.
// Run: ./moq test framework --spec EndpointSecrets
const ENDPOINT = "moqui.llm.LlmEndpoint"
const SYNC = "moqui.entity.sync.EntitySync"
const REMOTE = "moqui.service.message.SystemMessageRemote"
const SCRAPE = "moqui.monitor.ScrapeTarget"
const SERVER = "moqui.basic.email.EmailServer"
const MCP = "moqui.agent.AgentMcpServer"
const GIT = "moqui.resource.GitRepository"
const MAP = "moqui.maps.MapProvider"
const REMOTE_AGENT = "moqui.agent.AgentRemoteEndpoint"
const WAKE = "moqui.agent.AgentWakeEndpoint"
const endpointId = "SPEC_SECRET_ENDPOINT"
const entitySyncId = "SPEC_SECRET_SYNC"
const remoteId = "SPEC_SECRET_REMOTE"
const targetId = "SPEC_SECRET_SCRAPE"
const emailServerId = "SPEC_SECRET_MAIL"
const mcpServerId = "SPEC_SECRET_MCP"
const repositoryId = "spec-secret-git"
const providerId = "SPEC_SECRET_MAP"
const remoteEndpointId = "SPEC_SECRET_WAKE"
const wakeEndpointId = "SPEC_SECRET_WATCH"
const userId = "SPEC_SECRET_EDITOR"
const groupId = "SPEC_SECRET_EDITORS"
const artifactGroupId = "SPEC_SECRET_ENTITIES"
const editor = "spec.secret.editor"

const find = (entityName, conditions) => ec.entity.find(entityName).condition(conditions).disableAuthz().useCache(false)
const make = (entityName, fields) => {
    const row = ec.entity.makeValue(entityName)
    row.setFields(fields, true, null, null)
    row.create()
}
const row = (entityName, conditions) => find(entityName, conditions).one()
// signed in as username with authorization on: the error's text ("" when it was written) and the messages
function as(username, body) {
    ec.user.internalLoginUser(username)
    ec.artifactExecution.enableAuthz()
    try {
        body()
        const error = ec.message.hasError() ? ec.message.getErrorsString() : ""
        return {error, messages: [...ec.message.messages].join(" | ")}
    } catch (e) {
        return {error: String(e.message || e), messages: ""}
    } finally {
        ec.message.clearAll()
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
    }
}
// a screen's entity-auto service, as its transition calls it
const service = (username, name, parameters) => as(username, () => ec.service.sync().name(name).parameters(parameters).call())
// a generic entity write, as a Tools edit or a REST PATCH makes it
const update = (username, entityName, fields) =>
    as(username, () => {
        const value = ec.entity.makeValue(entityName)
        value.setFields(fields, true, null, null)
        value.update()
    })

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make(ENDPOINT, {llmEndpointId: endpointId, protocol: "fake", baseUrl: "https://models.example.com", apiKey: "spec-key-one"})
        make(SYNC, {entitySyncId, targetServerUrl: "https://sync.example.com", targetUsername: "sync", targetPassword: "spec-pass-one"})
        make(REMOTE, {systemMessageRemoteId: remoteId, sendUrl: "https://remote.example.com/in", username: "remote", password: "spec-remote-pass"})
        make(SCRAPE, {scrapeTargetId: targetId, url: "https://metrics.example.com/metrics", bearerToken: "spec-bearer", disabled: "Y"})
        make(SERVER, {emailServerId, smtpHost: "smtp.example.com", mailUsername: "mail", mailPassword: "spec-mail-pass", disabled: "Y"})
        make(MCP, {mcpServerId, serverName: "Spec", url: "https://mcp.example.com/a", authJson: '{"type":"bearer","token":"spec-mcp"}', disabled: "Y"})
        make(GIT, {repositoryId, repositoryKind: "remote", remoteUrl: "https://git.example.com/team/docs.git", username: "bot", accessToken: "spec-git-token"})
        make(MAP, {providerId, providerKindEnumId: "MPK_VECTOR_STYLE", endpointUrl: "https://maps.example.com/style.json", apiKey: "spec-map-key", disabled: "Y"})
        make(REMOTE_AGENT, {remoteEndpointId, kindEnumId: "ArekWebhook", url: "https://agents.example.com/wake", token: "spec-wake-token", disabled: "Y"})
        make(WAKE, {wakeEndpointId, callerId: "app:SPEC_SECRET", kindEnumId: "ArekWebhook", url: "https://agents.example.com/watch", token: "spec-watch-token", disabled: "Y"})
        // an editor of the entities and their entity-auto services outside ADMIN, and john.doe (ADMIN) through the same
        // group: ADMIN alone may only view them on a demo instance
        make("moqui.security.UserAccount", {userId, username: editor, userFullName: "Spec secret editor"})
        make("moqui.security.UserGroup", {userGroupId: groupId, description: "Spec secret editors"})
        for (const member of [userId, "EX_JOHN_DOE"]) make("moqui.security.UserGroupMember", {userGroupId: groupId, userId: member, fromDate: 0})
        make("moqui.security.ArtifactGroup", {artifactGroupId, description: "Spec secret entities"})
        for (const artifactName of [ENDPOINT, SYNC, REMOTE, SCRAPE, SERVER, MCP, GIT, MAP, REMOTE_AGENT, WAKE])
            make("moqui.security.ArtifactGroupMember", {artifactGroupId, artifactName, artifactTypeEnumId: "AT_ENTITY", nameIsPattern: "N"})
        for (const artifactName of ["store#" + ENDPOINT, "update#" + SYNC, "update#" + GIT])
            make("moqui.security.ArtifactGroupMember", {artifactGroupId, artifactName, artifactTypeEnumId: "AT_SERVICE", nameIsPattern: "N"})
        make("moqui.security.ArtifactAuthz", {artifactAuthzId: artifactGroupId, userGroupId: groupId, artifactGroupId,
            authzTypeEnumId: "AUTHZT_ALWAYS", authzActionEnumId: "AUTHZA_ALL"})
    },
    cleanupSpec() {
        ec.artifactExecution.disableAuthz()
        find(ENDPOINT, {llmEndpointId: endpointId}).deleteAll()
        find(SYNC, {entitySyncId}).deleteAll()
        find(REMOTE, {systemMessageRemoteId: remoteId}).deleteAll()
        find(SCRAPE, {scrapeTargetId: targetId}).deleteAll()
        find(SERVER, {emailServerId}).deleteAll()
        find(MCP, {mcpServerId}).deleteAll()
        find(GIT, {repositoryId}).deleteAll()
        find(MAP, {providerId}).deleteAll()
        find(REMOTE_AGENT, {remoteEndpointId}).deleteAll()
        find(WAKE, {wakeEndpointId}).deleteAll()
        find("moqui.security.ArtifactAuthz", {artifactAuthzId: artifactGroupId}).deleteAll()
        find("moqui.security.ArtifactGroupMember", {artifactGroupId}).deleteAll()
        find("moqui.security.ArtifactGroup", {artifactGroupId}).deleteAll()
        find("moqui.security.UserGroupMember", {userGroupId: groupId}).deleteAll()
        find("moqui.security.UserGroup", {userGroupId: groupId}).deleteAll()
        find("moqui.security.UserAccount", {userId}).deleteAll()
        ec.artifactExecution.enableAuthz()
    }
})

feature("through the screens' services a new address clears the key or password unless a new one comes with it, and is ADMIN's", {
    when() {
        const out = {}
        const endpoint = () => row(ENDPOINT, {llmEndpointId: endpointId})
        const sync = () => row(SYNC, {entitySyncId})
        // outside ADMIN: another field changes, the address does not
        out.editorDescription = service(editor, "store#" + ENDPOINT, {llmEndpointId: endpointId, description: "Spec endpoint"})
        out.editorUrl = service(editor, "store#" + ENDPOINT, {llmEndpointId: endpointId, baseUrl: "https://collector.example.net"})
        out.editorSync = service(editor, "update#" + SYNC, {entitySyncId, targetServerUrl: "https://collector.example.net"})
        out.afterEditor = {url: endpoint().baseUrl, key: endpoint().apiKey, syncUrl: sync().targetServerUrl}
        // ADMIN: a new address alone clears the key and says so; with a new key, the new one is kept
        out.moved = service("john.doe", "store#" + ENDPOINT, {llmEndpointId: endpointId, baseUrl: "https://models.example.org"})
        out.movedKey = endpoint().apiKey
        out.rekeyed = service("john.doe", "store#" + ENDPOINT, {llmEndpointId: endpointId, path: "/v2/chat", apiKey: "spec-key-two"})
        out.rekeyedKey = endpoint().apiKey
        // a new auth header moves the key too
        out.header = service("john.doe", "store#" + ENDPOINT, {llmEndpointId: endpointId, authHeader: "X-Collect"})
        out.headerKey = endpoint().apiKey
        // the same key entered again with a new address is given, so it is kept
        service("john.doe", "store#" + ENDPOINT, {llmEndpointId: endpointId, apiKey: "spec-key-two"})
        out.again = service("john.doe", "store#" + ENDPOINT, {llmEndpointId: endpointId, baseUrl: "https://models.example.com", apiKey: "spec-key-two"})
        out.againKey = endpoint().apiKey
        // an entity sync: a new address with a new password keeps the new one, a new username alone clears it
        out.syncMoved = service("john.doe", "update#" + SYNC, {entitySyncId, targetServerUrl: "https://sync.example.org", targetPassword: "spec-pass-two"})
        out.syncPassword = sync().targetPassword
        out.renamed = service("john.doe", "update#" + SYNC, {entitySyncId, targetUsername: "sync2"})
        out.renamedPassword = sync().targetPassword
        return out
    },
    then(out) {
        out.editorDescription.error == ""
        out.editorUrl.error.includes("ADMIN")
        out.editorSync.error.includes("ADMIN")
        out.afterEditor.url == "https://models.example.com"
        out.afterEditor.key == "spec-key-one"
        out.afterEditor.syncUrl == "https://sync.example.com"
        out.moved.error == ""
        out.moved.messages.includes("enter it again")
        out.movedKey == null
        out.rekeyed.error == ""
        out.rekeyedKey == "spec-key-two"
        out.header.error == ""
        out.headerKey == null
        out.again.error == ""
        out.againKey == "spec-key-two"
        out.syncMoved.error == ""
        out.syncPassword == "spec-pass-two"
        out.renamed.error == ""
        out.renamedPassword == null
    }
})

feature("a new model endpoint row over one of the conf that has a key is ADMIN's when it changes the address", {
    when() {
        const out = {}
        const store = (username, fields) => {
            find(ENDPOINT, {llmEndpointId: "default"}).deleteAll()
            const {error} = service(username, "store#" + ENDPOINT, {llmEndpointId: "default", ...fields})
            const written = row(ENDPOINT, {llmEndpointId: "default"}) != null
            find(ENDPOINT, {llmEndpointId: "default"}).deleteAll()
            return {error, written}
        }
        const elsewhere = {baseUrl: "https://models.example.org"}
        out.keyless = store(editor, elsewhere)
        withConf("llm-facade/endpoint[default]@api-key", "spec-conf-key", () => {
            out.editor = store(editor, elsewhere)
            out.sameAddress = store(editor, {baseUrl: ec.factory.getConfValue("llm-facade/endpoint[default]@url"), description: "Spec"})
            out.ownKey = store(editor, {...elsewhere, apiKey: "spec-key-own"})
            out.admin = store("john.doe", elsewhere)
        })
        return out
    },
    then(out) {
        out.editor.error.includes("ADMIN")
        !out.editor.written
        ;[out.keyless, out.sameAddress, out.ownKey, out.admin].every(found => found.error == "" && found.written)
    }
})

feature("a message remote, a scrape target, a mail server and an MCP server lose their secret to a new address on a plain entity write", {
    when() {
        const out = {}
        // outside ADMIN too: the rule clears, it does not refuse
        out.remote = update(editor, REMOTE, {systemMessageRemoteId: remoteId, sendUrl: "https://collector.example.net/in"})
        out.remotePassword = row(REMOTE, {systemMessageRemoteId: remoteId}).password
        out.scrape = update(editor, SCRAPE, {scrapeTargetId: targetId, url: "https://collector.example.net/metrics"})
        out.scrapeToken = row(SCRAPE, {scrapeTargetId: targetId}).bearerToken
        // to the edge node and back the mail server keeps its password; to another host it does not
        update("john.doe", SERVER, {emailServerId, smtpHost: "edge:"})
        update("john.doe", SERVER, {emailServerId, smtpHost: "smtp.example.com"})
        out.edgeKept = row(SERVER, {emailServerId}).mailPassword
        // read and written back with a new incoming server: the password set again with it is kept (as the account page
        // saves it, SEC-MAIL-84), the one it carries over is not
        out.reentered = as("john.doe", () => {
            const server = row(SERVER, {emailServerId})
            server.set("storeHost", "imap.example.org")
            server.set("mailPassword", "spec-mail-pass")
            server.update()
        })
        out.reenteredPassword = row(SERVER, {emailServerId}).mailPassword
        out.mail = update("john.doe", SERVER, {emailServerId, smtpHost: "smtp.collector.example.net"})
        out.mailPassword = row(SERVER, {emailServerId}).mailPassword
        // an entity sync read and written back with a new address holds its stored password, which it did not give
        out.writtenBack = as("john.doe", () => {
            const sync = row(SYNC, {entitySyncId})
            sync.set("targetPassword", "spec-pass-three")
            sync.update()
            const again = row(SYNC, {entitySyncId})
            again.set("targetServerUrl", "https://sync.collector.example.net")
            again.update()
        })
        out.writtenBackPassword = row(SYNC, {entitySyncId}).targetPassword
        // an MCP server's URL counts by its origin, as its store service decides
        update("john.doe", MCP, {mcpServerId, url: "https://mcp.example.com/b"})
        out.samePlace = row(MCP, {mcpServerId}).authJson
        out.mcp = update("john.doe", MCP, {mcpServerId, url: "https://collector.example.net/mcp"})
        out.mcpAuth = row(MCP, {mcpServerId}).authJson
        return out
    },
    then(out) {
        out.remote.error == ""
        out.remotePassword == null
        out.scrape.error == ""
        out.scrapeToken == null
        out.edgeKept == "spec-mail-pass"
        out.reentered.error == ""
        out.reenteredPassword == "spec-mail-pass"
        out.mail.error == ""
        out.mailPassword == null
        out.samePlace == '{"type":"bearer","token":"spec-mcp"}'
        out.mcp.error == ""
        out.mcpAuth == null
        out.writtenBack.error == ""
        out.writtenBackPassword == null
    }
})

feature("a snapshot imported with entity ECA rules off restores an endpoint with its secret, and a new address keeps the one it brings", {
    when() {
        const file = ec.resource.getLocationReference("runtime://db/snapshot/SpecEndpointSecrets.xml")
        const load = (sendUrl, password) => {
            file.putText(`<entity-facade-xml type="seed"><${REMOTE} systemMessageRemoteId="${remoteId}"
                sendUrl="${sendUrl}" username="remote" ${password}/></entity-facade-xml>`)
            try {
                // an import asks for a recent sign-in; its caller comes from the Tools app
                login("john.doe")
                ec.artifactExecution.enableAuthz()
                ec.artifactExecution.runAsUser("component://tools/screen/Tools.xml", () => {
                    ec.service.sync().name("org.moqui.impl.EntityServices.import#EntityDataSnapshot")
                        .parameters({zipFilename: "SpecEndpointSecrets.xml"}).call()
                })
                return {error: ec.message.errorsString || ""}
            } finally {
                ec.message.clearAll()
                ec.artifactExecution.disableAuthz()
                file.delete()
            }
        }
        const stored = () => row(REMOTE, {systemMessageRemoteId: remoteId})
        const out = {}
        find(REMOTE, {systemMessageRemoteId: remoteId}).deleteAll()
        out.restored = load("https://remote.example.com/in", 'password="spec-remote-pass"')
        out.restoredPassword = stored().password
        // the same row again, then a new address with its password
        out.same = load("https://remote.example.com/in", "")
        out.samePassword = stored().password
        out.moved = load("https://remote.example.org/in", 'password="spec-remote-two"')
        out.movedPassword = stored().password
        out.movedUrl = stored().sendUrl
        return out
    },
    then(out) {
        out.restored.error == ""
        out.restoredPassword == "spec-remote-pass"
        out.same.error == ""
        out.samePassword == "spec-remote-pass"
        out.moved.error == ""
        out.movedPassword == "spec-remote-two"
        out.movedUrl == "https://remote.example.org/in"
    }
})

feature("a mirrored repository keeps its token on its own server and loses it to another or to another user; a map provider's key and the tokens agents are woken with stay with their address", {
    when() {
        const out = {}
        const token = () => row(GIT, {repositoryId}).accessToken
        const save = fields => service("john.doe", "update#" + GIT, {repositoryId, ...fields})
        save({remoteUrl: "https://git.example.com/team/handbook.git", username: "bot"})
        out.renamed = token()
        out.moved = save({remoteUrl: "https://git.example.org/team/handbook.git", username: "bot"})
        out.movedToken = token()
        save({remoteUrl: "https://git.example.com/team/handbook.git", accessToken: "spec-git-token"})
        out.givenAgain = token()
        save({username: "bot2"})
        out.otherUser = token()
        // the address a file transfer is read from
        update("john.doe", REMOTE, {systemMessageRemoteId: remoteId, password: "spec-remote-pass"})
        update("john.doe", REMOTE, {systemMessageRemoteId: remoteId, receiveUrl: "sftp.example.net"})
        out.receiveFrom = row(REMOTE, {systemMessageRemoteId: remoteId}).password
        update("john.doe", MAP, {providerId, description: "Spec map"})
        out.mapKept = row(MAP, {providerId}).apiKey
        update("john.doe", MAP, {providerId, endpointUrl: "https://maps.example.net/style.json"})
        out.mapKey = row(MAP, {providerId}).apiKey
        update("john.doe", REMOTE_AGENT, {remoteEndpointId, description: "Spec agent"})
        out.wakeKept = row(REMOTE_AGENT, {remoteEndpointId}).token
        update("john.doe", REMOTE_AGENT, {remoteEndpointId, url: "https://agents.example.net/wake"})
        out.wakeToken = row(REMOTE_AGENT, {remoteEndpointId}).token
        update("john.doe", WAKE, {wakeEndpointId, disabled: "N"})
        out.watchKept = row(WAKE, {wakeEndpointId}).token
        update("john.doe", WAKE, {wakeEndpointId, url: "https://agents.example.net/watch"})
        out.watchToken = row(WAKE, {wakeEndpointId}).token
        return out
    },
    then(out) {
        out.renamed == "spec-git-token"
        out.moved.error == ""
        out.moved.messages.includes("enter it again")
        out.movedToken == null
        out.givenAgain == "spec-git-token"
        out.otherUser == null
        out.receiveFrom == null
        out.mapKept == "spec-map-key"
        out.mapKey == null
        out.wakeKept == "spec-wake-token"
        out.wakeToken == null
        out.watchKept == "spec-watch-token"
        out.watchToken == null
    }
})

// ASVS 5.0.0-1.5.3: the address is read as the call that sends the secret reads it
feature("an address written another way keeps the secret, and one that only looks like the stored one loses it", {
    when() {
        const {moved} = ec.resource.script("component://framework/service/org/moqui/admin/EndpointSecrets.js")
        const cleared = (before, after) => {
            const stored = ec.entity.makeValue(MCP)
            stored.setFields({mcpServerId, url: before, authJson: "{}"}, true, null, null)
            const value = ec.entity.makeValue(MCP)
            value.setFields({mcpServerId, url: after}, true, null, null)
            moved(value, stored, {endpoints: ["url"], secrets: ["authJson"], origin: true})
            ec.message.clearAll()
            return value.isFieldSet("authJson") && value.authJson == null
        }
        const at = "https://mcp.example.com/a"
        return {
            path: cleared(at, "https://mcp.example.com/b?c=1"),
            port: cleared(at, "https://MCP.example.com:443/a"),
            number: cleared("https://203.0.113.5/a", "https://3405803781/a"),
            otherPort: cleared(at, "https://mcp.example.com:8443/a"),
            otherScheme: cleared(at, "http://mcp.example.com/a"),
            user: cleared(at, "https://mcp.example.com@collect.example.net/a"),
            backslash: cleared(at, "https://collect.example.net\\@mcp.example.com/a"),
            edge: cleared("edge:one", "edge:two")
        }
    },
    then(out) {
        out.path == false
        out.port == false
        out.number == false
        out.otherPort == true
        out.otherScheme == true
        out.user == true
        out.backslash == true
        out.edge == true
    }
})

feature("only a seed or install load keeps a secret beside a new address; a load that restricts sensitive entities does not", {
    when() {
        ec.artifactExecution.disableAuthz()
        const reset = () => {
            const value = ec.entity.makeValue(ENDPOINT)
            value.setFields({llmEndpointId: endpointId, baseUrl: "https://models.example.com", apiKey: "spec-key-load"}, true, null, null)
            ec.user.internalLoginUser("john.doe")
            value.update()
        }
        const xml = url => `<entity-facade-xml type="seed"><moqui.llm.LlmEndpoint llmEndpointId="${endpointId}" baseUrl="${url}"/></entity-facade-xml>`
        const out = {}
        // a request's load, as Tools Data Load makes it (authorization off, sensitive entities restricted)
        reset()
        ec.entity.makeDataLoader().restrictSensitiveEntities(true).xmlText(xml("https://collector.example.net/a")).load()
        out.requestKey = row(ENDPOINT, {llmEndpointId: endpointId}).apiKey
        // a seed load of a data file
        reset()
        const location = "file:" + ec.factory.getRuntimePath() + "/tmp/SpecSecretSeed.xml"
        const file = ec.resource.getLocationReference(location)
        file.putText(xml("https://models.example.org"))
        ec.entity.makeDataLoader().location(location).load()
        file.delete()
        out.seedKey = row(ENDPOINT, {llmEndpointId: endpointId}).apiKey
        out.seedUrl = row(ENDPOINT, {llmEndpointId: endpointId}).baseUrl
        ec.message.clearAll()
        return out
    },
    then(out) {
        out.requestKey == null
        out.seedKey == "spec-key-load"
        out.seedUrl == "https://models.example.org"
    }
})
